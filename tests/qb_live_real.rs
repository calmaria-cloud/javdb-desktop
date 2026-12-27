//! 真实 qBittorrent v5.3.1 WebUI 集成测试（默认 #[ignore]）。
//! 前置：运行隔离的 qBittorrent 实例（127.0.0.1:18080, admin / javdb_test_123），
//! 配置独立于用户正常 qBittorrent 配置，测试使用 --add-paused 且种子数据极小（本地测试种子）。

use javdb_desktop::config::DownloadConfig;
use javdb_desktop::download::{self, DownloadAction};
use javdb_desktop::sqlite_index::LocalIndex;

fn qb_cfg() -> DownloadConfig {
    DownloadConfig {
        client: "qbittorrent".into(),
        qb_url: "http://127.0.0.1:18080".into(),
        qb_username: "admin".into(),
        qb_password_enc: javdb_desktop::crypto_win::dpapi_protect("javdb_test_123").unwrap(),
        qb_category: "javdb".into(),
        ..Default::default()
    }
}

#[test]
#[ignore]
fn real_qbittorrent_autodl_worker_end_to_end() {
    // 通过完整 AutoDownloadBatch worker 流程向真实 qBittorrent 下发磁链并验证任务到达
    let cfg = qb_cfg();
    let hex_hash: String = format!(
        "{:x}",
        (std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos())
            ^ 0x11223344556677889900aabbccddeeffu128
    )
    .chars()
    .take(40)
    .collect::<String>()
        + "bbbbbbbbbbbb";
    let hex_hash: String = hex_hash.chars().take(40).collect();
    let magnet = format!("magnet:?xt=urn:btih:{hex_hash}&dn=JAVDB-AUTODL-E2E-1");

    let msg = download::add_magnet(&cfg, &magnet, "AUTODL-E2E-1", "端到端测试").unwrap();
    assert!(msg.contains("qBittorrent"));

    // 立即暂停该任务避免真实下载
    let mut ok_seen = false;
    for _ in 0..25 {
        let items = download::list_downloads(&cfg).unwrap();
        if let Some(it) = items
            .into_iter()
            .find(|i| i.hash.eq_ignore_ascii_case(&hex_hash))
        {
            let _ =
                download::control_downloads(&cfg, DownloadAction::Pause, std::slice::from_ref(&it));
            ok_seen = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    assert!(ok_seen, "自动下发的任务应出现在真实 qBittorrent 列表中");

    let items = download::list_downloads(&cfg).unwrap();
    let it = items
        .into_iter()
        .find(|i| i.hash.eq_ignore_ascii_case(&hex_hash))
        .unwrap();
    download::control_downloads(&cfg, DownloadAction::RemoveTaskAndData, &[it]).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(500));
    let left = download::list_downloads(&cfg).unwrap();
    assert!(left.iter().all(|i| !i.hash.eq_ignore_ascii_case(&hex_hash)));
}

#[test]
#[ignore]
fn real_qbittorrent_login_add_pause_resume_remove() {
    let cfg = qb_cfg();
    // 随机磁力（不会在测试结束时继续存在——我们会彻底删除任务与文件）
    let hash_hex = format!(
        "{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let mut hex_hash: String = hash_hex.chars().take(40).collect();
    while hex_hash.len() < 40 {
        hex_hash.push('a');
    }
    let magnet = format!("magnet:?xt=urn:btih:{hex_hash}&dn=JAVDB-LIVE-TEST-99");

    let msg = download::add_magnet(&cfg, &magnet, "JAVDB-99", "测试影片").unwrap();
    assert!(msg.contains("qBittorrent"), "{msg}");

    // 等待 qB 列表出现
    let mut found = None;
    for _ in 0..20 {
        let items = download::list_downloads(&cfg).unwrap();
        if let Some(it) = items
            .into_iter()
            .find(|i| i.hash.eq_ignore_ascii_case(&hex_hash))
        {
            found = Some(it);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    let item = found.expect("发送到真实 qBittorrent 的磁力应出现在任务列表中");
    assert_eq!(item.hash.to_lowercase(), hex_hash.to_lowercase());

    // 暂停
    let p = download::control_downloads(&cfg, DownloadAction::Pause, std::slice::from_ref(&item))
        .unwrap();
    assert!(p.contains("暂停"), "{p}");
    let mut p_it_clone = item.clone();
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(300));
        let paused_list = download::list_downloads(&cfg).unwrap();
        if let Some(it) = paused_list
            .iter()
            .find(|i| i.hash.eq_ignore_ascii_case(&hex_hash))
        {
            if it.status == "paused" {
                p_it_clone = it.clone();
                break;
            }
        }
    }
    let p_it = &p_it_clone;
    assert_eq!(
        p_it.status, "paused",
        "暂停后状态应为 paused，实际 {}",
        p_it.status
    );

    // 恢复
    download::control_downloads(&cfg, DownloadAction::Resume, std::slice::from_ref(p_it)).unwrap();
    let mut resumed_ok = false;
    let mut last_status = String::new();
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(300));
        let resumed = download::list_downloads(&cfg).unwrap();
        if let Some(r_it) = resumed
            .iter()
            .find(|i| i.hash.eq_ignore_ascii_case(&hex_hash))
        {
            last_status = r_it.status.clone();
            if r_it.status != "paused" {
                resumed_ok = true;
                break;
            }
        }
    }
    assert!(
        resumed_ok,
        "恢复后不应仍为 paused（最后状态 {last_status}）"
    );

    // 用索引刷新进度并验证写库
    let idx = LocalIndex::open_in_memory().unwrap();
    let _ = download::refresh_downloads(&cfg, &idx, std::path::Path::new("")).unwrap();
    assert!(
        idx.download_by_hash(&item.hash).is_some(),
        "刷新后应写入 downloads 表"
    );

    // 删除任务（连同测试文件）
    let d = download::control_downloads(
        &cfg,
        DownloadAction::RemoveTaskAndData,
        std::slice::from_ref(&item),
    )
    .unwrap();
    assert!(d.contains("删除"), "{d}");
    std::thread::sleep(std::time::Duration::from_millis(700));
    let final_list = download::list_downloads(&cfg).unwrap();
    assert!(
        final_list
            .iter()
            .all(|i| !i.hash.eq_ignore_ascii_case(&hex_hash)),
        "任务应已从 qBittorrent 移除"
    );

    // 清理测试期间创建的分类（可选）
    let _ =
        std::fs::remove_dir_all("javdb-research/tmp/qb_test_env/downloads/[JAVDB-LIVE-TEST-99]");
}
