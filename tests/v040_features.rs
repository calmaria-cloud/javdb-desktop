//! v0.4.0 综合集成测试：
//! - 订阅自动下载完整链路（Worker AutoDownloadBatch：抓详情页 → 选最高质量磁链 → 发送 mock qBittorrent → 写索引）
//! - 磁力 FTS5 多词跨影片搜索
//! - 统计、CSV 导出、JSON 备份导出/恢复、VACUUM INTO 数据库快照
//! - 自动更新下载 / SHA-256 校验 / zip 解压

use javdb_desktop::autodl;
use javdb_desktop::client::{spawn_worker, AutoDownloadRequestItem, WorkerCmd, WorkerEvent};
use javdb_desktop::config::DownloadConfig;
use javdb_desktop::download;
use javdb_desktop::model::{MagnetItem, MovieSummary};
use javdb_desktop::sqlite_index::{DownloadRecord, LocalIndex};
use javdb_desktop::subs::{SubKind, Subscription};
use javdb_desktop::updater;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Handler =
    dyn Fn(&str, &str, &str, &[u8]) -> (u16, Vec<(String, String)>, Vec<u8>) + Send + Sync;

fn start_mock(handler: Arc<Handler>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let mut buf: Vec<u8> = Vec::new();
            let mut tmp = [0u8; 4096];
            loop {
                match stream.read(&mut tmp) {
                    Ok(0) => break,
                    Ok(n) => {
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&buf[..p]).to_string();
                            let mut cl = 0usize;
                            for l in head.lines() {
                                if let Some((k, v)) = l.split_once(':') {
                                    if k.trim().eq_ignore_ascii_case("content-length") {
                                        cl = v.trim().parse().unwrap_or(0);
                                    }
                                }
                            }
                            let head_end = p + 4;
                            while buf.len() < head_end + cl {
                                match stream.read(&mut tmp) {
                                    Ok(0) => break,
                                    Ok(n2) => buf.extend_from_slice(&tmp[..n2]),
                                    Err(_) => break,
                                }
                            }
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            let head_end = buf
                .windows(4)
                .position(|w| w == b"\r\n\r\n")
                .map(|p| p + 4)
                .unwrap_or(buf.len());
            let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
            let first = head.lines().next().unwrap_or("");
            let mut parts = first.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let path = parts.next().unwrap_or("").to_string();
            let body = &buf[head_end.min(buf.len())..];
            let (status, headers, resp_body) = handler(&method, &path, &head, body);
            let mut out = format!(
                "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nConnection: close\r\n",
                resp_body.len()
            );
            for (k, v) in headers {
                out.push_str(&format!("{k}: {v}\r\n"));
            }
            out.push_str("Content-Type: application/json\r\n\r\n");
            let mut bytes = out.into_bytes();
            bytes.extend_from_slice(&resp_body);
            let _ = stream.write_all(&bytes);
        }
    });
    format!("http://{addr}")
}

fn rule_auto() -> Subscription {
    Subscription {
        id: "kw:abp".into(),
        kind: SubKind::Keyword,
        label: "ABP".into(),
        href: "/search?q=ABP".into(),
        auto_dl_enabled: true,
        auto_dl_only_magnet: true,
        auto_dl_only_cn: true,
        auto_dl_only_4k: false,
        auto_dl_min_score: 10,
        auto_dl_min_size_gb: 0.5,
        auto_dl_max_size_gb: 20.0,
        ..Default::default()
    }
}

#[test]
fn autodl_worker_full_pipeline_with_qb_and_detail() {
    let added_urls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let added2 = added_urls.clone();
    let base = start_mock(Arc::new(move |_m, path, _h, body| match path {
        "/api/v2/auth/login" => (
            200,
            vec![(
                "Set-Cookie".into(),
                "QBT_SID_18080=mocktoken; path=/".into(),
            )],
            b"Ok.".to_vec(),
        ),
        p if p.starts_with("/api/v2/torrents/add") => {
            let s = String::from_utf8_lossy(body).to_string();
            added2.lock().unwrap().push(s);
            (200, vec![], b"Ok.".to_vec())
        }
        p if p.starts_with("/v/test123") => {
            let html = r#"<!DOCTYPE html><html><head><meta name="csrf-token" content="csrf123"></head>
<body>
<div class="panel movie-panel-info">
  <div class="panel-block"><span class="panel-block-title">番號</span><span>TEST-001</span></div>
</div>
<div id="magnets-content" class="magnet-links">
  <div class="item" data-size="300" data-files="1" data-date="20261226">
    <div class="magnet-name"><a href="magnet:?xt=urn:btih:1111111111111111111111111111111111111111&amp;dn=low"><span class="name">TEST-001.mp4</span><span class="meta">300MB</span></a></div>
  </div>
  <div class="item" data-size="3900" data-files="1" data-date="20261226">
    <div class="magnet-name"><a href="magnet:?xt=urn:btih:2222222222222222222222222222222222222222&amp;dn=best4k"><span class="name">TEST-001 4K 中字 HEVC.mkv</span><div class="tags"><span class="tag">高清</span></div><span class="meta">3.81GB</span></a></div>
  </div>
</div>
</body></html>"#;
            (
                200,
                vec![("Content-Type".into(), "text/html; charset=utf-8".into())],
                html.as_bytes().to_vec(),
            )
        }
        _ => (404, vec![], b"nf".to_vec()),
    }));

    let rule = rule_auto();
    let movie = MovieSummary {
        id: "test123".into(),
        path: format!("{base}/v/test123"),
        code: "TEST-001".into(),
        title: "自动下载测试影片".into(),
        has_magnet: true,
        ..Default::default()
    };
    let dl_cfg = DownloadConfig {
        client: "qbittorrent".into(),
        qb_url: base.clone(),
        qb_username: "admin".into(),
        qb_password_enc: String::new(),
        qb_category: "javdb".into(),
        ..Default::default()
    };

    let (tx, rx) = spawn_worker(15);
    tx.send(WorkerCmd::AutoDownloadBatch {
        items: vec![AutoDownloadRequestItem {
            movie: movie.clone(),
            detail_url: movie.path.clone(),
            sub_id: rule.id.clone(),
            sub_label: rule.label.clone(),
            rule,
        }],
        base_url: base.clone(),
        cookie: String::new(),
        proxy: String::new(),
        tunnel: Default::default(),
        download: dl_cfg,
    })
    .unwrap();

    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        assert!(Instant::now() < deadline, "AutoDownloadBatch 超时");
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(WorkerEvent::AutoDownloadFinished {
                results,
                sent_magnets,
            }) => {
                assert_eq!(results.len(), 1);
                assert_eq!(results[0].2, "sent", "应成功发送: {:?}", results);
                assert_eq!(sent_magnets.len(), 1);
                assert!(
                    sent_magnets[0]
                        .1
                        .contains("2222222222222222222222222222222222222222"),
                    "应选中质量最高的 4K 中字磁链，实际 {}",
                    sent_magnets[0].1
                );
                break;
            }
            Ok(_) => continue,
            Err(e) => panic!("worker 错误：{e}"),
        }
    }
    let sent = added_urls.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].contains("urls=magnet"),
        "qBittorrent 收到的表单：{}",
        sent[0]
    );
    let _ = autodl::choose_best_magnet(&Subscription::default(), &[]).is_err();
}

#[test]
fn magnets_fts_multiterm_and_backup_restore() {
    let dir = std::env::temp_dir().join(format!("javdb_v04_backup_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db_file = dir.join("library.db");
    let snap_file = dir.join("snapshot.db");
    let idx = LocalIndex::open(&db_file).unwrap();

    // 构造详情页并写入磁力
    let mut d1 = javdb_desktop::model::MovieDetail {
        id: "m1".into(),
        url: "https://javdb.com/v/m1".into(),
        code: "START-100".into(),
        title: "星空之旅".into(),
        tags: vec![javdb_desktop::model::LinkItem {
            name: "科幻".into(),
            url: "/t/1".into(),
        }],
        release_date: "2025-05-01".into(),
        score: Some(4.6),
        ..Default::default()
    };
    d1.magnets = vec![
        MagnetItem {
            url: "magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            name: "START-100 4K 中字.mkv".into(),
            size_mb: 8000.0,
            tags: vec!["高清".into(), "中字".into()],
            ..Default::default()
        },
        MagnetItem {
            url: "magnet:?xt=urn:btih:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(),
            name: "START-100 1080p 中字.mkv".into(),
            size_mb: 1500.0,
            tags: vec!["高清".into(), "中字".into()],
            ..Default::default()
        },
    ];
    idx.upsert_detail(&d1).unwrap();
    let mut d2 = d1.clone();
    d2.id = "m2".into();
    d2.code = "IPX-999".into();
    d2.release_date = "2024-01-01".into();
    d2.score = Some(3.4);
    d2.magnets = vec![MagnetItem {
        url: "magnet:?xt=urn:btih:cccccccccccccccccccccccccccccccccccccccc".into(),
        name: "IPX-999 720p.mp4".into(),
        size_mb: 700.0,
        tags: vec![],
        ..Default::default()
    }];
    idx.upsert_detail(&d2).unwrap();

    assert!(idx.magnets_fts_available());
    // 跨影片多词搜索：同时含 START-100 和 4K（两个独立 token）
    let hits = idx.search_magnets("START-100 4K", 10);
    assert_eq!(
        hits.len(),
        1,
        "多词磁力 FTS 应只命中含 4K 的那条: {:?}",
        hits.iter().map(|h| &h.name).collect::<Vec<_>>()
    );
    // 纯中文跨影片搜索
    let hits_cn = idx.search_magnets("中字", 10);
    assert_eq!(hits_cn.len(), 2, "中字（≥2 字回退 LIKE）应命中 2 条");

    // 统计
    let ss = idx.summary_stats();
    assert!(ss
        .score_buckets
        .iter()
        .any(|b| b.name == "4.5+ 高分" && b.count == 1));
    assert!(ss.by_year.iter().any(|y| y.name == "2025"));

    // CSV 导出（带 BOM）
    let csv = idx.export_csv(false).unwrap();
    assert!(csv.starts_with('\u{feff}'));
    assert!(csv.contains("START-100"));

    // JSON 备份 → 恢复到新索引
    let backup = idx.export_json_backup().unwrap();
    let idx2 = LocalIndex::open_in_memory().unwrap();
    let (mn, gn) = idx2.import_json_backup(&backup).unwrap();
    assert_eq!(mn, 2);
    assert!(gn >= 3);
    assert_eq!(idx2.movie_count(), 2);

    // VACUUM INTO 快照
    idx.backup_db_to(&snap_file).unwrap();
    assert!(snap_file.exists());
    let snap_idx = LocalIndex::open(&snap_file).unwrap();
    assert_eq!(snap_idx.movie_count(), 2);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn updater_download_verify_and_extract() {
    // 构造一个真实的 zip 包含 javdb-desktop.exe（测试脚本输出 "v99"）
    let tmp = std::env::temp_dir().join(format!("javdb_upd_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let src_dir = tmp.join("src");
    std::fs::create_dir_all(&src_dir).unwrap();
    std::fs::write(src_dir.join("javdb-desktop.exe"), b"MZ-new-binary-payload").unwrap();
    let zip_path = tmp.join("pkg.zip");
    let ps = format!(
        "Compress-Archive -Path '{}' -DestinationPath '{}' -Force",
        src_dir.join("*").display(),
        zip_path.display()
    );
    let ok = std::process::Command::new("powershell.exe")
        .arg("-NoProfile")
        .arg("-Command")
        .arg(&ps)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    assert!(ok, "Compress-Archive 失败");
    let zip_bytes = std::fs::read(&zip_path).unwrap();
    let sha = updater::sha256_hex(&zip_bytes);
    assert_eq!(sha.len(), 64);

    let zip_for_handler = zip_bytes.clone();
    let base = start_mock(Arc::new(move |_m, path, _h, _b| match path {
        "/manifest.json" => (
            200,
            vec![],
            br#"{"version":"9.9.9","url":"http://127.0.0.1/pkg.zip"}"#.to_vec(),
        ),
        "/pkg.zip" => (
            200,
            vec![("Content-Type".into(), "application/zip".into())],
            zip_for_handler.clone(),
        ),
        _ => (404, vec![], b"nf".to_vec()),
    }));

    let dl_dest = tmp.join("dl.zip");
    updater::download_file(&format!("{base}/pkg.zip"), &dl_dest, "").unwrap();
    assert_eq!(std::fs::read(&dl_dest).unwrap(), zip_bytes);

    // 解压
    let extracted = updater::extract_exe_from_zip(&dl_dest, &tmp.join("out")).unwrap();
    assert_eq!(std::fs::read(&extracted).unwrap(), b"MZ-new-binary-payload");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn qb_stale_records_pruned_and_recent_kept() {
    let base = start_mock(Arc::new(|_m, path, _h, _b| {
        match path {
        "/api/v2/auth/login" => (200, vec![("Set-Cookie".into(), "SID=x".into())], b"Ok.".to_vec()),
        "/api/v2/app/version" => (200, vec![], b"v5.3.1".to_vec()),
        p if p.starts_with("/api/v2/torrents/info") => (
            200,
            vec![],
            br#"[{"hash":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","name":"LIVE-1","progress":0.1,"state":"downloading","save_path":"X:\\"}]"#.to_vec(),
        ),
        _ => (200, vec![], b"Ok.".to_vec()),
    }
    }));
    let cfg = DownloadConfig {
        client: "qbittorrent".into(),
        qb_url: base,
        qb_username: "admin".into(),
        qb_password_enc: String::new(),
        qb_category: "javdb".into(),
        ..Default::default()
    };
    let idx = LocalIndex::open_in_memory().unwrap();
    // 陈旧记录（1 小时前添加，qB 已不存在）
    let old_ts = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64)
        - 3600;
    let old_rec = DownloadRecord {
        hash: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(),
        name: "STALE-1".into(),
        client: "qbittorrent".into(),
        added_at: old_ts,
        ..Default::default()
    };
    idx.upsert_download(&old_rec).unwrap();
    // 刚发送不到 5 分钟，番号是在线任务的前缀，不能误认领。
    let recent_ts = old_ts + 3600 - 30;
    let new_pending = DownloadRecord {
        hash: "cccccccccccccccccccccccccccccccccccccccc".into(),
        movie_code: "LIVE-12".into(),
        status: "queued".into(),
        client: "qbittorrent".into(),
        added_at: recent_ts,
        ..Default::default()
    };
    idx.upsert_download(&new_pending).unwrap();
    for (hash, client, status) in [
        ("foreign", "aria2", "queued"),
        ("finished", "qbittorrent", "completed"),
    ] {
        idx.upsert_download(&DownloadRecord {
            hash: hash.into(),
            client: client.into(),
            status: status.into(),
            movie_code: "LIVE-1".into(),
            post_processed: status == "completed",
            ..Default::default()
        })
        .unwrap();
    }
    download::refresh_downloads(&cfg, &idx, std::path::Path::new("")).unwrap();
    assert!(
        idx.download_by_hash("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
            .is_none(),
        "陈旧记录应被清理"
    );
    let live = idx
        .download_by_hash("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        .unwrap();
    assert!(live.movie_code.is_empty());
    for hash in [new_pending.hash.as_str(), "foreign", "finished"] {
        assert!(
            idx.download_by_hash(hash).is_some(),
            "{hash} 不应被清理或认领"
        );
    }
}
