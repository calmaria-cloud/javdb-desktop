use javdb_desktop::parser::*;

#[test]
fn parses_cloud_lists_and_want_watch_and_list_detail() {
    let lists_html = include_str!("fixtures/user_users_lists.html");
    let cl = parse_cloud_lists(lists_html, "https://javdb.com/users/lists");
    assert_eq!(cl.len(), 1, "user has 1 cloud list in fixture");
    assert_eq!(cl[0].id, "5EGqb9");
    assert_eq!(cl[0].name, "预设清单");
    assert_eq!(cl[0].count, 7);
    assert!(cl[0].url.contains("/users/list_detail?id=5EGqb9"));

    let cp = parse_cloud_page(lists_html, "https://javdb.com/users/lists", 1);
    assert_eq!(cp.lists.len(), 1);

    let want_html = include_str!("fixtures/user_users_want_watch_videos.html");
    let wp = parse_cloud_page(want_html, "https://javdb.com/users/want_watch_videos", 1);
    assert_eq!(
        wp.movies.len(),
        2,
        "want watch should have 2 movies, got {:?}",
        wp.movies.iter().map(|m| &m.code).collect::<Vec<_>>()
    );
    assert_eq!(wp.batch_kind, "want_watch");
    assert!(wp.batch_url.ends_with("/users/batch_remove"));
    assert!(wp.batch_confirm.contains("__N__"));

    let detail_html = include_str!("fixtures/list_detail_sample.html");
    let lp = parse_cloud_page(
        detail_html,
        "https://javdb.com/users/list_detail?id=5EGqb9",
        1,
    );
    assert_eq!(lp.movies.len(), 7, "list detail should have 7 movies");
    assert_eq!(lp.batch_kind, "list_videos");
    assert_eq!(lp.batch_list_id, "5EGqb9");

    let actors_html = include_str!("fixtures/user_users_collection_actors.html");
    let ap = parse_cloud_page(actors_html, "https://javdb.com/users/collection_actors", 1);
    assert!(
        !ap.entities.is_empty(),
        "collection actors should extract entity links"
    );
}

#[test]
fn parses_simple_lists_json_checkboxes() {
    let json_str = include_str!("fixtures/simple_lists_sample.json");
    let opts = parse_simple_lists_json(json_str).expect("simple_lists json");
    assert_eq!(opts.len(), 1);
    assert_eq!(opts[0].list_id, "5EGqb9");
    assert_eq!(opts[0].video_id, "z4m14b");
    assert!(!opts[0].checked);
    assert!(opts[0].label.contains("预设清单"));
}

#[test]
#[ignore]
fn live_fetch_cloud_endpoints_via_worker() {
    use javdb_desktop::client::{spawn_worker, WorkerCmd, WorkerEvent};
    use javdb_desktop::tunnel::TunnelConfig;
    use std::time::Duration;
    let cookie = javdb_desktop::config::load_config().cookie_plain();
    let (tx, rx) = spawn_worker(25);
    let mut no_tun = TunnelConfig::default();
    no_tun.enabled = false;

    for (rid, path) in [
        (1u64, "/users/lists"),
        (2u64, "/users/want_watch_videos"),
        (3u64, "/users/list_detail?id=5EGqb9"),
    ] {
        tx.send(WorkerCmd::FetchCloud {
            request_id: rid,
            url: format!("https://javdb.com{path}"),
            base_url: "https://javdb.com".into(),
            proxy: String::new(),
            tunnel: no_tun.clone(),
            cookie: cookie.clone(),
        })
        .unwrap();
    }
    let mut seen = std::collections::HashSet::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while seen.len() < 3 && std::time::Instant::now() < deadline {
        if let Ok(WorkerEvent::CloudLoaded { request_id, result }) =
            rx.recv_timeout(Duration::from_secs(20))
        {
            match result {
                Ok(cp) => {
                    println!(
                        "cloud {} -> lists={} movies={} entities={}",
                        request_id,
                        cp.lists.len(),
                        cp.movies.len(),
                        cp.entities.len()
                    );
                    if request_id == 1 {
                        assert_eq!(cp.lists.len(), 1);
                    }
                    if request_id == 2 {
                        assert_eq!(cp.movies.len(), 2);
                    }
                    if request_id == 3 {
                        assert_eq!(cp.movies.len(), 7);
                    }
                    seen.insert(request_id);
                }
                Err(e) => panic!("cloud {} failed: {e}", request_id),
            }
        }
    }
    assert_eq!(seen.len(), 3);
}
