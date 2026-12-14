//! First-run screen: shown when no usable translation engine exists. One
//! column: Cloud (Gemini key + "Dene"), On this computer (Ollama, probed at
//! `localhost:11434`), or "Şimdilik geç". Network calls run on their own
//! threads; the key is only masked in the field and never logged.

use std::path::Path;
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{self, RichText};

use super::connect::{self, ConnectError};
use super::text;
use super::theme::Tokens;
use crate::app_settings::AppSettings;
use crate::config::{Config, EngineConfig, EngineKind};

const GEMINI_BASE: &str = "https://generativelanguage.googleapis.com";
const OLLAMA_ROOT: &str = "http://localhost:11434";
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

enum KeyTest {
    Idle,
    Running(Receiver<Result<(), ConnectError>>),
    Done(Result<(), ConnectError>),
}

enum Ollama {
    Checking(Receiver<Result<Vec<String>, ConnectError>>),
    Found(Vec<String>),
    Missing,
}

#[derive(PartialEq, Clone, Copy)]
enum Way {
    Cloud,
    Local,
}

pub enum Outcome {
    Stay,
    /// Saved to `app.toml`; the caller reloads the config.
    Saved,
    Skipped,
}

pub struct FirstRun {
    way: Way,
    key: String,
    /// The key the last successful test used (an edited key must be tried again).
    tested_key: Option<String>,
    test: KeyTest,
    ollama: Ollama,
    model: usize,
    error: Option<&'static str>,
}

impl FirstRun {
    pub fn new(ctx: &egui::Context) -> Self {
        FirstRun {
            way: Way::Cloud,
            key: String::new(),
            tested_key: None,
            test: KeyTest::Idle,
            ollama: Ollama::Checking(spawn(ctx, connect::ollama_models(OLLAMA_ROOT))),
            model: 0,
            error: None,
        }
    }

    fn poll(&mut self) {
        if let KeyTest::Running(rx) = &self.test {
            // A worker that died without answering is a failed test, not a
            // button that says "trying" for ever.
            let r = match rx.try_recv() {
                Ok(r) => Some(r),
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(ConnectError::Network)),
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(r) = r {
                if r.is_ok() {
                    self.tested_key = Some(self.key.trim().to_string());
                }
                self.test = KeyTest::Done(r);
            }
        }
        if let Ollama::Checking(rx) = &self.ollama {
            match rx.try_recv() {
                Ok(Ok(models)) => {
                    self.ollama = Ollama::Found(models);
                    self.model = 0;
                }
                Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => self.ollama = Ollama::Missing,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
    }

    fn key_ok(&self) -> bool {
        let k = self.key.trim();
        !k.is_empty() && self.tested_key.as_deref() == Some(k)
    }

    pub fn show(&mut self, ui: &mut egui::Ui, t: &Tokens, settings_path: &Path) -> Outcome {
        self.poll();
        let ctx = ui.ctx().clone();
        let mut outcome = Outcome::Stay;
        ui.vertical_centered(|ui| {
            ui.set_max_width(560.0);
            ui.add_space(64.0);
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_max_width(560.0);
                ui.label(text::title(text::tx().first_title));
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.way, Way::Cloud, text::tx().first_cloud);
                    ui.selectable_value(&mut self.way, Way::Local, text::tx().first_local);
                });
                ui.add_space(8.0);
                egui::Frame::new()
                    .fill(t.surface)
                    .stroke(egui::Stroke::new(1.0_f32, t.line))
                    .corner_radius(12)
                    .inner_margin(16)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        match self.way {
                            Way::Cloud => self.cloud(ui, &ctx, t),
                            Way::Local => self.local(ui, &ctx, t),
                        }
                    });
                if let Some(e) = self.error {
                    ui.add_space(4.0);
                    ui.label(RichText::new(e).color(t.danger));
                }
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    let can_save = match self.way {
                        Way::Cloud => self.key_ok(),
                        Way::Local => matches!(&self.ollama, Ollama::Found(m) if !m.is_empty()),
                    };
                    let save = ui.add_enabled(
                        can_save,
                        egui::Button::new(
                            RichText::new(text::tx().first_save).color(if can_save {
                                t.bg
                            } else {
                                t.text3
                            }),
                        )
                        .fill(if can_save { t.text } else { t.surface }),
                    );
                    if save.clicked() {
                        match self.save(settings_path) {
                            Ok(()) => outcome = Outcome::Saved,
                            Err(e) => self.error = Some(e),
                        }
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new(text::tx().first_skip).color(t.text2))
                                .frame(false),
                        )
                        .clicked()
                    {
                        outcome = Outcome::Skipped;
                    }
                });
                ui.add_space(4.0);
                ui.label(RichText::new(text::tx().first_skip_note).color(t.text2));
            });
        });
        outcome
    }

    fn save(&mut self, settings_path: &Path) -> Result<(), &'static str> {
        let engine = match self.way {
            Way::Cloud => gemini_engine(&self.key),
            Way::Local => match &self.ollama {
                Ollama::Found(m) if self.model < m.len() => ollama_engine(&m[self.model]),
                _ => return Err(text::tx().first_save_failed),
            },
        }
        .map_err(|_| text::tx().first_save_failed)?;
        save_engine(settings_path, engine).map_err(|_| text::tx().first_save_failed)?;
        // The key leaves memory with the screen; nothing else keeps it.
        self.key.clear();
        Ok(())
    }

    fn cloud(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, t: &Tokens) {
        ui.label(text::section(text::tx().first_cloud));
        ui.label(RichText::new(text::tx().first_cloud_hint).color(t.text2));
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let running = matches!(self.test, KeyTest::Running(_));
            let w = (ui.available_width() - 96.0).max(120.0);
            let edit = ui.add_sized(
                [w, 32.0],
                egui::TextEdit::singleline(&mut self.key)
                    .password(true)
                    .hint_text(text::tx().first_key_hint)
                    .vertical_align(egui::Align::Center),
            );
            if edit.changed() {
                self.test = KeyTest::Idle;
                self.error = None;
            }
            let go = ui.add_enabled(
                !running && !self.key.trim().is_empty(),
                egui::Button::new(if running {
                    text::tx().first_trying
                } else {
                    text::tx().first_try
                }),
            );
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (go.clicked() || enter) && !running && !self.key.trim().is_empty() {
                let key = self.key.trim().to_string();
                self.test = KeyTest::Running(spawn(ctx, async move {
                    connect::test_gemini(&key, GEMINI_BASE).await
                }));
            }
        });
        match &self.test {
            KeyTest::Done(Ok(())) => {
                ui.label(RichText::new(text::tx().first_key_ok).color(t.text));
            }
            KeyTest::Done(Err(e)) => {
                ui.label(RichText::new(e.to_string()).color(t.danger));
            }
            _ => {}
        }
    }

    fn local(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, t: &Tokens) {
        ui.label(text::section(text::tx().first_local));
        let mut retry = false;
        match &self.ollama {
            Ollama::Checking(_) => {
                ui.label(RichText::new(text::tx().first_local_checking).color(t.text2));
            }
            Ollama::Missing => {
                ui.label(RichText::new(text::tx().first_local_none).color(t.text2));
                retry = ui.button(text::tx().first_retry).clicked();
            }
            Ollama::Found(models) if models.is_empty() => {
                ui.label(RichText::new(text::tx().first_local_empty).color(t.text2));
                retry = ui.button(text::tx().first_retry).clicked();
            }
            Ollama::Found(models) => {
                ui.label(RichText::new(text::tx().first_local_found).color(t.text2));
                for (i, m) in models.iter().enumerate() {
                    ui.radio_value(&mut self.model, i, m);
                }
            }
        }
        if retry {
            self.ollama = Ollama::Checking(spawn(ctx, connect::ollama_models(OLLAMA_ROOT)));
        }
    }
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
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&p).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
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
