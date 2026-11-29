//! mpv control over its JSON IPC socket.

use std::path::Path;
use std::time::Duration;

use super::{PlayerError, SubPlayer};
use crate::config::{Edge, Position, SubtitleStyle, mpv_color};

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

/// Command-line arguments for mpv, including subtitle styling.
pub fn mpv_args(
    media: &str,
    socket: &Path,
    style: &SubtitleStyle,
    shader: Option<&Path>,
) -> Vec<String> {
    let mut args = vec![
        format!("--input-ipc-server={}", socket.display()),
        "--force-window=yes".to_string(),
        // Keep subtitles inside the video frame (the blur band relies on it).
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
    if style.boxed {
        args.push("--sub-border-style=background-box".into());
        args.push(format!(
            "--sub-back-color={}",
            mpv_color(&style.background_color, style.background_opacity)
        ));
    } else {
        args.push("--sub-border-style=outline-and-shadow".into());
    }
    let (outline, shadow) = match style.edge {
        Edge::None => (0.0, 0.0),
        Edge::Outline => (if style.boxed { 1.5 } else { 2.5 }, 0.0),
        Edge::Shadow => (0.0, 2.0),
    };
    // In box mode mpv uses the outline size as box padding: leave it alone
    // unless an outline was asked for.
    if !style.boxed || outline > 0.0 {
        args.push(format!("--sub-outline-size={outline}"));
    }
    args.push(format!("--sub-shadow-offset={shadow}"));
    if let (true, Some(shader)) = (style.blur > 0, shader) {
        args.push("--vo=gpu-next".into());
        args.push(format!("--glsl-shaders={}", shader.display()));
        args.push(format!("--glsl-shader-opts=radius={},active=0", style.blur));
    }
    args.push(media.to_string());
    args
}

/// The blur shader, embedded in the binary.
const BLUR_SHADER: &str = include_str!("../../assets/subblur.glsl");

/// mpv scales font sizes and margins to a 720-px-high frame.
const OSD_HEIGHT: f32 = 720.0;
/// Line height as a multiple of the font size.
const LINE_HEIGHT: f32 = 1.25;

/// Vertical extent (top, bottom) of the blurred band as fractions of the
/// video height (0 = top edge), for `lines` lines of subtitle text. The band
/// is the text block plus half a line of padding on every side.
pub fn band_fractions(lines: usize, style: &SubtitleStyle) -> (f32, f32) {
    let line_h = style.font_size as f32 * LINE_HEIGHT / OSD_HEIGHT;
    let text_h = lines.max(1) as f32 * line_h;
    let pad = line_h / 2.0;
    let margin = style.margin as f32 / OSD_HEIGHT;
    let (top, bottom) = match style.position {
        Position::Bottom => (1.0 - margin - text_h - pad, 1.0 - margin + pad),
        Position::Top => (margin - pad, margin + text_h + pad),
    };
    (top.clamp(0.0, 1.0), bottom.clamp(0.0, 1.0))
}

/// The `sub-text` value of an mpv `property-change` event line, with `""`
/// for no subtitle. `None` for any other line.
pub fn parse_sub_text_event(line: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    if v["event"].as_str() != Some("property-change") || v["name"].as_str() != Some("sub-text") {
        return None;
    }
    Some(v["data"].as_str().unwrap_or("").to_string())
}

/// IPC command lines that move the blur band (or switch it off) for `text`.
pub fn blur_commands(text: &str, style: &SubtitleStyle) -> Vec<String> {
    let append = |kv: String| command_json(&["change-list", "glsl-shader-opts", "append", &kv], 0);
    if text.trim().is_empty() {
        return vec![append("active=0".into())];
    }
    let (top, bottom) = band_fractions(text.lines().count(), style);
    vec![
        append(format!("band_top={top:.4}")),
        append(format!("band_bottom={bottom:.4}")),
        append("active=1".into()),
    ]
}

/// The band is switched off only after the subtitle text has stayed empty
/// this long, so a cue-to-cue switch does not flash it.
const BLUR_OFF_DELAY: Duration = Duration::from_millis(250);

/// What the blur observer does with a `sub-text` change.
#[derive(Debug, PartialEq, Eq)]
pub enum BlurAction {
    /// Show the band for this text (and cancel any pending switch-off).
    Apply,
    /// Text went empty while the band is on: switch off after the delay,
    /// unless new text arrives first.
    ArmOff,
    /// Nothing to do.
    Ignore,
}

/// Pure decision for one `sub-text` change, given whether the band is on.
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

/// Watches `sub-text` over a second IPC connection and drives the blur
/// shader's DYNAMIC parameters. Failure is reported once and never fatal.
#[cfg(unix)]
async fn run_blur_observer(socket: std::path::PathBuf, style: SubtitleStyle) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    let stream = match tokio::net::UnixStream::connect(&socket).await {
        Ok(s) => s,
        Err(e) => {
            debug_warn(&format!("blur disabled, observer connection failed: {e}"));
            return;
        }
    };
    let (rd, mut wr) = stream.into_split();
    let observe = "{\"command\":[\"observe_property\",1,\"sub-text\"]}\n";
    if let Err(e) = wr.write_all(observe.as_bytes()).await {
        debug_warn(&format!("blur disabled, observer write failed: {e}"));
        return;
    }
    // Lines come through a channel so the debounce timer can race them
    // (`read_line` itself is not cancellation safe).
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let reader = tokio::spawn(async move {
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
    });
    let mut active = false;
    let mut off_at: Option<tokio::time::Instant> = None;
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
                if wr.write_all(blur_commands("", &style).concat().as_bytes()).await.is_err() {
                    break;
                }
                continue;
            }
        };
        let Some(text) = parse_sub_text_event(&line) else {
            continue;
        };
        match blur_action(&text, active) {
            BlurAction::Apply => {
                off_at = None;
                active = true;
                let batch: String = blur_commands(&text, &style).concat();
                if wr.write_all(batch.as_bytes()).await.is_err() {
                    break;
                }
            }
            BlurAction::ArmOff => {
                if off_at.is_none() {
                    off_at = Some(tokio::time::Instant::now() + BLUR_OFF_DELAY);
                }
            }
            BlurAction::Ignore => {}
        }
    }
    reader.abort();
}

#[cfg(unix)]
fn spawn_observer(socket: &Path, style: &SubtitleStyle) -> Option<tokio::task::JoinHandle<()>> {
    Some(tokio::spawn(run_blur_observer(
        socket.to_path_buf(),
        style.clone(),
    )))
}

#[cfg(not(unix))]
fn spawn_observer(_socket: &Path, _style: &SubtitleStyle) -> Option<tokio::task::JoinHandle<()>> {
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
    ) -> Result<Mpv, PlayerError> {
        let _ = std::fs::remove_file(socket);
        // Blur needs the shader on disk before mpv starts.
        let shader_file = if style.blur > 0 {
            let f = socket.with_extension("glsl");
            match std::fs::write(&f, BLUR_SHADER) {
                Ok(()) => Some(f),
                Err(e) => {
                    debug_warn(&format!("blur disabled, cannot write shader: {e}"));
                    None
                }
            }
        } else {
            None
        };
        let args = mpv_args(media, socket, style, shader_file.as_deref());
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
                        .and_then(|_| spawn_observer(socket, style));
                    return Ok(Mpv {
                        child,
                        ipc,
                        observer,
                        shader_file,
                    });
                }
                Err(PlayerError::Unsupported) => return Err(PlayerError::Unsupported),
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

    fn has(a: &[String], x: &str) -> bool {
        a.iter().any(|y| y == x)
    }

    #[test]
    fn mpv_args_defaults() {
        let a = mpv_args("URL", Path::new("/s.sock"), &SubtitleStyle::default(), None);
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
    fn mpv_args_each_edge_value() {
        let mk = |edge, boxed| SubtitleStyle {
            edge,
            boxed,
            ..SubtitleStyle::default()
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
            ..SubtitleStyle::default()
        };
        let a = mpv_args("U", Path::new("/s"), &style, None);
        assert!(has(&a, "--sub-align-y=top"));
        assert!(has(&a, "--sub-color=#80FFD700"));
        assert_eq!(a.last().unwrap(), "U");
    }

    #[test]
    fn shader_args_only_when_blur_positive() {
        let sh = Path::new("/run/s.glsl");
        let off = mpv_args("U", Path::new("/s"), &SubtitleStyle::default(), Some(sh));
        assert!(!off.iter().any(|x| x.contains("glsl") || x.contains("--vo")));
        let on = SubtitleStyle {
            blur: 8,
            ..SubtitleStyle::default()
        };
        let a = mpv_args("U", Path::new("/s"), &on, Some(sh));
        assert!(has(&a, "--vo=gpu-next"));
        assert!(has(&a, "--glsl-shaders=/run/s.glsl"));
        assert!(has(&a, "--glsl-shader-opts=radius=8,active=0"));
        assert_eq!(a.last().unwrap(), "U");
        // No shader file available: no shader arguments.
        let none = mpv_args("U", Path::new("/s"), &on, None);
        assert!(!none.iter().any(|x| x.contains("glsl")));
    }

    #[test]
    fn band_bottom_one_and_two_lines() {
        let s = SubtitleStyle::default(); // size 30, margin 24
        let line = 30.0 * 1.25 / 720.0;
        let (t1, b1) = band_fractions(1, &s);
        assert!((b1 - (1.0 - 24.0 / 720.0 + line / 2.0)).abs() < 1e-5);
        assert!((b1 - t1 - 2.0 * line).abs() < 1e-5);
        let (t2, b2) = band_fractions(2, &s);
        assert_eq!(b1, b2);
        assert!((b2 - t2 - 3.0 * line).abs() < 1e-5);
        assert!(t2 < t1);
    }

    #[test]
    fn band_top_position_and_clamping() {
        let s = SubtitleStyle {
            position: Position::Top,
            margin: 0,
            ..SubtitleStyle::default()
        };
        let line = 30.0 * 1.25 / 720.0;
        let (t, b) = band_fractions(2, &s);
        assert_eq!(t, 0.0); // clamped: padding would go above the frame
        assert!((b - (2.0 * line + line / 2.0)).abs() < 1e-5);
        let (t, b) = band_fractions(1, &SubtitleStyle::default());
        assert!(t > 0.0 && b <= 1.0);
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

    #[test]
    fn blur_commands_use_change_list_append() {
        let s = SubtitleStyle::default();
        let on = blur_commands("a\nb", &s);
        assert_eq!(on.len(), 3);
        assert!(on[0].contains("\"change-list\",\"glsl-shader-opts\",\"append\",\"band_top="));
        assert!(on[1].contains("band_bottom="));
        assert!(on[2].contains("\"active=1\""));
        let off = blur_commands("  ", &s);
        assert_eq!(off.len(), 1);
        assert!(off[0].contains("\"active=0\""));
    }

    #[test]
    fn shader_asset_declares_dynamic_params() {
        for p in ["active", "band_top", "band_bottom", "radius"] {
            assert!(BLUR_SHADER.contains(&format!("//!PARAM {p}")), "{p}");
        }
        assert!(BLUR_SHADER.contains("DYNAMIC"));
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
                let mut l = String::new();
                r.read_line(&mut l).await.unwrap();
                assert!(l.contains("observe_property") && l.contains("sub-text"));
                let ev = "{\"event\":\"property-change\",\"id\":1,\"name\":\"sub-text\",\"data\":\"hi\"}\n\
                          {\"event\":\"property-change\",\"id\":1,\"name\":\"sub-text\",\"data\":\"\"}\n";
                r.get_mut().write_all(ev.as_bytes()).await.unwrap();
                let mut got = Vec::new();
                for _ in 0..4 {
                    let mut l = String::new();
                    r.read_line(&mut l).await.unwrap();
                    got.push(l);
                }
                got
            });
            let task = tokio::spawn(run_blur_observer(sock, SubtitleStyle::default()));
            let got = server.await.unwrap();
            assert!(got[0].contains("band_top="));
            assert!(got[1].contains("band_bottom="));
            assert!(got[2].contains("active=1"));
            assert!(got[3].contains("active=0"));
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
                let mut l = String::new();
                r.read_line(&mut l).await.unwrap();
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
                for _ in 0..7 {
                    let mut l = String::new();
                    r.read_line(&mut l).await.unwrap();
                    got.push(l);
                }
                got
            });
            let task = tokio::spawn(run_blur_observer(sock, SubtitleStyle::default()));
            let got = server.await.unwrap();
            let off: Vec<usize> = (0..got.len())
                .filter(|&i| got[i].contains("active=0"))
                .collect();
            assert_eq!(off, vec![6], "{got:?}");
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
            run_blur_observer(dir.path().join("none.sock"), SubtitleStyle::default()).await;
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
}
