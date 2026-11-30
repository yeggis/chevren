//! Numbered JSON translation protocol shared by all LLM engines.

use serde::Deserialize;
use serde_json::json;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchRequest {
    pub source_lang: String,
    pub target_lang: String,
    pub context: Vec<String>,
    pub lines: Vec<String>,
    /// Duration of each line in ms (parallel to `lines`; may be shorter).
    pub durations_ms: Vec<u64>,
    pub protected_names: Vec<String>,
    /// Most source lines one output group may span.
    pub max_group_lines: usize,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ProtocolError {
    #[error("invalid JSON in reply: {0}")]
    InvalidJson(String),
    #[error("invalid grouping in reply: {0}")]
    BadGroups(String),
}

/// Human-readable language name for a code; unknown codes are returned as-is.
pub fn language_name(code: &str) -> String {
    let primary = code
        .split(['-', '_'])
        .next()
        .unwrap_or(code)
        .to_ascii_lowercase();
    let name = match primary.as_str() {
        "en" => "English",
        "tr" => "Turkish",
        "de" => "German",
        "fr" => "French",
        "es" => "Spanish",
        "it" => "Italian",
        "pt" => "Portuguese",
        "ru" => "Russian",
        "ja" => "Japanese",
        "ko" => "Korean",
        "zh" => "Chinese",
        "ar" => "Arabic",
        _ => return code.to_string(),
    };
    name.to_string()
}

pub fn build_prompt(req: &BatchRequest) -> String {
    let src = language_name(&req.source_lang);
    let dst = language_name(&req.target_lang);
    let max = req.max_group_lines.max(1);
    let mut p = format!(
        "You are a professional subtitle translator. Translate the subtitle lines from {src} to {dst}.\n\
         \n\
         The lines are consecutive fragments of continuous speech, not necessarily whole sentences.\n\
         Rules:\n\
         - Group consecutive lines so that every group is one complete sentence (or one complete thought). A group has at most {max} lines: if a sentence runs longer, cut it at a natural clause break instead.\n\
         - Every id must appear in exactly one group; groups are in order, ids inside a group are consecutive and ascending. Do not skip, repeat or reorder ids.\n\
         - For each group write ONE natural, spoken {dst} translation of the whole sentence, as a native speaker would say it.\n\
         - Subtitles are read on screen: each line has a duration \"ms\". Make the translation concise so it can be read at about 17 characters per second of the group's total duration, without losing meaning. Do not insert line breaks (\\n) in the text.\n\
         - If the last group's sentence clearly continues beyond the final line, still group what you have and set \"open_tail\" to true; otherwise false.\n\
         - \"context\" is only for understanding the meaning. Do NOT translate it and do NOT output it.\n\
         - Reply with ONLY this JSON, nothing else: {{\"groups\":[{{\"ids\":[1,2],\"text\":\"...\"}}],\"open_tail\":false}}\n"
    );
    if !req.protected_names.is_empty() {
        p.push_str("\nProtected names (keep exactly as written, do not translate):\n");
        for n in &req.protected_names {
            p.push_str("- ");
            p.push_str(n);
            p.push('\n');
        }
    }
    let lines: Vec<_> = req
        .lines
        .iter()
        .enumerate()
        .map(|(i, t)| match req.durations_ms.get(i) {
            Some(ms) => json!({"id": i + 1, "ms": ms, "text": t}),
            None => json!({"id": i + 1, "text": t}),
        })
        .collect();
    let input = json!({"context": req.context, "lines": lines});
    p.push_str("\nInput:\n");
    p.push_str(&input.to_string());
    p
}

#[derive(Deserialize)]
struct RawReply {
    groups: Vec<RawGroup>,
    #[serde(default)]
    open_tail: bool,
}

#[derive(Deserialize, Clone)]
struct RawGroup {
    /// Some models write `"id"` for `"ids"`.
    #[serde(alias = "id")]
    ids: Vec<u64>,
    text: String,
}

/// One translated group: 0-based inclusive line range within the request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyGroup {
    pub first: usize,
    pub last: usize,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub groups: Vec<ReplyGroup>,
    /// The last group's sentence continues past this request.
    pub open_tail: bool,
}

/// An empty group is absorbed only if it covers at most this many lines...
const MAX_EMPTY_LINES: usize = 2;
/// ...and the reply has at most this many of them.
const MAX_EMPTY_GROUPS: usize = 1;

/// Extra lines a group may exceed `max_group_lines` by before it is rejected.
const GROUP_SLACK: usize = 2;

fn bad(msg: impl Into<String>) -> ProtocolError {
    ProtocolError::BadGroups(msg.into())
}

/// Parses and validates a grouped reply for a request of `expected` lines:
/// groups must be ordered, contiguous, cover `1..=expected` exactly once and
/// span at most `max_group_lines` (+ a small slack) lines each.
pub fn parse_reply(
    raw: &str,
    expected: usize,
    max_group_lines: usize,
) -> Result<Reply, ProtocolError> {
    let start = raw
        .find('{')
        .ok_or_else(|| ProtocolError::InvalidJson("no JSON object found".into()))?;
    // Take the first JSON object; ignore anything the model appends after it.
    let reply: RawReply = serde_json::Deserializer::from_str(&raw[start..])
        .into_iter::<RawReply>()
        .next()
        .ok_or_else(|| ProtocolError::InvalidJson("no JSON object found".into()))?
        .map_err(|e| ProtocolError::InvalidJson(e.to_string()))?;
    let (groups, next) = build_groups(reply.groups, max_group_lines)?;
    if next != expected as u64 + 1 {
        return Err(bad(format!(
            "groups cover {} lines, expected {expected}",
            next - 1
        )));
    }
    Ok(Reply {
        groups,
        open_tail: reply.open_tail,
    })
}

/// Validates ordered, contiguous groups starting at id 1; returns them (empty
/// fillers absorbed) and the next expected id.
fn build_groups(
    raw_groups: Vec<RawGroup>,
    max_group_lines: usize,
) -> Result<(Vec<ReplyGroup>, u64), ProtocolError> {
    // The prompt asks for `max_group_lines`; models overshoot by a line or two
    // on run-on speech, which is still a valid partition, so allow a margin.
    let max = max_group_lines.max(1) + GROUP_SLACK;
    let mut next = 1u64;
    let mut groups = Vec::with_capacity(raw_groups.len());
    for g in raw_groups {
        let Some(&first) = g.ids.first() else {
            return Err(bad("group with no ids"));
        };
        if first != next {
            return Err(bad(format!(
                "expected group starting at id {next}, got {first}"
            )));
        }
        for (k, id) in g.ids.iter().enumerate() {
            if *id != first + k as u64 {
                return Err(bad("group ids are not consecutive ascending"));
            }
        }
        if g.ids.len() > max {
            return Err(bad(format!("group of {} lines exceeds {max}", g.ids.len())));
        }
        next = first + g.ids.len() as u64;
        groups.push(ReplyGroup {
            first: (first - 1) as usize,
            last: (next - 2) as usize,
            text: g.text,
        });
    }
    // A group the model left empty (a filler or repeated fragment) is absorbed
    // by its neighbour: the lines stay covered and their time is kept.
    let mut merged: Vec<ReplyGroup> = Vec::with_capacity(groups.len());
    let mut pending_first: Option<usize> = None;
    let mut empties = 0usize;
    for g in groups {
        if g.text.trim().is_empty() {
            // Only a lone, short filler may vanish; anything more could be
            // real text the model dropped, so let the retry path handle it.
            empties += 1;
            if empties > MAX_EMPTY_GROUPS || g.last - g.first + 1 > MAX_EMPTY_LINES {
                return Err(bad("empty group text"));
            }
            match merged.last_mut() {
                Some(prev) => prev.last = g.last,
                None => pending_first = pending_first.or(Some(g.first)),
            }
            continue;
        }
        let mut g = g;
        if let Some(f) = pending_first.take() {
            g.first = f;
        }
        merged.push(g);
    }
    if merged.is_empty() {
        return Err(bad("empty group text"));
    }
    if merged.iter().any(|g| g.last - g.first + 1 > max) {
        return Err(bad(format!("group exceeds {max} lines")));
    }
    Ok((merged, next))
}

/// Like [`parse_reply`], but a reply that is broken or covers too few lines
/// still yields its longest valid prefix of complete groups (contiguous from
/// line 0, ordered). The result may cover fewer than `expected` lines; its
/// `open_tail` is then false. Errors only when not even one group survives.
pub fn parse_reply_partial(
    raw: &str,
    expected: usize,
    max_group_lines: usize,
) -> Result<Reply, ProtocolError> {
    let err = match parse_reply(raw, expected, max_group_lines) {
        Ok(r) => return Ok(r),
        Err(e) => e,
    };
    let mut found = scan_groups(raw);
    // Extra groups past `expected` cannot be trusted; only prefixes count.
    while !found.is_empty() {
        if let Ok((groups, next)) = build_groups(found.clone(), max_group_lines)
            && next <= expected as u64 + 1
        {
            return Ok(Reply {
                groups,
                open_tail: false,
            });
        }
        found.pop();
    }
    Err(err)
}

/// Repairs the one kind of damage seen in practice: a key whose closing quote
/// is missing (`"ids:[1]` for `"ids":[1]`).
fn repair_keys(raw: &str) -> String {
    const KEYS: [&str; 3] = ["ids", "id", "text"];
    let mut out = String::with_capacity(raw.len() + 4);
    let (mut in_str, mut esc) = (false, false);
    // Last significant char outside strings (`{` or `,` = a key may start).
    let mut prev = ' ';
    let mut i = 0;
    while i < raw.len() {
        let rest = &raw[i..];
        let c = rest.chars().next().unwrap();
        if in_str {
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
                prev = '"';
            }
        } else if c == '"' {
            // Only at a key position, never inside a string value.
            if matches!(prev, '{' | ',')
                && let Some(k) = KEYS
                    .iter()
                    .find(|k| rest[1..].starts_with(&format!("{k}:")))
            {
                out.push_str(&format!("\"{k}\":"));
                i += 1 + k.len() + 1;
                prev = ':';
                continue;
            }
            in_str = true;
        } else if !c.is_whitespace() {
            prev = c;
        }
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// Complete `{"ids":[..],"text":".."}` objects of the `groups` array, in
/// order, up to the first one that is broken.
fn scan_groups(raw: &str) -> Vec<RawGroup> {
    let fixed = repair_keys(raw);
    let Some(g) = fixed.find("\"groups\"") else {
        return Vec::new();
    };
    let Some(arr) = fixed[g..].find('[') else {
        return Vec::new();
    };
    let mut rest = &fixed[g + arr + 1..];
    let mut out = Vec::new();
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
        if !rest.starts_with('{') {
            break;
        }
        let mut de = serde_json::Deserializer::from_str(rest).into_iter::<RawGroup>();
        match de.next() {
            Some(Ok(group)) => {
                let used = de.byte_offset();
                out.push(group);
                rest = &rest[used..];
            }
            _ => break,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(src: &str, dst: &str, names: &[&str]) -> BatchRequest {
        BatchRequest {
            source_lang: src.into(),
            target_lang: dst.into(),
            context: vec!["before".into()],
            lines: vec!["Hello \"world\"".into(), "line\ntwo".into()],
            durations_ms: vec![1500, 2300],
            protected_names: names.iter().map(|s| s.to_string()).collect(),
            max_group_lines: 4,
        }
    }

    #[test]
    fn prompt_contains_langs_ids_and_protected_names() {
        let p = build_prompt(&req("en", "tr", &["Linus"]));
        assert!(p.contains("English") && p.contains("Turkish"));
        assert!(p.contains("\"id\":2"));
        assert!(p.contains("Linus"));
        assert!(p.contains("Hello \\\"world\\\""));
        let p = build_prompt(&req("en", "tr", &[]));
        assert!(!p.contains("Linus"));
        assert!(!p.contains("Protected names"));
    }

    #[test]
    fn prompt_describes_grouping_format_and_limit() {
        let p = build_prompt(&req("en", "tr", &[]));
        assert!(p.contains("at most 4 lines"));
        assert!(p.contains("\"groups\"") && p.contains("\"ids\"") && p.contains("open_tail"));
        assert!(p.contains("complete sentence"));
    }

    #[test]
    fn prompt_has_durations_and_concise_rule() {
        let p = build_prompt(&req("en", "tr", &[]));
        assert!(p.contains("\"ms\":1500") && p.contains("\"ms\":2300"));
        assert!(p.contains("17 characters per second"));
        assert!(p.contains("Do not insert line breaks"));
        // Reply format is unchanged.
        assert!(p.contains("{\"groups\":[{\"ids\":[1,2],\"text\":\"...\"}],\"open_tail\":false}"));
    }

    #[test]
    fn prompt_never_hardcodes_direction() {
        let p = build_prompt(&req("tr", "en", &[]));
        assert!(p.contains("from Turkish to English"));
        assert_eq!(language_name("en-US"), "English");
        assert_eq!(language_name("xx"), "xx");
    }

    #[test]
    fn parse_reply_accepts_fenced_groups_and_open_tail() {
        let raw = "Sure!\n```json\n{\"groups\":[{\"ids\":[1,2],\"text\":\"a\"},{\"ids\":[3],\"text\":\"b\"}],\"open_tail\":true}\n```\n";
        let r = parse_reply(raw, 3, 4).unwrap();
        assert!(r.open_tail);
        assert_eq!(
            r.groups,
            vec![
                ReplyGroup {
                    first: 0,
                    last: 1,
                    text: "a".into()
                },
                ReplyGroup {
                    first: 2,
                    last: 2,
                    text: "b".into()
                },
            ]
        );
    }

    #[test]
    fn parse_reply_open_tail_defaults_false() {
        let r = parse_reply(r#"{"groups":[{"ids":[1],"text":"a"}]}"#, 1, 4).unwrap();
        assert!(!r.open_tail);
    }

    #[test]
    fn parse_reply_rejects_bad_grouping() {
        let cases = [
            // missing id
            (r#"{"groups":[{"ids":[1],"text":"a"}]}"#, 2),
            // extra id
            (r#"{"groups":[{"ids":[1,2],"text":"a"}]}"#, 1),
            // overlap
            (
                r#"{"groups":[{"ids":[1,2],"text":"a"},{"ids":[2],"text":"b"}]}"#,
                2,
            ),
            // gap between groups
            (
                r#"{"groups":[{"ids":[1],"text":"a"},{"ids":[3],"text":"b"}]}"#,
                3,
            ),
            // not contiguous inside a group
            (
                r#"{"groups":[{"ids":[1,3],"text":"a"},{"ids":[2],"text":"b"}]}"#,
                3,
            ),
            // out of order groups
            (
                r#"{"groups":[{"ids":[2],"text":"b"},{"ids":[1],"text":"a"}]}"#,
                2,
            ),
            // zero id / empty ids / empty text / no groups
            (r#"{"groups":[{"ids":[0,1],"text":"a"}]}"#, 1),
            (r#"{"groups":[{"ids":[],"text":"a"}]}"#, 1),
            (r#"{"groups":[{"ids":[1],"text":"  "}]}"#, 1),
            (r#"{"groups":[{"ids":[1],"text":""}]}"#, 1),
            (r#"{"groups":[{"ids":[1],"text":"\n\t"}]}"#, 1),
            (r#"{"groups":[]}"#, 2),
        ];
        for (raw, n) in cases {
            assert!(
                matches!(parse_reply(raw, n, 4), Err(ProtocolError::BadGroups(_))),
                "{raw}"
            );
        }
    }

    #[test]
    fn parse_reply_merges_empty_group_into_next() {
        // Real reply that cost ~3.7 s of retries and splits on the first batch.
        let raw = r#"{"groups":[{"ids":[1],"text":""},{"ids":[2,3],"text":"Günümüz dijital dünyasında teknoloji hayatımızın her yönünü etkiliyor."},{"ids":[4],"text":"Bağlantı."}],"open_tail":false}"#;
        let r = parse_reply(raw, 4, 4).unwrap();
        assert_eq!(r.groups.len(), 2);
        assert_eq!((r.groups[0].first, r.groups[0].last), (0, 2));
        assert!(r.groups[0].text.starts_with("Günümüz"));
        assert_eq!((r.groups[1].first, r.groups[1].last), (3, 3));
    }

    #[test]
    fn parse_reply_merges_trailing_empty_group_into_previous() {
        let raw = r#"{"groups":[{"ids":[1,2],"text":"a"},{"ids":[3],"text":" "}]}"#;
        let r = parse_reply(raw, 3, 4).unwrap();
        assert_eq!(r.groups.len(), 1);
        assert_eq!((r.groups[0].first, r.groups[0].last), (0, 2));
    }

    #[test]
    fn parse_reply_limits_empty_group_merging() {
        // Two lines is still a filler.
        let ok = r#"{"groups":[{"ids":[1,2],"text":""},{"ids":[3],"text":"a"}]}"#;
        assert!(parse_reply(ok, 3, 4).is_ok());
        // Three lines of nothing is dropped text.
        let long = r#"{"groups":[{"ids":[1,2,3],"text":""},{"ids":[4],"text":"a"}]}"#;
        assert!(matches!(
            parse_reply(long, 4, 4),
            Err(ProtocolError::BadGroups(_))
        ));
        // Two separate empty groups.
        let many =
            r#"{"groups":[{"ids":[1],"text":""},{"ids":[2],"text":"a"},{"ids":[3],"text":""}]}"#;
        assert!(matches!(
            parse_reply(many, 3, 4),
            Err(ProtocolError::BadGroups(_))
        ));
    }

    #[test]
    fn parse_reply_enforces_max_group_lines() {
        let raw = r#"{"groups":[{"ids":[1,2,3,4,5],"text":"a"}]}"#;
        assert!(parse_reply(raw, 5, 5).is_ok());
        // Small overshoot is tolerated (slack), a large one is not.
        assert!(parse_reply(raw, 5, 3).is_ok());
        assert!(matches!(
            parse_reply(raw, 5, 2),
            Err(ProtocolError::BadGroups(_))
        ));
    }

    #[test]
    fn parse_reply_ignores_trailing_text_after_object() {
        let raw = r#"{"groups":[{"ids":[1],"text":"a"}]} {"groups":[]} thanks"#;
        assert_eq!(parse_reply(raw, 1, 4).unwrap().groups.len(), 1);
    }

    #[test]
    fn parse_reply_rejects_garbage_and_missing_fields() {
        assert!(matches!(
            parse_reply("nope", 1, 4),
            Err(ProtocolError::InvalidJson(_))
        ));
        assert!(matches!(
            parse_reply(r#"{"groups":[{"ids":[1]}]}"#, 1, 4),
            Err(ProtocolError::InvalidJson(_))
        ));
        assert!(matches!(
            parse_reply(r#"{"lines":[]}"#, 1, 4),
            Err(ProtocolError::InvalidJson(_))
        ));
    }

    #[test]
    fn parse_reply_accepts_id_for_ids() {
        let r = parse_reply(r#"{"groups":[{"id":[1,2],"text":"a"}]}"#, 2, 4).unwrap();
        assert_eq!((r.groups[0].first, r.groups[0].last), (0, 1));
    }

    fn covered(r: &Reply) -> usize {
        r.groups.last().map_or(0, |g| g.last + 1)
    }

    #[test]
    fn partial_equals_strict_on_a_good_reply() {
        let raw = r#"{"groups":[{"ids":[1],"text":"a"},{"ids":[2],"text":"b"}],"open_tail":true}"#;
        assert_eq!(
            parse_reply_partial(raw, 2, 4).unwrap(),
            parse_reply(raw, 2, 4).unwrap()
        );
    }

    #[test]
    fn partial_keeps_groups_before_a_missing_quote() {
        // Real damage: `"ids:[3]` lost its closing quote.
        let raw = r#"{"groups":[{"ids":[1],"text":"a"},{"ids":[2],"text":"b"},{"ids:[3],"text":"c"},{"ids":[4],"text":"d"}]}"#;
        let r = parse_reply_partial(raw, 4, 4).unwrap();
        assert_eq!(covered(&r), 4, "the damaged key is repaired");
        assert_eq!(r.groups.len(), 4);
    }

    #[test]
    fn partial_keeps_prefix_of_truncated_reply() {
        let raw = r#"{"groups":[{"ids":[1,2],"text":"a"},{"ids":[3],"text":"b"},{"ids":[4],"te"#;
        let r = parse_reply_partial(raw, 6, 4).unwrap();
        assert_eq!(covered(&r), 3);
        assert_eq!(r.groups.len(), 2);
        assert!(!r.open_tail);
    }

    #[test]
    fn partial_stops_at_unrepairable_group() {
        let raw =
            r#"{"groups":[{"ids":[1],"text":"a"},{"ids":[2],"text":b},{"ids":[3],"text":"c"}]}"#;
        let r = parse_reply_partial(raw, 3, 4).unwrap();
        assert_eq!(covered(&r), 1, "later groups are not used past a hole");
    }

    #[test]
    fn partial_keeps_valid_prefix_of_misaligned_reply() {
        // Gap after group 2: ids 1-2 stay, the rest is dropped.
        let raw = r#"{"groups":[{"ids":[1,2],"text":"a"},{"ids":[4],"text":"b"}]}"#;
        let r = parse_reply_partial(raw, 4, 4).unwrap();
        assert_eq!((covered(&r), r.groups.len()), (2, 1));
        // Reply covering too few lines keeps what it has.
        let short = r#"{"groups":[{"ids":[1],"text":"a"},{"ids":[2],"text":"b"}]}"#;
        assert_eq!(covered(&parse_reply_partial(short, 4, 4).unwrap()), 2);
    }

    #[test]
    fn partial_never_covers_past_expected() {
        let raw = r#"{"groups":[{"ids":[1],"text":"a"},{"ids":[2,3],"text":"b"}]}"#;
        let r = parse_reply_partial(raw, 2, 4).unwrap();
        assert_eq!(covered(&r), 1);
    }

    #[test]
    fn partial_errors_when_nothing_is_usable() {
        assert!(parse_reply_partial("garbage", 2, 4).is_err());
        assert!(parse_reply_partial(r#"{"groups":[{"ids":[2],"text":"a"}]}"#, 2, 4).is_err());
        assert!(parse_reply_partial(r#"{"groups":[]}"#, 2, 4).is_err());
    }

    #[test]
    fn repair_leaves_string_values_alone() {
        let raw = r#"{"groups":[{"ids":[1],"text":"he said \"text:\" and {\"ids:[2]"},{"ids:[2],"text":"b"}]}"#;
        let r = parse_reply_partial(raw, 2, 4).unwrap();
        assert_eq!(r.groups.len(), 2);
        assert_eq!(r.groups[0].text, "he said \"text:\" and {\"ids:[2]");
        assert_eq!(
            repair_keys(r#"{"text":"a, "text:b"}"#),
            r#"{"text":"a, "text:b"}"#
        );
    }
}
