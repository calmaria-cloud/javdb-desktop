use javdb_desktop::app_api;
use javdb_desktop::image_cache::decrypt_app_image;
use javdb_desktop::model::MovieSummary;

#[test]
fn decrypts_app_cdn_xor_jpeg_fixture() {
    let raw = include_bytes!("fixtures/app_cover_enc.jpg");
    // 确认夹具本身是加密的（不是 FF D8 FF）
    assert!(!raw.starts_with(&[0xFF, 0xD8, 0xFF]));
    let dec = decrypt_app_image(raw);
    assert!(
        dec.starts_with(&[0xFF, 0xD8, 0xFF]),
        "decrypted bytes should start with JPEG SOI"
    );
    let img = image::load_from_memory(&dec).expect("decrypted cover should decode via image crate");
    assert!(img.width() > 50 && img.height() > 50);

    // 明文图片原样透传
    let plain = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46];
    assert_eq!(decrypt_app_image(&plain).as_ref(), &plain[..]);
}

#[test]
fn movie_summary_backward_compatible_json() {
    let old_json = r#"{"id":"abc","path":"https://javdb.com/v/abc","code":"ABC-123","title":"Test","cover_url":"","release_date":"2025-01-01","score":4.0,"score_text":"4.0分","tags":[],"has_magnet":true}"#;
    let m: MovieSummary =
        serde_json::from_str(old_json).expect("old library.json entry should deserialize");
    assert_eq!(m.magnets_count, 0);
    assert_eq!(m.code, "ABC-123");
}

#[test]
#[ignore]
fn live_app_api_verified_endpoints() {
    let groups = app_api::fetch_actors_groups("").expect("actors groups");
    assert!(groups.len() == 3 && groups[1].items.len() >= 5);
    println!("actors group[1] count = {}", groups[1].items.len());

    let bio = app_api::fetch_actor_bio(&groups[1].items[0].id, "").expect("actor bio");
    assert!(!bio.name.is_empty());
    println!(
        "actor bio name={} videos={} other_name={}",
        bio.name, bio.videos_count, bio.other_name
    );

    let (period, recs) =
        app_api::fetch_recommend(622, "https://javdb.com", "").expect("recommend 622");
    assert_eq!(period, 622);
    assert_eq!(recs.len(), 10);
    println!(
        "recommend 622 first code={} duration={} cover={}",
        recs[0].code, recs[0].duration, recs[0].cover_url
    );

    let (latest, _) = app_api::fetch_latest("m", 1, "https://javdb.com", "").expect("latest");
    assert!(latest.len() >= 5);

    let reviews = app_api::fetch_reviews_api("z4m14b", "").expect("reviews api");
    assert!(reviews.len() >= 5);
    assert!(
        !reviews[0].author.is_empty() && !reviews[0].author.contains('*'),
        "App reviews should have unmasked username, got {}",
        reviews[0].author
    );
    println!(
        "review author={} likes={} watched_count={}",
        reviews[0].author, reviews[0].likes, reviews[0].watched_count
    );

    let lists = app_api::fetch_related_lists("z4m14b", "").expect("related lists");
    assert!(lists.len() >= 1);
}
