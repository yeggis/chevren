//! The launcher: link field, clipboard offer and the recent videos. The cache
//! listing, thumbnails (fetch + decode) and clipboard reads all happen on
//! their own threads; drawing only ever looks at finished results.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui;

use super::screens::library::Filter;
use super::session::JobView;
use super::text;
use super::ui::StatusKind;
use crate::cache::{Cache, JobState, Listing};
use crate::events::percent;
use crate::link;

/// The buttons on a library card's status row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardButton {
    Pause,
    Resume,
    Cancel,
}

impl CardButton {
    pub(super) fn label(self) -> &'static str {
        match self {
            CardButton::Pause => text::CARD_PAUSE,
            CardButton::Resume => text::CARD_RESUME,
            CardButton::Cancel => text::CARD_CANCEL,
        }
    }

    pub(super) fn icon(self) -> &'static str {
        use egui_phosphor::regular as ph;
        match self {
            CardButton::Pause => ph::PAUSE,
            CardButton::Resume => ph::PLAY,
            CardButton::Cancel => ph::X,
        }
    }
}

impl CardButton {
    /// What the button does, for its tooltip.
    pub(super) fn tip(self) -> &'static str {
        match self {
            CardButton::Pause => text::CARD_PAUSE_TIP,
            CardButton::Resume => text::CARD_RESUME_TIP,
            CardButton::Cancel => text::CARD_CANCEL_TIP,
        }
    }
}

/// A card's status line and the buttons beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardStatus {
    pub text: String,
    pub buttons: &'static [CardButton],
    /// Which 27 px chip draws the text.
    pub kind: StatusKind,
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
    pub(super) fn label(self) -> &'static str {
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

/// The status chip and buttons of a library card. A video with a job speaks
/// for the job; one without says what its cache holds (an unfinished
/// translation counts as paused: Sürdür queues it). `queue_pos` is the 1-based
/// place of a queued job among the queued ones.
pub fn card_status(l: &Listing, job: Option<&JobView>, queue_pos: Option<usize>) -> CardStatus {
    use CardButton::{Cancel, Pause, Resume};
    let (text, buttons, kind): (String, &'static [CardButton], StatusKind) = match job {
        Some(j) => match j.state {
            JobState::Running => (
                with_percent(text::CARD_RUNNING, j.percent),
                &[Pause, Cancel],
                StatusKind::Live,
            ),
            JobState::Queued => (
                queue_pos.map_or_else(|| text::CARD_QUEUED.to_string(), text::queued_at),
                &[Pause, Cancel],
                StatusKind::Neutral,
            ),
            JobState::Paused => (
                with_percent(text::CARD_PAUSED, j.percent),
                &[Resume, Cancel],
                StatusKind::Paused,
            ),
            JobState::Cancelled => (
                with_percent(text::CARD_CANCELLED, j.percent),
                &[Resume],
                StatusKind::Paused,
            ),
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
                (why, &[Resume], StatusKind::Failed)
            }
        },
        None if l.langs.is_empty() => (
            text::STATUS_NOT_TRANSLATED.to_string(),
            &[],
            StatusKind::Neutral,
        ),
        None => match l.langs.iter().find(|(_, complete)| !complete) {
            Some((lang, _)) => {
                let covered = l.covered_secs.get(lang).copied().unwrap_or(0);
                (
                    with_percent(text::CARD_PAUSED, percent(covered, l.duration_secs, false)),
                    &[Resume],
                    StatusKind::Paused,
                )
            }
            None => (text::lang_ready(&l.langs[0].0), &[], StatusKind::Ready),
        },
    };
    CardStatus {
        text,
        buttons,
        kind,
    }
}

/// Translated fraction of the thumbnail line, and whether it is still being
/// translated (the rest is then dashed).
pub(super) fn coverage(l: &Listing, job: Option<&JobView>) -> (f32, bool) {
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
pub(super) fn prev_lang(l: &Listing) -> Option<String> {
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
    Avatar(String, Option<egui::ColorImage>),
}

#[derive(PartialEq)]
pub(super) enum ListState {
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
            let avatar = decode_thumbnail(&cache.channel_avatar_path(&id));
            if avatar.is_some() && tx.send(Msg::Avatar(id.clone(), avatar)).is_err() {
                return;
            }
            ctx.request_repaint();
        }
    });
    req_tx
}

pub struct Launcher {
    pub(super) input: String,
    pub(super) rows: Vec<Listing>,
    pub(super) state: ListState,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    /// Which `reload` the list in `rows` may come from; older answers drop.
    generation: u64,
    pub(super) thumbs: HashMap<String, Option<egui::TextureHandle>>,
    /// Channel avatars, by video id (only the ones that exist).
    pub(super) avatars: HashMap<String, egui::TextureHandle>,
    /// Ids already handed to the thumbnail worker.
    requested: HashSet<String>,
    thumb_req: Sender<String>,
    /// Videos that had a job on the last frame: one that is gone finished.
    pub(super) job_ids: Vec<String>,
    clip: Arc<Clip>,
    pub(super) error: Option<String>,
    pub(super) confirm_delete: Option<String>,
    pub(super) cache: Cache,
    pub(super) want_focus: bool,
    pub(super) filter: Filter,
    pub(super) search: String,
    /// Narrow windows: the search field is folded into an icon until asked.
    pub(super) search_open: bool,
    /// The card whose `⋯` menu is open (its hover is off meanwhile).
    pub(super) menu_for: Option<String>,
    /// A click that closed a menu is not meant for the card under it.
    pub(super) swallow_click: bool,
    /// Focus the search field on its next frame.
    pub(super) want_search_focus: bool,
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
            avatars: HashMap::new(),
            requested: HashSet::new(),
            job_ids: Vec::new(),
            clip: spawn_clipboard(ctx),
            error: None,
            confirm_delete: None,
            cache,
            want_focus: true,
            filter: Filter::All,
            search: String::new(),
            search_open: false,
            menu_for: None,
            swallow_click: false,
            want_search_focus: false,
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
        avatars: HashMap<String, egui::TextureHandle>,
        state: ListState,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        // The receiver is dropped at once: thumbnail requests go nowhere.
        let (thumb_req, _) = mpsc::channel();
        Launcher {
            input: String::new(),
            requested: rows.iter().map(|l| l.id.clone()).collect(),
            rows,
            state,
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
            filter: Filter::All,
            search: String::new(),
            search_open: false,
            menu_for: None,
            swallow_click: false,
            want_search_focus: false,
            avatars,
        }
    }

    /// The thumbnail worker is asked for a card's picture once.
    pub(super) fn want_thumb(&mut self, id: &str) {
        if self.requested.insert(id.to_string()) {
            let _ = self.thumb_req.send(id.to_string());
        }
    }

    /// Tells the clipboard worker a frame was drawn (it only reads then).
    pub(super) fn clip_wanted(&self) {
        self.clip.want.store(true, Ordering::Relaxed);
    }

    /// The row with this video id.
    pub fn row(&self, id: &str) -> Option<&Listing> {
        self.rows.iter().find(|l| l.id == id)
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

    pub(super) fn poll(&mut self, ctx: &egui::Context) {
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
                Msg::Avatar(id, Some(img)) => {
                    let tex = ctx.load_texture(format!("avatar-{id}"), img, Default::default());
                    self.avatars.insert(id, tex);
                }
                Msg::Avatar(_, None) => {}
                Msg::Thumb(id, img) => {
                    let tex =
                        img.map(|i| ctx.load_texture(format!("thumb-{id}"), i, Default::default()));
                    self.thumbs.insert(id, tex);
                }
            }
        }
    }

    pub(super) fn clipboard_id(&self) -> Option<String> {
        self.clip
            .id
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The session's answer to a delete request.
    pub fn deleted(&mut self, ctx: &egui::Context, ok: bool) {
        if ok {
            self.reload(ctx);
        } else {
            self.error = Some(text::ACTION_FAILED.to_string());
        }
    }
}

fn decode_thumbnail(path: &Path) -> Option<egui::ColorImage> {
    let bytes = std::fs::read(path).ok()?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()))
}

/// Opens a channel link in the browser. Only YouTube https links pass; the
/// program is started directly (no shell) and never waited for on this thread.
pub(super) fn open_url(url: &str) -> std::io::Result<()> {
    if !crate::cache::is_youtube_https(url) {
        return Err(std::io::Error::other("not a YouTube https link"));
    }
    open_with_system(std::ffi::OsStr::new(url))
}

/// Shows a folder in the system file manager (never blocks; no shell).
pub(super) fn open_folder(dir: &Path) -> std::io::Result<()> {
    open_with_system(dir.as_os_str())
}

fn open_with_system(arg: &std::ffi::OsStr) -> std::io::Result<()> {
    let opener = if cfg!(target_os = "windows") {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut child = std::process::Command::new(opener)
        .arg(arg)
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
    use crate::gui::grid;
    use eframe::egui::Color32;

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
        let st = |j: JobView| card_status(&l, Some(&j), Some(3));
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
            ("3. sırada", &[Pause, Cancel][..])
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
        assert_eq!((c.text.as_str(), c.buttons), ("ağ yok", &[Resume][..]));
        assert!(
            st(jv(JobState::Failed, None, None))
                .text
                .contains(text::JOB_ERR_UNKNOWN)
        );
        // Complete: ready, nothing to press.
        let done = card_status(&listing(&[("tr", true)], None), None, None);
        assert_eq!(
            (done.text.as_str(), done.buttons),
            ("Türkçe hazır", &[][..])
        );
        // No translation at all.
        let none = card_status(&listing(&[], None), None, None);
        assert_eq!(
            (none.text.as_str(), none.buttons),
            (text::STATUS_NOT_TRANSLATED, &[][..])
        );
        // Unfinished and without a job: behaves as paused, with its percent.
        let mut part = listing(&[("tr", false)], None);
        part.duration_secs = Some(200);
        part.covered_secs.insert("tr".into(), 50);
        let c = card_status(&part, None, None);
        assert_eq!(
            (c.text.as_str(), c.buttons),
            ("Duraklatıldı · %25", &[Resume][..])
        );
        part.duration_secs = None;
        assert_eq!(card_status(&part, None, None).text, "Duraklatıldı");
    }

    /// Every status label, with a two-digit percent, fits the chip room a 256 px
    /// card leaves beside its icon buttons. (Cards of 240-255 px may cut the
    /// widest one; the chip then shows the full text in its tooltip.)
    #[test]
    fn status_labels_fit_the_smallest_card() {
        let ctx = egui::Context::default();
        super::super::theme::install(&ctx, &super::super::theme::Tokens::dark(), true);
        let mut checked = 0;
        let _ = ctx.run(Default::default(), |ctx| {
            let font = crate::gui::ui::medium(13.0);
            let l = listing(&[("tr", false)], None);
            let mut all: Vec<CardStatus> = Vec::new();
            for state in [
                JobState::Running,
                JobState::Queued,
                JobState::Paused,
                JobState::Cancelled,
            ] {
                all.push(card_status(&l, Some(&jv(state, Some(99), None)), Some(12)));
            }
            all.push(card_status(&listing(&[("tr", true)], None), None, None));
            all.push(card_status(&listing(&[], None), None, None));
            let mut part = listing(&[("tr", false)], None);
            part.duration_secs = Some(100);
            part.covered_secs.insert("tr".into(), 99);
            all.push(card_status(&part, None, None));
            for st in all {
                let room = grid::status_row(256.0, st.buttons.len()).0;
                let w = ctx.fonts(|f| {
                    f.layout_no_wrap(st.text.clone(), font.clone(), Color32::WHITE)
                        .size()
                        .x
                });
                // The chip adds 10 px padding at both ends and an icon (14 + 6).
                let chrome = if st.kind == StatusKind::Neutral {
                    20.0
                } else {
                    40.0
                };
                assert!(w + chrome <= room, "{:?}: {} > {room}", st.text, w + chrome);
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
                let c = card_status(&listing(langs, None), j.as_ref(), None);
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
