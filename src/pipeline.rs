//! Progressive batched translation: a small first batch for fast first
//! output, regular batches after, each with preceding source lines as context.

use std::future::Future;
use std::ops::ControlFlow;

use crate::config::Config;
use crate::cue::Cue;
use crate::translate::{BatchRequest, EngineChain};

#[derive(Debug, Clone, PartialEq)]
pub struct PipelineOutput {
    pub cues: Vec<Cue>,
    /// Lines left in the source language because no engine could translate them.
    pub untranslated: usize,
    /// True when `on_batch` asked to stop while cues were still unprocessed.
    pub stopped: bool,
}

/// Translates `source` batch by batch. `on_batch` receives all output so far
/// after each batch; returning `Break` stops immediately. A `Break` after the
/// final batch does not count as stopped: the run is complete.
pub async fn translate_cues<F, Fut>(
    source: &[Cue],
    chain: &EngineChain,
    cfg: &Config,
    mut on_batch: F,
) -> PipelineOutput
where
    F: FnMut(&[Cue]) -> Fut,
    Fut: Future<Output = ControlFlow<()>>,
{
    let first = cfg.first_batch_lines.max(1);
    let regular = cfg.batch_lines.max(1);
    let mut cues: Vec<Cue> = Vec::with_capacity(source.len());
    let mut untranslated = 0;
    let mut start = 0;
    let mut stopped = false;

    while start < source.len() {
        let size = if start == 0 { first } else { regular };
        let end = (start + size).min(source.len());
        let ctx_start = start.saturating_sub(cfg.context_lines);
        let req = BatchRequest {
            source_lang: cfg.source_lang.clone(),
            target_lang: cfg.target_lang.clone(),
            context: source[ctx_start..start]
                .iter()
                .map(|c| c.text.clone())
                .collect(),
            lines: source[start..end].iter().map(|c| c.text.clone()).collect(),
            protected_names: cfg.protected_names.clone(),
        };
        let translated = chain.translate(&req).await;
        for (src, t) in source[start..end].iter().zip(translated) {
            if !t.translated {
                untranslated += 1;
            }
            cues.push(Cue {
                start_ms: src.start_ms,
                end_ms: src.end_ms,
                text: t.text,
                origin: src.origin,
            });
        }
        start = end;
        if on_batch(&cues).await.is_break() {
            stopped = start < source.len();
            break;
        }
    }

    PipelineOutput {
        cues,
        untranslated,
        stopped,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cue::Origin;
    use crate::translate::{Engine, EngineError, Slot};
    use std::sync::{Arc, Mutex};

    type Handler = dyn Fn(usize) -> Result<(), EngineError> + Send + Sync;

    /// Records (line count, context) per call; `handler(call_index)` may fail it.
    struct Fake {
        calls: Mutex<Vec<(usize, Vec<String>)>>,
        handler: Box<Handler>,
    }

    #[async_trait::async_trait]
    impl Engine for Fake {
        async fn complete(&self, _m: &str, _k: &str, prompt: &str) -> Result<String, EngineError> {
            let json = prompt.rsplit("Input:\n").next().unwrap();
            let v: serde_json::Value = serde_json::from_str(json).unwrap();
            let lines: Vec<String> = v["lines"]
                .as_array()
                .unwrap()
                .iter()
                .map(|l| l["text"].as_str().unwrap().to_string())
                .collect();
            let ctx: Vec<String> = v["context"]
                .as_array()
                .unwrap()
                .iter()
                .map(|l| l.as_str().unwrap().to_string())
                .collect();
            let idx = {
                let mut c = self.calls.lock().unwrap();
                c.push((lines.len(), ctx));
                c.len() - 1
            };
            (self.handler)(idx)?;
            let out: Vec<_> = lines
                .iter()
                .enumerate()
                .map(|(i, t)| serde_json::json!({"id": i + 1, "text": format!("tr:{t}")}))
                .collect();
            Ok(serde_json::json!({ "lines": out }).to_string())
        }
    }

    fn setup(
        h: impl Fn(usize) -> Result<(), EngineError> + Send + Sync + 'static,
    ) -> (Arc<Fake>, EngineChain) {
        let f = Arc::new(Fake {
            calls: Mutex::new(Vec::new()),
            handler: Box::new(h),
        });
        let chain = EngineChain::new(vec![Slot {
            engine: f.clone(),
            model: "m".into(),
            key: "k".into(),
        }]);
        (f, chain)
    }

    fn cues(n: usize) -> Vec<Cue> {
        (0..n)
            .map(|i| Cue {
                start_ms: i as u64 * 1000,
                end_ms: i as u64 * 1000 + 900,
                text: format!("line{i}"),
                origin: if i % 2 == 0 {
                    Origin::Auto
                } else {
                    Origin::Channel
                },
            })
            .collect()
    }

    fn cfg(first: usize, batch: usize, ctx: usize) -> Config {
        Config {
            first_batch_lines: first,
            batch_lines: batch,
            context_lines: ctx,
            ..Config::default()
        }
    }

    fn sizes(f: &Arc<Fake>) -> Vec<usize> {
        f.calls.lock().unwrap().iter().map(|c| c.0).collect()
    }

    #[tokio::test]
    async fn batches_are_first_small_then_regular() {
        let (f, chain) = setup(|_| Ok(()));
        let mut seen = Vec::new();
        let out = translate_cues(&cues(50), &chain, &cfg(8, 30, 5), |o| {
            seen.push(o.len());
            std::future::ready(ControlFlow::Continue(()))
        })
        .await;
        assert_eq!(sizes(&f), vec![8, 30, 12]);
        assert_eq!(seen, vec![8, 38, 50]);
        assert!(!out.stopped);
        assert_eq!(out.untranslated, 0);
        assert_eq!(out.cues[0].text, "tr:line0");
    }

    #[tokio::test]
    async fn context_is_previous_source_lines() {
        let (f, chain) = setup(|_| Ok(()));
        translate_cues(&cues(20), &chain, &cfg(8, 30, 5), |_| {
            std::future::ready(ControlFlow::Continue(()))
        })
        .await;
        let calls = f.calls.lock().unwrap().clone();
        assert!(calls[0].1.is_empty());
        let expect: Vec<String> = (3..8).map(|i| format!("line{i}")).collect();
        assert_eq!(calls[1].1, expect);
    }

    #[tokio::test]
    async fn timings_and_count_preserved() {
        let (_f, chain) = setup(|_| Ok(()));
        let src = cues(50);
        let out = translate_cues(&src, &chain, &cfg(8, 30, 5), |_| {
            std::future::ready(ControlFlow::Continue(()))
        })
        .await;
        assert_eq!(out.cues.len(), src.len());
        for (a, b) in out.cues.iter().zip(&src) {
            assert_eq!(
                (a.start_ms, a.end_ms, a.origin),
                (b.start_ms, b.end_ms, b.origin)
            );
        }
    }

    #[tokio::test]
    async fn counts_untranslated() {
        let (_f, chain) = setup(|i| {
            if i >= 1 {
                Err(EngineError::RateLimited)
            } else {
                Ok(())
            }
        });
        let src = cues(38);
        let out = translate_cues(&src, &chain, &cfg(8, 30, 5), |_| {
            std::future::ready(ControlFlow::Continue(()))
        })
        .await;
        assert_eq!(out.untranslated, 30);
        assert_eq!(out.cues.len(), 38);
        assert_eq!(out.cues[10].text, "line10");
        assert_eq!(out.cues[0].text, "tr:line0");
    }

    #[tokio::test]
    async fn stops_when_callback_breaks() {
        let (f, chain) = setup(|_| Ok(()));
        let out = translate_cues(&cues(50), &chain, &cfg(8, 30, 5), |_| {
            std::future::ready(ControlFlow::Break(()))
        })
        .await;
        assert_eq!(sizes(&f), vec![8]);
        assert!(out.stopped);
        assert_eq!(out.cues.len(), 8);
    }

    #[tokio::test]
    async fn break_after_final_batch_is_not_stopped() {
        let (f, chain) = setup(|_| Ok(()));
        let out = translate_cues(&cues(8), &chain, &cfg(8, 30, 5), |_| {
            std::future::ready(ControlFlow::Break(()))
        })
        .await;
        assert_eq!(sizes(&f), vec![8]);
        assert!(!out.stopped);
        assert_eq!(out.cues.len(), 8);
    }

    #[tokio::test]
    async fn zero_batch_sizes_are_clamped() {
        let (f, chain) = setup(|_| Ok(()));
        let out = translate_cues(&cues(3), &chain, &cfg(0, 0, 0), |_| {
            std::future::ready(ControlFlow::Continue(()))
        })
        .await;
        assert_eq!(sizes(&f), vec![1, 1, 1]);
        assert_eq!(out.cues.len(), 3);
    }
}
