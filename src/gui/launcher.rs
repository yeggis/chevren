//! The launcher: link field, clipboard offer and the recent videos. The cache
//! listing, thumbnails (fetch + decode) and clipboard reads all happen on
//! their own threads; drawing only ever looks at finished results.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui::{self, Color32, RichText, Sense, Shape, Stroke, TextStyle, pos2, vec2};

use super::session::JobView;
use super::theme::Tokens;
use super::{grid, single, text};
use crate::cache::{Cache, JobState, Listing};
use crate::events::percent;
use crate::link;

/// Corner of a card's thumbnail (5a: 4/6/10/12).
const THUMB_RADIUS: f32 = 6.0;

/// What the launcher asks the window to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Open {
        input: String,
        start_secs: u64,
        refresh: bool,
        refresh_whisper: bool,
    },
    /// The "Ayarlar" button.
    Settings,
    /// The delete dialog's "Sil": the session stops the video's run first,
    /// then removes it from the cache.
    Delete(String),
    /// A card's Duraklat / Sürdür / İptal.
    Card(CardButton, String),
    /// "Önceki çeviriye dön": the session stops the video's run, swaps the
    /// files and opens the video.
    RestorePrev {
        input: String,
        video_id: String,
        lang: String,
        start_secs: u64,
    },
}

/// The buttons on a library card's status row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardButton {
    Pause,
    Resume,
    Cancel,
}

impl CardButton {
    fn label(self) -> &'static str {
        match self {
            CardButton::Pause => text::CARD_PAUSE,
            CardButton::Resume => text::CARD_RESUME,
            CardButton::Cancel => text::CARD_CANCEL,
        }
    }

    fn icon(self) -> &'static str {
        use egui_phosphor::regular as ph;
        match self {
            CardButton::Pause => ph::PAUSE,
            CardButton::Resume => ph::PLAY,
            CardButton::Cancel => ph::X,
        }
    }
}

/// A card's status line and the buttons beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardStatus {
    pub text: String,
    pub buttons: &'static [CardButton],
    /// The video is being translated right now (the one live accent).
    pub live: bool,
    /// The text is `Hata: <reason>`.
    pub failed: bool,
}

/// Entries of a row's `⋯` menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuItem {
    RestorePrev,
    Retranslate,
    RewriteWhisper,
    Delete,
    OpenFolder,
}

impl MenuItem {
    fn label(self) -> &'static str {
        match self {
            MenuItem::RestorePrev => text::MENU_RESTORE_PREV,
            MenuItem::Retranslate => text::MENU_RETRANSLATE,
            MenuItem::RewriteWhisper => text::MENU_REWRITE_WHISPER,
            MenuItem::Delete => text::MENU_DELETE,
            MenuItem::OpenFolder => text::MENU_OPEN_FOLDER,
        }
    }
}

/// Which entries a row's menu offers: going back needs an earlier version.
pub fn menu_items(has_prev: bool) -> Vec<MenuItem> {
    let mut v = Vec::new();
    if has_prev {
        v.push(MenuItem::RestorePrev);
    }
    v.extend([
        MenuItem::Retranslate,
        MenuItem::RewriteWhisper,
        MenuItem::Delete,
        MenuItem::OpenFolder,
    ]);
    v
}

fn with_percent(label: &str, pct: Option<u8>) -> String {
    match pct {
        Some(n) => format!("{label} · %{n}"),
        None => label.to_string(),
    }
}

/// The status line and buttons of a library card. A video with a job speaks
/// for the job; one without says what its cache holds (an unfinished
/// translation counts as paused: Sürdür queues it).
pub fn card_status(l: &Listing, job: Option<&JobView>) -> CardStatus {
    use CardButton::{Cancel, Pause, Resume};
    let (text, buttons): (String, &'static [CardButton]) = match job {
        Some(j) => match j.state {
            JobState::Running => (
                with_percent(text::CARD_RUNNING, j.percent),
                &[Pause, Cancel],
            ),
            JobState::Queued => (text::CARD_QUEUED.to_string(), &[Pause, Cancel]),
            JobState::Paused => (
                with_percent(text::CARD_PAUSED, j.percent),
                &[Resume, Cancel],
            ),
            JobState::Cancelled => (with_percent(text::CARD_CANCELLED, j.percent), &[Resume]),
            JobState::Failed => {
                let why = j.error.as_deref().map(str::trim).filter(|e| !e.is_empty());
                let why: String = why
                    .unwrap_or(text::JOB_ERR_UNKNOWN)
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(80)
                    .collect();
                (format!("{}: {why}", text::CARD_ERROR), &[Resume])
            }
        },
        None if l.langs.is_empty() => (text::STATUS_NONE.to_string(), &[]),
        None => match l.langs.iter().find(|(_, complete)| !complete) {
            Some((lang, _)) => {
                let covered = l.covered_secs.get(lang).copied().unwrap_or(0);
                (
                    with_percent(text::CARD_PAUSED, percent(covered, l.duration_secs, false)),
                    &[Resume],
                )
            }
            None => (text::CARD_READY.to_string(), &[]),
        },
    };
    let live = matches!(job, Some(j) if j.state == JobState::Running);
    let failed = matches!(job, Some(j) if j.state == JobState::Failed);
    CardStatus {
        text,
        buttons,
        live,
        failed,
    }
}

/// Translated fraction of the thumbnail line, and whether it is still being
/// translated (the rest is then dashed).
fn coverage(l: &Listing, job: Option<&JobView>) -> (f32, bool) {
    if let Some(j) = job {
        let f = j.percent.map_or(0.0, |p| f32::from(p) / 100.0);
        return (f, matches!(j.state, JobState::Running | JobState::Queued));
    }
    if !l.langs.is_empty() && l.langs.iter().all(|(_, complete)| *complete) {
        return (1.0, false);
    }
    let covered = l.covered_secs.values().copied().max().unwrap_or(0);
    let f = l
        .duration_secs
        .filter(|d| *d > 0)
        .map_or(0.0, |d| (covered as f32 / d as f32).clamp(0.0, 1.0));
    (f, false)
}

/// What opening this row hands to the engine: the watch URL for a YouTube id,
/// the stored source for a local file.
pub fn open_input(l: &Listing) -> Option<String> {
    if link::is_video_id(&l.id) {
        return Some(link::watch_url(&l.id));
    }
    l.meta
        .as_ref()
        .map(|m| m.source.clone())
        .filter(|s| !s.is_empty())
}

/// `m:ss` or `h:mm:ss`.
pub fn fmt_duration(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Watched fraction of the thumbnail line; `None` when nothing to draw.
pub fn progress_fraction(l: &Listing) -> Option<f32> {
    let d = l.duration_secs.filter(|d| *d > 0)?;
    (l.position_secs > 0).then(|| (l.position_secs as f32 / d as f32).clamp(0.0, 1.0))
}

/// The language whose earlier version can be restored (read from the
/// listing: no file access while a menu is open).
fn prev_lang(l: &Listing) -> Option<String> {
    l.langs
        .iter()
        .map(|(lang, _)| lang)
        .find(|lang| l.prev_langs.contains(lang))
        .cloned()
}

/// Ids whose thumbnail fetch failed in this process.
fn failed_fetches() -> std::sync::MutexGuard<'static, std::collections::HashSet<String>> {
    static FAILED: std::sync::OnceLock<Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    FAILED
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

enum Msg {
    List(u64, Result<Vec<Listing>, ()>),
    Thumb(String, Option<egui::ColorImage>),
}

#[derive(PartialEq)]
enum ListState {
    Loading,
    Ready,
    Failed,
}

/// Clipboard text is read by a worker, never by a frame.
#[derive(Default)]
struct Clip {
    /// Set by every drawn frame; the worker only reads while it is set.
    want: AtomicBool,
    id: Mutex<Option<String>>,
}

fn spawn_clipboard(ctx: &egui::Context) -> Arc<Clip> {
    let clip = Arc::new(Clip::default());
    let me = Arc::clone(&clip);
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let Ok(mut board) = arboard::Clipboard::new() else {
            return;
        };
        // The launcher owns the other reference; once it is gone, so are we.
        while Arc::strong_count(&me) > 1 {
            std::thread::sleep(Duration::from_millis(1000));
            if !me.want.swap(false, Ordering::Relaxed) {
                continue;
            }
            let found = board
                .get_text()
                .ok()
                .and_then(|t| link::clipboard_video_id(&t));
            let mut slot = me.id.lock().unwrap_or_else(|e| e.into_inner());
            if *slot != found {
                *slot = found;
                ctx.request_repaint();
            }
        }
    });
    clip
}

/// Channel ids whose avatar fetch failed in this process.
fn failed_avatars() -> std::sync::MutexGuard<'static, std::collections::HashSet<String>> {
    static FAILED: std::sync::OnceLock<Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    FAILED
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// The video's channel avatar, asked for on the thumbnail worker's queue:
/// once per video, only when the meta names a `/channel/<id>` link and the
/// file is missing; a failure is not retried until the program restarts.
fn fetch_avatar_once(rt: &tokio::runtime::Runtime, cache: &Cache, id: &str) {
    let dest = cache.channel_avatar_path(id);
    if dest.is_file() || !link::is_video_id(id) {
        return;
    }
    let Some(channel) = cache
        .read_meta(id)
        .and_then(|m| m.channel_url)
        .and_then(|u| crate::cache::channel_id_from_url(&u).map(str::to_string))
    else {
        return;
    };
    if failed_avatars().contains(&channel) {
        return;
    }
    match rt.block_on(crate::cache::fetch_channel_avatar(&channel, &dest)) {
        Ok(()) if dest.is_file() => {
            let _ = cache.set_channel_avatar(id);
        }
        Ok(()) => {}
        Err(e) => {
            if std::env::var_os("CHEVREN_DEBUG").is_some() {
                eprintln!("[chevren] channel avatar: {e}");
            }
            let _ = failed_avatars().insert(channel);
        }
    }
}

/// Fetches (when missing) and decodes the thumbnails asked for, one at a
/// time, off the UI thread. Ends when the launcher drops its sender.
fn spawn_thumbs(ctx: &egui::Context, cache: Cache, tx: Sender<Msg>) -> Sender<String> {
    let (req_tx, req_rx) = mpsc::channel::<String>();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok();
        for id in req_rx {
            let path = cache.thumb_path(&id);
            let skip = failed_fetches().contains(&id);
            if !path.is_file()
                && link::is_video_id(&id)
                && !skip
                && let Some(rt) = &rt
            {
                // A missing thumbnail stays missing; the card keeps its placeholder
                // and, offline, is not asked for again until the program restarts.
                if rt
                    .block_on(crate::cache::fetch_thumbnail(&id, &path))
                    .is_err()
                {
                    let _ = failed_fetches().insert(id.clone());
                }
            }
            let img = decode_thumbnail(&path);
            if tx.send(Msg::Thumb(id.clone(), img)).is_err() {
                return;
            }
            ctx.request_repaint();
            // After the thumbnail, so a slow avatar never delays the cards.
            if let Some(rt) = &rt {
                fetch_avatar_once(rt, &cache, &id);
            }
        }
    });
    req_tx
}

pub struct Launcher {
    input: String,
    rows: Vec<Listing>,
    state: ListState,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    /// Which `reload` the list in `rows` may come from; older answers drop.
    generation: u64,
    thumbs: HashMap<String, Option<egui::TextureHandle>>,
    /// Ids already handed to the thumbnail worker.
    requested: HashSet<String>,
    thumb_req: Sender<String>,
    /// Videos that had a job on the last frame: one that is gone finished.
    job_ids: Vec<String>,
    clip: Arc<Clip>,
    error: Option<String>,
    confirm_delete: Option<String>,
    cache: Cache,
    want_focus: bool,
}

impl Launcher {
    pub fn new(ctx: &egui::Context, cache: Cache) -> Self {
        let (tx, rx) = mpsc::channel();
        let mut l = Launcher {
            input: String::new(),
            rows: Vec::new(),
            state: ListState::Loading,
            thumb_req: spawn_thumbs(ctx, cache.clone(), tx.clone()),
            tx,
            rx,
            generation: 0,
            thumbs: HashMap::new(),
            requested: HashSet::new(),
            job_ids: Vec::new(),
            clip: spawn_clipboard(ctx),
            error: None,
            confirm_delete: None,
            cache,
            want_focus: true,
        };
        l.reload(ctx);
        l
    }

    /// A launcher with fixed rows and ready textures, no worker threads: only
    /// for the headless UI snapshots (`ui-snapshots`).
    #[cfg(all(test, feature = "ui-snapshots"))]
    pub(super) fn for_snapshot(
        rows: Vec<Listing>,
        thumbs: HashMap<String, Option<egui::TextureHandle>>,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        // The receiver is dropped at once: thumbnail requests go nowhere.
        let (thumb_req, _) = mpsc::channel();
        Launcher {
            input: String::new(),
            requested: rows.iter().map(|l| l.id.clone()).collect(),
            rows,
            state: ListState::Ready,
            tx,
            rx,
            generation: 0,
            thumbs,
            thumb_req,
            job_ids: Vec::new(),
            clip: Arc::new(Clip::default()),
            error: None,
            confirm_delete: None,
            cache: Cache::new(std::env::temp_dir().join("chevren-ui-snapshots-unused")),
            want_focus: false,
        }
    }

    /// Shows a one-line problem under the link field.
    pub fn set_error(&mut self, message: impl Into<String>) {
        self.error = Some(message.into());
    }

    /// Back on the launcher: refresh the list, focus the field.
    pub fn entered(&mut self, ctx: &egui::Context) {
        self.want_focus = true;
        self.reload(ctx);
    }

    /// Re-reads the cache off the UI thread. Thumbnails come later, for the
    /// cards that are on screen.
    pub fn reload(&mut self, ctx: &egui::Context) {
        self.generation += 1;
        // A thumbnail that was missing gets another chance.
        self.thumbs.retain(|_, t| t.is_some());
        self.requested.retain(|id| self.thumbs.contains_key(id));
        let (generation, tx) = (self.generation, self.tx.clone());
        let (ctx, cache) = (ctx.clone(), self.cache.clone());
        std::thread::spawn(move || {
            let listed = cache.listing().map_err(|_| ());
            if tx.send(Msg::List(generation, listed)).is_ok() {
                ctx.request_repaint();
            }
        });
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let msgs: Vec<Msg> = self.rx.try_iter().collect();
        for m in msgs {
            match m {
                Msg::List(g, _) if g != self.generation => {}
                Msg::List(_, Ok(rows)) => {
                    self.rows = rows;
                    self.state = ListState::Ready;
                }
                Msg::List(_, Err(())) => {
                    self.rows.clear();
                    self.state = ListState::Failed;
                }
                Msg::Thumb(id, img) => {
                    let tex =
                        img.map(|i| ctx.load_texture(format!("thumb-{id}"), i, Default::default()));
                    self.thumbs.insert(id, tex);
                }
            }
        }
    }

    fn clipboard_id(&self) -> Option<String> {
        self.clip
            .id
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        t: &Tokens,
        model: Option<&str>,
        jobs: &[JobView],
    ) -> Option<Action> {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        self.clip.want.store(true, Ordering::Relaxed);
        let mut action = None;

        // A job that left the queue finished (or was deleted): its card's
        // cache state changed, so read the list again.
        let ids: Vec<String> = jobs.iter().map(|j| j.video_id.clone()).collect();
        if self.job_ids.iter().any(|id| !ids.contains(id)) {
            self.reload(&ctx);
        }
        self.job_ids = ids;

        // Ctrl+V anywhere on the launcher opens a pasted link.
        let pasted = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Paste(s) => Some(s.clone()),
                _ => None,
            })
        });
        if let Some(s) = pasted
            && let Some(r) = single::parse_line(s.trim())
        {
            self.input.clear();
            self.error = None;
            action = Some(open(r.url, r.start_secs));
            // The focused field must not also take the pasted text.
            ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Paste(_))));
        }

        let rows = std::mem::take(&mut self.rows);
        let mut delete_ask = None;

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let full_w = ui.available_width();
                let (left, w) = grid::column(full_w);
                let origin = ui.cursor().min;
                let col = egui::Rect::from_min_size(
                    pos2(origin.x + left, origin.y),
                    vec2(w, f32::INFINITY),
                );
                ui.scope_builder(egui::UiBuilder::new().max_rect(col), |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add_space(24.0);
                    if let Some(a) = self.header(ui, t, model) {
                        action = Some(a);
                    }
                    if let Some(a) = self.header_note(ui, t) {
                        action = Some(a);
                    }
                    ui.add_space(32.0);
                    self.grid(ui, t, w, &rows, jobs, &mut action, &mut delete_ask);
                    ui.add_space(32.0);
                });
            });
        self.rows = rows;

        if let Some(id) = delete_ask {
            self.confirm_delete = Some(id);
        }
        if let Some(id) = self.delete_dialog(&ctx) {
            action = Some(Action::Delete(id));
        }
        action
    }

    /// The session's answer to [`Action::Delete`].
    pub fn deleted(&mut self, ctx: &egui::Context, ok: bool) {
        if ok {
            self.reload(ctx);
        } else {
            self.error = Some(text::ACTION_FAILED.to_string());
        }
    }

    /// One row of 40 px: link field, İzle, model, Ayarlar. The field's left
    /// edge is the column's left edge, Ayarlar' right edge its right edge.
    fn header(&mut self, ui: &mut egui::Ui, t: &Tokens, model: Option<&str>) -> Option<Action> {
        let mut action = None;
        let clip_id = self.clipboard_id();
        let w = ui.available_width();
        ui.allocate_ui_with_layout(
            vec2(w, 40.0),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                // Settings: no frame, no padding, so its edge is the column's.
                ui.scope(|ui| {
                    ui.spacing_mut().button_padding = vec2(0.0, 0.0);
                    let v = ui.visuals_mut();
                    v.override_text_color = None;
                    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, t.text2);
                    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, t.text);
                    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, t.text);
                    let btn = egui::Button::new(
                        RichText::new(text::SETTINGS).text_style(TextStyle::Small),
                    )
                    .frame(false);
                    if ui.add(btn).clicked() {
                        action = Some(Action::Settings);
                    }
                });
                ui.add_space(12.0);
                ui.scope(|ui| {
                    ui.set_max_width(200.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(model.unwrap_or(text::NO_MODEL))
                                .text_style(TextStyle::Small)
                                .color(t.text2),
                        )
                        .truncate(),
                    );
                });
                ui.add_space(24.0);
                let go = ui.add_sized(
                    [72.0, 40.0],
                    egui::Button::new(RichText::new(text::OPEN).color(t.bg)).fill(t.text),
                );
                ui.add_space(8.0);
                let edit = ui.add_sized(
                    [ui.available_width(), 40.0],
                    egui::TextEdit::singleline(&mut self.input)
                        .hint_text(text::URL_HINT)
                        .vertical_align(egui::Align::Center)
                        .margin(egui::Margin::symmetric(12, 10)),
                );
                if self.want_focus && self.confirm_delete.is_none() {
                    edit.request_focus();
                    self.want_focus = false;
                }
                if edit.changed() {
                    self.error = None;
                }
                let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if go.clicked() || enter {
                    let typed = self.input.trim().to_string();
                    if typed.is_empty() {
                        if let Some(id) = &clip_id {
                            action = Some(open(link::watch_url(id), 0));
                        }
                    } else if let Some(r) = single::parse_line(&typed) {
                        self.input.clear();
                        self.error = None;
                        action = Some(open(r.url, r.start_secs));
                    } else {
                        self.error = Some(text::BAD_LINK.to_string());
                    }
                    if action.is_none() {
                        edit.request_focus();
                    }
                }
            },
        );
        action
    }

    /// The error or clipboard line, 4 px under the header.
    fn header_note(&mut self, ui: &mut egui::Ui, t: &Tokens) -> Option<Action> {
        let mut action = None;
        let clip_id = self.clipboard_id();
        if let Some(e) = &self.error {
            ui.add_space(4.0);
            ui.label(RichText::new(e).color(t.danger));
            // A block Settings can fix: the way there is one click.
            if super::youtube_ui::is_sign_in_text(e) && ui.button(text::SETTINGS).clicked() {
                action = Some(Action::Settings);
            }
        } else if let Some(id) = clip_id.filter(|_| self.input.trim().is_empty()) {
            ui.add_space(4.0);
            let line = format!(
                "{}: youtube.com/watch?v={id} · {}",
                text::CLIPBOARD_OFFER,
                text::CLIPBOARD_ENTER
            );
            if ui
                .add(egui::Label::new(RichText::new(line).color(t.text2)).sense(Sense::click()))
                .clicked()
            {
                action = Some(open(link::watch_url(&id), 0));
            }
        }
        action
    }

    /// The "Son izlenenler" block. `w` is the content column's width; every
    /// edge starts at the column's left.
    #[allow(clippy::too_many_arguments)]
    fn grid(
        &mut self,
        ui: &mut egui::Ui,
        t: &Tokens,
        w: f32,
        rows: &[Listing],
        jobs: &[JobView],
        action: &mut Option<Action>,
        delete_ask: &mut Option<String>,
    ) {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.label(text::section(text::RECENT));
        ui.add_space(12.0);
        let (cols, card_w) = grid::layout(w);
        if rows.is_empty() {
            match self.state {
                ListState::Loading => {
                    ui.label(RichText::new(text::RECENT_LOADING).color(t.text2));
                    ui.add_space(12.0);
                    skeleton_row(ui, t, cols, card_w);
                }
                ListState::Failed => {
                    ui.label(RichText::new(text::RECENT_FAILED).color(t.danger));
                }
                ListState::Ready => {
                    ui.scope(|ui| {
                        ui.set_max_width(560.0_f32.min(w));
                        ui.label(RichText::new(text::RECENT_EMPTY).color(t.text2));
                    });
                }
            }
            return;
        }
        let card_h = grid::card_height(card_w);
        for chunk in rows.chunks(cols) {
            let (row, _) = ui.allocate_exact_size(vec2(w, card_h), Sense::hover());
            ui.add_space(grid::GAP_Y);
            // Off screen rows cost nothing: no drawing, no thumbnail.
            if !ui.is_rect_visible(row) {
                continue;
            }
            for (i, l) in chunk.iter().enumerate() {
                let x = row.left() + i as f32 * (card_w + grid::GAP_X);
                let rect = egui::Rect::from_min_size(pos2(x, row.top()), vec2(card_w, card_h));
                let job = jobs.iter().find(|j| j.video_id == l.id);
                self.card(ui, t, l, job, rect, action, delete_ask);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn card(
        &mut self,
        ui: &mut egui::Ui,
        t: &Tokens,
        l: &Listing,
        job: Option<&JobView>,
        rect: egui::Rect,
        action: &mut Option<Action>,
        delete_ask: &mut Option<String>,
    ) {
        if self.requested.insert(l.id.clone()) {
            let _ = self.thumb_req.send(l.id.clone());
        }
        // Made before the buttons, so a click on a button never reaches it.
        let resp = ui.interact(rect, ui.id().with(("card", &l.id)), Sense::click());
        let title = l
            .meta
            .as_ref()
            .map(|m| m.title.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(text::UNTITLED)
            .to_string();
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title.clone())
        });
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let thumb =
            egui::Rect::from_min_size(rect.min, vec2(rect.width(), rect.width() * 9.0 / 16.0));
        self.paint_thumb(ui, t, l, job, thumb, resp.hovered());

        // Title: two lines at most, the room for both is always kept.
        let body = TextStyle::Button.resolve(ui.style());
        let mut lj = egui::text::LayoutJob::simple(title.clone(), body, t.text, rect.width());
        lj.wrap.max_rows = 2;
        lj.wrap.overflow_character = Some('…');
        let g = ui.fonts(|f| f.layout_job(lj));
        let title_rect = egui::Rect::from_min_size(
            pos2(rect.left(), thumb.bottom() + grid::CARD_GAP),
            vec2(rect.width(), grid::TITLE_H),
        );
        let cut = g.elided;
        ui.painter().galley(title_rect.min, g, t.text);
        if cut {
            ui.interact(title_rect, ui.id().with(("title", &l.id)), Sense::hover())
                .on_hover_text(title);
        }

        // Status row: text left, icon buttons right, `⋯` last.
        let status = card_status(l, job);
        let y = rect.bottom() - grid::ROW_H;
        let (text_max, _) = grid::status_row(rect.width(), status.buttons.len());
        self.status_text(ui, t, &status, pos2(rect.left(), y), text_max, &l.id);

        let mut clicked = None;
        let menu_resp = ui
            .scope(|ui| {
                let v = ui.visuals_mut();
                v.override_text_color = None;
                for (wv, fg) in [
                    (&mut v.widgets.inactive, t.text2),
                    (&mut v.widgets.hovered, t.text),
                    (&mut v.widgets.active, t.text),
                ] {
                    wv.fg_stroke = Stroke::new(1.0_f32, fg);
                    wv.corner_radius = egui::CornerRadius::same(6);
                }
                v.widgets.hovered.bg_fill = t.hover;
                v.widgets.hovered.weak_bg_fill = t.hover;
                v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, t.line);
                v.widgets.active.bg_stroke = Stroke::new(1.0_f32, t.line);
                ui.spacing_mut().button_padding = vec2(6.0, 6.0);
                let mut x = rect.right() - grid::ICON_BTN;
                let menu_rect =
                    egui::Rect::from_min_size(pos2(x, y), vec2(grid::ICON_BTN, grid::ICON_BTN));
                let menu_resp = icon_button(ui, menu_rect, t, egui_phosphor::regular::DOTS_THREE)
                    .on_hover_text(text::MENU_MORE);
                menu_resp.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text::MENU_MORE)
                });
                for b in status.buttons.iter().rev() {
                    x -= grid::ICON_GAP + grid::ICON_BTN;
                    let r =
                        egui::Rect::from_min_size(pos2(x, y), vec2(grid::ICON_BTN, grid::ICON_BTN));
                    let resp = icon_button(ui, r, t, b.icon()).on_hover_text(b.label());
                    resp.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, b.label())
                    });
                    if resp.clicked() {
                        clicked = Some(*b);
                    }
                }
                menu_resp
            })
            .inner;
        egui::Popup::menu(&menu_resp).show(|ui| self.menu(ui, l, action, delete_ask));
        if let Some(b) = clicked {
            *action = Some(Action::Card(b, l.id.clone()));
        } else if resp.clicked()
            && action.is_none()
            && let Some(input) = open_input(l)
        {
            *action = Some(Action::Open {
                input,
                start_secs: l.position_secs,
                refresh: false,
                refresh_whisper: false,
            });
        }
    }

    /// The status text, vertically centred in its 28 px row. Only an error's
    /// reason may be cut (the full text is then in its tooltip).
    fn status_text(
        &self,
        ui: &egui::Ui,
        t: &Tokens,
        status: &CardStatus,
        at: egui::Pos2,
        max_w: f32,
        id: &str,
    ) {
        let font = text::label_style().resolve(ui.style());
        let mut job = egui::text::LayoutJob::default();
        let fmt = |color| egui::text::TextFormat::simple(font.clone(), color);
        let mut x = at.x;
        let mut max_w = max_w;
        if status.failed {
            let head = format!("{}:", text::CARD_ERROR);
            let rest = status.text[head.len()..].to_string();
            job.append(&head, 0.0, fmt(t.danger));
            job.append(&rest, 0.0, fmt(t.text2));
            // A small filled dot in front.
            let c = pos2(at.x + 3.0, at.y + grid::ROW_H / 2.0);
            ui.painter().circle_filled(c, 3.0, t.danger);
            x += 12.0;
            max_w = (max_w - 12.0).max(0.0);
        } else {
            let color = if status.live { t.text } else { t.text2 };
            job.append(&status.text, 0.0, fmt(color));
        }
        job.wrap = egui::text::TextWrapping {
            max_width: max_w,
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('…'),
        };
        let g = ui.fonts(|f| f.layout_job(job));
        let pos = pos2(x, at.y + (grid::ROW_H - g.size().y) / 2.0);
        let rect = egui::Rect::from_min_size(pos, g.size());
        ui.painter().galley(pos, g, t.text2);
        if status.failed {
            ui.interact(rect, ui.id().with(("status", id)), Sense::hover())
                .on_hover_text(&status.text);
        }
    }

    fn paint_thumb(
        &self,
        ui: &egui::Ui,
        t: &Tokens,
        l: &Listing,
        job: Option<&JobView>,
        r: egui::Rect,
        hovered: bool,
    ) {
        match self.thumbs.get(&l.id) {
            Some(Some(tex)) => {
                egui::Image::from_texture((tex.id(), tex.size_vec2()))
                    .corner_radius(THUMB_RADIUS)
                    .paint_at(ui, r);
            }
            _ => {
                ui.painter().rect_filled(r, THUMB_RADIUS, t.surface);
            }
        }
        let p = ui.painter();
        if let Some(d) = l.duration_secs {
            let font = TextStyle::Small.resolve(ui.style());
            let g = p.layout_no_wrap(fmt_duration(d), font, Color32::WHITE);
            let chip = egui::Rect::from_min_size(
                pos2(
                    r.right() - 8.0 - g.size().x - 12.0,
                    r.bottom() - 10.0 - g.size().y - 4.0,
                ),
                g.size() + vec2(12.0, 4.0),
            );
            p.rect_filled(chip, 4.0, Color32::from_black_alpha(190));
            p.galley(chip.min + vec2(6.0, 2.0), g, Color32::WHITE);
        }
        // Translated part: a plain 2 px line; still translating: dashed.
        let (f, translating) = coverage(l, job);
        let ly = r.bottom() - 5.0;
        let split = r.left() + r.width() * f;
        if f > 0.0 {
            p.rect_filled(
                egui::Rect::from_min_max(pos2(r.left(), ly - 1.0), pos2(split, ly + 1.0)),
                0.0,
                Color32::from_white_alpha(153),
            );
        }
        if translating && split < r.right() {
            for s in Shape::dashed_line(
                &[pos2(split, ly), pos2(r.right(), ly)],
                Stroke::new(2.0_f32, Color32::from_white_alpha(110)),
                5.0,
                4.0,
            ) {
                p.add(s);
            }
        }
        // Watched part, on hover only: 4 px filled.
        if hovered && let Some(w) = progress_fraction(l) {
            let bar = egui::Rect::from_min_max(
                pos2(r.left(), r.bottom() - 4.0),
                pos2(r.left() + r.width() * w, r.bottom()),
            );
            p.rect_filled(bar, 0.0, t.text);
        }
    }

    fn menu(
        &mut self,
        ui: &mut egui::Ui,
        l: &Listing,
        action: &mut Option<Action>,
        delete_ask: &mut Option<String>,
    ) {
        let prev = prev_lang(l);
        for item in menu_items(prev.is_some()) {
            if !ui.button(item.label()).clicked() {
                continue;
            }
            ui.close();
            let input = open_input(l);
            match item {
                MenuItem::RestorePrev => match (input, prev.clone()) {
                    (Some(input), Some(lang)) => {
                        *action = Some(Action::RestorePrev {
                            input,
                            video_id: l.id.clone(),
                            lang,
                            start_secs: l.position_secs,
                        });
                    }
                    _ => self.error = Some(text::ACTION_FAILED.to_string()),
                },
                MenuItem::Retranslate | MenuItem::RewriteWhisper => {
                    if let Some(input) = input {
                        *action = Some(Action::Open {
                            input,
                            start_secs: l.position_secs,
                            refresh: item == MenuItem::Retranslate,
                            refresh_whisper: item == MenuItem::RewriteWhisper,
                        });
                    }
                }
                MenuItem::Delete => *delete_ask = Some(l.id.clone()),
                MenuItem::OpenFolder => {
                    if open_folder(&self.cache.video_dir_of(&l.id)).is_err() {
                        self.error = Some(text::ACTION_FAILED.to_string());
                    }
                }
            }
        }
    }

    /// The video whose deletion was just confirmed.
    fn delete_dialog(&mut self, ctx: &egui::Context) -> Option<String> {
        let id = self.confirm_delete.clone()?;
        let mut done = false;
        let mut confirmed = false;
        let modal = egui::Modal::new(egui::Id::new("confirm-delete")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.label(text::section(text::DELETE_TITLE));
            ui.add_space(4.0);
            ui.label(text::DELETE_BODY);
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                if ui.button(text::DELETE_CONFIRM).clicked() {
                    confirmed = true;
                    done = true;
                }
                if ui.button(text::CANCEL).clicked() {
                    done = true;
                }
            });
        });
        if done || modal.should_close() {
            self.confirm_delete = None;
        }
        confirmed.then_some(id)
    }
}

/// A card's square icon button: bare until hovered. The glyph is painted
/// by hand, centred on its glyph box; measured on the render: ink centre ==
/// box centre at 1900 and 700.
fn icon_button(ui: &mut egui::Ui, r: egui::Rect, t: &Tokens, icon: &str) -> egui::Response {
    let resp = ui.put(
        r,
        egui::Button::new("")
            .frame_when_inactive(false)
            .min_size(vec2(grid::ICON_BTN, grid::ICON_BTN)),
    );
    let color = if resp.hovered() { t.text } else { t.text2 };
    let font = egui::FontId::new(
        16.0,
        egui::FontFamily::Name(super::theme::ICON_FAMILY.into()),
    );
    let g = ui.painter().layout_no_wrap(icon.to_string(), font, color);
    let pos = r.center() - g.size() / 2.0;
    ui.painter().galley(pos, g, color);
    resp
}

/// One row of grey placeholder cards while the list is read.
fn skeleton_row(ui: &mut egui::Ui, t: &Tokens, cols: usize, card_w: f32) {
    let h = grid::card_height(card_w);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    let p = ui.painter();
    for i in 0..cols {
        let x = row.left() + i as f32 * (card_w + grid::GAP_X);
        let thumb =
            egui::Rect::from_min_size(pos2(x, row.top()), vec2(card_w, card_w * 9.0 / 16.0));
        p.rect_filled(thumb, THUMB_RADIUS, t.surface);
        let ty = thumb.bottom() + grid::CARD_GAP;
        let title = egui::Rect::from_min_size(pos2(x, ty), vec2(card_w * 0.7, 14.0));
        p.rect_filled(title, 4.0, t.surface);
        let sy = row.bottom() - grid::ROW_H + (grid::ROW_H - 13.0) / 2.0;
        let status = egui::Rect::from_min_size(pos2(x, sy), vec2(96.0, 13.0));
        p.rect_filled(status, 4.0, t.surface);
    }
}

fn open(url: String, start_secs: u64) -> Action {
    Action::Open {
        input: url,
        start_secs,
        refresh: false,
        refresh_whisper: false,
    }
}

fn decode_thumbnail(path: &Path) -> Option<egui::ColorImage> {
    let bytes = std::fs::read(path).ok()?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()))
}

/// Shows a folder in the system file manager (never blocks; no shell).
pub(super) fn open_folder(dir: &Path) -> std::io::Result<()> {
    let opener = if cfg!(target_os = "windows") {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut child = std::process::Command::new(opener)
        .arg(dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::Meta;

    fn listing(langs: &[(&str, bool)], kind: Option<(&str, &str)>) -> Listing {
        let mut meta = Meta::default();
        if let Some((l, k)) = kind {
            meta.kinds.insert(l.into(), k.into());
        }
        Listing {
            id: "abcdefghijk".into(),
            meta: Some(meta),
            langs: langs.iter().map(|(l, c)| ((*l).into(), *c)).collect(),
            bytes: 0,
            legacy: false,
            position_secs: 0,
            thumbnail: None,
            duration_secs: None,
            covered_secs: Default::default(),
            job: None,
            prev_langs: vec![],
            channel_name: None,
            channel_url: None,
            channel_avatar: None,
        }
    }

    #[test]
    fn prev_lang_comes_from_the_listing_without_file_access() {
        let mut l = listing(&[("en", true), ("tr", true)], None);
        assert_eq!(prev_lang(&l), None);
        l.prev_langs = vec!["tr".into()];
        assert_eq!(prev_lang(&l).as_deref(), Some("tr"));
        l.prev_langs = vec!["de".into()];
        assert_eq!(prev_lang(&l), None);
    }

    fn jv(state: JobState, percent: Option<u8>, error: Option<&str>) -> JobView {
        JobView {
            video_id: "abcdefghijk".into(),
            state,
            percent,
            error: error.map(Into::into),
        }
    }

    #[test]
    fn card_status_texts_and_buttons() {
        use CardButton::{Cancel, Pause, Resume};
        let l = listing(&[("tr", false)], None);
        let st = |j: JobView| card_status(&l, Some(&j));
        let c = st(jv(JobState::Running, Some(45), None));
        assert_eq!(
            (c.text.as_str(), c.buttons),
            ("Çevriliyor · %45", &[Pause, Cancel][..])
        );
        let c = st(jv(JobState::Running, None, None));
        assert_eq!(c.text, "Çevriliyor");
        let c = st(jv(JobState::Queued, Some(7), None));
        assert_eq!(
            (c.text.as_str(), c.buttons),
            ("Sırada", &[Pause, Cancel][..])
        );
        let c = st(jv(JobState::Paused, Some(30), None));
        assert_eq!(
            (c.text.as_str(), c.buttons),
            ("Duraklatıldı · %30", &[Resume, Cancel][..])
        );
        let c = st(jv(JobState::Cancelled, Some(12), None));
        assert_eq!(
            (c.text.as_str(), c.buttons),
            ("İptal edildi · %12", &[Resume][..])
        );
        assert_eq!(st(jv(JobState::Cancelled, None, None)).text, "İptal edildi");
        let c = st(jv(JobState::Failed, None, Some("ağ yok\nayrıntı")));
        assert_eq!(
            (c.text.as_str(), c.buttons),
            ("Hata: ağ yok", &[Resume][..])
        );
        assert!(
            st(jv(JobState::Failed, None, None))
                .text
                .contains(text::JOB_ERR_UNKNOWN)
        );
        // Complete: ready, nothing to press.
        let done = card_status(&listing(&[("tr", true)], None), None);
        assert_eq!((done.text.as_str(), done.buttons), ("Hazır", &[][..]));
        // No translation at all.
        let none = card_status(&listing(&[], None), None);
        assert_eq!(
            (none.text.as_str(), none.buttons),
            (text::STATUS_NONE, &[][..])
        );
        // Unfinished and without a job: behaves as paused, with its percent.
        let mut part = listing(&[("tr", false)], None);
        part.duration_secs = Some(200);
        part.covered_secs.insert("tr".into(), 50);
        let c = card_status(&part, None);
        assert_eq!(
            (c.text.as_str(), c.buttons),
            ("Duraklatıldı · %25", &[Resume][..])
        );
        part.duration_secs = None;
        assert_eq!(card_status(&part, None).text, "Duraklatıldı");
    }

    /// Every status label, with the widest percent, fits the text room a 240 px
    /// card leaves beside its icon buttons: no label is ever cut.
    #[test]
    fn status_labels_fit_the_smallest_card() {
        let ctx = egui::Context::default();
        super::super::theme::install(&ctx, &super::super::theme::Tokens::dark(), true);
        let mut checked = 0;
        let _ = ctx.run(Default::default(), |ctx| {
            let font = text::label_style().resolve(&ctx.style());
            let l = listing(&[("tr", false)], None);
            let mut all: Vec<CardStatus> = Vec::new();
            for state in [
                JobState::Running,
                JobState::Queued,
                JobState::Paused,
                JobState::Cancelled,
            ] {
                all.push(card_status(&l, Some(&jv(state, Some(100), None))));
            }
            all.push(card_status(&listing(&[("tr", true)], None), None));
            all.push(card_status(&listing(&[], None), None));
            let mut part = listing(&[("tr", false)], None);
            part.duration_secs = Some(100);
            part.covered_secs.insert("tr".into(), 100);
            all.push(card_status(&part, None));
            for st in all {
                let room = grid::status_row(grid::MIN_CARD_W, st.buttons.len()).0;
                let w = ctx.fonts(|f| {
                    f.layout_no_wrap(st.text.clone(), font.clone(), Color32::WHITE)
                        .size()
                        .x
                });
                assert!(w <= room, "{:?}: {w} > {room}", st.text);
                checked += 1;
            }
        });
        assert_eq!(checked, 7);
    }

    #[test]
    fn no_partial_text_left() {
        assert!(!include_str!("text.rs").contains("Yarım kaldı"));
        for j in [None, Some(jv(JobState::Paused, Some(5), None))] {
            for langs in [&[][..], &[("tr", false)][..], &[("tr", true)][..]] {
                let c = card_status(&listing(langs, None), j.as_ref());
                assert!(!c.text.contains("Yarım"));
            }
        }
    }

    #[test]
    fn menu_offers_going_back_only_with_an_earlier_version() {
        assert!(!menu_items(false).contains(&MenuItem::RestorePrev));
        assert_eq!(menu_items(true)[0], MenuItem::RestorePrev);
        for has in [false, true] {
            let m = menu_items(has);
            for i in [
                MenuItem::Retranslate,
                MenuItem::RewriteWhisper,
                MenuItem::Delete,
                MenuItem::OpenFolder,
            ] {
                assert!(m.contains(&i));
            }
        }
    }

    #[test]
    fn rows_open_by_watch_url_or_stored_source() {
        let l = listing(&[("tr", true)], None);
        assert_eq!(
            open_input(&l).as_deref(),
            Some("https://www.youtube.com/watch?v=abcdefghijk")
        );
        let mut local = listing(&[], None);
        local.id = "local-1234".into();
        assert_eq!(open_input(&local), None);
        local.meta.as_mut().unwrap().source = "/tmp/a.mp4".into();
        assert_eq!(open_input(&local).as_deref(), Some("/tmp/a.mp4"));
    }

    #[test]
    fn duration_and_progress_formats() {
        assert_eq!(fmt_duration(65), "1:05");
        assert_eq!(fmt_duration(3725), "1:02:05");
        let mut l = listing(&[("tr", true)], None);
        assert_eq!(progress_fraction(&l), None);
        l.duration_secs = Some(200);
        l.position_secs = 50;
        assert_eq!(progress_fraction(&l), Some(0.25));
        l.position_secs = 999;
        assert_eq!(progress_fraction(&l), Some(1.0));
    }
}
