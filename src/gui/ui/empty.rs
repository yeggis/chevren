//! Empty / error state block and the little key caps used in hints.

use eframe::egui::{
    self, Align, Align2, CornerRadius, Layout, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};

use super::{icon_font, medium, semibold};
use crate::gui::theme::Tokens;

const CAP_PAD: egui::Vec2 = vec2(8.0, 4.0);

/// A key cap such as `Ctrl+V` (13/500 in a thin box).
pub fn key_cap(ui: &mut Ui, t: &Tokens, key: &str) {
    let g = ui
        .painter()
        .layout_no_wrap(key.to_string(), medium(13.0), t.text2);
    let (rect, _) = ui.allocate_exact_size(g.size() + CAP_PAD * 2.0, Sense::hover());
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(1.0_f32, t.line),
        StrokeKind::Inside,
    );
    ui.painter().galley(rect.min + CAP_PAD, g, t.text2);
}

/// A centred row of `[key] label` hints, 24 px apart.
pub fn key_hints(ui: &mut Ui, t: &Tokens, hints: &[(&str, &str)]) {
    let parts: Vec<_> = hints
        .iter()
        .map(|(k, l)| {
            let kg = ui
                .painter()
                .layout_no_wrap((*k).to_string(), medium(13.0), t.text2);
            let lg = ui
                .painter()
                .layout_no_wrap((*l).to_string(), medium(13.0), t.text3);
            (kg, lg)
        })
        .collect();
    let widths: Vec<f32> = parts
        .iter()
        .map(|(k, l)| k.size().x + CAP_PAD.x * 2.0 + 8.0 + l.size().x)
        .collect();
    let total = widths.iter().sum::<f32>() + 24.0 * (hints.len() as f32 - 1.0).max(0.0);
    let h = 28.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    let mut x = rect.center().x - total / 2.0;
    for ((kg, lg), w) in parts.into_iter().zip(widths) {
        let cap = egui::Rect::from_min_size(
            pos2(x, rect.center().y - (kg.size().y + CAP_PAD.y * 2.0) / 2.0),
            kg.size() + CAP_PAD * 2.0,
        );
        ui.painter().rect_stroke(
            cap,
            CornerRadius::same(6),
            Stroke::new(1.0_f32, t.line),
            StrokeKind::Inside,
        );
        ui.painter().galley(cap.min + CAP_PAD, kg, t.text2);
        let lx = cap.right() + 8.0;
        ui.painter()
            .galley(pos2(lx, rect.center().y - lg.size().y / 2.0), lg, t.text3);
        x += w + 24.0;
    }
}

/// Centred block: 56 px icon tile, title, body (max 420 wide), and whatever
/// `extra` adds below (hints, a button). `extra` runs in a centred column.
pub fn empty_state(
    ui: &mut Ui,
    t: &Tokens,
    icon: &str,
    title: &str,
    body: &str,
    extra: impl FnOnce(&mut Ui),
) {
    ui.with_layout(Layout::top_down(Align::Center), |ui| {
        let (tile, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
        ui.painter()
            .rect_filled(tile, CornerRadius::same(16), t.surface);
        ui.painter().text(
            tile.center(),
            Align2::CENTER_CENTER,
            icon,
            icon_font(24.0),
            t.text2,
        );
        ui.add_space(16.0);
        ui.label(
            egui::RichText::new(title)
                .font(semibold(18.0))
                .color(t.text),
        );
        ui.add_space(8.0);
        let w = ui.available_width().min(420.0);
        ui.allocate_ui(vec2(w, 0.0), |ui| {
            ui.set_width(w);
            ui.add(
                egui::Label::new(egui::RichText::new(body).color(t.text2)).halign(Align::Center),
            );
        });
        ui.add_space(16.0);
        extra(ui);
    });
}
