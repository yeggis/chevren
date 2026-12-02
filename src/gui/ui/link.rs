//! A text that is a link: grey until hovered, never wider than asked.

use eframe::egui::{self, Response, Sense, Ui, text::LayoutJob, vec2};

use super::medium;
use super::tip::{self, Tip};
use crate::gui::theme::Tokens;

/// `text` cut with an ellipsis at `max_w`; clickable, with a pointing hand.
pub fn link_text(ui: &mut Ui, t: &Tokens, text: &str, max_w: f32, tip: Tip) -> Response {
    let mut job = LayoutJob::simple_singleline(text.to_string(), medium(13.0), t.text2);
    job.wrap = egui::text::TextWrapping {
        max_width: max_w.max(0.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let galley = ui.fonts(|f| f.layout_job(job));
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x, 20.0), Sense::click());
    let color = if resp.hovered() { t.text } else { t.text2 };
    let pos = egui::pos2(rect.left(), rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(pos, galley, color);
    if resp.hovered() {
        ui.painter().hline(
            rect.x_range(),
            rect.bottom() - 3.0,
            egui::Stroke::new(1.0_f32, color),
        );
    }
    tip::attach(ui.ctx(), t, &resp, &tip);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}
