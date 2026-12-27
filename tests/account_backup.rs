//! 本测试二进制独占临时配置目录和凭据命名空间，不读取当前用户的登录态。

use javdb_desktop::{cloud_backup, config, profiles::ProfileStore};
use std::{env, fs, path::PathBuf};

struct IsolatedData(PathBuf);

impl Drop for IsolatedData {
    fn drop(&mut self) {
        let mut profiles = ProfileStore::load();
        for p in profiles.profiles.clone() {
            let _ = profiles.remove(&p.id);
        }
        for key in ["cookie", "app_jwt", "app_password"] {
            config::delete_cred(key);
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn account_switch_and_real_restore_preserve_only_the_intended_credentials() {
    let id = format!(
        "javdb-isolated-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let root = env::temp_dir().join(&id);
    env::set_var("APPDATA", &root);
    env::set_var("JAVDB_CRED_NS", id);
    let _cleanup = IsolatedData(root);
    let mut store = ProfileStore::default();
    let cookie_only = store.save_current("cookie", "sid=alice", "", "").unwrap();
    let token_only = store
        .save_current("jwt", "", "sample.jwt.token", "")
        .unwrap();
    assert_ne!(cookie_only, token_only);
    let mut cfg = config::AppConfig::default();
    cfg.app_auth.set_password("unrelated-password").unwrap();
    cfg.app_auth.username = "previous".into();
    store.apply(&cookie_only, &mut cfg).unwrap();
    assert_eq!(cfg.cookie_plain(), "sid=alice");
    assert!(cfg.app_auth.jwt().is_empty());
    assert!(cfg.app_auth.password().is_empty() && cfg.app_auth.username.is_empty());
    store.apply(&token_only, &mut cfg).unwrap();
    assert!(cfg.cookie_plain().is_empty());
    assert_eq!(cfg.app_auth.jwt(), "sample.jwt.token");
    assert_eq!(ProfileStore::load().active_id, token_only);
    cfg.set_cookie_plain("sid=bob").unwrap();
    cfg.proxy = "http://secret@localhost:8000".into();
    cfg.webdav.base_url = "https://local.example/dav".into();
    config::save_config(&cfg).unwrap();

    let dir = config::default_data_dir();
    let files = [
        ("subscriptions.json", r#"{"subs":[],"last_poll_at":5}"#),
        ("smart_lists.json", r#"{"rules":[]}"#),
        (
            "library.json",
            r#"{"favorites":[],"history":[],"magnets":[],"search_history":["kept"]}"#,
        ),
        ("meta_overrides.json", "[]"),
    ];
    for (name, body) in files {
        fs::write(dir.join(name), body).unwrap();
    }
    let mut source = cfg.clone();
    source.columns = 7;
    source.webdav.base_url = "https://other.example/".into();
    let mut b = cloud_backup::try_collect_local_bundle(&source).unwrap();
    for forbidden in [
        "secret",
        "other.example",
        "sample.jwt.token",
        "alice",
        "bob",
    ] {
        assert!(!b.safe_config_json.contains(forbidden));
    }
    // 兼容旧快照：即使其携带了另一台机器的凭据或连接地址，也不可覆盖现有值。
    let mut legacy: serde_json::Value = serde_json::from_str(&b.safe_config_json).unwrap();
    legacy["cookie_enc"] = "foreign".into();
    legacy["webdav"] = serde_json::json!({"base_url":"https://foreign.example/"});
    b.safe_config_json = legacy.to_string();
    let encrypted = cloud_backup::encrypt_bundle(&b, "password123").unwrap();
    let decoded = cloud_backup::decrypt_bundle(&encrypted, "password123").unwrap();
    for (name, _) in files {
        fs::write(dir.join(name), "old-data").unwrap();
    }
    cloud_backup::apply_local_bundle(&decoded, &mut cfg).unwrap();
    let disk = config::load_config();
    assert_eq!(cfg.columns, 7);
    assert_eq!(disk.columns, 7);
    assert_eq!(disk.app_auth.jwt(), "sample.jwt.token");
    assert_eq!(disk.cookie_plain(), "sid=bob");
    assert_eq!(disk.proxy, "http://secret@localhost:8000");
    assert_eq!(disk.webdav.base_url, "https://local.example/dav");
    for (name, text) in files {
        assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), text);
        assert_eq!(
            fs::read_to_string(dir.join(format!("{name}.pre_restore.bak"))).unwrap(),
            "old-data"
        );
    }
    assert!(dir.join("config.json.pre_restore.bak").is_file());
}
