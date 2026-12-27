//! v0.3.0 集成测试：磁盘 SQLite 索引持久化 + 下载记录按番号认领（qB 返回真实 hash 后合并 pending 记录）。

use javdb_desktop::config::DownloadConfig;
use javdb_desktop::download;
use javdb_desktop::model::MovieSummary;
use javdb_desktop::sqlite_index::{DownloadRecord, LocalIndex};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::time::Duration;

#[test]
fn on_disk_index_persists_across_reopen() {
    let dir = std::env::temp_dir().join(format!("javdb_v030_idx_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("library.db");
    {
        let idx = LocalIndex::open(&path).unwrap();
        assert!(idx.fts_available());
        let items = vec![
            MovieSummary {
                id: "abc123".into(),
                path: "https://javdb.com/v/abc123".into(),
                code: "SSIS-777".into(),
                title: "温泉旅行 特别篇".into(),
                tags: vec!["剧情".into(), "中字".into()],
                has_magnet: true,
                magnets_count: 3,
                ..Default::default()
            },
            MovieSummary {
                id: "def456".into(),
                path: "https://javdb.com/v/def456".into(),
                code: "ABP-321".into(),
                title: "女仆咖啡厅".into(),
                tags: vec!["女仆".into()],
                ..Default::default()
            },
        ];
        assert_eq!(idx.upsert_movies(&items, "test").unwrap(), 2);
        idx.upsert_download(&DownloadRecord {
            hash: "0123456789abcdef0123456789abcdef01234567".into(),
            url: "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567".into(),
            movie_code: "SSIS-777".into(),
            client: "qbittorrent".into(),
            status: "downloading".into(),
            progress: 0.25,
            ..Default::default()
        })
        .unwrap();
    }
    // 重新打开（模拟重启客户端）
    let idx = LocalIndex::open(&path).unwrap();
    assert_eq!(idx.movie_count(), 2);
    let hits = idx.search_movies("温泉", 10);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].code, "SSIS-777");
    let hits = idx.search_movies("ABP-321", 10);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, "def456");
    assert_eq!(idx.all_downloads().len(), 1);
    assert_eq!(idx.stats().downloads, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

type Handler = dyn Fn(&str, &str) -> (u16, Vec<(String, String)>, String) + Send + Sync;

fn start_mock(handler: Arc<Handler>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
            let mut buf: Vec<u8> = Vec::new();
            let mut tmp = [0u8; 4096];
            loop {
                match stream.read(&mut tmp) {
                    Ok(0) => break,
                    Ok(n) => {
                        buf.extend_from_slice(&tmp[..n]);
                        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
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
            let mut content_length = 0usize;
            for l in head.lines() {
                if let Some((k, v)) = l.split_once(':') {
                    if k.trim().eq_ignore_ascii_case("content-length") {
                        content_length = v.trim().parse().unwrap_or(0);
                    }
                }
            }
            while buf.len() < head_end + content_length {
                match stream.read(&mut tmp) {
                    Ok(0) => break,
                    Ok(n) => buf.extend_from_slice(&tmp[..n]),
                    Err(_) => break,
                }
            }
            let (status, headers, resp_body) = handler(&method, &path);
            let mut out = format!(
                "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nConnection: close\r\n",
                resp_body.len()
            );
            for (k, v) in headers {
                out.push_str(&format!("{k}: {v}\r\n"));
            }
            out.push_str("\r\n");
            out.push_str(&resp_body);
            let _ = stream.write_all(out.as_bytes());
        }
    });
    format!("http://{addr}")
}

#[test]
fn refresh_downloads_adopts_pending_record_and_marks_progress() {
    // qBittorrent 对 v2/hybrid 种子可能返回不同的 hash；此前按 v1 infohash 写入的 pending 记录
    // 应通过「种子名包含番号」被认领，而不是留下一条永远 0% 的孤儿记录。
    let base = start_mock(Arc::new(|_m, path| {
        match path {
        "/api/v2/auth/login" => (
            200,
            vec![("Set-Cookie".into(), "SID=xyz; path=/".into())],
            "Ok.".into(),
        ),
        p if p.starts_with("/api/v2/torrents/info") => (
            200,
            vec![("Content-Type".into(), "application/json".into())],
            r#"[{"hash":"fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210","name":"ABP-777 女仆 [1080p]","size":2000000000,"progress":0.5,"dlspeed":1000,"eta":60,"state":"downloading","save_path":"Z:\\no_such_dir","content_path":"Z:\\no_such_dir\\ABP-777 女仆 [1080p]"}]"#.into(),
        ),
        _ => (404, vec![], "nf".into()),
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
    // 发送时写入的 pending 记录（v1 hash）
    idx.upsert_download(&DownloadRecord {
        hash: "0123456789abcdef0123456789abcdef01234567".into(),
        url: "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567".into(),
        movie_code: "ABP-777".into(),
        movie_title: "女仆".into(),
        client: "qbittorrent".into(),
        status: "queued".into(),
        ..Default::default()
    })
    .unwrap();
    let img_dir = std::env::temp_dir().join(format!("javdb_v030_img_{}", std::process::id()));
    let (items, msgs) = download::refresh_downloads(&cfg, &idx, &img_dir).unwrap();
    assert_eq!(items.len(), 1);
    assert!(msgs.is_empty(), "下载中不应触发后处理: {msgs:?}");
    let recs = idx.all_downloads();
    assert_eq!(recs.len(), 1, "pending 记录应被认领而非残留两条");
    assert_eq!(recs[0].movie_code, "ABP-777");
    assert_eq!(recs[0].movie_title, "女仆");
    assert!((recs[0].progress - 0.5).abs() < 1e-6);
    assert_eq!(recs[0].status, "downloading");
    assert!(!recs[0].url.is_empty());
}
