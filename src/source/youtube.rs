//! YouTube caption track discovery via `yt-dlp -J` metadata.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::Deserialize;

use super::SourceError;
use super::auth::YoutubeAuth;
use crate::cue::Origin;

/// The 11-character video id of a `watch?v=`, `youtu.be/`, `shorts/`,
/// `embed/` or `live/` link; no network. `None` for anything else.
pub fn video_id_from_url(input: &str) -> Option<String> {
    let rest = input
        .trim()
        .strip_prefix("https://")
        .or_else(|| input.trim().strip_prefix("http://"))?;
    let (host, path_q) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let path_q = path_q.split('#').next().unwrap_or("");
    let (path, query) = path_q.split_once('?').unwrap_or((path_q, ""));
    let candidate = match host {
        "youtu.be" => path.split('/').next().unwrap_or("").to_string(),
        "youtube.com" | "m.youtube.com" | "music.youtube.com" => {
            let mut parts = path.split('/');
            match parts.next().unwrap_or("") {
                "watch" => query
                    .split('&')
                    .find_map(|kv| kv.strip_prefix("v="))
                    .unwrap_or("")
                    .to_string(),
                "shorts" | "embed" | "live" => parts.next().unwrap_or("").to_string(),
                _ => return None,
            }
        }
        _ => return None,
    };
    let ok = candidate.len() == 11
        && candidate
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    ok.then_some(candidate)
}

#[derive(Clone, Debug, Deserialize)]
pub struct Track {
    pub ext: String,
    pub url: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct VideoInfo {
    pub id: String,
    pub title: String,
    /// Length in seconds, when yt-dlp reports it.
    #[serde(default)]
    pub duration: Option<f64>,
    #[serde(default)]
    pub subtitles: BTreeMap<String, Vec<Track>>,
    #[serde(default)]
    pub automatic_captions: BTreeMap<String, Vec<Track>>,
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub uploader: Option<String>,
    #[serde(default)]
    pub channel_id: Option<String>,
    #[serde(default)]
    pub channel_url: Option<String>,
}

impl VideoInfo {
    /// The channel's name (`channel`, else `uploader`).
    pub fn channel_name(&self) -> Option<&str> {
        [&self.channel, &self.uploader]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .find(|n| !n.is_empty())
    }

    /// The channel's link (`channel_url`, else built from `channel_id`).
    pub fn channel_link(&self) -> Option<String> {
        self.channel_url
            .as_deref()
            .filter(|u| !u.is_empty())
            .map(str::to_string)
            .or_else(|| {
                self.channel_id
                    .as_deref()
                    .filter(|i| !i.is_empty())
                    .map(|i| format!("https://www.youtube.com/channel/{i}"))
            })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrackChoice {
    Ready {
        lang: String,
        url: String,
    },
    Translate {
        lang: String,
        url: String,
        origin: Origin,
    },
}

pub fn parse_info(json: &str) -> Result<VideoInfo, SourceError> {
    serde_json::from_str(json).map_err(|e| SourceError::BadInfo(e.to_string()))
}

fn lang_matches(key: &str, lang: &str) -> bool {
    key == lang
        || key
            .strip_prefix(lang)
            .is_some_and(|rest| rest.starts_with('-'))
}

fn vtt_url(tracks: &[Track]) -> Option<&str> {
    tracks
        .iter()
        .find(|t| t.ext == "vtt")
        .map(|t| t.url.as_str())
}

fn find_manual(map: &BTreeMap<String, Vec<Track>>, lang: &str) -> Option<(String, String)> {
    map.iter()
        .filter(|(k, _)| lang_matches(k, lang))
        .find_map(|(k, v)| vtt_url(v).map(|u| (k.clone(), u.to_string())))
}

pub fn select_track(info: &VideoInfo, source_lang: &str, target_lang: &str) -> Option<TrackChoice> {
    if let Some((lang, url)) = find_manual(&info.subtitles, target_lang) {
        return Some(TrackChoice::Ready { lang, url });
    }
    if let Some((lang, url)) = find_manual(&info.subtitles, source_lang) {
        return Some(TrackChoice::Translate {
            lang,
            url,
            origin: Origin::Channel,
        });
    }
    let auto = &info.automatic_captions;
    let orig_key = format!("{source_lang}-orig");
    let picked = auto
        .get(&orig_key)
        .and_then(|v| vtt_url(v))
        .map(|u| (orig_key.clone(), u.to_string()))
        .or_else(|| {
            auto.get(source_lang)
                .and_then(|v| {
                    v.iter()
                        .find(|t| t.ext == "vtt" && !t.url.contains("tlang="))
                })
                .map(|t| (source_lang.to_string(), t.url.clone()))
        });
    picked.map(|(lang, url)| TrackChoice::Translate {
        lang,
        url,
        origin: Origin::Auto,
    })
}

/// `yt-dlp` arguments for the metadata lookup. The `--` keeps a URL that
/// starts with `-` from being read as an option (`--exec` ...).
/// The session's cookie arguments come before the `--`.
pub(crate) fn info_args(url: &str, auth: &YoutubeAuth) -> Vec<String> {
    let mut a: Vec<String> = ["-J", "--skip-download", "--no-warnings"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    a.extend(auth.ytdlp_args());
    a.push("--".into());
    a.push(url.into());
    a
}

/// Caption tracks as `(url, lang, auto_generated)`, the shape rustypipe reports.
pub(crate) type RawSub = (String, String, bool);

/// Maps rustypipe player data into the yt-dlp shaped [`VideoInfo`]: manual
/// tracks go under `subtitles`; auto tracks (original language only) go under
/// `<lang>-orig` so `select_track` treats them like yt-dlp's.
pub(crate) fn info_from_parts(id: &str, title: &str, duration: u32, subs: &[RawSub]) -> VideoInfo {
    let mut info = VideoInfo {
        id: id.to_string(),
        title: title.to_string(),
        duration: (duration > 0).then_some(f64::from(duration)),
        subtitles: BTreeMap::new(),
        automatic_captions: BTreeMap::new(),
        ..VideoInfo::default()
    };
    for (url, lang, auto) in subs {
        let sep = if url.contains('?') { '&' } else { '?' };
        let track = Track {
            ext: "vtt".into(),
            url: format!("{url}{sep}fmt=vtt"),
        };
        if *auto {
            info.automatic_captions
                .entry(format!("{lang}-orig"))
                .or_default()
                .push(track);
        } else {
            info.subtitles.entry(lang.clone()).or_default().push(track);
        }
    }
    info
}

fn debug_on() -> bool {
    std::env::var_os("CHEVREN_DEBUG").is_some()
}

/// Where rustypipe keeps its cache file (never the working directory);
/// created here because rustypipe does not create it itself.
fn rustypipe_dir() -> std::path::PathBuf {
    crate::cache::Cache::new(crate::cache::Cache::default_root()).rustypipe_dir()
}

async fn rustypipe_info(video_id: &str) -> Result<VideoInfo, String> {
    let rp = rustypipe::client::RustyPipe::builder()
        .storage_dir(rustypipe_dir())
        .build()
        .map_err(|e| e.to_string())?;
    let p = tokio::time::timeout(Duration::from_secs(15), rp.query().player(video_id))
        .await
        .map_err(|_| "timeout".to_string())?
        .map_err(|e| e.to_string())?;
    let subs: Vec<RawSub> = p
        .subtitles
        .iter()
        .map(|s| (s.url.clone(), s.lang.clone(), s.auto_generated))
        .collect();
    let mut info = info_from_parts(
        &p.details.id,
        p.details.name.as_deref().unwrap_or(""),
        p.details.duration,
        &subs,
    );
    info.channel = p.details.channel_name.clone();
    if !p.details.channel_id.is_empty() {
        info.channel_url = Some(format!(
            "https://www.youtube.com/channel/{}",
            p.details.channel_id
        ));
        info.channel_id = Some(p.details.channel_id.clone());
    }
    Ok(info)
}

/// What the library backfills for an older cache entry: the channel and the
/// length. Each part may be missing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VideoDetails {
    pub channel_name: Option<String>,
    pub channel_url: Option<String>,
    pub duration_secs: Option<u64>,
}

/// Maps rustypipe player data to [`VideoDetails`]: empty names and ids and a
/// zero length count as missing; the link is built from the channel id.
pub(crate) fn details_from_parts(
    channel_name: Option<&str>,
    channel_id: &str,
    duration: u32,
) -> VideoDetails {
    // A channel id that does not look like one is dropped with its name: the
    // pair is only worth keeping when the link can be built.
    let ok = valid_channel_id(channel_id);
    VideoDetails {
        channel_name: channel_name
            .filter(|n| ok && !n.is_empty())
            .map(str::to_string),
        channel_url: ok.then(|| format!("https://www.youtube.com/channel/{channel_id}")),
        duration_secs: (duration > 0).then_some(u64::from(duration)),
    }
}

/// Why a details lookup failed: the connection (worth stopping for when it
/// repeats) or this one video (deleted, private, age-restricted...).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetailsError {
    Network(String),
    Unavailable(String),
}

/// A channel id as YouTube writes it: short, letters, digits, `_` and `-`.
fn valid_channel_id(id: &str) -> bool {
    (2..=64).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Whether a rustypipe error is about this video alone.
fn video_unavailable(e: &rustypipe::error::Error) -> bool {
    use rustypipe::error::{Error, ExtractionError, UnavailabilityReason as R};
    match e {
        Error::Extraction(ExtractionError::NotFound { .. }) => true,
        Error::Extraction(ExtractionError::Unavailable { reason, .. }) => matches!(
            reason,
            R::AgeRestricted
                | R::Deleted
                | R::Geoblocked
                | R::Private
                | R::Paid
                | R::Premium
                | R::MembersOnly
                | R::OfflineLivestream
        ),
        _ => false,
    }
}

/// Channel and length of one video in a single rustypipe request (15 s limit).
/// The id must be an 11-character video id.
pub async fn video_details(id: &str) -> Result<VideoDetails, DetailsError> {
    if !crate::link::is_video_id(id) {
        return Err(DetailsError::Unavailable("bad video id".to_string()));
    }
    let net = |e: String| DetailsError::Network(e);
    let rp = rustypipe::client::RustyPipe::builder()
        .storage_dir(rustypipe_dir())
        .build()
        .map_err(|e| net(e.to_string()))?;
    let p = tokio::time::timeout(Duration::from_secs(15), rp.query().player(id))
        .await
        .map_err(|_| net("timeout".to_string()))?
        .map_err(|e| {
            if video_unavailable(&e) {
                DetailsError::Unavailable(e.to_string())
            } else {
                net(e.to_string())
            }
        })?;
    Ok(details_from_parts(
        p.details.channel_name.as_deref(),
        &p.details.channel_id,
        p.details.duration,
    ))
}

/// Video info: rustypipe first (about 0.2 s), `yt-dlp -J` (about 3 s) when
/// that fails or the link carries no recognisable video id.
pub async fn fetch_info(url: &str) -> Result<VideoInfo, SourceError> {
    if let Some(id) = video_id_from_url(url) {
        match rustypipe_info(&id).await {
            Ok(info) => return Ok(info),
            Err(e) => {
                if debug_on() {
                    eprintln!("[chevren] rustypipe failed, falling back to yt-dlp: {e}");
                }
            }
        }
    }
    fetch_info_ytdlp(url).await
}

pub async fn fetch_info_ytdlp(url: &str) -> Result<VideoInfo, SourceError> {
    let auth = super::auth::current();
    let out = tokio::process::Command::new("yt-dlp")
        .args(info_args(url, &auth))
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                SourceError::YtDlpMissing
            } else {
                SourceError::YtDlpFailed(e.to_string())
            }
        })?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        if super::auth::is_sign_in_block(&stderr) {
            return Err(SourceError::SignInRequired);
        }
        return Err(SourceError::YtDlpFailed(super::auth::scrub(&stderr, &auth)));
    }
    parse_info(&String::from_utf8_lossy(&out.stdout))
}

pub async fn fetch_text(url: &str) -> Result<String, SourceError> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| SourceError::Fetch(e.to_string()))?;
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| SourceError::Fetch(e.to_string()))?;
    if !resp.status().is_success() {
        return Err(SourceError::Fetch(format!("HTTP {}", resp.status())));
    }
    resp.text()
        .await
        .map_err(|e| SourceError::Fetch(e.to_string()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn details_from_parts_maps_missing_parts() {
        let d = details_from_parts(Some("TechHut"), "UCjSEJkpGbcZhvo0lr-44X_w", 828);
        assert_eq!(d.channel_name.as_deref(), Some("TechHut"));
        assert_eq!(
            d.channel_url.as_deref(),
            Some("https://www.youtube.com/channel/UCjSEJkpGbcZhvo0lr-44X_w")
        );
        assert_eq!(d.duration_secs, Some(828));
        assert_eq!(details_from_parts(Some(""), "", 0), VideoDetails::default());
        assert_eq!(details_from_parts(None, "", 5).duration_secs, Some(5));
        // An id that is not a channel id never reaches the link (nor its name).
        for bad in ["a/b", "x?y=1", "UC abc", "u", &"a".repeat(65)] {
            let d = details_from_parts(Some("K"), bad, 7);
            assert_eq!((d.channel_name, d.channel_url), (None, None), "{bad}");
            assert_eq!(d.duration_secs, Some(7));
        }
    }

    #[test]
    fn url_to_id_parses_the_common_shapes() {
        let id = Some("dQw4w9WgXcQ".to_string());
        for u in [
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtube.com/watch?feature=x&v=dQw4w9WgXcQ&t=30",
            "https://m.youtube.com/watch?v=dQw4w9WgXcQ#t=1",
            "https://youtu.be/dQw4w9WgXcQ?t=5",
            "https://www.youtube.com/shorts/dQw4w9WgXcQ",
            "https://www.youtube.com/embed/dQw4w9WgXcQ",
            "http://youtu.be/dQw4w9WgXcQ",
        ] {
            assert_eq!(super::video_id_from_url(u), id, "{u}");
        }
        for u in [
            "dQw4w9WgXcQ",
            "https://example.com/watch?v=dQw4w9WgXcQ",
            "https://evil.com/youtu.be/dQw4w9WgXcQ",
            "https://www.youtube.com/watch?v=short",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ%2F..",
            "https://www.youtube.com/playlist?list=PL1234567890",
            "",
        ] {
            assert_eq!(super::video_id_from_url(u), None, "{u}");
        }
    }

    use super::*;

    const FIXTURE: &str = include_str!("../../tests/fixtures/ytdlp_info.json");

    #[test]
    fn parse_info_reads_channel_fields() {
        let j = r#"{"id":"x","title":"t","channel":"Veritasium","channel_id":"UCHnyfMqiRRG1u-2MsSQLbXA","channel_url":"https://www.youtube.com/channel/UCHnyfMqiRRG1u-2MsSQLbXA"}"#;
        let i = parse_info(j).unwrap();
        assert_eq!(i.channel_name(), Some("Veritasium"));
        assert_eq!(
            i.channel_link().as_deref(),
            Some("https://www.youtube.com/channel/UCHnyfMqiRRG1u-2MsSQLbXA")
        );
    }

    #[test]
    fn uploader_and_id_fallbacks() {
        let i = parse_info(r#"{"id":"x","title":"t","uploader":"U","channel_id":"UC1"}"#).unwrap();
        assert_eq!(i.channel_name(), Some("U"));
        assert_eq!(
            i.channel_link().as_deref(),
            Some("https://www.youtube.com/channel/UC1")
        );
    }

    fn info() -> VideoInfo {
        parse_info(FIXTURE).unwrap()
    }

    fn vtt(url: &str) -> Vec<Track> {
        vec![Track {
            ext: "vtt".into(),
            url: url.into(),
        }]
    }

    #[test]
    fn info_args_put_the_url_after_double_dash() {
        let a = info_args("--exec=touch /tmp/x", &YoutubeAuth::Off);
        assert_eq!(a[a.len() - 2], "--");
        assert_eq!(a.last().unwrap(), "--exec=touch /tmp/x");
    }

    #[test]
    fn browser_args_go_before_double_dash() {
        let auth = YoutubeAuth::Browser {
            browser: "firefox".into(),
            profile: Some("/h/.config/zen/a.Default".into()),
            label: "Zen".into(),
        };
        assert_eq!(
            info_args("--exec=x", &auth),
            [
                "-J",
                "--skip-download",
                "--no-warnings",
                "--cookies-from-browser",
                "firefox:/h/.config/zen/a.Default",
                "--",
                "--exec=x"
            ]
        );
        assert_eq!(
            info_args("u", &YoutubeAuth::Off),
            ["-J", "--skip-download", "--no-warnings", "--", "u"]
        );
    }

    #[test]
    fn parse_info_reads_tracks() {
        let i = info();
        assert_eq!(i.id, "dQw4w9WgXcQ");
        assert_eq!(i.title, "Sample Video");
        assert_eq!(i.subtitles.len(), 1);
        assert_eq!(i.subtitles["en-US"].len(), 2);
        assert_eq!(i.automatic_captions.len(), 3);
    }

    #[test]
    fn manual_source_lang_is_translated() {
        match select_track(&info(), "en", "tr") {
            Some(TrackChoice::Translate { lang, url, origin }) => {
                assert_eq!(lang, "en-US");
                assert!(url.contains("fmt=vtt"));
                assert!(url.contains("lang=en-US"));
                assert_eq!(origin, Origin::Channel);
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn manual_target_lang_is_ready() {
        let mut i = info();
        i.subtitles
            .insert("tr".into(), vtt("https://x.test/tr.vtt"));
        assert_eq!(
            select_track(&i, "en", "tr"),
            Some(TrackChoice::Ready {
                lang: "tr".into(),
                url: "https://x.test/tr.vtt".into()
            })
        );
    }

    #[test]
    fn auto_prefers_orig_and_ignores_tlang() {
        let mut i = info();
        i.subtitles.clear();
        match select_track(&i, "en", "tr") {
            Some(TrackChoice::Translate { lang, origin, .. }) => {
                assert_eq!(lang, "en-orig");
                assert_eq!(origin, Origin::Auto);
            }
            other => panic!("unexpected: {other:?}"),
        }
        assert_eq!(select_track(&i, "tr", "en"), None);
    }

    #[test]
    fn auto_falls_back_to_plain_source_key() {
        let mut i = info();
        i.subtitles.clear();
        i.automatic_captions.remove("en-orig");
        match select_track(&i, "en", "tr") {
            Some(TrackChoice::Translate { lang, .. }) => assert_eq!(lang, "en"),
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn no_tracks_returns_none() {
        let mut i = info();
        i.subtitles.clear();
        i.automatic_captions.clear();
        assert_eq!(select_track(&i, "en", "tr"), None);
    }

    #[test]
    fn rustypipe_tracks_map_to_ytdlp_shape() {
        let subs: Vec<RawSub> = vec![
            ("https://y.test/t?lang=en".into(), "en".into(), false),
            (
                "https://y.test/t?lang=en&kind=asr".into(),
                "en".into(),
                true,
            ),
            ("https://y.test/plain".into(), "de".into(), false),
        ];
        let i = info_from_parts("abcdefghijk", "T", 90, &subs);
        assert_eq!(i.duration, Some(90.0));
        assert_eq!(i.subtitles["en"][0].url, "https://y.test/t?lang=en&fmt=vtt");
        assert_eq!(i.subtitles["de"][0].url, "https://y.test/plain?fmt=vtt");
        assert_eq!(i.automatic_captions["en-orig"][0].ext, "vtt");
        match select_track(&i, "en", "tr") {
            Some(TrackChoice::Translate { origin, .. }) => assert_eq!(origin, Origin::Channel),
            other => panic!("unexpected: {other:?}"),
        }
        let only_auto = info_from_parts("abcdefghijk", "T", 0, &subs[1..2]);
        assert_eq!(only_auto.duration, None);
        match select_track(&only_auto, "en", "tr") {
            Some(TrackChoice::Translate { lang, origin, .. }) => {
                assert_eq!(lang, "en-orig");
                assert_eq!(origin, Origin::Auto);
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    /// Real network: rustypipe's `&fmt=vtt` output parses and cleans.
    /// `cargo test -- --ignored rustypipe_vtt_parses`
    #[tokio::test]
    #[ignore]
    async fn rustypipe_vtt_parses() {
        use crate::subtitle::vtt::{clean_auto, parse_vtt};
        let dir = tempfile::tempdir().unwrap();
        let rp = rustypipe::client::RustyPipe::builder()
            .storage_dir(dir.path())
            .build()
            .unwrap();
        // RHUbOjmO7nw: auto captions; dQw4w9WgXcQ: manual captions.
        for (id, auto) in [("RHUbOjmO7nw", true), ("dQw4w9WgXcQ", false)] {
            let p = rp.query().player(id).await.unwrap();
            let s = p
                .subtitles
                .iter()
                .find(|s| s.auto_generated == auto)
                .unwrap_or_else(|| panic!("{id}: no track with auto={auto}"));
            let body = fetch_text(&format!("{}&fmt=vtt", s.url)).await.unwrap();
            assert!(body.starts_with("WEBVTT"), "{id}");
            let origin = if auto { Origin::Auto } else { Origin::Channel };
            let mut cues = parse_vtt(&body, origin).unwrap();
            assert!(!cues.is_empty(), "{id}");
            if auto {
                cues = clean_auto(cues);
            }
            assert!(cues.len() > 5, "{id}");
            assert!(cues.iter().all(|c| !c.text.trim().is_empty()), "{id}");
            eprintln!("{id}: {} cues, first: {:?}", cues.len(), cues[0].text);
        }
    }
}
