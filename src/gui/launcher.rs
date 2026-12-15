//! The launcher: link field, clipboard offer and the recent videos. The cache
//! listing, thumbnails (fetch + decode) and clipboard reads all happen on
//! their own threads; drawing only ever looks at finished results.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;

use super::screens::library::Filter;
use super::session::JobView;
use super::text;
use super::ui::StatusKind;
use crate::cache::{Cache, JobState, Listing};
use crate::events::percent;
use crate::link;
use crate::source::youtube::DetailsError;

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
            CardButton::Pause => text::tx().card_pause,
            CardButton::Resume => text::tx().card_resume,
            CardButton::Cancel => text::tx().card_cancel,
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
            CardButton::Pause => text::tx().card_pause_tip,
            CardButton::Resume => text::tx().card_resume_tip,
            CardButton::Cancel => text::tx().card_cancel_tip,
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
    Resume,
    Restart,
    BackgroundTranslate,
    Retranslate,
    RewriteWhisper,
    RestorePrev,
    Export,
    OpenFolder,
    OpenYouTube,
    OpenChannel,
    Delete,
}

impl MenuItem {
    /// The label; `Resume` names the place ("12:40'tan sürdür").
    pub(super) fn label(self, l: &Listing) -> String {
        match self {
            MenuItem::Resume => text::resume_from(l.position_secs),
            MenuItem::Restart => text::tx().menu_restart.into(),
            MenuItem::BackgroundTranslate => text::tx().menu_background.into(),
            MenuItem::Retranslate => text::tx().menu_retranslate.into(),
            MenuItem::RewriteWhisper => text::tx().menu_rewrite_whisper.into(),
            MenuItem::RestorePrev => text::tx().menu_restore_prev.into(),
            MenuItem::Export => text::tx().menu_export.into(),
            MenuItem::OpenFolder => text::tx().menu_open_folder.into(),
            MenuItem::OpenYouTube => text::tx().menu_youtube.into(),
            MenuItem::OpenChannel => text::tx().menu_channel.into(),
            MenuItem::Delete => text::tx().menu_delete.into(),
        }
    }

    /// The fixed name used in the tooltip (`Resume` has a dynamic label).
    pub(super) fn name(self) -> &'static str {
        match self {
            MenuItem::Resume => text::tx().card_resume,
            MenuItem::Restart => text::tx().menu_restart,
            MenuItem::BackgroundTranslate => text::tx().menu_background,
            MenuItem::Retranslate => text::tx().menu_retranslate,
            MenuItem::RewriteWhisper => text::tx().menu_rewrite_whisper,
            MenuItem::RestorePrev => text::tx().menu_restore_prev,
            MenuItem::Export => text::tx().menu_export,
            MenuItem::OpenFolder => text::tx().menu_open_folder,
            MenuItem::OpenYouTube => text::tx().menu_youtube,
            MenuItem::OpenChannel => text::tx().menu_channel,
            MenuItem::Delete => text::tx().menu_delete,
        }
    }

    /// What the entry does (its tooltip).
    pub(super) fn tip(self) -> &'static str {
        match self {
            MenuItem::Resume => text::tx().menu_resume_tip,
            MenuItem::Restart => text::tx().menu_restart_tip,
            MenuItem::BackgroundTranslate => text::tx().menu_background_tip,
            MenuItem::Retranslate => text::tx().menu_retranslate_tip,
            MenuItem::RewriteWhisper => text::tx().menu_rewrite_tip,
            MenuItem::RestorePrev => text::tx().menu_restore_tip,
            MenuItem::Export => text::tx().menu_export_tip,
            MenuItem::OpenFolder => text::tx().menu_open_folder_tip,
            MenuItem::OpenYouTube => text::tx().menu_youtube_tip,
            MenuItem::OpenChannel => text::tx().menu_channel_tip,
            MenuItem::Delete => text::tx().menu_delete_tip,
        }
    }

    /// Entries of different groups have a separator between them.
    pub(super) fn group(self) -> u8 {
        match self {
            MenuItem::Resume
            | MenuItem::Restart
            | MenuItem::BackgroundTranslate
            | MenuItem::Retranslate
            | MenuItem::RewriteWhisper
            | MenuItem::RestorePrev => 0,
            MenuItem::Export | MenuItem::OpenFolder => 1,
            MenuItem::OpenYouTube | MenuItem::OpenChannel => 2,
            MenuItem::Delete => 3,
        }
    }
}

/// Is every cached language complete (and is there one)?
fn all_complete(l: &Listing) -> bool {
    !l.langs.is_empty() && l.langs.iter().all(|(_, complete)| *complete)
}

/// The YouTube page of the row: the watch URL for a video id, the stored
/// source when it is an https YouTube link; never a local file.
pub fn youtube_url(l: &Listing) -> Option<String> {
    if link::is_video_id(&l.id) {
        return Some(link::watch_url(&l.id));
    }
    l.meta
        .as_ref()
        .map(|m| m.source.clone())
        .filter(|s| crate::cache::is_youtube_https(s))
}

/// The row's channel page, when it is an https YouTube link.
pub fn channel_link(l: &Listing) -> Option<String> {
    l.channel_url
        .clone()
        .filter(|u| crate::cache::is_youtube_https(u))
}

/// Which entries a row's menu offers, in the order they are drawn. Entries
/// that start the player need one (`can_play`) and something to open;
/// export needs a subtitle file; the links need to be known.
pub fn menu_items(l: &Listing, can_play: bool, target: &str) -> Vec<MenuItem> {
    let openable = open_input(l).is_some();
    let play = can_play && openable;
    let mut v = Vec::new();
    if play && l.position_secs > 0 {
        v.push(MenuItem::Resume);
    }
    if play {
        v.push(MenuItem::Restart);
    }
    if openable && !all_complete(l) {
        v.push(MenuItem::BackgroundTranslate);
    }
    // Without a player these queue the video again, with the same flags.
    if openable {
        v.extend([MenuItem::Retranslate, MenuItem::RewriteWhisper]);
    }
    if play && prev_lang(l).is_some() {
        v.push(MenuItem::RestorePrev);
    }
    if export_lang(l, target).is_some() {
        v.push(MenuItem::Export);
    }
    v.push(MenuItem::OpenFolder);
    if youtube_url(l).is_some() {
        v.push(MenuItem::OpenYouTube);
    }
    if channel_link(l).is_some() {
        v.push(MenuItem::OpenChannel);
    }
    v.push(MenuItem::Delete);
    v
}

/// The primary button of the link bar: playing is not possible everywhere.
pub fn primary_label(can_play: bool) -> &'static str {
    if can_play {
        text::tx().open
    } else {
        text::tx().translate_only
    }
}

/// Seconds out of `m:ss`, `h:mm:ss` or plain seconds; `None` for anything
/// else (empty, letters, minutes or seconds of 60 and over, over 100 hours).
pub fn parse_clock(s: &str) -> Option<u64> {
    const MAX: u64 = 100 * 3600 - 1;
    let num = |p: &str, max_digits: usize| -> Option<u64> {
        (!p.is_empty() && p.len() <= max_digits && p.bytes().all(|b| b.is_ascii_digit()))
            .then(|| p.parse().ok())
            .flatten()
    };
    let parts: Vec<&str> = s.trim().split(':').collect();
    let secs = match parts.as_slice() {
        [s] => num(s, 6)?,
        [m, s] => {
            let (m, s) = (num(m, 4)?, num(s, 2)?);
            (s < 60).then_some(m * 60 + s)?
        }
        [h, m, s] => {
            let (h, m, s) = (num(h, 2)?, num(m, 2)?, num(s, 2)?);
            (m < 60 && s < 60).then_some(h * 3600 + m * 60 + s)?
        }
        _ => return None,
    };
    (secs <= MAX).then_some(secs)
}

/// What a video's title becomes as a file name: characters no file system
/// likes (`/ \ : * ? " < > |`, control characters) turn into spaces, runs of
/// spaces collapse, dots and spaces at the ends go, at most 120 characters
/// (and 200 bytes). Never empty, never a Windows device name.
pub fn export_file_stem(title: &str) -> String {
    let spaced: String = title
        .chars()
        .map(|c| {
            if c.is_control() || "/\\:*?\"<>|".contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let mut stem = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    stem = stem.trim_matches(|c| c == '.' || c == ' ').to_string();
    let mut out = String::new();
    for c in stem.chars().take(120) {
        if out.len() + c.len_utf8() > 200 {
            break;
        }
        out.push(c);
    }
    let out = out.trim_matches(|c| c == '.' || c == ' ').to_string();
    if out.is_empty() {
        return "video".into();
    }
    let device = out.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|p| {
            device.len() == 4
                && device.starts_with(p)
                && device.as_bytes()[3].is_ascii_digit()
                && device.as_bytes()[3] != b'0'
        });
    if reserved { format!("{out}_") } else { out }
}

/// How often a job without a listing row triggers a re-read.
pub(super) const JOB_RELOAD_EVERY: Duration = Duration::from_secs(2);

/// Whether the list must be read again now: when the job set changed, or
/// when some job still has no row and the last read is old enough.
pub(super) fn needs_refresh(
    jobs_changed: bool,
    job_without_row: bool,
    last: Option<Instant>,
    now: Instant,
) -> bool {
    jobs_changed
        || (job_without_row && last.is_none_or(|l| now.duration_since(l) >= JOB_RELOAD_EVERY))
}

/// How many " (n)" names an export tries before giving up.
const EXPORT_TRIES: u32 = 999;

/// `<title>.<lang>.srt`, or `<title> (n).<lang>.srt` from the second try on.
fn export_name(title: &str, lang: &str, n: u32) -> String {
    let stem = export_file_stem(title);
    let lang: String = lang
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let lang = if lang.is_empty() { "x".into() } else { lang };
    if n <= 1 {
        format!("{stem}.{lang}.srt")
    } else {
        format!("{stem} ({n}).{lang}.srt")
    }
}

/// Turkish reason for a failed export write (the raw error stays in the
/// `CHEVREN_DEBUG` log).
pub fn export_io_error(e: &std::io::Error) -> String {
    use std::io::ErrorKind;
    if std::env::var_os("CHEVREN_DEBUG").is_some() {
        eprintln!("[chevren] export: {e}");
    }
    let why = match e.kind() {
        ErrorKind::PermissionDenied => text::tx().export_err_denied,
        ErrorKind::NotFound => text::tx().export_err_missing,
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => text::tx().export_err_full,
        _ => text::tx().action_failed,
    };
    text::export_failed(why)
}

/// Writes `srt` to a new file in the Downloads folder. The file is created
/// exclusively (`create_new`): an existing file, or a symlink, is never
/// written through; a taken name moves on to " (2)", " (3)"…
pub fn export_write(
    downloads: Option<PathBuf>,
    title: &str,
    lang: &str,
    srt: &[u8],
) -> Result<PathBuf, String> {
    use std::io::Write;
    let dir = downloads.ok_or_else(|| text::tx().export_no_downloads.to_string())?;
    for n in 1..=EXPORT_TRIES {
        let path = dir.join(export_name(title, lang, n));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                return match f.write_all(srt) {
                    Ok(()) => Ok(path),
                    Err(e) => {
                        drop(f);
                        let _ = std::fs::remove_file(&path);
                        Err(export_io_error(&e))
                    }
                };
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(export_io_error(&e)),
        }
    }
    Err(text::export_failed(text::tx().action_failed))
}

/// The Downloads folder, when the system has one that exists.
pub fn downloads_dir() -> Option<PathBuf> {
    directories::UserDirs::new()
        .and_then(|u| u.download_dir().map(Path::to_path_buf))
        .filter(|d| d.is_dir())
}

/// The language an export takes: the target language, when its file is cached.
pub fn export_lang(l: &Listing, target: &str) -> Option<String> {
    l.langs
        .iter()
        .find(|(lang, _)| lang == target)
        .map(|(lang, _)| lang.clone())
}

/// The delete dialog: which video, and which languages are ticked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteAsk {
    pub id: String,
    pub title: String,
    /// `(code, complete, ticked)`: all ticked at first.
    pub langs: Vec<(String, bool, bool)>,
}

/// The title a row is shown and exported under.
pub fn row_title(l: &Listing) -> String {
    l.meta
        .as_ref()
        .map(|m| m.title.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(text::tx().untitled)
        .to_string()
}

impl DeleteAsk {
    pub fn for_row(l: &Listing) -> DeleteAsk {
        DeleteAsk {
            id: l.id.clone(),
            title: row_title(l),
            langs: l
                .langs
                .iter()
                .map(|(lang, complete)| (lang.clone(), *complete, true))
                .collect(),
        }
    }

    /// The video's languages changed while the dialog was open (a background
    /// translation finished one): the list follows. A new language starts
    /// unticked, so a decision taken on the old list never reaches it; ticks
    /// already made stay, and a language that is gone drops out.
    pub fn sync(&mut self, l: &Listing) {
        let old = std::mem::take(&mut self.langs);
        self.langs = l
            .langs
            .iter()
            .map(|(lang, complete)| {
                let on = old
                    .iter()
                    .find(|(c, _, _)| c == lang)
                    .is_some_and(|(_, _, on)| *on);
                (lang.clone(), *complete, on)
            })
            .collect();
    }

    /// What confirming does: the whole video when nothing is cached or every
    /// language is ticked, else just the ticked languages; `None` when
    /// nothing is ticked.
    pub fn outcome(&self) -> Option<DeleteWhat> {
        if self.langs.iter().all(|(_, _, on)| *on) {
            return Some(DeleteWhat::Video);
        }
        let ticked: Vec<String> = self
            .langs
            .iter()
            .filter(|(_, _, on)| *on)
            .map(|(l, _, _)| l.clone())
            .collect();
        (!ticked.is_empty()).then_some(DeleteWhat::Langs(ticked))
    }
}

/// The outcome of a confirmed delete dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteWhat {
    Video,
    Langs(Vec<String>),
}

/// A line shown at the bottom of the library for a few seconds, with an
/// optional "Klasörü aç" button.
pub(super) struct Notice {
    pub text: String,
    pub folder: Option<PathBuf>,
    /// Frame time of the first draw; the notice ends a few seconds later.
    pub shown_at: Option<f64>,
}

fn with_percent(label: &str, pct: Option<u8>) -> String {
    match pct {
        Some(n) => format!("{label} · {}", text::percent(n)),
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
                with_percent(text::tx().card_running, j.percent),
                &[Pause, Cancel],
                StatusKind::Live,
            ),
            JobState::Queued => (
                queue_pos.map_or_else(|| text::tx().card_queued.to_string(), text::queued_at),
                &[Pause, Cancel],
                StatusKind::Neutral,
            ),
            JobState::Paused => (
                with_percent(text::tx().card_paused, j.percent),
                &[Resume, Cancel],
                StatusKind::Paused,
            ),
            JobState::Cancelled => (
                with_percent(text::tx().card_cancelled, j.percent),
                &[Resume],
                StatusKind::Paused,
            ),
            JobState::Failed => {
                let why = j.error.as_deref().map(str::trim).filter(|e| !e.is_empty());
                let why: String = why
                    .unwrap_or(text::tx().job_err_unknown)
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
            text::tx().status_not_translated.to_string(),
            &[],
            StatusKind::Neutral,
        ),
        None => match l.langs.iter().find(|(_, complete)| !complete) {
            Some((lang, _)) => {
                let covered = l.covered_secs.get(lang).copied().unwrap_or(0);
                (
                    with_percent(
                        text::tx().card_paused,
                        percent(covered, l.duration_secs, false),
                    ),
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
    /// An older entry got its channel and length: read the list again.
    Backfilled,
    /// An export finished: the file written, or why not.
    Exported(Result<PathBuf, String>),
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

/// One thing the picture worker does for a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Work {
    /// Fetch (when missing) and decode the thumbnail.
    Thumb(String),
    /// Read the channel and length of an older entry from YouTube.
    Backfill(String),
    /// Fetch (when missing, or copy a known one) and decode the channel photo.
    Avatar(String),
}

impl Work {
    /// Smaller goes first: every thumbnail, then backfills, then channel photos.
    fn rank(&self) -> u8 {
        match self {
            Work::Thumb(_) => 0,
            Work::Backfill(_) => 1,
            Work::Avatar(_) => 2,
        }
    }
}

/// The worker's pending work in the order it runs it (stable within a kind).
pub(super) fn order_work(mut pending: Vec<Work>) -> Vec<Work> {
    pending.sort_by_key(Work::rank);
    pending
}

/// A YouTube video whose card still lacks the channel or the length. A local
/// file never has either to look up.
pub fn backfill_needed(row: &Listing) -> bool {
    link::is_video_id(&row.id) && (row.channel_name.is_none() || row.duration_secs.is_none())
}

/// A card that names a channel link but has no photo texture yet.
pub(super) fn avatar_wanted(row: &Listing, has_texture: bool) -> bool {
    link::is_video_id(&row.id) && row.channel_url.is_some() && !has_texture
}

/// How many backfills in a row may fail before the rest of the session stops
/// asking (the network is most likely down).
const BACKFILL_MAX_FAILS: u32 = 2;

fn backfill_allowed(consecutive_fails: u32) -> bool {
    consecutive_fails < BACKFILL_MAX_FAILS
}

/// How a channel photo is obtained.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum AvatarPlan {
    /// The same channel's photo is already on disk: copy it.
    Copy(PathBuf),
    Fetch,
}

/// A second video of a channel whose photo this session already has copies it
/// instead of asking YouTube again.
pub(super) fn avatar_plan(known: &HashMap<String, PathBuf>, channel: &str) -> AvatarPlan {
    match known.get(channel) {
        Some(p) => AvatarPlan::Copy(p.clone()),
        None => AvatarPlan::Fetch,
    }
}

/// Copies a known channel photo into the video's folder (never creating it:
/// a folder without `meta.json` counts as deleted).
fn copy_avatar(cache: &Cache, id: &str, src: &Path, dest: &Path) -> std::io::Result<()> {
    if cache.read_meta(id).is_none() {
        return Err(std::io::Error::from(std::io::ErrorKind::NotFound));
    }
    let tmp = dest.with_extension("jpg.tmp");
    std::fs::copy(src, &tmp)?;
    std::fs::rename(&tmp, dest).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// The video's channel id, from the `/channel/<id>` link in its meta.
fn channel_of(cache: &Cache, id: &str) -> Option<String> {
    cache
        .read_meta(id)
        .and_then(|m| m.channel_url)
        .and_then(|u| crate::cache::channel_id_from_url(&u).map(str::to_string))
}

/// The video's channel photo: copied when this session already has that
/// channel's, else fetched. Once per video, only when the meta names a
/// `/channel/<id>` link and the file is missing; a failed fetch is not retried
/// until the program restarts.
fn fetch_avatar_once(
    rt: &tokio::runtime::Runtime,
    cache: &Cache,
    id: &str,
    known: &mut HashMap<String, PathBuf>,
) {
    let dest = cache.channel_avatar_path(id);
    if !link::is_video_id(id) {
        return;
    }
    let Some(channel) = channel_of(cache, id) else {
        return;
    };
    if dest.is_file() {
        known.entry(channel).or_insert(dest);
        return;
    }
    if let AvatarPlan::Copy(src) = avatar_plan(known, &channel)
        && copy_avatar(cache, id, &src, &dest).is_ok()
    {
        let _ = cache.set_channel_avatar(id);
        return;
    }
    if failed_avatars().contains(&channel) {
        return;
    }
    match rt.block_on(crate::cache::fetch_channel_avatar(&channel, &dest)) {
        Ok(()) if dest.is_file() => {
            let _ = cache.set_channel_avatar(id);
            known.insert(channel, dest);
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

/// How one backfill went, for the "stop asking" counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Backfill {
    /// Written: the list must be read again.
    Done,
    /// This video alone failed (unavailable, deleted meanwhile, disk error).
    Video,
    /// The connection failed or timed out.
    Network,
}

/// The consecutive-network-failure count after an outcome: only the network
/// counts, a success resets it, a bad video leaves it as it was.
pub(super) fn next_backfill_fails(fails: u32, outcome: Backfill) -> u32 {
    match outcome {
        Backfill::Done => 0,
        Backfill::Video => fails,
        Backfill::Network => fails + 1,
    }
}

/// Reads the missing channel and length of one entry and writes only what is
/// still empty (nothing at all when the video was deleted meanwhile).
fn backfill_once(rt: &tokio::runtime::Runtime, cache: &Cache, id: &str) -> Backfill {
    let debug = |what: &dyn std::fmt::Display| {
        if std::env::var_os("CHEVREN_DEBUG").is_some() {
            eprintln!("[chevren] backfill: {what}");
        }
    };
    match rt.block_on(crate::source::youtube::video_details(id)) {
        Ok(d) => match cache.backfill_details(
            id,
            d.channel_name.as_deref(),
            d.channel_url.as_deref(),
            d.duration_secs,
        ) {
            Ok(()) => Backfill::Done,
            Err(e) => {
                debug(&e);
                Backfill::Video
            }
        },
        Err(DetailsError::Unavailable(e)) => {
            debug(&e);
            Backfill::Video
        }
        Err(DetailsError::Network(e)) => {
            debug(&e);
            Backfill::Network
        }
    }
}

/// Lets the UI stop the picture worker before the personal data is wiped:
/// once halted, it starts nothing new, and `idle` says when the piece it was
/// doing has ended (nothing of it may land in a folder being removed).
#[derive(Default)]
pub struct Quiet {
    halt: AtomicBool,
    busy: AtomicBool,
}

impl Quiet {
    /// The worker asks before each piece of work; `false` means skip it.
    fn begin(&self) -> bool {
        self.busy.store(true, Ordering::SeqCst);
        if self.halt.load(Ordering::SeqCst) {
            self.busy.store(false, Ordering::SeqCst);
            return false;
        }
        true
    }

    fn end(&self) {
        self.busy.store(false, Ordering::SeqCst);
    }

    pub fn halt(&self) {
        self.halt.store(true, Ordering::SeqCst);
    }

    pub fn resume(&self) {
        self.halt.store(false, Ordering::SeqCst);
    }

    pub fn idle(&self) -> bool {
        !self.busy.load(Ordering::SeqCst)
    }
}

/// The picture worker: thumbnails first, then backfills, then channel photos,
/// one at a time off the UI thread. Ends when the launcher drops its sender.
fn spawn_worker(
    ctx: &egui::Context,
    cache: Cache,
    tx: Sender<Msg>,
    quiet: Arc<Quiet>,
) -> Sender<Work> {
    let (req_tx, req_rx) = mpsc::channel::<Work>();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok();
        let mut pending: Vec<Work> = Vec::new();
        let mut known_avatars: HashMap<String, PathBuf> = HashMap::new();
        let mut backfill_fails = 0u32;
        loop {
            if pending.is_empty() {
                match req_rx.recv() {
                    Ok(w) => pending.push(w),
                    Err(_) => return,
                }
            }
            for w in req_rx.try_iter() {
                if !pending.contains(&w) {
                    pending.push(w);
                }
            }
            let mut ordered = order_work(std::mem::take(&mut pending));
            let work = ordered.remove(0);
            pending = ordered;
            if !quiet.begin() {
                pending.clear();
                continue;
            }
            let ended = QuietEnd(&quiet);
            match work {
                Work::Thumb(id) => {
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
                }
                Work::Backfill(id) => {
                    let Some(rt) = &rt else { continue };
                    if !backfill_allowed(backfill_fails) {
                        continue;
                    }
                    let outcome = backfill_once(rt, &cache, &id);
                    backfill_fails = next_backfill_fails(backfill_fails, outcome);
                    if outcome == Backfill::Done {
                        if tx.send(Msg::Backfilled).is_err() {
                            return;
                        }
                        ctx.request_repaint();
                    }
                }
                Work::Avatar(id) => {
                    if let Some(rt) = &rt {
                        fetch_avatar_once(rt, &cache, &id, &mut known_avatars);
                    }
                    let avatar = decode_thumbnail(&cache.channel_avatar_path(&id));
                    if avatar.is_some() && tx.send(Msg::Avatar(id, avatar)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            }
            drop(ended);
        }
    });
    req_tx
}

/// Marks the end of a piece of work however the loop body is left.
struct QuietEnd<'a>(&'a Quiet);

impl Drop for QuietEnd<'_> {
    fn drop(&mut self) {
        self.0.end();
    }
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
    /// Ids already handed to the worker for a backfill (once per session).
    backfill_asked: HashSet<String>,
    /// Ids already handed to the worker for a channel photo (once per session).
    avatar_asked: HashSet<String>,
    thumb_req: Sender<Work>,
    /// Stops the picture worker before the personal data is wiped.
    pub(super) quiet: Arc<Quiet>,
    /// Videos that had a job on the last frame: one that is gone finished.
    pub(super) job_ids: Vec<String>,
    /// When the list was last read again (throttles the job-driven reads).
    last_reload: Option<Instant>,
    clip: Arc<Clip>,
    pub(super) error: Option<String>,
    pub(super) confirm_delete: Option<DeleteAsk>,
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
    /// The İzle ⌄ menu is open.
    pub(super) watch_open: bool,
    /// The direction chosen in that menu for the next video (`None`: default).
    pub(super) watch_dir: Option<(String, String)>,
    /// The "Şuradan başla" field.
    pub(super) start_text: String,
    pub(super) notice: Option<Notice>,
}

impl Launcher {
    pub fn new(ctx: &egui::Context, cache: Cache) -> Self {
        let (tx, rx) = mpsc::channel();
        let quiet = Arc::new(Quiet::default());
        let mut l = Launcher {
            input: String::new(),
            rows: Vec::new(),
            state: ListState::Loading,
            thumb_req: spawn_worker(ctx, cache.clone(), tx.clone(), quiet.clone()),
            quiet,
            tx,
            rx,
            generation: 0,
            thumbs: HashMap::new(),
            avatars: HashMap::new(),
            requested: HashSet::new(),
            backfill_asked: HashSet::new(),
            avatar_asked: HashSet::new(),
            job_ids: Vec::new(),
            last_reload: None,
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
            watch_open: false,
            watch_dir: None,
            start_text: String::new(),
            notice: None,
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
            backfill_asked: rows.iter().map(|l| l.id.clone()).collect(),
            avatar_asked: rows.iter().map(|l| l.id.clone()).collect(),
            rows,
            state,
            tx,
            rx,
            generation: 0,
            thumbs,
            thumb_req,
            quiet: Arc::new(Quiet::default()),
            job_ids: Vec::new(),
            last_reload: None,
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
            watch_open: false,
            watch_dir: None,
            start_text: String::new(),
            notice: None,
            avatars,
        }
    }

    /// Marks these jobs as already seen, so a snapshot's fake rows are not
    /// replaced by a reload of the (empty) cache (headless snapshots only).
    #[cfg(all(test, feature = "ui-snapshots"))]
    pub(super) fn seen_jobs_for_snapshot(&mut self, jobs: &[JobView]) {
        self.job_ids = jobs.iter().map(|j| j.video_id.clone()).collect();
        self.last_reload = Some(Instant::now());
    }

    /// Pretends the clipboard holds this video (headless snapshots only).
    #[cfg(all(test, feature = "ui-snapshots"))]
    pub(super) fn set_clipboard_for_snapshot(&self, id: &str) {
        *self.clip.id.lock().unwrap_or_else(|e| e.into_inner()) = Some(id.to_string());
    }

    /// The thumbnail worker is asked for a card's picture once.
    pub(super) fn want_thumb(&mut self, id: &str) {
        if self.requested.insert(id.to_string()) {
            let _ = self.thumb_req.send(Work::Thumb(id.to_string()));
        }
    }

    /// The channel photo is asked for once the *listing* knows the channel
    /// (so a video watched or backfilled after its first card still gets one),
    /// once per video and session. Already on disk: only decoded.
    pub(super) fn want_avatar(&mut self, row: &Listing) {
        if avatar_wanted(row, self.avatars.contains_key(&row.id))
            && !self.avatar_asked.contains(&row.id)
        {
            self.avatar_asked.insert(row.id.clone());
            let _ = self.thumb_req.send(Work::Avatar(row.id.clone()));
        }
    }

    /// An older YouTube entry without channel or length is asked about once
    /// per session; only cards on screen get here, so only while the library
    /// is open.
    pub(super) fn want_backfill(&mut self, row: &Listing) {
        if backfill_needed(row) && !self.backfill_asked.contains(&row.id) {
            self.backfill_asked.insert(row.id.clone());
            let _ = self.thumb_req.send(Work::Backfill(row.id.clone()));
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
        self.last_reload = Some(Instant::now());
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

    /// Keeps the list in step with the job queue: a job that left it (done or
    /// deleted) changed its card, a job that just joined is read at once, and
    /// a job without a row yet (its info arrives when the run starts) is
    /// looked for again every [`JOB_RELOAD_EVERY`].
    pub(super) fn follow_jobs(
        &mut self,
        ctx: &egui::Context,
        jobs: &[crate::gui::session::JobView],
    ) {
        let ids: Vec<String> = jobs.iter().map(|j| j.video_id.clone()).collect();
        let changed = self.job_ids.iter().any(|id| !ids.contains(id))
            || ids.iter().any(|id| !self.job_ids.contains(id));
        let unlisted = ids.iter().any(|id| self.row(id).is_none());
        if needs_refresh(changed, unlisted, self.last_reload, Instant::now()) {
            self.reload(ctx);
        }
        if unlisted {
            ctx.request_repaint_after(JOB_RELOAD_EVERY);
        }
        self.job_ids = ids;
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context) {
        let msgs: Vec<Msg> = self.rx.try_iter().collect();
        let mut backfilled = false;
        for m in msgs {
            match m {
                Msg::Backfilled => backfilled = true,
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
                Msg::Exported(Ok(path)) => {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    self.notice = Some(Notice {
                        text: text::export_saved(&name),
                        folder: path.parent().map(Path::to_path_buf),
                        shown_at: None,
                    });
                }
                Msg::Exported(Err(why)) => {
                    self.notice = Some(Notice {
                        text: why,
                        folder: None,
                        shown_at: None,
                    });
                }
                Msg::Thumb(id, img) => {
                    let tex =
                        img.map(|i| ctx.load_texture(format!("thumb-{id}"), i, Default::default()));
                    self.thumbs.insert(id, tex);
                }
            }
        }
        if backfilled {
            self.reload(ctx);
        }
    }

    pub(super) fn clipboard_id(&self) -> Option<String> {
        self.clip
            .id
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Shows a line from the session (a translate-only request that named no
    /// video, …) as a short note.
    pub fn notify(&mut self, message: String) {
        self.notice = Some(Notice {
            text: message,
            folder: None,
            shown_at: None,
        });
    }

    /// Saves a video's subtitles to the Downloads folder, off the UI thread;
    /// the answer comes back as a note (`Kaydedildi · …` or the reason).
    pub(super) fn export(&self, ctx: &egui::Context, id: &str, lang: &str, title: &str) {
        let (tx, ctx, cache) = (self.tx.clone(), ctx.clone(), self.cache.clone());
        let (id, lang, title) = (id.to_string(), lang.to_string(), title.to_string());
        std::thread::spawn(move || {
            let res = std::fs::read(cache.srt_path(&id, &lang))
                .map_err(|e| export_io_error(&e))
                .and_then(|srt| export_write(downloads_dir(), &title, &lang, &srt));
            if tx.send(Msg::Exported(res)).is_ok() {
                ctx.request_repaint();
            }
        });
    }

    /// The session's answer to a delete request.
    pub fn deleted(&mut self, ctx: &egui::Context, ok: bool) {
        if ok {
            self.reload(ctx);
        } else {
            self.error = Some(text::tx().action_failed.to_string());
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

/// Opens the Google AI Studio key page (a fixed address, no input).
pub(super) fn open_key_page() -> std::io::Result<()> {
    open_with_system(std::ffi::OsStr::new("https://aistudio.google.com/apikey"))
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
                .contains(text::tx().job_err_unknown)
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
            (text::tx().status_not_translated, &[][..])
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

    fn watched_row() -> Listing {
        let mut l = listing(&[("tr", false)], None);
        l.position_secs = 760;
        l
    }

    #[test]
    fn menu_hides_only_play_items_without_player() {
        let mut l = watched_row();
        l.prev_langs = vec!["tr".into()];
        let m = menu_items(&l, false, "tr");
        for gone in [MenuItem::Resume, MenuItem::Restart, MenuItem::RestorePrev] {
            assert!(!m.contains(&gone), "{gone:?}");
        }
        // Redoing a translation only queues it: no player needed.
        assert!(m.contains(&MenuItem::Retranslate));
        assert!(m.contains(&MenuItem::RewriteWhisper));
        assert!(m.contains(&MenuItem::BackgroundTranslate));
        assert!(m.contains(&MenuItem::Delete));
        assert!(menu_items(&l, true, "tr").contains(&MenuItem::Resume));
    }

    #[test]
    fn menu_order_and_conditions() {
        use MenuItem::*;
        // Watched, unfinished, with an earlier version, channel known.
        let mut l = watched_row();
        l.prev_langs = vec!["tr".into()];
        l.channel_url = Some("https://www.youtube.com/channel/UCabc".into());
        assert_eq!(
            menu_items(&l, true, "tr"),
            [
                Resume,
                Restart,
                BackgroundTranslate,
                Retranslate,
                RewriteWhisper,
                RestorePrev,
                Export,
                OpenFolder,
                OpenYouTube,
                OpenChannel,
                Delete
            ]
        );
        // Finished, never played: no resume, nothing to translate in the
        // background, no earlier version.
        let done = listing(&[("tr", true)], None);
        assert_eq!(
            menu_items(&done, true, "tr"),
            [
                Restart,
                Retranslate,
                RewriteWhisper,
                Export,
                OpenFolder,
                OpenYouTube,
                Delete
            ]
        );
        // Nothing cached: no export.
        assert!(!menu_items(&listing(&[], None), true, "tr").contains(&Export));
    }

    #[test]
    fn menu_offers_channel_and_youtube_only_when_known() {
        // A local file: no YouTube page, no channel.
        let mut local = listing(&[("tr", true)], None);
        local.id = "local-1234".into();
        local.meta.as_mut().unwrap().source = "/tmp/a.mp4".into();
        let m = menu_items(&local, true, "tr");
        assert!(!m.contains(&MenuItem::OpenYouTube));
        assert!(!m.contains(&MenuItem::OpenChannel));
        // A YouTube video with a channel: both.
        let mut yt = listing(&[("tr", true)], None);
        yt.channel_url = Some("https://www.youtube.com/channel/UCabc".into());
        let m = menu_items(&yt, true, "tr");
        assert!(m.contains(&MenuItem::OpenYouTube) && m.contains(&MenuItem::OpenChannel));
        // A channel link that is not https YouTube is not offered.
        yt.channel_url = Some("http://evil.example/channel/x".into());
        assert!(!menu_items(&yt, true, "tr").contains(&MenuItem::OpenChannel));
        // A local row whose stored source is a YouTube link still opens it.
        local.meta.as_mut().unwrap().source = "https://www.youtube.com/watch?v=abc".into();
        assert!(menu_items(&local, true, "tr").contains(&MenuItem::OpenYouTube));
    }

    #[test]
    fn export_write_names_and_reports() {
        let tmp = std::env::temp_dir().join(format!("chevren-export-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        // No Downloads folder is an error, never the home directory.
        assert_eq!(
            export_write(None, "t", "tr", b"x"),
            Err(text::tx().export_no_downloads.to_string())
        );
        let p = export_write(Some(tmp.clone()), "a/b:c", "tr", b"x").unwrap();
        assert_eq!(p.file_name().unwrap(), "a b c.tr.srt");
        // A taken name gets " (2)", then " (3)".
        let p2 = export_write(Some(tmp.clone()), "a/b:c", "tr", b"x").unwrap();
        assert_eq!(p2.file_name().unwrap(), "a b c (2).tr.srt");
        let p3 = export_write(Some(tmp.clone()), "a/b:c", "tr", b"x").unwrap();
        assert_eq!(p3.file_name().unwrap(), "a b c (3).tr.srt");
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn export_stays_inside_downloads() {
        let dir = std::env::temp_dir().join(format!("chevren-dl-inside-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for title in [
            "../../x",
            "..",
            "/etc/passwd",
            "..\\..\\win",
            "a\0b",
            "C:\\Windows\\x",
            "",
            "   ",
        ] {
            let p = export_write(Some(dir.clone()), title, "tr", b"x").unwrap();
            assert_eq!(p.parent(), Some(dir.as_path()), "{title:?}");
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            assert!(
                !name.contains(['/', '\\']) && !name.starts_with('.'),
                "{name}"
            );
        }
        // The language code cannot climb out either.
        let p = export_write(Some(dir.clone()), "t", "../x", b"x").unwrap();
        assert_eq!(p.parent(), Some(dir.as_path()));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn export_error_not_wrapped_twice() {
        let why = export_io_error(&std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        assert_eq!(why.matches(text::export_failed("").trim_end()).count(), 1);
        // The note on screen is that text, not wrapped again.
        let ctx = egui::Context::default();
        let tmp = tempfile::tempdir().unwrap();
        let mut l = Launcher::new(&ctx, Cache::new(tmp.path().join("chevren").join("cache")));
        l.tx.send(Msg::Exported(Err(why.clone()))).unwrap();
        l.poll(&ctx);
        assert_eq!(l.notice.as_ref().map(|n| n.text.clone()), Some(why));
    }

    #[test]
    fn refresh_follows_jobs_without_a_row() {
        let t0 = Instant::now();
        let later = t0 + JOB_RELOAD_EVERY;
        // Nothing to follow: no read.
        assert!(!needs_refresh(false, false, None, t0));
        // The job set changed: read at once, throttle or not.
        assert!(needs_refresh(true, false, Some(t0), t0));
        // A job without a row: read when the last read is old enough.
        assert!(needs_refresh(false, true, None, t0));
        assert!(!needs_refresh(
            false,
            true,
            Some(t0),
            t0 + Duration::from_millis(500)
        ));
        assert!(needs_refresh(false, true, Some(t0), later));
    }

    #[test]
    fn export_takes_the_target_language() {
        let both = listing(&[("en", true), ("tr", true)], None);
        assert_eq!(export_lang(&both, "tr").as_deref(), Some("tr"));
        assert_eq!(export_lang(&both, "en").as_deref(), Some("en"));
        let only_en = listing(&[("en", true)], None);
        assert_eq!(export_lang(&only_en, "tr"), None);
        assert!(!menu_items(&only_en, true, "tr").contains(&MenuItem::Export));
        assert!(menu_items(&both, true, "tr").contains(&MenuItem::Export));
    }

    #[test]
    fn export_write_never_overwrites_or_follows_links() {
        let tmp = std::env::temp_dir().join(format!("chevren-export-w-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("a.tr.srt"), b"mine").unwrap();
        let p = export_write(Some(tmp.clone()), "a", "tr", b"new").unwrap();
        assert_eq!(p.file_name().unwrap(), "a (2).tr.srt");
        assert_eq!(std::fs::read(tmp.join("a.tr.srt")).unwrap(), b"mine");
        assert_eq!(std::fs::read(&p).unwrap(), b"new");
        assert_eq!(
            export_write(None, "a", "tr", b""),
            Err(text::tx().export_no_downloads.to_string())
        );
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// A dangling symlink under the chosen name is skipped, not written through.
    #[cfg(unix)]
    #[test]
    fn export_write_skips_a_dangling_symlink() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("elsewhere");
        std::os::unix::fs::symlink(&target, tmp.path().join("b.tr.srt")).unwrap();
        let p = export_write(Some(tmp.path().to_path_buf()), "b", "tr", b"x").unwrap();
        assert_eq!(p.file_name().unwrap(), "b (2).tr.srt");
        assert!(!target.exists());
    }

    #[test]
    fn export_errors_are_turkish() {
        use std::io::{Error, ErrorKind};
        let denied = export_io_error(&Error::from(ErrorKind::PermissionDenied));
        assert_eq!(denied, text::export_failed(text::tx().export_err_denied));
        let other = export_io_error(&Error::other("No space left on device (os error 28)"));
        assert_eq!(other, text::export_failed(text::tx().action_failed));
        assert!(!other.contains("os error"));
    }

    #[test]
    fn export_file_stem_is_safe_and_short() {
        assert_eq!(export_file_stem("a/b:c"), "a b c");
        assert_eq!(export_file_stem("  many   spaces  "), "many spaces");
        assert_eq!(export_file_stem("q?\"x\"<y>|z*"), "q x y z");
        assert_eq!(export_file_stem("tab\there\nnl"), "tab here nl");
        assert_eq!(export_file_stem(""), "video");
        assert_eq!(export_file_stem("..."), "video");
        assert_eq!(export_file_stem("CON"), "CON_");
        assert_eq!(export_file_stem("com1"), "com1_");
        assert_eq!(export_file_stem("com0"), "com0");
        let long = "ş".repeat(300);
        let s = export_file_stem(&long);
        assert!(s.chars().count() <= 120 && s.len() <= 200);
        // The name with its suffix fits a 255-byte file name.
        assert!(s.len() + ".tr.srt".len() + " (999)".len() <= 255);
    }

    #[test]
    fn primary_label_on_windows_is_cevir() {
        assert_eq!(primary_label(false), "Çevir");
        assert_eq!(primary_label(true), "İzle");
    }

    #[test]
    fn clock_field_parses_minutes_and_seconds() {
        assert_eq!(parse_clock("12:40"), Some(760));
        assert_eq!(parse_clock("0:00"), Some(0));
        assert_eq!(parse_clock(" 1:02:03 "), Some(3723));
        assert_eq!(parse_clock("90"), Some(90));
        assert_eq!(parse_clock("75:00"), Some(4500));
        for bad in [
            "", " ", "a", "1:60", "1:2:3:4", "1:-5", "1:", ":30", "1:2:70", "-1", "1.5",
        ] {
            assert_eq!(parse_clock(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn delete_outcome_follows_the_ticks() {
        let l = listing(&[("en", true), ("tr", true)], None);
        let mut ask = DeleteAsk::for_row(&l);
        assert_eq!(ask.outcome(), Some(DeleteWhat::Video));
        ask.langs[0].2 = false;
        assert_eq!(ask.outcome(), Some(DeleteWhat::Langs(vec!["tr".into()])));
        ask.langs[1].2 = false;
        assert_eq!(ask.outcome(), None);
        // Nothing cached: the video record goes.
        assert_eq!(
            DeleteAsk::for_row(&listing(&[], None)).outcome(),
            Some(DeleteWhat::Video)
        );
    }

    #[test]
    fn delete_ask_follows_new_languages() {
        let mut ask = DeleteAsk::for_row(&listing(&[("en", true)], None));
        // Everything on the old list is ticked: that would be the whole video.
        assert_eq!(ask.outcome(), Some(DeleteWhat::Video));
        // A translation finishes while the dialog is open.
        ask.sync(&listing(&[("en", true), ("tr", true)], None));
        assert_eq!(ask.langs.len(), 2);
        assert_eq!(ask.outcome(), Some(DeleteWhat::Langs(vec!["en".into()])));
        // The user ticks it too: now it is everything.
        ask.langs[1].2 = true;
        assert_eq!(ask.outcome(), Some(DeleteWhat::Video));
        // A language that went away drops out; ticks stay; completeness updates.
        ask.langs[0].2 = false;
        ask.sync(&listing(&[("tr", false)], None));
        assert_eq!(ask.langs, vec![("tr".to_string(), false, true)]);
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

    fn yt_row(id: &str) -> Listing {
        let mut r = listing(&[], None);
        r.id = id.into();
        r
    }

    #[test]
    fn backfill_only_for_youtube_rows_missing_fields() {
        let mut r = yt_row("dQw4w9WgXcQ");
        r.channel_name = None;
        r.duration_secs = Some(10);
        assert!(backfill_needed(&r));
        r.channel_name = Some("K".into());
        assert!(!backfill_needed(&r));
        r.duration_secs = None;
        assert!(backfill_needed(&r));
        let mut local = yt_row("local-3f2a9c1d5b7e8a40");
        local.channel_name = None;
        assert!(!backfill_needed(&local));
        let mut legacy = yt_row("local-C--videos-x.mp4");
        legacy.channel_name = None;
        assert!(!backfill_needed(&legacy));
    }

    #[test]
    fn thumbnails_before_backfill_before_avatars() {
        let w = |k: &str, id: &str| match k {
            "t" => Work::Thumb(id.into()),
            "b" => Work::Backfill(id.into()),
            _ => Work::Avatar(id.into()),
        };
        let ordered = order_work(vec![w("a", "a"), w("t", "b"), w("b", "c"), w("t", "d")]);
        assert_eq!(
            ordered,
            vec![w("t", "b"), w("t", "d"), w("b", "c"), w("a", "a")]
        );
    }

    #[test]
    fn unavailable_videos_do_not_disable_backfill() {
        // Two deleted/private videos in a row, then a third: still allowed.
        let mut fails = 0;
        for _ in 0..2 {
            fails = next_backfill_fails(fails, Backfill::Video);
        }
        assert!(backfill_allowed(fails));
        // Network failures count, and a success clears them.
        fails = next_backfill_fails(fails, Backfill::Network);
        assert!(backfill_allowed(fails));
        fails = next_backfill_fails(fails, Backfill::Network);
        assert!(!backfill_allowed(fails));
        assert_eq!(next_backfill_fails(fails, Backfill::Done), 0);
    }

    #[test]
    fn backfill_stops_after_repeated_failures() {
        assert!(backfill_allowed(0));
        assert!(backfill_allowed(BACKFILL_MAX_FAILS - 1));
        assert!(!backfill_allowed(BACKFILL_MAX_FAILS));
    }

    #[test]
    fn same_channel_avatar_is_copied_not_fetched() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path().to_path_buf());
        let mut known: HashMap<String, PathBuf> = HashMap::new();
        assert_eq!(avatar_plan(&known, "UCa"), AvatarPlan::Fetch);

        cache
            .write_meta("aaaaaaaaaaa", "A", "s", "tr", None)
            .unwrap();
        cache
            .write_meta("bbbbbbbbbbb", "B", "s", "tr", None)
            .unwrap();
        let first = cache.channel_avatar_path("aaaaaaaaaaa");
        std::fs::write(&first, b"jpg-bytes").unwrap();
        known.insert("UCa".into(), first.clone());
        assert_eq!(avatar_plan(&known, "UCa"), AvatarPlan::Copy(first.clone()));
        assert_eq!(avatar_plan(&known, "UCb"), AvatarPlan::Fetch);

        let dest = cache.channel_avatar_path("bbbbbbbbbbb");
        copy_avatar(&cache, "bbbbbbbbbbb", &first, &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"jpg-bytes");

        // A deleted video is not recreated by a copy.
        let gone = cache.channel_avatar_path("ccccccccccc");
        assert!(copy_avatar(&cache, "ccccccccccc", &first, &gone).is_err());
        assert!(!gone.exists());
    }

    #[test]
    fn avatar_is_asked_once_the_listing_knows_the_channel() {
        let mut r = yt_row("dQw4w9WgXcQ");
        assert!(!avatar_wanted(&r, false), "no channel link yet");
        r.channel_url = Some("https://www.youtube.com/channel/UCabc".into());
        assert!(avatar_wanted(&r, false));
        assert!(!avatar_wanted(&r, true), "already has a photo");
        let mut local = yt_row("local-3f2a9c1d5b7e8a40");
        local.channel_url = r.channel_url.clone();
        assert!(!avatar_wanted(&local, false));
    }

    #[test]
    fn a_halted_picture_worker_starts_nothing_and_reports_idle() {
        let q = Quiet::default();
        assert!(q.idle());
        // A piece of work in flight keeps it busy until it ends.
        assert!(q.begin());
        assert!(!q.idle());
        q.halt();
        q.end();
        assert!(q.idle());
        // Halted: the next piece is turned down and the worker stays idle.
        assert!(!q.begin());
        assert!(q.idle());
        q.resume();
        assert!(q.begin());
        q.end();
    }
}
