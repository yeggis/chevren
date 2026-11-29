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
        match tokio::time::timeout(self.timeout, self.command_inner(args)).await {
            Ok(r) => r,
            Err(_) => Err(PlayerError::Io("timeout".into())),
        }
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
pub fn mpv_args(media: &str, socket: &Path, style: &SubtitleStyle) -> Vec<String> {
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
    args.push(media.to_string());
    args
}

pub struct Mpv {
    child: tokio::process::Child,
    ipc: MpvIpc,
}

impl Mpv {
    /// Starts mpv on `media` and connects to its IPC socket.
    pub async fn launch(
        media: &str,
        socket: &Path,
        style: &SubtitleStyle,
    ) -> Result<Mpv, PlayerError> {
        let _ = std::fs::remove_file(socket);
        let mut child = tokio::process::Command::new("mpv")
            .args(mpv_args(media, socket, style))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| {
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
                return Err(PlayerError::Launch(format!("mpv exited early: {status}")));
            }
            match MpvIpc::connect(socket).await {
                Ok(ipc) => return Ok(Mpv { child, ipc }),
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
        self.ipc.command(&["sub-reload"]).await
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
        let a = mpv_args("URL", Path::new("/s.sock"), &SubtitleStyle::default());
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
        let a = mpv_args("U", p, &mk(Edge::Outline, true));
        assert!(has(&a, "--sub-outline-size=1.5") && has(&a, "--sub-shadow-offset=0"));
        let a = mpv_args("U", p, &mk(Edge::Shadow, true));
        assert!(has(&a, "--sub-shadow-offset=2"));
        assert!(!a.iter().any(|x| x.starts_with("--sub-outline-size")));
        let a = mpv_args("U", p, &mk(Edge::Outline, false));
        assert!(has(&a, "--sub-border-style=outline-and-shadow"));
        assert!(has(&a, "--sub-outline-size=2.5"));
        assert!(!a.iter().any(|x| x.starts_with("--sub-back-color")));
        let a = mpv_args("U", p, &mk(Edge::None, false));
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
        let a = mpv_args("U", Path::new("/s"), &style);
        assert!(has(&a, "--sub-align-y=top"));
        assert!(has(&a, "--sub-color=#80FFD700"));
        assert_eq!(a.last().unwrap(), "U");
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
