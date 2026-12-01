//! Prepares the folder of the window's mpv IPC socket before mpv binds it.

use std::path::Path;

#[cfg(unix)]
#[path = "socket_unix.rs"]
mod platform;
#[cfg(not(unix))]
mod platform {
    use std::path::Path;

    pub fn prepare(socket: &Path) -> std::io::Result<()> {
        if let Some(dir) = socket.parent() {
            std::fs::create_dir_all(dir)?;
        }
        Ok(())
    }
}

/// Creates the socket's folder (0700 on unix) and removes a stale socket
/// file left by a crashed window.
pub fn prepare(socket: &Path) -> std::io::Result<()> {
    platform::prepare(socket)
}
