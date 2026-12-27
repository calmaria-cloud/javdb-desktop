//! Windows 系统通知（Toast）——通过系统自带的 Windows PowerShell 5.1 调用 WinRT API。
//!
//! 不引入额外 crate；失败时静默返回 false，应用内仍有未读角标与提醒列表。

use std::process::{Command, Stdio};

fn xml_escape(s: &str) -> String {
    let cleaned: String = s.chars().filter(|c| !c.is_control()).collect();
    cleaned
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// 弹出 Windows 10/11 系统通知。返回是否成功派发（不保证用户已看到）。
pub fn windows_toast(title: &str, body: &str) -> bool {
    if cfg!(not(target_os = "windows")) {
        return false;
    }
    let title_x = xml_escape(&title.chars().take(80).collect::<String>());
    let body_x = xml_escape(&body.chars().take(240).collect::<String>());
    let xml = format!(
        "<toast><visual><binding template=\"ToastText02\"><text id=\"1\">{title_x}</text><text id=\"2\">{body_x}</text></binding></visual></toast>"
    );
    let script = [
        "$ErrorActionPreference = 'Stop'".to_string(),
        "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null".to_string(),
        "[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null".to_string(),
        "$xml = New-Object Windows.Data.Xml.Dom.XmlDocument".to_string(),
        format!("$xml.LoadXml('{}')", xml.replace('\'', "''")),
        "$toast = New-Object Windows.UI.Notifications.ToastNotification $xml".to_string(),
        "$appId = '{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\WindowsPowerShell\\v1.0\\powershell.exe'".to_string(),
        "$notifier = [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($appId)".to_string(),
        "$notifier.Show($toast)".to_string(),
    ]
    .join("\r\n");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path =
        std::env::temp_dir().join(format!("javdb_toast_{}_{}.ps1", std::process::id(), stamp));
    // UTF-8 BOM，Windows PowerShell 5.1 才能正确读取中文
    let mut bytes = vec![0xEFu8, 0xBB, 0xBF];
    bytes.extend_from_slice(script.as_bytes());
    if std::fs::write(&path, &bytes).is_err() {
        return false;
    }
    let mut cmd = Command::new("powershell.exe");
    cmd.arg("-NoProfile")
        .arg("-NonInteractive")
        .arg("-ExecutionPolicy")
        .arg("Bypass")
        .arg("-WindowStyle")
        .arg("Hidden")
        .arg("-File")
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let ok = cmd.status().map(|s| s.success()).unwrap_or(false);
    let _ = std::fs::remove_file(&path);
    ok
}
