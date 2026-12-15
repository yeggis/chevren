//! Playback: clipboard watcher, external player and the default translation
//! direction (figma 3-1077 / 3-1547).

use std::sync::mpsc;

use eframe::egui::{self, Id, Rect};
use egui_phosphor::regular as ph;

use super::logic::direction_to_save;
use super::{SettingsScreen, card, card_header, card_pad, ordered, setting_row, switch_row, tip};
use crate::gui::text;
use crate::gui::theme::Tokens;
use crate::gui::ui::{Btn, IconBtn, Menu, toggle};

impl SettingsScreen {
    pub(super) fn playback(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        let tx = text::tx();
        card(ui, t, |ui| {
            card_header(ui, t, tx.set_playback, tx.set_playback_help);
            card_pad(ui, t, true, |ui| self.watch_row(ui, t));
            card_pad(ui, t, true, |ui| self.external_row(ui, t));
            card_pad(ui, t, true, |ui| self.direction_row(ui, t));
        });
    }

    fn watch_row(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        let tx = text::tx();
        switch_row(ui, t, tx.set_watch, tx.set_watch_note, |ui| {
            if !cfg!(target_os = "linux") {
                let tp = tip(tx.set_not_available, tx.set_tip_watch)
                    .disabled(tx.set_watch_linux_only.to_string());
                Btn::new(tx.set_not_available, tp)
                    .enabled(false)
                    .show(ui, t);
                return;
            }
            // While the service is being set up the switch shows where it is going.
            let target = self.watch.as_ref().map(|(on, _)| *on);
            let mut on = target.unwrap_or(self.app.clipboard_watch);
            let r = toggle(ui, t, &mut on, tip(tx.set_watch, tx.set_tip_watch));
            if r.changed() && target.is_none() {
                self.start_watch(ui.ctx(), on);
            }
        });
    }

    /// Installs or removes the user service off the UI thread; `poll` saves
    /// the choice once the service really changed.
    fn start_watch(&mut self, ctx: &egui::Context, on: bool) {
        let (tx, rx) = mpsc::channel();
        let c = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::setup::run_setup(true, !on));
            c.request_repaint();
        });
        self.watch = Some((on, rx));
    }

    fn external_row(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        let tx = text::tx();
        switch_row(ui, t, tx.set_external, tx.set_external_note, |ui| {
            let mut on = self.app.external_player;
            let r = toggle(ui, t, &mut on, tip(tx.set_external, tx.set_external_note));
            if r.changed() {
                self.update(|s| {
                    s.external_player = on;
                    Ok(())
                });
            }
        });
    }

    fn direction_row(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        let tx = text::tx();
        let mut open: Option<u8> = None;
        let mut swap = false;
        let mut anchors = [Rect::NOTHING; 2];
        setting_row(ui, t, tx.set_direction, tx.set_direction_help, |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            // 0 = source language, 1 = swap, 2 = target language (left to right).
            for part in ordered(ui, [0, 1, 2]) {
                match part {
                    1 => {
                        let tp = tip(tx.dir_swap_name, tx.dir_swap_tip);
                        swap |= IconBtn::new(ph::ARROWS_LEFT_RIGHT, tp)
                            .show(ui, t)
                            .clicked();
                    }
                    side => {
                        let (code, name, what) = if side == 0 {
                            (&self.from, tx.dir_from_name, tx.dir_from_tip)
                        } else {
                            (&self.to, tx.dir_to_name, tx.dir_to_tip)
                        };
                        let r = Btn::new(&text::lang_name(code), tip(name, what)).show(ui, t);
                        let i = usize::from(side == 2);
                        anchors[i] = r.rect;
                        if r.clicked() {
                            open = Some(i as u8);
                        }
                    }
                }
            }
        });
        if swap {
            std::mem::swap(&mut self.from, &mut self.to);
            self.commit_direction();
        }
        if let Some(side) = open {
            self.dir_menu = (self.dir_menu != Some(side)).then_some(side);
        }
        let Some(side) = self.dir_menu else {
            return;
        };
        let mut picked: Option<&'static str> = None;
        let keep = Menu::open(
            ui.ctx(),
            t,
            Id::new("settings-dir-menu"),
            anchors[side as usize],
            false,
            |m| {
                for code in text::DIR_LANGS {
                    let tp = tip(tx.dir_pick_tip_name, tx.dir_pick_tip);
                    if m.item(None, &text::lang_name(code), tp, None) {
                        picked = Some(code);
                    }
                }
            },
        );
        if let Some(code) = picked {
            if side == 0 {
                self.from = code.to_string();
            } else {
                self.to = code.to_string();
            }
            self.commit_direction();
        }
        if !keep {
            self.dir_menu = None;
        }
    }

    /// Saves the direction when it is valid and differs from what is saved.
    pub(crate) fn commit_direction(&mut self) {
        let cur_from = self
            .app
            .default_from
            .clone()
            .unwrap_or_else(|| self.cfg.source_lang.clone());
        let cur_to = self
            .app
            .default_to
            .clone()
            .unwrap_or_else(|| self.cfg.target_lang.clone());
        if let Some((f, to)) = direction_to_save(&self.from, &self.to, &cur_from, &cur_to) {
            self.update(|s| {
                s.default_from = Some(f);
                s.default_to = Some(to);
                Ok(())
            });
        }
    }
}
