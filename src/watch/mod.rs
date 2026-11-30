//! `chevren watch`: offers to translate YouTube links copied to the clipboard.
//!
//! Mechanism: `wl-paste --type text --watch <chevren> watch-hook`. wl-paste
//! starts the hook once per clipboard change and feeds the clipboard to its
//! stdin, so each copy arrives as exactly one unit. The hook turns it into
//! one sanitised line; this process reads those lines. (`wl-paste --watch cat`
//! would glue copies without a trailing newline together and break on
//! multi-line text.) Debounce state lives here, in the one long-running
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

/// Same video is asked about at most once in this time.
pub const OFFER_TTL: Duration = Duration::from_secs(600);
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
        format!("--action=open={}", messages::WATCH_ACTION_LABEL),
        "--wait".into(),
        "--expire-time=15000".into(),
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
    fn offers_a_fresh_link_once() {
        let mut d = Debounce::new(OFFER_TTL);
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
        assert_eq!(
            offer_for_line(&url, &mut d, t + Duration::from_secs(601)),
            Some(ID.to_string())
        );
    }

    #[test]
    fn notify_args_ask_for_the_open_action() {
        let a = notify_args("x çevrilsin mi?");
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
