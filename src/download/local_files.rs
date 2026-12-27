//! 本地文件操作只信任下载目录中的明确路径。aria2 无删除数据接口，
//! 因此删除前重新读取其文件清单，逐个核实，保留同目录的其它内容。

use super::{aria_call, parse_aria_item, DownloadConfig, DownloadItem};
use serde_json::{json, Value};
use std::fs;
use std::path::{Component, Path, PathBuf};

pub(super) fn valid_leaf(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.ends_with(['.', ' '])
        && !name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        && !name.chars().any(char::is_control)
}

fn relative_child<'a>(root: &Path, path: &'a Path) -> Option<&'a Path> {
    if !root.is_absolute() || root.components().any(|c| c == Component::ParentDir) {
        return None;
    }
    let rel = path.strip_prefix(root).ok()?;
    if rel.as_os_str().is_empty()
        || !rel
            .components()
            .all(|c| matches!(c, Component::Normal(name) if name.to_str().is_some_and(valid_leaf)))
    {
        return None;
    }
    Some(rel)
}

/// 以实际文件列表为准，不能根据未经核实的种子名拼接操作路径。
pub(super) fn aria_content_path(dir: &str, files: &Value) -> Option<PathBuf> {
    let root = Path::new(dir);
    let files = files.as_array()?;
    let first = Path::new(files.first()?["path"].as_str()?);
    let relative = relative_child(root, first)?;
    if files.len() == 1 {
        return Some(first.to_path_buf());
    }
    let folder = root.join(relative.components().next()?);
    for file in files {
        relative_child(&folder, Path::new(file["path"].as_str()?))?;
    }
    Some(folder)
}

fn is_local_endpoint(endpoint: &str) -> bool {
    let Ok(url) = url::Url::parse(endpoint) else {
        return false;
    };
    match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        _ => false,
    }
}

fn link_or_junction(md: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        md.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
    }
    #[cfg(not(windows))]
    md.file_type().is_symlink()
}

/// 远端路径必须显式指定本地共享目录。本机也不允许操作保存目录本身或跳出目录。
pub(super) fn check_path(
    cfg: &DownloadConfig,
    item: &DownloadItem,
    path: &Path,
) -> Result<(), String> {
    let (configured, endpoint) = if item.client == "aria2" {
        (cfg.aria2_dir.trim(), &cfg.aria2_url)
    } else {
        (cfg.qb_save_path.trim(), &cfg.qb_url)
    };
    let root = Path::new(&item.save_path);
    let rel = relative_child(root, path).ok_or("无法确认内容位于下载目录内，已取消文件操作")?;
    if configured.is_empty() && !is_local_endpoint(endpoint) {
        return Err("远程下载器需配置可在本机访问的保存目录才能操作文件".into());
    }
    if !configured.is_empty() {
        let allowed = fs::canonicalize(configured).map_err(|e| format!("下载目录不可用：{e}"))?;
        if !fs::canonicalize(root)
            .map_err(|e| format!("任务目录不可用：{e}"))?
            .starts_with(&allowed)
        {
            return Err("任务路径与配置的下载目录不符".into());
        }
    }
    let mut part = root.to_path_buf();
    for name in rel {
        part.push(name);
        match fs::symlink_metadata(&part) {
            Ok(md) if link_or_junction(&md) => {
                return Err("拒绝操作包含链接或目录联接的下载路径".into())
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(format!("检查下载路径失败：{e}")),
        }
    }
    Ok(())
}

pub(super) fn deletion_plan(
    cfg: &DownloadConfig,
    item: &DownloadItem,
) -> Result<Vec<PathBuf>, String> {
    let content = Path::new(&item.content_path);
    check_path(cfg, item, content)?;
    let status = aria_call(
        cfg,
        "aria2.tellStatus",
        vec![
            json!(item.gid),
            json!(["gid", "infoHash", "status", "dir", "files", "followedBy"]),
        ],
    )?;
    let live = parse_aria_item(&status).ok_or("任务已变化，请刷新后再试")?;
    if live.gid != item.gid
        || live.hash != item.hash
        || live.save_path != item.save_path
        || live.content_path.is_empty()
        || live.content_path != item.reported_path
    {
        return Err("任务或文件路径已变化，请刷新后再试".into());
    }
    let source = Path::new(&live.content_path);
    if content != source && (source.parent() != content.parent() || source.exists()) {
        return Err("重命名后的路径与原任务不一致，请检查本地文件".into());
    }
    let mut paths = Vec::new();
    for file in status["files"].as_array().ok_or("无法取得任务文件清单")? {
        if file["selected"] == "false" || file["selected"] == false {
            continue;
        }
        let original = Path::new(file["path"].as_str().ok_or("任务文件路径为空")?);
        let path = if source == original {
            content.to_path_buf()
        } else {
            content.join(relative_child(source, original).ok_or("任务包含不安全的文件路径")?)
        };
        check_path(cfg, item, &path)?;
        if path.is_dir() {
            return Err("文件清单包含目录，已取消删除".into());
        }
        paths.push(path);
    }
    if paths.is_empty() {
        return Err("没有可确认的任务文件，可选择仅移除任务".into());
    }
    Ok(paths)
}

pub(super) fn remove_files(
    cfg: &DownloadConfig,
    item: &DownloadItem,
    paths: &[PathBuf],
) -> Result<(), String> {
    let content = Path::new(&item.content_path);
    for path in paths {
        check_path(cfg, item, path)?;
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                return Err(format!(
                    "任务已移除，但删除文件 {} 失败：{e}",
                    path.display()
                ))
            }
        }
        // 仅清理空的目录，保留同目录中的私人文件、NFO 等。
        for dir in path
            .ancestors()
            .skip(1)
            .take_while(|p| p.starts_with(content))
        {
            if fs::remove_dir(dir).is_err() {
                break;
            }
        }
    }
    Ok(())
}
