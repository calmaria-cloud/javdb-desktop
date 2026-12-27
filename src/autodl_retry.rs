//! 自动下载重试退避策略（纯函数 + SQLite 辅助）。

use crate::config::AutoDownloadConfig;
use crate::sqlite_index::LocalIndex;

/// 计算第 `attempt` 次（从 1 开始计数，即第 1 次失败后下次是 attempt=1）重试的等待秒数。
/// 指数退避：`base_minutes * 2^(attempt-1)`，上限 24 小时。
pub fn backoff_seconds(base_minutes: u32, attempt: u32) -> i64 {
    let base = (base_minutes.max(1) as i64) * 60;
    let shift = attempt.saturating_sub(1).min(10);
    (base << shift).min(24 * 3600)
}

/// 判断某次失败是否属于「可以稍后重试」的类型（暂时无磁链 / 网络超时 / 服务器 5xx）。
pub fn is_retryable(reason: &str) -> bool {
    let r = reason.to_ascii_lowercase();
    !(reason.contains("Cookie 未登录")
        || reason.contains("Cookie 已失效")
        || reason.contains("403")
        || reason.contains("429")
        || reason.contains("未满足")
        || reason.contains("没有满足")
        || reason.contains("过滤条件"))
        && (reason.contains("暂无磁链")
            || reason.contains("没有满足")
            || reason.contains("无磁链")
            || r.contains("timeout")
            || r.contains("timed out")
            || reason.contains("网络")
            || reason.contains("网络请求失败")
            || reason.contains("502")
            || reason.contains("503")
            || reason.contains("504")
            || reason.contains("连接失败"))
}

/// 记录一次自动下载尝试结果，返回是否安排了下一次重试。
pub fn record_attempt_outcome(
    index: &LocalIndex,
    movie_id: &str,
    code: &str,
    sub_id: &str,
    sub_label: &str,
    magnet_url: &str,
    sent: bool,
    reason: &str,
    cfg: &AutoDownloadConfig,
    now_ts: i64,
) -> bool {
    if sent {
        let _ = index.record_auto_download_retry(
            movie_id, code, sub_id, sub_label, magnet_url, "sent", reason, now_ts, 1, 0,
        );
        return false;
    }
    let (prev_attempts, _) = index.auto_download_attempts(movie_id, sub_id);
    let attempt = prev_attempts + 1;
    let can_retry = is_retryable(reason) && attempt <= cfg.max_retries && cfg.max_retries > 0;
    if can_retry {
        let next_at = now_ts + backoff_seconds(cfg.retry_base_minutes, attempt);
        let msg = format!("{reason}（第 {attempt} 次失败，已安排自动重试）");
        let _ = index.record_auto_download_retry(
            movie_id,
            code,
            sub_id,
            sub_label,
            magnet_url,
            "retry_wait",
            &msg,
            now_ts,
            attempt,
            next_at,
        );
        true
    } else {
        let status = if is_retryable(reason) {
            "failed_final"
        } else {
            "skipped"
        };
        let _ = index.record_auto_download_retry(
            movie_id, code, sub_id, sub_label, magnet_url, status, reason, now_ts, attempt, 0,
        );
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_progression() {
        assert_eq!(backoff_seconds(30, 1), 1800);
        assert_eq!(backoff_seconds(30, 2), 3600);
        assert_eq!(backoff_seconds(30, 3), 7200);
        assert_eq!(backoff_seconds(60, 20), 24 * 3600); // capped at 24h
    }

    #[test]
    fn retryable_classification() {
        assert!(is_retryable("详情页暂无磁链"));
        assert!(is_retryable("网络请求失败：connection timed out"));
        assert!(!is_retryable("Cookie 未登录，无法读取磁链"));
        assert!(!is_retryable("没有满足质量/体积过滤的磁链"));
    }
}
