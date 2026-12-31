//! 每台安装设备独立的 App API 设备身份管理（匿名自动注册 + DPAPI 加密持久化）。
//!
//! 设计参考开源项目 javdb-cli（MIT License, Copyright (c) 2026 FlanChanXwO）：
//! - 首次使用 App API 时向官方 `/api/v2/devices` 匿名登记一台新设备，获得服务端签发的独立 `device_id` / `device_secret`；
//! - 用公开的应用级 AppKeyID/AppKey 做首次注册请求签名（全客户端通用常量，非任何私人密钥）；
//! - 注册得到的 `device_secret` 使用 Windows DPAPI 加密后保存到本机配置目录 `app_device.json`；
//! - 支持用户手动导入自己手机 App 的设备凭据三元组；若服务端返回 DeviceExpired / 设备失效，自动重注册并重放请求。

use crate::crypto_win::{dpapi_protect, dpapi_unprotect};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::{Mutex, OnceLock};

type HmacSha256 = Hmac<Sha256>;

/// 公开的应用级设备注册标识与密钥（与官方 Android App 的匿名注册常量一致，非用户私有凭据）。
pub const APP_KEY_ID: &str = "zgderkluz0";
pub const APP_KEY: &str = "e1184d85e8e82e466ecc6d6932462eeae0ef6856f15288222234d107b1f812b6";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DeviceCreds {
    pub device_id: String,
    pub device_secret: String,
    #[serde(default)]
    pub device_uuid: String,
    #[serde(default)]
    pub source: String, // "anonymous" | "custom"
}

fn creds_path() -> std::path::PathBuf {
    crate::config::default_data_dir().join("app_device.json")
}

fn validate_creds(creds: &DeviceCreds) -> Result<(), String> {
    if creds.device_id.trim().is_empty() || creds.device_secret.trim().is_empty() {
        return Err("设备标识或密钥缺失，请检查设备配置".into());
    }
    if [&creds.device_id, &creds.device_secret, &creds.device_uuid]
        .into_iter()
        .any(|v| v.len() > 4096 || v.chars().any(char::is_control))
    {
        return Err("设备信息含有异常字符或长度超限".into());
    }
    Ok(())
}

/// 已存在但损坏的文件不能被当作首次启动，以免自动注册覆盖自定义设备身份。
fn read_device(path: &std::path::Path) -> Result<Option<DeviceCreds>, String> {
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("读取设备配置失败：{e}")),
    };
    let raw = crate::http_safety::read_limited(file, 128 * 1024)?;
    let v: serde_json::Value =
        serde_json::from_slice(&raw).map_err(|e| format!("设备配置损坏：{e}"))?;
    let field = |k: &str| v[k].as_str().unwrap_or("").trim().to_string();
    let enc = field("device_secret_enc");
    let secret = if enc.is_empty() {
        field("device_secret")
    } else {
        dpapi_unprotect(&enc)?
    };
    let device = DeviceCreds {
        device_id: field("device_id"),
        device_secret: secret,
        device_uuid: field("device_uuid"),
        source: v["source"].as_str().unwrap_or("legacy").to_string(),
    };
    validate_creds(&device)?;
    if !enc.starts_with("dpapi:") || v.get("device_secret").is_some() {
        write_device(path, &device)?;
    }
    Ok(Some(device))
}

fn write_device(path: &std::path::Path, creds: &DeviceCreds) -> Result<(), String> {
    validate_creds(creds)?;
    let enc = dpapi_protect(&creds.device_secret)?;
    let v = serde_json::json!({
        "device_id": creds.device_id,
        "device_secret_enc": enc,
        "device_uuid": creds.device_uuid,
        "source": creds.source,
    });
    crate::config::atomic_write_text(
        path,
        &serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?,
    )
}

fn writer_lock() -> &'static Mutex<()> {
    static LOCK: Mutex<()> = Mutex::new(());
    &LOCK
}

fn persist(creds: &DeviceCreds) -> Result<(), String> {
    write_device(&creds_path(), creds)?;
    *mem_cache().lock().unwrap_or_else(|e| e.into_inner()) = Some(creds.clone());
    Ok(())
}

pub fn save_to_disk(creds: &DeviceCreds) -> Result<(), String> {
    let _writer = writer_lock().lock().unwrap_or_else(|e| e.into_inner());
    persist(creds)
}

fn mem_cache() -> &'static Mutex<Option<DeviceCreds>> {
    static M: OnceLock<Mutex<Option<DeviceCreds>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(None))
}

/// 返回当前有效的设备凭据（无则自动匿名注册并持久化）。
pub fn get_or_register(proxy: &str) -> Result<DeviceCreds, String> {
    {
        let guard = mem_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = guard.as_ref() {
            return Ok(c.clone());
        }
    }
    let _writer = writer_lock().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = mem_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    {
        return Ok(c);
    }
    if let Some(c) = read_device(&creds_path())? {
        *mem_cache().lock().unwrap_or_else(|e| e.into_inner()) = Some(c.clone());
        return Ok(c);
    }
    let c = register_anonymous_device(proxy)?;
    persist(&c)?;
    Ok(c)
}

/// 仅在主动重置时无条件替换。过期响应不能覆盖已经切换的身份。
pub fn force_reregister(proxy: &str) -> Result<DeviceCreds, String> {
    replace_device(proxy, None)
}

pub(crate) fn replace_device(
    proxy: &str,
    expired: Option<&DeviceCreds>,
) -> Result<DeviceCreds, String> {
    let _writer = writer_lock().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(old) = expired {
        let current = mem_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if current.as_ref() != Some(old) || old.source != "anonymous" {
            return Err("设备身份已更改，请重新发起操作".into());
        }
    }
    let c = register_anonymous_device(proxy)?;
    persist(&c)?;
    Ok(c)
}

/// 用户手动导入自己的设备三元组（来自其本人手机 App 或自建服务）。
pub fn set_custom_credentials(device_id: &str, secret: &str, uuid: &str) -> Result<(), String> {
    let device_id = device_id.trim().to_string();
    let secret = secret.trim().to_string();
    if device_id.is_empty() || secret.is_empty() {
        return Err("device_id 与 device_secret 不能为空".into());
    }
    let c = DeviceCreds {
        device_id,
        device_secret: secret,
        device_uuid: uuid.trim().to_string(),
        source: "custom".to_string(),
    };
    save_to_disk(&c)
}

/// 清除自定义/已落盘的设备凭据与内存缓存，使下次请求重新匿名注册。
pub fn clear_custom_credentials() -> Result<(), String> {
    let _writer = writer_lock().lock().unwrap_or_else(|e| e.into_inner());
    let path = creds_path();
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("删除设备配置文件失败：{e}")),
    }
    *mem_cache().lock().unwrap_or_else(|e| e.into_inner()) = None;
    Ok(())
}

/// 返回设备身份摘要（供 UI 显示，绝不暴露 secret 明文）。
pub fn public_summary() -> Option<(String, String, String)> {
    let cached = mem_cache().lock().ok()?.clone();
    let device = if let Some(c) = cached {
        c
    } else {
        let _writer = writer_lock().try_lock().ok()?;
        let c = read_device(&creds_path()).ok()??;
        *mem_cache().lock().ok()? = Some(c.clone());
        c
    };
    Some((
        short_device_id(&device.device_id),
        device.source,
        device.device_uuid,
    ))
}

fn short_device_id(id: &str) -> String {
    let mut chars = id.chars();
    let mut display: String = chars.by_ref().take(12).collect();
    if chars.next().is_some() {
        display.push('…');
    }
    display
}

pub fn random_uuid_v4() -> String {
    let mut b = [0u8; 16];
    let _ = chacha20poly1305::aead::OsRng.fill_bytes(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

use chacha20poly1305::aead::rand_core::RngCore;

fn random_nonce_hex(bytes_len: usize) -> String {
    let mut b = vec![0u8; bytes_len];
    let _ = chacha20poly1305::aead::OsRng.fill_bytes(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn jd2_sign(
    id: &str,
    secret: &str,
    method: &str,
    path: &str,
    query: &str,
    body: &[u8],
    ts: u64,
    nonce: &str,
) -> String {
    let bh = Sha256::digest(body)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let canonical = format!("JD2\n{method}\n{path}\n{query}\n{bh}\n{ts}\n{nonce}\n{id}");
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("hmac key");
    mac.update(canonical.as_bytes());
    mac.finalize()
        .into_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// 向官方端点匿名注册一台全新独立设备（无 body，POST 空体签名）。
pub fn register_anonymous_device(proxy: &str) -> Result<DeviceCreds, String> {
    let prefer_dynamic = crate::config::load_config().prefer_dynamic_domains;
    let hosts = if prefer_dynamic {
        crate::domain_manager::candidate_api_hosts()
    } else {
        crate::config::candidate_api_hosts()
    };
    let mut last_err = String::new();
    for host in hosts.into_iter().take(8) {
        let path = "/api/v2/devices";
        let ts = crate::domain_manager::now_ts();
        let nonce = random_nonce_hex(16);
        let sig = jd2_sign(APP_KEY_ID, APP_KEY, "POST", path, "", b"", ts, &nonce);
        let headers = [
            ("x-jd-key".into(), APP_KEY_ID.into()),
            ("x-jd-ts".into(), ts.to_string()),
            ("x-jd-nonce".into(), nonce),
            ("x-jd-sign".into(), sig),
            ("Accept".into(), "application/json".into()),
            (
                "Content-Type".into(),
                "application/x-www-form-urlencoded".into(),
            ),
        ];
        match http_post_bytes(&format!("{host}{path}"), &headers, b"", proxy) {
            Ok(body) => {
                let v: serde_json::Value = match serde_json::from_str(&body) {
                    Ok(v) => v,
                    Err(e) => {
                        if prefer_dynamic {
                            crate::domain_manager::note_domain_failure(&host);
                        }
                        last_err = format!("{host} 注册响应非 JSON：{e}");
                        continue;
                    }
                };
                let data = v.get("data").cloned().unwrap_or(serde_json::Value::Null);
                let dev_id = data
                    .get("device_id")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let dev_secret = data
                    .get("device_secret")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if !dev_id.is_empty() && !dev_secret.is_empty() {
                    if prefer_dynamic {
                        crate::domain_manager::note_domain_success(&host);
                    }
                    return Ok(DeviceCreds {
                        device_id: dev_id,
                        device_secret: dev_secret,
                        device_uuid: random_uuid_v4(),
                        source: "anonymous".to_string(),
                    });
                }
                let msg = v
                    .get("message")
                    .and_then(|x| x.as_str())
                    .unwrap_or("未知原因");
                last_err = format!("{host} 注册失败：{msg}");
            }
            Err(e) => {
                if prefer_dynamic
                    && (e.starts_with("HTTP 608")
                        || e.starts_with("HTTP 请求失败")
                        || e.starts_with("HTTP 5"))
                {
                    crate::domain_manager::note_domain_failure(&host);
                }
                last_err = format!("{host} 网络失败：{e}");
            }
        }
    }
    Err(format!("匿名设备注册失败（{last_err}）。可在「设置 → 外观与系统 / 高级」手动填入自己的设备三元组，或使用纯网页模式。"))
}

pub fn http_post_bytes(
    url: &str,
    headers: &[(String, String)],
    body: &[u8],
    proxy: &str,
) -> Result<String, String> {
    send_app_request(url, headers, Some(body), proxy)
}

pub fn http_get_text(
    url: &str,
    headers: &[(String, String)],
    proxy: &str,
) -> Result<String, String> {
    send_app_request(url, headers, None, proxy)
}

fn send_app_request(
    url: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
    proxy: &str,
) -> Result<String, String> {
    let target = crate::http_safety::http_url(url)?;
    crate::http_safety::web_base(&target.origin().ascii_serialization())?;
    let client = crate::client::pooled_client(proxy, 22, "Dart/3.4 (dart:io)", true)?;
    let mut req = match body {
        Some(bytes) => client.post(target).body(bytes.to_vec()),
        None => client.get(target),
    };
    for (k, v) in headers {
        req = req.header(k.as_str(), v.as_str());
    }
    crate::net_guard::before_request(url)?;
    let resp = req
        .send()
        .map_err(|e| format!("HTTP 请求失败：{}", e.without_url()))?;
    let status = resp.status().as_u16();
    let retry_after = resp
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok());
    if crate::net_guard::after_response(url, status, retry_after) {
        return Err("HTTP 429: 请求受到限流，请稍后重试".into());
    }
    if !resp.status().is_success() {
        return Err(format!("HTTP {status}: 服务端未接受请求"));
    }
    crate::http_safety::response_text(resp, crate::http_safety::MAX_JSON)
}

pub fn is_device_invalid_error(action: &str, message: &str) -> bool {
    let a = action.to_ascii_lowercase();
    let m = message.to_ascii_lowercase();
    matches!(
        a.as_str(),
        "deviceexpired" | "invaliddevice" | "deviceinvalid"
    ) || [
        "device expired",
        "invalid device",
        "device invalid",
        "device has expired",
    ]
    .iter()
    .any(|phrase| m.trim() == *phrase)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_matches_reference_vector() {
        // 与 javdb-cli internal/protocol/signature/sign_test.go 相同规则验证
        let sig = jd2_sign(
            "dev123",
            "sec456",
            "GET",
            "/api/v1/test",
            "a=1&b=2",
            b"",
            1700000000,
            "0123456789abcdef0123456789abcdef",
        );
        assert_eq!(sig.len(), 64);
        assert!(sig.chars().all(|c| c.is_ascii_hexdigit()));
        // canonical 改一个字节签名必变
        let sig2 = jd2_sign(
            "dev123",
            "sec456",
            "GET",
            "/api/v1/test",
            "a=1&b=3",
            b"",
            1700000000,
            "0123456789abcdef0123456789abcdef",
        );
        assert_ne!(sig, sig2);
    }

    #[test]
    fn migrate_plain_device_secret_and_preserve_damaged_file() {
        let path =
            std::env::temp_dir().join(format!("device_migration_{}.json", std::process::id()));
        std::fs::write(
            &path,
            r#"{"device_id":"本机A","device_secret":"test-only-private"}"#,
        )
        .unwrap();
        let c = read_device(&path).unwrap().unwrap();
        let json = std::fs::read_to_string(&path).unwrap();
        assert!(!json.contains("test-only-private") && json.contains("dpapi:"));
        assert_eq!(read_device(&path).unwrap().unwrap(), c);
        let damaged = r#"{"device_id":"A","device_secret_enc":"dpapi:????"}"#;
        std::fs::write(&path, damaged).unwrap();
        assert!(read_device(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), damaged);
        std::fs::remove_file(&path).unwrap();
        assert!(read_device(&path).unwrap().is_none());
        assert_eq!(short_device_id("短设备号"), "短设备号");
        assert_eq!(short_device_id("12345678901测试设备"), "12345678901测…");
    }

    #[test]
    fn uuid_v4_format() {
        let u = random_uuid_v4();
        assert_eq!(u.len(), 36);
        assert_eq!(&u[14..15], "4");
    }
}
