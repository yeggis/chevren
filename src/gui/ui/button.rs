//! Buttons. The tooltip is a constructor argument: no button without a tip.

use eframe::egui::{self, Align2, CornerRadius, Response, Sense, Stroke, StrokeKind, Ui, vec2};

use super::tip::{self, Tip};
use super::{T_SELECT, anim, icon_font, medium, mix};
use crate::gui::theme::Tokens;

pub const BTN_H: f32 = 36.0;
/// A card status row's icon button.
pub const SMALL_ICON_BTN: f32 = 28.0;
const RADIUS: u8 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BtnKind {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

fn colours(
    t: &Tokens,
    kind: BtnKind,
    enabled: bool,
) -> (
    egui::Color32,
    egui::Color32,
    egui::Color32,
    Option<egui::Color32>,
) {
    // (fill, hover fill, text, stroke)
    if !enabled {
        // A disabled danger button still reads as a (dimmed) danger button.
        if kind == BtnKind::Danger {
            let fg = mix(t.danger, t.text3, 0.4);
            return (
                t.danger_c,
                t.danger_c,
                fg,
                Some(mix(t.danger_c, t.danger, 0.35)),
            );
        }
        return (t.raised, t.raised, t.text3, None);
    }
    match kind {
        BtnKind::Primary => (t.accent, mix(t.accent, t.text, 0.12), t.on_accent, None),
        BtnKind::Secondary => (t.raised, t.hover, t.text, Some(t.line)),
        BtnKind::Ghost => (egui::Color32::TRANSPARENT, t.hover, t.text2, None),
        BtnKind::Danger => (t.danger, mix(t.danger, t.text, 0.12), t.on_accent, None),
    }
}

pub struct Btn {
    label: String,
    tip: Tip,
    icon: Option<&'static str>,
    /// The icon follows the label (a `⌄` that opens a menu).
    icon_after: bool,
    kind: BtnKind,
    enabled: bool,
    height: f32,
}

impl Btn {
    pub fn new(label: &str, tip: Tip) -> Btn {
        Btn {
            label: label.to_string(),
            tip,
            icon: None,
            icon_after: false,
            kind: BtnKind::Secondary,
            enabled: true,
            height: BTN_H,
        }
    }
    pub fn icon(mut self, icon: &'static str) -> Btn {
        self.icon = Some(icon);
        self
    }
    /// An icon after the label (a `⌄` that opens a menu).
    pub fn icon_after(mut self, icon: &'static str) -> Btn {
        self.icon = Some(icon);
        self.icon_after = true;
        self
    }
    pub fn kind(mut self, kind: BtnKind) -> Btn {
        self.kind = kind;
        self
    }
    pub fn enabled(mut self, enabled: bool) -> Btn {
        self.enabled = enabled;
        self
    }
    /// Primary buttons are 40-44 px tall (spec §5.2).
    pub fn height(mut self, h: f32) -> Btn {
        self.height = h;
        self
    }

    /// Width a button with this label takes (for rows that right-align it).
    pub fn width_of(ui: &Ui, label: &str, with_icon: bool) -> f32 {
        let g = ui
            .painter()
            .layout_no_wrap(label.to_string(), medium(14.0), egui::Color32::WHITE);
        g.size().x + if with_icon { 18.0 + 8.0 } else { 0.0 } + 28.0
    }

    pub fn show(self, ui: &mut Ui, t: &Tokens) -> Response {
        let font = medium(14.0);
        let (_, _, fg0, _) = colours(t, self.kind, self.enabled);
        let galley = ui.painter().layout_no_wrap(self.label.clone(), font, fg0);
        let icon_w = if self.icon.is_some() { 18.0 + 8.0 } else { 0.0 };
        let size = vec2(galley.size().x + icon_w + 28.0, self.height);
        let sense = if self.enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let (rect, resp) = ui.allocate_exact_size(size, sense);
        let hov = anim(ui.ctx(), resp.id, resp.hovered() && self.enabled, T_SELECT);
        let (fill, hover, fg, stroke) = colours(t, self.kind, self.enabled);
        let p = ui.painter();
        let r = CornerRadius::same(RADIUS);
        p.rect_filled(rect, r, mix(fill, hover, hov));
        if let Some(s) = stroke {
            p.rect_stroke(rect, r, Stroke::new(1.0_f32, s), StrokeKind::Inside);
        }
        let mut x = rect.left() + 14.0;
        let icon_at = |x: f32| egui::pos2(x + 9.0, rect.center().y);
        if let Some(ic) = self.icon.filter(|_| !self.icon_after) {
            p.text(icon_at(x), Align2::CENTER_CENTER, ic, icon_font(18.0), fg);
            x += icon_w;
        }
        let label_w = galley.size().x;
        p.galley(
            egui::pos2(x, rect.center().y - galley.size().y / 2.0),
            galley,
            fg,
        );
        if let Some(ic) = self.icon.filter(|_| self.icon_after) {
            p.text(
                icon_at(x + label_w + 8.0),
                Align2::CENTER_CENTER,
                ic,
                icon_font(18.0),
                fg,
            );
        }
        tip::attach(ui.ctx(), t, &resp, &self.tip);
        resp
    }
}

pub struct IconBtn {
    icon: &'static str,
    tip: Tip,
    enabled: bool,
    selected: bool,
    size: f32,
    glyph: f32,
}

impl IconBtn {
    pub fn new(icon: &'static str, tip: Tip) -> IconBtn {
        IconBtn {
            icon,
            tip,
            enabled: true,
            selected: false,
            size: BTN_H,
            glyph: 18.0,
        }
    }
    /// The 28 px variant for a card's status row.
    pub fn small(mut self) -> IconBtn {
        self.size = SMALL_ICON_BTN;
        self.glyph = 16.0;
        self
    }
    pub fn enabled(mut self, enabled: bool) -> IconBtn {
        self.enabled = enabled;
        self
    }
    pub fn selected(mut self, selected: bool) -> IconBtn {
        self.selected = selected;
        self
    }

    fn sense(&self) -> Sense {
        if self.enabled {
            Sense::click()
        } else {
            Sense::hover()
        }
    }

    pub fn show(self, ui: &mut Ui, t: &Tokens) -> Response {
        let (rect, resp) = ui.allocate_exact_size(vec2(self.size, self.size), self.sense());
        self.paint(ui, t, rect, resp)
    }

    /// Placed at `rect` (for rows laid out by hand); `salt` keeps its id apart.
    pub fn show_at(
        self,
        ui: &mut Ui,
        t: &Tokens,
        rect: egui::Rect,
        salt: impl std::hash::Hash,
    ) -> Response {
        let resp = ui.interact(rect, ui.id().with(("icon-btn", salt)), self.sense());
        self.paint(ui, t, rect, resp)
    }

    fn paint(self, ui: &mut Ui, t: &Tokens, rect: egui::Rect, resp: Response) -> Response {
        let hov = anim(ui.ctx(), resp.id, resp.hovered() && self.enabled, T_SELECT);
        let base = if self.selected {
            t.accent_c
        } else {
            egui::Color32::TRANSPARENT
        };
        let fg = if !self.enabled {
            t.text3
        } else if self.selected {
            t.accent
        } else {
            t.text2
        };
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(RADIUS), mix(base, t.hover, hov));
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            self.icon,
            icon_font(self.glyph),
            fg,
        );
        tip::attach(ui.ctx(), t, &resp, &self.tip);
        resp
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::ui::run_ui;

    #[test]
    fn button_is_36_and_icon_button_is_square_36() {
        let (b, i) = run_ui(|ui, t| {
            let b = Btn::new("Tamam", Tip::new("Tamam", "onayla".into())).show(ui, t);
            let i = IconBtn::new("x", Tip::new("Kapat", "kapat".into())).show(ui, t);
            (b.rect, i.rect)
        });
        assert_eq!(b.height(), 36.0);
        assert_eq!((i.width(), i.height()), (36.0, 36.0));
    }
}
