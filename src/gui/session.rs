//! The bridge between the window (UI thread) and the tokio engine: commands
//! go in, [`RunEvent`]s come out. One runtime thread owns at most one run.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use futures::future::BoxFuture;
use tokio::sync::{mpsc as tmpsc, oneshot};

use super::queue::{Job, Next, Queue};
use super::text;
use crate::app::{Deps, Outcome, PlayerFn, RunOptions, real_playhead, run_until};
use crate::cache::JobState;
use crate::config::{Config, SubtitleStyle};
use crate::events::{EventAnswer, EventTx, PendingReply, RunEvent, coverage_secs, percent};
use crate::player::{Mpv, PlayerError, SubPlayer, mpv::subtitle_options};

/// How often the position of a playing video is saved.
pub const POSITION_SAVE_EVERY: Duration = Duration::from_secs(10);

/// Translation progress is written to the cache at most this often.
pub const COVERAGE_SAVE_EVERY: Duration = Duration::from_secs(2);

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
    /// Library card controls, by video id. `Stop` is the watched video's
    /// `Pause`.
    Pause(String),
    Resume(String),
    Cancel(String),
    /// Stops the video's run, drops its job, then deletes it from the cache.
    Delete(String),
    /// Deletes some languages of a video (its folder, thumbnail and other
    /// languages stay). A run on the video stops first; a job translating one
    /// of those languages is dropped with it.
    DeleteLangs {
        id: String,
        langs: Vec<String>,
    },
    /// The delete dialog was confirmed with every language it showed ticked:
    /// the whole video goes only if no other language has appeared since;
    /// otherwise just the ones the user saw.
    DeleteSeen {
        id: String,
        langs: Vec<String>,
    },
    /// Stops the run, forgets every job, then empties the cache. The result
    /// comes back through [`Session::take_cleared`].
    ClearCache,
    /// Stops the run and forgets every job without touching a file: the
    /// first step of "delete everything" (answered by [`Session::take_stopped`]).
    StopAll,
    /// Translate only (`--no-play`): the video becomes a queued job and is
    /// not played. `from`/`to` of `None` are the configured languages.
    Enqueue {
        input: String,
        from: Option<String>,
        to: Option<String>,
        /// Translate again from scratch (the card menu's "Yeniden çevir").
        refresh: bool,
        /// Redo only the speech-recognition part.
        refresh_whisper: bool,
    },
    /// Every running and queued job waits; the playing video goes on.
    PauseAll,
}

/// One translation job as the library shows it (read-only for the UI).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobView {
    pub video_id: String,
    pub state: JobState,
    pub percent: Option<u8>,
    pub error: Option<String>,
}

/// What the actor shares with the UI thread.
#[derive(Clone, Default)]
struct Shared {
    jobs: Arc<Mutex<Vec<JobView>>>,
    /// `(video id, deleted)` results the UI has not taken yet.
    deleted: Arc<Mutex<Vec<(String, bool)>>>,
    /// Results of `ClearCache` (videos removed, or the error) not taken yet.
    cleared: Arc<Mutex<Vec<Result<usize, String>>>>,
    /// `StopAll` answers not taken yet.
    stopped: Arc<Mutex<u32>>,
    /// Plain messages for the user, not taken yet.
    notices: Arc<Mutex<Vec<String>>>,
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
    shared: Shared,
    no_play: bool,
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
        let shared = Shared::default();
        let actor_shared = shared.clone();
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
                rt.block_on(actor_main(rx, deps, handle, sink, no_play, actor_shared));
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
            shared,
            no_play,
            thread,
        }
    }

    /// Whether videos can be played here (false: translate-only, as on
    /// Windows where the player is unsupported).
    pub fn can_play(&self) -> bool {
        !self.no_play
    }

    /// Messages for the user since the last call.
    pub fn take_notices(&self) -> Vec<String> {
        std::mem::take(
            &mut *self
                .shared
                .notices
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
        )
    }

    /// Every translation job (running, waiting, paused, failed), in queue
    /// order. The UI only reads it.
    pub fn jobs(&self) -> Vec<JobView> {
        self.shared
            .jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Delete results since the last call: `(video id, deleted)`.
    pub fn take_deleted(&self) -> Vec<(String, bool)> {
        std::mem::take(
            &mut *self
                .shared
                .deleted
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
        )
    }

    /// `ClearCache` results since the last call.
    pub fn take_cleared(&self) -> Vec<Result<usize, String>> {
        std::mem::take(
            &mut *self
                .shared
                .cleared
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
        )
    }

    /// Whether a `StopAll` was carried out since the last call.
    pub fn take_stopped(&self) -> bool {
        let mut n = self
            .shared
            .stopped
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *n) > 0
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

/// Whose run it is: the video in the window's player, or a library job
/// translating without one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Watching,
    Background,
}

/// How a run ended by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Finished,
    Interrupted,
    Failed,
}

/// A run that ended by itself, as the actor hears of it.
struct Ended {
    run_id: u64,
    end: End,
}

/// What the run's events taught the actor (written by the forwarder).
#[derive(Default, Clone)]
struct Live {
    /// Seconds translated so far.
    covered: Option<u64>,
    /// `covered` is newer than what the cache holds.
    dirty: bool,
    duration: Option<u64>,
    error: Option<String>,
    whisper_missing: bool,
    /// Lines the finished run left in the source language.
    untranslated: usize,
}

/// A run in flight.
struct Active {
    run_id: u64,
    kind: Kind,
    /// The job (and cache video) this run serves.
    job_id: String,
    lang: String,
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
    forwarder: tokio::task::JoinHandle<()>,
    /// Tells the forwarder the run is over: it drains what is queued and ends.
    forwarder_done: oneshot::Sender<()>,
    live: Arc<Mutex<Live>>,
}

/// What a stopped run leaves behind.
struct Stopped {
    job_id: String,
    kind: Kind,
    lang: String,
    live: Live,
}

struct Actor {
    deps: Arc<Deps>,
    handle: PlayerHandle,
    sink: Sink,
    shared: Shared,
    /// The run's event sender, read by the answer factory (it has no other
    /// way to learn which run it serves).
    run_tx: Arc<Mutex<Option<EventTx>>>,
    pending: PendingReply,
    /// At most one run, ever.
    active: Option<Active>,
    run_seq: u64,
    ended_tx: tmpsc::UnboundedSender<Ended>,
    queue: Queue,
    /// Jobs whose state could not be written yet (`meta.json` is created by
    /// the run a moment after the job is).
    unsaved: Vec<String>,
    /// The video open in the player (its position is what gets saved).
    watched: Option<String>,
    views: Vec<JobView>,
    /// No embedded player (Windows): runs only translate.
    no_play: bool,
    /// `(refresh, refresh_whisper)` asked with an `Enqueue`, used once when
    /// that job starts.
    refresh_once: std::collections::HashMap<String, (bool, bool)>,
}

async fn actor_main(
    mut rx: tmpsc::UnboundedReceiver<Msg>,
    mut deps: Deps,
    handle: PlayerHandle,
    sink: Sink,
    no_play: bool,
    shared: Shared,
) {
    let run_tx: Arc<Mutex<Option<EventTx>>> = Arc::default();
    let pending = PendingReply::default();
    let (slot, pend) = (run_tx.clone(), pending.clone());
    deps.answer = Box::new(move || {
        let tx = slot.lock().unwrap_or_else(|e| e.into_inner()).clone();
        Box::new(EventAnswer::new(tx, pend.clone()))
    });
    let (ended_tx, mut ended_rx) = tmpsc::unbounded_channel();
    let mut actor = Actor {
        deps: Arc::new(deps),
        handle,
        sink,
        shared,
        run_tx,
        pending,
        active: None,
        run_seq: 0,
        ended_tx,
        queue: Queue::default(),
        unsaved: Vec::new(),
        watched: None,
        views: Vec::new(),
        no_play,
        refresh_once: Default::default(),
    };
    // Jobs the last session left behind continue, one at a time.
    if let Ok(listing) = actor.deps.cache.listing() {
        actor.queue = Queue::from_cache(&listing);
        // A job left behind for a video that is already complete is done.
        let done: Vec<String> = actor
            .queue
            .iter()
            .filter(|j| actor.deps.cache.is_complete(&j.video_id, &j.meta.lang))
            .map(|j| j.video_id.clone())
            .collect();
        for id in done {
            actor.queue.finished(&id);
        }
    }
    actor.advance();
    actor.sync();
    let mut tick = tokio::time::interval(POSITION_SAVE_EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    tick.tick().await;
    let mut cov_tick = tokio::time::interval(COVERAGE_SAVE_EVERY);
    cov_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    cov_tick.tick().await;
    loop {
        tokio::select! {
            msg = rx.recv() => match msg {
                Some(Msg::Cmd(c)) => actor.command(c).await,
                Some(Msg::Flush(ack)) => { let _ = ack.send(()); }
                Some(Msg::Quit) | None => break,
            },
            Some(e) = ended_rx.recv() => actor.run_ended(e).await,
            _ = tick.tick() => actor.save_if_playing(),
            _ = cov_tick.tick() => actor.coverage_tick(),
        }
    }
    // The window is closing: keep where the video was. The position is read
    // first, the save follows the stop. The active job stays `Running` in
    // the cache, so the next start continues it.
    let pos = actor.handle.playhead.get();
    actor.stop_run().await;
    if let Some(secs) = pos {
        actor.save(secs);
    }
    // A job whose `meta.json` was not there yet still gets written.
    actor.sync();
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
                // old video keeps where it was (as `Close` does). A run of
                // this same video in the background is that previous run.
                let pos = self.handle.playhead.get();
                let stopped = self.stop_run().await;
                self.settle_watched(stopped);
                if let Some(secs) = pos {
                    self.save(secs);
                }
                self.handle.playhead.bump();
                self.leave_watched();
                let opts = RunOptions {
                    from: from.clone(),
                    to: to.clone(),
                    refresh,
                    refresh_whisper,
                    start_secs,
                    pin_model: pin_model.clone(),
                    ..Default::default()
                };
                self.watch(input, from, to, pin_model, opts);
            }
            Command::Stop => {
                if let Some(id) = self.watched.clone() {
                    self.halt(&id, Halt::Pause).await;
                }
            }
            Command::Close => {
                // Stopping drains the run's events, so its video is known by
                // the time the position is saved. Only the watched video's run
                // stops: a background job of another video goes on.
                let pos = self.handle.playhead.get();
                if self
                    .active
                    .as_ref()
                    .is_some_and(|a| a.kind == Kind::Watching)
                {
                    let stopped = self.stop_run().await;
                    self.settle_watched(stopped);
                }
                if let Some(secs) = pos {
                    self.save(secs);
                }
                self.handle.playhead.bump();
                self.handle.stop();
                // The video is left: a complete one is done; an unfinished
                // one goes on in the background (`advance` picks it first).
                self.leave_watched();
                self.advance();
            }
            Command::RestorePrev {
                input,
                video_id,
                lang,
                from,
                pin_model,
                start_secs,
            } => {
                let stopped = self.stop_run().await;
                self.settle_watched(stopped);
                self.leave_watched();
                if let Err(e) = self.deps.cache.restore(&video_id, &lang) {
                    self.sink.push(RunEvent::Error {
                        message: e.to_string(),
                    });
                }
                self.handle.playhead.bump();
                let opts = RunOptions {
                    from: from.clone(),
                    to: Some(lang.clone()),
                    pin_model: pin_model.clone(),
                    start_secs,
                    ..Default::default()
                };
                self.watch(input, from, Some(lang), pin_model, opts);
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
                return;
            }
            Command::SavePosition(secs) => {
                self.save(secs);
                return;
            }
            Command::Pause(id) => self.halt(&id, Halt::Pause).await,
            Command::Cancel(id) => self.halt(&id, Halt::Cancel).await,
            Command::Resume(id) => {
                if !self.queue.resume(&id) && self.queue.get(&id).is_none() {
                    // A partial translation that never was a job.
                    if let Some((input, lang)) = self.job_less(&id) {
                        self.queue.enqueue(&id, &input, &lang, None, None);
                    }
                }
                self.advance();
            }
            Command::Enqueue {
                input,
                from,
                to,
                refresh,
                refresh_whisper,
            } => self.enqueue_only(&input, from, to, (refresh, refresh_whisper)),
            Command::PauseAll => {
                // The watched video's run stops too; the player is not touched.
                let running = self.active.as_ref().map(|a| a.job_id.clone());
                if running
                    .as_deref()
                    .is_some_and(|id| self.queue.get(id).is_some())
                {
                    self.stop_run().await;
                }
                self.queue.pause_all();
                self.advance();
            }
            Command::Delete(id) => self.delete(&id).await,
            Command::DeleteLangs { id, langs } => self.delete_langs(&id, &langs).await,
            Command::DeleteSeen { id, langs } => {
                let nothing_else = self
                    .deps
                    .cache
                    .listing()
                    .ok()
                    .and_then(|l| l.into_iter().find(|l| l.id == id))
                    .is_none_or(|l| l.langs.iter().all(|(c, _)| langs.contains(c)));
                if nothing_else {
                    self.delete(&id).await;
                } else {
                    self.delete_langs(&id, &langs).await;
                }
            }
            Command::ClearCache => self.clear_cache().await,
            Command::StopAll => {
                self.quiesce().await;
                *self
                    .shared
                    .stopped
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) += 1;
                self.handle.ctx.request_repaint();
            }
        }
        self.sync();
    }

    /// The video opened in the player gets the run with the player, and the
    /// front of the queue.
    fn watch(
        &mut self,
        input: String,
        from: Option<String>,
        to: Option<String>,
        pin_model: Option<String>,
        opts: RunOptions,
    ) {
        let id = self
            .deps
            .cache
            .resolve_id(&input)
            .unwrap_or_else(|_| input.clone());
        let lang = Config::load_or_init(&self.deps.config_path)
            .unwrap_or_default()
            .with_langs(from.clone(), to)
            .target_lang;
        self.queue.watch(&id, &input, &lang, from, pin_model);
        // The player's own options rule now.
        self.refresh_once.remove(&id);
        self.watched = Some(id.clone());
        self.start_run(Kind::Watching, id, lang, input, opts);
    }

    /// Translate-only: the video becomes a queued job at the back.
    fn enqueue_only(
        &mut self,
        input: &str,
        from: Option<String>,
        to: Option<String>,
        refresh: (bool, bool),
    ) {
        let id = match self.deps.cache.try_resolve_id(input) {
            Ok(Some(id)) => id,
            _ => {
                self.notice(text::tx().enqueue_no_id.to_string());
                return;
            }
        };
        // A video already running or waiting keeps its job (and its
        // direction); the user is told instead of it being changed.
        if self
            .queue
            .get(&id)
            .is_some_and(|j| matches!(j.meta.state, JobState::Running | JobState::Queued))
        {
            // A redo is not silently dropped: the note says it was not added.
            let note = if refresh == (false, false) {
                text::tx().enqueue_dup
            } else {
                text::tx().enqueue_dup_refresh
            };
            self.notice(note.to_string());
            return;
        }
        // Only what this request asks counts; an older ask of the same video
        // must not linger into a plain one.
        if refresh == (false, false) {
            self.refresh_once.remove(&id);
        } else {
            self.refresh_once.insert(id.clone(), refresh);
        }
        let lang = Config::load_or_init(&self.deps.config_path)
            .unwrap_or_default()
            .with_langs(from.clone(), to)
            .target_lang;
        self.queue.enqueue(&id, input, &lang, from, None);
        self.advance();
    }

    /// A plain message for the user.
    fn notice(&self, msg: String) {
        self.shared
            .notices
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(msg);
        self.handle.ctx.request_repaint();
    }

    /// Input and language to resume a partial translation that has no job.
    fn job_less(&self, id: &str) -> Option<(String, String)> {
        let listing = self.deps.cache.listing().ok()?;
        let l = listing.iter().find(|l| l.id == id)?;
        let input = super::launcher::open_input(l)?;
        let lang = match l.langs.iter().find(|(_, complete)| !complete) {
            Some((lang, _)) => lang.clone(),
            None if l.langs.is_empty() => {
                Config::load_or_init(&self.deps.config_path)
                    .unwrap_or_default()
                    .target_lang
            }
            None => return None,
        };
        Some((input, lang))
    }

    /// Pauses or cancels a job; its run (if it is the one running) stops and
    /// the next job goes on.
    async fn halt(&mut self, id: &str, how: Halt) {
        if self.active.as_ref().is_some_and(|a| a.job_id == id) {
            self.stop_run().await;
        }
        match how {
            Halt::Pause => self.queue.pause(id),
            Halt::Cancel => {
                self.refresh_once.remove(id);
                self.queue.cancel(id)
            }
        };
        self.advance();
    }

    /// The watched video is left. A complete one is done (its job ends); an
    /// unfinished one keeps its job, so it goes on in the background.
    fn leave_watched(&mut self) {
        if let Some(id) = self.watched.take()
            && let Some(job) = self.queue.get(&id)
            && self.deps.cache.is_complete(&id, &job.meta.lang)
        {
            self.refresh_once.remove(&id);
            self.queue.finished(&id);
        }
    }

    /// What a command-stopped run of the watched video says: one that ended
    /// in an error must not be handed to the background (it would only fail
    /// again, and ask the same question again).
    fn settle_watched(&mut self, stopped: Option<Stopped>) {
        let Some(st) = stopped else { return };
        if st.kind == Kind::Watching && (st.live.error.is_some() || st.live.whisper_missing) {
            let msg = failure_message(&st.live);
            self.fail_job(&st.job_id, msg);
        }
    }

    /// The job failed. Without a `meta.json` there is no card to show it on
    /// and nowhere to save it: the job is dropped instead of retried forever.
    fn fail_job(&mut self, id: &str, msg: String) {
        self.refresh_once.remove(id);
        if self.deps.cache.read_meta(id).is_some() {
            self.queue.failed(id, msg);
        } else {
            self.queue.remove(id);
            self.unsaved.retain(|u| u != id);
        }
    }

    /// The run is fully gone before a single file is removed, so nothing
    /// writes the video's folder again.
    async fn delete(&mut self, id: &str) {
        if self.active.as_ref().is_some_and(|a| a.job_id == id) {
            self.stop_run().await;
        }
        if self.watched.as_deref() == Some(id) {
            // As `Close`, without handing the video to the background.
            self.watched = None;
            self.handle.playhead.bump();
            self.handle.stop();
        }
        let job = self.queue.get(id).cloned();
        self.queue.remove(id);
        self.refresh_once.remove(id);
        self.unsaved.retain(|u| u != id);
        // The job's removal needs no write: the folder goes next.
        self.queue.changed();
        let ok = match self.deps.cache.rm(id, None) {
            Ok(_) => true,
            Err(_) => {
                // The folder (and its `meta.json`, with the job) is still
                // there: keep the job, as a failed one with the reason, so
                // neither the card nor the next start loses it silently.
                if let Some(j) = job
                    && self.deps.cache.read_meta(id).is_some()
                {
                    self.queue.enqueue(
                        id,
                        &j.input,
                        &j.meta.lang,
                        j.meta.from.clone(),
                        j.meta.pin_model.clone(),
                    );
                    self.queue.failed(id, text::tx().job_err_delete.to_string());
                }
                false
            }
        };
        self.shared
            .deleted
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((id.to_string(), ok));
        self.handle.ctx.request_repaint();
        self.advance();
    }

    /// Library → delete some languages of a video. As [`Self::delete`], the
    /// run is gone before a file is removed; the video itself stays.
    async fn delete_langs(&mut self, id: &str, langs: &[String]) {
        if self.active.as_ref().is_some_and(|a| a.job_id == id) {
            self.stop_run().await;
        }
        if self
            .queue
            .get(id)
            .is_some_and(|j| langs.contains(&j.meta.lang))
        {
            self.queue.remove(id);
            self.unsaved.retain(|u| u != id);
            self.queue.changed();
        }
        let mut ok = true;
        for lang in langs {
            ok &= self.deps.cache.rm(id, Some(lang)).is_ok();
        }
        self.shared
            .deleted
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((id.to_string(), ok));
        self.handle.ctx.request_repaint();
        self.advance();
    }

    /// Settings → clear cache. The run is gone before a file is removed, and
    /// no job outlives the cache it was working on (a queued one would start
    /// translating the cleared videos again).
    async fn clear_cache(&mut self) {
        // The same path guard as `uninstall`: nothing is stopped or removed
        // for a root that is not ours.
        if !crate::uninstall::is_safe_target(self.deps.cache.root()) {
            self.shared
                .cleared
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(Err(text::tx().set_action_failed.to_string()));
            self.handle.ctx.request_repaint();
            return;
        }
        self.quiesce().await;
        let r = self.deps.cache.clear().map_err(|e| e.to_string());
        self.shared
            .cleared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(r);
        self.handle.ctx.request_repaint();
    }

    /// The run is gone, the player is told to stop and no job is left, so
    /// nothing writes into the cache any more.
    async fn quiesce(&mut self) {
        self.stop_run().await;
        if self.watched.take().is_some() {
            self.handle.playhead.bump();
            self.handle.stop();
        }
        let ids: Vec<String> = self.queue.iter().map(|j| j.video_id.clone()).collect();
        for id in ids {
            self.queue.remove(&id);
        }
        self.queue.changed();
        self.unsaved.clear();
        self.refresh_once.clear();
    }

    /// Starts the next job in the background, unless a run is going.
    fn advance(&mut self) {
        if self.active.is_some() {
            return;
        }
        let Next::Start(id) = self.queue.next() else {
            return;
        };
        let Some(job) = self.queue.get(&id).cloned() else {
            return;
        };
        self.queue.start(&id);
        let opts = self.job_options(&id, &job);
        self.start_run(Kind::Background, id, job.meta.lang, job.input, opts);
    }

    /// How a background job runs; a refresh asked with its `Enqueue` counts once.
    fn job_options(&mut self, id: &str, job: &Job) -> RunOptions {
        // Kept until the run did some work (see `stop_run`) or the job ends.
        let (refresh, refresh_whisper) = self.refresh_once.get(id).copied().unwrap_or_default();
        RunOptions {
            from: job.meta.from.clone(),
            to: Some(job.meta.lang.clone()),
            pin_model: job.meta.pin_model.clone(),
            refresh,
            refresh_whisper,
            start_secs: 0,
            ..Default::default()
        }
    }

    /// A run ended by itself.
    async fn run_ended(&mut self, e: Ended) {
        if self.active.as_ref().is_none_or(|a| a.run_id != e.run_id) {
            // A run already stopped by a command.
            return;
        }
        let Some(st) = self.stop_run().await else {
            return;
        };
        if matches!(e.end, End::Finished | End::Failed) {
            self.refresh_once.remove(&st.job_id);
        }
        match e.end {
            End::Finished => {
                if self.deps.cache.is_complete(&st.job_id, &st.lang) {
                    self.queue.finished(&st.job_id);
                } else if st.kind == Kind::Background {
                    // Done, but not all of it: say why on the card.
                    let msg = failure_message(&st.live);
                    self.fail_job(&st.job_id, msg);
                }
                // A watched run that ends unfinished (the player was closed,
                // or the stream ended early) keeps its job `Running`: it is
                // next, so `advance` goes on with it in the background now.
            }
            End::Failed => {
                let msg = failure_message(&st.live);
                self.fail_job(&st.job_id, msg);
            }
            End::Interrupted => {}
        }
        self.advance();
        self.sync();
    }

    fn start_run(
        &mut self,
        kind: Kind,
        job_id: String,
        lang: String,
        input: String,
        mut opts: RunOptions,
    ) {
        self.run_seq += 1;
        let run_id = self.run_seq;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<RunEvent>();
        *self.run_tx.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx.clone());
        opts.events = Some(tx);
        opts.no_play = self.no_play || kind == Kind::Background;
        if kind == Kind::Background {
            opts.start_secs = 0;
        }
        let live: Arc<Mutex<Live>> = Arc::default();
        let (lv, sink, pending) = (live.clone(), self.sink.clone(), self.pending.clone());
        let (forwarder_done, mut done_rx) = oneshot::channel::<()>();
        let (end_tx, mut end_rx) = oneshot::channel::<End>();
        let ended_tx = self.ended_tx.clone();
        let forward = move |e: RunEvent| {
            {
                let mut l = lv.lock().unwrap_or_else(|e| e.into_inner());
                match &e {
                    RunEvent::VideoInfo { duration_secs, .. } => l.duration = *duration_secs,
                    RunEvent::Translated { ranges, .. } => {
                        l.covered = Some(coverage_secs(ranges));
                        l.dirty = true;
                    }
                    RunEvent::Error { message } => l.error = Some(message.clone()),
                    RunEvent::Finished(r) => l.untranslated = r.untranslated,
                    RunEvent::WhisperMissing { .. } if kind == Kind::Background => {
                        l.whisper_missing = true;
                    }
                    _ => {}
                }
            }
            match kind {
                Kind::Watching => sink.push(e),
                // Nobody is there to see it: the answer is "no", and nothing
                // else reaches the player's screen.
                Kind::Background => {
                    if matches!(e, RunEvent::WhisperMissing { .. }) {
                        let reply = pending.lock().unwrap_or_else(|e| e.into_inner()).take();
                        if let Some(reply) = reply {
                            let _ = reply.send(false);
                        }
                    }
                }
            }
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
                    end = &mut end_rx => {
                        while let Ok(e) = rx.try_recv() {
                            forward(e);
                        }
                        let _ = ended_tx.send(Ended {
                            run_id,
                            end: end.unwrap_or(End::Failed),
                        });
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
            // The report and the error already went out as events.
            let end = match run_until(&input, opts, &deps, stop).await {
                Ok(Outcome::Finished(_)) => End::Finished,
                Ok(Outcome::Interrupted) => End::Interrupted,
                Err(_) => End::Failed,
            };
            let _ = end_tx.send(end);
        });
        self.active = Some(Active {
            run_id,
            kind,
            job_id,
            lang,
            stop,
            task,
            forwarder,
            forwarder_done,
            live,
        });
    }

    /// Stops the run (if any) and waits until it is completely gone.
    async fn stop_run(&mut self) -> Option<Stopped> {
        let a = self.active.take()?;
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
        let mut live = a.live.lock().unwrap_or_else(|e| e.into_inner()).clone();
        // The last value, whatever the throttle still held back.
        if live.dirty {
            self.write_coverage(&a.job_id, &a.lang, &mut live);
        }
        // The refresh did its work once something was translated; a run
        // stopped before that leaves the ask for the next start.
        if live.covered.is_some() {
            self.refresh_once.remove(&a.job_id);
        }
        Some(Stopped {
            job_id: a.job_id,
            kind: a.kind,
            lang: a.lang,
            live,
        })
    }

    fn write_coverage(&self, job_id: &str, lang: &str, live: &mut Live) {
        if let Some(secs) = live.covered
            && self.deps.cache.set_coverage(job_id, lang, secs).is_ok()
        {
            live.dirty = false;
        }
    }

    /// Progress goes to the cache at most every [`COVERAGE_SAVE_EVERY`].
    fn coverage_tick(&mut self) {
        let mut wrote = false;
        if let Some(a) = &self.active {
            let mut l = a.live.lock().unwrap_or_else(|e| e.into_inner());
            if l.dirty {
                self.write_coverage(&a.job_id, &a.lang, &mut l);
                wrote = !l.dirty;
            }
        }
        // Idle: nothing to write, nothing to read.
        if wrote || !self.unsaved.is_empty() {
            self.sync();
        }
    }

    /// Writes what the queue changed to the cache, and updates the views.
    fn sync(&mut self) {
        for (id, _) in self.queue.changed() {
            if !self.unsaved.contains(&id) {
                self.unsaved.push(id);
            }
        }
        let cache = self.deps.cache.clone();
        let queue = &self.queue;
        self.unsaved.retain(|id| {
            let job = queue.get(id).map(|j| j.meta.clone());
            match cache.set_job(id, job.clone()) {
                // The run has not created `meta.json` yet: try again later.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => job.is_some(),
                Err(e) => {
                    if std::env::var_os("CHEVREN_DEBUG").is_some() {
                        eprintln!("gui: job not saved: {e}");
                    }
                    false
                }
                Ok(()) => false,
            }
        });
        self.refresh_views();
    }

    fn refresh_views(&mut self) {
        let live = self.active.as_ref().map(|a| {
            (
                a.job_id.clone(),
                a.live.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            )
        });
        let views: Vec<JobView> = self
            .queue
            .iter()
            .map(|j| {
                let meta = self.deps.cache.read_meta(&j.video_id);
                let mut covered = meta
                    .as_ref()
                    .and_then(|m| m.covered_secs.get(&j.meta.lang).copied())
                    .unwrap_or(0);
                let mut duration = meta.as_ref().and_then(|m| m.duration_secs);
                if let Some((id, l)) = &live
                    && *id == j.video_id
                {
                    covered = l.covered.unwrap_or(covered);
                    duration = duration.or(l.duration);
                }
                JobView {
                    video_id: j.video_id.clone(),
                    state: j.meta.state,
                    percent: percent(covered, duration, false),
                    error: j.meta.error.clone(),
                }
            })
            .collect();
        if views != self.views {
            *self.shared.jobs.lock().unwrap_or_else(|e| e.into_inner()) = views.clone();
            self.views = views;
            self.handle.ctx.request_repaint();
        }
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
        let Some(id) = &self.watched else { return };
        if let Err(e) = self.deps.cache.set_position(id, secs)
            && std::env::var_os("CHEVREN_DEBUG").is_some()
        {
            eprintln!("gui: position not saved: {e}");
        }
    }
}

/// Why a job did not finish, in a few words.
fn failure_message(live: &Live) -> String {
    if live.whisper_missing {
        text::tx().job_err_whisper_missing.to_string()
    } else if let Some(e) = &live.error {
        e.clone()
    } else if live.untranslated > 0 {
        text::job_err_untranslated(live.untranslated)
    } else {
        text::tx().job_err_unknown.to_string()
    }
}

#[derive(Clone, Copy)]
enum Halt {
    Pause,
    Cancel,
}

#[cfg(test)]
mod tests;
