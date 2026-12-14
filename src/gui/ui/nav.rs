//! Sidebar controls: a navigation row (icon + label + optional count) that
//! becomes an icon with a dot on the 64 px rail, and the quota summary.

use eframe::egui::{
    self, Align2, CornerRadius, Pos2, Response, Sense, Shape, Stroke, Ui, pos2, vec2,
};

use super::tip::{self, Tip};
use super::{T_SELECT, anim, icon_font, medium, mix, progress_bar};
use crate::gui::theme::Tokens;

pub const NAV_H: f32 = 40.0;
const RADIUS: u8 = 10;

pub struct NavItem {
    icon: &'static str,
    label: String,
    tip: Tip,
    selected: bool,
    badge: usize,
    compact: bool,
}

impl NavItem {
    pub fn new(icon: &'static str, label: &str, tip: Tip) -> NavItem {
        NavItem {
            icon,
            label: label.to_string(),
            tip,
            selected: false,
            badge: 0,
            compact: false,
        }
    }
    pub fn selected(mut self, on: bool) -> NavItem {
        self.selected = on;
        self
    }
    /// A count shown as a pill (a dot on the rail); 0 shows nothing.
    pub fn badge(mut self, n: usize) -> NavItem {
        self.badge = n;
        self
    }
    /// Icon only (the 64 px rail).
    pub fn compact(mut self, on: bool) -> NavItem {
        self.compact = on;
        self
    }

    pub fn show(self, ui: &mut Ui, t: &Tokens) -> Response {
        let w = if self.compact {
            NAV_H
        } else {
            ui.available_width()
        };
        let (rect, resp) = ui.allocate_exact_size(vec2(w, NAV_H), Sense::click());
        let hov = anim(ui.ctx(), resp.id, resp.hovered(), T_SELECT);
        let base = if self.selected {
            t.accent_c
        } else {
            egui::Color32::TRANSPARENT
        };
        let fg = if self.selected { t.accent } else { t.text2 };
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(RADIUS), mix(base, t.hover, hov));
        if self.compact {
            p.text(
                rect.center(),
                Align2::CENTER_CENTER,
                self.icon,
                icon_font(20.0),
                fg,
            );
            if self.badge > 0 {
                p.circle_filled(pos2(rect.right() - 8.0, rect.top() + 8.0), 4.0, t.accent);
            }
        } else {
            p.text(
                pos2(rect.left() + 12.0 + 9.0, rect.center().y),
                Align2::CENTER_CENTER,
                self.icon,
                icon_font(18.0),
                fg,
            );
            p.text(
                pos2(rect.left() + 44.0, rect.center().y),
                Align2::LEFT_CENTER,
                &self.label,
                medium(14.0),
                if self.selected { t.accent } else { t.text },
            );
            if self.badge > 0 {
                let g = p.layout_no_wrap(self.badge.to_string(), medium(13.0), t.text);
                let pill = egui::Rect::from_center_size(
                    pos2(rect.right() - 20.0, rect.center().y),
                    vec2((g.size().x + 14.0).max(24.0), 24.0),
                );
                p.rect_filled(pill, CornerRadius::same(12), t.raised);
                p.galley(pill.center() - g.size() / 2.0, g, t.text);
            }
        }
        tip::attach(ui.ctx(), t, &resp, &self.tip);
        resp
    }
}

/// A text-only row of a vertical list (the settings categories): 40 px, the
/// selected one tinted with the accent.
pub fn list_nav_item(ui: &mut Ui, t: &Tokens, label: &str, selected: bool, tip: Tip) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), NAV_H), Sense::click());
    let hov = anim(ui.ctx(), resp.id, resp.hovered(), T_SELECT);
    let sel = anim(ui.ctx(), resp.id.with("sel"), selected, T_SELECT);
    let base = mix(egui::Color32::TRANSPARENT, t.raised, sel);
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(RADIUS), mix(base, t.hover, hov));
    p.text(
        pos2(rect.left() + 12.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        medium(14.0),
        mix(t.text2, t.text, sel),
    );
    tip::attach(ui.ctx(), t, &resp, &tip);
    resp
}

/// Footer card of the wide sidebar: model, thin bar, one line of numbers.
/// `frac` is the share left (`None`: no bar).
pub fn quota_card(
    ui: &mut Ui,
    t: &Tokens,
    model: &str,
    line: &str,
    frac: Option<f32>,
    tip_: &Tip,
) -> Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 78.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(RADIUS + 2), t.raised);
    let inner = rect.shrink2(vec2(12.0, 12.0));
    let clip = ui.painter().with_clip_rect(inner);
    clip.text(
        inner.left_top(),
        Align2::LEFT_TOP,
        model,
        medium(13.0),
        t.text,
    );
    let bar = egui::Rect::from_min_size(
        pos2(inner.left(), inner.top() + 26.0),
        vec2(inner.width(), 4.0),
    );
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(bar));
    progress_bar(&mut child, t, frac.unwrap_or(0.0), 4.0);
    clip.text(
        pos2(inner.left(), inner.bottom()),
        Align2::LEFT_BOTTOM,
        line,
        egui::FontId::new(
            13.0,
            egui::FontFamily::Name(crate::gui::text::FAMILY_REGULAR.into()),
        ),
        t.text2,
    );
    tip::attach(ui.ctx(), t, &resp, tip_);
    resp
}

/// The rail's 32 px quota ring.
pub fn quota_ring(ui: &mut Ui, t: &Tokens, frac: Option<f32>, tip_: &Tip) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(NAV_H, NAV_H), Sense::hover());
    let c = rect.center();
    let r = 13.0;
    let p = ui.painter();
    p.circle_stroke(c, r, Stroke::new(3.0_f32, t.line));
    if let Some(f) = frac.map(|f| f.clamp(0.0, 1.0)).filter(|f| *f > 0.0) {
        let n = ((f * 48.0).ceil() as usize).max(2);
        let pts: Vec<Pos2> = (0..=n)
            .map(|i| {
                let a =
                    -std::f32::consts::FRAC_PI_2 + f * std::f32::consts::TAU * i as f32 / n as f32;
                pos2(c.x + r * a.cos(), c.y + r * a.sin())
            })
            .collect();
        p.add(Shape::line(pts, Stroke::new(3.0_f32, t.accent)));
    }
    tip::attach(ui.ctx(), t, &resp, tip_);
    resp
}
