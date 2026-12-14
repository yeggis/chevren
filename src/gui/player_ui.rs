//! The player screen above the video: chrome (back + title, progress,
//! buttons), the model and subtitle-look boxes, the status strips and the
//! incoming-link card. State and decisions are pure (tested); the drawing is
//! one pass per frame that returns [`Cmd`]s for the window to carry out.
//!
//! Nothing here covers the subtitle band (`layout::subtitle_band`); the
//! buttons never take keyboard focus, so Space stays the player's.

use std::time::{Duration, Instant};

use chrono::Local;
use eframe::egui::{
    self, Align2, Area, Color32, Context, CornerRadius, CursorIcon, FontFamily, FontId, Id, Mesh,
    Order, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2,
};
use eframe::epaint::Shadow;
use egui_phosphor::regular as icon;

use super::layout::{
    self, BAND_LINES, chrome_visible, clock, counter_cells, coverage_percent, is_behind,
    is_covered, popover_lift, popover_rect, range_fractions, step_alpha,
};
use super::strips::{Strip, StripKind, Strips, display_name};
use super::text;
use super::theme::Tokens;
use crate::config::{Config, Profile, SubtitleStyle};
use crate::events::{RunEvent, Stage};
use crate::player::mpv::{Dims, place};
use crate::subtitle_overrides::{FONT_SIZE_MAX, FONT_SIZE_MIN, MARGIN_MAX};

const BAR_H: f32 = 72.0;
/// The seek track starts this far below the bar's top.
const SEEK_TOP: f32 = 6.0;
const TOP_H: f32 = 56.0;
const SIDE: f32 = 16.0;
const BTN: f32 = 32.0;
/// A model row: name, why to pick it, where it runs.
const MODEL_ROW_H: f32 = 72.0;
/// How long a card for an incoming link waits for an answer.
const INCOMING_SECS: u64 = 12;
const ALREADY_OPEN_SECS: f32 = 1.4;
const TOAST_SECS: f32 = 1.4;
/// Subtitle size / height steps of the keys (720-px space).
const SIZE_STEP: f32 = 2.0;
const HEIGHT_STEP: f32 = 4.0;
/// Percent of the video height per unit of the 720-px space.
const PCT: f32 = 100.0 / 720.0;
/// Box opacity levels: none, light, dark.
const BOX_LEVELS: [f32; 3] = [0.0, 0.35, 0.70];
/// The playhead is "behind the translation" past this much untranslated time.
const BEHIND_SLACK_MS: u64 = 3_000;
const JUMP_HINT_SECS: u64 = 8;

// ---- pure parts ------------------------------------------------------------

/// A model of the configured chain, as the model box lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelRow {
    pub model: String,
    pub name: String,
    pub local: bool,
    /// Lines per request, for the cost of a retranslation.
    pub batch: usize,
    /// Measured quality (1-10) for the video's direction, when measured.
    pub quality: Option<f64>,
    /// Measured seconds of a 20-line request ("~1", "27-54"), when measured.
    pub secs: Option<String>,
    /// Requests left today; `None` when unlimited or unknown.
    pub remaining: Option<u32>,
    /// The best measured model that still has requests today.
    pub recommended: bool,
    /// Why to pick it (second line of the row).
    pub reason: String,
    /// Where it runs, how fast, what is left today (third line).
    pub detail: String,
}

/// The first number of a measured time ("~1", "27-54" give 1, 27).
fn secs_low(s: &str) -> Option<f64> {
    let digits: String = s
        .trim_start_matches(|c: char| !c.is_ascii_digit())
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    digits.parse().ok()
}

/// The configured models in chain order, each distinct model once, with what
/// is known about each (measured quality and time for `from` -> `to`, today's
/// requests left from `usage`). Nothing is guessed: an unknown stays unsaid.
pub fn models_from_config(
    cfg: &Config,
    from: &str,
    to: &str,
    usage: Option<&crate::usage::UsageReport>,
) -> Vec<ModelRow> {
    let mut rows: Vec<ModelRow> = Vec::new();
    for e in &cfg.engines {
        let kind = match e.kind {
            crate::config::EngineKind::Gemini => "gemini",
            crate::config::EngineKind::OpenaiCompat => "openai_compat",
        };
        for m in &e.models {
            if rows.iter().any(|r| &r.model == m) {
                continue;
            }
            let q = crate::model_quality::lookup(kind, m, from, to);
            // Keys of one model add up; one unlimited key makes it unlimited.
            let slots: Vec<_> = usage
                .map(|u| {
                    u.models
                        .iter()
                        .filter(|x| x.engine == kind && &x.model == m)
                        .collect()
                })
                .unwrap_or_default();
            let remaining = (!slots.is_empty() && slots.iter().all(|x| x.remaining.is_some()))
                .then(|| slots.iter().filter_map(|x| x.remaining).sum());
            rows.push(ModelRow {
                model: m.clone(),
                name: display_name(m),
                local: e.profile() == Profile::Local,
                batch: e.batch_lines_limit().unwrap_or(cfg.batch_lines).max(1),
                quality: q.and_then(|q| q.overall),
                secs: q.and_then(|q| q.secs_per_20_lines.clone()),
                remaining,
                recommended: false,
                reason: String::new(),
                detail: String::new(),
            });
        }
    }
    // Two ids that read alike (unknown families) are told apart by the id.
    let names: Vec<String> = rows.iter().map(|r| r.name.clone()).collect();
    for r in &mut rows {
        if names.iter().filter(|n| **n == r.name).count() > 1 {
            r.name = format!("{} ({})", r.name, r.model);
        }
    }
    describe(&mut rows);
    rows
}

/// Marks the recommended row and writes each row's two hint lines.
fn describe(rows: &mut [ModelRow]) {
    let best = (rows.len() > 1)
        .then(|| {
            rows.iter()
                .enumerate()
                .filter(|(_, r)| r.remaining != Some(0))
                .filter_map(|(i, r)| r.quality.map(|q| (i, q)))
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        })
        .flatten();
    let fastest = rows
        .iter()
        .filter_map(|r| r.secs.as_deref().and_then(secs_low))
        .fold(f64::INFINITY, f64::min);
    let best_secs = best.and_then(|i| rows[i].secs.as_deref().and_then(secs_low));
    let best_quality = best.and_then(|i| rows[i].quality);
    for (i, r) in rows.iter_mut().enumerate() {
        r.recommended = best == Some(i);
        let my_secs = r.secs.as_deref().and_then(secs_low);
        r.reason = if r.recommended {
            let both = my_secs.is_some_and(|s| s <= fastest);
            format!(
                "{} · {}",
                text::tx().model_best,
                if both {
                    text::tx().model_best_quality_speed
                } else {
                    text::tx().model_best_quality
                }
            )
        } else {
            let slower = my_secs.zip(best_secs).is_some_and(|(m, b)| m > b);
            let lower = r.quality.zip(best_quality).is_some_and(|(m, b)| m < b);
            match (r.local, r.quality) {
                (true, _) if slower => text::tx().model_slower_offline.to_string(),
                (true, None) => format!(
                    "{} · {}",
                    text::tx().model_offline,
                    text::tx().model_unmeasured
                ),
                (true, Some(_)) => text::tx().model_offline.to_string(),
                (false, None) => text::tx().model_unmeasured.to_string(),
                (false, Some(_)) if lower => text::tx().model_lower_quality.to_string(),
                (false, Some(_)) => String::new(),
            }
        };
        let mut parts = vec![if r.local {
            text::tx().model_local.to_string()
        } else {
            text::tx().model_cloud.to_string()
        }];
        if let Some(s) = &r.secs {
            parts.push(text::model_secs(s));
        }
        match r.remaining {
            Some(0) => parts.push(text::tx().model_quota_spent.to_string()),
            Some(n) if !r.local => parts.push(text::model_quota_left(n)),
            _ => {}
        }
        r.detail = parts.join(" · ");
    }
}

/// Requests a retranslation of `lines` lines takes at `batch` lines each.
pub fn retranslate_cost(lines: usize, batch: usize) -> usize {
    lines.div_ceil(batch.max(1))
}

/// Which of none / light / dark `opacity` is closest to (0, 1, 2).
pub fn box_level(opacity: f32) -> usize {
    (0..BOX_LEVELS.len())
        .min_by(|a, b| {
            let (da, db) = (
                (BOX_LEVELS[*a] - opacity).abs(),
                (BOX_LEVELS[*b] - opacity).abs(),
            );
            da.total_cmp(&db)
        })
        .unwrap_or(2)
}

/// What the waiting line needs to know.
#[derive(Debug, Clone, Default)]
pub struct WaitInput {
    /// The latest stage and the seconds since it began.
    pub stage: Option<(Stage, u64)>,
    pub first_sub: bool,
    /// Seconds of a minute-limit wait still to go.
    pub rate_left: Option<u64>,
    pub translating: bool,
    /// The playhead is past everything translated (and nothing covers it).
    pub behind: bool,
    /// The user just jumped to untranslated ground.
    pub jumped: bool,
    pub model_name: String,
    pub model_local: bool,
}

/// The text shown where the subtitle goes while there is none: at most two
/// lines. `None` when nothing is to be said (silence is silent).
pub fn waiting_lines(w: &WaitInput) -> Option<Vec<String>> {
    if let Some(n) = w.rate_left.filter(|n| *n > 0) {
        return Some(vec![text::wait_rate_limit(n)]);
    }
    if !w.first_sub {
        let (stage, secs) = w.stage.as_ref()?;
        let head = match stage {
            Stage::Preparing { .. } => {
                text::wait_with_secs(text::tx().wait_preparing_speech, *secs)
            }
            Stage::FetchingCaptions => text::wait_with_secs(text::tx().wait_fetching, *secs),
            Stage::Transcribing => text::wait_with_secs(text::tx().wait_transcribing, *secs),
            Stage::Translating if w.model_local => text::wait_preparing_model(&w.model_name, *secs),
            Stage::Translating => text::wait_with_secs(text::tx().wait_translating, *secs),
        };
        let mut lines = vec![head];
        let speech = matches!(stage, Stage::Preparing { .. } | Stage::Transcribing);
        if w.model_local {
            lines.push(
                if speech {
                    text::tx().wait_vram
                } else {
                    text::tx().wait_first_local
                }
                .to_string(),
            );
        }
        return Some(lines);
    }
    if w.translating && w.behind {
        let t = if w.jumped {
            text::tx().wait_jumped
        } else {
            text::tx().wait_behind
        };
        return Some(vec![t.to_string()]);
    }
    None
}

/// The window's rectangle with the video fitted in (aspect kept, never
/// scaled by the chrome).
pub fn fit_video(win: Rect, size: Option<(f32, f32)>) -> Rect {
    let Some((w, h)) = size.filter(|(w, h)| *w > 0.0 && *h > 0.0) else {
        return win;
    };
    let k = (win.width() / w).min(win.height() / h);
    Rect::from_center_size(win.center(), vec2(w * k, h * k))
}

/// What the window draws with the player's own OSD (mpv `osd-overlay`).
#[derive(Debug, Clone, PartialEq)]
pub struct Overlay {
    pub lines: Vec<String>,
    /// Window size in points and the points-to-pixels factor.
    pub win: (f32, f32),
    pub ppp: f32,
    /// Distance from the window bottom (720-space) and size of the subtitle.
    pub margin: u32,
    pub font_size: f32,
    pub opacity: f32,
}

/// `{`, `}` and `\` would be read as ASS markup.
fn ass_escape(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '{' | '}' | '\\' | '\n' | '\r' => ' ',
            c => c,
        })
        .collect()
}

/// ASS event text and the pixel size it is meant for, in the subtitle's
/// own place, size and box.
pub fn overlay_ass(o: &Overlay) -> (String, u32, u32) {
    let (w, h) = ((o.win.0 * o.ppp).round(), (o.win.1 * o.ppp).round());
    let k = h / 720.0;
    let fs = o.font_size * k;
    let pad = (0.3 * fs).round();
    let y = (h - o.margin as f32 * k).round();
    let alpha = ((1.0 - o.opacity.clamp(0.0, 1.0)) * 255.0).round() as u8;
    let body = o
        .lines
        .iter()
        .map(|l| ass_escape(l))
        .collect::<Vec<_>>()
        .join("\\N");
    let text = format!(
        "{{\\an2\\pos({},{y})\\fnInter Medium\\fs{}\\bord{pad}\\shad0\\1c&HCCD4D8&\\3c&H000000&\\3a&H{alpha:02X}&}}{body}",
        (w / 2.0).round(),
        fs.round(),
    );
    (text, w as u32, h as u32)
}

/// A request for the window to carry out.
#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    Back,
    TogglePause,
    SeekTo(f64),
    Volume(i32),
    ToggleMute,
    ToggleFullscreen,
    ToggleSubs,
    StopTranslation,
    /// Subtitle height and size changed (720-px space).
    SubSet {
        margin: u32,
        font_size: f32,
    },
    /// Box opacity chosen (persisted).
    SubBox(f32),
    /// The box turns 40 % clear while a slider is dragged.
    DimBox(bool),
    /// The window's controls are up: the subtitle sits above them.
    Controls(bool),
    /// A box stands over the subtitle: keep it this many (real) px higher
    /// while the controls are up; 0 = none.
    Lift(u32),
    Overlay(Option<Overlay>),
    Retranslate {
        model: String,
        swap: bool,
    },
    RestorePrev,
    AnswerWhisper(bool),
    Retry(String),
    CopyLog(String),
    OpenIncoming {
        input: String,
        start_secs: u64,
    },
}

/// Playback facts read from the player once per frame.
#[derive(Debug, Clone, Default)]
pub struct Media {
    pub pos: f64,
    pub duration: Option<f64>,
    pub paused: bool,
    pub volume: f64,
    pub muted: bool,
    pub buffering: bool,
    /// Displayed video size in pixels.
    pub video_size: Option<(f32, f32)>,
    pub fullscreen: bool,
}

/// What the screen needs from the app each frame.
pub struct Env<'a> {
    pub t: &'a Tokens,
    pub models: &'a [ModelRow],
    pub reduce_motion: bool,
    pub has_prev: bool,
    pub from: &'a str,
    pub to: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Pop {
    Model,
    Look,
}

struct Incoming {
    input: String,
    start_secs: u64,
    label: String,
    since: Instant,
}

pub struct PlayerUi {
    // The video
    pub title: String,
    video_id: Option<String>,
    // Translation state
    ranges: Vec<(u64, u64)>,
    total: usize,
    translating: bool,
    first_sub: bool,
    stage: Option<(Stage, Instant)>,
    rate: Option<(Instant, u64)>,
    stopped_note: bool,
    jumped_at: Option<Instant>,
    active_model: Option<String>,
    models: Vec<ModelRow>,
    selected_model: Option<String>,
    swap: bool,
    // Look
    style: SubtitleStyle,
    // Chrome
    alpha: f32,
    last_activity: Instant,
    last_frame: Instant,
    dt: f32,
    popover: Option<Pop>,
    popover_anim: f32,
    model_anchor: Rect,
    look_anchor: Rect,
    /// The extra subtitle lift last sent for an open box (real px).
    sent_extra_lift: u32,
    seeking: Option<f32>,
    slider_drag: bool,
    sent_lift: bool,
    sent_overlay: Option<Overlay>,
    prev_pos: f64,
    // Notes
    strips: Strips,
    incoming: Option<Incoming>,
    already_open: Option<Instant>,
    toast: Option<(String, Instant)>,
    hit: Vec<Rect>,
}

impl Default for PlayerUi {
    fn default() -> Self {
        let now = Instant::now();
        PlayerUi {
            title: String::new(),
            video_id: None,
            ranges: Vec::new(),
            total: 0,
            translating: false,
            first_sub: false,
            stage: None,
            rate: None,
            stopped_note: false,
            jumped_at: None,
            active_model: None,
            models: Vec::new(),
            selected_model: None,
            swap: false,
            style: SubtitleStyle::default(),
            alpha: 1.0,
            last_activity: now,
            last_frame: now,
            dt: 0.0,
            popover: None,
            popover_anim: 0.0,
            model_anchor: Rect::NOTHING,
            look_anchor: Rect::NOTHING,
            sent_extra_lift: 0,
            seeking: None,
            slider_drag: false,
            sent_lift: false,
            sent_overlay: None,
            prev_pos: 0.0,
            strips: Strips::default(),
            incoming: None,
            already_open: None,
            toast: None,
            hit: Vec::new(),
        }
    }
}

impl PlayerUi {
    /// A video is being opened: forget the last one's state. `model` is the
    /// one that translates first.
    pub fn begin(&mut self, models: Vec<ModelRow>, style: SubtitleStyle, model: Option<String>) {
        *self = PlayerUi {
            active_model: model.or_else(|| models.first().map(|m| m.model.clone())),
            selected_model: None,
            models,
            style,
            translating: true,
            ..PlayerUi::default()
        };
    }

    /// The rows read again (today's requests left moved).
    pub fn set_models(&mut self, models: Vec<ModelRow>) {
        self.models = models;
    }

    pub fn models(&self) -> &[ModelRow] {
        &self.models
    }

    /// The model that translates now (after a pick, or a quota fallback).
    pub fn set_active_model(&mut self, model: &str) {
        self.active_model = Some(model.to_string());
        self.selected_model = None;
    }

    pub fn active_model(&self) -> Option<&str> {
        self.active_model.as_deref()
    }

    pub fn video_id(&self) -> Option<&str> {
        self.video_id.as_deref()
    }

    pub fn translating(&self) -> bool {
        self.translating
    }

    pub fn style(&self) -> &SubtitleStyle {
        &self.style
    }

    /// The translation was stopped by the user.
    pub fn note_stopped(&mut self) {
        self.translating = false;
        self.stopped_note = true;
        self.rate = None;
    }

    /// The user seeked: ground that is not translated yet gets "brought forward".
    pub fn note_seek(&mut self) {
        self.jumped_at = Some(Instant::now());
    }

    pub fn toast(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Instant::now()));
    }

    /// Esc closes one layer: an open box, then the incoming-link card, then
    /// the top strip. `None` when there is none, so the caller leaves the video.
    pub fn back(&mut self) -> Option<Vec<Cmd>> {
        if self.popover.take().is_some() || self.incoming.take().is_some() {
            return Some(Vec::new());
        }
        let first = self.strips.items().first()?;
        let cmds = if matches!(
            first.kind,
            StripKind::Whisper {
                downloading: false,
                ..
            }
        ) {
            vec![Cmd::AnswerWhisper(false)]
        } else {
            Vec::new()
        };
        self.strips.dismiss(0);
        Some(cmds)
    }

    /// Translated ranges already known when the video opens (the cache);
    /// a first `Translated` event replaces them.
    pub fn seed_coverage(&mut self, ranges: Vec<(u64, u64)>, total: usize) {
        if self.ranges.is_empty() {
            self.ranges = ranges;
            self.total = total;
        }
    }

    /// Key steps for the subtitle size / height; `None` at the limits.
    pub fn step_sub(&mut self, size_steps: i32, height_steps: i32) -> Option<Cmd> {
        let font = (self.style.font_size + size_steps as f32 * SIZE_STEP)
            .clamp(FONT_SIZE_MIN, FONT_SIZE_MAX);
        let margin = (self.style.margin as i64 + i64::from(height_steps) * HEIGHT_STEP as i64)
            .clamp(0, i64::from(MARGIN_MAX)) as u32;
        if font == self.style.font_size && margin == self.style.margin {
            return None;
        }
        self.style.font_size = font;
        self.style.margin = margin;
        if size_steps != 0 {
            self.toast(text::toast_sub_size(font * PCT));
        } else {
            self.toast(text::toast_sub_height(margin as f32 * PCT));
        }
        Some(Cmd::SubSet {
            margin,
            font_size: font,
        })
    }

    /// A link came in while a video is open: ask what to do with it.
    pub fn incoming(&mut self, input: String, start_secs: u64, label: String, same_video: bool) {
        if same_video {
            self.already_open = Some(Instant::now());
        } else {
            self.incoming = Some(Incoming {
                input,
                start_secs,
                label,
                since: Instant::now(),
            });
        }
    }

    /// Takes in one run event.
    pub fn on_event(&mut self, e: &RunEvent) {
        match e {
            RunEvent::VideoInfo {
                video_id, title, ..
            } => {
                self.video_id = Some(video_id.clone());
                self.title = title.clone();
            }
            // Events queued before a stop arrive after it; they must not
            // bring "translating" back (a new video starts from `begin`).
            RunEvent::Stage { .. } | RunEvent::RateLimited { .. } if self.stopped_note => {}
            RunEvent::Stage { stage, since } => {
                self.stage = Some((stage.clone(), *since));
                self.translating = true;
            }
            RunEvent::FirstSub => self.first_sub = true,
            RunEvent::TranslationDone => {
                self.first_sub = true;
                self.translating = false;
                self.stage = None;
                self.rate = None;
            }
            RunEvent::Translated { ranges, total, .. } => {
                self.ranges = ranges.clone();
                self.total = *total;
            }
            RunEvent::RateLimited { wait_secs, .. } => {
                self.rate = Some((Instant::now(), *wait_secs));
            }
            RunEvent::DailyQuotaHit {
                next_model: Some(m),
                ..
            } => self.active_model = Some(m.clone()),
            RunEvent::Finished(_) => {
                self.translating = false;
                self.rate = None;
            }
            RunEvent::Error { .. } => {
                self.translating = false;
                self.stage = None;
                self.rate = None;
            }
            _ => {}
        }
        self.strips.on_event(e, &Local);
    }

    fn rate_left(&self, now: Instant) -> Option<u64> {
        let (at, secs) = self.rate?;
        let left = secs.saturating_sub(now.saturating_duration_since(at).as_secs());
        (left > 0).then_some(left)
    }

    fn wait_input(&self, now: Instant, pos_ms: u64) -> WaitInput {
        let row = self
            .active_model
            .as_ref()
            .and_then(|m| self.models.iter().find(|r| &r.model == m));
        WaitInput {
            stage: self
                .stage
                .as_ref()
                .map(|(s, since)| (s.clone(), now.saturating_duration_since(*since).as_secs())),
            first_sub: self.first_sub,
            rate_left: self.rate_left(now),
            translating: self.translating,
            behind: !is_covered(&self.ranges, pos_ms)
                && is_behind(&self.ranges, pos_ms, BEHIND_SLACK_MS),
            jumped: self
                .jumped_at
                .is_some_and(|t| now.saturating_duration_since(t).as_secs() < JUMP_HINT_SECS),
            model_name: row.map_or_else(
                || {
                    self.active_model
                        .as_deref()
                        .map(display_name)
                        .unwrap_or_default()
                },
                |r| r.name.clone(),
            ),
            model_local: row.is_some_and(|r| r.local),
        }
    }

    // ---- drawing -------------------------------------------------------

    /// Draws one frame; returns what the window should do.
    pub fn show(&mut self, ctx: &Context, env: &Env, media: &Media) -> Vec<Cmd> {
        let mut out = Vec::new();
        let now = Instant::now();
        let dt = now
            .saturating_duration_since(self.last_frame)
            .as_secs_f32()
            .min(0.1);
        self.last_frame = now;
        self.dt = dt;
        self.hit.clear();
        let win = ctx.screen_rect();

        // Activity: the mouse or a key keeps the chrome up.
        let (moved, pointer) = ctx.input(|i| {
            let busy = i.pointer.is_moving()
                || i.pointer.any_down()
                || i.events.iter().any(|e| {
                    matches!(
                        e,
                        egui::Event::Key { pressed: true, .. } | egui::Event::MouseWheel { .. }
                    )
                });
            (busy, i.pointer.hover_pos())
        });
        if moved {
            self.last_activity = now;
        }
        // Only a box or a drag holds the controls up: a pointer resting on
        // the bar does not (they hide after 2 s of stillness).
        let held = self.popover.is_some() || self.seeking.is_some() || self.slider_drag;
        let idle = now.saturating_duration_since(self.last_activity);
        let visible = chrome_visible(idle, held);
        let before = self.alpha;
        self.alpha = step_alpha(self.alpha, visible, dt, env.reduce_motion);
        if self.alpha != before {
            ctx.request_repaint();
        }
        if visible && !held {
            ctx.request_repaint_after(
                layout::IDLE_HIDE.saturating_sub(idle) + Duration::from_millis(20),
            );
        }
        // The subtitle goes up with the controls and comes down when they are gone.
        let lifted = visible || self.alpha > 0.0;
        if lifted != self.sent_lift {
            self.sent_lift = lifted;
            out.push(Cmd::Controls(lifted));
        }
        if !visible && self.alpha == 0.0 && pointer.is_some() {
            ctx.set_cursor_icon(CursorIcon::None);
        }

        // Geometry
        let video = fit_video(win, media.video_size);
        let dims = Dims {
            win_h: win.height(),
            mt: (video.top() - win.top()).max(0.0),
            mb: (win.bottom() - video.bottom()).max(0.0),
        };
        // An open box stays on its button; the subtitle goes up over it.
        let lift = match self.popover_target(env, win) {
            Some(pop) if lifted => popover_lift(pop, win, |extra| {
                layout::placed_band(win, video, BAND_LINES, &self.lifted_style(extra), true)
            }),
            _ => 0,
        };
        let shown_style = self.lifted_style(lift);
        let placed = place(&shown_style, Some(dims), lifted);
        let band = layout::placed_band(win, video, BAND_LINES, &shown_style, lifted);
        let lift_real = (lift as f32 * ctx.pixels_per_point()).round() as u32;
        if lift_real != self.sent_extra_lift {
            self.sent_extra_lift = lift_real;
            out.push(Cmd::Lift(lift_real));
        }

        // The waiting line / the preview, in the subtitle's own place.
        let pos_ms = (media.pos.max(0.0) * 1000.0) as u64;
        let preview = self.popover == Some(Pop::Look) && !is_covered(&self.ranges, pos_ms);
        let lines = if preview {
            Some(vec![text::tx().preview_line.to_string()])
        } else {
            // Where a translated line already stands there is nothing to wait for.
            waiting_lines(&self.wait_input(now, pos_ms))
                .filter(|_| !is_covered(&self.ranges, pos_ms))
        };
        if lines.is_some() && (self.stage.is_some() || self.rate.is_some()) {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        let overlay = lines.map(|lines| Overlay {
            lines,
            win: (win.width(), win.height()),
            ppp: ctx.pixels_per_point(),
            margin: placed.mpv_margin,
            font_size: placed.style.font_size,
            opacity: self.style.background_opacity,
        });
        if overlay != self.sent_overlay {
            self.sent_overlay = overlay.clone();
            out.push(Cmd::Overlay(overlay));
        }

        // Pieces
        if self.alpha > 0.0 {
            self.chrome(ctx, env, media, win, band, &mut out);
        }
        self.popovers(ctx, env, media, win, &mut out);
        self.notes(ctx, env, win, band, &mut out);

        // A click on the video itself: close a box, or play/pause.
        let (clicked, double) = ctx.input(|i| {
            (
                i.pointer.primary_clicked(),
                i.pointer
                    .button_double_clicked(egui::PointerButton::Primary),
            )
        });
        if let Some(p) = pointer
            && win.contains(p)
            && !self.hit.iter().any(|r| r.contains(p))
        {
            if clicked && self.popover.take().is_none() {
                out.push(Cmd::TogglePause);
            }
            if double {
                out.push(Cmd::ToggleFullscreen);
            }
            let scroll = ctx.input(|i| i.raw_scroll_delta.y);
            if scroll != 0.0 && self.popover.is_none() {
                out.push(Cmd::Volume(if scroll > 0.0 { 5 } else { -5 }));
            }
        }
        self.prev_pos = media.pos;
        out
    }

    fn chrome(
        &mut self,
        ctx: &Context,
        env: &Env,
        media: &Media,
        win: Rect,
        _band: Rect,
        out: &mut Vec<Cmd>,
    ) {
        let t = env.t;
        let top_rect = Rect::from_min_max(win.min, pos2(win.right(), win.top() + TOP_H));
        let bar = Rect::from_min_max(pos2(win.left(), win.bottom() - BAR_H), win.max);
        self.hit.push(top_rect);
        self.hit.push(bar);
        let alpha = self.alpha;
        let ease = layout::ease_out(alpha);
        Area::new(Id::new("player-chrome"))
            .order(Order::Middle)
            .fixed_pos(win.min)
            .interactable(false)
            .show(ctx, |ui| {
                ui.set_opacity(ease);
                ui.allocate_exact_size(win.size(), Sense::hover());
                let p = ui.painter().clone();
                // Soft darkening behind the controls.
                gradient(
                    &p,
                    Rect::from_min_max(pos2(win.left(), win.bottom() - 140.0), win.max),
                    Color32::TRANSPARENT,
                    Color32::from_black_alpha(178),
                );
                gradient(
                    &p,
                    Rect::from_min_max(win.min, pos2(win.right(), win.top() + 88.0)),
                    Color32::from_black_alpha(120),
                    Color32::TRANSPARENT,
                );

                // Top: back and title
                let back =
                    Rect::from_min_size(pos2(win.left() + SIDE, win.top() + 12.0), vec2(BTN, BTN));
                if icon_button(ui, t, back, "back", icon::ARROW_LEFT, text::tx().back).clicked() {
                    out.push(Cmd::Back);
                }
                let title = if self.title.is_empty() && self.video_id.is_none() {
                    text::tx().opening.to_string()
                } else {
                    self.title.clone()
                };
                let tx = back.right() + 12.0;
                let maxw = (win.right() - tx - 360.0).max(120.0);
                text_clipped(
                    ui,
                    &title,
                    pos2(tx, back.center().y),
                    maxw,
                    FontId::new(15.0, FontFamily::Name(text::FAMILY_SEMIBOLD.into())),
                    t.text,
                );

                // Bottom: progress
                let dur = media.duration.filter(|d| *d > 0.0);
                let track = Rect::from_min_max(
                    pos2(win.left() + SIDE, bar.top() + SEEK_TOP),
                    pos2(win.right() - SIDE, bar.top() + 22.0),
                );
                let line_y = track.center().y;
                let resp = ui.interact(track, Id::new("progress"), Sense::CLICK | Sense::DRAG);
                if resp.hovered() || resp.dragged() {
                    ctx.set_cursor_icon(CursorIcon::PointingHand);
                }
                let frac_at = |x: f32| ((x - track.left()) / track.width()).clamp(0.0, 1.0);
                if let Some(d) = dur {
                    if (resp.dragged() || resp.drag_started())
                        && let Some(pt) = resp.interact_pointer_pos()
                    {
                        self.seeking = Some(frac_at(pt.x));
                    }
                    if resp.drag_stopped() {
                        if let Some(f) = self.seeking.take() {
                            out.push(Cmd::SeekTo(f as f64 * d));
                            self.jumped_at = Some(Instant::now());
                        }
                    } else if resp.clicked() {
                        if let Some(pt) = resp.interact_pointer_pos() {
                            out.push(Cmd::SeekTo(frac_at(pt.x) as f64 * d));
                            self.jumped_at = Some(Instant::now());
                        }
                        self.seeking = None;
                    }
                }
                let played = self
                    .seeking
                    .map(f64::from)
                    .or_else(|| dur.map(|d| (media.pos / d).clamp(0.0, 1.0)))
                    .unwrap_or(0.0) as f32;
                let x_of = |f: f32| track.left() + f * track.width();
                // Translated ranges: a plain 2 px line above the progress line.
                let hat_y = line_y - 7.0;
                let dur_ms = dur.map_or(0, |d| (d * 1000.0) as u64);
                let fr = range_fractions(&self.ranges, dur_ms);
                for (a, b) in &fr {
                    p.rect_filled(
                        Rect::from_min_max(
                            pos2(x_of(*a), hat_y - 1.0),
                            pos2(x_of(*b), hat_y + 1.0),
                        ),
                        0.0,
                        Color32::from_white_alpha(153),
                    );
                }
                // Still being translated: the same line, dashed.
                if self.translating && dur.is_some() {
                    for (a, b) in layout::uncovered(&fr) {
                        for s in Shape::dashed_line(
                            &[pos2(x_of(a), hat_y), pos2(x_of(b), hat_y)],
                            Stroke::new(2.0_f32, Color32::from_white_alpha(110)),
                            5.0,
                            4.0,
                        ) {
                            p.add(s);
                        }
                    }
                }
                // Playback: the track and what has been played (4 px).
                p.rect_filled(
                    Rect::from_min_max(
                        pos2(track.left(), line_y - 2.0),
                        pos2(track.right(), line_y + 2.0),
                    ),
                    2.0,
                    Color32::from_white_alpha(46),
                );
                p.rect_filled(
                    Rect::from_min_max(
                        pos2(track.left(), line_y - 2.0),
                        pos2(x_of(played), line_y + 2.0),
                    ),
                    2.0,
                    t.text,
                );
                if resp.hovered() || self.seeking.is_some() {
                    p.circle_filled(pos2(x_of(played), line_y), 6.0, t.text);
                }

                // Bottom row
                let row_y = bar.top() + 28.0;
                let row = |x: f32| Rect::from_min_size(pos2(x, row_y), vec2(BTN, BTN));
                let mut x = win.left() + SIDE;
                let (ic, label) = if media.paused {
                    (icon::PLAY, text::tx().play)
                } else {
                    (icon::PAUSE, text::tx().pause)
                };
                if icon_button(ui, t, row(x), "play", ic, label).clicked() {
                    out.push(Cmd::TogglePause);
                }
                x += BTN + 4.0;
                let (vic, vlabel) = if media.muted || media.volume <= 0.0 {
                    (icon::SPEAKER_X, text::tx().unmute)
                } else if media.volume < 50.0 {
                    (icon::SPEAKER_LOW, text::tx().mute)
                } else {
                    (icon::SPEAKER_HIGH, text::tx().mute)
                };
                if icon_button(ui, t, row(x), "mute", vic, vlabel).clicked() {
                    out.push(Cmd::ToggleMute);
                }
                x += BTN + 8.0;
                let shown = self
                    .seeking
                    .zip(dur)
                    .map_or(media.pos, |(f, d)| f as f64 * d);
                let counter = match dur {
                    Some(d) => format!("{} / {}", clock(shown), clock(d)),
                    None => clock(shown),
                };
                draw_counter(ui, &counter, pos2(x, row_y + BTN / 2.0), t.text);

                // Right side, from the right: full screen, Aa, model.
                let mut rx = win.right() - SIDE - BTN;
                let (fic, flabel) = if media.fullscreen {
                    (icon::CORNERS_IN, text::tx().leave_fullscreen)
                } else {
                    (icon::CORNERS_OUT, text::tx().fullscreen)
                };
                if icon_button(ui, t, row(rx), "fullscreen", fic, flabel).clicked() {
                    out.push(Cmd::ToggleFullscreen);
                }
                rx -= BTN + 4.0;
                let aa = row(rx);
                if icon_button_on(
                    ui,
                    t,
                    aa,
                    "look",
                    icon::TEXT_AA,
                    text::tx().sub_look,
                    self.popover == Some(Pop::Look),
                )
                .clicked()
                {
                    self.toggle(Pop::Look);
                }
                self.anchors_set(Pop::Look, aa);
                rx -= 4.0;
                if let Some(name) = self.active_model.as_deref().map(display_name)
                    && !self.models.is_empty()
                {
                    let w = text_width(ui, &name, label_font()) + 24.0 + 18.0;
                    let r = Rect::from_min_size(pos2(rx - w, row_y), vec2(w, BTN));
                    // The name; the caret is drawn from the icon font on its own.
                    if self.popover == Some(Pop::Model) {
                        ui.painter().rect_filled(r, 6.0, t.line);
                    }
                    if pill_button(ui, t, r, "model", "", false).clicked() {
                        self.toggle(Pop::Model);
                    }
                    ui.painter().text(
                        pos2(r.left() + 12.0, r.center().y),
                        Align2::LEFT_CENTER,
                        &name,
                        label_font(),
                        t.text,
                    );
                    ui.painter().text(
                        pos2(r.right() - 12.0, r.center().y),
                        Align2::RIGHT_CENTER,
                        icon::CARET_DOWN,
                        icon_font(14.0),
                        t.text,
                    );
                    self.anchors_set(Pop::Model, r);
                    rx = r.left() - 12.0;
                }
                // Translation progress, left of the buttons.
                self.progress_note(ui, t, media, dur_ms, rx, row_y, out);
            });
    }

    #[allow(clippy::too_many_arguments)]
    fn progress_note(
        &mut self,
        ui: &mut Ui,
        t: &Tokens,
        media: &Media,
        dur_ms: u64,
        right: f32,
        row_y: f32,
        out: &mut Vec<Cmd>,
    ) {
        let _ = media;
        let cy = row_y + BTN / 2.0;
        if self.translating && dur_ms > 0 {
            let pct = coverage_percent(&self.ranges, dur_ms);
            if pct < 100 {
                let stop_w = text_width(ui, text::tx().stop, label_font()) + 20.0;
                let stop = Rect::from_min_size(pos2(right - stop_w, cy - 14.0), vec2(stop_w, 28.0));
                if pill_button(ui, t, stop, "stop", text::tx().stop, false).clicked() {
                    out.push(Cmd::StopTranslation);
                }
                let s = format!(
                    "{} · {} ·",
                    text::tx().translating,
                    text::percent(pct.min(100) as u8)
                );
                let w = text_width(ui, &s, label_font());
                ui.painter().text(
                    pos2(stop.left() - 8.0 - w, cy),
                    Align2::LEFT_CENTER,
                    s,
                    label_font(),
                    t.text2,
                );
            }
        } else if self.stopped_note {
            let w = text_width(ui, text::tx().translation_stopped, label_font());
            ui.painter().text(
                pos2(right - w, cy),
                Align2::LEFT_CENTER,
                text::tx().translation_stopped,
                label_font(),
                t.text2,
            );
        }
    }

    fn toggle(&mut self, p: Pop) {
        self.popover = if self.popover == Some(p) {
            None
        } else {
            Some(p)
        };
        self.popover_anim = 0.0;
    }

    fn anchors_set(&mut self, p: Pop, r: Rect) {
        match p {
            Pop::Model => self.model_anchor = r,
            Pop::Look => self.look_anchor = r,
        }
    }
}

// ---- boxes, strips, notes --------------------------------------------------

/// What a strip button asked for.
enum StripAct {
    Dismiss,
    Stop,
    Download,
    Decline,
    Retry(String),
    Copy(String),
}

impl PlayerUi {
    /// Carries out what strip buttons asked for (last strip first, so the
    /// indexes stay valid).
    fn run_strip_acts(&mut self, acts: Vec<(usize, StripAct)>, out: &mut Vec<Cmd>) {
        for (i, a) in acts.into_iter().rev() {
            match a {
                StripAct::Dismiss => self.strips.dismiss(i),
                StripAct::Stop => {
                    out.push(Cmd::StopTranslation);
                    self.strips.dismiss(i);
                }
                StripAct::Download => {
                    self.strips.whisper_downloading();
                    out.push(Cmd::AnswerWhisper(true));
                }
                StripAct::Decline => {
                    out.push(Cmd::AnswerWhisper(false));
                    self.strips.dismiss(i);
                }
                StripAct::Retry(model) => {
                    out.push(Cmd::Retry(model));
                    self.strips.dismiss(i);
                }
                StripAct::Copy(text) => out.push(Cmd::CopyLog(text)),
            }
        }
    }

    /// The questions the run waits on, as plain rows for the screen without
    /// an embedded video (external player, no playback): the speech-model
    /// download, a used-up allowance, an unreachable model. Errors are shown
    /// by the caller's status line.
    pub fn simple_strips(&mut self, ui: &mut Ui) -> Vec<Cmd> {
        let mut acts: Vec<(usize, StripAct)> = Vec::new();
        for (i, s) in self.strips.items().iter().enumerate() {
            let downloading = matches!(
                s.kind,
                StripKind::Whisper {
                    downloading: true,
                    ..
                }
            );
            if matches!(s.kind, StripKind::Error) {
                continue;
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(if downloading {
                    text::tx().strip_downloading
                } else {
                    s.text.as_str()
                });
                if downloading {
                    return;
                }
                match &s.kind {
                    StripKind::Whisper { .. } => {
                        if ui.button(text::tx().strip_download).clicked() {
                            acts.push((i, StripAct::Download));
                        }
                        if ui.button(text::tx().strip_close).clicked() {
                            acts.push((i, StripAct::Decline));
                        }
                    }
                    StripKind::Quota { .. } => {
                        if ui.button(text::tx().stop).clicked() {
                            acts.push((i, StripAct::Stop));
                        }
                        if ui.button(text::tx().strip_close).clicked() {
                            acts.push((i, StripAct::Dismiss));
                        }
                    }
                    StripKind::Unreachable => {
                        if ui.button(text::tx().strip_retry).clicked() {
                            acts.push((i, StripAct::Retry(s.model.clone().unwrap_or_default())));
                        }
                        if ui.button(text::tx().strip_close).clicked() {
                            acts.push((i, StripAct::Dismiss));
                        }
                    }
                    StripKind::Error => {}
                }
            });
        }
        let mut out = Vec::new();
        self.run_strip_acts(acts, &mut out);
        out
    }
}

impl PlayerUi {
    /// Height of the model box's content: rows, direction line, the wide
    /// button and the optional restore line, each with the 8 px between items.
    fn model_content_height(&self, env: &Env) -> f32 {
        let rows = self.models.len() as f32 * (MODEL_ROW_H + 8.0);
        let prev = if env.has_prev { 36.0 + 4.0 + 8.0 } else { 0.0 };
        rows + 8.0 + (36.0 + 8.0) + 8.0 + (40.0 + 8.0) + prev + 24.0 + 4.0
    }

    #[allow(clippy::too_many_arguments)]
    fn popovers(&mut self, ctx: &Context, env: &Env, media: &Media, win: Rect, out: &mut Vec<Cmd>) {
        let Some(pop) = self.popover else {
            self.popover_anim = 0.0;
            return;
        };
        let t = env.t;
        let Some(rect) = self.popover_target(env, win) else {
            return;
        };
        if rect.height() < 1.0 {
            return;
        }
        // 120 ms of opacity (no rise: the box must not come closer to the subtitle).
        self.popover_anim = if env.reduce_motion {
            1.0
        } else {
            (self.popover_anim + self.last_dt() / 0.12).min(1.0)
        };
        if self.popover_anim < 1.0 {
            ctx.request_repaint();
        }
        self.hit.push(rect);
        let anim = self.popover_anim;
        let mut picked: Option<usize> = None;
        let mut look = LookEdit::default();
        Area::new(Id::new(("player-pop", pop == Pop::Look)))
            .order(Order::Foreground)
            .fixed_pos(rect.min)
            .interactable(true)
            .show(ctx, |ui| {
                ui.set_opacity(anim);
                ui.allocate_exact_size(rect.size(), Sense::hover());
                card(ui.painter(), rect, t);
                let inner = rect.shrink(12.0);
                ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                    ui.set_clip_rect(inner.expand2(vec2(0.0, 0.0)));
                    egui::ScrollArea::vertical()
                        .max_height(inner.height())
                        .auto_shrink([false, false])
                        .show(ui, |ui| match pop {
                            Pop::Model => self.model_box(ui, env, out, &mut picked),
                            Pop::Look => look = self.look_box(ui, env),
                        });
                });
            });
        if let Some(i) = picked
            && let Some(row) = self.models.get(i)
        {
            self.selected_model = Some(row.model.clone());
        }
        for c in look.cmds {
            out.push(c);
        }
        let _ = media;
    }

    /// The open box's rectangle: on its button, never moved by the subtitle.
    fn popover_target(&self, env: &Env, win: Rect) -> Option<Rect> {
        let (anchor, size) = match self.popover? {
            Pop::Model => (
                self.model_anchor,
                vec2(340.0, self.model_content_height(env)),
            ),
            Pop::Look => (self.look_anchor, vec2(300.0, 224.0)),
        };
        if anchor == Rect::NOTHING {
            return None;
        }
        Some(popover_rect(
            anchor,
            size,
            win,
            win.bottom() - BAR_H + SEEK_TOP,
        ))
        .filter(|r| r.height() >= 1.0)
    }

    /// The subtitle style with `extra` more px of room above the controls.
    fn lifted_style(&self, extra: u32) -> SubtitleStyle {
        let mut s = self.style.clone();
        s.controls_px = s.controls_px.saturating_add(extra);
        s
    }

    fn last_dt(&self) -> f32 {
        self.dt
    }

    fn model_box(
        &mut self,
        ui: &mut Ui,
        env: &Env,
        out: &mut Vec<Cmd>,
        picked: &mut Option<usize>,
    ) {
        let t = env.t;
        let width = ui.available_width();
        let current = self
            .selected_model
            .clone()
            .or_else(|| self.active_model.clone());
        for (i, row) in self.models.clone().iter().enumerate() {
            let (rect, resp) = ui.allocate_exact_size(vec2(width, MODEL_ROW_H), Sense::CLICK);
            let p = ui.painter();
            if resp.hovered() {
                p.rect_filled(rect, 6.0, t.hover);
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            let on = current.as_deref() == Some(row.model.as_str());
            let c = pos2(rect.left() + 18.0, rect.center().y);
            p.circle_stroke(
                c,
                8.0,
                Stroke::new(1.5_f32, if on { t.text } else { t.text2 }),
            );
            if on {
                p.circle_filled(c, 4.0, t.text);
            }
            p.text(
                pos2(rect.left() + 38.0, rect.top() + 17.0),
                Align2::LEFT_CENTER,
                &row.name,
                FontId::new(14.0, FontFamily::Name(text::FAMILY_MEDIUM.into())),
                t.text,
            );
            if let Some(q) = row.quality {
                p.text(
                    pos2(rect.right() - 8.0, rect.top() + 17.0),
                    Align2::RIGHT_CENTER,
                    text::model_quality(q),
                    FontId::new(13.0, FontFamily::Name(text::FAMILY_REGULAR.into())),
                    t.text2,
                );
            }
            let small = FontId::new(13.0, FontFamily::Name(text::FAMILY_REGULAR.into()));
            let mut y = rect.top() + 36.0;
            if !row.reason.is_empty() {
                p.text(
                    pos2(rect.left() + 38.0, y),
                    Align2::LEFT_CENTER,
                    &row.reason,
                    small.clone(),
                    if row.recommended { t.text } else { t.text2 },
                );
                y += 18.0;
            }
            p.text(
                pos2(rect.left() + 38.0, y),
                Align2::LEFT_CENTER,
                &row.detail,
                small,
                t.text2,
            );
            if resp.clicked() {
                *picked = Some(i);
            }
        }
        ui.add_space(8.0);
        // Direction: shown, and turned with one button.
        let (from, to) = if self.swap {
            (env.to, env.from)
        } else {
            (env.from, env.to)
        };
        let (rect, _) = ui.allocate_exact_size(vec2(width, 36.0), Sense::hover());
        ui.painter().text(
            pos2(rect.left() + 4.0, rect.center().y),
            Align2::LEFT_CENTER,
            format!(
                "{}: {} → {}",
                text::tx().model_direction,
                text::lang_name(from),
                text::lang_name(to)
            ),
            label_font(),
            t.text2,
        );
        let sw = Rect::from_min_size(pos2(rect.right() - BTN, rect.top() + 2.0), vec2(BTN, 32.0));
        if icon_button(
            ui,
            t,
            sw,
            "swap",
            icon::ARROWS_LEFT_RIGHT,
            text::tx().model_swap,
        )
        .clicked()
        {
            self.swap = !self.swap;
        }
        ui.add_space(8.0);
        // The one wide button, with its price.
        let sel = current
            .as_deref()
            .and_then(|m| self.models.iter().find(|r| r.model == m))
            .cloned();
        if let Some(sel) = sel {
            let label = match self.total {
                0 => text::tx().retranslate.to_string(),
                n => text::retranslate_with_cost(retranslate_cost(n, sel.batch)),
            };
            let (rect, resp) = ui.allocate_exact_size(vec2(width, 40.0), Sense::CLICK);
            let fill = t
                .text
                .gamma_multiply(if resp.hovered() { 1.0 } else { 0.92 });
            ui.painter().rect_filled(rect, 6.0, fill);
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                label_font(),
                t.bg,
            );
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if resp.clicked() {
                out.push(Cmd::Retranslate {
                    model: sel.model,
                    swap: self.swap,
                });
                self.popover = None;
            }
        }
        if env.has_prev {
            ui.add_space(4.0);
            let (rect, resp) = ui.allocate_exact_size(vec2(width, 36.0), Sense::CLICK);
            if resp.hovered() {
                ui.painter().rect_filled(rect, 6.0, t.hover);
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                text::tx().restore_previous,
                label_font(),
                t.text,
            );
            if resp.clicked() {
                out.push(Cmd::RestorePrev);
                self.popover = None;
            }
        }
    }

    fn look_box(&mut self, ui: &mut Ui, env: &Env) -> LookEdit {
        let t = env.t;
        let width = ui.available_width();
        let mut edit = LookEdit::default();
        let mut size_pct = self.style.font_size * PCT;
        let mut height_pct = self.style.margin as f32 * PCT;
        let (size_lo, size_hi) = (3.0, 7.0);
        let (h_lo, h_hi) = (0.0, 15.0);
        let mut dragging = false;
        let mut changed = false;
        for (label, value, lo, hi, id) in [
            (text::tx().aa_size, &mut size_pct, size_lo, size_hi, "size"),
            (text::tx().aa_height, &mut height_pct, h_lo, h_hi, "height"),
        ] {
            let (rect, _) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
            ui.painter().text(
                rect.left_center(),
                Align2::LEFT_CENTER,
                label,
                label_font(),
                t.text2,
            );
            ui.painter().text(
                rect.right_center(),
                Align2::RIGHT_CENTER,
                text::percent_dec(*value),
                label_font(),
                t.text,
            );
            let (srect, _) = ui.allocate_exact_size(vec2(width, 24.0), Sense::hover());
            let ev = slider(ui, t, Id::new(("aa", id)), srect, value, lo, hi);
            changed |= ev.changed;
            dragging |= ev.dragging;
            if ev.stopped {
                edit.cmds.push(Cmd::DimBox(false));
            }
            if ev.started {
                edit.cmds.push(Cmd::DimBox(true));
            }
            ui.add_space(8.0);
        }
        self.slider_drag = dragging;
        if changed {
            self.style.font_size = (size_pct / PCT).clamp(FONT_SIZE_MIN, FONT_SIZE_MAX);
            self.style.margin = ((height_pct / PCT).round().max(0.0) as u32).min(MARGIN_MAX);
            edit.cmds.push(Cmd::SubSet {
                margin: self.style.margin,
                font_size: self.style.font_size,
            });
        }
        // The box: none, light, dark.
        let (rect, _) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
        ui.painter().text(
            rect.left_center(),
            Align2::LEFT_CENTER,
            text::tx().aa_box,
            label_font(),
            t.text2,
        );
        let (srect, _) = ui.allocate_exact_size(vec2(width, BTN), Sense::hover());
        let level = box_level(self.style.background_opacity);
        let seg = (width - 8.0) / 3.0;
        for (i, name) in [
            text::tx().box_none,
            text::tx().box_light,
            text::tx().box_dark,
        ]
        .iter()
        .enumerate()
        {
            let r = Rect::from_min_size(
                pos2(srect.left() + i as f32 * (seg + 4.0), srect.top()),
                vec2(seg, BTN),
            );
            let resp = ui.interact(r, Id::new(("aa-box", i)), Sense::CLICK);
            let on = i == level;
            if on {
                ui.painter().rect_filled(r, 6.0, t.line);
            } else if resp.hovered() {
                ui.painter().rect_filled(r, 6.0, t.hover);
            }
            ui.painter().rect_stroke(
                r,
                6.0,
                Stroke::new(1.0_f32, if on { t.text2 } else { t.line }),
                StrokeKind::Inside,
            );
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                *name,
                label_font(),
                if on { t.text } else { t.text2 },
            );
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if resp.clicked() {
                self.style.background_opacity = BOX_LEVELS[i];
                edit.cmds.push(Cmd::SubBox(BOX_LEVELS[i]));
            }
        }
        edit
    }

    fn notes(&mut self, ctx: &Context, env: &Env, win: Rect, band: Rect, out: &mut Vec<Cmd>) {
        let t = env.t;
        let now = Instant::now();
        let right = win.right() - SIDE;
        let mut y = win.top() + SIDE + (TOP_H - SIDE + 8.0) * layout::ease_out(self.alpha);
        let w = 372.0_f32.min((win.width() - 2.0 * SIDE).max(160.0));
        let mut acts: Vec<(usize, StripAct)> = Vec::new();
        // The incoming-link card comes first; after its twelve seconds it is gone.
        let mut incoming_act: Option<bool> = None;
        if let Some(inc) = &self.incoming {
            let left = Duration::from_secs(INCOMING_SECS)
                .saturating_sub(now.saturating_duration_since(inc.since));
            if left.is_zero() {
                incoming_act = Some(false);
            } else {
                ctx.request_repaint_after(left.min(Duration::from_secs(1)));
                let label = format!("{}: {}", text::tx().incoming, inc.label);
                let lay = layout_wrapped(ctx, &label, w - 24.0, t.text);
                let h = 12.0 + lay.size().y + 8.0 + 32.0 + 12.0;
                let rect = Rect::from_min_size(pos2(right - w, y), vec2(w, h));
                let room = layout::fits_clear_of_band(y, h, band);
                if room {
                    self.hit.push(rect);
                }
                Area::new(Id::new("player-incoming"))
                    .order(Order::Foreground)
                    .fixed_pos(rect.min)
                    .show(ctx, |ui| {
                        if !room {
                            return;
                        }
                        ui.allocate_exact_size(rect.size(), Sense::hover());
                        card(ui.painter(), rect, t);
                        ui.painter().galley(
                            pos2(rect.left() + 12.0, rect.top() + 12.0),
                            lay.clone(),
                            t.text,
                        );
                        let by = rect.bottom() - 12.0 - 32.0;
                        let bw1 = text_width(ui, text::tx().incoming_now, label_font()) + 24.0;
                        let b1 = Rect::from_min_size(pos2(rect.left() + 12.0, by), vec2(bw1, 32.0));
                        if pill_button(ui, t, b1, "inc-now", text::tx().incoming_now, true)
                            .clicked()
                        {
                            incoming_act = Some(true);
                        }
                        let bw2 = text_width(ui, text::tx().incoming_later, label_font()) + 24.0;
                        let b2 = Rect::from_min_size(pos2(b1.right() + 8.0, by), vec2(bw2, 32.0));
                        if pill_button(ui, t, b2, "inc-later", text::tx().incoming_later, false)
                            .clicked()
                        {
                            incoming_act = Some(false);
                        }
                    });
                if room {
                    y += h + 8.0;
                }
            }
        }
        match incoming_act {
            Some(true) => {
                if let Some(inc) = self.incoming.take() {
                    out.push(Cmd::OpenIncoming {
                        input: inc.input,
                        start_secs: inc.start_secs,
                    });
                }
            }
            Some(false) => self.incoming = None,
            None => {}
        }
        // "Already open" for a moment.
        if let Some(at) = self.already_open {
            if now.saturating_duration_since(at).as_secs_f32() >= ALREADY_OPEN_SECS {
                self.already_open = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(200));
                if layout::fits_clear_of_band(y, 32.0, band) {
                    let h = pill_note(
                        ctx,
                        "player-already",
                        text::tx().already_open,
                        pos2(right, y),
                        true,
                        t,
                        &mut self.hit,
                    );
                    y += h + 8.0;
                }
            }
        }
        // Strips, one column.
        for (i, s) in self.strips.items().to_vec().iter().enumerate() {
            // No more cards once the next one would reach the subtitle.
            let Some(h) = self.strip(ctx, t, i, s, pos2(right - w, y), w, band, &mut acts) else {
                break;
            };
            y += h + 8.0;
        }
        self.run_strip_acts(acts, out);
        // A short note at the top middle (volume, subtitle size...).
        if let Some((s, at)) = &self.toast {
            if now.saturating_duration_since(*at).as_secs_f32() >= TOAST_SECS {
                self.toast = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(200));
                let s = s.clone();
                let ty = win.top() + TOP_H + 12.0;
                if layout::fits_clear_of_band(ty, 32.0, band) {
                    pill_note(
                        ctx,
                        "player-toast",
                        &s,
                        pos2(win.center().x, win.top() + TOP_H + 12.0),
                        false,
                        t,
                        &mut self.hit,
                    );
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn strip(
        &mut self,
        ctx: &Context,
        t: &Tokens,
        i: usize,
        s: &Strip,
        pos: Pos2,
        w: f32,
        band: Rect,
        acts: &mut Vec<(usize, StripAct)>,
    ) -> Option<f32> {
        let dot = matches!(s.kind, StripKind::Error);
        let inset = if dot { 24.0 } else { 12.0 };
        let downloading = matches!(
            s.kind,
            StripKind::Whisper {
                downloading: true,
                ..
            }
        );
        let body = if downloading {
            text::tx().strip_downloading.to_string()
        } else {
            s.text.clone()
        };
        let lay = layout_wrapped(ctx, &body, w - 12.0 - inset, t.text);
        let buttons = !downloading;
        let h = 12.0 + lay.size().y + if buttons { 8.0 + 32.0 } else { 0.0 } + 12.0;
        if !layout::fits_clear_of_band(pos.y, h, band) {
            return None;
        }
        let rect = Rect::from_min_size(pos, vec2(w, h));
        self.hit.push(rect);
        Area::new(Id::new(("player-strip", i)))
            .order(Order::Foreground)
            .fixed_pos(rect.min)
            .show(ctx, |ui| {
                ui.allocate_exact_size(rect.size(), Sense::hover());
                card(ui.painter(), rect, t);
                if dot {
                    ui.painter().circle_filled(
                        pos2(rect.left() + 16.0, rect.top() + 21.0),
                        4.0,
                        t.danger,
                    );
                }
                ui.painter().galley(
                    pos2(rect.left() + inset, rect.top() + 12.0),
                    lay.clone(),
                    t.text,
                );
                if !buttons {
                    return;
                }
                let by = rect.bottom() - 12.0 - 32.0;
                let mut x = rect.left() + 12.0;
                let mut add = |ui: &mut Ui, id: &str, label: &str, primary: bool| -> bool {
                    let bw = text_width(ui, label, label_font()) + 24.0;
                    let r = Rect::from_min_size(pos2(x, by), vec2(bw, 32.0));
                    x = r.right() + 8.0;
                    pill_button(ui, t, r, &format!("{id}-{i}"), label, primary).clicked()
                };
                match &s.kind {
                    StripKind::Quota { .. } => {
                        if add(ui, "stop", text::tx().stop, false) {
                            acts.push((i, StripAct::Stop));
                        }
                        if add(ui, "close", text::tx().strip_close, false) {
                            acts.push((i, StripAct::Dismiss));
                        }
                    }
                    StripKind::Error => {
                        if add(ui, "copy", text::tx().strip_copy_log, false) {
                            acts.push((i, StripAct::Copy(s.text.clone())));
                        }
                        if add(ui, "close", text::tx().strip_close, false) {
                            acts.push((i, StripAct::Dismiss));
                        }
                    }
                    StripKind::Unreachable => {
                        if add(ui, "retry", text::tx().strip_retry, true) {
                            acts.push((i, StripAct::Retry(s.model.clone().unwrap_or_default())));
                        }
                        if add(ui, "close", text::tx().strip_close, false) {
                            acts.push((i, StripAct::Dismiss));
                        }
                    }
                    StripKind::Whisper { .. } => {
                        if add(ui, "download", text::tx().strip_download, true) {
                            acts.push((i, StripAct::Download));
                        }
                        if add(ui, "close", text::tx().strip_close, false) {
                            acts.push((i, StripAct::Decline));
                        }
                    }
                }
            });
        Some(h)
    }
}

#[derive(Default)]
struct LookEdit {
    cmds: Vec<Cmd>,
}

// ---- drawing helpers -------------------------------------------------------

/// Phosphor only: Inter has glyphs in the same private-use range.
fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(super::theme::ICON_FAMILY.into()))
}

fn label_font() -> FontId {
    FontId::new(13.0, FontFamily::Name(text::FAMILY_MEDIUM.into()))
}

fn text_width(ui: &Ui, s: &str, font: FontId) -> f32 {
    ui.painter()
        .layout_no_wrap(s.to_string(), font, Color32::WHITE)
        .size()
        .x
}

fn layout_wrapped(
    ctx: &Context,
    s: &str,
    width: f32,
    color: Color32,
) -> std::sync::Arc<egui::Galley> {
    ctx.fonts(|f| {
        f.layout(
            s.to_string(),
            FontId::new(14.0, FontFamily::Name(text::FAMILY_REGULAR.into())),
            color,
            width,
        )
    })
}

/// One line, cut with an ellipsis at `max_w`.
fn text_clipped(ui: &Ui, s: &str, pos: Pos2, max_w: f32, font: FontId, color: Color32) {
    let mut job = egui::text::LayoutJob::simple(s.to_string(), font, color, max_w);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let g = ui.fonts(|f| f.layout_job(job));
    ui.painter()
        .galley(pos2(pos.x, pos.y - g.size().y / 2.0), g, color);
}

fn gradient(p: &Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut m = Mesh::default();
    m.colored_vertex(rect.left_top(), top);
    m.colored_vertex(rect.right_top(), top);
    m.colored_vertex(rect.right_bottom(), bottom);
    m.colored_vertex(rect.left_bottom(), bottom);
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    p.add(Shape::mesh(m));
}

/// A floating surface: opaque fill, hairline edge, one soft shadow.
fn card(p: &Painter, rect: Rect, t: &Tokens) {
    let r = CornerRadius::same(10);
    p.add(
        Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: Color32::from_black_alpha(115),
        }
        .as_shape(rect, r),
    );
    p.rect_filled(rect, r, t.raised.gamma_multiply(0.96));
    p.rect_stroke(
        rect,
        r,
        Stroke::new(1.0_f32, Color32::from_white_alpha(18)),
        StrokeKind::Inside,
    );
}

/// A small note; returns its height.
fn pill_note(
    ctx: &Context,
    id: &str,
    s: &str,
    pos: Pos2,
    right_aligned: bool,
    t: &Tokens,
    hit: &mut Vec<Rect>,
) -> f32 {
    let g = ctx.fonts(|f| f.layout_no_wrap(s.to_string(), label_font(), t.text));
    let size = vec2(g.size().x + 24.0, 32.0);
    let min = if right_aligned {
        pos2(pos.x - size.x, pos.y)
    } else {
        pos2(pos.x - size.x / 2.0, pos.y)
    };
    let rect = Rect::from_min_size(min, size);
    hit.push(rect);
    Area::new(Id::new(id))
        .order(Order::Foreground)
        .fixed_pos(rect.min)
        .interactable(false)
        .show(ctx, |ui| {
            ui.allocate_exact_size(rect.size(), Sense::hover());
            card(ui.painter(), rect, t);
            ui.painter().galley(
                pos2(rect.left() + 12.0, rect.center().y - g.size().y / 2.0),
                g.clone(),
                t.text,
            );
        });
    size.y
}

/// A square icon button that never takes keyboard focus.
fn icon_button(
    ui: &mut Ui,
    t: &Tokens,
    rect: Rect,
    id: &str,
    glyph: &str,
    label: &str,
) -> egui::Response {
    icon_button_on(ui, t, rect, id, glyph, label, false)
}

fn icon_button_on(
    ui: &mut Ui,
    t: &Tokens,
    rect: Rect,
    id: &str,
    glyph: &str,
    label: &str,
    on: bool,
) -> egui::Response {
    let resp = ui
        .interact(rect, ui.id().with(id), Sense::CLICK)
        .on_hover_text(label);
    if on {
        ui.painter().rect_filled(rect, 6.0, t.line);
    } else if resp.hovered() {
        ui.painter()
            .rect_filled(rect, 6.0, Color32::from_white_alpha(28));
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        glyph,
        icon_font(20.0),
        t.text,
    );
    resp
}

/// A text button; `strong` is the filled one (the text colour is the emphasis).
fn pill_button(
    ui: &mut Ui,
    t: &Tokens,
    rect: Rect,
    id: &str,
    label: &str,
    strong: bool,
) -> egui::Response {
    let resp = ui.interact(rect, ui.id().with(id), Sense::CLICK);
    let hovered = resp.hovered();
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let r = CornerRadius::same(6);
    let fg = if strong {
        ui.painter().rect_filled(
            rect,
            r,
            if hovered {
                t.text
            } else {
                t.text.gamma_multiply(0.92)
            },
        );
        t.bg
    } else {
        if hovered {
            ui.painter()
                .rect_filled(rect, r, Color32::from_white_alpha(28));
        }
        ui.painter().rect_stroke(
            rect,
            r,
            Stroke::new(1.0_f32, Color32::from_white_alpha(40)),
            StrokeKind::Inside,
        );
        t.text
    };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        label_font(),
        fg,
    );
    resp
}

/// The time counter: every digit in a cell of the same width.
fn draw_counter(ui: &Ui, s: &str, left_center: Pos2, color: Color32) {
    let digit_w = text_width(ui, "0", label_font()).max(7.0);
    let mut x = left_center.x;
    for (c, w) in counter_cells(s, digit_w) {
        if c != ' ' {
            ui.painter().text(
                pos2(x + w / 2.0, left_center.y),
                Align2::CENTER_CENTER,
                c.to_string(),
                label_font(),
                color,
            );
        }
        x += w;
    }
}

struct SliderEvent {
    changed: bool,
    started: bool,
    stopped: bool,
    dragging: bool,
}

/// A hairline slider that gives the keyboard back as soon as the mouse lets go.
fn slider(
    ui: &mut Ui,
    t: &Tokens,
    id: Id,
    rect: Rect,
    v: &mut f32,
    lo: f32,
    hi: f32,
) -> SliderEvent {
    let resp = ui.interact(rect, id, Sense::CLICK | Sense::DRAG);
    let track = Rect::from_min_max(
        pos2(rect.left() + 8.0, rect.center().y - 1.0),
        pos2(rect.right() - 8.0, rect.center().y + 1.0),
    );
    let mut changed = false;
    if (resp.dragged() || resp.clicked() || resp.drag_started())
        && let Some(p) = resp.interact_pointer_pos()
    {
        let f = ((p.x - track.left()) / track.width()).clamp(0.0, 1.0);
        let nv = ((lo + f * (hi - lo)) * 10.0).round() / 10.0;
        if (nv - *v).abs() > f32::EPSILON {
            *v = nv;
            changed = true;
        }
    }
    let f = ((*v - lo) / (hi - lo)).clamp(0.0, 1.0);
    let x = track.left() + f * track.width();
    ui.painter().rect_filled(track, 1.0, t.line);
    ui.painter().rect_filled(
        Rect::from_min_max(track.min, pos2(x, track.bottom())),
        1.0,
        t.text,
    );
    ui.painter().circle_filled(
        pos2(x, track.center().y),
        if resp.dragged() { 8.0 } else { 7.0 },
        t.text,
    );
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    SliderEvent {
        changed,
        started: resp.drag_started(),
        stopped: resp.drag_stopped(),
        dragging: resp.dragged(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{EngineConfig, EngineKind};

    fn engine(url: &str, models: &[&str], batch: Option<usize>) -> EngineConfig {
        EngineConfig {
            kind: if url.is_empty() {
                EngineKind::Gemini
            } else {
                EngineKind::OpenaiCompat
            },
            base_url: (!url.is_empty()).then(|| url.to_string()),
            models: models.iter().map(|m| m.to_string()).collect(),
            api_keys: Vec::new(),
            thinking: None,
            timeout_secs: None,
            profile: None,
            batch_lines: batch,
            first_batch_lines: None,
            rpm: Default::default(),
            rpd: Default::default(),
        }
    }

    #[test]
    fn retranslate_cost_rounds_up() {
        assert_eq!(retranslate_cost(0, 20), 0);
        assert_eq!(retranslate_cost(1, 20), 1);
        assert_eq!(retranslate_cost(20, 20), 1);
        assert_eq!(retranslate_cost(21, 20), 2);
        assert_eq!(retranslate_cost(412, 120), 4);
        // A zero batch cannot divide.
        assert_eq!(retranslate_cost(5, 0), 5);
    }

    #[test]
    fn models_come_from_the_chain_once_each_with_their_batch() {
        let cfg = Config {
            batch_lines: 120,
            engines: vec![
                engine("", &["gemini-3.1-flash-lite", "gemini-2.5-flash"], None),
                engine("http://localhost:11434/v1", &["gemma4:e4b"], None),
                engine("", &["gemini-3.1-flash-lite"], None),
            ],
            ..Default::default()
        };
        let rows = models_from_config(&cfg, "en", "tr", None);
        assert_eq!(rows.len(), 3);
        assert_eq!(
            (rows[0].name.as_str(), rows[0].local, rows[0].batch),
            ("Gemini 3.1 Flash-Lite", false, 120)
        );
        assert_eq!(
            (rows[2].name.as_str(), rows[2].local, rows[2].batch),
            ("Gemma 4", true, 20)
        );
    }

    #[test]
    fn two_flash_models_do_not_look_alike() {
        let cfg = Config {
            engines: vec![engine(
                "",
                &[
                    "gemini-2.5-flash",
                    "gemini-3-flash",
                    "gemini-3.1-flash-lite",
                ],
                None,
            )],
            ..Default::default()
        };
        let names: Vec<_> = models_from_config(&cfg, "en", "tr", None)
            .into_iter()
            .map(|r| r.name)
            .collect();
        assert_eq!(
            names,
            [
                "Gemini 2.5 Flash",
                "Gemini 3 Flash",
                "Gemini 3.1 Flash-Lite"
            ]
        );
    }

    fn usage_of(model: &str, remaining: Option<u32>) -> crate::usage::ModelUsage {
        crate::usage::ModelUsage {
            engine: "gemini".into(),
            profile: "cloud".into(),
            model: model.into(),
            key: String::new(),
            used: Some(0),
            rpd: remaining,
            rpm: None,
            remaining,
            exhausted: remaining == Some(0),
            quality: None,
        }
    }

    fn report(models: Vec<crate::usage::ModelUsage>) -> crate::usage::UsageReport {
        crate::usage::UsageReport {
            schema: 1,
            day: String::new(),
            now_unix: 0,
            resets_at_unix: 0,
            resets_in_secs: 0,
            local_counter_only: true,
            models,
            quality_pair: String::new(),
        }
    }

    #[test]
    fn the_best_measured_model_is_recommended_with_its_known_numbers() {
        let cfg = Config {
            engines: vec![
                engine("", &["gemini-3.5-flash-lite"], None),
                engine("http://localhost:11434/v1", &["gemma4:e4b"], None),
            ],
            ..Default::default()
        };
        let u = report(vec![usage_of("gemini-3.5-flash-lite", Some(412))]);
        let rows = models_from_config(&cfg, "en", "tr", Some(&u));
        assert!(rows[0].recommended && !rows[1].recommended);
        assert_eq!(rows[0].quality, Some(7.94));
        assert_eq!(rows[0].reason, "Önerilen · en iyi kalite ve hız");
        assert_eq!(rows[0].detail, "Bulut · 20 satır ~1 sn · bugün 412 hak");
        assert_eq!(rows[1].reason, "Daha yavaş, internetsiz çalışır");
        assert_eq!(rows[1].detail, "Bu bilgisayarda · 20 satır 27-54 sn");
    }

    #[test]
    fn a_spent_model_is_not_recommended_and_unmeasured_is_not_invented() {
        let cfg = Config {
            engines: vec![
                engine("", &["gemini-3.5-flash-lite", "gemini-9-flash"], None),
                engine("http://localhost:11434/v1", &["gemma4:e4b"], None),
            ],
            ..Default::default()
        };
        let u = report(vec![usage_of("gemini-3.5-flash-lite", Some(0))]);
        let rows = models_from_config(&cfg, "en", "tr", Some(&u));
        assert!(!rows[0].recommended);
        assert!(rows[2].recommended, "the next best that still has requests");
        assert!(rows[0].detail.ends_with("bugünkü hak bitti"));
        assert_eq!(rows[1].quality, None);
        assert_eq!(rows[1].reason, "Kalitesi ölçülmedi");
        assert_eq!(rows[1].detail, "Bulut");
        // Another direction has no measurements: no recommendation at all.
        let none = models_from_config(&cfg, "tr", "en", None);
        assert!(none.iter().all(|r| !r.recommended && r.quality.is_none()));
    }

    #[test]
    fn waiting_line_says_what_is_going_on() {
        let base = WaitInput {
            stage: Some((Stage::Translating, 12)),
            model_name: "Gemma 4".into(),
            model_local: true,
            translating: true,
            ..Default::default()
        };
        assert_eq!(
            waiting_lines(&base).unwrap(),
            vec![
                "Gemma 4 hazırlanıyor · 12 sn".to_string(),
                text::tx().wait_first_local.to_string()
            ]
        );
        // Cloud: no second line.
        let cloud = WaitInput {
            model_local: false,
            ..base.clone()
        };
        assert_eq!(waiting_lines(&cloud).unwrap().len(), 1);
        // Speech recognition with a local model warns about taking turns.
        let speech = WaitInput {
            stage: Some((Stage::Transcribing, 3)),
            ..base.clone()
        };
        assert_eq!(waiting_lines(&speech).unwrap()[1], text::tx().wait_vram);
        // A minute limit wins; it counts down.
        let limited = WaitInput {
            rate_left: Some(20),
            ..base.clone()
        };
        assert_eq!(
            waiting_lines(&limited).unwrap(),
            vec!["Kısa bir bekleme · 20 sn"]
        );
        // Once a subtitle has been shown the stage line is gone.
        let shown = WaitInput {
            first_sub: true,
            ..base.clone()
        };
        assert_eq!(waiting_lines(&shown), None);
        // Behind: "Çeviri geliyor", or "brought forward" right after a jump.
        let behind = WaitInput {
            first_sub: true,
            behind: true,
            ..base.clone()
        };
        assert_eq!(
            waiting_lines(&behind).unwrap(),
            vec![text::tx().wait_behind]
        );
        let jumped = WaitInput {
            jumped: true,
            ..behind.clone()
        };
        assert_eq!(
            waiting_lines(&jumped).unwrap(),
            vec![text::tx().wait_jumped]
        );
        // Not translating any more (or silent): nothing is promised.
        let idle = WaitInput {
            translating: false,
            ..behind
        };
        assert_eq!(waiting_lines(&idle), None);
        assert_eq!(waiting_lines(&WaitInput::default()), None);
    }

    #[test]
    fn overlay_text_is_plain_ass_in_the_subtitle_place() {
        let o = Overlay {
            lines: vec!["a {b} \\c".into(), "ikinci".into()],
            win: (1280.0, 720.0),
            ppp: 1.0,
            margin: 24,
            font_size: 30.0,
            opacity: 0.62,
        };
        let (ass, w, h) = overlay_ass(&o);
        assert_eq!((w, h), (1280, 720));
        assert!(ass.contains("\\an2\\pos(640,696)"), "{ass}");
        assert!(ass.contains("\\fs30"), "{ass}");
        // The caller's braces and backslashes cannot open markup; two lines are joined by \N.
        let body = ass.split_once('}').unwrap().1;
        assert_eq!(body, "a  b   c\\Nikinci");
        // 62 % opaque box = alpha 0x61.
        assert!(ass.contains("\\3a&H61&"), "{ass}");
    }

    #[test]
    fn box_level_picks_the_nearest() {
        assert_eq!(box_level(0.0), 0);
        assert_eq!(box_level(0.30), 1);
        assert_eq!(box_level(0.62), 2);
        assert_eq!(box_level(0.9), 2);
    }

    #[test]
    fn video_is_fitted_never_stretched() {
        let win = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 800.0));
        let r = fit_video(win, Some((1920.0, 1080.0)));
        assert!((r.width() - 1000.0).abs() < 0.01 && (r.height() - 562.5).abs() < 0.01);
        assert!((r.center() - win.center()).length() < 0.01);
        assert_eq!(fit_video(win, None), win);
        assert_eq!(fit_video(win, Some((0.0, 10.0))), win);
    }

    #[test]
    fn sub_steps_clamp_and_report_nothing_at_the_limit() {
        let mut ui = PlayerUi::default();
        let before = ui.style.font_size;
        let Some(Cmd::SubSet { font_size, .. }) = ui.step_sub(1, 0) else {
            panic!("a step up changes the size");
        };
        assert!(font_size > before);
        ui.style.font_size = FONT_SIZE_MAX;
        assert_eq!(ui.step_sub(1, 0), None);
        ui.style.margin = 0;
        assert_eq!(ui.step_sub(0, -1), None);
        let Some(Cmd::SubSet { margin, .. }) = ui.step_sub(0, 1) else {
            panic!("a step up changes the height");
        };
        assert_eq!(margin, 4);
    }

    #[test]
    fn overlay_box_follows_the_chosen_level() {
        let mk = |opacity| Overlay {
            lines: vec!["x".into()],
            win: (1280.0, 720.0),
            ppp: 1.0,
            margin: 24,
            font_size: 30.0,
            opacity,
        };
        // Dark (0.70): 30 % transparent border; none: fully transparent.
        assert!(overlay_ass(&mk(BOX_LEVELS[2])).0.contains("\\3a&H4D&"));
        assert!(overlay_ass(&mk(BOX_LEVELS[0])).0.contains("\\3a&HFF&"));
    }

    #[test]
    fn esc_closes_one_layer_at_a_time() {
        let mut ui = PlayerUi {
            popover: Some(Pop::Look),
            ..PlayerUi::default()
        };
        ui.incoming("https://x".into(), 0, "t".into(), false);
        ui.strips.on_event(
            &RunEvent::WhisperMissing {
                model: "small".into(),
                size_bytes: 1_000_000,
            },
            &chrono::Utc,
        );
        assert_eq!(ui.back(), Some(Vec::new()));
        assert!(ui.popover.is_none() && ui.incoming.is_some());
        assert_eq!(ui.back(), Some(Vec::new()));
        assert!(ui.incoming.is_none());
        // The speech-model question is answered "no" when Esc closes it.
        assert_eq!(ui.back(), Some(vec![Cmd::AnswerWhisper(false)]));
        assert_eq!(ui.back(), None);
    }

    #[test]
    fn done_and_error_end_the_translating_state() {
        let stage = RunEvent::Stage {
            stage: Stage::FetchingCaptions,
            since: Instant::now(),
        };
        let mut ui = PlayerUi::default();
        ui.begin(Vec::new(), SubtitleStyle::default(), None);
        ui.on_event(&stage);
        assert!(ui.translating && !ui.first_sub);
        ui.on_event(&RunEvent::TranslationDone);
        assert!(!ui.translating && ui.first_sub && ui.stage.is_none());
        assert_eq!(waiting_lines(&ui.wait_input(Instant::now(), 0)), None);

        ui.begin(Vec::new(), SubtitleStyle::default(), None);
        ui.on_event(&stage);
        ui.on_event(&RunEvent::Error {
            message: "x".into(),
        });
        assert!(!ui.translating && ui.stage.is_none());
    }

    #[test]
    fn a_stage_queued_before_stop_does_not_reopen_translating() {
        let mut ui = PlayerUi::default();
        ui.begin(Vec::new(), SubtitleStyle::default(), None);
        ui.note_stopped();
        ui.on_event(&RunEvent::Stage {
            stage: Stage::Translating,
            since: Instant::now(),
        });
        ui.on_event(&RunEvent::RateLimited {
            model: "m".into(),
            wait_secs: 30,
        });
        assert!(!ui.translating && ui.stopped_note && ui.rate.is_none());
    }

    #[test]
    fn strip_buttons_answer_the_speech_model_question() {
        let ask = RunEvent::WhisperMissing {
            model: "small".into(),
            size_bytes: 1_000_000,
        };
        let mut ui = PlayerUi::default();
        ui.on_event(&ask);
        let mut out = Vec::new();
        ui.run_strip_acts(vec![(0, StripAct::Download)], &mut out);
        assert_eq!(out, vec![Cmd::AnswerWhisper(true)]);
        assert!(matches!(
            ui.strips.items()[0].kind,
            StripKind::Whisper {
                downloading: true,
                ..
            }
        ));
        let mut ui = PlayerUi::default();
        ui.on_event(&ask);
        let mut out = Vec::new();
        ui.run_strip_acts(vec![(0, StripAct::Decline)], &mut out);
        assert_eq!(out, vec![Cmd::AnswerWhisper(false)]);
        assert!(ui.strips.is_empty());
    }

    #[test]
    fn cached_coverage_seeds_once() {
        let mut ui = PlayerUi::default();
        ui.seed_coverage(vec![(0, 5_000)], 12);
        assert_eq!((ui.ranges.clone(), ui.total), (vec![(0, 5_000)], 12));
        ui.on_event(&RunEvent::Translated {
            ranges: vec![(0, 9_000)],
            done: 3,
            total: 20,
        });
        assert_eq!((ui.ranges.clone(), ui.total), (vec![(0, 9_000)], 20));
        // A later seed does not overwrite live data.
        ui.seed_coverage(vec![(0, 1)], 1);
        assert_eq!(ui.total, 20);
    }
}
