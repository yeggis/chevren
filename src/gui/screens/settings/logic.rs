//! Settings logic that does not draw: key masking, which file is in effect,
//! engine/model edits, the speech-model delete guard and the download that
//! outlives the page. Everything here is unit tested; the screen only calls it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use eframe::egui;

use crate::asr::model::{self, ModelInfo};
use crate::config::{Config, EngineConfig, EngineKind};
use crate::gui::connect::{self, ConnectError};
use crate::gui::first_run::{gemini_engine, ollama_engine, spawn};
use crate::gui::text;

pub const GEMINI_BASE: &str = "https://generativelanguage.googleapis.com";
pub const OLLAMA_ROOT: &str = "http://localhost:11434";

// ---------------------------------------------------------------------------
// Pure logic (unit tested)
// ---------------------------------------------------------------------------

/// A key as shown on screen: dots and at most the last four characters. A
/// key too short to hide four characters shows dots only.
pub fn mask_key(key: &str) -> String {
    let chars: Vec<char> = key.trim().chars().collect();
    if chars.len() < 12 {
        return "••••••••".to_string();
    }
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("••••••••{tail}")
}

/// Which file holds the connections that are in effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `app.toml` has an `engines` list (it wins, even when empty).
    App,
    /// Only `config.toml` has connections.
    File,
    None,
    /// `app.toml` cannot be read: nothing is in effect until it is fixed.
    Broken,
}

pub fn source_of(broken: bool, app_has_engines: bool, file_engines: usize) -> Source {
    if broken {
        Source::Broken
    } else if app_has_engines {
        Source::App
    } else if file_engines > 0 {
        Source::File
    } else {
        Source::None
    }
}

/// The one line that says which file is in effect.
pub fn source_line(src: Source) -> &'static str {
    match src {
        Source::App => text::tx().set_in_effect_app,
        Source::File => text::tx().set_in_effect_config,
        Source::None => text::tx().set_in_effect_none,
        Source::Broken => "",
    }
}

/// Moves engine `i` one place up or down; false when it cannot move.
pub fn move_engine(engines: &mut [EngineConfig], i: usize, up: bool) -> bool {
    let j = if up { i.checked_sub(1) } else { Some(i + 1) };
    match j {
        Some(j) if i < engines.len() && j < engines.len() => {
            engines.swap(i, j);
            true
        }
        _ => false,
    }
}

/// Moves model `mi` of engine `ei` one place up or down inside its engine.
pub fn move_model(engines: &mut [EngineConfig], ei: usize, mi: usize, up: bool) -> bool {
    let Some(e) = engines.get_mut(ei) else {
        return false;
    };
    let j = if up { mi.checked_sub(1) } else { Some(mi + 1) };
    match j {
        Some(j) if mi < e.models.len() && j < e.models.len() => {
            e.models.swap(mi, j);
            true
        }
        _ => false,
    }
}

/// Adds a Gemini key to the first Gemini connection (or makes one). A key
/// already present is not added twice.
pub fn add_gemini_key(engines: &mut Vec<EngineConfig>, key: &str) -> Result<(), String> {
    let key = key.trim();
    if key.is_empty() {
        return Err(text::tx().set_action_failed.to_string());
    }
    if engines.iter().any(|e| e.api_keys.iter().any(|k| k == key)) {
        return Ok(());
    }
    match engines.iter_mut().find(|e| e.kind == EngineKind::Gemini) {
        Some(e) => e.api_keys.push(key.to_string()),
        None => engines.push(gemini_engine(key)?),
    }
    Ok(())
}

/// Removes one key; a Gemini connection left without keys goes with it.
pub fn remove_gemini_key(engines: &mut Vec<EngineConfig>, ei: usize, ki: usize) -> bool {
    let Some(e) = engines.get_mut(ei) else {
        return false;
    };
    if e.kind != EngineKind::Gemini || ki >= e.api_keys.len() {
        return false;
    }
    e.api_keys.remove(ki);
    if e.api_keys.is_empty() {
        engines.remove(ei);
    }
    true
}

/// `http://host:11434/v1` -> `http://host:11434`.
pub fn ollama_root(base: &str) -> String {
    let b = base.trim().trim_end_matches('/');
    b.strip_suffix("/v1").unwrap_or(b).to_string()
}

pub fn ollama_base(root: &str) -> String {
    format!("{}/v1", root.trim().trim_end_matches('/'))
}

pub fn valid_ollama_url(s: &str) -> bool {
    let s = s.trim();
    (s.starts_with("http://") || s.starts_with("https://")) && s.len() > 8 && !s.contains(' ')
}

pub fn is_ollama_for(e: &EngineConfig, root: &str) -> bool {
    e.kind == EngineKind::OpenaiCompat
        && e.base_url.as_deref().map(ollama_root).as_deref() == Some(root.trim_end_matches('/'))
}

/// Adds a local model to the Ollama connection at `root` (or makes one).
pub fn add_ollama_model(
    engines: &mut Vec<EngineConfig>,
    root: &str,
    model: &str,
) -> Result<(), String> {
    let model = model.trim();
    if model.is_empty() {
        return Err(text::tx().set_action_failed.to_string());
    }
    let root = root.trim().trim_end_matches('/');
    if let Some(e) = engines.iter_mut().find(|e| is_ollama_for(e, root)) {
        if !e.models.iter().any(|m| m == model) {
            e.models.push(model.to_string());
        }
        return Ok(());
    }
    let mut e = ollama_engine(model)?;
    e.base_url = Some(ollama_base(root));
    engines.push(e);
    Ok(())
}

/// Removes one model; a connection left without models goes with it.
pub fn remove_model(engines: &mut Vec<EngineConfig>, ei: usize, mi: usize) -> bool {
    let Some(e) = engines.get_mut(ei) else {
        return false;
    };
    if mi >= e.models.len() {
        return false;
    }
    e.models.remove(mi);
    if e.models.is_empty() {
        engines.remove(ei);
    }
    true
}

/// How much of a download is on disk (0..=1).
pub fn partial_fraction(done: u64, total: u64) -> f32 {
    if total == 0 {
        return 0.0;
    }
    (done as f64 / total as f64).clamp(0.0, 1.0) as f32
}

/// Two or three ASCII letters (`en`, `tr`, `fil`).
pub fn valid_lang(s: &str) -> bool {
    let s = s.trim();
    (2..=3).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphabetic())
}

fn kind_key(k: EngineKind) -> &'static str {
    match k {
        EngineKind::Gemini => "gemini",
        EngineKind::OpenaiCompat => "openai_compat",
    }
}

/// "ölçüm 7,9" for a measured model, `None` when nothing was measured.
pub fn quality_label(kind: EngineKind, model: &str, from: &str, to: &str) -> Option<String> {
    let e = crate::model_quality::lookup(kind_key(kind), model, from, to)?;
    e.overall.map(text::set_measured)
}

pub fn guard(p: &Path) -> std::io::Result<()> {
    if crate::uninstall::is_safe_target(p) {
        Ok(())
    } else {
        Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            text::tx().set_action_failed,
        ))
    }
}

/// Deletes a speech model and its half-downloaded file from `dir`, after
/// the same path guard `uninstall` uses (absolute, no `..`, `chevren` part).
pub fn delete_speech_model(dir: &Path, info: &ModelInfo) -> std::io::Result<()> {
    let file = model::model_path_in(dir, info);
    let part = part_path(dir, info);
    guard(&file)?;
    guard(&part)?;
    for p in [&file, &part] {
        match std::fs::remove_file(p) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

pub fn part_path(dir: &Path, info: &ModelInfo) -> PathBuf {
    dir.join(format!("{}.part", info.file))
}

/// Size of the half-downloaded file, 0 when there is none.
pub fn partial_bytes(dir: &Path, info: &ModelInfo) -> u64 {
    std::fs::metadata(part_path(dir, info)).map_or(0, |m| m.len())
}

/// A key may be added once it passed the test, or when the test could not
/// reach the service; only a refused key (or no test yet) blocks it.
pub fn key_addable(test: Option<&Result<(), ConnectError>>) -> bool {
    matches!(test, Some(Ok(())) | Some(Err(ConnectError::Network)))
}

/// The pair to save when the typed direction differs from the current one.
pub fn direction_to_save(
    from: &str,
    to: &str,
    cur_from: &str,
    cur_to: &str,
) -> Option<(String, String)> {
    if !valid_lang(from) || !valid_lang(to) {
        return None;
    }
    let (f, t) = (
        from.trim().to_ascii_lowercase(),
        to.trim().to_ascii_lowercase(),
    );
    (f != cur_from.to_ascii_lowercase() || t != cur_to.to_ascii_lowercase()).then_some((f, t))
}

/// Another process (or an earlier run) holds the download lock of `info`.
pub fn lock_is_live(dir: &Path, info: &ModelInfo) -> bool {
    let lock = format!("{}.lock", part_path(dir, info).display());
    std::fs::metadata(lock)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < Duration::from_secs(60))
}

/// Body of the model delete dialog.
pub fn model_del_body(in_use: bool) -> String {
    if in_use {
        format!(
            "{} {}",
            text::tx().set_model_del_body,
            text::tx().set_model_del_in_use
        )
    } else {
        text::tx().set_model_del_body.to_string()
    }
}

/// A speech model download that outlives the settings page.
#[derive(Default)]
pub struct Downloads {
    cur: Option<Download>,
    /// A model being pulled by Ollama.
    pull: Option<Pull>,
    /// A pull just finished (the model's name): the page looks again.
    pulled: Option<String>,
    /// A speech-model download that failed (its name), not taken yet.
    failed_speech: Option<&'static str>,
    /// An Ollama pull that failed (its name), not taken yet.
    failed_pull: Option<String>,
}

struct Pull {
    name: String,
    rx: Receiver<Result<(), ConnectError>>,
    cancel: Option<tokio::sync::oneshot::Sender<()>>,
    cancelled: bool,
    /// Fraction done in thousandths (written by the worker thread).
    permille: Arc<AtomicU32>,
}

struct Download {
    name: &'static str,
    rx: Receiver<Result<(), String>>,
    cancel: Option<tokio::sync::oneshot::Sender<()>>,
    cancelled: bool,
}

impl Downloads {
    /// A pull that is `permille`/1000 done, without any thread (snapshots).
    #[cfg(test)]
    pub(crate) fn preset_pull(name: &str, permille: u32) -> Downloads {
        let (_tx, rx) = std::sync::mpsc::channel();
        Downloads {
            pull: Some(Pull {
                name: name.to_string(),
                rx,
                cancel: None,
                cancelled: false,
                permille: Arc::new(AtomicU32::new(permille)),
            }),
            ..Default::default()
        }
    }

    /// No speech-model download and no Ollama pull is left (a cancelled one
    /// counts until it has really ended).
    pub fn idle(&self) -> bool {
        self.cur.is_none() && self.pull.is_none()
    }

    pub fn active(&self) -> Option<&'static str> {
        self.cur.as_ref().map(|d| d.name)
    }

    pub fn start(&mut self, ctx: &egui::Context, name: &'static str) {
        if self.cur.is_some() {
            return;
        }
        let (tx, mut cancel_rx) = tokio::sync::oneshot::channel::<()>();
        let rx = spawn(ctx, async move {
            tokio::select! {
                r = model::download_quiet(name) => r.map(|_| ()).map_err(|e| e.to_string()),
                _ = &mut cancel_rx => Err(String::new()),
            }
        });
        self.cur = Some(Download {
            name,
            rx,
            cancel: Some(tx),
            cancelled: false,
        });
    }

    /// Stops the download; the partial file stays and a later one resumes it.
    pub fn cancel(&mut self) {
        if let Some(d) = &mut self.cur {
            d.cancelled = true;
            if let Some(c) = d.cancel.take() {
                let _ = c.send(());
            }
        }
    }

    /// Once per frame, whichever screen is showing.
    pub fn poll(&mut self, ctx: &egui::Context) {
        self.poll_pull(ctx);
        let Some(d) = &self.cur else { return };
        match d.rx.try_recv() {
            Ok(r) => {
                if r.is_err() && !d.cancelled {
                    self.failed_speech = Some(d.name);
                }
                self.cur = None;
            }
            Err(TryRecvError::Disconnected) => {
                if !d.cancelled {
                    self.failed_speech = Some(d.name);
                }
                self.cur = None;
            }
            Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(500)),
        }
    }

    /// Any download failure since the last call (both kinds are cleared).
    pub fn take_failed(&mut self) -> bool {
        let a = self.failed_speech.take().is_some();
        let b = self.failed_pull.take().is_some();
        a || b
    }

    /// The speech-model download that failed, if one did.
    pub fn take_failed_speech(&mut self) -> Option<&'static str> {
        self.failed_speech.take()
    }

    /// The Ollama pull that failed, if one did.
    pub fn take_failed_pull(&mut self) -> Option<String> {
        self.failed_pull.take()
    }

    /// The model being pulled and how far it is (0..=1).
    pub fn pulling(&self) -> Option<(&str, f32)> {
        self.pull.as_ref().map(|p| {
            let f = p.permille.load(Ordering::Relaxed) as f32 / 1000.0;
            (p.name.as_str(), f)
        })
    }

    /// Starts `ollama pull` through the HTTP API of the Ollama at `root`.
    /// Only ever called from a click; one pull at a time.
    pub fn start_pull(&mut self, ctx: &egui::Context, root: &str, name: &str) {
        // The address may have been edited since the probe.
        if self.pull.is_some() || !valid_ollama_url(root) {
            return;
        }
        let (tx, mut cancel_rx) = tokio::sync::oneshot::channel::<()>();
        let permille = Arc::new(AtomicU32::new(0));
        let (root, model, p) = (root.to_string(), name.to_string(), permille.clone());
        let rx = spawn(ctx, async move {
            tokio::select! {
                r = connect::ollama_pull(&root, &model, |f| {
                    p.store((f * 1000.0) as u32, Ordering::Relaxed);
                }) => r,
                _ = &mut cancel_rx => Err(ConnectError::Network),
            }
        });
        self.pull = Some(Pull {
            name: name.to_string(),
            rx,
            cancel: Some(tx),
            cancelled: false,
            permille,
        });
    }

    /// Stops the pull; Ollama keeps the layers it has, a later pull resumes.
    pub fn cancel_pull(&mut self) {
        if let Some(p) = &mut self.pull {
            p.cancelled = true;
            if let Some(c) = p.cancel.take() {
                let _ = c.send(());
            }
        }
    }

    fn poll_pull(&mut self, ctx: &egui::Context) {
        let Some(p) = &self.pull else { return };
        let ended = match p.rx.try_recv() {
            Ok(r) => Some(r.is_ok()),
            Err(TryRecvError::Disconnected) => Some(false),
            Err(TryRecvError::Empty) => None,
        };
        match ended {
            Some(ok) => {
                if ok {
                    self.pulled = Some(p.name.clone());
                } else if !p.cancelled {
                    self.failed_pull = Some(p.name.clone());
                }
                self.pull = None;
            }
            None => ctx.request_repaint_after(Duration::from_millis(300)),
        }
    }

    /// The name of a model whose pull just finished (once).
    pub fn take_pulled(&mut self) -> Option<String> {
        self.pulled.take()
    }
}

pub fn load_file_engines(config_path: &Path) -> Vec<EngineConfig> {
    std::fs::read_to_string(config_path)
        .ok()
        .and_then(|t| toml::from_str::<Config>(&t).ok())
        .map(|c| c.engines)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    #[test]
    fn downloads_are_idle_until_one_is_started() {
        let d = Downloads::default();
        assert!(d.idle());
        assert!(!Downloads::preset_pull("m", 100).idle());
    }

    use super::*;
    use crate::asr::model::CATALOG;

    fn gem(keys: &[&str]) -> EngineConfig {
        let mut e = gemini_engine("x").unwrap();
        e.api_keys = keys.iter().map(|k| (*k).to_string()).collect();
        e
    }

    fn names(engines: &[EngineConfig]) -> Vec<Vec<String>> {
        engines.iter().map(|e| e.models.clone()).collect()
    }

    #[test]
    fn key_mask_shows_at_most_the_last_four() {
        assert_eq!(mask_key("AIzaSyABCDEFGHIJ1234"), "••••••••1234");
        // Short keys show no characters at all.
        assert_eq!(mask_key("abcd"), "••••••••");
        assert_eq!(mask_key("  "), "••••••••");
        let shown = mask_key("AIzaSyABCDEFGHIJ1234");
        assert!(!shown.contains("AIza") && !shown.contains("GHIJ"));
    }

    #[test]
    fn which_file_is_in_effect() {
        assert_eq!(source_of(false, true, 3), Source::App);
        assert_eq!(source_of(false, true, 0), Source::App);
        assert_eq!(source_of(false, false, 2), Source::File);
        assert_eq!(source_of(false, false, 0), Source::None);
        // A broken app.toml wins over everything: nothing is in effect.
        assert_eq!(source_of(true, false, 2), Source::Broken);
        assert!(source_line(Source::App).contains("app.toml"));
        assert!(source_line(Source::File).contains("config.toml"));
    }

    #[test]
    fn engine_and_model_moves_stay_in_bounds() {
        let mut e = vec![gem(&["a"]), ollama_engine("m1").unwrap()];
        e[1].models.push("m2".into());
        assert!(!move_engine(&mut e, 0, true));
        assert!(!move_engine(&mut e, 1, false));
        assert!(move_engine(&mut e, 1, true));
        assert_eq!(e[0].models, vec!["m1", "m2"]);
        assert!(move_model(&mut e, 0, 0, false));
        assert_eq!(e[0].models, vec!["m2", "m1"]);
        assert!(!move_model(&mut e, 0, 1, false));
        assert!(!move_model(&mut e, 0, 0, true));
        assert!(!move_model(&mut e, 9, 0, true));
        assert_eq!(names(&e)[0], vec!["m2", "m1"]);
    }

    #[test]
    fn keys_are_added_once_and_removed_with_their_empty_engine() {
        let mut e = Vec::new();
        add_gemini_key(&mut e, " K1 ").unwrap();
        add_gemini_key(&mut e, "K1").unwrap();
        add_gemini_key(&mut e, "K2").unwrap();
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].api_keys, vec!["K1", "K2"]);
        assert!(add_gemini_key(&mut e, "  ").is_err());
        assert!(!remove_gemini_key(&mut e, 0, 5));
        assert!(remove_gemini_key(&mut e, 0, 0));
        assert_eq!(e[0].api_keys, vec!["K2"]);
        assert!(remove_gemini_key(&mut e, 0, 0));
        assert!(e.is_empty());
    }

    #[test]
    fn ollama_models_join_the_matching_connection() {
        let mut e = Vec::new();
        add_ollama_model(&mut e, "http://localhost:11434/", "a").unwrap();
        add_ollama_model(&mut e, "http://localhost:11434", "b").unwrap();
        add_ollama_model(&mut e, "http://localhost:11434", "b").unwrap();
        add_ollama_model(&mut e, "http://box:1", "c").unwrap();
        assert_eq!(names(&e), vec![vec!["a", "b"], vec!["c"]]);
        assert_eq!(e[0].base_url.as_deref(), Some("http://localhost:11434/v1"));
        assert!(remove_model(&mut e, 1, 0));
        assert_eq!(e.len(), 1);
        assert_eq!(
            ollama_root("http://localhost:11434/v1/"),
            "http://localhost:11434"
        );
        assert!(valid_ollama_url("http://localhost:11434"));
        assert!(!valid_ollama_url("localhost:11434"));
        assert!(!valid_ollama_url("http://"));
    }

    #[test]
    fn download_fraction_is_clamped() {
        assert_eq!(partial_fraction(0, 0), 0.0);
        assert_eq!(partial_fraction(50, 200), 0.25);
        assert_eq!(partial_fraction(300, 200), 1.0);
    }

    #[test]
    fn language_codes_are_two_or_three_letters() {
        assert!(valid_lang("en") && valid_lang(" tr ") && valid_lang("fil"));
        assert!(!valid_lang("") && !valid_lang("e") && !valid_lang("en-US") && !valid_lang("t1"));
    }

    #[test]
    fn measured_quality_is_labelled_and_unmeasured_is_none() {
        let q = quality_label(EngineKind::Gemini, "gemini-3.5-flash-lite", "en", "tr").unwrap();
        assert_eq!(q, "ölçüm 7,9");
        assert!(quality_label(EngineKind::Gemini, "gemini-3.8-flash", "en", "tr").is_none());
        assert!(quality_label(EngineKind::Gemini, "nope", "en", "tr").is_none());
    }

    #[test]
    fn speech_model_delete_removes_file_and_part_inside_chevren() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("chevren").join("models");
        std::fs::create_dir_all(&dir).unwrap();
        let info = &CATALOG[0];
        std::fs::write(model::model_path_in(&dir, info), b"x").unwrap();
        std::fs::write(part_path(&dir, info), b"yy").unwrap();
        assert_eq!(partial_bytes(&dir, info), 2);
        delete_speech_model(&dir, info).unwrap();
        assert!(!model::model_path_in(&dir, info).exists());
        assert_eq!(partial_bytes(&dir, info), 0);
        // Nothing to delete is fine.
        delete_speech_model(&dir, info).unwrap();
    }

    #[test]
    fn deletes_refuse_paths_outside_chevren_or_relative() {
        let tmp = tempfile::tempdir().unwrap();
        let other = tmp.path().join("other");
        std::fs::create_dir_all(&other).unwrap();
        let info = &CATALOG[0];
        std::fs::write(model::model_path_in(&other, info), b"x").unwrap();
        assert!(delete_speech_model(&other, info).is_err());
        assert!(model::model_path_in(&other, info).exists());
        assert!(delete_speech_model(Path::new("models"), info).is_err());
        let dotted = tmp.path().join("chevren").join("..").join("other");
        assert!(delete_speech_model(&dotted, info).is_err());
    }
    #[test]
    fn a_key_is_addable_unless_refused_or_untested() {
        assert!(key_addable(Some(&Ok(()))));
        assert!(key_addable(Some(&Err(ConnectError::Network))));
        assert!(!key_addable(Some(&Err(ConnectError::BadKey))));
        assert!(!key_addable(None));
    }

    #[test]
    fn direction_saves_only_when_it_changed_and_is_valid() {
        assert_eq!(direction_to_save("en", "tr", "en", "tr"), None);
        assert_eq!(direction_to_save(" EN ", "tr", "en", "tr"), None);
        assert_eq!(
            direction_to_save("tr", "en", "en", "tr"),
            Some(("tr".into(), "en".into()))
        );
        assert_eq!(direction_to_save("e", "en", "en", "tr"), None);
    }

    #[test]
    fn a_fresh_lock_means_downloading_and_a_missing_one_does_not() {
        let tmp = tempfile::tempdir().unwrap();
        let info = &CATALOG[0];
        assert!(!lock_is_live(tmp.path(), info));
        std::fs::write(
            format!("{}.lock", part_path(tmp.path(), info).display()),
            b"",
        )
        .unwrap();
        assert!(lock_is_live(tmp.path(), info));
    }

    #[test]
    fn delete_dialog_texts_name_the_target_and_warn_when_in_use() {
        assert!(text::set_key_del_title(&mask_key("AIzaSyABCDEFGHIJ1234")).contains("1234"));
        assert!(text::set_model_del_title("tiny").contains("tiny"));
        assert!(model_del_body(true).contains(text::tx().set_model_del_in_use));
        assert!(!model_del_body(false).contains(text::tx().set_model_del_in_use));
    }

    fn fake_pull(name: &str) -> (Downloads, std::sync::mpsc::Sender<Result<(), ConnectError>>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let d = Downloads {
            pull: Some(Pull {
                name: name.to_string(),
                rx,
                cancel: None,
                cancelled: false,
                permille: Arc::new(AtomicU32::new(250)),
            }),
            ..Default::default()
        };
        (d, tx)
    }

    #[test]
    fn a_pull_reports_progress_then_its_end() {
        let ctx = egui::Context::default();
        let (mut d, tx) = fake_pull("gemma4:e2b");
        assert_eq!(d.pulling(), Some(("gemma4:e2b", 0.25)));
        assert_eq!(
            Downloads::preset_pull("gemma4:e2b", 420).pulling(),
            Some(("gemma4:e2b", 0.42))
        );
        d.poll(&ctx);
        assert!(d.pulling().is_some());
        tx.send(Ok(())).unwrap();
        d.poll(&ctx);
        assert!(d.pulling().is_none());
        assert_eq!(d.take_pulled().as_deref(), Some("gemma4:e2b"));
        assert_eq!(d.take_pulled(), None);
        assert!(!d.take_failed());
    }

    #[test]
    fn a_failed_pull_flags_failure_but_a_cancelled_one_does_not() {
        let ctx = egui::Context::default();
        let (mut d, tx) = fake_pull("m");
        tx.send(Err(ConnectError::Network)).unwrap();
        d.poll(&ctx);
        assert_eq!(
            d.take_failed_speech(),
            None,
            "a pull is not a speech download"
        );
        assert_eq!(d.take_failed_pull().as_deref(), Some("m"));
        assert_eq!(d.take_failed_pull(), None, "taken once");
        assert_eq!(d.take_pulled(), None);

        let (mut d, tx) = fake_pull("m");
        d.cancel_pull();
        drop(tx);
        d.poll(&ctx);
        assert!(d.pulling().is_none());
        assert!(!d.take_failed());
    }

    #[test]
    fn a_failed_speech_download_names_itself_and_is_not_a_pull() {
        let ctx = egui::Context::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut d = Downloads {
            cur: Some(Download {
                name: "small-q5_1",
                rx,
                cancel: None,
                cancelled: false,
            }),
            ..Default::default()
        };
        tx.send(Err("boom".to_string())).unwrap();
        d.poll(&ctx);
        assert_eq!(d.take_failed_pull(), None);
        assert_eq!(d.take_failed_speech(), Some("small-q5_1"));
        assert_eq!(d.take_failed_speech(), None);
        assert!(d.idle());
    }
}
