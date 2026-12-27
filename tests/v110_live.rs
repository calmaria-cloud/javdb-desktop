//! 1.1.0 线上链路实测（默认 #[ignore]，发布前显式运行）：
//! 1) 官方 startup 动态备用域名 AES 解密、clock_offset 校时与 App API 动态域名签名调用；
//! 2) 移动端 CDN 原图 XOR 解密与无水印图片尺寸/画质校验；
//! 3) WhatsLink 磁力验车与截图真实图片下载。

#[test]
#[ignore]
fn live_v110_domain_startup_and_signed_api_call() {
    let tmp = std::env::temp_dir().join(format!("javdb_live_dm_{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    javdb_desktop::domain_manager::set_storage_dir_for_test(Some(tmp.clone()));

    let cfg = javdb_desktop::domain_manager::refresh_startup("", 20)
        .expect("官方 startup 动态域名拉取解密失败");
    println!(
        "api_domains ({}): {:?}",
        cfg.api_domains.len(),
        cfg.api_domains
    );
    println!(
        "active_domain={} clock_offset={} image_endpoint={}",
        cfg.active_domain, cfg.clock_offset, cfg.image_endpoint
    );
    assert!(!cfg.api_domains.is_empty(), "解密出的 apiDomains 不能为空");
    assert!(cfg.clock_offset.abs() <= 86400, "clock_offset 超出合理范围");
    assert!(tmp.join("domain_state.json").exists());

    // 用动态域名列表 + clock_offset 签名时间发起一次真实 JD2 签名请求
    let data = javdb_desktop::app_api::jd2_get("/api/v1/movies/recommend", &[], "")
        .expect("动态域名+校时后签名 App API 调用失败");
    let txt = data.to_string();
    assert!(txt.contains("id") || txt.contains("name") || data.is_array() || data.is_object());
    println!(
        "live signed API via dynamic domain OK, data keys preview len={}",
        txt.len()
    );

    javdb_desktop::domain_manager::set_storage_dir_for_test(None);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
#[ignore]
fn live_v110_mobile_cdn_xor_image_is_watermark_free_original() {
    use javdb_desktop::client::{spawn_worker, WorkerCmd, WorkerEvent};
    use javdb_desktop::image_cache::{decrypt_app_image, mobile_original_url};

    let web_url = "https://c0.jdbstatic.com/covers/xw/XWYgG.jpg".to_string();
    let mobile_url = mobile_original_url(&web_url, "").unwrap();
    assert_eq!(
        mobile_url,
        "https://tp.spfcas.com/rhe951l4q/covers/xw/XWYgG.jpg"
    );

    // 直接请求原始移动端 URL，确认线上字节是 XOR 加密而非标准 JPEG
    let raw = reqwest::blocking::Client::builder()
        .user_agent("Dart/3.4 (dart:io)")
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .unwrap()
        .get(&mobile_url)
        .send()
        .unwrap();
    assert!(raw.status().is_success());
    let raw_bytes = raw.bytes().unwrap().to_vec();
    assert_ne!(
        &raw_bytes[..3],
        &[0xFF, 0xD8, 0xFF],
        "移动端原始字节预期是加密的，实测首三字节 {:02x?}",
        &raw_bytes[..3]
    );
    let dec = decrypt_app_image(&raw_bytes);
    assert_eq!(
        &dec[..4],
        &[0xFF, 0xD8, 0xFF, 0xE0],
        "XOR 还原后应为标准 JFIF JPEG 头"
    );
    let img_mob = image::load_from_memory(&dec).unwrap();
    println!(
        "mobile decrypted image = {}x{}",
        img_mob.width(),
        img_mob.height()
    );

    // 走完整客户端 Worker（watermark_free=true）验证缓存键与自动原图优先逻辑
    let cache_dir = std::env::temp_dir().join(format!("javdb_live_wm_{}", std::process::id()));
    std::fs::create_dir_all(&cache_dir).unwrap();
    let (tx, rx) = spawn_worker(20);
    tx.send(WorkerCmd::FetchImage {
        url: web_url.clone(),
        proxy: String::new(),
        tunnel: javdb_desktop::tunnel::TunnelConfig::default(),
        generation: 0,
        base_url: "https://javdb.com".into(),
        cache_dir: cache_dir.clone(),
        cache_key: javdb_desktop::image_cache::image_cache_key(&web_url, true),
        watermark_free: true,
        image_endpoint: String::new(),
    })
    .unwrap();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(45);
    let out_bytes = loop {
        assert!(std::time::Instant::now() < deadline, "Worker 下载原图超时");
        if let Ok(WorkerEvent::ImageLoaded { url, data, .. }) =
            rx.recv_timeout(std::time::Duration::from_secs(5))
        {
            if url == web_url {
                break data.expect("Worker 下载图片失败");
            }
        }
    };
    let img_out = image::load_from_memory(&out_bytes).unwrap();
    assert_eq!(
        (img_out.width(), img_out.height()),
        (img_mob.width(), img_mob.height())
    );
    // 落盘文件也必须是可直接解码的标准 JPEG
    let disk_p = javdb_desktop::image_cache::cache_disk_path(&cache_dir, &web_url, true);
    let disk_bytes = std::fs::read(&disk_p).unwrap();
    assert_eq!(&disk_bytes[..3], &[0xFF, 0xD8, 0xFF]);
    let _ = std::fs::remove_dir_all(&cache_dir);
    println!("worker watermark_free end-to-end OK (disk cache is standard JPEG)");
}

#[test]
#[ignore]
fn live_v110_whatslink_inspect_and_screenshot() {
    // 使用当前 WhatsLink 已收录的真实哈希（来自今日实测在库样本）
    let hashes = [
        "3326fbda51be2ef3b3a573cd71511410787429ea",
        "412a630efde1e5852fbd3c4d4014fda30f75d79e",
    ];
    let mut last_err = String::new();
    for h in hashes {
        match javdb_desktop::magnet_inspect::inspect_magnet_cached(h, "") {
            Ok(res) => {
                println!(
                    "inspect OK: name={} count={} size={} shots={}",
                    res.name,
                    res.file_count,
                    res.total_size,
                    res.screenshots.len()
                );
                assert!(res.file_count > 0);
                assert!(res.total_size > 1024 * 1024);
                assert!(!res.screenshots.is_empty());
                if let Some(u) = res.screenshots.first() {
                    let png = javdb_desktop::magnet_inspect::fetch_image_bytes(u, None, "")
                        .expect("下载验车截图失败");
                    let img = image::load_from_memory(&png).expect("截图不是合法图片");
                    println!(
                        "screenshot PNG decoded {}x{} ({} bytes)",
                        img.width(),
                        img.height(),
                        png.len()
                    );
                    assert!(img.width() >= 100 && img.height() >= 100);
                }
                // 缓存命中复验
                let again = javdb_desktop::magnet_inspect::inspect_magnet_cached(h, "").unwrap();
                assert!(again.cached);
                return;
            }
            Err(e) => last_err = e,
        }
    }
    panic!("所有候选哈希均未验车成功：{last_err}");
}
