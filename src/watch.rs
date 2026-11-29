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

#[cfg(target_os = "linux")]
use crate::link::watch_url;
use crate::link::{Debounce, clipboard_video_id};
use crate::messages;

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

pub fn notify_args(question: &str) -> Vec<String> {
    vec![
        format!("--action=open={}", messages::WATCH_ACTION_LABEL),
        "--wait".into(),
        "--expire-time=15000".into(),
        "chevren".into(),
        question.to_string(),
    ]
}

/// True when `notify-send --wait` reported the "open" action.
pub fn action_is_open(stdout: &str) -> bool {
    stdout.trim() == "open"
}

#[cfg(target_os = "linux")]
pub async fn run_watch(
    title_of: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
) -> Result<(), String> {
    use crate::setup::in_path;
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, BufReader};

    if !in_path("wl-paste") {
        return Err(messages::err_watch_missing(
            "wl-paste",
            messages::HINT_WL_PASTE,
        ));
    }
    if !in_path("notify-send") {
        return Err(messages::err_watch_missing(
            "notify-send",
            messages::HINT_NOTIFY_SEND,
        ));
    }
    let exe = std::env::current_exe().map_err(|e| format!("dosya hatası: {e}"))?;
    let mut child = tokio::process::Command::new("wl-paste")
        .args(["--type", "text", "--watch"])
        .arg(&exe)
        .arg("watch-hook")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| messages::err_setup_cmd("wl-paste", &e.to_string()))?;
    let stdout = child.stdout.take().ok_or("wl-paste çıktısı alınamadı")?;
    let mut lines = BufReader::new(stdout).lines();
    let mut debounce = Debounce::new(OFFER_TTL);
    let title_of = std::sync::Arc::new(title_of);
    eprintln!("{}", messages::INFO_WATCH_STARTED);
    loop {
        let line = lines
            .next_line()
            .await
            .map_err(|e| format!("dosya hatası: {e}"))?;
        let Some(line) = line else { break };
        let Some(id) = offer_for_line(&line, &mut debounce, Instant::now()) else {
            continue;
        };
        let name = title_of(&id).unwrap_or_else(|| id.clone());
        tokio::spawn(offer(exe.clone(), id, name));
    }
    let status = child.wait().await.map_err(|e| e.to_string())?;
    Err(messages::err_setup_cmd(
        "wl-paste",
        &format!("beklenmedik şekilde kapandı ({status})"),
    ))
}

#[cfg(target_os = "linux")]
async fn offer(exe: std::path::PathBuf, id: String, name: String) {
    use std::process::Stdio;
    let out = tokio::process::Command::new("notify-send")
        .args(notify_args(&messages::watch_question(&name)))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .await;
    let Ok(out) = out else { return };
    if !action_is_open(&String::from_utf8_lossy(&out.stdout)) {
        return;
    }
    let mut cmd = std::process::Command::new(exe);
    cmd.arg(watch_url(&id))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let _ = cmd.spawn();
}

#[cfg(not(target_os = "linux"))]
pub async fn run_watch(
    _title_of: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
) -> Result<(), String> {
    Err(messages::ERR_WATCH_UNSUPPORTED.to_string())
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
    }

    #[test]
    fn only_the_open_action_starts_a_run() {
        assert!(action_is_open("open\n"));
        assert!(!action_is_open(""));
        assert!(!action_is_open("\n"));
        assert!(!action_is_open("default"));
    }
}
