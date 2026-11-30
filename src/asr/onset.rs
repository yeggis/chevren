//! Segment boundary refinement (spoiler fix). Whisper segment starts often sit at the
//! previous segment's end, so silence or music before speech is absorbed into the cue and
//! the subtitle shows up before the speaker says it. Everything here only moves a start
//! later or an end earlier, inside the original range (drift = 0), and falls back to the
//! original range whenever trimming would leave too little.

/// Analysis frame: short enough to catch word onsets, long enough to be stable.
const FRAME_MS: u64 = 20;
/// Noise floor = this percentile of frame energies over the whole window.
const FLOOR_PERCENTILE: f32 = 0.10;
/// Voiced threshold is this many times the noise floor (conservative: music/noise raises it).
const FLOOR_MULT: f32 = 4.0;
/// Absolute minimum threshold (about -50 dBFS) so digital silence never counts as speech.
const ABS_MIN_RMS: f32 = 0.003;
/// Threshold is also at least this fraction of the segment's loud level (p90), so quiet
/// hiss next to loud speech is not mistaken for speech.
const REL_LOUD: f32 = 0.08;
/// Consecutive voiced frames required, so a single click is not an onset.
const MIN_RUN_FRAMES: usize = 3;
/// Kept before the first voiced frame: word onsets are softer than the energy trigger.
const PAD_BEFORE_MS: u64 = 120;
/// Kept after the last voiced frame: word endings decay slowly.
const PAD_AFTER_MS: u64 = 200;
/// A refined cue shorter than this is distrusted and the original range is kept.
const MIN_CUE_MS: u64 = 300;
/// Below this reading speed (chars/s) a cue is almost certainly padded with silence.
const MIN_PLAUSIBLE_CPS: u64 = 8;
/// Typical speech rate (chars/s) used to re-derive a start from the end.
const TYPICAL_CPS: u64 = 12;

fn frame_rms(pcm: &[f32], sample_rate: u32) -> Vec<f32> {
    let n = (sample_rate as u64 * FRAME_MS / 1000).max(1) as usize;
    pcm.chunks(n)
        .filter(|c| c.len() == n)
        .map(|c| (c.iter().map(|s| s * s).sum::<f32>() / n as f32).sqrt())
        .collect()
}

/// Background noise level of a whole window: a low percentile of its frame energies.
pub fn noise_floor(pcm: &[f32], sample_rate: u32) -> f32 {
    let mut e = frame_rms(pcm, sample_rate);
    if e.is_empty() {
        return 0.0;
    }
    e.sort_by(|a, b| a.total_cmp(b));
    e[((e.len() - 1) as f32 * FLOOR_PERCENTILE) as usize]
}

/// First and last voiced instant of `seg` (milliseconds relative to its start, padded),
/// or `None` when nothing is clearly voiced.
pub fn voiced_bounds_ms(seg: &[f32], sample_rate: u32, floor: f32) -> Option<(u64, u64)> {
    let e = frame_rms(seg, sample_rate);
    if e.len() < MIN_RUN_FRAMES {
        return None;
    }
    let mut sorted = e.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let loud = sorted[((sorted.len() - 1) as f32 * 0.9) as usize];
    let thr = (floor * FLOOR_MULT).max(ABS_MIN_RMS).max(loud * REL_LOUD);
    let on: Vec<bool> = e.iter().map(|v| *v > thr).collect();
    let run_at = |i: usize| on[i..i + MIN_RUN_FRAMES].iter().all(|b| *b);
    let last_i = on.len() - MIN_RUN_FRAMES;
    let first = (0..=last_i).find(|&i| run_at(i))?;
    let last = (0..=last_i).rev().find(|&i| run_at(i))? + MIN_RUN_FRAMES;
    let seg_ms = seg.len() as u64 * 1000 / sample_rate as u64;
    let s = (first as u64 * FRAME_MS).saturating_sub(PAD_BEFORE_MS);
    let t = (last as u64 * FRAME_MS + PAD_AFTER_MS).min(seg_ms);
    Some((s, t))
}

/// Move `[start, end)` to the voiced part of its audio. `window_pcm` starts at
/// `window_offset_ms` (absolute). Falls back to the input when the result is too short.
pub fn trim_to_voiced(
    start_ms: u64,
    end_ms: u64,
    window_pcm: &[f32],
    window_offset_ms: u64,
    sample_rate: u32,
    floor: f32,
) -> (u64, u64) {
    if end_ms <= start_ms || start_ms < window_offset_ms {
        return (start_ms, end_ms);
    }
    let sr = sample_rate as u64;
    let a = ((start_ms - window_offset_ms) * sr / 1000) as usize;
    let b = (((end_ms - window_offset_ms) * sr / 1000) as usize).min(window_pcm.len());
    if a >= b {
        return (start_ms, end_ms);
    }
    let Some((s, t)) = voiced_bounds_ms(&window_pcm[a..b], sample_rate, floor) else {
        return (start_ms, end_ms);
    };
    let (ns, ne) = ((start_ms + s).max(start_ms), (start_ms + t).min(end_ms));
    if ne <= ns || ne - ns < MIN_CUE_MS.min(end_ms - start_ms) {
        return (start_ms, end_ms);
    }
    (ns, ne)
}

/// Reading-speed floor: a cue whose text would be read at an implausibly low speed gets
/// its start pulled toward the end (never earlier than the original start).
pub fn reading_speed_start(start_ms: u64, end_ms: u64, text: &str) -> u64 {
    let chars = text.chars().count() as u64;
    let dur = end_ms.saturating_sub(start_ms);
    if chars == 0 || dur == 0 || chars * 1000 >= MIN_PLAUSIBLE_CPS * dur {
        return start_ms;
    }
    let want = (chars * 1000 / TYPICAL_CPS).max(MIN_CUE_MS);
    start_ms.max(end_ms.saturating_sub(want)).min(end_ms - 1)
}

/// Pick the first token's `t0` unless it merely repeats the segment start, in which case
/// use the next token's. The result is clamped to `[seg_start, seg_end)`.
pub fn token_start(t0s: &[i64], seg_start: i64, seg_end: i64) -> i64 {
    let pick = match t0s {
        [] => seg_start,
        [a, ..] if *a != seg_start => *a,
        [_, b, ..] => *b,
        [a] => *a,
    };
    if pick > seg_start && pick < seg_end {
        pick
    } else {
        seg_start
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 16_000;

    fn silence(ms: u64) -> Vec<f32> {
        vec![0.0; (ms * SR as u64 / 1000) as usize]
    }
    fn tone(ms: u64, amp: f32) -> Vec<f32> {
        (0..(ms * SR as u64 / 1000) as usize)
            .map(|i| amp * (i as f32 * 2.0 * std::f32::consts::PI * 220.0 / SR as f32).sin())
            .collect()
    }
    fn noise(ms: u64, amp: f32) -> Vec<f32> {
        let mut x: u32 = 12345;
        (0..(ms * SR as u64 / 1000) as usize)
            .map(|_| {
                x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                amp * ((x >> 8) as f32 / (1 << 24) as f32 * 2.0 - 1.0)
            })
            .collect()
    }
    fn mix(a: &[f32], b: &[f32]) -> Vec<f32> {
        a.iter().zip(b).map(|(x, y)| x + y).collect()
    }

    #[test]
    fn silence_then_tone_moves_start_to_onset() {
        let pcm = [silence(3000), tone(2000, 0.3)].concat();
        let (s, e) = trim_to_voiced(0, 5000, &pcm, 0, SR, noise_floor(&pcm, SR));
        assert!((2800..=3000).contains(&s), "start {s}");
        assert!(e <= 5000 && e > 4800, "end {e}");
    }

    #[test]
    fn trailing_silence_moves_end_earlier() {
        let pcm = [tone(1000, 0.3), silence(3000)].concat();
        let (s, e) = trim_to_voiced(0, 4000, &pcm, 0, SR, noise_floor(&pcm, SR));
        assert_eq!(s, 0);
        assert!((1000..=1300).contains(&e), "end {e}");
    }

    #[test]
    fn noise_floor_then_tone_is_trimmed() {
        let n = noise(5000, 0.004);
        let t = [silence(2000), tone(3000, 0.3)].concat();
        let pcm = mix(&n, &t);
        let (s, _) = trim_to_voiced(0, 5000, &pcm, 0, SR, noise_floor(&pcm, SR));
        assert!((1800..=2000).contains(&s), "start {s}");
    }

    #[test]
    fn all_silence_keeps_original() {
        let pcm = silence(4000);
        assert_eq!(trim_to_voiced(0, 4000, &pcm, 0, SR, 0.0), (0, 4000));
    }

    #[test]
    fn all_voiced_keeps_range_inside_original() {
        let pcm = tone(4000, 0.3);
        let (s, e) = trim_to_voiced(0, 4000, &pcm, 0, SR, noise_floor(&pcm, SR));
        assert_eq!((s, e), (0, 4000));
    }

    #[test]
    fn respects_window_offset_and_never_leaves_range() {
        let pcm = [silence(3000), tone(2000, 0.3)].concat();
        let (s, e) = trim_to_voiced(10_500, 14_000, &pcm, 10_000, SR, 0.0);
        assert!(s >= 10_500 && e <= 14_000 && s < e, "{s} {e}");
        assert!((12_800..=13_000).contains(&s), "start {s}");
    }

    #[test]
    fn tiny_voiced_blip_falls_back() {
        let pcm = [silence(2000), tone(80, 0.3), silence(2000)].concat();
        // a blip shorter than the minimum cue must never produce an empty or inverted range
        let (s, e) = trim_to_voiced(0, 4080, &pcm, 0, SR, 0.0);
        assert!(s < e && e <= 4080);
    }

    #[test]
    fn slow_reading_speed_pulls_start_toward_end() {
        // 24 chars over 20 s -> start = end - 24/12 s
        assert_eq!(
            reading_speed_start(10_000, 30_000, "The waters are stilled."),
            30_000 - 23 * 1000 / 12
        );
    }

    #[test]
    fn normal_reading_speed_is_untouched() {
        assert_eq!(reading_speed_start(0, 2000, "twenty four chars here."), 0);
        assert_eq!(reading_speed_start(0, 0, "x"), 0);
        assert_eq!(reading_speed_start(0, 5000, ""), 0);
    }

    #[test]
    fn reading_speed_keeps_min_duration() {
        let s = reading_speed_start(0, 20_000, "ok");
        assert!(s < 20_000 && 20_000 - s >= MIN_CUE_MS);
    }

    #[test]
    fn token_start_uses_second_token_when_first_equals_segment_start() {
        assert_eq!(token_start(&[100, 250, 300], 100, 400), 250);
        assert_eq!(token_start(&[180, 250], 100, 400), 180);
        assert_eq!(token_start(&[100], 100, 400), 100);
        assert_eq!(token_start(&[], 100, 400), 100);
        // outside the segment -> clamped to the original start
        assert_eq!(token_start(&[100, 500], 100, 400), 100);
        assert_eq!(token_start(&[50], 100, 400), 100);
    }
}
