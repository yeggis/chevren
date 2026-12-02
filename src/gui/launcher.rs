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

const COLUMN_W: f32 = 720.0;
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
}

/// A card's status line and the buttons beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardStatus {
    pub text: String,
    pub buttons: &'static [CardButton],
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
    CardStatus { text, buttons }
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
            if tx.send(Msg::Thumb(id, img)).is_err() {
                return;
            }
            ctx.request_repaint();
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
                let side = ((full_w - COLUMN_W) / 2.0).max(24.0);
                ui.horizontal_top(|ui| {
                    ui.add_space(side);
                    ui.vertical(|ui| {
                        ui.set_width(COLUMN_W.min(ui.available_width() - side));
                        ui.add_space(16.0);
                        // Right-top: the model in use, quietly.
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(text::SETTINGS)
                                            .text_style(TextStyle::Small)
                                            .color(t.text2),
                                    )
                                    .frame(false),
                                )
                                .clicked()
                            {
                                action = Some(Action::Settings);
                            }
                            let label = model.unwrap_or(text::NO_MODEL);
                            ui.label(
                                RichText::new(label)
                                    .text_style(TextStyle::Small)
                                    .color(t.text2),
                            );
                        });
                        ui.add_space(16.0);
                        if let Some(a) = self.link_field(ui, &ctx, t) {
                            action = Some(a);
                        }
                    });
                });
                ui.add_space(32.0);
                self.grid(ui, t, full_w, &rows, jobs, &mut action, &mut delete_ask);
                ui.add_space(32.0);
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

    fn link_field(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, t: &Tokens) -> Option<Action> {
        let mut action = None;
        let clip_id = self.clipboard_id();
        ui.horizontal(|ui| {
            let w = ui.available_width() - 72.0 - ui.spacing().item_spacing.x;
            let edit = ui.add_sized(
                [w, 40.0],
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
            let go = ui.add_sized(
                [72.0, 40.0],
                egui::Button::new(RichText::new(text::OPEN).color(t.bg)).fill(t.text),
            );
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
        });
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
        let _ = ctx;
        action
    }

    #[allow(clippy::too_many_arguments)]
    fn grid(
        &mut self,
        ui: &mut egui::Ui,
        t: &Tokens,
        full_w: f32,
        rows: &[Listing],
        jobs: &[JobView],
        action: &mut Option<Action>,
        delete_ask: &mut Option<String>,
    ) {
        ui.horizontal(|ui| {
            ui.add_space(grid::MARGIN);
            ui.label(text::section(text::RECENT));
        });
        ui.add_space(8.0);
        if rows.is_empty() {
            let (msg, color) = match self.state {
                ListState::Loading => (text::RECENT_LOADING, t.text2),
                ListState::Failed => (text::RECENT_FAILED, t.danger),
                ListState::Ready => (text::RECENT_EMPTY, t.text2),
            };
            // Placeholder cards under the message while the list is read.
            ui.horizontal(|ui| {
                ui.add_space(grid::MARGIN);
                ui.label(RichText::new(msg).color(color));
            });
            return;
        }
        let (cols, card_w) = grid::layout(full_w);
        let title_h = 2.0 * ui.fonts(|f| f.row_height(&TextStyle::Button.resolve(ui.style())));
        let thumb_h = card_w * 9.0 / 16.0;
        let card_h = thumb_h + 6.0 + title_h + 4.0 + grid::BTN_H;
        ui.spacing_mut().item_spacing.y = 0.0;
        for chunk in rows.chunks(cols) {
            let (row, _) = ui.allocate_exact_size(vec2(full_w, card_h), Sense::hover());
            ui.add_space(grid::GAP_Y);
            // Off screen rows cost nothing: no drawing, no thumbnail.
            if !ui.is_rect_visible(row) {
                continue;
            }
            for (i, l) in chunk.iter().enumerate() {
                let x = row.left() + grid::MARGIN + i as f32 * (card_w + grid::GAP_X);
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

        let body = TextStyle::Button.resolve(ui.style());
        let small = TextStyle::Small.resolve(ui.style());
        let mut lj = egui::text::LayoutJob::simple(title, body, t.text, rect.width());
        lj.wrap.max_rows = 2;
        lj.wrap.overflow_character = Some('…');
        let g = ui.fonts(|f| f.layout_job(lj));
        ui.painter()
            .galley(pos2(rect.left(), thumb.bottom() + 6.0), g, t.text);

        // Status row: text left, buttons right, `⋯` last.
        let status = card_status(l, job);
        let y = rect.bottom() - grid::BTN_H;
        let probe = one_line(ui, &status.text, small.clone(), t.text2, f32::INFINITY);
        let (text_max, _) = grid::status_row(rect.width(), probe.size().x, status.buttons);
        if text_max > 0.0 {
            let g = one_line(ui, &status.text, small.clone(), t.text2, text_max);
            let ty = y + (grid::BTN_H - g.size().y) / 2.0;
            ui.painter().galley(pos2(rect.left(), ty), g, t.text2);
        }
        let mut x = rect.right() - grid::MENU_W;
        let menu_rect = egui::Rect::from_min_size(pos2(x, y), vec2(grid::MENU_W, grid::BTN_H));
        // A fixed-size button: `menu_button` sizes itself to its padding and
        // spilled past the card's right edge.
        let menu_btn = egui::Button::new(
            RichText::new(egui_phosphor::regular::DOTS_THREE)
                .family(egui::FontFamily::Name(super::theme::ICON_FAMILY.into()))
                .size(20.0),
        )
        .min_size(menu_rect.size());
        // Tight padding so the fixed sizes hold; restored after the buttons.
        let padding = ui.spacing().button_padding;
        ui.spacing_mut().button_padding = vec2(6.0, 4.0);
        let menu_resp = ui.put(menu_rect, menu_btn);
        menu_resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text::MENU_MORE)
        });
        egui::Popup::menu(&menu_resp).show(|ui| self.menu(ui, l, action, delete_ask));
        let mut clicked = None;
        for b in status.buttons.iter().rev() {
            x -= grid::BTN_GAP + grid::BTN_W;
            let r = egui::Rect::from_min_size(pos2(x, y), vec2(grid::BTN_W, grid::BTN_H));
            let btn = egui::Button::new(RichText::new(b.label()).text_style(TextStyle::Small))
                .wrap_mode(egui::TextWrapMode::Truncate)
                .min_size(r.size());
            if ui.put(r, btn).clicked() {
                clicked = Some(*b);
            }
        }
        ui.spacing_mut().button_padding = padding;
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
                    r.right() - 6.0 - g.size().x - 8.0,
                    r.bottom() - 12.0 - g.size().y - 4.0,
                ),
                g.size() + vec2(8.0, 4.0),
            );
            p.rect_filled(chip, 4.0, Color32::from_black_alpha(190));
            p.galley(chip.min + vec2(4.0, 2.0), g, Color32::WHITE);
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

fn open(url: String, start_secs: u64) -> Action {
    Action::Open {
        input: url,
        start_secs,
        refresh: false,
        refresh_whisper: false,
    }
}

/// One line, cut with an ellipsis instead of wrapping.
fn one_line(
    ui: &egui::Ui,
    s: &str,
    font: egui::FontId,
    color: Color32,
    max_w: f32,
) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(s.to_string(), font, color);
    job.wrap = egui::text::TextWrapping {
        max_width: max_w,
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    ui.fonts(|f| f.layout_job(job))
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
