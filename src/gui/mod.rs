//! Desktop window: egui front end with an embedded libmpv video surface.

mod app;
pub mod connect;
pub mod first_run;
pub mod launcher;
pub mod mpv_ffi;
pub mod session;
pub mod single;
mod socket;
pub mod text;
pub mod theme;
pub mod video;

pub use app::{run_gui, run_gui_dev};
pub use mpv_ffi::MpvLib;
pub use video::EmbeddedMpv;
