//! The status strips of the player: one column, top right. State and texts
//! are pure so they can be tested; `player_ui` draws them.

use chrono::{TimeZone, Timelike};

use crate::events::RunEvent;

/// At most this many strips at once; the oldest goes first.
const MAX_STRIPS: usize = 3;

#[derive(Debug, Clone, PartialEq)]
pub enum StripKind {
    /// A model's daily allowance is used up; `next` carries on.
    Quota {
        reset: (u32, u32),
        next: Option<String>,
    },
    Error,
    /// The local model does not answer.
    Unreachable,
    /// The speech model has to be downloaded first.
    Whisper {
        size_bytes: u64,
        downloading: bool,
    },
}

impl StripKind {
    fn tag(&self) -> u8 {
        match self {
            StripKind::Quota { .. } => 0,
            StripKind::Error => 1,
            StripKind::Unreachable => 2,
            StripKind::Whisper { .. } => 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Strip {
    pub kind: StripKind,
    /// The model it is about, or the error text (the dedupe key's second half).
    pub model: Option<String>,
    pub text: String,
}

impl Strip {
    fn key(&self) -> (u8, Option<&str>) {
        (self.kind.tag(), self.model.as_deref())
    }
}

#[derive(Debug, Default)]
pub struct Strips {
    items: Vec<Strip>,
    /// Closed by the user: the same event does not open it again.
    dismissed: Vec<(u8, Option<String>)>,
}

impl Strips {
    pub fn items(&self) -> &[Strip] {
        &self.items
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// A new video: nothing of the last one stays.
    pub fn clear(&mut self) {
        self.items.clear();
        self.dismissed.clear();
    }

    pub fn dismiss(&mut self, index: usize) {
        if index < self.items.len() {
            let s = self.items.remove(index);
            self.dismissed.push((s.kind.tag(), s.model));
        }
    }

    /// The speech model download was asked for: the buttons give way to a note.
    pub fn whisper_downloading(&mut self) {
        for s in &mut self.items {
            if let StripKind::Whisper { downloading, .. } = &mut s.kind {
                *downloading = true;
            }
        }
    }

    /// The speech model arrived (or the run went on without it): the
    /// "downloading" note has done its job.
    pub fn whisper_done(&mut self) {
        self.items.retain(|s| {
            !matches!(
                s.kind,
                StripKind::Whisper {
                    downloading: true,
                    ..
                }
            )
        });
    }

    /// Takes in one run event; events that are no strip are ignored.
    pub fn on_event<Tz: TimeZone>(&mut self, e: &RunEvent, tz: &Tz) {
        // Anything that follows the question means the download is over.
        if matches!(
            e,
            RunEvent::Stage { .. }
                | RunEvent::FirstSub
                | RunEvent::Error { .. }
                | RunEvent::Finished(_)
        ) {
            self.whisper_done();
        }
        match e {
            RunEvent::DailyQuotaHit {
                model,
                resets_at_unix,
                next_model,
            } => {
                let reset = clock_at(*resets_at_unix, tz);
                let next = next_model.as_deref().map(display_name);
                let text = quota_text(&display_name(model), reset, next.as_deref());
                self.add(Strip {
                    kind: StripKind::Quota { reset, next },
                    model: Some(model.clone()),
                    text,
                });
            }
            RunEvent::EngineUnreachable { model } => self.add(Strip {
                kind: StripKind::Unreachable,
                model: Some(model.clone()),
                text: unreachable_text(&display_name(model)),
            }),
            RunEvent::WhisperMissing { size_bytes, .. } => {
                // A newer question replaces the older one.
                self.items.retain(|s| s.kind.tag() != 3);
                self.add(Strip {
                    kind: StripKind::Whisper {
                        size_bytes: *size_bytes,
                        downloading: false,
                    },
                    model: None,
                    text: whisper_text(*size_bytes),
                });
            }
            RunEvent::Error { message } => self.add(Strip {
                kind: StripKind::Error,
                model: Some(message.clone()),
                text: message.clone(),
            }),
            _ => {}
        }
    }

    fn add(&mut self, s: Strip) {
        let (tag, model) = s.key();
        let seen = self.items.iter().any(|i| i.key() == s.key())
            || self
                .dismissed
                .iter()
                .any(|(t, m)| *t == tag && m.as_deref() == model);
        if seen {
            return;
        }
        self.items.push(s);
        if self.items.len() > MAX_STRIPS {
            self.items.remove(0);
        }
    }
}

/// Hour and minute of `unix` seconds in `tz`.
pub fn clock_at<Tz: TimeZone>(unix: i64, tz: &Tz) -> (u32, u32) {
    match tz.timestamp_opt(unix, 0).single() {
        Some(t) => (t.hour(), t.minute()),
        None => (0, 0),
    }
}

/// A short human name for a model id that keeps the version, so two models
/// of one family never look alike: `gemini-3.1-flash-lite` is
/// "Gemini 3.1 Flash-Lite", `gemma4:e4b` is "Gemma 4"; anything unknown
/// stays as is.
pub fn display_name(model: &str) -> String {
    let m = model.rsplit('/').next().unwrap_or(model).to_lowercase();
    if let Some(rest) = m.strip_prefix("gemini-") {
        let mut parts = rest.split('-').peekable();
        let version = parts
            .next_if(|p| p.starts_with(|c: char| c.is_ascii_digit()))
            .map(str::to_string);
        let tier: Vec<&str> = parts
            .filter(|p| matches!(*p, "flash" | "lite" | "pro"))
            .map(|p| match p {
                "flash" => "Flash",
                "lite" => "Lite",
                _ => "Pro",
            })
            .collect();
        if !tier.is_empty() {
            return match version {
                Some(v) => format!("Gemini {v} {}", tier.join("-")),
                None => format!("Gemini {}", tier.join("-")),
            };
        }
    }
    if let Some(rest) = m.strip_prefix("gemma") {
        let digits: String = rest
            .trim_start_matches(['-', ' '])
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if !digits.is_empty() {
            return format!("Gemma {digits}");
        }
        return "Gemma".into();
    }
    model.to_string()
}

/// `name` with the genitive suffix, for the names the interface knows;
/// `None` for a name whose vowel harmony is not worth guessing.
fn genitive(name: &str) -> Option<String> {
    let suffix = if name.ends_with("Flash-Lite") || name.ends_with("Flash") {
        "ın"
    } else if name == "Gemma 4" {
        "ün"
    } else {
        return None;
    };
    Some(format!("{name}'{suffix}"))
}

/// Locative ending after a time such as `11.00`, by how the last word of
/// the time is read (on bir → de; on → da).
pub fn locative_suffix(h: u32, m: u32) -> &'static str {
    let back = |n: u32| matches!(n, 0 | 6 | 9);
    let word = if m == 0 {
        // "saat on bir"
        match h {
            10 | 16 | 19 => 0,
            20 => 1,
            _ => h % 10,
        }
    } else if m.is_multiple_of(10) {
        // on, yirmi, otuz, kırk, elli
        return if matches!(m, 10 | 30 | 40) {
            "da"
        } else {
            "de"
        };
    } else {
        m % 10
    };
    if back(word) { "da" } else { "de" }
}

pub fn quota_text(model: &str, reset: (u32, u32), next: Option<&str>) -> String {
    let (h, m) = reset;
    match crate::i18n::lang() {
        crate::i18n::Lang::Tr => {
            let subject = match genitive(model) {
                Some(g) => format!("{g} bugünkü hakkı bitti"),
                None => format!("{model} için bugünkü hak bitti"),
            };
            let suffix = locative_suffix(h, m);
            let mut s = format!("{subject}, {h}.{m:02}'{suffix} yenilenir.");
            if let Some(n) = next {
                s.push_str(&format!(" {n} ile sürüyor."));
            }
            s
        }
        crate::i18n::Lang::En => {
            let mut s =
                format!("{model}'s allowance for today is used up; it renews at {h}.{m:02}.");
            if let Some(n) = next {
                s.push_str(&format!(" Continuing with {n}."));
            }
            s
        }
    }
}

pub fn unreachable_text(model: &str) -> String {
    match crate::i18n::lang() {
        crate::i18n::Lang::Tr => format!("{model} yanıt vermiyor. Ollama açık mı?"),
        crate::i18n::Lang::En => format!("{model} is not responding. Is Ollama running?"),
    }
}

pub fn whisper_text(size_bytes: u64) -> String {
    let mb = (size_bytes + 500_000) / 1_000_000;
    match crate::i18n::lang() {
        crate::i18n::Lang::Tr => format!(
            "Bu videoda altyazı yok. Konuşmayı yazıya dökmek için {mb} MB'lık model gerekiyor."
        ),
        crate::i18n::Lang::En => {
            format!("This video has no subtitles. Transcribing the speech needs a {mb} MB model.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn quota(model: &str, next: Option<&str>) -> RunEvent {
        RunEvent::DailyQuotaHit {
            model: model.into(),
            resets_at_unix: 1_796_112_000,
            next_model: next.map(Into::into),
        }
    }

    fn utc() -> FixedOffset {
        FixedOffset::east_opt(0).unwrap()
    }

    #[test]
    fn strips_dedupe_same_model() {
        let mut s = Strips::default();
        // One event per duplicate slot of the same model.
        s.on_event(&quota("gemini-3.1-flash-lite", Some("gemma4:e4b")), &utc());
        s.on_event(&quota("gemini-3.1-flash-lite", Some("gemma4:e4b")), &utc());
        s.on_event(&quota("gemini-3.1-flash-lite", None), &utc());
        assert_eq!(s.items().len(), 1);
        s.on_event(&quota("gemini-2.5-flash", None), &utc());
        assert_eq!(s.items().len(), 2);
        // Closed strips stay closed for the same event.
        s.dismiss(0);
        s.on_event(&quota("gemini-3.1-flash-lite", None), &utc());
        assert_eq!(s.items().len(), 1);
        // A new video starts clean.
        s.clear();
        s.on_event(&quota("gemini-3.1-flash-lite", None), &utc());
        assert_eq!(s.items().len(), 1);
    }

    #[test]
    fn second_whisper_question_replaces_the_strip() {
        let mut s = Strips::default();
        let ask = |n| RunEvent::WhisperMissing {
            model: "small".into(),
            size_bytes: n,
        };
        s.on_event(&ask(574_000_000), &utc());
        s.whisper_downloading();
        s.on_event(&ask(78_000_000), &utc());
        assert_eq!(s.items().len(), 1);
        assert_eq!(
            s.items()[0].kind,
            StripKind::Whisper {
                size_bytes: 78_000_000,
                downloading: false
            }
        );
        assert!(s.items()[0].text.contains("78 MB"));
    }

    #[test]
    fn downloading_note_goes_with_the_next_stage_or_end() {
        let ask = RunEvent::WhisperMissing {
            model: "small".into(),
            size_bytes: 574_000_000,
        };
        let after = [
            RunEvent::FirstSub,
            RunEvent::Stage {
                stage: crate::events::Stage::Transcribing,
                since: std::time::Instant::now(),
            },
            RunEvent::Error {
                message: "x".into(),
            },
        ];
        for ev in after {
            let mut s = Strips::default();
            s.on_event(&ask, &utc());
            // Before the answer the question stays (it has its buttons).
            s.on_event(&RunEvent::FirstSub, &utc());
            assert_eq!(s.items().len(), 1, "question stays until answered");
            s.whisper_downloading();
            s.on_event(&ev, &utc());
            assert!(
                s.items()
                    .iter()
                    .all(|i| !matches!(i.kind, StripKind::Whisper { .. })),
                "{ev:?}"
            );
        }
    }

    #[test]
    fn the_stack_is_capped_and_other_events_are_ignored() {
        let mut s = Strips::default();
        for i in 0..5 {
            s.on_event(
                &RunEvent::Error {
                    message: format!("e{i}"),
                },
                &utc(),
            );
        }
        assert_eq!(s.items().len(), MAX_STRIPS);
        assert_eq!(s.items()[0].text, "e2");
        s.on_event(&RunEvent::FirstSub, &utc());
        assert_eq!(s.items().len(), MAX_STRIPS);
    }

    #[test]
    fn quota_text_matches_the_design() {
        assert_eq!(
            quota_text("Gemini 3.1 Flash-Lite", (11, 0), Some("Gemma 4")),
            "Gemini 3.1 Flash-Lite'ın bugünkü hakkı bitti, 11.00'de yenilenir. Gemma 4 ile sürüyor."
        );
        assert_eq!(
            quota_text("Qwen", (10, 0), None),
            "Qwen için bugünkü hak bitti, 10.00'da yenilenir."
        );
    }

    #[test]
    fn strip_texts_follow_the_interface_language() {
        let _g = crate::i18n::test_lock(crate::i18n::Lang::En);
        assert_eq!(
            quota_text("Gemini 3.1 Flash-Lite", (11, 0), Some("Gemma 4")),
            "Gemini 3.1 Flash-Lite's allowance for today is used up; it renews at 11.00. Continuing with Gemma 4."
        );
        assert_eq!(
            unreachable_text("Qwen"),
            "Qwen is not responding. Is Ollama running?"
        );
        assert_eq!(
            whisper_text(1_500_000_000),
            "This video has no subtitles. Transcribing the speech needs a 1500 MB model."
        );
    }

    #[test]
    fn locative_follows_the_last_spoken_word() {
        assert_eq!(locative_suffix(11, 0), "de");
        assert_eq!(locative_suffix(10, 0), "da");
        assert_eq!(locative_suffix(9, 0), "da");
        assert_eq!(locative_suffix(7, 0), "de");
        assert_eq!(locative_suffix(13, 30), "da");
        assert_eq!(locative_suffix(13, 45), "de");
    }

    #[test]
    fn reset_clock_uses_the_given_zone() {
        // 1_796_112_000 is 08:00 UTC.
        assert_eq!(clock_at(1_796_112_000, &utc()), (8, 0));
        let tr = FixedOffset::east_opt(3 * 3600).unwrap();
        assert_eq!(clock_at(1_796_112_000, &tr), (11, 0));
    }

    #[test]
    fn model_names_are_short_and_human() {
        assert_eq!(
            display_name("gemini-3.1-flash-lite"),
            "Gemini 3.1 Flash-Lite"
        );
        assert_eq!(display_name("models/gemini-2.5-flash"), "Gemini 2.5 Flash");
        assert_eq!(display_name("gemini-3-flash"), "Gemini 3 Flash");
        assert_eq!(display_name("gemini-2.5-pro"), "Gemini 2.5 Pro");
        // Different models never share a name.
        assert_ne!(
            display_name("gemini-2.5-flash"),
            display_name("gemini-3-flash")
        );
        assert_eq!(display_name("gemma4:e4b"), "Gemma 4");
        assert_eq!(display_name("qwen3:8b"), "qwen3:8b");
    }
}
