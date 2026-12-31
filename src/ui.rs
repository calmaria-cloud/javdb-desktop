use crate::autodl;
use crate::client::{
    spawn_ui_worker, AppJwtQuery, AppJwtResult, AppPublicQuery, AppPublicResult,
    AutoDownloadRequestItem, PageTarget, WorkerCmd, WorkerEvent,
};
use crate::config::{
    default_cookie_export_path, import_cookie_file, load_config, save_config, AppConfig,
};
use crate::download::{self, DownloadAction};
use crate::image_cache::{ImageCache, ImgState};
use crate::library::LibraryData;
use crate::model::*;
use crate::parser;
use crate::quality::{self, MagnetView};
use crate::sqlite_index::{DownloadRecord, LocalIndex, MagnetHit};
use crate::subs::{self, SubKind, SubscriptionData};
use crate::tray_win::{TrayCmd, TrayHandle};
use egui::{
    Align, Align2, Button, Color32, ComboBox, Context, CornerRadius as Rounding, Frame, Id, Layout,
    Margin, RichText, ScrollArea, Sense, Slider, Stroke, TextEdit, TextureHandle, Ui, Vec2, Window,
};
use std::collections::HashSet;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

const ACCENT: Color32 = Color32::from_rgb(247, 176, 49);

#[path = "ui_views/mod.rs"]
mod ui_views;

use crate::theme::current_palette as c_pal;
use crate::ui_kit::{self, Icon};

fn c_card() -> Color32 {
    c_pal().card
}

#[allow(dead_code)]
fn c_card_hover() -> Color32 {
    c_pal().card_hover
}

fn c_text_dim() -> Color32 {
    c_pal().text_dim
}

#[allow(dead_code)]
fn c_nav_text() -> Color32 {
    c_pal().text
}

fn c_body_text() -> Color32 {
    c_pal().text
}

fn acc_text() -> Color32 {
    c_pal().accent_text
}

#[allow(dead_code)]
fn panel_bg(_ctx: &Context) -> Color32 {
    c_pal().bg_window
}

fn c_soft_bg() -> Color32 {
    c_pal().bg_chrome
}

pub(crate) static LIGHT_MODE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn icon_rgba() -> Vec<u8> {
    let raw = include_bytes!("../assets/icon.png");
    if let Ok(img) = image::load_from_memory(raw) {
        let rgba = img.thumbnail(64, 64).to_rgba8();
        if rgba.width() == 64 && rgba.height() == 64 {
            return rgba.into_raw();
        }
    }
    // 纯 Rust 生成 64×64 橙色圆角方块
    let mut v = Vec::with_capacity(64 * 64 * 4);
    for y in 0..64u32 {
        for x in 0..64u32 {
            let inside = x >= 4 && x < 60 && y >= 4 && y < 60;
            let a = if inside { 255 } else { 0 };
            v.extend_from_slice(&[245, 166, 35, a]);
        }
    }
    v
}

/// 从剪贴板文本中提取番号（如 `ABP-123`、`SSIS-999`），若不含番号则返回清理后的短文本（仅当像搜索词时）。
fn extract_code_or_keyword(text: &str) -> Option<String> {
    let t = text.trim();
    if t.is_empty() || t.len() > 120 || t.contains('\n') {
        return None;
    }
    if t.starts_with("magnet:") || t.starts_with("http") || t.starts_with("ed2k:") {
        return None;
    }
    static CODE_RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = CODE_RE.get_or_init(|| {
        regex::Regex::new(r"(?i)\b([A-Z]{2,8}-?\d{2,5}(?:[A-Z])?)\b").expect("valid code regex")
    });
    if let Some(c) = re.captures(t) {
        return Some(c[1].to_uppercase());
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum View {
    Browse,
    Detail,
    Favorites,
    History,
    Magnets,
    Cloud,
    AppMovies,
    Actors,
    ActorDetail,
    Settings,
    Subs,
    Downloads,
    Index,
    AppHub,
    InfoHub,
    Notify,
    MediaLib,
    SmartLib,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsTarget {
    Cookie,
    AppLogin,
    Network,
    Downloader,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppHubTab {
    Advanced,
    Lucky,
    ReviewsFeed,
    Rankings,
    Notifications,
    MagnetSearch,
    Watched,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InfoHubTab {
    Articles,
    Helps,
    MagnetApps,
    Plans,
}

const MAX_TABS: usize = 12;

/// 命令面板全部预设指令（列表与分发共用此常量，单测保证无遗漏 handler）。
pub(crate) const PALETTE_COMMANDS: [(&str, &str, Icon); 24] = [
    ("首页", "返回 JavDB 首页推荐流", Icon::Home),
    ("含磁链最新", "筛选有磁力链接的最新影片", Icon::Magnet),
    ("含中文字幕", "筛选带中文字幕的作品", Icon::Subtitle),
    ("可在线播放", "筛选支持在线播放的作品", Icon::Play),
    ("云端收藏", "同步账号云端想看/看过/清单", Icon::Cloud),
    ("订阅追更", "演员/系列/标签新片订阅", Icon::Bell),
    ("本地收藏", "本地收藏的影片", Icon::Heart),
    ("浏览历史", "最近浏览过的影片", Icon::Clock),
    ("下载管理", "qBittorrent / aria2 任务进度", Icon::Download),
    ("本地索引", "SQLite 本地全文检索", Icon::Database),
    ("智能片库", "按规则自动聚合筛选影片", Icon::Wand),
    ("媒体库刮削", "本地文件夹扫描与 NFO 刮削", Icon::Film),
    ("演员库", "浏览演员列表与资料", Icon::Users),
    ("每周精选", "App 每周精选推荐", Icon::Star),
    ("App 数据", "进阶搜索 / 幸运抽片 / 排行 / 通知", Icon::Box),
    ("幸运随机", "App 随机抽片，拯救片荒", Icon::Sparkles),
    ("资讯帮助", "官方公告与使用帮助", Icon::Info),
    ("以图搜片", "上传封面或剧照反向搜片", Icon::Image),
    ("多账号", "多账号 Cookie / JWT 档案切换", Icon::User),
    ("曜石琥珀主题", "深色琥珀金主题（默认）", Icon::Palette),
    ("深海蓝调主题", "深海蓝配色主题", Icon::Palette),
    ("浅色主题", "明亮云母浅色主题", Icon::Palette),
    ("设置", "打开设置中心", Icon::Settings),
    ("退出程序", "立即退出客户端", Icon::Power),
];

#[derive(Clone)]
struct BrowseTab {
    title: String,
    target: PageTarget,
    history: Vec<PageTarget>,
}

impl BrowseTab {
    fn home() -> Self {
        Self {
            title: "首页".into(),
            target: PageTarget::Home { page: 1 },
            history: Vec::new(),
        }
    }

    fn label(&self) -> &str {
        match &self.target {
            PageTarget::Search { query, .. } => query,
            PageTarget::Home { .. } => "首页",
            _ => &self.title,
        }
    }

    // 搜索词过长时保留末尾的编号，便于区分同一系列的多个标签。
    fn number_suffix(&self) -> Option<&str> {
        let PageTarget::Search { query, .. } = &self.target else {
            return None;
        };
        let prefix = query.trim_end_matches(|c: char| c.is_ascii_digit());
        let suffix = &query[prefix.len()..];
        (!suffix.is_empty()).then_some(suffix)
    }

    fn remember(&mut self, next: &PageTarget) {
        if self.target != *next {
            self.history.push(self.target.clone());
            if self.history.len() > 60 {
                self.history.remove(0);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CloudSection {
    Lists,
    WantWatch,
    Watched,
    Recent,
    Actors,
    Series,
    Makers,
    Codes,
}

impl CloudSection {
    fn label(self) -> &'static str {
        match self {
            CloudSection::Lists => "云端清单",
            CloudSection::WantWatch => "云端想看",
            CloudSection::Watched => "云端看过",
            CloudSection::Recent => "云端近期浏览",
            CloudSection::Actors => "收藏的演员",
            CloudSection::Series => "收藏的系列",
            CloudSection::Makers => "收藏的片商",
            CloudSection::Codes => "收藏的番号",
        }
    }

    fn path(self) -> &'static str {
        match self {
            CloudSection::Lists => "/users/lists",
            CloudSection::WantWatch => "/users/want_watch_videos",
            CloudSection::Watched => "/users/watched_videos",
            CloudSection::Recent => "/users/recent_videos",
            CloudSection::Actors => "/users/collection_actors",
            CloudSection::Series => "/users/collection_series",
            CloudSection::Makers => "/users/collection_makers",
            CloudSection::Codes => "/users/collection_codes",
        }
    }

    #[allow(dead_code)]
    fn all() -> [CloudSection; 8] {
        [
            CloudSection::Lists,
            CloudSection::WantWatch,
            CloudSection::Watched,
            CloudSection::Recent,
            CloudSection::Actors,
            CloudSection::Series,
            CloudSection::Makers,
            CloudSection::Codes,
        ]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MagnetSort {
    Default,
    SizeDesc,
    SizeAsc,
    ScoreDesc,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum IndexTab {
    Movies,
    Magnets,
    Stats,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DetailTab {
    Magnets,
    Reviews,
    Samples,
    Related,
}

enum UiAction {
    OpenDetail(String, Option<MovieSummary>),
    Back,
    SearchSubmit,
    ToggleFav(MovieSummary),
    Copy(String, String),
    OpenExternal(String),
    ExportMagnetsTxt(Vec<String>),
    CheckSession,
    SaveSettings,
    OpenPreview(usize),
    OpenCoverPreview,
    OpenTagFilter(String),
    OpenLocalFile(String),
}

/// 同一视图只接收最后一次请求的结果。后台通知和前台翻页各有自己的序号。
#[derive(Default)]
struct RequestSlot(u64);

impl RequestSlot {
    fn advance(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(1);
        self.0
    }

    fn matches(&self, request_id: u64) -> bool {
        self.0 == request_id
    }
}

#[derive(Default)]
struct PendingRequests {
    login: RequestSlot,
    captcha: RequestSlot,
    app: RequestSlot,
    badge: RequestSlot,
    info: RequestSlot,
    image: RequestSlot,
    session: RequestSlot,
}

pub struct JavDbApp {
    ctx: Context,
    requests: PendingRequests,
    cfg: AppConfig,
    settings_draft: AppConfig,
    cookie_draft: String,
    cmd_tx: Sender<WorkerCmd>,
    ev_rx: Receiver<WorkerEvent>,
    images: ImageCache,
    library: LibraryData,

    view: View,
    detail_origin: View,
    settings_origin: View,
    detail_trail: Vec<(String, DetailTab)>,
    current_target: PageTarget,
    list_request_id: u64,
    detail_request_id: u64,
    active_list_request: u64,
    active_detail_request: u64,
    list_loading: bool,
    detail_loading: bool,
    offline_demo: bool,
    list_error: Option<String>,
    detail_error: Option<String>,
    list_items: Vec<MovieSummary>,
    entities: Vec<SearchEntity>,
    heading: String,
    page: u32,
    next_href: Option<String>,
    prev_href: Option<String>,
    current_url: String,

    detail: Option<MovieDetail>,
    detail_official: Option<MovieDetail>,
    detail_from_cache: bool,
    pending_detail_url: String,
    magnet_filter: String,
    magnet_only_hd: bool,
    magnet_only_cn: bool,
    magnet_sort: MagnetSort,
    magnet_selected: HashSet<String>,
    preview_modal: Option<usize>,
    preview_actual_size: bool,
    lightbox_url: Option<String>,
    detail_tab: DetailTab,
    reviews: Vec<ReviewItem>,
    reviews_for_url: String,
    reviews_loading: bool,
    reviews_error: Option<String>,
    reviews_next_url: Option<String>,
    reviews_notice: Option<String>,
    review_only_with_magnet: bool,
    liked_local: HashSet<String>,
    new_review_score: u32,
    new_review_content: String,
    review_action_busy: bool,
    cloud_section: CloudSection,
    cloud_page_path: String,
    cloud_request_id: u64,
    active_cloud_request: u64,
    cloud_loading: bool,
    cloud_error: Option<String>,
    cloud_page: Option<CloudPage>,
    cloud_list_detail: Option<(String, String)>,
    cloud_select_mode: bool,
    cloud_selected: HashSet<String>,
    renaming_list: Option<String>,
    rename_input: String,
    pending_remove: Option<(String, String, String, String, Vec<String>)>,
    show_list_modal: bool,
    list_options: Vec<ListOption>,
    list_options_loading: bool,
    list_options_error: Option<String>,
    new_list_name: String,
    cloud_action_busy: bool,
    app_query: crate::client::AppMovieQuery,
    app_movies: Vec<MovieSummary>,
    app_period: u32,
    app_periods: Vec<(u32, String)>,
    app_title: String,
    app_has_next: bool,
    app_loading: bool,
    app_error: Option<String>,
    app_req_id: u64,
    active_app_req: u64,
    actor_tab: u8,
    actor_page: u32,
    actor_groups: Vec<ActorGroup>,
    actor_items: Vec<ActorItem>,
    actor_loading: bool,
    actor_error: Option<String>,
    actor_req_id: u64,
    active_actor_req: u64,
    actor_bio: Option<ActorBio>,
    actor_bio_loading: bool,
    actor_bio_error: Option<String>,
    actor_bio_req_id: u64,
    active_bio_req: u64,
    related_lists: Vec<PublicListInfo>,
    hot_keywords: Vec<String>,
    official_domains: Vec<String>,

    search_input: String,
    search_kind: String,
    search_sort_by: String,
    search_use_app: bool,
    app_search_known_last_page: Option<u32>,
    search_app_movie_type: String,
    search_app_sort_by: String,
    search_app_filter_by: String,
    columns: usize,
    focus_search: bool,
    session_status: Option<Result<String, String>>,
    session_checking: bool,
    toasts: Vec<(String, Instant)>,
    tunnel_status_msg: String,
    tunnel_online: bool,
    tunnel_check: Option<(u16, Instant, Receiver<bool>)>,
    network_test_result: Option<String>,
    network_testing: bool,
    cookie_file_path: String,

    // ---- v0.3.0: SQLite 本地索引 / 订阅追更 / 下载器 / 提交磁链 ----
    index: Option<LocalIndex>,
    index_error: Option<String>,
    index_query: String,
    index_tab: IndexTab,
    index_results_movies: Vec<MovieSummary>,
    index_results_magnets: Vec<MagnetHit>,
    index_searched: bool,
    subs: SubscriptionData,
    subs_loading: bool,
    subs_last_result: Option<String>,
    sub_input_kind: SubKind,
    sub_input: String,
    downloads: Vec<DownloadRecord>,
    download_refreshing: bool,
    download_last_error: Option<String>,
    download_last_msg: Option<String>,
    download_last_refresh: Option<Instant>,
    magnet_sending: HashSet<String>,
    show_submit_magnet: bool,
    submit_link: String,
    submit_name: String,
    submit_name_auto: String,
    submit_size: String,
    submit_unit: String,
    submit_files: String,
    submit_cn: bool,
    submit_hd: bool,
    submit_busy: bool,
    submit_error: Option<String>,
    qb_password_draft: String,
    aria2_token_draft: String,

    // ---- v0.4.0 ----
    tabs: Vec<BrowseTab>,
    active_tab: usize,
    tray: Option<TrayHandle>,
    quit_requested: bool,
    poll_paused: bool,
    close_to_tray: bool,
    start_minimized_active: bool,
    clipboard: Option<arboard::Clipboard>,
    last_clipboard_text: String,
    own_clipboard_copies: Vec<(String, Instant)>,
    last_clipboard_poll: Option<Instant>,
    clipboard_status: String,
    show_palette: bool,
    palette_input: String,
    download_last_list: Vec<crate::download::DownloadItem>,
    pending_delete: Option<(Vec<crate::download::DownloadItem>, bool)>,
    download_control_busy: bool,
    auto_dl_inflight: HashSet<String>,
    auto_dl_summary: String,
    app_captcha_tex: Option<TextureHandle>,
    app_captcha_key: String,
    app_captcha_loading: bool,
    app_captcha_exp: u64,
    app_login_pwd_draft: String,
    pub(crate) show_device_import: bool,
    pub(crate) device_import_id: String,
    pub(crate) device_import_secret: String,
    pub(crate) device_import_uuid: String,
    pub(crate) device_import_status: String,
    app_captcha_input: String,
    app_jwt_status: Option<Result<String, String>>,
    app_hub_tab: AppHubTab,
    app_jwt_movies: Vec<MovieSummary>,
    app_jwt_reviews: Vec<ReviewItem>,
    app_jwt_notifs: Vec<crate::app_auth::NotificationItem>,
    app_jwt_play_sources: Vec<crate::app_auth::PlaySource>,
    app_jwt_title: String,
    app_jwt_loading: bool,
    app_jwt_error: Option<String>,
    adv_q: String,
    adv_filter_by: String,
    adv_sort_by: String,
    adv_page: u32,
    rank_kind: String,
    rank_type: String,
    rank_period: String,
    rank_page: u32,
    review_feed_kind: String,
    review_feed_page: u32,
    notif_page: u32,
    notif_has_more: bool,
    info_tab: InfoHubTab,
    info_loading: bool,
    info_error: Option<String>,
    articles: Vec<crate::app_auth::ArticleItem>,
    articles_page: u32,
    articles_has_more: bool,
    article_detail: Option<crate::app_auth::ArticleItem>,
    helps: Vec<(String, String)>,
    magnet_apps: Vec<crate::app_auth::MagnetAppEntry>,
    plans: Option<crate::app_auth::PlansBundle>,
    plans_version: String,
    index_cloud_syncing: bool,
    index_cloud_status: String,
    update_checking: bool,
    update_info: Option<crate::updater::UpdateInfo>,
    update_check_msg: Option<String>,
    update_staging: bool,
    update_staged_exe: Option<crate::updater::StagedUpdate>,
    show_play_sources_modal: bool,
    settings_scroll_end: bool,
    last_retry_check: Option<Instant>,
    last_notif_check: Option<Instant>,
    notif_badge_checking: bool,
    notif_unread_badge: usize,
    magnet_search_q: String,
    magnet_search_page: u32,
    magnet_hits: Vec<crate::app_auth::MagnetSearchHit>,
    following_tags: Vec<crate::app_auth::FollowingTag>,
    backup_pwd_input: String,
    backup_remote_files: Vec<String>,
    backup_status_msg: String,
    show_restore_confirm: Option<(crate::cloud_backup::BackupBundle, String)>,

    // ---- 本地纠错、个人评分、磁力验车、动态线路与 WebDAV / 凭据库 ----
    meta_overrides: crate::meta_override::MetaOverrideStore,
    show_meta_edit_modal: bool,
    meta_edit_draft: crate::meta_override::MetadataOverride,
    meta_edit_actors_add_s: String,
    meta_edit_actors_remove_s: String,
    meta_edit_tags_add_s: String,
    meta_edit_tags_remove_s: String,
    meta_reconcile_lines: Vec<String>,
    lib_rating_min_stars: u8,
    lib_rating_sort: u8,
    inspect_busy: bool,
    inspect_rx: Option<
        std::sync::mpsc::Receiver<Result<crate::magnet_inspect::MagnetInspectResult, String>>,
    >,
    inspect_result: Option<crate::magnet_inspect::MagnetInspectResult>,
    inspect_error: Option<String>,
    show_inspect_modal: bool,
    inspect_shots: Vec<(String, Option<TextureHandle>, bool)>,
    inspect_shot_rx: Option<std::sync::mpsc::Receiver<(String, Result<Vec<u8>, String>)>>,
    inspect_shot_bytes: std::collections::HashMap<String, Vec<u8>>,
    inspect_selected_shot: Option<usize>,
    domain_refreshing: bool,
    domain_refresh_rx: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    cred_status_msg: String,
    confirm_clear_creds: bool,
    webdav_password_draft: String,
    webdav_busy: bool,
    webdav_rx: Option<std::sync::mpsc::Receiver<WebDavUiMsg>>,
    webdav_status_msg: String,
    webdav_remote_files: Vec<String>,
    last_webdav_auto_sync: Option<Instant>,

    // ---- 异步 SSH/备份/设备任务与卡片封面缓存、详情本地文件缓存 ----
    misc_task_busy: bool,
    misc_task_rx: Option<std::sync::mpsc::Receiver<MiscUiMsg>>,
    card_cover_rx: Option<std::sync::mpsc::Receiver<(String, Option<Vec<u8>>)>>,
    card_cover_loaded: Option<(String, image::RgbaImage)>,
    detail_local_paths_cache: Option<(
        String,
        usize,
        i64,
        Option<String>,
        Option<std::path::PathBuf>,
    )>,

    // ---- v0.5.0 ----
    profiles: crate::profiles::ProfileStore,
    profile_label_input: String,
    profile_delete_confirm: Option<String>,
    show_profile_modal: bool,
    tag_catalog: Vec<(String, String, u32)>,
    selected_tags: HashSet<String>,
    adv_filter_tokens: String,
    adv_use_tag_panel: bool,
    show_image_search: bool,
    image_search_path: String,
    image_search_busy: bool,
    image_search_results: Vec<MovieSummary>,
    image_search_error: Option<String>,
    external_playing: HashSet<String>,
    media_folder_input: String,
    media_fetch_online: bool,
    media_scraping: bool,
    media_scrape_status: String,
    auto_start_enabled: bool,
    offline_115_cookie_input: String,
    offline_115_cookie_draft: String,
    show_offline_push_modal: bool,
    offline_push_urls: String,
    offline_push_busy: bool,
    smart_store: crate::smart_lists::SmartListStore,
    active_smart_rule_id: String,
    smart_results: Vec<MovieSummary>,
    smart_draft: crate::smart_lists::SmartRule,
    smart_tags_input: String,
    smart_ex_tags_input: String,
    show_card_modal: Option<crate::model::ReviewItem>,
    card_theme_id: String,
    card_tex: Option<TextureHandle>,
    card_preview_path: String,
    show_annual_modal: bool,
    annual_tex: Option<TextureHandle>,
    annual_path: String,

    // ---- UI/UX 重构状态（v0.6.0） ----
    nav_collapsed: bool,
    nav_groups_open: [bool; 5],
    settings_section: usize,
    settings_target: Option<SettingsTarget>,
    #[allow(dead_code)]
    browse_scroll_top: bool,
    palette_sel: usize,
    onboarding_step: usize,
    onboarding_done_flag: bool,
    force_show_onboarding: bool,
}

impl JavDbApp {
    pub fn new(ctx: &Context, initial_open: Option<String>, start_minimized: bool) -> Self {
        let cfg = load_config();
        // 退出登录后不得在下一次启动时重新导入 Downloads 中的旧凭据。
        let mut images = ImageCache::new(cfg.effective_image_dir());
        images.tunnel_cfg = cfg.tunnel.clone();
        images.manual_proxy = cfg.proxy.clone();
        images.set_watermark_free(cfg.watermark_free_images);
        let columns = cfg.columns.clamp(3, 8);
        let (cmd_tx, ev_rx) = spawn_ui_worker(cfg.timeout_secs, ctx);
        let cookie_draft_init = cfg.cookie_plain();
        let webdav_pwd_init = cfg.webdav.password();
        let offline_115_cookie_draft_init = cfg.offline_115_cookie();
        let cookie_file_init = default_cookie_export_path().to_string_lossy().to_string();
        let tunnel_enabled_init = cfg.tunnel.enabled;
        let (index, index_error) = match LocalIndex::open_default() {
            Ok(i) => (Some(i), None),
            Err(e) => (None, Some(e)),
        };
        let downloads_init = index
            .as_ref()
            .map(|i| i.all_downloads())
            .unwrap_or_default();
        let subs_init = SubscriptionData::load();
        let qb_password_init = cfg.download.qb_password();
        let aria2_token_init = cfg.download.aria2_token();
        let app_login_pwd_init = cfg.app_auth.password();
        let app_jwt_has = cfg.app_auth.has_jwt();
        let app_jwt_user_label = if cfg.app_auth.jwt_user.is_empty() {
            "已登录".to_string()
        } else {
            cfg.app_auth.jwt_user.clone()
        };
        let cfg_theme = cfg.appearance.theme.clone();
        let cfg_onboarding_done_init = cfg.onboarding_done;
        let cfg_scale = cfg.appearance.font_scale;
        let tray_initial_auto_poll = cfg.subs.auto_poll;
        let initial_tab = BrowseTab::home();

        let mut app = Self {
            ctx: ctx.clone(),
            requests: PendingRequests::default(),
            settings_draft: cfg.clone(),
            cookie_draft: cookie_draft_init,
            cfg,
            cmd_tx,
            ev_rx,
            images,
            library: LibraryData::load(),
            view: View::Browse,
            detail_origin: View::Browse,
            settings_origin: View::Browse,
            detail_trail: Vec::new(),
            current_target: PageTarget::Home { page: 1 },
            list_request_id: 1,
            detail_request_id: 1,
            active_list_request: 1,
            active_detail_request: 1,
            list_loading: false,
            detail_loading: false,
            offline_demo: std::env::args().any(|a| a == "--demo"),
            list_error: None,
            detail_error: None,
            list_items: Vec::new(),
            entities: Vec::new(),
            heading: "首页".to_string(),
            page: 1,
            next_href: None,
            prev_href: None,
            current_url: String::new(),
            detail: None,
            detail_official: None,
            detail_from_cache: false,
            pending_detail_url: String::new(),
            magnet_filter: String::new(),
            magnet_only_hd: false,
            magnet_only_cn: false,
            magnet_sort: MagnetSort::Default,
            magnet_selected: HashSet::new(),
            preview_modal: None,
            preview_actual_size: false,
            lightbox_url: None,
            detail_tab: DetailTab::Magnets,
            reviews: Vec::new(),
            reviews_for_url: String::new(),
            reviews_loading: false,
            reviews_error: None,
            reviews_next_url: None,
            reviews_notice: None,
            review_only_with_magnet: false,
            liked_local: HashSet::new(),
            new_review_score: 5,
            new_review_content: String::new(),
            review_action_busy: false,
            cloud_section: CloudSection::Lists,
            cloud_page_path: String::new(),
            cloud_request_id: 1,
            active_cloud_request: 1,
            cloud_loading: false,
            cloud_error: None,
            cloud_page: None,
            cloud_list_detail: None,
            cloud_select_mode: false,
            cloud_selected: HashSet::new(),
            renaming_list: None,
            rename_input: String::new(),
            pending_remove: None,
            show_list_modal: false,
            list_options: Vec::new(),
            list_options_loading: false,
            list_options_error: None,
            new_list_name: String::new(),
            cloud_action_busy: false,
            app_query: crate::client::AppMovieQuery::Recommend { period: 0 },
            app_movies: Vec::new(),
            app_period: 0,
            app_periods: Vec::new(),
            app_title: String::new(),
            app_has_next: false,
            app_loading: false,
            app_error: None,
            app_req_id: 1,
            active_app_req: 1,
            actor_tab: 0,
            actor_page: 1,
            actor_groups: Vec::new(),
            actor_items: Vec::new(),
            actor_loading: false,
            actor_error: None,
            actor_req_id: 1,
            active_actor_req: 1,
            actor_bio: None,
            actor_bio_loading: false,
            actor_bio_error: None,
            actor_bio_req_id: 1,
            active_bio_req: 1,
            related_lists: Vec::new(),
            hot_keywords: Vec::new(),
            official_domains: Vec::new(),
            search_input: String::new(),
            search_kind: "all".to_string(),
            search_sort_by: "0".to_string(),
            search_use_app: false,
            app_search_known_last_page: None,
            search_app_movie_type: "all".to_string(),
            search_app_sort_by: "relevance".to_string(),
            search_app_filter_by: "all".to_string(),
            columns,
            focus_search: false,
            session_status: None,
            session_checking: false,
            toasts: Vec::new(),
            tunnel_online: false,
            tunnel_check: None,
            tunnel_status_msg: if tunnel_enabled_init {
                "SSH 隧道正在启动…".to_string()
            } else {
                "未使用内置 SSH 隧道（直连或自定义代理）".to_string()
            },
            network_test_result: None,
            network_testing: false,
            cookie_file_path: cookie_file_init,
            index,
            index_error,
            index_query: String::new(),
            index_tab: IndexTab::Movies,
            index_results_movies: Vec::new(),
            index_results_magnets: Vec::new(),
            index_searched: false,
            subs: subs_init,
            subs_loading: false,
            subs_last_result: None,
            sub_input_kind: SubKind::Keyword,
            sub_input: String::new(),
            downloads: downloads_init,
            download_refreshing: false,
            download_last_error: None,
            download_last_msg: None,
            download_last_refresh: None,
            magnet_sending: HashSet::new(),
            show_submit_magnet: false,
            submit_link: String::new(),
            submit_name: String::new(),
            submit_name_auto: String::new(),
            submit_size: String::new(),
            submit_unit: "GB".to_string(),
            submit_files: String::new(),
            submit_cn: false,
            submit_hd: false,
            submit_busy: false,
            submit_error: None,
            qb_password_draft: qb_password_init,
            aria2_token_draft: aria2_token_init,
            tabs: vec![initial_tab],
            active_tab: 0,
            tray: None,
            quit_requested: false,
            poll_paused: false,
            close_to_tray: false,
            start_minimized_active: start_minimized,
            clipboard: None,
            last_clipboard_text: String::new(),
            own_clipboard_copies: Vec::new(),
            last_clipboard_poll: None,
            clipboard_status: "剪贴板监听未开启（可在设置开启：复制番号自动打开详情）".into(),
            show_palette: false,
            palette_input: String::new(),
            download_last_list: Vec::new(),
            pending_delete: None,
            download_control_busy: false,
            auto_dl_inflight: HashSet::new(),
            auto_dl_summary: String::new(),
            app_captcha_tex: None,
            app_captcha_key: String::new(),
            app_captcha_loading: false,
            app_captcha_exp: 0,
            app_login_pwd_draft: app_login_pwd_init,
            show_device_import: false,
            device_import_id: String::new(),
            device_import_secret: String::new(),
            device_import_uuid: String::new(),
            device_import_status: String::new(),
            app_captcha_input: String::new(),
            app_jwt_status: if app_jwt_has {
                Some(Ok(format!("已保存 App JWT（用户 {app_jwt_user_label}）")))
            } else {
                None
            },
            app_hub_tab: AppHubTab::Advanced,
            app_jwt_movies: Vec::new(),
            app_jwt_reviews: Vec::new(),
            app_jwt_notifs: Vec::new(),
            app_jwt_play_sources: Vec::new(),
            app_jwt_title: String::new(),
            app_jwt_loading: false,
            app_jwt_error: None,
            adv_q: String::new(),
            adv_filter_by: String::new(),
            adv_sort_by: "score".to_string(),
            adv_page: 1,
            rank_kind: "movies".to_string(),
            rank_type: "censored".to_string(),
            rank_period: "daily".to_string(),
            rank_page: 1,
            review_feed_kind: "discover".to_string(),
            review_feed_page: 1,
            notif_page: 1,
            notif_has_more: false,
            info_tab: InfoHubTab::Articles,
            info_loading: false,
            info_error: None,
            articles: Vec::new(),
            articles_page: 0,
            articles_has_more: false,
            article_detail: None,
            helps: Vec::new(),
            magnet_apps: Vec::new(),
            plans: None,
            plans_version: "v3".to_string(),
            index_cloud_syncing: false,
            index_cloud_status: String::new(),
            update_checking: false,
            update_info: None,
            update_check_msg: None,
            update_staging: false,
            update_staged_exe: None,
            show_play_sources_modal: false,
            settings_scroll_end: false,
            last_retry_check: None,
            last_notif_check: None,
            notif_badge_checking: false,
            notif_unread_badge: 0,
            magnet_search_q: String::new(),
            magnet_search_page: 1,
            magnet_hits: Vec::new(),
            following_tags: Vec::new(),
            backup_pwd_input: String::new(),
            backup_remote_files: Vec::new(),
            backup_status_msg: String::new(),
            show_restore_confirm: None,
            meta_overrides: crate::meta_override::MetaOverrideStore::load(),
            show_meta_edit_modal: false,
            meta_edit_draft: crate::meta_override::MetadataOverride::default(),
            meta_edit_actors_add_s: String::new(),
            meta_edit_actors_remove_s: String::new(),
            meta_edit_tags_add_s: String::new(),
            meta_edit_tags_remove_s: String::new(),
            meta_reconcile_lines: Vec::new(),
            lib_rating_min_stars: 0,
            lib_rating_sort: 0,
            inspect_busy: false,
            inspect_rx: None,
            inspect_result: None,
            inspect_error: None,
            show_inspect_modal: false,
            inspect_shots: Vec::new(),
            inspect_shot_rx: None,
            inspect_shot_bytes: std::collections::HashMap::new(),
            inspect_selected_shot: None,
            domain_refreshing: false,
            domain_refresh_rx: None,
            cred_status_msg: String::new(),
            confirm_clear_creds: false,
            webdav_password_draft: webdav_pwd_init,
            webdav_busy: false,
            webdav_rx: None,
            webdav_status_msg: String::new(),
            webdav_remote_files: Vec::new(),
            last_webdav_auto_sync: None,
            misc_task_busy: false,
            misc_task_rx: None,
            card_cover_rx: None,
            card_cover_loaded: None,
            detail_local_paths_cache: None,
            profiles: crate::profiles::ProfileStore::load(),
            profile_label_input: String::new(),
            profile_delete_confirm: None,
            show_profile_modal: false,
            tag_catalog: Vec::new(),
            selected_tags: HashSet::new(),
            adv_filter_tokens: String::new(),
            adv_use_tag_panel: true,
            show_image_search: false,
            image_search_path: String::new(),
            image_search_busy: false,
            image_search_results: Vec::new(),
            image_search_error: None,
            external_playing: HashSet::new(),
            media_folder_input: String::new(),
            media_fetch_online: true,
            media_scraping: false,
            media_scrape_status: String::new(),
            auto_start_enabled: crate::autostart::is_autostart_enabled(),
            offline_115_cookie_input: String::new(),
            offline_115_cookie_draft: offline_115_cookie_draft_init,
            show_offline_push_modal: false,
            offline_push_urls: String::new(),
            offline_push_busy: false,
            smart_store: crate::smart_lists::SmartListStore::load(),
            active_smart_rule_id: String::new(),
            smart_results: Vec::new(),
            smart_draft: crate::smart_lists::SmartRule::default(),
            smart_tags_input: String::new(),
            smart_ex_tags_input: String::new(),
            show_card_modal: None,
            card_theme_id: "midnight".to_string(),
            card_tex: None,
            card_preview_path: String::new(),
            show_annual_modal: false,
            annual_tex: None,
            annual_path: String::new(),
            nav_collapsed: false,
            nav_groups_open: [true, true, true, true, true],
            settings_section: 0,
            settings_target: None,
            browse_scroll_top: false,
            palette_sel: 0,
            onboarding_step: 0,
            onboarding_done_flag: cfg_onboarding_done_init,
            force_show_onboarding: std::env::args().any(|a| a == "--onboarding"),
        };

        crate::theme::apply_appearance(ctx, &cfg_theme, cfg_scale);

        // 创建系统托盘（失败不影响主程序运行）
        match TrayHandle::create(icon_rgba(), 64, 64, tray_initial_auto_poll) {
            Ok(t) => app.tray = Some(t),
            Err(e) => app.toast(format!("系统托盘创建失败：{e}")),
        }
        if app.cfg.clipboard.watch_clipboard {
            match arboard::Clipboard::new() {
                Ok(cb) => app.clipboard = Some(cb),
                Err(e) => app.clipboard_status = format!("剪贴板初始化失败：{e}"),
            }
        }

        for arg in std::env::args() {
            match arg.as_str() {
                "--tab=reviews" => app.detail_tab = DetailTab::Reviews,
                "--tab=related" => app.detail_tab = DetailTab::Related,
                "--tab=samples" => app.detail_tab = DetailTab::Samples,
                _ => {}
            }
        }

        if let Err(e) =
            crate::config::ensure_readable_json::<AppConfig>(&crate::config::config_path())
        {
            app.toast(e);
        }

        let is_demo_arg = std::env::args().any(|a| a.starts_with("--demo"));
        if app.cfg.tunnel.enabled && !is_demo_arg {
            let _ = app.cmd_tx.send(WorkerCmd::EnsureTunnel {
                tunnel: app.cfg.tunnel.clone(),
            });
        }

        if std::env::args().any(|a| a == "--demo-detail") {
            app.load_demo_fixture();
            if let Some(first) = app.list_items.first().cloned() {
                app.open_demo_detail(&first);
            }
        } else if std::env::args().any(|a| a == "--demo") {
            app.load_demo_fixture();
        } else if let Some(open) = initial_open {
            if open.starts_with("magnet:") {
                app.copy_text(open, "已复制磁力链接");
            } else if open.contains("/v/") || open.starts_with("http") {
                app.open_detail_url(open, None);
            } else {
                app.search_input = open;
                app.submit_search();
            }
        } else {
            app.navigate(PageTarget::Home { page: 1 }, false);
        }

        if !is_demo_arg {
            let _ = app.cmd_tx.send(WorkerCmd::FetchStartupMeta {
                proxy: app.cfg.proxy.clone(),
                tunnel: app.cfg.tunnel.clone(),
            });
        }

        for arg in std::env::args() {
            if arg == "--view=subs" {
                app.view = View::Subs;
            } else if arg == "--view=downloads" {
                app.view = View::Downloads;
            } else if arg == "--view=index" {
                app.open_index_view();
            } else if arg == "--index-tab=stats" {
                app.open_index_view();
                app.index_tab = IndexTab::Stats;
            } else if let Some(th) = arg.strip_prefix("--theme=") {
                app.cfg.appearance.theme = th.to_string();
                crate::theme::apply_appearance(&app.ctx, th, app.cfg.appearance.font_scale);
            } else if let Some(n) = arg.strip_prefix("--settings-sec=") {
                app.settings_section = n.parse().unwrap_or(0);
            } else if arg == "--palette" {
                app.show_palette = true;
            } else if let Some(href) = arg.strip_prefix("--nav-href=") {
                app.load_demo_fixture();
                app.heading = href.to_string();
                app.current_target = PageTarget::Url {
                    title: href.to_string(),
                    href: href.to_string(),
                };
                app.current_url = format!("https://javdb.com{href}");
            } else if arg == "--view=app-hub" {
                app.view = View::AppHub;
                if app.cfg.app_auth.has_jwt() {
                    app.open_app_hub_tab(AppHubTab::Lucky);
                }
            } else if arg == "--view=info-hub" {
                app.view = View::InfoHub;
                app.open_info_tab(InfoHubTab::Articles);
            } else if arg == "--view=notify" {
                app.view = View::Notify;
            } else if arg == "--view=media-lib" {
                app.view = View::MediaLib;
            } else if arg == "--view=smart-lib" {
                app.open_smart_lib();
            } else if arg == "--view=card-demo" {
                app.open_review_card_demo();
            } else if arg == "--view=settings" {
                app.view = View::Settings;
            } else if arg == "--scroll-bottom=settings" {
                app.settings_scroll_end = true;
            } else if arg == "--view=app-recommend" {
                app.open_app_movies(crate::client::AppMovieQuery::Recommend { period: 0 });
            } else if arg == "--view=actors" {
                app.open_actors_tab(0, 1);
            } else if let Some(id) = arg.strip_prefix("--actor=") {
                app.open_actor_detail(id.to_string());
            } else if let Some(rest) = arg.strip_prefix("--cloud-list=") {
                let id = rest.to_string();
                app.cloud_list_detail = Some((id.clone(), "云端清单".to_string()));
                let u = format!(
                    "{}/users/list_detail?id={}",
                    app.cfg.base_url.trim_end_matches('/'),
                    id
                );
                app.load_cloud_url(&u);
            } else if let Some(rest) = arg.strip_prefix("--cloud=") {
                let sec = match rest {
                    "want" => CloudSection::WantWatch,
                    "watched" => CloudSection::Watched,
                    "recent" => CloudSection::Recent,
                    "actors" => CloudSection::Actors,
                    "codes" => CloudSection::Codes,
                    _ => CloudSection::Lists,
                };
                app.open_cloud_section(sec);
            }
        }

        app
    }

    pub fn load_demo_fixture(&mut self) {
        self.offline_demo = true;
        let home_html = include_str!("../tests/fixtures/home.html");
        let lp = parser::parse_list_page(home_html, "https://javdb.com/", 1);
        self.heading = "精选推荐".to_string();
        self.list_items = lp.items;
        for m in &mut self.list_items {
            self.meta_overrides.apply_to_summary(m);
        }
        for m in &self.list_items {
            let tex = make_demo_cover(&self.ctx, &m.code, &m.id, 640, 430);
            self.images.entries.insert(
                m.cover_url.clone(),
                ImgState::Ready {
                    tex,
                    w: 640,
                    h: 430,
                },
            );
        }
        self.page = 1;
        self.next_href = None;
        self.prev_href = None;
        self.list_error = None;
        self.list_loading = false;
        self.view = View::Browse;
        // 离线样本预览模式：不弹启动提示 Toast，保持首屏干净
    }

    fn open_demo_detail(&mut self, movie: &MovieSummary) {
        let html = if movie.code.contains("RKPrime") || movie.id.ends_with("1mM") {
            include_str!("../tests/fixtures/detail_mOz1mM.html")
        } else {
            include_str!("../tests/fixtures/detail_z4m14b.html")
        };
        let mut d = parser::parse_movie_detail(html, &movie.path).unwrap_or_default();
        // 用卡片自身的番号与封面填充，演示更直观
        d.cover_url = movie.cover_url.clone();
        self.library.record_history(movie.clone());
        for (i, url) in d.samples.iter().enumerate() {
            let tex = make_demo_cover(
                &self.ctx,
                &format!("{} #{}", d.code, i + 1),
                &format!("sample{i}{}", d.id),
                1280,
                720,
            );
            self.images.entries.insert(
                url.clone(),
                ImgState::Ready {
                    tex,
                    w: 1280,
                    h: 720,
                },
            );
        }
        self.detail_official = Some(d.clone());
        self.meta_overrides.apply_to_detail(&mut d);
        self.detail = Some(d.clone());
        self.detail_from_cache = true;
        self.detail_loading = false;
        self.detail_error = None;
        self.magnet_selected.clear();
        self.view = View::Detail;
        let rev_html = include_str!("../tests/fixtures/_v_z4m14b_reviews_lastest.html");
        let rp = parser::parse_reviews(rev_html, &movie.path);
        self.reviews = rp.items;
        self.reviews_next_url = rp.next_page_url;
        self.reviews_notice = None;
        self.reviews_error = None;
        self.reviews_loading = false;
        self.reviews_for_url = d.url.clone();
        for g in &d.related_groups {
            for it in &g.items {
                let tex = make_demo_cover(&self.ctx, &it.code, &format!("rel-{}", it.id), 640, 430);
                self.images.entries.insert(
                    it.cover_url.clone(),
                    ImgState::Ready {
                        tex,
                        w: 640,
                        h: 430,
                    },
                );
            }
        }
    }

    fn reset_reviews_state(&mut self) {
        self.reviews.clear();
        self.reviews_for_url.clear();
        self.reviews_loading = false;
        self.reviews_error = None;
        self.reviews_next_url = None;
        self.reviews_notice = None;
        self.review_only_with_magnet = false;
    }

    fn request_reviews(&mut self, movie_url: String, page_url: String, append: bool) {
        self.reviews_for_url = movie_url.clone();
        self.reviews_loading = true;
        if !append {
            self.reviews_error = None;
            self.reviews_notice = None;
        }
        let _ = self.cmd_tx.send(WorkerCmd::FetchReviews {
            base_url: self.cfg.base_url.clone(),
            movie_url,
            page_url,
            cookie: self.cfg.cookie_plain(),
            proxy: self.cfg.proxy.clone(),
            tunnel: self.cfg.tunnel.clone(),
        });
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.toasts.push((msg.into(), Instant::now()));
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    fn copy_text(&mut self, text: String, tip: &str) {
        self.ctx.copy_text(text.clone());
        self.own_clipboard_copies
            .retain(|(_, t)| t.elapsed() < Duration::from_secs(12));
        self.own_clipboard_copies.push((text, Instant::now()));
        self.toast(tip.to_string());
    }

    fn invalidate_browse_results(&mut self) {
        self.active_list_request = 0;
        self.list_loading = false;
        self.list_error = None;
        self.list_items.clear();
        self.entities.clear();
        self.current_url.clear();
        self.prev_href = None;
        self.next_href = None;
        self.heading = Self::target_title(&self.current_target);
        self.page = self.current_target.page_num();
    }

    fn fetch_list(&mut self, target: PageTarget, force: bool) {
        self.offline_demo = false;
        self.list_request_id += 1;
        self.active_list_request = self.list_request_id;
        if self.current_target != target {
            self.list_items.clear();
            self.heading = Self::target_title(&target);
            self.page = target.page_num();
            self.prev_href = None;
            self.next_href = None;
        }
        // G-10：切换搜索词/筛选条件时重置已知的末页缓存
        let same_app_query = match (&self.current_target, &target) {
            (
                PageTarget::Search {
                    query: q1,
                    kind: k1,
                    ..
                },
                PageTarget::Search {
                    query: q2,
                    kind: k2,
                    ..
                },
            ) => q1 == q2 && k1 == k2,
            _ => false,
        };
        if !same_app_query {
            self.app_search_known_last_page = None;
        }
        self.list_loading = true;
        self.list_error = None;
        self.entities.clear();
        self.current_target = target.clone();
        self.current_url = target.to_url(&self.cfg.base_url);
        if self.search_use_app && self.cfg.app_auth.has_jwt() {
            if let PageTarget::Search {
                query, kind, page, ..
            } = &target
            {
                // G-09：App /api/v2/search 无 preview（预览图）筛选对应值；preview 自动回退网页搜索，避免静默返回全部
                if kind == "preview" {
                    let _ = self.cmd_tx.send(WorkerCmd::FetchList {
                        request_id: self.list_request_id,
                        target: target.clone(),
                        base_url: self.cfg.base_url.clone(),
                        cookie: self.cfg.cookie_plain(),
                        proxy: self.cfg.proxy.clone(),
                        tunnel: self.cfg.tunnel.clone(),
                        force: true,
                    });
                    return;
                }
                let _ = self.cmd_tx.send(WorkerCmd::AppSearch {
                    jwt: self.cfg.app_auth.jwt(),
                    request_id: self.list_request_id,
                    query: query.clone(),
                    kind: kind.clone(),
                    movie_type: self.search_app_movie_type.clone(),
                    sort_by: self.search_app_sort_by.clone(),
                    filter_by: self.search_app_filter_by.clone(),
                    page: *page,
                    proxy: self.cfg.proxy.clone(),
                    tunnel: self.cfg.tunnel.clone(),
                });
                return;
            }
        }
        let _ = self.cmd_tx.send(WorkerCmd::FetchList {
            request_id: self.list_request_id,
            target,
            base_url: self.cfg.base_url.clone(),
            proxy: self.cfg.proxy.clone(),
            tunnel: self.cfg.tunnel.clone(),
            cookie: self.cfg.cookie_plain(),
            force,
        });
    }

    fn navigate(&mut self, target: PageTarget, push_history: bool) {
        if push_history {
            self.tabs[self.active_tab].remember(&target);
        }
        if let PageTarget::Search {
            query, kind, sort, ..
        } = &target
        {
            self.search_input.clone_from(query);
            self.search_kind.clone_from(kind);
            self.search_sort_by.clone_from(sort);
        } else if matches!(self.current_target, PageTarget::Search { .. }) {
            self.search_input.clear();
        }
        self.view = View::Browse;
        self.close_preview();
        // 更新当前标签的目标；若开启了新标签（新搜索/新入口）复用活动标签即可
        self.sync_active_tab_target(&target);
        self.fetch_list(target, false);
    }

    fn sync_active_tab_target(&mut self, target: &PageTarget) {
        if self.tabs.is_empty() {
            self.tabs.push(BrowseTab {
                title: Self::target_title(target),
                target: target.clone(),
                history: Vec::new(),
            });
            self.active_tab = 0;
            return;
        }
        self.active_tab = self.active_tab.min(self.tabs.len() - 1);
        self.tabs[self.active_tab].target = target.clone();
        self.tabs[self.active_tab].title = Self::target_title(target);
    }

    fn target_title(target: &PageTarget) -> String {
        match target {
            PageTarget::Home { .. } => "首页".to_string(),
            PageTarget::Search { query, .. } => format!("搜索：{query}"),
            PageTarget::Url { title, .. } => title.clone(),
        }
    }

    fn switch_to_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        if idx == self.active_tab {
            self.view = View::Browse;
            self.close_preview();
            return;
        }
        self.active_tab = idx;
        self.navigate(self.tabs[idx].target.clone(), false);
    }

    fn new_tab_with(&mut self, target: PageTarget) {
        self.tabs.push(BrowseTab::home());
        self.active_tab = self.tabs.len() - 1;
        self.navigate(target, false);
    }

    fn close_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() || self.tabs.len() == 1 {
            return;
        }
        self.tabs.remove(idx);
        if idx != self.active_tab {
            if idx < self.active_tab {
                self.active_tab -= 1;
            }
            return;
        }
        self.active_tab = idx.min(self.tabs.len() - 1);
        self.navigate(self.tabs[self.active_tab].target.clone(), false);
    }

    fn detail_url_allowed(&self, url: &str) -> bool {
        crate::http_safety::detail_url(&self.cfg.base_url, url).is_ok()
    }

    fn open_detail_url(&mut self, url: String, movie: Option<MovieSummary>) {
        let url = match crate::http_safety::detail_url(&self.cfg.base_url, &url) {
            Ok(url) => url,
            Err(error) => {
                self.toast(error);
                return;
            }
        };
        if self.offline_demo {
            if let Some(m) = movie
                .clone()
                .or_else(|| self.list_items.iter().find(|m| m.path == url).cloned())
            {
                if self.view != View::Detail {
                    self.detail_origin = self.view;
                    self.detail_trail.clear();
                }
                self.close_preview();
                self.open_demo_detail(&m);
                return;
            }
        }
        if self.view != View::Detail {
            self.detail_origin = self.view;
            self.detail_trail.clear();
        } else if !self.pending_detail_url.is_empty() && url != self.pending_detail_url {
            self.detail_trail
                .push((self.pending_detail_url.clone(), self.detail_tab));
            if self.detail_trail.len() > 30 {
                self.detail_trail.remove(0);
            }
        }
        self.load_detail(url, movie);
    }

    fn load_detail(&mut self, url: String, movie: Option<MovieSummary>) {
        if let Some(m) = movie {
            self.library.record_history(m);
        }
        self.view = View::Detail;
        self.pending_detail_url = url.clone();
        self.detail = None;
        self.detail_official = None;
        self.detail_loading = true;
        self.detail_error = None;
        self.close_preview();
        self.reset_reviews_state();
        self.related_lists.clear();
        let mid = url
            .split("/v/")
            .nth(1)
            .unwrap_or("")
            .trim_end_matches('/')
            .split('?')
            .next()
            .unwrap_or("")
            .to_string();
        if !mid.is_empty() {
            let _ = self.cmd_tx.send(WorkerCmd::FetchRelatedLists {
                movie_id: mid,
                movie_url: url.clone(),
                proxy: self.cfg.proxy.clone(),
                tunnel: self.cfg.tunnel.clone(),
            });
        }
        self.detail_request_id += 1;
        self.active_detail_request = self.detail_request_id;
        let _ = self.cmd_tx.send(WorkerCmd::FetchDetail {
            request_id: self.detail_request_id,
            url,
            cookie: self.cfg.cookie_plain(),
            proxy: self.cfg.proxy.clone(),
            tunnel: self.cfg.tunnel.clone(),
            base_url: self.cfg.base_url.clone(),
            force: false,
        });
    }

    fn submit_search(&mut self) {
        let q = self.search_input.trim().to_string();
        if q.is_empty() {
            self.toast("请输入搜索关键字或番号");
            return;
        }
        if q.starts_with("/v/") || (q.starts_with("http") && q.contains("/v/")) {
            self.open_detail_url(q, None);
            return;
        }
        if q.starts_with("magnet:") {
            self.copy_text(q, "已复制磁力链接到剪贴板");
            return;
        }
        self.library.record_search(&q);
        let kind = self.search_kind.clone();
        let target = PageTarget::Search {
            query: q,
            kind,
            filter: "all".to_string(),
            page: 1,
            sort: self.search_sort_by.clone(),
        };
        let use_new_tab = self.tabs.len() < MAX_TABS
            && (self.view != View::Browse
                || !matches!(self.current_target, PageTarget::Home { .. }));
        if use_new_tab {
            self.new_tab_with(target);
        } else {
            self.navigate(target, true);
        }
    }

    fn drain_events(&mut self) {
        let mut events = Vec::new();
        while let Ok(ev) = self.ev_rx.try_recv() {
            events.push(ev);
        }
        for ev in events {
            self.images.handle_event(&self.ctx, &ev);
            match ev {
                WorkerEvent::ListResult { request_id, result } => {
                    if request_id == self.active_list_request {
                        self.list_loading = false;
                        match result {
                            Ok(lp) => {
                                self.heading = lp.heading;
                                self.list_items = lp.items;
                                for m in &mut self.list_items {
                                    self.meta_overrides.apply_to_summary(m);
                                }
                                self.page = lp.page;
                                self.next_href = lp.next_href;
                                self.prev_href = lp.prev_href;
                                if let Some(idx) = &self.index {
                                    let _ = idx.upsert_movies(&self.list_items, "list");
                                }
                            }
                            Err(e) => self.list_error = Some(e),
                        }
                    }
                }
                WorkerEvent::SearchResult { request_id, result } => {
                    if request_id == self.active_list_request {
                        self.list_loading = false;
                        match result {
                            Ok(sr) => {
                                let heading_q = match &self.current_target {
                                    PageTarget::Search { query, .. } => query.clone(),
                                    _ => self.search_input.trim().to_string(),
                                };
                                self.heading = format!("搜索：{}", heading_q);
                                self.list_items = sr.movies.items;
                                for m in &mut self.list_items {
                                    self.meta_overrides.apply_to_summary(m);
                                }
                                self.entities = sr.entities;
                                self.page = sr.movies.page;
                                self.next_href = sr.movies.next_href;
                                self.prev_href = sr.movies.prev_href;
                                if let Some(idx) = &self.index {
                                    let _ = idx.upsert_movies(&self.list_items, "search");
                                }
                                if let Some(b) = sr.blocked_message {
                                    self.list_error = Some(b);
                                }
                            }
                            Err(e) => self.list_error = Some(e),
                        }
                    }
                }
                WorkerEvent::AppSearchResult { request_id, result } => {
                    if request_id == self.active_list_request {
                        self.list_loading = false;
                        match result {
                            Ok((ms, has_more)) => {
                                let q = match &self.current_target {
                                    PageTarget::Search { query, .. } => query.clone(),
                                    _ => self.search_input.trim().to_string(),
                                };
                                self.heading = format!("搜索：{}（App 原生）", q);
                                let cur_page = match &self.current_target {
                                    PageTarget::Search { page, .. } => *page,
                                    _ => 1,
                                };
                                // G-10：若翻到多出来的空白末页，自动退回上一页并记住末页，隐藏「下一页」按钮
                                if ms.is_empty() && cur_page > 1 {
                                    let fallback_page = cur_page - 1;
                                    self.app_search_known_last_page = Some(fallback_page);
                                    if let Some(new_target) =
                                        target_with_page(&self.current_target, fallback_page)
                                    {
                                        self.fetch_list(new_target, false);
                                    }
                                    return;
                                }
                                self.list_items = ms;
                                for m in &mut self.list_items {
                                    self.meta_overrides.apply_to_summary(m);
                                }
                                self.entities.clear();
                                self.page = cur_page;
                                let effective_has_more = has_more
                                    && self
                                        .app_search_known_last_page
                                        .is_none_or(|last| cur_page < last);
                                self.next_href = if effective_has_more {
                                    Some(format!("app:next:{cur_page}"))
                                } else {
                                    None
                                };
                                self.prev_href = if cur_page > 1 {
                                    Some(format!("app:prev:{cur_page}"))
                                } else {
                                    None
                                };
                                self.list_error = None;
                                if let Some(idx) = &self.index {
                                    let _ = idx.upsert_movies(&self.list_items, "search");
                                }
                            }
                            Err(e) => self.list_error = Some(e),
                        }
                    }
                }

                WorkerEvent::DetailResult {
                    request_id,
                    detail,
                    from_cache,
                } => {
                    if request_id == self.active_detail_request {
                        self.detail_loading = false;
                        match detail {
                            Ok(d) => {
                                if let Some(m) = self.find_summary_by_detail(&d) {
                                    self.library.record_history(m);
                                }
                                let movie_url = d.url.clone();
                                let reviews_url = if d.reviews_url.is_empty() {
                                    format!("{}/reviews/lastest", movie_url.trim_end_matches('/'))
                                } else {
                                    d.reviews_url.clone()
                                };
                                if let Some(idx) = &self.index {
                                    let _ = idx.upsert_detail(&d);
                                }
                                self.detail_official = Some(d.clone());
                                let mut d = d;
                                self.meta_overrides.apply_to_detail(&mut d);
                                self.detail = Some(d);
                                self.detail_from_cache = from_cache;
                                self.magnet_selected.clear();
                                if self.offline_demo {
                                    let rev_html = include_str!(
                                        "../tests/fixtures/_v_z4m14b_reviews_lastest.html"
                                    );
                                    let rp = parser::parse_reviews(rev_html, &movie_url);
                                    self.reviews = rp.items;
                                    self.reviews_next_url = None;
                                    self.reviews_for_url = movie_url;
                                } else {
                                    self.request_reviews(movie_url, reviews_url, false);
                                }
                            }
                            Err(e) => self.detail_error = Some(e),
                        }
                    }
                }
                WorkerEvent::SessionChecked { request_id, result } => {
                    if !self.requests.session.matches(request_id) {
                        continue;
                    }
                    self.session_checking = false;
                    match &result {
                        Ok(p) => {
                            let label = if p.username.is_empty() {
                                p.email.clone()
                            } else {
                                format!("{} ({})", p.username, p.user_type)
                            };
                            self.session_status = Some(Ok(format!("已登录：{label}")));
                            self.toast("Cookie 登录态验证成功");
                        }
                        Err(e) => {
                            self.session_status = Some(Err(e.clone()));
                            self.toast("Cookie 验证失败");
                        }
                    }
                }
                WorkerEvent::ReviewPosted { result } => match result {
                    Ok(msg) => self.toast(msg),
                    Err(e) => self.toast(format!("同步失败：{e}")),
                },
                WorkerEvent::TunnelStatus { running, detail } => {
                    self.tunnel_status_msg = detail;
                    self.tunnel_online = running && self.cfg.tunnel.enabled;
                    self.tunnel_check = None;
                }
                WorkerEvent::NetworkTested { result } => {
                    self.network_testing = false;
                    match result {
                        Ok(s) => {
                            self.toast(s.clone());
                            self.network_test_result = Some(s);
                        }
                        Err(e) => {
                            self.toast("网络测试未通过，请查看结果详情");
                            self.network_test_result = Some(e);
                        }
                    }
                }
                WorkerEvent::ReviewsLoaded {
                    movie_url,
                    append,
                    result,
                } => {
                    if movie_url == self.reviews_for_url {
                        self.reviews_loading = false;
                        match result {
                            Ok(page) => {
                                if append {
                                    for it in &page.items {
                                        if !self.reviews.iter().any(|x| x.id == it.id) {
                                            self.reviews.push(it.clone());
                                        }
                                    }
                                } else {
                                    self.reviews = page.items.clone();
                                }
                                if let Some(idx) = &self.index {
                                    if let Some(mid) = movie_url.split("/v/").nth(1) {
                                        let mid = mid
                                            .trim_end_matches('/')
                                            .split('?')
                                            .next()
                                            .unwrap_or("")
                                            .to_string();
                                        let _ = idx.upsert_reviews(&mid, &page.items);
                                    }
                                }
                                self.reviews_next_url = page.next_page_url;
                                self.reviews_notice = page.notice;
                                self.reviews_error = None;
                            }
                            Err(e) => {
                                if append {
                                    self.toast(format!("加载更多短评失败：{e}"));
                                } else {
                                    self.reviews_error = Some(e);
                                }
                            }
                        }
                    }
                }
                WorkerEvent::ReviewActionDone {
                    message,
                    liked_url,
                    refresh_reviews_for,
                } => {
                    self.review_action_busy = false;
                    match message {
                        Ok(msg) => {
                            if let Some(url) = liked_url {
                                self.liked_local.insert(url.clone());
                                for r in self.reviews.iter_mut() {
                                    if r.like_url == url {
                                        r.likes += 1;
                                    }
                                }
                                self.toast(msg.clone());
                            }
                            if let Some(murl) = refresh_reviews_for {
                                self.new_review_content.clear();
                                self.toast(msg);
                                let page1 = if let Some(d) = &self.detail {
                                    if d.reviews_url.is_empty() {
                                        format!("{}/reviews/lastest", murl.trim_end_matches('/'))
                                    } else {
                                        d.reviews_url.clone()
                                    }
                                } else {
                                    format!("{}/reviews/lastest", murl.trim_end_matches('/'))
                                };
                                self.request_reviews(murl, page1, false);
                            }
                        }
                        Err(e) => self.toast(format!("操作失败：{e}")),
                    }
                }
                WorkerEvent::CloudLoaded { request_id, result } => {
                    if request_id == self.active_cloud_request {
                        self.cloud_loading = false;
                        match result {
                            Ok(p) => {
                                self.cloud_page = Some(p);
                                self.cloud_error = None;
                            }
                            Err(e) => self.cloud_error = Some(e),
                        }
                    }
                }
                WorkerEvent::ListOptionsLoaded { result } => {
                    self.list_options_loading = false;
                    match result {
                        Ok(opts) => {
                            self.list_options = opts;
                            self.list_options_error = None;
                        }
                        Err(e) => self.list_options_error = Some(e),
                    }
                }
                WorkerEvent::CloudActionDone {
                    result,
                    refresh_options,
                    refresh_cloud_page,
                } => {
                    self.cloud_action_busy = false;
                    self.renaming_list = None;
                    match result {
                        Ok(msg) => {
                            self.toast(msg);
                            self.new_list_name.clear();
                        }
                        Err(e) => self.toast(format!("云端操作未成功：{e}")),
                    }
                    if refresh_options && self.show_list_modal {
                        self.request_list_options();
                    }
                    if refresh_cloud_page
                        && self.view == View::Cloud
                        && !self.cloud_page_path.is_empty()
                    {
                        self.cloud_selected.clear();
                        self.cloud_select_mode = false;
                        let path = self.cloud_page_path.clone();
                        self.load_cloud_url(&path);
                    }
                }
                WorkerEvent::AppMoviesLoaded {
                    request_id,
                    period,
                    periods,
                    title,
                    result,
                } => {
                    if request_id == self.active_app_req {
                        self.app_loading = false;
                        match result {
                            Ok((items, has_next)) => {
                                self.app_movies = items;
                                self.app_has_next = has_next;
                                self.app_period = period;
                                if !periods.is_empty() {
                                    self.app_periods = periods;
                                }
                                self.app_title = title;
                                self.app_error = None;
                            }
                            Err(e) => self.app_error = Some(e),
                        }
                    }
                }
                WorkerEvent::ActorsLoaded { request_id, result } => {
                    if request_id == self.active_actor_req {
                        self.actor_loading = false;
                        match result {
                            Ok(crate::client::ActorsPayload::Groups(g)) => {
                                self.actor_groups = g;
                                self.actor_items.clear();
                                self.actor_error = None;
                            }
                            Ok(crate::client::ActorsPayload::List(list)) => {
                                self.actor_items = list;
                                self.actor_error = None;
                            }
                            Err(e) => self.actor_error = Some(e),
                        }
                    }
                }
                WorkerEvent::ActorDetailLoaded { request_id, result } => {
                    if request_id == self.active_bio_req {
                        self.actor_bio_loading = false;
                        match result {
                            Ok(bio) => {
                                self.actor_bio = Some(bio);
                                self.actor_bio_error = None;
                            }
                            Err(e) => self.actor_bio_error = Some(e),
                        }
                    }
                }
                WorkerEvent::RelatedListsLoaded { movie_url, result } => {
                    if self
                        .detail
                        .as_ref()
                        .map(|d| d.url == movie_url)
                        .unwrap_or(false)
                    {
                        if let Ok(lists) = result {
                            self.related_lists = lists;
                        }
                    }
                }
                WorkerEvent::StartupMetaLoaded {
                    hot_keywords,
                    magnet_keywords: _,
                    official_domains,
                } => {
                    if !hot_keywords.is_empty() {
                        self.hot_keywords = hot_keywords;
                    }
                    if !official_domains.is_empty() {
                        self.official_domains = official_domains;
                    }
                }
                WorkerEvent::PreviewMp4Exported { result } => match result {
                    Ok(path) => {
                        self.toast(path.clone());
                        if let Some(d) = &self.detail {
                            if let Some(idx) = &self.index {
                                let _ = idx.upsert_preview(&d.code, &d.title, &path);
                            }
                        }
                    }
                    Err(e) => self.toast(format!("预览导出失败：{e}")),
                },
                WorkerEvent::SubscriptionsPolled { outcomes } => {
                    self.subs_loading = false;
                    let created = self.subs.apply_results(outcomes);
                    self.subs.save();
                    self.subs_last_result = Some(self.subs.last_poll_summary.clone());
                    if !created.is_empty() {
                        if let Some(idx) = &self.index {
                            let items: Vec<MovieSummary> =
                                created.iter().map(|n| n.movie.clone()).collect();
                            let _ = idx.upsert_movies(&items, "subs");
                        }
                        self.maybe_auto_download(&created);
                        if self.cfg.subs.windows_toast {
                            let title = format!("JavDB 追更：{} 部新片", created.len());
                            let mut body = created
                                .iter()
                                .take(3)
                                .map(|n| format!("{} {}", n.sub_label, n.movie.code))
                                .collect::<Vec<_>>()
                                .join(" · ");
                            if created.len() > 3 {
                                body.push_str(" 等");
                            }
                            std::thread::spawn(move || {
                                crate::notify::windows_toast(&title, &body);
                            });
                        }
                        self.ctx
                            .send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                                egui::UserAttentionType::Informational,
                            ));
                        self.toast(format!(
                            "订阅发现 {} 部新片，可在「订阅追更」查看",
                            created.len()
                        ));
                    } else if self.subs_loading == false && !self.subs.last_poll_summary.is_empty()
                    {
                        // 无新片时不打扰，仅保留上次检查时间
                    }
                }
                WorkerEvent::MagnetSubmitted { result } => {
                    self.submit_busy = false;
                    match result {
                        Ok(msg) => {
                            self.toast(format!("提交磁链成功：{msg}"));
                            self.show_submit_magnet = false;
                            self.submit_link.clear();
                            self.submit_name.clear();
                            self.submit_name_auto.clear();
                            self.submit_size.clear();
                            self.submit_files.clear();
                            self.submit_cn = false;
                            self.submit_hd = false;
                            self.submit_error = None;
                            self.reload_detail_force();
                        }
                        Err(e) => {
                            self.submit_error = Some(e.clone());
                            self.toast(format!("提交磁链失败：{e}"));
                        }
                    }
                }
                WorkerEvent::DownloaderAction { result } => {
                    self.magnet_sending.clear();
                    match result {
                        Ok(msg) => {
                            self.toast(msg);
                            self.refresh_downloads(false);
                        }
                        Err(e) => self.toast(format!("发送到下载器失败：{e}")),
                    }
                }
                WorkerEvent::DownloadsRefreshed { result } => {
                    self.download_refreshing = false;
                    self.download_last_refresh = Some(Instant::now());
                    match result {
                        Ok((_items, msgs)) => {
                            self.download_last_error = None;
                            self.download_last_list = _items.clone();
                            for m in msgs {
                                self.toast(m);
                            }
                            self.download_last_msg = Some(format!(
                                "已刷新：{} 个任务（{}）",
                                _items.len(),
                                chrono_like_now()
                            ));
                            self.reload_downloads();
                        }
                        Err(e) => {
                            self.download_last_error = Some(e);
                        }
                    }
                }
                WorkerEvent::DownloadsControlled { result, removed } => {
                    self.download_control_busy = false;
                    if !removed.is_empty() {
                        if let Some(idx) = &self.index {
                            for hash in &removed {
                                idx.remove_download(hash);
                            }
                        }
                        self.download_last_list
                            .retain(|it| !removed.contains(&it.hash));
                        self.reload_downloads();
                    }
                    match result {
                        Ok(msg) => {
                            self.toast(msg);
                            self.refresh_downloads(false);
                        }
                        Err(e) => {
                            self.download_last_error = Some(e.clone());
                            self.toast(format!("下载器操作失败：{e}"));
                        }
                    }
                }
                WorkerEvent::AutoDownloadFinished {
                    results,
                    sent_magnets,
                } => {
                    let mut sent = 0usize;
                    let mut skipped = 0usize;
                    let mut retry_wait = 0usize;
                    let mut errs = 0usize;
                    for (mid, _code, st, _detail) in &results {
                        self.auto_dl_inflight.remove(mid);
                        match st.as_str() {
                            "sent" => sent += 1,
                            "skipped" => skipped += 1,
                            "retry_wait" => retry_wait += 1,
                            _ => errs += 1,
                        }
                    }
                    for (key, url, code, title, _mid) in sent_magnets {
                        let h = quality::magnet_infohash(&url).unwrap_or_else(|| key.clone());
                        if let Some(idx) = &self.index {
                            let _ = idx.upsert_download(&DownloadRecord {
                                hash: h,
                                gid: String::new(),
                                url,
                                name: String::new(),
                                movie_code: code,
                                movie_title: title,
                                client: self.cfg.download.client.clone(),
                                status: "queued".into(),
                                progress: 0.0,
                                save_path: String::new(),
                                content_path: String::new(),
                                size_bytes: 0,
                                added_at: 0,
                                updated_at: 0,
                                post_processed: false,
                                error: String::new(),
                                preview_path: String::new(),
                            });
                        }
                    }
                    self.auto_dl_summary = format!("上次自动下载：成功 {sent}、跳过 {skipped}、待重试 {retry_wait}、失败 {errs}");
                    self.toast(format!("自动下载完成：成功 {sent}，跳过 {skipped}，待重试 {retry_wait}，失败 {errs}"));
                    self.reload_downloads();
                    self.refresh_downloads(false);
                }
                WorkerEvent::AppCaptchaReady { request_id, result } => {
                    if !self.requests.captcha.matches(request_id) {
                        continue;
                    }
                    self.app_captcha_loading = false;
                    match result {
                        Ok(ch) => {
                            self.app_captcha_key = ch.captcha_key.clone();
                            self.app_captcha_exp = subs::now_ts() + ch.expires_in.max(60);
                            self.app_captcha_input.clear();
                            if let Ok(img) = crate::image_cache::decode_image(&ch.image_bytes) {
                                let rgba = img.to_rgba8();
                                let (w, h) = (rgba.width(), rgba.height());
                                let pixels: Vec<Color32> = rgba
                                    .pixels()
                                    .map(|p| {
                                        Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3])
                                    })
                                    .collect();
                                let ci = egui::ColorImage {
                                    size: [w as usize, h as usize],
                                    pixels,
                                };
                                self.app_captcha_tex = Some(self.ctx.load_texture(
                                    "app_captcha",
                                    ci,
                                    egui::TextureOptions::NEAREST,
                                ));
                            } else {
                                self.app_captcha_tex = None;
                                self.toast("验证码图片格式解析失败，请重试");
                            }
                        }
                        Err(e) => {
                            self.app_captcha_tex = None;
                            self.toast(format!("获取图形验证码失败：{e}"));
                        }
                    }
                }
                WorkerEvent::AppLoginResult { request_id, result } => {
                    if !self.requests.login.matches(request_id) {
                        continue;
                    }
                    match result {
                        Ok((r, username, password)) => {
                            let saved = crate::config::save_with_secrets(
                                &mut self.cfg,
                                &["app_jwt", "app_password"],
                                |cfg| {
                                    cfg.app_auth.username = username;
                                    cfg.app_auth.set_password(&password)?;
                                    cfg.app_auth.set_jwt(&r.token, r.exp, &r.username)
                                },
                            );
                            if let Err(e) = saved {
                                self.app_jwt_status =
                                    Some(Err(format!("App 登录成功，但保存失败：{e}")));
                                continue;
                            }
                            self.reset_app_session();
                            self.app_login_pwd_draft = password;
                            self.settings_draft.app_auth = self.cfg.app_auth.clone();
                            self.app_jwt_status = Some(Ok(format!(
                                "App JWT 登录成功：{}（有效期至 {}）",
                                r.username,
                                fmt_ts(r.exp)
                            )));
                            self.toast("App JWT 登录成功，已加密保存");
                            self.open_app_hub_tab(self.app_hub_tab);
                        }
                        Err(e) => {
                            self.app_jwt_status = Some(Err(e.clone()));
                            self.toast(format!("App JWT 登录失败：{e}"));
                            self.request_app_captcha();
                        }
                    }
                }
                WorkerEvent::AppJwtVerified { token, result } => {
                    // 校验只更新当前令牌的元数据，不应重新保存已经退出的旧令牌。
                    if token.is_empty() || self.cfg.app_auth.jwt() != token {
                        continue;
                    }
                    match result {
                        Ok(user) => {
                            let mut next = self.cfg.clone();
                            next.app_auth.jwt_exp = crate::app_auth::decode_jwt_claims(&token).0;
                            next.app_auth.jwt_user = user.clone();
                            match save_config(&next) {
                                Ok(()) => {
                                    self.cfg = next;
                                    self.settings_draft.app_auth.jwt_exp =
                                        self.cfg.app_auth.jwt_exp;
                                    self.settings_draft.app_auth.jwt_user = user.clone();
                                    self.app_jwt_status = Some(Ok(format!("App JWT 有效：{user}")));
                                }
                                Err(e) => {
                                    self.app_jwt_status =
                                        Some(Err(format!("验证成功，保存状态失败：{e}")))
                                }
                            }
                        }
                        Err(e) => {
                            self.app_jwt_status = Some(Err(format!("验证 App JWT 失败：{e}")))
                        }
                    }
                }
                WorkerEvent::AppJwtData {
                    request_id,
                    badge_only,
                    result,
                } => {
                    if badge_only {
                        if self.requests.badge.matches(request_id) {
                            self.notif_badge_checking = false;
                            if let Ok(AppJwtResult::Notifications(items, _)) = result {
                                self.notif_unread_badge =
                                    items.iter().filter(|n| !n.is_read).count();
                                self.update_tray_tooltip();
                            }
                        }
                        continue;
                    }
                    if !self.requests.app.matches(request_id) {
                        continue;
                    }
                    self.app_jwt_loading = false;
                    match result {
                        Ok(AppJwtResult::MagnetHits(hits)) => {
                            self.magnet_hits = hits;
                            self.app_jwt_error = None;
                        }
                        Ok(AppJwtResult::TagList(tags)) => {
                            self.following_tags = tags;
                            self.app_jwt_error = None;
                            self.toast(format!(
                                "已拉取 App 关注标签 {} 个",
                                self.following_tags.len()
                            ));
                        }
                        Ok(AppJwtResult::Movies(ms)) => {
                            self.app_jwt_movies = ms;
                            if let Some(idx) = &self.index {
                                let _ = idx.upsert_movies(&self.app_jwt_movies, "app_jwt");
                            }
                            self.app_jwt_error = None;
                        }
                        Ok(AppJwtResult::Reviews(rv)) => {
                            self.app_jwt_reviews = rv;
                            self.app_jwt_error = None;
                        }
                        Ok(AppJwtResult::Notifications(items, more)) => {
                            if self.notif_page == 1 {
                                self.notif_unread_badge =
                                    items.iter().filter(|n| !n.is_read).count();
                                self.update_tray_tooltip();
                            }
                            self.notif_has_more = more;
                            self.app_jwt_notifs = items;
                            self.app_jwt_error = None;
                        }
                        Ok(AppJwtResult::PlaySources(ps)) => {
                            self.app_jwt_play_sources = ps.clone();
                            if ps.is_empty() {
                                let msg = "未返回 play_sources（非 VIP 或该影片不支持 App 播放源）"
                                    .to_string();
                                self.app_jwt_error = Some(msg.clone());
                                self.toast(msg);
                            } else {
                                self.app_jwt_error = None;
                                if self.view == View::Detail {
                                    self.show_play_sources_modal = true;
                                }
                            }
                        }
                        Ok(AppJwtResult::Message(m)) => {
                            for n in &mut self.app_jwt_notifs {
                                n.is_read = true;
                            }
                            self.notif_unread_badge = 0;
                            self.update_tray_tooltip();
                            self.toast(m);
                            self.app_jwt_error = None;
                        }
                        Err(e) => {
                            self.app_jwt_error = Some(e.clone());
                            if e.contains("JWTVerificationError") {
                                self.app_jwt_status = Some(Err(
                                    "App JWT 已失效，请在「设置中心 → 账号与凭证」重新登录 App"
                                        .into(),
                                ));
                            }
                        }
                    }
                }
                WorkerEvent::AppPublicData { request_id, result } => {
                    if !self.requests.info.matches(request_id) {
                        continue;
                    }
                    self.info_loading = false;
                    match result {
                        Ok(AppPublicResult::Articles(items, more)) => {
                            self.articles = items;
                            self.articles_has_more = more;
                            self.info_error = None;
                        }
                        Ok(AppPublicResult::Article(a)) => {
                            self.article_detail = Some(a);
                            self.info_error = None;
                        }
                        Ok(AppPublicResult::Helps(h)) => {
                            self.helps = h;
                            self.info_error = None;
                        }
                        Ok(AppPublicResult::MagnetApps(m)) => {
                            self.magnet_apps = m;
                            self.info_error = None;
                        }
                        Ok(AppPublicResult::Plans(p)) => {
                            self.plans = Some(p);
                            self.info_error = None;
                        }
                        Err(e) => self.info_error = Some(e),
                    }
                }
                WorkerEvent::CloudSyncProgress {
                    done_pages: _done,
                    total_movies,
                    finished,
                    message,
                } => {
                    self.index_cloud_status = format!(
                        "{message}（累计 {} 条）",
                        if total_movies > 0 {
                            total_movies
                        } else {
                            self.index.as_ref().map(|i| i.movie_count()).unwrap_or(0)
                        }
                    );
                    if finished {
                        self.index_cloud_syncing = false;
                        self.toast(self.index_cloud_status.clone());
                        self.index_search();
                    }
                }
                WorkerEvent::UpdateChecked { result } => {
                    self.update_checking = false;
                    self.update_info = None;
                    self.update_staged_exe = None;
                    // 记录上次完成检查的时间（无论结果是否有新版本）
                    self.cfg.update.last_check_at = crate::subs::now_ts();
                    self.settings_draft.update.last_check_at = self.cfg.update.last_check_at;
                    let _ = save_config(&self.cfg);
                    match result {
                        Ok(Some(info)) => {
                            self.update_check_msg = Some(if info.notes.is_empty() {
                                format!("发现新版本 {}，更新清单签名已验证", info.version)
                            } else {
                                format!(
                                    "发现新版本 {}：{}",
                                    info.version,
                                    info.notes.chars().take(80).collect::<String>()
                                )
                            });
                            self.update_info = Some(info);
                        }
                        Ok(None) => {
                            self.update_check_msg = Some(format!(
                                "当前已是最新版本（v{}）",
                                env!("CARGO_PKG_VERSION")
                            ));
                            self.update_info = None;
                        }
                        Err(e) => self.update_check_msg = Some(format!("检查更新失败：{e}")),
                    }
                }
                WorkerEvent::UpdateStaged { result } => {
                    self.update_staging = false;
                    match result {
                        Ok(p) => {
                            self.update_staged_exe = Some(p);
                            self.toast("更新包已下载并通过校验，点击「立即重启更新」应用");
                        }
                        Err(e) => self.toast(format!("更新包下载失败：{e}")),
                    }
                }
                WorkerEvent::ImageLoaded { .. } | WorkerEvent::ImageReady { .. } => {}
                WorkerEvent::SearchImageDone { request_id, result } => {
                    if !self.requests.image.matches(request_id) {
                        continue;
                    }
                    self.image_search_busy = false;
                    match result {
                        Ok(items) => {
                            self.image_search_results = items;
                            self.image_search_error = None;
                            if self.image_search_results.is_empty() {
                                self.image_search_error =
                                    Some("没有找到相似影片（可换一张清晰的封面图试试）".into());
                            }
                            if !self.show_image_search {
                                self.toast("以图搜片已完成，可从顶栏查看结果");
                            }
                        }
                        Err(e) => {
                            self.image_search_error = Some(e.clone());
                            self.toast(format!("以图搜片失败：{e}"));
                        }
                    }
                }
                WorkerEvent::TagCatalogLoaded { tags } => {
                    self.tag_catalog = tags;
                    self.toast(format!(
                        "已加载 {} 个标签到多选面板",
                        self.tag_catalog.len()
                    ));
                }
                WorkerEvent::ExternalPlayEnded {
                    target,
                    code,
                    position_sec,
                    err,
                } => {
                    self.external_playing.remove(&target);
                    if err.is_none() && position_sec >= 120 {
                        if let Some(idx) = &self.index {
                            let m = idx
                                .find_movie_by_code(&code)
                                .unwrap_or_else(|| MovieSummary {
                                    id: format!("local:{}", code),
                                    code: code.clone(),
                                    title: std::path::Path::new(&target)
                                        .file_stem()
                                        .map(|s| s.to_string_lossy().to_string())
                                        .unwrap_or_default(),
                                    ..Default::default()
                                });
                            let _ = idx.record_watched(&m, false);
                        }
                        if self.cfg.auto_download.mark_watched_on_done
                            && !self.cfg.cookie_plain().is_empty()
                        {
                            // 后台静默同步「看过」到云端（失败不影响本地记录）
                            if code.contains('-') || code.len() >= 3 {
                                let detail_url = self
                                    .index
                                    .as_ref()
                                    .and_then(|i| i.find_movie_by_code(&code))
                                    .map(|m| m.path)
                                    .unwrap_or_default();
                                if !detail_url.is_empty() {
                                    let _ = self.cmd_tx.send(WorkerCmd::PostReview {
                                        base_url: self.cfg.base_url.clone(),
                                        detail_url,
                                        action: "watched".into(),
                                        cookie: self.cfg.cookie_plain(),
                                        proxy: self.cfg.proxy.clone(),
                                        tunnel: self.cfg.tunnel.clone(),
                                    });
                                }
                            }
                        }
                    }
                    if let Some(e) = err {
                        self.toast(format!("播放 {code} 结束/异常：{e}"));
                    } else {
                        self.toast(format!(
                            "{code} 本次观看约 {} 分钟（已记忆进度）",
                            (position_sec / 60).max(1)
                        ));
                    }
                }
                WorkerEvent::ScrapeMediaProgress {
                    done: _,
                    total: _,
                    message,
                    finished,
                } => {
                    self.media_scrape_status = message.clone();
                    if finished {
                        self.media_scraping = false;
                        self.toast(message);
                        if let Some(idx) = &self.index {
                            let _ = idx;
                        }
                    }
                }
                WorkerEvent::ExternalPlayEndedWithUrl {
                    code,
                    m3u8_url: _,
                    position_sec,
                    err,
                } => {
                    self.external_playing.remove(&code);
                    match err {
                        Some(e) => self.toast(format!("外部播放器：{e}")),
                        None => self.toast(format!(
                            "{code} 预览播放结束，累计约 {} 分钟",
                            (position_sec / 60).max(1)
                        )),
                    }
                }
                WorkerEvent::Offline115Pushed {
                    ok_count,
                    total,
                    messages,
                } => {
                    self.offline_push_busy = false;
                    self.toast(format!("115 离线推送完成：成功 {ok_count}/{total}"));
                    self.offline_push_urls = messages.join("\n");
                }
            }
        }

        self.toasts.retain(|(_, t)| t.elapsed() < TOAST_TTL);
    }

    // ------------------------------------------------------------------
    // v0.4.0 新逻辑：自动下载调度、App JWT、公开资讯、托盘/剪贴板/命令面板
    // ------------------------------------------------------------------

    fn find_local_playable_for_code(&self, code: &str) -> Option<String> {
        let needle = code.to_uppercase();
        for r in &self.downloads {
            if r.movie_code.to_uppercase() != needle
                || !crate::sqlite_index::is_done_status(&r.status)
            {
                continue;
            }
            let p = std::path::PathBuf::from(&r.content_path);
            if p.is_file() && is_video_ext(&p) {
                return Some(p.to_string_lossy().to_string());
            }
            if p.is_dir() {
                if let Ok(rd) = std::fs::read_dir(&p) {
                    for e in rd.flatten() {
                        let ep = e.path();
                        if ep.is_file() && is_video_ext(&ep) {
                            return Some(ep.to_string_lossy().to_string());
                        }
                    }
                }
            }
            // content_path 不存在时，尝试 save_path/code 下找视频文件
            if !r.save_path.is_empty() {
                if let Ok(rd) = std::fs::read_dir(&r.save_path) {
                    for e in rd.flatten() {
                        let ep = e.path();
                        let name_up = e.file_name().to_string_lossy().to_uppercase();
                        if name_up.contains(&needle) {
                            if ep.is_file() && is_video_ext(&ep) {
                                return Some(ep.to_string_lossy().to_string());
                            }
                            if ep.is_dir() {
                                if let Ok(sub) = std::fs::read_dir(&ep) {
                                    for se in sub.flatten() {
                                        let sp = se.path();
                                        if sp.is_file() && is_video_ext(&sp) {
                                            return Some(sp.to_string_lossy().to_string());
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        None
    }

    fn maybe_auto_download(&mut self, created: &[subs::SubNotice]) {
        let candidates: Vec<(crate::subs::Subscription, MovieSummary)> = created
            .iter()
            .filter_map(|n| {
                self.subs
                    .subs
                    .iter()
                    .find(|s| s.id == n.sub_id && s.auto_dl_enabled)
                    .map(|s| (s.clone(), n.movie.clone()))
            })
            .collect();
        self.run_auto_download_candidates(candidates);
        self.run_due_auto_retries();
    }

    fn run_due_auto_retries(&mut self) {
        if !self.cfg.auto_download.enabled || !self.cfg.download.enabled() {
            return;
        }
        if crate::net_guard::background_gate().is_err() {
            return;
        }
        let now = subs::now_ts() as i64;
        let due = self
            .index
            .as_ref()
            .map(|i| i.due_auto_retry_tasks(now))
            .unwrap_or_default();
        if due.is_empty() {
            return;
        }
        let mut candidates = Vec::new();
        for (sub_id, movie_id, code, title) in due {
            if let Some(sub) = self
                .subs
                .subs
                .iter()
                .find(|s| s.id == sub_id && s.auto_dl_enabled)
            {
                candidates.push((
                    sub.clone(),
                    MovieSummary {
                        id: movie_id.clone(),
                        code,
                        title,
                        path: format!("{}/v/{}", self.cfg.base_url.trim_end_matches('/'), movie_id),
                        has_magnet: true,
                        ..Default::default()
                    },
                ));
            }
        }
        if !candidates.is_empty() {
            self.run_auto_download_candidates(candidates);
        }
    }

    fn run_auto_download_candidates(
        &mut self,
        candidates: Vec<(crate::subs::Subscription, MovieSummary)>,
    ) {
        if !self.cfg.auto_download.enabled || !self.cfg.download.enabled() || candidates.is_empty()
        {
            return;
        }
        let idx_ref = self.index.as_ref();
        let mut remaining = match idx_ref {
            Some(idx) => match autodl::global_gate(
                &self.cfg.auto_download,
                self.cfg.download.enabled(),
                idx,
                subs::now_ts() as i64,
            ) {
                Ok(rem) => rem,
                Err(reason) => {
                    self.auto_dl_summary = format!("自动下载未执行：{reason}");
                    return;
                }
            },
            None => return,
        };
        if remaining == 0 {
            self.auto_dl_summary = "自动下载：已达今日上限".into();
            return;
        }
        let downloaded_codes = idx_ref
            .map(|i| i.downloaded_movie_codes())
            .unwrap_or_default();
        let mut batch: Vec<AutoDownloadRequestItem> = Vec::new();
        for (sub, mv) in &candidates {
            if remaining == 0 {
                break;
            }
            if self.auto_dl_inflight.contains(&mv.id) {
                continue;
            }
            if self.cfg.auto_download.skip_downloaded
                && (downloaded_codes.contains(&mv.code.to_uppercase())
                    || idx_ref
                        .map(|i| i.auto_download_already_sent(&mv.id))
                        .unwrap_or(false))
            {
                if let Some(idx) = idx_ref {
                    let _ = idx.record_auto_download(
                        &mv.id,
                        &mv.code,
                        &sub.id,
                        &sub.label,
                        "",
                        "skipped",
                        "此前已自动下载或已下载过",
                    );
                }
                continue;
            }
            if let Err(reason) = autodl::card_passes(sub, mv) {
                if let Some(idx) = idx_ref {
                    let _ = idx.record_auto_download(
                        &mv.id, &mv.code, &sub.id, &sub.label, "", "skipped", &reason,
                    );
                }
                continue;
            }
            let detail_url = if mv.path.starts_with("http") {
                mv.path.clone()
            } else {
                format!("{}/v/{}", self.cfg.base_url.trim_end_matches('/'), mv.id)
            };
            batch.push(AutoDownloadRequestItem {
                movie: mv.clone(),
                detail_url,
                sub_id: sub.id.clone(),
                sub_label: sub.label.clone(),
                rule: sub.clone(),
            });
            self.auto_dl_inflight.insert(mv.id.clone());
            remaining -= 1;
        }
        if batch.is_empty() {
            return;
        }
        self.auto_dl_summary = format!(
            "正在对 {} 部新片执行自动下载（抓详情选最高质量磁链）…",
            batch.len()
        );
        let _ = self.cmd_tx.send(WorkerCmd::AutoDownloadBatch {
            items: batch,
            base_url: self.cfg.base_url.clone(),
            cookie: self.cfg.cookie_plain(),
            proxy: self.cfg.proxy.clone(),
            tunnel: self.cfg.tunnel.clone(),
            download: self.cfg.download.clone(),
        });
    }

    fn request_app_captcha(&mut self) {
        if self.app_captcha_loading {
            return;
        }
        self.app_captcha_loading = true;
        let _ = self.cmd_tx.send(WorkerCmd::AppGetCaptcha {
            request_id: self.requests.captcha.advance(),
            proxy: self.cfg.proxy.clone(),
            tunnel: self.cfg.tunnel.clone(),
        });
    }

    fn submit_app_login(&mut self) {
        if self.app_captcha_key.is_empty() {
            self.toast("请先点击「获取验证码」");
            return;
        }
        if self.app_captcha_exp > 0 && subs::now_ts() > self.app_captcha_exp {
            self.toast("验证码已过期，正在为你重新获取");
            self.request_app_captcha();
            return;
        }
        let username = self.settings_draft.app_auth.username.trim().to_string();
        let password = self.app_login_pwd_draft.clone();
        let key = self.app_captcha_key.clone();
        let cap = self.app_captcha_input.clone();
        self.app_jwt_status = Some(Ok("正在登录 App…".into()));
        let _ = self.cmd_tx.send(WorkerCmd::AppLogin {
            request_id: self.requests.login.advance(),
            username,
            password,
            captcha_key: key,
            captcha: cap,
            proxy: self.cfg.proxy.clone(),
            tunnel: self.cfg.tunnel.clone(),
        });
    }

    fn request_app_jwt(&mut self, q: AppJwtQuery, title: String) {
        if !self.cfg.app_auth.has_jwt() {
            self.app_jwt_error =
                Some("尚未登录 App JWT，请到「设置中心 → 账号与凭证」完成登录".into());
            self.app_jwt_status = Some(Err("尚未登录 App JWT".into()));
            return;
        }
        self.app_jwt_loading = true;
        self.app_jwt_title = title;
        self.app_jwt_error = None;
        if matches!(
            q,
            AppJwtQuery::Notifications { .. } | AppJwtQuery::ReadNotifications
        ) {
            self.requests.badge.advance();
            self.notif_badge_checking = false;
        }
        self.app_jwt_loading = self
            .cmd_tx
            .send(WorkerCmd::AppJwtQuery {
                request_id: self.requests.app.advance(),
                badge_only: false,
                jwt: self.cfg.app_auth.jwt(),
                query: q,
                proxy: self.cfg.proxy.clone(),
                tunnel: self.cfg.tunnel.clone(),
            })
            .is_ok();
        if !self.app_jwt_loading {
            self.app_jwt_error = Some("后台服务已停止，无法获取数据".into());
        }
    }

    fn open_app_hub_tab(&mut self, tab: AppHubTab) {
        self.requests.app.advance();
        self.app_jwt_loading = false;
        if self.app_hub_tab != tab {
            self.app_jwt_movies.clear();
            self.app_jwt_error = None;
        }
        self.app_hub_tab = tab;
        self.view = View::AppHub;
        if !self.cfg.app_auth.has_jwt() {
            self.app_jwt_error = Some(
                "此页需要 App JWT：请到「设置中心 → 账号与凭证」输入账号密码和图形验证码登录。"
                    .into(),
            );
            return;
        }
        match tab {
            AppHubTab::Advanced => self.request_app_jwt(
                AppJwtQuery::Advanced {
                    q: self.adv_q.clone(),
                    filter_by: self.adv_filter_by.clone(),
                    sort_by: self.adv_sort_by.clone(),
                    page: self.adv_page,
                },
                format!(
                    "进阶搜索 · {} 第 {} 页",
                    if self.adv_q.is_empty() {
                        "全部"
                    } else {
                        &self.adv_q
                    },
                    self.adv_page
                ),
            ),
            AppHubTab::Lucky => self.request_app_jwt(AppJwtQuery::Lucky, "🎲 幸运随机抽取".into()),
            AppHubTab::ReviewsFeed => {
                let kind = self.review_feed_kind.clone();
                self.request_app_jwt(
                    AppJwtQuery::ReviewsFeed {
                        kind: kind.clone(),
                        page: self.review_feed_page,
                    },
                    if kind == "ranking" {
                        "🏆 热评排行榜"
                    } else {
                        "📝 短评发现"
                    }
                    .to_string(),
                )
            }
            AppHubTab::Rankings => {
                let (k, t, p, pg) = (
                    self.rank_kind.clone(),
                    self.rank_type.clone(),
                    self.rank_period.clone(),
                    self.rank_page,
                );
                self.request_app_jwt(
                    AppJwtQuery::Rankings {
                        kind: k,
                        type_filter: t.clone(),
                        period: p.clone(),
                        page: pg,
                    },
                    format!("App 排行榜 · {t} {p}"),
                );
            }
            AppHubTab::Notifications => {
                self.request_app_jwt(
                    AppJwtQuery::Notifications {
                        page: self.notif_page,
                    },
                    "🔔 App 消息通知".into(),
                );
            }
            AppHubTab::MagnetSearch => {
                self.app_jwt_title = "全站磁链搜索（直接搜磁链关键词 / 字幕组，需 App JWT）".into();
                self.app_jwt_error = None;
            }
            AppHubTab::Watched => {
                self.app_jwt_title =
                    "本机观看记录（本地播放自动写入 SQLite watched_history）".into();
                self.app_jwt_error = None;
            }
        }
    }

    fn request_public(&mut self, q: AppPublicQuery) {
        self.info_loading = true;
        self.info_error = None;
        let _ = self.cmd_tx.send(WorkerCmd::AppPublicQuery {
            request_id: self.requests.info.advance(),
            query: q,
            proxy: self.cfg.proxy.clone(),
            tunnel: self.cfg.tunnel.clone(),
        });
    }

    fn open_info_tab(&mut self, tab: InfoHubTab) {
        self.info_tab = tab;
        self.view = View::InfoHub;
        match tab {
            InfoHubTab::Articles => {
                if self.articles.is_empty() {
                    self.articles_page = 1;
                    self.article_detail = None;
                    self.request_public(AppPublicQuery::Articles { page: 1 });
                }
            }
            InfoHubTab::Helps => {
                if self.helps.is_empty() {
                    self.request_public(AppPublicQuery::Helps);
                }
            }
            InfoHubTab::MagnetApps => {
                if self.magnet_apps.is_empty() {
                    self.request_public(AppPublicQuery::MagnetApps);
                }
            }
            InfoHubTab::Plans => {
                if self.plans.is_none() {
                    self.request_public(AppPublicQuery::Plans {
                        version: self.plans_version.clone(),
                    });
                }
            }
        }
    }

    fn open_settings_page(&mut self) {
        if self.view != View::Settings {
            self.settings_origin = self.view;
            self.view = View::Settings;
            self.reset_settings_drafts();
        }
        self.close_preview();
    }

    fn open_settings_at(&mut self, target: SettingsTarget) {
        self.open_settings_page();
        self.settings_section = match target {
            SettingsTarget::Cookie | SettingsTarget::AppLogin => 0,
            SettingsTarget::Network => 1,
            SettingsTarget::Downloader => 2,
        };
        self.settings_target = Some(target);
        self.settings_scroll_end = false;
    }

    fn handle_tray_events(&mut self, ctx: &Context) {
        let events = self.tray.as_ref().map(|t| t.drain()).unwrap_or_default();
        for ev in events {
            if !matches!(ev, TrayCmd::HideWindow) {
                self.start_minimized_active = false;
                crate::tray_win::START_MINIMIZED_HOLD
                    .store(false, std::sync::atomic::Ordering::SeqCst);
            }
            match ev {
                TrayCmd::ShowWindow => {
                    crate::tray_win::show_main_window();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                TrayCmd::HideWindow => {
                    crate::tray_win::hide_main_window(ctx);
                }
                TrayCmd::ToggleAutoPoll => {
                    self.poll_paused = !self.poll_paused;
                    self.cfg.subs.auto_poll = !self.poll_paused;
                    self.settings_draft.subs.auto_poll = self.cfg.subs.auto_poll;
                    if let Some(t) = &self.tray {
                        t.set_auto_poll_paused(self.poll_paused);
                    }
                    let _ = save_config(&self.cfg);
                }
                TrayCmd::CheckSubsNow => {
                    if !self.subs_loading {
                        self.request_subs_poll(false);
                    }
                }
                TrayCmd::OpenSubsPage => {
                    crate::tray_win::show_main_window();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    self.view = View::Subs;
                }
                TrayCmd::OpenDownloadsPage => {
                    crate::tray_win::show_main_window();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    self.view = View::Downloads;
                }
                TrayCmd::Quit => {
                    let _ = ctx;
                    self.quit_app_now();
                }
            }
        }
    }

    fn watch_clipboard(&mut self) {
        if !self.cfg.clipboard.watch_clipboard || self.clipboard.is_none() {
            return;
        }
        let text = match self.clipboard.as_mut().and_then(|c| c.get_text().ok()) {
            Some(t) => t,
            None => return,
        };
        let t_trim = text.trim().to_string();
        if t_trim == self.last_clipboard_text {
            return;
        }
        // 只处理由外部程序复制的内容；本程序 copy_text 写入的内容也会被读到，用去重时间窗口忽略自身写入
        self.last_clipboard_text = t_trim.clone();
        if let Some(own_recent) = self
            .own_clipboard_copies
            .iter()
            .find(|(s, _)| *s == t_trim)
            .map(|(_, t)| *t)
        {
            if own_recent.elapsed() < Duration::from_secs(10) {
                return;
            }
        }
        let is_focused = self.ctx.input(|i| i.viewport().focused.unwrap_or(false));
        if is_focused {
            return;
        }
        if let Some(kw) = extract_code_or_keyword(&t_trim) {
            self.clipboard_status = format!("剪贴板捕获番号：{kw}（已自动打开）");
            self.ctx
                .send_viewport_cmd(egui::ViewportCommand::Visible(true));
            self.ctx
                .send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            crate::tray_win::show_main_window();
            self.search_input = kw;
            self.submit_search();
        } else {
            self.clipboard_status = format!(
                "剪贴板已更新（非番号格式）：{}",
                t_trim.chars().take(30).collect::<String>()
            );
        }
    }

    fn draw_command_palette(&mut self, ctx: &Context) {
        if !self.show_palette {
            return;
        }
        let p = c_pal();
        // 背景遮罩：拦截穿透点击，点外部关闭命令面板
        let mut close_backdrop = false;
        egui::Area::new(Id::new("palette_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(egui::pos2(0.0, 0.0))
            .interactable(true)
            .show(ctx, |ui| {
                let sr = ctx.screen_rect();
                ui.set_min_size(sr.size());
                let (r, resp) = ui.allocate_exact_size(sr.size(), Sense::click());
                ui.painter().rect_filled(
                    r,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(0, 0, 0, if p.dark { 140 } else { 90 }),
                );
                if resp.clicked() {
                    close_backdrop = true;
                }
            });
        if close_backdrop {
            self.show_palette = false;
            return;
        }

        let commands = PALETTE_COMMANDS.to_vec();
        let q = self.palette_input.trim().to_lowercase();
        let filtered: Vec<(&str, &str, Icon)> = commands
            .into_iter()
            .filter(|(t, d, _)| {
                q.is_empty() || t.to_lowercase().contains(&q) || d.to_lowercase().contains(&q)
            })
            .take(8)
            .collect();
        let count = filtered.len() + if q.is_empty() { 0 } else { 1 }; // +1 为「直接搜索 xxx」
        self.palette_sel = self.palette_sel.min(count.saturating_sub(1));

        // 键盘导航
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
            self.palette_sel = (self.palette_sel + 1) % count.max(1);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
            self.palette_sel = if self.palette_sel == 0 {
                count.saturating_sub(1)
            } else {
                self.palette_sel - 1
            };
        }

        let mut exec_cmd: Option<String> = None;
        let mut do_direct_search = false;
        let mut close = false;

        egui::Window::new("command_palette")
            .title_bar(false)
            .resizable(false)
            .collapsible(false)
            .default_width(600.0)
            .anchor(Align2::CENTER_TOP, Vec2::new(0.0, 96.0))
            .frame(
                Frame::new()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0_f32, p.border_light))
                    .corner_radius(Rounding::same(14))
                    .inner_margin(Margin::same(12)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui_kit::icon_widget(ui, Icon::Search, 22.0, p.accent_text);
                    ui.add_space(6.0);
                    let resp = ui.add(
                        TextEdit::singleline(&mut self.palette_input)
                            .frame(false)
                            .desired_width(ui.available_width() - 60.0)
                            .font(crate::theme::bold_font(17.0))
                            .hint_text(
                                RichText::new(
                                    "输入番号 / 演员名，或搜索功能（订阅 / 下载 / 主题…）",
                                )
                                .size(15.0)
                                .color(p.text_faint),
                            ),
                    );
                    resp.request_focus();
                    // 回车执行选中指令：TextEdit 消费 Enter 时不保证 lost_focus() 与 key_pressed 同帧成立，
                    // 因此直接判断输入框当前有焦点（或刚失焦）且无修饰键的 Enter。
                    let plain_enter =
                        ui.input(|i| i.modifiers.is_none() && i.key_pressed(egui::Key::Enter));
                    if plain_enter && (resp.has_focus() || resp.lost_focus()) {
                        exec_cmd = Some("$$enter$$".into());
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        close = true;
                    }
                    ui.label(
                        RichText::new("ESC")
                            .size(11.0)
                            .color(p.text_faint)
                            .background_color(p.bg_hover_soft),
                    );
                });
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(6.0);

                let mut clicked_idx: Option<usize> = None;
                if filtered.is_empty() {
                    ui.label(
                        RichText::new("没有匹配的内置功能，按回车直接搜索影片。")
                            .size(12.5)
                            .color(p.text_dim),
                    );
                }
                for (idx, (title, desc, ic)) in filtered.iter().enumerate() {
                    let sel = idx == self.palette_sel;
                    let (rect, r) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::click());
                    ui.painter().rect_filled(
                        rect,
                        Rounding::same(8),
                        if sel {
                            p.accent_soft
                        } else {
                            Color32::TRANSPARENT
                        },
                    );
                    ui_kit::draw_icon(
                        ui.painter(),
                        egui::pos2(rect.left() + 22.0, rect.center().y),
                        18.0,
                        *ic,
                        if sel { p.accent_text } else { p.text_dim },
                    );
                    ui.painter().text(
                        egui::pos2(rect.left() + 42.0, rect.center().y - 10.0),
                        Align2::LEFT_TOP,
                        *title,
                        crate::theme::bold_font(13.5),
                        if sel { p.accent_text } else { p.text },
                    );
                    ui.painter().text(
                        egui::pos2(rect.left() + 42.0, rect.center().y + 5.0),
                        Align2::LEFT_TOP,
                        *desc,
                        egui::FontId::proportional(11.0),
                        p.text_dim,
                    );
                    if r.clicked() {
                        clicked_idx = Some(idx);
                    }
                    if r.hovered() {
                        self.palette_sel = idx;
                    }
                }
                if !q.is_empty() {
                    let base_idx = filtered.len();
                    let sel = self.palette_sel == base_idx;
                    let (rect, r) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), 40.0), Sense::click());
                    ui.painter().rect_filled(
                        rect,
                        Rounding::same(8),
                        if sel {
                            p.accent_soft
                        } else {
                            Color32::TRANSPARENT
                        },
                    );
                    ui_kit::draw_icon(
                        ui.painter(),
                        egui::pos2(rect.left() + 22.0, rect.center().y),
                        17.0,
                        Icon::Search,
                        p.accent_text,
                    );
                    ui.painter().text(
                        egui::pos2(rect.left() + 42.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        format!("直接搜索「{}」", self.palette_input.trim()),
                        egui::FontId::proportional(13.0),
                        if sel { p.accent_text } else { p.text },
                    );
                    if r.clicked() {
                        do_direct_search = true;
                    }
                    if r.hovered() {
                        self.palette_sel = base_idx;
                    }
                }

                ui.add_space(6.0);
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("↑↓ 选择   Enter 执行   Esc 关闭")
                            .size(11.0)
                            .color(p.text_faint),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new("JavDB Spotlight")
                                .size(11.0)
                                .color(p.accent_text),
                        );
                    });
                });

                if let Some(idx) = clicked_idx {
                    exec_cmd = Some(filtered[idx].0.to_string());
                }
                if let Some(c) = &exec_cmd {
                    if c == "$$enter$$" {
                        let i = self.palette_sel;
                        if i < filtered.len() {
                            exec_cmd = Some(filtered[i].0.to_string());
                        } else {
                            do_direct_search = true;
                        }
                    }
                }
                if do_direct_search {
                    let input = self.palette_input.trim().to_string();
                    close = true;
                    self.palette_input.clear();
                    self.show_palette = false;
                    self.search_input = input;
                    self.submit_search();
                } else if let Some(cmd) = exec_cmd.filter(|c| c != "$$enter$$") {
                    close = true;
                    self.palette_input.clear();
                    self.show_palette = false;
                    self.run_palette_command(&cmd);
                }
            });

        if close {
            self.show_palette = false;
        }
    }

    fn run_palette_command(&mut self, cmd: &str) {
        if Self::is_palette_builtin_command(cmd) {
            self.run_palette_action(&cmd.trim().to_lowercase());
        } else if cmd.trim().starts_with("magnet:") {
            let _ = open::that(cmd.trim());
            self.toast("已调起系统磁力处理器");
        } else {
            self.search_input = cmd.trim().to_string();
            self.submit_search();
        }
    }

    /// 纯判断：命令是否命中命令面板预设分发（含全部 PALETTE_COMMANDS 标题）。
    pub(crate) fn is_palette_builtin_command(cmd: &str) -> bool {
        matches!(
            cmd.trim().to_lowercase().as_str(),
            "首页"
                | "含磁链最新"
                | "含中文字幕"
                | "可在线播放"
                | "云端收藏"
                | "本地收藏"
                | "浏览历史"
                | "磁力收藏"
                | "演员库"
                | "每周精选"
                | "曜石琥珀主题"
                | "深海蓝调主题"
                | "浅色主题"
                | "退出程序"
                | "多账号"
                | "媒体库"
                | "刮削"
                | "media"
                | "媒体库刮削"
                | "智能片库"
                | "片库"
                | "smart"
                | "账号"
                | "profile"
                | "以图搜片"
                | "图搜"
                | "image"
                | "订阅"
                | "subs"
                | "订阅追更"
                | "下载"
                | "下载管理"
                | "downloads"
                | "索引"
                | "本地索引"
                | "index"
                | "资讯"
                | "帮助"
                | "文章"
                | "info"
                | "资讯帮助"
                | "app"
                | "app 数据"
                | "app数据"
                | "设置"
                | "settings"
                | "通知"
                | "notify"
                | "浅色"
                | "light"
                | "深海"
                | "ocean"
                | "蓝调"
                | "深色"
                | "dark"
                | "主题"
                | "自动主题"
                | "最近磁力"
                | "磁搜"
                | "幸运"
                | "lucky"
                | "幸运随机"
        )
    }

    fn run_palette_action(&mut self, c: &str) {
        match c {
            "首页" => self.navigate(PageTarget::Home { page: 1 }, true),
            "含磁链最新" => self.navigate(
                PageTarget::Url {
                    title: "含磁链最新".into(),
                    href: "/?vft=1&vst=2".into(),
                },
                true,
            ),
            "含中文字幕" => self.navigate(
                PageTarget::Url {
                    title: "含中文字幕".into(),
                    href: "/?vft=2".into(),
                },
                true,
            ),
            "可在线播放" => self.navigate(
                PageTarget::Url {
                    title: "可在线播放".into(),
                    href: "/?vft=4&vst=3".into(),
                },
                true,
            ),
            "云端收藏" => {
                let sec = self.cloud_section;
                self.open_cloud_section(sec);
            }
            "本地收藏" => self.view = View::Favorites,
            "浏览历史" => self.view = View::History,
            "磁力收藏" => self.view = View::Magnets,
            "演员库" => self.open_actors_tab(0, 1),
            "每周精选" => {
                self.open_app_movies(crate::client::AppMovieQuery::Recommend { period: 0 })
            }
            "曜石琥珀主题" => self.set_theme("dark"),
            "深海蓝调主题" => self.set_theme("ocean"),
            "浅色主题" => self.set_theme("light"),
            "退出程序" => self.quit_app_now(),
            "多账号" => self.show_profile_modal = true,
            "媒体库" | "刮削" | "media" | "媒体库刮削" => self.view = View::MediaLib,
            "智能片库" | "片库" | "smart" => self.open_smart_lib(),
            "账号" | "profile" => self.show_profile_modal = true,
            "以图搜片" | "图搜" | "image" => self.show_image_search = true,
            "订阅" | "subs" | "订阅追更" => self.view = View::Subs,
            "下载" | "下载管理" | "downloads" => {
                self.view = View::Downloads;
                self.refresh_downloads(false);
            }
            "索引" | "本地索引" | "index" => self.open_index_view(),
            "资讯" | "帮助" | "文章" | "info" | "资讯帮助" => {
                self.open_info_tab(InfoHubTab::Articles)
            }
            "app" | "app 数据" | "app数据" => self.open_app_hub_tab(AppHubTab::Lucky),
            "设置" | "settings" => self.open_settings_page(),
            "通知" | "notify" => self.open_app_hub_tab(AppHubTab::Notifications),
            "浅色" | "light" => self.set_theme("light"),
            "深海" | "ocean" | "蓝调" => self.set_theme("ocean"),
            "深色" | "dark" => self.set_theme("dark"),
            "主题" | "自动主题" => self.set_theme("auto"),
            "幸运" | "lucky" | "幸运随机" => self.open_app_hub_tab(AppHubTab::Lucky),
            "最近磁力" | "磁搜" => self.search_input = "START".into(),
            _ => {
                // is_palette_builtin_command 已覆盖所有内置分支；这里是防御性兜底。
                self.search_input = c.to_string();
                self.submit_search();
            }
        }
    }

    fn update_tray_tooltip(&self) {
        if let Some(t) = &self.tray {
            let cd = crate::net_guard::cooldown_remaining_secs();
            let tip = match cd {
                Some(s) => format!("JavDB Desktop（限流冷却中 {s}s）"),
                None if self.notif_unread_badge > 0 => {
                    format!("JavDB Desktop · App 未读 {} 条", self.notif_unread_badge)
                }
                None => "JavDB Desktop".to_string(),
            };
            let _ = t._tray.set_tooltip(Some(&tip));
        }
    }

    fn set_theme(&mut self, theme: &str) {
        self.cfg.appearance.theme = theme.to_string();
        self.settings_draft.appearance.theme = theme.to_string();
        crate::theme::apply_appearance(&self.ctx, theme, self.cfg.appearance.font_scale);
        let _ = save_config(&self.cfg);
        self.toast(format!(
            "已切换主题为「{}」",
            match theme {
                "light" => "云母浅色",
                "ocean" => "深海蓝调",
                "auto" => "跟随系统",
                _ => "曜石琥珀",
            }
        ));
    }

    fn handle_close_request(&mut self, ctx: &Context) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.quit_requested {
            if self.close_to_tray && self.tray.is_some() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                self.toast("已最小化到托盘；点击右上角 X 以外的退出方式请点左侧「⏻ 退出程序」");
            } else {
                // 正常退出：启动 1.5 秒硬退出看门狗，确保即使事件循环退出卡住也能彻底结束进程
                self.spawn_exit_watchdog();
            }
        }
    }

    /// 保证进程在 1.5 秒内彻底退出（后台工作线程、隧道、渲染循环都不会阻塞退出）。
    fn spawn_exit_watchdog(&self) {
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(1500));
            std::process::exit(0);
        });
    }

    fn quit_app_now(&mut self) {
        self.quit_requested = true;
        let _ = self.cmd_tx.send(WorkerCmd::StopTunnel {
            tunnel: self.cfg.tunnel.clone(),
        });
        self.spawn_exit_watchdog();
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        // 若不在主循环内能立即响应（例如在托盘消息中），直接由看门狗在 1.5 秒内终止进程
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(200));
            std::process::exit(0);
        });
    }

    fn draw_download_modals(&mut self, ctx: &Context) {
        if self.show_play_sources_modal {
            let mut open = self.show_play_sources_modal;
            let mut close = false;
            Window::new("App play_sources")
                .open(&mut open)
                .collapsible(false)
                .default_width(620.0)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new(
                            "App 接口返回的播放源（注意：非 VIP 服务端只签发预览或拒绝）",
                        )
                        .size(12.0)
                        .color(c_text_dim()),
                    );
                    if self.app_jwt_play_sources.is_empty() {
                        ui.label("无可用播放源");
                    }
                    for ps in self.app_jwt_play_sources.clone() {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(format!("{} {}", ps.name, ps.resolution));
                            if ui.small_button("复制").clicked() {
                                self.copy_text(ps.url.clone(), "已复制播放源链接");
                            }
                            if ui.small_button("用系统播放器打开").clicked() {
                                let _ = open::that(&ps.url);
                            }
                        });
                        ui.label(RichText::new(&ps.url).size(10.5).color(c_text_dim()));
                        ui.separator();
                    }
                    if ui.button("关闭").clicked() {
                        close = true;
                    }
                });
            if close {
                open = false;
            }
            self.show_play_sources_modal = open;
        }
        if self.pending_delete.is_none() {
            return;
        }
        let (items, with_files) = self.pending_delete.clone().unwrap_or_default();
        let count = items.len();
        Window::new(if with_files {
            "删除任务及已下载文件？"
        } else {
            "从下载器移除任务？"
        })
        .collapsible(false)
        .resizable(false)
        .default_width(460.0)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            if with_files {
                ui.colored_label(
                    Color32::from_rgb(240, 110, 110),
                    format!(
                        "将从 {0} 移除 {count} 个任务，并删除本机已下载文件！",
                        self.cfg.download.client_label()
                    ),
                );
                ui.label(
                    "此操作不可撤销。若只想从下载列表移除任务而保留视频文件，请点「仅移除任务」。",
                );
            } else {
                ui.label(format!(
                    "将从下载器移除 {count} 个任务（保留已下载文件，同时删除本机下载记录）。"
                ));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if with_files {
                    if ui.button("确认删除文件").clicked() {
                        self.confirm_download_action(
                            DownloadAction::RemoveTaskAndData,
                            items.clone(),
                        );
                        self.pending_delete = None;
                    }
                    if ui.button("仅移除任务（保留文件）").clicked() {
                        self.confirm_download_action(DownloadAction::RemoveTask, items.clone());
                        self.pending_delete = None;
                    }
                } else if ui.button("确认移除").clicked() {
                    self.confirm_download_action(DownloadAction::RemoveTask, items.clone());
                    self.pending_delete = None;
                }
                if ui.button("取消").clicked() {
                    self.pending_delete = None;
                }
            });
        });
    }

    fn confirm_download_action(
        &mut self,
        action: DownloadAction,
        items: Vec<crate::download::DownloadItem>,
    ) {
        if items.is_empty() {
            return;
        }
        self.download_control_busy = self
            .cmd_tx
            .send(WorkerCmd::ControlDownloads {
                download: self.cfg.download.clone(),
                action,
                items,
            })
            .is_ok();
        if !self.download_control_busy {
            self.toast("下载服务已停止，操作未执行");
        }
    }

    fn send_download_action_by_hash(&mut self, action: DownloadAction, hashes: Vec<String>) {
        if self.download_control_busy || self.download_refreshing {
            self.toast("正在同步下载器状态，请稍后再试");
            return;
        }
        let targets: Vec<crate::download::DownloadItem> = self
            .download_last_list
            .iter()
            .filter(|it| hashes.contains(&it.hash))
            .cloned()
            .collect();
        if targets.is_empty() {
            self.toast("尚未从下载器拉到该任务列表，请点「刷新进度」后再操作");
            return;
        }
        match action {
            DownloadAction::Pause | DownloadAction::Resume => {
                self.confirm_download_action(action, targets);
            }
            DownloadAction::RemoveTask => {
                self.pending_delete = Some((targets, false));
            }
            DownloadAction::RemoveTaskAndData => {
                self.pending_delete = Some((targets, true));
            }
        }
    }

    fn find_summary_by_detail(&self, d: &MovieDetail) -> Option<MovieSummary> {
        if let Some(m) = self
            .list_items
            .iter()
            .find(|m| m.path == d.url || m.code == d.code)
        {
            return Some(m.clone());
        }
        if let Some(m) = self.library.history.iter().find(|m| m.path == d.url) {
            return Some(m.clone());
        }
        Some(MovieSummary {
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
            duration: 0,
            can_play: false,
            origin_title: d.origin_title.clone(),
            actors: d.actors.iter().map(|a| a.name.clone()).collect(),
            maker: d.maker.first().map(|m| m.name.clone()).unwrap_or_default(),
        })
    }

    fn filtered_magnets(&self) -> Vec<MagnetView> {
        let Some(d) = &self.detail else {
            return Vec::new();
        };
        let q = self.magnet_filter.trim().to_lowercase();
        let items: Vec<MagnetItem> = d
            .magnets
            .iter()
            .filter(|m| {
                if self.magnet_only_hd
                    && !m
                        .tags
                        .iter()
                        .any(|t| t.contains("高清") || t.contains("4K") || t.contains("1080"))
                    && !m.name.to_lowercase().contains("1080")
                    && !m.name.to_lowercase().contains("2160")
                {
                    return false;
                }
                if self.magnet_only_cn
                    && !m
                        .tags
                        .iter()
                        .any(|t| t.contains("字幕") || t.contains("中字"))
                {
                    return false;
                }
                if !q.is_empty() {
                    let hay = format!("{} {}", m.name, m.meta).to_lowercase();
                    if !q.split_whitespace().all(|kw| hay.contains(kw)) {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .collect();
        // 按 infohash 去重（保留质量最高的一条），再按所选方式排序
        let mut list = quality::dedupe_magnets(&items);
        match self.magnet_sort {
            MagnetSort::Default => {}
            MagnetSort::SizeDesc => list.sort_by(|a, b| {
                b.item
                    .size_mb
                    .partial_cmp(&a.item.size_mb)
                    .unwrap_or(std::cmp::Ordering::Equal)
            }),
            MagnetSort::SizeAsc => list.sort_by(|a, b| {
                a.item
                    .size_mb
                    .partial_cmp(&b.item.size_mb)
                    .unwrap_or(std::cmp::Ordering::Equal)
            }),
            MagnetSort::ScoreDesc => list.sort_by(|a, b| {
                b.quality.score.cmp(&a.quality.score).then_with(|| {
                    b.item
                        .size_mb
                        .partial_cmp(&a.item.size_mb)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
            }),
        }
        list
    }

    pub fn update_frame(&mut self, ctx: &Context) {
        self.drain_events();
        static INSTALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !INSTALLED.swap(true, std::sync::atomic::Ordering::SeqCst) {
            crate::tray_win::install_native_wnd_hook();
        }
        crate::tray_win::CLOSE_TO_TRAY_NATIVE
            .store(self.close_to_tray, std::sync::atomic::Ordering::SeqCst);
        // 被第二实例或外部 WM_USER_WAKE 消息唤醒：立即恢复窗口可见（即使此前处于托盘隐藏休眠状态）
        if crate::tray_win::WAKE_REQUESTED.swap(false, std::sync::atomic::Ordering::SeqCst) {
            self.start_minimized_active = false;
            crate::tray_win::START_MINIMIZED_HOLD.store(false, std::sync::atomic::Ordering::SeqCst);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        if self.start_minimized_active {
            // 原生层拦截未授权 ShowWindow，同时首帧后立即隐藏并最小化兜底
            crate::tray_win::START_MINIMIZED_HOLD.store(true, std::sync::atomic::Ordering::SeqCst);
            crate::tray_win::install_native_wnd_hook();
            crate::tray_win::hide_native_window_if_hidden_start();
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        self.handle_tray_events(ctx);
        self.images.tunnel_cfg = self.cfg.tunnel.clone();
        self.images.manual_proxy = self.cfg.proxy.clone();
        self.poll_tunnel_status(ctx);
        self.poll_timers(ctx);
        self.poll_v11_async(ctx);
        // 剪贴板每 2 秒轮询一次（避免每帧访问系统剪贴板）
        self.last_clipboard_poll_tick();
        self.handle_shortcuts(ctx);
        self.handle_close_request(ctx);
        let mut actions: Vec<UiAction> = Vec::new();

        self.draw_left_nav(ctx, &mut actions);
        self.draw_top_bar(ctx, &mut actions);
        self.draw_tab_strip(ctx);
        self.draw_status_bar(ctx);

        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(c_pal().bg_window)
                    .inner_margin(Margin::symmetric(22, 16)),
            )
            .show(ctx, |ui| match self.view {
                View::Browse => self.draw_browse(ui, &mut actions),
                View::Detail => self.draw_detail(ui, &mut actions),
                View::Favorites => self.draw_saved_movies(ui, &mut actions, true),
                View::History => self.draw_saved_movies(ui, &mut actions, false),
                View::Magnets => self.draw_saved_magnets(ui, &mut actions),
                View::Cloud => self.draw_cloud(ui, &mut actions),
                View::AppMovies => self.draw_app_movies(ui),
                View::Actors => self.draw_actors(ui),
                View::ActorDetail => self.draw_actor_bio(ui, &mut actions),
                View::Settings => self.draw_settings(ui, &mut actions),
                View::Subs => self.draw_subs(ui, &mut actions),
                View::Downloads => self.draw_downloads(ui, &mut actions),
                View::Index => self.draw_index(ui, &mut actions),
                View::AppHub => self.draw_app_hub(ui, &mut actions),
                View::InfoHub => self.draw_info_hub(ui, &mut actions),
                View::Notify => self.draw_notifications(ui, &mut actions),
                View::MediaLib => self.draw_media_lib(ui, &mut actions),
                View::SmartLib => self.draw_smart_lib(ui, &mut actions),
            });

        self.draw_cloud_modals(ctx);
        self.draw_submit_magnet_modal(ctx);
        self.draw_download_modals(ctx);
        self.draw_lightbox(ctx, &mut actions);
        self.draw_command_palette(ctx);
        self.draw_v05_modals(ctx);
        self.draw_feature_modals(ctx);
        self.draw_toasts(ctx);
        if (!self.onboarding_done_flag || self.force_show_onboarding)
            && (!self.offline_demo || self.force_show_onboarding)
        {
            self.draw_onboarding(ctx);
        }

        self.run_actions(actions);
        self.images.trim_if_due();
    }

    fn last_clipboard_poll_tick(&mut self) {
        if !self.cfg.clipboard.watch_clipboard {
            self.last_clipboard_poll = None;
            return;
        }
        let due = self
            .last_clipboard_poll
            .map(|t: Instant| t.elapsed() >= Duration::from_secs(2))
            .unwrap_or(true);
        if due {
            self.last_clipboard_poll = Some(Instant::now());
            self.watch_clipboard();
        }
    }

    fn draw_tab_strip(&mut self, ctx: &Context) {
        // 非浏览页隐藏标签栏，避免与详情页视觉混杂；多标签时显示浏览器式标签条
        if self.view != View::Browse && self.tabs.len() <= 1 {
            return;
        }
        let p = c_pal();
        // 同步当前标签标题
        if self.view == View::Browse
            && self.active_tab < self.tabs.len()
            && !self.list_loading
            && self.list_error.is_none()
            && !self.heading.is_empty()
        {
            self.tabs[self.active_tab].title.clone_from(&self.heading);
        }
        egui::TopBottomPanel::top("tab_strip")
            .exact_height(36.0)
            .frame(
                Frame::new()
                    .fill(c_soft_bg())
                    .inner_margin(Margin::symmetric(14, 3)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let mut switch = None;
                    let mut close = None;
                    let reserve = if self.tabs.len() < MAX_TABS {
                        36.0
                    } else {
                        0.0
                    };
                    let max_width = ((ui.available_width() - reserve) / self.tabs.len() as f32
                        - 4.0)
                        .clamp(50.0, 190.0);
                    let text_width = max_width - if self.tabs.len() > 1 { 31.0 } else { 16.0 };
                    for (i, tab) in self.tabs.iter().enumerate() {
                        let sel = self.active_tab == i && self.view == View::Browse;
                        let color = if sel { p.accent_text } else { p.text_dim };
                        let layout = |label: &str| {
                            let mut job = egui::text::LayoutJob::simple_singleline(
                                label.to_owned(),
                                egui::FontId::proportional(12.0),
                                color,
                            );
                            job.wrap = egui::text::TextWrapping::truncate_at_width(text_width);
                            ui.painter().layout_job(job)
                        };
                        let mut g = layout(tab.label());
                        if g.elided {
                            if let Some(digits) = tab.number_suffix() {
                                let keep = (text_width / 7.0).floor() as usize;
                                g = layout(&digits[digits.len().saturating_sub(keep)..]);
                            }
                        }
                        let tw = (g.size().x + 46.0).max(90.0).min(max_width);
                        let (rect, r) = ui.allocate_exact_size(Vec2::new(tw, 29.0), Sense::click());
                        ui.painter().rect_filled(
                            rect,
                            Rounding::same(7),
                            if sel {
                                p.bg_window
                            } else if r.hovered() {
                                p.card_hover
                            } else {
                                p.card
                            },
                        );
                        if sel {
                            ui.painter().rect_filled(
                                egui::Rect::from_min_max(
                                    egui::pos2(rect.left() + 10.0, rect.top()),
                                    egui::pos2(rect.right() - 10.0, rect.top() + 2.0),
                                ),
                                Rounding::ZERO,
                                p.accent,
                            );
                        }
                        ui.painter().rect_stroke(
                            rect,
                            Rounding::same(7),
                            Stroke::new(
                                1.0_f32,
                                if r.has_focus() {
                                    p.accent
                                } else if sel {
                                    p.border_light
                                } else {
                                    p.border
                                },
                            ),
                            egui::StrokeKind::Inside,
                        );
                        ui.painter().galley(
                            egui::pos2(rect.left() + 7.0, rect.center().y - g.size().y * 0.5),
                            g,
                            color,
                        );
                        // 关闭按钮
                        if self.tabs.len() > 1 {
                            let xr = egui::Rect::from_center_size(
                                egui::pos2(rect.right() - 13.0, rect.center().y),
                                Vec2::splat(20.0),
                            );
                            let xr_resp =
                                ui.interact(xr, Id::new(("tab_close", i)), Sense::click());
                            ui_kit::draw_icon(
                                ui.painter(),
                                xr.center(),
                                11.0,
                                Icon::X,
                                if xr_resp.hovered() || xr_resp.has_focus() {
                                    p.text
                                } else {
                                    p.text_faint
                                },
                            );
                            if xr_resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("关闭标签页")
                                .clicked()
                            {
                                close = Some(i);
                            }
                        }
                        if r.middle_clicked() {
                            close = Some(i);
                        } else if r
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(&tab.title)
                            .clicked()
                        {
                            switch = Some(i);
                        }
                    }
                    let new_tab = self.tabs.len() < MAX_TABS
                        && ui_kit::toolbar_button(ui, Icon::Plus, "新建首页标签页").clicked();
                    if let Some(c) = close {
                        self.close_tab(c);
                    } else if let Some(s) = switch {
                        self.switch_to_tab(s);
                    } else if new_tab {
                        self.new_tab_with(PageTarget::Home { page: 1 });
                    }
                });
            });
    }

    // 侧栏、底栏和设置页共用一次探测。端口关闭时 connect_timeout 也不能阻塞绘制。
    fn poll_tunnel_status(&mut self, ctx: &Context) {
        if !self.cfg.tunnel.enabled || self.offline_demo {
            self.tunnel_online = false;
            self.tunnel_check = None;
            return;
        }
        let port = self.cfg.tunnel.local_port;
        let interval = Duration::from_millis(1500);
        if let Some((checked, started, result)) = &self.tunnel_check {
            if *checked == port {
                if let Ok(online) = result.try_recv() {
                    self.tunnel_online = online;
                }
                if let Some(delay) = interval.checked_sub(started.elapsed()) {
                    ctx.request_repaint_after(delay);
                    return;
                }
            } else {
                self.tunnel_online = false;
            }
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.tunnel_check = Some((port, Instant::now(), rx));
        ctx.request_repaint_after(interval);
        let repaint = ctx.clone();
        let _ = std::thread::Builder::new()
            .name("tunnel-status".into())
            .spawn(move || {
                if tx.send(crate::tunnel::is_port_open(port)).is_ok() {
                    repaint.request_repaint();
                }
            });
    }

    fn poll_timers(&mut self, ctx: &Context) {
        // 1) 订阅自动检查：距上次检查超过设定间隔（或从未检查过）时触发
        if self.cfg.subs.auto_poll
            && !self.poll_paused
            && !self.subs.subs.is_empty()
            && !self.subs_loading
        {
            if crate::net_guard::background_gate().is_ok() {
                let interval = self.cfg.subs.poll_minutes.clamp(5, 1440) * 60;
                let now = subs::now_ts();
                if self.subs.last_poll_at == 0 || now >= self.subs.last_poll_at + interval {
                    self.request_subs_poll(false);
                }
            } else {
                ctx.request_repaint_after(Duration::from_secs(30));
            }
        }
        // 自动下载重试到期的每 30 秒检查一次
        if self.cfg.auto_download.enabled && self.auto_dl_inflight.is_empty() {
            let due_tick = self
                .last_retry_check
                .map(|t: Instant| t.elapsed() >= Duration::from_secs(30))
                .unwrap_or(true);
            if due_tick {
                self.last_retry_check = Some(Instant::now());
                self.run_due_auto_retries();
            }
        }
        // App 通知未读数：登录 JWT 且每 5 分钟拉一次更新托盘 tooltip
        if self.cfg.app_auth.has_jwt() && !self.notif_badge_checking {
            let due_n = self
                .last_notif_check
                .map(|t: Instant| t.elapsed() >= Duration::from_secs(300))
                .unwrap_or(true);
            if due_n {
                self.last_notif_check = Some(Instant::now());
                self.notif_badge_checking = self
                    .cmd_tx
                    .send(WorkerCmd::AppJwtQuery {
                        request_id: self.requests.badge.advance(),
                        badge_only: true,
                        jwt: self.cfg.app_auth.jwt(),
                        query: AppJwtQuery::Notifications { page: 1 },
                        proxy: self.cfg.proxy.clone(),
                        tunnel: self.cfg.tunnel.clone(),
                    })
                    .is_ok();
            }
        }
        // 2) 下载进度：停留在下载管理页时每 5 秒刷新；后台有活跃任务时每 30 秒刷新
        if self.cfg.download.enabled() && !self.download_refreshing {
            let active = self.downloads.iter().any(|d| {
                !crate::sqlite_index::is_done_status(&d.status)
                    && d.status != "error"
                    && d.status != "removed"
            });
            let due = match self.download_last_refresh {
                None => self.view == View::Downloads || active,
                Some(t) => {
                    if self.view == View::Downloads {
                        t.elapsed() >= Duration::from_secs(5)
                    } else if active {
                        t.elapsed() >= Duration::from_secs(30)
                    } else {
                        false
                    }
                }
            };
            if due {
                self.refresh_downloads(false);
            }
        }
        if self.cfg.subs.auto_poll || self.cfg.download.enabled() {
            ctx.request_repaint_after(Duration::from_secs(3));
        }
        ctx.request_repaint_after(Duration::from_millis(1200));
    }

    fn close_preview(&mut self) {
        self.preview_modal = None;
        self.lightbox_url = None;
        self.preview_actual_size = false;
    }

    fn handle_shortcuts(&mut self, ctx: &Context) {
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::K)) {
            self.show_palette = !self.show_palette;
            self.palette_input.clear();
            self.palette_sel = 0;
            return;
        }
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::B)) {
            self.nav_collapsed = !self.nav_collapsed;
        }
        // 下拉框先接收 Esc，避免关闭一层弹窗的同时离开当前影片。
        if ctx.memory(|m| m.any_popup_open()) {
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.show_palette {
                self.show_palette = false;
            } else if self.show_restore_confirm.is_some() {
                self.show_restore_confirm = None;
            } else if self.pending_delete.is_some() {
                self.pending_delete = None;
            } else if self.pending_remove.is_some() {
                self.pending_remove = None;
            } else if self.show_submit_magnet {
                self.show_submit_magnet = false;
            } else if self.show_profile_modal {
                if self.profile_delete_confirm.take().is_none() {
                    self.show_profile_modal = false;
                }
            } else if self.show_image_search {
                self.show_image_search = false;
            } else if self.show_card_modal.is_some() {
                self.show_card_modal = None;
            } else if self.show_offline_push_modal {
                self.show_offline_push_modal = false;
            } else if self.show_play_sources_modal {
                self.show_play_sources_modal = false;
            } else if self.show_list_modal {
                self.show_list_modal = false;
            } else if self.show_annual_modal {
                self.show_annual_modal = false;
            } else if self.preview_modal.is_some() || self.lightbox_url.is_some() {
                self.close_preview();
            } else if self.show_inspect_modal {
                self.show_inspect_modal = false;
            } else if self.show_meta_edit_modal {
                self.show_meta_edit_modal = false;
            } else if ctx.wants_keyboard_input() {
                // TextEdit 自己处理取消输入。
            } else if self.can_go_back() {
                self.go_back();
            }
            return;
        }
        if !self.show_palette
            && !self.show_image_search
            && !self.show_profile_modal
            && !ctx.wants_keyboard_input()
        {
            if let (Some(idx), Some(d)) = (self.preview_modal, &self.detail) {
                let prev = ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft));
                let next = ctx.input(|i| i.key_pressed(egui::Key::ArrowRight));
                if (prev && idx > 0) || (next && idx + 1 < d.samples.len()) {
                    self.preview_modal = Some(if prev && idx > 0 { idx - 1 } else { idx + 1 });
                    self.preview_actual_size = false;
                }
            }
        }
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::F)) {
            self.focus_search = true;
        }
    }

    fn can_go_back(&self) -> bool {
        self.view != View::Browse || !self.tabs[self.active_tab].history.is_empty()
    }

    fn go_back(&mut self) {
        self.close_preview();
        match self.view {
            View::Detail => {
                if let Some((url, tab)) = self.detail_trail.pop() {
                    self.detail_tab = tab;
                    self.load_detail(url, None);
                    return;
                }
                self.view = self.detail_origin;
            }
            View::Settings => self.view = self.settings_origin,
            View::Browse => {
                if let Some(target) = self.tabs[self.active_tab].history.pop() {
                    self.navigate(target, false);
                }
            }
            _ => self.view = View::Browse,
        }
    }

    fn draw_top_bar(&mut self, ctx: &Context, actions: &mut Vec<UiAction>) {
        let p = c_pal();
        egui::TopBottomPanel::top("top_bar")
            .exact_height(62.0)
            .frame(
                Frame::new()
                    .fill(c_soft_bg())
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .inner_margin(Margin::symmetric(18, 13)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    // 返回按钮
                    let can_back = self.can_go_back();
                    let back_r = ui_kit::draw_action_button(
                        ui,
                        Some(Icon::ArrowLeft),
                        "",
                        ui_kit::BtnKind::Ghost,
                        can_back,
                    );
                    if back_r.clicked() {
                        actions.push(UiAction::Back);
                    }
                    back_r.on_hover_text("返回上一页 (Esc)");

                    ui.add_space(6.0);

                    // 搜索胶囊容器
                    let right_reserve = 330.0;
                    let search_total_w = (ui.available_width() - right_reserve).clamp(340.0, 760.0);
                    let (cap_rect, _) =
                        ui.allocate_exact_size(Vec2::new(search_total_w, 36.0), Sense::hover());
                    let is_focused = ui
                        .ctx()
                        .memory(|m| m.has_focus(Id::new("top_search_input")));
                    ui.painter()
                        .rect_filled(cap_rect, Rounding::same(10), p.bg_input);
                    ui.painter().rect_stroke(
                        cap_rect,
                        Rounding::same(10),
                        Stroke::new(1.0_f32, if is_focused { p.accent } else { p.border }),
                        egui::StrokeKind::Inside,
                    );
                    // 在 cap_rect 内用子布局排布 [类型下拉] | [输入框] [搜索按钮]
                    let inner_rect = cap_rect.shrink2(Vec2::new(4.0, 4.0));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(inner_rect), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.horizontal_centered(|ui| {
                            let kinds = [
                                ("all", "全部"),
                                ("code", "番号"),
                                ("actor", "演员"),
                                ("series", "系列"),
                                ("maker", "片商"),
                                ("director", "导演"),
                                ("playable", "可播放"),
                                ("single", "单体"),
                                ("download", "可下载"),
                                ("cnsub", "字幕"),
                                ("preview", "预览图"),
                                ("list", "清单"),
                            ];
                            ui.scope(|ui| {
                                ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::NONE;
                                ui.visuals_mut().widgets.hovered.bg_stroke = Stroke::NONE;
                                ui.visuals_mut().widgets.open.bg_stroke = Stroke::NONE;
                                ComboBox::from_id_salt("search_kind")
                                    .width(64.0)
                                    .selected_text(
                                        RichText::new(
                                            kinds
                                                .iter()
                                                .find(|(k, _)| *k == self.search_kind)
                                                .map(|(_, l)| *l)
                                                .unwrap_or("全部"),
                                        )
                                        .size(12.5)
                                        .color(p.text_dim),
                                    )
                                    .show_ui(ui, |ui| {
                                        for (k, label) in kinds {
                                            ui.selectable_value(
                                                &mut self.search_kind,
                                                k.to_string(),
                                                label,
                                            );
                                        }
                                    });
                            });
                            ui.painter().line_segment(
                                [
                                    ui.cursor().min + Vec2::new(0.0, 7.0),
                                    ui.cursor().min + Vec2::new(0.0, 21.0),
                                ],
                                Stroke::new(1.0_f32, p.border),
                            );
                            ui.add_space(6.0);
                            ui_kit::icon_widget(
                                ui,
                                Icon::Search,
                                15.0,
                                if is_focused {
                                    p.accent_text
                                } else {
                                    p.text_faint
                                },
                            );
                            ui.add_space(2.0);
                            let submit_w = 64.0;
                            let input_w = (ui.available_width() - submit_w - 24.0).max(100.0);
                            let hint = if input_w >= 235.0 {
                                "搜索番号 / 标题 / 演员，或粘贴详情链接…"
                            } else if input_w >= 145.0 {
                                "番号、标题、演员或链接"
                            } else {
                                "搜索或粘贴链接"
                            };
                            let resp = ui.add(
                                TextEdit::singleline(&mut self.search_input)
                                    .id(Id::new("top_search_input"))
                                    .frame(false)
                                    .desired_width(input_w)
                                    .font(egui::TextStyle::Body)
                                    .hint_text(RichText::new(hint).size(12.5).color(p.text_faint)),
                            );
                            if self.focus_search {
                                resp.request_focus();
                                self.focus_search = false;
                            }
                            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                actions.push(UiAction::SearchSubmit);
                            }
                            if !resp.has_focus() && !self.search_input.is_empty() {
                                resp.on_hover_text(&self.search_input);
                            }
                            // 把搜索按钮贴到胶囊最右端
                            let btn_size = Vec2::new(58.0, 28.0);
                            let btn_center = egui::pos2(
                                inner_rect.right() - btn_size.x * 0.5 - 2.0,
                                inner_rect.center().y,
                            );
                            ui.scope_builder(
                                egui::UiBuilder::new()
                                    .max_rect(egui::Rect::from_center_size(btn_center, btn_size)),
                                |ui| {
                                    if ui_kit::draw_action_button(
                                        ui,
                                        None,
                                        "搜索",
                                        ui_kit::BtnKind::Primary,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        actions.push(UiAction::SearchSubmit);
                                    }
                                },
                            );
                        });
                    });
                    let _ = cap_rect;

                    ui.add_space(8.0);
                    // Ctrl+K 命令面板按钮
                    let pal_btn = ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Keyboard),
                        "Ctrl K",
                        ui_kit::BtnKind::Secondary,
                        true,
                    );
                    if pal_btn.clicked() {
                        self.show_palette = !self.show_palette;
                        self.palette_input.clear();
                        self.palette_sel = 0;
                    }
                    pal_btn.on_hover_text("打开 Spotlight 命令面板（输入指令或番号快速跳转）");

                    // 右侧工具与登录态胶囊
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        // 登录状态和加载提示变化时，工具按钮保持在同一位置。
                        let (label, col) = match &self.session_status {
                            Some(Ok(_)) => ("已登录", p.green),
                            Some(Err(_)) => ("登录异常", p.red),
                            None => ("验证登录态", p.text_dim),
                        };
                        let g = ui.painter().layout_no_wrap(
                            label.into(),
                            egui::FontId::proportional(12.0),
                            col,
                        );
                        let pill_w = 92.0;
                        let dot_x = (pill_w - g.size().x - 10.0) * 0.5;
                        let (rect, r) =
                            ui.allocate_exact_size(Vec2::new(pill_w, 30.0), Sense::click());
                        ui.painter()
                            .rect_filled(rect, Rounding::same(15), p.bg_hover_soft);
                        ui.painter().rect_stroke(
                            rect,
                            Rounding::same(15),
                            Stroke::new(1.0_f32, p.border),
                            egui::StrokeKind::Inside,
                        );
                        ui.painter().circle_filled(
                            egui::pos2(rect.left() + dot_x, rect.center().y),
                            3.5,
                            col,
                        );
                        ui.painter().galley(
                            egui::pos2(
                                rect.left() + dot_x + 10.0,
                                rect.center().y - g.size().y * 0.5,
                            ),
                            g,
                            col,
                        );
                        if r.clicked() && !self.session_checking {
                            actions.push(UiAction::CheckSession);
                        }
                        let tip = match &self.session_status {
                            Some(Ok(status)) => {
                                format!("{status}\n点击重新检测 JavDB Cookie 登录态")
                            }
                            _ => "点击检测 JavDB Cookie 登录态".to_string(),
                        };
                        r.on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(tip);

                        ui.add_space(4.0);
                        if ui_kit::toolbar_button(ui, Icon::User, "管理与切换账号档案").clicked()
                        {
                            self.show_image_search = false;
                            self.show_profile_modal = true;
                        }
                        if ui_kit::toolbar_button(ui, Icon::Image, "以图搜片（需登录 App JWT）")
                            .clicked()
                        {
                            self.show_profile_modal = false;
                            self.show_image_search = true;
                        }
                        if self.list_loading || self.detail_loading || self.session_checking {
                            ui.add(egui::Spinner::new().size(18.0).color(p.accent_text));
                        }
                    });
                });
            });
    }

    fn draw_left_nav(&mut self, ctx: &Context, _actions: &mut Vec<UiAction>) {
        let p = c_pal();
        let width = if self.nav_collapsed { 72.0 } else { 232.0 };
        let collapsed = self.nav_collapsed;
        let bottom_panel_height = if collapsed { 196.0 } else { 158.0 };

        egui::SidePanel::left("left_nav_main")
            .exact_width(width)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(c_soft_bg())
                    .stroke(Stroke::new(1.0_f32, c_pal().border))
                    .inner_margin(Margin::ZERO),
            )
            .show(ctx, |ui| {
                let total_h = ui.available_height();
                // 顶部品牌区
                let brand_h = 62.0;
                let brand_rect = egui::Rect::from_min_size(ui.cursor().min, Vec2::new(width, brand_h));
                ui.allocate_exact_size(Vec2::new(width, brand_h), Sense::hover());
                let pr = ui.painter();
                pr.line_segment(
                    [brand_rect.left_bottom(), brand_rect.right_bottom()],
                    Stroke::new(1.0_f32, p.border),
                );
                if collapsed {
                    draw_app_logo(ui, brand_rect.center() + Vec2::new(0.0, -4.0), 30.0);
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(0.0, 0.0), Sense::hover());
                    let _ = (r, resp);
                    let fold_rect = egui::Rect::from_center_size(brand_rect.right_bottom() + Vec2::new(-10.0, -8.0), Vec2::splat(18.0));
                    let fold_resp = ui.interact(fold_rect, Id::new("expand_nav_btn"), Sense::click());
                    ui_kit::draw_icon(ui.painter(), fold_rect.center(), 13.0, Icon::ChevronRight, p.text_dim);
                    if fold_resp.clicked() {
                        self.nav_collapsed = false;
                    }
                    fold_resp.on_hover_text("展开侧栏 (Ctrl+B)");
                } else {
                    draw_app_logo(ui, brand_rect.left_top() + Vec2::new(28.0, 29.0), 32.0);
                    ui.painter().text(
                        brand_rect.left_top() + Vec2::new(50.0, 18.0),
                        Align2::LEFT_TOP,
                        "JavDB",
                        crate::theme::bold_font(21.0),
                        p.text,
                    );
                    ui.painter().text(
                        brand_rect.left_top() + Vec2::new(51.0, 42.0),
                        Align2::LEFT_TOP,
                        "DESKTOP  ·  媒体库",
                        egui::FontId::proportional(10.5),
                        p.text_faint,
                    );
                    let fold_rect = egui::Rect::from_center_size(brand_rect.right_center() + Vec2::new(-22.0, 0.0), Vec2::splat(28.0));
                    let fold_resp = ui.interact(fold_rect, Id::new("collapse_nav_btn"), Sense::click());
                    if fold_resp.hovered() {
                        ui.painter().rect_filled(fold_rect, Rounding::same(7), p.bg_hover_soft);
                    }
                    ui_kit::draw_icon(ui.painter(), fold_rect.center(), 16.0, Icon::ChevronLeft, p.text_dim);
                    if fold_resp.clicked() {
                        self.nav_collapsed = true;
                    }
                    fold_resp.on_hover_text("收起侧栏 (Ctrl+B)");
                }

                // 底部固定区域：预留高度，中间放可滚动导航
                let bottom_rect = egui::Rect::from_min_max(
                    egui::pos2(0.0, brand_rect.bottom() + (total_h - brand_h - bottom_panel_height).max(80.0)),
                    egui::pos2(width, brand_rect.bottom() + (total_h - brand_h)),
                );
                let _ = bottom_rect;

                let scroll_avail_h = (total_h - brand_h - bottom_panel_height - 12.0).max(120.0);
                ui.allocate_ui(Vec2::new(width, scroll_avail_h), |ui| {
                    ui.set_clip_rect(ui.max_rect());
                    ScrollArea::vertical()
                        .id_salt("left_nav_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.add_space(8.0);
                            if collapsed {
                                self.draw_nav_rail_icons(ui);
                            } else {
                                let cur_view = self.view;
                                let cur_target = self.current_target.clone();
                                let cur_app_query = self.app_query.clone();
                                let unread_notif = self.notif_unread_badge;
                                let unread_subs = self.subs.unread_count();
                                let fav_count = self.library.favorites.len();
                                let mag_count = self.library.magnets.len();
                                let app_hub_tab = self.app_hub_tab;
                                let info_tab = self.info_tab;
                                let cloud_sec = self.cloud_section;
                                let fav_subs_len = self.subs.last_poll_summary.clone();

                                let dl_active = self.downloads.iter().filter(|d| {
                                    !crate::sqlite_index::is_done_status(&d.status) && d.status != "error" && d.status != "removed"
                                }).count();

                                self.draw_nav_group(ui, 0, "发现与片源", Icon::Compass, |s, ui| {
                                    let home_sel = cur_view == View::Browse && matches!(cur_target, PageTarget::Home { page: 1 });
                                    s.nav_link(ui, "首页", Icon::Home, "home", home_sel, |s| {
                                        s.navigate(PageTarget::Home { page: 1 }, true);
                                    });
                                    let feeds = [
                                        ("含磁链最新", "/?vft=1&vst=2", Icon::Magnet),
                                        ("含中文字幕", "/?vft=2", Icon::Subtitle),
                                        ("可在线播放", "/?vft=4&vst=3", Icon::Play),
                                        ("中字可播放", "/?vft=5&vst=3", Icon::Tv),
                                        ("无码专区", "/uncensored", Icon::Sparkles),
                                        ("欧美专区", "/western", Icon::Globe),
                                        ("FC2 专区", "/tags/fc2?c10=1", Icon::Film),
                                    ];
                                    for (label, href, ic) in feeds {
                                        let sel = cur_view == View::Browse && matches!(&cur_target, PageTarget::Url { href: h, .. } if h == href);
                                        s.nav_link(ui, label, ic, label, sel, |s| {
                                            s.navigate(PageTarget::Url { title: label.into(), href: href.into() }, true);
                                        });
                                    }
                                });
                                let cur_target_1 = cur_target.clone();
                                self.draw_nav_group(ui, 1, "榜单与分类", Icon::Trophy, |s, ui| {
                                    let ranks = [
                                        ("每日有码榜", "/rankings/movies?p=daily&t=censored"),
                                        ("每日无码榜", "/rankings/movies?p=daily&t=uncensored"),
                                        ("热播榜", "/rankings/playback"),
                                        ("TOP 250", "/rankings/top"),
                                    ];
                                    for (label, href) in ranks {
                                        let sel = cur_view == View::Browse && matches!(&cur_target_1, PageTarget::Url { href: h, .. } if h == href);
                                        s.nav_link(ui, label, Icon::Flame, label, sel, |s| {
                                            s.navigate(PageTarget::Url { title: label.into(), href: href.into() }, true);
                                        });
                                    }
                                    let cats = [
                                        ("有码标签", "/tags?c10=1", Icon::Tag),
                                        ("无码标签", "/tags/uncensored?c10=1", Icon::Tag),
                                        ("片商导航", "/makers", Icon::Layers),
                                        ("系列导航", "/series", Icon::List),
                                    ];
                                    for (label, href, ic) in cats {
                                        s.nav_link(ui, label, ic, label, false, |s| {
                                            s.navigate(PageTarget::Url { title: label.into(), href: href.into() }, true);
                                        });
                                    }
                                });
                                self.draw_nav_group(ui, 2, "App 增强", Icon::Sparkles, |s, ui| {
                                    s.nav_item_full(ui, "每周精选", Icon::Star, None, cur_view == View::AppMovies && matches!(cur_app_query, crate::client::AppMovieQuery::Recommend { .. }), |s| {
                                        s.open_app_movies(crate::client::AppMovieQuery::Recommend { period: 0 });
                                    });
                                    s.nav_item_full(ui, "App 最新片库", Icon::Tv, None, cur_view == View::AppMovies && matches!(cur_app_query, crate::client::AppMovieQuery::Latest { .. }), |s| {
                                        s.open_app_movies(crate::client::AppMovieQuery::Latest { filter: "m".into(), page: 1 });
                                    });
                                    s.nav_item_full(ui, "演员库", Icon::Users, None, cur_view == View::Actors || cur_view == View::ActorDetail, |s| {
                                        s.open_actors_tab(0, 1);
                                    });
                                    s.nav_item_full(ui, "App 数据", Icon::Box, if unread_notif > 0 { Some(unread_notif) } else { None }, cur_view == View::AppHub, move |s| {
                                        s.open_app_hub_tab(app_hub_tab);
                                    });
                                    s.nav_item_full(ui, "资讯与帮助", Icon::Info, None, cur_view == View::InfoHub, move |s| {
                                        s.open_info_tab(info_tab);
                                    });
                                });
                                self.draw_nav_group(ui, 3, "我的资料库", Icon::Folder, |s, ui| {
                                    s.nav_item_full(ui, "云端收藏", Icon::Cloud, None, cur_view == View::Cloud, move |s| {
                                        s.open_cloud_section(cloud_sec);
                                    });
                                    s.nav_item_full(ui, "订阅追更", Icon::Bell, if unread_subs > 0 { Some(unread_subs) } else { None }, cur_view == View::Subs, move |s| {
                                        s.view = View::Subs;
                                        s.subs_last_result = Some(fav_subs_len);
                                    });
                                    s.nav_item_full(ui, "本地收藏", Icon::Heart, Some(fav_count), cur_view == View::Favorites, |s| {
                                        s.view = View::Favorites;
                                    });
                                    s.nav_item_full(ui, "浏览历史", Icon::Clock, None, cur_view == View::History, |s| {
                                        s.view = View::History;
                                    });
                                    s.nav_item_full(ui, "下载管理", Icon::Download, if dl_active > 0 { Some(dl_active) } else { None }, cur_view == View::Downloads, |s| {
                                        s.view = View::Downloads;
                                        s.reload_downloads();
                                        s.download_last_error = None;
                                        s.refresh_downloads(false);
                                    });
                                    s.nav_item_full(ui, "本地索引", Icon::Database, None, cur_view == View::Index, |s| s.open_index_view());
                                    s.nav_item_full(ui, "媒体库刮削", Icon::Film, None, cur_view == View::MediaLib, |s| s.view = View::MediaLib);
                                    s.nav_item_full(ui, "智能片库", Icon::Wand, None, cur_view == View::SmartLib, |s| s.open_smart_lib());
                                    s.nav_item_full(ui, "磁力收藏", Icon::Magnet, Some(mag_count), cur_view == View::Magnets, |s| s.view = View::Magnets);
                                });
                            }
                            ui.add_space(10.0);
                        });
                });

                // 底部固定卡片
                let cur_y = brand_rect.bottom() + scroll_avail_h + 4.0;
                let bottom_r = egui::Rect::from_min_max(egui::pos2(0.0, cur_y), egui::pos2(width, total_h));
                ui.scope_builder(egui::UiBuilder::new().max_rect(bottom_r), |ui| {
                    ui.add_space(2.0);
                    ui.painter().line_segment(
                        [egui::pos2(10.0, ui.cursor().min.y), egui::pos2(width - 10.0, ui.cursor().min.y)],
                        Stroke::new(1.0_f32, p.border),
                    );
                    ui.add_space(8.0);
                    if collapsed {
                        ui.vertical_centered(|ui| {
                            ui.spacing_mut().item_spacing.y = 5.0;
                            let mut theme_pick = None;
                            for (id, label, col) in crate::theme::theme_presets() {
                                self.rail_theme_dot(ui, id, label, col, &mut theme_pick);
                            }
                            if let Some(id) = theme_pick {
                                self.set_theme(&id);
                            }
                            if ui_kit::toolbar_button(ui, Icon::Settings, "设置中心").clicked() {
                                self.open_settings_page();
                            }
                            if ui_kit::toolbar_button(ui, Icon::Power, "退出程序").clicked() {
                                self.quit_app_now();
                            }
                        });
                        return;
                    }
                    // 线路状态卡
                    Frame::new()
                        .fill(p.card)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .corner_radius(Rounding::same(10))
                        .inner_margin(Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.set_width(width - 40.0);
                            ui.horizontal(|ui| {
                                let port_up = self.tunnel_online;
                                let (dot_col, st_text) = if !self.cfg.tunnel.enabled && !self.cfg.proxy.trim().is_empty() {
                                    (p.green, "自定义代理已配置")
                                } else if !self.cfg.tunnel.enabled {
                                    (p.green, "直连 / 系统网络")
                                } else if port_up {
                                    (p.green, "SSH 隧道已连接")
                                } else {
                                    (p.accent, "SSH 隧道未连接")
                                };
                                let (dot, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                                ui.painter().circle_filled(dot.center(), 4.0, dot_col);
                                ui.label(RichText::new(st_text).size(11.5).color(p.text));
                            });
                            let btn_txt = if self.cfg.tunnel.enabled { "关闭 SSH 隧道" } else { "配置代理 / 网络" };
                            if ui.small_button(RichText::new(btn_txt).size(10.5).color(p.accent_text)).clicked() {
                                self.network_card_action();
                            }
                        });

                    // 主题小圆点切换行
                    ui.horizontal(|ui| {
                        let mut pick: Option<&str> = None;
                        for (id, label, col) in crate::theme::theme_presets() {
                            let sel = self.cfg.appearance.theme == id;
                            let (rect, r) = ui.allocate_exact_size(Vec2::new(34.0, 24.0), Sense::click());
                            if sel || r.hovered() {
                                ui.painter().rect_stroke(rect, Rounding::same(12), Stroke::new(1.5_f32, if sel { p.accent_text } else { p.border_light }), egui::StrokeKind::Inside);
                            }
                            ui.painter().circle_filled(rect.center(), 7.5, col);
                            if r.clicked() { pick = Some(id); }
                            r.on_hover_text(label);
                        }
                        if let Some(id) = pick { self.set_theme(id); }
                    });

                    // 底部设置 / 退出按钮行
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if ui_kit::draw_action_button(ui, Some(Icon::Settings), "设置", ui_kit::BtnKind::Ghost, true).clicked() {
                            self.open_settings_page();
                        }
                        if ui_kit::draw_action_button(ui, Some(Icon::Power), "退出", ui_kit::BtnKind::Ghost, true).on_hover_text("立即退出程序（也可直接点右上角 X）").clicked() {
                            self.quit_app_now();
                        }
                    });
                });
            });
    }

    fn rail_theme_dot(
        &self,
        ui: &mut Ui,
        id: &str,
        label: &str,
        col: Color32,
        out: &mut Option<String>,
    ) {
        let p = c_pal();
        let sel = self.cfg.appearance.theme == id;
        let (rect, r) = ui.allocate_exact_size(Vec2::new(44.0, 22.0), Sense::click());
        if sel || r.hovered() {
            ui.painter().rect_stroke(
                rect,
                Rounding::same(11),
                Stroke::new(1.2_f32, p.accent_text),
                egui::StrokeKind::Inside,
            );
        }
        ui.painter().circle_filled(rect.center(), 6.5, col);
        if r.clicked() {
            *out = Some(id.to_string());
        }
        r.on_hover_text(label);
    }

    fn draw_nav_rail_icons(&mut self, ui: &mut Ui) {
        let items: [(Icon, &str, bool); 8] = [
            (Icon::Home, "首页", self.view == View::Browse),
            (Icon::Search, "搜索磁力/最新", false),
            (Icon::Cloud, "云端收藏", self.view == View::Cloud),
            (Icon::Bell, "订阅追更", self.view == View::Subs),
            (Icon::Heart, "本地收藏", self.view == View::Favorites),
            (Icon::Download, "下载管理", self.view == View::Downloads),
            (Icon::Database, "本地索引", self.view == View::Index),
            (Icon::Sparkles, "App 数据", self.view == View::AppHub),
        ];
        for (ic, tip, sel) in items {
            let (rect, r) = ui.allocate_exact_size(Vec2::new(72.0, 40.0), Sense::click());
            let p = c_pal();
            if sel || r.hovered() {
                ui.painter().rect_filled(
                    rect.shrink2(Vec2::new(10.0, 3.0)),
                    Rounding::same(9),
                    if sel { p.accent_soft } else { p.bg_hover_soft },
                );
            }
            ui_kit::draw_icon(
                ui.painter(),
                rect.center(),
                19.0,
                ic,
                if sel { p.accent_text } else { p.text_dim },
            );
            if r.clicked() {
                match tip {
                    "首页" => self.navigate(PageTarget::Home { page: 1 }, true),
                    "搜索磁力/最新" => self.navigate(
                        PageTarget::Url {
                            title: "含磁链最新".into(),
                            href: "/?vft=1&vst=2".into(),
                        },
                        true,
                    ),
                    "云端收藏" => {
                        let sec = self.cloud_section;
                        self.open_cloud_section(sec);
                    }
                    "订阅追更" => self.view = View::Subs,
                    "本地收藏" => self.view = View::Favorites,
                    "下载管理" => {
                        self.view = View::Downloads;
                        self.reload_downloads();
                    }
                    "本地索引" => self.open_index_view(),
                    "App 数据" => {
                        let cur = self.app_hub_tab;
                        self.open_app_hub_tab(cur);
                    }
                    _ => {}
                }
            }
            r.on_hover_text(tip);
        }
    }

    fn draw_nav_group(
        &mut self,
        ui: &mut Ui,
        idx: usize,
        title: &str,
        _icon: Icon,
        add_body: impl FnOnce(&mut Self, &mut Ui),
    ) {
        let p = c_pal();
        let open = self.nav_groups_open[idx];
        let (rect, r) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
        if r.hovered() {
            ui.painter().rect_filled(
                rect.shrink2(Vec2::new(6.0, 2.0)),
                Rounding::same(6),
                p.bg_hover_soft,
            );
        }
        ui.painter().text(
            egui::pos2(rect.left() + 18.0, rect.center().y),
            Align2::LEFT_CENTER,
            title,
            crate::theme::bold_font(11.5),
            p.text_dim,
        );
        ui_kit::draw_icon(
            ui.painter(),
            egui::pos2(rect.right() - 22.0, rect.center().y),
            13.0,
            if open {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            },
            p.text_faint,
        );
        if r.clicked() {
            self.nav_groups_open[idx] = !open;
        }
        if open {
            add_body(self, ui);
        }
        ui.add_space(4.0);
    }

    fn nav_link(
        &mut self,
        ui: &mut Ui,
        label: &str,
        icon: Icon,
        _id: &str,
        selected: bool,
        on_click: impl FnOnce(&mut Self),
    ) {
        self.nav_item_full(ui, label, icon, None, selected, on_click);
    }

    fn nav_item_full(
        &mut self,
        ui: &mut Ui,
        label: &str,
        icon: Icon,
        badge: Option<usize>,
        selected: bool,
        on_click: impl FnOnce(&mut Self),
    ) {
        let p = c_pal();
        let (rect, r) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 35.0), Sense::click());
        let hov = r.hovered();
        let bg = if selected {
            p.accent_soft
        } else if hov {
            p.bg_hover_soft
        } else {
            Color32::TRANSPARENT
        };
        if bg != Color32::TRANSPARENT {
            ui.painter()
                .rect_filled(rect.shrink2(Vec2::new(10.0, 1.5)), Rounding::same(8), bg);
        }
        if selected {
            ui.painter().rect_filled(
                egui::Rect::from_min_size(
                    egui::pos2(rect.left() + 10.0, rect.center().y - 9.0),
                    Vec2::new(3.0, 18.0),
                ),
                Rounding::same(2),
                p.accent,
            );
        }
        let fg = if selected {
            p.accent_text
        } else if hov {
            p.text
        } else {
            p.text
        };
        let fg_icon = if selected {
            p.accent_text
        } else if hov {
            p.accent_text
        } else {
            p.text_dim
        };
        ui_kit::draw_icon(
            ui.painter(),
            egui::pos2(rect.left() + 27.0, rect.center().y),
            16.5,
            icon,
            fg_icon,
        );
        ui.painter().text(
            egui::pos2(rect.left() + 45.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(13.0),
            if selected {
                fg
            } else {
                if hov {
                    p.text
                } else {
                    c_pal().text
                }
            },
        );
        if let Some(n) = badge {
            if n > 0 {
                let txt = if n > 99 {
                    "99+".to_string()
                } else {
                    n.to_string()
                };
                let g = ui.painter().layout_no_wrap(
                    txt,
                    egui::FontId::proportional(10.5),
                    if selected { p.accent_text } else { p.text_dim },
                );
                let bw = (g.size().x + 12.0).max(22.0);
                let br = egui::Rect::from_center_size(
                    egui::pos2(rect.right() - 20.0 - bw * 0.5 + 8.0, rect.center().y),
                    Vec2::new(bw, 18.0),
                );
                ui.painter().rect_filled(
                    br,
                    Rounding::same(9),
                    if selected {
                        p.accent_soft
                    } else {
                        p.bg_hover_soft
                    },
                );
                ui.painter().galley(
                    egui::pos2(
                        br.center().x - g.size().x * 0.5,
                        br.center().y - g.size().y * 0.5,
                    ),
                    g,
                    if selected { p.accent_text } else { p.text_dim },
                );
            }
        }
        if r.clicked() {
            on_click(self);
        }
    }

    fn network_card_action(&mut self) {
        self.offline_demo = false;
        if self.cfg.tunnel.enabled {
            self.cfg.tunnel.enabled = false;
            self.settings_draft.tunnel.enabled = false;
            self.images.tunnel_cfg = self.cfg.tunnel.clone();
            let _ = save_config(&self.cfg);
            let _ = self.cmd_tx.send(WorkerCmd::StopTunnel {
                tunnel: self.cfg.tunnel.clone(),
            });
            self.toast("已关闭 SSH 隧道");
            return;
        }
        self.open_settings_at(SettingsTarget::Network);
    }

    fn open_cloud_section(&mut self, section: CloudSection) {
        self.cloud_section = section;
        self.cloud_list_detail = None;
        self.cloud_select_mode = false;
        self.cloud_selected.clear();
        let url = format!(
            "{}{}",
            self.cfg.base_url.trim_end_matches('/'),
            section.path()
        );
        self.load_cloud_url(&url);
    }

    fn load_cloud_url(&mut self, url: &str) {
        self.cloud_selected.clear();
        self.pending_remove = None;
        self.renaming_list = None;
        self.view = View::Cloud;
        self.cloud_page_path = url.to_string();
        self.cloud_loading = true;
        self.cloud_error = None;
        self.cloud_request_id += 1;
        self.active_cloud_request = self.cloud_request_id;
        let _ = self.cmd_tx.send(WorkerCmd::FetchCloud {
            request_id: self.cloud_request_id,
            url: url.to_string(),
            base_url: self.cfg.base_url.clone(),
            proxy: self.cfg.proxy.clone(),
            tunnel: self.cfg.tunnel.clone(),
            cookie: self.cfg.cookie_plain(),
        });
    }

    fn request_list_options(&mut self) {
        let Some(d) = self.detail.clone() else { return };
        self.list_options_loading = true;
        self.list_options_error = None;
        let _ = self.cmd_tx.send(WorkerCmd::FetchListOptions {
            video_id: d.id.clone(),
            detail_url: d.url.clone(),
            base_url: self.cfg.base_url.clone(),
            proxy: self.cfg.proxy.clone(),
            tunnel: self.cfg.tunnel.clone(),
            cookie: self.cfg.cookie_plain(),
        });
    }

    fn open_app_movies(&mut self, query: crate::client::AppMovieQuery) {
        self.app_query = query;
        self.app_loading = true;
        self.app_error = None;
        self.app_req_id += 1;
        self.active_app_req = self.app_req_id;
        self.view = View::AppMovies;
        let _ = self.cmd_tx.send(WorkerCmd::FetchAppMovies {
            request_id: self.app_req_id,
            query: self.app_query.clone(),
            base_url: self.cfg.base_url.clone(),
            proxy: self.cfg.proxy.clone(),
            tunnel: self.cfg.tunnel.clone(),
        });
    }

    fn open_actors_tab(&mut self, tab: u8, page: u32) {
        self.actor_tab = tab;
        self.actor_page = page.max(1);
        self.actor_loading = true;
        self.actor_error = None;
        self.actor_req_id += 1;
        self.active_actor_req = self.actor_req_id;
        self.view = View::Actors;
        let query = if tab == 0 {
            crate::client::ActorQuery::Groups
        } else {
            crate::client::ActorQuery::List {
                actor_type: if tab == 1 {
                    "censored".into()
                } else {
                    "uncensored".into()
                },
                page: self.actor_page,
            }
        };
        let _ = self.cmd_tx.send(WorkerCmd::FetchActors {
            request_id: self.actor_req_id,
            query,
            proxy: self.cfg.proxy.clone(),
            tunnel: self.cfg.tunnel.clone(),
        });
    }

    fn open_actor_detail(&mut self, id: String) {
        self.view = View::ActorDetail;
        self.actor_bio_loading = true;
        self.actor_bio_error = None;
        self.actor_bio = None;
        self.actor_bio_req_id += 1;
        self.active_bio_req = self.actor_bio_req_id;
        let _ = self.cmd_tx.send(WorkerCmd::FetchActorDetail {
            request_id: self.actor_bio_req_id,
            id,
            proxy: self.cfg.proxy.clone(),
            tunnel: self.cfg.tunnel.clone(),
        });
    }

    fn send_cloud_action(&mut self, action: crate::client::CloudActionKind) {
        self.cloud_action_busy = true;
        let _ = self.cmd_tx.send(WorkerCmd::CloudAction {
            action,
            cookie: self.cfg.cookie_plain(),
            proxy: self.cfg.proxy.clone(),
            tunnel: self.cfg.tunnel.clone(),
            base_url: self.cfg.base_url.clone(),
        });
    }

    // ------------------------------------------------------------------
    // v0.3.0 新增：订阅追更 / 下载管理 / 本地索引 / 提交磁链 的辅助方法
    // ------------------------------------------------------------------

    fn reload_detail_force(&mut self) {
        let Some(d) = self.detail.clone() else { return };
        self.detail_loading = true;
        self.detail_error = None;
        self.detail_request_id += 1;
        self.active_detail_request = self.detail_request_id;
        let _ = self.cmd_tx.send(WorkerCmd::FetchDetail {
            request_id: self.detail_request_id,
            url: d.url.clone(),
            cookie: self.cfg.cookie_plain(),
            proxy: self.cfg.proxy.clone(),
            tunnel: self.cfg.tunnel.clone(),
            base_url: self.cfg.base_url.clone(),
            force: true,
        });
    }

    fn reload_downloads(&mut self) {
        self.downloads = self
            .index
            .as_ref()
            .map(|i| i.all_downloads())
            .unwrap_or_default();
    }

    fn refresh_downloads(&mut self, manual: bool) {
        if !self.cfg.download.enabled() {
            if manual {
                self.toast(
                    "尚未启用下载器：请到「设置中心 → 下载与自动化」选择 qBittorrent 或 aria2",
                );
            }
            return;
        }
        if self.download_refreshing || self.download_control_busy || self.pending_delete.is_some() {
            return;
        }
        self.download_refreshing = self
            .cmd_tx
            .send(WorkerCmd::RefreshDownloads {
                download: self.cfg.download.clone(),
                image_dir: self.cfg.effective_image_dir(),
            })
            .is_ok();
        if !self.download_refreshing {
            self.download_last_error = Some("下载服务已停止，无法刷新".into());
        }
    }

    fn send_to_downloader(&mut self, magnet: &str, code: &str, title: &str) {
        if !self.cfg.download.enabled() {
            self.toast("尚未启用下载器：请到「设置中心 → 下载与自动化」配置 qBittorrent 或 aria2");
            self.open_settings_at(SettingsTarget::Downloader);
            return;
        }
        if magnet.trim().is_empty() {
            return;
        }
        self.magnet_sending.insert(quality::magnet_key(magnet));
        let _ = self.cmd_tx.send(WorkerCmd::SendToDownloader {
            magnet: magnet.to_string(),
            code: code.to_string(),
            title: title.to_string(),
            download: self.cfg.download.clone(),
        });
        self.toast(format!("正在发送到 {}…", self.cfg.download.client_label()));
    }

    fn request_subs_poll_for_ids(&mut self, ids: Vec<String>, manual: bool) {
        if !manual {
            if let Err(e) = crate::net_guard::background_gate() {
                self.subs_last_result = Some(e);
                return;
            }
        }
        if let Some(rem) = crate::net_guard::cooldown_remaining_secs() {
            if manual {
                self.toast(format!(
                    "当前处于限流冷却期（剩余 {rem} 秒），请稍后再手动检查"
                ));
                return;
            }
        }
        let targets: Vec<crate::subs::SubPollTarget> = self
            .subs
            .poll_targets_paged(4)
            .into_iter()
            .filter(|t| ids.is_empty() || ids.contains(&t.sub_id))
            .collect();
        if targets.is_empty() {
            if manual {
                self.toast("还没有订阅：先添加演员 / 系列 / 片商 / 标签 / 关键词");
            }
            return;
        }
        if self.subs_loading {
            return;
        }
        self.subs_loading = true;
        if manual {
            self.toast("正在检查订阅更新（自动翻页补漏）…");
        }
        let _ = self.cmd_tx.send(WorkerCmd::PollSubscriptionsPaged {
            targets,
            base_url: self.cfg.base_url.clone(),
            cookie: self.cfg.cookie_plain(),
            proxy: self.cfg.proxy.clone(),
            tunnel: self.cfg.tunnel.clone(),
        });
    }

    fn request_subs_poll(&mut self, manual: bool) {
        self.request_subs_poll_for_ids(Vec::new(), manual);
    }

    fn add_subscription(&mut self, kind: SubKind, label: String, href: String) {
        let label = label.trim().to_string();
        if label.is_empty() || href.trim().is_empty() {
            return;
        }
        let (added, _id) = self.subs.subscribe(kind.clone(), label.clone(), href);
        if added {
            self.subs.save();
            self.toast(format!(
                "已订阅{}「{}」：首次检查建立基线，之后的新片会提醒",
                kind.label(),
                label
            ));
            self.request_subs_poll(false);
        } else {
            self.toast(format!("已经订阅过「{}」", label));
        }
    }

    fn add_sub_from_input(&mut self) {
        let raw = self.sub_input.trim().to_string();
        if raw.is_empty() {
            self.toast("请输入关键词，或粘贴列表页链接");
            return;
        }
        match self.sub_input_kind {
            SubKind::Keyword => {
                let (added, _id) = self.subs.subscribe_keyword(&raw);
                if added {
                    self.sub_input.clear();
                    self.subs.save();
                    self.toast(format!("已添加关键词订阅「{raw}」，正在检查…"));
                    self.request_subs_poll(false);
                } else {
                    self.toast("该关键词已在订阅列表中");
                }
            }
            ref kind => {
                if raw.starts_with("http") || raw.starts_with('/') {
                    let slug = raw
                        .trim_end_matches('/')
                        .rsplit('/')
                        .next()
                        .unwrap_or("")
                        .split('?')
                        .next()
                        .unwrap_or("")
                        .to_string();
                    let label = if slug.is_empty() { raw.clone() } else { slug };
                    self.add_subscription(kind.clone(), label, raw.clone());
                    self.sub_input.clear();
                } else {
                    self.toast("请粘贴该条目的 JavDB 列表页链接（/ 或 https:// 开头）；关键词请把类型切换为「关键词」");
                }
            }
        }
    }

    fn reset_web_session(&mut self) {
        self.requests.session.advance();
        self.session_checking = false;
        self.session_status = None;
        self.active_cloud_request = 0;
        self.cloud_page = None;
        self.cloud_loading = false;
        self.cloud_error = None;
        self.cloud_page_path.clear();
        self.cloud_list_detail = None;
        self.cloud_selected.clear();
        self.cloud_select_mode = false;
        self.pending_remove = None;
        self.renaming_list = None;
        self.show_list_modal = false;
        self.list_options.clear();
        self.list_options_loading = false;
        self.list_options_error = None;
        self.active_detail_request = 0;
        self.detail_loading = false;
        self.pending_detail_url.clear();
        self.detail_trail.clear();
        if self.settings_origin == View::Detail {
            self.settings_origin = View::Browse;
        }
        self.detail = None;
        self.detail_official = None;
        self.detail_error = None;
        self.close_preview();
        self.related_lists.clear();
        self.show_submit_magnet = false;
        self.submit_busy = false;
        self.show_card_modal = None;
        self.card_cover_rx = None;
        self.card_cover_loaded = None;
        if self.view == View::Detail {
            self.view = View::Browse;
        }
        self.reset_reviews_state();
        self.liked_local.clear();
        self.new_review_content.clear();
        if !self.offline_demo {
            self.invalidate_browse_results();
        }
    }

    fn reset_app_session(&mut self) {
        self.requests.login.advance();
        self.requests.captcha.advance();
        self.requests.image.advance();
        self.requests.app.advance();
        self.requests.badge.advance();
        self.app_jwt_loading = false;
        self.app_jwt_error = None;
        self.app_jwt_status = None;
        self.app_jwt_title.clear();
        self.app_captcha_tex = None;
        self.app_captcha_key.clear();
        self.app_captcha_loading = false;
        self.app_captcha_input.clear();
        self.app_jwt_movies.clear();
        self.app_jwt_reviews.clear();
        self.app_jwt_notifs.clear();
        self.app_jwt_play_sources.clear();
        self.show_play_sources_modal = false;
        self.image_search_results.clear();
        self.image_search_busy = false;
        self.image_search_error = None;
        self.following_tags.clear();
        self.magnet_hits.clear();
        self.notif_page = 1;
        self.notif_has_more = false;
        self.notif_unread_badge = 0;
        self.notif_badge_checking = false;
        self.last_notif_check = None;
        if self.search_use_app {
            self.search_use_app = false;
            if matches!(self.current_target, PageTarget::Search { .. }) && !self.offline_demo {
                self.invalidate_browse_results();
            }
        }
        self.update_tray_tooltip();
    }

    fn reset_settings_drafts(&mut self) {
        self.settings_draft = self.cfg.clone();
        self.offline_115_cookie_draft = self.cfg.offline_115_cookie();
        self.cookie_draft = self.cfg.cookie_plain();
        self.webdav_password_draft = self.cfg.webdav.password();
        self.qb_password_draft = self.cfg.download.qb_password();
        self.aria2_token_draft = self.cfg.download.aria2_token();
        self.app_login_pwd_draft = self.cfg.app_auth.password();
    }

    fn open_index_view(&mut self) {
        self.view = View::Index;
        self.index_search();
    }

    fn index_search(&mut self) {
        self.index_searched = true;
        let (movies, magnets) = match &self.index {
            Some(idx) => (
                idx.search_movies(&self.index_query, 200),
                idx.search_magnets(&self.index_query, 200),
            ),
            None => (Vec::new(), Vec::new()),
        };
        self.index_results_movies = movies;
        self.index_results_magnets = magnets;
    }

    fn open_submit_magnet_modal(&mut self) {
        self.show_submit_magnet = true;
        self.submit_busy = false;
        self.submit_error = None;
    }

    /// 链接输入框变化时，按官网同款规则解析并自动填入名称 / 大小 / 文件数。
    fn refresh_submit_parse(&mut self) {
        let link = self.submit_link.trim().to_string();
        if link.is_empty() {
            self.submit_error = None;
            return;
        }
        match quality::parse_submission_link(&link) {
            Ok(parsed) => {
                self.submit_error = None;
                // 用户没有手动改过名称时，自动跟随链接里的 dn / 文件名
                if self.submit_name.is_empty() || self.submit_name == self.submit_name_auto {
                    self.submit_name = parsed.name_hint.clone();
                }
                self.submit_name_auto = parsed.name_hint.clone();
                if let Some(mb) = parsed.size_mb {
                    self.submit_size = mb.to_string();
                    self.submit_unit = "MB".to_string();
                }
                if let Some(n) = parsed.files_count {
                    self.submit_files = n.to_string();
                }
            }
            Err(e) => {
                self.submit_error = Some(e);
            }
        }
    }

    fn submit_magnet(&mut self) {
        let Some(d) = self.detail.clone() else { return };
        let link = self.submit_link.trim().to_string();
        if let Err(e) = quality::parse_submission_link(&link) {
            self.submit_error = Some(e);
            return;
        }
        if self.cfg.cookie_plain().trim().is_empty() {
            self.submit_error = Some("需要登录 Cookie 才能提交磁链".into());
            return;
        }
        let name = if self.submit_name.trim().is_empty() {
            d.code.clone()
        } else {
            self.submit_name.trim().to_string()
        };
        self.submit_busy = true;
        self.submit_error = None;
        let _ = self.cmd_tx.send(WorkerCmd::SubmitMagnet {
            base_url: self.cfg.base_url.clone(),
            detail_url: d.url.clone(),
            link,
            name,
            size: self.submit_size.trim().to_string(),
            size_unit: self.submit_unit.clone(),
            files_count: self.submit_files.trim().to_string(),
            cn: self.submit_cn,
            hd: self.submit_hd,
            cookie: self.cfg.cookie_plain(),
            proxy: self.cfg.proxy.clone(),
            tunnel: self.cfg.tunnel.clone(),
        });
    }

    fn draw_status_bar(&mut self, ctx: &Context) {
        let p = c_pal();
        egui::TopBottomPanel::bottom("status_bar")
            .exact_height(25.0)
            .frame(
                Frame::new()
                    .fill(c_soft_bg())
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .inner_margin(Margin::symmetric(16, 4)),
            )
            .show(ctx, |ui| {
                // 底栏比普通按钮行矮，按实际可用高度居中。避免在底栏泄露代理凭证。
                ui.spacing_mut().interact_size.y = ui.available_height();
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (col, short) = if !self.cfg.tunnel.enabled {
                        let status = if self.cfg.proxy.trim().is_empty() {
                            "网络直连"
                        } else {
                            "已配置代理"
                        };
                        (p.green, status)
                    } else if self.tunnel_online {
                        (p.green, "SSH 隧道已连接")
                    } else {
                        (p.accent, "SSH 隧道未连接")
                    };
                    let (dot, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                    ui.painter().circle_filled(dot.center(), 3.5, col);
                    ui.label(RichText::new(short).size(11.0).color(p.text_dim));
                    ui.separator();
                    if self.view == View::Browse && !self.list_items.is_empty() {
                        ui.label(RichText::new(format!("本页 {} 部", self.list_items.len())).size(11.0).color(p.text_faint));
                        ui.separator();
                    }
                    ui.label(RichText::new(format!("v{}", env!("CARGO_PKG_VERSION"))).size(11.0).color(p.text_faint));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new("Esc 返回   ·   Ctrl+F 搜索   ·   Ctrl+K 命令面板   ·   Ctrl+B 折叠侧栏").size(11.0).color(p.text_faint));
                    });
                });
            });
    }

    // ------------------------------------------------------------------
    // v0.3.0 新页面：订阅追更 / 下载管理 / 本地索引 / 提交磁链弹窗
    // ------------------------------------------------------------------

    // ------------------------------------------------------------------
    // v0.5.0 新页面与弹窗
    // ------------------------------------------------------------------

    // 加密备份与 SSH 远端操作已迁移到 feature_modals.rs 的后台线程任务（start_backup_task），避免 Argon2id 与 SSH 超时阻塞 UI 帧。

    fn open_smart_lib(&mut self) {
        self.view = View::SmartLib;
        let id = if self.active_smart_rule_id.is_empty() {
            self.smart_store
                .rules
                .first()
                .map(|r| r.id.clone())
                .unwrap_or_default()
        } else {
            self.active_smart_rule_id.clone()
        };
        if !id.is_empty() {
            self.run_smart_rule(&id);
        }
    }

    fn run_smart_rule(&mut self, id: &str) {
        self.active_smart_rule_id = id.to_string();
        if let (Some(rule), Some(idx)) = (
            self.smart_store.rules.iter().find(|r| r.id == id).cloned(),
            self.index.as_ref(),
        ) {
            self.smart_draft = rule.clone();
            self.smart_tags_input = rule.include_tags.join(", ");
            self.smart_ex_tags_input = rule.exclude_tags.join(", ");
            self.smart_results = self.smart_store.evaluate(&rule, idx);
        }
    }

    fn open_smart_lib_with_context(&mut self, d: &MovieDetail) {
        self.smart_draft = crate::smart_lists::SmartRule {
            id: format!("custom_{}", subs::now_ts()),
            name: format!("{} 相关规则", d.code),
            keyword: String::new(),
            min_score: d.score.unwrap_or(4.0),
            only_cn: d
                .tags
                .iter()
                .any(|t| t.name.contains("中字") || t.name.contains("字幕")),
            include_tags: d.tags.iter().take(3).map(|t| t.name.clone()).collect(),
            limit: 200,
            ..Default::default()
        };
        self.smart_tags_input = self.smart_draft.include_tags.join(", ");
        self.smart_ex_tags_input.clear();
        self.view = View::SmartLib;
    }

    fn open_review_card(&mut self, r: crate::model::ReviewItem) {
        self.show_card_modal = Some(r);
        self.render_current_card_texture();
    }

    fn open_review_card_demo(&mut self) {
        self.open_review_card(crate::model::ReviewItem {
            id: "demo".into(), author: "iamerdiofc".into(), score: 5, likes: 68, date: "2026-12-26".into(),
            content: "剧情节奏很紧凑，演员的演绎非常到位。中文字幕翻译准确，整体观感超出预期，值得推荐收藏！".into(),
            ..Default::default()
        });
        if let Some(d) = self.detail.clone() {
            // demo 使用详情页标题（如果有）
            let _ = d.title;
        }
    }

    fn render_current_card_texture(&mut self) {
        let Some(r) = self.show_card_modal.clone() else {
            return;
        };
        let (code, title) = self
            .detail
            .as_ref()
            .map(|d| (d.code.clone(), d.title.clone()))
            .unwrap_or((
                "START-689".to_string(),
                "示例影片标题（可打开任意详情页生成真实卡片）".to_string(),
            ));
        // 优先读已缓存封面；未缓存时在后台线程异步拉取并回填，绝不在 UI 渲染帧内同步 curl 阻塞 15 秒。
        let cover_url = self
            .detail
            .as_ref()
            .map(|d| d.cover_url.clone())
            .or_else(|| {
                self.list_items
                    .iter()
                    .find(|m| m.code == code)
                    .map(|m| m.cover_url.clone())
            })
            .unwrap_or_default();
        let mut cover_img = self.images.find_cached_rgba(&self.ctx, &cover_url);
        if cover_img.is_none() {
            if let Some((cu, rgba)) = &self.card_cover_loaded {
                if cu == &cover_url {
                    cover_img = Some(rgba.clone());
                }
            }
        }
        if !self.offline_demo
            && cover_img.is_none()
            && cover_url.starts_with("http")
            && self.card_cover_rx.is_none()
        {
            let proxy = self.cfg.effective_proxy();
            let base = self.cfg.base_url.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            self.card_cover_rx = Some(rx);
            std::thread::spawn(move || {
                let result = crate::client::public_image(&cover_url, &proxy, &base, false).ok();
                let _ = tx.send((cover_url, result));
            });
        }
        let input = crate::cards::ReviewCardInput {
            code: &code,
            title: &title,
            score: r.score.clamp(1, 5),
            author: &r.author,
            content: &r.content,
            date: &r.date,
            theme_id: &self.card_theme_id,
            cover: cover_img.as_ref(),
        };
        match crate::cards::render_review_card(&input) {
            Ok(img) => {
                let out_dir = crate::config::default_data_dir().join("cards");
                let _ = std::fs::create_dir_all(&out_dir);
                let path = out_dir.join(format!("card_{}_{}.png", code, self.card_theme_id));
                let _ = img.save(&path);
                self.card_preview_path = path.to_string_lossy().to_string();
                let rgba = img;
                let ci = egui::ColorImage::from_rgba_unmultiplied(
                    [rgba.width() as usize, rgba.height() as usize],
                    rgba.as_raw(),
                );
                self.card_tex = Some(self.ctx.load_texture(
                    "review_card_preview",
                    ci,
                    egui::TextureOptions::LINEAR,
                ));
            }
            Err(e) => self.toast(format!("生成卡片失败：{e}")),
        }
    }

    fn open_annual_report(&mut self) {
        let idx_m = self.index.as_ref().map(|i| i.movie_count()).unwrap_or(0);
        let idx_g = self.index.as_ref().map(|i| i.magnet_count()).unwrap_or(0);
        let ss = self.index.as_ref().map(|i| i.stats()).unwrap_or_default();
        let watched_total = self
            .index
            .as_ref()
            .map(|i| i.watched_count_total())
            .unwrap_or(0);
        let ssum = self.index.as_ref().map(|i| i.summary_stats());
        let avg_sc = ssum
            .as_ref()
            .map(|s| {
                let nums: Vec<f32> = s
                    .score_buckets
                    .iter()
                    .enumerate()
                    .map(|(i, b)| {
                        let mid = match i {
                            0 => 4.7,
                            1 => 4.25,
                            2 => 3.75,
                            3 => 3.0,
                            _ => 0.0,
                        };
                        mid * b.count as f32
                    })
                    .filter(|v| *v > 0.0)
                    .collect();
                if nums.is_empty() {
                    0.0
                } else {
                    nums.iter().sum::<f32>() / nums.len().max(1) as f32
                }
            })
            .unwrap_or(0.0);
        let tags = ssum
            .map(|s| s.top_tags.into_iter().map(|t| (t.name, t.count)).collect())
            .unwrap_or_default();
        let data = crate::cards::AnnualReportData {
            year: current_year_local(),
            total_movies_indexed: idx_m.max(idx_g),
            total_magnets_indexed: idx_g,
            total_reviews: watched_total.max(ss.reviews),
            total_downloaded: ss.downloads,
            avg_score: avg_sc,
            top_tags: tags,
            top_codes: Vec::new(),
        };
        if let Ok(img) = crate::cards::render_annual_report(&data, &self.card_theme_id) {
            let out_dir = crate::config::default_data_dir().join("cards");
            let _ = std::fs::create_dir_all(&out_dir);
            let p = out_dir.join("annual_report_2026.png");
            let _ = img.save(&p);
            self.annual_path = p.to_string_lossy().to_string();
            let rgba = img;
            let ci = egui::ColorImage::from_rgba_unmultiplied(
                [rgba.width() as usize, rgba.height() as usize],
                rgba.as_raw(),
            );
            self.annual_tex = Some(self.ctx.load_texture(
                "annual_report_preview",
                ci,
                egui::TextureOptions::LINEAR,
            ));
            self.show_annual_modal = true;
        }
    }

    fn can_search_image(&self) -> bool {
        let auth = &self.cfg.app_auth;
        (auth.jwt_exp == 0 || auth.jwt_exp > subs::now_ts()) && auth.has_jwt()
    }

    fn search_by_url_image(&mut self, url: &str) {
        self.show_image_search = true;
        if self.image_search_busy || !self.can_search_image() {
            return;
        }
        // 查找磁盘缓存文件；若无则后台下载并调用以图搜片
        let path = self.images.cached_file_for_url(url);
        if let Some(p) = path {
            self.run_image_search_file(p);
            return;
        }
        self.image_search_path.clear();
        self.start_image_search(crate::client::ImageSearchSource::Remote(url.to_string()));
    }

    fn run_image_search_file(&mut self, path: std::path::PathBuf) {
        self.image_search_path = path.to_string_lossy().to_string();
        self.start_image_search(crate::client::ImageSearchSource::Local(path));
    }

    fn start_image_search(&mut self, source: crate::client::ImageSearchSource) {
        self.image_search_busy = true;
        self.image_search_error = None;
        self.image_search_results.clear();
        self.show_image_search = true;
        if self
            .cmd_tx
            .send(WorkerCmd::SearchByImage {
                request_id: self.requests.image.advance(),
                jwt: self.cfg.app_auth.jwt(),
                source,
                base_url: self.cfg.base_url.clone(),
                proxy: self.cfg.proxy.clone(),
                tunnel: self.cfg.tunnel.clone(),
            })
            .is_err()
        {
            self.image_search_busy = false;
            self.image_search_error = Some("以图搜片工作线程已退出".into());
        }
    }

    fn open_offline_push_single(&mut self, url: &str) {
        self.offline_push_urls = url.to_string();
        self.show_offline_push_modal = true;
    }

    fn play_preview_m3u8_external(&mut self, d: &MovieDetail) {
        self.toast("正在获取最新签名预览流并调起外部播放器…");
        let _ = self.cmd_tx.send(WorkerCmd::PlayPreviewExternal {
            preview_api_url: d.preview_video.clone(),
            detail_url: d.url.clone(),
            code: d.code.clone(),
            base_url: self.cfg.base_url.clone(),
            cookie: self.cfg.cookie_plain(),
            proxy: self.cfg.proxy.clone(),
            tunnel: self.cfg.tunnel.clone(),
            player_cfg: self.cfg.player_ext.clone(),
        });
    }

    fn draw_media_lib(&mut self, ui: &mut Ui, _actions: &mut Vec<UiAction>) {
        ScrollArea::vertical().show(ui, |ui| {
            ui.label(RichText::new("🎬 本地媒体库刮削与整理").size(20.0).strong().color(acc_text()));
            ui.label(RichText::new("功能类似 JavSP：扫描本机目录中的视频文件，按文件名识别番号，自动重命名归档并生成 Kodi/Emby/Jellyfin 兼容 NFO、海报和演员信息。").color(c_text_dim()));
            ui.add_space(8.0);
            ui.group(|ui| {
                ui.set_max_width(860.0);
                ui.horizontal(|ui| {
                    ui.label("源目录:");
                    ui.add(TextEdit::singleline(&mut self.media_folder_input).desired_width(420.0).hint_text("例如 D:\\Downloads\\javdb"));
                    if ui.button("浏览…").clicked() {
                        if let Some(d) = rfd::FileDialog::new().pick_folder() {
                            self.media_folder_input = d.to_string_lossy().to_string();
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("归档到（留空原地整理）:");
                    ui.add(TextEdit::singleline(&mut self.settings_draft.media_library.root_dir).desired_width(380.0));
                    if ui.button("浏览…").clicked() {
                        if let Some(d) = rfd::FileDialog::new().pick_folder() {
                            self.settings_draft.media_library.root_dir = d.to_string_lossy().to_string();
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("命名模板:");
                    ui.add(TextEdit::singleline(&mut self.settings_draft.media_library.template).desired_width(280.0));
                    ui.label(RichText::new("变量：{code} {title} {year} {actor} {maker} {date}").size(11.0).color(c_text_dim()));
                });
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut self.settings_draft.media_library.group_by_actor, "按第一演员分文件夹");
                    ui.checkbox(&mut self.settings_draft.media_library.group_by_maker, "按片商分文件夹");
ui.checkbox(&mut self.settings_draft.media_library.write_actor_info, "在 NFO 中写入演员信息");
                    ui.checkbox(&mut self.media_fetch_online, "联网抓取完整元数据（演员/片商/标签/封面）");
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new("文件目标名预览：").color(c_text_dim()));
                    let t = crate::scraper_lib::render_template(&self.settings_draft.media_library.template, "START-689", "示例标题", "2027-01-06", &["天神羽衣".into()], "SOD");
                    ui.label(format!("{t}.mkv"));
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!self.media_scraping && !self.media_folder_input.trim().is_empty(), Button::new(RichText::new("▶ 开始扫描与刮削").strong().color(Color32::from_rgb(20, 20, 20))).fill(ACCENT))
                        .clicked()
                    {
                        let ml = self.settings_draft.media_library.clone();
                        if !ml.root_dir.trim().is_empty() {
                            self.cfg.media_library.root_dir = ml.root_dir.clone();
                            let _ = save_config(&self.cfg);
                        }
                        self.cfg.media_library = ml.clone();
                        self.media_scraping = true;
                        self.media_scrape_status = "正在扫描目录…".into();
                        let _ = self.cmd_tx.send(WorkerCmd::ScrapeMediaFolder {
                            folder: self.media_folder_input.trim().to_string(),
                            cfg: ml,
                            fetch_online: self.media_fetch_online,
                            base_url: self.cfg.base_url.clone(),
                            cookie: self.cfg.cookie_plain(),
                            proxy: self.cfg.proxy.clone(),
                            tunnel: self.cfg.tunnel.clone(),
                        });
                    }
                    if self.media_scraping { ui.spinner(); }
                    if ui.button("📊 生成年度数据报告").clicked() {
                        self.open_annual_report();
                    }
                });
                if !self.media_scrape_status.is_empty() {
                    ui.add_space(6.0);
                    ui.label(RichText::new(&self.media_scrape_status).color(acc_text()));
                }
            });
        });
    }

    fn draw_smart_lib(&mut self, ui: &mut Ui, actions: &mut Vec<UiAction>) {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("✨ 智能片库（规则自动筛选）")
                    .size(20.0)
                    .strong()
                    .color(acc_text()),
            );
            ui.label(
                RichText::new("基于本地 SQLite 索引实时计算，不消耗任何网络请求")
                    .size(11.5)
                    .color(c_text_dim()),
            );
        });
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            let rules = self.smart_store.rules.clone();
            for r in &rules {
                let sel = self.active_smart_rule_id == r.id;
                if ui
                    .add(
                        Button::new(RichText::new(&r.name).color(if sel {
                            Color32::from_rgb(20, 20, 20)
                        } else {
                            c_body_text()
                        }))
                        .fill(if sel { ACCENT } else { c_card() }),
                    )
                    .clicked()
                {
                    self.run_smart_rule(&r.id);
                }
            }
            if ui.small_button("＋ 新建规则").clicked() {
                let id = format!("smart_{}", subs::now_ts());
                self.smart_store.rules.push(crate::smart_lists::SmartRule {
                    id: id.clone(),
                    name: "新片库规则".into(),
                    ..Default::default()
                });
                self.smart_store.save();
                self.run_smart_rule(&id);
            }
        });
        ui.add_space(6.0);
        Frame::new()
            .fill(c_card())
            .corner_radius(Rounding::same(6))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("规则名:");
                    ui.add(TextEdit::singleline(&mut self.smart_draft.name).desired_width(240.0));
                    ui.label("关键词:");
                    ui.add(
                        TextEdit::singleline(&mut self.smart_draft.keyword).desired_width(120.0),
                    );
                    ui.label("最低评分:");
                    ui.add(
                        egui::DragValue::new(&mut self.smart_draft.min_score)
                            .range(0.0..=5.0)
                            .speed(0.05),
                    );
                    ui.checkbox(&mut self.smart_draft.only_cn, "仅中字");
                    ui.checkbox(&mut self.smart_draft.only_magnet, "仅含磁链");
                    ui.label("最短片长(分钟):");
                    ui.add(egui::DragValue::new(&mut self.smart_draft.min_duration).range(0..=600));
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label("包含标签(逗号分隔):");
                    ui.add(TextEdit::singleline(&mut self.smart_tags_input).desired_width(240.0));
                    ui.label("排除标签:");
                    ui.add(
                        TextEdit::singleline(&mut self.smart_ex_tags_input).desired_width(200.0),
                    );
                    ui.label("上限:");
                    ui.add(egui::DragValue::new(&mut self.smart_draft.limit).range(10..=2000));
                    if ui.button("💾 保存并应用规则").clicked() {
                        let mut d = self.smart_draft.clone();
                        if d.id.is_empty() {
                            d.id = format!("smart_{}", subs::now_ts());
                        }
                        d.include_tags = self
                            .smart_tags_input
                            .split(',')
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                        d.exclude_tags = self
                            .smart_ex_tags_input
                            .split(',')
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                        if let Some(ex) = self.smart_store.rules.iter_mut().find(|r| r.id == d.id) {
                            *ex = d.clone();
                        } else {
                            self.smart_store.rules.push(d.clone());
                        }
                        self.smart_store.save();
                        self.run_smart_rule(&d.id);
                        self.toast(format!(
                            "规则「{}」已保存，命中 {} 部影片",
                            d.name,
                            self.smart_results.len()
                        ));
                    }
                    if ui.button("删除当前规则").clicked() && !self.active_smart_rule_id.is_empty()
                    {
                        let cur = self.active_smart_rule_id.clone();
                        self.smart_store.rules.retain(|r| r.id != cur);
                        self.smart_store.save();
                        self.active_smart_rule_id.clear();
                        self.open_smart_lib();
                    }
                });
            });
        ui.add_space(6.0);
        ui.label(format!("命中 {} 部影片", self.smart_results.len()));
        let items = self.smart_results.clone();
        self.draw_movie_grid(ui, &items, actions);
    }

    fn draw_onboarding(&mut self, ctx: &Context) {
        let p = c_pal();
        let mut step = self.onboarding_step.min(2);
        // 全屏遮罩：拦截鼠标点击防止穿透到下层卡片/按钮
        egui::Area::new(Id::new("onboarding_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(egui::pos2(0.0, 0.0))
            .interactable(true)
            .show(ctx, |ui| {
                ui.set_min_size(ctx.screen_rect().size());
                let (r, _) = ui.allocate_exact_size(ctx.screen_rect().size(), Sense::click());
                ui.painter().rect_filled(
                    r,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(0, 0, 0, 165),
                );
            });

        let mut finish = false;
        let mut skip = false;
        egui::Window::new("onboarding_wizard")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .default_width(680.0)
            .anchor(Align2::CENTER_CENTER, Vec2::new(0.0, 0.0))
            .frame(Frame::new().fill(p.card).stroke(Stroke::new(1.0_f32, p.border_light)).corner_radius(Rounding::same(16)).inner_margin(Margin::symmetric(30, 24)))
            .show(ctx, |ui| {
                ui.set_min_width(620.0);
                ui.set_min_height(380.0);
                ui.set_max_width(620.0);
                // 顶部步骤指示
                ui.horizontal(|ui| {
                    ui.label(RichText::new("欢迎使用 JavDB Desktop").font(crate::theme::bold_font(20.0)).color(p.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let txt = format!("{}/3", step + 1);
                        ui.label(RichText::new(txt).size(12.5).color(p.text_dim));
                        for i in (0..3).rev() {
                            let col = if i <= step { p.accent } else { p.border_light };
                            let (r, _) = ui.allocate_exact_size(Vec2::new(10.0, 10.0), Sense::hover());
                            ui.painter().circle_filled(r.center(), 4.5, col);
                            ui.add_space(6.0);
                        }
                    });
                });
                ui.add_space(14.0);
                ui.separator();
                ui.add_space(12.0);

                match step {
                    0 => {
                        ui.label(RichText::new("第 1 步 · 配置网络线路").font(crate::theme::bold_font(16.5)).color(p.accent_text));
                        ui.add_space(8.0);
                        ui.label(RichText::new("JavDB 在某些网络环境下需要代理访问。你可以直接连接试试，或填入本机代理客户端地址（推荐）。").size(13.0).color(p.text_dim));
                        ui.add_space(12.0);
                        ui.label(RichText::new("代理服务器地址（留空为直连）：").size(13.0).color(p.text));
                        ui.add(
                            TextEdit::singleline(&mut self.settings_draft.proxy)
                                .desired_width(ui.available_width())
                                .hint_text("例如 http://127.0.0.1:7890 或 socks5://127.0.0.1:10808"),
                        );
                        ui.horizontal_wrapped(|ui| {
                            for (label, val) in [
                                ("Clash 常见 7890", "http://127.0.0.1:7890"),
                                ("Clash Verge 7897", "http://127.0.0.1:7897"),
                                ("v2rayN 10809", "http://127.0.0.1:10809"),
                                ("清空直连", ""),
                            ] {
                                if ui_kit::chip(ui, label, self.settings_draft.proxy == val).clicked() {
                                    self.settings_draft.proxy = val.to_string();
                                }
                            }
                        });
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            if ui_kit::draw_action_button(ui, Some(Icon::Globe), "测试当前线路连通性", ui_kit::BtnKind::Secondary, !self.network_testing).clicked() {
                                self.network_testing = true;
                                self.network_test_result = None;
                                let _ = self.cmd_tx.send(WorkerCmd::TestNetwork {
                                    base_url: self.settings_draft.base_url.trim_end_matches('/').to_string(),
                                    proxy: self.settings_draft.proxy.clone(),
                                    tunnel: self.settings_draft.tunnel.clone(),
                                    cookie: self.cookie_draft.clone(),
                                });
                            }
                            if self.network_testing { ui.spinner(); }
                        });
                        if let Some(res) = &self.network_test_result {
                            ui.add_space(6.0);
                            Frame::new().fill(p.bg_chrome).stroke(Stroke::new(1.0_f32, p.border)).corner_radius(Rounding::same(8)).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(RichText::new(res).size(12.0).color(p.text));
                            });
                        }
                    }
                    1 => {
                        ui.label(RichText::new("第 2 步 · 登录态 Cookie（可跳过）").font(crate::theme::bold_font(16.5)).color(p.accent_text));
                        ui.add_space(8.0);
                        ui.label(RichText::new("浏览首页与排行榜无需登录；「搜索影片」「查看完整磁链」「云端想看/看过同步」需要你的 JavDB Cookie。稍后在设置里随时可配。").size(12.5).color(p.text_dim));
                        ui.add_space(10.0);
                        ui_kit::cookie_editor(ui, &mut self.cookie_draft, 4);
                        ui.horizontal_wrapped(|ui| {
                            if ui_kit::draw_action_button(ui, Some(Icon::Folder), "从浏览器导出的 Cookie JSON 文件导入…", ui_kit::BtnKind::Secondary, true).clicked() {
                                if let Some(path) = rfd::FileDialog::new().add_filter("Cookie JSON", &["json", "txt"]).pick_file() {
                                    match import_cookie_file(&path.to_string_lossy()) {
                                        Ok(ck) => { self.cookie_draft = ck; self.toast("Cookie 已读取到输入框"); }
                                        Err(e) => self.toast(format!("读取失败：{e}")),
                                    }
                                }
                            }
                        });
                    }
                    _ => {
                        ui.label(RichText::new("第 3 步 · 选择你喜欢的界面主题").font(crate::theme::bold_font(16.5)).color(p.accent_text));
                        ui.add_space(12.0);
                        ui.horizontal_wrapped(|ui| {
                            for (id, label, col) in crate::theme::theme_presets() {
                                let sel = self.settings_draft.appearance.theme == id;
                                Frame::new()
                                    .fill(if sel { p.accent_soft } else { p.bg_chrome })
                                    .stroke(Stroke::new(if sel { 1.5_f32 } else { 1.0_f32 }, if sel { p.accent } else { p.border }))
                                    .corner_radius(Rounding::same(10))
                                    .inner_margin(Margin::symmetric(14, 10))
                                    .show(ui, |ui| {
                                        let (r, _) = ui.allocate_exact_size(Vec2::new(130.0, 18.0), Sense::hover());
                                        ui.painter().circle_filled(egui::pos2(r.left() + 8.0, r.center().y), 6.0, col);
                                        ui.painter().text(egui::pos2(r.left() + 22.0, r.center().y), Align2::LEFT_CENTER, label, crate::theme::bold_font(13.0), p.text);
                                    });

                            }
                        });
                        // 用更可靠的按钮组选择主题
                        ui.horizontal_wrapped(|ui| {
                            for (id, label, _) in crate::theme::theme_presets() {
                                if ui_kit::chip(ui, label, self.settings_draft.appearance.theme == id).clicked() {
                                    self.settings_draft.appearance.theme = id.to_string();
                                }
                            }
                        });
                        ui.add_space(12.0);
                        ui.label(RichText::new("提示：App 端专属增强功能（演员库等）会自动在后台匿名登记本机专属设备身份，无需任何额外配置。").size(12.0).color(p.text_dim));
                    }
                }

                ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui_kit::draw_action_button(ui, Some(Icon::X), "跳过引导（之后可在设置中配置）", ui_kit::BtnKind::Ghost, true).clicked() {
                            skip = true;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if step == 2 {
                                if ui_kit::draw_action_button(ui, Some(Icon::Check), "完成并开始使用", ui_kit::BtnKind::Primary, true).clicked() {
                                    finish = true;
                                }
                            } else if ui_kit::draw_action_button(ui, Some(Icon::ArrowRight), "下一步", ui_kit::BtnKind::Primary, true).clicked() {
                                step += 1;
                            }
                            if step > 0 && ui_kit::draw_action_button(ui, Some(Icon::ArrowLeft), "上一步", ui_kit::BtnKind::Secondary, true).clicked() {
                                step -= 1;
                            }
                        });
                    });
                });
            });

        self.onboarding_step = step;
        if finish || skip {
            let saved = crate::config::save_with_secrets(&mut self.cfg, &["cookie"], |cfg| {
                cfg.proxy = self.settings_draft.proxy.trim().to_string();
                cfg.appearance.theme = self.settings_draft.appearance.theme.clone();
                if !skip && !self.cookie_draft.trim().is_empty() {
                    cfg.set_cookie_plain(&self.cookie_draft)?;
                }
                cfg.onboarding_done = true;
                Ok(())
            });
            if let Err(e) = saved {
                self.toast(format!("无法保存初始设置：{e}"));
                return;
            }
            self.images.manual_proxy = self.cfg.proxy.clone();
            crate::theme::apply_appearance(
                &self.ctx,
                &self.cfg.appearance.theme,
                self.cfg.appearance.font_scale,
            );
            self.reset_settings_drafts();
            self.onboarding_done_flag = true;
            self.force_show_onboarding = false;
            self.onboarding_step = 0;
            self.toast(if skip {
                "已进入客户端（可在左侧「设置」随时配置 Cookie 与网络）"
            } else {
                "初始设置已完成，开始探索吧！"
            });
            self.fetch_list(PageTarget::Home { page: 1 }, true);
        }
    }

    fn draw_toasts(&mut self, ctx: &Context) {
        if self.toasts.is_empty() {
            return;
        }
        self.toasts.retain(|(_, t)| t.elapsed() < TOAST_TTL);
        if self.toasts.is_empty() {
            return;
        }
        let p = c_pal();
        egui::Area::new(Id::new("toasts"))
            .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-24.0, -42.0))
            .order(egui::Order::Tooltip)
            .interactable(false)
            .show(ctx, |ui| {
                ui.set_max_width(380.0);
                for (msg, _) in self
                    .toasts
                    .iter()
                    .rev()
                    .take(4)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                {
                    Frame::new()
                        .fill(p.card_hover)
                        .stroke(Stroke::new(1.0_f32, ui_kit::rgba_alpha(p.accent, 120)))
                        .corner_radius(Rounding::same(12))
                        .shadow(egui::epaint::Shadow {
                            offset: [0, 6],
                            blur: 20,
                            spread: 0,
                            color: Color32::from_rgba_unmultiplied(0, 0, 0, 90),
                        })
                        .inner_margin(Margin::symmetric(14, 10))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui_kit::icon_widget(ui, Icon::Info, 17.0, p.accent_text);
                                ui.add(
                                    egui::Label::new(RichText::new(msg).size(13.0).color(p.text))
                                        .wrap(),
                                );
                            });
                        });
                    ui.add_space(8.0);
                }
            });
        ctx.request_repaint_after(Duration::from_millis(500));
    }

    fn run_actions(&mut self, actions: Vec<UiAction>) {
        for action in actions {
            match action {
                UiAction::OpenDetail(url, movie) => self.open_detail_url(url, movie),
                UiAction::OpenLocalFile(path) => {
                    // 走外部播放器（mpv/VLC/PotPlayer，找不到则回退系统默认播放器）并记录观看进度
                    let ref_url = self
                        .index
                        .as_ref()
                        .and_then(|i| {
                            std::path::Path::new(&path)
                                .file_name()
                                .and_then(|n| {
                                    crate::scraper_lib::extract_code_from_name(&n.to_string_lossy())
                                })
                                .and_then(|code| i.find_movie_by_code(&code))
                                .map(|m| m.path)
                        })
                        .unwrap_or_default();
                    let _ = self.cmd_tx.send(WorkerCmd::PlayExternal {
                        target: path.clone(),
                        code: crate::scraper_lib::extract_code_from_name(&path)
                            .unwrap_or_else(|| "本地文件".into()),
                        referer: ref_url,
                        player_cfg: self.cfg.player_ext.clone(),
                    });
                    self.toast("正在启动播放器播放本地文件（退出后自动记录观看进度）");
                }
                UiAction::Back => self.go_back(),
                UiAction::SearchSubmit => self.submit_search(),
                UiAction::ToggleFav(m) => {
                    let added = self.library.toggle_favorite(m);
                    self.toast(if added {
                        "已加入本地收藏 ★"
                    } else {
                        "已取消收藏"
                    });
                }
                UiAction::Copy(text, tip) => self.copy_text(text, &tip),
                UiAction::OpenExternal(url) => {
                    if let Err(e) = open::that(&url) {
                        self.toast(format!("打开外部链接失败：{e}"));
                    }
                }
                UiAction::ExportMagnetsTxt(urls) => self.export_urls(urls),
                UiAction::CheckSession => {
                    self.session_checking = true;
                    let _ = self.cmd_tx.send(WorkerCmd::CheckSession {
                        request_id: self.requests.session.advance(),
                        base_url: self.cfg.base_url.clone(),
                        cookie: self.cfg.cookie_plain(),
                        proxy: self.cfg.proxy.clone(),
                        tunnel: self.cfg.tunnel.clone(),
                    });
                }
                UiAction::SaveSettings => {
                    if self.settings_draft.base_url.trim().is_empty() {
                        self.settings_draft.base_url = "https://javdb.com".into();
                    }
                    self.settings_draft.base_url = self
                        .settings_draft
                        .base_url
                        .trim_end_matches('/')
                        .to_string();
                    let mut next = self.settings_draft.clone();
                    let web_changed = next.base_url != self.cfg.base_url
                        || crate::config::normalize_cookie_input(&self.cookie_draft)
                            != self.cfg.cookie_plain();
                    let download_changed = next.download.client != self.cfg.download.client
                        || next.download.qb_url != self.cfg.download.qb_url
                        || next.download.aria2_url != self.cfg.download.aria2_url
                        || next.download.qb_category != self.cfg.download.qb_category;
                    next.webdav.auto_sync_minutes = next.webdav.auto_sync_minutes.min(1440);
                    next.webdav.keep_snapshots = next.webdav.keep_snapshots.clamp(1, 200);
                    let saved = crate::config::save_with_secrets(
                        &mut next,
                        &["cookie", "offline_115_cookie", "webdav_password"],
                        |cfg| {
                            if self.qb_password_draft != self.cfg.download.qb_password() {
                                cfg.download.set_qb_password(&self.qb_password_draft)?;
                            }
                            if self.aria2_token_draft != self.cfg.download.aria2_token() {
                                cfg.download.set_aria2_token(&self.aria2_token_draft)?;
                            }
                            if self.cookie_draft != self.cfg.cookie_plain() {
                                cfg.set_cookie_plain(&self.cookie_draft)?;
                            }
                            if self.offline_115_cookie_draft != self.cfg.offline_115_cookie() {
                                cfg.set_offline_115_cookie(&self.offline_115_cookie_draft)?;
                            }
                            if self.webdav_password_draft != self.cfg.webdav.password() {
                                cfg.webdav.set_password(&self.webdav_password_draft)?;
                            }
                            Ok(())
                        },
                    );
                    if let Err(e) = saved {
                        self.toast(format!("保存配置失败：{e}"));
                        continue;
                    }
                    self.cfg = next;
                    if web_changed {
                        self.reset_web_session();
                    }
                    if download_changed {
                        self.download_last_list.clear();
                        self.pending_delete = None;
                    }
                    self.columns = self.cfg.columns;
                    crate::theme::apply_appearance(
                        &self.ctx,
                        &self.cfg.appearance.theme,
                        self.cfg.appearance.font_scale,
                    );
                    if self.cfg.clipboard.watch_clipboard && self.clipboard.is_none() {
                        self.clipboard = arboard::Clipboard::new().ok();
                    } else if !self.cfg.clipboard.watch_clipboard {
                        self.clipboard = None;
                        self.clipboard_status = "剪贴板监听未开启".into();
                    }
                    self.images.set_cache_dir(self.cfg.effective_image_dir());
                    self.images.tunnel_cfg = self.cfg.tunnel.clone();
                    self.images
                        .set_watermark_free(self.cfg.watermark_free_images);
                    self.images.manual_proxy = self.cfg.proxy.clone();
                    self.toast("设置已保存并生效");
                    if self.cfg.tunnel.enabled {
                        let _ = self.cmd_tx.send(WorkerCmd::EnsureTunnel {
                            tunnel: self.cfg.tunnel.clone(),
                        });
                    } else {
                        let _ = self.cmd_tx.send(WorkerCmd::StopTunnel {
                            tunnel: self.cfg.tunnel.clone(),
                        });
                    }
                    self.reset_settings_drafts();
                }
                UiAction::OpenPreview(idx) => {
                    self.close_preview();
                    self.preview_modal = Some(idx);
                }
                UiAction::OpenCoverPreview => {
                    self.close_preview();
                    if let Some(d) = &self.detail {
                        self.lightbox_url = Some(d.cover_url.clone());
                    }
                }
                UiAction::OpenTagFilter(url) => {
                    self.navigate(
                        PageTarget::Url {
                            title: "相关作品".to_string(),
                            href: url,
                        },
                        true,
                    );
                }
            }
        }
    }

    fn export_urls(&mut self, urls: Vec<String>) {
        if urls.is_empty() {
            self.toast("没有可导出的磁力");
            return;
        }
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name("javdb_magnets.txt")
            .save_file()
        {
            if let Err(e) = std::fs::write(&path, urls.join("\r\n")) {
                self.toast(format!("导出失败：{e}"));
            } else {
                self.toast(format!("已导出 {} 条磁力到 {}", urls.len(), path.display()));
            }
        }
    }
}

impl eframe::App for JavDbApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.update_frame(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.quit_requested = true;
        self.tray = None;
        let _ = self.cmd_tx.send(WorkerCmd::StopTunnel {
            tunnel: self.cfg.tunnel.clone(),
        });
        crate::tunnel::kill_all_spawned();
    }
}

impl Drop for JavDbApp {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(WorkerCmd::StopTunnel {
            tunnel: self.cfg.tunnel.clone(),
        });
        crate::tunnel::kill_all_spawned();
    }
}

pub(crate) fn target_with_page(target: &PageTarget, page: u32) -> Option<PageTarget> {
    if let PageTarget::Search {
        query,
        kind,
        filter,
        sort,
        ..
    } = target
    {
        Some(PageTarget::Search {
            query: query.clone(),
            kind: kind.clone(),
            filter: filter.clone(),
            sort: sort.clone(),
            page,
        })
    } else {
        None
    }
}

const TOAST_TTL: Duration = Duration::from_millis(4500);

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i >= max_chars {
            out.push('…');
            return out;
        }
        out.push(ch);
    }
    out
}

/// WebDAV 后台任务完成消息（由子线程回传 UI 主线程消费）。
/// SSH / 加密备份后台任务消息（在子线程执行 ssh/scp 与 Argon2id 加密，避免阻塞 UI 主线程）。
pub(in crate::ui) enum MiscUiMsg {
    BackupDone(Result<String, String>),
    SshListDone(Result<Vec<String>, String>),
    RestoreReady(Result<(String, crate::cloud_backup::BackupBundle), String>),
    DeviceReregisterDone(Result<String, String>),
}

#[derive(Clone, Debug)]
pub(in crate::ui) enum BackupTaskKind {
    LocalOnly,
    LocalRestore(std::path::PathBuf),
    SshUpload {
        target: String,
        remote_dir: String,
    },
    SshList {
        target: String,
        remote_dir: String,
    },
    SshDownload {
        target: String,
        remote_dir: String,
        filename: String,
    },
}

pub(in crate::ui) enum WebDavUiMsg {
    Tested(Result<String, String>),
    Uploaded {
        res: Result<(String, Vec<String>), String>,
        auto: bool,
    },
    Listed(Result<Vec<String>, String>),
    Downloaded(Result<(String, crate::cloud_backup::BackupBundle), String>),
    Deleted(Result<String, String>),
}

#[derive(Clone, Debug)]
pub(in crate::ui) enum WebDavActionKind {
    Test,
    Upload { auto: bool },
    List,
    Download(String),
    Delete(String),
}

fn fmt_bytes(n: u64) -> String {
    if n >= 1024 * 1024 * 1024 {
        format!("{:.2} GB", n as f64 / 1024.0 / 1024.0 / 1024.0)
    } else if n >= 1024 * 1024 {
        format!("{:.1} MB", n as f64 / 1024.0 / 1024.0)
    } else if n >= 1024 {
        format!("{:.0} KB", n as f64 / 1024.0)
    } else {
        format!("{n} B")
    }
}

fn fmt_size_mb(mb: f64) -> String {
    if mb >= 1024.0 {
        format!("{:.2} GB", mb / 1024.0)
    } else if mb > 0.0 {
        format!("{mb:.0} MB")
    } else {
        "-".to_string()
    }
}

fn is_video_ext(p: &std::path::Path) -> bool {
    matches!(
        p.extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .as_deref(),
        Some("mp4" | "mkv" | "avi" | "mov" | "wmv" | "ts" | "m4v" | "flv" | "webm")
    )
}

fn current_year_local() -> i32 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    crate::autodl::local_ymd(secs).0
}

/// 将 Unix 时间戳格式化为系统本地时区（含夏令时）`MM-DD HH:MM`。
fn fmt_ts(ts: u64) -> String {
    let (_, m, d) = crate::autodl::local_ymd(ts as i64);
    let (hh, mm, _) = crate::autodl::local_hms(ts as i64);
    format!("{m:02}-{d:02} {hh:02}:{mm:02}")
}

fn chrono_like_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (hh, mm, ss) = crate::autodl::local_hms(secs);
    format!("{hh:02}:{mm:02}:{ss:02}")
}

#[allow(dead_code)]
fn stat_chip(ui: &mut Ui, label: &str, value: usize, color: Color32) {
    Frame::new()
        .fill(c_card())
        .corner_radius(Rounding::same(6))
        .inner_margin(Margin::symmetric(10, 5))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(value.to_string())
                        .strong()
                        .size(15.0)
                        .color(color),
                );
                ui.label(RichText::new(label).size(11.5).color(c_text_dim()));
            });
        });
}

/// 离线演示模式下用纯 Rust 绘制带几何纹理的占位封面纹理。
fn make_demo_cover(ctx: &Context, label: &str, seed_str: &str, w: u32, h: u32) -> TextureHandle {
    let seed = seed_str
        .bytes()
        .fold(2166136261u32, |a, b| (a ^ b as u32).wrapping_mul(16777619));
    let r0 = (seed & 0xFF) as u8;
    let g0 = ((seed >> 8) & 0xFF) as u8;
    let b0 = ((seed >> 16) & 0xFF) as u8;
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let t = y as f32 / h as f32;
            let wave = (((x as f32 * 0.018) + (y as f32 * 0.012)).sin() * 18.0) as i32;
            let r = ((r0 as i32 / 2) + 55 + (t * 55.0) as i32 + wave).clamp(0, 255) as u8;
            let g = ((g0 as i32 / 2) + 38 + (t * 45.0) as i32 + wave).clamp(0, 255) as u8;
            let b = ((b0 as i32 / 2) + 50 + (t * 65.0) as i32 - wave).clamp(0, 255) as u8;
            // 底部暗色条用于模拟文字区域
            if y > h - 62 {
                pixels.extend_from_slice(&[18, 20, 28, 235]);
            } else {
                pixels.extend_from_slice(&[r, g, b, 255]);
            }
        }
    }
    let ci = egui::ColorImage {
        size: [w as usize, h as usize],
        pixels: pixels
            .chunks_exact(4)
            .map(|p| Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]))
            .collect(),
    };
    let _ = label;
    ctx.load_texture(
        format!("demo-{seed_str}-{w}x{h}"),
        ci,
        egui::TextureOptions::LINEAR,
    )
}

fn draw_app_logo(ui: &mut Ui, center: egui::Pos2, size: f32) {
    let p = c_pal();
    let rect = egui::Rect::from_center_size(center, Vec2::splat(size));
    ui.painter()
        .rect_filled(rect, Rounding::same((size * 0.28) as u8), p.accent);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        "J",
        crate::theme::bold_font(size * 0.62),
        p.on_accent,
    );
}

#[cfg(test)]
mod navigation_tests {
    use super::{BrowseTab, PageTarget};

    #[test]
    fn browse_history_is_bounded_and_local_to_each_tab() {
        let mut first = BrowseTab::home();
        let other = BrowseTab::home();
        first.remember(&PageTarget::Home { page: 1 });
        assert!(first.history.is_empty());
        for page in 2..=65 {
            let next = PageTarget::Home { page };
            first.remember(&next);
            first.target = next;
        }
        assert_eq!(first.history.len(), 60);
        assert_eq!(first.history.pop(), Some(PageTarget::Home { page: 64 }));
        assert_eq!(first.history[0], PageTarget::Home { page: 5 });
        assert!(other.history.is_empty());
    }

    #[test]
    fn compact_search_labels_keep_the_query_and_its_number() {
        let mut tab = BrowseTab::home();
        for (query, number) in [
            ("测试新标签页编号-11", Some("11")),
            ("ABC-001", Some("001")),
            ("测试", None),
        ] {
            tab.target = PageTarget::Search {
                query: query.into(),
                kind: "all".into(),
                filter: "all".into(),
                page: 1,
                sort: "0".into(),
            };
            assert_eq!(tab.label(), query);
            assert_eq!(tab.number_suffix(), number);
        }
    }
}

#[cfg(test)]
mod palette_and_args_tests {
    use super::{JavDbApp, PALETTE_COMMANDS};

    #[test]
    fn all_24_palette_commands_have_builtin_handler() {
        assert_eq!(PALETTE_COMMANDS.len(), 24);
        for (title, _, _) in PALETTE_COMMANDS {
            assert!(
                JavDbApp::is_palette_builtin_command(title),
                "命令面板指令「{title}」缺少内置分发，会落入关键词搜索"
            );
        }
        assert!(!JavDbApp::is_palette_builtin_command("ABP-123 随机关键词"));
    }

    #[test]
    fn g10_empty_page_fallback_preserves_search_params_and_sets_previous_page() {
        use super::PageTarget;
        let cur = PageTarget::Search {
            query: "测试关键词".into(),
            kind: "cnsub".into(),
            filter: "all".into(),
            sort: "0".into(),
            page: 3,
        };
        let back = super::target_with_page(&cur, 2).unwrap();
        assert_eq!(
            back,
            PageTarget::Search {
                query: "测试关键词".into(),
                kind: "cnsub".into(),
                filter: "all".into(),
                sort: "0".into(),
                page: 2,
            }
        );
        assert!(super::target_with_page(&PageTarget::Home { page: 1 }, 2).is_none());
    }
}
