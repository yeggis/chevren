//! Engine chain: key/model fallback, protocol retry, batch splitting and
//! source-text fallback. Guarantees one output per input line, in order.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use crate::config::{ConfigError, EngineConfig, EngineKind};

use super::engine::{Engine, EngineError};
use super::gemini::GeminiEngine;
use super::openai::OpenAiCompatEngine;
use super::protocol::{BatchRequest, build_prompt, parse_reply};

/// Extra attempts on the same slot after a protocol error.
const PROTOCOL_RETRIES: usize = 2;

#[derive(Clone)]
pub struct Slot {
    pub engine: Arc<dyn Engine>,
    pub model: String,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Translated {
    pub text: String,
    pub translated: bool,
}

pub struct EngineChain {
    slots: Vec<Slot>,
    dead: Mutex<Vec<bool>>,
}

enum Outcome {
    Done(Vec<String>),
    /// Walk ended with no usable slot left.
    Exhausted,
    /// A slot kept returning protocol errors; try splitting.
    Split,
}

impl EngineChain {
    pub fn new(slots: Vec<Slot>) -> Self {
        let dead = Mutex::new(vec![false; slots.len()]);
        EngineChain { slots, dead }
    }

    /// Slot order: engines as configured, then models, then keys.
    pub fn from_config(engines: &[EngineConfig]) -> Result<Self, ConfigError> {
        let mut slots = Vec::new();
        for cfg in engines {
            let engine: Arc<dyn Engine> = match cfg.kind {
                EngineKind::Gemini => Arc::new(GeminiEngine::new(cfg.base_url.clone())),
                EngineKind::OpenaiCompat => {
                    let url = cfg.base_url.clone().ok_or_else(|| {
                        ConfigError::Parse("openai_compat engine requires base_url".into())
                    })?;
                    Arc::new(OpenAiCompatEngine::new(url))
                }
            };
            let keys: Vec<String> = if cfg.api_keys.is_empty() {
                match cfg.kind {
                    EngineKind::OpenaiCompat => vec![String::new()],
                    EngineKind::Gemini => Vec::new(),
                }
            } else {
                cfg.api_keys.clone()
            };
            for model in &cfg.models {
                for key in &keys {
                    slots.push(Slot {
                        engine: engine.clone(),
                        model: model.clone(),
                        key: key.clone(),
                    });
                }
            }
        }
        Ok(Self::new(slots))
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Always returns exactly `req.lines.len()` items, in input order.
    pub async fn translate(&self, req: &BatchRequest) -> Vec<Translated> {
        self.translate_boxed(req).await
    }

    fn translate_boxed<'a>(
        &'a self,
        req: &'a BatchRequest,
    ) -> Pin<Box<dyn Future<Output = Vec<Translated>> + Send + 'a>> {
        Box::pin(async move {
            let n = req.lines.len();
            if n == 0 {
                return Vec::new();
            }
            match self.attempt(req).await {
                Outcome::Done(texts) => texts
                    .into_iter()
                    .map(|text| Translated {
                        text,
                        translated: true,
                    })
                    .collect(),
                Outcome::Exhausted => source_fallback(&req.lines),
                Outcome::Split if n < 2 => source_fallback(&req.lines),
                Outcome::Split => {
                    let mid = n / 2;
                    let first = BatchRequest {
                        lines: req.lines[..mid].to_vec(),
                        ..req.clone()
                    };
                    let keep = req.context.len().max(1);
                    let mut ctx = req.context.clone();
                    ctx.extend(first.lines.iter().cloned());
                    let ctx = ctx[ctx.len().saturating_sub(keep)..].to_vec();
                    let second = BatchRequest {
                        context: ctx,
                        lines: req.lines[mid..].to_vec(),
                        ..req.clone()
                    };
                    let mut out = self.translate_boxed(&first).await;
                    out.extend(self.translate_boxed(&second).await);
                    out
                }
            }
        })
    }

    fn is_dead(&self, i: usize) -> bool {
        self.dead.lock().unwrap_or_else(|e| e.into_inner())[i]
    }

    fn mark_dead(&self, i: usize) {
        self.dead.lock().unwrap_or_else(|e| e.into_inner())[i] = true;
    }

    async fn attempt(&self, req: &BatchRequest) -> Outcome {
        let prompt = build_prompt(req);
        let expected = req.lines.len();
        let mut protocol_failed = false;
        for (i, slot) in self.slots.iter().enumerate() {
            if self.is_dead(i) {
                continue;
            }
            for try_no in 0..=PROTOCOL_RETRIES {
                match slot.engine.complete(&slot.model, &slot.key, &prompt).await {
                    Err(EngineError::RateLimited | EngineError::Auth) => {
                        self.mark_dead(i);
                        break;
                    }
                    Err(_) => break,
                    Ok(raw) => match parse_reply(&raw, expected) {
                        Ok(texts) => return Outcome::Done(texts),
                        Err(_) => {
                            if try_no == PROTOCOL_RETRIES {
                                protocol_failed = true;
                            }
                        }
                    },
                }
            }
            if protocol_failed {
                return Outcome::Split;
            }
        }
        Outcome::Exhausted
    }
}

fn source_fallback(lines: &[String]) -> Vec<Translated> {
    lines
        .iter()
        .map(|l| Translated {
            text: l.clone(),
            translated: false,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    type Handler = dyn Fn(&str, &str, &[String]) -> Result<String, EngineError> + Send + Sync;

    struct Fake {
        calls: Mutex<Vec<(String, String, usize)>>,
        handler: Box<Handler>,
    }

    #[async_trait::async_trait]
    impl Engine for Fake {
        async fn complete(
            &self,
            model: &str,
            key: &str,
            prompt: &str,
        ) -> Result<String, EngineError> {
            let json = prompt.rsplit("Input:\n").next().unwrap();
            let v: serde_json::Value = serde_json::from_str(json).unwrap();
            let lines: Vec<String> = v["lines"]
                .as_array()
                .unwrap()
                .iter()
                .map(|l| l["text"].as_str().unwrap().to_string())
                .collect();
            self.calls
                .lock()
                .unwrap()
                .push((model.into(), key.into(), lines.len()));
            (self.handler)(model, key, &lines)
        }
    }

    fn reply(texts: &[String]) -> String {
        let lines: Vec<_> = texts
            .iter()
            .enumerate()
            .map(|(i, t)| serde_json::json!({"id": i + 1, "text": format!("tr:{t}")}))
            .collect();
        serde_json::json!({ "lines": lines }).to_string()
    }

    fn fake(
        h: impl Fn(&str, &str, &[String]) -> Result<String, EngineError> + Send + Sync + 'static,
    ) -> Arc<Fake> {
        Arc::new(Fake {
            calls: Mutex::new(Vec::new()),
            handler: Box::new(h),
        })
    }

    fn slot(f: &Arc<Fake>, m: &str, k: &str) -> Slot {
        Slot {
            engine: f.clone(),
            model: m.into(),
            key: k.into(),
        }
    }

    fn req(lines: &[&str]) -> BatchRequest {
        BatchRequest {
            source_lang: "en".into(),
            target_lang: "tr".into(),
            context: vec![],
            lines: lines.iter().map(|s| s.to_string()).collect(),
            protected_names: vec![],
        }
    }

    fn calls(f: &Arc<Fake>) -> Vec<(String, String, usize)> {
        f.calls.lock().unwrap().clone()
    }

    #[tokio::test]
    async fn uses_next_key_then_next_model_on_rate_limit() {
        let f = fake(|m, k, lines| {
            if m == "m1" {
                Err(EngineError::RateLimited)
            } else {
                assert_eq!(k, "k1");
                Ok(reply(lines))
            }
        });
        let chain = EngineChain::new(vec![
            slot(&f, "m1", "k1"),
            slot(&f, "m1", "k2"),
            slot(&f, "m2", "k1"),
        ]);
        let out = chain.translate(&req(&["a"])).await;
        let order: Vec<(String, String)> = calls(&f).into_iter().map(|(m, k, _)| (m, k)).collect();
        assert_eq!(
            order,
            vec![
                ("m1".into(), "k1".into()),
                ("m1".into(), "k2".into()),
                ("m2".into(), "k1".into())
            ]
        );
        assert_eq!(
            out,
            vec![Translated {
                text: "tr:a".into(),
                translated: true
            }]
        );
    }

    #[tokio::test]
    async fn dead_slot_is_skipped_on_next_batch() {
        let f = fake(|m, _, lines| {
            if m == "m1" {
                Err(EngineError::RateLimited)
            } else {
                Ok(reply(lines))
            }
        });
        let chain = EngineChain::new(vec![slot(&f, "m1", "k"), slot(&f, "m2", "k")]);
        chain.translate(&req(&["a"])).await;
        chain.translate(&req(&["b"])).await;
        let models: Vec<String> = calls(&f).into_iter().map(|c| c.0).collect();
        assert_eq!(models, vec!["m1", "m2", "m2"]);
    }

    #[tokio::test]
    async fn transient_errors_do_not_kill_slot() {
        let f = fake(|_, k, lines| {
            if k == "k1" {
                Err(EngineError::Http(500))
            } else {
                Ok(reply(lines))
            }
        });
        let chain = EngineChain::new(vec![slot(&f, "m", "k1"), slot(&f, "m", "k2")]);
        chain.translate(&req(&["a"])).await;
        chain.translate(&req(&["b"])).await;
        let keys: Vec<String> = calls(&f).into_iter().map(|c| c.1).collect();
        assert_eq!(keys, vec!["k1", "k2", "k1", "k2"]);
    }

    #[tokio::test]
    async fn mismatch_splits_batch_and_keeps_alignment() {
        let f = fake(|_, _, lines| {
            if lines.len() == 4 {
                Ok(reply(&lines[..3]))
            } else {
                Ok(reply(lines))
            }
        });
        let chain = EngineChain::new(vec![slot(&f, "m", "k")]);
        let out = chain.translate(&req(&["a", "b", "c", "d"])).await;
        let texts: Vec<&str> = out.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(texts, vec!["tr:a", "tr:b", "tr:c", "tr:d"]);
        assert!(out.iter().all(|t| t.translated));
        let sizes: Vec<usize> = calls(&f).into_iter().map(|c| c.2).collect();
        assert_eq!(sizes, vec![4, 4, 4, 2, 2]);
    }

    #[tokio::test]
    async fn second_half_context_extends_with_first_half_source() {
        let seen = Arc::new(Mutex::new(Vec::<Vec<String>>::new()));
        let seen2 = seen.clone();
        let f = fake(move |_, _, lines| {
            if lines.len() == 4 {
                return Ok("garbage".into());
            }
            Ok(reply(lines))
        });
        // Capture contexts through a wrapper engine.
        struct Spy(Arc<Fake>, Arc<Mutex<Vec<Vec<String>>>>);
        #[async_trait::async_trait]
        impl Engine for Spy {
            async fn complete(&self, m: &str, k: &str, p: &str) -> Result<String, EngineError> {
                let v: serde_json::Value =
                    serde_json::from_str(p.rsplit("Input:\n").next().unwrap()).unwrap();
                let ctx = v["context"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|c| c.as_str().unwrap().to_string())
                    .collect();
                self.1.lock().unwrap().push(ctx);
                self.0.complete(m, k, p).await
            }
        }
        let chain = EngineChain::new(vec![Slot {
            engine: Arc::new(Spy(f.clone(), seen2)),
            model: "m".into(),
            key: "k".into(),
        }]);
        let mut r = req(&["a", "b", "c", "d"]);
        r.context = vec!["x".into(), "y".into()];
        chain.translate(&r).await;
        let ctxs = seen.lock().unwrap().clone();
        // 3 full-batch tries, then first half, then second half.
        assert_eq!(ctxs[3], vec!["x", "y"]);
        assert_eq!(ctxs[4], vec!["a", "b"]);
    }

    #[tokio::test]
    async fn single_line_failure_falls_back_to_source() {
        let f = fake(|_, _, _| Ok("not json".into()));
        let chain = EngineChain::new(vec![slot(&f, "m", "k")]);
        let out = chain.translate(&req(&["hello"])).await;
        assert_eq!(
            out,
            vec![Translated {
                text: "hello".into(),
                translated: false
            }]
        );
        assert_eq!(calls(&f).len(), 3);
    }

    #[tokio::test]
    async fn all_slots_rate_limited_falls_back_to_source() {
        let f = fake(|_, _, _| Err(EngineError::RateLimited));
        let chain = EngineChain::new(vec![slot(&f, "m1", "k"), slot(&f, "m2", "k")]);
        let out = chain.translate(&req(&["a", "b", "c"])).await;
        assert_eq!(out.len(), 3);
        assert!(out.iter().all(|t| !t.translated));
        assert_eq!(out[1].text, "b");
        // Subsequent batch makes no calls at all.
        chain.translate(&req(&["z"])).await;
        assert_eq!(calls(&f).len(), 2);
    }

    #[tokio::test]
    async fn empty_request_makes_no_calls() {
        let f = fake(|_, _, l| Ok(reply(l)));
        let chain = EngineChain::new(vec![slot(&f, "m", "k")]);
        assert!(chain.translate(&req(&[])).await.is_empty());
        assert!(calls(&f).is_empty());
    }

    #[test]
    fn from_config_orders_slots() {
        let engines = vec![
            EngineConfig {
                kind: EngineKind::Gemini,
                base_url: None,
                models: vec!["g1".into(), "g2".into()],
                api_keys: vec!["k1".into(), "k2".into()],
            },
            EngineConfig {
                kind: EngineKind::OpenaiCompat,
                base_url: Some("http://localhost:11434/v1".into()),
                models: vec!["llama".into()],
                api_keys: vec![],
            },
        ];
        let chain = EngineChain::from_config(&engines).unwrap();
        let got: Vec<(&str, &str)> = chain
            .slots
            .iter()
            .map(|s| (s.model.as_str(), s.key.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("g1", "k1"),
                ("g1", "k2"),
                ("g2", "k1"),
                ("g2", "k2"),
                ("llama", "")
            ]
        );
    }

    #[test]
    fn from_config_requires_base_url_for_openai_compat() {
        let engines = vec![EngineConfig {
            kind: EngineKind::OpenaiCompat,
            base_url: None,
            models: vec!["m".into()],
            api_keys: vec![],
        }];
        assert!(matches!(
            EngineChain::from_config(&engines),
            Err(ConfigError::Parse(_))
        ));
    }
}
