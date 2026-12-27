//! 本地 SQLite 索引（`%APPDATA%\JavDBDesktop\library.db`）
//!
//! - `movies`：所有浏览过的影片摘要（含详情页回填的完整标签）
//! - `magnets`：详情页磁力链接 + 质量评分（infohash 为主键）
//! - `reviews`：短评正文（含评论里的磁力）
//! - `downloads`：下载器任务镜像（qBittorrent / aria2）与后处理状态
//! - `movies_fts`：FTS5 trigram 全文索引（中文子串与番号均可匹配）
//!
//! 全部在 UI 线程同步调用（SQLite 本地读写为微秒级），不跨线程共享连接。

use crate::model::{MagnetItem, MovieDetail, MovieSummary, ReviewItem};
use crate::quality;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn db_path() -> PathBuf {
    crate::config::default_data_dir().join("library.db")
}

fn now_ts() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Debug, Default)]
pub struct IndexStats {
    pub movies: usize,
    pub magnets: usize,
    pub reviews: usize,
    pub downloads: usize,
}

#[derive(Clone, Debug, Default)]
pub struct MagnetHit {
    pub key: String,
    pub url: String,
    pub movie_id: String,
    pub movie_code: String,
    pub movie_title: String,
    pub name: String,
    pub size_mb: f64,
    pub tags: String,
    pub quality_score: i32,
    pub quality_summary: String,
    pub date: String,
}

#[derive(Clone, Debug, Default)]
pub struct DownloadRecord {
    pub hash: String,
    pub gid: String,
    pub url: String,
    pub name: String,
    pub movie_code: String,
    pub movie_title: String,
    pub client: String,
    pub status: String,
    pub progress: f64,
    pub save_path: String,
    pub content_path: String,
    pub size_bytes: u64,
    pub added_at: i64,
    pub updated_at: i64,
    pub post_processed: bool,
    pub error: String,
    /// 导出或本地已有的预览 MP4 路径（详情页可直接「▶ 播放预览」）。
    pub preview_path: String,
}

#[derive(Clone, Debug, Default)]
pub struct NamedStat {
    pub name: String,
    pub count: usize,
}

#[derive(Clone, Debug, Default)]
pub struct IndexSummaryStats {
    pub top_tags: Vec<NamedStat>,
    pub by_year: Vec<NamedStat>,
    pub score_buckets: Vec<NamedStat>,
    pub avg_magnets: f32,
    pub downloaded_total: usize,
    pub downloaded_done: usize,
}

pub struct LocalIndex {
    conn: Connection,
    fts: bool,
    magnets_fts: bool,
}

const SCHEMA: &str = r#"
PRAGMA journal_mode = WAL;
CREATE TABLE IF NOT EXISTS movies (
    id TEXT PRIMARY KEY,
    path TEXT NOT NULL DEFAULT '',
    code TEXT NOT NULL DEFAULT '',
    title TEXT NOT NULL DEFAULT '',
    origin_title TEXT NOT NULL DEFAULT '',
    actors TEXT NOT NULL DEFAULT '',
    maker TEXT NOT NULL DEFAULT '',
    cover_url TEXT NOT NULL DEFAULT '',
    release_date TEXT NOT NULL DEFAULT '',
    score REAL,
    score_text TEXT NOT NULL DEFAULT '',
    tags TEXT NOT NULL DEFAULT '',
    has_magnet INTEGER NOT NULL DEFAULT 0,
    magnets_count INTEGER NOT NULL DEFAULT 0,
    duration INTEGER NOT NULL DEFAULT 0,
    can_play INTEGER NOT NULL DEFAULT 0,
    source TEXT NOT NULL DEFAULT '',
    updated_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS magnets (
    key TEXT PRIMARY KEY,
    url TEXT NOT NULL,
    movie_id TEXT NOT NULL DEFAULT '',
    movie_code TEXT NOT NULL DEFAULT '',
    movie_title TEXT NOT NULL DEFAULT '',
    name TEXT NOT NULL DEFAULT '',
    meta TEXT NOT NULL DEFAULT '',
    date TEXT NOT NULL DEFAULT '',
    tags TEXT NOT NULL DEFAULT '',
    size_mb REAL NOT NULL DEFAULT 0,
    files INTEGER NOT NULL DEFAULT 0,
    quality_score INTEGER NOT NULL DEFAULT 0,
    quality_summary TEXT NOT NULL DEFAULT '',
    added_at INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_magnets_movie ON magnets(movie_id);
CREATE INDEX IF NOT EXISTS idx_magnets_code ON magnets(movie_code);
CREATE INDEX IF NOT EXISTS idx_magnets_score ON magnets(quality_score DESC);
CREATE TABLE IF NOT EXISTS reviews (
    id TEXT PRIMARY KEY,
    movie_id TEXT NOT NULL,
    author TEXT NOT NULL DEFAULT '',
    score INTEGER NOT NULL DEFAULT 0,
    date TEXT NOT NULL DEFAULT '',
    likes INTEGER NOT NULL DEFAULT 0,
    content TEXT NOT NULL DEFAULT '',
    magnets TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_reviews_movie ON reviews(movie_id);
CREATE TABLE IF NOT EXISTS downloads (
    hash TEXT PRIMARY KEY,
    gid TEXT NOT NULL DEFAULT '',
    url TEXT NOT NULL DEFAULT '',
    name TEXT NOT NULL DEFAULT '',
    movie_code TEXT NOT NULL DEFAULT '',
    movie_title TEXT NOT NULL DEFAULT '',
    client TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT '',
    progress REAL NOT NULL DEFAULT 0,
    save_path TEXT NOT NULL DEFAULT '',
    content_path TEXT NOT NULL DEFAULT '',
    size_bytes INTEGER NOT NULL DEFAULT 0,
    added_at INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL DEFAULT 0,
    post_processed INTEGER NOT NULL DEFAULT 0,
    error TEXT NOT NULL DEFAULT '',
    preview_path TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS previews (
    code TEXT PRIMARY KEY,
    title TEXT NOT NULL DEFAULT '',
    path TEXT NOT NULL DEFAULT '',
    updated_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS play_positions (
    key TEXT PRIMARY KEY,
    seconds INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS watched_history (
    movie_id TEXT PRIMARY KEY,
    code TEXT NOT NULL DEFAULT '',
    title TEXT NOT NULL DEFAULT '',
    cover_url TEXT NOT NULL DEFAULT '',
    watched_at INTEGER NOT NULL DEFAULT 0,
    synced_cloud INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS auto_downloads (
    movie_id TEXT NOT NULL,
    code TEXT NOT NULL DEFAULT '',
    sub_id TEXT NOT NULL DEFAULT '',
    sub_label TEXT NOT NULL DEFAULT '',
    magnet_url TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT '',
    detail TEXT NOT NULL DEFAULT '',
    ts INTEGER NOT NULL DEFAULT 0,
    attempts INTEGER NOT NULL DEFAULT 1,
    next_retry_at INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (movie_id, sub_id)
);

"#;

const FTS_MOVIES_SCHEMA: &str = r#"
CREATE VIRTUAL TABLE IF NOT EXISTS movies_fts USING fts5(
    id UNINDEXED, code, title, origin_title, tags, tokenize='trigram'
);
"#;

const FTS_MAGNETS_SCHEMA: &str = r#"
CREATE VIRTUAL TABLE IF NOT EXISTS magnets_fts USING fts5(
    key UNINDEXED, movie_id UNINDEXED, code, name, movie_title, tags, tokenize='trigram'
);
"#;

fn init_cache() -> &'static std::sync::Mutex<
    std::collections::HashMap<PathBuf, (Option<std::time::SystemTime>, bool, bool)>,
> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<
            std::collections::HashMap<PathBuf, (Option<std::time::SystemTime>, bool, bool)>,
        >,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

impl LocalIndex {
    pub fn open_default() -> Result<Self, String> {
        Self::open(&db_path())
    }

    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        // 同一进程内重复打开同一个未删除重建过的 SQLite 文件时（例如每 5~30 秒的后台下载轮询），
        // 跳过整套 CREATE TABLE / ALTER TABLE 与 FTS 全表 COUNT(*)，只恢复必要的 pragma 与 FTS 标志位。
        let created = std::fs::metadata(path).and_then(|m| m.created()).ok();
        if let Some(created_t) = created {
            if let Ok(map) = init_cache().lock() {
                if let Some((cached_created, fts, m_fts)) = map.get(path) {
                    if *cached_created == Some(created_t) {
                        if let Ok(conn) = Connection::open(path) {
                            let _ = conn.execute_batch(
                                "PRAGMA journal_mode = WAL; PRAGMA busy_timeout = 5000;",
                            );
                            return Ok(Self {
                                conn,
                                fts: *fts,
                                magnets_fts: *m_fts,
                            });
                        }
                    }
                }
            }
        }
        let conn = Connection::open(path).map_err(|e| format!("打开本地索引失败：{e}"))?;
        let mut idx = Self {
            conn,
            fts: false,
            magnets_fts: false,
        };
        idx.init()?;
        if let Some(created_t) = std::fs::metadata(path).and_then(|m| m.created()).ok() {
            if let Ok(mut map) = init_cache().lock() {
                if map.len() > 64 {
                    map.clear();
                }
                map.insert(
                    path.to_path_buf(),
                    (Some(created_t), idx.fts, idx.magnets_fts),
                );
            }
        }
        Ok(idx)
    }

    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory().map_err(|e| format!("创建内存索引失败：{e}"))?;
        let mut idx = Self {
            conn,
            fts: false,
            magnets_fts: false,
        };
        idx.init()?;
        Ok(idx)
    }

    fn init(&mut self) -> Result<(), String> {
        // WAL 在内存库上会失败，忽略单条错误即可
        let _ = self
            .conn
            .execute_batch("PRAGMA journal_mode = WAL; PRAGMA busy_timeout = 5000;");
        self.conn
            .execute_batch(SCHEMA)
            .map_err(|e| format!("初始化本地索引表失败：{e}"))?;
        // 旧库迁移：为 downloads 增加 gid / preview_path 列（忽略已存在报错）
        let _ = self.conn.execute(
            "ALTER TABLE downloads ADD COLUMN gid TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = self.conn.execute(
            "ALTER TABLE downloads ADD COLUMN preview_path TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = self.conn.execute(
            "ALTER TABLE auto_downloads ADD COLUMN attempts INTEGER NOT NULL DEFAULT 1",
            [],
        );
        let _ = self.conn.execute(
            "ALTER TABLE auto_downloads ADD COLUMN next_retry_at INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = self.conn.execute(
            "ALTER TABLE movies ADD COLUMN actors TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = self.conn.execute(
            "ALTER TABLE movies ADD COLUMN maker TEXT NOT NULL DEFAULT ''",
            [],
        );

        self.fts = self.conn.execute_batch(FTS_MOVIES_SCHEMA).is_ok();
        if self.fts {
            // 如果之前没有 FTS 表，补建索引
            let n: i64 = self
                .conn
                .query_row("SELECT COUNT(*) FROM movies_fts", [], |r| r.get(0))
                .unwrap_or(0);
            let m: i64 = self
                .conn
                .query_row("SELECT COUNT(*) FROM movies", [], |r| r.get(0))
                .unwrap_or(0);
            if n == 0 && m > 0 {
                self.rebuild_fts();
            }
        }
        self.magnets_fts = self.conn.execute_batch(FTS_MAGNETS_SCHEMA).is_ok();
        if self.magnets_fts {
            let n: i64 = self
                .conn
                .query_row("SELECT COUNT(*) FROM magnets_fts", [], |r| r.get(0))
                .unwrap_or(0);
            if n == 0 {
                self.rebuild_magnets_fts();
            }
        }
        Ok(())
    }

    pub fn fts_available(&self) -> bool {
        self.fts
    }

    pub fn magnets_fts_available(&self) -> bool {
        self.magnets_fts
    }

    fn rebuild_fts(&self) {
        if !self.fts {
            return;
        }
        let _ = self.conn.execute("DELETE FROM movies_fts", []);
        if let Ok(mut stmt) = self.conn.prepare("SELECT id, code, title, origin_title, tags || ',' || actors || ',' || maker FROM movies") {
            let rows: Vec<(String, String, String, String, String)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
                .map(|it| it.filter_map(|x| x.ok()).collect())
                .unwrap_or_default();
            for (id, code, title, origin_title, tags) in rows {
                let _ = self.conn.execute(
                    "INSERT INTO movies_fts(id, code, title, origin_title, tags) VALUES (?1,?2,?3,?4,?5)",
                    params![id, code, title, origin_title, tags],
                );
            }
        }
    }

    fn sync_fts(&self, id: &str, code: &str, title: &str, origin_title: &str, tags: &str) {
        if !self.fts {
            return;
        }
        let _ = self
            .conn
            .execute("DELETE FROM movies_fts WHERE id = ?1", params![id]);
        let _ = self.conn.execute(
            "INSERT INTO movies_fts(id, code, title, origin_title, tags) VALUES (?1,?2,?3,?4,?5)",
            params![id, code, title, origin_title, tags],
        );
    }

    fn rebuild_magnets_fts(&self) {
        if !self.magnets_fts {
            return;
        }
        let _ = self.conn.execute("DELETE FROM magnets_fts", []);
        if let Ok(mut stmt) = self
            .conn
            .prepare("SELECT key, movie_id, movie_code, name, movie_title, tags FROM magnets")
        {
            let rows: Vec<(String, String, String, String, String, String)> = stmt
                .query_map([], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                })
                .map(|it| it.filter_map(|x| x.ok()).collect())
                .unwrap_or_default();
            for (key, mid, code, name, title, tags) in rows {
                let _ = self.conn.execute(
                    "INSERT INTO magnets_fts(key, movie_id, code, name, movie_title, tags) VALUES (?1,?2,?3,?4,?5,?6)",
                    params![key, mid, code, name, title, tags],
                );
            }
        }
    }

    fn sync_magnets_fts(&self, key: &str) {
        if !self.magnets_fts {
            return;
        }
        let _ = self
            .conn
            .execute("DELETE FROM magnets_fts WHERE key = ?1", params![key]);
        let _ = self.conn.execute(
            "INSERT INTO magnets_fts(key, movie_id, code, name, movie_title, tags)
             SELECT key, movie_id, movie_code, name, movie_title, tags FROM magnets WHERE key = ?1",
            params![key],
        );
    }

    // ------------------------------------------------------------------ movies

    pub fn upsert_movie(&self, m: &MovieSummary, source: &str) -> Result<(), String> {
        if m.id.is_empty() {
            return Ok(());
        }
        let tags = m.tags.join(",");
        let now = now_ts();
        self.conn
            .execute(
                r#"INSERT INTO movies (id, path, code, title, origin_title, actors, maker, cover_url, release_date, score, score_text, tags,
                        has_magnet, magnets_count, duration, can_play, source, updated_at)
                   VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)
                   ON CONFLICT(id) DO UPDATE SET
                     path = CASE WHEN excluded.path <> '' THEN excluded.path ELSE movies.path END,
                     code = CASE WHEN excluded.code <> '' THEN excluded.code ELSE movies.code END,
                     title = CASE WHEN excluded.title <> '' THEN excluded.title ELSE movies.title END,
                     origin_title = CASE WHEN excluded.origin_title <> '' THEN excluded.origin_title ELSE movies.origin_title END,
                     actors = CASE WHEN excluded.actors <> '' THEN excluded.actors ELSE movies.actors END,
                     maker = CASE WHEN excluded.maker <> '' THEN excluded.maker ELSE movies.maker END,
                     cover_url = CASE WHEN excluded.cover_url <> '' THEN excluded.cover_url ELSE movies.cover_url END,
                     release_date = CASE WHEN excluded.release_date <> '' THEN excluded.release_date ELSE movies.release_date END,
                     score = COALESCE(excluded.score, movies.score),
                     score_text = CASE WHEN excluded.score_text <> '' THEN excluded.score_text ELSE movies.score_text END,
                     tags = CASE WHEN excluded.tags <> '' THEN excluded.tags ELSE movies.tags END,
                     has_magnet = MAX(movies.has_magnet, excluded.has_magnet),
                     magnets_count = MAX(movies.magnets_count, excluded.magnets_count),
                     duration = MAX(movies.duration, excluded.duration),
                     can_play = MAX(movies.can_play, excluded.can_play),
                     source = CASE WHEN excluded.source <> '' THEN excluded.source ELSE movies.source END,
                     updated_at = excluded.updated_at"#,
                params![
                    m.id,
                    m.path,
                    m.code,
                    m.title,
                    m.origin_title,
                    m.actors.join(","),
                    m.maker.clone(),
                    m.cover_url,
                    m.release_date,
                    m.score,
                    m.score_text,
                    tags,
                    m.has_magnet as i32,
                    m.magnets_count as i64,
                    m.duration as i64,
                    m.can_play as i32,
                    source,
                    now
                ],
            )
            .map_err(|e| format!("写入影片索引失败：{e}"))?;
        // 重新读取合并后的行，写入 FTS，保证 FTS 与主表一致
        if self.fts {
            if let Ok(Some(row)) = self
                .conn
                .query_row(
                    "SELECT code, title, origin_title, tags || ',' || actors || ',' || maker FROM movies WHERE id = ?1",
                    params![m.id],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?)),
                )
                .optional()
            {
                self.sync_fts(&m.id, &row.0, &row.1, &row.2, &row.3);
            }
        }
        Ok(())
    }

    pub fn upsert_movies(&self, items: &[MovieSummary], source: &str) -> Result<usize, String> {
        if items.is_empty() {
            return Ok(0);
        }
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let mut n = 0;
        for m in items {
            if self.upsert_movie(m, source).is_ok() {
                n += 1;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(n)
    }

    /// 详情页回填：影片信息 + 全部磁力（带质量评分）。
    pub fn upsert_detail(&self, d: &MovieDetail) -> Result<usize, String> {
        let summary = MovieSummary {
            id: d.id.clone(),
            path: d.url.clone(),
            code: d.code.clone(),
            title: d.title.clone(),
            cover_url: d.cover_url.clone(),
            release_date: d.release_date.clone(),
            score: d.score,
            score_text: d.score_text.clone(),
            tags: d.tags.iter().map(|t| t.name.clone()).collect(),
            has_magnet: !d.magnets.is_empty(),
            magnets_count: d.magnets.len() as u32,
            duration: d
                .duration
                .chars()
                .filter(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse()
                .unwrap_or(0),
            can_play: false,
            origin_title: d.origin_title.clone(),
            actors: d.actors.iter().map(|a| a.name.clone()).collect(),
            maker: d.maker.first().map(|m| m.name.clone()).unwrap_or_default(),
        };
        self.upsert_movie(&summary, "detail")?;
        let now = now_ts();
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        for m in &d.magnets {
            let q = quality::score_magnet(m);
            let key = quality::magnet_key(&m.url);
            self.conn
                .execute(
                    r#"INSERT INTO magnets (key, url, movie_id, movie_code, movie_title, name, meta, date, tags, size_mb, files,
                            quality_score, quality_summary, added_at)
                       VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)
                       ON CONFLICT(key) DO UPDATE SET
                         url = excluded.url,
                         movie_id = excluded.movie_id,
                         movie_code = excluded.movie_code,
                         movie_title = excluded.movie_title,
                         name = excluded.name,
                         meta = excluded.meta,
                         date = excluded.date,
                         tags = excluded.tags,
                         size_mb = excluded.size_mb,
                         files = excluded.files,
                         quality_score = excluded.quality_score,
                         quality_summary = excluded.quality_summary"#,
                    params![
                        key,
                        m.url,
                        d.id,
                        d.code,
                        d.title,
                        m.name,
                        m.meta,
                        m.date,
                        m.tags.join(","),
                        m.size_mb,
                        m.files as i64,
                        q.score as i64,
                        q.summary(),
                        now
                    ],
                )
                .map_err(|e| format!("写入磁力索引失败：{e}"))?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        for m in &d.magnets {
            self.sync_magnets_fts(&quality::magnet_key(&m.url));
        }
        Ok(d.magnets.len())
    }

    pub fn upsert_reviews(&self, movie_id: &str, items: &[ReviewItem]) -> Result<(), String> {
        if movie_id.is_empty() {
            return Ok(());
        }
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        for r in items {
            let id = format!("{movie_id}:{}", r.id);
            let _ = self.conn.execute(
                r#"INSERT INTO reviews (id, movie_id, author, score, date, likes, content, magnets)
                   VALUES (?1,?2,?3,?4,?5,?6,?7,?8)
                   ON CONFLICT(id) DO UPDATE SET
                     author = excluded.author, score = excluded.score, date = excluded.date,
                     likes = excluded.likes, content = excluded.content, magnets = excluded.magnets"#,
                params![
                    id,
                    movie_id,
                    r.author,
                    r.score as i64,
                    r.date,
                    r.likes as i64,
                    r.content,
                    r.magnets.join("\n")
                ],
            );
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn movie_count(&self) -> usize {
        self.conn
            .query_row("SELECT COUNT(*) FROM movies", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0) as usize
    }

    pub fn magnet_count(&self) -> usize {
        self.conn
            .query_row("SELECT COUNT(*) FROM magnets", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0) as usize
    }

    pub fn stats(&self) -> IndexStats {
        let c = |sql: &str| -> usize {
            self.conn
                .query_row(sql, [], |r| r.get::<_, i64>(0))
                .unwrap_or(0) as usize
        };
        IndexStats {
            movies: c("SELECT COUNT(*) FROM movies"),
            magnets: c("SELECT COUNT(*) FROM magnets"),
            reviews: c("SELECT COUNT(*) FROM reviews"),
            downloads: c("SELECT COUNT(*) FROM downloads"),
        }
    }

    fn row_to_summary(r: &rusqlite::Row<'_>) -> rusqlite::Result<MovieSummary> {
        let tags: String = r.get("tags")?;
        let score: Option<f64> = r.get("score")?;
        Ok(MovieSummary {
            id: r.get("id")?,
            path: r.get("path")?,
            code: r.get("code")?,
            title: r.get("title")?,
            cover_url: r.get("cover_url")?,
            release_date: r.get("release_date")?,
            score: score.map(|s| s as f32),
            score_text: r.get("score_text")?,
            tags: tags
                .split(',')
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .collect(),
            has_magnet: r.get::<_, i64>("has_magnet")? != 0,
            magnets_count: r.get::<_, i64>("magnets_count")? as u32,
            duration: r.get::<_, i64>("duration")? as u32,
            can_play: r.get::<_, i64>("can_play")? != 0,
            origin_title: r.get("origin_title")?,
            actors: r
                .get::<_, String>("actors")
                .unwrap_or_default()
                .split(',')
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .collect(),
            maker: r.get::<_, String>("maker").unwrap_or_default(),
        })
    }

    /// 全文搜索影片：优先 FTS5 trigram（≥3 字符），否则/无结果时退回 LIKE 子串匹配。
    pub fn search_movies(&self, q: &str, limit: usize) -> Vec<MovieSummary> {
        let q = q.trim();
        let limit = limit.max(1) as i64;
        let mut out: Vec<MovieSummary> = Vec::new();
        if q.is_empty() {
            return self.recent_movies(limit as usize);
        }
        if self.fts && q.chars().count() >= 3 {
            let quoted = format!("\"{}\"", q.replace('"', "\"\""));
            if let Ok(mut stmt) = self.conn.prepare(
                "SELECT m.* FROM movies_fts f JOIN movies m ON m.id = f.id WHERE movies_fts MATCH ?1 ORDER BY rank LIMIT ?2",
            ) {
                if let Ok(rows) = stmt.query_map(params![quoted, limit], Self::row_to_summary) {
                    out = rows.filter_map(|r| r.ok()).collect();
                }
            }
        }
        if out.is_empty() {
            out = self.like_movies(q, limit);
        }
        // 简繁异体归一化补充：若用户输入含简体（如「单体作品」）而库内为繁体「單體作品」，归一化后做二次匹配
        if out.len() < (limit as usize).min(10) {
            let nq = crate::zh_norm::normalize_cjk(q);
            if nq != q || q.chars().any(|c| c.is_alphanumeric() && !c.is_ascii()) {
                let extra = self.normalized_search(q, (limit as usize * 2).max(40));
                for m in extra {
                    if !out.iter().any(|x| x.id == m.id) {
                        out.push(m);
                        if out.len() >= limit as usize {
                            break;
                        }
                    }
                }
            }
        }
        out
    }

    fn normalized_search(&self, q: &str, limit: usize) -> Vec<MovieSummary> {
        let nq = crate::zh_norm::normalize_cjk(q).to_lowercase();
        let tokens: Vec<String> = nq
            .split_whitespace()
            .map(|t| t.to_string())
            .filter(|t| !t.is_empty())
            .collect();
        if tokens.is_empty() {
            return Vec::new();
        }
        self.recent_movies(8000)
            .into_iter()
            .filter(|m| {
                let hay = crate::zh_norm::normalize_cjk(&format!(
                    "{} {} {} {} {}",
                    m.code,
                    m.title,
                    m.origin_title,
                    m.tags.join(" "),
                    m.actors.join(" ")
                ))
                .to_lowercase();
                tokens.iter().all(|t| hay.contains(t.as_str()))
            })
            .take(limit)
            .collect()
    }

    fn like_movies(&self, q: &str, limit: i64) -> Vec<MovieSummary> {
        let tokens: Vec<String> = q.split_whitespace().map(|t| format!("%{t}%")).collect();
        if tokens.is_empty() {
            return Vec::new();
        }
        let mut sql = String::from("SELECT * FROM movies WHERE ");
        let mut clauses: Vec<String> = Vec::new();
        for i in 0..tokens.len() {
            let p = i + 1;
            clauses.push(format!(
                "(code LIKE ?{p} OR title LIKE ?{p} OR origin_title LIKE ?{p} OR tags LIKE ?{p} OR actors LIKE ?{p} OR maker LIKE ?{p})"
            ));
        }
        sql.push_str(&clauses.join(" AND "));
        sql.push_str(" ORDER BY updated_at DESC LIMIT ?");
        sql.push_str(&(tokens.len() + 1).to_string());
        let mut out = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(&sql) {
            let mut vals: Vec<&dyn rusqlite::ToSql> = Vec::new();
            for t in &tokens {
                vals.push(t);
            }
            let lim = limit;
            vals.push(&lim);
            if let Ok(rows) = stmt.query_map(vals.as_slice(), Self::row_to_summary) {
                out = rows.filter_map(|r| r.ok()).collect();
            }
        }
        out
    }

    pub fn recent_movies(&self, limit: usize) -> Vec<MovieSummary> {
        let mut out = Vec::new();
        if let Ok(mut stmt) = self
            .conn
            .prepare("SELECT * FROM movies ORDER BY updated_at DESC LIMIT ?1")
        {
            if let Ok(rows) = stmt.query_map(params![limit as i64], Self::row_to_summary) {
                out = rows.filter_map(|r| r.ok()).collect();
            }
        }
        out
    }

    /// 智能片库规则查询（纯 SQL，毫秒级）。
    pub fn query_smart_movies(&self, rule: &crate::smart_lists::SmartRule) -> Vec<MovieSummary> {
        let mut sql = String::from("SELECT * FROM movies WHERE 1=1");
        let mut vals: Vec<String> = Vec::new();
        if !rule.keyword.trim().is_empty() {
            let idx = vals.len() + 1;
            sql.push_str(&format!(" AND (code LIKE ?{idx} OR title LIKE ?{idx} OR origin_title LIKE ?{idx} OR tags LIKE ?{idx})"));
            vals.push(format!("%{}%", rule.keyword.trim()));
        }
        if rule.min_score > 0.0 {
            sql.push_str(" AND score >= ?");
            vals.push(format!("{}", rule.min_score));
        }
        if rule.only_cn {
            sql.push_str(" AND (tags LIKE '%中字%' OR tags LIKE '%字幕%' OR title LIKE '%中字%')");
        }
        if rule.only_magnet {
            sql.push_str(" AND has_magnet = 1");
        }
        if rule.min_duration > 0 {
            sql.push_str(" AND duration >= ?");
            vals.push(rule.min_duration.to_string());
        }
        for t in &rule.include_tags {
            let t = t.trim();
            if !t.is_empty() {
                sql.push_str(&format!(" AND tags LIKE ?{}", vals.len() + 1));
                vals.push(format!("%{t}%"));
            }
        }
        for t in &rule.exclude_tags {
            let t = t.trim();
            if !t.is_empty() {
                sql.push_str(&format!(" AND tags NOT LIKE ?{}", vals.len() + 1));
                vals.push(format!("%{t}%"));
            }
        }
        sql.push_str(" ORDER BY score DESC, release_date DESC LIMIT ?");
        let lim = rule.limit.max(1) as i64;
        let refs: Vec<&dyn rusqlite::ToSql> = vals
            .iter()
            .map(|v| v as &dyn rusqlite::ToSql)
            .chain(std::iter::once(&lim as &dyn rusqlite::ToSql))
            .collect();
        let mut out = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(&sql) {
            if let Ok(rows) = stmt.query_map(refs.as_slice(), Self::row_to_summary) {
                out = rows.filter_map(|r| r.ok()).collect();
            }
        }
        out
    }

    // ------------------------------------------------------- 观看进度记忆

    pub fn save_play_position(&self, key: &str, seconds: u64) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO play_positions (key, seconds, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET seconds = excluded.seconds, updated_at = excluded.updated_at",
                params![key, seconds as i64, now_ts()],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_play_position(&self, key: &str) -> u64 {
        self.conn
            .query_row(
                "SELECT seconds FROM play_positions WHERE key = ?1",
                params![key],
                |r| r.get::<_, i64>(0),
            )
            .optional()
            .ok()
            .flatten()
            .unwrap_or(0)
            .max(0) as u64
    }
    /// 按番号精确查找影片（下载完成后生成 NFO 用）。
    pub fn find_movie_by_code(&self, code: &str) -> Option<MovieSummary> {
        self.conn
            .query_row(
                "SELECT * FROM movies WHERE UPPER(code) = UPPER(?1) ORDER BY updated_at DESC LIMIT 1",
                params![code.trim()],
                Self::row_to_summary,
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn find_movie_by_id(&self, id: &str) -> Option<MovieSummary> {
        self.conn
            .query_row(
                "SELECT * FROM movies WHERE id = ?1",
                params![id],
                Self::row_to_summary,
            )
            .optional()
            .ok()
            .flatten()
    }

    // ------------------------------------------------------------------ magnets

    pub fn search_magnets(&self, q: &str, limit: usize) -> Vec<MagnetHit> {
        let q = q.trim();
        let limit = limit.max(1) as i64;
        let map = |r: &rusqlite::Row<'_>| -> rusqlite::Result<MagnetHit> {
            Ok(MagnetHit {
                key: r.get(0)?,
                url: r.get(1)?,
                movie_id: r.get(2)?,
                movie_code: r.get(3)?,
                movie_title: r.get(4)?,
                name: r.get(5)?,
                size_mb: r.get(6)?,
                tags: r.get(7)?,
                quality_score: r.get::<_, i64>(8)? as i32,
                quality_summary: r.get(9)?,
                date: r.get(10)?,
            })
        };
        // 支持跨影片多词全文检索：如 "START 中字 4K" → 每词在 番号/磁力名/影片标题/标签 中匹配
        if !q.is_empty() && self.magnets_fts {
            let tokens: Vec<String> = q
                .split_whitespace()
                .filter(|t| t.chars().count() >= 3)
                .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
                .collect();
            if tokens.len() == q.split_whitespace().count() && !tokens.is_empty() {
                let expr = tokens.join(" AND ");
                let sql = "SELECT m.key,m.url,m.movie_id,m.movie_code,m.movie_title,m.name,m.size_mb,m.tags,m.quality_score,m.quality_summary,m.date
                           FROM magnets_fts f JOIN magnets m ON m.key = f.key
                           WHERE magnets_fts MATCH ?1 ORDER BY m.quality_score DESC, m.size_mb DESC LIMIT ?2";
                if let Ok(mut stmt) = self.conn.prepare(sql) {
                    if let Ok(rows) = stmt.query_map(params![expr, limit], map) {
                        let out: Vec<MagnetHit> = rows.filter_map(|r| r.ok()).collect();
                        if !out.is_empty() {
                            return out;
                        }
                    }
                }
            }
        }
        let sql = if q.is_empty() {
            "SELECT key,url,movie_id,movie_code,movie_title,name,size_mb,tags,quality_score,quality_summary,date
             FROM magnets ORDER BY quality_score DESC, size_mb DESC LIMIT ?1"
        } else {
            "SELECT key,url,movie_id,movie_code,movie_title,name,size_mb,tags,quality_score,quality_summary,date
             FROM magnets WHERE name LIKE ?1 OR movie_code LIKE ?1 OR movie_title LIKE ?1 OR tags LIKE ?1 OR movie_code LIKE '%' || replace(?1, ' ', '%') || '%'
             ORDER BY quality_score DESC, size_mb DESC LIMIT ?2"
        };
        let mut out = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(sql) {
            let rows = if q.is_empty() {
                stmt.query_map(params![limit], map)
                    .map(|x| x.filter_map(|r| r.ok()).collect::<Vec<_>>())
            } else {
                let pat = format!("%{q}%");
                stmt.query_map(params![pat, limit], map)
                    .map(|x| x.filter_map(|r| r.ok()).collect::<Vec<_>>())
            };
            if let Ok(v) = rows {
                out = v;
            }
        }
        out
    }

    pub fn magnet_by_key(&self, key: &str) -> Option<MagnetHit> {
        self.conn
            .query_row(
                "SELECT key,url,movie_id,movie_code,movie_title,name,size_mb,tags,quality_score,quality_summary,date FROM magnets WHERE key = ?1",
                params![key],
                |r| {
                    Ok(MagnetHit {
                        key: r.get(0)?,
                        url: r.get(1)?,
                        movie_id: r.get(2)?,
                        movie_code: r.get(3)?,
                        movie_title: r.get(4)?,
                        name: r.get(5)?,
                        size_mb: r.get(6)?,
                        tags: r.get(7)?,
                        quality_score: r.get::<_, i64>(8)? as i32,
                        quality_summary: r.get(9)?,
                        date: r.get(10)?,
                    })
                },
            )
            .optional()
            .ok()
            .flatten()
    }

    // ---------------------------------------------------------------- downloads

    pub fn upsert_download(&self, rec: &DownloadRecord) -> Result<(), String> {
        if rec.hash.is_empty() {
            return Ok(());
        }
        let now = now_ts();
        let added = if rec.added_at > 0 { rec.added_at } else { now };
        let updated = if rec.updated_at > 0 {
            rec.updated_at
        } else {
            now
        };
        // 刚发送的占位记录可能晚于轮询结果到达。只补充元数据，不能倒退真实状态。
        let placeholder = rec.status == "queued"
            && rec.progress == 0.0
            && rec.gid.is_empty()
            && rec.save_path.is_empty()
            && rec.content_path.is_empty()
            && rec.size_bytes == 0;
        self.conn
            .execute(
                r#"INSERT INTO downloads (hash, gid, url, name, movie_code, movie_title, client, status, progress, save_path,
                        content_path, size_bytes, added_at, updated_at, post_processed, error, preview_path)
                   VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)
                   ON CONFLICT(hash) DO UPDATE SET
                     gid = CASE WHEN excluded.gid <> '' THEN excluded.gid ELSE downloads.gid END,
                     url = CASE WHEN excluded.url <> '' THEN excluded.url ELSE downloads.url END,
                     name = CASE WHEN excluded.name <> '' THEN excluded.name ELSE downloads.name END,
                     movie_code = CASE WHEN excluded.movie_code <> '' THEN excluded.movie_code ELSE downloads.movie_code END,
                     movie_title = CASE WHEN excluded.movie_title <> '' THEN excluded.movie_title ELSE downloads.movie_title END,
                     client = CASE WHEN excluded.client <> '' THEN excluded.client ELSE downloads.client END,
                     status = CASE WHEN ?18 OR excluded.status = '' THEN downloads.status ELSE excluded.status END,
                     progress = CASE WHEN ?18 THEN downloads.progress ELSE excluded.progress END,
                     save_path = CASE WHEN excluded.save_path <> '' THEN excluded.save_path ELSE downloads.save_path END,
                     content_path = CASE WHEN excluded.content_path <> '' THEN excluded.content_path ELSE downloads.content_path END,
                     size_bytes = CASE WHEN excluded.size_bytes > 0 THEN excluded.size_bytes ELSE downloads.size_bytes END,
                     updated_at = excluded.updated_at,
                     post_processed = CASE WHEN ?18 THEN downloads.post_processed ELSE excluded.post_processed END,
                     error = CASE WHEN ?18 THEN downloads.error ELSE excluded.error END,
                     preview_path = CASE WHEN excluded.preview_path <> '' THEN excluded.preview_path ELSE downloads.preview_path END"#,
                params![
                    rec.hash,
                    rec.gid,
                    rec.url,
                    rec.name,
                    rec.movie_code,
                    rec.movie_title,
                    rec.client,
                    rec.status,
                    rec.progress,
                    rec.save_path,
                    rec.content_path,
                    rec.size_bytes as i64,
                    added,
                    updated,
                    rec.post_processed as i32,
                    rec.error,
                    rec.preview_path,
                    placeholder
                ],
            )
            .map_err(|e| format!("写入下载记录失败：{e}"))?;
        Ok(())
    }

    fn row_to_download(r: &rusqlite::Row<'_>) -> rusqlite::Result<DownloadRecord> {
        Ok(DownloadRecord {
            hash: r.get("hash")?,
            gid: r.get("gid")?,
            url: r.get("url")?,
            name: r.get("name")?,
            movie_code: r.get("movie_code")?,
            movie_title: r.get("movie_title")?,
            client: r.get("client")?,
            status: r.get("status")?,
            progress: r.get("progress")?,
            save_path: r.get("save_path")?,
            content_path: r.get("content_path")?,
            size_bytes: r.get::<_, i64>("size_bytes")? as u64,
            added_at: r.get("added_at")?,
            updated_at: r.get("updated_at")?,
            post_processed: r.get::<_, i64>("post_processed")? != 0,
            error: r.get("error")?,
            preview_path: r.get("preview_path")?,
        })
    }

    pub fn all_downloads(&self) -> Vec<DownloadRecord> {
        let mut out = Vec::new();
        if let Ok(mut stmt) = self
            .conn
            .prepare("SELECT * FROM downloads ORDER BY added_at DESC, updated_at DESC")
        {
            if let Ok(rows) = stmt.query_map([], Self::row_to_download) {
                out = rows.filter_map(|r| r.ok()).collect();
            }
        }
        out
    }

    pub fn download_by_hash(&self, hash: &str) -> Option<DownloadRecord> {
        self.conn
            .query_row(
                "SELECT * FROM downloads WHERE hash = ?1",
                params![hash],
                Self::row_to_download,
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn record_watched(&self, m: &MovieSummary, synced_cloud: bool) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO watched_history (movie_id, code, title, cover_url, watched_at, synced_cloud)
                 VALUES (?1,?2,?3,?4,?5,?6)
                 ON CONFLICT(movie_id) DO UPDATE SET watched_at = excluded.watched_at,
                   synced_cloud = MAX(watched_history.synced_cloud, excluded.synced_cloud)",
                params![m.id, m.code, m.title, m.cover_url, now_ts(), synced_cloud as i32],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn watched_count_total(&self) -> usize {
        self.conn
            .query_row("SELECT COUNT(*) FROM watched_history", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap_or(0) as usize
    }

    pub fn watched_list(&self, limit: usize) -> Vec<MovieSummary> {
        let mut out = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(
            "SELECT m.* FROM movies m INNER JOIN watched_history w ON w.movie_id = m.id ORDER BY w.watched_at DESC LIMIT ?1",
        ) {
            if let Ok(rows) = stmt.query_map(params![limit as i64], Self::row_to_summary) {
                out = rows.filter_map(|r| r.ok()).collect();
            }
        }
        out
    }

    pub fn remove_download(&self, hash: &str) {
        let _ = self
            .conn
            .execute("DELETE FROM downloads WHERE hash = ?1", params![hash]);
    }

    /// 只信任下载器确认的完成状态，校验中和错误状态不算已下载。
    pub fn downloaded_keys(&self) -> HashSet<String> {
        let mut set = HashSet::new();
        if let Ok(mut stmt) = self
            .conn
            .prepare(&format!("SELECT hash FROM downloads WHERE {DONE_SQL}"))
        {
            if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
                for k in rows.flatten() {
                    set.insert(k);
                }
            }
        }
        set
    }

    /// 清空本地索引（影片 / 磁力 / 短评），保留下载记录与订阅。
    pub fn clear_index(&self) -> Result<(), String> {
        self.conn
            .execute_batch("DELETE FROM movies; DELETE FROM magnets; DELETE FROM reviews;")
            .map_err(|e| e.to_string())?;
        if self.fts {
            let _ = self.conn.execute("DELETE FROM movies_fts", []);
        }
        if self.magnets_fts {
            let _ = self.conn.execute("DELETE FROM magnets_fts", []);
        }
        Ok(())
    }

    // ---------------------------------------------------------- 预览 / 统计 / 备份

    pub fn upsert_preview(&self, code: &str, title: &str, path: &str) -> Result<(), String> {
        if code.trim().is_empty() || path.trim().is_empty() {
            return Ok(());
        }
        let now = now_ts();
        self.conn
            .execute(
                r#"INSERT INTO previews (code, title, path, updated_at) VALUES (?1,?2,?3,?4)
                   ON CONFLICT(code) DO UPDATE SET title=excluded.title, path=excluded.path, updated_at=excluded.updated_at"#,
                params![code, title, path, now],
            )
            .map_err(|e| format!("写入预览记录失败：{e}"))?;
        Ok(())
    }

    pub fn preview_for_code(&self, code: &str) -> Option<String> {
        self.conn
            .query_row(
                "SELECT path FROM previews WHERE UPPER(code) = UPPER(?1)",
                params![code],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
            .filter(|p| Path::new(p).exists())
    }

    pub fn summary_stats(&self) -> IndexSummaryStats {
        let mut s = IndexSummaryStats::default();
        if let Ok(mut stmt) = self.conn.prepare("SELECT tags FROM movies") {
            let mut tag_count: std::collections::HashMap<String, usize> =
                std::collections::HashMap::new();
            if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
                for t in rows.flatten() {
                    for tag in t.split(',').filter(|x| !x.trim().is_empty()) {
                        *tag_count.entry(tag.trim().to_string()).or_insert(0) += 1;
                    }
                }
            }
            let mut v: Vec<NamedStat> = tag_count
                .into_iter()
                .map(|(name, count)| NamedStat { name, count })
                .collect();
            v.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
            v.truncate(16);
            s.top_tags = v;
        }
        if let Ok(mut stmt) = self
            .conn
            .prepare("SELECT substr(release_date, 1, 4) AS y, COUNT(*) FROM movies WHERE length(release_date) >= 4 GROUP BY y ORDER BY y DESC")
        {
            if let Ok(rows) = stmt.query_map([], |r| Ok(NamedStat { name: r.get(0)?, count: r.get::<_, i64>(1)? as usize })) {
                s.by_year = rows.filter_map(|r| r.ok()).filter(|n| !n.name.is_empty()).collect();
            }
        }
        for (label, cond) in [
            ("4.5+ 高分", "score >= 4.5"),
            ("4.0–4.5", "score >= 4.0 AND score < 4.5"),
            ("3.5–4.0", "score >= 3.5 AND score < 4.0"),
            ("< 3.5", "score < 3.5"),
            ("暂无评分", "score IS NULL OR score = 0"),
        ] {
            let c: i64 = self
                .conn
                .query_row(
                    &format!("SELECT COUNT(*) FROM movies WHERE {cond}"),
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            s.score_buckets.push(NamedStat {
                name: label.into(),
                count: c as usize,
            });
        }
        let (sum, n): (f64, f64) = self
            .conn
            .query_row("SELECT COALESCE(SUM(magnets_count), 0), COUNT(*) FROM movies WHERE magnets_count > 0", [], |r| {
                Ok((r.get::<_, f64>(0)?, r.get::<_, f64>(1)?))
            })
            .unwrap_or((0.0, 0.0));
        s.avg_magnets = if n > 0.0 { (sum / n) as f32 } else { 0.0 };
        let (total, done): (i64, i64) = self
            .conn
            .query_row(
                &format!("SELECT COUNT(*), COUNT(*) FILTER (WHERE {DONE_SQL}) FROM downloads"),
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap_or((0, 0));
        s.downloaded_total = total as usize;
        s.downloaded_done = done.max(0) as usize;
        s
    }

    /// 导出影片 / 磁力为 CSV（UTF-8 BOM，Excel 可直接打开）。
    pub fn export_csv(&self, magnets: bool) -> Result<String, String> {
        let mut out = String::from("\u{feff}");
        let esc = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
        if !magnets {
            out.push_str("番号,标题,原文标题,发行日期,评分,标签,磁链数,路径\r\n");
            if let Ok(mut stmt) = self.conn.prepare("SELECT code,title,origin_title,release_date,score_text,tags,magnets_count,path FROM movies ORDER BY updated_at DESC") {
                if let Ok(rows) = stmt.query_map([], |r| {
                    Ok(format!(
                        "{},{},{},{},{},{},{},{}\r\n",
                        esc(&r.get::<_, String>(0)?),
                        esc(&r.get::<_, String>(1)?),
                        esc(&r.get::<_, String>(2)?),
                        esc(&r.get::<_, String>(3)?),
                        esc(&r.get::<_, String>(4)?),
                        esc(&r.get::<_, String>(5)?),
                        r.get::<_, i64>(6)?,
                        esc(&r.get::<_, String>(7)?)
                    ))
                }) {
                    for row in rows.flatten() {
                        out.push_str(&row);
                    }
                }
            }
        } else {
            out.push_str("番号,磁力名称,大小MB,质量分,质量摘要,标签,磁力链接\r\n");
            if let Ok(mut stmt) = self.conn.prepare("SELECT movie_code,name,size_mb,quality_score,quality_summary,tags,url FROM magnets ORDER BY quality_score DESC") {
                if let Ok(rows) = stmt.query_map([], |r| {
                    Ok(format!(
                        "{},{},{},{},{},{},{}\r\n",
                        esc(&r.get::<_, String>(0)?),
                        esc(&r.get::<_, String>(1)?),
                        r.get::<_, f64>(2)?,
                        r.get::<_, i64>(3)?,
                        esc(&r.get::<_, String>(4)?),
                        esc(&r.get::<_, String>(5)?),
                        esc(&r.get::<_, String>(6)?)
                    ))
                }) {
                    for row in rows.flatten() {
                        out.push_str(&row);
                    }
                }
            }
        }
        Ok(out)
    }

    /// 导出 JSON 备份（影片 + 磁力 + 下载记录 + 预览记录）。
    pub fn export_json_backup(&self) -> Result<serde_json::Value, String> {
        let movies = self.recent_movies(usize::MAX.min(50000));
        let hits = self.search_magnets("", usize::MAX.min(100000));
        let downloads = self.all_downloads();
        Ok(serde_json::json!({
            "version": 1,
            "exported_at": now_ts(),
            "movies": movies,
            "magnets": hits.iter().map(|h| serde_json::json!({
                "key": h.key, "url": h.url, "movie_id": h.movie_id, "movie_code": h.movie_code,
                "movie_title": h.movie_title, "name": h.name, "size_mb": h.size_mb, "tags": h.tags,
            })).collect::<Vec<_>>(),
            "downloads": downloads.iter().map(|d| serde_json::json!({
                "hash": d.hash, "gid": d.gid, "url": d.url, "name": d.name, "movie_code": d.movie_code,
                "movie_title": d.movie_title, "client": d.client, "status": d.status, "progress": d.progress,
                "save_path": d.save_path, "content_path": d.content_path, "size_bytes": d.size_bytes,
                "post_processed": d.post_processed, "preview_path": d.preview_path,
            })).collect::<Vec<_>>(),
        }))
    }

    /// 从 JSON 备份恢复（合并写入，不清空现有数据）。
    pub fn import_json_backup(&self, v: &serde_json::Value) -> Result<(usize, usize), String> {
        let mut movies_n = 0;
        let mut magnets_n = 0;
        if let Some(arr) = v.get("movies").and_then(|x| x.as_array()) {
            for item in arr {
                if let Ok(m) = serde_json::from_value::<MovieSummary>(item.clone()) {
                    if self.upsert_movie(&m, "import").is_ok() {
                        movies_n += 1;
                    }
                }
            }
        }
        if let Some(arr) = v.get("magnets").and_then(|x| x.as_array()) {
            let now = now_ts();
            for item in arr {
                let url = item.get("url").and_then(|x| x.as_str()).unwrap_or("");
                if url.is_empty() {
                    continue;
                }
                let size_mb = item.get("size_mb").and_then(|x| x.as_f64()).unwrap_or(0.0);
                let m = MagnetItem {
                    url: url.to_string(),
                    name: item
                        .get("name")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string(),
                    meta: String::new(),
                    date: String::new(),
                    tags: item
                        .get("tags")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .split(',')
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .collect(),
                    size_mb,
                    files: 0,
                };
                let q = quality::score_magnet(&m);
                let key = quality::magnet_key(url);
                if self
                    .conn
                    .execute(
                        r#"INSERT INTO magnets (key,url,movie_id,movie_code,movie_title,name,meta,date,tags,size_mb,files,quality_score,quality_summary,added_at)
                           VALUES (?1,?2,?3,?4,?5,?6,'','',?7,?8,0,?9,?10,?11)
                           ON CONFLICT(key) DO NOTHING"#,
                        params![
                            key,
                            m.url,
                            item.get("movie_id").and_then(|x| x.as_str()).unwrap_or(""),
                            item.get("movie_code").and_then(|x| x.as_str()).unwrap_or(""),
                            item.get("movie_title").and_then(|x| x.as_str()).unwrap_or(""),
                            m.name,
                            m.tags.join(","),
                            m.size_mb,
                            q.score,
                            q.summary(),
                            now
                        ],
                    )
                    .is_ok()
                {
                    self.sync_magnets_fts(&key);
                    magnets_n += 1;
                }
            }
        }
        if let Some(arr) = v.get("downloads").and_then(|x| x.as_array()) {
            for item in arr {
                let hash = item
                    .get("hash")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                if hash.is_empty() {
                    continue;
                }
                let _ = self.upsert_download(&DownloadRecord {
                    hash,
                    gid: item
                        .get("gid")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .into(),
                    url: item
                        .get("url")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .into(),
                    name: item
                        .get("name")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .into(),
                    movie_code: item
                        .get("movie_code")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .into(),
                    movie_title: item
                        .get("movie_title")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .into(),
                    client: item
                        .get("client")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .into(),
                    status: item
                        .get("status")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .into(),
                    progress: item.get("progress").and_then(|x| x.as_f64()).unwrap_or(0.0),
                    save_path: item
                        .get("save_path")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .into(),
                    content_path: item
                        .get("content_path")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .into(),
                    size_bytes: item.get("size_bytes").and_then(|x| x.as_u64()).unwrap_or(0),
                    added_at: 0,
                    updated_at: 0,
                    post_processed: item
                        .get("post_processed")
                        .and_then(|x| x.as_bool())
                        .unwrap_or(false),
                    error: String::new(),
                    preview_path: item
                        .get("preview_path")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .into(),
                });
            }
        }
        Ok((movies_n, magnets_n))
    }

    /// SQLite 在线备份（VACUUM INTO，安全且原子）到指定文件。
    pub fn backup_db_to(&self, dest: &Path) -> Result<(), String> {
        let p = dest.to_string_lossy().replace('\'', "''");
        self.conn
            .execute_batch(&format!("VACUUM INTO '{p}';"))
            .map_err(|e| format!("备份数据库失败：{e}"))
    }

    /// 查询按磁力名称匹配到的影片 code 集合（订阅自动下载避免重复下发同一影片用）。
    pub fn downloaded_movie_codes(&self) -> HashSet<String> {
        let mut set = HashSet::new();
        if let Ok(mut stmt) = self
            .conn
            .prepare("SELECT movie_code FROM downloads WHERE movie_code <> '' AND (progress > 0 OR status IN ('downloading','completed'))")
        {
            if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
                for c in rows.flatten() {
                    set.insert(c.to_uppercase());
                }
            }
        }
        set
    }

    pub fn record_auto_download(
        &self,
        movie_id: &str,
        code: &str,
        sub_id: &str,
        sub_label: &str,
        magnet_url: &str,
        status: &str,
        detail: &str,
    ) -> Result<(), String> {
        self.record_auto_download_at(
            movie_id,
            code,
            sub_id,
            sub_label,
            magnet_url,
            status,
            detail,
            now_ts(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_auto_download_at(
        &self,
        movie_id: &str,
        code: &str,
        sub_id: &str,
        sub_label: &str,
        magnet_url: &str,
        status: &str,
        detail: &str,
        ts: i64,
    ) -> Result<(), String> {
        self.record_auto_download_retry(
            movie_id, code, sub_id, sub_label, magnet_url, status, detail, ts, 1, 0,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_auto_download_retry(
        &self,
        movie_id: &str,
        code: &str,
        sub_id: &str,
        sub_label: &str,
        magnet_url: &str,
        status: &str,
        detail: &str,
        ts: i64,
        attempts: u32,
        next_retry_at: i64,
    ) -> Result<(), String> {
        self.conn
            .execute(
                r#"INSERT INTO auto_downloads (movie_id, code, sub_id, sub_label, magnet_url, status, detail, ts, attempts, next_retry_at)
                   VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
                   ON CONFLICT(movie_id, sub_id) DO UPDATE SET
                     status = excluded.status, detail = excluded.detail, ts = excluded.ts,
                     attempts = excluded.attempts, next_retry_at = excluded.next_retry_at,
                     magnet_url = CASE WHEN excluded.magnet_url <> '' THEN excluded.magnet_url ELSE auto_downloads.magnet_url END,
                     detail = CASE WHEN excluded.detail = '' THEN auto_downloads.detail ELSE excluded.detail END"#,
                params![movie_id, code, sub_id, sub_label, magnet_url, status, detail, ts, attempts as i64, next_retry_at],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn due_auto_retry_tasks(&self, now_ts: i64) -> Vec<(String, String, String, String)> {
        let mut out = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(
            "SELECT a.sub_id, a.movie_id, a.code, COALESCE(m.title, a.code)
             FROM auto_downloads a LEFT JOIN movies m ON m.id = a.movie_id
             WHERE a.status = 'retry_wait' AND a.next_retry_at > 0 AND a.next_retry_at <= ?1
             LIMIT 10",
        ) {
            if let Ok(rows) = stmt.query_map(params![now_ts], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            }) {
                out = rows.filter_map(|r| r.ok()).collect();
            }
        }
        out
    }

    pub fn auto_download_attempts(&self, movie_id: &str, sub_id: &str) -> (u32, i64) {
        self.conn
            .query_row(
                "SELECT attempts, next_retry_at FROM auto_downloads WHERE movie_id = ?1 AND sub_id = ?2",
                params![movie_id, sub_id],
                |r| Ok((r.get::<_, i64>(0)? as u32, r.get::<_, i64>(1)?)),
            )
            .optional()
            .ok()
            .flatten()
            .unwrap_or((0, 0))
    }

    pub fn auto_download_count_since(&self, since_ts: i64) -> usize {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM auto_downloads WHERE status = 'sent' AND ts >= ?1",
                params![since_ts],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0) as usize
    }

    pub fn auto_download_already_sent(&self, movie_id: &str) -> bool {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM auto_downloads WHERE movie_id = ?1 AND status = 'sent'",
                params![movie_id],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
            > 0
    }

    pub fn recent_auto_downloads(&self, limit: usize) -> Vec<crate::autodl::AutoDownloadLogItem> {
        let mut out = Vec::new();
        if let Ok(mut stmt) = self
            .conn
            .prepare("SELECT ts, sub_label, code, movie_id, status, detail FROM auto_downloads ORDER BY ts DESC LIMIT ?1")
        {
            if let Ok(rows) = stmt.query_map(params![limit as i64], |r| {
                Ok(crate::autodl::AutoDownloadLogItem {
                    ts: r.get(0)?,
                    sub_label: r.get(1)?,
                    code: r.get(2)?,
                    movie_id: r.get(3)?,
                    status: r.get(4)?,
                    detail: r.get(5)?,
                })
            }) {
                out = rows.filter_map(|r| r.ok()).collect();
            }
        }
        out
    }
}

const DONE_SQL: &str =
    "status IN ('completed','seeding','uploading','pausedUP','stalledUP','forcedUP','complete')";

/// 供下载记录使用：判断是否完成状态码。
pub fn is_done_status(status: &str) -> bool {
    matches!(
        status,
        "completed" | "seeding" | "uploading" | "pausedUP" | "stalledUP" | "forcedUP" | "complete"
    )
}

pub fn is_active_status(status: &str) -> bool {
    matches!(
        status,
        "downloading"
            | "stalledDL"
            | "metaDL"
            | "forcedDL"
            | "queuedDL"
            | "checkingDL"
            | "allocating"
            | "active"
            | "waiting"
            | "pausedDL"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{LinkItem, MagnetItem};

    fn mv(id: &str, code: &str, title: &str) -> MovieSummary {
        MovieSummary {
            id: id.into(),
            path: format!("https://javdb.com/v/{id}"),
            code: code.into(),
            title: title.into(),
            tags: vec!["中字".into(), "剧情".into()],
            has_magnet: true,
            magnets_count: 2,
            ..Default::default()
        }
    }

    #[test]
    fn upsert_and_search_cjk() {
        let idx = LocalIndex::open_in_memory().unwrap();
        let items = vec![
            mv("a1", "ABP-123", "超级可爱的女仆 中文字幕"),
            mv("b2", "SSIS-999", "温泉旅行 特辑"),
        ];
        assert_eq!(idx.upsert_movies(&items, "test").unwrap(), 2);
        assert_eq!(idx.movie_count(), 2);
        assert!(idx.fts_available(), "bundled SQLite 应启用 FTS5");
        let r = idx.search_movies("女仆", 10);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].id, "a1");
        let r = idx.search_movies("ABP-123", 10);
        assert_eq!(r.len(), 1);
        // 少于 3 字符回退 LIKE
        let r = idx.search_movies("温", 10);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].id, "b2");
        // 更新不丢字段
        let mut upd = mv("a1", "ABP-123", "");
        upd.origin_title = "English title".into();
        idx.upsert_movie(&upd, "test").unwrap();
        let got = idx.find_movie_by_id("a1").unwrap();
        assert_eq!(got.title, "超级可爱的女仆 中文字幕");
        assert_eq!(got.origin_title, "English title");
        assert_eq!(idx.search_movies("English", 10).len(), 1);
    }

    #[test]
    fn detail_magnets_scored() {
        let idx = LocalIndex::open_in_memory().unwrap();
        let d = MovieDetail {
            id: "a1".into(),
            url: "https://javdb.com/v/a1".into(),
            code: "ABP-123".into(),
            title: "测试".into(),
            magnets: vec![
                MagnetItem {
                    url: "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567".into(),
                    name: "ABP-123 1080p 中字.mp4".into(),
                    size_mb: 1500.0,
                    tags: vec!["高清".into(), "中字".into()],
                    ..Default::default()
                },
                MagnetItem {
                    url: "magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
                    name: "ABP-123.mp4".into(),
                    size_mb: 100.0,
                    ..Default::default()
                },
            ],
            tags: vec![LinkItem {
                name: "剧情".into(),
                url: "/tags/1".into(),
            }],
            ..Default::default()
        };
        assert_eq!(idx.upsert_detail(&d).unwrap(), 2);
        assert_eq!(idx.magnet_count(), 2);
        let hits = idx.search_magnets("1080p", 10);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].quality_score > 40);
        let hits = idx.search_magnets("ABP-123", 10);
        assert_eq!(hits.len(), 2);
        assert!(hits[0].quality_score >= hits[1].quality_score);
        let all = idx.stats();
        assert_eq!(all.movies, 1);
        assert_eq!(all.magnets, 2);
    }

    #[test]
    fn downloads_marking() {
        let idx = LocalIndex::open_in_memory().unwrap();
        let rec = DownloadRecord {
            hash: "0123456789abcdef0123456789abcdef01234567".into(),
            gid: String::new(),
            url: "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567".into(),
            name: "ABP-123.mp4".into(),
            client: "qbittorrent".into(),
            status: "downloading".into(),
            progress: 0.4,
            ..Default::default()
        };
        idx.upsert_download(&rec).unwrap();
        assert!(idx.downloaded_keys().is_empty());
        let mut done = rec.clone();
        done.progress = 1.0;
        done.status = "completed".into();
        done.post_processed = true;
        idx.upsert_download(&done).unwrap();
        assert!(idx.downloaded_keys().contains(&rec.hash));
        assert_eq!(idx.all_downloads().len(), 1);
        assert!(idx.download_by_hash(&rec.hash).unwrap().post_processed);
        idx.remove_download(&rec.hash);
        assert!(idx.all_downloads().is_empty());
    }
}
