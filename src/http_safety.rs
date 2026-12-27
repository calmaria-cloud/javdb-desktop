//! 将网页会话限制在用户配置的源。页面内容、导入记录、历史缓存均不构成信任依据。
use reqwest::blocking::Response;
use std::io::Read;
use url::Url;

pub(crate) const MAX_HTML: usize = 12 * 1024 * 1024;
pub(crate) const MAX_IMAGE: usize = 24 * 1024 * 1024;
pub(crate) const MAX_JSON: usize = 8 * 1024 * 1024;

fn valid_http(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
}

fn clean_input(raw: &str) -> Result<&str, String> {
    if raw.trim().is_empty()
        || raw.contains('\\')
        || raw.chars().any(char::is_control)
        || raw.trim().starts_with("//")
    {
        return Err("链接为空或含有不安全的字符".into());
    }
    Ok(raw.trim())
}

pub(crate) fn http_url(raw: &str) -> Result<Url, String> {
    Url::parse(clean_input(raw)?)
        .ok()
        .filter(valid_http)
        .ok_or_else(|| "仅支持不含用户名和密码的 HTTP(S) 地址".into())
}

pub(crate) fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => {
            ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|v| v.is_loopback())
        }
        Some(url::Host::Domain(domain)) => domain.trim_end_matches('.') == "localhost",
        _ => false,
    }
}

pub(crate) fn web_base(raw: &str) -> Result<Url, String> {
    let u = http_url(raw)?;
    if u.scheme() != "https" && !is_loopback(&u) {
        return Err("站点需使用 HTTPS，以保护网页登录凭据".into());
    }
    if u.query().is_some() || u.fragment().is_some() || u.path() != "/" {
        return Err("站点地址只需填写协议、域名和可选端口".into());
    }
    Ok(u)
}

pub(crate) fn site_url(base: &str, raw: &str) -> Result<String, String> {
    let base = web_base(base)?;
    let mut u = base
        .join(clean_input(raw)?)
        .map_err(|_| "无效的站内链接".to_string())?;
    if !valid_http(&u) || u.origin() != base.origin() {
        return Err("链接与当前站点不同源，已阻止发送登录信息".into());
    }
    u.set_fragment(None);
    Ok(u.into())
}

/// 历史记录会含有官网的绝对影片链接。切到镜像后，只复用影片标识，不转发原查询参数。
pub(crate) fn detail_url(base: &str, raw: &str) -> Result<String, String> {
    let base = web_base(base)?;
    let u = base
        .join(clean_input(raw)?)
        .map_err(|_| "无效的影片链接".to_string())?;
    let id = u
        .path()
        .trim_end_matches('/')
        .strip_prefix("/v/")
        .unwrap_or("");
    if !valid_http(&u)
        || id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        || (u.origin() != base.origin() && u.origin().ascii_serialization() != "https://javdb.com")
    {
        return Err("请选择当前站点的影片详情链接（/v/影片ID）".into());
    }
    site_url(base.as_str(), &format!("/v/{id}"))
}

/// 带凭据的客户端禁止跨源跳转（包括同一主机的协议或端口变更）。
pub(crate) fn site_redirects() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.error("站点重定向次数过多");
        }
        let target = attempt.url();
        if valid_http(target)
            && attempt
                .previous()
                .first()
                .is_some_and(|u| u.origin() == target.origin())
        {
            attempt.follow()
        } else {
            attempt.error("拒绝跨站重定向")
        }
    })
}

/// 对解压后的字节流实施上限，兼容分块传输和缺少 Content-Length 的响应。
pub(crate) fn read_limited(reader: impl Read, limit: usize) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    reader
        .take(limit as u64 + 1)
        .read_to_end(&mut body)
        .map_err(|e| format!("读取数据失败：{e}"))?;
    if body.len() > limit {
        return Err(format!("数据超过大小限制（{limit} 字节）"));
    }
    Ok(body)
}

pub(crate) fn response_bytes(response: Response, limit: usize) -> Result<Vec<u8>, String> {
    if response.content_length().is_some_and(|n| n > limit as u64) {
        return Err(format!("响应超过大小限制（{limit} 字节）"));
    }
    read_limited(response, limit)
}

pub(crate) fn response_text(response: Response, limit: usize) -> Result<String, String> {
    let bytes = response_bytes(response, limit)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_have_one_origin() {
        let base = "https://Example.test";
        assert_eq!(
            site_url(base, "/a?x=1#top").unwrap(),
            "https://example.test/a?x=1"
        );
        assert!(site_url(base, "https://example.test:443/a").is_ok());
        for raw in [
            "//other.test/x",
            r"/\other.test",
            "https://example.test@other.test/",
            "https://user@example.test",
            "https://example.test:444",
            "https://sub.example.test",
            "http://example.test",
            "file:///tmp/page",
            "javascript:alert(1)",
            "/a\r\nb",
        ] {
            assert!(site_url(base, raw).is_err(), "{raw:?}");
        }
        assert!(web_base("http://127.0.0.1:9000").is_ok());
        assert!(web_base("http://[::1]:9000/").is_ok());
        assert!(web_base("http://example.test/?q=localhost").is_err());
        assert!(web_base("https://user:pass@example.test/").is_err());
        assert_eq!(
            detail_url(base, "https://javdb.com/v/aB_4/?ref=x").unwrap(),
            "https://example.test/v/aB_4"
        );
        assert!(detail_url(base, "https://unsafe.javdb.com/v/abc").is_err());
        assert!(detail_url(base, "/v/a/b").is_err());
        assert!(detail_url(base, "/v/%2F").is_err());
    }

    #[test]
    fn read_limit_checks_actual_length() {
        assert_eq!(read_limited(&b"123"[..], 3).unwrap(), b"123");
        assert!(read_limited(&b"1234"[..], 3).is_err());
    }
}
