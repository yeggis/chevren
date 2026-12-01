//! One window per user (Linux): a second `chevren <URL>` or `chevren://` link
//! hands its input to the running window over a unix socket instead of
//! starting another process. Everything arriving on the socket is untrusted:
//! it must be one UTF-8 line of at most [`MAX_LINE`] bytes that passes the
//! same validation as links from the browser, and the video URL handed on is
//! always rebuilt from the validated id, never the raw input.

use crate::link::{self, OpenRequest};

/// Longest accepted line, newline excluded.
pub const MAX_LINE: usize = 2048;

/// What the window should open. Validated, canonical.
pub type Forwarded = OpenRequest;

/// Validates one forwarded line (without its newline). `None` rejects it.
pub fn parse_line(line: &str) -> Option<Forwarded> {
    if line.len() > MAX_LINE || line.contains(['\0', '\n', '\r']) {
        return None;
    }
    if link::is_chevren_link(line) {
        return link::parse_chevren_url(line).ok();
    }
    link::clipboard_video_id(line).map(|id| OpenRequest {
        url: link::watch_url(&id),
        start_secs: 0,
    })
}

/// The outcome of [`listen`].
pub enum Listen {
    /// This window is the one; dropping the guard stops listening.
    Active(Guard),
    /// Another live window already listens: forward to it and exit.
    Busy,
    /// No single instance here (other OS, no runtime dir, socket failure):
    /// carry on without one.
    Unavailable,
}

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(not(target_os = "linux"))]
mod platform {
    use super::{Forwarded, Listen};
    use std::sync::mpsc::Sender;

    pub struct Guard;

    pub fn try_forward(_input: &str) -> bool {
        false
    }
    pub fn listen(_tx: Sender<Forwarded>, _wake: impl Fn() + Send + Sync + 'static) -> Listen {
        Listen::Unavailable
    }
}

pub use platform::Guard;

/// Hands `input` to a running window. True only when it answered "ok"; false
/// when none runs, the input is refused, or this OS has no single instance.
pub fn try_forward(input: &str) -> bool {
    platform::try_forward(input)
}

/// Starts listening for forwarded inputs; each valid one goes to `tx` and
/// `wake` is called (to repaint).
pub fn listen(
    tx: std::sync::mpsc::Sender<Forwarded>,
    wake: impl Fn() + Send + Sync + 'static,
) -> Listen {
    platform::listen(tx, wake)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_instance_rejects_bad_input() {
        let long = format!(
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&x={}",
            "a".repeat(3000)
        );
        for bad in [
            "https://example.com/watch?v=dQw4w9WgXcQ",
            "ftp://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "../../etc/passwd",
            "/etc/passwd",
            "https://www.youtube.com/../watch?v=dQw4w9WgXcQ",
            "chevren://open?v=../..",
            "chevren://open?v=--exec",
            "chevren://open?v=dQw4w9WgXcQ&t=999999",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ\0",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ\nhttps://evil",
            "",
            "   ",
            "dQw4w9WgXcQ",
            long.as_str(),
        ] {
            assert!(parse_line(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn single_instance_accepts_watch_url_and_chevren_link() {
        let r = parse_line("https://www.youtube.com/watch?v=dQw4w9WgXcQ").unwrap();
        assert_eq!(r.url, "https://www.youtube.com/watch?v=dQw4w9WgXcQ");
        assert_eq!(r.start_secs, 0);
        let r = parse_line("https://youtu.be/dQw4w9WgXcQ").unwrap();
        assert_eq!(r.url, "https://www.youtube.com/watch?v=dQw4w9WgXcQ");
        let r = parse_line("chevren://open?v=dQw4w9WgXcQ&t=42").unwrap();
        assert_eq!(r.url, "https://www.youtube.com/watch?v=dQw4w9WgXcQ");
        assert_eq!(r.start_secs, 42);
    }
}
