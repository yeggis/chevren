//! Old drawing of the one Settings section that is not redone yet (the
//! YouTube session). It runs as a method of the new `SettingsScreen` until
//! its own task replaces it; the plan's last settings task deletes this file.

use eframe::egui::{self, RichText};

use super::screens::settings::SettingsScreen;
use super::text;
use super::theme::Tokens;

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
