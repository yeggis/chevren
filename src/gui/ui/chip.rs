//! Filter chips and the 27 px status chip.

use eframe::egui::{self, Align2, Color32, CornerRadius, Response, Sense, Ui, vec2};

use super::tip::{self, Tip};
use super::{T_SELECT, anim, icon_font, medium, mix};
use crate::gui::theme::Tokens;

pub const CHIP_H: f32 = 32.0;
/// Card status row: always this exact height (spec §12.1).
pub const STATUS_CHIP_H: f32 = 27.0;

/// Width a filter chip takes (so a row can decide whether it must scroll).
pub fn chip_width(ui: &Ui, label: &str, count: Option<usize>) -> f32 {
    let text = match count {
        Some(n) => format!("{label}  {n}"),
        None => label.to_string(),
    };
    ui.painter()
        .layout_no_wrap(text, medium(13.0), egui::Color32::WHITE)
        .size()
        .x
        + 28.0
}

/// Filter chip; the count (if any) follows the label.
pub fn chip(
    ui: &mut Ui,
    t: &Tokens,
    label: &str,
    selected: bool,
    count: Option<usize>,
    tip: Tip,
) -> Response {
    let text = match count {
        Some(n) => format!("{label}  {n}"),
        None => label.to_string(),
    };
    let fg = if selected { t.accent } else { t.text2 };
    let galley = ui.painter().layout_no_wrap(text, medium(13.0), fg);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 28.0, CHIP_H), Sense::click());
    let hov = anim(ui.ctx(), resp.id, resp.hovered(), T_SELECT);
    let sel = anim(ui.ctx(), resp.id.with("sel"), selected, T_SELECT);
    let base = mix(t.raised, t.accent_c, sel);
    let fill = mix(base, t.hover, hov * (1.0 - sel));
    let fg = mix(t.text2, t.accent, sel);
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(255), fill);
    p.galley(
        egui::pos2(rect.left() + 14.0, rect.center().y - galley.size().y / 2.0),
        galley,
        fg,
    );
    tip::attach(ui.ctx(), t, &resp, &tip);
    resp
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusKind {
    Live,
    Neutral,
    Ready,
    Paused,
    Failed,
}

/// (fill, text, icon) of a status chip.
fn look(t: &Tokens, kind: StatusKind) -> (Color32, Color32, Option<&'static str>) {
    use egui_phosphor::regular as ph;
    match kind {
        StatusKind::Live => (t.accent_c, t.accent, None),
        StatusKind::Neutral => (t.raised, t.text2, None),
        StatusKind::Ready => (t.raised, t.text2, Some(ph::CHECK)),
        StatusKind::Paused => (t.raised, t.text2, Some(ph::PAUSE)),
        StatusKind::Failed => (t.danger_c, t.danger, Some(ph::WARNING_CIRCLE)),
    }
}

/// Non-interactive status pill (no tooltip needed: it is not a control).
pub fn status_chip(ui: &mut Ui, t: &Tokens, kind: StatusKind, label: &str) -> Response {
    status_chip_max(ui, t, kind, label, f32::INFINITY)
}

/// Like [`status_chip`], but never wider than `max_w`: a longer label is cut
/// with an ellipsis (the caller shows the full text in a tooltip).
pub fn status_chip_max(
    ui: &mut Ui,
    t: &Tokens,
    kind: StatusKind,
    label: &str,
    max_w: f32,
) -> Response {
    let (fill, fg, icon) = look(t, kind);
    let icon_w = if icon.is_some() || kind == StatusKind::Live {
        14.0 + 6.0
    } else {
        0.0
    };
    let mut job = egui::text::LayoutJob::simple_singleline(label.to_string(), medium(13.0), fg);
    job.wrap = egui::text::TextWrapping {
        max_width: (max_w - icon_w - 20.0).max(0.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let galley = ui.fonts(|f| f.layout_job(job));
    let (rect, resp) = ui.allocate_exact_size(
        vec2(galley.size().x + icon_w + 20.0, STATUS_CHIP_H),
        Sense::hover(),
    );
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(255), fill);
    let mut x = rect.left() + 10.0;
    if let Some(ic) = icon {
        p.text(
            egui::pos2(x + 7.0, rect.center().y),
            Align2::CENTER_CENTER,
            ic,
            icon_font(14.0),
            fg,
        );
        x += icon_w;
    } else if kind == StatusKind::Live {
        p.circle_filled(egui::pos2(x + 4.0, rect.center().y), 3.5, fg);
        x += icon_w;
    }
    p.galley(
        egui::pos2(x, rect.center().y - galley.size().y / 2.0),
        galley,
        fg,
    );
    resp
}

/// Colour family of a [`tag_chip`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagKind {
    Accent,
    Danger,
    Neutral,
}

/// Height of a tag next to a row title.
pub const TAG_H: f32 = 24.0;

/// Small label pill beside a row's title ("Önerilen", "Kurulu"). Not a control.
pub fn tag_chip(ui: &mut Ui, t: &Tokens, kind: TagKind, label: &str) -> Response {
    let (fill, fg) = match kind {
        // A little brighter than the accent tint, so it shows on a selected row.
        TagKind::Accent => (mix(t.accent_c, t.accent, 0.16), t.accent),
        TagKind::Danger => (t.danger_c, t.danger),
        TagKind::Neutral => (t.raised, t.text2),
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), medium(13.0), fg);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 20.0, TAG_H), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(255), fill);
    p.galley(
        egui::pos2(rect.left() + 10.0, rect.center().y - galley.size().y / 2.0),
        galley,
        fg,
    );
    resp
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::ui::run_ui;

    #[test]
    fn status_chip_is_exactly_27_for_every_kind() {
        let hs = run_ui(|ui, t| {
            [
                StatusKind::Live,
                StatusKind::Neutral,
                StatusKind::Ready,
                StatusKind::Paused,
                StatusKind::Failed,
            ]
            .map(|k| status_chip(ui, t, k, "Çeviriliyor").rect.height())
        });
        assert!(hs.iter().all(|h| *h == 27.0), "{hs:?}");
    }

    #[test]
    fn ready_is_neutral_fill_with_check() {
        let t = Tokens::dark();
        let (fill, _, icon) = look(&t, StatusKind::Ready);
        assert_eq!(fill, t.raised);
        assert_eq!(icon, Some(egui_phosphor::regular::CHECK));
    }

    #[test]
    fn tag_chip_is_24_tall_for_every_kind() {
        let hs = run_ui(|ui, t| {
            [TagKind::Accent, TagKind::Danger, TagKind::Neutral]
                .map(|k| tag_chip(ui, t, k, "Önerilen").rect.height())
        });
        assert!(hs.iter().all(|h| *h == TAG_H), "{hs:?}");
    }
}
