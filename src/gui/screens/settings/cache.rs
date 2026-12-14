//! Cache: total size, open the folder, clear (figma 3-1077 / 3-1547). The
//! clear itself is done by the session after the confirmation dialog.

use std::sync::mpsc;

use eframe::egui;
use egui_phosphor::regular as ph;

use super::{SettingsScreen, Size, card, card_header, card_pad, ordered, setting_row, tip};
use crate::gui::launcher;
use crate::gui::text;
use crate::gui::theme::Tokens;
use crate::gui::ui::{Btn, BtnKind};

impl SettingsScreen {
    pub(super) fn cache(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, t: &Tokens) {
        if matches!(self.size, Size::Unknown) && !self.clearing {
            let root = self.cache_root.clone();
            let (tx, rx) = mpsc::channel();
            let c = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(crate::uninstall::dir_size(&root));
                c.request_repaint();
            });
            self.size = Size::Measuring(rx);
        }
        let tx = text::tx();
        let size = match &self.size {
            Size::Known(n) => crate::uninstall::human_size(*n),
            _ => tx.set_cache_measuring.to_string(),
        };
        card(ui, t, |ui| {
            card_header(ui, t, tx.set_cache, tx.set_cache_help);
            card_pad(ui, t, true, |ui| {
                setting_row(ui, t, tx.set_cache_size, &size, |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    // 0 = open the folder, 1 = clear (left to right).
                    for part in ordered(ui, [0, 1]) {
                        if part == 0 {
                            let tp = tip(tx.set_cache_open, tx.set_tip_cache_open);
                            if Btn::new(tx.set_cache_open, tp)
                                .icon(ph::FOLDER_OPEN)
                                .show(ui, t)
                                .clicked()
                            {
                                let _ = std::fs::create_dir_all(&self.cache_root);
                                if launcher::open_folder(&self.cache_root).is_err() {
                                    self.say(tx.set_action_failed, true);
                                }
                            }
                        } else {
                            let busy = self.clearing;
                            let mut tp = tip(tx.set_clear, tx.set_tip_cache_clear);
                            if busy {
                                tp = tp.disabled(tx.set_cache_clearing.to_string());
                            }
                            if Btn::new(tx.set_clear, tp)
                                .kind(BtnKind::Danger)
                                .enabled(!busy)
                                .show(ui, t)
                                .clicked()
                            {
                                self.confirm_clear = true;
                            }
                        }
                    }
                });
            });
        });
    }
}
