//! Subtitle players. `SubPlayer` is what the app needs from a player;
//! `mpv` implements it over mpv's JSON IPC.

pub mod measure;
pub mod mpv;

use std::path::Path;

pub use mpv::{Mpv, MpvIpc, command_json};

#[derive(Debug, thiserror::Error)]
pub enum PlayerError {
    #[error("mpv not found")]
    MpvMissing,
    #[error("could not launch mpv: {0}")]
    Launch(String),
    #[error("player connection closed")]
    Closed,
    #[error("player io error: {0}")]
    Io(String),
    #[error("player is not supported on this platform")]
    Unsupported,
}

#[async_trait::async_trait]
pub trait SubPlayer: Send {
    async fn add_sub(&mut self, path: &Path) -> Result<(), PlayerError>;
    async fn reload_sub(&mut self) -> Result<(), PlayerError>;
    /// Blocks until the player exits. Default: nothing to wait for.
    async fn wait(&mut self) {}
}
