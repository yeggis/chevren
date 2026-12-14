//! Horizontal slider: a rounded track filled up to the knob.

use eframe::egui::{self, CornerRadius, Key, Response, Sense, Stroke, Ui, pos2, vec2};

use super::tip::{self, Tip};
use super::{T_SELECT, anim};
use crate::gui::theme::Tokens;

const H: f32 = 24.0;
const KNOB: f32 = 8.0;
/// One arrow-key step, as a fraction of the range.
const STEP: f32 = 0.01;

/// What a frame of the slider did.
pub struct SliderOut {
    pub response: Response,
    /// The value moved this frame (drag, click or key).
    pub changed: bool,
    /// The user finished: pointer released, track clicked, or a key pressed.
    /// Save the value now, not on every `changed` frame of a drag.
    pub commit: bool,
}

/// `value` stays inside `lo..=hi` and is rounded to hundredths.
pub fn slider(
    ui: &mut Ui,
    t: &Tokens,
    value: &mut f32,
    lo: f32,
    hi: f32,
    width: f32,
    tip: Tip,
) -> SliderOut {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, H), Sense::click_and_drag());
    let track = egui::Rect::from_min_max(
        pos2(rect.left() + KNOB, rect.center().y - 2.0),
        pos2(rect.right() - KNOB, rect.center().y + 2.0),
    );
    let mut changed = false;
    let mut commit = resp.drag_stopped();
    if (resp.dragged() || resp.clicked() || resp.drag_started())
        && let Some(p) = resp.interact_pointer_pos()
    {
        let f = ((p.x - track.left()) / track.width()).clamp(0.0, 1.0);
        let nv = ((lo + f * (hi - lo)) * 100.0).round() / 100.0;
        if (nv - *value).abs() > f32::EPSILON {
            *value = nv.clamp(lo, hi);
            changed = true;
        }
        commit |= resp.clicked();
    }
    if resp.has_focus() {
        let dir = ui.input(|i| {
            i32::from(i.key_pressed(Key::ArrowRight) || i.key_pressed(Key::ArrowUp))
                - i32::from(i.key_pressed(Key::ArrowLeft) || i.key_pressed(Key::ArrowDown))
        });
        if dir != 0 {
            let nv = ((*value + dir as f32 * STEP * (hi - lo)) * 100.0).round() / 100.0;
            *value = nv.clamp(lo, hi);
            changed = true;
            commit = true;
        }
    }
    let f = ((*value - lo) / (hi - lo)).clamp(0.0, 1.0);
    let x = track.left() + f * track.width();
    let hot = anim(
        ui.ctx(),
        resp.id,
        resp.hovered() || resp.dragged() || resp.has_focus(),
        T_SELECT,
    );
    let p = ui.painter();
    let r = CornerRadius::same(2);
    p.rect_filled(track, r, t.line);
    p.rect_filled(
        egui::Rect::from_min_max(track.min, pos2(x, track.bottom())),
        r,
        t.accent,
    );
    p.circle_filled(pos2(x, track.center().y), KNOB + hot, t.accent);
    p.circle_stroke(
        pos2(x, track.center().y),
        KNOB + hot,
        Stroke::new(2.0_f32, t.surface),
    );
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    tip::attach(ui.ctx(), t, &resp, &tip);
    SliderOut {
        response: resp,
        changed,
        commit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::ui::run_ui;

    #[test]
    fn untouched_slider_keeps_its_value_and_is_24_tall() {
        let (h, v, ch) = run_ui(|ui, t| {
            let mut v = 0.9_f32;
            let o = slider(ui, t, &mut v, 0.8, 1.0, 160.0, Tip::new("x", "y".into()));
            (o.response.rect.height(), v, o.changed || o.commit)
        });
        assert_eq!(h, 24.0);
        assert_eq!(v, 0.9);
        assert!(!ch);
    }
}
