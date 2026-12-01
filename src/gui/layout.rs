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

/// The `size` popover for a button at `anchor`: right edges aligned, inside
/// `window`, never within [`BAND_GAP`] of `band`. Normally it ends 12 px
/// above the band; when it does not fit there its height shrinks (the
/// content scrolls). Width shrinks too on a very narrow window.
pub fn popover_rect(anchor: Rect, size: Vec2, band: Rect, window: Rect) -> Rect {
    let max_w = (window.width() - 2.0 * EDGE).max(0.0);
    let w = size.x.min(max_w);
    let left = (anchor.right() - w).clamp(
        window.left() + EDGE,
        (window.right() - EDGE - w).max(window.left() + EDGE),
    );
    // Room between the window top and the button, minus the band's zone.
    let lo = window.top() + EDGE;
    let hi = (anchor.top() - EDGE).max(lo);
    let (zone_top, zone_bottom) = (band.top() - BAND_GAP, band.bottom() + BAND_GAP);
    let below = (zone_bottom.max(lo), hi);
    let above = (lo, zone_top.min(hi));
    let room = |(a, b): (f32, f32)| (b - a).max(0.0);
    // The slot nearest the button that holds the whole popover, else the roomier one.
    let slot = if room(below) >= size.y {
        below
    } else if room(above) >= size.y || room(above) >= room(below) {
        above
    } else {
        below
    };
    let h = size.y.min(room(slot));
    Rect::from_min_size(pos2(left, slot.1 - h), vec2(w, h))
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

    /// The zone no popover may enter.
    fn zone(band: Rect) -> (f32, f32) {
        (band.top() - BAND_GAP, band.bottom() + BAND_GAP)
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

    #[test]
    fn popover_never_enters_band() {
        let mut style = SubtitleStyle::default();
        for (ww, wh) in [
            (320.0, 240.0),
            (640.0, 360.0),
            (960.0, 540.0),
            (1280.0, 720.0),
            (1920.0, 1080.0),
            (3840.0, 2160.0),
        ] {
            for lines in 1..=BAND_LINES {
                for lift in [0u32, 40, 100, 160] {
                    for size in [vec2(300.0, 120.0), vec2(300.0, 400.0), vec2(400.0, 900.0)] {
                        style.margin = 24 + lift;
                        let win = window(ww, wh);
                        let band = subtitle_band(wh, win, lines, &style);
                        let anchor =
                            Rect::from_min_size(pos2(ww - 140.0, wh - 56.0), vec2(80.0, 32.0));
                        let r = popover_rect(anchor, size, band, win);
                        let (zt, zb) = zone(band);
                        let clear =
                            r.height() == 0.0 || r.bottom() <= zt + 0.01 || r.top() >= zb - 0.01;
                        assert!(
                            clear,
                            "{ww}x{wh} lines {lines} lift {lift}: {r:?} vs band {band:?}"
                        );
                        assert!(r.left() >= -0.01 && r.right() <= ww + 0.01, "{r:?}");
                        assert!(r.top() >= -0.01 && r.bottom() <= wh + 0.01, "{r:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn popover_never_enters_band_when_the_video_is_letterboxed() {
        let style = SubtitleStyle::default();
        for (ww, wh) in [
            (1256.0, 1390.0),
            (960.0, 800.0),
            (1920.0, 1080.0),
            (700.0, 900.0),
        ] {
            // 16:9 and 4:3 pictures fitted into the window, bars above and below.
            for aspect in [16.0 / 9.0_f32, 4.0 / 3.0, 2.39] {
                for lifted in [false, true] {
                    let win = window(ww, wh);
                    let h = (ww / aspect).min(wh);
                    let video = Rect::from_center_size(win.center(), vec2(ww.min(h * aspect), h));
                    let band = placed_band(win, video, BAND_LINES, &style, lifted);
                    let anchor = Rect::from_min_size(pos2(ww - 140.0, wh - 56.0), vec2(80.0, 32.0));
                    let r = popover_rect(anchor, vec2(320.0, 300.0), band, win);
                    let (zt, zb) = zone(band);
                    let clear =
                        r.height() == 0.0 || r.bottom() <= zt + 0.01 || r.top() >= zb - 0.01;
                    assert!(
                        clear,
                        "{ww}x{wh} aspect {aspect} lifted {lifted}: {r:?} vs {band:?}"
                    );
                    assert!(band.bottom() <= wh + 0.01 && band.top() >= 0.0, "{band:?}");
                }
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
    fn popover_ends_twelve_above_the_band_when_it_fits() {
        let style = SubtitleStyle::default();
        let win = window(1920.0, 1080.0);
        let band = subtitle_band(1080.0, win, 2, &style);
        let anchor = Rect::from_min_size(pos2(1700.0, 1000.0), vec2(80.0, 32.0));
        let r = popover_rect(anchor, vec2(320.0, 300.0), band, win);
        assert!((r.bottom() - (band.top() - 12.0)).abs() < 0.01, "{r:?}");
        assert_eq!(r.height(), 300.0);
        assert!((r.right() - anchor.right()).abs() < 0.01);
    }

    #[test]
    fn popover_shrinks_when_no_room() {
        let style = SubtitleStyle::default();
        let win = window(960.0, 300.0);
        let band = subtitle_band(300.0, win, 2, &style);
        let anchor = Rect::from_min_size(pos2(800.0, 250.0), vec2(80.0, 32.0));
        let r = popover_rect(anchor, vec2(320.0, 600.0), band, win);
        assert!(r.height() < 600.0 && r.height() > 0.0, "{r:?}");
        assert!(r.bottom() <= band.top() - BAND_GAP + 0.01, "{r:?}");
        assert!(r.top() >= 0.0);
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
