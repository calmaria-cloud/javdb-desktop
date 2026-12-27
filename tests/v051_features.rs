//! v0.5.1 离线集成测试：
//! - SQLite 持久化 actors / maker 字段、FTS 搜索演员名、简繁归一化搜索
//! - 离线刮削写演员 `<actor>`、NFO 包含演员信息、poster.jpg 生成
//! - 排除 LTX + 黑白名单过滤在自动下载挑磁链环节的端到端表现
//! - watched_history 本地观看记录写入与查询
//! - XChaCha20-Poly1305 加密备份恢复不覆盖当前 Cookie/JWT

use javdb_desktop::autodl::choose_best_magnet_filtered;
use javdb_desktop::config::AutoDownloadConfig;
use javdb_desktop::model::{LinkItem, MagnetItem, MovieDetail, MovieSummary};
use javdb_desktop::scraper_lib;
use javdb_desktop::sqlite_index::LocalIndex;
use javdb_desktop::subs::Subscription;

#[test]
fn sqlite_actors_maker_and_cjk_search() {
    let idx = LocalIndex::open_in_memory().unwrap();
    let d = MovieDetail {
        id: "abc1".into(),
        url: "https://javdb.com/v/abc1".into(),
        code: "MIDE-100".into(),
        title: "溫泉旅行 特別篇".into(),
        release_date: "2025-08-01".into(),
        duration: "135 分鍾".into(),
        actors: vec![LinkItem {
            name: "天宮花南".into(),
            url: "/actors/x".into(),
        }],
        maker: vec![LinkItem {
            name: "Moodyz".into(),
            url: "/makers/y".into(),
        }],
        tags: vec![LinkItem {
            name: "單體作品".into(),
            url: "/tags/28".into(),
        }],
        ..Default::default()
    };
    idx.upsert_detail(&d).unwrap();

    let found = idx.find_movie_by_id("abc1").unwrap();
    assert_eq!(found.actors, vec!["天宮花南".to_string()]);
    assert_eq!(found.maker, "Moodyz");
    assert_eq!(found.duration, 135);

    // FTS / LIKE 搜索演员与片商
    assert_eq!(idx.search_movies("天宮花南", 10).len(), 1);
    assert_eq!(idx.search_movies("Moodyz", 10).len(), 1);
    // 简体搜索命中繁体标签「单体作品」-> 「單體作品」
    let r = idx.search_movies("单体作品", 10);
    assert!(
        r.iter().any(|m| m.id == "abc1"),
        "简体「单体作品」应能搜到繁体「單體作品」"
    );

    // 离线下落盘刮削：不写网络，NFO 含演员
    let tmp = std::env::temp_dir().join(format!("javdb_v051_scrape_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let f = tmp.join("MIDE-100.mp4");
    std::fs::write(&f, b"fake").unwrap();
    let cfg = javdb_desktop::config::MediaLibraryConfig {
        root_dir: tmp.join("out").to_string_lossy().to_string(),
        template: "{code} - {actor}".into(),
        group_by_actor: true,
        ..Default::default()
    };
    let out =
        scraper_lib::scrape_one_video(&f, &cfg, Some(&idx), false, "http://127.0.0.1:1", "", "");
    assert!(out.ok, "offline scrape failed: {}", out.message);
    let dest = std::path::PathBuf::from(&out.dest);
    assert!(
        dest.to_string_lossy().contains("天宮花南"),
        "路径应包含演员分目录: {}",
        dest.display()
    );
    let nfo = std::fs::read_to_string(dest.with_extension("nfo")).unwrap();
    assert!(
        nfo.contains("<actor><name>天宮花南</name></actor>"),
        "离线 NFO 应含演员: {nfo}"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn magnet_filter_pipeline_excludes_ltx() {
    let cfg = AutoDownloadConfig {
        exclude_ltx: true,
        blacklist_keywords: "LTX,破解".into(),
        whitelist_keywords: String::new(),
        ..Default::default()
    };
    let mags = vec![
        MagnetItem {
            url: "magnet:?xt=urn:btih:1111111111111111111111111111111111111111".into(),
            name: "ABP-1-LTX 4K 破解无水印.mp4".into(),
            size_mb: 9000.0,
            tags: vec!["高清".into()],
            ..Default::default()
        },
        MagnetItem {
            url: "magnet:?xt=urn:btih:2222222222222222222222222222222222222222".into(),
            name: "ABP-1-C 中字 1080p.mkv".into(),
            size_mb: 1800.0,
            tags: vec!["中字".into()],
            ..Default::default()
        },
    ];
    let sub = Subscription {
        auto_dl_min_score: 0,
        auto_dl_only_cn: false,
        ..Default::default()
    };
    let (picked, _) = choose_best_magnet_filtered(&sub, &mags, Some(&cfg)).unwrap();
    assert!(
        picked.name.contains("ABP-1-C"),
        "应选中原版中字而非 LTX 破解: {}",
        picked.name
    );
}

#[test]
fn watched_history_keeps_movie_metadata() {
    let idx = LocalIndex::open_in_memory().unwrap();
    let m = MovieSummary {
        id: "w1".into(),
        code: "SSIS-1".into(),
        title: "看过测试".into(),
        ..Default::default()
    };
    idx.upsert_movie(&m, "test").unwrap();
    idx.record_watched(&m, false).unwrap();
    assert_eq!(idx.watched_count_total(), 1);
    assert_eq!(idx.watched_list(10)[0].code, "SSIS-1");

    // 凭据切换与真实恢复在独立测试进程 account_backup 中完成。
}
