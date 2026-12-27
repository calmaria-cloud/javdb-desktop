//! 供应链安全与云备份实机验证（默认 #[ignore] 单独手动执行）。

use javdb_desktop::updater;
use std::io::{Read, Write};
use std::net::TcpListener;

#[test]
#[ignore]
fn tampered_manifest_rejected_by_embedded_vps_pubkey() {
    // 取线上真实 manifest（有效 Ed25519 签名），篡改 version 字段模拟 VPS 被入侵
    let real = reqwest::blocking::get("https://192.227.215.168:8447/manifest.json")
        .unwrap()
        .text()
        .unwrap();
    let info = updater::parse_manifest(&real).unwrap();
    assert!(
        updater::verify_manifest_signature(&info, updater::UPDATE_PUBLIC_KEY_HEX).is_ok(),
        "真实 manifest 应通过验签"
    );

    // 1) 篡改编造更高版本号，但保留原签名 -> 必须失败
    let forged = real.replace(&format!("\"{}\"", info.version), "\"99.99.99\"");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let body_clone = forged.clone();
    std::thread::spawn(move || {
        if let Ok((mut s, _)) = listener.accept() {
            let mut buf = [0u8; 2048];
            let _ = s.read(&mut buf);
            let r = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body_clone.len(),
                body_clone
            );
            let _ = s.write_all(r.as_bytes());
        }
    });
    let res = updater::check_update(&format!("http://{addr}/manifest.json"), "");
    println!("tampered check_update result: {res:?}");
    assert!(
        res.is_err(),
        "伪造版本的 manifest 必须被拒绝（Ed25519 验签失败）"
    );
    assert!(
        res.unwrap_err().contains("签名"),
        "错误信息应指出签名验证失败"
    );

    // 2) 把 URL 换成攻击者的 zip 地址（保留签名） -> 也必须失败
    let forged_url = real.replace("javdb-desktop", "evil-malware");
    let listener2 = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr2 = listener2.local_addr().unwrap();
    std::thread::spawn(move || {
        if let Ok((mut s, _)) = listener2.accept() {
            let mut buf = [0u8; 2048];
            let _ = s.read(&mut buf);
            let r = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                forged_url.len(),
                forged_url
            );
            let _ = s.write_all(r.as_bytes());
        }
    });
    assert!(
        updater::check_update(&format!("http://{addr2}/manifest.json"), "").is_err(),
        "替换下载 URL 必须验签失败"
    );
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
