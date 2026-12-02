//! The launcher: link field, clipboard offer and the recent videos. The cache
//! listing, thumbnails (fetch + decode) and clipboard reads all happen on
//! their own threads; drawing only ever looks at finished results.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui::{self, Color32, RichText, Sense, TextStyle, vec2};

use super::theme::Tokens;
use super::{single, text};
use crate::cache::{Cache, Listing};
use crate::link;

/// Rows shown under "Son izlenenler".
const MAX_ROWS: usize = 12;
const ROW_H: f32 = 64.0;
const THUMB: egui::Vec2 = egui::vec2(96.0, 54.0);
const COLUMN_W: f32 = 720.0;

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

/// The short exception shown on a row; `None` for the ordinary case (one
/// complete translation), so only things worth a glance take space.
pub fn row_status(l: &Listing) -> Option<&'static str> {
    if l.langs.is_empty() {
        return Some(text::STATUS_NONE);
    }
    if l.langs.iter().any(|(_, complete)| !complete) {
        return Some(text::STATUS_PARTIAL);
    }
    if l.langs.len() > 1 {
        return Some(text::STATUS_MANY);
    }
    let lang = &l.langs[0].0;
    let from_channel = l
        .meta
        .as_ref()
        .and_then(|m| m.kinds.get(lang))
        .is_some_and(|k| k == "channel");
    from_channel.then_some(text::STATUS_CHANNEL)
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

/// The language whose earlier version can be restored.
fn prev_lang(cache: &Cache, l: &Listing) -> Option<String> {
    l.langs
        .iter()
        .map(|(lang, _)| lang)
        .find(|lang| cache.has_prev(&l.id, lang))
        .cloned()
}

/// Puts the earlier version back. `restore` answers whether the version it
/// brought back is complete; "no" is still a success (a half-done earlier
/// run), only an error means nothing was swapped.
fn restored(cache: &Cache, id: &str, prev: Option<&str>) -> bool {
    prev.is_some_and(|lang| cache.restore(id, lang).is_ok())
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
    List(Result<Vec<Listing>, ()>),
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

pub struct Launcher {
    input: String,
    rows: Vec<Listing>,
    state: ListState,
    rx: Option<Receiver<Msg>>,
    thumbs: HashMap<String, Option<egui::TextureHandle>>,
    clip: Arc<Clip>,
    error: Option<String>,
    menu_open: Option<String>,
    confirm_delete: Option<String>,
    cache: Cache,
    want_focus: bool,
}

impl Launcher {
    pub fn new(ctx: &egui::Context, cache: Cache) -> Self {
        let mut l = Launcher {
            input: String::new(),
            rows: Vec::new(),
            state: ListState::Loading,
            rx: None,
            thumbs: HashMap::new(),
            clip: spawn_clipboard(ctx),
            error: None,
            menu_open: None,
            confirm_delete: None,
            cache,
            want_focus: true,
        };
        l.reload(ctx);
        l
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

    /// Re-reads the cache and loads/fetches thumbnails, off the UI thread.
    pub fn reload(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let (ctx, cache) = (ctx.clone(), self.cache.clone());
        std::thread::spawn(move || {
            let listed = cache.listing().map_err(|_| ());
            let ids: Vec<String> = match &listed {
                Ok(rows) => rows.iter().take(MAX_ROWS).map(|r| r.id.clone()).collect(),
                Err(()) => Vec::new(),
            };
            if tx.send(Msg::List(listed)).is_err() {
                return;
            }
            ctx.request_repaint();
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .ok();
            for id in ids {
                let path = cache.thumb_path(&id);
                let skip = failed_fetches().contains(&id);
                if !path.is_file()
                    && link::is_video_id(&id)
                    && !skip
                    && let Some(rt) = &rt
                {
                    // A missing thumbnail stays missing; the row keeps its placeholder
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
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.rx else { return };
        let msgs: Vec<Msg> = rx.try_iter().collect();
        for m in msgs {
            match m {
                Msg::List(Ok(rows)) => {
                    self.rows = rows;
                    self.state = ListState::Ready;
                }
                Msg::List(Err(())) => {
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

    pub fn show(&mut self, ui: &mut egui::Ui, t: &Tokens, model: Option<&str>) -> Option<Action> {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        self.clip.want.store(true, Ordering::Relaxed);
        let mut action = None;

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

        let was_menu = self.menu_open.take();
        let rows: Vec<Listing> = self.rows.iter().take(MAX_ROWS).cloned().collect();
        let mut delete_ask = None;

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let side = ((ui.available_width() - COLUMN_W) / 2.0).max(24.0);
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
                        ui.add_space(32.0);
                        ui.label(text::section(text::RECENT));
                        ui.add_space(4.0);
                        self.list(
                            ui,
                            t,
                            &rows,
                            was_menu.as_deref(),
                            &mut action,
                            &mut delete_ask,
                        );
                        ui.add_space(32.0);
                    });
                });
            });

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

    fn list(
        &mut self,
        ui: &mut egui::Ui,
        t: &Tokens,
        rows: &[Listing],
        was_menu: Option<&str>,
        action: &mut Option<Action>,
        delete_ask: &mut Option<String>,
    ) {
        if rows.is_empty() {
            let (msg, color) = match self.state {
                ListState::Loading => (text::RECENT_LOADING, t.text2),
                ListState::Failed => (text::RECENT_FAILED, t.danger),
                ListState::Ready => (text::RECENT_EMPTY, t.text2),
            };
            ui.add_space(8.0);
            ui.label(RichText::new(msg).color(color));
            return;
        }
        for l in rows {
            let hovered_or_open = was_menu == Some(l.id.as_str());
            let (rect, resp) =
                ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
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
            let show_menu = resp.hovered() || hovered_or_open || resp.has_focus();
            if show_menu {
                ui.painter().rect_filled(rect, 6.0, t.hover);
            }
            self.paint_thumb(
                ui,
                t,
                l,
                egui::Rect::from_min_size(rect.min + vec2(4.0, 5.0), THUMB),
            );
            let text_x = rect.min.x + 4.0 + THUMB.x + 16.0;
            let max_w = (rect.right() - text_x - 48.0).max(40.0);
            let body = TextStyle::Button.resolve(ui.style());
            let small = TextStyle::Small.resolve(ui.style());
            let g = one_line(ui, &title, body, t.text, max_w);
            ui.painter()
                .galley(egui::pos2(text_x, rect.min.y + 12.0), g, t.text);
            let mut sub = Vec::new();
            if let Some(d) = l.duration_secs {
                sub.push(fmt_duration(d));
            }
            if let Some(s) = row_status(l) {
                sub.push(s.to_string());
            }
            if !sub.is_empty() {
                let g = one_line(ui, &sub.join(" · "), small, t.text2, max_w);
                ui.painter()
                    .galley(egui::pos2(text_x, rect.min.y + 34.0), g, t.text2);
            }
            // The menu sits above the row, so its clicks never open the video.
            let mut menu_is_open = false;
            if show_menu {
                let r = egui::Rect::from_min_size(
                    egui::pos2(rect.right() - 40.0, rect.center().y - 16.0),
                    vec2(32.0, 32.0),
                );
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
                let inner = child.menu_button(
                    RichText::new(egui_phosphor::regular::DOTS_THREE)
                        .family(egui::FontFamily::Name(super::theme::ICON_FAMILY.into()))
                        .size(20.0),
                    |ui| self.menu(ui, l, action, delete_ask),
                );
                menu_is_open = inner.inner.is_some();
                inner.response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text::MENU_MORE)
                });
            }
            if menu_is_open {
                self.menu_open = Some(l.id.clone());
            }
            if resp.clicked()
                && !menu_is_open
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
    }

    fn paint_thumb(&self, ui: &egui::Ui, t: &Tokens, l: &Listing, r: egui::Rect) {
        match self.thumbs.get(&l.id) {
            Some(Some(tex)) => {
                egui::Image::from_texture((tex.id(), tex.size_vec2()))
                    .corner_radius(4)
                    .paint_at(ui, r);
            }
            _ => {
                ui.painter().rect_filled(r, 4.0, t.surface);
            }
        }
        if let Some(f) = progress_fraction(l) {
            let line = egui::Rect::from_min_size(
                egui::pos2(r.left(), r.bottom() - 3.0),
                vec2(r.width() * f, 3.0),
            );
            ui.painter().rect_filled(line, 0.0, t.text);
        }
    }

    fn menu(
        &mut self,
        ui: &mut egui::Ui,
        l: &Listing,
        action: &mut Option<Action>,
        delete_ask: &mut Option<String>,
    ) {
        let prev = prev_lang(&self.cache, l);
        for item in menu_items(prev.is_some()) {
            if !ui.button(item.label()).clicked() {
                continue;
            }
            ui.close();
            let input = open_input(l);
            match item {
                MenuItem::RestorePrev => {
                    let ok = restored(&self.cache, &l.id, prev.as_deref());
                    match input.filter(|_| ok) {
                        Some(input) => {
                            *action = Some(Action::Open {
                                input,
                                start_secs: l.position_secs,
                                refresh: false,
                                refresh_whisper: false,
                            });
                        }
                        None => self.error = Some(text::ACTION_FAILED.to_string()),
                    }
                }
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
        }
    }

    #[test]
    fn restoring_an_unfinished_earlier_version_is_not_a_failure() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path().join("cache"));
        let srt = cache.srt_path("abcdefghijk", "tr");
        std::fs::create_dir_all(srt.parent().unwrap()).unwrap();
        std::fs::write(&srt, "1\n00:00:01,000 --> 00:00:02,000\nnew\n").unwrap();
        std::fs::write(srt.with_file_name("tr.prev.srt"), "old").unwrap();
        // The earlier version has no `.done`: restore says `Ok(false)`.
        assert!(!cache.restore("abcdefghijk", "tr").unwrap());
        std::fs::write(&srt, "x").unwrap();
        std::fs::write(srt.with_file_name("tr.prev.srt"), "y").unwrap();
        assert!(restored(&cache, "abcdefghijk", Some("tr")));
        // Nothing to restore, or nothing to restore from, is the failure.
        assert!(!restored(&cache, "abcdefghijk", None));
        assert!(!restored(&cache, "zzzzzzzzzzz", Some("tr")));
    }

    #[test]
    fn launcher_status_only_exceptions() {
        // The ordinary case says nothing.
        assert_eq!(
            row_status(&listing(&[("tr", true)], Some(("tr", "whisper")))),
            None
        );
        assert_eq!(row_status(&listing(&[("tr", true)], None)), None);
        // Exceptions speak.
        assert_eq!(
            row_status(&listing(&[("tr", false)], None)),
            Some(text::STATUS_PARTIAL)
        );
        assert_eq!(row_status(&listing(&[], None)), Some(text::STATUS_NONE));
        assert_eq!(
            row_status(&listing(&[("en", true), ("tr", true)], None)),
            Some(text::STATUS_MANY)
        );
        assert_eq!(
            row_status(&listing(&[("tr", true)], Some(("tr", "channel")))),
            Some(text::STATUS_CHANNEL)
        );
        // A partial second language outranks "many".
        assert_eq!(
            row_status(&listing(&[("en", true), ("tr", false)], None)),
            Some(text::STATUS_PARTIAL)
        );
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
