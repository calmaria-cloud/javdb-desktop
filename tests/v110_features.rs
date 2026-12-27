//! 1.1.0 新增功能离线集成测试：
//! - 真实 Worker 图片下载 + XOR 解密落盘 + 磁盘缓存命中 + 失败回退；
//! - 域名候选排序（608/失败置后、成功优先）；
//! - 凭据管理器分片与配置集成（独立命名空间，不触碰真实用户键）。

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn read_http_request(stream: &mut std::net::TcpStream) -> String {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    stream.set_read_timeout(Some(Duration::from_secs(3))).ok();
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
    String::from_utf8_lossy(&buf).to_string()
}

fn make_png_bytes() -> Vec<u8> {
    let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
        16,
        16,
        image::Rgb([120, 80, 40]),
    ));
    let mut c = std::io::Cursor::new(Vec::new());
    img.write_to(&mut c, image::ImageFormat::Png).unwrap();
    c.into_inner()
}

#[test]
fn worker_fetch_image_decrypts_xor_and_caches_decrypted_bytes_on_disk() {
    use javdb_desktop::client::{spawn_worker, WorkerCmd, WorkerEvent};

    let png = make_png_bytes();
    let key = 0x5au8;
    let mut xor_img = vec![key];
    xor_img.extend(png.iter().map(|b| b ^ key));

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).ok();

    let hits = Arc::new(AtomicUsize::new(0));
    let hits_bg = hits.clone();
    let xor_bg = xor_img.clone();
    let plain_bg = png.clone();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_bg = stop.clone();

    let srv = std::thread::spawn(move || {
        while !stop_bg.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut s, _)) => {
                    let req = read_http_request(&mut s);
                    hits_bg.fetch_add(1, Ordering::SeqCst);
                    let body = if req.starts_with("GET /plain.jpg") {
                        &plain_bg
                    } else if req.starts_with("GET /xor.jpg") {
                        &xor_bg
                    } else {
                        let resp = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        let _ = s.write_all(resp);
                        continue;
                    };
                    let hdr = format!("HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                    let _ = s.write_all(hdr.as_bytes());
                    let _ = s.write_all(body);
                }
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    });

    let cache_dir = std::env::temp_dir().join(format!(
        "javdb_v110_imgcache_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&cache_dir).unwrap();

    let (tx, rx) = spawn_worker(10);
    let url_xor = format!("http://127.0.0.1:{port}/xor.jpg");
    let url_missing = format!("http://127.0.0.1:{port}/missing.jpg");

    // 注意：非 jdbstatic 本地 URL 不会映射移动端域名，worker 直接下载该 URL 并统一做 XOR 解密后落盘
    tx.send(WorkerCmd::FetchImage {
        url: url_xor.clone(),
        proxy: String::new(),
        tunnel: javdb_desktop::tunnel::TunnelConfig::default(),
        generation: 0,
        base_url: "http://127.0.0.1".into(),
        cache_dir: cache_dir.clone(),
        cache_key: javdb_desktop::image_cache::image_cache_key(&url_xor, false),
        watermark_free: false,
        image_endpoint: String::new(),
    })
    .unwrap();

    let data1 = loop {
        match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            WorkerEvent::ImageLoaded { url, data, .. } if url == url_xor => break data.unwrap(),
            _ => continue,
        }
    };
    assert_eq!(data1, png, "Worker 返回的必须是 XOR 解密后的原始 PNG 字节");

    // 磁盘上的缓存文件也已经是标准 PNG 字节（不是加密字节）
    let disk_path = javdb_desktop::image_cache::cache_disk_path(&cache_dir, &url_xor, false);
    let on_disk = std::fs::read(&disk_path).unwrap();
    assert_eq!(on_disk, png, "落盘缓存必须是可直接查看的标准图片字节");

    // 第二次请求命中磁盘缓存，不增加网络请求
    let before_hits = hits.load(Ordering::SeqCst);
    tx.send(WorkerCmd::FetchImage {
        url: url_xor.clone(),
        proxy: String::new(),
        tunnel: javdb_desktop::tunnel::TunnelConfig::default(),
        generation: 0,
        base_url: "http://127.0.0.1".into(),
        cache_dir: cache_dir.clone(),
        cache_key: javdb_desktop::image_cache::image_cache_key(&url_xor, false),
        watermark_free: false,
        image_endpoint: String::new(),
    })
    .unwrap();
    let mut got_cached = false;
    for _ in 0..20 {
        if let Ok(WorkerEvent::ImageLoaded { url, data, .. }) =
            rx.recv_timeout(Duration::from_millis(300))
        {
            if url == url_xor {
                assert_eq!(data.unwrap(), png);
                got_cached = true;
                break;
            }
        }
    }
    assert!(got_cached);
    assert_eq!(
        hits.load(Ordering::SeqCst),
        before_hits,
        "第二次应从磁盘缓存直接返回，不再请求 HTTP 服务器"
    );

    // 失败 URL 返回 Err 而非 panic
    tx.send(WorkerCmd::FetchImage {
        url: url_missing,
        proxy: String::new(),
        tunnel: javdb_desktop::tunnel::TunnelConfig::default(),
        generation: 0,
        base_url: "http://127.0.0.1".into(),
        cache_dir: cache_dir.clone(),
        cache_key: "missing_key".into(),
        watermark_free: false,
        image_endpoint: String::new(),
    })
    .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        if std::time::Instant::now() > deadline {
            panic!("等待 404 图片失败回调超时");
        }
        if let Ok(WorkerEvent::ImageLoaded {
            url, data: Err(_), ..
        }) = rx.recv_timeout(Duration::from_secs(2))
        {
            if url.contains("missing.jpg") {
                break;
            }
        }
    }

    drop(tx);
    stop.store(true, Ordering::SeqCst);
    let _ = std::net::TcpStream::connect(("127.0.0.1", port));
    let _ = srv.join();
    let _ = std::fs::remove_dir_all(&cache_dir);
}

#[test]
fn domain_manager_ranking_and_storage_isolation() {
    let tmp = std::env::temp_dir().join(format!("javdb_dm_iso_{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    javdb_desktop::domain_manager::set_storage_dir_for_test(Some(tmp.clone()));

    let mut cfg = javdb_desktop::domain_manager::DomainConfig::default();
    cfg.api_domains = vec![
        "https://api-a.example.com".into(),
        "https://api-b.example.com".into(),
    ];
    cfg.active_domain = "https://api-a.example.com".into();
    javdb_desktop::domain_manager::save(&cfg).unwrap();

    javdb_desktop::domain_manager::note_domain_failure("https://api-a.example.com");
    let ranked = javdb_desktop::domain_manager::candidate_api_hosts();
    assert!(
        ranked
            .iter()
            .position(|x| x == "https://api-b.example.com")
            .unwrap()
            < ranked
                .iter()
                .position(|x| x == "https://api-a.example.com")
                .unwrap()
    );

    javdb_desktop::domain_manager::note_domain_success("https://api-a.example.com");
    let ranked2 = javdb_desktop::domain_manager::candidate_api_hosts();
    assert_eq!(
        ranked2.first().map(|s| s.as_str()),
        Some("https://api-a.example.com")
    );
    assert!(
        tmp.join("domain_state.json").exists(),
        "状态文件必须写到指定临时隔离目录"
    );

    javdb_desktop::domain_manager::set_storage_dir_for_test(None);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn credential_manager_isolated_chunking_via_config_helpers() {
    if !javdb_desktop::config::cred_store_supported() {
        return;
    }
    static LOCK: Mutex<()> = Mutex::new(());
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let ns = format!(
        "JavDBDesktop-TestInteg-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    std::env::set_var("JAVDB_CRED_NS", &ns);

    let mut cfg = javdb_desktop::config::AppConfig::default();
    let big_cookie = (0..40)
        .map(|i| format!("cookie_name_{i}={}", "v".repeat(60)))
        .collect::<Vec<_>>()
        .join("; ");
    assert!(
        big_cookie.len() > 2500,
        "构造的 Cookie 需超过 Win32 单块 2560 字节限制"
    );
    cfg.set_cookie_plain(&big_cookie).unwrap();
    assert!(
        cfg.cookie_enc.is_empty(),
        "存入凭据管理器后 config.cookie_enc 必须清空"
    );
    assert_eq!(cfg.cookie_plain(), big_cookie);

    // 模拟写入 config.json 到隔离临时文件，确认文件内容不含 Cookie 明文或 Cookie 值片段
    let tmp = std::env::temp_dir().join(format!("cfg_sec_{}.json", std::process::id()));
    let s = serde_json::to_string_pretty(&cfg).unwrap();
    std::fs::write(&tmp, &s).unwrap();
    let disk_txt = std::fs::read_to_string(&tmp).unwrap();
    assert!(!disk_txt.contains("cookie_name_0="));

    cfg.set_cookie_plain("").unwrap();
    assert_eq!(cfg.cookie_plain(), "");
    std::env::remove_var("JAVDB_CRED_NS");
    let _ = std::fs::remove_file(tmp);
    let _unused: HashMap<String, String> = HashMap::new();
}

#[test]
fn inspect_shot_queue_plans_download_for_unloaded_placeholders() {
    use javdb_desktop::magnet_inspect::plan_shot_fetch_queue;
    let urls = vec!["u1".to_string(), "u2".to_string(), "u3".to_string()];
    // 首次 apply_inspect_result 预填了 3 个未加载占位 -> 必须 3 个全部进入下载队列
    let pre = vec![
        ("u1".to_string(), false),
        ("u2".to_string(), false),
        ("u3".to_string(), false),
    ];
    let (merged, need) = plan_shot_fetch_queue(&pre, &urls, 8);
    assert_eq!(merged.len(), 3);
    assert_eq!(need, urls);

    // 加载完成后再次点击 -> 不重复下载已加载项
    let loaded = vec![
        ("u1".to_string(), true),
        ("u2".to_string(), true),
        ("u3".to_string(), true),
    ];
    let (_, need2) = plan_shot_fetch_queue(&loaded, &urls, 8);
    assert!(need2.is_empty());
}
