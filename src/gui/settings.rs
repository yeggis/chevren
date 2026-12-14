//! Settings page: connections, model order, speech recognition, cache,
//! playback and look. Network, deletion, downloads and service setup run on
//! their own threads; the page only polls their results. Gemini keys are
//! shown masked (last four characters at most), never logged, and written
//! only through `AppSettings` (0600). `config.toml` is never written.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use eframe::egui::{self, RichText};

use super::connect::{self, ConnectError};
use super::first_run::{gemini_engine, ollama_engine, spawn};
use super::text;
use super::theme::Tokens;
use crate::app_settings::{AppSettings, Theme};
use crate::asr::model::{self, CATALOG, ModelInfo};
use crate::config::{Config, EngineConfig, EngineKind, Profile};
use crate::i18n::UiLang;

const GEMINI_BASE: &str = "https://generativelanguage.googleapis.com";
const OLLAMA_ROOT: &str = "http://localhost:11434";

// ---------------------------------------------------------------------------
// Pure logic (unit tested)
// ---------------------------------------------------------------------------

/// A key as shown on screen: dots and at most the last four characters. A
/// key too short to hide four characters shows dots only.
pub fn mask_key(key: &str) -> String {
    let chars: Vec<char> = key.trim().chars().collect();
    if chars.len() < 12 {
        return "••••••••".to_string();
    }
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("••••••••{tail}")
}

/// Which file holds the connections that are in effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `app.toml` has an `engines` list (it wins, even when empty).
    App,
    /// Only `config.toml` has connections.
    File,
    None,
    /// `app.toml` cannot be read: nothing is in effect until it is fixed.
    Broken,
}

pub fn source_of(broken: bool, app_has_engines: bool, file_engines: usize) -> Source {
    if broken {
        Source::Broken
    } else if app_has_engines {
        Source::App
    } else if file_engines > 0 {
        Source::File
    } else {
        Source::None
    }
}

/// The one line that says which file is in effect.
pub fn source_line(src: Source) -> &'static str {
    match src {
        Source::App => text::tx().set_in_effect_app,
        Source::File => text::tx().set_in_effect_config,
        Source::None => text::tx().set_in_effect_none,
        Source::Broken => "",
    }
}

/// Moves engine `i` one place up or down; false when it cannot move.
pub fn move_engine(engines: &mut [EngineConfig], i: usize, up: bool) -> bool {
    let j = if up { i.checked_sub(1) } else { Some(i + 1) };
    match j {
        Some(j) if i < engines.len() && j < engines.len() => {
            engines.swap(i, j);
            true
        }
        _ => false,
    }
}

/// Moves model `mi` of engine `ei` one place up or down inside its engine.
pub fn move_model(engines: &mut [EngineConfig], ei: usize, mi: usize, up: bool) -> bool {
    let Some(e) = engines.get_mut(ei) else {
        return false;
    };
    let j = if up { mi.checked_sub(1) } else { Some(mi + 1) };
    match j {
        Some(j) if mi < e.models.len() && j < e.models.len() => {
            e.models.swap(mi, j);
            true
        }
        _ => false,
    }
}

/// Adds a Gemini key to the first Gemini connection (or makes one). A key
/// already present is not added twice.
pub fn add_gemini_key(engines: &mut Vec<EngineConfig>, key: &str) -> Result<(), String> {
    let key = key.trim();
    if key.is_empty() {
        return Err(text::tx().set_action_failed.to_string());
    }
    if engines.iter().any(|e| e.api_keys.iter().any(|k| k == key)) {
        return Ok(());
    }
    match engines.iter_mut().find(|e| e.kind == EngineKind::Gemini) {
        Some(e) => e.api_keys.push(key.to_string()),
        None => engines.push(gemini_engine(key)?),
    }
    Ok(())
}

/// Removes one key; a Gemini connection left without keys goes with it.
pub fn remove_gemini_key(engines: &mut Vec<EngineConfig>, ei: usize, ki: usize) -> bool {
    let Some(e) = engines.get_mut(ei) else {
        return false;
    };
    if e.kind != EngineKind::Gemini || ki >= e.api_keys.len() {
        return false;
    }
    e.api_keys.remove(ki);
    if e.api_keys.is_empty() {
        engines.remove(ei);
    }
    true
}

/// `http://host:11434/v1` -> `http://host:11434`.
pub fn ollama_root(base: &str) -> String {
    let b = base.trim().trim_end_matches('/');
    b.strip_suffix("/v1").unwrap_or(b).to_string()
}

pub fn ollama_base(root: &str) -> String {
    format!("{}/v1", root.trim().trim_end_matches('/'))
}

pub fn valid_ollama_url(s: &str) -> bool {
    let s = s.trim();
    (s.starts_with("http://") || s.starts_with("https://")) && s.len() > 8 && !s.contains(' ')
}

fn is_ollama_for(e: &EngineConfig, root: &str) -> bool {
    e.kind == EngineKind::OpenaiCompat
        && e.base_url.as_deref().map(ollama_root).as_deref() == Some(root.trim_end_matches('/'))
}

/// Adds a local model to the Ollama connection at `root` (or makes one).
pub fn add_ollama_model(
    engines: &mut Vec<EngineConfig>,
    root: &str,
    model: &str,
) -> Result<(), String> {
    let model = model.trim();
    if model.is_empty() {
        return Err(text::tx().set_action_failed.to_string());
    }
    let root = root.trim().trim_end_matches('/');
    if let Some(e) = engines.iter_mut().find(|e| is_ollama_for(e, root)) {
        if !e.models.iter().any(|m| m == model) {
            e.models.push(model.to_string());
        }
        return Ok(());
    }
    let mut e = ollama_engine(model)?;
    e.base_url = Some(ollama_base(root));
    engines.push(e);
    Ok(())
}

/// Removes one model; a connection left without models goes with it.
pub fn remove_model(engines: &mut Vec<EngineConfig>, ei: usize, mi: usize) -> bool {
    let Some(e) = engines.get_mut(ei) else {
        return false;
    };
    if mi >= e.models.len() {
        return false;
    }
    e.models.remove(mi);
    if e.models.is_empty() {
        engines.remove(ei);
    }
    true
}

/// How much of a download is on disk (0..=1).
pub fn partial_fraction(done: u64, total: u64) -> f32 {
    if total == 0 {
        return 0.0;
    }
    (done as f64 / total as f64).clamp(0.0, 1.0) as f32
}

/// Two or three ASCII letters (`en`, `tr`, `fil`).
pub fn valid_lang(s: &str) -> bool {
    let s = s.trim();
    (2..=3).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphabetic())
}

fn kind_key(k: EngineKind) -> &'static str {
    match k {
        EngineKind::Gemini => "gemini",
        EngineKind::OpenaiCompat => "openai_compat",
    }
}

/// "ölçüm 7,9" for a measured model, `None` when nothing was measured.
pub fn quality_label(kind: EngineKind, model: &str, from: &str, to: &str) -> Option<String> {
    let e = crate::model_quality::lookup(kind_key(kind), model, from, to)?;
    e.overall.map(text::set_measured)
}

fn guard(p: &Path) -> std::io::Result<()> {
    if crate::uninstall::is_safe_target(p) {
        Ok(())
    } else {
        Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            text::tx().set_action_failed,
        ))
    }
}

/// Deletes a speech model and its half-downloaded file from `dir`, after
/// the same path guard `uninstall` uses (absolute, no `..`, `chevren` part).
pub fn delete_speech_model(dir: &Path, info: &ModelInfo) -> std::io::Result<()> {
    let file = model::model_path_in(dir, info);
    let part = part_path(dir, info);
    guard(&file)?;
    guard(&part)?;
    for p in [&file, &part] {
        match std::fs::remove_file(p) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn part_path(dir: &Path, info: &ModelInfo) -> PathBuf {
    dir.join(format!("{}.part", info.file))
}

/// Size of the half-downloaded file, 0 when there is none.
pub fn partial_bytes(dir: &Path, info: &ModelInfo) -> u64 {
    std::fs::metadata(part_path(dir, info)).map_or(0, |m| m.len())
}

/// A key may be added once it passed the test, or when the test could not
/// reach the service; only a refused key (or no test yet) blocks it.
pub fn key_addable(test: Option<&Result<(), ConnectError>>) -> bool {
    matches!(test, Some(Ok(())) | Some(Err(ConnectError::Network)))
}

/// The pair to save when the typed direction differs from the current one.
pub fn direction_to_save(
    from: &str,
    to: &str,
    cur_from: &str,
    cur_to: &str,
) -> Option<(String, String)> {
    if !valid_lang(from) || !valid_lang(to) {
        return None;
    }
    let (f, t) = (
        from.trim().to_ascii_lowercase(),
        to.trim().to_ascii_lowercase(),
    );
    (f != cur_from.to_ascii_lowercase() || t != cur_to.to_ascii_lowercase()).then_some((f, t))
}

/// Another process (or an earlier run) holds the download lock of `info`.
pub fn lock_is_live(dir: &Path, info: &ModelInfo) -> bool {
    let lock = format!("{}.lock", part_path(dir, info).display());
    std::fs::metadata(lock)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < Duration::from_secs(60))
}

/// Body of the model delete dialog.
pub fn model_del_body(in_use: bool) -> String {
    if in_use {
        format!(
            "{} {}",
            text::tx().set_model_del_body,
            text::tx().set_model_del_in_use
        )
    } else {
        text::tx().set_model_del_body.to_string()
    }
}

/// A speech model download that outlives the settings page.
#[derive(Default)]
pub struct Downloads {
    cur: Option<Download>,
    failed: bool,
}

struct Download {
    name: &'static str,
    rx: Receiver<Result<(), String>>,
    cancel: Option<tokio::sync::oneshot::Sender<()>>,
    cancelled: bool,
}

impl Downloads {
    pub fn active(&self) -> Option<&'static str> {
        self.cur.as_ref().map(|d| d.name)
    }

    pub fn start(&mut self, ctx: &egui::Context, name: &'static str) {
        if self.cur.is_some() {
            return;
        }
        let (tx, mut cancel_rx) = tokio::sync::oneshot::channel::<()>();
        let rx = spawn(ctx, async move {
            tokio::select! {
                r = model::download_quiet(name) => r.map(|_| ()).map_err(|e| e.to_string()),
                _ = &mut cancel_rx => Err(String::new()),
            }
        });
        self.cur = Some(Download {
            name,
            rx,
            cancel: Some(tx),
            cancelled: false,
        });
    }

    /// Stops the download; the partial file stays and a later one resumes it.
    pub fn cancel(&mut self) {
        if let Some(d) = &mut self.cur {
            d.cancelled = true;
            if let Some(c) = d.cancel.take() {
                let _ = c.send(());
            }
        }
    }

    /// Once per frame, whichever screen is showing.
    pub fn poll(&mut self, ctx: &egui::Context) {
        let Some(d) = &self.cur else { return };
        match d.rx.try_recv() {
            Ok(r) => {
                self.failed = r.is_err() && !d.cancelled;
                self.cur = None;
            }
            Err(TryRecvError::Disconnected) => {
                self.failed = !d.cancelled;
                self.cur = None;
            }
            Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(500)),
        }
    }

    pub fn take_failed(&mut self) -> bool {
        std::mem::take(&mut self.failed)
    }
}

fn load_file_engines(config_path: &Path) -> Vec<EngineConfig> {
    std::fs::read_to_string(config_path)
        .ok()
        .and_then(|t| toml::from_str::<Config>(&t).ok())
        .map(|c| c.engines)
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

#[derive(PartialEq, Clone, Copy)]
enum Section {
    Connections,
    Order,
    Speech,
    Cache,
    Playback,
    Youtube,
    Look,
}

fn sections() -> [(Section, &'static str); 7] {
    [
        (Section::Connections, text::tx().set_connections),
        (Section::Order, text::tx().set_order),
        (Section::Speech, text::tx().set_speech),
        (Section::Cache, text::tx().set_cache),
        (Section::Playback, text::tx().set_playback),
        (Section::Youtube, text::tx().set_youtube),
        (Section::Look, text::tx().set_look),
    ]
}

/// What the page asks the window to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Stay,
    Back,
    /// Something was saved: the window re-reads the settings and config.
    Changed,
}

enum KeyTest {
    Idle,
    Running(Receiver<Result<(), ConnectError>>),
    Done(Result<(), ConnectError>),
}

enum Ollama {
    Idle,
    Checking(Receiver<Result<Vec<String>, ConnectError>>),
    Found(Vec<String>),
    Failed,
}

enum Size {
    Unknown,
    Measuring(Receiver<u64>),
    Known(u64),
}

pub struct Settings {
    config_path: PathBuf,
    app_path: PathBuf,
    cache_root: PathBuf,
    models_dir: PathBuf,
    section: Section,
    app: AppSettings,
    /// `app.toml` could not be read (why, in a few words): edits are refused.
    broken: Option<String>,
    cfg: Config,
    file_engines: Vec<EngineConfig>,
    source: Source,
    note: Option<(String, bool)>,
    changed: bool,
    back: bool,
    // Connections
    key: String,
    key_test: KeyTest,
    confirm_key: Option<(usize, usize)>,
    url: String,
    ollama: Ollama,
    // Speech
    deleting: Option<Receiver<std::io::Result<()>>>,
    confirm_model: Option<&'static ModelInfo>,
    // Cache
    size: Size,
    confirm_clear: bool,
    /// The cache is being cleared (by the session; see `take_clear_request`).
    clearing: bool,
    /// The user confirmed: the window must send the clear to the session.
    clear_request: bool,
    // Playback
    watch: Option<(bool, Receiver<Result<(), String>>)>,
    from: String,
    to: String,
    // YouTube session
    yt: super::youtube_ui::YoutubeForm,
}

impl Settings {
    pub fn new(config_path: PathBuf, cache_root: PathBuf) -> Self {
        Self::with_dirs(config_path, cache_root, model::models_dir())
    }

    fn with_dirs(config_path: PathBuf, cache_root: PathBuf, models_dir: PathBuf) -> Self {
        let mut s = Settings {
            app_path: AppSettings::path_beside(&config_path),
            config_path,
            cache_root,
            models_dir,
            section: Section::Connections,
            app: AppSettings::default(),
            broken: None,
            cfg: Config::default(),
            file_engines: Vec::new(),
            source: Source::None,
            note: None,
            changed: false,
            back: false,
            key: String::new(),
            key_test: KeyTest::Idle,
            confirm_key: None,
            url: OLLAMA_ROOT.to_string(),
            ollama: Ollama::Idle,
            deleting: None,
            confirm_model: None,
            size: Size::Unknown,
            confirm_clear: false,
            clearing: false,
            clear_request: false,
            watch: None,
            from: String::new(),
            to: String::new(),
            yt: super::youtube_ui::YoutubeForm::default(),
        };
        s.reload();
        s.from = s
            .app
            .default_from
            .clone()
            .unwrap_or(s.cfg.source_lang.clone());
        s.to = s
            .app
            .default_to
            .clone()
            .unwrap_or(s.cfg.target_lang.clone());
        if let Some(root) = s
            .cfg
            .engines
            .iter()
            .find(|e| e.kind == EngineKind::OpenaiCompat && e.profile() == Profile::Local)
            .and_then(|e| e.base_url.as_deref())
        {
            s.url = ollama_root(root);
        }
        s
    }

    /// Opens on the first section and measures again.
    pub fn entered(&mut self) {
        self.reload();
        self.section = Section::Connections;
        self.note = None;
        self.size = Size::Unknown;
        self.ollama = Ollama::Idle;
        self.yt.reset(&self.app.youtube);
    }

    fn reload(&mut self) {
        match AppSettings::load(&self.app_path) {
            Ok(a) => {
                self.app = a;
                self.broken = None;
            }
            Err(e) => self.broken = Some(e),
        }
        let broken = self.broken.is_some();
        if let Ok(c) = Config::load_or_init(&self.config_path) {
            self.cfg = c;
        }
        self.file_engines = load_file_engines(&self.config_path);
        self.source = source_of(broken, self.app.engines.is_some(), self.file_engines.len());
    }

    fn say(&mut self, msg: impl Into<String>, error: bool) {
        self.note = Some((msg.into(), error));
    }

    /// Edits `app.toml` (re-read first, so nothing else in it is lost) and
    /// refreshes the page. A broken file is never overwritten.
    fn update(&mut self, f: impl FnOnce(&mut AppSettings) -> Result<(), String>) -> bool {
        let mut s = match AppSettings::load(&self.app_path) {
            Ok(s) => s,
            Err(e) => {
                self.say(text::set_file_broken(&e), true);
                return false;
            }
        };
        if let Err(m) = f(&mut s) {
            self.say(m, true);
            return false;
        }
        if s.save(&self.app_path).is_err() {
            self.say(text::tx().set_save_failed, true);
            return false;
        }
        self.reload();
        self.changed = true;
        true
    }

    fn edit_engines(
        &mut self,
        f: impl FnOnce(&mut Vec<EngineConfig>) -> Result<(), String>,
    ) -> bool {
        if matches!(self.source, Source::File | Source::Broken) {
            self.say(text::tx().set_locked, true);
            return false;
        }
        self.update(|s| {
            let mut e = s.engines.clone().unwrap_or_default();
            f(&mut e)?;
            s.engines = Some(e);
            Ok(())
        })
    }

    /// Connections cannot be edited: they live in `config.toml`, or `app.toml` is broken.
    fn is_locked(&self) -> bool {
        matches!(self.source, Source::File | Source::Broken)
    }

    fn any_modal(&self) -> bool {
        self.confirm_key.is_some() || self.confirm_model.is_some() || self.confirm_clear
    }

    // -----------------------------------------------------------------------
    // Polling background work
    // -----------------------------------------------------------------------

    fn poll(&mut self, _ctx: &egui::Context) {
        if let KeyTest::Running(rx) = &self.key_test {
            // A worker that died without answering is a failed test.
            match rx.try_recv() {
                Ok(r) => self.key_test = KeyTest::Done(r),
                Err(TryRecvError::Disconnected) => {
                    self.key_test = KeyTest::Done(Err(ConnectError::Network));
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Ollama::Checking(rx) = &self.ollama {
            match rx.try_recv() {
                Ok(Ok(m)) => self.ollama = Ollama::Found(m),
                Ok(Err(_)) | Err(TryRecvError::Disconnected) => self.ollama = Ollama::Failed,
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Size::Measuring(rx) = &self.size {
            match rx.try_recv() {
                Ok(n) => self.size = Size::Known(n),
                Err(TryRecvError::Disconnected) => self.size = Size::Unknown,
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.deleting {
            match rx.try_recv() {
                Ok(r) => {
                    self.deleting = None;
                    if r.is_err() {
                        self.say(text::tx().set_action_failed, true);
                    }
                }
                Err(TryRecvError::Disconnected) => {
                    self.deleting = None;
                    self.say(text::tx().set_action_failed, true);
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some((on, rx)) = &self.watch {
            let on = *on;
            match rx.try_recv() {
                Ok(Ok(())) => {
                    self.watch = None;
                    self.update(|s| {
                        s.clipboard_watch = on;
                        Ok(())
                    });
                }
                Ok(Err(_)) | Err(TryRecvError::Disconnected) => {
                    self.watch = None;
                    self.say(text::tx().set_action_failed, true);
                }
                Err(TryRecvError::Empty) => {}
            }
        }
    }

    // -----------------------------------------------------------------------
    // Frame
    // -----------------------------------------------------------------------

    /// Whether the user just confirmed "clear the cache" (once).
    pub fn take_clear_request(&mut self) -> bool {
        std::mem::take(&mut self.clear_request)
    }

    /// The window has no session to clear through: the button frees again.
    pub fn clear_unavailable(&mut self) {
        self.clearing = false;
        self.say(text::tx().set_action_failed, true);
    }

    /// The session's answer to the clear: videos removed, or the error.
    pub fn cleared(&mut self, r: Result<usize, String>) {
        self.clearing = false;
        match r {
            Ok(_) => self.say(text::tx().set_cache_cleared, false),
            Err(_) => self.say(text::tx().set_action_failed, true),
        }
        self.size = Size::Unknown;
        self.changed = true;
    }

    pub fn show(&mut self, ui: &mut egui::Ui, t: &Tokens, dl: &mut Downloads) -> Outcome {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        if dl.take_failed() {
            self.say(text::tx().set_download_failed, true);
        }
        let typing = ctx.wants_keyboard_input();
        if !self.any_modal() && !typing && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.back = true;
        }
        ui.horizontal_top(|ui| {
            ui.add_space(24.0);
            ui.vertical(|ui| {
                ui.set_width(188.0);
                ui.add_space(24.0);
                if ui
                    .add(
                        egui::Button::new(RichText::new(text::tx().back).color(t.text2))
                            .frame(false),
                    )
                    .clicked()
                {
                    self.back = true;
                }
                ui.add_space(12.0);
                ui.label(text::title(text::tx().settings));
                ui.add_space(8.0);
                let before = self.section;
                for (s, name) in sections() {
                    ui.selectable_value(&mut self.section, s, name);
                }
                if self.section != before && before == Section::Playback {
                    self.commit_direction();
                }
            });
            ui.add_space(24.0);
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        // Never wider than the window leaves room for.
                        ui.set_max_width((ui.available_width() - 24.0).clamp(240.0, 620.0));
                        ui.add_space(24.0);
                        if let Some(why) = &self.broken {
                            ui.label(RichText::new(text::set_file_broken(why)).color(t.danger));
                            ui.add_space(8.0);
                        }
                        match self.section {
                            Section::Connections => self.connections(ui, &ctx, t),
                            Section::Order => self.order(ui, t),
                            Section::Speech => self.speech(ui, &ctx, t, dl),
                            Section::Cache => self.cache(ui, &ctx, t),
                            Section::Playback => self.playback(ui, &ctx, t),
                            Section::Youtube => self.youtube(ui, t),
                            Section::Look => self.look(ui),
                        }
                        if let Some((msg, err)) = &self.note {
                            ui.add_space(12.0);
                            let c = if *err { t.danger } else { t.text2 };
                            ui.label(RichText::new(msg).color(c));
                        }
                        ui.add_space(32.0);
                    });
                });
        });
        self.dialogs(&ctx);
        if self.back {
            self.back = false;
            self.leave();
            // `changed` stays set: the window takes the settings in on its way back.
            return Outcome::Back;
        }
        if std::mem::take(&mut self.changed) {
            return Outcome::Changed;
        }
        Outcome::Stay
    }

    fn card(ui: &mut egui::Ui, t: &Tokens, add: impl FnOnce(&mut egui::Ui)) {
        egui::Frame::new()
            .fill(t.surface)
            .stroke(egui::Stroke::new(1.0_f32, t.line))
            .corner_radius(12)
            .inner_margin(16)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                add(ui);
            });
        ui_gap(ui);
    }

    // -----------------------------------------------------------------------
    // Connections
    // -----------------------------------------------------------------------

    fn source_block(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        if self.source == Source::Broken {
            // The page already shows the one broken-file line.
            return;
        }
        ui.label(RichText::new(source_line(self.source)).color(t.text2));
        if self.source == Source::App && !self.file_engines.is_empty() {
            ui.label(RichText::new(text::tx().set_config_ignored).color(t.text2));
        }
        if self.source == Source::File {
            ui.label(RichText::new(text::tx().set_move_note).color(t.text2));
            if ui.button(text::tx().set_move).clicked() {
                let copy = self.file_engines.clone();
                if self.update(|s| {
                    s.engines = Some(copy);
                    Ok(())
                }) {
                    self.say(text::tx().set_in_effect_app, false);
                }
            }
        }
        ui.add_space(8.0);
    }

    fn connections(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, t: &Tokens) {
        ui.label(text::title(text::tx().set_connections));
        ui.add_space(8.0);
        self.source_block(ui, t);
        let locked = self.is_locked();
        Self::card(ui, t, |ui| self.gemini_card(ui, ctx, t, locked));
        Self::card(ui, t, |ui| self.ollama_card(ui, ctx, t, locked));
    }

    fn gemini_card(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, t: &Tokens, locked: bool) {
        ui.label(text::section(text::tx().set_gemini));
        let keys: Vec<(usize, usize, String)> = self
            .cfg
            .engines
            .iter()
            .enumerate()
            .filter(|(_, e)| e.kind == EngineKind::Gemini)
            .flat_map(|(ei, e)| {
                e.api_keys
                    .iter()
                    .enumerate()
                    .map(move |(ki, k)| (ei, ki, mask_key(k)))
            })
            .collect();
        if keys.is_empty() {
            ui.label(RichText::new(text::tx().set_no_keys).color(t.text2));
        }
        for (ei, ki, masked) in keys {
            ui.horizontal(|ui| {
                ui.label(RichText::new(masked).monospace());
                if ui
                    .add_enabled(!locked, egui::Button::new(text::tx().set_delete))
                    .clicked()
                {
                    self.confirm_key = Some((ei, ki));
                }
            });
        }
        ui.add_space(8.0);
        ui.add_enabled_ui(!locked, |ui| self.add_key_row(ui, ctx, t));
    }

    fn add_key_row(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, t: &Tokens) {
        ui.horizontal(|ui| {
            let running = matches!(self.key_test, KeyTest::Running(_));
            let w = (ui.available_width() - 168.0).max(120.0);
            let edit = ui.add_sized(
                [w, 32.0],
                egui::TextEdit::singleline(&mut self.key)
                    .password(true)
                    .hint_text(text::tx().first_key_hint)
                    .vertical_align(egui::Align::Center),
            );
            if edit.changed() {
                self.key_test = KeyTest::Idle;
                self.note = None;
            }
            let typed = !self.key.trim().is_empty();
            let go = ui.add_enabled(
                !running && typed,
                egui::Button::new(if running {
                    text::tx().first_trying
                } else {
                    text::tx().first_try
                }),
            );
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (go.clicked() || enter) && !running && typed {
                let key = self.key.trim().to_string();
                self.key_test = KeyTest::Running(spawn(ctx, async move {
                    connect::test_gemini(&key, GEMINI_BASE).await
                }));
            }
            let result = match &self.key_test {
                KeyTest::Done(r) => Some(r),
                _ => None,
            };
            let ok = typed && key_addable(result);
            if ui
                .add_enabled(ok, egui::Button::new(text::tx().set_add))
                .on_disabled_hover_text(text::tx().set_key_test_first)
                .clicked()
            {
                let key = self.key.trim().to_string();
                if self.edit_engines(|e| add_gemini_key(e, &key)) {
                    // The key leaves memory once it is saved.
                    self.key.clear();
                    self.key_test = KeyTest::Idle;
                }
            }
        });
        match &self.key_test {
            KeyTest::Done(Ok(())) => {
                ui.label(RichText::new(text::tx().first_key_ok).color(t.text));
            }
            KeyTest::Done(Err(e)) => {
                ui.label(RichText::new(e.to_string()).color(t.danger));
                if *e == ConnectError::Network {
                    ui.label(RichText::new(text::tx().set_key_unchecked).color(t.text2));
                }
            }
            _ => {}
        }
    }

    fn probe_ollama(&mut self, ctx: &egui::Context) {
        let root = self.url.trim().trim_end_matches('/').to_string();
        if !valid_ollama_url(&root) {
            self.ollama = Ollama::Failed;
            return;
        }
        self.ollama = Ollama::Checking(spawn(
            ctx,
            async move { connect::ollama_models(&root).await },
        ));
    }

    fn ollama_card(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, t: &Tokens, locked: bool) {
        ui.label(text::section(text::tx().set_ollama));
        if matches!(self.ollama, Ollama::Idle) {
            self.probe_ollama(ctx);
        }
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 96.0).max(120.0);
            let edit = ui.add_sized(
                [w, 32.0],
                egui::TextEdit::singleline(&mut self.url)
                    .hint_text(text::tx().set_ollama_url)
                    .vertical_align(egui::Align::Center),
            );
            let checking = matches!(self.ollama, Ollama::Checking(_));
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui
                .add_enabled(!checking, egui::Button::new(text::tx().first_try))
                .clicked()
                || enter)
                && !checking
            {
                self.probe_ollama(ctx);
            }
        });
        let root = self.url.trim().trim_end_matches('/').to_string();
        if !valid_ollama_url(&root) {
            ui.label(RichText::new(text::tx().set_ollama_bad_url).color(t.danger));
            return;
        }
        match &self.ollama {
            Ollama::Idle | Ollama::Checking(_) => {
                ui.label(RichText::new(text::tx().first_local_checking).color(t.text2));
            }
            Ollama::Failed => {
                ui.label(RichText::new(text::tx().first_local_none).color(t.text2));
            }
            Ollama::Found(models) if models.is_empty() => {
                ui.label(RichText::new(text::tx().first_local_empty).color(t.text2));
            }
            Ollama::Found(models) => {
                ui.label(RichText::new(text::tx().set_ollama_installed).color(t.text2));
                let models = models.clone();
                for m in models {
                    let used = self
                        .cfg
                        .engines
                        .iter()
                        .position(|e| is_ollama_for(e, &root) && e.models.contains(&m));
                    ui.horizontal(|ui| {
                        ui.label(&m);
                        match used {
                            Some(ei) => {
                                ui.label(RichText::new(text::tx().set_ollama_used).color(t.text2));
                                let mi = self.cfg.engines[ei].models.iter().position(|x| *x == m);
                                if let Some(mi) = mi
                                    && ui
                                        .add_enabled(
                                            !locked,
                                            egui::Button::new(text::tx().set_remove),
                                        )
                                        .clicked()
                                {
                                    self.edit_engines(|e| {
                                        remove_model(e, ei, mi);
                                        Ok(())
                                    });
                                }
                            }
                            None => {
                                if ui
                                    .add_enabled(
                                        !locked,
                                        egui::Button::new(text::tx().set_ollama_use),
                                    )
                                    .clicked()
                                {
                                    let (r, m) = (root.clone(), m.clone());
                                    self.edit_engines(|e| add_ollama_model(e, &r, &m));
                                }
                            }
                        }
                    });
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Model order
    // -----------------------------------------------------------------------

    fn order(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        ui.label(text::title(text::tx().set_order));
        ui.add_space(8.0);
        ui.label(RichText::new(text::tx().set_order_hint).color(t.text2));
        ui.add_space(8.0);
        let locked = self.is_locked();
        if self.source == Source::File {
            ui.label(RichText::new(text::tx().set_locked).color(t.text2));
            ui.add_space(8.0);
        }
        let engines = self.cfg.engines.clone();
        if engines.iter().all(|e| e.models.is_empty()) {
            ui.label(RichText::new(text::tx().set_order_empty).color(t.text2));
            return;
        }
        let (from, to) = (self.cfg.source_lang.clone(), self.cfg.target_lang.clone());
        let mut engine_move: Option<(usize, bool)> = None;
        let mut model_move: Option<(usize, usize, bool)> = None;
        let last = engines.len().saturating_sub(1);
        for (ei, e) in engines.iter().enumerate() {
            if e.models.is_empty() {
                continue;
            }
            Self::card(ui, t, |ui| {
                ui.horizontal(|ui| {
                    let name = if e.profile() == Profile::Local {
                        text::tx().model_local
                    } else {
                        text::tx().model_cloud
                    };
                    ui.label(text::section(name));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(!locked && ei < last, egui::Button::new("↓"))
                            .on_hover_text(text::tx().set_move_down)
                            .clicked()
                        {
                            engine_move = Some((ei, false));
                        }
                        if ui
                            .add_enabled(!locked && ei > 0, egui::Button::new("↑"))
                            .on_hover_text(text::tx().set_move_up)
                            .clicked()
                        {
                            engine_move = Some((ei, true));
                        }
                    });
                });
                let lastm = e.models.len() - 1;
                for (mi, m) in e.models.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(m);
                        let q = quality_label(e.kind, m, &from, &to)
                            .unwrap_or_else(|| text::tx().set_unmeasured.to_string());
                        ui.label(RichText::new(q).color(t.text2));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(!locked && mi < lastm, egui::Button::new("↓"))
                                .on_hover_text(text::tx().set_move_down)
                                .clicked()
                            {
                                model_move = Some((ei, mi, false));
                            }
                            if ui
                                .add_enabled(!locked && mi > 0, egui::Button::new("↑"))
                                .on_hover_text(text::tx().set_move_up)
                                .clicked()
                            {
                                model_move = Some((ei, mi, true));
                            }
                        });
                    });
                }
            });
        }
        if let Some((i, up)) = engine_move {
            self.edit_engines(|e| {
                move_engine(e, i, up);
                Ok(())
            });
        }
        if let Some((ei, mi, up)) = model_move {
            self.edit_engines(|e| {
                move_model(e, ei, mi, up);
                Ok(())
            });
        }
    }

    // -----------------------------------------------------------------------
    // Speech recognition
    // -----------------------------------------------------------------------

    fn speech(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, t: &Tokens, dl: &mut Downloads) {
        ui.label(text::title(text::tx().set_speech));
        ui.add_space(8.0);
        ui.label(RichText::new(text::tx().set_speech_hint).color(t.text2));
        ui.add_space(8.0);
        let in_use = self.cfg.whisper.model.clone();
        let dir = self.models_dir.clone();
        Self::card(ui, t, |ui| {
            for info in CATALOG {
                let installed = model::is_installed_in(&dir, info);
                let size = crate::uninstall::human_size(info.size);
                let busy = dl.active();
                let elsewhere = !installed && busy.is_none() && lock_is_live(&dir, info);
                ui.horizontal(|ui| {
                    ui.label(info.name);
                    ui.label(RichText::new(size).color(t.text2));
                    if installed && info.name == in_use {
                        ui.label(RichText::new(text::tx().set_speech_in_use).color(t.text2));
                    } else if installed {
                        ui.label(RichText::new(text::tx().set_speech_installed).color(t.text2));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if busy == Some(info.name) {
                            if ui.button(text::tx().set_cancel_download).clicked() {
                                dl.cancel();
                            }
                            let f = partial_fraction(partial_bytes(&dir, info), info.size);
                            ui.label(
                                RichText::new(text::set_downloading((f * 100.0) as u32))
                                    .color(t.text2),
                            );
                        } else if elsewhere {
                            ui.label(
                                RichText::new(text::tx().set_downloading_elsewhere).color(t.text2),
                            );
                        } else if installed {
                            if ui.button(text::tx().set_delete).clicked() {
                                self.confirm_model = Some(info);
                            }
                        } else if ui
                            .add_enabled(busy.is_none(), egui::Button::new(text::tx().set_download))
                            .clicked()
                        {
                            self.note = None;
                            dl.start(ctx, info.name);
                        }
                    });
                });
                if busy == Some(info.name) || elsewhere {
                    let f = partial_fraction(partial_bytes(&dir, info), info.size);
                    ui.add(egui::ProgressBar::new(f).desired_height(4.0));
                }
            }
        });
    }

    // -----------------------------------------------------------------------
    // Cache
    // -----------------------------------------------------------------------

    fn cache(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, t: &Tokens) {
        ui.label(text::title(text::tx().set_cache));
        ui.add_space(8.0);
        if matches!(self.size, Size::Unknown) && !self.clearing {
            let root = self.cache_root.clone();
            let (tx, rx) = mpsc::channel();
            let c = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(crate::uninstall::dir_size(&root));
                c.request_repaint();
            });
            self.size = Size::Measuring(rx);
        }
        let label = match &self.size {
            Size::Known(n) => crate::uninstall::human_size(*n),
            _ => text::tx().set_cache_measuring.to_string(),
        };
        Self::card(ui, t, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(text::tx().set_cache_size).color(t.text2));
                ui.label(label);
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(text::tx().set_cache_open).clicked() {
                    let _ = std::fs::create_dir_all(&self.cache_root);
                    if super::launcher::open_folder(&self.cache_root).is_err() {
                        self.say(text::tx().set_action_failed, true);
                    }
                }
                if ui
                    .add_enabled(
                        !self.clearing,
                        egui::Button::new(text::tx().set_cache_clear),
                    )
                    .clicked()
                {
                    self.confirm_clear = true;
                }
            });
        });
    }

    // -----------------------------------------------------------------------
    // Playback
    // -----------------------------------------------------------------------

    /// Saves the typed direction when it is valid and differs from the saved
    /// one. Called when a field loses focus, and also when the page is left
    /// (another section, back), where no focus loss is seen any more.
    fn commit_direction(&mut self) {
        let cur_from = self
            .app
            .default_from
            .clone()
            .unwrap_or_else(|| self.cfg.source_lang.clone());
        let cur_to = self
            .app
            .default_to
            .clone()
            .unwrap_or_else(|| self.cfg.target_lang.clone());
        if let Some((f, to)) = direction_to_save(&self.from, &self.to, &cur_from, &cur_to) {
            self.update(|s| {
                s.default_from = Some(f);
                s.default_to = Some(to);
                Ok(())
            });
        }
    }

    /// Called on every way out of the page (Back, Esc, sidebar): a direction
    /// typed in Playback is saved even though no focus loss was seen.
    pub fn leave(&mut self) {
        if self.section == Section::Playback {
            self.commit_direction();
        }
    }

    fn playback(&mut self, ui: &mut egui::Ui, _ctx: &egui::Context, t: &Tokens) {
        ui.label(text::title(text::tx().set_playback));
        ui.add_space(8.0);
        if cfg!(target_os = "linux") {
            Self::card(ui, t, |ui| {
                let mut on = self.app.clipboard_watch;
                let busy = self.watch.is_some();
                if ui
                    .add_enabled(!busy, egui::Checkbox::new(&mut on, text::tx().set_watch))
                    .changed()
                {
                    let (tx, rx) = mpsc::channel();
                    let c = ui.ctx().clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(crate::setup::run_setup(true, !on));
                        c.request_repaint();
                    });
                    self.watch = Some((on, rx));
                }
                ui.label(RichText::new(text::tx().set_watch_note).color(t.text2));
            });
        }
        Self::card(ui, t, |ui| {
            let mut ext = self.app.external_player;
            if ui.checkbox(&mut ext, text::tx().set_external).changed() {
                self.update(|s| {
                    s.external_player = ext;
                    Ok(())
                });
            }
            ui.label(RichText::new(text::tx().set_external_note).color(t.text2));
        });
        Self::card(ui, t, |ui| {
            ui.label(text::section(text::tx().set_direction));
            let mut save = false;
            ui.horizontal(|ui| {
                ui.label(RichText::new(text::tx().set_direction_from).color(t.text2));
                let a = ui.add(egui::TextEdit::singleline(&mut self.from).desired_width(48.0));
                if ui
                    .button(
                        RichText::new(egui_phosphor::regular::ARROWS_LEFT_RIGHT)
                            .family(egui::FontFamily::Name(super::theme::ICON_FAMILY.into())),
                    )
                    .on_hover_text(text::tx().model_swap)
                    .clicked()
                {
                    std::mem::swap(&mut self.from, &mut self.to);
                    save = true;
                }
                ui.label(RichText::new(text::tx().set_direction_to).color(t.text2));
                let b = ui.add(egui::TextEdit::singleline(&mut self.to).desired_width(48.0));
                save |= a.lost_focus() || b.lost_focus();
            });
            if !valid_lang(&self.from) || !valid_lang(&self.to) {
                ui.label(RichText::new(text::tx().set_direction_bad).color(t.danger));
            } else if save {
                self.commit_direction();
            }
        });
    }

    // -----------------------------------------------------------------------
    // YouTube session
    // -----------------------------------------------------------------------

    fn youtube(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        ui.label(text::title(text::tx().set_youtube));
        ui.add_space(8.0);
        ui.label(RichText::new(text::tx().set_yt_note).color(t.text2));
        ui.add_space(8.0);
        let locked = self.broken.is_some();
        let mut save = None;
        Self::card(ui, t, |ui| {
            save = self.yt.show(ui, t, locked);
        });
        if let Some(a) = save
            && self.update(|s| {
                s.youtube = a.clone();
                Ok(())
            })
        {
            self.yt.saved(&a);
            self.say(text::tx().set_yt_saved, false);
        }
    }

    // -----------------------------------------------------------------------
    // Look
    // -----------------------------------------------------------------------

    fn look(&mut self, ui: &mut egui::Ui) {
        ui.label(text::title(text::tx().set_look));
        ui.add_space(8.0);
        ui.label(text::section(text::tx().set_theme));
        let mut theme = self.app.theme;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut theme, Theme::System, text::tx().set_theme_system);
            ui.selectable_value(&mut theme, Theme::Dark, text::tx().set_theme_dark);
            ui.selectable_value(&mut theme, Theme::Light, text::tx().set_theme_light);
        });
        if theme != self.app.theme {
            self.update(|s| {
                s.theme = theme;
                Ok(())
            });
        }
        ui.add_space(12.0);
        ui.label(text::section(text::tx().set_ui_lang));
        let mut choice = self.app.ui_lang;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut choice, UiLang::System, text::tx().set_theme_system);
            ui.selectable_value(&mut choice, UiLang::Tr, text::tx().set_ui_lang_tr);
            ui.selectable_value(&mut choice, UiLang::En, text::tx().set_ui_lang_en);
        });
        if choice != self.app.ui_lang {
            let saved = self.update(|s| {
                s.ui_lang = choice;
                Ok(())
            });
            if saved {
                crate::i18n::set(choice);
                ui.ctx().request_repaint();
            }
        }
        ui.add_space(12.0);
        let mut rm = self.app.reduce_motion;
        if ui.checkbox(&mut rm, text::tx().set_reduce_motion).changed() {
            self.update(|s| {
                s.reduce_motion = rm;
                Ok(())
            });
        }
    }

    // -----------------------------------------------------------------------
    // Confirmation dialogs
    // -----------------------------------------------------------------------

    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some((ei, ki)) = self.confirm_key {
            let masked = self
                .cfg
                .engines
                .get(ei)
                .and_then(|e| e.api_keys.get(ki))
                .map_or_else(|| mask_key(""), |k| mask_key(k));
            let title = text::set_key_del_title(&masked);
            let (mut yes, mut no) = (false, false);
            let m = egui::Modal::new(egui::Id::new("confirm-key")).show(ctx, |ui| {
                ask(ui, &title, text::tx().set_key_del_body, &mut yes, &mut no);
            });
            if yes {
                self.edit_engines(|e| {
                    remove_gemini_key(e, ei, ki);
                    Ok(())
                });
            }
            if yes || no || m.should_close() {
                self.confirm_key = None;
            }
        }
        if let Some(info) = self.confirm_model {
            let title = text::set_model_del_title(info.name);
            let body = model_del_body(info.name == self.cfg.whisper.model);
            let (mut yes, mut no) = (false, false);
            let m = egui::Modal::new(egui::Id::new("confirm-model")).show(ctx, |ui| {
                ask(ui, &title, &body, &mut yes, &mut no);
            });
            if yes {
                let dir = self.models_dir.clone();
                // Off the UI thread; the file listing re-reads next frame.
                let c = ctx.clone();
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(delete_speech_model(&dir, info));
                    c.request_repaint();
                });
                self.deleting = Some(rx);
            }
            if yes || no || m.should_close() {
                self.confirm_model = None;
            }
        }
        if self.confirm_clear {
            let (mut yes, mut no) = (false, false);
            let m = egui::Modal::new(egui::Id::new("confirm-clear")).show(ctx, |ui| {
                ask(
                    ui,
                    text::tx().set_cache_clear_title,
                    text::tx().set_cache_clear_body,
                    &mut yes,
                    &mut no,
                );
            });
            if yes {
                // The session does it: it stops the run and forgets the jobs
                // first, so nothing writes into a folder that is being removed.
                if guard(&self.cache_root).is_ok() {
                    self.clearing = true;
                    self.clear_request = true;
                } else {
                    self.say(text::tx().set_action_failed, true);
                }
            }
            if yes || no || m.should_close() {
                self.confirm_clear = false;
            }
        }
    }
}

fn ui_gap(ui: &mut egui::Ui) {
    ui.add_space(4.0);
}

fn ask(ui: &mut egui::Ui, title: &str, body: &str, yes: &mut bool, no: &mut bool) {
    ui.set_width(360.0);
    ui.label(text::section(title));
    ui.add_space(4.0);
    ui.label(body);
    ui.add_space(16.0);
    ui.horizontal(|ui| {
        *yes = ui.button(text::tx().delete_confirm).clicked();
        *no = ui.button(text::tx().cancel).clicked();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gem(keys: &[&str]) -> EngineConfig {
        let mut e = gemini_engine("x").unwrap();
        e.api_keys = keys.iter().map(|k| (*k).to_string()).collect();
        e
    }

    fn names(engines: &[EngineConfig]) -> Vec<Vec<String>> {
        engines.iter().map(|e| e.models.clone()).collect()
    }

    #[test]
    fn key_mask_shows_at_most_the_last_four() {
        assert_eq!(mask_key("AIzaSyABCDEFGHIJ1234"), "••••••••1234");
        // Short keys show no characters at all.
        assert_eq!(mask_key("abcd"), "••••••••");
        assert_eq!(mask_key("  "), "••••••••");
        let shown = mask_key("AIzaSyABCDEFGHIJ1234");
        assert!(!shown.contains("AIza") && !shown.contains("GHIJ"));
    }

    #[test]
    fn which_file_is_in_effect() {
        assert_eq!(source_of(false, true, 3), Source::App);
        assert_eq!(source_of(false, true, 0), Source::App);
        assert_eq!(source_of(false, false, 2), Source::File);
        assert_eq!(source_of(false, false, 0), Source::None);
        // A broken app.toml wins over everything: nothing is in effect.
        assert_eq!(source_of(true, false, 2), Source::Broken);
        assert!(source_line(Source::App).contains("app.toml"));
        assert!(source_line(Source::File).contains("config.toml"));
    }

    #[test]
    fn engine_and_model_moves_stay_in_bounds() {
        let mut e = vec![gem(&["a"]), ollama_engine("m1").unwrap()];
        e[1].models.push("m2".into());
        assert!(!move_engine(&mut e, 0, true));
        assert!(!move_engine(&mut e, 1, false));
        assert!(move_engine(&mut e, 1, true));
        assert_eq!(e[0].models, vec!["m1", "m2"]);
        assert!(move_model(&mut e, 0, 0, false));
        assert_eq!(e[0].models, vec!["m2", "m1"]);
        assert!(!move_model(&mut e, 0, 1, false));
        assert!(!move_model(&mut e, 0, 0, true));
        assert!(!move_model(&mut e, 9, 0, true));
        assert_eq!(names(&e)[0], vec!["m2", "m1"]);
    }

    #[test]
    fn keys_are_added_once_and_removed_with_their_empty_engine() {
        let mut e = Vec::new();
        add_gemini_key(&mut e, " K1 ").unwrap();
        add_gemini_key(&mut e, "K1").unwrap();
        add_gemini_key(&mut e, "K2").unwrap();
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].api_keys, vec!["K1", "K2"]);
        assert!(add_gemini_key(&mut e, "  ").is_err());
        assert!(!remove_gemini_key(&mut e, 0, 5));
        assert!(remove_gemini_key(&mut e, 0, 0));
        assert_eq!(e[0].api_keys, vec!["K2"]);
        assert!(remove_gemini_key(&mut e, 0, 0));
        assert!(e.is_empty());
    }

    #[test]
    fn ollama_models_join_the_matching_connection() {
        let mut e = Vec::new();
        add_ollama_model(&mut e, "http://localhost:11434/", "a").unwrap();
        add_ollama_model(&mut e, "http://localhost:11434", "b").unwrap();
        add_ollama_model(&mut e, "http://localhost:11434", "b").unwrap();
        add_ollama_model(&mut e, "http://box:1", "c").unwrap();
        assert_eq!(names(&e), vec![vec!["a", "b"], vec!["c"]]);
        assert_eq!(e[0].base_url.as_deref(), Some("http://localhost:11434/v1"));
        assert!(remove_model(&mut e, 1, 0));
        assert_eq!(e.len(), 1);
        assert_eq!(
            ollama_root("http://localhost:11434/v1/"),
            "http://localhost:11434"
        );
        assert!(valid_ollama_url("http://localhost:11434"));
        assert!(!valid_ollama_url("localhost:11434"));
        assert!(!valid_ollama_url("http://"));
    }

    #[test]
    fn download_fraction_is_clamped() {
        assert_eq!(partial_fraction(0, 0), 0.0);
        assert_eq!(partial_fraction(50, 200), 0.25);
        assert_eq!(partial_fraction(300, 200), 1.0);
    }

    #[test]
    fn language_codes_are_two_or_three_letters() {
        assert!(valid_lang("en") && valid_lang(" tr ") && valid_lang("fil"));
        assert!(!valid_lang("") && !valid_lang("e") && !valid_lang("en-US") && !valid_lang("t1"));
    }

    #[test]
    fn measured_quality_is_labelled_and_unmeasured_is_none() {
        let q = quality_label(EngineKind::Gemini, "gemini-3.5-flash-lite", "en", "tr").unwrap();
        assert_eq!(q, "ölçüm 7,9");
        assert!(quality_label(EngineKind::Gemini, "gemini-3.8-flash", "en", "tr").is_none());
        assert!(quality_label(EngineKind::Gemini, "nope", "en", "tr").is_none());
    }

    #[test]
    fn speech_model_delete_removes_file_and_part_inside_chevren() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("chevren").join("models");
        std::fs::create_dir_all(&dir).unwrap();
        let info = &CATALOG[0];
        std::fs::write(model::model_path_in(&dir, info), b"x").unwrap();
        std::fs::write(part_path(&dir, info), b"yy").unwrap();
        assert_eq!(partial_bytes(&dir, info), 2);
        delete_speech_model(&dir, info).unwrap();
        assert!(!model::model_path_in(&dir, info).exists());
        assert_eq!(partial_bytes(&dir, info), 0);
        // Nothing to delete is fine.
        delete_speech_model(&dir, info).unwrap();
    }

    #[test]
    fn deletes_refuse_paths_outside_chevren_or_relative() {
        let tmp = tempfile::tempdir().unwrap();
        let other = tmp.path().join("other");
        std::fs::create_dir_all(&other).unwrap();
        let info = &CATALOG[0];
        std::fs::write(model::model_path_in(&other, info), b"x").unwrap();
        assert!(delete_speech_model(&other, info).is_err());
        assert!(model::model_path_in(&other, info).exists());
        assert!(delete_speech_model(Path::new("models"), info).is_err());
        let dotted = tmp.path().join("chevren").join("..").join("other");
        assert!(delete_speech_model(&dotted, info).is_err());
    }

    fn page(dir: &Path) -> Settings {
        Settings::with_dirs(
            dir.join("chevren").join("config.toml"),
            dir.join("chevren").join("cache"),
            dir.join("chevren").join("models"),
        )
    }

    #[test]
    fn a_key_test_whose_worker_died_is_a_failed_test() {
        let tmp = tempfile::tempdir().unwrap();
        let mut p = page(tmp.path());
        let (tx, rx) = mpsc::channel();
        drop(tx);
        p.key_test = KeyTest::Running(rx);
        p.poll(&egui::Context::default());
        assert!(matches!(
            p.key_test,
            KeyTest::Done(Err(ConnectError::Network))
        ));
    }

    #[test]
    fn leave_saves_the_direction_only_from_playback() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("chevren")).unwrap();
        let mut p = page(tmp.path());
        p.from = "en".into();
        p.to = "de".into();
        p.section = Section::Playback;
        p.leave();
        let saved = AppSettings::load(&p.app_path).unwrap();
        assert_eq!(saved.default_from.as_deref(), Some("en"));
        assert_eq!(saved.default_to.as_deref(), Some("de"));
        assert!(p.changed);
    }

    #[test]
    fn a_typed_direction_is_saved_when_the_page_is_left() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("chevren")).unwrap();
        let mut p = page(tmp.path());
        p.from = "TR".into();
        p.to = "en".into();
        p.commit_direction();
        assert!(p.changed);
        let saved = AppSettings::load(&p.app_path).unwrap();
        assert_eq!(saved.default_from.as_deref(), Some("tr"));
        assert_eq!(saved.default_to.as_deref(), Some("en"));
        // An invalid one is left alone.
        p.changed = false;
        p.from = "türkçe!".into();
        p.commit_direction();
        assert!(!p.changed);
    }

    const FILE_CFG: &str = "[[engines]]\nkind = \"openai_compat\"\nmodels = [\"a\"]\nbase_url = \"http://localhost:11434/v1\"\n";

    #[test]
    fn move_to_app_copies_without_touching_config_toml() {
        let tmp = tempfile::tempdir().unwrap();
        let cfgp = tmp.path().join("chevren").join("config.toml");
        std::fs::create_dir_all(cfgp.parent().unwrap()).unwrap();
        std::fs::write(&cfgp, FILE_CFG).unwrap();
        let before = std::fs::read(&cfgp).unwrap();
        let mut s = page(tmp.path());
        assert_eq!(s.source, Source::File);
        // Editing is refused until the move.
        assert!(!s.edit_engines(|e| add_gemini_key(e, "K")));
        assert!(s.app.engines.is_none());
        let copy = s.file_engines.clone();
        assert!(s.update(|a| {
            a.engines = Some(copy);
            Ok(())
        }));
        assert_eq!(s.source, Source::App);
        assert_eq!(s.cfg.engines[0].models, vec!["a"]);
        assert!(s.edit_engines(|e| add_ollama_model(e, "http://localhost:11434", "z")));
        assert_eq!(std::fs::read(&cfgp).unwrap(), before);
        assert_eq!(s.cfg.engines[0].models, vec!["a", "z"]);
    }

    #[test]
    fn broken_app_toml_makes_the_page_broken_and_locked() {
        let tmp = tempfile::tempdir().unwrap();
        let cfgp = tmp.path().join("chevren").join("config.toml");
        std::fs::create_dir_all(cfgp.parent().unwrap()).unwrap();
        std::fs::write(&cfgp, FILE_CFG).unwrap();
        std::fs::write(cfgp.with_file_name("app.toml"), "engines = [[[").unwrap();
        let s = page(tmp.path());
        assert_eq!(s.source, Source::Broken);
        assert!(s.is_locked() && s.broken.is_some());
    }

    #[test]
    fn a_key_is_addable_unless_refused_or_untested() {
        assert!(key_addable(Some(&Ok(()))));
        assert!(key_addable(Some(&Err(ConnectError::Network))));
        assert!(!key_addable(Some(&Err(ConnectError::BadKey))));
        assert!(!key_addable(None));
    }

    #[test]
    fn direction_saves_only_when_it_changed_and_is_valid() {
        assert_eq!(direction_to_save("en", "tr", "en", "tr"), None);
        assert_eq!(direction_to_save(" EN ", "tr", "en", "tr"), None);
        assert_eq!(
            direction_to_save("tr", "en", "en", "tr"),
            Some(("tr".into(), "en".into()))
        );
        assert_eq!(direction_to_save("e", "en", "en", "tr"), None);
    }

    #[test]
    fn a_fresh_lock_means_downloading_and_a_missing_one_does_not() {
        let tmp = tempfile::tempdir().unwrap();
        let info = &CATALOG[0];
        assert!(!lock_is_live(tmp.path(), info));
        std::fs::write(
            format!("{}.lock", part_path(tmp.path(), info).display()),
            b"",
        )
        .unwrap();
        assert!(lock_is_live(tmp.path(), info));
    }

    #[test]
    fn delete_dialog_texts_name_the_target_and_warn_when_in_use() {
        assert!(text::set_key_del_title(&mask_key("AIzaSyABCDEFGHIJ1234")).contains("1234"));
        assert!(text::set_model_del_title("tiny").contains("tiny"));
        assert!(model_del_body(true).contains(text::tx().set_model_del_in_use));
        assert!(!model_del_body(false).contains(text::tx().set_model_del_in_use));
    }

    #[test]
    fn a_broken_app_toml_is_not_overwritten_by_an_edit() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = page(tmp.path());
        std::fs::create_dir_all(tmp.path().join("chevren")).unwrap();
        let p = tmp.path().join("chevren").join("app.toml");
        std::fs::write(&p, "engines = [[[").unwrap();
        assert!(!s.edit_engines(|e| add_gemini_key(e, "SECRETKEY")));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "engines = [[[");
        assert!(
            s.note
                .as_ref()
                .is_some_and(|(m, e)| *e && !m.contains("SECRETKEY"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn saved_keys_land_in_a_private_file() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let mut s = page(tmp.path());
        assert!(s.edit_engines(|e| add_gemini_key(e, "AIzaSyABCDEFGHIJ1234")));
        let p = tmp.path().join("chevren").join("app.toml");
        let mode = std::fs::metadata(&p).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(s.cfg.engines[0].api_keys, vec!["AIzaSyABCDEFGHIJ1234"]);
        assert!(s.changed);
    }
}
