//! The user's YouTube session for yt-dlp and mpv, so YouTube's "Sign in to
//! confirm you're not a bot" block can be passed.
//!
//! chevren never opens, reads or copies cookie files or browser databases; it
//! only hands yt-dlp / mpv an argument that names them. The cookie file path
//! and the browser profile path never reach a log or an error text: use
//! [`YoutubeAuth::log_label`] and [`scrub`].

use std::path::{Component, PathBuf};
use std::sync::RwLock;

use serde::{Deserialize, Serialize};

/// Browsers yt-dlp can read cookies from.
pub const BROWSERS: &[&str] = &[
    "firefox", "chrome", "chromium", "brave", "vivaldi", "edge", "opera", "whale",
];

/// A browser profile value that is safe as a yt-dlp `BROWSER:PROFILE` part:
/// not empty, no `::` (yt-dlp's keyring/container separator), no control
/// character, no `..`, and no `,` (mpv's `ytdl-raw-options-append` splits
/// on commas). A single `:` (a Windows drive) is fine.
pub(crate) fn safe_profile(p: &str) -> bool {
    !(p.is_empty()
        || p.contains("::")
        || p.contains(',')
        || p.chars().any(char::is_control)
        || std::path::Path::new(p)
            .components()
            .any(|c| c == Component::ParentDir))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum YoutubeAuth {
    #[default]
    Off,
    /// yt-dlp browser name and an optional profile (an absolute profile
    /// folder for the Firefox family, a folder name for Chromium). `label` is
    /// only for display and logs ("Zen", "Brave").
    Browser {
        browser: String,
        #[serde(default)]
        profile: Option<String>,
        #[serde(default)]
        label: String,
    },
    /// Absolute path; the content is never read.
    CookiesFile { path: PathBuf },
}

impl YoutubeAuth {
    /// The browser is a known one; a profile has no `..`, `::` or control
    /// characters; a cookies file path is absolute and has no `..`.
    pub fn validate(&self) -> Result<(), String> {
        match self {
            YoutubeAuth::Off => Ok(()),
            YoutubeAuth::Browser {
                browser, profile, ..
            } => {
                if !BROWSERS.contains(&browser.as_str()) {
                    return Err(crate::messages::err_auth_browser().into());
                }
                if let Some(p) = profile {
                    if p.contains(',') {
                        return Err(crate::messages::err_auth_profile_comma().into());
                    }
                    if !safe_profile(p) {
                        return Err(crate::messages::err_auth_profile().into());
                    }
                }
                Ok(())
            }
            YoutubeAuth::CookiesFile { path } => {
                let s = path.to_string_lossy();
                if !path.is_absolute()
                    || s.chars().any(char::is_control)
                    || path.components().any(|c| c == Component::ParentDir)
                {
                    return Err(crate::messages::err_auth_cookies_path().into());
                }
                Ok(())
            }
        }
    }

    /// The `--cookies-from-browser` / `--cookies` value text (no flag).
    fn spec(&self) -> Option<(&'static str, String)> {
        match self {
            YoutubeAuth::Off => None,
            YoutubeAuth::Browser {
                browser, profile, ..
            } => Some((
                "cookies-from-browser",
                match profile {
                    Some(p) => format!("{browser}:{p}"),
                    None => browser.clone(),
                },
            )),
            YoutubeAuth::CookiesFile { path } => Some(("cookies", path.display().to_string())),
        }
    }

    /// yt-dlp arguments; they go before the `--` that precedes the URL.
    pub fn ytdlp_args(&self) -> Vec<String> {
        match self.spec() {
            Some((name, v)) => vec![format!("--{name}"), v],
            None => Vec::new(),
        }
    }

    /// The value for mpv's `ytdl-raw-options-append` (`name=value`).
    pub fn mpv_raw_option(&self) -> Option<String> {
        self.spec().map(|(name, v)| format!("{name}={v}"))
    }

    /// Safe text for logs and debug output (no paths).
    pub fn log_label(&self) -> String {
        match self {
            YoutubeAuth::Off => "kapalı".into(),
            YoutubeAuth::Browser { browser, label, .. } => {
                let name = if label.is_empty() { browser } else { label };
                format!("tarayıcı oturumu: {name}")
            }
            YoutubeAuth::CookiesFile { .. } => "cookies.txt".into(),
        }
    }

    /// Strings that must never appear in output.
    fn secrets(&self) -> Vec<String> {
        match self {
            YoutubeAuth::Off => Vec::new(),
            YoutubeAuth::Browser { profile, .. } => {
                profile.iter().filter(|p| !p.is_empty()).cloned().collect()
            }
            YoutubeAuth::CookiesFile { path } => vec![path.display().to_string()],
        }
    }
}

static CURRENT: RwLock<YoutubeAuth> = RwLock::new(YoutubeAuth::Off);

/// Sets the process-wide session (at the start of a run and when the GUI saves).
pub fn set_current(a: YoutubeAuth) {
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = a;
}

/// The process-wide session read at the yt-dlp / mpv call sites.
pub fn current() -> YoutubeAuth {
    CURRENT.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// yt-dlp's "Sign in to confirm you're not a bot" refusal.
pub fn is_sign_in_block(stderr: &str) -> bool {
    let s = stderr.replace(['\u{2019}', '\u{2018}'], "'").to_lowercase();
    s.contains("sign in to confirm you're not a bot")
}

/// yt-dlp could not read the browser's cookie store because the browser
/// holds it open (typical for Chromium-family browsers on Windows).
pub fn is_cookie_locked(stderr: &str) -> bool {
    let s = stderr.to_lowercase();
    s.contains("could not copy chrome cookie database") || s.contains("database is locked")
}

/// Lower-cased text with `\\` and `\` turned into `/` (runs collapsed), so a
/// Windows path matches however Python escaped it.
fn norm(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        let c = if c == '\\' { '/' } else { c };
        if !(c == '/' && out.ends_with('/')) {
            out.push(c);
        }
    }
    out
}

/// The user's home directory, normalised (empty when unknown).
fn home_norm() -> Vec<String> {
    let mut v = Vec::new();
    if let Some(b) = directories::BaseDirs::new() {
        v.push(b.home_dir().display().to_string());
    }
    for k in ["HOME", "USERPROFILE"] {
        if let Ok(h) = std::env::var(k) {
            v.push(h);
        }
    }
    v.iter()
        .map(|h| norm(h).trim_end_matches('/').to_string())
        .filter(|h| h.len() > 1)
        .collect()
}

/// An allow-list: only yt-dlp `ERROR:` lines survive, and not those that
/// mention cookies, keyrings, browser databases, the home directory, the
/// profile or the cookies file (also its bare file name).
pub fn scrub(stderr: &str, a: &YoutubeAuth) -> String {
    let mut secrets: Vec<String> = a.secrets().iter().map(|s| norm(s)).collect();
    if let YoutubeAuth::CookiesFile { path } = a
        && let Some(n) = path.file_name()
    {
        secrets.push(norm(&n.to_string_lossy()));
    }
    secrets.retain(|s| !s.is_empty());
    secrets.extend(home_norm());
    const BANNED: [&str; 5] = ["cookie", "keyring", "local state", "cookiejar", "netscape"];
    stderr
        .lines()
        .filter(|l| l.trim_start().starts_with("ERROR:"))
        .filter(|l| {
            let n = norm(l);
            !(BANNED.iter().any(|b| n.contains(b)) || secrets.iter().any(|s| n.contains(s)))
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// Result of the one-request "Dene" check of a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeResult {
    Ok,
    SignInRequired,
    YtDlpMissing,
    /// The browser keeps its cookie store locked (close it and try again).
    CookieLocked,
    /// Scrubbed failure text.
    Failed(String),
}

/// A short, public video used for the test.
const PROBE_URL: &str = "https://www.youtube.com/watch?v=jNQXAC9IVRw";

/// yt-dlp arguments of the test; cookie arguments come before the `--`.
fn probe_args(a: &YoutubeAuth) -> Vec<String> {
    let mut v: Vec<String> = ["--simulate", "--no-warnings", "--no-playlist"]
        .into_iter()
        .map(String::from)
        .collect();
    v.extend(a.ytdlp_args());
    v.push("--".into());
    v.push(PROBE_URL.into());
    v
}

/// Makes one yt-dlp request with the session and reports how it went.
pub async fn probe(a: &YoutubeAuth) -> ProbeResult {
    probe_within(a, PROBE_LIMIT).await
}

/// The Settings test waits this long.
pub const PROBE_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

/// As [`probe`], with the caller's time limit (a failed video load must
/// reach the user quickly).
pub async fn probe_within(a: &YoutubeAuth, limit: std::time::Duration) -> ProbeResult {
    probe_with("yt-dlp", &[], a, limit).await
}

/// `pre_args` go before the yt-dlp arguments (tests run a script as
/// `/bin/sh <script>`, so it is never exec'd).
async fn probe_with(
    program: &str,
    pre_args: &[&str],
    a: &YoutubeAuth,
    limit: std::time::Duration,
) -> ProbeResult {
    let run = tokio::process::Command::new(program)
        .args(pre_args)
        .args(probe_args(a))
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = match tokio::time::timeout(limit, run).await {
        Err(_) => return ProbeResult::Failed(crate::messages::mx().probe_timeout.into()),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            return ProbeResult::YtDlpMissing;
        }
        Ok(Err(_)) => return ProbeResult::Failed(crate::messages::mx().probe_start_failed.into()),
        Ok(Ok(o)) => o,
    };
    if out.status.success() {
        return ProbeResult::Ok;
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    if is_sign_in_block(&stderr) {
        return ProbeResult::SignInRequired;
    }
    if is_cookie_locked(&stderr) {
        return ProbeResult::CookieLocked;
    }
    if stderr.contains("No video formats found") {
        return ProbeResult::Failed(crate::messages::mx().probe_no_formats.into());
    }
    let text = short_failure(&scrub(&stderr, a));
    ProbeResult::Failed(if text.is_empty() {
        crate::messages::mx().probe_failed.into()
    } else {
        text
    })
}

/// One short line out of yt-dlp's stderr: the first `ERROR:` line (else the
/// first line) without the `ERROR: ` and `[youtube] <id>: ` prefixes, cut at
/// "; please report", at most 120 characters.
pub fn short_failure(stderr: &str) -> String {
    let line = stderr
        .lines()
        .find(|l| l.contains("ERROR:"))
        .or_else(|| stderr.lines().find(|l| !l.trim().is_empty()))
        .unwrap_or("");
    let mut t = match line.split_once("ERROR:") {
        Some((_, rest)) => rest,
        None => line,
    }
    .trim();
    if let Some(rest) = t.strip_prefix('[')
        && let Some((_, after)) = rest.split_once("] ")
    {
        t = after;
        // `<id>: ` follows the extractor tag.
        if let Some((id, after)) = t.split_once(": ")
            && !id.contains(' ')
        {
            t = after;
        }
    }
    if let Some(i) = t.to_lowercase().find("; please report") {
        t = &t[..i];
    }
    let t = t.trim();
    if t.chars().count() > 120 {
        let cut: String = t.chars().take(119).collect();
        format!("{}…", cut.trim_end())
    } else {
        t.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zen() -> YoutubeAuth {
        YoutubeAuth::Browser {
            browser: "firefox".into(),
            profile: Some("/h/.config/zen/a.Default".into()),
            label: "Zen".into(),
        }
    }

    #[test]
    fn off_adds_nothing() {
        assert!(YoutubeAuth::Off.ytdlp_args().is_empty());
        assert_eq!(YoutubeAuth::Off.mpv_raw_option(), None);
        assert_eq!(YoutubeAuth::Off.log_label(), "kapalı");
    }

    #[test]
    fn browser_args_and_label() {
        assert_eq!(
            zen().ytdlp_args(),
            ["--cookies-from-browser", "firefox:/h/.config/zen/a.Default"]
        );
        assert_eq!(
            zen().mpv_raw_option().as_deref(),
            Some("cookies-from-browser=firefox:/h/.config/zen/a.Default")
        );
        assert_eq!(zen().log_label(), "tarayıcı oturumu: Zen");
        let plain = YoutubeAuth::Browser {
            browser: "brave".into(),
            profile: None,
            label: "Brave".into(),
        };
        assert_eq!(plain.ytdlp_args(), ["--cookies-from-browser", "brave"]);
    }

    #[test]
    fn cookies_file_args() {
        let a = YoutubeAuth::CookiesFile {
            path: "/h/c.txt".into(),
        };
        assert_eq!(a.ytdlp_args(), ["--cookies", "/h/c.txt"]);
        assert_eq!(a.mpv_raw_option().as_deref(), Some("cookies=/h/c.txt"));
        assert_eq!(a.log_label(), "cookies.txt");
    }

    #[test]
    fn validate_rejects_unknown_browser_and_relative_file() {
        let bad_browser = YoutubeAuth::Browser {
            browser: "netscape".into(),
            profile: None,
            label: String::new(),
        };
        assert!(bad_browser.validate().is_err());
        for p in ["c.txt", "/a/../b"] {
            let a = YoutubeAuth::CookiesFile { path: p.into() };
            assert!(a.validate().is_err(), "{p}");
        }
        assert!(zen().validate().is_ok());
        assert!(YoutubeAuth::Off.validate().is_ok());
        let dotdot = YoutubeAuth::Browser {
            browser: "firefox".into(),
            profile: Some("/a/../b".into()),
            label: String::new(),
        };
        assert!(dotdot.validate().is_err());
    }

    #[test]
    fn chromium_absolute_profile_validates() {
        let mk = |p: &str| YoutubeAuth::Browser {
            browser: "chromium".into(),
            profile: Some(p.into()),
            label: "Helium".into(),
        };
        assert!(mk("/abs/Helium/Default").validate().is_ok());
        assert!(mk("/a/../b").validate().is_err());
        for b in ["opera", "whale"] {
            let a = YoutubeAuth::Browser {
                browser: b.into(),
                profile: None,
                label: String::new(),
            };
            assert!(a.validate().is_ok(), "{b}");
        }
    }

    #[test]
    fn profile_character_rules() {
        let mk = |p: &str| YoutubeAuth::Browser {
            browser: "firefox".into(),
            profile: Some(p.into()),
            label: String::new(),
        };
        assert!(mk(r"C:\Users\x\prof").validate().is_ok(), "single colon");
        assert!(mk(r"C:\a::b").validate().is_err(), "double colon");
        let _g = crate::i18n::test_lock(crate::i18n::Lang::En);
        let e = mk("/a,b").validate().unwrap_err();
        assert!(e.contains("comma"), "{e}");
        assert!(!e.contains('/'));
        drop(_g);
        let _g = crate::i18n::test_lock(crate::i18n::Lang::Tr);
        assert!(mk("/a,b").validate().unwrap_err().contains("virgül"));
        // A leading dash stays inside one argv element.
        let a = mk("-x --cookies /etc/passwd");
        assert!(a.validate().is_ok());
        let args = a.ytdlp_args();
        assert_eq!(args.len(), 2);
        assert_eq!(args[1], "firefox:-x --cookies /etc/passwd");
    }

    #[test]
    fn detects_sign_in_block() {
        for q in ["'", "\u{2019}"] {
            let s = format!(
                "ERROR: [youtube] abc: Sign in to confirm you{q}re not a bot. Use --cookies-from-browser or --cookies for the authentication."
            );
            assert!(is_sign_in_block(&s), "{s}");
        }
        assert!(!is_sign_in_block("Video unavailable"));
        assert!(!is_sign_in_block("HTTP Error 429"));
    }

    #[test]
    fn scrub_removes_profile_path_and_cookie_lines() {
        let err = "[Cookies] Extracting cookies from firefox\n\
                   Extracted from /h/.config/zen/a.Default/cookies.sqlite\n\
                   opened /h/.config/zen/a.Default/other\n\
                   ERROR: x";
        let out = scrub(err, &zen());
        assert_eq!(out, "ERROR: x");
        assert!(!out.contains("zen"));
        let file = YoutubeAuth::CookiesFile {
            path: "/h/c.txt".into(),
        };
        assert_eq!(scrub("bad /h/c.txt\nERROR: y", &file), "ERROR: y");
    }

    #[test]
    fn scrub_drops_cookie_warning_lines_and_unlisted_paths() {
        let warn = "WARNING: skipping cookie file entry due to invalid length 3: 'a\tb\tc'\nERROR: [youtube] xyz: Video unavailable";
        assert_eq!(
            scrub(warn, &YoutubeAuth::Off),
            "ERROR: [youtube] xyz: Video unavailable"
        );
        let plain = YoutubeAuth::Browser {
            browser: "firefox".into(),
            profile: None,
            label: String::new(),
        };
        let db =
            "ERROR: could not find firefox cookies database in \"/home/alice/.mozilla/firefox\"";
        assert_eq!(scrub(db, &plain), "");
        let other = "ERROR: Permission denied: '/home/alice/.mozilla/x'";
        assert!(scrub(other, &plain).contains("Permission"));
    }

    #[test]
    fn scrub_matches_windows_escaped_paths() {
        let a = YoutubeAuth::CookiesFile {
            path: r"C:\Users\alice\cookies.txt".into(),
        };
        let err = "ERROR: bad 'C:\\\\Users\\\\alice\\\\cookies.txt'\nERROR: [youtube] xyz: Video unavailable";
        assert_eq!(scrub(err, &a), "ERROR: [youtube] xyz: Video unavailable");
        assert_eq!(scrub("ERROR: c:/users/ALICE/Cookies.TXT", &a), "");
    }

    #[test]
    fn probe_args_put_cookies_before_separator() {
        let v = probe_args(&zen());
        let sep = v.iter().position(|a| a == "--").unwrap();
        let ck = v
            .iter()
            .position(|a| a == "--cookies-from-browser")
            .unwrap();
        assert!(ck < sep);
        assert_eq!(v.last().unwrap(), PROBE_URL);
        assert_eq!(v.len(), sep + 2);
    }
}

#[cfg(test)]
mod short_tests {
    use super::short_failure;

    #[test]
    fn a_real_failure_becomes_one_short_line() {
        let raw = "WARNING: x\nERROR: [youtube] jNQXAC9IVRw: No video formats found!; please report this issue on  https://github.com/yt-dlp/yt-dlp/issues?q= , filling out the issue template";
        assert_eq!(short_failure(raw), "No video formats found!");
        assert_eq!(short_failure("ERROR: real"), "real");
        assert_eq!(short_failure(""), "");
        let long = format!("ERROR: {}", "a".repeat(300));
        let s = short_failure(&long);
        assert_eq!(s.chars().count(), 120);
        assert!(s.ends_with('…'));
    }
}

#[cfg(all(test, unix))]
mod probe_tests {
    use super::*;
    use std::time::Duration;

    fn fake(dir: &std::path::Path, name: &str, body: &str) -> String {
        let p = dir.join(name);
        std::fs::write(&p, format!("{body}\n")).unwrap();
        p.display().to_string()
    }

    async fn run(script: &str, a: &YoutubeAuth) -> ProbeResult {
        probe_with("/bin/sh", &[script], a, Duration::from_secs(10)).await
    }

    #[tokio::test]
    async fn probe_maps_exit_and_stderr() {
        let dir = tempfile::tempdir().unwrap();
        let a = YoutubeAuth::Browser {
            browser: "firefox".into(),
            profile: Some("/h/.config/zen/p1".into()),
            label: "Zen".into(),
        };
        let ok = fake(dir.path(), "s0", "exit 0");
        assert_eq!(run(&ok, &a).await, ProbeResult::Ok);

        let block = fake(
            dir.path(),
            "block",
            "echo \"ERROR: [youtube] x: Sign in to confirm you're not a bot\" >&2; exit 1",
        );
        assert_eq!(run(&block, &a).await, ProbeResult::SignInRequired);

        let bad = fake(
            dir.path(),
            "bad",
            "echo '[Cookies] reading /h/.config/zen/p1/cookies.sqlite' >&2; echo 'ERROR: boom /h/.config/zen/p1' >&2; echo 'ERROR: real' >&2; exit 1",
        );
        assert_eq!(run(&bad, &a).await, ProbeResult::Failed("real".into()));

        let silent = fake(dir.path(), "s2", "exit 2");
        assert_eq!(
            run(&silent, &a).await,
            ProbeResult::Failed(crate::messages::mx().probe_failed.into())
        );

        let missing = dir.path().join("nope").display().to_string();
        assert_eq!(
            probe_with(&missing, &[], &a, Duration::from_secs(10)).await,
            ProbeResult::YtDlpMissing
        );
    }

    #[test]
    fn cookie_lock_detected() {
        assert!(is_cookie_locked(
            "ERROR: Could not copy Chrome cookie database. See  https://github.com/yt-dlp/yt-dlp/issues/7271  for more info"
        ));
        assert!(is_cookie_locked(
            "sqlite3.OperationalError: database is locked"
        ));
        assert!(!is_cookie_locked(
            "ERROR: Sign in to confirm you're not a bot"
        ));
        assert!(!is_cookie_locked(""));
    }

    #[tokio::test]
    async fn probe_reports_a_locked_cookie_store() {
        let dir = tempfile::tempdir().unwrap();
        let s = fake(
            dir.path(),
            "lock",
            "echo 'ERROR: Could not copy Chrome cookie database.' >&2; exit 1",
        );
        assert_eq!(run(&s, &YoutubeAuth::Off).await, ProbeResult::CookieLocked);
    }

    #[tokio::test]
    async fn probe_names_the_no_formats_case() {
        let dir = tempfile::tempdir().unwrap();
        let s = fake(
            dir.path(),
            "nf",
            "echo 'ERROR: [youtube] jNQXAC9IVRw: No video formats found!; please report this issue' >&2; exit 1",
        );
        assert_eq!(
            run(&s, &YoutubeAuth::Off).await,
            ProbeResult::Failed(crate::messages::mx().probe_no_formats.into())
        );
    }

    #[tokio::test]
    async fn probe_times_out() {
        let dir = tempfile::tempdir().unwrap();
        let slow = fake(dir.path(), "slow", "sleep 5");
        let r = probe_with(
            "/bin/sh",
            &[&slow],
            &YoutubeAuth::Off,
            Duration::from_millis(50),
        )
        .await;
        assert_eq!(
            r,
            ProbeResult::Failed(crate::messages::mx().probe_timeout.into())
        );
    }
}
