//! The Jobs screen (spec §7.2): what is being translated now, what is next,
//! and what waits (paused or failed). Each job is a row with the thumbnail,
//! title, who made it and with what, the progress and the buttons.
//!
//! The action column is a fixed 216 px at the row's right; the progress bar
//! ends 16 px left of it and the percent is right-aligned to that edge, so
//! every row lines up (figma-review Z5). Under 640 px of content the thumbnail
//! goes and the buttons become two stacked 36 px icon buttons (Z7, Z9).
//! Built only from `gui::ui` controls.

use eframe::egui::{
    self, Align, Color32, CornerRadius, Layout, Rect, Sense, Stroke, StrokeKind, UiBuilder, pos2,
    vec2,
};
use egui_phosphor::regular as ph;

use crate::cache::{JobState, Listing};
use crate::gui::launcher::{Launcher, row_title};
use crate::gui::session::JobView;
use crate::gui::shell::{self, Route};
use crate::gui::text;
use crate::gui::theme::Tokens;
use crate::gui::ui::{Btn, BtnKind, IconBtn, Tip, empty_state, medium, mix, tip};

/// Content narrower than this drops the thumbnail and stacks the buttons.
const COMPACT_W: f32 = 640.0;
/// Jobs content is at most this wide.
const MAX_W: f32 = 1200.0;
const PAD: f32 = 16.0;
const ACTION_W: f32 = 216.0;
/// A failed row with "Oturumu ayarla" + "Yeniden dene" needs a wider column.
const ACTION_W_WIDE: f32 = 316.0;
const THUMB_W: f32 = 112.0;
const THUMB_H: f32 = 63.0;
const ROW_GAP: f32 = 8.0;
const TITLE_H: f32 = 20.0;
const META_H: f32 = 18.0;
const THIRD_H: f32 = 18.0;
const ERR_H: f32 = 36.0;
const LINE_GAP: f32 = 4.0;
const THIRD_GAP: f32 = 8.0;
/// Width kept for the percent label, so the bar ends at the same x on every row.
const LABEL_W: f32 = 44.0;
const LABEL_GAP: f32 = 12.0;
const BTN_GAP: f32 = 8.0;
const ICON_BTN: f32 = 36.0;
const BAR_H: f32 = 6.0;

#[derive(Debug, Clone, PartialEq)]
pub struct JobRow {
    pub id: String,
    pub title: String,
    pub channel: Option<String>,
    pub state: JobState,
    pub percent: Option<u8>,
    pub error: Option<String>,
    /// 1-based place among the queued jobs.
    pub queue_pos: Option<usize>,
}

#[derive(Debug, Default, PartialEq)]
pub struct JobSections {
    pub now: Vec<JobRow>,
    pub next: Vec<JobRow>,
    pub waiting: Vec<JobRow>,
}

/// Running → now; queued → next (queue order); paused and failed → waiting.
/// A cancelled job is over and not listed.
pub fn sections(jobs: &[JobView], rows: &[Listing]) -> JobSections {
    let mut out = JobSections::default();
    let mut queued = 0;
    for j in jobs {
        let listing = rows.iter().find(|l| l.id == j.video_id);
        let mut row = JobRow {
            id: j.video_id.clone(),
            title: listing.map_or_else(|| text::tx().untitled.to_string(), row_title),
            channel: listing
                .and_then(|l| l.channel_name.clone())
                .filter(|c| !c.trim().is_empty()),
            state: j.state,
            percent: j.percent,
            error: j.error.clone(),
            queue_pos: None,
        };
        match j.state {
            JobState::Running => out.now.push(row),
            JobState::Queued => {
                queued += 1;
                row.queue_pos = Some(queued);
                out.next.push(row);
            }
            JobState::Paused | JobState::Failed => out.waiting.push(row),
            JobState::Cancelled => {}
        }
    }
    out
}

/// Failed because YouTube wants a sign-in: the cure is the settings page.
pub fn is_sign_in_error(e: &str) -> bool {
    crate::gui::youtube_ui::sign_in_texts()
        .iter()
        .any(|t| e.contains(t))
}

/// The second line of a row: who and with what, or why it waits.
pub fn meta_text(r: &JobRow, model: Option<&str>) -> String {
    let tail = match r.state {
        JobState::Running => model.map(str::to_string),
        JobState::Queued => Some(match r.queue_pos {
            Some(n) if n > 1 => text::queued_at(n),
            _ => text::tx().jobs_next_starts.to_string(),
        }),
        JobState::Paused => Some(text::tx().jobs_paused_kept.to_string()),
        JobState::Failed => r.percent.map(text::jobs_stopped_at),
        JobState::Cancelled => None,
    };
    [r.channel.clone(), tail]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The failure text of a row (first line, never empty).
fn error_text(r: &JobRow) -> String {
    r.error
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .unwrap_or(text::tx().job_err_unknown)
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(160)
        .collect()
}

/// What the screen asks the window to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobsAction {
    Pause(String),
    Resume(String),
    Cancel(String),
    PauseAll,
    /// "Oturumu ayarla": go to the settings page.
    Settings,
}

pub struct Env<'a> {
    pub jobs: &'a [JobView],
    /// The model the running job translates with, when known.
    pub model: Option<&'a str>,
}

fn tp(name: &'static str, what: &str) -> Tip {
    Tip::new(name, what.to_string())
}

/// Row height: the text block plus padding. (Compact rows put their two icon
/// buttons side by side, so they are no taller than wide ones.)
fn row_height(failed: bool) -> f32 {
    let third = if failed { ERR_H } else { THIRD_H };
    TITLE_H + LINE_GAP + META_H + THIRD_GAP + third + 2.0 * PAD
}

pub fn show(l: &mut Launcher, ui: &mut egui::Ui, t: &Tokens, env: &Env) -> Option<JobsAction> {
    let ctx = ui.ctx().clone();
    l.poll(&ctx);
    l.follow_jobs(&ctx, env.jobs);
    let sec = sections(env.jobs, &l.rows);
    let mut action = None;
    let window_w = ctx.screen_rect().width();
    let cw = shell::content_width(window_w, Route::Jobs).clamp(0.0, MAX_W);
    let compact = cw < COMPACT_W;
    let running = sec.now.len();
    let queued = sec.next.len();
    let any = running + queued + sec.waiting.len() > 0;
    let can_pause = running + queued > 0;

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let full_w = ui.available_width();
            // The 1200 cap is left-aligned with the other screens' column.
            let left =
                ((full_w - shell::content_width(window_w, Route::Jobs).max(cw)) / 2.0).max(0.0);
            let col = Rect::from_min_size(
                pos2(ui.cursor().min.x + left, ui.cursor().min.y),
                vec2(cw, f32::INFINITY),
            );
            ui.scope_builder(UiBuilder::new().max_rect(col), |ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                ui.add_space(if window_w >= 900.0 { 32.0 } else { 24.0 });
                // Title row: the title, and "Tümünü duraklat" at the right.
                ui.allocate_ui_with_layout(
                    vec2(cw, 40.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(text::title(text::tx().nav_jobs).color(t.text));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if !can_pause {
                                return;
                            }
                            let tip_ = tp(text::tx().jobs_pause_all, text::tx().jobs_pause_all_tip);
                            let clicked = if compact {
                                IconBtn::new(ph::PAUSE, tip_).show(ui, t).clicked()
                            } else {
                                Btn::new(text::tx().jobs_pause_all, tip_)
                                    .icon(ph::PAUSE)
                                    .show(ui, t)
                                    .clicked()
                            };
                            if clicked {
                                action = Some(JobsAction::PauseAll);
                            }
                        });
                    },
                );
                ui.add_space(4.0);
                ui.label(text::help(text::jobs_help(running, queued)).color(t.text2));
                ui.add_space(24.0);
                if !any {
                    ui.add_space(48.0);
                    empty_state(
                        ui,
                        t,
                        ph::LIST_DASHES,
                        text::tx().jobs_empty_title,
                        text::tx().jobs_empty_body,
                        |_| {},
                    );
                    return;
                }
                let parts = [
                    (text::tx().jobs_section_now, &sec.now, false),
                    (text::tx().jobs_section_next, &sec.next, true),
                    (text::tx().jobs_section_waiting, &sec.waiting, true),
                ];
                let mut first = true;
                for (name, rows, counted) in parts {
                    if rows.is_empty() {
                        continue;
                    }
                    if !first {
                        ui.add_space(28.0);
                    }
                    first = false;
                    section_header(ui, t, name, counted.then_some(rows.len()));
                    ui.add_space(12.0);
                    for r in rows {
                        if let Some(a) = job_row(l, ui, t, r, cw, compact, env) {
                            action = Some(a);
                        }
                        ui.add_space(ROW_GAP);
                    }
                }
                ui.add_space(32.0);
            });
        });
    action
}

fn section_header(ui: &mut egui::Ui, t: &Tokens, name: &str, count: Option<usize>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(text::section(name).color(t.text));
        if let Some(n) = count {
            ui.label(text::help(n.to_string()).color(t.text3));
        }
    });
}

/// One-line, ellipsised text painted at `at`; the full text goes to a
/// tooltip when it was cut.
#[allow(clippy::too_many_arguments)]
fn line(
    ui: &mut egui::Ui,
    t: &Tokens,
    s: &str,
    font: egui::FontId,
    color: Color32,
    at: egui::Pos2,
    width: f32,
    rows: usize,
    tip_name: &'static str,
    salt: impl std::hash::Hash,
) {
    let mut lj = egui::text::LayoutJob::simple(s.to_string(), font, color, width.max(0.0));
    lj.wrap.max_rows = rows;
    lj.wrap.overflow_character = Some('…');
    let g = ui.fonts(|f| f.layout_job(lj));
    let cut = g.elided;
    let rect = Rect::from_min_size(at, g.size());
    ui.painter().galley(at, g, color);
    if cut {
        let r = ui.interact(rect, ui.id().with(("job-line", salt)), Sense::hover());
        tip::attach(ui.ctx(), t, &r, &tp(tip_name, s));
    }
}

fn job_row(
    l: &mut Launcher,
    ui: &mut egui::Ui,
    t: &Tokens,
    r: &JobRow,
    cw: f32,
    compact: bool,
    env: &Env,
) -> Option<JobsAction> {
    let failed = r.state == JobState::Failed;
    let (rect, _) = ui.allocate_exact_size(vec2(cw, row_height(failed)), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return None;
    }
    let radius = CornerRadius::same(14);
    ui.painter().rect_filled(rect, radius, t.surface);
    if r.state == JobState::Running {
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(1.0_f32, mix(t.line, t.accent, 0.55)),
            StrokeKind::Inside,
        );
    }

    // Columns.
    let (text_x, text_right, actions) = if compact {
        // Two icon buttons side by side, centred on the row.
        let w = 2.0 * ICON_BTN + BTN_GAP;
        let btn = Rect::from_min_size(
            pos2(rect.right() - PAD - w, rect.center().y - ICON_BTN / 2.0),
            vec2(w, ICON_BTN),
        );
        (rect.left() + PAD, btn.left() - PAD, btn)
    } else {
        let action_w = if failed && r.error.as_deref().is_some_and(is_sign_in_error) {
            ACTION_W_WIDE
        } else {
            ACTION_W
        };
        let col = Rect::from_min_max(
            pos2(rect.right() - PAD - action_w, rect.top()),
            pos2(rect.right() - PAD, rect.bottom()),
        );
        (rect.left() + PAD + THUMB_W + PAD, col.left() - PAD, col)
    };
    if !compact {
        l.want_thumb(&r.id);
        let thumb = Rect::from_center_size(
            pos2(rect.left() + PAD + THUMB_W / 2.0, rect.center().y),
            vec2(THUMB_W, THUMB_H),
        );
        let rad = CornerRadius::same(8);
        match l.thumbs.get(&r.id) {
            Some(Some(tex)) => {
                egui::Image::from_texture((tex.id(), tex.size_vec2()))
                    .corner_radius(rad)
                    .paint_at(ui, thumb);
            }
            _ => {
                ui.painter().rect_filled(thumb, rad, t.raised);
            }
        }
    }

    // Text block, centred in the row.
    let third_h = if failed { ERR_H } else { THIRD_H };
    let block_h = TITLE_H + LINE_GAP + META_H + THIRD_GAP + third_h;
    let top = rect.center().y - block_h / 2.0;
    let w = text_right - text_x;
    let font14 = medium(14.0);
    let font13 = text::help_style().resolve(ui.style());
    line(
        ui,
        t,
        &r.title,
        font14,
        t.text,
        pos2(text_x, top + (TITLE_H - 20.0) / 2.0),
        w,
        1,
        text::tx().jobs_title_tip_name,
        (&r.id, "title"),
    );
    line(
        ui,
        t,
        &meta_text(r, env.model),
        font13.clone(),
        t.text2,
        pos2(text_x, top + TITLE_H + LINE_GAP),
        w,
        1,
        text::tx().jobs_title_tip_name,
        (&r.id, "meta"),
    );
    let third_y = top + TITLE_H + LINE_GAP + META_H + THIRD_GAP;
    if failed {
        ui.painter().text(
            pos2(text_x, third_y + 1.0),
            egui::Align2::LEFT_TOP,
            ph::WARNING_CIRCLE,
            crate::gui::ui::icon_font(16.0),
            t.danger,
        );
        line(
            ui,
            t,
            &error_text(r),
            font13,
            t.danger,
            pos2(text_x + 22.0, third_y),
            w - 22.0,
            2,
            text::tx().jobs_error_tip_name,
            (&r.id, "err"),
        );
    } else if matches!(r.state, JobState::Running | JobState::Paused) {
        progress_line(ui, t, r, text_x, text_right, third_y, font13);
    }

    buttons(ui, t, r, actions, compact)
}

#[allow(clippy::too_many_arguments)]
fn progress_line(
    ui: &mut egui::Ui,
    t: &Tokens,
    r: &JobRow,
    x0: f32,
    x1: f32,
    y: f32,
    font: egui::FontId,
) {
    let running = r.state == JobState::Running;
    let label_w = LABEL_W;
    let bar_right = x1 - label_w - LABEL_GAP;
    let bar = Rect::from_min_size(
        pos2(x0, y + (THIRD_H - BAR_H) / 2.0),
        vec2((bar_right - x0).max(0.0), BAR_H),
    );
    let rad = CornerRadius::same(3);
    ui.painter().rect_filled(bar, rad, t.line);
    if let Some(p) = r.percent {
        let fw = (bar.width() * f32::from(p.min(100)) / 100.0).max(BAR_H);
        let fill = if running { t.accent } else { t.text3 };
        ui.painter()
            .rect_filled(Rect::from_min_size(bar.min, vec2(fw, BAR_H)), rad, fill);
    }
    let label = r.percent.map_or_else(
        || text::tx().jobs_percent_unknown.to_string(),
        text::percent,
    );
    ui.painter().text(
        pos2(x1, y + THIRD_H / 2.0),
        egui::Align2::RIGHT_CENTER,
        label,
        font,
        if running { t.accent } else { t.text2 },
    );
}

fn buttons(
    ui: &mut egui::Ui,
    t: &Tokens,
    r: &JobRow,
    col: Rect,
    compact: bool,
) -> Option<JobsAction> {
    // (label, icon, tip, primary, action) in left-to-right order.
    type B = (&'static str, &'static str, &'static str, bool, JobsAction);
    let id = r.id.clone();
    let list: Vec<B> = match r.state {
        JobState::Running | JobState::Queued => vec![
            (
                text::tx().card_pause,
                ph::PAUSE,
                text::tx().jobs_pause_tip,
                false,
                JobsAction::Pause(id.clone()),
            ),
            (
                text::tx().card_cancel,
                ph::X,
                text::tx().card_cancel_tip,
                false,
                JobsAction::Cancel(id),
            ),
        ],
        JobState::Paused => vec![
            (
                text::tx().card_resume,
                ph::PLAY,
                text::tx().card_resume_tip,
                true,
                JobsAction::Resume(id.clone()),
            ),
            (
                text::tx().card_cancel,
                ph::X,
                text::tx().card_cancel_tip,
                false,
                JobsAction::Cancel(id),
            ),
        ],
        JobState::Failed => {
            let retry: B = (
                text::tx().jobs_retry,
                ph::PLAY,
                text::tx().jobs_retry_tip,
                false,
                JobsAction::Resume(id),
            );
            if r.error.as_deref().is_some_and(is_sign_in_error) {
                vec![
                    (
                        text::tx().jobs_setup_session,
                        ph::ARROW_RIGHT,
                        text::tx().jobs_setup_session_tip,
                        false,
                        JobsAction::Settings,
                    ),
                    retry,
                ]
            } else {
                vec![retry]
            }
        }
        JobState::Cancelled => vec![],
    };
    let mut out = None;
    if compact {
        // Right-aligned in the column: the last button always sits at the edge.
        let n = list.len();
        for (i, (label, icon, what, _, act)) in list.into_iter().enumerate() {
            let back = (n - 1 - i) as f32;
            let at = Rect::from_min_size(
                pos2(
                    col.right() - ICON_BTN - back * (ICON_BTN + BTN_GAP),
                    col.top(),
                ),
                vec2(ICON_BTN, ICON_BTN),
            );
            if IconBtn::new(icon, tp(label, what))
                .show_at(ui, t, at, (&r.id, label))
                .clicked()
            {
                out = Some(act);
            }
        }
        return out;
    }
    // Wide: right-aligned in the column; every action is a text button.
    {
        let mut ui = ui.new_child(
            UiBuilder::new()
                .max_rect(col)
                .layout(Layout::right_to_left(Align::Center)),
        );
        let ui = &mut ui;
        {
            ui.spacing_mut().item_spacing.x = BTN_GAP;
            for (label, icon, what, primary, act) in list.into_iter().rev() {
                let kind = if primary {
                    BtnKind::Primary
                } else {
                    BtnKind::Secondary
                };
                let clicked = Btn::new(label, tp(label, what))
                    .icon(icon)
                    .kind(kind)
                    .show(ui, t)
                    .clicked();
                if clicked {
                    out = Some(act);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jv(id: &str, state: JobState) -> JobView {
        JobView {
            video_id: id.into(),
            state,
            percent: None,
            error: None,
        }
    }

    fn ids(v: &[JobRow]) -> Vec<String> {
        v.iter().map(|r| r.id.clone()).collect()
    }

    #[test]
    fn sections_split_by_state() {
        let jobs = vec![
            jv("a", JobState::Running),
            jv("b", JobState::Queued),
            jv("c", JobState::Queued),
            jv("d", JobState::Paused),
            jv("e", JobState::Failed),
            jv("f", JobState::Cancelled),
        ];
        let s = sections(&jobs, &[]);
        assert_eq!(ids(&s.now), ["a"]);
        assert_eq!(ids(&s.next), ["b", "c"]);
        assert_eq!(ids(&s.waiting), ["d", "e"]);
        assert_eq!(s.next[1].queue_pos, Some(2));
    }

    #[test]
    fn meta_text_never_invents_numbers() {
        let mut r = sections(&[jv("a", JobState::Running)], &[]).now.remove(0);
        r.channel = Some("Veritasium".into());
        assert_eq!(
            meta_text(&r, Some("Gemini 2.5 Flash-Lite")),
            "Veritasium · Gemini 2.5 Flash-Lite"
        );
        assert_eq!(meta_text(&r, None), "Veritasium");
        r.state = JobState::Failed;
        r.percent = Some(10);
        assert_eq!(meta_text(&r, None), "Veritasium · %10'da durdu");
    }

    #[test]
    fn sign_in_failure_is_recognised() {
        assert!(is_sign_in_error(crate::messages::TR.err_yt_sign_in));
        assert!(is_sign_in_error(crate::messages::EN.err_yt_sign_in));
        assert!(!is_sign_in_error("model yanıt vermedi"));
    }

    #[test]
    fn rows_are_tall_enough_for_their_buttons() {
        // Compact rows keep their buttons side by side: one button high.
        assert!(row_height(false) >= 2.0 * PAD + ICON_BTN);
        assert!(row_height(true) > row_height(false));
    }
}
