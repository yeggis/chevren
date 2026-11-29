//! Engine abstraction shared by all translation backends.

use std::time::Duration;

/// Request timeout used when an engine does not set `timeout_secs`.
pub const DEFAULT_TIMEOUT_SECS: u64 = 20;

/// Per-engine request timeout from the optional config value.
pub fn request_timeout(secs: Option<u64>) -> Duration {
    Duration::from_secs(secs.unwrap_or(DEFAULT_TIMEOUT_SECS))
}

/// Failure modes of a single engine call. Never contains the API key.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EngineError {
    #[error("rate limited (429)")]
    RateLimited,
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
