//! Desktop window: egui front end with an embedded libmpv video surface.

mod app;
pub mod mpv_ffi;
pub mod session;
pub mod video;

pub use app::{run_gui, run_gui_dev};
pub use mpv_ffi::MpvLib;
pub use video::EmbeddedMpv;
