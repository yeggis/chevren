//! The window's shell (spec §5.3): a 232 px sidebar, or a 64 px icon rail
//! under 900 px, with the routes Library, Jobs, Quota and Settings. The
//! content area is what is left; screens draw into [`ShellOut::content`].

use eframe::egui::{self, Align, Layout, Margin, Rect, Stroke, vec2};
use egui_phosphor::regular as ph;

use super::theme::Tokens;
use super::ui::{NavItem, Tip, quota_card, quota_ring};
use super::{brand, text};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Route {
    #[default]
    Library,
    Jobs,
    Quota,
    Settings,
}

/// What the sidebar footer shows of the active model. Never invented: the
/// app passes `None` when the numbers are not known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuotaSummary {
    pub model: String,
    pub left: Option<u32>,
    pub total: Option<u32>,
}

#[derive(Debug, Default)]
pub struct ShellState {
    pub route: Route,
}

pub struct ShellOut {
    pub route: Route,
    pub content: Rect,
}

pub fn sidebar_width(window_w: f32) -> f32 {
    if window_w >= 900.0 { 232.0 } else { 64.0 }
}

pub fn side_margin(window_w: f32) -> f32 {
    if window_w >= 1300.0 {
        48.0
    } else if window_w >= 900.0 {
        32.0
    } else {
        16.0
    }
}

pub fn content_width(window_w: f32, route: Route) -> f32 {
    let cap = if route == Route::Settings {
        1200.0
    } else {
        1600.0
    };
    (window_w - sidebar_width(window_w) - 2.0 * side_margin(window_w)).min(cap)
}

fn tip(name: &'static str, what: &str) -> Tip {
    Tip::new(name, what.to_string())
}

/// Draws the sidebar and returns the route and the free content rectangle.
pub fn show(
    ctx: &egui::Context,
    t: &Tokens,
    state: &mut ShellState,
    jobs: usize,
    quota: Option<QuotaSummary>,
) -> ShellOut {
    let wide = sidebar_width(ctx.screen_rect().width()) > 64.0;
    let w = sidebar_width(ctx.screen_rect().width());
    let pad = if wide { 16 } else { 12 };
    egui::SidePanel::left("shell-sidebar")
        .exact_width(w)
        .resizable(false)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(t.surface)
                .inner_margin(Margin::symmetric(pad, 20)),
        )
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 4.0);
            let r = ui.max_rect();
            ui.painter().vline(
                r.right() + f32::from(pad),
                ui.ctx().screen_rect().y_range(),
                Stroke::new(1.0_f32, t.line),
            );
            // Brand.
            ui.horizontal(|ui| {
                let tex = brand::mark(ui.ctx(), 32);
                ui.add_space(if wide { 8.0 } else { 0.0 });
                ui.image((tex.id(), vec2(32.0, 32.0)));
                if wide {
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(text::tx().brand_name)
                            .font(super::ui::semibold(18.0))
                            .color(t.text),
                    );
                }
            });
            ui.add_space(16.0);
            let items = [
                (
                    Route::Library,
                    ph::SQUARES_FOUR,
                    text::tx().nav_library,
                    text::tx().nav_library_tip,
                    0,
                ),
                (
                    Route::Jobs,
                    ph::LIST_DASHES,
                    text::tx().nav_jobs,
                    text::tx().nav_jobs_tip,
                    jobs,
                ),
                (
                    Route::Quota,
                    ph::GAUGE,
                    text::tx().nav_quota,
                    text::tx().nav_quota_tip,
                    0,
                ),
            ];
            for (route, icon, label, what, badge) in items {
                let name: &'static str = label;
                let r = NavItem::new(icon, label, tip(name, what))
                    .selected(state.route == route)
                    .badge(badge)
                    .compact(!wide)
                    .show(ui, t);
                if r.clicked() {
                    state.route = route;
                }
            }
            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 8.0);
                if let Some(q) = &quota {
                    let frac = match (q.left, q.total) {
                        (Some(l), Some(tt)) if tt > 0 => Some(l as f32 / tt as f32),
                        _ => None,
                    };
                    if let Some(left) = q.left {
                        if wide {
                            let tp =
                                tip(text::tx().quota_tip_name, &text::quota_tip(left, q.total));
                            quota_card(
                                ui,
                                t,
                                &q.model,
                                &text::quota_line(left, q.total),
                                frac,
                                &tp,
                            );
                        } else {
                            let tp =
                                tip(text::tx().quota_tip_name, &text::quota_tip(left, q.total));
                            quota_ring(ui, t, frac, &tp);
                        }
                    }
                }
                let r = NavItem::new(
                    ph::SLIDERS_HORIZONTAL,
                    text::tx().nav_settings,
                    Tip::new(
                        text::tx().nav_settings,
                        text::tx().nav_settings_tip.to_string(),
                    )
                    .key("Ctrl+,"),
                )
                .selected(state.route == Route::Settings)
                .compact(!wide)
                .show(ui, t);
                if r.clicked() {
                    state.route = Route::Settings;
                }
            });
        });
    ShellOut {
        route: state.route,
        content: ctx.available_rect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breakpoints_are_exclusive() {
        assert_eq!(sidebar_width(899.), 64.);
        assert_eq!(sidebar_width(900.), 232.);
        assert_eq!(side_margin(1299.), 32.);
        assert_eq!(side_margin(1300.), 48.);
        assert_eq!(side_margin(480.), 16.);
    }

    #[test]
    fn content_is_capped() {
        assert_eq!(content_width(4000., Route::Library), 1600.);
        assert_eq!(content_width(4000., Route::Settings), 1200.);
        assert_eq!(content_width(1900., Route::Library), 1900. - 232. - 96.);
    }

    #[test]
    fn default_route_is_library() {
        assert_eq!(ShellState::default().route, Route::Library);
    }

    #[test]
    fn quota_texts_use_only_known_numbers() {
        assert_eq!(
            text::quota_line(412, Some(500)),
            "Bugün 412 / 500 hak kaldı"
        );
        assert_eq!(text::quota_line(7, None), "Bugün 7 hak kaldı");
        assert_eq!(text::quota_tip(412, Some(500)), "bugün 412/500 kaldı");
    }

    #[test]
    fn the_sidebar_fills_its_width_and_leaves_the_rest() {
        for (w, side) in [(1900.0_f32, 232.0_f32), (700.0, 64.0)] {
            let ctx = egui::Context::default();
            let t = Tokens::dark();
            super::super::theme::install(&ctx, &t, true);
            let mut state = ShellState::default();
            let mut out = None;
            for _ in 0..2 {
                let raw = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::pos2(0., 0.), vec2(w, 900.))),
                    ..Default::default()
                };
                let _ = ctx.run(raw, |ctx| {
                    out = Some(show(ctx, &t, &mut state, 2, None));
                });
            }
            let c = out.unwrap().content;
            assert_eq!(c.left(), side);
            assert_eq!(c.width(), w - side);
        }
    }
}
