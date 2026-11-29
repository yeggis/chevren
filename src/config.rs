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

/// Text edge style (YouTube's "edge style").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    None,
    Outline,
    Shadow,
}

/// Vertical subtitle position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Position {
    Bottom,
    Top,
}

/// Subtitle appearance (mpv). Mirrors YouTube's caption settings.
/// Deserialised through `RawSubtitle`, which also accepts the Plan 1b keys
/// `style`, `back_color` and `margin_y`; new keys win when both are given.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawSubtitle")]
pub struct SubtitleStyle {
    pub font: String,
    /// Size in mpv's 720-px-high scaled space (about 4 % of the height).
    pub font_size: u32,
    /// `#RRGGBB`.
    pub text_color: String,
    pub text_opacity: f32,
    /// `#RRGGBB`.
    pub background_color: String,
    pub background_opacity: f32,
    pub edge: Edge,
    #[serde(rename = "box")]
    pub boxed: bool,
    pub position: Position,
    /// Distance from the video edge, in the same scaled space.
    pub margin: u32,
    /// Blur of the video behind the subtitles, 0 (off) to 20.
    pub blur: u32,
}

impl Default for SubtitleStyle {
    fn default() -> Self {
        SubtitleStyle {
            font: "sans-serif".into(),
            font_size: 30,
            text_color: "#FFFFFF".into(),
            text_opacity: 1.0,
            background_color: "#000000".into(),
            background_opacity: 0.75,
            edge: Edge::None,
            boxed: true,
            position: Position::Bottom,
            margin: 24,
            blur: 0,
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawSubtitle {
    font: Option<String>,
    font_size: Option<u32>,
    text_color: Option<String>,
    text_opacity: Option<f32>,
    background_color: Option<String>,
    background_opacity: Option<f32>,
    edge: Option<String>,
    #[serde(rename = "box")]
    boxed: Option<bool>,
    position: Option<String>,
    margin: Option<u32>,
    blur: Option<u32>,
    // Plan 1b keys, still read.
    style: Option<String>,
    back_color: Option<String>,
    margin_y: Option<u32>,
}

/// Parses `#RRGGBB` into its three bytes.
pub fn parse_rgb(s: &str) -> Option<[u8; 3]> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// `#RRGGBB` + opacity (0.0-1.0) → mpv `#AARRGGBB`.
pub fn mpv_color(rgb: &str, opacity: f32) -> String {
    let [r, g, b] = parse_rgb(rgb).unwrap_or([0, 0, 0]);
    let a = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{a:02X}{r:02X}{g:02X}{b:02X}")
}

fn check_color(key: &str, v: &str) -> Result<(), String> {
    if parse_rgb(v).is_some() {
        Ok(())
    } else {
        Err(messages::err_bad_color(key, v))
    }
}

fn check_opacity(key: &str, v: f32) -> Result<(), String> {
    if (0.0..=1.0).contains(&v) {
        Ok(())
    } else {
        Err(messages::err_bad_opacity(key, v))
    }
}

/// Plan 1b `back_color`: `#AARRGGBB` or `#RRGGBB` → (`#RRGGBB`, opacity).
fn split_legacy_back(v: &str) -> Result<(String, f32), String> {
    let bad = || messages::err_bad_color("back_color", v);
    let h = v.strip_prefix('#').ok_or_else(bad)?;
    if h.len() == 6 {
        parse_rgb(v).ok_or_else(bad)?;
        return Ok((v.to_uppercase(), 1.0));
    }
    if h.len() != 8 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad());
    }
    let a = u8::from_str_radix(&h[..2], 16).map_err(|_| bad())?;
    Ok((format!("#{}", h[2..].to_uppercase()), f32::from(a) / 255.0))
}

impl TryFrom<RawSubtitle> for SubtitleStyle {
    type Error = String;

    fn try_from(r: RawSubtitle) -> Result<Self, String> {
        let d = SubtitleStyle::default();
        let mut boxed = d.boxed;
        let mut legacy_edge = None;
        match r.style.as_deref() {
            None | Some("box") => {}
            Some("outline") => {
                boxed = false;
                legacy_edge = Some(Edge::Outline);
            }
            Some(other) => return Err(messages::err_bad_choice("style", other, "box, outline")),
        }
        let (mut background_color, mut background_opacity) =
            (d.background_color.clone(), d.background_opacity);
        if let Some(b) = r.back_color.as_deref() {
            (background_color, background_opacity) = split_legacy_back(b)?;
        }
        if let Some(c) = r.background_color {
            background_color = c;
        }
        if let Some(o) = r.background_opacity {
            background_opacity = o;
        }
        if let Some(b) = r.boxed {
            boxed = b;
        }
        let text_color = r.text_color.unwrap_or(d.text_color);
        let text_opacity = r.text_opacity.unwrap_or(d.text_opacity);
        check_color("text_color", &text_color)?;
        check_color("background_color", &background_color)?;
        check_opacity("text_opacity", text_opacity)?;
        check_opacity("background_opacity", background_opacity)?;
        let edge = match r.edge.as_deref() {
            Some("none") => Edge::None,
            Some("outline") => Edge::Outline,
            Some("shadow") => Edge::Shadow,
            Some(other) => {
                return Err(messages::err_bad_choice(
                    "edge",
                    other,
                    "none, outline, shadow",
                ));
            }
            // Without a box the text needs an edge to stay readable.
            None => legacy_edge.unwrap_or(if boxed { Edge::None } else { Edge::Outline }),
        };
        let position = match r.position.as_deref() {
            None | Some("bottom") => Position::Bottom,
            Some("top") => Position::Top,
            Some(other) => return Err(messages::err_bad_choice("position", other, "bottom, top")),
        };
        let blur = r.blur.unwrap_or(d.blur);
        if blur > 20 {
            return Err(messages::err_bad_blur(blur));
        }
        Ok(SubtitleStyle {
            font: r.font.unwrap_or(d.font),
            font_size: r.font_size.unwrap_or(d.font_size),
            text_color,
            text_opacity,
            background_color,
            background_opacity,
            edge,
            boxed,
            position,
            margin: r.margin.or(r.margin_y).unwrap_or(d.margin),
            blur,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

    fn parse_style(body: &str) -> Result<SubtitleStyle, ConfigError> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, format!("[subtitle]\n{body}")).unwrap();
        Config::load_or_init(&path).map(|c| c.subtitle)
    }

    #[test]
    fn subtitle_defaults() {
        let s = Config::default().subtitle;
        assert_eq!(s.font, "sans-serif");
        assert_eq!((s.font_size, s.margin, s.blur), (30, 24, 0));
        assert_eq!((s.text_color.as_str(), s.text_opacity), ("#FFFFFF", 1.0));
        assert_eq!(
            (s.background_color.as_str(), s.background_opacity),
            ("#000000", 0.75)
        );
        assert_eq!(
            (s.edge, s.boxed, s.position),
            (Edge::None, true, Position::Bottom)
        );
    }

    #[test]
    fn subtitle_section_parses_partially() {
        let s = parse_style("edge = \"shadow\"\nfont_size = 36\nposition = \"top\"\n").unwrap();
        assert_eq!(
            (s.edge, s.font_size, s.position),
            (Edge::Shadow, 36, Position::Top)
        );
        assert_eq!(s.margin, 24);
        assert!(s.boxed);
    }

    #[test]
    fn mpv_color_converts_rgb_and_opacity() {
        assert_eq!(mpv_color("#FFFFFF", 1.0), "#FFFFFFFF");
        assert_eq!(mpv_color("#000000", 0.75), "#BF000000");
        assert_eq!(mpv_color("#102030", 0.0), "#00102030");
        assert_eq!(mpv_color("#ff8000", 0.5), "#80FF8000");
    }

    #[test]
    fn legacy_keys_still_parse() {
        let s = parse_style(
            "style = \"box\"\nback_color = \"#C0101418\"\nmargin_y = 40\nfont_size = 44\n",
        )
        .unwrap();
        assert!(s.boxed);
        assert_eq!(s.background_color, "#101418");
        assert!((s.background_opacity - 192.0 / 255.0).abs() < 1e-6);
        assert_eq!((s.margin, s.font_size), (40, 44));
        let o = parse_style("style = \"outline\"\n").unwrap();
        assert!(!o.boxed);
        assert_eq!(o.edge, Edge::Outline);
    }

    #[test]
    fn new_keys_win_over_legacy() {
        let s = parse_style(
            "style = \"outline\"\nbox = true\nedge = \"shadow\"\nback_color = \"#C0101418\"\nbackground_color = \"#FF0000\"\nbackground_opacity = 0.5\nmargin_y = 40\nmargin = 10\n",
        )
        .unwrap();
        assert!(s.boxed);
        assert_eq!(s.edge, Edge::Shadow);
        assert_eq!(
            (s.background_color.as_str(), s.background_opacity),
            ("#FF0000", 0.5)
        );
        assert_eq!(s.margin, 10);
    }

    #[test]
    fn invalid_values_are_turkish_parse_errors() {
        for body in [
            "text_color = \"red\"",
            "background_color = \"#12345\"",
            "text_opacity = 1.5",
            "background_opacity = -0.1",
            "edge = \"glow\"",
            "position = \"middle\"",
            "blur = 21",
            "style = \"fancy\"",
            "back_color = \"nope\"",
        ] {
            match parse_style(body) {
                Err(ConfigError::Parse(m)) => {
                    assert!(
                        m.contains("geçersiz") || m.contains("olmalı"),
                        "{body}: {m}"
                    )
                }
                other => panic!("{body}: {other:?}"),
            }
        }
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
