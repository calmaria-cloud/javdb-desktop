//! 标准 WebDAV 客户端（纯 reqwest blocking 实现），用于加密快照备份。

use reqwest::blocking::{Client, Response};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, SERVER, WWW_AUTHENTICATE};
use reqwest::{Method, Proxy, StatusCode, Url};
use serde::{Deserialize, Serialize};
use std::time::Duration;

const USER_AGENT: &str = concat!("JavDB-Desktop/", env!("CARGO_PKG_VERSION"));
const DEFAULT_REMOTE_DIR: &str = "JavDBDesktop";

const PROPFIND_BODY: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"utf-8\"?>",
    "<d:propfind xmlns:d=\"DAV:\"><d:prop>",
    "<d:displayname/><d:getcontentlength/><d:getlastmodified/><d:resourcetype/>",
    "</d:prop></d:propfind>"
);

/// WebDAV 连接与同步配置。密码不写入本结构，单独交给 [`WebDavClient::new`]。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct WebDavConfig {
    pub enabled: bool,
    pub base_url: String,
    pub username: String,
    pub remote_dir: String,
    pub auto_sync_minutes: u32,
    pub keep_snapshots: usize,
}

impl Default for WebDavConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: String::new(),
            username: String::new(),
            remote_dir: DEFAULT_REMOTE_DIR.to_string(),
            auto_sync_minutes: 0,
            keep_snapshots: 10,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DavItem {
    pub name: String,
    pub href: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: String,
}

pub struct WebDavClient {
    client: Client,
    base_url: String,
    root_url: String,
    remote_segments: Vec<String>,
    username: String,
    password: String,
}

impl WebDavClient {
    pub fn new(cfg: &WebDavConfig, password: &str, proxy: &str) -> Result<WebDavClient, String> {
        Self::new_with_options(cfg, password, proxy, false)
    }

    pub fn new_with_options(
        cfg: &WebDavConfig,
        password: &str,
        proxy: &str,
        accept_invalid_certs: bool,
    ) -> Result<WebDavClient, String> {
        let (base_url, root_url, remote_segments) = normalize_urls(&cfg.base_url, &cfg.remote_dir)?;

        let mut builder = Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(12))
            .user_agent(USER_AGENT)
            .redirect(reqwest::redirect::Policy::none())
            .danger_accept_invalid_certs(accept_invalid_certs);

        let proxy = proxy.trim();
        if !proxy.is_empty() {
            let normalized = crate::config::normalize_proxy_scheme(proxy);
            let p = Proxy::all(&normalized).map_err(|e| format!("WebDAV 代理配置无效：{e}"))?;
            builder = builder.proxy(p);
        }

        let client = builder
            .build()
            .map_err(|e| format!("创建 WebDAV HTTP 客户端失败：{e}"))?;
        Ok(Self {
            client,
            base_url,
            root_url,
            remote_segments,
            username: cfg.username.trim().to_string(),
            password: password.to_string(),
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn root_url(&self) -> &str {
        &self.root_url
    }

    pub fn test_connection(&self) -> Result<String, String> {
        let headers = header_map(&[
            ("Depth", "0"),
            ("Content-Type", "application/xml; charset=utf-8"),
        ])?;
        let resp = self.send(
            dav_method(b"PROPFIND"),
            &self.base_url,
            Some(PROPFIND_BODY.as_bytes().to_vec()),
            headers,
        )?;
        if !resp.status().is_success() {
            return Err(status_error("连接测试（PROPFIND）", resp.status()));
        }
        let server = resp
            .headers()
            .get(SERVER)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .trim()
            .to_string();

        self.ensure_dir()?;
        if server.is_empty() {
            Ok("连接成功（目录已就绪）".to_string())
        } else {
            Ok(format!("连接成功（{server}，目录已就绪）"))
        }
    }

    pub fn ensure_dir(&self) -> Result<(), String> {
        let base = Url::parse(&self.base_url).map_err(|e| format!("base_url 无效：{e}"))?;
        let min_depth = path_depth(base.path());
        let mut current = base.clone();
        {
            let mut ps = current
                .path_segments_mut()
                .map_err(|_| "base_url 不能作为目录 URL".to_string())?;
            ps.pop_if_empty();
        }

        for seg in &self.remote_segments {
            {
                let mut ps = current
                    .path_segments_mut()
                    .map_err(|_| "无法构造远端目录 URL".to_string())?;
                ps.pop_if_empty();
                ps.push(seg);
                ps.push("");
            }
            self.mkcol_recursive(&current, min_depth)?;
        }
        Ok(())
    }

    pub fn upload(&self, filename: &str, data: &[u8]) -> Result<String, String> {
        validate_filename(filename)?;
        let part_name = format!("{filename}.part");
        let part_url = self.file_url(&part_name)?;
        let final_url = self.file_url(filename)?;

        let put_headers = || -> Result<HeaderMap, String> {
            header_map(&[("Content-Type", "application/octet-stream")])
        };

        let mut put_resp = self.send(
            Method::PUT,
            part_url.as_str(),
            Some(data.to_vec()),
            put_headers()?,
        )?;
        if put_resp.status() == StatusCode::CONFLICT {
            self.ensure_dir()?;
            put_resp = self.send(
                Method::PUT,
                part_url.as_str(),
                Some(data.to_vec()),
                put_headers()?,
            )?;
        }
        if !put_resp.status().is_success() {
            return Err(status_error("上传临时文件", put_resp.status()));
        }

        let move_headers = header_map(&[("Destination", final_url.as_str()), ("Overwrite", "T")])?;
        let move_resp = self.send(dav_method(b"MOVE"), part_url.as_str(), None, move_headers)?;
        if move_resp.status().is_success() {
            return Ok(filename.to_string());
        }
        let move_status = move_resp.status();
        if !matches!(move_status.as_u16(), 405 | 501) {
            let _ = self.delete(&part_name);
            return Err(status_error("原子改名（MOVE）", move_status));
        }

        // 部分 WebDAV 网关禁用 MOVE，回退为直接 PUT 正式路径。
        let mut fallback = self.send(
            Method::PUT,
            final_url.as_str(),
            Some(data.to_vec()),
            put_headers()?,
        )?;
        if fallback.status() == StatusCode::CONFLICT {
            self.ensure_dir()?;
            fallback = self.send(
                Method::PUT,
                final_url.as_str(),
                Some(data.to_vec()),
                put_headers()?,
            )?;
        }
        if fallback.status().is_success() {
            let _ = self.delete(&part_name);
            Ok(filename.to_string())
        } else {
            Err(format!(
                "{}；MOVE 回退后 PUT 仍失败：{}",
                status_error("原子改名（MOVE）", move_status),
                status_error("直接上传", fallback.status())
            ))
        }
    }

    pub fn download(&self, filename: &str) -> Result<Vec<u8>, String> {
        validate_filename(filename)?;
        let url = self.file_url(filename)?;
        let resp = self.send(Method::GET, url.as_str(), None, HeaderMap::new())?;
        if !resp.status().is_success() {
            return Err(status_error("下载备份", resp.status()));
        }
        read_response(resp, crate::cloud_backup::MAX_BACKUP_BYTES)
    }

    pub fn list_backups(&self) -> Result<Vec<DavItem>, String> {
        let mut items = self.propfind_files()?;
        items.retain(|item| item.name.to_ascii_lowercase().ends_with(".jbk"));
        items.sort_by(|a, b| b.name.cmp(&a.name).then_with(|| b.href.cmp(&a.href)));
        Ok(items)
    }

    pub fn list_all(&self) -> Result<Vec<DavItem>, String> {
        let mut items = self.propfind_files()?;
        items.sort_by(|a, b| b.name.cmp(&a.name).then_with(|| b.href.cmp(&a.href)));
        Ok(items)
    }

    pub fn delete(&self, filename: &str) -> Result<(), String> {
        validate_filename(filename)?;
        let url = self.file_url(filename)?;
        let resp = self.send(Method::DELETE, url.as_str(), None, HeaderMap::new())?;
        let status = resp.status();
        if status.is_success() || status == StatusCode::NOT_FOUND {
            Ok(())
        } else {
            Err(status_error("删除备份", status))
        }
    }

    pub fn prune_backups(&self, keep: usize) -> Result<Vec<String>, String> {
        if keep == 0 {
            return Ok(Vec::new());
        }
        let items = self.list_backups()?;
        let mut deleted = Vec::new();
        for item in items.into_iter().skip(keep) {
            self.delete(&item.name)?;
            deleted.push(item.name);
        }
        Ok(deleted)
    }

    /// 自动清理只匹配本应用的快照，用户放在同目录里的其他 .jbk 文件不参与。
    pub(crate) fn prune_app_backups(
        &self,
        keep: usize,
        uploaded: &str,
    ) -> Result<Vec<String>, String> {
        if keep == 0 {
            return Ok(Vec::new());
        }
        let files = self.list_backups()?;
        if !files.iter().any(|f| f.name == uploaded) {
            return Err("目录尚未显示新快照，已跳过自动清理".into());
        }
        let mut candidates: Vec<_> = files
            .into_iter()
            .filter_map(|f| {
                let stamp = snapshot_time(&f.name)?;
                (f.name != uploaded).then_some((stamp, f.name))
            })
            .collect();
        candidates.sort_unstable_by(|a, b| b.cmp(a));
        candidates.dedup();
        let mut deleted = Vec::new();
        for (_, name) in candidates.into_iter().skip(keep - 1) {
            self.delete(&name)?;
            deleted.push(name);
        }
        Ok(deleted)
    }

    pub fn test_and_list(&self) -> Result<Vec<DavItem>, String> {
        self.test_connection()?;
        self.list_backups()
    }

    fn mkcol_recursive(&self, url: &Url, min_depth: usize) -> Result<(), String> {
        self.mkcol_inner(url, min_depth, 0)
    }

    fn mkcol_inner(&self, url: &Url, min_depth: usize, depth: usize) -> Result<(), String> {
        if depth > 32 {
            return Err("创建 WebDAV 目录层级过深，已中止".into());
        }
        let target = with_trailing_slash(url);
        let resp = self.send(
            dav_method(b"MKCOL"),
            target.as_str(),
            None,
            HeaderMap::new(),
        )?;
        let status = resp.status();
        if status == StatusCode::METHOD_NOT_ALLOWED {
            return self.confirm_collection(&target);
        }
        if matches!(status.as_u16(), 200 | 201 | 204) {
            return Ok(());
        }
        if status == StatusCode::CONFLICT && path_depth(target.path()) > min_depth {
            let mut parent = target.clone();
            {
                let mut ps = parent
                    .path_segments_mut()
                    .map_err(|_| "无法解析父目录 URL".to_string())?;
                ps.pop_if_empty();
                ps.pop();
            }
            let parent = with_trailing_slash(&parent);
            if parent != target {
                self.mkcol_inner(&parent, min_depth, depth + 1)?;
                let retry = self.send(
                    dav_method(b"MKCOL"),
                    target.as_str(),
                    None,
                    HeaderMap::new(),
                )?;
                let rstatus = retry.status();
                if rstatus == StatusCode::METHOD_NOT_ALLOWED {
                    return self.confirm_collection(&target);
                }
                if matches!(rstatus.as_u16(), 200 | 201 | 204) {
                    return Ok(());
                }
                return Err(status_error("创建远端目录（MKCOL 重试）", rstatus));
            }
        }
        Err(status_error("创建远端目录（MKCOL）", status))
    }

    fn confirm_collection(&self, target: &Url) -> Result<(), String> {
        let headers = header_map(&[
            ("Depth", "0"),
            ("Content-Type", "application/xml; charset=utf-8"),
        ])?;
        let resp = self.send(
            dav_method(b"PROPFIND"),
            target.as_str(),
            Some(PROPFIND_BODY.as_bytes().to_vec()),
            headers,
        )?;
        if !resp.status().is_success() {
            return Err(status_error("MKCOL 返回 405，检查现有目录", resp.status()));
        }
        let body = read_response(resp, 1024 * 1024)?;
        if parse_responses(&String::from_utf8_lossy(&body), target)
            .iter()
            .any(|r| r.is_self && r.is_collection)
        {
            Ok(())
        } else {
            Err("MKCOL 返回 405，服务器未确认目标目录存在".into())
        }
    }

    fn propfind_files(&self) -> Result<Vec<DavItem>, String> {
        let headers = header_map(&[
            ("Depth", "1"),
            ("Content-Type", "application/xml; charset=utf-8"),
        ])?;
        let resp = self.send(
            dav_method(b"PROPFIND"),
            &self.root_url,
            Some(PROPFIND_BODY.as_bytes().to_vec()),
            headers,
        )?;
        if !resp.status().is_success() {
            return Err(status_error("列出远端备份（PROPFIND）", resp.status()));
        }
        let body = read_response(resp, 8 * 1024 * 1024)?;
        let body = std::str::from_utf8(&body).map_err(|_| "WebDAV 目录响应编码错误")?;
        let root = Url::parse(&self.root_url).map_err(|e| format!("root_url 无效：{e}"))?;
        let responses = parse_responses(body, &root);
        if responses.is_empty() {
            return Err("WebDAV 未返回有效的目录信息".into());
        }
        let mut seen = std::collections::HashSet::new();
        Ok(responses
            .into_iter()
            .filter(|r| !r.is_self && !r.item.is_dir && seen.insert(r.item.name.clone()))
            .map(|r| r.item)
            .collect())
    }

    fn file_url(&self, filename: &str) -> Result<Url, String> {
        let mut url = Url::parse(&self.root_url).map_err(|e| format!("root_url 无效：{e}"))?;
        {
            let mut ps = url
                .path_segments_mut()
                .map_err(|_| "root_url 不能作为目录 URL".to_string())?;
            ps.pop_if_empty();
            ps.push(filename);
        }
        Ok(url)
    }

    fn send(
        &self,
        method: Method,
        url: &str,
        body: Option<Vec<u8>>,
        headers: HeaderMap,
    ) -> Result<Response, String> {
        let build = || {
            let mut req = self
                .client
                .request(method.clone(), url)
                .headers(headers.clone());
            if !self.username.is_empty() || !self.password.is_empty() {
                req = req.basic_auth(&self.username, Some(&self.password));
            }
            if let Some(b) = &body {
                req = req.body(b.clone());
            }
            req
        };

        let first = build()
            .send()
            .map_err(|e| format!("WebDAV 网络请求失败：{e}"))?;
        if first.status() == StatusCode::UNAUTHORIZED
            && first.headers().contains_key(WWW_AUTHENTICATE)
        {
            // 严格遵循 RFC 9110 质询流程的服务器在质询后要求重新发送凭据。
            return build()
                .send()
                .map_err(|e| format!("WebDAV 认证重试失败：{e}"));
        }
        Ok(first)
    }
}

fn read_response(resp: Response, limit: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;
    if resp.content_length().is_some_and(|n| n > limit) {
        return Err("WebDAV 响应超过大小上限".into());
    }
    let mut bytes = Vec::new();
    resp.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("读取 WebDAV 响应失败：{e}"))?;
    if bytes.len() as u64 > limit {
        return Err("WebDAV 响应超过大小上限".into());
    }
    Ok(bytes)
}

fn snapshot_time(name: &str) -> Option<(u64, u32)> {
    let raw = name.strip_prefix("javdb_backup_")?.strip_suffix(".jbk")?;
    let (seconds, nanos) = raw.split_once('_').unwrap_or((raw, "000000000"));
    if seconds.len() != 10
        || nanos.len() != 9
        || !seconds
            .bytes()
            .chain(nanos.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some((seconds.parse().ok()?, nanos.parse().ok()?))
}

fn dav_method(bytes: &[u8]) -> Method {
    Method::from_bytes(bytes).expect("static DAV method token is valid")
}

fn header_map(pairs: &[(&str, &str)]) -> Result<HeaderMap, String> {
    let mut map = HeaderMap::new();
    for (k, v) in pairs {
        let name =
            HeaderName::from_bytes(k.as_bytes()).map_err(|e| format!("无效请求头名称 {k}：{e}"))?;
        let value = HeaderValue::from_str(v).map_err(|e| format!("无效请求头值（{k}）：{e}"))?;
        map.insert(name, value);
    }
    Ok(map)
}

fn status_error(action: &str, status: StatusCode) -> String {
    match status.as_u16() {
        401 => format!("{action}失败（HTTP 401）：认证失败，请检查用户名和应用密码/授权码"),
        403 => format!("{action}失败（HTTP 403）：权限不足，请检查 WebDAV 目录读写权限"),
        404 => format!("{action}失败（HTTP 404）：远端文件或目录不存在"),
        409 => format!("{action}失败（HTTP 409）：远端父目录不存在或路径冲突"),
        423 => format!("{action}失败（HTTP 423）：远端文件被锁定，请稍后重试"),
        507 => format!("{action}失败（HTTP 507）：服务器存储空间不足"),
        code => format!("{action}失败（HTTP {code}）"),
    }
}

fn validate_filename(filename: &str) -> Result<(), String> {
    if filename.is_empty()
        || filename == "."
        || filename.contains("..")
        || filename.contains('/')
        || filename.contains('\\')
        || filename.chars().any(char::is_control)
    {
        return Err(format!(
            "非法文件名（禁止路径分隔符、.. 或控制字符）：{filename:?}"
        ));
    }
    Ok(())
}

fn clean_remote_segments(raw: &str) -> Result<Vec<String>, String> {
    let trimmed = raw.trim().trim_matches(|c| c == '/' || c == '\\');
    let source = if trimmed.is_empty() {
        DEFAULT_REMOTE_DIR
    } else {
        trimmed
    };
    let mut out = Vec::new();
    for part in source.split(|c| c == '/' || c == '\\') {
        let seg = part.trim();
        if seg.is_empty() {
            continue;
        }
        if seg == ".." || seg == "." || seg.contains("..") || seg.chars().any(char::is_control) {
            return Err(format!("WebDAV 远端目录包含非法路径段：{seg}"));
        }
        out.push(seg.to_string());
    }
    if out.is_empty() {
        out.push(DEFAULT_REMOTE_DIR.to_string());
    }
    Ok(out)
}

fn parse_base_url(raw: &str) -> Result<Url, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("WebDAV 服务器地址（base_url）不能为空".into());
    }
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return Err("WebDAV 地址必须以 http:// 或 https:// 开头".into());
    }
    let mut url = Url::parse(trimmed).map_err(|e| format!("WebDAV 地址格式无效：{e}"))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("WebDAV 地址必须是有效的 http/https URL".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("WebDAV 地址中不能包含账号或密码，请使用独立输入框".into());
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("WebDAV 地址不应包含 query 或 fragment".into());
    }
    {
        let mut ps = url
            .path_segments_mut()
            .map_err(|_| "WebDAV 地址路径无效".to_string())?;
        ps.pop_if_empty();
        ps.push("");
    }
    Ok(url)
}

fn normalize_urls(raw_base: &str, raw_dir: &str) -> Result<(String, String, Vec<String>), String> {
    let base = parse_base_url(raw_base)?;
    let segments = clean_remote_segments(raw_dir)?;
    let mut root = base.clone();
    {
        let mut ps = root
            .path_segments_mut()
            .map_err(|_| "WebDAV 地址不能追加远端目录".to_string())?;
        ps.pop_if_empty();
        for seg in &segments {
            ps.push(seg);
        }
        ps.push("");
    }
    Ok((base.to_string(), root.to_string(), segments))
}

fn with_trailing_slash(url: &Url) -> Url {
    let mut u = url.clone();
    if let Ok(mut ps) = u.path_segments_mut() {
        ps.pop_if_empty();
        ps.push("");
    }
    u
}

fn path_depth(path: &str) -> usize {
    path.split('/').filter(|s| !s.is_empty()).count()
}

fn percent_decode_segment(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        // 路径中的 '+' 是字面加号，不能转成空格。
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn local_name(raw: &str) -> &str {
    let token = raw.trim().trim_start_matches('/').trim_end_matches('/');
    let name_end = token.find(char::is_whitespace).unwrap_or(token.len());
    let name = &token[..name_end];
    name.rsplit_once(':')
        .map(|(_, local)| local)
        .unwrap_or(name)
}

fn unescape_xml_text(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(idx) = rest.find('&') {
        out.push_str(&rest[..idx]);
        let after = &rest[idx + 1..];
        let Some(end) = after.find(';') else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => decode_numeric_entity(entity),
        };
        if let Some(ch) = decoded {
            out.push(ch);
            rest = &after[end + 1..];
        } else {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn decode_numeric_entity(entity: &str) -> Option<char> {
    let hex = entity
        .strip_prefix("#x")
        .or_else(|| entity.strip_prefix("#X"));
    let value = if let Some(h) = hex {
        u32::from_str_radix(h, 16).ok()?
    } else {
        entity.strip_prefix('#')?.parse::<u32>().ok()?
    };
    char::from_u32(value)
}

#[derive(Default)]
struct ResponseAcc {
    href: String,
    displayname: String,
    size: String,
    modified: String,
    is_dir: bool,
}

struct ResponseFinish {
    item: DavItem,
    is_self: bool,
    is_collection: bool,
}

fn finish_response(acc: ResponseAcc, root: &Url) -> Option<ResponseFinish> {
    let href = acc.href.trim().to_string();
    if href.is_empty() {
        return None;
    }
    let resolved = root.join(&href).ok()?;
    if resolved.origin() != root.origin()
        || resolved.query().is_some()
        || resolved.fragment().is_some()
    {
        return None;
    }
    let encoded_path = resolved.path().trim_end_matches('/');
    let last_segment = encoded_path.rsplit('/').next().unwrap_or("");
    let mut name = percent_decode_segment(last_segment);
    if name.is_empty() {
        name = acc.displayname.trim().to_string();
    }
    if name.is_empty() {
        return None;
    }
    let root_path = root.path().trim_end_matches('/');
    let is_self = resolved.path().trim_end_matches('/') == root_path;
    if !is_self
        && (encoded_path.rsplit_once('/')?.0 != root_path || validate_filename(&name).is_err())
    {
        return None;
    }
    let is_dir = acc.is_dir || resolved.path().ends_with('/');
    let item = DavItem {
        name,
        href,
        is_dir,
        size: acc.size.trim().parse::<u64>().unwrap_or(0),
        modified: acc.modified.trim().to_string(),
    };
    Some(ResponseFinish {
        item,
        is_self,
        is_collection: acc.is_dir,
    })
}

fn find_tag_end(bytes: &[u8], mut pos: usize) -> Option<usize> {
    let mut quote = 0u8;
    while pos < bytes.len() {
        let b = bytes[pos];
        if quote != 0 {
            if b == quote {
                quote = 0;
            }
        } else if b == b'\'' || b == b'"' {
            quote = b;
        } else if b == b'>' {
            return Some(pos);
        }
        pos += 1;
    }
    None
}

fn parse_responses(xml: &str, root: &Url) -> Vec<ResponseFinish> {
    let bytes = xml.as_bytes();
    let mut pos = 0;
    let mut stack: Vec<String> = Vec::new();
    let mut current: Option<ResponseAcc> = None;
    let mut out = Vec::new();

    let handle_text =
        |text: &str, unescaped: bool, current: &mut Option<ResponseAcc>, stack: &[String]| {
            let Some(acc) = current.as_mut() else { return };
            let Some(top) = stack.last() else { return };
            let decoded = if unescaped {
                text.to_string()
            } else {
                unescape_xml_text(text)
            };
            match top.as_str() {
                "href" => acc.href.push_str(&decoded),
                "displayname" => acc.displayname.push_str(&decoded),
                "getcontentlength" => acc.size.push_str(&decoded),
                "getlastmodified" => acc.modified.push_str(&decoded),
                _ => {}
            }
        };

    while pos < bytes.len() {
        let Some(rel_lt) = xml[pos..].find('<') else {
            handle_text(&xml[pos..], false, &mut current, &stack);
            break;
        };
        let lt = pos + rel_lt;
        if lt > pos {
            handle_text(&xml[pos..lt], false, &mut current, &stack);
        }

        if xml[lt..].starts_with("<!--") {
            pos = xml[lt + 4..]
                .find("-->")
                .map(|end| lt + 4 + end + 3)
                .unwrap_or(bytes.len());
            continue;
        }
        if xml[lt..].starts_with("<![CDATA[") {
            let content_start = lt + 9;
            if let Some(end) = xml[content_start..].find("]]>") {
                let gt_end = content_start + end;
                handle_text(&xml[content_start..gt_end], true, &mut current, &stack);
                pos = gt_end + 3;
                continue;
            }
            break;
        }
        let Some(gt) = find_tag_end(bytes, lt + 1) else {
            break;
        };
        let inner = xml[lt + 1..gt].trim();
        pos = gt + 1;
        if inner.starts_with('?') || inner.starts_with('!') {
            continue;
        }

        if let Some(close_body) = inner.strip_prefix('/') {
            let name = local_name(close_body);
            if name == "response" {
                if let Some(acc) = current.take() {
                    if let Some(finished) = finish_response(acc, root) {
                        out.push(finished);
                    }
                }
                if let Some(idx) = stack.iter().rposition(|n| n == "response") {
                    stack.truncate(idx);
                }
            } else if let Some(idx) = stack.iter().rposition(|n| n == name) {
                stack.truncate(idx);
            }
            continue;
        }

        let self_closing = inner.ends_with('/');
        let name = local_name(inner);
        if name.is_empty() {
            continue;
        }
        if name == "response" {
            current = Some(ResponseAcc::default());
        }
        if name == "collection" && stack.iter().any(|n| n == "resourcetype") {
            if let Some(acc) = current.as_mut() {
                acc.is_dir = true;
            }
        }
        if !self_closing {
            stack.push(name.to_string());
        }
    }

    // 不接受截断的目录清单，以免自动清理误删文件。
    if current.is_some() || !stack.is_empty() {
        return Vec::new();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use std::collections::{HashMap, HashSet};
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::{self, JoinHandle};

    #[derive(Clone, Debug)]
    struct RecordedRequest {
        method: String,
        path: String,
        auth: Option<String>,
        depth: Option<String>,
        destination: Option<String>,
    }

    struct MockState {
        files: HashMap<String, Vec<u8>>,
        dirs: HashSet<String>,
        requests: Vec<RecordedRequest>,
        expected_auth: String,
        reject_move: bool,
        reject_mkcol: bool,
    }

    struct MockServer {
        origin: String,
        addr: std::net::SocketAddr,
        state: Arc<Mutex<MockState>>,
        stop: Arc<AtomicBool>,
        handle: Option<JoinHandle<()>>,
    }

    impl MockServer {
        fn start(username: &str, password: &str) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock WebDAV listener");
            let addr = listener.local_addr().expect("mock local addr");
            listener
                .set_nonblocking(true)
                .expect("set nonblocking listener");
            let expected_auth = format!(
                "Basic {}",
                STANDARD.encode(format!("{username}:{password}").as_bytes())
            );
            let state = Arc::new(Mutex::new(MockState {
                files: HashMap::new(),
                dirs: HashSet::from(["/".to_string(), "/dav/".to_string()]),
                requests: Vec::new(),
                expected_auth,
                reject_move: false,
                reject_mkcol: false,
            }));
            let stop = Arc::new(AtomicBool::new(false));
            let stop_thread = stop.clone();
            let state_thread = state.clone();
            let handle = thread::spawn(move || {
                while !stop_thread.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            if stop_thread.load(Ordering::Relaxed) {
                                break;
                            }
                            handle_connection(stream, &state_thread);
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                origin: format!("http://{addr}"),
                addr,
                state,
                stop,
                handle: Some(handle),
            }
        }

        fn base_url(&self) -> String {
            format!("{}/dav", self.origin)
        }
    }

    impl Drop for MockServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            let _ = TcpStream::connect(self.addr);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn norm_dir(path: &str) -> String {
        if path == "/" {
            "/".to_string()
        } else {
            format!("{}/", path.trim_end_matches('/'))
        }
    }

    fn xml_escape(input: &str) -> String {
        input
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    fn build_propfind_xml(state: &MockState, dir_key: &str, depth: &str) -> String {
        let mut body = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?><D:multistatus xmlns:D=\"DAV:\" xmlns:lp1=\"DAV:\">");
        let self_href = if dir_key == "/" {
            "/".to_string()
        } else {
            dir_key.to_string()
        };
        body.push_str(&format!(
            "<D:response><D:href>{}</D:href><D:propstat><D:prop><D:displayname>root</D:displayname><D:getcontentlength>0</D:getcontentlength><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat></D:response>",
            xml_escape(&self_href)
        ));
        if depth == "1" {
            let mut children: Vec<(String, bool, usize)> = Vec::new();
            for (path, data) in &state.files {
                if let Some(rest) = path.strip_prefix(dir_key) {
                    if !rest.is_empty() && !rest.contains('/') {
                        children.push((path.clone(), false, data.len()));
                    }
                }
            }
            for path in &state.dirs {
                if path != dir_key {
                    if let Some(rest) = path.strip_prefix(dir_key) {
                        let trimmed = rest.trim_end_matches('/');
                        if !trimmed.is_empty() && !trimmed.contains('/') {
                            children.push((path.clone(), true, 0));
                        }
                    }
                }
            }
            children.sort_by(|a, b| a.0.cmp(&b.0));
            let prefixes = ["D", "lp1", ""];
            for (idx, (href, is_dir, size)) in children.into_iter().enumerate() {
                let p = prefixes[idx % prefixes.len()];
                let tag = |local: &str| {
                    if p.is_empty() {
                        local.to_string()
                    } else {
                        format!("{p}:{local}")
                    }
                };
                let resourcetype = if is_dir {
                    format!(
                        "<{}><{}/></{}>",
                        tag("resourcetype"),
                        tag("collection"),
                        tag("resourcetype")
                    )
                } else {
                    format!("<{}/>", tag("resourcetype"))
                };
                body.push_str(&format!(
                    "<{r}><{h}>{href}</{h}><{ps}><{pr}><{dn}>{dn_val}</{dn}><{gcl}>{size}</{gcl}><{glm}>Fri, 26 Dec 2025 12:00:00 GMT</{glm}>{rt}</{pr}></{ps}></{r}>",
                    r = tag("response"),
                    h = tag("href"),
                    href = xml_escape(&href),
                    ps = tag("propstat"),
                    pr = tag("prop"),
                    dn = tag("displayname"),
                    dn_val = "display",
                    gcl = tag("getcontentlength"),
                    glm = tag("getlastmodified"),
                    rt = resourcetype,
                ));
            }
        }
        body.push_str("</D:multistatus>");
        body
    }

    fn handle_connection(mut stream: TcpStream, state: &Arc<Mutex<MockState>>) {
        // Windows 上新连接可能继承监听器的非阻塞模式，首个请求包尚未送达时不能直接断开。
        stream
            .set_nonblocking(false)
            .expect("blocking mock WebDAV stream");
        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
        let mut buf = Vec::new();
        let mut chunk = [0u8; 2048];
        let header_end = loop {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => return,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
            if buf.len() > 1024 * 1024 {
                return;
            }
        };
        let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        let mut lines = head.split("\r\n");
        let request_line = lines.next().unwrap_or("");
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let target = parts.next().unwrap_or("/").to_string();
        let mut headers = HashMap::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }
        let content_length = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0);
        let total_needed = header_end + 4 + content_length;
        while buf.len() < total_needed {
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => return,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        }
        let body = buf[header_end + 4..total_needed].to_vec();

        let auth = headers.get("authorization").cloned();
        let depth = headers.get("depth").cloned();
        let destination = headers.get("destination").cloned();
        let path_only = target.split('?').next().unwrap_or("/").to_string();

        let mut st = state.lock().expect("mock state lock");
        st.requests.push(RecordedRequest {
            method: method.clone(),
            path: path_only.clone(),
            auth: auth.clone(),
            depth: depth.clone(),
            destination: destination.clone(),
        });

        if method != "OPTIONS" && auth.as_deref() != Some(st.expected_auth.as_str()) {
            drop(st);
            write_response(
                &mut stream,
                401,
                "Unauthorized",
                "text/plain",
                b"auth required",
                &[("WWW-Authenticate", "Basic realm=\"mock\"")],
            );
            return;
        }

        match method.as_str() {
            "OPTIONS" => {
                drop(st);
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "text/plain",
                    b"",
                    &[("DAV", "1, 2")],
                );
            }
            "PROPFIND" => {
                let dir_key = norm_dir(&path_only);
                if !st.dirs.contains(&dir_key) {
                    drop(st);
                    write_response(&mut stream, 404, "Not Found", "text/plain", b"missing", &[]);
                    return;
                }
                let xml = build_propfind_xml(&st, &dir_key, depth.as_deref().unwrap_or("1"));
                drop(st);
                write_response(
                    &mut stream,
                    207,
                    "Multi-Status",
                    "application/xml; charset=utf-8",
                    xml.as_bytes(),
                    &[],
                );
            }
            "MKCOL" => {
                let dir_key = norm_dir(&path_only);
                if st.reject_mkcol || st.dirs.contains(&dir_key) {
                    drop(st);
                    write_response(
                        &mut stream,
                        405,
                        "Method Not Allowed",
                        "text/plain",
                        b"exists",
                        &[],
                    );
                    return;
                }
                let parent = dir_key[..dir_key.len() - 1]
                    .rfind('/')
                    .map(|idx| norm_dir(&dir_key[..=idx]))
                    .unwrap_or_else(|| "/".to_string());
                if !st.dirs.contains(&parent) {
                    drop(st);
                    write_response(
                        &mut stream,
                        409,
                        "Conflict",
                        "text/plain",
                        b"parent missing",
                        &[],
                    );
                    return;
                }
                st.dirs.insert(dir_key);
                drop(st);
                write_response(&mut stream, 201, "Created", "text/plain", b"", &[]);
            }
            "PUT" => {
                let parent = path_only
                    .rfind('/')
                    .map(|idx| norm_dir(&path_only[..=idx]))
                    .unwrap_or_else(|| "/".to_string());
                if !st.dirs.contains(&parent) {
                    drop(st);
                    write_response(
                        &mut stream,
                        409,
                        "Conflict",
                        "text/plain",
                        b"parent missing",
                        &[],
                    );
                    return;
                }
                st.files.insert(path_only, body);
                drop(st);
                write_response(&mut stream, 201, "Created", "text/plain", b"", &[]);
            }
            "MOVE" => {
                if st.reject_move {
                    drop(st);
                    write_response(
                        &mut stream,
                        501,
                        "Not Implemented",
                        "text/plain",
                        b"MOVE disabled",
                        &[],
                    );
                    return;
                }
                let Some(dest) = destination
                    .as_deref()
                    .and_then(|d| Url::parse(d).ok())
                    .map(|u| u.path().to_string())
                else {
                    drop(st);
                    write_response(
                        &mut stream,
                        400,
                        "Bad Request",
                        "text/plain",
                        b"bad destination",
                        &[],
                    );
                    return;
                };
                let Some(data) = st.files.remove(&path_only) else {
                    drop(st);
                    write_response(
                        &mut stream,
                        404,
                        "Not Found",
                        "text/plain",
                        b"source missing",
                        &[],
                    );
                    return;
                };
                st.files.insert(dest, data);
                drop(st);
                write_response(&mut stream, 201, "Created", "text/plain", b"", &[]);
            }
            "GET" => {
                if let Some(data) = st.files.get(&path_only).cloned() {
                    drop(st);
                    write_response(
                        &mut stream,
                        200,
                        "OK",
                        "application/octet-stream",
                        &data,
                        &[],
                    );
                } else {
                    drop(st);
                    write_response(&mut stream, 404, "Not Found", "text/plain", b"missing", &[]);
                }
            }
            "DELETE" => {
                let removed = st.files.remove(&path_only).is_some();
                drop(st);
                if removed {
                    write_response(&mut stream, 204, "No Content", "text/plain", b"", &[]);
                } else {
                    write_response(&mut stream, 404, "Not Found", "text/plain", b"missing", &[]);
                }
            }
            _ => {
                drop(st);
                write_response(
                    &mut stream,
                    405,
                    "Method Not Allowed",
                    "text/plain",
                    b"unsupported",
                    &[],
                );
            }
        }
    }

    fn write_response(
        stream: &mut TcpStream,
        status: u16,
        reason: &str,
        content_type: &str,
        body: &[u8],
        extra_headers: &[(&str, &str)],
    ) {
        let mut head = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nContent-Type: {content_type}\r\nConnection: close\r\n",
            body.len()
        );
        for (k, v) in extra_headers {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str("\r\n");
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(body);
        let _ = stream.flush();
    }

    #[test]
    fn config_defaults_normalization_and_validation() {
        let cfg = WebDavConfig::default();
        assert!(!cfg.enabled);
        assert_eq!(cfg.remote_dir, "JavDBDesktop");
        assert_eq!(cfg.keep_snapshots, 10);
        let serialized = serde_json::to_value(&cfg).unwrap();
        assert!(serialized.get("password").is_none());
        let missing_fields: WebDavConfig =
            serde_json::from_str("{\"base_url\":\"http://localhost/dav\"}").unwrap();
        assert_eq!(missing_fields.keep_snapshots, 10);
        assert_eq!(missing_fields.remote_dir, "JavDBDesktop");

        let custom = WebDavConfig {
            base_url: "  http://127.0.0.1:8080/dav  ".into(),
            remote_dir: "  \\foo/bar\\  ".into(),
            ..WebDavConfig::default()
        };
        let client = WebDavClient::new(&custom, "secret", "").unwrap();
        assert_eq!(client.base_url(), "http://127.0.0.1:8080/dav/");
        assert_eq!(client.root_url(), "http://127.0.0.1:8080/dav/foo/bar/");

        let default_dir = WebDavConfig {
            base_url: "https://example.com/webdav/".into(),
            remote_dir: " / ".into(),
            ..WebDavConfig::default()
        };
        assert_eq!(
            WebDavClient::new(&default_dir, "", "").unwrap().root_url(),
            "https://example.com/webdav/JavDBDesktop/"
        );

        for bad_base in ["", "ftp://example.com/dav", "example.com/dav", "http://"] {
            assert!(WebDavClient::new(
                &WebDavConfig {
                    base_url: bad_base.into(),
                    ..WebDavConfig::default()
                },
                "",
                ""
            )
            .is_err());
        }
        for bad_dir in ["../evil", "a/../../b", "foo\\..\\bar"] {
            assert!(WebDavClient::new(
                &WebDavConfig {
                    base_url: "http://127.0.0.1/dav".into(),
                    remote_dir: bad_dir.into(),
                    ..WebDavConfig::default()
                },
                "",
                ""
            )
            .is_err());
        }
    }

    #[test]
    fn mkcol_405_requires_a_verified_existing_collection() {
        let server = MockServer::start("test", "pass");
        let cfg = WebDavConfig {
            base_url: server.base_url(),
            username: "test".into(),
            ..Default::default()
        };
        let client = WebDavClient::new(&cfg, "pass", "").unwrap();
        server.state.lock().unwrap().reject_mkcol = true;
        assert!(client.ensure_dir().unwrap_err().contains("405"));
        server.state.lock().unwrap().reject_mkcol = false;
        client.ensure_dir().unwrap();
        server.state.lock().unwrap().reject_mkcol = true;
        client.ensure_dir().unwrap();
    }

    #[test]
    fn retention_never_deletes_foreign_files_or_new_upload() {
        let server = MockServer::start("test", "pass");
        let cfg = WebDavConfig {
            base_url: server.base_url(),
            username: "test".into(),
            ..Default::default()
        };
        let client = WebDavClient::new(&cfg, "pass", "").unwrap();
        client.ensure_dir().unwrap();
        let new = "javdb_backup_1800000000_123456789.jbk";
        let future = "javdb_backup_1900000000.jbk";
        let old = "javdb_backup_1700000000.jbk";
        for name in ["personal.jbk", "javdb_backup_private.jbk", new, future, old] {
            client.upload(name, b"test").unwrap();
        }
        assert!(client.prune_app_backups(1, "not_uploaded.jbk").is_err());
        assert_eq!(client.prune_app_backups(2, new).unwrap(), [old]);
        assert_eq!(client.prune_app_backups(1, new).unwrap(), [future]);
        for name in ["personal.jbk", "javdb_backup_private.jbk", new] {
            assert_eq!(client.download(name).unwrap(), b"test");
        }
    }

    #[test]
    fn end_to_end_against_local_webdav_server() {
        let username = "测试用户";
        let password = "p@ss中文";
        let server = MockServer::start(username, password);
        let expected_auth = format!(
            "Basic {}",
            STANDARD.encode(format!("{username}:{password}").as_bytes())
        );

        let cfg = WebDavConfig {
            enabled: true,
            base_url: format!("  {}  ", server.base_url()),
            username: username.to_string(),
            remote_dir: " JavDBDesktop/ ".to_string(),
            keep_snapshots: 10,
            ..WebDavConfig::default()
        };
        let client = WebDavClient::new(&cfg, password, "").unwrap();

        let msg = client.test_connection().expect("test_connection succeeds");
        assert!(
            msg.contains("连接成功") && msg.contains("目录已就绪"),
            "unexpected message: {msg}"
        );
        {
            let st = server.state.lock().unwrap();
            assert!(st.dirs.contains("/dav/JavDBDesktop/"));
            assert!(st
                .requests
                .iter()
                .any(|r| r.method == "PROPFIND" && r.depth.as_deref() == Some("0")));
            assert!(st
                .requests
                .iter()
                .filter(|r| r.method != "OPTIONS")
                .all(|r| r.auth.as_deref() == Some(expected_auth.as_str())));
        }

        let nested_client = WebDavClient::new(
            &WebDavConfig {
                remote_dir: "/foo/bar/".into(),
                ..cfg.clone()
            },
            password,
            "",
        )
        .unwrap();
        nested_client.ensure_dir().unwrap();
        nested_client
            .ensure_dir()
            .expect("MKCOL 405 is treated as success");
        {
            let st = server.state.lock().unwrap();
            assert!(st.dirs.contains("/dav/foo/"));
            assert!(st.dirs.contains("/dav/foo/bar/"));
        }

        let special_name = "2026-01-09 中文+备份.jbk";
        let special_data = b"JAVDBBK1\x00\xff encrypted bytes".to_vec();
        assert_eq!(
            client.upload(special_name, &special_data).unwrap(),
            special_name
        );
        for day in 1..=4 {
            let name = format!("2026-01-0{day}.jbk");
            client
                .upload(&name, format!("backup-{day}").as_bytes())
                .unwrap();
        }
        client.upload("notes.txt", b"not a snapshot").unwrap();
        server
            .state
            .lock()
            .unwrap()
            .dirs
            .insert("/dav/JavDBDesktop/0000-child-dir/".into());

        {
            let st = server.state.lock().unwrap();
            assert!(st
                .requests
                .iter()
                .any(|r| r.method == "PUT" && r.path.ends_with(".jbk.part")));
            assert!(st.requests.iter().any(|r| r.method == "MOVE"
                && r.destination
                    .as_deref()
                    .is_some_and(|d| d.ends_with(".jbk") && !d.ends_with(".part"))));
            assert!(!st.files.keys().any(|k| k.ends_with(".part")));
            assert!(st.files.keys().any(|k| k.contains("%20")));
        }

        let backups = client.list_backups().unwrap();
        assert_eq!(
            backups.len(),
            5,
            "only .jbk files, excluding self and collection dirs: {backups:?}"
        );
        assert_eq!(backups[0].name, special_name);
        assert!(backups.windows(2).all(|w| w[0].name >= w[1].name));
        assert!(backups
            .iter()
            .all(|i| !i.is_dir && i.size > 0 && !i.modified.is_empty()));

        let all = client.list_all().unwrap();
        assert_eq!(
            all.len(),
            6,
            "list_all includes notes.txt but excludes collections: {all:?}"
        );
        assert!(all.iter().any(|i| i.name == "notes.txt"));

        let downloaded = client.download(special_name).unwrap();
        assert_eq!(downloaded, special_data);

        let pruned = client.prune_backups(2).unwrap();
        assert_eq!(pruned.len(), 3);
        let remaining = client.list_backups().unwrap();
        assert_eq!(remaining.len(), 2);
        assert_eq!(remaining[0].name, special_name);
        assert_eq!(remaining[1].name, "2026-01-04.jbk");
        assert!(client.prune_backups(0).unwrap().is_empty());
        assert_eq!(client.list_backups().unwrap().len(), 2);

        client.delete("2026-01-04.jbk").unwrap();
        assert_eq!(client.list_backups().unwrap().len(), 1);
        client
            .delete("2026-01-04.jbk")
            .expect("404 DELETE is idempotent success");
        assert_eq!(client.test_and_list().unwrap().len(), 1);

        // MOVE 501 时回退直接 PUT 正式文件。
        server.state.lock().unwrap().reject_move = true;
        client.upload("fallback.jbk", b"fallback-data").unwrap();
        assert_eq!(client.download("fallback.jbk").unwrap(), b"fallback-data");
        {
            let st = server.state.lock().unwrap();
            assert!(st
                .requests
                .iter()
                .any(|r| r.method == "MOVE" && r.path.ends_with("fallback.jbk.part")));
            assert!(st
                .requests
                .iter()
                .any(|r| r.method == "PUT" && r.path.ends_with("/fallback.jbk")));
        }

        // 404 下载错误包含状态码与中文说明。
        let not_found = client.download("missing-file.jbk").unwrap_err();
        assert!(
            not_found.contains("404") && not_found.contains("不存在"),
            "got: {not_found}"
        );

        // 401 认证失败返回友好错误，且不会 panic。
        let bad_client = WebDavClient::new(&cfg, "wrong-password", "").unwrap();
        let auth_err = bad_client.test_connection().unwrap_err();
        assert!(
            auth_err.contains("401") && auth_err.contains("认证失败"),
            "got: {auth_err}"
        );
        let dl_auth_err = bad_client.download("whatever.jbk").unwrap_err();
        assert!(
            dl_auth_err.contains("401") && dl_auth_err.contains("密码"),
            "got: {dl_auth_err}"
        );

        // 路径越界一律拒绝。
        for bad_name in ["../escape.jbk", "a/b.jbk", "..\\evil.jbk", "a..b.jbk", ""] {
            assert!(client.download(bad_name).is_err());
            assert!(client.delete(bad_name).is_err());
            assert!(client.upload(bad_name, b"x").is_err());
        }
    }
}
