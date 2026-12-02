//! Mandatory tooltips (spec §5.4): drawn below the control, flipped above if
//! they would leave the screen, light surface with dark text.

use eframe::egui::{
    self, Align2, Area, Color32, CornerRadius, Id, Order, Rect, Response, Sense, Stroke,
    StrokeKind, Vec2, pos2, vec2,
};

use super::{medium, tooltip_delay};
use crate::gui::theme::Tokens;

#[derive(Debug, Clone, PartialEq)]
pub struct Tip {
    pub name: &'static str,
    pub what: String,
    pub shortcut: Option<&'static str>,
    pub disabled_reason: Option<String>,
}

impl Tip {
    pub fn new(name: &'static str, what: String) -> Tip {
        Tip {
            name,
            what,
            shortcut: None,
            disabled_reason: None,
        }
    }

    pub fn key(mut self, k: &'static str) -> Tip {
        self.shortcut = Some(k);
        self
    }

    pub fn disabled(mut self, reason: String) -> Tip {
        self.disabled_reason = Some(reason);
        self
    }
}

/// `"<name> · <what>"`, or the reason when the control is disabled.
pub fn tip_text(tip: &Tip) -> String {
    let rest = tip.disabled_reason.as_deref().unwrap_or(&tip.what);
    format!("{} · {rest}", tip.name)
}

const GAP: f32 = 8.0;
const PAD: Vec2 = vec2(10.0, 6.0);

/// Where a tooltip of `size` goes for a control at `anchor`: 8 px below,
/// centred, flipped above when it does not fit, and kept inside `screen`.
pub fn tip_rect(anchor: Rect, size: Vec2, screen: Rect) -> Rect {
    let mut y = anchor.bottom() + GAP;
    if y + size.y > screen.bottom() {
        y = anchor.top() - GAP - size.y;
    }
    let x = (anchor.center().x - size.x / 2.0)
        .min(screen.right() - size.x)
        .max(screen.left());
    Rect::from_min_size(pos2(x, y), size)
}

/// (background, text, key-box) of a tooltip: a surface contrasting with the theme.
fn palette(t: &Tokens) -> (Color32, Color32, Color32) {
    if t.text.r() > 128 {
        let l = Tokens::light();
        (l.surface, l.text, l.raised)
    } else {
        let d = Tokens::dark();
        (d.raised, d.text, d.hover)
    }
}

/// Shows the tooltip for `resp` after the hover delay; hides when hover ends.
pub fn attach(ctx: &egui::Context, t: &Tokens, resp: &Response, tip: &Tip) {
    let key = Id::new(("chevren-tip-start", resp.id));
    if !resp.hovered() {
        ctx.data_mut(|d| d.remove::<f64>(key));
        return;
    }
    let now = ctx.input(|i| i.time);
    let start = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(key, || now));
    let delay = f64::from(tooltip_delay(ctx));
    if now - start < delay {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(delay - (now - start)));
        return;
    }
    show(ctx, t, resp.rect, resp.id, tip);
}

fn show(ctx: &egui::Context, t: &Tokens, anchor: Rect, id: Id, tip: &Tip) {
    let (bg, fg, keybg) = palette(t);
    let text = tip_text(tip);
    let font = medium(13.0);
    let galley = ctx.fonts(|f| f.layout_no_wrap(text, font.clone(), fg));
    let key_galley = tip
        .shortcut
        .map(|k| ctx.fonts(|f| f.layout_no_wrap(k.to_string(), font.clone(), fg)));
    let key_w = key_galley.as_ref().map_or(0.0, |g| g.size().x + 12.0 + 8.0);
    let size = vec2(galley.size().x + key_w, 18.0) + PAD * 2.0;
    let screen = ctx.screen_rect();
    let r = tip_rect(anchor, size, screen);
    Area::new(Id::new(("chevren-tip", id)))
        .order(Order::Tooltip)
        .fixed_pos(r.min)
        .interactable(false)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let p = ui.painter();
            p.rect_filled(rect, CornerRadius::same(8), bg);
            p.rect_stroke(
                rect,
                CornerRadius::same(8),
                Stroke::new(1.0_f32, Color32::from_black_alpha(30)),
                StrokeKind::Inside,
            );
            let mid = rect.left_center() + vec2(PAD.x, 0.0);
            p.galley(mid - vec2(0.0, galley.size().y / 2.0), galley.clone(), fg);
            if let Some(kg) = key_galley {
                let kr = Rect::from_min_size(
                    pos2(
                        rect.left() + PAD.x + galley.size().x + 8.0,
                        rect.top() + 4.0,
                    ),
                    vec2(kg.size().x + 12.0, rect.height() - 8.0),
                );
                p.rect_filled(kr, CornerRadius::same(5), keybg);
                p.text(kr.center(), Align2::CENTER_CENTER, kg.text(), font, fg);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tip_text_formats() {
        assert_eq!(
            tip_text(&Tip::new("İzle", "videoyu aç ve çevir".into())),
            "İzle · videoyu aç ve çevir"
        );
        assert_eq!(
            tip_text(&Tip::new("İndir", "x".into()).disabled("başka bir pencerede iniyor".into())),
            "İndir · başka bir pencerede iniyor"
        );
    }

    #[test]
    fn tip_goes_below_then_flips_above_at_screen_bottom() {
        let screen = Rect::from_min_size(pos2(0., 0.), vec2(1000., 700.));
        let a = Rect::from_min_size(pos2(100., 100.), vec2(40., 36.));
        let r = tip_rect(a, vec2(120., 30.), screen);
        assert_eq!(r.top(), 144.0);
        let low = Rect::from_min_size(pos2(100., 660.), vec2(40., 36.));
        let r = tip_rect(low, vec2(120., 30.), screen);
        assert_eq!(r.bottom(), 652.0);
        let edge = Rect::from_min_size(pos2(990., 100.), vec2(10., 36.));
        assert!(screen.contains_rect(tip_rect(edge, vec2(120., 30.), screen)));
    }
}
