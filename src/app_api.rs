use crate::model::*;
use chacha20poly1305::aead::{rand_core::RngCore, OsRng};
use serde_json::Value;

fn random_nonce(len: usize) -> String {
    let mut bytes = vec![0u8; len.div_ceil(2)];
    OsRng.fill_bytes(&mut bytes);
    let mut nonce = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    nonce.truncate(len);
    nonce
}

/// 用户网页镜像和服务器动态下发的域名不能自行成为密码、令牌或图片上传的接收方。
fn trusted_account_origin(host: &str) -> bool {
    matches!(
        host,
        crate::domain_manager::DEFAULT_API_DOMAIN | crate::domain_manager::FALLBACK_WEB_DOMAIN
    )
}

pub(crate) fn more_pages(data: &Value, page: u32, len: usize, fallback_limit: usize) -> bool {
    let number = |v: &Value| {
        v.as_u64()
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
    };
    for meta in [data, &data["pagination"], &data["meta"]] {
        for key in ["has_more", "has_next", "has_next_page"] {
            if let Some(v) = meta.get(key) {
                if let Some(flag) = v.as_bool() {
                    return flag;
                }
                if let Some(n) = number(v) {
                    return n != 0;
                }
                if let Some(flag) = v.as_str().and_then(|s| s.parse::<bool>().ok()) {
                    return flag;
                }
            }
        }
        if let Some(next) = meta.get("next_page") {
            return match next {
                Value::Bool(b) => *b,
                Value::Null => false,
                _ => number(next).map_or_else(
                    || next.as_str().is_some_and(|s| !s.trim().is_empty()),
                    |n| n > page as u64,
                ),
            };
        }
        if let Some(last) = number(&meta["total_pages"]).or_else(|| number(&meta["last_page"])) {
            return (page as u64) < last;
        }
        if let Some(total) = number(&meta["total"]).or_else(|| number(&meta["total_count"])) {
            let limit = number(&meta["per_page"])
                .or_else(|| number(&meta["limit"]))
                .filter(|&n| n > 0)
                .unwrap_or(fallback_limit as u64);
            return (page as u64).saturating_mul(limit) < total;
        }
    }
    len >= fallback_limit
}

pub fn effective_app_proxy(proxy_arg: &str) -> String {
    if !proxy_arg.trim().is_empty() {
        return crate::config::normalize_proxy_scheme(proxy_arg);
    }
    // 若用户开启了自建 SSH 隧道，使用本地隧道端口
    let cfg = crate::config::load_config();
    if cfg.tunnel.enabled {
        return cfg.tunnel.proxy_url();
    }
    crate::config::normalize_proxy_scheme(&cfg.proxy)
}

fn build_signed_headers(
    method: &str,
    path: &str,
    qs: &str,
    body: &[u8],
    creds: &crate::device_store::DeviceCreds,
    jwt: Option<&str>,
) -> Vec<(String, String)> {
    let ts = crate::domain_manager::now_ts();
    let nonce = random_nonce(32);
    let sig = crate::device_store::jd2_sign(
        &creds.device_id,
        &creds.device_secret,
        method,
        path,
        qs,
        body,
        ts,
        &nonce,
    );
    let mut h = vec![
        ("X-JD-Device".into(), creds.device_id.clone()),
        ("X-JD-Ts".into(), ts.to_string()),
        ("X-JD-Nonce".into(), nonce),
        ("X-JD-Sign".into(), sig),
        ("Accept".into(), "application/json".into()),
        ("User-Agent".into(), "Dart/3.4 (dart:io)".into()),
        ("accept-language".into(), "zh-CN".into()),
    ];
    if let Some(t) = jwt {
        if !t.trim().is_empty() {
            h.push(("Authorization".into(), format!("Bearer {}", t.trim())));
        }
    }
    h
}

fn public_qs(extra: &[(String, String)], uuid: &str) -> String {
    let u = if uuid.trim().is_empty() {
        "00000000-0000-4000-8000-000000000000".to_string()
    } else {
        uuid.to_string()
    };
    let mut params: Vec<(String, String)> = vec![
        ("app_channel".into(), "official".into()),
        ("app_version".into(), "official".into()),
        ("app_version_number".into(), "1.9.46".into()),
        ("platform".into(), "android".into()),
        ("system_version".into(), "17".into()),
        ("device_model".into(), "Pixel 6".into()),
        ("device_name".into(), "Pixel".into()),
        ("device_uuid".into(), u),
    ];
    for (k, v) in extra {
        if !v.is_empty() {
            params.push((k.clone(), v.clone()));
        }
    }
    url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(params.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .finish()
}

/// 统一 JD2 签名请求（支持 GET / POST form），自动匿名注册设备、DeviceExpired 自动重注册、镜像域名回退。
pub fn jd2_call(
    method: &str,
    path: &str,
    extra: &[(String, String)],
    form: &[(String, String)],
    jwt: Option<&str>,
    proxy: &str,
) -> Result<Value, String> {
    let eff_proxy = effective_app_proxy(proxy);
    let prefer_dynamic = crate::config::load_config().prefer_dynamic_domains;
    let mut creds = crate::device_store::get_or_register(&eff_proxy)?;
    let mut hosts = if prefer_dynamic {
        crate::domain_manager::candidate_api_hosts()
    } else {
        crate::config::candidate_api_hosts()
    };
    if jwt.is_some() || !form.is_empty() || method == "POST" {
        hosts.retain(|host| trusted_account_origin(host));
    }
    if hosts.is_empty() {
        return Err("没有可用于本次请求的受信任 App 接口".into());
    }
    let body_bytes: Vec<u8> = if method == "POST" {
        url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(form.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .finish()
            .into_bytes()
    } else {
        Vec::new()
    };
    let mut last_err = String::new();
    let mut reregistered = false;
    let mut host_idx = 0usize;

    while host_idx < hosts.len().min(8) {
        let host = &hosts[host_idx];
        let uuid = if creds.device_uuid.is_empty() {
            creds.device_id.clone()
        } else {
            creds.device_uuid.clone()
        };
        let qs = public_qs(extra, &uuid);
        let headers = build_signed_headers(method, path, &qs, &body_bytes, &creds, jwt);
        let url = format!("{host}{path}?{qs}");
        let res = if method == "POST" {
            let mut h2 = headers.clone();
            h2.push((
                "Content-Type".into(),
                "application/x-www-form-urlencoded".into(),
            ));
            crate::device_store::http_post_bytes(&url, &h2, &body_bytes, &eff_proxy)
        } else {
            crate::device_store::http_get_text(&url, &headers, &eff_proxy)
        };
        match res {
            Ok(text) => {
                if prefer_dynamic && crate::domain_manager::is_domain_blocked_response(200, &text) {
                    if method == "POST" {
                        return Err("服务器未接受提交，请稍后核对结果".into());
                    }
                    crate::domain_manager::note_domain_failure(host);
                    last_err = format!("{host} 返回线路封锁（608）");
                    host_idx += 1;
                    continue;
                }
                let v: Value = match serde_json::from_str(&text) {
                    Ok(v) => v,
                    Err(e) => {
                        if method == "POST" {
                            return Err("提交结果无法解析，请核实后再操作".into());
                        }
                        if prefer_dynamic {
                            crate::domain_manager::note_domain_failure(host);
                        }
                        last_err = format!("{host} 返回非 JSON（{e}）");
                        host_idx += 1;
                        continue;
                    }
                };
                if prefer_dynamic
                    && (v["success"].as_bool() == Some(true) || v["success"].as_u64() == Some(1))
                {
                    crate::domain_manager::note_domain_success(host);
                }
                let action = v
                    .get("action")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_string();
                let msg = v
                    .get("message")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_string();
                // 设备凭据失效/过期：自动重注册并重放一次（自建 custom 凭据不重注册，直接提示）
                if creds.source == "anonymous"
                    && (action.eq_ignore_ascii_case("DeviceExpired")
                        || action.eq_ignore_ascii_case("InvalidDevice")
                        || action.eq_ignore_ascii_case("DeviceInvalid")
                        || crate::device_store::is_device_invalid_error(&action, &msg))
                    && !reregistered
                {
                    reregistered = true;
                    match crate::device_store::replace_device(&eff_proxy, Some(&creds)) {
                        Ok(nc) => {
                            creds = nc;
                            continue;
                        }
                        Err(e) => {
                            last_err = format!("设备过期后重新注册失败：{e}");
                            break;
                        }
                    }
                }
                return Ok(v);
            }
            Err(e) => {
                // 写请求发送后断线不能判定是否生效，禁止自动跨站重放或重复发送账号信息。
                if method == "POST"
                    || e.starts_with("HTTP 4")
                    || e.contains("限流")
                    || e.contains("代理地址无效")
                {
                    return Err(e);
                }
                if prefer_dynamic {
                    let code = e
                        .strip_prefix("HTTP ")
                        .and_then(|s| s.split(':').next())
                        .and_then(|n| n.trim().parse::<u16>().ok())
                        .unwrap_or(0);
                    if crate::domain_manager::should_rotate_domain(code)
                        || code >= 500
                        || e.starts_with("HTTP 请求失败")
                    {
                        crate::domain_manager::note_domain_failure(&host);
                    }
                }
                last_err = format!("{host} 请求失败：{e}");
                host_idx += 1;
            }
        }
    }
    Err(format!(
        "App API 网络请求失败（{last_err}）。请检查网络或代理设置，或切换官方镜像域名。"
    ))
}

pub fn jd2_get(path: &str, extra: &[(String, String)], proxy: &str) -> Result<Value, String> {
    let v = jd2_call("GET", path, extra, &[], None, proxy)?;
    let succ = v
        .get("success")
        .and_then(|s| s.as_u64())
        .map(|n| n == 1)
        .unwrap_or(false)
        || v.get("success").and_then(|s| s.as_bool()).unwrap_or(false);
    if !succ {
        let action = v.get("action").and_then(|s| s.as_str()).unwrap_or("Error");
        let msg = v
            .get("message")
            .and_then(|s| s.as_str())
            .unwrap_or("未知错误");
        return Err(format!("App API 错误 [{action}]：{msg}"));
    }
    Ok(v.get("data").cloned().unwrap_or(Value::Null))
}

fn jstr(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn ju64(v: &Value, key: &str) -> u64 {
    if let Some(n) = v.get(key).and_then(|x| x.as_u64()) {
        n
    } else {
        v.get(key)
            .and_then(|x| x.as_str())
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0)
    }
}

pub fn parse_movies_json(arr: &Value, web_base: &str) -> Vec<MovieSummary> {
    let mut out = Vec::new();
    if let Some(items) = arr.as_array() {
        for m in items {
            let id = jstr(m, "id");
            if id.is_empty() {
                continue;
            }
            let code = jstr(m, "number");
            let title = jstr(m, "title");
            let origin_title = jstr(m, "origin_title");
            let cover = {
                let t = jstr(m, "thumb_url");
                if t.is_empty() {
                    jstr(m, "cover_url")
                } else {
                    t
                }
            };
            let score = jstr(m, "score").parse::<f32>().ok().filter(|s| *s > 0.0);
            let has_cnsub = m
                .get("has_cnsub")
                .and_then(|b| b.as_bool())
                .unwrap_or(false);
            let can_play = m.get("can_play").and_then(|b| b.as_bool()).unwrap_or(false);
            let magnets_count = ju64(m, "magnets_count") as u32;
            let duration = ju64(m, "duration") as u32;
            let mut tags = Vec::new();
            if has_cnsub {
                tags.push("中字".to_string());
            }
            if can_play {
                tags.push("可播放".to_string());
            }
            out.push(MovieSummary {
                path: format!("{}/v/{}", web_base.trim_end_matches('/'), id),
                id,
                code,
                title,
                cover_url: cover,
                release_date: jstr(m, "release_date"),
                score,
                score_text: score.map(|s| format!("{s:.2}分")).unwrap_or_default(),
                tags,
                has_magnet: magnets_count > 0,
                magnets_count,
                duration,
                can_play,
                origin_title,
                actors: Vec::new(),
                maker: String::new(),
            });
        }
    }
    out
}

pub fn fetch_recommend(
    period: u32,
    web_base: &str,
    proxy: &str,
) -> Result<(u32, Vec<MovieSummary>), String> {
    let mut extra = vec![];
    if period > 0 {
        extra.push(("period".to_string(), period.to_string()));
    }
    let data = jd2_get("/api/v1/movies/recommend", &extra, proxy)?;
    let p = ju64(&data, "period") as u32;
    Ok((p, parse_movies_json(&data["movies"], web_base)))
}

pub fn fetch_recommend_periods(proxy: &str) -> Vec<(u32, String)> {
    if let Ok(data) = jd2_get("/api/v1/movies/recommend_periods", &[], proxy) {
        if let Some(arr) = data["periods"].as_array() {
            return arr
                .iter()
                .map(|v| {
                    let p = ju64(v, "period") as u32;
                    let d = jstr(v, "created_at");
                    let date: String = d.chars().take(10).collect();
                    (p, format!("第 {p} 期（{date}）"))
                })
                .collect();
        }
    }
    Vec::new()
}

pub fn fetch_latest(
    filter: &str,
    page: u32,
    web_base: &str,
    proxy: &str,
) -> Result<(Vec<MovieSummary>, bool), String> {
    let extra = vec![
        ("filter_by".to_string(), filter.to_string()),
        ("page".to_string(), page.to_string()),
        ("limit".to_string(), "20".to_string()),
    ];
    let data = jd2_get("/api/v1/movies/latest", &extra, proxy)?;
    let movies = parse_movies_json(&data["movies"], web_base);
    let has_next = more_pages(&data, page, movies.len(), 20);
    Ok((movies, has_next))
}

pub fn fetch_actors_groups(proxy: &str) -> Result<Vec<ActorGroup>, String> {
    let data = jd2_get("/api/v1/actors/recommend", &[], proxy)?;
    let conv = |key: &str| -> Vec<ActorItem> {
        data[key]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|a| ActorItem {
                        id: jstr(a, "id"),
                        name: jstr(a, "name"),
                        other_name: jstr(a, "other_name"),
                        avatar_url: jstr(a, "avatar_url"),
                        videos_count: ju64(a, "videos_count") as u32,
                        gender: ju64(a, "gender") as i32,
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    Ok(vec![
        ActorGroup {
            title: "🌟 新入驻演员".into(),
            items: conv("new_actors"),
        },
        ActorGroup {
            title: "🔥 本月热门演员".into(),
            items: conv("monthly_actors"),
        },
        ActorGroup {
            title: "✨ 官方推荐演员".into(),
            items: conv("recommend_actors"),
        },
    ])
}

pub fn fetch_actors_list(
    actor_type: &str,
    page: u32,
    proxy: &str,
) -> Result<Vec<ActorItem>, String> {
    let extra = vec![
        ("type".to_string(), actor_type.to_string()),
        ("page".to_string(), page.to_string()),
        ("limit".to_string(), "24".to_string()),
    ];
    let data = jd2_get("/api/v1/actors", &extra, proxy)?;
    Ok(data["actors"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .map(|a| ActorItem {
                    id: jstr(a, "id"),
                    name: jstr(a, "name"),
                    other_name: jstr(a, "other_name"),
                    avatar_url: jstr(a, "avatar_url"),
                    videos_count: ju64(a, "videos_count") as u32,
                    gender: ju64(a, "gender") as i32,
                })
                .collect()
        })
        .unwrap_or_default())
}

pub fn fetch_actor_bio(id: &str, proxy: &str) -> Result<ActorBio, String> {
    let data = jd2_get(&format!("/api/v1/actors/{id}"), &[], proxy)?;
    let a = &data["actor"];
    let tags = data["tags"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .map(|t| LinkItem {
                    name: format!("{} ({})", jstr(t, "name"), ju64(t, "videos_count")),
                    url: jstr(t, "id"),
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(ActorBio {
        id: jstr(a, "id"),
        name: jstr(a, "name"),
        other_name: jstr(a, "other_name"),
        avatar_url: jstr(a, "avatar_url"),
        birthday: jstr(a, "birthday"),
        age: jstr(a, "age"),
        blood_type: jstr(a, "blood_type"),
        height: jstr(a, "height"),
        bust: jstr(a, "bust"),
        cup: jstr(a, "cup"),
        waist: jstr(a, "waist"),
        hips: jstr(a, "hips"),
        birthplace: jstr(a, "birthplace"),
        twitter: jstr(a, "twitter_id"),
        instagram: jstr(a, "instagram_id"),
        videos_count: ju64(a, "videos_count") as u32,
        tags,
    })
}

/// App JSON 短评接口：免 JWT，带真实未打码用户名、该用户累计看过数、点赞数。
pub fn fetch_reviews_api(movie_id: &str, proxy: &str) -> Result<Vec<ReviewItem>, String> {
    let data = jd2_get(
        &format!("/api/v1/movies/{movie_id}/reviews"),
        &[
            ("limit".to_string(), "30".to_string()),
            ("page".to_string(), "1".to_string()),
        ],
        proxy,
    )?;
    static MAGNET_RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static ED2K_RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let magnet_re = MAGNET_RE
        .get_or_init(|| regex::Regex::new(r#"magnet:\?xt=[^\s<>"'，。、！？）】]+"#).unwrap());
    let mut out = Vec::new();
    if let Some(arr) = data["reviews"].as_array() {
        for r in arr {
            let content = jstr(r, "content");
            let mut magnets: Vec<String> = magnet_re
                .find_iter(&content)
                .map(|m| m.as_str().to_string())
                .collect();
            {
                let ed2k_re = ED2K_RE.get_or_init(|| {
                    regex::Regex::new(r"ed2k://\|file\|[^\s，。、！？）】]+").unwrap()
                });
                for m in ed2k_re.find_iter(&content) {
                    let s = m.as_str().to_string();
                    if !magnets.contains(&s) {
                        magnets.push(s);
                    }
                }
            }
            let created = jstr(r, "created_at");
            let date: String = created.chars().take(10).collect();
            out.push(ReviewItem {
                id: ju64(r, "id").to_string(),
                author: jstr(r, "username"),
                score: ju64(r, "score") as u32,
                date,
                likes: ju64(r, "likes_count") as u32,
                content,
                like_url: String::new(),
                magnets,
                watched_count: ju64(r, "watched_count") as u32,
                status_title: jstr(r, "status_title"),
            });
        }
    }
    Ok(out)
}

pub fn fetch_related_lists(movie_id: &str, proxy: &str) -> Result<Vec<PublicListInfo>, String> {
    let data = jd2_get(
        "/api/v1/lists/related",
        &[
            ("movie_id".to_string(), movie_id.to_string()),
            ("page".to_string(), "1".to_string()),
        ],
        proxy,
    )?;
    Ok(data["lists"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .map(|l| PublicListInfo {
                    id: jstr(l, "id"),
                    name: jstr(l, "name"),
                    movies_count: ju64(l, "movies_count") as u32,
                    views_count: ju64(l, "views_count") as u32,
                    collections_count: ju64(l, "collections_count") as u32,
                })
                .collect()
        })
        .unwrap_or_default())
}

pub fn fetch_startup_meta(proxy: &str) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut hot = Vec::new();
    let mut magnet_kw = Vec::new();
    if let Ok(d) = jd2_get("/api/v1/startup", &[], proxy) {
        if let Some(a) = d["recent_keywords"].as_array() {
            hot = a
                .iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .take(24)
                .collect();
        }
        if let Some(a) = d["recent_magnet_keywords"].as_array() {
            magnet_kw = a
                .iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .take(16)
                .collect();
        }
    }
    let mut domains = Vec::new();
    fn collect_urls(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Array(arr) => {
                for item in arr {
                    collect_urls(item, out);
                }
            }
            Value::Object(_) => {
                let url = jstr(v, "url");
                if url.starts_with("https://javdb") && !url.contains("app.") && !out.contains(&url)
                {
                    out.push(url);
                }
            }
            _ => {}
        }
    }
    if let Ok(d) = jd2_get("/api/v1/about", &[], proxy) {
        collect_urls(&d, &mut domains);
    }
    if domains.is_empty() {
        domains.push("https://javdb.com".to_string());
    }
    (hot, magnet_kw, domains)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pagination_honors_explicit_metadata_then_requested_page_size() {
        assert!(!more_pages(&json!({"current_page":2}), 2, 2, 10));
        assert!(!more_pages(&json!({}), 1, 29, 30));
        assert!(more_pages(&json!({}), 1, 30, 30));
        assert!(more_pages(&json!({"has_more":1}), 1, 3, 30));
        assert!(!more_pages(&json!({"has_more":false}), 1, 30, 30));
        assert!(!more_pages(
            &json!({"pagination":{"next_page":null}}),
            2,
            20,
            20
        ));
        assert!(more_pages(&json!({"meta":{"total_pages":"4"}}), 2, 3, 20));
        assert!(!more_pages(&json!({"total":60}), 2, 30, 30));
    }

    #[test]
    fn account_requests_exclude_dynamic_hosts() {
        assert!(trusted_account_origin(
            crate::domain_manager::DEFAULT_API_DOMAIN
        ));
        for h in [
            "https://javdb.com.example",
            "http://javdb.com",
            "https://javdb.com:444",
            "https://site.invalid",
        ] {
            assert!(!trusted_account_origin(h));
        }
        assert_eq!(random_nonce(32).len(), 32);
    }
}
