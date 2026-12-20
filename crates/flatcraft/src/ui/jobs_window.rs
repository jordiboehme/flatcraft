//! The jobs list: one window with the jobs of this run on top (running,
//! paused, waiting for you, in line) and the latest jobs that ended
//! below, newest first, from the cut log, so they survive a restart. How
//! many ended jobs show is the person's choice in Settings (the last few
//! jobs, or the jobs of the last few days, [`flatcraft_engine::prefs::JobsListLimit`]); every job
//! stays in the journal. A table: thumbnail,
//! Job, Machine, State, When and Rating, with the filters All, Running
//! (every job that is not finished), Done and Failed (failed or stopped).
//!
//! Row actions are the Machines panel's ([`super::machines_panel::JobAsk`]):
//! Pause, Resume, Stop (asks first), Cancel, the way back to a job that
//! waits for you; after a done file job the button that shows the file
//! (dimmed when it is gone); "Rate..." for a done cut on a plotter that
//! nobody rated, which opens "How did it go?" ([`super::outcome`]).
//!
//! "Open the journal" beside Clear closes the list and opens the Journal
//! ([`super::journal_window`]), which has every job.
//!
//! It opens from the panel's "All jobs" and counts as a window for the
//! document's keys and the menus. The dialogs it opens itself (the Stop
//! question, the start check, "How did it go?") show over it; Escape
//! closes it only when none of them, no text field and no menu has the
//! keys. Rows are built again only when the jobs changed (not their
//! progress, which the live rows take as it comes), the cut log, the
//! Developer switch or the jobs list's limit changed; thumbnails are decoded and files looked for
//! once per row and opening. The runner is only called with the session
//! lock released.

use std::path::PathBuf;

use egui::{Align, Layout, Rect, RichText, Sense, Ui, Vec2, pos2, vec2};
use flatcraft_engine::jobs::state::{CheckReason, JobPhase, JobState, JobView};

use super::groups::card;
use super::icons::Icon;
use super::jobs::tree::{End, JobRow};
use super::jobs::{
    CANCELLED_AT_PLOTTER, CLEAR, CLEAR_CARD, Cache, DONE, FAILED, MISSING, NOT_RATED, OPEN_JOURNAL,
    OPEN_JOURNAL_CARD, RATE, RATE_HINT, ROW_H, STEPS_CARD, STOPPED, THUMB, UNDO_CLEAR,
    UNDO_CLEAR_CARD, cancelled_card, picture, steps_text,
};
use super::machines_panel::{self, JobAsk};
use super::metrics;
use super::outcome;
use super::theme::Tokens;
use super::{Action, FlatCraftApp, IconLook, icon_button, lock};

// ---------------------------------------------------------------- texts

/// The window's title.
pub const TITLE: &str = "Jobs";
/// The accessible name of the ×.
pub const CLOSE_NAME: &str = "Close Jobs";
const CLOSE_HINT: &str = "Closes the jobs list. Escape closes it too. Your jobs go on.";
/// The filters.
pub const ALL: &str = "All";
const ALL_HINT: &str = "Shows the jobs going on now and the latest ones that ended, as many as Settings > Cutting > Jobs list shows. The journal has every job.";
pub const RUNNING: &str = "Running";
const RUNNING_HINT: &str =
    "Shows the jobs that are not finished: cutting, paused, waiting for you or in line.";
const DONE_HINT: &str = "Shows the jobs that went through to the end.";
const FAILED_HINT: &str = "Shows the jobs that did not finish: a send that failed, a job you stopped, or one cancelled on the plotter.";
/// The column heads.
pub const COL_JOB: &str = "Job";
pub const COL_MACHINE: &str = "Machine";
pub const COL_STATE: &str = "State";
pub const COL_WHEN: &str = "When";
pub const COL_RATING: &str = "Rating";
const SHOW_HINT: &str = "Opens the folder of the file this job wrote, with the file selected.";
/// The When of a job that is going on.
pub const NOW: &str = "Now";
/// Why Clear is dimmed.
pub const NOTHING_TO_CLEAR: &str = "No finished jobs from this session to clear yet.";
const NO_JOBS: &str = "No jobs yet. Send one from Prepare, and it shows up here.";
const NONE_HERE: &str = "No jobs here. Pick All to see every job.";

// ---------------------------------------------------------------- sizes

/// The window's size on a large screen (a fixed size, see
/// docs/design/ui-rules.md).
const SIZE: Vec2 = vec2(1040.0, 600.0);
/// The columns (fixed sizes, see docs/design/ui-rules.md); the actions
/// take the rest.
const JOB_W: f32 = 184.0;
const MACHINE_W: f32 = 152.0;
const STATE_W: f32 = 180.0;
const WHEN_W: f32 = 112.0;
const RATING_W: f32 = 88.0;
const PAD: f32 = metrics::WINDOW_PAD;
const BAR: f32 = metrics::WINDOW_BAR;
const MARGIN: f32 = metrics::SPACE_16;

/// Room the actions keep in a narrow window: "Open the start check"
/// and Cancel side by side.
const ACTIONS_W: f32 = 216.0;

/// The widths of the columns that give way in a narrow window.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Cols {
    job: f32,
    machine: f32,
    state: f32,
}

/// The columns in a table `width` wide: Job, Machine and State at their
/// size, or narrower together so the actions keep [`ACTIONS_W`].
fn columns(width: f32, gap: f32) -> Cols {
    let fixed = THUMB + WHEN_W + RATING_W + 6.0 * gap;
    let flex = JOB_W + MACHINE_W + STATE_W;
    let share = ((width - fixed - ACTIONS_W) / flex).clamp(0.0, 1.0);
    Cols {
        job: JOB_W * share,
        machine: MACHINE_W * share,
        state: STATE_W * share,
    }
}

/// The window's size on a screen of `screen`.
pub fn window_size(screen: Vec2) -> Vec2 {
    SIZE.min(screen - vec2(2.0 * MARGIN, 2.0 * MARGIN))
}

// ---------------------------------------------------------------- state

/// Which rows show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    /// Every job that is not finished.
    Running,
    Done,
    /// Failed or stopped.
    Failed,
}

impl Filter {
    const EVERY: [Filter; 4] = [Filter::All, Filter::Running, Filter::Done, Filter::Failed];

    fn label(self) -> &'static str {
        match self {
            Filter::All => ALL,
            Filter::Running => RUNNING,
            Filter::Done => DONE,
            Filter::Failed => FAILED,
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Filter::All => ALL_HINT,
            Filter::Running => RUNNING_HINT,
            Filter::Done => DONE_HINT,
            Filter::Failed => FAILED_HINT,
        }
    }

    fn holds(self, end: &End) -> bool {
        match self {
            Filter::All => true,
            Filter::Running => *end == End::Active,
            Filter::Done => *end == End::Done,
            Filter::Failed => {
                matches!(end, End::Failed(_) | End::Stopped | End::CancelledAtPlotter)
            }
        }
    }
}

/// The jobs list window: open or not, its filter and where it was
/// drawn. Its rows are [`super::jobs::JobsState`]'s.
#[derive(Debug, Default)]
pub struct JobsWindow {
    pub open: bool,
    pub filter: Filter,
    /// Where the window was drawn last frame.
    pub rect: Option<Rect>,
    /// At the end of the last frame a text field or a menu had the keys:
    /// that Escape was theirs.
    keys_taken: bool,
    /// Opened since the rows were last pumped: files and pictures are
    /// looked at again ([`FlatCraftApp::pump_jobs`]).
    pub(crate) fresh: bool,
}

impl JobsWindow {
    /// Opens the window. Files and pictures are looked at again.
    pub fn show(&mut self) {
        self.open = true;
        self.fresh = true;
    }

    fn close(&mut self) {
        self.open = false;
        self.rect = None;
        self.keys_taken = false;
    }
}

// ---------------------------------------------------------------- texts of a row

/// The state line of a live job, and whether it waits for the person.
fn live_state(j: &JobView) -> (String, bool) {
    let count = j.steps.len();
    let at = |step: usize, progress: f64| {
        if count > 1 {
            machines_panel::step_line(step, count, progress)
        } else {
            machines_panel::percent(progress)
        }
    };
    match &j.state {
        // A plotter over USB: what goes down the cable, then what the
        // plotter does with it.
        JobState::Running {
            step,
            progress,
            left_s,
            phase,
        } if j.usb => match phase {
            JobPhase::Sending => (format!("Sending {}", at(*step, *progress)), false),
            JobPhase::Cutting if count > 1 => (
                machines_panel::of_step(*step, count, &machines_panel::cut_left(*left_s)),
                false,
            ),
            JobPhase::Cutting => (machines_panel::cut_left(*left_s), false),
            JobPhase::PausedOnPlotter => (machines_panel::PAUSED_ON_PLOTTER.to_string(), true),
        },
        JobState::Running { step, progress, .. } => {
            (format!("Cutting {}", at(*step, *progress)), false)
        }
        JobState::Paused { step, progress } => {
            (format!("Paused at {}", at(*step, *progress)), true)
        }
        JobState::Waiting(c) => (
            match c.reason {
                CheckReason::Folder => machines_panel::WAITING_FOLDER,
                CheckReason::NextStep => machines_panel::WAITING_STEP,
                _ => machines_panel::WAITING_CHECK,
            }
            .to_string(),
            true,
        ),
        JobState::Preparing => (machines_panel::PREPARING.to_string(), false),
        _ => (machines_panel::QUEUED.to_string(), false),
    }
}

/// What the person asked for in the window this frame.
enum Do {
    Close,
    Filter(Filter),
    Job(JobAsk),
    Reveal(PathBuf),
    Rate(String),
    Clear,
    Undo,
    OpenJournal,
}

// ---------------------------------------------------------------- drawing

/// A cell of `w` points in a row.
fn cell<R>(ui: &mut Ui, w: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.allocate_ui_with_layout(vec2(w, ROW_H), Layout::left_to_right(Align::Center), |ui| {
        ui.set_width(w);
        ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
        add(ui)
    })
    .inner
}

/// A text in a cell, cut short with "..." when it is too long.
fn text(ui: &mut Ui, text: RichText) -> egui::Response {
    ui.add(egui::Label::new(text).truncate())
}

/// A small text button with its card and an optional reason that dims
/// it.
fn button(ui: &mut Ui, label: &str, hint: &str, why: Option<&str>) -> bool {
    let r = ui.add_enabled(why.is_none(), egui::Button::new(label));
    card(&r, label, hint, why, false);
    r.clicked()
}

fn row_ui(
    ui: &mut Ui,
    t: &Tokens,
    st: &mut Cache,
    row: &JobRow,
    cols: Cols,
    (now, tz): (u64, &jiff::tz::TimeZone),
    out: &mut Vec<Do>,
) {
    ui.horizontal(|ui| {
        ui.set_height(ROW_H);
        let tex = st.thumb(ui.ctx(), row);
        cell(ui, THUMB, |ui| picture(ui, t, tex));
        cell(ui, cols.job, |ui| {
            text(ui, RichText::new(&row.name).color(t.text).strong());
        });
        cell(ui, cols.machine, |ui| {
            text(ui, RichText::new(&row.machine).color(t.text_dim));
        });
        cell(ui, cols.state, |ui| match (&row.live, &row.end) {
            (Some(j), _) => {
                let (line, waits) = live_state(j);
                let ink = if waits { t.warn_text } else { t.text };
                let r = text(ui, RichText::new(line).color(ink));
                if let Some(steps) = steps_text(&j.steps) {
                    card(&r, STEPS_CARD, &steps, None, false);
                }
            }
            (None, End::Failed(why)) => {
                let r = text(ui, RichText::new(FAILED).color(t.warn_text));
                card(&r, FAILED, why, None, false);
            }
            (None, End::Stopped) => {
                text(ui, RichText::new(STOPPED).color(t.text_dim));
            }
            (None, End::CancelledAtPlotter) => {
                let r = text(ui, RichText::new(CANCELLED_AT_PLOTTER).color(t.text_dim));
                card(
                    &r,
                    CANCELLED_AT_PLOTTER,
                    &cancelled_card(row.not_sent),
                    None,
                    false,
                );
            }
            (None, _) => {
                text(ui, RichText::new(DONE).color(t.text));
            }
        });
        cell(ui, WHEN_W, |ui| {
            let when = match (&row.live, u64::try_from(row.at)) {
                (Some(_), _) => NOW.to_string(),
                (None, Ok(then)) => super::home::ago_title(now, then),
                (None, Err(_)) => String::new(),
            };
            let r = text(ui, RichText::new(&when).color(t.text_dim));
            // A finished job's card has the full date.
            if row.live.is_none()
                && !when.is_empty()
                && let Ok(ts) = jiff::Timestamp::from_second(row.at)
            {
                let full = super::journal_window::sent_at(ts, tz);
                card(&r, &when, &full, None, false);
            }
        });
        cell(ui, RATING_W, |ui| {
            if let Some((word, what)) = &row.rating {
                let r = text(ui, RichText::new(*word).color(t.text));
                card(&r, word, what, None, false);
            } else if let Some(why) = row.not_rated {
                let r = text(ui, RichText::new(NOT_RATED).color(t.text_dim));
                card(&r, NOT_RATED, why, None, false);
            }
        });
        // The actions take the rest.
        ui.horizontal(|ui| {
            if let Some(j) = &row.live {
                for ask in machines_panel::job_buttons(ui, j) {
                    out.push(Do::Job(ask));
                }
                return;
            }
            if let Some(file) = &row.file {
                let why = (!st.there(file)).then_some(MISSING);
                if button(ui, super::files::show_in_label(), SHOW_HINT, why) {
                    out.push(Do::Reveal(file.clone()));
                }
            }
            if let Some(entry) = &row.rate
                && button(ui, RATE, RATE_HINT, None)
            {
                out.push(Do::Rate(entry.clone()));
            }
        });
    });
}

/// Draws the window and returns what the person asked for.
fn draw(ctx: &egui::Context, app: &mut FlatCraftApp) -> Vec<Do> {
    let mut out = Vec::new();
    let t = app.tokens;
    let now = (app.wall_clock)()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    // Looked up once a frame, for the full dates in the When cards.
    let tz = jiff::tz::TimeZone::system();
    // Escape closes the window, unless a text field, a menu or a dialog
    // it opened has it.
    let others = super::dialog_open(app);
    let w = &mut app.ui.jobs_list;
    let st = &mut app.ui.jobs;
    let idle = !w.keys_taken && !ctx.egui_wants_keyboard_input() && !egui::Popup::is_any_open(ctx);
    let size = window_size(ctx.content_rect().size());
    let shown: Vec<usize> = st
        .rows
        .iter()
        .enumerate()
        .filter(|(_, r)| w.filter.holds(&r.end))
        .map(|(i, _)| i)
        .collect();
    let frame = egui::Frame::new()
        .fill(t.panel)
        .stroke(egui::Stroke::new(metrics::HAIRLINE, t.border))
        .corner_radius(t.ribbon_radius * 3)
        .inner_margin(0);
    let modal = egui::Modal::new(egui::Id::unique("flatcraft-jobs-window"))
        .frame(frame)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            w.rect = Some(rect);
            let header = Rect::from_min_size(rect.min, vec2(size.x, BAR));
            let body = Rect::from_min_max(pos2(rect.left(), header.bottom()), rect.max);
            let stroke = egui::Stroke::new(metrics::HAIRLINE, t.border);
            ui.painter().hline(rect.x_range(), header.bottom(), stroke);
            ui.painter().text(
                pos2(header.left() + PAD, header.center().y),
                egui::Align2::LEFT_CENTER,
                TITLE,
                metrics::title(),
                t.text,
            );
            let title = ui.interact(
                header,
                egui::Id::unique("flatcraft-jobs-title"),
                Sense::hover(),
            );
            title.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, TITLE));
            let x_rect = Rect::from_center_size(
                pos2(
                    header.right() - metrics::CLOSE_INSET - metrics::CLOSE_BUTTON / 2.0,
                    header.center().y,
                ),
                Vec2::splat(metrics::CLOSE_BUTTON),
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(x_rect), |ui| {
                let x = icon_button(
                    ui,
                    Icon::Close,
                    IconLook::Flat,
                    CLOSE_NAME,
                    CLOSE_HINT,
                    None,
                );
                if x.clicked() {
                    out.push(Do::Close);
                }
            });
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(body.shrink2(vec2(PAD, metrics::SPACE_12)))
                    .layout(Layout::top_down(Align::Min)),
                |ui| {
                    ui.set_clip_rect(body);
                    let cols = columns(ui.available_width(), ui.spacing().item_spacing.x);
                    // The filters, and Clear on the right.
                    let can_clear = st.can_clear();
                    let undo = st.can_undo();
                    ui.horizontal(|ui| {
                        for f in Filter::EVERY {
                            let on = w.filter == f;
                            let r = ui.add(egui::Button::new(f.label()).selected(on));
                            card(&r, f.label(), f.hint(), None, false);
                            if r.clicked() && !on {
                                out.push(Do::Filter(f));
                            }
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if undo && button(ui, UNDO_CLEAR, UNDO_CLEAR_CARD, None) {
                                out.push(Do::Undo);
                            }
                            // Beside Undo clear only once there is
                            // something new to clear: a new Clear takes
                            // the undo's place.
                            if (!undo || can_clear)
                                && button(
                                    ui,
                                    CLEAR,
                                    CLEAR_CARD,
                                    (!can_clear).then_some(NOTHING_TO_CLEAR),
                                )
                            {
                                out.push(Do::Clear);
                            }
                            if button(ui, OPEN_JOURNAL, OPEN_JOURNAL_CARD, None) {
                                out.push(Do::OpenJournal);
                            }
                        });
                    });
                    ui.add_space(metrics::SPACE_8);
                    // The column heads.
                    ui.horizontal(|ui| {
                        cell(ui, THUMB, |_| {});
                        for (head, w) in [
                            (COL_JOB, cols.job),
                            (COL_MACHINE, cols.machine),
                            (COL_STATE, cols.state),
                            (COL_WHEN, WHEN_W),
                            (COL_RATING, RATING_W),
                        ] {
                            cell(ui, w, |ui| {
                                text(
                                    ui,
                                    RichText::new(head)
                                        .font(metrics::caption())
                                        .color(t.text_dim),
                                );
                            });
                        }
                    });
                    let line = ui.cursor().top();
                    ui.painter().hline(ui.max_rect().x_range(), line, stroke);
                    if shown.is_empty() {
                        ui.add_space(metrics::SPACE_8);
                        let empty = if st.rows.is_empty() {
                            NO_JOBS
                        } else {
                            NONE_HERE
                        };
                        ui.label(RichText::new(empty).color(t.text_dim));
                        return;
                    }
                    // No room between rows, set before `show_rows`: it
                    // counts a row as ROW_H plus this spacing.
                    ui.spacing_mut().item_spacing.y = 0.0;
                    egui::ScrollArea::vertical()
                        .id_salt("flatcraft-jobs-rows")
                        .auto_shrink([false, false])
                        .show_rows(ui, ROW_H, shown.len(), |ui, range| {
                            for &i in &shown[range] {
                                let row = &st.rows[i];
                                ui.push_id(&row.key, |ui| {
                                    row_ui(ui, &t, &mut st.cache, row, cols, (now, &tz), &mut out);
                                });
                            }
                        });
                },
            );
        });
    if idle
        && !others
        && modal.is_top_modal
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        out.push(Do::Close);
    }
    w.keys_taken = ctx.egui_wants_keyboard_input() || egui::Popup::is_any_open(ctx);
    out
}

// ---------------------------------------------------------------- app

impl FlatCraftApp {
    /// Draws the jobs list while it is open and does what the person
    /// asked for, with the session lock released.
    pub(crate) fn jobs_window(&mut self, ctx: &egui::Context) {
        if !self.ui.jobs_list.open {
            return;
        }
        // Opened since the last pump (by "All jobs" after this frame's
        // pump): files and pictures are looked at again before drawing.
        if self.ui.jobs_list.fresh {
            self.pump_jobs();
        }
        let asked = draw(ctx, self);
        for a in asked {
            match a {
                Do::Close => {
                    self.close_jobs_list();
                    return;
                }
                Do::Filter(f) => self.ui.jobs_list.filter = f,
                Do::Job(ask) => self.act_on_job(ask),
                Do::Reveal(file) => self.apply(ctx, vec![Action::Reveal(file)]),
                Do::Rate(entry) => self.rate(&entry),
                Do::Clear => {
                    self.ui.jobs.clear();
                    self.pump_jobs();
                }
                Do::Undo => {
                    self.ui.jobs.undo_clear();
                    self.pump_jobs();
                }
                Do::OpenJournal => {
                    self.open_journal();
                    ctx.request_repaint();
                    return;
                }
            }
            ctx.request_repaint();
        }
    }

    /// Closes the jobs list: the undo of its Clear and its pictures go.
    pub(crate) fn close_jobs_list(&mut self) {
        self.ui.jobs_list.close();
        self.ui.jobs.closed();
    }

    /// "Rate..." of a row: opens "How did it go?" for the cut log entry
    /// `entry`, read again, when it can still be rated and no other dialog
    /// is open.
    pub(crate) fn rate(&mut self, entry: &str) {
        if super::dialog_open(self) {
            return;
        }
        let s = lock(&self.session);
        let log = s.cut_log();
        let asked = log
            .get(entry)
            .filter(|e| outcome::can_rate(e))
            .and_then(|e| outcome::RatingDialog::about(e, &s));
        drop(s);
        if let Some(d) = asked {
            self.ui.outcome = Some(d);
        }
    }
}
