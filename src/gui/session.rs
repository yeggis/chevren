//! The bridge between the window (UI thread) and the tokio engine: commands
//! go in, [`RunEvent`]s come out. One runtime thread owns at most one run.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use futures::future::BoxFuture;
use tokio::sync::{mpsc as tmpsc, oneshot};

use crate::app::{Deps, Outcome, PlayerFn, RunOptions, real_playhead, run_until};
use crate::config::SubtitleStyle;
use crate::events::{EventAnswer, EventTx, PendingReply, RunEvent};
use crate::player::{Mpv, PlayerError, SubPlayer, mpv::subtitle_options};

/// How often the position of a playing video is saved.
pub const POSITION_SAVE_EVERY: Duration = Duration::from_secs(10);

/// How long closing the window waits for blocking work to end.
const RUNTIME_SHUTDOWN: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Open {
        input: String,
        from: Option<String>,
        to: Option<String>,
        pin_model: Option<String>,
        refresh: bool,
        /// Redo only the speech-recognition part.
        refresh_whisper: bool,
        start_secs: u64,
    },
    /// Stop translating; the video keeps playing.
    Stop,
    /// Stop the run and the playback (back to the launcher).
    Close,
    /// Put the earlier translation back (`<lang>.prev.srt`), then open the
    /// video again without redoing it. The previous run is gone first, so
    /// it cannot write over the restored file.
    RestorePrev {
        input: String,
        video_id: String,
        lang: String,
        /// The run's source language (`None`: the configured one).
        from: Option<String>,
        pin_model: Option<String>,
        start_secs: u64,
    },
    AnswerWhisper(bool),
    SavePosition(u64),
}

/// What the run asks of the window's player.
#[derive(Debug)]
pub enum PlayerCommand {
    /// `loadfile` this media with these options, and fire `loaded` once the
    /// player reports that file as loaded.
    Load(PlayRequest),
    /// mpv `stop` (never `quit`: libmpv lives as long as the process).
    Stop,
}

#[derive(Debug)]
pub struct PlayRequest {
    pub media: String,
    pub options: Vec<(String, String)>,
    pub loaded: oneshot::Sender<()>,
    /// The playhead generation of this load: the UI passes it to
    /// `Session::set_playhead` while this file plays.
    pub generation: u64,
    /// Set by the window when the player ended this load with an error
    /// (not when the load was only cut short).
    pub failed: Arc<AtomicBool>,
}

/// Where the UI publishes the playback position; the session saves it.
struct Playhead {
    /// Bumped whenever the video changes (Open, Close, stop): a position
    /// written under an older generation belongs to the previous video.
    generation: AtomicU64,
    pos: AtomicU64,
}

impl Default for Playhead {
    fn default() -> Self {
        Playhead {
            generation: AtomicU64::new(0),
            pos: AtomicU64::new(NO_POSITION),
        }
    }
}

const NO_POSITION: u64 = u64::MAX;

impl Playhead {
    fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }
    /// A stale `generation` is ignored.
    fn set(&self, generation: u64, secs: Option<u64>) {
        if generation == self.generation() {
            self.pos
                .store(secs.unwrap_or(NO_POSITION), Ordering::Release);
        }
    }
    /// A new video: forget the position and invalidate older writers.
    fn bump(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.pos.store(NO_POSITION, Ordering::Release);
    }
    fn get(&self) -> Option<u64> {
        match self.pos.load(Ordering::Acquire) {
            NO_POSITION => None,
            s => Some(s),
        }
    }
}

/// The run's way to ask the window to load a file. Cheap to clone.
#[derive(Clone)]
pub struct PlayerHandle {
    tx: mpsc::Sender<PlayerCommand>,
    ctx: eframe::egui::Context,
    playhead: Arc<Playhead>,
    /// Where the player closure can report what it learned (a YouTube block).
    sink: Sink,
}

impl PlayerHandle {
    /// Asks the window to load `media`. The receiver resolves when the player
    /// reports the file loaded and errors if the load is abandoned; the flag
    /// tells a load that failed from one that was only cut short.
    pub fn load(
        &self,
        media: &str,
        options: Vec<(String, String)>,
    ) -> Result<(oneshot::Receiver<()>, Arc<AtomicBool>), PlayerError> {
        let (loaded, rx) = oneshot::channel();
        let failed = Arc::new(AtomicBool::new(false));
        self.tx
            .send(PlayerCommand::Load(PlayRequest {
                media: media.to_string(),
                options,
                loaded,
                generation: self.playhead.generation(),
                failed: failed.clone(),
            }))
            .map_err(|_| PlayerError::Closed)?;
        self.ctx.request_repaint();
        Ok((rx, failed))
    }

    fn stop(&self) {
        let _ = self.tx.send(PlayerCommand::Stop);
        self.ctx.request_repaint();
    }
}

/// Opens the gate for a file once the player reports it loaded. A stale
/// end-of-file from the previous file is ignored: only events after this
/// request's own `start-file` count (ruling R6).
#[derive(Default)]
pub struct LoadGate {
    state: Mutex<GateState>,
}

#[derive(Default)]
struct GateState {
    waiter: Option<oneshot::Sender<()>>,
    started: bool,
    failed: Option<Arc<AtomicBool>>,
}

impl LoadGate {
    fn lock(&self) -> std::sync::MutexGuard<'_, GateState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Waits for the next file; an earlier waiter is dropped (it errors).
    pub fn arm(&self, waiter: oneshot::Sender<()>) {
        *self.lock() = GateState {
            waiter: Some(waiter),
            started: false,
            failed: None,
        };
    }

    /// Like [`arm`](Self::arm); `failed` is set if the player ends the file
    /// with an error.
    pub fn arm_flagged(&self, waiter: oneshot::Sender<()>, failed: Arc<AtomicBool>) {
        *self.lock() = GateState {
            waiter: Some(waiter),
            started: false,
            failed: Some(failed),
        };
    }

    pub fn disarm(&self) {
        *self.lock() = GateState::default();
    }

    pub fn on_start_file(&self) {
        let mut s = self.lock();
        if s.waiter.is_some() {
            s.started = true;
        }
    }

    pub fn on_file_loaded(&self) {
        let mut s = self.lock();
        if s.started {
            s.started = false;
            if let Some(w) = s.waiter.take() {
                let _ = w.send(());
            }
        }
    }

    /// The awaited file failed to load. Before its `start-file` this is the
    /// previous file ending, which says nothing about the new one.
    pub fn on_end_file(&self) {
        let mut s = self.lock();
        if s.started {
            *s = GateState::default();
        }
    }

    /// As [`on_end_file`](Self::on_end_file), for an end the player reports
    /// as an error: the load's `failed` flag is raised before the waiter drops.
    pub fn on_end_file_error(&self) {
        let mut s = self.lock();
        if s.started {
            if let Some(f) = &s.failed {
                f.store(true, Ordering::Release);
            }
            *s = GateState::default();
        }
    }
}

/// Builds the embedded `Deps.player`: ask the window to `loadfile`, wait for
/// the player to report it loaded, and only then connect to the socket.
/// Attaching earlier lets the previous file's end-file reach the new run's
/// watcher and end it at once.
pub fn embedded_player(handle: PlayerHandle, socket: PathBuf, attach: AttachFn) -> PlayerFn {
    Box::new(move |media, _run_socket, style, start_secs, overrides| {
        let (handle, socket, attach) = (handle.clone(), socket.clone(), attach.clone());
        let (media, style, overrides) = (media.to_string(), style.clone(), overrides.to_path_buf());
        Box::pin(async move {
            let (loaded, failed) = handle.load(&media, subtitle_options(&style, start_secs))?;
            if loaded.await.is_err() {
                // A YouTube block shows up here as a failed load; the
                // window's player gives no reason, so ask yt-dlp.
                let load_failed = failed.load(Ordering::Acquire);
                if super::youtube_ui::should_probe(&media, load_failed) {
                    let r = crate::source::auth::probe_within(
                        &crate::source::auth::current(),
                        super::youtube_ui::LOAD_PROBE_LIMIT,
                    )
                    .await;
                    if let Some(e) = super::youtube_ui::event_for_probe(&r) {
                        handle.sink.push(e);
                    }
                }
                return Err(PlayerError::Launch("the video was not loaded".into()));
            }
            attach(socket, style, overrides).await
        })
    })
}

pub type AttachFn = Arc<
    dyn Fn(
            PathBuf,
            SubtitleStyle,
            PathBuf,
        ) -> BoxFuture<'static, Result<Box<dyn SubPlayer>, PlayerError>>
        + Send
        + Sync,
>;

/// Attaches to the window's mpv over its IPC socket.
pub fn real_attach() -> AttachFn {
    Arc::new(|socket, style, overrides| {
        Box::pin(async move {
            let mpv = Mpv::attach(&socket, &style, &overrides).await?;
            Ok(Box::new(mpv) as Box<dyn SubPlayer>)
        })
    })
}

/// `base` with the embedded player and a playhead that follows the window's
/// mpv socket instead of the per-run one.
pub fn embedded_deps(mut base: Deps, handle: PlayerHandle, socket: PathBuf) -> Deps {
    base.player = embedded_player(handle, socket.clone(), real_attach());
    base.playhead = Box::new(move |_run_socket, start_ms, closed, lost| {
        real_playhead(&socket, start_ms, closed, lost)
    });
    base
}

/// `$XDG_RUNTIME_DIR/chevren/mpv-gui.sock`, else `<cache_dir>/chevren/`.
pub fn gui_socket_path(cache_dir: &Path) -> PathBuf {
    socket_in(std::env::var_os("XDG_RUNTIME_DIR"), cache_dir)
}

fn socket_in(runtime_dir: Option<std::ffi::OsString>, cache_dir: &Path) -> PathBuf {
    let base = match runtime_dir {
        Some(d) if !d.is_empty() => PathBuf::from(d),
        _ => cache_dir.to_path_buf(),
    };
    base.join("chevren").join("mpv-gui.sock")
}

enum Msg {
    Cmd(Command),
    /// Answers once every earlier message is handled.
    Flush(mpsc::Sender<()>),
    Quit,
}

/// The runtime thread and its two mailboxes.
pub struct Session {
    tx: tmpsc::UnboundedSender<Msg>,
    events: Arc<Mutex<Vec<RunEvent>>>,
    player_rx: Mutex<mpsc::Receiver<PlayerCommand>>,
    playhead: Arc<Playhead>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Session {
    pub fn start(
        deps_factory: impl Fn(PlayerHandle) -> Deps + Send + 'static,
        ctx: eframe::egui::Context,
        no_play: bool,
    ) -> Session {
        let (tx, rx) = tmpsc::unbounded_channel();
        let (ptx, prx) = mpsc::channel();
        let playhead = Arc::new(Playhead::default());
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Sink {
            events: events.clone(),
            ctx: ctx.clone(),
        };
        let handle = PlayerHandle {
            tx: ptx,
            ctx,
            playhead: playhead.clone(),
            sink: sink.clone(),
        };
        let thread = std::thread::Builder::new()
            .name("chevren-session".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(e) => {
                        sink.push(RunEvent::Error {
                            message: crate::messages::err_session_runtime(&e.to_string()),
                        });
                        return;
                    }
                };
                let deps = deps_factory(handle.clone());
                rt.block_on(actor_main(rx, deps, handle, sink, no_play));
                // Whisper inference runs on blocking threads that cannot be
                // cancelled: do not make the window wait for them.
                rt.shutdown_timeout(RUNTIME_SHUTDOWN);
            })
            .ok();
        Session {
            tx,
            events,
            player_rx: Mutex::new(prx),
            playhead,
            thread,
        }
    }

    pub fn send(&self, c: Command) {
        let _ = self.tx.send(Msg::Cmd(c));
    }

    /// Events since the last call (the UI drains this every frame).
    pub fn poll(&self) -> Vec<RunEvent> {
        std::mem::take(&mut *self.events.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// What the run wants the window's player to do (the UI drains this too).
    pub fn take_player_commands(&self) -> Vec<PlayerCommand> {
        let rx = self.player_rx.lock().unwrap_or_else(|e| e.into_inner());
        rx.try_iter().collect()
    }

    /// The UI's current playback position (`None` while nothing plays) of
    /// the file loaded under `generation` (see [`PlayRequest::generation`]);
    /// a position of an older file is ignored.
    pub fn set_playhead(&self, generation: u64, secs: Option<u64>) {
        self.playhead.set(generation, secs);
    }

    /// The generation a load requested now would carry.
    pub fn playhead_generation(&self) -> u64 {
        self.playhead.generation()
    }

    /// Blocks until every command sent so far has been handled (tests, and
    /// the window waiting for a run to stop before it exits).
    pub fn flush(&self) {
        let (tx, rx) = mpsc::channel();
        if self.tx.send(Msg::Flush(tx)).is_ok() {
            let _ = rx.recv();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[derive(Clone)]
struct Sink {
    events: Arc<Mutex<Vec<RunEvent>>>,
    ctx: eframe::egui::Context,
}

impl Sink {
    fn push(&self, e: RunEvent) {
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(e);
        self.ctx.request_repaint();
    }
}

/// A run in flight.
struct Active {
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
    forwarder: tokio::task::JoinHandle<()>,
    /// Tells the forwarder the run is over: it drains what is queued and ends.
    forwarder_done: oneshot::Sender<()>,
    video_id: Arc<Mutex<Option<String>>>,
}

struct Actor {
    deps: Arc<Deps>,
    handle: PlayerHandle,
    sink: Sink,
    /// The run's event sender, read by the answer factory (it has no other
    /// way to learn which run it serves).
    run_tx: Arc<Mutex<Option<EventTx>>>,
    pending: PendingReply,
    active: Option<Active>,
    /// The video of the last stopped run (a stopped run's video keeps playing).
    last_video: Option<String>,
    /// No embedded player (Windows): runs only translate.
    no_play: bool,
}

async fn actor_main(
    mut rx: tmpsc::UnboundedReceiver<Msg>,
    mut deps: Deps,
    handle: PlayerHandle,
    sink: Sink,
    no_play: bool,
) {
    let run_tx: Arc<Mutex<Option<EventTx>>> = Arc::default();
    let pending = PendingReply::default();
    let (slot, pend) = (run_tx.clone(), pending.clone());
    deps.answer = Box::new(move || {
        let tx = slot.lock().unwrap_or_else(|e| e.into_inner()).clone();
        Box::new(EventAnswer::new(tx, pend.clone()))
    });
    let mut actor = Actor {
        deps: Arc::new(deps),
        handle,
        sink,
        run_tx,
        pending,
        active: None,
        last_video: None,
        no_play,
    };
    let mut tick = tokio::time::interval(POSITION_SAVE_EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    tick.tick().await;
    loop {
        tokio::select! {
            msg = rx.recv() => match msg {
                Some(Msg::Cmd(c)) => actor.command(c).await,
                Some(Msg::Flush(ack)) => { let _ = ack.send(()); }
                Some(Msg::Quit) | None => break,
            },
            _ = tick.tick() => actor.save_if_playing(),
        }
    }
    // The window is closing: keep where the video was. The position is read
    // first, the save follows the stop (which drains the run's video id).
    let pos = actor.handle.playhead.get();
    actor.stop_run().await;
    if let Some(secs) = pos {
        actor.save(secs);
    }
}

impl Actor {
    async fn command(&mut self, c: Command) {
        match c {
            Command::Open {
                input,
                from,
                to,
                pin_model,
                refresh,
                refresh_whisper,
                start_secs,
            } => {
                // The previous run must be gone before the next one speaks; the
                // old video keeps where it was (as `Close` does).
                let pos = self.handle.playhead.get();
                self.stop_run().await;
                if let Some(secs) = pos {
                    self.save(secs);
                }
                self.handle.playhead.bump();
                let opts = RunOptions {
                    from,
                    to,
                    refresh,
                    refresh_whisper,
                    start_secs,
                    pin_model,
                    ..Default::default()
                };
                self.start_run(input, opts);
            }
            Command::Stop => self.stop_run().await,
            Command::Close => {
                // Stopping drains the run's events, so its video is known by
                // the time the position is saved.
                let pos = self.handle.playhead.get();
                self.stop_run().await;
                if let Some(secs) = pos {
                    self.save(secs);
                }
                self.handle.playhead.bump();
                self.handle.stop();
            }
            Command::RestorePrev {
                input,
                video_id,
                lang,
                from,
                pin_model,
                start_secs,
            } => {
                self.stop_run().await;
                if let Err(e) = self.deps.cache.restore(&video_id, &lang) {
                    self.sink.push(RunEvent::Error {
                        message: e.to_string(),
                    });
                }
                self.handle.playhead.bump();
                let opts = RunOptions {
                    from,
                    to: Some(lang),
                    pin_model,
                    start_secs,
                    ..Default::default()
                };
                self.start_run(input, opts);
            }
            Command::AnswerWhisper(yes) => {
                let reply = self
                    .pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take();
                if let Some(reply) = reply {
                    let _ = reply.send(yes);
                }
            }
            Command::SavePosition(secs) => self.save(secs),
        }
    }

    fn start_run(&mut self, input: String, mut opts: RunOptions) {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<RunEvent>();
        *self.run_tx.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx.clone());
        opts.events = Some(tx);
        opts.no_play = self.no_play;
        let video_id: Arc<Mutex<Option<String>>> = Arc::default();
        let (vid, sink) = (video_id.clone(), self.sink.clone());
        let (forwarder_done, mut done_rx) = oneshot::channel::<()>();
        let forward = move |e: RunEvent| {
            if let RunEvent::VideoInfo { video_id, .. } = &e {
                *vid.lock().unwrap_or_else(|e| e.into_inner()) = Some(video_id.clone());
            }
            sink.push(e);
        };
        let forwarder = tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    e = rx.recv() => match e {
                        Some(e) => forward(e),
                        None => return,
                    },
                    _ = &mut done_rx => {
                        // The run is gone: everything it sent is queued.
                        while let Ok(e) = rx.try_recv() {
                            forward(e);
                        }
                        return;
                    }
                }
            }
        });
        let (stop, stop_rx) = oneshot::channel::<()>();
        let deps = self.deps.clone();
        let task = tokio::spawn(async move {
            let stop = async {
                let _ = stop_rx.await;
            };
            if let Ok(Outcome::Finished(_)) = run_until(&input, opts, &deps, stop).await {
                // The report already went out as an event.
            }
        });
        self.active = Some(Active {
            stop,
            task,
            forwarder,
            forwarder_done,
            video_id,
        });
    }

    /// Stops the run (if any) and waits until it is completely gone.
    async fn stop_run(&mut self) {
        let Some(a) = self.active.take() else { return };
        let _ = a.stop.send(());
        let _ = a.task.await;
        *self.run_tx.lock().unwrap_or_else(|e| e.into_inner()) = None;
        // A question nobody will answer any more is a "no".
        drop(
            self.pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take(),
        );
        let _ = a.forwarder_done.send(());
        let _ = a.forwarder.await;
        self.last_video = a.video_id.lock().unwrap_or_else(|e| e.into_inner()).clone();
    }

    fn save_if_playing(&self) {
        self.save_position();
    }

    fn save_position(&self) {
        if let Some(secs) = self.handle.playhead.get() {
            self.save(secs);
        }
    }

    fn save(&self, secs: u64) {
        let id = match &self.active {
            Some(a) => a.video_id.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            None => self.last_video.clone(),
        };
        let Some(id) = id else { return };
        if let Err(e) = self.deps.cache.set_position(&id, secs)
            && std::env::var_os("CHEVREN_DEBUG").is_some()
        {
            eprintln!("gui: position not saved: {e}");
        }
    }
}

#[cfg(test)]
mod tests;
