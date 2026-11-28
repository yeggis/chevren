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
    pub protected_names: Vec<String>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ProtocolError {
    #[error("invalid JSON in reply: {0}")]
    InvalidJson(String),
    #[error("line count mismatch: expected {expected}, got {got}")]
    CountMismatch { expected: usize, got: usize },
    #[error("reply ids are not exactly 1..=N")]
    BadIds,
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
    let mut p = format!(
        "You are a professional subtitle translator. Translate the subtitle lines from {src} to {dst}.\n\
         \n\
         Rules:\n\
         - Output one translation for every id: exactly one line per id, no merging, no splitting, no omissions.\n\
         - Use natural, spoken {dst}, as a native speaker would say it.\n\
         - \"context\" is only for understanding the meaning. Do NOT translate it and do NOT output it.\n\
         - Reply with ONLY this JSON, nothing else: {{\"lines\":[{{\"id\":1,\"text\":\"...\"}}]}}\n"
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
        .map(|(i, t)| json!({"id": i + 1, "text": t}))
        .collect();
    let input = json!({"context": req.context, "lines": lines});
    p.push_str("\nInput:\n");
    p.push_str(&input.to_string());
    p
}

#[derive(Deserialize)]
struct Reply {
    lines: Vec<ReplyLine>,
}

#[derive(Deserialize)]
struct ReplyLine {
    id: u64,
    text: String,
}

pub fn parse_reply(raw: &str, expected: usize) -> Result<Vec<String>, ProtocolError> {
    let start = raw
        .find('{')
        .ok_or_else(|| ProtocolError::InvalidJson("no JSON object found".into()))?;
    let end = raw
        .rfind('}')
        .filter(|e| *e > start)
        .ok_or_else(|| ProtocolError::InvalidJson("no JSON object found".into()))?;
    let reply: Reply = serde_json::from_str(&raw[start..=end])
        .map_err(|e| ProtocolError::InvalidJson(e.to_string()))?;
    if reply.lines.len() != expected {
        return Err(ProtocolError::CountMismatch {
            expected,
            got: reply.lines.len(),
        });
    }
    let mut slots: Vec<Option<String>> = vec![None; expected];
    for l in reply.lines {
        let idx = usize::try_from(l.id)
            .ok()
            .and_then(|i| i.checked_sub(1))
            .filter(|i| *i < expected)
            .ok_or(ProtocolError::BadIds)?;
        if slots[idx].is_some() {
            return Err(ProtocolError::BadIds);
        }
        slots[idx] = Some(l.text);
    }
    Ok(slots.into_iter().flatten().collect())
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
            protected_names: names.iter().map(|s| s.to_string()).collect(),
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
    fn prompt_never_hardcodes_direction() {
        let p = build_prompt(&req("tr", "en", &[]));
        assert!(p.contains("from Turkish to English"));
        assert_eq!(language_name("en-US"), "English");
        assert_eq!(language_name("xx"), "xx");
    }

    #[test]
    fn parse_reply_accepts_fenced_json() {
        let raw = "Sure!\n```json\n{\"lines\":[{\"id\":1,\"text\":\"a\"},{\"id\":2,\"text\":\"b\"}]}\n```\n";
        assert_eq!(parse_reply(raw, 2).unwrap(), vec!["a", "b"]);
    }

    #[test]
    fn parse_reply_orders_by_id() {
        let raw = r#"{"lines":[{"id":2,"text":"b"},{"id":1,"text":"a"}]}"#;
        assert_eq!(parse_reply(raw, 2).unwrap(), vec!["a", "b"]);
    }

    #[test]
    fn parse_reply_detects_count_mismatch() {
        let raw = r#"{"lines":[{"id":1,"text":"a"},{"id":2,"text":"b"}]}"#;
        assert_eq!(
            parse_reply(raw, 3),
            Err(ProtocolError::CountMismatch {
                expected: 3,
                got: 2
            })
        );
    }

    #[test]
    fn parse_reply_detects_bad_ids() {
        for raw in [
            r#"{"lines":[{"id":1,"text":"a"},{"id":1,"text":"b"}]}"#,
            r#"{"lines":[{"id":1,"text":"a"},{"id":3,"text":"b"}]}"#,
            r#"{"lines":[{"id":0,"text":"a"},{"id":1,"text":"b"}]}"#,
        ] {
            assert_eq!(parse_reply(raw, 2), Err(ProtocolError::BadIds));
        }
    }

    #[test]
    fn parse_reply_rejects_garbage_and_missing_text() {
        assert!(matches!(
            parse_reply("nope", 1),
            Err(ProtocolError::InvalidJson(_))
        ));
        assert!(matches!(
            parse_reply(r#"{"lines":[{"id":1}]}"#, 1),
            Err(ProtocolError::InvalidJson(_))
        ));
    }
}
