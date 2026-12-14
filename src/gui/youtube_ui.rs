//! The YouTube session in the window: pure decisions (tested), the settings
//! section's form and the one-time question after a "sign in" block.
//!
//! Nothing here blocks the UI thread: profile discovery, the "Dene" probe and
//! the `app.toml` writes run on their own threads and report through
//! channels. Profile paths stay inside [`YoutubeAuth`]; the UI shows labels.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use eframe::egui::{self, RichText};

use super::session::Command;
use super::text;
use super::theme::Tokens;
use crate::app_settings::AppSettings;
use crate::events::RunEvent;
use crate::source::auth::{self, ProbeResult, YoutubeAuth};
use crate::source::browsers::{self, BrowserProfile};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Off,
    Browser,
    File,
}

pub fn kind_of(a: &YoutubeAuth) -> Kind {
    match a {
        YoutubeAuth::Off => Kind::Off,
        YoutubeAuth::Browser { .. } => Kind::Browser,
        YoutubeAuth::CookiesFile { .. } => Kind::File,
    }
}

/// What the form's choice stands for, or why it cannot be used.
pub fn candidate(
    kind: Kind,
    profiles: &[BrowserProfile],
    selected: usize,
    path: &str,
) -> Result<YoutubeAuth, &'static str> {
    match kind {
        Kind::Off => Ok(YoutubeAuth::Off),
        Kind::Browser => profiles
            .get(selected)
            .map(|p| p.auth.clone())
            .ok_or(text::tx().set_yt_no_profiles),
        Kind::File => {
            let a = YoutubeAuth::CookiesFile {
                path: PathBuf::from(path.trim()),
            };
            a.validate()
                .map(|()| a)
                .map_err(|_| text::tx().set_yt_bad_path)
        }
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
    let label = if label.is_empty() { browser } else { label };
    profiles.push(BrowserProfile {
        label: label.clone(),
        auth: saved.clone(),
    });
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
// Settings section
// ---------------------------------------------------------------------------

enum Profiles {
    NotLoaded,
    Loading(Receiver<Vec<BrowserProfile>>),
    Loaded(Vec<BrowserProfile>),
}

enum Probe {
    Idle,
    Running(Receiver<ProbeResult>),
    Done(String, bool),
}

/// The "YouTube oturumu" section's state.
pub struct YoutubeForm {
    kind: Kind,
    profiles: Profiles,
    selected: usize,
    path: String,
    probe: Probe,
    bad: Option<&'static str>,
    /// The saved session the form was filled from (to know "unsaved").
    saved: YoutubeAuth,
}

impl Default for YoutubeForm {
    fn default() -> Self {
        YoutubeForm {
            kind: Kind::Off,
            profiles: Profiles::NotLoaded,
            selected: 0,
            path: String::new(),
            probe: Probe::Idle,
            bad: None,
            saved: YoutubeAuth::Off,
        }
    }
}

impl YoutubeForm {
    /// The page was (re)opened: start from what is saved and look again.
    pub fn reset(&mut self, saved: &YoutubeAuth) {
        *self = YoutubeForm {
            kind: kind_of(saved),
            path: match saved {
                YoutubeAuth::CookiesFile { path } => path.display().to_string(),
                _ => String::new(),
            },
            saved: saved.clone(),
            ..Default::default()
        };
    }

    /// The saved session changed (a save landed).
    pub fn saved(&mut self, saved: &YoutubeAuth) {
        self.saved = saved.clone();
    }

    fn poll(&mut self) {
        if let Profiles::Loading(rx) = &self.profiles {
            match rx.try_recv() {
                Ok(mut list) => {
                    self.selected = select_saved(&mut list, &self.saved);
                    self.profiles = Profiles::Loaded(list);
                }
                Err(TryRecvError::Disconnected) => self.profiles = Profiles::Loaded(Vec::new()),
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Probe::Running(rx) = &self.probe {
            match rx.try_recv() {
                Ok(r) => {
                    let ok = r == ProbeResult::Ok;
                    self.probe = Probe::Done(probe_text(&r), ok);
                }
                Err(TryRecvError::Disconnected) => {
                    self.probe = Probe::Done(
                        text::yt_probe_failed(crate::messages::mx().probe_failed),
                        false,
                    );
                }
                Err(TryRecvError::Empty) => {}
            }
        }
    }

    /// Draws the section; returns the session to save when "Kaydet" is pressed.
    pub fn show(&mut self, ui: &mut egui::Ui, t: &Tokens, locked: bool) -> Option<YoutubeAuth> {
        let ctx = ui.ctx().clone();
        self.poll();
        if matches!(self.profiles, Profiles::NotLoaded) {
            self.profiles = Profiles::Loading(background(&ctx, discover_profiles));
        }
        let mut changed = false;
        ui.add_enabled_ui(!locked, |ui| {
            ui.horizontal(|ui| {
                for (k, name) in [
                    (Kind::Off, text::tx().set_yt_off),
                    (Kind::Browser, text::tx().set_yt_browser),
                    (Kind::File, text::tx().set_yt_file),
                ] {
                    changed |= ui.selectable_value(&mut self.kind, k, name).changed();
                }
            });
            ui.add_space(8.0);
            match self.kind {
                Kind::Off => {}
                Kind::Browser => match &self.profiles {
                    Profiles::Loaded(list) if !list.is_empty() => {
                        let cur = list.get(self.selected).map_or("", |p| p.label.as_str());
                        egui::ComboBox::from_id_salt("yt-profile")
                            .selected_text(cur)
                            .width(320.0)
                            .show_ui(ui, |ui| {
                                for (i, p) in list.iter().enumerate() {
                                    changed |= ui
                                        .selectable_value(&mut self.selected, i, &p.label)
                                        .changed();
                                }
                            });
                    }
                    Profiles::Loaded(_) => {
                        ui.label(RichText::new(text::tx().set_yt_no_profiles).color(t.text2));
                    }
                    _ => {
                        ui.label(RichText::new(text::tx().set_yt_profiles_loading).color(t.text2));
                    }
                },
                Kind::File => {
                    changed |= ui
                        .add(
                            egui::TextEdit::singleline(&mut self.path)
                                .hint_text(text::tx().set_yt_path_hint)
                                .desired_width(420.0),
                        )
                        .changed();
                }
            }
        });
        if changed {
            self.probe = Probe::Idle;
        }
        let list: &[BrowserProfile] = match &self.profiles {
            Profiles::Loaded(l) => l,
            _ => &[],
        };
        let cand = candidate(self.kind, list, self.selected, &self.path);
        self.bad = cand
            .as_ref()
            .err()
            .copied()
            .filter(|_| self.kind == Kind::File && !self.path.trim().is_empty());
        if let Some(b) = self.bad {
            ui.label(RichText::new(b).color(t.danger));
        }
        ui.add_space(8.0);
        let mut to_save = None;
        ui.horizontal(|ui| {
            let running = matches!(self.probe, Probe::Running(_));
            let usable = cand.as_ref().ok().filter(|_| !locked);
            if ui
                .add_enabled(
                    usable.is_some() && !running,
                    egui::Button::new(text::tx().set_yt_test),
                )
                .clicked()
                && let Some(a) = usable.cloned()
            {
                self.probe = Probe::Running(background(&ctx, move || {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build();
                    match rt {
                        Ok(rt) => rt.block_on(auth::probe(&a)),
                        Err(_) => {
                            ProbeResult::Failed(crate::messages::mx().probe_start_failed.into())
                        }
                    }
                }));
            }
            let dirty = usable.is_some_and(|a| *a != self.saved);
            if ui
                .add_enabled(dirty, egui::Button::new(text::tx().set_yt_save))
                .clicked()
            {
                to_save = usable.cloned();
            }
        });
        // Own line: long texts wrap inside the card instead of widening it.
        match &self.probe {
            Probe::Running(_) => {
                ui.label(RichText::new(text::tx().set_yt_testing).color(t.text2));
            }
            Probe::Done(line, ok) => {
                ui.add(
                    egui::Label::new(RichText::new(line).color(if *ok {
                        t.text
                    } else {
                        t.danger
                    }))
                    .wrap(),
                );
            }
            Probe::Idle => {}
        }
        to_save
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
            ProbeResult::Failed(crate::messages::mx().probe_failed.into()),
        ] {
            assert!(!probe_text(&r).contains('/'));
        }
    }

    #[test]
    fn candidate_follows_the_choice() {
        let list = vec![BrowserProfile {
            label: "Zen".into(),
            auth: zen(),
        }];
        assert_eq!(candidate(Kind::Off, &[], 0, ""), Ok(YoutubeAuth::Off));
        assert_eq!(candidate(Kind::Browser, &list, 0, ""), Ok(zen()));
        assert_eq!(
            candidate(Kind::Browser, &[], 0, ""),
            Err(text::tx().set_yt_no_profiles)
        );
        let abs = if cfg!(windows) {
            r"C:\u\cookies.txt"
        } else {
            "/u/cookies.txt"
        };
        assert_eq!(
            candidate(Kind::File, &[], 0, abs),
            Ok(YoutubeAuth::CookiesFile { path: abs.into() })
        );
        for bad in ["cookies.txt", "", "/a/../b"] {
            assert_eq!(
                candidate(Kind::File, &[], 0, bad),
                Err(text::tx().set_yt_bad_path)
            );
        }
    }

    #[test]
    fn a_saved_profile_that_vanished_is_still_listed() {
        let mut list = vec![BrowserProfile {
            label: "Brave".into(),
            auth: YoutubeAuth::Browser {
                browser: "brave".into(),
                profile: None,
                label: "Brave".into(),
            },
        }];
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
