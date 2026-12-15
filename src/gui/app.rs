//! eframe application shell: the window, the embedded player and the
//! translation session. The launcher and settings screens come on top of this.

use std::process::ExitCode;
use std::sync::mpsc;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use eframe::{egui, egui_glow, glow};

use super::first_run;
use super::keymap::{self, Action};
use super::launcher::{self, Launcher};
use super::mpv_ffi::MpvLib;
use super::player_ui::{Cmd, Env, Media, PlayerUi, models_from_config, overlay_ass};
use super::screens::first_run::{FirstRun, Outcome};
use super::screens::jobs as jobs_screen;
use super::screens::library::{self, LibraryAction};
use super::screens::quota as quota_screen;
use super::screens::settings::{self, SettingsAction, SettingsCtx, SettingsScreen};
use super::session::{Command, JobView, PlayerCommand, Session, embedded_deps, gui_socket_path};
use super::shell::{self, QuotaSummary, Route, ShellState};
use super::single::{self, Forwarded, Listen};
use super::video::EmbeddedMpv;
use super::youtube_ui::{Answer, SignInFlow, accept_sign_in, decline_sign_in, save_in_background};
use super::{socket, text, theme};
use crate::app::Deps;
use crate::app_settings::{AppSettings, Theme};
use crate::cache::{Cache, JobState};
use crate::config::{Config, SubtitleStyle, mpv_color};
use crate::events::RunEvent;
use crate::messages;
use crate::subtitle_overrides::{SubtitleOverrides, merged_style};

/// mpv's `sub-margin-y` and `sub-font-size` for `style` in a window of `dims`,
/// the subtitle held clear of the chrome while it shows.
fn detached_props(
    style: &SubtitleStyle,
    dims: Option<crate::player::mpv::Dims>,
    chrome_up: bool,
    extra_lift: u32,
) -> [(&'static str, f64); 2] {
    let placed = crate::player::mpv::place_lifted(style, dims, chrome_up, extra_lift);
    [
        ("sub-margin-y", f64::from(placed.mpv_margin)),
        ("sub-font-size", f64::from(placed.style.font_size)),
    ]
}

/// Whether the window's buffer swap waits for the display.
///
/// Not on Wayland: there a vsync'd swap waits for the compositor's frame
/// callback, and a hidden window (another workspace, scrolled off) gets none.
/// The NVIDIA EGL driver then blocks the UI thread inside `eglSwapBuffers`,
/// reading only its own event queue, so the compositor's pings go unanswered
/// and it reports the app as not responding. Frames are paced by the video
/// (mpv's update callback) and egui's repaint requests instead.
fn waits_for_vsync(wayland: bool) -> bool {
    !wayland
}

/// The window runs on Wayland (winit picks Wayland whenever it is there).
fn on_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|d| !d.is_empty())
        || std::env::var_os("WAYLAND_SOCKET").is_some()
}

/// The volume (percent) after a step of `step` from `before`, as mpv clamps it
/// (`volume-max` is 130 by default); `None` while the volume is not known.
fn volume_after(before: Option<f64>, step: f64) -> Option<u32> {
    before.map(|v| (v + step).clamp(0.0, 130.0).round() as u32)
}

/// How often the model box's quota numbers are read again.
const MODEL_ROWS_EVERY: Duration = Duration::from_secs(10);

/// The model box's rows for a direction, with today's requests left.
fn model_rows(cfg: &Config, from: &str, to: &str) -> Vec<super::player_ui::ModelRow> {
    use crate::translate::limit::{Ledger, now_unix};
    let ledger = Ledger::new(Some(
        Cache::default_root().join(crate::translate::chain::USAGE_FILE),
    ));
    let usage = crate::usage::build_report(&cfg.engines, &ledger, now_unix());
    models_from_config(cfg, from, to, Some(&usage))
}

/// Today's usage of every model, with the measured quality for the pair.
fn usage_report(cfg: &Config) -> crate::usage::UsageReport {
    use crate::translate::limit::{Ledger, now_unix};
    let ledger = Ledger::new(Some(
        Cache::default_root().join(crate::translate::chain::USAGE_FILE),
    ));
    let mut usage = crate::usage::build_report(&cfg.engines, &ledger, now_unix());
    crate::usage::attach_quality(&mut usage, &cfg.source_lang, &cfg.target_lang);
    usage
}

/// The first model's quota for the sidebar footer; `None` when unknown.
fn quota_summary(usage: &crate::usage::UsageReport) -> Option<QuotaSummary> {
    let m = usage.models.first()?;
    Some(QuotaSummary {
        model: m.model.clone(),
        left: m.remaining,
        total: m.rpd,
    })
}

/// How the video is shown.
enum Playback {
    /// libmpv inside this window.
    Embedded(Arc<EmbeddedMpv>),
    /// libmpv is missing (Linux): the run starts an ordinary mpv window.
    External,
    /// No player on this platform (Windows).
    Unsupported,
}

struct GuiApp {
    playback: Playback,
    session: Option<Session>,
    /// Playhead generation of the file now playing in the embedded player.
    generation: Option<u64>,
    forwarded: mpsc::Receiver<Forwarded>,
    _single: Option<single::Guard>,
    tokens: theme::Tokens,
    launcher: Launcher,
    /// Shown instead of the launcher until a way to translate is set (or skipped).
    first_run: Option<FirstRun>,
    /// The settings page, while it is open.
    settings: Option<SettingsScreen>,
    /// Sidebar route (library, jobs, quota, settings).
    shell: ShellState,
    /// The sidebar footer's numbers, read now and then.
    quota: Option<QuotaSummary>,
    /// The Kota page's full report, read on the same schedule.
    usage: Option<crate::usage::UsageReport>,
    quota_at: Option<Instant>,
    /// Speech model download; it keeps running when the settings page closes.
    downloads: settings::Downloads,
    /// The session answered the stop that comes before "delete everything".
    wipe_session_stopped: bool,
    /// The machine's GPU and memory, scanned once at start (Settings reads it).
    hardware: settings::HardwareProbe,
    /// Direction new videos open with (the settings' default, when set).
    default_langs: (Option<String>, Option<String>),
    config_path: std::path::PathBuf,
    /// Model name for the launcher's top-right corner.
    model: Option<String>,
    /// A video is open (opening, playing); otherwise the launcher shows.
    playing: bool,
    /// The run reported the video's info (it is really loading).
    video_started: bool,
    status: String,
    status_is_error: bool,
    /// The player screen's chrome, boxes and strips.
    ui: PlayerUi,
    /// The configuration as of the last open (models, languages, subtitle look).
    cfg: Config,
    cache: Cache,
    reduce_motion: bool,
    /// What the open video was opened with (a link or a file), to reopen it.
    input: String,
    /// Source and target language of the open video's run.
    langs: (String, String),
    /// `has_prev` of the open video, looked up at most once a second.
    prev_check: (Instant, bool),
    /// A run's style controller is listening to mpv (it applies `Aa` and the
    /// chrome lift). False after Durdur, a failed run and at the launcher:
    /// the window then places the subtitle itself.
    run_attached: bool,
    /// The window's chrome is showing (the subtitle must stay clear of it).
    chrome_up: bool,
    /// Extra room the subtitle keeps over the chrome for an open box (real px).
    extra_lift: u32,
    /// The last `Aa` choice, until it is written.
    sub_save: SubSave,
    /// When the model box's rows were last built.
    rows_at: Instant,
    /// The last `Open` sent, to send again after a YouTube session is chosen.
    last_open: Option<Command>,
    /// The YouTube block's follow-up (error text, the one-time question).
    sign_in: SignInFlow,
    /// "Kullan" waiting for its save: the session and the command to reopen.
    pending_use: Option<(crate::source::auth::YoutubeAuth, Option<Command>)>,
}

/// `Aa` changes are written this long after the last one (a drag is one write).
const SUB_SAVE_DEBOUNCE: Duration = Duration::from_millis(500);

/// The newest `Aa` choice not yet on disk. One slot, so a drag over many
/// frames is one write of its final value, in order with every other write.
#[derive(Debug, Default)]
struct SubSave {
    pending: Option<(u32, f32, Instant)>,
}

impl SubSave {
    fn set(&mut self, margin: u32, font_size: f32, now: Instant) {
        self.pending = Some((margin, font_size, now));
    }

    /// The choice, once `SUB_SAVE_DEBOUNCE` has passed since the last change.
    fn due(&mut self, now: Instant) -> Option<(u32, f32)> {
        let (_, _, at) = self.pending?;
        if now.saturating_duration_since(at) < SUB_SAVE_DEBOUNCE {
            return None;
        }
        self.take()
    }

    /// The choice now (the run, the video or the window is going away).
    fn take(&mut self) -> Option<(u32, f32)> {
        self.pending.take().map(|(m, f, _)| (m, f))
    }

    fn is_pending(&self) -> bool {
        self.pending.is_some()
    }
}

/// The player's OSD overlay used for the waiting line and the preview.
const OVERLAY_ID: &str = "1";

/// `Open` for a link that came in (typed, forwarded, `chevren://`), in the
/// direction the settings chose (`None`: the configuration's own).
fn open_command(r: Forwarded, langs: &(Option<String>, Option<String>)) -> Command {
    Command::Open {
        input: r.url,
        from: langs.0.clone(),
        to: langs.1.clone(),
        pin_model: None,
        refresh: false,
        refresh_whisper: false,
        start_secs: r.start_secs,
    }
}

/// The sidebar's Jobs badge: the translations that are going on or waiting
/// (a paused or failed one is not "active").
fn jobs_badge(jobs: &[JobView]) -> usize {
    jobs.iter()
        .filter(|j| matches!(j.state, JobState::Running | JobState::Queued))
        .count()
}

/// Whether a library action reaches the translation session; without one the
/// user is told instead of the click doing nothing.
fn needs_session(a: &LibraryAction) -> bool {
    use launcher::MenuItem;
    match a {
        LibraryAction::Open { .. }
        | LibraryAction::Enqueue { .. }
        | LibraryAction::Card(..)
        | LibraryAction::DeleteLangs { .. }
        | LibraryAction::DeleteSeen { .. } => true,
        LibraryAction::Menu(item, _) => matches!(
            item,
            MenuItem::Delete
                | MenuItem::Retranslate
                | MenuItem::RewriteWhisper
                | MenuItem::RestorePrev
        ),
        LibraryAction::OpenUrl(_) | LibraryAction::Settings => false,
    }
}

/// The line shown beside "back" while a video plays without the embedded
/// player: where the video is, or why there is none.
fn default_status(p: &Playback) -> String {
    match p {
        Playback::External => messages::mx().info_video_external.to_string(),
        Playback::Unsupported => text::tx().no_playback.to_string(),
        Playback::Embedded(_) => String::new(),
    }
}

/// Dark or light for the chosen theme; "system" follows the desktop and is
/// dark when it does not say.
fn is_dark(theme: Theme, system: Option<egui::Theme>) -> bool {
    match theme {
        Theme::Dark => true,
        Theme::Light => false,
        Theme::System => system != Some(egui::Theme::Light),
    }
}

/// First engine's first model, for display.
fn model_label(cfg: &Config) -> Option<String> {
    cfg.engines.iter().find_map(|e| e.models.first().cloned())
}

/// libmpv inside the window when possible; otherwise say why not.
fn start_playback(
    cc: &eframe::CreationContext<'_>,
    external: bool,
) -> (Playback, Option<std::path::PathBuf>) {
    if !cfg!(target_os = "linux") {
        return (Playback::Unsupported, None);
    }
    if external {
        return (Playback::External, None);
    }
    let Some(get_proc) = cc.get_proc_address else {
        return (Playback::External, None);
    };
    let lib = match MpvLib::load() {
        Ok(l) => Arc::new(l),
        Err(e) => {
            if std::env::var_os("CHEVREN_DEBUG").is_some() {
                eprintln!("gui: libmpv yok, harici mpv: {e}");
            }
            return (Playback::External, None);
        }
    };
    let socket_path = gui_socket_path(&Cache::default_root());
    if let Err(e) = socket::prepare(&socket_path) {
        eprintln!("chevren: oynatıcı soketi hazırlanamadı: {e}");
        return (Playback::External, None);
    }
    let opts = [(
        "input-ipc-server".to_string(),
        socket_path.display().to_string(),
    )];
    match EmbeddedMpv::new(lib, &opts, cc.egui_ctx.clone(), &|n| get_proc(n)) {
        Ok(m) => (Playback::Embedded(Arc::new(m)), Some(socket_path)),
        Err(e) => {
            eprintln!("chevren: gömülü oynatıcı açılamadı, harici mpv: {e}");
            (Playback::External, None)
        }
    }
}

impl GuiApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        start: Option<&str>,
        dev_play: Option<&str>,
        forwarded: mpsc::Receiver<Forwarded>,
        guard: Option<single::Guard>,
    ) -> Result<Self, String> {
        let settings = AppSettings::load(&AppSettings::path_beside(&Config::default_path()))
            .unwrap_or_default();
        crate::i18n::set(settings.ui_lang);
        let dark = is_dark(settings.theme, cc.egui_ctx.system_theme());
        let tokens = theme::Tokens::for_mode(dark).with_bg_alpha(settings.window_alpha());
        theme::install(&cc.egui_ctx, &tokens, dark);

        // The embedded player reads the session at every load.
        if settings.youtube.validate().is_ok() {
            crate::source::auth::set_current(settings.youtube.clone());
        }
        let (playback, socket_path) = start_playback(cc, settings.external_player);
        if let (Some(file), Playback::Embedded(m)) = (dev_play, &playback) {
            m.command(&["loadfile", file])?;
        }
        let session = Session::start(
            move |handle| match &socket_path {
                Some(s) => embedded_deps(Deps::real(), handle, s.clone()),
                None => Deps::real(),
            },
            cc.egui_ctx.clone(),
            matches!(playback, Playback::Unsupported),
        );
        let config_path = Config::default_path();
        let (cfg, cfg_error) = match Config::load_or_init(&config_path) {
            Ok(c) => (c, None),
            Err(e) => (Config::default(), Some(e.to_string())),
        };
        let first_run =
            (start.is_none() && cfg_error.is_none() && first_run::needs_first_run(&cfg))
                .then(|| FirstRun::new(&cc.egui_ctx, &cfg.source_lang, &cfg.target_lang));
        let mut launcher = Launcher::new(&cc.egui_ctx, Cache::new(Cache::default_root()));
        let model = model_label(&cfg);
        if let Some(e) = cfg_error {
            launcher.set_error(e);
        }
        let mut app = GuiApp {
            playback,
            session: Some(session),
            generation: None,
            forwarded,
            _single: guard,
            tokens,
            launcher,
            first_run,
            settings: None,
            shell: ShellState::default(),
            quota: None,
            usage: None,
            quota_at: None,
            downloads: settings::Downloads::default(),
            wipe_session_stopped: false,
            hardware: settings::HardwareProbe::start(&cc.egui_ctx),
            default_langs: (settings.default_from.clone(), settings.default_to.clone()),
            config_path,
            model,
            playing: false,
            video_started: false,
            status: String::new(),
            status_is_error: false,
            ui: PlayerUi::default(),
            cfg,
            cache: Cache::new(Cache::default_root()),
            reduce_motion: settings.reduce_motion,
            input: String::new(),
            langs: (String::new(), String::new()),
            prev_check: (Instant::now(), false),
            run_attached: false,
            chrome_up: false,
            extra_lift: 0,
            sub_save: SubSave::default(),
            rows_at: Instant::now(),
            last_open: None,
            sign_in: SignInFlow::default(),
            pending_use: None,
        };
        app.status = default_status(&app.playback);
        if let Some(input) = start {
            app.open(input);
        }
        Ok(app)
    }

    fn open(&mut self, input: &str) {
        match single::parse_line(input.trim()) {
            Some(r) => {
                self.status_is_error = false;
                self.send_open(open_command(r, &self.default_langs));
            }
            None => self.launcher.set_error(text::tx().bad_link.to_string()),
        }
    }

    fn send_open(&mut self, cmd: Command) {
        let Some(s) = &self.session else { return };
        if let Command::Open {
            input,
            pin_model,
            from,
            to,
            ..
        } = &cmd
        {
            let (input, pin) = (input.clone(), pin_model.clone());
            let langs = (from.clone(), to.clone());
            self.last_open = Some(cmd.clone());
            s.send(cmd);
            self.begin_video(input, pin, langs);
        } else {
            s.send(cmd);
        }
    }

    /// A video is being opened: the screen starts clean.
    fn begin_video(
        &mut self,
        input: String,
        pin_model: Option<String>,
        langs: (Option<String>, Option<String>),
    ) {
        // The new look is read from the file: put the last choice there first.
        self.flush_sub_save();
        let cfg = Config::load_or_init(&self.config_path).unwrap_or_else(|_| self.cfg.clone());
        let style = merged_style(&self.config_path, cfg.subtitle.clone());
        let langs = (
            langs.0.unwrap_or_else(|| cfg.source_lang.clone()),
            langs.1.unwrap_or_else(|| cfg.target_lang.clone()),
        );
        self.ui
            .begin(model_rows(&cfg, &langs.0, &langs.1), style, pin_model);
        self.rows_at = Instant::now();
        self.langs = langs;
        self.cfg = cfg;
        self.input = input;
        self.playing = true;
        self.run_attached = true;
        self.video_started = false;
        self.status = default_status(&self.playback);
        self.status_is_error = false;
        // The last video's waiting line or preview must not outlive it.
        self.mpv(&["osd-overlay", OVERLAY_ID, "none", ""]);
    }

    /// The same video again (a retranslation): keep its title, start the
    /// translation state clean.
    fn reopen_video(&mut self, pin_model: Option<String>, langs: (String, String)) {
        let title = std::mem::take(&mut self.ui.title);
        let input = self.input.clone();
        self.begin_video(input, pin_model, (Some(langs.0), Some(langs.1)));
        self.ui.title = title;
        self.video_started = true;
    }

    /// Back to the launcher: stop the run and the playback.
    fn close_video(&mut self, ctx: &egui::Context) {
        self.flush_sub_save();
        if let Some(s) = &self.session {
            s.send(Command::Close);
        }
        if let Playback::Embedded(m) = &self.playback {
            let _ = m.command(&["osd-overlay", OVERLAY_ID, "none", ""]);
        }
        self.ui = PlayerUi::default();
        self.playing = false;
        self.run_attached = false;
        self.video_started = false;
        self.status.clear();
        self.status_is_error = false;
        self.launcher.entered(ctx);
    }

    /// Once per frame: run the engine's player requests, publish the
    /// position, take in engine events and forwarded links.
    fn pump(&mut self, ctx: &egui::Context) {
        let (cmds, events) = match &self.session {
            Some(s) => (s.take_player_commands(), s.poll()),
            None => return,
        };
        if let Some(s) = &self.session {
            for (_, ok) in s.take_deleted() {
                self.launcher.deleted(ctx, ok);
            }
            for n in s.take_notices() {
                self.launcher.notify(n);
            }
            for r in s.take_cleared() {
                if let Some(page) = &mut self.settings {
                    page.cleared(r);
                }
                // The session ended the video with the cache: no player page
                // may stay open on it.
                if self.playing {
                    self.close_video(ctx);
                }
            }
        }
        for cmd in cmds {
            let stop = matches!(cmd, PlayerCommand::Stop);
            if let Playback::Embedded(m) = &self.playback {
                // A stop or a failed load leaves no file to report a position for.
                self.generation = m.handle(cmd).filter(|_| !stop);
            }
        }
        if let (Playback::Embedded(m), Some(generation), Some(session)) =
            (&self.playback, self.generation, &self.session)
        {
            // `None` while nothing is loaded: the session must not keep an old position.
            session.set_playhead(generation, m.time_pos());
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        for e in events {
            let e = self.sign_in.rewrite(e);
            self.ui.on_event(&e);
            match e {
                RunEvent::SignInRequired => self
                    .sign_in
                    .on_sign_in_required(ctx, &AppSettings::path_beside(&self.config_path)),
                RunEvent::Error { message } => {
                    self.run_attached = false;
                    if self.playing && !self.video_started {
                        // Nothing to watch: stop whatever the player began
                        // loading and say why on the launcher.
                        self.close_video(ctx);
                        self.launcher.set_error(message);
                    } else if !matches!(self.playback, Playback::Embedded(_)) {
                        self.status = message;
                        self.status_is_error = true;
                    }
                }
                RunEvent::Finished(report) => {
                    // The run (and its style controller) is over; the
                    // window places the subtitle from here on.
                    self.run_attached = false;
                    if !matches!(self.playback, Playback::Embedded(_))
                        && report.untranslated == 0
                        && !self.status_is_error
                    {
                        self.status = format!(
                            "{} {}",
                            text::tx().translation_done,
                            default_status(&self.playback)
                        );
                    }
                }
                RunEvent::VideoInfo { video_id, .. } => {
                    self.video_started = true;
                    self.seed_from_cache(&video_id);
                }
                // The run's style controller connects some time after the
                // run starts and knows nothing of what came before: tell it
                // where the controls are now.
                RunEvent::FirstSub | RunEvent::TranslationDone if self.run_attached => {
                    self.send_controls();
                }
                _ => {}
            }
        }
        self.tick_sub_save(ctx);
        // A resized window moves the band; nothing else tells us.
        self.sync_detached_style();
        let incoming: Vec<_> = self.forwarded.try_iter().collect();
        for r in incoming {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            if self.settings.as_ref().is_some_and(|p| p.blocks_leaving()) {
                // The wipe cannot be left half way, and its page must stay.
                continue;
            }
            if self.playing {
                // A video is open: it never changes by itself. Ask first.
                let id = crate::source::youtube::video_id_from_url(&r.url);
                let same = id.is_some() && id.as_deref() == self.ui.video_id();
                let label = id
                    .as_deref()
                    .and_then(|i| self.cache.read_meta(i))
                    .map(|m| m.title)
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| r.url.trim_start_matches("https://").to_string());
                self.ui.incoming(r.url, r.start_secs, label, same);
            } else {
                if self.first_run.take().is_some() {
                    // A download the first-run page started stops with it.
                    self.downloads.cancel_pull();
                }
                self.settings = None;
                self.send_open(open_command(r, &self.default_langs));
            }
        }
    }

    /// "Delete everything": first stop every writer (jobs, downloads, the
    /// picture worker), then let the page remove the files, then end.
    fn drive_wipe(&mut self, ctx: &egui::Context) {
        let Some(page) = &mut self.settings else {
            return;
        };
        if page.take_wipe_stop_request() {
            self.downloads.cancel();
            self.downloads.cancel_pull();
            self.launcher.quiet.halt();
            self.wipe_session_stopped = self.session.is_none();
            if let Some(s) = &self.session {
                s.send(Command::StopAll);
            }
        }
        if let Some(s) = &self.session
            && s.take_stopped()
        {
            self.wipe_session_stopped = true;
        }
        if page.wipe_stopping() {
            if settings::wipe_may_start(
                self.wipe_session_stopped,
                self.downloads.idle(),
                self.launcher.quiet.idle(),
            ) {
                page.wipe_stopped();
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        if page.take_wipe_failed() {
            self.launcher.quiet.resume();
            self.wipe_session_stopped = false;
        }
        if page.poll_wipe_end(ctx) {
            std::process::exit(0);
        }
    }

    /// A video with cached translation starts with its coverage known.
    fn seed_from_cache(&mut self, video_id: &str) {
        let Ok(Some(f)) = self.cache.read_cues(video_id, &self.langs.1) else {
            return;
        };
        let spans: Vec<(u64, u64)> = f
            .cues
            .iter()
            .filter(|c| !c.untranslated)
            .map(|c| (c.start_ms, c.end_ms))
            .collect();
        self.ui
            .seed_coverage(crate::events::merge_ranges(&spans), f.cues.len());
    }

    fn embedded(&self) -> Option<&Arc<EmbeddedMpv>> {
        match &self.playback {
            Playback::Embedded(m) => Some(m),
            _ => None,
        }
    }

    /// Without a run, nobody listens to `chevren-sub-set` / `chevren-controls`:
    /// the window puts the subtitle's size and height on screen itself, with
    /// the same placement the run's controller uses.
    fn sync_detached_style(&self) {
        let Some(m) = self.embedded() else { return };
        if self.run_attached || !self.playing {
            return;
        }
        let want = detached_props(self.ui.style(), m.dims(), self.chrome_up, self.extra_lift);
        for (name, value) in want {
            // Only what differs, so an unchanged value never relays the subtitle.
            if m.property_f64(name)
                .is_none_or(|now| (now - value).abs() > 0.01)
            {
                self.mpv(&["set", name, &value.to_string()]);
            }
        }
    }

    /// Tells the run's style controller whether the window's controls are up.
    fn send_controls(&self) {
        self.mpv(&[
            "script-message",
            crate::player::mpv::MSG_CONTROLS,
            if self.chrome_up { "1" } else { "0" },
        ]);
        self.mpv(&[
            "script-message",
            crate::player::mpv::MSG_LIFT,
            &self.extra_lift.to_string(),
        ]);
    }

    /// Writes `Aa`'s choice for the next video (merged into the overrides file).
    fn write_sub_set(&self, margin: u32, font_size: f32) {
        let o = SubtitleOverrides {
            margin: Some(margin),
            font_size: Some(font_size),
            ..Default::default()
        };
        if let Err(e) = o.save(&SubtitleOverrides::path_beside(&self.config_path))
            && std::env::var_os("CHEVREN_DEBUG").is_some()
        {
            eprintln!("gui: subtitle size not saved: {e}");
        }
    }

    /// Writes a pending `Aa` choice now: the run's controller (which would
    /// write it) is going away, or so is the video or the window.
    fn flush_sub_save(&mut self) {
        if let Some((m, f)) = self.sub_save.take() {
            self.write_sub_set(m, f);
        }
    }

    /// Once per frame: a settled `Aa` choice is written. With a run its
    /// controller writes the same values; the second write is harmless and
    /// covers a controller that is not connected yet.
    fn tick_sub_save(&mut self, ctx: &egui::Context) {
        if let Some((m, f)) = self.sub_save.due(Instant::now()) {
            self.write_sub_set(m, f);
        }
        if self.sub_save.is_pending() {
            ctx.request_repaint_after(SUB_SAVE_DEBOUNCE);
        }
    }

    fn mpv(&self, args: &[&str]) {
        if let Some(m) = self.embedded()
            && let Err(e) = m.command(args)
            && std::env::var_os("CHEVREN_DEBUG").is_some()
        {
            eprintln!("gui: mpv {args:?}: {e}");
        }
    }

    fn read_media(&self, ctx: &egui::Context) -> Media {
        let Some(m) = self.embedded() else {
            return Media::default();
        };
        let size = m
            .property_f64("dwidth")
            .zip(m.property_f64("dheight"))
            .map(|(w, h)| (w as f32, h as f32));
        Media {
            pos: m.property_f64("time-pos").unwrap_or(0.0),
            duration: m.property_f64("duration"),
            paused: m.property_flag("pause").unwrap_or(false),
            volume: m.property_f64("volume").unwrap_or(100.0),
            muted: m.property_flag("mute").unwrap_or(false),
            buffering: m.property_flag("paused-for-cache").unwrap_or(false),
            video_size: size,
            fullscreen: ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)),
        }
    }

    /// Where the video is now, in whole seconds.
    fn position(&self) -> u64 {
        self.embedded().and_then(|m| m.time_pos()).unwrap_or(0)
    }

    /// The box colour at `opacity`, as mpv takes it.
    fn box_color(style: &SubtitleStyle, opacity: f32) -> String {
        mpv_color(&style.background_color, opacity)
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        let events = ctx.input(|i| i.events.clone());
        for e in &events {
            let Some(action) = keymap::action(e) else {
                continue;
            };
            let cmd = match action {
                Action::Back => match self.ui.back() {
                    Some(cmds) => {
                        for c in cmds {
                            self.apply(ctx, c);
                        }
                        continue;
                    }
                    None => {
                        self.close_video(ctx);
                        return;
                    }
                },
                Action::TogglePause => Cmd::TogglePause,
                Action::Seek(s) => {
                    self.mpv(&["seek", &s.to_string(), "relative"]);
                    self.ui.note_seek();
                    continue;
                }
                Action::Volume(d) => Cmd::Volume(d),
                Action::ToggleMute => Cmd::ToggleMute,
                Action::ToggleFullscreen => Cmd::ToggleFullscreen,
                Action::ToggleSubs => Cmd::ToggleSubs,
                Action::SubSize(n) => match self.ui.step_sub(n, 0) {
                    Some(c) => c,
                    None => continue,
                },
                Action::SubHeight(n) => match self.ui.step_sub(0, n) {
                    Some(c) => c,
                    None => continue,
                },
            };
            self.apply(ctx, cmd);
        }
    }

    /// Carries out one request of the player screen.
    fn apply(&mut self, ctx: &egui::Context, cmd: Cmd) {
        match cmd {
            Cmd::Back => self.close_video(ctx),
            Cmd::TogglePause => self.mpv(&["cycle", "pause"]),
            Cmd::SeekTo(secs) => {
                self.mpv(&["seek", &format!("{secs:.2}"), "absolute"]);
                self.ui.note_seek();
            }
            Cmd::Volume(d) => {
                // The toast shows what mpv will have: its last report plus the
                // step (reading the property back would wait for the core).
                let before = self.embedded().and_then(|m| m.property_f64("volume"));
                self.mpv(&["add", "volume", &d.to_string()]);
                if let Some(v) = volume_after(before, f64::from(d)) {
                    self.ui.toast(text::toast_volume(v));
                }
            }
            Cmd::ToggleMute => {
                let was = self
                    .embedded()
                    .and_then(|m| m.property_flag("mute"))
                    .unwrap_or(false);
                self.mpv(&["cycle", "mute"]);
                if !was {
                    self.ui.toast(text::tx().toast_muted);
                }
            }
            Cmd::ToggleFullscreen => {
                let on = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!on));
            }
            Cmd::ToggleSubs => {
                let was = self
                    .embedded()
                    .and_then(|m| m.property_flag("sub-visibility"))
                    .unwrap_or(true);
                self.mpv(&["cycle", "sub-visibility"]);
                self.ui.toast(if !was {
                    text::tx().toast_subs_on
                } else {
                    text::tx().toast_subs_off
                });
            }
            Cmd::StopTranslation => {
                if let Some(s) = &self.session {
                    s.send(Command::Stop);
                }
                // The controller dies with the run; what it had not written is ours.
                self.flush_sub_save();
                self.run_attached = false;
                self.ui.note_stopped();
                self.sync_detached_style();
            }
            Cmd::SubSet { margin, font_size } => {
                self.sub_save.set(margin, font_size, Instant::now());
                if self.run_attached {
                    self.mpv(&[
                        "script-message",
                        crate::player::mpv::MSG_SUB_SET,
                        &margin.to_string(),
                        &font_size.to_string(),
                    ]);
                } else {
                    self.sync_detached_style();
                }
            }
            Cmd::SubBox(opacity) => {
                let color = Self::box_color(self.ui.style(), opacity);
                self.mpv(&["set", "sub-back-color", &color]);
                let path = SubtitleOverrides::path_beside(&self.config_path);
                // Written off the UI thread; the file is merged, nothing else in it changes.
                std::thread::spawn(move || {
                    let o = SubtitleOverrides {
                        box_opacity: Some(opacity),
                        ..Default::default()
                    };
                    if let Err(e) = o.save(&path)
                        && std::env::var_os("CHEVREN_DEBUG").is_some()
                    {
                        eprintln!("gui: box opacity not saved: {e}");
                    }
                });
            }
            Cmd::DimBox(dim) => {
                let style = self.ui.style();
                let o = style.background_opacity * if dim { 0.4 } else { 1.0 };
                let color = Self::box_color(style, o);
                self.mpv(&["set", "sub-back-color", &color]);
            }
            Cmd::Controls(up) => {
                self.chrome_up = up;
                if self.run_attached {
                    self.send_controls();
                } else {
                    self.sync_detached_style();
                }
            }
            Cmd::Lift(px) => {
                self.extra_lift = px;
                if self.run_attached {
                    self.mpv(&[
                        "script-message",
                        crate::player::mpv::MSG_LIFT,
                        &px.to_string(),
                    ]);
                } else {
                    self.sync_detached_style();
                }
            }
            Cmd::Overlay(None) => self.mpv(&["osd-overlay", OVERLAY_ID, "none", ""]),
            Cmd::Overlay(Some(o)) => {
                let (ass, w, h) = overlay_ass(&o);
                self.mpv(&[
                    "osd-overlay",
                    OVERLAY_ID,
                    "ass-events",
                    &ass,
                    &w.to_string(),
                    &h.to_string(),
                ]);
            }
            Cmd::Retranslate { model, swap } => {
                // The direction of this run, turned if asked.
                let langs = if swap {
                    (self.langs.1.clone(), self.langs.0.clone())
                } else {
                    self.langs.clone()
                };
                let start_secs = self.position();
                if let Some(s) = &self.session {
                    s.send(Command::Open {
                        input: self.input.clone(),
                        from: Some(langs.0.clone()),
                        to: Some(langs.1.clone()),
                        pin_model: Some(model.clone()),
                        refresh: true,
                        refresh_whisper: false,
                        start_secs,
                    });
                }
                self.reopen_video(Some(model), langs);
            }
            Cmd::RestorePrev => {
                let (Some(id), start_secs) =
                    (self.ui.video_id().map(str::to_string), self.position())
                else {
                    return;
                };
                let pin = self.ui.active_model().map(str::to_string);
                let langs = self.langs.clone();
                if let Some(s) = &self.session {
                    s.send(Command::RestorePrev {
                        input: self.input.clone(),
                        video_id: id,
                        lang: langs.1.clone(),
                        from: Some(langs.0.clone()),
                        pin_model: pin.clone(),
                        start_secs,
                    });
                }
                self.reopen_video(pin, langs);
            }
            Cmd::AnswerWhisper(yes) => {
                if let Some(s) = &self.session {
                    s.send(Command::AnswerWhisper(yes));
                }
            }
            Cmd::Retry(model) => {
                let start_secs = self.position();
                let pin = Some(model).filter(|m| !m.is_empty());
                let langs = self.langs.clone();
                if let Some(s) = &self.session {
                    s.send(Command::Open {
                        input: self.input.clone(),
                        from: Some(langs.0.clone()),
                        to: Some(langs.1.clone()),
                        pin_model: pin.clone(),
                        refresh: false,
                        refresh_whisper: false,
                        start_secs,
                    });
                }
                self.reopen_video(pin, langs);
            }
            Cmd::CopyLog(text) => ctx.copy_text(text),
            Cmd::OpenIncoming { input, start_secs } => {
                let langs = self.default_langs.clone();
                self.send_open(open_command(
                    Forwarded {
                        url: input,
                        start_secs,
                    },
                    &langs,
                ));
            }
        }
    }
}

impl GuiApp {
    /// The first-run screen, or the shell with the route's page.
    fn launcher_screen(&mut self, ctx: &egui::Context) {
        let t = self.tokens;
        if self.first_run.is_some() {
            let settings_path = AppSettings::path_beside(&self.config_path);
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(t.bg))
                .show(ctx, |ui| {
                    let Some(fr) = &mut self.first_run else {
                        return;
                    };
                    match fr.show(ui, &t, &settings_path, &self.hardware, &mut self.downloads) {
                        Outcome::Stay => {}
                        Outcome::Skipped => self.first_run = None,
                        Outcome::Saved => {
                            self.first_run = None;
                            if let Ok(c) = Config::load_or_init(&self.config_path) {
                                self.model = model_label(&c);
                            }
                        }
                    }
                });
            return;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma)) {
            self.shell.route = Route::Settings;
        }
        if self
            .quota_at
            .is_none_or(|a| a.elapsed() >= MODEL_ROWS_EVERY)
        {
            self.quota_at = Some(Instant::now());
            let usage = usage_report(&self.cfg);
            self.quota = quota_summary(&usage);
            self.usage = Some(usage);
        }
        let jobs = self.session.as_ref().map(|s| s.jobs()).unwrap_or_default();
        let active = jobs_badge(&jobs);
        let before = self.shell.route;
        let out = shell::show(ctx, &t, &mut self.shell, active, self.quota.clone());
        // The wipe cannot be undone or left: the page stays until it ends.
        if before == Route::Settings
            && out.route != Route::Settings
            && self.settings.as_ref().is_some_and(|p| p.blocks_leaving())
        {
            self.shell.route = Route::Settings;
            ctx.request_repaint();
            self.settings_screen(ctx);
            return;
        }
        if before == Route::Settings && out.route != Route::Settings {
            if let Some(page) = &mut self.settings {
                page.leave();
            }
            self.apply_settings(ctx);
            self.settings = None;
            self.launcher.entered(ctx);
        }
        match out.route {
            Route::Settings => {
                self.open_settings();
                self.settings_screen(ctx);
                return;
            }
            Route::Jobs => {
                let model = self.model.clone();
                let mut act = None;
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(t.bg))
                    .show(ctx, |ui| {
                        let env = jobs_screen::Env {
                            jobs: &jobs,
                            model: model.as_deref(),
                        };
                        act = jobs_screen::show(&mut self.launcher, ui, &t, &env);
                    });
                self.jobs_action(act);
                return;
            }
            Route::Quota => {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(t.bg))
                    .show(ctx, |ui| quota_screen::show(ui, &t, self.usage.as_ref()));
                return;
            }
            Route::Library => {}
        }
        let mut open = None;
        let can_play = self.session.as_ref().is_none_or(|s| s.can_play());
        let langs = self.default_langs.clone();
        let default_dir = (
            langs
                .0
                .clone()
                .unwrap_or_else(|| self.cfg.source_lang.clone()),
            langs
                .1
                .clone()
                .unwrap_or_else(|| self.cfg.target_lang.clone()),
        );
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(t.bg))
            .show(ctx, |ui| {
                let env = library::Env {
                    jobs: &jobs,
                    can_play,
                    langs: &langs,
                    default_dir: &default_dir,
                };
                open = library::show(&mut self.launcher, ui, &t, &env);
            });
        let Some(action) = open else { return };
        if self.session.is_none() && needs_session(&action) {
            self.launcher.set_error(text::tx().no_session);
            return;
        }
        match action {
            LibraryAction::Settings => self.shell.route = Route::Settings,
            LibraryAction::Card(b, id) => {
                if let Some(s) = &self.session {
                    s.send(match b {
                        launcher::CardButton::Pause => Command::Pause(id),
                        launcher::CardButton::Resume => Command::Resume(id),
                        launcher::CardButton::Cancel => Command::Cancel(id),
                    });
                }
            }
            LibraryAction::Enqueue { input, from, to } => {
                if let Some(s) = &self.session {
                    s.send(Command::Enqueue {
                        input,
                        from,
                        to,
                        refresh: false,
                        refresh_whisper: false,
                    });
                }
            }
            LibraryAction::OpenUrl(url) => {
                if launcher::open_url(&url).is_err() {
                    self.launcher.set_error(text::tx().action_failed);
                }
            }
            LibraryAction::Menu(item, id) => self.library_menu(item, id),
            LibraryAction::DeleteLangs { id, langs } => {
                if let Some(s) = &self.session {
                    s.send(Command::DeleteLangs { id, langs });
                }
            }
            LibraryAction::DeleteSeen { id, seen } => {
                if let Some(s) = &self.session {
                    s.send(Command::DeleteSeen { id, langs: seen });
                }
            }
            LibraryAction::Open {
                input,
                start_secs,
                from,
                to,
            } => self.send_open(Command::Open {
                input,
                from,
                to,
                pin_model: None,
                refresh: false,
                refresh_whisper: false,
                start_secs,
            }),
        }
    }

    /// What the Jobs page asked for.
    fn jobs_action(&mut self, act: Option<jobs_screen::JobsAction>) {
        use jobs_screen::JobsAction;
        let Some(act) = act else { return };
        if act == JobsAction::Settings {
            self.shell.route = Route::Settings;
            return;
        }
        let Some(s) = &self.session else { return };
        s.send(match act {
            JobsAction::Pause(id) => Command::Pause(id),
            JobsAction::Resume(id) => Command::Resume(id),
            JobsAction::Cancel(id) => Command::Cancel(id),
            JobsAction::PauseAll => Command::PauseAll,
            JobsAction::Settings => return,
        });
    }

    /// A card menu entry that needs the session: the row is read from the
    /// launcher's list. (Resume, restart, background translation, export,
    /// links and the folder are handled by the screen.)
    fn library_menu(&mut self, item: launcher::MenuItem, id: String) {
        use launcher::MenuItem;
        if item == MenuItem::Delete {
            if let Some(s) = &self.session {
                s.send(Command::Delete(id));
            }
            return;
        }
        if !matches!(
            item,
            MenuItem::Retranslate | MenuItem::RewriteWhisper | MenuItem::RestorePrev
        ) {
            return;
        }
        let Some(row) = self.launcher.row(&id).cloned() else {
            return;
        };
        let Some(input) = launcher::open_input(&row) else {
            self.launcher.set_error(text::tx().action_failed);
            return;
        };
        if item == MenuItem::RestorePrev {
            let (Some(s), Some(lang)) = (&self.session, launcher::prev_lang(&row)) else {
                self.launcher.set_error(text::tx().action_failed);
                return;
            };
            let from = self.default_langs.0.clone();
            s.send(Command::RestorePrev {
                input: input.clone(),
                video_id: id,
                lang: lang.clone(),
                from: from.clone(),
                pin_model: None,
                start_secs: row.position_secs,
            });
            self.begin_video(input, None, (from, Some(lang)));
            return;
        }
        let (refresh, refresh_whisper) = (
            item == MenuItem::Retranslate,
            item == MenuItem::RewriteWhisper,
        );
        let can_play = self.session.as_ref().is_none_or(|s| s.can_play());
        if !can_play {
            // No player (Windows): the video is queued again, with the flags.
            if let Some(s) = &self.session {
                s.send(Command::Enqueue {
                    input,
                    from: self.default_langs.0.clone(),
                    to: self.default_langs.1.clone(),
                    refresh,
                    refresh_whisper,
                });
            }
            return;
        }
        self.send_open(Command::Open {
            input,
            from: self.default_langs.0.clone(),
            to: self.default_langs.1.clone(),
            pin_model: None,
            refresh,
            refresh_whisper,
            start_secs: row.position_secs,
        });
    }

    /// Takes in what the settings page saved: look, motion, model, direction.
    fn apply_settings(&mut self, ctx: &egui::Context) {
        let s = AppSettings::load(&AppSettings::path_beside(&self.config_path)).unwrap_or_default();
        crate::i18n::set(s.ui_lang);
        let dark = is_dark(s.theme, ctx.system_theme());
        self.tokens = theme::Tokens::for_mode(dark).with_bg_alpha(s.window_alpha());
        theme::install(ctx, &self.tokens, dark);
        self.reduce_motion = s.reduce_motion;
        // The embedded player reads the session at every load.
        if s.youtube.validate().is_ok() {
            crate::source::auth::set_current(s.youtube.clone());
        }
        self.default_langs = (s.default_from, s.default_to);
        if let Ok(c) = Config::load_or_init(&self.config_path) {
            self.model = model_label(&c);
            self.cfg = c;
        }
    }

    /// The one-time "use your browser's YouTube session?" question, and what
    /// its answer does: save (off the UI thread), and open the same video again.
    fn sign_in_question(&mut self, ctx: &egui::Context) {
        if let Some(ok) = self.sign_in.poll_save() {
            match self.pending_use.take() {
                // The session counts only once it is on disk.
                Some((a, again)) if ok => {
                    if a.validate().is_ok() {
                        crate::source::auth::set_current(a);
                    }
                    if let Some(cmd) = again {
                        self.send_open(cmd);
                    }
                }
                _ if !ok => self.launcher.set_error(text::tx().set_save_failed),
                _ => {}
            }
        }
        let path = AppSettings::path_beside(&self.config_path);
        match self.sign_in.show(ctx) {
            Some(Answer::Use(a)) => {
                self.pending_use = Some((a.clone(), self.last_open.clone()));
                let rx = save_in_background(ctx, path, move |cur| accept_sign_in(cur, a, None).0);
                self.sign_in.saving(rx);
            }
            Some(Answer::No) => {
                let rx = save_in_background(ctx, path, decline_sign_in);
                self.sign_in.saving(rx);
            }
            Some(Answer::Dismiss) | None => {}
        }
    }

    fn open_settings(&mut self) {
        if self.settings.is_some() {
            return;
        }
        let cache_root = Cache::default_root();
        let page = self
            .settings
            .get_or_insert_with(|| SettingsScreen::new(self.config_path.clone(), cache_root));
        page.entered();
    }

    /// The settings page; Esc or its back button returns to the launcher.
    fn settings_screen(&mut self, ctx: &egui::Context) {
        let t = self.tokens;
        let mut outcome = None;
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(t.bg))
            .show(ctx, |ui| {
                if let Some(page) = &mut self.settings {
                    let mut sc = SettingsCtx {
                        downloads: &mut self.downloads,
                        usage: self.usage.as_ref(),
                        hardware: &self.hardware,
                    };
                    outcome = page.show(ui, &t, &mut sc);
                    if page.take_clear_request() {
                        match &self.session {
                            Some(s) => s.send(Command::ClearCache),
                            None => page.clear_unavailable(),
                        }
                    }
                }
            });
        match outcome {
            None => {}
            Some(SettingsAction::Changed) => self.apply_settings(ctx),
            // Everything personal is gone; leaving through `on_exit` would
            // save the playhead and recreate the cache, so end right here.
            // The session worker and a player child die with the process
            // (kill_on_drop / pipe closed); nothing of theirs is worth keeping now.
            Some(SettingsAction::Wiped) => std::process::exit(0),
            Some(SettingsAction::Back) => {
                // A change made on the last frame (or a direction typed just
                // before leaving) still counts.
                self.apply_settings(ctx);
                self.settings = None;
                self.shell.route = Route::Library;
                self.launcher.entered(ctx);
            }
        }
    }
}

impl eframe::App for GuiApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        theme::clear_color(&self.tokens)
    }

    fn on_exit(&mut self, _gl: Option<&glow::Context>) {
        self.flush_sub_save();
        // GL context is current here; free mpv's GL objects before it dies.
        if let Playback::Embedded(video) = &self.playback {
            // SAFETY: GL thread, context current, no paint in flight.
            unsafe { video.free_render() };
            if let (Some(s), Some(g)) = (&self.session, self.generation) {
                s.set_playhead(g, video.time_pos());
            }
        }
        // Dropping the session stops the run and saves the position; it
        // waits only a bounded time for blocking work.
        self.session = None;
        self.playback = Playback::Unsupported;
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.pump(ctx);
        self.downloads.poll(ctx);
        self.sign_in_question(ctx);
        // The personal-data wipe ends the program whichever page is on
        // screen (a link that arrives meanwhile is ignored, see `pump`).
        self.drive_wipe(ctx);

        if !self.playing {
            self.launcher_screen(ctx);
            return;
        }
        if self.embedded().is_none() {
            self.simple_player(ctx);
            return;
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| self.paint_video(ui));
        self.handle_keys(ctx);
        if !self.playing {
            return;
        }
        let media = self.read_media(ctx);
        if self.prev_check.0.elapsed() >= Duration::from_secs(1) {
            let has = self
                .ui
                .video_id()
                .is_some_and(|id| self.cache.has_prev(id, &self.langs.1));
            self.prev_check = (Instant::now(), has);
        }
        // Today's requests left change slowly; the ledger is read now and then.
        if self.rows_at.elapsed() >= MODEL_ROWS_EVERY {
            self.rows_at = Instant::now();
            self.ui
                .set_models(model_rows(&self.cfg, &self.langs.0, &self.langs.1));
        }
        let models = self.ui.models().to_vec();
        let tokens = self.tokens;
        let env = Env {
            t: &tokens,
            models: &models,
            reduce_motion: self.reduce_motion,
            has_prev: self.prev_check.1,
            from: &self.langs.0,
            to: &self.langs.1,
        };
        let cmds = self.ui.show(ctx, &env, &media);
        for c in cmds {
            self.apply(ctx, c);
            if !self.playing {
                break;
            }
        }
    }
}

impl GuiApp {
    /// The video fills the whole window; nothing here shrinks it.
    fn paint_video(&self, ui: &egui::Ui) {
        let Some(video) = self.embedded() else { return };
        let video = Arc::clone(video);
        let rect = ui.max_rect();
        let ppp = ui.ctx().pixels_per_point();
        let (w, h) = (
            (rect.width() * ppp).round() as i32,
            (rect.height() * ppp).round() as i32,
        );
        ui.painter().add(egui::PaintCallback {
            rect,
            callback: Arc::new(egui_glow::CallbackFn::new(move |_info, painter| {
                // SAFETY: egui_glow runs paint callbacks on the GL thread
                // with the context current; `free_render` also runs there.
                unsafe { video.paint(painter.gl(), None, w, h) };
            })),
        });
    }

    /// Player screen without an embedded video (external mpv, or none at
    /// all): a back button and one line of status.
    fn simple_player(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.close_video(ctx);
            return;
        }
        let mut cmds = Vec::new();
        egui::TopBottomPanel::top("back").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button(text::tx().back).clicked() {
                    self.close_video(ctx);
                }
                let t = self.tokens;
                if !self.video_started {
                    ui.label(egui::RichText::new(text::tx().opening).color(t.text2));
                } else if !self.status.is_empty() {
                    let color = if self.status_is_error {
                        t.danger
                    } else {
                        t.text2
                    };
                    ui.label(egui::RichText::new(&self.status).color(color));
                }
            });
            // The run's questions (speech model download, used-up
            // allowance) need their buttons here too, or it waits forever.
            cmds = self.ui.simple_strips(ui);
        });
        for c in cmds {
            self.apply(ctx, c);
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(self.tokens.bg))
            .show(ctx, |_| {});
    }
}

/// Opens the window. `start` is a link to open at once (validated here).
pub fn run_gui(start: Option<String>) -> ExitCode {
    run_gui_dev(start, None)
}

/// As `run_gui`, optionally playing a local file straight into the embedded
/// player (developer spike; not a user-facing feature).
pub fn run_gui_dev(start: Option<String>, dev_play: Option<String>) -> ExitCode {
    // Take the single-instance slot before anything touches the player's
    // socket: a second window must not unlink the first one's mpv socket.
    let (tx, forwarded) = mpsc::channel();
    let ctx_cell: Arc<OnceLock<egui::Context>> = Arc::new(OnceLock::new());
    let cell = ctx_cell.clone();
    let guard = match single::listen(tx, move || {
        if let Some(c) = cell.get() {
            c.request_repaint();
        }
    }) {
        Listen::Active(g) => Some(g),
        Listen::Unavailable => None,
        Listen::Busy => {
            // A window is already open: hand the link over and leave.
            if let Some(input) = &start {
                let _ = single::try_forward(input.trim());
            }
            return ExitCode::SUCCESS;
        }
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("chevren")
            .with_app_id("chevren")
            .with_icon(Arc::new(super::brand::window_icon()))
            .with_transparent(true)
            .with_inner_size([960.0, 540.0]),
        vsync: waits_for_vsync(on_wayland()),
        ..Default::default()
    };
    let mut slot = Some((forwarded, guard));
    let result = eframe::run_native(
        "chevren",
        options,
        Box::new(move |cc| {
            let _ = ctx_cell.set(cc.egui_ctx.clone());
            let (forwarded, guard) = slot.take().ok_or("başlatıcı iki kez çağrıldı")?;
            GuiApp::new(cc, start.as_deref(), dev_play.as_deref(), forwarded, guard)
                .map(|a| Box::new(a) as Box<dyn eframe::App>)
                .map_err(Into::into)
        }),
    );
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("chevren: {e}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod status_tests {
    use super::*;

    #[test]
    fn a_hidden_wayland_window_never_waits_for_a_frame_callback() {
        // A vsync'd swap on Wayland blocks the UI thread while the window is
        // hidden (compositor: "not responding"); elsewhere vsync stays on.
        assert!(!waits_for_vsync(true));
        assert!(waits_for_vsync(false));
    }

    #[test]
    fn the_system_theme_follows_the_desktop() {
        assert!(!is_dark(Theme::System, Some(egui::Theme::Light)));
        assert!(is_dark(Theme::System, Some(egui::Theme::Dark)));
        assert!(is_dark(Theme::System, None));
        assert!(is_dark(Theme::Dark, Some(egui::Theme::Light)));
        assert!(!is_dark(Theme::Light, Some(egui::Theme::Dark)));
    }

    #[test]
    fn links_open_in_the_chosen_direction() {
        let r = || Forwarded {
            url: "u".into(),
            start_secs: 3,
        };
        let langs = (Some("tr".to_string()), Some("en".to_string()));
        let Command::Open { from, to, .. } = open_command(r(), &langs) else {
            panic!("open");
        };
        assert_eq!((from.as_deref(), to.as_deref()), (Some("tr"), Some("en")));
        let Command::Open { from, to, .. } = open_command(r(), &(None, None)) else {
            panic!("open");
        };
        assert_eq!((from, to), (None, None));
    }

    #[test]
    fn a_drag_is_one_write_of_the_last_value() {
        let t0 = Instant::now();
        let mut save = SubSave::default();
        // Frames of a drag, each 16 ms apart: nothing is due while it goes on.
        for i in 0..40u32 {
            let now = t0 + Duration::from_millis(16 * u64::from(i));
            save.set(10 + i, 40.0, now);
            assert_eq!(save.due(now), None);
        }
        let last = t0 + Duration::from_millis(16 * 39);
        assert_eq!(save.due(last + SUB_SAVE_DEBOUNCE), Some((49, 40.0)));
        // Written once.
        assert_eq!(save.due(last + SUB_SAVE_DEBOUNCE * 2), None);
        assert!(!save.is_pending());
    }

    #[test]
    fn closing_flushes_what_is_waiting() {
        let mut save = SubSave::default();
        save.set(20, 36.0, Instant::now());
        assert_eq!(save.take(), Some((20, 36.0)));
        assert_eq!(save.take(), None);
    }

    #[test]
    fn each_playback_without_a_window_player_explains_itself() {
        assert_eq!(
            default_status(&Playback::External),
            messages::mx().info_video_external
        );
        assert_eq!(
            default_status(&Playback::Unsupported),
            text::tx().no_playback
        );
    }
}

#[cfg(test)]
mod detached_tests {
    #[test]
    fn volume_toast_follows_the_step_and_mpvs_clamp() {
        assert_eq!(volume_after(Some(100.0), 5.0), Some(105));
        assert_eq!(volume_after(Some(2.0), -5.0), Some(0));
        assert_eq!(volume_after(Some(128.0), 5.0), Some(130));
        assert_eq!(volume_after(None, 5.0), None);
    }

    use super::*;
    use crate::player::mpv::Dims;

    fn style(margin: u32, font: f32) -> SubtitleStyle {
        let mut s = Config::default().subtitle;
        s.margin = margin;
        s.font_size = font;
        s
    }

    // Window 720 high, no bars: the picture fills it.
    const FILLED: Dims = Dims {
        win_h: 720.0,
        mt: 0.0,
        mb: 0.0,
    };

    #[test]
    fn size_and_height_reach_mpv_with_no_run() {
        let [(m, margin), (f, font)] = detached_props(&style(80, 41.0), Some(FILLED), false, 0);
        assert_eq!((m, f), ("sub-margin-y", "sub-font-size"));
        assert_eq!((margin, font), (80.0, 41.0));
    }

    #[test]
    fn subtitle_stays_clear_of_the_chrome_with_no_run() {
        let s = style(10, 40.0);
        let [(_, down), _] = detached_props(&s, Some(FILLED), false, 0);
        let [(_, up), _] = detached_props(&s, Some(FILLED), true, 0);
        assert!(up > down, "lifted {up} vs {down}");
        assert!(up as f32 >= s.controls_px as f32, "clear of the bar: {up}");
    }

    #[test]
    fn subtitle_goes_higher_over_an_open_box() {
        let s = style(10, 40.0);
        let [(_, up), _] = detached_props(&s, Some(FILLED), true, 0);
        let [(_, over), _] = detached_props(&s, Some(FILLED), true, 200);
        assert!(over >= up + 150.0, "{over} vs {up}");
    }

    #[test]
    fn without_window_size_the_style_is_used_as_is() {
        let [(_, margin), _] = detached_props(&style(33, 40.0), None, true, 0);
        assert_eq!(margin, 33.0);
    }

    fn job(id: &str, state: JobState) -> JobView {
        JobView {
            video_id: id.into(),
            state,
            percent: None,
            error: None,
        }
    }

    #[test]
    fn badge_counts_only_running_and_queued() {
        let jobs = [
            job("a", JobState::Running),
            job("b", JobState::Queued),
            job("c", JobState::Paused),
            job("d", JobState::Failed),
            job("e", JobState::Cancelled),
        ];
        assert_eq!(jobs_badge(&jobs), 2);
        assert_eq!(jobs_badge(&[]), 0);
    }

    #[test]
    fn actions_that_need_the_session_are_named() {
        use launcher::{CardButton, MenuItem};
        let id = || "v".to_string();
        for a in [
            LibraryAction::Open {
                input: "x".into(),
                start_secs: 0,
                from: None,
                to: None,
            },
            LibraryAction::Enqueue {
                input: "x".into(),
                from: None,
                to: None,
            },
            LibraryAction::Card(CardButton::Pause, id()),
            LibraryAction::DeleteLangs {
                id: id(),
                langs: vec![],
            },
            LibraryAction::DeleteSeen {
                id: id(),
                seen: vec![],
            },
            LibraryAction::Menu(MenuItem::Delete, id()),
            LibraryAction::Menu(MenuItem::Retranslate, id()),
        ] {
            assert!(needs_session(&a), "{a:?}");
        }
        for a in [
            LibraryAction::Settings,
            LibraryAction::OpenUrl("https://youtube.com".into()),
            LibraryAction::Menu(MenuItem::OpenFolder, id()),
            LibraryAction::Menu(MenuItem::Export, id()),
        ] {
            assert!(!needs_session(&a), "{a:?}");
        }
    }
}
