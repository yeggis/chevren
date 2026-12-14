//! End-to-end `run`: metadata, caption selection, progressive translation and playback.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::future::BoxFuture;

use crate::asr::audio::{
    AudioError, AudioInput, DEFAULT_CONTEXT_MS, RealSpawner, Spawner, Windower,
};
use crate::asr::model::{Answer, ModelError, StdinAnswer, ensure_model_with};
use crate::asr::whisper::WhisperTranscriber;
use crate::asr::{AsrError, Transcriber};
use crate::cache::{Cache, ResumeKey};
use crate::config::{Config, ConfigError, SubtitleStyle, WhisperConfig};
use crate::cue::{Cue, Origin};
use crate::events::{RunEvent, Stage, send};
use crate::flow::{
    AbortOnDrop, AsrParams, FIRST_WINDOW_MS, Mode, Publisher, asr_stage, retranslate_pending,
    translate_auto_lazy, translate_auto_runs, translate_stage,
};
use crate::merge::{SourcePlan, plan_sources};
use crate::messages;
use crate::player::{Mpv, PlayerError, SubPlayer};
use crate::resume::{pending_source_runs, pending_whisper_runs, restore};
use crate::schedule::CancelToken;
use crate::source::SourceError;
use crate::source::local::{as_local_file, local_info};
use crate::source::youtube::{TrackChoice, VideoInfo, fetch_info, fetch_text, select_track};
use crate::subtitle::SubtitleError;
use crate::subtitle::srt::write_srt_atomic;
use crate::subtitle::vtt::{clean_auto, parse_vtt};
use crate::translate::EngineChain;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Source(#[from] SourceError),
    #[error("no captions available")]
    NoCaptions,
    #[error(transparent)]
    Player(#[from] PlayerError),
    #[error(transparent)]
    Subtitle(#[from] SubtitleError),
    #[error(transparent)]
    Model(#[from] ModelError),
    #[error(transparent)]
    Asr(#[from] AsrError),
    #[error(transparent)]
    Audio(#[from] AudioError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl AppError {
    /// YouTube asked for a signed-in session.
    pub fn is_sign_in_block(&self) -> bool {
        matches!(
            self,
            AppError::Source(SourceError::SignInRequired)
                | AppError::Audio(AudioError::SignInRequired)
        )
    }

    /// Text shown to the user, in the interface language.
    pub fn user_message(&self) -> String {
        match self {
            AppError::Config(ConfigError::NoEngine) => messages::mx().err_no_engine.into(),
            AppError::Config(e) => messages::err_config_text(e),
            AppError::Source(SourceError::YtDlpMissing) => messages::mx().err_ytdlp_missing.into(),
            AppError::Source(SourceError::SignInRequired)
            | AppError::Audio(AudioError::SignInRequired) => messages::mx().err_yt_sign_in.into(),
            AppError::Source(e) => messages::err_source_text(e),
            AppError::NoCaptions => messages::mx().err_no_captions.into(),
            AppError::Player(PlayerError::MpvMissing) => messages::mx().err_mpv_missing.into(),
            AppError::Player(PlayerError::Unsupported) => {
                messages::mx().err_player_unsupported.into()
            }
            AppError::Player(e) => messages::err_player_text(e),
            AppError::Subtitle(e) => messages::err_subtitle_text(e),
            AppError::Model(e) => e.to_string(),
            AppError::Asr(e) => messages::err_asr(&e.to_string()),
            AppError::Audio(e) => messages::err_audio(&e.to_string()),
            AppError::Io(e) => messages::err_io(e),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct RunOptions {
    pub no_play: bool,
    pub from: Option<String>,
    pub to: Option<String>,
    /// Drop this video/language from the cache first and regenerate it.
    pub refresh: bool,
    /// Redo only the Whisper part; caption-derived cues are kept.
    pub refresh_whisper: bool,
    /// Start playing (and, with Whisper, transcribing) this many seconds in.
    pub start_secs: u64,
    /// Progress listener (the GUI); the CLI passes none.
    pub events: Option<crate::events::EventTx>,
    /// Ask this model first (it must be among the configured ones).
    pub pin_model: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunReport {
    pub video_id: String,
    pub lang: String,
    pub untranslated: usize,
    pub from_cache: bool,
    pub first_sub_after: Option<Duration>,
}

type InfoFn = Box<dyn Fn(&str) -> BoxFuture<'static, Result<VideoInfo, SourceError>> + Send + Sync>;
type FetchFn = Box<dyn Fn(&str) -> BoxFuture<'static, Result<String, SourceError>> + Send + Sync>;
pub type PlayerFn = Box<
    dyn Fn(
            &str,
            &Path,
            &SubtitleStyle,
            u64,
            &Path,
        ) -> BoxFuture<'static, Result<Box<dyn SubPlayer>, PlayerError>>
        + Send
        + Sync,
>;

/// Source of the answers a run needs (stdin on the CLI, a dialog in the GUI).
pub type AnswerFn = Box<dyn Fn() -> Box<dyn Answer> + Send + Sync>;
type TranscriberFn = Box<
    dyn Fn(
            &WhisperConfig,
            Box<dyn Answer>,
        ) -> BoxFuture<'static, Result<Arc<dyn Transcriber>, AppError>>
        + Send
        + Sync,
>;
type SpawnerFn = Box<dyn Fn() -> Box<dyn Spawner> + Send + Sync>;
type PlayheadFn = Box<dyn Fn(&Path, u64, CancelToken, CancelToken) -> Playhead + Send + Sync>;

/// The playback position feed. `cancel` is triggered when the player goes
/// away; `lost` when no position can be read (the run stops throttling).
pub struct Playhead {
    pub rx: tokio::sync::watch::Receiver<u64>,
    /// Seeks the observer noticed (none: the feed cannot tell).
    pub seek: Option<tokio::sync::watch::Receiver<crate::schedule::SeekSignal>>,
    pub _guard: Option<AbortOnDrop>,
}

pub struct Deps {
    pub config_path: PathBuf,
    pub cache: Cache,
    pub info: InfoFn,
    pub fetch: FetchFn,
    /// `None` builds the chain from the config.
    pub chain: Option<EngineChain>,
    pub player: PlayerFn,
    /// Loads (and if needed downloads) the speech model.
    pub transcriber: TranscriberFn,
    /// Builds the audio decoder used by the windower.
    pub spawner: SpawnerFn,
    pub playhead: PlayheadFn,
    /// Asks the user yes/no questions (model download).
    pub answer: AnswerFn,
}

impl Deps {
    pub fn real() -> Deps {
        Deps {
            config_path: Config::default_path(),
            cache: Cache::new(Cache::default_root()),
            info: Box::new(|u| {
                let u = u.to_string();
                Box::pin(async move {
                    match as_local_file(&u) {
                        Some(p) => local_info(&p).await,
                        None => fetch_info(&u).await,
                    }
                })
            }),
            fetch: Box::new(|u| {
                let u = u.to_string();
                Box::pin(async move { fetch_text(&u).await })
            }),
            chain: None,
            player: Box::new(|media, socket, style, start_secs, overrides| {
                let (m, s, st) = (media.to_string(), socket.to_path_buf(), style.clone());
                let o = overrides.to_path_buf();
                Box::pin(async move {
                    let mpv = Mpv::launch(&m, &s, &st, start_secs, &o).await?;
                    Ok(Box::new(mpv) as Box<dyn SubPlayer>)
                })
            }),
            transcriber: Box::new(|cfg, mut answer| {
                let cfg = cfg.clone();
                Box::pin(async move {
                    // Download and prompt are plain async work, so dropping
                    // this future (cancelled run) stops them. Only the final
                    // model load needs a blocking thread.
                    let interactive = answer.can_ask();
                    let path = ensure_model_with(&cfg.model, interactive, &mut *answer).await?;
                    let t = tokio::task::spawn_blocking(move || {
                        WhisperTranscriber::new(&path, cfg.use_gpu)
                    })
                    .await
                    .map_err(|e| std::io::Error::other(e.to_string()))??;
                    Ok(Arc::new(t) as Arc<dyn Transcriber>)
                })
            }),
            spawner: Box::new(|| Box::new(RealSpawner)),
            playhead: Box::new(real_playhead),
            answer: Box::new(|| Box::new(StdinAnswer)),
        }
    }
}

/// Follows mpv's `time-pos` over a second IPC connection.
pub(crate) fn real_playhead(
    socket: &Path,
    start_ms: u64,
    closed: CancelToken,
    lost: CancelToken,
) -> Playhead {
    let (tx, rx) = tokio::sync::watch::channel(start_ms);
    let (seek_tx, seek) = tokio::sync::watch::channel(crate::schedule::SeekSignal::default());
    let socket = socket.to_path_buf();
    let h = tokio::spawn(async move {
        if crate::player::mpv::run_time_pos_observer(socket, tx, seek_tx).await {
            closed.cancel();
        } else {
            lost.cancel();
        }
    });
    Playhead {
        rx,
        seek: Some(seek),
        _guard: Some(AbortOnDrop(h)),
    }
}

fn socket_path() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join(format!("chevren-mpv-{}.sock", std::process::id()))
}

/// Plays a finished subtitle file and waits for the player to exit.
async fn play_static(
    launch: PlayerLaunch,
    socket: &Path,
    srt: &Path,
    events: &Option<crate::events::EventTx>,
) -> Result<(), AppError> {
    let mut player = launch.await?;
    let res = player.add_sub(srt).await;
    match res {
        Ok(()) => {
            announce_ready(events);
            player.wait().await
        }
        Err(PlayerError::Closed) => {}
        Err(e) => return Err(e.into()),
    }
    let _ = std::fs::remove_file(socket);
    Ok(())
}

/// A finished track is on screen: the window shows it as it is and stops
/// saying "translating" for the whole time the video plays.
fn announce_ready(events: &Option<crate::events::EventTx>) {
    send(events, RunEvent::FirstSub);
    send(events, RunEvent::TranslationDone);
}

/// A player launched in the background while metadata is still loading.
type PlayerLaunch = Pin<Box<dyn Future<Output = Result<Box<dyn SubPlayer>, AppError>> + Send>>;

fn spawn_player(
    deps: &Deps,
    media: &str,
    socket: &Path,
    style: &SubtitleStyle,
    start_secs: u64,
) -> PlayerLaunch {
    let overrides = crate::subtitle_overrides::SubtitleOverrides::path_beside(&deps.config_path);
    let fut = (deps.player)(media, socket, style, start_secs, &overrides);
    let mut guard = LaunchGuard {
        handle: Some(tokio::spawn(fut)),
        socket: socket.to_path_buf(),
    };
    Box::pin(async move {
        let res = match guard.handle.as_mut() {
            Some(h) => h.await,
            None => return Err(AppError::Io(std::io::Error::other("player already taken"))),
        };
        // Finished: the player (if any) now belongs to the caller.
        guard.handle.take();
        match res {
            Ok(r) => r.map_err(AppError::from),
            Err(e) => Err(AppError::Io(std::io::Error::other(e.to_string()))),
        }
    })
}

/// Cleans up a player launch that is dropped before it was awaited to the
/// end (an early error in `run`): the task is aborted, which drops the
/// half-started mpv (`kill_on_drop`), and its socket and shader file go.
struct LaunchGuard {
    handle: Option<tokio::task::JoinHandle<Result<Box<dyn SubPlayer>, PlayerError>>>,
    socket: PathBuf,
}

impl Drop for LaunchGuard {
    fn drop(&mut self) {
        if let Some(h) = self.handle.take() {
            h.abort();
            let _ = std::fs::remove_file(&self.socket);
            let _ = std::fs::remove_file(self.socket.with_extension("glsl"));
        }
    }
}

fn parse_track(text: &str, origin: Origin, clean: bool) -> Result<Vec<Cue>, AppError> {
    let cues = parse_vtt(text, origin)?;
    let cues = if clean { clean_auto(cues) } else { cues };
    if cues.is_empty() {
        return Err(AppError::NoCaptions);
    }
    Ok(cues)
}

/// With `CHEVREN_DEBUG=1`, prints the elapsed time at a startup stage.
pub(crate) fn stage(started: Instant, name: &str) {
    if std::env::var_os("CHEVREN_DEBUG").is_some() {
        eprintln!(
            "[chevren debug] t={}ms {name}",
            started.elapsed().as_millis()
        );
    }
}

/// Starts the transcriber load on its own task so it overlaps with mpv's
/// start-up and the first audio read. The guard aborts it on early exit.
fn spawn_load(
    deps: &Deps,
    cfg: &WhisperConfig,
) -> (
    AbortOnDrop,
    impl Future<Output = Result<Arc<dyn Transcriber>, AppError>>,
) {
    let fut = (deps.transcriber)(cfg, (deps.answer)());
    let (tx, rx) = tokio::sync::oneshot::channel();
    let guard = AbortOnDrop(tokio::spawn(async move {
        let _ = tx.send(fut.await);
    }));
    let load = async move {
        rx.await
            .unwrap_or_else(|_| Err(AppError::Io(std::io::Error::other("model loader stopped"))))
    };
    (guard, load)
}

/// Keeps the channel next to the video's meta (first write wins).
fn save_channel(cache: &Cache, info: &VideoInfo) {
    let _ = cache.set_channel(
        &info.id,
        info.channel_name(),
        info.channel_link().as_deref(),
    );
}

/// Remembers the video length for the launcher (best effort).
fn save_duration(cache: &Cache, video_id: &str, ms: Option<u64>) {
    if let Some(ms) = ms {
        let _ = cache.set_duration(video_id, ms / 1000);
    }
}

/// Milliseconds from yt-dlp/ffprobe seconds; `None` for missing, negative,
/// NaN or infinite values.
fn duration_ms(secs: Option<f64>) -> Option<u64> {
    secs.filter(|d| d.is_finite() && *d >= 0.0)
        .map(|d| (d * 1000.0) as u64)
}

/// How `run_until` ended.
#[derive(Debug)]
pub enum Outcome {
    Finished(RunReport),
    /// `stop` fired first. Nothing is marked complete (`tr.done` is only
    /// written at the end of a finished run); what was published stays as the
    /// partial track and the next run resumes from it.
    Interrupted,
}

/// `run`, ended early when `stop` resolves (a termination signal). Dropping
/// the run future is the same teardown as an early error: mpv is killed
/// (`kill_on_drop`), the audio/engine children and observers go with their
/// tasks, and the mpv socket and glass-shader file are removed here (killing
/// mpv leaves the socket behind).
pub async fn run_until(
    input: &str,
    opts: RunOptions,
    deps: &Deps,
    stop: impl Future<Output = ()>,
) -> Result<Outcome, AppError> {
    tokio::select! {
        r = run(input, opts, deps) => r.map(Outcome::Finished),
        () = stop => {
            let socket = socket_path();
            let _ = std::fs::remove_file(&socket);
            let _ = std::fs::remove_file(socket.with_extension("glsl"));
            Ok(Outcome::Interrupted)
        }
    }
}

pub async fn run(input: &str, opts: RunOptions, deps: &Deps) -> Result<RunReport, AppError> {
    let events = opts.events.clone();
    let res = run_inner(input, opts, deps).await;
    match &res {
        Ok(r) => send(&events, RunEvent::Finished(r.clone())),
        Err(e) => {
            if e.is_sign_in_block() {
                send(&events, RunEvent::SignInRequired);
            }
            send(
                &events,
                RunEvent::Error {
                    message: e.user_message(),
                },
            );
        }
    }
    res
}

async fn run_inner(input: &str, opts: RunOptions, deps: &Deps) -> Result<RunReport, AppError> {
    let started = Instant::now();
    let events = opts.events.clone();
    let stage_event = |stage: Stage| {
        send(
            &events,
            RunEvent::Stage {
                stage,
                since: Instant::now(),
            },
        )
    };
    let mut cfg =
        Config::load_or_init(&deps.config_path)?.with_langs(opts.from.clone(), opts.to.clone());
    // Height/size the user adjusted while watching (separate file).
    cfg.subtitle = crate::subtitle_overrides::merged_style(&deps.config_path, cfg.subtitle);
    crate::source::auth::set_current(cfg.youtube.clone());
    if std::env::var_os("CHEVREN_DEBUG").is_some() {
        eprintln!(
            "[chevren debug] YouTube oturumu: {}",
            cfg.youtube.log_label()
        );
    }
    // mpv takes seconds to start and load the stream, so it starts now and
    // overlaps with the yt-dlp lookup and the first translation request.
    let socket = socket_path();
    let has_player = !opts.no_play;
    let launch =
        has_player.then(|| spawn_player(deps, input, &socket, &cfg.subtitle, opts.start_secs));
    let info = (deps.info)(input).await?;
    stage(started, "info");
    send(
        &events,
        RunEvent::VideoInfo {
            video_id: info.id.clone(),
            title: info.title.clone(),
            duration_secs: duration_ms(info.duration).map(|ms| ms / 1000),
        },
    );
    let lang = cfg.target_lang.clone();
    let srt = deps.cache.srt_path(&info.id, &lang);
    let source_name = as_local_file(input)
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| input.to_string());
    let kept = if opts.refresh {
        Some(deps.cache.refresh(&info.id, &lang)?)
    } else if opts.refresh_whisper {
        Some(deps.cache.refresh_whisper(&info.id, &lang)?)
    } else {
        None
    };
    if kept == Some(true) {
        eprintln!("{}", messages::mx().info_refresh_kept_prev);
    }
    let mut report = RunReport {
        video_id: info.id.clone(),
        lang: lang.clone(),
        untranslated: 0,
        from_cache: false,
        first_sub_after: None,
    };

    if deps.cache.is_complete(&info.id, &lang) {
        deps.cache
            .write_meta(&info.id, &info.title, &source_name, &lang, None)?;
        save_duration(&deps.cache, &info.id, duration_ms(info.duration));
        save_channel(&deps.cache, &info);
        report.from_cache = true;
        match launch {
            Some(l) => play_static(l, &socket, &srt, &events).await?,
            None => announce_ready(&events),
        }
        return Ok(report);
    }

    let choice = select_track(&info, &cfg.source_lang, &cfg.target_lang);
    let plan = plan_sources(choice, cfg.whisper.enabled).map_err(|_| AppError::NoCaptions)?;
    if let Some(dir) = srt.parent() {
        std::fs::create_dir_all(dir)?;
    }

    let mut mode: Option<Mode> = None;
    let track: Option<(String, Origin)> = match plan {
        SourcePlan::ChannelOnly(TrackChoice::Ready { url, .. }) => {
            stage_event(Stage::FetchingCaptions);
            let cues = parse_track(&(deps.fetch)(&url).await?, Origin::Channel, false)?;
            write_srt_atomic(&srt, &cues)?;
            deps.cache
                .write_meta(&info.id, &info.title, &source_name, &lang, Some("channel"))?;
            save_duration(&deps.cache, &info.id, duration_ms(info.duration));
            save_channel(&deps.cache, &info);
            deps.cache.mark_complete(&info.id, &lang)?;
            match launch {
                Some(l) => play_static(l, &socket, &srt, &events).await?,
                None => announce_ready(&events),
            }
            return Ok(report);
        }
        SourcePlan::ChannelOnly(TrackChoice::Translate { url, origin, .. }) => Some((url, origin)),
        SourcePlan::AutoThenWhisper(TrackChoice::Translate { url, origin, .. }) => {
            mode = Some(Mode::AutoThenWhisper);
            Some((url, origin))
        }
        SourcePlan::WhisperOnly => {
            mode = Some(Mode::WhisperOnly);
            None
        }
        SourcePlan::AutoThenWhisper(TrackChoice::Ready { .. }) => {
            return Err(AppError::NoCaptions);
        }
    };

    let built;
    // Same source and target language: nothing to translate, so the text is
    // laid out as is and no engine (or API key) is needed.
    let transcribe_only = cfg.source_lang == cfg.target_lang;
    let chain = match &deps.chain {
        _ if transcribe_only => {
            built = EngineChain::passthrough();
            &built
        }
        Some(c) => c,
        None => {
            cfg.require_engine()?;
            let mut c = EngineChain::from_config(&cfg.engines)?;
            if let Some(model) = &opts.pin_model {
                // A model that is not configured leaves the order as is.
                c.pin(model);
            }
            built = c;
            &built
        }
    };
    if chain.is_empty() {
        return Err(ConfigError::NoEngine.into());
    }
    if let Some(tx) = &events {
        chain.set_events(tx.clone());
    }
    let track_origin = track.as_ref().map(|t| t.1);
    let source = match track {
        Some((url, origin)) => {
            stage_event(Stage::FetchingCaptions);
            match parse_track(
                &(deps.fetch)(&url).await?,
                origin,
                matches!(origin, Origin::Auto),
            ) {
                Ok(c) => Some(c),
                // An empty auto track is as good as none when Whisper can step in.
                Err(AppError::NoCaptions) if mode.is_some() => {
                    mode = Some(Mode::WhisperOnly);
                    None
                }
                Err(e) => return Err(e),
            }
        }
        None => None,
    };
    stage(started, "vtt");
    let kind = match (mode, track_origin) {
        (Some(Mode::AutoThenWhisper), _) => "mixed",
        (Some(Mode::WhisperOnly), _) => "whisper",
        (None, Some(Origin::Auto)) => "auto",
        (None, _) => "channel",
    };
    deps.cache
        .write_meta(&info.id, &info.title, &source_name, &lang, Some(kind))?;
    save_duration(&deps.cache, &info.id, duration_ms(info.duration));
    save_channel(&deps.cache, &info);

    let window_ms = cfg.whisper.window_secs.max(1).saturating_mul(1000);
    let key = ResumeKey {
        source_lang: cfg.source_lang.clone(),
        first_ms: if mode.is_some() {
            FIRST_WINDOW_MS.min(window_ms)
        } else {
            0
        },
        window_ms: if mode.is_some() { window_ms } else { 0 },
    };
    let resumed = deps
        .cache
        .read_cues(&info.id, &lang)
        .ok()
        .flatten()
        .and_then(|f| restore(&f, &key, mode.is_some()));

    let cancel = CancelToken::new();
    let lost = CancelToken::new();
    // Model download/load overlaps with mpv's start-up.
    if mode.is_some() {
        stage_event(Stage::Preparing {
            model: cfg.whisper.model.clone(),
        });
    }
    let loader = mode.map(|_| spawn_load(deps, &cfg.whisper));

    let player = match launch {
        Some(l) => Some(l.await?),
        None => None,
    };
    stage(started, "player ready");
    let playhead = (mode.is_some() && has_player).then(|| {
        (deps.playhead)(
            &socket,
            opts.start_secs.saturating_mul(1000),
            cancel.clone(),
            lost.clone(),
        )
    });
    let ph_rx = playhead.as_ref().map(|p| p.rx.clone());
    let seek_rx = playhead.as_ref().and_then(|p| p.seek.clone());

    let publisher = Publisher::new(
        srt.clone(),
        deps.cache.clone(),
        info.id.clone(),
        lang.clone(),
        true,
        player,
        started,
        cancel.clone(),
    );
    let publisher = &publisher;
    chain.set_cancel(cancel.clone());
    publisher.set_key(key);
    if let Some(tx) = &events {
        publisher.set_events(tx.clone());
    }
    // Continue where an earlier, unfinished run stopped: its subtitles show
    // at once, only what is missing is transcribed and translated.
    let pending_runs = resumed
        .as_ref()
        .zip(source.as_ref())
        .map(|(r, src)| pending_source_runs(src, r));
    if let Some(r) = &resumed {
        publisher.restore(r);
        // Nothing left to translate: a saved source-language caption line
        // that no source line explains any more must not linger.
        if pending_runs.as_ref().is_some_and(Vec::is_empty) {
            publisher.apply_auto(&[]);
        }
        let lines = pending_runs.iter().flatten().map(Vec::len).sum::<usize>()
            + pending_whisper_runs(&r.cues)
                .iter()
                .map(Vec::len)
                .sum::<usize>();
        eprintln!("{}", messages::info_resuming(r.windows_done.len(), lines));
        if publisher.publish().await.is_break() {
            publisher.cancel.cancel();
        }
    }

    if mode.is_some() {
        stage_event(Stage::Transcribing);
    }
    stage_event(Stage::Translating);
    // Cancelled once the Whisper stages are over (whatever they ended with).
    let whisper_done = CancelToken::new();
    let auto_fut = async {
        let runs: Vec<Vec<Cue>> = match (&source, &pending_runs) {
            (Some(_), Some(runs)) => runs.clone(),
            (Some(src), None) => vec![src.clone()],
            (None, _) => return None,
        };
        Some(if mode == Some(Mode::AutoThenWhisper) {
            // Whisper replaces these captions: translate only what shows.
            translate_auto_lazy(&runs, chain, &cfg, publisher, ph_rx.clone(), &whisper_done).await
        } else {
            translate_auto_runs(&runs, chain, &cfg, publisher).await
        })
    };
    let whisper_inner = async {
        let wmode = mode?;
        let (_guard, load) = loader?;
        let audio = match as_local_file(input) {
            Some(p) => AudioInput::File(p),
            None => AudioInput::Url(input.to_string()),
        };
        let windower = Windower::new(
            audio,
            (deps.spawner)(),
            window_ms,
            DEFAULT_CONTEXT_MS,
            opts.start_secs.saturating_mul(1000),
            duration_ms(info.duration),
        )
        .with_first_window(FIRST_WINDOW_MS.min(window_ms));
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        let asr = asr_stage(
            load,
            windower,
            ph_rx.clone(),
            seek_rx,
            lost.clone(),
            cancel.clone(),
            AsrParams {
                lookahead_ms: cfg.whisper.lookahead_secs.saturating_mul(1000),
                lang: cfg.source_lang.clone(),
                done: resumed
                    .as_ref()
                    .map_or_else(Vec::new, |r| r.windows_done.clone()),
                known_total: resumed.as_ref().and_then(|r| r.total_windows),
            },
            tx,
        );
        let tr = translate_stage(rx, chain, &cfg, wmode, publisher, ph_rx.clone());
        // Lines an earlier run left untranslated go out again meanwhile.
        let again = async {
            match &resumed {
                Some(_) => retranslate_pending(publisher, chain, &cfg).await,
                None => 0,
            }
        };
        let (asr, mut tr, left) = tokio::join!(asr, tr, again);
        tr.untranslated += left;
        Some((asr, tr))
    };
    let whisper_fut = async {
        let r = whisper_inner.await;
        whisper_done.cancel();
        r
    };
    let (auto_out, wh) = tokio::join!(auto_fut, whisper_fut);

    if let Some(e) = publisher.failure.lock().unwrap().take() {
        return Err(e);
    }
    let mut untranslated = auto_out.as_ref().map_or(0, |o| o.untranslated);
    let mut stopped =
        publisher.cancel.is_cancelled() || auto_out.as_ref().is_some_and(|o| o.stopped);
    let mut whisper_complete = true;
    if let Some((asr, tr)) = wh {
        untranslated += tr.untranslated;
        match asr.error {
            Some(e) if asr.unavailable && mode == Some(Mode::AutoThenWhisper) && !opts.no_play => {
                // Auto captions alone still work for this run, but the run is
                // NOT complete: Whisper never ran, so `.done` must not claim it
                // did. A later run (model installed, network back) retries
                // Whisper and upgrades the captions. With Whisper disabled in
                // the config the plan is channel-only and never gets here, so
                // that case still completes. Without a player (`no_play`: the
                // CLI's `--no-play`, a background job) nobody is watching the
                // auto captions, so a missing model is the error below.
                eprintln!("{}", messages::warn_whisper_unavailable(&e.user_message()));
                whisper_complete = false;
            }
            Some(e) if opts.no_play || asr.unavailable => return Err(e),
            Some(e) => {
                eprintln!("{}", messages::warn_whisper_stopped(&e.user_message()));
                whisper_complete = false;
            }
            None => {
                whisper_complete = asr.eof && tr.merged == asr.windows;
                if whisper_complete {
                    publisher.finish_windows(asr.total_windows)?;
                }
            }
        }
        if mode == Some(Mode::WhisperOnly) && whisper_complete && !srt.exists() {
            write_srt_atomic(&srt, &[])?;
        }
    }
    if stopped {
        whisper_complete = false;
    }
    let mut loaded = true;
    if !stopped {
        // The newest write never reached the player and no later one will
        // reload it: try once more.
        loaded = publisher.retry_stale().await;
    }
    stopped = stopped || !whisper_complete;
    if !stopped && untranslated == 0 && loaded && publisher.untranslated_cues() == 0 {
        deps.cache.mark_complete(&info.id, &lang)?;
    }
    report.untranslated = untranslated;
    report.first_sub_after = *publisher.first_sub.lock().unwrap();
    send(&events, RunEvent::TranslationDone);
    if let Some(p) = publisher.player.lock().await.as_mut() {
        p.wait().await;
    }
    drop(playhead);
    let _ = std::fs::remove_file(&socket);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_ms_ignores_non_finite_and_negative() {
        assert_eq!(duration_ms(Some(1.5)), Some(1500));
        assert_eq!(duration_ms(Some(f64::INFINITY)), None);
        assert_eq!(duration_ms(Some(f64::NAN)), None);
        assert_eq!(duration_ms(Some(-1.0)), None);
        assert_eq!(duration_ms(None), None);
    }
    use crate::config::{EngineConfig, EngineKind};
    use crate::source::youtube::Track;
    use crate::subtitle::srt::parse_srt;
    use crate::translate::{Engine, EngineError, Slot};
    use std::collections::BTreeMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Echo(Arc<AtomicUsize>);

    #[async_trait::async_trait]
    impl Engine for Echo {
        async fn complete(&self, _m: &str, _k: &str, prompt: &str) -> Result<String, EngineError> {
            self.0.fetch_add(1, Ordering::SeqCst);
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

    /// Echoes like [`Echo`] and records the lines of every request.
    struct Recorder(Arc<Mutex<Vec<Vec<String>>>>);

    #[async_trait::async_trait]
    impl Engine for Recorder {
        async fn complete(&self, m: &str, k: &str, prompt: &str) -> Result<String, EngineError> {
            let v: serde_json::Value =
                serde_json::from_str(prompt.rsplit("Input:\n").next().unwrap()).unwrap();
            let lines = v["lines"]
                .as_array()
                .unwrap()
                .iter()
                .map(|l| l["text"].as_str().unwrap().to_string())
                .collect();
            self.0.lock().unwrap().push(lines);
            Echo(Arc::new(AtomicUsize::new(0)))
                .complete(m, k, prompt)
                .await
        }
    }

    fn chain(calls: &Arc<AtomicUsize>) -> EngineChain {
        EngineChain::new(vec![Slot {
            engine: Arc::new(Echo(calls.clone())),
            model: "m".into(),
            key: "k".into(),
        }])
    }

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

    fn track(url: &str) -> Vec<Track> {
        vec![Track {
            ext: "vtt".into(),
            url: url.into(),
        }]
    }

    fn info(subs: &[&str]) -> VideoInfo {
        let mut m = BTreeMap::new();
        for l in subs {
            m.insert(l.to_string(), track(&format!("http://x/{l}.vtt")));
        }
        VideoInfo {
            id: "vid1".into(),
            title: "t".into(),
            duration: None,
            subtitles: m,
            automatic_captions: BTreeMap::new(),
            ..VideoInfo::default()
        }
    }

    /// Audio of `total_ms` silence.
    struct FakeSpawner {
        total_ms: u64,
    }

    #[async_trait::async_trait]
    impl Spawner for FakeSpawner {
        async fn resolve(&self, _i: &AudioInput) -> Result<String, AudioError> {
            Ok("fake".into())
        }
        async fn open(
            &self,
            _src: &str,
            start_ms: u64,
        ) -> Result<Box<dyn crate::asr::audio::PcmStream>, AudioError> {
            use tokio::io::AsyncReadExt;
            let bytes = self.total_ms.saturating_sub(start_ms) * 16 * 4;
            Ok(Box::new(crate::asr::audio::ReaderStream(
                tokio::io::repeat(0).take(bytes),
            )))
        }
    }

    /// One segment per call, centred in the PCM it was given.
    struct FakeAsr {
        calls: Arc<Mutex<Vec<(u64, u64)>>>,
        delay: Duration,
    }

    #[async_trait::async_trait]
    impl Transcriber for FakeAsr {
        async fn transcribe(
            &self,
            pcm: &[f32],
            offset_ms: u64,
            _lang: &str,
        ) -> Result<Vec<crate::asr::Segment>, AsrError> {
            let len_ms = pcm.len() as u64 / 16;
            self.calls.lock().unwrap().push((offset_ms, len_ms));
            tokio::time::sleep(self.delay).await;
            let mid = offset_ms + len_ms / 2;
            Ok(vec![crate::asr::Segment {
                start_ms: mid - 500,
                end_ms: mid + 500,
                text: format!("w{offset_ms}"),
                no_speech_prob: 0.0,
            }])
        }
    }

    fn fixed_playhead(ms: u64) -> Playhead {
        let (tx, rx) = tokio::sync::watch::channel(ms);
        // Keep the sender alive for as long as the guard lives.
        let h = tokio::spawn(async move {
            let _tx = tx;
            std::future::pending::<()>().await
        });
        Playhead {
            rx,
            seek: None,
            _guard: Some(AbortOnDrop(h)),
        }
    }

    struct Fx {
        _dir: tempfile::TempDir,
        deps: Deps,
        info_calls: Arc<AtomicUsize>,
        fetch_calls: Arc<AtomicUsize>,
        engine_calls: Arc<AtomicUsize>,
    }

    fn fx(video: VideoInfo, cues: usize, with_chain: bool, with_engine_cfg: bool) -> Fx {
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.toml");
        if with_engine_cfg {
            let cfg = Config {
                engines: vec![EngineConfig {
                    kind: EngineKind::Gemini,
                    base_url: None,
                    models: vec!["m".into()],
                    api_keys: vec!["K".into()],
                    thinking: None,
                    timeout_secs: None,
                    profile: None,
                    batch_lines: None,
                    first_batch_lines: None,
                    rpm: Default::default(),
                    rpd: Default::default(),
                }],
                ..Config::default()
            };
            std::fs::write(&config_path, toml::to_string(&cfg).unwrap()).unwrap();
        }
        let info_calls = Arc::new(AtomicUsize::new(0));
        let fetch_calls = Arc::new(AtomicUsize::new(0));
        let engine_calls = Arc::new(AtomicUsize::new(0));
        let (ic, fc) = (info_calls.clone(), fetch_calls.clone());
        let body = vtt(cues);
        let deps = Deps {
            config_path,
            cache: Cache::new(dir.path().join("cache")),
            info: Box::new(move |_| {
                ic.fetch_add(1, Ordering::SeqCst);
                let v = video.clone();
                Box::pin(async move { Ok(v) })
            }),
            fetch: Box::new(move |_| {
                fc.fetch_add(1, Ordering::SeqCst);
                let b = body.clone();
                Box::pin(async move { Ok(b) })
            }),
            chain: with_chain.then(|| chain(&engine_calls)),
            player: Box::new(|_, _, _, _, _| Box::pin(async { Err(PlayerError::MpvMissing) })),
            transcriber: Box::new(|_, _| {
                Box::pin(async { Err(AppError::Model(ModelError::Missing("m".into()))) })
            }),
            spawner: Box::new(|| Box::new(FakeSpawner { total_ms: 0 })),
            playhead: Box::new(|_, _, _, _| fixed_playhead(0)),
            answer: Box::new(|| Box::new(StdinAnswer)),
        };
        Fx {
            _dir: dir,
            deps,
            info_calls,
            fetch_calls,
            engine_calls,
        }
    }

    fn no_play() -> RunOptions {
        RunOptions {
            no_play: true,
            ..Default::default()
        }
    }

    fn read(f: &Fx) -> Vec<Cue> {
        let p = f.deps.cache.srt_path("vid1", "tr");
        parse_srt(&std::fs::read_to_string(p).unwrap(), Origin::Channel).unwrap()
    }

    #[tokio::test]
    async fn events_channel_sees_first_sub_and_finished() {
        use crate::events::{RunEvent, Stage};
        let f = fx(info(&["en"]), 3, true, false);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let opts = RunOptions {
            events: Some(tx),
            ..no_play()
        };
        let report = run("u", opts, &f.deps).await.unwrap();
        let mut events = Vec::new();
        while let Ok(e) = rx.try_recv() {
            events.push(e);
        }
        assert!(matches!(
            &events[0],
            RunEvent::VideoInfo { video_id, title, duration_secs: None } if video_id == "vid1" && title == "t"
        ));
        assert!(events.iter().any(|e| matches!(
            e,
            RunEvent::Stage {
                stage: Stage::Translating,
                ..
            }
        )));
        let first = events
            .iter()
            .position(|e| *e == RunEvent::FirstSub)
            .unwrap();
        let translated = events
            .iter()
            .position(|e| matches!(e, RunEvent::Translated { .. }))
            .unwrap();
        assert!(first < translated);
        match &events[translated] {
            RunEvent::Translated {
                ranges,
                done,
                total,
            } => {
                assert_eq!((*done, *total), (3, 3));
                assert!(!ranges.is_empty());
            }
            _ => unreachable!(),
        }
        assert_eq!(events.last(), Some(&RunEvent::Finished(report)));
    }

    #[tokio::test]
    async fn events_channel_reports_error_message() {
        use crate::events::RunEvent;
        let f = fx(info(&[]), 3, true, false);
        std::fs::write(&f.deps.config_path, "[whisper]\nenabled = false\n").unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let err = run(
            "u",
            RunOptions {
                events: Some(tx),
                ..no_play()
            },
            &f.deps,
        )
        .await
        .unwrap_err();
        let mut last = None;
        while let Ok(e) = rx.try_recv() {
            last = Some(e);
        }
        assert_eq!(
            last,
            Some(RunEvent::Error {
                message: err.user_message()
            })
        );
    }

    #[tokio::test]
    async fn closed_events_channel_does_not_disturb_the_run() {
        let f = fx(info(&["en"]), 3, true, false);
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        drop(rx);
        let opts = RunOptions {
            events: Some(tx),
            ..no_play()
        };
        run("u", opts, &f.deps).await.unwrap();
        assert_eq!(read(&f).len(), 3);
    }

    #[tokio::test]
    async fn player_launch_starts_before_video_info_is_fetched() {
        // mpv's start-up and stream load must overlap with yt-dlp (first-subtitle latency).
        let order: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
        let mut f = fx(info(&["en"]), 3, true, false);
        let (o1, o2) = (order.clone(), order.clone());
        let video = info(&["en"]);
        f.deps.info = Box::new(move |_| {
            o1.lock().unwrap().push("info");
            let v = video.clone();
            Box::pin(async move { Ok(v) })
        });
        f.deps.player = Box::new(move |_, _, _, _, _| {
            o2.lock().unwrap().push("player");
            Box::pin(async { Err(PlayerError::MpvMissing) })
        });
        let _ = run("u", RunOptions::default(), &f.deps).await;
        assert_eq!(order.lock().unwrap().first(), Some(&"player"));
    }

    #[tokio::test]
    async fn player_gets_overrides_path_beside_the_given_config_and_merged_style() {
        let mut f = fx(info(&[]), 3, true, false);
        std::fs::write(
            crate::subtitle_overrides::SubtitleOverrides::path_beside(&f.deps.config_path),
            "margin = 77\n",
        )
        .unwrap();
        let seen = Arc::new(Mutex::new(None));
        let s2 = seen.clone();
        f.deps.player = Box::new(move |_, _, style, _, overrides| {
            *s2.lock().unwrap() = Some((style.margin, overrides.to_path_buf()));
            Box::pin(async { Err(PlayerError::MpvMissing) })
        });
        let _ = run("u", RunOptions::default(), &f.deps).await;
        let (margin, path) = seen.lock().unwrap().clone().unwrap();
        assert_eq!(margin, 77);
        assert_eq!(
            path,
            f.deps.config_path.with_file_name("subtitle-overrides.toml")
        );
    }

    #[tokio::test]
    async fn whisper_disabled_without_captions_is_no_captions() {
        let mut f = fx(info(&[]), 3, true, false);
        std::fs::write(&f.deps.config_path, "[whisper]\nenabled = false\n").unwrap();
        let loaded = Arc::new(AtomicUsize::new(0));
        let l = loaded.clone();
        f.deps.transcriber = Box::new(move |_, _| {
            l.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Err(AppError::Model(ModelError::Missing("m".into()))) })
        });
        let err = run("u", no_play(), &f.deps).await.unwrap_err();
        assert!(matches!(err, AppError::NoCaptions), "{err:?}");
        assert!(err.user_message().contains("altyazı yok"));
        assert_eq!(loaded.load(Ordering::SeqCst), 0, "model must not load");
    }

    // ---- Whisper paths ----

    type AsrCalls = Arc<Mutex<Vec<(u64, u64)>>>;

    /// Whisper config in the config file (the engine chain is injected).
    fn whisper_cfg(f: &Fx, window_secs: u64, lookahead_secs: u64) {
        std::fs::write(
            &f.deps.config_path,
            format!("[whisper]\nwindow_secs = {window_secs}\nlookahead_secs = {lookahead_secs}\n"),
        )
        .unwrap();
    }

    /// 70 s of silence and a transcriber that records `(pcm offset, pcm length)` in ms.
    fn with_whisper(f: &mut Fx, audio_ms: u64, delay_ms: u64) -> AsrCalls {
        let calls: AsrCalls = Arc::new(Mutex::new(Vec::new()));
        let c = calls.clone();
        f.deps.transcriber = Box::new(move |_, _| {
            let t = FakeAsr {
                calls: c.clone(),
                delay: Duration::from_millis(delay_ms),
            };
            Box::pin(async move { Ok(Arc::new(t) as Arc<dyn Transcriber>) })
        });
        f.deps.spawner = Box::new(move || Box::new(FakeSpawner { total_ms: audio_ms }));
        calls
    }

    fn cues_file(f: &Fx) -> crate::cache::CuesFile {
        f.deps.cache.read_cues("vid1", "tr").unwrap().unwrap()
    }

    fn same_lang() -> RunOptions {
        RunOptions {
            no_play: true,
            from: Some("en".into()),
            to: Some("en".into()),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn same_language_auto_captions_need_no_engine_and_write_the_srt() {
        // No chain injected and no engines configured: translating would fail.
        let f = fx(auto_info(), 3, false, false);
        std::fs::write(&f.deps.config_path, "[whisper]\nenabled = false\n").unwrap();
        let r = run("u", same_lang(), &f.deps).await.unwrap();
        assert_eq!(r.untranslated, 0);
        assert_eq!(f.engine_calls.load(Ordering::SeqCst), 0);
        assert!(f.deps.cache.is_complete("vid1", "en"));
        let srt = std::fs::read_to_string(f.deps.cache.srt_path("vid1", "en")).unwrap();
        let cues = parse_srt(&srt, Origin::Channel).unwrap();
        let texts: Vec<&str> = cues.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, ["line 0", "line 1", "line 2"]);
    }

    #[tokio::test]
    async fn same_language_whisper_makes_no_engine_calls() {
        let mut f = fx(info(&[]), 3, true, false);
        let calls = with_whisper(&mut f, 70_000, 0);
        let r = run("u", same_lang(), &f.deps).await.unwrap();
        assert_eq!(r.untranslated, 0);
        assert_eq!(
            f.engine_calls.load(Ordering::SeqCst),
            0,
            "engine was called"
        );
        assert_eq!(calls.lock().unwrap().len(), 3);
        assert!(f.deps.cache.is_complete("vid1", "en"));
        let cf = f.deps.cache.read_cues("vid1", "en").unwrap().unwrap();
        let texts: Vec<&str> = cf.cues.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, ["w0", "w7000", "w37000"]);
        let srt = std::fs::read_to_string(f.deps.cache.srt_path("vid1", "en")).unwrap();
        assert_eq!(parse_srt(&srt, Origin::Channel).unwrap().len(), 3);
    }

    #[tokio::test]
    async fn whisper_only_no_play_transcribes_translates_and_completes() {
        let mut f = fx(info(&[]), 3, true, false);
        let calls = with_whisper(&mut f, 70_000, 0);
        let r = run("u", no_play(), &f.deps).await.unwrap();
        assert_eq!(r.untranslated, 0);
        assert!(f.deps.cache.is_complete("vid1", "tr"));
        let cf = cues_file(&f);
        assert_eq!(cf.windows_done, vec![0, 1, 2]);
        assert_eq!(cf.whisper_total_windows, Some(3));
        assert_eq!(cf.cues.len(), 3);
        assert!(cf.cues.iter().all(|c| c.origin == Origin::Whisper));
        // Translated by the fake engine from the fake transcriber's text.
        let texts: Vec<&str> = cf.cues.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, ["tr:w0", "tr:w7000", "tr:w37000"]);
        assert!(cf.cues.windows(2).all(|p| p[0].end_ms <= p[1].start_ms));
        assert_eq!(read(&f).len(), 3);
        assert_eq!(calls.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn first_whisper_window_is_the_short_one() {
        let mut f = fx(info(&[]), 3, true, false);
        let calls = with_whisper(&mut f, 70_000, 0);
        run("u", no_play(), &f.deps).await.unwrap();
        // 10 s window + 3 s right context; then 30 s windows with 3 s context each side.
        assert_eq!(
            *calls.lock().unwrap(),
            vec![(0, 13_000), (7_000, 36_000), (37_000, 33_000)]
        );
    }

    #[tokio::test]
    async fn whisper_starts_at_the_requested_time_and_still_covers_the_start() {
        let mut f = fx(info(&[]), 3, true, false);
        let calls = with_whisper(&mut f, 70_000, 0);
        let opts = RunOptions {
            no_play: true,
            start_secs: 40,
            ..Default::default()
        };
        run("u", opts, &f.deps).await.unwrap();
        // Window 1 (30-60 s, with 3 s context each side) comes first, then the
        // rest in order; the skipped beginning is filled in afterwards.
        assert_eq!(
            *calls.lock().unwrap(),
            vec![(27_000, 36_000), (57_000, 13_000), (0, 33_000)]
        );
        let cf = cues_file(&f);
        assert_eq!(cf.windows_done, vec![0, 1, 2]);
        assert!(f.deps.cache.is_complete("vid1", "tr"));
    }

    #[tokio::test]
    async fn playhead_starts_at_the_requested_time_so_whisper_picks_that_window_first() {
        let mut f = fx(info(&[]), 3, true, false);
        let calls = with_whisper(&mut f, 70_000, 0);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (sn, log) = (seen.clone(), Arc::new(Mutex::new(Vec::new())));
        let srt = f.deps.cache.srt_path("vid1", "tr");
        f.deps.player = Box::new(move |_, _, _, _, _| {
            let p = SnapPlayer {
                path: srt.clone(),
                srt: Arc::new(Mutex::new(Vec::new())),
                close_on: usize::MAX,
                log: log.clone(),
            };
            Box::pin(async move { Ok(Box::new(p) as Box<dyn SubPlayer>) })
        });
        // Like mpv's feed: the initial value is what the run passes in.
        f.deps.playhead = Box::new(move |_, start_ms, _, _| {
            sn.lock().unwrap().push(start_ms);
            fixed_playhead(start_ms)
        });
        let opts = RunOptions {
            start_secs: 40,
            ..Default::default()
        };
        run("u", opts, &f.deps).await.unwrap();
        assert_eq!(*seen.lock().unwrap(), vec![40_000]);
        assert_eq!(calls.lock().unwrap()[0], (27_000, 36_000));
    }

    #[tokio::test]
    async fn player_is_launched_at_the_start_time() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut f = fx(info(&["en"]), 3, true, false);
        let s = seen.clone();
        f.deps.player = Box::new(move |_, _, _, start, _| {
            s.lock().unwrap().push(start);
            Box::pin(async { Err(PlayerError::MpvMissing) })
        });
        let opts = RunOptions {
            start_secs: 42,
            ..Default::default()
        };
        let _ = run("u", opts, &f.deps).await;
        assert_eq!(*seen.lock().unwrap(), vec![42]);
    }

    #[tokio::test]
    async fn whisper_window_translation_gets_previous_lines_as_context() {
        let mut f = fx(info(&[]), 3, true, false);
        with_whisper(&mut f, 70_000, 0);
        // One window per request, whatever the scheduling: otherwise queued
        // windows may share a request and the request count varies.
        std::fs::write(&f.deps.config_path, "batch_lines = 1\n").unwrap();
        let seen: Arc<Mutex<Vec<Vec<String>>>> = Arc::new(Mutex::new(Vec::new()));
        struct Spy(Arc<Mutex<Vec<Vec<String>>>>);
        #[async_trait::async_trait]
        impl Engine for Spy {
            async fn complete(&self, _m: &str, _k: &str, p: &str) -> Result<String, EngineError> {
                let v: serde_json::Value =
                    serde_json::from_str(p.rsplit("Input:\n").next().unwrap()).unwrap();
                let ctx = v["context"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|c| c.as_str().unwrap().to_string())
                    .collect();
                self.0.lock().unwrap().push(ctx);
                let n = v["lines"].as_array().unwrap().len();
                let groups: Vec<_> = (1..=n)
                    .map(|i| serde_json::json!({"ids": [i], "text": "x"}))
                    .collect();
                Ok(serde_json::json!({"groups": groups, "open_tail": false}).to_string())
            }
        }
        f.deps.chain = Some(EngineChain::new(vec![Slot {
            engine: Arc::new(Spy(seen.clone())),
            model: "m".into(),
            key: "k".into(),
        }]));
        run("u", no_play(), &f.deps).await.unwrap();
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0], Vec::<String>::new());
        assert_eq!(seen[1], vec!["w0"]);
        assert_eq!(seen[2], vec!["w7000"]);
    }

    fn auto_info() -> VideoInfo {
        let mut v = info(&[]);
        v.automatic_captions
            .insert("en".into(), track("http://x/a.vtt"));
        v
    }

    /// Records the SRT text each time the player loads it.
    struct SnapPlayer {
        srt: Arc<Mutex<Vec<String>>>,
        path: PathBuf,
        close_on: usize,
        log: Arc<Mutex<Vec<String>>>,
    }

    impl SnapPlayer {
        fn snap(&mut self, p: &Path, what: &str) -> Result<(), PlayerError> {
            self.srt
                .lock()
                .unwrap()
                .push(std::fs::read_to_string(p).unwrap_or_default());
            let mut l = self.log.lock().unwrap();
            l.push(what.into());
            if l.len() >= self.close_on {
                return Err(PlayerError::Closed);
            }
            Ok(())
        }
    }

    #[async_trait::async_trait]
    impl SubPlayer for SnapPlayer {
        async fn add_sub(&mut self, p: &Path) -> Result<(), PlayerError> {
            self.snap(p, "add")
        }
        async fn reload_sub(&mut self) -> Result<(), PlayerError> {
            let p = self.path.clone();
            self.snap(&p, "reload")
        }
        async fn wait(&mut self) {
            self.log.lock().unwrap().push("wait".into());
        }
    }

    #[tokio::test]
    async fn auto_then_whisper_keeps_on_screen_cue_and_replaces_the_rest() {
        let mut f = fx(auto_info(), 30, true, false);
        let calls = with_whisper(&mut f, 70_000, 300);
        let snaps = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::new(Mutex::new(Vec::new()));
        let (s, l) = (snaps.clone(), log.clone());
        let srt = f.deps.cache.srt_path("vid1", "tr");
        f.deps.player = Box::new(move |_, _, _, _, _| {
            let p = SnapPlayer {
                path: srt.clone(),
                srt: s.clone(),
                close_on: usize::MAX,
                log: l.clone(),
            };
            Box::pin(async move { Ok(Box::new(p) as Box<dyn SubPlayer>) })
        });
        // The playhead sits at 5 s: the auto cue shown there must survive.
        f.deps.playhead = Box::new(|_, _, _, _| fixed_playhead(5_000));
        let r = run("u", RunOptions::default(), &f.deps).await.unwrap();
        assert!(r.first_sub_after.is_some());
        assert!(f.deps.cache.is_complete("vid1", "tr"));
        // The first thing on screen came from the auto captions: from the
        // line at the playhead on (the ones before it are never shown).
        let snaps = snaps.lock().unwrap();
        assert!(snaps[0].contains("tr:line 2"), "{}", snaps[0]);
        assert!(!snaps[0].contains("tr:line 0"), "{}", snaps[0]);
        assert!(!snaps[0].contains("w0"));
        let cf = cues_file(&f);
        let on_screen = cf
            .cues
            .iter()
            .find(|c| c.start_ms <= 5_000 && 5_000 < c.end_ms)
            .unwrap();
        assert_eq!(on_screen.origin, Origin::Auto);
        assert!(on_screen.text.starts_with("tr:line"));
        // Everything after the first window comes from Whisper.
        let later: Vec<_> = cf.cues.iter().filter(|c| c.start_ms >= 10_000).collect();
        assert_eq!(later.len(), 2, "{later:?}");
        assert!(later.iter().all(|c| c.origin == Origin::Whisper));
        assert!(
            cf.cues
                .iter()
                .any(|c| c.origin == Origin::Whisper && c.start_ms < 10_000)
        );
        assert!(cf.cues.windows(2).all(|p| p[0].end_ms <= p[1].start_ms));
        assert_eq!(cf.windows_done, vec![0, 1, 2]);
        assert_eq!(calls.lock().unwrap().len(), 3);
        assert_eq!(log.lock().unwrap().last().map(String::as_str), Some("wait"));
    }

    #[tokio::test(start_paused = true)]
    async fn player_closing_mid_run_stops_both_stages_and_is_not_complete() {
        let mut f = fx(info(&[]), 3, true, false);
        // Each window takes one (virtual) second, so window 1 reaches the
        // translate stage only after window 0 was published ("add"). With
        // instant windows the stage could take both in one batch: a single
        // publish, the player is never asked a second time, never "closes",
        // and the run correctly keeps waiting for the playhead.
        let calls = with_whisper(&mut f, 70_000, 1_000);
        // Windows after 20 s wait for the playhead (stuck at 0), so a run
        // that ignores the closed player would hang here.
        whisper_cfg(&f, 30, 20);
        let log = with_player(&mut f, 2);
        let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let d = dropped.clone();
        f.deps.playhead = Box::new(move |_, _, _, _| {
            let (tx, rx) = tokio::sync::watch::channel(0u64);
            let flag = DropFlag(d.clone());
            let h = tokio::spawn(async move {
                let _keep = (tx, flag);
                std::future::pending::<()>().await
            });
            Playhead {
                rx,
                seek: None,
                _guard: Some(AbortOnDrop(h)),
            }
        });
        let r = tokio::time::timeout(
            Duration::from_secs(10),
            run("u", RunOptions::default(), &f.deps),
        )
        .await
        .expect("run must stop when the player closes")
        .unwrap();
        assert!(!f.deps.cache.is_complete("vid1", "tr"));
        assert_eq!(r.untranslated, 0);
        assert_eq!(*log.lock().unwrap(), vec!["add", "reload"]);
        assert_eq!(calls.lock().unwrap().len(), 2, "no window after the close");
        for _ in 0..5 {
            tokio::task::yield_now().await;
        }
        assert!(dropped.load(Ordering::SeqCst), "playhead task leaked");
    }

    #[tokio::test(start_paused = true)]
    async fn playhead_closing_signal_stops_a_waiting_run() {
        // mpv closed while the run waits for the look-ahead: no publish
        // happens, only the observer's `closed` signal can end the run.
        let mut f = fx(info(&[]), 3, true, false);
        with_whisper(&mut f, 70_000, 0);
        whisper_cfg(&f, 30, 20);
        with_player(&mut f, usize::MAX);
        f.deps.playhead = Box::new(|_, _, closed, _| {
            let (tx, rx) = tokio::sync::watch::channel(0u64);
            let h = tokio::spawn(async move {
                let _tx = tx;
                tokio::time::sleep(Duration::from_millis(400)).await;
                closed.cancel();
            });
            Playhead {
                rx,
                seek: None,
                _guard: Some(AbortOnDrop(h)),
            }
        });
        tokio::time::timeout(
            Duration::from_secs(10),
            run("u", RunOptions::default(), &f.deps),
        )
        .await
        .expect("run must stop on the closed signal")
        .unwrap();
        assert!(!f.deps.cache.is_complete("vid1", "tr"));
    }

    type Senders = (
        tokio::sync::watch::Sender<u64>,
        tokio::sync::watch::Sender<crate::schedule::SeekSignal>,
    );

    /// A playhead the test moves by hand; a seek sends the new position on
    /// the seek feed first, then on the playhead (as the real observer does).
    fn driven_playhead(f: &mut Fx) -> Senders {
        let (ph_tx, ph_rx) = tokio::sync::watch::channel(0u64);
        let (sk_tx, sk_rx) = tokio::sync::watch::channel(crate::schedule::SeekSignal::default());
        f.deps.playhead = Box::new(move |_, _, _, _| Playhead {
            rx: ph_rx.clone(),
            seek: Some(sk_rx.clone()),
            _guard: None,
        });
        (ph_tx, sk_tx)
    }

    fn do_seek(s: &Senders, to_ms: u64) {
        let n = s.1.borrow().n + 1;
        s.1.send_replace(crate::schedule::SeekSignal { n, to_ms });
        s.0.send_replace(to_ms);
    }

    async fn until_calls(calls: &AsrCalls, n: usize) {
        while calls.lock().unwrap().len() < n {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Offsets of the windows transcribed, in order (context start of each).
    fn offsets(calls: &AsrCalls) -> Vec<u64> {
        calls.lock().unwrap().iter().map(|c| c.0).collect()
    }

    /// 130 s of audio, 30 s windows (first one 10 s): windows start at
    /// 0, 10, 40, 70, 100 s (offsets minus the 3 s context). 30 s look-ahead.
    fn seek_fx(delay_ms: u64) -> (Fx, AsrCalls, Senders) {
        seek_fx_with(info(&[]), delay_ms)
    }

    fn seek_fx_with(video: VideoInfo, delay_ms: u64) -> (Fx, AsrCalls, Senders) {
        let mut f = fx(video, 3, true, false);
        let calls = with_whisper(&mut f, 130_000, delay_ms);
        whisper_cfg(&f, 30, 30);
        with_player(&mut f, usize::MAX);
        let s = driven_playhead(&mut f);
        (f, calls, s)
    }

    fn assert_complete_once(f: &Fx, calls: &AsrCalls) {
        let mut o = offsets(calls);
        o.sort_unstable();
        assert_eq!(o, [0, 7_000, 37_000, 67_000, 97_000], "each window once");
        assert!(f.deps.cache.is_complete("vid1", "tr"));
        let cf = cues_file(f);
        assert_eq!(cf.windows_done, vec![0, 1, 2, 3, 4]);
        assert_eq!(cf.whisper_total_windows, Some(5));
        assert!(cf.cues.windows(2).all(|p| p[0].end_ms <= p[1].start_ms));
    }

    #[tokio::test]
    async fn seek_forward_processes_the_target_first_and_fills_the_gap_later() {
        let (f, calls, s) = seek_fx(20);
        let driver = async {
            // Windows 0 and 1 are in; window 2 (40 s) is beyond the look-ahead.
            until_calls(&calls, 2).await;
            tokio::time::sleep(Duration::from_millis(150)).await;
            assert_eq!(offsets(&calls), [0, 7_000]);
            do_seek(&s, 100_000);
            until_calls(&calls, 3).await;
            assert_eq!(offsets(&calls)[2], 97_000, "the target window is next");
            // Playing on from the new position lets the rest finish.
            tokio::time::sleep(Duration::from_millis(150)).await;
            s.0.send_replace(100_500);
        };
        let (r, _) = tokio::join!(
            tokio::time::timeout(
                Duration::from_secs(20),
                run("u", RunOptions::default(), &f.deps)
            ),
            driver
        );
        r.expect("run completes").unwrap();
        // Window 4 first, then the jumped-over 2 and 3 oldest first.
        assert_eq!(offsets(&calls), [0, 7_000, 97_000, 37_000, 67_000]);
        assert_complete_once(&f, &calls);
    }

    #[tokio::test]
    async fn seek_back_into_a_done_region_reprocesses_nothing() {
        let (f, calls, s) = seek_fx(20);
        let driver = async {
            until_calls(&calls, 2).await;
            tokio::time::sleep(Duration::from_millis(150)).await;
            do_seek(&s, 100_000);
            until_calls(&calls, 3).await;
            tokio::time::sleep(Duration::from_millis(150)).await;
            // Back to window 0 (done) and on to the gap at 40 s.
            do_seek(&s, 5_000);
            tokio::time::sleep(Duration::from_millis(150)).await;
            s.0.send_replace(40_000);
            until_calls(&calls, 5).await;
            tokio::time::sleep(Duration::from_millis(150)).await;
            s.0.send_replace(130_000);
        };
        let (r, _) = tokio::join!(
            tokio::time::timeout(
                Duration::from_secs(20),
                run("u", RunOptions::default(), &f.deps)
            ),
            driver
        );
        r.expect("run completes").unwrap();
        assert_eq!(offsets(&calls), [0, 7_000, 97_000, 37_000, 67_000]);
        assert_complete_once(&f, &calls);
    }

    #[tokio::test]
    async fn seek_during_an_in_flight_window_lets_it_finish_once() {
        let (f, calls, s) = seek_fx(300);
        let driver = async {
            // Window 1 is being transcribed when the seek comes.
            until_calls(&calls, 2).await;
            do_seek(&s, 100_000);
            until_calls(&calls, 3).await;
            assert_eq!(offsets(&calls)[..3], [0, 7_000, 97_000]);
            tokio::time::sleep(Duration::from_millis(400)).await;
            s.0.send_replace(100_500);
        };
        let (r, _) = tokio::join!(
            tokio::time::timeout(
                Duration::from_secs(30),
                run("u", RunOptions::default(), &f.deps)
            ),
            driver
        );
        r.expect("run completes").unwrap();
        assert_complete_once(&f, &calls);
        // Window 1's cue was published (translated) like any other.
        let texts: Vec<String> = cues_file(&f).cues.into_iter().map(|c| c.text).collect();
        assert!(texts.contains(&"tr:w7000".to_string()), "{texts:?}");
    }

    #[tokio::test]
    async fn seek_in_auto_then_whisper_run_still_completes() {
        let (f, calls, s) = seek_fx_with(auto_info(), 20);
        let driver = async {
            until_calls(&calls, 2).await;
            tokio::time::sleep(Duration::from_millis(150)).await;
            do_seek(&s, 100_000);
            until_calls(&calls, 3).await;
            tokio::time::sleep(Duration::from_millis(150)).await;
            s.0.send_replace(100_500);
        };
        let (r, _) = tokio::join!(
            tokio::time::timeout(
                Duration::from_secs(20),
                run("u", RunOptions::default(), &f.deps)
            ),
            driver
        );
        r.expect("run completes").unwrap();
        assert_eq!(offsets(&calls)[2], 97_000);
        let cf = cues_file(&f);
        assert_eq!(cf.windows_done, vec![0, 1, 2, 3, 4]);
    }

    /// A scripted 10-minute session: auto captions (300 lines) and Whisper
    /// windows, the playhead moves, one seek. Whisper output replaces the
    /// auto captions, so translating the whole auto track up front is waste:
    /// only what is shown before Whisper covers it may be requested.
    ///
    /// Virtual time: a caption request for the playhead goes out only while
    /// no Whisper window covers it yet, so whether it is needed at all
    /// depends on how fast Whisper is. Here every window takes a fixed
    /// 500 ms of virtual time, and the clock moves only when every task is
    /// idle, so the playhead's request always goes out (and is recorded)
    /// before the window that would cover it is merged, however loaded the
    /// machine is.
    #[tokio::test(start_paused = true)]
    async fn auto_then_whisper_session_requests_only_what_is_shown() {
        let mut f = fx(auto_info(), 300, true, false);
        let seen = Arc::new(Mutex::new(Vec::new()));
        f.deps.chain = Some(EngineChain::new(vec![Slot {
            engine: Arc::new(Recorder(seen.clone())),
            model: "m".into(),
            key: "k".into(),
        }]));
        let calls = with_whisper(&mut f, 600_000, 500);
        whisper_cfg(&f, 30, 30);
        with_player(&mut f, usize::MAX);
        let s = driven_playhead(&mut f);
        let auto_requests = || {
            seen.lock()
                .unwrap()
                .iter()
                .filter(|l| l[0].starts_with("line"))
                .count()
        };
        let driver = async {
            until_calls(&calls, 2).await;
            s.0.send_replace(20_000);
            // The request for the 20 s playhead is made before the clock
            // moves again; the seek must not skip past it.
            while auto_requests() < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            until_calls(&calls, 3).await;
            do_seek(&s, 300_000);
            until_calls(&calls, 5).await;
            s.0.send_replace(600_500);
        };
        let both = async { tokio::join!(run("u", RunOptions::default(), &f.deps), driver).0 };
        tokio::time::timeout(Duration::from_secs(60), both)
            .await
            .expect("run completes")
            .unwrap();
        assert!(f.deps.cache.is_complete("vid1", "tr"));
        // Before: the whole track went out up front, 4 requests (8 + 120 +
        // 120 + 52 lines) next to the 21 Whisper ones (25 in all).
        let seen = seen.lock().unwrap();
        let auto: Vec<_> = seen.iter().filter(|l| l[0].starts_with("line")).collect();
        let whisper = seen.len() - auto.len();
        assert_eq!(whisper, 21, "Whisper windows are translated as before");
        // Start, the playhead moving on to 20 s, and the seek to 5 min.
        assert_eq!(auto.len(), 3, "{auto:?}");
        assert_eq!(auto[0].len(), 8, "the first request is small");
        assert_eq!(
            auto.last().unwrap().len(),
            8,
            "the first one after a seek too"
        );
        assert_eq!(
            auto[2][0], "line 150",
            "after the seek the lines from there"
        );
    }

    /// Whisper so slow it never covers the playhead: the caption lines are
    /// translated in regular batches as the playhead reaches them (not in
    /// small ones), and none is left out.
    #[tokio::test(start_paused = true)]
    async fn auto_then_whisper_with_a_whisper_that_never_covers_keeps_batches_regular() {
        let mut f = fx(auto_info(), 300, true, false);
        let seen = Arc::new(Mutex::new(Vec::new()));
        f.deps.chain = Some(EngineChain::new(vec![Slot {
            engine: Arc::new(Recorder(seen.clone())),
            model: "m".into(),
            key: "k".into(),
        }]));
        // Whisper takes a minute per window: it never merges one.
        let calls = with_whisper(&mut f, 600_000, 60_000);
        whisper_cfg(&f, 30, 30);
        with_player(&mut f, usize::MAX);
        let s = driven_playhead(&mut f);
        let driver = async {
            until_calls(&calls, 1).await;
            // The playhead walks through the video.
            for ms in (0..=600_000u64).step_by(20_000) {
                s.0.send_replace(ms);
                for _ in 0..20 {
                    tokio::task::yield_now().await;
                }
            }
        };
        let both = async { tokio::join!(run("u", RunOptions::default(), &f.deps), driver).0 };
        let r = both.await.unwrap();
        assert_eq!(r.untranslated, 0);
        assert!(f.deps.cache.is_complete("vid1", "tr"));
        let seen = seen.lock().unwrap();
        let auto: Vec<_> = seen.iter().filter(|l| l[0].starts_with("line")).collect();
        // The old whole-track count was 4 (8 + 120 + 120 + 52 lines).
        assert!(auto.len() <= 4, "{} requests", auto.len());
        assert_eq!(auto[0].len(), 8);
        // Lines the playhead walked past are never requested: Whisper's
        // windows (they finish later, in virtual time) replace them.
        let lines: usize = auto.iter().map(|l| l.len()).sum();
        assert!(lines <= 300);
    }

    #[tokio::test]
    async fn unavailable_whisper_after_auto_captions_is_not_complete_and_retries_later() {
        let mut f = fx(auto_info(), 6, true, false);
        with_player(&mut f, 1);
        // Default transcriber: the model is missing. With a player, the auto
        // captions alone are still worth watching.
        let r = run("u", RunOptions::default(), &f.deps).await.unwrap();
        assert_eq!(r.untranslated, 0);
        assert!(
            !f.deps.cache.is_complete("vid1", "tr"),
            "whisper never ran: not complete"
        );
        assert!(!read(&f).is_empty(), "the auto captions are still written");
        // Next run: the model is there, Whisper runs and the run completes.
        let calls = with_whisper(&mut f, 70_000, 0);
        run("u", no_play(), &f.deps).await.unwrap();
        assert!(!calls.lock().unwrap().is_empty());
        assert!(f.deps.cache.is_complete("vid1", "tr"));
    }

    #[tokio::test]
    async fn no_play_run_with_missing_whisper_model_is_an_error_but_keeps_the_captions() {
        let mut f = fx(auto_info(), 6, true, false);
        // Default transcriber: the model is missing. Nobody watches the auto
        // captions in a run without a player (`--no-play`, a background job),
        // so the missing model is reported, not swallowed.
        let err = run("u", no_play(), &f.deps).await.unwrap_err();
        assert!(matches!(err, AppError::Model(_)), "{err:?}");
        assert!(
            !f.deps.cache.is_complete("vid1", "tr"),
            "whisper never ran: not complete"
        );
        assert!(!read(&f).is_empty(), "the auto captions are still written");
        // Next run: the model is there, Whisper runs and the run completes.
        let calls = with_whisper(&mut f, 70_000, 0);
        run("u", no_play(), &f.deps).await.unwrap();
        assert!(!calls.lock().unwrap().is_empty());
        assert!(f.deps.cache.is_complete("vid1", "tr"));
    }

    #[tokio::test]
    async fn whisper_only_model_failure_is_an_error() {
        let f = fx(info(&[]), 3, true, false);
        let err = run("u", no_play(), &f.deps).await.unwrap_err();
        assert!(matches!(err, AppError::Model(_)), "{err:?}");
    }

    #[tokio::test]
    async fn run_no_play_translates_and_marks_complete() {
        let f = fx(info(&["en"]), 10, true, false);
        let r = run("u", no_play(), &f.deps).await.unwrap();
        assert!(!r.from_cache);
        assert_eq!(r.untranslated, 0);
        assert!(f.deps.cache.is_complete("vid1", "tr"));
        let got = read(&f);
        let src = parse_vtt(&vtt(10), Origin::Channel).unwrap();
        assert_eq!(got.len(), 10);
        for (g, s) in got.iter().zip(&src) {
            assert_eq!((g.start_ms, g.end_ms), (s.start_ms, s.end_ms));
            assert_eq!(g.text, format!("tr:{}", s.text));
        }
    }

    #[tokio::test]
    async fn run_ready_track_skips_translation() {
        let f = fx(info(&["tr"]), 4, true, false);
        run("u", no_play(), &f.deps).await.unwrap();
        assert_eq!(f.engine_calls.load(Ordering::SeqCst), 0);
        let got = read(&f);
        assert_eq!(got.len(), 4);
        assert_eq!(got[0].text, "line 0");
        assert!(f.deps.cache.is_complete("vid1", "tr"));
    }

    #[tokio::test]
    async fn second_run_is_served_from_cache() {
        let f = fx(info(&["en"]), 10, true, false);
        run("u", no_play(), &f.deps).await.unwrap();
        let (fetches, engines) = (
            f.fetch_calls.load(Ordering::SeqCst),
            f.engine_calls.load(Ordering::SeqCst),
        );
        let r = run("u", no_play(), &f.deps).await.unwrap();
        assert!(r.from_cache);
        assert_eq!(f.info_calls.load(Ordering::SeqCst), 2);
        assert_eq!(f.fetch_calls.load(Ordering::SeqCst), fetches);
        assert_eq!(f.engine_calls.load(Ordering::SeqCst), engines);
    }

    #[tokio::test]
    async fn every_run_writes_meta_with_title_source_and_kind() {
        let f = fx(info(&["en"]), 4, true, false);
        run("u", no_play(), &f.deps).await.unwrap();
        let m = f.deps.cache.read_meta("vid1").unwrap();
        assert_eq!(m.source, "u");
        assert!(!m.title.is_empty());
        assert_eq!(m.kinds["tr"], "channel");
        let updated = m.updated;
        run("u", no_play(), &f.deps).await.unwrap();
        let m2 = f.deps.cache.read_meta("vid1").unwrap();
        assert_eq!((m2.created, &m2.kinds), (m.created, &m.kinds));
        assert!(m2.updated >= updated);
    }

    #[tokio::test]
    async fn refresh_regenerates_and_keeps_the_old_version_as_prev() {
        let f = fx(info(&["en"]), 4, true, false);
        run("u", no_play(), &f.deps).await.unwrap();
        let first = std::fs::read_to_string(f.deps.cache.srt_path("vid1", "tr")).unwrap();
        let engines = f.engine_calls.load(Ordering::SeqCst);
        let opts = RunOptions {
            refresh: true,
            ..no_play()
        };
        let r = run("u", opts, &f.deps).await.unwrap();
        assert!(!r.from_cache);
        assert!(f.engine_calls.load(Ordering::SeqCst) > engines);
        assert!(f.deps.cache.is_complete("vid1", "tr"));
        let prev = f
            .deps
            .cache
            .srt_path("vid1", "tr")
            .with_file_name("tr.prev.srt");
        assert_eq!(std::fs::read_to_string(prev).unwrap(), first);
        // Restore swaps the previous version back in, complete.
        assert!(f.deps.cache.restore("vid1", "tr").unwrap());
        assert!(f.deps.cache.is_complete("vid1", "tr"));
    }

    #[tokio::test]
    async fn refresh_whisper_forces_a_rerun_instead_of_a_cache_hit() {
        let f = fx(info(&["en"]), 4, true, false);
        run("u", no_play(), &f.deps).await.unwrap();
        let opts = RunOptions {
            refresh_whisper: true,
            ..no_play()
        };
        let r = run("u", opts, &f.deps).await.unwrap();
        assert!(!r.from_cache);
    }

    struct Limited;

    #[async_trait::async_trait]
    impl Engine for Limited {
        async fn complete(&self, _m: &str, _k: &str, _p: &str) -> Result<String, EngineError> {
            Err(EngineError::RateLimitedDay)
        }
    }

    #[tokio::test]
    async fn run_with_untranslated_lines_is_not_marked_complete() {
        let mut f = fx(info(&["en"]), 10, true, false);
        f.deps.chain = Some(EngineChain::new(vec![Slot {
            engine: Arc::new(Limited),
            model: "m".into(),
            key: "k".into(),
        }]));
        let r = run("u", no_play(), &f.deps).await.unwrap();
        assert_eq!(r.untranslated, 10);
        assert!(!f.deps.cache.is_complete("vid1", "tr"));
        // The source-language SRT is still written.
        assert_eq!(read(&f).len(), 10);
    }

    #[tokio::test]
    async fn auto_track_is_cleaned_before_translation() {
        let auto = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/auto.vtt"
        ));
        let mut f = fx(info(&[]), 1, true, false);
        let mut v = info(&[]);
        v.automatic_captions
            .insert("en".into(), track("http://x/a.vtt"));
        f.deps.info = Box::new(move |_| {
            let v = v.clone();
            Box::pin(async move { Ok(v) })
        });
        f.deps.fetch = Box::new(move |_| Box::pin(async move { Ok(auto.to_string()) }));
        std::fs::write(&f.deps.config_path, "[whisper]\nenabled = false\n").unwrap();
        run("u", no_play(), &f.deps).await.unwrap();
        let got = read(&f);
        let texts: Vec<&str> = got.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "tr:hello everyone",
                "tr:welcome back to",
                "tr:the channel today"
            ]
        );
    }

    struct Fake {
        log: Arc<Mutex<Vec<String>>>,
        close_on: usize,
        /// The first this many `reload_sub` calls fail with an mpv-reported error.
        reload_fails: usize,
    }

    #[async_trait::async_trait]
    impl SubPlayer for Fake {
        async fn add_sub(&mut self, _p: &Path) -> Result<(), PlayerError> {
            let mut l = self.log.lock().unwrap();
            l.push("add".into());
            if l.len() >= self.close_on {
                return Err(PlayerError::Closed);
            }
            Ok(())
        }
        async fn reload_sub(&mut self) -> Result<(), PlayerError> {
            let mut l = self.log.lock().unwrap();
            l.push("reload".into());
            if l.len() >= self.close_on {
                return Err(PlayerError::Closed);
            }
            if self.reload_fails > 0 {
                self.reload_fails -= 1;
                return Err(PlayerError::Io("error running command".into()));
            }
            Ok(())
        }
        async fn wait(&mut self) {
            self.log.lock().unwrap().push("wait".into());
        }
    }

    fn with_player(f: &mut Fx, close_on: usize) -> Arc<Mutex<Vec<String>>> {
        with_player_io(f, close_on, 0)
    }

    fn with_player_io(f: &mut Fx, close_on: usize, reload_fails: usize) -> Arc<Mutex<Vec<String>>> {
        let log = Arc::new(Mutex::new(Vec::new()));
        let l = log.clone();
        f.deps.player = Box::new(move |_, _, _, _, _| {
            let l = l.clone();
            Box::pin(async move {
                Ok(Box::new(Fake {
                    log: l,
                    close_on,
                    reload_fails,
                }) as Box<dyn SubPlayer>)
            })
        });
        log
    }

    #[tokio::test]
    async fn partial_run_is_not_marked_complete() {
        let mut f = fx(info(&["en"]), 50, true, false);
        let log = with_player(&mut f, 1);
        let r = run("u", RunOptions::default(), &f.deps).await.unwrap();
        assert!(!f.deps.cache.is_complete("vid1", "tr"));
        assert_eq!(r.first_sub_after, None);
        assert_eq!(*log.lock().unwrap(), vec!["add"]);
    }

    #[tokio::test]
    async fn playing_run_adds_reloads_then_waits() {
        let mut f = fx(info(&["en"]), 200, true, false);
        let log = with_player(&mut f, usize::MAX);
        let r = run("u", RunOptions::default(), &f.deps).await.unwrap();
        assert!(r.first_sub_after.is_some());
        assert!(f.deps.cache.is_complete("vid1", "tr"));
        assert_eq!(
            *log.lock().unwrap(),
            vec!["add", "reload", "reload", "wait"]
        );
    }

    #[tokio::test]
    async fn failing_reload_does_not_kill_the_run() {
        // Real run: mpv answered `sub-reload` with "error running command"
        // while still loading the media. The first subtitle already worked.
        let mut f = fx(info(&["en"]), 200, true, false);
        let log = with_player_io(&mut f, usize::MAX, usize::MAX);
        let r = run("u", RunOptions::default(), &f.deps).await.unwrap();
        assert!(r.first_sub_after.is_some());
        // The last batch never reached mpv even after a retry: not complete.
        assert!(!f.deps.cache.is_complete("vid1", "tr"));
        assert_eq!(
            *log.lock().unwrap(),
            vec!["add", "reload", "reload", "reload", "wait"]
        );
    }

    #[tokio::test]
    async fn failed_last_reload_is_retried_and_then_completes() {
        let mut f = fx(info(&["en"]), 200, true, false);
        let log = with_player_io(&mut f, usize::MAX, 2);
        run("u", RunOptions::default(), &f.deps).await.unwrap();
        assert!(f.deps.cache.is_complete("vid1", "tr"));
        assert_eq!(
            *log.lock().unwrap(),
            vec!["add", "reload", "reload", "reload", "wait"]
        );
    }

    #[tokio::test]
    async fn middle_reload_failure_needs_no_extra_retry() {
        let mut f = fx(info(&["en"]), 50, true, false);
        let log = with_player_io(&mut f, usize::MAX, 1);
        run("u", RunOptions::default(), &f.deps).await.unwrap();
        assert!(f.deps.cache.is_complete("vid1", "tr"));
        assert_eq!(
            *log.lock().unwrap(),
            vec!["add", "reload", "reload", "wait"]
        );
    }

    struct DropFlag(Arc<std::sync::atomic::AtomicBool>);
    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    /// A player stuck in its first command (a hung mpv).
    struct StuckPlayer {
        reached: Arc<tokio::sync::Notify>,
        _flag: DropFlag,
    }

    #[async_trait::async_trait]
    impl SubPlayer for StuckPlayer {
        async fn add_sub(&mut self, _p: &Path) -> Result<(), PlayerError> {
            self.reached.notify_one();
            std::future::pending().await
        }
        async fn reload_sub(&mut self) -> Result<(), PlayerError> {
            Ok(())
        }
    }

    #[tokio::test(start_paused = true)]
    async fn stop_signal_drops_the_player_and_leaves_no_complete_mark() {
        let mut f = fx(info(&["en"]), 200, true, false);
        let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reached = Arc::new(tokio::sync::Notify::new());
        let (d, r) = (dropped.clone(), reached.clone());
        f.deps.player = Box::new(move |_, _, _, _, _| {
            let p = StuckPlayer {
                reached: r.clone(),
                _flag: DropFlag(d.clone()),
            };
            Box::pin(async move { Ok(Box::new(p) as Box<dyn SubPlayer>) })
        });
        // Leftovers of a killed mpv: the run must clear them.
        let sock = socket_path();
        std::fs::write(&sock, b"").unwrap();
        std::fs::write(sock.with_extension("glsl"), b"").unwrap();
        let stop = async { reached.notified().await };
        let out = run_until("u", RunOptions::default(), &f.deps, stop)
            .await
            .unwrap();
        assert!(matches!(out, Outcome::Interrupted), "{out:?}");
        assert!(dropped.load(Ordering::SeqCst), "player not dropped");
        assert!(!f.deps.cache.is_complete("vid1", "tr"));
        assert!(!sock.exists() && !sock.with_extension("glsl").exists());
    }

    /// A player whose `wait` never returns (an embedded mpv still playing).
    struct WaitingPlayer {
        waiting: Arc<tokio::sync::Notify>,
    }

    #[async_trait::async_trait]
    impl SubPlayer for WaitingPlayer {
        async fn add_sub(&mut self, _p: &Path) -> Result<(), PlayerError> {
            Ok(())
        }
        async fn reload_sub(&mut self) -> Result<(), PlayerError> {
            Ok(())
        }
        async fn wait(&mut self) {
            self.waiting.notify_one();
            std::future::pending().await
        }
    }

    /// Runs until the player starts waiting (the video plays on) and returns
    /// the events seen by then.
    async fn events_when_player_waits(f: &mut Fx) -> Vec<RunEvent> {
        let waiting = Arc::new(tokio::sync::Notify::new());
        let w = waiting.clone();
        f.deps.player = Box::new(move |_, _, _, _, _| {
            let p = WaitingPlayer { waiting: w.clone() };
            Box::pin(async move { Ok(Box::new(p) as Box<dyn SubPlayer>) })
        });
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let opts = RunOptions {
            events: Some(tx),
            ..RunOptions::default()
        };
        let stop = async { waiting.notified().await };
        run_until("u", opts, &f.deps, stop).await.unwrap();
        let mut seen = Vec::new();
        while let Ok(e) = rx.try_recv() {
            seen.push(e);
        }
        seen
    }

    #[tokio::test(start_paused = true)]
    async fn translation_is_reported_done_before_the_video_ends() {
        // Ready track, cache hit and a finished translation all wait for the
        // player afterwards; the window must hear "done" first, or it shows
        // "translating" over a video that has its subtitles.
        for subs in [&["tr"][..], &["en"][..]] {
            let mut f = fx(info(subs), 4, true, false);
            let seen = events_when_player_waits(&mut f).await;
            assert!(
                seen.contains(&RunEvent::TranslationDone),
                "{subs:?}: {seen:?}"
            );
        }
        let mut f = fx(info(&["en"]), 4, true, false);
        run("u", no_play(), &f.deps).await.unwrap();
        let seen = events_when_player_waits(&mut f).await;
        assert!(seen.contains(&RunEvent::TranslationDone), "cache: {seen:?}");
        assert!(seen.contains(&RunEvent::FirstSub), "cache: {seen:?}");
        // Without a player (translate only) a ready track says so as well.
        let f = fx(info(&["tr"]), 4, true, false);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let opts = RunOptions {
            events: Some(tx),
            ..no_play()
        };
        run("u", opts, &f.deps).await.unwrap();
        let mut seen = Vec::new();
        while let Ok(e) = rx.try_recv() {
            seen.push(e);
        }
        assert!(
            seen.contains(&RunEvent::TranslationDone),
            "no_play: {seen:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn stop_signal_ends_a_run_waiting_on_the_player() {
        let mut f = fx(info(&["en"]), 3, true, false);
        let waiting = Arc::new(tokio::sync::Notify::new());
        let w = waiting.clone();
        f.deps.player = Box::new(move |_, _, _, _, _| {
            let p = WaitingPlayer { waiting: w.clone() };
            Box::pin(async move { Ok(Box::new(p) as Box<dyn SubPlayer>) })
        });
        let stop = async { waiting.notified().await };
        let out = run_until("u", RunOptions::default(), &f.deps, stop)
            .await
            .unwrap();
        assert!(matches!(out, Outcome::Interrupted), "{out:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn stop_signal_interrupts_a_no_play_run_too() {
        // No player exists: the run ends as Interrupted only because `stop`
        // (a signal) fired, never because a player closed.
        let mut f = fx(info(&[]), 3, true, false);
        with_whisper(&mut f, 70_000, 1_000);
        whisper_cfg(&f, 30, 20);
        let out = run_until(
            "u",
            no_play(),
            &f.deps,
            tokio::time::sleep(Duration::from_millis(500)),
        )
        .await
        .unwrap();
        assert!(matches!(out, Outcome::Interrupted), "{out:?}");
        assert!(!f.deps.cache.is_complete("vid1", "tr"));
    }

    #[tokio::test(start_paused = true)]
    async fn run_that_ends_first_is_finished() {
        let f = fx(info(&["en"]), 3, true, false);
        let out = run_until("u", no_play(), &f.deps, std::future::pending())
            .await
            .unwrap();
        assert!(matches!(out, Outcome::Finished(_)), "{out:?}");
        assert!(f.deps.cache.is_complete("vid1", "tr"));
    }

    #[tokio::test]
    async fn early_error_aborts_the_launching_player() {
        let mut f = fx(info(&["en"]), 3, true, false);
        f.deps.info = Box::new(|_| Box::pin(async { Err(SourceError::Fetch("boom".into())) }));
        let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let d = dropped.clone();
        f.deps.player = Box::new(move |_, _, _, _, _| {
            let flag = DropFlag(d.clone());
            Box::pin(async move {
                let _flag = flag;
                std::future::pending::<Result<Box<dyn SubPlayer>, PlayerError>>().await
            })
        });
        let err = run("u", RunOptions::default(), &f.deps).await.unwrap_err();
        assert!(matches!(err, AppError::Source(_)), "{err:?}");
        for _ in 0..5 {
            tokio::task::yield_now().await;
        }
        assert!(dropped.load(Ordering::SeqCst), "launch task leaked");
    }

    #[tokio::test]
    async fn sign_in_error_sends_event_then_error() {
        let mut f = fx(info(&["en"]), 3, true, false);
        f.deps.info = Box::new(|_| Box::pin(async { Err(SourceError::SignInRequired) }));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let opts = RunOptions {
            no_play: true,
            events: Some(tx),
            ..Default::default()
        };
        let err = run("u", opts, &f.deps).await.unwrap_err();
        assert!(err.is_sign_in_block(), "{err:?}");
        let mut got = Vec::new();
        while let Ok(e) = rx.try_recv() {
            got.push(e);
        }
        let tail: Vec<_> = got
            .iter()
            .filter(|e| matches!(e, RunEvent::SignInRequired | RunEvent::Error { .. }))
            .collect();
        assert_eq!(
            tail,
            [
                &RunEvent::SignInRequired,
                &RunEvent::Error {
                    message: messages::mx().err_yt_sign_in.into()
                }
            ]
        );
    }

    #[tokio::test]
    async fn run_without_engine_reports_no_engine() {
        let f = fx(info(&["en"]), 3, false, false);
        let err = run("u", no_play(), &f.deps).await.unwrap_err();
        assert!(
            matches!(err, AppError::Config(ConfigError::NoEngine)),
            "{err:?}"
        );
        assert!(err.user_message().contains("chevren config path"));
    }

    #[tokio::test]
    async fn gemini_engine_without_keys_reports_no_engine() {
        let f = fx(info(&["en"]), 3, false, false);
        let cfg = Config {
            engines: vec![EngineConfig {
                kind: EngineKind::Gemini,
                base_url: None,
                models: vec!["m".into()],
                api_keys: vec![],
                thinking: None,
                timeout_secs: None,
                profile: None,
                batch_lines: None,
                first_batch_lines: None,
                rpm: Default::default(),
                rpd: Default::default(),
            }],
            ..Config::default()
        };
        std::fs::write(&f.deps.config_path, toml::to_string(&cfg).unwrap()).unwrap();
        let err = run("u", no_play(), &f.deps).await.unwrap_err();
        assert!(
            matches!(err, AppError::Config(ConfigError::NoEngine)),
            "{err:?}"
        );
    }

    // ---- resuming an unfinished run ----

    /// Makes a finished run look unfinished: no `.done`, the saved state edited by `edit`.
    fn unfinish(f: &Fx, edit: impl FnOnce(&mut crate::cache::CuesFile)) {
        let mut cf = cues_file(f);
        edit(&mut cf);
        f.deps.cache.write_cues_atomic("vid1", "tr", &cf).unwrap();
        let done = f
            .deps
            .cache
            .cues_path("vid1", "tr")
            .with_file_name("tr.done");
        std::fs::remove_file(done).unwrap();
        assert!(!f.deps.cache.is_complete("vid1", "tr"));
    }

    fn cue_texts(f: &Fx) -> Vec<String> {
        cues_file(f).cues.iter().map(|c| c.text.clone()).collect()
    }

    #[tokio::test]
    async fn unfinished_whisper_run_resumes_without_redoing_finished_windows() {
        let mut f = fx(info(&[]), 3, true, false);
        let calls = with_whisper(&mut f, 70_000, 0);
        run("u", no_play(), &f.deps).await.unwrap();
        // As if the run died after window 1: window 2 and the end marker are gone.
        unfinish(&f, |cf| {
            cf.cues.retain(|c| c.start_ms < 40_000);
            cf.windows_done = vec![0, 1];
            cf.whisper_total_windows = None;
        });
        calls.lock().unwrap().clear();
        let before = f.engine_calls.load(Ordering::SeqCst);
        let r = run("u", no_play(), &f.deps).await.unwrap();
        assert_eq!(
            *calls.lock().unwrap(),
            vec![(37_000, 33_000)],
            "only window 2"
        );
        assert_eq!(
            f.engine_calls.load(Ordering::SeqCst) - before,
            1,
            "translated lines are not sent again"
        );
        assert_eq!(r.untranslated, 0);
        assert!(f.deps.cache.is_complete("vid1", "tr"));
        assert_eq!(cues_file(&f).windows_done, vec![0, 1, 2]);
        assert_eq!(cue_texts(&f), ["tr:w0", "tr:w7000", "tr:w37000"]);
        assert_eq!(read(&f).len(), 3);
    }

    #[tokio::test]
    async fn resume_after_a_spent_quota_translates_the_saved_source_lines_without_asr() {
        let mut f = fx(info(&[]), 3, true, false);
        let calls = with_whisper(&mut f, 70_000, 0);
        f.deps.chain = Some(EngineChain::new(vec![Slot {
            engine: Arc::new(Limited),
            model: "m".into(),
            key: "k".into(),
        }]));
        let r = run("u", no_play(), &f.deps).await.unwrap();
        assert_eq!(r.untranslated, 3);
        assert!(!f.deps.cache.is_complete("vid1", "tr"));
        // Whisper went on: everything is transcribed and saved, in the source language.
        let cf = cues_file(&f);
        assert_eq!(cf.windows_done, vec![0, 1, 2]);
        assert_eq!(cf.whisper_total_windows, Some(3));
        assert_eq!(cue_texts(&f), ["w0", "w7000", "w37000"]);
        assert!(cf.cues.iter().all(|c| c.untranslated));
        // A later run with a working engine only translates.
        calls.lock().unwrap().clear();
        f.deps.chain = Some(chain(&f.engine_calls));
        let before = f.engine_calls.load(Ordering::SeqCst);
        let r = run("u", no_play(), &f.deps).await.unwrap();
        assert!(
            calls.lock().unwrap().is_empty(),
            "no ASR for finished windows"
        );
        assert!(f.engine_calls.load(Ordering::SeqCst) > before);
        assert_eq!(r.untranslated, 0);
        assert!(f.deps.cache.is_complete("vid1", "tr"));
        assert_eq!(cue_texts(&f), ["tr:w0", "tr:w7000", "tr:w37000"]);
        assert!(cues_file(&f).cues.iter().all(|c| !c.untranslated));
    }

    #[tokio::test]
    async fn resume_sends_only_the_untranslated_whisper_cue_again() {
        let mut f = fx(info(&[]), 3, true, false);
        let calls = with_whisper(&mut f, 70_000, 0);
        run("u", no_play(), &f.deps).await.unwrap();
        unfinish(&f, |cf| {
            let c = &mut cf.cues[1];
            c.text = "w7000".into();
            c.untranslated = true;
        });
        calls.lock().unwrap().clear();
        let before = f.engine_calls.load(Ordering::SeqCst);
        run("u", no_play(), &f.deps).await.unwrap();
        assert!(calls.lock().unwrap().is_empty());
        assert_eq!(f.engine_calls.load(Ordering::SeqCst) - before, 1);
        assert_eq!(cue_texts(&f), ["tr:w0", "tr:w7000", "tr:w37000"]);
        assert!(f.deps.cache.is_complete("vid1", "tr"));
    }

    #[tokio::test]
    async fn caption_run_resumes_only_its_untranslated_lines() {
        let f = fx(info(&["en"]), 10, true, false);
        run("u", no_play(), &f.deps).await.unwrap();
        assert!(f.deps.cache.is_complete("vid1", "tr"));
        unfinish(&f, |cf| {
            for c in &mut cf.cues[3..5] {
                c.text = c.text.trim_start_matches("tr:").to_string();
                c.untranslated = true;
            }
        });
        let before = f.engine_calls.load(Ordering::SeqCst);
        let r = run("u", no_play(), &f.deps).await.unwrap();
        assert_eq!(
            f.engine_calls.load(Ordering::SeqCst) - before,
            1,
            "one request for the two missing lines"
        );
        assert_eq!(r.untranslated, 0);
        assert!(f.deps.cache.is_complete("vid1", "tr"));
        let want: Vec<String> = (0..10).map(|i| format!("tr:line {i}")).collect();
        assert_eq!(cue_texts(&f), want);
        let srt: Vec<String> = read(&f).into_iter().map(|c| c.text).collect();
        assert_eq!(srt, want);
    }

    #[tokio::test]
    async fn caption_run_cut_short_by_a_spent_quota_resumes_later() {
        let mut f = fx(info(&["en"]), 10, true, false);
        f.deps.chain = Some(EngineChain::new(vec![Slot {
            engine: Arc::new(Limited),
            model: "m".into(),
            key: "k".into(),
        }]));
        let r = run("u", no_play(), &f.deps).await.unwrap();
        assert_eq!(r.untranslated, 10);
        f.deps.chain = Some(chain(&f.engine_calls));
        let r = run("u", no_play(), &f.deps).await.unwrap();
        assert_eq!(r.untranslated, 0);
        assert!(f.deps.cache.is_complete("vid1", "tr"));
        let want: Vec<String> = (0..10).map(|i| format!("tr:line {i}")).collect();
        assert_eq!(cue_texts(&f), want);
    }

    #[tokio::test]
    async fn a_changed_window_length_does_not_resume_but_starts_over() {
        let mut f = fx(info(&[]), 3, true, false);
        let calls = with_whisper(&mut f, 70_000, 0);
        run("u", no_play(), &f.deps).await.unwrap();
        unfinish(&f, |cf| {
            cf.windows_done = vec![0, 1];
            cf.whisper_total_windows = None;
        });
        whisper_cfg(&f, 20, 20);
        calls.lock().unwrap().clear();
        run("u", no_play(), &f.deps).await.unwrap();
        // 10 s first window, then 20 s windows: 4 windows over 70 s, all redone.
        assert_eq!(calls.lock().unwrap().len(), 4);
    }

    #[tokio::test]
    async fn refresh_ignores_the_saved_progress() {
        let mut f = fx(info(&[]), 3, true, false);
        let calls = with_whisper(&mut f, 70_000, 0);
        run("u", no_play(), &f.deps).await.unwrap();
        unfinish(&f, |cf| {
            cf.windows_done = vec![0, 1];
            cf.whisper_total_windows = None;
        });
        calls.lock().unwrap().clear();
        let opts = RunOptions {
            refresh: true,
            ..no_play()
        };
        run("u", opts, &f.deps).await.unwrap();
        assert_eq!(calls.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn refresh_whisper_redoes_the_windows_but_keeps_caption_lines() {
        let mut f = fx(info(&[]), 3, true, false);
        let calls = with_whisper(&mut f, 70_000, 0);
        run("u", no_play(), &f.deps).await.unwrap();
        unfinish(&f, |cf| {
            cf.windows_done = vec![0, 1];
            cf.whisper_total_windows = None;
        });
        calls.lock().unwrap().clear();
        let opts = RunOptions {
            refresh_whisper: true,
            ..no_play()
        };
        run("u", opts, &f.deps).await.unwrap();
        assert_eq!(calls.lock().unwrap().len(), 3);
        assert!(f.deps.cache.is_complete("vid1", "tr"));
    }

    #[tokio::test]
    async fn a_stale_untranslated_caption_line_does_not_block_completion() {
        let f = fx(info(&["en"]), 10, true, false);
        run("u", no_play(), &f.deps).await.unwrap();
        unfinish(&f, |cf| {
            let c = cf.cues.last_mut().unwrap();
            c.start_ms = 500_000;
            c.end_ms = 501_000;
            c.untranslated = true;
        });
        run("u", no_play(), &f.deps).await.unwrap();
        assert!(f.deps.cache.is_complete("vid1", "tr"));
        // The line that lost its cue is translated again.
        let want: Vec<String> = (0..10).map(|i| format!("tr:line {i}")).collect();
        assert_eq!(cue_texts(&f), want);
    }
}
