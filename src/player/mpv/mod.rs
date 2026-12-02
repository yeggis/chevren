//! mpv control over its JSON IPC socket.

use std::path::Path;
use std::time::Duration;

// Platform code is gated once, here: the whole module, never its items.
#[cfg(unix)]
#[path = "unix.rs"]
mod platform;
#[cfg(not(unix))]
#[path = "unsupported.rs"]
mod platform;

pub use platform::{MpvIpc, run_time_pos_observer};
use platform::{run_end_watcher, spawn_observers};

use super::measure::Measure;
use super::{PlayerError, SubPlayer};
use crate::config::{BoxKind, Edge, Position, SubtitleStyle, mpv_color, parse_rgb};
use crate::source::auth::YoutubeAuth;

/// One IPC command line: `{"command":[...],"request_id":n}\n`.
pub fn command_json(args: &[&str], request_id: u64) -> String {
    let v = serde_json::json!({ "command": args, "request_id": request_id });
    format!("{v}\n")
}

impl MpvIpc {
    /// Like `command`, but retries mpv-reported errors (`Io`) until `total`
    /// has passed. `Closed` and other errors are returned at once.
    pub async fn command_retry(
        &mut self,
        args: &[&str],
        every: Duration,
        total: Duration,
    ) -> Result<(), PlayerError> {
        let deadline = tokio::time::Instant::now() + total;
        loop {
            match self.command(args).await {
                Err(PlayerError::Io(_)) if tokio::time::Instant::now() < deadline => {
                    tokio::time::sleep(every).await;
                }
                other => return other,
            }
        }
    }
}

/// `sub-add` is retried while mpv is still loading the media.
const ADD_SUB_RETRY_EVERY: Duration = Duration::from_millis(250);
const ADD_SUB_RETRY_TOTAL: Duration = Duration::from_secs(30);
/// `sub-reload` fails the same way until mpv has finished loading.
const RELOAD_RETRY_TOTAL: Duration = Duration::from_secs(10);

/// mpv scales font sizes and margins to a 720-px-high frame.
const OSD_HEIGHT: f32 = 720.0;
/// Outline (px of the 720 space) drawn around text when `edge = "outline"`
/// over a box / over plain video.
const OUTLINE_BOXED: f32 = 1.5;
const OUTLINE_PLAIN: f32 = 2.5;

/// Drop-shadow offset: tight under the glass box, wider for bare text.
fn shadow_offset(style: &SubtitleStyle) -> f32 {
    if style.box_kind == BoxKind::Glass {
        1.0
    } else {
        2.0
    }
}

/// Extra room the text edge takes around the glyphs (720-space px), so the
/// glass box also wraps the shadow or outline.
fn edge_extent(style: &SubtitleStyle) -> f32 {
    match style.edge {
        Edge::None => 0.0,
        Edge::Outline => OUTLINE_BOXED,
        Edge::Shadow => shadow_offset(style),
    }
}

/// Command-line arguments for mpv, including subtitle styling. `shader` is
/// the on-disk shader for the glass box / blur band; without it a glass box
/// degrades to mpv's own square `background-box`.
pub fn mpv_args(
    media: &str,
    socket: &Path,
    style: &SubtitleStyle,
    shader: Option<&Path>,
) -> Vec<String> {
    mpv_args_at(media, socket, style, shader, 0)
}

/// [`mpv_args`] that starts playback `start_secs` into the media.
pub fn mpv_args_at(
    media: &str,
    socket: &Path,
    style: &SubtitleStyle,
    shader: Option<&Path>,
    start_secs: u64,
) -> Vec<String> {
    external_args(media, socket, style, shader, start_secs, &YoutubeAuth::Off)
}

/// Command-line arguments for an mpv chevren spawns itself.
pub fn external_args(
    media: &str,
    socket: &Path,
    style: &SubtitleStyle,
    shader: Option<&Path>,
    start_secs: u64,
    auth: &YoutubeAuth,
) -> Vec<String> {
    let mut args = vec![
        format!("--input-ipc-server={}", socket.display()),
        "--force-window=yes".to_string(),
    ];
    args.extend(sub_args(style, shader.is_some()));
    if let (true, Some(shader)) = (style.needs_shader(), shader) {
        args.push("--vo=gpu-next".into());
        args.push(format!("--glsl-shaders={}", shader.display()));
        args.push("--glsl-shader-opts=active=0".into());
    }
    if start_secs > 0 {
        args.push(format!("--start={start_secs}"));
    }
    // `append` keeps a comma in the path in one piece.
    if let Some(v) = auth.mpv_raw_option() {
        args.push(format!("--ytdl-raw-options-append={v}"));
    }
    args.push(media.to_string());
    args
}

/// Subtitle options for an mpv embedded in the window, as `(name, value)`
/// without `--`, plus `start` when `start_secs > 0`. There is no shader, so a
/// glass box becomes mpv's native box.
pub fn subtitle_options(style: &SubtitleStyle, start_secs: u64) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = sub_args(style, false)
        .into_iter()
        .filter_map(|a| {
            let (k, v) = a.strip_prefix("--")?.split_once('=')?;
            Some((k.to_string(), v.to_string()))
        })
        .collect();
    if start_secs > 0 {
        v.push(("start".into(), start_secs.to_string()));
    }
    v
}

/// Options for libmpv inside the GUI window: the IPC socket chevren drives
/// plus the subtitle look. No `vo`, `force-window` or shaders.
pub fn embedded_options(
    style: &SubtitleStyle,
    socket: &Path,
    start_secs: u64,
) -> Vec<(String, String)> {
    let mut v = vec![("input-ipc-server".to_string(), socket.display().to_string())];
    v.extend(subtitle_options(style, start_secs));
    v
}

/// The subtitle look as `--name=value` arguments. `shader` tells whether the
/// glass shader is in use; without it a glass box becomes a native box.
fn sub_args(style: &SubtitleStyle, shader: bool) -> Vec<String> {
    let mut args = vec![
        // Subtitles may sit in the black bars; the margin is then measured from
        // the window edge and chevren keeps the video-relative maths itself.
        "--sub-use-margins=yes".to_string(),
        format!("--sub-font={}", style.font),
        format!("--sub-font-size={}", style.font_size),
        format!(
            "--sub-color={}",
            mpv_color(&style.text_color, style.text_opacity)
        ),
        format!(
            "--sub-align-y={}",
            match style.position {
                Position::Bottom => "bottom",
                Position::Top => "top",
            }
        ),
        format!("--sub-margin-y={}", style.margin),
    ];
    if style.bold {
        args.push("--sub-bold=yes".into());
    }
    // A glass box without its shader becomes a native box.
    let native = style.box_kind == BoxKind::Native || (style.box_kind == BoxKind::Glass && !shader);
    if native {
        args.push("--sub-border-style=background-box".into());
        args.push(format!(
            "--sub-back-color={}",
            mpv_color(&style.background_color, style.background_opacity)
        ));
    } else {
        args.push("--sub-border-style=outline-and-shadow".into());
        if style.edge == Edge::Shadow {
            // In this border style the back colour is the shadow's.
            args.push(format!(
                "--sub-back-color={}",
                mpv_color("#000000", style.shadow_opacity)
            ));
        }
    }
    let boxed = style.boxed();
    let (outline, shadow) = match style.edge {
        Edge::None => (0.0, 0.0),
        Edge::Outline => (if boxed { OUTLINE_BOXED } else { OUTLINE_PLAIN }, 0.0),
        Edge::Shadow => (0.0, shadow_offset(style)),
    };
    // In native box mode mpv uses the outline size as box padding: a native
    // box takes it from `padding_y`; otherwise leave it alone unless an
    // outline was asked for.
    let outline = if style.box_kind == BoxKind::Native && style.padding_y > 0.0 {
        (style.padding_y * style.font_size).round()
    } else {
        outline
    };
    if style.box_kind == BoxKind::Native && style.padding_y > 0.0 {
        // The outline is only the box padding here; mpv would also draw it in
        // the outline colour (opaque black), as dark blobs over the box.
        args.push("--sub-outline-color=#00000000".into());
    }
    if !native || outline > 0.0 {
        args.push(format!("--sub-outline-size={outline}"));
    }
    if native && style.box_kind == BoxKind::Glass && style.edge != Edge::Shadow {
        // Fallback box: the shadow offset is its padding.
        let pad = (style.padding_y * style.font_size).round();
        args.push(format!("--sub-shadow-offset={pad}"));
    } else {
        args.push(format!("--sub-shadow-offset={shadow}"));
    }
    args
}

/// Whether an event line says playback of the loaded file is over. `playing`
/// tracks whether a file has started since the watcher began: mpv reports
/// `idle-active` true while nothing is loaded yet, which is not an end.
pub fn is_end_event(line: &str, playing: &mut bool) -> bool {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
        return false;
    };
    match v["event"].as_str() {
        Some("start-file" | "file-loaded") => {
            *playing = true;
            false
        }
        Some("end-file") => {
            // `redirect` hands over to another entry of the same playlist.
            *playing && v["reason"].as_str() != Some("redirect")
        }
        Some("property-change") if v["name"].as_str() == Some("idle-active") => {
            match v["data"].as_bool() {
                Some(false) => {
                    *playing = true;
                    false
                }
                Some(true) => *playing,
                None => false,
            }
        }
        _ => false,
    }
}

/// The glass shader, embedded in the binary.
const GLASS_SHADER: &str = include_str!("../../../assets/subglass.glsl");

/// Line height as a multiple of the font size in the Plan 1c blur band.
const BAND_LINE_HEIGHT: f32 = 1.25;

/// Vertical extent (top, bottom) of the Plan 1c full-width blur band as
/// fractions of the displayed video height (0 = top edge), for `lines`
/// lines of text: the text block plus half a line of padding on every side.
/// Sizes and margins scale with the window height (`frame.scale`, as libass
/// does), so letterboxing does not shift the band off the text.
pub fn band_fractions(lines: usize, style: &SubtitleStyle, frame: Frame) -> (f32, f32) {
    let k = frame.scale;
    let line_h = style.font_size * BAND_LINE_HEIGHT * k;
    let text_h = lines.max(1) as f32 * line_h;
    let pad = line_h / 2.0;
    let margin = style.margin as f32 * k;
    let (top, bottom) = match style.position {
        Position::Bottom => (frame.h - margin - text_h - pad, frame.h - margin + pad),
        Position::Top => (margin - pad, margin + text_h + pad),
    };
    (
        (top / frame.h).clamp(0.0, 1.0),
        (bottom / frame.h).clamp(0.0, 1.0),
    )
}

/// Box rectangle as fractions of the video frame (0,0 = top left).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x0: f32,
    pub x1: f32,
    pub y0: f32,
    pub y1: f32,
}

/// Where the video is drawn, from mpv's `osd-dimensions`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// Displayed video size in window px.
    pub w: f32,
    pub h: f32,
    /// Window px per unit of mpv's 720-px-high subtitle space (libass
    /// scales text with the window height, not the video's).
    pub scale: f32,
}

impl Frame {
    /// A frame of aspect `w/h` that fills a window of height `h`.
    pub fn filling(w: f32, h: f32) -> Frame {
        Frame {
            w,
            h,
            scale: h / OSD_HEIGHT,
        }
    }

    /// From an `osd-dimensions` object; `None` while mpv reports no size.
    pub fn from_osd_dimensions(v: &serde_json::Value) -> Option<Frame> {
        let n = |k: &str| v[k].as_f64().unwrap_or(0.0) as f32;
        let (win_h, w, h) = (
            n("h"),
            n("w") - n("ml") - n("mr"),
            n("h") - n("mt") - n("mb"),
        );
        if win_h <= 0.0 || w <= 0.0 || h <= 0.0 {
            return None;
        }
        Some(Frame {
            w,
            h,
            scale: win_h / OSD_HEIGHT,
        })
    }
}

/// The glass box that wraps `text` (lines separated by `\n`), as fractions
/// of the video frame. Width = widest line + horizontal padding, height =
/// lines x line height + vertical padding, both plus the text edge; text is
/// centred and sits `margin` above (or below) the frame edge.
pub fn glass_rect(text: &str, style: &SubtitleStyle, measure: &Measure, frame: Frame) -> Rect {
    let k = frame.scale;
    let size = style.font_size * k;
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let n = lines.len().max(1) as f32;
    let widest = lines
        .iter()
        .map(|l| measure.line_width(l, size))
        .fold(0.0_f32, f32::max);
    let text_h = n * measure.line_height(size);
    let extent = edge_extent(style) * k;
    let pad_x = style.padding_x * size + extent;
    let pad_y = style.padding_y * size + extent;
    let width = widest + 2.0 * pad_x;
    let margin = style.margin as f32 * k;
    let text_top = match style.position {
        Position::Bottom => frame.h - margin - text_h,
        Position::Top => margin,
    };
    let cx = frame.w / 2.0;
    let clamp = |v: f32| v.clamp(0.0, 1.0);
    Rect {
        x0: clamp((cx - width / 2.0) / frame.w),
        x1: clamp((cx + width / 2.0) / frame.w),
        y0: clamp((text_top - pad_y) / frame.h),
        y1: clamp((text_top + text_h + pad_y) / frame.h),
    }
}

/// Shader parameter (name, value) pairs that show the box for `text`.
pub fn shader_params(
    text: &str,
    style: &SubtitleStyle,
    measure: &Measure,
    frame: Frame,
) -> Vec<(&'static str, String)> {
    let f = |v: f32| format!("{v:.5}");
    let [tr, tg, tb] = parse_rgb(&style.background_color).unwrap_or([0, 0, 0]);
    let c = |b: u8| f(f32::from(b) / 255.0);
    let (rect, radius, blur, tint_a, border_a) = if style.box_kind == BoxKind::Glass {
        let r = glass_rect(text, style, measure, frame);
        // The shader scales `radius` and `blur` by video height / 720.
        let to_shader = OSD_HEIGHT / frame.h * frame.scale;
        let radius = style.corner_radius * style.font_size * to_shader;
        (
            r,
            radius,
            style.blur as f32 * to_shader,
            style.background_opacity,
            style.border_opacity,
        )
    } else {
        // Plan 1c look: a full-width square band, blurred only; the mpv box
        // (or the plain video) supplies the colour.
        let (top, bottom) = band_fractions(text.lines().count(), style, frame);
        let r = Rect {
            x0: 0.0,
            x1: 1.0,
            y0: top,
            y1: bottom,
        };
        // The band blur was given in real px; the shader takes 720-px units.
        (r, 0.0, style.blur as f32 * OSD_HEIGHT / frame.h, 0.0, 0.0)
    };
    vec![
        ("box_x0", f(rect.x0)),
        ("box_x1", f(rect.x1)),
        ("box_y0", f(rect.y0)),
        ("box_y1", f(rect.y1)),
        ("radius", f(radius)),
        ("blur", f(blur)),
        ("tint_r", c(tr)),
        ("tint_g", c(tg)),
        ("tint_b", c(tb)),
        ("tint_a", f(tint_a)),
        ("border_a", f(border_a)),
        ("active", "1".into()),
    ]
}

/// One `glsl-shader-opts` change. Every option change makes mpv reset the
/// renderer state (about 7 ms each, measured), so the box is always set with
/// a single command: one reset, and never a half-updated rectangle.
fn set_opts_cmd(kv: String) -> String {
    command_json(&["set_property", "glsl-shader-opts", &kv], 0)
}

/// IPC command lines (one) that show the box for `text`, or switch it off
/// for empty text.
pub fn box_commands(
    text: &str,
    style: &SubtitleStyle,
    measure: &Measure,
    frame: Frame,
) -> Vec<String> {
    if text.trim().is_empty() {
        return vec![set_opts_cmd("active=0".into())];
    }
    let kv: Vec<String> = shader_params(text, style, measure, frame)
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    vec![set_opts_cmd(kv.join(","))]
}

/// mpv's own `sub-outline-size` default (px of the 720 space).
const MPV_DEFAULT_OUTLINE: f32 = 1.65;

/// IPC commands that switch to mpv's own square box when the shader path is
/// unavailable (no gpu-next, shader errors).
pub fn fallback_commands(style: &SubtitleStyle) -> Vec<String> {
    // Only the glass box has nothing else to stand on; a native box is
    // already mpv's own, and "no box" was the user's choice.
    if style.box_kind != BoxKind::Glass {
        return Vec::new();
    }
    let props = [
        ("sub-border-style", "background-box".to_string()),
        (
            "sub-back-color",
            mpv_color(&style.background_color, style.background_opacity),
        ),
        (
            "sub-shadow-offset",
            format!("{}", (style.padding_y * style.font_size).round()),
        ),
        // In this border style the outline size is the box's padding; the
        // glass look had set it to 0 (no outline).
        (
            "sub-outline-size",
            format!(
                "{}",
                if style.edge == Edge::Outline {
                    OUTLINE_BOXED
                } else {
                    MPV_DEFAULT_OUTLINE
                }
            ),
        ),
    ];
    props
        .iter()
        .enumerate()
        .map(|(i, (k, v))| command_json(&["set_property", k, v], FALLBACK_ID_BASE + i as u64))
        .collect()
}

/// Fallback commands carry ids from here up, so replies to them cannot be
/// confused with the id-0 replies of `observe_property` and the box params.
const FALLBACK_ID_BASE: u64 = 100;

/// Name and value of an mpv `property-change` event line.
pub fn parse_property_change(line: &str) -> Option<(String, serde_json::Value)> {
    let v: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    if v["event"].as_str() != Some("property-change") {
        return None;
    }
    Some((v["name"].as_str()?.to_string(), v["data"].clone()))
}

/// The `sub-text` value of an mpv `property-change` event line, with `""`
/// for no subtitle. `None` for any other line.
pub fn parse_sub_text_event(line: &str) -> Option<String> {
    let (name, data) = parse_property_change(line)?;
    if name != "sub-text" {
        return None;
    }
    Some(data.as_str().unwrap_or("").to_string())
}

/// The `time-pos` of an mpv `property-change` event line, in milliseconds.
/// `None` for other lines and while mpv reports no position (`null`).
pub fn parse_time_pos_event(line: &str) -> Option<u64> {
    let (name, data) = parse_property_change(line)?;
    if name != "time-pos" {
        return None;
    }
    let secs = data.as_f64()?;
    if !secs.is_finite() {
        return None;
    }
    Some((secs.max(0.0) * 1000.0).round() as u64)
}

/// Whether `line` is mpv's `seek` event (a seek started).
pub fn is_seek_event(line: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(line.trim())
        .is_ok_and(|v| v["event"].as_str() == Some("seek"))
}

/// A playhead jump bigger than this beyond normal progress counts as a seek
/// even if no `seek` event was seen.
const SEEK_JUMP_MS: u64 = 5_000;
/// After a `seek` event, a position this far from the last one is the target.
const SEEK_EVENT_MIN_MS: u64 = 800;
/// How long a `seek` event keeps waiting for the new position.
const SEEK_EVENT_WINDOW: std::time::Duration = std::time::Duration::from_secs(3);
/// Normal progress is extrapolated for at most this long (pauses send nothing).
const MAX_EXTRAPOLATE_MS: u64 = 2_500;

/// Tells seeks apart from normal playback in the `time-pos` feed: a `seek`
/// event followed by a moved position, or (without the event) a jump of more
/// than 5 s against wall-clock progress.
#[derive(Default)]
pub struct SeekDetector {
    last: Option<(u64, std::time::Instant)>,
    flagged: Option<std::time::Instant>,
}

impl SeekDetector {
    pub fn on_seek_event(&mut self, now: std::time::Instant) {
        self.flagged = Some(now);
    }

    /// Feeds one position; `Some(pos)` when it is the target of a seek.
    pub fn on_time_pos(&mut self, pos: u64, now: std::time::Instant) -> Option<u64> {
        let (last, at) = self.last.replace((pos, now))?;
        let progress = (now.duration_since(at).as_millis() as u64).min(MAX_EXTRAPOLATE_MS);
        let off = pos.abs_diff(last + progress);
        let flagged = self
            .flagged
            .is_some_and(|t| now.duration_since(t) <= SEEK_EVENT_WINDOW);
        if flagged && pos.abs_diff(last) >= SEEK_EVENT_MIN_MS {
            self.flagged = None;
            return Some(pos);
        }
        if off > SEEK_JUMP_MS {
            self.flagged = None;
            return Some(pos);
        }
        None
    }
}

/// True for the reply (success or not) to one of our fallback commands.
pub fn is_fallback_reply(line: &str) -> bool {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
        return false;
    };
    v["request_id"]
        .as_u64()
        .is_some_and(|id| (FALLBACK_ID_BASE..FALLBACK_ID_BASE + 100).contains(&id))
        && v["error"].as_str().is_some()
}

/// True for the failed reply to one of our parameter commands.
pub fn is_failed_command_reply(line: &str) -> bool {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
        return false;
    };
    v["request_id"].as_u64() == Some(0) && v["error"].as_str().is_some_and(|e| e != "success")
}

/// request_id of our `vo-passes` query (0 is the parameter commands).
const PASSES_REQUEST_ID: u64 = 9;

/// Log lines libplacebo / mpv print when a user shader cannot be used.
const SHADER_ERRORS: [&str; 4] = [
    "Failed to parse user shader",
    "Failed creating render pass",
    "Failed executing hook",
    "shaderc compile status 'error'",
];

/// Reason (first line of the log text) when `line` is an mpv `log-message`
/// event saying our shader at `shader` failed to load, parse, compile or
/// run. `None` for everything else, including the shader-source dump that
/// follows a compile error.
pub fn shader_failure(line: &str, shader: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    if v["event"].as_str() != Some("log-message") || v["level"].as_str() != Some("error") {
        return None;
    }
    let text = v["text"].as_str()?.lines().next()?.trim();
    let prefix = v["prefix"].as_str().unwrap_or("");
    let ours = prefix.starts_with("vo/") && SHADER_ERRORS.iter().any(|e| text.contains(e));
    let missing = text.contains(shader) && (text.contains("open") || text.contains("Open"));
    (ours || missing).then(|| text.to_string())
}

/// Whether our hook's render pass shows up in `vo-passes`.
#[derive(Debug, PartialEq, Eq)]
pub enum PassHealth {
    Running,
    Missing,
    /// Nothing rendered yet (or property unavailable): no verdict.
    Unknown,
    /// The media has no video (audio only): the hook has no frame to run on,
    /// so its absence says nothing about the shader.
    NoVideo,
}

/// Judges a `vo-passes` value: our shader's passes are described "glass ...".
/// `has_video` is whether mpv reports decoded video parameters; without a
/// video frame the shader never runs and that is not a failure.
pub fn shader_pass_health(passes: &serde_json::Value, has_video: bool) -> PassHealth {
    if !has_video {
        return PassHealth::NoVideo;
    }
    let descs: Vec<&str> = ["fresh", "redraw"]
        .iter()
        .filter_map(|k| passes[k].as_array())
        .flatten()
        .filter_map(|p| p["desc"].as_str())
        .collect();
    if descs.is_empty() {
        PassHealth::Unknown
    } else if descs.iter().any(|d| d.starts_with("glass")) {
        PassHealth::Running
    } else {
        PassHealth::Missing
    }
}

/// The `data` of the reply to our `vo-passes` query (`Null` when mpv has
/// none yet); `None` for any other line.
pub fn parse_passes_reply(line: &str) -> Option<serde_json::Value> {
    let v: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    if v["request_id"].as_u64() != Some(PASSES_REQUEST_ID) {
        return None;
    }
    Some(v["data"].clone())
}

/// What the box observer does with a `sub-text` change.
#[derive(Debug, PartialEq, Eq)]
pub enum BlurAction {
    /// Show the box for this text.
    Apply,
    /// Text went empty while the box is on: switch it off after the delay,
    /// unless new text arrives first.
    ArmOff,
    /// Nothing to do.
    Ignore,
}

/// Pure decision for one `sub-text` change, given whether the box is on.
pub fn blur_action(text: &str, active: bool) -> BlurAction {
    if !text.trim().is_empty() {
        BlurAction::Apply
    } else if active {
        BlurAction::ArmOff
    } else {
        BlurAction::Ignore
    }
}

/// Gap kept between the subtitle block and the control bar (real px).
const CLEAR_GAP_PX: f32 = 8.0;
/// The `margin` a style has by default; in the black bar `r`/`R` move the
/// subtitle by the difference to it.
const BASE_MARGIN: u32 = 24;
/// The block that must fit in a black bar: the most lines a cue has.
const BAR_LINES: usize = 2;

/// Window geometry from mpv's `osd-dimensions` (real px).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dims {
    pub win_h: f32,
    /// Black bar above / below the video.
    pub mt: f32,
    pub mb: f32,
}

impl Dims {
    /// `None` while mpv reports no size.
    pub fn from_osd_dimensions(v: &serde_json::Value) -> Option<Dims> {
        let n = |k: &str| v[k].as_f64().unwrap_or(0.0) as f32;
        let d = Dims {
            win_h: n("h"),
            mt: n("mt").max(0.0),
            mb: n("mb").max(0.0),
        };
        (d.win_h > 0.0 && d.win_h - d.mt - d.mb > 0.0).then_some(d)
    }

    fn scale(&self) -> f32 {
        self.win_h / OSD_HEIGHT
    }
}

/// Where the subtitle goes and what the glass box must follow.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    /// The style to draw: its `margin` is the distance from the video edge
    /// (720 space), lift included. Meaningless when `in_bar`.
    pub style: SubtitleStyle,
    /// Value for mpv's `sub-margin-y` (720 space): with `sub-use-margins` it
    /// is measured from the window edge, black bars included.
    pub mpv_margin: u32,
    /// The subtitle sits in a black bar: no box over the video is drawn.
    pub in_bar: bool,
}

impl Placed {
    /// The style as configured, with no window known.
    pub fn plain(style: SubtitleStyle) -> Placed {
        Placed {
            mpv_margin: style.margin,
            style,
            in_bar: false,
        }
    }
}

/// (height of a `lines`-line subtitle block, its padding below the text) in
/// real px, box padding and text edge included.
fn block_px(style: &SubtitleStyle, k: f32, lines: usize) -> (f32, f32) {
    let size = style.font_size * k;
    let pad = style.padding_y * size + edge_extent(style) * k;
    (lines as f32 * size * BAND_LINE_HEIGHT + 2.0 * pad, pad)
}

/// Decides where the bottom subtitle goes, taking as little of the picture as
/// possible: in a black bar that holds the block above the control zone
/// (never moves); otherwise at the configured margin, lifted by exactly the
/// overlap with the control zone while `controls_visible`.
pub fn place(base: &SubtitleStyle, dims: Option<Dims>, controls_visible: bool) -> Placed {
    let Some(d) = dims else {
        return Placed::plain(base.clone());
    };
    let k = d.scale();
    if base.position == Position::Top {
        return Placed {
            style: base.clone(),
            mpv_margin: base.margin + (d.mt / k).round() as u32,
            in_bar: false,
        };
    }
    let controls = base.controls_px as f32;
    let (block2, pad) = block_px(base, k, BAR_LINES);
    if d.mb >= controls + CLEAR_GAP_PX + block2 {
        // Text bottom, px above the window edge: just over the control zone,
        // moved by r/R but never into it nor out of the bar.
        let lowest = controls + CLEAR_GAP_PX + pad;
        let highest = d.mb - (block2 - pad);
        let want = lowest + (base.margin as f32 - BASE_MARGIN as f32) * k;
        return Placed {
            style: base.clone(),
            mpv_margin: (want.clamp(lowest, highest.max(lowest)) / k).round() as u32,
            in_bar: true,
        };
    }
    // In the picture. Block bottom, px above the window edge:
    let bottom = d.mb + base.margin as f32 * k - pad;
    let lift = if controls_visible && bottom < controls {
        ((controls + CLEAR_GAP_PX - bottom) / k).ceil() as u32
    } else {
        0
    };
    let mut style = base.clone();
    style.margin += lift;
    Placed {
        mpv_margin: style.margin + (d.mb / k).round() as u32,
        style,
        in_bar: false,
    }
}

/// [`place`] with `extra` px more room kept clear above the window's controls
/// (a box of the window stands there).
pub fn place_lifted(
    base: &SubtitleStyle,
    dims: Option<Dims>,
    controls_visible: bool,
    extra: u32,
) -> Placed {
    if extra == 0 {
        return place(base, dims, controls_visible);
    }
    let mut b = base.clone();
    b.controls_px = b.controls_px.saturating_add(extra);
    place(&b, dims, controls_visible)
}

/// The bar stays up this long after the mouse last moved (OSC and uosc hide
/// after about one second of rest).
const OSC_HOLD: Duration = Duration::from_millis(1500);
/// A mouse resting this many control-bar heights above the bottom edge keeps
/// the bar up (uosc shows it on proximity).
const OSC_ZONE_BARS: f32 = 2.0;

/// Guesses whether the control bar is showing from the mouse alone: mpv
/// exposes no "bar visible" property that works for both its own OSC and
/// scripts such as uosc, but all of them show the bar while the mouse moves
/// over the window or rests near the bottom edge.
#[derive(Debug, Default)]
pub struct OscTracker {
    pos: Option<(i64, i64)>,
    hover: bool,
    win_h: f32,
    controls_px: f32,
    last_move: Option<tokio::time::Instant>,
}

impl OscTracker {
    pub fn on_window(&mut self, h: f32, controls_px: u32) {
        self.win_h = h;
        self.controls_px = controls_px as f32;
    }

    /// A `mouse-pos` update (`{"x":..,"y":..,"hover":..}`).
    pub fn on_mouse(&mut self, v: &serde_json::Value, now: tokio::time::Instant) {
        let hover = v["hover"].as_bool().unwrap_or(false);
        let pos = (
            v["x"].as_f64().unwrap_or(0.0) as i64,
            v["y"].as_f64().unwrap_or(0.0) as i64,
        );
        if hover && (!self.hover || self.pos != Some(pos)) {
            self.last_move = Some(now);
        }
        if !hover {
            self.last_move = None;
        }
        self.hover = hover;
        self.pos = Some(pos);
    }

    fn in_zone(&self) -> bool {
        self.win_h > 0.0
            && self
                .pos
                .is_some_and(|(_, y)| y as f32 >= self.win_h - self.controls_px * OSC_ZONE_BARS)
    }

    pub fn lifted(&self, now: tokio::time::Instant) -> bool {
        self.hover
            && (self.in_zone()
                || self
                    .last_move
                    .is_some_and(|t| now.saturating_duration_since(t) < OSC_HOLD))
    }

    /// When `lifted` next turns false by itself (the hold running out).
    pub fn release_at(&self, now: tokio::time::Instant) -> Option<tokio::time::Instant> {
        let t = self.last_move? + OSC_HOLD;
        (self.hover && !self.in_zone() && t > now).then_some(t)
    }
}

/// Live adjustments the user can make with the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StyleKey {
    Raise,
    Lower,
    Bigger,
    Smaller,
}

const MARGIN_STEP: u32 = 4;
const FONT_STEP: f32 = 2.0;

/// (mpv key, script-message name, adjustment). The keys keep mpv's own
/// meaning for `r`/`R` (subtitle up/down) and `G`/`F` (subtitle bigger/smaller).
pub const STYLE_KEYS: [(&str, &str, StyleKey); 4] = [
    ("r", "chevren-sub-raise", StyleKey::Raise),
    ("R", "chevren-sub-lower", StyleKey::Lower),
    ("G", "chevren-sub-bigger", StyleKey::Bigger),
    ("F", "chevren-sub-smaller", StyleKey::Smaller),
];

/// IPC lines that bind the adjustment keys to `script-message`s (which mpv
/// then reports as `client-message` events).
pub fn keybind_commands() -> Vec<String> {
    STYLE_KEYS
        .iter()
        .map(|(key, msg, _)| command_json(&["keybind", key, &format!("script-message {msg}")], 0))
        .collect()
}

/// The adjustment named by a `client-message` event line.
pub fn parse_style_key(line: &str) -> Option<StyleKey> {
    let v: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    if v["event"].as_str() != Some("client-message") {
        return None;
    }
    let name = v["args"].get(0)?.as_str()?;
    STYLE_KEYS.iter().find(|(_, m, _)| *m == name).map(|k| k.2)
}

/// The new base style after one key press, and the OSD text to show.
pub fn adjust_style(base: &SubtitleStyle, key: StyleKey) -> (SubtitleStyle, String) {
    use crate::subtitle_overrides::{FONT_SIZE_MAX, FONT_SIZE_MIN, MARGIN_MAX};
    let mut s = base.clone();
    // "Up" moves the text toward the top of the screen.
    let toward_edge = match (key, s.position) {
        (StyleKey::Raise, Position::Bottom) | (StyleKey::Lower, Position::Top) => Some(true),
        (StyleKey::Lower, Position::Bottom) | (StyleKey::Raise, Position::Top) => Some(false),
        _ => None,
    };
    match toward_edge {
        Some(true) => s.margin = (s.margin + MARGIN_STEP).min(MARGIN_MAX.max(s.margin)),
        Some(false) => s.margin = s.margin.saturating_sub(MARGIN_STEP),
        None => {
            let d = if key == StyleKey::Bigger {
                FONT_STEP
            } else {
                -FONT_STEP
            };
            s.font_size = ((s.font_size + d) * 100.0).round() / 100.0;
            s.font_size = s.font_size.clamp(FONT_SIZE_MIN, FONT_SIZE_MAX);
        }
    }
    let text = if toward_edge.is_some() {
        crate::messages::osd_sub_height(s.margin)
    } else {
        crate::messages::osd_sub_size(s.font_size)
    };
    (s, text)
}

/// `script-message` names the window sends to the style controller.
pub const MSG_SUB_SET: &str = "chevren-sub-set";
pub const MSG_CONTROLS: &str = "chevren-controls";
pub const MSG_LIFT: &str = "chevren-lift";

/// What the embedding window asks of the style controller.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GuiMessage {
    /// Subtitle height (720 space) and size, as the `Aa` box sets them.
    SubSet { margin: u32, font_size: f32 },
    /// The window's own controls are on screen: keep the subtitle above them.
    Controls(bool),
    /// A box of the window stands over the subtitle: hold it this many real
    /// px higher while the controls are up (0 = none).
    Lift(u32),
}

/// The window message in a `client-message` event line.
pub fn parse_gui_message(line: &str) -> Option<GuiMessage> {
    let v: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    if v["event"].as_str() != Some("client-message") {
        return None;
    }
    let args = v["args"].as_array()?;
    match args.first()?.as_str()? {
        MSG_SUB_SET => {
            let margin = args.get(1)?.as_str()?.parse::<f32>().ok()?;
            let font_size = args.get(2)?.as_str()?.parse::<f32>().ok()?;
            (margin.is_finite() && font_size.is_finite()).then_some(GuiMessage::SubSet {
                margin: margin.round().max(0.0) as u32,
                font_size,
            })
        }
        MSG_CONTROLS => Some(GuiMessage::Controls(args.get(1)?.as_str()? == "1")),
        MSG_LIFT => Some(GuiMessage::Lift(
            args.get(1)?.as_str()?.parse::<u32>().ok()?,
        )),
        _ => None,
    }
}

/// Puts a `SubSet` into `base` (clamped) and returns the overrides it makes.
pub fn apply_sub_set(
    base: &mut SubtitleStyle,
    margin: u32,
    font_size: f32,
) -> crate::subtitle_overrides::SubtitleOverrides {
    use crate::subtitle_overrides::{FONT_SIZE_MAX, FONT_SIZE_MIN, MARGIN_MAX, SubtitleOverrides};
    base.margin = margin.min(MARGIN_MAX);
    base.font_size = font_size.clamp(FONT_SIZE_MIN, FONT_SIZE_MAX);
    SubtitleOverrides {
        margin: Some(base.margin),
        font_size: Some(base.font_size),
        ..Default::default()
    }
}

/// The values to persist for `base`, keeping what was already overridden.
pub fn overrides_after(
    prev: crate::subtitle_overrides::SubtitleOverrides,
    base: &SubtitleStyle,
    key: StyleKey,
) -> crate::subtitle_overrides::SubtitleOverrides {
    let mut o = prev;
    match key {
        StyleKey::Raise | StyleKey::Lower => o.margin = Some(base.margin),
        StyleKey::Bigger | StyleKey::Smaller => o.font_size = Some(base.font_size),
    }
    o
}

/// IPC lines that put `style`'s height and size on screen, and a `show-text`
/// with `osd` when given.
pub fn style_commands(placed: &Placed, osd: Option<&str>) -> Vec<String> {
    let mut v = vec![
        command_json(
            &[
                "set_property",
                "sub-margin-y",
                &placed.mpv_margin.to_string(),
            ],
            0,
        ),
        command_json(
            &[
                "set_property",
                "sub-font-size",
                &placed.style.font_size.to_string(),
            ],
            0,
        ),
    ];
    if let Some(t) = osd {
        v.push(osd_command(t));
    }
    v
}

/// IPC line that shows `text` on mpv's OSD for 1.5 s.
pub fn osd_command(text: &str) -> String {
    command_json(&["show-text", text, "1500"], 0)
}

fn debug_warn(msg: &str) {
    if std::env::var_os("CHEVREN_DEBUG").is_some() {
        eprintln!("chevren: {msg}");
    }
}

pub struct Mpv {
    /// `None` when mpv is embedded in the GUI and only reached over its socket.
    child: Option<tokio::process::Child>,
    /// Embedded only: resolves when mpv reports our file ended or went idle.
    end_watch: Option<tokio::task::JoinHandle<()>>,
    ipc: MpvIpc,
    observers: Vec<tokio::task::JoinHandle<()>>,
    shader_file: Option<std::path::PathBuf>,
}

impl Drop for Mpv {
    fn drop(&mut self) {
        if let Some(h) = self.end_watch.take() {
            h.abort();
        }
        for h in self.observers.drain(..) {
            h.abort();
        }
        if let Some(f) = self.shader_file.take() {
            let _ = std::fs::remove_file(f);
        }
    }
}

impl Mpv {
    /// Starts mpv on `media` and connects to its IPC socket.
    pub async fn launch(
        media: &str,
        socket: &Path,
        style: &SubtitleStyle,
        start_secs: u64,
        overrides: &Path,
    ) -> Result<Mpv, PlayerError> {
        let _ = std::fs::remove_file(socket);
        // Blur needs the shader on disk before mpv starts.
        let shader_file = if style.needs_shader() {
            let f = socket.with_extension("glsl");
            match std::fs::write(&f, GLASS_SHADER) {
                Ok(()) => Some(f),
                Err(e) => {
                    debug_warn(&format!("glass box disabled, cannot write shader: {e}"));
                    None
                }
            }
        } else {
            None
        };
        let args = external_args(
            media,
            socket,
            style,
            shader_file.as_deref(),
            start_secs,
            &crate::source::auth::current(),
        );
        let mut cmd = tokio::process::Command::new("mpv");
        cmd.args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        // A crashed or SIGKILLed chevren must not leave mpv open.
        crate::child::die_with_parent(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| {
            if let Some(f) = &shader_file {
                let _ = std::fs::remove_file(f);
            }
            if e.kind() == std::io::ErrorKind::NotFound {
                PlayerError::MpvMissing
            } else {
                PlayerError::Launch(e.to_string())
            }
        })?;
        // mpv needs a moment to create the socket.
        let mut last = PlayerError::Launch("mpv socket did not appear".into());
        for _ in 0..100 {
            if let Ok(Some(status)) = child.try_wait() {
                if let Some(f) = &shader_file {
                    let _ = std::fs::remove_file(f);
                }
                return Err(PlayerError::Launch(format!("mpv exited early: {status}")));
            }
            match MpvIpc::connect(socket).await {
                Ok(ipc) => {
                    let observers = spawn_observers(
                        socket,
                        style,
                        shader_file.as_deref(),
                        Some(overrides.to_path_buf()),
                    );
                    return Ok(Mpv {
                        child: Some(child),
                        end_watch: None,
                        ipc,
                        observers,
                        shader_file,
                    });
                }
                Err(PlayerError::Unsupported) => {
                    if let Some(f) = &shader_file {
                        let _ = std::fs::remove_file(f);
                    }
                    return Err(PlayerError::Unsupported);
                }
                Err(e) => last = e,
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if let Some(f) = &shader_file {
            let _ = std::fs::remove_file(f);
        }
        Err(PlayerError::Launch(format!("could not connect: {last}")))
    }

    /// Connects to an mpv that is already running (embedded in the GUI) over
    /// its IPC socket. Waits for the socket like [`Mpv::launch`]; no process
    /// is started or owned.
    pub async fn attach(
        socket: &Path,
        style: &SubtitleStyle,
        overrides: &Path,
    ) -> Result<Mpv, PlayerError> {
        let mut last = PlayerError::Launch("mpv socket did not appear".into());
        for _ in 0..100 {
            match MpvIpc::connect(socket).await {
                Ok(ipc) => {
                    // No shader: a glass box is the native fallback box.
                    let observers =
                        spawn_observers(socket, style, None, Some(overrides.to_path_buf()));
                    return Ok(Mpv {
                        child: None,
                        end_watch: Some(tokio::spawn(run_end_watcher(socket.to_path_buf()))),
                        ipc,
                        observers,
                        shader_file: None,
                    });
                }
                Err(PlayerError::Unsupported) => return Err(PlayerError::Unsupported),
                Err(e) => last = e,
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Err(PlayerError::Launch(format!("could not connect: {last}")))
    }

    pub async fn add_sub(&mut self, path: &Path) -> Result<(), PlayerError> {
        let p = path.to_string_lossy();
        // mpv accepts IPC before the media (yt-dlp resolution) is loaded.
        self.ipc
            .command_retry(
                &["sub-add", &p, "select"],
                ADD_SUB_RETRY_EVERY,
                ADD_SUB_RETRY_TOTAL,
            )
            .await
    }

    pub async fn reload_sub(&mut self) -> Result<(), PlayerError> {
        // Fails with "error running command" while the media still loads.
        self.ipc
            .command_retry(&["sub-reload"], ADD_SUB_RETRY_EVERY, RELOAD_RETRY_TOTAL)
            .await
    }
}

#[async_trait::async_trait]
impl SubPlayer for Mpv {
    async fn add_sub(&mut self, path: &Path) -> Result<(), PlayerError> {
        Mpv::add_sub(self, path).await
    }
    async fn reload_sub(&mut self) -> Result<(), PlayerError> {
        Mpv::reload_sub(self).await
    }
    async fn wait(&mut self) {
        match self.child.as_mut() {
            Some(child) => {
                let _ = child.wait().await;
                // The observers end on their own once mpv closes the socket;
                // the style controller writes pending overrides on the way out.
                for mut h in self.observers.drain(..) {
                    if tokio::time::timeout(Duration::from_secs(1), &mut h)
                        .await
                        .is_err()
                    {
                        h.abort();
                    }
                }
            }
            // Embedded: there is no process to wait for. The file ending or
            // mpv going idle (or the socket closing) ends the wait; mpv itself
            // is never told to quit.
            None => {
                if let Some(h) = self.end_watch.take() {
                    let _ = h.await;
                }
                for h in self.observers.drain(..) {
                    h.abort();
                }
            }
        }
        if let Some(f) = self.shader_file.take() {
            let _ = std::fs::remove_file(f);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Preset;

    fn has(a: &[String], x: &str) -> bool {
        a.iter().any(|y| y == x)
    }

    /// Plan 1c's look: size 30, native box.
    fn classic() -> SubtitleStyle {
        Preset::Classic.base()
    }

    fn est() -> Measure {
        Measure::estimate()
    }

    #[test]
    fn mpv_args_classic_reproduces_plan_1c() {
        let a = mpv_args("URL", Path::new("/s.sock"), &classic(), None);
        assert_eq!(
            a,
            vec![
                "--input-ipc-server=/s.sock",
                "--force-window=yes",
                "--sub-use-margins=yes",
                "--sub-font=sans-serif",
                "--sub-font-size=30",
                "--sub-color=#FFFFFFFF",
                "--sub-align-y=bottom",
                "--sub-margin-y=24",
                "--sub-border-style=background-box",
                "--sub-back-color=#BF000000",
                "--sub-shadow-offset=0",
                "URL",
            ]
        );
    }

    #[test]
    fn external_args_unchanged() {
        let p = Path::new("/s.sock");
        let sh = Path::new("/sh.glsl");
        let strs = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            external_args(
                "URL",
                p,
                &Preset::Glass.base(),
                Some(sh),
                42,
                &YoutubeAuth::Off
            ),
            strs(&[
                "--input-ipc-server=/s.sock",
                "--force-window=yes",
                "--sub-use-margins=yes",
                "--sub-font=Inter SemiBold",
                "--sub-font-size=30.24",
                "--sub-color=#FFFFFFFF",
                "--sub-align-y=bottom",
                "--sub-margin-y=24",
                "--sub-border-style=outline-and-shadow",
                "--sub-back-color=#59000000",
                "--sub-outline-size=0",
                "--sub-shadow-offset=1",
                "--vo=gpu-next",
                "--glsl-shaders=/sh.glsl",
                "--glsl-shader-opts=active=0",
                "--start=42",
                "URL",
            ])
        );
        assert_eq!(
            external_args("URL", p, &Preset::Glass.base(), None, 42, &YoutubeAuth::Off),
            strs(&[
                "--input-ipc-server=/s.sock",
                "--force-window=yes",
                "--sub-use-margins=yes",
                "--sub-font=Inter SemiBold",
                "--sub-font-size=30.24",
                "--sub-color=#FFFFFFFF",
                "--sub-align-y=bottom",
                "--sub-margin-y=24",
                "--sub-border-style=background-box",
                "--sub-back-color=#73000000",
                "--sub-shadow-offset=1",
                "--start=42",
                "URL",
            ])
        );
        assert_eq!(
            external_args(
                "URL",
                p,
                &Preset::Netflix.base(),
                Some(sh),
                42,
                &YoutubeAuth::Off
            ),
            strs(&[
                "--input-ipc-server=/s.sock",
                "--force-window=yes",
                "--sub-use-margins=yes",
                "--sub-font=sans-serif",
                "--sub-font-size=33.12",
                "--sub-color=#FFFFFFFF",
                "--sub-align-y=bottom",
                "--sub-margin-y=24",
                "--sub-bold=yes",
                "--sub-border-style=outline-and-shadow",
                "--sub-back-color=#CC000000",
                "--sub-outline-size=0",
                "--sub-shadow-offset=2",
                "--start=42",
                "URL",
            ])
        );
        assert_eq!(
            mpv_args_at("URL", p, &classic(), None, 7),
            external_args("URL", p, &classic(), None, 7, &YoutubeAuth::Off)
        );
    }

    #[test]
    fn embedded_options_have_no_vo_or_shader() {
        let sock = Path::new("/run/chevren/mpv-gui.sock");
        for preset in [
            Preset::Classic,
            Preset::Glass,
            Preset::Apple,
            Preset::Netflix,
        ] {
            let o = embedded_options(&preset.base(), sock, 42);
            assert_eq!(
                o[0],
                (
                    "input-ipc-server".into(),
                    "/run/chevren/mpv-gui.sock".into()
                )
            );
            for (k, v) in &o {
                assert!(!k.starts_with("--"), "{k}");
                assert!(
                    !k.contains("glsl") && k != "vo" && k != "force-window",
                    "{k}={v}"
                );
            }
            assert!(o.contains(&("start".into(), "42".into())));
            assert!(
                !embedded_options(&preset.base(), sock, 0)
                    .iter()
                    .any(|(k, _)| k == "start")
            );
        }
    }

    #[test]
    fn external_args_carry_cookie_option() {
        let p = Path::new("/s");
        let auth = YoutubeAuth::Browser {
            browser: "firefox".into(),
            profile: Some("/p,q".into()),
            label: "Zen".into(),
        };
        let with = external_args("URL", p, &classic(), None, 0, &auth);
        assert!(
            with.contains(
                &"--ytdl-raw-options-append=cookies-from-browser=firefox:/p,q".to_string()
            ),
            "{with:?}"
        );
        assert_eq!(with.last().unwrap(), "URL");
        let off = external_args("URL", p, &classic(), None, 0, &YoutubeAuth::Off);
        assert!(!off.iter().any(|a| a.contains("ytdl-raw-options")));
    }

    #[test]
    fn embedded_glass_falls_back_to_native_box() {
        let o = subtitle_options(&Preset::Glass.base(), 0);
        assert!(o.contains(&("sub-border-style".into(), "background-box".into())));
        assert_eq!(
            o,
            external_args(
                "U",
                Path::new("/s"),
                &Preset::Glass.base(),
                None,
                0,
                &YoutubeAuth::Off
            )
            .iter()
            .skip(2)
            .take(o.len())
            .filter_map(|a| a.strip_prefix("--")?.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect::<Vec<_>>()
        );
    }

    #[test]
    fn mpv_args_flat_is_a_native_box_without_shader() {
        let a = mpv_args("URL", Path::new("/s.sock"), &Preset::Flat.base(), None);
        for want in [
            "--sub-border-style=background-box",
            "--sub-back-color=#9E000000",
            "--sub-outline-color=#00000000",
            "--sub-outline-size=9",
            "--sub-shadow-offset=0",
        ] {
            assert!(a.iter().any(|x| x == want), "{want}");
        }
        assert!(!a.iter().any(|x| x.contains("glsl") || x.contains("--vo")));
    }

    #[test]
    fn mpv_args_start_goes_before_the_media() {
        let p = Path::new("/s.sock");
        let none = mpv_args_at("URL", p, &classic(), None, 0);
        assert!(!none.iter().any(|a| a.starts_with("--start")));
        let a = mpv_args_at("URL", p, &classic(), None, 42);
        let n = a.len();
        assert_eq!(a[n - 2], "--start=42");
        assert_eq!(a[n - 1], "URL");
    }

    #[test]
    fn mpv_args_each_edge_value() {
        let mk = |edge, boxed: bool| SubtitleStyle {
            edge,
            box_kind: if boxed {
                BoxKind::Native
            } else {
                BoxKind::None
            },
            ..classic()
        };
        let p = Path::new("/s");
        let a = mpv_args("U", p, &mk(Edge::Outline, true), None);
        assert!(has(&a, "--sub-outline-size=1.5") && has(&a, "--sub-shadow-offset=0"));
        let a = mpv_args("U", p, &mk(Edge::Shadow, true), None);
        assert!(has(&a, "--sub-shadow-offset=2"));
        assert!(!a.iter().any(|x| x.starts_with("--sub-outline-size")));
        let a = mpv_args("U", p, &mk(Edge::Outline, false), None);
        assert!(has(&a, "--sub-border-style=outline-and-shadow"));
        assert!(has(&a, "--sub-outline-size=2.5"));
        assert!(!a.iter().any(|x| x.starts_with("--sub-back-color")));
        let a = mpv_args("U", p, &mk(Edge::None, false), None);
        assert!(has(&a, "--sub-outline-size=0") && has(&a, "--sub-shadow-offset=0"));
    }

    #[test]
    fn mpv_args_top_position_and_colors() {
        let style = SubtitleStyle {
            position: Position::Top,
            text_color: "#FFD700".into(),
            text_opacity: 0.5,
            ..classic()
        };
        let a = mpv_args("U", Path::new("/s"), &style, None);
        assert!(has(&a, "--sub-align-y=top"));
        assert!(has(&a, "--sub-color=#80FFD700"));
        assert_eq!(a.last().unwrap(), "U");
    }

    #[test]
    fn shader_args_follow_preset() {
        let sh = Path::new("/run/s.glsl");
        let p = Path::new("/s");
        // Classic without blur needs no shader.
        let off = mpv_args("U", p, &classic(), Some(sh));
        assert!(!off.iter().any(|x| x.contains("glsl") || x.contains("--vo")));
        // Classic with blur: band shader, native box kept.
        let blurred = SubtitleStyle {
            blur: 8,
            ..classic()
        };
        let a = mpv_args("U", p, &blurred, Some(sh));
        assert!(has(&a, "--vo=gpu-next"));
        assert!(has(&a, "--glsl-shaders=/run/s.glsl"));
        assert!(has(&a, "--glsl-shader-opts=active=0"));
        assert!(has(&a, "--sub-border-style=background-box"));
        assert_eq!(a.last().unwrap(), "U");
        // Glass: shader on, no native box, soft black shadow.
        let g = mpv_args("U", p, &Preset::Glass.base(), Some(sh));
        assert!(has(&g, "--vo=gpu-next") && has(&g, "--sub-font=Inter SemiBold"));
        assert!(has(&g, "--sub-border-style=outline-and-shadow"));
        assert!(has(&g, "--sub-back-color=#59000000"));
        assert!(has(&g, "--sub-shadow-offset=1") && has(&g, "--sub-outline-size=0"));
        assert!(has(&g, "--sub-font-size=30.24"));
        // Apple: shader on with blur 0, no shadow.
        let ap = mpv_args("U", p, &Preset::Apple.base(), Some(sh));
        assert!(has(&ap, "--glsl-shaders=/run/s.glsl"));
        assert!(has(&ap, "--sub-shadow-offset=0"));
        assert!(!ap.iter().any(|x| x.starts_with("--sub-back-color")));
        // Netflix: bold, shadow, no box, no shader.
        let n = mpv_args("U", p, &Preset::Netflix.base(), Some(sh));
        assert!(has(&n, "--sub-bold=yes") && has(&n, "--sub-back-color=#CC000000"));
        assert!(!n.iter().any(|x| x.contains("glsl")));
    }

    #[test]
    fn glass_without_shader_falls_back_to_native_box() {
        let g = mpv_args("U", Path::new("/s"), &Preset::Glass.base(), None);
        assert!(has(&g, "--sub-border-style=background-box"));
        assert!(has(&g, "--sub-back-color=#73000000"));
        assert!(!g.iter().any(|x| x.contains("glsl") || x.contains("--vo")));
        let blurred = SubtitleStyle {
            blur: 8,
            ..classic()
        };
        let none = mpv_args("U", Path::new("/s"), &blurred, None);
        assert!(!none.iter().any(|x| x.contains("glsl")));
    }

    #[test]
    fn band_bottom_one_and_two_lines() {
        let s = classic(); // size 30, margin 24
        let line = 30.0 * 1.25 / 720.0;
        let (t1, b1) = band_fractions(1, &s, Frame::filling(1280.0, 720.0));
        assert!((b1 - (1.0 - 24.0 / 720.0 + line / 2.0)).abs() < 1e-5);
        assert!((b1 - t1 - 2.0 * line).abs() < 1e-5);
        let (t2, b2) = band_fractions(2, &s, Frame::filling(1280.0, 720.0));
        assert_eq!(b1, b2);
        assert!((b2 - t2 - 3.0 * line).abs() < 1e-5);
        assert!(t2 < t1);
    }

    #[test]
    fn band_follows_the_window_height_when_letterboxed() {
        // 1920x1080 window, 1920x800 video centred: libass scales text by
        // the window height (1.5), not the video's (800/720).
        let frame = Frame::from_osd_dimensions(&serde_json::json!(
            {"w":1920,"h":1080,"ml":0,"mr":0,"mt":140,"mb":140}
        ))
        .unwrap();
        let s = classic(); // size 30, margin 24
        let (t, b) = band_fractions(1, &s, frame);
        let line = 30.0 * 1.25 * 1.5; // window px
        let bottom_px = 800.0 - 24.0 * 1.5 + line / 2.0;
        let top_px = 800.0 - 24.0 * 1.5 - line - line / 2.0;
        assert!((b - bottom_px / 800.0).abs() < 1e-4, "{b}");
        assert!((t - top_px / 800.0).abs() < 1e-4, "{t}");
        // The old video-fraction maths put the top at 0.8887.
        assert!(t < 0.8887 - 0.03, "{t}");
    }

    #[test]
    fn band_pillarboxed_keeps_full_video_width_and_height_maths() {
        // 1600x720 window, 960x720 video centred (side bars): the scale is
        // the window height / 720 = 1, the video height is the window's.
        let frame = Frame::from_osd_dimensions(&serde_json::json!(
            {"w":1600,"h":720,"ml":320,"mr":320,"mt":0,"mb":0}
        ))
        .unwrap();
        let s = classic();
        assert_eq!(
            band_fractions(1, &s, frame),
            band_fractions(1, &s, Frame::filling(960.0, 720.0))
        );
        let p = shader_params(
            "hi",
            &SubtitleStyle {
                blur: 8,
                ..classic()
            },
            &est(),
            frame,
        );
        let get = |k: &str| p.iter().find(|(n, _)| *n == k).unwrap().1.clone();
        // x runs over the video, not the window.
        assert_eq!(
            (get("box_x0").as_str(), get("box_x1").as_str()),
            ("0.00000", "1.00000")
        );
        // Bars on a taller window shift y: 1000x1500 window, 1000x562 video.
        let tall = Frame::from_osd_dimensions(&serde_json::json!(
            {"w":1000,"h":1500,"ml":0,"mr":0,"mt":469,"mb":469}
        ))
        .unwrap();
        let (_, b) = band_fractions(1, &s, tall);
        let k = 1500.0 / 720.0;
        let want = (562.0 - 24.0 * k + 30.0 * 1.25 * k / 2.0) / 562.0;
        assert!((b - want).abs() < 2e-3, "{b} vs {want}");
    }

    #[test]
    fn band_top_position_and_clamping() {
        let s = SubtitleStyle {
            position: Position::Top,
            margin: 0,
            ..classic()
        };
        let line = 30.0 * 1.25 / 720.0;
        let (t, b) = band_fractions(2, &s, Frame::filling(1280.0, 720.0));
        assert_eq!(t, 0.0); // clamped: padding would go above the frame
        assert!((b - (2.0 * line + line / 2.0)).abs() < 1e-5);
        let (t, b) = band_fractions(1, &classic(), Frame::filling(1280.0, 720.0));
        assert!(t > 0.0 && b <= 1.0);
    }

    #[test]
    fn parses_time_pos_property_change() {
        let l = r#"{"event":"property-change","id":4,"name":"time-pos","data":12.3456}"#;
        assert_eq!(parse_time_pos_event(l), Some(12346));
        let zero = r#"{"event":"property-change","id":4,"name":"time-pos","data":0}"#;
        assert_eq!(parse_time_pos_event(zero), Some(0));
        let neg = r#"{"event":"property-change","id":4,"name":"time-pos","data":-0.5}"#;
        assert_eq!(parse_time_pos_event(neg), Some(0));
        let null = r#"{"event":"property-change","id":4,"name":"time-pos"}"#;
        assert_eq!(parse_time_pos_event(null), None);
        let other = r#"{"event":"property-change","id":1,"name":"sub-text","data":"x"}"#;
        assert_eq!(parse_time_pos_event(other), None);
        assert_eq!(parse_time_pos_event("garbage"), None);
    }

    #[test]
    fn parses_sub_text_property_change() {
        let l = r#"{"event":"property-change","id":1,"name":"sub-text","data":"Merhaba\ndünya"}"#;
        assert_eq!(parse_sub_text_event(l).as_deref(), Some("Merhaba\ndünya"));
        let empty = r#"{"event":"property-change","id":1,"name":"sub-text","data":""}"#;
        assert_eq!(parse_sub_text_event(empty).as_deref(), Some(""));
        let null = r#"{"event":"property-change","id":1,"name":"sub-text"}"#;
        assert_eq!(parse_sub_text_event(null).as_deref(), Some(""));
        assert_eq!(parse_sub_text_event(r#"{"event":"idle"}"#), None);
        assert_eq!(
            parse_sub_text_event(r#"{"event":"property-change","name":"pause","data":true}"#),
            None
        );
        assert_eq!(
            parse_sub_text_event(r#"{"request_id":1,"error":"success"}"#),
            None
        );
        assert_eq!(parse_sub_text_event("garbage"), None);
    }

    fn fr() -> Frame {
        Frame::filling(1920.0, 1080.0)
    }

    #[test]
    fn frame_from_osd_dimensions_handles_letterbox() {
        let v = serde_json::json!({"w":1684,"h":1390,"aspect":1.2,"par":1,"ml":0,"mr":0,"mt":221,"mb":222});
        let f = Frame::from_osd_dimensions(&v).unwrap();
        assert_eq!((f.w, f.h), (1684.0, 947.0));
        assert!((f.scale - 1390.0 / 720.0).abs() < 1e-5);
        assert_eq!(Frame::from_osd_dimensions(&serde_json::Value::Null), None);
        assert_eq!(
            Frame::from_osd_dimensions(&serde_json::json!({"w":0,"h":0})),
            None
        );
    }

    #[test]
    fn letterboxed_window_scales_text_by_window_height() {
        let s = Preset::Apple.base();
        let filled = glass_rect("abcd", &s, &est(), Frame::filling(1280.0, 720.0));
        // Same video drawn in a window twice as tall: text is twice as big
        // in px but the video is only as tall as before, so the box is.
        let boxed = Frame {
            w: 1280.0,
            h: 720.0,
            scale: 2.0,
        };
        let r = glass_rect("abcd", &s, &est(), boxed);
        assert!((r.x1 - r.x0) > 1.9 * (filled.x1 - filled.x0));
    }

    #[test]
    fn box_commands_set_every_param_in_one_command() {
        let s = Preset::Glass.base();
        let on = box_commands("a\nb", &s, &est(), fr());
        assert_eq!(on.len(), 1);
        assert!(on[0].contains("\"set_property\",\"glsl-shader-opts\",\""));
        let joined = on.concat();
        for k in [
            "box_x0=",
            "box_x1=",
            "box_y0=",
            "box_y1=",
            "radius=",
            "blur=24",
            "tint_r=",
            "tint_g=",
            "tint_b=",
            "tint_a=0.45",
            "border_a=0.15",
            "active=1",
        ] {
            assert!(joined.contains(k), "{k}");
        }
        let off = box_commands("  ", &s, &est(), fr());
        assert_eq!(off.len(), 1);
        assert!(off[0].contains("\"active=0\""));
    }

    #[test]
    fn glass_rect_bottom_wraps_text_with_padding() {
        let s = Preset::Glass.base(); // size 30.24, pad 0.7 / 0.3 em, shadow 1
        let r = glass_rect("ABCD", &s, &est(), Frame::filling(1280.0, 720.0));
        let size = 30.24_f32;
        let w = 4.0 * 0.55 * size + 2.0 * (0.7 * size + 1.0);
        let frame_w = 1280.0;
        assert!((r.x1 - r.x0 - w / frame_w).abs() < 1e-4);
        assert!(((r.x0 + r.x1) / 2.0 - 0.5).abs() < 1e-5);
        let h = size + 2.0 * (0.3 * size + 1.0);
        assert!((r.y1 - r.y0 - h / 720.0).abs() < 1e-4);
        // Text bottom sits `margin` above the frame bottom, box adds pad.
        assert!((r.y1 - (1.0 - (24.0 - 0.3 * size - 1.0) / 720.0)).abs() < 1e-4);
    }

    #[test]
    fn glass_rect_two_lines_use_widest_line_and_double_height() {
        let s = Preset::Apple.base(); // no edge
        let one = glass_rect("abcd", &s, &est(), Frame::filling(1280.0, 720.0));
        let two = glass_rect("abcd\nab", &s, &est(), Frame::filling(1280.0, 720.0));
        assert!(((two.x1 - two.x0) - (one.x1 - one.x0)).abs() < 1e-6);
        let size = s.font_size;
        assert!(((two.y1 - two.y0) - (one.y1 - one.y0) - size / 720.0).abs() < 1e-4);
        assert_eq!(two.y1, one.y1); // bottom anchored
        assert!(two.y0 < one.y0);
    }

    #[test]
    fn glass_rect_top_position_and_aspect() {
        let s = SubtitleStyle {
            position: Position::Top,
            ..Preset::Apple.base()
        };
        let wide = glass_rect("abcd", &s, &est(), Frame::filling(1280.0, 720.0));
        let narrow = glass_rect("abcd", &s, &est(), Frame::filling(960.0, 720.0));
        assert!(wide.y0 < 0.1 && wide.y1 < 0.2);
        let expect_y0 = (24.0 - 0.2 * s.font_size) / 720.0;
        assert!((wide.y0 - expect_y0).abs() < 1e-4);
        // Same pixel width is a bigger share of a narrower frame.
        assert!(narrow.x1 - narrow.x0 > wide.x1 - wide.x0);
    }

    #[test]
    fn glass_rect_is_clamped_to_the_frame() {
        let long = "x".repeat(300);
        let r = glass_rect(
            &long,
            &Preset::Glass.base(),
            &est(),
            Frame::filling(1280.0, 720.0),
        );
        assert_eq!((r.x0, r.x1), (0.0, 1.0));
    }

    #[test]
    fn classic_blur_keeps_full_width_band_in_real_pixels() {
        let s = SubtitleStyle {
            blur: 8,
            ..classic()
        };
        let p = shader_params("hi", &s, &est(), fr());
        let get = |k: &str| p.iter().find(|(n, _)| *n == k).unwrap().1.clone();
        assert_eq!(
            (get("box_x0").as_str(), get("box_x1").as_str()),
            ("0.00000", "1.00000")
        );
        // 8 real px on a 1080-px frame = 5.33 px of the 720 space.
        assert!((get("blur").parse::<f32>().unwrap() - 8.0 * 720.0 / 1080.0).abs() < 1e-3);
        assert_eq!(
            (get("tint_a").as_str(), get("radius").as_str()),
            ("0.00000", "0.00000")
        );
        let (top, bottom) = band_fractions(1, &s, fr());
        assert_eq!(get("box_y0"), format!("{top:.5}"));
        assert_eq!(get("box_y1"), format!("{bottom:.5}"));
    }

    #[test]
    fn fallback_commands_set_native_box() {
        let c = fallback_commands(&Preset::Glass.base()).concat();
        assert!(c.contains("\"set_property\",\"sub-border-style\",\"background-box\""));
        assert!(c.contains("\"sub-back-color\",\"#73000000\""));
        // The glass look has outline 0, which would leave a zero-padding box.
        assert!(c.contains("\"sub-outline-size\",\"1.65\""));
    }

    #[test]
    fn shader_failure_detects_libplacebo_errors() {
        let l = |prefix: &str, level: &str, text: &str| {
            serde_json::json!({"event":"log-message","prefix":prefix,"level":level,"text":text})
                .to_string()
        };
        let sh = "/tmp/s.glsl";
        let hook = l(
            "vo/gpu-next/libplacebo",
            "error",
            "Failed executing hook, disabling\n",
        );
        assert_eq!(
            shader_failure(&hook, sh).unwrap(),
            "Failed executing hook, disabling"
        );
        let parse = l(
            "vo/gpu-next/libplacebo",
            "error",
            "Failed to parse user shader:\n",
        );
        assert!(shader_failure(&parse, sh).is_some());
        let pass = l(
            "vo/gpu-next/libplacebo",
            "error",
            "Failed creating render pass for dispatch\n",
        );
        assert!(shader_failure(&pass, sh).is_some());
        let open = l(
            "file",
            "error",
            "Cannot open file '/tmp/s.glsl': No such file or directory\n",
        );
        assert!(shader_failure(&open, sh).is_some());
        // Another file failing to open is not ours.
        let other = l("file", "error", "Cannot open file '/tmp/x.srt': nope\n");
        assert!(shader_failure(&other, sh).is_none());
        // The shader dump lines and unrelated noise stay quiet.
        let dump = l(
            "vo/gpu-next/libplacebo",
            "error",
            "[ 10] layout(std430) {\n",
        );
        assert!(shader_failure(&dump, sh).is_none());
        let warn = l("vo/gpu-next", "warn", "Failed executing hook, disabling\n");
        assert!(shader_failure(&warn, sh).is_none());
        assert!(shader_failure(r#"{"event":"idle"}"#, sh).is_none());
        assert!(shader_failure("not json", sh).is_none());
    }

    #[test]
    fn vo_passes_health_needs_our_pass() {
        let run = serde_json::json!({
            "fresh": [{"desc":"debanding"},{"desc":"glass blur horizontal"},{"desc":"glass box"}],
            "redraw": [{"desc":"overlay"}]
        });
        assert_eq!(shader_pass_health(&run, true), PassHealth::Running);
        let missing = serde_json::json!({
            "fresh": [{"desc":"debanding"}],
            "redraw": [{"desc":"overlay, color decoding"}]
        });
        assert_eq!(shader_pass_health(&missing, true), PassHealth::Missing);
        // Audio only: the hook never runs, which is not a shader failure.
        assert_eq!(shader_pass_health(&missing, false), PassHealth::NoVideo);
        assert_eq!(
            shader_pass_health(&serde_json::Value::Null, false),
            PassHealth::NoVideo
        );
        // No frame rendered yet / property unavailable: no verdict.
        assert_eq!(
            shader_pass_health(&serde_json::json!({"fresh":[],"redraw":[]}), true),
            PassHealth::Unknown
        );
        assert_eq!(
            shader_pass_health(&serde_json::Value::Null, true),
            PassHealth::Unknown
        );
    }

    #[test]
    fn passes_reply_is_recognised() {
        let l = r#"{"data":{"fresh":[],"redraw":[]},"request_id":9,"error":"success"}"#;
        assert!(parse_passes_reply(l).is_some());
        assert!(parse_passes_reply(r#"{"data":null,"request_id":9,"error":"success"}"#).is_some());
        assert!(parse_passes_reply(r#"{"data":1,"request_id":0,"error":"success"}"#).is_none());
        assert!(parse_passes_reply(r#"{"event":"idle"}"#).is_none());
    }

    #[test]
    fn fallback_only_for_the_glass_box() {
        assert!(fallback_commands(&classic()).is_empty());
        let none = SubtitleStyle {
            box_kind: BoxKind::None,
            blur: 8,
            ..classic()
        };
        assert!(fallback_commands(&none).is_empty());
        assert!(!fallback_commands(&Preset::Apple.base()).is_empty());
    }

    #[test]
    fn fallback_replies_are_told_from_other_replies_and_events() {
        assert!(is_fallback_reply(r#"{"request_id":100,"error":"success"}"#));
        assert!(is_fallback_reply(r#"{"request_id":103,"error":"nope"}"#));
        assert!(!is_fallback_reply(r#"{"request_id":0,"error":"success"}"#));
        assert!(!is_fallback_reply(r#"{"event":"log-message","text":"x"}"#));
        assert!(!is_fallback_reply(r#"{"request_id":9,"error":"success"}"#));
    }

    #[test]
    fn fallback_commands_have_unique_ids_apart_from_param_commands() {
        let ids: Vec<u64> = fallback_commands(&Preset::Glass.base())
            .iter()
            .map(|l| {
                serde_json::from_str::<serde_json::Value>(l).unwrap()["request_id"]
                    .as_u64()
                    .unwrap()
            })
            .collect();
        assert_eq!(ids, vec![100, 101, 102, 103]);
    }

    #[test]
    fn failed_command_replies_are_detected() {
        assert!(is_failed_command_reply(
            r#"{"request_id":0,"error":"property unavailable"}"#
        ));
        assert!(!is_failed_command_reply(
            r#"{"request_id":0,"error":"success"}"#
        ));
        assert!(!is_failed_command_reply(r#"{"request_id":3,"error":"x"}"#));
        assert!(!is_failed_command_reply(r#"{"event":"idle"}"#));
    }

    #[test]
    fn shader_asset_declares_dynamic_params() {
        for p in [
            "active", "box_x0", "box_x1", "box_y0", "box_y1", "radius", "blur", "tint_r", "tint_g",
            "tint_b", "tint_a", "border_a",
        ] {
            assert!(GLASS_SHADER.contains(&format!("//!PARAM {p}\n")), "{p}");
        }
        assert!(GLASS_SHADER.contains("DYNAMIC"));
        // Every param we send exists in the shader.
        for (k, _) in shader_params("x", &Preset::Glass.base(), &est(), fr()) {
            assert!(GLASS_SHADER.contains(&format!("//!PARAM {k}\n")), "{k}");
        }
    }

    #[test]
    fn command_json_shape() {
        assert_eq!(
            command_json(&["sub-add", "/a b.srt", "select"], 7),
            "{\"command\":[\"sub-add\",\"/a b.srt\",\"select\"],\"request_id\":7}\n"
        );
    }

    #[test]
    fn parses_the_seek_event() {
        assert!(is_seek_event(r#"{"event":"seek"}"#));
        assert!(!is_seek_event(r#"{"event":"playback-restart"}"#));
        assert!(!is_seek_event("garbage"));
    }

    #[test]
    fn detector_sees_a_jump_without_event_but_not_normal_play() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut d = SeekDetector::default();
        assert_eq!(d.on_time_pos(1_000, at(0)), None);
        // Normal ticks, a short stall and a 2x-speed tick are not seeks.
        assert_eq!(d.on_time_pos(1_040, at(40)), None);
        assert_eq!(d.on_time_pos(2_000, at(1_000)), None);
        assert_eq!(d.on_time_pos(4_400, at(2_200)), None);
        // A 10 s pause then resume at the same position: not a seek.
        assert_eq!(d.on_time_pos(4_450, at(12_200)), None);
        // Jumps both ways.
        assert_eq!(d.on_time_pos(120_000, at(12_240)), Some(120_000));
        assert_eq!(d.on_time_pos(30_000, at(12_280)), Some(30_000));
        assert_eq!(d.on_time_pos(30_040, at(12_320)), None);
    }

    #[test]
    fn detector_uses_the_seek_event_for_small_seeks_once() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut d = SeekDetector::default();
        assert_eq!(d.on_time_pos(10_000, at(0)), None);
        d.on_seek_event(at(100));
        // The old position still reported right after the event: waits.
        assert_eq!(d.on_time_pos(10_050, at(110)), None);
        assert_eq!(d.on_time_pos(14_000, at(150)), Some(14_000));
        assert_eq!(d.on_time_pos(14_040, at(190)), None, "one signal per seek");
        // A stale event does not turn later movement into a seek.
        d.on_seek_event(at(200));
        assert_eq!(d.on_time_pos(16_000, at(5_000)), None);
    }

    fn mouse(x: i64, y: i64, hover: bool) -> serde_json::Value {
        serde_json::json!({"x": x, "y": y, "hover": hover})
    }

    /// The default control bar height in real px.
    const CTRL: f32 = crate::config::DEFAULT_CONTROLS_PX as f32;

    /// Glass preset, default control bar.
    fn glass() -> SubtitleStyle {
        SubtitleStyle::default()
    }

    /// Window of height `h` whose video leaves `bar` px black above and below.
    fn dims(h: f32, bar: f32) -> Option<Dims> {
        Some(Dims {
            win_h: h,
            mt: bar,
            mb: bar,
        })
    }

    /// Real px between the window's bottom edge and the bottom of the block.
    fn block_bottom(p: &Placed, d: Dims) -> f32 {
        let k = d.win_h / 720.0;
        let (_, pad) = block_px(&p.style, k, 1);
        p.mpv_margin as f32 * k - pad
    }

    #[test]
    fn letterboxed_window_puts_subtitle_in_the_bar_and_hover_changes_nothing() {
        // 1000 px window, 290 px bars: a two-line block and the controls fit.
        let d = dims(1000.0, 290.0);
        let rest = place(&glass(), d, false);
        let hover = place(&glass(), d, true);
        assert!(rest.in_bar);
        assert_eq!(rest, hover);
        let dd = d.unwrap();
        let k = dd.win_h / 720.0;
        let (block2, _) = block_px(&glass(), k, 2);
        let bottom = block_bottom(&rest, dd);
        assert!(
            (CTRL..=CTRL + CLEAR_GAP_PX + 2.0).contains(&bottom),
            "{bottom}"
        );
        assert!(bottom + block2 <= dd.mb, "block inside the bar");
    }

    #[test]
    fn user_window_whose_bar_is_too_small_for_two_lines_never_lifts() {
        // 1679x1390 with 223 px bars: no room in the bar for two lines plus
        // the controls, but the in-picture subtitle already clears them.
        let d = dims(1390.0, 223.0);
        let p = place(&glass(), d, true);
        assert!(!p.in_bar);
        assert_eq!(p, place(&glass(), d, false));
        assert_eq!(p.style.margin, 24);
        // Measured from the window edge: the bar plus the margin.
        assert_eq!(
            p.mpv_margin,
            24 + (223.0_f32 / (1390.0 / 720.0)).round() as u32
        );
    }

    #[test]
    fn full_frame_lifts_by_exactly_the_overlap() {
        let d = dims(720.0, 0.0);
        let rest = place(&glass(), d, false);
        assert_eq!((rest.style.margin, rest.mpv_margin), (24, 24));
        let up = place(&glass(), d, true);
        let dd = d.unwrap();
        // The block's bottom ends up just above the control zone (gap, plus
        // at most one px of integer rounding), not at a fixed height.
        let bottom = block_bottom(&up, dd);
        assert!(bottom >= CTRL + CLEAR_GAP_PX - 0.01, "{bottom}");
        assert!(bottom <= CTRL + CLEAR_GAP_PX + 1.0, "{bottom}");
        assert!(up.style.margin > 24 && up.style.margin < 100 + 24);
    }

    #[test]
    fn tiny_bar_falls_back_to_the_picture_and_lifts_only_the_remaining_overlap() {
        let d = dims(720.0, 40.0);
        let rest = place(&glass(), d, false);
        assert!(!rest.in_bar);
        assert_eq!(rest.mpv_margin, 24 + 40);
        let up = place(&glass(), d, true);
        let full = place(&glass(), dims(720.0, 0.0), true);
        // The bar already covers part of the overlap: lift is smaller.
        assert!(up.style.margin > 24 && up.style.margin < full.style.margin);
        let bottom = block_bottom(&up, d.unwrap());
        assert!((CTRL + CLEAR_GAP_PX - 0.01..=CTRL + CLEAR_GAP_PX + 1.0).contains(&bottom));
    }

    #[test]
    fn resizing_recomputes_the_placement() {
        let tall = place(&glass(), dims(1000.0, 290.0), false);
        assert!(tall.in_bar);
        // Fullscreen with matching aspect: no bars, back into the picture.
        let full = place(&glass(), dims(1000.0, 0.0), true);
        assert!(!full.in_bar && full.style.margin > 24);
        // Bar too short for the controls plus a block.
        assert!(!place(&glass(), dims(1000.0, 150.0), true).in_bar);
        // Unknown size: the configured style, untouched.
        assert_eq!(place(&glass(), None, true), Placed::plain(glass()));
    }

    #[test]
    fn raise_lower_move_relative_to_the_chosen_placement() {
        let d = dims(1000.0, 290.0);
        let base = place(&glass(), d, false);
        let mut s = glass();
        s.margin = 32;
        let up = place(&s, d, false);
        assert!(up.in_bar && up.mpv_margin > base.mpv_margin);
        s.margin = 0;
        // Never down into the control zone.
        assert_eq!(place(&s, d, false).mpv_margin, base.mpv_margin);
        // In the picture the margin is simply the style's.
        let mut s = glass();
        s.margin = 40;
        assert_eq!(place(&s, dims(720.0, 0.0), false).mpv_margin, 40);
    }

    #[test]
    fn controls_px_config_moves_the_lift() {
        let mut s = glass();
        s.controls_px = 40;
        let small = place(&s, dims(720.0, 0.0), true);
        let big = place(&glass(), dims(720.0, 0.0), true);
        assert!(small.style.margin < big.style.margin);
        s.controls_px = 0;
        // No controls at all: nothing to lift for.
        assert_eq!(place(&s, dims(720.0, 0.0), true).style.margin, 24);
    }

    #[test]
    fn lifted_margin_moves_glass_box_and_blur_band_up() {
        let s = glass();
        let frame = Frame::filling(1280.0, 720.0);
        let up_style = place(&s, dims(720.0, 0.0), true).style;
        let low = glass_rect("hi", &s, &Measure::estimate(), frame);
        let up = glass_rect("hi", &up_style, &Measure::estimate(), frame);
        assert!(up.y1 < low.y1 && up.y0 < low.y0);
        let (t0, b0) = band_fractions(2, &s, frame);
        let (t1, b1) = band_fractions(2, &up_style, frame);
        assert!(t1 < t0 && b1 < b0);
    }

    #[test]
    fn dims_come_from_osd_dimensions() {
        let v = serde_json::json!({"w":1679,"h":1390,"mt":223,"mb":224,"ml":0,"mr":0});
        let d = Dims::from_osd_dimensions(&v).unwrap();
        assert_eq!((d.win_h, d.mt, d.mb), (1390.0, 223.0, 224.0));
        assert!(Dims::from_osd_dimensions(&serde_json::json!({"w":0,"h":0})).is_none());
    }

    #[test]
    fn osc_tracker_lifts_on_motion_holds_then_releases() {
        let t0 = tokio::time::Instant::now();
        let mut t = OscTracker::default();
        t.on_window(720.0, 90);
        assert!(!t.lifted(t0));
        t.on_mouse(&mouse(10, 10, true), t0);
        assert!(t.lifted(t0));
        let end = t.release_at(t0).unwrap();
        assert!(t.lifted(end - Duration::from_millis(1)));
        assert!(!t.lifted(end));
        // Same position again is not motion: no new hold.
        t.on_mouse(&mouse(10, 10, true), end);
        assert!(!t.lifted(end));
        t.on_mouse(&mouse(11, 10, true), end);
        assert!(t.lifted(end));
    }

    #[test]
    fn osc_tracker_stays_up_in_bottom_zone_and_drops_when_mouse_leaves() {
        let t0 = tokio::time::Instant::now();
        let later = t0 + Duration::from_secs(60);
        let mut t = OscTracker::default();
        t.on_window(720.0, 90);
        t.on_mouse(&mouse(10, 700, true), t0);
        assert!(t.lifted(later));
        assert_eq!(t.release_at(later), None);
        t.on_mouse(&mouse(10, 700, false), later);
        assert!(!t.lifted(later));
    }

    #[test]
    fn keys_map_to_adjustments_and_osd_text() {
        let mut s = classic();
        s.margin = 24;
        s.font_size = 30.0;
        let (up, osd) = adjust_style(&s, StyleKey::Raise);
        assert_eq!(up.margin, 28);
        assert_eq!(osd, crate::messages::osd_sub_height(28));
        assert_eq!(adjust_style(&s, StyleKey::Lower).0.margin, 20);
        let (big, osd) = adjust_style(&s, StyleKey::Bigger);
        assert_eq!(big.font_size, 32.0);
        assert_eq!(osd, crate::messages::osd_sub_size(32.0));
        assert_eq!(adjust_style(&s, StyleKey::Smaller).0.font_size, 28.0);
        // Bounds hold, and on a top subtitle "raise" moves toward the edge.
        s.margin = 2;
        assert_eq!(adjust_style(&s, StyleKey::Lower).0.margin, 0);
        s.margin = crate::subtitle_overrides::MARGIN_MAX;
        assert_eq!(
            adjust_style(&s, StyleKey::Raise).0.margin,
            crate::subtitle_overrides::MARGIN_MAX
        );
        s.position = Position::Top;
        s.margin = 24;
        assert_eq!(adjust_style(&s, StyleKey::Raise).0.margin, 20);
    }

    #[test]
    fn raising_a_config_margin_above_the_clamp_never_jumps_down() {
        let mut s = classic();
        s.margin = 400;
        assert_eq!(adjust_style(&s, StyleKey::Raise).0.margin, 400);
    }

    #[test]
    fn client_messages_parse_to_keys_and_keybinds_cover_all() {
        let ev = |m: &str| format!("{{\"event\":\"client-message\",\"args\":[\"{m}\"]}}");
        assert_eq!(
            parse_style_key(&ev("chevren-sub-raise")),
            Some(StyleKey::Raise)
        );
        assert_eq!(
            parse_style_key(&ev("chevren-sub-smaller")),
            Some(StyleKey::Smaller)
        );
        assert_eq!(parse_style_key(&ev("other")), None);
        assert_eq!(parse_style_key("{\"event\":\"idle\"}"), None);
        let binds = keybind_commands();
        assert_eq!(binds.len(), 4);
        assert!(
            binds[0].contains("\"keybind\"")
                && binds[0].contains("script-message chevren-sub-raise")
        );
    }

    #[test]
    fn gui_messages_parse_and_sub_set_clamps() {
        let line = r#"{"event":"client-message","args":["chevren-sub-set","40","30.5"]}"#;
        assert_eq!(
            parse_gui_message(line),
            Some(GuiMessage::SubSet {
                margin: 40,
                font_size: 30.5
            })
        );
        let on = r#"{"event":"client-message","args":["chevren-controls","1"]}"#;
        assert_eq!(parse_gui_message(on), Some(GuiMessage::Controls(true)));
        let off = r#"{"event":"client-message","args":["chevren-controls","0"]}"#;
        assert_eq!(parse_gui_message(off), Some(GuiMessage::Controls(false)));
        let lift = r#"{"event":"client-message","args":["chevren-lift","240"]}"#;
        assert_eq!(parse_gui_message(lift), Some(GuiMessage::Lift(240)));
        for bad in [
            r#"{"event":"client-message","args":["chevren-sub-set","x","30"]}"#,
            r#"{"event":"client-message","args":["chevren-sub-set","4"]}"#,
            r#"{"event":"client-message","args":["chevren-sub-bigger"]}"#,
            r#"{"event":"idle"}"#,
        ] {
            assert_eq!(parse_gui_message(bad), None, "{bad}");
        }
        let mut s = classic();
        let o = apply_sub_set(&mut s, 9999, 1.0);
        assert_eq!((s.margin, s.font_size), (300, 12.0));
        assert_eq!((o.margin, o.font_size), (Some(300), Some(12.0)));
    }

    #[test]
    fn overrides_after_keeps_the_other_field() {
        use crate::subtitle_overrides::SubtitleOverrides;
        let mut s = classic();
        s.margin = 40;
        s.font_size = 36.0;
        let prev = SubtitleOverrides {
            margin: None,
            font_size: Some(30.0),
            ..Default::default()
        };
        let o = overrides_after(prev, &s, StyleKey::Raise);
        assert_eq!((o.margin, o.font_size), (Some(40), Some(30.0)));
    }

    #[test]
    fn style_commands_set_height_and_size_then_osd() {
        let mut s = classic();
        s.margin = 55;
        let mut p = Placed::plain(s);
        p.mpv_margin = 55;
        let c = style_commands(&p, Some("x"));
        assert!(c[0].contains("sub-margin-y") && c[0].contains("\"55\""));
        assert!(c[1].contains("sub-font-size"));
        assert!(c[2].contains("show-text"));
        assert_eq!(style_commands(&p, None).len(), 2);
    }
}
