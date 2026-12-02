//! Subtitle sources.

pub mod auth;
pub mod browsers;
pub mod local;
pub mod youtube;

/// Errors raised while locating or downloading subtitles.
#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    #[error("yt-dlp not found")]
    YtDlpMissing,
    #[error("yt-dlp failed: {0}")]
    YtDlpFailed(String),
    /// YouTube asks for a signed-in session ("confirm you're not a bot").
    #[error("YouTube asks for sign-in")]
    SignInRequired,
    #[error("bad video info: {0}")]
    BadInfo(String),
    #[error("fetch failed: {0}")]
    Fetch(String),
}
