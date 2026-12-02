//! Thin progress bar (accent on a raised track).

use eframe::egui::{CornerRadius, Rect, Response, Sense, Ui, vec2};

use crate::gui::theme::Tokens;

pub fn progress_bar(ui: &mut Ui, t: &Tokens, frac: f32, height: f32) -> Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, height), Sense::hover());
    let r = CornerRadius::same((height / 2.0).ceil() as u8);
    let p = ui.painter();
    p.rect_filled(rect, r, t.line);
    let fw = rect.width() * frac.clamp(0.0, 1.0);
    if fw > 0.0 {
        p.rect_filled(
            Rect::from_min_size(rect.min, vec2(fw.max(height), height)),
            r,
            t.accent,
        );
    }
    resp
}
