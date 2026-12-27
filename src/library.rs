use crate::config::{library_path, AppConfig};
use crate::model::{MagnetItem, MovieSummary};
use serde::{Deserialize, Serialize};
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedMagnet {
    pub movie_code: String,
    pub movie_title: String,
    pub magnet_name: String,
    pub url: String,
    pub size_label: String,
    pub saved_at: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct LibraryData {
    pub favorites: Vec<MovieSummary>,
    pub history: Vec<MovieSummary>,
    pub magnets: Vec<SavedMagnet>,
    pub search_history: Vec<String>,
    /// 个人 1–5 星评分（与官方 score 完全独立，存本地并随加密备份导出）
    #[serde(default)]
    pub ratings: Vec<PersonalRating>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PersonalRating {
    pub movie_id: String,
    pub code: String,
    pub stars: u8,
    pub rated_at: u64,
}

fn now_ts() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl LibraryData {
    pub fn load() -> Self {
        fs::read_to_string(library_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let path = library_path();
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = crate::config::atomic_write_text(&path, &s);
        }
    }

    pub fn is_favorite(&self, id: &str) -> bool {
        self.favorites.iter().any(|m| m.id == id)
    }

    pub fn toggle_favorite(&mut self, movie: MovieSummary) -> bool {
        if self.is_favorite(&movie.id) {
            self.favorites.retain(|m| m.id != movie.id);
            self.save();
            false
        } else {
            self.favorites.insert(0, movie);
            self.save();
            true
        }
    }

    pub fn record_history(&mut self, movie: MovieSummary) {
        self.history.retain(|m| m.id != movie.id);
        self.history.insert(0, movie);
        if self.history.len() > 200 {
            self.history.truncate(200);
        }
        self.save();
    }

    pub fn record_search(&mut self, q: &str) {
        let q = q.trim();
        if q.is_empty() {
            return;
        }
        self.search_history.retain(|s| s != q);
        self.search_history.insert(0, q.to_string());
        if self.search_history.len() > 30 {
            self.search_history.truncate(30);
        }
        self.save();
    }

    pub fn save_magnet(&mut self, movie_code: &str, movie_title: &str, m: &MagnetItem) -> bool {
        if self.magnets.iter().any(|x| x.url == m.url) {
            return false;
        }
        self.magnets.insert(
            0,
            SavedMagnet {
                movie_code: movie_code.to_string(),
                movie_title: movie_title.to_string(),
                magnet_name: m.name.clone(),
                url: m.url.clone(),
                size_label: m.size_label(),
                saved_at: now_ts(),
            },
        );
        self.save();
        true
    }

    pub fn remove_magnet(&mut self, url: &str) {
        self.magnets.retain(|x| x.url != url);
        self.save();
    }

    /// 查询个人评分（1–5），0 表示未评分。优先按内部 ID 匹配，同时兼容相同番号跨网页/App 入口匹配。
    pub fn personal_rating(&self, id: &str, code: &str) -> u8 {
        self.ratings
            .iter()
            .find(|r| {
                (!id.trim().is_empty() && !r.movie_id.trim().is_empty() && r.movie_id == id)
                    || (!code.trim().is_empty() && r.code.eq_ignore_ascii_case(code.trim()))
            })
            .map(|r| r.stars.min(5))
            .unwrap_or(0)
    }

    pub fn personal_rating_for_movie(&self, m: &MovieSummary) -> u8 {
        self.personal_rating(&m.id, &m.code)
    }

    pub fn personal_rating_detail(&self, d: &crate::model::MovieDetail) -> u8 {
        self.personal_rating(&d.id, &d.code)
    }

    /// 设置个人评分（1–5 星；传 0 清除评分）。
    pub fn set_personal_rating(&mut self, id: &str, code: &str, stars: u8) {
        self.set_personal_rating_mem(id, code, stars);
        self.save();
    }

    pub fn set_personal_rating_mem(&mut self, id: &str, code: &str, stars: u8) {
        let s = stars.min(5);
        self.ratings.retain(|r| {
            let same = (!id.trim().is_empty() && r.movie_id == id)
                || (!code.trim().is_empty() && r.code.eq_ignore_ascii_case(code.trim()));
            !same
        });
        if s > 0 {
            self.ratings.push(PersonalRating {
                movie_id: id.trim().to_string(),
                code: code.trim().to_string(),
                stars: s,
                rated_at: now_ts(),
            });
        }
    }

    pub fn set_personal_rating_for_movie(&mut self, m: &MovieSummary, stars: u8) {
        self.set_personal_rating(&m.id, &m.code, stars);
    }

    #[allow(dead_code)]
    pub fn cfg(&self, cfg: &AppConfig) -> bool {
        !cfg.base_url.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn personal_rating_stars_and_clear_in_memory() {
        let mut lib = LibraryData::default();
        assert_eq!(lib.personal_rating("m1", "ABC-1"), 0);
        lib.set_personal_rating_mem("m1", "ABC-1", 4);
        assert_eq!(lib.personal_rating("m1", "ABC-1"), 4);
        assert_eq!(lib.personal_rating("other-id", "abc-1"), 4);
        lib.set_personal_rating_mem("m1", "ABC-1", 9);
        assert_eq!(lib.personal_rating("m1", "abc-1"), 5);
        let old: LibraryData = serde_json::from_str(
            r#"{"favorites":[],"history":[],"magnets":[],"search_history":[]}"#,
        )
        .unwrap();
        assert!(old.ratings.is_empty());
        let json = serde_json::to_string(&lib).unwrap();
        assert!(json.contains("\"stars\":5"));
        lib.set_personal_rating_mem("m1", "ABC-1", 0);
        assert_eq!(lib.personal_rating("m1", "ABC-1"), 0);
        assert!(lib.ratings.is_empty());
    }
}
