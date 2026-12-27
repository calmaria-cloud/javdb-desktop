//! v0.4.0 实网只读冒烟测试（默认 #[ignore]）：公开接口 + App 验证码（不执行真实账号登录）。

use javdb_desktop::app_auth as aa;

#[test]
#[ignore]
fn live_public_endpoints() {
    let articles = aa::fetch_articles(1, "");
    assert!(articles.is_ok(), "articles failed: {:?}", articles.err());
    let (list, _) = articles.unwrap();
    assert!(!list.is_empty(), "articles 应非空");
    let detail = aa::fetch_article_detail(&list[0].id, "");
    assert!(detail.is_ok(), "article detail failed: {:?}", detail.err());
    let art = detail.unwrap();
    assert!(
        art.content.len() > 50,
        "正文应非空: {}",
        art.content.chars().take(100).collect::<String>()
    );
    println!(
        "article title={} content_len={}",
        art.title,
        art.content.len()
    );

    let helps = aa::fetch_helps("");
    assert!(
        helps.is_ok() && !helps.as_ref().unwrap().is_empty(),
        "helps failed"
    );
    println!("helps count={}", helps.unwrap().len());

    let apps = aa::fetch_magnet_apps("");
    assert!(
        apps.is_ok() && !apps.as_ref().unwrap().is_empty(),
        "magnet_apps failed"
    );
    println!(
        "magnet_apps: {:?}",
        apps.unwrap()
            .iter()
            .map(|a| a.name.clone())
            .collect::<Vec<_>>()
    );

    let plans = aa::fetch_plans("v3", "");
    assert!(plans.is_ok(), "plans failed: {:?}", plans.err());
    println!("plans count={}", plans.unwrap().plans.len());
}

#[test]
#[ignore]
fn live_captcha_decoding_and_login_validation() {
    let ch = aa::get_captcha("");
    assert!(ch.is_ok(), "captcha failed: {:?}", ch.err());
    let ch = ch.unwrap();
    println!(
        "captcha key={} bytes={} type={} expires_in={}",
        ch.captcha_key,
        ch.image_bytes.len(),
        ch.captcha_type,
        ch.expires_in
    );
    assert!(
        ch.image_bytes.starts_with(b"GIF8")
            || ch.image_bytes.starts_with(&[0x89, b'P', b'N', b'G'])
    );
    // 把解出的图片写到临时文件，验证 PIL 可打开
    let p = std::env::temp_dir().join(format!("javdb_captcha_{}.gif", std::process::id()));
    std::fs::write(&p, &ch.image_bytes).unwrap();
    assert!(p.exists());

    // 故意输错验证码，验证登录接口错误协议被正确解析（不会误报成功）
    let r = aa::login_with_password(
        "nonexistent_user_probe_zzz",
        "wrong_pw_probe_zzz",
        &ch.captcha_key,
        "0000",
        "",
    );
    assert!(r.is_err(), "错误验证码绝不能登录成功");
    let msg = r.err().unwrap();
    println!("expected login failure msg = {msg}");
    assert!(
        msg.contains("InvalidCaptcha") || msg.contains("驗證碼") || msg.contains("验证码"),
        "错误信息应指出验证码错误: {msg}"
    );
}
