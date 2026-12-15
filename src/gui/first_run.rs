//! First-run logic: when no usable translation engine exists, how the two
//! engines are built, and how one is saved to `app.toml`. The screen itself is
//! `screens::first_run`. Network calls run on their own threads (`spawn`); a
//! key is never logged.

use std::path::Path;
use std::sync::mpsc::{self, Receiver};

use eframe::egui;

use crate::app_settings::AppSettings;
use crate::config::{Config, EngineConfig, EngineKind};

const OLLAMA_OPENAI: &str = "http://localhost:11434/v1";
/// First model is fast, the second is the fallback (same as the sample config).
const GEMINI_MODELS: [&str; 2] = ["gemini-3.5-flash-lite", "gemini-3.6-flash"];

/// No engine the program could actually call: nothing configured, a Gemini
/// engine without a key, or an OpenAI-compatible one without address/model.
pub fn needs_first_run(cfg: &Config) -> bool {
    !cfg.engines.iter().any(engine_usable)
}

fn engine_usable(e: &EngineConfig) -> bool {
    match e.kind {
        EngineKind::Gemini => e.api_keys.iter().any(|k| !k.trim().is_empty()),
        EngineKind::OpenaiCompat => {
            e.base_url.as_deref().is_some_and(|u| !u.trim().is_empty())
                && e.models.iter().any(|m| !m.trim().is_empty())
        }
    }
}

fn engine_from(table: toml::Table) -> Result<EngineConfig, String> {
    toml::Value::Table(table)
        .try_into()
        .map_err(|e: toml::de::Error| e.to_string())
}

pub fn gemini_engine(key: &str) -> Result<EngineConfig, String> {
    let mut t = toml::Table::new();
    t.insert("kind".into(), "gemini".into());
    t.insert(
        "models".into(),
        toml::Value::Array(GEMINI_MODELS.iter().map(|m| (*m).into()).collect()),
    );
    t.insert(
        "api_keys".into(),
        toml::Value::Array(vec![key.trim().into()]),
    );
    engine_from(t)
}

pub fn ollama_engine(model: &str) -> Result<EngineConfig, String> {
    let mut t = toml::Table::new();
    t.insert("kind".into(), "openai_compat".into());
    t.insert("base_url".into(), OLLAMA_OPENAI.into());
    t.insert(
        "models".into(),
        toml::Value::Array(vec![model.trim().into()]),
    );
    engine_from(t)
}

/// Writes `engine` as the only engine in `app.toml`, keeping its other settings.
pub fn save_engine(path: &Path, engine: EngineConfig) -> std::io::Result<()> {
    // A broken app.toml is not overwritten silently.
    let mut s = AppSettings::load(path).map_err(std::io::Error::other)?;
    s.engines = Some(vec![engine]);
    s.save(path)
}

/// Runs a connection check on its own thread and returns the receiver.
pub(super) fn spawn<T: Send + 'static>(
    ctx: &egui::Context,
    f: impl std::future::Future<Output = T> + Send + 'static,
) -> Receiver<T> {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let out = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map(|rt| rt.block_on(f));
        if let Ok(v) = out {
            let _ = tx.send(v);
        }
        ctx.request_repaint();
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg_with(engines: Vec<EngineConfig>) -> Config {
        Config {
            engines,
            ..Config::default()
        }
    }

    #[test]
    fn first_run_when_no_usable_engine() {
        assert!(needs_first_run(&Config::default()));
        assert!(needs_first_run(&cfg_with(vec![
            gemini_engine("  ").unwrap()
        ])));
        let mut keyless = ollama_engine("m").unwrap();
        keyless.models.clear();
        assert!(needs_first_run(&cfg_with(vec![keyless])));
        let mut no_url = ollama_engine("m").unwrap();
        no_url.base_url = None;
        assert!(needs_first_run(&cfg_with(vec![no_url])));
    }

    #[test]
    fn a_usable_engine_skips_first_run() {
        assert!(!needs_first_run(&cfg_with(vec![
            gemini_engine("K").unwrap()
        ])));
        assert!(!needs_first_run(&cfg_with(vec![
            ollama_engine("gemma4:e4b").unwrap()
        ])));
        // One bad engine does not hide a good one behind it.
        assert!(!needs_first_run(&cfg_with(vec![
            gemini_engine("").unwrap(),
            ollama_engine("m").unwrap()
        ])));
    }

    #[test]
    fn engines_are_built_as_the_sample_config_shapes_them() {
        let g = gemini_engine(" KEY ").unwrap();
        assert_eq!(g.kind, EngineKind::Gemini);
        assert_eq!(g.api_keys, vec!["KEY".to_string()]);
        assert_eq!(g.models[0], "gemini-3.5-flash-lite");
        let o = ollama_engine("gemma4:e4b").unwrap();
        assert_eq!(o.kind, EngineKind::OpenaiCompat);
        assert_eq!(o.base_url.as_deref(), Some("http://localhost:11434/v1"));
        assert_eq!(o.models, vec!["gemma4:e4b".to_string()]);
    }

    #[test]
    fn saving_keeps_other_settings_and_stays_private() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("app.toml");
        AppSettings {
            reduce_motion: true,
            ..Default::default()
        }
        .save(&p)
        .unwrap();
        save_engine(&p, gemini_engine("SECRETKEY").unwrap()).unwrap();
        let back = AppSettings::load(&p).unwrap();
        assert!(back.reduce_motion);
        assert_eq!(
            back.engines.unwrap()[0].api_keys,
            vec!["SECRETKEY".to_string()]
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_saved_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("app.toml");
        save_engine(&p, gemini_engine("SECRETKEY").unwrap()).unwrap();
        let mode = std::fs::metadata(&p).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_broken_app_toml_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("app.toml");
        std::fs::write(&p, "engines = [[[").unwrap();
        assert!(save_engine(&p, gemini_engine("K").unwrap()).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "engines = [[[");
    }
}
