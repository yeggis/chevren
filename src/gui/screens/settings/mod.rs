//! The Settings screen (spec §7.4): a category list on the left (chips above
//! the content under 1300 px), the content column at most 1200 px wide, and
//! one file per section. Network, deletion, downloads and service setup run
//! on their own threads; the page only polls their results. Gemini keys are
//! shown masked (last four characters at most), never logged, and written
//! only through `AppSettings` (0600). `config.toml` is never written.

mod advanced;
mod cache;
mod connections;
pub mod logic;
mod look;
mod order;
mod playback;
mod speech;
mod youtube;

pub use advanced::{delete_confirmed, wipe_may_start};
pub use speech::{HardwareProbe, hardware_line, size_label, weak_hardware};

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};

use eframe::egui::{self, Align, Layout, Margin, Rect, RichText, Sense, Stroke, UiBuilder};
use eframe::egui::{pos2, vec2};
use egui_phosphor::regular as ph;

pub use logic::Downloads;
use logic::{OLLAMA_ROOT, Source, load_file_engines, ollama_root, source_of};

use crate::app_settings::AppSettings;
use crate::asr::model::{self, ModelInfo};
use crate::config::{Config, EngineConfig, EngineKind, Profile};
use crate::gui::connect::ConnectError;
use crate::gui::shell::{self, Route};
use crate::gui::text;
use crate::gui::theme::Tokens;
use crate::gui::ui::{
    Btn, BtnKind, DialogResult, Tip, chip, dialog, icon_font, list_nav_item, medium,
};
use crate::usage::UsageReport;

/// The eight categories, in the order the list shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsSection {
    Connections,
    Order,
    Speech,
    Youtube,
    Playback,
    Look,
    Cache,
    Advanced,
}

impl SettingsSection {
    pub const ALL: [SettingsSection; 8] = [
        SettingsSection::Connections,
        SettingsSection::Order,
        SettingsSection::Speech,
        SettingsSection::Youtube,
        SettingsSection::Playback,
        SettingsSection::Look,
        SettingsSection::Cache,
        SettingsSection::Advanced,
    ];

    pub fn label(self) -> &'static str {
        let t = text::tx();
        match self {
            SettingsSection::Connections => t.set_connections,
            SettingsSection::Order => t.set_order,
            SettingsSection::Speech => t.set_speech,
            SettingsSection::Youtube => t.set_youtube,
            SettingsSection::Playback => t.set_playback,
            SettingsSection::Look => t.set_look,
            SettingsSection::Cache => t.set_cache,
            SettingsSection::Advanced => t.set_advanced,
        }
    }
}

/// From this window width the categories are a vertical list on the left;
/// below it they are wrapped chips above the content.
pub fn nav_vertical(window_w: f32) -> bool {
    window_w >= 1300.0
}

/// What the page asks the window to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsAction {
    /// Something was saved: the window re-reads the settings and config.
    Changed,
    /// Esc: back to the library.
    Back,
    /// All personal data was deleted: the window must end without saving anything.
    Wiped,
}

/// What the window lends the page for one frame.
pub struct SettingsCtx<'a> {
    pub downloads: &'a mut Downloads,
    /// Today's request counts (for the key status lines).
    pub usage: Option<&'a UsageReport>,
    /// The machine's hardware, scanned in the background.
    pub hardware: &'a HardwareProbe,
}

pub(crate) enum KeyTest {
    Idle,
    Running(Receiver<Result<(), ConnectError>>),
    Done(Result<(), ConnectError>),
}

pub(crate) enum Ollama {
    Idle,
    Checking(Receiver<Result<Vec<String>, ConnectError>>),
    Found(Vec<String>),
    Failed,
}

pub(crate) enum Size {
    Unknown,
    Measuring(Receiver<u64>),
    Known(u64),
}

pub struct SettingsScreen {
    pub(crate) config_path: PathBuf,
    pub(crate) app_path: PathBuf,
    pub(crate) cache_root: PathBuf,
    pub(crate) models_dir: PathBuf,
    pub(crate) section: SettingsSection,
    pub(crate) app: AppSettings,
    /// `app.toml` could not be read (why, in a few words): edits are refused.
    pub(crate) broken: Option<String>,
    pub(crate) cfg: Config,
    pub(crate) file_engines: Vec<EngineConfig>,
    pub(crate) source: Source,
    pub(crate) note: Option<(String, bool)>,
    pub(crate) changed: bool,
    pub(crate) back: bool,
    // Connections
    pub(crate) key: String,
    pub(crate) key_test: KeyTest,
    pub(crate) confirm_key: Option<(usize, usize)>,
    pub(crate) url: String,
    pub(crate) ollama: Ollama,
    // Speech
    pub(crate) deleting: Option<Receiver<std::io::Result<()>>>,
    pub(crate) confirm_model: Option<&'static ModelInfo>,
    // Cache
    pub(crate) size: Size,
    pub(crate) confirm_clear: bool,
    /// The cache is being cleared (by the session; see `take_clear_request`).
    pub(crate) clearing: bool,
    /// The user confirmed: the window must send the clear to the session.
    pub(crate) clear_request: bool,
    /// "Delete everything" was confirmed: the window stops background work.
    pub(crate) wipe_stop_request: bool,
    /// The deletion failed: the stopped work may resume.
    pub(crate) wipe_failed: bool,
    // Playback
    pub(crate) watch: Option<(bool, Receiver<Result<(), String>>)>,
    pub(crate) from: String,
    pub(crate) to: String,
    // YouTube session
    pub(crate) yt: crate::gui::youtube_ui::YoutubeForm,
    // Look
    /// The transparency knob's value while it is being dragged.
    pub(crate) alpha_live: Option<f32>,
    // Playback: which side's language list is open (0 source, 1 target).
    pub(crate) dir_menu: Option<u8>,
    // Advanced
    /// `chevren://` registration in progress (`true` = removing).
    pub(crate) proto: Option<(bool, Receiver<Result<(), String>>)>,
    /// Where chevren's personal files are; `None` disables "delete all".
    pub(crate) locations: Option<crate::uninstall::Locations>,
    pub(crate) wipe: Option<advanced::Wipe>,
    /// The deletion finished.
    pub(crate) wiped: bool,
}

pub(crate) fn tip(name: &'static str, what: &str) -> Tip {
    Tip::new(name, what.to_string())
}

impl SettingsScreen {
    pub fn new(config_path: PathBuf, cache_root: PathBuf) -> Self {
        let mut s = Self::with_dirs(config_path, cache_root, model::models_dir());
        s.locations = crate::uninstall::Locations::from_env();
        s
    }

    pub(crate) fn with_dirs(
        config_path: PathBuf,
        cache_root: PathBuf,
        models_dir: PathBuf,
    ) -> Self {
        let mut s = SettingsScreen {
            app_path: AppSettings::path_beside(&config_path),
            config_path,
            cache_root,
            models_dir,
            section: SettingsSection::Connections,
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
            wipe_stop_request: false,
            wipe_failed: false,
            watch: None,
            from: String::new(),
            to: String::new(),
            yt: crate::gui::youtube_ui::YoutubeForm::default(),
            alpha_live: None,
            dir_menu: None,
            proto: None,
            // Only `new` points at the real folders; tests and snapshots
            // that go through `with_dirs` can never delete them.
            locations: None,
            wipe: None,
            wiped: false,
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
        self.section = SettingsSection::Connections;
        self.note = None;
        self.size = Size::Unknown;
        self.ollama = Ollama::Idle;
        self.yt.reset(&self.app.youtube);
    }

    pub(crate) fn reload(&mut self) {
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

    pub(crate) fn say(&mut self, msg: impl Into<String>, error: bool) {
        self.note = Some((msg.into(), error));
    }

    /// Edits `app.toml` (re-read first, so nothing else in it is lost) and
    /// refreshes the page. A broken file is never overwritten.
    pub(crate) fn update(
        &mut self,
        f: impl FnOnce(&mut AppSettings) -> Result<(), String>,
    ) -> bool {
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

    pub(crate) fn edit_engines(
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
    pub(crate) fn is_locked(&self) -> bool {
        matches!(self.source, Source::File | Source::Broken)
    }

    fn any_modal(&self) -> bool {
        self.confirm_key.is_some()
            || self.confirm_model.is_some()
            || self.confirm_clear
            || self.wipe.is_some()
    }

    // -----------------------------------------------------------------------
    // Polling background work
    // -----------------------------------------------------------------------

    pub(crate) fn poll(&mut self, ctx: &egui::Context) {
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
        self.poll_proto();
        self.poll_wipe(ctx);
    }

    // -----------------------------------------------------------------------
    // Hooks the window calls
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

    /// Called on every way out of the page (sidebar, Esc): a direction typed
    /// in Playback is saved even though no focus loss was seen.
    pub fn leave(&mut self) {
        if self.section == SettingsSection::Playback {
            self.commit_direction();
        }
    }

    // -----------------------------------------------------------------------
    // Frame
    // -----------------------------------------------------------------------

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        t: &Tokens,
        sc: &mut SettingsCtx,
    ) -> Option<SettingsAction> {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        // The note names the download that failed (a speech model and an
        // Ollama pull do not share one unlabeled flag).
        if let Some(name) = sc.downloads.take_failed_speech() {
            self.say(text::set_download_failed_named(name), true);
        }
        if let Some(name) = sc.downloads.take_failed_pull() {
            self.say(text::set_download_failed_named(&name), true);
        }
        // A pulled model shows as installed once Ollama is asked again.
        if sc.downloads.take_pulled().is_some() {
            self.ollama = Ollama::Idle;
        }
        let typing = ctx.wants_keyboard_input();
        if !self.any_modal() && !typing && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.back = true;
        }
        let window_w = ctx.screen_rect().width();
        let cw = shell::content_width(window_w, Route::Settings).max(0.0);
        let panel = ui.max_rect();
        let left = panel.left() + ((panel.width() - cw) / 2.0).max(0.0);
        let col = Rect::from_min_size(pos2(left, panel.top()), vec2(cw, panel.height()));
        let vertical = nav_vertical(window_w);
        ui.scope_builder(UiBuilder::new().max_rect(col), |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            ui.add_space(if window_w >= 900.0 { 32.0 } else { 24.0 });
            // Same 40 px title row as the other screens, so titles line up.
            ui.allocate_ui_with_layout(
                vec2(cw, 40.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(text::title(text::tx().settings).color(t.text));
                },
            );
            ui.add_space(12.0);
            let top = ui.cursor().min.y;
            if vertical {
                const NAV_W: f32 = 200.0;
                const GAP: f32 = 32.0;
                let nav = Rect::from_min_max(
                    pos2(col.left(), top),
                    pos2(col.left() + NAV_W, col.bottom()),
                );
                let body = Rect::from_min_max(
                    pos2(col.left() + NAV_W + GAP, top),
                    pos2(col.right(), col.bottom()),
                );
                ui.scope_builder(UiBuilder::new().max_rect(nav), |ui| {
                    ui.spacing_mut().item_spacing = vec2(0.0, 4.0);
                    self.nav_list(ui, t);
                });
                ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.content(ui, &ctx, t, sc));
                });
            } else {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.nav_chips(ui, t);
                        ui.add_space(16.0);
                        self.content(ui, &ctx, t, sc);
                    });
            }
        });
        self.dialogs(&ctx, t);
        if self.wiped {
            return Some(SettingsAction::Wiped);
        }
        if self.back {
            self.back = false;
            self.leave();
            // `changed` stays set: the window takes the settings in on its way back.
            return Some(SettingsAction::Back);
        }
        std::mem::take(&mut self.changed).then_some(SettingsAction::Changed)
    }

    fn pick(&mut self, s: SettingsSection) {
        if s != self.section {
            if self.section == SettingsSection::Playback {
                self.commit_direction();
            }
            self.section = s;
            self.dir_menu = None;
        }
    }

    fn nav_list(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        for s in SettingsSection::ALL {
            let tp = tip(s.label(), &text::set_nav_tip(s.label()));
            if list_nav_item(ui, t, s.label(), self.section == s, tp).clicked() {
                self.pick(s);
            }
        }
    }

    fn nav_chips(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            for s in SettingsSection::ALL {
                let tp = tip(s.label(), &text::set_nav_tip(s.label()));
                if chip(ui, t, s.label(), self.section == s, None, tp).clicked() {
                    self.pick(s);
                }
            }
        });
    }

    fn content(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        t: &Tokens,
        sc: &mut SettingsCtx,
    ) {
        if let Some(why) = &self.broken {
            ui.label(RichText::new(text::set_file_broken(why)).color(t.danger));
            ui.add_space(8.0);
        }
        match self.section {
            SettingsSection::Connections => self.connections(ui, ctx, t, sc.usage),
            SettingsSection::Order => self.order(ui, t),
            SettingsSection::Speech => self.speech(ui, ctx, t, sc),
            SettingsSection::Youtube => self.youtube(ui, t),
            SettingsSection::Playback => self.playback(ui, t),
            SettingsSection::Look => self.look(ui, t),
            SettingsSection::Cache => self.cache(ui, ctx, t),
            SettingsSection::Advanced => self.advanced(ui, t),
        }
        if let Some((msg, err)) = &self.note {
            ui.add_space(12.0);
            let c = if *err { t.danger } else { t.text2 };
            ui.label(RichText::new(msg).color(c));
        }
        ui.add_space(32.0);
    }

    // -----------------------------------------------------------------------
    // Confirmation dialogs
    // -----------------------------------------------------------------------

    fn dialogs(&mut self, ctx: &egui::Context, t: &Tokens) {
        self.wipe_dialog(ctx, t);
        if let Some((ei, ki)) = self.confirm_key {
            let masked = self
                .cfg
                .engines
                .get(ei)
                .and_then(|e| e.api_keys.get(ki))
                .map_or_else(|| logic::mask_key(""), |k| logic::mask_key(k));
            let title = text::set_key_del_title(&masked);
            match confirm(ctx, t, "confirm-key", &title, text::tx().set_key_del_body) {
                Some(true) => {
                    self.edit_engines(|e| {
                        logic::remove_gemini_key(e, ei, ki);
                        Ok(())
                    });
                    self.confirm_key = None;
                }
                Some(false) => self.confirm_key = None,
                None => {}
            }
        }
        if let Some(info) = self.confirm_model {
            let title = text::set_model_del_title(info.name);
            let body = logic::model_del_body(info.name == self.cfg.whisper.model);
            match confirm(ctx, t, "confirm-model", &title, &body) {
                Some(true) => {
                    let dir = self.models_dir.clone();
                    // Off the UI thread; the file listing re-reads next frame.
                    let c = ctx.clone();
                    let (tx, rx) = std::sync::mpsc::channel();
                    std::thread::spawn(move || {
                        let _ = tx.send(logic::delete_speech_model(&dir, info));
                        c.request_repaint();
                    });
                    self.deleting = Some(rx);
                    self.confirm_model = None;
                }
                Some(false) => self.confirm_model = None,
                None => {}
            }
        }
        if self.confirm_clear {
            match confirm(
                ctx,
                t,
                "confirm-clear",
                text::tx().set_cache_clear_title,
                text::tx().set_cache_clear_body,
            ) {
                Some(true) => {
                    // The session does it: it stops the run and forgets the jobs
                    // first, so nothing writes into a folder that is being removed.
                    if logic::guard(&self.cache_root).is_ok() {
                        self.clearing = true;
                        self.clear_request = true;
                    } else {
                        self.say(text::tx().set_action_failed, true);
                    }
                    self.confirm_clear = false;
                }
                Some(false) => self.confirm_clear = false,
                None => {}
            }
        }
    }
}

/// A yes/no dialog: `Some(true)` confirmed, `Some(false)` cancelled.
fn confirm(
    ctx: &egui::Context,
    t: &Tokens,
    id: &'static str,
    title: &str,
    body: &str,
) -> Option<bool> {
    dialog(ctx, t, egui::Id::new(id), title, |ui| {
        ui.label(RichText::new(body).color(t.text2));
        ui.add_space(20.0);
        let mut out = None;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let yes = tip(text::tx().delete_confirm, title);
            if Btn::new(text::tx().delete_confirm, yes)
                .kind(BtnKind::Danger)
                .show(ui, t)
                .clicked()
            {
                out = Some(DialogResult::Confirm);
            }
            let no = tip(text::tx().cancel, text::tx().set_tip_cancel);
            if Btn::new(text::tx().cancel, no).show(ui, t).clicked() {
                out = Some(DialogResult::Cancel);
            }
        });
        out
    })
    .map(|r| r == DialogResult::Confirm)
}

// ---------------------------------------------------------------------------
// Card and row building blocks
// ---------------------------------------------------------------------------

/// A card without padding: its parts (header, rows) bring their own, so the
/// dividers run edge to edge.
pub(crate) fn card(ui: &mut egui::Ui, t: &Tokens, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(t.surface)
        .stroke(Stroke::new(1.0_f32, t.line))
        .corner_radius(16)
        .inner_margin(0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            add(ui);
        });
    ui.add_space(16.0);
}

/// Card title (15/600) and one help line (13 `text2`).
pub(crate) fn card_header(ui: &mut egui::Ui, t: &Tokens, title: &str, help: &str) {
    egui::Frame::new()
        .inner_margin(Margin {
            left: 20,
            right: 20,
            top: 18,
            bottom: 16,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(text::section(title).color(t.text));
            ui.add_space(4.0);
            ui.label(text::help(help).color(t.text2));
        });
}

/// A padded strip inside a card, with a divider above it when asked.
pub(crate) fn card_pad<R>(
    ui: &mut egui::Ui,
    t: &Tokens,
    divider: bool,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let out = egui::Frame::new()
        .inner_margin(Margin::symmetric(20, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        });
    if divider {
        let r = out.response.rect;
        ui.painter()
            .hline(r.x_range(), r.top(), Stroke::new(1.0_f32, t.line));
    }
    out.inner
}

fn regular(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name(text::FAMILY_REGULAR.into()))
}

fn elided(
    ui: &egui::Ui,
    s: &str,
    font: egui::FontId,
    color: egui::Color32,
    max_w: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(s.to_string(), font, color);
    job.wrap = egui::text::TextWrapping {
        max_width: max_w.max(0.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    ui.fonts(|f| f.layout_job(job))
}

/// One 65 px list row of a card: icon, title (14/500) with a detail line
/// (13 `text2`) under it, and `right` drawn at the right edge. A long title
/// is cut with an ellipsis instead of running under the controls.
pub(crate) fn list_row(
    ui: &mut egui::Ui,
    t: &Tokens,
    icon: &'static str,
    icon_color: egui::Color32,
    title: &str,
    detail: &str,
    right: impl FnOnce(&mut egui::Ui),
) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 65.0), Sense::hover());
    ui.painter()
        .hline(rect.x_range(), rect.top(), Stroke::new(1.0_f32, t.line));
    let right_rect = Rect::from_min_max(
        pos2(rect.left() + 60.0, rect.top()),
        pos2(rect.right() - 20.0, rect.bottom()),
    );
    let used = ui
        .scope_builder(
            UiBuilder::new()
                .max_rect(right_rect)
                .layout(Layout::right_to_left(Align::Center)),
            |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                right(ui);
            },
        )
        .response
        .rect;
    let text_left = rect.left() + 52.0;
    let stop = if used.width() > 0.0 {
        used.left() - 12.0
    } else {
        rect.right() - 20.0
    };
    let p = ui.painter();
    p.text(
        pos2(rect.left() + 29.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        icon,
        icon_font(18.0),
        icon_color,
    );
    let g1 = elided(ui, title, medium(14.0), t.text, stop - text_left);
    let g2 = elided(ui, detail, regular(13.0), t.text2, stop - text_left);
    let h = g1.size().y + 2.0 + g2.size().y;
    let y = rect.center().y - h / 2.0;
    let p = ui.painter();
    let y2 = y + g1.size().y + 2.0;
    p.galley(pos2(text_left, y), g1, t.text);
    p.galley(pos2(text_left, y2), g2, t.text2);
}

/// The parts of a control row in the order to draw them so that index 0 ends
/// up leftmost: reversed inside the right-to-left row of a wide
/// [`setting_row`], as given inside the stacked (left-to-right) one.
pub(crate) fn ordered<const N: usize>(ui: &egui::Ui, mut parts: [usize; N]) -> [usize; N] {
    if ui.layout().main_dir() == egui::Direction::RightToLeft {
        parts.reverse();
    }
    parts
}

/// A setting: title (14/500) and one help line (13 `text2`) on the left, the
/// control on the right, vertically centred. Under 900 px the control drops
/// below the text.
pub fn setting_row(
    ui: &mut egui::Ui,
    t: &Tokens,
    title: &str,
    help: &str,
    control: impl FnOnce(&mut egui::Ui),
) {
    let w = ui.available_width();
    let stacked = ui.ctx().screen_rect().width() < 900.0;
    let text_w = if stacked { w } else { (w * 0.55).max(120.0) };
    let g1 = ui.fonts(|f| f.layout_no_wrap(title.to_string(), medium(14.0), t.text));
    let g2 = ui.fonts(|f| f.layout(help.to_string(), regular(13.0), t.text2, text_w));
    let text_h = g1.size().y + 2.0 + g2.size().y;
    if stacked {
        let (rect, _) = ui.allocate_exact_size(vec2(w, text_h), Sense::hover());
        let y2 = rect.top() + g1.size().y + 2.0;
        ui.painter().galley(rect.left_top(), g1, t.text);
        ui.painter().galley(pos2(rect.left(), y2), g2, t.text2);
        ui.add_space(10.0);
        ui.horizontal(|ui| control(ui));
        return;
    }
    inline_row(ui, t, title, help, text_w, control);
}

/// A row whose control is a small switch: it stays at the right edge at any
/// width (only wide controls drop below the text in a narrow window), and the
/// text takes what is left.
pub fn switch_row(
    ui: &mut egui::Ui,
    t: &Tokens,
    title: &str,
    help: &str,
    control: impl FnOnce(&mut egui::Ui),
) {
    let text_w = (ui.available_width() - SWITCH_W - 16.0).max(120.0);
    inline_row(ui, t, title, help, text_w, control);
}

/// Room the switch needs at the right edge.
const SWITCH_W: f32 = 48.0;

/// Text on the left (`text_w` wide), the control right-aligned beside it.
fn inline_row(
    ui: &mut egui::Ui,
    t: &Tokens,
    title: &str,
    help: &str,
    text_w: f32,
    control: impl FnOnce(&mut egui::Ui),
) {
    let w = ui.available_width();
    let g1 = ui.fonts(|f| f.layout_no_wrap(title.to_string(), medium(14.0), t.text));
    let g2 = ui.fonts(|f| f.layout(help.to_string(), regular(13.0), t.text2, text_w));
    let text_h = g1.size().y + 2.0 + g2.size().y;
    let row_h = text_h.max(36.0);
    let (rect, _) = ui.allocate_exact_size(vec2(w, row_h), Sense::hover());
    let y = rect.center().y - text_h / 2.0;
    let y2 = y + g1.size().y + 2.0;
    ui.painter().galley(pos2(rect.left(), y), g1, t.text);
    ui.painter().galley(pos2(rect.left(), y2), g2, t.text2);
    let ctl = Rect::from_min_max(
        pos2(rect.left() + text_w + 16.0, rect.top()),
        rect.right_bottom(),
    );
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(ctl)
            .layout(Layout::right_to_left(Align::Center)),
        control,
    );
}

/// The footer line "i  text" under the cards.
pub(crate) fn info_line(ui: &mut egui::Ui, t: &Tokens, s: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(RichText::new(ph::INFO).font(icon_font(14.0)).color(t.text3));
        ui.label(text::help(s).color(t.text3));
    });
}

#[cfg(test)]
mod tests {
    use super::logic::{add_gemini_key, add_ollama_model};
    use super::*;
    use std::path::Path;
    use std::sync::mpsc;

    #[test]
    fn nav_switches_at_1300() {
        assert!(!nav_vertical(1299.));
        assert!(nav_vertical(1300.));
    }

    #[test]
    fn sections_in_spec_order() {
        let all = SettingsSection::ALL;
        assert_eq!(all.len(), 8);
        assert_eq!(all[0], SettingsSection::Connections);
        assert_eq!(all[1], SettingsSection::Order);
        assert_eq!(all[7], SettingsSection::Advanced);
    }

    #[test]
    fn every_section_has_a_label_in_both_languages() {
        for l in [crate::i18n::Lang::Tr, crate::i18n::Lang::En] {
            let _g = crate::i18n::test_lock(l);
            for s in SettingsSection::ALL {
                assert!(!s.label().is_empty());
            }
        }
        let _g = crate::i18n::test_lock(crate::i18n::Lang::En);
        assert_eq!(SettingsSection::Advanced.label(), "Advanced");
    }

    fn page(dir: &Path) -> SettingsScreen {
        SettingsScreen::with_dirs(
            dir.join("chevren").join("config.toml"),
            dir.join("chevren").join("cache"),
            dir.join("chevren").join("models"),
        )
    }

    #[test]
    fn a_running_wipe_is_polled_without_drawing_the_page() {
        let tmp = tempfile::tempdir().unwrap();
        let mut p = page(tmp.path());
        let ctx = egui::Context::default();
        let (tx, rx) = mpsc::channel();
        p.wipe = Some(advanced::Wipe {
            input: String::new(),
            state: advanced::WipeState::Running(rx),
        });
        assert!(p.blocks_leaving());
        assert!(!p.poll_wipe_end(&ctx));
        assert!(p.blocks_leaving());
        tx.send(Ok((3, false))).unwrap();
        assert!(p.poll_wipe_end(&ctx));
        assert!(!p.blocks_leaving());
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
        p.section = SettingsSection::Playback;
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

    #[test]
    fn the_page_draws_in_both_languages_at_three_widths() {
        for l in [crate::i18n::Lang::Tr, crate::i18n::Lang::En] {
            let _g = crate::i18n::test_lock(l);
            for w in [1900.0_f32, 1100.0, 700.0] {
                let tmp = tempfile::tempdir().unwrap();
                let mut p = page(tmp.path());
                p.entered();
                let ctx = egui::Context::default();
                let t = Tokens::dark();
                crate::gui::theme::install(&ctx, &t, true);
                let mut dl = Downloads::default();
                let probe = HardwareProbe::fixed(crate::hardware::Hardware::default());
                for section in SettingsSection::ALL {
                    p.section = section;
                    for _ in 0..2 {
                        let raw = egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(w, 900.))),
                            ..Default::default()
                        };
                        let _ = ctx.run(raw, |ctx| {
                            egui::CentralPanel::default().show(ctx, |ui| {
                                let mut sc = SettingsCtx {
                                    downloads: &mut dl,
                                    usage: None,
                                    hardware: &probe,
                                };
                                p.show(ui, &t, &mut sc);
                            });
                        });
                    }
                }
            }
        }
    }
}
