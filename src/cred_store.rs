//! Windows Credential Manager (Generic credentials) storage for secrets.
//!
//! Values larger than a single safe CredentialBlob payload are stored in
//! chunks (`<target>#0`, `<target>#1`, ...) with a small metadata record at
//! `<target>`, transparently to callers. Secret values are never logged or
//! included in error messages.

pub const KEY_COOKIE: &str = "cookie";
pub const KEY_APP_JWT: &str = "app_jwt";
pub const KEY_WEBDAV_PASSWORD: &str = "webdav_password";

/// Fixed target prefix for global secrets and namespace root for profiles.
pub fn target_name(key: &str) -> String {
    format!("JavDBDesktop/{}", key)
}

/// Key (pass to [`target_name`]) for a profile-specific cookie.
pub fn profile_cookie_key(profile_id: &str) -> String {
    format!("profile_cookie:{}", profile_id)
}

/// Key (pass to [`target_name`]) for a profile-specific JWT.
pub fn profile_jwt_key(profile_id: &str) -> String {
    format!("profile_jwt:{}", profile_id)
}

pub fn set_secret(target: &str, value: &str) -> Result<(), String> {
    // Windows Vault 服务在并发写同一保险库时存在一致性抖动；进程内串行化凭据读写以保持稳定。
    let _g = op_lock().lock().unwrap_or_else(|e| e.into_inner());
    imp::set_secret(target, value)
}

pub fn get_secret(target: &str) -> Result<Option<String>, String> {
    let _g = op_lock().lock().unwrap_or_else(|e| e.into_inner());
    imp::get_secret(target)
}

pub fn delete_secret(target: &str) -> Result<(), String> {
    let _g = op_lock().lock().unwrap_or_else(|e| e.into_inner());
    imp::delete_secret(target)
}

fn op_lock() -> &'static std::sync::Mutex<()> {
    static L: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    L.get_or_init(|| std::sync::Mutex::new(()))
}

/// 测试专用：让跨模块的 WCM 测试也串行执行（与上面的运行时 op_lock 是不同的互斥锁，不会自死锁）。
#[cfg(test)]
pub(crate) fn test_serial_guard() -> std::sync::MutexGuard<'static, ()> {
    static TEST_L: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    TEST_L
        .get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

pub fn is_supported() -> bool {
    imp::is_supported()
}

/// Persist global config secrets. Empty fields delete only their corresponding
/// global entry; profile-specific entries are never touched.
pub fn store_config_secrets(
    cookie: &str,
    app_jwt: &str,
    webdav_password: &str,
) -> Result<(), String> {
    set_secret(&target_name(KEY_COOKIE), cookie)?;
    set_secret(&target_name(KEY_APP_JWT), app_jwt)?;
    set_secret(&target_name(KEY_WEBDAV_PASSWORD), webdav_password)?;
    Ok(())
}

pub fn load_cookie() -> Option<String> {
    get_secret(&target_name(KEY_COOKIE)).ok().flatten()
}

pub fn load_app_jwt() -> Option<String> {
    get_secret(&target_name(KEY_APP_JWT)).ok().flatten()
}

pub fn save_cookie(cookie: &str) -> Result<(), String> {
    set_secret(&target_name(KEY_COOKIE), cookie)
}

pub fn save_app_jwt(jwt: &str) -> Result<(), String> {
    set_secret(&target_name(KEY_APP_JWT), jwt)
}

/// Remove only the global cookie / app_jwt / webdav_password entries.
/// Profile-specific credentials are left intact. Never panics or logs secrets.
pub fn clear_all_global_secrets() {
    let _ = delete_secret(&target_name(KEY_COOKIE));
    let _ = delete_secret(&target_name(KEY_APP_JWT));
    let _ = delete_secret(&target_name(KEY_WEBDAV_PASSWORD));
}

#[cfg(target_os = "windows")]
mod imp {
    use std::ffi::c_void;
    use std::ptr;

    use windows_sys::Win32::Foundation::{GetLastError, ERROR_NOT_FOUND};
    use windows_sys::Win32::Security::Credentials::{
        CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
        CRED_TYPE_GENERIC,
    };

    /// Stay comfortably below CRED_MAX_CREDENTIAL_BLOB_SIZE (2560 bytes).
    const MAX_SINGLE_BYTES: usize = 2000;
    const MAX_CHUNK_BYTES: usize = 2000;
    const CHUNK_U16_UNITS: usize = MAX_CHUNK_BYTES / 2;
    const MAX_CHUNKS: usize = 512;

    /// Odd-length ASCII prefix: cannot collide with a raw UTF-16LE blob
    /// (which always has an even byte length).
    const CHUNK_MAGIC: &[u8] = b"JDBCCHUNK1:";

    struct CredGuard(*mut CREDENTIALW);

    impl Drop for CredGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CredFree(self.0 as *const c_void) };
            }
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn u16s_to_le_bytes(units: &[u16]) -> Vec<u8> {
        let mut out = Vec::with_capacity(units.len() * 2);
        for &u in units {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out
    }

    fn le_bytes_to_u16s(bytes: &[u8], target: &str) -> Result<Vec<u16>, String> {
        if bytes.len() % 2 != 0 {
            return Err(format!(
                "credential blob has invalid byte length for target '{}'",
                target
            ));
        }
        Ok(bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect())
    }

    fn read_raw(target: &str) -> Result<Option<Vec<u8>>, String> {
        let wide = to_wide(target);
        let mut cred_ptr: *mut CREDENTIALW = ptr::null_mut();
        let ok = unsafe { CredReadW(wide.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred_ptr) };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            if err == ERROR_NOT_FOUND {
                return Ok(None);
            }
            return Err(format!(
                "CredReadW failed for target '{}': Win32 error {}",
                target, err
            ));
        }
        if cred_ptr.is_null() {
            return Err(format!(
                "CredReadW returned null credential for target '{}'",
                target
            ));
        }
        let guard = CredGuard(cred_ptr);
        let cred = unsafe { &*guard.0 };
        if cred.CredentialBlobSize == 0 || cred.CredentialBlob.is_null() {
            return Ok(Some(Vec::new()));
        }
        let size = cred.CredentialBlobSize as usize;
        let bytes =
            unsafe { std::slice::from_raw_parts(cred.CredentialBlob as *const u8, size).to_vec() };
        Ok(Some(bytes))
    }

    pub(super) fn write_raw(target: &str, bytes: &[u8]) -> Result<(), String> {
        let mut wide = to_wide(target);
        let mut blob = bytes.to_vec();
        let mut cred: CREDENTIALW = unsafe { std::mem::zeroed() };
        cred.Type = CRED_TYPE_GENERIC;
        cred.TargetName = wide.as_mut_ptr();
        cred.CredentialBlobSize = blob.len() as u32;
        cred.CredentialBlob = if blob.is_empty() {
            ptr::null_mut()
        } else {
            blob.as_mut_ptr()
        };
        cred.Persist = CRED_PERSIST_LOCAL_MACHINE;

        let ok = unsafe { CredWriteW(&cred, 0) };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            return Err(format!(
                "CredWriteW failed for target '{}': Win32 error {}",
                target, err
            ));
        }
        Ok(())
    }

    pub(super) fn delete_raw(target: &str) -> Result<(), String> {
        let wide = to_wide(target);
        let ok = unsafe { CredDeleteW(wide.as_ptr(), CRED_TYPE_GENERIC, 0) };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            if err == ERROR_NOT_FOUND {
                return Ok(());
            }
            return Err(format!(
                "CredDeleteW failed for target '{}': Win32 error {}",
                target, err
            ));
        }
        Ok(())
    }

    fn chunk_target(target: &str, index: usize) -> String {
        format!("{}#{}", target, index)
    }

    fn metadata_for(count: usize) -> Vec<u8> {
        let mut m = CHUNK_MAGIC.to_vec();
        m.extend_from_slice(count.to_string().as_bytes());
        m
    }

    fn parse_metadata(raw: &[u8]) -> Option<Result<usize, String>> {
        if !raw.starts_with(CHUNK_MAGIC) {
            return None;
        }
        let digits = &raw[CHUNK_MAGIC.len()..];
        if digits.is_empty() || !digits.iter().all(|b| b.is_ascii_digit()) {
            return Some(Err("invalid chunk metadata digits".to_string()));
        }
        let text = match std::str::from_utf8(digits) {
            Ok(s) => s,
            Err(_) => return Some(Err("invalid chunk metadata utf8".to_string())),
        };
        match text.parse::<usize>() {
            Ok(n) if n <= MAX_CHUNKS => Some(Ok(n)),
            _ => Some(Err("chunk count out of range".to_string())),
        }
    }

    fn existing_chunk_count(target: &str) -> usize {
        match read_raw(target) {
            Ok(Some(raw)) => match parse_metadata(&raw) {
                Some(Ok(n)) => n,
                _ => 0,
            },
            _ => 0,
        }
    }

    pub fn set_secret(target: &str, value: &str) -> Result<(), String> {
        if value.is_empty() {
            return delete_secret(target);
        }

        let units: Vec<u16> = value.encode_utf16().collect();
        let byte_len = units.len() * 2;
        let old_chunks = existing_chunk_count(target);

        if byte_len <= MAX_SINGLE_BYTES {
            write_raw(target, &u16s_to_le_bytes(&units))?;
            // Remove any chunks left from a previous chunked value.
            for i in 0..old_chunks {
                let _ = delete_raw(&chunk_target(target, i));
            }
            return Ok(());
        }

        let count = (units.len() + CHUNK_U16_UNITS - 1) / CHUNK_U16_UNITS;
        if count > MAX_CHUNKS {
            return Err(format!(
                "value too large to store in Credential Manager for target '{}' ({} chunks max {})",
                target, count, MAX_CHUNKS
            ));
        }

        // Write all chunks before publishing the metadata pointer so readers
        // never observe a half-written value.
        for (i, part) in units.chunks(CHUNK_U16_UNITS).enumerate() {
            write_raw(&chunk_target(target, i), &u16s_to_le_bytes(part))?;
        }
        write_raw(target, &metadata_for(count))?;

        // Clean up surplus chunks from a previously larger value, plus a few
        // orphaned slots beyond the recorded count (bounded).
        let cleanup_end = old_chunks.max(count + 16).min(MAX_CHUNKS);
        for i in count..cleanup_end {
            let ct = chunk_target(target, i);
            if i < old_chunks {
                let _ = delete_raw(&ct);
            } else {
                // Stop probing once consecutive orphan slots are absent.
                if read_raw(&ct).ok().flatten().is_none() {
                    let _ = delete_raw(&ct);
                    break;
                }
                let _ = delete_raw(&ct);
            }
        }
        Ok(())
    }

    pub fn get_secret(target: &str) -> Result<Option<String>, String> {
        let raw = match read_raw(target)? {
            Some(r) => r,
            None => return Ok(None),
        };

        let bytes = if let Some(parsed) = parse_metadata(&raw) {
            let count = parsed.map_err(|e| format!("corrupt metadata for '{}': {}", target, e))?;
            if count == 0 {
                return Ok(Some(String::new()));
            }
            let mut all = Vec::new();
            for i in 0..count {
                let ct = chunk_target(target, i);
                let mut part_opt = read_raw(&ct)?;
                // Vault 服务偶发短暂未同步可见性：短延时重读最多 3 次
                for _ in 0..3 {
                    if part_opt.is_some() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    part_opt = read_raw(&ct)?;
                }
                match part_opt {
                    Some(part) => all.extend_from_slice(&part),
                    None => {
                        return Err(format!(
                            "missing credential chunk {} for target '{}'",
                            i, target
                        ))
                    }
                }
            }
            all
        } else {
            raw
        };

        let units = le_bytes_to_u16s(&bytes, target)?;
        String::from_utf16(&units).map(Some).map_err(|_| {
            format!(
                "credential value is not valid UTF-16 for target '{}'",
                target
            )
        })
    }

    pub fn delete_secret(target: &str) -> Result<(), String> {
        let old_chunks = existing_chunk_count(target);
        delete_raw(target)?;
        for i in 0..old_chunks {
            let _ = delete_raw(&chunk_target(target, i));
        }
        // Also clean any unreferenced chunk slots left by an interrupted write.
        for i in old_chunks..MAX_CHUNKS.min(old_chunks + 32) {
            let ct = chunk_target(target, i);
            match read_raw(&ct) {
                Ok(Some(_)) => {
                    let _ = delete_raw(&ct);
                }
                _ => break,
            }
        }
        Ok(())
    }

    pub fn is_supported() -> bool {
        true
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    pub fn set_secret(_target: &str, _value: &str) -> Result<(), String> {
        Err("Windows Credential Manager is not available on this platform".to_string())
    }

    pub fn get_secret(_target: &str) -> Result<Option<String>, String> {
        Ok(None)
    }

    pub fn delete_secret(_target: &str) -> Result<(), String> {
        Ok(())
    }

    pub fn is_supported() -> bool {
        false
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn test_prefix() -> String {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("JavDBDesktop-Test-{}-{}/", std::process::id(), nanos)
    }

    struct Cleanup {
        targets: Vec<String>,
    }

    impl Cleanup {
        fn new() -> Self {
            Self {
                targets: Vec::new(),
            }
        }
        fn track(&mut self, t: String) -> String {
            self.targets.push(t.clone());
            t
        }
    }

    impl Drop for Cleanup {
        fn drop(&mut self) {
            for t in &self.targets {
                let _ = delete_secret(t);
            }
        }
    }

    #[test]
    fn small_unicode_and_emoji_roundtrip() {
        let _tg = super::test_serial_guard();
        assert!(is_supported());
        let prefix = test_prefix();
        let mut cleanup = Cleanup::new();
        let target = cleanup.track(format!("{}unicode", prefix));

        let value = "会话Cookie=中文测试; emoji=🍣🎉🚀; token=abc123";
        assert!(set_secret(&target, value).is_ok());
        assert_eq!(get_secret(&target).unwrap().as_deref(), Some(value));

        delete_secret(&target).unwrap();
        assert_eq!(get_secret(&target).unwrap(), None);
    }

    #[test]
    fn large_chunked_8kb_and_16kb_roundtrip_and_boundaries() {
        let _tg = super::test_serial_guard();
        let prefix = test_prefix();
        let mut cleanup = Cleanup::new();
        let target = cleanup.track(format!("{}large", prefix));

        // > 2000 bytes and > 2560 bytes (default CRED_MAX_CREDENTIAL_BLOB_SIZE).
        // Exact 8000-byte ASCII string.
        let ascii_8000 = "c".repeat(8000);
        set_secret(&target, &ascii_8000).expect("8000-byte write must succeed");
        assert_eq!(
            get_secret(&target).unwrap().as_deref(),
            Some(ascii_8000.as_str())
        );

        let cookie_8k: String = std::iter::repeat("abcdef0123456789_中文🍣")
            .take(450)
            .collect();
        assert!(cookie_8k.len() > 8000);
        set_secret(&target, &cookie_8k).expect("8KB write must succeed via chunking");
        assert_eq!(
            get_secret(&target).unwrap().as_deref(),
            Some(cookie_8k.as_str())
        );

        // 16KB+ value.
        let cookie_16k: String = "xyz9876-中文Cookie-🎉".repeat(900);
        assert!(cookie_16k.len() > 16_000);
        set_secret(&target, &cookie_16k).expect("16KB write must succeed");
        assert_eq!(
            get_secret(&target).unwrap().as_deref(),
            Some(cookie_16k.as_str())
        );

        // Shrinking chunked value must remove surplus chunk blobs.
        let old_chunk_0 = format!("{}#0", target);
        assert!(get_secret(&old_chunk_0).unwrap().is_some());
        let medium = "b".repeat(2050); // still chunked, fewer chunks
        set_secret(&target, &medium).unwrap();
        assert_eq!(
            get_secret(&target).unwrap().as_deref(),
            Some(medium.as_str())
        );
        // Shrink to single-blob direct storage: chunks must be cleaned up.
        set_secret(&target, "short-value").unwrap();
        assert_eq!(get_secret(&target).unwrap().as_deref(), Some("short-value"));
        assert!(get_secret(&old_chunk_0).unwrap().is_none());
    }

    #[test]
    fn exact_boundary_overwrite_and_empty_delete() {
        let _tg = super::test_serial_guard();
        let prefix = test_prefix();
        let mut cleanup = Cleanup::new();
        let target = cleanup.track(format!("{}boundary", prefix));

        // Exactly 2000 UTF-16 bytes = 1000 BMP chars (single blob path).
        let exactly_2000 = "a".repeat(1000);
        set_secret(&target, &exactly_2000).unwrap();
        assert_eq!(
            get_secret(&target).unwrap().as_deref(),
            Some(exactly_2000.as_str())
        );

        // 1001 BMP chars -> 2002 bytes -> chunked path.
        let just_over = "好".repeat(1001);
        set_secret(&target, &just_over).unwrap();
        assert_eq!(
            get_secret(&target).unwrap().as_deref(),
            Some(just_over.as_str())
        );

        // Empty string acts as delete.
        set_secret(&target, "").unwrap();
        assert_eq!(get_secret(&target).unwrap(), None);
        assert!(get_secret(&format!("{}#0", target)).unwrap().is_none());
    }

    #[test]
    fn delete_is_idempotent_and_missing_returns_none() {
        let _tg = super::test_serial_guard();
        let prefix = test_prefix();
        let target = format!("{}missing", prefix);
        assert_eq!(get_secret(&target).unwrap(), None);
        assert!(delete_secret(&target).is_ok());
        assert!(delete_secret(&target).is_ok());
        set_secret(&target, "will-remove").unwrap();
        assert!(delete_secret(&target).is_ok());
        assert_eq!(get_secret(&target).unwrap(), None);
        assert!(delete_secret(&target).is_ok());
    }

    #[test]
    fn profile_keys_and_chunk_metadata_do_not_collide() {
        let _tg = super::test_serial_guard();
        let k1 = profile_cookie_key("alice");
        let k2 = profile_cookie_key("bob");
        let j1 = profile_jwt_key("alice");
        assert_eq!(k1, "profile_cookie:alice");
        assert_eq!(j1, "profile_jwt:alice");
        assert_ne!(k1, k2);
        assert_ne!(k1, KEY_COOKIE);
        assert_eq!(target_name(KEY_COOKIE), "JavDBDesktop/cookie");
        assert_eq!(target_name(&k1), "JavDBDesktop/profile_cookie:alice");

        // Verify two profile-like keys under the test namespace stay isolated.
        let prefix = test_prefix();
        let mut cleanup = Cleanup::new();
        let t1 = cleanup.track(format!("{}{}", prefix, k1));
        let t2 = cleanup.track(format!("{}{}", prefix, k2));
        set_secret(&t1, "cookie-one").unwrap();
        set_secret(&t2, "cookie-two-long-中文🍣".repeat(200).as_str()).unwrap();
        assert_eq!(get_secret(&t1).unwrap().as_deref(), Some("cookie-one"));
        assert_eq!(delete_secret(&t1), Ok(()));
        assert_eq!(get_secret(&t1).unwrap(), None);
        assert!(get_secret(&t2).unwrap().unwrap().starts_with("cookie-two"));
    }

    #[test]
    fn raw_write_over_2560_bytes_fails_while_chunked_succeeds() {
        let _tg = super::test_serial_guard();
        // Empirically confirm Windows Credential Manager rejects a single
        // CredentialBlob exceeding CRED_MAX_CREDENTIAL_BLOB_SIZE (2560).
        let prefix = test_prefix();
        let raw_target = format!("{}raw-oversize", prefix);
        let chunk_target_main = format!("{}chunked-oversize", prefix);
        let oversize = vec![b'a'; 2562];
        let raw_res = imp::write_raw(&raw_target, &oversize);
        let _ = imp::delete_raw(&raw_target);
        assert!(
            raw_res.is_err(),
            "expected raw 2562-byte blob write to fail"
        );

        // Through the public chunked API the same payload roundtrips fine.
        let text = String::from_utf8(oversize).unwrap();
        set_secret(&chunk_target_main, &text).unwrap();
        assert_eq!(
            get_secret(&chunk_target_main).unwrap().as_deref(),
            Some(text.as_str())
        );
        delete_secret(&chunk_target_main).unwrap();
    }
}
