//! Engine abstraction shared by all translation backends.

use std::time::Duration;

/// Request timeout used when an engine does not set `timeout_secs`.
pub const DEFAULT_TIMEOUT_SECS: u64 = 40;

/// Per-engine request timeout from the optional config value.
pub fn request_timeout(secs: Option<u64>) -> Duration {
    Duration::from_secs(secs.unwrap_or(DEFAULT_TIMEOUT_SECS))
}

/// Failure modes of a single engine call. Never contains the API key.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EngineError {
    /// 429 with no usable reason.
    #[error("rate limited (429)")]
    RateLimited,
    /// 429 for a per-minute quota; the service may say how long to wait.
    #[error("rate limited per minute (429)")]
    RateLimitedMinute(Option<Duration>),
    /// 429 for a per-day quota: nothing more today.
    #[error("daily quota spent (429)")]
    RateLimitedDay,
    #[error("authentication failed (401/403)")]
    Auth,
    #[error("http status {0}")]
    Http(u16),
    #[error("network error: {0}")]
    Network(String),
    #[error("bad response: {0}")]
    BadResponse(String),
}

/// A backend able to complete one prompt into raw text.
#[async_trait::async_trait]
pub trait Engine: Send + Sync {
    async fn complete(&self, model: &str, key: &str, prompt: &str) -> Result<String, EngineError>;
}

/// Maps a non-success status to an error; `None` for 2xx.
pub(crate) fn status_error(status: reqwest::StatusCode) -> Option<EngineError> {
    match status.as_u16() {
        429 => Some(EngineError::RateLimited),
        401 | 403 => Some(EngineError::Auth),
        _ if status.is_success() => None,
        code => Some(EngineError::Http(code)),
    }
}

/// Network error text without the URL (which could carry sensitive parts).
pub(crate) fn network_error(err: reqwest::Error) -> EngineError {
    EngineError::Network(err.without_url().to_string())
}

pub(crate) fn build_client(timeout: Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(timeout)
        .build()
        .expect("reqwest client builds with static config")
}

/// A retry delay longer than this is no per-minute limit; the quota is gone.
const MINUTE_DELAY_MAX_SECS: f64 = 300.0;

fn parse_secs(text: &str) -> Option<Duration> {
    let n: f64 = text.trim().trim_end_matches('s').trim().parse().ok()?;
    (n.is_finite() && n >= 0.0).then(|| Duration::from_secs_f64(n))
}

/// Reads a 429: `retry_after` is the `Retry-After` header, `body` the
/// response text. Understands Gemini's `error.details[]` (`RetryInfo` with
/// `retryDelay`, `QuotaFailure` with `quotaId` such as
/// `...PerMinute...` / `...PerDay...`). Never sees the key.
pub(crate) fn rate_limit_error(retry_after: Option<&str>, body: &str) -> EngineError {
    let mut delay = retry_after.and_then(parse_secs);
    let (mut per_day, mut per_minute) = (false, false);
    let value: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let error = &value["error"];
    let mut texts: Vec<String> = Vec::new();
    for d in error["details"].as_array().into_iter().flatten() {
        let kind = d["@type"].as_str().unwrap_or("");
        if kind.ends_with("RetryInfo") {
            if let Some(v) = d["retryDelay"].as_str().and_then(parse_secs) {
                delay = Some(v);
            }
        }
        for v in d["violations"].as_array().into_iter().flatten() {
            for f in ["quotaId", "quotaMetric"] {
                if let Some(t) = v[f].as_str() {
                    texts.push(t.to_string());
                }
            }
        }
    }
    if let Some(m) = error["message"].as_str() {
        texts.push(m.to_string());
    }
    for t in &texts {
        let t = t.to_ascii_lowercase().replace([' ', '_', '-'], "");
        per_day |= t.contains("perday") || t.contains("daily");
        per_minute |= t.contains("perminute");
    }
    let too_long = delay.is_some_and(|d| d.as_secs_f64() > MINUTE_DELAY_MAX_SECS);
    if per_day || (too_long && !per_minute) {
        EngineError::RateLimitedDay
    } else if per_minute || delay.is_some() {
        EngineError::RateLimitedMinute(delay)
    } else {
        EngineError::RateLimited
    }
}

/// The `Retry-After` header as text, if present.
pub(crate) fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<String> {
    headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
}

/// Maps a non-success response to an error, reading the body of a 429.
pub(crate) async fn response_error(resp: reqwest::Response) -> EngineError {
    let status = resp.status();
    if status.as_u16() != 429 {
        return status_error(status).unwrap_or(EngineError::Http(status.as_u16()));
    }
    let ra = retry_after(resp.headers());
    let body = resp.text().await.unwrap_or_default();
    rate_limit_error(ra.as_deref(), &body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn per_minute_body_with_retry_info() {
        let body = json!({"error": {"code": 429, "status": "RESOURCE_EXHAUSTED", "details": [
            {"@type": "type.googleapis.com/google.rpc.QuotaFailure", "violations": [
                {"quotaId": "GenerateRequestsPerMinutePerProjectPerModel-FreeTier"}]},
            {"@type": "type.googleapis.com/google.rpc.RetryInfo", "retryDelay": "7s"}]}});
        assert_eq!(
            rate_limit_error(None, &body.to_string()),
            EngineError::RateLimitedMinute(Some(Duration::from_secs(7)))
        );
    }

    #[test]
    fn per_day_wins_over_a_retry_delay() {
        let body = json!({"error": {"details": [
            {"@type": "type.googleapis.com/google.rpc.QuotaFailure", "violations": [
                {"quotaId": "GenerateRequestsPerDayPerProjectPerModel-FreeTier"}]},
            {"@type": "type.googleapis.com/google.rpc.RetryInfo", "retryDelay": "30s"}]}});
        assert_eq!(
            rate_limit_error(Some("30"), &body.to_string()),
            EngineError::RateLimitedDay
        );
    }

    #[test]
    fn retry_after_header_alone_means_per_minute() {
        assert_eq!(
            rate_limit_error(Some("12"), "{}"),
            EngineError::RateLimitedMinute(Some(Duration::from_secs(12)))
        );
    }

    #[test]
    fn message_hints_and_unknown() {
        let m = |t: &str| json!({"error": {"message": t}}).to_string();
        assert_eq!(
            rate_limit_error(None, &m("Quota exceeded for metric ... PerMinute ...")),
            EngineError::RateLimitedMinute(None)
        );
        assert_eq!(
            rate_limit_error(None, &m("daily limit reached")),
            EngineError::RateLimitedDay
        );
        assert_eq!(rate_limit_error(None, "not json"), EngineError::RateLimited);
        assert_eq!(
            rate_limit_error(None, &m("You exceeded your current quota")),
            EngineError::RateLimited
        );
    }

    #[test]
    fn huge_retry_delay_is_not_per_minute() {
        let body = json!({"error": {"details": [
            {"@type": "type.googleapis.com/google.rpc.RetryInfo", "retryDelay": "40000s"}]}});
        assert_eq!(
            rate_limit_error(None, &body.to_string()),
            EngineError::RateLimitedDay
        );
    }
}
