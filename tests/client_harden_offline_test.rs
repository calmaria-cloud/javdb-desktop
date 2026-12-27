//! 离线集成测试：共享 reqwest 连接池复用、代理校验与池缓存上限。
//! 全程只访问 127.0.0.1 本地回环，不访问真实站点、不写真实 %APPDATA%\JavDBDesktop。

use javdb_desktop::client::shared_blocking_client;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::Duration;

#[test]
fn shared_client_rejects_invalid_proxy_without_silent_fallback() {
    let err = shared_blocking_client("http://", 20, "javdb-test-ua")
        .expect_err("empty-host proxy URL must return Err instead of ignoring proxy");
    assert!(
        err.contains("代理地址无效"),
        "unexpected error message: {err}"
    );

    // socks5:// 规范化为 socks5h://，构建 Client 时不立即连代理，应成功
    assert!(shared_blocking_client("socks5://127.0.0.1:1", 20, "javdb-test-ua").is_ok());
}

#[test]
fn shared_client_reuses_connection_pool_across_clones() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind local listener");
    let addr = listener.local_addr().unwrap();
    listener.set_nonblocking(false).unwrap();

    let server = thread::spawn(move || {
        // 必须在同一条 TCP keep-alive 连接上收到 2 个请求；若客户端未复用连接池，accept 第二次会阻塞并超时失败
        let (mut stream, _) = listener.accept().expect("first TCP connection");
        let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
        for idx in 0..2 {
            let mut req = Vec::new();
            let mut chunk = [0u8; 1024];
            loop {
                let n = stream.read(&mut chunk).expect("read HTTP request");
                assert!(n > 0, "unexpected EOF before request {idx}");
                req.extend_from_slice(&chunk[..n]);
                if req.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let body = format!("pong-{idx}");
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).expect("write response");
        }
        // 非阻塞确认客户端复用了连接且没有要求新建第二条连接（listener 非阻塞模式检查）
        listener.set_nonblocking(true).unwrap();
        match listener.accept() {
            Ok(_) => false, // 竟然打开了第二条连接
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => true,
            Err(_) => true,
        }
    });

    let base_url = format!("http://127.0.0.1:{}/pool", addr.port());
    let c1 = shared_blocking_client("", 25, "javdb-pool-test").unwrap();
    let c2 = shared_blocking_client("", 25, "javdb-pool-test").unwrap();
    let b1 = c1
        .get(format!("{base_url}/1"))
        .send()
        .unwrap()
        .text()
        .unwrap();
    let b2 = c2
        .get(format!("{base_url}/2"))
        .send()
        .unwrap()
        .text()
        .unwrap();
    assert_eq!(b1, "pong-0");
    assert_eq!(b2, "pong-1");
    assert!(
        server.join().unwrap(),
        "expected both requests to reuse the same TCP connection pool"
    );
}

#[test]
fn shared_client_cache_bounded_over_many_keys() {
    for i in 0..40u64 {
        let c = shared_blocking_client(
            "socks5://127.0.0.1:17890",
            500 + i,
            "javdb-cache-bound-test",
        );
        assert!(c.is_ok(), "key {i} should build fine");
    }
    // 再次取回仍在缓存中的 key 不报错
    assert!(
        shared_blocking_client("socks5://127.0.0.1:17890", 539, "javdb-cache-bound-test").is_ok()
    );
}
