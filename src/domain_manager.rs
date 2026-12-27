//! 动态域名配置管理：`/api/v1/startup` 下发的 `backup_domains_data` 解密、线路排序/轮转、时钟偏移校时与持久化。
//!
//! 协议参数来源（公开逆向文档与官方 App 公开常量，本文件为独立 Rust 实现）：
//! - `getDecryptString`：MD5(key) 32 位小写 hex 作为逐字节减数，索引取 `min(i, 31)`（截断而非取模），
//!   结果为 Latin-1 字节串（内层 Base64），再 Base64 解码得到明文。
//! - `backup_domains_data` 本体为 AES-128-CBC(PKCS7) 密文，key/iv 分别由 s1/s2 常量经
//!   `get_decrypt_string` 派生（accessKey=`"30820"`，iv key=`"astarte"`）。

use aes::cipher::{generic_array::GenericArray, BlockDecrypt, KeyInit};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_API_DOMAIN: &str = "https://jdforrepam.com";
pub const FALLBACK_WEB_DOMAIN: &str = "https://javdb.com";
pub const DEFAULT_IMAGE_ENDPOINT: &str = "https://tp.spfcas.com/rhe951l4q";

/// APK 证书 DER 前 5 字符（accessKey），用于派生 AES key。
const ACCESS_KEY_SECRET: &str = "30820";
/// Flutter 应用名 Astarte，用于派生 AES IV。
const IV_DERIVE_SECRET: &str = "astarte";
/// 来自 splash_page.dart 的加密 AES key / IV 常量（外层 Base64(JSON 整数数组)）。
const S1_KEY_BLOB: &str = "WzE5OSwxNjksMTYwLDE3NCwxOTksMTA2LDEyNCwxNzQsMTM4LDE3MywxNjIsMTQ5LDE5MCwxNzksMTU3LDIwNiwxMjgsMjA5LDEyNSwxNzIsMTI4LDE4MiwxNjIsMTYxXQ==";
const S2_IV_BLOB: &str = "WzE1MSwxNDMsMTI3LDEwMywxOTksMTQwLDIwMCwxNjksMTU3LDE2MiwxNjUsMTAxLDE5OCwxNjMsMTc0LDE1NywyMDMsMTI1LDE1NiwxNjksMTQxLDIyMCwxMTEsMTYyXQ==";

const MAX_CLOCK_OFFSET_SECS: i64 = 86_400; // ±24 小时
const ENV_STORAGE_DIR: &str = "JAVDB_DOMAIN_STATE_DIR";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct DomainConfig {
    pub api_domains: Vec<String>,
    pub active_domain: String,
    pub backup_urls: Vec<String>,
    pub unblock_app_domain: String,
    pub permanent_app_domain: String,
    pub unblocked_web_domain: String,
    pub image_endpoint: String,
    pub clock_offset: i64,
    pub updated_at: u64,
    pub last_ok_domain: String,
    pub failed_domains: Vec<String>,
}

impl Default for DomainConfig {
    fn default() -> Self {
        Self {
            api_domains: vec![
                DEFAULT_API_DOMAIN.to_string(),
                FALLBACK_WEB_DOMAIN.to_string(),
            ],
            active_domain: DEFAULT_API_DOMAIN.to_string(),
            backup_urls: Vec::new(),
            unblock_app_domain: String::new(),
            permanent_app_domain: String::new(),
            unblocked_web_domain: FALLBACK_WEB_DOMAIN.to_string(),
            image_endpoint: DEFAULT_IMAGE_ENDPOINT.to_string(),
            clock_offset: 0,
            updated_at: 0,
            last_ok_domain: String::new(),
            failed_domains: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// 存储位置与缓存
// ---------------------------------------------------------------------------

thread_local! {
    static THREAD_STORAGE_DIR: RefCell<Option<PathBuf>> = RefCell::new(None);
}

fn global_storage_override() -> &'static Mutex<Option<PathBuf>> {
    static G: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    G.get_or_init(|| Mutex::new(None))
}

/// 测试专用：重定向 `domain_state.json` 所在目录（`None` 清除重定向）。
/// 优先级：线程级重定向 > 本全局重定向 > `JAVDB_DOMAIN_STATE_DIR` 环境变量 > 默认 APPDATA 目录。
#[doc(hidden)]
pub fn set_storage_dir_for_test(dir: Option<PathBuf>) {
    *global_storage_override()
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = dir;
}

/// 单元测试内并行安全使用：只重定向当前测试线程的存储目录，并避免读真实用户 config.json。
#[cfg(test)]
fn set_thread_storage_for_test(dir: Option<PathBuf>) {
    THREAD_STORAGE_DIR.with(|cell| *cell.borrow_mut() = dir);
}

fn storage_override_active() -> bool {
    let thread_set = THREAD_STORAGE_DIR.with(|c| c.borrow().is_some());
    if thread_set {
        return true;
    }
    if global_storage_override()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some()
    {
        return true;
    }
    std::env::var_os(ENV_STORAGE_DIR)
        .map(|s| !s.is_empty())
        .unwrap_or(false)
}

fn storage_dir() -> PathBuf {
    if let Some(p) = THREAD_STORAGE_DIR.with(|c| c.borrow().clone()) {
        return p;
    }
    if let Some(p) = global_storage_override()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    {
        return p;
    }
    if let Some(p) = std::env::var_os(ENV_STORAGE_DIR).filter(|s| !s.is_empty()) {
        return PathBuf::from(p);
    }
    crate::config::default_data_dir()
}

fn state_path() -> PathBuf {
    storage_dir().join("domain_state.json")
}

fn cache() -> &'static RwLock<Option<DomainConfig>> {
    static C: OnceLock<RwLock<Option<DomainConfig>>> = OnceLock::new();
    C.get_or_init(|| RwLock::new(None))
}

fn mutate_lock() -> &'static Mutex<()> {
    static L: OnceLock<Mutex<()>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(()))
}

static CLOCK_OFFSET: AtomicI64 = AtomicI64::new(0);
static OFFSET_LOADED: AtomicBool = AtomicBool::new(false);

fn local_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn local_unix_u64() -> u64 {
    local_unix().max(0) as u64
}

fn read_disk_raw() -> Option<DomainConfig> {
    let raw =
        crate::http_safety::read_limited(fs::File::open(state_path()).ok()?, 1024 * 1024).ok()?;
    serde_json::from_slice::<DomainConfig>(&raw).ok()
}

fn sanitize_config(cfg: &mut DomainConfig) {
    let mut clean_apis: Vec<String> = Vec::new();
    for d in &cfg.api_domains {
        if let Some(n) = normalize_base_url(d) {
            if !clean_apis.iter().any(|x| x.eq_ignore_ascii_case(&n)) {
                clean_apis.push(n);
            }
        }
    }
    if clean_apis.is_empty() {
        clean_apis = vec![
            DEFAULT_API_DOMAIN.to_string(),
            FALLBACK_WEB_DOMAIN.to_string(),
        ];
    }
    cfg.api_domains = clean_apis;

    if let Some(act) = normalize_base_url(&cfg.active_domain) {
        cfg.active_domain = act;
    } else {
        cfg.active_domain = cfg
            .api_domains
            .first()
            .cloned()
            .unwrap_or_else(|| DEFAULT_API_DOMAIN.to_string());
    }

    let mut failed: Vec<String> = Vec::new();
    for f in &cfg.failed_domains {
        if let Some(n) = normalize_base_url(f) {
            if !failed.iter().any(|x| x.eq_ignore_ascii_case(&n)) {
                failed.push(n);
            }
        }
    }
    cfg.failed_domains = failed;
    cfg.clock_offset = cfg
        .clock_offset
        .clamp(-MAX_CLOCK_OFFSET_SECS, MAX_CLOCK_OFFSET_SECS);
}

/// `load()` 读取持久化配置并刷新内存缓存与校时原子量。
pub fn load() -> DomainConfig {
    if !storage_override_active() {
        if let Ok(g) = cache().read() {
            if let Some(c) = g.clone() {
                return c; // 命中进程内缓存，避免每次请求读盘反序列化
            }
        }
    }
    refresh_cache()
}

pub fn save(cfg: &DomainConfig) -> Result<(), String> {
    let mut cfg = cfg.clone();
    sanitize_config(&mut cfg);
    let text =
        serde_json::to_string_pretty(&cfg).map_err(|e| format!("序列化域名配置失败：{e}"))?;
    crate::config::atomic_write_text(&state_path(), &text)?;
    CLOCK_OFFSET.store(cfg.clock_offset, Ordering::Relaxed);
    OFFSET_LOADED.store(true, Ordering::Release);
    if !storage_override_active() {
        if let Ok(mut g) = cache().write() {
            *g = Some(cfg.clone());
        }
    }
    Ok(())
}

pub fn refresh_cache() -> DomainConfig {
    let mut cfg = read_disk_raw().unwrap_or_default();
    sanitize_config(&mut cfg);
    CLOCK_OFFSET.store(cfg.clock_offset, Ordering::Relaxed);
    OFFSET_LOADED.store(true, Ordering::Release);
    if !storage_override_active() {
        if let Ok(mut g) = cache().write() {
            *g = Some(cfg.clone());
        }
    }
    cfg
}

/// 供签名处低延迟读取的 clock_offset（秒）。
pub fn active_clock_offset() -> i64 {
    if !OFFSET_LOADED.load(Ordering::Acquire) {
        static INIT_LOCK: Mutex<()> = Mutex::new(());
        let _guard = INIT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if !OFFSET_LOADED.load(Ordering::Acquire) {
            refresh_cache();
        }
    }
    CLOCK_OFFSET.load(Ordering::Relaxed)
}

pub fn now_ts() -> u64 {
    (local_unix() as i128 + active_clock_offset() as i128).clamp(0, u64::MAX as i128) as u64
}

pub fn image_endpoint() -> String {
    let cfg = load();
    normalize_image_endpoint(&cfg.image_endpoint)
        .unwrap_or_else(|| DEFAULT_IMAGE_ENDPOINT.to_string())
}

pub fn domain_status_summary() -> String {
    let cfg = load();
    let failed: HashSet<String> = cfg
        .failed_domains
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();
    let mut usable = Vec::new();
    for u in cfg
        .api_domains
        .iter()
        .chain(std::iter::once(&cfg.active_domain))
    {
        if let Some(n) = normalize_base_url(u) {
            if !failed.contains(&n.to_ascii_lowercase())
                && !usable.iter().any(|x: &String| x.eq_ignore_ascii_case(&n))
            {
                usable.push(n);
            }
        }
    }
    let active = if cfg.active_domain.trim().is_empty() {
        DEFAULT_API_DOMAIN
    } else {
        cfg.active_domain.trim()
    };
    let updated = if cfg.updated_at > 0 {
        cfg.updated_at.to_string()
    } else {
        "尚未更新".to_string()
    };
    format!(
        "主用域名：{active} ｜ 可用域名：{} 个 ｜ clock_offset：{} 秒 ｜ 最近更新：{}",
        usable.len(),
        cfg.clock_offset,
        updated
    )
}

fn normalize_image_endpoint(raw: &str) -> Option<String> {
    let s = raw.trim().trim_end_matches('/');
    if s.is_empty() || s.chars().any(char::is_whitespace) {
        return None;
    }
    let with_scheme = if s.starts_with("https://") || s.starts_with("http://") {
        s.to_string()
    } else if !s.contains("://") {
        format!("https://{s}")
    } else {
        return None;
    };
    let u = crate::http_safety::http_url(&with_scheme).ok()?;
    if u.query().is_some() || u.fragment().is_some() {
        return None;
    }
    if u.host_str().unwrap_or("").is_empty() || !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    Some(with_scheme.trim_end_matches('/').to_string())
}

// ---------------------------------------------------------------------------
// URL 规范化与候选排序
// ---------------------------------------------------------------------------

/// 将域名/base URL 规范为 `scheme://host[:port]`（默认补 `https://`，去尾斜杠与路径，小写 host）。
pub fn normalize_base_url(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() || s.chars().any(char::is_whitespace) {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    let candidate = if lower.starts_with("https://") {
        format!("https://{}", &s[8..])
    } else if lower.starts_with("http://") {
        format!("http://{}", &s[7..])
    } else if s.contains("://") {
        return None;
    } else {
        format!("https://{s}")
    };
    let u = crate::http_safety::http_url(&candidate).ok()?;
    if !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    let host = u.host_str()?.trim().to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    let host_fmt = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host
    };
    match u.port() {
        Some(p) => Some(format!("{}://{}:{}", u.scheme(), host_fmt, p)),
        None => Some(format!("{}://{}", u.scheme(), host_fmt)),
    }
}

fn is_failed(cfg: &DomainConfig, url: &str) -> bool {
    cfg.failed_domains
        .iter()
        .any(|f| f.eq_ignore_ascii_case(url))
}

fn push_unique(out: &mut Vec<String>, value: Option<String>) {
    if let Some(v) = value {
        if !out.iter().any(|x| x.eq_ignore_ascii_case(&v)) {
            out.push(v);
        }
    }
}

fn push_https_unique(out: &mut Vec<String>, value: Option<String>) {
    if let Some(v) = value.filter(|s| s.starts_with("https://")) {
        push_unique(out, Some(v));
    }
}

/// 纯函数：自定义 base（非默认）→ 未失败的 active / last_ok → 未失败的 api_domains → 兜底 → failed 垫底。
pub fn rank_candidates(cfg: &DomainConfig, custom_base: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(cb) = custom_base
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case(FALLBACK_WEB_DOMAIN))
    {
        push_https_unique(&mut out, normalize_base_url(cb));
    }

    let act = normalize_base_url(&cfg.active_domain);
    if let Some(a) = act.as_ref().filter(|a| !is_failed(cfg, a)) {
        push_https_unique(&mut out, Some(a.clone()));
    }
    let last_ok = normalize_base_url(&cfg.last_ok_domain);
    if let Some(l) = last_ok.as_ref().filter(|l| !is_failed(cfg, l)) {
        push_https_unique(&mut out, Some(l.clone()));
    }

    for d in &cfg.api_domains {
        if let Some(n) = normalize_base_url(d) {
            if n.starts_with("https://") && !is_failed(cfg, &n) {
                push_https_unique(&mut out, Some(n));
            }
        }
    }

    // 兜底项：未失败时提前兜底，失败时也保证在 failed 段出现一次（去重）。
    push_https_unique(&mut out, Some(DEFAULT_API_DOMAIN.to_string()));
    push_https_unique(&mut out, Some(FALLBACK_WEB_DOMAIN.to_string()));

    for f in &cfg.failed_domains {
        push_https_unique(&mut out, normalize_base_url(f));
    }
    out
}

pub fn candidate_api_hosts() -> Vec<String> {
    let cfg = load();
    let custom_base = if storage_override_active() {
        None
    } else {
        let b = crate::config::load_config().base_url;
        let trimmed = b.trim().trim_end_matches('/');
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case(FALLBACK_WEB_DOMAIN) {
            None
        } else {
            Some(b)
        }
    };
    rank_candidates(&cfg, custom_base.as_deref())
}

/// HTTP 608（线路被封）或无 HTTP 响应的连接错误（status=0）需要轮换线路。
pub fn should_rotate_domain(status: u16) -> bool {
    status == 608 || status == 0
}

/// 兼容响应体里业务码为 608 的情况（例如被网关改写为 HTTP 200 下发业务错误码）。
pub fn is_domain_blocked_response(status: u16, body: &str) -> bool {
    if should_rotate_domain(status) {
        return true;
    }
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        for key in ["code", "status", "err_code", "errno"] {
            if v.get(key).and_then(|x| x.as_u64()) == Some(608) {
                return true;
            }
        }
    }
    false
}

pub fn note_domain_failure(host: &str) {
    let key =
        normalize_base_url(host).unwrap_or_else(|| host.trim().trim_end_matches('/').to_string());
    if key.is_empty() {
        return;
    }
    let _guard = mutate_lock().lock().unwrap_or_else(|e| e.into_inner());
    let mut cfg = load();
    let mut changed = false;
    if !cfg
        .failed_domains
        .iter()
        .any(|f| f.eq_ignore_ascii_case(&key))
    {
        cfg.failed_domains.push(key.clone());
        changed = true;
    }
    // 当前 active 失败时切到下一个未失败候选。
    let active_failed =
        cfg.active_domain.eq_ignore_ascii_case(&key) || is_failed(&cfg, &cfg.active_domain);
    if active_failed {
        if let Some(next) = rank_candidates(&cfg, None)
            .into_iter()
            .find(|c| !is_failed(&cfg, c))
        {
            if !cfg.active_domain.eq_ignore_ascii_case(&next) {
                cfg.active_domain = next;
                changed = true;
            }
        }
    }
    if changed {
        cfg.updated_at = local_unix_u64();
        let _ = save(&cfg);
    }
}

pub fn note_domain_success(host: &str) {
    let Some(key) = normalize_base_url(host) else {
        return;
    };
    let _guard = mutate_lock().lock().unwrap_or_else(|e| e.into_inner());
    let mut cfg = load();
    let changed = !cfg.active_domain.eq_ignore_ascii_case(&key)
        || !cfg.last_ok_domain.eq_ignore_ascii_case(&key)
        || cfg
            .failed_domains
            .iter()
            .any(|f| f.eq_ignore_ascii_case(&key));
    if !changed {
        return; // 防抖：重复成功且状态未变时不写盘
    }
    cfg.active_domain = key.clone();
    cfg.last_ok_domain = key.clone();
    cfg.failed_domains.retain(|f| !f.eq_ignore_ascii_case(&key));
    cfg.updated_at = local_unix_u64();
    let _ = save(&cfg);
}

// ---------------------------------------------------------------------------
// getDecryptString 与 AES-128-CBC 解密
// ---------------------------------------------------------------------------

/// 实现 Dart `getDecryptString`：MD5(key) hex 逐字节相减（索引 `min(i, 31)`），再做内层 Base64 解码。
pub fn get_decrypt_string(b64_blob: &str, key: &str) -> Result<String, String> {
    let md5_hex = format!("{:x}", md5::compute(key.as_bytes()));
    let key_bytes = md5_hex.as_bytes();
    if key_bytes.len() != 32 {
        return Err("MD5 长度异常".to_string());
    }

    let outer_clean: String = b64_blob.chars().filter(|c| !c.is_whitespace()).collect();
    let outer_bytes = B64
        .decode(outer_clean.as_bytes())
        .map_err(|e| format!("外层 Base64 解码失败：{e}"))?;
    let arr: Vec<Value> =
        serde_json::from_slice(&outer_bytes).map_err(|e| format!("JSON 整数数组解析失败：{e}"))?;

    let mut inner_b64 = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let n = item
            .as_i64()
            .ok_or_else(|| format!("第 {i} 个元素不是整数：{item}"))?;
        let diff = n - key_bytes[i.min(31)] as i64;
        if !(0..=255).contains(&diff) {
            return Err(format!("第 {i} 个字节减法结果越界（{diff}）"));
        }
        inner_b64.push(diff as u8);
    }

    // 内层为 Latin-1 可读的 ASCII Base64 串；非 ASCII 也按 UTF-8 尝试后由 Base64 解码校验。
    let inner_str =
        String::from_utf8(inner_b64).map_err(|e| format!("内层 Base64 字符串非 UTF-8：{e}"))?;
    let inner_clean: String = inner_str.chars().filter(|c| !c.is_whitespace()).collect();
    let plain = B64
        .decode(inner_clean.as_bytes())
        .map_err(|e| format!("内层 Base64 解码失败：{e}"))?;
    String::from_utf8(plain).map_err(|e| format!("最终明文不是有效 UTF-8：{e}"))
}

fn derive_aes_key_iv() -> Result<([u8; 16], [u8; 16]), String> {
    let key_str = get_decrypt_string(S1_KEY_BLOB, ACCESS_KEY_SECRET)?;
    let iv_str = get_decrypt_string(S2_IV_BLOB, IV_DERIVE_SECRET)?;
    let kb = key_str.as_bytes();
    let ib = iv_str.as_bytes();
    if kb.len() != 16 || ib.len() != 16 {
        return Err(format!(
            "派生的 AES key/iv 长度不是 16 字节（{} / {}）",
            kb.len(),
            ib.len()
        ));
    }
    let mut key = [0u8; 16];
    let mut iv = [0u8; 16];
    key.copy_from_slice(kb);
    iv.copy_from_slice(ib);
    Ok((key, iv))
}

fn pkcs7_unpad(data: &[u8]) -> Result<&[u8], String> {
    let pad = *data
        .last()
        .ok_or_else(|| "解密结果为空，无法校验 PKCS7".to_string())? as usize;
    if pad == 0 || pad > 16 || pad > data.len() {
        return Err(format!("PKCS7 padding 长度非法（pad={pad}）"));
    }
    if !data[data.len() - pad..].iter().all(|b| *b as usize == pad) {
        return Err("PKCS7 padding 字节校验失败".to_string());
    }
    Ok(&data[..data.len() - pad])
}

type Block16 = GenericArray<u8, aes::cipher::consts::U16>;

fn aes128_cbc_decrypt(key: &[u8], iv: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    if key.len() != 16 || iv.len() != 16 {
        return Err("AES-128 要求 16 字节 key 与 16 字节 iv".to_string());
    }
    if ciphertext.is_empty() || ciphertext.len() % 16 != 0 {
        return Err(format!(
            "AES-CBC 密文长度必须是非零 16 的倍数（当前 {}）",
            ciphertext.len()
        ));
    }
    let cipher = aes::Aes128::new_from_slice(key).map_err(|e| format!("AES 初始化失败：{e}"))?;
    let mut prev = Block16::clone_from_slice(iv);
    let mut out = Vec::with_capacity(ciphertext.len());
    for chunk in ciphertext.chunks_exact(16) {
        let mut block = Block16::clone_from_slice(chunk);
        cipher.decrypt_block(&mut block);
        for i in 0..16 {
            block[i] ^= prev[i];
        }
        prev.copy_from_slice(chunk);
        out.extend_from_slice(&block);
    }
    let unpadded = pkcs7_unpad(&out)?;
    Ok(unpadded.to_vec())
}

/// 解密 startup 返回的 `backup_domains_data`（Base64 密文）为 JSON。
pub fn decrypt_backup_domains(b64: &str) -> Result<Value, String> {
    let clean: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
    let ct = B64
        .decode(clean.as_bytes())
        .map_err(|e| format!("密文 Base64 解码失败：{e}"))?;
    let (key, iv) = derive_aes_key_iv()?;
    let plain = aes128_cbc_decrypt(&key, &iv, &ct)?;
    let text = String::from_utf8(plain).map_err(|e| format!("解密明文非 UTF-8：{e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("解密 JSON 解析失败：{e}"))
}

// ---------------------------------------------------------------------------
// 解密 JSON -> DomainConfig 字段映射（兼容大小写/下划线差异）
// ---------------------------------------------------------------------------

fn canonical_key(k: &str) -> String {
    k.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn find_key<'a>(map: &'a serde_json::Map<String, Value>, name: &str) -> Option<&'a Value> {
    if let Some(v) = map.get(name) {
        return Some(v);
    }
    let target = canonical_key(name);
    map.iter()
        .find(|(k, _)| canonical_key(k) == target)
        .map(|(_, v)| v)
}

fn obj_field<'a>(root: &'a Value, name: &str) -> Option<&'a Value> {
    root.as_object().and_then(|m| find_key(m, name))
}

fn str_field(root: &Value, name: &str) -> String {
    obj_field(root, name)
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

fn str_list_field(root: &Value, name: &str) -> Vec<String> {
    obj_field(root, name)
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn apply_decrypted_domains(cfg: &mut DomainConfig, decrypted: &Value) -> Result<(), String> {
    if !decrypted.is_object() {
        return Err("解密的 backup_domains_data 不是 JSON 对象".to_string());
    }
    let raw_apis = str_list_field(decrypted, "apiDomains");
    let mut apis = Vec::new();
    for u in &raw_apis {
        if let Some(n) = normalize_base_url(u) {
            if !apis.iter().any(|x: &String| x.eq_ignore_ascii_case(&n)) {
                apis.push(n);
            }
        }
    }
    if apis.is_empty() {
        return Err("解密的 apiDomains 为空或无合法 https/http 地址，保持原线路配置".to_string());
    }
    // 服务端下发的列表优先，原有地址与默认兜底保留在后（去重）。
    for old in cfg.api_domains.clone() {
        if let Some(n) = normalize_base_url(&old) {
            if !apis.iter().any(|x| x.eq_ignore_ascii_case(&n)) {
                apis.push(n);
            }
        }
    }
    for fb in [DEFAULT_API_DOMAIN, FALLBACK_WEB_DOMAIN] {
        push_unique(&mut apis, Some(fb.to_string()));
    }

    if !cfg.active_domain.is_empty() && is_failed(cfg, &cfg.active_domain) {
        cfg.active_domain = apis
            .first()
            .cloned()
            .unwrap_or_else(|| DEFAULT_API_DOMAIN.to_string());
    } else if cfg.active_domain.trim().is_empty()
        || normalize_base_url(&cfg.active_domain).is_none()
    {
        cfg.active_domain = apis
            .first()
            .cloned()
            .unwrap_or_else(|| DEFAULT_API_DOMAIN.to_string());
    }

    cfg.api_domains = apis;

    let backups = str_list_field(decrypted, "backupUrls");
    if !backups.is_empty() {
        cfg.backup_urls = backups;
    }

    macro_rules! apply_str {
        ($field:ident, $json_key:expr) => {{
            let s = str_field(decrypted, $json_key);
            if !s.is_empty() {
                cfg.$field = s;
            }
        }};
    }
    apply_str!(unblock_app_domain, "unblockAppDomain");
    apply_str!(permanent_app_domain, "permanentAppDomain");
    apply_str!(unblocked_web_domain, "unblockedWebDomain");
    let img = str_field(decrypted, "imageEndpoint");
    if !img.is_empty() {
        if let Some(norm) = normalize_image_endpoint(&img) {
            cfg.image_endpoint = norm;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 服务器时间提取（clock_offset 校时）
// ---------------------------------------------------------------------------

fn json_ts_value(v: &Value, key: &str) -> Option<i64> {
    let val = find_key(v.as_object()?, key)?;
    let n = val
        .as_i64()
        .or_else(|| val.as_str().and_then(|s| s.trim().parse::<i64>().ok()))?;
    // 兼容毫秒时间戳（数量级 > 1e11）
    if n.unsigned_abs() > 100_000_000_000 {
        Some(n / 1000)
    } else {
        Some(n)
    }
}

fn server_ts_from_json(v: &Value) -> Option<i64> {
    for key in ["server_time", "serverTime", "server_ts", "timestamp"] {
        if let Some(ts) = json_ts_value(v, key) {
            if ts > 1_000_000_000 {
                return Some(ts);
            }
        }
    }
    if let Some(data) = obj_field(v, "data") {
        for key in ["server_time", "serverTime", "server_ts"] {
            if let Some(ts) = json_ts_value(data, key) {
                if ts > 1_000_000_000 {
                    return Some(ts);
                }
            }
        }
    }
    None
}

fn compute_clock_offset(server_ts: i64, local_ts: i64) -> Option<i64> {
    let diff = server_ts.checked_sub(local_ts)?;
    if (-MAX_CLOCK_OFFSET_SECS..=MAX_CLOCK_OFFSET_SECS).contains(&diff) {
        Some(diff)
    } else {
        None
    }
}

fn month_num(s: &str) -> Option<u32> {
    match s.get(..3).unwrap_or("").to_ascii_lowercase().as_str() {
        "jan" => Some(1),
        "feb" => Some(2),
        "mar" => Some(3),
        "apr" => Some(4),
        "may" => Some(5),
        "jun" => Some(6),
        "jul" => Some(7),
        "aug" => Some(8),
        "sep" => Some(9),
        "oct" => Some(10),
        "nov" => Some(11),
        "dec" => Some(12),
        _ => None,
    }
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// 解析 HTTP `Date` 头（RFC 7231 IMF-fixdate，兼容 RFC850 与 asctime）为 Unix 秒。
pub fn parse_http_date_seconds(raw: &str) -> Option<i64> {
    let s = raw.trim();
    // IMF-fixdate: "Sat, 26 Dec 2026 07:16:43 GMT"
    if let Some((_, rest)) = s.split_once(',') {
        let rest = rest.trim();
        // RFC850: "Saturday, 26-Dec-26 07:16:43 GMT"
        let tokens: Vec<&str> = rest.split_whitespace().collect();
        if tokens.len() >= 2 && tokens[0].contains('-') {
            let parts: Vec<&str> = tokens[0].split('-').collect();
            if parts.len() == 3 {
                let day: u32 = parts[0].parse().ok()?;
                let mon = month_num(parts[1])?;
                let yr: i64 = parts[2].parse().ok()?;
                let year = if yr < 100 {
                    if yr >= 70 {
                        1900 + yr
                    } else {
                        2000 + yr
                    }
                } else {
                    yr
                };
                return hms_to_ts(year, mon, day, tokens[1]);
            }
        }
        let parts: Vec<&str> = rest.split_whitespace().collect();
        if parts.len() >= 4 {
            let day: u32 = parts[0].parse().ok()?;
            let mon = month_num(parts[1])?;
            let year: i64 = parts[2].parse().ok()?;
            return hms_to_ts(year, mon, day, parts[3]);
        }
    }
    // asctime: "Sat Dec 26 07:16:43 2026"
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.len() == 5 {
        let mon = month_num(parts[1])?;
        let day: u32 = parts[2].parse().ok()?;
        let year: i64 = parts[4].parse().ok()?;
        return hms_to_ts(year, mon, day, parts[3]);
    }
    None
}

fn hms_to_ts(year: i64, mon: u32, day: u32, hms: &str) -> Option<i64> {
    let t: Vec<&str> = hms.split(':').collect();
    if t.len() != 3
        || !(1..=12).contains(&mon)
        || day == 0
        || day > 31
        || !(1970..=9999).contains(&year)
    {
        return None;
    }
    let hh: i64 = t[0].parse().ok()?;
    let mm: i64 = t[1].parse().ok()?;
    let ss: i64 = t[2].parse().ok()?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let last_day = match mon {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if day > last_day || !(0..24).contains(&hh) || !(0..60).contains(&mm) || !(0..=60).contains(&ss)
    {
        return None;
    }
    Some(days_from_civil(year, mon, day) * 86400 + hh * 3600 + mm * 60 + ss)
}

fn apply_clock_from_sources(v: Option<&Value>, date_header: Option<&str>, current: i64) -> i64 {
    let local = local_unix();
    let server_ts = v
        .and_then(server_ts_from_json)
        .or_else(|| date_header.and_then(parse_http_date_seconds));
    match server_ts.and_then(|st| compute_clock_offset(st, local)) {
        Some(off) => off,
        None => current,
    }
}

// ---------------------------------------------------------------------------
// 启动引导网络请求
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct StartupCreds {
    device_id: String,
    device_secret: String,
    device_uuid: String,
}

fn ephemeral_creds_slot() -> &'static Mutex<Option<StartupCreds>> {
    static S: OnceLock<Mutex<Option<StartupCreds>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(None))
}

fn get_ephemeral_creds() -> Option<StartupCreds> {
    ephemeral_creds_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

fn clear_ephemeral_creds() {
    *ephemeral_creds_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = None;
}

fn nonce_hex32() -> String {
    crate::device_store::random_uuid_v4().replace('-', "")
}

fn public_startup_qs(device_uuid: &str) -> String {
    let uuid = if device_uuid.trim().is_empty() {
        "00000000-0000-4000-8000-000000000000".to_string()
    } else {
        device_uuid.trim().to_string()
    };
    let pairs = [
        ("last_ad_id", ""),
        ("platform", "android"),
        ("app_channel", "official"),
        ("app_version", "official"),
        ("app_version_number", "1.9.46"),
        ("system_version", "17"),
        ("device_model", "Pixel 6"),
        ("device_name", "Pixel"),
    ];
    let mut ser = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in pairs {
        ser.append_pair(k, v);
    }
    ser.append_pair("device_uuid", &uuid);
    ser.finish()
}

fn build_http_client(proxy: &str, timeout_secs: u64) -> Result<reqwest::blocking::Client, String> {
    crate::client::pooled_client(
        proxy,
        timeout_secs.clamp(1, 120),
        "Dart/3.4 (dart:io)",
        true,
    )
}

fn register_ephemeral_device(
    client: &reqwest::blocking::Client,
    hosts: &[String],
) -> Result<StartupCreds, String> {
    let path = "/api/v2/devices";
    let mut last_err = String::new();
    for host in hosts.iter().take(3) {
        let ts = now_ts();
        let nonce = nonce_hex32();
        let sign = crate::device_store::jd2_sign(
            crate::device_store::APP_KEY_ID,
            crate::device_store::APP_KEY,
            "POST",
            path,
            "",
            b"",
            ts,
            &nonce,
        );
        let url = format!("{host}{path}");
        crate::net_guard::before_request(&url)?;
        let resp = client
            .post(&url)
            .header("x-jd-key", crate::device_store::APP_KEY_ID)
            .header("x-jd-ts", ts.to_string())
            .header("x-jd-nonce", &nonce)
            .header("x-jd-sign", sign)
            .header("Accept", "application/json")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(Vec::new())
            .send();
        match resp {
            Ok(r) => {
                let retry = r
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok());
                if crate::net_guard::after_response(&url, r.status().as_u16(), retry) {
                    return Err("HTTP 429：已暂停设备登记".into());
                }
                if r.status().as_u16() != 200 {
                    last_err = format!("{host} 注册返回 HTTP {}", r.status().as_u16());
                    continue;
                }
                let text = match crate::http_safety::response_text(r, crate::http_safety::MAX_JSON)
                {
                    Ok(t) => t,
                    Err(e) => {
                        last_err = format!("{host} 读取注册响应失败：{e}");
                        continue;
                    }
                };
                let v: Value = match serde_json::from_str(&text) {
                    Ok(v) => v,
                    Err(e) => {
                        last_err = format!("{host} 注册响应非 JSON：{e}");
                        continue;
                    }
                };
                let data = v.get("data").cloned().unwrap_or(Value::Null);
                let dev_id = data
                    .get("device_id")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                let secret = data
                    .get("device_secret")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                if dev_id.is_empty() || secret.is_empty() {
                    last_err = format!(
                        "{host} 注册未返回 device_id/device_secret：{}",
                        v.get("message").and_then(|x| x.as_str()).unwrap_or("未知")
                    );
                    continue;
                }
                // 注册响应含 server_time，可顺便校时（限 ±24h）。
                if let Some(st) = data.get("server_time").and_then(|x| x.as_i64()) {
                    if let Some(off) = compute_clock_offset(st, local_unix()) {
                        CLOCK_OFFSET.store(off, Ordering::Relaxed);
                    }
                }
                let device_uuid = data
                    .get("device_uuid")
                    .and_then(|x| x.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
                    .unwrap_or_else(crate::device_store::random_uuid_v4);
                let creds = StartupCreds {
                    device_id: dev_id,
                    device_secret: secret,
                    device_uuid,
                };
                *ephemeral_creds_slot()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = Some(creds.clone());
                return Ok(creds);
            }
            Err(e) => {
                last_err = format!("{host} 注册请求失败：{e}");
            }
        }
    }
    Err(last_err)
}

fn extract_backup_b64(v: &Value) -> Option<String> {
    if let Some(obj) = v.as_object() {
        for (k, val) in obj {
            if canonical_key(k) == "backupdomainsdata" {
                if let Some(s) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    return Some(s.to_string());
                }
            }
        }
    }
    let data = v.get("data")?;
    match data {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Object(map) => {
            for (k, val) in map {
                if canonical_key(k) == "backupdomainsdata" {
                    if let Some(s) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        return Some(s.to_string());
                    }
                }
            }
            // 兼容 data.data 直接为字符串或嵌套对象
            if let Some(inner) = find_key(map, "data") {
                if let Some(s) = inner.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    return Some(s.to_string());
                }
                if inner.is_object() {
                    return extract_backup_b64(&serde_json::json!({ "data": inner }));
                }
            }
            None
        }
        _ => None,
    }
}

/// 请求候选 `/api/v1/startup`，解密 `backup_domains_data`、更新校时与图片端点并原子持久化。
/// 不带用户 JWT；若服务端要求 JD2 设备签名，会使用内存中临时注册的匿名设备（不落 APPDATA 盘）。
pub fn refresh_startup(proxy: &str, timeout_secs: u64) -> Result<DomainConfig, String> {
    let client = build_http_client(proxy, timeout_secs)?;
    let hosts: Vec<String> = candidate_api_hosts().into_iter().take(4).collect();
    if hosts.is_empty() {
        return Err("没有可用的候选 API 域名".to_string());
    }

    // 先尝试获取临时匿名设备凭据；若目标（如本地 mock）不支持注册，也继续尝试未签名请求。
    let mut creds = get_ephemeral_creds();
    if creds.is_none() {
        creds = register_ephemeral_device(&client, &hosts).ok();
    }

    let mut errors = Vec::new();
    for host in &hosts {
        let mut re_registered = false;
        let mut clock_retried = false;
        loop {
            let uuid = creds.as_ref().map(|c| c.device_uuid.as_str()).unwrap_or("");
            let qs = public_startup_qs(uuid);
            let url = format!("{host}/api/v1/startup?{qs}");
            crate::net_guard::before_request(&url)?;
            let mut req = client
                .get(&url)
                .header("Accept", "application/json")
                .header("accept-language", "zh-CN");
            if let Some(c) = creds.as_ref() {
                let ts = now_ts();
                let nonce = nonce_hex32();
                let sign = crate::device_store::jd2_sign(
                    &c.device_id,
                    &c.device_secret,
                    "GET",
                    "/api/v1/startup",
                    &qs,
                    b"",
                    ts,
                    &nonce,
                );
                req = req
                    .header("X-JD-Device", &c.device_id)
                    .header("X-JD-Ts", ts.to_string())
                    .header("X-JD-Nonce", &nonce)
                    .header("X-JD-Sign", sign);
            }

            let resp = match req.send() {
                Ok(r) => r,
                Err(e) => {
                    errors.push(format!("{host} 网络失败：{}", e.without_url()));
                    note_domain_failure(host);
                    break;
                }
            };
            let status = resp.status().as_u16();
            let date_hdr = resp
                .headers()
                .get(reqwest::header::DATE)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());
            let retry_after = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());
            if crate::net_guard::after_response(&url, status, retry_after.as_deref()) {
                return Err("HTTP 429：已暂停域名刷新".into());
            }
            let body = match crate::http_safety::response_text(resp, crate::http_safety::MAX_JSON) {
                Ok(t) => t,
                Err(e) => {
                    errors.push(format!("{host} 读取响应失败：{e}"));
                    break;
                }
            };
            if status != 200 {
                if status >= 500 {
                    note_domain_failure(host);
                }
                errors.push(format!("{host} 返回 HTTP {status}"));
                break;
            }
            let v: Value = match serde_json::from_str(&body) {
                Ok(v) => v,
                Err(e) => {
                    errors.push(format!("{host} 响应非 JSON：{e}"));
                    break;
                }
            };

            let action = v.get("action").and_then(|a| a.as_str()).unwrap_or("");
            let msg = v.get("message").and_then(|m| m.as_str()).unwrap_or("");
            if action.eq_ignore_ascii_case("ClockSkew") && !clock_retried {
                clock_retried = true;
                if let Some(st) = server_ts_from_json(&v) {
                    if let Some(off) = compute_clock_offset(st, local_unix()) {
                        CLOCK_OFFSET.store(off, Ordering::Relaxed);
                    }
                } else {
                    let off = apply_clock_from_sources(
                        Some(&v),
                        date_hdr.as_deref(),
                        active_clock_offset(),
                    );
                    CLOCK_OFFSET.store(off, Ordering::Relaxed);
                }
                continue;
            }
            if creds.is_some()
                && !re_registered
                && (action.eq_ignore_ascii_case("DeviceExpired")
                    || crate::device_store::is_device_invalid_error(action, msg))
            {
                re_registered = true;
                clear_ephemeral_creds();
                match register_ephemeral_device(&client, std::slice::from_ref(host)) {
                    Ok(nc) => {
                        creds = Some(nc);
                        continue;
                    }
                    Err(e) => {
                        errors.push(format!("{host} 设备过期重注册失败：{e}"));
                        break;
                    }
                }
            }

            let Some(b64) = extract_backup_b64(&v) else {
                errors.push(format!(
                    "{host} 响应缺少 backup_domains_data（action={action} message={msg}）"
                ));
                break;
            };
            let decrypted = match decrypt_backup_domains(&b64) {
                Ok(d) => d,
                Err(e) => {
                    errors.push(format!("{host} backup_domains_data 解密失败：{e}"));
                    break;
                }
            };

            let _guard = mutate_lock().lock().unwrap_or_else(|e| e.into_inner());
            let mut cfg = load();
            if let Err(e) = apply_decrypted_domains(&mut cfg, &decrypted) {
                errors.push(format!("{host} 的域名配置不可用：{e}"));
                break;
            }
            cfg.active_domain = host.clone();

            let new_offset =
                apply_clock_from_sources(Some(&v), date_hdr.as_deref(), cfg.clock_offset);
            cfg.clock_offset = new_offset;
            cfg.last_ok_domain = host.clone();
            cfg.failed_domains.retain(|f| !f.eq_ignore_ascii_case(host));
            cfg.updated_at = local_unix_u64();
            save(&cfg)?;
            return Ok(cfg);
        }
    }

    Err(format!(
        "startup 在 {} 个候选域名上均失败：{}",
        hosts.len(),
        errors.join("；")
    ))
}

// ---------------------------------------------------------------------------
// 离线确定性单元测试 + 显式启用的线上实拉测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use aes::cipher::BlockEncrypt;
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

    static TEST_SERIAL_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn malformed_clock_and_untrusted_hosts_are_handled_safely() {
        assert_eq!(
            server_ts_from_json(&serde_json::json!({"server_time": i64::MIN})),
            None
        );
        assert_eq!(compute_clock_offset(i64::MIN, 1), None);
        assert_eq!(normalize_base_url("https://user:pwd@site.invalid"), None);
        assert_eq!(
            normalize_image_endpoint("https://site.invalid/a?token=1"),
            None
        );
        with_temp_storage("offset_corrupt", |_| {
            std::fs::write(state_path(), r#"{"clock_offset":999999999}"#).unwrap();
            OFFSET_LOADED.store(false, Ordering::Release);
            assert_eq!(active_clock_offset(), MAX_CLOCK_OFFSET_SECS);
            assert_eq!(refresh_cache().clock_offset, MAX_CLOCK_OFFSET_SECS);
        });
    }

    fn unique_temp_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let n = SEQ.fetch_add(1, AtomicOrdering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "javdb_dm_test_{}_{}_{}_{}",
            tag,
            std::process::id(),
            n,
            local_unix_u64()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn with_temp_storage<T>(tag: &str, f: impl FnOnce(&PathBuf) -> T) -> T {
        let _serial = TEST_SERIAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = unique_temp_dir(tag);
        set_thread_storage_for_test(Some(dir.clone()));
        // 同时避免 save() 的全局 clock 污染其他测试对默认 clock 的读取
        let saved_offset = CLOCK_OFFSET.load(Ordering::Relaxed);
        let saved_loaded = OFFSET_LOADED.load(Ordering::Acquire);
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&dir)));
        set_thread_storage_for_test(None);
        CLOCK_OFFSET.store(saved_offset, Ordering::Relaxed);
        OFFSET_LOADED.store(saved_loaded, Ordering::Release);
        let _ = fs::remove_dir_all(&dir);
        match res {
            Ok(v) => v,
            Err(p) => std::panic::resume_unwind(p),
        }
    }

    fn encrypt_string_blob(plain: &str, key: &str) -> String {
        let inner_b64 = B64.encode(plain.as_bytes());
        let md5_hex = format!("{:x}", md5::compute(key.as_bytes()));
        let kb = md5_hex.as_bytes();
        let nums: Vec<u64> = inner_b64
            .as_bytes()
            .iter()
            .enumerate()
            .map(|(i, b)| *b as u64 + kb[i.min(31)] as u64)
            .collect();
        let json = serde_json::to_vec(&nums).unwrap();
        B64.encode(json)
    }

    fn aes_cbc_encrypt_for_test(key: &[u8], iv: &[u8], plain: &[u8]) -> Vec<u8> {
        let cipher = aes::Aes128::new_from_slice(key).unwrap();
        let mut padded = plain.to_vec();
        let pad = 16 - (padded.len() % 16);
        padded.extend(std::iter::repeat(pad as u8).take(pad));
        let mut prev = Block16::clone_from_slice(iv);
        let mut out = Vec::with_capacity(padded.len());
        for chunk in padded.chunks_exact(16) {
            let mut b = Block16::clone_from_slice(chunk);
            for i in 0..16 {
                b[i] ^= prev[i];
            }
            cipher.encrypt_block(&mut b);
            prev = b.clone();
            out.extend_from_slice(&b);
        }
        out
    }

    #[test]
    fn get_decrypt_string_derives_known_key_and_iv_and_long_input() {
        assert_eq!(
            get_decrypt_string(S1_KEY_BLOB, ACCESS_KEY_SECRET).unwrap(),
            "px0wbsdzxg7f6br9"
        );
        assert_eq!(
            get_decrypt_string(S2_IV_BLOB, IV_DERIVE_SECRET).unwrap(),
            "qqzy7jvk9jlaxhlc"
        );

        // 长度远超 32：验证索引是 min(i,31) 截断而非取模，且支持中文 UTF-8。
        let long_text =
            "https://example-backup-domain-0123456789abcdefghijklmnopqrstuvwxyz.test/路径?x=中文";
        let blob = encrypt_string_blob(long_text, "my-secret-key");
        assert_eq!(
            get_decrypt_string(&blob, "my-secret-key").unwrap(),
            long_text
        );

        assert!(get_decrypt_string("not valid base64!!!", "k").is_err());
        assert!(get_decrypt_string(&B64.encode(b"[1,-999]"), "k").is_err());
        let wrong_key_blob = encrypt_string_blob("hello", "keyA");
        assert!(get_decrypt_string(&wrong_key_blob, "keyB").is_err());
    }

    #[test]
    fn decrypt_reference_vector_and_case_insensitive_fields() {
        // 来自公开 backup-domains.md / decrypt_backup_domains.py 的固定密文向量。
        const SAMPLE_B64: &str = "JCxJQTR1DerICeuy4lmmWJuj2sRqgbDdvL2Nru5I6BmGb+GmAKKAUbjeLL1r+rFeOxq+Kb3g2MOSXYpvd9dA7Pds+G6brFTtRy7EQ0s4DkIaUfAzoKgMWldPRI/0IvUjOvVkn1t0/nUIEz2LTWmcKx5sj3BVtIV5XEiRtS8fUGvVSddw6Fy7g9nJ/iN5OxFCypbRPK0dd6+09Vx3ALU/9kI39VeBlNZE7/Vjnr2nc0MZg3PIZHCt9dlldO9uS7GMLU+LHXFq29VbyGGkXxlOuO+dE4ejYK1CJ9Qx14FuR1xWx3p8rOHo1INDE7LmqgZy/3vDlRY8hHbdDr81tKWBAS/PXcOakVZGNuEiOf6OKtQR9J3M44MUStw+k5AZ9jh0KhblvYeTdA79l1b+byubUqyDLP5XiEkyT2yQ8JTB/wHfH6Otg5/5NoI22nODaQjKUaFDDnzr0S2Vwbp0uu68GAov458mHuuIUleBSI4TGqA=";
        let v = decrypt_backup_domains(SAMPLE_B64).unwrap();
        assert_eq!(v["apiDomains"][0], "https://apidd.spthgb.com");
        assert_eq!(v["imageEndpoint"], "https://tp.spfcas.com");
        assert_eq!(v["unblockedWebDomain"], "https://javdb573.com");

        // 自造 JSON（混合大小写/下划线字段名）用同一 AES-CBC 规则加密回去再解。
        let custom = serde_json::json!({
            "APIDOMAINS": ["https://api1.example.test/", "https://api2.example.test"],
            "Backup_URLs": ["https://cos.example.test/cfg"],
            "unblockappdomain": "https://app1.example.test",
            "PERMANENTAPPDOMAIN": "https://app2.example.test",
            "UnblockedWebDomain": "https://web1.example.test",
            "IMAGEENDPOINT": "https://cdn.example.test/img-prefix/"
        });
        let ct = aes_cbc_encrypt_for_test(
            b"px0wbsdzxg7f6br9",
            b"qqzy7jvk9jlaxhlc",
            custom.to_string().as_bytes(),
        );
        let dec = decrypt_backup_domains(&B64.encode(ct)).unwrap();
        let mut cfg = DomainConfig::default();
        apply_decrypted_domains(&mut cfg, &dec).unwrap();
        assert_eq!(cfg.api_domains[0], "https://api1.example.test");
        assert_eq!(
            cfg.backup_urls,
            vec!["https://cos.example.test/cfg".to_string()]
        );
        assert_eq!(cfg.unblock_app_domain, "https://app1.example.test");
        assert_eq!(cfg.permanent_app_domain, "https://app2.example.test");
        assert_eq!(cfg.unblocked_web_domain, "https://web1.example.test");
        assert_eq!(cfg.image_endpoint, "https://cdn.example.test/img-prefix");
    }

    #[test]
    fn pkcs7_and_ciphertext_errors_are_reported() {
        assert!(pkcs7_unpad(&[]).is_err());
        assert!(pkcs7_unpad(&[1, 2, 3, 0]).is_err());
        assert!(pkcs7_unpad(&[1, 2, 3, 3]).is_err()); // 第三字节不是 3
        assert!(pkcs7_unpad(&[1, 2, 17, 17]).is_err());
        assert_eq!(pkcs7_unpad(&[1, 2, 2]).unwrap(), &[1]);

        // 密文长度非 16 倍数
        assert!(decrypt_backup_domains(&B64.encode([1u8; 17])).is_err());
        // 随机篡改最后一块导致 padding 校验失败
        let mut ct = aes_cbc_encrypt_for_test(
            b"px0wbsdzxg7f6br9",
            b"qqzy7jvk9jlaxhlc",
            br#"{"apiDomains":["https://a.test"]}"#,
        );
        let n = ct.len();
        ct[n - 1] ^= 0xff;
        assert!(aes128_cbc_decrypt(b"px0wbsdzxg7f6br9", b"qqzy7jvk9jlaxhlc", &ct).is_err());
    }

    #[test]
    fn persistence_storage_override_and_default() {
        with_temp_storage("persist", |dir| {
            assert_eq!(state_path(), dir.join("domain_state.json"));
            let mut cfg = DomainConfig::default();
            assert!(cfg
                .api_domains
                .contains(&"https://jdforrepam.com".to_string()));
            cfg.api_domains = vec!["https://saved.example.test".into()];
            cfg.active_domain = "https://saved.example.test".into();
            cfg.image_endpoint = "https://cdn.example.test/prefix".into();
            cfg.clock_offset = 7;
            cfg.updated_at = 12345;
            save(&cfg).unwrap();
            assert!(dir.join("domain_state.json").exists());
            // 确保测试结束后不落任何文件到真实 APPDATA（只检查临时目录内有文件）
            let loaded = load();
            assert_eq!(loaded.active_domain, "https://saved.example.test");
            assert_eq!(loaded.image_endpoint, "https://cdn.example.test/prefix");
            assert!(image_endpoint().starts_with("https://cdn.example.test/prefix"));
            let summary = domain_status_summary();
            assert!(summary.contains("https://saved.example.test"), "{summary}");
            assert!(summary.contains("clock_offset"), "{summary}");

            // 空 image_endpoint 回退默认
            cfg.image_endpoint = "   ".into();
            save(&cfg).unwrap();
            assert_eq!(image_endpoint(), DEFAULT_IMAGE_ENDPOINT);

            // 损坏 JSON 时回退默认
            fs::write(dir.join("domain_state.json"), "{broken").unwrap();
            assert_eq!(load(), DomainConfig::default());
        });
        assert!(!state_path().starts_with(std::env::temp_dir().join("javdb_dm_test_nonexistent")));
    }

    #[test]
    fn candidate_ranking_failure_success_and_608_logic() {
        with_temp_storage("rank", |dir| {
            let mut cfg = DomainConfig::default();
            cfg.api_domains = vec![
                "apidd.spthgb.com".into(),
                "https://apidd.czssdgz.com/".into(),
                "http://bad-scheme.example.test".into(),
                "https://apidd.spthgb.com".into(),
            ];
            cfg.active_domain = "https://apidd.czssdgz.com".into();
            cfg.last_ok_domain = "https://jdforrepam.com".into();
            save(&cfg).unwrap();

            let ranked = candidate_api_hosts();
            assert_eq!(ranked[0], "https://apidd.czssdgz.com");
            assert_eq!(ranked[1], "https://jdforrepam.com");
            assert_eq!(
                ranked
                    .iter()
                    .filter(|u| *u == "https://apidd.spthgb.com")
                    .count(),
                1
            );
            assert!(ranked.contains(&"https://javdb.com".to_string()));

            // 608 纯函数判定
            assert!(should_rotate_domain(608));
            assert!(should_rotate_domain(0));
            assert!(!should_rotate_domain(200));
            assert!(!should_rotate_domain(404));
            assert!(is_domain_blocked_response(608, ""));
            assert!(is_domain_blocked_response(200, r#"{"code":608}"#));
            assert!(!is_domain_blocked_response(200, r#"{"success":1}"#));

            // 模拟 608 -> note_domain_failure 切到下一候选
            note_domain_failure("https://apidd.czssdgz.com");
            let after_fail = load();
            assert!(after_fail
                .failed_domains
                .iter()
                .any(|f| f.eq_ignore_ascii_case("https://apidd.czssdgz.com")));
            assert_ne!(after_fail.active_domain, "https://apidd.czssdgz.com");
            let r2 = candidate_api_hosts();
            assert_ne!(r2[0], "https://apidd.czssdgz.com");
            assert_eq!(
                r2.last().unwrap(),
                "https://apidd.czssdgz.com",
                "failed_domains 应排最后: {r2:?}"
            );

            // 再次失败同一域名：防抖不改状态，也不新增重复记录
            let before = fs::read_to_string(dir.join("domain_state.json")).unwrap();
            note_domain_failure("https://apidd.czssdgz.com");
            let after = fs::read_to_string(dir.join("domain_state.json")).unwrap();
            assert_eq!(before, after);

            // 成功恢复
            note_domain_success("apidd.czssdgz.com");
            let ok = load();
            assert_eq!(ok.active_domain, "https://apidd.czssdgz.com");
            assert_eq!(ok.last_ok_domain, "https://apidd.czssdgz.com");
            assert!(ok.failed_domains.is_empty());

            // 兜底始终包含两个官方域名（即便全失败也出现在列表中）
            for u in ["https://jdforrepam.com", "https://javdb.com"] {
                note_domain_failure(u);
            }
            let hosts = candidate_api_hosts();
            assert!(hosts.iter().any(|h| h == "https://jdforrepam.com"));
            assert!(hosts.iter().any(|h| h == "https://javdb.com"));

            // 自定义非默认 base 优先
            let custom_ranked = rank_candidates(&ok, Some("https://custom.example.test/"));
            assert_eq!(custom_ranked[0], "https://custom.example.test");
        });
    }

    #[test]
    fn clock_offset_http_date_clamp_and_now_ts() {
        // 2026-12-26 07:16:43 GMT -> epoch 1798269403
        assert_eq!(
            parse_http_date_seconds("Sat, 26 Dec 2026 07:16:43 GMT"),
            Some(1_798_269_403)
        );
        assert_eq!(
            parse_http_date_seconds("Saturday, 26-Dec-26 07:16:43 GMT"),
            Some(1_798_269_403)
        );
        assert_eq!(
            parse_http_date_seconds("Sat Dec 26 07:16:43 2026"),
            Some(1_798_269_403)
        );
        assert_eq!(parse_http_date_seconds("not a date"), None);
        assert_eq!(
            parse_http_date_seconds("Sat, 31 Feb 2026 07:16:43 GMT"),
            None
        );
        assert_eq!(
            parse_http_date_seconds("Sat, 26 Dec 2026 -1:16:43 GMT"),
            None
        );

        assert_eq!(compute_clock_offset(1_000_100, 1_000_000), Some(100));
        assert_eq!(compute_clock_offset(1_000_000 - 100_000, 1_000_000), None); // 超 ±24h 忽略
        assert_eq!(
            compute_clock_offset(1_000_000 + 10_000_000, 1_000_000),
            None
        );

        // 优先 JSON server_time，缺失时用 Date 头，都没有保持原 offset。
        let v = serde_json::json!({"data": {"server_time": local_unix() + 5}});
        let off = apply_clock_from_sources(Some(&v), None, 0);
        assert!((3..=7).contains(&off), "off={off}");
        let old = local_unix() - 30;
        let date_str = format_http_date_for_test(old);
        let off2 = apply_clock_from_sources(None, Some(&date_str), 0);
        assert!((-32..=-28).contains(&off2), "off2={off2}");
        assert_eq!(apply_clock_from_sources(None, None, 42), 42);

        with_temp_storage("clock", |_| {
            let mut cfg = DomainConfig::default();
            cfg.clock_offset = 30;
            save(&cfg).unwrap();
            assert_eq!(active_clock_offset(), 30);
            let n = now_ts();
            let l = local_unix() as u64;
            assert!(n >= l + 28 && n <= l + 32, "now_ts={n} local={l}");

            cfg.clock_offset = -local_unix() - 10; // 使 local + offset 为负数
            CLOCK_OFFSET.store(cfg.clock_offset, Ordering::Relaxed);
            assert_eq!(now_ts(), 0);
        });
    }

    fn format_http_date_for_test(ts: i64) -> String {
        let days = ts.div_euclid(86400);
        let secs = ts.rem_euclid(86400);
        let z = days + 719468;
        let era = if z >= 0 { z } else { z - 146096 } / 146097;
        let doe = z - era * 146097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = if m <= 2 { y + 1 } else { y };
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        format!(
            "Sat, {:02} {} {} {:02}:{:02}:{:02} GMT",
            d,
            MONTHS[(m - 1) as usize],
            year,
            secs / 3600,
            (secs % 3600) / 60,
            secs % 60
        )
    }

    #[test]
    fn global_test_storage_setter_roundtrip() {
        let _serial = TEST_SERIAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = unique_temp_dir("global_setter");
        // 线程级重定向为空时，全局 setter 生效；测试后清理。
        set_thread_storage_for_test(None);
        set_storage_dir_for_test(Some(dir.clone()));
        let mut cfg = DomainConfig::default();
        cfg.last_ok_domain = "https://global.example.test".into();
        save(&cfg).unwrap();
        assert!(dir.join("domain_state.json").exists());
        assert_eq!(load().last_ok_domain, "https://global.example.test");
        set_storage_dir_for_test(None);
        let _ = fs::remove_dir_all(&dir);
    }

    /// 线上实拉测试（默认忽略，运行：`cargo test --lib domain_manager -- --ignored --nocapture`）。
    /// 使用独立临时存储目录与内存临时设备凭据，绝不写真实 %APPDATA%。
    #[test]
    #[ignore]
    fn live_startup_decrypt_and_persist() {
        with_temp_storage("live", |dir| {
            clear_ephemeral_creds();
            CLOCK_OFFSET.store(0, Ordering::Relaxed);
            let cfg = refresh_startup("", 25).expect("线上 startup 拉取与解密应成功");
            eprintln!("LIVE image_endpoint = {}", cfg.image_endpoint);
            eprintln!("LIVE api_domains = {:?}", cfg.api_domains);
            eprintln!("LIVE backup_urls = {:?}", cfg.backup_urls);
            eprintln!("LIVE unblock_app_domain = {}", cfg.unblock_app_domain);
            eprintln!("LIVE permanent_app_domain = {}", cfg.permanent_app_domain);
            eprintln!("LIVE unblocked_web_domain = {}", cfg.unblocked_web_domain);
            eprintln!("LIVE clock_offset = {}", cfg.clock_offset);
            eprintln!("LIVE active_clock_offset = {}", active_clock_offset());
            assert!(!cfg.api_domains.is_empty());
            assert!(!cfg.image_endpoint.is_empty());
            assert!(cfg.updated_at > 0);
            assert!(cfg.clock_offset.abs() <= MAX_CLOCK_OFFSET_SECS);
            assert!(dir.join("domain_state.json").exists());
            // 二次调用从持久化恢复一致
            let loaded = load();
            assert_eq!(loaded.image_endpoint, cfg.image_endpoint);
            clear_ephemeral_creds();
        });
    }
}
