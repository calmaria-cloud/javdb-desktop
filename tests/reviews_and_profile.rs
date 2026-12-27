use javdb_desktop::parser::*;

#[test]
fn live_profile_username_not_overwritten_by_edit_form() {
    let html = include_str!("fixtures/profile_live.html");
    let p = parse_profile(html).expect("live profile should parse");
    assert_eq!(p.username, "calmaria", "got: {p:?}");
    assert!(
        p.user_type.contains("普通用户"),
        "user_type={}",
        p.user_type
    );
    assert!(
        detect_block_reason(html, "https://javdb.com/users/profile").is_none(),
        "200 page with CF JSD script must NOT be flagged as challenge"
    );
}

#[test]
fn parses_review_fragment_fields_and_magnet_links() {
    let html = include_str!("fixtures/_v_5Ay7_reviews_lastest.html");
    let rp = parse_reviews(html, "https://javdb.com/v/5Ay7/reviews/lastest");
    assert_eq!(rp.items.len(), 9, "expected 9 review items");
    assert!(
        rp.next_page_url.is_none(),
        "single page should have no next url"
    );
    let r0 = &rp.items[0];
    assert_eq!(r0.id, "268619588");
    assert_eq!(r0.author, "hc***4");
    assert_eq!(r0.score, 5);
    assert_eq!(r0.likes, 48);
    assert_eq!(r0.date, "2026-12-14");
    assert!(r0.content.contains("西山阿姨"));
    assert!(r0.like_url.contains("/reviews/268619588/like"));

    let html2 = include_str!("fixtures/_v_z4m14b_reviews_lastest.html");
    let rp2 = parse_reviews(html2, "https://javdb.com/v/z4m14b/reviews/lastest");
    assert!(
        rp2.items.iter().any(|r| !r.magnets.is_empty()),
        "expected magnet links embedded in review content"
    );
}

#[test]
fn parses_multi_page_review_next_url() {
    let html = include_str!("fixtures/reviews_multi.html");
    let rp = parse_reviews(html, "https://javdb.com/v/78vkJ/reviews/lastest");
    assert_eq!(rp.items.len(), 10);
    assert_eq!(
        rp.next_page_url.as_deref(),
        Some("https://javdb.com/v/78vkJ/reviews/lastest?page=2")
    );
}

#[test]
fn detail_parses_related_groups() {
    let html = include_str!("fixtures/detail_z4m14b.html");
    let d = parse_movie_detail(html, "https://javdb.com/v/z4m14b").unwrap();
    assert!(!d.related_groups.is_empty(), "expected related groups");
    assert!(d.related_groups.iter().any(|g| g.items.len() >= 5));
    assert!(!d.csrf_token.is_empty());
}
