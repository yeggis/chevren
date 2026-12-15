//! Headless PNG snapshots of every 6a screen and state (feature `ui-snapshots`).
//! Run with `CHEVREN_SNAP_DIR=/abs/dir cargo test --features ui-snapshots
//! ui_snapshots -- --ignored`. Real launcher drawing, real theme and fonts,
//! fixed fake rows; no session, network or mpv.

use std::collections::{BTreeMap, HashMap};

use eframe::egui::{self, Color32, ColorImage};
use egui_kittest::Harness;

use super::connect::ConnectError;
use super::launcher::{DeleteAsk, Launcher, ListState};
use super::screens::first_run::{FirstRun, FirstRunState, Ollama as FrOllama, Way};
use super::screens::library::{self, Env};
use super::screens::settings::{
    Downloads, HardwareProbe, Ollama, SettingsCtx, SettingsScreen, SettingsSection,
};
use super::screens::{jobs, quota};
use super::session::JobView;
use super::shell::{self, QuotaSummary, ShellState};
use super::theme;
use super::youtube_ui::{Attempt, YoutubeForm, auth_key};
use crate::cache::{JobState, Listing, Meta};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Default,
    Empty,
    Loading,
    /// A card's `⋯` menu open.
    Menu,
    /// The İzle ⌄ menu open, with a clipboard offer.
    WatchOptions,
    /// The per-language delete dialog.
    Delete,
    /// The İşler page with fake jobs.
    Jobs,
    /// The Kota page with fake usage.
    Quota,
    /// Settings, Connections category (two keys, three local models).
    SettingsConnections,
    /// Settings, Model order category.
    SettingsOrder,
    /// Settings, Speech recognition category on a fake 8 GB NVIDIA machine.
    SettingsSpeech,
    /// Settings, Speech recognition category on a machine without a GPU.
    SettingsSpeechWeak,
    /// Settings, YouTube session category (fake browser list, trials, a refused folder).
    SettingsYoutube,
    /// Settings, Playback category.
    SettingsPlayback,
    /// Settings, Appearance category.
    SettingsLook,
    /// Settings, Appearance category on the light theme.
    SettingsLookLight,
    /// Settings, Cache category (a 214 MB cache).
    SettingsCache,
    /// Settings, Advanced category.
    SettingsAdvanced,
    /// Settings, Advanced category with the "delete all personal data" dialog.
    SettingsAdvancedDelete,
    /// Library over a bright test pattern with the window background at 60 %.
    Alpha60,
    /// First run on a fake 8 GB machine: the recommended model is installed, key tested.
    FirstRunDefault,
    /// First run on a machine without a GPU: Gemini is chosen.
    FirstRunWeak,
    /// First run with a key the service refused.
    FirstRunKeyBad,
    /// First run where Ollama was not found.
    FirstRunNoOllama,
    /// First run where the recommended model has to be downloaded.
    FirstRunDownload,
    /// First run, the download of the recommended model failed.
    FirstRunPullFailed,
    /// First run while the recommended model downloads (42 %).
    FirstRunPulling,
}

/// File-name stem of each snapshot state: `<screen>-<state>`.
const STATES: [(&str, Mode); 27] = [
    ("library-default", Mode::Default),
    ("library-empty", Mode::Empty),
    ("library-loading", Mode::Loading),
    ("library-menu", Mode::Menu),
    ("library-watch-options", Mode::WatchOptions),
    ("library-delete", Mode::Delete),
    ("jobs-default", Mode::Jobs),
    ("quota-default", Mode::Quota),
    ("settings-connections", Mode::SettingsConnections),
    ("settings-order", Mode::SettingsOrder),
    ("settings-speech", Mode::SettingsSpeech),
    ("settings-speech-weak", Mode::SettingsSpeechWeak),
    ("settings-youtube", Mode::SettingsYoutube),
    ("settings-playback", Mode::SettingsPlayback),
    ("settings-look", Mode::SettingsLook),
    ("settings-look-light", Mode::SettingsLookLight),
    ("settings-cache", Mode::SettingsCache),
    ("settings-advanced", Mode::SettingsAdvanced),
    ("settings-advanced-delete", Mode::SettingsAdvancedDelete),
    ("library-default-alpha60", Mode::Alpha60),
    ("first-run-default", Mode::FirstRunDefault),
    ("first-run-weak", Mode::FirstRunWeak),
    ("first-run-key-bad", Mode::FirstRunKeyBad),
    ("first-run-no-ollama", Mode::FirstRunNoOllama),
    ("first-run-download", Mode::FirstRunDownload),
    ("first-run-pull-failed", Mode::FirstRunPullFailed),
    ("first-run-pulling", Mode::FirstRunPulling),
];

/// The first-run page of a state, built without any thread.
fn first_run_page(mode: Mode) -> Option<FirstRun> {
    let both = |names: &[&str]| FrOllama::Found(names.iter().map(|s| s.to_string()).collect());
    Some(match mode {
        Mode::FirstRunDefault => FirstRun::preset(
            both(&["qwen3:8b", "gemma4:e4b"]),
            "AIzaSyExampleKeyk3Fq",
            Some(Ok(())),
            Way::Local,
            Some("gemma4:e4b"),
            None,
        ),
        Mode::FirstRunWeak => {
            FirstRun::preset(both(&["qwen3:8b"]), "", None, Way::Cloud, None, None)
        }
        Mode::FirstRunKeyBad => FirstRun::preset(
            both(&["gemma4:e4b"]),
            "AIzaSyNotARealKey",
            Some(Err(ConnectError::BadKey)),
            Way::Cloud,
            None,
            None,
        ),
        Mode::FirstRunNoOllama => {
            FirstRun::preset(FrOllama::Missing, "", None, Way::Cloud, None, None)
        }
        Mode::FirstRunDownload => {
            FirstRun::preset(both(&[]), "", None, Way::Local, Some("gemma4:e4b"), None)
        }
        Mode::FirstRunPullFailed => FirstRun::preset(
            both(&[]),
            "",
            None,
            Way::Local,
            Some("gemma4:e4b"),
            Some(FirstRunState::PullFailed),
        ),
        Mode::FirstRunPulling => {
            FirstRun::preset(both(&[]), "", None, Way::Local, Some("gemma4:e4b"), None)
                .pulling("gemma4:e4b")
        }
        _ => return None,
    })
}

/// The Settings category a state shows, `None` for the other screens.
fn settings_section(mode: Mode) -> Option<SettingsSection> {
    Some(match mode {
        Mode::SettingsConnections => SettingsSection::Connections,
        Mode::SettingsOrder => SettingsSection::Order,
        Mode::SettingsSpeech | Mode::SettingsSpeechWeak => SettingsSection::Speech,
        Mode::SettingsYoutube => SettingsSection::Youtube,
        Mode::SettingsPlayback => SettingsSection::Playback,
        Mode::SettingsLook | Mode::SettingsLookLight => SettingsSection::Look,
        Mode::SettingsCache => SettingsSection::Cache,
        Mode::SettingsAdvanced | Mode::SettingsAdvancedDelete => SettingsSection::Advanced,
        _ => return None,
    })
}

/// Window sizes (spec §8): wide, medium, narrow.
const WIDTHS: [(u32, u32); 3] = [(1900, 1080), (1100, 760), (700, 640)];

/// A bright checkerboard painted under everything, so a translucent window
/// background shows what it lets through.
fn checkerboard(ctx: &egui::Context) {
    let p = ctx.layer_painter(egui::LayerId::background());
    let r = ctx.screen_rect();
    let cell = 48.0;
    let (c1, c2) = (
        Color32::from_rgb(0xFF, 0xB0, 0x20),
        Color32::from_rgb(0xF2, 0xF2, 0xF2),
    );
    let (nx, ny) = (
        (r.width() / cell).ceil() as i32,
        (r.height() / cell).ceil() as i32,
    );
    for y in 0..ny {
        for x in 0..nx {
            let col = if (x + y) % 2 == 0 { c1 } else { c2 };
            let min = r.min + egui::vec2(x as f32 * cell, y as f32 * cell);
            p.rect_filled(
                egui::Rect::from_min_size(min, egui::vec2(cell, cell)),
                0.0,
                col,
            );
        }
    }
}

fn row(id: &str, title: &str, dur: u64, covered: u64, complete: bool) -> Listing {
    Listing {
        id: id.to_string(),
        meta: Some(Meta {
            title: title.to_string(),
            source: format!("https://www.youtube.com/watch?v={id}"),
            created: 0,
            updated: 0,
            kinds: BTreeMap::new(),
            position_secs: 0,
            thumbnail: None,
            duration_secs: Some(dur),
            covered_secs: BTreeMap::new(),
            job: None,
            channel_name: None,
            channel_url: None,
            channel_avatar: None,
        }),
        langs: vec![("tr".to_string(), complete)],
        bytes: 0,
        legacy: false,
        position_secs: 0,
        thumbnail: None,
        duration_secs: Some(dur),
        covered_secs: BTreeMap::from([("tr".to_string(), covered)]),
        job: None,
        prev_langs: Vec::new(),
        channel_name: None,
        channel_url: None,
        channel_avatar: None,
    }
}

fn job(id: &str, state: JobState, percent: Option<u8>, error: Option<&str>) -> JobView {
    JobView {
        video_id: id.to_string(),
        state,
        percent,
        error: error.map(str::to_string),
    }
}

/// A flat gradient stand-in for a thumbnail, different per card.
fn placeholder(seed: u8) -> ColorImage {
    let (w, h) = (320usize, 180usize);
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let r = 40 + seed.wrapping_mul(37) / 2 + (x * 60 / w) as u8;
            let g = 60 + seed.wrapping_mul(71) / 3 + (y * 60 / h) as u8;
            let b = 110 + seed.wrapping_mul(29) / 4;
            px.push(Color32::from_rgb(r, g, b));
        }
    }
    ColorImage::new([w, h], px)
}

/// Fake jobs for the İşler page: one running, two queued, one paused, one
/// failed on the YouTube session.
fn job_rows() -> (Vec<Listing>, Vec<JobView>) {
    let mut rows = vec![
        row(
            "jjjjjjjjjj1",
            "How quantum computers break encryption | Shor's algorithm explained",
            1200,
            0,
            false,
        ),
        row(
            "jjjjjjjjjj2",
            "Building an 8-bit CPU from scratch — Part 3: The arithmetic logic unit",
            3000,
            0,
            false,
        ),
        row("jjjjjjjjjj3", "Rust async in depth", 3000, 0, false),
        row(
            "jjjjjjjjjj4",
            "Why the Roman Empire actually fell",
            2000,
            800,
            false,
        ),
        row(
            "jjjjjjjjjj5",
            "Live coding a tiny text editor in C, members-only stream archive",
            5000,
            0,
            false,
        ),
    ];
    for (r, c) in rows.iter_mut().zip([
        "Veritasium",
        "Ben Eater",
        "Tsoding Daily",
        "Kings and Generals",
        "Tsoding Daily",
    ]) {
        r.channel_name = Some(c.to_string());
    }
    let jobs = vec![
        job("jjjjjjjjjj1", JobState::Running, Some(58), None),
        job("jjjjjjjjjj2", JobState::Queued, None, None),
        job("jjjjjjjjjj3", JobState::Queued, None, None),
        job("jjjjjjjjjj4", JobState::Paused, Some(40), None),
        job(
            "jjjjjjjjjj5",
            JobState::Failed,
            Some(10),
            Some(crate::messages::mx().err_yt_sign_in),
        ),
    ];
    (rows, jobs)
}

/// Fake usage: a cloud model with limits (translating now), an exhausted
/// one, and a local one.
fn fake_usage() -> crate::usage::UsageReport {
    use crate::usage::{ModelUsage, Quality, UsageReport};
    let q = |overall: f64, rank: u32| {
        Some(Quality {
            overall: Some(overall),
            rank: Some(rank),
            ranked: 4,
            measured: String::new(),
            tooltip: String::new(),
        })
    };
    let m =
        |profile: &str, model: &str, used, rpd, rpm, remaining, exhausted, quality| ModelUsage {
            engine: "gemini".into(),
            profile: profile.into(),
            model: model.into(),
            key: String::new(),
            used,
            rpd,
            rpm,
            remaining,
            exhausted,
            quality,
        };
    UsageReport {
        schema: 1,
        day: "2026-12-02".into(),
        now_unix: 1_796_000_000,
        resets_at_unix: 1_796_000_000 + 7 * 3600 + 12 * 60,
        resets_in_secs: 7 * 3600 + 12 * 60,
        local_counter_only: true,
        models: vec![
            m(
                "cloud",
                "Gemini 2.5 Flash-Lite",
                Some(88),
                Some(500),
                Some(15),
                Some(412),
                false,
                q(7.9, 2),
            ),
            m(
                "cloud",
                "Gemini 2.5 Flash",
                None,
                Some(250),
                Some(10),
                Some(0),
                true,
                q(8.1, 1),
            ),
            m(
                "local",
                "Gemma 4 (e4b)",
                Some(41),
                None,
                None,
                None,
                false,
                q(6.4, 3),
            ),
        ],
        quality_pair: "en-tr".into(),
    }
}

fn rows() -> (Vec<Listing>, Vec<JobView>) {
    let rows = vec![
        row(
            "aaaaaaaaaaa",
            "How transformers actually work, explained from first principles with no hand waving at all",
            5400,
            2000,
            false,
        ),
        row("bbbbbbbbbbb", "Short title", 600, 0, false),
        row(
            "ccccccccccc",
            "Rust async in depth: pinning, wakers and why futures are lazy",
            3720,
            450,
            false,
        ),
        row(
            "ddddddddddd",
            "A very quiet walk through the forest",
            1260,
            63,
            false,
        ),
        row("eeeeeeeeeee", "Sourdough from scratch", 2100, 0, false),
        row(
            "ggggggggggg",
            "Another video with a failing translation",
            900,
            0,
            false,
        ),
        row(
            "fffffffffff",
            "Finished lecture: linear algebra, lesson 4",
            4200,
            4200,
            true,
        ),
        // A file from the user's disk: placeholder picture, "Yerel dosya" row.
        row(
            "local-3f2a9c1d5b7e8a40",
            "Family trip 2026 - day one.mkv",
            1800,
            0,
            false,
        ),
    ];
    let mut rows = rows;
    rows[7].meta.as_mut().unwrap().source = "/home/user/Videos/trip-day-one.mkv".into();
    let chans: [(&str, Option<&str>); 8] = [
        ("Veritasium", Some("UCHnyfMqiRRG1u-2MsSQLbXA")),
        ("TED", Some("UCAuUUnT6oDeKwE6v1NGQxug")),
        ("Ben Eater", Some("UCS0N5baNlQWJCUrhCEo8WlA")),
        ("Kings and Generals", None),
        ("", None),
        ("Tsoding Daily", Some("UCrqM0Ym_NbK1fqeQG2VIohg")),
        ("Business Insider", Some("UCIALMKvObZNtJ6AmdCLP7Lg")),
        ("", None),
    ];
    for (r, (name, id)) in rows.iter_mut().zip(chans) {
        if name.is_empty() {
            continue;
        }
        r.channel_name = Some(name.to_string());
        r.channel_url = id.map(|i| format!("https://www.youtube.com/channel/{i}"));
    }
    rows[1].position_secs = 760;
    rows[1].prev_langs = vec!["tr".to_string()];
    rows[1].langs = vec![("de".to_string(), true), ("tr".to_string(), false)];
    rows[2].meta.as_mut().unwrap().title =
        "Bir sekiz bitlik işlemciyi sıfırdan yapmak: üçüncü bölüm, aritmetik mantık birimi ve kayıtçıklar".into();
    let jobs = vec![
        job("aaaaaaaaaaa", JobState::Running, Some(37), None),
        job("bbbbbbbbbbb", JobState::Queued, None, None),
        job("ccccccccccc", JobState::Paused, Some(12), None),
        job("ddddddddddd", JobState::Cancelled, Some(5), None),
        job("eeeeeeeeeee", JobState::Failed, None, Some("kısa hata")),
        job(
            "ggggggggggg",
            JobState::Failed,
            None,
            Some("model yanıt vermedi: bağlantı zaman aşımına uğradı ve yeniden denendi"),
        ),
    ];
    (rows, jobs)
}

const SNAP_KEYS: [&str; 2] = [
    "AIzaSyFAKEFAKEFAKEFAKEFAKEk3Fq",
    "AIzaSyFAKEFAKEFAKEFAKEFAKE9wLm",
];

/// Two fake keys and one local model, written where the page reads them.
fn seed_settings(dir: &std::path::Path) {
    let toml = format!(
        "[[engines]]\nkind = \"gemini\"\nmodels = [\"gemini-3.5-flash-lite\"]\napi_keys = [\"{}\", \"{}\"]\n\n[[engines]]\nkind = \"openai_compat\"\nbase_url = \"http://localhost:11434/v1\"\nmodels = [\"gemma4:e4b\"]\n",
        SNAP_KEYS[0], SNAP_KEYS[1]
    );
    std::fs::write(dir.join("app.toml"), toml).expect("seed app.toml");
}

/// The YouTube page's fake machine: Zen is the saved session and works,
/// Brave Origin was tried a minute ago and failed, a custom folder is listed.
fn fake_youtube() -> (
    Vec<crate::source::browsers::BrowserProfile>,
    Vec<(String, Attempt)>,
    crate::source::auth::YoutubeAuth,
) {
    use crate::source::auth::{ProbeResult, YoutubeAuth};
    use crate::source::browsers::{BrowserFamily, BrowserProfile};
    use std::time::{Duration, SystemTime};
    let mk = |label: &str, browser: &str, family, id: &str, n: usize, tested: bool| {
        let (name, _) = label.split_once(" · ").unwrap_or((label, ""));
        BrowserProfile {
            label: label.to_string(),
            auth: YoutubeAuth::Browser {
                browser: id.to_string(),
                profile: Some(format!("/fake/{label}")),
                label: name.to_string(),
            },
            family,
            browser: browser.to_string(),
            profile_count: n,
            tested,
        }
    };
    use BrowserFamily::{Chromium, Firefox};
    let list = vec![
        mk(
            "Zen · Default (release)",
            "Zen",
            Firefox,
            "firefox",
            1,
            true,
        ),
        mk(
            "Brave Origin · Default",
            "Brave Origin",
            Chromium,
            "brave",
            1,
            false,
        ),
        mk("Helium · Default", "Helium", Chromium, "chromium", 1, false),
        mk(
            "LibreWolf · default-default",
            "LibreWolf",
            Firefox,
            "firefox",
            1,
            false,
        ),
        mk(
            "Firefox · default-release",
            "Firefox",
            Firefox,
            "firefox",
            2,
            true,
        ),
        mk("Firefox · work", "Firefox", Firefox, "firefox", 2, true),
        mk(
            "Chromium · Default",
            "Chromium",
            Chromium,
            "chromium",
            1,
            true,
        ),
        mk(
            "Thorium · Default",
            "Thorium",
            Chromium,
            "chromium",
            1,
            false,
        ),
        mk(
            &format!("{}: profil-ev", crate::messages::custom_folder_label()),
            crate::messages::custom_folder_label(),
            Chromium,
            "chromium",
            1,
            false,
        ),
    ];
    let saved = list[0].auth.clone();
    let ago = |s: u64| SystemTime::now() - Duration::from_secs(s);
    let attempts = vec![
        (
            auth_key(&list[0].auth),
            Attempt {
                at: ago(125),
                result: ProbeResult::Ok,
            },
        ),
        (
            auth_key(&list[1].auth),
            Attempt {
                at: ago(65),
                result: ProbeResult::SignInRequired,
            },
        ),
    ];
    (list, attempts, saved)
}

/// The machine the Speech states pretend to run on.
fn fake_hardware(mode: Mode) -> crate::hardware::Hardware {
    use crate::hardware::{Gpu, Hardware, Vendor};
    if matches!(mode, Mode::SettingsSpeechWeak | Mode::FirstRunWeak) {
        return Hardware {
            gpu: None,
            ram_mb: Some(8192),
        };
    }
    Hardware {
        gpu: Some(Gpu {
            name: "NVIDIA GeForce RTX 2070".to_string(),
            vram_mb: 8192,
            vendor: Vendor::Nvidia,
        }),
        ram_mb: Some(32768),
    }
}

/// One installed speech model in a scratch folder, so the page never reads
/// the real models folder.
fn seed_models(scratch: &std::path::Path, page: &mut SettingsScreen) {
    let dir = scratch.join("models");
    std::fs::create_dir_all(&dir).expect("models dir");
    let info = crate::asr::model::lookup("large-v3-turbo-q5_0").expect("catalog model");
    std::fs::File::create(dir.join(info.file)).expect("model file");
    page.models_dir = dir;
}

/// A 214 MB cache folder (a sparse file: only its size matters).
fn seed_cache(dir: &std::path::Path) {
    std::fs::create_dir_all(dir).expect("cache dir");
    let f = std::fs::File::create(dir.join("videos.bin")).expect("cache file");
    f.set_len(214 * 1024 * 1024).expect("size");
}

/// What the delete-all dialog lists (no real folder is read).
fn wipe_items(root: &std::path::Path) -> Vec<crate::uninstall::Item> {
    [
        ("cache", 214 * 1024 * 1024),
        ("models", 1_610_612_736),
        ("config", 4096),
        ("desktop entry", 180),
        ("systemd unit", 230),
    ]
    .into_iter()
    .map(|(label, bytes)| crate::uninstall::Item {
        label,
        path: root.join("chevren").join(label),
        bytes,
    })
    .collect()
}

/// Request counts: 88 today for the first key, none for the second.
fn settings_usage() -> crate::usage::UsageReport {
    use crate::translate::limit::key_hash;
    let mut r = fake_usage();
    r.models.clear();
    r.models.push(crate::usage::ModelUsage {
        engine: "gemini".into(),
        profile: "cloud".into(),
        model: "gemini-3.5-flash-lite".into(),
        key: key_hash(SNAP_KEYS[0]),
        used: Some(88),
        rpd: Some(500),
        rpm: Some(15),
        remaining: Some(412),
        exhausted: false,
        quality: None,
    });
    r
}

#[test]
#[ignore = "needs a GPU/Vulkan adapter; run explicitly"]
fn ui_snapshots() {
    let dir = std::path::PathBuf::from(
        std::env::var("CHEVREN_SNAP_DIR").expect("set CHEVREN_SNAP_DIR to an absolute directory"),
    );
    std::fs::create_dir_all(&dir).expect("create snapshot dir");
    // Settings read and write beside this path; keep it away from the real one.
    let scratch =
        std::env::temp_dir().join(format!("chevren-snap-settings-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).expect("scratch dir");
    // Every state is drawn in Turkish (the plain name) and in English (`-en`).
    for (lang, suffix) in [(crate::i18n::Lang::Tr, ""), (crate::i18n::Lang::En, "-en")] {
        crate::i18n::set_lang(lang);
        for (stem, mode) in STATES {
            // The two states with lower content also get a tall narrow window.
            let tall = matches!(mode, Mode::FirstRunPullFailed | Mode::FirstRunPulling);
            let sizes = WIDTHS.iter().copied().chain(tall.then_some((700, 1500)));
            for (w, h) in sizes {
                let tag = if h == 1500 {
                    "700tall".to_string()
                } else {
                    w.to_string()
                };
                let name = format!("{stem}-{tag}{suffix}.png");
                let tokens = if mode == Mode::Alpha60 {
                    theme::Tokens::dark().with_bg_alpha(0.6)
                } else {
                    theme::Tokens::for_mode(mode != Mode::SettingsLookLight)
                };
                let (mut rows, mut jobs) = if mode == Mode::Jobs {
                    job_rows()
                } else {
                    rows()
                };
                if mode == Mode::Empty || mode == Mode::Loading {
                    rows.clear();
                    jobs.clear();
                }
                let scratch = scratch.clone();
                let mut launcher: Option<Launcher> = None;
                let mut settings: Option<SettingsScreen> = None;
                let mut first_run: Option<FirstRun> = first_run_page(mode);
                let mut downloads = if mode == Mode::FirstRunPulling {
                    Downloads::preset_pull("gemma4:e4b", 420)
                } else {
                    Downloads::default()
                };
                let mut installed = false;
                let mut shell_state = ShellState::default();
                let mut harness = Harness::builder()
                    .with_size(egui::vec2(w as f32, h as f32))
                    .with_pixels_per_point(1.0)
                    .wgpu()
                    .build_ui(move |ui| {
                        // The app installs theme and fonts before its first frame;
                        // here frame 0 does it and the next ones draw.
                        if !installed {
                            installed = true;
                            theme::install(ui.ctx(), &tokens, mode != Mode::SettingsLookLight);
                            ui.ctx().request_repaint();
                            return;
                        }
                        let l = launcher.get_or_insert_with(|| {
                            let thumbs: HashMap<_, _> = rows
                                .iter()
                                .enumerate()
                                .map(|(i, r)| {
                                    let tex = ui.ctx().load_texture(
                                        format!("snap-{}", r.id),
                                        placeholder(i as u8 + 1),
                                        Default::default(),
                                    );
                                    (r.id.clone(), Some(tex))
                                })
                                .collect();
                            let state = if mode == Mode::Loading {
                                ListState::Loading
                            } else {
                                ListState::Ready
                            };
                            let mut l =
                                Launcher::for_snapshot(rows.clone(), thumbs, HashMap::new(), state);
                            l.seen_jobs_for_snapshot(&jobs);
                            match mode {
                                Mode::Menu => l.menu_for = Some("bbbbbbbbbbb".to_string()),
                                Mode::WatchOptions => {
                                    l.watch_open = true;
                                    l.set_clipboard_for_snapshot("rWqTvYb1mZk");
                                }
                                Mode::Delete => {
                                    l.confirm_delete = Some(DeleteAsk::for_row(&rows[1]));
                                }
                                _ => {}
                            }
                            l
                        });
                        let ctx = ui.ctx().clone();
                        if mode == Mode::Alpha60 {
                            checkerboard(&ctx);
                        }
                        // Like app.rs: the shell's sidebar, then a CentralPanel
                        // with the bg fill and no margin.
                        let quota = Some(QuotaSummary {
                            model: "Gemini 2.5 Flash-Lite".to_string(),
                            left: Some(412),
                            total: Some(500),
                        });
                        shell_state.route = match mode {
                            Mode::Jobs => shell::Route::Jobs,
                            Mode::Quota => shell::Route::Quota,
                            m if settings_section(m).is_some() => shell::Route::Settings,
                            _ => shell::Route::Library,
                        };
                        if first_run.is_none() {
                            shell::show(&ctx, &tokens, &mut shell_state, 2, quota);
                        }
                        let panel = || {
                            egui::CentralPanel::default().frame(egui::Frame::new().fill(tokens.bg))
                        };
                        match mode {
                            _ if first_run.is_some() => {
                                let probe = HardwareProbe::fixed(fake_hardware(mode));
                                let path = scratch.join("app.toml");
                                panel().show(&ctx, |ui| {
                                    if let Some(f) = &mut first_run {
                                        f.show(ui, &tokens, &path, &probe, &mut downloads);
                                    }
                                });
                            }
                            Mode::Jobs => {
                                panel().show(&ctx, |ui| {
                                    let env = jobs::Env {
                                        jobs: &jobs,
                                        model: Some("Gemini 2.5 Flash-Lite"),
                                    };
                                    jobs::show(l, ui, &tokens, &env);
                                });
                            }
                            Mode::Quota => {
                                let usage = fake_usage();
                                panel().show(&ctx, |ui| quota::show(ui, &tokens, Some(&usage)));
                            }
                            m if settings_section(m).is_some() => {
                                let page = settings.get_or_insert_with(|| {
                                    seed_settings(&scratch);
                                    let mut s = SettingsScreen::new(
                                        scratch.join("config.toml"),
                                        scratch.join("cache"),
                                    );
                                    s.entered();
                                    s.ollama = Ollama::Found(vec![
                                        "gemma4:e4b".to_string(),
                                        "qwen3:8b".to_string(),
                                        "translategemma:4b".to_string(),
                                    ]);
                                    if let Some(sec) = settings_section(mode) {
                                        s.section = sec;
                                    }
                                    if matches!(
                                        mode,
                                        Mode::SettingsSpeech | Mode::SettingsSpeechWeak
                                    ) {
                                        seed_models(&scratch, &mut s);
                                    }
                                    if mode == Mode::SettingsYoutube {
                                        let (list, attempts, saved) = fake_youtube();
                                        s.app.youtube = saved.clone();
                                        s.yt = YoutubeForm::preset(list, attempts, &saved);
                                        s.yt.folder_err =
                                            Some(crate::messages::err_profile_dir_unknown());
                                    }
                                    if mode == Mode::SettingsCache {
                                        seed_cache(&scratch.join("cache"));
                                    }
                                    if mode == Mode::SettingsAdvancedDelete {
                                        s.wipe_for_snapshot(wipe_items(&scratch));
                                    }
                                    s
                                });
                                let usage = settings_usage();
                                let probe = HardwareProbe::fixed(fake_hardware(mode));
                                panel().show(&ctx, |ui| {
                                    let mut sc = SettingsCtx {
                                        downloads: &mut downloads,
                                        usage: Some(&usage),
                                        hardware: &probe,
                                    };
                                    page.show(ui, &tokens, &mut sc);
                                });
                            }
                            _ => {
                                panel().show(&ctx, |ui| {
                                    let langs = (None, None);
                                    let default_dir = ("en".to_string(), "tr".to_string());
                                    let env = Env {
                                        jobs: &jobs,
                                        can_play: true,
                                        langs: &langs,
                                        default_dir: &default_dir,
                                    };
                                    library::show(l, ui, &tokens, &env);
                                });
                            }
                        }
                    });
                harness.run_steps(8);
                let img = harness.render().expect("render");
                img.save(dir.join(&name)).expect("save png");
            }
        }
    }
    let _ = std::fs::remove_dir_all(&scratch);
}
