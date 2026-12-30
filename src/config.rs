use crate::crypto_win::{dpapi_protect, dpapi_unprotect};
use crate::tunnel::TunnelConfig;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

pub const GITHUB_UPDATE_MANIFEST: &str =
    "https://github.com/calmaria-cloud/javdb-desktop/releases/latest/download/manifest.json";
pub const LEGACY_UPDATE_MANIFEST: &str = "https://192.227.215.168:8447/manifest.json";

fn default_update_manifest() -> &'static str {
    option_env!("JAVDB_DEFAULT_UPDATE_URL").unwrap_or(GITHUB_UPDATE_MANIFEST)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub base_url: String,
    pub proxy: String,
    pub timeout_secs: u64,
    pub cookie_enc: String,
    pub image_dir: String,
    pub columns: usize,
    pub auto_open_magnet: bool,
    pub tunnel: TunnelConfig,
    pub download: DownloadConfig,
    pub subs: SubConfig,
    pub auto_download: AutoDownloadConfig,
    pub app_auth: AppAuthConfig,
    pub appearance: AppearanceConfig,
    pub clipboard: ClipboardConfig,
    pub update: UpdateConfig,
    pub media_library: MediaLibraryConfig,
    pub player_ext: PlayerExtConfig,
    pub update_default_manifest: String,
    #[serde(default)]
    pub onboarding_done: bool,
    #[serde(default = "default_true")]
    pub auto_check_update: bool,
    /// 自建备份服务器 SSH 目标（如 user@your-vps.com 或本机 ~/.ssh/config 中的别名），留空则禁用远程备份
    #[serde(default)]
    pub backup_ssh_target: String,
    /// 自建备份服务器远端目录（相对路径默认落在 SSH 用户家目录，避免写 /var/backups 需要 root 权限）
    #[serde(default = "default_ssh_remote_dir")]
    pub backup_ssh_remote_dir: String,
    /// 优先从移动端 CDN 拉取并解密无水印原图（失败自动回退网页 CDN）
    #[serde(default = "default_true")]
    pub watermark_free_images: bool,
    /// 启用官方 startup 动态备用域名自愈与服务器时间校准
    #[serde(default = "default_true")]
    pub prefer_dynamic_domains: bool,
    #[serde(default)]
    pub webdav: WebDavSettings,
}

pub fn default_true() -> bool {
    true
}
pub fn default_ssh_remote_dir() -> String {
    "javdb-backups".to_string()
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            base_url: "https://javdb.com".to_string(),
            proxy: String::new(),
            timeout_secs: 25,
            cookie_enc: String::new(),
            image_dir: String::new(),
            columns: 5,
            auto_open_magnet: false,
            tunnel: TunnelConfig::default(),
            download: DownloadConfig::default(),
            subs: SubConfig::default(),
            auto_download: AutoDownloadConfig::default(),
            app_auth: AppAuthConfig::default(),
            appearance: AppearanceConfig::default(),
            clipboard: ClipboardConfig::default(),
            update: UpdateConfig::default(),
            media_library: MediaLibraryConfig::default(),
            player_ext: PlayerExtConfig::default(),
            update_default_manifest: default_update_manifest().to_owned(),
            onboarding_done: false,
            auto_check_update: true,
            backup_ssh_target: String::new(),
            backup_ssh_remote_dir: default_ssh_remote_dir(),
            watermark_free_images: true,
            prefer_dynamic_domains: true,
            webdav: WebDavSettings::default(),
        }
    }
}

/// WebDAV 云备份与多端同步配置。密码优先存 Windows 凭据管理器，DPAPI 密文仅作不支持平台/写入失败兜底。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct WebDavSettings {
    pub enabled: bool,
    pub base_url: String,
    pub username: String,
    pub remote_dir: String,
    pub password_enc: String,
    pub auto_sync_minutes: u32,
    pub keep_snapshots: usize,
    pub accept_invalid_certs: bool,
}

impl Default for WebDavSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: String::new(),
            username: String::new(),
            remote_dir: "JavDBDesktop".to_string(),
            password_enc: String::new(),
            auto_sync_minutes: 0,
            keep_snapshots: 10,
            accept_invalid_certs: false,
        }
    }
}

impl WebDavSettings {
    pub fn password(&self) -> String {
        read_secret("webdav_password", &self.password_enc).unwrap_or_default()
    }

    pub fn set_password(&mut self, plain: &str) -> Result<(), String> {
        store_secret("webdav_password", plain, &mut self.password_enc)
    }
}

/// 本地媒体库刮削与命名模板配置。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaLibraryConfig {
    pub root_dir: String,
    pub template: String,
    pub group_by_actor: bool,
    pub group_by_maker: bool,
    pub write_actor_info: bool,
}

impl Default for MediaLibraryConfig {
    fn default() -> Self {
        Self {
            root_dir: String::new(),
            template: "{code} - {title} ({year})".to_string(),
            group_by_actor: false,
            group_by_maker: false,
            write_actor_info: true,
        }
    }
}

/// 外部播放器配置（mpv / PotPlayer 等）。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayerExtConfig {
    pub path: String,
    pub extra_args: String,
}

impl Default for PlayerExtConfig {
    fn default() -> Self {
        Self {
            path: String::new(),
            extra_args: "--referrer={referer}".to_string(),
        }
    }
}

/// 订阅自动下载全局配置。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoDownloadConfig {
    pub enabled: bool,
    pub daily_limit: u32,
    pub quiet_enabled: bool,
    pub quiet_start: String,
    pub quiet_end: String,
    /// 跳过本地「已下载过」的番号
    pub skip_downloaded: bool,
    /// 磁链尚未放出时的最大重试次数（0=不重试，仅按新片提醒一次）
    pub max_retries: u32,
    /// 重试基础间隔（分钟，指数退避：interval * 2^(attempt-1)）
    pub retry_base_minutes: u32,
    /// 排除 LTX / AI 破解 / 去水印等破解磁链（默认开启，避免下错版本）
    pub exclude_ltx: bool,
    /// 黑名单关键字（逗号分隔，磁力名称命中即排除）
    pub blacklist_keywords: String,
    /// 白名单关键字（逗号分隔；非空时只下载至少命中一个的磁力）
    pub whitelist_keywords: String,
    /// 下载完成后自动同步「看过」到云端并记录本地观看历史
    pub mark_watched_on_done: bool,
}

impl Default for AutoDownloadConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            daily_limit: 10,
            quiet_enabled: false,
            quiet_start: "23:00".to_string(),
            quiet_end: "07:00".to_string(),
            skip_downloaded: true,
            max_retries: 3,
            retry_base_minutes: 60,
            exclude_ltx: true,
            blacklist_keywords: "LTX,破解,无水印,无碼破解".to_string(),
            whitelist_keywords: String::new(),
            mark_watched_on_done: true,
        }
    }
}

/// App JWT 登录配置（token 用 DPAPI 加密保存）。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AppAuthConfig {
    pub username: String,
    pub password_enc: String,
    pub jwt_enc: String,
    pub jwt_exp: u64,
    pub jwt_user: String,
}

impl Default for AppAuthConfig {
    fn default() -> Self {
        Self {
            username: String::new(),
            password_enc: String::new(),
            jwt_enc: String::new(),
            jwt_exp: 0,
            jwt_user: String::new(),
        }
    }
}

impl AppAuthConfig {
    pub fn jwt(&self) -> String {
        read_secret("app_jwt", &self.jwt_enc).unwrap_or_default()
    }
    pub fn set_jwt(&mut self, token: &str, exp: u64, user: &str) -> Result<(), String> {
        store_secret("app_jwt", token, &mut self.jwt_enc)?;
        self.jwt_exp = exp;
        self.jwt_user = user.to_string();
        Ok(())
    }
    pub fn set_password(&mut self, pwd: &str) -> Result<(), String> {
        store_secret("app_password", pwd, &mut self.password_enc)
    }
    pub fn password(&self) -> String {
        read_secret("app_password", &self.password_enc).unwrap_or_default()
    }
    pub fn has_jwt(&self) -> bool {
        !self.jwt().is_empty()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AppearanceConfig {
    /// "dark" | "ocean" | "light" | "auto"
    pub theme: String,
    pub font_scale: f32,
    /// 紧凑卡片模式（更小的行距与信息密度）
    pub compact_grid: bool,
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            theme: "dark".to_string(),
            font_scale: 1.0,
            compact_grid: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipboardConfig {
    pub watch_clipboard: bool,
}

impl Default for ClipboardConfig {
    fn default() -> Self {
        Self {
            watch_clipboard: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateConfig {
    pub update_manifest_url: String,
    pub last_check_at: u64,
    pub legacy_source_migrated: bool,
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self {
            update_manifest_url: String::new(),
            last_check_at: 0,
            legacy_source_migrated: false,
        }
    }
}

/// 下载器集成配置（qBittorrent Web API / aria2 JSON-RPC）。
/// 密码与 token 同样用 Windows DPAPI 加密后保存。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadConfig {
    /// 空字符串 = 未启用；"qbittorrent" / "aria2"
    pub client: String,
    pub qb_url: String,
    pub qb_username: String,
    pub qb_password_enc: String,
    pub qb_category: String,
    pub qb_save_path: String,
    pub aria2_url: String,
    pub aria2_token_enc: String,
    pub aria2_dir: String,
    /// 下载完成后按 `[番号] 标题` 重命名
    pub auto_rename: bool,
    /// 下载完成后生成 Kodi 兼容 NFO 与海报
    pub write_nfo: bool,
}

impl Default for DownloadConfig {
    fn default() -> Self {
        Self {
            client: String::new(),
            qb_url: "http://127.0.0.1:8080".to_string(),
            qb_username: "admin".to_string(),
            qb_password_enc: String::new(),
            qb_category: "javdb".to_string(),
            qb_save_path: String::new(),
            aria2_url: "http://127.0.0.1:6800/jsonrpc".to_string(),
            aria2_token_enc: String::new(),
            aria2_dir: String::new(),
            auto_rename: true,
            write_nfo: true,
        }
    }
}

impl DownloadConfig {
    pub fn enabled(&self) -> bool {
        match self.client.as_str() {
            "qbittorrent" => !self.qb_url.trim().is_empty(),
            "aria2" => !self.aria2_url.trim().is_empty(),
            _ => false,
        }
    }

    pub fn client_label(&self) -> &'static str {
        match self.client.as_str() {
            "qbittorrent" => "qBittorrent",
            "aria2" => "aria2",
            _ => "未启用",
        }
    }

    pub fn qb_password(&self) -> String {
        dpapi_unprotect(&self.qb_password_enc).unwrap_or_default()
    }

    pub fn set_qb_password(&mut self, plain: &str) -> Result<(), String> {
        if plain.is_empty() {
            self.qb_password_enc.clear();
            return Ok(());
        }
        self.qb_password_enc = dpapi_protect(plain)?;
        Ok(())
    }

    pub fn aria2_token(&self) -> String {
        dpapi_unprotect(&self.aria2_token_enc).unwrap_or_default()
    }

    pub fn set_aria2_token(&mut self, plain: &str) -> Result<(), String> {
        if plain.is_empty() {
            self.aria2_token_enc.clear();
            return Ok(());
        }
        self.aria2_token_enc = dpapi_protect(plain)?;
        Ok(())
    }

    pub fn effective_qb_category(&self) -> String {
        let c = self.qb_category.trim();
        if c.is_empty() {
            "javdb".to_string()
        } else {
            c.to_string()
        }
    }
}

/// 订阅追更配置。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct SubConfig {
    pub auto_poll: bool,
    pub poll_minutes: u64,
    pub windows_toast: bool,
    pub start_minimized_on_boot: bool,
    pub offline_115_cookie_enc: String,
}

impl Default for SubConfig {
    fn default() -> Self {
        Self {
            auto_poll: true,
            poll_minutes: 30,
            windows_toast: true,
            start_minimized_on_boot: true,
            offline_115_cookie_enc: String::new(),
        }
    }
}

impl AppConfig {
    /// 首版将默认地址和实际地址都写进配置。只迁移一次，允许用户之后手动选回兼容地址。
    fn prepare_update_source(&mut self) {
        if !self.update.legacy_source_migrated {
            if self.update_default_manifest.trim() == LEGACY_UPDATE_MANIFEST {
                self.update_default_manifest = default_update_manifest().to_owned();
            }
            if self.update.update_manifest_url.trim() == LEGACY_UPDATE_MANIFEST {
                self.update.update_manifest_url = self.update_default_manifest.clone();
            }
            self.update.legacy_source_migrated = true;
        }
        if self.update.update_manifest_url.trim().is_empty() {
            self.update.update_manifest_url = self.update_default_manifest.clone();
        }
    }

    pub fn has_legacy_secrets(&self) -> bool {
        [
            &self.cookie_enc,
            &self.app_auth.jwt_enc,
            &self.app_auth.password_enc,
            &self.subs.offline_115_cookie_enc,
            &self.webdav.password_enc,
        ]
        .iter()
        .any(|s| !s.trim().is_empty())
    }

    pub fn cookie_plain(&self) -> String {
        read_secret("cookie", &self.cookie_enc).unwrap_or_default()
    }

    pub fn set_cookie_plain(&mut self, plain: &str) -> Result<(), String> {
        let cleaned = normalize_cookie_input(plain);
        store_secret("cookie", &cleaned, &mut self.cookie_enc)
    }

    /// 读取 115 离线 Cookie：优先 Windows 凭据管理器，回退旧 DPAPI 字段。
    pub fn offline_115_cookie(&self) -> String {
        read_secret("offline_115_cookie", &self.subs.offline_115_cookie_enc).unwrap_or_default()
    }

    /// 保存 115 离线 Cookie：优先写凭据管理器并清空文件密文字段；DPAPI 失败时返回 Err，绝不把明文写进配置。
    pub fn set_offline_115_cookie(&mut self, plain: &str) -> Result<(), String> {
        let cleaned = plain.trim();
        store_secret(
            "offline_115_cookie",
            cleaned,
            &mut self.subs.offline_115_cookie_enc,
        )
    }

    pub fn effective_image_dir(&self) -> PathBuf {
        if !self.image_dir.trim().is_empty() {
            PathBuf::from(self.image_dir.trim())
        } else {
            default_data_dir().join("images")
        }
    }

    pub fn effective_proxy(&self) -> String {
        if self.tunnel.enabled {
            self.tunnel.proxy_url()
        } else {
            normalize_proxy_scheme(&self.proxy)
        }
    }
}

/// 将 socks5:// 规范为 socks5h://，使 DNS 也在代理远端解析。
pub fn normalize_proxy_scheme(p: &str) -> String {
    let p = p.trim();
    if let Some(rest) = p.strip_prefix("socks5://") {
        format!("socks5h://{rest}")
    } else {
        p.to_string()
    }
}

pub fn normalize_cookie_input(input: &str) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with('[') {
        if let Ok(arr) = serde_json::from_str::<Vec<serde_json::Value>>(trimmed) {
            let parts: Vec<String> = arr
                .iter()
                .filter_map(|v| {
                    let name = v.get("name")?.as_str()?;
                    let val = v.get("value")?.as_str()?;
                    Some(format!("{name}={val}"))
                })
                .collect();
            if !parts.is_empty() {
                return parts.join("; ");
            }
        }
    }
    let without_prefix = trimmed
        .strip_prefix("Cookie:")
        .or_else(|| trimmed.strip_prefix("cookie:"))
        .unwrap_or(trimmed);
    without_prefix.trim().to_string()
}

/// 从 Cookie 导出 JSON 或文本文件导入 Cookie，剔除与出口 IP 绑定的 cf_clearance 以便在新出口重新获取。
pub fn import_cookie_file(path: &str) -> Result<String, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("读取 Cookie 文件失败：{e}"))?;
    let trimmed = raw.trim_start_matches('\u{feff}').trim();
    if trimmed.starts_with('[') {
        let arr = serde_json::from_str::<Vec<serde_json::Value>>(trimmed)
            .map_err(|_| "Cookie 文件不是有效的 JSON 数组")?;
        if arr.is_empty()
            || arr
                .iter()
                .any(|v| v["name"].as_str().is_none() || v["value"].as_str().is_none())
        {
            return Err("Cookie 文件缺少 name 或 value".into());
        }
    }
    let normalized = normalize_cookie_input(trimmed);
    let parts: Vec<_> = normalized
        .split(';')
        .map(str::trim)
        .filter(|part| {
            part.split_once('=').is_some_and(|(key, _)| {
                !key.trim().is_empty() && !key.trim().eq_ignore_ascii_case("cf_clearance")
            })
        })
        .collect();
    if parts.is_empty() || parts.iter().any(|part| part.contains(['\r', '\n', '\0'])) {
        return Err("文件中没有可导入的有效 Cookie".into());
    }
    Ok(parts.join("; "))
}

pub fn default_cookie_export_path() -> PathBuf {
    if let Some(up) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
        let dl = up.join("Downloads");
        // 优先找 cookies 导出扩展的标准文件名（任意日期），找不到再模糊匹配 javdb cookie json
        if let Ok(rd) = fs::read_dir(&dl) {
            let mut cands: Vec<PathBuf> = rd
                .filter_map(|e| e.ok().map(|x| x.path()))
                .filter(|p| {
                    let n = p
                        .file_name()
                        .map(|s| s.to_string_lossy().to_lowercase())
                        .unwrap_or_default();
                    n.starts_with("cookies") && n.contains("javdb") && n.ends_with(".json")
                })
                .collect();
            cands.sort_by_key(|p| {
                std::cmp::Reverse(fs::metadata(p).and_then(|m| m.modified()).ok())
            });
            if let Some(best) = cands.into_iter().next() {
                return best;
            }
        }
        // 兼容旧本机固定命名（若存在）
        let legacy = dl.join("cookies-javdb.com-2026-12-15.json");
        if legacy.exists() {
            return legacy;
        }
        return dl.join("cookies-javdb.json");
    }
    PathBuf::from("cookies-javdb.json")
}

/// 原子写入文本文件：先写同目录 .tmp 再 rename，避免断电/中途崩溃写坏配置或收藏库。
pub fn atomic_write_text(path: &std::path::Path, content: &str) -> Result<(), String> {
    atomic_write_bytes(path, content.as_bytes())
}

pub(crate) fn atomic_write_bytes(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    // 唯一临时文件后缀，避免并发写同一路径时多个线程互相覆盖同一个 .tmp
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let base_ext = path
        .extension()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "json".into());
    let tmp = path.with_extension(format!("{base_ext}.{}.{}.tmp", std::process::id(), seq));
    atomic_replace(path, &tmp, bytes)
}

fn atomic_replace(
    path: &std::path::Path,
    tmp: &std::path::Path,
    bytes: &[u8],
) -> Result<(), String> {
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(tmp)
        .map_err(|e| format!("创建临时文件失败：{e}"))?;
    let result = file.write_all(bytes).and_then(|_| file.sync_all());
    drop(file);
    // Windows 上短暂的共享冲突可能来自索引服务。禁止回退到原地 copy，以免截断旧文件。
    let stored = result.and_then(|_| {
        for _ in 0..3 {
            match fs::rename(tmp, path) {
                Err(e) if matches!(e.raw_os_error(), Some(32 | 33)) => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                other => return other,
            }
        }
        fs::rename(tmp, path)
    });
    if let Err(e) = stored {
        let _ = fs::remove_file(tmp);
        return Err(format!("写入 {} 失败：{e}", path.display()));
    }
    Ok(())
}

/// 候选 API / 站点主机列表（用户配置的 base_url 优先，附带官方常用镜像兜底）。
pub fn candidate_api_hosts() -> Vec<String> {
    let cfg = load_config();
    let mut out = Vec::new();
    let b = cfg.base_url.trim().trim_end_matches('/');
    if b.starts_with("http://") || b.starts_with("https://") {
        out.push(b.to_string());
    }
    let mut mirrors: Vec<String> = Vec::new();
    if cfg.prefer_dynamic_domains {
        let dc = crate::domain_manager::load();
        for s in [
            dc.unblocked_web_domain.clone(),
            dc.unblock_app_domain.clone(),
        ] {
            let t = s.trim().trim_end_matches('/');
            if !t.is_empty() {
                mirrors.push(t.to_string());
            }
        }
    }
    for s in [
        "https://javdb.com",
        "https://jdforrepam.com",
        "https://javdb586.com",
        "https://javdb581.com",
    ] {
        mirrors.push(s.to_string());
    }
    for u in mirrors {
        if !out.iter().any(|x| x.eq_ignore_ascii_case(&u)) {
            out.push(u);
        }
    }
    out
}

pub fn default_data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir());
    base.join("JavDBDesktop")
}

pub fn config_path() -> PathBuf {
    default_data_dir().join("config.json")
}

// ---------- Windows 凭据管理器集成（WCM 优先，DPAPI 密文兜底；测试可通过 JAVDB_CRED_NS 隔离命名空间） ----------

pub fn cred_store_supported() -> bool {
    crate::cred_store::is_supported()
}

pub fn cred_target(key: &str) -> String {
    let ns = std::env::var("JAVDB_CRED_NS")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "JavDBDesktop".to_string());
    format!("{ns}/{key}")
}

pub fn get_cred(key: &str) -> Option<String> {
    if !cred_store_supported() {
        return None;
    }
    crate::cred_store::get_secret(&cred_target(key))
        .ok()
        .flatten()
}

pub fn put_cred(key: &str, value: &str) -> Result<(), String> {
    crate::cred_store::set_secret(&cred_target(key), value)
}

/// 写入凭据库并立即读回校验完全一致（短延时重试一次以容忍 Vault 服务可见性延迟）。
/// 只有校验通过返回 true 时调用方才清空本地 DPAPI 兜底字段。
pub(crate) fn put_cred_verified(key: &str, value: &str) -> bool {
    if !cred_store_supported() {
        return false;
    }
    if put_cred(key, value).is_err() {
        return false;
    }
    for _ in 0..2 {
        let ok = match crate::cred_store::get_secret(&cred_target(key)) {
            Ok(Some(stored)) => stored == value,
            Ok(None) => value.is_empty(),
            Err(_) => false,
        };
        if ok {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
    false
}

pub fn delete_cred(key: &str) {
    if cred_store_supported() {
        let _ = crate::cred_store::delete_secret(&cred_target(key));
    }
}

/// 已有 DPAPI 字段时不得用别的账号的凭据替代读取错误。
pub(crate) fn read_secret(key: &str, field: &str) -> Result<String, String> {
    if !field.trim().is_empty() {
        return dpapi_unprotect(field).map_err(|_| "无法解密本机凭据，原密文已保留".to_string());
    }
    crate::cred_store::get_secret(&cred_target(key)).map(Option::unwrap_or_default)
}

pub(crate) fn store_secret(key: &str, value: &str, field: &mut String) -> Result<(), String> {
    if put_cred_verified(key, value) || (!cred_store_supported() && value.is_empty()) {
        field.clear();
    } else if value.is_empty() {
        return Err("未能确认系统凭据已清除，请重试".into());
    } else {
        *field = dpapi_protect(value)?;
    }
    Ok(())
}

/// WCM 中已有另一份值时不猜测哪份较新。只有确认值一致才清理旧密文。
pub(crate) fn migrate_secret(key: &str, field: &mut String) -> bool {
    if !cred_store_supported() || field.trim().is_empty() {
        return false;
    }
    let Ok(plain) = dpapi_unprotect(field) else {
        return false;
    };
    if plain.is_empty() {
        return false;
    }
    let verified = match crate::cred_store::get_secret(&cred_target(key)) {
        Ok(Some(current)) if !current.is_empty() => current == plain,
        Ok(_) => put_cred_verified(key, &plain),
        Err(_) => false,
    };
    if verified {
        field.clear();
    }
    verified
}

pub fn migrate_secrets_to_wcm(cfg: &mut AppConfig) -> bool {
    let mut changed = false;
    for (key, field) in [
        ("cookie", &mut cfg.cookie_enc),
        ("app_jwt", &mut cfg.app_auth.jwt_enc),
        ("app_password", &mut cfg.app_auth.password_enc),
        ("webdav_password", &mut cfg.webdav.password_enc),
        ("offline_115_cookie", &mut cfg.subs.offline_115_cookie_enc),
    ] {
        changed |= migrate_secret(key, field);
    }
    changed
}

pub(crate) fn with_credential_rollback<T>(
    keys: &[&str],
    update: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let mut previous = Vec::new();
    if cred_store_supported() {
        for key in keys {
            let target = cred_target(key);
            let old = crate::cred_store::get_secret(&target)?;
            previous.push((target, old));
        }
    }
    update().map_err(|e| {
        let mut failed = false;
        for (target, value) in previous {
            if crate::cred_store::get_secret(&target).ok().as_ref() != Some(&value) {
                failed |=
                    crate::cred_store::set_secret(&target, value.as_deref().unwrap_or_default())
                        .is_err();
            }
        }
        if failed {
            format!("{e}；恢复部分系统凭据失败，请检查登录状态")
        } else {
            e
        }
    })
}

pub(crate) fn save_with_secrets(
    cfg: &mut AppConfig,
    keys: &[&str],
    update: impl FnOnce(&mut AppConfig) -> Result<(), String>,
) -> Result<(), String> {
    ensure_readable_json::<AppConfig>(&config_path())?;
    with_credential_rollback(keys, || {
        let mut next = cfg.clone();
        update(&mut next)?;
        save_config(&next)?;
        *cfg = next;
        Ok(())
    })
}

pub fn ensure_readable_json<T: serde::de::DeserializeOwned>(
    path: &std::path::Path,
) -> Result<(), String> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<T>(&bytes)
            .map(|_| ())
            .map_err(|e| {
                format!(
                    "{} 格式异常，已阻止覆盖原文件。请备份后修复或移走文件再重启（{e}）",
                    path.display()
                )
            }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("无法读取 {}，已阻止覆盖：{e}", path.display())),
    }
}

pub fn library_path() -> PathBuf {
    default_data_dir().join("library.json")
}

fn config_cache(
) -> &'static std::sync::Mutex<std::collections::HashMap<PathBuf, ((u64, u128), AppConfig)>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<PathBuf, ((u64, u128), AppConfig)>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn config_file_sig(path: &std::path::Path) -> Option<(u64, u128)> {
    let md = fs::metadata(path).ok()?;
    let ns = md
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH_MOD)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some((md.len(), ns))
}

const UNIX_EPOCH_MOD: std::time::SystemTime = std::time::UNIX_EPOCH;

pub fn load_config() -> AppConfig {
    load_config_from(&config_path())
}

pub fn load_config_from(path: &std::path::Path) -> AppConfig {
    let mut cfg = read_cached_config(path);
    // 不为更新地址单独重写用户文件；下次正常保存时一并持久化。
    cfg.prepare_update_source();
    cfg
}

/// 带文件签名缓存的配置读取：热路径（代理/App 请求/图片导出）不再每次读盘反序列化；
/// 一旦文件大小或修改时间变化（外部编辑器改写等）立即自动重读。
fn read_cached_config(path: &std::path::Path) -> AppConfig {
    let sig = config_file_sig(path);
    if let Some(s) = sig {
        if let Ok(cache) = config_cache().lock() {
            if let Some((cached_sig, cfg)) = cache.get(path) {
                if *cached_sig == s {
                    return cfg.clone();
                }
            }
        }
    }
    match fs::read_to_string(path) {
        Ok(s) => {
            let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&s) else {
                return AppConfig::default();
            };
            if migrate_secrets_to_wcm(&mut cfg) {
                let body = serde_json::to_string_pretty(&cfg).unwrap_or_else(|_| s.clone());
                if atomic_write_text(path, &body).is_ok() {
                    if let Some(nsig) = config_file_sig(path) {
                        if let Ok(mut cache) = config_cache().lock() {
                            cache.insert(path.to_path_buf(), (nsig, cfg.clone()));
                        }
                        return cfg;
                    }
                }
            }
            if let Some(sig_now) = sig {
                if let Ok(mut cache) = config_cache().lock() {
                    if cache.len() > 32 {
                        cache.clear();
                    }
                    cache.insert(path.to_path_buf(), (sig_now, cfg.clone()));
                }
            }
            cfg
        }
        Err(_) => AppConfig::default(),
    }
}

pub fn save_config(cfg: &AppConfig) -> Result<(), String> {
    save_config_to(&config_path(), cfg)
}

pub(crate) fn save_config_to(path: &std::path::Path, cfg: &AppConfig) -> Result<(), String> {
    ensure_readable_json::<AppConfig>(path)?;
    let s = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    atomic_write_text(&path, &s)?;
    if let Some(sig) = config_file_sig(&path) {
        if let Ok(mut cache) = config_cache().lock() {
            cache.insert(path.to_path_buf(), (sig, cfg.clone()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    static CONFIG_CRED_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn update_source_migrates_once_without_touching_saved_data() {
        let dir = std::env::temp_dir().join(crate::device_store::random_uuid_v4());
        fs::create_dir(&dir).unwrap();
        let path = dir.join("config.json");
        let default = default_update_manifest();
        assert_eq!(load_config_from(&path).update.update_manifest_url, default);
        assert!(!path.exists());
        let old = serde_json::json!({
            "update_default_manifest": LEGACY_UPDATE_MANIFEST,
            "update": {"update_manifest_url": LEGACY_UPDATE_MANIFEST, "last_check_at": 777},
            "auto_check_update": false, "columns": 7
        })
        .to_string();
        fs::write(&path, &old).unwrap();
        let mut cfg = load_config_from(&path);
        assert_eq!(fs::read_to_string(&path).unwrap(), old);
        assert_eq!(cfg.update_default_manifest, default);
        assert_eq!(cfg.update.update_manifest_url, default);
        assert_eq!(cfg.update.last_check_at, 777);
        assert!(!cfg.auto_check_update);
        assert_eq!(cfg.columns, 7);
        cfg.update.update_manifest_url = LEGACY_UPDATE_MANIFEST.into();
        save_config_to(&path, &cfg).unwrap();
        let copy = dir.join("reloaded.json");
        fs::copy(&path, &copy).unwrap();
        assert_eq!(
            load_config_from(&copy).update.update_manifest_url,
            LEGACY_UPDATE_MANIFEST
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn custom_and_empty_update_sources_are_preserved() {
        let custom = "https://example.org/updates/manifest.json";
        let explicit = format!("{LEGACY_UPDATE_MANIFEST}?channel=test");
        for (base, active, expected) in [
            (custom, "", custom),
            (custom, LEGACY_UPDATE_MANIFEST, custom),
            (LEGACY_UPDATE_MANIFEST, explicit.as_str(), explicit.as_str()),
            (LEGACY_UPDATE_MANIFEST, custom, custom),
            (LEGACY_UPDATE_MANIFEST, "", default_update_manifest()),
            ("", "", ""),
        ] {
            let mut cfg = AppConfig::default();
            cfg.update_default_manifest = base.into();
            cfg.update.update_manifest_url = active.into();
            cfg.prepare_update_source();
            cfg.prepare_update_source();
            assert_eq!(cfg.update.update_manifest_url, expected);
        }
    }

    #[test]
    fn damaged_config_is_never_overwritten_by_defaults() {
        let dir = std::env::temp_dir().join(format!("javdb_damaged_cfg_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        for raw in [
            b"{broken".as_slice(),
            b"{\"columns\":\"wrong\"}",
            &[0xff, 0xfe],
        ] {
            fs::write(&path, raw).unwrap();
            let cfg = load_config_from(&path);
            assert!(save_config_to(&path, &cfg).is_err());
            assert_eq!(fs::read(&path).unwrap(), raw);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn migration_keeps_undecryptable_and_conflicting_values() {
        let _guard = crate::cred_store::test_serial_guard();
        let key = format!("test_conflict_{}", std::process::id());
        put_cred(&key, "different").unwrap();
        let mut bad = "dpapi:not-valid".to_owned();
        assert!(!migrate_secret(&key, &mut bad));
        assert_eq!(bad, "dpapi:not-valid");
        assert!(read_secret(&key, &bad).is_err());
        let mut other = dpapi_protect("other").unwrap();
        assert!(!migrate_secret(&key, &mut other));
        assert_eq!(dpapi_unprotect(&other).unwrap(), "other");
        assert_eq!(get_cred(&key).as_deref(), Some("different"));
        let err = with_credential_rollback(&[&key], || {
            put_cred(&key, "edited")?;
            Err::<(), _>("write failed".to_string())
        })
        .unwrap_err();
        assert_eq!(err, "write failed");
        assert_eq!(get_cred(&key).as_deref(), Some("different"));
        delete_cred(&key);
    }

    #[test]
    fn cookie_import_applies_same_filters_to_json_and_text() {
        let path =
            std::env::temp_dir().join(format!("javdb_cookie_import_{}.txt", std::process::id()));
        for body in [
            "\u{feff}Cookie: cf_clearance=old; sid=a=b; locale=zh",
            r#"[{"name":"cf_clearance","value":"old"},{"name":"sid","value":"a=b"},{"name":"locale","value":"zh"}]"#,
        ] {
            fs::write(&path, body).unwrap();
            assert_eq!(
                import_cookie_file(path.to_str().unwrap()).unwrap(),
                "sid=a=b; locale=zh"
            );
        }
        for body in [
            "cf_clearance=old",
            r#"[{"name":"cf_clearance","value":"old"}]"#,
            "[broken",
            "[]",
        ] {
            fs::write(&path, body).unwrap();
            assert!(import_cookie_file(path.to_str().unwrap()).is_err());
        }
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn atomic_write_overwrites_cleanly_without_leaving_tmp() {
        let dir = std::env::temp_dir().join(format!("javdb_atomic_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("sample.json");
        atomic_write_text(&f, "{\"v\":1}").unwrap();
        atomic_write_text(&f, "{\"v\":2}").unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "{\"v\":2}");
        // no leftover tmp files
        let entries: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
        assert_eq!(entries.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wcm_migration_and_cookie_never_plaintext_in_config_json() {
        let _tg = crate::cred_store::test_serial_guard();
        let _l2 = CONFIG_CRED_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if !cred_store_supported() {
            return;
        }
        let ns = format!(
            "JavDBDesktop-TestCfg-{0}-{1}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        std::env::set_var("JAVDB_CRED_NS", &ns);

        let mut cfg = AppConfig::default();
        cfg.cookie_enc = dpapi_protect("_jdb_session=secret_cookie_value").unwrap();
        cfg.app_auth.jwt_enc = dpapi_protect("header.payload.sig_jwt").unwrap();
        cfg.app_auth.password_enc = dpapi_protect("app_pass_123").unwrap();
        cfg.webdav.password_enc = dpapi_protect("dav_pass_456").unwrap();

        assert!(migrate_secrets_to_wcm(&mut cfg));
        assert!(
            cfg.cookie_enc.is_empty()
                && cfg.app_auth.jwt_enc.is_empty()
                && cfg.app_auth.password_enc.is_empty()
                && cfg.webdav.password_enc.is_empty()
        );
        assert_eq!(cfg.cookie_plain(), "_jdb_session=secret_cookie_value");
        assert_eq!(cfg.app_auth.jwt(), "header.payload.sig_jwt");
        assert_eq!(cfg.app_auth.password(), "app_pass_123");
        assert_eq!(cfg.webdav.password(), "dav_pass_456");

        let ser = serde_json::to_string(&cfg).unwrap();
        assert!(!ser.contains("secret_cookie_value"));
        assert!(!ser.contains("sig_jwt"));
        assert!(!ser.contains("app_pass_123"));
        assert!(!ser.contains("dav_pass_456"));

        // 超长 Cookie（突破 Win32 2560 字节上限的分片存储）
        let long_ck = format!("k={}", "x".repeat(8000));
        cfg.set_cookie_plain(&long_ck).unwrap();
        assert!(cfg.cookie_enc.is_empty());
        assert_eq!(cfg.cookie_plain(), long_ck);
        cfg.set_cookie_plain("").unwrap();
        assert_eq!(cfg.cookie_plain(), "");

        for k in ["cookie", "app_jwt", "app_password", "webdav_password"] {
            delete_cred(k);
        }
        std::env::remove_var("JAVDB_CRED_NS");
    }

    #[test]
    fn offline_115_cookie_never_writes_plaintext_and_migrates() {
        // 与上面的 wcm 测试共用同一把互斥锁变量定义：这里再声明自己的静态锁但串行风险在于 JAVDB_CRED_NS，
        // 故放在同一把模块级静态锁下执行。
        let _tg = crate::cred_store::test_serial_guard();
        let _l2 = CONFIG_CRED_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if !cred_store_supported() {
            return;
        }
        let ns = format!(
            "JavDBDesktop-Test115-{0}-{1}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        std::env::set_var("JAVDB_CRED_NS", &ns);
        let mut cfg = AppConfig::default();
        let ck = "UID=12345; CID=abcdef_115_test_cookie";
        cfg.set_offline_115_cookie(ck).unwrap();
        assert!(cfg.subs.offline_115_cookie_enc.is_empty());
        assert_eq!(cfg.offline_115_cookie(), ck);
        let ser = serde_json::to_string(&cfg).unwrap();
        assert!(!ser.contains("abcdef_115_test_cookie"));

        // 模拟旧 config.json 留有 DPAPI 密文 -> 迁移进 WCM
        let mut cfg2 = AppConfig::default();
        cfg2.subs.offline_115_cookie_enc = dpapi_protect(ck).unwrap();
        assert!(migrate_secrets_to_wcm(&mut cfg2));
        assert!(cfg2.subs.offline_115_cookie_enc.is_empty());
        delete_cred("offline_115_cookie");
        std::env::remove_var("JAVDB_CRED_NS");
    }

    #[test]
    fn config_file_cache_detects_external_edits_and_unique_tmp_parallel_writes() {
        let dir = std::env::temp_dir().join(format!("javdb_cfgcache_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.json");
        let mut cfg = AppConfig::default();
        cfg.columns = 4;
        std::fs::write(&p, serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(load_config_from(&p).columns, 4);
        assert_eq!(load_config_from(&p).columns, 4); // 缓存命中
        std::thread::sleep(std::time::Duration::from_millis(15));
        cfg.columns = 7;
        std::fs::write(&p, serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(
            load_config_from(&p).columns,
            7,
            "外部改写文件后缓存应立即失效重读"
        );

        // 并发写同一个目标文件：唯一 tmp 名称下所有写入成功且不残留 tmp 文件，最终内容为完整 JSON
        let target = dir.join("shared.json");
        std::thread::scope(|s| {
            for i in 0..8 {
                let t = target.clone();
                s.spawn(move || {
                    let body = format!("{{\"writer\":{}}}", i);
                    atomic_write_text(&t, &body).unwrap();
                });
            }
        });
        let final_txt = std::fs::read_to_string(&target).unwrap();
        assert!(final_txt.starts_with("{\"writer\":") && final_txt.ends_with('}'));
        let leftover_tmp = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().map(|x| x == "tmp").unwrap_or(false))
            .count();
        assert_eq!(leftover_tmp, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
