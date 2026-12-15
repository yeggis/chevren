//! First run (figma 6-2 / 6-52 / 6-102 / 13-721): one page, two ways to get
//! translation. Cloud (a Gemini key, tested before it is saved) and On this
//! computer (Ollama, probed at `localhost:11434`). The hardware scan picks the
//! way and the model to start with; a model that is not installed is only
//! downloaded after the click on "Kaydet ve başla", and the button says how
//! big it is. The key is masked in its field, never logged and leaves memory
//! once it is saved. Built only from `gui::ui` controls.

use std::path::Path;
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{
    self, Align, Align2, CornerRadius, Layout, Margin, Rect, RichText, Sense, Stroke, UiBuilder,
    pos2, vec2,
};
use egui_phosphor::regular as ph;

use super::settings::{
    Downloads, HardwareProbe, hardware_line, logic::GEMINI_BASE, logic::OLLAMA_ROOT,
    logic::quality_label, size_label, tip, weak_hardware,
};
use crate::config::EngineKind;
use crate::gui::connect::{self, ConnectError};
use crate::gui::first_run::{gemini_engine, ollama_engine, save_engine, spawn};
use crate::gui::launcher;
use crate::gui::text;
use crate::gui::theme::Tokens;
use crate::gui::ui::{
    Btn, BtnKind, TagKind, Tip, icon_font, link_text, medium, mix, progress_bar, radio,
    secret_field, tag_chip,
};
use crate::hardware::{CatalogModel, Hardware, Source, Tier, tiers};
use crate::model_quality;

/// Content column: at most this wide, centred.
const COLUMN_W: f32 = 880.0;
/// Two cards side by side from this window width; under it they stack.
const TWO_COLUMNS_FROM: f32 = 900.0;
const FIELD_H: f32 = 40.0;
const ROW_H: f32 = 44.0;

// ---------------------------------------------------------------------------
// Pure state (unit tested)
// ---------------------------------------------------------------------------

/// The one line a card can carry besides its normal content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstRunState {
    /// Nothing to say.
    Ready,
    /// The service refused the key.
    KeyBad,
    /// The key could not be checked: no answer from the service.
    NoNetwork,
    /// Nothing answers at the Ollama address.
    NoOllama,
    /// Ollama is there, but there is no model to choose.
    NoModel,
    /// `app.toml` could not be written.
    SaveFailed,
    /// The model download failed.
    PullFailed,
}

impl FirstRunState {
    /// The line, in the interface language.
    pub fn message(self) -> Option<String> {
        let tx = text::tx();
        match self {
            FirstRunState::Ready => None,
            FirstRunState::KeyBad => Some(ConnectError::BadKey.to_string()),
            FirstRunState::NoNetwork => Some(ConnectError::Network.to_string()),
            FirstRunState::NoOllama => Some(tx.first_local_none.to_string()),
            FirstRunState::NoModel => Some(tx.first_local_empty.to_string()),
            FirstRunState::SaveFailed => Some(tx.first_save_failed.to_string()),
            FirstRunState::PullFailed => Some(tx.fr_pull_failed.to_string()),
        }
    }

    /// Drawn in the danger colour; the others are only information.
    pub fn is_error(self) -> bool {
        matches!(
            self,
            FirstRunState::KeyBad
                | FirstRunState::NoNetwork
                | FirstRunState::SaveFailed
                | FirstRunState::PullFailed
        )
    }
}

/// What the last key test says.
pub fn key_state(r: Option<&Result<(), ConnectError>>) -> FirstRunState {
    match r {
        Some(Err(ConnectError::BadKey)) => FirstRunState::KeyBad,
        Some(Err(ConnectError::Network)) => FirstRunState::NoNetwork,
        _ => FirstRunState::Ready,
    }
}

/// What the Ollama probe says, given how many models the card can offer.
pub fn local_state(o: &Ollama, offered: usize) -> FirstRunState {
    match o {
        Ollama::Missing => FirstRunState::NoOllama,
        Ollama::Found(_) if offered == 0 => FirstRunState::NoModel,
        _ => FirstRunState::Ready,
    }
}

/// Ollama names a model with its tag; no tag means `latest`.
fn tagged(name: &str) -> String {
    if name.contains(':') {
        name.to_string()
    } else {
        format!("{name}:latest")
    }
}

pub fn same_model(a: &str, b: &str) -> bool {
    tagged(a) == tagged(b)
}

/// The quality table cut down to one language pair, so `tiers` ranks only what
/// was measured for the pair the user translates.
fn pair_table(from: &str, to: &str) -> model_quality::Table {
    let full = model_quality::table();
    let key = format!("{}-{}", from.to_lowercase(), to.to_lowercase());
    model_quality::Table {
        schema: full.schema,
        measured: full.measured.clone(),
        method: full.method.clone(),
        pairs: full
            .pairs
            .iter()
            .filter(|(k, _)| **k == key)
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    }
}

/// The catalog's recommended local translation model for this machine and this
/// language pair; none for a weak or unknown machine, and never a model without
/// a measurement for the pair.
pub fn recommended_model(hw: &Hardware, from: &str, to: &str) -> Option<&'static CatalogModel> {
    if weak_hardware(hw) {
        return None;
    }
    tiers(hw, Source::Ollama, &pair_table(from, to))
        .into_iter()
        .find(|(_, t)| *t == Tier::Recommended)
        .map(|(m, _)| m)
}

/// Where the page starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Preselect {
    Gemini,
    Ollama(String),
}

/// Weak or unknown hardware starts on Gemini; a capable one on the recommended
/// model (the installed spelling of its name when it is installed).
pub fn preselect(hw: &Hardware, ollama_models: &[String], from: &str, to: &str) -> Preselect {
    match recommended_model(hw, from, to) {
        None => Preselect::Gemini,
        Some(m) => Preselect::Ollama(
            ollama_models
                .iter()
                .find(|x| same_model(x, &m.name))
                .cloned()
                .unwrap_or_else(|| m.name.clone()),
        ),
    }
}

/// One radio of the Ollama card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub name: String,
    pub installed: bool,
    pub recommended: bool,
    /// Download size in MiB when it is not installed.
    pub size_mb: u64,
    /// The quality table has a measurement for this language pair.
    pub measured: bool,
}

/// The installed models, plus the recommended one when it is missing. The
/// recommended one comes first.
pub fn candidates(
    hw: Option<&Hardware>,
    installed: &[String],
    from: &str,
    to: &str,
) -> Vec<Candidate> {
    let rec = hw.and_then(|h| recommended_model(h, from, to));
    let measured = |n: &str| quality_label(EngineKind::OpenaiCompat, n, from, to).is_some();
    let mut out: Vec<Candidate> = installed
        .iter()
        .map(|n| Candidate {
            name: n.clone(),
            installed: true,
            recommended: rec.is_some_and(|m| same_model(&m.name, n)),
            size_mb: 0,
            measured: measured(n),
        })
        .collect();
    if let Some(m) = rec
        && !out.iter().any(|c| c.recommended)
    {
        out.push(Candidate {
            name: m.name.clone(),
            installed: false,
            recommended: true,
            size_mb: m.size_mb,
            measured: measured(&m.name),
        });
    }
    // Stable: the recommended one first, the rest in Ollama's order.
    out.sort_by_key(|c| !c.recommended);
    out
}

/// "Kaydet ve başla", or with the size of the model it will download.
pub fn start_label(download_mb: Option<u64>) -> String {
    match download_mb {
        Some(mb) => text::fr_save_download(&size_label(mb)),
        None => text::tx().fr_save.to_string(),
    }
}

/// The suggestion under the hardware summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    Weak,
    Unmeasured,
    Local {
        name: String,
        installed: bool,
        size_mb: u64,
    },
    NoOllama(String),
}

pub fn note_for(
    hw: &Hardware,
    ollama_found: bool,
    installed: &[String],
    from: &str,
    to: &str,
) -> Note {
    if weak_hardware(hw) {
        return Note::Weak;
    }
    match recommended_model(hw, from, to) {
        None => Note::Unmeasured,
        Some(m) if !ollama_found => Note::NoOllama(m.name.clone()),
        Some(m) => Note::Local {
            name: m.name.clone(),
            installed: installed.iter().any(|x| same_model(x, &m.name)),
            size_mb: m.size_mb,
        },
    }
}

fn note_text(n: &Note) -> String {
    match n {
        Note::Weak => text::tx().fr_note_weak.to_string(),
        Note::Unmeasured => text::tx().fr_note_unmeasured.to_string(),
        Note::Local {
            name,
            installed,
            size_mb,
        } => text::fr_note_local(name, *installed, &size_label(*size_mb)),
        Note::NoOllama(name) => text::fr_note_no_ollama(name),
    }
}

/// What a frame learns about the model download.
#[derive(Debug, PartialEq, Eq)]
pub enum PullStep {
    Wait,
    /// The model is installed: save it.
    Done,
    Failed,
    /// The user stopped it (or it never started): back to the choice.
    Stopped,
}

/// `active`: the download of `name` is still running; `pulled`: the one that
/// just finished; `failed`: a download just failed.
pub fn pull_step(name: &str, active: bool, pulled: Option<&str>, failed: bool) -> PullStep {
    if pulled.is_some_and(|p| same_model(p, name)) {
        PullStep::Done
    } else if failed {
        PullStep::Failed
    } else if active {
        PullStep::Wait
    } else {
        PullStep::Stopped
    }
}

// ---------------------------------------------------------------------------
// Page state
// ---------------------------------------------------------------------------

enum KeyTest {
    Idle,
    Running(Receiver<Result<(), ConnectError>>),
    Done(Result<(), ConnectError>),
}

/// The Ollama probe.
pub enum Ollama {
    Checking(Receiver<Result<Vec<String>, ConnectError>>),
    Found(Vec<String>),
    Missing,
}

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum Way {
    Cloud,
    Local,
}

pub enum Outcome {
    Stay,
    /// Saved to `app.toml`; the caller reloads the config.
    Saved,
    Skipped,
}

pub struct FirstRun {
    way: Way,
    key: String,
    /// The key the last successful test used (an edited key must be tried again).
    tested_key: Option<String>,
    test: KeyTest,
    ollama: Ollama,
    /// The chosen Ollama model (the name as Ollama spells it).
    model: Option<String>,
    /// The start choice was made (by the scan or by the user): not again.
    settled: bool,
    /// A save or download problem, shown in the card of the chosen way.
    problem: Option<FirstRunState>,
    /// The model whose download this page started.
    pulling: Option<String>,
    from: String,
    to: String,
    /// Heights measured last frame: the cards share the taller one, and the
    /// column is centred.
    card_h: f32,
    content_h: f32,
}

impl FirstRun {
    pub fn new(ctx: &egui::Context, from: &str, to: &str) -> Self {
        Self::with(
            Ollama::Checking(spawn(ctx, connect::ollama_models(OLLAMA_ROOT))),
            from,
            to,
        )
    }

    fn with(ollama: Ollama, from: &str, to: &str) -> Self {
        FirstRun {
            way: Way::Cloud,
            key: String::new(),
            tested_key: None,
            test: KeyTest::Idle,
            ollama,
            model: None,
            settled: false,
            problem: None,
            pulling: None,
            from: from.to_string(),
            to: to.to_string(),
            card_h: 0.0,
            content_h: 0.0,
        }
    }

    /// The same page while `name` is being downloaded (snapshots).
    #[cfg(test)]
    pub(crate) fn pulling(mut self, name: &str) -> Self {
        self.pulling = Some(name.to_string());
        self
    }

    /// A page in a given state, without any thread (snapshots and tests).
    #[cfg(test)]
    pub(crate) fn preset(
        ollama: Ollama,
        key: &str,
        key_result: Option<Result<(), ConnectError>>,
        way: Way,
        model: Option<&str>,
        problem: Option<FirstRunState>,
    ) -> Self {
        let mut f = Self::with(ollama, "en", "tr");
        f.key = key.to_string();
        if let Some(r) = key_result {
            if r.is_ok() {
                f.tested_key = Some(key.trim().to_string());
            }
            f.test = KeyTest::Done(r);
        }
        f.way = way;
        f.model = model.map(str::to_string);
        f.settled = true;
        f.problem = problem;
        f
    }

    fn poll(&mut self) {
        if let KeyTest::Running(rx) = &self.test {
            // A worker that died without answering is a failed test, not a
            // button that says "testing" for ever.
            let r = match rx.try_recv() {
                Ok(r) => Some(r),
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(ConnectError::Network)),
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(r) = r {
                if r.is_ok() {
                    self.tested_key = Some(self.key.trim().to_string());
                }
                self.test = KeyTest::Done(r);
            }
        }
        if let Ollama::Checking(rx) = &self.ollama {
            match rx.try_recv() {
                Ok(Ok(models)) => self.ollama = Ollama::Found(models),
                Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => self.ollama = Ollama::Missing,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
    }

    fn installed(&self) -> Vec<String> {
        match &self.ollama {
            Ollama::Found(m) => m.clone(),
            _ => Vec::new(),
        }
    }

    /// The rows of the Ollama card. Without Ollama there is nothing to choose
    /// (the recommended model could not be pulled either).
    fn offered(&self, hw: Option<&Hardware>) -> Vec<Candidate> {
        if matches!(self.ollama, Ollama::Missing) {
            return Vec::new();
        }
        candidates(hw, &self.installed(), &self.from, &self.to)
    }

    /// Once the scan and the probe have both answered, and only if the user has
    /// not chosen yet, the page starts on what suits this computer.
    fn maybe_preselect(&mut self, hw: Option<&Hardware>) {
        if self.settled {
            return;
        }
        let (Some(hw), false) = (hw, matches!(self.ollama, Ollama::Checking(_))) else {
            return;
        };
        let pre = if matches!(self.ollama, Ollama::Missing) {
            Preselect::Gemini
        } else {
            preselect(hw, &self.installed(), &self.from, &self.to)
        };
        match pre {
            Preselect::Gemini => self.way = Way::Cloud,
            Preselect::Ollama(n) => {
                self.way = Way::Local;
                self.model = Some(n);
            }
        }
        self.settled = true;
    }

    /// The user picked a way: the scan's choice is not applied over it.
    fn choose(&mut self, way: Way, cands: &[Candidate]) {
        self.way = way;
        self.settled = true;
        self.problem = None;
        if way == Way::Local && self.model.is_none() {
            self.model = cands.first().map(|c| c.name.clone());
        }
    }

    fn key_ok(&self) -> bool {
        let k = self.key.trim();
        !k.is_empty() && self.tested_key.as_deref() == Some(k)
    }

    fn key_result(&self) -> Option<&Result<(), ConnectError>> {
        match &self.test {
            KeyTest::Done(r) => Some(r),
            _ => None,
        }
    }

    /// The chosen model, if it is one of the cards' rows.
    fn selected<'a>(&self, cands: &'a [Candidate]) -> Option<&'a Candidate> {
        let m = self.model.as_deref()?;
        cands.iter().find(|c| same_model(&c.name, m))
    }

    fn can_save(&self, cands: &[Candidate]) -> bool {
        match self.way {
            Way::Cloud => self.key_ok(),
            Way::Local => matches!(self.ollama, Ollama::Found(_)) && self.selected(cands).is_some(),
        }
    }

    /// The line a card carries (its own state, or the problem of the chosen way).
    fn card_state(&self, card: Way, cands: &[Candidate]) -> FirstRunState {
        match self.problem {
            Some(p) if self.way == card => p,
            _ => match card {
                Way::Cloud => key_state(self.key_result()),
                Way::Local => local_state(&self.ollama, cands.len()),
            },
        }
    }

    /// Writes the chosen, ready engine to `app.toml`. Cloud needs a tested key,
    /// local an installed model.
    fn commit(&mut self, settings_path: &Path, cands: &[Candidate]) -> Result<(), FirstRunState> {
        let engine = match self.way {
            Way::Cloud if self.key_ok() => gemini_engine(&self.key),
            Way::Local => match self.selected(cands) {
                Some(c) if c.installed => ollama_engine(&c.name),
                _ => return Err(FirstRunState::SaveFailed),
            },
            Way::Cloud => return Err(FirstRunState::SaveFailed),
        }
        .map_err(|_| FirstRunState::SaveFailed)?;
        save_engine(settings_path, engine).map_err(|_| FirstRunState::SaveFailed)?;
        // The key leaves memory with the screen; nothing else keeps it.
        self.key.clear();
        Ok(())
    }

    /// Writes the model a finished download installed, whatever the page shows
    /// now: what was pulled is what is saved.
    fn commit_pulled(&mut self, settings_path: &Path, name: &str) -> Result<(), FirstRunState> {
        let engine = ollama_engine(name).map_err(|_| FirstRunState::SaveFailed)?;
        save_engine(settings_path, engine).map_err(|_| FirstRunState::SaveFailed)?;
        self.key.clear();
        Ok(())
    }

    /// The click on "Kaydet ve başla".
    fn start(
        &mut self,
        ctx: &egui::Context,
        settings_path: &Path,
        cands: &[Candidate],
        dl: &mut Downloads,
    ) -> Outcome {
        self.problem = None;
        if self.way == Way::Local
            && let Some(c) = self.selected(cands)
            && !c.installed
        {
            // The user's click is what starts the download.
            let name = c.name.clone();
            dl.start_pull(ctx, OLLAMA_ROOT, &name);
            // Only a download that really started locks the page.
            if dl.pulling().is_some() {
                self.pulling = Some(name);
            } else {
                self.problem = Some(FirstRunState::PullFailed);
            }
            return Outcome::Stay;
        }
        match self.commit(settings_path, cands) {
            Ok(()) => Outcome::Saved,
            Err(p) => {
                self.problem = Some(p);
                Outcome::Stay
            }
        }
    }

    /// Follows the download this page started; saves when it is done.
    fn follow_pull(
        &mut self,
        ctx: &egui::Context,
        settings_path: &Path,
        dl: &mut Downloads,
    ) -> Option<Outcome> {
        let name = self.pulling.clone()?;
        let active = dl.pulling().is_some();
        let pulled = dl.take_pulled();
        let failed = dl.take_failed();
        match pull_step(&name, active, pulled.as_deref(), failed) {
            PullStep::Wait => None,
            PullStep::Stopped => {
                self.pulling = None;
                None
            }
            PullStep::Failed => {
                self.pulling = None;
                self.problem = Some(FirstRunState::PullFailed);
                None
            }
            PullStep::Done => {
                self.pulling = None;
                match self.commit_pulled(settings_path, &name) {
                    Ok(()) => Some(Outcome::Saved),
                    Err(p) => {
                        // The model is there now: look at Ollama's list again.
                        self.problem = Some(p);
                        self.model = Some(name);
                        self.way = Way::Local;
                        self.ollama =
                            Ollama::Checking(spawn(ctx, connect::ollama_models(OLLAMA_ROOT)));
                        None
                    }
                }
            }
        }
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        t: &Tokens,
        settings_path: &Path,
        probe: &HardwareProbe,
        dl: &mut Downloads,
    ) -> Outcome {
        let ctx = ui.ctx().clone();
        self.poll();
        let hw = probe.get();
        self.maybe_preselect(hw.as_ref());
        let cands = self.offered(hw.as_ref());
        if let Some(o) = self.follow_pull(&ctx, settings_path, dl) {
            return o;
        }
        let mut act = Act::default();
        let avail_h = ui.available_height();
        let top = ((avail_h - self.content_h) / 2.0).max(24.0);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let w = ui.available_width();
                let col_w = (w - 32.0).clamp(280.0, COLUMN_W);
                let sp = ui.spacing().item_spacing;
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(top);
                let r = ui.horizontal_top(|ui| {
                    ui.add_space(((w - col_w) / 2.0).max(0.0));
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing = sp;
                        ui.set_width(col_w);
                        self.page(
                            ui,
                            &ctx,
                            t,
                            hw.as_ref(),
                            &cands,
                            dl,
                            w >= TWO_COLUMNS_FROM,
                            &mut act,
                        );
                    });
                });
                self.content_h = r.response.rect.height();
                ui.add_space(24.0);
            });
        self.apply(act, &ctx, settings_path, &cands, dl)
    }

    fn apply(
        &mut self,
        act: Act,
        ctx: &egui::Context,
        settings_path: &Path,
        cands: &[Candidate],
        dl: &mut Downloads,
    ) -> Outcome {
        if self.pulling.is_some() {
            // The page is locked while a model downloads: only stopping it, or
            // leaving, does anything.
            if act.cancel_pull {
                dl.cancel_pull();
            }
            if act.skip {
                dl.cancel_pull();
                self.pulling = None;
                return Outcome::Skipped;
            }
            return Outcome::Stay;
        }
        if act.edited_key {
            self.test = KeyTest::Idle;
            self.problem = None;
            self.choose(Way::Cloud, cands);
        }
        if act.pick_cloud {
            self.choose(Way::Cloud, cands);
        }
        if act.pick_local {
            self.choose(Way::Local, cands);
        }
        if let Some(m) = act.pick_model {
            self.choose(Way::Local, cands);
            self.model = Some(m);
        }
        if act.test && !self.key.trim().is_empty() && !matches!(self.test, KeyTest::Running(_)) {
            let key = self.key.trim().to_string();
            self.choose(Way::Cloud, cands);
            self.test = KeyTest::Running(spawn(ctx, async move {
                connect::test_gemini(&key, GEMINI_BASE).await
            }));
        }
        if act.retry {
            self.settled = false;
            self.ollama = Ollama::Checking(spawn(ctx, connect::ollama_models(OLLAMA_ROOT)));
        }
        if act.get_key {
            // A browser that does not open is not worth an error line.
            let _ = launcher::open_key_page();
        }
        if act.cancel_pull {
            dl.cancel_pull();
        }
        if act.skip {
            dl.cancel_pull();
            self.pulling = None;
            return Outcome::Skipped;
        }
        if act.save && self.pulling.is_none() && self.can_save(cands) {
            return self.start(ctx, settings_path, cands, dl);
        }
        Outcome::Stay
    }

    #[allow(clippy::too_many_arguments)]
    fn page(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        t: &Tokens,
        hw: Option<&Hardware>,
        cands: &[Candidate],
        dl: &Downloads,
        two: bool,
        act: &mut Act,
    ) {
        let tx = text::tx();
        ui.vertical_centered(|ui| {
            let tex = crate::gui::brand::mark(ctx, 48);
            ui.image((tex.id(), vec2(48.0, 48.0)));
            ui.add_space(14.0);
            ui.label(text::title(tx.fr_title).color(t.text));
            ui.add_space(4.0);
            ui.label(text::help(tx.fr_sub).color(t.text2));
        });
        ui.add_space(24.0);
        if let Some(hw) = hw
            && !matches!(self.ollama, Ollama::Checking(_))
        {
            let note = note_for(
                hw,
                matches!(self.ollama, Ollama::Found(_)),
                &self.installed(),
                &self.from,
                &self.to,
            );
            let warn = matches!(note, Note::Weak);
            hardware_box(ui, t, &hardware_line(hw), &note_text(&note), warn);
            ui.add_space(16.0);
        }
        let min_h = if two { self.card_h } else { 0.0 };
        let mut used = [0.0_f32; 2];
        if two {
            let cw = (ui.available_width() - 16.0) / 2.0;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                ui.allocate_ui_with_layout(vec2(cw, 0.0), Layout::top_down(Align::Min), |ui| {
                    used[0] = self.cloud_card(ui, t, min_h, act);
                });
                ui.allocate_ui_with_layout(vec2(cw, 0.0), Layout::top_down(Align::Min), |ui| {
                    used[1] = self.local_card(ui, t, min_h, cands, act);
                });
            });
        } else {
            used[0] = self.cloud_card(ui, t, 0.0, act);
            ui.add_space(16.0);
            used[1] = self.local_card(ui, t, 0.0, cands, act);
        }
        self.card_h = used[0].max(used[1]);
        ui.add_space(24.0);
        self.buttons(ui, t, cands, dl, act);
        ui.add_space(12.0);
        // While a model downloads, "skip" is not on offer: no note either.
        if self.pulling.is_none() {
            ui.vertical_centered(|ui| {
                ui.label(text::help(tx.first_skip_note).color(t.text3));
            });
        }
    }

    fn cloud_card(&mut self, ui: &mut egui::Ui, t: &Tokens, min_h: f32, act: &mut Act) -> f32 {
        let tx = text::tx();
        let locked = self.pulling.is_some();
        let selected = self.way == Way::Cloud;
        let state = self.card_state(Way::Cloud, &[]);
        let running = matches!(self.test, KeyTest::Running(_));
        let typed = !self.key.trim().is_empty();
        let key_good = self.key_ok();
        let key = &mut self.key;
        card(ui, t, selected, !locked, min_h, |ui| {
            if card_head(ui, t, ph::CLOUD, true, tx.fr_cloud_title, tx.fr_cloud_help).clicked() {
                act.pick_cloud = true;
            }
            ui.add_space(14.0);
            let w = ui.available_width();
            let try_label = if running {
                tx.first_trying
            } else {
                tx.first_try
            };
            let field_tip = tip(tx.first_key_hint, tx.set_key_field_tip);
            let mut edit = None;
            ui.allocate_ui_with_layout(
                vec2(w, FIELD_H),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let try_tip = tip(tx.first_try, tx.set_tip_try);
                    if Btn::new(try_label, try_tip)
                        .enabled(!running && typed)
                        .show(ui, t)
                        .clicked()
                    {
                        act.test = true;
                    }
                    edit = Some(secret_field(
                        ui,
                        t,
                        key,
                        tx.first_key_hint,
                        vec2(ui.available_width(), FIELD_H),
                        field_tip,
                    ));
                },
            );
            if let Some(e) = edit {
                if e.changed() {
                    act.edited_key = true;
                }
                if e.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    act.test = true;
                }
            }
            ui.add_space(10.0);
            if key_good {
                ok_line(ui, t, tx.first_key_ok);
            } else {
                state_line(ui, t, state);
            }
            ui.add_space(6.0);
            let link_tip = Tip::new(tx.fr_get_key, tx.fr_get_key_tip.to_string());
            if link_text(ui, t, tx.fr_get_key, ui.available_width(), link_tip).clicked() {
                act.get_key = true;
            }
        })
    }

    fn local_card(
        &mut self,
        ui: &mut egui::Ui,
        t: &Tokens,
        min_h: f32,
        cands: &[Candidate],
        act: &mut Act,
    ) -> f32 {
        let tx = text::tx();
        let locked = self.pulling.is_some();
        let selected = self.way == Way::Local;
        let state = self.card_state(Way::Local, cands);
        let chosen = self.model.clone();
        let found = match &self.ollama {
            Ollama::Found(m) => Some(m.len()),
            _ => None,
        };
        let checking = matches!(self.ollama, Ollama::Checking(_));
        let missing = matches!(self.ollama, Ollama::Missing);
        card(ui, t, selected, !locked, min_h, |ui| {
            if card_head(ui, t, ph::CPU, false, tx.fr_local_title, tx.fr_local_help).clicked() {
                act.pick_local = true;
            }
            ui.add_space(12.0);
            if checking {
                ui.label(text::help(tx.first_local_checking).color(t.text2));
            }
            if let Some(n) = found {
                ok_line(ui, t, &text::fr_found_n(n));
                ui.add_space(8.0);
            }
            for c in cands {
                let on = chosen.as_deref().is_some_and(|m| same_model(m, &c.name));
                if model_row(ui, t, c, on && selected, !locked) {
                    act.pick_model = Some(c.name.clone());
                }
                ui.add_space(8.0);
            }
            if state != FirstRunState::Ready && !checking {
                state_line(ui, t, state);
            }
            if missing {
                ui.add_space(8.0);
                let rt = tip(tx.first_retry, tx.fr_retry_tip);
                if Btn::new(tx.first_retry, rt).show(ui, t).clicked() {
                    act.retry = true;
                }
            }
        })
    }

    fn buttons(
        &self,
        ui: &mut egui::Ui,
        t: &Tokens,
        cands: &[Candidate],
        dl: &Downloads,
        act: &mut Act,
    ) {
        let tx = text::tx();
        let w = ui.available_width();
        if let Some(name) = &self.pulling {
            let frac = dl.pulling().map_or(0.0, |(_, f)| f);
            let total_mb = cands
                .iter()
                .find(|c| same_model(&c.name, name))
                .map_or(0, |c| c.size_mb);
            let line = text::fr_pulling(
                name,
                (frac * 100.0).round() as u32,
                &size_label((total_mb as f32 * frac) as u64),
                &size_label(total_mb),
            );
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(line).font(medium(14.0)).color(t.text));
                ui.add_space(8.0);
                ui.allocate_ui_with_layout(
                    vec2(w.min(360.0), 8.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        progress_bar(ui, t, frac, 8.0);
                    },
                );
                ui.add_space(12.0);
                let ct = Tip::new(tx.cancel, tx.hw_tip_pull_cancel.to_string());
                if Btn::new(tx.cancel, ct).show(ui, t).clicked() {
                    act.cancel_pull = true;
                }
            });
            return;
        }
        let can = self.can_save(cands);
        let download = if self.way == Way::Local {
            self.selected(cands)
                .filter(|c| !c.installed)
                .map(|c| c.size_mb)
        } else {
            None
        };
        let label = start_label(download);
        let mut save_tip = tip(tx.fr_save, tx.fr_save_tip);
        if !can {
            save_tip = save_tip.disabled(
                match self.way {
                    Way::Cloud => tx.fr_save_need_key,
                    Way::Local => tx.fr_save_need_model,
                }
                .to_string(),
            );
        }
        let skip_tip = tip(tx.first_skip, tx.fr_skip_tip);
        let total =
            Btn::width_of(ui, &label, false) + 8.0 + Btn::width_of(ui, tx.first_skip, false);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add_space(((w - total) / 2.0).max(0.0));
            if Btn::new(&label, save_tip)
                .kind(BtnKind::Primary)
                .enabled(can)
                .show(ui, t)
                .clicked()
            {
                act.save = true;
            }
            if Btn::new(tx.first_skip, skip_tip)
                .kind(BtnKind::Ghost)
                .show(ui, t)
                .clicked()
            {
                act.skip = true;
            }
        });
    }
}

/// What one frame asked for; applied after drawing.
#[derive(Default)]
struct Act {
    pick_cloud: bool,
    pick_local: bool,
    pick_model: Option<String>,
    edited_key: bool,
    test: bool,
    retry: bool,
    get_key: bool,
    save: bool,
    skip: bool,
    cancel_pull: bool,
}

// ---------------------------------------------------------------------------
// Drawing helpers
// ---------------------------------------------------------------------------

/// The box under the title: what this computer has and what is suggested. A
/// weak machine gets the warning colours and a warning icon.
fn hardware_box(ui: &mut egui::Ui, t: &Tokens, title: &str, note: &str, warn: bool) {
    let (fill, edge, fg) = if warn {
        (t.danger_c, mix(t.danger_c, t.danger, 0.55), t.danger)
    } else {
        (t.accent_c, mix(t.accent_c, t.accent, 0.55), t.text)
    };
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, edge))
        .corner_radius(16)
        .inner_margin(Margin::symmetric(20, 16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Title row 20 px high and no extra gap: title and note sit as
            // far apart as a card's title and its line (Figma).
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.spacing_mut().interact_size.y = 20.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if warn {
                    ui.label(
                        RichText::new(ph::WARNING)
                            .font(icon_font(16.0))
                            .color(t.danger),
                    );
                }
                ui.label(RichText::new(title).font(medium(14.0)).color(if warn {
                    t.text
                } else {
                    fg
                }));
            });
            // The note starts under the title's text, not under the icon.
            let indent = if warn { 24 } else { 0 };
            egui::Frame::new()
                .inner_margin(Margin {
                    left: indent,
                    ..Default::default()
                })
                .show(ui, |ui| {
                    ui.label(text::help(note).color(t.text2));
                });
        });
}

/// A card; the border is the accent colour when it is the chosen way. Returns
/// the height its content needed (not counting the shared minimum).
fn card(
    ui: &mut egui::Ui,
    t: &Tokens,
    selected: bool,
    enabled: bool,
    min_h: f32,
    body: impl FnOnce(&mut egui::Ui),
) -> f32 {
    let mut used = 0.0;
    egui::Frame::new()
        .fill(t.surface)
        .stroke(Stroke::new(
            1.0_f32,
            if selected { t.accent } else { t.line },
        ))
        .corner_radius(16)
        .inner_margin(20)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(min_h);
            let top = ui.cursor().top();
            ui.add_enabled_ui(enabled, body);
            used = ui.cursor().top() - top;
        });
    used
}

/// Icon tile, title and a help line; the whole head is a click target.
fn card_head(
    ui: &mut egui::Ui,
    t: &Tokens,
    icon: &'static str,
    accent: bool,
    title: &str,
    help: &str,
) -> egui::Response {
    let out = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let (rect, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
        let (fill, fg) = if accent {
            (t.accent_c, t.accent)
        } else {
            (t.raised, t.text2)
        };
        ui.painter().rect_filled(rect, CornerRadius::same(10), fill);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            icon,
            icon_font(20.0),
            fg,
        );
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new(title).font(medium(15.0)).color(t.text));
            ui.label(text::help(help).color(t.text2));
        });
    });
    ui.interact(
        out.response.rect,
        out.response.id.with("head"),
        Sense::click(),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// "✓ text" in the accent colour.
fn ok_line(ui: &mut egui::Ui, t: &Tokens, s: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(
            RichText::new(ph::CHECK)
                .font(icon_font(14.0))
                .color(t.accent),
        );
        ui.label(RichText::new(s).font(medium(13.0)).color(t.accent));
    });
}

/// One line for a state; nothing for `Ready`.
fn state_line(ui: &mut egui::Ui, t: &Tokens, state: FirstRunState) {
    if let Some(m) = state.message() {
        let c = if state.is_error() { t.danger } else { t.text2 };
        ui.label(text::help(m).color(c));
    }
}

/// One model: radio, name, and tags. The name gets its width first; the tags
/// take what is left at the right, or go to a second line when they do not fit.
/// `true` when clicked.
fn model_row(ui: &mut egui::Ui, t: &Tokens, c: &Candidate, selected: bool, enabled: bool) -> bool {
    let tx = text::tx();
    let mut tags: Vec<(TagKind, String)> = Vec::new();
    if c.recommended {
        tags.push((TagKind::Accent, tx.hw_tier_recommended.to_string()));
    }
    if !c.installed {
        tags.push((
            TagKind::Neutral,
            text::fr_to_download(&size_label(c.size_mb)),
        ));
    }
    if !c.measured {
        tags.push((TagKind::Neutral, tx.set_unmeasured.to_string()));
    }
    let width_of = |ui: &egui::Ui, s: &str, f: egui::FontId| {
        ui.fonts(|fo| fo.layout_no_wrap(s.to_string(), f, t.text).size().x)
    };
    let name_w = width_of(ui, &c.name, medium(14.0));
    let tags_w: f32 = tags
        .iter()
        .map(|(_, l)| width_of(ui, l, medium(13.0)) + 20.0 + 6.0)
        .sum();
    let w = ui.available_width();
    let left = 44.0;
    let one_line = left + name_w + 12.0 + tags_w + 12.0 <= w;
    let h = if one_line || tags.is_empty() {
        ROW_H
    } else {
        ROW_H + 30.0
    };
    let (rect, resp) = ui.allocate_exact_size(
        vec2(w, h),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    // Lighter than the chips on it, so a neutral chip shows on a plain row.
    let fill = if selected {
        t.accent_c
    } else {
        mix(t.surface, t.raised, 0.5)
    };
    ui.painter().rect_filled(rect, CornerRadius::same(10), fill);
    let name_y = if one_line || tags.is_empty() {
        rect.center().y
    } else {
        rect.top() + ROW_H / 2.0
    };
    ui.painter().text(
        pos2(rect.left() + left, name_y),
        Align2::LEFT_CENTER,
        &c.name,
        medium(14.0),
        t.text,
    );
    let tag_rect = if one_line {
        Rect::from_min_max(
            pos2(rect.left() + left, rect.top()),
            pos2(rect.right() - 12.0, rect.bottom()),
        )
    } else {
        Rect::from_min_max(
            pos2(rect.left() + left, rect.top() + ROW_H - 6.0),
            pos2(rect.right() - 12.0, rect.bottom() - 6.0),
        )
    };
    let layout = if one_line {
        Layout::right_to_left(Align::Center)
    } else {
        Layout::left_to_right(Align::Center)
    };
    let mut tag_ui = ui.new_child(UiBuilder::new().max_rect(tag_rect).layout(layout));
    tag_ui.spacing_mut().item_spacing.x = 6.0;
    if one_line {
        for (kind, label) in tags.iter().rev() {
            tag_chip(&mut tag_ui, t, *kind, label);
        }
    } else {
        for (kind, label) in &tags {
            tag_chip(&mut tag_ui, t, *kind, label);
        }
    }
    let name_tip = if c.installed {
        tip(tx.fr_model_name, tx.fr_tip_model)
    } else {
        tip(tx.fr_model_name, tx.fr_tip_model_dl)
    };
    let mut radio_ui = ui.new_child(UiBuilder::new().max_rect(Rect::from_center_size(
        pos2(rect.left() + 24.0, name_y),
        vec2(20.0, 20.0),
    )));
    let r = radio(&mut radio_ui, t, selected, enabled, name_tip);
    (enabled
        && resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked())
        || r.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::{Gpu, Vendor};
    use crate::i18n::{Lang, test_lock};

    fn hw(vram_mb: Option<u64>) -> Hardware {
        Hardware {
            gpu: vram_mb.map(|v| Gpu {
                name: "Test GPU".into(),
                vram_mb: v,
                vendor: Vendor::Nvidia,
            }),
            ram_mb: Some(16_000),
        }
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn preselect_weak_goes_gemini() {
        assert_eq!(
            preselect(&Hardware::default(), &[], "en", "tr"),
            Preselect::Gemini
        );
        assert_eq!(
            preselect(&hw(None), &names(&["gemma4:e4b"]), "en", "tr"),
            Preselect::Gemini
        );
        // Under 4 GB even an installed model is not a good start.
        assert_eq!(
            preselect(&hw(Some(2048)), &names(&["gemma4:e4b"]), "en", "tr"),
            Preselect::Gemini
        );
    }

    #[test]
    fn preselect_8gb_picks_recommended_installed() {
        let p = preselect(
            &hw(Some(8192)),
            &names(&["qwen3:8b", "gemma4:e4b"]),
            "en",
            "tr",
        );
        assert_eq!(p, Preselect::Ollama("gemma4:e4b".into()));
        // Not installed yet: still the catalog's name (the click downloads it).
        let p = preselect(&hw(Some(8192)), &names(&["qwen3:8b"]), "en", "tr");
        assert_eq!(p, Preselect::Ollama("gemma4:e4b".into()));
        // The installed spelling wins.
        let p = preselect(&hw(Some(8192)), &names(&["gemma4:e4b"]), "en", "tr");
        assert_eq!(p, Preselect::Ollama("gemma4:e4b".into()));
    }

    #[test]
    fn an_unmeasured_model_is_never_preselected() {
        // Only an unmeasured model is installed: the recommendation is still
        // the measured one, and the unmeasured row says so.
        let c = candidates(Some(&hw(Some(8192))), &names(&["qwen3:8b"]), "en", "tr");
        assert_eq!(c[0].name, "gemma4:e4b");
        assert!(c[0].recommended && !c[0].installed);
        let q = c.iter().find(|c| c.name == "qwen3:8b").unwrap();
        assert!(!q.recommended && q.installed);
        // No recommendation without hardware: nothing is preselected.
        let c = candidates(None, &names(&["qwen3:8b"]), "en", "tr");
        assert!(c.iter().all(|c| !c.recommended));
    }

    #[test]
    fn candidates_put_the_recommended_one_first() {
        let c = candidates(
            Some(&hw(Some(8192))),
            &names(&["qwen3:8b", "gemma4:e4b", "llama3:8b"]),
            "en",
            "tr",
        );
        let order: Vec<_> = c.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(order, ["gemma4:e4b", "qwen3:8b", "llama3:8b"]);
        assert!(c[0].installed && c[0].measured);
        assert!(!c[1].measured);
    }

    #[test]
    fn model_names_match_with_or_without_the_latest_tag() {
        assert!(same_model("gemma4:e4b", "gemma4:e4b"));
        assert!(same_model("llama3", "llama3:latest"));
        assert!(!same_model("gemma4:e4b", "gemma4:e2b"));
    }

    #[test]
    fn start_label_shows_download_size() {
        let _g = test_lock(Lang::Tr);
        assert_eq!(start_label(None), "Kaydet ve başla");
        assert_eq!(start_label(Some(6279)), "Kaydet ve başla · 6,6 GB indir");
        drop(_g);
        let _g = test_lock(Lang::En);
        assert_eq!(start_label(None), "Save and start");
        assert_eq!(start_label(Some(6279)), "Save and start · download 6.6 GB");
    }

    #[test]
    fn states_come_from_the_probes() {
        assert_eq!(key_state(None), FirstRunState::Ready);
        assert_eq!(key_state(Some(&Ok(()))), FirstRunState::Ready);
        assert_eq!(
            key_state(Some(&Err(ConnectError::BadKey))),
            FirstRunState::KeyBad
        );
        assert_eq!(
            key_state(Some(&Err(ConnectError::Network))),
            FirstRunState::NoNetwork
        );
        assert_eq!(local_state(&Ollama::Missing, 0), FirstRunState::NoOllama);
        assert_eq!(
            local_state(&Ollama::Found(vec![]), 0),
            FirstRunState::NoModel
        );
        assert_eq!(
            local_state(&Ollama::Found(names(&["a"])), 1),
            FirstRunState::Ready
        );
    }

    #[test]
    fn every_state_has_a_line_in_both_languages() {
        for lang in [Lang::Tr, Lang::En] {
            let _g = test_lock(lang);
            for s in [
                FirstRunState::KeyBad,
                FirstRunState::NoNetwork,
                FirstRunState::NoOllama,
                FirstRunState::NoModel,
                FirstRunState::SaveFailed,
                FirstRunState::PullFailed,
            ] {
                let m = s.message().unwrap();
                assert!(!m.trim().is_empty() && !m.contains('\n'), "{s:?}");
            }
            assert!(FirstRunState::Ready.message().is_none());
        }
    }

    #[test]
    fn the_note_follows_the_hardware() {
        assert_eq!(
            note_for(&Hardware::default(), true, &[], "en", "tr"),
            Note::Weak
        );
        assert_eq!(note_for(&hw(Some(2048)), true, &[], "en", "tr"), Note::Weak);
        assert_eq!(
            note_for(&hw(Some(8192)), true, &names(&["gemma4:e4b"]), "en", "tr"),
            Note::Local {
                name: "gemma4:e4b".into(),
                installed: true,
                size_mb: 6279
            }
        );
        assert!(matches!(
            note_for(&hw(Some(8192)), true, &[], "en", "tr"),
            Note::Local {
                installed: false,
                ..
            }
        ));
        assert_eq!(
            note_for(&hw(Some(8192)), false, &[], "en", "tr"),
            Note::NoOllama("gemma4:e4b".into())
        );
        let _g = test_lock(Lang::Tr);
        assert!(note_text(&Note::Weak).contains("Gemini"));
        assert!(
            note_text(&note_for(&hw(Some(8192)), true, &[], "en", "tr")).contains("6,6 GB"),
            "the note names the download size"
        );
    }

    #[test]
    fn pull_steps() {
        assert_eq!(pull_step("m:1", true, None, false), PullStep::Wait);
        assert_eq!(pull_step("m:1", false, Some("m:1"), false), PullStep::Done);
        assert_eq!(
            pull_step("m", false, Some("m:latest"), false),
            PullStep::Done
        );
        assert_eq!(pull_step("m:1", false, None, true), PullStep::Failed);
        assert_eq!(pull_step("m:1", false, None, false), PullStep::Stopped);
        // Another model finishing does not finish this one.
        assert_eq!(pull_step("m:1", true, Some("x:2"), false), PullStep::Wait);
    }

    fn page(way: Way, model: Option<&str>, result: Option<Result<(), ConnectError>>) -> FirstRun {
        FirstRun::preset(
            Ollama::Found(names(&["gemma4:e4b"])),
            " KEY ",
            result,
            way,
            model,
            None,
        )
    }

    #[test]
    fn saving_needs_a_tested_key_or_an_installed_model() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("app.toml");
        let c = candidates(Some(&hw(Some(8192))), &names(&["gemma4:e4b"]), "en", "tr");
        // Untested key: not saveable, nothing written.
        let mut f = page(Way::Cloud, None, None);
        assert!(!f.can_save(&c));
        assert_eq!(f.commit(&p, &c), Err(FirstRunState::SaveFailed));
        assert!(!p.exists());
        // Tested key: written, key cleared from memory.
        let mut f = page(Way::Cloud, None, Some(Ok(())));
        assert!(f.can_save(&c));
        f.commit(&p, &c).unwrap();
        assert!(f.key.is_empty());
        let s = crate::app_settings::AppSettings::load(&p).unwrap();
        assert_eq!(s.engines.unwrap()[0].api_keys, vec!["KEY".to_string()]);
        // Local, installed model.
        let p2 = dir.path().join("local.toml");
        let mut f = page(Way::Local, Some("gemma4:e4b"), None);
        assert!(f.can_save(&c));
        f.commit(&p2, &c).unwrap();
        let s = crate::app_settings::AppSettings::load(&p2).unwrap();
        assert_eq!(s.engines.unwrap()[0].models, vec!["gemma4:e4b".to_string()]);
    }

    #[test]
    fn a_model_that_is_not_installed_is_not_committed() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("app.toml");
        let c = candidates(Some(&hw(Some(8192))), &[], "en", "tr");
        let mut f = FirstRun::preset(
            Ollama::Found(vec![]),
            "",
            None,
            Way::Local,
            Some("gemma4:e4b"),
            None,
        );
        assert!(f.can_save(&c), "it can be saved: the click downloads it");
        assert_eq!(f.commit(&p, &c), Err(FirstRunState::SaveFailed));
        assert!(!p.exists(), "nothing is written before the model is there");
    }

    #[test]
    fn a_broken_app_toml_is_a_save_failure_not_an_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("app.toml");
        std::fs::write(&p, "engines = [[[").unwrap();
        let mut f = page(Way::Cloud, None, Some(Ok(())));
        assert_eq!(f.commit(&p, &[]), Err(FirstRunState::SaveFailed));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "engines = [[[");
        assert!(!f.key.is_empty(), "the key stays until it is saved");
    }

    #[test]
    fn the_scan_choice_never_overrides_the_users() {
        let mut f = FirstRun::with(Ollama::Found(names(&["gemma4:e4b"])), "en", "tr");
        let c = candidates(Some(&hw(Some(8192))), &names(&["gemma4:e4b"]), "en", "tr");
        f.choose(Way::Cloud, &c);
        f.maybe_preselect(Some(&hw(Some(8192))));
        assert_eq!(f.way, Way::Cloud);
        let mut f = FirstRun::with(Ollama::Found(names(&["gemma4:e4b"])), "en", "tr");
        f.maybe_preselect(Some(&hw(Some(8192))));
        assert_eq!(
            (f.way, f.model.as_deref()),
            (Way::Local, Some("gemma4:e4b"))
        );
        // Weak hardware, or no Ollama: Gemini.
        let mut f = FirstRun::with(Ollama::Found(vec![]), "en", "tr");
        f.maybe_preselect(Some(&Hardware::default()));
        assert_eq!(f.way, Way::Cloud);
        let mut f = FirstRun::with(Ollama::Missing, "en", "tr");
        f.maybe_preselect(Some(&hw(Some(8192))));
        assert_eq!(f.way, Way::Cloud);
        // Not before the scan answers.
        let mut f = FirstRun::with(Ollama::Found(vec![]), "en", "tr");
        f.maybe_preselect(None);
        assert!(!f.settled);
    }

    #[test]
    fn a_problem_shows_in_the_card_of_the_chosen_way() {
        let mut f = page(Way::Local, Some("gemma4:e4b"), None);
        f.problem = Some(FirstRunState::PullFailed);
        let c = candidates(None, &names(&["gemma4:e4b"]), "en", "tr");
        assert_eq!(f.card_state(Way::Local, &c), FirstRunState::PullFailed);
        assert_eq!(f.card_state(Way::Cloud, &c), FirstRunState::Ready);
    }

    #[test]
    fn nothing_is_recommended_for_a_pair_without_measurements() {
        // The table has en-tr only: a tr -> en user gets no recommendation and
        // no preselected local model, whatever the hardware.
        let h = hw(Some(8192));
        assert!(recommended_model(&h, "en", "tr").is_some());
        assert!(recommended_model(&h, "tr", "en").is_none());
        assert_eq!(
            preselect(&h, &names(&["gemma4:e4b"]), "tr", "en"),
            Preselect::Gemini
        );
        let c = candidates(Some(&h), &names(&["gemma4:e4b"]), "tr", "en");
        assert!(c.iter().all(|c| !c.recommended && !c.measured));
        assert_eq!(note_for(&h, true, &[], "tr", "en"), Note::Unmeasured);
    }

    #[test]
    fn without_ollama_no_model_row_is_offered() {
        let f = FirstRun::with(Ollama::Missing, "en", "tr");
        assert!(f.offered(Some(&hw(Some(8192)))).is_empty());
        let f = FirstRun::with(Ollama::Found(vec![]), "en", "tr");
        assert_eq!(f.offered(Some(&hw(Some(8192)))).len(), 1);
    }

    #[test]
    fn what_was_pulled_is_what_is_saved() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("app.toml");
        // The page was switched to Gemini and another model during the pull.
        let mut f = page(Way::Cloud, Some("qwen3:8b"), Some(Ok(())));
        f.commit_pulled(&p, "gemma4:e4b").unwrap();
        let s = crate::app_settings::AppSettings::load(&p).unwrap();
        let e = &s.engines.unwrap()[0];
        assert_eq!(e.models, vec!["gemma4:e4b".to_string()]);
        assert!(e.api_keys.is_empty());
    }

    #[test]
    fn a_locked_page_ignores_choices_but_can_stop() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("app.toml");
        let ctx = egui::Context::default();
        let mut dl = Downloads::default();
        let f = page(Way::Local, Some("gemma4:e4b"), None);
        let mut f = f.pulling("gemma4:e4b");
        let c = candidates(Some(&hw(Some(8192))), &names(&["gemma4:e4b"]), "en", "tr");
        let act = Act {
            pick_cloud: true,
            pick_model: Some("qwen3:8b".into()),
            save: true,
            ..Act::default()
        };
        assert!(matches!(f.apply(act, &ctx, &p, &c, &mut dl), Outcome::Stay));
        assert_eq!(f.way, Way::Local);
        assert_eq!(f.model.as_deref(), Some("gemma4:e4b"));
        assert!(!p.exists());
        let act = Act {
            skip: true,
            ..Act::default()
        };
        assert!(matches!(
            f.apply(act, &ctx, &p, &c, &mut dl),
            Outcome::Skipped
        ));
        assert!(f.pulling.is_none());
    }

    /// A first start with nothing configured, in empty directories.
    #[test]
    fn an_empty_config_dir_needs_first_run() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = crate::config::Config::load_or_init(&dir.path().join("config.toml")).unwrap();
        assert!(crate::gui::first_run::needs_first_run(&cfg));
    }
}
