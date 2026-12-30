use crate::model::*;
use regex::Regex;
use scraper::{ElementRef, Html, Selector};
use std::collections::HashSet;
use std::sync::OnceLock;

fn cached_regex(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("valid regex"))
}

fn sel(s: &str) -> Selector {
    Selector::parse(s).expect("valid css selector")
}

pub fn clean_text(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn node_text(el: &ElementRef) -> String {
    let raw: String = el.text().collect::<Vec<_>>().concat();
    clean_text(&raw)
}

pub fn resolve_url(base: &str, raw: &str) -> String {
    let raw = raw.trim();
    if raw.is_empty() {
        return String::new();
    }
    if raw.starts_with("magnet:") || raw.starts_with("http://") || raw.starts_with("https://") {
        return raw.to_string();
    }
    if let Some(rest) = raw.strip_prefix("//") {
        return format!("https://{rest}");
    }
    if let Ok(base_url) = url::Url::parse(base) {
        // 保留非标准端口（例如本地测试或镜像端口 :8443 / :8080）
        let origin = base_url.origin().ascii_serialization();
        if raw.starts_with('/') {
            return format!("{origin}{raw}");
        }
        return base_url
            .join(raw)
            .map(|u| u.to_string())
            .unwrap_or_else(|_| format!("{origin}/{raw}"));
    }
    raw.to_string()
}

/// 优先使用延迟加载的实际图片，避免将占位图写进封面和截图缓存。
fn image_url(img: ElementRef<'_>, base: &str) -> String {
    ["data-src", "data-original", "src"]
        .into_iter()
        .filter_map(|attr| img.value().attr(attr))
        .filter(|src| !src.trim().is_empty())
        .map(|src| resolve_url(base, src))
        .find(|url| url.starts_with("https://") || url.starts_with("http://"))
        .unwrap_or_default()
}

fn parse_score(text: &str) -> Option<f32> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = cached_regex(&RE, r"([0-9]+(?:\.[0-9]+)?)\s*分");
    re.captures(text)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse::<f32>().ok())
}

fn is_cf_challenge(doc: &Html, html: &str) -> bool {
    let title = doc
        .select(&sel("title"))
        .next()
        .map(|t| node_text(&t))
        .unwrap_or_default();
    // 注意：Cloudflare 会在正常 200 页面底部注入 challenge-platform/scripts/jsd 统计脚本，
    // 绝不能把 "challenge-platform" 字符串本身当成验证页。只匹配真正的挑战页/拦截页特征。
    title.contains("Attention Required! | Cloudflare")
        || title.trim() == "Just a moment..."
        || title.trim() == "请稍候…"
        || html.contains("id=\"cf-challenge-running\"")
        || html.contains("class=\"cf-chl-form\"")
        || html.contains("name=\"cf-turnstile-response\"")
        || (html.contains("cf-error-code") && html.contains("1020"))
        || html.contains("cf-browser-verification")
}

/// 识别地域限制、Cloudflare 拦截等非内容页，返回可读提示。
pub fn detect_block_reason(html: &str, final_url: &str) -> Option<String> {
    let doc = Html::parse_document(html);
    if is_cf_challenge(&doc, html) {
        return Some(
            "触发 Cloudflare 安全验证（403/503）。请开启代理、降低访问频率，或更新 Cookie 后重试。"
                .into(),
        );
    }
    if html.contains("Due to copyright restrictions, access to this site is prohibited")
        || html.contains("本站禁止了你的網路所在國家的訪問")
    {
        return Some(
            "当前出口 IP 所在国家/地区被 JavDB 限制访问。请在「设置」中填写可用代理（如 http://127.0.0.1:7897）或非受限镜像域名。"
                .into(),
        );
    }
    if final_url.contains("/login") && !final_url.contains("/search") {
        return Some(
            "该页面需要登录。请在「设置」中填入浏览器导出的 Cookie（_jdb_session 等）后重试。"
                .into(),
        );
    }
    if final_url.contains("/pay") {
        return Some("该内容仅 VIP 会员可见，当前 Cookie 对应账号权限不足。".into());
    }
    if doc
        .select(&sel("title"))
        .next()
        .map(|t| node_text(&t))
        .unwrap_or_default()
        .contains("404")
    {
        return Some(format!(
            "页面不存在 (404)：{final_url}（当前站点域名可能已失效，请更换站点地址）"
        ));
    }
    None
}

fn parse_movie_from_item(item: &ElementRef, base_url: &str) -> Option<MovieSummary> {
    let a = item
        .select(&sel("a.box[href]"))
        .next()
        .or_else(|| item.select(&sel("a[href*='/v/']")).next())?;
    let href_raw = a.value().attr("href")?;
    if !href_raw.contains("/v/") {
        return None;
    }
    let path = href_raw.split('?').next().unwrap_or(href_raw).to_string();
    let id = path
        .trim_start_matches("/v/")
        .trim_end_matches('/')
        .to_string();
    if id.is_empty() || id.contains('/') {
        return None;
    }

    let vt = a.select(&sel(".video-title")).next();
    let code = vt
        .as_ref()
        .and_then(|v| v.select(&sel("strong")).next())
        .map(|e| node_text(&e))
        .unwrap_or_default();
    let full_title = vt
        .as_ref()
        .map(|v| node_text(v))
        .unwrap_or_else(|| a.value().attr("title").unwrap_or("").trim().to_string());
    let title = if !code.is_empty() && full_title.starts_with(&code) {
        clean_text(&full_title[code.len()..])
    } else {
        full_title
    };

    let img = a
        .select(&sel(".cover img, img"))
        .next()
        .map(|img| image_url(img, base_url))
        .unwrap_or_default();

    let score_text = a
        .select(&sel(".score"))
        .next()
        .map(|e| node_text(&e))
        .unwrap_or_default();
    let score = parse_score(&score_text);

    let release_date = a
        .select(&sel(".meta"))
        .next()
        .map(|e| node_text(&e))
        .unwrap_or_default();

    let tags: Vec<String> = a
        .select(&sel(".tags .tag, .tag"))
        .map(|e| node_text(&e))
        .filter(|s| !s.is_empty())
        .collect();
    let has_magnet = tags
        .iter()
        .any(|t| t.contains("磁") || t.contains("高清") || t.contains("中字"))
        || a.value().attr("title").unwrap_or("").contains("磁链");

    Some(MovieSummary {
        id,
        path: resolve_url(base_url, &path),
        code,
        title,
        cover_url: img,
        release_date,
        score,
        score_text,
        tags,
        has_magnet,
        magnets_count: 0,
        duration: 0,
        can_play: false,
        origin_title: String::new(),
        actors: Vec::new(),
        maker: String::new(),
    })
}

fn parse_movies_in(_doc: &Html, scope: &ElementRef, base_url: &str) -> Vec<MovieSummary> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let item_sel = sel("div.movie-list div.item, div#magnets-content div.item, div.item");
    for it in scope.select(&item_sel) {
        // 排除磁力条目与评论内嵌块
        if it.select(&sel(".magnet-name")).next().is_some() {
            continue;
        }
        if let Some(m) = parse_movie_from_item(&it, base_url) {
            if seen.insert(m.id.clone()) {
                out.push(m);
            }
        }
    }
    out
}

pub fn parse_list_page(html: &str, final_url: &str, requested_page: u32) -> ListPage {
    let doc = Html::parse_document(html);
    let base = &resolve_origin(final_url);
    let heading = doc
        .select(&sel("h1.title, h1, h2.title, .section-title"))
        .next()
        .map(|e| node_text(&e))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "影片列表".to_string());

    // 首页包含推荐区与最新列表两个区块，都纳入解析并按 ID 去重
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    let scope_sel = sel("div.movie-list, div.movie-list-container, div.container");
    let scopes: Vec<ElementRef> = doc.select(&scope_sel).collect();
    if !scopes.is_empty() {
        for sc in &scopes {
            for m in parse_movies_in(&doc, sc, base) {
                if seen.insert(m.id.clone()) {
                    items.push(m);
                }
            }
        }
    }
    if items.is_empty() {
        for it in doc.select(&sel("div.item")) {
            if it.select(&sel(".magnet-name")).next().is_some() {
                continue;
            }
            if let Some(m) = parse_movie_from_item(&it, base) {
                if seen.insert(m.id.clone()) {
                    items.push(m);
                }
            }
        }
    }

    let next_href = doc
        .select(&sel("a.pagination-next[href]"))
        .next()
        .or_else(|| doc.select(&sel("a.pagination-link[rel='next']")).next())
        .and_then(|e| e.value().attr("href"))
        .map(|h| resolve_url(final_url, h));

    let prev_href = if requested_page > 1 {
        doc.select(&sel("a.pagination-previous[href]"))
            .next()
            .and_then(|e| e.value().attr("href"))
            .map(|h| resolve_url(final_url, h))
            .or_else(|| Some(adjust_page_param(final_url, requested_page - 1)))
    } else {
        None
    };

    ListPage {
        heading,
        page: requested_page,
        next_href,
        prev_href,
        items,
    }
}

fn resolve_origin(u: &str) -> String {
    if let Ok(parsed) = url::Url::parse(u) {
        parsed.origin().ascii_serialization()
    } else {
        "https://javdb.com".to_string()
    }
}

pub fn adjust_page_param(current_url: &str, page: u32) -> String {
    if let Ok(mut u) = url::Url::parse(current_url) {
        let mut pairs: Vec<(String, String)> = u
            .query_pairs()
            .into_owned()
            .filter(|(k, _)| k != "page")
            .collect();
        if page > 1 {
            pairs.push(("page".into(), page.to_string()));
        }
        u.query_pairs_mut().clear().extend_pairs(pairs);
        return u.to_string();
    }
    if page <= 1 {
        current_url.to_string()
    } else {
        format!(
            "{current_url}{}page={page}",
            if current_url.contains('?') { '&' } else { '?' }
        )
    }
}

fn panel_value_blocks(doc: &Html) -> Vec<(String, ElementRef<'_>)> {
    let mut out = Vec::new();
    let nav_sel = sel("nav.movie-panel-info, .movie-panel-info");
    let navs = doc.select(&nav_sel);
    for nav in navs {
        for block in nav.select(&sel("div.panel-block")) {
            if let Some(st) = block.select(&sel("strong")).next() {
                let label = clean_text(&st.text().collect::<Vec<_>>().join(""));
                let label = label.trim_end_matches([':', '：']).to_string();
                out.push((label, block));
            }
        }
    }
    out
}

fn value_text(block: &ElementRef) -> String {
    if let Some(v) = block.select(&sel("span.value")).next() {
        return node_text(&v);
    }
    let full = node_text(block);
    if let Some(st) = block.select(&sel("strong")).next() {
        let label = node_text(&st);
        return clean_text(full.strip_prefix(&label).unwrap_or(&full));
    }
    full
}

fn links_in(block: &ElementRef, origin: &str) -> Vec<LinkItem> {
    block
        .select(&sel("a[href]"))
        .map(|a| LinkItem {
            name: node_text(&a),
            url: resolve_url(origin, a.value().attr("href").unwrap_or("")),
        })
        .filter(|l| !l.name.is_empty())
        .collect()
}

pub fn parse_movie_detail(html: &str, final_url: &str) -> Result<MovieDetail, String> {
    if let Some(msg) = detect_block_reason(html, final_url) {
        return Err(msg);
    }
    let doc = Html::parse_document(html);
    let origin = resolve_origin(final_url);
    let media_base = doc
        .select(&sel("base[href]"))
        .next()
        .and_then(|e| e.value().attr("href"))
        .filter(|base| !base.trim().is_empty())
        .unwrap_or(final_url);
    let detail_sel = sel("div.video-detail");
    let root = doc
        .select(&detail_sel)
        .next()
        .unwrap_or_else(|| doc.root_element());

    let code_from_data = {
        static RE: OnceLock<Regex> = OnceLock::new();
        let re = cached_regex(&RE, r#"data-clipboard-text="([^"]+)""#);
        doc.select(&sel(".copy-to-clipboard[data-clipboard-text]"))
            .next()
            .and_then(|e| e.value().attr("data-clipboard-text"))
            .map(|s| s.to_string())
            .or_else(|| {
                let _ = &re;
                None
            })
    };

    let mut detail = MovieDetail {
        id: url::Url::parse(final_url)
            .ok()
            .map(|u| {
                u.path()
                    .trim_start_matches("/v/")
                    .trim_end_matches('/')
                    .to_string()
            })
            .unwrap_or_default(),
        url: final_url.to_string(),
        ..Default::default()
    };

    if let Some(h2) = root.select(&sel("h2.title, h2")).next() {
        let full = node_text(&h2);
        let strongs: Vec<String> = h2
            .select(&sel("strong"))
            .map(|s| node_text(&s))
            .filter(|s| !s.is_empty())
            .collect();
        if strongs.len() >= 2 {
            detail.code = strongs[0].clone();
            detail.title = strongs[1..].join(" ");
        } else {
            detail.code = code_from_data.clone().unwrap_or_default();
            detail.title = full;
        }
        if let Some(ot) = h2.select(&sel(".origin-title")).next() {
            detail.origin_title = node_text(&ot);
        }
    }
    if detail.code.is_empty() {
        detail.code = code_from_data.unwrap_or_else(|| detail.id.clone());
    }
    if detail.title.is_empty() {
        detail.title = detail.code.clone();
    }

    detail.cover_url = root
        .select(&sel("img.video-cover"))
        .next()
        .map(|img| image_url(img, media_base))
        .unwrap_or_default();

    for (label, block) in panel_value_blocks(&doc) {
        match label.as_str() {
            "番號" | "番号" | "ID" => {
                let t = value_text(&block);
                if !t.is_empty() {
                    detail.code = t;
                }
            }
            "日期" => detail.release_date = value_text(&block),
            "時長" | "时长" => detail.duration = value_text(&block),
            "導演" | "导演" => detail.director = links_in(&block, &origin),
            "片商" | "賣家" | "卖家" => detail.maker = links_in(&block, &origin),
            "發行" | "发行" => detail.publisher = links_in(&block, &origin),
            "系列" => detail.series = links_in(&block, &origin),
            "評分" | "评分" => {
                detail.score_text = value_text(&block);
                detail.score = parse_score(&detail.score_text);
            }
            "類別" | "类别" => detail.tags = links_in(&block, &origin),
            "演員" | "演员" => detail.actors = links_in(&block, &origin),
            _ => {}
        }
    }

    detail.preview_video = doc
        .select(&sel("video#preview-video source[src], video#preview-video[src]"))
        .next()
        .and_then(|e| e.value().attr("src"))
        .map(|s| resolve_url(media_base, s))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            doc.select(&sel("[data-movie-detail-target='previewVideo'][data-url], video[data-url*='preview_url']"))
                .next()
                .and_then(|e| e.value().attr("data-url"))
                .map(|s| resolve_url(media_base, s))
                .unwrap_or_default()
        });

    let gallery_sel = sel("a.tile-item[data-fancybox='gallery'], a.tile-item[href*='samples']");
    let image_sel = sel("img[data-src], img[data-original], img[src]");
    let image_src = |a: &ElementRef<'_>| {
        a.select(&image_sel)
            .next()
            .map(|img| image_url(img, media_base))
            .unwrap_or_default()
    };
    for a in doc.select(&gallery_sel) {
        let href = a.value().attr("href").unwrap_or("").trim();
        if href.starts_with("https://") || href.starts_with("http://") || href.starts_with('/') {
            detail.samples.push(resolve_url(media_base, href));
            // 缺少缩略图时也保留空位，避免回退时显示下一张截图。
            detail.sample_thumbs.push(image_src(&a));
        }
    }

    detail.magnets = parse_magnets(&doc, &origin);

    detail.csrf_token = doc
        .select(&sel("meta[name='csrf-token']"))
        .next()
        .and_then(|e| e.value().attr("content"))
        .unwrap_or("")
        .to_string();

    if let Some(rt) = doc.select(&sel("a.review-tab")).next() {
        detail.reviews_url = rt
            .value()
            .attr("data-url")
            .map(|u| resolve_url(final_url, u))
            .unwrap_or_default();
        let label = node_text(&rt);
        static RE: OnceLock<Regex> = OnceLock::new();
        if let Some(cap) = cached_regex(&RE, r"[\(（](\d+)[\)）]").captures(&label) {
            detail.review_count = cap[1].to_string();
        } else {
            detail.review_count = label;
        }
    }

    // 解析「TA还出演过」「你可能也喜欢」等相关推荐区块
    for panel in doc.select(&sel("article.message.video-panel, div.message.video-panel")) {
        let header = match panel
            .select(&sel(".message-header p, .message-header"))
            .next()
        {
            Some(h) => node_text(&h),
            None => continue,
        };
        if header.is_empty()
            || header.contains("磁力")
            || header.contains("磁鏈")
            || header.contains("下載")
        {
            continue;
        }
        let mut group = RelatedGroup {
            title: header,
            items: Vec::new(),
        };
        let mut seen = HashSet::new();
        for a in panel.select(&sel("a.tile-item[href]")) {
            let href = a.value().attr("href").unwrap_or("");
            if !href.contains("/v/") {
                continue;
            }
            let path = resolve_url(final_url, href.split('?').next().unwrap_or(href));
            let id = href
                .trim_start_matches("/v/")
                .trim_end_matches('/')
                .split('?')
                .next()
                .unwrap_or("")
                .to_string();
            if id.is_empty() || !seen.insert(id.clone()) {
                continue;
            }
            let code = a
                .select(&sel(".video-number"))
                .next()
                .map(|e| node_text(&e))
                .unwrap_or_default();
            let title = a
                .select(&sel(".video-title"))
                .next()
                .map(|e| node_text(&e))
                .or_else(|| a.value().attr("title").map(|s| s.trim().to_string()))
                .unwrap_or_default();
            let cover_url = image_src(&a);
            group.items.push(MovieSummary {
                id,
                path,
                code,
                title,
                cover_url,
                release_date: String::new(),
                score: None,
                score_text: String::new(),
                tags: Vec::new(),
                has_magnet: false,
                magnets_count: 0,
                duration: 0,
                can_play: false,
                origin_title: String::new(),
                actors: Vec::new(),
                maker: String::new(),
            });
        }
        if !group.items.is_empty() {
            detail.related_groups.push(group);
        }
    }

    Ok(detail)
}

fn parse_magnets(doc: &Html, origin: &str) -> Vec<MagnetItem> {
    let mut out = Vec::new();
    let container = doc
        .select(&sel("#magnets-content, div.magnet-links"))
        .next();
    let magnet_item_sel = sel("div.item[data-type='magnet']");
    let fallback_sel = sel("div.magnet-links div.item, div#magnets-content div.item");
    let candidates: Vec<ElementRef> = if let Some(c) = &container {
        let found: Vec<_> = c.select(&magnet_item_sel).collect();
        if found.is_empty() {
            c.select(&fallback_sel).collect()
        } else {
            found
        }
    } else {
        doc.select(&magnet_item_sel).collect()
    };

    for item in candidates {
        let link = item
            .select(&sel(".magnet-name a[href^='magnet:']"))
            .next()
            .or_else(|| item.select(&sel("a[href^='magnet:']")).next());
        let Some(link) = link else { continue };
        let href = link.value().attr("href").unwrap_or("");
        if href.is_empty() {
            continue;
        }
        let name = item
            .select(&sel(".magnet-name .name"))
            .next()
            .map(|e| node_text(&e))
            .unwrap_or_else(|| {
                item.select(&sel(".magnet-name a"))
                    .next()
                    .map(|e| node_text(&e))
                    .unwrap_or_default()
            });
        let meta = item
            .select(&sel(".magnet-name .meta"))
            .next()
            .map(|e| node_text(&e))
            .unwrap_or_default();
        let date = item
            .select(&sel(".date, .time"))
            .next()
            .map(|e| node_text(&e))
            .unwrap_or_default();
        let tags: Vec<String> = item
            .select(&sel(".magnet-name .tag"))
            .map(|e| node_text(&e))
            .filter(|s| !s.is_empty())
            .collect();
        let size_mb = item
            .value()
            .attr("data-size")
            .and_then(|s| s.parse::<f64>().ok())
            .or_else(|| {
                static RE: OnceLock<Regex> = OnceLock::new();
                let re = cached_regex(&RE, r"([0-9.]+)\s*(GB|MB|TB)");
                re.captures(&meta).and_then(|c| {
                    let v: f64 = c[1].parse().ok()?;
                    Some(match &c[2] {
                        "TB" => v * 1024.0 * 1024.0,
                        "GB" => v * 1024.0,
                        _ => v,
                    })
                })
            })
            .unwrap_or(0.0);
        let files = item
            .value()
            .attr("data-files")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0);
        let _ = origin;
        out.push(MagnetItem {
            url: href.to_string(),
            name,
            meta,
            date,
            tags,
            size_mb,
            files,
        });
    }
    out
}

pub fn parse_search_page(html: &str, final_url: &str, page: u32) -> SearchResultPage {
    let blocked_message = detect_block_reason(html, final_url);
    let doc = Html::parse_document(html);
    let movies = parse_list_page(html, final_url, page);
    let mut entities = Vec::new();
    let origin = resolve_origin(final_url);
    let card_sel = sel("a.box[href], a.actor-box[href], div.card a[href]");
    for a in doc.select(&card_sel) {
        let href = a.value().attr("href").unwrap_or("");
        if href.contains("/v/") || href.starts_with("http") && href.contains("/v/") {
            continue;
        }
        let kind = if href.contains("/actors/")
            || href.contains("/search?") && href.contains("type=actor")
        {
            "演员"
        } else if href.contains("/series") {
            "系列"
        } else if href.contains("/makers/") {
            "片商"
        } else if href.contains("/directors/") {
            "导演"
        } else if href.contains("/lists/") {
            "清单"
        } else if href.contains("/video_codes/") {
            "番号"
        } else {
            continue;
        };
        let name = a
            .value()
            .attr("title")
            .map(|s| s.to_string())
            .unwrap_or_else(|| node_text(&a));
        if !name.is_empty() {
            entities.push(SearchEntity {
                name,
                href: resolve_url(&origin, href),
                kind: kind.to_string(),
            });
        }
    }

    // 演员/系列/片商搜索页常用 box actor-box
    if entities.is_empty() {
        for a in doc.select(&sel(
            "div.actor-box a[href], a[href^='/actors/'], a[href^='/series/'], a[href^='/makers/']",
        )) {
            let href = a.value().attr("href").unwrap_or("");
            let name = node_text(&a);
            if name.len() > 1 && !name.chars().all(|c| c.is_ascii_digit()) {
                entities.push(SearchEntity {
                    name,
                    href: resolve_url(&origin, href),
                    kind: "条目".to_string(),
                });
            }
            if entities.len() >= 40 {
                break;
            }
        }
    }

    SearchResultPage {
        movies,
        entities,
        blocked_message,
    }
}

pub fn parse_profile(html: &str) -> Option<ProfileInfo> {
    let doc = Html::parse_document(html);
    let panel = doc.select(&sel(".user-profile")).next()?;
    let mut info = ProfileInfo::default();
    for li in panel.select(&sel("li")) {
        // 只看 li 的第一个 label 字段，避免「修改用户名:」等表单项覆盖真实用户名
        let label = match li.select(&sel("span.label")).next() {
            Some(l) => clean_text(&l.text().collect::<Vec<_>>().concat()),
            None => continue,
        };
        let key = label.trim_end_matches([':', '：']).trim().to_string();
        let full = node_text(&li);
        let value_after_label = full
            .strip_prefix(&label)
            .map(clean_text)
            .unwrap_or_else(|| full.clone());
        match key.as_str() {
            "用户名" | "用戶名" => {
                if info.username.is_empty() {
                    info.username = value_after_label;
                }
            }
            "电邮地址" | "電郵地址" | "邮箱" | "郵箱" => {
                if info.email.is_empty() {
                    info.email = value_after_label;
                }
            }
            "用户类型" | "用戶類型" => {
                if info.user_type.is_empty() {
                    info.user_type = value_after_label
                        .split([',', '，'])
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_string();
                }
            }
            _ => {}
        }
    }
    if info.username.is_empty() && info.email.is_empty() {
        None
    } else {
        Some(info)
    }
}

pub fn parse_cloud_lists(html: &str, base_url: &str) -> Vec<CloudListItem> {
    let doc = Html::parse_document(html);
    let mut out = Vec::new();
    for li in doc.select(&sel("li.list-item")) {
        let id_attr = li.value().attr("id").unwrap_or("");
        let id = id_attr.trim_start_matches("list-").to_string();
        let name = li
            .select(&sel(".list-name, a strong"))
            .next()
            .map(|e| node_text(&e))
            .unwrap_or_default();
        let meta = li
            .select(&sel(".meta"))
            .next()
            .map(|e| node_text(&e))
            .unwrap_or_default();
        let url = li
            .select(&sel("a[href*='list_detail']"))
            .next()
            .and_then(|a| a.value().attr("href"))
            .map(|h| resolve_url(base_url, h))
            .unwrap_or_default();
        static RE: OnceLock<Regex> = OnceLock::new();
        let count = cached_regex(&RE, r"(\d+)\s*部")
            .captures(&meta)
            .and_then(|c| c[1].parse::<usize>().ok())
            .unwrap_or(0);
        if !id.is_empty() && !name.is_empty() {
            out.push(CloudListItem {
                id,
                name,
                meta,
                url,
                count,
            });
        }
    }
    out
}

pub fn parse_cloud_page(html: &str, base_url: &str, page: u32) -> CloudPage {
    let origin_base = if base_url.starts_with("http") {
        base_url
    } else {
        "https://javdb.com"
    };
    let lists = parse_cloud_lists(html, origin_base);
    let lp = parse_list_page(html, origin_base, page);

    let doc = Html::parse_document(html);
    let batch_el = doc.select(&sel(".batch-select")).next();
    let attr_of = |name: &str| -> String {
        batch_el
            .and_then(|e| e.value().attr(name))
            .unwrap_or("")
            .to_string()
    };
    let raw_batch_url = attr_of("data-batch-select-url-value");
    let batch_url = if raw_batch_url.is_empty() {
        String::new()
    } else {
        resolve_url(origin_base, &raw_batch_url)
    };

    let mut title = lp.heading.clone();
    if title == "影片列表" || title.is_empty() {
        for h in doc.select(&sel("h3.title, h1.title, h2.title")) {
            let t = node_text(&h);
            if !t.is_empty() && !t.contains("个人信息") {
                title = t;
                break;
            }
        }
    }

    // 非影片型收藏页（收藏的演员 / 番号等）：在正文区块里提取实体链接
    let mut entities = Vec::new();
    if lp.items.is_empty() && lists.is_empty() {
        let mut seen = HashSet::new();
        for a in doc.select(&sel("a[href]")) {
            let href = a.value().attr("href").unwrap_or("");
            let cls = a.value().attr("class").unwrap_or("");
            if cls
                .split_whitespace()
                .any(|c| c == "navbar-item" || c == "navbar-link")
            {
                continue;
            }
            let is_entity = href.starts_with("/actors/")
                || href.starts_with("/series/")
                || href.starts_with("/makers/")
                || href.starts_with("/directors/")
                || href.starts_with("/video_codes/")
                || href.starts_with("/users/collection");
            if !is_entity || href.contains("locale=") || href.contains("theme=") {
                continue;
            }
            let title_attr = a
                .value()
                .attr("title")
                .map(str::trim)
                .unwrap_or("")
                .to_string();
            let strong_name = a
                .select(&sel("strong"))
                .next()
                .map(|s| node_text(&s))
                .unwrap_or_default();
            // 要求卡片本身带 title 或 strong，过滤掉顶部导航/热搜纯文字链接
            if title_attr.is_empty() && strong_name.is_empty() {
                continue;
            }
            let url = resolve_url(origin_base, href);
            if !seen.insert(url.clone()) {
                continue;
            }
            let name = if !title_attr.is_empty() {
                title_attr
            } else {
                strong_name
            };
            entities.push(LinkItem { name, url });
        }
    }

    CloudPage {
        title,
        movies: lp.items,
        entities,
        next_href: lp.next_href,
        batch_url,
        batch_kind: attr_of("data-batch-select-kind-value"),
        batch_list_id: attr_of("data-batch-select-list-id-value"),
        batch_confirm: attr_of("data-batch-select-confirm-value"),
        lists,
    }
}

pub fn parse_simple_lists_json(json_str: &str) -> Result<Vec<ListOption>, String> {
    let v: serde_json::Value =
        serde_json::from_str(json_str).map_err(|e| format!("解析清单 JSON 失败：{e}"))?;
    let lists_html = v.get("lists").and_then(|x| x.as_str()).unwrap_or("");
    let doc = Html::parse_fragment(lists_html);
    let mut out = Vec::new();
    for label in doc.select(&sel("label.checkbox")) {
        if let Some(input) = label.select(&sel("input[type='checkbox'], input")).next() {
            let list_id = input.value().attr("data-list-id").unwrap_or("").to_string();
            let video_id = input.value().attr("value").unwrap_or("").to_string();
            if list_id.is_empty() {
                continue;
            }
            let checked = input.value().attr("checked").is_some();
            let text = node_text(&label);
            out.push(ListOption {
                list_id,
                video_id,
                checked,
                label: text,
            });
        }
    }
    Ok(out)
}

pub fn parse_reviews(html: &str, base_url: &str) -> ReviewsPage {
    let doc = Html::parse_document(html);
    let mut items = Vec::new();
    let dt_sel = sel("dt.review-item");
    static MAGNET_RE: OnceLock<Regex> = OnceLock::new();
    static REPORT_RE: OnceLock<Regex> = OnceLock::new();
    static LIKES_RE: OnceLock<Regex> = OnceLock::new();
    static STARS_RE: OnceLock<Regex> = OnceLock::new();
    static TIME_RE: OnceLock<Regex> = OnceLock::new();
    let magnet_re = cached_regex(&MAGNET_RE, r#"magnet:\?xt=[^\s<>"'，。、！？）】「」]+"#);
    let report_re = cached_regex(&REPORT_RE, r#"(?s)<div class="report[^"]*"[^>]*>.*?</div>"#);
    let likes_re = cached_regex(&LIKES_RE, r#"(?s)<div class="likes[^"]*"[^>]*>.*?</div>"#);
    let stars_re = cached_regex(
        &STARS_RE,
        r#"(?s)<span class="score-stars"[^>]*>.*?</span>"#,
    );
    let time_re = cached_regex(&TIME_RE, r#"(?s)<span class="time"[^>]*>.*?</span>"#);

    for dt in doc.select(&dt_sel) {
        let id_attr = dt.value().attr("id").unwrap_or("");
        let id = id_attr.trim_start_matches("review-item-").to_string();

        let title_el = dt.select(&sel(".review-title")).next();
        let (author, score, date) = if let Some(t) = &title_el {
            let mut raw = t.inner_html();
            raw = report_re.replace_all(&raw, "").to_string();
            raw = likes_re.replace_all(&raw, "").to_string();
            raw = stars_re.replace_all(&raw, "").to_string();
            raw = time_re.replace_all(&raw, "").to_string();
            let frag = Html::parse_fragment(&raw);
            let author = clean_text(&frag.root_element().text().collect::<Vec<_>>().concat());

            let mut score = 0u32;
            for i in t.select(&sel(".score-stars i")).collect::<Vec<_>>() {
                let cls = i.value().attr("class").unwrap_or("");
                if !cls.split_whitespace().any(|c| c == "gray") {
                    score += 1;
                }
            }
            let date = t
                .select(&sel(".time"))
                .next()
                .map(|e| node_text(&e))
                .unwrap_or_default();
            (author, score, date)
        } else {
            (String::new(), 0, String::new())
        };

        let likes = dt
            .select(&sel(".likes-count"))
            .next()
            .and_then(|e| node_text(&e).parse::<u32>().ok())
            .unwrap_or(0);

        let content = if let Some(c) = dt.select(&sel(".content")).next() {
            let ps: Vec<String> = c
                .select(&sel("p"))
                .map(|p| clean_text(&p.text().collect::<Vec<_>>().concat()))
                .filter(|s| !s.is_empty())
                .collect();
            if ps.is_empty() {
                clean_text(&c.text().collect::<Vec<_>>().concat())
            } else {
                ps.join("\n")
            }
        } else {
            String::new()
        };

        // 磁力链接在原始 inner_html 里可能没有空格换行，优先从 HTML 解码后提取
        let mut magnets = Vec::new();
        if let Some(c) = dt.select(&sel(".content")).next() {
            let decoded = Html::parse_fragment(&c.inner_html())
                .root_element()
                .text()
                .collect::<Vec<_>>()
                .concat();
            for cap in magnet_re.find_iter(&decoded) {
                let m = cap
                    .as_str()
                    .replace("&amp;", "&")
                    .replace("[javdb.com]", "");
                if !magnets.contains(&m) {
                    magnets.push(m);
                }
            }
        }

        let like_url = dt
            .select(&sel(".likes form[action]"))
            .next()
            .and_then(|f| f.value().attr("action"))
            .map(|a| resolve_url(base_url, a))
            .unwrap_or_default();

        if content.is_empty() && score == 0 && author.is_empty() {
            continue;
        }
        items.push(ReviewItem {
            id,
            author,
            score,
            date,
            likes,
            content,
            like_url,
            magnets,
            watched_count: 0,
            status_title: String::new(),
        });
    }

    let next_page_url = doc
        .select(&sel("a.pagination-next[href]"))
        .next()
        .or_else(|| doc.select(&sel("a[rel='next'][href*='page=']")).next())
        .and_then(|a| a.value().attr("href"))
        .map(|h| resolve_url(base_url, h));

    let notice = doc
        .select(&sel("article.message .message-body, .message-body"))
        .next()
        .map(|e| node_text(&e))
        .filter(|s| items.is_empty() && (s.contains("登入") || s.contains("登录")));

    ReviewsPage {
        items,
        next_page_url,
        notice,
    }
}
