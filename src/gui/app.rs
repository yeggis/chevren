//! eframe application shell.

use std::process::ExitCode;
use std::sync::Arc;

use eframe::{egui, egui_glow, glow};

use super::mpv_ffi::MpvLib;
use super::video::EmbeddedMpv;

struct GuiApp {
    video: Option<Arc<EmbeddedMpv>>,
}

impl GuiApp {
    fn new(cc: &eframe::CreationContext<'_>, dev_play: Option<&str>) -> Result<Self, String> {
        let Some(file) = dev_play else {
            return Ok(GuiApp { video: None });
        };
        let lib = Arc::new(MpvLib::load()?);
        let get_proc = cc
            .get_proc_address
            .ok_or_else(|| "GL yükleyici yok".to_string())?;
        let mpv = EmbeddedMpv::new(lib, &[], cc.egui_ctx.clone(), &|name| get_proc(name))?;
        mpv.command(&["loadfile", file])?;
        Ok(GuiApp {
            video: Some(Arc::new(mpv)),
        })
    }
}

impl eframe::App for GuiApp {
    fn on_exit(&mut self, _gl: Option<&glow::Context>) {
        // GL context is current here; free mpv's GL objects before it dies.
        if let Some(video) = self.video.take() {
            // SAFETY: GL thread, context current, no paint in flight.
            unsafe { video.free_render() };
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                if let Some(video) = &self.video {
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

/// Opens the window. `start` is reserved for the later URL flow.
pub fn run_gui(start: Option<String>) -> ExitCode {
    run_gui_dev(start, None)
}

/// As `run_gui`, optionally playing a local file straight into the embedded
/// player (developer spike; not a user-facing feature).
pub fn run_gui_dev(_start: Option<String>, dev_play: Option<String>) -> ExitCode {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("chevren")
            .with_inner_size([960.0, 540.0]),
        ..Default::default()
    };
    let result = eframe::run_native(
        "chevren",
        options,
        Box::new(move |cc| {
            GuiApp::new(cc, dev_play.as_deref())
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
