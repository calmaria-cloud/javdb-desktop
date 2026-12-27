//! App 用户 JWT 登录（图形验证码 + `POST /api/v1/sessions`）与 JWT 专属接口。
//!
//! - 请求统一走 JD2 设备签名（GET/POST 均签名 body sha256），登录后附 `Authorization: Bearer <JWT>`。
//! - 验证码返回 base64 编码的 GIF/PNG 字节（实测为 GIF89a，有效期 300 秒）。
//! - JWT 与密码均用 Windows DPAPI 加密后存入 `AppConfig.app_auth`。

use crate::image_cache::decrypt_app_image;
use crate::model::*;
use serde_json::Value;
use std::time::Duration;

/// JD2 签名请求（GET / POST），复用共享设备身份管理与自动注册逻辑，返回完整响应信封 JSON。
pub fn jd2_request(
    method: &str,
    path: &str,
    extra_qs: &[(String, String)],
    form: &[(String, String)],
    jwt: Option<&str>,
    proxy: &str,
) -> Result<Value, String> {
    crate::app_api::jd2_call(method, path, extra_qs, form, jwt, proxy)
}

fn envelope_data(v: Value) -> Result<Value, String> {
    let ok = v
        .get("success")
        .and_then(|s| s.as_u64())
        .map(|n| n == 1)
        .unwrap_or(false)
        || v.get("success").and_then(|s| s.as_bool()).unwrap_or(false);
    if ok {
        return Ok(v.get("data").cloned().unwrap_or(Value::Null));
    }
    let action = v.get("action").and_then(|s| s.as_str()).unwrap_or("Error");
    let msg = v
        .get("message")
        .and_then(|s| s.as_str())
        .unwrap_or("未知错误");
    Err(format!("[{action}] {msg}"))
}

// ---------------------------------------------------------------------------
// 图形验证码与登录
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct CaptchaChallenge {
    pub captcha_key: String,
    pub image_bytes: Vec<u8>,
    pub expires_in: u64,
    pub captcha_type: String,
}

pub fn get_captcha(proxy: &str) -> Result<CaptchaChallenge, String> {
    let v = jd2_request("POST", "/api/v1/auth/captcha", &[], &[], None, proxy)?;
    let data = envelope_data(v)?;
    let key = jstr(&data, "captcha_key");
    if key.is_empty() {
        return Err("验证码接口未返回 captcha_key".into());
    }
    let img_b64 = jstr(&data, "image");
    let b64_clean = img_b64
        .split_once("base64,")
        .map(|(_, b)| b)
        .unwrap_or(&img_b64);
    let raw = base64_decode(b64_clean).map_err(|e| format!("验证码图片解码失败：{e}"))?;
    let bytes = decrypt_app_image(&raw).into_owned();
    // 若既不是 GIF 也不是 PNG/JPEG，可能是 base64 文本嵌套了一层
    if !(bytes.starts_with(b"GIF8")
        || bytes.starts_with(&[0x89, b'P', b'N', b'G'])
        || bytes.starts_with(&[0xFF, 0xD8, 0xFF]))
    {
        return Err(format!(
            "无法识别的验证码图片格式（前 4 字节 {:02x?}）",
            &bytes[..bytes.len().min(4)]
        ));
    }
    Ok(CaptchaChallenge {
        captcha_key: key,
        image_bytes: bytes,
        expires_in: ju64(&data, "expires_in"),
        captcha_type: jstr(&data, "captcha_type"),
    })
}

fn base64_decode(s: &str) -> Result<Vec<u8>, String> {
    // 使用 image/egui 已带的 base64 crate
    use base64::Engine;
    let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    base64::engine::general_purpose::STANDARD
        .decode(clean.as_bytes())
        .map_err(|e| e.to_string())
}

pub fn base64url_decode(input: &str) -> Result<Vec<u8>, String> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(input.trim_end_matches('=').as_bytes())
        .map_err(|e| e.to_string())
}

#[derive(Clone, Debug)]
pub struct JwtLoginResult {
    pub token: String,
    pub username: String,
    pub exp: u64,
    pub raw_keys: Vec<String>,
}

pub fn login_with_password(
    username: &str,
    password: &str,
    captcha_key: &str,
    captcha: &str,
    proxy: &str,
) -> Result<JwtLoginResult, String> {
    if username.trim().is_empty() || password.is_empty() {
        return Err("请填写 App 登录邮箱（用户名）和密码".into());
    }
    if captcha_key.is_empty() || captcha.trim().is_empty() {
        return Err("请先获取图形验证码并填写验证码内容".into());
    }
    let form = vec![
        ("username".to_string(), username.trim().to_string()),
        ("password".to_string(), password.to_string()),
        ("captcha_key".to_string(), captcha_key.to_string()),
        ("captcha".to_string(), captcha.trim().to_string()),
    ];
    let v = jd2_request("POST", "/api/v1/sessions", &[], &form, None, proxy)?;
    let data = envelope_data(v)?;
    let token = ["token", "access_token", "jwt"]
        .iter()
        .map(|k| jstr(&data, k))
        .find(|s| !s.is_empty())
        .ok_or_else(|| {
            format!(
                "登录响应未包含 token，字段：{:?}",
                data.as_object()
                    .map(|m| m.keys().cloned().collect::<Vec<_>>())
                    .unwrap_or_default()
            )
        })?;
    let (exp, uname_from_jwt) = decode_jwt_claims(&token);
    let username_out = {
        let u = jstr(&data["user"], "username");
        let e = jstr(&data["user"], "email");
        if !u.is_empty() {
            u
        } else if !uname_from_jwt.is_empty() {
            uname_from_jwt
        } else if !e.is_empty() {
            e
        } else {
            username.trim().to_string()
        }
    };
    let keys = data
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    Ok(JwtLoginResult {
        token,
        username: username_out,
        exp,
        raw_keys: keys,
    })
}

/// 解析 JWT payload 中的 `exp` 与 `username`/`sub`（不校验签名，仅用于界面展示与过期提醒）。
pub fn decode_jwt_claims(token: &str) -> (u64, String) {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() < 2 {
        return (0, String::new());
    }
    let Ok(bytes) = base64url_decode(parts[1]) else {
        return (0, String::new());
    };
    let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
        return (0, String::new());
    };
    let exp = v.get("exp").and_then(|x| x.as_u64()).unwrap_or(0);
    let user = jstr(&v, "username");
    let user = if user.is_empty() {
        jstr(&v, "sub")
    } else {
        user
    };
    (exp, user)
}

/// 验证 JWT 是否有效（调用 `/api/v1/users`）。
pub fn verify_jwt(token: &str, proxy: &str) -> Result<String, String> {
    let v = jd2_request("GET", "/api/v1/users", &[], &[], Some(token), proxy)?;
    let data = envelope_data(v)?;
    for path in ["username", "email"] {
        let s = jstr(&data, path);
        if !s.is_empty() {
            return Ok(s);
        }
    }
    for key in ["user", "profile"] {
        let s = jstr(&data[key], "username");
        if !s.is_empty() {
            return Ok(s);
        }
        let s = jstr(&data[key], "email");
        if !s.is_empty() {
            return Ok(s);
        }
    }
    Ok(format!(
        "JWT 有效（字段：{:?}）",
        data.as_object()
            .map(|m| m.keys().take(8).cloned().collect::<Vec<_>>())
            .unwrap_or_default()
    ))
}

fn jstr(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn ju64(v: &Value, key: &str) -> u64 {
    v.get(key)
        .and_then(|x| x.as_u64())
        .unwrap_or_else(|| jstr(v, key).parse().unwrap_or(0))
}

// ---------------------------------------------------------------------------
// JWT 专属只读数据接口
// ---------------------------------------------------------------------------

fn first_array<'a>(data: &'a Value, keys: &[&str]) -> Vec<&'a Value> {
    for k in keys {
        if let Some(arr) = data.get(*k).and_then(|v| v.as_array()) {
            return arr.iter().collect();
        }
    }
    // 有些接口直接在 data 里放数组，或在 movies 之外嵌套一层
    if let Some(arr) = data.as_array() {
        return arr.iter().collect();
    }
    Vec::new()
}

fn to_movie_summary(v: &Value, web_base: &str) -> Option<MovieSummary> {
    // 榜单/推荐有时把影片放在 movie 字段里
    let m = if v
        .get("movie")
        .map(|mv| mv.get("id").is_some())
        .unwrap_or(false)
    {
        &v["movie"]
    } else {
        v
    };
    let id = jstr(m, "id");
    let code = {
        let c = jstr(m, "number");
        if c.is_empty() {
            jstr(m, "code")
        } else {
            c
        }
    };
    if id.is_empty() && code.is_empty() {
        return None;
    }
    let id = if id.is_empty() {
        format!("code:{code}")
    } else {
        id
    };
    let mut path = jstr(m, "path");
    if path.is_empty() {
        path = format!("{}/v/{}", web_base.trim_end_matches('/'), id);
    } else if path.starts_with('/') {
        path = format!("{}{}", web_base.trim_end_matches('/'), path);
    }
    let score = jstr(m, "score").parse::<f32>().ok().filter(|s| *s > 0.0);
    let mc = ju64(m, "magnets_count") as u32;
    let has_magnet = m
        .get("has_magnet")
        .and_then(|x| x.as_bool())
        .unwrap_or(mc > 0);
    let mut tags: Vec<String> = Vec::new();
    if m.get("has_cnsub")
        .and_then(|x| x.as_bool())
        .unwrap_or(false)
    {
        tags.push("中字".into());
    }
    if m.get("can_play").and_then(|x| x.as_bool()).unwrap_or(false) {
        tags.push("可播放".into());
    }
    Some(MovieSummary {
        id,
        path,
        code,
        title: jstr(m, "title"),
        origin_title: jstr(m, "origin_title"),
        cover_url: {
            let t = jstr(m, "thumb_url");
            if t.is_empty() {
                jstr(m, "cover_url")
            } else {
                t
            }
        },
        release_date: jstr(m, "release_date"),
        score,
        score_text: score.map(|s| format!("{s:.2}分")).unwrap_or_default(),
        tags,
        has_magnet,
        magnets_count: mc,
        duration: ju64(m, "duration") as u32,
        can_play: m.get("can_play").and_then(|x| x.as_bool()).unwrap_or(false),
        actors: Vec::new(),
        maker: String::new(),
    })
}

pub fn fetch_lucky(jwt: &str, web_base: &str, proxy: &str) -> Result<Vec<MovieSummary>, String> {
    let v = jd2_request("GET", "/api/v1/movies/lucky", &[], &[], Some(jwt), proxy)?;
    let data = envelope_data(v)?;
    Ok(first_array(&data, &["movies", "items", "lucky", "results"])
        .iter()
        .filter_map(|x| to_movie_summary(x, web_base))
        .collect())
}

pub fn fetch_rankings(
    jwt: &str,
    kind: &str,
    type_filter: &str,
    period: &str,
    page: u32,
    web_base: &str,
    proxy: &str,
) -> Result<Vec<MovieSummary>, String> {
    let (path, extra): (&str, Vec<(String, String)>) = match kind {
        "playback" => (
            "/api/v1/rankings/playback",
            vec![
                ("filter_by".into(), type_filter.into()),
                ("period".into(), period.into()),
                ("page".into(), page.to_string()),
                ("limit".into(), "20".into()),
            ],
        ),
        "top" => (
            "/api/v1/movies/top",
            vec![
                ("type".into(), "0".into()),
                ("type_value".into(), "0".into()),
                ("start_rank".into(), "1".into()),
                ("page".into(), page.to_string()),
                ("limit".into(), "20".into()),
            ],
        ),
        "actors" => (
            "/api/v1/rankings/actors",
            vec![
                ("type".into(), period.into()),
                ("page".into(), page.to_string()),
                ("limit".into(), "20".into()),
            ],
        ),
        _ => (
            "/api/v1/rankings",
            vec![
                ("type".into(), type_filter.into()),
                ("period".into(), period.into()),
                ("page".into(), page.to_string()),
                ("limit".into(), "20".into()),
            ],
        ),
    };
    let v = jd2_request("GET", path, &extra, &[], Some(jwt), proxy)?;
    let data = envelope_data(v)?;
    Ok(first_array(
        &data,
        &["movies", "rankings", "items", "actors", "list", "data"],
    )
    .iter()
    .filter_map(|x| to_movie_summary(x, web_base))
    .collect())
}

pub fn fetch_advanced_search(
    jwt: &str,
    q: &str,
    filter_by: &str,
    sort_by: &str,
    page: u32,
    web_base: &str,
    proxy: &str,
) -> Result<Vec<MovieSummary>, String> {
    let extra = vec![
        ("keywords".into(), q.into()),
        ("keyword".into(), q.into()),
        ("q".into(), q.into()),
        ("movie_filter_by".into(), build_filter_tokens(filter_by)),
        ("movie_sort_by".into(), sort_by.into()),
        ("page".into(), page.to_string()),
        ("limit".into(), "20".into()),
    ];
    let v = jd2_request(
        "GET",
        "/api/v1/advanced_search",
        &extra,
        &[],
        Some(jwt),
        proxy,
    )?;
    let data = envelope_data(v)?;
    Ok(
        first_array(&data, &["movies", "items", "list", "results", "data"])
            .iter()
            .filter_map(|x| to_movie_summary(x, web_base))
            .collect(),
    )
}

/// App 原生搜索（GET /api/v2/search）参数构造（纯函数）。
/// 口径来自公开逆向资料：q / from_recent / type / movie_type / movie_sort_by / movie_filter_by / page / limit。
pub fn build_search_v2_extra(
    q: &str,
    kind: &str,
    movie_type: &str,
    sort_by: &str,
    filter_by: &str,
    page: u32,
) -> Vec<(String, String)> {
    let (typ, kind_filter): (&'static str, Option<&'static str>) = match kind {
        "actor" => ("actor", None),
        "series" => ("series", None),
        "maker" => ("maker", None),
        "director" => ("director", None),
        "code" => ("code", None),
        "list" => ("list", None),
        "playable" => ("movie", Some("can_play")),
        "single" => ("movie", Some("single")),
        "download" => ("movie", Some("magnets")),
        "cnsub" => ("movie", Some("subtitle")),
        _ => ("movie", None),
    };
    let mut extra: Vec<(String, String)> = vec![
        ("q".to_string(), q.to_string()),
        ("from_recent".to_string(), "true".to_string()),
        ("type".to_string(), typ.to_string()),
        ("page".to_string(), page.to_string()),
        ("limit".to_string(), "24".to_string()),
    ];
    if typ == "movie" {
        let mt = if matches!(movie_type, "0" | "1" | "2" | "3" | "4") {
            movie_type
        } else {
            "all"
        };
        let st = match sort_by {
            "release" | "update" | "score" => sort_by,
            _ => "relevance",
        };
        let fb = kind_filter.unwrap_or(
            if matches!(filter_by, "can_play" | "magnets" | "subtitle" | "single") {
                filter_by
            } else {
                "all"
            },
        );
        extra.push(("movie_type".to_string(), mt.to_string()));
        extra.push(("movie_sort_by".to_string(), st.to_string()));
        extra.push(("movie_filter_by".to_string(), fb.to_string()));
    }
    extra
}

/// App 原生搜索：GET /api/v2/search（需 App JWT）。返回 (movies, has_more)。
pub fn fetch_search_v2(
    jwt: &str,
    q: &str,
    kind: &str,
    movie_type: &str,
    sort_by: &str,
    filter_by: &str,
    page: u32,
    web_base: &str,
    proxy: &str,
) -> Result<(Vec<MovieSummary>, bool), String> {
    let extra = build_search_v2_extra(q, kind, movie_type, sort_by, filter_by, page);
    let v = jd2_request("GET", "/api/v2/search", &extra, &[], Some(jwt), proxy)?;
    let data = envelope_data(v)?;
    let items: Vec<MovieSummary> =
        first_array(&data, &["movies", "items", "list", "results", "data"])
            .iter()
            .filter_map(|x| to_movie_summary(x, web_base))
            .collect();
    let has_more = crate::app_api::more_pages(&data, page, items.len(), 24);
    Ok((items, has_more))
}

pub fn fetch_may_also_like(
    jwt: &str,
    movie_id: &str,
    web_base: &str,
    proxy: &str,
) -> Result<Vec<MovieSummary>, String> {
    let extra = vec![
        ("movie_id".to_string(), movie_id.to_string()),
        ("limit".to_string(), "20".to_string()),
    ];
    let v = jd2_request(
        "GET",
        "/api/v1/movies/may_also_like",
        &extra,
        &[],
        Some(jwt),
        proxy,
    )?;
    let data = envelope_data(v)?;
    Ok(first_array(&data, &["movies", "items", "results"])
        .iter()
        .filter_map(|x| to_movie_summary(x, web_base))
        .collect())
}

/// 解析 App 短评发现 / 热评榜的 reviews 数组（复用 fetch_reviews_api 字段并支持 page）。
pub fn parse_review_items(data: &Value) -> Vec<ReviewItem> {
    static MAGNET_RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static ED2K_RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let magnet_re = MAGNET_RE
        .get_or_init(|| regex::Regex::new(r#"magnet:\?xt=[^\s<>"'，。、！？）】]+"#).unwrap());
    let ed2k_re =
        ED2K_RE.get_or_init(|| regex::Regex::new(r"ed2k://\|file\|[^\s，。、！？）】]+").unwrap());
    first_array(data, &["reviews", "items", "list"])
        .iter()
        .map(|r| {
            let content = jstr(r, "content");
            let mut magnets: Vec<String> = magnet_re
                .find_iter(&content)
                .map(|m| m.as_str().to_string())
                .collect();
            for m in ed2k_re.find_iter(&content) {
                let s = m.as_str().to_string();
                if !magnets.contains(&s) {
                    magnets.push(s);
                }
            }
            let created = jstr(r, "created_at");
            ReviewItem {
                id: ju64(r, "id").to_string(),
                author: jstr(r, "username"),
                score: ju64(r, "score") as u32,
                date: created.chars().take(10).collect(),
                likes: ju64(r, "likes_count") as u32,
                content,
                like_url: String::new(),
                magnets,
                watched_count: ju64(r, "watched_count") as u32,
                status_title: jstr(r, "status_title"),
            }
        })
        .collect()
}

pub fn fetch_reviews_feed(
    jwt: &str,
    kind: &str,
    page: u32,
    proxy: &str,
) -> Result<Vec<ReviewItem>, String> {
    let path = if kind == "ranking" {
        "/api/v1/reviews/ranking"
    } else {
        "/api/v1/reviews/discover"
    };
    let extra = vec![
        ("page".to_string(), page.to_string()),
        ("limit".to_string(), "30".to_string()),
    ];
    let v = jd2_request("GET", path, &extra, &[], Some(jwt), proxy)?;
    let data = envelope_data(v)?;
    Ok(parse_review_items(&data))
}

#[derive(Clone, Debug, Default)]
pub struct PlaySource {
    pub name: String,
    pub url: String,
    pub resolution: String,
}

/// App `/api/v1/movies/{id}/play`（GET，失败时尝试 POST）。注意：VIP 校验仍在服务端。
pub fn fetch_play_sources(
    jwt: &str,
    movie_id: &str,
    proxy: &str,
) -> Result<Vec<PlaySource>, String> {
    let extra = vec![("type".to_string(), "censored".to_string())];
    let v = jd2_request(
        "GET",
        &format!("/api/v1/movies/{movie_id}/play"),
        &extra,
        &[],
        Some(jwt),
        proxy,
    )?;
    let data = match envelope_data(v) {
        Ok(d) => d,
        Err(e) if e.contains("Method") || e.contains("405") => {
            let v2 = jd2_request(
                "POST",
                &format!("/api/v1/movies/{movie_id}/play"),
                &extra,
                &[],
                Some(jwt),
                proxy,
            )?;
            envelope_data(v2)?
        }
        Err(e) => return Err(e),
    };
    let mut out = Vec::new();
    for key in [
        "play_sources",
        "sources",
        "streams",
        "play_urls",
        "urls",
        "items",
    ] {
        if let Some(arr) = data.get(key).and_then(|x| x.as_array()) {
            for s in arr {
                let url = if s.is_string() {
                    s.as_str().unwrap_or("").to_string()
                } else {
                    jstr(s, "url")
                        .if_empty_else(&jstr(s, "m3u8"))
                        .if_empty_else(&jstr(s, "play_url"))
                };
                if !url.is_empty() {
                    out.push(PlaySource {
                        name: {
                            let n = jstr(s, "title");
                            if n.is_empty() {
                                jstr(s, "name")
                            } else {
                                n
                            }
                        },
                        url,
                        resolution: jstr(s, "resolution"),
                    });
                }
            }
        }
    }
    if out.is_empty() {
        for key in ["url", "m3u8_url", "play_url", "hls_url"] {
            let u = jstr(&data, key);
            if u.starts_with("http") {
                out.push(PlaySource {
                    name: "主线路".into(),
                    url: u,
                    resolution: String::new(),
                });
                break;
            }
        }
    }
    Ok(out)
}

trait StrFallback {
    fn if_empty_else(self, other: &str) -> String;
}
impl StrFallback for String {
    fn if_empty_else(self, other: &str) -> String {
        if self.is_empty() {
            other.to_string()
        } else {
            self
        }
    }
}

pub fn fetch_notifications(
    jwt: &str,
    page: u32,
    proxy: &str,
) -> Result<(Vec<NotificationItem>, bool), String> {
    let extra = vec![
        ("page".to_string(), page.to_string()),
        ("limit".to_string(), "30".to_string()),
    ];
    let v = jd2_request(
        "GET",
        "/api/v2/users/notifications",
        &extra,
        &[],
        Some(jwt),
        proxy,
    )?;
    let data = envelope_data(v)?;
    let arr = first_array(&data, &["notifications", "items", "data", "list"]);
    let items = arr
        .iter()
        .map(|n| NotificationItem {
            id: jstr(n, "id"),
            title: {
                let t = jstr(n, "title");
                if t.is_empty() {
                    jstr(n, "subject")
                } else {
                    t
                }
            },
            content: {
                let c = jstr(n, "content");
                if !c.is_empty() {
                    c
                } else {
                    let b = jstr(n, "body");
                    if !b.is_empty() {
                        b
                    } else {
                        jstr(n, "message")
                    }
                }
            },
            date: {
                let d: String = jstr(n, "created_at").chars().take(16).collect();
                d.replace('T', " ")
            },
            is_read: n["read"].as_bool().unwrap_or(false)
                || ju64(n, "read") > 0
                || !matches!(jstr(n, "read_at").trim(), "" | "0" | "null"),
            url: {
                let u = jstr(n, "url");
                if u.is_empty() {
                    jstr(n, "href")
                } else {
                    u
                }
            },
        })
        .collect::<Vec<_>>();
    let has_more = crate::app_api::more_pages(&data, page, items.len(), 30);
    Ok((items, has_more))
}

#[derive(Clone, Debug, Default)]
pub struct NotificationItem {
    pub id: String,
    pub title: String,
    pub content: String,
    pub date: String,
    pub is_read: bool,
    pub url: String,
}

pub fn read_all_notifications(jwt: &str, proxy: &str) -> Result<String, String> {
    let v = jd2_request(
        "POST",
        "/api/v2/users/read_notifications",
        &[],
        &[],
        Some(jwt),
        proxy,
    )?;
    let data = envelope_data(v)?;
    Ok(if jstr(&data, "message").is_empty() {
        "已全部标为已读".to_string()
    } else {
        jstr(&data, "message")
    })
}

// ---------------------------------------------------------------------------
// 免 JWT 公开接口：资讯 / 帮助 / 磁力 App / 会员方案
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct ArticleItem {
    pub id: String,
    pub title: String,
    pub cover_url: String,
    pub author: String,
    pub category: String,
    pub released_at: String,
    pub content: String,
}

pub fn fetch_articles(page: u32, proxy: &str) -> Result<(Vec<ArticleItem>, bool), String> {
    let extra = vec![("page".to_string(), page.to_string())];
    let v = jd2_request("GET", "/api/v1/articles", &extra, &[], None, proxy)?;
    let data = envelope_data(v)?;
    let items: Vec<ArticleItem> = first_array(&data, &["articles"])
        .iter()
        .map(|a| ArticleItem {
            id: jstr(a, "id"),
            title: jstr(a, "title"),
            cover_url: jstr(a, "cover_url"),
            author: jstr(&a["author"], "name"),
            category: jstr(&a["category"], "name"),
            released_at: {
                let d: String = jstr(a, "released_at").chars().take(16).collect();
                d.replace('T', " ")
            },
            content: String::new(),
        })
        .collect();
    let has_more = crate::app_api::more_pages(&data, page, items.len(), 10);
    Ok((items, has_more))
}

pub fn fetch_article_detail(id: &str, proxy: &str) -> Result<ArticleItem, String> {
    // 路径兼容：/api/v1/articles/{id} 或带尾斜杠
    for path in [
        format!("/api/v1/articles/{id}"),
        format!("/api/v1/articles/"),
    ] {
        let extra = if path.ends_with('/') {
            vec![("id".to_string(), id.to_string())]
        } else {
            vec![]
        };
        if let Ok(v) = jd2_request("GET", &path, &extra, &[], None, proxy) {
            if let Ok(data) = envelope_data(v) {
                let a = if data.get("article").is_some() {
                    &data["article"]
                } else {
                    &data
                };
                if !jstr(a, "title").is_empty() {
                    let html = jstr(a, "content");
                    return Ok(ArticleItem {
                        id: jstr(a, "id"),
                        title: jstr(a, "title"),
                        cover_url: jstr(a, "cover_url"),
                        author: jstr(&a["author"], "name"),
                        category: jstr(&a["category"], "name"),
                        released_at: {
                            let d: String = jstr(a, "released_at").chars().take(16).collect();
                            d.replace('T', " ")
                        },
                        content: html_to_plain_text(&html),
                    });
                }
            }
        }
    }
    Err(format!("无法读取文章 {id} 的正文"))
}

/// 极简 HTML 转纯文本（保留段落换行与图片链接说明）。
pub fn html_to_plain_text(html: &str) -> String {
    let mut s = html.to_string();
    static BR_RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static TAG_RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static BLANK_RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let br = BR_RE
        .get_or_init(|| regex::Regex::new(r"(?i)<br\s*/?>|</p>|</div>|</li>|</h[1-6]>").unwrap());
    s = br.replace_all(&s, "\n").to_string();
    let tag = TAG_RE.get_or_init(|| regex::Regex::new(r"<[^>]+>").unwrap());
    s = tag.replace_all(&s, "").to_string();
    for (a, b) in [
        ("&nbsp;", " "),
        ("&amp;", "&"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
    ] {
        s = s.replace(a, b);
    }
    let blank = BLANK_RE.get_or_init(|| regex::Regex::new(r"\n{3,}").unwrap());
    blank.replace_all(&s, "\n\n").trim().to_string()
}

pub fn fetch_helps(proxy: &str) -> Result<Vec<(String, String)>, String> {
    let extra = vec![("category".to_string(), "general".to_string())];
    let v = jd2_request("GET", "/api/v1/helps", &extra, &[], None, proxy)?;
    let data = envelope_data(v)?;
    Ok(first_array(&data, &["helps"])
        .iter()
        .map(|h| (jstr(h, "question"), jstr(h, "answer")))
        .collect())
}

#[derive(Clone, Debug, Default)]
pub struct MagnetAppEntry {
    pub name: String,
    pub description: String,
    pub recommended: bool,
    pub links: Vec<(String, String)>,
}

pub fn fetch_magnet_apps(proxy: &str) -> Result<Vec<MagnetAppEntry>, String> {
    let v = jd2_request("GET", "/api/v1/magnet_apps", &[], &[], None, proxy)?;
    let data = envelope_data(v)?;
    Ok(first_array(&data, &["apps"])
        .iter()
        .map(|a| {
            let links = a["links"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .map(|l| (jstr(l, "text"), jstr(l, "href")))
                        .filter(|(t, h)| !h.is_empty() && !t.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            MagnetAppEntry {
                name: jstr(a, "name"),
                description: jstr(a, "description"),
                recommended: a
                    .get("recommended")
                    .and_then(|x| x.as_bool())
                    .unwrap_or(false),
                links,
            }
        })
        .collect())
}

#[derive(Clone, Debug, Default)]
pub struct PlanInfo {
    pub id: String,
    pub name: String,
    pub price: String,
    pub origin_price: String,
    pub days: u64,
    pub daily_fee: String,
    pub symbol: String,
    pub description: String,
}

#[derive(Clone, Debug, Default)]
pub struct PlansBundle {
    pub plan_message: String,
    pub unavailable_message: String,
    pub intros: Vec<(String, String)>,
    pub plans: Vec<PlanInfo>,
}

pub fn fetch_plans(version: &str, proxy: &str) -> Result<PlansBundle, String> {
    let path = format!("/api/{version}/plans");
    let v = jd2_request("GET", &path, &[], &[], None, proxy)?;
    let data = envelope_data(v)?;
    Ok(PlansBundle {
        plan_message: jstr(&data, "plan_message"),
        unavailable_message: jstr(&data, "unavailable_plan_message"),
        intros: data["intros"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|i| (jstr(i, "title"), jstr(i, "subtitle")))
                    .collect()
            })
            .unwrap_or_default(),
        plans: first_array(&data, &["plans"])
            .iter()
            .map(|p| PlanInfo {
                id: jstr(p, "id"),
                name: jstr(p, "name"),
                price: jstr(p, "price"),
                origin_price: jstr(p, "origin_price"),
                days: ju64(p, "days"),
                daily_fee: jstr(p, "daily_fee"),
                symbol: {
                    let s = jstr(p, "currency_symbol");
                    if s.is_empty() {
                        jstr(p, "currency_unit")
                    } else {
                        s
                    }
                },
                description: jstr(p, "description"),
            })
            .collect(),
    })
}

pub fn app_sleep_short() {
    std::thread::sleep(Duration::from_millis(150));
}

#[derive(Clone, Debug, Default)]
pub struct MagnetSearchHit {
    pub movie: MovieSummary,
    pub magnets: Vec<MagnetItem>,
}

/// 全站磁力搜索 `/api/v1/search_magnet`（需 App JWT）。同时兼容返回影片列表内嵌 magnets 或平铺 magnets 两种结构。
pub fn fetch_search_magnet(
    jwt: &str,
    q: &str,
    page: u32,
    web_base: &str,
    proxy: &str,
) -> Result<Vec<MagnetSearchHit>, String> {
    let extra = vec![
        ("q".to_string(), q.trim().to_string()),
        ("keyword".to_string(), q.trim().to_string()),
        ("page".to_string(), page.to_string()),
        ("limit".to_string(), "20".to_string()),
    ];
    let v = jd2_request(
        "GET",
        "/api/v1/search_magnet",
        &extra,
        &[],
        Some(jwt),
        proxy,
    )?;
    let data = envelope_data(v)?;
    Ok(parse_magnet_search_json(&data, web_base))
}

pub fn parse_magnet_search_json(data: &Value, web_base: &str) -> Vec<MagnetSearchHit> {
    let arr = first_array(
        data,
        &["movies", "items", "results", "search_magnet", "magnets"],
    );
    let mut out: Vec<MagnetSearchHit> = Vec::new();
    for it in arr {
        // 内嵌 magnets 在 movie / 对象自身里
        let mv = if it.get("movie").and_then(|x| x.get("id")).is_some() {
            &it["movie"]
        } else {
            it
        };
        let summary = match to_movie_summary(mv, web_base) {
            Some(s) => s,
            None => continue,
        };
        let mags_json = it
            .get("magnets")
            .and_then(|x| x.as_array())
            .or_else(|| mv.get("magnets").and_then(|x| x.as_array()));
        let mut magnets: Vec<MagnetItem> = Vec::new();
        if let Some(ma) = mags_json {
            for m in ma {
                let url = jstr(m, "url");
                if url.starts_with("magnet:") || url.starts_with("ed2k:") {
                    magnets.push(MagnetItem {
                        name: {
                            let n = jstr(m, "name");
                            if n.is_empty() {
                                jstr(m, "file_name")
                            } else {
                                n
                            }
                        },
                        url,
                        meta: jstr(m, "size"),
                        date: {
                            let d = jstr(m, "created_at");
                            if d.is_empty() {
                                jstr(m, "date")
                            } else {
                                d.chars().take(10).collect()
                            }
                        },
                        tags: Vec::new(),
                        size_mb: ju64(m, "size") as f64 / 1048576.0,
                        files: ju64(m, "files") as u32,
                    });
                }
            }
        } else if let Some(u) = it
            .get("magnet")
            .and_then(|x| x.as_str())
            .or_else(|| it.get("url").and_then(|x| x.as_str()))
        {
            if u.starts_with("magnet:") {
                magnets.push(MagnetItem {
                    name: jstr(it, "name"),
                    url: u.to_string(),
                    meta: jstr(it, "size"),
                    date: String::new(),
                    tags: Vec::new(),
                    size_mb: 0.0,
                    files: 0,
                });
            }
        }
        if let Some(ex) = out.iter_mut().find(|x| x.movie.id == summary.id) {
            for m in magnets {
                if !ex.magnets.iter().any(|y| y.url == m.url) {
                    ex.magnets.push(m);
                }
            }
        } else {
            out.push(MagnetSearchHit {
                movie: summary,
                magnets,
            });
        }
    }
    out
}

#[derive(Clone, Debug)]
pub struct FollowingTag {
    pub id: String,
    pub name: String,
}

/// 获取 App 关注的标签列表 `/api/v1/following_tags`（需 App JWT）。
pub fn fetch_following_tags(jwt: &str, proxy: &str) -> Result<Vec<FollowingTag>, String> {
    let v = jd2_request("GET", "/api/v1/following_tags", &[], &[], Some(jwt), proxy)?;
    let data = envelope_data(v)?;
    let arr = first_array(&data, &["tags", "following_tags", "items"]);
    Ok(arr
        .iter()
        .map(|t| {
            let inner = if t.get("tag").and_then(|x| x.get("id")).is_some() {
                &t["tag"]
            } else {
                t
            };
            FollowingTag {
                id: jstr(inner, "id"),
                name: {
                    let n = jstr(inner, "name");
                    if n.is_empty() {
                        jstr(inner, "name_zh")
                    } else {
                        n
                    }
                },
            }
        })
        .filter(|t| !t.id.is_empty())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn jwt_claims_decode() {
        // header {"alg":"HS256"} payload {"exp":1893456000,"username":"tester"}
        use base64::Engine;
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(b"{\"exp\":1893456000,\"username\":\"tester\"}");
        let token = format!("eyJhbGciOiJIUzI1NiJ9.{payload}.sig");
        let (exp, user) = decode_jwt_claims(&token);
        assert_eq!(exp, 1893456000);
        assert_eq!(user, "tester");
    }

    #[test]
    fn html_plain_text_cleans_tags() {
        let s = html_to_plain_text("<p>第一段&nbsp;文字</p><p>第二段 <b>加粗</b></p>");
        assert!(s.contains("第一段 文字"));
        assert!(s.contains("第二段 加粗"));
        assert!(!s.contains("<p>"));
    }

    #[test]
    fn jwt_edge_cases() {
        assert_eq!(decode_jwt_claims("not.a.valid.base64!.token").0, 0);
    }
}

/// 将筛选输入转为 App `movie_filter_by` 格式（`:t:<id>::::` / `:t:m::::` 磁链 / `:t:c::::` 字幕 / `:t:p::::` 播放）。
pub fn build_filter_tokens(input: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for part in input.split(|c: char| c == ',' || c == '|' || c.is_whitespace()) {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        let tok = if p.starts_with(":t:") {
            p.to_string()
        } else if p == "m" || p == "c" || p == "p" {
            format!(":t:{p}::::")
        } else if p.bytes().all(|b| b.is_ascii_digit()) {
            format!(":t:{p}::::")
        } else {
            continue;
        };
        if !out.contains(&tok) {
            out.push(tok);
        }
    }
    out.join("|")
}

/// 公开标签目录：汇总演员公开档案 `tags` 的标签 ID（无需 JWT）+ 已验证内置标签。
pub fn fetch_tag_catalog(proxy: &str, max_actors: usize) -> Vec<(String, String, u32)> {
    let mut map: std::collections::HashMap<String, (String, u32)> =
        std::collections::HashMap::new();
    for (id, name) in [
        ("18", "中出"),
        ("28", "單體作品"),
        ("330", "素人作品"),
        ("347", "4K"),
        ("65", "苗條"),
        ("97", "紀錄片"),
        ("24", "多P"),
        ("312", "美少女電影"),
        ("68", "潮吹"),
    ] {
        map.entry(id.to_string()).or_insert((name.to_string(), 1));
    }
    if let Ok(actors) = crate::app_api::fetch_actors_list("censored", 1, proxy) {
        for a in actors.into_iter().take(max_actors) {
            if let Ok(bio) = crate::app_api::fetch_actor_bio(&a.id, proxy) {
                for lk in &bio.tags {
                    let id = lk.url.clone();
                    let name = lk.name.split(" (").next().unwrap_or(&lk.name).to_string();
                    if !id.is_empty() {
                        let e = map.entry(id).or_insert((name, 0));
                        e.1 += 1;
                    }
                }
            }
        }
    }
    let mut list: Vec<(String, String, u32)> =
        map.into_iter().map(|(k, (n, c))| (k, n, c)).collect();
    list.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
    list
}

#[cfg(test)]
mod filter_token_tests {
    use super::*;
    #[test]
    fn filter_token_builder() {
        assert_eq!(
            build_filter_tokens("18, 330 m"),
            ":t:18::::|:t:330::::|:t:m::::"
        );
        assert_eq!(build_filter_tokens("18 18"), ":t:18::::");
        assert_eq!(build_filter_tokens(":t:c::::"), ":t:c::::");
    }

    #[test]
    fn search_v2_param_builder() {
        let to_map =
            |v: Vec<(String, String)>| v.into_iter().collect::<std::collections::HashMap<_, _>>();
        let m = to_map(build_search_v2_extra(
            "abc",
            "all",
            "all",
            "relevance",
            "all",
            1,
        ));
        assert_eq!(m.get("q").unwrap(), "abc");
        assert_eq!(m.get("type").unwrap(), "movie");
        assert_eq!(m.get("movie_type").unwrap(), "all");
        assert_eq!(m.get("movie_sort_by").unwrap(), "relevance");
        assert_eq!(m.get("movie_filter_by").unwrap(), "all");
        assert_eq!(m.get("limit").unwrap(), "24");
        let m2 = to_map(build_search_v2_extra("x", "cnsub", "0", "score", "all", 2));
        assert_eq!(m2.get("type").unwrap(), "movie");
        assert_eq!(m2.get("movie_filter_by").unwrap(), "subtitle");
        assert_eq!(m2.get("movie_sort_by").unwrap(), "score");
        assert_eq!(m2.get("movie_type").unwrap(), "0");
        assert_eq!(m2.get("page").unwrap(), "2");
        let m3 = to_map(build_search_v2_extra(
            "x",
            "actor",
            "all",
            "relevance",
            "all",
            1,
        ));
        assert_eq!(m3.get("type").unwrap(), "actor");
        assert!(!m3.contains_key("movie_sort_by"));
    }

    #[test]
    fn magnet_search_json_parse() {
        let j: Value = serde_json::from_str(r#"{"movies":[{"id":"z4m14b","number":"START-689","title":"t","magnets":[{"url":"magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567","name":"s"}]}]}"#).unwrap();
        let hits = parse_magnet_search_json(&j, "https://javdb.com");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].magnets.len(), 1);
    }
}
