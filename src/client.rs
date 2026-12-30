mod images;
pub(crate) use images::public_image;

use crate::app_api;
use crate::config::normalize_proxy_scheme;
use crate::http_safety::{
    detail_url as trusted_detail, http_url, response_text, site_url, web_base, MAX_HTML, MAX_JSON,
};
use crate::model::*;
use crate::parser::*;
use crate::tunnel::{SshTunnel, TunnelConfig};
use reqwest::blocking::Client;
use reqwest::header::{ACCEPT, ACCEPT_LANGUAGE, COOKIE, REFERER, SET_COOKIE};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const CHROME_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PageTarget {
    Home {
        page: u32,
    },
    Search {
        query: String,
        kind: String,
        filter: String,
        page: u32,
        sort: String,
    },
    Url {
        title: String,
        href: String,
    },
}

impl PageTarget {
    pub fn to_url(&self, base: &str) -> String {
        let base = base.trim_end_matches('/');
        match self {
            PageTarget::Home { page } => {
                if *page <= 1 {
                    format!("{base}/")
                } else {
                    format!("{base}/?page={page}")
                }
            }
            PageTarget::Search {
                query,
                kind,
                filter: _,
                page,
                sort,
            } => {
                let q = url::form_urlencoded::byte_serialize(query.as_bytes()).collect::<String>();
                let k = url::form_urlencoded::byte_serialize(kind.as_bytes()).collect::<String>();
                // 网页版搜索：f 为筛选（all/code/actor/...）；sb 为排序（0 相关度 / 1 发布时间）
                let mut url = format!("{base}/search?q={q}&f={k}&page={page}");
                if !sort.is_empty() && sort != "0" {
                    url.push_str("&sb=");
                    url.push_str(sort);
                }
                url
            }
            PageTarget::Url { href, .. } => {
                if href.starts_with("http://") || href.starts_with("https://") {
                    href.clone()
                } else {
                    format!("{base}/{}", href.trim_start_matches('/'))
                }
            }
        }
    }

    pub fn page_num(&self) -> u32 {
        match self {
            PageTarget::Home { page } | PageTarget::Search { page, .. } => *page,
            PageTarget::Url { href, .. } => url::Url::parse(href)
                .ok()
                .and_then(|u| {
                    u.query_pairs()
                        .find(|(k, _)| k == "page")
                        .and_then(|(_, v)| v.parse::<u32>().ok())
                })
                .unwrap_or(1),
        }
    }

    pub fn query_label(&self) -> String {
        match self {
            PageTarget::Search { query, .. } => query.chars().take(8).collect(),
            PageTarget::Home { .. } => "首页".into(),
            PageTarget::Url { title, .. } => title.chars().take(8).collect(),
        }
    }
}

pub enum ImageSearchSource {
    Local(std::path::PathBuf),
    Remote(String),
}

pub enum WorkerCmd {
    FetchList {
        request_id: u64,
        target: PageTarget,
        base_url: String,
        proxy: String,
        tunnel: TunnelConfig,
        cookie: String,
        force: bool,
    },
    FetchDetail {
        request_id: u64,
        url: String,
        cookie: String,
        proxy: String,
        tunnel: TunnelConfig,
        base_url: String,
        force: bool,
    },
    FetchImage {
        url: String,
        proxy: String,
        tunnel: TunnelConfig,
        generation: u64,
        base_url: String,
        cache_dir: std::path::PathBuf,
        cache_key: String,
        watermark_free: bool,
        image_endpoint: String,
    },
    CheckSession {
        request_id: u64,
        base_url: String,
        cookie: String,
        proxy: String,
        tunnel: TunnelConfig,
    },
    PostReview {
        base_url: String,
        detail_url: String,
        action: String,
        cookie: String,
        proxy: String,
        tunnel: TunnelConfig,
    },
    EnsureTunnel {
        tunnel: TunnelConfig,
    },
    StopTunnel {
        tunnel: TunnelConfig,
    },
    TestNetwork {
        base_url: String,
        proxy: String,
        tunnel: TunnelConfig,
        cookie: String,
    },
    FetchReviews {
        base_url: String,
        movie_url: String,
        page_url: String,
        cookie: String,
        proxy: String,
        tunnel: TunnelConfig,
    },
    LikeReview {
        base_url: String,
        like_url: String,
        detail_url: String,
        csrf: String,
        cookie: String,
        proxy: String,
        tunnel: TunnelConfig,
    },
    SubmitUserReview {
        base_url: String,
        detail_url: String,
        csrf: String,
        score: u32,
        content: String,
        cookie: String,
        proxy: String,
        tunnel: TunnelConfig,
    },
    FetchCloud {
        request_id: u64,
        url: String,
        base_url: String,
        cookie: String,
        proxy: String,
        tunnel: TunnelConfig,
    },
    FetchListOptions {
        video_id: String,
        detail_url: String,
        base_url: String,
        cookie: String,
        proxy: String,
        tunnel: TunnelConfig,
    },
    CloudAction {
        action: CloudActionKind,
        cookie: String,
        proxy: String,
        tunnel: TunnelConfig,
        base_url: String,
    },
    FetchAppMovies {
        request_id: u64,
        query: AppMovieQuery,
        base_url: String,
        proxy: String,
        tunnel: TunnelConfig,
    },
    FetchActors {
        request_id: u64,
        query: ActorQuery,
        proxy: String,
        tunnel: TunnelConfig,
    },
    FetchActorDetail {
        request_id: u64,
        id: String,
        proxy: String,
        tunnel: TunnelConfig,
    },
    FetchRelatedLists {
        movie_id: String,
        movie_url: String,
        proxy: String,
        tunnel: TunnelConfig,
    },
    FetchStartupMeta {
        proxy: String,
        tunnel: TunnelConfig,
    },
    ExportPreviewMp4 {
        preview_api_url: String,
        detail_url: String,
        code: String,
        base_url: String,
        cookie: String,
        proxy: String,
        tunnel: TunnelConfig,
    },
    /// 轮询订阅列表页（演员/系列/片商/标签/关键词），返回每个订阅第一页的影片摘要。
    PollSubscriptions {
        subs: Vec<(String, String)>,
        base_url: String,
        cookie: String,
        proxy: String,
        tunnel: TunnelConfig,
    },
    /// 分页补漏订阅轮询：首次或遇到已知条目即停止，避免漏掉第二页以后的新片。
    PollSubscriptionsPaged {
        targets: Vec<crate::subs::SubPollTarget>,
        base_url: String,
        cookie: String,
        proxy: String,
        tunnel: TunnelConfig,
    },
    /// 向 `/v/{id}/magnet_submissions` 提交一条磁力 / ED2K 链接。
    SubmitMagnet {
        base_url: String,
        detail_url: String,
        link: String,
        name: String,
        size: String,
        size_unit: String,
        files_count: String,
        cn: bool,
        hd: bool,
        cookie: String,
        proxy: String,
        tunnel: TunnelConfig,
    },
    /// 把磁力发送到 qBittorrent / aria2。
    SendToDownloader {
        magnet: String,
        code: String,
        title: String,
        download: crate::config::DownloadConfig,
    },
    /// 刷新下载器任务列表并执行完成后处理（重命名 / NFO / 海报）。
    RefreshDownloads {
        download: crate::config::DownloadConfig,
        image_dir: std::path::PathBuf,
    },
    /// 下载器任务控制（暂停 / 恢复 / 删除任务）。
    ControlDownloads {
        download: crate::config::DownloadConfig,
        action: crate::download::DownloadAction,
        items: Vec<crate::download::DownloadItem>,
    },
    /// 拉取磁链以执行订阅自动下载（抓取详情页，筛选最佳磁链后发送）。
    AutoDownloadBatch {
        items: Vec<AutoDownloadRequestItem>,
        base_url: String,
        cookie: String,
        proxy: String,
        tunnel: TunnelConfig,
        download: crate::config::DownloadConfig,
    },
    /// App JWT：获取验证码。
    AppGetCaptcha {
        request_id: u64,
        proxy: String,
        tunnel: TunnelConfig,
    },
    /// App JWT：提交账号密码与验证码登录。
    AppLogin {
        request_id: u64,
        username: String,
        password: String,
        captcha_key: String,
        captcha: String,
        proxy: String,
        tunnel: TunnelConfig,
    },
    /// App JWT：验证已保存的 token 有效性。
    AppVerifyJwt {
        token: String,
        proxy: String,
        tunnel: TunnelConfig,
    },
    /// App JWT 专属数据查询（统一请求枚举）。
    AppJwtQuery {
        request_id: u64,
        badge_only: bool,
        jwt: String,
        query: AppJwtQuery,
        proxy: String,
        tunnel: TunnelConfig,
    },
    /// App 原生搜索（GET /api/v2/search，需 App JWT）。
    AppSearch {
        request_id: u64,
        jwt: String,
        query: String,
        kind: String,
        movie_type: String,
        sort_by: String,
        filter_by: String,
        page: u32,
        proxy: String,
        tunnel: TunnelConfig,
    },
    /// 公开 App JSON 页面（文章/帮助/磁力App/会员方案/文章正文）。
    AppPublicQuery {
        request_id: u64,
        query: AppPublicQuery,
        proxy: String,
        tunnel: TunnelConfig,
    },
    /// 以图搜片（图片路径在后台压缩转 base64 并上传）。
    SearchByImage {
        request_id: u64,
        jwt: String,
        source: ImageSearchSource,
        base_url: String,
        proxy: String,
        tunnel: TunnelConfig,
    },
    /// 拉取公开标签目录（用于进阶搜索标签多选面板）。
    FetchTagCatalog {
        proxy: String,
        tunnel: TunnelConfig,
    },
    /// 外部播放器后台播放并测量时长（结束后更新进度库）。
    PlayExternal {
        target: String,
        code: String,
        referer: String,
        player_cfg: crate::config::PlayerExtConfig,
    },
    /// 本地媒体库批量扫描刮削（后台执行）。
    ScrapeMediaFolder {
        folder: String,
        cfg: crate::config::MediaLibraryConfig,
        fetch_online: bool,
        base_url: String,
        cookie: String,
        proxy: String,
        tunnel: TunnelConfig,
    },
    PlayPreviewExternal {
        preview_api_url: String,
        detail_url: String,
        code: String,
        base_url: String,
        cookie: String,
        proxy: String,
        tunnel: TunnelConfig,
        player_cfg: crate::config::PlayerExtConfig,
    },
    PushTo115 {
        urls: Vec<String>,
        cookie: String,
    },
    /// 云收藏（清单/想看/看过）分页同步到 SQLite。
    SyncCloudToIndex {
        base_url: String,
        cookie: String,
        proxy: String,
        tunnel: TunnelConfig,
        max_pages: u32,
    },
    /// 检查软件更新。
    CheckUpdate {
        manifest_url: String,
        proxy: String,
    },
    /// 下载并解压更新包，返回待替换的新 exe 路径。
    DownloadAndStageUpdate {
        info: crate::updater::UpdateInfo,
        proxy: String,
    },
}

#[derive(Clone, Debug)]
pub struct AutoDownloadRequestItem {
    pub movie: MovieSummary,
    pub detail_url: String,
    pub sub_id: String,
    pub sub_label: String,
    pub rule: crate::subs::Subscription,
}

#[derive(Clone, Debug)]
pub enum AppJwtQuery {
    Lucky,
    Rankings {
        kind: String,
        type_filter: String,
        period: String,
        page: u32,
    },
    Advanced {
        q: String,
        filter_by: String,
        sort_by: String,
        page: u32,
    },
    ReviewsFeed {
        kind: String,
        page: u32,
    },
    Notifications {
        page: u32,
    },
    ReadNotifications,
    PlaySources {
        movie_id: String,
    },
    MayAlsoLike {
        movie_id: String,
    },
    SearchMagnet {
        q: String,
        page: u32,
    },
    FollowingTags,
}

#[derive(Clone, Debug)]
pub enum AppPublicQuery {
    Articles { page: u32 },
    ArticleDetail { id: String },
    Helps,
    MagnetApps,
    Plans { version: String },
}

#[derive(Clone, Debug)]
pub enum AppJwtResult {
    Movies(Vec<MovieSummary>),
    Reviews(Vec<ReviewItem>),
    Notifications(Vec<crate::app_auth::NotificationItem>, bool),
    Message(String),
    PlaySources(Vec<crate::app_auth::PlaySource>),
    MagnetHits(Vec<crate::app_auth::MagnetSearchHit>),
    TagList(Vec<crate::app_auth::FollowingTag>),
}

#[derive(Clone, Debug)]
pub enum AppPublicResult {
    Articles(Vec<crate::app_auth::ArticleItem>, bool),
    Article(crate::app_auth::ArticleItem),
    Helps(Vec<(String, String)>),
    MagnetApps(Vec<crate::app_auth::MagnetAppEntry>),
    Plans(crate::app_auth::PlansBundle),
}

#[derive(Clone, Debug)]
pub enum AppMovieQuery {
    Recommend { period: u32 },
    Latest { filter: String, page: u32 },
}

#[derive(Clone, Debug)]
pub enum ActorQuery {
    Groups,
    List { actor_type: String, page: u32 },
}

pub enum ActorsPayload {
    Groups(Vec<ActorGroup>),
    List(Vec<ActorItem>),
}

#[derive(Clone, Debug)]
pub enum CloudActionKind {
    ToggleList {
        video_id: String,
        list_id: String,
        checked: bool,
    },
    CreateList {
        name: String,
        video_id: String,
    },
    RenameList {
        list_id: String,
        name: String,
    },
    BatchRemove {
        batch_url: String,
        kind: String,
        list_id: String,
        ids: Vec<String>,
    },
}

pub enum WorkerEvent {
    ListResult {
        request_id: u64,
        result: Result<ListPage, String>,
    },
    SearchResult {
        request_id: u64,
        result: Result<SearchResultPage, String>,
    },
    AppSearchResult {
        request_id: u64,
        result: Result<(Vec<MovieSummary>, bool), String>,
    },
    DetailResult {
        request_id: u64,
        detail: Result<MovieDetail, String>,
        from_cache: bool,
    },
    ImageLoaded {
        url: String,
        generation: u64,
        data: Result<Vec<u8>, String>,
    },
    /// 桌面端使用后台已解码的像素，避免主线程重复解码原图。
    ImageReady {
        url: String,
        generation: u64,
        image: Arc<egui::ColorImage>,
    },
    SessionChecked {
        request_id: u64,
        result: Result<ProfileInfo, String>,
    },
    ReviewPosted {
        result: Result<String, String>,
    },
    TunnelStatus {
        running: bool,
        detail: String,
    },
    NetworkTested {
        result: Result<String, String>,
    },
    ReviewsLoaded {
        movie_url: String,
        append: bool,
        result: Result<ReviewsPage, String>,
    },
    ReviewActionDone {
        message: Result<String, String>,
        liked_url: Option<String>,
        refresh_reviews_for: Option<String>,
    },
    CloudLoaded {
        request_id: u64,
        result: Result<CloudPage, String>,
    },
    ListOptionsLoaded {
        result: Result<Vec<ListOption>, String>,
    },
    CloudActionDone {
        result: Result<String, String>,
        refresh_options: bool,
        refresh_cloud_page: bool,
    },
    AppMoviesLoaded {
        request_id: u64,
        period: u32,
        periods: Vec<(u32, String)>,
        title: String,
        result: Result<(Vec<MovieSummary>, bool), String>,
    },
    ActorsLoaded {
        request_id: u64,
        result: Result<ActorsPayload, String>,
    },
    ActorDetailLoaded {
        request_id: u64,
        result: Result<ActorBio, String>,
    },
    RelatedListsLoaded {
        movie_url: String,
        result: Result<Vec<PublicListInfo>, String>,
    },
    StartupMetaLoaded {
        hot_keywords: Vec<String>,
        magnet_keywords: Vec<String>,
        official_domains: Vec<String>,
    },
    PreviewMp4Exported {
        result: Result<String, String>,
    },
    SubscriptionsPolled {
        outcomes: Vec<(String, Result<Vec<MovieSummary>, String>)>,
    },
    MagnetSubmitted {
        result: Result<String, String>,
    },
    DownloaderAction {
        result: Result<String, String>,
    },
    DownloadsRefreshed {
        result: Result<(Vec<crate::download::DownloadItem>, Vec<String>), String>,
    },
    DownloadsControlled {
        result: Result<String, String>,
        removed: Vec<String>,
    },
    AutoDownloadFinished {
        results: Vec<(String, String, String, String)>, // (movie_id, code, status, detail)
        sent_magnets: Vec<(String, String, String, String, String)>, // (hash_or_url, url, code, title, movie_id)
    },
    AppCaptchaReady {
        request_id: u64,
        result: Result<crate::app_auth::CaptchaChallenge, String>,
    },
    AppLoginResult {
        request_id: u64,
        result: Result<(crate::app_auth::JwtLoginResult, String, String), String>,
    },
    AppJwtVerified {
        token: String,
        result: Result<String, String>,
    },
    AppJwtData {
        request_id: u64,
        badge_only: bool,
        result: Result<AppJwtResult, String>,
    },
    AppPublicData {
        request_id: u64,
        result: Result<AppPublicResult, String>,
    },
    CloudSyncProgress {
        done_pages: u32,
        total_movies: usize,
        finished: bool,
        message: String,
    },
    UpdateChecked {
        result: Result<Option<crate::updater::UpdateInfo>, String>,
    },
    UpdateStaged {
        result: Result<crate::updater::StagedUpdate, String>,
    },
    SearchImageDone {
        request_id: u64,
        result: Result<Vec<MovieSummary>, String>,
    },
    TagCatalogLoaded {
        tags: Vec<(String, String, u32)>,
    },
    ExternalPlayEnded {
        target: String,
        code: String,
        position_sec: u64,
        err: Option<String>,
    },
    ScrapeMediaProgress {
        done: usize,
        total: usize,
        message: String,
        finished: bool,
    },
    ExternalPlayEndedWithUrl {
        code: String,
        m3u8_url: String,
        position_sec: u64,
        err: Option<String>,
    },
    Offline115Pushed {
        ok_count: usize,
        total: usize,
        messages: Vec<String>,
    },
}

fn resolve_proxy(
    tunnel_mgr: &Arc<Mutex<SshTunnel>>,
    tunnel_cfg: &TunnelConfig,
    manual_proxy: &str,
) -> Result<String, String> {
    if tunnel_cfg.enabled {
        let mut guard = tunnel_mgr.lock().map_err(|_| "隧道锁异常".to_string())?;
        let _ = guard.set_config(tunnel_cfg.clone());
        guard.ensure_running()
    } else {
        Ok(normalize_proxy_scheme(manual_proxy))
    }
}

/// 共享的 `reqwest::blocking::Client` 连接池缓存：按 `(规范化代理, 超时秒数, UA)` 复用底层连接池。
/// `reqwest::blocking::Client` 内部为 Arc，Clone 廉价；代理非空但解析失败时返回明确错误。
pub fn shared_blocking_client(
    proxy: &str,
    timeout_secs: u64,
    user_agent: &str,
) -> Result<reqwest::blocking::Client, String> {
    pooled_client(proxy, timeout_secs, user_agent, false)
}

type ClientKey = (String, u64, String, bool);
static CLIENTS: OnceLock<Mutex<HashMap<ClientKey, Client>>> = OnceLock::new();
const MAX_CLIENTS: usize = 32;

pub(crate) fn pooled_client(
    proxy: &str,
    timeout_secs: u64,
    user_agent: &str,
    authenticated: bool,
) -> Result<Client, String> {
    let norm_proxy = normalize_proxy_scheme(proxy);
    let key = (
        norm_proxy.clone(),
        timeout_secs,
        user_agent.to_owned(),
        authenticated,
    );
    let cache = CLIENTS.get_or_init(|| Mutex::new(HashMap::new()));
    {
        let guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(client) = guard.get(&key) {
            return Ok(client.clone());
        }
    }
    let mut builder = reqwest::blocking::Client::builder()
        .user_agent(user_agent)
        .timeout(Duration::from_secs(timeout_secs));
    if authenticated {
        builder = builder.redirect(crate::http_safety::site_redirects());
    }
    if !norm_proxy.trim().is_empty() {
        let p = reqwest::Proxy::all(&norm_proxy)
            .map_err(|_| "代理地址无效，请检查协议、主机和端口".to_string())?;
        builder = builder.proxy(p);
    }
    let built = builder
        .build()
        .map_err(|e| format!("HTTP 客户端初始化失败：{e}"))?;
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(client) = guard.get(&key) {
        return Ok(client.clone());
    }
    if guard.len() >= MAX_CLIENTS {
        if let Some(old) = guard.keys().next().cloned() {
            guard.remove(&old);
        }
    }
    guard.insert(key, built.clone());
    Ok(built)
}

struct HttpEngine {
    client: Client,
    cookie_jar: HashMap<String, String>,
    proxy_key: String,
    base: String,
    original_cookie: String,
}

impl HttpEngine {
    fn new(proxy: &str, timeout_secs: u64, base: &str, cookie: &str) -> Result<Self, String> {
        let base = web_base(base)?.origin().ascii_serialization();
        let client = pooled_client(proxy, timeout_secs.clamp(5, 120), CHROME_UA, true)?;
        Ok(Self {
            client,
            cookie_jar: HashMap::new(),
            proxy_key: proxy.trim().to_string(),
            base,
            original_cookie: cookie.to_string(),
        })
    }

    fn cacheable(&self) -> bool {
        self.original_cookie.trim().is_empty() && self.cookie_jar.is_empty()
    }

    fn cookie_header(&self) -> String {
        let mut map: HashMap<String, String> = HashMap::new();
        for pair in self.original_cookie.split(';') {
            if let Some((k, v)) = pair.trim().split_once('=') {
                map.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
        for (k, v) in &self.cookie_jar {
            map.insert(k.clone(), v.clone());
        }
        map.into_iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    fn absorb_cookies(&mut self, resp: &reqwest::blocking::Response) {
        for sc in resp.headers().get_all(SET_COOKIE).iter() {
            if let Ok(s) = sc.to_str() {
                if let Some(first) = s.split(';').next() {
                    if let Some((k, v)) = first.split_once('=') {
                        let name = k.trim();
                        if name.is_empty()
                            || s.len() > 8192
                            || (self.cookie_jar.len() >= 64 && !self.cookie_jar.contains_key(name))
                        {
                            continue;
                        }
                        self.cookie_jar.insert(name.to_owned(), v.trim().to_owned());
                    }
                }
            }
        }
    }

    fn page(
        &mut self,
        raw: &str,
        referer: Option<&str>,
        xhr: bool,
    ) -> Result<(String, String), String> {
        let url = site_url(&self.base, raw)?;
        let mut req = self
            .client
            .get(&url)
            .header(ACCEPT_LANGUAGE, "zh-CN,zh;q=0.9,zh-TW;q=0.8,ja;q=0.6");
        req = if xhr {
            req.header(ACCEPT, "text/html,application/xhtml+xml, */*; q=0.01")
                .header("X-Requested-With", "XMLHttpRequest")
        } else {
            req.header(
                ACCEPT,
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            )
        };
        let cookie = self.cookie_header();
        if !cookie.is_empty() {
            req = req.header(COOKIE, cookie);
        }
        if let Some(r) = referer {
            req = req.header(REFERER, site_url(&self.base, r)?);
        }
        crate::net_guard::before_request(&url)?;
        let resp = req.send().map_err(|e| {
            if e.is_redirect() {
                "已阻止跨站或循环重定向，请检查站点设置".to_string()
            } else {
                format!("网络请求失败：{}。请检查站点和代理设置。", e.without_url())
            }
        })?;
        let status = resp.status().as_u16();
        let retry_after = resp
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok());
        if crate::net_guard::after_response(&url, status, retry_after) {
            return Err("HTTP 429：触发限流，已进入全局冷却".into());
        }
        let final_url = site_url(&self.base, resp.url().as_str())?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {status}：服务器未接受请求，请稍后重试"));
        }
        self.absorb_cookies(&resp);
        let text = response_text(resp, MAX_HTML)?;
        if let Some(msg) = detect_block_reason(&text, &final_url) {
            return Err(msg);
        }
        Ok((text, final_url))
    }
}

pub(crate) fn scrape_page(
    url: &str,
    base: &str,
    cookie: &str,
    proxy: &str,
) -> Result<String, String> {
    let url = site_url(base, url)?;
    let (html, final_url, status) =
        curl_transport(&url, proxy, cookie, Some(base), false, None, None)?;
    if !(200..300).contains(&status) {
        return Err(format!("刮削请求失败，HTTP {status}"));
    }
    if let Some(reason) = detect_block_reason(&html, &final_url) {
        return Err(reason);
    }
    Ok(html)
}

fn post_like_or_review(
    base_url: &str,
    proxy: &str,
    cookie: &str,
    referer: &str,
    csrf: &str,
    post_url: &str,
    form_pairs: &[(String, String)],
    is_like: bool,
) -> Result<String, String> {
    let engine = HttpEngine::new(proxy, 25, base_url, cookie)?;
    let referer = trusted_detail(base_url, referer)?;
    let post_url = site_url(base_url, post_url)?;
    let mut params: Vec<(&str, &str)> = Vec::new();
    if !csrf.is_empty() {
        params.push(("authenticity_token", csrf));
    }
    for (k, v) in form_pairs {
        params.push((k.as_str(), v.as_str()));
    }
    let mut req = engine
        .client
        .post(&post_url)
        .header(REFERER, &referer)
        .header("X-Requested-With", "XMLHttpRequest")
        .header(ACCEPT, "application/json, text/javascript, */*; q=0.01")
        .form(&params);
    let ch = engine.cookie_header();
    if !ch.is_empty() {
        req = req.header(COOKIE, ch);
    }
    req = req.header("Origin", &engine.base);
    crate::net_guard::before_request(&post_url)?;
    let resp = req
        .send()
        .map_err(|e| format!("提交请求失败：{}", e.without_url()))?;
    let code = resp.status().as_u16();
    let retry_after = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok());
    if crate::net_guard::after_response(&post_url, code, retry_after) {
        return Err(format!(
            "提交触发 HTTP 429 限流（Retry-After={retry_after:?}），已进入全局冷却"
        ));
    }
    let final_url = resp.url().to_string();
    let body = response_text(resp, MAX_JSON)?;
    verify_mutation(&body, code, &final_url)?;
    Ok(if is_like {
        "已点赞"
    } else {
        "短评已提交并同步到 JavDB"
    }
    .into())
}

/// 转义 curl config 双引号字符串：先剔除 `\r`/`\n` 等所有控制字符防止注入新配置行，
/// 再将 `\` 转义为 `\\`、`"` 转义为 `\"`，保证一条配置永远只占一行。
pub(crate) fn curl_config_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        if ch == '\r' || ch == '\n' || ch.is_control() {
            continue;
        }
        if ch == '\\' || ch == '"' {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

pub(crate) fn curl_config_header_line(header_value: &str) -> String {
    format!("header = \"{}\"\n", curl_config_escape(header_value))
}

pub(crate) fn curl_config_data_urlencode_line(pair: &str) -> String {
    format!("data-urlencode = \"{}\"\n", curl_config_escape(pair))
}

/// 构造敏感参数对应的 curl config 文本（仅经 stdin 传给 `--config -`，绝不进入 argv）。
fn build_curl_secret_config(
    cookie: &str,
    csrf: Option<&str>,
    post_form: Option<&[(String, String)]>,
) -> String {
    let mut cfg = String::new();
    if !cookie.trim().is_empty() {
        cfg.push_str(&curl_config_header_line(&format!("Cookie: {cookie}")));
    }
    if let Some(cs) = csrf {
        if !cs.is_empty() {
            cfg.push_str(&curl_config_header_line(&format!("X-CSRF-Token: {cs}")));
        }
    }
    if let Some(form) = post_form {
        for (k, v) in form {
            cfg.push_str(&curl_config_data_urlencode_line(&format!("{k}={v}")));
        }
    }
    cfg
}

/// 以 `--config -` 方式运行已组装参数的 curl 命令：通过管道写入 config 后立即关闭 stdin 再等待退出。
pub(crate) fn run_curl_with_config_stdin(
    cmd: &mut std::process::Command,
    config_stdin: &str,
) -> Result<std::process::Output, String> {
    cmd.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("启动 curl 失败：{e}"))?;
    let write_res = match child.stdin.take() {
        Some(mut stdin) => stdin.write_all(config_stdin.as_bytes()),
        None => Err(std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            "curl stdin 管道不可用",
        )),
    };
    // drop(stdin) 已在上面的 match 分支结束时关闭子进程 stdin
    let out = child
        .wait_with_output()
        .map_err(|e| format!("读取 curl 输出失败：{e}"))?;
    if let Err(e) = write_res {
        return Err(format!("写入 curl 配置 stdin 失败：{e}"));
    }
    Ok(out)
}

/// 进程参数只包含固定选项。禁用 curlrc、通配展开、非 HTTP 协议和自动跳转。
fn curl_transport_argv(is_xhr: bool) -> Vec<String> {
    let mut args = vec![
        "-q".into(),
        "--globoff".into(),
        "--proto".into(),
        "=http,https".into(),
        "-sS".into(),
        "--max-time".into(),
        "25".into(),
        "--max-filesize".into(),
        MAX_HTML.to_string(),
        "-A".into(),
        CHROME_UA.into(),
        "-H".into(),
        "Accept-Language: zh-CN,zh;q=0.9".into(),
        "-w".into(),
        "\n__CURL_META__%{http_code}\t%header{retry-after}".into(),
        "--config".into(),
        "-".into(),
    ];
    if is_xhr {
        args.extend(["-H".into(), "X-Requested-With: XMLHttpRequest".into()]);
    }
    args
}

fn curl_transport(
    url: &str,
    proxy: &str,
    cookie: &str,
    referer: Option<&str>,
    is_xhr: bool,
    post_form: Option<&[(String, String)]>,
    csrf: Option<&str>,
) -> Result<(String, String, u16), String> {
    let config = build_curl_secret_config(cookie, csrf, post_form);
    run_site_curl(url, proxy, referer.ok_or("缺少网页来源")?, is_xhr, config)
}

fn curl_json_post(
    url: &str,
    proxy: &str,
    cookie: &str,
    csrf: &str,
    referer: &str,
    json_body: &str,
) -> Result<(String, u16), String> {
    // JSON 只走 stdin，直接保留换行和反斜线，不产生临时文件。
    let mut config = build_curl_secret_config(cookie, Some(csrf), None);
    config.push_str(&curl_config_header_line("Content-Type: application/json"));
    config.push_str(&curl_config_header_line("Accept: application/json"));
    let escaped = json_body
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t");
    config.push_str(&format!("data-raw = \"{escaped}\"\n"));
    let (body, _, status) = run_site_curl(url, proxy, referer, true, config)?;
    Ok((body, status))
}

fn run_site_curl(
    url: &str,
    proxy: &str,
    referer: &str,
    is_xhr: bool,
    mut config: String,
) -> Result<(String, String, u16), String> {
    let origin = http_url(referer)?.origin().ascii_serialization();
    let url = site_url(&origin, url)?;
    let referer = site_url(&origin, referer)?;
    config.push_str(&curl_config_header_line(&format!("Referer: {referer}")));
    if is_xhr {
        config.push_str(&curl_config_header_line(&format!("Origin: {origin}")));
    }
    if !proxy.trim().is_empty() {
        let proxy = normalize_proxy_scheme(proxy);
        if proxy.chars().any(char::is_control) || reqwest::Proxy::all(&proxy).is_err() {
            return Err("代理地址无效，请检查网络设置".into());
        }
        config.push_str(&format!("proxy = \"{}\"\n", curl_config_escape(&proxy)));
        config.push_str("noproxy = \"\"\n");
    }
    config.push_str(&format!("url = \"{}\"\n", curl_config_escape(&url)));
    #[cfg(windows)]
    let bin = r"C:\Windows\System32\curl.exe";
    #[cfg(not(windows))]
    let bin = "curl";
    let mut cmd = std::process::Command::new(bin);
    cmd.args(curl_transport_argv(is_xhr));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    crate::net_guard::before_request(&url)?;
    let out = run_curl_with_config_stdin(&mut cmd, &config)?;
    if !out.status.success() {
        return Err(format!("curl 请求失败（退出码 {:?}）", out.status.code()));
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    let (body, meta) = raw
        .rsplit_once("\n__CURL_META__")
        .ok_or("curl 未返回状态信息")?;
    let (status, retry) = meta.split_once('\t').ok_or("curl 响应状态格式错误")?;
    let status = status
        .trim()
        .parse::<u16>()
        .map_err(|_| "curl 状态码无效")?;
    if crate::net_guard::after_response(&url, status, Some(retry.trim())) {
        return Err("HTTP 429：已进入全局冷却".into());
    }
    if body.len() > MAX_HTML {
        return Err("响应内容过大".into());
    }
    Ok((body.to_string(), url, status))
}

/// 拉取页面以刷新服务端 Cookie 并读取 meta csrf-token。
fn fresh_csrf(engine: &mut HttpEngine, page_url: &str) -> Result<(String, String), String> {
    let (html, _) = engine.page(page_url, None, false)?;
    let doc = scraper::Html::parse_document(&html);
    let cs = doc
        .select(&scraper::Selector::parse("meta[name='csrf-token']").unwrap())
        .next()
        .and_then(|e| e.value().attr("content"))
        .unwrap_or("")
        .to_string();
    if cs.trim().is_empty() {
        return Err("页面未提供 CSRF 令牌，请检查登录状态".into());
    }
    Ok((cs, engine.cookie_header()))
}

fn verify_mutation(body: &str, status: u16, final_url: &str) -> Result<(), String> {
    if !(200..300).contains(&status) {
        return Err(format!("提交失败，服务器返回 HTTP {status}"));
    }
    if let Some(msg) = detect_block_reason(body, final_url) {
        return Err(msg);
    }
    let lower = body.trim_start().to_ascii_lowercase();
    if lower.starts_with("<!doctype")
        || lower.starts_with("<html")
        || lower.contains("type=\"password\"")
    {
        return Err("服务器返回网页，无法确认操作是否成功，请刷新后核实".into());
    }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(body) {
        if ["success", "ok"]
            .iter()
            .any(|k| v[*k].as_bool() == Some(false))
            || v["error"].as_str().is_some_and(|s| !s.is_empty())
        {
            return Err(v["message"]
                .as_str()
                .or_else(|| v["error"].as_str())
                .unwrap_or("服务器拒绝了操作")
                .chars()
                .take(160)
                .collect());
        }
    }
    Ok(())
}

fn parse_cloud_mutation_body(body: &str, status: u16) -> Result<String, String> {
    verify_mutation(body, status, "")?;
    if status == 204 {
        return Ok("操作成功".into());
    }
    let v: serde_json::Value = serde_json::from_str(body)
        .map_err(|_| "服务器未返回可确认的操作结果，请刷新后核实".to_string())?;
    let msg = v["message"].as_str().unwrap_or("").trim();
    if v["success"].as_bool() != Some(true) && v["ok"].as_bool() != Some(true) && msg.is_empty() {
        return Err("服务器未确认操作成功，请刷新后核实".into());
    }
    Ok(if msg.is_empty() {
        "操作成功".into()
    } else {
        msg.chars().take(160).collect()
    })
}

/// 解析 `/v/{id}/magnet_submissions` 的响应：前端控制器读取 `{ ok, message }`。
fn parse_magnet_submission_body(body: &str, status: u16) -> Result<String, String> {
    if status == 401 {
        return Err("登录态已失效，请重新导入 Cookie 后再提交".to_string());
    }
    let v: serde_json::Value = serde_json::from_str(body).map_err(|_| {
        if status == 403 || status == 503 {
            "请求被 Cloudflare 拦截（HTTP 403/503），请稍后重试".to_string()
        } else {
            format!(
                "服务器返回非 JSON（HTTP {status}）：{}",
                body.chars().take(120).collect::<String>()
            )
        }
    })?;
    let ok = v
        .get("ok")
        .and_then(|x| x.as_bool())
        .or_else(|| v.get("success").and_then(|x| x.as_bool()))
        .unwrap_or(false);
    let msg = v.get("message").and_then(|x| x.as_str()).unwrap_or(if ok {
        "已提交"
    } else {
        "提交失败"
    });
    if ok && (200..300).contains(&status) {
        Ok(msg.to_string())
    } else {
        Err(msg.to_string())
    }
}

/// 网页接口可使用站内会话，实际媒体由外部程序匿名拉取。
fn preview_media(
    engine: &mut HttpEngine,
    page: &str,
    api: &str,
) -> Result<(String, String), String> {
    let detail = trusted_detail(&engine.base, page)?;
    let initial = http_url(&resolve_url(&engine.base, api))?;
    if [".mp4", ".m3u8", ".webm"]
        .iter()
        .any(|ext| initial.path().to_ascii_lowercase().ends_with(ext))
    {
        return Ok((detail, initial.into()));
    }
    let mut api = site_url(&engine.base, api)?;
    if api.contains("preview_url") {
        let (html, _) = engine.page(&detail, None, false)?;
        let doc = scraper::Html::parse_document(&html);
        let sel = scraper::Selector::parse(
            "[data-movie-detail-target='previewVideo'][data-url], video[data-url*='preview_url']",
        )
        .unwrap();
        if let Some(raw) = doc
            .select(&sel)
            .next()
            .and_then(|e| e.value().attr("data-url"))
        {
            api = site_url(&engine.base, raw)?;
        }
    }
    let (body, _) = engine.page(&api, Some(&detail), true)?;
    let v: serde_json::Value =
        serde_json::from_str(&body).map_err(|_| "预览接口返回格式错误".to_string())?;
    let raw = v["url"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("预览接口未提供媒体地址")?;
    let media = http_url(&resolve_url(&engine.base, raw))?;
    Ok((detail, media.into()))
}

fn find_ffmpeg() -> Option<std::path::PathBuf> {
    if let Ok(out) = std::process::Command::new("where.exe")
        .arg("ffmpeg.exe")
        .output()
    {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout);
            if let Some(first) = s.lines().next() {
                let p = std::path::PathBuf::from(first.trim());
                if p.exists() {
                    return Some(p);
                }
            }
        }
    }
    let known = r"C:\Tools\ffmpeg_bin\ffmpeg-8.1.1-essentials_build\bin\ffmpeg.exe";
    if std::path::Path::new(known).exists() {
        return Some(std::path::PathBuf::from(known));
    }
    None
}

fn read_cached_html(path: &std::path::Path) -> Result<String, String> {
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    String::from_utf8(crate::http_safety::read_limited(file, MAX_HTML)?).map_err(|e| e.to_string())
}

fn cache_key(prefix: &str, url: &str) -> String {
    let h: u64 = url.bytes().fold(14695981039346656037u64, |acc, b| {
        (acc ^ b as u64).wrapping_mul(1099511628211)
    });
    format!("{prefix}_{h:016x}.html")
}

fn post_review(
    base_url: &str,
    cookie: &str,
    proxy: &str,
    detail_url: &str,
    action: &str,
) -> Result<String, String> {
    let mut engine = HttpEngine::new(proxy, 25, base_url, cookie)?;
    let detail_url = trusted_detail(base_url, detail_url)?;
    let (csrf, ch) = fresh_csrf(&mut engine, &detail_url)?;
    let action_url = match action {
        "want_to_watch" => format!("{}/reviews/want_to_watch", detail_url.trim_end_matches('/')),
        "watched" => format!("{}/reviews/watched", detail_url.trim_end_matches('/')),
        _ => return Err("不支持的标记操作".into()),
    };

    let mut req = engine
        .client
        .post(&action_url)
        .header(REFERER, &detail_url)
        .header("X-CSRF-Token", &csrf)
        .header("X-Requested-With", "XMLHttpRequest")
        .header(ACCEPT, "application/json, text/javascript, */*; q=0.01")
        .form(&[("authenticity_token", csrf.as_str())]);
    if !ch.is_empty() {
        req = req.header(COOKIE, ch);
    }
    req = req.header("Origin", &engine.base);
    crate::net_guard::before_request(&action_url)?;
    let resp = req.send().map_err(|e| format!("提交失败：{e}"))?;
    let code = resp.status().as_u16();
    let retry_after = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok());
    if crate::net_guard::after_response(&action_url, code, retry_after) {
        return Err(format!(
            "标记操作触发 HTTP 429 限流（Retry-After={retry_after:?}），已进入全局冷却"
        ));
    }
    let final_url = resp.url().to_string();
    let body = response_text(resp, MAX_JSON)?;
    verify_mutation(&body, code, &final_url)?;
    Ok(match action {
        "want_to_watch" => "已标记「想看」并同步到 JavDB",
        _ => "已标记「看过」并同步到 JavDB",
    }
    .to_string())
}

fn test_network(base_url: &str, proxy: &str, cookie: &str) -> Result<String, String> {
    web_base(base_url)?;
    let client = pooled_client(proxy, 20, CHROME_UA, true)?;

    let ip = client
        .get("https://api.ipify.org")
        .send()
        .and_then(|r| r.text())
        .unwrap_or_else(|e| format!("获取失败({e})"));

    let mut req = client.get(base_url.trim_end_matches('/'));
    if !cookie.is_empty() {
        req = req.header(COOKIE, cookie);
    }
    crate::net_guard::before_request(base_url)?;
    let resp = req.send().map_err(|e| format!("JavDB 请求失败：{e}"))?;
    let code = resp.status().as_u16();
    let retry_after = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok());
    if crate::net_guard::after_response(base_url, code, retry_after) {
        return Err(format!(
            "JavDB 请求触发 HTTP 429 限流（Retry-After={retry_after:?}），已进入全局冷却"
        ));
    }
    let final_url = resp.url().to_string();
    if !resp.status().is_success() {
        return Err(format!("站点返回 HTTP {code}"));
    }
    let text = response_text(resp, MAX_HTML)?;
    if let Some(msg) = detect_block_reason(&text, &final_url) {
        return Err(format!("出口 IP = {ip}，但 JavDB 仍受限：{msg}"));
    }
    let count = parse_list_page(&text, &final_url, 1).items.len();
    Ok(format!(
        "出口 IP：{ip} · 站点 HTTP {code} · 本页解析到 {count} 部影片"
    ))
}

pub fn spawn_worker(timeout_secs: u64) -> (Sender<WorkerCmd>, Receiver<WorkerEvent>) {
    spawn_worker_inner(timeout_secs, None)
}

pub(crate) fn spawn_ui_worker(
    timeout_secs: u64,
    ctx: &egui::Context,
) -> (Sender<WorkerCmd>, Receiver<WorkerEvent>) {
    spawn_worker_inner(timeout_secs, Some(ctx.clone()))
}

fn spawn_worker_inner(
    timeout_secs: u64,
    image_ctx: Option<egui::Context>,
) -> (Sender<WorkerCmd>, Receiver<WorkerEvent>) {
    let (cmd_tx, cmd_rx) = mpsc::channel::<WorkerCmd>();
    let (ev_tx, ev_rx) = mpsc::channel::<WorkerEvent>();
    let tunnel_mgr = Arc::new(Mutex::new(SshTunnel::new(TunnelConfig::default())));

    thread::Builder::new()
        .name("javdb-http-worker".into())
        .spawn(move || {
            let mut engine_opt: Option<HttpEngine> = None;
            let mut last_req = Instant::now() - Duration::from_secs(5);

            let ensure_engine = |engine_opt: &mut Option<HttpEngine>, proxy: &str, base: &str, cookie: &str| -> Result<(), String> {
                let origin = web_base(base)?.origin().ascii_serialization();
                let need_new = engine_opt
                    .as_ref()
                    .map(|e| e.proxy_key != proxy.trim() || e.base != origin || e.original_cookie != cookie)
                    .unwrap_or(true);
                if need_new {
                    *engine_opt = Some(HttpEngine::new(proxy, timeout_secs, base, cookie)?);
                }
                Ok(())
            };

            while let Ok(cmd) = cmd_rx.recv() {
                match cmd {
                    WorkerCmd::FetchAppMovies { request_id, query, base_url, proxy, tunnel } => {
                        let res = (|| {
                            let eff = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                            let proxy_for_api = eff.as_str();
                            match query {
                                AppMovieQuery::Recommend { period } => {
                                    let (p, items) = app_api::fetch_recommend(period, &base_url, proxy_for_api)?;
                                    let periods = app_api::fetch_recommend_periods(proxy_for_api);
                                    Ok((p, (items, false), periods, format!("每周精选推荐 · 第 {p} 期")))
                                }
                                AppMovieQuery::Latest { filter, page } => {
                                    let (items, has_next) = app_api::fetch_latest(&filter, page, &base_url, proxy_for_api)?;
                                    Ok((0, (items, has_next), Vec::new(), format!("App 最新片库 · 第 {page} 页")))
                                }
                            }
                        })();
                        match res {
                            Ok((p, (items, has_next), periods, title)) => {
                                let _ = ev_tx.send(WorkerEvent::AppMoviesLoaded {
                                    request_id,
                                    period: p,
                                    periods,
                                    title,
                                    result: Ok((items, has_next)),
                                });
                            }
                            Err(e) => {
                                let _ = ev_tx.send(WorkerEvent::AppMoviesLoaded {
                                    request_id,
                                    period: 0,
                                    periods: Vec::new(),
                                    title: String::new(),
                                    result: Err(e),
                                });
                            }
                        }
                    }

                    WorkerCmd::FetchActors { request_id, query, proxy, tunnel } => {
                        let res = (|| {
                            let eff = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                            let pa = eff.as_str();
                            match query {
                                ActorQuery::Groups => Ok(ActorsPayload::Groups(app_api::fetch_actors_groups(pa)?)),
                                ActorQuery::List { actor_type, page } => Ok(ActorsPayload::List(app_api::fetch_actors_list(&actor_type, page, pa)?)),
                            }
                        })();
                        let _ = ev_tx.send(WorkerEvent::ActorsLoaded { request_id, result: res });
                    }

                    WorkerCmd::FetchActorDetail { request_id, id, proxy, tunnel } => {
                        let res = (|| {
                            let eff = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                            let pa = eff.as_str();
                            app_api::fetch_actor_bio(&id, pa)
                        })();
                        let _ = ev_tx.send(WorkerEvent::ActorDetailLoaded { request_id, result: res });
                    }

                    WorkerCmd::FetchRelatedLists { movie_id, movie_url, proxy, tunnel } => {
                        let res = (|| {
                            let eff = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                            let pa = eff.as_str();
                            app_api::fetch_related_lists(&movie_id, pa)
                        })();
                        let _ = ev_tx.send(WorkerEvent::RelatedListsLoaded { movie_url, result: res });
                    }

                    WorkerCmd::FetchStartupMeta { proxy, tunnel } => {
                        let ev_tx = ev_tx.clone();
                        let tunnel_mgr = tunnel_mgr.clone();
                        thread::spawn(move || {
                            // 始终使用有效代理（隧道开启时出错则不直连；未开隧道时使用手动 proxy）
                            let pa = match resolve_proxy(&tunnel_mgr, &tunnel, &proxy) {
                                Ok(p) => p,
                                Err(_) => return,
                            };
                            let (hot, mk, domains) = app_api::fetch_startup_meta(&pa);
                            let _ = ev_tx.send(WorkerEvent::StartupMetaLoaded {
                                hot_keywords: hot,
                                magnet_keywords: mk,
                                official_domains: domains,
                            });
                        });
                    }

                    WorkerCmd::ExportPreviewMp4 { preview_api_url, detail_url, code, base_url, cookie, proxy, tunnel } => {
                        let res = (|| {
                            let eff_proxy = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                            let mut engine = HttpEngine::new(&eff_proxy, 25, &base_url, &cookie)?;
                            let (detail_url, m3u8_url) = preview_media(&mut engine, &detail_url, &preview_api_url)?;

                            let home = std::env::var_os("USERPROFILE").ok_or("找不到用户目录")?;
                            let out_dir = std::path::PathBuf::from(home).join("Downloads").join("JavDB_previews");
                            std::fs::create_dir_all(&out_dir).map_err(|e| format!("无法创建预览目录：{e}"))?;
                            let safe_code: String = code.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
                            let out_file = out_dir.join(format!("{safe_code}_preview.mp4"));

                            let ffmpeg_bin = find_ffmpeg();
                            let ffmpeg_bin = ffmpeg_bin.ok_or_else(|| "未找到 ffmpeg（请在 PATH 或 C:\\Tools\\ffmpeg_bin 中安装）".to_string())?;

                            // 限制远端播放列表可使用的协议。禁止读取本地文件，禁止在参数中传递登录凭据。
                            let mut cmd = std::process::Command::new(&ffmpeg_bin);
                            cmd.arg("-n").arg("-nostdin").arg("-loglevel").arg("error")
                                .arg("-protocol_whitelist").arg("http,https,tcp,tls,crypto")
                                .arg("-user_agent").arg(CHROME_UA)
                                .arg("-headers").arg(format!("Referer: {detail_url}\r\n"));
                            if !eff_proxy.trim().is_empty() {
                                cmd.env("http_proxy", &eff_proxy).env("https_proxy", &eff_proxy);
                            }
                            cmd.arg("-i").arg(&m3u8_url)
                                .arg("-c").arg("copy")
                                .arg(&out_file)
                                .stdin(std::process::Stdio::null())
                                .stdout(std::process::Stdio::null())
                                .stderr(std::process::Stdio::piped());
                            #[cfg(target_os = "windows")]
                            {
                                use std::os::windows::process::CommandExt;
                                cmd.creation_flags(0x0800_0000);
                            }
                            let out = cmd.output().map_err(|e| format!("运行 ffmpeg 失败：{e}"))?;
                            if out.status.success() && out_file.exists() {
                                if let Ok(idx) = crate::sqlite_index::LocalIndex::open_default() {
                                    let _ = idx.upsert_preview(&code, "", &out_file.to_string_lossy());
                                }
                                Ok(format!("预览 MP4 已保存到 {}", out_file.display()))
                            } else {
                                Err(format!("ffmpeg 导出失败（退出码 {:?}），请检查磁盘空间、同名文件及预览地址", out.status.code()))
                            }
                        })();
                        let _ = ev_tx.send(WorkerEvent::PreviewMp4Exported { result: res });
                    }

                    WorkerCmd::EnsureTunnel { tunnel } => {
                        let res = resolve_proxy(&tunnel_mgr, &tunnel, "");
                        match res {
                            Ok(p) => {
                                let _ = ev_tx.send(WorkerEvent::TunnelStatus {
                                    running: true,
                                    detail: format!("RackNerd SSH 隧道运行中 ({p})"),
                                });
                            }
                            Err(e) => {
                                let _ = ev_tx.send(WorkerEvent::TunnelStatus {
                                    running: false,
                                    detail: e,
                                });
                            }
                        }
                    }
                    WorkerCmd::StopTunnel { tunnel } => {
                        if let Ok(mut g) = tunnel_mgr.lock() {
                            let mut stopped_cfg = tunnel;
                            stopped_cfg.enabled = false;
                            let _ = g.set_config(stopped_cfg);
                            g.stop_owned();
                        }
                        let _ = ev_tx.send(WorkerEvent::TunnelStatus {
                            running: false,
                            detail: "RackNerd 隧道已关闭（切回直连或手动代理）".to_string(),
                        });
                    }
                    WorkerCmd::TestNetwork {
                        base_url,
                        proxy,
                        tunnel,
                        cookie,
                    } => {
                        let res = (|| {
                            let effective = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                            test_network(&base_url, &effective, &cookie)
                        })();
                        let _ = ev_tx.send(WorkerEvent::NetworkTested { result: res });
                    }

                    WorkerCmd::FetchReviews {
                        base_url,
                        movie_url,
                        page_url,
                        cookie,
                        proxy,
                        tunnel,
                    } => {
                        let append = page_url.contains("page=");
                        let res = (|| {
                            let effective_proxy = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                            let movie_url = trusted_detail(&base_url, &movie_url)?;
                            let page_url = site_url(&base_url, &page_url)?;
                            let pa = effective_proxy.as_str();
                            // 优先使用 App JSON 短评接口：真实用户名 + 看过部数 + limit=30 更多评论
                            if !append {
                                let mid = movie_url
                                    .split("/v/")
                                    .nth(1)
                                    .unwrap_or("")
                                    .trim_end_matches('/')
                                    .split('?')
                                    .next()
                                    .unwrap_or("")
                                    .to_string();
                                if !mid.is_empty() {
                                    if let Ok(items) = app_api::fetch_reviews_api(&mid, pa) {
                                        if !items.is_empty() {
                                            return Ok(ReviewsPage {
                                                items,
                                                next_page_url: None,
                                                notice: None,
                                            });
                                        }
                                    }
                                }
                            }
                            ensure_engine(&mut engine_opt, &effective_proxy, &base_url, &cookie)?;
                            let engine = engine_opt.as_mut().unwrap();
                            let (html, final_url) = engine.page(&page_url, Some(&movie_url), true)?;
                            Ok(parse_reviews(&html, &final_url))
                        })();
                        let _ = ev_tx.send(WorkerEvent::ReviewsLoaded {
                            movie_url,
                            append,
                            result: res,
                        });
                    }

                    WorkerCmd::LikeReview {
                        base_url,
                        like_url,
                        detail_url,
                        csrf,
                        cookie,
                        proxy,
                        tunnel,
                    } => {
                        let res = (|| {
                            let effective_proxy = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                            post_like_or_review(&base_url, &effective_proxy, &cookie, &detail_url, &csrf, &like_url, &[], true)
                        })();
                        let _ = ev_tx.send(WorkerEvent::ReviewActionDone {
                            message: res,
                            liked_url: Some(like_url),
                            refresh_reviews_for: None,
                        });
                    }

                    WorkerCmd::SubmitUserReview {
                        base_url,
                        detail_url,
                        csrf,
                        score,
                        content,
                        cookie,
                        proxy,
                        tunnel,
                    } => {
                        let post_url = format!("{}/reviews", detail_url.trim_end_matches('/'));
                        let form = vec![
                            ("video_review[score]".to_string(), score.to_string()),
                            ("video_review[content]".to_string(), content),
                            ("video_review[status]".to_string(), "watched".to_string()),
                        ];
                        let res = (|| {
                            let effective_proxy = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                            post_like_or_review(&base_url, &effective_proxy, &cookie, &detail_url, &csrf, &post_url, &form, false)
                        })();
                        let _ = ev_tx.send(WorkerEvent::ReviewActionDone {
                            message: res,
                            liked_url: None,
                            refresh_reviews_for: Some(detail_url),
                        });
                    }

                    WorkerCmd::FetchCloud {
                        request_id,
                        url,
                        base_url,
                        proxy,
                        tunnel,
                        cookie,
                    } => {
                        let res = (|| {
                            let effective_proxy = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                            ensure_engine(&mut engine_opt, &effective_proxy, &base_url, &cookie)?;
                            let engine = engine_opt.as_mut().unwrap();
                            let (html, final_url) = engine.page(&url, Some(&base_url), false)?;
                            if final_url.contains("/login") {
                                return Err("当前 Cookie 未登录或已失效，无法读取云端收藏。请在「设置与登录」更新 Cookie。".to_string());
                            }
                            if let Some(msg) = detect_block_reason(&html, &final_url) {
                                return Err(msg);
                            }
                            let page_num = url::Url::parse(&final_url)
                                .ok()
                                .and_then(|u| {
                                    u.query_pairs()
                                        .find(|(k, _)| k == "page")
                                        .and_then(|(_, v)| v.parse::<u32>().ok())
                                })
                                .unwrap_or(1);
                            Ok(parse_cloud_page(&html, &final_url, page_num))
                        })();
                        let _ = ev_tx.send(WorkerEvent::CloudLoaded { request_id, result: res });
                    }

                    WorkerCmd::FetchListOptions {
                        video_id,
                        detail_url,
                        base_url,
                        proxy,
                        tunnel,
                        cookie,
                    } => {
                        let res = (|| {
                            let effective_proxy = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                            ensure_engine(&mut engine_opt, &effective_proxy, &base_url, &cookie)?;
                            let engine = engine_opt.as_mut().unwrap();
                            let u = format!(
                                "{}/users/simple_lists?vid={}",
                                base_url.trim_end_matches('/'),
                                url::form_urlencoded::byte_serialize(video_id.as_bytes()).collect::<String>()
                            );
                            let (body, _final_url) = engine.page(&u, Some(&detail_url), true)?;
                            parse_simple_lists_json(&body)
                                .map_err(|e| format!("{e}（原始响应前 120 字：{}）", body.chars().take(120).collect::<String>()))
                        })();
                        let _ = ev_tx.send(WorkerEvent::ListOptionsLoaded { result: res });
                    }

                    WorkerCmd::CloudAction {
                        action,
                        cookie,
                        proxy,
                        tunnel,
                        base_url,
                    } => {
                        let res = (|| {
                            let effective_proxy = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                            ensure_engine(&mut engine_opt, &effective_proxy, &base_url, &cookie)?;
                            let base = base_url.trim_end_matches('/').to_string();
                            match &action {
                                CloudActionKind::ToggleList { video_id, list_id, checked } => {
                                    let page = format!("{base}/users/lists");
                                    let (cs, ck) = fresh_csrf(engine_opt.as_mut().unwrap(), &page)?;
                                    let body = serde_json::json!({"video_id": video_id, "checked": checked, "list_id": list_id}).to_string();
                                    let (b, st) = curl_json_post(&format!("{base}/users/save_video_to_list"), &effective_proxy, &ck, &cs, &page, &body)?;
                                    parse_cloud_mutation_body(&b, st)
                                }
                                CloudActionKind::RenameList { list_id, name } => {
                                    let page = format!("{base}/users/lists");
                                    let (cs, ck) = fresh_csrf(engine_opt.as_mut().unwrap(), &page)?;
                                    let body = serde_json::json!({"id": list_id, "name": name}).to_string();
                                    let (b, st) = curl_json_post(&format!("{base}/users/update_list"), &effective_proxy, &ck, &cs, &page, &body)?;
                                    parse_cloud_mutation_body(&b, st)
                                }
                                CloudActionKind::BatchRemove { batch_url, kind, list_id, ids } => {
                                    let page = if batch_url.is_empty() { format!("{base}/users/lists") } else { site_url(&base, batch_url)? };
                                    let clean_page = page.split('?').next().unwrap_or(&page).to_string();
                                    let (cs, ck) = fresh_csrf(engine_opt.as_mut().unwrap(), &clean_page)?;
                                    let body = serde_json::json!({"kind": kind, "list_id": list_id, "ids": ids}).to_string();
                                    let target_url = if batch_url.is_empty() { format!("{base}/users/batch_remove") } else { page.clone() };
                                    let (b, st) = curl_json_post(&target_url, &effective_proxy, &ck, &cs, &page, &body)?;
                                    parse_cloud_mutation_body(&b, st)
                                }
                                CloudActionKind::CreateList { name, video_id } => {
                                    if name.trim().is_empty() {
                                        return Err("清单名称不能为空".to_string());
                                    }
                                    let page = format!("{base}/users/lists");
                                    let (cs, ck) = fresh_csrf(engine_opt.as_mut().unwrap(), &page)?;
                                    let pairs = vec![
                                        ("list[name]".to_string(), name.trim().to_string()),
                                        ("video_id".to_string(), video_id.clone()),
                                        ("authenticity_token".to_string(), cs.clone()),
                                    ];
                                    let post_url = format!("{base}/lists/remote_create");
                                    let (b, final_url, st) = curl_transport(&post_url, &effective_proxy, &ck, Some(page.as_str()), true, Some(&pairs), Some(&cs))?;
                                    verify_mutation(&b, st, &final_url)?;
                                    parse_cloud_mutation_body(&b, st)
                                }
                            }
                        })();
                        let (refresh_options, refresh_cloud_page) = match &action {
                            CloudActionKind::ToggleList { .. } | CloudActionKind::CreateList { .. } => (true, false),
                            CloudActionKind::RenameList { .. } | CloudActionKind::BatchRemove { .. } => (false, true),
                        };
                        let _ = ev_tx.send(WorkerEvent::CloudActionDone {
                            result: res,
                            refresh_options,
                            refresh_cloud_page,
                        });
                    }

                    WorkerCmd::FetchList {
                        request_id,
                        target,
                        base_url,
                        proxy,
                        tunnel,
                        cookie,
                        force,
                    } => {
                        let res = (|| {
                            let effective_proxy = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                            let _ = ev_tx.send(WorkerEvent::TunnelStatus {
                                running: tunnel.enabled,
                                detail: if tunnel.enabled {
                                    format!("RackNerd 隧道已连接 ({effective_proxy})")
                                } else {
                                    "直连/手动代理".to_string()
                                },
                            });
                            ensure_engine(&mut engine_opt, &effective_proxy, &base_url, &cookie)?;
                            let elapsed = last_req.elapsed();
                            if elapsed < Duration::from_millis(350) {
                                thread::sleep(Duration::from_millis(350) - elapsed);
                            }
                            last_req = Instant::now();

                            let cache_dir = crate::config::default_data_dir().join("html_cache");
                            let _ = fs::create_dir_all(&cache_dir);
                            let target_url = match &target {
                                PageTarget::Url { href, .. } => site_url(&base_url, href)?,
                                _ => site_url(&base_url, &target.to_url(&base_url))?,
                            };
                            let engine = engine_opt.as_mut().unwrap();
                            // 缓存键区分出口代理，避免混用日本直连与 RackNerd 缓存
                            let cache_id = format!("{effective_proxy}|{target_url}");
                            let cpath = cache_dir.join(cache_key("public_list_v2", &cache_id));
                            if !force && engine.cacheable() && cpath.exists() {
                                let fresh = fs::metadata(&cpath)
                                    .and_then(|m| m.modified())
                                    .ok()
                                    .and_then(|t| t.elapsed().ok())
                                    .map(|d| d < Duration::from_secs(60))
                                    .unwrap_or(false);
                                if fresh {
                                    if let Ok(html) = read_cached_html(&cpath) {
                                        if detect_block_reason(&html, &target_url).is_none() {
                                            return Ok((html, target_url));
                                        }
                                    }
                                }
                            }
                            let (html, final_url) = engine.page(&target_url, Some(&base_url), false)?;
                            if let Some(msg) = detect_block_reason(&html, &final_url) {
                                return Err(msg);
                            }
                            if engine.cacheable() {
                                let _ = crate::config::atomic_write_text(&cpath, &html);
                            }
                            Ok((html, final_url))
                        })();

                        match res {
                            Ok((html, final_url)) => {
                                if matches!(target, PageTarget::Search { .. }) {
                                    let sr = parse_search_page(&html, &final_url, target.page_num());
                                    let _ = ev_tx.send(WorkerEvent::SearchResult {
                                        request_id,
                                        result: Ok(sr),
                                    });
                                } else {
                                    let mut lp = parse_list_page(&html, &final_url, target.page_num());
                                    if lp.items.is_empty() {
                                        if let Some(msg) = detect_block_reason(&html, &final_url) {
                                            let _ = ev_tx.send(WorkerEvent::ListResult {
                                                request_id,
                                                result: Err(msg),
                                            });
                                            continue;
                                        }
                                        lp.heading = format!("{}（本页暂无影片卡片）", lp.heading);
                                    }
                                    let _ = ev_tx.send(WorkerEvent::ListResult {
                                        request_id,
                                        result: Ok(lp),
                                    });
                                }
                            }
                            Err(e) => {
                                if matches!(target, PageTarget::Search { .. }) {
                                    let _ = ev_tx.send(WorkerEvent::SearchResult {
                                        request_id,
                                        result: Err(e),
                                    });
                                } else {
                                    let _ = ev_tx.send(WorkerEvent::ListResult {
                                        request_id,
                                        result: Err(e),
                                    });
                                }
                            }
                        }
                    }

                    WorkerCmd::FetchDetail {
                        request_id,
                        url,
                        cookie,
                        proxy,
                        tunnel,
                        base_url,
                        force,
                    } => {
                        let res = (|| {
                            let effective_proxy = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                            ensure_engine(&mut engine_opt, &effective_proxy, &base_url, &cookie)?;
                            let cache_dir = crate::config::default_data_dir().join("html_cache");
                            let _ = fs::create_dir_all(&cache_dir);
                            let engine = engine_opt.as_mut().unwrap();
                            let url = site_url(&base_url, &url)?;
                            let cpath = cache_dir.join(cache_key("public_detail_v2", &format!("{effective_proxy}|{url}")));
                            if !force && engine.cacheable() && cpath.exists() {
                                let fresh = fs::metadata(&cpath)
                                    .and_then(|m| m.modified())
                                    .ok()
                                    .and_then(|t| t.elapsed().ok())
                                    .map(|d| d < Duration::from_secs(300))
                                    .unwrap_or(false);
                                if fresh {
                                    if let Ok(html) = read_cached_html(&cpath) {
                                        if let Ok(d) = parse_movie_detail(&html, &url) {
                                            return Ok((d, true));
                                        }
                                    }
                                }
                            }
                            let (html, final_url) = engine.page(&url, Some(&base_url), false)?;
                            let detail = parse_movie_detail(&html, &final_url)?;
                            if engine.cacheable() {
                                let _ = crate::config::atomic_write_text(&cpath, &html);
                            }
                            Ok((detail, false))
                        })();
                        let (detail_res, cached) = match res {
                            Ok((d, c)) => (Ok(d), c),
                            Err(e) => (Err(e), false),
                        };
                        let _ = ev_tx.send(WorkerEvent::DetailResult {
                            request_id,
                            detail: detail_res,
                            from_cache: cached,
                        });
                    }

                    WorkerCmd::FetchImage {
                        url, proxy, tunnel, generation, base_url, cache_dir, cache_key, watermark_free, image_endpoint,
                    } => {
                        images::queue(images::ImageJob {
                            url, proxy, tunnel, generation, base_url, cache_dir, cache_key, watermark_free, image_endpoint,
                            tunnel_mgr: tunnel_mgr.clone(), events: ev_tx.clone(), ctx: image_ctx.clone(),
                        });
                    }

                    WorkerCmd::CheckSession {
                        request_id,
                        base_url,
                        cookie,
                        proxy,
                        tunnel,
                    } => {
                        let res = (|| {
                            let effective_proxy = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                            ensure_engine(&mut engine_opt, &effective_proxy, &base_url, &cookie)?;
                            let engine = engine_opt.as_mut().unwrap();
                            let u = format!("{}/users/profile", base_url.trim_end_matches('/'));
                            let (html, final_url) = engine.page(&u, None, false)?;
                            if let Some(msg) = detect_block_reason(&html, &final_url) {
                                return Err(msg);
                            }
                            parse_profile(&html).ok_or_else(|| {
                                "未能从个人资料页读取用户名：Cookie 未登录或已过期。".to_string()
                            })
                        })();
                        let _ = ev_tx.send(WorkerEvent::SessionChecked { request_id, result: res });
                    }

                    WorkerCmd::PostReview {
                        base_url,
                        detail_url,
                        action,
                        cookie,
                        proxy,
                        tunnel,
                    } => {
                        let res = (|| {
                            let effective_proxy = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                            post_review(&base_url, &cookie, &effective_proxy, &detail_url, &action)
                        })();
                        let _ = ev_tx.send(WorkerEvent::ReviewPosted { result: res });
                    }

                    WorkerCmd::PollSubscriptions {
                        subs,
                        base_url,
                        cookie,
                        proxy,
                        tunnel,
                    } => {
                        // 单独线程执行，避免长时间占用主工作线程
                        let ev_tx = ev_tx.clone();
                        let tunnel_mgr = tunnel_mgr.clone();
                        thread::spawn(move || {
                            let mut outcomes: Vec<(String, Result<Vec<MovieSummary>, String>)> = Vec::new();
                            let eff = match resolve_proxy(&tunnel_mgr, &tunnel, &proxy) {
                                Ok(p) => p,
                                Err(e) => {
                                    for (id, _) in subs {
                                        outcomes.push((id, Err(e.clone())));
                                    }
                                    let _ = ev_tx.send(WorkerEvent::SubscriptionsPolled { outcomes });
                                    return;
                                }
                            };
                            let mut engine = match HttpEngine::new(&eff, 25, &base_url, &cookie) {
                                Ok(e) => e,
                                Err(e) => {
                                    for (id, _) in subs {
                                        outcomes.push((id, Err(e.clone())));
                                    }
                                    let _ = ev_tx.send(WorkerEvent::SubscriptionsPolled { outcomes });
                                    return;
                                }
                            };
                            let base = base_url.trim_end_matches('/').to_string();
                            for (sub_id, href) in subs {
                                let res = (|| {
                                    let url = site_url(&base, &href)?;
                                    let (html, final_url) = engine.page(&url, Some(&base), false)?;
                                    if final_url.contains("/login") {
                                        return Err("登录态失效：请在「设置与登录」更新 Cookie".to_string());
                                    }
                                    if let Some(msg) = detect_block_reason(&html, &final_url) {
                                        return Err(msg);
                                    }
                                    let lp = parse_list_page(&html, &final_url, 1);
                                    if lp.items.is_empty() {
                                        if let Some(msg) = detect_block_reason(&html, &final_url) {
                                            return Err(msg);
                                        }
                                        return Err("本页没有影片（链接可能已失效或该条目暂无作品）".to_string());
                                    }
                                    Ok(lp.items)
                                })();
                                outcomes.push((sub_id, res));
                                // 温和限速，避免短时间大量请求触发风控
                                thread::sleep(Duration::from_millis(350));
                            }
                            let _ = ev_tx.send(WorkerEvent::SubscriptionsPolled { outcomes });
                        });
                    }

                    WorkerCmd::PollSubscriptionsPaged {
                        targets,
                        base_url,
                        cookie,
                        proxy,
                        tunnel,
                    } => {
                        let ev_tx = ev_tx.clone();
                        let tunnel_mgr = tunnel_mgr.clone();
                        thread::spawn(move || {
                            // 风控冷却期直接跳过本轮自动轮询
                            if let Err(e) = crate::net_guard::background_gate() {
                                let outcomes = targets.into_iter().map(|t| (t.sub_id, Err(e.clone()))).collect();
                                let _ = ev_tx.send(WorkerEvent::SubscriptionsPolled { outcomes });
                                return;
                            }
                            let mut outcomes: Vec<(String, Result<Vec<MovieSummary>, String>)> = Vec::new();
                            let eff = match resolve_proxy(&tunnel_mgr, &tunnel, &proxy) {
                                Ok(p) => p,
                                Err(e) => {
                                    for t in targets {
                                        outcomes.push((t.sub_id, Err(e.clone())));
                                    }
                                    let _ = ev_tx.send(WorkerEvent::SubscriptionsPolled { outcomes });
                                    return;
                                }
                            };
                            let mut engine = match HttpEngine::new(&eff, 25, &base_url, &cookie) {
                                Ok(e) => e,
                                Err(e) => {
                                    for t in targets {
                                        outcomes.push((t.sub_id, Err(e.clone())));
                                    }
                                    let _ = ev_tx.send(WorkerEvent::SubscriptionsPolled { outcomes });
                                    return;
                                }
                            };
                            let base = base_url.trim_end_matches('/').to_string();
                            for t in targets {
                                let res = (|| -> Result<Vec<MovieSummary>, String> {
                                    let mut collected: Vec<MovieSummary> = Vec::new();
                                    let mut seen_this: std::collections::HashSet<String> = t.known_ids.clone();
                                    let mut page = 1u32;
                                    loop {
                                        // HttpEngine::page 统一调用限速器。
                                        // 第一页沿用原 href；后续页用 adjust_page_param 替换 page 参数
                                        let page_href = if page == 1 {
                                            t.href.clone()
                                        } else {
                                            adjust_page_param(&t.href, page)
                                        };
                                        let url = site_url(&base, &page_href)?;
                                        let (html, final_url) = engine.page(&url, Some(&base), false)?;
                                        if final_url.contains("/login") {
                                            return Err("登录态失效：请在「设置与登录」更新 Cookie".to_string());
                                        }
                                        if let Some(msg) = detect_block_reason(&html, &final_url) {
                                            return Err(msg);
                                        }
                                        let lp = parse_list_page(&html, &final_url, page);
                                        if page == 1 && lp.items.is_empty() {
                                            return Err("本页没有影片（链接可能已失效或该条目暂无作品）".to_string());
                                        }
                                        let more = crate::subs::should_fetch_next_page(
                                            t.initialized,
                                            page,
                                            t.max_pages,
                                            &lp.items,
                                            &seen_this,
                                        );
                                        for m in &lp.items {
                                            if !m.id.is_empty() {
                                                seen_this.insert(m.id.clone());
                                            }
                                        }
                                        collected.extend(lp.items);
                                        if !more {
                                            break;
                                        }
                                        page += 1;
                                        thread::sleep(Duration::from_millis(650));
                                    }
                                    Ok(collected)
                                })();
                                outcomes.push((t.sub_id, res));
                                thread::sleep(Duration::from_millis(600));
                            }
                            let _ = ev_tx.send(WorkerEvent::SubscriptionsPolled { outcomes });
                        });
                    }

                    WorkerCmd::SubmitMagnet {
                        base_url,
                        detail_url,
                        link,
                        name,
                        size,
                        size_unit,
                        files_count,
                        cn,
                        hd,
                        cookie,
                        proxy,
                        tunnel,
                    } => {
                        let res = (|| {
                            let effective_proxy = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                            ensure_engine(&mut engine_opt, &effective_proxy, &base_url, &cookie)?;
                            let engine = engine_opt.as_mut().unwrap();
                            let detail_url = trusted_detail(&base_url, &detail_url)?;
                            let (csrf, ck) = fresh_csrf(engine, &detail_url)?;
                            let post_url = format!("{}/magnet_submissions", detail_url.trim_end_matches('/'));
                            let mut form: Vec<(String, String)> = vec![
                                ("link".to_string(), link.clone()),
                                ("name".to_string(), name.clone()),
                                ("size".to_string(), size.clone()),
                                ("size_unit".to_string(), size_unit.clone()),
                                ("files_count".to_string(), files_count.clone()),
                            ];
                            if cn {
                                form.push(("cn".to_string(), "1".to_string()));
                            }
                            if hd {
                                form.push(("hd".to_string(), "1".to_string()));
                            }
                            let (body, _final_url, status) = curl_transport(
                                &post_url,
                                &effective_proxy,
                                &ck,
                                Some(&detail_url),
                                true,
                                Some(&form),
                                Some(&csrf),
                            )?;
                            parse_magnet_submission_body(&body, status)
                        })();
                        let _ = ev_tx.send(WorkerEvent::MagnetSubmitted { result: res });
                    }

                    WorkerCmd::SendToDownloader {
                        magnet,
                        code,
                        title,
                        download,
                    } => {
                        let ev_tx = ev_tx.clone();
                        thread::spawn(move || {
                            let res = crate::download::add_magnet(&download, &magnet, &code, &title);
                            let _ = ev_tx.send(WorkerEvent::DownloaderAction { result: res });
                        });
                    }

                    WorkerCmd::RefreshDownloads { download, image_dir } => {
                        let ev_tx = ev_tx.clone();
                        thread::spawn(move || {
                            let res = (|| {
                                let index = crate::sqlite_index::LocalIndex::open_default()?;
                                crate::download::refresh_downloads(&download, &index, &image_dir)
                            })();
                            let _ = ev_tx.send(WorkerEvent::DownloadsRefreshed { result: res });
                        });
                    }

                    WorkerCmd::ControlDownloads { download, action, items } => {
                        let ev_tx = ev_tx.clone();
                        thread::spawn(move || {
                            let mut removed = Vec::new();
                            let result = crate::download::control_downloads_tracked(&download, action, &items, &mut removed);
                            let _ = ev_tx.send(WorkerEvent::DownloadsControlled { result, removed });
                        });
                    }

                    WorkerCmd::AutoDownloadBatch { items, base_url, cookie, proxy, tunnel, download } => {
                        let ev_tx = ev_tx.clone();
                        let tunnel_mgr = tunnel_mgr.clone();
                        thread::spawn(move || {
                            let retry_cfg = crate::config::load_config().auto_download;
                            if retry_cfg.enabled {
                                if let Err(e) = crate::net_guard::background_gate() {
                                    let results = items.into_iter().map(|it| (it.movie.id, it.movie.code, "retry_wait".to_string(), e.clone())).collect();
                                    let _ = ev_tx.send(WorkerEvent::AutoDownloadFinished { results, sent_magnets: Vec::new() });
                                    return;
                                }
                            }
                            let mut results: Vec<(String, String, String, String)> = Vec::new();
                            let mut sent_magnets: Vec<(String, String, String, String, String)> = Vec::new();
                            let eff = match resolve_proxy(&tunnel_mgr, &tunnel, &proxy) {
                                Ok(p) => p,
                                Err(e) => {
                                    for it in &items {
                                        results.push((it.movie.id.clone(), it.movie.code.clone(), "error".into(), e.clone()));
                                    }
                                    let _ = ev_tx.send(WorkerEvent::AutoDownloadFinished { results, sent_magnets });
                                    return;
                                }
                            };
                            let mut engine = match HttpEngine::new(&eff, 25, &base_url, &cookie) {
                                Ok(e) => e,
                                Err(e) => {
                                    for it in &items {
                                        results.push((it.movie.id.clone(), it.movie.code.clone(), "error".into(), e.clone()));
                                    }
                                    let _ = ev_tx.send(WorkerEvent::AutoDownloadFinished { results, sent_magnets });
                                    return;
                                }
                            };
                            for it in &items {
                                let r: Result<(String, String), String> = (|| {
                                    let url = trusted_detail(&base_url, &it.detail_url)?;
                                    let (html, final_url) = engine.page(&url, Some(&base_url), false)?;
                                    if final_url.contains("/login") {
                                        return Err("Cookie 未登录，无法读取磁链".into());
                                    }
                                    let d = parse_movie_detail(&html, &final_url)?;
                                    let (best, q) = crate::autodl::choose_best_magnet_filtered(&it.rule, &d.magnets, Some(&retry_cfg))?;
                                    if !best.url.to_ascii_lowercase().starts_with("magnet:") {
                                        return Err("筛选结果不是有效的 magnet 链接，已跳过发送".into());
                                    }
                                    crate::download::add_magnet(&download, &best.url, &it.movie.code, &it.movie.title)?;
                                    let key = crate::quality::magnet_key(&best.url);
                                    sent_magnets.push((key, best.url.clone(), it.movie.code.clone(), it.movie.title.clone(), it.movie.id.clone()));
                                    Ok((format!("已发送「{}」（{}）", best.name, q.summary()), best.url.clone()))
                                })();
                                match r {
                                    Ok((msg, magnet_url)) => {
                                        results.push((it.movie.id.clone(), it.movie.code.clone(), "sent".into(), msg));
                                        if let Ok(idx) = crate::sqlite_index::LocalIndex::open_default() {
                                            let _ = crate::autodl_retry::record_attempt_outcome(
                                                &idx, &it.movie.id, &it.movie.code, &it.sub_id, &it.sub_label, &magnet_url, true, "已发送到下载器", &retry_cfg,
                                                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0),
                                            );
                                        }
                                    }
                                    Err(e) => {
                                        let mut status = if e.contains("没有满足") || e.contains("暂无磁链") { "skipped" } else { "error" }.to_string();
                                        if let Ok(idx) = crate::sqlite_index::LocalIndex::open_default() {
                                            let scheduled = crate::autodl_retry::record_attempt_outcome(
                                                &idx, &it.movie.id, &it.movie.code, &it.sub_id, &it.sub_label, "", false, &e, &retry_cfg,
                                                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0),
                                            );
                                            if scheduled {
                                                status = "retry_wait".into();
                                            }
                                        }
                                        results.push((it.movie.id.clone(), it.movie.code.clone(), status.into(), e.clone()));
                                    }
                                }
                                thread::sleep(Duration::from_millis(500));
                            }
                            let _ = ev_tx.send(WorkerEvent::AutoDownloadFinished { results, sent_magnets });
                        });
                    }

                    WorkerCmd::AppGetCaptcha { request_id, proxy, tunnel } => {
                        let ev_tx = ev_tx.clone();
                        let tunnel_mgr = tunnel_mgr.clone();
                        thread::spawn(move || {
                            let res = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)
                                .and_then(|eff| crate::app_auth::get_captcha(&eff));
                            let _ = ev_tx.send(WorkerEvent::AppCaptchaReady { request_id, result: res });
                        });
                    }

                    WorkerCmd::AppLogin { request_id, username, password, captcha_key, captcha, proxy, tunnel } => {
                        let ev_tx = ev_tx.clone();
                        let tunnel_mgr = tunnel_mgr.clone();
                        thread::spawn(move || {
                            let res = (|| {
                                let eff = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                                let r = crate::app_auth::login_with_password(&username, &password, &captcha_key, &captcha, &eff)?;
                                Ok((r, username, password))
                            })();
                            let _ = ev_tx.send(WorkerEvent::AppLoginResult { request_id, result: res });
                        });
                    }

                    WorkerCmd::AppVerifyJwt { token, proxy, tunnel } => {
                        let ev_tx = ev_tx.clone();
                        let tunnel_mgr = tunnel_mgr.clone();
                        thread::spawn(move || {
                            let res = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)
                                .and_then(|eff| crate::app_auth::verify_jwt(&token, &eff));
                            let _ = ev_tx.send(WorkerEvent::AppJwtVerified { token, result: res });
                        });
                    }

                    WorkerCmd::AppJwtQuery { request_id, badge_only, jwt, query, proxy, tunnel } => {
                        let ev_tx = ev_tx.clone();
                        let tunnel_mgr = tunnel_mgr.clone();
                        thread::spawn(move || {
                            let cfg = crate::config::load_config();
                            let res = (|| {
                                if jwt.is_empty() {
                                    return Err("尚未登录 App JWT，请到「设置与登录 → App JWT 登录」登录".into());
                                }
                                let eff = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                                let wb = cfg.base_url.trim_end_matches('/');
                                use crate::app_auth as aa;
                                match &query {
                                    AppJwtQuery::Lucky => aa::fetch_lucky(&jwt, wb, &eff).map(AppJwtResult::Movies),
                                    AppJwtQuery::Rankings { kind, type_filter, period, page } => {
                                        aa::fetch_rankings(&jwt, kind, type_filter, period, *page, wb, &eff).map(AppJwtResult::Movies)
                                    }
                                    AppJwtQuery::Advanced { q, filter_by, sort_by, page } => {
                                        aa::fetch_advanced_search(&jwt, q, filter_by, sort_by, *page, wb, &eff).map(AppJwtResult::Movies)
                                    }
                                    AppJwtQuery::ReviewsFeed { kind, page } => {
                                        aa::fetch_reviews_feed(&jwt, kind, *page, &eff).map(AppJwtResult::Reviews)
                                    }
                                    AppJwtQuery::Notifications { page } => {
                                        aa::fetch_notifications(&jwt, *page, &eff)
                                            .map(|(items, more)| AppJwtResult::Notifications(items, more))
                                    }
                                    AppJwtQuery::ReadNotifications => {
                                        aa::read_all_notifications(&jwt, &eff).map(AppJwtResult::Message)
                                    }
                                    AppJwtQuery::PlaySources { movie_id } => {
                                        aa::fetch_play_sources(&jwt, movie_id, &eff).map(AppJwtResult::PlaySources)
                                    }
                                    AppJwtQuery::MayAlsoLike { movie_id } => {
                                        aa::fetch_may_also_like(&jwt, movie_id, wb, &eff).map(AppJwtResult::Movies)
                                    }
                                    AppJwtQuery::SearchMagnet { q, page } => {
                                        aa::fetch_search_magnet(&jwt, q, *page, wb, &eff).map(AppJwtResult::MagnetHits)
                                    }
                                    AppJwtQuery::FollowingTags => {
                                        aa::fetch_following_tags(&jwt, &eff).map(AppJwtResult::TagList)
                                    }
                                }
                            })();
                            let _ = ev_tx.send(WorkerEvent::AppJwtData { request_id, badge_only, result: res });
                        });
                    }

                    WorkerCmd::AppSearch { request_id, jwt, query, kind, movie_type, sort_by, filter_by, page, proxy, tunnel } => {
                        let ev_tx = ev_tx.clone();
                        let tunnel_mgr = tunnel_mgr.clone();
                        thread::spawn(move || {
                            let cfg = crate::config::load_config();
                            let wb = cfg.base_url.trim_end_matches('/').to_string();
                            let res = if jwt.is_empty() {
                                Err("尚未登录 App JWT，请到「设置与登录 → App JWT 登录」登录".to_string())
                            } else {
                                match resolve_proxy(&tunnel_mgr, &tunnel, &proxy) {
                                    Ok(eff) => crate::app_auth::fetch_search_v2(&jwt, &query, &kind, &movie_type, &sort_by, &filter_by, page, &wb, &eff),
                                    Err(e) => Err(e),
                                }
                            };
                            let _ = ev_tx.send(WorkerEvent::AppSearchResult { request_id, result: res });
                        });
                    }

                    WorkerCmd::AppPublicQuery { request_id, query, proxy, tunnel } => {
                        let ev_tx = ev_tx.clone();
                        let tunnel_mgr = tunnel_mgr.clone();
                        thread::spawn(move || {
                            let res = (|| {
                                let eff = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                                use crate::app_auth as aa;
                                match &query {
                                    AppPublicQuery::Articles { page } => aa::fetch_articles(*page, &eff)
                                        .map(|(a, m)| AppPublicResult::Articles(a, m)),
                                    AppPublicQuery::ArticleDetail { id } => aa::fetch_article_detail(id, &eff).map(AppPublicResult::Article),
                                    AppPublicQuery::Helps => aa::fetch_helps(&eff).map(AppPublicResult::Helps),
                                    AppPublicQuery::MagnetApps => aa::fetch_magnet_apps(&eff).map(AppPublicResult::MagnetApps),
                                    AppPublicQuery::Plans { version } => aa::fetch_plans(version, &eff).map(AppPublicResult::Plans),
                                }
                            })();
                            let _ = ev_tx.send(WorkerEvent::AppPublicData { request_id, result: res });
                        });
                    }

                    WorkerCmd::SyncCloudToIndex { base_url, cookie, proxy, tunnel, max_pages } => {
                        let ev_tx = ev_tx.clone();
                        let tunnel_mgr = tunnel_mgr.clone();
                        thread::spawn(move || {
                            let mut done_pages = 0u32;
                            let mut total_movies = 0usize;
                            let run = (|| -> Result<(), String> {
                                let eff = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                                let mut engine = HttpEngine::new(&eff, 25, &base_url, &cookie)?;
                                let idx = crate::sqlite_index::LocalIndex::open_default()?;
                                let base = base_url.trim_end_matches('/').to_string();
                                let sections: [(&str, &str); 3] = [
                                    ("云端想看", "/users/want_watch_videos"),
                                    ("云端看过", "/users/watched_videos"),
                                    ("云端近期浏览", "/users/recent_videos"),
                                ];
                                for (label, path) in sections {
                                    for page in 1..=max_pages.max(1) {
                                        let u = format!("{base}{path}?page={page}");
                                        let (html, final_url) = engine.page(&u, Some(&base), false)?;
                                        if final_url.contains("/login") {
                                            return Err("Cookie 未登录，无法同步云端收藏".into());
                                        }
                                        let cp = parse_cloud_page(&html, &final_url, page);
                                        if cp.movies.is_empty() {
                                            break;
                                        }
                                        idx.upsert_movies(&cp.movies, label)?;
                                        total_movies += cp.movies.len();
                                        done_pages += 1;
                                        let more = cp.next_href.is_some();
                                        let _ = ev_tx.send(WorkerEvent::CloudSyncProgress {
                                            done_pages, total_movies, finished: false,
                                            message: format!("正在同步 {label} 第 {page} 页…"),
                                        });
                                        if !more {
                                            break;
                                        }
                                        thread::sleep(Duration::from_millis(350));
                                    }
                                }
                                // 同步云端清单列表与每个清单内影片（前 10 个清单、每个前 5 页）
                                let (html, final_url) = engine.page(&format!("{base}/users/lists"), Some(&base), false)?;
                                let cp = parse_cloud_page(&html, &final_url, 1);
                                for list in cp.lists.into_iter().take(10) {
                                    let lname = list.name;
                                    let lid: String = url::form_urlencoded::byte_serialize(list.id.as_bytes()).collect();
                                    for page in 1..=max_pages.clamp(1, 5) {
                                        let u = format!("{base}/users/list_detail?id={lid}&page={page}");
                                        let (html, final_url) = engine.page(&u, Some(&base), false)?;
                                        let cp = parse_cloud_page(&html, &final_url, page);
                                        if cp.movies.is_empty() {
                                            break;
                                        }
                                        idx.upsert_movies(&cp.movies, &format!("清单:{lname}"))?;
                                        total_movies += cp.movies.len();
                                        done_pages += 1;
                                        let more = cp.next_href.is_some();
                                        let _ = ev_tx.send(WorkerEvent::CloudSyncProgress {
                                            done_pages, total_movies, finished: false,
                                            message: format!("正在同步清单「{lname}」第 {page} 页…"),
                                        });
                                        if !more {
                                            break;
                                        }
                                        thread::sleep(Duration::from_millis(350));
                                    }
                                }
                                Ok(())
                            })();
                            match run {
                                Ok(()) => {
                                    let _ = ev_tx.send(WorkerEvent::CloudSyncProgress {
                                        done_pages, total_movies, finished: true,
                                        message: format!("云端收藏同步完成，共 {done_pages} 页、{total_movies} 条记录"),
                                    });
                                }
                                Err(e) => {
                                    let _ = ev_tx.send(WorkerEvent::CloudSyncProgress {
                                        done_pages, total_movies, finished: true,
                                        message: format!("云端同步中止：{e}"),
                                    });
                                }
                            }
                        });
                    }

                    WorkerCmd::CheckUpdate { manifest_url, proxy } => {
                        let ev_tx = ev_tx.clone();
                        let tunnel_mgr = tunnel_mgr.clone();
                        thread::spawn(move || {
                            let res = (|| {
                                let cfg = crate::config::load_config();
                                let manual_p = if proxy.trim().is_empty() { cfg.proxy } else { proxy };
                                let eff_p = resolve_proxy(&tunnel_mgr, &cfg.tunnel, &manual_p)?;
                                crate::updater::check_update(&manifest_url, &eff_p)
                            })();
                            let _ = ev_tx.send(WorkerEvent::UpdateChecked { result: res });
                        });
                    }

                    WorkerCmd::DownloadAndStageUpdate { info, proxy } => {
                        let ev_tx = ev_tx.clone();
                        let tunnel_mgr = tunnel_mgr.clone();
                        thread::spawn(move || {
                            let res = (|| {
                                let cfg = crate::config::load_config();
                                let manual_p = if proxy.trim().is_empty() { cfg.proxy } else { proxy };
                                let dl_proxy = resolve_proxy(&tunnel_mgr, &cfg.tunnel, &manual_p)?;
                                crate::updater::stage_update(&info, &dl_proxy)
                            })();
                            let _ = ev_tx.send(WorkerEvent::UpdateStaged { result: res });
                        });
                    }

                    WorkerCmd::SearchByImage { request_id, jwt, source, base_url, proxy, tunnel } => {
                        let ev_tx = ev_tx.clone();
                        let tunnel_mgr = tunnel_mgr.clone();
                        thread::spawn(move || {
                            let res = (|| {
                                let eff = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                                if jwt.trim().is_empty() { return Err("以图搜片需要 App JWT 登录".into()); }
                                match source {
                                    ImageSearchSource::Local(path) => crate::search_image::search_by_image(&path, &jwt, &base_url, &eff),
                                    ImageSearchSource::Remote(url) => {
                                        let bytes = public_image(&url, &eff, &base_url, false)?;
                                        let encoded = crate::search_image::encode_bytes_for_search(&bytes)?;
                                        crate::search_image::search_encoded(encoded, &jwt, &base_url, &eff)
                                    }
                                }
                            })();
                            let _ = ev_tx.send(WorkerEvent::SearchImageDone { request_id, result: res });
                        });
                    }

                    WorkerCmd::FetchTagCatalog { proxy, tunnel } => {
                        let ev_tx = ev_tx.clone();
                        let tunnel_mgr = tunnel_mgr.clone();
                        thread::spawn(move || {
                            // 隧道开启但解析失败时返回空列表，绝不静默回退直连
                            let tags = match resolve_proxy(&tunnel_mgr, &tunnel, &proxy) {
                                Ok(eff) => crate::app_auth::fetch_tag_catalog(&eff, 8),
                                Err(_) => Vec::new(),
                            };
                            let _ = ev_tx.send(WorkerEvent::TagCatalogLoaded { tags });
                        });
                    }

                    WorkerCmd::PlayExternal { target, code, referer, player_cfg } => {
                        let ev_tx = ev_tx.clone();
                        thread::spawn(move || {
                            if let Err(e) = crate::player_ext::validate_local_video(&target) {
                                let _ = ev_tx.send(WorkerEvent::ExternalPlayEnded { target, code, position_sec: 0, err: Some(e) });
                                return;
                            }
                            let p = crate::player_ext::find_player(&player_cfg.path);
                            match p {
                                Some(bin) => {
                                    let resume = crate::sqlite_index::LocalIndex::open_default()
                                        .ok()
                                        .map(|i| i.get_play_position(&target))
                                        .unwrap_or(0);
                                    match crate::player_ext::play_and_measure(&bin, &target, &player_cfg.extra_args, &referer, resume) {
                                        Ok(pos) => {
                                            if let Ok(idx) = crate::sqlite_index::LocalIndex::open_default() {
                                                let _ = idx.save_play_position(&target, pos);
                                            }
                                            let _ = ev_tx.send(WorkerEvent::ExternalPlayEnded { target, code, position_sec: pos, err: None });
                                        }
                                        Err(e) => {
                                            let _ = ev_tx.send(WorkerEvent::ExternalPlayEnded { target, code, position_sec: 0, err: Some(e) });
                                        }
                                    }
                                }
                                None => {
                                    // 未找到外部播放器，直接交给系统默认关联
                                    let r = open::that(&target).map_err(|e| e.to_string());
                                    let _ = ev_tx.send(WorkerEvent::ExternalPlayEnded {
                                        target, code, position_sec: 0,
                                        err: r.err(),
                                    });
                                }
                            }
                        });
                    }

                    WorkerCmd::ScrapeMediaFolder { folder, cfg, fetch_online, base_url, cookie, proxy, tunnel } => {
                        let ev_tx = ev_tx.clone();
                        let tunnel_mgr = tunnel_mgr.clone();
                        thread::spawn(move || {
                            let eff = match resolve_proxy(&tunnel_mgr, &tunnel, &proxy) {
                                Ok(p) => p,
                                Err(e) => {
                                    let _ = ev_tx.send(WorkerEvent::ScrapeMediaProgress {
                                        done: 0,
                                        total: 0,
                                        message: format!("代理/隧道不可用，已中止刮削：{e}"),
                                        finished: true,
                                    });
                                    return;
                                }
                            };
                            let root = std::path::PathBuf::from(&folder);
                            let files = crate::scraper_lib::collect_video_files(&root, 500);
                            let total = files.len();
                            let idx = crate::sqlite_index::LocalIndex::open_default().ok();
                            let mut ok_n = 0usize;
                            for (i, f) in files.into_iter().enumerate() {
                                let out = crate::scraper_lib::scrape_one_video(&f, &cfg, idx.as_ref(), fetch_online, &base_url, &cookie, &eff);
                                if out.ok {
                                    ok_n += 1;
                                }
                                let _ = ev_tx.send(WorkerEvent::ScrapeMediaProgress {
                                    done: i + 1, total,
                                    message: format!("[{}/{}] {} ({})", i + 1, total, out.code, out.message),
                                    finished: i + 1 >= total,
                                });
                                if fetch_online {
                                    thread::sleep(Duration::from_millis(700));
                                }
                            }
                            if total == 0 {
                                let _ = ev_tx.send(WorkerEvent::ScrapeMediaProgress {
                                    done: 0, total: 0, message: "该文件夹内没有找到视频文件（支持 mp4/mkv/avi/wmv/ts 等）".into(), finished: true,
                                });
                            } else {
                                let _ = ev_tx.send(WorkerEvent::ScrapeMediaProgress {
                                    done: total, total,
                                    message: format!("媒体库扫描完成：成功 {ok_n}/{total} 个视频已生成 NFO 并归档"),
                                    finished: true,
                                });
                            }
                        });
                    }

                    WorkerCmd::PlayPreviewExternal { preview_api_url, detail_url, code, base_url, cookie, proxy, tunnel, player_cfg } => {
                        let ev_tx = ev_tx.clone();
                        let tunnel_mgr = tunnel_mgr.clone();
                        thread::spawn(move || {
                            let run = || -> Result<(String, u64), String> {
                                let eff = resolve_proxy(&tunnel_mgr, &tunnel, &proxy)?;
                                let mut engine = HttpEngine::new(&eff, 25, &base_url, &cookie)?;
                                let (detail_url, m3u8_url) = preview_media(&mut engine, &detail_url, &preview_api_url)?;
                                let bin = crate::player_ext::find_player(&player_cfg.path)
                                    .ok_or_else(|| "未找到 mpv/VLC/PotPlayer，可在「设置 → 外部播放器」指定路径，或先导出预览 MP4 播放".to_string())?;
                                let pos = crate::player_ext::play_and_measure(&bin, &m3u8_url, &player_cfg.extra_args, &detail_url, 0)?;
                                if let Ok(idx) = crate::sqlite_index::LocalIndex::open_default() {
                                    let _ = idx.save_play_position(&format!("m3u8:{code}"), pos);
                                }
                                Ok((m3u8_url, pos))
                            };
                            match run() {
                                Ok((m3u8_url, pos)) => {
                                    let _ = ev_tx.send(WorkerEvent::ExternalPlayEndedWithUrl { code, m3u8_url, position_sec: pos, err: None });
                                }
                                Err(e) => {
                                    let _ = ev_tx.send(WorkerEvent::ExternalPlayEndedWithUrl { code, m3u8_url: String::new(), position_sec: 0, err: Some(e) });
                                }
                            }
                        });
                    }

                    WorkerCmd::PushTo115 { urls, cookie } => {
                        let ev_tx = ev_tx.clone();
                        thread::spawn(move || {
                            let mut ok = 0usize;
                            let mut messages = Vec::new();
                            let total = urls.len();
                            for u in urls {
                                match crate::offline_dl::push_to_115(&u, &cookie) {
                                    Ok(m) => {
                                        ok += 1;
                                        if messages.len() < 6 { messages.push(m); }
                                    }
                                    Err(e) => {
                                        if messages.len() < 6 { messages.push(e); }
                                    }
                                }
                                thread::sleep(Duration::from_millis(600));
                            }
                            let _ = ev_tx.send(WorkerEvent::Offline115Pushed { ok_count: ok, total, messages });
                        });
                    }
                }
            }
        })
        .expect("spawn worker thread");

    (cmd_tx, ev_rx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::time::Duration;

    /// 启动本地一次性 HTTP 服务器，返回 `(url, join_handle)`；服务器收到完整请求后返回 body，并回传原始请求。
    fn spawn_mock_http_once(
        status: u16,
        resp_body: &'static [u8],
    ) -> (String, thread::JoinHandle<(String, Vec<u8>)>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local mock listener");
        let port = listener.local_addr().unwrap().port();
        let url = format!("http://127.0.0.1:{port}/mock/endpoint");
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept mock connection");
            let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
            let mut buf: Vec<u8> = Vec::new();
            let mut chunk = [0u8; 8192];
            loop {
                let n = std::io::Read::read(&mut stream, &mut chunk).expect("read mock request");
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                if let Some(head_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                    let mut content_len = 0usize;
                    for line in head.lines().skip(1) {
                        if let Some((k, v)) = line.split_once(':') {
                            if k.trim().eq_ignore_ascii_case("content-length") {
                                content_len = v.trim().parse().unwrap_or(0);
                            }
                        }
                    }
                    let body_start = head_end + 4;
                    if buf.len() >= body_start + content_len {
                        let full_head = head.clone();
                        let body_bytes = buf[body_start..body_start + content_len].to_vec();
                        let head_resp = format!(
                            "HTTP/1.1 {status} Mock\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            resp_body.len()
                        );
                        let _ = std::io::Write::write_all(&mut stream, head_resp.as_bytes());
                        let _ = std::io::Write::write_all(&mut stream, resp_body);
                        return (full_head, body_bytes);
                    }
                }
            }
            panic!(
                "mock server closed before complete HTTP request, got {} bytes",
                buf.len()
            );
        });
        (url, handle)
    }

    fn extract_header_value<'a>(head: &'a str, name: &str) -> Option<&'a str> {
        head.lines().skip(1).find_map(|line| {
            let (k, v) = line.split_once(':')?;
            if k.trim().eq_ignore_ascii_case(name) {
                Some(v.trim())
            } else {
                None
            }
        })
    }

    #[test]
    fn curl_config_escape_blocks_crlf_injection_and_quotes() {
        let evil_cookie =
            "sid=ok\r\nurl = \"https://evil.invalid\"\nverbose\nwrite-out = \"HACKED\"\\end\"q";
        let evil_form = vec![(
            "k\r\n".to_string(),
            "v\r\noutput = \"C:\\\\pwn.txt\"\n".to_string(),
        )];
        let cfg = build_curl_secret_config(evil_cookie, Some("tok\r\nfail"), Some(&evil_form));
        assert!(!cfg.contains('\r'));
        let lines: Vec<&str> = cfg.lines().collect();
        // 1 cookie header + 1 csrf header + 1 data-urlencode = 恰好 3 行，无新增指令行
        assert_eq!(
            lines.len(),
            3,
            "config must have exact directive line count: {cfg:?}"
        );
        assert!(lines[0].starts_with("header = \"Cookie: sid=okurl = "));
        assert!(lines[1].starts_with("header = \"X-CSRF-Token: "));
        assert!(lines[2].starts_with("data-urlencode = \""));
        assert!(!cfg.contains("\nurl ="));
        assert!(!cfg.contains("\nverbose"));
        assert!(!cfg.contains("\nwrite-out"));
        assert!(!cfg.contains("\noutput ="));
        assert!(cfg.contains("\\\\end\\\"q"));
    }

    #[test]
    fn curl_rejects_untrusted_action_before_connecting() {
        let error = curl_json_post(
            "https://remote.invalid/path",
            "",
            "test=x",
            "csrf",
            "https://site.invalid/page",
            "{}",
        )
        .unwrap_err();
        assert!(error.contains("不同源"));
        assert!(scrape_page(
            "https://untrusted.invalid",
            "https://site.invalid",
            "test=y",
            ""
        )
        .is_err());
    }

    #[test]
    fn curl_transport_argv_clean_and_real_curl_receives_full_secrets() {
        let cookie = format!(
            "session=中文会话值; quote=\"a\\b\" & pct=100%; long={}",
            "秘".repeat(1500) + &"x".repeat(6000)
        );
        let csrf = "csrf_中文_token\"\\tail=100%".to_string();
        let form = vec![
            (
                "video_review[content]".to_string(),
                format!(
                    "表单秘密值_中文_&=100%_\"引号\"_\\斜杠_{}",
                    "长".repeat(2000)
                ),
            ),
            ("plain".to_string(), "a b+c=d".to_string()),
        ];
        let argv = curl_transport_argv(true);
        assert_eq!(argv[0], "-q");
        assert!(!argv
            .iter()
            .any(|arg| arg == "-D" || arg == "-x" || arg.starts_with("http")));
        let argv_joined = argv.join(" ");
        assert!(argv.contains(&"--config".to_string()) && argv.contains(&"-".to_string()));
        assert!(!argv_joined.contains("session="));
        assert!(!argv_joined.contains("中文会话值"));
        assert!(!argv_joined.contains("csrf_中文_token"));
        assert!(!argv_joined.contains("表单秘密值"));
        assert!(!argv_joined.contains("--data-urlencode"));

        let (url, handle) = spawn_mock_http_once(200, b"MOCK_OK_BODY");
        let referer = url::Url::parse(&url).unwrap().join("/ref").unwrap();
        let referer = referer.as_str();
        let (body, final_url, status) = curl_transport(
            &url,
            "",
            &cookie,
            Some(referer),
            true,
            Some(&form),
            Some(&csrf),
        )
        .expect("real curl_transport should succeed");
        let (recv_head, recv_body) = handle.join().expect("mock server join");
        assert_eq!(status, 200);
        assert_eq!(body, "MOCK_OK_BODY");
        assert!(final_url.starts_with("http://127.0.0.1:"));
        assert_eq!(
            extract_header_value(&recv_head, "Cookie"),
            Some(cookie.as_str())
        );
        assert_eq!(
            extract_header_value(&recv_head, "X-CSRF-Token"),
            Some(csrf.as_str())
        );
        assert_eq!(extract_header_value(&recv_head, "Referer"), Some(referer));
        let parsed: Vec<(String, String)> = url::form_urlencoded::parse(&recv_body)
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        assert_eq!(parsed, form);
    }

    #[test]
    fn curl_json_post_real_curl_sends_exact_json_and_no_secrets_in_argv() {
        let cookie = "sid=json中文cookie; a=\"b\\c\"";
        let csrf = "json_csrf_中文_\"\\";
        let json_body =
            "{\n  \"name\": \"测试 \\\"JSON\\\" 换行\\\\斜杠 & = 100%\",\n  \"list_id\": 42\n}";
        let argv = curl_transport_argv(true);
        let joined = argv.join(" ");
        assert!(!joined.contains(cookie));
        assert!(!joined.contains(csrf));
        assert!(!joined.contains(json_body));
        assert!(joined.contains("--config") && !joined.contains("--data"));

        let (url, handle) = spawn_mock_http_once(200, b"{\"success\":true}");
        let (body, status) = curl_json_post(&url, "", cookie, csrf, &url, json_body)
            .expect("curl_json_post should succeed");
        let (recv_head, recv_body) = handle.join().unwrap();
        assert_eq!(status, 200);
        assert_eq!(body, "{\"success\":true}");
        assert_eq!(extract_header_value(&recv_head, "Cookie"), Some(cookie));
        assert_eq!(extract_header_value(&recv_head, "X-CSRF-Token"), Some(csrf));
        assert_eq!(String::from_utf8(recv_body).unwrap(), json_body);
        let origin = url::Url::parse(&url)
            .unwrap()
            .origin()
            .ascii_serialization();
        assert_eq!(
            extract_header_value(&recv_head, "Origin"),
            Some(origin.as_str())
        );
    }
}
