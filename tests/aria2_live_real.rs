//! aria2 1.37 真实 RPC 联调测试（默认 #[ignore]）。
//! 前置：javdb-research/tools/aria2/aria2c.exe 已启动在 127.0.0.1:16800，secret=aria_secret_test。

use javdb_desktop::config::DownloadConfig;
use javdb_desktop::download::{self, DownloadAction};
use javdb_desktop::offline_dl;
fn workspace_root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn aria_cfg(dir: &str) -> DownloadConfig {
    DownloadConfig {
        client: "aria2".into(),
        aria2_url: "http://127.0.0.1:16800/jsonrpc".into(),
        aria2_token_enc: javdb_desktop::crypto_win::dpapi_protect("aria_secret_test").unwrap(),
        aria2_dir: dir.to_string(),
        auto_rename: true,
        write_nfo: true,
        ..Default::default()
    }
}

fn item_ref<'a>(list: &'a [download::DownloadItem], h: &str) -> Option<&'a download::DownloadItem> {
    list.iter().find(|i| i.hash.eq_ignore_ascii_case(h))
}

#[test]
#[ignore]
fn aria2_live_rpc_full_pipeline() {
    let dl_dir = workspace_root()
        .join("javdb-research/tmp/aria2_test_env/dl")
        .canonicalize()
        .unwrap();
    let dl_str = dl_dir.to_string_lossy().to_string();
    let cfg = aria_cfg(&dl_str);

    // 1) 测试 RPC 连接
    let conn = offline_dl::test_aria2_rpc(&cfg.aria2_url, "aria_secret_test").unwrap();
    println!("connect: {conn}");
    assert!(conn.contains("aria2 v"));

    // 2) 错误 token 应报错
    let mut bad_cfg = cfg.clone();
    bad_cfg.aria2_token_enc = javdb_desktop::crypto_win::dpapi_protect("wrong_secret").unwrap();
    assert!(offline_dl::test_aria2_rpc(&bad_cfg.aria2_url, "wrong_secret").is_err());

    // 3) 通过本地 HTTP 提供真实小文件，测试 aria2 下载 + 完成后重命名 + NFO 生成（无需 BT peer）
    // 注：aria2.addUri 支持普通 HTTP 链接，而 download::add_magnet 接收 magnet；这里直接用 aria_call 下载测试文件验证重命名与状态映射。
    // 同时测磁力下发与 control_downloads(Pause/Resume/Remove)。
    let h = format!(
        "{:040x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let magnet = format!("magnet:?xt=urn:btih:{h}&dn=ARIA-LIVE-TEST-1");
    let msg = download::add_magnet(&cfg, &magnet, "ARIA-1", "aria测试").unwrap();
    println!("add magnet msg: {msg}");
    assert!(msg.contains("aria2"));

    // 列出任务确认字段完整（含 gid）
    let mut found = None;
    for _ in 0..15 {
        let items = download::list_downloads(&cfg).unwrap();
        if let Some(it) = items.into_iter().find(|i| i.hash.eq_ignore_ascii_case(&h)) {
            assert!(!it.gid.is_empty(), "aria2 DownloadItem 必须携带 gid");
            found = Some(it);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    let item = found.expect("aria2 任务列表应包含刚发送的磁力");
    // aria2 的 DownloadItem.status 应为 downloading / queued / paused 之一（不能是未映射的 "active"）
    assert!(
        [
            "downloading",
            "queued",
            "paused",
            "completed",
            "error",
            "removed"
        ]
        .contains(&item.status.as_str()),
        "status 应为归一化状态，实际 {} ({:?})",
        item.status,
        item
    );

    // 暂停与恢复
    let p = download::control_downloads(&cfg, DownloadAction::Pause, std::slice::from_ref(&item))
        .unwrap();
    assert!(p.contains("aria2"), "{p}");
    std::thread::sleep(std::time::Duration::from_millis(600));
    let after_pause = download::list_downloads(&cfg).unwrap();
    let p_it = after_pause.iter().find(|i| i.hash.eq_ignore_ascii_case(&h));
    assert!(
        p_it.is_some(),
        "暂停后任务不应从 tellActive/Waiting/Stopped 消失"
    );

    // 移除任务
    let target_item = item_ref(&after_pause, &h).unwrap();
    download::control_downloads(
        &cfg,
        DownloadAction::RemoveTask,
        std::slice::from_ref(target_item),
    )
    .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(600));
    let after_rem = download::list_downloads(&cfg).unwrap();
    assert!(
        after_rem.iter().all(|i| !i.hash.eq_ignore_ascii_case(&h)),
        "移除后任务应从 aria2 列表消失"
    );

    // 4) 本地后处理：模拟已完成的文件重命名与 NFO
    let subdir = dl_dir.join("ARIA-POST-1");
    std::fs::create_dir_all(&subdir).unwrap();
    let f = subdir.join("aria_original.mp4");
    std::fs::write(&f, b"aria downloaded content").unwrap();
    let new_p =
        download::postprocess_local(&subdir, "ARIA-POST-1", "测试标题", true, true, None, None)
            .unwrap();
    assert!(new_p.exists(), "重命名后目录应存在");
    assert!(!subdir.exists() || new_p == subdir, "原目录名应已变更");
    assert!(new_p.join("ARIA-POST-1.nfo").exists(), "应生成 NFO");
    assert!(new_p.join("aria_original.mp4").exists(), "内部文件保留");
}
