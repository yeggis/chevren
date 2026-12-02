use std::path::Path;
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
        let v: serde_json::Value =
            serde_json::from_str(prompt.rsplit("Input:\n").next().unwrap()).unwrap();
        let out: Vec<_> = v["lines"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(i, l)| serde_json::json!({"ids": [i + 1], "text": format!("tr:{}", l["text"].as_str().unwrap())}))
            .collect();
        Ok(serde_json::json!({ "groups": out, "open_tail": false }).to_string())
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
    max_alive: Arc<AtomicUsize>,
    reached: mpsc::Receiver<usize>,
    _dir: tempfile::TempDir,
}

/// Deps whose engine answers `answer` requests and then hangs; videos are
/// named by their input ("vid1", "vid2").
fn rig(answer: usize) -> (Rig, impl Fn(PlayerHandle) -> Deps + Send + 'static) {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::new(dir.path().join("cache"));
    let (rtx, reached) = mpsc::channel();
    let engine = Arc::new(ScriptEngine {
        calls: AtomicUsize::new(0),
        answer,
        reached: Mutex::new(rtx),
    });
    let log = Arc::new(Mutex::new(Vec::new()));
    let (alive, max_alive) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let config_path = dir.path().join("config.toml");
    let (c, l, m) = (cache.clone(), log.clone(), max_alive.clone());
    let factory = move |_h: PlayerHandle| {
        let mut deps = Deps::real();
        deps.config_path = config_path.clone();
        deps.cache = c.clone();
        deps.info = Box::new(|input| {
            let v = info_of(input, &["en"]);
            Box::pin(async move { Ok(v) })
        });
        let body = vtt(200);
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
    let s = Session::start(factory, eframe::egui::Context::default(), false);
    s.send(open("vid1"));
    reached(&rig);
    s.send(open("vid2"));
    reached(&rig);
    s.flush();
    // The first run was gone (player dropped) before the second one started.
    assert_eq!(*rig.log.lock().unwrap(), ["new1", "drop1", "new2"]);
    assert_eq!(rig.max_alive.load(Ordering::SeqCst), 1);
    // Nothing of the first run is left after the second one's first event.
    let ids: Vec<String> = s
        .poll()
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
    let actor = tokio::spawn(actor_main(rx, deps, handle, sink, false));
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
