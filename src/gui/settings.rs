//! Old drawing of the Settings sections that are not redone yet (speech,
//! YouTube session, playback, look, cache). They run as methods of the new
//! `SettingsScreen` until their own task replaces them; the plan's last
//! settings task deletes this file.

use std::sync::mpsc;

use eframe::egui::{self, RichText};

use super::screens::settings::logic::{
    Downloads, direction_to_save, lock_is_live, partial_bytes, partial_fraction, valid_lang,
};
use super::screens::settings::{SettingsScreen, Size};
use super::text;
use super::theme::Tokens;
use crate::app_settings::Theme;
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

    pub(crate) fn cache(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, t: &Tokens) {
        ui.add_space(8.0);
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
        let label = match &self.size {
            Size::Known(n) => crate::uninstall::human_size(*n),
            _ => text::tx().set_cache_measuring.to_string(),
        };
        card(ui, t, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(text::tx().set_cache_size).color(t.text2));
                ui.label(label);
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(text::tx().set_cache_open).clicked() {
                    let _ = std::fs::create_dir_all(&self.cache_root);
                    if super::launcher::open_folder(&self.cache_root).is_err() {
                        self.say(text::tx().set_action_failed, true);
                    }
                }
                if ui
                    .add_enabled(
                        !self.clearing,
                        egui::Button::new(text::tx().set_cache_clear),
                    )
                    .clicked()
                {
                    self.confirm_clear = true;
                }
            });
        });
    }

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

    pub(crate) fn playback(&mut self, ui: &mut egui::Ui, _ctx: &egui::Context, t: &Tokens) {
        ui.add_space(8.0);
        if cfg!(target_os = "linux") {
            card(ui, t, |ui| {
                let mut on = self.app.clipboard_watch;
                let busy = self.watch.is_some();
                if ui
                    .add_enabled(!busy, egui::Checkbox::new(&mut on, text::tx().set_watch))
                    .changed()
                {
                    let (tx, rx) = mpsc::channel();
                    let c = ui.ctx().clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(crate::setup::run_setup(true, !on));
                        c.request_repaint();
                    });
                    self.watch = Some((on, rx));
                }
                ui.label(RichText::new(text::tx().set_watch_note).color(t.text2));
            });
        }
        card(ui, t, |ui| {
            let mut ext = self.app.external_player;
            if ui.checkbox(&mut ext, text::tx().set_external).changed() {
                self.update(|s| {
                    s.external_player = ext;
                    Ok(())
                });
            }
            ui.label(RichText::new(text::tx().set_external_note).color(t.text2));
        });
        card(ui, t, |ui| {
            ui.label(text::section(text::tx().set_direction));
            let mut save = false;
            ui.horizontal(|ui| {
                ui.label(RichText::new(text::tx().set_direction_from).color(t.text2));
                let a = ui.add(egui::TextEdit::singleline(&mut self.from).desired_width(48.0));
                if ui
                    .button(
                        RichText::new(egui_phosphor::regular::ARROWS_LEFT_RIGHT)
                            .family(egui::FontFamily::Name(super::theme::ICON_FAMILY.into())),
                    )
                    .on_hover_text(text::tx().model_swap)
                    .clicked()
                {
                    std::mem::swap(&mut self.from, &mut self.to);
                    save = true;
                }
                ui.label(RichText::new(text::tx().set_direction_to).color(t.text2));
                let b = ui.add(egui::TextEdit::singleline(&mut self.to).desired_width(48.0));
                save |= a.lost_focus() || b.lost_focus();
            });
            if !valid_lang(&self.from) || !valid_lang(&self.to) {
                ui.label(RichText::new(text::tx().set_direction_bad).color(t.danger));
            } else if save {
                self.commit_direction();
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

    pub(crate) fn look(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.0);
        ui.label(text::section(text::tx().set_theme));
        let mut theme = self.app.theme;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut theme, Theme::System, text::tx().set_theme_system);
            ui.selectable_value(&mut theme, Theme::Dark, text::tx().set_theme_dark);
            ui.selectable_value(&mut theme, Theme::Light, text::tx().set_theme_light);
        });
        if theme != self.app.theme {
            self.update(|s| {
                s.theme = theme;
                Ok(())
            });
        }
        ui.add_space(12.0);
        let mut rm = self.app.reduce_motion;
        if ui.checkbox(&mut rm, text::tx().set_reduce_motion).changed() {
            self.update(|s| {
                s.reduce_motion = rm;
                Ok(())
            });
        }
    }
}
