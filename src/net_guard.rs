//! 网络护栏：全局限速、HTTP 429 Retry-After 冷却退避、自动化任务暂停闸。
//!
//! 所有显式调用本模块的远端网页和 App API 共享请求间隔（默认 450ms）。
//! 图片下载单独限制并发，遇到 429 后也会暂停。

use std::sync::Mutex;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

struct RateState {
    last_req: Instant,
    cooldown_until: Option<Instant>,
    cooldown_reason: String,
    min_interval: Duration,
    total_requests: u64,
    total_429: u64,
}

static STATE: OnceLock<Mutex<RateState>> = OnceLock::new();

fn state() -> &'static Mutex<RateState> {
    STATE.get_or_init(|| {
        Mutex::new(RateState {
            last_req: Instant::now() - Duration::from_secs(10),
            cooldown_until: None,
            cooldown_reason: String::new(),
            min_interval: Duration::from_millis(450),
            total_requests: 0,
            total_429: 0,
        })
    })
}

fn is_remote(url: &str) -> bool {
    crate::http_safety::http_url(url).is_ok_and(|u| !crate::http_safety::is_loopback(&u))
}

pub fn is_image_cdn_host(url: &str) -> bool {
    let Ok(u) = crate::http_safety::http_url(url) else {
        return false;
    };
    let host = u.host_str().unwrap_or_default().trim_end_matches('.');
    ["mllsh.com", "spfcas.com", "jdbstatic.com"]
        .iter()
        .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")))
}

pub fn before_request(url: &str) -> Result<(), String> {
    if is_remote(url) {
        acquire(state())?;
    }
    Ok(())
}

/// 多个线程可能同时被唤醒，必须在同一临界区复查冷却、占用时间槽并计数。
fn acquire(state: &Mutex<RateState>) -> Result<Instant, String> {
    loop {
        let sleep_for = {
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            if let Some(left) = guard
                .cooldown_until
                .and_then(|u| u.checked_duration_since(now))
            {
                return Err(format!(
                    "{}，已暂停请求，剩余约 {} 秒",
                    guard.cooldown_reason,
                    left.as_secs().max(1)
                ));
            }
            let remaining = guard
                .min_interval
                .saturating_sub(now.saturating_duration_since(guard.last_req));
            if remaining.is_zero() {
                guard.last_req = now;
                guard.total_requests = guard.total_requests.saturating_add(1);
                return Ok(now);
            }
            remaining
        };
        std::thread::sleep(sleep_for);
    }
}

/// 解析秒数或 HTTP 日期。无效或已过期的日期采用默认冷却时间。
pub fn parse_retry_after(val: Option<&str>, default_secs: u64) -> u64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    retry_after_at(val, default_secs, now)
}

fn retry_after_at(val: Option<&str>, default_secs: u64, now: i64) -> u64 {
    let Some(s) = val.map(str::trim) else {
        return default_secs;
    };
    if let Ok(n) = s.parse::<u64>() {
        return n.clamp(5, 86400);
    }
    crate::domain_manager::parse_http_date_seconds(s)
        .and_then(|until| until.checked_sub(now))
        .filter(|n| *n > 0)
        .map(|n| n.clamp(5, 86400) as u64)
        .unwrap_or(default_secs)
}

/// 报告响应结果（status 与 Retry-After 字符串）。返回 true 表示该响应触发了冷却。
pub fn after_response(url: &str, status: u16, retry_after: Option<&str>) -> bool {
    if status != 429 || !is_remote(url) {
        return false;
    }
    if status == 429 {
        let secs = parse_retry_after(retry_after, 120);
        let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
        guard.total_429 += 1;
        let until = Instant::now() + Duration::from_secs(secs);
        if guard.cooldown_until.map(|u| u < until).unwrap_or(true) {
            guard.cooldown_until = Some(until);
        }
        guard.cooldown_reason = "HTTP 429 限流".into();
        return true;
    }
    false
}

/// 供自动化后台任务（订阅轮询 / 自动下载 / 云同步）在开始新一轮前检查。
pub fn background_gate() -> Result<(), String> {
    let guard = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(until) = guard.cooldown_until {
        if Instant::now() < until {
            let rem = (until - Instant::now()).as_secs().max(1);
            return Err(format!("限流冷却中（剩余 {rem} 秒），自动任务暂停一轮"));
        }
    }
    Ok(())
}

pub fn cooldown_remaining_secs() -> Option<u64> {
    let guard = state().lock().unwrap_or_else(|e| e.into_inner());
    guard.cooldown_until.and_then(|u| {
        if Instant::now() < u {
            Some((u - Instant::now()).as_secs().max(1))
        } else {
            None
        }
    })
}

pub fn stats() -> (u64, u64, Option<u64>) {
    let guard = state().lock().unwrap_or_else(|e| e.into_inner());
    let cd = guard.cooldown_until.and_then(|u| {
        u.checked_duration_since(Instant::now())
            .map(|d| d.as_secs())
    });
    (guard.total_requests, guard.total_429, cd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_after_parse() {
        assert_eq!(parse_retry_after(Some("30"), 120), 30);
        assert_eq!(parse_retry_after(Some("3"), 120), 5); // 下限 5 秒
        let date = Some("Sat, 26 Dec 2026 07:16:43 GMT");
        assert_eq!(retry_after_at(date, 120, 1_798_269_344), 59);
        assert_eq!(retry_after_at(date, 120, 1_798_269_404), 120);
        assert_eq!(parse_retry_after(Some("86400"), 120), 86400);
        assert_eq!(parse_retry_after(None, 90), 90);
    }

    #[test]
    fn concurrent_waiters_are_spaced_and_recheck_cooldown() {
        let interval = Duration::from_millis(15);
        let state = Mutex::new(RateState {
            last_req: Instant::now(),
            cooldown_until: None,
            cooldown_reason: "test".into(),
            min_interval: interval,
            total_requests: 0,
            total_429: 0,
        });
        std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for _ in 0..5 {
                handles.push(scope.spawn(|| acquire(&state).unwrap()));
            }
            let mut stamps: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
            stamps.sort();
            assert!(stamps
                .windows(2)
                .all(|v| v[1].duration_since(v[0]) >= interval));
        });
        let mut s = state.lock().unwrap();
        assert_eq!(s.total_requests, 5);
        s.cooldown_until = Some(Instant::now() + Duration::from_secs(1));
        drop(s);
        assert!(acquire(&state).is_err());
        assert_eq!(state.lock().unwrap().total_requests, 5);
    }

    #[test]
    fn guard_uses_parsed_host_instead_of_query_text() {
        assert!(is_remote("https://javdb.com/?q=127.0.0.1"));
        assert!(is_remote("https://mirror.test/localhost"));
        assert!(!is_remote("http://[::1]/api/v2/"));
        assert!(is_image_cdn_host("https://c0.jdbstatic.com/image"));
        assert!(!is_image_cdn_host("https://other.invalid/?q=jdbstatic.com"));
        assert!(!is_image_cdn_host("https://notjdbstatic.com/"));
    }

    #[test]
    fn cooldown_blocks_localhost_unaffected() {
        assert!(before_request("http://127.0.0.1:8080/api/v2/torrents/add").is_ok());
        let u = "https://javdb.com/actors/test_429_mock";
        assert!(!after_response(u, 200, None));
        assert!(after_response(u, 429, Some("15")));
        assert!(cooldown_remaining_secs().is_some());
        assert!(before_request(u).is_err());
        assert!(background_gate().is_err());
    }
}
