//! Termination signals: SIGTERM / SIGINT / SIGHUP on unix, Ctrl-C elsewhere.
//!
//! A signal ends a run the way closing the player does: the run future is
//! dropped, which stops mpv (`kill_on_drop`), the audio and engine children
//! and removes the player's temp files (see `app::run_until`).

// Platform code is gated once, here: the whole module, never its items.
#[cfg(unix)]
#[path = "unix.rs"]
mod platform;
#[cfg(not(unix))]
#[path = "other.rs"]
mod platform;

pub use platform::listen;

/// Conventional shell exit code of a process ended by a signal (128 + n).
pub const EXIT_SIGINT: u8 = 130;
