//! The Quota screen (spec §7.2): one card per model, in the order the chain
//! tries them. Every number comes from `usage` (never invented): unknown
//! limits show "—", a local model shows "Sınırsız".
//!
//! Card slots are fixed (spec figma-review Z8) so cards in one row are
//! equally tall and their parts line up: title 24, status 28, number 40,
//! bar 6, warning 36, then the table rows. A slot that no card of the row
//! uses is dropped, so a lone card has no phantom gap.

use chrono::{DateTime, FixedOffset, Local, TimeZone};
use eframe::egui::{
    self, Align, Align2, CornerRadius, Layout, Rect, Sense, Stroke, StrokeKind, UiBuilder, pos2,
    vec2,
};
use egui_phosphor::regular as ph;

use crate::gui::shell::{self, Route};
use crate::gui::text;
use crate::gui::theme::Tokens;
use crate::gui::ui::{StatusKind, icon_font, medium, mix, progress_bar, semibold, status_chip};
use crate::usage::UsageReport;

/// Narrower content than this stacks the cards in one column.
const SINGLE_COL_W: f32 = 640.0;
const MIN_CARD_W: f32 = 320.0;
const GAP: f32 = 16.0;
const PAD: f32 = 16.0;
const TITLE_H: f32 = 24.0;
const STATUS_H: f32 = 28.0;
const NUMBER_H: f32 = 40.0;
const BAR_H: f32 = 6.0;
const WARN_H: f32 = 36.0;
const ROW_H: f32 = 27.0;
const SLOT_GAP: f32 = 8.0;

/// Which slots a row of cards reserves. Cards in one row share it, so their
/// parts line up; a slot nobody in the row uses is dropped, so a lone card is
/// never taller than its content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Slots {
    status: bool,
    bar: bool,
    warn: bool,
    rows: usize,
}

impl Slots {
    fn of(chunk: &[QuotaCard]) -> Slots {
        Slots {
            status: chunk.iter().any(|c| c.active),
            bar: chunk.iter().any(|c| !c.local),
            warn: chunk.iter().any(|c| warning_text(c).is_some()),
            rows: chunk.iter().map(|c| table(c).len()).max().unwrap_or(0),
        }
    }

    /// Card height: padding, the slots with their gaps, a 12 px gap above the table.
    fn height(self) -> f32 {
        let mut h = PAD + TITLE_H + SLOT_GAP + NUMBER_H + SLOT_GAP;
        if self.status {
            h += STATUS_H + SLOT_GAP;
        }
        if self.bar {
            h += BAR_H + SLOT_GAP;
        }
        if self.warn {
            h += WARN_H;
        }
        h + 12.0 + self.rows as f32 * ROW_H + PAD
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct QuotaCard {
    pub model: String,
    pub left: Option<u32>,
    pub total: Option<u32>,
    pub used: Option<u32>,
    pub rpm: Option<u32>,
    pub resets: String,
    pub rank: Option<u32>,
    pub exhausted: bool,
    pub local: bool,
    /// The first model that still has room: the one translating now.
    pub active: bool,
    /// Measured quality score and how many models were ranked with it.
    pub overall: Option<f64>,
    pub ranked: usize,
}

/// One card per model of the report, in chain order.
pub fn cards(r: &UsageReport) -> Vec<QuotaCard> {
    let resets = resets_label(r.resets_at_unix, r.now_unix);
    let mut active_taken = false;
    r.models
        .iter()
        .map(|m| {
            let local = m.profile == "local";
            let active = !m.exhausted && !active_taken;
            active_taken |= active;
            QuotaCard {
                model: m.model.clone(),
                left: if local { None } else { m.remaining },
                total: if local { None } else { m.rpd },
                used: m.used,
                rpm: m.rpm,
                resets: resets.clone(),
                rank: m.quality.as_ref().and_then(|q| q.rank),
                exhausted: m.exhausted,
                local,
                active,
                overall: m.quality.as_ref().and_then(|q| q.overall),
                ranked: m.quality.as_ref().map_or(0, |q| q.ranked),
            }
        })
        .collect()
}

/// "11.00 · 7 sa 12 dk sonra" in the machine's local time.
pub fn resets_label(resets_at_unix: i64, now_unix: i64) -> String {
    let offset = Local
        .timestamp_opt(resets_at_unix, 0)
        .single()
        .map_or(0, |d| d.offset().local_minus_utc());
    resets_label_at(resets_at_unix, now_unix, offset)
}

/// [`resets_label`] for a given UTC offset in seconds (testable anywhere).
pub fn resets_label_at(resets_at_unix: i64, now_unix: i64, offset_secs: i32) -> String {
    let tz = FixedOffset::east_opt(offset_secs)
        .unwrap_or_else(|| FixedOffset::east_opt(0).expect("utc"));
    let clock = DateTime::from_timestamp(resets_at_unix, 0)
        .map(|d| d.with_timezone(&tz).format("%H.%M").to_string())
        .unwrap_or_default();
    let mins = (resets_at_unix - now_unix).max(0) / 60;
    text::quota_resets(&clock, mins / 60, mins % 60)
}

/// The big number's text.
pub fn number_text(c: &QuotaCard) -> String {
    if c.local {
        text::tx().quota_unlimited.to_string()
    } else {
        c.left
            .map_or_else(|| text::tx().quota_unknown.to_string(), |n| n.to_string())
    }
}

/// The note under the bar: only when the day's allowance is spent.
pub fn warning_text(c: &QuotaCard) -> Option<String> {
    if !c.exhausted {
        return None;
    }
    Some(
        match c.resets.split(" · ").next().filter(|s| !s.is_empty()) {
            Some(clock) => text::quota_exhausted(clock),
            None => text::tx().quota_exhausted_no_clock.to_string(),
        },
    )
}

/// Cards per row for a content width.
pub fn columns(cw: f32) -> usize {
    if cw < SINGLE_COL_W {
        1
    } else {
        (((cw + GAP) / (MIN_CARD_W + GAP)).floor() as usize).clamp(1, 3)
    }
}

fn quality_text(c: &QuotaCard) -> String {
    match (c.overall, c.rank) {
        (Some(o), Some(r)) => text::quota_quality(o, c.ranked, r),
        _ => text::tx().quota_unknown.to_string(),
    }
}

/// The table rows of a card, `(label, value)`.
fn table(c: &QuotaCard) -> Vec<(&'static str, String)> {
    let used = c.used.map_or_else(
        || text::tx().quota_unknown.to_string(),
        text::quota_requests,
    );
    let mut rows = vec![(text::tx().quota_row_used, used)];
    if !c.local {
        let rpm = c
            .rpm
            .map_or_else(|| text::tx().quota_unknown.to_string(), text::quota_per_min);
        rows.push((text::tx().quota_row_rpm, rpm));
        rows.push((text::tx().quota_row_resets, c.resets.clone()));
    }
    rows.push((text::tx().quota_row_quality, quality_text(c)));
    rows
}

/// Draws the screen. `report` is `None` until the first read.
pub fn show(ui: &mut egui::Ui, t: &Tokens, report: Option<&UsageReport>) {
    let window_w = ui.ctx().screen_rect().width();
    let cw = shell::content_width(window_w, Route::Quota).max(0.0);
    let list = report.map(cards).unwrap_or_default();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let full_w = ui.available_width();
            let left = ((full_w - cw) / 2.0).max(0.0);
            let col = Rect::from_min_size(
                pos2(ui.cursor().min.x + left, ui.cursor().min.y),
                vec2(cw, f32::INFINITY),
            );
            ui.scope_builder(UiBuilder::new().max_rect(col), |ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                ui.add_space(if window_w >= 900.0 { 32.0 } else { 24.0 });
                // Same 40 px title row as the other screens, so titles line up.
                ui.allocate_ui_with_layout(
                    vec2(cw, 40.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(text::title(text::tx().quota_title).color(t.text));
                    },
                );
                ui.add_space(4.0);
                ui.label(text::help(text::tx().quota_help).color(t.text2));
                let pair = report.map_or("", |r| r.quality_pair.as_str());
                let narrow = cw < SINGLE_COL_W;
                if narrow {
                    ui.add_space(12.0);
                    note(ui, t, pair);
                }
                ui.add_space(20.0);
                let cols = columns(cw);
                let card_w = (cw - GAP * (cols as f32 - 1.0)) / cols as f32;
                for chunk in list.chunks(cols) {
                    let slots = Slots::of(chunk);
                    let card_h = slots.height();
                    let (row, _) = ui.allocate_exact_size(vec2(cw, card_h), Sense::hover());
                    ui.add_space(GAP);
                    for (i, c) in chunk.iter().enumerate() {
                        let x = row.left() + i as f32 * (card_w + GAP);
                        card(
                            ui,
                            t,
                            c,
                            slots,
                            Rect::from_min_size(pos2(x, row.top()), vec2(card_w, card_h)),
                        );
                    }
                }
                if !narrow && !list.is_empty() {
                    ui.add_space(4.0);
                    note(ui, t, pair);
                }
                ui.add_space(32.0);
            });
        });
}

fn note(ui: &mut egui::Ui, t: &Tokens, pair: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(
            egui::RichText::new(ph::INFO)
                .font(icon_font(16.0))
                .color(t.text3),
        );
        ui.label(text::help(text::quota_note(pair)).color(t.text3));
    });
}

fn card(ui: &mut egui::Ui, t: &Tokens, c: &QuotaCard, slots: Slots, rect: Rect) {
    let help = text::help_style().resolve(ui.style());
    let radius = CornerRadius::same(14);
    ui.painter().rect_filled(rect, radius, t.surface);
    if c.active {
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(1.0_f32, mix(t.line, t.accent, 0.55)),
            StrokeKind::Inside,
        );
    }
    let inner = rect.shrink(PAD);
    let mut y = inner.top();

    // Title and the kind pill.
    let title_slot = Rect::from_min_size(pos2(inner.left(), y), vec2(inner.width(), TITLE_H));
    let kind_label = if c.local {
        text::tx().quota_local_chip
    } else {
        text::tx().quota_cloud
    };
    let pill_w = {
        let mut pill = ui.new_child(
            UiBuilder::new()
                .max_rect(title_slot)
                .layout(Layout::right_to_left(Align::Center)),
        );
        status_chip(&mut pill, t, StatusKind::Neutral, kind_label)
            .rect
            .width()
    };
    // One line: a longer name is cut by the wrap width, so keep the first row.
    let mut lj = egui::text::LayoutJob::simple(
        c.model.clone(),
        medium(14.0),
        t.text,
        (inner.width() - pill_w - 8.0).max(0.0),
    );
    lj.wrap.max_rows = 1;
    lj.wrap.overflow_character = Some('…');
    let g2 = ui.fonts(|f| f.layout_job(lj));
    ui.painter().galley(
        pos2(title_slot.left(), title_slot.center().y - g2.size().y / 2.0),
        g2,
        t.text,
    );
    y += TITLE_H + SLOT_GAP;

    // Status slot.
    if slots.status && c.active {
        let slot = Rect::from_min_size(pos2(inner.left(), y), vec2(inner.width(), STATUS_H));
        let mut chip = ui.new_child(
            UiBuilder::new()
                .max_rect(slot)
                .layout(Layout::left_to_right(Align::Center)),
        );
        status_chip(&mut chip, t, StatusKind::Live, text::tx().quota_now);
    }
    if slots.status {
        y += STATUS_H + SLOT_GAP;
    }

    // Number slot.
    let num = number_text(c);
    let spent = c.exhausted;
    let big =
        ui.painter()
            .layout_no_wrap(num, semibold(32.0), if spent { t.text3 } else { t.text });
    let bx = inner.left();
    let by = y + (NUMBER_H - big.size().y) / 2.0;
    let bw = big.size().x;
    let bh = big.size().y;
    ui.painter().galley(pos2(bx, by), big, t.text);
    let small = if c.local {
        Some(text::tx().quota_unlimited_note.to_string())
    } else if let Some(total) = c.total {
        Some(text::quota_of_left(total))
    } else if c.left.is_none() {
        Some(text::tx().quota_unknown_note.to_string())
    } else {
        None
    };
    if let Some(s) = small {
        let g = ui.painter().layout_no_wrap(s, help.clone(), t.text2);
        let gh = g.size().y;
        ui.painter()
            .galley(pos2(bx + bw + 8.0, by + bh - gh - 5.0), g, t.text2);
    }
    y += NUMBER_H + SLOT_GAP;

    // Bar (a local model has none).
    if !c.local {
        let frac = match (c.left, c.total) {
            (Some(l), Some(tt)) if tt > 0 => l as f32 / tt as f32,
            _ => 0.0,
        };
        let slot = Rect::from_min_size(pos2(inner.left(), y), vec2(inner.width(), BAR_H));
        let mut bar = ui.new_child(UiBuilder::new().max_rect(slot));
        progress_bar(&mut bar, t, frac, BAR_H);
    }
    if slots.bar {
        y += BAR_H + SLOT_GAP;
    }

    // Warning slot: reserved for the whole row when any card has one.
    if let Some(w) = warning_text(c) {
        ui.painter().text(
            pos2(inner.left(), y + 1.0),
            Align2::LEFT_TOP,
            ph::INFO,
            icon_font(16.0),
            t.text2,
        );
        let mut lj = egui::text::LayoutJob::simple(w, help.clone(), t.text2, inner.width() - 24.0);
        lj.wrap.max_rows = 2;
        lj.wrap.overflow_character = Some('…');
        let g = ui.fonts(|f| f.layout_job(lj));
        ui.painter()
            .galley(pos2(inner.left() + 24.0, y), g, t.text2);
    }
    if slots.warn {
        y += WARN_H;
    }
    y += 12.0;

    // Table.
    for (label, value) in table(c) {
        let mid = y + ROW_H / 2.0;
        ui.painter().text(
            pos2(inner.left(), mid),
            Align2::LEFT_CENTER,
            label,
            help.clone(),
            t.text2,
        );
        ui.painter().text(
            pos2(inner.right(), mid),
            Align2::RIGHT_CENTER,
            value,
            medium(13.0),
            t.text,
        );
        y += ROW_H;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::ModelUsage;

    fn mu(profile: &str, rpd: Option<u32>) -> ModelUsage {
        ModelUsage {
            engine: "gemini".into(),
            profile: profile.into(),
            model: "m".into(),
            key: String::new(),
            used: Some(3),
            rpd,
            rpm: None,
            remaining: rpd,
            exhausted: false,
            quality: None,
        }
    }

    fn report(models: Vec<ModelUsage>) -> UsageReport {
        UsageReport {
            schema: 1,
            day: "2026-12-02".into(),
            now_unix: 1_700_000_000,
            resets_at_unix: 1_700_000_000 + 3600,
            resets_in_secs: 3600,
            local_counter_only: true,
            models,
            quality_pair: String::new(),
        }
    }

    #[test]
    fn quota_card_for_unknown_limits() {
        let c = cards(&report(vec![mu("local", None), mu("cloud", None)]));
        assert!(c[0].local && c[0].left.is_none());
        assert_eq!(number_text(&c[0]), "Sınırsız");
        assert!(!c[1].local);
        assert_eq!(number_text(&c[1]), "—");
    }

    #[test]
    fn resets_label_formats_hours_minutes() {
        let now = 1_700_000_000;
        assert!(resets_label(now + 7 * 3600 + 12 * 60, now).ends_with("7 sa 12 dk sonra"));
        assert!(resets_label(now + 12 * 60, now).ends_with(" · 12 dk sonra"));
    }

    #[test]
    fn resets_label_uses_the_given_offset() {
        let now = 1_700_000_000; // 2023-11-14 22:13:20 UTC
        let at = now + 3600 * 3; // 01:13 UTC next day
        assert_eq!(
            resets_label_at(at, now, 3 * 3600),
            "04.13 · 3 sa 0 dk sonra"
        );
        assert_eq!(resets_label_at(at, now, 0), "01.13 · 3 sa 0 dk sonra");
    }

    #[test]
    fn exhausted_card_says_the_next_model_takes_over() {
        let mut m = mu("cloud", Some(250));
        m.exhausted = true;
        m.used = None;
        m.remaining = Some(0);
        let c = cards(&report(vec![m, mu("cloud", Some(10))]));
        assert!(c[0].exhausted && !c[0].active && c[1].active);
        assert!(
            warning_text(&c[0])
                .unwrap()
                .contains("Sıradaki model devralır")
        );
        assert!(warning_text(&c[1]).is_none());
    }

    #[test]
    fn columns_follow_the_content_width() {
        assert_eq!(columns(639.0), 1);
        assert_eq!(columns(804.0), 2);
        assert_eq!(columns(1572.0), 3);
    }
}
