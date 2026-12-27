use javdb_desktop::client::{PageTarget, WorkerCmd, WorkerEvent};
use javdb_desktop::parser::adjust_page_param;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::Duration;

/// 启动一个本地模拟 JavDB 的 HTTP 服务，用于验证客户端 HTTP 请求链路（不依赖外网与代理）。
#[test]
fn end_to_end_against_local_mock_server() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let base = format!("http://127.0.0.1:{port}");

    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first_line = String::new();
            if reader.read_line(&mut first_line).is_err() {
                continue;
            }
            let mut cookie_seen = String::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                    break;
                }
                if line.to_ascii_lowercase().starts_with("cookie:") {
                    cookie_seen = line.trim()[8..].trim().to_string();
                }
            }
            let path = first_line
                .split_whitespace()
                .nth(1)
                .unwrap_or("/")
                .to_string();
            let body = match path.as_str() {
                "/" => include_str!("fixtures/home.html").to_string(),
                p if p.starts_with("/search") => {
                    let _ = &cookie_seen;
                    include_str!("fixtures/home.html").to_string()
                }
                p if p.starts_with("/v/") => {
                    // 同时把 cookie 回显到 HTML 注释里，验证 Cookie 头确实发出
                    format!(
                        "<!--cookie:{cookie_seen}-->\n{}",
                        include_str!("fixtures/detail_z4m14b.html")
                    )
                }
                _ => "<html><body>404</body></html>".to_string(),
            };
            let status = if path == "/" || path.starts_with("/search") || path.starts_with("/v/") {
                "200 OK"
            } else {
                "404 Not Found"
            };
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nSet-Cookie: cf_test=abc; Path=/\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
            if path == "/__stop" {
                break;
            }
            // 最多服务有限个请求后自然退出（Accept 循环随 listener drop 结束）
            let _ = stream;
            let _ = reader.read(&mut [0u8; 0]);
        }
    });

    let (cmd_tx, ev_rx) = javdb_desktop::client::spawn_worker(10);
    let mut no_tunnel = javdb_desktop::tunnel::TunnelConfig::default();
    no_tunnel.enabled = false;

    // 1) 首页列表请求
    cmd_tx
        .send(WorkerCmd::FetchList {
            request_id: 101,
            target: PageTarget::Home { page: 1 },
            base_url: base.clone(),
            proxy: String::new(),
            tunnel: no_tunnel.clone(),
            cookie: "_jdb_session=test_session; locale=zh-CN".into(),
            force: true,
        })
        .unwrap();

    let mut got_home = false;
    for _ in 0..100 {
        if let Ok(ev) = ev_rx.recv_timeout(Duration::from_millis(100)) {
            if let WorkerEvent::ListResult { request_id, result } = ev {
                assert_eq!(request_id, 101);
                let lp = result.expect("home should load from mock server");
                assert_eq!(lp.items.len(), 50);
                got_home = true;
                break;
            }
        }
    }
    assert!(got_home, "timed out waiting for list result");

    // 2) 详情页请求
    cmd_tx
        .send(WorkerCmd::FetchDetail {
            request_id: 102,
            url: format!("{base}/v/z4m14b"),
            cookie: "_jdb_session=test_session; locale=zh-CN".into(),
            proxy: String::new(),
            tunnel: no_tunnel.clone(),
            base_url: base.clone(),
            force: true,
        })
        .unwrap();

    let mut got_detail = false;
    for _ in 0..100 {
        if let Ok(ev) = ev_rx.recv_timeout(Duration::from_millis(100)) {
            if let WorkerEvent::DetailResult {
                request_id, detail, ..
            } = ev
            {
                assert_eq!(request_id, 102);
                let d = detail.expect("detail should load from mock server");
                assert_eq!(d.code, "START-689");
                assert_eq!(d.magnets.len(), 1);
                got_detail = true;
                break;
            }
        }
    }
    assert!(got_detail, "timed out waiting for detail result");

    // 3) 404 错误处理
    cmd_tx
        .send(WorkerCmd::FetchDetail {
            request_id: 103,
            url: format!("{base}/not-found"),
            cookie: String::new(),
            proxy: String::new(),
            tunnel: no_tunnel.clone(),
            base_url: base.clone(),
            force: true,
        })
        .unwrap();
    let mut got_404 = false;
    for _ in 0..100 {
        if let Ok(ev) = ev_rx.recv_timeout(Duration::from_millis(100)) {
            if let WorkerEvent::DetailResult {
                request_id, detail, ..
            } = ev
            {
                if request_id == 103 {
                    assert!(detail.is_err());
                    assert!(detail.unwrap_err().contains("404"));
                    got_404 = true;
                    break;
                }
            }
        }
    }
    assert!(got_404, "404 should be surfaced as Err");

    // 关掉 cmd 发送端让 worker 退出，避免测试线程悬挂
    drop(cmd_tx);
    let _ = adjust_page_param("https://javdb.com/?page=1", 2);
}

/// 同一工作线程按账号与站点隔离服务器 Cookie，含账号的详情请求不能命中磁盘缓存。
#[test]
fn http_session_isolation_and_rejected_redirects() {
    use javdb_desktop::tunnel::TunnelConfig;
    use std::sync::mpsc;
    let local = TcpListener::bind("127.0.0.1:0").unwrap();
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", local.local_addr().unwrap());
    let other_origin = format!("http://{}", other.local_addr().unwrap());
    let second = other_origin.clone();
    let (seen_tx, seen_rx) = mpsc::channel();
    let server = thread::spawn(move || {
        for i in 0..5 {
            let (mut stream, _) = local.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut cookie = String::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() {
                    break;
                }
                if line.to_ascii_lowercase().starts_with("cookie:") {
                    cookie = line[7..].trim().to_owned();
                }
            }
            seen_tx.send(cookie).unwrap();
            let body = include_str!("fixtures/detail_z4m14b.html");
            if i == 4 {
                write!(stream, "HTTP/1.1 302 Found\r\nLocation: {second}/v/x\r\nConnection: close\r\nContent-Length: 0\r\n\r\n").unwrap();
            } else {
                write!(stream, "HTTP/1.1 200 OK\r\nSet-Cookie: from_server={i}; Path=/\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        }
    });
    let (tx, rx) = javdb_desktop::client::spawn_worker(5);
    let request = |id: u64, url: &str, cookie: &str| {
        tx.send(WorkerCmd::FetchDetail {
            request_id: id,
            url: url.into(),
            base_url: base.clone(),
            cookie: cookie.into(),
            force: false,
            proxy: String::new(),
            tunnel: TunnelConfig {
                enabled: false,
                ..Default::default()
            },
        })
        .unwrap();
        match rx.recv_timeout(Duration::from_secs(8)).unwrap() {
            WorkerEvent::DetailResult {
                request_id,
                detail,
                from_cache,
            } => {
                assert_eq!(request_id, id);
                assert!(!from_cache);
                detail.map(|d| d.code)
            }
            _ => panic!("unexpected worker event"),
        }
    };
    for (i, cookie) in ["sid=alice", "sid=alice", "sid=bob", ""].iter().enumerate() {
        assert_eq!(request(i as u64, "/v/z4m14b", cookie).unwrap(), "START-689");
        let header = seen_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(header.contains(cookie));
        if i == 1 {
            assert!(header.contains("from_server=0"));
        } else if i == 3 {
            assert_eq!(header, "");
        } else {
            assert_eq!(header, *cookie);
        }
    }
    assert!(request(5, &format!("{other_origin}/v/x"), "sid=bob")
        .unwrap_err()
        .contains("不同源"));
    assert!(request(6, "/v/redirect", "sid=bob")
        .unwrap_err()
        .contains("重定向"));
    assert_eq!(
        seen_rx.recv_timeout(Duration::from_secs(1)).unwrap(),
        "sid=bob"
    );
    server.join().unwrap();
    other.set_nonblocking(true).unwrap();
    assert_eq!(
        other.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn image_requests_have_no_login_header_or_private_referer() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/public", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut headers = Vec::new();
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() {
                break;
            }
            headers.push(line.trim().to_ascii_lowercase());
        }
        write!(
            stream,
            "HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
        )
        .unwrap();
        headers
    });
    let (tx, rx) = javdb_desktop::client::spawn_worker(5);
    tx.send(WorkerCmd::FetchImage {
        url: url.clone(),
        generation: 29,
        proxy: String::new(),
        tunnel: javdb_desktop::tunnel::TunnelConfig {
            enabled: false,
            ..Default::default()
        },
        base_url: "https://site.invalid/user?sid=private".into(),
        cache_dir: std::env::temp_dir().join(format!("img-private-test-{}", std::process::id())),
        cache_key: url.clone(),
        watermark_free: false,
        image_endpoint: String::new(),
    })
    .unwrap();
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        WorkerEvent::ImageLoaded {
            generation: 29,
            data: Err(_),
            ..
        }
    ));
    let headers = server.join().unwrap();
    assert!(headers
        .iter()
        .any(|h| h == "referer: https://site.invalid/"));
    assert!(!headers
        .iter()
        .any(|h| h.starts_with("cookie:") || h.contains("private")));
}
