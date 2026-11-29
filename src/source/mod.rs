//! Subtitle sources.

pub mod local;
pub mod youtube;

/// Errors raised while locating or downloading subtitles.
#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    #[error("yt-dlp not found")]
    YtDlpMissing,
    #[error("yt-dlp failed: {0}")]
    YtDlpFailed(String),
    #[error("bad video info: {0}")]
    BadInfo(String),
    #[error("fetch failed: {0}")]
    Fetch(String),
}
