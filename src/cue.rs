//! Subtitle cue model shared by all sources and writers.

use serde::{Deserialize, Serialize};

/// Where a cue's text came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Origin {
    Channel,
    Auto,
    Whisper,
}

/// One timed subtitle entry.
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub origin: Origin,
    /// The text is still in the source language: no engine could translate it
    /// (a later run sends it again). Always false for caption/Whisper source cues.
    pub untranslated: bool,
}
