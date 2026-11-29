//! mpv control over its JSON IPC socket.

use std::path::Path;
use std::time::Duration;

use super::measure::Measure;
use super::{PlayerError, SubPlayer};
use crate::config::{BoxKind, Edge, Position, SubtitleStyle, mpv_color, parse_rgb};

/// One IPC command line: `{"command":[...],"request_id":n}\n`.
pub fn command_json(args: &[&str], request_id: u64) -> String {
    let v = serde_json::json!({ "command": args, "request_id": request_id });
    format!("{v}\n")
}

pub struct MpvIpc {
    #[cfg(unix)]
    stream: tokio::io::BufReader<tokio::net::UnixStream>,
    #[cfg_attr(not(unix), allow(dead_code))]
    next_id: u64,
    #[cfg_attr(not(unix), allow(dead_code))]
    timeout: Duration,
}

/// Longest wait for mpv to answer one command.
#[cfg(unix)]
const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);
/// `sub-add` is retried while mpv is still loading the media.
const ADD_SUB_RETRY_EVERY: Duration = Duration::from_millis(250);
const ADD_SUB_RETRY_TOTAL: Duration = Duration::from_secs(30);
/// `sub-reload` fails the same way until mpv has finished loading.
const RELOAD_RETRY_TOTAL: Duration = Duration::from_secs(10);

#[cfg(unix)]
fn io_err(e: std::io::Error) -> PlayerError {
    use std::io::ErrorKind::*;
    match e.kind() {
        BrokenPipe | ConnectionReset | ConnectionAborted | UnexpectedEof => PlayerError::Closed,
        _ => PlayerError::Io(e.to_string()),
    }
}

impl MpvIpc {
    #[cfg(unix)]
    pub async fn connect(socket: &Path) -> Result<MpvIpc, PlayerError> {
        let s = tokio::net::UnixStream::connect(socket)
            .await
            .map_err(|e| PlayerError::Io(e.to_string()))?;
        Ok(MpvIpc {
            stream: tokio::io::BufReader::new(s),
            next_id: 1,
            timeout: COMMAND_TIMEOUT,
        })
    }

    #[cfg(not(unix))]
    pub async fn connect(_socket: &Path) -> Result<MpvIpc, PlayerError> {
        Err(PlayerError::Unsupported)
    }

    /// Overrides the per-command reply timeout.
    pub fn with_timeout(mut self, timeout: Duration) -> MpvIpc {
        self.timeout = timeout;
        self
    }

    /// Sends a command and waits for the matching reply, at most `timeout`.
    #[cfg(unix)]
    pub async fn command(&mut self, args: &[&str]) -> Result<(), PlayerError> {
        let r = match tokio::time::timeout(self.timeout, self.command_inner(args)).await {
            Ok(r) => r,
            Err(_) => Err(PlayerError::Io("timeout".into())),
        };
        if let Err(e) = &r {
            // Only the command name, never its arguments.
            debug_warn(&format!(
                "mpv command `{}` failed: {e}",
                args.first().copied().unwrap_or("?")
            ));
        }
        r
    }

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

    #[cfg(unix)]
    async fn command_inner(&mut self, args: &[&str]) -> Result<(), PlayerError> {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        let id = self.next_id;
        self.next_id += 1;
        let line = command_json(args, id);
        self.stream
            .get_mut()
            .write_all(line.as_bytes())
            .await
            .map_err(io_err)?;
        let mut buf = String::new();
        loop {
            buf.clear();
            if self.stream.read_line(&mut buf).await.map_err(io_err)? == 0 {
                return Err(PlayerError::Closed);
            }
            let Ok(v) = serde_json::from_str::<serde_json::Value>(buf.trim()) else {
                continue;
            };
            // Event lines carry no request_id; skip them.
            if v["request_id"].as_u64() != Some(id) {
                continue;
            }
            return match v["error"].as_str() {
                Some("success") => Ok(()),
                Some(other) => Err(PlayerError::Io(other.to_string())),
                None => Err(PlayerError::Io("malformed reply".into())),
            };
        }
    }

    #[cfg(not(unix))]
    pub async fn command(&mut self, _args: &[&str]) -> Result<(), PlayerError> {
        Err(PlayerError::Unsupported)
    }
}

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
    let mut args = vec![
        format!("--input-ipc-server={}", socket.display()),
        "--force-window=yes".to_string(),
        // Keep subtitles inside the video frame (the box relies on it).
        "--sub-use-margins=no".to_string(),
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
    let native =
        style.box_kind == BoxKind::Native || (style.box_kind == BoxKind::Glass && shader.is_none());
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
    // In native box mode mpv uses the outline size as box padding: leave it
    // alone unless an outline was asked for.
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
    if let (true, Some(shader)) = (style.needs_shader(), shader) {
        args.push("--vo=gpu-next".into());
        args.push(format!("--glsl-shaders={}", shader.display()));
        args.push("--glsl-shader-opts=active=0".into());
    }
    if start_secs > 0 {
        args.push(format!("--start={start_secs}"));
    }
    args.push(media.to_string());
    args
}

/// The glass shader, embedded in the binary.
const GLASS_SHADER: &str = include_str!("../../assets/subglass.glsl");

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

fn append_cmd(kv: String) -> String {
    command_json(&["change-list", "glsl-shader-opts", "append", &kv], 0)
}

/// IPC command lines that show the box for `text`, or switch it off for
/// empty text.
pub fn box_commands(
    text: &str,
    style: &SubtitleStyle,
    measure: &Measure,
    frame: Frame,
) -> Vec<String> {
    if text.trim().is_empty() {
        return vec![append_cmd("active=0".into())];
    }
    shader_params(text, style, measure, frame)
        .into_iter()
        .map(|(k, v)| append_cmd(format!("{k}={v}")))
        .collect()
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

/// Publishes mpv's `time-pos` (ms) to `tx` over its own IPC connection until
/// mpv closes the socket or every receiver is gone. Never fatal: a failed
/// connection just leaves the playhead where it was. Returns `true` when the
/// connection was made (so its end means mpv went away), `false` otherwise.
#[cfg(unix)]
pub async fn run_time_pos_observer(
    socket: std::path::PathBuf,
    tx: tokio::sync::watch::Sender<u64>,
    seek_tx: tokio::sync::watch::Sender<crate::schedule::SeekSignal>,
) -> bool {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    let Ok(stream) = tokio::net::UnixStream::connect(&socket).await else {
        debug_warn("playhead observer connection failed");
        return false;
    };
    let (rd, mut wr) = stream.into_split();
    let cmd = "{\"command\":[\"observe_property\",4,\"time-pos\"]}\n";
    if wr.write_all(cmd.as_bytes()).await.is_err() {
        debug_warn("playhead observer write failed");
        return false;
    }
    let mut rd = tokio::io::BufReader::new(rd);
    let mut line = String::new();
    let mut detector = SeekDetector::default();
    let mut seeks = 0u64;
    loop {
        line.clear();
        match rd.read_line(&mut line).await {
            Ok(0) | Err(_) => return true,
            Ok(_) => {
                let now = std::time::Instant::now();
                if is_seek_event(&line) {
                    detector.on_seek_event(now);
                }
                let Some(ms) = parse_time_pos_event(&line) else {
                    continue;
                };
                // The seek goes out first so a consumer woken by the new
                // position already knows about it.
                if let Some(to_ms) = detector.on_time_pos(ms, now) {
                    seeks += 1;
                    debug_warn("seek detected");
                    seek_tx.send_replace(crate::schedule::SeekSignal { n: seeks, to_ms });
                }
                if tx.send(ms).is_err() {
                    return true;
                }
            }
        }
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

#[cfg(unix)]
fn passes_query() -> String {
    let v =
        serde_json::json!({"command":["get_property","vo-passes"],"request_id":PASSES_REQUEST_ID});
    format!("{v}\n")
}

/// The vo-passes backstop (a log line can be missed): first look this long
/// after the box is first shown, then every `PASSES_RECHECK` while mpv has
/// not rendered anything, at most `PASSES_TRIES` times.
#[cfg(unix)]
const PASSES_FIRST_CHECK: Duration = Duration::from_millis(1500);
#[cfg(unix)]
const PASSES_RECHECK: Duration = Duration::from_millis(1500);
#[cfg(unix)]
const PASSES_TRIES: u32 = 4;

/// The box is switched off only after the subtitle text has stayed empty
/// this long, so a cue-to-cue switch does not flash it.
#[cfg(unix)]
const BLUR_OFF_DELAY: Duration = Duration::from_millis(250);

/// What the box observer does with a `sub-text` change.
#[derive(Debug, PartialEq, Eq)]
pub enum BlurAction {
    /// Show the box for this text (and cancel any pending switch-off).
    Apply,
    /// Text went empty while the box is on: switch off after the delay,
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

fn debug_warn(msg: &str) {
    if std::env::var_os("CHEVREN_DEBUG").is_some() {
        eprintln!("chevren: {msg}");
    }
}

/// Properties the observer watches (mpv observer ids 1-4).
#[cfg(unix)]
const OBSERVE: [&str; 4] = ["sub-text", "osd-dimensions", "current-vo", "video-params"];

/// Watches `sub-text` and the video size over a second IPC connection and
/// drives the glass shader's DYNAMIC parameters. Failure is reported once
/// and never fatal; when the shader cannot be used the box falls back to
/// mpv's own square one.
#[cfg(unix)]
async fn run_blur_observer(
    socket: std::path::PathBuf,
    style: SubtitleStyle,
    shader: std::path::PathBuf,
) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    let font_query = style.font_query();
    let measure = tokio::task::spawn_blocking(move || Measure::load(&font_query))
        .await
        .unwrap_or_else(|_| Measure::estimate());
    let stream = match tokio::net::UnixStream::connect(&socket).await {
        Ok(s) => s,
        Err(e) => {
            debug_warn(&format!(
                "glass box disabled, observer connection failed: {e}"
            ));
            return;
        }
    };
    let (rd, mut wr) = stream.into_split();
    let shader_str = shader.to_string_lossy().into_owned();
    let mut observe: String = OBSERVE
        .iter()
        .enumerate()
        .map(|(i, name)| {
            format!(
                "{{\"command\":[\"observe_property\",{},\"{name}\"]}}\n",
                i + 1
            )
        })
        .collect();
    // Shader errors are the only way to learn that the box cannot be drawn.
    observe.push_str("{\"command\":[\"request_log_messages\",\"error\"]}\n");
    if let Err(e) = wr.write_all(observe.as_bytes()).await {
        debug_warn(&format!("glass box disabled, observer write failed: {e}"));
        return;
    }
    // Lines come through a channel so the debounce timer can race them
    // (`read_line` itself is not cancellation safe).
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    // Aborting the observer drops this guard, which stops the reader too.
    let _reader = AbortOnDrop(tokio::spawn(async move {
        let mut rd = tokio::io::BufReader::new(rd);
        loop {
            let mut line = String::new();
            match rd.read_line(&mut line).await {
                Ok(0) | Err(_) => return,
                Ok(_) => {
                    if tx.send(line).is_err() {
                        return;
                    }
                }
            }
        }
    }));
    let mut active = false;
    let mut text = String::new();
    let mut osd: Option<Frame> = None;
    let mut off_at: Option<tokio::time::Instant> = None;
    let mut passes_at: Option<tokio::time::Instant> = None;
    let mut passes_tries = 0u32;
    let mut passes_armed = false;
    let mut has_video = false;
    // Until the real size is known, assume a 16:9 frame.
    let frame = |osd: Option<Frame>| osd.unwrap_or(Frame::filling(1920.0, 1080.0));
    loop {
        let line = tokio::select! {
            l = rx.recv() => match l {
                Some(l) => l,
                None => break,
            },
            () = async {
                match off_at {
                    Some(t) => tokio::time::sleep_until(t).await,
                    None => std::future::pending().await,
                }
            } => {
                off_at = None;
                active = false;
                let cmds = box_commands("", &style, &measure, frame(osd)).concat();
                if wr.write_all(cmds.as_bytes()).await.is_err() {
                    break;
                }
                continue;
            }
            () = async {
                match passes_at {
                    Some(t) => tokio::time::sleep_until(t).await,
                    None => std::future::pending().await,
                }
            } => {
                passes_at = None;
                passes_tries += 1;
                if wr.write_all(passes_query().as_bytes()).await.is_err() {
                    break;
                }
                continue;
            }
        };
        let mut failure: Option<String> = None;
        if is_failed_command_reply(&line) {
            failure = Some("mpv rejected a shader parameter".into());
        }
        if failure.is_none() {
            failure = shader_failure(&line, &shader_str);
        }
        if let Some(data) = parse_passes_reply(&line) {
            match shader_pass_health(&data, has_video) {
                PassHealth::Missing => {
                    failure = Some("the shader's render pass is not running".into());
                }
                PassHealth::Unknown if passes_tries < PASSES_TRIES => {
                    passes_at = Some(tokio::time::Instant::now() + PASSES_RECHECK);
                }
                PassHealth::Running | PassHealth::Unknown | PassHealth::NoVideo => {}
            }
        }
        let mut resend = false;
        if let Some((name, data)) = parse_property_change(&line) {
            match name.as_str() {
                "sub-text" => {
                    text = data.as_str().unwrap_or("").to_string();
                    match blur_action(&text, active) {
                        BlurAction::Apply => {
                            if !passes_armed {
                                passes_armed = true;
                                passes_at = Some(tokio::time::Instant::now() + PASSES_FIRST_CHECK);
                            }
                            off_at = None;
                            active = true;
                            resend = true;
                        }
                        BlurAction::ArmOff => {
                            if off_at.is_none() {
                                off_at = Some(tokio::time::Instant::now() + BLUR_OFF_DELAY);
                            }
                        }
                        BlurAction::Ignore => {}
                    }
                }
                "osd-dimensions" => {
                    let new = Frame::from_osd_dimensions(&data);
                    resend = new != osd && active && !text.trim().is_empty();
                    osd = new;
                }
                "video-params" => {
                    has_video = data.is_object();
                }
                "current-vo" => {
                    if let Some(vo) = data.as_str().filter(|v| !v.is_empty() && *v != "gpu-next") {
                        debug_warn(&format!("video output is {vo}, not gpu-next"));
                        failure = Some(format!("video output is {vo}, not gpu-next"));
                    }
                }
                _ => {}
            }
        }
        if let Some(why) = failure {
            // Shown always, once: the loop ends here.
            eprintln!("{}", crate::messages::warn_glass_fallback(&why));
            let cmds = fallback_commands(&style);
            if wr.write_all(cmds.concat().as_bytes()).await.is_ok() {
                // Dropping the connection early makes mpv discard commands
                // it has not run yet: wait for every reply.
                let mut left = cmds.len();
                let wait = tokio::time::timeout(Duration::from_secs(2), async {
                    while left > 0 {
                        match rx.recv().await {
                            Some(l) if is_fallback_reply(&l) => left -= 1,
                            Some(_) => {}
                            None => break,
                        }
                    }
                });
                let _ = wait.await;
            }
            break;
        }
        if resend {
            let batch = box_commands(&text, &style, &measure, frame(osd)).concat();
            if wr.write_all(batch.as_bytes()).await.is_err() {
                break;
            }
        }
    }
}

/// Aborts its task when dropped.
#[cfg(unix)]
struct AbortOnDrop(tokio::task::JoinHandle<()>);

#[cfg(unix)]
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(unix)]
fn spawn_observer(
    socket: &Path,
    style: &SubtitleStyle,
    shader: &Path,
) -> Option<tokio::task::JoinHandle<()>> {
    Some(tokio::spawn(run_blur_observer(
        socket.to_path_buf(),
        style.clone(),
        shader.to_path_buf(),
    )))
}

#[cfg(not(unix))]
fn spawn_observer(
    _socket: &Path,
    _style: &SubtitleStyle,
    _shader: &Path,
) -> Option<tokio::task::JoinHandle<()>> {
    None
}

pub struct Mpv {
    child: tokio::process::Child,
    ipc: MpvIpc,
    observer: Option<tokio::task::JoinHandle<()>>,
    shader_file: Option<std::path::PathBuf>,
}

impl Drop for Mpv {
    fn drop(&mut self) {
        if let Some(h) = self.observer.take() {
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
        let args = mpv_args_at(media, socket, style, shader_file.as_deref(), start_secs);
        let mut child = tokio::process::Command::new("mpv")
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| {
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
                    let observer = shader_file
                        .as_ref()
                        .and_then(|f| spawn_observer(socket, style, f));
                    return Ok(Mpv {
                        child,
                        ipc,
                        observer,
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
        let _ = self.child.wait().await;
        if let Some(h) = self.observer.take() {
            h.abort();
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
                "--sub-use-margins=no",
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
    fn box_commands_use_change_list_append_for_every_param() {
        let s = Preset::Glass.base();
        let on = box_commands("a\nb", &s, &est(), fr());
        assert_eq!(on.len(), 12);
        for c in &on {
            assert!(c.contains("\"change-list\",\"glsl-shader-opts\",\"append\",\""));
        }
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

    #[cfg(unix)]
    mod unix {
        use super::super::*;
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::UnixListener;

        #[tokio::test]
        async fn ipc_sends_commands_and_reads_success() {
            let dir = tempfile::tempdir().unwrap();
            let sock = dir.path().join("m.sock");
            let listener = UnixListener::bind(&sock).unwrap();
            let server = tokio::spawn(async move {
                let (s, _) = listener.accept().await.unwrap();
                let mut r = BufReader::new(s);
                let mut got = Vec::new();
                for _ in 0..2 {
                    let mut l = String::new();
                    r.read_line(&mut l).await.unwrap();
                    let v: serde_json::Value = serde_json::from_str(&l).unwrap();
                    let id = v["request_id"].as_u64().unwrap();
                    got.push(l);
                    // An event line first: the client must skip it.
                    let reply = format!(
                        "{{\"event\":\"idle\"}}\n{{\"request_id\":{id},\"error\":\"success\"}}\n"
                    );
                    r.get_mut().write_all(reply.as_bytes()).await.unwrap();
                }
                got
            });
            let mut ipc = MpvIpc::connect(&sock).await.unwrap();
            ipc.command(&["sub-add", "/x.srt", "select"]).await.unwrap();
            ipc.command(&["sub-reload"]).await.unwrap();
            let got = server.await.unwrap();
            assert_eq!(
                got[0],
                "{\"command\":[\"sub-add\",\"/x.srt\",\"select\"],\"request_id\":1}\n"
            );
            assert_eq!(got[1], "{\"command\":[\"sub-reload\"],\"request_id\":2}\n");
        }

        #[tokio::test]
        async fn blur_observer_drives_shader_params() {
            let dir = tempfile::tempdir().unwrap();
            let sock = dir.path().join("m.sock");
            let listener = UnixListener::bind(&sock).unwrap();
            let server = tokio::spawn(async move {
                let (s, _) = listener.accept().await.unwrap();
                let mut r = BufReader::new(s);
                for (i, name) in ["sub-text", "osd-dimensions", "current-vo", "video-params"]
                    .iter()
                    .enumerate()
                {
                    let mut l = String::new();
                    r.read_line(&mut l).await.unwrap();
                    assert!(
                        l.contains("observe_property") && l.contains(name),
                        "{i} {l}"
                    );
                }
                let mut l = String::new();
                r.read_line(&mut l).await.unwrap();
                assert!(
                    l.contains("request_log_messages") && l.contains("error"),
                    "{l}"
                );
                let ev = "{\"event\":\"property-change\",\"id\":1,\"name\":\"sub-text\",\"data\":\"hi\"}\n\
                          {\"event\":\"property-change\",\"id\":1,\"name\":\"sub-text\",\"data\":\"\"}\n";
                r.get_mut().write_all(ev.as_bytes()).await.unwrap();
                let mut got = Vec::new();
                for _ in 0..13 {
                    let mut l = String::new();
                    r.read_line(&mut l).await.unwrap();
                    got.push(l);
                }
                got
            });
            let task = tokio::spawn(run_blur_observer(
                sock,
                SubtitleStyle::default(),
                "/s.glsl".into(),
            ));
            let got = server.await.unwrap();
            assert!(got[0].contains("box_x0=") && got[3].contains("box_y1="));
            assert!(got[11].contains("active=1"));
            assert!(got[12].contains("active=0"));
            task.abort();
        }

        #[tokio::test]
        async fn blur_observer_does_not_switch_off_between_adjacent_cues() {
            let dir = tempfile::tempdir().unwrap();
            let sock = dir.path().join("m.sock");
            let listener = UnixListener::bind(&sock).unwrap();
            let server = tokio::spawn(async move {
                let (s, _) = listener.accept().await.unwrap();
                let mut r = BufReader::new(s);
                for _ in 0..5 {
                    let mut l = String::new();
                    r.read_line(&mut l).await.unwrap();
                }
                let ev = |t: &str| {
                    format!(
                        "{{\"event\":\"property-change\",\"id\":1,\"name\":\"sub-text\",\"data\":\"{t}\"}}\n"
                    )
                };
                // a, brief blank, b: no active=0 may be sent in between.
                for t in ["a", "", "b"] {
                    r.get_mut().write_all(ev(t).as_bytes()).await.unwrap();
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                // Then a real gap: exactly one active=0 follows the delay.
                r.get_mut().write_all(ev("").as_bytes()).await.unwrap();
                let mut got = Vec::new();
                for _ in 0..25 {
                    let mut l = String::new();
                    r.read_line(&mut l).await.unwrap();
                    got.push(l);
                }
                got
            });
            let task = tokio::spawn(run_blur_observer(
                sock,
                SubtitleStyle::default(),
                "/s.glsl".into(),
            ));
            let got = server.await.unwrap();
            let off: Vec<usize> = (0..got.len())
                .filter(|&i| got[i].contains("active=0"))
                .collect();
            assert_eq!(off, vec![24], "{got:?}");
            task.abort();
        }

        #[tokio::test]
        async fn observer_falls_back_to_native_box_without_gpu_next() {
            let dir = tempfile::tempdir().unwrap();
            let sock = dir.path().join("m.sock");
            let listener = UnixListener::bind(&sock).unwrap();
            let server = tokio::spawn(async move {
                let (s, _) = listener.accept().await.unwrap();
                let mut r = BufReader::new(s);
                for _ in 0..5 {
                    let mut l = String::new();
                    r.read_line(&mut l).await.unwrap();
                }
                let ev = "{\"event\":\"property-change\",\"id\":3,\"name\":\"current-vo\",\"data\":\"x11\"}\n";
                r.get_mut().write_all(ev.as_bytes()).await.unwrap();
                fallback_exchange(&mut r).await
            });
            let task = tokio::spawn(run_blur_observer(
                sock,
                SubtitleStyle::default(),
                "/s.glsl".into(),
            ));
            let got = server.await.unwrap();
            assert_fallback_commands(&got);
            let _ = task.await;
        }

        #[tokio::test]
        async fn observer_falls_back_when_the_shader_fails() {
            let dir = tempfile::tempdir().unwrap();
            let sock = dir.path().join("m.sock");
            let listener = UnixListener::bind(&sock).unwrap();
            let server = tokio::spawn(async move {
                let (s, _) = listener.accept().await.unwrap();
                let mut r = BufReader::new(s);
                for _ in 0..5 {
                    let mut l = String::new();
                    r.read_line(&mut l).await.unwrap();
                }
                let ev = "{\"event\":\"log-message\",\"prefix\":\"vo/gpu-next/libplacebo\",\"level\":\"error\",\"text\":\"Failed executing hook, disabling\\n\"}\n";
                r.get_mut().write_all(ev.as_bytes()).await.unwrap();
                fallback_exchange(&mut r).await
            });
            let style = crate::config::Preset::Glass.base();
            let task = tokio::spawn(run_blur_observer(sock, style, "/s.glsl".into()));
            let got = server.await.unwrap();
            assert_fallback_commands(&got);
            let _ = task.await;
        }

        #[tokio::test]
        async fn observer_falls_back_when_the_render_pass_is_missing() {
            let dir = tempfile::tempdir().unwrap();
            let sock = dir.path().join("m.sock");
            let listener = UnixListener::bind(&sock).unwrap();
            let server = tokio::spawn(async move {
                let (s, _) = listener.accept().await.unwrap();
                let mut r = BufReader::new(s);
                for _ in 0..5 {
                    let mut l = String::new();
                    r.read_line(&mut l).await.unwrap();
                }
                let v = "{\"event\":\"property-change\",\"id\":4,\"name\":\"video-params\",\"data\":{\"w\":1280,\"h\":720}}\n";
                r.get_mut().write_all(v.as_bytes()).await.unwrap();
                let t = "{\"event\":\"property-change\",\"id\":1,\"name\":\"sub-text\",\"data\":\"hi\"}\n";
                r.get_mut().write_all(t.as_bytes()).await.unwrap();
                // The 12 box parameters, then (after the first check) the query.
                for _ in 0..12 {
                    let mut l = String::new();
                    r.read_line(&mut l).await.unwrap();
                }
                let mut q = String::new();
                r.read_line(&mut q).await.unwrap();
                assert!(
                    q.contains("vo-passes") && q.contains("\"request_id\":9"),
                    "{q}"
                );
                let reply = "{\"request_id\":9,\"error\":\"success\",\"data\":{\"fresh\":[{\"desc\":\"other\"}],\"redraw\":[]}}\n";
                r.get_mut().write_all(reply.as_bytes()).await.unwrap();
                fallback_exchange(&mut r).await
            });
            let style = crate::config::Preset::Glass.base();
            let task = tokio::spawn(run_blur_observer(sock, style, "/s.glsl".into()));
            let got = server.await.unwrap();
            assert_fallback_commands(&got);
            let _ = task.await;
        }

        #[tokio::test]
        async fn audio_only_media_never_falls_back_on_a_missing_pass() {
            let dir = tempfile::tempdir().unwrap();
            let sock = dir.path().join("m.sock");
            let listener = UnixListener::bind(&sock).unwrap();
            let server = tokio::spawn(async move {
                let (s, _) = listener.accept().await.unwrap();
                let mut r = BufReader::new(s);
                for _ in 0..5 {
                    let mut l = String::new();
                    r.read_line(&mut l).await.unwrap();
                }
                // No video-params ever arrive (audio only); a subtitle shows.
                let t = "{\"event\":\"property-change\",\"id\":1,\"name\":\"sub-text\",\"data\":\"hi\"}\n";
                r.get_mut().write_all(t.as_bytes()).await.unwrap();
                for _ in 0..12 {
                    let mut l = String::new();
                    r.read_line(&mut l).await.unwrap();
                }
                let mut q = String::new();
                r.read_line(&mut q).await.unwrap();
                assert!(q.contains("vo-passes"), "{q}");
                // The player renders something, but not our pass.
                let reply = "{\"request_id\":9,\"error\":\"success\",\"data\":{\"fresh\":[{\"desc\":\"other\"}],\"redraw\":[]}}\n";
                r.get_mut().write_all(reply.as_bytes()).await.unwrap();
                // No fallback command may follow within the next checks.
                let mut l = String::new();
                let next = tokio::time::timeout(Duration::from_secs(2), r.read_line(&mut l)).await;
                assert!(
                    next.is_err() || !l.contains("sub-border-style"),
                    "fell back: {l}"
                );
            });
            let style = crate::config::Preset::Glass.base();
            let task = tokio::spawn(run_blur_observer(sock, style, "/s.glsl".into()));
            server.await.unwrap();
            task.abort();
        }

        /// Reads the 4 fallback commands, first sends stray id-0 replies and
        /// checks the client keeps waiting, then answers properly and checks
        /// the client closes.
        async fn fallback_exchange(r: &mut BufReader<tokio::net::UnixStream>) -> Vec<String> {
            let mut got = Vec::new();
            for _ in 0..4 {
                let mut l = String::new();
                r.read_line(&mut l).await.unwrap();
                got.push(l);
            }
            let stray = "{\"request_id\":0,\"error\":\"success\"}\n".repeat(4);
            r.get_mut().write_all(stray.as_bytes()).await.unwrap();
            let mut l = String::new();
            let early = tokio::time::timeout(Duration::from_millis(300), r.read_line(&mut l)).await;
            assert!(early.is_err(), "client closed on stray id-0 replies: {l:?}");
            for i in 0..4 {
                let reply = format!("{{\"request_id\":{},\"error\":\"success\"}}\n", 100 + i);
                r.get_mut().write_all(reply.as_bytes()).await.unwrap();
            }
            let mut l = String::new();
            let end = tokio::time::timeout(Duration::from_secs(2), r.read_line(&mut l))
                .await
                .expect("client did not close after the real replies");
            assert_eq!(end.unwrap(), 0);
            got
        }

        fn assert_fallback_commands(got: &[String]) {
            assert_eq!(got.len(), 4);
            assert!(got[0].contains("sub-border-style") && got[0].contains("background-box"));
            assert!(got[1].contains("sub-back-color"));
            assert!(got[2].contains("sub-shadow-offset"));
            assert!(got[3].contains("sub-outline-size"));
            for (i, l) in got.iter().enumerate() {
                assert!(l.contains(&format!("\"request_id\":{}", 100 + i)), "{l}");
            }
        }

        #[tokio::test]
        async fn abort_on_drop_stops_the_task() {
            let alive = std::sync::Arc::new(());
            let a2 = alive.clone();
            let g = AbortOnDrop(tokio::spawn(async move {
                let _keep = a2;
                std::future::pending::<()>().await;
            }));
            tokio::task::yield_now().await;
            assert_eq!(std::sync::Arc::strong_count(&alive), 2);
            drop(g);
            tokio::task::yield_now().await;
            tokio::task::yield_now().await;
            assert_eq!(std::sync::Arc::strong_count(&alive), 1);
        }

        #[tokio::test]
        async fn observer_resends_box_when_the_window_size_changes() {
            let dir = tempfile::tempdir().unwrap();
            let sock = dir.path().join("m.sock");
            let listener = UnixListener::bind(&sock).unwrap();
            let server = tokio::spawn(async move {
                let (s, _) = listener.accept().await.unwrap();
                let mut r = BufReader::new(s);
                for _ in 0..5 {
                    let mut l = String::new();
                    r.read_line(&mut l).await.unwrap();
                }
                let t = "{\"event\":\"property-change\",\"id\":1,\"name\":\"sub-text\",\"data\":\"hi\"}\n";
                let d = "{\"event\":\"property-change\",\"id\":2,\"name\":\"osd-dimensions\",\"data\":{\"w\":960,\"h\":720,\"ml\":0,\"mr\":0,\"mt\":0,\"mb\":0}}\n";
                r.get_mut().write_all(t.as_bytes()).await.unwrap();
                r.get_mut().write_all(d.as_bytes()).await.unwrap();
                let mut got = Vec::new();
                for _ in 0..24 {
                    let mut l = String::new();
                    r.read_line(&mut l).await.unwrap();
                    got.push(l);
                }
                got
            });
            let task = tokio::spawn(run_blur_observer(
                sock,
                SubtitleStyle::default(),
                "/s.glsl".into(),
            ));
            let got = server.await.unwrap();
            // Two full parameter batches, the second for the real frame.
            assert!(got[0].contains("box_x0=") && got[12].contains("box_x0="));
            assert_ne!(got[0], got[12]);
            task.abort();
        }

        #[test]
        fn blur_action_state_machine() {
            assert_eq!(blur_action("hi", false), BlurAction::Apply);
            assert_eq!(blur_action("hi", true), BlurAction::Apply);
            assert_eq!(blur_action("", true), BlurAction::ArmOff);
            assert_eq!(blur_action("  \n", true), BlurAction::ArmOff);
            assert_eq!(blur_action("", false), BlurAction::Ignore);
        }

        #[tokio::test]
        async fn blur_observer_missing_socket_returns_quietly() {
            let dir = tempfile::tempdir().unwrap();
            run_blur_observer(
                dir.path().join("none.sock"),
                SubtitleStyle::default(),
                dir.path().join("none.glsl"),
            )
            .await;
        }

        #[tokio::test]
        async fn ipc_reports_closed_when_peer_goes_away() {
            let dir = tempfile::tempdir().unwrap();
            let sock = dir.path().join("m.sock");
            let listener = UnixListener::bind(&sock).unwrap();
            let server = tokio::spawn(async move {
                let (s, _) = listener.accept().await.unwrap();
                drop(s);
            });
            let mut ipc = MpvIpc::connect(&sock).await.unwrap();
            server.await.unwrap();
            let err = ipc.command(&["sub-reload"]).await.unwrap_err();
            assert!(matches!(err, PlayerError::Closed), "{err:?}");
        }

        #[tokio::test]
        async fn command_times_out_when_mpv_never_replies() {
            let dir = tempfile::tempdir().unwrap();
            let sock = dir.path().join("m.sock");
            let listener = UnixListener::bind(&sock).unwrap();
            let _server = tokio::spawn(async move {
                let (s, _) = listener.accept().await.unwrap();
                let mut r = BufReader::new(s);
                let mut l = String::new();
                r.read_line(&mut l).await.unwrap();
                std::future::pending::<()>().await;
            });
            let mut ipc = MpvIpc::connect(&sock)
                .await
                .unwrap()
                .with_timeout(Duration::from_millis(100));
            let err = ipc.command(&["sub-reload"]).await.unwrap_err();
            assert!(matches!(err, PlayerError::Io(m) if m == "timeout"));
        }

        #[tokio::test]
        async fn command_retry_survives_errors_then_succeeds() {
            let dir = tempfile::tempdir().unwrap();
            let sock = dir.path().join("m.sock");
            let listener = UnixListener::bind(&sock).unwrap();
            let server = tokio::spawn(async move {
                let (s, _) = listener.accept().await.unwrap();
                let mut r = BufReader::new(s);
                for i in 0..3 {
                    let mut l = String::new();
                    r.read_line(&mut l).await.unwrap();
                    let err = if i < 2 {
                        "error running command"
                    } else {
                        "success"
                    };
                    let reply = format!("{{\"request_id\":{},\"error\":\"{err}\"}}\n", i + 1);
                    r.get_mut().write_all(reply.as_bytes()).await.unwrap();
                }
            });
            let mut ipc = MpvIpc::connect(&sock).await.unwrap();
            ipc.command_retry(
                &["sub-add", "/x.srt", "select"],
                Duration::from_millis(10),
                Duration::from_secs(5),
            )
            .await
            .unwrap();
            server.await.unwrap();
        }

        #[tokio::test]
        async fn ipc_error_reply_is_io_error() {
            let dir = tempfile::tempdir().unwrap();
            let sock = dir.path().join("m.sock");
            let listener = UnixListener::bind(&sock).unwrap();
            tokio::spawn(async move {
                let (s, _) = listener.accept().await.unwrap();
                let mut r = BufReader::new(s);
                let mut l = String::new();
                r.read_line(&mut l).await.unwrap();
                r.get_mut()
                    .write_all(b"{\"request_id\":1,\"error\":\"property unavailable\"}\n")
                    .await
                    .unwrap();
            });
            let mut ipc = MpvIpc::connect(&sock).await.unwrap();
            let err = ipc.command(&["sub-reload"]).await.unwrap_err();
            assert!(matches!(err, PlayerError::Io(m) if m == "property unavailable"));
        }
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
}
