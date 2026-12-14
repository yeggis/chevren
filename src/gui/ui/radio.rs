//! A 20 px radio dot. The row around it decides what a click means.

use eframe::egui::{Rect, Response, Sense, Stroke, Ui, pos2, vec2};

use super::tip::{self, Tip};
use super::{T_SELECT, anim, mix};
use crate::gui::theme::Tokens;

pub const RADIO_SIZE: f32 = 20.0;

/// Selected: accent ring with a filled centre. A disabled one is dimmed and
/// does not react; its tip says why.
pub fn radio(ui: &mut Ui, t: &Tokens, selected: bool, enabled: bool, tip: Tip) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(RADIO_SIZE, RADIO_SIZE), sense);
    let k = anim(ui.ctx(), resp.id.with("on"), selected, T_SELECT);
    let hov = anim(ui.ctx(), resp.id, resp.hovered() && enabled, T_SELECT);
    let ring = mix(mix(t.text3, t.text2, hov), t.accent, k);
    let ring = if enabled {
        ring
    } else {
        mix(ring, t.line, 0.5)
    };
    let c = Rect::from_center_size(rect.center(), rect.size()).center();
    let p = ui.painter();
    p.circle_stroke(c, 9.0, Stroke::new(1.5_f32, ring));
    if k > 0.0 {
        p.circle_filled(pos2(c.x, c.y), 5.0 * k, t.accent);
    }
    tip::attach(ui.ctx(), t, &resp, &tip);
    if enabled {
        resp.on_hover_cursor(eframe::egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::ui::run_ui;

    #[test]
    fn dot_is_20_square() {
        let size = run_ui(|ui, t| {
            let r = radio(ui, t, true, true, Tip::new("Seç", "bunu seçer".into()));
            r.rect.size()
        });
        assert_eq!(size, vec2(20.0, 20.0));
    }
}
