//! Unix half of the mpv integration: the JSON IPC socket client and the
//! observers that follow mpv over a second connection.

use std::path::Path;
use std::time::Duration;

use super::*;

pub struct MpvIpc {
    stream: tokio::io::BufReader<tokio::net::UnixStream>,
    next_id: u64,
    timeout: Duration,
}

/// Longest wait for mpv to answer one command.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);

fn io_err(e: std::io::Error) -> PlayerError {
    use std::io::ErrorKind::*;
    match e.kind() {
        BrokenPipe | ConnectionReset | ConnectionAborted | UnexpectedEof => PlayerError::Closed,
        _ => PlayerError::Io(e.to_string()),
    }
}

impl MpvIpc {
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

    /// Overrides the per-command reply timeout.
    pub fn with_timeout(mut self, timeout: Duration) -> MpvIpc {
        self.timeout = timeout;
        self
    }

    /// Sends a command and waits for the matching reply, at most `timeout`.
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
}

/// Publishes mpv's `time-pos` (ms) to `tx` over its own IPC connection until
/// mpv closes the socket or every receiver is gone. Never fatal: a failed
/// connection just leaves the playhead where it was. Returns `true` when the
/// connection was made (so its end means mpv went away), `false` otherwise.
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

fn passes_query() -> String {
    let v =
        serde_json::json!({"command":["get_property","vo-passes"],"request_id":PASSES_REQUEST_ID});
    format!("{v}\n")
}

/// The vo-passes backstop (a log line can be missed): first look this long
/// after the box is first shown, then every `PASSES_RECHECK` while mpv has
/// not rendered anything, at most `PASSES_TRIES` times.
const PASSES_FIRST_CHECK: Duration = Duration::from_millis(1500);
const PASSES_RECHECK: Duration = Duration::from_millis(1500);
const PASSES_TRIES: u32 = 4;

/// The box is switched off only after the subtitle text has stayed empty
/// this long, so a cue-to-cue switch does not flash it.
const BLUR_OFF_DELAY: Duration = Duration::from_millis(250);

/// Properties the observer watches (mpv observer ids 1-4).
const OBSERVE: [&str; 4] = ["sub-text", "osd-dimensions", "current-vo", "video-params"];

/// Watches `sub-text` and the video size over a second IPC connection and
/// drives the glass shader's DYNAMIC parameters. Failure is reported once
/// and never fatal; when the shader cannot be used the box falls back to
/// mpv's own square one.
#[cfg(test)]
async fn run_blur_observer(
    socket: std::path::PathBuf,
    style: SubtitleStyle,
    shader: std::path::PathBuf,
) {
    // The sender goes away at once: the style never changes.
    let (_tx, rx) = tokio::sync::watch::channel(style);
    run_blur_observer_live(socket, rx, shader).await;
}

/// [`run_blur_observer`] that follows live style changes (subtitle lifted
/// above the control bar, height/size keys): the box moves with the text.
async fn run_blur_observer_live(
    socket: std::path::PathBuf,
    mut style_rx: tokio::sync::watch::Receiver<SubtitleStyle>,
    shader: std::path::PathBuf,
) {
    let mut style = style_rx.borrow_and_update().clone();
    let mut style_live = true;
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
            changed = style_rx.changed(), if style_live => {
                if changed.is_err() {
                    style_live = false;
                    continue;
                }
                let new = style_rx.borrow_and_update().clone();
                if new != style {
                    style = new;
                    if active && !text.trim().is_empty() {
                        let batch = box_commands(&text, &style, &measure, frame(osd)).concat();
                        if wr.write_all(batch.as_bytes()).await.is_err() {
                            break;
                        }
                    }
                }
                continue;
            }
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

/// Follows the mouse (control bar up or down) and the adjustment keys over
/// its own IPC connection and publishes the style that should be on screen.
/// Failure is never fatal: the subtitle simply stays where it is.
async fn run_style_controller(
    socket: std::path::PathBuf,
    base: SubtitleStyle,
    overrides_path: Option<std::path::PathBuf>,
    tx: tokio::sync::watch::Sender<SubtitleStyle>,
) {
    use crate::subtitle_overrides::SubtitleOverrides;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    let stream = match tokio::net::UnixStream::connect(&socket).await {
        Ok(s) => s,
        Err(e) => {
            debug_warn(&format!("style controller connection failed: {e}"));
            return;
        }
    };
    let (rd, mut wr) = stream.into_split();
    let mut hello = String::new();
    for (id, name) in [(11, "mouse-pos"), (12, "osd-dimensions")] {
        hello.push_str(&format!(
            "{{\"command\":[\"observe_property\",{id},\"{name}\"]}}\n"
        ));
    }
    hello.push_str(&keybind_commands().concat());
    if let Err(e) = wr.write_all(hello.as_bytes()).await {
        debug_warn(&format!("style controller write failed: {e}"));
        return;
    }
    let (ltx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let _reader = AbortOnDrop(tokio::spawn(async move {
        let mut rd = tokio::io::BufReader::new(rd);
        loop {
            let mut line = String::new();
            match rd.read_line(&mut line).await {
                Ok(0) | Err(_) => return,
                Ok(_) => {
                    if ltx.send(line).is_err() {
                        return;
                    }
                }
            }
        }
    }));
    let mut base = base;
    let mut overrides = overrides_path
        .as_deref()
        .and_then(|p| SubtitleOverrides::load(p).ok())
        .unwrap_or_default();
    let mut tracker = OscTracker::default();
    let mut shown = base.clone();
    loop {
        let release = tracker.release_at(std::time::Instant::now());
        let line = tokio::select! {
            l = rx.recv() => match l {
                Some(l) => l,
                None => break,
            },
            () = async {
                match release {
                    Some(t) => tokio::time::sleep_until(tokio::time::Instant::from_std(t)).await,
                    None => std::future::pending().await,
                }
            } => String::new(),
        };
        let now = std::time::Instant::now();
        let mut osd: Option<String> = None;
        if let Some((name, data)) = parse_property_change(&line) {
            match name.as_str() {
                "mouse-pos" => tracker.on_mouse(&data, now),
                "osd-dimensions" => {
                    tracker.on_window_height(data["h"].as_f64().unwrap_or(0.0) as f32);
                }
                _ => {}
            }
        } else if let Some(key) = parse_style_key(&line) {
            let (new, text) = adjust_style(&base, key);
            osd = Some(text);
            if new != base {
                base = new;
                overrides = overrides_after(overrides, &base, key);
                if let Some(Err(e)) = overrides_path.as_deref().map(|p| overrides.save(p)) {
                    debug_warn(&format!("could not save subtitle overrides: {e}"));
                }
            }
        } else if !line.is_empty() {
            continue;
        }
        let want = lifted_style(&base, tracker.lifted(now));
        let mut out = String::new();
        if want != shown {
            out = style_commands(&want, osd.as_deref()).concat();
            shown = want.clone();
            tx.send_replace(want);
        } else if let Some(t) = &osd {
            out = osd_command(t);
        }
        if !out.is_empty() && wr.write_all(out.as_bytes()).await.is_err() {
            break;
        }
    }
}

/// Aborts its task when dropped.
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Starts the glass-box observer (when the shader is in use) and the style
/// controller; the box follows the style the controller publishes.
pub(super) fn spawn_observers(
    socket: &Path,
    style: &SubtitleStyle,
    shader: Option<&Path>,
    overrides_path: Option<std::path::PathBuf>,
) -> Vec<tokio::task::JoinHandle<()>> {
    let (tx, rx) = tokio::sync::watch::channel(style.clone());
    let mut tasks = Vec::new();
    if let Some(shader) = shader {
        tasks.push(tokio::spawn(run_blur_observer_live(
            socket.to_path_buf(),
            rx,
            shader.to_path_buf(),
        )));
    }
    tasks.push(tokio::spawn(run_style_controller(
        socket.to_path_buf(),
        style.clone(),
        overrides_path,
        tx,
    )));
    tasks
}

#[cfg(test)]
mod tests {
    use super::*;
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
            let t =
                "{\"event\":\"property-change\",\"id\":1,\"name\":\"sub-text\",\"data\":\"hi\"}\n";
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
            let t =
                "{\"event\":\"property-change\",\"id\":1,\"name\":\"sub-text\",\"data\":\"hi\"}\n";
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
            let t =
                "{\"event\":\"property-change\",\"id\":1,\"name\":\"sub-text\",\"data\":\"hi\"}\n";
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

    async fn read_n(r: &mut BufReader<tokio::net::UnixStream>, n: usize) -> Vec<String> {
        let mut got = Vec::new();
        for _ in 0..n {
            let mut l = String::new();
            tokio::time::timeout(Duration::from_secs(5), r.read_line(&mut l))
                .await
                .expect("line in time")
                .unwrap();
            got.push(l);
        }
        got
    }

    #[tokio::test]
    async fn controller_lifts_for_mouse_follows_keys_and_saves_overrides() {
        use crate::subtitle_overrides::SubtitleOverrides;
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("m.sock");
        let saved = dir.path().join("subtitle-overrides.toml");
        let listener = UnixListener::bind(&sock).unwrap();
        let server = tokio::spawn(async move {
            let (s, _) = listener.accept().await.unwrap();
            let mut r = BufReader::new(s);
            // 2 observes + 4 keybinds.
            let hello = read_n(&mut r, 6).await;
            let w = r.get_mut();
            let dims = "{\"event\":\"property-change\",\"name\":\"osd-dimensions\",\"data\":{\"w\":1280,\"h\":720,\"ml\":0,\"mr\":0,\"mt\":0,\"mb\":0}}\n";
            let moved = "{\"event\":\"property-change\",\"name\":\"mouse-pos\",\"data\":{\"x\":50,\"y\":100,\"hover\":true}}\n";
            w.write_all(dims.as_bytes()).await.unwrap();
            w.write_all(moved.as_bytes()).await.unwrap();
            let lifted = read_n(&mut r, 2).await;
            let key = "{\"event\":\"client-message\",\"args\":[\"chevren-sub-raise\"]}\n";
            r.get_mut().write_all(key.as_bytes()).await.unwrap();
            let osd = read_n(&mut r, 1).await;
            let left = "{\"event\":\"property-change\",\"name\":\"mouse-pos\",\"data\":{\"x\":0,\"y\":0,\"hover\":false}}\n";
            r.get_mut().write_all(left.as_bytes()).await.unwrap();
            let back = read_n(&mut r, 2).await;
            (hello, lifted, osd, back)
        });
        let base = SubtitleStyle {
            margin: 24,
            ..SubtitleStyle::default()
        };
        let (tx, rx) = tokio::sync::watch::channel(base.clone());
        let task = tokio::spawn(run_style_controller(
            sock,
            base.clone(),
            Some(saved.clone()),
            tx,
        ));
        let (hello, lifted, osd, back) = server.await.unwrap();
        assert!(hello[0].contains("mouse-pos") && hello[1].contains("osd-dimensions"));
        assert!(hello[2].contains("keybind") && hello[2].contains("\"r\""));
        assert!(lifted[0].contains("sub-margin-y") && lifted[0].contains("\"100\""));
        assert!(
            osd[0].contains("show-text") && osd[0].contains("28"),
            "{osd:?}"
        );
        assert!(
            back[0].contains("sub-margin-y") && back[0].contains("\"28\""),
            "{back:?}"
        );
        assert_eq!(rx.borrow().margin, 28);
        assert_eq!(
            SubtitleOverrides::load(&saved).unwrap(),
            SubtitleOverrides {
                margin: Some(28),
                font_size: None
            }
        );
        task.abort();
    }

    #[tokio::test]
    async fn blur_observer_moves_box_when_style_changes() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("m.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(async move {
            let (s, _) = listener.accept().await.unwrap();
            let mut r = BufReader::new(s);
            read_n(&mut r, 5).await;
            let t =
                "{\"event\":\"property-change\",\"id\":1,\"name\":\"sub-text\",\"data\":\"hi\"}\n";
            let d = "{\"event\":\"property-change\",\"id\":2,\"name\":\"osd-dimensions\",\"data\":{\"w\":960,\"h\":720,\"ml\":0,\"mr\":0,\"mt\":0,\"mb\":0}}\n";
            r.get_mut().write_all(t.as_bytes()).await.unwrap();
            r.get_mut().write_all(d.as_bytes()).await.unwrap();
            // Batch for the assumed frame, then the real one.
            let before = read_n(&mut r, 24).await;
            ready_tx.send(()).unwrap();
            let after = read_n(&mut r, 12).await;
            (before, after)
        });
        let style = SubtitleStyle::default();
        let (tx, rx) = tokio::sync::watch::channel(style.clone());
        let task = tokio::spawn(run_blur_observer_live(sock, rx, "/s.glsl".into()));
        ready_rx.await.unwrap();
        let mut lifted = style.clone();
        lifted.margin = 140;
        tx.send_replace(lifted);
        let (before, after) = server.await.unwrap();
        let y1 = |v: &[String]| -> f32 {
            let l = v.iter().find(|l| l.contains("box_y1=")).unwrap();
            let n = l.split("box_y1=").nth(1).unwrap();
            n.split('"').next().unwrap().parse().unwrap()
        };
        assert!(y1(&after) < y1(&before[12..]), "{after:?}");
        task.abort();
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
