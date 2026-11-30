//! Child-process hygiene. A crash or `SIGKILL` of chevren cannot be handled, so
//! long-lived children (mpv, ffmpeg) are asked to die with their parent instead.

use tokio::process::Command;

// Platform code is gated once, here: the whole module, never its items.
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(not(target_os = "linux"))]
#[path = "other.rs"]
mod platform;

/// Makes the kernel send `SIGTERM` to the child when chevren dies, however it
/// dies (segfault, `SIGKILL`). Linux only; elsewhere a no-op.
///
/// The kernel ties this to the *thread* that spawns the child, not the process:
/// the child gets the signal when that thread exits. Call it only for children
/// spawned from a thread that lives for the whole run. Here that is a tokio
/// worker thread (the runtime is multi-threaded, workers exit only when the
/// runtime shuts down at the end of the process); never spawn such a child from
/// `spawn_blocking`, whose threads exit after a few idle seconds.
pub fn die_with_parent(cmd: &mut Command) {
    platform::die_with_parent(cmd);
}
