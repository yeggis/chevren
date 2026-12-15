//! The translation direction picker: "İngilizce → Türkçe" with a swap button.
//! Each language name opens a short list; names come from a fixed list of
//! codes, never typed.

use eframe::egui::{
    Align2, Color32, CornerRadius, Id, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};
use egui_phosphor::regular as ph;

use super::button::IconBtn;
use super::tip::{self, Tip};
use super::{T_SELECT, anim, icon_font, medium, mix};
use crate::gui::text;
use crate::gui::theme::Tokens;

const CHIP_H: f32 = 32.0;
const ROW_H: f32 = 32.0;

/// Draws the picker; `true` when the direction changed this frame.
pub fn direction_picker(ui: &mut Ui, t: &Tokens, dir: &mut (String, String), id: Id) -> bool {
    let mut changed = false;
    let open_key = id.with("open");
    let mut open: Option<u8> = ui.ctx().data(|d| d.get_temp(open_key)).flatten();

    // Caption.
    let (cap, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    ui.painter().text(
        // On the menu's text column (as the entries' labels), not its icon column.
        pos2(cap.left() + 38.0, cap.center().y),
        Align2::LEFT_CENTER,
        text::tx().dir_caption,
        medium(13.0),
        t.text3,
    );

    // [from ⌄] → [to ⌄]                         [swap]
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    let mut x = row.left() + 10.0;
    let sides = [(0u8, dir.0.clone()), (1u8, dir.1.clone())];
    for (i, (side, code)) in sides.iter().enumerate() {
        if i == 1 {
            ui.painter().text(
                pos2(x + 9.0, row.center().y),
                Align2::CENTER_CENTER,
                ph::ARROW_RIGHT,
                icon_font(16.0),
                t.text2,
            );
            x += 18.0 + 8.0;
        }
        let name = text::lang_name(code);
        let g = ui.painter().layout_no_wrap(name, medium(14.0), t.text);
        let w = g.size().x + 12.0 + 6.0 + 16.0 + 10.0;
        let r = Rect::from_center_size(pos2(x + w / 2.0, row.center().y), vec2(w, CHIP_H));
        let resp = ui.interact(r, id.with(("chip", *side)), Sense::click());
        let on = open == Some(*side);
        let hov = anim(ui.ctx(), resp.id, resp.hovered() || on, T_SELECT);
        let p = ui.painter();
        p.rect_filled(r, CornerRadius::same(8), mix(t.surface, t.hover, hov));
        p.rect_stroke(
            r,
            CornerRadius::same(8),
            Stroke::new(1.0_f32, if on { t.accent } else { t.line }),
            StrokeKind::Inside,
        );
        p.galley(
            pos2(r.left() + 12.0, r.center().y - g.size().y / 2.0),
            g,
            t.text,
        );
        p.text(
            pos2(r.right() - 10.0 - 8.0, r.center().y),
            Align2::CENTER_CENTER,
            ph::CARET_DOWN,
            icon_font(14.0),
            t.text2,
        );
        let tp = if *side == 0 {
            Tip::new(
                text::tx().dir_from_name,
                text::tx().dir_from_tip.to_string(),
            )
        } else {
            Tip::new(text::tx().dir_to_name, text::tx().dir_to_tip.to_string())
        };
        tip::attach(ui.ctx(), t, &resp, &tp);
        if resp.clicked() {
            open = if on { None } else { Some(*side) };
        }
        x = r.right() + 8.0;
    }
    let swap_r = Rect::from_min_size(pos2(row.right() - 10.0 - 36.0, row.top()), vec2(36.0, 36.0));
    let swap_tip = Tip::new(
        text::tx().dir_swap_name,
        text::tx().dir_swap_tip.to_string(),
    );
    if IconBtn::new(ph::ARROWS_LEFT_RIGHT, swap_tip)
        .show_at(ui, t, swap_r, "dir-swap")
        .clicked()
    {
        std::mem::swap(&mut dir.0, &mut dir.1);
        changed = true;
    }

    // The list of the open side.
    if let Some(side) = open {
        let cur = if side == 0 {
            dir.0.clone()
        } else {
            dir.1.clone()
        };
        for code in text::DIR_LANGS {
            let (r, resp) =
                ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
            let hov = anim(ui.ctx(), resp.id, resp.hovered(), T_SELECT);
            let p = ui.painter();
            p.rect_filled(
                r,
                CornerRadius::same(8),
                mix(Color32::TRANSPARENT, t.hover, hov),
            );
            p.text(
                pos2(r.left() + 20.0, r.center().y),
                Align2::LEFT_CENTER,
                text::lang_name(code),
                medium(14.0),
                t.text,
            );
            if code == cur {
                p.text(
                    pos2(r.right() - 20.0, r.center().y),
                    Align2::CENTER_CENTER,
                    ph::CHECK,
                    icon_font(16.0),
                    t.accent,
                );
            }
            let tp = Tip::new(
                text::tx().dir_pick_tip_name,
                text::tx().dir_pick_tip.to_string(),
            );
            tip::attach(ui.ctx(), t, &resp, &tp);
            if resp.clicked() {
                if side == 0 {
                    dir.0 = code.to_string();
                } else {
                    dir.1 = code.to_string();
                }
                open = None;
                changed = true;
            }
        }
    }
    ui.ctx().data_mut(|d| d.insert_temp(open_key, open));
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::ui::run_ui;

    #[test]
    fn untouched_picker_changes_nothing_and_keeps_its_codes() {
        let (changed, dir) = run_ui(|ui, t| {
            let mut dir = ("en".to_string(), "tr".to_string());
            let c = direction_picker(ui, t, &mut dir, Id::new("dir-test"));
            (c, dir)
        });
        assert!(!changed);
        assert_eq!(dir, ("en".to_string(), "tr".to_string()));
    }

    #[test]
    fn every_listed_code_has_a_turkish_name() {
        for c in text::DIR_LANGS {
            assert_ne!(text::lang_name(c), c.to_uppercase(), "{c}");
        }
    }
}
