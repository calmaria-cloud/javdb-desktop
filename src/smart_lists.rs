//! 智能片库规则引擎：按本地 SQLite 条件自动筛选收藏/索引影片，无需联网。
//!
//! 规则支持：关键词（番号/标题）、最低评分、仅中字、最低时长（分钟）、必含标签、排除标签、仅含磁链、结果条数上限。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SmartRule {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub keyword: String,
    #[serde(default)]
    pub min_score: f32,
    #[serde(default)]
    pub only_cn: bool,
    #[serde(default)]
    pub only_magnet: bool,
    #[serde(default)]
    pub min_duration: u32,
    #[serde(default)]
    pub include_tags: Vec<String>,
    #[serde(default)]
    pub exclude_tags: Vec<String>,
    #[serde(default = "default_limit")]
    pub limit: usize,
}

fn default_limit() -> usize {
    200
}

impl Default for SmartRule {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: "智能片库".into(),
            keyword: String::new(),
            min_score: 4.0,
            only_cn: false,
            only_magnet: false,
            min_duration: 0,
            include_tags: Vec::new(),
            exclude_tags: Vec::new(),
            limit: 200,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct SmartListStore {
    pub rules: Vec<SmartRule>,
}

pub fn smart_lists_path() -> PathBuf {
    crate::config::default_data_dir().join("smart_lists.json")
}

impl SmartListStore {
    pub fn load() -> Self {
        std::fs::read_to_string(smart_lists_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_else(|| Self {
                rules: vec![
                    SmartRule {
                        id: "preset_highscore_cn".into(),
                        name: "高分中字精选（≥4.3 分）".into(),
                        min_score: 4.3,
                        only_cn: true,
                        ..Default::default()
                    },
                    SmartRule {
                        id: "preset_magnet".into(),
                        name: "含磁链新片".into(),
                        min_score: 0.0,
                        only_magnet: true,
                        ..Default::default()
                    },
                ],
            })
    }

    pub fn save(&self) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            if let Some(p) = smart_lists_path().parent() {
                let _ = std::fs::create_dir_all(p);
            }
            let _ = crate::config::atomic_write_text(&smart_lists_path(), &s);
        }
    }

    pub fn evaluate(
        &self,
        rule: &SmartRule,
        index: &crate::sqlite_index::LocalIndex,
    ) -> Vec<crate::model::MovieSummary> {
        index.query_smart_movies(rule)
    }
}
