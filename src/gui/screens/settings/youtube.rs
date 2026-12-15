//! YouTube session: the browsers found on this computer grouped by browser
//! (radio, initial, name, status chip, family and profile, Test / Profile
//! menu), the "Not in the list?" folder, a cookies.txt path and Off
//! (figma 13-358). Picking a row saves it at once; the trial ("Dene") is one
//! short yt-dlp request on its own thread. Cookie files are never opened and
//! no profile path is shown.

use std::time::SystemTime;

use eframe::egui::{self, Align, Id, Layout, Rect, Sense, Stroke, UiBuilder, pos2, vec2};

use super::{SettingsScreen, card, card_header, ordered, regular, tip};
use crate::gui::text;
use crate::gui::theme::Tokens;
use crate::gui::ui::{
    Btn, Menu, StatusKind, Tip, avatar, avatar_initial, field, medium, mix, radio, status_chip_max,
};
use crate::gui::youtube_ui::{
    self, Attempt, auth_key, file_candidate, group_profiles, label_parts, tried_ago_text,
    untested_tip,
};
use crate::source::auth::{ProbeResult, YoutubeAuth};
use crate::source::browsers::BrowserProfile;

/// Left edges inside a row (figma 13-358): radio, initial, text.
const RADIO_X: f32 = 28.0;
const AVATAR_X: f32 = 52.0;
const AVATAR_SIZE: f32 = 28.0;
const TEXT_X: f32 = 94.0;
const RIGHT_PAD: f32 = 20.0;
const FIELD_H: f32 = 36.0;

struct RowSpec<'a> {
    /// `Some((selected, tip))` draws the radio; `None` leaves the gap.
    radio: Option<(bool, Tip)>,
    avatar: Option<&'a str>,
    title: &'a str,
    chip: Option<(StatusKind, String)>,
    detail: String,
    /// A danger line under the detail (a failed trial, a refused folder).
    error: Option<String>,
    selected: bool,
    enabled: bool,
    /// Width the controls on the right need.
    right_w: f32,
    /// Controls go below the text whatever the width (a narrow window).
    stack_below: bool,
}

/// What a row reports.
#[derive(Default)]
struct RowOut {
    picked: bool,
}

/// One list row: hairline on top, content centred; under ~200 px of text
/// width the controls move below the text.
fn row(
    ui: &mut egui::Ui,
    t: &Tokens,
    key: &str,
    spec: RowSpec,
    controls: impl FnOnce(&mut egui::Ui),
) -> RowOut {
    let w = ui.available_width();
    let side = w - TEXT_X - RIGHT_PAD - spec.right_w - 16.0;
    let stacked = spec.stack_below || side < 200.0;
    let text_w = if stacked {
        w - TEXT_X - RIGHT_PAD
    } else {
        side
    };
    let g_title = ui.fonts(|f| f.layout_no_wrap(spec.title.to_string(), medium(14.0), t.text));
    let g_detail = ui.fonts(|f| f.layout(spec.detail.clone(), regular(13.0), t.text2, text_w));
    let g_err = spec
        .error
        .as_ref()
        .map(|e| ui.fonts(|f| f.layout(e.clone(), regular(13.0), t.danger, text_w)));
    let title_h = if spec.chip.is_some() {
        g_title.size().y.max(27.0)
    } else {
        g_title.size().y
    };
    let text_h =
        title_h + 2.0 + g_detail.size().y + g_err.as_ref().map_or(0.0, |g| 2.0 + g.size().y);
    let ctl_h = 36.0;
    let row_h = if stacked {
        14.0 + text_h + 10.0 + ctl_h + 20.0
    } else {
        (text_h + 28.0).max(66.0)
    };
    let (rect, _) = ui.allocate_exact_size(vec2(w, row_h), Sense::hover());
    let row_id = ui.id().with(("yt-row", key));
    let click = spec
        .radio
        .as_ref()
        .filter(|_| spec.enabled)
        .map(|_| ui.interact(rect, row_id, Sense::click()));
    let p = ui.painter();
    if spec.selected {
        p.rect_filled(rect, 0.0, mix(t.surface, t.accent, 0.1));
    } else if click.as_ref().is_some_and(|c| c.hovered()) {
        p.rect_filled(rect, 0.0, mix(t.surface, t.hover, 0.5));
    }
    p.hline(rect.x_range(), rect.top(), Stroke::new(1.0_f32, t.line));
    let mut out = RowOut::default();
    if let Some((on, tp)) = spec.radio {
        let at = Rect::from_center_size(
            pos2(rect.left() + RADIO_X, rect.center().y),
            vec2(20.0, 20.0),
        );
        let r = ui
            .scope_builder(UiBuilder::new().max_rect(at), |ui| {
                radio(ui, t, on, spec.enabled, tp)
            })
            .inner;
        out.picked |= r.clicked();
    }
    if let Some(c) = &click {
        out.picked |= c.clicked();
    }
    if let Some(name) = spec.avatar {
        let at = Rect::from_center_size(
            pos2(rect.left() + AVATAR_X + AVATAR_SIZE / 2.0, rect.center().y),
            vec2(AVATAR_SIZE, AVATAR_SIZE),
        );
        ui.scope_builder(UiBuilder::new().max_rect(at), |ui| {
            avatar(ui, t, name, None, AVATAR_SIZE);
        });
    }
    // Text block.
    let left = rect.left() + TEXT_X;
    let top = if stacked {
        rect.top() + 14.0
    } else {
        rect.center().y - text_h / 2.0
    };
    let title_pos = pos2(left, top + (title_h - g_title.size().y) / 2.0);
    let title_w = g_title.size().x;
    ui.painter().galley(title_pos, g_title, t.text);
    if let Some((kind, label)) = &spec.chip {
        let x = left + title_w + 10.0;
        let max_w = (rect.right() - RIGHT_PAD - x).max(40.0);
        let at = Rect::from_min_size(pos2(x, top + (title_h - 27.0) / 2.0), vec2(max_w, 27.0));
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(at)
                .layout(Layout::left_to_right(Align::Center)),
            |ui| {
                status_chip_max(ui, t, *kind, label, max_w);
            },
        );
    }
    let mut y = top + title_h + 2.0;
    let h = g_detail.size().y;
    ui.painter().galley(pos2(left, y), g_detail, t.text2);
    y += h;
    if let Some(g) = g_err {
        y += 2.0;
        ui.painter().galley(pos2(left, y), g, t.danger);
    }
    // Controls.
    if stacked {
        let at = Rect::from_min_size(
            pos2(left, rect.bottom() - 20.0 - ctl_h),
            vec2(rect.right() - RIGHT_PAD - left, ctl_h),
        );
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(at)
                .layout(Layout::left_to_right(Align::Center)),
            |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                controls(ui);
            },
        );
    } else {
        let at = Rect::from_min_max(
            pos2(rect.right() - RIGHT_PAD - spec.right_w, rect.top()),
            pos2(rect.right() - RIGHT_PAD, rect.bottom()),
        );
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(at)
                .layout(Layout::right_to_left(Align::Center)),
            |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                controls(ui);
            },
        );
    }
    out
}

/// The chip of a finished trial: "Çalışıyor · 2 dk önce denendi".
fn attempt_chip(a: &Attempt, now: SystemTime) -> (StatusKind, String) {
    let ok = a.result == ProbeResult::Ok;
    let head = if ok {
        text::tx().yt_probe_ok
    } else {
        text::tx().yt_chip_failed
    };
    let kind = if ok {
        StatusKind::Live
    } else {
        StatusKind::Failed
    };
    (kind, format!("{head} · {}", tried_ago_text(now, a.at)))
}

/// The danger line of a trial that did not work.
fn attempt_error(a: &Attempt) -> Option<String> {
    (a.result != ProbeResult::Ok).then(|| youtube_ui::probe_text(&a.result))
}

/// What the page asks the screen to do after drawing.
#[derive(Default)]
struct Act {
    select: Option<YoutubeAuth>,
    test: Option<(String, YoutubeAuth)>,
    add_folder: bool,
    file_error: bool,
}

impl SettingsScreen {
    pub(super) fn youtube(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        let ctx = ui.ctx().clone();
        self.yt.poll(&ctx);
        if self.yt.testing() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        let now = SystemTime::now();
        let locked = self.broken.is_some();
        let saved = self.app.youtube.clone();
        let mut act = Act::default();
        card(ui, t, |ui| {
            let tx = text::tx();
            card_header(ui, t, tx.set_youtube, tx.set_yt_help);
            self.yt_list(ui, t, &saved, locked, now, &mut act);
            self.yt_extra_rows(ui, t, &saved, locked, now, &mut act);
        });
        if act.add_folder {
            act.select = self.yt.add_folder().or(act.select.take());
        }
        if act.file_error {
            self.yt.file_err = Some(text::tx().set_yt_bad_path);
        }
        if let Some((key, a)) = act.test {
            self.yt.start_probe(&ctx, &key, a);
        }
        if let Some(a) = act.select
            && a != saved
            && self.update(|s| {
                s.youtube = a.clone();
                Ok(())
            })
        {
            self.yt.saved(&a);
            self.say(text::tx().set_yt_saved, false);
        }
    }

    fn yt_list(
        &mut self,
        ui: &mut egui::Ui,
        t: &Tokens,
        saved: &YoutubeAuth,
        locked: bool,
        now: SystemTime,
        act: &mut Act,
    ) {
        let tx = text::tx();
        let Some(list) = self.yt.list() else {
            yt_note(ui, t, tx.set_yt_profiles_loading);
            return;
        };
        if list.is_empty() {
            yt_note(ui, t, tx.set_yt_no_profiles);
            return;
        }
        let groups = group_profiles(list);
        yt_note(ui, t, &text::yt_found(groups.len()));
        let mut menu_state = self.yt.menu;
        let mut menu: Option<(usize, Rect)> = None;
        for (gi, g) in groups.iter().enumerate() {
            let chosen = g.profiles.iter().copied().find(|&i| list[i].auth == *saved);
            let shown = chosen.unwrap_or(g.profiles[0]);
            let p: &BrowserProfile = &list[shown];
            let multi = g.profiles.len() > 1;
            let key = p.label.clone();
            let akey = auth_key(&p.auth);
            let profile_name = label_parts(&p.label).1;
            let detail = if multi && chosen.is_none() {
                text::yt_detail_count(youtube_ui::family_name(p.family), g.profiles.len())
            } else if profile_name.is_empty() {
                youtube_ui::family_name(p.family).to_string()
            } else {
                text::yt_detail_profile(youtube_ui::family_name(p.family), profile_name)
            };
            let attempt = self.yt.attempt(&akey);
            let testing = self.yt.testing_key(&akey);
            let chip = if testing {
                Some((StatusKind::Neutral, tx.set_yt_testing.to_string()))
            } else {
                attempt.map(|a| attempt_chip(a, now))
            };
            let tried_ok = attempt.is_some_and(|a| a.result == ProbeResult::Ok);
            let what = untested_tip(p, tried_ok).unwrap_or(tx.set_yt_radio_tip);
            let selected = chosen.is_some();
            let show_profile = !selected || multi;
            let right_w = if selected {
                Btn::width_of(ui, tx.set_yt_test, false)
                    + if multi {
                        8.0 + Btn::width_of(ui, tx.set_yt_profile, true)
                    } else {
                        0.0
                    }
            } else {
                Btn::width_of(ui, tx.set_yt_profile, true)
            };
            let mut open_at: Option<Rect> = None;
            let out = row(
                ui,
                t,
                &key,
                RowSpec {
                    radio: Some((selected, tip(tx.set_yt_radio_name, what))),
                    avatar: Some(&g.name),
                    title: &g.name,
                    chip,
                    detail,
                    error: attempt.and_then(attempt_error),
                    selected,
                    enabled: !locked,
                    right_w,
                    stack_below: false,
                },
                |ui| {
                    for part in ordered(ui, [0, 1]) {
                        if part == 1 {
                            if !selected {
                                continue;
                            }
                            let tp = tip(tx.set_yt_test, tx.set_yt_test_tip);
                            if Btn::new(tx.set_yt_test, tp)
                                .enabled(!locked && !self.yt.testing())
                                .show(ui, t)
                                .clicked()
                            {
                                act.test = Some((akey.clone(), p.auth.clone()));
                            }
                        } else if show_profile {
                            let tp = tip(tx.set_yt_profile_tip_name, tx.set_yt_profile_tip);
                            let r = Btn::new(tx.set_yt_profile, tp)
                                .icon_after(egui_phosphor::regular::CARET_DOWN)
                                .enabled(!locked)
                                .show(ui, t);
                            if r.clicked() {
                                open_at = Some(r.rect);
                            }
                            if menu_state == Some(gi) {
                                menu = Some((gi, r.rect));
                            }
                        }
                    }
                },
            );
            if out.picked && !selected {
                act.select = Some(p.auth.clone());
            }
            if let Some(r) = open_at {
                menu_state = (menu_state != Some(gi)).then_some(gi);
                menu = menu_state.map(|g| (g, r));
            }
        }
        if let Some((gi, anchor)) = menu {
            let mut picked: Option<YoutubeAuth> = None;
            let list = self.yt.list().unwrap_or(&[]);
            let keep = Menu::open(
                ui.ctx(),
                t,
                Id::new("yt-profile-menu"),
                anchor,
                false,
                |m| {
                    for &i in &groups[gi].profiles {
                        let name = label_parts(&list[i].label).1;
                        let name = if name.is_empty() {
                            &groups[gi].name
                        } else {
                            name
                        };
                        let tp = tip(tx.set_yt_profile_tip_name, tx.set_yt_profile_tip);
                        if m.item(None, name, tp, None) {
                            picked = Some(list[i].auth.clone());
                        }
                    }
                },
            );
            if picked.is_some() {
                act.select = picked;
            }
            if !keep {
                menu_state = None;
            }
        }
        self.yt.menu = menu_state;
    }

    /// "Not in the list?", cookies.txt and Off.
    fn yt_extra_rows(
        &mut self,
        ui: &mut egui::Ui,
        t: &Tokens,
        saved: &YoutubeAuth,
        locked: bool,
        now: SystemTime,
        act: &mut Act,
    ) {
        let tx = text::tx();
        let loaded = self.yt.list().is_some();
        let narrow = ui.ctx().screen_rect().width() < 800.0;
        // Not in the list?
        let fw = (ui.available_width() * 0.3).clamp(150.0, 250.0);
        // Both path fields leave room for the widest of their buttons, so
        // they share one left edge and width whatever button is showing.
        let btn_w = [tx.set_yt_add, tx.set_yt_save, tx.set_yt_test]
            .iter()
            .map(|l| Btn::width_of(ui, l, false))
            .fold(0.0_f32, f32::max);
        let folder_err = self.yt.folder_err.map(sentence_case);
        let mut changed = false;
        row(
            ui,
            t,
            "other",
            RowSpec {
                radio: None,
                avatar: None,
                title: tx.set_yt_other_title,
                chip: None,
                detail: tx.set_yt_other_help.to_string(),
                error: folder_err,
                selected: false,
                enabled: !locked,
                right_w: fw + 8.0 + btn_w,
                stack_below: narrow,
            },
            |ui| {
                for part in ordered(ui, [0, 1]) {
                    if part == 1 {
                        let tp = tip(tx.set_yt_add, tx.set_yt_add_tip);
                        let can = !locked && loaded && !self.yt.folder.trim().is_empty();
                        slot(ui, btn_w, |ui| {
                            if Btn::new(tx.set_yt_add, tp)
                                .enabled(can)
                                .show(ui, t)
                                .clicked()
                            {
                                act.add_folder = true;
                            }
                        });
                    } else {
                        let tp = tip(tx.set_yt_folder_name, tx.set_yt_folder_tip);
                        let r = field(
                            ui,
                            t,
                            &mut self.yt.folder,
                            tx.set_yt_folder_hint,
                            None,
                            vec2(fw, FIELD_H),
                            tp,
                        );
                        changed |= r.changed();
                        if ui.layout().main_dir() == egui::Direction::LeftToRight {
                            ui.add_space(8.0);
                        }
                        if r.lost_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Enter))
                            && !locked
                            && loaded
                            && !self.yt.folder.trim().is_empty()
                        {
                            act.add_folder = true;
                        }
                    }
                }
            },
        );
        if changed {
            self.yt.folder_err = None;
        }

        // cookies.txt.
        let file_on = matches!(saved, YoutubeAuth::CookiesFile { .. });
        let file_ok = file_candidate(&self.yt.file_path);
        let dirty = file_ok.as_ref().is_ok_and(|a| a != saved);
        let fkey = file_ok.as_ref().ok().map(auth_key);
        let attempt = fkey.as_deref().and_then(|k| self.yt.attempt(k));
        let chip = if fkey.as_deref().is_some_and(|k| self.yt.testing_key(k)) {
            Some((StatusKind::Neutral, tx.set_yt_testing.to_string()))
        } else {
            attempt.map(|a| attempt_chip(a, now))
        };
        let mut file_err = attempt.and_then(attempt_error);
        if let Some(e) = self.yt.file_err {
            file_err = Some(e.to_string());
        }
        let show_test = file_on && !dirty;
        let right_w = fw + 8.0 + btn_w;
        let mut edited = false;
        let out = row(
            ui,
            t,
            "file",
            RowSpec {
                radio: Some((file_on, tip(tx.set_yt_radio_name, tx.set_yt_file_tip))),
                avatar: None,
                title: tx.set_yt_file_title,
                chip,
                detail: tx.set_yt_file_help.to_string(),
                error: file_err,
                selected: file_on,
                enabled: !locked,
                right_w,
                stack_below: false,
            },
            |ui| {
                for part in ordered(ui, [0, 1]) {
                    if part == 1 {
                        slot(ui, btn_w, |ui| {
                            if dirty {
                                let tp = tip(tx.set_yt_save, tx.set_yt_file_tip);
                                if Btn::new(tx.set_yt_save, tp)
                                    .enabled(!locked)
                                    .show(ui, t)
                                    .clicked()
                                    && let Ok(a) = &file_ok
                                {
                                    act.select = Some(a.clone());
                                }
                            } else if show_test {
                                let tp = tip(tx.set_yt_test, tx.set_yt_test_tip);
                                if Btn::new(tx.set_yt_test, tp)
                                    .enabled(!locked && !self.yt.testing())
                                    .show(ui, t)
                                    .clicked()
                                    && let Ok(a) = &file_ok
                                {
                                    act.test = Some((auth_key(a), a.clone()));
                                }
                            }
                        });
                    } else {
                        let tp = tip(tx.set_yt_file_name, tx.set_yt_file_tip);
                        let r = field(
                            ui,
                            t,
                            &mut self.yt.file_path,
                            tx.set_yt_path_hint,
                            None,
                            vec2(fw, FIELD_H),
                            tp,
                        );
                        edited |= r.changed();
                    }
                }
            },
        );
        if edited {
            self.yt.file_err = None;
        }
        if out.picked && !file_on {
            match file_ok {
                Ok(a) => act.select = Some(a),
                Err(_) => act.file_error = true,
            }
        }

        // Off.
        let off = *saved == YoutubeAuth::Off;
        let out = row(
            ui,
            t,
            "off",
            RowSpec {
                radio: Some((off, tip(tx.set_yt_radio_name, tx.set_yt_off_help))),
                avatar: None,
                title: tx.set_yt_off,
                chip: None,
                detail: tx.set_yt_off_help.to_string(),
                error: None,
                selected: off,
                enabled: !locked,
                right_w: 0.0,
                stack_below: false,
            },
            |_| {},
        );
        if out.picked && !off {
            act.select = Some(YoutubeAuth::Off);
        }
    }
}

/// The refusal texts are clauses ("klasörde …"); the line shows a sentence.
fn sentence_case(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        None => String::new(),
        Some(f) => format!("{}{}", avatar_initial(&f.to_string()), c.as_str()),
    }
}

/// The small grey line above the list ("Bu bilgisayarda bulunanlar (6)").
fn yt_note(ui: &mut egui::Ui, t: &Tokens, s: &str) {
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 20,
            right: 20,
            top: 4,
            bottom: 10,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(text::help(s).color(t.text2));
        });
}

/// A box `w` wide for one button, right-aligned in it (or empty): the field
/// beside it keeps its place whichever button, if any, is showing.
fn slot(ui: &mut egui::Ui, w: f32, add: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(
        vec2(w, FIELD_H),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            // The room is kept even when nothing is drawn in it.
            ui.set_min_size(vec2(w, FIELD_H));
            add(ui);
        },
    );
}
