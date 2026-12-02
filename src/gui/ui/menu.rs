//! Popup menu: always on top of content (Foreground), fully opaque.

use eframe::egui::{
    self, Align2, Area, Color32, CornerRadius, Frame, Id, Key, Order, Rect, Sense, Shadow, Stroke,
    Ui, Vec2, pos2, vec2,
};

use super::tip::{self, Tip};
use super::{T_POPUP, T_SELECT, anim, icon_font, medium, mix};
use crate::gui::theme::Tokens;

pub const ITEM_H: f32 = 36.0;
const MIN_W: f32 = 220.0;
const GAP: f32 = 4.0;

/// Where a menu of `size` goes for `anchor`: right edges aligned, 4 px away,
/// above when `prefer_above` (flipped when it does not fit), kept on screen.
/// Smallest gap kept between a menu and the window's top and bottom edge.
const EDGE: f32 = 8.0;

pub fn menu_rect(anchor: Rect, size: Vec2, screen: Rect, prefer_above: bool) -> Rect {
    let above_top = anchor.top() - GAP - size.y;
    let below_top = anchor.bottom() + GAP;
    let fits_above = above_top >= screen.top() + EDGE;
    let fits_below = below_top + size.y <= screen.bottom() - EDGE;
    let top = if prefer_above {
        if fits_above || !fits_below {
            above_top
        } else {
            below_top
        }
    } else if fits_below || !fits_above {
        below_top
    } else {
        above_top
    };
    let top = top
        .min(screen.bottom() - EDGE - size.y)
        .max(screen.top() + EDGE);
    let left = (anchor.right() - size.x)
        .min(screen.right() - size.x)
        .max(screen.left());
    Rect::from_min_size(pos2(left, top), size)
}

pub struct Menu<'a> {
    ui: &'a mut Ui,
    t: &'a Tokens,
    chosen: bool,
    min_w: f32,
    /// The widest row asked for so far (next frame's inner width).
    need: f32,
}

impl<'a> Menu<'a> {
    /// Shows the menu at `anchor` and runs `build` to add items. Returns
    /// `true` while it should stay open; `false` after an item was chosen,
    /// Esc, or a click outside.
    pub fn open(
        ctx: &egui::Context,
        t: &Tokens,
        id: Id,
        anchor: Rect,
        prefer_above: bool,
        build: impl FnOnce(&mut Menu),
    ) -> bool {
        Menu::open_w(ctx, t, id, anchor, prefer_above, MIN_W, build)
    }

    /// As [`Menu::open`], at least `min_w` wide (inner width, without the frame).
    pub fn open_w(
        ctx: &egui::Context,
        t: &Tokens,
        id: Id,
        anchor: Rect,
        prefer_above: bool,
        min_w: f32,
        build: impl FnOnce(&mut Menu),
    ) -> bool {
        let size_key = id.with("size");
        let width_key = id.with("width");
        let width: f32 = ctx
            .data(|d| d.get_temp(width_key))
            .unwrap_or(min_w)
            .max(min_w);
        let mut need = min_w;
        let size: Vec2 = ctx
            .data(|d| d.get_temp(size_key))
            .unwrap_or(vec2(MIN_W, 120.0));
        let r = menu_rect(anchor, size, ctx.screen_rect(), prefer_above);
        let appear = anim(ctx, id.with("appear"), true, T_POPUP);
        let slide = (1.0 - appear) * 4.0 * if prefer_above { 1.0 } else { -1.0 };
        let mut chosen = false;
        let area = Area::new(id)
            .order(Order::Foreground)
            .fixed_pos(r.min + vec2(0.0, slide))
            .show(ctx, |ui| {
                Frame::new()
                    .fill(t.raised)
                    .stroke(Stroke::new(1.0_f32, t.line))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(egui::Margin::same(6))
                    .shadow(Shadow {
                        offset: [0, 6],
                        blur: 20,
                        spread: 0,
                        color: Color32::from_black_alpha(80),
                    })
                    .show(ui, |ui| {
                        // The rows' widest label of the last frame decides the
                        // width (a menu must not grow into the screen).
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                        let mut m = Menu {
                            ui,
                            t,
                            chosen: false,
                            min_w,
                            need: min_w,
                        };
                        build(&mut m);
                        chosen = m.chosen;
                        need = m.need;
                    });
            });
        ctx.data_mut(|d| {
            d.insert_temp(size_key, area.response.rect.size());
            d.insert_temp(width_key, need);
        });
        if appear < 1.0 {
            ctx.request_repaint();
        }
        let outside = ctx.input(|i| i.pointer.any_pressed())
            && ctx
                .pointer_interact_pos()
                .is_some_and(|p| !area.response.rect.contains(p) && !anchor.contains(p));
        let esc = ctx.input(|i| i.key_pressed(Key::Escape));
        !(chosen || outside || esc)
    }

    /// One 36 px row. Returns true when clicked.
    pub fn item(
        &mut self,
        icon: Option<&'static str>,
        label: &str,
        tip: Tip,
        shortcut: Option<&str>,
    ) -> bool {
        self.item_with(icon, label, tip, shortcut, false)
    }

    /// A row in the danger colour (delete).
    pub fn item_danger(&mut self, icon: Option<&'static str>, label: &str, tip: Tip) -> bool {
        self.item_with(icon, label, tip, None, true)
    }

    /// Free-form content (a field, a picker) inside the menu. Choosing
    /// something in it should end with [`Menu::close`].
    pub fn custom<R>(&mut self, f: impl FnOnce(&mut Ui, &Tokens) -> R) -> R {
        f(self.ui, self.t)
    }

    /// Closes the menu after this frame (an action in custom content ran).
    pub fn close(&mut self) {
        self.chosen = true;
    }

    fn item_with(
        &mut self,
        icon: Option<&'static str>,
        label: &str,
        tip: Tip,
        shortcut: Option<&str>,
        danger: bool,
    ) -> bool {
        let t = self.t;
        let colour = if danger { t.danger } else { t.text };
        let label_g = self
            .ui
            .painter()
            .layout_no_wrap(label.to_string(), medium(14.0), colour);
        let short_g = shortcut.map(|s| {
            self.ui
                .painter()
                .layout_no_wrap(s.to_string(), medium(13.0), t.text3)
        });
        let lead = 10.0 + if icon.is_some() { 28.0 } else { 0.0 };
        let need =
            lead + label_g.size().x + short_g.as_ref().map_or(0.0, |g| 24.0 + g.size().x) + 10.0;
        self.need = self.need.max(need);
        let w = self.ui.available_width().max(self.min_w);
        let (rect, resp) = self.ui.allocate_exact_size(vec2(w, ITEM_H), Sense::click());
        let hov = anim(self.ui.ctx(), resp.id, resp.hovered(), T_SELECT);
        let p = self.ui.painter();
        p.rect_filled(
            rect,
            CornerRadius::same(8),
            mix(Color32::TRANSPARENT, t.hover, hov),
        );
        let mut x = rect.left() + 10.0;
        if let Some(ic) = icon {
            p.text(
                pos2(x + 9.0, rect.center().y),
                Align2::CENTER_CENTER,
                ic,
                icon_font(18.0),
                if danger { t.danger } else { t.text2 },
            );
            x += 28.0;
        }
        p.galley(
            pos2(x, rect.center().y - label_g.size().y / 2.0),
            label_g,
            colour,
        );
        if let Some(g) = short_g {
            p.galley(
                pos2(
                    rect.right() - 10.0 - g.size().x,
                    rect.center().y - g.size().y / 2.0,
                ),
                g,
                t.text3,
            );
        }
        tip::attach(self.ui.ctx(), t, &resp, &tip);
        if resp.clicked() {
            self.chosen = true;
        }
        resp.clicked()
    }

    pub fn separator(&mut self) {
        let w = self.ui.available_width().max(self.min_w);
        let (rect, _) = self.ui.allocate_exact_size(vec2(w, 9.0), Sense::hover());
        self.ui.painter().hline(
            rect.x_range(),
            rect.center().y,
            Stroke::new(1.0_f32, self.t.line),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_opens_above_when_asked_and_stays_on_screen() {
        let screen = Rect::from_min_size(pos2(0., 0.), vec2(1100., 760.));
        let anchor = Rect::from_min_size(pos2(762., 490.), vec2(32., 32.));
        let r = menu_rect(anchor, vec2(300., 440.), screen, true);
        assert_eq!(r.right(), 794.);
        assert_eq!(r.bottom(), 486.);
        let low = Rect::from_min_size(pos2(10., 700.), vec2(32., 32.));
        assert!(screen.contains_rect(menu_rect(low, vec2(300., 440.), screen, false)));
    }

    #[test]
    fn menu_width_follows_its_widest_row_and_stays_put() {
        let ctx = egui::Context::default();
        let t = Tokens::dark();
        crate::gui::theme::install(&ctx, &t, true);
        let id = Id::new("width-test");
        let anchor = Rect::from_min_size(pos2(900., 300.), vec2(32., 32.));
        let mut widths = Vec::new();
        for _ in 0..8 {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(1100., 760.))),
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                Menu::open(ctx, &t, id, anchor, true, |m| {
                    m.item(None, "Kısa", Tip::new("a", "b".into()), None);
                    m.item(
                        Some("x"),
                        "Konuşma tanımayla yeniden yaz",
                        Tip::new("a", "b".into()),
                        None,
                    );
                });
            });
            let size: Vec2 = ctx.data(|d| d.get_temp(id.with("size"))).unwrap();
            widths.push(size.x);
        }
        let last = *widths.last().unwrap();
        assert_eq!(widths[widths.len() - 2], last, "{widths:?}");
        assert!((220.0..330.0).contains(&last), "{widths:?}");
    }

    #[test]
    fn menu_clamps_to_right_edge_and_flips_below_when_no_room_above() {
        let screen = Rect::from_min_size(pos2(0., 0.), vec2(1100., 760.));
        let anchor = Rect::from_min_size(pos2(1090., 20.), vec2(32., 32.));
        let r = menu_rect(anchor, vec2(300., 200.), screen, true);
        assert!(screen.contains_rect(r));
        assert_eq!(r.top(), 56.0);
    }
}
