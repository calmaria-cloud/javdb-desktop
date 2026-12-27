//! 线上自动更新源（RackNerd VPS https://192.227.215.168:8447）实测测试（默认 #[ignore]）。

#[test]
#[ignore]
fn live_racknerd_update_manifest() {
    let url = "https://192.227.215.168:8447/manifest.json";
    // 当前运行测试的版本号若是 0.5.0，而线上也是 0.5.0 则返回 None（已是最新）——这本身证明 HTTPS+TLS 证书校验+解析正常！
    let r = javdb_desktop::updater::check_update(url, "");
    println!(
        "check_update result: {:?}",
        r.as_ref().map(|o| o.as_ref().map(|i| &i.version))
    );
    assert!(r.is_ok(), "线上检查更新失败：{:?}", r.err());
    // 同时直接抓 body 验证 version 和 sha256 字段齐全
    let body = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .unwrap()
        .get(url)
        .send()
        .unwrap()
        .text()
        .unwrap();
    let info = javdb_desktop::updater::parse_manifest(&body).unwrap();
    assert_eq!(info.sha256.len(), 64);
    assert!(info.url.starts_with("https://192.227.215.168:8447/"));
    println!(
        "manifest parsed OK: version={} sha256={}",
        info.version, info.sha256
    );
}

#[test]
#[ignore]
fn live_client_worker_stages_update_from_vps() {
    use javdb_desktop::client::{spawn_worker, WorkerCmd, WorkerEvent};
    use javdb_desktop::updater::UpdateInfo;
    use std::time::{Duration, Instant};

    // 1. 取线上 manifest
    let mbody = reqwest::blocking::get("https://192.227.215.168:8447/manifest.json")
        .unwrap()
        .text()
        .unwrap();
    // 先验签再交给 Worker
    javdb_desktop::updater::verify_manifest_signature(
        &javdb_desktop::updater::parse_manifest(&mbody).unwrap(),
        javdb_desktop::updater::UPDATE_PUBLIC_KEY_HEX,
    )
    .expect("线上 manifest 必须通过 Ed25519 验签");
    let info: UpdateInfo = javdb_desktop::updater::parse_manifest(&mbody).unwrap();

    // 2. 通过客户端 Worker 后台下载 + SHA256 校验 + 解压
    let (tx, rx) = spawn_worker(25);
    tx.send(WorkerCmd::DownloadAndStageUpdate {
        info: info.clone(),
        proxy: String::new(),
    })
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(180);
    let staged_exe = loop {
        assert!(Instant::now() < deadline, "下载/解压更新包超时");
        match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(WorkerEvent::UpdateStaged { result }) => {
                let p = result.expect("更新包下载或校验失败");
                break p.path().to_path_buf();
            }
            Ok(_) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue, // 大文件下载期间 10s 无新事件属正常，由外层 180s 截止时间兜底
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => panic!("更新 worker 意外退出"),
        }
    };
    assert!(staged_exe.exists(), "解压后的 exe 必须存在");
    let size = std::fs::metadata(&staged_exe).unwrap().len();
    println!("staged exe = {:?}, size = {}", staged_exe, size);
    assert!(size > 5_000_000, "exe 文件大小异常：{size}");
}
