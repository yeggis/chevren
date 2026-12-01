//! Non-unix stub: mpv is driven over a unix socket, so there is no player here.

use std::path::Path;
use std::time::Duration;

use super::*;

pub struct MpvIpc;

impl MpvIpc {
    pub async fn connect(_socket: &Path) -> Result<MpvIpc, PlayerError> {
        Err(PlayerError::Unsupported)
    }

    /// Overrides the per-command reply timeout.
    pub fn with_timeout(self, _timeout: Duration) -> MpvIpc {
        self
    }

    pub async fn command(&mut self, _args: &[&str]) -> Result<(), PlayerError> {
        Err(PlayerError::Unsupported)
    }
}

pub async fn run_time_pos_observer(
    _socket: std::path::PathBuf,
    _tx: tokio::sync::watch::Sender<u64>,
    _seek_tx: tokio::sync::watch::Sender<crate::schedule::SeekSignal>,
) -> bool {
    false
}

pub(super) fn spawn_observers(
    _socket: &Path,
    _style: &SubtitleStyle,
    _shader: Option<&Path>,
    _overrides_path: Option<std::path::PathBuf>,
) -> Vec<tokio::task::JoinHandle<()>> {
    Vec::new()
}

pub(super) async fn run_end_watcher(_socket: std::path::PathBuf) {}
