//! 离线网盘（115）推送与远程 aria2 自定义任务下发辅助。
//!
//! 115 离线（离线下载）公开网页 API（需用户在浏览器登录 115 后复制 Cookie 填入）：
//! - 添加磁力任务：`POST https://115.com/web/lixianssp/?ct=lixian&ac=add_task_url`
//!   表单 `url=<magnet>&uid=<uid>`（`uid` 从 Cookie 的 `UID` 字段获取，形如 `uid_timestamp`）
//! - 也可使用 `ac=add_task_urls` 批量添加（换行分隔）。
//!
//! 同时提供「远程 aria2」下发：即把磁链发送到非本机的 aria2 JSON-RPC（例如 NAS / 路由器 / VPS 上的 aria2），
//! 此时 `add_magnet` 已支持任意 `aria2_url`，这里额外提供测试连接与查看空间信息。

use serde_json::{json, Value};

fn http_client_no_proxy() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())
}

/// 从 115 Cookie 提取用户 UID（Cookie 中通常包含 `UID=xxx_...` 或 `115_AUTH`）。
pub fn extract_115_uid(cookie: &str) -> String {
    for pair in cookie.split(';') {
        let p = pair.trim();
        if let Some((k, v)) = p.split_once('=') {
            if k.eq_ignore_ascii_case("UID") && !v.is_empty() {
                return v.to_string();
            }
        }
    }
    String::new()
}

/// 将磁力链接提交到 115 离线空间。返回 115 服务器返回的 message / error_msg。
pub fn push_to_115(magnet: &str, cookie: &str) -> Result<String, String> {
    if cookie.trim().is_empty() {
        return Err("未填写 115 Cookie（浏览器登录 115.com 后复制 Cookie 粘贴到设置）".into());
    }
    if !magnet.starts_with("magnet:") && !magnet.starts_with("ed2k:") {
        return Err("仅支持 magnet 或 ed2k 链接推送到 115 离线".into());
    }
    let uid = extract_115_uid(cookie);
    let client = http_client_no_proxy()?;
    let resp = client
        .post("https://115.com/web/lixianssp/?ct=lixian&ac=add_task_url")
        .header("Cookie", cookie)
        .header(
            "User-Agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
        )
        .header("Referer", "https://115.com/")
        .form(&[("url", magnet), ("uid", &uid)])
        .send()
        .map_err(|e| format!("连接 115 失败：{e}"))?;
    let status = resp.status().as_u16();
    let body = resp.text().unwrap_or_default();
    if status == 401 || status == 403 || body.contains("login") {
        return Err("115 Cookie 无效或未登录，请重新登录 115.com 复制 Cookie".into());
    }
    if let Ok(v) = serde_json::from_str::<Value>(&body) {
        let ok = v.get("state").and_then(|x| x.as_bool()).unwrap_or(false);
        let msg = v
            .get("message")
            .or_else(|| v.get("error_msg"))
            .and_then(|x| x.as_str())
            .unwrap_or("");
        if ok || msg.contains("添加") || msg.contains("成功") {
            return Ok(if msg.is_empty() {
                "已添加到 115 离线任务".into()
            } else {
                format!("115：{msg}")
            });
        }
        return Err(if msg.is_empty() {
            format!(
                "115 添加失败：{}",
                body.chars().take(120).collect::<String>()
            )
        } else {
            format!("115：{msg}")
        });
    }
    Err(format!(
        "115 返回非预期响应（HTTP {status}）：{}",
        body.chars().take(120).collect::<String>()
    ))
}

/// 测试远程 aria2 JSON-RPC 连接并返回版本与活跃任务数。
pub fn test_aria2_rpc(url: &str, token: &str) -> Result<String, String> {
    let cfg = crate::config::DownloadConfig {
        client: "aria2".into(),
        aria2_url: url.to_string(),
        aria2_token_enc: crate::crypto_win::dpapi_protect(token).unwrap_or_default(),
        ..Default::default()
    };
    let ver = aria_rpc(&cfg, "aria2.getVersion", vec![])?;
    let active = aria_rpc(&cfg, "aria2.getGlobalStat", vec![])?;
    let vstr = ver.get("version").and_then(|x| x.as_str()).unwrap_or("?");
    let nactive = active
        .get("numActive")
        .and_then(|x| x.as_str())
        .unwrap_or("0");
    Ok(format!("已连接 aria2 v{vstr}，当前活跃下载 {nactive} 个"))
}

fn aria_rpc(
    cfg: &crate::config::DownloadConfig,
    method: &str,
    params: Vec<Value>,
) -> Result<Value, String> {
    let mut p: Vec<Value> = Vec::new();
    if !cfg.aria2_token().is_empty() {
        p.push(json!(format!("token:{}", cfg.aria2_token())));
    }
    p.extend(params);
    let c = http_client_no_proxy()?;
    let body = json!({"jsonrpc":"2.0","id":"javdb","method":method,"params":p}).to_string();
    let r = c
        .post(cfg.aria2_url.trim())
        .header("Content-Type", "application/json")
        .body(body)
        .send()
        .map_err(|e| format!("连接失败：{e}"))?;
    let t = r.text().unwrap_or_default();
    let v: Value = serde_json::from_str(&t)
        .map_err(|_| format!("非 JSON 响应：{}", t.chars().take(80).collect::<String>()))?;
    if let Some(e) = v.get("error") {
        return Err(format!(
            "RPC 错误：{}",
            e.get("message").and_then(|x| x.as_str()).unwrap_or("?")
        ));
    }
    Ok(v.get("result").cloned().unwrap_or(Value::Null))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uid_extraction() {
        assert_eq!(
            extract_115_uid("CID=x; UID=12345678_abcd_99; KID=1"),
            "12345678_abcd_99"
        );
        assert_eq!(extract_115_uid("CID=x"), "");
    }
}
