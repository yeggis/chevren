//! Progressive batched translation: a small first batch for fast first
//! output, regular batches after, each with preceding source lines as context.

use std::future::Future;
use std::ops::ControlFlow;

use crate::config::Config;
use crate::cue::Cue;
use crate::subtitle::layout::{finalize_timing, layout_group};
use crate::translate::{BatchRequest, EngineChain};

#[derive(Debug, Clone, PartialEq)]
pub struct PipelineOutput {
    pub cues: Vec<Cue>,
    /// Lines left in the source language because no engine could translate them.
    pub untranslated: usize,
    /// True when `on_batch` asked to stop while cues were still unprocessed.
    pub stopped: bool,
    /// Trailing source cues withheld because their sentence continues past
    /// the end of `source` (only with `hold_tail`); the caller prepends them
    /// to the next source. Never counted in `untranslated`.
    pub held: usize,
}

/// Translates `source` batch by batch, grouping caption lines into sentences.
/// Each group is laid out (split into short, line-broken events inside the
/// group's source span) and timing is finalized over the whole output. A sentence
/// the engine reports as continuing past a batch (`open_tail`) is carried to
/// the front of the next batch instead of being output. `on_batch` receives
/// all output so far after each batch that produced cues; returning `Break`
/// stops immediately. A `Break` after the final batch does not count as
/// stopped: the run is complete.
pub async fn translate_cues<F, Fut>(
    source: &[Cue],
    chain: &EngineChain,
    cfg: &Config,
    on_batch: F,
) -> PipelineOutput
where
    F: FnMut(&[Cue]) -> Fut,
    Fut: Future<Output = ControlFlow<()>>,
{
    translate_cues_ctx(source, &[], false, true, chain, cfg, on_batch).await
}

/// Like [`translate_cues`], but the first request also sees `prefix` (source
/// lines that precede `source`, e.g. the previous Whisper window) as context.
/// With `hold_tail`, an `open_tail` reply on the last batch withholds that
/// last group too (see [`PipelineOutput::held`]) so a sentence cut at the
/// end of `source` is translated whole together with what follows.
/// `small_first` sends only `first_batch_lines` in the first request (for a
/// fast first subtitle); without it every request is a regular batch, which
/// saves requests when output is not waited for line by line.
pub async fn translate_cues_ctx<F, Fut>(
    source: &[Cue],
    prefix: &[String],
    hold_tail: bool,
    small_first: bool,
    chain: &EngineChain,
    cfg: &Config,
    mut on_batch: F,
) -> PipelineOutput
where
    F: FnMut(&[Cue]) -> Fut,
    Fut: Future<Output = ControlFlow<()>>,
{
    // Batches are sized for the primary engine; a smaller fallback engine
    // gets them in chunks (see `EngineChain`).
    let (first_lines, regular) = chain.batch_plan(cfg);
    let first = if small_first { first_lines } else { regular };
    let mut cues: Vec<Cue> = Vec::with_capacity(source.len());
    // Laid-out events before duration/gap finalization (which needs the next cue).
    let mut laid: Vec<Cue> = Vec::with_capacity(source.len());
    let mut untranslated = 0;
    // `start`: first line not yet sent in any request. `carried`: lines just
    // before `start` that were sent before but not yet output.
    let mut start = 0;
    let mut carried = 0;
    let mut stopped = false;
    let mut held = 0;

    while start < source.len() {
        let size = if start == 0 { first } else { regular };
        let end = (start + size).min(source.len());
        let req_start = start - carried;
        let ctx_start = req_start.saturating_sub(cfg.context_lines);
        let req = BatchRequest {
            source_lang: cfg.source_lang.clone(),
            target_lang: cfg.target_lang.clone(),
            context: {
                let have = req_start - ctx_start;
                let need = cfg.context_lines.saturating_sub(have).min(prefix.len());
                prefix[prefix.len() - need..]
                    .iter()
                    .cloned()
                    .chain(source[ctx_start..req_start].iter().map(|c| c.text.clone()))
                    .collect()
            },
            lines: source[req_start..end]
                .iter()
                .map(|c| c.text.clone())
                .collect(),
            durations_ms: source[req_start..end]
                .iter()
                .map(|c| c.end_ms.saturating_sub(c.start_ms))
                .collect(),
            protected_names: cfg.protected_names.clone(),
            max_group_lines: cfg.max_group_lines.max(1),
        };
        let translation = chain.translate(&req).await;
        let mut groups = translation.groups;
        carried = 0;
        let last_batch = end >= source.len();
        if translation.open_tail && (!last_batch || hold_tail) {
            if let Some(tail) = groups.last() {
                let tail_len = tail.last - tail.first + 1;
                // Keep the next request within 2x the regular batch size.
                if tail_len <= regular {
                    if last_batch {
                        held = tail_len;
                    } else {
                        carried = tail_len;
                    }
                    groups.pop();
                }
            }
        }
        let mut produced = false;
        for g in groups {
            let slice = &source[req_start + g.first..=req_start + g.last];
            if !g.translated {
                untranslated += g.last - g.first + 1;
            }
            let lang = if g.translated {
                &cfg.target_lang
            } else {
                &cfg.source_lang
            };
            let mut events = layout_group(&g.text, slice, lang, &cfg.layout);
            if !g.translated {
                for e in &mut events {
                    e.untranslated = true;
                }
            }
            laid.extend(events);
            produced = true;
        }
        if produced {
            cues = laid.clone();
            finalize_timing(&mut cues, &cfg.layout);
        }
        start = end;
        if cues.is_empty() {
            // Nothing displayable yet (everything is carried); keep going.
            continue;
        }
        if on_batch(&cues).await.is_break() {
            stopped = start < source.len();
            break;
        }
    }

    PipelineOutput {
        cues,
        untranslated,
        stopped,
        held,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cue::Origin;
    use crate::subtitle::layout::LayoutRules;
    use crate::translate::{Engine, EngineError, Slot};
    use std::sync::{Arc, Mutex};

    type Handler = dyn Fn(usize) -> Result<(), EngineError> + Send + Sync;
    /// `(call index, line count) -> (group sizes, open_tail)`.
    type Plan = dyn Fn(usize, usize) -> (Vec<usize>, bool) + Send + Sync;

    /// Records (lines, context) per call; `handler(call_index)` may fail it and
    /// `plan` decides the grouping of the reply (default: one group per line).
    struct Fake {
        calls: Mutex<Vec<(Vec<String>, Vec<String>)>>,
        handler: Box<Handler>,
        plan: Box<Plan>,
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
            let n = lines.len();
            let idx = {
                let mut c = self.calls.lock().unwrap();
                c.push((lines.clone(), ctx));
                c.len() - 1
            };
            (self.handler)(idx)?;
            let (sizes, open_tail) = (self.plan)(idx, n);
            assert_eq!(sizes.iter().sum::<usize>(), n, "bad test plan");
            let mut at = 0;
            let groups: Vec<_> = sizes
                .iter()
                .map(|k| {
                    let ids: Vec<usize> = (at + 1..=at + k).collect();
                    let text = format!("tr:{}", lines[at..at + k].join("+"));
                    at += k;
                    serde_json::json!({"ids": ids, "text": text})
                })
                .collect();
            Ok(serde_json::json!({ "groups": groups, "open_tail": open_tail }).to_string())
        }
    }

    fn singles(_: usize, n: usize) -> (Vec<usize>, bool) {
        (vec![1; n], false)
    }

    fn setup(
        h: impl Fn(usize) -> Result<(), EngineError> + Send + Sync + 'static,
    ) -> (Arc<Fake>, EngineChain) {
        setup_plan(h, singles)
    }

    fn setup_plan(
        h: impl Fn(usize) -> Result<(), EngineError> + Send + Sync + 'static,
        plan: impl Fn(usize, usize) -> (Vec<usize>, bool) + Send + Sync + 'static,
    ) -> (Arc<Fake>, EngineChain) {
        let f = Arc::new(Fake {
            calls: Mutex::new(Vec::new()),
            handler: Box::new(h),
            plan: Box::new(plan),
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
                untranslated: false,
            })
            .collect()
    }

    fn cfg(first: usize, batch: usize, ctx: usize) -> Config {
        Config {
            first_batch_lines: first,
            batch_lines: batch,
            context_lines: ctx,
            // Neutral timing so tests can compare against exact source spans.
            layout: LayoutRules {
                min_duration_ms: 0,
                chain_gap_ms: 0,
                ..LayoutRules::default()
            },
            ..Config::default()
        }
    }

    fn sizes(f: &Arc<Fake>) -> Vec<usize> {
        f.calls.lock().unwrap().iter().map(|c| c.0.len()).collect()
    }

    #[tokio::test]
    async fn a_thousand_lines_need_at_most_fifteen_requests_with_defaults() {
        let (f, chain) = setup(|_| Ok(()));
        let out = translate_cues(&cues(1000), &chain, &Config::default(), |_| {
            std::future::ready(ControlFlow::Continue(()))
        })
        .await;
        assert_eq!(out.untranslated, 0);
        let n = sizes(&f).len();
        assert!(n <= 15, "{n} requests: {:?}", sizes(&f));
        assert_eq!(sizes(&f)[0], Config::default().first_batch_lines);
    }

    #[tokio::test]
    async fn open_tails_at_every_batch_edge_stay_within_fifteen_requests() {
        // Every non-final reply says its last sentence continues (3-line groups).
        let (f, chain) = setup_plan(
            |_| Ok(()),
            |_, n| {
                let mut v = vec![3; n / 3];
                if n % 3 > 0 {
                    v.push(n % 3);
                }
                (v, true)
            },
        );
        translate_cues(&cues(1000), &chain, &Config::default(), |_| {
            std::future::ready(ControlFlow::Continue(()))
        })
        .await;
        let n = sizes(&f).len();
        assert!(n <= 15, "{n} requests: {:?}", sizes(&f));
    }

    #[tokio::test]
    async fn batches_follow_the_primary_slots_limits_not_the_global_ones() {
        use crate::translate::chain::SlotBatch;
        let (f, chain) = setup(|_| Ok(()));
        let chain = chain.with_batch_limits(vec![SlotBatch {
            first: Some(4),
            regular: Some(20),
        }]);
        let out = translate_cues(&cues(50), &chain, &Config::default(), |_| {
            std::future::ready(ControlFlow::Continue(()))
        })
        .await;
        assert_eq!(out.untranslated, 0);
        assert_eq!(sizes(&f), vec![4, 20, 20, 6]);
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
    async fn open_tail_on_the_last_batch_is_held_only_when_asked() {
        // [2, 3]: the last group (3 lines) continues past the end.
        let plan = |_: usize, _: usize| (vec![2, 3], true);
        // (hold_tail, expected held lines, expected output events)
        for (hold, held, events) in [(true, 3, 1), (false, 0, 2)] {
            let (_f, chain) = setup_plan(|_| Ok(()), plan);
            let out = translate_cues_ctx(&cues(5), &[], hold, true, &chain, &cfg(8, 30, 5), |_| {
                std::future::ready(ControlFlow::Continue(()))
            })
            .await;
            assert_eq!(out.held, held, "hold={hold}");
            assert_eq!(out.cues.len(), events, "hold={hold}");
            assert_eq!(out.untranslated, 0);
        }
    }

    #[tokio::test]
    async fn prefix_lines_fill_the_first_requests_context() {
        let (f, chain) = setup(|_| Ok(()));
        let prefix: Vec<String> = ["p0", "p1", "p2", "p3"].map(String::from).to_vec();
        translate_cues_ctx(
            &cues(3),
            &prefix,
            false,
            true,
            &chain,
            &cfg(8, 30, 5),
            |_| std::future::ready(ControlFlow::Continue(())),
        )
        .await;
        assert_eq!(f.calls.lock().unwrap()[0].1, prefix);
    }

    #[tokio::test]
    async fn singleton_groups_keep_source_timings_and_origin() {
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
    async fn untranslated_groups_flag_exactly_their_own_cues() {
        // Call 0 (first batch of 5) fails, the second batch translates.
        let (_f, chain) = setup(|i| {
            if i == 0 {
                Err(EngineError::RateLimitedDay)
            } else {
                Ok(())
            }
        });
        // A second slot would rescue the first call; this chain has one slot,
        // which is then dead for good, so everything stays in the source language.
        let out = translate_cues(&cues(12), &chain, &cfg(8, 30, 5), |_| {
            std::future::ready(ControlFlow::Continue(()))
        })
        .await;
        assert_eq!(out.untranslated, 12);
        assert!(out.cues.iter().all(|c| c.untranslated), "{:?}", out.cues);
        let (_f, ok) = setup(|_| Ok(()));
        let out = translate_cues(&cues(3), &ok, &cfg(8, 30, 5), |_| {
            std::future::ready(ControlFlow::Continue(()))
        })
        .await;
        assert!(out.cues.iter().all(|c| !c.untranslated));
    }

    #[tokio::test]
    async fn multi_line_groups_span_source_times() {
        // Every call: groups of 2 (+1 single when odd), no open tail.
        let (_f, chain) = setup_plan(
            |_| Ok(()),
            |_, n| {
                let mut v = vec![2; n / 2];
                if n % 2 == 1 {
                    v.push(1);
                }
                (v, false)
            },
        );
        let src = cues(9);
        let out = translate_cues(&src, &chain, &cfg(8, 30, 5), |_| {
            std::future::ready(ControlFlow::Continue(()))
        })
        .await;
        let spans: Vec<(u64, u64, &str)> = out
            .cues
            .iter()
            .map(|c| (c.start_ms, c.end_ms, c.text.as_str()))
            .collect();
        assert_eq!(spans.len(), 5);
        assert_eq!(spans[0], (0, 1900, "tr:line0+line1"));
        assert_eq!(spans[3], (6000, 7900, "tr:line6+line7"));
        assert_eq!(spans[4], (8000, 8900, "tr:line8"));
        assert_eq!(out.cues[1].origin, Origin::Auto); // origin of first source cue (line2)
        assert_eq!(out.cues[2].origin, Origin::Auto);
        assert_eq!(out.untranslated, 0);
    }

    #[tokio::test]
    async fn open_tail_is_carried_to_front_of_next_batch() {
        // Call 0 (8 lines): six singles + a 2-line tail that stays open.
        let (f, chain) = setup_plan(
            |_| Ok(()),
            |i, n| {
                if i == 0 {
                    (vec![1, 1, 1, 1, 1, 1, 2], true)
                } else {
                    (vec![1; n], false)
                }
            },
        );
        let src = cues(50);
        let mut seen = Vec::new();
        let out = translate_cues(&src, &chain, &cfg(8, 30, 5), |o| {
            seen.push(o.len());
            std::future::ready(ControlFlow::Continue(()))
        })
        .await;
        let calls = f.calls.lock().unwrap().clone();
        // Carried 2 lines + 30 new lines, then the remaining 12.
        assert_eq!(
            calls.iter().map(|c| c.0.len()).collect::<Vec<_>>(),
            vec![8, 32, 12]
        );
        assert_eq!(calls[1].0[0], "line6");
        assert_eq!(calls[1].0[1], "line7");
        // Context = 5 source lines before the request's first line.
        let ctx: Vec<String> = (1..6).map(|i| format!("line{i}")).collect();
        assert_eq!(calls[1].1, ctx);
        assert_eq!(seen, vec![6, 38, 50]);
        // Exactly-once, in order, times equal source spans.
        assert_eq!(out.cues.len(), 50);
        for (i, c) in out.cues.iter().enumerate() {
            assert_eq!((c.start_ms, c.end_ms), (src[i].start_ms, src[i].end_ms));
        }
    }

    #[tokio::test]
    async fn carried_group_text_covers_carried_lines() {
        // Call 0 leaves a 2-line tail open; call 1 groups the carried pair.
        let (_f, chain) = setup_plan(
            |_| Ok(()),
            |i, n| match i {
                0 => (vec![1, 1, 1, 1, 1, 1, 2], true),
                1 => {
                    let mut v = vec![2];
                    v.extend(vec![1; n - 2]);
                    (v, false)
                }
                _ => (vec![1; n], false),
            },
        );
        let out = translate_cues(&cues(20), &chain, &cfg(8, 30, 5), |_| {
            std::future::ready(ControlFlow::Continue(()))
        })
        .await;
        assert_eq!(out.cues.len(), 19);
        assert_eq!(out.cues[6].text, "tr:line6+line7");
        assert_eq!((out.cues[6].start_ms, out.cues[6].end_ms), (6000, 7900));
        assert_eq!(out.cues[7].text, "tr:line8");
    }

    #[tokio::test]
    async fn final_batch_ignores_open_tail() {
        let (f, chain) = setup_plan(|_| Ok(()), |_, n| (vec![n], true));
        let out = translate_cues(&cues(3), &chain, &cfg(8, 30, 5), |_| {
            std::future::ready(ControlFlow::Continue(()))
        })
        .await;
        assert_eq!(f.calls.lock().unwrap().len(), 1);
        assert_eq!(out.cues.len(), 1);
        assert_eq!((out.cues[0].start_ms, out.cues[0].end_ms), (0, 2900));
    }

    #[tokio::test]
    async fn oversized_carry_is_ignored() {
        // first = 3, batch = 2: a 3-line open tail exceeds the batch size, so
        // it is output instead of carried; later 2-line tails are carried.
        let (f, chain) = setup_plan(|_| Ok(()), |_, n| (vec![n], true));
        let mut c = cfg(3, 2, 0);
        c.max_group_lines = 4;
        let src = cues(9);
        let out = translate_cues(&src, &chain, &c, |_| {
            std::future::ready(ControlFlow::Continue(()))
        })
        .await;
        let calls = f.calls.lock().unwrap().clone();
        assert_eq!(calls[0].0.len(), 3);
        assert_eq!(calls[1].0.len(), 2, "3-line tail must not be carried");
        assert!(calls.iter().all(|c| c.0.len() <= 4));
        assert_eq!(out.cues[0].text, "tr:line0+line1+line2");
        let last = out.cues.last().unwrap();
        assert_eq!(last.end_ms, src[8].end_ms);
        let mut next = 0;
        for c in &out.cues {
            assert_eq!(c.start_ms, src[next].start_ms);
            next = src.iter().position(|s| s.end_ms == c.end_ms).unwrap() + 1;
        }
        assert_eq!(next, 9);
    }

    #[tokio::test]
    async fn all_lines_carried_in_first_batch_skips_callback_then_recovers() {
        // First batch is a single line reported as open: nothing to show yet.
        let (_f, chain) = setup_plan(
            |_| Ok(()),
            |i, n| {
                if i == 0 {
                    (vec![n], true)
                } else {
                    (vec![1; n], false)
                }
            },
        );
        let mut seen = Vec::new();
        let out = translate_cues(&cues(5), &chain, &cfg(1, 30, 0), |o| {
            seen.push(o.len());
            std::future::ready(ControlFlow::Continue(()))
        })
        .await;
        assert_eq!(seen, vec![5]);
        assert_eq!(out.cues.len(), 5);
        assert_eq!((out.cues[0].start_ms, out.cues[0].end_ms), (0, 900));
    }

    #[tokio::test]
    async fn counts_untranslated() {
        let (_f, chain) = setup(|i| {
            if i >= 1 {
                Err(EngineError::RateLimitedDay)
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
        assert!(out.cues[8..].iter().all(|c| c.text.starts_with("line")));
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

    const LONG_TR: &str = "Bu çok uzun bir cümle olduğu için ekrana tek seferde sığmayacak ve bu yüzden birkaç ardışık altyazıya bölünmesi gerekiyor, aksi halde videonun büyük bölümünü kapatacak.";

    struct LongFake;

    #[async_trait::async_trait]
    impl Engine for LongFake {
        async fn complete(&self, _m: &str, _k: &str, prompt: &str) -> Result<String, EngineError> {
            let json = prompt.rsplit("Input:\n").next().unwrap();
            let v: serde_json::Value = serde_json::from_str(json).unwrap();
            let n = v["lines"].as_array().unwrap().len();
            // Every line carries its duration.
            assert!(v["lines"][0]["ms"].as_u64().is_some());
            let ids: Vec<usize> = (1..=n).collect();
            Ok(
                serde_json::json!({"groups":[{"ids": ids, "text": LONG_TR}], "open_tail": false})
                    .to_string(),
            )
        }
    }

    #[tokio::test]
    async fn long_groups_are_split_into_short_events_within_the_group_span() {
        let chain = EngineChain::new(vec![Slot {
            engine: Arc::new(LongFake),
            model: "m".into(),
            key: "k".into(),
        }]);
        let src: Vec<Cue> = (0..3)
            .map(|i| Cue {
                start_ms: 1000 + i * 3000,
                end_ms: 1000 + i * 3000 + 2800,
                text: format!("l{i}"),
                origin: Origin::Auto,
                untranslated: false,
            })
            .collect();
        let c = Config {
            max_group_lines: 4,
            ..Config::default()
        };
        let out = translate_cues(&src, &chain, &c, |_| {
            std::future::ready(ControlFlow::Continue(()))
        })
        .await;
        assert_eq!(out.untranslated, 0);
        assert!(out.cues.len() >= 2, "{:?}", out.cues);
        assert_eq!(out.cues[0].start_ms, 1000);
        assert!(out.cues.last().unwrap().end_ms <= 1000 + 2 * 3000 + 2800 + 1000);
        for w in out.cues.windows(2) {
            assert!(w[0].end_ms <= w[1].start_ms);
        }
        for cue in &out.cues {
            assert!(cue.end_ms > cue.start_ms);
            let l: Vec<&str> = cue.text.split('\n').collect();
            assert!(l.len() <= 2);
            assert!(l.iter().all(|x| x.chars().count() <= 42), "{:?}", cue.text);
        }
    }

    #[tokio::test]
    async fn untranslated_groups_are_laid_out_too() {
        let (_f, chain) = setup(|_| Err(EngineError::RateLimitedDay));
        let long = "word ".repeat(30).trim().to_string();
        let src = vec![Cue {
            start_ms: 0,
            end_ms: 9000,
            text: long,
            origin: Origin::Auto,
            untranslated: false,
        }];
        let out = translate_cues(&src, &chain, &Config::default(), |_| {
            std::future::ready(ControlFlow::Continue(()))
        })
        .await;
        assert_eq!(out.untranslated, 1);
        assert!(out.cues.len() >= 2);
        assert!(out.cues.iter().all(|c| c.text.split('\n').count() <= 2));
    }
}
