//! 加密配置/片库备份到 RackNerd VPS（或任意本地目录）。
//!
//! 安全设计：
//! - 使用 **XChaCha20-Poly1305（AEAD）** 加密；
//! - 当前加密格式 **v2**：`b"JAVDBBK2"`（8 字节 magic） + `salt`（16 字节随机盐，OsRng） + `nonce`（24 字节） + `ciphertext_and_tag`；
//! - v2 密钥派生：**Argon2id**（版本 `V0x13`，参数 `m=19456 KiB (约19 MiB), t=2, p=1`，输出 32 字节密钥），每次加密使用独立随机盐；
//! - 旧格式 **v1**（`b"JAVDBBK1"` + `nonce(24)` + `ciphertext_and_tag`，固定前缀 SHA-256 4096 轮 KDF）仅保留只读兼容解密，新备份一律输出 v2；
//! - 新备份密码最少 8 个字符；恢复 v1 旧备份不限制新密码长度规则；
//! - 备份内容只含非凭证数据：订阅列表、智能片库规则、媒体库/下载器/外观/自动下载设置（**剔除 Cookie/JWT/密码**）、收藏与浏览历史；
//!   （DPAPI 密文本就绑定本机 SID 不可跨机解密，因此也不导出，避免泄露本机凭证结构。）
//! - 远程备份支持 SSH/SCP（默认存登录用户家目录下 `javdb-backups/`）与 WebDAV（标准 HTTP 扩展协议，如坚果云）。

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    aead::{rand_core::RngCore, Aead, AeadCore, KeyInit, OsRng},
    XChaCha20Poly1305, XNonce,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

const MAGIC_V2: &[u8; 8] = b"JAVDBBK2";
const MAGIC_V1: &[u8; 8] = b"JAVDBBK1";

const V2_SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;
const TAG_LEN: usize = 16;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BackupBundle {
    pub format_version: u32,
    pub app_version: String,
    pub created_at: u64,
    pub subs_json: String,
    pub smart_lists_json: String,
    pub library_json: String,
    pub safe_config_json: String,
    #[serde(default)]
    pub meta_overrides_json: String,
}

/// Legacy v1 KDF（固定前缀 + 4096 轮 SHA-256，无随机盐）：仅用于 `decrypt_bundle` 兼容读取旧备份，不再用于加密。
fn derive_key_v1(password: &str) -> [u8; 32] {
    let mut state = Sha256::digest(format!("javdb-backup-kdf-v1:{password}").as_bytes()).to_vec();
    for i in 0..4096u32 {
        let mut h = Sha256::new();
        h.update(&state);
        h.update(i.to_le_bytes());
        state = h.finalize().to_vec();
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&state[..32]);
    key
}

/// v2 KDF：Argon2id（V0x13，m=19456 KiB，t=2，p=1），使用每次加密独立生成的 16 字节随机盐。
fn derive_key_v2(password: &str, salt: &[u8; V2_SALT_LEN]) -> Result<[u8; 32], String> {
    let params =
        Params::new(19_456, 2, 1, Some(32)).map_err(|e| format!("Argon2 参数错误：{e}"))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = [0u8; 32];
    argon
        .hash_password_into(password.as_bytes(), salt, &mut key)
        .map_err(|e| format!("密钥派生失败：{e}"))?;
    Ok(key)
}

pub fn encrypt_bundle(bundle: &BackupBundle, password: &str) -> Result<Vec<u8>, String> {
    if password.chars().count() < 8 {
        return Err("备份密码至少 8 个字符（用于加密订阅、收藏与个人设置）".into());
    }
    let plain = serde_json::to_vec(bundle).map_err(|e| e.to_string())?;
    if plain.len() as u64 + (8 + V2_SALT_LEN + NONCE_LEN + TAG_LEN) as u64 > MAX_BACKUP_BYTES {
        return Err("备份内容超过 128 MiB 上限".into());
    }
    let mut salt = [0u8; V2_SALT_LEN];
    OsRng.fill_bytes(&mut salt);
    let key = derive_key_v2(password, &salt)?;
    let cipher = XChaCha20Poly1305::new_from_slice(&key).map_err(|e| e.to_string())?;
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
    let ct = cipher
        .encrypt(&nonce, plain.as_ref())
        .map_err(|e| format!("加密失败：{e}"))?;
    let mut out = Vec::with_capacity(8 + V2_SALT_LEN + NONCE_LEN + ct.len());
    out.extend_from_slice(MAGIC_V2);
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Legacy v1 加密：仅供单元测试构造旧格式备份样本，验证向后兼容解密。
#[cfg(test)]
fn encrypt_bundle_v1_legacy(bundle: &BackupBundle, password: &str) -> Result<Vec<u8>, String> {
    let plain = serde_json::to_vec(bundle).map_err(|e| e.to_string())?;
    let key = derive_key_v1(password);
    let cipher = XChaCha20Poly1305::new_from_slice(&key).map_err(|e| e.to_string())?;
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
    let ct = cipher
        .encrypt(&nonce, plain.as_ref())
        .map_err(|e| format!("加密失败：{e}"))?;
    let mut out = Vec::with_capacity(8 + NONCE_LEN + ct.len());
    out.extend_from_slice(MAGIC_V1);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

pub fn decrypt_bundle(data: &[u8], password: &str) -> Result<BackupBundle, String> {
    if data.len() < 8 {
        return Err("不是有效的 JavDB 加密备份文件（magic 不匹配）".into());
    }
    let plain = if &data[..8] == MAGIC_V2 {
        let header = 8 + V2_SALT_LEN + NONCE_LEN;
        if data.len() < header + TAG_LEN {
            return Err("备份文件不完整或已损坏".into());
        }
        let salt: [u8; V2_SALT_LEN] = data[8..8 + V2_SALT_LEN].try_into().unwrap();
        let nonce_bytes: [u8; NONCE_LEN] = data[8 + V2_SALT_LEN..header].try_into().unwrap();
        let key = derive_key_v2(password, &salt)?;
        let cipher = XChaCha20Poly1305::new_from_slice(&key).map_err(|e| e.to_string())?;
        cipher
            .decrypt(XNonce::from_slice(&nonce_bytes), &data[header..])
            .map_err(|_| "解密失败：密码错误或备份文件已损坏".to_string())?
    } else if &data[..8] == MAGIC_V1 {
        // legacy 只读兼容：不强制 v2 的 8 位最小密码长度，按解密结果判断
        let header = 8 + NONCE_LEN;
        if data.len() < header + TAG_LEN {
            return Err("旧版备份文件不完整或已损坏".into());
        }
        let nonce_bytes: [u8; NONCE_LEN] = data[8..header].try_into().unwrap();
        let key = derive_key_v1(password);
        let cipher = XChaCha20Poly1305::new_from_slice(&key).map_err(|e| e.to_string())?;
        cipher
            .decrypt(XNonce::from_slice(&nonce_bytes), &data[header..])
            .map_err(|_| "解密失败：密码错误或备份文件已损坏".to_string())?
    } else {
        return Err("不是有效的 JavDB 加密备份文件（magic 不匹配）".into());
    };
    serde_json::from_slice(&plain).map_err(|e| format!("备份内容解析失败：{e}"))
}

/// 仅带走可跨机使用的偏好。网络、账号、更新源、播放器命令和凭据均保留本机值。
fn portable_settings(cfg: &crate::config::AppConfig) -> String {
    serde_json::json!({
        "columns": cfg.columns,
        "appearance": cfg.appearance,
        "subs": {
            "auto_poll": cfg.subs.auto_poll,
            "poll_minutes": cfg.subs.poll_minutes,
            "windows_toast": cfg.subs.windows_toast,
            "start_minimized_on_boot": cfg.subs.start_minimized_on_boot
        },
        "auto_download": cfg.auto_download,
        "media_library": cfg.media_library,
        "download": {
            "qb_category": cfg.download.qb_category,
            "qb_save_path": cfg.download.qb_save_path,
            "auto_rename": cfg.download.auto_rename,
            "write_nfo": cfg.download.write_nfo,
            "aria2_dir": cfg.download.aria2_dir
        },
        "watermark_free_images": cfg.watermark_free_images,
        "prefer_dynamic_domains": cfg.prefer_dynamic_domains
    })
    .to_string()
}

fn read_data(dir: &Path, name: &str) -> Result<String, String> {
    match std::fs::read_to_string(dir.join(name)) {
        Ok(content) if content.is_empty() => Err(format!("{name} 是空文件，请先检查数据")),
        Ok(content) => Ok(content),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("读取 {name} 失败：{e}")),
    }
}

fn make_bundle(
    cfg: &crate::config::AppConfig,
    mut read: impl FnMut(&str) -> String,
) -> BackupBundle {
    BackupBundle {
        format_version: 1,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        created_at: crate::subs::now_ts(),
        subs_json: read("subscriptions.json"),
        smart_lists_json: read("smart_lists.json"),
        library_json: read("library.json"),
        safe_config_json: portable_settings(cfg),
        meta_overrides_json: read("meta_overrides.json"),
    }
}

/// 兼容已有调用方。实际备份流程用 try_collect_local_bundle，避免漏掉不可读的数据文件。
pub fn collect_local_bundle(cfg: &crate::config::AppConfig) -> BackupBundle {
    let dir = crate::config::default_data_dir();
    make_bundle(cfg, |name| read_data(&dir, name).unwrap_or_default())
}

pub fn try_collect_local_bundle(cfg: &crate::config::AppConfig) -> Result<BackupBundle, String> {
    let dir = crate::config::default_data_dir();
    let mut error = None;
    let bundle = make_bundle(cfg, |name| {
        read_data(&dir, name).unwrap_or_else(|e| {
            error = Some(e);
            String::new()
        })
    });
    if let Some(e) = error {
        return Err(e);
    }
    validate_bundle(&bundle)?;
    Ok(bundle)
}

fn validate_bundle(bundle: &BackupBundle) -> Result<crate::config::AppConfig, String> {
    if bundle.format_version != 1 {
        return Err(format!("不支持的备份内容版本 {}", bundle.format_version));
    }
    fn validate<T: serde::de::DeserializeOwned>(name: &str, body: &str) -> Result<(), String> {
        if body.is_empty() {
            return Ok(());
        }
        serde_json::from_str::<T>(body)
            .map(|_| ())
            .map_err(|e| format!("{name} 格式异常：{e}"))
    }
    validate::<crate::subs::SubscriptionData>("subscriptions.json", &bundle.subs_json)?;
    validate::<crate::smart_lists::SmartListStore>("smart_lists.json", &bundle.smart_lists_json)?;
    validate::<crate::library::LibraryData>("library.json", &bundle.library_json)?;
    validate::<Vec<crate::meta_override::MetadataOverride>>(
        "meta_overrides.json",
        &bundle.meta_overrides_json,
    )?;
    let cfg = serde_json::from_str::<crate::config::AppConfig>(&bundle.safe_config_json)
        .map_err(|e| format!("备份中的配置格式异常：{e}"))?;
    if !(3..=8).contains(&cfg.columns) || !(0.5..=3.0).contains(&cfg.appearance.font_scale) {
        return Err("备份的列数或字体缩放超出范围".into());
    }
    Ok(cfg)
}

fn merged_settings(
    cur: &crate::config::AppConfig,
    rc: crate::config::AppConfig,
) -> crate::config::AppConfig {
    let mut next = cur.clone();
    next.columns = rc.columns;
    next.subs.auto_poll = rc.subs.auto_poll;
    next.subs.poll_minutes = rc.subs.poll_minutes;
    next.subs.windows_toast = rc.subs.windows_toast;
    next.subs.start_minimized_on_boot = rc.subs.start_minimized_on_boot;
    next.auto_download = rc.auto_download;
    next.appearance = rc.appearance;
    next.media_library = rc.media_library;
    next.download.qb_category = rc.download.qb_category;
    next.download.qb_save_path = rc.download.qb_save_path;
    next.download.auto_rename = rc.download.auto_rename;
    next.download.write_nfo = rc.download.write_nfo;
    next.download.aria2_dir = rc.download.aria2_dir;
    next.watermark_free_images = rc.watermark_free_images;
    next.prefer_dynamic_domains = rc.prefer_dynamic_domains;
    next
}

pub fn apply_local_bundle(
    bundle: &BackupBundle,
    cur_cfg: &mut crate::config::AppConfig,
) -> Result<String, String> {
    let dir = crate::config::default_data_dir();
    restore_to(&dir, bundle, cur_cfg, crate::config::save_config_to)
}

fn restore_to(
    dir: &Path,
    bundle: &BackupBundle,
    cur_cfg: &mut crate::config::AppConfig,
    save: impl FnOnce(&Path, &crate::config::AppConfig) -> Result<(), String>,
) -> Result<String, String> {
    use crate::config::{atomic_write_bytes, atomic_write_text};
    use std::fs;
    let next = merged_settings(cur_cfg, validate_bundle(bundle)?);
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let config = dir.join("config.json");
    crate::config::ensure_readable_json::<crate::config::AppConfig>(&config)?;
    let mut files = Vec::new();
    let mut backed_up = 0;
    for (name, content) in [
        ("subscriptions.json", bundle.subs_json.as_str()),
        ("smart_lists.json", bundle.smart_lists_json.as_str()),
        ("library.json", bundle.library_json.as_str()),
        ("meta_overrides.json", bundle.meta_overrides_json.as_str()),
        ("config.json", ""), // 最后提交配置并更新配置缓存
    ] {
        if content.is_empty() && name != "config.json" {
            continue;
        }
        let path = dir.join(name);
        let old = match fs::read(&path) {
            Ok(bytes) => {
                atomic_write_bytes(&dir.join(format!("{name}.pre_restore.bak")), &bytes)
                    .map_err(|e| format!("无法备份原文件 {name}：{e}"))?;
                backed_up += 1;
                Some(bytes)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("无法备份原文件 {name}：{e}")),
        };
        if name != "config.json" {
            files.push((path, content, old));
        }
    }
    let mut committed = 0;
    let result = files
        .iter()
        .try_for_each(|(path, content, _)| {
            atomic_write_text(path, content)?;
            committed += 1;
            Ok(())
        })
        .and_then(|()| save(&config, &next));
    if let Err(error) = result {
        let mut rollback_errors = Vec::new();
        for (path, _, old) in files[..committed].iter().rev() {
            let restored = match old {
                Some(bytes) => atomic_write_bytes(path, bytes),
                None => fs::remove_file(path).map_err(|e| e.to_string()),
            };
            if let Err(e) = restored {
                rollback_errors.push(format!("{}：{e}", path.display()));
            }
        }
        return if rollback_errors.is_empty() {
            Err(format!("{error}；已回滚本次恢复"))
        } else {
            Err(format!(
                "{error}；部分文件回滚失败，请使用 .pre_restore.bak：{}",
                rollback_errors.join("，")
            ))
        };
    }
    *cur_cfg = next;
    Ok(format!(
        "恢复完成，已为 {backed_up} 个原文件生成 .pre_restore.bak，保留本机账号与连接设置"
    ))
}

fn run_cmd(cmd: &mut std::process::Command) -> Result<String, String> {
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().map_err(|e| format!("执行失败：{e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn ssh_bin() -> &'static str {
    if Path::new(r"C:\Windows\System32\OpenSSH\ssh.exe").exists() {
        r"C:\Windows\System32\OpenSSH\ssh.exe"
    } else {
        "ssh"
    }
}
fn scp_bin() -> &'static str {
    if Path::new(r"C:\Windows\System32\OpenSSH\scp.exe").exists() {
        r"C:\Windows\System32\OpenSSH\scp.exe"
    } else {
        "scp"
    }
}

/// 规范化 SSH 远端备份目录：默认 `javdb-backups`（相对路径落在登录用户家目录，兼容 SFTP 模式 scp 不展开 ~ 的特性）。
pub fn normalize_ssh_remote_dir(raw: &str) -> Result<String, String> {
    let s = raw.trim().replace('\\', "/");
    if s.is_empty() {
        return Ok("javdb-backups".to_string());
    }
    if s.chars().any(|c| {
        c.is_control()
            || c == '\''
            || c == '"'
            || c == '$'
            || c == '`'
            || c == ';'
            || c == '|'
            || c == '&'
    }) {
        return Err("远端目录不能包含控制字符、引号或 shell 特殊字符（$ ` ; | &）".into());
    }
    for seg in s.split('/') {
        if seg == ".." {
            return Err("远端目录不能包含 .. 路径穿越段".into());
        }
    }
    let normalized = s.trim_end_matches('/');
    if normalized.is_empty()
        || normalized == "."
        || normalized.starts_with('-')
        || normalized.contains(['*', '?', '[', ']', '<', '>'])
    {
        return Err("请指定独立的 SSH 备份子目录".into());
    }
    Ok(normalized.to_string())
}

fn shell_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub fn upload_to_vps(local_file: &Path, ssh_host: &str) -> Result<String, String> {
    upload_to_ssh_dir(local_file, ssh_host, "javdb-backups")
}

pub fn upload_to_ssh_dir(
    local_file: &Path,
    ssh_host: &str,
    remote_dir_raw: &str,
) -> Result<String, String> {
    let ssh_host = ssh_host.trim();
    if ssh_host.is_empty() || ssh_host.starts_with('-') {
        return Err("SSH 目标不能为空或以 - 开头".into());
    }
    let remote_dir = normalize_ssh_remote_dir(remote_dir_raw)?;
    let mut prep = std::process::Command::new(ssh_bin());
    prep.args([
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=15",
        ssh_host,
        &format!(
            "mkdir -p {} && chmod 700 {}",
            shell_single_quote(&remote_dir),
            shell_single_quote(&remote_dir)
        ),
    ]);
    run_cmd(&mut prep)?;

    let fname = local_file
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    if fname.contains('/') || fname.contains('\\') {
        return Err("非法备份文件名".into());
    }
    let remote_target = format!("{ssh_host}:{remote_dir}/{fname}");
    let mut scp = std::process::Command::new(scp_bin());
    scp.args([
        "-o",
        "BatchMode=yes",
        local_file.to_string_lossy().as_ref(),
        &remote_target,
    ]);
    run_cmd(&mut scp)?;

    let mut chmod = std::process::Command::new(ssh_bin());
    chmod.args([
        "-o",
        "BatchMode=yes",
        ssh_host,
        &format!(
            "chmod 600 {}",
            shell_single_quote(&format!("{remote_dir}/{fname}"))
        ),
    ]);
    run_cmd(&mut chmod)?;
    Ok(format!("{ssh_host}:{remote_dir}/{fname}"))
}

pub fn download_from_vps(
    ssh_host: &str,
    remote_filename: &str,
    local_dest: &Path,
) -> Result<(), String> {
    download_from_ssh_dir(ssh_host, remote_filename, local_dest, "javdb-backups")
}

pub fn download_from_ssh_dir(
    ssh_host: &str,
    remote_filename: &str,
    local_dest: &Path,
    remote_dir_raw: &str,
) -> Result<(), String> {
    if remote_filename.contains([
        '/', '\\', ':', '*', '?', '[', ']', '\'', '"', '$', ';', '|', '&', '\u{0060}',
    ]) || remote_filename.chars().any(char::is_control)
        || remote_filename.contains("..")
        || !remote_filename.ends_with(".jbk")
        || remote_filename.starts_with('-')
    {
        return Err("非法的远程文件名".into());
    }
    let remote_dir = normalize_ssh_remote_dir(remote_dir_raw)?;
    let ssh_host = ssh_host.trim();
    if ssh_host.is_empty() || ssh_host.starts_with('-') {
        return Err("SSH 目标非法".into());
    }
    let remote_target = format!("{ssh_host}:{remote_dir}/{remote_filename}");
    let mut scp = std::process::Command::new(scp_bin());
    scp.args([
        "-o",
        "BatchMode=yes",
        &remote_target,
        local_dest.to_string_lossy().as_ref(),
    ]);
    run_cmd(&mut scp)?;
    Ok(())
}

pub fn list_vps_backups(ssh_host: &str) -> Result<Vec<String>, String> {
    list_ssh_backups(ssh_host, "javdb-backups")
}

pub fn list_ssh_backups(ssh_host: &str, remote_dir_raw: &str) -> Result<Vec<String>, String> {
    let remote_dir = normalize_ssh_remote_dir(remote_dir_raw)?;
    let ssh_host = ssh_host.trim();
    if ssh_host.is_empty() || ssh_host.starts_with('-') {
        return Err("SSH 目标非法".into());
    }
    let mut ssh = std::process::Command::new(ssh_bin());
    ssh.args([
        "-o",
        "BatchMode=yes",
        ssh_host,
        &format!(
            "ls -1t {}/*.jbk 2>/dev/null || true",
            shell_single_quote(&remote_dir)
        ),
    ]);
    let out = run_cmd(&mut ssh)?;
    Ok(out
        .lines()
        .filter(|l| l.ends_with(".jbk"))
        .map(|l| l.rsplit('/').next().unwrap_or(l).to_string())
        .collect())
}

pub(crate) const MAX_BACKUP_BYTES: u64 = 128 * 1024 * 1024;

pub(crate) fn read_backup_file(path: &Path, password: &str) -> Result<BackupBundle, String> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|e| format!("打开备份失败：{e}"))?;
    let mut bytes = Vec::new();
    file.take(MAX_BACKUP_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("读取备份失败：{e}"))?;
    if bytes.len() as u64 > MAX_BACKUP_BYTES {
        return Err("备份文件超过 128 MiB 上限".into());
    }
    decrypt_bundle(&bytes, password)
}

pub(crate) fn backup_name() -> String {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!(
        "javdb_backup_{}_{:09}.jbk",
        stamp.as_secs(),
        stamp.subsec_nanos()
    )
}

pub(crate) fn restore_from_ssh(
    target: &str,
    filename: &str,
    remote_dir: &str,
    password: &str,
) -> Result<BackupBundle, String> {
    let dir = default_backup_local_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // 远程文件名不参与本地路径拼接，避免覆盖同名的本地备份。
    let path = dir.join(format!(".{}.part", backup_name()));
    let result = download_from_ssh_dir(target, filename, &path, remote_dir)
        .and_then(|_| read_backup_file(&path, password));
    let _ = std::fs::remove_file(&path);
    result
}

pub fn default_backup_local_dir() -> PathBuf {
    crate::config::default_data_dir().join("backups")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypted_bundle_roundtrip_and_tamper() {
        let cfg = crate::config::AppConfig::default();
        let b = make_bundle(&cfg, |_| String::new());
        let plain_len = serde_json::to_vec(&b).unwrap().len();

        let enc = encrypt_bundle(&b, "my-strong-backup-pw").unwrap();
        assert_eq!(&enc[..8], b"JAVDBBK2");
        assert_eq!(enc.len(), 8 + 16 + 24 + plain_len + TAG_LEN);
        assert_eq!(enc.len(), 8 + 16 + 24 + (plain_len + 16));

        // 同一 bundle 同一密码加密两次：随机盐不同 -> 密文不同
        let enc2 = encrypt_bundle(&b, "my-strong-backup-pw").unwrap();
        assert_ne!(enc[8..24], enc2[8..24], "两次加密的随机盐应不同");
        assert_ne!(enc, enc2, "两次加密的密文应不同");

        let dec = decrypt_bundle(&enc, "my-strong-backup-pw").unwrap();
        assert_eq!(dec.app_version, b.app_version);
        assert_eq!(dec.created_at, b.created_at);
        assert_eq!(dec.subs_json, b.subs_json);
        assert_eq!(dec.smart_lists_json, b.smart_lists_json);
        assert_eq!(dec.library_json, b.library_json);
        assert_eq!(dec.safe_config_json, b.safe_config_json);
        assert_eq!(dec.meta_overrides_json, b.meta_overrides_json);

        // 错误密码失败
        assert!(decrypt_bundle(&enc, "wrong-password").is_err());
        // 篡改 salt / nonce / ciphertext 任意 1 字节均失败
        for pos in [8usize, 24, 48, enc.len() - 1] {
            let mut tampered = enc.clone();
            tampered[pos] ^= 1;
            assert!(
                decrypt_bundle(&tampered, "my-strong-backup-pw").is_err(),
                "篡改偏移 {pos} 应解密失败"
            );
        }

        // 7 位密码拒绝并返回指定提示；8 位密码接受
        let err7 = encrypt_bundle(&b, "1234567").unwrap_err();
        assert_eq!(
            err7,
            "备份密码至少 8 个字符（用于加密订阅、收藏与个人设置）"
        );
        assert!(encrypt_bundle(&b, "1234567").is_err());
        let enc8 = encrypt_bundle(&b, "12345678").unwrap();
        assert!(decrypt_bundle(&enc8, "12345678").is_ok());
    }

    #[test]
    fn legacy_v1_backup_remains_decryptable() {
        let cfg = crate::config::AppConfig::default();
        let b = make_bundle(&cfg, |_| String::new());
        // 6 位旧密码加密的 JAVDBBK1 备份仍能解开，不受新密码长度规则限制
        let old_enc = encrypt_bundle_v1_legacy(&b, "abc123").unwrap();
        assert_eq!(&old_enc[..8], b"JAVDBBK1");
        assert_eq!(
            old_enc.len(),
            8 + 24 + serde_json::to_vec(&b).unwrap().len() + 16
        );
        let dec = decrypt_bundle(&old_enc, "abc123").unwrap();
        assert_eq!(dec.safe_config_json, b.safe_config_json);
        assert_eq!(dec.subs_json, b.subs_json);
        assert!(decrypt_bundle(&old_enc, "abc124").is_err());

        // 非法 magic 与过短数据明确报错，不 panic
        assert!(decrypt_bundle(b"JAVDBBK9xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx", "abc123").is_err());
        assert!(decrypt_bundle(b"JAVDBBK2short", "12345678").is_err());
        assert!(decrypt_bundle(b"JAVDBBK1short", "abc123").is_err());
    }

    #[test]
    fn config_sanitized_of_credentials() {
        let mut cfg = crate::config::AppConfig::default();
        cfg.cookie_enc = "dpapi:secret".into();
        cfg.app_auth.jwt_enc = "dpapi:jwt".into();
        cfg.webdav.password_enc = "dpapi:webdav_secret".into();
        cfg.proxy = "http://user:PRIVATE@127.0.0.1:1200".into();
        cfg.app_auth.username = "PRIVATE".into();
        cfg.webdav.base_url = "https://PRIVATE@host/".into();
        cfg.download.aria2_url = "http://host/?key=PRIVATE".into();
        cfg.player_ext.path = "PRIVATE".into();
        let b = make_bundle(&cfg, |_| String::new());
        assert!(!b.safe_config_json.contains("PRIVATE"));
        assert!(!b.safe_config_json.contains("dpapi:secret"));
        assert!(!b.safe_config_json.contains("dpapi:jwt"));
        assert!(!b.safe_config_json.contains("dpapi:webdav_secret"));
    }

    #[test]
    fn invalid_bundle_and_failed_commit_leave_all_data_untouched() {
        let dir =
            std::env::temp_dir().join(format!("javdb_restore_rollback_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut cfg = crate::config::AppConfig::default();
        let original = cfg.columns;
        let mut different = cfg.clone();
        different.columns = 7;
        let good = make_bundle(&different, |name| match name {
            "subscriptions.json" => r#"{"subs":[]}"#.into(),
            "smart_lists.json" => r#"{"rules":[]}"#.into(),
            "library.json" => {
                serde_json::to_string(&crate::library::LibraryData::default()).unwrap()
            }
            _ => "[]".into(),
        });
        let names = ["subscriptions.json", "smart_lists.json", "library.json"];
        for name in &names {
            std::fs::write(dir.join(name), b"previous").unwrap();
        }
        let mut bad = good.clone();
        bad.safe_config_json = "{bad".into();
        assert!(restore_to(&dir, &bad, &mut cfg, crate::config::save_config_to).is_err());
        let mut bad = good.clone();
        bad.meta_overrides_json = "wrong".into();
        assert!(restore_to(&dir, &bad, &mut cfg, crate::config::save_config_to).is_err());
        assert!(!dir.join("library.json.pre_restore.bak").exists());
        let error = restore_to(&dir, &good, &mut cfg, |_, _| Err("disk full".into())).unwrap_err();
        assert!(error.contains("disk full"));
        assert_eq!(cfg.columns, original);
        for name in names {
            assert_eq!(std::fs::read(dir.join(name)).unwrap(), b"previous");
            assert_eq!(
                std::fs::read(dir.join(format!("{name}.pre_restore.bak"))).unwrap(),
                b"previous"
            );
        }
        assert!(!dir.join("meta_overrides.json").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ssh_remote_dir_normalization_and_safety() {
        assert_eq!(normalize_ssh_remote_dir("").unwrap(), "javdb-backups");
        assert!(normalize_ssh_remote_dir("backups\\javdb").is_ok());
        assert_eq!(
            normalize_ssh_remote_dir("backups/javdb").unwrap(),
            "backups/javdb"
        );
        assert!(normalize_ssh_remote_dir("../etc").is_err());
        assert!(normalize_ssh_remote_dir("foo;touch pwn").is_err());
        assert!(!shell_single_quote("javdb-backups").contains("$"));
    }
}
