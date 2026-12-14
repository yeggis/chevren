//! Component kit of GUI v3. Every interactive control takes a [`Tip`] (the
//! tooltip is mandatory by construction) and the colour [`Tokens`]. Raw egui
//! controls are used only inside this module; screens use these.

use eframe::egui::{self, Color32, FontFamily, FontId};

use super::text;

pub mod avatar;
pub mod button;
pub mod check;
pub mod chip;
pub mod dialog;
pub mod direction;
pub mod empty;
pub mod field;
pub mod link;
pub mod linkbar;
pub mod menu;
pub mod nav;
pub mod progress;
pub mod radio;
pub mod segmented;
pub mod slider;
pub mod split;
pub mod tip;
pub mod toast;
pub mod toggle;

pub use avatar::{avatar, avatar_initial};
pub use button::{Btn, BtnKind, IconBtn};
pub use check::check_row;
pub use chip::{
    STATUS_CHIP_H, StatusKind, TagKind, chip, chip_width, status_chip, status_chip_max, tag_chip,
};
pub use dialog::{DialogResult, dialog};
pub use direction::direction_picker;
pub use empty::{empty_state, key_cap, key_hints};
pub use field::{field, search_field, secret_field};
pub use link::link_text;
pub use linkbar::{BAR_H, LinkBar};
pub use menu::{Menu, menu_rect};
pub use nav::{NavItem, list_nav_item, quota_card, quota_ring};
pub use progress::progress_bar;
pub use radio::radio;
pub use segmented::segmented;
pub use slider::slider;
pub use split::SplitBtn;
pub use tip::{Tip, tip_text};
pub use toast::toast;
pub use toggle::toggle;

/// Seconds of hover before a tooltip shows: 0 for snapshots and tests.
pub fn tooltip_delay(_ctx: &egui::Context) -> f32 {
    if cfg!(test) || std::env::var_os("CHEVREN_SNAP_DIR").is_some() {
        0.0
    } else {
        0.5
    }
}

/// Motion multiplier. A later plan wires "Hareketi azalt" (0.0) here.
pub fn motion(_ctx: &egui::Context) -> f32 {
    1.0
}

/// Selection animation time (spec §5.5).
pub const T_SELECT: f32 = 0.120;
/// Popup animation time.
pub const T_POPUP: f32 = 0.140;
/// Band animation time.
pub const T_BAND: f32 = 0.180;

/// Animated hover/selection factor 0..1 with the given base duration.
pub fn anim(ctx: &egui::Context, id: egui::Id, on: bool, secs: f32) -> f32 {
    ctx.animate_bool_with_time(id, on, secs * motion(ctx))
}

pub(crate) fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(text::FAMILY_MEDIUM.into()))
}

pub(crate) fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(text::FAMILY_SEMIBOLD.into()))
}

pub(crate) fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(super::theme::ICON_FAMILY.into()))
}

pub(crate) fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t)
}

/// Headless frame helper for the component tests (fonts need one warm-up pass).
#[cfg(test)]
pub(crate) fn run_ui<R>(mut f: impl FnMut(&mut egui::Ui, &super::theme::Tokens) -> R) -> R {
    let ctx = egui::Context::default();
    let t = super::theme::Tokens::dark();
    super::theme::install(&ctx, &t, true);
    let mut out = None;
    for _ in 0..2 {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(800.0, 600.0),
            )),
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                out = Some(f(ui, &t));
            });
        });
    }
    out.unwrap()
}
