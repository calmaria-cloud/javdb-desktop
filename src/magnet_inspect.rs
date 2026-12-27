//! 磁力在线「验车」模块（基于 WhatsLink 公开接口）。
//!
//! 接口与响应结构参考开源项目 JHS（MIT License, Copyright Teamper）的
//! `src/integrations/whatslink/manifest.js` 与 `parser.js`，并结合真实线上请求核对。
//!
//! ## 接口实测结论（2026-12-26）
//! - 接口：`GET https://whatslink.info/api/v1/link?url=<urlencoded magnet URI>`
//! - 鉴权：无需登录、Cookie、CSRF 或 Token，支持匿名跨域调用（`Access-Control-Allow-Origin: *`）。
//!   无 Cookie 时需带常规浏览器 `User-Agent` 与 `Accept: application/json`。
//! - 直连可达：中国大陆本机网络可直连（Cloudflare 节点），无需代理；若调用方传入非空
//!   `proxy`（如 `http://127.0.0.1:7897`），则通过 `reqwest::Proxy::all` 走指定代理。
//! - 限流：官方说明匿名调用按域名/IP 配额限制；触发限流时返回 HTTP 429 或 JSON `code: 429`。
//! - 返回字段：扁平 JSON `{ error, type, file_type, name, size, count, screenshots }`。
//!   - `screenshots` 为 `[{"time":0,"screenshot":"https://whatslink.link/image/<32hex>"}]`，
//!     也可能为字符串数组或 `null`。
//!   - 注意：WhatsLink 公开接口**不提供多文件种子的逐文件路径/大小清单**，仅提供聚合
//!     `name`、`size`、`count` 与截图。对于 `type == "FILE"`（单文件，`count == 1`），本模块
//!     用真实 `name`/`size` 合成 1 条 `TorrentFile`；对于多文件目录（`FOLDER`）`files` 为空，
//!     `summary_lines` 会给出明确说明而不是伪造文件名。若上游未来在 `files` 字段返回明细，
//!     本模块会自动解析并清洗展示。
//!   - 未收录的磁力返回 HTTP 200 且 `size == 0`、`type == "UNKNOWN"`、`screenshots: null`、
//!     `name` 回填哈希本身；本模块将其识别为「未收录」错误，避免 UI 展示误导信息。
//! - 截图：URL 形如 `https://whatslink.link/image/<32hex>`，`GET` 直接返回 `image/jpeg`
//!   字节，无需额外 Cookie/Referer（不支持 HEAD，HEAD 会返回 404）。`fetch_image_bytes`
//!   仍会透传可选 Referer，并在返回前用 `image::load_from_memory` 验证 + 重编码为 PNG。

use serde::{Deserialize, Deserializer, Serialize};
use std::io::Read;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const API_URL: &str = "https://whatslink.info/api/v1/link";
const PROVIDER_NAME: &str = "whatslink";
const CHROME_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const TIMEOUT_SECS: u64 = 30;
const CACHE_TTL_SECS: u64 = 7 * 24 * 3600;
const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TorrentFile {
    /// 末级文件名（已清洗 HTML/控制字符/路径分隔符）。
    pub name: String,
    /// 相对路径（统一使用 `/` 分隔，已去除 `..` 等不安全段）。
    pub path: String,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MagnetInspectResult {
    pub infohash: String,
    pub name: String,
    pub total_size: u64,
    /// 上游 `count` 报告的文件总数（单文件为 1；多文件目录可能大于 `files.len()`，因为公开接口不提供逐文件清单）。
    #[serde(default)]
    pub file_count: u64,
    pub files: Vec<TorrentFile>,
    pub screenshots: Vec<String>,
    pub cached: bool,
    pub provider: String,
    pub fetched_at: u64,
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn build_client(proxy: &str) -> Result<reqwest::blocking::Client, String> {
    let mut builder = reqwest::blocking::Client::builder()
        .user_agent(CHROME_UA)
        .timeout(Duration::from_secs(TIMEOUT_SECS))
        .redirect(reqwest::redirect::Policy::limited(5));
    let proxy = proxy.trim();
    if !proxy.is_empty() {
        let p = reqwest::Proxy::all(proxy).map_err(|e| format!("代理地址无效 ({proxy}): {e}"))?;
        builder = builder.proxy(p);
    }
    builder
        .build()
        .map_err(|e| format!("HTTP 客户端初始化失败: {e}"))
}

// ---------------------------------------------------------------------------
// infohash 提取（40 位 hex / 32 位 base32 / magnet URI）
// ---------------------------------------------------------------------------

fn is_hex_40(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn decode_base32_hash(s: &str) -> Option<String> {
    let clean = s.trim().trim_end_matches('=');
    if clean.len() != 32 {
        return None;
    }
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    let mut out = Vec::with_capacity(20);
    for b in clean.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a',
            b'2'..=b'7' => b - b'2' + 26,
            _ => return None,
        };
        buf = (buf << 5) | u32::from(val);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1u32 << bits).saturating_sub(1);
        }
    }
    if out.len() != 20 {
        return None;
    }
    Some(hex_lower(&out))
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

fn normalize_btih_value(raw: &str) -> Option<String> {
    let s = raw
        .trim()
        .trim_matches(|c: char| c == '"' || c == '\'' || c == '<' || c == '>');
    if is_hex_40(s) {
        return Some(s.to_ascii_lowercase());
    }
    decode_base32_hash(s)
}

/// 从完整 magnet URI、`urn:btih:` URN 或裸哈希提取小写 40 位 hex infohash。
/// 支持大小写不敏感的 `xt=urn:btih:`、`&amp;` 分隔符、URL 百分号编码与多个 `xt` 参数。
pub fn extract_infohash(magnet_or_hash: &str) -> Option<String> {
    let s = magnet_or_hash
        .trim()
        .trim_matches(|c: char| c == '"' || c == '\'' || c == '<' || c == '>')
        .trim();
    if s.is_empty() {
        return None;
    }
    // 裸字符串可能附带空白后的说明文字，先尝试整体匹配，再尝试首个 token。
    if let Some(h) = normalize_btih_value(s) {
        return Some(h);
    }
    if let Some(token) = s.split_whitespace().next() {
        if let Some(h) = normalize_btih_value(token) {
            return Some(h);
        }
    }

    // 去掉 magnet: 前缀，提取 ? 或 : 后的查询串
    let lower = s.to_ascii_lowercase();
    let query: String = if let Some(rest) = lower.strip_prefix("magnet:") {
        let orig_rest = &s[s.len() - rest.len()..];
        let orig_rest = orig_rest.trim_start_matches('?');
        orig_rest.replace("&amp;", "&")
    } else if let Some(rest) = lower.strip_prefix("urn:btih:") {
        return normalize_btih_value(&s[s.len() - rest.len()..]);
    } else if let Some(pos) = lower.find("xt=urn:btih:") {
        // 容错：输入为 `foo&xt=urn:btih:...` 片段
        let from = &s[pos..];
        format!("xt={}", &from[3..]).replace("&amp;", "&")
    } else if let Some(pos) = lower.find('?') {
        s[pos + 1..].replace("&amp;", "&")
    } else {
        return None;
    };

    for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
        if k.eq_ignore_ascii_case("xt") {
            let vl = v.to_ascii_lowercase();
            if let Some(idx) = vl.find("urn:btih:") {
                if let Some(h) = normalize_btih_value(&v[idx + 9..]) {
                    return Some(h);
                }
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// 字符串 / 文件名清洗（去 HTML 标签、脚本块、实体、控制字符、路径穿越段）
// ---------------------------------------------------------------------------

fn strip_tag_blocks(input: &str, tag: &str) -> String {
    let open_pat = format!("<{tag}");
    let close_pat = format!("</{tag}>");
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find(&open_pat) {
        let start = pos + rel;
        // 确保是 `<script>` 或 `<script ...>` 而非 `<scripture>`
        let after_open = lower.as_bytes().get(start + open_pat.len()).copied();
        if !matches!(
            after_open,
            Some(b'>') | Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r')
        ) {
            out.push_str(&input[pos..start + open_pat.len()]);
            pos = start + open_pat.len();
            continue;
        }
        out.push_str(&input[pos..start]);
        if let Some(crel) = lower[start..].find(&close_pat) {
            pos = start + crel + close_pat.len();
        } else {
            pos = input.len();
            break;
        }
    }
    out.push_str(&input[pos..]);
    out
}

fn strip_all_tags(input: &str) -> String {
    let no_script = strip_tag_blocks(input, "script");
    let no_style = strip_tag_blocks(&no_script, "style");
    let mut out = String::with_capacity(no_style.len());
    let mut in_tag = false;
    for c in no_style.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

fn decode_basic_entities(s: &str) -> String {
    // 先解码非 &amp; 的实体，最后解码 &amp; 避免二次展开
    s.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn is_unsafe_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{200b}'..='\u{200f}'
                | '\u{feff}'
                | '\u{fffd}'
        )
}

fn sanitize_plain_name(raw: &str, max_chars: usize) -> String {
    let stripped = decode_basic_entities(&strip_all_tags(raw));
    let filtered: String = stripped
        .chars()
        .map(|c| {
            if is_unsafe_char(c) || matches!(c, '<' | '>' | '/' | '\\') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let collapsed = filtered.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed
        .trim_matches(|c: char| c == ' ' || c == '/' || c == '\\')
        .trim_end_matches('.')
        .to_string();
    if trimmed == "." || trimmed == ".." {
        return String::new();
    }
    trimmed.chars().take(max_chars).collect()
}

fn sanitize_rel_path(raw_path: &str, fallback_name: &str, size: u64) -> Option<TorrentFile> {
    let normalized = raw_path.replace('\\', "/");
    let mut parts: Vec<String> = Vec::new();
    for seg in normalized.split('/') {
        let seg_clean = sanitize_plain_name(seg, 120);
        if seg_clean.is_empty() || seg_clean == "." {
            continue;
        }
        if seg_clean == ".." {
            let _ = parts.pop();
            continue;
        }
        // 去掉 Windows 盘符前缀（如 `C:`）
        if seg_clean.len() == 2 && seg_clean.ends_with(':') {
            continue;
        }
        parts.push(seg_clean);
    }
    if parts.is_empty() {
        let name = sanitize_plain_name(fallback_name, 160);
        if name.is_empty() {
            return None;
        }
        return Some(TorrentFile {
            path: name.clone(),
            name,
            size,
        });
    }
    // 限制总路径长度，从后往前保留末级文件名
    let mut path = parts.join("/");
    while path.chars().count() > 300 && parts.len() > 1 {
        parts.remove(0);
        path = parts.join("/");
    }
    if path.chars().count() > 300 {
        path = path.chars().skip(path.chars().count() - 300).collect();
    }
    let name = parts.last().cloned().unwrap_or_default();
    Some(TorrentFile { name, path, size })
}

// ---------------------------------------------------------------------------
// WhatsLink JSON 解析
// ---------------------------------------------------------------------------

fn de_flex_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(match v {
        serde_json::Value::Number(n) => n
            .as_u64()
            .or_else(|| n.as_f64().map(|f| f.max(0.0) as u64))
            .unwrap_or(0),
        serde_json::Value::String(s) => s.trim().parse::<u64>().unwrap_or(0),
        _ => 0,
    })
}

fn de_screenshots<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(extract_screenshots_from_value(&v))
}

fn extract_screenshots_from_value(v: &serde_json::Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let arr = match v {
        serde_json::Value::Array(a) => a,
        _ => return out,
    };
    for item in arr {
        let candidate = match item {
            serde_json::Value::String(s) => s.as_str(),
            serde_json::Value::Object(map) => map
                .get("screenshot")
                .or_else(|| map.get("url"))
                .and_then(|x| x.as_str())
                .unwrap_or(""),
            _ => "",
        };
        let trimmed = candidate.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(u) = url::Url::parse(trimmed) {
            if matches!(u.scheme(), "http" | "https") && u.host_str().is_some() {
                let href = u.to_string();
                if !out.contains(&href) {
                    out.push(href);
                }
            }
        }
    }
    out
}

#[derive(Debug, Deserialize)]
struct RawFile {
    #[serde(default)]
    name: serde_json::Value,
    #[serde(default)]
    path: serde_json::Value,
    #[serde(default, deserialize_with = "de_flex_u64")]
    size: u64,
}

fn de_raw_files<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<RawFile>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(match serde_json::from_value::<Vec<RawFile>>(v) {
        Ok(list) => list,
        Err(_) => Vec::new(),
    })
}

fn json_val_str(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p.as_str())
            .collect::<Vec<_>>()
            .join("/"),
        _ => String::new(),
    }
}

#[derive(Debug, Deserialize)]
struct RawWhatsLink {
    #[serde(default)]
    error: serde_json::Value,
    #[serde(default)]
    code: Option<serde_json::Value>,
    #[serde(default)]
    r#type: String,
    #[serde(default)]
    name: String,
    #[serde(default, deserialize_with = "de_flex_u64")]
    size: u64,
    #[serde(default, deserialize_with = "de_flex_u64")]
    count: u64,
    #[serde(default, deserialize_with = "de_screenshots")]
    screenshots: Vec<String>,
    #[serde(default, deserialize_with = "de_raw_files")]
    files: Vec<RawFile>,
}

fn json_error_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.trim().to_string(),
        serde_json::Value::Object(m) => m
            .get("message")
            .or_else(|| m.get("msg"))
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim()
            .to_string(),
        _ => String::new(),
    }
}

fn is_rate_limited(status: Option<u16>, raw: Option<&RawWhatsLink>) -> bool {
    if status == Some(429) {
        return true;
    }
    if let Some(r) = raw {
        if let Some(code) = &r.code {
            if code.as_u64() == Some(429) || code.as_str() == Some("429") {
                return true;
            }
        }
        let err = json_error_text(&r.error).to_ascii_lowercase();
        if err.contains("too many") || err.contains("rate limit") || err.contains("429") {
            return true;
        }
    }
    false
}

fn parse_whatslink_response(
    infohash: &str,
    body: &[u8],
    http_status: u16,
) -> Result<MagnetInspectResult, String> {
    if http_status == 429 {
        return Err("WhatsLink 请求过于频繁（HTTP 429），请稍后重试".to_string());
    }
    if http_status == 404 {
        return Err("WhatsLink 未收录该磁力资源（HTTP 404）".to_string());
    }
    if !(200..300).contains(&http_status) {
        let preview: String = String::from_utf8_lossy(body).chars().take(160).collect();
        if body.windows(7).any(|w| w.eq_ignore_ascii_case(b"cloudfl"))
            || preview.contains("Just a moment")
        {
            return Err(format!(
                "WhatsLink 被 Cloudflare 拦截（HTTP {http_status}），请稍后重试或配置代理"
            ));
        }
        return Err(format!("WhatsLink HTTP {http_status}: {preview}"));
    }

    let root: serde_json::Value =
        serde_json::from_slice(body).map_err(|e| format!("WhatsLink 响应不是有效 JSON: {e}"))?;
    let payload = if let Some(data) = root
        .get("data")
        .filter(|d| d.is_object() && (d.get("size").is_some() || d.get("name").is_some()))
    {
        data.clone()
    } else {
        root
    };
    let raw: RawWhatsLink =
        serde_json::from_value(payload).map_err(|e| format!("WhatsLink 响应结构解析失败: {e}"))?;

    if is_rate_limited(Some(http_status), Some(&raw)) {
        return Err("WhatsLink 请求过于频繁（限流），请稍后重试".to_string());
    }
    let err_text = json_error_text(&raw.error);
    if !err_text.is_empty() {
        return Err(format!("WhatsLink 返回错误: {err_text}"));
    }

    let clean_resource_name = sanitize_plain_name(&raw.name, 300);
    let mut files: Vec<TorrentFile> = raw
        .files
        .iter()
        .filter_map(|rf| {
            let name_s = json_val_str(&rf.name);
            let path_s = json_val_str(&rf.path);
            let base = if !path_s.trim().is_empty() {
                path_s
            } else {
                name_s.clone()
            };
            sanitize_rel_path(&base, &name_s, rf.size)
        })
        .collect();

    if files.is_empty() {
        // 单文件种子（type == "FILE" 或 count == 1 且 size > 0）可用真实名称与大小给出一条明细
        let is_single = raw.r#type.eq_ignore_ascii_case("FILE") || (raw.count == 1 && raw.size > 0);
        if is_single && raw.size > 0 && !clean_resource_name.is_empty() {
            if let Some(tf) =
                sanitize_rel_path(&clean_resource_name, &clean_resource_name, raw.size)
            {
                files.push(tf);
            }
        }
    }

    let total_size = if raw.size > 0 {
        raw.size
    } else {
        files.iter().map(|f| f.size).sum()
    };

    // 未收录判定：WhatsLink 对未知哈希返回 size=0、type=UNKNOWN、screenshots=null、name=哈希本身
    let looks_unknown =
        raw.r#type.eq_ignore_ascii_case("UNKNOWN") || (raw.count == 0 && total_size == 0);
    if total_size == 0 && files.is_empty() && raw.screenshots.is_empty() && looks_unknown {
        return Err(format!(
            "WhatsLink 未收录该资源（{infohash}），暂无元数据与截图"
        ));
    }
    if total_size == 0 && files.is_empty() && raw.screenshots.is_empty() {
        return Err(format!(
            "WhatsLink 未返回有效元数据（{infohash}），该链接可能未被收录"
        ));
    }

    let name = if !clean_resource_name.is_empty() {
        clean_resource_name
    } else if let Some(first) = files.first() {
        first.name.clone()
    } else {
        infohash.to_string()
    };

    let file_count = if raw.count > 0 {
        raw.count
    } else {
        files.len() as u64
    };
    Ok(MagnetInspectResult {
        infohash: infohash.to_ascii_lowercase(),
        name,
        total_size,
        file_count,
        files,
        screenshots: raw.screenshots,
        cached: false,
        provider: PROVIDER_NAME.to_string(),
        fetched_at: now_unix(),
    })
}

/// 在线查询 WhatsLink（30s 超时，`proxy` 非空时走该代理），不读写本地缓存。
pub fn inspect_magnet(magnet_or_hash: &str, proxy: &str) -> Result<MagnetInspectResult, String> {
    let infohash = extract_infohash(magnet_or_hash)
        .ok_or_else(|| "无效的磁力链接或 infohash（需 40 位 hex 或 32 位 base32）".to_string())?;
    let client = build_client(proxy)?;
    let magnet_uri = format!("magnet:?xt=urn:btih:{infohash}");
    let resp = client
        .get(API_URL)
        .header(reqwest::header::ACCEPT, "application/json")
        .header(reqwest::header::REFERER, "https://whatslink.info/")
        .query(&[("url", magnet_uri.as_str())])
        .send()
        .map_err(|e| {
            if e.is_timeout() {
                format!("WhatsLink 请求超时（{TIMEOUT_SECS}s），可尝试配置代理后重试: {e}")
            } else {
                format!("WhatsLink 网络请求失败（可尝试代理）: {e}")
            }
        })?;
    let status = resp.status().as_u16();
    let body = resp
        .bytes()
        .map_err(|e| format!("读取 WhatsLink 响应失败: {e}"))?;
    parse_whatslink_response(&infohash, &body, status)
}

// ---------------------------------------------------------------------------
// 本地缓存（系统临时目录，7 天 TTL）
// ---------------------------------------------------------------------------

pub fn cache_dir() -> PathBuf {
    std::env::temp_dir().join("JavDBDesktop-inspect-cache")
}

fn cache_file_path(infohash: &str) -> Option<PathBuf> {
    let hash = extract_infohash(infohash)?;
    Some(cache_dir().join(format!("{hash}.json")))
}

fn is_cache_fresh(fetched_at: u64) -> bool {
    if fetched_at == 0 {
        return false;
    }
    let now = now_unix();
    if fetched_at > now + 3600 {
        return false;
    }
    now.saturating_sub(fetched_at) <= CACHE_TTL_SECS
}

/// 读取未过期的本地缓存（7 天 TTL），返回时 `cached = true`。
pub fn load_cached(infohash: &str) -> Option<MagnetInspectResult> {
    let path = cache_file_path(infohash)?;
    let bytes = std::fs::read(&path).ok()?;
    let mut res: MagnetInspectResult = serde_json::from_slice(&bytes).ok()?;
    if !is_cache_fresh(res.fetched_at) {
        let _ = std::fs::remove_file(&path);
        return None;
    }
    res.cached = true;
    Some(res)
}

/// 将结果写入本地缓存目录 `<temp>/JavDBDesktop-inspect-cache/<40hex>.json`（原子替换）。
pub fn save_cache(res: &MagnetInspectResult) {
    let Some(path) = cache_file_path(&res.infohash) else {
        return;
    };
    let Some(dir) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let Ok(bytes) = serde_json::to_vec_pretty(res) else {
        return;
    };
    let tmp = dir.join(format!(".{}.tmp", res.infohash));
    if std::fs::write(&tmp, &bytes).is_ok() {
        if std::fs::rename(&tmp, &path).is_ok() {
            return;
        }
        let _ = std::fs::remove_file(&tmp);
    }
    let _ = std::fs::write(&path, &bytes);
}

/// 优先命中 7 天内未过期缓存（命中时 `cached = true`），未命中则请求网络并落盘。
pub fn inspect_magnet_cached(
    magnet_or_hash: &str,
    proxy: &str,
) -> Result<MagnetInspectResult, String> {
    let infohash = extract_infohash(magnet_or_hash)
        .ok_or_else(|| "无效的磁力链接或 infohash（需 40 位 hex 或 32 位 base32）".to_string())?;
    if let Some(res) = load_cached(&infohash) {
        return Ok(res);
    }
    let res = inspect_magnet(&infohash, proxy)?;
    save_cache(&res);
    Ok(res)
}

// ---------------------------------------------------------------------------
// 摘要展示辅助
// ---------------------------------------------------------------------------

/// 人类可读体积（1024 进制），如 `1.42 GB`、`860.00 MB`、`512 B`。
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut val = bytes as f64 / 1024.0;
    let mut unit = 1usize;
    while val >= 1024.0 && unit < UNITS.len() - 1 {
        val /= 1024.0;
        unit += 1;
    }
    format!("{val:.2} {}", UNITS[unit])
}

/// 规划截图画廊合并列表与真正需要发起下载的 URL 队列。
/// `existing` 为 `(url, 是否已成功加载图片字节)`；已在 `existing` 中但尚未加载的占位仍会被加入待下载队列，
/// 避免「占位已建但没发起下载」导致永久显示加载中。
pub fn plan_shot_fetch_queue(
    existing: &[(String, bool)],
    all_urls: &[String],
    max_count: usize,
) -> (Vec<String>, Vec<String>) {
    let mut merged_urls: Vec<String> = Vec::new();
    let mut need_fetch: Vec<String> = Vec::new();
    for u in all_urls.iter().take(max_count) {
        if let Some((_, loaded)) = existing.iter().find(|(k, _)| k == u) {
            if *loaded {
                merged_urls.push(u.clone());
                continue;
            }
        }
        merged_urls.push(u.clone());
        need_fetch.push(u.clone());
    }
    (merged_urls, need_fetch)
}

/// 生成文件列表行字符串（按大小降序、同大小按路径升序，每行带人类可读体积）。
/// `max_files` 为最多输出的文件行数（0 表示不限制）；超出时追加一行省略提示。
/// 若 `files` 为空（WhatsLink 多文件打包仅返回聚合大小/数量与截图），返回一行聚合摘要。
pub fn summary_lines(r: &MagnetInspectResult, max_files: usize) -> Vec<String> {
    if r.files.is_empty() {
        let mut lines = Vec::new();
        if r.file_count > 0 {
            lines.push(format!(
                "文件数量：{}（公开接口未提供逐文件清单时仅展示总览）",
                r.file_count
            ));
        }
        lines.push(format!(
            "总大小 {} · 资源名：{} · 截图 {} 张",
            human_size(r.total_size),
            r.name,
            r.screenshots.len()
        ));
        return lines;
    }
    let mut sorted: Vec<&TorrentFile> = r.files.iter().collect();
    sorted.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
    let limit = if max_files == 0 {
        sorted.len()
    } else {
        max_files.min(sorted.len())
    };
    let mut lines: Vec<String> = sorted[..limit]
        .iter()
        .map(|f| format!("{}  {}", human_size(f.size), f.path))
        .collect();
    if sorted.len() > limit {
        lines.push(format!("… 其余 {} 个文件未显示", sorted.len() - limit));
    }
    if r.file_count > r.files.len() as u64 {
        lines.push(format!(
            "文件数量：{}（公开接口未提供逐文件清单时仅展示总览）",
            r.file_count
        ));
    }
    lines
}

// ---------------------------------------------------------------------------
// 截图 / 图片加载（防盗链 Referer、XOR 解密兜底、格式校验 + PNG 重编码）
// ---------------------------------------------------------------------------

fn is_image_magic(b: &[u8]) -> bool {
    b.len() >= 4
        && (b.starts_with(&[0xFF, 0xD8, 0xFF])
            || b.starts_with(&[0x89, b'P', b'N', b'G'])
            || b.starts_with(b"GIF8")
            || b.starts_with(b"BM")
            || (b.starts_with(b"RIFF") && b.len() > 12 && &b[8..12] == b"WEBP"))
}

/// 移动端图床 XOR 格式兜底：首字节为 XOR 密钥，其余字节与之异或。
fn try_xor_decrypt(raw: &[u8]) -> Option<Vec<u8>> {
    if raw.len() < 5 || is_image_magic(raw) {
        return None;
    }
    let key = raw[0];
    let dec: Vec<u8> = raw[1..].iter().map(|b| b ^ key).collect();
    if is_image_magic(&dec) {
        Some(dec)
    } else {
        None
    }
}

fn decode_and_reencode_png(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut candidates: Vec<std::borrow::Cow<'_, [u8]>> = Vec::new();
    candidates.push(std::borrow::Cow::Borrowed(raw));
    if let Some(dec) = try_xor_decrypt(raw) {
        candidates.push(std::borrow::Cow::Owned(dec));
    }
    for cand in candidates {
        if let Ok(img) = image::load_from_memory(&cand) {
            let mut out = std::io::Cursor::new(Vec::new());
            if img.write_to(&mut out, image::ImageFormat::Png).is_ok() {
                return Ok(out.into_inner());
            }
        }
    }
    Err("下载的字节不是有效图片（可能是防盗链 HTML/占位页）".to_string())
}

/// 拉取截图/预览图字节并返回可交给 egui 加载的 PNG 字节。
///
/// - `referer` 为 `Some` 且非空时附带 `Referer` 头（WhatsLink 截图 `whatslink.link` 不带 Referer 也可拉取）；
/// - `proxy` 非空时走指定代理；
/// - 检查 Content-Type（明显为 text/html、application/json 时提前报错），并用 `image::load_from_memory`
///   实际解码验证，支持移动端首字节 XOR 加密图兜底，最终统一重编码为 PNG 返回。
pub fn fetch_image_bytes(url: &str, referer: Option<&str>, proxy: &str) -> Result<Vec<u8>, String> {
    let parsed = url::Url::parse(url.trim()).map_err(|e| format!("图片 URL 无效: {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(format!("不支持的图片协议: {}", parsed.scheme()));
    }
    let client = build_client(proxy)?;
    let mut req = client.get(url.trim()).header(
        reqwest::header::ACCEPT,
        "image/avif,image/webp,image/png,image/jpeg,image/*,*/*;q=0.8",
    );
    if let Some(r) = referer.map(str::trim).filter(|s| !s.is_empty()) {
        let val = reqwest::header::HeaderValue::from_str(r)
            .map_err(|e| format!("Referer 含非法字符: {e}"))?;
        req = req.header(reqwest::header::REFERER, val);
    }
    let mut resp = req.send().map_err(|e| {
        if e.is_timeout() {
            format!("图片下载超时: {url}")
        } else {
            format!("图片请求失败: {e}")
        }
    })?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(format!("图片下载 HTTP {status}: {url}"));
    }
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if let Some(len) = resp.content_length() {
        if len > MAX_IMAGE_BYTES {
            return Err(format!("图片过大（{len} 字节），已中止下载"));
        }
    }
    let mut buf = Vec::with_capacity(resp.content_length().unwrap_or(64 * 1024) as usize);
    resp.by_ref()
        .take(MAX_IMAGE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("读取图片流失败: {e}"))?;
    if buf.len() as u64 > MAX_IMAGE_BYTES {
        return Err("图片超过 32MB 大小上限".to_string());
    }

    match decode_and_reencode_png(&buf) {
        Ok(png) => Ok(png),
        Err(e) => {
            if content_type.starts_with("text/") || content_type.contains("json") {
                Err(format!(
                    "图片接口返回非图片内容（Content-Type: {content_type}），疑似防盗链拦截"
                ))
            } else {
                Err(e)
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const HASH_A: &str = "3326fbda51be2ef3b3a573cd71511410787429ea";
    const HASH_B: &str = "412a630efde1e5852fbd3c4d4014fda30f75d79e";

    // 线上真实响应精简 fixture（FOLDER 多文件聚合 + 5 张截图）
    const FOLDER_FIXTURE: &str = r#"{"error":"","type":"FOLDER","file_type":"folder","name":"START-689-LTX","size":3864432630,"count":5,"screenshots":[{"time":0,"screenshot":"https://whatslink.link/image/4b4482987c8b800adb4d97b65e02a651"},{"time":12,"screenshot":"https://whatslink.link/image/aaaa2987c8b800adb4d97b65e02a65"},{"time":24,"screenshot":"https://whatslink.link/image/bbbb2987c8b800adb4d97b65e02a65"}]}"#;

    // 线上真实响应精简 fixture（FILE 单文件）
    const FILE_FIXTURE: &str = r#"{"error":"","type":"FILE","file_type":"video","name":"START-689-LTX.mp4","size":2682992907,"count":1,"screenshots":[{"time":0,"screenshot":"https://whatslink.link/image/872fe2d77c1d1e36c789c9427e402f49"},{"time":0,"screenshot":"https://whatslink.link/image/59b3ad901dbf89e68cadacc05dc6ae43"}]}"#;

    #[test]
    fn infohash_extraction_hex_base32_magnet() {
        assert_eq!(extract_infohash(HASH_A).as_deref(), Some(HASH_A));
        assert_eq!(
            extract_infohash(&HASH_A.to_uppercase()).as_deref(),
            Some(HASH_A)
        );
        assert_eq!(
            extract_infohash("GMTPXWSRXYXPHM5FOPGXCUIUCB4HIKPK").as_deref(),
            Some(HASH_A)
        );
        assert_eq!(
            extract_infohash("gmtpxwsrxyxphm5fopgxcuiucb4hikpk=").as_deref(),
            Some(HASH_A)
        );
        assert_eq!(
            extract_infohash(&format!(
                "magnet:?xt=urn:btih:{HASH_A}&dn=Some%20Name&tr=udp%3A%2F%2Ftracker"
            ))
            .as_deref(),
            Some(HASH_A)
        );
        assert_eq!(
            extract_infohash(&format!(
                "  MAGNET:?dn=x&amp;XT=URN:BTIH:GMTPXWSRXYXPHM5FOPGXCUIUCB4HIKPK&amp;tr=x  "
            ))
            .as_deref(),
            Some(HASH_A)
        );
        // 多个 xt 时跳过无效的 sha256，命中 btih
        assert_eq!(
            extract_infohash(&format!("magnet:?xt=urn:sha256:abcd&xt=urn:btih:{HASH_B}"))
                .as_deref(),
            Some(HASH_B)
        );
        assert_eq!(
            extract_infohash("urn:btih:3326FBDA51BE2EF3B3A573CD71511410787429EA").as_deref(),
            Some(HASH_A)
        );
        assert_eq!(
            extract_infohash("magnet:?xt=urn%3Abtih%3A3326fbda51be2ef3b3a573cd71511410787429ea")
                .as_deref(),
            Some(HASH_A)
        );
        assert!(extract_infohash("").is_none());
        assert!(extract_infohash("not-a-hash").is_none());
        assert!(extract_infohash("magnet:?xt=urn:btih:zzzz").is_none());
        assert!(extract_infohash("0123456789abcdef0123456789abcdef0123456").is_none());
    }

    #[test]
    fn parse_real_folder_fixture() {
        let r = parse_whatslink_response(HASH_A, FOLDER_FIXTURE.as_bytes(), 200).unwrap();
        assert_eq!(r.infohash, HASH_A);
        assert_eq!(r.name, "START-689-LTX");
        assert_eq!(r.total_size, 3864432630);
        assert_eq!(r.file_count, 5);
        assert_eq!(r.files.len(), 0, "WhatsLink 多文件接口不返回逐文件明细");
        assert_eq!(r.screenshots.len(), 3);
        assert_eq!(r.provider, "whatslink");
        assert!(!r.cached);
        assert!(r.fetched_at > 1_700_000_000);
        let lines = summary_lines(&r, 10);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("文件数量：5"));
        assert!(lines[1].contains("3.60 GB"));
        assert!(lines[1].contains("START-689-LTX"));
    }

    #[test]
    fn parse_real_single_file_fixture() {
        let r = parse_whatslink_response(HASH_B, FILE_FIXTURE.as_bytes(), 200).unwrap();
        assert_eq!(r.name, "START-689-LTX.mp4");
        assert_eq!(r.total_size, 2682992907);
        assert_eq!(r.files.len(), 1);
        assert_eq!(r.file_count, 1);
        assert_eq!(r.files[0].name, "START-689-LTX.mp4");
        assert_eq!(r.files[0].path, "START-689-LTX.mp4");
        assert_eq!(r.files[0].size, 2682992907);
        assert_eq!(r.screenshots.len(), 2);
        let lines = summary_lines(&r, 10);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].ends_with("START-689-LTX.mp4"));
        assert!(lines[0].contains("2.50 GB"));
    }

    #[test]
    fn parse_null_screenshots_and_string_items() {
        let body = br#"{"error":"","type":"FOLDER","file_type":"folder","name":"Demo","size":1048576,"count":3,"screenshots":null}"#;
        let r = parse_whatslink_response(HASH_A, body, 200).unwrap();
        assert!(r.screenshots.is_empty());

        let body2 = br#"{"error":"","type":"FOLDER","name":"Demo2","size":"2097152","count":"2","screenshots":["https://whatslink.link/image/abc","https://whatslink.link/image/abc","javascript:alert(1)","not a url","http://whatslink.link/image/def"]}"#;
        let r2 = parse_whatslink_response(HASH_A, body2, 200).unwrap();
        assert_eq!(r2.screenshots.len(), 2);
        assert_eq!(r2.total_size, 2097152);
    }

    #[test]
    fn sanitize_filenames_html_xss_and_traversal() {
        let body = r#"{
            "error": "", "type": "FOLDER", "file_type": "folder",
            "name": "  <b>My&#39;s</b>  \u0000\u202eTitle<script>alert('xss')</script>  ",
            "size": 1000, "count": 2,
            "screenshots": [],
            "files": [
                {"name": "../../etc/passwd", "path": "FolderA\\..\\Sub<script>evil()</script>\\<img src=x onerror=alert(1)>.mp4", "size": 600},
                {"name": "small <script>x</script>.srt", "path": "  small <script>x</script>.srt ", "size": 100},
                {"path": ["dir", "deep", "movie.mkv"], "size": 300}
            ]
        }"#;
        let r = parse_whatslink_response(HASH_A, body.as_bytes(), 200).unwrap();
        assert!(!r.name.contains('<') && !r.name.contains('\u{202e}') && !r.name.contains("alert"));
        assert!(r.name.contains("Title"));
        assert_eq!(r.files.len(), 3);
        for f in &r.files {
            assert!(!f.path.contains(".."), "路径不得包含 ..: {}", f.path);
            assert!(!f.path.contains('\\'));
            assert!(!f.name.contains('<') && !f.name.contains('>'));
            assert!(!f.name.contains('/') && !f.name.contains('\\'));
            assert!(!f.name.contains('\0'));
        }
        assert!(
            r.files[0].name.ends_with(".mp4"),
            "末级文件名应保留扩展名: {}",
            r.files[0].name
        );

        // summary_lines 按大小降序 + 截断提示
        let lines = summary_lines(&r, 2);
        assert_eq!(lines.len(), 3);
        assert!(lines[0].contains("600 B") && lines[0].contains("mp4"));
        assert!(lines[1].contains("300 B") && lines[1].contains("movie.mkv"));
        assert!(lines[2].contains("1 个文件"));
    }

    #[test]
    fn error_and_unindexed_responses() {
        // WhatsLink 未收录哈希的真实响应形态
        let unknown = br#"{"error":"","type":"UNKNOWN","file_type":"","name":"0123456789abcdef0123456789abcdef01234567","size":0,"count":1,"screenshots":null}"#;
        assert!(parse_whatslink_response(HASH_A, unknown, 200).is_err());

        let zero_count = br#"{"error":"","type":"UNKNOWN","file_type":"","name":"","size":0,"count":0,"screenshots":null}"#;
        assert!(parse_whatslink_response(HASH_A, zero_count, 200).is_err());

        // 空文件列表但确实有总大小（部分聚合条目）允许通过
        let no_files_ok = br#"{"error":"","type":"FOLDER","name":"OnlyMeta","size":500,"count":2,"screenshots":[]}"#;
        assert!(parse_whatslink_response(HASH_A, no_files_ok, 200).is_ok());

        // 限流（HTTP 状态码与 JSON code 两种形态）
        let rl =
            parse_whatslink_response(HASH_A, br#"{"error":"Too Many Requests"}"#, 429).unwrap_err();
        assert!(rl.contains("429") || rl.contains("频繁") || rl.contains("限流"));
        let rl2 = parse_whatslink_response(HASH_A, br#"{"code":429,"error":"rate limited"}"#, 200)
            .unwrap_err();
        assert!(rl2.contains("限流") || rl2.contains("频繁"));

        // 显式 error 与非 2xx
        let err_json =
            parse_whatslink_response(HASH_A, br#"{"error":"invalid magnet"}"#, 200).unwrap_err();
        assert!(err_json.contains("invalid magnet"));
        assert!(parse_whatslink_response(HASH_A, br#"{"error":"bad"}"#, 500).is_err());
        assert!(parse_whatslink_response(HASH_A, b"not json", 200).is_err());
    }

    #[test]
    fn human_size_formats() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(1023), "1023 B");
        assert_eq!(human_size(1024), "1.00 KB");
        let bytes_142 = (1.42 * 1024.0 * 1024.0 * 1024.0) as u64;
        assert_eq!(human_size(bytes_142), "1.42 GB");
        assert_eq!(human_size(3_864_432_630), "3.60 GB");
    }

    #[test]
    fn cache_roundtrip_and_ttl() {
        // 使用专用测试哈希，避免影响真实验车结果
        let test_hash = "abcdef0123456789abcdef0123456789abcdef99";
        let _ = std::fs::remove_file(cache_dir().join(format!("{test_hash}.json")));

        let mut res = parse_whatslink_response(test_hash, FILE_FIXTURE.as_bytes(), 200).unwrap();
        res.infohash = test_hash.to_string();
        save_cache(&res);
        assert!(cache_dir().join(format!("{test_hash}.json")).exists());

        let loaded = load_cached(&test_hash.to_uppercase()).expect("缓存应命中");
        assert!(loaded.cached);
        assert_eq!(loaded.infohash, test_hash);
        assert_eq!(loaded.total_size, res.total_size);

        // 过期缓存（8 天前）不被命中
        let mut expired = res.clone();
        expired.fetched_at = now_unix() - (8 * 24 * 3600);
        save_cache(&expired);
        assert!(load_cached(test_hash).is_none());

        // 路径穿越式 infohash 直接拒绝
        assert!(load_cached("../../evil").is_none());
        let _ = std::fs::remove_file(cache_dir().join(format!("{test_hash}.json")));
    }

    #[test]
    fn xor_image_fallback_and_png_reencode() {
        // 生成 8x8 红色 RGBA 图编码为 PNG
        let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            8,
            8,
            image::Rgba([255, 0, 0, 255]),
        ));
        let mut png_bytes = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png_bytes, image::ImageFormat::Png)
            .unwrap();
        let png = png_bytes.into_inner();

        let clean = decode_and_reencode_png(&png).unwrap();
        assert!(image::load_from_memory(&clean).is_ok());

        // 构造移动端 XOR 帧：[key] + (byte ^ key)
        let key = 0x5Au8;
        let mut xored = Vec::with_capacity(png.len() + 1);
        xored.push(key);
        xored.extend(png.iter().map(|b| b ^ key));
        let decoded = decode_and_reencode_png(&xored).unwrap();
        assert!(image::load_from_memory(&decoded).is_ok());

        assert!(decode_and_reencode_png(b"<html><body>403 forbidden</body></html>").is_err());
    }

    #[test]
    #[ignore]
    fn live_inspect_test() {
        // 本机直连 whatslink.info 实测可用；若直连失败则依次尝试环境变量/本机常见代理端口。
        let env_proxy = std::env::var("WHATS_LINK_TEST_PROXY")
            .or_else(|_| std::env::var("HTTPS_PROXY"))
            .unwrap_or_default()
            .trim()
            .to_string();
        let mut candidates = vec![env_proxy];
        if !candidates.contains(&String::new()) {
            candidates.push(String::new());
        }
        for p in ["http://127.0.0.1:7897", "http://127.0.0.1:7890"] {
            if !candidates.iter().any(|c| c == p) {
                candidates.push(p.to_string());
            }
        }

        let mut chosen_proxy = String::new();
        let mut first_result: Option<MagnetInspectResult> = None;
        for p in &candidates {
            match inspect_magnet(HASH_A, p) {
                Ok(r) => {
                    chosen_proxy = p.clone();
                    first_result = Some(r);
                    break;
                }
                Err(e) => {
                    eprintln!("[live] proxy={p:?} 失败: {e}");
                }
            }
        }
        let r1 = first_result.expect("至少一种网络方式应成功查询 WhatsLink");
        println!(
            "[live] 代理={chosen_proxy:?} FOLDER: name={} total_size={} ({}) files={} shots={}",
            r1.name,
            r1.total_size,
            human_size(r1.total_size),
            r1.files.len(),
            r1.screenshots.len()
        );
        assert!(r1.total_size > 0);
        assert!(!r1.screenshots.is_empty());

        let r2 = inspect_magnet(
            &format!("magnet:?xt=urn:btih:{HASH_B}&dn=test"),
            &chosen_proxy,
        )
        .expect("单文件磁力查询应成功");
        println!(
            "[live] FILE: name={} total_size={} ({}) files={} shots={}\n{}",
            r2.name,
            r2.total_size,
            human_size(r2.total_size),
            r2.files.len(),
            r2.screenshots.len(),
            summary_lines(&r2, 10).join("\n")
        );
        assert_eq!(r2.file_count, 1);
        assert_eq!(r2.files.len(), 1);

        // 拉第一张截图并验证 PNG 重编码可用
        let img = fetch_image_bytes(
            &r1.screenshots[0],
            Some("https://whatslink.info/"),
            &chosen_proxy,
        )
        .expect("截图下载与解码应成功");
        assert!(img.starts_with(&[0x89, b'P', b'N', b'G']));
        println!("[live] 截图拉取成功: PNG {} 字节", img.len());

        // 验证缓存链路（绕过 load_cached 的 TTL 限制前先清掉可能存在的旧测试残留）
        let cached_file = cache_dir().join(format!("{HASH_B}.json"));
        let _ = std::fs::remove_file(&cached_file);
        let first = inspect_magnet_cached(HASH_B, &chosen_proxy).expect("缓存首次查询应成功");
        assert!(!first.cached);
        let second = inspect_magnet_cached(HASH_B, &chosen_proxy).expect("缓存二次查询应命中");
        assert!(second.cached);
        assert_eq!(second.name, first.name);
        let _ = std::fs::remove_file(&cached_file);
    }
}
