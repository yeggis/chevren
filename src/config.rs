//! TOML configuration: languages, batching and the translation engine list.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::messages;
use crate::subtitle::layout::LayoutRules;

/// Error text without the offending source line: `toml`'s own Display echoes
/// it, and that line may hold an API key.
fn describe_toml_error(e: &toml::de::Error, text: &str) -> String {
    match e.span() {
        Some(span) => {
            let start = span.start.min(text.len());
            let line = text.as_bytes()[..start]
                .iter()
                .filter(|b| **b == b'\n')
                .count()
                + 1;
            format!("line {line}: {}", e.message())
        }
        None => e.message().to_string(),
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("config io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("config parse error: {0}")]
    Parse(String),
    #[error("no translation engine configured")]
    NoEngine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineKind {
    #[serde(rename = "gemini")]
    Gemini,
    #[serde(rename = "openai_compat")]
    OpenaiCompat,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineConfig {
    pub kind: EngineKind,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub api_keys: Vec<String>,
    /// Gemini `thinkingLevel` (e.g. "low"); omitted from requests when unset.
    #[serde(default)]
    pub thinking: Option<String>,
    /// Per-request timeout in seconds (default 20).
    #[serde(default)]
    pub timeout_secs: Option<u64>,
}

impl std::fmt::Debug for EngineConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineConfig")
            .field("kind", &self.kind)
            .field("base_url", &self.base_url)
            .field("models", &self.models)
            .field("thinking", &self.thinking)
            .field("timeout_secs", &self.timeout_secs)
            .field(
                "api_keys",
                &format_args!("[REDACTED; {}]", self.api_keys.len()),
            )
            .finish()
    }
}

/// How subtitles are drawn by the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SubtitleMode {
    /// Translucent background box behind the text.
    Box,
    /// Plain outlined text.
    Outline,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubtitleStyle {
    pub style: SubtitleMode,
    /// mpv `#AARRGGBB` background colour (used by `box`).
    pub back_color: String,
    pub font_size: u32,
    pub margin_y: u32,
}

impl Default for SubtitleStyle {
    fn default() -> Self {
        SubtitleStyle {
            style: SubtitleMode::Box,
            back_color: "#C0101418".into(),
            font_size: 44,
            margin_y: 40,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub source_lang: String,
    pub target_lang: String,
    pub batch_lines: usize,
    pub first_batch_lines: usize,
    pub context_lines: usize,
    /// Most caption lines grouped into one translated sentence.
    pub max_group_lines: usize,
    pub protected_names: Vec<String>,
    pub subtitle: SubtitleStyle,
    /// Subtitle layout limits (lines, line length, durations).
    pub layout: LayoutRules,
    pub engines: Vec<EngineConfig>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            source_lang: "en".into(),
            target_lang: "tr".into(),
            batch_lines: 30,
            first_batch_lines: 8,
            context_lines: 5,
            max_group_lines: 4,
            protected_names: Vec::new(),
            subtitle: SubtitleStyle::default(),
            layout: LayoutRules::default(),
            engines: Vec::new(),
        }
    }
}

impl Config {
    pub fn default_path() -> PathBuf {
        match directories::ProjectDirs::from("", "", "chevren") {
            Some(dirs) => dirs.config_dir().join("config.toml"),
            None => PathBuf::from("config.toml"),
        }
    }

    /// Loads the config, writing a commented default file if none exists.
    pub fn load_or_init(path: &Path) -> Result<Config, ConfigError> {
        if !path.exists() {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            write_private(path, messages::DEFAULT_CONFIG)?;
            return Ok(Config::default());
        }
        let text = std::fs::read_to_string(path)?;
        toml::from_str(&text).map_err(|e| ConfigError::Parse(describe_toml_error(&e, &text)))
    }

    pub fn with_langs(mut self, from: Option<String>, to: Option<String>) -> Config {
        if let Some(f) = from {
            self.source_lang = f;
        }
        if let Some(t) = to {
            self.target_lang = t;
        }
        self
    }

    pub fn require_engine(&self) -> Result<(), ConfigError> {
        if self.engines.is_empty() {
            Err(ConfigError::NoEngine)
        } else {
            Ok(())
        }
    }
}

/// Writes a new file readable only by the owner on Unix (it may hold API keys).
fn write_private(path: &Path, contents: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)?.write_all(contents.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_or_init_creates_commented_default_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("config.toml");
        let cfg = Config::load_or_init(&path).unwrap();
        assert_eq!(cfg, Config::default());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# [[engines]]"));
        // The written file must itself parse back to defaults.
        assert_eq!(Config::load_or_init(&path).unwrap(), Config::default());
    }

    #[test]
    fn partial_toml_falls_back_to_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "target_lang = \"en\"\n").unwrap();
        let cfg = Config::load_or_init(&path).unwrap();
        assert_eq!(cfg.target_lang, "en");
        assert_eq!(cfg.source_lang, "en");
        assert_eq!(cfg.batch_lines, 30);
        assert_eq!(cfg.max_group_lines, 4);
    }

    #[test]
    fn subtitle_defaults() {
        let s = Config::default().subtitle;
        assert_eq!(s.style, SubtitleMode::Box);
        assert_eq!(s.back_color, "#C0101418");
        assert_eq!((s.font_size, s.margin_y), (44, 40));
    }

    #[test]
    fn subtitle_section_parses_partially() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[subtitle]\nstyle = \"outline\"\nfont_size = 30\n").unwrap();
        let s = Config::load_or_init(&path).unwrap().subtitle;
        assert_eq!(s.style, SubtitleMode::Outline);
        assert_eq!(s.font_size, 30);
        assert_eq!(s.margin_y, 40);
        assert_eq!(s.back_color, "#C0101418");
    }

    #[test]
    fn engines_parse_both_kinds() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            r#"
[[engines]]
kind = "gemini"
models = ["m1", "m2"]
api_keys = ["k1", "k2"]

[[engines]]
kind = "openai_compat"
base_url = "http://localhost:11434/v1"
models = ["llama"]
"#,
        )
        .unwrap();
        let cfg = Config::load_or_init(&path).unwrap();
        assert_eq!(cfg.engines.len(), 2);
        assert_eq!(cfg.engines[0].kind, EngineKind::Gemini);
        assert_eq!(cfg.engines[0].models.len(), 2);
        assert_eq!(cfg.engines[0].api_keys.len(), 2);
        assert_eq!(cfg.engines[1].kind, EngineKind::OpenaiCompat);
        assert_eq!(
            cfg.engines[1].base_url.as_deref(),
            Some("http://localhost:11434/v1")
        );
    }

    #[test]
    fn engine_thinking_and_timeout_parse_and_default_to_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            r#"
[[engines]]
kind = "gemini"
models = ["m1"]
thinking = "low"
timeout_secs = 12

[[engines]]
kind = "gemini"
models = ["m2"]
"#,
        )
        .unwrap();
        let cfg = Config::load_or_init(&path).unwrap();
        assert_eq!(cfg.engines[0].thinking.as_deref(), Some("low"));
        assert_eq!(cfg.engines[0].timeout_secs, Some(12));
        assert_eq!(cfg.engines[1].thinking, None);
        assert_eq!(cfg.engines[1].timeout_secs, None);
    }

    #[test]
    fn with_langs_overrides_only_given() {
        let c = Config::default().with_langs(Some("tr".into()), Some("en".into()));
        assert_eq!(
            (c.source_lang.as_str(), c.target_lang.as_str()),
            ("tr", "en")
        );
        let c = Config::default().with_langs(None, Some("de".into()));
        assert_eq!(
            (c.source_lang.as_str(), c.target_lang.as_str()),
            ("en", "de")
        );
    }

    #[test]
    fn require_engine_errors_when_empty() {
        assert!(matches!(
            Config::default().require_engine(),
            Err(ConfigError::NoEngine)
        ));
    }

    #[test]
    fn invalid_toml_is_parse_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "batch_lines = [").unwrap();
        assert!(matches!(
            Config::load_or_init(&path),
            Err(ConfigError::Parse(_))
        ));
    }

    #[test]
    fn parse_error_does_not_echo_source_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "batch_lines = 5\napi_keys = [\"SECRETKEY\n").unwrap();
        let err = Config::load_or_init(&path).unwrap_err().to_string();
        assert!(!err.contains("SECRETKEY"), "{err}");
        assert!(err.contains("line 2"), "{err}");
    }

    #[test]
    fn debug_output_redacts_api_keys() {
        let e = EngineConfig {
            kind: EngineKind::Gemini,
            base_url: None,
            models: vec!["m".into()],
            api_keys: vec!["SECRET_KEY_ONE".into(), "SECRET_KEY_TWO".into()],
            thinking: Some("low".into()),
            timeout_secs: Some(7),
        };
        let out = format!("{e:?}");
        assert!(!out.contains("SECRET_KEY"));
        assert!(out.contains("REDACTED; 2"));
        assert!(out.contains("thinking") && out.contains("timeout_secs"));
        let cfg = Config {
            engines: vec![e],
            ..Config::default()
        };
        assert!(!format!("{cfg:?}").contains("SECRET_KEY"));
    }

    #[test]
    fn layout_defaults_and_overrides() {
        let d = Config::default().layout;
        assert_eq!((d.max_lines, d.max_chars_per_line, d.max_cps), (2, 42, 17));
        assert_eq!(
            (d.min_duration_ms, d.max_duration_ms, d.chain_gap_ms),
            (1000, 7000, 500)
        );
        let cfg: Config = toml::from_str("[layout]\nmax_chars_per_line = 35\n").unwrap();
        assert_eq!(cfg.layout.max_chars_per_line, 35);
        assert_eq!(cfg.layout.max_lines, 2);
    }

    #[cfg(unix)]
    #[test]
    fn created_config_file_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        Config::load_or_init(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
