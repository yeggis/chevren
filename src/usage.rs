//! `chevren usage`: today's request count, limits and remaining requests per
//! model, built from the local usage file (`request-usage.json`) and the
//! configured engines. The data layer ([`UsageReport`]) is plain serde so a
//! GUI can read the `--json` form.
//!
//! JSON schema (version 1), printed by `chevren usage --json`:
//!
//! ```json
//! {
//!   "schema": 1,
//!   "day": "2026-11-30",              // Pacific quota day the counts belong to
//!   "now_unix": 1796000000,
//!   "resets_at_unix": 1796112000,     // next Pacific midnight (UTC seconds)
//!   "resets_in_secs": 12000,
//!   "local_counter_only": true,       // counts only chevren's own requests
//!   "quality_pair": "en-tr",           // optional: pair the quality fields refer to
//!   "models": [{
//!     "engine": "gemini",             // "gemini" | "openai_compat"
//!     "profile": "cloud",             // "cloud" | "local" (batch/timeout profile)
//!     "model": "gemini-3.5-flash-lite",
//!     "key": "a1b2c3d4e5f6",          // short key hash, "" when the engine has no key
//!     "used": 12,                     // requests today; null when exhausted
//!     "rpd": 500,                     // daily limit, null = unlimited/unknown
//!     "rpm": 15,                      // per-minute limit, null = unlimited
//!     "remaining": 488,               // null when rpd is null; 0 when exhausted
//!     "exhausted": false,             // a 429 declared the day spent
//!     "quality": {                    // optional: only when measured for the pair
//!       "overall": 7.94, "rank": 1, "ranked": 5,   // null when unmeasurable
//!       "measured": "2026-11-30", "tooltip": "Türkçe çeviri: ..."
//!     }
//!   }]
//! }
//! ```

use std::collections::BTreeSet;

use chrono::{DateTime, TimeZone};
use serde::{Deserialize, Serialize};

use crate::config::{EngineConfig, EngineKind};
use crate::messages;
use crate::translate::limit::{
    DAY_SPENT, Ledger, SlotLimit, entry, key_hash, next_reset_unix, pacific_day,
};

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelUsage {
    pub engine: String,
    /// `"cloud"` or `"local"`: the engine's batching/timeout profile.
    #[serde(default)]
    pub profile: String,
    pub model: String,
    pub key: String,
    pub used: Option<u32>,
    pub rpd: Option<u32>,
    pub rpm: Option<u32>,
    pub remaining: Option<u32>,
    pub exhausted: bool,
    /// Measured translation quality for the configured language pair
    /// (see `model_quality`); absent when nothing was measured for the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<Quality>,
}

/// Measured quality of one model (`overall` and `rank` are null when the
/// measurement failed).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Quality {
    pub overall: Option<f64>,
    pub rank: Option<u32>,
    pub ranked: usize,
    pub measured: String,
    pub tooltip: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageReport {
    pub schema: u32,
    pub day: String,
    pub now_unix: i64,
    pub resets_at_unix: i64,
    pub resets_in_secs: i64,
    pub local_counter_only: bool,
    pub models: Vec<ModelUsage>,
    /// `"en-tr"`-style pair the `quality` fields refer to; empty when unset.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub quality_pair: String,
}

/// One row per engine/model/key, in config order.
pub fn build_report(engines: &[EngineConfig], ledger: &Ledger, now_unix: i64) -> UsageReport {
    let counts = ledger.counts_at(now_unix);
    let reset = next_reset_unix(now_unix);
    let mut seen = BTreeSet::new();
    let mut models = Vec::new();
    for cfg in engines {
        let keys: Vec<&str> = if cfg.api_keys.is_empty() {
            vec![""]
        } else {
            cfg.api_keys.iter().map(String::as_str).collect()
        };
        let kind = match cfg.kind {
            EngineKind::Gemini => "gemini",
            EngineKind::OpenaiCompat => "openai_compat",
        };
        for model in &cfg.models {
            let limit = SlotLimit::resolve(cfg, model);
            for key in &keys {
                let hash = key_hash(key);
                if !seen.insert((kind, model.clone(), hash.clone())) {
                    continue;
                }
                let count = counts.get(&entry(&hash, model)).copied().unwrap_or(0);
                let exhausted = count >= DAY_SPENT;
                models.push(ModelUsage {
                    engine: kind.into(),
                    profile: cfg.profile().as_str().into(),
                    model: model.clone(),
                    key: if key.is_empty() { String::new() } else { hash },
                    used: (!exhausted).then_some(count),
                    rpd: limit.rpd,
                    rpm: limit.rpm,
                    remaining: if exhausted {
                        Some(0)
                    } else {
                        limit.rpd.map(|r| r.saturating_sub(count))
                    },
                    exhausted,
                    quality: None,
                });
            }
        }
    }
    UsageReport {
        schema: SCHEMA_VERSION,
        day: pacific_day(now_unix),
        now_unix,
        resets_at_unix: reset,
        resets_in_secs: reset - now_unix,
        local_counter_only: true,
        models,
        quality_pair: String::new(),
    }
}

/// Fill the `quality` fields from the embedded measurements for this pair.
pub fn attach_quality(report: &mut UsageReport, source_lang: &str, target_lang: &str) {
    use crate::model_quality as mq;
    let ranked = mq::ranked_count(source_lang, target_lang);
    for m in &mut report.models {
        m.quality = mq::lookup(&m.engine, &m.model, source_lang, target_lang).map(|e| Quality {
            overall: e.overall,
            rank: e.rank,
            ranked,
            measured: mq::table().measured.clone(),
            tooltip: mq::tooltip_tr(e),
        });
    }
    report.quality_pair = format!(
        "{}-{}",
        source_lang.to_lowercase(),
        target_lang.to_lowercase()
    );
}

pub fn to_json(report: &UsageReport) -> String {
    serde_json::to_string_pretty(report).unwrap_or_default()
}

fn count_cell(v: Option<u32>) -> String {
    v.map_or_else(
        || messages::mx().usage_unlimited.to_string(),
        |n| n.to_string(),
    )
}

/// Human table plus reset line and the honesty note; `tz` is the zone the
/// reset time is shown in (the local zone in the CLI).
pub fn format_table<Tz: TimeZone>(report: &UsageReport, tz: &Tz) -> String
where
    Tz::Offset: std::fmt::Display,
{
    if report.models.is_empty() {
        return format!("{}\n", messages::mx().usage_no_slots);
    }
    let with_quality = report.models.iter().any(|m| m.quality.is_some());
    let mut head: Vec<String> = vec![
        messages::mx().usage_col_model.into(),
        messages::mx().usage_col_profile.into(),
        messages::mx().usage_col_key.into(),
        messages::mx().usage_col_used.into(),
        messages::mx().usage_col_remaining.into(),
        messages::mx().usage_col_rpd.into(),
        messages::mx().usage_col_rpm.into(),
    ];
    if with_quality {
        let (s, t) = report.quality_pair.split_once('-').unwrap_or(("", ""));
        head.push(messages::usage_col_quality(s, t));
    }
    let mut rows: Vec<Vec<String>> = vec![head];
    for m in &report.models {
        let mut row = vec![
            m.model.clone(),
            m.profile.clone(),
            if m.key.is_empty() {
                "-".into()
            } else {
                m.key.clone()
            },
            m.used
                .map_or_else(|| messages::mx().usage_full.to_string(), |n| n.to_string()),
            if m.exhausted {
                "0".into()
            } else {
                m.remaining.map_or_else(|| "-".into(), |n| n.to_string())
            },
            count_cell(m.rpd),
            count_cell(m.rpm),
        ];
        if with_quality {
            row.push(match &m.quality {
                Some(Quality {
                    overall: Some(o),
                    rank: Some(r),
                    ranked,
                    ..
                }) => messages::usage_quality_cell(*o, *r, *ranked),
                Some(_) => messages::mx().usage_quality_unmeasured.into(),
                None => "-".into(),
            });
        }
        rows.push(row);
    }
    let mut widths = vec![0usize; rows[0].len()];
    for r in &rows {
        for (w, c) in widths.iter_mut().zip(r) {
            *w = (*w).max(c.chars().count());
        }
    }
    let mut out = String::new();
    for r in &rows {
        let line: Vec<String> = r
            .iter()
            .zip(&widths)
            .map(|(c, w)| format!("{c:<w$}"))
            .collect();
        out.push_str(line.join("  ").trim_end());
        out.push('\n');
    }
    let reset = DateTime::from_timestamp(report.resets_at_unix, 0)
        .map(|d| d.with_timezone(tz).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default();
    let mins = report.resets_in_secs.max(0) / 60;
    out.push('\n');
    out.push_str(&messages::usage_reset(&reset, mins / 60, mins % 60));
    out.push('\n');
    out.push_str(messages::mx().usage_note);
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;
    use std::collections::BTreeMap;

    fn gemini(models: &[&str], keys: &[&str]) -> EngineConfig {
        EngineConfig {
            kind: EngineKind::Gemini,
            base_url: None,
            models: models.iter().map(|s| s.to_string()).collect(),
            api_keys: keys.iter().map(|s| s.to_string()).collect(),
            thinking: None,
            timeout_secs: None,
            profile: None,
            batch_lines: None,
            first_batch_lines: None,
            rpm: BTreeMap::new(),
            rpd: BTreeMap::new(),
        }
    }

    /// 2026-11-30 12:00 UTC (04:00 PST); the Pacific day is 2026-11-30.
    const NOW: i64 = 1_796_040_000;

    fn fixture(dir: &std::path::Path, used: &str) -> Ledger {
        let path = dir.join("request-usage.json");
        std::fs::write(
            &path,
            format!(r#"{{"day":"2026-11-30","used":{{{used}}}}}"#),
        )
        .unwrap();
        Ledger::new(Some(path))
    }

    #[test]
    fn report_has_used_limits_remaining_and_never_the_key() {
        let dir = tempfile::tempdir().unwrap();
        let h = key_hash("SECRET");
        let l = fixture(
            dir.path(),
            &format!(r#""{h}:gemini-3.5-flash-lite":12,"{h}:gemini-2.5-flash":{DAY_SPENT}"#),
        );
        let cfg = gemini(
            &["gemini-3.5-flash-lite", "gemini-2.5-flash", "other"],
            &["SECRET"],
        );
        let r = build_report(&[cfg], &l, NOW);
        assert_eq!(r.day, "2026-11-30");
        assert_eq!(r.resets_at_unix, NOW + 20 * 3600); // 08:00 UTC next day
        assert_eq!(r.resets_in_secs, 20 * 3600);
        let a = &r.models[0];
        assert_eq!(
            (a.used, a.rpd, a.rpm, a.remaining, a.exhausted),
            (Some(12), Some(500), Some(15), Some(488), false)
        );
        assert_eq!(a.key, h);
        let b = &r.models[1];
        assert_eq!((b.used, b.remaining, b.exhausted), (None, Some(0), true));
        let c = &r.models[2];
        assert_eq!((c.used, c.rpd, c.remaining), (Some(0), None, None));
        let json = to_json(&r);
        assert!(!json.contains("SECRET"));
        let back: UsageReport = serde_json::from_str(&json).unwrap();
        assert_eq!(back, r);
        assert!(json.contains("\"schema\": 1") && json.contains("\"exhausted\": true"));
    }

    #[test]
    fn quality_column_and_json_field_only_when_measured() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = fixture(dir.path(), "0");
        let engines = [gemini(&["gemini-3.5-flash-lite", "other-model"], &["K1"])];
        let mut r = build_report(&engines, &ledger, 1_700_000_000);
        let plain = format_table(&r, &FixedOffset::east_opt(0).unwrap());
        assert!(!plain.contains("KALİTE"));
        assert!(!to_json(&r).contains("quality"));
        attach_quality(&mut r, "en", "tr");
        let t = format_table(&r, &FixedOffset::east_opt(0).unwrap());
        assert!(
            t.contains("KALİTE (EN→TR)") && t.contains("7,9/10 (1/5)"),
            "{t}"
        );
        let json = to_json(&r);
        assert!(json.contains("\"quality\"") && json.contains("\"rank\": 1"));
        let back: UsageReport = serde_json::from_str(&json).unwrap();
        assert_eq!(back, r);
        assert!(r.models[1].quality.is_none());
    }

    #[test]
    fn table_shows_full_unlimited_and_local_reset_time() {
        let dir = tempfile::tempdir().unwrap();
        let h = key_hash("K");
        let l = fixture(
            dir.path(),
            &format!(r#""{h}:gemini-3.5-flash-lite":3,"{h}:gemini-2.5-flash":{DAY_SPENT}"#),
        );
        let cfg = gemini(&["gemini-3.5-flash-lite", "gemini-2.5-flash", "x"], &["K"]);
        let r = build_report(&[cfg], &l, NOW);
        let t = format_table(&r, &FixedOffset::east_opt(3 * 3600).unwrap());
        assert!(t.starts_with("MODEL"), "{t}");
        assert!(t.contains(messages::mx().usage_full));
        assert!(t.contains(messages::mx().usage_unlimited));
        let line = t
            .lines()
            .find(|l| l.starts_with("gemini-3.5-flash-lite"))
            .unwrap();
        assert!(
            line.contains(&h) && line.contains(" 3 ") && line.contains("497"),
            "{line}"
        );
        // 08:00 UTC on Dec 1 is 11:00 at UTC+3; 20 hours away.
        assert!(
            t.contains("2026-12-01 11:00 yerel saat, 20 sa 0 dk sonra"),
            "{t}"
        );
        assert!(t.contains(messages::mx().usage_note));
    }

    #[test]
    fn yesterdays_file_counts_for_nothing_after_the_reset() {
        let dir = tempfile::tempdir().unwrap();
        let h = key_hash("K");
        let l = fixture(dir.path(), &format!(r#""{h}:gemini-3.5-flash-lite":400"#));
        let cfg = gemini(&["gemini-3.5-flash-lite"], &["K"]);
        let before = build_report(std::slice::from_ref(&cfg), &l, NOW);
        assert_eq!(before.models[0].used, Some(400));
        let after = build_report(&[cfg], &l, before.resets_at_unix);
        assert_eq!(after.day, "2026-12-01");
        assert_eq!(after.models[0].used, Some(0));
        assert_eq!(after.models[0].remaining, Some(500));
    }

    #[test]
    fn missing_file_duplicates_and_empty_config() {
        let l = Ledger::new(Some("/nonexistent/dir/usage.json".into()));
        let cfg = gemini(&["gemini-2.5-flash", "gemini-2.5-flash"], &["K", "K"]);
        let r = build_report(&[cfg], &l, NOW);
        assert_eq!(r.models.len(), 1);
        assert_eq!(r.models[0].used, Some(0));
        let empty = build_report(&[], &l, NOW);
        assert!(
            format_table(&empty, &FixedOffset::east_opt(0).unwrap())
                .contains(messages::mx().usage_no_slots)
        );
    }
}
