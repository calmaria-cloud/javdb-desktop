//! v0.5.0 集成测试：
//! - 单实例锁（同进程幂等，跨进程互斥通过 spawn 第二个进程测试）
//! - 订阅分页补漏（`should_fetch_next_page` 决策逻辑 + `adjust_page_param` 翻页 URL 保持已有参数）
//! - 自动下载重试退避策略（记录失败 → retry_wait → 到期可查询 → 成功清除）
//! - 智能片库 SQL 规则查询
//! - 以图搜片表单编码与结果解析
//! - 本地刮削器在线模式 mock（抓搜索页 → 详情页 → 生成增强 NFO 与移动归档）

use javdb_desktop::autodl_retry as retry;
use javdb_desktop::config::{AutoDownloadConfig, MediaLibraryConfig};
use javdb_desktop::model::MovieSummary;
use javdb_desktop::scraper_lib;
use javdb_desktop::smart_lists::SmartRule;
use javdb_desktop::sqlite_index::LocalIndex;
use javdb_desktop::subs::should_fetch_next_page;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::time::Duration;

#[test]
fn sub_paging_gapfill_decision() {
    let known: std::collections::HashSet<String> =
        ["a", "b", "c"].into_iter().map(|s| s.to_string()).collect();
    let old = vec![MovieSummary {
        id: "a".into(),
        ..Default::default()
    }];
    let new1 = vec![MovieSummary {
        id: "d".into(),
        ..Default::default()
    }];
    let mixed = vec![
        MovieSummary {
            id: "d".into(),
            ..Default::default()
        },
        MovieSummary {
            id: "a".into(),
            ..Default::default()
        },
    ];

    // 首次未初始化（建基线）也要翻页：否则第 2~4 页的存量从没进 seen，下一轮会被当新片（B13-01 修复）
    assert!(should_fetch_next_page(false, 1, 4, &new1, &known));
    assert!(!should_fetch_next_page(false, 4, 4, &new1, &known));
    // 已初始化：第 1 页全是新片，继续第 2 页
    assert!(should_fetch_next_page(true, 1, 4, &new1, &known));
    // 第 2 页还有新片，继续第 3 页
    assert!(should_fetch_next_page(true, 2, 4, &new1, &known));
    // 达到 max_pages 停止
    assert!(!should_fetch_next_page(true, 4, 4, &new1, &known));
    // 本页全部已见 -> 停止
    assert!(!should_fetch_next_page(true, 2, 4, &old, &known));
    // 混合新旧 -> 继续翻页补漏（非重叠页）
    assert!(should_fetch_next_page(true, 2, 4, &mixed, &known));
    // 空页停止
    assert!(!should_fetch_next_page(true, 2, 4, &[], &known));

    // adjust_page_param 保留原有 href 参数
    let u1 = javdb_desktop::parser::adjust_page_param("/actors/rmZmD?c10=1", 3);
    assert!(
        u1.contains("c10=1") && u1.contains("page=3"),
        "保留原 query 并改 page: {u1}"
    );
}

#[test]
fn auto_download_retry_backoff_schedule() {
    let idx = LocalIndex::open_in_memory().unwrap();
    let cfg = AutoDownloadConfig {
        max_retries: 2,
        retry_base_minutes: 30,
        ..Default::default()
    };
    let now = 1_800_000_000i64;

    // 1. 网络错误：安排第 1 次重试（30 分钟后）
    let sched1 = retry::record_attempt_outcome(
        &idx,
        "m1",
        "ABP-1",
        "kw:1",
        "ABP",
        "",
        false,
        "网络请求失败：timeout",
        &cfg,
        now,
    );
    assert!(sched1);
    assert!(
        idx.due_auto_retry_tasks(now + 100).is_empty(),
        "30 分钟前不应提前重试"
    );
    let due = idx.due_auto_retry_tasks(now + 1801);
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].1, "m1");

    // 2. 第 2 次失败：指数退避 60 分钟
    let sched2 = retry::record_attempt_outcome(
        &idx,
        "m1",
        "ABP-1",
        "kw:1",
        "ABP",
        "",
        false,
        "详情页暂无磁链",
        &cfg,
        now + 2000,
    );
    assert!(sched2);
    assert!(idx.due_auto_retry_tasks(now + 2000 + 3500).is_empty());
    assert_eq!(idx.due_auto_retry_tasks(now + 2000 + 3601).len(), 1);

    // 3. 超过 max_retries=2 -> 不再安排
    let sched3 = retry::record_attempt_outcome(
        &idx,
        "m1",
        "ABP-1",
        "kw:1",
        "ABP",
        "",
        false,
        "详情页暂无磁链",
        &cfg,
        now + 10000,
    );
    assert!(!sched3);
    assert!(idx.due_auto_retry_tasks(now + 1000000).is_empty());

    // 4. 成功发送后不再重试
    retry::record_attempt_outcome(
        &idx,
        "m1",
        "ABP-1",
        "kw:1",
        "ABP",
        "u",
        true,
        "ok",
        &cfg,
        now + 10001,
    );
    assert!(idx.auto_download_already_sent("m1"));
}

#[test]
fn smart_list_sql_rules() {
    let idx = LocalIndex::open_in_memory().unwrap();
    let items = vec![
        MovieSummary {
            id: "1".into(),
            code: "AAA-1".into(),
            title: "高分女仆".into(),
            score: Some(4.6),
            tags: vec!["中字".into(), "女仆".into()],
            has_magnet: true,
            magnets_count: 3,
            duration: 150,
            release_date: "2025-01-01".into(),
            ..Default::default()
        },
        MovieSummary {
            id: "2".into(),
            code: "BBB-2".into(),
            title: "普通剧情".into(),
            score: Some(4.4),
            tags: vec!["剧情".into()],
            has_magnet: true,
            magnets_count: 1,
            duration: 90,
            release_date: "2025-02-01".into(),
            ..Default::default()
        },
        MovieSummary {
            id: "3".into(),
            code: "CCC-3".into(),
            title: "低分中字".into(),
            score: Some(3.5),
            tags: vec!["中字".into()],
            has_magnet: false,
            duration: 120,
            ..Default::default()
        },
    ];
    idx.upsert_movies(&items, "test").unwrap();

    let r = SmartRule {
        min_score: 4.3,
        only_cn: true,
        only_magnet: true,
        min_duration: 120,
        ..Default::default()
    };
    let out = idx.query_smart_movies(&r);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].id, "1");

    let excl = SmartRule {
        include_tags: vec!["剧情".into()],
        exclude_tags: vec!["中字".into()],
        min_score: 0.0,
        ..Default::default()
    };
    let out2 = idx.query_smart_movies(&excl);
    assert_eq!(out2.len(), 1);
    assert_eq!(out2[0].code, "BBB-2");
}

type Handler = dyn Fn(&str, &[u8]) -> (u16, String) + Send + Sync;

fn start_mock(handler: Arc<Handler>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let mut buf: Vec<u8> = Vec::new();
            let mut tmp = [0u8; 8192];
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
                            while buf.len() < p + 4 + cl {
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
            let path = head
                .lines()
                .next()
                .unwrap_or("")
                .split_whitespace()
                .nth(1)
                .unwrap_or("")
                .to_string();
            let body = &buf[head_end.min(buf.len())..];
            let (status, resp) = handler(&path, body);
            let resp = resp.replace(
                "https://c0.jdbstatic.com/",
                &format!("http://{addr}/mock-cdn/"),
            );
            let out = format!("HTTP/1.1 {status} OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", resp.len(), resp);
            let _ = stream.write_all(out.as_bytes());
        }
    });
    format!("http://{addr}")
}

#[test]
fn scraper_online_mock_pipeline() {
    // 用内置 fixture HTML 做详情页响应，搜索页用一个指向 /v/z4m14b 的最小卡片页

    let card_html = r#"<div class="movie-list"><div class="item"><a href="/v/z4m14b" class="box"><div class="video-title"><strong>START-689</strong> test</div></a></div></div>"#.to_string();
    let raw_detail = include_str!("fixtures/detail_z4m14b.html");

    let raw_for_closure = raw_detail.to_string();
    let base = start_mock(Arc::new(move |path, _body| {
        if path.starts_with("/search") {
            (200, card_html.clone())
        } else if path.starts_with("/v/z4m14b") {
            (200, raw_for_closure.clone())
        } else {
            (404, "nf".into())
        }
    }));

    let tmp = std::env::temp_dir().join(format!("javdb_scrape_online_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let f = tmp.join("START-689.mkv");
    std::fs::write(&f, b"video-bytes").unwrap();
    let cfg = MediaLibraryConfig {
        root_dir: tmp.join("lib").to_string_lossy().to_string(),
        template: "{code} ({year})".into(),
        group_by_actor: false,
        group_by_maker: false,
        write_actor_info: true,
    };
    // 在线模式 fetch_detail_html 使用 curl 直连 mock server URL（127.0.0.1 无需代理）
    let out = scraper_lib::scrape_one_video(&f, &cfg, None, true, &base, "", "");
    assert!(
        out.ok,
        "online scrape failed: {} (msg={})",
        out.ok, out.message
    );
    let nfo =
        std::fs::read_to_string(std::path::PathBuf::from(&out.dest).with_extension("nfo")).unwrap();
    assert!(nfo.contains("START-689"), "NFO 应包含番号: {nfo}");
    assert!(nfo.contains("<actor>"), "在线抓取应写入演员标签: {nfo}");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn write_actor_info_toggle_controls_nfo_actor_tags() {
    use javdb_desktop::model::{LinkItem, MovieDetail};
    let d = MovieDetail {
        id: "testid1".into(),
        code: "TEST-101".into(),
        title: "测试影片".into(),
        actors: vec![LinkItem {
            name: "测试演员".into(),
            url: "/actors/x".into(),
        }],
        ..Default::default()
    };
    let with_actor = scraper_lib::build_enhanced_nfo_with_options(&d, true);
    let without_actor = scraper_lib::build_enhanced_nfo_with_options(&d, false);
    assert!(with_actor.contains("<actor><name>测试演员</name></actor>"));
    assert!(
        !without_actor.contains("<actor>"),
        "关闭 write_actor_info 后 NFO 不应包含演员标签: {without_actor}"
    );
    assert!(
        without_actor.contains("TEST-101"),
        "关闭演员信息不应影响番号等基础字段"
    );
}

#[test]
fn last_check_at_and_compact_grid_roundtrip_in_config() {
    use javdb_desktop::config::AppConfig;
    let mut cfg = AppConfig::default();
    assert!(!cfg.appearance.compact_grid);
    assert_eq!(cfg.update.last_check_at, 0);
    cfg.appearance.compact_grid = true;
    cfg.update.last_check_at = 1_700_123_456;
    let s = serde_json::to_string(&cfg).unwrap();
    let back: AppConfig = serde_json::from_str(&s).unwrap();
    assert!(back.appearance.compact_grid);
    assert_eq!(back.update.last_check_at, 1_700_123_456);
}
