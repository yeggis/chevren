//! Segmented control (one of N).

use eframe::egui::{self, Align2, CornerRadius, Response, Sense, Ui, vec2};

use super::tip::{self, Tip};
use super::{T_SELECT, anim, medium, mix};
use crate::gui::theme::Tokens;

const H: f32 = 36.0;

/// Returns the response of the whole control; `changed()` is set when the
/// selection moved.
pub fn segmented(ui: &mut Ui, t: &Tokens, items: &[(&str, Tip)], selected: &mut usize) -> Response {
    let font = medium(14.0);
    let galleys: Vec<_> = items
        .iter()
        .map(|(l, _)| {
            ui.painter()
                .layout_no_wrap((*l).to_string(), font.clone(), t.text)
        })
        .collect();
    let widths: Vec<f32> = galleys.iter().map(|g| g.size().x + 28.0).collect();
    let total = widths.iter().sum::<f32>() + 6.0;
    let (outer, mut resp) = ui.allocate_exact_size(vec2(total, H), Sense::hover());
    ui.painter()
        .rect_filled(outer, CornerRadius::same(12), t.raised);
    let mut x = outer.left() + 3.0;
    let mut changed = false;
    for (i, ((_, tip), g)) in items.iter().zip(&galleys).enumerate() {
        let r =
            egui::Rect::from_min_size(egui::pos2(x, outer.top() + 3.0), vec2(widths[i], H - 6.0));
        x += widths[i];
        let seg = ui.interact(r, resp.id.with(i), Sense::click());
        let on = *selected == i;
        let sel = anim(ui.ctx(), seg.id.with("sel"), on, T_SELECT);
        let hov = anim(ui.ctx(), seg.id, seg.hovered(), T_SELECT);
        let fill = mix(mix(t.raised, t.hover, hov), t.surface, sel);
        let fg = mix(t.text2, t.text, sel);
        let p = ui.painter();
        p.rect_filled(r, CornerRadius::same(9), fill);
        p.text(
            r.center(),
            Align2::CENTER_CENTER,
            g.text(),
            font.clone(),
            fg,
        );
        tip::attach(ui.ctx(), t, &seg, tip);
        if seg.clicked() && !on {
            *selected = i;
            changed = true;
        }
    }
    if changed {
        resp.mark_changed();
    }
    resp
}
