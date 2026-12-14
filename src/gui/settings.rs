//! Old drawing of the Settings sections that are not redone yet (speech,
//! YouTube session). They run as methods of the new
//! `SettingsScreen` until their own task replaces them; the plan's last
//! settings task deletes this file.

use eframe::egui::{self, RichText};

use super::screens::settings::SettingsScreen;
use super::screens::settings::logic::{Downloads, lock_is_live, partial_bytes, partial_fraction};
use super::text;
use super::theme::Tokens;
use crate::asr::model::{self, CATALOG};

/// The old padded card.
fn card(ui: &mut egui::Ui, t: &Tokens, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(t.surface)
        .stroke(egui::Stroke::new(1.0_f32, t.line))
        .corner_radius(12)
        .inner_margin(16)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
    ui.add_space(4.0);
}

impl SettingsScreen {
    pub(crate) fn speech(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        t: &Tokens,
        dl: &mut Downloads,
    ) {
        ui.add_space(8.0);
        ui.label(RichText::new(text::tx().set_speech_hint).color(t.text2));
        ui.add_space(8.0);
        let in_use = self.cfg.whisper.model.clone();
        let dir = self.models_dir.clone();
        card(ui, t, |ui| {
            for info in CATALOG {
                let installed = model::is_installed_in(&dir, info);
                let size = crate::uninstall::human_size(info.size);
                let busy = dl.active();
                let elsewhere = !installed && busy.is_none() && lock_is_live(&dir, info);
                ui.horizontal(|ui| {
                    ui.label(info.name);
                    ui.label(RichText::new(size).color(t.text2));
                    if installed && info.name == in_use {
                        ui.label(RichText::new(text::tx().set_speech_in_use).color(t.text2));
                    } else if installed {
                        ui.label(RichText::new(text::tx().set_speech_installed).color(t.text2));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if busy == Some(info.name) {
                            if ui.button(text::tx().set_cancel_download).clicked() {
                                dl.cancel();
                            }
                            let f = partial_fraction(partial_bytes(&dir, info), info.size);
                            ui.label(
                                RichText::new(text::set_downloading((f * 100.0) as u32))
                                    .color(t.text2),
                            );
                        } else if elsewhere {
                            ui.label(
                                RichText::new(text::tx().set_downloading_elsewhere).color(t.text2),
                            );
                        } else if installed {
                            if ui.button(text::tx().set_delete).clicked() {
                                self.confirm_model = Some(info);
                            }
                        } else if ui
                            .add_enabled(busy.is_none(), egui::Button::new(text::tx().set_download))
                            .clicked()
                        {
                            self.note = None;
                            dl.start(ctx, info.name);
                        }
                    });
                });
                if busy == Some(info.name) || elsewhere {
                    let f = partial_fraction(partial_bytes(&dir, info), info.size);
                    ui.add(egui::ProgressBar::new(f).desired_height(4.0));
                }
            }
        });
    }

    pub(crate) fn youtube(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        ui.add_space(8.0);
        ui.label(RichText::new(text::tx().set_yt_note).color(t.text2));
        ui.add_space(8.0);
        let locked = self.broken.is_some();
        let mut save = None;
        card(ui, t, |ui| {
            save = self.yt.show(ui, t, locked);
        });
        if let Some(a) = save
            && self.update(|s| {
                s.youtube = a.clone();
                Ok(())
            })
        {
            self.yt.saved(&a);
            self.say(text::tx().set_yt_saved, false);
        }
    }
}
