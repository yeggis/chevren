//! The Library screen (spec §7.1): title and search, the link bar, filter
//! chips, the card grid and its empty / loading / unreadable states. State,
//! workers and the pure card helpers live in `gui::launcher`; this file only
//! draws and turns clicks into [`LibraryAction`]s. Built from `gui::ui`.

use eframe::egui::{
    self, Align, Color32, CornerRadius, Layout, Rect, RichText, Sense, Shape, Stroke, UiBuilder,
    pos2, vec2,
};
use egui_phosphor::regular as ph;

use crate::cache::{JobState, Listing};
use crate::gui::launcher::{
    self, CardButton, DeleteAsk, DeleteWhat, Launcher, ListState, MenuItem, card_status,
    channel_link, coverage, export_lang, fmt_duration, menu_items, open_input, parse_clock,
    primary_label, progress_fraction, row_title, youtube_url,
};
use crate::gui::session::JobView;
use crate::gui::shell::{self, Route};
use crate::gui::theme::Tokens;
use crate::gui::ui::{
    Btn, BtnKind, DialogResult, IconBtn, LinkBar, Menu, SplitBtn, StatusKind, Tip, avatar,
    check_row, chip, chip_width, dialog, direction_picker, empty_state, field, key_cap, key_hints,
    link_text, search_field, status_chip_max, tip, toast,
};
use crate::gui::{grid, single, text};

/// Corner of a card's thumbnail.
const THUMB_RADIUS: f32 = 8.0;
/// Content narrower than this folds the search field into an icon.
const SEARCH_FOLD_W: f32 = 640.0;
/// Width of the search field in the title row.
const SEARCH_W: f32 = 240.0;
/// Inner width of the İzle ⌄ menu.
const WATCH_MENU_W: f32 = 340.0;
/// Seconds a note stays at the bottom.
const NOTICE_SECS: f64 = 6.0;

/// What the screen asks the window to do.
#[derive(Debug, Clone, PartialEq)]
pub enum LibraryAction {
    /// Open a video and play it (`from`/`to` of `None` are the defaults).
    Open {
        input: String,
        start_secs: u64,
        from: Option<String>,
        to: Option<String>,
    },
    /// Translate only: no playback (Windows, or "arka planda çevir").
    Enqueue {
        input: String,
        from: Option<String>,
        to: Option<String>,
    },
    /// A card's Duraklat / Sürdür / İptal.
    Card(CardButton, String),
    /// An entry of a card's `⋯` menu, for the video with this id. `Delete`
    /// (the whole video) arrives only after the dialog was confirmed. Entries
    /// the screen handles itself (resume, restart, background translation,
    /// export, folder, links) arrive as their own actions or not at all.
    Menu(MenuItem, String),
    /// The delete dialog was confirmed with only some languages ticked.
    DeleteLangs {
        id: String,
        langs: Vec<String>,
    },
    /// The delete dialog was confirmed with every language it showed ticked
    /// (`seen`): the whole video, unless another language has appeared since.
    DeleteSeen {
        id: String,
        seen: Vec<String>,
    },
    /// The channel name was clicked (an https YouTube link).
    OpenUrl(String),
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Running,
    Ready,
    Problem,
}

const FILTERS: [Filter; 4] = [Filter::All, Filter::Running, Filter::Ready, Filter::Problem];

impl Filter {
    fn label(self) -> &'static str {
        match self {
            Filter::All => text::tx().filter_all,
            Filter::Running => text::tx().filter_running,
            Filter::Ready => text::tx().filter_ready,
            Filter::Problem => text::tx().filter_problem,
        }
    }
    fn what(self) -> &'static str {
        match self {
            Filter::All => text::tx().filter_all_tip,
            Filter::Running => text::tx().filter_running_tip,
            Filter::Ready => text::tx().filter_ready_tip,
            Filter::Problem => text::tx().filter_problem_tip,
        }
    }
    fn index(self) -> usize {
        FILTERS.iter().position(|f| *f == self).unwrap_or(0)
    }
}

/// Which chip a row belongs to besides "Tümü". A job speaks first: running,
/// queued and paused ones are `Running`, a failed one is `Problem`; without a
/// job (or after a cancelled one) a fully translated video is `Ready`.
/// Anything else (not translated, cancelled) is only in "Tümü".
pub fn filter_of(l: &Listing, job: Option<&JobView>) -> Filter {
    match job.map(|j| j.state) {
        Some(JobState::Failed) => Filter::Problem,
        Some(JobState::Running | JobState::Queued | JobState::Paused) => Filter::Running,
        _ => {
            if !l.langs.is_empty() && l.langs.iter().all(|(_, complete)| *complete) {
                Filter::Ready
            } else {
                Filter::All
            }
        }
    }
}

fn job_of<'a>(jobs: &'a [JobView], id: &str) -> Option<&'a JobView> {
    jobs.iter().find(|j| j.video_id == id)
}

/// `[Tümü, Sürüyor, Hazır, Sorunlu]` counts.
pub fn counts(rows: &[Listing], jobs: &[JobView]) -> [usize; 4] {
    let mut c = [rows.len(), 0, 0, 0];
    for l in rows {
        let f = filter_of(l, job_of(jobs, &l.id));
        if f != Filter::All {
            c[f.index()] += 1;
        }
    }
    c
}

/// Lower case with the Turkish rule: `I` is `ı`, `İ` is `i`.
fn fold(s: &str) -> String {
    s.chars()
        .flat_map(|c| match c {
            'I' => vec!['ı'],
            'İ' => vec!['i'],
            c => c.to_lowercase().collect(),
        })
        .collect()
}

/// Does the title or the channel name contain the query (case folded)?
pub fn matches_search(l: &Listing, q: &str) -> bool {
    let q = fold(q.trim());
    if q.is_empty() {
        return true;
    }
    let title = l.meta.as_ref().map_or("", |m| m.title.as_str());
    fold(title).contains(&q)
        || l.channel_name
            .as_deref()
            .is_some_and(|c| fold(c).contains(&q))
}

/// How the chip row is laid out in `avail` px: every chip stays; when they do
/// not all fit, the row scrolls sideways.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChipRow {
    pub count: usize,
    pub total: f32,
    pub scroll: bool,
}

pub const CHIP_GAP: f32 = 8.0;

pub fn chip_row_layout(widths: &[f32], avail: f32) -> ChipRow {
    let total = widths.iter().sum::<f32>() + CHIP_GAP * (widths.len() as f32 - 1.0).max(0.0);
    ChipRow {
        count: widths.len(),
        total,
        scroll: total > avail,
    }
}

/// 1-based place among the queued jobs, in queue order.
fn queue_pos(jobs: &[JobView], id: &str) -> Option<usize> {
    jobs.iter()
        .filter(|j| j.state == JobState::Queued)
        .position(|j| j.video_id == id)
        .map(|i| i + 1)
}

/// What the screen needs from the window besides the launcher state.
pub struct Env<'a> {
    pub jobs: &'a [JobView],
    /// False where there is no embedded player: İzle becomes "Çevir".
    pub can_play: bool,
    /// The default direction (`None` is the configured language).
    pub langs: &'a (Option<String>, Option<String>),
    /// The direction in effect: `langs` with the configured codes filled in.
    pub default_dir: &'a (String, String),
}

impl Env<'_> {
    fn open(&self, input: String, start_secs: u64) -> LibraryAction {
        self.action(input, start_secs, false, None)
    }

    /// Opens (or, translate-only / without a player, queues) a video;
    /// `dir` is a one-off direction for this video.
    fn action(
        &self,
        input: String,
        start_secs: u64,
        only: bool,
        dir: Option<&(String, String)>,
    ) -> LibraryAction {
        let (from, to) = match dir {
            Some((a, b)) => (Some(a.clone()), Some(b.clone())),
            None => self.langs.clone(),
        };
        if self.can_play && !only {
            LibraryAction::Open {
                input,
                start_secs,
                from,
                to,
            }
        } else {
            LibraryAction::Enqueue { input, from, to }
        }
    }
}

pub fn show(l: &mut Launcher, ui: &mut egui::Ui, t: &Tokens, env: &Env) -> Option<LibraryAction> {
    let ctx = ui.ctx().clone();
    l.poll(&ctx);
    l.clip_wanted();
    let mut action = None;

    // Cards follow the queue: finished, new and not-yet-listed jobs.
    l.follow_jobs(&ctx, env.jobs);

    // Ctrl+V anywhere opens a pasted link.
    let pasted = ctx.input(|i| {
        i.events.iter().find_map(|e| match e {
            egui::Event::Paste(s) => Some(s.clone()),
            _ => None,
        })
    });
    if let Some(s) = pasted
        && let Some(r) = single::parse_line(s.trim())
    {
        l.input.clear();
        l.error = None;
        action = Some(env.open(r.url, r.start_secs));
        // The focused field must not also take the pasted text.
        ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Paste(_))));
    }

    let rows = std::mem::take(&mut l.rows);
    let mut delete_ask = None;
    let window_w = ctx.screen_rect().width();
    let cw = shell::content_width(window_w, Route::Library).max(0.0);

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let full_w = ui.available_width();
            let left = ((full_w - cw) / 2.0).max(0.0);
            let col = Rect::from_min_size(
                pos2(ui.cursor().min.x + left, ui.cursor().min.y),
                vec2(cw, f32::INFINITY),
            );
            ui.scope_builder(UiBuilder::new().max_rect(col), |ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                ui.add_space(if window_w >= 900.0 { 32.0 } else { 24.0 });
                title_row(l, ui, t, cw);
                ui.add_space(20.0);
                if let Some(a) = link_bar(l, ui, t, env) {
                    action = Some(a);
                }
                if let Some(a) = note(l, ui, t, env) {
                    action = Some(a);
                }
                let empty_done = rows.is_empty() && l.state != ListState::Loading;
                if !empty_done {
                    ui.add_space(20.0);
                    let n = (l.state != ListState::Loading).then(|| counts(&rows, env.jobs));
                    chips(l, ui, t, cw, n.as_ref());
                    ui.add_space(16.0);
                }
                grid_area(l, ui, t, cw, &rows, env, &mut action, &mut delete_ask);
                ui.add_space(32.0);
            });
        });
    l.rows = rows;

    if let Some(id) = delete_ask
        && let Some(ask) = l.row(&id).map(DeleteAsk::for_row)
    {
        l.confirm_delete = Some(ask);
    }
    if let Some(a) = delete_dialog(l, &ctx, t) {
        action = Some(a);
    }
    show_notice(l, &ctx, t);
    // A click that closed a menu must not also open the card under it.
    if !ctx.input(|i| i.pointer.any_down()) {
        l.swallow_click = false;
    }
    action
}

/// "Kütüphane" and the search (a folded icon when the column is narrow).
fn title_row(l: &mut Launcher, ui: &mut egui::Ui, t: &Tokens, cw: f32) {
    let narrow = cw < SEARCH_FOLD_W;
    ui.allocate_ui_with_layout(vec2(cw, 40.0), Layout::left_to_right(Align::Center), |ui| {
        if narrow && l.search_open {
            ui.spacing_mut().item_spacing.x = 8.0;
            let close = Tip::new(
                text::tx().search_clear,
                text::tx().search_clear_tip.to_string(),
            );
            let w = cw - 40.0 - 8.0;
            let r = search_field(ui, t, &mut l.search, w);
            if l.want_search_focus {
                r.request_focus();
                l.want_search_focus = false;
            }
            if IconBtn::new(ph::X, close).show(ui, t).clicked() {
                l.search.clear();
                l.search_open = false;
            }
            return;
        }
        ui.label(text::title(text::tx().lib_title).color(t.text));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if narrow {
                let tp = Tip::new(
                    text::tx().search_tip_name,
                    text::tx().search_tip.to_string(),
                );
                if IconBtn::new(ph::MAGNIFYING_GLASS, tp)
                    .selected(!l.search.is_empty())
                    .show(ui, t)
                    .clicked()
                {
                    l.search_open = true;
                    l.want_search_focus = true;
                }
            } else {
                search_field(ui, t, &mut l.search, SEARCH_W);
            }
        });
    });
}

/// The link bar: field, Ctrl+V hint and the split İzle ⌄ button.
fn link_bar(l: &mut Launcher, ui: &mut egui::Ui, t: &Tokens, env: &Env) -> Option<LibraryAction> {
    let clip_id = l.clipboard_id();
    let label = primary_label(env.can_play);
    let (icon, what) = if env.can_play {
        (ph::PLAY, text::tx().watch_tip)
    } else {
        (ph::TRANSLATE, text::tx().translate_only_tip)
    };
    let split = SplitBtn::new(
        label,
        icon,
        Tip::new(label, what.to_string()).key("Enter"),
        Tip::new(
            text::tx().watch_options,
            text::tx().watch_options_tip.to_string(),
        ),
    )
    .open(l.watch_open);
    let out = LinkBar {
        value: &mut l.input,
        hint: text::tx().url_hint,
        edit_tip: Tip::new(text::tx().link_tip_name, text::tx().link_tip.to_string()),
        cap: Some("Ctrl+V"),
        split,
    }
    .show(ui, t);
    if l.want_focus && l.confirm_delete.is_none() {
        out.edit.request_focus();
        l.want_focus = false;
    }
    if out.edit.changed() {
        l.error = None;
    }
    // Enter is the primary action, Shift+Enter translates only.
    let (enter, shift) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.modifiers.shift));
    let entered = out.edit.lost_focus() && enter;
    let mut action = None;
    if out.main.clicked() || entered {
        action = primary(l, env, &clip_id, entered && shift);
        if action.is_none() {
            out.edit.request_focus();
        }
    }
    if out.arrow.clicked() {
        l.watch_open = !l.watch_open;
    }
    if l.watch_open {
        let anchor = egui::Rect::from_min_max(
            out.arrow.rect.min,
            pos2(out.arrow.rect.right(), out.rect.bottom()),
        );
        if let Some(a) = watch_menu(l, ui, t, env, anchor, &clip_id) {
            action = Some(a);
        }
    }
    action
}

/// The main button / Enter: submits with the one-off direction picked in the
/// İzle ⌄ menu, when there is one.
fn primary(
    l: &mut Launcher,
    env: &Env,
    clip_id: &Option<String>,
    only: bool,
) -> Option<LibraryAction> {
    let dir = l.watch_dir.clone();
    submit(l, env, clip_id, only, None, dir.as_ref())
}

/// Turns what the bar holds (or the clipboard's video) into an action; a
/// text that is no YouTube link is reported under the bar. `start` and `dir`
/// come from the İzle ⌄ menu.
fn submit(
    l: &mut Launcher,
    env: &Env,
    clip_id: &Option<String>,
    only: bool,
    start: Option<u64>,
    dir: Option<&(String, String)>,
) -> Option<LibraryAction> {
    let typed = l.input.trim().to_string();
    let (url, url_start) = if typed.is_empty() {
        (crate::link::watch_url(clip_id.as_ref()?), 0)
    } else if let Some(r) = single::parse_line(&typed) {
        (r.url, r.start_secs)
    } else {
        l.error = Some(text::tx().bad_link.to_string());
        return None;
    };
    l.input.clear();
    l.error = None;
    l.watch_open = false;
    l.watch_dir = None;
    l.start_text.clear();
    Some(env.action(url, start.unwrap_or(url_start), only, dir))
}

/// The İzle ⌄ menu: İzle, Yalnız çevir, Çeviri yönü (bu video), Şuradan başla.
fn watch_menu(
    l: &mut Launcher,
    ui: &mut egui::Ui,
    t: &Tokens,
    env: &Env,
    anchor: Rect,
    clip_id: &Option<String>,
) -> Option<LibraryAction> {
    // (translate only, start second) once something was chosen.
    let mut go: Option<(bool, Option<u64>)> = None;
    let mut dir = l
        .watch_dir
        .clone()
        .unwrap_or_else(|| env.default_dir.clone());
    let mut start_text = std::mem::take(&mut l.start_text);
    let can_play = env.can_play;
    let keep = Menu::open_w(
        ui.ctx(),
        t,
        egui::Id::new("watch-menu"),
        anchor,
        false,
        WATCH_MENU_W,
        |m| {
            let label = primary_label(can_play);
            let (icon, what) = if can_play {
                (ph::PLAY, text::tx().watch_tip)
            } else {
                (ph::TRANSLATE, text::tx().translate_only_tip)
            };
            if m.item(
                Some(icon),
                label,
                Tip::new(label, what.to_string()),
                Some("Enter"),
            ) {
                go = Some((false, None));
            }
            if can_play {
                let tp = Tip::new(
                    text::tx().watch_only_translate,
                    text::tx().watch_only_translate_tip.to_string(),
                );
                if m.item(
                    Some(ph::TRANSLATE),
                    text::tx().watch_only_translate,
                    tp,
                    Some("Shift+Enter"),
                ) {
                    go = Some((true, None));
                }
            }
            m.separator();
            m.custom(|ui, t| {
                direction_picker(ui, t, &mut dir, egui::Id::new("watch-dir"));
            });
            if can_play {
                m.separator();
                m.custom(|ui, t| {
                    if let Some(secs) = start_row(ui, t, &mut start_text) {
                        go = Some((false, Some(secs)));
                    }
                });
            }
            if go.is_some() {
                m.close();
            }
        },
    );
    l.start_text = start_text;
    l.watch_dir = (dir != *env.default_dir).then_some(dir);
    if let Some((only, start)) = go {
        let dir = l.watch_dir.clone();
        return submit(l, env, clip_id, only, start, dir.as_ref());
    }
    if !keep {
        l.watch_open = false;
        l.swallow_click = true;
    }
    None
}

/// "Şuradan başla" with its mm:ss field and the Başlat button; `Some(secs)`
/// when confirmed (button or Enter in the field). Invalid time: the button is
/// off and says why.
fn start_row(ui: &mut egui::Ui, t: &Tokens, text_in: &mut String) -> Option<u64> {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    let p = ui.painter();
    p.text(
        pos2(row.left() + 19.0, row.center().y),
        egui::Align2::CENTER_CENTER,
        ph::SKIP_FORWARD,
        crate::gui::ui::icon_font(18.0),
        t.text2,
    );
    p.text(
        pos2(row.left() + 38.0, row.center().y),
        egui::Align2::LEFT_CENTER,
        text::tx().start_at,
        crate::gui::ui::medium(14.0),
        t.text,
    );
    let secs = parse_clock(text_in);
    let mut out = None;
    let btn_w = 76.0;
    let field_r = Rect::from_min_size(
        pos2(
            row.right() - 10.0 - btn_w - 8.0 - 84.0,
            row.center().y - 16.0,
        ),
        vec2(84.0, 32.0),
    );
    let edit = ui
        .scope_builder(UiBuilder::new().max_rect(field_r), |ui| {
            field(
                ui,
                t,
                text_in,
                text::tx().start_field_hint,
                None,
                vec2(84.0, 32.0),
                Tip::new(
                    text::tx().start_field_name,
                    text::tx().start_field_tip.to_string(),
                ),
            )
        })
        .inner;
    let btn_r = Rect::from_min_size(
        pos2(row.right() - 10.0 - btn_w, row.center().y - 18.0),
        vec2(btn_w, 36.0),
    );
    let mut tp = Tip::new(text::tx().start_go, text::tx().start_go_tip.to_string());
    if secs.is_none() {
        tp = tp.disabled(text::tx().start_bad.to_string());
    }
    let go = ui
        .scope_builder(UiBuilder::new().max_rect(btn_r), |ui| {
            Btn::new(text::tx().start_go, tp)
                .kind(BtnKind::Primary)
                .enabled(secs.is_some())
                .show(ui, t)
        })
        .inner;
    let entered = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if (go.clicked() || entered) && secs.is_some() {
        out = secs;
    }
    out
}

/// The error or clipboard line under the bar.
fn note(l: &mut Launcher, ui: &mut egui::Ui, t: &Tokens, env: &Env) -> Option<LibraryAction> {
    let mut action = None;
    let clip_id = l.clipboard_id();
    if let Some(e) = &l.error {
        ui.add_space(8.0);
        ui.label(RichText::new(e).color(t.danger));
        // A block Settings can fix: the way there is one click.
        if crate::gui::youtube_ui::is_sign_in_text(e) {
            ui.add_space(4.0);
            let tp = Tip::new(text::tx().settings, text::tx().settings_tip.to_string());
            if Btn::new(text::tx().settings, tp).show(ui, t).clicked() {
                action = Some(LibraryAction::Settings);
            }
        }
    } else if let Some(id) = clip_id.filter(|_| l.input.trim().is_empty()) {
        ui.add_space(8.0);
        let line = format!("{}: youtube.com/watch?v={id}", text::tx().clipboard_offer);
        let tp = Tip::new(
            text::tx().clipboard_offer,
            text::tx().clipboard_tip.to_string(),
        );
        let w = ui.available_width();
        ui.allocate_ui_with_layout(vec2(w, 28.0), Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(
                RichText::new(ph::CLIPBOARD)
                    .font(crate::gui::ui::icon_font(16.0))
                    .color(t.text3),
            );
            // The cap keeps its room; the line gives way (it is a link).
            let cap_w = 110.0;
            let max = (ui.available_width() - cap_w - 8.0).max(60.0);
            if link_text(ui, t, &line, max, tp).clicked() {
                action = Some(env.open(crate::link::watch_url(&id), 0));
            }
            key_cap(ui, t, text::tx().clipboard_enter);
        });
    }
    action
}

fn chips(l: &mut Launcher, ui: &mut egui::Ui, t: &Tokens, cw: f32, n: Option<&[usize; 4]>) {
    let widths: Vec<f32> = FILTERS
        .iter()
        .map(|f| chip_width(ui, f.label(), n.map(|n| n[f.index()])))
        .collect();
    let lay = chip_row_layout(&widths, cw);
    let draw = |ui: &mut egui::Ui| {
        ui.spacing_mut().item_spacing.x = CHIP_GAP;
        for f in FILTERS {
            let tp = Tip::new(f.label(), f.what().to_string());
            if chip(ui, t, f.label(), l.filter == f, n.map(|n| n[f.index()]), tp).clicked() {
                l.filter = f;
            }
        }
    };
    if lay.scroll {
        egui::ScrollArea::horizontal()
            .id_salt("filter-chips")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .auto_shrink([false, true])
            .show(ui, draw);
    } else {
        ui.horizontal(draw);
    }
}

#[allow(clippy::too_many_arguments)]
fn grid_area(
    l: &mut Launcher,
    ui: &mut egui::Ui,
    t: &Tokens,
    cw: f32,
    rows: &[Listing],
    env: &Env,
    action: &mut Option<LibraryAction>,
    delete_ask: &mut Option<String>,
) {
    let cols = grid::columns(cw);
    let card_w = grid::card_width(cw);
    if rows.is_empty() {
        match l.state {
            ListState::Loading => skeleton_row(ui, t, cw, cols, card_w),
            ListState::Failed => {
                ui.add_space(72.0);
                empty_state(
                    ui,
                    t,
                    ph::WARNING_CIRCLE,
                    text::tx().load_failed_title,
                    text::tx().load_failed_body,
                    |ui| {
                        let tp = Tip::new(text::tx().retry, text::tx().retry_tip.to_string());
                        if Btn::new(text::tx().retry, tp).show(ui, t).clicked() {
                            l.reload(&ui.ctx().clone());
                        }
                    },
                );
            }
            ListState::Ready => {
                ui.add_space(72.0);
                empty_state(
                    ui,
                    t,
                    ph::LINK,
                    text::tx().empty_title,
                    text::tx().empty_body,
                    |ui| {
                        key_hints(
                            ui,
                            t,
                            &[
                                ("Ctrl+V", text::tx().empty_paste),
                                ("Ctrl+,", text::tx().empty_settings),
                            ],
                        );
                    },
                );
            }
        }
        return;
    }
    let shown: Vec<&Listing> = rows
        .iter()
        .filter(|r| {
            (l.filter == Filter::All || filter_of(r, job_of(env.jobs, &r.id)) == l.filter)
                && matches_search(r, &l.search)
        })
        .collect();
    if shown.is_empty() {
        ui.add_space(48.0);
        empty_state(
            ui,
            t,
            ph::MAGNIFYING_GLASS,
            text::tx().no_match_title,
            text::tx().no_match_body,
            |_| {},
        );
        return;
    }
    let card_h = grid::card_height(card_w);
    for chunk in shown.chunks(cols) {
        let (row, _) = ui.allocate_exact_size(vec2(cw, card_h), Sense::hover());
        ui.add_space(grid::GAP_Y);
        // Off screen rows cost nothing: no drawing, no thumbnail.
        if !ui.is_rect_visible(row) {
            continue;
        }
        // A child ui: what a card draws must not move this ui's cursor.
        let mut cards = ui.new_child(UiBuilder::new().max_rect(row));
        for (i, r) in chunk.iter().enumerate() {
            let x = row.left() + i as f32 * (card_w + grid::GAP_X);
            let rect = Rect::from_min_size(pos2(x, row.top()), vec2(card_w, card_h));
            card(l, &mut cards, t, r, rect, env, action, delete_ask);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn card(
    l: &mut Launcher,
    ui: &mut egui::Ui,
    t: &Tokens,
    row: &Listing,
    rect: Rect,
    env: &Env,
    action: &mut Option<LibraryAction>,
    delete_ask: &mut Option<String>,
) {
    l.want_thumb(&row.id);
    l.want_backfill(row);
    l.want_avatar(row);
    let job = job_of(env.jobs, &row.id);
    // Made before the buttons, so a click on a button never reaches it.
    let resp = ui.interact(rect, ui.id().with(("card", &row.id)), Sense::click());
    let title = row
        .meta
        .as_ref()
        .map(|m| m.title.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(text::tx().untitled)
        .to_string();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title.clone()));
    let menu_open = l.menu_for.is_some();
    let hovered = resp.hovered() && !menu_open;
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let thumb = Rect::from_min_size(rect.min, vec2(rect.width(), rect.width() * 9.0 / 16.0));
    paint_thumb(l, ui, t, row, job, thumb, hovered);

    // Title: two lines at most, the room for both is always kept.
    let body = egui::TextStyle::Button.resolve(ui.style());
    let mut lj = egui::text::LayoutJob::simple(title.clone(), body, t.text, rect.width());
    lj.wrap.max_rows = 2;
    lj.wrap.overflow_character = Some('…');
    for sec in &mut lj.sections {
        sec.format.line_height = Some(grid::TITLE_LH);
    }
    let g = ui.fonts(|f| f.layout_job(lj));
    let title_rect = Rect::from_min_size(
        pos2(rect.left(), thumb.bottom() + grid::TITLE_TOP),
        vec2(rect.width(), grid::TITLE_H),
    );
    let cut = g.elided;
    ui.painter().galley(title_rect.min, g, t.text);
    if cut {
        let r = ui.interact(title_rect, ui.id().with(("title", &row.id)), Sense::hover());
        let tp = Tip::new(text::tx().title_tip_name, title.clone());
        tip::attach(ui.ctx(), t, &r, &tp);
    }

    // Channel row: its place stays when there is no channel.
    let ch = Rect::from_min_size(
        pos2(rect.left(), title_rect.bottom() + grid::CHANNEL_TOP),
        vec2(rect.width(), grid::CHANNEL_H),
    );
    if is_local(row) {
        local_row(ui, t, row, ch);
    } else if let Some(name) = row.channel_name.as_deref() {
        channel_row(l, ui, t, row, name, ch, action);
    }

    // Status row: chip left, icon buttons right, `⋯` last.
    let status = card_status(row, job, queue_pos(env.jobs, &row.id));
    let y = rect.bottom() - grid::ROW_H;
    let (room, _) = grid::status_row(rect.width(), status.buttons.len());
    let chip_at = Rect::from_min_size(
        pos2(rect.left(), y + (grid::ROW_H - 27.0) / 2.0),
        vec2(room, 27.0),
    );
    ui.scope_builder(UiBuilder::new().max_rect(chip_at), |ui| {
        let r = status_chip_max(ui, t, status.kind, &status.text, room);
        let cut = r.rect.width() >= room - 0.5;
        if status.kind == StatusKind::Failed || cut {
            let tp = Tip::new(text::tx().status_tip_name, status.text.clone());
            tip::attach(ui.ctx(), t, &r, &tp);
        }
    });

    let mut x = rect.right() - grid::ICON_BTN;
    let menu_rect = Rect::from_min_size(pos2(x, y), vec2(grid::ICON_BTN, grid::ICON_BTN));
    let more = Tip::new(text::tx().menu_more, text::tx().menu_more_tip.to_string());
    let menu_resp = IconBtn::new(ph::DOTS_THREE, more)
        .small()
        .selected(l.menu_for.as_deref() == Some(row.id.as_str()))
        .show_at(ui, t, menu_rect, (&row.id, "more"));
    let mut clicked = None;
    for b in status.buttons.iter().rev() {
        x -= grid::ICON_GAP + grid::ICON_BTN;
        let r = Rect::from_min_size(pos2(x, y), vec2(grid::ICON_BTN, grid::ICON_BTN));
        let tp = Tip::new(b.label(), b.tip().to_string());
        if IconBtn::new(b.icon(), tp)
            .small()
            .show_at(ui, t, r, (&row.id, b.label()))
            .clicked()
        {
            clicked = Some(*b);
        }
    }
    if menu_resp.clicked() {
        l.menu_for = if l.menu_for.as_deref() == Some(row.id.as_str()) {
            None
        } else {
            Some(row.id.clone())
        };
    }
    if l.menu_for.as_deref() == Some(row.id.as_str()) {
        card_menu(l, ui, t, row, menu_rect, env, action, delete_ask);
    }

    if let Some(b) = clicked {
        *action = Some(LibraryAction::Card(b, row.id.clone()));
    } else if resp.clicked()
        && action.is_none()
        && !menu_open
        && !l.swallow_click
        && let Some(input) = open_input(row)
    {
        *action = Some(env.open(input, row.position_secs));
    }
}

/// A video file from the user's disk (cache id `local-…`): no channel, no
/// YouTube thumbnail.
pub fn is_local(row: &Listing) -> bool {
    row.id.starts_with("local-") && !crate::link::is_video_id(&row.id)
}

/// A local file that holds sound only (judged by the stored source's extension).
fn is_audio(row: &Listing) -> bool {
    const EXT: [&str; 8] = ["mp3", "m4a", "aac", "flac", "wav", "ogg", "opus", "wma"];
    row.meta
        .as_ref()
        .and_then(|m| std::path::Path::new(&m.source).extension())
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXT.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

fn local_icon(row: &Listing) -> &'static str {
    if is_audio(row) {
        ph::FILE_AUDIO
    } else {
        ph::FILE_VIDEO
    }
}

/// The channel row of a local file: its icon and "Yerel dosya".
fn local_row(ui: &mut egui::Ui, t: &Tokens, row: &Listing, at: Rect) {
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(at)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let (r, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
            ui.painter().text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                local_icon(row),
                crate::gui::ui::icon_font(18.0),
                t.text2,
            );
            ui.add(
                egui::Label::new(
                    RichText::new(text::tx().local_file)
                        .font(crate::gui::ui::medium(13.0))
                        .color(t.text2),
                )
                .truncate(),
            );
        },
    );
}

/// 20 px avatar and the channel name; the name opens the channel.
fn channel_row(
    l: &Launcher,
    ui: &mut egui::Ui,
    t: &Tokens,
    row: &Listing,
    name: &str,
    at: Rect,
    action: &mut Option<LibraryAction>,
) {
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(at)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            avatar(ui, t, name, l.avatars.get(&row.id), 20.0);
            let max_w = (at.width() - 28.0).max(0.0);
            match row.channel_url.as_deref() {
                Some(url) => {
                    let tp = Tip::new(
                        text::tx().channel_tip_name,
                        text::tx().channel_tip.to_string(),
                    );
                    if link_text(ui, t, name, max_w, tp).clicked() {
                        *action = Some(LibraryAction::OpenUrl(url.to_string()));
                    }
                }
                None => {
                    ui.add(
                        egui::Label::new(
                            RichText::new(name)
                                .font(crate::gui::ui::medium(13.0))
                                .color(t.text2),
                        )
                        .truncate(),
                    );
                }
            }
        },
    );
}

fn menu_icon(item: MenuItem) -> &'static str {
    match item {
        MenuItem::Resume => ph::PLAY,
        MenuItem::Restart => ph::SKIP_BACK,
        MenuItem::BackgroundTranslate => ph::LIST,
        MenuItem::Retranslate => ph::ARROWS_CLOCKWISE,
        MenuItem::RewriteWhisper => ph::MICROPHONE,
        MenuItem::RestorePrev => ph::ARROW_COUNTER_CLOCKWISE,
        MenuItem::Export => ph::EXPORT,
        MenuItem::OpenFolder => ph::FOLDER_OPEN,
        MenuItem::OpenYouTube | MenuItem::OpenChannel => ph::ARROW_SQUARE_OUT,
        MenuItem::Delete => ph::TRASH,
    }
}

/// The `⋯` menu, above its button (right edges aligned): entries by group,
/// separators between groups, descriptions in the tooltips.
#[allow(clippy::too_many_arguments)]
fn card_menu(
    l: &mut Launcher,
    ui: &mut egui::Ui,
    t: &Tokens,
    row: &Listing,
    anchor: Rect,
    env: &Env,
    action: &mut Option<LibraryAction>,
    delete_ask: &mut Option<String>,
) {
    let items = menu_items(row, env.can_play, &env.default_dir.1);
    let mut chosen = None;
    let keep = Menu::open(
        ui.ctx(),
        t,
        egui::Id::new(("card-menu", &row.id)),
        anchor,
        true,
        |m| {
            let mut group = None;
            for item in &items {
                if group.is_some_and(|g| g != item.group()) {
                    m.separator();
                }
                group = Some(item.group());
                let tp = Tip::new(item.name(), item.tip().to_string());
                let label = item.label(row);
                let hit = if *item == MenuItem::Delete {
                    m.item_danger(Some(menu_icon(*item)), &label, tp)
                } else {
                    m.item(Some(menu_icon(*item)), &label, tp, None)
                };
                if hit {
                    chosen = Some(*item);
                }
            }
        },
    );
    if !keep {
        l.menu_for = None;
        l.swallow_click = true;
    }
    let Some(item) = chosen else { return };
    let input = open_input(row);
    match item {
        MenuItem::Delete => *delete_ask = Some(row.id.clone()),
        MenuItem::OpenFolder => {
            if launcher::open_folder(&l.cache.video_dir_of(&row.id)).is_err() {
                l.error = Some(text::tx().action_failed.to_string());
            }
        }
        MenuItem::Export => {
            if let Some(lang) = export_lang(row, &env.default_dir.1) {
                l.export(ui.ctx(), &row.id, &lang, &row_title(row));
            }
        }
        MenuItem::OpenYouTube => {
            *action = youtube_url(row).map(LibraryAction::OpenUrl);
        }
        MenuItem::OpenChannel => {
            *action = channel_link(row).map(LibraryAction::OpenUrl);
        }
        MenuItem::Resume => {
            *action = input.map(|i| env.open(i, row.position_secs));
        }
        MenuItem::Restart => {
            *action = input.map(|i| env.open(i, 0));
        }
        MenuItem::BackgroundTranslate => {
            let (from, to) = env.langs.clone();
            *action = input.map(|input| LibraryAction::Enqueue { input, from, to });
        }
        MenuItem::Retranslate | MenuItem::RewriteWhisper | MenuItem::RestorePrev => {
            *action = Some(LibraryAction::Menu(item, row.id.clone()));
        }
    }
}

/// The delete dialog: one tick row per cached language. Confirming deletes
/// what is ticked (everything ticked is the whole video).
fn delete_dialog(l: &mut Launcher, ctx: &egui::Context, t: &Tokens) -> Option<LibraryAction> {
    let mut ask = l.confirm_delete.take()?;
    // Languages that arrived since the dialog opened show up (unticked).
    if let Some(row) = l.row(&ask.id) {
        ask.sync(row);
    }
    let res = dialog(
        ctx,
        t,
        egui::Id::new("confirm-delete"),
        text::tx().delete_title,
        |ui| {
            ui.label(RichText::new(text::delete_lead(&ask.title)).color(t.text));
            ui.add_space(4.0);
            let body = match (ask.langs.is_empty(), ask.outcome()) {
                (true, _) => text::tx().delete_body_record,
                (false, Some(DeleteWhat::Video)) => text::tx().delete_body_all,
                (false, _) => text::tx().delete_body_some,
            };
            ui.label(RichText::new(body).color(t.text2));
            if !ask.langs.is_empty() {
                ui.add_space(12.0);
                ui.label(
                    RichText::new(text::tx().delete_what)
                        .font(crate::gui::ui::medium(13.0))
                        .color(t.text3),
                );
                ui.add_space(4.0);
                for (code, complete, on) in &mut ask.langs {
                    let tp = Tip::new(
                        text::tx().delete_what,
                        text::tx().delete_lang_tip.to_string(),
                    );
                    check_row(ui, t, on, &text::delete_lang_row(code, *complete), tp);
                }
            }
            ui.add_space(20.0);
            let can = ask.outcome().is_some();
            let mut out = None;
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let mut del = Tip::new(
                    text::tx().delete_dialog_tip,
                    text::tx().delete_body.to_string(),
                );
                if !can {
                    del = del.disabled(text::tx().delete_none_tip.to_string());
                }
                if Btn::new(text::tx().delete_confirm, del)
                    .kind(BtnKind::Danger)
                    .enabled(can)
                    .show(ui, t)
                    .clicked()
                {
                    out = Some(DialogResult::Confirm);
                }
                let no = Tip::new(text::tx().cancel, text::tx().cancel_tip.to_string());
                if Btn::new(text::tx().cancel, no)
                    .kind(BtnKind::Ghost)
                    .show(ui, t)
                    .clicked()
                {
                    out = Some(DialogResult::Cancel);
                }
            });
            out
        },
    );
    match res {
        None => {
            l.confirm_delete = Some(ask);
            None
        }
        Some(DialogResult::Cancel) => None,
        Some(DialogResult::Confirm) => ask.outcome().map(|what| match what {
            DeleteWhat::Video if ask.langs.is_empty() => {
                LibraryAction::Menu(MenuItem::Delete, ask.id.clone())
            }
            DeleteWhat::Video => LibraryAction::DeleteSeen {
                id: ask.id.clone(),
                seen: ask.langs.iter().map(|(c, _, _)| c.clone()).collect(),
            },
            DeleteWhat::Langs(langs) => LibraryAction::DeleteLangs {
                id: ask.id.clone(),
                langs,
            },
        }),
    }
}

/// A short note at the bottom (an export's result, a message from the
/// session); "Klasörü aç" when it names a folder. It ends by itself.
fn show_notice(l: &mut Launcher, ctx: &egui::Context, t: &Tokens) {
    let Some(n) = &mut l.notice else { return };
    let now = ctx.input(|i| i.time);
    let shown = *n.shown_at.get_or_insert(now);
    if now - shown > NOTICE_SECS {
        l.notice = None;
        return;
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(250));
    let (message, folder) = (n.text.clone(), n.folder.clone());
    let act = folder.as_ref().map(|_| {
        (
            text::tx().export_folder,
            Tip::new(
                text::tx().export_folder,
                text::tx().export_folder_tip.to_string(),
            ),
        )
    });
    if toast(ctx, t, &message, act) {
        if let Some(f) = folder
            && launcher::open_folder(&f).is_err()
        {
            l.error = Some(text::tx().action_failed.to_string());
        }
        l.notice = None;
    }
}

/// The "…'ten sürdür" chip over a hovered card's thumbnail, play disc, bars.
fn paint_thumb(
    l: &Launcher,
    ui: &egui::Ui,
    t: &Tokens,
    row: &Listing,
    job: Option<&JobView>,
    r: Rect,
    hovered: bool,
) {
    let radius = CornerRadius::same(THUMB_RADIUS as u8);
    match l.thumbs.get(&row.id) {
        _ if is_local(row) => {
            ui.painter().rect_filled(r, radius, t.raised);
            ui.painter().text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                local_icon(row),
                crate::gui::ui::icon_font(48.0),
                t.text3,
            );
        }
        Some(Some(tex)) => {
            egui::Image::from_texture((tex.id(), tex.size_vec2()))
                .corner_radius(radius)
                .paint_at(ui, r);
        }
        _ => {
            ui.painter().rect_filled(r, radius, t.surface);
        }
    }
    let p = ui.painter();
    if let Some(d) = row.duration_secs {
        let font = crate::gui::ui::medium(13.0);
        let g = p.layout_no_wrap(fmt_duration(d), font, Color32::WHITE);
        let chip = Rect::from_min_size(
            pos2(
                r.right() - 8.0 - g.size().x - 12.0,
                r.bottom() - 12.0 - g.size().y - 4.0,
            ),
            g.size() + vec2(12.0, 4.0),
        );
        p.rect_filled(chip, 4.0, Color32::from_black_alpha(190));
        p.galley(chip.min + vec2(6.0, 2.0), g, Color32::WHITE);
    }
    // Translated part: a plain 2 px line; still translating: dashed.
    let (f, translating) = coverage(row, job);
    let ly = r.bottom() - 3.0;
    let split = r.left() + r.width() * f;
    if f > 0.0 {
        p.rect_filled(
            Rect::from_min_max(pos2(r.left(), ly - 1.0), pos2(split, ly + 1.0)),
            0.0,
            t.accent,
        );
    }
    if translating && split < r.right() {
        for s in Shape::dashed_line(
            &[pos2(split, ly), pos2(r.right(), ly)],
            Stroke::new(2.0_f32, Color32::from_white_alpha(110)),
            5.0,
            4.0,
        ) {
            p.add(s);
        }
    }
    // Watched part, on hover only.
    if hovered && let Some(w) = progress_fraction(row) {
        let bar = Rect::from_min_max(
            pos2(r.left(), r.bottom() - 4.0),
            pos2(r.left() + r.width() * w, r.bottom()),
        );
        p.rect_filled(bar, 0.0, t.text);
    }
    if hovered {
        let c = r.center();
        p.circle_filled(c, 26.0, Color32::from_white_alpha(240));
        p.add(Shape::convex_polygon(
            vec![
                pos2(c.x - 6.0, c.y - 10.0),
                pos2(c.x - 6.0, c.y + 10.0),
                pos2(c.x + 11.0, c.y),
            ],
            Color32::from_rgb(0x11, 0x13, 0x16),
            Stroke::NONE,
        ));
        if row.position_secs > 0 {
            let g = p.layout_no_wrap(
                text::resume_from(row.position_secs),
                crate::gui::ui::medium(13.0),
                Color32::WHITE,
            );
            let chip = Rect::from_min_size(r.min + vec2(8.0, 8.0), g.size() + vec2(16.0, 8.0));
            p.rect_filled(chip, 6.0, Color32::from_black_alpha(200));
            p.galley(chip.min + vec2(8.0, 4.0), g, Color32::WHITE);
        }
    }
}

/// One row of grey placeholder cards, the same height as real ones.
fn skeleton_row(ui: &mut egui::Ui, t: &Tokens, cw: f32, cols: usize, card_w: f32) {
    let h = grid::card_height(card_w);
    let (row, _) = ui.allocate_exact_size(vec2(cw, h), Sense::hover());
    let p = ui.painter();
    let bar = |r: Rect| p.rect_filled(r, 4.0, t.surface);
    for i in 0..cols {
        let x = row.left() + i as f32 * (card_w + grid::GAP_X);
        let thumb = Rect::from_min_size(pos2(x, row.top()), vec2(card_w, card_w * 9.0 / 16.0));
        p.rect_filled(thumb, CornerRadius::same(THUMB_RADIUS as u8), t.surface);
        let ty = thumb.bottom() + grid::TITLE_TOP;
        bar(Rect::from_min_size(
            pos2(x, ty + 2.0),
            vec2(card_w * 0.85, 14.0),
        ));
        bar(Rect::from_min_size(
            pos2(x, ty + 22.0),
            vec2(card_w * 0.55, 14.0),
        ));
        let cy = ty + grid::TITLE_H + grid::CHANNEL_TOP;
        p.circle_filled(pos2(x + 10.0, cy + 10.0), 10.0, t.surface);
        bar(Rect::from_min_size(
            pos2(x + 28.0, cy + 4.0),
            vec2(80.0, 12.0),
        ));
        let sy = row.bottom() - grid::ROW_H + (grid::ROW_H - 27.0) / 2.0;
        p.rect_filled(
            Rect::from_min_size(pos2(x, sy), vec2(96.0, 27.0)),
            CornerRadius::same(255),
            t.surface,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::Cache;
    use crate::cache::Meta;

    fn row(id: &str, title: &str, langs: &[(&str, bool)]) -> Listing {
        Listing {
            id: id.into(),
            meta: Some(Meta {
                title: title.into(),
                ..Meta::default()
            }),
            langs: langs.iter().map(|(l, c)| ((*l).into(), *c)).collect(),
            bytes: 0,
            legacy: false,
            position_secs: 0,
            thumbnail: None,
            duration_secs: None,
            covered_secs: Default::default(),
            job: None,
            prev_langs: vec![],
            channel_name: None,
            channel_url: None,
            channel_avatar: None,
        }
    }

    fn job(id: &str, state: JobState) -> JobView {
        JobView {
            video_id: id.into(),
            state,
            percent: None,
            error: None,
        }
    }

    #[test]
    fn main_button_keeps_the_direction_chosen_in_the_menu() {
        let tmp = tempfile::tempdir().unwrap();
        let mut l = Launcher::new(&egui::Context::default(), Cache::new(tmp.path().into()));
        let (langs, default_dir) = ((None, None), ("tr".to_string(), "en".to_string()));
        let env = Env {
            jobs: &[],
            can_play: true,
            langs: &langs,
            default_dir: &default_dir,
        };
        l.input = "https://www.youtube.com/watch?v=dQw4w9WgXcQ".into();
        l.watch_dir = Some(("en".into(), "tr".into()));
        match primary(&mut l, &env, &None, false) {
            Some(LibraryAction::Open { from, to, .. }) => {
                assert_eq!((from.as_deref(), to.as_deref()), (Some("en"), Some("tr")));
            }
            _ => panic!("expected Open"),
        }
        // One-off: the choice is spent.
        assert!(l.watch_dir.is_none());
        l.input = "https://www.youtube.com/watch?v=dQw4w9WgXcQ".into();
        l.watch_dir = Some(("en".into(), "tr".into()));
        match primary(&mut l, &env, &None, true) {
            Some(LibraryAction::Enqueue { from, to, .. }) => {
                assert_eq!((from.as_deref(), to.as_deref()), (Some("en"), Some("tr")));
            }
            _ => panic!("expected Enqueue"),
        }
    }

    #[test]
    fn counts_split_rows_by_filter() {
        let rows = vec![
            row("a", "a", &[("tr", false)]),
            row("b", "b", &[("tr", false)]),
            row("c", "c", &[("tr", false)]),
            row("d", "d", &[("tr", true)]),
            row("e", "e", &[("tr", true)]),
            row("f", "f", &[]),
        ];
        let jobs = vec![
            job("a", JobState::Running),
            job("b", JobState::Queued),
            job("c", JobState::Failed),
        ];
        assert_eq!(counts(&rows, &jobs), [6, 2, 2, 1]);
        assert_eq!(filter_of(&rows[5], None), Filter::All);
        // A paused job is "Sürüyor"; a cancelled one falls back to its cache.
        assert_eq!(
            filter_of(&rows[3], Some(&job("d", JobState::Paused))),
            Filter::Running
        );
        assert_eq!(
            filter_of(&rows[3], Some(&job("d", JobState::Cancelled))),
            Filter::Ready
        );
    }

    #[test]
    fn search_folds_turkish_case() {
        assert!(matches_search(&row("a", "Işık hızı", &[]), "ışık"));
        assert!(matches_search(&row("a", "İstanbul", &[]), "istanbul"));
        assert!(matches_search(&row("a", "istanbul", &[]), "İSTANBUL"));
        assert!(matches_search(&row("a", "x", &[]), "  "));
        assert!(!matches_search(&row("a", "Işık", &[]), "isik"));
        let mut r = row("a", "Başlık", &[]);
        r.channel_name = Some("Fireship".into());
        assert!(matches_search(&r, "fireship"));
    }

    #[test]
    fn card_height_same_without_channel() {
        // The height is a function of the card width alone: a row with channel
        // info and one without take exactly the same room.
        let mut with = row("a", "t", &[]);
        with.channel_name = Some("Kanal".into());
        let without = row("b", "t", &[]);
        for w in [240.0_f32, 301.6, 400.0] {
            let h = |_: &Listing| grid::card_height(w);
            assert_eq!(h(&with), h(&without));
        }
    }

    #[test]
    fn filter_chips_never_dropped() {
        let narrow = chip_row_layout(&[120.0; 4], 480.0);
        assert_eq!(narrow.count, 4);
        assert!(narrow.scroll);
        let wide = chip_row_layout(&[90.0; 4], 604.0);
        assert_eq!(wide.count, 4);
        assert!(!wide.scroll);
    }

    #[test]
    fn queue_position_counts_queued_jobs_only() {
        let jobs = vec![
            job("r", JobState::Running),
            job("a", JobState::Queued),
            job("b", JobState::Queued),
        ];
        assert_eq!(queue_pos(&jobs, "a"), Some(1));
        assert_eq!(queue_pos(&jobs, "b"), Some(2));
        assert_eq!(queue_pos(&jobs, "r"), None);
    }

    #[test]
    fn local_card_shows_local_row_and_placeholder() {
        let _g = crate::i18n::test_lock(crate::i18n::Lang::Tr);
        let mut r = row("local-3f2a9c1d5b7e8a40", "Gezi.mkv", &[]);
        assert!(is_local(&r));
        assert!(!is_local(&row("abcdefghijk", "x", &[])));
        // An 11-character id is a YouTube id even when it starts with "local-".
        assert!(!is_local(&row("local-abcde", "x", &[])));
        assert_eq!(local_icon(&r), ph::FILE_VIDEO);
        r.meta.as_mut().unwrap().source = "/home/u/Music/Podcast.MP3".into();
        assert_eq!(local_icon(&r), ph::FILE_AUDIO);
        assert_eq!(text::tx().local_file, "Yerel dosya");
        drop(_g);
        let _g = crate::i18n::test_lock(crate::i18n::Lang::En);
        assert_eq!(text::tx().local_file, "Local file");
    }

    /// Diagnosis (a): the card's title, channel and status rows follow Figma
    /// (first title line 14 px under the picture, channel row at +60, status
    /// row at +82), and the pieces add up to the card height.
    #[test]
    fn card_rows_follow_the_figma_offsets() {
        let w = 301.6_f32;
        let thumb = w * 9.0 / 16.0;
        let title = grid::TITLE_TOP;
        let channel = title + grid::TITLE_H + grid::CHANNEL_TOP;
        let status = channel + grid::CHANNEL_H + grid::CHANNEL_GAP;
        assert_eq!((title, channel, status), (10.0, 59.0, 81.0));
        assert!((grid::card_height(w) - (thumb + status + grid::ROW_H)).abs() < 0.01);
        assert_eq!(grid::TITLE_LH * 2.0, grid::TITLE_H);
    }
}
