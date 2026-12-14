//! Connections: the Gemini keys card and the Ollama card (figma 3-2 / 3-366
//! / 3-730). The key is typed into a hidden field, tested, then added; saved
//! keys show masked and are never logged.

use eframe::egui::{self, Align, Layout, RichText, vec2};
use egui_phosphor::regular as ph;

use super::logic::{
    GEMINI_BASE, Source, add_gemini_key, add_ollama_model, is_ollama_for, key_addable, mask_key,
    quality_label, remove_model, valid_ollama_url,
};
use super::{
    KeyTest, Ollama, SettingsScreen, card, card_header, card_pad, info_line, list_row, tip,
};
use crate::config::EngineKind;
use crate::gui::connect::{self, ConnectError};
use crate::gui::first_run::spawn;
use crate::gui::text;
use crate::gui::theme::Tokens;
use crate::gui::ui::{
    Btn, BtnKind, IconBtn, StatusKind, field, icon_font, medium, secret_field, status_chip,
};
use crate::translate::limit::key_hash;
use crate::usage::UsageReport;

const FIELD_H: f32 = 40.0;

/// How many requests today the counter has for a key, and whether its
/// allowance is used up. `None` when the report knows nothing of the key.
pub(super) fn key_usage(report: Option<&UsageReport>, key: &str) -> (Option<u32>, bool) {
    let Some(r) = report else {
        return (None, false);
    };
    let hash = key_hash(key);
    let mut used = None;
    let mut exhausted = false;
    for m in r.models.iter().filter(|m| m.key == hash) {
        exhausted |= m.exhausted;
        if let Some(n) = m.used {
            used = Some(used.unwrap_or(0) + n);
        }
    }
    (used, exhausted)
}

impl SettingsScreen {
    pub(super) fn connections(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        t: &Tokens,
        usage: Option<&UsageReport>,
    ) {
        let locked = self.is_locked();
        if self.source == Source::File {
            self.file_notice(ui, t);
        }
        card(ui, t, |ui| self.gemini_card(ui, ctx, t, locked, usage));
        card(ui, t, |ui| self.ollama_card(ui, ctx, t, locked));
        self.footer(ui, t);
    }

    /// The connections live in `config.toml`: say so, and offer the copy.
    fn file_notice(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        card(ui, t, |ui| {
            card_pad(ui, t, false, |ui| {
                ui.label(RichText::new(text::tx().set_in_effect_config).color(t.text));
                ui.add_space(2.0);
                ui.label(text::help(text::tx().set_move_note).color(t.text2));
                ui.add_space(12.0);
                let tp = tip(text::tx().set_move, text::tx().set_tip_move);
                if Btn::new(text::tx().set_move, tp)
                    .kind(BtnKind::Primary)
                    .show(ui, t)
                    .clicked()
                {
                    let copy = self.file_engines.clone();
                    if self.update(|s| {
                        s.engines = Some(copy);
                        Ok(())
                    }) {
                        self.say(text::tx().set_in_effect_app, false);
                    }
                }
            });
        });
    }

    /// Where the connections are kept, under the cards.
    fn footer(&self, ui: &mut egui::Ui, t: &Tokens) {
        match self.source {
            Source::App => {
                info_line(ui, t, text::tx().set_conn_footer_app);
                if !self.file_engines.is_empty() {
                    ui.add_space(4.0);
                    info_line(ui, t, text::tx().set_config_ignored);
                }
            }
            Source::None => info_line(ui, t, text::tx().set_in_effect_none),
            Source::File | Source::Broken => {}
        }
    }

    fn gemini_card(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        t: &Tokens,
        locked: bool,
        usage: Option<&UsageReport>,
    ) {
        card_header(ui, t, text::tx().set_gemini, text::tx().set_gemini_help);
        let keys: Vec<(usize, usize, String, String)> = self
            .cfg
            .engines
            .iter()
            .enumerate()
            .filter(|(_, e)| e.kind == EngineKind::Gemini)
            .flat_map(|(ei, e)| {
                e.api_keys.iter().enumerate().map(move |(ki, k)| {
                    let (used, exhausted) = key_usage(usage, k);
                    (ei, ki, mask_key(k), text::set_key_status(used, exhausted))
                })
            })
            .collect();
        if keys.is_empty() {
            card_pad(ui, t, true, |ui| {
                ui.label(text::help(text::tx().set_no_keys).color(t.text2));
            });
        }
        for (ei, ki, masked, status) in keys {
            list_row(ui, t, ph::KEY, t.text2, &masked, &status, |ui| {
                let tp = tip(text::tx().set_delete, text::tx().set_tip_key_delete);
                if IconBtn::new(ph::TRASH, tp)
                    .small()
                    .enabled(!locked)
                    .show(ui, t)
                    .clicked()
                {
                    self.confirm_key = Some((ei, ki));
                }
            });
        }
        card_pad(ui, t, true, |ui| self.add_key_row(ui, ctx, t, locked));
    }

    /// Key field, Dene, Ekle: the buttons sit at the card's right edge and
    /// the field takes what is left. Under 900 px the buttons go below.
    fn add_key_row(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, t: &Tokens, locked: bool) {
        let running = matches!(self.key_test, KeyTest::Running(_));
        let typed = !self.key.trim().is_empty();
        let result = match &self.key_test {
            KeyTest::Done(r) => Some(r),
            _ => None,
        };
        let addable = typed && !locked && key_addable(result);
        let try_label = if running {
            text::tx().first_trying
        } else {
            text::tx().first_try
        };
        let stacked = ui.ctx().screen_rect().width() < 900.0;
        let mut try_now = false;
        let mut add_now = false;
        let w = ui.available_width();
        let field_tip = tip(text::tx().set_key_hint, text::tx().set_key_field_tip);
        let mut edit = None;
        let buttons = |ui: &mut egui::Ui, try_now: &mut bool, add_now: &mut bool, rtl: bool| {
            let try_tip = tip(text::tx().first_try, text::tx().set_tip_try);
            let add_tip = {
                let tp = tip(text::tx().set_add, text::tx().set_tip_add);
                if addable {
                    tp
                } else {
                    tp.disabled(text::tx().set_key_test_first.to_string())
                }
            };
            let go = Btn::new(try_label, try_tip).enabled(!running && typed && !locked);
            let add = Btn::new(text::tx().set_add, add_tip)
                .kind(BtnKind::Primary)
                .enabled(addable);
            // Right-to-left puts the first one at the edge: Ekle goes first.
            if rtl {
                *add_now |= add.show(ui, t).clicked();
                *try_now |= go.show(ui, t).clicked();
            } else {
                *try_now |= go.show(ui, t).clicked();
                *add_now |= add.show(ui, t).clicked();
            }
        };
        ui.add_enabled_ui(!locked, |ui| {
            if stacked {
                edit = Some(secret_field(
                    ui,
                    t,
                    &mut self.key,
                    text::tx().set_key_hint,
                    vec2(w, FIELD_H),
                    field_tip,
                ));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    buttons(ui, &mut try_now, &mut add_now, false);
                });
            } else {
                ui.allocate_ui_with_layout(
                    vec2(w, FIELD_H),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        buttons(ui, &mut try_now, &mut add_now, true);
                        edit = Some(secret_field(
                            ui,
                            t,
                            &mut self.key,
                            text::tx().set_key_hint,
                            vec2(ui.available_width(), FIELD_H),
                            field_tip,
                        ));
                    },
                );
            }
        });
        let Some(edit) = edit else { return };
        if edit.changed() {
            self.key_test = KeyTest::Idle;
            self.note = None;
        }
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if (try_now || enter) && !running && typed && !locked {
            let key = self.key.trim().to_string();
            self.key_test = KeyTest::Running(spawn(ctx, async move {
                connect::test_gemini(&key, GEMINI_BASE).await
            }));
        }
        if add_now {
            let key = self.key.trim().to_string();
            if self.edit_engines(|e| add_gemini_key(e, &key)) {
                // The key leaves memory once it is saved.
                self.key.clear();
                self.key_test = KeyTest::Idle;
            }
        }
        match &self.key_test {
            KeyTest::Done(Ok(())) => {
                ui.add_space(8.0);
                ui.label(text::help(text::tx().first_key_ok).color(t.text));
            }
            KeyTest::Done(Err(e)) => {
                ui.add_space(8.0);
                ui.label(text::help(e.to_string()).color(t.danger));
                if *e == ConnectError::Network {
                    ui.label(text::help(text::tx().set_key_unchecked).color(t.text2));
                }
            }
            _ => {}
        }
    }

    pub(super) fn probe_ollama(&mut self, ctx: &egui::Context) {
        let root = self.url.trim().trim_end_matches('/').to_string();
        if !valid_ollama_url(&root) {
            self.ollama = Ollama::Failed;
            return;
        }
        self.ollama = Ollama::Checking(spawn(
            ctx,
            async move { connect::ollama_models(&root).await },
        ));
    }

    fn ollama_card(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, t: &Tokens, locked: bool) {
        card_header(
            ui,
            t,
            text::tx().set_ollama_title,
            text::tx().set_ollama_help,
        );
        if matches!(self.ollama, Ollama::Idle) {
            self.probe_ollama(ctx);
        }
        let root = self.url.trim().trim_end_matches('/').to_string();
        let valid = valid_ollama_url(&root);
        let checking = matches!(self.ollama, Ollama::Checking(_));
        let (kind, label) = match &self.ollama {
            _ if !valid => (
                StatusKind::Failed,
                text::tx().set_ollama_notfound.to_string(),
            ),
            Ollama::Idle | Ollama::Checking(_) => (
                StatusKind::Neutral,
                text::tx().first_local_checking.to_string(),
            ),
            Ollama::Failed => (
                StatusKind::Failed,
                text::tx().set_ollama_notfound.to_string(),
            ),
            Ollama::Found(m) => (StatusKind::Ready, text::set_found_n(m.len())),
        };
        let stacked = ui.ctx().screen_rect().width() < 900.0;
        let mut rescan = false;
        let mut enter = false;
        // No top padding: the header's own bottom space is the gap.
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 20,
                right: 20,
                top: 0,
                bottom: 14,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let w = ui.available_width();
                let url_tip = tip(text::tx().set_ollama_url, text::tx().set_ollama_url_tip);
                let btn = |ui: &mut egui::Ui| {
                    let tp = tip(text::tx().set_rescan, text::tx().set_rescan_tip);
                    Btn::new(text::tx().set_rescan, tp)
                        .icon(ph::ARROWS_CLOCKWISE)
                        .enabled(!checking)
                        .show(ui, t)
                        .clicked()
                };
                if stacked {
                    let r = field(
                        ui,
                        t,
                        &mut self.url,
                        text::tx().set_ollama_url,
                        None,
                        vec2(w, FIELD_H),
                        url_tip,
                    );
                    enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        status_chip(ui, t, kind, &label);
                        rescan = btn(ui);
                    });
                } else {
                    ui.allocate_ui_with_layout(
                        vec2(w, FIELD_H),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            rescan = btn(ui);
                            status_chip(ui, t, kind, &label);
                            let r = field(
                                ui,
                                t,
                                &mut self.url,
                                text::tx().set_ollama_url,
                                None,
                                vec2(ui.available_width(), FIELD_H),
                                url_tip,
                            );
                            enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        },
                    );
                }
            });
        if (rescan || enter) && !checking {
            self.probe_ollama(ctx);
        }
        let root = self.url.trim().trim_end_matches('/').to_string();
        if !valid_ollama_url(&root) {
            card_pad(ui, t, true, |ui| {
                ui.label(text::help(text::tx().set_ollama_bad_url).color(t.danger));
            });
            return;
        }
        let (from, to) = (self.cfg.source_lang.clone(), self.cfg.target_lang.clone());
        match &self.ollama {
            Ollama::Idle | Ollama::Checking(_) => {}
            Ollama::Failed => {
                card_pad(ui, t, true, |ui| {
                    ui.label(text::help(text::tx().first_local_none).color(t.text2));
                });
            }
            Ollama::Found(models) if models.is_empty() => {
                card_pad(ui, t, true, |ui| {
                    ui.label(text::help(text::tx().first_local_empty).color(t.text2));
                });
            }
            Ollama::Found(models) => {
                let models = models.clone();
                for m in models {
                    let used = self
                        .cfg
                        .engines
                        .iter()
                        .position(|e| is_ollama_for(e, &root) && e.models.contains(&m));
                    let detail = quality_label(EngineKind::OpenaiCompat, &m, &from, &to)
                        .unwrap_or_else(|| text::tx().set_unmeasured.to_string());
                    let icon_c = if used.is_some() { t.accent } else { t.text2 };
                    list_row(ui, t, ph::CPU, icon_c, &m, &detail, |ui| match used {
                        Some(ei) => {
                            let mi = self.cfg.engines[ei].models.iter().position(|x| *x == m);
                            if let Some(mi) = mi {
                                let tp = tip(text::tx().set_remove, text::tx().set_tip_unuse);
                                if IconBtn::new(ph::X, tp)
                                    .small()
                                    .enabled(!locked)
                                    .show(ui, t)
                                    .clicked()
                                {
                                    self.edit_engines(|e| {
                                        remove_model(e, ei, mi);
                                        Ok(())
                                    });
                                }
                            }
                            ui.label(
                                RichText::new(text::tx().set_ollama_used)
                                    .font(medium(14.0))
                                    .color(t.accent),
                            );
                            ui.label(
                                RichText::new(ph::CHECK)
                                    .font(icon_font(14.0))
                                    .color(t.accent),
                            );
                        }
                        None => {
                            let tp = tip(text::tx().set_ollama_use, text::tx().set_tip_use);
                            if Btn::new(text::tx().set_ollama_use, tp)
                                .enabled(!locked)
                                .show(ui, t)
                                .clicked()
                            {
                                let (r, m) = (root.clone(), m.clone());
                                self.edit_engines(|e| add_ollama_model(e, &r, &m));
                            }
                        }
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::ModelUsage;

    fn report(models: Vec<ModelUsage>) -> UsageReport {
        UsageReport {
            schema: 1,
            day: String::new(),
            now_unix: 0,
            resets_at_unix: 0,
            resets_in_secs: 0,
            local_counter_only: true,
            models,
            quality_pair: String::new(),
        }
    }

    fn usage(key: &str, used: Option<u32>, exhausted: bool) -> ModelUsage {
        ModelUsage {
            engine: "gemini".into(),
            profile: "cloud".into(),
            model: "m".into(),
            key: key_hash(key),
            used,
            rpd: None,
            rpm: None,
            remaining: None,
            exhausted,
            quality: None,
        }
    }

    #[test]
    fn key_usage_sums_the_models_of_one_key_only() {
        let r = report(vec![
            usage("K1", Some(5), false),
            usage("K1", Some(7), false),
            usage("K2", Some(100), false),
        ]);
        assert_eq!(key_usage(Some(&r), "K1"), (Some(12), false));
        assert_eq!(key_usage(Some(&r), "K3"), (None, false));
        assert_eq!(key_usage(None, "K1"), (None, false));
        let r = report(vec![usage("K1", None, true)]);
        assert_eq!(key_usage(Some(&r), "K1"), (None, true));
    }

    #[test]
    fn key_status_says_only_what_the_counter_knows() {
        let _g = crate::i18n::test_lock(crate::i18n::Lang::Tr);
        assert_eq!(text::set_key_status(Some(88), false), "Bugün 88 istek");
        assert_eq!(text::set_key_status(Some(0), false), "Bugün istek yok");
        assert_eq!(text::set_key_status(None, false), "Bugün istek yok");
        assert_eq!(text::set_key_status(None, true), "Günlük hak doldu");
        drop(_g);
        let _g = crate::i18n::test_lock(crate::i18n::Lang::En);
        assert_eq!(text::set_key_status(Some(1), false), "1 request today");
        assert_eq!(text::set_key_status(Some(88), false), "88 requests today");
        assert_eq!(text::set_found_n(1), "Found · 1 model");
        assert_eq!(text::set_found_n(3), "Found · 3 models");
    }
}
