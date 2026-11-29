//! Subtitle formats: SRT and WebVTT.

pub mod layout;
pub mod srt;
pub mod vtt;

use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum SubtitleError {
    #[error("malformed subtitle at line {line}: {reason}")]
    Malformed { line: usize, reason: String },
}
