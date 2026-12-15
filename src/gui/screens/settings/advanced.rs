//! Advanced: `chevren://` link registration, the settings folder and
//! "delete all personal data" (figma 3-1077 / 3-1547 / 6-743).
//!
//! The deletion touches real user files, so it is built to be hard to do by
//! accident: the list comes from `uninstall::plan`, the button works only
//! while [`delete_confirmed`] holds for the typed word, and `uninstall::execute`
//! refuses any target `is_safe_target` rejects. Planning and deleting run on
//! their own threads. When it is done the app ends at once (nothing may write
//! the cache back).

use std::path::Path;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use eframe::egui::{self, Align, Layout, RichText, vec2};
use egui_phosphor::regular as ph;

use super::{SettingsScreen, card, card_header, card_pad, ordered, setting_row, tip};
use crate::gui::launcher;
use crate::gui::text;
use crate::gui::theme::Tokens;
use crate::gui::ui::{Btn, BtnKind, DialogResult, dialog, field};
use crate::uninstall::{self, Item};

/// Whether `input` is the confirmation word of the interface language: the
/// trimmed text equals `delete_word` ("sil" / "delete") after lowercasing,
/// by the Turkish rule (`İ`→`i`, `I`→`ı`) or by the plain one (`I`→`i`, so
/// "SIL" typed on a US keyboard works too).
pub fn delete_confirmed(input: &str) -> bool {
    let word = text::tx().delete_word;
    if input.trim().to_lowercase() == word {
        return true;
    }
    let low: String = input
        .trim()
        .chars()
        .flat_map(|c| match c {
            'İ' => vec!['i'],
            'I' => vec!['ı'],
            c => c.to_lowercase().collect(),
        })
        .collect();
    low == word
}

/// Background work is quiet and the deletion may begin: the session
/// answered its stop, no download is left and the picture worker is idle.
pub fn wipe_may_start(session_stopped: bool, downloads_idle: bool, worker_idle: bool) -> bool {
    session_stopped && downloads_idle && worker_idle
}

/// `/home/me/.config/chevren` as `~/.config/chevren`; other paths unchanged.
pub(super) fn tilde(p: &Path, home: Option<&Path>) -> String {
    match home.and_then(|h| p.strip_prefix(h).ok()) {
        Some(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
        None => p.display().to_string(),
    }
}

/// How far the "delete everything" dialog is.
pub(crate) enum WipeState {
    /// The list is being measured.
    Planning(Receiver<Vec<Item>>),
    Ready(Vec<Item>),
    /// Confirmed: background work (jobs, downloads, picture worker) is being
    /// stopped first, so nothing writes into a folder that is being removed.
    Stopping(Vec<Item>),
    /// The deletion runs; the dialog can no longer be cancelled.
    Running(Receiver<std::io::Result<(usize, bool)>>),
}

impl WipeState {
    /// Confirmed and not over: from here there is no way back either.
    pub(crate) fn is_committed(&self) -> bool {
        matches!(self, WipeState::Stopping(_) | WipeState::Running(_))
    }
}

pub(crate) struct Wipe {
    pub(crate) input: String,
    pub(crate) state: WipeState,
}

impl SettingsScreen {
    pub(super) fn advanced(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        let tx = text::tx();
        card(ui, t, |ui| {
            card_header(ui, t, tx.set_advanced, tx.set_adv_help);
            card_pad(ui, t, true, |ui| self.proto_row(ui, t));
            card_pad(ui, t, true, |ui| self.files_row(ui, t));
            card_pad(ui, t, true, |ui| self.wipe_row(ui, t));
        });
    }

    fn proto_row(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        let tx = text::tx();
        setting_row(ui, t, tx.set_proto, tx.set_proto_help, |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if !cfg!(target_os = "linux") {
                let tp = tip(tx.set_not_available, tx.set_proto_help)
                    .disabled(tx.set_proto_linux_only.to_string());
                Btn::new(tx.set_not_available, tp)
                    .enabled(false)
                    .show(ui, t);
                return;
            }
            let idle = self.proto.is_none();
            // 0 = remove, 1 = register (left to right).
            for part in ordered(ui, [0, 1]) {
                let remove = part == 0;
                let (label, what) = if remove {
                    (tx.set_remove, tx.set_tip_proto_remove)
                } else {
                    (tx.set_proto_save, tx.set_tip_proto_save)
                };
                let mut b = Btn::new(label, tip(label, what)).enabled(idle);
                if !remove {
                    b = b.kind(BtnKind::Primary);
                }
                if b.show(ui, t).clicked() {
                    self.start_proto(ui.ctx(), remove);
                }
            }
        });
    }

    /// `chevren setup [--remove]` off the UI thread.
    fn start_proto(&mut self, ctx: &egui::Context, remove: bool) {
        let (tx, rx) = mpsc::channel();
        let c = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::setup::run_setup(false, remove));
            c.request_repaint();
        });
        self.proto = Some((remove, rx));
    }

    pub(super) fn poll_proto(&mut self) {
        let Some((remove, rx)) = &self.proto else {
            return;
        };
        let remove = *remove;
        match rx.try_recv() {
            Ok(Ok(())) => {
                self.proto = None;
                let m = if remove {
                    text::tx().set_proto_removed
                } else {
                    text::tx().set_proto_saved
                };
                self.say(m, false);
            }
            Ok(Err(_)) | Err(TryRecvError::Disconnected) => {
                self.proto = None;
                self.say(text::tx().set_action_failed, true);
            }
            Err(TryRecvError::Empty) => {}
        }
    }

    fn files_row(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        let tx = text::tx();
        let dir = self.app_path.parent().map(Path::to_path_buf);
        let home = directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf());
        let shown = tilde(&self.app_path, home.as_deref());
        setting_row(ui, t, tx.set_files, &shown, |ui| {
            let tp = tip(tx.set_cache_open, tx.set_tip_files_open);
            if Btn::new(tx.set_cache_open, tp)
                .icon(ph::FOLDER_OPEN)
                .show(ui, t)
                .clicked()
                && let Some(d) = &dir
            {
                let _ = std::fs::create_dir_all(d);
                if launcher::open_folder(d).is_err() {
                    self.say(tx.set_action_failed, true);
                }
            }
        });
    }

    fn wipe_row(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        let tx = text::tx();
        setting_row(ui, t, tx.set_wipe, tx.set_wipe_help, |ui| {
            let tp = tip(tx.set_wipe_btn, tx.set_tip_wipe);
            let enabled = self.wipe.is_none() && self.locations.is_some();
            if Btn::new(tx.set_wipe_btn, tp)
                .kind(BtnKind::Danger)
                .enabled(enabled)
                .show(ui, t)
                .clicked()
            {
                self.open_wipe(ui.ctx());
            }
        });
    }

    /// Opens the dialog and measures what would go (in the background).
    pub(crate) fn open_wipe(&mut self, ctx: &egui::Context) {
        let Some(locs) = self.locations.clone() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let c = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(uninstall::plan(&locs));
            c.request_repaint();
        });
        self.wipe = Some(Wipe {
            input: String::new(),
            state: WipeState::Planning(rx),
        });
    }

    /// Starts the deletion. Refuses unless the typed word is right, the list
    /// is known and every target passes the path guard. `true` when it started.
    pub(crate) fn confirm_wipe(&mut self) -> bool {
        if self.locations.is_none() {
            return false;
        }
        let Some(w) = &mut self.wipe else {
            return false;
        };
        if !delete_confirmed(&w.input) {
            return false;
        }
        let WipeState::Ready(items) = &mut w.state else {
            return false;
        };
        if items.is_empty() || !items.iter().all(|i| uninstall::is_safe_target(&i.path)) {
            return false;
        }
        let items = std::mem::take(items);
        w.state = WipeState::Stopping(items);
        self.wipe_stop_request = true;
        true
    }

    /// The window must now stop jobs, downloads and the picture worker.
    pub(crate) fn take_wipe_stop_request(&mut self) -> bool {
        std::mem::take(&mut self.wipe_stop_request)
    }

    /// Everything else is quiet: the deletion starts.
    pub(crate) fn wipe_stopped(&mut self) {
        let Some(locs) = self.locations.clone() else {
            return;
        };
        let Some(w) = &mut self.wipe else {
            return;
        };
        let WipeState::Stopping(items) = &mut w.state else {
            return;
        };
        let items = std::mem::take(items);
        let (tx, rx) = mpsc::channel();
        w.state = WipeState::Running(rx);
        std::thread::spawn(move || {
            let _ = tx.send(uninstall::execute(&locs, &items));
        });
    }

    /// Waiting for the background work to stop.
    pub(crate) fn wipe_stopping(&self) -> bool {
        self.wipe
            .as_ref()
            .is_some_and(|w| matches!(w.state, WipeState::Stopping(_)))
    }

    /// The deletion failed after work was stopped: the window lets it go on.
    pub(crate) fn take_wipe_failed(&mut self) -> bool {
        std::mem::take(&mut self.wipe_failed)
    }

    /// Leaving the page (sidebar, shortcut) must wait until the deletion
    /// ended: only this page polls it, and its end closes the program.
    pub(crate) fn blocks_leaving(&self) -> bool {
        self.wipe.as_ref().is_some_and(|w| w.state.is_committed())
    }

    /// Polls the deletion without the page being drawn; true once it ended
    /// well (the program should close).
    pub(crate) fn poll_wipe_end(&mut self, ctx: &egui::Context) -> bool {
        self.poll_wipe(ctx);
        self.wiped
    }

    pub(super) fn poll_wipe(&mut self, ctx: &egui::Context) {
        let Some(w) = &mut self.wipe else {
            return;
        };
        match &w.state {
            WipeState::Planning(rx) => match rx.try_recv() {
                Ok(items) => w.state = WipeState::Ready(items),
                Err(TryRecvError::Disconnected) => w.state = WipeState::Ready(Vec::new()),
                Err(TryRecvError::Empty) => {}
            },
            WipeState::Running(rx) => match rx.try_recv() {
                Ok(r) => self.wipe_done(r.map(|_| ())),
                Err(TryRecvError::Disconnected) => {
                    self.wipe_done(Err(std::io::Error::other("worker ended")));
                }
                Err(TryRecvError::Empty) => ctx.request_repaint(),
            },
            WipeState::Ready(_) | WipeState::Stopping(_) => {}
        }
    }

    /// The deletion ended: success asks the window to quit, failure says so.
    pub(crate) fn wipe_done(&mut self, r: std::io::Result<()>) {
        self.wipe = None;
        match r {
            Ok(()) => self.wiped = true,
            Err(_) => {
                self.wipe_failed = true;
                self.say(text::tx().set_action_failed, true);
            }
        }
    }

    /// Snapshot state: the dialog open with a ready list and nothing typed.
    #[cfg(all(test, feature = "ui-snapshots"))]
    pub(crate) fn wipe_for_snapshot(&mut self, items: Vec<Item>) {
        self.wipe = Some(Wipe {
            input: String::new(),
            state: WipeState::Ready(items),
        });
    }

    pub(super) fn wipe_dialog(&mut self, ctx: &egui::Context, t: &Tokens) {
        let Some(w) = &mut self.wipe else {
            return;
        };
        let tx = text::tx();
        let mut start = false;
        let mut cancel = false;
        let res = dialog(
            ctx,
            t,
            egui::Id::new("confirm-wipe"),
            tx.set_wipe_title,
            |ui| {
                ui.label(RichText::new(tx.set_wipe_body).color(t.text2));
                ui.add_space(12.0);
                let ready = match &w.state {
                    WipeState::Planning(_) => {
                        ui.label(text::help(tx.set_cache_measuring).color(t.text2));
                        false
                    }
                    WipeState::Ready(items) if items.is_empty() => {
                        ui.label(text::help(tx.set_wipe_none).color(t.text2));
                        false
                    }
                    WipeState::Ready(items) => {
                        for it in items {
                            wipe_item(ui, t, it);
                        }
                        true
                    }
                    WipeState::Stopping(_) | WipeState::Running(_) => {
                        ui.label(text::help(tx.set_wipe_running).color(t.text2));
                        return None;
                    }
                };
                ui.add_space(16.0);
                if ready {
                    ui.label(text::help(text::wipe_prompt()).color(t.text2));
                    ui.add_space(8.0);
                    let tp = tip(tx.set_wipe_title, tx.set_tip_wipe_field);
                    field(
                        ui,
                        t,
                        &mut w.input,
                        tx.set_wipe_field_hint,
                        None,
                        vec2(ui.available_width(), 40.0),
                        tp,
                    );
                    ui.add_space(16.0);
                }
                let armed = ready && delete_confirmed(&w.input);
                let mut out = None;
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let mut tp = tip(tx.set_wipe_confirm, tx.set_tip_wipe_confirm);
                    if !armed {
                        tp = tp.disabled(tx.set_tip_wipe_locked.to_string());
                    }
                    if Btn::new(tx.set_wipe_confirm, tp)
                        .kind(BtnKind::Danger)
                        .enabled(armed)
                        .show(ui, t)
                        .clicked()
                    {
                        start = true;
                    }
                    if Btn::new(tx.cancel, tip(tx.cancel, tx.set_tip_cancel))
                        .show(ui, t)
                        .clicked()
                    {
                        out = Some(DialogResult::Cancel);
                    }
                });
                out
            },
        );
        if res == Some(DialogResult::Cancel) {
            cancel = true;
        }
        if start {
            // The gate is checked again inside; a refusal leaves the dialog open.
            if !self.confirm_wipe() {
                self.say(tx.set_action_failed, true);
            }
        } else if cancel && !self.wipe.as_ref().is_some_and(|w| w.state.is_committed()) {
            self.wipe = None;
        }
    }
}

/// One line of the list: plain name left, size right.
fn wipe_item(ui: &mut egui::Ui, t: &Tokens, it: &Item) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(text::wipe_label(it.label)).color(t.text));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(uninstall::human_size(it.bytes)).color(t.text2));
        });
    });
    ui.add_space(4.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Lang, test_lock};
    use crate::setup::{DESKTOP_FILE, SERVICE_FILE};
    use crate::uninstall::Locations;
    use std::path::PathBuf;

    #[test]
    fn wipe_running_blocks_leaving() {
        let (_tx, rx) = mpsc::channel();
        let (_ptx, prx) = mpsc::channel::<Vec<Item>>();
        assert!(WipeState::Running(rx).is_committed());
        assert!(WipeState::Stopping(Vec::new()).is_committed());
        assert!(!WipeState::Planning(prx).is_committed());
        assert!(!WipeState::Ready(Vec::new()).is_committed());
    }

    #[test]
    fn delete_confirm_word_rules() {
        {
            let _g = test_lock(Lang::Tr);
            assert!(delete_confirmed("sil"));
            assert!(delete_confirmed(" SİL "));
            assert!(delete_confirmed("SIL"));
            assert!(delete_confirmed("Sil"));
            assert!(!delete_confirmed("si"));
            assert!(!delete_confirmed(""));
            assert!(!delete_confirmed("silx"));
            assert!(!delete_confirmed("delete"));
            // Both lowercasings count: "SİL" (Turkish keyboard) and "SIL"
            // (US keyboard); the dotless "sıl" is a different word.
            assert!(!delete_confirmed("sıl"));
        }
        let _g = test_lock(Lang::En);
        assert!(delete_confirmed("DELETE"));
        assert!(delete_confirmed("  Delete\n"));
        assert!(!delete_confirmed("sil"));
    }

    fn locs(root: &Path) -> Locations {
        Locations {
            cache: root.join("cache/chevren"),
            data: root.join("data/chevren"),
            config: root.join("config/chevren"),
            desktop_dir: root.join("data/applications"),
            service_dir: root.join("config/systemd/user"),
            mimeapps: root.join("config/mimeapps.list"),
        }
    }

    fn put(p: &Path, n: usize) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, vec![b'x'; n]).unwrap();
    }

    fn page(root: &Path) -> SettingsScreen {
        let mut s = SettingsScreen::with_dirs(
            root.join("config/chevren/config.toml"),
            root.join("cache/chevren"),
            root.join("data/chevren/models"),
        );
        s.locations = Some(locs(root));
        s
    }

    #[test]
    fn uninstall_targets_stay_guarded() {
        // The real locations are only looked at as paths, never read or deleted.
        if let Some(l) = Locations::from_env() {
            for p in [
                &l.cache,
                &l.data,
                &l.config,
                &l.desktop_dir.join(DESKTOP_FILE),
                &l.service_dir.join(SERVICE_FILE),
            ] {
                assert!(uninstall::is_safe_target(p), "{}", p.display());
            }
        }
        let t = tempfile::tempdir().unwrap();
        let l = locs(t.path());
        put(&l.cache.join("v/a.srt"), 5);
        put(&l.data.join("models/m.bin"), 5);
        put(&l.config.join("app.toml"), 5);
        put(&l.desktop_dir.join(DESKTOP_FILE), 5);
        put(&l.service_dir.join(SERVICE_FILE), 5);
        let items = uninstall::plan(&l);
        assert_eq!(items.len(), 5);
        for it in &items {
            assert!(uninstall::is_safe_target(&it.path), "{}", it.path.display());
        }
        // The page's own guard turns an unsafe list down.
        assert!(!uninstall::is_safe_target(t.path()));
    }

    #[test]
    fn nothing_is_deleted_until_the_word_is_typed_and_the_list_is_known() {
        let _g = test_lock(Lang::Tr);
        let t = tempfile::tempdir().unwrap();
        let l = locs(t.path());
        put(&l.cache.join("v/a.srt"), 100);
        let mut p = page(t.path());
        let ctx = egui::Context::default();
        p.open_wipe(&ctx);
        // Still measuring: even the right word starts nothing.
        p.wipe.as_mut().unwrap().input = "sil".into();
        assert!(!p.confirm_wipe());
        // The list arrives (taken straight from `plan`, no thread timing).
        p.wipe.as_mut().unwrap().state = WipeState::Ready(uninstall::plan(&l));
        for wrong in ["", "si", "delete", "sıl"] {
            p.wipe.as_mut().unwrap().input = wrong.into();
            assert!(!p.confirm_wipe(), "{wrong:?}");
        }
        assert!(l.cache.exists());
        p.wipe.as_mut().unwrap().input = " SİL ".into();
        assert!(p.confirm_wipe());
        // Confirmed, but nothing is removed until the background work is quiet.
        assert!(p.take_wipe_stop_request() && p.wipe_stopping() && p.blocks_leaving());
        assert!(l.cache.exists());
        p.wipe_stopped();
        let WipeState::Running(rx) = &p.wipe.as_ref().unwrap().state else {
            panic!("not running");
        };
        // The worker's answer, awaited without any sleep.
        let r = rx.recv().unwrap();
        assert!(r.is_ok());
        p.wipe_done(r.map(|_| ()));
        assert!(p.wiped && p.wipe.is_none());
        assert!(!l.cache.exists());
    }

    #[test]
    fn an_empty_or_unsafe_list_cannot_be_confirmed() {
        let _g = test_lock(Lang::En);
        let t = tempfile::tempdir().unwrap();
        let mut p = page(t.path());
        let ctx = egui::Context::default();
        p.open_wipe(&ctx);
        let w = p.wipe.as_mut().unwrap();
        w.input = "delete".into();
        w.state = WipeState::Ready(Vec::new());
        assert!(!p.confirm_wipe());
        // A path outside chevren's folders is refused before anything runs.
        let victim = t.path().join("precious");
        put(&victim.join("x"), 1);
        let w = p.wipe.as_mut().unwrap();
        w.state = WipeState::Ready(vec![Item {
            label: "cache",
            path: victim.clone(),
            bytes: 1,
        }]);
        assert!(!p.confirm_wipe());
        assert!(victim.join("x").exists());
    }

    #[test]
    fn a_page_without_locations_cannot_open_the_dialog() {
        let t = tempfile::tempdir().unwrap();
        let mut p = SettingsScreen::with_dirs(
            t.path().join("chevren/config.toml"),
            t.path().join("chevren/cache"),
            t.path().join("chevren/models"),
        );
        p.open_wipe(&egui::Context::default());
        assert!(p.wipe.is_none());
        assert!(!p.confirm_wipe());
    }

    #[test]
    fn a_failed_deletion_keeps_the_app_open_and_says_so() {
        let t = tempfile::tempdir().unwrap();
        let mut p = page(t.path());
        p.wipe_done(Err(std::io::Error::other("x")));
        assert!(!p.wiped);
        assert!(p.note.as_ref().is_some_and(|(_, e)| *e));
    }

    #[test]
    fn home_is_shown_as_a_tilde() {
        let home = PathBuf::from("/home/u");
        assert_eq!(
            tilde(Path::new("/home/u/.config/chevren/app.toml"), Some(&home)),
            "~/.config/chevren/app.toml"
        );
        assert_eq!(
            tilde(Path::new("/etc/chevren/app.toml"), Some(&home)),
            "/etc/chevren/app.toml"
        );
        assert_eq!(tilde(Path::new("/x"), None), "/x");
    }

    #[test]
    fn the_dialog_draws_in_both_languages_at_three_widths() {
        use eframe::egui::{pos2, vec2};
        for l in [Lang::Tr, Lang::En] {
            let _g = test_lock(l);
            for w in [1900.0_f32, 1100.0, 700.0] {
                let t = tempfile::tempdir().unwrap();
                let mut p = page(t.path());
                p.wipe = Some(Wipe {
                    input: "x".into(),
                    state: WipeState::Ready(vec![Item {
                        label: "cache",
                        path: t.path().join("cache/chevren"),
                        bytes: 2048,
                    }]),
                });
                let ctx = egui::Context::default();
                let tk = Tokens::dark();
                crate::gui::theme::install(&ctx, &tk, true);
                for _ in 0..2 {
                    let raw = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(pos2(0., 0.), vec2(w, 700.))),
                        ..Default::default()
                    };
                    let _ = ctx.run(raw, |ctx| p.wipe_dialog(ctx, &tk));
                }
                assert!(p.wipe.is_some());
            }
        }
    }

    #[test]
    fn esc_cannot_leave_while_the_deletion_runs() {
        use eframe::egui::{pos2, vec2};
        let _g = test_lock(Lang::En);
        let t = tempfile::tempdir().unwrap();
        let mut p = page(t.path());
        let (_tx, rx) = mpsc::channel();
        p.wipe = Some(Wipe {
            input: "delete".into(),
            state: WipeState::Running(rx),
        });
        let ctx = egui::Context::default();
        let tk = Tokens::dark();
        crate::gui::theme::install(&ctx, &tk, true);
        let mut dl = super::super::Downloads::default();
        let probe = super::super::HardwareProbe::default();
        let mut out = None;
        for i in 0..3 {
            let mut raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(pos2(0., 0.), vec2(1100., 700.))),
                ..Default::default()
            };
            if i == 2 {
                raw.events.push(egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                });
            }
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let mut sc = super::super::SettingsCtx {
                        downloads: &mut dl,
                        usage: None,
                        hardware: &probe,
                    };
                    out = p.show(ui, &tk, &mut sc);
                });
            });
        }
        assert!(out.is_none());
        assert!(matches!(
            p.wipe.as_ref().map(|w| &w.state),
            Some(WipeState::Running(_))
        ));
    }

    #[test]
    fn the_wipe_waits_for_every_writer() {
        // session, downloads, picture worker: all three must be quiet.
        for (a, b, c) in [
            (false, true, true),
            (true, false, true),
            (true, true, false),
            (false, false, false),
        ] {
            assert!(!wipe_may_start(a, b, c), "{a} {b} {c}");
        }
        assert!(wipe_may_start(true, true, true));
    }

    #[test]
    fn a_failed_wipe_lets_the_stopped_work_go_on() {
        let _g = test_lock(Lang::Tr);
        let t = tempfile::tempdir().unwrap();
        let mut p = page(t.path());
        assert!(!p.take_wipe_failed());
        p.wipe_done(Err(std::io::Error::other("x")));
        assert!(p.take_wipe_failed());
        assert!(!p.take_wipe_failed());
    }
}
