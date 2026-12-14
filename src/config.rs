//! TOML configuration: languages, batching and the translation engine list.

use std::collections::BTreeMap;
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
    #[error("{}", messages::err_app_file(.0))]
    AppFile(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineKind {
    #[serde(rename = "gemini")]
    Gemini,
    #[serde(rename = "openai_compat")]
    OpenaiCompat,
}

/// How an engine is batched and timed: a local model is slow per line but
/// has no quota (small batches, long timeout); a cloud service has a quota
/// (few big requests, short timeout).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    Local,
    Cloud,
}

/// Cloud default for the first request (lines); the global
/// `first_batch_lines` replaces it when set.
pub const CLOUD_FIRST_BATCH_LINES: usize = 8;
/// Cloud default batch size (lines); the global `batch_lines` replaces it.
pub const CLOUD_BATCH_LINES: usize = 120;
pub const CLOUD_TIMEOUT_SECS: u64 = 40;
pub const LOCAL_FIRST_BATCH_LINES: usize = 4;
pub const LOCAL_BATCH_LINES: usize = 20;
pub const LOCAL_TIMEOUT_SECS: u64 = 180;

impl Profile {
    pub fn as_str(self) -> &'static str {
        match self {
            Profile::Local => "local",
            Profile::Cloud => "cloud",
        }
    }

    /// Default request timeout of the profile.
    pub fn timeout_secs(self) -> u64 {
        match self {
            Profile::Local => LOCAL_TIMEOUT_SECS,
            Profile::Cloud => CLOUD_TIMEOUT_SECS,
        }
    }
}

/// Host part of a URL (`scheme://user@host:port/path`), lowercased, without
/// brackets around an IPv6 address.
fn url_host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    let auth = auth.rsplit_once('@').map_or(auth, |(_, h)| h);
    let host = match auth.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => auth.split(':').next().unwrap_or(""),
    };
    host.to_ascii_lowercase()
}

/// A machine of the user's own: loopback, private LAN, link-local, or a
/// `localhost` / `.local` / `.lan` name (an Ollama on the LAN is the common case).
fn is_local_host(host: &str) -> bool {
    use std::net::{IpAddr, Ipv4Addr};
    let host = host.split('%').next().unwrap_or("").trim_end_matches('.');
    let v4_local =
        |a: Ipv4Addr| a.is_loopback() || a.is_unspecified() || a.is_private() || a.is_link_local();
    if let Ok(ip) = host.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(a) => v4_local(a),
            IpAddr::V6(a) => {
                let seg = a.segments()[0];
                a.is_loopback()
                    || a.is_unspecified()
                    || a.to_ipv4_mapped().is_some_and(v4_local)
                    // fc00::/7 unique local, fe80::/10 link-local
                    || seg & 0xfe00 == 0xfc00
                    || seg & 0xffc0 == 0xfe80
            }
        };
    }
    host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".lan")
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
    /// Per-request timeout in seconds (default: 40 cloud, 180 local).
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    /// `"local"` or `"cloud"`; detected from `base_url` when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<Profile>,
    /// Lines per request for this engine (default: profile, see
    /// [`EngineConfig::batch_lines_limit`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_lines: Option<usize>,
    /// Lines in the first request for this engine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_batch_lines: Option<usize>,
    /// Requests per minute allowed per model (`0` = unlimited). Gemini
    /// models in the built-in free-tier table get defaults.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub rpm: BTreeMap<String, u32>,
    /// Requests per day allowed per model (`0` = unlimited).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub rpd: BTreeMap<String, u32>,
}

impl std::fmt::Debug for EngineConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineConfig")
            .field("kind", &self.kind)
            .field("base_url", &self.base_url)
            .field("models", &self.models)
            .field("thinking", &self.thinking)
            .field("timeout_secs", &self.timeout_secs)
            .field("profile", &self.profile)
            .field("batch_lines", &self.batch_lines)
            .field("first_batch_lines", &self.first_batch_lines)
            .field("rpm", &self.rpm)
            .field("rpd", &self.rpd)
            .field(
                "api_keys",
                &format_args!("[REDACTED; {}]", self.api_keys.len()),
            )
            .finish()
    }
}

impl EngineConfig {
    /// The explicit `profile`, else `Local` for an `openai_compat` engine
    /// whose `base_url` host is localhost / 127.0.0.1 / ::1, else `Cloud`.
    pub fn profile(&self) -> Profile {
        if let Some(p) = self.profile {
            return p;
        }
        let local = self.kind == EngineKind::OpenaiCompat
            && self
                .base_url
                .as_deref()
                .is_some_and(|u| is_local_host(&url_host(u)));
        if local {
            Profile::Local
        } else {
            Profile::Cloud
        }
    }

    /// Request timeout: engine field, else the profile default.
    pub fn timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.timeout_secs.unwrap_or(self.profile().timeout_secs()))
    }

    /// Lines per request this engine accepts: the engine's own field, else
    /// the local profile default (20). `None` for a cloud engine without the
    /// field: the global `batch_lines` (default 120) applies, which is the
    /// cloud default. The global value never applies to a local engine
    /// (it was written for quota-bound cloud services), so a config that
    /// only sets the global value keeps working for cloud and local stays fast.
    pub fn batch_lines_limit(&self) -> Option<usize> {
        self.batch_lines
            .or((self.profile() == Profile::Local).then_some(LOCAL_BATCH_LINES))
            .map(|n| n.max(1))
    }

    /// Like [`batch_lines_limit`](Self::batch_lines_limit), for the first request.
    pub fn first_batch_lines_limit(&self) -> Option<usize> {
        self.first_batch_lines
            .or((self.profile() == Profile::Local).then_some(LOCAL_FIRST_BATCH_LINES))
            .map(|n| n.max(1))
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
/// Ready-made look (`[subtitle] preset`). Explicit keys override it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Preset {
    /// Flat translucent box drawn by mpv itself (default).
    Flat,
    /// Experimental: the shader box can trail the text by one frame.
    Glass,
    Apple,
    Netflix,
    Classic,
}

/// How the subtitle background is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BoxKind {
    /// No box.
    None,
    /// mpv's own square `background-box`.
    Native,
    /// Rounded box with backdrop blur, drawn by chevren's GLSL shader.
    Glass,
}

/// Subtitle appearance (mpv). Mirrors YouTube's caption settings.
/// Deserialised through `RawSubtitle`: a preset (default `flat`) supplies
/// every value and the explicit keys override it. The Plan 1b keys `style`,
/// `back_color` and `margin_y` are still read; new keys win.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawSubtitle")]
pub struct SubtitleStyle {
    pub preset: Preset,
    /// Font family as mpv/fontconfig know it (e.g. "Inter SemiBold").
    pub font: String,
    pub bold: bool,
    /// Size in mpv's 720-px-high scaled space.
    pub font_size: f32,
    /// `#RRGGBB`.
    pub text_color: String,
    pub text_opacity: f32,
    /// Box colour (the tint of the glass), `#RRGGBB`.
    pub background_color: String,
    pub background_opacity: f32,
    pub box_kind: BoxKind,
    /// Corner radius in em (multiples of the font size).
    pub corner_radius: f32,
    /// Horizontal / vertical inner padding in em.
    pub padding_x: f32,
    pub padding_y: f32,
    /// Opacity of the white 1 px border of the glass box.
    pub border_opacity: f32,
    pub edge: Edge,
    /// Opacity of the black drop shadow when `edge` is `shadow`.
    pub shadow_opacity: f32,
    pub position: Position,
    /// Distance from the video edge, in the 720-px scaled space.
    pub margin: u32,
    /// Height in real px of the player's control bar at the bottom of the
    /// window (uosc / mpv OSC); the subtitle keeps clear of it.
    pub controls_px: u32,
    /// Backdrop blur radius in px of the 720-px scaled space, 0 (off) to 40.
    pub blur: u32,
}

impl Preset {
    /// Every value of the preset.
    pub fn base(self) -> SubtitleStyle {
        let common = SubtitleStyle {
            preset: self,
            font: "sans-serif".into(),
            bold: false,
            font_size: 30.0,
            text_color: "#FFFFFF".into(),
            text_opacity: 1.0,
            background_color: "#000000".into(),
            background_opacity: 0.75,
            box_kind: BoxKind::Native,
            corner_radius: 0.0,
            padding_x: 0.0,
            padding_y: 0.0,
            border_opacity: 0.0,
            edge: Edge::None,
            shadow_opacity: 0.8,
            position: Position::Bottom,
            margin: 24,
            controls_px: DEFAULT_CONTROLS_PX,
            blur: 0,
        };
        match self {
            Preset::Classic => common,
            Preset::Flat => SubtitleStyle {
                font: "Inter SemiBold".into(),
                font_size: percent_to_scaled(4.2),
                background_opacity: 0.62,
                box_kind: BoxKind::Native,
                // mpv uses the outline size as the box padding: 0.3 em all round.
                padding_x: 0.3,
                padding_y: 0.3,
                edge: Edge::None,
                ..common
            },
            Preset::Glass => SubtitleStyle {
                font: "Inter SemiBold".into(),
                font_size: percent_to_scaled(4.2),
                background_opacity: 0.45,
                box_kind: BoxKind::Glass,
                corner_radius: 0.5,
                padding_x: 0.7,
                padding_y: 0.3,
                border_opacity: 0.15,
                edge: Edge::Shadow,
                shadow_opacity: 0.35,
                blur: 24,
                ..common
            },
            Preset::Apple => SubtitleStyle {
                font: "Inter Medium".into(),
                font_size: percent_to_scaled(4.4),
                background_opacity: 0.70,
                box_kind: BoxKind::Glass,
                corner_radius: 0.3,
                padding_x: 0.45,
                padding_y: 0.2,
                ..common
            },
            Preset::Netflix => SubtitleStyle {
                bold: true,
                font_size: percent_to_scaled(4.6),
                box_kind: BoxKind::None,
                edge: Edge::Shadow,
                shadow_opacity: 0.8,
                ..common
            },
        }
    }
}

/// Default height of the player's control bar in real px (uosc: about 95).
pub const DEFAULT_CONTROLS_PX: u32 = 100;
/// Upper bound accepted for `controls_px`.
pub const CONTROLS_PX_MAX: u32 = 400;

/// `%` of the video height → mpv's 720-px scaled space.
fn percent_to_scaled(pct: f32) -> f32 {
    pct / 100.0 * 720.0
}

impl Default for SubtitleStyle {
    fn default() -> Self {
        Preset::Flat.base()
    }
}

impl SubtitleStyle {
    /// Whether any background is drawn.
    pub fn boxed(&self) -> bool {
        self.box_kind != BoxKind::None
    }

    /// Whether the GLSL shader is needed: the glass box, or a backdrop blur
    /// band behind a native box / no box.
    pub fn needs_shader(&self) -> bool {
        self.box_kind == BoxKind::Glass || self.blur > 0
    }

    /// fontconfig pattern for measuring the text.
    pub fn font_query(&self) -> String {
        if self.bold {
            format!("{}:bold", self.font)
        } else {
            self.font.clone()
        }
    }
}

/// `font_size` as written: a number (720-px space) or `"4.2%"` of the height.
#[derive(Deserialize)]
#[serde(untagged)]
enum RawSize {
    Num(f64),
    Str(String),
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawSubtitle {
    preset: Option<String>,
    font: Option<String>,
    font_size: Option<RawSize>,
    text_color: Option<String>,
    text_opacity: Option<f32>,
    background_color: Option<String>,
    background_opacity: Option<f32>,
    edge: Option<String>,
    #[serde(rename = "box")]
    boxed: Option<bool>,
    corner_radius: Option<f32>,
    padding_x: Option<f32>,
    padding_y: Option<f32>,
    border_opacity: Option<f32>,
    position: Option<String>,
    margin: Option<u32>,
    controls_px: Option<u32>,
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

fn check_range(key: &str, v: f32, min: f32, max: f32) -> Result<(), String> {
    if (min..=max).contains(&v) {
        Ok(())
    } else {
        Err(messages::err_bad_range(key, v, min, max))
    }
}

fn parse_size(s: &RawSize) -> Result<f32, String> {
    match s {
        RawSize::Num(n) if (6.0..=200.0).contains(n) => Ok(*n as f32),
        RawSize::Num(n) => Err(messages::err_bad_size(&n.to_string())),
        RawSize::Str(t) => {
            let pct: f32 = t
                .trim()
                .strip_suffix('%')
                .and_then(|p| p.trim().parse().ok())
                .ok_or_else(|| messages::err_bad_size(t))?;
            if (1.0..=20.0).contains(&pct) {
                Ok(percent_to_scaled(pct))
            } else {
                Err(messages::err_bad_size(t))
            }
        }
    }
}

impl TryFrom<RawSubtitle> for SubtitleStyle {
    type Error = String;

    fn try_from(r: RawSubtitle) -> Result<Self, String> {
        let preset = match r.preset.as_deref() {
            None | Some("flat") => Preset::Flat,
            Some("glass") => Preset::Glass,
            Some("apple") => Preset::Apple,
            Some("netflix") => Preset::Netflix,
            Some("classic") => Preset::Classic,
            Some(other) => {
                return Err(messages::err_bad_choice(
                    "preset",
                    other,
                    "flat, glass, apple, netflix, classic",
                ));
            }
        };
        let d = preset.base();
        let mut box_kind = d.box_kind;
        let mut legacy_edge = None;
        match r.style.as_deref() {
            None | Some("box") => {}
            Some("outline") => {
                box_kind = BoxKind::None;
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
        match r.boxed {
            Some(false) => box_kind = BoxKind::None,
            // `box = true` keeps the preset's box, or asks for a native one.
            Some(true) if box_kind == BoxKind::None => box_kind = BoxKind::Native,
            _ => {}
        }
        let text_color = r.text_color.unwrap_or(d.text_color);
        let text_opacity = r.text_opacity.unwrap_or(d.text_opacity);
        check_color("text_color", &text_color)?;
        check_color("background_color", &background_color)?;
        check_opacity("text_opacity", text_opacity)?;
        check_opacity("background_opacity", background_opacity)?;
        let border_opacity = r.border_opacity.unwrap_or(d.border_opacity);
        check_opacity("border_opacity", border_opacity)?;
        let corner_radius = r.corner_radius.unwrap_or(d.corner_radius);
        check_range("corner_radius", corner_radius, 0.0, 2.0)?;
        let padding_x = r.padding_x.unwrap_or(d.padding_x);
        let padding_y = r.padding_y.unwrap_or(d.padding_y);
        check_range("padding_x", padding_x, 0.0, 3.0)?;
        check_range("padding_y", padding_y, 0.0, 3.0)?;
        let font_size = match &r.font_size {
            Some(s) => parse_size(s)?,
            None => d.font_size,
        };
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
            None => match legacy_edge {
                Some(e) => e,
                None if box_kind == BoxKind::None && d.edge == Edge::None => Edge::Outline,
                None => d.edge,
            },
        };
        let position = match r.position.as_deref() {
            None => d.position,
            Some("bottom") => Position::Bottom,
            Some("top") => Position::Top,
            Some(other) => return Err(messages::err_bad_choice("position", other, "bottom, top")),
        };
        let blur = r.blur.unwrap_or(d.blur);
        if blur > 40 {
            return Err(messages::err_bad_blur(blur));
        }
        let controls_px = r.controls_px.unwrap_or(d.controls_px);
        if controls_px > CONTROLS_PX_MAX {
            return Err(messages::err_bad_controls_px(controls_px, CONTROLS_PX_MAX));
        }
        Ok(SubtitleStyle {
            preset,
            font: r.font.unwrap_or(d.font),
            bold: d.bold,
            font_size,
            text_color,
            text_opacity,
            background_color,
            background_opacity,
            box_kind,
            corner_radius,
            padding_x,
            padding_y,
            border_opacity,
            edge,
            shadow_opacity: d.shadow_opacity,
            position,
            margin: r.margin.or(r.margin_y).unwrap_or(d.margin),
            controls_px,
            blur,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub source_lang: String,
    pub target_lang: String,
    /// Lines per request for cloud engines (default 120). Local engines use
    /// their own `batch_lines` / the local profile default instead.
    pub batch_lines: usize,
    /// Lines in the first request for cloud engines (default 8).
    pub first_batch_lines: usize,
    pub context_lines: usize,
    /// Most caption lines grouped into one translated sentence.
    pub max_group_lines: usize,
    pub protected_names: Vec<String>,
    pub subtitle: SubtitleStyle,
    /// Subtitle layout limits (lines, line length, durations).
    pub layout: LayoutRules,
    /// Local speech recognition for videos without (good) captions.
    pub whisper: WhisperConfig,
    pub engines: Vec<EngineConfig>,
    /// YouTube session for yt-dlp and mpv; comes only from `app.toml`.
    #[serde(skip)]
    pub youtube: crate::source::auth::YoutubeAuth,
}

/// `[whisper]` section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WhisperConfig {
    pub enabled: bool,
    /// Model name from `chevren model list`.
    pub model: String,
    /// Use the GPU when built with `cuda` or `vulkan`.
    pub use_gpu: bool,
    /// Length of one transcription window (seconds).
    pub window_secs: u64,
    /// How far ahead of the playhead windows are transcribed (seconds).
    pub lookahead_secs: u64,
}

impl Default for WhisperConfig {
    fn default() -> Self {
        WhisperConfig {
            enabled: true,
            model: crate::asr::model::DEFAULT_MODEL.into(),
            use_gpu: true,
            window_secs: 30,
            lookahead_secs: 120,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            source_lang: "en".into(),
            target_lang: "tr".into(),
            batch_lines: CLOUD_BATCH_LINES,
            first_batch_lines: CLOUD_FIRST_BATCH_LINES,
            context_lines: 5,
            max_group_lines: 4,
            protected_names: Vec::new(),
            subtitle: SubtitleStyle::default(),
            layout: LayoutRules::default(),
            whisper: WhisperConfig::default(),
            engines: Vec::new(),
            youtube: Default::default(),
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
        let mut cfg = if !path.exists() {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            crate::private_file::write_private(path, messages::mx().default_config)?;
            Config::default()
        } else {
            let text = std::fs::read_to_string(path)?;
            toml::from_str(&text).map_err(|e| ConfigError::Parse(describe_toml_error(&e, &text)))?
        };
        // GUI-managed engines live beside config.toml; config.toml is never written.
        let app = crate::app_settings::AppSettings::load(
            &crate::app_settings::AppSettings::path_beside(path),
        )
        .map_err(ConfigError::AppFile)?;
        if let Some(engines) = app.engines {
            cfg.engines = engines;
        }
        // The picked speech model counts only while it is a known catalog name.
        if let Some(m) = app
            .whisper_model
            .filter(|m| crate::asr::model::lookup(m).is_ok())
        {
            cfg.whisper.model = m;
        }
        app.youtube
            .validate()
            .map_err(|e| ConfigError::AppFile(format!("[youtube]: {e}")))?;
        cfg.youtube = app.youtube;
        Ok(cfg)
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
        assert_eq!(cfg.batch_lines, 120);
        assert_eq!(cfg.max_group_lines, 4);
    }

    fn parse_style(body: &str) -> Result<SubtitleStyle, ConfigError> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, format!("[subtitle]\n{body}")).unwrap();
        Config::load_or_init(&path).map(|c| c.subtitle)
    }

    #[test]
    fn subtitle_defaults_are_the_flat_preset() {
        let s = Config::default().subtitle;
        assert_eq!(s, Preset::Flat.base());
        assert_eq!(s.preset, Preset::Flat);
        assert_eq!(s.font, "Inter SemiBold");
        assert!((s.font_size - 30.24).abs() < 1e-3); // 4.2 % of 720
        assert_eq!((s.margin, s.blur, s.box_kind), (24, 0, BoxKind::Native));
        assert!(!s.needs_shader());
        assert_eq!(
            (s.background_color.as_str(), s.background_opacity),
            ("#000000", 0.62)
        );
        assert_eq!((s.padding_x, s.padding_y, s.edge), (0.3, 0.3, Edge::None));
        assert_eq!(s.position, Position::Bottom);
    }

    #[test]
    fn glass_preset_values() {
        let s = parse_style("preset = \"glass\"\n").unwrap();
        assert_eq!(s, Preset::Glass.base());
        assert_eq!(s.preset, Preset::Glass);
        assert_eq!(s.font, "Inter SemiBold");
        assert!((s.font_size - 30.24).abs() < 1e-3); // 4.2 % of 720
        assert_eq!((s.margin, s.blur, s.box_kind), (24, 24, BoxKind::Glass));
        assert_eq!((s.text_color.as_str(), s.text_opacity), ("#FFFFFF", 1.0));
        assert_eq!(
            (s.background_color.as_str(), s.background_opacity),
            ("#000000", 0.45)
        );
        assert_eq!((s.corner_radius, s.padding_x, s.padding_y), (0.5, 0.7, 0.3));
        assert_eq!(
            (s.border_opacity, s.edge, s.shadow_opacity),
            (0.15, Edge::Shadow, 0.35)
        );
        assert_eq!(s.position, Position::Bottom);
    }

    #[test]
    fn preset_table_values() {
        let a = parse_style("preset = \"apple\"\n").unwrap();
        assert_eq!(a.font, "Inter Medium");
        assert!((a.font_size - 31.68).abs() < 1e-3);
        assert_eq!(
            (a.blur, a.box_kind, a.edge),
            (0, BoxKind::Glass, Edge::None)
        );
        assert_eq!((a.background_opacity, a.corner_radius), (0.70, 0.3));
        assert_eq!((a.padding_x, a.padding_y), (0.45, 0.2));
        let n = parse_style("preset = \"netflix\"\n").unwrap();
        assert!(n.bold && !n.boxed());
        assert!((n.font_size - 33.12).abs() < 1e-3);
        assert_eq!((n.edge, n.shadow_opacity), (Edge::Shadow, 0.8));
        let c = parse_style("preset = \"classic\"\n").unwrap();
        assert_eq!(c.box_kind, BoxKind::Native);
        assert_eq!(
            (c.font.as_str(), c.font_size, c.background_opacity),
            ("sans-serif", 30.0, 0.75)
        );
        assert_eq!((c.blur, c.edge, c.margin), (0, Edge::None, 24));
    }

    #[test]
    fn explicit_keys_override_the_preset() {
        // The user's real config: `blur = 8` and no preset.
        let s = parse_style("preset = \"glass\"\nblur = 8\n").unwrap();
        assert_eq!(s.preset, Preset::Glass);
        assert_eq!(s.blur, 8);
        assert_eq!(s.box_kind, BoxKind::Glass);
        let s = parse_style(
            "preset = \"apple\"\nfont = \"Roboto\"\ncorner_radius = 1.0\npadding_x = 1.5\nborder_opacity = 0.5\nedge = \"outline\"\nposition = \"top\"\nmargin = 10\n",
        )
        .unwrap();
        assert_eq!(s.font, "Roboto");
        assert_eq!((s.corner_radius, s.padding_x, s.padding_y), (1.0, 1.5, 0.2));
        assert_eq!(
            (s.border_opacity, s.edge, s.position, s.margin),
            (0.5, Edge::Outline, Position::Top, 10)
        );
        let s = parse_style("preset = \"classic\"\nblur = 6\n").unwrap();
        assert_eq!((s.box_kind, s.blur), (BoxKind::Native, 6));
    }

    #[test]
    fn font_size_accepts_number_or_percent() {
        assert_eq!(parse_style("font_size = 36\n").unwrap().font_size, 36.0);
        assert_eq!(parse_style("font_size = 28.5\n").unwrap().font_size, 28.5);
        let p = parse_style("font_size = \"5%\"\n").unwrap();
        assert!((p.font_size - 36.0).abs() < 1e-4);
    }

    #[test]
    fn box_key_switches_the_background() {
        assert_eq!(
            parse_style("box = false\n").unwrap().box_kind,
            BoxKind::None
        );
        assert_eq!(
            parse_style("preset = \"netflix\"\nbox = true\n")
                .unwrap()
                .box_kind,
            BoxKind::Native
        );
        assert_eq!(
            parse_style("preset = \"glass\"\nbox = true\n")
                .unwrap()
                .box_kind,
            BoxKind::Glass
        );
        // No box and no edge asked for: the text still gets an outline.
        let s = parse_style("preset = \"apple\"\nbox = false\n").unwrap();
        assert_eq!(s.edge, Edge::Outline);
    }

    #[test]
    fn subtitle_section_parses_partially() {
        let s = parse_style("edge = \"shadow\"\nfont_size = 36\nposition = \"top\"\n").unwrap();
        assert_eq!(
            (s.edge, s.font_size, s.position),
            (Edge::Shadow, 36.0, Position::Top)
        );
        assert_eq!(s.margin, 24);
        assert!(s.boxed());
    }

    #[test]
    fn controls_px_defaults_reads_and_rejects_absurd_values() {
        assert_eq!(parse_style("").unwrap().controls_px, DEFAULT_CONTROLS_PX);
        assert_eq!(parse_style("controls_px = 64\n").unwrap().controls_px, 64);
        assert!(parse_style("controls_px = 401\n").is_err());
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
        assert!(s.boxed());
        assert_eq!(s.background_color, "#101418");
        assert!((s.background_opacity - 192.0 / 255.0).abs() < 1e-6);
        assert_eq!((s.margin, s.font_size), (40, 44.0));
        let o = parse_style("style = \"outline\"\n").unwrap();
        assert!(!o.boxed());
        assert_eq!(o.edge, Edge::Outline);
    }

    #[test]
    fn new_keys_win_over_legacy() {
        let s = parse_style(
            "style = \"outline\"\nbox = true\nedge = \"shadow\"\nback_color = \"#C0101418\"\nbackground_color = \"#FF0000\"\nbackground_opacity = 0.5\nmargin_y = 40\nmargin = 10\n",
        )
        .unwrap();
        assert!(s.boxed());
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
            "blur = 41",
            "preset = \"fancy\"",
            "corner_radius = 3.0",
            "padding_x = -1.0",
            "padding_y = 4.0",
            "border_opacity = 2.0",
            "font_size = 2",
            "font_size = \"4.2\"",
            "font_size = \"50%\"",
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
    fn engine_rpm_and_rpd_maps_parse_from_toml() {
        let cfg: Config = toml::from_str(
            r#"
[[engines]]
kind = "gemini"
models = ["gemini-2.5-flash"]
api_keys = ["K"]
[engines.rpm]
"gemini-2.5-flash" = 3
[engines.rpd]
"gemini-2.5-flash" = 0
"#,
        )
        .unwrap();
        assert_eq!(cfg.engines[0].rpm["gemini-2.5-flash"], 3);
        assert_eq!(cfg.engines[0].rpd["gemini-2.5-flash"], 0);
        let plain: Config = toml::from_str("[[engines]]\nkind = \"gemini\"\n").unwrap();
        assert!(plain.engines[0].rpm.is_empty() && plain.engines[0].rpd.is_empty());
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
            profile: None,
            batch_lines: None,
            first_batch_lines: None,
            rpm: BTreeMap::new(),
            rpd: BTreeMap::new(),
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

    fn engine(kind: EngineKind, url: Option<&str>) -> EngineConfig {
        EngineConfig {
            kind,
            base_url: url.map(String::from),
            models: vec!["m".into()],
            api_keys: Vec::new(),
            thinking: None,
            timeout_secs: None,
            profile: None,
            batch_lines: None,
            first_batch_lines: None,
            rpm: BTreeMap::new(),
            rpd: BTreeMap::new(),
        }
    }

    #[test]
    fn localhost_openai_engines_are_local_everything_else_cloud() {
        for url in [
            "http://localhost:11434/v1",
            "http://LOCALHOST/v1",
            "http://127.0.0.1:8080/v1",
            "https://127.0.0.1/v1",
            "http://[::1]:11434/v1",
            "http://user:pw@localhost:1/v1",
            "http://127.0.1.1:1/v1",
            "http://0.0.0.0:1/v1",
            "http://[::ffff:127.0.0.1]:1/v1",
            "http://10.0.0.5/v1",
            "http://172.16.0.1/v1",
            "http://172.31.255.1/v1",
            "http://192.168.1.5:11434/v1",
            "http://169.254.1.1/v1",
            "http://[fe80::1]:1/v1",
            "http://[fd00::1]:1/v1",
            "http://gpu-box.local:11434/v1",
            "http://ollama.lan/v1",
        ] {
            let e = engine(EngineKind::OpenaiCompat, Some(url));
            assert_eq!(e.profile(), Profile::Local, "{url}");
        }
        for url in [
            "https://api.openai.com/v1",
            "http://localhost.evil.com/v1",
            "http://example.com/localhost",
            "http://evil.com/?h=127.0.0.1",
            "http://172.32.0.1/v1",
            "http://11.0.0.1/v1",
            "http://8.8.8.8/v1",
            "http://evil.local.example.com/v1",
        ] {
            let e = engine(EngineKind::OpenaiCompat, Some(url));
            assert_eq!(e.profile(), Profile::Cloud, "{url}");
        }
        // Gemini is always cloud unless said otherwise.
        let g = engine(EngineKind::Gemini, Some("http://localhost:1"));
        assert_eq!(g.profile(), Profile::Cloud);
    }

    #[test]
    fn explicit_profile_overrides_detection() {
        let mut e = engine(
            EngineKind::OpenaiCompat,
            Some("https://models.example.com/v1"),
        );
        e.profile = Some(Profile::Local);
        assert_eq!(e.profile(), Profile::Local);
        let mut e = engine(EngineKind::OpenaiCompat, Some("http://localhost:11434/v1"));
        e.profile = Some(Profile::Cloud);
        assert_eq!(e.profile(), Profile::Cloud);
        assert_eq!(e.batch_lines_limit(), None);
    }

    #[test]
    fn engine_fields_beat_profile_defaults_and_timeouts_follow_the_profile() {
        let local = engine(EngineKind::OpenaiCompat, Some("http://localhost:11434/v1"));
        assert_eq!(local.batch_lines_limit(), Some(20));
        assert_eq!(local.first_batch_lines_limit(), Some(4));
        assert_eq!(local.timeout().as_secs(), 180);
        let cloud = engine(EngineKind::Gemini, None);
        assert_eq!(cloud.batch_lines_limit(), None, "global value applies");
        assert_eq!(cloud.first_batch_lines_limit(), None);
        assert_eq!(cloud.timeout().as_secs(), 40);
        let mut e = local.clone();
        e.batch_lines = Some(10);
        e.first_batch_lines = Some(2);
        e.timeout_secs = Some(7);
        assert_eq!(e.batch_lines_limit(), Some(10));
        assert_eq!(e.first_batch_lines_limit(), Some(2));
        assert_eq!(e.timeout().as_secs(), 7);
        let mut c = cloud;
        c.batch_lines = Some(60);
        assert_eq!(c.batch_lines_limit(), Some(60));
        c.batch_lines = Some(0);
        assert_eq!(c.batch_lines_limit(), Some(1));
    }

    #[test]
    fn profile_and_batch_fields_parse_from_toml() {
        let cfg: Config = toml::from_str(
            "batch_lines = 50\n[[engines]]\nkind = \"openai_compat\"\n\
             base_url = \"http://box:1/v1\"\nprofile = \"local\"\n\
             batch_lines = 12\nfirst_batch_lines = 3\n",
        )
        .unwrap();
        let e = &cfg.engines[0];
        assert_eq!(e.profile(), Profile::Local);
        assert_eq!((e.batch_lines, e.first_batch_lines), (Some(12), Some(3)));
        assert_eq!(cfg.batch_lines, 50);
    }
}
