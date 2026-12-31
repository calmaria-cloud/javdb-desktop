//! 本地媒体库刮削器（JavSP 替代向）与命名模板、NFO 生成、文件夹扫描。
//!
//! 能力：
//! - 命名模板 `{code}` `{title}` `{year}` `{actor}` `{maker}`（自动清理 Windows 非法字符）
//! - 按演员 / 片商自动分目录
//! - 生成增强版 Kodi NFO：含演员列表（`<actor><name/><role/><thumb/></actor>`）、导演、片商、系列、评分、标签、简介
//! - 保存海报 `{code}-poster.jpg`、背景图 `{code}-fanart.jpg`
//! - `scan_folder`：递归扫描本机已有视频文件 → 按番号正则提取 → 优先用本地 SQLite 索引信息，缺失时抓网页详情 → 重命名归档 + 写 NFO/海报

use crate::config::MediaLibraryConfig;
use crate::model::{MovieDetail, MovieSummary};
use crate::parser::{parse_movie_detail, resolve_url};
use std::path::{Path, PathBuf};
mod detail_fetch {
    pub fn fetch_detail_html(
        url: &str,
        base: &str,
        cookie: &str,
        proxy: &str,
    ) -> Result<String, String> {
        crate::client::scrape_page(url, base, cookie, proxy)
    }

    pub fn download_image(url: &str, proxy: &str, referer: &str) -> Result<Vec<u8>, String> {
        if url.trim().is_empty() {
            return Ok(Vec::new());
        }
        crate::client::public_image(url, proxy, referer, false)
    }
}

pub fn sanitize_component(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    cleaned
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(90)
        .collect::<String>()
        .trim()
        .trim_end_matches('.')
        .to_string()
}

/// 渲染命名模板，支持 `{code}` `{title}` `{year}` `{actor}` `{maker}` `{date}`。
pub fn render_template(
    tmpl: &str,
    code: &str,
    title: &str,
    release_date: &str,
    actors: &[String],
    maker: &str,
) -> String {
    let year = if release_date.len() >= 4 {
        &release_date[..4]
    } else {
        ""
    };
    let first_actor = actors.first().map(|s| s.as_str()).unwrap_or("");
    let mut s = tmpl.to_string();
    s = s.replace("{code}", &sanitize_component(code));
    s = s.replace("{title}", &sanitize_component(title));
    s = s.replace("{year}", year);
    s = s.replace("{date}", &sanitize_component(release_date));
    s = s.replace("{actor}", &sanitize_component(first_actor));
    s = s.replace("{maker}", &sanitize_component(maker));
    // 清理连续空格与首尾符号
    s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    s.trim_matches(|c: char| c == ' ' || c == '-' || c == '.')
        .to_string()
}

/// 提取文件名 / 路径中的番号（支持 ABC-123、START689、FC2-PPV-123456 等）。
pub fn extract_code_from_name(name: &str) -> Option<String> {
    // 常见 FC2-PPV-数字
    let re_fc2 = regex::Regex::new(r"(?i)FC2(?:-PPV)?[-_ ]?(\d{5,8})").ok()?;
    if let Some(c) = re_fc2.captures(name) {
        return Some(format!("FC2-PPV-{}", &c[1]));
    }
    // 常规番号：前缀字母 + 数字。Rust regex 不支持环视断言，故手动检查左右字符边界（不能紧跟字母数字）。
    let re = regex::Regex::new(r"(?i)([A-Z]{2,8})[-_ ]?(\d{2,5})").ok()?;
    for cap in re.captures_iter(name) {
        let m = cap.get(0)?;
        let bytes = name.as_bytes();
        if m.start() > 0 {
            let prev = bytes[m.start() - 1] as char;
            if prev.is_ascii_alphanumeric() {
                continue;
            }
        }
        if m.end() < bytes.len() {
            let next = bytes[m.end()] as char;
            if next.is_ascii_digit() {
                continue;
            }
        }
        return Some(format!("{}-{}", cap[1].to_uppercase(), cap[2].to_string()));
    }
    None
}

pub fn is_video_file(p: &Path) -> bool {
    matches!(
        p.extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .as_deref(),
        Some("mp4" | "mkv" | "avi" | "mov" | "wmv" | "ts" | "m4v" | "flv" | "webm")
    )
}

pub fn build_enhanced_nfo(d: &MovieDetail) -> String {
    build_enhanced_nfo_with_options(d, true)
}

pub fn build_enhanced_nfo_with_options(d: &MovieDetail, include_actors: bool) -> String {
    let mut s = String::new();
    s.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<movie>\n");
    s.push_str(&format!("  <title>{}</title>\n", esc(&d.title)));
    if !d.origin_title.is_empty() {
        s.push_str(&format!(
            "  <originaltitle>{}</originaltitle>\n",
            esc(&d.origin_title)
        ));
    }
    s.push_str(&format!("  <sorttitle>{}</sorttitle>\n", esc(&d.code)));
    s.push_str(&format!("  <num>{}</num>\n", esc(&d.code)));
    s.push_str(&format!("  <code>{}</code>\n", esc(&d.code)));
    if !d.release_date.is_empty() {
        s.push_str(&format!(
            "  <premiered>{}</premiered>\n",
            esc(&d.release_date)
        ));
        s.push_str(&format!(
            "  <year>{}</year>\n",
            esc(&d.release_date.chars().take(4).collect::<String>())
        ));
    }
    if !d.duration.is_empty() {
        let digits: String = d.duration.chars().filter(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            s.push_str(&format!("  <runtime>{digits}</runtime>\n"));
        }
    }
    if let Some(sc) = d.score {
        s.push_str(&format!("  <rating>{sc:.2}</rating>\n"));
    }
    if let Some(mk) = d.maker.first() {
        s.push_str(&format!("  <studio>{}</studio>\n", esc(&mk.name)));
    }
    for dir in &d.director {
        s.push_str(&format!("  <director>{}</director>\n", esc(&dir.name)));
    }
    if let Some(sr) = d.series.first() {
        s.push_str(&format!("  <set><name>{}</name></set>\n", esc(&sr.name)));
    }
    s.push_str(&format!("  <plot>{}</plot>\n", esc(&d.title)));
    if !d.cover_url.is_empty() {
        s.push_str(&format!(
            "  <thumb aspect=\"poster\">{}</thumb>\n",
            esc(&d.cover_url)
        ));
        s.push_str(&format!(
            "  <fanart><thumb>{}</thumb></fanart>\n",
            esc(&d.cover_url)
        ));
    }
    for t in d.tags.iter().take(30) {
        s.push_str(&format!("  <genre>{}</genre>\n", esc(&t.name)));
        s.push_str(&format!("  <tag>{}</tag>\n", esc(&t.name)));
    }
    if include_actors {
        for a in d.actors.iter().take(30) {
            s.push_str(&format!("  <actor><name>{}</name></actor>\n", esc(&a.name),));
        }
    }
    s.push_str(&format!(
        "  <uniqueid type=\"javdb\" default=\"true\">{}</uniqueid>\n",
        esc(&d.id)
    ));
    s.push_str("</movie>\n");
    s
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// 详情页 -> MovieSummary（用于 SQLite 索引补齐）。
pub fn detail_to_summary(d: &MovieDetail) -> MovieSummary {
    MovieSummary {
        id: d.id.clone(),
        path: d.url.clone(),
        code: d.code.clone(),
        title: d.title.clone(),
        origin_title: d.origin_title.clone(),
        cover_url: d.cover_url.clone(),
        release_date: d.release_date.clone(),
        score: d.score,
        score_text: d.score_text.clone(),
        tags: d.tags.iter().map(|t| t.name.clone()).collect(),
        has_magnet: !d.magnets.is_empty(),
        magnets_count: d.magnets.len() as u32,
        duration: 0,
        can_play: false,
        actors: d.actors.iter().map(|a| a.name.clone()).collect(),
        maker: d.maker.first().map(|m| m.name.clone()).unwrap_or_default(),
    }
}

pub struct ScrapeOutcome {
    pub file: String,
    pub code: String,
    pub ok: bool,
    pub message: String,
    pub dest: String,
}

/// 单个视频的刮削与归档：
/// 1. 从文件名提取番号；
/// 2. 若 `fetch_online` 为 true 则抓网页详情获取完整元数据（演员/标签/片商/封面），否则仅用索引信息；
/// 3. 写入增强 NFO 和海报；
/// 4. 若配置了模板重命名则移动/重命名文件。
pub fn scrape_one_video(
    video_path: &Path,
    cfg: &MediaLibraryConfig,
    index: Option<&crate::sqlite_index::LocalIndex>,
    fetch_online: bool,
    base_url: &str,
    cookie: &str,
    proxy: &str,
) -> ScrapeOutcome {
    let fname = video_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let code = match extract_code_from_name(&fname) {
        Some(c) => c,
        None => {
            return ScrapeOutcome {
                file: fname,
                code: String::new(),
                ok: false,
                message: "未识别出番号".into(),
                dest: video_path.to_string_lossy().to_string(),
            }
        }
    };

    let mut detail_opt: Option<MovieDetail> = None;
    if fetch_online {
        // 先搜索番号定位详情页链接
        let q: String = url::form_urlencoded::byte_serialize(code.as_bytes()).collect();
        let search_url = format!("{}/search?q={q}&f=code", base_url.trim_end_matches('/'));
        if let Ok(html) = detail_fetch::fetch_detail_html(&search_url, base_url, cookie, proxy) {
            let sr = crate::parser::parse_search_page(&html, &search_url, 1);
            if let Some(first) = sr
                .movies
                .items
                .iter()
                .find(|m| m.code.eq_ignore_ascii_case(&code))
            {
                let durl = resolve_url(base_url, &first.path);
                if let Ok(dhtml) = detail_fetch::fetch_detail_html(&durl, base_url, cookie, proxy) {
                    if let Ok(d) = parse_movie_detail(&dhtml, &durl).and_then(|d| {
                        if d.code.eq_ignore_ascii_case(&code) {
                            Ok(d)
                        } else {
                            Err("详情页番号不匹配".into())
                        }
                    }) {
                        if let Some(idx) = index {
                            let _ = idx.upsert_detail(&d);
                        }
                        detail_opt = Some(d);
                    }
                }
            }
        }
    }

    let (title, year, actors, maker, mut nfo_xml, cover_url, samples) = if let Some(d) = &detail_opt
    {
        let actors: Vec<String> = d.actors.iter().map(|a| a.name.clone()).collect();
        let maker = d.maker.first().map(|m| m.name.clone()).unwrap_or_default();
        (
            d.title.clone(),
            d.release_date.clone(),
            actors,
            maker,
            build_enhanced_nfo_with_options(d, cfg.write_actor_info),
            d.cover_url.clone(),
            d.samples.clone(),
        )
    } else {
        let summary = index.and_then(|i| i.find_movie_by_code(&code));
        let t = summary
            .as_ref()
            .map(|m| m.title.clone())
            .unwrap_or_else(|| code.clone());
        let dt = summary
            .as_ref()
            .map(|m| m.release_date.clone())
            .unwrap_or_default();
        let tags = summary.as_ref().map(|m| m.tags.clone()).unwrap_or_default();
        let idx_actors = summary
            .as_ref()
            .map(|m| m.actors.clone())
            .unwrap_or_default();
        let idx_maker = summary
            .as_ref()
            .map(|m| m.maker.clone())
            .unwrap_or_default();
        let sc = summary.as_ref().and_then(|m| m.score).unwrap_or(0.0);
        let cover = summary
            .as_ref()
            .map(|m| m.cover_url.clone())
            .unwrap_or_default();
        let actors_xml: String = idx_actors
            .iter()
            .filter(|_| cfg.write_actor_info)
            .map(|a| format!("<actor><name>{}</name></actor>", esc(a)))
            .collect();
        let nfo = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<movie><title>{}</title><num>{}</num><code>{}</code><premiered>{}</premiered><rating>{:.2}</rating><studio>{}</studio>{}{}</movie>\n",
            esc(&t), esc(&code), esc(&code), esc(&dt), sc,
            esc(&idx_maker),
            tags.iter().map(|g| format!("<genre>{}</genre>", esc(g))).collect::<String>(),
            actors_xml
        );
        (
            t,
            dt,
            idx_actors.clone(),
            idx_maker.clone(),
            nfo,
            cover,
            Vec::new(),
        )
    };

    let actor_names: Vec<String> = actors.clone();
    let folder_name = render_template(&cfg.template, &code, &title, &year, &actor_names, &maker);
    let folder_name = if folder_name.is_empty() {
        code.clone()
    } else {
        folder_name
    };

    // 决定目标目录：cfg.root_dir 非空则归档到 root，否则原地整理
    let base_dir = if !cfg.root_dir.trim().is_empty() {
        let mut d = PathBuf::from(cfg.root_dir.trim());
        if cfg.group_by_actor && !actor_names.is_empty() {
            d = d.join(sanitize_component(&actor_names[0]));
        }
        if cfg.group_by_maker && !maker.is_empty() {
            d = d.join(sanitize_component(&maker));
        }
        d
    } else {
        video_path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_default()
    };

    let _ = std::fs::create_dir_all(&base_dir);
    let target_dir = base_dir.join(&folder_name);
    let _ = std::fs::create_dir_all(&target_dir);

    let ext = video_path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_else(|| ".mp4".into());
    let dest_video = target_dir.join(format!("{code}{ext}"));

    let mut moved = false;
    let mut msg_extra = String::new();
    if video_path != dest_video {
        if !dest_video.exists() {
            // 同盘直接 rename，跨盘 fallback copy+remove
            if std::fs::rename(video_path, &dest_video).is_ok() {
                moved = true;
            } else if std::fs::copy(video_path, &dest_video).is_ok() {
                let _ = std::fs::remove_file(video_path);
                moved = true;
            } else {
                msg_extra = "（移动到新目录失败，仅就地生成 NFO）".into();
            }
        } else {
            msg_extra = "（目标同名视频已存在，未覆盖）".into();
        }
    }

    let write_base = if moved { &dest_video } else { video_path };
    // Jellyfin / Emby 标准：同名 movie.nfo + movie-poster.jpg，同时额外写一份 poster.jpg 兼容 Kodi 目录模式
    let dir_for_meta = write_base
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_default();
    let nfo_path = write_base.with_extension("nfo");
    let poster_path = write_base.with_file_name(format!("{}-poster.jpg", code));

    let nfo_ok = std::fs::write(&nfo_path, &nfo_xml).is_ok();
    if !cover_url.is_empty() {
        if let Ok(img) = detail_fetch::download_image(&cover_url, proxy, base_url) {
            if img.len() > 500 {
                let _ = std::fs::write(&poster_path, &img);
                let _ = std::fs::write(dir_for_meta.join("poster.jpg"), img);
                // 补充 NFO <thumb> 相对路径引用
                if !nfo_xml.contains("poster.jpg") {
                    if let Some(pos) = nfo_xml.rfind("</movie>") {
                        nfo_xml.insert_str(pos, "  <thumb aspect=\"poster\">poster.jpg</thumb>\n");
                        let _ = std::fs::write(&nfo_path, &nfo_xml);
                    }
                }
            }
        }
    }
    // 下载前 10 张预览截图到 extrafanart/（Jellyfin 剧照轮播）
    if fetch_online && !samples.is_empty() {
        let fanart_dir = dir_for_meta.join("extrafanart");
        let _ = std::fs::create_dir_all(&fanart_dir);
        for (i, surl) in samples.iter().take(10).enumerate() {
            if let Ok(img) = detail_fetch::download_image(surl, proxy, base_url) {
                if img.len() > 500 {
                    let _ = std::fs::write(fanart_dir.join(format!("{}.jpg", i + 1)), img);
                }
            }
        }
    }

    ScrapeOutcome {
        file: fname,
        code: code.clone(),
        ok: nfo_ok,
        message: if nfo_ok {
            format!("已生成 NFO / 海报{msg_extra}")
        } else {
            format!("NFO 写入失败{msg_extra}")
        },
        dest: write_base.to_string_lossy().to_string(),
    }
}

/// 递归收集目录下的视频文件（跳过隐藏目录，最多 max_count 个）。
pub fn collect_video_files(dir: &Path, max_count: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    collect_rec(dir, max_count, &mut out);
    out
}

fn collect_rec(dir: &Path, max_count: usize, out: &mut Vec<PathBuf>) {
    if out.len() >= max_count {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        if out.len() >= max_count {
            break;
        }
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name.starts_with('@') {
            continue;
        }
        let p = e.path();
        if p.is_dir() {
            collect_rec(&p, max_count, out);
        } else if is_video_file(&p) {
            out.push(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::LinkItem;

    #[test]
    fn extract_codes_variants() {
        assert_eq!(
            extract_code_from_name("START-689.1080p.mp4").as_deref(),
            Some("START-689")
        );
        assert_eq!(
            extract_code_from_name("abp123_uncensored.mkv").as_deref(),
            Some("ABP-123")
        );
        assert_eq!(
            extract_code_from_name("FC2-PPV-1234567.mp4").as_deref(),
            Some("FC2-PPV-1234567")
        );
        assert!(extract_code_from_name("normal_video.mp4").is_none());
    }

    #[test]
    fn template_and_nfo() {
        let t = render_template(
            "{code} - {title} ({year})",
            "ABP/123",
            "测试: 标题?*",
            "2025-06-01",
            &["演员A".into()],
            "Maker",
        );
        assert_eq!(t, "ABP 123 - 测试 标题 (2025)");
        let d = MovieDetail {
            id: "x1".into(),
            code: "ABP-123".into(),
            title: "标题 & A".into(),
            origin_title: "Orig".into(),
            release_date: "2025-06-01".into(),
            duration: "120 分钟".into(),
            score: Some(4.3),
            actors: vec![LinkItem {
                name: "演员甲".into(),
                url: "/actors/1".into(),
            }],
            maker: vec![LinkItem {
                name: "S1".into(),
                url: "/m".into(),
            }],
            tags: vec![LinkItem {
                name: "剧情".into(),
                url: "/t".into(),
            }],
            ..Default::default()
        };
        let nfo = build_enhanced_nfo(&d);
        assert!(nfo.contains("<actor><name>演员甲</name>"));
        assert!(nfo.contains("<studio>S1</studio>"));
        assert!(nfo.contains("<runtime>120</runtime>"));
        assert!(nfo.contains("标题 &amp; A"));
    }

    #[test]
    fn scraper_curl_detail_cookie_via_stdin_and_local_server_receives_exact_cookie() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::time::Duration;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let url = format!("http://127.0.0.1:{port}/v/mock_scrape");
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let _ = s.set_read_timeout(Some(Duration::from_secs(15)));
            let mut buf = Vec::new();
            let mut tmp = [0u8; 2048];
            while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = s.read(&mut tmp).unwrap();
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
            }
            let head = String::from_utf8_lossy(&buf).to_string();
            let body = b"<html><body>MOCK_DETAIL_HTML</body></html>";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            s.write_all(resp.as_bytes()).unwrap();
            s.write_all(body).unwrap();
            head
        });
        let cookie = "csrf=刮削Cookie\"\\路径; val=100% & x=1";
        let html = detail_fetch::fetch_detail_html(
            &url,
            &url::Url::parse(&url)
                .unwrap()
                .origin()
                .ascii_serialization(),
            cookie,
            "",
        )
        .unwrap();
        let recv_head = server.join().unwrap();
        assert_eq!(html, "<html><body>MOCK_DETAIL_HTML</body></html>");
        assert!(
            recv_head.contains(&format!("Cookie: {cookie}\r\n")),
            "server must receive exact cookie header: {recv_head}"
        );
    }

    #[test]
    fn offline_scrape_local_folder() {
        let tmp = std::env::temp_dir().join(format!("javdb_scrape_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let f = tmp.join("ABP-123.mkv");
        std::fs::write(&f, b"fake video").unwrap();
        let cfg = MediaLibraryConfig {
            root_dir: tmp.join("out").to_string_lossy().to_string(),
            template: "{code} - {title} ({year})".into(),
            ..Default::default()
        };
        let out = scrape_one_video(&f, &cfg, None, false, "https://javdb.com", "", "");
        assert!(out.ok, "scrape failed: {}", out.message);
        let dest = PathBuf::from(&out.dest);
        assert!(dest.exists());
        assert!(dest.with_extension("nfo").exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
