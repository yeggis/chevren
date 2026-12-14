//! GUI-owned settings (`app.toml`, beside `config.toml`). The program never
//! writes `config.toml`; engines and keys edited in the GUI live here.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const APP_FILE: &str = "app.toml";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub engines: Option<Vec<crate::config::EngineConfig>>,
    pub external_player: bool,
    pub clipboard_watch: bool,
    pub theme: Theme,
    pub reduce_motion: bool,
    pub default_from: Option<String>,
    pub default_to: Option<String>,
    /// Browser session (or cookies file) yt-dlp and mpv use for YouTube.
    pub youtube: crate::source::auth::YoutubeAuth,
    /// The first-run question about the session was answered.
    pub youtube_asked: bool,
    /// Interface language; unknown values read as `System`.
    pub ui_lang: crate::i18n::UiLang,
    /// Window background opacity (1.0 = opaque). Read through
    /// [`AppSettings::window_alpha`], which clamps it.
    pub window_alpha: Option<f32>,
    /// Speech recognition model picked in Settings (a name from the Whisper
    /// catalog); overrides `[whisper] model` of `config.toml`.
    pub whisper_model: Option<String>,
}

/// Lowest window opacity the settings allow (text stays readable).
pub const MIN_WINDOW_ALPHA: f32 = 0.8;

impl AppSettings {
    /// Window opacity: 1.0 when unset or not a number, else `0.8..=1.0`.
    pub fn window_alpha(&self) -> f32 {
        match self.window_alpha {
            Some(a) if a.is_finite() => a.clamp(MIN_WINDOW_ALPHA, 1.0),
            _ => 1.0,
        }
    }

    /// `app.toml` in the same folder as `config_path`.
    pub fn path_beside(config_path: &Path) -> PathBuf {
        config_path.with_file_name(APP_FILE)
    }

    /// A missing file is the defaults; an unreadable or invalid one is an
    /// error (never silently ignored). The message carries no file content.
    pub fn load(path: &Path) -> Result<AppSettings, String> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(AppSettings::default());
            }
            Err(e) => return Err(e.kind().to_string()),
        };
        toml::from_str(&text).map_err(|e| match e.span() {
            Some(span) => {
                let start = span.start.min(text.len());
                let line = text.as_bytes()[..start]
                    .iter()
                    .filter(|b| **b == b'\n')
                    .count()
                    + 1;
                crate::messages::settings_line(line)
            }
            None => crate::messages::settings_invalid().to_string(),
        })
    }

    /// Owner-only (0600) atomic write: temp file beside `path`, then rename.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(format!(".{}.{n}.tmp", std::process::id()));
        let tmp = PathBuf::from(tmp);
        let _ = std::fs::remove_file(&tmp); // a stale file would keep its old mode
        crate::private_file::write_private(&tmp, &text)
            .and_then(|()| std::fs::rename(&tmp, path))
            .inspect_err(|_| {
                let _ = std::fs::remove_file(&tmp);
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::UiLang;

    #[test]
    fn unknown_ui_lang_reads_as_system() {
        let s: AppSettings = toml::from_str("ui_lang = \"de\"").unwrap();
        assert_eq!(s.ui_lang, UiLang::System);
        let s: AppSettings = toml::from_str("ui_lang = \"en\"").unwrap();
        assert_eq!(s.ui_lang, UiLang::En);
        assert_eq!(
            toml::from_str::<AppSettings>("").unwrap().ui_lang,
            UiLang::System
        );
    }

    #[test]
    fn window_alpha_is_clamped() {
        let s: AppSettings = toml::from_str("window_alpha = 0.3").unwrap();
        assert_eq!(s.window_alpha(), 0.8);
        let s: AppSettings = toml::from_str("window_alpha = 7.0").unwrap();
        assert_eq!(s.window_alpha(), 1.0);
        let s: AppSettings = toml::from_str("window_alpha = nan").unwrap();
        assert_eq!(s.window_alpha(), 1.0);
        assert_eq!(AppSettings::default().window_alpha(), 1.0);
        let s = AppSettings {
            window_alpha: Some(0.9),
            ..Default::default()
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.toml");
        s.save(&path).unwrap();
        assert_eq!(AppSettings::load(&path).unwrap().window_alpha(), 0.9);
    }

    #[test]
    fn ui_lang_survives_a_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.toml");
        let s = AppSettings {
            ui_lang: UiLang::Tr,
            ..Default::default()
        };
        s.save(&path).unwrap();
        assert_eq!(AppSettings::load(&path).unwrap().ui_lang, UiLang::Tr);
    }
    use crate::config::{Config, ConfigError, EngineConfig};

    const ENGINE_CFG: &str = "[[engines]]\nkind = \"openai_compat\"\nmodels = [\"a\"]\nbase_url = \"http://localhost:11434/v1\"\n";

    fn engine(model: &str) -> EngineConfig {
        let cfg: Config = toml::from_str(&format!(
            "[[engines]]\nkind = \"openai_compat\"\nmodels = [\"{model}\"]\nbase_url = \"http://localhost:1/v1\"\n"
        ))
        .unwrap();
        cfg.engines[0].clone()
    }

    #[test]
    fn app_toml_engines_override_config() {
        let dir = tempfile::tempdir().unwrap();
        let cfgp = dir.path().join("config.toml");
        std::fs::write(&cfgp, ENGINE_CFG).unwrap();
        let s = AppSettings {
            engines: Some(vec![engine("zzz")]),
            ..Default::default()
        };
        s.save(&AppSettings::path_beside(&cfgp)).unwrap();
        let cfg = Config::load_or_init(&cfgp).unwrap();
        assert_eq!(cfg.engines.len(), 1);
        assert_eq!(cfg.engines[0].models, vec!["zzz".to_string()]);
    }

    #[test]
    fn app_toml_whisper_model_overrides_only_known_names() {
        let dir = tempfile::tempdir().unwrap();
        let cfgp = dir.path().join("config.toml");
        std::fs::write(&cfgp, ENGINE_CFG).unwrap();
        let save = |m: &str| {
            AppSettings {
                whisper_model: Some(m.to_string()),
                ..Default::default()
            }
            .save(&AppSettings::path_beside(&cfgp))
            .unwrap();
        };
        save("medium");
        assert_eq!(Config::load_or_init(&cfgp).unwrap().whisper.model, "medium");
        save("no-such-model");
        assert_eq!(
            Config::load_or_init(&cfgp).unwrap().whisper.model,
            crate::asr::model::DEFAULT_MODEL
        );
    }

    #[test]
    fn app_toml_youtube_reaches_config() {
        let dir = tempfile::tempdir().unwrap();
        let cfgp = dir.path().join("config.toml");
        std::fs::write(&cfgp, ENGINE_CFG).unwrap();
        let yt = crate::source::auth::YoutubeAuth::Browser {
            browser: "firefox".into(),
            profile: Some("/h/.config/zen/a.Default".into()),
            label: "Zen".into(),
        };
        let s = AppSettings {
            youtube: yt.clone(),
            youtube_asked: true,
            ..Default::default()
        };
        s.save(&AppSettings::path_beside(&cfgp)).unwrap();
        assert_eq!(
            AppSettings::load(&AppSettings::path_beside(&cfgp)).unwrap(),
            s
        );
        assert_eq!(Config::load_or_init(&cfgp).unwrap().youtube, yt);
        // A hand-written section parses too.
        std::fs::write(
            AppSettings::path_beside(&cfgp),
            "[youtube]\nkind = \"browser\"\nbrowser = \"firefox\"\nprofile = \"/p\"\nlabel = \"Zen\"\n",
        )
        .unwrap();
        assert!(matches!(
            Config::load_or_init(&cfgp).unwrap().youtube,
            crate::source::auth::YoutubeAuth::Browser { .. }
        ));
    }

    #[test]
    fn missing_youtube_is_off() {
        let dir = tempfile::tempdir().unwrap();
        let cfgp = dir.path().join("config.toml");
        std::fs::write(&cfgp, ENGINE_CFG).unwrap();
        assert_eq!(
            Config::load_or_init(&cfgp).unwrap().youtube,
            crate::source::auth::YoutubeAuth::Off
        );
        let none = AppSettings::default();
        none.save(&AppSettings::path_beside(&cfgp)).unwrap();
        assert_eq!(
            AppSettings::load(&AppSettings::path_beside(&cfgp)).unwrap(),
            none
        );
    }

    #[test]
    fn bad_youtube_in_app_toml_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let cfgp = dir.path().join("config.toml");
        std::fs::write(&cfgp, ENGINE_CFG).unwrap();
        std::fs::write(
            AppSettings::path_beside(&cfgp),
            "[youtube]\nkind = \"cookies_file\"\npath = \"rel.txt\"\n",
        )
        .unwrap();
        assert!(matches!(
            Config::load_or_init(&cfgp),
            Err(ConfigError::AppFile(_))
        ));
    }

    #[test]
    fn app_toml_applies_when_config_missing() {
        let dir = tempfile::tempdir().unwrap();
        let cfgp = dir.path().join("config.toml");
        AppSettings {
            engines: Some(vec![engine("zzz")]),
            ..Default::default()
        }
        .save(&AppSettings::path_beside(&cfgp))
        .unwrap();
        let cfg = Config::load_or_init(&cfgp).unwrap();
        assert_eq!(cfg.engines[0].models, vec!["zzz".to_string()]);
        let dir = tempfile::tempdir().unwrap();
        let cfgp = dir.path().join("config.toml");
        std::fs::write(dir.path().join(APP_FILE), "engines = [[[").unwrap();
        assert!(matches!(
            Config::load_or_init(&cfgp),
            Err(ConfigError::AppFile(_))
        ));
    }

    #[test]
    fn missing_app_toml_keeps_config_engines() {
        let dir = tempfile::tempdir().unwrap();
        let cfgp = dir.path().join("config.toml");
        std::fs::write(&cfgp, ENGINE_CFG).unwrap();
        let cfg = Config::load_or_init(&cfgp).unwrap();
        assert_eq!(cfg.engines[0].models, vec!["a".to_string()]);
    }

    #[test]
    fn broken_app_toml_is_reported_not_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let cfgp = dir.path().join("config.toml");
        std::fs::write(&cfgp, ENGINE_CFG).unwrap();
        std::fs::write(dir.path().join(APP_FILE), "engines = [[[\nSECRET").unwrap();
        let err = Config::load_or_init(&cfgp).unwrap_err();
        assert!(matches!(err, ConfigError::AppFile(_)));
        assert!(!err.to_string().contains("SECRET"));
    }

    #[test]
    fn config_toml_untouched_after_app_save() {
        let dir = tempfile::tempdir().unwrap();
        let cfgp = dir.path().join("config.toml");
        std::fs::write(&cfgp, ENGINE_CFG).unwrap();
        let before = std::fs::read(&cfgp).unwrap();
        AppSettings {
            theme: Theme::Dark,
            engines: Some(vec![engine("q")]),
            ..Default::default()
        }
        .save(&AppSettings::path_beside(&cfgp))
        .unwrap();
        assert_eq!(std::fs::read(&cfgp).unwrap(), before);
        let back = AppSettings::load(&AppSettings::path_beside(&cfgp)).unwrap();
        assert_eq!(back.theme, Theme::Dark);
    }

    #[cfg(unix)]
    mod unix {
        use super::*;
        use std::os::unix::fs::PermissionsExt;

        #[test]
        fn app_toml_written_private() {
            let dir = tempfile::tempdir().unwrap();
            let p = dir.path().join(APP_FILE);
            // An existing world-readable file is replaced by a 0600 one.
            std::fs::write(&p, "").unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
            AppSettings::default().save(&p).unwrap();
            let mode = std::fs::metadata(&p).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }
}
