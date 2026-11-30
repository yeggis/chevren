//! Client-side request limits: a per-minute gate and a per-day ledger.
//!
//! Free Gemini tiers allow only a handful of requests per minute and day per
//! model, so requests wait for a free slot instead of being fired and
//! answered with a 429. The daily count lives in a small state file (never
//! the key, only a short hash of it) and resets at midnight Pacific time,
//! which is when Google resets the quota.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::time::Instant;

use crate::config::{EngineConfig, EngineKind};

/// Daily count stored for a slot a 429 declared spent (or whose limit is
/// unknown): larger than any real daily limit.
pub const DAY_SPENT: u32 = 1_000_000;

/// Free-tier limits the table ships with: (model, rpm, rpd).
const BUILTIN: &[(&str, u32, u32)] = &[
    ("gemini-3.5-flash-lite", 15, 500),
    ("gemini-3.6-flash", 5, 20),
    ("gemini-3.8-flash", 5, 20),
    ("gemini-2.5-flash", 5, 20),
];

/// Per-slot limits; `None` means unlimited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SlotLimit {
    pub rpm: Option<u32>,
    pub rpd: Option<u32>,
}

impl SlotLimit {
    /// Config values win over the built-in table; `0` means unlimited.
    /// Only Gemini engines get built-in defaults.
    pub fn resolve(cfg: &EngineConfig, model: &str) -> SlotLimit {
        let name = model.strip_prefix("models/").unwrap_or(model);
        let builtin = match cfg.kind {
            EngineKind::Gemini => BUILTIN.iter().find(|(m, _, _)| *m == name),
            EngineKind::OpenaiCompat => None,
        };
        let pick = |map: &BTreeMap<String, u32>, default: Option<u32>| {
            let v = map
                .get(model)
                .or_else(|| map.get(name))
                .copied()
                .or(default);
            v.filter(|n| *n > 0)
        };
        SlotLimit {
            rpm: pick(&cfg.rpm, builtin.map(|b| b.1)),
            rpd: pick(&cfg.rpd, builtin.map(|b| b.2)),
        }
    }
}

/// Sliding-window request gate. Each call to [`reserve`](Self::reserve)
/// books the next free send time, so concurrent callers queue up in order.
pub struct MinuteGate {
    window: Duration,
    rpm: Option<u32>,
    sent: VecDeque<Instant>,
}

impl MinuteGate {
    pub fn new(rpm: Option<u32>, window: Duration) -> Self {
        MinuteGate {
            window,
            rpm,
            sent: VecDeque::new(),
        }
    }

    /// How long to wait before sending one more request; books that time.
    pub fn reserve(&mut self, now: Instant) -> Duration {
        let Some(rpm) = self.rpm.map(|n| n as usize) else {
            return Duration::ZERO;
        };
        // Only the last `rpm` bookings matter.
        while self.sent.len() > rpm {
            self.sent.pop_front();
        }
        let mut at = now;
        if self.sent.len() == rpm {
            if let Some(first) = self.sent.front() {
                at = at.max(*first + self.window);
            }
        }
        self.sent.push_back(at);
        at.saturating_duration_since(now)
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct LedgerFile {
    /// Pacific calendar day the counts belong to (`YYYY-MM-DD`).
    day: String,
    used: BTreeMap<String, u32>,
}

/// Daily request counts per (key hash, model), persisted best-effort.
pub struct Ledger {
    path: Option<PathBuf>,
}

/// First 12 hex digits of the key's SHA-256; the key itself is never stored.
pub fn key_hash(key: &str) -> String {
    let digest = Sha256::digest(key.as_bytes());
    digest.iter().take(6).map(|b| format!("{b:02x}")).collect()
}

/// Ledger entry name of a (key hash, model) pair.
pub fn entry(hash: &str, model: &str) -> String {
    format!("{hash}:{model}")
}

impl Ledger {
    pub fn new(path: Option<PathBuf>) -> Self {
        Ledger { path }
    }

    fn load(&self, today: &str) -> LedgerFile {
        let loaded = self
            .path
            .as_deref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<LedgerFile>(&s).ok());
        match loaded {
            Some(f) if f.day == today => f,
            _ => LedgerFile {
                day: today.to_string(),
                used: BTreeMap::new(),
            },
        }
    }

    fn store(&self, f: &LedgerFile) {
        let Some(path) = &self.path else { return };
        let _ = write_atomic(path, &serde_json::to_vec(f).unwrap_or_default());
    }

    /// All counts of the Pacific day containing `now_unix`, keyed by
    /// [`entry`]; empty when the file is missing or belongs to another day.
    /// A count of [`DAY_SPENT`] or more means a 429 declared the day spent.
    pub fn counts_at(&self, now_unix: i64) -> BTreeMap<String, u32> {
        self.load(&pacific_day(now_unix)).used
    }

    pub fn used(&self, hash: &str, model: &str) -> u32 {
        self.load(&pacific_day(now_unix()))
            .used
            .get(&entry(hash, model))
            .copied()
            .unwrap_or(0)
    }

    /// Counts one sent request.
    pub fn add(&self, hash: &str, model: &str) {
        self.update(hash, model, |n| n.saturating_add(1));
    }

    /// Records the day's budget as spent (a 429 said so).
    pub fn spend(&self, hash: &str, model: &str) {
        self.update(hash, model, |_| DAY_SPENT);
    }

    fn update(&self, hash: &str, model: &str, f: impl FnOnce(u32) -> u32) {
        if self.path.is_none() {
            return;
        }
        let mut file = self.load(&pacific_day(now_unix()));
        let slot = file.used.entry(entry(hash, model)).or_insert(0);
        *slot = f(*slot);
        self.store(&file);
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Days since 1970-01-01 of a civil date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// Day number of the `n`-th (1-based) Sunday of a month.
fn nth_sunday(year: i64, month: i64, n: i64) -> i64 {
    let first = days_from_civil(year, month, 1);
    // 1970-01-01 was a Thursday: (days + 4) % 7 == 0 is a Sunday.
    let to_sunday = (7 - (first + 4).rem_euclid(7)) % 7;
    first + to_sunday + (n - 1) * 7
}

/// Offset of America/Los_Angeles from UTC at `utc_secs`, in seconds.
/// US rule without a tz database: DST runs from the second Sunday of March
/// 02:00 local (10:00 UTC) to the first Sunday of November 02:00 local
/// (09:00 UTC). Correct for 2007 onward.
fn pacific_offset(utc_secs: i64) -> i64 {
    let year = civil_from_days(utc_secs.div_euclid(86_400)).0;
    let start = nth_sunday(year, 3, 2) * 86_400 + 10 * 3600;
    let end = nth_sunday(year, 11, 1) * 86_400 + 9 * 3600;
    if (start..end).contains(&utc_secs) {
        -7 * 3600
    } else {
        -8 * 3600
    }
}

/// Unix time of the next Pacific midnight after `utc_secs`: when the daily
/// quota resets. DST changes happen at 02:00, so midnight is unambiguous.
pub fn next_reset_unix(utc_secs: i64) -> i64 {
    let local_day = (utc_secs + pacific_offset(utc_secs)).div_euclid(86_400);
    let next = (local_day + 1) * 86_400;
    let pdt = next + 7 * 3600;
    if pacific_offset(pdt) == -7 * 3600 {
        pdt
    } else {
        next + 8 * 3600
    }
}

/// The Pacific calendar day (`YYYY-MM-DD`) at a Unix time.
pub fn pacific_day(utc_secs: i64) -> String {
    let local = utc_secs + pacific_offset(utc_secs);
    let (y, m, d) = civil_from_days(local.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pacific_day_resets_at_pacific_midnight_with_dst() {
        // 2026-11-30 07:59:59 UTC = 2026-11-29 23:59:59 PST; +1 s is the next day.
        let t = days_from_civil(2026, 11, 30) * 86_400 + 7 * 3600 + 59 * 60 + 59;
        assert_eq!(pacific_day(t), "2026-11-29");
        assert_eq!(pacific_day(t + 1), "2026-11-30");
        // Summer (PDT, UTC-7): 2026-07-15 06:59:59 UTC is still the 14th.
        let s = days_from_civil(2026, 7, 15) * 86_400 + 6 * 3600 + 59 * 60 + 59;
        assert_eq!(pacific_day(s), "2026-07-14");
        assert_eq!(pacific_day(s + 1), "2026-07-15");
    }

    #[test]
    fn next_reset_is_the_following_pacific_midnight_across_dst() {
        let at = |y: i64, m: i64, d: i64, h: i64| days_from_civil(y, m, d) * 86_400 + h * 3600;
        // Winter (PST): midnight is 08:00 UTC.
        assert_eq!(next_reset_unix(at(2026, 11, 30, 12)), at(2026, 12, 1, 8));
        // Summer (PDT): midnight is 07:00 UTC.
        assert_eq!(next_reset_unix(at(2026, 7, 15, 12)), at(2026, 7, 16, 7));
        // Just before and just after the reset itself.
        assert_eq!(next_reset_unix(at(2026, 12, 1, 8) - 1), at(2026, 12, 1, 8));
        assert_eq!(next_reset_unix(at(2026, 12, 1, 8)), at(2026, 12, 2, 8));
        // DST ends Nov 1 02:00 PDT: Oct 31 -> midnight PDT, Nov 1 -> PST.
        assert_eq!(next_reset_unix(at(2026, 10, 31, 20)), at(2026, 11, 1, 7));
        assert_eq!(next_reset_unix(at(2026, 11, 1, 12)), at(2026, 11, 2, 8));
        // DST starts Mar 8 02:00 PST: Mar 7 resets in PST, Mar 8 in PDT.
        assert_eq!(next_reset_unix(at(2026, 3, 7, 20)), at(2026, 3, 8, 8));
        assert_eq!(next_reset_unix(at(2026, 3, 8, 12)), at(2026, 3, 9, 7));
        // The reset is exactly where the Pacific day changes.
        for t in [
            at(2026, 11, 30, 12),
            at(2026, 7, 15, 12),
            at(2026, 3, 8, 12),
        ] {
            let r = next_reset_unix(t);
            assert_ne!(pacific_day(r - 1), pacific_day(r));
        }
    }

    #[test]
    fn counts_at_reads_today_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("usage.json");
        let l = Ledger::new(Some(path.clone()));
        std::fs::write(&path, r#"{"day":"2026-11-29","used":{"h:m":4}}"#).unwrap();
        let t = days_from_civil(2026, 11, 30) * 86_400 + 3600; // 2026-11-29 PST evening
        assert_eq!(l.counts_at(t).get("h:m"), Some(&4));
        // After the reset the old file counts for nothing.
        assert!(l.counts_at(next_reset_unix(t)).is_empty());
    }

    #[test]
    fn dst_boundaries_follow_the_us_rule() {
        // 2026: DST starts Sunday March 8 and ends Sunday November 1.
        assert_eq!(nth_sunday(2026, 3, 2), days_from_civil(2026, 3, 8));
        assert_eq!(nth_sunday(2026, 11, 1), days_from_civil(2026, 11, 1));
        let before = days_from_civil(2026, 3, 8) * 86_400 + 10 * 3600 - 1;
        assert_eq!(pacific_offset(before), -8 * 3600);
        assert_eq!(pacific_offset(before + 1), -7 * 3600);
        let end = days_from_civil(2026, 11, 1) * 86_400 + 9 * 3600;
        assert_eq!(pacific_offset(end - 1), -7 * 3600);
        assert_eq!(pacific_offset(end), -8 * 3600);
    }

    #[test]
    fn civil_round_trip() {
        for d in [-1, 0, 20_000, 20_422] {
            let (y, m, dd) = civil_from_days(d);
            assert_eq!(days_from_civil(y, m, dd), d);
        }
        assert_eq!(civil_from_days(0), (1970, 1, 1));
    }

    #[tokio::test]
    async fn gate_spaces_requests_over_the_window() {
        let w = Duration::from_millis(100);
        let mut g = MinuteGate::new(Some(2), w);
        let t0 = Instant::now();
        assert_eq!(g.reserve(t0), Duration::ZERO);
        assert_eq!(g.reserve(t0), Duration::ZERO);
        // Third and fourth wait for the first two to leave the window.
        assert_eq!(g.reserve(t0), w);
        assert_eq!(g.reserve(t0), w);
        // A fifth queues behind the third.
        assert_eq!(g.reserve(t0), 2 * w);
        // Much later everything has expired.
        assert_eq!(g.reserve(t0 + Duration::from_secs(10)), Duration::ZERO);
    }

    #[test]
    fn gate_without_limit_never_waits() {
        let mut g = MinuteGate::new(None, Duration::from_secs(60));
        for _ in 0..100 {
            assert_eq!(g.reserve(Instant::now()), Duration::ZERO);
        }
    }

    fn cfg(kind: EngineKind) -> EngineConfig {
        EngineConfig {
            kind,
            base_url: None,
            models: vec![],
            api_keys: vec![],
            thinking: None,
            timeout_secs: None,
            profile: None,
            batch_lines: None,
            first_batch_lines: None,
            rpm: BTreeMap::new(),
            rpd: BTreeMap::new(),
        }
    }

    #[test]
    fn builtin_table_config_override_and_unknown_models() {
        let mut c = cfg(EngineKind::Gemini);
        assert_eq!(
            SlotLimit::resolve(&c, "gemini-3.5-flash-lite"),
            SlotLimit {
                rpm: Some(15),
                rpd: Some(500)
            }
        );
        assert_eq!(
            SlotLimit::resolve(&c, "gemini-2.5-flash"),
            SlotLimit {
                rpm: Some(5),
                rpd: Some(20)
            }
        );
        assert_eq!(
            SlotLimit::resolve(&c, "something-new"),
            SlotLimit::default()
        );
        c.rpm.insert("gemini-2.5-flash".into(), 100);
        c.rpd.insert("gemini-2.5-flash".into(), 0);
        c.rpm.insert("something-new".into(), 3);
        assert_eq!(
            SlotLimit::resolve(&c, "gemini-2.5-flash"),
            SlotLimit {
                rpm: Some(100),
                rpd: None
            }
        );
        assert_eq!(SlotLimit::resolve(&c, "something-new").rpm, Some(3));
        // Other engine kinds get no built-in defaults.
        let o = cfg(EngineKind::OpenaiCompat);
        assert_eq!(
            SlotLimit::resolve(&o, "gemini-2.5-flash"),
            SlotLimit::default()
        );
    }

    #[test]
    fn ledger_counts_resets_by_day_and_never_stores_the_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("usage.json");
        let l = Ledger::new(Some(path.clone()));
        let h = key_hash("SECRET-KEY-123");
        assert_eq!(h.len(), 12);
        assert_eq!(l.used(&h, "m"), 0);
        l.add(&h, "m");
        l.add(&h, "m");
        l.add(&h, "other");
        assert_eq!(l.used(&h, "m"), 2);
        assert_eq!(l.used(&h, "other"), 1);
        l.spend(&h, "m");
        assert_eq!(l.used(&h, "m"), DAY_SPENT);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("SECRET-KEY-123"), "{text}");
        assert!(text.contains(&h));
        // A file from another day is ignored.
        std::fs::write(&path, r#"{"day":"2000-01-01","used":{"x:m":9}}"#).unwrap();
        assert_eq!(l.used("x", "m"), 0);
    }

    #[test]
    fn ledger_without_path_is_a_no_op() {
        let l = Ledger::new(None);
        l.add("h", "m");
        assert_eq!(l.used("h", "m"), 0);
    }
}
