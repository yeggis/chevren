//! Bottom-centre toast with an optional action button.

use eframe::egui::{
    self, Align2, Area, Color32, CornerRadius, Frame, Id, Margin, Order, Stroke, vec2,
};

use super::button::{Btn, BtnKind};
use super::tip::Tip;
use crate::gui::theme::Tokens;

/// Returns true when the action button was clicked. The caller owns the
/// lifetime (stop calling to dismiss).
pub fn toast(ctx: &egui::Context, t: &Tokens, text: &str, action: Option<(&str, Tip)>) -> bool {
    let mut clicked = false;
    Area::new(Id::new("chevren-toast"))
        .order(Order::Foreground)
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -24.0))
        .show(ctx, |ui| {
            Frame::new()
                .fill(t.raised)
                .stroke(Stroke::new(1.0_f32, t.line))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::symmetric(16, 10))
                .shadow(egui::Shadow {
                    offset: [0, 6],
                    blur: 20,
                    spread: 0,
                    color: Color32::from_black_alpha(80),
                })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(text)
                                .font(super::medium(14.0))
                                .color(t.text),
                        );
                        if let Some((label, tip)) = action {
                            clicked = Btn::new(label, tip)
                                .kind(BtnKind::Ghost)
                                .show(ui, t)
                                .clicked();
                        }
                    });
                });
        });
    clicked
}
