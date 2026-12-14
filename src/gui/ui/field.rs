//! Single-line text fields: a framed `TextEdit` with an optional leading icon.

use eframe::egui::{
    self, Align, CornerRadius, Margin, Response, Shape, Stroke, StrokeKind, TextEdit, Ui, Vec2,
    pos2, vec2,
};
use egui_phosphor::regular as ph;

use super::tip::{self, Tip};
use super::{icon_font, medium};
use crate::gui::text;
use crate::gui::theme::Tokens;

const RADIUS: u8 = 10;
const ICON_W: f32 = 18.0;

/// A framed one-line field `size` big. The response is the text edit's:
/// `changed()`, `lost_focus()`, `request_focus()` work as usual.
pub fn field(
    ui: &mut Ui,
    t: &Tokens,
    value: &mut String,
    hint: &str,
    icon: Option<&'static str>,
    size: Vec2,
    tip: Tip,
) -> Response {
    field_inner(ui, t, value, hint, icon, size, tip, false)
}

/// Like [`field`], but the typed text is hidden (an API key).
pub fn secret_field(
    ui: &mut Ui,
    t: &Tokens,
    value: &mut String,
    hint: &str,
    size: Vec2,
    tip: Tip,
) -> Response {
    field_inner(ui, t, value, hint, None, size, tip, true)
}

#[allow(clippy::too_many_arguments)]
fn field_inner(
    ui: &mut Ui,
    t: &Tokens,
    value: &mut String,
    hint: &str,
    icon: Option<&'static str>,
    size: Vec2,
    tip: Tip,
    secret: bool,
) -> Response {
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let frame = ui.painter().add(Shape::Noop);
    let lead = if icon.is_some() {
        12.0 + ICON_W + 8.0
    } else {
        12.0
    };
    if let Some(ic) = icon {
        ui.painter().text(
            pos2(rect.left() + 12.0 + ICON_W / 2.0, rect.center().y),
            egui::Align2::CENTER_CENTER,
            ic,
            icon_font(ICON_W),
            t.text2,
        );
    }
    let inner = egui::Rect::from_min_max(
        pos2(rect.left() + lead, rect.top()),
        pos2(rect.right() - 12.0, rect.bottom()),
    );
    let resp = field_edit(ui, t, value, hint, inner, secret);
    let stroke = if resp.has_focus() { t.accent } else { t.line };
    ui.painter().set(
        frame,
        Shape::Vec(vec![
            Shape::rect_filled(rect, CornerRadius::same(RADIUS), t.surface),
            Shape::rect_stroke(
                rect,
                CornerRadius::same(RADIUS),
                Stroke::new(1.0_f32, stroke),
                StrokeKind::Inside,
            ),
        ]),
    );
    tip::attach(ui.ctx(), t, &resp, &tip);
    resp
}

/// The bare text edit (14/400, no frame) filling `inner`; the caller paints
/// the frame around it.
pub(super) fn field_edit(
    ui: &mut Ui,
    t: &Tokens,
    value: &mut String,
    hint: &str,
    inner: egui::Rect,
    secret: bool,
) -> Response {
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        ui.add_sized(
            inner.size(),
            TextEdit::singleline(value)
                .password(secret)
                .hint_text(egui::RichText::new(hint).font(medium(14.0)).color(t.text3))
                .font(egui::FontId::new(
                    14.0,
                    egui::FontFamily::Name(text::FAMILY_REGULAR.into()),
                ))
                .text_color(t.text)
                .frame(false)
                .margin(Margin::ZERO)
                .vertical_align(Align::Center),
        )
    })
    .inner
}

/// The library's search field (magnifier, "Başlıkta ara", 40 px tall).
pub fn search_field(ui: &mut Ui, t: &Tokens, value: &mut String, width: f32) -> Response {
    field(
        ui,
        t,
        value,
        text::tx().search_hint,
        Some(ph::MAGNIFYING_GLASS),
        vec2(width, 40.0),
        Tip::new(
            text::tx().search_tip_name,
            text::tx().search_tip.to_string(),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::ui::run_ui;

    #[test]
    fn search_field_is_40_tall_and_takes_the_width_asked() {
        let r = run_ui(|ui, t| {
            let mut s = String::new();
            search_field(ui, t, &mut s, 240.0).rect
        });
        assert!(r.height() <= 40.0 && r.width() <= 240.0);
    }
}
