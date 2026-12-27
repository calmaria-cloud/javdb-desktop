//! 订阅追更（演员 / 系列 / 片商 / 标签 / 关键词）的本地数据模型与 diff 逻辑。
//!
//! 数据保存在 `%APPDATA%\JavDBDesktop\subscriptions.json`，与 `library.json` 平级。

use crate::config::default_data_dir;
use crate::model::MovieSummary;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ts() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum SubKind {
    Actor,
    Series,
    Maker,
    Tag,
    Keyword,
}

impl Default for SubKind {
    fn default() -> Self {
        SubKind::Keyword
    }
}

impl SubKind {
    pub fn label(&self) -> &'static str {
        match self {
            SubKind::Actor => "演员",
            SubKind::Series => "系列",
            SubKind::Maker => "片商",
            SubKind::Tag => "标签",
            SubKind::Keyword => "关键词",
        }
    }

    pub fn icon(&self) -> &'static str {
        match self {
            SubKind::Actor => "👤",
            SubKind::Series => "📚",
            SubKind::Maker => "🏢",
            SubKind::Tag => "🏷",
            SubKind::Keyword => "🔎",
        }
    }

    pub fn prefix(&self) -> &'static str {
        match self {
            SubKind::Actor => "actor",
            SubKind::Series => "series",
            SubKind::Maker => "maker",
            SubKind::Tag => "tag",
            SubKind::Keyword => "kw",
        }
    }

    pub fn all() -> [SubKind; 5] {
        [
            SubKind::Keyword,
            SubKind::Actor,
            SubKind::Series,
            SubKind::Maker,
            SubKind::Tag,
        ]
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Subscription {
    pub id: String,
    pub kind: SubKind,
    pub label: String,
    /// 列表页相对路径，例如 `/actors/rmZmD`、`/series/xxxx`、`/search?q=...&f=all`。
    pub href: String,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub last_checked_at: u64,
    #[serde(default)]
    pub last_ok_at: u64,
    #[serde(default)]
    pub last_error: String,
    /// 已见过的影片 id（首次轮询会整体记为基线，不产生提醒）。
    #[serde(default)]
    pub seen: Vec<String>,
    /// 是否已完成首次基线抓取。
    #[serde(default)]
    pub initialized: bool,
    // ---- 自动下载（v0.4） ----
    #[serde(default)]
    pub auto_dl_enabled: bool,
    #[serde(default = "default_true")]
    pub auto_dl_only_magnet: bool,
    #[serde(default)]
    pub auto_dl_only_cn: bool,
    #[serde(default)]
    pub auto_dl_only_4k: bool,
    #[serde(default = "default_min_score")]
    pub auto_dl_min_score: i32,
    #[serde(default)]
    pub auto_dl_min_size_gb: f64,
    #[serde(default)]
    pub auto_dl_max_size_gb: f64,
}

fn default_true() -> bool {
    true
}
fn default_min_score() -> i32 {
    10
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SubNotice {
    pub id: String,
    pub sub_id: String,
    pub sub_label: String,
    pub movie: MovieSummary,
    pub found_at: u64,
    #[serde(default)]
    pub read: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct SubscriptionData {
    #[serde(default)]
    pub subs: Vec<Subscription>,
    #[serde(default)]
    pub notices: Vec<SubNotice>,
    #[serde(default)]
    pub last_poll_at: u64,
    #[serde(default)]
    pub last_poll_summary: String,
}

pub fn subscriptions_path() -> PathBuf {
    default_data_dir().join("subscriptions.json")
}

/// 订阅分页抓取目标（携带已见 ID 集合，支持连续翻页直到遇到已见条目）。
#[derive(Clone, Debug)]
pub struct SubPollTarget {
    pub sub_id: String,
    pub href: String,
    pub known_ids: std::collections::HashSet<String>,
    pub initialized: bool,
    pub max_pages: u32,
}

impl SubscriptionData {
    pub fn poll_targets_paged(&self, max_pages: u32) -> Vec<SubPollTarget> {
        self.subs
            .iter()
            .map(|s| SubPollTarget {
                sub_id: s.id.clone(),
                href: s.href.clone(),
                known_ids: s.seen.iter().cloned().collect(),
                initialized: s.initialized,
                max_pages: max_pages.max(1),
            })
            .collect()
    }
}

/// 判断一页结果是否还需要继续翻下一页（补漏逻辑，纯函数便于测试）。
/// - 首次建基线（initialized=false）：同样翻页直到 max_pages，把全部页记进 seen，
///   否则第二轮第一页出现一条新片就会把第 2~4 页从未进 seen 的存量全当新片（B13-01）；
/// - 已初始化：若本页没有任何新条目（全部在 known_ids 中）或本页为空，说明已追上历史进度，停止翻页；
/// - 若本页全是新条目，继续翻下一页，直到达到 max_pages。
pub fn should_fetch_next_page(
    initialized: bool,
    page: u32,
    max_pages: u32,
    page_items: &[MovieSummary],
    known_ids: &std::collections::HashSet<String>,
) -> bool {
    let _ = initialized;
    if page >= max_pages {
        return false;
    }
    if page_items.is_empty() {
        return false;
    }
    let has_new = page_items
        .iter()
        .any(|m| !m.id.is_empty() && !known_ids.contains(&m.id));
    has_new
}

/// 规范化 href：去掉域名、query 与末尾斜杠，保证同一实体只生成一个订阅 id。
pub fn normalize_href(href: &str) -> String {
    let mut s = href.trim().to_string();
    if let Some(pos) = s.find("://") {
        let rest = &s[pos + 3..];
        if let Some(slash) = rest.find('/') {
            s = rest[slash..].to_string();
        }
    }
    if let Some(q) = s.find('?') {
        s.truncate(q);
    }
    if let Some(h) = s.find('#') {
        s.truncate(h);
    }
    let s = s.trim_end_matches('/').to_string();
    if s.is_empty() {
        "/".to_string()
    } else if !s.starts_with('/') {
        format!("/{s}")
    } else {
        s
    }
}

impl SubscriptionData {
    pub fn load() -> Self {
        Self::load_from(&subscriptions_path())
    }

    pub fn load_from(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        self.save_to(&subscriptions_path());
    }

    pub fn save_to(&self, path: &Path) {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = crate::config::atomic_write_text(path, &s);
        }
    }

    pub fn is_subscribed(&self, id: &str) -> bool {
        self.subs.iter().any(|s| s.id == id)
    }

    /// 由 kind + href（或关键词）生成稳定订阅 id。
    pub fn make_id(kind: &SubKind, href: &str, keyword: &str) -> String {
        match kind {
            SubKind::Keyword => format!("kw:{}", keyword.trim().to_lowercase()),
            _ => format!("{}:{}", kind.prefix(), normalize_href(href)),
        }
    }

    /// 添加订阅（已存在则返回 false）。新订阅 `initialized = false`，首次轮询仅建立基线。
    pub fn subscribe(&mut self, kind: SubKind, label: String, href: String) -> (bool, String) {
        let id = Self::make_id(&kind, &href, &label);
        if self.subs.iter().any(|s| s.id == id) {
            return (false, id);
        }
        let now = now_ts();
        self.subs.insert(
            0,
            Subscription {
                id: id.clone(),
                kind,
                label: label.trim().to_string(),
                href,
                created_at: now,
                last_checked_at: 0,
                last_ok_at: 0,
                last_error: String::new(),
                seen: Vec::new(),
                initialized: false,
                auto_dl_enabled: false,
                auto_dl_only_magnet: true,
                auto_dl_only_cn: false,
                auto_dl_only_4k: false,
                auto_dl_min_score: 10,
                auto_dl_min_size_gb: 0.0,
                auto_dl_max_size_gb: 0.0,
            },
        );
        (true, id)
    }

    /// 添加关键词订阅：href 为站内搜索地址（已做 URL 编码）。
    pub fn subscribe_keyword(&mut self, keyword: &str) -> (bool, String) {
        let kw = keyword.trim();
        if kw.is_empty() {
            return (false, String::new());
        }
        let encoded: String = url::form_urlencoded::byte_serialize(kw.as_bytes()).collect();
        let href = format!("/search?q={encoded}&f=all");
        self.subscribe(SubKind::Keyword, kw.to_string(), href)
    }

    pub fn unsubscribe(&mut self, id: &str) {
        self.subs.retain(|s| s.id != id);
        self.notices.retain(|n| n.sub_id != id);
    }

    pub fn unread_count(&self) -> usize {
        self.notices.iter().filter(|n| !n.read).count()
    }

    pub fn mark_all_read(&mut self) {
        for n in &mut self.notices {
            n.read = true;
        }
    }

    pub fn mark_read(&mut self, notice_id: &str) {
        for n in &mut self.notices {
            if n.id == notice_id {
                n.read = true;
            }
        }
    }

    pub fn mark_unread(&mut self, notice_id: &str) {
        for n in &mut self.notices {
            if n.id == notice_id {
                n.read = false;
            }
        }
    }

    pub fn clear_notices(&mut self) {
        self.notices.clear();
    }

    /// 轮询目标列表：(订阅 id, 相对 href)。顺序与订阅列表一致。
    pub fn poll_targets(&self) -> Vec<(String, String)> {
        self.subs
            .iter()
            .map(|s| (s.id.clone(), s.href.clone()))
            .collect()
    }

    /// 合并一次轮询结果：新片生成提醒，首次抓取只建立基线。
    /// 返回本次新增的提醒列表。
    pub fn apply_results(
        &mut self,
        outcomes: Vec<(String, Result<Vec<MovieSummary>, String>)>,
    ) -> Vec<SubNotice> {
        let now = now_ts();
        let mut created: Vec<SubNotice> = Vec::new();
        let mut ok_count = 0usize;
        let mut err_count = 0usize;
        for (sub_id, result) in outcomes {
            let Some(sub) = self.subs.iter_mut().find(|s| s.id == sub_id) else {
                continue;
            };
            sub.last_checked_at = now;
            match result {
                Ok(items) => {
                    ok_count += 1;
                    sub.last_ok_at = now;
                    sub.last_error.clear();
                    if !sub.initialized {
                        // 首次轮询：把当前第一页全部记为已见，不产生提醒，避免订阅时刷屏。
                        for m in &items {
                            if !m.id.is_empty() && !sub.seen.contains(&m.id) {
                                sub.seen.push(m.id.clone());
                            }
                        }
                        sub.initialized = true;
                    } else {
                        for m in &items {
                            if m.id.is_empty() {
                                continue;
                            }
                            if sub.seen.iter().any(|x| x == &m.id) {
                                continue;
                            }
                            sub.seen.push(m.id.clone());
                            let nid = format!("{}|{}", sub.id, m.id);
                            if self.notices.iter().any(|n| n.id == nid) {
                                continue;
                            }
                            let notice = SubNotice {
                                id: nid,
                                sub_id: sub.id.clone(),
                                sub_label: sub.label.clone(),
                                movie: m.clone(),
                                found_at: now,
                                read: false,
                            };
                            self.notices.insert(0, notice.clone());
                            created.push(notice);
                        }
                    }
                    // 限制 seen 长度，防止文件无限膨胀
                    if sub.seen.len() > 800 {
                        let drop_n = sub.seen.len() - 800;
                        sub.seen.drain(0..drop_n);
                    }
                }
                Err(e) => {
                    err_count += 1;
                    sub.last_error = e;
                }
            }
        }
        if self.notices.len() > 500 {
            self.notices.truncate(500);
        }
        self.last_poll_at = now;
        self.last_poll_summary = if err_count == 0 {
            format!("检查了 {ok_count} 个订阅，发现 {} 部新片", created.len())
        } else {
            format!(
                "检查了 {ok_count} 个订阅（{err_count} 个失败），发现 {} 部新片",
                created.len()
            )
        };
        created
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mv(id: &str) -> MovieSummary {
        MovieSummary {
            id: id.into(),
            code: format!("ABC-{id}"),
            title: format!("title {id}"),
            ..Default::default()
        }
    }

    #[test]
    fn baseline_then_new() {
        let mut d = SubscriptionData::default();
        let (added, id) = d.subscribe_keyword("ABP");
        assert!(added);
        assert_eq!(id, "kw:abp");
        assert!(!d.subscribe_keyword(" abp ").0);
        // 首次抓取只建立基线
        let created = d.apply_results(vec![(id.clone(), Ok(vec![mv("1"), mv("2")]))]);
        assert!(created.is_empty());
        assert_eq!(d.unread_count(), 0);
        // 第二次出现新片 3
        let created = d.apply_results(vec![(id.clone(), Ok(vec![mv("3"), mv("1"), mv("2")]))]);
        assert_eq!(created.len(), 1);
        assert_eq!(created[0].movie.id, "3");
        assert_eq!(d.unread_count(), 1);
        // 同一结果再次轮询不重复
        let created = d.apply_results(vec![(id.clone(), Ok(vec![mv("3")]))]);
        assert!(created.is_empty());
        d.mark_all_read();
        assert_eq!(d.unread_count(), 0);
        d.unsubscribe(&id);
        assert!(d.subs.is_empty());
        assert!(d.notices.is_empty());
    }

    #[test]
    fn error_keeps_seen() {
        let mut d = SubscriptionData::default();
        let (_, id) = d.subscribe(SubKind::Actor, "演员A".into(), "/actors/abc".into());
        d.apply_results(vec![(id.clone(), Ok(vec![mv("1")]))]);
        let created = d.apply_results(vec![(id.clone(), Err("timeout".into()))]);
        assert!(created.is_empty());
        assert_eq!(d.subs[0].last_error, "timeout");
        let created = d.apply_results(vec![(id, Ok(vec![mv("2")]))]);
        assert_eq!(created.len(), 1);
    }

    #[test]
    fn ids_normalized() {
        let mut d = SubscriptionData::default();
        let (a, id1) = d.subscribe(
            SubKind::Series,
            "系列".into(),
            "https://javdb.com/series/xyz/?page=2".into(),
        );
        assert!(a);
        let (b, id2) = d.subscribe(SubKind::Series, "系列2".into(), "/series/xyz".into());
        assert!(!b);
        assert_eq!(id1, id2);
        assert_eq!(id1, "series:/series/xyz");
    }
}
