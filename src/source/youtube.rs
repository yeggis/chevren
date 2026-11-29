//! YouTube caption track discovery via `yt-dlp -J` metadata.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::Deserialize;

use super::SourceError;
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

#[derive(Clone, Debug, Deserialize)]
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
pub(crate) fn info_args(url: &str) -> Vec<String> {
    ["-J", "--skip-download", "--no-warnings", "--", url]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

pub async fn fetch_info(url: &str) -> Result<VideoInfo, SourceError> {
    let out = tokio::process::Command::new("yt-dlp")
        .args(info_args(url))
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
        return Err(SourceError::YtDlpFailed(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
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
        let a = info_args("--exec=touch /tmp/x");
        assert_eq!(a[a.len() - 2], "--");
        assert_eq!(a.last().unwrap(), "--exec=touch /tmp/x");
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
}
