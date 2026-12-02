//! Desktop window: egui front end with an embedded libmpv video surface.

mod app;
pub mod brand;
pub mod connect;
pub mod first_run;
pub mod grid;
pub mod keymap;
pub mod launcher;
pub mod layout;
pub mod mpv_ffi;
pub mod player_ui;
pub mod props;
pub mod queue;
pub mod screens;
pub mod session;
pub mod settings;
pub mod shell;
pub mod single;
#[cfg(all(test, feature = "ui-snapshots"))]
mod snapshots;
mod socket;
pub mod strips;
pub mod text;
pub mod theme;
pub mod ui;
pub mod video;
pub mod youtube_ui;

pub use app::{run_gui, run_gui_dev};
pub use mpv_ffi::MpvLib;
pub use video::EmbeddedMpv;
