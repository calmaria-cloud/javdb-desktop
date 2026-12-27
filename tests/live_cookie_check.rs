use javdb_desktop::client::{spawn_worker, PageTarget, WorkerCmd, WorkerEvent};
use javdb_desktop::config::load_config;
use javdb_desktop::tunnel::TunnelConfig;
use std::time::Duration;

/// 线上联调测试（默认忽略）：使用本机已 DPAPI 加密的 Cookie 验证登录态、搜索与短评。
#[test]
#[ignore]
fn live_check_session_search_and_reviews() {
    let plain = load_config().cookie_plain();
    assert!(plain.contains("_jdb_session"), "本机配置中未找到 Cookie");

    let mut no_tun = TunnelConfig::default();
    no_tun.enabled = false;
    let (tx, rx) = spawn_worker(25);

    tx.send(WorkerCmd::CheckSession {
        request_id: 1,
        base_url: "https://javdb.com".into(),
        cookie: plain.clone(),
        proxy: String::new(),
        tunnel: no_tun.clone(),
    })
    .unwrap();
    match rx.recv_timeout(Duration::from_secs(35)).unwrap() {
        WorkerEvent::SessionChecked { result, .. } => {
            let info = result.expect("CheckSession must succeed");
            assert!(!info.username.is_empty() || !info.email.is_empty());
        }
        _ => panic!("unexpected event for CheckSession"),
    }

    tx.send(WorkerCmd::FetchList {
        request_id: 7,
        target: PageTarget::Search {
            query: "ABF-328".into(),
            kind: "all".into(),
            filter: "all".into(),
            page: 1,
            sort: "0".into(),
        },
        base_url: "https://javdb.com".into(),
        proxy: String::new(),
        tunnel: no_tun.clone(),
        cookie: plain.clone(),
        force: true,
    })
    .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(40);
    loop {
        match rx.recv_timeout(Duration::from_secs(35)).unwrap() {
            WorkerEvent::SearchResult { result, .. } => {
                let sr = result.expect("Search must succeed");
                assert!(!sr.movies.items.is_empty());
                break;
            }
            _ => assert!(std::time::Instant::now() < deadline),
        }
    }

    tx.send(WorkerCmd::FetchReviews {
        base_url: "https://javdb.com".into(),
        movie_url: "https://javdb.com/v/78vkJ".into(),
        page_url: "https://javdb.com/v/78vkJ/reviews/lastest".into(),
        cookie: plain,
        proxy: String::new(),
        tunnel: no_tun,
    })
    .unwrap();
    match rx.recv_timeout(Duration::from_secs(35)).unwrap() {
        WorkerEvent::ReviewsLoaded { result, .. } => {
            let page = result.expect("FetchReviews must succeed");
            assert!(page.items.len() >= 5);
            assert!(page.next_page_url.is_some());
        }
        _ => panic!("unexpected event for FetchReviews"),
    }
}
