//! Model order: one card per connection, models in the order they are
//! tried, with the measured quality (or "not measured") and up/down moves.

use eframe::egui;
use egui_phosphor::regular as ph;

use super::logic::{Source, move_engine, move_model, quality_label};
use super::{SettingsScreen, card, card_pad, list_row, tip};
use crate::config::Profile;
use crate::gui::text;
use crate::gui::theme::Tokens;
use crate::gui::ui::IconBtn;

impl SettingsScreen {
    pub(super) fn order(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        ui.label(text::help(text::tx().set_order_hint).color(t.text2));
        ui.add_space(12.0);
        let locked = self.is_locked();
        if self.source == Source::File {
            ui.label(text::help(text::tx().set_locked).color(t.text2));
            ui.add_space(12.0);
        }
        let engines = self.cfg.engines.clone();
        if engines.iter().all(|e| e.models.is_empty()) {
            ui.label(text::help(text::tx().set_order_empty).color(t.text2));
            return;
        }
        let (from, to) = (self.cfg.source_lang.clone(), self.cfg.target_lang.clone());
        let mut engine_move: Option<(usize, bool)> = None;
        let mut model_move: Option<(usize, usize, bool)> = None;
        let last = engines.len().saturating_sub(1);
        for (ei, e) in engines.iter().enumerate() {
            if e.models.is_empty() {
                continue;
            }
            let local = e.profile() == Profile::Local;
            card(ui, t, |ui| {
                card_pad(ui, t, false, |ui| {
                    ui.horizontal(|ui| {
                        let name = if local {
                            text::tx().model_local
                        } else {
                            text::tx().model_cloud
                        };
                        ui.label(text::section(name).color(t.text));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let down = tip(text::tx().set_move_down, text::tx().set_tip_down);
                            if IconBtn::new(ph::ARROW_DOWN, down)
                                .small()
                                .enabled(!locked && ei < last)
                                .show(ui, t)
                                .clicked()
                            {
                                engine_move = Some((ei, false));
                            }
                            let up = tip(text::tx().set_move_up, text::tx().set_tip_up);
                            if IconBtn::new(ph::ARROW_UP, up)
                                .small()
                                .enabled(!locked && ei > 0)
                                .show(ui, t)
                                .clicked()
                            {
                                engine_move = Some((ei, true));
                            }
                        });
                    });
                });
                let lastm = e.models.len() - 1;
                for (mi, m) in e.models.iter().enumerate() {
                    let detail = quality_label(e.kind, m, &from, &to)
                        .unwrap_or_else(|| text::tx().set_unmeasured.to_string());
                    let icon = if local { ph::CPU } else { ph::CLOUD };
                    list_row(ui, t, icon, t.text2, m, &detail, |ui| {
                        let down = tip(text::tx().set_move_down, text::tx().set_tip_down);
                        if IconBtn::new(ph::ARROW_DOWN, down)
                            .small()
                            .enabled(!locked && mi < lastm)
                            .show(ui, t)
                            .clicked()
                        {
                            model_move = Some((ei, mi, false));
                        }
                        let up = tip(text::tx().set_move_up, text::tx().set_tip_up);
                        if IconBtn::new(ph::ARROW_UP, up)
                            .small()
                            .enabled(!locked && mi > 0)
                            .show(ui, t)
                            .clicked()
                        {
                            model_move = Some((ei, mi, true));
                        }
                    });
                }
            });
        }
        if let Some((i, up)) = engine_move {
            self.edit_engines(|e| {
                move_engine(e, i, up);
                Ok(())
            });
        }
        if let Some((ei, mi, up)) = model_move {
            self.edit_engines(|e| {
                move_model(e, ei, mi, up);
                Ok(())
            });
        }
    }
}
