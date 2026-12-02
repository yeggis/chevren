//! A tick-box row: a 20 px box and a label, the whole row clickable.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, Rect, Response, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};
use egui_phosphor::regular as ph;

use super::tip::{self, Tip};
use super::{T_SELECT, anim, icon_font, medium, mix};
use crate::gui::theme::Tokens;

pub const ROW_H: f32 = 32.0;

/// Toggles `on` when clicked (`changed()` is set then).
pub fn check_row(ui: &mut Ui, t: &Tokens, on: &mut bool, label: &str, tip: Tip) -> Response {
    let (rect, mut resp) =
        ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let k = anim(ui.ctx(), resp.id.with("on"), *on, T_SELECT);
    let hov = anim(ui.ctx(), resp.id, resp.hovered(), T_SELECT);
    let p = ui.painter();
    p.rect_filled(
        rect,
        CornerRadius::same(8),
        mix(Color32::TRANSPARENT, t.hover, hov),
    );
    let bx = Rect::from_center_size(
        pos2(rect.left() + 10.0 + 10.0, rect.center().y),
        vec2(20.0, 20.0),
    );
    p.rect_filled(bx, CornerRadius::same(6), mix(t.surface, t.accent, k));
    p.rect_stroke(
        bx,
        CornerRadius::same(6),
        Stroke::new(1.0_f32, mix(t.line, t.accent, k)),
        StrokeKind::Inside,
    );
    if k > 0.0 {
        p.text(
            bx.center(),
            Align2::CENTER_CENTER,
            ph::CHECK,
            icon_font(14.0),
            mix(t.surface, t.on_accent, k),
        );
    }
    p.text(
        pos2(bx.right() + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        medium(14.0),
        t.text,
    );
    tip::attach(ui.ctx(), t, &resp, &tip);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::ui::run_ui;

    #[test]
    fn row_is_32_tall_and_starts_unchanged() {
        let (h, ch) = run_ui(|ui, t| {
            let mut on = true;
            let r = check_row(ui, t, &mut on, "Türkçe", Tip::new("Türkçe", "sil".into()));
            (r.rect.height(), r.changed())
        });
        assert_eq!(h, 32.0);
        assert!(!ch);
    }
}
