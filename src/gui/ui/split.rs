//! A split primary button: the main action and a `⌄` that opens its options.

use eframe::egui::{self, Align2, Color32, CornerRadius, Rect, Response, Sense, Ui, pos2};
use egui_phosphor::regular as ph;

use super::tip::{self, Tip};
use super::{T_SELECT, anim, icon_font, medium, mix};
use crate::gui::theme::Tokens;

const RADIUS: u8 = 10;
/// Width of the `⌄` part.
pub const ARROW_W: f32 = 34.0;

pub struct SplitBtn {
    label: String,
    icon: &'static str,
    main_tip: Tip,
    arrow_tip: Tip,
    open: bool,
}

/// The two halves' responses.
pub struct SplitOut {
    pub main: Response,
    pub arrow: Response,
}

impl SplitBtn {
    /// Both halves need a tip: the main action's and the options'.
    pub fn new(label: &str, icon: &'static str, main_tip: Tip, arrow_tip: Tip) -> SplitBtn {
        SplitBtn {
            label: label.to_string(),
            icon,
            main_tip,
            arrow_tip,
            open: false,
        }
    }

    /// The options menu is open: the `⌄` part stays lit.
    pub fn open(mut self, open: bool) -> SplitBtn {
        self.open = open;
        self
    }

    /// Width for a button of `height` with this label.
    pub fn width(&self, ui: &Ui) -> f32 {
        let g = ui
            .painter()
            .layout_no_wrap(self.label.clone(), medium(14.0), Color32::WHITE);
        14.0 + 18.0 + 8.0 + g.size().x + 14.0 + 1.0 + ARROW_W
    }

    /// Draws the button at `rect`; `salt` keeps its ids apart.
    pub fn show_at(
        self,
        ui: &mut Ui,
        t: &Tokens,
        rect: Rect,
        salt: impl std::hash::Hash + Copy,
    ) -> SplitOut {
        let arrow_r = Rect::from_min_max(pos2(rect.right() - ARROW_W, rect.top()), rect.max);
        let main_r = Rect::from_min_max(rect.min, pos2(arrow_r.left() - 1.0, rect.bottom()));
        let main = ui.interact(main_r, ui.id().with(("split-main", salt)), Sense::click());
        let arrow = ui.interact(arrow_r, ui.id().with(("split-arrow", salt)), Sense::click());
        let hm = anim(ui.ctx(), main.id, main.hovered(), T_SELECT);
        let ha = anim(ui.ctx(), arrow.id, arrow.hovered() || self.open, T_SELECT);
        let lit = mix(t.accent, t.text, 0.12);
        let r = RADIUS;
        let left = CornerRadius {
            nw: r,
            sw: r,
            ne: 0,
            se: 0,
        };
        let right = CornerRadius {
            nw: 0,
            sw: 0,
            ne: r,
            se: r,
        };
        let p = ui.painter();
        p.rect_filled(main_r, left, mix(t.accent, lit, hm));
        p.rect_filled(arrow_r, right, mix(t.accent, lit, ha));
        // The seam between the halves.
        let seam = Rect::from_min_max(
            pos2(main_r.right(), rect.top()),
            pos2(arrow_r.left(), rect.bottom()),
        );
        p.rect_filled(seam, 0.0, mix(t.accent, Color32::BLACK, 0.25));
        p.text(
            pos2(main_r.left() + 14.0 + 9.0, main_r.center().y),
            Align2::CENTER_CENTER,
            self.icon,
            icon_font(18.0),
            t.on_accent,
        );
        p.text(
            pos2(main_r.left() + 14.0 + 26.0, main_r.center().y),
            Align2::LEFT_CENTER,
            &self.label,
            medium(14.0),
            t.on_accent,
        );
        p.text(
            arrow_r.center(),
            Align2::CENTER_CENTER,
            ph::CARET_DOWN,
            icon_font(16.0),
            t.on_accent,
        );
        tip::attach(ui.ctx(), t, &main, &self.main_tip);
        tip::attach(ui.ctx(), t, &arrow, &self.arrow_tip);
        SplitOut {
            main: main.on_hover_cursor(egui::CursorIcon::PointingHand),
            arrow: arrow.on_hover_cursor(egui::CursorIcon::PointingHand),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::ui::run_ui;
    use eframe::egui::vec2;

    #[test]
    fn split_halves_tile_the_button() {
        let (m, a) = run_ui(|ui, t| {
            let b = SplitBtn::new(
                "İzle",
                ph::PLAY,
                Tip::new("İzle", "aç".into()),
                Tip::new("Seçenekler", "daha fazlası".into()),
            );
            let w = b.width(ui);
            let rect = Rect::from_min_size(pos2(10.0, 10.0), vec2(w, 44.0));
            let o = b.show_at(ui, t, rect, "x");
            (o.main.rect, o.arrow.rect)
        });
        assert_eq!(a.width(), ARROW_W);
        assert_eq!(m.height(), 44.0);
        assert_eq!(m.right() + 1.0, a.left());
    }
}
