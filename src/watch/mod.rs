//! `chevren watch`: offers to translate YouTube links copied to the clipboard.
//!
//! Mechanism: `wl-paste --type text --watch <chevren> watch-hook`. wl-paste
//! starts the hook once per clipboard change and feeds the clipboard to its
//! stdin, so each copy arrives as exactly one unit. The hook turns it into
//! one sanitised line; this process reads those lines. (`wl-paste --watch cat`
//! would glue copies without a trailing newline together and break on
//! multi-line text.) Debounce state (pending / accepted / unanswered) lives here, in the one long-running
//! process.

use std::io::Read;
use std::time::{Duration, Instant};

use crate::link::{Debounce, clipboard_video_id};
use crate::messages;

// Platform code is gated once, here: the whole module, never its items.
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(not(target_os = "linux"))]
#[path = "unsupported.rs"]
mod platform;

pub use platform::run_watch;

/// A video whose offer was accepted is not asked about again in this time.
pub const OFFER_TTL: Duration = Duration::from_secs(600);
/// After an unanswered offer the same link is swallowed this long (a
/// clipboard manager re-setting the content), then offered again on a copy.
pub const OFFER_COOLDOWN: Duration = Duration::from_secs(3);
/// How long an offer notification stays up. Long enough to notice it after
/// finishing a sentence or leaving fullscreen (15 s was missed in practice),
/// short enough that a forgotten one does not block re-copying for long.
pub const OFFER_EXPIRE_SECS: u64 = 60;
/// The notification may outlive its own expiry by this much (server delays)
/// before the pending state is dropped.
pub const OFFER_PENDING_LIMIT: Duration = Duration::from_secs(90);
/// `wl-paste --watch` runs the hook once at startup for whatever is already
/// on the clipboard. An event this soon after spawning is that one and is
/// ignored: logging in with an old link copied must not ask a question.
pub const STARTUP_WINDOW: Duration = Duration::from_secs(2);

/// True for the first hook line when it arrives within [`STARTUP_WINDOW`] of
/// spawning `wl-paste` (the clipboard that was already there).
pub fn is_startup_event(first: bool, since_spawn: Duration) -> bool {
    first && since_spawn < STARTUP_WINDOW
}

/// A fresh debounce with the watcher's timings.
pub fn new_debounce() -> Debounce {
    Debounce::new(OFFER_TTL, OFFER_COOLDOWN, OFFER_PENDING_LIMIT)
}
/// The hook reads at most this many bytes of the clipboard.
const HOOK_READ_LIMIT: u64 = 4096;

/// One sanitised line from raw clipboard bytes: lossy UTF-8, every run of
/// whitespace or control characters collapsed to a single space.
pub fn hook_line(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    let mut out = String::new();
    for word in text.split(|c: char| c.is_whitespace() || c.is_control()) {
        if word.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// `chevren watch-hook`: clipboard on stdin, one line on stdout.
pub fn run_hook() {
    let mut buf = Vec::new();
    let _ = std::io::stdin().take(HOOK_READ_LIMIT).read_to_end(&mut buf);
    println!("{}", hook_line(&buf));
}

/// The id to offer for a hook line, if it is a fresh YouTube link.
pub fn offer_for_line(line: &str, debounce: &mut Debounce, now: Instant) -> Option<String> {
    let id = clipboard_video_id(line)?;
    debounce.should_offer(&id, now).then_some(id)
}

/// Escapes Pango markup characters; notification servers may render the
/// title/body as markup, and the text can come from a video title.
pub fn escape_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\'' => out.push_str("&#39;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

/// `notify-send` arguments for a plain message. `--` comes before the
/// positional arguments so text starting with `-` is never an option.
pub fn notify_text_args(body: &str) -> Vec<String> {
    vec!["--".into(), escape_markup("chevren"), escape_markup(body)]
}

pub fn notify_args(question: &str) -> Vec<String> {
    let mut a = vec![
        format!("--action=open={}", messages::mx().watch_action_label),
        "--wait".into(),
        format!("--expire-time={}", OFFER_EXPIRE_SECS * 1000),
    ];
    a.extend(notify_text_args(question));
    a
}

/// True when `notify-send --wait` reported the "open" action.
pub fn action_is_open(stdout: &str) -> bool {
    stdout.trim() == "open"
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "jNQXAC9IVRw";

    #[test]
    fn hook_line_makes_one_clean_line() {
        assert_eq!(hook_line(b"a\n b\r\n\tc\0d "), "a b c d");
        assert_eq!(hook_line(b""), "");
        assert_eq!(hook_line(&[0xff, b'x']), "\u{fffd}x");
    }

    #[test]
    fn multi_line_copy_is_never_a_link() {
        let line = hook_line(format!("https://youtu.be/{ID}\nsecond line").as_bytes());
        assert_eq!(clipboard_video_id(&line), None);
        let one = hook_line(format!("https://youtu.be/{ID}\n").as_bytes());
        assert_eq!(clipboard_video_id(&one), Some(ID.to_string()));
    }

    #[test]
    fn offers_a_link_once_while_pending_and_again_after_it_expired() {
        let mut d = new_debounce();
        let t = Instant::now();
        let url = format!("https://www.youtube.com/watch?v={ID}");
        assert_eq!(offer_for_line(&url, &mut d, t), Some(ID.to_string()));
        assert_eq!(
            offer_for_line(&url, &mut d, t + Duration::from_secs(30)),
            None
        );
        let short = format!("https://youtu.be/{ID}");
        assert_eq!(
            offer_for_line(&short, &mut d, t + Duration::from_secs(31)),
            None
        );
        assert_eq!(offer_for_line("hello", &mut d, t), None);
        d.finish(ID, false, t + Duration::from_secs(60));
        assert_eq!(
            offer_for_line(&url, &mut d, t + Duration::from_secs(70)),
            Some(ID.to_string())
        );
    }

    #[test]
    fn startup_event_is_only_the_first_one_right_after_spawn() {
        let s = Duration::from_millis;
        assert!(is_startup_event(true, s(300)));
        assert!(!is_startup_event(false, s(300)));
        assert!(!is_startup_event(true, STARTUP_WINDOW));
        assert!(!is_startup_event(true, Duration::from_secs(30)));
    }

    #[test]
    fn notify_args_ask_for_the_open_action() {
        let a = notify_args("x çevrilsin mi?");
        assert!(a.contains(&"--expire-time=60000".to_string()));
        assert_eq!(a[0], "--action=open=Aç");
        assert!(a.contains(&"--wait".to_string()));
        assert_eq!(a[a.len() - 1], "x çevrilsin mi?");
        assert_eq!(a[a.len() - 2], "chevren");
        assert_eq!(a[a.len() - 3], "--");
    }

    #[test]
    fn notify_text_cannot_become_an_option_or_markup() {
        let a = notify_text_args("-h <b>x</b> & 'y' \"z\"");
        let dash = a.iter().position(|x| x == "--").unwrap();
        // Everything after `--` is positional.
        assert_eq!(dash, 0);
        assert_eq!(
            a[2],
            "-h &lt;b&gt;x&lt;/b&gt; &amp; &#39;y&#39; &quot;z&quot;"
        );
        let q = notify_args(&messages::watch_question("-evil <i>"));
        let dash = q.iter().position(|x| x == "--").unwrap();
        assert!(q[..dash].iter().all(|x| x.starts_with("--")));
        assert_eq!(q.len() - dash, 3);
        assert!(q.last().unwrap().starts_with("-evil &lt;i&gt;"));
    }

    #[test]
    fn only_the_open_action_starts_a_run() {
        assert!(action_is_open("open\n"));
        assert!(!action_is_open(""));
        assert!(!action_is_open("\n"));
        assert!(!action_is_open("default"));
    }
}
