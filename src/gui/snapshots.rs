//! Headless PNG snapshots of the library screen (feature `ui-snapshots`).
//! Run with `CHEVREN_SNAP_DIR=/abs/dir cargo test --features ui-snapshots
//! ui_snapshots -- --ignored`. Real launcher drawing, real theme and fonts,
//! fixed fake rows; no session, network or mpv.

use std::collections::{BTreeMap, HashMap};

use eframe::egui::{self, Color32, ColorImage};
use egui_kittest::Harness;

use super::launcher::{DeleteAsk, Launcher, ListState};
use super::screens::library::{self, Env};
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
}

const SIZES: [(u32, u32, &str, Mode); 10] = [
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
        let (mut rows, mut jobs) = rows();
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
                shell::show(&ctx, &tokens, &mut shell_state, 2, quota);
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
