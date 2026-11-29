//! Subtitle layout following professional (Netflix-style) rules: split long
//! sentences into short events, break lines at natural points, time events
//! against the source cues and tidy durations and gaps.

use serde::{Deserialize, Serialize};

use crate::cue::Cue;

/// Layout limits; every field can be overridden in the `[layout]` config table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutRules {
    pub max_lines: usize,
    pub max_chars_per_line: usize,
    /// Reading speed above which a debug warning is printed.
    pub max_cps: u32,
    pub min_duration_ms: u64,
    pub max_duration_ms: u64,
    /// Gaps shorter than this between consecutive cues are closed to ~2 frames.
    pub chain_gap_ms: u64,
}

impl Default for LayoutRules {
    fn default() -> Self {
        LayoutRules {
            max_lines: 2,
            max_chars_per_line: 42,
            max_cps: 17,
            min_duration_ms: 1000,
            max_duration_ms: 7000,
            chain_gap_ms: 500,
        }
    }
}

const FORBID: i64 = 1000;
const NEUTRAL: i64 = 24;
const GOOD: i64 = 2;
const AFTER_CONJ: i64 = 30;
const LONE_SHORT: i64 = 1000;
/// Events shorter than this many characters read as orphan fragments.
const MIN_EVENT_CHARS: usize = 28;
/// Penalty (per event) for an event under ~20 chars, or under 1 s, that
/// does not end a sentence.
const ORPHAN: i64 = 60;
const ORPHAN_CHARS: usize = 20;
const ORPHAN_MS: u64 = 1000;

struct Words {
    conj: &'static [&'static str],
    post: &'static [&'static str],
}

fn words_for(lang: &str) -> Words {
    let primary = lang
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match primary.as_str() {
        "tr" => Words {
            conj: &[
                "ve", "ama", "fakat", "ancak", "çünkü", "ki", "veya", "yoksa", "hem", "ne",
            ],
            post: &[
                "için", "gibi", "kadar", "diye", "dek", "göre", "sonra", "önce",
            ],
        },
        "en" => Words {
            conj: &[
                "and", "but", "or", "because", "so", "which", "that", "when", "while", "if",
            ],
            post: &[],
        },
        _ => Words {
            conj: &[],
            post: &[],
        },
    }
}

fn core(tok: &str) -> String {
    tok.trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase()
}

fn ends_sentence(tok: &str) -> bool {
    tok.ends_with(['.', '!', '?', '…'])
        || tok.ends_with(['"', '\'', '”', '»', ')']) && {
            let t = tok.trim_end_matches(['"', '\'', '”', '»', ')']);
            t.ends_with(['.', '!', '?', '…'])
        }
}

fn ends_clause(tok: &str) -> bool {
    tok.ends_with([',', ';', ':'])
}

fn is_cap(tok: &str) -> bool {
    tok.chars()
        .find(|c| c.is_alphanumeric())
        .is_some_and(|c| c.is_uppercase())
}

struct Layout<'a> {
    toks: Vec<&'a str>,
    len: Vec<usize>,
    /// Prefix sums of token lengths.
    pre: Vec<usize>,
    /// `pen[p]`: penalty for a break between token `p` and `p + 1`.
    pen: Vec<i64>,
    max_lines: usize,
    max_chars: usize,
}

impl<'a> Layout<'a> {
    fn new(text: &'a str, lang: &str, rules: &LayoutRules) -> Layout<'a> {
        let toks: Vec<&str> = text.split_whitespace().collect();
        let len: Vec<usize> = toks.iter().map(|t| t.chars().count()).collect();
        let mut pre = vec![0usize];
        for l in &len {
            pre.push(pre.last().copied().unwrap_or(0) + l);
        }
        let w = words_for(lang);
        let cores: Vec<String> = toks.iter().map(|t| core(t)).collect();
        let is_conj_at = |q: usize| -> bool {
            match cores.get(q) {
                Some(c) if c == "ya" && lang_is_tr(lang) => {
                    cores.get(q + 1).is_some_and(|d| d == "da")
                }
                Some(c) => w.conj.contains(&c.as_str()),
                None => false,
            }
        };
        let mut pen = Vec::new();
        for p in 0..toks.len().saturating_sub(1) {
            let (cur, next) = (toks[p], toks[p + 1]);
            let v = if ends_sentence(cur) {
                0
            } else if ends_clause(cur) {
                1
            } else if (is_cap(cur) && is_cap(next))
                || (lang_is_tr(lang) && cores[p] == "ya" && cores[p + 1] == "da")
            {
                FORBID
            } else {
                let mut v = if is_conj_at(p + 1) || w.post.contains(&cores[p].as_str()) {
                    GOOD
                } else {
                    NEUTRAL
                };
                if is_conj_at(p) {
                    v += AFTER_CONJ;
                }
                v
            };
            pen.push(v);
        }
        Layout {
            toks,
            len,
            pre,
            pen,
            max_lines: rules.max_lines.max(1),
            max_chars: rules.max_chars_per_line.max(1),
        }
    }

    fn width(&self, a: usize, b: usize) -> usize {
        self.pre[b] - self.pre[a] + (b - a).saturating_sub(1)
    }

    fn line_ok(&self, a: usize, b: usize) -> bool {
        b - a == 1 || self.width(a, b) <= self.max_chars
    }

    fn lone(&self, a: usize, b: usize, multi: bool) -> i64 {
        if multi && b - a == 1 && self.len[a] <= 3 {
            LONE_SHORT
        } else {
            0
        }
    }

    #[allow(clippy::needless_range_loop)]
    /// Best line layout of tokens `i..j` with the fewest lines: ranges + cost.
    fn lines(&self, i: usize, j: usize) -> Option<(Vec<(usize, usize)>, i64)> {
        let multi = self.toks.len() > 1;
        if self.line_ok(i, j) {
            return Some((vec![(i, j)], self.lone(i, j, multi)));
        }
        let m = self.toks.len() + 1;
        // level[a][b] = (cost, previous line start) for the lines so far.
        let mut level: Vec<Vec<Option<(i64, usize)>>> = vec![vec![None; m]; m];
        for b in i + 1..j {
            if self.line_ok(i, b) {
                level[i][b] = Some((self.lone(i, b, multi), i));
            }
        }
        let mut history = vec![level.clone()];
        for l in 2..=self.max_lines {
            let prev = history.last().cloned().unwrap_or_default();
            let mut next: Vec<Vec<Option<(i64, usize)>>> = vec![vec![None; m]; m];
            for a in i + 1..j {
                for b in a + 1..=j {
                    if !self.line_ok(a, b) {
                        continue;
                    }
                    let mut best: Option<(i64, usize)> = None;
                    for c in i..a {
                        let Some((pc, _)) = prev[c][a] else { continue };
                        let diff = self.width(a, b) as i64 - self.width(c, a) as i64;
                        let shape = if diff >= 0 { diff } else { -2 * diff };
                        let cost = pc + self.pen[a - 1] + shape + self.lone(a, b, multi);
                        if best.is_none_or(|(bc, _)| cost < bc) {
                            best = Some((cost, c));
                        }
                    }
                    next[a][b] = best;
                }
            }
            history.push(next);
            // Is there a complete layout ending at `j` with `l` lines?
            let last = history.last().cloned().unwrap_or_default();
            let mut best: Option<(i64, usize)> = None;
            for a in i + 1..j {
                if let Some((cost, _)) = last[a][j] {
                    if best.is_none_or(|(bc, _)| cost < bc) {
                        best = Some((cost, a));
                    }
                }
            }
            if let Some((cost, mut a)) = best {
                let mut out = vec![(a, j)];
                let mut b = j;
                for lv in (1..l).rev() {
                    let (_, c) = history[lv][a][b]?;
                    out.push((c, a));
                    b = a;
                    a = c;
                }
                out.reverse();
                return Some((out, cost));
            }
        }
        None
    }

    fn render(&self, lines: &[(usize, usize)]) -> String {
        lines
            .iter()
            .map(|&(a, b)| self.toks[a..b].join(" "))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Splits all tokens into exactly `k` events minimising cost.
    fn split(&self, k_min: usize, dur: u64) -> Vec<(usize, usize)> {
        let n = self.toks.len();
        let cap = self.max_lines * (self.max_chars + 1);
        let longest = self.len.iter().copied().max().unwrap_or(0);
        let mut memo: Vec<Vec<Option<Option<i64>>>> = vec![vec![None; n + 1]; n + 1];
        let mut ecost = |i: usize, j: usize| -> Option<i64> {
            if let Some(v) = memo[i][j] {
                return v;
            }
            let v = if j - i > 1 && self.width(i, j) > cap && longest <= self.max_chars {
                None
            } else {
                self.lines(i, j).map(|(_, c)| c)
            };
            memo[i][j] = Some(v);
            v
        };
        let total = self.width(0, n) as i64;
        let orphan = |i: usize, j: usize| -> i64 {
            let share = dur * self.width(i, j) as u64 / total.max(1) as u64;
            let short = self.width(i, j) < ORPHAN_CHARS || share < ORPHAN_MS;
            if short && !ends_sentence(self.toks[j - 1]) {
                ORPHAN
            } else {
                0
            }
        };
        let mut k = k_min.clamp(1, n);
        loop {
            let avg = total / k as i64;
            let mut prev: Vec<Option<i64>> = vec![None; n + 1];
            let mut rows: Vec<Vec<usize>> = Vec::new();
            for lv in 1..=k {
                let mut row: Vec<Option<i64>> = vec![None; n + 1];
                let mut back = vec![0usize; n + 1];
                for j in lv..=n {
                    for i in lv - 1..j {
                        let base = if lv == 1 {
                            if i != 0 {
                                continue;
                            }
                            0
                        } else {
                            match prev[i] {
                                Some(v) => v + self.pen[i - 1],
                                None => continue,
                            }
                        };
                        let Some(ec) = ecost(i, j) else { continue };
                        let cost = base + ec + (self.width(i, j) as i64 - avg).abs() + orphan(i, j);
                        if row[j].is_none_or(|c| cost < c) {
                            row[j] = Some(cost);
                            back[j] = i;
                        }
                    }
                }
                rows.push(back);
                prev = row;
            }
            if prev[n].is_some() || k >= n {
                let mut out = Vec::new();
                let mut j = n;
                for lv in (0..rows.len()).rev() {
                    let i = rows[lv][j];
                    out.push((i, j));
                    j = i;
                }
                out.reverse();
                return out;
            }
            k += 1;
        }
    }
}

fn lang_is_tr(lang: &str) -> bool {
    lang.split(['-', '_'])
        .next()
        .is_some_and(|p| p.eq_ignore_ascii_case("tr"))
}

/// Splits `text` (the translation of the source cues `src`) into laid-out
/// cues that lie within the source span.
pub fn layout_group(text: &str, src: &[Cue], lang: &str, rules: &LayoutRules) -> Vec<Cue> {
    let (Some(first), Some(last)) = (src.first(), src.last()) else {
        return Vec::new();
    };
    let (s, e) = (first.start_ms, last.end_ms);
    let dur = e.saturating_sub(s);
    let lay = Layout::new(text, lang, rules);
    let n = lay.toks.len();
    let one = |text: String| {
        vec![Cue {
            start_ms: s,
            end_ms: e,
            text,
            origin: first.origin,
            untranslated: false,
        }]
    };
    if n == 0 {
        return one(text.trim().to_string());
    }
    let max_dur = rules.max_duration_ms.max(1);
    let k_dur = dur.div_ceil(max_dur).max(1) as usize;
    // Long but short-textured groups are not cut into orphan fragments: the
    // cue stays whole and `finalize_timing` trims it to the maximum duration.
    let by_text = (lay.width(0, n) / MIN_EVENT_CHARS).max(1);
    let k_dur = k_dur.min(n).min(dur.max(1) as usize).min(by_text);
    let mut events = lay.split(k_dur, dur);
    // Uneven text shares can push an event past the maximum duration; add
    // events until every proportional share fits (or nothing is left to split).
    let too_long = |ev: &[(usize, usize)]| {
        let total: u64 = ev.iter().map(|&(a, b)| lay.width(a, b) as u64).sum();
        ev.iter()
            .any(|&(a, b)| dur * lay.width(a, b) as u64 / total.max(1) > max_dur)
    };
    while events.len() < n.min(dur as usize).min(by_text) && too_long(&events) {
        events = lay.split(events.len() + 1, dur);
    }
    let k = events.len();
    if k == 1 {
        let (lines, _) = lay.lines(0, n).unwrap_or((vec![(0, n)], 0));
        return one(lay.render(&lines));
    }
    if dur < k as u64 {
        return one(lay.render(&[(0, n)]));
    }

    let widths: Vec<u64> = events
        .iter()
        .map(|&(a, b)| lay.width(a, b) as u64)
        .collect();
    let total: u64 = widths.iter().sum::<u64>().max(1);
    let mut starts = vec![s; k];
    let mut ends = vec![e; k];
    let mut cum = 0u64;
    for idx in 0..k - 1 {
        cum += widths[idx];
        let ideal = s + (dur as u128 * cum as u128 / total as u128) as u64;
        let ideal_dur = dur * widths[idx].min(widths[idx + 1]) / total;
        let tol = ideal_dur * 2 / 5;
        let cur_start = starts[idx];
        let room = (k - 1 - idx) as u64;
        let mut best: Option<(u64, u64, u64)> = None;
        for i in 0..src.len().saturating_sub(1) {
            let (end_i, start_n) = (src[i].end_ms, src[i + 1].start_ms);
            if end_i <= cur_start || start_n < end_i || start_n + room > e {
                continue;
            }
            let dist = if ideal < end_i {
                end_i - ideal
            } else {
                ideal.saturating_sub(start_n)
            };
            if dist <= tol && best.is_none_or(|(d, _, _)| dist < d) {
                best = Some((dist, end_i, start_n));
            }
        }
        let (end_prev, start_next) = match best {
            Some((_, a, b)) => (a, b),
            None => {
                let t = ideal.clamp(cur_start + 1, e - room);
                (t, t)
            }
        };
        ends[idx] = end_prev;
        starts[idx + 1] = start_next;
    }

    let debug = std::env::var_os("CHEVREN_DEBUG").is_some();
    let mut out = Vec::with_capacity(k);
    for (idx, &(a, b)) in events.iter().enumerate() {
        let (lines, _) = lay.lines(a, b).unwrap_or((vec![(a, b)], 0));
        let c = Cue {
            start_ms: starts[idx],
            end_ms: ends[idx],
            text: lay.render(&lines),
            origin: first.origin,
            untranslated: false,
        };
        if debug {
            let chars = lay.width(a, b) as u64;
            let ms = c.end_ms.saturating_sub(c.start_ms);
            if ms > 0 && chars * 1000 > ms * u64::from(rules.max_cps) {
                eprintln!(
                    "[chevren layout] {chars} chars in {ms} ms exceeds {} cps: {:?}",
                    rules.max_cps, c.text
                );
            }
        }
        out.push(c);
    }
    out
}

/// Enforces min/max duration and closes short gaps, in place. Cues must be
/// ordered and non-overlapping.
pub fn finalize_timing(cues: &mut [Cue], rules: &LayoutRules) {
    let n = cues.len();
    for i in 0..n {
        let next_start = cues.get(i + 1).map(|c| c.start_ms);
        let c = &mut cues[i];
        if c.end_ms.saturating_sub(c.start_ms) < rules.min_duration_ms {
            let want = c.start_ms + rules.min_duration_ms;
            let limit = next_start.unwrap_or(want);
            c.end_ms = c.end_ms.max(want.min(limit));
        }
    }
    for i in 0..n.saturating_sub(1) {
        let next_start = cues[i + 1].start_ms;
        let c = &mut cues[i];
        if c.end_ms <= next_start && next_start - c.end_ms < rules.chain_gap_ms {
            // Gap 0 (not Netflix's 2 frames): with a background box any gap
            // makes the box vanish and reappear.
            let new_end = next_start;
            let old_dur = c.end_ms.saturating_sub(c.start_ms);
            let new_dur = new_end.saturating_sub(c.start_ms);
            let floor = old_dur.min(rules.min_duration_ms);
            if new_end > c.start_ms
                && new_dur >= floor
                && (new_dur <= rules.max_duration_ms || new_dur <= old_dur)
            {
                c.end_ms = new_end;
            }
        }
    }
    for c in cues.iter_mut() {
        let dur = c.end_ms.saturating_sub(c.start_ms);
        if dur > rules.max_duration_ms && rules.max_duration_ms > 0 {
            let chars = c.text.chars().filter(|ch| *ch != '\n').count() as u64;
            // Clamp only when the text is still readable in the shorter time.
            if chars * 1000 <= rules.max_duration_ms * u64::from(rules.max_cps) {
                c.end_ms = c.start_ms + rules.max_duration_ms;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cue::Origin;

    fn cue(s: u64, e: u64, t: &str) -> Cue {
        Cue {
            start_ms: s,
            end_ms: e,
            text: t.into(),
            origin: Origin::Auto,
            untranslated: false,
        }
    }

    fn rules() -> LayoutRules {
        LayoutRules::default()
    }

    fn lines(c: &Cue) -> Vec<&str> {
        c.text.split('\n').collect()
    }

    fn len(s: &str) -> usize {
        s.chars().count()
    }

    fn assert_fits(cues: &[Cue], r: &LayoutRules) {
        for c in cues {
            let l = lines(c);
            assert!(l.len() <= r.max_lines, "too many lines: {:?}", c.text);
            for x in l {
                assert!(
                    len(x) <= r.max_chars_per_line || !x.contains(' '),
                    "line too long: {x:?}"
                );
            }
        }
    }

    #[test]
    fn short_text_is_one_single_line_cue() {
        let src = [cue(1000, 3000, "x")];
        let out = layout_group("Merhaba dünya", &src, "tr", &rules());
        assert_eq!(out, vec![cue(1000, 3000, "Merhaba dünya")]);
    }

    #[test]
    fn sixty_chars_make_two_balanced_lines_bottom_not_shorter() {
        let t = "Bu sabah erkenden kalktım ve uzun bir yürüyüşe çıktım bugün";
        assert_eq!(len(t), 59);
        let src = [cue(0, 4000, "x")];
        let out = layout_group(t, &src, "tr", &rules());
        assert_eq!(out.len(), 1);
        let l = lines(&out[0]);
        assert_eq!(l.len(), 2, "{:?}", out[0].text);
        assert!(len(l[1]) >= len(l[0]), "{l:?}");
        assert!(len(l[1]) - len(l[0]) <= 12, "{l:?}");
        assert_eq!(l.join(" "), t);
    }

    #[test]
    fn long_text_splits_into_events_that_each_fit() {
        let t = "Bu çok uzun bir cümle olduğu için ekrana tek seferde sığmayacak ve bu yüzden birkaç ardışık altyazıya bölünmesi gerekiyor, aksi halde videonun büyük bölümünü kapatacak ve izleyiciyi rahatsız edecek.";
        assert!(len(t) > 160);
        let src = [
            cue(0, 5000, "a"),
            cue(5000, 9000, "b"),
            cue(9000, 14000, "c"),
        ];
        let out = layout_group(t, &src, "tr", &rules());
        assert!(out.len() >= 3, "{out:?}");
        assert_fits(&out, &rules());
        let joined: Vec<String> = out.iter().map(|c| c.text.replace('\n', " ")).collect();
        assert_eq!(joined.join(" "), t);
        // No ellipsis or dashes are added.
        assert!(
            out.iter()
                .all(|c| !c.text.contains('…') && !c.text.contains("..."))
        );
    }

    #[test]
    fn breaks_before_conjunction_turkish_and_english() {
        let tr = "Akşam eve gelip yemeğimi yedim ve biraz dinlenip kitap okudum";
        let out = layout_group(tr, &[cue(0, 4000, "x")], "tr", &rules());
        let l = lines(&out[0]);
        assert_eq!(l.len(), 2);
        assert!(l[1].starts_with("ve "), "{l:?}");
        let en = "We went to the market in the morning but it was closed already";
        let out = layout_group(en, &[cue(0, 4000, "x")], "en", &rules());
        let l = lines(&out[0]);
        assert_eq!(l.len(), 2);
        assert!(l[1].starts_with("but "), "{l:?}");
    }

    #[test]
    fn breaks_after_punctuation() {
        let t = "Sonunda eve vardık ve kapıyı açtık, içeri girdik ve lambayı yaktık";
        let out = layout_group(t, &[cue(0, 4000, "x")], "tr", &rules());
        let l = lines(&out[0]);
        assert_eq!(l.len(), 2);
        assert!(l[0].ends_with(','), "{l:?}");
    }

    #[test]
    fn does_not_split_name_and_surname() {
        // The balanced break would fall between the two capitalised words.
        let t = "bugün sabah erken saatlerde karşılaştığım Ahmet Yılmaz bana selam verdi";
        let out = layout_group(t, &[cue(0, 4000, "x")], "tr", &rules());
        let l = lines(&out[0]);
        assert_eq!(l.len(), 2);
        assert!(!l[0].ends_with("Ahmet"), "{l:?}");
        assert!(!l[1].starts_with("Yılmaz"), "{l:?}");
    }

    #[test]
    fn no_single_short_word_on_a_line() {
        let t = "Gerçekten çok güzel bir akşam yemeği hazırlamıştı bize ama";
        let out = layout_group(t, &[cue(0, 4000, "x")], "tr", &rules());
        for c in &out {
            for l in lines(c) {
                assert!(
                    l.contains(' ') || len(l) > 3,
                    "short lone word: {:?}",
                    c.text
                );
            }
        }
    }

    #[test]
    fn overlong_token_stays_on_its_own_line() {
        let long = "a".repeat(60);
        let t = format!("kısa {long} kısa");
        let out = layout_group(&t, &[cue(0, 4000, "x")], "tr", &rules());
        assert!(out.iter().any(|c| lines(c).contains(&long.as_str())));
        assert_fits(&out, &rules());
    }

    #[test]
    fn event_times_snap_to_source_boundaries_within_group() {
        let t = "Bu cümle uzun olduğu için iki parçaya bölünecek ve her parça kaynak sınırına oturacak şekilde zamanlanacak.";
        let src = [cue(1000, 4000, "a"), cue(4200, 8000, "b")];
        let out = layout_group(t, &src, "tr", &rules());
        assert!(out.len() >= 2, "{out:?}");
        assert_eq!(out[0].start_ms, 1000);
        assert_eq!(out.last().unwrap().end_ms, 8000);
        assert_eq!((out[0].end_ms, out[1].start_ms), (4000, 4200), "{out:?}");
        for w in out.windows(2) {
            assert!(w[0].end_ms <= w[1].start_ms);
        }
        assert!(out.iter().all(|c| c.end_ms > c.start_ms));
    }

    #[test]
    fn event_times_fall_back_to_proportional_when_no_boundary_is_near() {
        let t = "Bu cümle tek bir kaynak altyazıdan geliyor ama çok uzun olduğu için iki olaya bölünmek zorunda kalıyor.";
        let src = [cue(0, 6000, "a")];
        let out = layout_group(t, &src, "tr", &rules());
        assert!(out.len() >= 2);
        assert_eq!(out[0].start_ms, 0);
        assert_eq!(out.last().unwrap().end_ms, 6000);
        for w in out.windows(2) {
            assert!(w[0].end_ms <= w[1].start_ms && w[0].end_ms > w[0].start_ms);
        }
    }

    #[test]
    fn short_text_over_long_duration_stays_one_event() {
        // 36 chars over 20 s: splitting would only leave 12-char orphans;
        // `finalize_timing` shortens the cue to 7 s instead.
        let src = [cue(0, 20000, "a")];
        let out = layout_group("Kısa ama çok uzun süren bir cümle bu", &src, "tr", &rules());
        assert_eq!(out.len(), 1, "{out:?}");
        let mut cues = out;
        finalize_timing(&mut cues, &rules());
        assert!(cues[0].end_ms - cues[0].start_ms <= 7000);
    }

    #[test]
    fn long_group_does_not_leave_tiny_orphan_events() {
        // Real case (RHUbOjmO7nw): a 70-char sentence over a long source span
        // used to become "Günümüz dijital dünyasında" / "teknoloji hayatımızın" / ...
        let t = "Günümüz dijital dünyasında teknoloji hayatımızın her yönünü etkiliyor,";
        for total in [8000u64, 12000, 16000, 20000] {
            let src = [
                cue(140, 140 + total / 2, "a"),
                cue(140 + total / 2, 140 + total, "b"),
            ];
            let out = layout_group(t, &src, "tr", &rules());
            assert_eq!(out.len(), 2, "total={total}: {out:?}");
            for c in &out {
                assert!(len(&c.text.replace('\n', " ")) >= 20, "orphan: {c:?}");
            }
            assert_eq!(
                out.iter()
                    .map(|c| c.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
                t
            );
        }
    }

    #[test]
    fn group_that_fits_one_event_is_not_split_within_max_duration() {
        let t = "Günümüz dijital dünyasında teknoloji hayatımızın her yönünü etkiliyor,";
        for total in [3000u64, 5000, 7000] {
            let out = layout_group(t, &[cue(0, total, "a")], "tr", &rules());
            assert_eq!(out.len(), 1, "total={total}: {out:?}");
        }
    }

    #[test]
    fn unknown_language_uses_punctuation_and_balance_only() {
        let t = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu";
        let out = layout_group(t, &[cue(0, 5000, "x")], "xx", &rules());
        assert_fits(&out, &rules());
        assert_eq!(out[0].text.replace('\n', " "), t);
    }

    #[test]
    fn finalize_extends_short_cues_without_overlap() {
        let mut v = vec![cue(0, 400, "a"), cue(700, 1200, "b"), cue(5000, 5100, "c")];
        let mut r = rules();
        r.chain_gap_ms = 0;
        finalize_timing(&mut v, &r);
        assert_eq!((v[0].start_ms, v[0].end_ms), (0, 700));
        assert_eq!((v[1].start_ms, v[1].end_ms), (700, 1700));
        assert_eq!((v[2].start_ms, v[2].end_ms), (5000, 6000));
    }

    #[test]
    fn finalize_chains_small_gaps_to_zero() {
        let mut v = vec![
            cue(0, 2000, "a"),
            cue(2300, 4000, "b"),
            cue(4000, 6000, "c"),
        ];
        finalize_timing(&mut v, &rules());
        assert_eq!(v[0].end_ms, 2300);
        assert_eq!(v[1].end_ms, 4000);
        // Gaps of 500 ms or more stay open.
        let mut v = vec![cue(0, 2000, "a"), cue(2500, 4000, "b")];
        finalize_timing(&mut v, &rules());
        assert_eq!(v[0].end_ms, 2000);
    }

    #[test]
    fn finalize_clamps_max_duration_only_when_text_stays_readable() {
        let mut v = vec![cue(0, 12000, "kısa"), cue(20000, 32000, &"x".repeat(150))];
        let mut r = rules();
        r.chain_gap_ms = 0;
        finalize_timing(&mut v, &r);
        assert_eq!(v[0].end_ms, 7000);
        assert_eq!(v[1].end_ms, 32000);
    }

    #[test]
    fn finalize_timing_survives_inverted_and_unordered_cues() {
        let mut v = vec![cue(5000, 1000, "inverted"), cue(2000, 3000, "next")];
        finalize_timing(&mut v, &rules());
        assert_eq!(v.len(), 2);
        let mut single = vec![cue(9000, 100, "x")];
        finalize_timing(&mut single, &rules());
        let mut over = vec![
            cue(8000, 2000, "a"),
            cue(1000, 500, "b"),
            cue(0, 40000, "c"),
        ];
        finalize_timing(&mut over, &rules());
    }

    #[test]
    fn layout_group_survives_inverted_source_span() {
        let src = [cue(9000, 1000, "a"), cue(8000, 500, "b")];
        let out = layout_group("bir iki üç dört beş altı yedi sekiz", &src, "tr", &rules());
        assert!(!out.is_empty());
    }
}
