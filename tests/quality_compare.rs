//! Manual translation-quality comparison across Gemini models (real requests).
//!
//! Translates the golden set in `tests/fixtures/quality/` (en -> tr) with the
//! production pipeline, one request per file per model, and writes JSON.
//!
//! Run: `CHEVREN_QUALITY_OUT=/path/out.json cargo test --test quality_compare \
//!       -- --ignored --nocapture` (optional `CHEVREN_QUALITY_MODELS=a,b,c`;
//! `ollama:<model>[@<effort>]` uses the local Ollama server (`@none` sends
//! `reasoning_effort: none`, needed for thinking models such as `qwen3.5:9b`); optional `CHEVREN_QUALITY_FILES`
//! limits the fixture files; optional `CHEVREN_QUALITY_KEY_FILE=/path` reads the
//! Gemini API key from that file instead of the config's gemini engine key).

use std::ops::ControlFlow;
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use chevren::config::{Config, EngineKind};
use chevren::cue::Origin;
use chevren::pipeline::translate_cues;
use chevren::subtitle::vtt::parse_vtt;
use chevren::translate::engine::request_timeout;
use chevren::translate::protocol::parse_reply;
use chevren::translate::{
    Engine, EngineChain, EngineError, GeminiEngine, OpenAiCompatEngine, Slot,
};
use serde_json::json;

const DEFAULT_MODELS: &str = "gemini-3.5-flash-lite,gemini-3.6-flash,gemini-3.8-flash";
/// Local Ollama, OpenAI-compatible endpoint.
const OLLAMA_URL: &str = "http://localhost:11434/v1";
const FILES: [(&str, Origin); 3] = [
    ("channel", Origin::Channel),
    ("auto", Origin::Auto),
    ("whisper", Origin::Whisper),
];

/// Lets exactly one real call through; every later call fails at once, so the
/// chain's own retry/split paths cannot spend more requests. Keeps the raw
/// reply of that call.
struct OneShot {
    inner: Box<dyn Engine>,
    calls: AtomicUsize,
    raw: Mutex<Option<String>>,
}

#[async_trait::async_trait]
impl Engine for OneShot {
    async fn complete(&self, model: &str, key: &str, prompt: &str) -> Result<String, EngineError> {
        if self.calls.fetch_add(1, Ordering::SeqCst) > 0 {
            return Err(EngineError::Http(599));
        }
        let out = self.inner.complete(model, key, prompt).await;
        *self.raw.lock().unwrap() = Some(match &out {
            Ok(text) => text.clone(),
            Err(e) => format!("ERROR: {e:?}"),
        });
        out
    }
}

#[ignore]
#[tokio::test]
async fn compare_models_on_golden_set() {
    let out_path = std::env::var("CHEVREN_QUALITY_OUT").expect("CHEVREN_QUALITY_OUT must be set");
    let models: Vec<String> = std::env::var("CHEVREN_QUALITY_MODELS")
        .unwrap_or_else(|_| DEFAULT_MODELS.to_string())
        .split(',')
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty())
        .collect();

    let mut cfg = Config::load_or_init(&Config::default_path())
        .expect("config loads")
        .with_langs(Some("en".into()), Some("tr".into()));
    let eng = cfg
        .engines
        .iter()
        .find(|e| e.kind == EngineKind::Gemini)
        .expect("config has a gemini engine")
        .clone();
    let key = match std::env::var("CHEVREN_QUALITY_KEY_FILE") {
        Ok(path) => {
            let raw = std::fs::read_to_string(&path).unwrap_or_else(|e| {
                panic!(
                    "CHEVREN_QUALITY_KEY_FILE ({path}) is unreadable: {}",
                    e.kind()
                )
            });
            let key = raw.trim().to_string();
            assert!(
                !key.is_empty(),
                "CHEVREN_QUALITY_KEY_FILE ({path}) is empty"
            );
            key
        }
        Err(_) => eng
            .api_keys
            .first()
            .expect("gemini engine has an api key")
            .clone(),
    };
    // One request per file: the whole file fits one regular batch.
    cfg.batch_lines = 1000;
    cfg.first_batch_lines = 1000;

    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/quality");
    let mut results = Vec::new();
    for model in &models {
        // Only the thinking-capable flash models get "low"; lite keeps the config's value.
        let thinking = if model.contains("flash") && !model.contains("lite") {
            Some("low".to_string())
        } else {
            eng.thinking.clone()
        };
        let only = std::env::var("CHEVREN_QUALITY_FILES").ok();
        // `ollama:<model>` runs on the local Ollama server (no quota).
        // The part after the last '@' is the reasoning effort (model names hold ':').
        let (local, local_effort) = match model.strip_prefix("ollama:") {
            Some(rest) => match rest.rsplit_once('@') {
                Some((m, e)) => (Some(m), Some(e.to_string())),
                None => (Some(rest), None),
            },
            None => (None, None),
        };
        for (name, origin) in FILES {
            if only
                .as_deref()
                .is_some_and(|o| !o.split(',').any(|f| f == name))
            {
                continue;
            }
            let text = std::fs::read_to_string(dir.join(format!("{name}.vtt"))).unwrap();
            let source = parse_vtt(&text, origin).unwrap();
            let engine = Arc::new(OneShot {
                inner: if local.is_some() {
                    Box::new(
                        OpenAiCompatEngine::new(
                            OLLAMA_URL.to_string(),
                            std::time::Duration::from_secs(600),
                        )
                        .with_thinking(local_effort.clone()),
                    )
                } else {
                    Box::new(
                        GeminiEngine::new(eng.base_url.clone(), request_timeout(eng.timeout_secs))
                            .with_thinking(thinking.clone()),
                    )
                },
                calls: AtomicUsize::new(0),
                raw: Mutex::new(None),
            });
            let chain = EngineChain::new(vec![Slot {
                engine: engine.clone(),
                model: local.unwrap_or(model).to_string(),
                key: if local.is_some() {
                    String::new()
                } else {
                    key.clone()
                },
            }]);
            let t0 = Instant::now();
            let out = translate_cues(&source, &chain, &cfg, |_| async {
                ControlFlow::Continue(())
            })
            .await;
            let wall_ms = t0.elapsed().as_millis() as u64;
            let raw = engine.raw.lock().unwrap().clone();
            let groups: Vec<_> = raw
                .as_deref()
                .and_then(|r| parse_reply(r, source.len(), cfg.max_group_lines).ok())
                .map(|rep| {
                    rep.groups
                        .iter()
                        .map(|g| {
                            let src = &source[g.first..=g.last];
                            json!({
                                "source_text": src.iter().map(|c| c.text.as_str()).collect::<Vec<_>>().join(" "),
                                "source_start_ms": src[0].start_ms,
                                "source_end_ms": src[src.len() - 1].end_ms,
                                "translated_text": g.text,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let events: Vec<_> = out
                .cues
                .iter()
                .map(|c| json!({"start_ms": c.start_ms, "end_ms": c.end_ms, "text": c.text, "untranslated": c.untranslated}))
                .collect();
            eprintln!(
                "{model} {name}: {wall_ms}ms requests={} untranslated={}",
                chain.request_count(),
                out.untranslated
            );
            results.push(json!({
                "model": model,
                "thinking": thinking,
                "raw": raw,
                "file": name,
                "source_lines": source.len(),
                "wall_ms": wall_ms,
                "requests": chain.request_count(),
                "real_calls": engine.calls.load(Ordering::SeqCst).min(1),
                "untranslated": out.untranslated,
                "groups": groups,
                "events": events,
            }));
        }
    }
    std::fs::write(&out_path, serde_json::to_string_pretty(&results).unwrap()).unwrap();
}

#[test]
fn golden_files_parse() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/quality");
    for (name, origin) in FILES {
        let text = std::fs::read_to_string(dir.join(format!("{name}.vtt"))).unwrap();
        let cues = parse_vtt(&text, origin).unwrap();
        assert!(cues.len() >= 14, "{name}: {}", cues.len());
    }
}
