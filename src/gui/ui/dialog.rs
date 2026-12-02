//! Modal dialog: dimmed backdrop, 440 wide, radius 18, Esc / backdrop = cancel.

use eframe::egui::{self, Color32, CornerRadius, Frame, Id, Margin, Modal, Stroke};

use super::semibold;
use crate::gui::theme::Tokens;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogResult {
    Confirm,
    Cancel,
}

pub const DIALOG_W: f32 = 440.0;

/// `body` draws the contents (including its own `Btn`s) and returns the
/// caller's decision; Esc or a backdrop click yields `Some(Cancel)`.
pub fn dialog(
    ctx: &egui::Context,
    t: &Tokens,
    id: Id,
    title: &str,
    body: impl FnOnce(&mut egui::Ui) -> Option<DialogResult>,
) -> Option<DialogResult> {
    let frame = Frame::new()
        .fill(t.raised)
        .stroke(Stroke::new(1.0_f32, t.line))
        .corner_radius(CornerRadius::same(18))
        .inner_margin(Margin::same(24));
    let resp = Modal::new(id)
        .backdrop_color(Color32::from_black_alpha(140))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(DIALOG_W);
            ui.label(
                egui::RichText::new(title)
                    .font(semibold(18.0))
                    .color(t.text),
            );
            ui.add_space(12.0);
            body(ui)
        });
    match resp.inner {
        Some(r) => Some(r),
        None if resp.should_close() => Some(DialogResult::Cancel),
        None => None,
    }
}
