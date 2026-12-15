//! Appearance: theme, interface language, reduced motion and window
//! transparency (figma 3-1077 / 3-1547).

use eframe::egui;

use super::{SettingsScreen, card, card_header, card_pad, ordered, setting_row, switch_row, tip};
use crate::app_settings::{MIN_WINDOW_ALPHA, Theme};
use crate::gui::text;
use crate::gui::theme::Tokens;
use crate::gui::ui::{segmented, slider, toggle};
use crate::i18n::UiLang;

const SLIDER_W: f32 = 160.0;

impl SettingsScreen {
    pub(super) fn look(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        let tx = text::tx();
        card(ui, t, |ui| {
            card_header(ui, t, tx.set_look, tx.set_look_help);
            card_pad(ui, t, true, |ui| self.theme_row(ui, t));
            card_pad(ui, t, true, |ui| self.language_row(ui, t));
            card_pad(ui, t, true, |ui| self.motion_row(ui, t));
            card_pad(ui, t, true, |ui| self.alpha_row(ui, t));
        });
    }

    fn theme_row(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        let tx = text::tx();
        let mut idx = match self.app.theme {
            Theme::System => 0,
            Theme::Dark => 1,
            Theme::Light => 2,
        };
        setting_row(ui, t, tx.set_theme, tx.set_theme_help, |ui| {
            let items = [
                (
                    tx.set_theme_system,
                    tip(tx.set_theme_system, tx.set_theme_help),
                ),
                (tx.set_theme_dark, tip(tx.set_theme_dark, tx.set_theme_help)),
                (
                    tx.set_theme_light,
                    tip(tx.set_theme_light, tx.set_theme_help),
                ),
            ];
            let before = idx;
            segmented(ui, t, &items, &mut idx);
            if idx != before {
                let theme = [Theme::System, Theme::Dark, Theme::Light][idx];
                self.update(|s| {
                    s.theme = theme;
                    Ok(())
                });
            }
        });
    }

    /// "Arayüz dili": the language of menus and messages, not the translation direction.
    fn language_row(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        let tx = text::tx();
        let mut idx = match self.app.ui_lang {
            UiLang::System => 0,
            UiLang::Tr => 1,
            UiLang::En => 2,
        };
        setting_row(ui, t, tx.set_ui_lang, tx.set_ui_lang_help, |ui| {
            let items = [
                (
                    tx.set_theme_system,
                    tip(tx.set_theme_system, tx.set_ui_lang_help),
                ),
                (
                    tx.set_ui_lang_tr,
                    tip(tx.set_ui_lang_tr, tx.set_ui_lang_help),
                ),
                (
                    tx.set_ui_lang_en,
                    tip(tx.set_ui_lang_en, tx.set_ui_lang_help),
                ),
            ];
            let before = idx;
            segmented(ui, t, &items, &mut idx);
            if idx != before {
                let choice = [UiLang::System, UiLang::Tr, UiLang::En][idx];
                if self.update(|s| {
                    s.ui_lang = choice;
                    Ok(())
                }) {
                    crate::i18n::set(choice);
                    ui.ctx().request_repaint();
                }
            }
        });
    }

    fn motion_row(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        let tx = text::tx();
        switch_row(
            ui,
            t,
            tx.set_reduce_motion,
            tx.set_reduce_motion_help,
            |ui| {
                let mut on = self.app.reduce_motion;
                let tp = tip(tx.set_reduce_motion, tx.set_reduce_motion_help);
                if toggle(ui, t, &mut on, tp).changed() {
                    self.update(|s| {
                        s.reduce_motion = on;
                        Ok(())
                    });
                }
            },
        );
    }

    /// The value follows the knob while it is dragged; the file is written
    /// once, when the knob is let go.
    fn alpha_row(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        let tx = text::tx();
        let mut v = self.alpha_live.unwrap_or_else(|| self.app.window_alpha());
        let mut commit = false;
        let mut moved = false;
        setting_row(ui, t, tx.set_alpha, tx.set_alpha_help, |ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            // 0 = slider, 1 = value (left to right).
            for part in ordered(ui, [0, 1]) {
                if part == 0 {
                    let tp = tip(tx.set_alpha, tx.set_alpha_help);
                    let o = slider(ui, t, &mut v, MIN_WINDOW_ALPHA, 1.0, SLIDER_W, tp);
                    moved |= o.changed;
                    commit |= o.commit;
                } else {
                    let pct = text::percent((v * 100.0).round() as u8);
                    ui.set_min_width(44.0);
                    ui.label(text::help(pct).color(t.text2));
                }
            }
        });
        if commit {
            self.alpha_live = None;
            self.update(|s| {
                s.window_alpha = Some(v);
                Ok(())
            });
        } else if moved {
            self.alpha_live = Some(v);
        }
    }
}
