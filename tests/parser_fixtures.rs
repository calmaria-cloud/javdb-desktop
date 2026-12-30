use javdb_desktop::config::normalize_cookie_input;
use javdb_desktop::parser::*;

#[test]
fn parses_home_list_with_dedup_and_scores() {
    let html = include_str!("fixtures/home.html");
    let lp = parse_list_page(html, "https://javdb.com/", 1);
    assert_eq!(lp.items.len(), 50, "首页样本应有 50 个去重后的影片条目");
    assert_eq!(lp.next_href.as_deref(), Some("https://javdb.com/?page=2"));

    let first = &lp.items[0];
    assert_eq!(first.id, "5Ay7");
    assert_eq!(first.code, "NKKD-038");
    assert!(first.title.contains("泥酔BUS NTR"));
    assert_eq!(
        first.cover_url,
        "https://c0.jdbstatic.com/covers/5a/5Ay7.jpg"
    );
    assert!((first.score.unwrap() - 4.42).abs() < 0.001);

    let fc2 = lp
        .items
        .iter()
        .find(|m| m.id == "gyKQp7")
        .expect("FC2 card");
    assert_eq!(fc2.release_date, "2026-11-17");
    assert!(fc2.tags.iter().any(|t| t == "含磁链"));
    assert!(fc2.has_magnet);
}

#[test]
fn parses_detail_z4m14b_with_metadata_magnets_and_samples() {
    let html = include_str!("fixtures/detail_z4m14b.html");
    let d = parse_movie_detail(html, "https://javdb.com/v/z4m14b").unwrap();
    assert_eq!(d.code, "START-689");
    assert!(d.title.starts_with("結婚前に身につけたい痴女SEXマナー講座"));
    assert_eq!(d.release_date, "2027-01-06");
    assert_eq!(d.duration, "149 分鍾");
    assert_eq!(d.maker[0].name, "SOD Create");
    assert_eq!(d.director[0].name, "前田文豪");
    assert_eq!(d.actors[0].name, "天神羽衣");
    assert!(d.tags.len() >= 5);
    assert_eq!(d.cover_url, "https://c0.jdbstatic.com/covers/z4/z4m14b.jpg");
    assert_eq!(d.magnets.len(), 1);
    assert!(d.magnets[0]
        .url
        .starts_with("magnet:?xt=urn:btih:ec0612d952c24cad50ae8f19a99624c8d65e8a21"));
    assert!(
        d.magnets[0].url.contains("&dn="),
        "磁力参数里的 &amp; 应被还原为 &"
    );
    assert_eq!(d.magnets[0].date, "2026-12-15");
    assert!((d.magnets[0].size_mb - 4280.0).abs() < 0.1);
    assert!(d.magnets[0].tags.iter().any(|t| t == "高清"));
    assert_eq!(d.samples.len(), 20);
    assert_eq!(d.samples.len(), d.sample_thumbs.len());
    assert!(d.samples[0].ends_with("/z4m14b_l_0.jpg"));
    assert!(d.sample_thumbs[0].ends_with("/z4m14b_s_0.jpg"));
}

#[test]
fn missing_or_lazy_thumbnail_does_not_shift_sample_indices() {
    let html = r#"
        <img class="video-cover" src="/placeholder.jpg" data-original="/covers/main.jpg">
        <a class="tile-item" href="/samples/first.jpg"></a>
        <a class="tile-item" href="/samples/second.jpg">
            <img src="/placeholder.png" data-src="//cdn.example/second-small.jpg">
        </a>
        <a class="tile-item" href="/samples/third.jpg"><img src="/third-small.jpg"></a>
    "#;
    let d = parse_movie_detail(html, "https://mirror.example/v/demo").unwrap();
    assert_eq!(d.cover_url, "https://mirror.example/covers/main.jpg");
    assert_eq!(d.samples[1], "https://mirror.example/samples/second.jpg");
    assert_eq!(
        d.sample_thumbs,
        [
            "",
            "https://cdn.example/second-small.jpg",
            "https://mirror.example/third-small.jpg"
        ]
    );
}

#[test]
fn parses_detail_moz1mm_multiple_magnets_and_actors() {
    let html = include_str!("fixtures/detail_mOz1mM.html");
    let d = parse_movie_detail(html, "https://javdb.com/v/mOz1mM").unwrap();
    assert_eq!(d.code, "RKPrime.26.12.13");
    assert_eq!(d.title, "Paddle Ball Gets Heated");
    assert_eq!(d.magnets.len(), 3);
    assert_eq!(d.actors.len(), 2);
    assert_eq!(d.maker[0].name, "RealityKings");
    assert_eq!(d.magnets[1].meta, "391MB, 1個文件");
    assert!(d.magnets[1].size_mb > 390.0 && d.magnets[1].size_mb < 391.0 + 1.0);
    assert_eq!(d.samples.len(), 6);
}

#[test]
fn detects_region_block_and_cookie_json() {
    let block_html = r#"<html><head><title>Attention Required! | Cloudflare</title></head><body>Due to copyright restrictions, access to this site is prohibited in the country where your internet is located.</body></html>"#;
    assert!(detect_block_reason(block_html, "https://javdb.com/").is_some());
    assert!(parse_movie_detail(block_html, "https://javdb.com/v/abc").is_err());

    let json_cookie = r#"[{"name":"_jdb_session","value":"abc123","domain":".javdb.com"},{"name":"locale","value":"zh-CN"}]"#;
    assert_eq!(
        normalize_cookie_input(json_cookie),
        "_jdb_session=abc123; locale=zh-CN"
    );
    assert_eq!(normalize_cookie_input("Cookie: a=1; b=2"), "a=1; b=2");
}

#[test]
fn builds_correct_urls_and_page_params() {
    use javdb_desktop::client::PageTarget;
    let base = "https://javdb.com";
    assert_eq!(
        PageTarget::Home { page: 1 }.to_url(base),
        "https://javdb.com/"
    );
    assert_eq!(
        PageTarget::Home { page: 3 }.to_url(base),
        "https://javdb.com/?page=3"
    );
    let s = PageTarget::Search {
        query: "中字 ABC".into(),
        kind: "actor".into(),
        filter: "all".into(),
        page: 2,
        sort: "0".into(),
    }
    .to_url(base);
    assert!(
        s.starts_with("https://javdb.com/search?q=%E4%B8%AD%E5%AD%97+ABC&f=actor&page=2"),
        "got {s}"
    );
    // 网页版排序参数 sb：0 相关度（默认，不附加） / 1 发布时间
    let s_sorted = PageTarget::Search {
        query: "abc".into(),
        kind: "all".into(),
        filter: "all".into(),
        page: 1,
        sort: "1".into(),
    }
    .to_url(base);
    assert_eq!(s_sorted, "https://javdb.com/search?q=abc&f=all&page=1&sb=1");
    let k = PageTarget::Search {
        query: "abc".into(),
        kind: "cnsub".into(),
        filter: "all".into(),
        page: 1,
        sort: "0".into(),
    }
    .to_url(base);
    assert_eq!(k, "https://javdb.com/search?q=abc&f=cnsub&page=1");
    let u = PageTarget::Url {
        title: "t".into(),
        href: "/tags?c1=157".into(),
    }
    .to_url(base);
    assert_eq!(u, "https://javdb.com/tags?c1=157");
    assert_eq!(
        adjust_page_param("https://javdb.com/search?q=ABC&f=all&page=2", 1),
        "https://javdb.com/search?q=ABC&f=all"
    );
    assert_eq!(
        adjust_page_param("https://javdb.com/search?q=ABC&f=all", 3),
        "https://javdb.com/search?q=ABC&f=all&page=3"
    );
}

#[test]
fn parses_profile_username() {
    let html = include_str!("fixtures/profile.html");
    let p = parse_profile(html).expect("profile should parse");
    assert!(
        !p.username.is_empty(),
        "username={} email={}",
        p.username,
        p.email
    );
    assert!(p.user_type.contains("普通用户"));
}
