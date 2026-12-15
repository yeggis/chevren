//! The YouTube session in the window: pure decisions (tested), the settings
//! section's form and the one-time question after a "sign in" block.
//!
//! Nothing here blocks the UI thread: profile discovery, the "Dene" probe and
//! the `app.toml` writes run on their own threads and report through
//! channels. Profile paths stay inside [`YoutubeAuth`]; the UI shows labels.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::SystemTime;

use eframe::egui;

use super::session::Command;
use super::text;
use crate::app_settings::AppSettings;
use crate::events::RunEvent;
use crate::source::auth::{self, ProbeResult, YoutubeAuth};
use crate::source::browsers::{self, BrowserFamily, BrowserProfile};

// ---------------------------------------------------------------------------
// Pure logic (unit tested)
// ---------------------------------------------------------------------------

/// What a "sign in" block leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInAction {
    /// Ask once whether to use a browser session.
    Ask,
    /// Only the error line (already asked, or no profile to offer).
    StripOnly,
    /// A session is on and YouTube still blocks.
    SessionFailed,
}

pub fn sign_in_action(s: &AppSettings, has_profiles: bool) -> SignInAction {
    if s.youtube != YoutubeAuth::Off {
        SignInAction::SessionFailed
    } else if s.youtube_asked || !has_profiles {
        SignInAction::StripOnly
    } else {
        SignInAction::Ask
    }
}

/// The error line for a block: the plain one, or "the session did not help".
pub fn sign_in_error_text(session_on: bool) -> &'static str {
    if session_on {
        text::tx().yt_session_failed
    } else {
        crate::messages::mx().err_yt_sign_in
    }
}

/// The error lines that mean "YouTube wants a sign-in", in both interface
/// languages: a message made under one language stays recognised after the
/// language changes.
pub fn sign_in_texts() -> [&'static str; 4] {
    [
        crate::messages::TR.err_yt_sign_in,
        crate::messages::EN.err_yt_sign_in,
        text::TR.yt_session_failed,
        text::EN.yt_session_failed,
    ]
}

/// Error lines that Settings can fix (the launcher adds a Settings button).
pub fn is_sign_in_text(message: &str) -> bool {
    sign_in_texts().contains(&message)
}

/// How long a failed embedded load waits for the block check before the
/// user sees the load error.
pub const LOAD_PROBE_LIMIT: std::time::Duration = std::time::Duration::from_secs(8);

/// After a failed embedded load, ask yt-dlp why: only for YouTube links.
pub fn should_probe(input: &str, load_failed: bool) -> bool {
    load_failed && crate::source::youtube::video_id_from_url(input).is_some()
}

/// A locked cookie store: the "close the browser" hint is only true (and only
/// shown) on Windows, where an open Chromium browser holds its cookies; on
/// other systems it reads as a plain failure.
pub fn cookie_locked_text(windows: bool) -> String {
    if windows {
        text::tx().yt_cookie_locked.into()
    } else {
        text::yt_probe_failed(crate::messages::mx().probe_failed)
    }
}

/// The run event a probe result leads to (only a block is news).
pub fn event_for_probe(r: &ProbeResult) -> Option<RunEvent> {
    matches!(r, ProbeResult::SignInRequired).then_some(RunEvent::SignInRequired)
}

/// One line for the "Dene" result. `Failed` texts are already scrubbed.
pub fn probe_text(r: &ProbeResult) -> String {
    match r {
        ProbeResult::Ok => text::tx().yt_probe_ok.into(),
        ProbeResult::SignInRequired => text::tx().yt_probe_sign_in.into(),
        ProbeResult::YtDlpMissing => text::tx().yt_probe_ytdlp_missing.into(),
        ProbeResult::CookieLocked => cookie_locked_text(cfg!(windows)),
        ProbeResult::Failed(why) => {
            let line = why.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
            let short: String = line.trim().chars().take(140).collect();
            text::yt_probe_failed(&short)
        }
    }
}

/// The answer "Kullan": the settings to save and the command to send again.
pub fn accept_sign_in(
    cur: &AppSettings,
    auth: YoutubeAuth,
    last_open: Option<&Command>,
) -> (AppSettings, Option<Command>) {
    let mut s = cur.clone();
    s.youtube = auth;
    s.youtube_asked = true;
    (s, last_open.cloned())
}

/// The answer "Hayır": only remember that it was asked.
pub fn decline_sign_in(cur: &AppSettings) -> AppSettings {
    let mut s = cur.clone();
    s.youtube_asked = true;
    s
}

/// A cookies.txt path as a session, or why it cannot be used.
pub fn file_candidate(path: &str) -> Result<YoutubeAuth, &'static str> {
    let a = YoutubeAuth::CookiesFile {
        path: PathBuf::from(path.trim()),
    };
    a.validate()
        .map(|()| a)
        .map_err(|_| text::tx().set_yt_bad_path)
}

/// Why a browser may not work yet: a hint on every entry that no live trial
/// has proven.
/// A working trial in this session lifts the hint.
pub fn untested_tip(p: &BrowserProfile, tried_ok: bool) -> Option<&'static str> {
    (!p.tested && !tried_ok).then(|| text::tx().set_yt_untested)
}

/// Identity of a session for the trial table: a changed profile or path is a
/// different key, so an old result never sticks to a new choice. Internal
/// only; never shown.
pub fn auth_key(a: &YoutubeAuth) -> String {
    format!("{a:?}")
}

/// Label of a hand-added folder: one entry per folder (the last path
/// component only, never the full path).
pub fn custom_label(profile_path: &str) -> String {
    let name = Path::new(profile_path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!("{}: {name}", crate::messages::custom_folder_label())
}

/// A saved auth that came from "Not in the list?" (its stored label is the
/// custom-folder label in either interface language).
fn is_custom_auth(a: &YoutubeAuth) -> bool {
    matches!(a, YoutubeAuth::Browser { label, profile: Some(_), .. }
        if label == crate::messages::TR_CUSTOM_FOLDER || label == crate::messages::EN_CUSTOM_FOLDER)
}

/// "2 dk önce denendi": how long ago a trial was, from the real trial time.
/// `now` is passed in so the text can be tested.
pub fn tried_ago_text(now: SystemTime, at: SystemTime) -> String {
    let secs = now.duration_since(at).map_or(0, |d| d.as_secs());
    text::yt_tried_ago(secs)
}

/// A browser of the list: its profiles are indices into the profile list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// "Zen", "Firefox (Flatpak)".
    pub name: String,
    pub profiles: Vec<usize>,
}

/// A list label split into the browser and the profile (`"Zen · Default"`).
pub fn label_parts(label: &str) -> (&str, &str) {
    label.split_once(" · ").unwrap_or((label, ""))
}

/// The list grouped by browser, in order of first appearance.
pub fn group_profiles(list: &[BrowserProfile]) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    for (i, p) in list.iter().enumerate() {
        let name = label_parts(&p.label).0;
        match out.iter_mut().find(|g| g.name == name) {
            Some(g) => g.profiles.push(i),
            None => out.push(Group {
                name: name.to_string(),
                profiles: vec![i],
            }),
        }
    }
    out
}

/// "Firefox ailesi" / "Chromium ailesi".
pub fn family_name(f: BrowserFamily) -> &'static str {
    match f {
        BrowserFamily::Firefox => text::tx().set_yt_family_firefox,
        BrowserFamily::Chromium => text::tx().set_yt_family_chromium,
    }
}

/// The list entry of a hand-added folder.
fn custom_entry(auth: YoutubeAuth, path: &str, firefox: bool) -> BrowserProfile {
    let label = custom_label(path);
    BrowserProfile {
        browser: label.clone(),
        label,
        auth,
        family: if firefox {
            BrowserFamily::Firefox
        } else {
            BrowserFamily::Chromium
        },
        profile_count: 1,
        tested: false,
    }
}

/// The saved browser session among the found profiles; a saved one that is
/// no longer found is added so the list still shows it.
pub fn select_saved(profiles: &mut Vec<BrowserProfile>, saved: &YoutubeAuth) -> usize {
    let YoutubeAuth::Browser { label, browser, .. } = saved else {
        return 0;
    };
    if let Some(i) = profiles.iter().position(|p| &p.auth == saved) {
        return i;
    }
    if is_custom_auth(saved)
        && let YoutubeAuth::Browser {
            browser,
            profile: Some(path),
            ..
        } = saved
    {
        profiles.push(custom_entry(saved.clone(), path, browser == "firefox"));
        return profiles.len() - 1;
    }
    let label = if label.is_empty() { browser } else { label };
    profiles.push(BrowserProfile::basic(label.clone(), saved.clone()));
    profiles.len() - 1
}

fn home_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf())
}

fn discover_profiles() -> Vec<BrowserProfile> {
    home_dir()
        .map(|h| browsers::discover(&h))
        .unwrap_or_default()
}

/// Runs `f` on its own thread; the receiver gets the value and a repaint.
fn background<T: Send + 'static>(
    ctx: &egui::Context,
    f: impl FnOnce() -> T + Send + 'static,
) -> Receiver<T> {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(f());
        ctx.request_repaint();
    });
    rx
}

/// Writes `app.toml` on a thread: the file is re-read first so nothing else
/// in it is lost; a broken file is not overwritten. `true` when written.
pub fn save_in_background(
    ctx: &egui::Context,
    path: PathBuf,
    edit: impl FnOnce(&AppSettings) -> AppSettings + Send + 'static,
) -> Receiver<bool> {
    background(ctx, move || {
        AppSettings::load(&path)
            .ok()
            .is_some_and(|cur| edit(&cur).save(&path).is_ok())
    })
}

// ---------------------------------------------------------------------------
// Settings section (drawn by `screens::settings::youtube`)
// ---------------------------------------------------------------------------

enum Profiles {
    NotLoaded,
    Loading(Receiver<Vec<BrowserProfile>>),
    Loaded(Vec<BrowserProfile>),
}

/// One finished trial of a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attempt {
    pub at: SystemTime,
    pub result: ProbeResult,
}

/// The "YouTube oturumu" section's state.
pub struct YoutubeForm {
    profiles: Profiles,
    attempts: HashMap<String, Attempt>,
    probe: Option<(String, Receiver<(ProbeResult, SystemTime)>)>,
    /// The typed profile folder of "Listede yok mu?" and why it was refused.
    pub folder: String,
    pub folder_err: Option<&'static str>,
    /// The typed cookies.txt path.
    pub file_path: String,
    pub file_err: Option<&'static str>,
    /// The profile menu open for this browser (index into the groups).
    pub menu: Option<usize>,
    /// The saved session the form was filled from.
    saved: YoutubeAuth,
}

impl Default for YoutubeForm {
    fn default() -> Self {
        YoutubeForm {
            profiles: Profiles::NotLoaded,
            attempts: HashMap::new(),
            probe: None,
            folder: String::new(),
            folder_err: None,
            file_path: String::new(),
            file_err: None,
            menu: None,
            saved: YoutubeAuth::Off,
        }
    }
}

impl YoutubeForm {
    /// The page was (re)opened: start from what is saved and look again.
    pub fn reset(&mut self, saved: &YoutubeAuth) {
        *self = YoutubeForm {
            file_path: match saved {
                YoutubeAuth::CookiesFile { path } => path.display().to_string(),
                _ => String::new(),
            },
            saved: saved.clone(),
            ..Default::default()
        };
    }

    /// A finished list and trials for a picture of the page.
    pub fn preset(
        list: Vec<BrowserProfile>,
        attempts: Vec<(String, Attempt)>,
        saved: &YoutubeAuth,
    ) -> Self {
        let mut f = YoutubeForm::default();
        f.reset(saved);
        f.profiles = Profiles::Loaded(list);
        f.attempts = attempts.into_iter().collect();
        f
    }

    /// The saved session changed (a save landed).
    pub fn saved(&mut self, saved: &YoutubeAuth) {
        self.saved = saved.clone();
    }

    /// Takes in finished background work; starts the browser scan once.
    pub fn poll(&mut self, ctx: &egui::Context) {
        if matches!(self.profiles, Profiles::NotLoaded) {
            self.profiles = Profiles::Loading(background(ctx, discover_profiles));
        }
        if let Profiles::Loading(rx) = &self.profiles {
            match rx.try_recv() {
                Ok(mut list) => {
                    select_saved(&mut list, &self.saved);
                    self.profiles = Profiles::Loaded(list);
                }
                Err(TryRecvError::Disconnected) => self.profiles = Profiles::Loaded(Vec::new()),
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some((key, rx)) = &self.probe {
            let result = match rx.try_recv() {
                Ok(r) => Some(r),
                Err(TryRecvError::Disconnected) => Some((
                    ProbeResult::Failed(crate::messages::mx().probe_failed.into()),
                    SystemTime::now(),
                )),
                Err(TryRecvError::Empty) => None,
            };
            if let Some((result, at)) = result {
                self.attempts.insert(key.clone(), Attempt { at, result });
                self.probe = None;
            }
        }
    }

    /// The found browser sessions; `None` while the scan runs.
    pub fn list(&self) -> Option<&[BrowserProfile]> {
        match &self.profiles {
            Profiles::Loaded(l) => Some(l),
            _ => None,
        }
    }

    pub fn attempt(&self, key: &str) -> Option<&Attempt> {
        self.attempts.get(key)
    }

    /// A trial is running (only one at a time).
    pub fn testing(&self) -> bool {
        self.probe.is_some()
    }

    pub fn testing_key(&self, key: &str) -> bool {
        self.probe.as_ref().is_some_and(|(k, _)| k == key)
    }

    /// Starts the one-request trial of `auth` on its own thread.
    pub fn start_probe(&mut self, ctx: &egui::Context, key: &str, auth: YoutubeAuth) {
        if self.probe.is_some() {
            return;
        }
        let rx = background(ctx, move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build();
            let r = match rt {
                Ok(rt) => rt.block_on(auth::probe(&auth)),
                Err(_) => ProbeResult::Failed(crate::messages::mx().probe_start_failed.into()),
            };
            (r, SystemTime::now())
        });
        self.probe = Some((key.to_string(), rx));
    }

    /// "Ekle": the typed folder becomes a list entry. Returns the session to
    /// select; a refusal is kept in `folder_err`.
    pub fn add_folder(&mut self) -> Option<YoutubeAuth> {
        let Profiles::Loaded(list) = &mut self.profiles else {
            return None;
        };
        let dir = PathBuf::from(self.folder.trim());
        match browsers::custom_profile(&dir) {
            Err(e) => {
                self.folder_err = Some(e.message());
                None
            }
            Ok(auth) => {
                self.folder_err = None;
                self.folder.clear();
                if !list.iter().any(|p| p.auth == auth)
                    && let YoutubeAuth::Browser {
                        browser,
                        profile: Some(path),
                        ..
                    } = &auth
                {
                    list.push(custom_entry(auth.clone(), path, browser == "firefox"));
                }
                Some(auth)
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The one-time question
// ---------------------------------------------------------------------------

/// The answer to the question.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Use(YoutubeAuth),
    No,
    /// Esc or a click outside: closes without remembering anything.
    Dismiss,
}

enum Flow {
    Idle,
    /// Reading `app.toml` and the browser list, off the UI thread.
    Looking(Receiver<(Option<AppSettings>, Vec<BrowserProfile>)>),
    Asking {
        profiles: Vec<BrowserProfile>,
        selected: usize,
    },
}

/// A block's follow-up: the error text, and the question (at most once at a
/// time, so a second `SignInRequired` never opens a second dialog).
pub struct SignInFlow {
    flow: Flow,
    /// The next `Error` is the block's: its text depends on whether a
    /// session was on (`Some(true)`).
    rewrite_next: Option<bool>,
    save: Option<Receiver<bool>>,
}

impl Default for SignInFlow {
    fn default() -> Self {
        SignInFlow {
            flow: Flow::Idle,
            rewrite_next: None,
            save: None,
        }
    }
}

impl SignInFlow {
    /// A run (or an embedded load) met the block.
    pub fn on_sign_in_required(&mut self, ctx: &egui::Context, app_path: &Path) {
        self.rewrite_next = Some(auth::current() != YoutubeAuth::Off);
        if !matches!(self.flow, Flow::Idle) {
            return;
        }
        let path = app_path.to_path_buf();
        self.flow = Flow::Looking(background(ctx, move || {
            let s = AppSettings::load(&path).ok();
            // The browser list is only needed when the question may be asked.
            let ask = s
                .as_ref()
                .is_some_and(|s| s.youtube == YoutubeAuth::Off && !s.youtube_asked);
            let profiles = if ask { discover_profiles() } else { Vec::new() };
            (s, profiles)
        }));
    }

    /// The block's error line replaces the next error's text.
    pub fn rewrite(&mut self, e: RunEvent) -> RunEvent {
        match (e, self.rewrite_next.take()) {
            (RunEvent::Error { .. }, Some(on)) => RunEvent::Error {
                message: sign_in_error_text(on).to_string(),
            },
            (e, pending) => {
                // Anything else leaves the mark for the error that follows.
                if !matches!(e, RunEvent::SignInRequired) {
                    self.rewrite_next = pending;
                }
                e
            }
        }
    }

    pub fn is_open(&self) -> bool {
        matches!(self.flow, Flow::Asking { .. })
    }

    /// A background save of the answer ended: `Some(false)` when it failed.
    pub fn poll_save(&mut self) -> Option<bool> {
        let rx = self.save.as_ref()?;
        match rx.try_recv() {
            Ok(ok) => {
                self.save = None;
                Some(ok)
            }
            Err(TryRecvError::Disconnected) => {
                self.save = None;
                Some(false)
            }
            Err(TryRecvError::Empty) => None,
        }
    }

    pub fn saving(&mut self, rx: Receiver<bool>) {
        self.save = Some(rx);
    }

    /// Once per frame: takes in the lookup, shows the question, returns the answer.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<Answer> {
        if let Flow::Looking(rx) = &self.flow {
            match rx.try_recv() {
                Ok((s, profiles)) => {
                    let ask = s.as_ref().is_some_and(|s| {
                        sign_in_action(s, !profiles.is_empty()) == SignInAction::Ask
                    });
                    self.flow = if ask {
                        Flow::Asking {
                            profiles,
                            selected: 0,
                        }
                    } else {
                        Flow::Idle
                    };
                }
                Err(TryRecvError::Disconnected) => self.flow = Flow::Idle,
                Err(TryRecvError::Empty) => {}
            }
        }
        let Flow::Asking { profiles, selected } = &mut self.flow else {
            return None;
        };
        let label = profiles
            .get(*selected)
            .map_or_else(String::new, |p| p.label.clone());
        let (mut yes, mut no) = (false, false);
        let m = egui::Modal::new(egui::Id::new("yt-sign-in")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.label(text::section(text::tx().yt_ask_title));
            ui.add_space(4.0);
            ui.label(text::yt_ask_body(&label));
            ui.add_space(8.0);
            egui::ComboBox::from_id_salt("yt-ask-profile")
                .selected_text(&label)
                .width(320.0)
                .show_ui(ui, |ui| {
                    for (i, p) in profiles.iter().enumerate() {
                        ui.selectable_value(selected, i, &p.label);
                    }
                });
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                yes = ui.button(text::tx().yt_ask_yes).clicked();
                no = ui.button(text::tx().yt_ask_no).clicked();
            });
        });
        let answer = if yes {
            profiles.get(*selected).map(|p| Answer::Use(p.auth.clone()))
        } else if no {
            Some(Answer::No)
        } else if m.should_close() {
            Some(Answer::Dismiss)
        } else {
            None
        };
        if answer.is_some() {
            self.flow = Flow::Idle;
        }
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zen() -> YoutubeAuth {
        YoutubeAuth::Browser {
            browser: "firefox".into(),
            profile: Some("/home/u/.config/zen/x.Default".into()),
            label: "Zen".into(),
        }
    }

    #[test]
    fn ask_once_rules() {
        let off = AppSettings::default();
        assert_eq!(sign_in_action(&off, true), SignInAction::Ask);
        assert_eq!(sign_in_action(&off, false), SignInAction::StripOnly);
        let asked = AppSettings {
            youtube_asked: true,
            ..Default::default()
        };
        assert_eq!(sign_in_action(&asked, true), SignInAction::StripOnly);
        assert_eq!(sign_in_action(&asked, false), SignInAction::StripOnly);
        for asked in [false, true] {
            let on = AppSettings {
                youtube: zen(),
                youtube_asked: asked,
                ..Default::default()
            };
            assert_eq!(sign_in_action(&on, true), SignInAction::SessionFailed);
            assert_eq!(sign_in_action(&on, false), SignInAction::SessionFailed);
        }
    }

    fn open(input: &str) -> Command {
        Command::Open {
            input: input.into(),
            from: Some("en".into()),
            to: None,
            pin_model: None,
            refresh: false,
            refresh_whisper: false,
            start_secs: 42,
        }
    }

    #[test]
    fn accept_saves_and_reopens_same_command() {
        let cur = AppSettings {
            default_to: Some("tr".into()),
            ..Default::default()
        };
        let last = open("https://youtu.be/jNQXAC9IVRw");
        let (saved, again) = accept_sign_in(&cur, zen(), Some(&last));
        assert_eq!(saved.youtube, zen());
        assert!(saved.youtube_asked);
        assert_eq!(
            saved.default_to.as_deref(),
            Some("tr"),
            "other settings stay"
        );
        assert_eq!(again, Some(last));
        assert_eq!(accept_sign_in(&cur, zen(), None).1, None);
        let no = decline_sign_in(&cur);
        assert!(no.youtube_asked);
        assert_eq!(no.youtube, YoutubeAuth::Off);
    }

    #[test]
    fn should_probe_only_for_youtube_failures() {
        let yt = "https://www.youtube.com/watch?v=jNQXAC9IVRw";
        assert!(should_probe(yt, true));
        assert!(should_probe("https://youtu.be/jNQXAC9IVRw", true));
        assert!(!should_probe(yt, false));
        assert!(!should_probe("/home/u/video.mp4", true));
        assert!(!should_probe("https://example.com/v.mp4", true));
    }

    #[test]
    fn the_load_check_is_shorter_than_the_settings_test() {
        assert_eq!(LOAD_PROBE_LIMIT, std::time::Duration::from_secs(8));
        assert!(LOAD_PROBE_LIMIT < auth::PROBE_LIMIT);
    }

    #[test]
    fn only_a_block_becomes_an_event() {
        assert_eq!(
            event_for_probe(&ProbeResult::SignInRequired),
            Some(RunEvent::SignInRequired)
        );
        for r in [
            ProbeResult::Ok,
            ProbeResult::YtDlpMissing,
            ProbeResult::CookieLocked,
            ProbeResult::Failed("x".into()),
        ] {
            assert_eq!(event_for_probe(&r), None);
        }
    }

    #[test]
    fn probe_result_texts() {
        assert_eq!(probe_text(&ProbeResult::Ok), "Çalışıyor");
        assert_eq!(
            probe_text(&ProbeResult::SignInRequired),
            "YouTube hâlâ giriş istiyor"
        );
        assert_eq!(probe_text(&ProbeResult::YtDlpMissing), "yt-dlp bulunamadı");
        let t = probe_text(&ProbeResult::Failed("ağ yok\nikinci satır".into()));
        assert_eq!(t, "Olmadı: ağ yok");
        let long = probe_text(&ProbeResult::Failed("a".repeat(500)));
        assert!(long.chars().count() < 160);
        // No profile path in any of them: the results come scrubbed, and the
        // texts add nothing but their own words.
        for r in [
            ProbeResult::Ok,
            ProbeResult::SignInRequired,
            ProbeResult::YtDlpMissing,
            ProbeResult::CookieLocked,
            ProbeResult::Failed(crate::messages::mx().probe_failed.into()),
        ] {
            assert!(!probe_text(&r).contains('/'));
        }
    }

    #[test]
    fn file_candidate_needs_an_absolute_clean_path() {
        let abs = if cfg!(windows) {
            r"C:\u\cookies.txt"
        } else {
            "/u/cookies.txt"
        };
        assert_eq!(
            file_candidate(abs),
            Ok(YoutubeAuth::CookiesFile { path: abs.into() })
        );
        for bad in ["cookies.txt", "", "/a/../b"] {
            assert_eq!(file_candidate(bad), Err(text::tx().set_yt_bad_path));
        }
    }

    #[test]
    fn cookie_lock_hint_is_shown_only_on_windows() {
        let _g = crate::i18n::test_lock(crate::i18n::Lang::Tr);
        assert_eq!(cookie_locked_text(true), "Tarayıcıyı kapatıp yeniden dene");
        assert!(cookie_locked_text(false).starts_with("Olmadı"));
        assert!(!probe_text(&ProbeResult::CookieLocked).is_empty());
    }

    #[test]
    fn tried_ago_text() {
        use std::time::Duration;
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let ago = |s: u64| super::tried_ago_text(now, now - Duration::from_secs(s));
        {
            let _g = crate::i18n::test_lock(crate::i18n::Lang::Tr);
            assert_eq!(ago(120), "2 dk önce denendi");
            assert_eq!(ago(5), "az önce denendi");
            assert_eq!(ago(3 * 3600), "3 sa önce denendi");
            assert_eq!(ago(2 * 86_400), "2 gün önce denendi");
        }
        let _g = crate::i18n::test_lock(crate::i18n::Lang::En);
        assert_eq!(ago(120), "tried 2 min ago");
        assert_eq!(ago(5), "tried just now");
        // A clock that went backwards reads as "just now", never panics.
        assert_eq!(
            super::tried_ago_text(now - Duration::from_secs(9), now),
            "tried just now"
        );
    }

    #[test]
    fn untested_browser_has_tip() {
        let mut p = BrowserProfile::basic("Helium", zen());
        assert!(!p.tested);
        assert_eq!(untested_tip(&p, false), Some(text::tx().set_yt_untested));
        assert_eq!(
            untested_tip(&p, true),
            None,
            "a working trial lifts the hint"
        );
        p.tested = true;
        assert_eq!(untested_tip(&p, false), None);
    }

    #[test]
    fn profiles_group_by_browser() {
        let mk = |label: &str| BrowserProfile::basic(label, zen());
        let list = vec![
            mk("Zen · Default (release)"),
            mk("Firefox · a"),
            mk("Zen · Default (alpha)"),
            mk("Firefox (Flatpak) · a"),
        ];
        let g = group_profiles(&list);
        assert_eq!(g.len(), 3);
        assert_eq!(g[0].profiles, vec![0, 2]);
        assert_eq!(g[1].name, "Firefox");
        assert_eq!(g[2].name, "Firefox (Flatpak)");
        assert_eq!(label_parts("Zen · Default"), ("Zen", "Default"));
        assert_eq!(label_parts("Brave"), ("Brave", ""));
    }

    #[test]
    fn a_refused_folder_adds_nothing_and_says_why() {
        let mut f = YoutubeForm::preset(Vec::new(), Vec::new(), &YoutubeAuth::Off);
        f.folder = "relative/dir".into();
        assert_eq!(f.add_folder(), None);
        assert!(f.folder_err.is_some());
        assert!(f.list().unwrap().is_empty());
    }

    #[test]
    fn a_saved_custom_folder_restores_with_the_same_label_and_stays_apart() {
        let _g = crate::i18n::test_lock(crate::i18n::Lang::Tr);
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        for d in [&a, &b] {
            std::fs::write(d.path().join("cookies.sqlite"), b"").unwrap();
        }
        let mut f = YoutubeForm::preset(Vec::new(), Vec::new(), &YoutubeAuth::Off);
        f.folder = a.path().display().to_string();
        let first = f.add_folder().unwrap();
        f.folder = b.path().display().to_string();
        f.add_folder().unwrap();
        let list = f.list().unwrap().to_vec();
        assert_eq!(group_profiles(&list).len(), 2, "one group per folder");
        // After a restart the saved session is re-added by `select_saved`.
        let mut fresh = Vec::new();
        select_saved(&mut fresh, &first);
        assert_eq!(fresh[0].label, list[0].label);
        assert_eq!(fresh[0].family, list[0].family);
        assert!(!fresh[0].label.contains('/'), "only the folder name shows");
    }

    #[test]
    fn trials_are_keyed_by_the_session_not_the_label() {
        let other = YoutubeAuth::Browser {
            browser: "firefox".into(),
            profile: Some("/home/u/.config/zen/y.Other".into()),
            label: "Zen".into(),
        };
        assert_ne!(auth_key(&zen()), auth_key(&other));
        assert_eq!(auth_key(&zen()), auth_key(&zen()));
    }

    #[test]
    fn a_good_folder_joins_the_list_once() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("cookies.sqlite"), b"").unwrap();
        let mut f = YoutubeForm::preset(Vec::new(), Vec::new(), &YoutubeAuth::Off);
        f.folder = d.path().display().to_string();
        let a = f.add_folder().expect("accepted");
        assert!(matches!(&a, YoutubeAuth::Browser { browser, .. } if browser == "firefox"));
        assert_eq!(f.list().unwrap().len(), 1);
        assert_eq!(f.list().unwrap()[0].family, BrowserFamily::Firefox);
        assert!(f.folder.is_empty() && f.folder_err.is_none());
        f.folder = d.path().display().to_string();
        f.add_folder();
        assert_eq!(f.list().unwrap().len(), 1, "same folder is listed once");
    }

    #[test]
    fn a_saved_profile_that_vanished_is_still_listed() {
        let mut list = vec![BrowserProfile::basic(
            "Brave",
            YoutubeAuth::Browser {
                browser: "brave".into(),
                profile: None,
                label: "Brave".into(),
            },
        )];
        let first = list[0].auth.clone();
        assert_eq!(select_saved(&mut list, &first), 0);
        assert_eq!(select_saved(&mut list, &zen()), 1);
        assert_eq!(list[1].label, "Zen");
        assert_eq!(list.len(), 2);
    }

    #[test]
    fn the_block_rewrites_only_the_next_error() {
        let mut f = SignInFlow::default();
        let err = |m: &str| RunEvent::Error { message: m.into() };
        // Nothing marked: errors pass through.
        assert_eq!(f.rewrite(err("başka")), err("başka"));
        f.rewrite_next = Some(true);
        // Other events leave the mark for the error.
        assert_eq!(f.rewrite(RunEvent::FirstSub), RunEvent::FirstSub);
        assert_eq!(
            f.rewrite(err("video yüklenemedi")),
            err(text::tx().yt_session_failed)
        );
        assert_eq!(f.rewrite(err("sonraki")), err("sonraki"));
        f.rewrite_next = Some(false);
        assert_eq!(
            f.rewrite(err("x")),
            err(crate::messages::mx().err_yt_sign_in)
        );
        assert!(is_sign_in_text(crate::messages::mx().err_yt_sign_in));
        assert!(is_sign_in_text(text::tx().yt_session_failed));
        assert!(!is_sign_in_text("başka"));
    }

    #[test]
    fn sign_in_text_detected_in_both_languages() {
        assert!(is_sign_in_text(crate::messages::TR.err_yt_sign_in));
        assert!(is_sign_in_text(crate::messages::EN.err_yt_sign_in));
        assert!(is_sign_in_text(text::TR.yt_session_failed));
        assert!(is_sign_in_text(text::EN.yt_session_failed));
        assert!(!is_sign_in_text("başka bir hata"));
        // A message made in one language is still recognised in the other.
        let _g = crate::i18n::test_lock(crate::i18n::Lang::En);
        assert!(is_sign_in_text(crate::messages::TR.err_yt_sign_in));
    }
}
