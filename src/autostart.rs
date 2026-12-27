//! 开机自启（HKCU\Software\Microsoft\Windows\CurrentVersion\Run）与启动时静默最小化到托盘。

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

fn run_cmd(cmd: &mut std::process::Command) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd
        .output()
        .map_err(|e| format!("执行 reg.exe 失败：{e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn is_autostart_enabled() -> bool {
    let mut cmd = std::process::Command::new("reg.exe");
    cmd.args([
        "query",
        "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run",
        "/v",
        "JavDBDesktop",
    ]);
    run_cmd(&mut cmd)
        .map(|s| s.contains("javdb-desktop.exe"))
        .unwrap_or(false)
}

pub fn set_autostart(enabled: bool, minimize_to_tray: bool) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let key = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    if !enabled {
        let mut del = std::process::Command::new("reg.exe");
        del.args(["delete", key, "/v", "JavDBDesktop", "/f"]);
        let _ = run_cmd(&mut del);
        return Ok("已关闭开机自启".into());
    }
    let val = if minimize_to_tray {
        format!("\"{}\" --start-minimized", exe.display())
    } else {
        format!("\"{}\"", exe.display())
    };
    let mut add = std::process::Command::new("reg.exe");
    add.args([
        "add",
        key,
        "/v",
        "JavDBDesktop",
        "/t",
        "REG_SZ",
        "/d",
        &val,
        "/f",
    ]);
    run_cmd(&mut add)?;
    Ok(format!("已开启开机自启：{val}"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn query_does_not_panic() {
        let _ = super::is_autostart_enabled();
    }
}
