//! Speech recognition and the hardware box (figma 13-2): what this computer
//! has, which local translation and speech models suit it, and the downloads.
//! Nothing is downloaded without a click. Translation models come through
//! Ollama's own `/api/pull`; speech models through the existing downloader.
//! The hardware scan runs once in the background at start (`HardwareProbe`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use eframe::egui::{
    self, Align, CornerRadius, Layout, Margin, Rect, RichText, Sense, Stroke, UiBuilder, pos2, vec2,
};
use egui_phosphor::regular as ph;

use super::logic::{
    Downloads, add_ollama_model, is_ollama_for, lock_is_live, partial_bytes, partial_fraction,
    quality_label,
};
use super::{
    Ollama, SettingsCtx, SettingsScreen, SettingsSection, card, card_header, card_pad, medium,
    regular, tip,
};
use crate::asr::model::{self, ModelInfo};
use crate::config::EngineKind;
use crate::gui::launcher;
use crate::gui::text;
use crate::gui::theme::Tokens;
use crate::gui::ui::{Btn, BtnKind, IconBtn, TagKind, Tip, mix, radio, tag_chip};
use crate::hardware::{self, CatalogModel, Gpu, Hardware, Tier, same_model};
use crate::i18n::{Lang, lang};
use crate::model_quality;

/// The machine's hardware, scanned off the UI thread. The window starts the
/// scan once; "Yeniden tara" starts another.
#[derive(Clone, Default)]
pub struct HardwareProbe {
    shared: Arc<Mutex<Option<Hardware>>>,
    scanning: Arc<AtomicBool>,
}

impl HardwareProbe {
    /// Starts the first scan.
    pub fn start(ctx: &egui::Context) -> Self {
        let p = Self::default();
        p.rescan(ctx);
        p
    }

    /// A finished result without any scan (snapshots, tests).
    pub fn fixed(hw: Hardware) -> Self {
        let p = Self::default();
        if let Ok(mut g) = p.shared.lock() {
            *g = Some(hw);
        }
        p
    }

    /// Scans again; does nothing while a scan is running.
    pub fn rescan(&self, ctx: &egui::Context) {
        if self.scanning.swap(true, Ordering::SeqCst) {
            return;
        }
        let (shared, scanning, ctx) = (self.shared.clone(), self.scanning.clone(), ctx.clone());
        /// Clears the flag even if the scan panics.
        struct Done(Arc<AtomicBool>);
        impl Drop for Done {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        std::thread::spawn(move || {
            let _done = Done(scanning);
            let hw = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map(|rt| rt.block_on(hardware::detect()))
                .unwrap_or_default();
            if let Ok(mut g) = shared.lock() {
                *g = Some(hw);
            }
            drop(_done);
            ctx.request_repaint();
        });
    }

    /// The last result; `None` until the first scan ends.
    pub fn get(&self) -> Option<Hardware> {
        self.shared.lock().ok().and_then(|g| g.clone())
    }

    pub fn scanning(&self) -> bool {
        self.scanning.load(Ordering::SeqCst)
    }
}

// ---------------------------------------------------------------------------
// Pure helpers (unit tested)
// ---------------------------------------------------------------------------

/// MiB to whole GB the way a card or a shop label says it (8188 MiB is "8 GB").
pub(super) fn gb(mb: u64) -> u64 {
    (mb + 512) / 1024
}

/// The card's name, with the placeholders the detection uses when sysfs gives
/// no model name ("AMD GPU") shown in the interface language.
fn gpu_name(g: &Gpu) -> String {
    let t = text::tx();
    match g.name.as_str() {
        "NVIDIA GPU" => t.hw_gpu_nvidia,
        "AMD GPU" => t.hw_gpu_amd,
        "Intel GPU" => t.hw_gpu_intel,
        "GPU" => t.hw_gpu_other,
        other => return other.to_string(),
    }
    .to_string()
}

/// "Bilgisayarın: NVIDIA GeForce RTX 2070 · 8 GB ekran belleği · 32 GB bellek".
pub fn hardware_line(hw: &Hardware) -> String {
    let (lead, vram, ram, none) = match lang() {
        Lang::Tr => (
            "Bilgisayarın:",
            "ekran belleği",
            "bellek",
            "ekran kartı bulunamadı",
        ),
        Lang::En => (
            "Your computer:",
            "video memory",
            "memory",
            "no graphics card found",
        ),
    };
    let mut parts = Vec::new();
    match &hw.gpu {
        Some(g) => {
            parts.push(gpu_name(g));
            parts.push(format!("{} GB {vram}", gb(g.vram_mb)));
        }
        None => parts.push(none.to_string()),
    }
    if let Some(r) = hw.ram_mb {
        parts.push(format!("{} GB {ram}", gb(r)));
    }
    format!("{lead} {}", parts.join(" · "))
}

/// Speech recognition and local translation take turns up to this much video
/// memory (the 8 GB rule).
const SHARED_VRAM_MB: u64 = 8192;
/// Under this (or no card at all) local models are not a good way.
const WEAK_VRAM_MB: u64 = 4096;

pub fn shares_vram(hw: &Hardware) -> bool {
    hw.gpu.as_ref().is_some_and(|g| g.vram_mb <= SHARED_VRAM_MB)
}

/// No graphics card, or under 4 GB of video memory.
pub fn weak_hardware(hw: &Hardware) -> bool {
    hw.gpu.as_ref().is_none_or(|g| g.vram_mb < WEAK_VRAM_MB)
}

/// "3,2 GB" / "574 MB" (decimal units, as the download sites say them).
pub fn size_label(mb: u64) -> String {
    let bytes = mb as f64 * 1_048_576.0;
    let s = if bytes >= 1e9 {
        format!("{:.1} GB", bytes / 1e9)
    } else {
        format!("{:.0} MB", bytes / 1e6)
    };
    crate::i18n::decimal_mark(s)
}

/// The one-line note under a model's name.
fn row_note(m: &CatalogModel, tier: Tier, hw: &Hardware) -> String {
    let t = text::tx();
    let has_gpu = hw.gpu.is_some();
    match tier {
        Tier::Weak => t.hw_note_weak.to_string(),
        Tier::Recommended if has_gpu => t.hw_note_recommended.to_string(),
        Tier::Recommended => t.hw_note_cpu_best.to_string(),
        Tier::Demanding => match lang() {
            Lang::Tr => format!(
                "ekran belleğine sığmaz (~{} GB gerekir); işlemciye taşar ve çok yavaşlar",
                gb(m.need_vram_mb)
            ),
            Lang::En => format!(
                "does not fit video memory (needs ~{} GB); spills to the processor and is very slow",
                gb(m.need_vram_mb)
            ),
        },
        Tier::Other if has_gpu => t.hw_note_fits.to_string(),
        Tier::Other => t.hw_note_cpu.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Row
// ---------------------------------------------------------------------------

const ROW_MIN_H: f32 = 72.0;
/// Room kept at the right for the row's button; the note wraps before it.
const RIGHT_RESERVE: f32 = 180.0;

struct Row<'a> {
    name: &'a str,
    chips: Vec<(TagKind, String)>,
    sub: String,
    selected: bool,
    radio_enabled: bool,
    radio_tip: Tip,
    /// A download in progress (0..=1): drawn as a thin bar at the row's foot.
    progress: Option<f32>,
    has_right: bool,
    last: bool,
}

/// One model row: radio, name with its tags, a (wrapping) note, and `right`
/// at the right edge. `true` when the radio was clicked.
fn model_row(ui: &mut egui::Ui, t: &Tokens, row: &Row, right: impl FnOnce(&mut egui::Ui)) -> bool {
    let w = ui.available_width();
    let text_left = 52.0;
    let reserve = if row.has_right { RIGHT_RESERVE } else { 0.0 };
    let wrap_w = (w - text_left - 20.0 - reserve).max(80.0);
    let sub = ui.fonts(|f| f.layout(row.sub.clone(), regular(13.0), t.text2, wrap_w));
    let tag_h = crate::gui::ui::chip::TAG_H;
    let h = ROW_MIN_H.max(16.0 + tag_h + 2.0 + sub.size().y + 16.0);
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    if row.selected {
        let r = if row.last {
            CornerRadius {
                nw: 0,
                ne: 0,
                sw: 15,
                se: 15,
            }
        } else {
            CornerRadius::ZERO
        };
        ui.painter().rect_filled(rect, r, t.accent_c);
    }
    ui.painter()
        .hline(rect.x_range(), rect.top(), Stroke::new(1.0_f32, t.line));
    // The pieces are children that do not move the parent's cursor: the row
    // was allocated above and the next one must start under it.
    let mut right_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_max(
                pos2(rect.left() + 60.0, rect.top()),
                pos2(rect.right() - 20.0, rect.bottom()),
            ))
            .layout(Layout::right_to_left(Align::Center)),
    );
    right_ui.spacing_mut().item_spacing.x = 8.0;
    right(&mut right_ui);
    let mut radio_ui = ui.new_child(UiBuilder::new().max_rect(Rect::from_center_size(
        pos2(rect.left() + 30.0, rect.center().y),
        vec2(20.0, 20.0),
    )));
    let clicked = radio(
        &mut radio_ui,
        t,
        row.selected,
        row.radio_enabled,
        row.radio_tip.clone(),
    )
    .clicked();
    let total = tag_h + 2.0 + sub.size().y;
    let y = rect.center().y - total / 2.0;
    let title_rect = Rect::from_min_size(pos2(rect.left() + text_left, y), vec2(wrap_w, tag_h));
    let mut title_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(title_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    title_ui.shrink_clip_rect(title_rect);
    title_ui.spacing_mut().item_spacing.x = 8.0;
    title_ui.add(
        egui::Label::new(RichText::new(row.name).font(medium(14.0)).color(t.text))
            .wrap_mode(egui::TextWrapMode::Extend),
    );
    for (kind, label) in &row.chips {
        tag_chip(&mut title_ui, t, *kind, label);
    }
    ui.painter()
        .galley(pos2(rect.left() + text_left, y + tag_h + 2.0), sub, t.text2);
    if let Some(f) = row.progress {
        let track = Rect::from_min_max(
            pos2(rect.left() + text_left, rect.bottom() - 7.0),
            pos2(rect.right() - 20.0, rect.bottom() - 4.0),
        );
        let p = ui.painter();
        p.rect_filled(track, CornerRadius::same(2), t.line);
        let fw = track.width() * f.clamp(0.0, 1.0);
        if fw > 0.0 {
            p.rect_filled(
                Rect::from_min_size(track.min, vec2(fw.max(3.0), track.height())),
                CornerRadius::same(2),
                t.accent,
            );
        }
    }
    clicked
}

/// What a row's button asked for.
enum Act {
    SelectOllama(&'static str),
    Pull(&'static str),
    CancelPull,
    SelectSpeech(&'static str),
    SpeechDownload(&'static ModelInfo),
    SpeechCancel,
    SpeechDelete(&'static ModelInfo),
}

fn tier_chip(tier: Tier) -> Option<(TagKind, String)> {
    let t = text::tx();
    match tier {
        Tier::Recommended => Some((TagKind::Accent, t.hw_tier_recommended.to_string())),
        Tier::Demanding => Some((TagKind::Danger, t.hw_tier_demanding.to_string())),
        Tier::Weak => Some((TagKind::Neutral, t.hw_tier_weak.to_string())),
        Tier::Other => None,
    }
}

fn pct(f: f32) -> u32 {
    (f.clamp(0.0, 1.0) * 100.0) as u32
}

impl SettingsScreen {
    pub(super) fn speech(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        t: &Tokens,
        sc: &mut SettingsCtx,
    ) {
        if matches!(self.ollama, Ollama::Idle) {
            self.probe_ollama(ctx);
        }
        let scanned = sc.hardware.get();
        let hw = scanned.clone().unwrap_or_default();
        let mut act = None;
        self.hardware_box(ui, ctx, t, sc.hardware, scanned.as_ref());
        // The advice comes before the lists it is about.
        if scanned.as_ref().is_some_and(weak_hardware) {
            self.weak_box(ui, t, &mut act);
        }
        self.translate_card(ui, t, &hw, scanned.is_some(), sc.downloads, &mut act);
        self.speech_card(ui, t, &hw, scanned.is_some(), sc.downloads, &mut act);
        self.apply(ctx, act, sc.downloads);
    }

    fn apply(&mut self, ctx: &egui::Context, act: Option<Act>, dl: &mut Downloads) {
        let Some(act) = act else { return };
        match act {
            Act::SelectOllama(name) => {
                let root = self.url.trim().trim_end_matches('/').to_string();
                self.edit_engines(|e| add_ollama_model(e, &root, name));
            }
            Act::Pull(name) => {
                self.note = None;
                let root = self.url.trim().trim_end_matches('/').to_string();
                dl.start_pull(ctx, &root, name);
            }
            Act::CancelPull => dl.cancel_pull(),
            Act::SelectSpeech(name) => {
                self.update(|s| {
                    s.whisper_model = Some(name.to_string());
                    Ok(())
                });
            }
            Act::SpeechDownload(info) => {
                self.note = None;
                dl.start(ctx, info.name);
            }
            Act::SpeechCancel => dl.cancel(),
            Act::SpeechDelete(info) => self.confirm_model = Some(info),
        }
    }

    /// The accent box: what this computer has and why the choices below.
    fn hardware_box(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        t: &Tokens,
        probe: &HardwareProbe,
        hw: Option<&Hardware>,
    ) {
        let tx = text::tx();
        let (title, note) = match hw {
            None => (tx.hw_scanning.to_string(), String::new()),
            Some(h) => {
                let note = if h.gpu.is_none() {
                    tx.hw_unknown_note.to_string()
                } else if shares_vram(h) {
                    format!("{} {}", tx.hw_found_note, tx.hw_shared_note)
                } else {
                    tx.hw_found_note.to_string()
                };
                (hardware_line(h), note)
            }
        };
        let scanning = probe.scanning();
        let mut rescan = false;
        egui::Frame::new()
            .fill(t.accent_c)
            .stroke(Stroke::new(1.0_f32, mix(t.accent_c, t.accent, 0.55)))
            .corner_radius(16)
            .inner_margin(Margin::symmetric(20, 20))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                note_row(ui, t, &title, &note, 170.0, |ui| {
                    let mut tp = tip(tx.hw_rescan, tx.hw_rescan_tip);
                    if scanning {
                        tp = tp.disabled(tx.hw_scanning_tip.to_string());
                    }
                    rescan = Btn::new(tx.hw_rescan, tp)
                        .icon(ph::ARROWS_CLOCKWISE)
                        .enabled(!scanning)
                        .show(ui, t)
                        .clicked();
                });
            });
        ui.add_space(16.0);
        if rescan {
            probe.rescan(ctx);
        }
    }

    fn translate_card(
        &mut self,
        ui: &mut egui::Ui,
        t: &Tokens,
        hw: &Hardware,
        scanned: bool,
        dl: &Downloads,
        act: &mut Option<Act>,
    ) {
        let tx = text::tx();
        let locked = self.is_locked();
        let root = self.url.trim().trim_end_matches('/').to_string();
        let installed: Vec<String> = match &self.ollama {
            Ollama::Found(v) => v.clone(),
            _ => Vec::new(),
        };
        let found = matches!(self.ollama, Ollama::Found(_));
        let checking = matches!(self.ollama, Ollama::Checking(_) | Ollama::Idle);
        let (from, to) = (self.cfg.source_lang.clone(), self.cfg.target_lang.clone());
        let rows = hardware::translation_tiers(hw, &from, &to);
        let pulling = dl.pulling().map(|(n, f)| (n.to_string(), f));
        // Without a scan result nothing is judged yet.
        let tier_of = |tier: Tier| if scanned { tier } else { Tier::Other };
        card(ui, t, |ui| {
            card_header(ui, t, tx.hw_translate_title, tx.hw_translate_help);
            let n = rows.len();
            for (i, (m, tier)) in rows.into_iter().enumerate() {
                let tier = tier_of(tier);
                let name: &'static str = m.name.as_str();
                let used = self.cfg.engines.iter().any(|e| {
                    is_ollama_for(e, &root) && e.models.iter().any(|x| same_model(x, name))
                });
                let inst = installed.iter().any(|x| same_model(x, name));
                let this_pull = pulling.as_ref().filter(|(n, _)| n == name).map(|(_, f)| *f);
                let measured = quality_label(EngineKind::OpenaiCompat, name, &from, &to);
                let mut chips = Vec::new();
                chips.extend(tier_chip(tier));
                if measured.is_none() {
                    chips.push((TagKind::Neutral, tx.set_unmeasured.to_string()));
                }
                if inst {
                    chips.push((TagKind::Neutral, tx.set_speech_installed.to_string()));
                }
                let sub = match this_pull {
                    Some(f) => text::set_downloading(pct(f)),
                    None => {
                        let mut s =
                            format!("{} · {}", size_label(m.size_mb), row_note(m, tier, hw));
                        if let Some(q) = &measured {
                            s = format!("{s} · {q}");
                        }
                        s
                    }
                };
                let radio_tip = if used {
                    tip(name, tx.hw_tip_radio_ollama_on)
                } else if locked {
                    tip(name, tx.hw_tip_radio_ollama).disabled(tx.hw_tip_radio_locked.to_string())
                } else if !inst {
                    tip(name, tx.hw_tip_radio_ollama)
                        .disabled(tx.hw_tip_radio_needs_install.to_string())
                } else {
                    tip(name, tx.hw_tip_radio_ollama)
                };
                let row = Row {
                    name,
                    chips,
                    sub,
                    selected: used,
                    radio_enabled: inst && !used && !locked,
                    radio_tip,
                    progress: this_pull,
                    has_right: !inst || this_pull.is_some(),
                    last: i + 1 == n,
                };
                let mut want = None;
                let clicked = model_row(ui, t, &row, |ui| {
                    if this_pull.is_some() {
                        let tp = tip(tx.cancel, tx.hw_tip_pull_cancel);
                        if Btn::new(tx.set_cancel_download, tp).show(ui, t).clicked() {
                            want = Some(Act::CancelPull);
                        }
                    } else if !inst {
                        let demanding = tier == Tier::Demanding;
                        let label = if demanding {
                            tx.hw_pull_anyway.to_string()
                        } else {
                            format!("{} · {}", tx.hw_pull, size_label(m.size_mb))
                        };
                        let base = if demanding {
                            tx.hw_tip_pull_anyway
                        } else {
                            tx.hw_tip_pull
                        };
                        let mut tp = tip(name, base);
                        let why = if pulling.is_some() {
                            Some(tx.hw_other_download)
                        } else if checking {
                            Some(tx.hw_ollama_checking)
                        } else if !found {
                            Some(tx.hw_ollama_missing)
                        } else {
                            None
                        };
                        if let Some(w) = why {
                            tp = tp.disabled(w.to_string());
                        }
                        let kind = BtnKind::Secondary;
                        if Btn::new(&label, tp)
                            .kind(kind)
                            .enabled(why.is_none())
                            .show(ui, t)
                            .clicked()
                        {
                            want = Some(Act::Pull(name));
                        }
                    }
                });
                if clicked {
                    want = Some(Act::SelectOllama(name));
                }
                if want.is_some() {
                    *act = want;
                }
            }
        });
    }

    fn speech_card(
        &mut self,
        ui: &mut egui::Ui,
        t: &Tokens,
        hw: &Hardware,
        scanned: bool,
        dl: &Downloads,
        act: &mut Option<Act>,
    ) {
        let tx = text::tx();
        let in_use = self.cfg.whisper.model.clone();
        let dir = self.models_dir.clone();
        let rows = hardware::tiers(hw, hardware::Source::Whisper, model_quality::table());
        let busy = dl.active();
        card(ui, t, |ui| {
            card_header(ui, t, tx.hw_speech_title, tx.hw_speech_help);
            for (m, tier) in rows {
                // Without a scan result nothing is judged yet (as the
                // translation card), or a GPU machine would first read "no GPU".
                let tier = if scanned { tier } else { Tier::Other };
                let Ok(info) = model::lookup(&m.name) else {
                    continue;
                };
                let name: &'static str = info.name;
                let inst = model::is_installed_in(&dir, info);
                let elsewhere = !inst && busy.is_none() && lock_is_live(&dir, info);
                let downloading = busy == Some(name);
                let frac = (downloading || elsewhere)
                    .then(|| partial_fraction(partial_bytes(&dir, info), info.size));
                let selected = in_use == name;
                let mut chips = Vec::new();
                chips.extend(tier_chip(tier));
                if inst {
                    chips.push((TagKind::Neutral, tx.set_speech_installed.to_string()));
                }
                let sub = match frac {
                    Some(f) => text::set_downloading(pct(f)),
                    None => format!("{} · {}", size_label(m.size_mb), row_note(m, tier, hw)),
                };
                let radio_tip = if selected {
                    tip(name, tx.hw_tip_radio_speech_on)
                } else {
                    tip(name, tx.hw_tip_radio_speech)
                };
                let row = Row {
                    name,
                    chips,
                    sub,
                    selected,
                    radio_enabled: !selected,
                    radio_tip,
                    progress: frac,
                    has_right: true,
                    last: false,
                };
                let mut want = None;
                let clicked = model_row(ui, t, &row, |ui| {
                    if downloading {
                        let tp = tip(tx.cancel, tx.hw_tip_speech_cancel);
                        if Btn::new(tx.set_cancel_download, tp).show(ui, t).clicked() {
                            want = Some(Act::SpeechCancel);
                        }
                    } else if elsewhere {
                        ui.label(RichText::new(tx.set_downloading_elsewhere).color(t.text2));
                    } else if inst {
                        let tp = tip(tx.set_delete, tx.hw_tip_speech_del);
                        if IconBtn::new(ph::TRASH, tp).show(ui, t).clicked() {
                            want = Some(Act::SpeechDelete(info));
                        }
                    } else {
                        let label = format!("{} · {}", tx.hw_pull, size_label(m.size_mb));
                        let mut tp = tip(name, tx.hw_tip_speech_dl);
                        if busy.is_some() {
                            tp = tp.disabled(tx.hw_tip_speech_busy.to_string());
                        }
                        if Btn::new(&label, tp)
                            .enabled(busy.is_none())
                            .show(ui, t)
                            .clicked()
                        {
                            want = Some(Act::SpeechDownload(info));
                        }
                    }
                });
                if clicked {
                    want = Some(Act::SelectSpeech(name));
                }
                if want.is_some() {
                    *act = want;
                }
            }
            card_pad(ui, t, true, |ui| {
                let tp = tip(tx.hw_models_folder, tx.hw_tip_models_folder);
                if Btn::new(tx.hw_models_folder, tp)
                    .icon(ph::FOLDER_OPEN)
                    .show(ui, t)
                    .clicked()
                {
                    let _ = std::fs::create_dir_all(&self.models_dir);
                    if launcher::open_folder(&self.models_dir).is_err() {
                        self.say(tx.set_action_failed, true);
                    }
                }
            });
        });
    }

    /// Shown only on weak hardware: local models are not the way here. The
    /// speech model it recommends is only a suggestion: a click selects it
    /// (nothing is downloaded by that), and it says so while it is not the
    /// one in use.
    fn weak_box(&mut self, ui: &mut egui::Ui, t: &Tokens, act: &mut Option<Act>) {
        let tx = text::tx();
        let rec = hardware::tiers(
            &Hardware::default(),
            hardware::Source::Whisper,
            model_quality::table(),
        )
        .into_iter()
        .find(|(_, tier)| *tier == Tier::Recommended)
        .and_then(|(m, _)| model::lookup(&m.name).ok());
        let mut to_connections = false;
        card(ui, t, |ui| {
            card_header(ui, t, tx.hw_weak_title, tx.hw_weak_help);
            card_pad(ui, t, true, |ui| {
                note_row(
                    ui,
                    t,
                    tx.hw_weak_cloud,
                    tx.hw_weak_cloud_help,
                    150.0,
                    |ui| {
                        let tp = tip(tx.hw_weak_add_key, tx.hw_weak_add_key_tip);
                        to_connections = Btn::new(tx.hw_weak_add_key, tp)
                            .kind(BtnKind::Primary)
                            .show(ui, t)
                            .clicked();
                    },
                );
            });
            let Some(info) = rec else { return };
            let in_use = self.cfg.whisper.model == info.name;
            card_pad(ui, t, true, |ui| {
                let title = text::hw_weak_speech_title(info.name);
                note_row(ui, t, &title, tx.hw_weak_speech_help, 150.0, |ui| {
                    let (label, tip_text) = if in_use {
                        (tx.hw_weak_in_use, tx.hw_tip_radio_speech_on)
                    } else {
                        (tx.hw_weak_use, tx.hw_weak_use_tip)
                    };
                    let mut tp = tip(label, tip_text);
                    if in_use {
                        tp = tp.disabled(tx.hw_tip_radio_speech_on.to_string());
                    }
                    if Btn::new(label, tp).enabled(!in_use).show(ui, t).clicked() {
                        *act = Some(Act::SelectSpeech(info.name));
                    }
                });
            });
        });
        if to_connections {
            self.pick(SettingsSection::Connections);
        }
    }
}

/// Like `setting_row`, but the text takes all the width the control leaves
/// (`ctl_w` = the control's width, 0 for none) and a row with no control
/// reserves no height for one.
fn note_row(
    ui: &mut egui::Ui,
    t: &Tokens,
    title: &str,
    help: &str,
    ctl_w: f32,
    control: impl FnOnce(&mut egui::Ui),
) {
    let w = ui.available_width();
    let stacked = ui.ctx().screen_rect().width() < 900.0;
    let text_w = if stacked || ctl_w == 0.0 {
        w
    } else {
        (w - ctl_w - 16.0).max(120.0)
    };
    let g1 = ui.fonts(|f| f.layout_no_wrap(title.to_string(), medium(14.0), t.text));
    let g2 = ui.fonts(|f| {
        let mut job = egui::text::LayoutJob::single_section(
            help.to_string(),
            egui::TextFormat {
                font_id: regular(13.0),
                color: t.text2,
                line_height: Some(18.2),
                ..Default::default()
            },
        );
        job.wrap.max_width = text_w;
        f.layout_job(job)
    });
    let text_h = g1.size().y + 4.0 + g2.size().y;
    let y_of = |top: f32| (top, top + g1.size().y + 4.0);
    if stacked || ctl_w == 0.0 {
        let (rect, _) = ui.allocate_exact_size(vec2(w, text_h), Sense::hover());
        let (y1, y2) = y_of(rect.top());
        ui.painter().galley(pos2(rect.left(), y1), g1, t.text);
        ui.painter().galley(pos2(rect.left(), y2), g2, t.text2);
        if ctl_w > 0.0 {
            ui.add_space(10.0);
            ui.horizontal(|ui| control(ui));
        }
        return;
    }
    let row_h = text_h.max(36.0);
    let (rect, _) = ui.allocate_exact_size(vec2(w, row_h), Sense::hover());
    let (y1, y2) = y_of(rect.center().y - text_h / 2.0);
    ui.painter().galley(pos2(rect.left(), y1), g1, t.text);
    ui.painter().galley(pos2(rect.left(), y2), g2, t.text2);
    let ctl = Rect::from_min_max(
        pos2(rect.left() + text_w + 16.0, rect.top()),
        rect.right_bottom(),
    );
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(ctl)
            .layout(Layout::right_to_left(Align::Center)),
        control,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::Vendor;
    use crate::i18n::test_lock;

    fn gpu(name: &str, vram_mb: u64) -> Gpu {
        Gpu {
            name: name.into(),
            vram_mb,
            vendor: Vendor::Nvidia,
        }
    }

    fn hw(g: Option<Gpu>, ram: Option<u64>) -> Hardware {
        Hardware {
            gpu: g,
            ram_mb: ram,
        }
    }

    #[test]
    fn hardware_line_formats() {
        let h = hw(Some(gpu("NVIDIA GeForce RTX 2070", 8192)), Some(32768));
        {
            let _g = test_lock(Lang::Tr);
            assert_eq!(
                hardware_line(&h),
                "Bilgisayarın: NVIDIA GeForce RTX 2070 · 8 GB ekran belleği · 32 GB bellek"
            );
            assert_eq!(
                hardware_line(&hw(None, Some(15901))),
                "Bilgisayarın: ekran kartı bulunamadı · 16 GB bellek"
            );
        }
        let _g = test_lock(Lang::En);
        assert_eq!(
            hardware_line(&h),
            "Your computer: NVIDIA GeForce RTX 2070 · 8 GB video memory · 32 GB memory"
        );
        // nvidia-smi reports a little under the marketed size.
        assert!(hardware_line(&hw(Some(gpu("X", 8188)), None)).ends_with("8 GB video memory"));
    }

    #[test]
    fn placeholder_gpu_names_follow_the_interface_language() {
        let h = hw(Some(gpu("AMD GPU", 8192)), None);
        {
            let _g = test_lock(Lang::Tr);
            assert!(hardware_line(&h).contains("AMD ekran kartı"));
        }
        let _g = test_lock(Lang::En);
        assert!(hardware_line(&h).contains("AMD GPU"));
        assert!(hardware_line(&hw(Some(gpu("Radeon RX 7600", 8192)), None)).contains("Radeon"));
    }

    #[test]
    fn weak_box_only_on_weak_hardware() {
        assert!(weak_hardware(&hw(None, None)));
        assert!(!weak_hardware(&hw(Some(gpu("X", 8192)), None)));
        assert!(weak_hardware(&hw(Some(gpu("X", 2048)), None)));
        assert!(weak_hardware(&hw(Some(gpu("X", 4095)), None)));
        assert!(!weak_hardware(&hw(Some(gpu("X", 4096)), None)));
    }

    #[test]
    fn the_8gb_rule_covers_8gb_and_less_only() {
        assert!(shares_vram(&hw(Some(gpu("X", 8192)), None)));
        assert!(shares_vram(&hw(Some(gpu("X", 8188)), None)));
        assert!(!shares_vram(&hw(Some(gpu("X", 12288)), None)));
        assert!(!shares_vram(&hw(None, None)));
    }

    #[test]
    fn sizes_read_like_download_sites() {
        let _g = test_lock(Lang::Tr);
        assert_eq!(size_label(6279), "6,6 GB");
        assert_eq!(size_label(181), "190 MB");
        drop(_g);
        let _g = test_lock(Lang::En);
        assert_eq!(size_label(6279), "6.6 GB");
    }

    #[test]
    fn a_pull_with_a_locked_or_missing_ollama_is_never_started_by_a_frame() {
        // Drawing the page with Ollama unreachable and nothing clicked must
        // leave the downloads idle.
        let tmp = tempfile::tempdir().unwrap();
        let mut p = SettingsScreen::with_dirs(
            tmp.path().join("chevren").join("config.toml"),
            tmp.path().join("chevren").join("cache"),
            tmp.path().join("chevren").join("models"),
        );
        p.section = SettingsSection::Speech;
        p.ollama = Ollama::Failed;
        let ctx = egui::Context::default();
        let t = Tokens::dark();
        crate::gui::theme::install(&ctx, &t, true);
        let mut dl = Downloads::default();
        let probe = HardwareProbe::fixed(hw(Some(gpu("X", 8192)), Some(16000)));
        for _ in 0..2 {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(1100., 900.))),
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let mut sc = SettingsCtx {
                        downloads: &mut dl,
                        usage: None,
                        hardware: &probe,
                    };
                    p.show(ui, &t, &mut sc);
                });
            });
        }
        assert!(dl.pulling().is_none());
        assert!(dl.active().is_none());
    }

    #[test]
    fn rows_name_what_fits_and_what_does_not() {
        let _g = test_lock(Lang::En);
        let h = hw(Some(gpu("X", 8192)), Some(16000));
        let rows = hardware::tiers(&h, hardware::Source::Ollama, model_quality::table());
        let big = rows.iter().find(|(m, _)| m.name == "gemma4:26b").unwrap();
        assert_eq!(big.1, Tier::Demanding);
        assert!(row_note(big.0, big.1, &h).contains("does not fit video memory"));
        let rec = rows.iter().find(|(_, t)| *t == Tier::Recommended).unwrap();
        assert_eq!(row_note(rec.0, rec.1, &h), "recommended for this computer");
        let none = Hardware::default();
        let cpu = hardware::tiers(&none, hardware::Source::Whisper, model_quality::table());
        let best = cpu.iter().find(|(_, t)| *t == Tier::Recommended).unwrap();
        assert_eq!(
            row_note(best.0, best.1, &none),
            "for a computer without a graphics card"
        );
    }

    #[test]
    fn choosing_the_weak_hardware_speech_model_writes_whisper_model() {
        let tmp = tempfile::tempdir().unwrap();
        let mut p = SettingsScreen::with_dirs(
            tmp.path().join("chevren").join("config.toml"),
            tmp.path().join("chevren").join("cache"),
            tmp.path().join("chevren").join("models"),
        );
        // The suggestion of the weak box is the CPU model, and it is a real
        // catalog entry the click can select.
        let rec = hardware::tiers(
            &Hardware::default(),
            hardware::Source::Whisper,
            model_quality::table(),
        )
        .into_iter()
        .find(|(_, tier)| *tier == Tier::Recommended)
        .and_then(|(m, _)| model::lookup(&m.name).ok())
        .expect("a CPU recommendation");
        assert_eq!(rec.name, "small-q5_1");
        assert_ne!(p.cfg.whisper.model, rec.name, "not in use before the click");
        let ctx = egui::Context::default();
        let mut dl = Downloads::default();
        p.apply(&ctx, Some(Act::SelectSpeech(rec.name)), &mut dl);
        assert_eq!(p.cfg.whisper.model, "small-q5_1");
        // Selecting starts no download.
        assert!(dl.idle());
        let saved = std::fs::read_to_string(tmp.path().join("chevren").join("app.toml")).unwrap();
        assert!(saved.contains("whisper_model = \"small-q5_1\""), "{saved}");
    }
}
