//! 订阅自动下载策略（纯函数，便于单测）：
//! - 每个订阅可单独开启「自动下载」及过滤条件（仅含磁链 / 仅中字 / 仅 4K / 最低质量分 / 体积区间）
//! - 全局安全阀：每日上限、免打扰时段、跳过已下载/已发送过的影片
//! - 候选磁链来自影片详情页磁力列表：按质量评分选最高一条（可用「最低质量分」过滤）

use crate::config::AutoDownloadConfig;
use crate::model::MagnetItem;
use crate::quality::{self, MagnetView};
use crate::sqlite_index::LocalIndex;
use crate::subs::Subscription;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AutoDownloadLogItem {
    pub ts: i64,
    pub sub_label: String,
    pub code: String,
    pub movie_id: String,
    pub status: String, // "sent" | "skipped" | "error"
    pub detail: String,
}

/// 判断当前是否处于免打扰时段（支持跨午夜，如 23:30–07:00）。
pub fn in_quiet_hours(now_hhmm: (u32, u32), start: &str, end: &str) -> bool {
    let parse = |s: &str| -> Option<(u32, u32)> {
        let mut parts = s.trim().split(':');
        let h: u32 = parts.next()?.parse().ok()?;
        let m: u32 = parts.next().unwrap_or("0").parse().ok()?;
        if h >= 24 || m >= 60 {
            None
        } else {
            Some((h, m))
        }
    };
    let (Some((sh, sm)), Some((eh, em))) = (parse(start), parse(end)) else {
        return false;
    };
    let now = now_hhmm.0 * 60 + now_hhmm.1;
    let s = sh * 60 + sm;
    let e = eh * 60 + em;
    if s == e {
        return false;
    }
    if s < e {
        now >= s && now < e
    } else {
        now >= s || now < e
    }
}

const FILETIME_UNIX_EPOCH_OFFSET_SECS: i128 = 11_644_473_600;
const FILETIME_TICKS_PER_SEC: i128 = 10_000_000;

/// Win32 调用失败时的纯 UTC 历法回退（非 Windows 平台也使用该回退）。
fn utc_ymd_hms(now_ts: i64) -> (i32, u32, u32, u32, u32, u32) {
    let days = now_ts.div_euclid(86_400);
    let secs_of_day = now_ts.rem_euclid(86_400);
    // Howard Hinnant 的 civil_from_days 算法（days 自 1970-01-01 起算）。
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    let hour = (secs_of_day / 3_600) as u32;
    let minute = ((secs_of_day % 3_600) / 60) as u32;
    let second = (secs_of_day % 60) as u32;
    (year as i32, m as u32, d as u32, hour, minute, second)
}

#[cfg(windows)]
mod win_local_time {
    use super::{FILETIME_TICKS_PER_SEC, FILETIME_UNIX_EPOCH_OFFSET_SECS};

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct FileTime {
        pub dw_low: u32,
        pub dw_high: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct SystemTime {
        pub w_year: u16,
        pub w_month: u16,
        pub w_day_of_week: u16,
        pub w_day: u16,
        pub w_hour: u16,
        pub w_minute: u16,
        pub w_second: u16,
        pub w_milliseconds: u16,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn FileTimeToLocalFileTime(
            lpFileTime: *const FileTime,
            lpLocalFileTime: *mut FileTime,
        ) -> i32;
        fn LocalFileTimeToFileTime(
            lpLocalFileTime: *const FileTime,
            lpFileTime: *mut FileTime,
        ) -> i32;
        fn FileTimeToSystemTime(lpFileTime: *const FileTime, lpSystemTime: *mut SystemTime) -> i32;
        fn SystemTimeToFileTime(lpSystemTime: *const SystemTime, lpFileTime: *mut FileTime) -> i32;
    }

    pub fn unix_to_filetime(ts: i64) -> Option<FileTime> {
        let ticks = (i128::from(ts) + FILETIME_UNIX_EPOCH_OFFSET_SECS)
            .checked_mul(FILETIME_TICKS_PER_SEC)?;
        if !(0..=i128::from(u64::MAX)).contains(&ticks) {
            return None;
        }
        let bits = ticks as u64;
        Some(FileTime {
            dw_low: bits as u32,
            dw_high: (bits >> 32) as u32,
        })
    }

    pub fn filetime_to_unix(ft: FileTime) -> Option<i64> {
        let bits = (u64::from(ft.dw_high) << 32) | u64::from(ft.dw_low);
        let secs = i128::from(bits) / FILETIME_TICKS_PER_SEC - FILETIME_UNIX_EPOCH_OFFSET_SECS;
        i64::try_from(secs).ok()
    }

    pub fn local_systemtime(unix_ts: i64) -> Option<SystemTime> {
        let utc_ft = unix_to_filetime(unix_ts)?;
        let mut local_ft = FileTime::default();
        if unsafe { FileTimeToLocalFileTime(&utc_ft, &mut local_ft) } == 0 {
            return None;
        }
        let mut st = SystemTime::default();
        if unsafe { FileTimeToSystemTime(&local_ft, &mut st) } == 0 {
            return None;
        }
        Some(st)
    }

    pub fn local_midnight_to_unix(st: SystemTime) -> Option<i64> {
        let local_midnight = SystemTime {
            w_year: st.w_year,
            w_month: st.w_month,
            w_day_of_week: 0,
            w_day: st.w_day,
            w_hour: 0,
            w_minute: 0,
            w_second: 0,
            w_milliseconds: 0,
        };
        let mut local_ft = FileTime::default();
        if unsafe { SystemTimeToFileTime(&local_midnight, &mut local_ft) } == 0 {
            return None;
        }
        let mut utc_ft = FileTime::default();
        if unsafe { LocalFileTimeToFileTime(&local_ft, &mut utc_ft) } == 0 {
            return None;
        }
        filetime_to_unix(utc_ft)
    }
}

/// 给定 Unix 秒所在本地日期的零点（UTC Unix 秒），使用系统真实时区（含夏令时）。
pub fn start_of_today_local(now_ts: i64) -> i64 {
    #[cfg(windows)]
    if let Some(st) = win_local_time::local_systemtime(now_ts) {
        if let Some(ts) = win_local_time::local_midnight_to_unix(st) {
            return ts;
        }
    }
    let (year, month, day, _, _, _) = utc_ymd_hms(now_ts);
    let days = days_from_civil(year, month, day);
    days * 86_400
}

pub fn local_hhmm(now_ts: i64) -> (u32, u32) {
    let (h, m, _) = local_hms(now_ts);
    (h, m)
}

pub fn local_ymd(now_ts: i64) -> (i32, u32, u32) {
    #[cfg(windows)]
    if let Some(st) = win_local_time::local_systemtime(now_ts) {
        return (
            i32::from(st.w_year),
            u32::from(st.w_month),
            u32::from(st.w_day),
        );
    }
    let (y, m, d, _, _, _) = utc_ymd_hms(now_ts);
    (y, m, d)
}

pub fn local_hms(now_ts: i64) -> (u32, u32, u32) {
    #[cfg(windows)]
    if let Some(st) = win_local_time::local_systemtime(now_ts) {
        return (
            u32::from(st.w_hour),
            u32::from(st.w_minute),
            u32::from(st.w_second),
        );
    }
    let (_, _, _, h, m, s) = utc_ymd_hms(now_ts);
    (h, m, s)
}

pub fn local_date_compact(now_ts: i64) -> String {
    let (y, m, d) = local_ymd(now_ts);
    format!("{y:04}{m:02}{d:02}")
}

/// civil_from_days 的逆运算：公历年月日转 1970-01-01 起的天数。
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - if month <= 2 { 1 } else { 0 };
    let m = i64::from(month);
    let d = i64::from(day);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// 判断影片是否满足该订阅的过滤条件（只看卡片字段，不抓详情页）。
pub fn card_passes(sub: &Subscription, m: &crate::model::MovieSummary) -> Result<(), String> {
    if m.id.is_empty() {
        return Err("缺少影片 id".into());
    }
    if sub.auto_dl_only_magnet && !m.has_magnet {
        return Err("卡片未标含磁链".into());
    }
    if sub.auto_dl_only_cn {
        let tag_cn = m
            .tags
            .iter()
            .any(|t| t.contains("中字") || t.contains("字幕"));
        let title_cn = m.title.contains("中字") || m.origin_title.contains("中字");
        if !(tag_cn || title_cn) {
            return Err("不含中字标签".into());
        }
    }
    Ok(())
}

/// 从详情页磁力列表中选出最适合该订阅的一条磁链。
/// 兼容旧调用：不启用全局黑名单/白名单（内部转调 `choose_best_magnet_filtered`）。
pub fn choose_best_magnet(
    sub: &Subscription,
    magnets: &[MagnetItem],
) -> Result<(MagnetItem, quality::Quality), String> {
    choose_best_magnet_filtered(sub, magnets, None)
}

/// 判断磁链是否被全局过滤规则（排除 LTX / 黑名单 / 白名单）拦截。返回 None 表示通过，Some(原因) 表示被过滤。
pub fn magnet_blocked_reason(
    m: &MagnetItem,
    cfg: &crate::config::AutoDownloadConfig,
) -> Option<String> {
    let hay = format!("{} {}", m.name, m.tags.join(" ")).to_lowercase();
    if cfg.exclude_ltx
        && (hay.contains("ltx")
            || hay.contains("无水印")
            || hay.contains("无碼破解")
            || hay.contains("破解"))
    {
        return Some("命中 LTX/破解排除规则".into());
    }
    for kw in cfg
        .blacklist_keywords
        .split(|c: char| c == ',' || c == '，' || c == ' ' || c == '\n')
    {
        let k = kw.trim().to_lowercase();
        if !k.is_empty() && hay.contains(&k) {
            return Some(format!("命中黑名单关键字「{kw}」"));
        }
    }
    let whitelist: Vec<&str> = cfg
        .whitelist_keywords
        .split(|c: char| c == ',' || c == '，' || c == ' ' || c == '\n')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if !whitelist.is_empty() {
        let ok = whitelist.iter().any(|w| hay.contains(&w.to_lowercase()));
        if !ok {
            return Some(format!("未命中白名单关键字（{}）", whitelist.join(" / ")));
        }
    }
    None
}

pub fn choose_best_magnet_filtered(
    sub: &Subscription,
    magnets: &[MagnetItem],
    global: Option<&crate::config::AutoDownloadConfig>,
) -> Result<(MagnetItem, quality::Quality), String> {
    if magnets.is_empty() {
        return Err("详情页暂无磁链".into());
    }
    // 先按全局黑名单 / LTX / 白名单过滤；若全部命中黑名单则明确报错（标记 skipped 而非下载错误版本）
    let mut filtered: Vec<MagnetItem> = magnets.to_vec();
    if let Some(g) = global {
        let before = filtered.len();
        filtered.retain(|m| magnet_blocked_reason(m, g).is_none());
        if filtered.is_empty() && before > 0 {
            return Err(format!(
                "全部 {} 条磁链均被 LTX/黑名单/白名单规则排除",
                before
            ));
        }
    }
    let mut views: Vec<MagnetView> = quality::dedupe_magnets(magnets);
    // 4K 优先过滤
    if sub.auto_dl_only_4k {
        let keep_4k: Vec<MagnetView> = views
            .iter()
            .filter(|v| v.quality.resolution == "4K" || v.quality.resolution == "1080p")
            .cloned()
            .collect();
        if !keep_4k.is_empty() {
            views = keep_4k;
        }
    }
    views.retain(|v| {
        filtered.iter().any(|fm| fm.url == v.item.url) && v.quality.score >= sub.auto_dl_min_score
    });
    if views.is_empty() && !filtered.is_empty() && global.is_some() {
        return Err(format!(
            "过滤后的磁链均不满足最低质量分（{}）",
            sub.auto_dl_min_score
        ));
    }
    if sub.auto_dl_min_size_gb > 0.0 {
        let min_mb = (sub.auto_dl_min_size_gb * 1024.0) as f64;
        views.retain(|v| v.item.size_mb == 0.0 || v.item.size_mb >= min_mb);
    }
    if sub.auto_dl_max_size_gb > 0.0 {
        let max_mb = (sub.auto_dl_max_size_gb * 1024.0) as f64;
        views.retain(|v| v.item.size_mb == 0.0 || v.item.size_mb <= max_mb);
    }
    if views.is_empty() {
        return Err(format!(
            "没有满足质量/体积过滤的磁链（最低质量分 ≥ {}）",
            sub.auto_dl_min_score
        ));
    }
    views.sort_by(|a, b| {
        b.quality.score.cmp(&a.quality.score).then_with(|| {
            b.item
                .size_mb
                .partial_cmp(&a.item.size_mb)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });
    let best = views.into_iter().next().unwrap();
    Ok((best.item, best.quality))
}

/// 全局闸门：自动下载是否允许继续（总开关、下载器启用、每日上限、免打扰时段）。
pub fn global_gate(
    cfg: &AutoDownloadConfig,
    downloader_enabled: bool,
    index: &LocalIndex,
    now_ts: i64,
) -> Result<usize, String> {
    if !cfg.enabled {
        return Err("自动下载总开关未开启（设置 → 自动下载）".into());
    }
    if !downloader_enabled {
        return Err("尚未启用下载器".into());
    }
    if cfg.quiet_enabled && in_quiet_hours(local_hhmm(now_ts), &cfg.quiet_start, &cfg.quiet_end) {
        return Err(format!(
            "当前处于免打扰时段（{}–{}）",
            cfg.quiet_start, cfg.quiet_end
        ));
    }
    let day_start = start_of_today_local(now_ts);
    let today_count = index.auto_download_count_since(day_start);
    let limit = cfg.daily_limit.max(1) as usize;
    if today_count >= limit {
        return Err(format!("已达今日自动下载上限（{today_count}/{limit}）"));
    }
    Ok(limit - today_count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sub() -> Subscription {
        use crate::subs::SubKind;
        Subscription {
            id: "kw:test".into(),
            kind: SubKind::Keyword,
            label: "test".into(),
            href: "/search?q=test".into(),
            auto_dl_only_magnet: true,
            auto_dl_only_cn: true,
            auto_dl_min_score: 10,
            ..Default::default()
        }
    }

    #[test]
    fn quiet_hours_cross_midnight() {
        assert!(in_quiet_hours((23, 30), "23:00", "07:00"));
        assert!(in_quiet_hours((2, 0), "23:00", "07:00"));
        assert!(!in_quiet_hours((8, 0), "23:00", "07:00"));
        assert!(in_quiet_hours((13, 0), "12:00", "14:00"));
        assert!(!in_quiet_hours((11, 59), "12:00", "14:00"));
        assert!(!in_quiet_hours((12, 0), "bad", "14:00"));
    }

    #[test]
    fn card_and_magnet_filters() {
        let s = sub();
        let mut m = crate::model::MovieSummary {
            id: "1".into(),
            code: "A-1".into(),
            has_magnet: false,
            ..Default::default()
        };
        assert!(card_passes(&s, &m).is_err());
        m.has_magnet = true;
        m.tags = vec!["中字".into()];
        assert!(card_passes(&s, &m).is_ok());

        let mags = vec![
            MagnetItem {
                url: "magnet:?xt=urn:btih:1111111111111111111111111111111111111111".into(),
                name: "A-1 1080p 中字.mkv".into(),
                size_mb: 1500.0,
                tags: vec!["高清".into(), "中字".into()],
                ..Default::default()
            },
            MagnetItem {
                url: "magnet:?xt=urn:btih:2222222222222222222222222222222222222222".into(),
                name: "A-1.mp4".into(),
                size_mb: 100.0,
                ..Default::default()
            },
        ];
        let (chosen, q) = choose_best_magnet(&s, &mags).unwrap();
        assert!(chosen.name.contains("1080p"));
        assert!(q.score >= 10);

        let mut strict = s.clone();
        strict.auto_dl_min_score = 95;
        assert!(choose_best_magnet(&strict, &mags).is_err());
        strict.auto_dl_min_score = 10;
        strict.auto_dl_max_size_gb = 0.5;
        assert!(choose_best_magnet(&strict, &mags).is_err());
    }

    #[test]
    fn ltx_and_blacklist_filter() {
        let mut cfg = crate::config::AutoDownloadConfig::default();
        cfg.blacklist_keywords.clear();
        let ms = vec![
            MagnetItem {
                url: "magnet:?xt=urn:btih:1111111111111111111111111111111111111111".into(),
                name: "START-1-LTX 无码破解 4K.mkv".into(),
                size_mb: 9000.0,
                tags: vec!["高清".into()],
                ..Default::default()
            },
            MagnetItem {
                url: "magnet:?xt=urn:btih:2222222222222222222222222222222222222222".into(),
                name: "START-1 1080p.mkv".into(),
                size_mb: 1500.0,
                tags: vec![],
                ..Default::default()
            },
        ];
        let s2 = Subscription {
            auto_dl_min_score: 0,
            ..Default::default()
        };
        let (chosen, _) = choose_best_magnet_filtered(&s2, &ms, Some(&cfg)).unwrap();
        assert_eq!(chosen.name, "START-1 1080p.mkv", "LTX 破解高分磁链应被排除");
        cfg.blacklist_keywords = "1080p".into();
        assert!(
            choose_best_magnet_filtered(&s2, &ms, Some(&cfg)).is_err(),
            "黑名单命中后应报错跳过"
        );
        // 白名单只认特定后缀
        let mut cfg_w = crate::config::AutoDownloadConfig::default();
        cfg_w.whitelist_keywords = "OnlyFans".into();
        assert!(choose_best_magnet_filtered(&s2, &ms, Some(&cfg_w)).is_err());
    }

    #[test]
    fn global_gate_limits() {
        let idx = LocalIndex::open_in_memory().unwrap();
        let mut cfg = AutoDownloadConfig::default();
        let now = 1_800_000_000i64;
        assert!(global_gate(&cfg, true, &idx, now).is_err());
        cfg.enabled = true;
        cfg.daily_limit = 2;
        cfg.quiet_enabled = true;
        cfg.quiet_start = "00:00".into();
        cfg.quiet_end = "23:59".into();
        assert!(global_gate(&cfg, true, &idx, now).is_err());
        cfg.quiet_enabled = false;
        assert_eq!(global_gate(&cfg, true, &idx, now).unwrap(), 2);
        idx.record_auto_download_at("m1", "A-1", "s1", "s", "u", "sent", "ok", now)
            .unwrap();
        idx.record_auto_download_at("m2", "A-2", "s1", "s", "u", "sent", "ok", now)
            .unwrap();
        // 同一天内再查应返回 Err(已达今日上限)
        assert!(global_gate(&cfg, true, &idx, now + 3600).is_err());
        // 第二天恢复额度
        assert_eq!(global_gate(&cfg, true, &idx, now + 86400 * 2).unwrap(), 2);
    }

    #[cfg(windows)]
    mod local_timezone_tests {
        use super::*;

        #[repr(C)]
        #[derive(Clone, Copy, Default)]
        struct RawFileTime {
            low: u32,
            high: u32,
        }

        #[repr(C)]
        #[derive(Clone, Copy, Default)]
        struct RawSystemTime {
            year: u16,
            month: u16,
            day_of_week: u16,
            day: u16,
            hour: u16,
            minute: u16,
            second: u16,
            milliseconds: u16,
        }

        #[link(name = "kernel32")]
        extern "system" {
            fn FileTimeToLocalFileTime(src: *const RawFileTime, dst: *mut RawFileTime) -> i32;
            fn FileTimeToSystemTime(src: *const RawFileTime, dst: *mut RawSystemTime) -> i32;
            fn SystemTimeToFileTime(src: *const RawSystemTime, dst: *mut RawFileTime) -> i32;
            fn LocalFileTimeToFileTime(src: *const RawFileTime, dst: *mut RawFileTime) -> i32;
        }

        fn ft_from_unix(ts: i64) -> RawFileTime {
            let ticks = ((ts as i128 + 11_644_473_600) * 10_000_000) as u64;
            RawFileTime {
                low: ticks as u32,
                high: (ticks >> 32) as u32,
            }
        }

        fn ft_to_unix(ft: RawFileTime) -> i64 {
            let ticks = ((ft.high as u64) << 32) | ft.low as u64;
            (ticks as i128 / 10_000_000 - 11_644_473_600) as i64
        }

        fn independent_local(ts: i64) -> (RawSystemTime, i64) {
            let utc_ft = ft_from_unix(ts);
            let mut local_ft = RawFileTime::default();
            assert_ne!(
                unsafe { FileTimeToLocalFileTime(&utc_ft, &mut local_ft) },
                0
            );
            let mut st = RawSystemTime::default();
            assert_ne!(unsafe { FileTimeToSystemTime(&local_ft, &mut st) }, 0);
            let offset_secs = (ft_to_unix(local_ft) - ts).rem_euclid(86_400);
            (st, offset_secs)
        }

        #[test]
        fn epoch_hhmm_matches_system_utc_offset() {
            let (_, offset_secs) = independent_local(0);
            let expected_minutes_of_day = offset_secs / 60;
            let expected = (
                (expected_minutes_of_day / 60) as u32,
                (expected_minutes_of_day % 60) as u32,
            );
            assert_eq!(local_hhmm(0), expected);
        }

        #[test]
        fn public_local_functions_match_raw_win32_for_known_utc() {
            let known_utc = RawSystemTime {
                year: 2024,
                month: 7,
                day: 15,
                hour: 16,
                minute: 30,
                second: 45,
                ..Default::default()
            };
            let mut utc_ft = RawFileTime::default();
            assert_ne!(unsafe { SystemTimeToFileTime(&known_utc, &mut utc_ft) }, 0);
            let ts = ft_to_unix(utc_ft);

            for ts in [ts, 0, -1, 1_710_035_999, 1_710_036_001, 1_800_000_000] {
                let (st, _) = independent_local(ts);
                assert_eq!(
                    local_ymd(ts),
                    (i32::from(st.year), u32::from(st.month), u32::from(st.day))
                );
                assert_eq!(
                    local_hms(ts),
                    (
                        u32::from(st.hour),
                        u32::from(st.minute),
                        u32::from(st.second)
                    )
                );
                assert_eq!(local_hhmm(ts), (u32::from(st.hour), u32::from(st.minute)));
                assert_eq!(
                    local_date_compact(ts),
                    format!("{:04}{:02}{:02}", st.year, st.month, st.day)
                );

                // 独立用 SystemTimeToFileTime + LocalFileTimeToFileTime 计算本地零点对应的 UTC 秒
                let local_midnight = RawSystemTime {
                    year: st.year,
                    month: st.month,
                    day: st.day,
                    ..Default::default()
                };
                let mut local_ft = RawFileTime::default();
                assert_ne!(
                    unsafe { SystemTimeToFileTime(&local_midnight, &mut local_ft) },
                    0
                );
                let mut midnight_utc_ft = RawFileTime::default();
                assert_ne!(
                    unsafe { LocalFileTimeToFileTime(&local_ft, &mut midnight_utc_ft) },
                    0
                );
                let expected_midnight = ft_to_unix(midnight_utc_ft);
                assert_eq!(start_of_today_local(ts), expected_midnight);
                // 把求得的本地零点再转回本地时间，应为同一本地日期的 00:00:00
                let (midnight_local_st, _) = independent_local(expected_midnight);
                assert_eq!(
                    (
                        midnight_local_st.year,
                        midnight_local_st.month,
                        midnight_local_st.day
                    ),
                    (st.year, st.month, st.day)
                );
                assert_eq!(
                    (
                        midnight_local_st.hour,
                        midnight_local_st.minute,
                        midnight_local_st.second
                    ),
                    (0, 0, 0)
                );
            }
        }

        #[test]
        fn local_midnight_is_stable_and_adjacent_days_are_sane() {
            for base in [0i64, 1_700_000_000, 1_742_102_400, 1_800_000_000] {
                let midnight = start_of_today_local(base);
                assert_eq!(start_of_today_local(midnight), midnight);
                assert_eq!(start_of_today_local(midnight + 3_600), midnight);
                assert_eq!(start_of_today_local(midnight + 21 * 3_600), midnight);
                let next_midnight = start_of_today_local(midnight + 36 * 3_600);
                let diff = next_midnight - midnight;
                assert!(
                    (23 * 3_600..=25 * 3_600).contains(&diff),
                    "相邻本地日零点差异常：{diff} 秒"
                );
            }
        }
    }
}
