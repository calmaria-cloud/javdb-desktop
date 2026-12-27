//! 以图搜片（`/api/v2/search_image`，需 App JWT）。
//!
//! 实测结论：
//! - 使用 `application/x-www-form-urlencoded` 表单字段 `image = base64(图片原始字节)` POST 可通过 JD2 签名验证；
//! - 服务端返回 `JWTVerificationError`（说明签名通过、需有效 App JWT）；
//! - multipart/form-data 不适用于 JD2 网关（实测返回 `InvalidSignature`）。
//! 图片上传前自动缩放至最大 900px 并转为 JPEG 压缩，控制请求体大小。

use base64::Engine;
use serde_json::Value;
use std::io::Cursor;

pub fn encode_image_for_search(path_or_bytes: &std::path::Path) -> Result<String, String> {
    let bytes = crate::image_cache::read_cached_image(path_or_bytes)?;
    encode_bytes_for_search(&bytes)
}

pub fn encode_bytes_for_search(raw: &[u8]) -> Result<String, String> {
    if raw.len() > crate::http_safety::MAX_IMAGE {
        return Err("图片文件过大，请选择 24 MiB 以内的图片".into());
    }
    let raw = crate::image_cache::decrypt_app_image(raw);
    let img = crate::image_cache::decode_image(&raw)?;
    let resized = if img.width() > 900 || img.height() > 900 {
        img.thumbnail(900, 900)
    } else {
        img
    };
    let mut buf: Vec<u8> = Vec::new();
    resized
        .to_rgb8()
        .write_to(&mut Cursor::new(&mut buf), image::ImageFormat::Jpeg)
        .map_err(|e| format!("JPEG 编码失败：{e}"))?;
    Ok(base64::engine::general_purpose::STANDARD.encode(&buf))
}

/// 从上传图片搜索相似影片（返回影片列表或需登录/其它错误）。
pub fn search_by_image(
    image_path: &std::path::Path,
    jwt: &str,
    web_base: &str,
    proxy: &str,
) -> Result<Vec<crate::model::MovieSummary>, String> {
    let b64 = encode_image_for_search(image_path)?;
    search_encoded(b64, jwt, web_base, proxy)
}

pub(crate) fn search_encoded(
    b64: String,
    jwt: &str,
    web_base: &str,
    proxy: &str,
) -> Result<Vec<crate::model::MovieSummary>, String> {
    if jwt.trim().is_empty() {
        return Err("以图搜片需要 App JWT 登录（设置与登录 → App JWT 登录）".into());
    }
    let form = vec![("image".to_string(), b64)];
    let v =
        crate::app_auth::jd2_request("POST", "/api/v2/search_image", &[], &form, Some(jwt), proxy)?;
    let data = match unwrap_envelope(v) {
        Ok(d) => d,
        Err(first_err) => {
            // 兼容部分网关要求 raw base64 参数名为 file 的情况（同样 urlencoded，签名兼容）
            if first_err.contains("Parameter") {
                let alt = vec![("file".to_string(), form[0].1.clone())];
                let v2 = crate::app_auth::jd2_request(
                    "POST",
                    "/api/v2/search_image",
                    &[],
                    &alt,
                    Some(jwt),
                    proxy,
                )?;
                unwrap_envelope(v2)?
            } else {
                return Err(first_err);
            }
        }
    };
    Ok(parse_search_image_results(&data, web_base))
}

fn unwrap_envelope(v: Value) -> Result<Value, String> {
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

fn jstr(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn ju64(v: &Value, k: &str) -> u64 {
    v.get(k)
        .and_then(|x| x.as_u64())
        .unwrap_or_else(|| jstr(v, k).parse().unwrap_or(0))
}

pub fn parse_search_image_results(data: &Value, web_base: &str) -> Vec<crate::model::MovieSummary> {
    let arr = data
        .get("movies")
        .or_else(|| data.get("results"))
        .or_else(|| data.get("items"))
        .or_else(|| data.get("search_results"))
        .and_then(|v| v.as_array());
    let mut out = Vec::new();
    if let Some(items) = arr {
        for it in items {
            let m = if it.get("movie").and_then(|x| x.get("id")).is_some() {
                &it["movie"]
            } else {
                it
            };
            let id = jstr(m, "id");
            let code = jstr(m, "number");
            if id.is_empty() && code.is_empty() {
                continue;
            }
            let score = jstr(m, "score").parse::<f32>().ok().filter(|s| *s > 0.0);
            let mut path = jstr(m, "path");
            if path.starts_with('/') {
                path = format!("{}{}", web_base.trim_end_matches('/'), path);
            } else if path.is_empty() {
                path = format!("{}/v/{}", web_base.trim_end_matches('/'), id);
            }
            let mc = ju64(m, "magnets_count") as u32;
            out.push(crate::model::MovieSummary {
                id: if id.is_empty() {
                    format!("code:{code}")
                } else {
                    id
                },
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
                tags: Vec::new(),
                has_magnet: mc > 0,
                magnets_count: mc,
                duration: ju64(m, "duration") as u32,
                can_play: false,
                actors: Vec::new(),
                maker: String::new(),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_and_parse_roundtrip() {
        // 生成一个纯色测试 JPEG
        let img = image::RgbImage::from_pixel(120, 80, image::Rgb([200, 100, 50]));
        let mut b = Cursor::new(Vec::new());
        img.write_to(&mut b, image::ImageFormat::Jpeg).unwrap();
        let b64 = encode_bytes_for_search(&b.into_inner()).unwrap();
        let dec = base64::engine::general_purpose::STANDARD
            .decode(&b64)
            .unwrap();
        assert_eq!(&dec[..2], &[0xFF, 0xD8]); // JPEG SOI

        let j: Value = serde_json::from_str(
            r#"{"movies":[{"id":"z4m14b","number":"START-689","title":"测试","magnets_count":6}]}"#,
        )
        .unwrap();
        let ms = parse_search_image_results(&j, "https://javdb.com");
        assert_eq!(ms.len(), 1);
        assert_eq!(ms[0].code, "START-689");
        assert_eq!(ms[0].path, "https://javdb.com/v/z4m14b");
    }
}
