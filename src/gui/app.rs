//! eframe application shell: the window, the embedded player and the
//! translation session. The launcher and settings screens come on top of this.

use std::process::ExitCode;
use std::sync::mpsc;
use std::sync::{Arc, OnceLock};

use eframe::{egui, egui_glow, glow};

use super::mpv_ffi::MpvLib;
use super::session::{Command, PlayerCommand, Session, embedded_deps, gui_socket_path};
use super::single::{self, Forwarded, Listen};
use super::video::EmbeddedMpv;
use super::{socket, text, theme};
use crate::app::Deps;
use crate::app_settings::{AppSettings, Theme};
use crate::cache::Cache;
use crate::config::Config;
use crate::events::RunEvent;
use crate::messages;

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
    /// Temporary entry (the launcher replaces it): the link being typed.
    url_input: String,
    status: String,
    status_is_error: bool,
}

fn open_command(r: Forwarded) -> Command {
    Command::Open {
        input: r.url,
        from: None,
        to: None,
        pin_model: None,
        refresh: false,
        start_secs: r.start_secs,
    }
}

/// libmpv inside the window when possible; otherwise say why not.
fn start_playback(cc: &eframe::CreationContext<'_>) -> (Playback, Option<std::path::PathBuf>) {
    if !cfg!(target_os = "linux") {
        return (Playback::Unsupported, None);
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
        let dark = settings.theme != Theme::Light;
        theme::install(&cc.egui_ctx, dark);

        let (playback, socket_path) = start_playback(cc);
        if let (Some(file), Playback::Embedded(m)) = (dev_play, &playback) {
            m.command(&["loadfile", file])?;
        }
        let session = Session::start(
            move |handle| match &socket_path {
                Some(s) => embedded_deps(Deps::real(), handle, s.clone()),
                None => Deps::real(),
            },
            cc.egui_ctx.clone(),
        );
        let mut app = GuiApp {
            playback,
            session: Some(session),
            generation: None,
            forwarded,
            _single: guard,
            tokens: theme::Tokens::for_mode(dark),
            url_input: String::new(),
            status: String::new(),
            status_is_error: false,
        };
        app.status = match app.playback {
            Playback::External => messages::INFO_VIDEO_EXTERNAL.to_string(),
            Playback::Unsupported => text::NO_PLAYBACK.to_string(),
            Playback::Embedded(_) => String::new(),
        };
        if let Some(input) = start {
            app.open(input);
        }
        Ok(app)
    }

    fn open(&mut self, input: &str) {
        match single::parse_line(input.trim()) {
            Some(r) => {
                self.status_is_error = false;
                if let Some(s) = &self.session {
                    s.send(open_command(r));
                }
            }
            None => {
                self.status = text::BAD_LINK.to_string();
                self.status_is_error = true;
            }
        }
    }

    /// Once per frame: run the engine's player requests, publish the
    /// position, take in engine events and forwarded links.
    fn pump(&mut self, ctx: &egui::Context) {
        let Some(session) = &self.session else { return };
        for cmd in session.take_player_commands() {
            let stop = matches!(cmd, PlayerCommand::Stop);
            if let Playback::Embedded(m) = &self.playback {
                // A stop or a failed load leaves no file to report a position for.
                self.generation = m.handle(cmd).filter(|_| !stop);
            }
        }
        if let (Playback::Embedded(m), Some(generation)) = (&self.playback, self.generation) {
            // `None` while nothing is loaded: the session must not keep an old position.
            session.set_playhead(generation, m.time_pos());
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        for e in session.poll() {
            match e {
                RunEvent::Error { message } => {
                    self.status = message;
                    self.status_is_error = true;
                }
                RunEvent::Finished(_) => {}
                other => {
                    self.status = format!("{other:?}");
                    self.status_is_error = false;
                }
            }
        }
        let incoming: Vec<_> = self.forwarded.try_iter().collect();
        for r in incoming {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            session.send(open_command(r));
        }
    }
}

impl eframe::App for GuiApp {
    fn on_exit(&mut self, _gl: Option<&glow::Context>) {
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

        egui::TopBottomPanel::top("entry").show(ctx, |ui| {
            ui.horizontal(|ui| {
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut self.url_input)
                        .hint_text(text::URL_HINT)
                        .desired_width(f32::INFINITY),
                );
                if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    let input = std::mem::take(&mut self.url_input);
                    self.open(&input);
                    edit.request_focus();
                }
            });
            if !self.status.is_empty() {
                let t = self.tokens;
                let color = if self.status_is_error {
                    t.danger
                } else {
                    t.text2
                };
                ui.label(egui::RichText::new(&self.status).color(color));
            }
        });

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                if let Playback::Embedded(video) = &self.playback {
                    let video = Arc::clone(video);
                    let ppp = ctx.pixels_per_point();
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
            });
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
            .with_inner_size([960.0, 540.0]),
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
