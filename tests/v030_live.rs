//! v0.3.0 实网冒烟测试（默认 #[ignore]，手动 `cargo test --test v030_live -- --ignored --nocapture` 运行）。
//! 依赖本机 `%APPDATA%\JavDBDesktop\config.json` 中已保存的登录 Cookie。

use javdb_desktop::client::{spawn_worker, WorkerCmd, WorkerEvent};
use javdb_desktop::config::load_config;
use javdb_desktop::notify::windows_toast;
use std::time::{Duration, Instant};

#[test]
#[ignore]
fn live_poll_subscriptions_worker() {
    let cfg = load_config();
    let cookie = cfg.cookie_plain();
    assert!(
        !cookie.is_empty(),
        "需要已保存的 Cookie（%APPDATA%\\JavDBDesktop\\config.json）"
    );
    let (tx, rx) = spawn_worker(cfg.timeout_secs);
    tx.send(WorkerCmd::PollSubscriptions {
        subs: vec![
            ("actor:/actors/rmZmD".into(), "/actors/rmZmD".into()),
            ("kw:abp".into(), "/search?q=ABP&f=all".into()),
        ],
        base_url: cfg.base_url.clone(),
        cookie,
        proxy: cfg.proxy.clone(),
        tunnel: cfg.tunnel.clone(),
    })
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        assert!(Instant::now() < deadline, "轮询超时");
        match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(WorkerEvent::SubscriptionsPolled { outcomes }) => {
                for (id, res) in &outcomes {
                    match res {
                        Ok(items) => println!(
                            "{id}: {} items, first={:?}",
                            items.len(),
                            items.first().map(|m| (
                                m.code.clone(),
                                m.title.chars().take(30).collect::<String>()
                            ))
                        ),
                        Err(e) => println!("{id}: ERR {e}"),
                    }
                }
                let actor_ok = outcomes.iter().any(|(id, r)| {
                    id.contains("rmZmD") && r.as_ref().map(|v| !v.is_empty()).unwrap_or(false)
                });
                let kw_ok = outcomes.iter().any(|(id, r)| {
                    id == "kw:abp" && r.as_ref().map(|v| !v.is_empty()).unwrap_or(false)
                });
                assert!(actor_ok, "演员页轮询失败");
                assert!(kw_ok, "关键词搜索轮询失败");
                break;
            }
            Ok(_) => continue,
            Err(e) => panic!("recv error {e}"),
        }
    }
}

#[test]
#[ignore]
fn live_toast() {
    let ok = windows_toast(
        "JavDB Desktop 追更测试",
        "发现新片：ABP-123 · 这是一条测试通知",
    );
    println!("toast dispatched: {ok}");
    assert!(ok, "Windows 通知派发失败");
}

#[test]
#[ignore]
fn live_magnet_apps_and_public_meta() {
    // 验证新版本仍可正常读取公开 App 接口（启动元数据），确保没破坏既有功能
    let (hot, _mk, domains) = javdb_desktop::app_api::fetch_startup_meta("");
    println!("hot={} domains={:?}", hot.len(), domains);
    assert!(!domains.is_empty());
}
