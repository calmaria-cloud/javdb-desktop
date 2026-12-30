//! 默认跳过。前两项仅读取公开清单，最后一项可在隔离目录下载及解压，不应用更新。

use javdb_desktop::{
    config::{GITHUB_UPDATE_MANIFEST, LEGACY_UPDATE_MANIFEST},
    updater::{self, UpdateInfo},
};

fn github_manifest() -> UpdateInfo {
    let info = updater::fetch_signed_manifest(GITHUB_UPDATE_MANIFEST, "")
        .expect("GitHub 发布清单下载或验签失败");
    let version = info.version.trim_start_matches('v');
    let filename = format!("javdb-desktop-v{version}-win64.zip");
    let releases = GITHUB_UPDATE_MANIFEST
        .strip_suffix("/latest/download/manifest.json")
        .unwrap();
    let github_zip = format!("{releases}/download/v{version}/{filename}");
    // 首发清单签名覆盖旧下载地址，不能直接改写 URL。
    let legacy_zip = LEGACY_UPDATE_MANIFEST.replace("manifest.json", &filename);
    assert!(info.url == github_zip || (version == "1.0.0" && info.url == legacy_zip));
    info
}

#[test]
#[ignore = "读取 GitHub 公开更新清单"]
fn live_github_update_manifest() {
    let info = github_manifest();
    let current = env!("CARGO_PKG_VERSION");
    let available = updater::check_update(GITHUB_UPDATE_MANIFEST, "").unwrap();
    assert_eq!(
        available.as_ref().map(|i| &i.version),
        updater::version_gt(&info.version, current).then_some(&info.version)
    );
}

#[test]
#[ignore = "只读比对 GitHub 和旧兼容入口，不下载更新包"]
fn live_update_channels_match() {
    let github = github_manifest();
    let legacy =
        updater::fetch_signed_manifest(LEGACY_UPDATE_MANIFEST, "").expect("旧入口下载或验签失败");
    assert_eq!(legacy.version, github.version);
    assert_eq!(legacy.url, github.url);
    assert_eq!(legacy.sha256, github.sha256);
    assert_eq!(legacy.notes, github.notes);
    assert_eq!(legacy.sig, github.sig);
    assert_eq!(legacy.sig_v2, github.sig_v2);
    let available = updater::check_update(LEGACY_UPDATE_MANIFEST, "").unwrap();
    assert_eq!(
        available.as_ref().map(|i| &i.version),
        updater::version_gt(&github.version, env!("CARGO_PKG_VERSION")).then_some(&github.version)
    );
    println!(
        "installed={} signed={} newer={}",
        env!("CARGO_PKG_VERSION"),
        github.version,
        available.is_some()
    );
}

#[test]
#[ignore = "仅在隔离目录测试暂存，不启动或应用更新"]
fn live_client_worker_stages_update_from_github() {
    use javdb_desktop::client::{spawn_worker, WorkerCmd, WorkerEvent};
    use std::{env, fs, process::Command, time::Duration};

    // 工作线程自行加载配置。只给测试子进程设置临时目录和独立凭据命名空间。
    const CHILD: &str = "JAVDB_UPDATE_TEST_CHILD";
    let Ok(id) = env::var(CHILD) else {
        let id = format!(
            "javdb-update-{}",
            javdb_desktop::device_store::random_uuid_v4()
        );
        let root = env::temp_dir().join(&id);
        fs::create_dir(&root).unwrap();
        let status = Command::new(env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "live_client_worker_stages_update_from_github",
            ])
            .env(CHILD, &id)
            .env("JAVDB_CRED_NS", &id)
            .env("APPDATA", &root)
            .status();
        fs::remove_dir_all(&root).unwrap();
        assert!(status.unwrap().success(), "隔离暂存测试失败");
        return;
    };
    assert!(id.starts_with("javdb-update-"));
    assert!(id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
    assert_eq!(env::var("JAVDB_CRED_NS").unwrap(), id);
    let root = env::temp_dir().join(id);
    assert!(fs::read_dir(&root).unwrap().next().is_none());
    let stage = root.join("JavDBDesktop").join("updates");
    assert_eq!(updater::update_stage_dir(), stage);

    let info = github_manifest();
    let newer = updater::version_gt(&info.version, env!("CARGO_PKG_VERSION"));
    let (tx, rx) = spawn_worker(25);
    tx.send(WorkerCmd::DownloadAndStageUpdate {
        info,
        proxy: String::new(),
    })
    .unwrap();
    let result = loop {
        if let WorkerEvent::UpdateStaged { result } =
            rx.recv_timeout(Duration::from_secs(360)).unwrap()
        {
            break result;
        }
    };
    if !newer {
        assert!(result.unwrap_err().contains("不高于当前版本"));
        assert!(!stage.exists(), "同版或旧版不得创建暂存目录");
        return;
    }
    let staged = result.expect("新版更新包下载、校验或解压失败");
    assert!(staged.path().starts_with(&stage));
    assert!(staged.path().ends_with("javdb-desktop.exe"));
    assert!(staged.path().metadata().unwrap().len() > 0);
}
