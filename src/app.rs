//! End-to-end `run`: metadata, caption selection, progressive translation and playback.

use std::future::Future;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::future::BoxFuture;

use crate::cache::Cache;
use crate::config::{Config, ConfigError, SubtitleStyle};
use crate::cue::{Cue, Origin};
use crate::messages;
use crate::pipeline::translate_cues;
use crate::player::{Mpv, PlayerError, SubPlayer};
use crate::source::SourceError;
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
    Io(#[from] std::io::Error),
}

impl AppError {
    /// Turkish text shown to the user.
    pub fn user_message(&self) -> String {
        match self {
            AppError::Config(ConfigError::NoEngine) => messages::ERR_NO_ENGINE.into(),
            AppError::Config(e) => format!("ayar hatası: {e}"),
            AppError::Source(SourceError::YtDlpMissing) => messages::ERR_YTDLP_MISSING.into(),
            AppError::Source(e) => format!("video bilgisi alınamadı: {e}"),
            AppError::NoCaptions => messages::ERR_NO_CAPTIONS.into(),
            AppError::Player(PlayerError::MpvMissing) => messages::ERR_MPV_MISSING.into(),
            AppError::Player(PlayerError::Unsupported) => messages::ERR_PLAYER_UNSUPPORTED.into(),
            AppError::Player(e) => format!("oynatıcı hatası: {e}"),
            AppError::Subtitle(e) => format!("altyazı okunamadı: {e}"),
            AppError::Io(e) => format!("dosya hatası: {e}"),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct RunOptions {
    pub no_play: bool,
    pub from: Option<String>,
    pub to: Option<String>,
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
type PlayerFn = Box<
    dyn Fn(
            &str,
            &Path,
            &SubtitleStyle,
        ) -> BoxFuture<'static, Result<Box<dyn SubPlayer>, PlayerError>>
        + Send
        + Sync,
>;

pub struct Deps {
    pub config_path: PathBuf,
    pub cache: Cache,
    pub info: InfoFn,
    pub fetch: FetchFn,
    /// `None` builds the chain from the config.
    pub chain: Option<EngineChain>,
    pub player: PlayerFn,
}

impl Deps {
    pub fn real() -> Deps {
        Deps {
            config_path: Config::default_path(),
            cache: Cache::new(Cache::default_root()),
            info: Box::new(|u| {
                let u = u.to_string();
                Box::pin(async move { fetch_info(&u).await })
            }),
            fetch: Box::new(|u| {
                let u = u.to_string();
                Box::pin(async move { fetch_text(&u).await })
            }),
            chain: None,
            player: Box::new(|media, socket, style| {
                let (m, s, st) = (media.to_string(), socket.to_path_buf(), style.clone());
                Box::pin(async move {
                    let mpv = Mpv::launch(&m, &s, &st).await?;
                    Ok(Box::new(mpv) as Box<dyn SubPlayer>)
                })
            }),
        }
    }
}

fn socket_path() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join(format!("chevren-mpv-{}.sock", std::process::id()))
}

/// Plays a finished subtitle file and waits for the player to exit.
async fn play_static(launch: PlayerLaunch, socket: &Path, srt: &Path) -> Result<(), AppError> {
    let mut player = launch.await?;
    let res = player.add_sub(srt).await;
    match res {
        Ok(()) => player.wait().await,
        Err(PlayerError::Closed) => {}
        Err(e) => return Err(e.into()),
    }
    let _ = std::fs::remove_file(socket);
    Ok(())
}

/// A player launched in the background while metadata is still loading.
type PlayerLaunch = Pin<Box<dyn Future<Output = Result<Box<dyn SubPlayer>, AppError>> + Send>>;

fn spawn_player(deps: &Deps, media: &str, socket: &Path, style: &SubtitleStyle) -> PlayerLaunch {
    let fut = (deps.player)(media, socket, style);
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
fn stage(started: Instant, name: &str) {
    if std::env::var_os("CHEVREN_DEBUG").is_some() {
        eprintln!(
            "[chevren debug] t={}ms {name}",
            started.elapsed().as_millis()
        );
    }
}

pub async fn run(input: &str, opts: RunOptions, deps: &Deps) -> Result<RunReport, AppError> {
    let started = Instant::now();
    let cfg =
        Config::load_or_init(&deps.config_path)?.with_langs(opts.from.clone(), opts.to.clone());
    // mpv takes seconds to start and load the stream, so it starts now and
    // overlaps with the yt-dlp lookup and the first translation request.
    let socket = socket_path();
    let launch = (!opts.no_play).then(|| spawn_player(deps, input, &socket, &cfg.subtitle));
    let info = (deps.info)(input).await?;
    stage(started, "info");
    let lang = cfg.target_lang.clone();
    let srt = deps.cache.srt_path(&info.id, &lang);
    let mut report = RunReport {
        video_id: info.id.clone(),
        lang: lang.clone(),
        untranslated: 0,
        from_cache: false,
        first_sub_after: None,
    };

    if deps.cache.is_complete(&info.id, &lang) {
        report.from_cache = true;
        if let Some(l) = launch {
            play_static(l, &socket, &srt).await?;
        }
        return Ok(report);
    }

    let choice =
        select_track(&info, &cfg.source_lang, &cfg.target_lang).ok_or(AppError::NoCaptions)?;
    if let Some(dir) = srt.parent() {
        std::fs::create_dir_all(dir)?;
    }

    let (url, origin) = match choice {
        TrackChoice::Ready { url, .. } => {
            let cues = parse_track(&(deps.fetch)(&url).await?, Origin::Channel, false)?;
            write_srt_atomic(&srt, &cues)?;
            deps.cache.mark_complete(&info.id, &lang)?;
            if let Some(l) = launch {
                play_static(l, &socket, &srt).await?;
            }
            return Ok(report);
        }
        TrackChoice::Translate { url, origin, .. } => (url, origin),
    };

    let built;
    let chain = match &deps.chain {
        Some(c) => c,
        None => {
            cfg.require_engine()?;
            built = EngineChain::from_config(&cfg.engines)?;
            &built
        }
    };
    if chain.is_empty() {
        return Err(ConfigError::NoEngine.into());
    }
    let source = parse_track(
        &(deps.fetch)(&url).await?,
        origin,
        matches!(origin, Origin::Auto),
    )?;
    stage(started, "vtt");

    let player: Arc<tokio::sync::Mutex<Option<Box<dyn SubPlayer>>>> =
        Arc::new(tokio::sync::Mutex::new(match launch {
            Some(l) => Some(l.await?),
            None => None,
        }));

    stage(started, "player ready");
    let first_sub: Arc<Mutex<Option<Duration>>> = Arc::new(Mutex::new(None));
    let failure: Arc<Mutex<Option<AppError>>> = Arc::new(Mutex::new(None));
    // Set while the newest batch is not yet loaded by the player.
    let stale: Arc<Mutex<bool>> = Arc::new(Mutex::new(false));
    let out = translate_cues(&source, chain, &cfg, |cues| {
        if let Err(e) = write_srt_atomic(&srt, cues) {
            *failure.lock().unwrap() = Some(e.into());
            return futures::future::Either::Left(std::future::ready(ControlFlow::Break(())));
        }
        stage(started, "batch translated");
        let (player, first_sub, failure, srt, stale) = (
            player.clone(),
            first_sub.clone(),
            failure.clone(),
            srt.clone(),
            stale.clone(),
        );
        futures::future::Either::Right(async move {
            let mut guard = player.lock().await;
            let Some(p) = guard.as_mut() else {
                return ControlFlow::Continue(());
            };
            let first = first_sub.lock().unwrap().is_none();
            let res = if first {
                p.add_sub(&srt).await
            } else {
                p.reload_sub().await
            };
            match res {
                Ok(()) => {
                    *stale.lock().unwrap() = false;
                    if first {
                        let d = started.elapsed();
                        *first_sub.lock().unwrap() = Some(d);
                        eprintln!("{}: {:.1} sn", messages::INFO_FIRST_SUB, d.as_secs_f64());
                    }
                    ControlFlow::Continue(())
                }
                Err(PlayerError::Closed) => {
                    *guard = None;
                    ControlFlow::Break(())
                }
                // A later reload may fail while mpv is busy; the first
                // subtitle works and the next batch reloads again (the
                // last one is retried after the loop).
                Err(e) if !first => {
                    *stale.lock().unwrap() = true;
                    if std::env::var_os("CHEVREN_DEBUG").is_some() {
                        eprintln!("chevren: sub-reload skipped: {e}");
                    }
                    ControlFlow::Continue(())
                }
                Err(e) => {
                    *failure.lock().unwrap() = Some(e.into());
                    ControlFlow::Break(())
                }
            }
        })
    })
    .await;

    if let Some(e) = failure.lock().unwrap().take() {
        return Err(e);
    }
    let mut loaded = true;
    if !out.stopped && *stale.lock().unwrap() {
        // The newest batch never reached the player and no later batch will
        // reload it: try once more.
        loaded = match player.lock().await.as_mut() {
            Some(p) => match p.reload_sub().await {
                Ok(()) => true,
                Err(PlayerError::Closed) => true,
                Err(_) => false,
            },
            None => true,
        };
        if !loaded {
            eprintln!("{}", messages::WARN_LAST_RELOAD_FAILED);
        }
    }
    if !out.stopped && out.untranslated == 0 && loaded {
        deps.cache.mark_complete(&info.id, &lang)?;
    }
    report.untranslated = out.untranslated;
    report.first_sub_after = *first_sub.lock().unwrap();
    if let Some(p) = player.lock().await.as_mut() {
        p.wait().await;
    }
    let _ = std::fs::remove_file(&socket);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{EngineConfig, EngineKind};
    use crate::source::youtube::Track;
    use crate::subtitle::srt::parse_srt;
    use crate::translate::{Engine, EngineError, Slot};
    use std::collections::BTreeMap;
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
            subtitles: m,
            automatic_captions: BTreeMap::new(),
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
            player: Box::new(|_, _, _| Box::pin(async { Err(PlayerError::MpvMissing) })),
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
        f.deps.player = Box::new(move |_, _, _| {
            o2.lock().unwrap().push("player");
            Box::pin(async { Err(PlayerError::MpvMissing) })
        });
        let _ = run("u", RunOptions::default(), &f.deps).await;
        assert_eq!(order.lock().unwrap().first(), Some(&"player"));
    }

    #[tokio::test]
    async fn run_fails_cleanly_without_captions() {
        let f = fx(info(&[]), 3, true, false);
        let err = run("u", no_play(), &f.deps).await.unwrap_err();
        assert!(matches!(err, AppError::NoCaptions), "{err:?}");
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

    struct Limited;

    #[async_trait::async_trait]
    impl Engine for Limited {
        async fn complete(&self, _m: &str, _k: &str, _p: &str) -> Result<String, EngineError> {
            Err(EngineError::RateLimited)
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
        f.deps.player = Box::new(move |_, _, _| {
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
        let mut f = fx(info(&["en"]), 50, true, false);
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
        let mut f = fx(info(&["en"]), 50, true, false);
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
        let mut f = fx(info(&["en"]), 50, true, false);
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

    #[tokio::test]
    async fn early_error_aborts_the_launching_player() {
        let mut f = fx(info(&["en"]), 3, true, false);
        f.deps.info = Box::new(|_| Box::pin(async { Err(SourceError::Fetch("boom".into())) }));
        let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let d = dropped.clone();
        f.deps.player = Box::new(move |_, _, _| {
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
}
