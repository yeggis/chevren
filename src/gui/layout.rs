//! Player geometry and small pure helpers: the subtitle band no surface may
//! cover, popover placement, the fixed-width counter, translated-range maths
//! and the chrome's fade. Drawing lives in `player_ui`.

use std::time::Duration;

use eframe::egui::{Rect, Vec2, pos2, vec2};

use crate::config::SubtitleStyle;
use crate::player::mpv::{Dims, Frame, band_fractions, place};

/// Clear space between the subtitle band and anything above or below it.
pub const BAND_GAP: f32 = 12.0;
/// The most lines a subtitle (or the waiting text) takes.
pub const BAND_LINES: usize = 2;
/// Space kept between a popover and the window edge / its button.
const EDGE: f32 = 8.0;
/// Space kept between a popover and the window edge.
const POP_MARGIN: f32 = 12.0;
/// The chrome hides after this long without the mouse or keys moving.
pub const IDLE_HIDE: Duration = Duration::from_secs(2);
/// Chrome fade times (seconds).
pub const SHOW_SECS: f32 = 0.14;
pub const HIDE_SECS: f32 = 0.22;

/// Where `lines` lines of subtitle sit, as a window rectangle spanning the
/// video's width. `frame_h` is the window height (mpv scales text with it),
/// `video_rect` the picture, `style` the style that is on screen: its
/// `margin` is the distance from the picture's edge, lift included.
pub fn subtitle_band(frame_h: f32, video_rect: Rect, lines: usize, style: &SubtitleStyle) -> Rect {
    let (w, h) = (video_rect.width(), video_rect.height());
    if w <= 0.0 || h <= 0.0 || frame_h <= 0.0 {
        return Rect::from_min_size(video_rect.min, Vec2::ZERO);
    }
    let frame = Frame {
        w,
        h,
        scale: frame_h / 720.0,
    };
    let (top, bottom) = band_fractions(lines, style, frame);
    Rect::from_min_max(
        pos2(video_rect.left(), video_rect.top() + top * h),
        pos2(video_rect.right(), video_rect.top() + bottom * h),
    )
}

/// The band as mpv really draws it: `place` decides the margin (which mpv
/// measures from the window edge, black bars included, and lifts above the
/// controls while `lifted`), the band is then worked out against the window.
pub fn placed_band(
    win: Rect,
    video: Rect,
    lines: usize,
    base: &SubtitleStyle,
    lifted: bool,
) -> Rect {
    let dims = Dims {
        win_h: win.height(),
        mt: (video.top() - win.top()).max(0.0),
        mb: (win.bottom() - video.bottom()).max(0.0),
    };
    let placed = place(base, Some(dims), lifted);
    let mut shown = placed.style;
    shown.margin = placed.mpv_margin;
    subtitle_band(win.height(), win, lines, &shown)
}

/// Whether a card at `[y, y + h]` keeps `BAND_GAP` clear of `band`.
pub fn fits_clear_of_band(y: f32, h: f32, band: Rect) -> bool {
    y + h <= band.top() - BAND_GAP || y >= band.bottom() + BAND_GAP
}

/// The `size` popover for a button at `anchor`: right edges aligned, the
/// bottom `EDGE` above `seek_top` (the top of the seek bar, which the box
/// never covers, as on YouTube), everything kept `POP_MARGIN` inside
/// `window`. When it is taller than the room above the button its height
/// shrinks (the content scrolls); on a very narrow window its width does.
/// It never looks at the subtitle: the subtitle is lifted over it instead
/// (see [`popover_lift`]).
pub fn popover_rect(anchor: Rect, size: Vec2, window: Rect, seek_top: f32) -> Rect {
    let max_w = (window.width() - 2.0 * POP_MARGIN).max(0.0);
    let w = size.x.min(max_w);
    let left = (anchor.right() - w).clamp(
        window.left() + POP_MARGIN,
        (window.right() - POP_MARGIN - w).max(window.left() + POP_MARGIN),
    );
    let top_limit = window.top() + POP_MARGIN;
    let bottom = (seek_top.min(anchor.top()) - EDGE)
        .min(window.bottom() - POP_MARGIN)
        .max(top_limit);
    let h = size.y.min(bottom - top_limit).max(0.0);
    Rect::from_min_size(pos2(left, bottom - h), vec2(w, h))
}

/// How many more px the subtitle needs kept clear above the controls so its
/// band ends [`BAND_GAP`] below `pop` (0 when it already does, or when the
/// window has no room to lift it). `band_for(extra)` is the band as drawn
/// with that much extra lift.
pub fn popover_lift(pop: Rect, win: Rect, band_for: impl Fn(u32) -> Rect) -> u32 {
    let mut extra = 0u32;
    for _ in 0..3 {
        let band = band_for(extra);
        let over = band.bottom() + BAND_GAP - pop.top();
        // A band that does not reach the box's side or is already clear needs nothing.
        if band.width() <= 0.0 || band.right() <= pop.left() || band.left() >= pop.right() {
            return extra;
        }
        if over <= 0.5 || pop.bottom() + BAND_GAP <= band.top() {
            return extra;
        }
        let next = extra + over.ceil() as u32;
        // Never lift the subtitle out of the window.
        if band_for(next).top() < win.top() {
            return extra;
        }
        extra = next;
    }
    extra
}

/// One cell per character of `text` with its width: every digit has the
/// same, so a running clock does not wobble (the font has no tabular digits).
pub fn counter_cells(text: &str, digit_w: f32) -> Vec<(char, f32)> {
    text.chars()
        .map(|c| {
            let w = match c {
                '0'..='9' => digit_w,
                ':' | '.' | ',' => digit_w * 0.45,
                ' ' => digit_w * 0.4,
                '/' => digit_w * 0.6,
                '%' => digit_w * 1.4,
                _ => digit_w,
            };
            (c, w)
        })
        .collect()
}

/// `4:12` or `1:02:03`.
pub fn clock(secs: f64) -> String {
    let s = if secs.is_finite() && secs > 0.0 {
        secs as u64
    } else {
        0
    };
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Translated ranges (ms) as fractions (0..1) of the video, clipped.
pub fn range_fractions(ranges: &[(u64, u64)], duration_ms: u64) -> Vec<(f32, f32)> {
    if duration_ms == 0 {
        return Vec::new();
    }
    ranges
        .iter()
        .filter_map(|&(a, b)| {
            let (a, b) = (a.min(duration_ms), b.min(duration_ms));
            (b > a).then(|| (a as f32 / duration_ms as f32, b as f32 / duration_ms as f32))
        })
        .collect()
}

/// Share of the video that has translated text, 0..=100: the covered time
/// of the (possibly overlapping) ranges over the duration.
pub fn coverage_percent(ranges: &[(u64, u64)], duration_ms: u64) -> u32 {
    if duration_ms == 0 {
        return 0;
    }
    let mut sorted: Vec<(u64, u64)> = ranges.to_vec();
    sorted.sort_unstable();
    let mut covered = 0u64;
    let mut end = 0u64;
    for (a, b) in sorted {
        let (a, b) = (a.min(duration_ms), b.min(duration_ms));
        let a = a.max(end);
        if b > a {
            covered += b - a;
            end = b;
        }
    }
    (covered * 100 / duration_ms).min(100) as u32
}

/// The stretches of 0..1 that `covered` (sorted, may touch) leaves open.
pub fn uncovered(covered: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut sorted = covered.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    let mut at = 0.0_f32;
    for (a, b) in sorted {
        if a > at + 0.002 {
            out.push((at, a));
        }
        at = at.max(b);
    }
    if at < 0.998 {
        out.push((at, 1.0));
    }
    out
}

/// Whether `pos_ms` lies in a translated range.
pub fn is_covered(ranges: &[(u64, u64)], pos_ms: u64) -> bool {
    ranges.iter().any(|&(a, b)| a <= pos_ms && pos_ms <= b)
}

/// The playhead has run past everything translated so far (the translation
/// is behind), by more than `slack_ms`.
pub fn is_behind(ranges: &[(u64, u64)], pos_ms: u64, slack_ms: u64) -> bool {
    let last = ranges.iter().map(|r| r.1).max().unwrap_or(0);
    pos_ms > last.saturating_add(slack_ms)
}

/// Ease-out curve (0..1 → 0..1).
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Moves the chrome's fade value (0 hidden .. 1 shown) toward its target by
/// `dt` seconds: 140 ms to appear, 220 ms to vanish; `reduce_motion` jumps.
pub fn step_alpha(alpha: f32, visible: bool, dt: f32, reduce_motion: bool) -> f32 {
    let target = if visible { 1.0 } else { 0.0 };
    if reduce_motion {
        return target;
    }
    let secs = if visible { SHOW_SECS } else { HIDE_SECS };
    let step = dt.max(0.0) / secs;
    if visible {
        (alpha + step).min(1.0)
    } else {
        (alpha - step).max(0.0)
    }
}

/// Whether the chrome should be up: input within [`IDLE_HIDE`], or something
/// (an open popover, a drag) holds it.
pub fn chrome_visible(idle: Duration, held: bool) -> bool {
    held || idle < IDLE_HIDE
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(w: f32, h: f32) -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), vec2(w, h))
    }

    #[test]
    fn band_follows_margin_and_lines() {
        let style = SubtitleStyle::default();
        let w = window(1280.0, 720.0);
        let one = subtitle_band(720.0, w, 1, &style);
        let two = subtitle_band(720.0, w, 2, &style);
        assert!(two.height() > one.height());
        assert!((one.bottom() - two.bottom()).abs() < 0.01);
        assert!(two.bottom() < 720.0 && two.top() > 0.0);
        let mut lifted = style.clone();
        lifted.margin += 100;
        assert!(subtitle_band(720.0, w, 2, &lifted).bottom() < two.bottom() - 90.0);
    }

    /// The seek bar's top, as the player lays it out (72 px bar, track at +6).
    fn seek_top_in(wh: f32) -> f32 {
        wh - 72.0 + 6.0
    }

    fn anchor_in(ww: f32, wh: f32) -> Rect {
        Rect::from_min_size(pos2(ww - 140.0, wh - 56.0), vec2(80.0, 32.0))
    }

    #[test]
    fn popover_sits_on_its_button_at_every_window_size() {
        for (ww, wh) in [
            (640.0, 360.0),
            (960.0, 540.0),
            (1280.0, 720.0),
            (1920.0, 1080.0),
            (2560.0, 1440.0),
            (3840.0, 2160.0),
        ] {
            let win = window(ww, wh);
            let anchor = anchor_in(ww, wh);
            for size in [vec2(300.0, 224.0), vec2(340.0, 420.0), vec2(400.0, 900.0)] {
                let r = popover_rect(anchor, size, win, seek_top_in(wh));
                assert!(
                    (r.right() - anchor.right()).abs() < 0.01,
                    "{ww}x{wh}: {r:?}"
                );
                // Just above the seek bar, never over it.
                assert!(
                    (r.bottom() - (seek_top_in(wh) - EDGE)).abs() < 0.01,
                    "{ww}x{wh}: {r:?}"
                );
                assert!(r.bottom() <= seek_top_in(wh), "{ww}x{wh}: {r:?}");
                assert!(r.left() >= POP_MARGIN - 0.01 && r.right() <= ww - POP_MARGIN + 0.01);
                assert!(r.top() >= POP_MARGIN - 0.01, "{r:?}");
            }
        }
    }

    #[test]
    fn popover_is_not_pushed_away_by_the_subtitle() {
        // The reported case: a large window whose lifted subtitle sits right
        // over the bar. The box stays on its button, whatever the band does.
        let win = window(1920.0, 1080.0);
        let anchor = anchor_in(1920.0, 1080.0);
        let r = popover_rect(anchor, vec2(300.0, 224.0), win, seek_top_in(1080.0));
        assert!(seek_top_in(1080.0) - r.bottom() <= 12.0, "{r:?}");
    }

    #[test]
    fn popover_clamps_inside_the_window() {
        let win = window(400.0, 300.0);
        // Button near the left edge: the box cannot hang out of the window.
        let anchor = Rect::from_min_size(pos2(20.0, 250.0), vec2(80.0, 32.0));
        let r = popover_rect(anchor, vec2(340.0, 200.0), win, seek_top_in(300.0));
        assert!((r.left() - POP_MARGIN).abs() < 0.01, "{r:?}");
        // Narrower than the box: the width shrinks.
        let r = popover_rect(anchor, vec2(500.0, 200.0), win, seek_top_in(300.0));
        assert!(
            (r.width() - (400.0 - 2.0 * POP_MARGIN)).abs() < 0.01,
            "{r:?}"
        );
        // Too tall: the height shrinks and the box stays on the button.
        let r = popover_rect(anchor, vec2(300.0, 900.0), win, seek_top_in(300.0));
        assert!((r.top() - POP_MARGIN).abs() < 0.01, "{r:?}");
        assert!(
            (r.bottom() - (seek_top_in(300.0) - EDGE)).abs() < 0.01,
            "{r:?}"
        );
    }

    #[test]
    fn subtitle_lifts_clear_of_the_popover() {
        let style = SubtitleStyle::default();
        for (ww, wh) in [
            (960.0, 540.0),
            (1280.0, 720.0),
            (1920.0, 1080.0),
            (3840.0, 2160.0),
        ] {
            let win = window(ww, wh);
            let anchor = anchor_in(ww, wh);
            for size in [vec2(300.0, 224.0), vec2(340.0, 420.0)] {
                let pop = popover_rect(anchor, size, win, seek_top_in(wh));
                let band_for = |extra: u32| {
                    let mut st = style.clone();
                    st.controls_px += extra;
                    placed_band(win, win, BAND_LINES, &st, true)
                };
                let extra = popover_lift(pop, win, band_for);
                let band = band_for(extra);
                if band.top() >= 0.0 && extra > 0 {
                    assert!(
                        band.bottom() <= pop.top() - BAND_GAP + 1.0,
                        "{ww}x{wh} {size:?}: {band:?} vs {pop:?} (+{extra})"
                    );
                }
                // A box that already clears the band costs nothing.
                let far = Rect::from_min_size(pos2(8.0, 8.0), vec2(40.0, 40.0));
                assert_eq!(popover_lift(far, win, band_for), 0);
            }
        }
    }

    #[test]
    fn cards_stop_before_the_band() {
        let style = SubtitleStyle::default();
        let win = window(960.0, 300.0);
        let band = subtitle_band(300.0, win, 2, &style);
        // One card fits, one that would reach into the 12 px gap does not.
        assert!(fits_clear_of_band(16.0, 40.0, band));
        assert!(!fits_clear_of_band(band.top() - 20.0, 40.0, band));
        assert!(!fits_clear_of_band(band.top() - BAND_GAP + 1.0, 1.0, band));
        assert!(fits_clear_of_band(band.top() - BAND_GAP - 10.0, 10.0, band));
    }

    #[test]
    fn counter_cells_fixed_width() {
        let total = |s: &str| counter_cells(s, 8.0).iter().map(|c| c.1).sum::<f32>();
        assert_eq!(total("1:11 / 1:11"), total("4:44 / 8:08"));
        assert_eq!(total("%11"), total("%58"));
        let cells = counter_cells("4:12", 8.0);
        assert_eq!(cells.len(), 4);
        assert!(
            cells
                .iter()
                .filter(|c| c.0.is_ascii_digit())
                .all(|c| c.1 == 8.0)
        );
    }

    #[test]
    fn clock_formats() {
        assert_eq!(clock(252.4), "4:12");
        assert_eq!(clock(3723.0), "1:02:03");
        assert_eq!(clock(-1.0), "0:00");
        assert_eq!(clock(f64::NAN), "0:00");
    }

    #[test]
    fn coverage_counts_each_millisecond_once() {
        assert_eq!(coverage_percent(&[], 10_000), 0);
        assert_eq!(coverage_percent(&[(0, 5_000)], 10_000), 50);
        // Overlap and ranges past the end count once and clipped.
        assert_eq!(
            coverage_percent(&[(0, 6_000), (4_000, 12_000)], 10_000),
            100
        );
        assert_eq!(coverage_percent(&[(0, 100)], 0), 0);
    }

    #[test]
    fn ranges_become_fractions() {
        let f = range_fractions(&[(0, 2_500), (9_000, 20_000), (3_000, 3_000)], 10_000);
        assert_eq!(f, vec![(0.0, 0.25), (0.9, 1.0)]);
        assert!(range_fractions(&[(0, 1)], 0).is_empty());
    }

    #[test]
    fn uncovered_is_the_complement() {
        assert_eq!(uncovered(&[]), vec![(0.0, 1.0)]);
        assert_eq!(
            uncovered(&[(0.2, 0.4), (0.6, 1.0)]),
            vec![(0.0, 0.2), (0.4, 0.6)]
        );
        assert!(uncovered(&[(0.0, 1.0)]).is_empty());
    }

    #[test]
    fn behind_means_past_everything_translated() {
        let r = [(0, 10_000), (20_000, 30_000)];
        assert!(is_covered(&r, 5_000) && !is_covered(&r, 15_000));
        assert!(!is_behind(&r, 15_000, 3_000));
        assert!(!is_behind(&r, 32_000, 3_000));
        assert!(is_behind(&r, 40_000, 3_000));
        assert!(is_behind(&[], 4_000, 3_000));
    }

    #[test]
    fn chrome_fade_times_and_reduce_motion() {
        let mut a = 0.0;
        for _ in 0..7 {
            a = step_alpha(a, true, 0.02, false);
        }
        assert!((a - 1.0).abs() < 1e-6, "{a}");
        let a = step_alpha(1.0, false, 0.11, false);
        assert!((a - 0.5).abs() < 1e-3, "{a}");
        assert_eq!(step_alpha(0.3, true, 0.001, true), 1.0);
        assert_eq!(step_alpha(0.7, false, 0.001, true), 0.0);
        assert!(chrome_visible(Duration::from_millis(1900), false));
        assert!(!chrome_visible(Duration::from_secs(2), false));
        assert!(chrome_visible(Duration::from_secs(60), true));
    }
}
