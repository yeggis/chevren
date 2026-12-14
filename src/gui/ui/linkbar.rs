//! The library's link bar: one framed bar with a link icon, the text field,
//! an optional key-cap hint and the split primary button on its right.

use eframe::egui::{
    self, CornerRadius, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2,
};
use egui_phosphor::regular as ph;

use super::empty::key_cap;
use super::field::field_edit;
use super::split::SplitBtn;
use super::tip::{self, Tip};
use super::{icon_font, medium};
use crate::gui::theme::Tokens;

/// Height of the bar.
pub const BAR_H: f32 = 56.0;
const INSET: f32 = 6.0;
const RADIUS: u8 = 14;

pub struct LinkBar<'a> {
    pub value: &'a mut String,
    pub hint: &'a str,
    pub edit_tip: Tip,
    /// A key cap shown while the field is empty ("Ctrl+V").
    pub cap: Option<&'a str>,
    pub split: SplitBtn,
}

pub struct LinkBarOut {
    pub edit: Response,
    pub main: Response,
    pub arrow: Response,
    /// The bar's rectangle.
    pub rect: Rect,
}

impl LinkBar<'_> {
    pub fn show(self, ui: &mut Ui, t: &Tokens) -> LinkBarOut {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), BAR_H), Sense::hover());
        let frame = ui.painter().add(Shape::Noop);
        let btn_h = BAR_H - INSET * 2.0;
        let btn_w = self.split.width(ui);
        let btn = Rect::from_min_size(
            pos2(rect.right() - INSET - btn_w, rect.top() + INSET),
            vec2(btn_w, btn_h),
        );
        let mut right = btn.left() - 8.0;
        let cap_text = self.cap.filter(|_| self.value.is_empty());
        if let Some(cap) = cap_text {
            let g = ui
                .painter()
                .layout_no_wrap(cap.to_string(), medium(13.0), t.text2);
            let size = g.size() + vec2(16.0, 8.0);
            let at =
                Rect::from_min_size(pos2(right - size.x, rect.center().y - size.y / 2.0), size);
            ui.scope_builder(UiBuilder::new().max_rect(at), |ui| key_cap(ui, t, cap));
            right = at.left() - 8.0;
        }
        ui.painter().text(
            pos2(rect.left() + 16.0 + 9.0, rect.center().y),
            egui::Align2::CENTER_CENTER,
            ph::LINK,
            icon_font(18.0),
            t.text2,
        );
        let inner = Rect::from_min_max(
            pos2(rect.left() + 16.0 + 18.0 + 10.0, rect.top()),
            pos2(right.max(rect.left() + 60.0), rect.bottom()),
        );
        let edit = field_edit(ui, t, self.value, self.hint, inner, false);
        tip::attach(ui.ctx(), t, &edit, &self.edit_tip);
        let stroke = if edit.has_focus() { t.accent } else { t.line };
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
        let out = self.split.show_at(ui, t, btn, "link-bar");
        LinkBarOut {
            edit,
            main: out.main,
            arrow: out.arrow,
            rect,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::ui::run_ui;

    #[test]
    fn bar_is_56_tall_and_keeps_the_button_inside() {
        let (bar, btn) = run_ui(|ui, t| {
            let mut s = String::new();
            let o = LinkBar {
                value: &mut s,
                hint: "bağlantı",
                edit_tip: Tip::new("Bağlantı", "yapıştır".into()),
                cap: Some("Ctrl+V"),
                split: SplitBtn::new(
                    "İzle",
                    ph::PLAY,
                    Tip::new("İzle", "aç".into()),
                    Tip::new("Seçenekler", "daha fazla".into()),
                ),
            }
            .show(ui, t);
            (o.rect, o.main.rect.union(o.arrow.rect))
        });
        assert_eq!(bar.height(), 56.0);
        assert!(bar.contains_rect(btn));
        assert_eq!(btn.height(), 44.0);
    }
}
