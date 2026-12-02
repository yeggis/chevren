//! Headless PNG snapshots of the library screen (feature `ui-snapshots`).
//! Run with `CHEVREN_SNAP_DIR=/abs/dir cargo test --features ui-snapshots
//! ui_snapshots -- --ignored`. Real launcher drawing, real theme and fonts,
//! fixed fake rows; no session, network or mpv.

use std::collections::{BTreeMap, HashMap};

use eframe::egui::{self, Color32, ColorImage};
use egui_kittest::Harness;

use super::launcher::{DeleteAsk, Launcher, ListState};
use super::screens::library::{self, Env};
use super::screens::{jobs, quota};
use super::session::JobView;
use super::shell::{self, QuotaSummary, ShellState};
use super::theme;
use crate::cache::{JobState, Listing, Meta};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Full,
    Empty,
    Loading,
    /// A card's `⋯` menu open (Task 8).
    CardMenu,
    /// The İzle ⌄ menu open, with a clipboard offer.
    WatchMenu,
    /// The per-language delete dialog.
    DeleteDialog,
    /// The İşler page with fake jobs.
    Jobs,
    /// The Kota page with fake usage.
    Quota,
}

const SIZES: [(u32, u32, &str, Mode); 16] = [
    (1900, 1080, "jobs-1900.png", Mode::Jobs),
    (1100, 900, "jobs-1100.png", Mode::Jobs),
    (700, 900, "jobs-700.png", Mode::Jobs),
    (1900, 1080, "quota-1900.png", Mode::Quota),
    (1100, 760, "quota-1100.png", Mode::Quota),
    (700, 1100, "quota-700.png", Mode::Quota),
    (1100, 760, "menu-card-1100.png", Mode::CardMenu),
    (1100, 760, "watch-menu-1100.png", Mode::WatchMenu),
    (700, 760, "watch-menu-700.png", Mode::WatchMenu),
    (1100, 760, "delete-dialog-1100.png", Mode::DeleteDialog),
    (700, 760, "delete-dialog-700.png", Mode::DeleteDialog),
    (1900, 1100, "library-1900.png", Mode::Full),
    (1100, 900, "library-1100.png", Mode::Full),
    (700, 900, "library-700.png", Mode::Full),
    (1100, 760, "library-1100-empty.png", Mode::Empty),
    (1100, 760, "library-1100-loading.png", Mode::Loading),
];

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
            Some(crate::messages::ERR_YT_SIGN_IN),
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
    ];
    let mut rows = rows;
    let chans: [(&str, Option<&str>); 7] = [
        ("Veritasium", Some("UCHnyfMqiRRG1u-2MsSQLbXA")),
        ("TED", Some("UCAuUUnT6oDeKwE6v1NGQxug")),
        ("Ben Eater", Some("UCS0N5baNlQWJCUrhCEo8WlA")),
        ("Kings and Generals", None),
        ("", None),
        ("Tsoding Daily", Some("UCrqM0Ym_NbK1fqeQG2VIohg")),
        ("Business Insider", Some("UCIALMKvObZNtJ6AmdCLP7Lg")),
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

#[test]
#[ignore = "needs a GPU/Vulkan adapter; run explicitly"]
fn ui_snapshots() {
    let dir = std::path::PathBuf::from(
        std::env::var("CHEVREN_SNAP_DIR").expect("set CHEVREN_SNAP_DIR to an absolute directory"),
    );
    std::fs::create_dir_all(&dir).expect("create snapshot dir");
    let tokens = theme::Tokens::for_mode(true);
    for (w, h, name, mode) in SIZES {
        let (mut rows, mut jobs) = if mode == Mode::Jobs {
            job_rows()
        } else {
            rows()
        };
        if mode == Mode::Empty || mode == Mode::Loading {
            rows.clear();
            jobs.clear();
        }
        let mut launcher: Option<Launcher> = None;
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
                    theme::install(ui.ctx(), &tokens, true);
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
                    let mut l = Launcher::for_snapshot(rows.clone(), thumbs, HashMap::new(), state);
                    match mode {
                        Mode::CardMenu => l.menu_for = Some("bbbbbbbbbbb".to_string()),
                        Mode::WatchMenu => {
                            l.watch_open = true;
                            l.set_clipboard_for_snapshot("rWqTvYb1mZk");
                        }
                        Mode::DeleteDialog => {
                            l.confirm_delete = Some(DeleteAsk::for_row(&rows[1]));
                        }
                        _ => {}
                    }
                    l
                });
                // Like app.rs: the shell's sidebar, then a CentralPanel with
                // the bg fill and no margin.
                let ctx = ui.ctx().clone();
                let quota = Some(QuotaSummary {
                    model: "Gemini 2.5 Flash-Lite".to_string(),
                    left: Some(412),
                    total: Some(500),
                });
                shell_state.route = match mode {
                    Mode::Jobs => shell::Route::Jobs,
                    Mode::Quota => shell::Route::Quota,
                    _ => shell::Route::Library,
                };
                shell::show(&ctx, &tokens, &mut shell_state, 2, quota);
                if mode == Mode::Jobs {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().fill(tokens.bg))
                        .show(&ctx, |ui| {
                            let env = jobs::Env {
                                jobs: &jobs,
                                model: Some("Gemini 2.5 Flash-Lite"),
                            };
                            jobs::show(l, ui, &tokens, &env);
                        });
                    return;
                }
                if mode == Mode::Quota {
                    let usage = fake_usage();
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().fill(tokens.bg))
                        .show(&ctx, |ui| quota::show(ui, &tokens, Some(&usage)));
                    return;
                }
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(tokens.bg))
                    .show(&ctx, |ui| {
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
            });
        if matches!(mode, Mode::CardMenu | Mode::WatchMenu | Mode::DeleteDialog) {
            harness.run_steps(8);
        } else {
            harness.run();
        }
        let img = harness.render().expect("render");
        img.save(dir.join(name)).expect("save png");
    }
}
