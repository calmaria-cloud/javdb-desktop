//! 自动更新（manifest 检查 + SHA-256 校验 + 解压替换 + 重启脚本）与 panic 崩溃日志。
//!
//! manifest 为 JSON：
//! ```json
//! {
//!   "version": "0.4.0",
//!   "url": "https://example.com/javdb-desktop-v0.4.0-win64.zip",
//!   "sha256": "64 位十六进制 SHA-256",
//!   "sig": "V1 签名",
//!   "sig_v2": "同时覆盖更新说明的 V2 签名",
//!   "notes": "更新说明（可选）"
//! }
//! ```
//! 下载前强制验签，下载后核对 SHA-256；替换只在用户确认后执行。
//! 替换脚本在后台等待当前进程退出，保留 `.exe.bak` 副本。

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// 内置的 Ed25519 更新验签公钥（hex）。私钥只保存在本机 ~/.javdb_keys/，VPS 上不存私钥。
pub const UPDATE_PUBLIC_KEY_HEX: &str =
    "a554c64ca021d6585246f6ced087878ed81002a66191f026061f10ef2fb6135b";

const MAX_MANIFEST_BYTES: usize = 256 * 1024;
const MAX_UPDATE_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone, Debug, serde::Deserialize)]
pub struct UpdateInfo {
    pub version: String,
    pub url: String,
    pub sha256: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub sig: String,
    #[serde(default)]
    pub sig_v2: Option<String>,
}

pub fn canonical_manifest_message(version: &str, url: &str, sha256_hex: &str) -> Vec<u8> {
    format!(
        "JAVDB-UPDATE-V1\n{}\n{}\n{}",
        version.trim(),
        url.trim(),
        sha256_hex.trim().to_ascii_lowercase()
    )
    .into_bytes()
}

pub fn canonical_manifest_message_v2(
    version: &str,
    url: &str,
    sha256_hex: &str,
    notes: &str,
) -> Vec<u8> {
    format!(
        "JAVDB-UPDATE-V2\n{}\n{}\n{}\n{}",
        version.trim(),
        url.trim(),
        sha256_hex.trim().to_ascii_lowercase(),
        notes
    )
    .into_bytes()
}

fn hex_decode(s: &str) -> Result<Vec<u8>, String> {
    let s = s.trim();
    if s.len() % 2 != 0 || !s.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("十六进制字符串无效".into());
    }
    s.as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let upper = (pair[0] as char).to_digit(16).ok_or("无效十六进制字符")?;
            let lower = (pair[1] as char).to_digit(16).ok_or("无效十六进制字符")?;
            Ok((upper * 16 + lower) as u8)
        })
        .collect()
}

fn valid_version(value: &str) -> bool {
    let v = value.strip_prefix('v').unwrap_or(value);
    (2..=4).contains(&v.split('.').count())
        && v.split('.')
            .all(|p| !p.is_empty() && p.len() <= 10 && p.bytes().all(|c| c.is_ascii_digit()))
}

fn validate_update_url(raw: &str) -> Result<url::Url, String> {
    let url = crate::http_safety::http_url(raw)?;
    crate::http_safety::web_base(&url.origin().ascii_serialization())?;
    if url.fragment().is_some() {
        return Err("更新地址不能包含片段标识".into());
    }
    Ok(url)
}

fn validate_manifest(info: &UpdateInfo) -> Result<(), String> {
    if !valid_version(&info.version) {
        return Err("版本号必须由 2 至 4 个数字段组成".into());
    }
    validate_update_url(&info.url)?;
    if info.sha256.len() != 64 || !info.sha256.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("更新清单必须提供完整 SHA-256".into());
    }
    if info.notes.len() > 64 * 1024 {
        return Err("更新说明过长".into());
    }
    Ok(())
}

pub fn verify_manifest_signature(info: &UpdateInfo, public_key_hex: &str) -> Result<(), String> {
    use ed25519_dalek::{Signature, VerifyingKey};
    validate_manifest(info)?;
    let pk_arr: [u8; 32] = hex_decode(public_key_hex)?
        .try_into()
        .map_err(|_| "公钥长度应为 32 字节")?;
    let pk = VerifyingKey::from_bytes(&pk_arr).map_err(|e| format!("公钥无效：{e}"))?;
    let verify = |hex: &str, message: &[u8]| -> Result<(), String> {
        let raw: [u8; 64] = hex_decode(hex)?
            .try_into()
            .map_err(|_| "签名长度应为 64 字节")?;
        pk.verify_strict(message, &Signature::from_bytes(&raw))
            .map_err(|_| "更新清单签名验证失败，来源不可信或内容已被篡改".into())
    };
    verify(
        &info.sig,
        &canonical_manifest_message(&info.version, &info.url, &info.sha256),
    )?;
    if let Some(v2) = &info.sig_v2 {
        verify(
            v2,
            &canonical_manifest_message_v2(&info.version, &info.url, &info.sha256, &info.notes),
        )?;
    }
    Ok(())
}

pub fn parse_manifest_with_key(
    body: &str,
    public_key_hex: &str,
    allow_unsigned: bool,
) -> Result<UpdateInfo, String> {
    let info = parse_manifest(body)?;
    if info.sig.is_empty() {
        if allow_unsigned && info.sig_v2.is_none() {
            return Ok(info);
        }
        return Err("更新清单缺少 Ed25519 签名".into());
    }
    verify_manifest_signature(&info, public_key_hex)?;
    Ok(info)
}

/// 比较点分版本号 `a > b` 返回 true（非数字段忽略）。
pub fn version_gt(a: &str, b: &str) -> bool {
    parse_ver(a) > parse_ver(b)
}

fn parse_ver(s: &str) -> (u64, u64, u64, u64) {
    let clean: String = s
        .trim()
        .trim_start_matches('v')
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let mut it = clean.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
    (
        it.next().unwrap_or(0),
        it.next().unwrap_or(0),
        it.next().unwrap_or(0),
        it.next().unwrap_or(0),
    )
}

pub fn parse_manifest(body: &str) -> Result<UpdateInfo, String> {
    if body.len() > MAX_MANIFEST_BYTES {
        return Err("更新清单过大".into());
    }
    let mut info: UpdateInfo = serde_json::from_str(body.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("更新清单格式错误：{e}"))?;
    info.version = info.version.trim().to_string();
    info.url = info.url.trim().to_string();
    info.sha256 = info.sha256.trim().to_ascii_lowercase();
    info.sig = info.sig.trim().to_string();
    // 旧版只认证版本、地址和摘要。即使有人移除 V2 签名，也无法展示未经认证的文案。
    if info.sig_v2.is_none() {
        info.notes.clear();
    }
    validate_manifest(&info)?;
    Ok(info)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let h = Sha256::digest(bytes);
    let mut s = String::with_capacity(64);
    for b in h {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// 检查更新（同步，供后台线程调用）。
pub fn check_update(manifest_url: &str, proxy: &str) -> Result<Option<UpdateInfo>, String> {
    check_update_with_policy(manifest_url, proxy, UPDATE_PUBLIC_KEY_HEX, false)
}

pub fn check_update_with_policy(
    manifest_url: &str,
    proxy: &str,
    public_key_hex: &str,
    allow_unsigned: bool,
) -> Result<Option<UpdateInfo>, String> {
    let body = fetch_manifest_body(manifest_url, proxy)?;
    let info = parse_manifest_with_key(&body, public_key_hex, allow_unsigned)?;
    Ok(version_gt(&info.version, env!("CARGO_PKG_VERSION")).then_some(info))
}

/// 发布核对需要读取相同版本的清单。使用和客户端检查更新相同的网络与验签策略。
pub fn fetch_signed_manifest(manifest_url: &str, proxy: &str) -> Result<UpdateInfo, String> {
    let body = fetch_manifest_body(manifest_url, proxy)?;
    parse_manifest_with_key(&body, UPDATE_PUBLIC_KEY_HEX, false)
}

fn fetch_manifest_body(manifest_url: &str, proxy: &str) -> Result<String, String> {
    if manifest_url.trim().is_empty() {
        return Err("未配置更新地址，请在「设置 → 外观与系统 → 客户端更新」中填写".into());
    }
    http_get_text(manifest_url.trim(), proxy)
}

fn http_get_text(url: &str, proxy: &str) -> Result<String, String> {
    let c = crate::client::shared_blocking_client(
        proxy,
        20,
        &format!("javdb-desktop/{}", env!("CARGO_PKG_VERSION")),
    )?;
    let r = c
        .get(validate_update_url(url)?)
        .send()
        .map_err(|e| format!("下载更新清单失败：{}", e.without_url()))?;
    validate_update_url(r.url().as_str())?;
    if !r.status().is_success() {
        return Err(format!("更新清单返回 HTTP {}", r.status().as_u16()));
    }
    crate::http_safety::response_text(r, MAX_MANIFEST_BYTES)
}

pub fn download_file(url: &str, dest: &Path, proxy: &str) -> Result<(), String> {
    download_checked(url, dest, proxy, None)
}

fn download_checked(url: &str, dest: &Path, proxy: &str, sha: Option<&str>) -> Result<(), String> {
    let c = crate::client::shared_blocking_client(
        proxy,
        300,
        &format!("javdb-desktop/{}", env!("CARGO_PKG_VERSION")),
    )?;
    let response = c
        .get(validate_update_url(url)?)
        .send()
        .map_err(|e| format!("下载更新包失败：{}", e.without_url()))?;
    validate_update_url(response.url().as_str())?;
    if !response.status().is_success() {
        return Err(format!("更新包返回 HTTP {}", response.status().as_u16()));
    }
    if response
        .content_length()
        .is_some_and(|n| n > MAX_UPDATE_BYTES)
    {
        return Err("更新包超过 256 MiB 限制".into());
    }
    store_package(response, dest, sha, MAX_UPDATE_BYTES)
}

/// 边下载边验摘要。只有完整、未超限、摘要匹配的内容才能替换旧文件。
fn store_package(
    mut input: impl std::io::Read,
    dest: &Path,
    sha: Option<&str>,
    limit: u64,
) -> Result<(), String> {
    use std::io::Write;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = dest.with_extension(format!("{}.part", crate::device_store::random_uuid_v4()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|e| format!("创建临时更新包失败：{e}"))?;
    let result = (|| {
        let mut h = Sha256::new();
        let mut total = 0u64;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = input
                .read(&mut buf)
                .map_err(|e| format!("读取更新包失败：{e}"))?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > limit {
                return Err("更新包大小超过限制".to_string());
            }
            h.update(&buf[..n]);
            file.write_all(&buf[..n])
                .map_err(|e| format!("写入更新包失败：{e}"))?;
        }
        if total == 0 {
            return Err("收到空更新包".into());
        }
        if sha.is_some_and(|expected| !format!("{:x}", h.finalize()).eq_ignore_ascii_case(expected))
        {
            return Err("更新包 SHA-256 不匹配，已放弃本次更新".into());
        }
        file.sync_all().map_err(|e| e.to_string())
    })();
    drop(file);
    let result = result
        .and_then(|_| std::fs::rename(&tmp, dest).map_err(|e| format!("保存更新包失败：{e}")));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

fn file_digest(path: &Path) -> Result<String, String> {
    let mut input = std::fs::File::open(path).map_err(|e| format!("读取暂存文件失败：{e}"))?;
    let len = input.metadata().map_err(|e| e.to_string())?.len();
    if !(1..=MAX_UPDATE_BYTES).contains(&len) {
        return Err("暂存程序大小异常".into());
    }
    let mut digest = Sha256::new();
    std::io::copy(&mut input, &mut digest).map_err(|e| e.to_string())?;
    Ok(format!("{:x}", digest.finalize()))
}

#[derive(Clone, Debug)]
pub struct StagedUpdate {
    executable: PathBuf,
    digest: String,
}

impl StagedUpdate {
    pub fn path(&self) -> &Path {
        &self.executable
    }

    fn verify(&self) -> Result<(), String> {
        if file_digest(self.path())? != self.digest {
            return Err("暂存程序发生变化，请重新下载更新".into());
        }
        Ok(())
    }
}

pub fn stage_update(info: &UpdateInfo, proxy: &str) -> Result<StagedUpdate, String> {
    stage_update_in(
        info,
        proxy,
        UPDATE_PUBLIC_KEY_HEX,
        env!("CARGO_PKG_VERSION"),
        &update_stage_dir(),
    )
}

fn stage_update_in(
    info: &UpdateInfo,
    proxy: &str,
    key: &str,
    installed: &str,
    root: &Path,
) -> Result<StagedUpdate, String> {
    verify_manifest_signature(info, key)?;
    if !version_gt(&info.version, installed) {
        return Err("拒绝安装不高于当前版本的更新".into());
    }
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let dir = root.join(format!(
        "stage_{}_{}",
        info.version,
        crate::device_store::random_uuid_v4()
    ));
    std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let zip = dir.join("update.zip");
    let result = (|| {
        download_checked(&info.url, &zip, proxy, Some(&info.sha256))?;
        let executable = extract_checked(&zip, &dir, Some(&info.sha256))?;
        Ok(StagedUpdate {
            digest: file_digest(&executable)?,
            executable,
        })
    })();
    let _ = std::fs::remove_file(&zip);
    if result.is_err() {
        let _ = std::fs::remove_file(dir.join("javdb-desktop.exe"));
        let _ = std::fs::remove_dir(dir);
    }
    result
}

/// 只读取根目录下唯一的可执行文件。先锁定 ZIP 并复核摘要，再限制实际解压字节数。
fn expand_archive_ps_command() -> String {
    r#"$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
[IO.Directory]::CreateDirectory($env:JAVDB_UPD_OUT) | Out-Null
$source = [IO.File]::OpenRead($env:JAVDB_UPD_ZIP)
try {
    if ($env:JAVDB_UPD_HASH) {
        $hash = [Security.Cryptography.SHA256]::Create()
        try { $digest = [BitConverter]::ToString($hash.ComputeHash($source)).Replace('-', '') }
        finally { $hash.Dispose() }
        if ($digest -ne $env:JAVDB_UPD_HASH) { throw 'ZIP digest changed' }
        $source.Position = 0
    }
    $archive = [IO.Compression.ZipArchive]::new($source, [IO.Compression.ZipArchiveMode]::Read)
    try {
        $entries = @($archive.Entries | Where-Object { $_.FullName -ceq 'javdb-desktop.exe' })
        if ($entries.Count -ne 1) { throw 'Expected exactly one root executable' }
        $entry = $entries[0]
        if ($entry.Length -le 0 -or $entry.Length -gt 268435456) { throw 'Invalid executable size' }
        $path = [IO.Path]::Combine($env:JAVDB_UPD_OUT, 'javdb-desktop.exe')
        $tmp = $path + '.' + [Guid]::NewGuid().ToString('N') + '.part'
        $inputFile = $entry.Open()
        try {
            $outputFile = [IO.File]::Open($tmp, [IO.FileMode]::CreateNew)
            try {
                $buf = New-Object byte[] 65536
                $total = 0L
                while (($n = $inputFile.Read($buf, 0, $buf.Length)) -gt 0) {
                    $total += $n
                    if ($total -gt $entry.Length) { throw 'Excessive decompressed data' }
                    $outputFile.Write($buf, 0, $n)
                }
                if ($total -ne $entry.Length) { throw 'Truncated executable' }
                $outputFile.Flush($true)
            } finally { $outputFile.Dispose() }
            [IO.File]::Move($tmp, $path)
        } finally {
            $inputFile.Dispose()
            if ([IO.File]::Exists($tmp)) { [IO.File]::Delete($tmp) }
        }
    } finally { $archive.Dispose() }
} finally { $source.Dispose() }"#
        .into()
}

pub fn extract_exe_from_zip(zip_path: &Path, out_dir: &Path) -> Result<PathBuf, String> {
    extract_checked(zip_path, out_dir, None)
}

fn extract_checked(
    zip_path: &Path,
    out_dir: &Path,
    expected: Option<&str>,
) -> Result<PathBuf, String> {
    if std::fs::metadata(zip_path)
        .map_err(|e| e.to_string())?
        .len()
        > MAX_UPDATE_BYTES
    {
        return Err("更新包过大，已停止解压".into());
    }
    let dest_exe = out_dir.join("javdb-desktop.exe");
    let ps = expand_archive_ps_command();
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.arg("-NoProfile")
        .arg("-NonInteractive")
        .arg("-Command")
        .arg(&ps)
        .env("JAVDB_UPD_ZIP", zip_path)
        .env("JAVDB_UPD_HASH", expected.unwrap_or(""))
        .env("JAVDB_UPD_OUT", out_dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("调用 Expand-Archive 失败：{e}"))?;
    use std::io::Read;
    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let stdout_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut p) = stdout_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut p) = stderr_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_handle.join();
                    let _ = stderr_handle.join();
                    return Err(
                        "解压更新包超时（PowerShell Expand-Archive 超过 60 秒已终止）".into(),
                    );
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err(format!("等待 Expand-Archive 进程失败：{e}"));
            }
        }
    };
    let stdout_bytes = stdout_handle.join().unwrap_or_default();
    let stderr_bytes = stderr_handle.join().unwrap_or_default();
    if status.success() {
        if dest_exe.exists() {
            return Ok(dest_exe);
        }
        return Err(
            "解压更新包失败：Expand-Archive 执行完成，但未在目标目录找到 javdb-desktop.exe".into(),
        );
    }
    let stderr_txt = String::from_utf8_lossy(&stderr_bytes).trim().to_string();
    let detail = if stderr_txt.is_empty() {
        String::from_utf8_lossy(&stdout_bytes).trim().to_string()
    } else {
        stderr_txt
    };
    Err(format!(
        "解压更新包失败：{}",
        if detail.is_empty() {
            format!("PowerShell 退出码 {:?}", status.code())
        } else {
            detail
        }
    ))
}

/// 所有路径及摘要均从环境读取。新文件和当前程序同卷，Replace 同时生成回滚副本。
fn replace_script() -> &'static str {
    r#"$ErrorActionPreference = 'Stop'
$current = $env:JAVDB_UPD_CURRENT
$backup = $env:JAVDB_UPD_BACKUP
$next = $env:JAVDB_UPD_NEXT
$expected = $env:JAVDB_UPD_EXPECTED
function Test-StagedDigest([string]$path) {
    $source = [IO.File]::OpenRead($path)
    try {
        $hash = [Security.Cryptography.SHA256]::Create()
        try { $digest = [BitConverter]::ToString($hash.ComputeHash($source)).Replace('-', '') }
        finally { $hash.Dispose() }
        if ($digest -ne $expected) { throw 'Staged digest mismatch' }
    } finally { $source.Dispose() }
}
Test-StagedDigest $next
[IO.File]::Replace($next, $current, $backup, $true)
try { Test-StagedDigest $current }
catch {
    [IO.File]::Replace($backup, $current, $null, $true)
    throw
}
"#
}

fn apply_script() -> String {
    let wait = r#"$ErrorActionPreference = 'Stop'
try { $parentProcess = [Diagnostics.Process]::GetProcessById([int]$env:JAVDB_UPD_PARENT) }
catch [ArgumentException] { $parentProcess = $null }
if ($null -ne $parentProcess -and !$parentProcess.WaitForExit(60000)) {
    throw 'Timed out waiting for exit'
}
"#;
    let restart = r#"try {
    [Diagnostics.Process]::Start($current, '--update-ok') | Out-Null
} catch {
    [IO.File]::Replace($backup, $current, $null, $true)
    [Diagnostics.Process]::Start($current) | Out-Null
    throw
}"#;
    format!("{wait}{}{restart}", replace_script())
}

/// 用户确认后先在安装目录准备并校验副本，写入失败时当前客户端保持运行。
pub fn apply_update_and_restart(stage: &StagedUpdate) -> Result<(), String> {
    stage.verify()?;
    let current = std::env::current_exe().map_err(|e| e.to_string())?;
    let backup = current.with_extension("exe.bak");
    let next = current.with_extension(format!("{}.next", crate::device_store::random_uuid_v4()));
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&next)
        .map_err(|e| format!("无法写入安装目录，请使用安装包更新：{e}"))?;
    let prepared = (|| {
        let mut source = std::fs::File::open(stage.path()).map_err(|e| e.to_string())?;
        std::io::copy(&mut source, &mut output).map_err(|e| e.to_string())?;
        output.sync_all().map_err(|e| e.to_string())
    })();
    drop(output);
    let result = prepared.and_then(|_| {
        if file_digest(&next)? != stage.digest {
            return Err("程序副本与下载时不一致，更新已取消".into());
        }
        let mut cmd = std::process::Command::new(
            r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
        );
        cmd.args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(apply_script())
            .env("JAVDB_UPD_PARENT", std::process::id().to_string())
            .env("JAVDB_UPD_CURRENT", &current)
            .env("JAVDB_UPD_BACKUP", &backup)
            .env("JAVDB_UPD_NEXT", &next)
            .env("JAVDB_UPD_EXPECTED", &stage.digest)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        cmd.spawn().map_err(|e| format!("启动更新脚本失败：{e}"))?;
        Ok(())
    });
    if result.is_err() {
        let _ = std::fs::remove_file(next);
    }
    result
}

pub fn update_stage_dir() -> PathBuf {
    crate::config::default_data_dir().join("updates")
}

// ---------------------------------------------------------------------------
// Panic Hook：崩溃写入 `%APPDATA%\JavDBDesktop\crash_YYYYMMDD_HHMMSS.log`
// ---------------------------------------------------------------------------

pub fn prune_old_logs(max_files: usize) -> usize {
    let dir = crate::config::default_data_dir().join("logs");
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return 0;
    };
    let mut files: Vec<std::path::PathBuf> = rd
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.extension().map(|x| x == "log").unwrap_or(false))
        .collect();
    files.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    let mut removed = 0;
    while files.len() > max_files {
        if let Some(f) = files.first().cloned() {
            if std::fs::remove_file(&f).is_ok() {
                removed += 1;
            }
            files.remove(0);
        } else {
            break;
        }
    }
    removed
}

/// 启动时清理上次升级留下的 .bak 备份与过期 staged 目录（只保留最近 2 个版本目录）。
pub fn cleanup_after_startup() {
    prune_old_logs(20);
    if let Ok(cur) = std::env::current_exe() {
        let bak = cur.with_extension("exe.bak");
        // 若当前版本启动成功，延迟 5 秒删除旧备份（确保启动稳定）
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(5));
            let _ = std::fs::remove_file(&bak);
        });
    }
    let root = update_stage_dir();
    if let Ok(rd) = std::fs::read_dir(&root) {
        let mut dirs: Vec<std::path::PathBuf> = rd
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
        while dirs.len() > 2 {
            if let Some(d) = dirs.first().cloned() {
                let _ = std::fs::remove_dir_all(&d);
                dirs.remove(0);
            } else {
                break;
            }
        }
    }
}

pub fn install_crash_hook() {
    std::panic::set_hook(Box::new(|info| {
        let dir = crate::config::default_data_dir().join("logs");
        let _ = std::fs::create_dir_all(&dir);
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let path = dir.join(format!("crash_{ts}_{}.log", std::process::id()));
        let bt = std::backtrace::Backtrace::force_capture();
        let mut body = format!(
            "JavDB Desktop v{} panic\nunix_ts={ts}\nthread={:?}\ninfo={info}\n\nbacktrace:\n{bt}\n",
            env!("CARGO_PKG_VERSION"),
            std::thread::current().name().unwrap_or("<unnamed>")
        );
        // 崩溃日志脱敏：避免 panic 消息带出本地绝对用户名
        if let Some(up) = std::env::var_os("USERPROFILE").map(std::path::PathBuf::from) {
            body = body.replace(&up.to_string_lossy().to_string(), "%USERPROFILE%");
        }
        let _ = std::fs::write(&path, body);
        prune_old_logs(20);
        eprintln!("Crash log saved to {}", path.display());
    }));
}

/// 一键生成脱敏诊断包（zip 内含环境信息、配置摘要[去除所有密钥]、最近崩溃日志尾部）
pub fn export_diagnostic_bundle(extra_status: &str) -> Result<std::path::PathBuf, String> {
    let dir = crate::config::default_data_dir();
    build_diagnostic_zip_in(&dir, extra_status)
}

fn build_diagnostic_zip_in(
    dir: &std::path::Path,
    extra_status: &str,
) -> Result<std::path::PathBuf, String> {
    let out_dir = dir.join("diagnostics");
    std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let zip_path = out_dir.join(format!("javdb_diag_{ts}.zip"));

    // 读取 config.json 后强制脱敏（连同密文一并清空）
    let raw_cfg = std::fs::read_to_string(dir.join("config.json")).unwrap_or_default();
    let mut safe_cfg_val: serde_json::Value = serde_json::from_str(&raw_cfg)
        .map_err(|e| format!("配置文件损坏，拒绝生成可能不完整的诊断包：{e}"))?;
    if !safe_cfg_val.is_object() {
        return Err("配置文件不是 JSON 对象".into());
    }
    for k in [
        "cookie_enc",
        "proxy",
        "update_default_manifest",
        "backup_ssh_target",
        "backup_ssh_remote_dir",
        "image_dir",
    ] {
        if let Some(obj) = safe_cfg_val.as_object_mut() {
            obj.insert(k.into(), "（已脱敏隐藏）".into());
        }
    }
    if let Some(aa) = safe_cfg_val
        .get_mut("app_auth")
        .and_then(|x| x.as_object_mut())
    {
        for k in ["password_enc", "jwt_enc", "username", "email"] {
            aa.insert(k.into(), "（已脱敏隐藏）".into());
        }
    }
    if let Some(dl) = safe_cfg_val
        .get_mut("download")
        .and_then(|x| x.as_object_mut())
    {
        for k in [
            "qb_password_enc",
            "aria2_token_enc",
            "qb_username",
            "qb_url",
            "aria2_url",
            "aria2_dir",
            "qb_save_path",
        ] {
            dl.insert(k.into(), "（已脱敏隐藏）".into());
        }
    }
    if let Some(sub) = safe_cfg_val.get_mut("subs").and_then(|x| x.as_object_mut()) {
        for key in [
            "offline_115_cookie_enc",
            "backup_urls",
            "poll_interval_minutes",
        ] {
            if sub.get(key).is_some() {
                sub.insert(key.into(), "（已脱敏隐藏）".into());
            }
        }
    }
    if let Some(wd) = safe_cfg_val
        .get_mut("webdav")
        .and_then(|x| x.as_object_mut())
    {
        for k in ["password_enc", "username", "base_url", "remote_dir"] {
            wd.insert(k.into(), "（已脱敏隐藏）".into());
        }
    }
    if let Some(tun) = safe_cfg_val
        .get_mut("tunnel")
        .and_then(|x| x.as_object_mut())
    {
        for key in ["key_path", "host", "user", "known_hosts_path"] {
            if tun.get(key).is_some() {
                tun.insert(key.into(), "（已隐藏路径）".into());
            }
        }
    }
    let cfg_clean = serde_json::to_string_pretty(&safe_cfg_val).unwrap_or_default();

    let (reqs, errs_429, cd) = crate::net_guard::stats();
    let info_txt = format!(
        "JavDB Desktop 诊断信息\r\nversion = {}\r\nos = {} (x86_64)\r\nexepath = {}\r\nnetguard_requests = {reqs}, rate_limited_429 = {errs_429}, cooldown_remaining = {cd:?}\r\n\r\n=== 运行状态 ===\r\n{extra_status}\r\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default().replace(&std::env::var("USERPROFILE").unwrap_or_default(), "%USERPROFILE%"),
    );

    // 收集最近 3 个崩溃日志（内容同样脱敏）
    let mut crash_files: Vec<(String, String)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir.join("logs")) {
        let mut ps: Vec<std::path::PathBuf> = rd
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| p.extension().map(|x| x == "log").unwrap_or(false))
            .collect();
        ps.sort_by_key(|p| std::cmp::Reverse(std::fs::metadata(p).and_then(|m| m.modified()).ok()));
        let home = std::env::var("USERPROFILE").unwrap_or_default();
        for p in ps.into_iter().take(3) {
            if let Ok(t) = std::fs::read_to_string(&p) {
                let clean = t.replace(&home, "%USERPROFILE%");
                crash_files.push((
                    p.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string(),
                    clean
                        .chars()
                        .skip(t.chars().count().saturating_sub(6000))
                        .take(6000)
                        .collect(),
                ));
            }
        }
    }

    // 用纯 Rust 构造未压缩 ZIP（store 模式，零外部依赖，保证 PowerShell 被限制时也可用）
    let entries: Vec<(String, Vec<u8>)> = {
        let mut v = vec![
            ("system_info.txt".to_string(), info_txt.into_bytes()),
            ("config_sanitized.json".to_string(), cfg_clean.into_bytes()),
            (
                "version.txt".to_string(),
                format!("JavDB Desktop v{}\n", env!("CARGO_PKG_VERSION")).into_bytes(),
            ),
        ];
        for (n, c) in crash_files {
            v.push((format!("logs/{n}"), c.into_bytes()));
        }
        v
    };
    write_store_zip(&zip_path, &entries)?;
    Ok(zip_path)
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn write_store_zip(dest: &std::path::Path, entries: &[(String, Vec<u8>)]) -> Result<(), String> {
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, data) in entries {
        let name_bytes = name.as_bytes();
        let offset = out.len() as u32;
        let crc = crc32(data);
        // local header
        out.extend_from_slice(&0x04034b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&(0x0800u16).to_le_bytes()); // UTF-8 filename
        out.extend_from_slice(&0u16.to_le_bytes()); // method store
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);
        // central dir
        central.extend_from_slice(&0x02014b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&(0x0800u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x06054b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    std::fs::write(dest, &out).map_err(|e| format!("写入诊断包失败：{e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_compare() {
        assert!(version_gt("0.4.0", "0.3.0"));
        assert!(version_gt("v0.4.1", "0.4.0"));
        assert!(version_gt("1.0.0", "0.99.9"));
        assert!(!version_gt("0.4.0", "0.4.0"));
        assert!(!version_gt("0.3.9", "0.4.0"));
        for installed in ["1.0.0", "1.0.1", "1.1.0", "1.1.1"] {
            assert!(!version_gt("1.0.0", installed));
            assert!(version_gt("1.1.2", installed));
        }
    }

    #[test]
    fn release_redirects_can_use_https_asset_queries() {
        assert!(validate_update_url(crate::config::GITHUB_UPDATE_MANIFEST).is_ok());
        assert!(
            validate_update_url("https://release-assets.githubusercontent.com/file?key=1&v=2")
                .is_ok()
        );
        assert!(validate_update_url("http://github.com/releases/download/file").is_err());
        assert!(validate_update_url("https://user:pass@example.org/pkg.zip").is_err());
    }

    #[test]
    fn manifest_parse_and_sha() {
        let j = r#"{"version":"0.4.1","url":"https://x/y.zip","sha256":"ABCDABCDABCDABCDABCDABCDABCDABCDABCDABCDABCDABCDABCDABCDABCDABCD","notes":"hi"}"#;
        let m = parse_manifest(j).unwrap();
        assert_eq!(m.version, "0.4.1");
        assert!(m.notes.is_empty(), "不展示 V1 未签名的更新说明");
        assert!(hex_decode("签名").is_err());
        assert!(parse_manifest(&j.replace("0.4.1", "../4")).is_err());
        assert!(parse_manifest(&j.replace("ABCD", "abcd!")).is_err());
        assert!(parse_manifest(&j.replace("https://x", "https://name:pwd@x")).is_err());
        assert_eq!(sha256_hex(b"abc").len(), 64);
        assert!(parse_manifest("{}").is_err());
        // 空签名默认拒绝（强制验签）
        assert!(parse_manifest_with_key(j, UPDATE_PUBLIC_KEY_HEX, false).is_err());
        assert!(parse_manifest_with_key(j, UPDATE_PUBLIC_KEY_HEX, true).is_ok());
        // 伪造签名拒绝
        let fake = format!(
            r#"{{"version":"0.4.1","url":"https://x/y.zip","sha256":"ABCD","sig":"{}"}}"#,
            "00".repeat(64)
        );
        assert!(parse_manifest_with_key(&fake, UPDATE_PUBLIC_KEY_HEX, false).is_err());
    }

    #[test]
    fn valid_signature_accepted_tamper_rejected() {
        use ed25519_dalek::{Signer, SigningKey};
        let sk = SigningKey::from_bytes(&[7u8; 32]);
        let pk_hex = hex_lower_bytes(&sk.verifying_key().to_bytes());
        let digest = "abcd1234".repeat(8);
        let msg = canonical_manifest_message("0.5.1", "https://x/pkg.zip", &digest);
        let sig = sk.sign(&msg).to_bytes();
        let sig_hex = hex_lower_bytes(&sig);
        let m = format!(
            r#"{{"version":"0.5.1","url":"https://x/pkg.zip","sha256":"{digest}","sig":"{sig_hex}"}}"#
        );
        assert!(parse_manifest_with_key(&m, &pk_hex, false).is_ok());
        // 改一个字节即被拒绝
        let tampered = m.replace("pkg.zip", "evil.zip");
        assert!(parse_manifest_with_key(&tampered, &pk_hex, false).is_err());
        let notes = "版本说明\nUnicode ✅";
        let signature = sk.sign(&canonical_manifest_message_v2(
            "0.5.1",
            "https://x/pkg.zip",
            &digest,
            notes,
        ));
        let mut v: serde_json::Value = serde_json::from_str(&m).unwrap();
        v["notes"] = notes.into();
        v["sig_v2"] = hex_lower_bytes(&signature.to_bytes()).into();
        // Python 发布脚本使用同一测试种子和 Unicode 清单生成的互操作向量。
        assert_eq!(v["sig_v2"], "165bab2f695e3d8d6d042d62eee8ea57b8035379ef334f62e9c9477921136d836935fbb5731ac55f426ffd44c9cc94d899477e54be4ca9ddb0af5a864cb3c508");
        assert_eq!(
            parse_manifest_with_key(&v.to_string(), &pk_hex, false)
                .unwrap()
                .notes,
            notes
        );
        v["notes"] = "changed".into();
        assert!(parse_manifest_with_key(&v.to_string(), &pk_hex, false).is_err());
        v.as_object_mut().unwrap().remove("sig_v2");
        assert_eq!(
            parse_manifest_with_key(&v.to_string(), &pk_hex, false)
                .unwrap()
                .notes,
            ""
        );
        v["sig"] = "中文".repeat(32).into();
        assert!(parse_manifest_with_key(&v.to_string(), &pk_hex, false).is_err());
    }

    #[test]
    fn diagnostic_zip_is_valid_and_sanitized() {
        let base = std::env::temp_dir().join(format!("javdb_diag_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        // build with a temporary data_dir via APPDATA override in a spawned process? Instead test write_store_zip directly:
        let entries = vec![
            ("system_info.txt".to_string(), b"version = 1.0.0".to_vec()),
            (
                "config_sanitized.json".to_string(),
                b"{\"cookie_enc\":\"redacted\"}".to_vec(),
            ),
        ];
        std::fs::create_dir_all(&base).unwrap();
        let zip_path = base.join("test.zip");
        write_store_zip(&zip_path, &entries).unwrap();
        assert!(zip_path.exists());
        // verify CRC32 known vector for "123456789" == 0xCBF43926
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        // extract with system tar.exe to verify archive structure valid
        let out_dir = base.join("out");
        std::fs::create_dir_all(&out_dir).unwrap();
        let o = std::process::Command::new("tar.exe")
            .arg("-xf")
            .arg(&zip_path)
            .arg("-C")
            .arg(&out_dir)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "tar extract failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        assert_eq!(
            std::fs::read_to_string(out_dir.join("system_info.txt")).unwrap(),
            "version = 1.0.0"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn export_diagnostic_bundle_redacts_real_config_and_includes_logs() {
        let dir = std::env::temp_dir().join(format!("javdb_real_diag_test_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("logs")).unwrap();
        std::fs::write(dir.join("config.json"), r#"{"base_url":"https://javdb.com","cookie_enc":"dpapi:SECRET_COOKIE_HEX","app_auth":{"jwt_enc":"dpapi:SECRET_JWT","username":"myuser"},"proxy":"http://127.0.0.1:7890"}"#).unwrap();
        std::fs::write(
            dir.join("logs/crash_test.log"),
            "panic at C:\\Users\\alice\\foo.rs:42",
        )
        .unwrap();
        let zip_path = build_diagnostic_zip_in(&dir, "unit test status").unwrap();
        assert!(zip_path.exists());
        let out_dir = dir.join("unzip");
        std::fs::create_dir_all(&out_dir).unwrap();
        let st = std::process::Command::new("tar.exe")
            .arg("-xf")
            .arg(&zip_path)
            .arg("-C")
            .arg(&out_dir)
            .output()
            .unwrap();
        assert!(st.status.success());
        let cfg_txt = std::fs::read_to_string(out_dir.join("config_sanitized.json")).unwrap();
        assert!(!cfg_txt.contains("SECRET_COOKIE_HEX"));
        assert!(!cfg_txt.contains("SECRET_JWT"));
        assert!(!cfg_txt.contains("myuser"));
        assert!(cfg_txt.contains("https://javdb.com"));
        assert!(cfg_txt.contains("（已脱敏隐藏）"));
        assert!(!cfg_txt.contains("127.0.0.1:7890"));
        let info = std::fs::read_to_string(out_dir.join("system_info.txt")).unwrap();
        assert!(info.contains("unit test status"));
        let log_entries: Vec<_> = std::fs::read_dir(out_dir.join("logs")).unwrap().collect();
        assert_eq!(log_entries.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn signed_upgrade_stages_only_newer_packages_and_preserves_user_data() {
        use ed25519_dalek::{Signer, SigningKey};
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let dir = std::env::temp_dir().join(crate::device_store::random_uuid_v4());
        std::fs::create_dir(&dir).unwrap();
        let library = dir.join("library.json");
        let data = br#"{"favorites":[{"id":"demo"}],"ratings":[{"movie_id":"demo","stars":4}]}"#;
        std::fs::write(&library, data).unwrap();
        let root = dir.join("updates");
        let package = dir.join("fixture.zip");
        let payload = b"sample-v1.1.2";
        write_store_zip(&package, &[("javdb-desktop.exe".into(), payload.to_vec())]).unwrap();
        let bytes = std::fs::read(&package).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let sk = SigningKey::from_bytes(&[7u8; 32]);
        let pk = hex_lower_bytes(&sk.verifying_key().to_bytes());
        let url = format!("http://{}/pkg.zip", listener.local_addr().unwrap());
        let sha256 = sha256_hex(&bytes);
        let sign = |msg: &[u8]| hex_lower_bytes(&sk.sign(msg).to_bytes());
        let info = UpdateInfo {
            version: "1.1.2".into(),
            sig: sign(&canonical_manifest_message("1.1.2", &url, &sha256)),
            sig_v2: Some(sign(&canonical_manifest_message_v2(
                "1.1.2", &url, &sha256, "",
            ))),
            notes: String::new(),
            url,
            sha256,
        };
        for current in ["1.1.2", "1.2.0"] {
            assert!(stage_update_in(&info, "", &pk, current, &root)
                .unwrap_err()
                .contains("不高于"));
            assert!(!root.exists());
        }
        let server = std::thread::spawn(move || {
            for body in [b"wrong archive".as_slice(), &bytes, &bytes] {
                let (mut socket, _) = listener.accept().unwrap();
                let mut req = [0; 2048];
                assert!(socket.read(&mut req).unwrap() > 0);
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                socket.write_all(body).unwrap();
            }
        });
        assert!(stage_update_in(&info, "", &pk, "1.0.0", &root)
            .unwrap_err()
            .contains("SHA-256"));
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        for current in ["1.0.0", "1.1.1"] {
            let staged = stage_update_in(&info, "", &pk, current, &root).unwrap();
            staged.verify().unwrap();
            assert_eq!(std::fs::read(staged.path()).unwrap(), payload);
        }
        server.join().unwrap();
        assert_eq!(std::fs::read(&library).unwrap(), data);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn limited_download_never_replaces_good_package_on_failure() {
        let root =
            std::env::temp_dir().join(format!("upd-{}", crate::device_store::random_uuid_v4()));
        let dest = root.join("archive.zip");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(&dest, b"previous").unwrap();
        let digest = sha256_hex(b"new");
        for bytes in [b"bad".as_slice(), b"more", b""] {
            assert!(store_package(bytes, &dest, Some(&digest), 3).is_err());
            assert_eq!(std::fs::read(&dest).unwrap(), b"previous");
            assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        }
        store_package(&b"new"[..], &dest, Some(&digest), 3).unwrap();
        let staged = StagedUpdate {
            executable: dest.clone(),
            digest,
        };
        staged.verify().unwrap();
        std::fs::write(&dest, b"changed").unwrap();
        assert!(staged.verify().is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn zip_requires_exactly_one_root_executable_and_matching_package() {
        let root =
            std::env::temp_dir().join(format!("upd-{}", crate::device_store::random_uuid_v4()));
        std::fs::create_dir(&root).unwrap();
        let zip = root.join("package.zip");
        let out = root.join("unpack");
        let entry = ("javdb-desktop.exe".to_string(), b"sample".to_vec());
        write_store_zip(&zip, &[entry.clone(), entry.clone()]).unwrap();
        assert!(extract_exe_from_zip(&zip, &out).is_err());
        write_store_zip(
            &zip,
            &[("nested/javdb-desktop.exe".into(), b"sample".to_vec())],
        )
        .unwrap();
        assert!(extract_exe_from_zip(&zip, &out).is_err());
        write_store_zip(&zip, &[entry]).unwrap();
        assert!(extract_checked(&zip, &out, Some(&"0".repeat(64))).is_err());
        assert!(!out.join("javdb-desktop.exe").exists());
        let digest = file_digest(&zip).unwrap();
        let exe = extract_checked(&zip, &out, Some(&digest)).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"sample");
        assert!(extract_checked(&zip, &out, Some(&digest)).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn replace_rechecks_hash_and_retains_old_binary_with_special_paths() {
        let root = std::env::temp_dir().join(format!(
            "更新 ' & 100% {}",
            crate::device_store::random_uuid_v4()
        ));
        std::fs::create_dir(&root).unwrap();
        let current = root.join("旧文件 & %PATH% !.bin");
        let next = root.join("new ' file.bin");
        let backup = root.join("roll.bak");
        std::fs::write(&current, b"old").unwrap();
        std::fs::write(&next, b"new").unwrap();
        let run = |digest: &str| {
            let mut cmd = std::process::Command::new("powershell.exe");
            cmd.args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                replace_script(),
            ])
            .env("JAVDB_UPD_CURRENT", &current)
            .env("JAVDB_UPD_BACKUP", &backup)
            .env("JAVDB_UPD_NEXT", &next)
            .env("JAVDB_UPD_EXPECTED", digest);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            cmd.output().unwrap()
        };
        assert!(!run(&sha256_hex(b"tampered")).status.success());
        assert_eq!(std::fs::read(&current).unwrap(), b"old");
        assert!(!backup.exists());
        let actual = run(&sha256_hex(b"new"));
        assert!(
            actual.status.success(),
            "{}",
            String::from_utf8_lossy(&actual.stderr)
        );
        assert_eq!(std::fs::read(&current).unwrap(), b"new");
        assert_eq!(std::fs::read(&backup).unwrap(), b"old");
        assert!(!next.exists());
        assert!(!apply_script().contains("旧文件"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn powershell_expand_archive_reads_env_paths_with_quotes_percent_ampersand() {
        let base = std::env::temp_dir()
            .join(format!("javdb_upd_ps_test_{}", std::process::id()))
            .join("dir's 100% & sub");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let zip_path = base.join("it's a 'quote' 100% & pkg.zip");
        let out_dir = base.join("out's 50% & folder");
        write_store_zip(
            &zip_path,
            &[("javdb-desktop.exe".to_string(), b"FAKE_EXE_BYTES".to_vec())],
        )
        .unwrap();

        let mut cmd = std::process::Command::new("powershell.exe");
        cmd.arg("-NoProfile")
            .arg("-NonInteractive")
            .arg("-Command")
            .arg(expand_archive_ps_command())
            .env("JAVDB_UPD_ZIP", &zip_path)
            .env("JAVDB_UPD_OUT", &out_dir);
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let out = cmd.output().expect("run powershell");
        assert!(
            out.status.success(),
            "Expand-Archive failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let extracted = std::fs::read(out_dir.join("javdb-desktop.exe")).unwrap();
        assert_eq!(extracted, b"FAKE_EXE_BYTES");
        let _ = std::fs::remove_dir_all(
            std::env::temp_dir().join(format!("javdb_upd_ps_test_{}", std::process::id())),
        );
    }

    fn hex_lower_bytes(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }
}
