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
    #[error("{}", messages::mx().err_link_too_long)]
    TooLong,
    #[error("{}", messages::mx().err_link_shape)]
    Shape,
    #[error("{}", messages::err_link_param(.0))]
    Param(String),
    #[error("{}", messages::mx().err_link_id)]
    BadId,
    #[error("{}", messages::mx().err_link_time)]
    BadTime,
}

pub fn is_chevren_link(input: &str) -> bool {
    input.starts_with("chevren://")
}

pub fn is_video_id(s: &str) -> bool {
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

enum Offer {
    /// A notification for this id is on screen (or being waited for).
    Pending,
    /// The user pressed the action; the id is not asked about again for `ttl`.
    Accepted,
    /// The notification expired or was dismissed unanswered; only a short
    /// cooldown (spam guard), so copying the link again offers it again.
    Declined,
}

/// Remembers which ids were offered lately.
///
/// - While an offer for an id is pending, the same id is never offered again.
/// - An accepted id is not offered again for `ttl`.
/// - An unanswered (expired/dismissed) id is offered again as soon as
///   `cooldown` has passed, which only exists to absorb a clipboard manager
///   that re-sets the same content right after the user's copy.
/// - A pending entry that is never finished is dropped after `pending_limit`.
pub struct Debounce {
    ttl: Duration,
    cooldown: Duration,
    pending_limit: Duration,
    seen: HashMap<String, (Offer, Instant)>,
}

impl Debounce {
    pub fn new(ttl: Duration, cooldown: Duration, pending_limit: Duration) -> Self {
        Self {
            ttl,
            cooldown,
            pending_limit,
            seen: HashMap::new(),
        }
    }

    /// True when `id` should be offered now; it is then marked pending until
    /// [`Debounce::finish`].
    pub fn should_offer(&mut self, id: &str, now: Instant) -> bool {
        let (ttl, cooldown, limit) = (self.ttl, self.cooldown, self.pending_limit);
        self.seen.retain(|_, (kind, at)| {
            let max = match kind {
                Offer::Pending => limit,
                Offer::Accepted => ttl,
                Offer::Declined => cooldown,
            };
            now.duration_since(*at) < max
        });
        if self.seen.contains_key(id) {
            return false;
        }
        self.seen.insert(id.to_string(), (Offer::Pending, now));
        true
    }

    /// Records how the offer for `id` ended.
    pub fn finish(&mut self, id: &str, accepted: bool, now: Instant) {
        let kind = if accepted {
            Offer::Accepted
        } else {
            Offer::Declined
        };
        self.seen.insert(id.to_string(), (kind, now));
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

    fn debounce() -> Debounce {
        Debounce::new(
            Duration::from_secs(600),
            Duration::from_secs(3),
            Duration::from_secs(90),
        )
    }

    #[test]
    fn debounce_blocks_the_same_id_while_pending() {
        let mut d = debounce();
        let t0 = Instant::now();
        assert!(d.should_offer("a", t0));
        assert!(!d.should_offer("a", t0 + Duration::from_secs(1)));
        assert!(!d.should_offer("a", t0 + Duration::from_secs(60)));
        assert!(d.should_offer("b", t0 + Duration::from_secs(5)));
        // A pending entry nobody finished does not block forever.
        assert!(d.should_offer("a", t0 + Duration::from_secs(91)));
    }

    #[test]
    fn debounce_accepted_is_quiet_for_the_ttl() {
        let mut d = debounce();
        let t0 = Instant::now();
        assert!(d.should_offer("a", t0));
        d.finish("a", true, t0 + Duration::from_secs(10));
        assert!(!d.should_offer("a", t0 + Duration::from_secs(300)));
        assert!(!d.should_offer("a", t0 + Duration::from_secs(609)));
        assert!(d.should_offer("a", t0 + Duration::from_secs(611)));
    }

    #[test]
    fn debounce_unanswered_offer_can_be_repeated_after_the_cooldown() {
        let mut d = debounce();
        let t0 = Instant::now();
        assert!(d.should_offer("a", t0));
        let end = t0 + Duration::from_secs(60);
        d.finish("a", false, end);
        // Immediate re-set of the same clipboard content: swallowed.
        assert!(!d.should_offer("a", end + Duration::from_secs(1)));
        // A real re-copy later: offered again.
        assert!(d.should_offer("a", end + Duration::from_secs(4)));
        assert!(!d.should_offer("a", end + Duration::from_secs(5)));
    }
}
