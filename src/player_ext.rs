//! 外部播放器集成（mpv / PotPlayer）与观看进度记忆。
//!
//! - 本机存在 `mpv.exe`（PATH 或常见安装目录）时优先支持 mpv：播放完成后读取 `--save-position-on-quit`
//!   写入的 watch_later 文件（或者由本模块记录启动/退出时间并估算进度）；
//! - 通用方式：启动子进程并等待退出（在后台线程），按播放时长更新 SQLite `play_positions` 表；
//! - 播放签名 m3u8 只传网页来源，不将登录 Cookie 放入播放器环境或命令行。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn find_player(configured: &str) -> Option<PathBuf> {
    if !configured.trim().is_empty() {
        let p = PathBuf::from(configured.trim());
        if p.exists() {
            return Some(p);
        }
    }
    for name in ["mpv.exe", "PotPlayerMini64.exe", "vlc.exe"] {
        if let Ok(out) = Command::new("where.exe").arg(name).output() {
            if out.status.success() {
                if let Some(line) = String::from_utf8_lossy(&out.stdout).lines().next() {
                    let p = PathBuf::from(line.trim());
                    if p.exists() {
                        return Some(p);
                    }
                }
            }
        }
    }
    let defaults = [
        r"C:\Program Files\mpv\mpv.exe",
        r"C:\Program Files\VideoLAN\VLC\vlc.exe",
        r"C:\Program Files\DAUM\PotPlayer\PotPlayerMini64.exe",
    ];
    for d in defaults {
        let p = PathBuf::from(d);
        if p.exists() {
            return Some(p);
        }
    }
    None
}

pub fn is_mpv(p: &Path) -> bool {
    p.file_name()
        .map(|s| s.to_string_lossy().to_ascii_lowercase().contains("mpv"))
        .unwrap_or(false)
}

pub fn is_vlc(p: &Path) -> bool {
    p.file_name()
        .map(|s| s.to_string_lossy().to_ascii_lowercase().contains("vlc"))
        .unwrap_or(false)
}

pub(crate) fn validate_local_video(target: &str) -> Result<(), String> {
    let p = Path::new(target);
    if !p.is_absolute() || !crate::scraper_lib::is_video_file(p) || !p.is_file() {
        return Err("只能播放已存在的本地视频文件，请检查文件名和路径".into());
    }
    Ok(())
}

/// 播放本地文件或 HTTP(S) 预览 URL（后台阻塞等待进程退出，返回估算的观看秒数）。
pub fn play_and_measure(
    player: &Path,
    target: &str,
    extra_args_template: &str,
    referer: &str,
    resume_sec: u64,
) -> Result<u64, String> {
    if !target.starts_with("https://") && !target.starts_with("http://") {
        validate_local_video(target)?;
    } else {
        crate::http_safety::http_url(target)?;
    }
    if extra_args_template.contains("{cookie}") {
        return Err("播放器参数中不能使用 {cookie}，以免登录凭据显示在系统进程列表中".into());
    }
    let referer = crate::http_safety::http_url(referer)
        .map(|u| u.origin().ascii_serialization() + "/")
        .unwrap_or_default();
    let mut cmd = Command::new(player);
    if is_mpv(player) {
        cmd.arg("--force-window=yes");
        if !referer.is_empty() {
            cmd.arg(format!("--referrer={referer}"));
        }
        if resume_sec > 5 {
            cmd.arg(format!("--start={resume_sec}"));
        }
    } else if is_vlc(player) {
        if !referer.is_empty() {
            cmd.arg(format!(":http-referrer={referer}"));
        }
        if resume_sec > 5 {
            cmd.arg(format!("--start-time={resume_sec}"));
        }
    }
    // 追加自定义参数模板
    for tok in extra_args_template.split_whitespace() {
        if tok.starts_with("--referrer=") && !is_mpv(player) {
            continue;
        }
        cmd.arg(tok.replace("{referer}", &referer));
    }
    cmd.arg(target);
    cmd.stdin(Stdio::null());
    let start = std::time::Instant::now();
    let status = cmd.status().map_err(|e| format!("启动播放器失败：{e}"))?;
    let elapsed = start.elapsed().as_secs();
    if !status.success() {
        return Err(format!("播放器异常退出（退出码 {:?}）", status.code()));
    }
    Ok(resume_sec.saturating_add(elapsed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_player_kind() {
        assert!(is_mpv(Path::new("C:\\mpv\\mpv.exe")));
        assert!(is_vlc(Path::new(
            "C:\\Program Files\\VideoLAN\\VLC\\vlc.exe"
        )));
        assert!(!is_mpv(Path::new("PotPlayerMini64.exe")));
    }
}
