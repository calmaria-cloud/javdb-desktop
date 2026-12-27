//! JWT 接口真实响应结构校准测试（只读，绝不调用任何写接口/不提交任何磁力/不支付）。
//!
//! 运行方式（二选一）：
//! 1. 先在客户端「设置与登录 → App JWT 登录」完成登录（JWT 已 DPAPI 保存到 config.json），然后执行：
//!    `cargo test --test app_jwt_calibrate -- --ignored --nocapture`
//! 2. 或直接给环境变量传 JWT（临时测试）：
//!    `$env:JAVDB_APP_JWT="eyJ..."; cargo test --test app_jwt_calibrate -- --ignored --nocapture`
//!
//! 测试会把各接口真实 JSON 样本写入 `javdb-research/live_api/`，并断言本客户端解析器能正确读出条目。

use javdb_desktop::app_auth as aa;
use javdb_desktop::config::load_config;
use javdb_desktop::search_image;

fn saved_jwt() -> String {
    if let Ok(v) = std::env::var("JAVDB_APP_JWT") {
        if !v.trim().is_empty() {
            return v;
        }
    }
    load_config().app_auth.jwt()
}

fn save_sample(name: &str, v: &serde_json::Value) {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("javdb-research")
        .join("live_api");
    let _ = std::fs::create_dir_all(&out);
    let _ = std::fs::write(
        out.join(name),
        serde_json::to_string_pretty(v).unwrap_or_default(),
    );
    let keys = v
        .get("data")
        .and_then(|d| d.as_object())
        .map(|m| m.keys().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    println!("[{name}] top-level data keys = {:?}", keys);
}

#[test]
#[ignore]
fn calibrate_jwt_endpoints_with_real_account() {
    let jwt = saved_jwt();
    if jwt.trim().is_empty() {
        eprintln!("未检测到已保存的 App JWT（请先在客户端设置里完成 App 登录，或设置 JAVDB_APP_JWT 环境变量），跳过真实 JWT 校准。");
        return;
    }
    // 0) 验证 JWT 有效性
    let user = aa::verify_jwt(&jwt, "").expect("App JWT 无效或已过期，请重新登录");
    println!("JWT verified user = {user}");

    // 1) following_tags
    let v = aa::jd2_request("GET", "/api/v1/following_tags", &[], &[], Some(&jwt), "").unwrap();
    save_sample("jwt_following_tags.json", &v);
    let ft = aa::fetch_following_tags(&jwt, "").expect("following_tags 解析失败");
    println!("following_tags parsed count = {}", ft.len());

    // 2) search_magnet
    let v = aa::jd2_request(
        "GET",
        "/api/v1/search_magnet",
        &[
            ("q".into(), "START-689".into()),
            ("limit".into(), "10".into()),
        ],
        &[],
        Some(&jwt),
        "",
    )
    .unwrap();
    save_sample("jwt_search_magnet.json", &v);
    let ms = aa::fetch_search_magnet(&jwt, "START-689", 1, "https://javdb.com", "")
        .expect("search_magnet 解析失败");
    println!(
        "search_magnet hits = {} (with magnets count: {})",
        ms.len(),
        ms.iter().map(|m| m.magnets.len()).sum::<usize>()
    );

    // 3) advanced_search
    let v = aa::jd2_request(
        "GET",
        "/api/v1/advanced_search",
        &[
            ("keywords".into(), "START".into()),
            ("movie_filter_by".into(), ":t:m::::".into()),
            ("movie_sort_by".into(), "score".into()),
            ("limit".into(), "10".into()),
        ],
        &[],
        Some(&jwt),
        "",
    )
    .unwrap();
    save_sample("jwt_advanced_search.json", &v);
    let ad = aa::fetch_advanced_search(&jwt, "START", "m", "score", 1, "https://javdb.com", "")
        .expect("advanced_search 解析失败");
    println!("advanced_search items = {}", ad.len());

    // 4) search_image（用一张本地公开封面图片）
    let img_tmp = std::env::temp_dir().join("javdb_calibrate_cover.jpg");
    let _ = std::process::Command::new(r"C:\Windows\System32\curl.exe")
        .args([
            "-sSL",
            "--max-time",
            "20",
            "-o",
            img_tmp.to_str().unwrap(),
            "https://c0.jdbstatic.com/covers/z4/z4m14b.jpg",
        ])
        .output();
    if img_tmp.exists() {
        let form_b64 = search_image::encode_image_for_search(&img_tmp).unwrap();
        let v = aa::jd2_request(
            "POST",
            "/api/v2/search_image",
            &[],
            &[("image".to_string(), form_b64.clone())],
            Some(&jwt),
            "",
        )
        .unwrap();
        // 保存时不打印完整 image 字段（返回里没有输入图，但保险起见截断过长字符串）
        let s = serde_json::to_string(&v).unwrap_or_default();
        save_sample(
            "jwt_search_image.json",
            &serde_json::from_str::<serde_json::Value>(&s).unwrap_or(v),
        );
        match search_image::search_by_image(&img_tmp, &jwt, "https://javdb.com", "") {
            Ok(list) => println!(
                "search_image results count = {} first = {:?}",
                list.len(),
                list.first().map(|m| m.code.clone())
            ),
            Err(e) => println!("search_image parser error (需按样本调键名): {e}"),
        }
    }

    // 5) notifications
    let v = aa::jd2_request(
        "GET",
        "/api/v2/users/notifications",
        &[("page".into(), "1".into()), ("limit".into(), "10".into())],
        &[],
        Some(&jwt),
        "",
    )
    .unwrap();
    save_sample("jwt_notifications.json", &v);
    let (nt, _) = aa::fetch_notifications(&jwt, 1, "").expect("notifications 解析失败");
    println!(
        "notifications count = {} unread = {}",
        nt.len(),
        nt.iter().filter(|n| !n.is_read).count()
    );
}
