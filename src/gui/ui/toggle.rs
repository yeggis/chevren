//! On/off switch.

use eframe::egui::{CornerRadius, Response, Sense, Ui, pos2, vec2};

use super::tip::{self, Tip};
use super::{T_SELECT, anim, mix};
use crate::gui::theme::Tokens;

pub fn toggle(ui: &mut Ui, t: &Tokens, on: &mut bool, tip: Tip) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(40.0, 24.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let k = anim(ui.ctx(), resp.id, *on, T_SELECT);
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(12), mix(t.line, t.accent, k));
    let x = rect.left() + 12.0 + k * 16.0;
    p.circle_filled(pos2(x, rect.center().y), 9.0, mix(t.text2, t.on_accent, k));
    tip::attach(ui.ctx(), t, &resp, &tip);
    resp
}
