//! 下载器集成：qBittorrent Web API v2 与 aria2 JSON-RPC。
//!
//! - 发送磁力链接到已配置的下载器
//! - 轮询任务进度并镜像到 SQLite `downloads` 表
//! - 完成后按 `[番号] 标题` 重命名（qB 走 API / aria2 走本地文件系统），
//!   并生成 Kodi 兼容的 `{番号}.nfo` 与 `{番号}-poster.jpg`
//!
//! 所有请求都直连本机/局域网下载器（`no_proxy()`），不会走 JavDB 的代理隧道。

use crate::config::DownloadConfig;
use crate::model::MovieSummary;
use crate::sqlite_index::{is_done_status, DownloadRecord, LocalIndex};
use reqwest::blocking::Client;
use reqwest::header::{CONTENT_TYPE, COOKIE, REFERER};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod local_files;

fn now_ts() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 一次下载任务（统一 qBittorrent 与 aria2 的字段）。
#[derive(Clone, Debug, Default)]
pub struct DownloadItem {
    pub hash: String,
    pub gid: String,
    pub name: String,
    pub progress: f64,
    /// 归一化状态：downloading / queued / paused / completed / error / removed
    pub status: String,
    pub size_bytes: u64,
    pub dlspeed: u64,
    pub eta: i64,
    pub save_path: String,
    pub content_path: String,
    /// aria2 保留的原始路径。本机重命名后用于核对任务文件清单。
    pub reported_path: String,
    pub client: String,
    pub error: String,
}

pub fn status_label(code: &str) -> &'static str {
    match code {
        "downloading" => "下载中",
        "queued" => "排队中",
        "paused" => "已暂停",
        "completed" => "已完成",
        "error" => "出错",
        "removed" => "已移除",
        "checking" => "校验中",
        _ => "未知",
    }
}

fn http_client() -> Result<Client, String> {
    Client::builder()
        .timeout(Duration::from_secs(12))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(|e| format!("初始化下载器 HTTP 客户端失败：{e}"))
}

// ---------------------------------------------------------------------------
// qBittorrent Web API v2
// ---------------------------------------------------------------------------

struct QbSession {
    client: Client,
    base: String,
    cookie: Option<String>,
}

impl QbSession {
    fn open(cfg: &DownloadConfig) -> Result<Self, String> {
        let base = cfg.qb_url.trim().trim_end_matches('/').to_string();
        if base.is_empty() {
            return Err("尚未配置 qBittorrent 地址".into());
        }
        let client = http_client()?;
        let resp = client
            .post(format!("{base}/api/v2/auth/login"))
            .header(REFERER, &base)
            .header("Origin", &base)
            .form(&[
                ("username", cfg.qb_username.trim()),
                ("password", cfg.qb_password().as_str()),
            ])
            .send()
            .map_err(|e| format!("连接 qBittorrent 失败（{base}）：{e}"))?;
        let status = resp.status().as_u16();
        let cookie = resp
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|s| {
                let first = s.split(';').next()?.trim();
                // qBittorrent 4.x 使用 SID，5.1+ 改为 QBT_SID_<port>（实测 5.3.1 为 QBT_SID_18080）
                if let Some(v) = first.strip_prefix("SID=") {
                    Some(format!("SID={v}"))
                } else if let Some((k, v)) = first.split_once('=') {
                    if k.starts_with("QBT_SID") && !v.is_empty() {
                        Some(format!("{k}={v}"))
                    } else {
                        None
                    }
                } else {
                    None
                }
            });
        let body = resp.text().unwrap_or_default();
        if status == 401 || status == 403 {
            return Err(format!(
                "qBittorrent 登录被拒绝（HTTP {status}）。请检查用户名/密码；若 WebUI 开启了「Host header 验证」需关闭，或把 127.0.0.1 加入白名单。"
            ));
        }
        if !(200..300).contains(&status) || body.trim() == "Fails." {
            return Err(format!(
                "qBittorrent 登录失败（HTTP {status}）：{}",
                body.chars().take(80).collect::<String>()
            ));
        }
        Ok(Self {
            client,
            base,
            cookie,
        })
    }

    fn get(&self, path: &str) -> Result<String, String> {
        let mut req = self
            .client
            .get(format!("{}{}", self.base, path))
            .header(REFERER, &self.base);
        if let Some(c) = &self.cookie {
            req = req.header(COOKIE, c);
        }
        let resp = req
            .send()
            .map_err(|e| format!("qBittorrent 请求失败：{e}"))?;
        let status = resp.status().as_u16();
        let text = resp.text().unwrap_or_default();
        if !(200..300).contains(&status) {
            return Err(format!(
                "qBittorrent 返回 HTTP {status}：{}",
                text.chars().take(120).collect::<String>()
            ));
        }
        Ok(text)
    }

    fn post_form(&self, path: &str, form: &[(&str, &str)]) -> Result<String, String> {
        let mut req = self
            .client
            .post(format!("{}{}", self.base, path))
            .header(REFERER, &self.base)
            .header("Origin", &self.base)
            .form(form);
        if let Some(c) = &self.cookie {
            req = req.header(COOKIE, c);
        }
        let resp = req
            .send()
            .map_err(|e| format!("qBittorrent 请求失败：{e}"))?;
        let status = resp.status().as_u16();
        let text = resp.text().unwrap_or_default();
        if !(200..300).contains(&status) || text.trim() == "Fails." {
            return Err(format!(
                "qBittorrent 返回 HTTP {status}：{}",
                text.chars().take(120).collect::<String>()
            ));
        }
        Ok(text)
    }

    fn add(&self, cfg: &DownloadConfig, magnet: &str) -> Result<(), String> {
        let category = cfg.effective_qb_category();
        let mut form: Vec<(&str, &str)> = vec![("urls", magnet), ("category", &category)];
        let save_path = cfg.qb_save_path.trim();
        if !save_path.is_empty() {
            form.push(("savepath", save_path));
        }
        let body = self.post_form("/api/v2/torrents/add", &form)?;
        if body.trim() == "Fails." {
            return Err("qBittorrent 拒绝添加（可能磁力已在列表中，或任务数达到上限）".into());
        }
        Ok(())
    }

    fn list(&self, cfg: &DownloadConfig) -> Result<Vec<DownloadItem>, String> {
        let category = cfg.effective_qb_category();
        let enc: String = url::form_urlencoded::byte_serialize(category.as_bytes()).collect();
        let body = self.get(&format!("/api/v2/torrents/info?category={enc}"))?;
        let arr: Vec<Value> =
            serde_json::from_str(&body).map_err(|e| format!("qBittorrent 返回格式异常：{e}"))?;
        let mut out = Vec::new();
        for v in &arr {
            let hash = jstr(v, "hash").to_lowercase();
            if hash.is_empty() {
                continue;
            }
            let state = jstr(v, "state");
            // qBittorrent v4: pausedDL / pausedUP；v5：stoppedDL / stoppedUP
            let name = jstr(v, "name");
            let save_path = jstr(v, "save_path");
            let mut content_path = jstr(v, "content_path");
            if content_path.is_empty() && !save_path.is_empty() {
                content_path = Path::new(&save_path)
                    .join(&name)
                    .to_string_lossy()
                    .to_string();
            }
            let progress = v
                .get("progress")
                .and_then(|x| x.as_f64())
                .unwrap_or(0.0)
                .clamp(0.0, 1.0);
            let status = match state.as_str() {
                "downloading" | "metaDL" | "forcedMetaDL" | "stalledDL" | "forcedDL"
                | "queuedDL" | "allocating" => "downloading",
                "uploading" | "stalledUP" | "queuedUP" | "forcedUP" => "completed",
                "pausedDL" | "stoppedDL" => "paused",
                "pausedUP" | "stoppedUP" => {
                    if progress == 1.0 {
                        "completed"
                    } else {
                        "paused"
                    }
                }
                "error" | "missingFiles" => "error",
                "moving" | "checkingDL" | "checkingUP" | "checkingResumeData" => "checking",
                other => other,
            };
            out.push(DownloadItem {
                hash,
                gid: String::new(),
                name,
                progress,
                status: status.to_string(),
                size_bytes: v.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
                dlspeed: v.get("dlspeed").and_then(|x| x.as_u64()).unwrap_or(0),
                eta: v.get("eta").and_then(|x| x.as_i64()).unwrap_or(-1),
                save_path,
                content_path,
                reported_path: String::new(),
                client: "qbittorrent".into(),
                error: String::new(),
            });
        }
        Ok(out)
    }

    fn rename(
        &self,
        hash: &str,
        old_rel: &str,
        new_rel: &str,
        is_folder: bool,
    ) -> Result<(), String> {
        let path = if is_folder {
            "/api/v2/torrents/renameFolder"
        } else {
            "/api/v2/torrents/renameFile"
        };
        let body = self.post_form(
            path,
            &[("hash", hash), ("oldPath", old_rel), ("newPath", new_rel)],
        )?;
        if body.trim() == "Fails." {
            return Err("qBittorrent 重命名失败（Fails.）".into());
        }
        Ok(())
    }
}

/// 判断 qBittorrent 主版本是否 ≥ 5（v5 使用 stop/start 与 QBT_SID_<port>）。
fn qb_supports_v5(sess: &QbSession) -> bool {
    if let Ok(ver) = sess.get("/api/v2/app/version") {
        let maj = ver
            .trim()
            .trim_start_matches('v')
            .split('.')
            .next()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(4);
        return maj >= 5;
    }
    false
}

fn jstr(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

// ---------------------------------------------------------------------------
// aria2 JSON-RPC
// ---------------------------------------------------------------------------

fn aria_call(cfg: &DownloadConfig, method: &str, params: Vec<Value>) -> Result<Value, String> {
    let url = cfg.aria2_url.trim();
    if url.is_empty() {
        return Err("尚未配置 aria2 RPC 地址".into());
    }
    let client = http_client()?;
    let token = cfg.aria2_token();
    let mut p: Vec<Value> = Vec::new();
    if !token.is_empty() {
        p.push(json!(format!("token:{token}")));
    }
    p.extend(params);
    let body = json!({"jsonrpc": "2.0", "id": "javdb", "method": method, "params": p});
    let resp = client
        .post(url)
        .header(CONTENT_TYPE, "application/json")
        .body(body.to_string())
        .send()
        .map_err(|e| format!("连接 aria2 失败（{url}）：{e}"))?;
    let status = resp.status().as_u16();
    let text = resp.text().unwrap_or_default();
    if !(200..300).contains(&status) {
        return Err(format!(
            "aria2 返回 HTTP {status}：{}",
            text.chars().take(120).collect::<String>()
        ));
    }
    let v: Value = serde_json::from_str(&text).map_err(|_| {
        format!(
            "aria2 返回非 JSON：{}",
            text.chars().take(120).collect::<String>()
        )
    })?;
    if let Some(err) = v.get("error") {
        let msg = err
            .get("message")
            .and_then(|m| m.as_str())
            .unwrap_or("未知错误");
        return Err(format!("aria2 错误：{msg}"));
    }
    v.get("result")
        .filter(|value| !value.is_null())
        .cloned()
        .ok_or_else(|| "aria2 未返回有效的操作结果".to_string())
}

fn parse_aria_item(v: &Value) -> Option<DownloadItem> {
    let gid = jstr(v, "gid");
    // 转交给后续 GID 的任务只是磁力元数据，不参与进度统计或文件操作。
    if gid.is_empty()
        || v["followedBy"]
            .as_array()
            .is_some_and(|ids| !ids.is_empty())
    {
        return None;
    }
    let raw = jstr(v, "status");
    let status = match raw.as_str() {
        "active" => "downloading",
        "waiting" => "queued",
        "paused" => "paused",
        "complete" => "completed",
        "error" => "error",
        "removed" => "removed",
        other => other,
    };
    let total: u64 = jstr(v, "totalLength").parse().unwrap_or(0);
    let completed: u64 = jstr(v, "completedLength").parse().unwrap_or(0);
    let progress = if status == "completed" {
        1.0
    } else if total > 0 {
        (completed as f64 / total as f64).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dir = jstr(v, "dir");
    let mut name = jstr(&v["bittorrent"]["info"], "name");
    let content_path = local_files::aria_content_path(&dir, &v["files"])
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    if name.is_empty() && !content_path.is_empty() {
        name = Path::new(&content_path)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
    }
    let mut hash = jstr(v, "infoHash").to_lowercase();
    if hash.is_empty() {
        hash = format!("gid:{gid}");
    }
    let dlspeed: u64 = jstr(v, "downloadSpeed").parse().unwrap_or(0);
    Some(DownloadItem {
        hash,
        gid: jstr(v, "gid"),
        name,
        progress,
        status: status.to_string(),
        size_bytes: total,
        dlspeed,
        eta: -1,
        save_path: dir,
        reported_path: content_path.clone(),
        content_path,
        client: "aria2".into(),
        error: jstr(v, "errorMessage"),
    })
}

fn aria2_list(cfg: &DownloadConfig) -> Result<Vec<DownloadItem>, String> {
    let keys = json!([
        "gid",
        "status",
        "totalLength",
        "completedLength",
        "downloadSpeed",
        "dir",
        "files",
        "errorMessage",
        "infoHash",
        "bittorrent",
        "followedBy"
    ]);
    let mut items = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for method in ["aria2.tellActive", "aria2.tellWaiting", "aria2.tellStopped"] {
        let mut offset = 0;
        loop {
            let mut params = if method == "aria2.tellActive" {
                vec![]
            } else {
                vec![json!(offset), json!(100)]
            };
            params.push(keys.clone());
            let arr = aria_call(cfg, method, params)?;
            let list = arr
                .as_array()
                .ok_or_else(|| format!("aria2 {method} 未返回任务列表"))?;
            let prev = seen.len();
            for v in list {
                let gid = jstr(v, "gid");
                if gid.is_empty() {
                    return Err("aria2 任务缺少 GID，已中止刷新".into());
                }
                if seen.insert(gid) {
                    if let Some(it) = parse_aria_item(v).filter(|it| it.status != "removed") {
                        items.push(it);
                    }
                }
            }
            if method == "aria2.tellActive" || list.len() < 100 {
                break;
            }
            if prev == seen.len() || offset >= 100_000 {
                return Err("aria2 任务分页异常，已保留本地记录".into());
            }
            offset += list.len();
        }
    }
    Ok(items)
}

fn aria2_add(cfg: &DownloadConfig, magnet: &str) -> Result<String, String> {
    let mut opts = serde_json::Map::new();
    let dir = cfg.aria2_dir.trim();
    if !dir.is_empty() {
        opts.insert("dir".into(), json!(dir));
    }
    let res = aria_call(
        cfg,
        "aria2.addUri",
        vec![json!([magnet]), Value::Object(opts)],
    )?;
    let gid = res.as_str().unwrap_or("").to_string();
    if gid.is_empty() {
        return Err("aria2 未返回 GID".into());
    }
    Ok(format!("已发送到 aria2（GID {gid}）"))
}

// ---------------------------------------------------------------------------
// 下载器任务控制（暂停 / 恢复 / 删除 / 重试）
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadAction {
    Pause,
    Resume,
    /// 仅从下载器移除任务，不删除已下载文件
    RemoveTask,
    /// 从下载器移除任务并删除已下载数据
    RemoveTaskAndData,
}

/// 对下载器中的一个或多个任务执行控制操作。
/// `targets` 中放 `DownloadItem`（或最小可用的 hash / status 字段）。
pub fn control_downloads(
    cfg: &DownloadConfig,
    action: DownloadAction,
    items: &[DownloadItem],
) -> Result<String, String> {
    control_downloads_tracked(cfg, action, items, &mut Vec::new())
}

/// 只回传下载器已确认移除的任务，部分失败时保留剩余记录。
pub(crate) fn control_downloads_tracked(
    cfg: &DownloadConfig,
    action: DownloadAction,
    items: &[DownloadItem],
    removed: &mut Vec<String>,
) -> Result<String, String> {
    if items
        .iter()
        .any(|it| !it.client.is_empty() && it.client != cfg.client)
    {
        return Err("下载器已切换，请刷新任务列表".into());
    }
    if items.is_empty() {
        return Err("没有选择要操作的任务".into());
    }
    match cfg.client.as_str() {
        "qbittorrent" => {
            let sess = QbSession::open(cfg)?;
            let hashes: Vec<String> = items.iter().map(|i| i.hash.clone()).collect();
            if hashes
                .iter()
                .any(|h| h.is_empty() || !h.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return Err("任务 hash 无效，无法控制".into());
            }
            let joined = hashes.join("|");
            // qBittorrent v5（实测 5.3.1）将 pause/resume 端点重命名为 stop/start，旧端点返回 404。
            let (path_pause, path_resume) =
                if matches!(action, DownloadAction::Pause | DownloadAction::Resume)
                    && qb_supports_v5(&sess)
                {
                    ("/api/v2/torrents/stop", "/api/v2/torrents/start")
                } else {
                    ("/api/v2/torrents/pause", "/api/v2/torrents/resume")
                };
            match action {
                DownloadAction::Pause => {
                    sess.post_form(path_pause, &[("hashes", &joined)])?;
                    Ok(format!("已暂停 {} 个任务", hashes.len()))
                }
                DownloadAction::Resume => {
                    sess.post_form(path_resume, &[("hashes", &joined)])?;
                    Ok(format!("已恢复 {} 个任务", hashes.len()))
                }
                DownloadAction::RemoveTask => {
                    sess.post_form(
                        "/api/v2/torrents/delete",
                        &[("hashes", &joined), ("deleteFiles", "false")],
                    )?;
                    removed.extend_from_slice(&hashes);
                    Ok(format!(
                        "已从下载器移除 {} 个任务（保留文件）",
                        hashes.len()
                    ))
                }
                DownloadAction::RemoveTaskAndData => {
                    sess.post_form(
                        "/api/v2/torrents/delete",
                        &[("hashes", &joined), ("deleteFiles", "true")],
                    )?;
                    removed.extend_from_slice(&hashes);
                    Ok(format!("已删除 {} 个任务及其文件", hashes.len()))
                }
            }
        }
        "aria2" => {
            let mut ok = 0usize;
            let mut last_err = String::new();
            for item in items {
                match control_aria_item(cfg, action, item) {
                    Ok(()) => {
                        ok += 1;
                        if matches!(
                            action,
                            DownloadAction::RemoveTask | DownloadAction::RemoveTaskAndData
                        ) {
                            removed.push(item.hash.clone());
                        }
                    }
                    Err(e) => last_err = e,
                }
            }
            if ok != items.len() {
                return Err(format!(
                    "aria2 操作成功 {ok}/{}，失败 {} 项：{last_err}",
                    items.len(),
                    items.len() - ok
                ));
            }
            Ok(format!("已对 {ok} 个 aria2 任务执行操作"))
        }
        _ => Err("尚未启用下载器".into()),
    }
}

fn control_aria_item(
    cfg: &DownloadConfig,
    action: DownloadAction,
    item: &DownloadItem,
) -> Result<(), String> {
    let gid = &item.gid;
    if gid.trim().is_empty() {
        return Err("aria2 任务缺少 GID，无法控制".into());
    }
    let paths = if action == DownloadAction::RemoveTaskAndData {
        Some(local_files::deletion_plan(cfg, item)?)
    } else {
        None
    };
    let (method, expected) = match action {
        DownloadAction::Pause => ("aria2.pause", gid.as_str()),
        DownloadAction::Resume => ("aria2.unpause", gid.as_str()),
        _ if matches!(item.status.as_str(), "completed" | "error" | "removed") => {
            ("aria2.removeDownloadResult", "OK")
        }
        _ => ("aria2.forceRemove", gid.as_str()),
    };
    let reply = aria_call(cfg, method, vec![json!(gid)])?;
    if reply.as_str() != Some(expected) {
        return Err(format!("aria2 未确认操作 {method}，已停止后续步骤"));
    }
    if let Some(paths) = paths {
        local_files::remove_files(cfg, item, &paths)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 对外接口
// ---------------------------------------------------------------------------

/// 把磁力发送到当前配置的下载器。
pub fn add_magnet(
    cfg: &DownloadConfig,
    magnet: &str,
    _code: &str,
    _title: &str,
) -> Result<String, String> {
    if magnet.trim().is_empty() {
        return Err("磁力链接为空".into());
    }
    match cfg.client.as_str() {
        "qbittorrent" => {
            let sess = QbSession::open(cfg)?;
            sess.add(cfg, magnet)?;
            Ok(format!(
                "已发送到 qBittorrent（分类：{}）",
                cfg.effective_qb_category()
            ))
        }
        "aria2" => aria2_add(cfg, magnet),
        _ => Err(
            "尚未启用下载器：请到「设置与登录 → 下载器集成」选择 qBittorrent 或 aria2 并保存"
                .into(),
        ),
    }
}

/// 列出下载器中的任务。
pub fn list_downloads(cfg: &DownloadConfig) -> Result<Vec<DownloadItem>, String> {
    match cfg.client.as_str() {
        "qbittorrent" => {
            let sess = QbSession::open(cfg)?;
            sess.list(cfg)
        }
        "aria2" => aria2_list(cfg),
        _ => Err("尚未启用下载器（设置 → 下载器集成）".into()),
    }
}

/// 刷新下载进度并写入 SQLite；对刚完成的任务执行后处理（重命名 / NFO / 海报）。
/// 返回 (任务列表, 后处理提示信息列表)。
pub fn refresh_downloads(
    cfg: &DownloadConfig,
    index: &LocalIndex,
    image_dir: &Path,
) -> Result<(Vec<DownloadItem>, Vec<String>), String> {
    let mut items = list_downloads(cfg)?;
    let now = now_ts();
    let mut messages: Vec<String> = Vec::new();
    let current_hashes: std::collections::HashSet<_> =
        items.iter().map(|i| i.hash.clone()).collect();
    let current_gids: std::collections::HashSet<_> = items
        .iter()
        .map(|i| i.gid.clone())
        .filter(|g| !g.is_empty())
        .collect();
    let mut pending = Vec::new();
    for rec in index.all_downloads() {
        if rec.client != cfg.client || rec.hash.is_empty() || current_hashes.contains(&rec.hash) {
            continue;
        }
        if !rec.gid.is_empty() && current_gids.contains(&rec.gid) {
            pending.push(rec);
        } else if now.saturating_sub(rec.added_at) > 300 {
            index.remove_download(&rec.hash);
        } else if rec.status == "queued"
            && rec.progress == 0.0
            && !rec.post_processed
            && !rec.movie_code.trim().is_empty()
            && rec.gid.is_empty()
            && rec.content_path.is_empty()
        {
            pending.push(rec);
        }
    }
    // 番号只在唯一匹配时兜底，防止同号不同版本抢走彼此的占位记录。
    let names: Vec<_> = items
        .iter()
        .map(|it| it.name.to_ascii_uppercase())
        .collect();
    for (pos, item) in items.iter_mut().enumerate() {
        let mut existing = index.download_by_hash(&item.hash);
        let mut adopted = None;
        if existing.is_none() {
            let by_gid = pending
                .iter()
                .position(|r| !r.gid.is_empty() && r.gid == item.gid);
            let candidate = by_gid.or_else(|| {
                let mut matches = pending.iter().enumerate().filter(|(_, rec)| {
                    rec.gid.is_empty() && contains_code(&names[pos], &rec.movie_code)
                });
                let (idx, rec) = matches.next()?;
                if matches.next().is_some()
                    || names
                        .iter()
                        .filter(|name| contains_code(name, &rec.movie_code))
                        .count()
                        != 1
                {
                    return None;
                }
                Some(idx)
            });
            if let Some(idx) = candidate {
                let rec = pending.swap_remove(idx);
                adopted = Some(rec.hash.clone());
                existing = Some(rec);
            }
        }
        // aria2 的历史结果不感知本地重命名。只复用同一 GID 在同目录的已完成路径。
        if item.client == "aria2" && is_done_status(&item.status) {
            if let Some(old) = existing.as_ref().filter(|old| {
                old.client == item.client
                    && old.gid == item.gid
                    && old.save_path == item.save_path
                    && (old.post_processed || old.error.starts_with("后处理失败"))
                    && !old.content_path.is_empty()
                    && old.content_path != item.content_path
                    && Path::new(&old.content_path).parent()
                        == Path::new(&item.content_path).parent()
                    && !Path::new(&item.content_path).exists()
                    && Path::new(&old.content_path).exists()
            }) {
                item.content_path.clone_from(&old.content_path);
            }
        }
        let mut rec = DownloadRecord {
            hash: item.hash.clone(),
            gid: item.gid.clone(),
            url: existing.as_ref().map(|r| r.url.clone()).unwrap_or_default(),
            name: item.name.clone(),
            movie_code: existing
                .as_ref()
                .map(|r| r.movie_code.clone())
                .unwrap_or_default(),
            movie_title: existing
                .as_ref()
                .map(|r| r.movie_title.clone())
                .unwrap_or_default(),
            client: cfg.client.clone(),
            status: item.status.clone(),
            progress: item.progress,
            save_path: item.save_path.clone(),
            content_path: item.content_path.clone(),
            size_bytes: item.size_bytes,
            added_at: existing.as_ref().map(|r| r.added_at).unwrap_or(now),
            updated_at: now,
            post_processed: existing.as_ref().is_some_and(|r| {
                r.post_processed
                    && !r.error.starts_with("后处理失败")
                    && r.client == item.client
                    && r.gid == item.gid
                    && r.content_path == item.content_path
                    && is_done_status(&item.status)
            }),
            error: item.error.clone(),
            preview_path: existing
                .as_ref()
                .map(|r| r.preview_path.clone())
                .unwrap_or_default(),
        };
        if is_done_status(&item.status) && !rec.post_processed && (cfg.auto_rename || cfg.write_nfo)
        {
            if rec.movie_code.trim().is_empty() {
                rec.movie_code = infer_code(&item.name).unwrap_or_default();
            }
            // 普通 aria2 文件也会出现在列表中，未知番号的任务不参与自动后处理。
            if !rec.movie_code.is_empty() {
                match postprocess_item(cfg, index, image_dir, item, &mut rec) {
                    Ok(()) => {
                        rec.post_processed = true;
                        rec.error.clear();
                        messages.push(format!("{} 已完成后处理", rec.movie_code));
                    }
                    Err(e) => {
                        rec.error = format!("后处理失败：{e}");
                        if existing.as_ref().is_none_or(|r| r.error != rec.error) {
                            messages.push(format!("{} {}", rec.movie_code, rec.error));
                        }
                    }
                }
                item.content_path.clone_from(&rec.content_path);
            }
        }
        index.upsert_download(&rec)?;
        if let Some(old_hash) = adopted {
            index.remove_download(&old_hash);
        }
    }
    Ok((items, messages))
}

pub(crate) fn contains_code(upper_name: &str, code: &str) -> bool {
    let code = code.trim().to_ascii_uppercase();
    !code.is_empty()
        && upper_name.match_indices(&code).any(|(idx, _)| {
            !upper_name[..idx].ends_with(|c: char| c.is_ascii_alphanumeric())
                && !upper_name[idx + code.len()..].starts_with(|c: char| c.is_ascii_alphanumeric())
        })
}

fn postprocess_item(
    cfg: &DownloadConfig,
    index: &LocalIndex,
    image_dir: &Path,
    item: &DownloadItem,
    rec: &mut DownloadRecord,
) -> Result<(), String> {
    let code = rec.movie_code.trim().to_string();
    if !local_files::valid_leaf(&code) || item.content_path.is_empty() {
        return Err("无法确定安全的番号或下载路径".into());
    }
    let movie = index.find_movie_by_code(&code);
    let title = if !rec.movie_title.is_empty() {
        rec.movie_title.clone()
    } else {
        movie.as_ref().map(|m| m.title.clone()).unwrap_or_default()
    };
    let poster = movie
        .as_ref()
        .and_then(|m| poster_cache_path(&m.cover_url, image_dir));
    let mut content = PathBuf::from(&item.content_path);
    if item.client == "qbittorrent" && cfg.auto_rename {
        let sess = QbSession::open(cfg)?;
        let (old_rel, is_dir) = if content.exists() {
            let filename = content
                .file_name()
                .ok_or("无法确定任务名")?
                .to_string_lossy()
                .into_owned();
            (filename, content.is_dir())
        } else {
            // 远程路径不能用「名字中是否有点」猜测类型。
            let files: Vec<Value> = serde_json::from_str(
                &sess.get(&format!("/api/v2/torrents/files?hash={}", item.hash))?,
            )
            .map_err(|_| "获取 qBittorrent 文件清单失败")?;
            qb_root_entry(&files).ok_or("无法确定 qBittorrent 任务的顶层路径")?
        };
        if !local_files::valid_leaf(&old_rel) {
            return Err("任务名包含不安全的路径".into());
        }
        let base = rename_base(&code, &title);
        let new_rel = if is_dir {
            base
        } else {
            let ext = Path::new(&old_rel)
                .extension()
                .map(|e| format!(".{}", e.to_string_lossy()))
                .unwrap_or_default();
            format!("{base}{ext}")
        };
        if old_rel != new_rel {
            sess.rename(&item.hash, &old_rel, &new_rel, is_dir)?;
            content.set_file_name(&new_rel);
        }
    } else if item.client == "aria2" {
        local_files::check_path(cfg, item, &content)?;
        content = postprocess_local(&content, &code, &title, cfg.auto_rename, false, None, None)?;
    }
    rec.content_path = content.to_string_lossy().into_owned();
    if cfg.write_nfo {
        local_files::check_path(cfg, item, &content)?;
        if !content.exists() {
            return Err("下载内容暂不可访问，稍后重试写入 NFO".into());
        }
        write_nfo_and_poster(&content, &code, &title, movie.as_ref(), poster.as_deref())?;
    }
    Ok(())
}

fn qb_root_entry(files: &[Value]) -> Option<(String, bool)> {
    let name = files.first()?.get("name")?.as_str()?;
    let root = name.split(['/', '\\']).next()?;
    let folder = name != root;
    if !local_files::valid_leaf(root) || (!folder && files.len() > 1) {
        return None;
    }
    for file in files.iter().skip(1) {
        let (top, _) = file["name"].as_str()?.split_once(['/', '\\'])?;
        if top != root {
            return None;
        }
    }
    Some((root.to_string(), folder))
}

fn infer_code(name: &str) -> Option<String> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r"(?i)\b([A-Z]{2,8}-\d{2,5})\b").expect("valid infer_code regex")
    });
    re.captures(name).map(|c| c[1].to_uppercase())
}

/// 根据封面 URL 找到本机图片缓存文件（与 `client.rs` 的 FNV 命名一致）。
pub fn poster_cache_path(cover_url: &str, image_dir: &Path) -> Option<PathBuf> {
    if cover_url.trim().is_empty() {
        return None;
    }
    let cfg = crate::config::load_config();
    let p = crate::image_cache::cache_disk_path(image_dir, cover_url, cfg.watermark_free_images);
    if p.exists() {
        Some(p)
    } else {
        None
    }
}

/// 清理文件名中的非法字符，保留中文与空格。
pub fn sanitize_filename(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let joined = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed: String = joined.chars().take(80).collect();
    trimmed.trim().trim_end_matches('.').trim().to_string()
}

/// 完成后统一使用的基础名：`[番号] 标题`；标题为空则只用 `[番号]`。
pub fn rename_base(code: &str, title: &str) -> String {
    let t = sanitize_filename(title);
    if t.is_empty() {
        format!("[{code}]")
    } else {
        format!("[{code}] {t}")
    }
}

pub fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// 生成 Kodi / Emby / Jellyfin 兼容的影片 NFO。
pub fn build_nfo(movie: Option<&MovieSummary>, code: &str, fallback_title: &str) -> String {
    let title = movie
        .map(|m| m.title.clone())
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| fallback_title.to_string());
    let mut s = String::new();
    s.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<movie>\n");
    s.push_str(&format!("  <title>{}</title>\n", xml_escape(&title)));
    if let Some(m) = movie {
        if !m.origin_title.is_empty() {
            s.push_str(&format!(
                "  <originaltitle>{}</originaltitle>\n",
                xml_escape(&m.origin_title)
            ));
        }
    }
    s.push_str(&format!("  <sorttitle>{}</sorttitle>\n", xml_escape(code)));
    s.push_str(&format!("  <num>{}</num>\n", xml_escape(code)));
    s.push_str("  <studio>JavDB</studio>\n");
    if let Some(m) = movie {
        if !m.release_date.is_empty() {
            s.push_str(&format!(
                "  <premiered>{}</premiered>\n",
                xml_escape(&m.release_date)
            ));
            s.push_str(&format!(
                "  <year>{}</year>\n",
                xml_escape(&m.release_date.chars().take(4).collect::<String>())
            ));
        }
        if let Some(sc) = m.score {
            s.push_str(&format!("  <rating>{:.2}</rating>\n", sc));
        }
        s.push_str(&format!("  <plot>{}</plot>\n", xml_escape(&title)));
        if !m.cover_url.is_empty() {
            s.push_str(&format!(
                "  <thumb aspect=\"poster\">{}</thumb>\n",
                xml_escape(&m.cover_url)
            ));
        }
        for t in &m.tags {
            s.push_str(&format!("  <tag>{}</tag>\n", xml_escape(t)));
            s.push_str(&format!("  <genre>{}</genre>\n", xml_escape(t)));
        }
        s.push_str(&format!(
            "  <uniqueid type=\"javdb\" default=\"true\">{}</uniqueid>\n",
            xml_escape(&m.id)
        ));
    }
    s.push_str(&format!("  <code>{}</code>\n", xml_escape(code)));
    s.push_str("</movie>\n");
    s
}

fn write_nfo_and_poster(
    content: &Path,
    code: &str,
    title: &str,
    movie: Option<&MovieSummary>,
    poster: Option<&Path>,
) -> Result<(), String> {
    let dir = if content.is_dir() {
        content.to_path_buf()
    } else {
        content
            .parent()
            .map(|p| p.to_path_buf())
            .ok_or_else(|| "无法确定影片所在目录".to_string())?
    };
    if !dir.exists() {
        return Err(format!(
            "目录不存在（下载器可能不在本机）：{}",
            dir.display()
        ));
    }
    let nfo_path = dir.join(format!("{code}.nfo"));
    std::fs::write(&nfo_path, build_nfo(movie, code, title))
        .map_err(|e| format!("写入 NFO 失败：{e}"))?;
    if let Some(src) = poster {
        let _ = std::fs::copy(src, dir.join(format!("{code}-poster.jpg")));
    }
    Ok(())
}

/// 纯本地后处理：重命名 + 写 NFO / 海报，返回新的内容路径。可用于 aria2 与单元测试。
pub fn postprocess_local(
    content: &Path,
    code: &str,
    title: &str,
    auto_rename: bool,
    write_nfo: bool,
    movie: Option<&MovieSummary>,
    poster: Option<&Path>,
) -> Result<PathBuf, String> {
    if !local_files::valid_leaf(code) {
        return Err("番号不能用作本地文件名".into());
    }
    if !content.exists() {
        return Err(format!("内容路径不存在：{}", content.display()));
    }
    let mut path = content.to_path_buf();
    if auto_rename {
        let base = rename_base(code, title);
        let parent = path
            .parent()
            .map(|p| p.to_path_buf())
            .ok_or_else(|| "无法确定父目录".to_string())?;
        let new_path = if path.is_dir() {
            parent.join(&base)
        } else {
            let ext = path
                .extension()
                .map(|e| format!(".{}", e.to_string_lossy()))
                .unwrap_or_default();
            parent.join(format!("{base}{ext}"))
        };
        if new_path != path {
            if new_path.exists() {
                return Err(format!("目标名称已存在：{}", new_path.display()));
            }
            std::fs::rename(&path, &new_path).map_err(|e| format!("重命名失败：{e}"))?;
            path = new_path;
        }
    }
    if write_nfo {
        write_nfo_and_poster(&path, code, title, movie, poster)?;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    type Handler =
        dyn Fn(&str, &str, &str, &str) -> (u16, Vec<(String, String)>, String) + Send + Sync;

    /// 极简 HTTP/1.1 mock 服务器（每个连接处理一个请求，Connection: close）。
    fn start_mock(handler: Arc<Handler>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                let mut buf: Vec<u8> = Vec::new();
                let mut tmp = [0u8; 4096];
                loop {
                    match stream.read(&mut tmp) {
                        Ok(0) => break,
                        Ok(n) => {
                            buf.extend_from_slice(&tmp[..n]);
                            if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                let head_end = buf
                    .windows(4)
                    .position(|w| w == b"\r\n\r\n")
                    .map(|p| p + 4)
                    .unwrap_or(buf.len());
                let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                let mut lines = head.lines();
                let first = lines.next().unwrap_or("");
                let mut parts = first.split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let path = parts.next().unwrap_or("").to_string();
                let mut content_length = 0usize;
                for l in lines {
                    if let Some((k, v)) = l.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            content_length = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
                while buf.len() < head_end + content_length {
                    match stream.read(&mut tmp) {
                        Ok(0) => break,
                        Ok(n) => buf.extend_from_slice(&tmp[..n]),
                        Err(_) => break,
                    }
                }
                let body = String::from_utf8_lossy(&buf[head_end.min(buf.len())..]).to_string();
                let (status, headers, resp_body) = handler(&method, &path, &head, &body);
                let mut out = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nConnection: close\r\n",
                    resp_body.len()
                );
                for (k, v) in headers {
                    out.push_str(&format!("{k}: {v}\r\n"));
                }
                out.push_str("\r\n");
                out.push_str(&resp_body);
                let _ = stream.write_all(out.as_bytes());
            }
        });
        format!("http://{addr}")
    }

    fn cfg_qb(base: &str) -> DownloadConfig {
        DownloadConfig {
            client: "qbittorrent".into(),
            qb_url: base.to_string(),
            qb_username: "admin".into(),
            qb_password_enc: String::new(),
            qb_category: "javdb".into(),
            ..Default::default()
        }
    }

    #[test]
    fn qb_add_list_rename() {
        let calls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let calls2 = calls.clone();
        let base = start_mock(Arc::new(move |method, path, head, body| {
            calls2
                .lock()
                .unwrap()
                .push(format!("{method} {path} {head} {body}"));
            match path {
                "/api/v2/auth/login" => (
                    200,
                    vec![("Set-Cookie".into(), "SID=test123; HttpOnly; path=/".into())],
                    "Ok.".into(),
                ),
                "/api/v2/app/version" => (200, vec![], "v4.6.0".into()),
                "/api/v2/torrents/add" => (200, vec![], "Ok.".into()),
                p if p.starts_with("/api/v2/torrents/info") => (
                    200,
                    vec![("Content-Type".into(), "application/json".into())],
                    r#"[{"hash":"0123456789abcdef0123456789abcdef01234567","name":"ABP-123 4K 中字","size":1234567,"progress":1.0,"dlspeed":0,"eta":0,"state":"uploading","save_path":"D:\\Downloads","content_path":"D:\\Downloads\\ABP-123 4K 中字","category":"javdb"}]"#.into(),
                ),
                "/api/v2/torrents/renameFolder" => (200, vec![], "".into()),
                _ => (404, vec![], "not found".into()),
            }
        }));
        let cfg = cfg_qb(&base);
        let magnet = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=ABP-123";
        let msg = add_magnet(&cfg, magnet, "ABP-123", "标题").unwrap();
        assert!(msg.contains("qBittorrent"));
        let items = list_downloads(&cfg).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].status, "completed");
        assert_eq!(items[0].progress, 1.0);
        assert_eq!(items[0].hash, "0123456789abcdef0123456789abcdef01234567");
        let sess = QbSession::open(&cfg).unwrap();
        sess.rename(&items[0].hash, "ABP-123 4K 中字", "[ABP-123] 标题", true)
            .unwrap();
        let log = calls.lock().unwrap().join("\n");
        assert!(log.contains("POST /api/v2/auth/login"), "{log}");
        assert!(log.contains("urls=magnet"), "{log}");
        assert!(log.contains("category=javdb"), "{log}");
        assert!(log.contains("renameFolder"), "{log}");
        assert!(log.contains("oldPath=ABP-123+4K"), "{log}");
        assert!(
            log.contains("SID=test123"),
            "cookie header missing in login? log={log}"
        );
    }

    #[test]
    fn qb_v5_cookie_and_stop_start_endpoints() {
        let calls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let calls2 = calls.clone();
        let base = start_mock(Arc::new(move |method, path, head, body| {
            calls2
                .lock()
                .unwrap()
                .push(format!("{method} {path} {head} {body}"));
            match path {
                "/api/v2/auth/login" => (
                    200,
                    vec![("Set-Cookie".into(), "QBT_SID_18080=abc987token; HttpOnly; path=/".into())],
                    "Ok.".into(),
                ),
                "/api/v2/app/version" => (200, vec![], "v5.3.1".into()),
                p if p.starts_with("/api/v2/torrents/info") => (
                    200,
                    vec![("Content-Type".into(), "application/json".into())],
                    r#"[{"hash":"abc1","name":"SSIS-1","progress":0.2,"state":"stoppedDL"},{"hash":"abc2","name":"SSIS-2","progress":1.0,"state":"stoppedUP"},{"hash":"abc3","name":"SSIS-3","progress":1.0,"state":"stoppedUP"}]"#.into(),
                ),
                "/api/v2/torrents/stop" | "/api/v2/torrents/start" => (200, vec![], "".into()),
                p if p.starts_with("/api/v2/torrents/pause") || p.starts_with("/api/v2/torrents/resume") => {
                    (404, vec![], "Endpoint does not exist".into())
                }
                _ => (200, vec![], "".into()),
            }
        }));
        let cfg = cfg_qb(&base);
        let items = list_downloads(&cfg).unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].status, "paused");
        assert_eq!(items[1].status, "completed");
        assert_eq!(items[2].status, "completed");
        control_downloads(&cfg, DownloadAction::Pause, &items[0..1]).unwrap();
        control_downloads(&cfg, DownloadAction::Resume, &items[0..1]).unwrap();
        let log = calls.lock().unwrap().join("\n");
        assert!(
            log.contains("POST /api/v2/torrents/stop"),
            "应调用 v5 stop 端点:\n{log}"
        );
        assert!(
            log.contains("POST /api/v2/torrents/start"),
            "应调用 v5 start 端点:\n{log}"
        );
        assert!(
            log.contains("QBT_SID_18080=abc987token"),
            "后续请求应携带 QBT_SID cookie:\n{log}"
        );
    }

    #[test]
    fn qb_login_failure() {
        let base = start_mock(Arc::new(|_m, _p, _h, _b| (401, vec![], "Fails.".into())));
        let cfg = cfg_qb(&base);
        let err = list_downloads(&cfg).unwrap_err();
        assert!(err.contains("登录"), "{err}");
    }

    #[test]
    fn aria2_add_and_list() {
        let calls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let calls2 = calls.clone();
        let base = start_mock(Arc::new(move |_m, _p, _h, body| {
            calls2.lock().unwrap().push(body.to_string());
            let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            let method = v.get("method").and_then(|x| x.as_str()).unwrap_or("");
            let result = match method {
                "aria2.addUri" => json!("gid-1"),
                "aria2.tellActive" => json!([{
                    "gid":"gid-1","status":"active","totalLength":"1000","completedLength":"500",
                    "downloadSpeed":"100","dir":"D:\\dl","errorMessage":"",
                    "infoHash":"0123456789abcdef0123456789abcdef01234567",
                    "bittorrent":{"info":{"name":"ABP-123.mkv"}},
                    "files":[{"path":"D:\\dl\\ABP-123.mkv"}]
                }]),
                "aria2.tellWaiting" => json!([]),
                "aria2.tellStopped" => json!([{
                    "gid":"gid-2","status":"complete","totalLength":"2000","completedLength":"2000",
                    "downloadSpeed":"0","dir":"D:\\dl","errorMessage":"",
                    "infoHash":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                    "bittorrent":{"info":{"name":"SSIS-999"}},
                    "files":[{"path":"D:\\dl\\SSIS-999"}]
                }]),
                _ => json!(null),
            };
            (
                200,
                vec![("Content-Type".into(), "application/json".into())],
                json!({"jsonrpc":"2.0","id":"javdb","result":result}).to_string(),
            )
        }));
        let cfg = DownloadConfig {
            client: "aria2".into(),
            aria2_url: format!("{base}/jsonrpc"),
            aria2_token_enc: String::new(),
            aria2_dir: "D:\\dl".into(),
            ..Default::default()
        };
        let msg = add_magnet(
            &cfg,
            "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567",
            "ABP-123",
            "x",
        )
        .unwrap();
        assert!(msg.contains("aria2"));
        let items = list_downloads(&cfg).unwrap();
        assert_eq!(items.len(), 2);
        let active = items
            .iter()
            .find(|i| i.hash == "0123456789abcdef0123456789abcdef01234567")
            .unwrap();
        assert_eq!(active.status, "downloading");
        assert!((active.progress - 0.5).abs() < 1e-6);
        assert_eq!(active.name, "ABP-123.mkv");
        let done = items
            .iter()
            .find(|i| i.hash == "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
            .unwrap();
        assert_eq!(done.status, "completed");
        assert_eq!(done.progress, 1.0);
        let log = calls.lock().unwrap().join("\n");
        assert!(log.contains("aria2.addUri"), "{log}");
        assert!(log.contains("D:\\\\dl"), "{log}");
    }

    fn aria_mock(
        handler: impl Fn(&str, &Value) -> Value + Send + Sync + 'static,
    ) -> DownloadConfig {
        let base = start_mock(Arc::new(move |_, _, _, body| {
            let request: Value = serde_json::from_str(body).unwrap();
            let reply = handler(request["method"].as_str().unwrap(), &request["params"]);
            (200, Vec::new(), reply.to_string())
        }));
        DownloadConfig {
            client: "aria2".into(),
            aria2_url: format!("{base}/jsonrpc"),
            ..Default::default()
        }
    }

    #[test]
    fn removal_receipt_only_includes_confirmed_tasks() {
        let cfg = aria_mock(|_, params| match params[0].as_str() {
            Some("first") => json!({"result":"OK"}),
            Some("second") => json!({"error":{"message":"未授权"}}),
            _ => json!({"result":null}),
        });
        let tasks: Vec<_> = ["first", "second", "third"]
            .into_iter()
            .map(|id| DownloadItem {
                client: "aria2".into(),
                gid: id.into(),
                hash: id.into(),
                status: "completed".into(),
                ..Default::default()
            })
            .collect();
        let mut removed = vec![];
        let err = control_downloads_tracked(&cfg, DownloadAction::RemoveTask, &tasks, &mut removed)
            .unwrap_err();
        assert!(err.contains("1/3"));
        assert_eq!(removed, ["first"]);
        let pause = aria_mock(|_, params| json!({"result":params[0]}));
        for action in [DownloadAction::Pause, DownloadAction::Resume] {
            control_downloads_tracked(&pause, action, &tasks, &mut removed).unwrap();
        }
        assert_eq!(removed, ["first"]);
    }

    #[test]
    fn aria_files_are_confined_and_removed_only_after_rpc_success() {
        let tmp = std::env::temp_dir().join(format!("javdb_aria_safe_{}", std::process::id()));
        let dir = tmp.join("folder.with.dot");
        std::fs::create_dir_all(dir.join("video")).unwrap();
        let first = dir.join("video").join("a.mkv");
        let second = dir.join("b.mkv");
        let private = dir.join("my_notes.txt");
        let outside = tmp.join("outside.txt");
        for file in [&first, &second, &private, &outside] {
            std::fs::write(file, b"kept").unwrap();
        }
        let status = json!({
            "gid":"g", "status":"complete", "dir":tmp, "bittorrent":{"info":{"name":"wrong"}},
            "files":[{"path":first}, {"path":second}]
        });
        let item = parse_aria_item(&status).unwrap();
        assert_eq!(Path::new(&item.content_path), dir);
        let service = |s: Value, permit: bool| {
            aria_mock(move |method, _| match method {
                "aria2.tellStatus" => json!({"result":s}),
                "aria2.removeDownloadResult" if permit => json!({"result":"OK"}),
                _ => json!({"error":{"message":"模拟拒绝"}}),
            })
        };
        let delete = |cfg: &DownloadConfig| {
            control_downloads(
                cfg,
                DownloadAction::RemoveTaskAndData,
                std::slice::from_ref(&item),
            )
        };
        assert!(delete(&service(status.clone(), false)).is_err());
        let mut altered = status.clone();
        altered["files"][1]["path"] = json!(dir.join("..").join("outside.txt"));
        assert!(parse_aria_item(&altered).unwrap().content_path.is_empty());
        assert!(delete(&service(altered, true)).is_err());
        assert!(first.exists() && second.exists() && outside.exists());
        delete(&service(status, true)).unwrap();
        assert!(!first.exists() && !second.exists());
        assert!(private.exists() && outside.exists());
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn aria_refresh_honors_status_retries_nfo_and_remembers_local_rename() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let tmp = std::env::temp_dir().join(format!("javdb_aria_refresh_{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let f = tmp.join("MOV-234.mkv");
        let dest = tmp.join("[MOV-234].mkv");
        let nfo = tmp.join("MOV-234.nfo");
        std::fs::write(&f, b"test").unwrap();
        std::fs::create_dir_all(&nfo).unwrap(); // 首次写入 NFO 失败
        let task = json!({"gid":"live","status":"active","dir":tmp,"totalLength":"10000",
            "completedLength":"9999","files":[{"path":f}],"infoHash":"abc"});
        let completed = Arc::new(AtomicBool::new(false));
        let ready = completed.clone();
        let cfg = aria_mock(move |method, _| {
            let mut t = task.clone();
            let complete = ready.load(Ordering::SeqCst);
            if complete {
                t["status"] = json!("complete");
            }
            let mut list = vec![];
            if method == "aria2.tellStopped" {
                list.push(json!({"gid":"meta","followedBy":["live"],"status":"complete","infoHash":"abc"}));
                if complete {
                    list.push(t);
                }
            } else if method == "aria2.tellActive" && !complete {
                list.push(t);
            }
            json!({"result":list})
        });
        let idx = LocalIndex::open_in_memory().unwrap();
        let refresh = || refresh_downloads(&cfg, &idx, &tmp).unwrap();
        assert_eq!(refresh().0.len(), 1);
        assert!(f.exists() && !dest.exists());
        assert!(idx.downloaded_keys().is_empty());
        assert_eq!(idx.summary_stats().downloaded_done, 0);
        completed.store(true, Ordering::SeqCst);
        refresh();
        let rec = idx.download_by_hash("abc").unwrap();
        assert!(!rec.post_processed && rec.error.contains("后处理失败"));
        assert!(dest.exists() && !f.exists());
        std::fs::remove_dir(&nfo).unwrap();
        refresh();
        assert!(nfo.is_file());
        let (refreshed, messages) = refresh();
        assert!(messages.is_empty());
        assert_eq!(Path::new(&refreshed[0].content_path), dest);
        let rec = idx.download_by_hash("abc").unwrap();
        assert!(rec.post_processed && rec.error.is_empty());
        assert_eq!(rec.gid, "live");
        idx.upsert_download(&DownloadRecord {
            hash: "abc".into(),
            status: "queued".into(),
            url: "magnet:new".into(),
            ..Default::default()
        })
        .unwrap();
        let after = idx.download_by_hash("abc").unwrap();
        assert_eq!(after.status, "completed");
        assert_eq!(after.progress, 1.0);
        assert!(after.post_processed);
        assert_eq!(idx.summary_stats().downloaded_done, 1);
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn file_identification_uses_paths_and_number_boundaries() {
        assert!(contains_code("[ABP-123] VIDEO", "abp-123"));
        assert!(!contains_code("ABP-1234", "ABP-123"));
        assert!(!contains_code("XABP-123", "ABP-123"));
        assert!(!contains_code("ABP-123", ""));
        assert_eq!(
            qb_root_entry(&[
                json!({"name":"folder.name/part1"}),
                json!({"name":"folder.name/part2"})
            ]),
            Some(("folder.name".into(), true))
        );
        assert_eq!(
            qb_root_entry(&[json!({"name":"extensionless"})]),
            Some(("extensionless".into(), false))
        );
        assert_eq!(
            qb_root_entry(&[json!({"name":"a"}), json!({"name":"b"})]),
            None
        );
        assert!(!local_files::valid_leaf("../MOV-234"));
    }

    #[test]
    fn nfo_and_local_postprocess() {
        let tmp = std::env::temp_dir().join(format!("javdb_pp_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let old = tmp.join("old_folder");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("video.mkv"), b"x").unwrap();
        let poster = tmp.join("poster.img");
        std::fs::write(&poster, b"jpg").unwrap();
        let movie = MovieSummary {
            id: "z4m14b".into(),
            code: "ABP-123".into(),
            title: "测试 标题: 含非法/字符".into(),
            origin_title: "Origin".into(),
            release_date: "2026-01-02".into(),
            score: Some(4.5),
            cover_url: "https://c0.jdbstatic.com/x.jpg".into(),
            tags: vec!["剧情".into()],
            ..Default::default()
        };
        let nfo = build_nfo(Some(&movie), "ABP-123", "fallback");
        assert!(nfo.contains("<num>ABP-123</num>"));
        assert!(nfo.contains("<title>测试 标题: 含非法/字符</title>"));
        assert!(nfo.contains("<rating>4.50</rating>"));
        assert_eq!(sanitize_filename("a/b:c*d?e\"f<g>h|i"), "a b c d e f g h i");
        assert_eq!(rename_base("ABP-123", ""), "[ABP-123]");
        let new_path = postprocess_local(
            &old,
            "ABP-123",
            "测试 标题",
            true,
            true,
            Some(&movie),
            Some(&poster),
        )
        .unwrap();
        assert!(new_path.is_dir());
        assert_eq!(
            new_path.file_name().unwrap().to_string_lossy(),
            "[ABP-123] 测试 标题"
        );
        assert!(new_path.join("video.mkv").exists());
        assert!(new_path.join("ABP-123.nfo").exists());
        assert!(new_path.join("ABP-123-poster.jpg").exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
