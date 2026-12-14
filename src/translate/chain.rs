//! Engine chain: key/model fallback, request pacing, protocol retry, batch
//! splitting and source-text fallback. Guarantees every input line lands in
//! exactly one output group, groups ordered and contiguous.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::time::Instant;

use crate::config::{ConfigError, EngineConfig, EngineKind};
use crate::events::{EventTx, RunEvent};
use crate::schedule::CancelToken;

use super::engine::{Engine, EngineError};
use super::gemini::GeminiEngine;
use super::limit::{DAY_SPENT, Ledger, MinuteGate, SlotLimit, key_hash};
use super::openai::OpenAiCompatEngine;
use super::protocol::{BatchRequest, Reply, build_prompt, parse_reply_partial};

/// Extra attempts on the same slot after a protocol error.
const PROTOCOL_RETRIES: usize = 1;
/// Wait before the one retry on the same slot after a 5xx / network error.
const TRANSIENT_BACKOFF: Duration = Duration::from_secs(2);
/// A batch that keeps failing is halved at most this many times in a row.
const MAX_SPLIT_DEPTH: usize = 1;
/// Hard cap on the engine calls made for one original batch (retries after a
/// bad reply, partial-reply follow-ups, halves, and successful requests all
/// count). Not counted: the single 5xx/network retry per slot visit and the
/// retry after a per-minute 429 wait. So the exact bound is
/// `MAX_BATCH_REQUESTS` counted calls plus at most one uncounted retry per
/// counted call; beyond the cap, what is left stays in the source language.
/// A batch that has to be sent in `k` chunks (the next slot accepts fewer
/// lines than the batch has) raises the one shared cap by `k`: at most
/// `MAX_BATCH_REQUESTS + k` counted requests in all (the walk before the
/// chunks, every chunk's request, and the failures, partials and halves of
/// all of them together); nested chunking adds its own `k` to the same cap.
const MAX_BATCH_REQUESTS: usize = 6;
/// Longest wait after a per-minute 429.
const MAX_429_WAIT: Duration = Duration::from_secs(60);
/// Wait after a 429 that names no delay.
const DEFAULT_429_WAIT: Duration = Duration::from_secs(30);
/// Per-minute 429s in a row (no success between) before a slot is given up.
const MAX_MINUTE_429: usize = 3;
/// The sliding window the per-minute limit counts over.
const MINUTE: Duration = Duration::from_secs(60);
/// File (in the cache dir) that holds the daily request counts.
pub const USAGE_FILE: &str = "request-usage.json";

#[derive(Clone)]
pub struct Slot {
    pub engine: Arc<dyn Engine>,
    pub model: String,
    pub key: String,
}

/// Largest request one slot accepts; `None` = no limit of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SlotBatch {
    /// Lines in the first request.
    pub first: Option<usize>,
    /// Lines in any other request (also the cap a request to this slot may reach).
    pub regular: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TranslatedGroup {
    /// 0-based, inclusive line range within the request.
    pub first: usize,
    pub last: usize,
    pub text: String,
    pub translated: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Translation {
    pub groups: Vec<TranslatedGroup>,
    /// The last group's sentence continues past this request.
    pub open_tail: bool,
}

/// Whether a slot is out of use.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Dead {
    No,
    /// Given up after repeated per-minute 429s: usable again at this time.
    Until(Instant),
    /// Daily quota spent, bad key, or unexplained 429s: out for the run.
    Forever,
}

/// Pacing state of one slot.
struct SlotRt {
    limit: SlotLimit,
    gate: Mutex<MinuteGate>,
    /// Short hash of the key (the key itself is never stored anywhere).
    hash: String,
    /// Per-minute 429s since the last success.
    minute_429: AtomicUsize,
    /// Unexplained 429s since the last success.
    unknown_429: AtomicUsize,
}

#[derive(Default)]
struct Stats {
    requests: BTreeMap<String, usize>,
    rate_limited: usize,
    waits: usize,
    waited: Duration,
    daily_skips: usize,
}

pub struct EngineChain {
    slots: Vec<Slot>,
    rt: Vec<SlotRt>,
    dead: Mutex<Vec<Dead>>,
    /// How often "every slot is dead" was noticed (the notice prints once).
    exhausted: AtomicUsize,
    /// Per-slot batch limits (same order as the slots).
    batch: Vec<SlotBatch>,
    /// Source language = target language: lines pass through, no engine call.
    passthrough: bool,
    ledger: Ledger,
    /// Stops every wait (player closed / run cancelled).
    cancel: Mutex<Option<CancelToken>>,
    stats: Mutex<Stats>,
    /// Progress listener (the GUI); none in the CLI.
    events: Mutex<Option<EventTx>>,
    /// Unix time source (replaced in tests).
    now_unix: fn() -> i64,
}

/// Bookkeeping shared by every request made for one original batch.
struct Budget {
    requests: AtomicUsize,
    cap: AtomicUsize,
}

impl Default for Budget {
    fn default() -> Self {
        Budget {
            requests: AtomicUsize::new(0),
            cap: AtomicUsize::new(MAX_BATCH_REQUESTS),
        }
    }
}

impl Budget {
    fn spent(&self) -> bool {
        self.requests.load(Ordering::SeqCst) >= self.cap.load(Ordering::SeqCst)
    }

    /// Room for `k` more requests (one per chunk of a chunked batch).
    fn extend(&self, k: usize) {
        self.cap.fetch_add(k, Ordering::SeqCst);
    }

    /// Takes one counted request; false when the cap is reached.
    fn take(&self) -> bool {
        let n = self.requests.fetch_add(1, Ordering::SeqCst);
        n < self.cap.load(Ordering::SeqCst)
    }
}

enum Outcome {
    Done(Reply),
    /// The reply was usable only for its first lines; the rest is still open.
    Partial(Reply),
    /// Walk ended with no usable slot left.
    Exhausted,
    /// Every slot kept returning protocol errors; try splitting.
    Split,
    /// No slot could take the batch: the live ones left accept at most this
    /// many lines per request, so it goes out in chunks of that size.
    /// The second number is the slot the batch reached: chunks start there,
    /// so the slots in front (which just failed) are not asked again.
    Chunk(usize, usize),
}

fn build_rt(slots: &[Slot], limits: &[SlotLimit], window: Duration) -> Vec<SlotRt> {
    slots
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let limit = limits.get(i).copied().unwrap_or_default();
            SlotRt {
                limit,
                gate: Mutex::new(MinuteGate::new(limit.rpm, window)),
                hash: key_hash(&s.key),
                minute_429: AtomicUsize::new(0),
                unknown_429: AtomicUsize::new(0),
            }
        })
        .collect()
}

impl EngineChain {
    pub fn new(slots: Vec<Slot>) -> Self {
        let dead = Mutex::new(vec![Dead::No; slots.len()]);
        let rt = build_rt(&slots, &[], MINUTE);
        EngineChain {
            slots,
            rt,
            dead,
            exhausted: AtomicUsize::new(0),
            batch: Vec::new(),
            passthrough: false,
            ledger: Ledger::new(None),
            cancel: Mutex::new(None),
            stats: Mutex::new(Stats::default()),
            events: Mutex::new(None),
            now_unix: super::limit::now_unix,
        }
    }

    /// Reports rate-limit, quota and connection events to `tx`.
    pub fn set_events(&self, tx: EventTx) {
        *self.events.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    }

    fn emit(&self, event: RunEvent) {
        if let Some(tx) = self
            .events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            let _ = tx.send(event);
        }
    }

    /// Moves the slots of `model` to the front (their order and the order of
    /// the rest kept). False when no slot uses that model.
    pub fn pin(&mut self, model: &str) -> bool {
        if !self.slots.iter().any(|s| s.model == model) {
            return false;
        }
        let mut order: Vec<usize> = (0..self.slots.len()).collect();
        order.sort_by_key(|&i| self.slots[i].model != model);
        let dead = self.dead.get_mut().unwrap_or_else(|e| e.into_inner());
        let old_dead = dead.clone();
        *dead = order.iter().map(|&i| old_dead[i]).collect();
        self.slots = order.iter().map(|&i| self.slots[i].clone()).collect();
        let mut rt: Vec<Option<SlotRt>> =
            std::mem::take(&mut self.rt).into_iter().map(Some).collect();
        self.rt = order.iter().filter_map(|&i| rt[i].take()).collect();
        if !self.batch.is_empty() {
            let old = std::mem::take(&mut self.batch);
            self.batch = order
                .iter()
                .map(|&i| old.get(i).copied().unwrap_or_default())
                .collect();
        }
        true
    }

    /// Per-slot request limits (same order as the slots).
    pub fn with_limits(mut self, limits: &[SlotLimit]) -> Self {
        self.rt = build_rt(&self.slots, limits, MINUTE);
        self
    }

    /// Per-slot batch limits (same order as the slots).
    pub fn with_batch_limits(mut self, batch: Vec<SlotBatch>) -> Self {
        self.batch = batch;
        self
    }

    /// `(first, regular)` request sizes for batches that start on the
    /// primary (first) slot: its own limits, else the global `cfg` values.
    pub fn batch_plan(&self, cfg: &crate::config::Config) -> (usize, usize) {
        let b = self.batch.first().copied().unwrap_or_default();
        let regular = b.regular.unwrap_or(cfg.batch_lines).max(1);
        let first = b.first.unwrap_or(cfg.first_batch_lines).max(1);
        (first, regular)
    }

    /// Most lines slot `i` takes in one request.
    fn cap(&self, i: usize) -> usize {
        self.batch
            .get(i)
            .and_then(|b| b.regular)
            .map_or(usize::MAX, |n| n.max(1))
    }

    /// Where the daily request counts are kept (none: not tracked).
    pub fn with_usage_file(mut self, path: Option<PathBuf>) -> Self {
        self.ledger = Ledger::new(path);
        self
    }

    /// Makes every rate-limit wait stop when `cancel` fires.
    pub fn set_cancel(&self, cancel: CancelToken) {
        *self.cancel.lock().unwrap_or_else(|e| e.into_inner()) = Some(cancel);
    }

    /// A chain for transcription only: every line comes back as its own
    /// group, as given, and no engine is ever called.
    pub fn passthrough() -> Self {
        let mut c = Self::new(Vec::new());
        c.passthrough = true;
        c
    }

    /// Slot order: engines as configured, then models, then keys.
    pub fn from_config(engines: &[EngineConfig]) -> Result<Self, ConfigError> {
        let mut slots = Vec::new();
        let mut limits = Vec::new();
        let mut batch = Vec::new();
        for cfg in engines {
            let timeout = cfg.timeout();
            let engine: Arc<dyn Engine> = match cfg.kind {
                EngineKind::Gemini => Arc::new(
                    GeminiEngine::new(cfg.base_url.clone(), timeout)
                        .with_thinking(cfg.thinking.clone()),
                ),
                EngineKind::OpenaiCompat => {
                    let url = cfg.base_url.clone().ok_or_else(|| {
                        ConfigError::Parse("openai_compat engine requires base_url".into())
                    })?;
                    Arc::new(
                        OpenAiCompatEngine::new(url, timeout).with_thinking(cfg.thinking.clone()),
                    )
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
                let limit = SlotLimit::resolve(cfg, model);
                for key in &keys {
                    slots.push(Slot {
                        engine: engine.clone(),
                        model: model.clone(),
                        key: key.clone(),
                    });
                    limits.push(limit);
                    batch.push(SlotBatch {
                        first: cfg.first_batch_lines_limit(),
                        regular: cfg.batch_lines_limit(),
                    });
                }
            }
        }
        let usage = crate::cache::Cache::default_root().join(USAGE_FILE);
        Ok(Self::new(slots)
            .with_limits(&limits)
            .with_batch_limits(batch)
            .with_usage_file(Some(usage)))
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty() && !self.passthrough
    }

    /// Groups always cover every input line exactly once, in order.
    pub async fn translate(&self, req: &BatchRequest) -> Translation {
        self.translate_boxed(req, &Budget::default(), 0, 0).await
    }

    fn translate_boxed<'a>(
        &'a self,
        req: &'a BatchRequest,
        budget: &'a Budget,
        depth: usize,
        start: usize,
    ) -> Pin<Box<dyn Future<Output = Translation> + Send + 'a>> {
        Box::pin(async move {
            let n = req.lines.len();
            if n == 0 {
                return Translation {
                    groups: Vec::new(),
                    open_tail: false,
                };
            }
            if self.passthrough {
                let mut t = source_fallback(&req.lines);
                for g in &mut t.groups {
                    g.translated = true;
                }
                return t;
            }
            match self.attempt(req, budget, start).await {
                Outcome::Done(reply) => to_translation(reply),
                Outcome::Partial(reply) => {
                    // Keep the lines that came back right; ask once more for
                    // the rest only (with the kept lines as context).
                    let k = reply.groups.last().map_or(0, |g| g.last + 1);
                    let mut out = to_translation(reply);
                    out.open_tail = false;
                    let tail = self
                        .translate_boxed(&sub_request(req, k, n), budget, depth, start)
                        .await;
                    append_rebased(&mut out, tail, k);
                    out
                }
                Outcome::Exhausted => source_fallback(&req.lines),
                Outcome::Chunk(size, at) => {
                    // Consecutive chunks; the lines before a chunk are its
                    // context, groups are rebased, so every line stays in
                    // exactly one group in order. One request per chunk is
                    // added to the shared budget.
                    budget.extend(n.div_ceil(size));
                    let mut out = Translation {
                        groups: Vec::new(),
                        open_tail: false,
                    };
                    let mut from = 0;
                    while from < n {
                        let to = (from + size).min(n);
                        let part = self
                            .translate_boxed(&sub_request(req, from, to), budget, 0, at)
                            .await;
                        append_rebased(&mut out, part, from);
                        from = to;
                    }
                    out
                }
                Outcome::Split if n < 2 || depth >= MAX_SPLIT_DEPTH => source_fallback(&req.lines),
                Outcome::Split => {
                    let mid = n / 2;
                    let mut out = self
                        .translate_boxed(&sub_request(req, 0, mid), budget, depth + 1, start)
                        .await;
                    let tail = self
                        .translate_boxed(&sub_request(req, mid, n), budget, depth + 1, start)
                        .await;
                    append_rebased(&mut out, tail, mid);
                    out
                }
            }
        })
    }

    fn is_dead(&self, i: usize) -> bool {
        let mut d = self.dead.lock().unwrap_or_else(|e| e.into_inner());
        match d[i] {
            Dead::No => false,
            Dead::Forever => true,
            Dead::Until(t) if Instant::now() >= t => {
                // The minute window has passed: a fresh start.
                d[i] = Dead::No;
                self.rt[i].minute_429.store(0, Ordering::SeqCst);
                false
            }
            Dead::Until(_) => true,
        }
    }

    fn mark_dead(&self, i: usize) {
        self.set_dead(i, Dead::Forever);
    }

    /// Out of use only until the per-minute window has passed.
    fn mark_dead_for_minute(&self, i: usize) {
        self.set_dead(i, Dead::Until(Instant::now() + MINUTE));
    }

    fn set_dead(&self, i: usize, how: Dead) {
        let all_dead = {
            let mut d = self.dead.lock().unwrap_or_else(|e| e.into_inner());
            // A permanent death is never softened into a timed one.
            if d[i] != Dead::Forever {
                d[i] = how;
            }
            // Only when nothing can come back is the user told.
            d.iter().all(|x| *x == Dead::Forever)
        };
        // The last slot just died: tell the user once; Whisper keeps going
        // and the rest can be translated by a later run.
        if all_dead && self.exhausted.fetch_add(1, Ordering::SeqCst) == 0 {
            eprintln!("{}", crate::messages::mx().warn_quota_exhausted);
        }
    }

    /// Whether every slot died during this chain's life (and the notice was shown).
    pub fn exhaustion_announced(&self) -> bool {
        self.exhausted.load(Ordering::SeqCst) > 0
    }

    #[cfg(test)]
    fn announce_count(&self) -> usize {
        self.exhausted.load(Ordering::SeqCst)
    }

    fn stats(&self) -> std::sync::MutexGuard<'_, Stats> {
        self.stats.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// One line: requests per model, 429s and waits (for `CHEVREN_DEBUG`).
    pub fn summary(&self) -> String {
        let st = self.stats();
        let total: usize = st.requests.values().sum();
        let per_model: Vec<String> = st
            .requests
            .iter()
            .map(|(m, n)| format!("{m}={n}"))
            .collect();
        format!(
            "requests={total} [{}] 429s={} waits={} waited={:.1}s daily-skips={}",
            per_model.join(", "),
            st.rate_limited,
            st.waits,
            st.waited.as_secs_f64(),
            st.daily_skips
        )
    }

    /// Total requests sent so far.
    pub fn request_count(&self) -> usize {
        self.stats().requests.values().sum()
    }

    /// Sleeps `d`; false when the run was cancelled meanwhile.
    async fn pause(&self, d: Duration) -> bool {
        let cancel = self
            .cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        {
            let mut st = self.stats();
            st.waits += 1;
            st.waited += d;
        }
        match cancel {
            Some(c) => {
                tokio::select! {
                    _ = tokio::time::sleep(d) => true,
                    _ = c.cancelled() => false,
                }
            }
            None => {
                tokio::time::sleep(d).await;
                true
            }
        }
    }

    /// Waits for the slot's per-minute allowance; false when cancelled.
    async fn acquire(&self, i: usize, model: &str) -> bool {
        let wait = self.rt[i]
            .gate
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .reserve(Instant::now());
        if wait.is_zero() {
            return true;
        }
        if std::env::var_os("CHEVREN_DEBUG").is_some() {
            eprintln!(
                "[chevren debug] {model} waits {:.1}s for its per-minute limit",
                wait.as_secs_f64()
            );
        }
        self.pause(wait).await
    }

    /// The slot's daily budget is used up (counted here or declared by a 429).
    fn day_spent(&self, i: usize) -> bool {
        let rt = &self.rt[i];
        let model = &self.slots[i].model;
        let limit = rt.limit.rpd.unwrap_or(DAY_SPENT);
        self.ledger.used(&rt.hash, model) >= limit
    }

    fn count_request(&self, i: usize) {
        let model = &self.slots[i].model;
        *self.stats().requests.entry(model.clone()).or_insert(0) += 1;
        // Every request is counted (even without a configured daily limit)
        // so `chevren usage` shows the real number.
        self.ledger.add(&self.rt[i].hash, model);
    }

    async fn attempt(&self, req: &BatchRequest, budget: &Budget, start: usize) -> Outcome {
        if budget.spent() {
            return Outcome::Exhausted;
        }
        let prompt = build_prompt(req);
        let expected = req.lines.len();
        // Some slot answered with a reply that could not be used.
        let mut protocol_failed = false;
        // Largest limit among live slots that are too small for this batch.
        // `(limit, slot index of the first such slot)`.
        let mut too_small: Option<(usize, usize)> = None;
        for (i, slot) in self.slots.iter().enumerate().skip(start) {
            if self.is_dead(i) {
                continue;
            }
            if self.cap(i) < expected {
                too_small = Some(match too_small {
                    Some((c, at)) => (c.max(self.cap(i)), at),
                    None => (self.cap(i), i),
                });
                continue;
            }
            if self.day_spent(i) {
                self.stats().daily_skips += 1;
                debug_note(&slot.model, "daily budget used, skipped");
                self.mark_dead(i);
                continue;
            }
            let rt = &self.rt[i];
            let mut try_no = 0;
            let mut transient_retried = false;
            // False for the retries that do not count against the budget.
            let mut counted = true;
            loop {
                if counted && !budget.take() {
                    return Outcome::Exhausted;
                }
                counted = true;
                if !self.acquire(i, &slot.model).await {
                    return Outcome::Exhausted;
                }
                self.count_request(i);
                let t0 = std::time::Instant::now();
                let res = slot.engine.complete(&slot.model, &slot.key, &prompt).await;
                match res {
                    Err(e) => {
                        debug_log(&slot.model, expected, t0, &format!("engine error: {e}"));
                        match e {
                            EngineError::RateLimitedMinute(delay) => {
                                self.stats().rate_limited += 1;
                                let n = rt.minute_429.fetch_add(1, Ordering::SeqCst) + 1;
                                if n >= MAX_MINUTE_429 {
                                    self.mark_dead_for_minute(i);
                                    break;
                                }
                                if !self.wait_after_429(&slot.model, delay).await {
                                    return Outcome::Exhausted;
                                }
                                counted = false;
                                continue;
                            }
                            EngineError::RateLimited => {
                                self.stats().rate_limited += 1;
                                // Unexplained: once like a per-minute limit,
                                // then the slot is given up.
                                if rt.unknown_429.fetch_add(1, Ordering::SeqCst) >= 1 {
                                    self.mark_dead(i);
                                    break;
                                }
                                if !self.wait_after_429(&slot.model, None).await {
                                    return Outcome::Exhausted;
                                }
                                counted = false;
                                continue;
                            }
                            EngineError::RateLimitedDay => {
                                self.stats().rate_limited += 1;
                                self.ledger.spend(&rt.hash, &slot.model);
                                self.mark_dead(i);
                                let next_model = self.slots[i + 1..]
                                    .iter()
                                    .enumerate()
                                    .find(|(j, s)| {
                                        s.model != slot.model && !self.is_dead(i + 1 + j)
                                    })
                                    .map(|(_, s)| s.model.clone());
                                self.emit(RunEvent::DailyQuotaHit {
                                    model: slot.model.clone(),
                                    resets_at_unix: super::limit::next_reset_unix((self.now_unix)()),
                                    next_model,
                                });
                            }
                            EngineError::Auth => self.mark_dead(i),
                            // Overloaded / unreachable / timed out: once more
                            // on the same slot after a short wait.
                            EngineError::Http(500..=599) | EngineError::Network(_)
                                if !transient_retried =>
                            {
                                transient_retried = true;
                                if !self.pause(TRANSIENT_BACKOFF).await {
                                    return Outcome::Exhausted;
                                }
                                // The wait may have outlived the slot.
                                if self.is_dead(i) {
                                    break;
                                }
                                if self.day_spent(i) {
                                    self.mark_dead(i);
                                    break;
                                }
                                counted = false;
                                continue;
                            }
                            EngineError::Network(_) => {
                                self.emit(RunEvent::EngineUnreachable {
                                    model: slot.model.clone(),
                                });
                            }
                            _ => {}
                        }
                        break;
                    }
                    Ok(raw) => match parse_reply_partial(&raw, expected, req.max_group_lines) {
                        Ok(reply) => {
                            rt.minute_429.store(0, Ordering::SeqCst);
                            rt.unknown_429.store(0, Ordering::SeqCst);
                            let k = reply.groups.last().map_or(0, |g| g.last + 1);
                            if k < expected {
                                debug_log(
                                    &slot.model,
                                    expected,
                                    t0,
                                    &format!("partial reply, {k} lines kept"),
                                );
                                return Outcome::Partial(reply);
                            }
                            debug_log(&slot.model, expected, t0, "ok");
                            return Outcome::Done(reply);
                        }
                        Err(e) => {
                            debug_log(&slot.model, expected, t0, &format!("protocol error: {e}"));
                            if std::env::var_os("CHEVREN_DEBUG").is_some() {
                                let head: String = raw.chars().take(700).collect();
                                eprintln!("[chevren debug]   raw reply: {head}");
                            }
                            // The service answered: not a limit problem.
                            rt.minute_429.store(0, Ordering::SeqCst);
                            rt.unknown_429.store(0, Ordering::SeqCst);
                            protocol_failed = true;
                            if try_no >= PROTOCOL_RETRIES {
                                // Same slot again would not help: next slot.
                                break;
                            }
                            try_no += 1;
                        }
                    },
                }
            }
        }
        if let Some((size, at)) = too_small {
            Outcome::Chunk(size, at)
        } else if protocol_failed {
            Outcome::Split
        } else {
            Outcome::Exhausted
        }
    }

    /// Waits out a per-minute 429 (capped); false when cancelled.
    async fn wait_after_429(&self, model: &str, delay: Option<Duration>) -> bool {
        let d = delay.unwrap_or(DEFAULT_429_WAIT).min(MAX_429_WAIT);
        eprintln!("{}", crate::messages::info_rate_wait(model, d.as_secs()));
        self.emit(RunEvent::RateLimited {
            model: model.to_string(),
            wait_secs: d.as_secs(),
        });
        self.pause(d).await
    }
}

impl Drop for EngineChain {
    fn drop(&mut self) {
        if std::env::var_os("CHEVREN_DEBUG").is_some() && self.request_count() > 0 {
            eprintln!("[chevren debug] summary: {}", self.summary());
        }
    }
}

fn debug_note(model: &str, note: &str) {
    if std::env::var_os("CHEVREN_DEBUG").is_some() {
        eprintln!("[chevren debug] {model} {note}");
    }
}

/// With `CHEVREN_DEBUG=1`, prints one line per engine call to stderr
/// (model, lines, elapsed, outcome). Never prints keys or request data.
fn debug_log(model: &str, lines: usize, t0: std::time::Instant, outcome: &str) {
    if std::env::var_os("CHEVREN_DEBUG").is_some() {
        eprintln!(
            "[chevren debug] {model} lines={lines} {}ms {outcome}",
            t0.elapsed().as_millis()
        );
    }
}

fn to_translation(reply: Reply) -> Translation {
    Translation {
        groups: reply
            .groups
            .into_iter()
            .map(|g| TranslatedGroup {
                first: g.first,
                last: g.last,
                text: g.text,
                translated: true,
            })
            .collect(),
        open_tail: reply.open_tail,
    }
}

/// Lines `from..to` of `req` as a request of their own; the context is
/// extended with the lines before `from` (keeping its length).
fn sub_request(req: &BatchRequest, from: usize, to: usize) -> BatchRequest {
    let d = req.durations_ms.len();
    let mut ctx = req.context.clone();
    ctx.extend(req.lines[..from].iter().cloned());
    let keep = req.context.len().max(1);
    let ctx = ctx[ctx.len().saturating_sub(keep)..].to_vec();
    BatchRequest {
        context: if from == 0 { req.context.clone() } else { ctx },
        lines: req.lines[from..to].to_vec(),
        durations_ms: req.durations_ms[from.min(d)..to.min(d)].to_vec(),
        ..req.clone()
    }
}

/// Appends `tail` (indices relative to its own start) shifted by `offset`.
/// Only the tail's `open_tail` counts: the head's sentence continues into it.
fn append_rebased(out: &mut Translation, tail: Translation, offset: usize) {
    out.groups
        .extend(tail.groups.into_iter().map(|g| TranslatedGroup {
            first: g.first + offset,
            last: g.last + offset,
            ..g
        }));
    out.open_tail = tail.open_tail;
}

fn source_fallback(lines: &[String]) -> Translation {
    Translation {
        groups: lines
            .iter()
            .enumerate()
            .map(|(i, l)| TranslatedGroup {
                first: i,
                last: i,
                text: l.clone(),
                translated: false,
            })
            .collect(),
        open_tail: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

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
        let sizes = vec![1; texts.len()];
        reply_groups(texts, &sizes, false)
    }

    /// Groups `texts` by `sizes`; group text is `tr:` + the joined source lines.
    fn reply_groups(texts: &[String], sizes: &[usize], open_tail: bool) -> String {
        let mut at = 0;
        let groups: Vec<_> = sizes
            .iter()
            .map(|n| {
                let ids: Vec<usize> = (at + 1..=at + n).collect();
                let text = format!("tr:{}", texts[at..at + n].join(" "));
                at += n;
                serde_json::json!({"ids": ids, "text": text})
            })
            .collect();
        serde_json::json!({ "groups": groups, "open_tail": open_tail }).to_string()
    }

    fn g(first: usize, last: usize, text: &str, translated: bool) -> TranslatedGroup {
        TranslatedGroup {
            first,
            last,
            text: text.into(),
            translated,
        }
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
            durations_ms: vec![],
            protected_names: vec![],
            max_group_lines: 4,
        }
    }

    fn calls(f: &Arc<Fake>) -> Vec<(String, String, usize)> {
        f.calls.lock().unwrap().clone()
    }

    #[tokio::test]
    async fn uses_next_key_then_next_model_on_rate_limit() {
        let f = fake(|m, k, lines| {
            if m == "m1" {
                Err(EngineError::RateLimitedDay)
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
        assert_eq!(out.groups, vec![g(0, 0, "tr:a", true)]);
    }

    #[tokio::test]
    async fn exhaustion_is_announced_once_when_every_slot_is_dead() {
        let f = fake(|m, _, lines| {
            if m == "m1" {
                Err(EngineError::RateLimitedDay)
            } else {
                Ok(reply(lines))
            }
        });
        let chain = EngineChain::new(vec![slot(&f, "m1", "k"), slot(&f, "m2", "k")]);
        chain.translate(&req(&["a"])).await;
        assert!(!chain.exhaustion_announced(), "one slot still lives");
        let f2 = fake(|_, _, _| Err(EngineError::RateLimitedDay));
        let dead = EngineChain::new(vec![slot(&f2, "m1", "k"), slot(&f2, "m2", "k")]);
        assert!(!dead.exhaustion_announced());
        dead.translate(&req(&["a"])).await;
        assert!(dead.exhaustion_announced());
        // Later batches neither call the dead slots nor announce again.
        let before = calls(&f2).len();
        dead.translate(&req(&["b"])).await;
        assert_eq!(calls(&f2).len(), before);
        assert_eq!(dead.announce_count(), 1);
    }

    #[tokio::test]
    async fn dead_slot_is_skipped_on_next_batch() {
        let f = fake(|m, _, lines| {
            if m == "m1" {
                Err(EngineError::RateLimitedDay)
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

    #[tokio::test(start_paused = true)]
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
        // Each batch: one retry on k1 (after the backoff), then k2.
        assert_eq!(keys, vec!["k1", "k1", "k2", "k1", "k1", "k2"]);
    }

    #[tokio::test(start_paused = true)]
    async fn server_error_is_retried_once_on_the_same_slot_after_a_backoff() {
        let n = Arc::new(AtomicUsize::new(0));
        let n2 = n.clone();
        let f = fake(move |_, _, lines| {
            if n2.fetch_add(1, Ordering::SeqCst) == 0 {
                Err(EngineError::Http(503))
            } else {
                Ok(reply(lines))
            }
        });
        let chain = EngineChain::new(vec![slot(&f, "m", "k1"), slot(&f, "m", "k2")]);
        let t0 = Instant::now();
        let out = chain.translate(&req(&["a"])).await;
        assert!(t0.elapsed() >= Duration::from_secs(2));
        assert!(t0.elapsed() < Duration::from_secs(3));
        let keys: Vec<String> = calls(&f).into_iter().map(|c| c.1).collect();
        assert_eq!(keys, vec!["k1", "k1"]);
        assert_eq!(out.groups, vec![g(0, 0, "tr:a", true)]);
    }

    #[tokio::test(start_paused = true)]
    async fn network_error_is_retried_once_then_the_next_slot_is_used() {
        let f = fake(|_, k, lines| {
            if k == "k1" {
                Err(EngineError::Network("timeout".into()))
            } else {
                Ok(reply(lines))
            }
        });
        let chain = EngineChain::new(vec![slot(&f, "m", "k1"), slot(&f, "m", "k2")]);
        chain.translate(&req(&["a"])).await;
        let keys: Vec<String> = calls(&f).into_iter().map(|c| c.1).collect();
        assert_eq!(keys, vec!["k1", "k1", "k2"]);
    }

    #[tokio::test(start_paused = true)]
    async fn client_errors_are_not_retried() {
        for e in [EngineError::Http(400), EngineError::Http(404)] {
            let e2 = e.clone();
            let f = fake(move |_, _, _| Err(e2.clone()));
            let chain = EngineChain::new(vec![slot(&f, "m", "k")]);
            let t0 = Instant::now();
            chain.translate(&req(&["a"])).await;
            assert_eq!(calls(&f).len(), 1, "{e:?}");
            assert!(t0.elapsed() < Duration::from_secs(1));
        }
    }

    #[tokio::test]
    async fn short_reply_keeps_its_lines_and_asks_once_for_the_rest() {
        let f = fake(|_, _, lines| {
            if lines.len() == 4 {
                Ok(reply(&lines[..3]))
            } else {
                Ok(reply(lines))
            }
        });
        let chain = EngineChain::new(vec![slot(&f, "m", "k")]);
        let out = chain.translate(&req(&["a", "b", "c", "d"])).await;
        assert_eq!(
            out.groups,
            vec![
                g(0, 0, "tr:a", true),
                g(1, 1, "tr:b", true),
                g(2, 2, "tr:c", true),
                g(3, 3, "tr:d", true)
            ]
        );
        // 3 of 4 lines kept; one follow-up for the last line, no retry.
        let sizes: Vec<usize> = calls(&f).into_iter().map(|c| c.2).collect();
        assert_eq!(sizes, vec![4, 1]);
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
        // 2 full-batch tries, then first half, then second half.
        assert_eq!(ctxs[2], vec!["x", "y"]);
        assert_eq!(ctxs[3], vec!["a", "b"]);
    }

    #[tokio::test]
    async fn single_line_failure_falls_back_to_source() {
        let f = fake(|_, _, _| Ok("not json".into()));
        let chain = EngineChain::new(vec![slot(&f, "m", "k")]);
        let out = chain.translate(&req(&["hello"])).await;
        assert_eq!(out.groups, vec![g(0, 0, "hello", false)]);
        assert!(!out.open_tail);
        assert_eq!(calls(&f).len(), 2);
    }

    #[tokio::test]
    async fn all_slots_rate_limited_falls_back_to_source() {
        let f = fake(|_, _, _| Err(EngineError::RateLimitedDay));
        let chain = EngineChain::new(vec![slot(&f, "m1", "k"), slot(&f, "m2", "k")]);
        let out = chain.translate(&req(&["a", "b", "c"])).await;
        assert_eq!(
            out.groups,
            vec![
                g(0, 0, "a", false),
                g(1, 1, "b", false),
                g(2, 2, "c", false)
            ]
        );
        assert!(!out.open_tail);
        // Subsequent batch makes no calls at all.
        chain.translate(&req(&["z"])).await;
        assert_eq!(calls(&f).len(), 2);
    }

    #[tokio::test]
    async fn multi_line_groups_and_open_tail_pass_through() {
        let f = fake(|_, _, lines| Ok(reply_groups(lines, &[2, 1], true)));
        let chain = EngineChain::new(vec![slot(&f, "m", "k")]);
        let out = chain.translate(&req(&["a", "b", "c"])).await;
        assert_eq!(
            out.groups,
            vec![g(0, 1, "tr:a b", true), g(2, 2, "tr:c", true)]
        );
        assert!(out.open_tail);
    }

    #[tokio::test]
    async fn bad_grouping_keeps_valid_prefix_and_rebases_indices() {
        // Full batch: overlapping ids (the first group is fine). The rest: one group.
        let f = fake(|_, _, lines| {
            if lines.len() == 4 {
                Ok(r#"{"groups":[{"ids":[1,2],"text":"x"},{"ids":[2,3,4],"text":"y"}]}"#.into())
            } else {
                Ok(reply_groups(lines, &[2], lines[0] == "c"))
            }
        });
        let chain = EngineChain::new(vec![slot(&f, "m", "k")]);
        let out = chain.translate(&req(&["a", "b", "c", "d"])).await;
        assert_eq!(
            out.groups,
            vec![g(0, 1, "x", true), g(2, 3, "tr:c d", true)]
        );
        // The kept head's open_tail (false) is ignored; the follow-up's counts.
        assert!(out.open_tail);
        // Ids 1-2 were fine and kept; only "c d" is asked again.
        let sizes: Vec<usize> = calls(&f).into_iter().map(|c| c.2).collect();
        assert_eq!(sizes, vec![4, 2]);
    }

    #[tokio::test]
    async fn damaged_reply_is_salvaged_and_the_rest_requested_with_context() {
        let seen = Arc::new(Mutex::new(Vec::<(usize, Vec<String>)>::new()));
        let seen2 = seen.clone();
        let f = fake(move |_, _, lines| {
            if lines.len() == 4 {
                // `id` alias plus a key that lost its quote, then truncation.
                Ok(
                    r#"{"groups":[{"id":[1],"text":"A"},{"ids:[2],"text":"B"},{"ids":[3],"te"#
                        .into(),
                )
            } else {
                seen2.lock().unwrap().push((lines.len(), lines.to_vec()));
                Ok(reply(lines))
            }
        });
        let chain = EngineChain::new(vec![slot(&f, "m", "k")]);
        let out = chain.translate(&req(&["a", "b", "c", "d"])).await;
        assert_eq!(
            out.groups,
            vec![
                g(0, 0, "A", true),
                g(1, 1, "B", true),
                g(2, 2, "tr:c", true),
                g(3, 3, "tr:d", true)
            ]
        );
        let sizes: Vec<usize> = calls(&f).into_iter().map(|c| c.2).collect();
        assert_eq!(sizes, vec![4, 2], "one follow-up for the remaining lines");
        assert_eq!(seen.lock().unwrap()[0].1, vec!["c", "d"]);
    }

    #[tokio::test]
    async fn split_ignores_first_half_open_tail() {
        let f = fake(|_, _, lines| {
            if lines.len() == 4 {
                Ok("garbage".into())
            } else {
                Ok(reply_groups(lines, &[2], lines[0] == "a"))
            }
        });
        let chain = EngineChain::new(vec![slot(&f, "m", "k")]);
        let out = chain.translate(&req(&["a", "b", "c", "d"])).await;
        assert!(!out.open_tail);
    }

    #[tokio::test]
    async fn empty_request_makes_no_calls() {
        let f = fake(|_, _, l| Ok(reply(l)));
        let chain = EngineChain::new(vec![slot(&f, "m", "k")]);
        assert!(chain.translate(&req(&[])).await.groups.is_empty());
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
                thinking: None,
                timeout_secs: None,
                profile: None,
                batch_lines: None,
                first_batch_lines: None,
                rpm: Default::default(),
                rpd: Default::default(),
            },
            EngineConfig {
                kind: EngineKind::OpenaiCompat,
                base_url: Some("http://localhost:11434/v1".into()),
                models: vec!["llama".into()],
                api_keys: vec![],
                thinking: None,
                timeout_secs: None,
                profile: None,
                batch_lines: None,
                first_batch_lines: None,
                rpm: Default::default(),
                rpd: Default::default(),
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
            thinking: None,
            timeout_secs: None,
            profile: None,
            batch_lines: None,
            first_batch_lines: None,
            rpm: Default::default(),
            rpd: Default::default(),
        }];
        assert!(matches!(
            EngineChain::from_config(&engines),
            Err(ConfigError::Parse(_))
        ));
    }

    // ---- pacing and 429 handling (virtual time) ----

    fn events_chain(
        slots: Vec<Slot>,
    ) -> (
        EngineChain,
        tokio::sync::mpsc::UnboundedReceiver<crate::events::RunEvent>,
    ) {
        let chain = EngineChain::new(slots);
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        chain.set_events(tx);
        (chain, rx)
    }

    #[test]
    fn pin_moves_model_first_keeps_order() {
        let f = fake(|_, _, lines| Ok(reply(lines)));
        let mut chain = EngineChain::new(vec![
            slot(&f, "a", "k"),
            slot(&f, "b", "k"),
            slot(&f, "c", "k"),
        ]);
        let order =
            |c: &EngineChain| -> Vec<String> { c.slots.iter().map(|s| s.model.clone()).collect() };
        assert!(chain.pin("c"));
        assert_eq!(order(&chain), vec!["c", "a", "b"]);
        assert!(!chain.pin("x"));
        assert_eq!(order(&chain), vec!["c", "a", "b"]);
    }

    #[tokio::test]
    async fn pinned_model_is_asked_first() {
        let f = fake(|_, _, lines| Ok(reply(lines)));
        let mut chain = EngineChain::new(vec![slot(&f, "a", "k"), slot(&f, "b", "k")]);
        assert!(chain.pin("b"));
        chain.translate(&req(&["x"])).await;
        let models: Vec<String> = calls(&f).into_iter().map(|c| c.0).collect();
        assert_eq!(models, vec!["b"]);
    }

    #[tokio::test]
    async fn daily_quota_event_has_reset_time() {
        let f = fake(|m, _, lines| {
            if m == "m1" {
                Err(EngineError::RateLimitedDay)
            } else {
                Ok(reply(lines))
            }
        });
        let (mut chain, mut rx) = events_chain(vec![slot(&f, "m1", "k"), slot(&f, "m2", "k")]);
        // 2026-12-01 12:00 Turkey time; the next Pacific midnight (PST) is
        // 2026-12-02 08:00 UTC.
        chain.now_unix = || 1_796_115_600;
        chain.translate(&req(&["a"])).await;
        let ev = rx.try_recv().expect("quota event");
        assert_eq!(
            ev,
            RunEvent::DailyQuotaHit {
                model: "m1".into(),
                resets_at_unix: 1_796_198_400,
                next_model: Some("m2".into()),
            }
        );
    }

    #[tokio::test(start_paused = true)]
    async fn minute_429_emits_rate_limited() {
        let n = Arc::new(AtomicUsize::new(0));
        let n2 = n.clone();
        let f = fake(move |_, _, lines| {
            if n2.fetch_add(1, Ordering::SeqCst) == 0 {
                Err(EngineError::RateLimitedMinute(Some(Duration::from_secs(5))))
            } else {
                Ok(reply(lines))
            }
        });
        let (chain, mut rx) = events_chain(vec![slot(&f, "m", "k")]);
        chain.translate(&req(&["a"])).await;
        assert_eq!(
            rx.try_recv().unwrap(),
            RunEvent::RateLimited {
                model: "m".into(),
                wait_secs: 5
            }
        );
    }

    #[tokio::test(start_paused = true)]
    async fn network_failure_after_retry_emits_unreachable() {
        let f = fake(|_, _, _| Err(EngineError::Network("down".into())));
        let (chain, mut rx) = events_chain(vec![slot(&f, "m", "k")]);
        chain.translate(&req(&["a"])).await;
        assert_eq!(
            rx.try_recv().unwrap(),
            RunEvent::EngineUnreachable { model: "m".into() }
        );
        assert!(rx.try_recv().is_err(), "one event, after the retry");
    }

    #[tokio::test]
    async fn closed_event_channel_is_ignored() {
        let f = fake(|_, _, _| Err(EngineError::RateLimitedDay));
        let (chain, rx) = events_chain(vec![slot(&f, "m", "k")]);
        drop(rx);
        let out = chain.translate(&req(&["a"])).await;
        assert_eq!(out.groups, vec![g(0, 0, "a", false)]);
    }

    fn limit(rpm: Option<u32>, rpd: Option<u32>) -> SlotLimit {
        SlotLimit { rpm, rpd }
    }

    #[tokio::test(start_paused = true)]
    async fn per_minute_429_waits_the_given_delay_and_retries_the_same_slot() {
        let n = Arc::new(AtomicUsize::new(0));
        let n2 = n.clone();
        let f = fake(move |_, _, lines| {
            if n2.fetch_add(1, Ordering::SeqCst) == 0 {
                Err(EngineError::RateLimitedMinute(Some(Duration::from_secs(5))))
            } else {
                Ok(reply(lines))
            }
        });
        let chain = EngineChain::new(vec![slot(&f, "m", "k1"), slot(&f, "m", "k2")]);
        let t0 = Instant::now();
        let out = chain.translate(&req(&["a"])).await;
        assert!(t0.elapsed() >= Duration::from_secs(5));
        assert!(t0.elapsed() < Duration::from_secs(6));
        let keys: Vec<String> = calls(&f).into_iter().map(|c| c.1).collect();
        assert_eq!(keys, vec!["k1", "k1"], "same slot, not the next key");
        assert_eq!(out.groups, vec![g(0, 0, "tr:a", true)]);
        assert!(!chain.exhaustion_announced());
    }

    #[tokio::test(start_paused = true)]
    async fn per_minute_wait_is_capped_at_sixty_seconds() {
        let n = Arc::new(AtomicUsize::new(0));
        let n2 = n.clone();
        let f = fake(move |_, _, lines| {
            if n2.fetch_add(1, Ordering::SeqCst) == 0 {
                Err(EngineError::RateLimitedMinute(Some(Duration::from_secs(
                    900,
                ))))
            } else {
                Ok(reply(lines))
            }
        });
        let chain = EngineChain::new(vec![slot(&f, "m", "k")]);
        let t0 = Instant::now();
        chain.translate(&req(&["a"])).await;
        assert!(t0.elapsed() >= Duration::from_secs(60));
        assert!(t0.elapsed() < Duration::from_secs(61));
    }

    #[tokio::test(start_paused = true)]
    async fn repeated_per_minute_429s_eventually_give_the_slot_up() {
        let f = fake(|m, _, lines| {
            if m == "m1" {
                Err(EngineError::RateLimitedMinute(Some(Duration::from_secs(1))))
            } else {
                Ok(reply(lines))
            }
        });
        let chain = EngineChain::new(vec![slot(&f, "m1", "k"), slot(&f, "m2", "k")]);
        let out = chain.translate(&req(&["a"])).await;
        let models: Vec<String> = calls(&f).into_iter().map(|c| c.0).collect();
        assert_eq!(models, vec!["m1", "m1", "m1", "m2"]);
        assert_eq!(out.groups, vec![g(0, 0, "tr:a", true)]);
    }

    #[tokio::test(start_paused = true)]
    async fn minute_429_slot_is_usable_again_after_the_window() {
        let limited = Arc::new(AtomicUsize::new(1));
        let l2 = limited.clone();
        let f = fake(move |_, _, lines| {
            if l2.load(Ordering::SeqCst) == 1 {
                Err(EngineError::RateLimitedMinute(Some(Duration::from_secs(1))))
            } else {
                Ok(reply(lines))
            }
        });
        let chain = EngineChain::new(vec![slot(&f, "m", "k")]);
        // Three 429s in a row: the slot is given up, the batch stays source.
        let out = chain.translate(&req(&["a"])).await;
        assert_eq!(calls(&f).len(), 3);
        assert_eq!(out.groups, vec![g(0, 0, "a", false)]);
        // Still inside the window: no request at all.
        chain.translate(&req(&["b"])).await;
        assert_eq!(calls(&f).len(), 3);
        // After the minute the slot works again (the limit is lifted).
        limited.store(0, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_secs(61)).await;
        let out = chain.translate(&req(&["c"])).await;
        assert_eq!(calls(&f).len(), 4);
        assert_eq!(out.groups, vec![g(0, 0, "tr:c", true)]);
    }

    #[tokio::test(start_paused = true)]
    async fn revived_slot_needs_three_fresh_429s_to_die_again() {
        let f = fake(|_, _, _| Err(EngineError::RateLimitedMinute(Some(Duration::from_secs(1)))));
        let chain = EngineChain::new(vec![slot(&f, "m", "k")]);
        chain.translate(&req(&["a"])).await;
        tokio::time::sleep(Duration::from_secs(61)).await;
        chain.translate(&req(&["b"])).await;
        assert_eq!(calls(&f).len(), 6, "3 + 3, not 3 + 1");
    }

    #[tokio::test(start_paused = true)]
    async fn day_spent_slot_stays_dead_after_the_minute() {
        let f = fake(|_, _, _| Err(EngineError::RateLimitedDay));
        let chain = EngineChain::new(vec![slot(&f, "m", "k")]);
        chain.translate(&req(&["a"])).await;
        tokio::time::sleep(Duration::from_secs(3600)).await;
        chain.translate(&req(&["b"])).await;
        assert_eq!(calls(&f).len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn unexplained_429_is_waited_once_then_the_slot_is_dead() {
        let f = fake(|m, _, lines| {
            if m == "m1" {
                Err(EngineError::RateLimited)
            } else {
                Ok(reply(lines))
            }
        });
        let chain = EngineChain::new(vec![slot(&f, "m1", "k"), slot(&f, "m2", "k")]);
        let t0 = Instant::now();
        chain.translate(&req(&["a"])).await;
        let models: Vec<String> = calls(&f).into_iter().map(|c| c.0).collect();
        assert_eq!(models, vec!["m1", "m1", "m2"]);
        assert!(t0.elapsed() >= Duration::from_secs(30));
        // Dead for the rest of the run.
        chain.translate(&req(&["b"])).await;
        assert_eq!(calls(&f).len(), 4);
    }

    #[tokio::test(start_paused = true)]
    async fn per_day_429_kills_the_slot_and_records_the_budget() {
        let dir = tempfile::tempdir().unwrap();
        let usage = dir.path().join("usage.json");
        let f = fake(|m, _, lines| {
            if m == "m1" {
                Err(EngineError::RateLimitedDay)
            } else {
                Ok(reply(lines))
            }
        });
        let mk = || {
            EngineChain::new(vec![
                slot(&f, "m1", "SECRET-KEY"),
                slot(&f, "m2", "SECRET-KEY"),
            ])
            .with_limits(&[limit(None, Some(20)), limit(None, None)])
            .with_usage_file(Some(usage.clone()))
        };
        let chain = mk();
        let t0 = Instant::now();
        chain.translate(&req(&["a"])).await;
        assert!(
            t0.elapsed() < Duration::from_secs(1),
            "no waiting for a daily 429"
        );
        assert_eq!(calls(&f).len(), 2);
        let text = std::fs::read_to_string(&usage).unwrap();
        assert!(!text.contains("SECRET-KEY"), "{text}");
        // A later run starts with that budget spent: m1 is not even tried.
        let again = mk();
        again.translate(&req(&["b"])).await;
        let models: Vec<String> = calls(&f).into_iter().map(|c| c.0).collect();
        assert_eq!(models, vec!["m1", "m2", "m2"]);
    }

    #[tokio::test(start_paused = true)]
    async fn daily_budget_used_up_skips_the_slot_without_sending() {
        let dir = tempfile::tempdir().unwrap();
        let usage = dir.path().join("usage.json");
        let ledger = Ledger::new(Some(usage.clone()));
        let h = key_hash("k");
        ledger.add(&h, "m1");
        ledger.add(&h, "m1");
        let f = fake(|_, _, lines| Ok(reply(lines)));
        let chain = EngineChain::new(vec![slot(&f, "m1", "k"), slot(&f, "m2", "k")])
            .with_limits(&[limit(None, Some(2)), limit(None, Some(2))])
            .with_usage_file(Some(usage));
        chain.translate(&req(&["a"])).await;
        let models: Vec<String> = calls(&f).into_iter().map(|c| c.0).collect();
        assert_eq!(models, vec!["m2"]);
        // m2 has now been used once of two; the count is persisted.
        assert_eq!(ledger.used(&h, "m2"), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn requests_are_counted_even_without_a_daily_limit() {
        let dir = tempfile::tempdir().unwrap();
        let usage = dir.path().join("usage.json");
        let f = fake(|_, _, lines| Ok(reply(lines)));
        let chain = EngineChain::new(vec![slot(&f, "m1", "k")])
            .with_limits(&[limit(None, None)])
            .with_usage_file(Some(usage.clone()));
        chain.translate(&req(&["a"])).await;
        assert_eq!(Ledger::new(Some(usage)).used(&key_hash("k"), "m1"), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn all_budgets_spent_announces_exhaustion_without_requests() {
        let dir = tempfile::tempdir().unwrap();
        let usage = dir.path().join("usage.json");
        let ledger = Ledger::new(Some(usage.clone()));
        ledger.spend(&key_hash("k"), "m1");
        let f = fake(|_, _, lines| Ok(reply(lines)));
        let chain = EngineChain::new(vec![slot(&f, "m1", "k")])
            .with_limits(&[limit(None, Some(20))])
            .with_usage_file(Some(usage));
        let out = chain.translate(&req(&["a"])).await;
        assert!(calls(&f).is_empty());
        assert_eq!(out.groups, vec![g(0, 0, "a", false)]);
        assert!(chain.exhaustion_announced());
    }

    #[tokio::test(start_paused = true)]
    async fn per_minute_limit_makes_requests_wait_instead_of_failing() {
        let f = fake(|_, _, lines| Ok(reply(lines)));
        let chain = EngineChain::new(vec![slot(&f, "m", "k")]).with_limits(&[limit(Some(2), None)]);
        let t0 = Instant::now();
        chain.translate(&req(&["a"])).await;
        chain.translate(&req(&["b"])).await;
        assert!(
            t0.elapsed() < Duration::from_secs(1),
            "two fit in the minute"
        );
        chain.translate(&req(&["c"])).await;
        assert!(
            t0.elapsed() >= Duration::from_secs(60),
            "third waits for the window"
        );
        assert_eq!(calls(&f).len(), 3);
        assert!(chain.summary().contains("m=3"), "{}", chain.summary());
    }

    #[tokio::test(start_paused = true)]
    async fn limiter_wait_is_cancellable() {
        let f = fake(|_, _, lines| Ok(reply(lines)));
        let chain = Arc::new(
            EngineChain::new(vec![slot(&f, "m", "k")]).with_limits(&[limit(Some(1), None)]),
        );
        let cancel = CancelToken::new();
        chain.set_cancel(cancel.clone());
        chain.translate(&req(&["a"])).await;
        let c2 = chain.clone();
        let task = tokio::spawn(async move { c2.translate(&req(&["b"])).await });
        tokio::time::sleep(Duration::from_secs(2)).await;
        cancel.cancel();
        let t0 = Instant::now();
        let out = task.await.unwrap();
        assert!(t0.elapsed() < Duration::from_secs(1));
        assert_eq!(calls(&f).len(), 1, "the waiting request was never sent");
        assert_eq!(out.groups, vec![g(0, 0, "b", false)]);
    }

    #[tokio::test(start_paused = true)]
    async fn protocol_error_retries_once_on_the_same_slot_then_splits() {
        let f = fake(|_, _, lines| {
            if lines.len() == 2 {
                Ok("garbage".into())
            } else {
                Ok(reply(lines))
            }
        });
        let chain = EngineChain::new(vec![slot(&f, "m", "k")]);
        chain.translate(&req(&["a", "b"])).await;
        let sizes: Vec<usize> = calls(&f).into_iter().map(|c| c.2).collect();
        assert_eq!(sizes, vec![2, 2, 1, 1]);
    }

    async fn garbage_requests(slots: usize, lines: usize) -> (usize, Translation) {
        let f = fake(|_, _, _| Ok("garbage".into()));
        let chain = EngineChain::new(
            (0..slots)
                .map(|i| slot(&f, &format!("m{i}"), "k"))
                .collect(),
        );
        let src: Vec<String> = (0..lines).map(|i| format!("l{i}")).collect();
        let out = chain
            .translate(&req(&src.iter().map(|s| s.as_str()).collect::<Vec<_>>()))
            .await;
        (calls(&f).len(), out)
    }

    #[tokio::test(start_paused = true)]
    async fn always_garbage_costs_at_most_six_requests_per_batch() {
        for n in [8usize, 120] {
            let (count, out) = garbage_requests(1, n).await;
            assert_eq!(count, 6, "n={n}");
            assert_eq!(out.groups.len(), n);
            assert!(out.groups.iter().all(|g| !g.translated));
        }
        // One line cannot be split: try + retry only.
        assert_eq!(garbage_requests(1, 1).await.0, 2);
    }

    #[tokio::test(start_paused = true)]
    async fn protocol_failures_try_the_next_slot_before_splitting() {
        let f = fake(|m, _, lines| {
            if m == "m0" {
                Ok("garbage".into())
            } else {
                Ok(reply(lines))
            }
        });
        let chain = EngineChain::new(vec![slot(&f, "m0", "k"), slot(&f, "m1", "k")]);
        let out = chain.translate(&req(&["a", "b", "c", "d"])).await;
        let seq: Vec<(String, usize)> = calls(&f).into_iter().map(|c| (c.0, c.2)).collect();
        assert_eq!(
            seq,
            vec![("m0".into(), 4), ("m0".into(), 4), ("m1".into(), 4)],
            "no splitting when another slot answers"
        );
        assert!(out.groups.iter().all(|g| g.translated));
        // Two always-garbage slots: bounded by the budget, never ~4n.
        assert_eq!(garbage_requests(2, 120).await.0, 6);
    }

    #[tokio::test(start_paused = true)]
    async fn split_happens_at_most_once() {
        // Only 1-line replies work; a 4-line batch halves once into 2-line
        // halves, which are not halved again.
        let f = fake(|_, _, lines| {
            if lines.len() == 1 {
                Ok(reply(lines))
            } else {
                Ok("garbage".into())
            }
        });
        let chain = EngineChain::new(vec![slot(&f, "m", "k")]);
        let out = chain.translate(&req(&["a", "b", "c", "d"])).await;
        let sizes: Vec<usize> = calls(&f).into_iter().map(|c| c.2).collect();
        assert_eq!(sizes, vec![4, 4, 2, 2, 2, 2]);
        assert!(out.groups.iter().all(|g| !g.translated));
        assert_eq!(out.groups.len(), 4);
    }

    #[tokio::test(start_paused = true)]
    async fn timed_death_never_softens_a_permanent_one() {
        let f = fake(|_, _, lines| Ok(reply(lines)));
        let chain = EngineChain::new(vec![slot(&f, "m", "k")]);
        chain.mark_dead(0);
        chain.mark_dead_for_minute(0);
        tokio::time::sleep(Duration::from_secs(120)).await;
        assert!(chain.is_dead(0));
    }

    #[tokio::test(start_paused = true)]
    async fn exhaustion_is_announced_only_when_every_slot_is_permanently_dead() {
        let f = fake(|_, _, lines| Ok(reply(lines)));
        let chain = EngineChain::new(vec![slot(&f, "m1", "k"), slot(&f, "m2", "k")]);
        chain.mark_dead_for_minute(0);
        chain.mark_dead_for_minute(1);
        assert_eq!(chain.announce_count(), 0, "both only minute-dead");
        chain.mark_dead(0);
        assert_eq!(chain.announce_count(), 0, "one still comes back");
        chain.mark_dead(1);
        assert_eq!(chain.announce_count(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn server_error_retry_is_skipped_when_the_daily_budget_is_now_spent() {
        let dir = tempfile::tempdir().unwrap();
        let usage = dir.path().join("usage.json");
        let f = fake(|m, _, lines| {
            if m == "m1" {
                Err(EngineError::Http(503))
            } else {
                Ok(reply(lines))
            }
        });
        let chain = EngineChain::new(vec![slot(&f, "m1", "k"), slot(&f, "m2", "k")])
            .with_limits(&[limit(None, Some(1)), limit(None, None)])
            .with_usage_file(Some(usage));
        let out = chain.translate(&req(&["a"])).await;
        let models: Vec<String> = calls(&f).into_iter().map(|c| c.0).collect();
        // The first request used m1's whole day: no retry on it.
        assert_eq!(models, vec!["m1", "m2"]);
        assert_eq!(out.groups, vec![g(0, 0, "tr:a", true)]);
    }

    #[tokio::test(start_paused = true)]
    async fn mixed_success_and_failure_never_exceeds_the_batch_cap() {
        // Every reply keeps only the first line (a success each time).
        let f = fake(|_, _, lines| Ok(reply_groups(&lines[..1], &[1], false)));
        let chain = EngineChain::new(vec![slot(&f, "m", "k")]);
        let src: Vec<String> = (0..10).map(|i| format!("l{i}")).collect();
        let out = chain
            .translate(&req(&src.iter().map(|s| s.as_str()).collect::<Vec<_>>()))
            .await;
        assert_eq!(calls(&f).len(), MAX_BATCH_REQUESTS);
        assert_eq!(out.groups.len(), 10, "every line is covered");
        let translated = out.groups.iter().filter(|g| g.translated).count();
        assert_eq!(translated, MAX_BATCH_REQUESTS);
        assert!(
            out.groups[MAX_BATCH_REQUESTS..]
                .iter()
                .all(|g| !g.translated)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn server_error_retries_are_the_only_requests_beyond_the_cap() {
        // Always 503 on two slots: each slot visit = 1 counted + 1 retry.
        let f = fake(|_, _, _| Err(EngineError::Http(503)));
        let chain = EngineChain::new(vec![slot(&f, "m1", "k"), slot(&f, "m2", "k")]);
        chain.translate(&req(&["a", "b"])).await;
        assert_eq!(calls(&f).len(), 4);
    }

    /// Engine that records (context, line count) of every request.
    struct Rec(Mutex<Vec<(Vec<String>, usize)>>);

    #[async_trait::async_trait]
    impl Engine for Rec {
        async fn complete(&self, _: &str, _: &str, p: &str) -> Result<String, EngineError> {
            let v: serde_json::Value =
                serde_json::from_str(p.rsplit("Input:\n").next().unwrap()).unwrap();
            let ctx = v["context"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c.as_str().unwrap().to_string())
                .collect();
            let lines: Vec<String> = v["lines"]
                .as_array()
                .unwrap()
                .iter()
                .map(|l| l["text"].as_str().unwrap().to_string())
                .collect();
            self.0.lock().unwrap().push((ctx, lines.len()));
            Ok(reply(&lines))
        }
    }

    fn lines_n(n: usize) -> BatchRequest {
        let owned: Vec<String> = (0..n).map(|i| format!("l{i}")).collect();
        let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
        let mut r = req(&refs);
        r.context = vec!["c0".into(), "c1".into()];
        r
    }

    #[tokio::test]
    async fn a_batch_falling_back_to_a_smaller_slot_goes_out_in_chunks() {
        // Cloud slot (no own limit) dies; the 20-line local slot takes the
        // 120-line batch in six chunks with context carried, shift = 0.
        let cloud = fake(|_, _, _| Err(EngineError::Auth));
        let local = Arc::new(Rec(Mutex::new(Vec::new())));
        let chain = EngineChain::new(vec![
            slot(&cloud, "cloud", "k"),
            Slot {
                engine: local.clone(),
                model: "gemma".into(),
                key: String::new(),
            },
        ])
        .with_batch_limits(vec![
            SlotBatch::default(),
            SlotBatch {
                first: Some(4),
                regular: Some(20),
            },
        ]);
        let out = chain.translate(&lines_n(120)).await;
        let rec = local.0.lock().unwrap().clone();
        assert_eq!(rec.iter().map(|r| r.1).collect::<Vec<_>>(), vec![20; 6]);
        assert_eq!(rec[0].0, vec!["c0", "c1"]);
        // Context of chunk 2 = the 2 lines just before it (same length).
        assert_eq!(rec[1].0, vec!["l18", "l19"]);
        assert_eq!(rec[5].0, vec!["l98", "l99"]);
        assert_eq!(out.groups.len(), 120);
        for (i, g) in out.groups.iter().enumerate() {
            assert_eq!((g.first, g.last), (i, i));
            assert_eq!(g.text, format!("tr:l{i}"));
            assert!(g.translated);
        }
        assert!(!out.open_tail);
        // 1 dead-slot request + 6 chunks: far under the chunked bound.
        assert_eq!(chain.request_count(), 7);
    }

    #[tokio::test]
    async fn a_legitimately_chunked_batch_is_not_cut_short_by_the_budget() {
        // 200 lines in chunks of 10 = 20 requests, more than the plain cap of
        // 6, yet nothing stays untranslated.
        let local = Arc::new(Rec(Mutex::new(Vec::new())));
        let chain = EngineChain::new(vec![Slot {
            engine: local.clone(),
            model: "g".into(),
            key: String::new(),
        }])
        .with_batch_limits(vec![SlotBatch {
            first: None,
            regular: Some(10),
        }]);
        let out = chain.translate(&lines_n(200)).await;
        assert_eq!(local.0.lock().unwrap().len(), 20);
        assert!(out.groups.iter().all(|g| g.translated));
        assert_eq!(out.groups.len(), 200);
    }

    #[tokio::test]
    async fn a_slot_big_enough_is_used_without_chunking() {
        let f = fake(|_, _, l| Ok(reply(l)));
        let chain = EngineChain::new(vec![slot(&f, "m", "k")]).with_batch_limits(vec![SlotBatch {
            first: None,
            regular: Some(120),
        }]);
        chain.translate(&lines_n(120)).await;
        assert_eq!(calls(&f).len(), 1);
    }

    #[test]
    fn batch_plan_uses_the_primary_slot_then_the_global_values() {
        let f = fake(|_, _, l| Ok(reply(l)));
        let cfg = crate::config::Config::default();
        let plain = EngineChain::new(vec![slot(&f, "m", "k")]);
        assert_eq!(plain.batch_plan(&cfg), (8, 120));
        let local = EngineChain::new(vec![slot(&f, "m", "k"), slot(&f, "n", "k")])
            .with_batch_limits(vec![
                SlotBatch {
                    first: Some(4),
                    regular: Some(20),
                },
                SlotBatch::default(),
            ]);
        assert_eq!(local.batch_plan(&cfg), (4, 20));
    }

    #[test]
    fn from_config_gives_each_engine_its_profile_batch_limits() {
        let mk = |url: Option<&str>, kind: EngineKind| EngineConfig {
            kind,
            base_url: url.map(String::from),
            models: vec!["m".into()],
            api_keys: vec!["k".into()],
            thinking: None,
            timeout_secs: None,
            profile: None,
            batch_lines: None,
            first_batch_lines: None,
            rpm: BTreeMap::new(),
            rpd: BTreeMap::new(),
        };
        let cfg = crate::config::Config::default();
        let local = EngineChain::from_config(&[
            mk(Some("http://localhost:11434/v1"), EngineKind::OpenaiCompat),
            mk(None, EngineKind::Gemini),
        ])
        .unwrap();
        assert_eq!(local.batch_plan(&cfg), (4, 20));
        assert_eq!((local.cap(0), local.cap(1)), (20, usize::MAX));
        let cloud = EngineChain::from_config(&[
            mk(None, EngineKind::Gemini),
            mk(Some("http://localhost:11434/v1"), EngineKind::OpenaiCompat),
        ])
        .unwrap();
        assert_eq!(cloud.batch_plan(&cfg), (8, 120));
        // A global setting is the cloud default and does not touch local.
        let mut tuned = cfg.clone();
        tuned.batch_lines = 50;
        tuned.first_batch_lines = 6;
        assert_eq!(cloud.batch_plan(&tuned), (6, 50));
        assert_eq!(local.batch_plan(&tuned), (4, 20));
    }

    #[tokio::test(start_paused = true)]
    async fn chunks_do_not_ask_the_failing_cloud_slot_again() {
        let cloud = fake(|_, _, _| Err(EngineError::Http(503)));
        let local = Arc::new(Rec(Mutex::new(Vec::new())));
        let chain = EngineChain::new(vec![
            slot(&cloud, "cloud", "k"),
            Slot {
                engine: local.clone(),
                model: "gemma".into(),
                key: String::new(),
            },
        ])
        .with_batch_limits(vec![
            SlotBatch::default(),
            SlotBatch {
                first: Some(4),
                regular: Some(20),
            },
        ]);
        let out = chain.translate(&lines_n(120)).await;
        // First walk: the request plus its one 5xx retry; then 6 chunks.
        assert_eq!(calls(&cloud).len(), 2);
        assert_eq!(local.0.lock().unwrap().len(), 6);
        assert_eq!(out.groups.len(), 120);
        assert!(out.groups.iter().all(|g| g.translated));
    }

    #[tokio::test]
    async fn chunk_failures_share_one_budget_for_the_whole_batch() {
        // Garbage replies: 6 chunks, every chunk keeps failing. The shared
        // cap is 6 + 6 counted requests, not 6 per chunk.
        let f = fake(|_, _, _| Ok("garbage".into()));
        let chain = EngineChain::new(vec![slot(&f, "m", "k")]).with_batch_limits(vec![SlotBatch {
            first: None,
            regular: Some(20),
        }]);
        let out = chain.translate(&lines_n(120)).await;
        assert!(
            calls(&f).len() <= MAX_BATCH_REQUESTS + 6,
            "{}",
            calls(&f).len()
        );
        assert_eq!(out.groups.len(), 120);
        assert!(out.groups.iter().all(|g| !g.translated));
    }
}
