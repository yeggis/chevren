use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use super::*;
use crate::app::Deps;
use crate::cache::Cache;
use crate::source::youtube::{Track, VideoInfo};
use crate::translate::{Engine, EngineChain, EngineError, Slot};

/// Upper bound for waiting on another thread; only a failing test reaches it.
const PATIENCE: Duration = Duration::from_secs(20);

fn vtt(n: usize) -> String {
    let mut s = String::from("WEBVTT\n\n");
    for i in 0..n {
        s += &format!(
            "00:{:02}:{:02}.000 --> 00:{:02}:{:02}.500\nline {i}\n\n",
            i * 2 / 60,
            i * 2 % 60,
            (i * 2 + 1) / 60,
            (i * 2 + 1) % 60
        );
    }
    s
}

fn info_of(id: &str, subs: &[&str]) -> VideoInfo {
    VideoInfo {
        id: id.into(),
        title: "t".into(),
        duration: None,
        subtitles: subs
            .iter()
            .map(|l| {
                (
                    l.to_string(),
                    vec![Track {
                        ext: "vtt".into(),
                        url: format!("http://x/{l}.vtt"),
                    }],
                )
            })
            .collect(),
        automatic_captions: Default::default(),
        ..VideoInfo::default()
    }
}

/// Answers the first `answer` requests like an echo, then tells the test it
/// was reached and never answers (a translation that is still going on).
struct ScriptEngine {
    calls: AtomicUsize,
    answer: usize,
    reached: Mutex<mpsc::Sender<usize>>,
}

#[async_trait::async_trait]
impl Engine for ScriptEngine {
    async fn complete(&self, _m: &str, _k: &str, prompt: &str) -> Result<String, EngineError> {
        let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        if n > self.answer {
            let _ = self.reached.lock().unwrap().send(n);
            std::future::pending::<()>().await;
        }
        Ok(echo(prompt))
    }
}

/// The engine's answer: every line, prefixed with `tr:`.
fn echo(prompt: &str) -> String {
    let v: serde_json::Value =
        serde_json::from_str(prompt.rsplit("Input:\n").next().unwrap()).unwrap();
    let out: Vec<_> = v["lines"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(i, l)| serde_json::json!({"ids": [i + 1], "text": format!("tr:{}", l["text"].as_str().unwrap())}))
        .collect();
    serde_json::json!({ "groups": out, "open_tail": false }).to_string()
}

/// An engine that answers one request per permit and counts the requests
/// being served right now, so a test sees how many runs are alive.
struct GateEngine {
    gate: Arc<tokio::sync::Semaphore>,
    calls: AtomicUsize,
    in_flight: AtomicUsize,
    max_in_flight: AtomicUsize,
    started: Mutex<mpsc::Sender<usize>>,
    /// A folder to look at whenever a request starts (`exists` per request).
    watch_dir: Mutex<Option<PathBuf>>,
    dir_seen: Mutex<Vec<bool>>,
}

struct InFlight<'a>(&'a AtomicUsize);

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[async_trait::async_trait]
impl Engine for GateEngine {
    async fn complete(&self, _m: &str, _k: &str, prompt: &str) -> Result<String, EngineError> {
        let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_in_flight.fetch_max(now, Ordering::SeqCst);
        let _guard = InFlight(&self.in_flight);
        if let Some(d) = &*self.watch_dir.lock().unwrap() {
            self.dir_seen.lock().unwrap().push(d.exists());
        }
        let _ = self.started.lock().unwrap().send(n);
        self.gate.acquire().await.unwrap().forget();
        Ok(echo(prompt))
    }
}

/// A player that is "playing": `wait` never returns. Its life is logged.
struct FakePlayer {
    n: usize,
    log: Arc<Mutex<Vec<String>>>,
    alive: Arc<AtomicUsize>,
}

impl FakePlayer {
    fn new(
        log: &Arc<Mutex<Vec<String>>>,
        alive: &Arc<AtomicUsize>,
        max: &Arc<AtomicUsize>,
    ) -> Self {
        let now = alive.fetch_add(1, Ordering::SeqCst) + 1;
        max.fetch_max(now, Ordering::SeqCst);
        let mut l = log.lock().unwrap();
        let n = l.iter().filter(|e| e.starts_with("new")).count() + 1;
        l.push(format!("new{n}"));
        FakePlayer {
            n,
            log: log.clone(),
            alive: alive.clone(),
        }
    }
}

impl Drop for FakePlayer {
    fn drop(&mut self) {
        self.alive.fetch_sub(1, Ordering::SeqCst);
        self.log.lock().unwrap().push(format!("drop{}", self.n));
    }
}

#[async_trait::async_trait]
impl SubPlayer for FakePlayer {
    async fn add_sub(&mut self, _p: &Path) -> Result<(), PlayerError> {
        Ok(())
    }
    async fn reload_sub(&mut self) -> Result<(), PlayerError> {
        Ok(())
    }
    async fn wait(&mut self) {
        std::future::pending().await
    }
}

/// Audio of `total_ms` silence (no yt-dlp or ffmpeg).
struct SilentSpawner;

#[async_trait::async_trait]
impl crate::asr::audio::Spawner for SilentSpawner {
    async fn resolve(
        &self,
        _i: &crate::asr::audio::AudioInput,
    ) -> Result<String, crate::asr::audio::AudioError> {
        Ok("fake".into())
    }
    async fn open(
        &self,
        _src: &str,
        start_ms: u64,
    ) -> Result<Box<dyn crate::asr::audio::PcmStream>, crate::asr::audio::AudioError> {
        use tokio::io::AsyncReadExt;
        let bytes = 70_000u64.saturating_sub(start_ms) * 16 * 4;
        Ok(Box::new(crate::asr::audio::ReaderStream(
            tokio::io::repeat(0).take(bytes),
        )))
    }
}

struct Rig {
    cache: Cache,
    log: Arc<Mutex<Vec<String>>>,
    /// The videos `info` was asked about, in order.
    infos: Arc<Mutex<Vec<String>>>,
    max_alive: Arc<AtomicUsize>,
    reached: mpsc::Receiver<usize>,
    _dir: tempfile::TempDir,
}

/// Deps whose engine answers `answer` requests and then hangs; videos are
/// named by their input ("vid1", "vid2").
fn rig(answer: usize) -> (Rig, impl Fn(PlayerHandle) -> Deps + Send + 'static) {
    let (rtx, reached) = mpsc::channel();
    let engine = Arc::new(ScriptEngine {
        calls: AtomicUsize::new(0),
        answer,
        reached: Mutex::new(rtx),
    });
    rig_engine(engine, 200, None, reached)
}

/// A rig whose engine answers one request per permit. `batch` is the
/// number of lines per request.
fn gate_rig(
    cues: usize,
    batch: usize,
) -> (
    Rig,
    Arc<GateEngine>,
    impl Fn(PlayerHandle) -> Deps + Send + 'static,
    mpsc::Receiver<usize>,
) {
    let (stx, started) = mpsc::channel();
    let engine = Arc::new(GateEngine {
        gate: Arc::new(tokio::sync::Semaphore::new(0)),
        calls: AtomicUsize::new(0),
        in_flight: AtomicUsize::new(0),
        max_in_flight: AtomicUsize::new(0),
        started: Mutex::new(stx),
        watch_dir: Mutex::new(None),
        dir_seen: Mutex::new(Vec::new()),
    });
    let (r, f) = rig_engine(engine.clone(), cues, Some(batch), mpsc::channel().1);
    (r, engine, f, started)
}

fn rig_engine(
    engine: Arc<dyn Engine>,
    cues: usize,
    batch: Option<usize>,
    reached: mpsc::Receiver<usize>,
) -> (Rig, impl Fn(PlayerHandle) -> Deps + Send + 'static) {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::new(dir.path().join("chevren").join("cache"));
    let log = Arc::new(Mutex::new(Vec::new()));
    let infos: Arc<Mutex<Vec<String>>> = Arc::default();
    let (alive, max_alive) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let config_path = dir.path().join("config.toml");
    if let Some(b) = batch {
        std::fs::write(
            &config_path,
            format!("batch_lines = {b}\nfirst_batch_lines = {b}\n"),
        )
        .unwrap();
    }
    let (c, l, m, i) = (cache.clone(), log.clone(), max_alive.clone(), infos.clone());
    let factory = move |_h: PlayerHandle| {
        let mut deps = Deps::real();
        deps.config_path = config_path.clone();
        deps.cache = c.clone();
        let i = i.clone();
        deps.info = Box::new(move |input| {
            // A watch link names its video by `v=`; anything else is the id.
            let id = input.rsplit('=').next().unwrap_or(input).to_string();
            i.lock().unwrap().push(id.clone());
            let v = info_of(&id, &["en"]);
            Box::pin(async move { Ok(v) })
        });
        let body = vtt(cues);
        deps.fetch = Box::new(move |_| {
            let b = body.clone();
            Box::pin(async move { Ok(b) })
        });
        deps.chain = Some(EngineChain::new(vec![Slot {
            engine: engine.clone(),
            model: "m".into(),
            key: "k".into(),
        }]));
        let (l, a, m) = (l.clone(), alive.clone(), m.clone());
        deps.player = Box::new(move |_, _, _, _, _| {
            let p = FakePlayer::new(&l, &a, &m);
            Box::pin(async move { Ok(Box::new(p) as Box<dyn SubPlayer>) })
        });
        deps
    };
    (
        Rig {
            cache,
            log,
            infos,
            max_alive,
            reached,
            _dir: dir,
        },
        factory,
    )
}

/// A context whose repaint requests land in the returned channel.
fn ctx_with_wakeups() -> (eframe::egui::Context, mpsc::Receiver<()>) {
    let ctx = eframe::egui::Context::default();
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    ctx.set_request_repaint_callback(move |_| {
        let _ = tx.lock().unwrap().send(());
    });
    (ctx, rx)
}

fn open(input: &str) -> Command {
    Command::Open {
        input: input.into(),
        from: None,
        to: None,
        pin_model: None,
        refresh: false,
        refresh_whisper: false,
        start_secs: 0,
    }
}

fn reached(rig: &Rig) -> usize {
    rig.reached.recv_timeout(PATIENCE).expect("engine reached")
}

#[test]
fn open_while_running_stops_previous_run() {
    let (rig, factory) = rig(0);
    let (ctx, wake) = ctx_with_wakeups();
    let ctx2 = ctx.clone();
    let s = Session::start(factory, ctx, false);
    s.send(open("vid1"));
    reached(&rig);
    s.send(open("vid2"));
    reached(&rig);
    s.flush();
    // The forwarder delivers the events a moment after the request.
    let mut seen = Vec::new();
    wait_for(&wake, &ctx2, || {
        seen.extend(s.poll());
        seen.iter()
            .any(|e| matches!(e, RunEvent::VideoInfo { video_id, .. } if video_id == "vid2"))
    });
    // The first run was gone (player dropped) before the second one started.
    assert_eq!(*rig.log.lock().unwrap(), ["new1", "drop1", "new2"]);
    assert_eq!(rig.max_alive.load(Ordering::SeqCst), 1);
    // Nothing of the first run is left after the second one's first event.
    let ids: Vec<String> = seen
        .into_iter()
        .filter_map(|e| match e {
            RunEvent::VideoInfo { video_id, .. } => Some(video_id),
            _ => None,
        })
        .collect();
    assert_eq!(ids, ["vid1", "vid2"]);
    assert!(!rig.cache.is_complete("vid1", "tr"));
    assert!(!rig.cache.is_complete("vid2", "tr"));
}

#[test]
fn close_does_not_write_done() {
    let (rig, factory) = rig(0);
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    s.send(open("vid1"));
    reached(&rig);
    s.send(Command::Close);
    s.flush();
    assert!(!rig.cache.is_complete("vid1", "tr"));
    assert_eq!(rig.log.lock().unwrap().last().unwrap(), "drop1");
    // Back to the launcher: the window's mpv is told to `stop`, not `quit`.
    let cmds = s.take_player_commands();
    assert!(
        cmds.iter().any(|c| matches!(c, PlayerCommand::Stop)),
        "{cmds:?}"
    );
}

#[test]
fn stop_keeps_translated_part() {
    let (rig, factory) = rig(1);
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    s.send(open("vid1"));
    // First batch is translated, the second hangs.
    assert_eq!(reached(&rig), 2);
    s.send(Command::Stop);
    s.flush();
    let srt = std::fs::read_to_string(rig.cache.srt_path("vid1", "tr")).unwrap();
    assert!(srt.contains("tr:line 0"), "{srt}");
    assert!(!rig.cache.is_complete("vid1", "tr"));
    assert_eq!(rig.log.lock().unwrap().last().unwrap(), "drop1");
    // Stop only ends the translation: the video is not told to stop.
    assert!(
        s.take_player_commands()
            .iter()
            .all(|c| !matches!(c, PlayerCommand::Stop))
    );
    let ev = s.poll();
    assert!(
        ev.iter()
            .any(|e| matches!(e, RunEvent::Translated { done, .. } if *done > 0)),
        "{ev:?}"
    );
}

#[test]
fn position_saved_on_close() {
    let (rig, factory) = rig(0);
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    s.send(open("vid1"));
    reached(&rig);
    s.set_playhead(s.playhead_generation(), Some(42));
    s.send(Command::Close);
    s.flush();
    assert_eq!(rig.cache.read_meta("vid1").unwrap().position_secs, 42);
}

#[test]
fn position_saved_on_quit() {
    let (rig, factory) = rig(0);
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    s.send(open("vid1"));
    reached(&rig);
    s.set_playhead(s.playhead_generation(), Some(33));
    // Closing the window: the session is dropped with the run still going.
    drop(s);
    assert_eq!(rig.cache.read_meta("vid1").unwrap().position_secs, 33);
    assert!(!rig.cache.is_complete("vid1", "tr"));
}

#[test]
fn stale_playhead_not_saved_for_new_video() {
    let (rig, factory) = rig(0);
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    s.send(open("vid1"));
    reached(&rig);
    s.flush();
    let old = s.playhead_generation();
    s.set_playhead(old, Some(100));
    s.send(open("vid2"));
    reached(&rig);
    s.flush();
    // The old file keeps reporting until the window loads the new one.
    assert_ne!(old, s.playhead_generation());
    s.set_playhead(old, Some(100));
    s.send(Command::Close);
    s.flush();
    assert_eq!(rig.cache.read_meta("vid2").unwrap().position_secs, 0);
}

#[test]
fn save_position_command_writes_the_given_second() {
    let (rig, factory) = rig(0);
    let (ctx, wake) = ctx_with_wakeups();
    let ctx2 = ctx.clone();
    let s = Session::start(factory, ctx, false);
    s.send(open("vid1"));
    reached(&rig);
    // The run's video is known once its VideoInfo has been forwarded.
    let mut seen = Vec::new();
    while !seen.iter().any(|e| matches!(e, RunEvent::VideoInfo { .. })) {
        wake.recv_timeout(PATIENCE).expect("video info");
        let _ = ctx2.run(Default::default(), |_| {});
        seen.extend(s.poll());
    }
    s.send(Command::SavePosition(7));
    s.flush();
    assert_eq!(rig.cache.read_meta("vid1").unwrap().position_secs, 7);
}

#[test]
fn stopped_runs_video_still_gets_its_position_on_close() {
    let (rig, factory) = rig(0);
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    s.send(open("vid1"));
    reached(&rig);
    s.send(Command::Stop);
    s.set_playhead(s.playhead_generation(), Some(9));
    s.send(Command::Close);
    s.flush();
    assert_eq!(rig.cache.read_meta("vid1").unwrap().position_secs, 9);
}

#[test]
fn whisper_answer_reaches_the_waiting_run() {
    let (rig, factory) = rig(0);
    let (answered_tx, answered) = mpsc::channel();
    let answered_tx = Arc::new(Mutex::new(answered_tx));
    let factory = move |h: PlayerHandle| {
        let mut deps = factory(h);
        // No captions: the run needs the speech model.
        deps.info = Box::new(|input| {
            let v = info_of(input, &[]);
            Box::pin(async move { Ok(v) })
        });
        deps.spawner = Box::new(|| Box::new(SilentSpawner));
        let tx = answered_tx.clone();
        deps.transcriber = Box::new(move |_, mut answer| {
            let tx = tx.clone();
            Box::pin(async move {
                let yes = answer.confirm_download("tiny", 78, "?").await;
                let _ = tx.lock().unwrap().send(yes);
                Err(crate::app::AppError::Model(
                    crate::asr::model::ModelError::Missing("tiny".into()),
                ))
            })
        });
        deps
    };
    let (ctx, wake) = ctx_with_wakeups();
    let ctx2 = ctx.clone();
    let s = Session::start(factory, ctx, false);
    s.send(open("vid1"));
    let mut seen = Vec::new();
    while !seen
        .iter()
        .any(|e| matches!(e, RunEvent::WhisperMissing { .. }))
    {
        wake.recv_timeout(PATIENCE).expect("whisper question");
        // egui coalesces repaint requests until a frame has run.
        let _ = ctx2.run(Default::default(), |_| {});
        seen.extend(s.poll());
    }
    s.send(Command::AnswerWhisper(true));
    assert!(answered.recv_timeout(PATIENCE).unwrap());
    drop(rig);
}

#[tokio::test(start_paused = true)]
async fn position_is_saved_every_ten_seconds_while_playing() {
    let (rig, factory) = rig(0);
    let (ptx, _prx) = mpsc::channel();
    let playhead = Arc::new(Playhead::default());
    let handle = PlayerHandle {
        tx: ptx,
        ctx: eframe::egui::Context::default(),
        playhead: playhead.clone(),
        sink: Sink {
            events: Arc::default(),
            ctx: eframe::egui::Context::default(),
        },
    };
    let deps = factory(handle.clone());
    let sink = Sink {
        events: Arc::default(),
        ctx: eframe::egui::Context::default(),
    };
    let (tx, rx) = tmpsc::unbounded_channel();
    let actor = tokio::spawn(actor_main(rx, deps, handle, sink, false, Shared::default()));
    tx.send(Msg::Cmd(open("vid1"))).unwrap();
    let mut n = 0;
    while rig.reached.try_recv().is_err() {
        tokio::task::yield_now().await;
        n += 1;
        assert!(n < 10_000, "run never reached the engine");
    }
    playhead.set(playhead.generation(), Some(5));
    tokio::time::advance(POSITION_SAVE_EVERY).await;
    let saved = |want: u64| {
        let c = rig.cache.clone();
        async move {
            for _ in 0..10_000 {
                if c.read_meta("vid1").is_some_and(|m| m.position_secs == want) {
                    return true;
                }
                tokio::task::yield_now().await;
            }
            false
        }
    };
    assert!(saved(5).await, "first tick did not save");
    playhead.set(playhead.generation(), Some(15));
    tokio::time::advance(POSITION_SAVE_EVERY).await;
    assert!(saved(15).await, "second tick did not save");
    tx.send(Msg::Quit).unwrap();
    actor.await.unwrap();
}

// ---- load gate and the embedded player closure (ruling R6) ----

#[test]
fn gate_ignores_the_previous_files_end() {
    let gate = LoadGate::default();
    let (tx, mut rx) = oneshot::channel();
    gate.arm(tx);
    gate.on_end_file(); // the old file ends before the new one starts
    assert!(rx.try_recv().is_err());
    gate.on_start_file();
    gate.on_file_loaded();
    assert!(rx.try_recv().is_ok());
}

#[test]
fn gate_fails_the_wait_when_the_new_file_fails() {
    let gate = LoadGate::default();
    let (tx, mut rx) = oneshot::channel();
    gate.arm(tx);
    gate.on_start_file();
    gate.on_end_file(); // the new file itself ended without loading
    assert!(matches!(
        rx.try_recv(),
        Err(oneshot::error::TryRecvError::Closed)
    ));
}

#[test]
fn gate_flags_only_a_load_that_ended_in_error() {
    let flagged = |end: fn(&LoadGate)| {
        let gate = LoadGate::default();
        let (tx, _rx) = oneshot::channel();
        let failed = Arc::new(AtomicBool::new(false));
        gate.arm_flagged(tx, failed.clone());
        gate.on_start_file();
        end(&gate);
        failed.load(Ordering::Acquire)
    };
    assert!(flagged(LoadGate::on_end_file_error));
    assert!(!flagged(LoadGate::on_end_file));
    // The previous file's error, before the new start, says nothing.
    let gate = LoadGate::default();
    let (tx, _rx) = oneshot::channel();
    let failed = Arc::new(AtomicBool::new(false));
    gate.arm_flagged(tx, failed.clone());
    gate.on_end_file_error();
    assert!(!failed.load(Ordering::Acquire));
}

#[test]
fn gate_needs_the_start_before_loaded() {
    let gate = LoadGate::default();
    let (tx, mut rx) = oneshot::channel();
    gate.arm(tx);
    gate.on_file_loaded(); // a leftover event of the old file
    assert!(rx.try_recv().is_err());
}

fn fake_attach(log: Arc<Mutex<Vec<String>>>) -> AttachFn {
    Arc::new(move |_, _, _| {
        log.lock().unwrap().push("attach".into());
        let alive = Arc::new(AtomicUsize::new(0));
        let p = FakePlayer::new(&Arc::default(), &alive, &Arc::default());
        Box::pin(async move { Ok(Box::new(p) as Box<dyn SubPlayer>) })
    })
}

#[tokio::test]
async fn stale_end_file_before_file_loaded_does_not_reach_the_new_run() {
    let (ptx, prx) = mpsc::channel();
    let handle = PlayerHandle {
        tx: ptx,
        ctx: eframe::egui::Context::default(),
        playhead: Arc::default(),
        sink: Sink {
            events: Arc::default(),
            ctx: eframe::egui::Context::default(),
        },
    };
    let attached = Arc::new(Mutex::new(Vec::new()));
    let player = embedded_player(
        handle,
        PathBuf::from("/nonexistent/mpv-gui.sock"),
        fake_attach(attached.clone()),
    );
    let style = SubtitleStyle::default();
    let mut fut = player("u", Path::new("/x"), &style, 30, Path::new("/o"));
    // The run asked the window to load the file, with the start offset.
    assert!(futures::poll!(fut.as_mut()).is_pending());
    let PlayerCommand::Load(req) = prx.try_recv().unwrap() else {
        panic!("expected a load request");
    };
    assert_eq!(req.media, "u");
    assert!(req.options.contains(&("start".into(), "30".into())));
    // The window side: the old file's end-file arrives first.
    let gate = LoadGate::default();
    gate.arm(req.loaded);
    gate.on_end_file();
    assert!(futures::poll!(fut.as_mut()).is_pending());
    assert!(
        attached.lock().unwrap().is_empty(),
        "attached before the new file loaded"
    );
    gate.on_start_file();
    gate.on_file_loaded();
    assert!(fut.await.is_ok());
    assert_eq!(*attached.lock().unwrap(), ["attach"]);
}

#[tokio::test]
async fn abandoned_load_fails_the_player_without_attaching() {
    let (ptx, prx) = mpsc::channel();
    let handle = PlayerHandle {
        tx: ptx,
        ctx: eframe::egui::Context::default(),
        playhead: Arc::default(),
        sink: Sink {
            events: Arc::default(),
            ctx: eframe::egui::Context::default(),
        },
    };
    let attached = Arc::new(Mutex::new(Vec::new()));
    let player = embedded_player(handle, PathBuf::new(), fake_attach(attached.clone()));
    let fut = player(
        "u",
        Path::new("/x"),
        &SubtitleStyle::default(),
        0,
        Path::new("/o"),
    );
    let task = tokio::spawn(fut);
    // Nobody ever loads it: the window dropped the request.
    let mut n = 0;
    let req = loop {
        match prx.try_recv() {
            Ok(r) => break r,
            Err(_) => tokio::task::yield_now().await,
        }
        n += 1;
        assert!(n < 10_000);
    };
    drop(req);
    assert!(task.await.unwrap().is_err());
    assert!(attached.lock().unwrap().is_empty());
}

#[test]
fn gui_socket_lives_under_the_runtime_dir_or_the_cache() {
    use std::ffi::OsString;
    let cache = Path::new("/cache");
    assert_eq!(
        socket_in(Some(OsString::from("/run/user/1")), cache),
        Path::new("/run/user/1/chevren/mpv-gui.sock")
    );
    for unset in [None, Some(OsString::new())] {
        assert_eq!(
            socket_in(unset, cache),
            Path::new("/cache/chevren/mpv-gui.sock")
        );
    }
}

#[test]
fn closing_does_not_wait_for_blocking_work() {
    // Whisper inference is a blocking task that cannot be cancelled.
    let (rig, factory) = rig(0);
    let (started_tx, started) = mpsc::channel();
    let (release_tx, release) = mpsc::channel::<()>();
    let release = Arc::new(Mutex::new(release));
    let factory = move |h: PlayerHandle| {
        let mut deps = factory(h);
        let (st, rel) = (Mutex::new(started_tx.clone()), release.clone());
        deps.info = Box::new(move |input| {
            let v = info_of(input, &["en"]);
            let (st, rel) = (st.lock().unwrap().clone(), rel.clone());
            Box::pin(async move {
                tokio::task::spawn_blocking(move || {
                    let _ = st.send(());
                    let _ = rel.lock().unwrap().recv();
                });
                Ok(v)
            })
        });
        deps
    };
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    s.send(open("vid1"));
    started.recv_timeout(PATIENCE).expect("blocking task");
    let t0 = std::time::Instant::now();
    drop(s);
    // The blocked task is still parked: the drop returned anyway.
    assert!(t0.elapsed() < Duration::from_secs(10), "{:?}", t0.elapsed());
    drop(release_tx);
    drop(rig);
}

#[test]
fn restore_prev_swaps_files_after_the_old_run_is_gone() {
    let (rig, factory) = rig(1);
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    s.send(open("vid1"));
    assert_eq!(reached(&rig), 2);
    // An earlier translation waits next to the one being written.
    let dir = rig.cache.video_dir_of("vid1");
    std::fs::write(dir.join("tr.prev.srt"), "PREV\n").unwrap();
    s.send(Command::RestorePrev {
        input: "vid1".into(),
        video_id: "vid1".into(),
        lang: "tr".into(),
        from: None,
        pin_model: Some("m".into()),
        start_secs: 0,
    });
    s.flush();
    // The swap happened: the old text sits in `.prev`, the earlier one is current.
    let prev = std::fs::read_to_string(dir.join("tr.prev.srt")).unwrap();
    assert!(prev.contains("tr:line 0"), "{prev}");
    // The first run was dropped before the restore, the second one started.
    let log = rig.log.lock().unwrap().clone();
    assert_eq!(&log[..2], ["new1", "drop1"], "{log:?}");
}

#[test]
fn run_without_playback_translates_and_finishes_without_a_player() {
    // Windows: no embedded player, so the run only translates.
    let (rig, factory) = rig(1000);
    let (ctx, wake) = ctx_with_wakeups();
    let ctx2 = ctx.clone();
    let s = Session::start(factory, ctx, true);
    s.send(open("vid1"));
    let mut seen = Vec::new();
    while !seen.iter().any(|e| matches!(e, RunEvent::Finished(_))) {
        wake.recv_timeout(PATIENCE).expect("run finishes");
        let _ = ctx2.run(Default::default(), |_| {});
        seen.extend(s.poll());
    }
    assert!(
        !seen.iter().any(|e| matches!(e, RunEvent::Error { .. })),
        "{seen:?}"
    );
    assert!(rig.log.lock().unwrap().is_empty());
    assert!(s.take_player_commands().is_empty());
    assert!(rig.cache.is_complete("vid1", "tr"));
}

#[test]
fn opening_another_video_keeps_the_old_ones_position() {
    let (rig, factory) = rig(0);
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    s.send(open("vid1"));
    reached(&rig);
    s.set_playhead(s.playhead_generation(), Some(57));
    s.send(open("vid2"));
    s.flush();
    assert_eq!(rig.cache.read_meta("vid1").unwrap().position_secs, 57);
}

// ---- background translation (Plan 5b, task 6) ----

use crate::cache::{JobMeta, JobState};

const A: &str = "aaaaaaaaaaa";
const B: &str = "bbbbbbbbbbb";
const C: &str = "ccccccccccc";

/// A video of the cache with a job, as an earlier session left it.
fn seed(cache: &Cache, id: &str, state: JobState, seq: i64) {
    let source = crate::link::watch_url(id);
    cache.write_meta(id, "t", &source, "tr", None).unwrap();
    cache
        .set_job(
            id,
            Some(JobMeta {
                state,
                lang: "tr".into(),
                from: None,
                pin_model: None,
                seq,
                error: None,
            }),
        )
        .unwrap();
}

fn started(rx: &mpsc::Receiver<usize>) -> usize {
    rx.recv_timeout(PATIENCE).expect("engine request")
}

/// Waits for the session's repaint requests until `cond` holds.
fn wait_for(
    wake: &mpsc::Receiver<()>,
    ctx: &eframe::egui::Context,
    mut cond: impl FnMut() -> bool,
) {
    while !cond() {
        wake.recv_timeout(PATIENCE)
            .expect("the condition never held");
        // egui coalesces repaint requests until a frame has run.
        let _ = ctx.run(Default::default(), |_| {});
    }
}

fn state_of(s: &Session, id: &str) -> Option<JobState> {
    s.jobs().iter().find(|j| j.video_id == id).map(|j| j.state)
}

/// `(start_ms, end_ms, text)` of every cue of an SRT.
fn srt_cues(srt: &str) -> Vec<(u64, u64, String)> {
    let ms = |t: &str| {
        let (hms, ms) = t.split_once(',').unwrap();
        let mut p = hms.split(':').map(|x| x.parse::<u64>().unwrap());
        let (h, m, s) = (p.next().unwrap(), p.next().unwrap(), p.next().unwrap());
        ((h * 60 + m) * 60 + s) * 1000 + ms.parse::<u64>().unwrap()
    };
    srt.replace("\r\n", "\n")
        .split("\n\n")
        .filter(|b| !b.trim().is_empty())
        .map(|b| {
            let mut l = b.lines();
            l.next();
            let (a, z) = l.next().unwrap().split_once(" --> ").unwrap();
            (ms(a.trim()), ms(z.trim()), l.collect::<Vec<_>>().join("\n"))
        })
        .collect()
}

#[test]
fn close_hands_off_to_background_without_losing_cues() {
    let (rig, engine, factory, started_rx) = gate_rig(6, 3);
    let (ctx, wake) = ctx_with_wakeups();
    let ctx2 = ctx.clone();
    let s = Session::start(factory, ctx, false);
    s.send(open("vid1"));
    assert_eq!(started(&started_rx), 1);
    engine.gate.add_permits(1);
    // The first three lines are published; the next request is asked.
    assert_eq!(started(&started_rx), 2);
    let mut seen = Vec::new();
    wait_for(&wake, &ctx2, || {
        seen.extend(s.poll());
        seen.iter()
            .any(|e| matches!(e, RunEvent::Translated { done, .. } if *done > 0))
    });
    let before = std::fs::read_to_string(rig.cache.srt_path("vid1", "tr")).unwrap();
    let kept = srt_cues(&before);
    assert!(!kept.is_empty() && kept.len() < 6, "{before}");
    s.send(Command::Close);
    s.flush();
    // The run goes on without the player: same video, same cache.
    assert_eq!(started(&started_rx), 3);
    assert_eq!(state_of(&s, "vid1"), Some(JobState::Running));
    assert_eq!(*rig.log.lock().unwrap(), ["new1", "drop1"]);
    assert_eq!(engine.max_in_flight.load(Ordering::SeqCst), 1);
    assert_eq!(
        std::fs::read_to_string(rig.cache.srt_path("vid1", "tr")).unwrap(),
        before
    );
    engine.gate.add_permits(100);
    wait_for(&wake, &ctx2, || s.jobs().is_empty());
    assert!(rig.cache.is_complete("vid1", "tr"));
    // Every source cue is in exactly one output event, in order, inside
    // its own time span; what was published before the hand-off is intact.
    let all = srt_cues(&std::fs::read_to_string(rig.cache.srt_path("vid1", "tr")).unwrap());
    assert_eq!(&all[..kept.len()], &kept[..]);
    assert_eq!(all.len(), 6, "{all:?}");
    for (i, (start, end, text)) in all.iter().enumerate() {
        let (src_start, src_end) = (i as u64 * 2000, i as u64 * 2000 + 1500);
        assert_eq!(text, &format!("tr:line {i}"));
        assert!(*start >= src_start && *end <= src_end, "{all:?}");
    }
    assert!(rig.cache.read_meta("vid1").unwrap().job.is_none());
    // Lines 0-2, the cut-off lines 3-5, and the same lines 3-5 on resume:
    // a run that ignored the cache would have asked for 0-2 again.
    assert_eq!(engine.calls.load(Ordering::SeqCst), 3);
}

#[test]
fn close_of_complete_video_starts_nothing() {
    let (rig, engine, factory, started_rx) = gate_rig(6, 100);
    let (ctx, wake) = ctx_with_wakeups();
    let ctx2 = ctx.clone();
    engine.gate.add_permits(100);
    let s = Session::start(factory, ctx, false);
    s.send(open("vid1"));
    assert_eq!(started(&started_rx), 1);
    wait_for(&wake, &ctx2, || {
        s.poll();
        rig.cache.is_complete("vid1", "tr")
    });
    let calls = engine.calls.load(Ordering::SeqCst);
    s.send(Command::Close);
    s.flush();
    assert!(s.jobs().is_empty());
    assert_eq!(engine.calls.load(Ordering::SeqCst), calls);
    assert!(rig.cache.read_meta("vid1").unwrap().job.is_none());
    assert_eq!(*rig.log.lock().unwrap(), ["new1", "drop1"]);
    assert_eq!(*rig.infos.lock().unwrap(), ["vid1"]);
}

#[test]
fn open_while_background_queues_it() {
    let (rig, engine, factory, started_rx) = gate_rig(6, 100);
    seed(&rig.cache, A, JobState::Running, 0);
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    assert_eq!(started(&started_rx), 1);
    s.send(open(B));
    assert_eq!(started(&started_rx), 2);
    s.flush();
    assert_eq!(state_of(&s, A), Some(JobState::Queued));
    assert_eq!(state_of(&s, B), Some(JobState::Running));
    assert_eq!(
        rig.cache.read_meta(A).unwrap().job.unwrap().state,
        JobState::Queued
    );
    // The background run was gone before the watched one asked anything.
    assert_eq!(engine.max_in_flight.load(Ordering::SeqCst), 1);
    assert_eq!(*rig.log.lock().unwrap(), ["new1"]);
}

#[test]
fn open_video_running_in_background_takes_it_over() {
    let (rig, engine, factory, started_rx) = gate_rig(6, 100);
    seed(&rig.cache, A, JobState::Running, 0);
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    assert_eq!(started(&started_rx), 1);
    s.send(open(&crate::link::watch_url(A)));
    assert_eq!(started(&started_rx), 2);
    s.flush();
    // One job, one run, and it now has the player.
    assert_eq!(s.jobs().len(), 1);
    assert_eq!(state_of(&s, A), Some(JobState::Running));
    assert_eq!(engine.max_in_flight.load(Ordering::SeqCst), 1);
    assert_eq!(*rig.log.lock().unwrap(), ["new1"]);
}

#[test]
fn pause_resume_cancel_drive_runs() {
    let (rig, engine, factory, started_rx) = gate_rig(6, 100);
    seed(&rig.cache, A, JobState::Queued, 0);
    seed(&rig.cache, B, JobState::Queued, 1);
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    assert_eq!(started(&started_rx), 1);
    s.send(Command::Pause(A.into()));
    assert_eq!(started(&started_rx), 2);
    s.flush();
    assert_eq!(state_of(&s, A), Some(JobState::Paused));
    assert_eq!(state_of(&s, B), Some(JobState::Running));
    assert_eq!(engine.in_flight.load(Ordering::SeqCst), 1);
    s.send(Command::Resume(A.into()));
    s.flush();
    assert_eq!(state_of(&s, A), Some(JobState::Queued));
    assert_eq!(state_of(&s, B), Some(JobState::Running));
    s.send(Command::Cancel(B.into()));
    assert_eq!(started(&started_rx), 3);
    s.flush();
    assert_eq!(state_of(&s, B), Some(JobState::Cancelled));
    assert_eq!(state_of(&s, A), Some(JobState::Running));
    s.send(Command::Cancel(A.into()));
    s.flush();
    assert_eq!(state_of(&s, A), Some(JobState::Cancelled));
    assert_eq!(engine.in_flight.load(Ordering::SeqCst), 0);
    assert_eq!(engine.calls.load(Ordering::SeqCst), 3);
    assert_eq!(
        rig.cache.read_meta(A).unwrap().job.unwrap().state,
        JobState::Cancelled
    );
    // A cancelled job comes back at the back of the queue.
    s.send(Command::Resume(B.into()));
    assert_eq!(started(&started_rx), 4);
    s.flush();
    assert_eq!(state_of(&s, B), Some(JobState::Running));
}

#[test]
fn player_stop_pauses_watched_job() {
    let (rig, engine, factory, started_rx) = gate_rig(6, 100);
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    s.send(open("vid1"));
    assert_eq!(started(&started_rx), 1);
    s.send(Command::Stop);
    s.flush();
    assert_eq!(state_of(&s, "vid1"), Some(JobState::Paused));
    assert_eq!(rig.log.lock().unwrap().last().unwrap(), "drop1");
    assert_eq!(engine.in_flight.load(Ordering::SeqCst), 0);
    assert_eq!(
        rig.cache.read_meta("vid1").unwrap().job.unwrap().state,
        JobState::Paused
    );
    // Leaving the player does not wake a paused job.
    s.send(Command::Close);
    s.flush();
    assert_eq!(state_of(&s, "vid1"), Some(JobState::Paused));
    assert_eq!(engine.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn delete_stops_running_job_first() {
    let (rig, engine, factory, started_rx) = gate_rig(6, 100);
    seed(&rig.cache, A, JobState::Running, 0);
    seed(&rig.cache, B, JobState::Queued, 1);
    *engine.watch_dir.lock().unwrap() = Some(rig.cache.video_dir_of(A));
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    assert_eq!(started(&started_rx), 1);
    s.send(Command::Delete(A.into()));
    // The next job goes on only after the folder is gone.
    assert_eq!(started(&started_rx), 2);
    s.flush();
    assert_eq!(s.take_deleted(), [(A.to_string(), true)]);
    assert!(!rig.cache.video_dir_of(A).exists());
    // A's folder existed when its own request started, and was already
    // gone when B's started.
    assert_eq!(*engine.dir_seen.lock().unwrap(), [true, false]);
    assert_eq!(engine.in_flight.load(Ordering::SeqCst), 1);
    assert_eq!(engine.max_in_flight.load(Ordering::SeqCst), 1);
    assert_eq!(s.jobs().len(), 1);
    assert_eq!(state_of(&s, B), Some(JobState::Running));
}

#[test]
fn delete_langs_drops_the_language_but_not_the_video() {
    let (rig, engine, factory, started_rx) = gate_rig(6, 100);
    seed(&rig.cache, A, JobState::Running, 0);
    std::fs::write(
        rig.cache.srt_path(A, "tr"),
        "1\n00:00:00,000 --> 00:00:01,000\nx\n",
    )
    .unwrap();
    std::fs::write(
        rig.cache.srt_path(A, "de"),
        "1\n00:00:00,000 --> 00:00:01,000\ny\n",
    )
    .unwrap();
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    assert_eq!(started(&started_rx), 1);
    s.send(Command::DeleteLangs {
        id: A.into(),
        langs: vec!["tr".into()],
    });
    s.flush();
    assert_eq!(s.take_deleted(), [(A.to_string(), true)]);
    // The run stopped, the job (it translated "tr") went with its language;
    // the folder and the other language stay.
    assert!(rig.cache.video_dir_of(A).is_dir());
    assert!(!rig.cache.srt_path(A, "tr").exists());
    assert!(rig.cache.srt_path(A, "de").exists());
    assert!(s.jobs().is_empty());
    // A language that is not there is reported, not ignored.
    s.send(Command::DeleteLangs {
        id: A.into(),
        langs: vec!["tr".into()],
    });
    s.flush();
    assert_eq!(s.take_deleted(), [(A.to_string(), false)]);
    drop(engine);
}

#[test]
fn delete_seen_removes_the_video_only_when_nothing_new_appeared() {
    let (rig, _engine, factory, _started_rx) = gate_rig(6, 100);
    let srt = "1\n00:00:00,000 --> 00:00:01,000\nx\n";
    for id in [A, B] {
        seed(&rig.cache, id, JobState::Cancelled, 0);
        std::fs::write(rig.cache.srt_path(id, "tr"), srt).unwrap();
    }
    // A language the dialog never showed lands next to B's "tr".
    std::fs::write(rig.cache.srt_path(B, "de"), srt).unwrap();
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    s.send(Command::DeleteSeen {
        id: A.into(),
        langs: vec!["tr".into()],
    });
    s.send(Command::DeleteSeen {
        id: B.into(),
        langs: vec!["tr".into()],
    });
    s.flush();
    assert!(!rig.cache.video_dir_of(A).exists());
    assert!(rig.cache.video_dir_of(B).is_dir());
    assert!(!rig.cache.srt_path(B, "tr").exists());
    assert!(rig.cache.srt_path(B, "de").exists());
}

#[test]
fn background_whisper_missing_fails_job() {
    let (rig, factory) = rig(0);
    let (answered_tx, answered) = mpsc::channel();
    let answered_tx = Arc::new(Mutex::new(answered_tx));
    let factory = move |h: PlayerHandle| {
        let mut deps = factory(h);
        deps.info = Box::new(|input| {
            let v = info_of(input.rsplit('=').next().unwrap(), &[]);
            Box::pin(async move { Ok(v) })
        });
        deps.spawner = Box::new(|| Box::new(SilentSpawner));
        let tx = answered_tx.clone();
        deps.transcriber = Box::new(move |_, mut answer| {
            let tx = tx.clone();
            Box::pin(async move {
                let yes = answer.confirm_download("tiny", 78, "?").await;
                let _ = tx.lock().unwrap().send(yes);
                Err(crate::app::AppError::Model(
                    crate::asr::model::ModelError::Missing("tiny".into()),
                ))
            })
        });
        deps
    };
    seed(&rig.cache, A, JobState::Running, 0);
    let (ctx, wake) = ctx_with_wakeups();
    let ctx2 = ctx.clone();
    let s = Session::start(factory, ctx, false);
    wait_for(&wake, &ctx2, || state_of(&s, A) == Some(JobState::Failed));
    // The question was answered "no", with no model downloaded.
    assert!(!answered.recv_timeout(PATIENCE).unwrap());
    let job = s.jobs().into_iter().find(|j| j.video_id == A).unwrap();
    assert_eq!(
        job.error.as_deref(),
        Some(text::tx().job_err_whisper_missing)
    );
    assert_eq!(
        rig.cache
            .read_meta(A)
            .unwrap()
            .job
            .unwrap()
            .error
            .as_deref(),
        Some("Konuşma tanıma modeli yok")
    );
    assert!(s.poll().is_empty());
}

#[test]
fn startup_resumes_in_order_one_at_a_time() {
    let (rig, engine, factory, started_rx) = gate_rig(4, 100);
    // Two jobs were running when the last session died.
    seed(&rig.cache, C, JobState::Queued, 9);
    seed(&rig.cache, A, JobState::Running, 5);
    seed(&rig.cache, B, JobState::Running, 2);
    let (ctx, wake) = ctx_with_wakeups();
    let ctx2 = ctx.clone();
    let s = Session::start(factory, ctx, false);
    assert_eq!(started(&started_rx), 1);
    s.flush();
    assert_eq!(*rig.infos.lock().unwrap(), [B]);
    assert_eq!(state_of(&s, B), Some(JobState::Running));
    assert_eq!(state_of(&s, A), Some(JobState::Queued));
    for (n, (done, next)) in [(B, A), (A, C)].into_iter().enumerate() {
        engine.gate.add_permits(1);
        assert_eq!(started(&started_rx), n + 2);
        // The actor has finished moving on once it answers.
        s.flush();
        assert!(rig.cache.is_complete(done, "tr"));
        assert_eq!(rig.infos.lock().unwrap().last().unwrap(), next);
        assert_eq!(state_of(&s, done), None);
    }
    engine.gate.add_permits(1);
    wait_for(&wake, &ctx2, || s.jobs().is_empty());
    assert_eq!(*rig.infos.lock().unwrap(), [B, A, C]);
    assert_eq!(engine.max_in_flight.load(Ordering::SeqCst), 1);
}

#[test]
fn startup_drops_jobs_of_complete_videos() {
    let (rig, engine, factory, started_rx) = gate_rig(4, 100);
    seed(&rig.cache, A, JobState::Queued, 1);
    rig.cache.mark_complete(A, "tr").unwrap();
    seed(&rig.cache, B, JobState::Running, 2);
    let (ctx, _wake) = ctx_with_wakeups();
    let s = Session::start(factory, ctx, false);
    assert_eq!(started(&started_rx), 1);
    s.flush();
    // The complete one neither runs nor waits; its meta job is cleared.
    assert_eq!(*rig.infos.lock().unwrap(), [B]);
    assert_eq!(state_of(&s, A), None);
    assert!(rig.cache.read_meta(A).unwrap().job.is_none());
    engine.gate.add_permits(100);
}

#[test]
fn background_events_do_not_reach_player_sink() {
    let (rig, engine, factory, _started) = gate_rig(6, 3);
    engine.gate.add_permits(100);
    seed(&rig.cache, A, JobState::Running, 0);
    let (ctx, wake) = ctx_with_wakeups();
    let ctx2 = ctx.clone();
    let s = Session::start(factory, ctx, false);
    wait_for(&wake, &ctx2, || {
        rig.cache.is_complete(A, "tr") && s.jobs().is_empty()
    });
    s.flush();
    // Not a stage, not a translated range, not the finish.
    assert!(s.poll().is_empty());
    assert!(s.take_player_commands().is_empty());
}

#[tokio::test(start_paused = true)]
async fn coverage_written_throttled_and_final() {
    let (rig, engine, factory, _started) = gate_rig(6, 2);
    seed(&rig.cache, A, JobState::Running, 0);
    let (ptx, _prx) = mpsc::channel();
    let ctx = eframe::egui::Context::default();
    let sink = Sink {
        events: Arc::default(),
        ctx: ctx.clone(),
    };
    let handle = PlayerHandle {
        tx: ptx,
        ctx,
        playhead: Arc::default(),
        sink: sink.clone(),
    };
    let deps = factory(handle.clone());
    let (tx, rx) = tmpsc::unbounded_channel();
    let actor = tokio::spawn(actor_main(rx, deps, handle, sink, false, Shared::default()));
    let covered = || {
        rig.cache
            .read_meta(A)
            .unwrap()
            .covered_secs
            .get("tr")
            .copied()
    };
    let until = |what: &'static str, mut cond: Box<dyn FnMut() -> bool>| async move {
        for _ in 0..10_000 {
            if cond() {
                return;
            }
            tokio::task::yield_now().await;
        }
        panic!("never happened: {what}");
    };
    let calls_reach = |n: usize| {
        let e = engine.clone();
        Box::new(move || e.calls.load(Ordering::SeqCst) >= n) as Box<dyn FnMut() -> bool>
    };
    until("first request", calls_reach(1)).await;
    // Two lines are published, and nothing is written yet.
    engine.gate.add_permits(1);
    let calls = || engine.calls.load(Ordering::SeqCst);
    until("second request", calls_reach(2)).await;
    for _ in 0..200 {
        tokio::task::yield_now().await;
    }
    assert_eq!(covered(), None);
    // The throttle lets one write through.
    tokio::time::advance(COVERAGE_SAVE_EVERY).await;
    until(
        "first write",
        Box::new({
            let c = rig.cache.clone();
            move || c.read_meta(A).unwrap().covered_secs.contains_key("tr")
        }),
    )
    .await;
    assert_eq!(covered(), Some(3));
    // More text arrives, and no time passes: the value stays.
    engine.gate.add_permits(1);
    until("third request", calls_reach(3)).await;
    for _ in 0..200 {
        tokio::task::yield_now().await;
    }
    assert_eq!(covered(), Some(3));
    assert_eq!(calls(), 3);
    // The job ends: the last value is written at once.
    engine.gate.add_permits(1);
    until(
        "job done",
        Box::new({
            let c = rig.cache.clone();
            move || c.read_meta(A).unwrap().job.is_none()
        }),
    )
    .await;
    assert_eq!(covered(), Some(11));
    tx.send(Msg::Quit).unwrap();
    actor.await.unwrap();
}

// ---- fix round F2: close, unfinished runs, clear cache ----

use crate::source::SourceError;

/// An actor driven by hand: no select loop, so a test decides when a run's
/// own end (`Ended`) is heard, as the order of the real loop is a race.
fn actor_with(
    factory: impl Fn(PlayerHandle) -> Deps,
) -> (
    Actor,
    tmpsc::UnboundedReceiver<Ended>,
    mpsc::Receiver<PlayerCommand>,
) {
    let (ptx, prx) = mpsc::channel();
    let ctx = eframe::egui::Context::default();
    let sink = Sink {
        events: Arc::default(),
        ctx: ctx.clone(),
    };
    let handle = PlayerHandle {
        tx: ptx,
        ctx,
        playhead: Arc::default(),
        sink: sink.clone(),
    };
    let mut deps = factory(handle.clone());
    let run_tx: Arc<Mutex<Option<crate::events::EventTx>>> = Arc::default();
    let pending = crate::events::PendingReply::default();
    let (slot, pend) = (run_tx.clone(), pending.clone());
    deps.answer = Box::new(move || {
        let tx = slot.lock().unwrap().clone();
        Box::new(crate::events::EventAnswer::new(tx, pend.clone()))
    });
    let (ended_tx, ended_rx) = tmpsc::unbounded_channel();
    let actor = Actor {
        deps: Arc::new(deps),
        handle,
        sink,
        shared: Shared::default(),
        run_tx,
        pending,
        active: None,
        run_seq: 0,
        ended_tx,
        queue: Queue::default(),
        unsaved: Vec::new(),
        watched: None,
        views: Vec::new(),
        no_play: false,
        refresh_once: Default::default(),
    };
    (actor, ended_rx, prx)
}

/// An engine that refuses every request: the lines stay untranslated.
struct Refusing;

#[async_trait::async_trait]
impl Engine for Refusing {
    async fn complete(&self, _m: &str, _k: &str, _p: &str) -> Result<String, EngineError> {
        Err(EngineError::RateLimitedDay)
    }
}

/// A player whose window is closed at once.
struct ClosedPlayer;

#[async_trait::async_trait]
impl SubPlayer for ClosedPlayer {
    async fn add_sub(&mut self, _p: &Path) -> Result<(), PlayerError> {
        Ok(())
    }
    async fn reload_sub(&mut self) -> Result<(), PlayerError> {
        Ok(())
    }
    async fn wait(&mut self) {}
}

/// Deps whose video info always fails; the calls are counted.
fn failing_info(
    factory: impl Fn(PlayerHandle) -> Deps,
    calls: Arc<AtomicUsize>,
) -> impl Fn(PlayerHandle) -> Deps {
    move |h| {
        let mut deps = factory(h);
        let calls = calls.clone();
        deps.info = Box::new(move |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Err(SourceError::YtDlpFailed("boom".into())) })
        });
        deps
    }
}

#[tokio::test]
async fn close_after_error_does_not_restart_video() {
    let (rig, factory) = rig(0);
    let calls = Arc::new(AtomicUsize::new(0));
    let (mut actor, mut ended, _prx) = actor_with(failing_info(factory, calls.clone()));
    actor.command(open("vid1")).await;
    // The run failed; the actor has not heard of it yet (the window's
    // `Close` got there first).
    let e = ended.recv().await.unwrap();
    assert_eq!(e.end, End::Failed);
    actor.command(Command::Close).await;
    assert!(actor.active.is_none(), "the failed video was started again");
    assert!(actor.queue.get("vid1").is_none());
    assert!(actor.unsaved.is_empty());
    // The late message of the stopped run changes nothing.
    actor.run_ended(e).await;
    assert!(actor.active.is_none());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    drop(rig);
}

#[tokio::test]
async fn failed_job_without_meta_is_dropped_from_the_queue() {
    let (rig, factory) = rig(0);
    let calls = Arc::new(AtomicUsize::new(0));
    let (mut actor, mut ended, _prx) = actor_with(failing_info(factory, calls));
    actor.command(open("vid1")).await;
    let e = ended.recv().await.unwrap();
    actor.run_ended(e).await;
    // No `meta.json`: no card, nowhere to save, nothing to retry every 2 s.
    assert!(actor.queue.get("vid1").is_none());
    assert!(actor.unsaved.is_empty());
    assert!(rig.cache.read_meta("vid1").is_none());
}

#[tokio::test]
async fn close_after_error_with_meta_marks_job_failed() {
    let (rig, factory) = rig(0);
    // The video is known (a card exists), then its run fails.
    seed(&rig.cache, A, JobState::Queued, 0);
    let (mut actor, mut ended, _prx) =
        actor_with(failing_info(factory, Arc::new(AtomicUsize::new(0))));
    actor.command(open(&crate::link::watch_url(A))).await;
    let _ = ended.recv().await.unwrap();
    actor.command(Command::Close).await;
    assert!(actor.active.is_none());
    assert_eq!(
        actor.queue.get(A).map(|j| j.meta.state),
        Some(JobState::Failed)
    );
}

#[tokio::test]
async fn close_keeps_unrelated_background_run() {
    let (rig, engine, factory, _started) = gate_rig(6, 100);
    seed(&rig.cache, B, JobState::Queued, 0);
    let (mut actor, _ended, _prx) = actor_with(factory);
    let listing = rig.cache.listing().unwrap();
    actor.queue = Queue::from_cache(&listing);
    // Watch vid1, then pause it: the queued B goes on in the background.
    actor.command(open("vid1")).await;
    actor.command(Command::Stop).await;
    let bg = actor.active.as_ref().expect("B runs");
    assert_eq!((bg.job_id.as_str(), bg.kind), (B, Kind::Background));
    let run = bg.run_id;
    // Leaving the player must not touch it.
    actor.command(Command::Close).await;
    let bg = actor.active.as_ref().expect("B still runs");
    assert_eq!((bg.job_id.as_str(), bg.run_id), (B, run));
    assert_eq!(actor.run_seq, run);
    actor.stop_run().await;
    drop(engine);
}

#[tokio::test]
async fn watched_partial_finish_continues_in_background_immediately() {
    let (rig, factory) = rig(0);
    let factory = move |h: PlayerHandle| {
        let mut deps = factory(h);
        deps.chain = Some(EngineChain::new(vec![Slot {
            engine: Arc::new(Refusing),
            model: "m".into(),
            key: "k".into(),
        }]));
        // The player window is closed: the run ends by itself.
        deps.player = Box::new(|_, _, _, _, _| {
            Box::pin(async { Ok(Box::new(ClosedPlayer) as Box<dyn SubPlayer>) })
        });
        deps
    };
    let (mut actor, mut ended, _prx) = actor_with(factory);
    actor.command(open("vid1")).await;
    let e = ended.recv().await.unwrap();
    assert_eq!(e.end, End::Finished);
    actor.run_ended(e).await;
    assert!(!rig.cache.is_complete("vid1", "tr"));
    // No Close needed: the unfinished video goes on in the background at
    // once, as the only run.
    let a = actor.active.as_ref().expect("continues in the background");
    assert_eq!((a.job_id.as_str(), a.kind), ("vid1", Kind::Background));
    assert_eq!(
        actor.queue.get("vid1").map(|j| j.meta.state),
        Some(JobState::Running)
    );
    // Leaving the player does not touch that run.
    let run = a.run_id;
    actor.command(Command::Close).await;
    assert_eq!(actor.active.as_ref().map(|a| a.run_id), Some(run));
    actor.stop_run().await;
}

#[tokio::test]
async fn resume_after_stop_while_watching_starts_background() {
    let (_rig, factory) = rig(0);
    let (mut actor, _ended, _prx) = actor_with(factory);
    actor.command(open("vid1")).await;
    actor.command(Command::Stop).await;
    assert!(actor.active.is_none());
    actor.command(Command::Resume("vid1".into())).await;
    let a = actor.active.as_ref().expect("resumed");
    assert_eq!((a.job_id.as_str(), a.kind), ("vid1", Kind::Background));
    actor.stop_run().await;
}

#[test]
fn background_partial_finish_fails_job() {
    let (rig, factory) = rig(0);
    let factory = move |h: PlayerHandle| {
        let mut deps = factory(h);
        deps.chain = Some(EngineChain::new(vec![Slot {
            engine: Arc::new(Refusing),
            model: "m".into(),
            key: "k".into(),
        }]));
        deps
    };
    seed(&rig.cache, A, JobState::Running, 0);
    let (ctx, wake) = ctx_with_wakeups();
    let ctx2 = ctx.clone();
    let s = Session::start(factory, ctx, false);
    wait_for(&wake, &ctx2, || state_of(&s, A) == Some(JobState::Failed));
    let job = s.jobs().into_iter().find(|j| j.video_id == A).unwrap();
    let msg = job.error.unwrap();
    assert!(msg.ends_with(" satır çevrilemedi"), "{msg}");
    assert!(msg.split(' ').next().unwrap().parse::<usize>().unwrap() > 0);
    // The failure is on the card too, not only in memory.
    assert_eq!(
        rig.cache.read_meta(A).unwrap().job.unwrap().state,
        JobState::Failed
    );
    assert!(!rig.cache.is_complete(A, "tr"));
}

#[test]
fn clear_cache_stops_run_and_empties_queue() {
    let (rig, engine, factory, started_rx) = gate_rig(6, 100);
    seed(&rig.cache, A, JobState::Running, 0);
    seed(&rig.cache, B, JobState::Queued, 1);
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    assert_eq!(started(&started_rx), 1);
    s.send(Command::ClearCache);
    s.flush();
    assert_eq!(s.take_cleared(), [Ok(2)]);
    assert!(s.jobs().is_empty());
    assert!(rig.cache.listing().unwrap().is_empty());
    // The run is gone, and B never started over the cleared cache.
    assert_eq!(engine.in_flight.load(Ordering::SeqCst), 0);
    assert_eq!(engine.calls.load(Ordering::SeqCst), 1);
    assert!(started_rx.try_recv().is_err());
}

#[test]
fn stop_all_stops_work_but_keeps_the_files() {
    let (rig, engine, factory, started_rx) = gate_rig(6, 100);
    seed(&rig.cache, A, JobState::Running, 0);
    seed(&rig.cache, B, JobState::Queued, 1);
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    assert_eq!(started(&started_rx), 1);
    assert!(!s.take_stopped());
    s.send(Command::StopAll);
    s.flush();
    assert!(s.take_stopped());
    assert!(!s.take_stopped());
    assert!(s.jobs().is_empty());
    // Nothing is deleted here, the wipe does that; nothing runs or starts.
    assert_eq!(rig.cache.listing().unwrap().len(), 2);
    assert_eq!(engine.in_flight.load(Ordering::SeqCst), 0);
    assert!(started_rx.try_recv().is_err());
}

#[test]
fn quit_saves_the_job_of_a_video_opened_just_now() {
    let (rig, _engine, factory, started_rx) = gate_rig(6, 100);
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    s.send(open("vid1"));
    // The run has made `meta.json`; the 2 s tick has not run yet.
    assert_eq!(started(&started_rx), 1);
    drop(s);
    let job = rig.cache.read_meta("vid1").unwrap().job;
    assert_eq!(job.map(|j| j.state), Some(JobState::Running));
}

#[test]
fn opening_another_video_finishes_a_complete_watched_one() {
    let (rig, engine, factory, started_rx) = gate_rig(6, 100);
    let (ctx, wake) = ctx_with_wakeups();
    let ctx2 = ctx.clone();
    engine.gate.add_permits(100);
    let s = Session::start(factory, ctx, false);
    s.send(open("vid1"));
    assert_eq!(started(&started_rx), 1);
    wait_for(&wake, &ctx2, || {
        s.poll();
        rig.cache.is_complete("vid1", "tr")
    });
    s.send(open("vid2"));
    s.flush();
    // Done, not demoted to a job waiting for its turn.
    assert_eq!(state_of(&s, "vid1"), None);
    assert!(rig.cache.read_meta("vid1").unwrap().job.is_none());
}

#[cfg(unix)]
#[test]
fn failed_delete_keeps_the_job_as_failed() {
    use std::os::unix::fs::PermissionsExt;
    let (rig, engine, factory, started_rx) = gate_rig(6, 100);
    seed(&rig.cache, A, JobState::Running, 0);
    let dir = rig.cache.video_dir_of(A);
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    assert_eq!(started(&started_rx), 1);
    // A folder that cannot be emptied (the files inside cannot be unlinked).
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    if std::fs::write(dir.join("probe"), "x").is_ok() {
        // Running as root: permissions do not apply.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        return;
    }
    s.send(Command::Delete(A.into()));
    s.flush();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(s.take_deleted(), [(A.to_string(), false)]);
    let job = s.jobs().into_iter().find(|j| j.video_id == A).unwrap();
    assert_eq!(job.state, JobState::Failed);
    assert_eq!(job.error.as_deref(), Some(text::tx().job_err_delete));
    drop(engine);
}

#[tokio::test]
async fn clear_cache_refuses_a_root_that_is_not_ours() {
    let (_rig, factory) = rig(0);
    let (mut actor, _ended, _prx) = actor_with(factory);
    let other = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(other.path().join("v")).unwrap();
    let mut d = Deps::real();
    d.cache = Cache::new(other.path().to_path_buf());
    actor.deps = Arc::new(d);
    actor.command(Command::ClearCache).await;
    assert!(actor.shared.cleared.lock().unwrap()[0].is_err());
    assert!(other.path().join("v").exists());
}

// ---- translate-only jobs and pause-all (Plan 6a, task 6) ----

#[tokio::test]
async fn enqueue_keeps_per_job_direction() {
    let (_rig, factory) = rig(0);
    let (mut actor, _ended, _prx) = actor_with(factory);
    actor
        .command(Command::Enqueue {
            input: crate::link::watch_url(A),
            from: Some("tr".into()),
            to: Some("en".into()),
            refresh: false,
            refresh_whisper: false,
        })
        .await;
    let j = actor.queue.get(A).expect("queued job");
    assert_eq!(j.meta.lang, "en");
    assert_eq!(j.meta.from.as_deref(), Some("tr"));
    // Translate only: nothing is played.
    assert!(actor.watched.is_none());
    assert_eq!(
        actor.active.as_ref().map(|a| a.kind),
        Some(Kind::Background)
    );
    // Without a direction the configured languages apply.
    actor
        .command(Command::Enqueue {
            input: crate::link::watch_url(B),
            from: None,
            to: None,
            refresh: false,
            refresh_whisper: false,
        })
        .await;
    let cfg = Config::load_or_init(&actor.deps.config_path).unwrap_or_default();
    let j = actor.queue.get(B).unwrap();
    assert_eq!(j.meta.lang, cfg.target_lang);
    assert_eq!(j.meta.from, None);
    assert_eq!(j.meta.state, JobState::Queued);
    actor.stop_run().await;
}

#[tokio::test]
async fn second_enqueue_keeps_job_and_notes() {
    let (_rig, factory) = rig(0);
    let (mut actor, _ended, _prx) = actor_with(factory);
    let enq = |id: &str, from: Option<&str>, to: Option<&str>| Command::Enqueue {
        input: crate::link::watch_url(id),
        from: from.map(Into::into),
        to: to.map(Into::into),
        refresh: false,
        refresh_whisper: false,
    };
    actor.command(enq(A, None, None)).await;
    actor.command(enq(B, Some("en"), Some("tr"))).await;
    let before = actor.queue.get(B).cloned().unwrap();
    assert_eq!(before.meta.state, JobState::Queued);
    assert!(actor.shared.notices.lock().unwrap().is_empty());
    // Again, with another direction: the job (state, seq, direction) stays.
    actor.command(enq(B, Some("tr"), Some("en"))).await;
    assert_eq!(actor.queue.get(B), Some(&before));
    // Also for the one that is running.
    actor.command(enq(A, Some("tr"), Some("en"))).await;
    let notes = actor.shared.notices.lock().unwrap().clone();
    assert_eq!(notes, vec![text::tx().enqueue_dup.to_string(); 2]);
    // A redo asked for a video that is already waiting says it was not added.
    actor
        .command(Command::Enqueue {
            input: crate::link::watch_url(B),
            from: None,
            to: None,
            refresh: true,
            refresh_whisper: false,
        })
        .await;
    assert_eq!(
        actor.shared.notices.lock().unwrap().last(),
        Some(&text::tx().enqueue_dup_refresh.to_string())
    );
    assert!(!actor.refresh_once.contains_key(B));
    actor.stop_run().await;
}

#[tokio::test]
async fn enqueue_refresh_waits_for_real_work_and_never_leaks() {
    let (_rig, factory) = rig(0);
    let (mut actor, _ended, _prx) = actor_with(factory);
    let enq = |id: &str, refresh: bool, whisper: bool| Command::Enqueue {
        input: crate::link::watch_url(id),
        from: None,
        to: None,
        refresh,
        refresh_whisper: whisper,
    };
    actor.command(enq(A, true, false)).await;
    actor.command(enq(B, false, true)).await;
    assert_eq!(actor.refresh_once.get(A), Some(&(true, false)));
    assert_eq!(actor.refresh_once.get(B), Some(&(false, true)));
    let job = actor.queue.get(B).cloned().unwrap();
    let o = actor.job_options(B, &job);
    assert!(!o.refresh && o.refresh_whisper);
    // A is running; stopped before anything was translated: the ask stays.
    actor.stop_run().await;
    assert!(actor.refresh_once.contains_key(A));
    // A is paused, B (asked too) takes over; once it translated, B's ask
    // is spent, while A's stays for its next start.
    actor.command(Command::Pause(A.into())).await;
    assert_eq!(actor.active.as_ref().map(|a| a.job_id.as_str()), Some(B));
    assert!(actor.refresh_once.contains_key(B));
    actor.active.as_ref().unwrap().live.lock().unwrap().covered = Some(5);
    actor.stop_run().await;
    assert!(!actor.refresh_once.contains_key(B));
    assert!(actor.refresh_once.contains_key(A));
    actor.refresh_once.insert(B.into(), (false, true));
    // A plain enqueue of a waiting video drops its old ask.
    actor.command(Command::Pause(B.into())).await;
    actor.command(enq(B, false, false)).await;
    assert!(!actor.refresh_once.contains_key(B));
    // Cancel, delete and the player each end the ask.
    for (id, how) in [(A, "cancel"), (B, "delete"), (C, "open")] {
        actor.refresh_once.insert(id.into(), (true, false));
        match how {
            "cancel" => actor.command(Command::Cancel(id.into())).await,
            "delete" => actor.command(Command::Delete(id.into())).await,
            _ => actor.command(open(&crate::link::watch_url(id))).await,
        }
        assert!(!actor.refresh_once.contains_key(id), "{how}");
    }
    actor.stop_run().await;
}

#[test]
fn enqueue_without_video_id_reports_error() {
    let (_rig, factory) = rig(0);
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    s.send(Command::Enqueue {
        input: "https://example.com/x".into(),
        from: None,
        to: None,
        refresh: false,
        refresh_whisper: false,
    });
    s.flush();
    assert!(s.jobs().is_empty());
    assert_eq!(s.take_notices(), [text::tx().enqueue_no_id.to_string()]);
    assert!(s.take_notices().is_empty());
}

#[test]
fn enqueue_through_session_queues_job() {
    let (rig, engine, factory, started_rx) = gate_rig(6, 100);
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    s.send(Command::Enqueue {
        input: crate::link::watch_url(A),
        from: None,
        to: None,
        refresh: false,
        refresh_whisper: false,
    });
    assert_eq!(started(&started_rx), 1);
    s.flush();
    assert_eq!(state_of(&s, A), Some(JobState::Running));
    assert!(s.take_notices().is_empty());
    // No player was opened for it.
    assert!(rig.log.lock().unwrap().is_empty());
    assert_eq!(engine.max_in_flight.load(Ordering::SeqCst), 1);
}

#[test]
fn can_play_is_not_no_play() {
    let (_r, f) = rig(0);
    assert!(Session::start(f, eframe::egui::Context::default(), false).can_play());
    let (_r, f) = rig(0);
    assert!(!Session::start(f, eframe::egui::Context::default(), true).can_play());
}

#[test]
fn pause_all_through_session_pauses_watched_and_queued() {
    let (rig, engine, factory, started_rx) = gate_rig(6, 100);
    seed(&rig.cache, B, JobState::Queued, 5);
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    assert_eq!(started(&started_rx), 1);
    s.send(open("vid1"));
    assert_eq!(started(&started_rx), 2);
    s.flush();
    assert_eq!(state_of(&s, "vid1"), Some(JobState::Running));
    assert_eq!(state_of(&s, B), Some(JobState::Queued));
    s.send(Command::PauseAll);
    s.flush();
    assert_eq!(state_of(&s, "vid1"), Some(JobState::Paused));
    assert_eq!(state_of(&s, B), Some(JobState::Paused));
    assert_eq!(engine.in_flight.load(Ordering::SeqCst), 0);
    // The window's player was not told to stop, and nothing else woke up.
    assert!(
        !s.take_player_commands()
            .iter()
            .any(|c| matches!(c, PlayerCommand::Stop))
    );
    assert_eq!(engine.calls.load(Ordering::SeqCst), 2);
}
