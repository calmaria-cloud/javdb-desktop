//! 供应链安全与云备份实机验证（默认 #[ignore] 单独手动执行）。

use javdb_desktop::{config::GITHUB_UPDATE_MANIFEST, updater};
use std::io::{Read, Write};
use std::net::TcpListener;

#[test]
#[ignore = "读取 GitHub 已签名清单，在本机验证篡改会被拒绝"]
fn tampered_manifest_rejected_by_embedded_pubkey() {
    let info = updater::fetch_signed_manifest(GITHUB_UPDATE_MANIFEST, "")
        .expect("GitHub 发布清单下载或验签失败");
    let mut forged_version = info.clone();
    forged_version.version = "99.99.99".into();
    assert_tampering_rejected(&forged_version);
    let mut forged_url = info;
    forged_url.url = "https://example.invalid/changed.zip".into();
    assert_tampering_rejected(&forged_url);
}

fn assert_tampering_rejected(info: &updater::UpdateInfo) {
    let body = serde_json::json!({
        "version": info.version,
        "url": info.url,
        "sha256": info.sha256,
        "notes": info.notes,
        "sig": info.sig,
        "sig_v2": info.sig_v2,
    })
    .to_string();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        if let Ok((mut s, _)) = listener.accept() {
            let mut buf = [0u8; 2048];
            let _ = s.read(&mut buf);
            let r = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = s.write_all(r.as_bytes());
        }
    });
    let err = updater::check_update(&format!("http://{addr}/manifest.json"), "").unwrap_err();
    assert!(err.contains("签名"), "应因签名无效被拒绝，实际错误为 {err}");
}

#[test]
#[ignore]
fn live_vps_encrypted_backup_roundtrip() {
    use javdb_desktop::cloud_backup as cb;
    let mut cfg = javdb_desktop::config::AppConfig::default();
    cfg.columns = 6;
    cfg.cookie_enc = "dpapi:DO_NOT_EXPORT".into(); // 构造敏感字段验证绝不会被写入备份

    let bundle = cb::collect_local_bundle(&cfg);
    let pwd = "javdb-test-roundtrip-2026";
    let enc = cb::encrypt_bundle(&bundle, pwd).unwrap();

    let dir = std::env::temp_dir().join(format!("javdb_vps_bk_test_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fname = format!("test_backup_{}.jbk", javdb_desktop::subs::now_ts());
    let local = dir.join(&fname);
    std::fs::write(&local, &enc).unwrap();

    let remote = cb::upload_to_vps(&local, "your-ssh-host").expect("上传到 VPS 失败");
    println!("uploaded to {remote}");

    let list = cb::list_vps_backups("your-ssh-host").expect("列出 VPS 备份失败");
    assert!(
        list.contains(&fname),
        "VPS 备份列表应包含刚上传的文件: {list:?}"
    );

    let dl = dir.join("downloaded.jbk");
    cb::download_from_vps("your-ssh-host", &fname, &dl).expect("从 VPS 下载备份失败");
    let dec = cb::decrypt_bundle(&std::fs::read(&dl).unwrap(), pwd).expect("解密下载的备份失败");
    assert_eq!(
        dec.safe_config_json.contains("DO_NOT_EXPORT"),
        false,
        "备份中绝不能包含 Cookie 密文"
    );
    assert_eq!(dec.columns_from_json(), 6);

    // 清理测试文件（本地与远端）
    let _ = std::fs::remove_dir_all(&dir);
    let mut rm = std::process::Command::new("ssh");
    rm.args([
        "-o",
        "BatchMode=yes",
        "your-ssh-host",
        &format!("rm -f javdb-backups/{fname}"),
    ]);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        rm.creation_flags(0x0800_0000);
    }
    let _ = rm.output();
    println!("vps backup roundtrip passed and test file cleaned up");
}

trait ColumnsExt {
    fn columns_from_json(&self) -> usize;
}
impl ColumnsExt for javdb_desktop::cloud_backup::BackupBundle {
    fn columns_from_json(&self) -> usize {
        serde_json::from_str::<javdb_desktop::config::AppConfig>(&self.safe_config_json)
            .map(|c| c.columns)
            .unwrap_or(0)
    }
}
