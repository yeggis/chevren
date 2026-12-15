//! Per-video subtitle cache with completion markers.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::cue::{Cue, Origin};
use crate::messages;

/// Current `.cues.json` format version. 2 added the per-cue `translated`
/// flag and the resume `key`; version 1 files are still read (every cue
/// counts as translated, no key, so they are never resumed).
pub const CUES_VERSION: u32 = 2;

/// Subfolder of the cache root where rustypipe keeps its own cache file;
/// it is not a video and the listing, `list` and `clear` leave it alone.
pub const RUSTYPIPE_DIR: &str = "rustypipe";

/// What a saved merge state was made with. A later run resumes from it only
/// when all of this is the same (window numbers mean nothing on another grid).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumeKey {
    pub source_lang: String,
    /// Whisper window grid: length of window 0 and of the others (0 = no Whisper).
    pub first_ms: u64,
    pub window_ms: u64,
}

/// Merge state of one video/language: the laid-out cues plus Whisper progress.
#[derive(Debug, Clone, PartialEq)]
pub struct CuesFile {
    pub cues: Vec<Cue>,
    /// Indices of Whisper windows already merged into `cues`.
    pub windows_done: Vec<usize>,
    /// Total Whisper windows once the audio length is known.
    pub whisper_total_windows: Option<usize>,
    /// Absent in version 1 files.
    pub key: Option<ResumeKey>,
}

fn yes() -> bool {
    true
}

#[derive(Serialize, Deserialize)]
struct CueRec {
    start_ms: u64,
    end_ms: u64,
    text: String,
    origin: Origin,
    /// False: the text is still in the source language. Missing (version 1): true.
    #[serde(default = "yes")]
    translated: bool,
}

#[derive(Serialize, Deserialize)]
struct CuesDisk {
    version: u32,
    windows_done: Vec<usize>,
    whisper_total_windows: Option<usize>,
    #[serde(default)]
    key: Option<ResumeKey>,
    cues: Vec<CueRec>,
}

fn invalid(msg: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

/// Writes `data` to `path` via a temp file and rename (no partial file is ever visible).
fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    write_atomic_in_place(path, data)
}

/// As [`write_atomic`], but the folder must already exist (it is never created).
fn write_atomic_in_place(path: &Path, data: &[u8]) -> io::Result<()> {
    // Unique per call, so concurrent writers never share a temp file.
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.{n}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, data)?;
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// Small per-video record kept next to the subtitles (`meta.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meta {
    pub title: String,
    /// Source URL, or the file name for a local file.
    pub source: String,
    /// Unix seconds.
    pub created: u64,
    pub updated: u64,
    /// Where each language's cues came from: channel, auto, whisper or mixed.
    #[serde(default)]
    pub kinds: BTreeMap<String, String>,
    /// Playback position in seconds (resume point for the GUI).
    #[serde(default)]
    pub position_secs: u64,
    /// Thumbnail file name inside the video folder.
    #[serde(default)]
    pub thumbnail: Option<String>,
    /// Video length in seconds, when known.
    #[serde(default)]
    pub duration_secs: Option<u64>,
    /// Seconds of translated text per target language.
    #[serde(default)]
    pub covered_secs: BTreeMap<String, u64>,
    /// The translation job this video is part of (none once finished).
    #[serde(default)]
    pub job: Option<JobMeta>,
    /// Channel name, when known (written once, never overwritten).
    #[serde(default)]
    pub channel_name: Option<String>,
    /// Channel link, when known.
    #[serde(default)]
    pub channel_url: Option<String>,
    /// Channel avatar file name inside the video folder (`channel.jpg`).
    #[serde(default)]
    pub channel_avatar: Option<String>,
}

/// Where a video's translation job stands (`Done` is not kept: a finished
/// job is `None`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Running,
    Queued,
    Paused,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobMeta {
    pub state: JobState,
    pub lang: String,
    pub from: Option<String>,
    pub pin_model: Option<String>,
    pub seq: i64,
    pub error: Option<String>,
}

/// Serialises every read-modify-write of a `meta.json` in this process.
static META_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// File name of a video's channel avatar.
pub const CHANNEL_AVATAR_FILE: &str = "channel.jpg";

/// Thumbnail size cap in bytes.
pub const THUMB_MAX_BYTES: usize = 512 * 1024;

/// Downloads the video's thumbnail to `dest` (atomically, size-capped):
/// `hq720.jpg` first, `mqdefault.jpg` when the video has no such size (404).
///
/// The thumbnail belongs to a cached video: when its folder or `meta.json` is
/// gone by the time the image arrives (the video was deleted meanwhile), the
/// write is a no-op, so a deleted video never comes back as an empty folder.
pub async fn fetch_thumbnail(video_id: &str, dest: &Path) -> Result<(), String> {
    fetch_thumbnail_with("https://i.ytimg.com", video_id, dest, true).await
}

#[cfg(test)]
async fn fetch_thumbnail_from(base_url: &str, video_id: &str, dest: &Path) -> Result<(), String> {
    fetch_thumbnail_with(base_url, video_id, dest, false).await
}

async fn fetch_thumbnail_with(
    base_url: &str,
    video_id: &str,
    dest: &Path,
    needs_meta: bool,
) -> Result<(), String> {
    if !crate::link::is_video_id(video_id) {
        return Err(messages::mx().err_thumb_id.into());
    }
    match fetch_thumbnail_named(base_url, video_id, "hq720.jpg", dest, needs_meta).await {
        Err((true, _)) => {
            fetch_thumbnail_named(base_url, video_id, "mqdefault.jpg", dest, needs_meta)
                .await
                .map_err(|(_, e)| e)
        }
        other => other.map_err(|(_, e)| e),
    }
}

/// One size of the thumbnail; the error says whether it was a 404.
async fn fetch_thumbnail_named(
    base_url: &str,
    video_id: &str,
    name: &str,
    dest: &Path,
    needs_meta: bool,
) -> Result<(), (bool, String)> {
    let url = format!("{}/vi/{video_id}/{name}", base_url.trim_end_matches('/'));
    download_image(&url, dest, needs_meta).await
}

/// GETs `url` (no redirects, 15 s, at most [`THUMB_MAX_BYTES`]) and writes it
/// to `dest` atomically; the error says whether it was a 404. Error text
/// never carries the URL.
async fn download_image(url: &str, dest: &Path, needs_meta: bool) -> Result<(), (bool, String)> {
    let fail = |e: &dyn std::fmt::Display| (false, messages::err_thumb_fetch(&e.to_string()));
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| fail(&e))?;
    let mut resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| fail(&e.without_url()))?;
    if !resp.status().is_success() {
        let mut err = fail(&resp.status());
        err.0 = resp.status() == reqwest::StatusCode::NOT_FOUND;
        return Err(err);
    }
    if resp
        .content_length()
        .is_some_and(|n| n > THUMB_MAX_BYTES as u64)
    {
        return Err((false, messages::mx().err_thumb_size.into()));
    }
    let mut data = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| fail(&e.without_url()))? {
        if data.len() + chunk.len() > THUMB_MAX_BYTES {
            return Err((false, messages::mx().err_thumb_size.into()));
        }
        data.extend_from_slice(&chunk);
    }
    write_thumbnail(dest, &data, needs_meta).map_err(|e| fail(&e))
}

/// `https://` on youtube.com, www.youtube.com or m.youtube.com only (the link
/// is opened in the browser, so nothing else may be stored).
pub fn is_youtube_https(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    matches!(host, "youtube.com" | "www.youtube.com" | "m.youtube.com")
}

/// The channel id out of a `…/channel/<id>` link; `None` for handles,
/// `/user/` links or anything else.
pub fn channel_id_from_url(url: &str) -> Option<&str> {
    let rest = url.split("/channel/").nth(1)?;
    let id = rest.split(['/', '?', '#']).next()?;
    (id.len() >= 2
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'))
    .then_some(id)
}

/// The smallest avatar of at least 48 px (the largest one when none is).
fn pick_avatar(avatars: &[rustypipe::model::Thumbnail]) -> Option<&str> {
    avatars
        .iter()
        .filter(|t| t.width >= 48)
        .min_by_key(|t| t.width)
        .or_else(|| avatars.iter().max_by_key(|t| t.width))
        .map(|t| t.url.as_str())
}

/// Downloads the channel's avatar to `dest` (a video's `channel.jpg`) with the
/// same cap, atomic write and "video deleted meanwhile: write nothing" rule
/// as [`fetch_thumbnail`].
pub async fn fetch_channel_avatar(channel_id: &str, dest: &Path) -> Result<(), String> {
    let ok = !channel_id.is_empty()
        && channel_id.len() <= 64
        && channel_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if !ok {
        return Err(messages::mx().err_thumb_id.into());
    }
    let fail = |e: &dyn std::fmt::Display| messages::err_thumb_fetch(&e.to_string());
    let rp = rustypipe::client::RustyPipe::builder()
        .storage_dir(Cache::new(Cache::default_root()).rustypipe_dir())
        .build()
        .map_err(|e| fail(&e))?;
    let ch = tokio::time::timeout(
        std::time::Duration::from_secs(15),
        rp.query().channel_videos(channel_id),
    )
    .await
    .map_err(|_| fail(&"timeout"))?
    .map_err(|e| fail(&e))?;
    let url = pick_avatar(&ch.avatar).ok_or_else(|| fail(&"no avatar"))?;
    download_image(url, dest, true).await.map_err(|(_, e)| e)
}

/// Never creates the video's folder; with `needs_meta`, a folder without
/// `meta.json` counts as gone too.
fn write_thumbnail(dest: &Path, data: &[u8], needs_meta: bool) -> io::Result<()> {
    let Some(dir) = dest.parent() else {
        return Ok(());
    };
    if !dir.is_dir() || (needs_meta && !dir.join("meta.json").is_file()) {
        return Ok(());
    }
    match write_atomic_in_place(dest, data) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

/// One row of `cache list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub id: String,
    pub meta: Option<Meta>,
    /// `(lang, complete)` sorted by language.
    pub langs: Vec<(String, bool)>,
    pub bytes: u64,
    /// A path-based local id from before content ids (no `meta.json`).
    pub legacy: bool,
    pub position_secs: u64,
    /// Full path of the thumbnail, when the meta names one that exists.
    pub thumbnail: Option<PathBuf>,
    pub duration_secs: Option<u64>,
    pub covered_secs: BTreeMap<String, u64>,
    pub job: Option<JobMeta>,
    /// Languages with an earlier version to go back to (`<lang>.prev.srt`).
    pub prev_langs: Vec<String>,
    pub channel_name: Option<String>,
    pub channel_url: Option<String>,
    /// Full path of the channel avatar, when the meta names one that exists.
    pub channel_avatar: Option<PathBuf>,
}

/// What `cache rm` deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    pub whole_video: bool,
    pub files: Vec<String>,
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn not_found(msg: String) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, msg)
}

fn remove_if_exists(p: &Path) -> io::Result<bool> {
    match fs::remove_file(p) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// UTC `YYYY-MM-DD HH:MM` for unix seconds (civil-from-days, no dependency).
pub fn format_time(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        rem / 3600,
        rem % 3600 / 60
    )
}

fn human_size(b: u64) -> String {
    crate::i18n::decimal_mark(if b >= 1_000_000 {
        format!("{:.1} MB", b as f64 / 1e6)
    } else {
        format!("{:.1} KB", b as f64 / 1e3)
    })
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(max - 1).collect();
        t.push('…');
        t
    }
}

/// The `cache list` table (Turkish), one video per line.
pub fn format_listing(rows: &[Listing]) -> String {
    let mut out = format!(
        "{}\t{}\t{}\t{}\t{}\t{}\n",
        messages::mx().cache_col_id,
        messages::mx().cache_col_title,
        messages::mx().cache_col_langs,
        messages::mx().cache_col_kind,
        messages::mx().cache_col_size,
        messages::mx().cache_col_updated
    );
    for r in rows {
        let title = r.meta.as_ref().map_or("-", |m| m.title.as_str());
        let langs: Vec<String> = r
            .langs
            .iter()
            .map(|(l, done)| {
                if *done {
                    format!("{l}✓")
                } else {
                    format!("{l}{}", messages::mx().cache_partial)
                }
            })
            .collect();
        let mut kinds: Vec<&str> = r
            .meta
            .as_ref()
            .map(|m| m.kinds.values().map(|k| messages::kind_label(k)).collect())
            .unwrap_or_default();
        kinds.dedup();
        let kind = if r.legacy {
            messages::mx().cache_legacy.to_string()
        } else if kinds.is_empty() {
            "-".to_string()
        } else {
            kinds.join(",")
        };
        let updated = r
            .meta
            .as_ref()
            .map_or("-".to_string(), |m| format_time(m.updated));
        out.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\n",
            r.id,
            truncate(title, 30),
            if langs.is_empty() {
                "-".into()
            } else {
                langs.join(" ")
            },
            kind,
            human_size(r.bytes),
            updated
        ));
    }
    out
}

/// One cached video and the languages whose translation finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheEntry {
    pub video_id: String,
    pub complete_langs: Vec<String>,
}

#[derive(Clone)]
pub struct Cache {
    root: PathBuf,
}

/// Keeps only `[A-Za-z0-9_-]`; everything else becomes `_`. Empty becomes `_`.
fn sanitize(s: &str) -> String {
    if s.is_empty() {
        return "_".into();
    }
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

impl Cache {
    pub fn new(root: PathBuf) -> Self {
        Cache { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn video_dir_of(&self, video_id: &str) -> PathBuf {
        self.video_dir(video_id)
    }

    fn lang_file(&self, video_id: &str, lang: &str, suffix: &str) -> PathBuf {
        self.video_dir(video_id)
            .join(format!("{}{suffix}", sanitize(lang)))
    }

    fn meta_path(&self, video_id: &str) -> PathBuf {
        self.video_dir(video_id).join("meta.json")
    }

    /// Reads `meta.json`; a missing or unreadable file is `None`.
    pub fn read_meta(&self, video_id: &str) -> Option<Meta> {
        serde_json::from_slice(&fs::read(self.meta_path(video_id)).ok()?).ok()
    }

    /// Reads `meta.json` (or starts a new one when `create`), applies `f` and
    /// writes it back atomically, all under [`META_LOCK`].
    fn modify_meta(
        &self,
        video_id: &str,
        create: bool,
        f: impl FnOnce(&mut Meta),
    ) -> io::Result<()> {
        let _guard = META_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut m = match self.read_meta(video_id) {
            Some(m) => m,
            None if create => Meta {
                created: now_secs(),
                ..Meta::default()
            },
            None => return Err(not_found(messages::err_cache_not_found(video_id))),
        };
        f(&mut m);
        let json = serde_json::to_vec_pretty(&m).map_err(io::Error::other)?;
        write_atomic(&self.meta_path(video_id), &json)
    }

    /// Read-modify-write of an existing `meta.json` under a process-wide
    /// lock, so concurrent writers never lose each other's fields. A video
    /// without `meta.json` is `NotFound`.
    ///
    /// The lock is per process only (another chevren process is not
    /// excluded), and `f` must not call back into the cache: that would
    /// deadlock on the same lock.
    pub fn update_meta(&self, video_id: &str, f: impl FnOnce(&mut Meta)) -> io::Result<()> {
        self.modify_meta(video_id, false, f)
    }

    /// Records the title/source and, when given, how `lang` was produced.
    /// Keeps `created`, the other languages' kinds, the job and coverage.
    pub fn write_meta(
        &self,
        video_id: &str,
        title: &str,
        source: &str,
        lang: &str,
        kind: Option<&str>,
    ) -> io::Result<()> {
        self.modify_meta(video_id, true, |m| {
            m.title = title.to_string();
            m.source = source.to_string();
            m.updated = now_secs();
            if let Some(k) = kind {
                m.kinds.insert(lang.to_string(), k.to_string());
            }
        })
    }

    /// Saves the playback position and keeps every other meta field. A video
    /// without `meta.json` is an error.
    pub fn set_position(&self, video_id: &str, secs: u64) -> io::Result<()> {
        self.update_meta(video_id, |m| m.position_secs = secs)
    }

    /// Saves the video length in seconds (meta must exist).
    pub fn set_duration(&self, video_id: &str, secs: u64) -> io::Result<()> {
        let _guard = META_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Some(mut m) = self.read_meta(video_id) else {
            return Err(not_found(messages::err_cache_not_found(video_id)));
        };
        if m.duration_secs == Some(secs) {
            return Ok(());
        }
        m.duration_secs = Some(secs);
        let json = serde_json::to_vec_pretty(&m).map_err(io::Error::other)?;
        write_atomic(&self.meta_path(video_id), &json)
    }

    /// Saves how many seconds of `lang` are translated (meta must exist).
    pub fn set_coverage(&self, video_id: &str, lang: &str, secs: u64) -> io::Result<()> {
        self.update_meta(video_id, |m| {
            m.covered_secs.insert(lang.to_string(), secs);
        })
    }

    /// Sets or clears the video's translation job (meta must exist).
    pub fn set_job(&self, video_id: &str, job: Option<JobMeta>) -> io::Result<()> {
        self.update_meta(video_id, |m| m.job = job)
    }

    /// Records the channel name and link, each only while it is still empty
    /// (the first write wins). Nothing to record is a no-op; meta must exist.
    pub fn set_channel(
        &self,
        video_id: &str,
        name: Option<&str>,
        url: Option<&str>,
    ) -> io::Result<()> {
        let name = name.filter(|n| !n.is_empty());
        let url = url.filter(|u| is_youtube_https(u));
        if name.is_none() && url.is_none() {
            return Ok(());
        }
        self.update_meta(video_id, |m| {
            if m.channel_name.is_none() {
                m.channel_name = name.map(str::to_string);
            }
            if m.channel_url.is_none() {
                m.channel_url = url.map(str::to_string);
            }
        })
    }

    /// Fills what an older entry lacks (channel name, channel link, length),
    /// each only while it is still empty. Meta must exist: a video deleted
    /// meanwhile is not recreated.
    pub fn backfill_details(
        &self,
        video_id: &str,
        name: Option<&str>,
        url: Option<&str>,
        duration_secs: Option<u64>,
    ) -> io::Result<()> {
        let name = name.filter(|n| !n.is_empty());
        let url = url.filter(|u| is_youtube_https(u));
        self.update_meta(video_id, |m| {
            if m.channel_name.is_none() {
                m.channel_name = name.map(str::to_string);
            }
            if m.channel_url.is_none() {
                m.channel_url = url.map(str::to_string);
            }
            if m.duration_secs.is_none() {
                m.duration_secs = duration_secs.filter(|d| *d > 0);
            }
        })
    }

    /// Where the video's channel avatar is kept.
    pub fn channel_avatar_path(&self, video_id: &str) -> PathBuf {
        self.video_dir(video_id).join(CHANNEL_AVATAR_FILE)
    }

    /// Notes that `channel.jpg` is there (meta must exist).
    pub fn set_channel_avatar(&self, video_id: &str) -> io::Result<()> {
        self.update_meta(video_id, |m| {
            m.channel_avatar = Some(CHANNEL_AVATAR_FILE.to_string());
        })
    }

    /// Whether `<lang>.prev.srt` exists (a restorable earlier version).
    pub fn has_prev(&self, video_id: &str, lang: &str) -> bool {
        self.lang_file(video_id, lang, ".prev.srt").is_file()
    }

    /// Where the video's thumbnail is kept.
    pub fn thumb_path(&self, video_id: &str) -> PathBuf {
        self.video_dir(video_id).join("thumb.jpg")
    }

    /// Turns a video id, YouTube URL or local file into a cache id. Pure
    /// except for reading a local file's bytes; never touches the network.
    pub fn resolve_id(&self, arg: &str) -> io::Result<String> {
        Ok(self.try_resolve_id(arg)?.unwrap_or_else(|| arg.to_string()))
    }

    /// As [`Cache::resolve_id`], but `None` when the argument is neither a
    /// local file nor a YouTube link (no id can be known).
    pub fn try_resolve_id(&self, arg: &str) -> io::Result<Option<String>> {
        if let Some(p) = crate::source::local::as_local_file(arg) {
            return crate::source::local::content_id(&p).map(Some);
        }
        Ok(crate::source::youtube::video_id_from_url(arg))
    }

    /// Detailed listing, newest first.
    pub fn listing(&self) -> io::Result<Vec<Listing>> {
        let rd = match fs::read_dir(&self.root) {
            Ok(rd) => rd,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut out = Vec::new();
        for entry in rd {
            let entry = entry?;
            if !entry.file_type()?.is_dir() || entry.file_name() == RUSTYPIPE_DIR {
                continue;
            }
            let id = entry.file_name().to_string_lossy().into_owned();
            let mut langs = Vec::new();
            let mut prev_langs = Vec::new();
            let mut bytes = 0;
            for f in fs::read_dir(entry.path())? {
                let f = f?;
                bytes += f.metadata().map_or(0, |m| m.len());
                let name = f.file_name().to_string_lossy().into_owned();
                match name.strip_suffix(".srt") {
                    Some(lang) if !lang.ends_with(".prev") => {
                        langs.push((lang.to_string(), self.done_path(&id, lang).is_file()));
                    }
                    _ => {
                        if let Some(lang) = name.strip_suffix(".prev.srt") {
                            prev_langs.push(lang.to_string());
                        }
                    }
                }
            }
            langs.sort();
            prev_langs.sort();
            let meta = self.read_meta(&id);
            let legacy = meta.is_none() && id.starts_with("local-");
            let position_secs = meta.as_ref().map_or(0, |m| m.position_secs);
            let duration_secs = meta.as_ref().and_then(|m| m.duration_secs);
            let covered_secs = meta
                .as_ref()
                .map(|m| m.covered_secs.clone())
                .unwrap_or_default();
            let job = meta.as_ref().and_then(|m| m.job.clone());
            let in_folder = |name: Option<&str>| {
                name.filter(|n| {
                    !n.contains(['/', '\\', ':']) && *n != ".." && !Path::new(n).is_absolute()
                })
                .map(|n| entry.path().join(n))
                .filter(|p| p.is_file())
            };
            let thumbnail = in_folder(meta.as_ref().and_then(|m| m.thumbnail.as_deref()));
            let channel_avatar = in_folder(meta.as_ref().and_then(|m| m.channel_avatar.as_deref()));
            let channel_name = meta.as_ref().and_then(|m| m.channel_name.clone());
            let channel_url = meta
                .as_ref()
                .and_then(|m| m.channel_url.clone())
                .filter(|u| is_youtube_https(u));
            out.push(Listing {
                id,
                meta,
                langs,
                bytes,
                legacy,
                position_secs,
                thumbnail,
                duration_secs,
                covered_secs,
                job,
                prev_langs,
                channel_name,
                channel_url,
                channel_avatar,
            });
        }
        out.sort_by(|a, b| {
            let ua = a.meta.as_ref().map_or(0, |m| m.updated);
            let ub = b.meta.as_ref().map_or(0, |m| m.updated);
            ub.cmp(&ua).then_with(|| a.id.cmp(&b.id))
        });
        Ok(out)
    }

    /// Removes one language of a video, or the whole video directory.
    pub fn rm(&self, video_id: &str, lang: Option<&str>) -> io::Result<Removed> {
        if sanitize(video_id) == RUSTYPIPE_DIR {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                messages::err_cache_reserved(RUSTYPIPE_DIR),
            ));
        }
        let dir = self.video_dir(video_id);
        if !dir.is_dir() {
            return Err(not_found(messages::err_cache_not_found(video_id)));
        }
        let Some(lang) = lang else {
            fs::remove_dir_all(&dir)?;
            return Ok(Removed {
                whole_video: true,
                files: vec![video_id.to_string()],
            });
        };
        let mut files = Vec::new();
        for suffix in [".srt", ".done", ".cues.json", ".prev.srt", ".prev.done"] {
            let p = self.lang_file(video_id, lang, suffix);
            if remove_if_exists(&p)? {
                files.push(format!("{}{suffix}", sanitize(lang)));
            }
        }
        if files.is_empty() {
            return Err(not_found(messages::err_cache_no_lang(video_id, lang)));
        }
        match self.update_meta(video_id, |m| {
            m.kinds.remove(lang);
            m.covered_secs.remove(lang);
            if m.job.as_ref().is_some_and(|j| j.lang == lang) {
                m.job = None;
            }
        }) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        Ok(Removed {
            whole_video: false,
            files,
        })
    }

    /// Copies `<lang>.srt` to `out`.
    pub fn export(&self, video_id: &str, lang: &str, out: &Path) -> io::Result<()> {
        let srt = self.srt_path(video_id, lang);
        if !srt.is_file() {
            return Err(not_found(messages::err_cache_no_lang(video_id, lang)));
        }
        fs::copy(srt, out).map(|_| ())
    }

    /// Swaps `<lang>.prev.srt` with the current subtitles (so a second
    /// restore undoes the first). Returns whether the restored file is complete.
    pub fn restore(&self, video_id: &str, lang: &str) -> io::Result<bool> {
        self.restore_with(video_id, lang, &|a, b| fs::rename(a, b))
    }

    /// `restore` with the forward renames injectable (fault-injection tests).
    /// If a rename fails, the files go back where they were.
    fn restore_with(
        &self,
        video_id: &str,
        lang: &str,
        rename: &dyn Fn(&Path, &Path) -> io::Result<()>,
    ) -> io::Result<bool> {
        let prev = self.lang_file(video_id, lang, ".prev.srt");
        if !prev.is_file() {
            return Err(not_found(messages::err_cache_no_prev(video_id, lang)));
        }
        let (srt, done) = (
            self.srt_path(video_id, lang),
            self.done_path(video_id, lang),
        );
        let prev_done = self.lang_file(video_id, lang, ".prev.done");
        let tmp = self.lang_file(video_id, lang, ".swap.tmp");
        let (cur_exists, cur_done, prev_was_done) =
            (srt.is_file(), done.is_file(), prev_done.is_file());
        if cur_exists {
            rename(&srt, &tmp)?;
        }
        if let Err(e) = rename(&prev, &srt) {
            if cur_exists {
                let _ = fs::rename(&tmp, &srt);
            }
            return Err(e);
        }
        if cur_exists && let Err(e) = rename(&tmp, &prev) {
            // Undo: the old prev goes back to prev, the current one to srt.
            let _ = fs::rename(&srt, &prev);
            let _ = fs::rename(&tmp, &srt);
            return Err(e);
        }
        remove_if_exists(&done)?;
        remove_if_exists(&prev_done)?;
        if prev_was_done {
            fs::write(&done, b"")?;
        }
        if cur_exists && cur_done {
            fs::write(&prev_done, b"")?;
        }
        // The merge state belonged to the replaced version.
        remove_if_exists(&self.cues_path(video_id, lang))?;
        Ok(prev_was_done)
    }

    /// A completed `<lang>.srt` becomes `<lang>.prev.srt` (replacing an older
    /// one); an incomplete one is just deleted. `.done` is cleared either way.
    fn stash_current(&self, video_id: &str, lang: &str) -> io::Result<bool> {
        self.stash_with(video_id, lang, &|a, b| fs::rename(a, b))
    }

    /// The older `.prev.srt` is only deleted after the new one is in place;
    /// until then it waits under a temp name and is put back on failure.
    fn stash_with(
        &self,
        video_id: &str,
        lang: &str,
        rename: &dyn Fn(&Path, &Path) -> io::Result<()>,
    ) -> io::Result<bool> {
        let (srt, done) = (
            self.srt_path(video_id, lang),
            self.done_path(video_id, lang),
        );
        let prev = self.lang_file(video_id, lang, ".prev.srt");
        let prev_done = self.lang_file(video_id, lang, ".prev.done");
        let old = self.lang_file(video_id, lang, ".prev.old.tmp");
        let keep = done.is_file() && srt.is_file();
        if keep {
            let had_prev = prev.is_file();
            if had_prev {
                rename(&prev, &old)?;
            }
            if let Err(e) = rename(&srt, &prev) {
                if had_prev {
                    let _ = fs::rename(&old, &prev);
                }
                return Err(e);
            }
            remove_if_exists(&old)?;
            fs::write(&prev_done, b"")?;
        } else {
            remove_if_exists(&srt)?;
        }
        remove_if_exists(&done)?;
        Ok(keep)
    }

    /// `--refresh`: forget this video/language so the next run starts over.
    /// Returns whether a completed version was kept as `.prev.srt`.
    pub fn refresh(&self, video_id: &str, lang: &str) -> io::Result<bool> {
        let kept = self.stash_current(video_id, lang)?;
        remove_if_exists(&self.cues_path(video_id, lang))?;
        Ok(kept)
    }

    /// `--refresh-whisper`: drop Whisper cues and progress from `.cues.json`
    /// (caption-derived cues stay) and the completion marker, so Whisper runs again.
    pub fn refresh_whisper(&self, video_id: &str, lang: &str) -> io::Result<bool> {
        let kept = self.stash_current(video_id, lang)?;
        match self.read_cues(video_id, lang) {
            Ok(Some(mut f)) => {
                f.cues.retain(|c| c.origin != Origin::Whisper);
                f.windows_done.clear();
                f.whisper_total_windows = None;
                self.write_cues_atomic(video_id, lang, &f)?;
            }
            Ok(None) => {}
            Err(_) => {
                remove_if_exists(&self.cues_path(video_id, lang))?;
            }
        }
        Ok(kept)
    }

    /// rustypipe's own cache folder, created on demand.
    pub fn rustypipe_dir(&self) -> PathBuf {
        let d = self.root.join(RUSTYPIPE_DIR);
        let _ = fs::create_dir_all(&d);
        d
    }

    pub fn default_root() -> PathBuf {
        match directories::ProjectDirs::from("", "", "chevren") {
            Some(dirs) => dirs.cache_dir().to_path_buf(),
            None => PathBuf::from("chevren-cache"),
        }
    }

    fn video_dir(&self, video_id: &str) -> PathBuf {
        self.root.join(sanitize(video_id))
    }

    pub fn srt_path(&self, video_id: &str, lang: &str) -> PathBuf {
        self.video_dir(video_id)
            .join(format!("{}.srt", sanitize(lang)))
    }

    fn done_path(&self, video_id: &str, lang: &str) -> PathBuf {
        self.video_dir(video_id)
            .join(format!("{}.done", sanitize(lang)))
    }

    pub fn cues_path(&self, video_id: &str, lang: &str) -> PathBuf {
        self.video_dir(video_id)
            .join(format!("{}.cues.json", sanitize(lang)))
    }

    /// Atomically writes the merge state (`<lang>.cues.json`).
    pub fn write_cues_atomic(&self, video_id: &str, lang: &str, f: &CuesFile) -> io::Result<()> {
        let disk = CuesDisk {
            version: CUES_VERSION,
            windows_done: f.windows_done.clone(),
            whisper_total_windows: f.whisper_total_windows,
            key: f.key.clone(),
            cues: f
                .cues
                .iter()
                .map(|c| CueRec {
                    start_ms: c.start_ms,
                    end_ms: c.end_ms,
                    text: c.text.clone(),
                    origin: c.origin,
                    translated: !c.untranslated,
                })
                .collect(),
        };
        let json = serde_json::to_vec_pretty(&disk).map_err(io::Error::other)?;
        write_atomic(&self.cues_path(video_id, lang), &json)
    }

    /// Reads the merge state; `Ok(None)` when absent. A different `version`
    /// or malformed JSON is an `InvalidData` error with a readable message.
    pub fn read_cues(&self, video_id: &str, lang: &str) -> io::Result<Option<CuesFile>> {
        let path = self.cues_path(video_id, lang);
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let v: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| {
            invalid(messages::err_cache_bad_json(
                &path.display().to_string(),
                &e.to_string(),
            ))
        })?;
        let ver = v.get("version").and_then(|x| x.as_u64());
        if !matches!(ver, Some(1 | 2)) {
            return Err(invalid(messages::err_cache_bad_version(
                &path.display().to_string(),
                &format!("{ver:?}"),
                CUES_VERSION,
            )));
        }
        let d: CuesDisk = serde_json::from_value(v).map_err(|e| {
            invalid(messages::err_cache_bad_content(
                &path.display().to_string(),
                &e.to_string(),
            ))
        })?;
        Ok(Some(CuesFile {
            cues: d
                .cues
                .into_iter()
                .map(|c| Cue {
                    start_ms: c.start_ms,
                    end_ms: c.end_ms,
                    text: c.text,
                    origin: c.origin,
                    untranslated: !c.translated,
                })
                .collect(),
            windows_done: d.windows_done,
            whisper_total_windows: d.whisper_total_windows,
            key: d.key,
        }))
    }

    /// Note (Plan 2): for Whisper runs, "complete" must mean the `.done` marker is
    /// written only after every window in `whisper_total_windows` is in
    /// `windows_done` and merged; an auto-caption-only run completes as before.
    /// `.cues.json` alone never implies completeness. (Semantics only; the app
    /// does not use this yet.)
    pub fn is_complete(&self, video_id: &str, lang: &str) -> bool {
        self.done_path(video_id, lang).is_file()
    }

    pub fn mark_complete(&self, video_id: &str, lang: &str) -> io::Result<()> {
        fs::create_dir_all(self.video_dir(video_id))?;
        fs::write(self.done_path(video_id, lang), b"")
    }

    /// Cached videos sorted by id, with their completed languages sorted.
    pub fn list(&self) -> io::Result<Vec<CacheEntry>> {
        let rd = match fs::read_dir(&self.root) {
            Ok(rd) => rd,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut out = Vec::new();
        for entry in rd {
            let entry = entry?;
            if !entry.file_type()?.is_dir() || entry.file_name() == RUSTYPIPE_DIR {
                continue;
            }
            let video_id = entry.file_name().to_string_lossy().into_owned();
            let mut complete_langs = Vec::new();
            for f in fs::read_dir(entry.path())? {
                let name = f?.file_name().to_string_lossy().into_owned();
                match name.strip_suffix(".done") {
                    Some(lang) if !lang.ends_with(".prev") => {
                        complete_langs.push(lang.to_string());
                    }
                    _ => {}
                }
            }
            complete_langs.sort();
            out.push(CacheEntry {
                video_id,
                complete_langs,
            });
        }
        out.sort_by(|a, b| a.video_id.cmp(&b.video_id));
        Ok(out)
    }

    /// Removes every cached video; returns how many were deleted.
    pub fn clear(&self) -> io::Result<usize> {
        let rd = match fs::read_dir(&self.root) {
            Ok(rd) => rd,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(e),
        };
        let mut n = 0;
        for entry in rd {
            let entry = entry?;
            if entry.file_type()?.is_dir() && entry.file_name() != RUSTYPIPE_DIR {
                fs::remove_dir_all(entry.path())?;
                n += 1;
            }
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cache() -> (tempfile::TempDir, Cache) {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache::new(dir.path().to_path_buf());
        (dir, c)
    }

    #[test]
    fn paths_are_per_video_and_lang() {
        let (dir, c) = cache();
        assert_eq!(
            c.srt_path("abc", "tr"),
            dir.path().join("abc").join("tr.srt")
        );
        assert_ne!(c.srt_path("abc", "tr"), c.srt_path("abc", "en"));
        assert_ne!(c.srt_path("abc", "tr"), c.srt_path("xyz", "tr"));
    }

    #[test]
    fn incomplete_until_marked() {
        let (_d, c) = cache();
        assert!(!c.is_complete("abc", "tr"));
        c.mark_complete("abc", "tr").unwrap();
        assert!(c.is_complete("abc", "tr"));
        assert!(!c.is_complete("abc", "en"));
    }

    #[test]
    fn list_reports_only_complete_langs() {
        let (_d, c) = cache();
        c.mark_complete("v1", "tr").unwrap();
        fs::write(c.srt_path("v1", "en"), "partial").unwrap();
        c.mark_complete("v0", "en").unwrap();
        let list = c.list().unwrap();
        assert_eq!(
            list,
            vec![
                CacheEntry {
                    video_id: "v0".into(),
                    complete_langs: vec!["en".into()]
                },
                CacheEntry {
                    video_id: "v1".into(),
                    complete_langs: vec!["tr".into()]
                },
            ]
        );
    }

    #[test]
    fn list_and_clear_on_missing_root() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache::new(dir.path().join("nope"));
        assert!(c.list().unwrap().is_empty());
        assert_eq!(c.clear().unwrap(), 0);
    }

    #[test]
    fn clear_removes_all_and_counts() {
        let (_d, c) = cache();
        c.mark_complete("a", "tr").unwrap();
        c.mark_complete("b", "tr").unwrap();
        assert_eq!(c.clear().unwrap(), 2);
        assert!(c.list().unwrap().is_empty());
        assert!(!c.is_complete("a", "tr"));
    }

    #[test]
    fn video_id_with_path_chars_is_rejected() {
        let (dir, c) = cache();
        let p = c.srt_path("../x", "tr");
        assert!(p.starts_with(dir.path()));
        assert_eq!(p, dir.path().join("___x").join("tr.srt"));
        assert!(!c.is_complete("../x", "tr"));
        assert_eq!(c.srt_path("", "tr"), dir.path().join("_").join("tr.srt"));
        assert_eq!(
            c.srt_path("a", "../b"),
            dir.path().join("a").join("___b.srt")
        );
    }

    fn sample() -> CuesFile {
        CuesFile {
            cues: vec![
                Cue {
                    start_ms: 0,
                    end_ms: 1500,
                    text: "Merhaba\ndünya".into(),
                    origin: Origin::Auto,
                    untranslated: false,
                },
                Cue {
                    start_ms: 2000,
                    end_ms: 3000,
                    text: "İkinci".into(),
                    origin: Origin::Whisper,
                    untranslated: true,
                },
            ],
            windows_done: vec![0, 2],
            whisper_total_windows: Some(5),
            key: Some(ResumeKey {
                source_lang: "en".into(),
                first_ms: 10_000,
                window_ms: 30_000,
            }),
        }
    }

    #[test]
    fn cues_path_name() {
        let (dir, c) = cache();
        assert_eq!(
            c.cues_path("abc", "tr"),
            dir.path().join("abc").join("tr.cues.json")
        );
    }

    #[test]
    fn cues_roundtrip_and_no_temp_left() {
        let (_d, c) = cache();
        assert_eq!(c.read_cues("v", "tr").unwrap(), None);
        c.write_cues_atomic("v", "tr", &sample()).unwrap();
        assert_eq!(c.read_cues("v", "tr").unwrap(), Some(sample()));
        let mut s2 = sample();
        s2.whisper_total_windows = None;
        c.write_cues_atomic("v", "tr", &s2).unwrap();
        assert_eq!(c.read_cues("v", "tr").unwrap(), Some(s2));
        let names: Vec<_> = fs::read_dir(c.cues_path("v", "tr").parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["tr.cues.json".to_string()]);
        assert!(!c.is_complete("v", "tr"));
    }

    #[test]
    fn cues_version_1_files_read_as_translated_without_a_key() {
        let (_d, c) = cache();
        let p = c.cues_path("v", "tr");
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(
            &p,
            r#"{"version":1,"windows_done":[0],"whisper_total_windows":2,
               "cues":[{"start_ms":0,"end_ms":900,"text":"Selam","origin":"Whisper"}]}"#,
        )
        .unwrap();
        let f = c.read_cues("v", "tr").unwrap().unwrap();
        assert_eq!(f.key, None);
        assert_eq!(f.windows_done, vec![0]);
        assert!(!f.cues[0].untranslated);
    }

    #[test]
    fn cues_flag_and_key_survive_a_round_trip_as_version_2() {
        let (_d, c) = cache();
        c.write_cues_atomic("v", "tr", &sample()).unwrap();
        let txt = fs::read_to_string(c.cues_path("v", "tr")).unwrap();
        assert!(txt.contains("\"version\": 2"), "{txt}");
        assert!(txt.contains("\"translated\": false"), "{txt}");
        let f = c.read_cues("v", "tr").unwrap().unwrap();
        assert!(!f.cues[0].untranslated && f.cues[1].untranslated);
        assert_eq!(f.key, sample().key);
    }

    #[test]
    fn cues_version_mismatch_is_clear_error() {
        let (_d, c) = cache();
        c.write_cues_atomic("v", "tr", &sample()).unwrap();
        let p = c.cues_path("v", "tr");
        let txt = fs::read_to_string(&p)
            .unwrap()
            .replace("\"version\": 2", "\"version\": 99");
        fs::write(&p, txt).unwrap();
        let e = c.read_cues("v", "tr").unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
        assert!(e.to_string().contains("sürüm"), "{e}");
        assert!(e.to_string().contains("99"), "{e}");
    }

    #[test]
    fn rustypipe_folder_is_not_a_video() {
        let (d, c) = cache();
        fs::create_dir_all(d.path().join(RUSTYPIPE_DIR)).unwrap();
        fs::write(
            d.path().join(RUSTYPIPE_DIR).join("rustypipe_cache.json"),
            "{}",
        )
        .unwrap();
        put(&c, "vid", "tr", "x", true);
        assert_eq!(c.list().unwrap().len(), 1);
        assert_eq!(c.listing().unwrap().len(), 1);
        assert_eq!(c.clear().unwrap(), 1);
        assert!(d.path().join(RUSTYPIPE_DIR).is_dir());
    }

    fn put(c: &Cache, id: &str, lang: &str, text: &str, done: bool) {
        fs::create_dir_all(c.video_dir_of(id)).unwrap();
        fs::write(c.srt_path(id, lang), text).unwrap();
        if done {
            c.mark_complete(id, lang).unwrap();
        }
    }

    #[test]
    fn meta_keeps_created_and_other_kinds() {
        let (_d, c) = cache();
        assert_eq!(c.read_meta("v"), None);
        c.write_meta("v", "Başlık", "https://u", "tr", Some("auto"))
            .unwrap();
        let m1 = c.read_meta("v").unwrap();
        c.write_meta("v", "Yeni", "https://u", "de", Some("whisper"))
            .unwrap();
        c.write_meta("v", "Yeni", "https://u", "tr", None).unwrap();
        let m2 = c.read_meta("v").unwrap();
        assert_eq!(m2.created, m1.created);
        assert_eq!(m2.title, "Yeni");
        assert_eq!(m2.kinds["tr"], "auto");
        assert_eq!(m2.kinds["de"], "whisper");
    }

    #[test]
    fn listing_and_table_show_langs_kind_and_old_ids() {
        let (_d, c) = cache();
        put(&c, "vid", "tr", "abc", true);
        put(&c, "vid", "en", "x", false);
        fs::write(c.lang_file("vid", "tr", ".prev.srt"), "p").unwrap();
        c.write_meta("vid", &"u".repeat(50), "src", "tr", Some("mixed"))
            .unwrap();
        put(&c, "local-0123456789abcdef", "tr", "x", true);
        let rows = c.listing().unwrap();
        assert_eq!(rows.len(), 2);
        let v = rows.iter().find(|r| r.id == "vid").unwrap();
        assert_eq!(
            v.langs,
            vec![("en".to_string(), false), ("tr".to_string(), true)]
        );
        assert!(!v.legacy);
        assert!(
            rows.iter()
                .find(|r| r.id.starts_with("local-"))
                .unwrap()
                .legacy
        );
        let t = format_listing(&rows);
        assert!(t.contains("tr✓ en") || t.contains("en(kısmi) tr✓"), "{t}");
        assert!(
            t.contains("karma") && t.contains("eski") && t.contains('…'),
            "{t}"
        );
        assert!(t.starts_with(messages::mx().cache_col_id));
    }

    #[test]
    fn rm_whole_video_or_one_lang() {
        let (_d, c) = cache();
        put(&c, "v", "tr", "a", true);
        put(&c, "v", "en", "b", true);
        c.write_meta("v", "t", "s", "tr", Some("auto")).unwrap();
        let r = c.rm("v", Some("tr")).unwrap();
        assert!(!r.whole_video);
        assert_eq!(r.files, vec!["tr.srt", "tr.done"]);
        assert!(c.srt_path("v", "en").is_file());
        assert!(c.read_meta("v").unwrap().kinds.is_empty());
        assert!(c.rm("v", Some("tr")).is_err());
        let r = c.rm("v", None).unwrap();
        assert!(r.whole_video);
        assert!(!c.video_dir_of("v").exists());
        assert_eq!(c.rm("v", None).unwrap_err().kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn path_export_and_resolve() {
        let (d, c) = cache();
        put(&c, "dQw4w9WgXcQ", "tr", "içerik", true);
        assert_eq!(
            c.resolve_id("https://youtu.be/dQw4w9WgXcQ?t=3").unwrap(),
            "dQw4w9WgXcQ"
        );
        assert_eq!(c.resolve_id("some-id").unwrap(), "some-id");
        assert_eq!(c.video_dir_of("dQw4w9WgXcQ"), d.path().join("dQw4w9WgXcQ"));
        let out = d.path().join("o.srt");
        c.export("dQw4w9WgXcQ", "tr", &out).unwrap();
        assert_eq!(fs::read_to_string(&out).unwrap(), "içerik");
        assert!(c.export("dQw4w9WgXcQ", "en", &out).is_err());
        // A local file resolves to its content id, wherever it lives.
        let f = d.path().join("m.bin");
        fs::write(&f, b"media").unwrap();
        assert_eq!(
            c.resolve_id(f.to_str().unwrap()).unwrap(),
            crate::source::local::content_id(&f).unwrap()
        );
    }

    #[test]
    fn refresh_stashes_completed_and_restore_swaps_back() {
        let (_d, c) = cache();
        put(&c, "v", "tr", "eski-tam", true);
        c.write_cues_atomic("v", "tr", &sample()).unwrap();
        assert!(c.refresh("v", "tr").unwrap());
        assert!(!c.srt_path("v", "tr").exists());
        assert!(!c.is_complete("v", "tr"));
        assert!(c.read_cues("v", "tr").unwrap().is_none());
        // The regenerated run is partial.
        put(&c, "v", "tr", "yeni-kısmi", false);
        // Restore: old complete version returns, the partial becomes prev.
        assert!(c.restore("v", "tr").unwrap());
        assert_eq!(
            fs::read_to_string(c.srt_path("v", "tr")).unwrap(),
            "eski-tam"
        );
        assert!(c.is_complete("v", "tr"));
        // Restoring again undoes it: the partial is back and NOT complete.
        assert!(!c.restore("v", "tr").unwrap());
        assert_eq!(
            fs::read_to_string(c.srt_path("v", "tr")).unwrap(),
            "yeni-kısmi"
        );
        assert!(!c.is_complete("v", "tr"));
        assert!(c.restore("v", "en").is_err());
    }

    #[test]
    fn stash_failure_keeps_the_old_prev_and_the_current() {
        let (_d, c) = cache();
        put(&c, "v", "tr", "eski", true);
        c.refresh("v", "tr").unwrap();
        put(&c, "v", "tr", "yeni", true);
        let calls = std::cell::Cell::new(0);
        let r = c.stash_with("v", "tr", &|a, b| {
            calls.set(calls.get() + 1);
            if calls.get() == 2 {
                Err(io::Error::other("boom"))
            } else {
                fs::rename(a, b)
            }
        });
        assert!(r.is_err());
        let prev = c.lang_file("v", "tr", ".prev.srt");
        assert_eq!(fs::read_to_string(&prev).unwrap(), "eski");
        assert_eq!(fs::read_to_string(c.srt_path("v", "tr")).unwrap(), "yeni");
        assert!(!c.lang_file("v", "tr", ".prev.old.tmp").exists());
    }

    #[test]
    fn restore_rolls_back_when_the_last_rename_fails() {
        let (_d, c) = cache();
        put(&c, "v", "tr", "eski", true);
        c.refresh("v", "tr").unwrap();
        put(&c, "v", "tr", "yeni", true);
        for fail_at in [2, 3] {
            let calls = std::cell::Cell::new(0);
            let r = c.restore_with("v", "tr", &|a, b| {
                calls.set(calls.get() + 1);
                if calls.get() == fail_at {
                    Err(io::Error::other("boom"))
                } else {
                    fs::rename(a, b)
                }
            });
            assert!(r.is_err());
            assert_eq!(
                fs::read_to_string(c.lang_file("v", "tr", ".prev.srt")).unwrap(),
                "eski",
                "fail_at {fail_at}"
            );
            assert_eq!(
                fs::read_to_string(c.srt_path("v", "tr")).unwrap(),
                "yeni",
                "fail_at {fail_at}"
            );
            assert!(!c.lang_file("v", "tr", ".swap.tmp").exists());
        }
    }

    #[test]
    fn list_ignores_prev_markers_and_rm_refuses_the_internal_folder() {
        let (d, c) = cache();
        put(&c, "v", "tr", "a", true);
        c.refresh("v", "tr").unwrap();
        put(&c, "v", "tr", "b", true);
        assert_eq!(c.list().unwrap()[0].complete_langs, ["tr"]);
        fs::create_dir_all(d.path().join(RUSTYPIPE_DIR)).unwrap();
        let e = c.rm(RUSTYPIPE_DIR, None).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
        assert!(d.path().join(RUSTYPIPE_DIR).is_dir());
    }

    #[test]
    fn rustypipe_dir_is_created_on_demand() {
        let (d, c) = cache();
        let p = c.rustypipe_dir();
        assert!(p.is_dir());
        assert_eq!(p, d.path().join(RUSTYPIPE_DIR));
    }

    #[test]
    fn refresh_of_incomplete_keeps_no_prev_and_old_prev_survives() {
        let (_d, c) = cache();
        put(&c, "v", "tr", "kısmi", false);
        assert!(!c.refresh("v", "tr").unwrap());
        assert!(!c.lang_file("v", "tr", ".prev.srt").exists());
        put(&c, "v", "tr", "a", true);
        c.refresh("v", "tr").unwrap();
        put(&c, "v", "tr", "b", true);
        c.refresh("v", "tr").unwrap();
        assert_eq!(
            fs::read_to_string(c.lang_file("v", "tr", ".prev.srt")).unwrap(),
            "b"
        );
    }

    #[test]
    fn refresh_whisper_keeps_only_caption_cues() {
        let (_d, c) = cache();
        put(&c, "v", "tr", "x", true);
        c.write_cues_atomic("v", "tr", &sample()).unwrap();
        assert!(c.refresh_whisper("v", "tr").unwrap());
        assert!(!c.is_complete("v", "tr"));
        let f = c.read_cues("v", "tr").unwrap().unwrap();
        assert_eq!(f.cues.len(), 1);
        assert_eq!(f.cues[0].origin, Origin::Auto);
        assert!(f.windows_done.is_empty());
        assert_eq!(f.whisper_total_windows, None);
    }

    #[test]
    fn time_formats_as_utc() {
        assert_eq!(format_time(0), "1970-01-01 00:00");
        assert_eq!(format_time(1_796_000_000), "2026-11-30 00:53");
    }
}

#[cfg(test)]
mod gui_fields_tests {
    use super::*;

    #[test]
    fn old_meta_without_position_reads() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache::new(dir.path().to_path_buf());
        let vd = c.video_dir_of("abcdefghijk");
        fs::create_dir_all(&vd).unwrap();
        fs::write(
            vd.join("meta.json"),
            br#"{"title":"t","source":"s","created":1,"updated":2}"#,
        )
        .unwrap();
        let m = c.read_meta("abcdefghijk").unwrap();
        assert_eq!((m.position_secs, m.thumbnail), (0, None));
        c.set_position("abcdefghijk", 42).unwrap();
        assert_eq!(c.read_meta("abcdefghijk").unwrap().position_secs, 42);
        assert_eq!(c.listing().unwrap()[0].position_secs, 42);
        c.set_duration("abcdefghijk", 213).unwrap();
        assert_eq!(c.listing().unwrap()[0].duration_secs, Some(213));
        assert_eq!(c.read_meta("abcdefghijk").unwrap().position_secs, 42);
    }

    #[test]
    fn has_prev_sees_prev_srt() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache::new(dir.path().to_path_buf());
        let vd = c.video_dir_of("abcdefghijk");
        fs::create_dir_all(&vd).unwrap();
        assert!(!c.has_prev("abcdefghijk", "tr"));
        fs::write(vd.join("tr.prev.srt"), b"x").unwrap();
        assert!(c.has_prev("abcdefghijk", "tr"));
        assert!(!c.has_prev("abcdefghijk", "en"));
    }

    #[test]
    fn thumbnail_write_never_recreates_a_deleted_video() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache::new(dir.path().to_path_buf());
        let dest = c.thumb_path("abcdefghijk");
        // Folder gone (deleted while the image was on its way): nothing appears.
        write_thumbnail(&dest, b"jpg", true).unwrap();
        assert!(!c.video_dir_of("abcdefghijk").exists());
        // Folder without meta.json: still a no-op.
        fs::create_dir_all(c.video_dir_of("abcdefghijk")).unwrap();
        write_thumbnail(&dest, b"jpg", true).unwrap();
        assert!(!dest.exists());
        // A live video gets its thumbnail.
        c.write_meta("abcdefghijk", "t", "s", "tr", None).unwrap();
        write_thumbnail(&dest, b"jpg", true).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"jpg");
        drop(dir);
    }

    #[test]
    fn listing_precomputes_restorable_languages() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache::new(dir.path().to_path_buf());
        let vd = c.video_dir_of("abcdefghijk");
        fs::create_dir_all(&vd).unwrap();
        fs::write(vd.join("tr.srt"), "x").unwrap();
        fs::write(vd.join("tr.prev.srt"), "y").unwrap();
        fs::write(vd.join("en.srt"), "z").unwrap();
        let l = c.listing().unwrap();
        assert_eq!(l[0].prev_langs, ["tr"]);
        assert_eq!(l[0].langs.len(), 2);
    }

    #[tokio::test]
    async fn thumbnail_rejects_oversize() {
        use wiremock::matchers::method;
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![0u8; 600 * 1024]))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("thumb.jpg");
        assert!(
            fetch_thumbnail_from(&server.uri(), "abcdefghijk", &dest)
                .await
                .is_err()
        );
        assert!(!dest.exists());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn thumbnail_redirect_and_error_status_fail() {
        use wiremock::matchers::method;
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("thumb.jpg");
        for resp in [
            ResponseTemplate::new(302).insert_header("location", "http://127.0.0.1:1/x"),
            ResponseTemplate::new(404),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .respond_with(resp)
                .mount(&server)
                .await;
            assert!(
                fetch_thumbnail_from(&server.uri(), "abcdefghijk", &dest)
                    .await
                    .is_err()
            );
            assert!(!dest.exists());
        }
    }

    #[tokio::test]
    async fn thumbnail_ok_and_bad_id() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/vi/abcdefghijk/mqdefault.jpg"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![7u8; 1000]))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("thumb.jpg");
        fetch_thumbnail_from(&server.uri(), "abcdefghijk", &dest)
            .await
            .unwrap();
        assert_eq!(fs::read(&dest).unwrap().len(), 1000);
        assert!(
            fetch_thumbnail_from(&server.uri(), "../etc/passwd", &dest)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn thumbnail_falls_back_to_mq() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let dir = tempfile::tempdir().unwrap();
        // No hq720 on this video: 404 there, the old size is taken.
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/vi/abcdefghijk/mqdefault.jpg"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![3u8; 500]))
            .mount(&server)
            .await;
        let dest = dir.path().join("a.jpg");
        fetch_thumbnail_from(&server.uri(), "abcdefghijk", &dest)
            .await
            .unwrap();
        assert_eq!(fs::read(&dest).unwrap().len(), 500);
        let paths: Vec<String> = server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .map(|r| r.url.path().to_string())
            .collect();
        assert_eq!(
            paths,
            ["/vi/abcdefghijk/hq720.jpg", "/vi/abcdefghijk/mqdefault.jpg"]
        );
        // With hq720 present, the old size is never asked for.
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/vi/abcdefghijk/hq720.jpg"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![9u8; 700]))
            .mount(&server)
            .await;
        let dest = dir.path().join("b.jpg");
        fetch_thumbnail_from(&server.uri(), "abcdefghijk", &dest)
            .await
            .unwrap();
        assert_eq!(fs::read(&dest).unwrap().len(), 700);
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
        // An oversize hq720 is a failure, not a reason to fall back.
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![0u8; 600 * 1024]))
            .mount(&server)
            .await;
        let dest = dir.path().join("c.jpg");
        assert!(
            fetch_thumbnail_from(&server.uri(), "abcdefghijk", &dest)
                .await
                .is_err()
        );
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }

    #[test]
    fn old_meta_without_channel_reads() {
        let m: Meta =
            serde_json::from_str(r#"{"title":"t","source":"s","created":1,"updated":2}"#).unwrap();
        assert_eq!(
            (m.channel_name, m.channel_url, m.channel_avatar),
            (None, None, None)
        );
    }

    #[test]
    fn set_channel_does_not_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache::new(dir.path().to_path_buf());
        c.write_meta("abcdefghijk", "t", "s", "tr", None).unwrap();
        c.set_channel("abcdefghijk", Some("A"), None).unwrap();
        c.set_channel(
            "abcdefghijk",
            Some("B"),
            Some("https://www.youtube.com/channel/UC1"),
        )
        .unwrap();
        let m = c.read_meta("abcdefghijk").unwrap();
        assert_eq!(m.channel_name.as_deref(), Some("A"));
        assert_eq!(
            m.channel_url.as_deref(),
            Some("https://www.youtube.com/channel/UC1")
        );
    }

    #[test]
    fn channel_url_must_be_youtube_https() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache::new(dir.path().to_path_buf());
        for (i, bad) in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "http://www.youtube.com/channel/UC1",
            "https://evil.example/channel/UC1",
            "https://www.youtube.com.evil.example/channel/UC1",
        ]
        .iter()
        .enumerate()
        {
            let id = format!("abcdefghij{i}");
            c.write_meta(&id, "t", "s", "tr", None).unwrap();
            c.set_channel(&id, Some("A"), Some(bad)).unwrap();
            assert_eq!(c.read_meta(&id).unwrap().channel_url, None, "{bad}");
        }
        c.write_meta("abcdefghijk", "t", "s", "tr", None).unwrap();
        c.set_channel(
            "abcdefghijk",
            None,
            Some("https://m.youtube.com/channel/UC1"),
        )
        .unwrap();
        assert!(c.read_meta("abcdefghijk").unwrap().channel_url.is_some());
    }

    #[test]
    fn channel_id_and_avatar_pick() {
        assert_eq!(
            channel_id_from_url("https://www.youtube.com/channel/UC1_a-b/videos"),
            Some("UC1_a-b")
        );
        assert_eq!(channel_id_from_url("https://www.youtube.com/@x"), None);
        let t = |w: u32| -> rustypipe::model::Thumbnail {
            serde_json::from_value(
                serde_json::json!({"url": format!("u{w}"), "width": w, "height": w}),
            )
            .unwrap()
        };
        assert_eq!(pick_avatar(&[t(88), t(48), t(176)]), Some("u48"));
        assert_eq!(pick_avatar(&[t(32), t(16)]), Some("u32"));
        assert_eq!(pick_avatar(&[]), None);
    }

    #[test]
    fn listing_has_channel_avatar_only_when_file_exists() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache::new(dir.path().to_path_buf());
        c.write_meta("abcdefghijk", "t", "s", "tr", None).unwrap();
        c.set_channel(
            "abcdefghijk",
            Some("A"),
            Some("https://www.youtube.com/channel/UC1"),
        )
        .unwrap();
        c.set_channel_avatar("abcdefghijk").unwrap();
        assert_eq!(c.listing().unwrap()[0].channel_avatar, None);
        fs::write(c.channel_avatar_path("abcdefghijk"), b"x").unwrap();
        let l = &c.listing().unwrap()[0];
        assert_eq!(l.channel_avatar, Some(c.channel_avatar_path("abcdefghijk")));
        assert_eq!(l.channel_name.as_deref(), Some("A"));
    }

    #[tokio::test]
    async fn avatar_not_written_after_video_deleted() {
        use wiremock::matchers::method;
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![7u8; 100]))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("gone").join("channel.jpg");
        download_image(&server.uri(), &dest, true).await.unwrap();
        assert!(!dest.exists());
        assert!(!dest.parent().unwrap().exists());
        // Folder without meta.json counts as deleted too.
        fs::create_dir(dir.path().join("gone")).unwrap();
        download_image(&server.uri(), &dest, true).await.unwrap();
        assert!(!dest.exists());
        fs::write(dir.path().join("gone").join("meta.json"), b"{}").unwrap();
        download_image(&server.uri(), &dest, true).await.unwrap();
        assert_eq!(fs::read(&dest).unwrap().len(), 100);
    }

    fn job(seq: i64) -> JobMeta {
        JobMeta {
            state: JobState::Queued,
            lang: "tr".into(),
            from: None,
            pin_model: None,
            seq,
            error: None,
        }
    }

    #[test]
    fn old_meta_without_job_reads() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path().to_path_buf());
        let p = cache.meta_path("abcdefghijk");
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(
            &p,
            r#"{"title":"t","source":"s","created":1,"updated":2,"kinds":{"tr":"auto"},"position_secs":7}"#,
        )
        .unwrap();
        let m = cache.read_meta("abcdefghijk").unwrap();
        assert!(m.job.is_none());
        assert!(m.covered_secs.is_empty());
        assert_eq!(m.position_secs, 7);
    }

    #[test]
    fn update_meta_missing_is_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path().to_path_buf());
        let e = cache.update_meta("abcdefghijk", |_| {}).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn meta_updates_do_not_lose_fields() {
        use std::sync::{Arc, Barrier};
        let dir = tempfile::tempdir().unwrap();
        let cache = Arc::new(Cache::new(dir.path().to_path_buf()));
        cache
            .write_meta("abcdefghijk", "t", "s", "tr", None)
            .unwrap();
        let barrier = Arc::new(Barrier::new(3));
        let mut hs = Vec::new();
        for who in 0..3u64 {
            let (c, b) = (cache.clone(), barrier.clone());
            hs.push(std::thread::spawn(move || {
                for i in 1..=50u64 {
                    b.wait();
                    match who {
                        0 => c.set_position("abcdefghijk", i).unwrap(),
                        1 => c.set_coverage("abcdefghijk", "tr", i).unwrap(),
                        _ => c.set_job("abcdefghijk", Some(job(i as i64))).unwrap(),
                    }
                }
            }));
        }
        for h in hs {
            h.join().unwrap();
        }
        let m = cache.read_meta("abcdefghijk").unwrap();
        assert_eq!(m.position_secs, 50);
        assert_eq!(m.covered_secs.get("tr"), Some(&50));
        assert_eq!(m.job.unwrap().seq, 50);
    }

    #[test]
    fn write_meta_keeps_job() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path().to_path_buf());
        cache
            .write_meta("abcdefghijk", "t", "s", "tr", None)
            .unwrap();
        cache.set_job("abcdefghijk", Some(job(3))).unwrap();
        cache.set_coverage("abcdefghijk", "tr", 42).unwrap();
        cache
            .write_meta("abcdefghijk", "t2", "s2", "tr", Some("auto"))
            .unwrap();
        let m = cache.read_meta("abcdefghijk").unwrap();
        assert_eq!(m.title, "t2");
        assert_eq!(m.job.unwrap().seq, 3);
        assert_eq!(m.covered_secs.get("tr"), Some(&42));
    }

    #[test]
    fn listing_exposes_job_and_coverage() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path().to_path_buf());
        cache
            .write_meta("abcdefghijk", "t", "s", "tr", None)
            .unwrap();
        cache.set_job("abcdefghijk", Some(job(1))).unwrap();
        cache.set_coverage("abcdefghijk", "tr", 9).unwrap();
        let l = cache.listing().unwrap();
        let l = l.iter().find(|l| l.id == "abcdefghijk").unwrap();
        assert_eq!(l.job.as_ref().unwrap().state, JobState::Queued);
        assert_eq!(l.covered_secs.get("tr"), Some(&9));
    }

    #[test]
    fn rm_lang_clears_its_coverage_and_job() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path().to_path_buf());
        cache
            .write_meta("abcdefghijk", "t", "s", "tr", Some("auto"))
            .unwrap();
        cache
            .write_meta("abcdefghijk", "t", "s", "de", Some("auto"))
            .unwrap();
        cache.set_coverage("abcdefghijk", "tr", 5).unwrap();
        cache.set_coverage("abcdefghijk", "de", 6).unwrap();
        cache.set_job("abcdefghijk", Some(job(1))).unwrap();
        fs::write(cache.srt_path("abcdefghijk", "tr"), "x").unwrap();
        cache.rm("abcdefghijk", Some("tr")).unwrap();
        let m = cache.read_meta("abcdefghijk").unwrap();
        assert!(m.job.is_none());
        assert!(!m.covered_secs.contains_key("tr"));
        assert!(!m.kinds.contains_key("tr"));
        assert_eq!(m.covered_secs.get("de"), Some(&6));
        assert!(m.kinds.contains_key("de"));
    }

    fn tmp_cache() -> (tempfile::TempDir, Cache) {
        let d = tempfile::tempdir().unwrap();
        let c = Cache::new(d.path().to_path_buf());
        (d, c)
    }

    #[test]
    fn backfill_details_fills_only_empty_fields() {
        let (_d, c) = tmp_cache();
        c.write_meta("abcdefghijk", "t", "s", "tr", None).unwrap();
        c.set_duration("abcdefghijk", 100).unwrap();
        let url = "https://www.youtube.com/channel/UCabc";
        c.backfill_details("abcdefghijk", Some("Kanal"), Some(url), Some(999))
            .unwrap();
        let m = c.read_meta("abcdefghijk").unwrap();
        assert_eq!(m.channel_name.as_deref(), Some("Kanal"));
        assert_eq!(m.channel_url.as_deref(), Some(url));
        assert_eq!(m.duration_secs, Some(100), "an existing length stays");
        // Second call never overwrites; a bad link and a zero length are dropped.
        c.backfill_details("abcdefghijk", Some("Başka"), Some("http://x"), Some(5))
            .unwrap();
        let m = c.read_meta("abcdefghijk").unwrap();
        assert_eq!(m.channel_name.as_deref(), Some("Kanal"));
        let (_d2, c2) = tmp_cache();
        c2.write_meta("abcdefghijk", "t", "s", "tr", None).unwrap();
        c2.backfill_details("abcdefghijk", None, Some("http://x"), Some(0))
            .unwrap();
        let m = c2.read_meta("abcdefghijk").unwrap();
        assert_eq!((m.channel_url, m.duration_secs), (None, None));
    }

    #[test]
    fn backfill_details_does_not_recreate_a_deleted_video() {
        let (_d, c) = tmp_cache();
        let e = c
            .backfill_details("abcdefghijk", Some("K"), None, Some(5))
            .unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
        assert!(!c.video_dir_of("abcdefghijk").exists());
    }

    /// Diagnosis (b): a meta that names the channel (as TechHut's did) reaches
    /// the listing row the card draws from, with name and link.
    #[test]
    fn channel_from_meta_reaches_the_listing() {
        let (_d, c) = tmp_cache();
        c.write_meta("jxU7z2aK_44", "t", "s", "tr", Some("mixed"))
            .unwrap();
        c.set_channel(
            "jxU7z2aK_44",
            Some("TechHut"),
            Some("https://www.youtube.com/channel/UCjSEJkpGbcZhvo0lr-44X_w"),
        )
        .unwrap();
        let row = c.listing().unwrap().into_iter().next().unwrap();
        assert_eq!(row.channel_name.as_deref(), Some("TechHut"));
        assert!(row.channel_url.is_some());
        assert!(row.channel_avatar.is_none(), "no photo until it is fetched");
    }
}
