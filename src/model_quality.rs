//! Measured per-model translation quality (`assets/model-quality.json`),
//! shown by `chevren usage` and meant for a GUI model-menu tooltip.
//! Evidence: `docs/quality/2026-11-30-en-tr/`.

use std::sync::OnceLock;

use serde::Deserialize;

use crate::messages;

const RAW: &str = include_str!("../assets/model-quality.json");

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Entry {
    pub engine: String,
    pub model: String,
    pub overall: Option<f64>,
    pub accuracy: Option<f64>,
    pub fluency: Option<f64>,
    pub subtitle: Option<f64>,
    pub rank: Option<u32>,
    pub format_ok: Option<String>,
    pub secs_per_20_lines: Option<String>,
    pub sample_lines: u32,
    pub judges: Vec<String>,
    pub note: String,
}

#[derive(Debug, Deserialize)]
pub struct Table {
    pub schema: u32,
    pub measured: String,
    pub method: String,
    pub pairs: std::collections::BTreeMap<String, Vec<Entry>>,
}

/// The embedded table, parsed once.
pub fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| serde_json::from_str(RAW).expect("assets/model-quality.json is valid"))
}

fn pair_entries(source_lang: &str, target_lang: &str) -> Option<&'static [Entry]> {
    let key = format!(
        "{}-{}",
        source_lang.to_lowercase(),
        target_lang.to_lowercase()
    );
    table().pairs.get(&key).map(Vec::as_slice)
}

pub fn lookup(
    engine: &str,
    model: &str,
    source_lang: &str,
    target_lang: &str,
) -> Option<&'static Entry> {
    pair_entries(source_lang, target_lang)?
        .iter()
        .find(|e| e.engine == engine && e.model == model)
}

/// How many models of the pair have a measured rank.
pub fn ranked_count(source_lang: &str, target_lang: &str) -> usize {
    pair_entries(source_lang, target_lang)
        .map_or(0, |v| v.iter().filter(|e| e.rank.is_some()).count())
}

/// One-line Turkish tooltip for the GUI model menu.
pub fn tooltip_tr(entry: &Entry) -> String {
    let measured = &table().measured;
    match (entry.overall, entry.rank) {
        (Some(o), Some(r)) => messages::quality_tooltip(
            o,
            r,
            ranked_count_for(entry),
            entry.sample_lines,
            entry.judges.len(),
            measured,
        ),
        _ => messages::quality_tooltip_unmeasured(&entry.note, measured),
    }
}

fn ranked_count_for(entry: &Entry) -> usize {
    table()
        .pairs
        .values()
        .find(|v| v.iter().any(|e| std::ptr::eq(e, entry)))
        .map_or(0, |v| v.iter().filter(|e| e.rank.is_some()).count())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn en_tr() -> &'static [Entry] {
        pair_entries("en", "tr").unwrap()
    }

    #[test]
    fn json_parses() {
        assert_eq!(table().schema, 1);
        assert_eq!(en_tr().len(), 7);
    }

    #[test]
    fn lookup_hits_and_misses() {
        let e = lookup("gemini", "gemini-3.5-flash-lite", "en", "tr").unwrap();
        assert_eq!(e.rank, Some(1));
        assert!(lookup("openai_compat", "gemma4:e4b", "EN", "TR").is_some());
        assert!(lookup("gemini", "gemma4:e4b", "en", "tr").is_none());
        assert!(lookup("gemini", "gemini-3.5-flash-lite", "tr", "en").is_none());
        assert!(lookup("gemini", "nope", "en", "tr").is_none());
    }

    #[test]
    fn tooltip_text() {
        let e = lookup("gemini", "gemini-3.5-flash-lite", "en", "tr").unwrap();
        assert_eq!(
            tooltip_tr(e),
            "Türkçe çeviri: 7,9/10 · 1. sıra / 5 · 60 satır, 2 Claude hakemi (kör) · 2026-11-30"
        );
        let u = lookup("gemini", "gemini-3.8-flash", "en", "tr").unwrap();
        assert!(u.overall.is_none());
        assert_eq!(tooltip_tr(u), "Türkçe çeviri: ölçülemedi: 503 · 2026-11-30");
    }

    #[test]
    fn ranks_follow_overall_order() {
        let mut m: Vec<&Entry> = en_tr().iter().filter(|e| e.overall.is_some()).collect();
        m.sort_by(|a, b| b.overall.partial_cmp(&a.overall).unwrap());
        for (i, e) in m.iter().enumerate() {
            assert_eq!(e.rank, Some(i as u32 + 1), "{}", e.model);
        }
        assert_eq!(ranked_count("en", "tr"), m.len());
    }

    /// Recompute the table from the raw judge files and the key.
    #[test]
    fn numbers_match_the_evidence_files() {
        use serde_json::Value;
        use std::collections::BTreeMap;
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/quality/2026-11-30-en-tr");
        let read = |n: &str| -> Value {
            serde_json::from_str(&std::fs::read_to_string(dir.join(n)).unwrap()).unwrap()
        };
        let key = read("anahtar.json");
        let names = [
            ("lite", "gemini-3.5-flash-lite"),
            ("gemma4", "gemma4:e4b"),
            ("qwen35", "qwen3.5:9b"),
            ("aya", "aya-expanse:8b"),
            ("glm4", "glm4:9b"),
        ];
        // model -> (accuracy, fluency, subtitle, rank) samples
        let mut s: BTreeMap<String, [Vec<f64>; 4]> = BTreeMap::new();
        for judge in ["opus.json", "sonnet.json"] {
            for item in read(judge)["items"].as_array().unwrap() {
                let file = item["file"].as_str().unwrap();
                let model_of = |l: &str| {
                    let id = key[file][l]["model"].as_str().unwrap();
                    names.iter().find(|(k, _)| *k == id).unwrap().1.to_string()
                };
                for (l, sc) in item["scores"].as_object().unwrap() {
                    let v = s.entry(model_of(l)).or_default();
                    for (i, f) in ["accuracy", "fluency", "subtitle"].iter().enumerate() {
                        v[i].push(sc[*f].as_f64().unwrap());
                    }
                }
                for (r, l) in item["ranking"].as_array().unwrap().iter().enumerate() {
                    s.entry(model_of(l.as_str().unwrap())).or_default()[3].push(r as f64 + 1.0);
                }
            }
        }
        let mean = |v: &Vec<f64>| v.iter().sum::<f64>() / v.len() as f64;
        for (model, v) in &s {
            let e = en_tr().iter().find(|e| &e.model == model).unwrap();
            let (a, f, st) = (mean(&v[0]), mean(&v[1]), mean(&v[2]));
            assert!((e.accuracy.unwrap() - a).abs() < 0.01, "{model} accuracy");
            assert!((e.fluency.unwrap() - f).abs() < 0.01, "{model} fluency");
            assert!((e.subtitle.unwrap() - st).abs() < 0.01, "{model} subtitle");
            assert!(
                (e.overall.unwrap() - (a + f + st) / 3.0).abs() < 0.01,
                "{model} overall"
            );
            assert!((mean(&v[3]) - f64::from(e.rank.unwrap())).abs() < 1.0);
        }
        assert_eq!(s.len(), 5);
    }
}
