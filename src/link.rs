//! Links that reach chevren from outside: `chevren://open?v=ID&t=SEC` handed
//! over by the browser, and YouTube URLs seen on the clipboard. Both come from
//! untrusted places, so parsing is strict and the result is rebuilt from
//! validated parts (never the raw input).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::messages;
use crate::source::youtube::video_id_from_url;

/// Longest accepted `chevren://` link.
const MAX_LINK_LEN: usize = 200;
/// Largest accepted start time: one day.
const MAX_START_SECS: u64 = 86_400;
/// Longest clipboard text looked at.
const MAX_CLIPBOARD_LEN: usize = 300;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenRequest {
    /// Canonical watch URL rebuilt from the validated id.
    pub url: String,
    pub start_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LinkError {
    #[error("{}", messages::ERR_LINK_TOO_LONG)]
    TooLong,
    #[error("{}", messages::ERR_LINK_SHAPE)]
    Shape,
    #[error("{}", messages::err_link_param(.0))]
    Param(String),
    #[error("{}", messages::ERR_LINK_ID)]
    BadId,
    #[error("{}", messages::ERR_LINK_TIME)]
    BadTime,
}

pub fn is_chevren_link(input: &str) -> bool {
    input.starts_with("chevren://")
}

fn is_video_id(s: &str) -> bool {
    s.len() == 11
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn watch_url(id: &str) -> String {
    format!("https://www.youtube.com/watch?v={id}")
}

/// Validates `chevren://open?v=<11-char id>[&t=<0..=86400>]`. Anything else
/// (other host, other or repeated parameter, escapes, odd characters) is
/// rejected.
pub fn parse_chevren_url(input: &str) -> Result<OpenRequest, LinkError> {
    if input.len() > MAX_LINK_LEN {
        return Err(LinkError::TooLong);
    }
    let rest = input.strip_prefix("chevren://").ok_or(LinkError::Shape)?;
    let (target, query) = rest.split_once('?').ok_or(LinkError::Shape)?;
    if target.trim_end_matches('/') != "open" {
        return Err(LinkError::Shape);
    }
    if !query
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'=' | b'&'))
    {
        return Err(LinkError::Shape);
    }
    let (mut id, mut t): (Option<&str>, Option<&str>) = (None, None);
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').ok_or(LinkError::Shape)?;
        let slot = match k {
            "v" => &mut id,
            "t" => &mut t,
            other => return Err(LinkError::Param(other.to_string())),
        };
        if slot.replace(v).is_some() {
            return Err(LinkError::Param(k.to_string()));
        }
    }
    let id = id.filter(|v| is_video_id(v)).ok_or(LinkError::BadId)?;
    let start_secs = match t {
        None => 0,
        Some(s) => {
            if s.is_empty() || s.len() > 6 || !s.bytes().all(|b| b.is_ascii_digit()) {
                return Err(LinkError::BadTime);
            }
            s.parse::<u64>()
                .ok()
                .filter(|n| *n <= MAX_START_SECS)
                .ok_or(LinkError::BadTime)?
        }
    };
    Ok(OpenRequest {
        url: watch_url(id),
        start_secs,
    })
}

/// The video id when the clipboard text is exactly one YouTube video URL.
pub fn clipboard_video_id(text: &str) -> Option<String> {
    let t = text.trim();
    if t.is_empty() || t.len() > MAX_CLIPBOARD_LEN || t.chars().any(|c| c.is_whitespace()) {
        return None;
    }
    video_id_from_url(t)
}

/// Remembers which ids were offered lately so a link is asked about once.
pub struct Debounce {
    ttl: Duration,
    seen: HashMap<String, Instant>,
}

impl Debounce {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            seen: HashMap::new(),
        }
    }

    /// True the first time `id` shows up within the TTL.
    pub fn should_offer(&mut self, id: &str, now: Instant) -> bool {
        let ttl = self.ttl;
        self.seen.retain(|_, at| now.duration_since(*at) < ttl);
        if self.seen.contains_key(id) {
            return false;
        }
        self.seen.insert(id.to_string(), now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "jNQXAC9IVRw";

    fn ok(s: &str) -> OpenRequest {
        parse_chevren_url(s).unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    #[test]
    fn accepts_the_userscript_link() {
        let r = ok(&format!("chevren://open?v={ID}&t=5"));
        assert_eq!(r.url, format!("https://www.youtube.com/watch?v={ID}"));
        assert_eq!(r.start_secs, 5);
    }

    #[test]
    fn time_is_optional_and_bounded() {
        assert_eq!(ok(&format!("chevren://open?v={ID}")).start_secs, 0);
        assert_eq!(ok(&format!("chevren://open?v={ID}&t=0")).start_secs, 0);
        assert_eq!(
            ok(&format!("chevren://open?v={ID}&t=86400")).start_secs,
            86_400
        );
        assert_eq!(ok(&format!("chevren://open?t=9&v={ID}")).start_secs, 9);
        assert_eq!(ok(&format!("chevren://open/?v={ID}")).start_secs, 0);
        for t in [
            "86401",
            "999999999999999999999",
            "-1",
            "1.5",
            "",
            "1e3",
            "+5",
            "0x10",
        ] {
            assert!(
                parse_chevren_url(&format!("chevren://open?v={ID}&t={t}")).is_err(),
                "t={t}"
            );
        }
    }

    #[test]
    fn rejects_injection_attempts() {
        let bad = [
            "chevren://open?v=--exec",
            "chevren://open?v=--exec=touch",
            "chevren://open?v=abc;rm-rf-x",
            "chevren://open?v=abc;rm",
            "chevren://open?v=jNQXAC9IV%00",
            "chevren://open?v=jNQXAC9IV%2F",
            "chevren://open?v=jNQXAC9IV\0",
            "chevren://open?v=jNQXAC9IV\n",
            "chevren://open?v=jNQXAC9IV ",
            "chevren://open?v=jNQXAC9IVR$",
            "chevren://open?v=`id`xxxxxx",
            // Cyrillic a and a full-width letter instead of ASCII.
            "chevren://open?v=jNQXAC9IVRа",
            "chevren://open?v=jNQXAC9IVRｗ",
            "chevren://open?v=jNQXAC9IVRwx",
            "chevren://open?v=short",
            "chevren://open?v=",
            "chevren://open?v=&t=1",
        ];
        for s in bad {
            assert!(parse_chevren_url(s).is_err(), "{s:?}");
        }
    }

    #[test]
    fn rejects_foreign_shapes_and_parameters() {
        let bad = [
            format!("chevren://open?v={ID}&x=1"),
            format!("chevren://open?v={ID}&t=1&t=2"),
            format!("chevren://open?v={ID}&v={ID}"),
            format!("chevren://open?v={ID}&exec=1"),
            format!("chevren://open?v={ID}&"),
            format!("chevren://open?v={ID}&t"),
            format!("chevren://open?v={ID}#frag"),
            format!("chevren://other?v={ID}"),
            format!("chevren://open/extra?v={ID}"),
            format!("chevren://user@open?v={ID}"),
            format!("chevren:open?v={ID}"),
            format!("chevren:///open?v={ID}"),
            format!("CHEVREN://open?v={ID}"),
            format!("http://open?v={ID}"),
            format!(" chevren://open?v={ID}"),
            "chevren://open".to_string(),
            "chevren://open?".to_string(),
            String::new(),
        ];
        for s in &bad {
            assert!(parse_chevren_url(s).is_err(), "{s:?}");
        }
    }

    #[test]
    fn rejects_oversized_input() {
        let long = format!("chevren://open?v={ID}&t=5&{}", "a=b&".repeat(60));
        assert_eq!(parse_chevren_url(&long), Err(LinkError::TooLong));
        let pad = format!("chevren://open?v={ID}&t={}", "0".repeat(190));
        assert_eq!(parse_chevren_url(&pad), Err(LinkError::TooLong));
    }

    #[test]
    fn result_url_is_rebuilt_not_echoed() {
        let r = ok(&format!("chevren://open/?t=7&v={ID}"));
        assert_eq!(r.url, watch_url(ID));
        assert!(r.url.starts_with("https://www.youtube.com/watch?v="));
    }

    #[test]
    fn clipboard_recognises_one_youtube_url() {
        let want = Some(ID.to_string());
        for s in [
            format!("https://www.youtube.com/watch?v={ID}"),
            format!("  https://youtu.be/{ID}\n"),
            format!("https://m.youtube.com/watch?v={ID}&t=30s"),
            format!("https://www.youtube.com/shorts/{ID}"),
        ] {
            assert_eq!(clipboard_video_id(&s), want, "{s:?}");
        }
        for s in [
            "hello world".to_string(),
            String::new(),
            format!("look at https://youtu.be/{ID} now"),
            format!("https://youtu.be/{ID}\nhttps://youtu.be/{ID}"),
            format!("https://example.com/watch?v={ID}"),
            "https://www.youtube.com/playlist?list=PL1234567890".to_string(),
            format!("https://youtu.be/{ID}?{}", "a".repeat(400)),
        ] {
            assert_eq!(clipboard_video_id(&s), None, "{s:?}");
        }
    }

    #[test]
    fn debounce_offers_an_id_once_per_ttl() {
        let mut d = Debounce::new(Duration::from_secs(600));
        let t0 = Instant::now();
        assert!(d.should_offer("a", t0));
        assert!(!d.should_offer("a", t0 + Duration::from_secs(1)));
        assert!(!d.should_offer("a", t0 + Duration::from_secs(599)));
        assert!(d.should_offer("b", t0 + Duration::from_secs(5)));
        assert!(d.should_offer("a", t0 + Duration::from_secs(601)));
        assert!(!d.should_offer("a", t0 + Duration::from_secs(602)));
    }
}
