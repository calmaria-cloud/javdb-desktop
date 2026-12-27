//! 本地元数据纠错与覆盖层（不修改上游原始返回数据，展示层合并显示）：
//! - 支持覆盖中文标题、片商，增删演员与标签，以及私人备注；
//! - 保存时记录当时官方字段基准（`base_*`），官方日后订正时可做「对账」：识别官方未变、已更新或可自动合并；
//! - 与收藏库分离存储于 `meta_overrides.json`（原子写入），随加密备份包导出与恢复。

use crate::model::{LinkItem, MovieDetail, MovieSummary};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MetadataOverride {
    /// 归一化键：优先大写番号，无番号时 `id:<内部ID>`
    pub key: String,
    pub code: String,
    /// 非空则覆盖标题（同时影响主标题展示）
    pub title: String,
    pub maker: String,
    pub actors_add: Vec<String>,
    pub actors_remove: Vec<String>,
    pub tags_add: Vec<String>,
    pub tags_remove: Vec<String>,
    pub note: String,
    pub base_title: String,
    pub base_maker: String,
    pub base_actors: Vec<String>,
    pub base_tags: Vec<String>,
    pub updated_at: u64,
}

impl MetadataOverride {
    pub fn is_empty_content(&self) -> bool {
        self.title.trim().is_empty()
            && self.maker.trim().is_empty()
            && self.actors_add.iter().all(|s| s.trim().is_empty())
            && self.actors_remove.iter().all(|s| s.trim().is_empty())
            && self.tags_add.iter().all(|s| s.trim().is_empty())
            && self.tags_remove.iter().all(|s| s.trim().is_empty())
            && self.note.trim().is_empty()
    }
}

#[derive(Clone, Debug, Default)]
pub struct MetaOverrideStore {
    pub items: Vec<MetadataOverride>,
}

pub fn override_file_path() -> PathBuf {
    crate::config::default_data_dir().join("meta_overrides.json")
}

pub fn canonical_key(code: &str, id: &str) -> String {
    let c = code.trim().to_ascii_uppercase();
    if !c.is_empty() {
        c
    } else {
        format!("id:{}", id.trim())
    }
}

fn now_ts() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn norm_list(items: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in items {
        let t = s.trim();
        if !t.is_empty() && !out.iter().any(|x| x.eq_ignore_ascii_case(t)) {
            out.push(t.to_string());
        }
    }
    out
}

/// 合并演员/标签：先去掉 remove 列表命中的，再追加 add 列表里尚未存在的（保持原有顺序稳定）。
pub fn merge_names(original: &[String], remove: &[String], add: &[String]) -> Vec<String> {
    let rem = norm_list(remove);
    let mut out: Vec<String> = Vec::new();
    for x in original {
        let t = x.trim();
        if t.is_empty() || rem.iter().any(|r| r.eq_ignore_ascii_case(t)) {
            continue;
        }
        if !out.iter().any(|e| e.eq_ignore_ascii_case(t)) {
            out.push(t.to_string());
        }
    }
    for a in norm_list(add) {
        if !rem.iter().any(|r| r.eq_ignore_ascii_case(&a))
            && !out.iter().any(|e| e.eq_ignore_ascii_case(&a))
        {
            out.push(a);
        }
    }
    out
}

fn to_link_items(names: &[String], link_map: &[(String, String)]) -> Vec<LinkItem> {
    names
        .iter()
        .map(|n| {
            let existing = link_map
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(n))
                .map(|(_, u)| u.clone())
                .unwrap_or_default();
            LinkItem {
                name: n.clone(),
                url: existing,
            }
        })
        .collect()
}

impl MetaOverrideStore {
    pub fn load() -> Self {
        let Ok(s) = std::fs::read_to_string(override_file_path()) else {
            return Self::default();
        };
        serde_json::from_str::<Vec<MetadataOverride>>(&s)
            .map(|items| Self { items })
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let s = serde_json::to_string_pretty(&self.items).map_err(|e| e.to_string())?;
        crate::config::atomic_write_text(&override_file_path(), &s)
    }

    pub fn get(&self, code: &str, id: &str) -> Option<&MetadataOverride> {
        let k = canonical_key(code, id);
        self.items.iter().find(|o| o.key.eq_ignore_ascii_case(&k))
    }

    pub fn upsert(&mut self, mut ov: MetadataOverride) -> Result<(), String> {
        ov.actors_add = norm_list(&ov.actors_add);
        ov.actors_remove = norm_list(&ov.actors_remove);
        ov.tags_add = norm_list(&ov.tags_add);
        ov.tags_remove = norm_list(&ov.tags_remove);
        ov.updated_at = now_ts();
        if ov.key.trim().is_empty() {
            ov.key = canonical_key(&ov.code, "");
        }
        if let Some(pos) = self
            .items
            .iter()
            .position(|x| x.key.eq_ignore_ascii_case(&ov.key))
        {
            self.items[pos] = ov;
        } else {
            self.items.insert(0, ov);
        }
        self.save()
    }

    pub fn remove(&mut self, code: &str, id: &str) -> Result<bool, String> {
        let k = canonical_key(code, id);
        let before = self.items.len();
        self.items.retain(|o| !o.key.eq_ignore_ascii_case(&k));
        let removed = self.items.len() != before;
        if removed {
            self.save()?;
        }
        Ok(removed)
    }

    pub fn apply_to_summary(&self, m: &mut MovieSummary) {
        let Some(ov) = self.get(&m.code, &m.id) else {
            return;
        };
        if !ov.title.trim().is_empty() {
            m.title = ov.title.trim().to_string();
            m.origin_title = m.origin_title.clone();
        }
        if !ov.maker.trim().is_empty() {
            m.maker = ov.maker.trim().to_string();
        }
        if !m.actors.is_empty() || !ov.actors_add.is_empty() || !ov.actors_remove.is_empty() {
            m.actors = merge_names(&m.actors, &ov.actors_remove, &ov.actors_add);
        }
        m.tags = merge_names(&m.tags, &ov.tags_remove, &ov.tags_add);
    }

    pub fn apply_to_detail(&self, d: &mut MovieDetail) {
        let Some(ov) = self.get(&d.code, &d.id) else {
            return;
        };
        if !ov.title.trim().is_empty() {
            d.title = ov.title.trim().to_string();
        }
        if !ov.maker.trim().is_empty() {
            if let Some(first) = d.maker.first_mut() {
                first.name = ov.maker.trim().to_string();
            } else {
                d.maker.push(LinkItem {
                    name: ov.maker.trim().to_string(),
                    url: String::new(),
                });
            }
        }
        if !ov.actors_add.is_empty() || !ov.actors_remove.is_empty() {
            let orig_names: Vec<String> = d.actors.iter().map(|a| a.name.clone()).collect();
            let links: Vec<(String, String)> = d
                .actors
                .iter()
                .map(|a| (a.name.clone(), a.url.clone()))
                .collect();
            let merged = merge_names(&orig_names, &ov.actors_remove, &ov.actors_add);
            d.actors = to_link_items(&merged, &links);
        }
        if !ov.tags_add.is_empty() || !ov.tags_remove.is_empty() {
            let orig_names: Vec<String> = d.tags.iter().map(|t| t.name.clone()).collect();
            let links: Vec<(String, String)> = d
                .tags
                .iter()
                .map(|t| (t.name.clone(), t.url.clone()))
                .collect();
            let merged = merge_names(&orig_names, &ov.tags_remove, &ov.tags_add);
            d.tags = to_link_items(&merged, &links);
        }
    }

    /// 用详情页官方原始字段构造一份默认覆盖草稿（保留已有覆盖的修改项，仅补齐基准快照）。
    pub fn draft_from_detail(&self, d: &MovieDetail) -> MetadataOverride {
        let key = canonical_key(&d.code, &d.id);
        let mut ov = self.get(&d.code, &d.id).cloned().unwrap_or_default();
        ov.key = key;
        ov.code = d.code.clone();
        if ov.base_title.is_empty() {
            ov.base_title = d.title.clone();
            ov.base_maker = d.maker.first().map(|m| m.name.clone()).unwrap_or_default();
            ov.base_actors = d.actors.iter().map(|a| a.name.clone()).collect();
            ov.base_tags = d.tags.iter().map(|t| t.name.clone()).collect();
        }
        ov
    }

    /// 与当前官方最新字段做对账：比较保存时的基准快照与当前官方数据，给出差异与合并预览。
    pub fn reconcile(
        &self,
        ov: &MetadataOverride,
        cur_title: &str,
        cur_actors: &[String],
        cur_tags: &[String],
        cur_maker: &str,
    ) -> ReconcileReport {
        let title_changed = cur_title != ov.base_title;
        let actors_changed = !same_set(cur_actors, &ov.base_actors);
        let tags_changed = !same_set(cur_tags, &ov.base_tags);
        let maker_changed = cur_maker != ov.base_maker;
        let official_unchanged =
            !(title_changed || actors_changed || tags_changed || maker_changed);

        let mut lines = Vec::new();
        if !ov.title.trim().is_empty() {
            lines.push(format!(
                "标题：官方「{cur_title}」 → 本地覆盖「{}」",
                ov.title.trim()
            ));
        }
        if !ov.maker.trim().is_empty() {
            lines.push(format!(
                "片商：官方「{cur_maker}」 → 本地覆盖「{}」",
                ov.maker.trim()
            ));
        }
        let merged_actors = merge_names(cur_actors, &ov.actors_remove, &ov.actors_add);
        if merged_actors != norm_list(cur_actors) {
            lines.push(format!("演员：合并后 {}", merged_actors.join("、")));
        }
        let merged_tags = merge_names(cur_tags, &ov.tags_remove, &ov.tags_add);
        if merged_tags != norm_list(cur_tags) {
            lines.push(format!("标签：合并后 {}", merged_tags.join("、")));
        }

        let mut details = Vec::new();
        if title_changed {
            details.push(format!(
                "官方标题已变更：「{}」→「{cur_title}」",
                ov.base_title
            ));
        }
        if maker_changed {
            details.push(format!(
                "官方片商已变更：「{}」→「{cur_maker}」",
                ov.base_maker
            ));
        }
        if actors_changed {
            details.push(format!(
                "官方演员列表有变动（原基准 {} 人，现 {} 人）",
                ov.base_actors.len(),
                cur_actors.len()
            ));
        }
        if tags_changed {
            details.push(format!(
                "官方标签列表有变动（原基准 {} 个，现 {} 个）",
                ov.base_tags.len(),
                cur_tags.len()
            ));
        }

        // 冲突定义：官方新列表里已包含你原本手动要加的名字（重复但仍兼容）或删掉了你本地移除的目标已不存在（已自动满足），属于可自动合并而非硬冲突。
        ReconcileReport {
            official_unchanged,
            official_changed_fields: details,
            merged_preview: lines,
            can_auto_merge: true,
        }
    }

    /// 对账后重定基准：保留用户的增删改覆盖项，但把官方最新字段记为新的基准快照（避免重复提示同一上游变动）。
    pub fn rebase(
        &mut self,
        code: &str,
        id: &str,
        cur_title: &str,
        cur_actors: &[String],
        cur_tags: &[String],
        cur_maker: &str,
    ) -> Result<(), String> {
        let k = canonical_key(code, id);
        if let Some(ov) = self
            .items
            .iter_mut()
            .find(|o| o.key.eq_ignore_ascii_case(&k))
        {
            ov.base_title = cur_title.to_string();
            ov.base_actors = norm_list(cur_actors);
            ov.base_tags = norm_list(cur_tags);
            ov.base_maker = cur_maker.to_string();
            ov.updated_at = now_ts();
            self.save()?;
        }
        Ok(())
    }
}

fn same_set(a: &[String], b: &[String]) -> bool {
    let na = norm_list(a);
    let nb = norm_list(b);
    na.len() == nb.len()
        && na
            .iter()
            .all(|x| nb.iter().any(|y| y.eq_ignore_ascii_case(x)))
}

#[derive(Clone, Debug)]
pub struct ReconcileReport {
    pub official_unchanged: bool,
    pub official_changed_fields: Vec<String>,
    pub merged_preview: Vec<String>,
    pub can_auto_merge: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_names_remove_add_dedup() {
        let orig = vec!["甲".to_string(), "乙".to_string(), "丙".to_string()];
        let m = merge_names(
            &orig,
            &["乙".to_string()],
            &["丙".to_string(), "丁".to_string()],
        );
        assert_eq!(
            m,
            vec!["甲".to_string(), "丙".to_string(), "丁".to_string()]
        );
    }

    #[test]
    fn apply_and_reconcile_lifecycle() {
        let mut d = MovieDetail::default();
        d.id = "abc".into();
        d.code = "TEST-001".into();
        d.title = "官方旧标题".into();
        d.maker = vec![LinkItem {
            name: "片商A".into(),
            url: "".into(),
        }];
        d.actors = vec![
            LinkItem {
                name: "演员甲".into(),
                url: "u1".into(),
            },
            LinkItem {
                name: "演员乙".into(),
                url: "u2".into(),
            },
        ];
        d.tags = vec![LinkItem {
            name: "单体".into(),
            url: "".into(),
        }];

        let mut store = MetaOverrideStore::default();
        let mut ov = store.draft_from_detail(&d);
        ov.title = "我的订正标题".into();
        ov.actors_remove = vec!["演员乙".into()];
        ov.actors_add = vec!["演员丙".into()];
        ov.tags_add = vec!["精选".into()];
        store.items.push(ov.clone());

        let mut m = MovieSummary {
            id: "abc".into(),
            code: "test-001".into(),
            title: "官方旧标题".into(),
            actors: vec!["演员甲".into(), "演员乙".into()],
            tags: vec!["单体".into()],
            ..Default::default()
        };
        store.apply_to_summary(&mut m);
        assert_eq!(m.title, "我的订正标题");
        assert_eq!(m.actors, vec!["演员甲".to_string(), "演员丙".to_string()]);
        assert!(m.tags.contains(&"精选".to_string()));

        let mut d2 = d.clone();
        store.apply_to_detail(&mut d2);
        assert_eq!(d2.title, "我的订正标题");
        assert_eq!(d2.actors.len(), 2);
        assert_eq!(d2.actors[1].name, "演员丙");
        assert_eq!(d2.actors[1].url, ""); // 新增演员无原链接但不 panic

        let rep = store.reconcile(
            &ov,
            &d.title,
            &["演员甲".into(), "演员乙".into()],
            &["单体".into()],
            "片商A",
        );
        assert!(rep.official_unchanged);
        assert!(!rep.merged_preview.is_empty());

        // 官方后续订正了标题 -> 对账检测到官方变动，但本地覆盖仍可干净合并
        let rep2 = store.reconcile(
            &ov,
            "官方新标题",
            &["演员甲".into(), "演员乙".into()],
            &["单体".into()],
            "片商A",
        );
        assert!(!rep2.official_unchanged);
        assert_eq!(rep2.official_changed_fields.len(), 1);
        assert!(rep2.can_auto_merge);
    }

    #[test]
    fn canonical_key_prefers_uppercase_code() {
        assert_eq!(canonical_key("ssis-001", "Z9"), "SSIS-001");
        assert_eq!(canonical_key("  ", "Z9"), "id:Z9");
    }
}
