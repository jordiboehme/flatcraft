//! The Jobs panel on the right of Jobs: its header, then in a scroll area
//! the cut list ([`super::cut_list`]) and the jobs as a tree, grouped Now,
//! Next and Recent (an empty group is left out). While something is ticked,
//! the foot of the ticked designs stands under them ([`super::together`]). A plotter over USB that
//! needs the person and has no job (a reset, Eject, "Is it done?") gets a
//! machine row at the top of Now with the line and the button the Machines
//! panel shows.
//!
//! A job row: its caret, the material colours of its steps (small squares
//! with a thin edge), its name and, right-aligned, its state word, with
//! "<machine> · <size>" under it. A live job (Now and Next) has Pause or
//! Resume, Stop and Cancel at its right end, each dimmed with its reason
//! when it does not apply. A picked job that ended shows Rate..., the
//! button that shows its file, "Run it again" and "Use these settings"
//! under it; while one of its steps is picked, "Run it again" stands under
//! that step. Open rows show their
//! steps, indented: the waiting one with an amber dot and "Waits for
//! you", and under it the job's start check card
//! ([`crate::ui::start_check::card_ui`]) or, for a folder wait, "Pick a
//! folder". Under the step a plotter over USB runs, what was sent and what
//! the plotter cuts apart, or that it is paused on its touchscreen
//! ([`watch_lines`]). A click picks a row ([`super::Pick`]); the caret
//! opens or closes a job, but a job that waits for the person and the
//! picked job stay open ([`super::is_open`]). Every row, group and button has a hover
//! card. What a click asks for is done after drawing
//! ([`FlatCraftApp::jobs_panel`](super::super::FlatCraftApp)).

use egui::{RichText, Ui};
use flatcraft_engine::cut_list::CutDesign;
use flatcraft_engine::cutlog::CLOSED_WHILE_CUT;
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::jobs::state::{CheckReason, JobPhase, JobState, JobView, StepState};

use super::cut_list::{self, Cell, CutAsk};
use super::together;
use super::tree::{
    Earlier, End, Group, JobRow, RowKey, Source, StepRow, Swatch, mark_text, size_text,
};
use super::{
    Ask, CANCELLED_AT_PLOTTER, DONE, END_UNKNOWN, FAILED, JobsState, MISSING, NOT_QUEUED,
    NOT_RATED, Pick, RATE, RATE_HINT, STOPPED, again, cancelled_card, is_open,
};
use crate::ui::frame::FrameCx;
use crate::ui::groups::{self, card};
use crate::ui::icons::Icon;
use crate::ui::machines_panel::{self as mp, JobAsk, JobVerb, Marked, Status};
use crate::ui::metrics;
use crate::ui::rails::{self, Dot, Side, SidePanel, Summary};
use crate::ui::save_file;
use crate::ui::settings::set_name;
use crate::ui::start_check::{self, StartChecks};
use crate::ui::theme::{self, Tokens};
use crate::ui::{Action, IconLook, small_icon_button, toasts};

// ---------------------------------------------------------------- texts

/// The state word of a step of a job that was saved as a file.
pub const SAVED_STEP: &str = "Saved";

/// What the panel says while there is no job.
pub const EMPTY: &str = "No jobs yet. Send one from Prepare, and it shows up here.";
/// The group headings and their cards.
pub const NOW_TITLE: &str = "NOW";
pub const NOW_CARD: &str = "Jobs on a machine right now: running, paused, or waiting for you.";
pub const NEXT_TITLE: &str = "NEXT";
pub const NEXT_CARD: &str = "Jobs that wait their turn behind another job on the same machine.";
pub const RECENT_TITLE: &str = "RECENT";
pub const RECENT_CARD: &str = "The latest jobs that ended, as many as Settings > Jobs > Recent jobs says.\nFor each job that can run again, FlatCraft keeps the data to run it again and its design, until the job is too old for this list. The journal keeps every job with its settings.";
/// The state words of a row.
pub const WAITS: &str = "Waits for you";
pub const PICK_FOLDER: &str = "Pick a folder";
pub const PAUSED: &str = "Paused";
pub const PREPARING: &str = "Getting ready...";
pub const UP_NEXT: &str = "Up next";
/// The state word of a step that has not run yet in a live job.
pub const TO_COME: &str = "To come";
/// The state word of a step of an ended job that was never sent.
pub const NOT_SENT: &str = "Not sent";
/// The line of a row's card when its size is not known.
pub const NO_SIZE: &str = "FlatCraft 0.3 and earlier did not keep the size of a cut.";
/// The accessible name of a material colour square starts so.
pub const SWATCH_NAME: &str = "Material colour";
/// The card of a material colour square, under "Material colour: red".
pub const SWATCH_CARD: &str = "The colour of the sheet to load, or of the pen to put in.";
/// The card of a caret.
pub const CARET_CARD: &str =
    "Shows or hides the steps of this job: the material, the size and the state of each.";
/// Why a caret cannot close its job.
pub const STAYS_OPEN_WAITS: &str = "This job waits for you at one of its steps, so it stays open until it goes on or you cancel it.";
pub const STAYS_OPEN_PICKED: &str =
    "This is the picked job, so it stays open. Pick another job to close it.";
/// Why the panel's fold button is dimmed while a job waits for the person
/// ([`rails::Panels::jobs_wait`]).
pub const FOLD_WAITS: &str = "A job waits for you in this panel, so it stays open. Start the job, cancel it or pick its folder, and you can fold the panel again.";
/// The verbs of a live row's buttons ([`action_name`]).
pub const PAUSE: &str = mp::PAUSE;
pub const RESUME: &str = mp::RESUME;
pub const STOP: &str = mp::STOP;
pub const CANCEL: &str = mp::CANCEL;
/// Why Pause is dimmed on a job that does not cut.
pub const NOT_CUTTING: &str =
    "Pause works while a job runs. This one does not run right now, so there is nothing to pause.";
/// Why Stop is dimmed on a job that did not start.
pub const NOT_STARTED: &str =
    "Nothing of this job ran yet, so there is nothing to stop. Cancel takes it out of the line.";
/// The card of the button that shows a job's file.
pub const SHOW_HINT: &str = "Opens the folder of the file this job wrote, with the file selected.";
/// The card of a machine row.
pub const MACHINE_CARD: &str = "This plotter has no job, but it needs you before the next one. The line under it says what to do.\nPress the button once you did it.";
/// The most material colour squares a job row shows; the rest is "+n".
pub const MAX_SWATCHES: usize = 4;

/// The name of the caret of job `name`, by whether it is `open`.
pub fn caret_name(name: &str, open: bool) -> String {
    if open {
        format!("Hide the steps of {name}")
    } else {
        format!("Show the steps of {name}")
    }
}

/// The name of a live row's button: the verb and the job, "Pause Square".
pub fn action_name(verb: &str, job: &str) -> String {
    format!("{verb} {job}")
}

/// The name of a step row: "Step 1 Cut"; a step that keeps its first
/// name ("Step 1") is not named twice.
pub fn step_name(s: &StepRow) -> String {
    let n = format!("Step {}", s.index + 1);
    if s.name == n {
        n
    } else {
        format!("{n} {}", s.name)
    }
}

/// The accessible name of a material colour square.
pub fn swatch_name(s: &Swatch) -> String {
    if s.material.is_empty() {
        SWATCH_NAME.to_string()
    } else {
        format!("{SWATCH_NAME}: {}", s.material)
    }
}

/// Speed, force and passes in words: "speed 3, force 18, 1 pass".
fn values_text((speed, force, passes): (u8, u8, u32)) -> String {
    let pass = if passes == 1 { "pass" } else { "passes" };
    format!("speed {speed}, force {force}, {passes} {pass}")
}

/// A job row's line under its name: "<machine> · <size>", the size left
/// out when it is not known.
pub fn job_line(row: &JobRow) -> String {
    job_parts(row).join(" · ")
}

fn job_parts(row: &JobRow) -> Vec<String> {
    let mut parts = vec![row.machine.clone()];
    parts.extend(row.bounds.map(size_text));
    parts
}

/// A step row's line: "<machine> · <material> · <size>", each left out
/// when it is not known.
pub fn step_line(s: &StepRow) -> String {
    let mut parts = vec![s.machine.clone()];
    if !s.material.is_empty() {
        parts.push(s.material.clone());
    }
    parts.extend(s.bounds.map(size_text));
    parts.join(" · ")
}

/// The state word of a live job, and whether it waits for the person
/// (a check, a folder, a pause, here or on the plotter's touchscreen). A
/// job's line in the Machines panel shows it too.
pub(crate) fn live_word(j: &JobView) -> (String, bool) {
    if mp::paused_on_plotter(j) {
        return (PAUSED.into(), true);
    }
    match &j.state {
        JobState::Waiting(c) if c.reason == CheckReason::Folder => (PICK_FOLDER.into(), true),
        JobState::Waiting(_) => (WAITS.into(), true),
        JobState::Running {
            progress, phase, ..
        } => {
            // A plotter over USB that has every byte cuts on its own.
            if (j.usb && *phase != JobPhase::Sending) || *progress <= 0.0 {
                (mp::tool_word(j.running_tool()).into(), false)
            } else {
                (mp::percent(*progress), false)
            }
        }
        JobState::Paused { .. } => (PAUSED.into(), true),
        JobState::Preparing => (PREPARING.into(), false),
        _ => (UP_NEXT.into(), false),
    }
}

/// The state word of a job row, and whether it waits for the person.
pub fn state_word(row: &JobRow) -> (String, bool) {
    if let Some(j) = &row.live {
        return live_word(j);
    }
    let word = match &row.end {
        End::Active => PREPARING,
        End::Done if row.saved => save_file::SAVED,
        End::Done => DONE,
        End::Failed(why) if why == CLOSED_WHILE_CUT => END_UNKNOWN,
        End::Failed(_) => FAILED,
        End::Stopped => STOPPED,
        End::CancelledAtPlotter => CANCELLED_AT_PLOTTER,
    };
    (word.into(), false)
}

/// The state word of step `s` of `row`, and whether it waits.
pub fn step_word(row: &JobRow, s: &StepRow) -> (String, bool) {
    if s.waits {
        return row.live.as_ref().map_or((WAITS.into(), true), live_word);
    }
    if let Some(j) = &row.live {
        match &j.state {
            JobState::Paused { step, .. } if *step == s.index => return (PAUSED.into(), true),
            JobState::Running { step, .. } if *step == s.index => return live_word(j),
            _ => {}
        }
    }
    let word = match s.state {
        StepState::Running => mp::tool_word(s.tool),
        StepState::Done if row.saved => SAVED_STEP,
        StepState::Done => DONE,
        StepState::Failed => FAILED,
        StepState::Stopped => STOPPED,
        StepState::Pending if row.live.is_some() => TO_COME,
        StepState::Pending => NOT_SENT,
    };
    (word.into(), false)
}

/// The state of a live job as the lines of its card: the word, and under
/// it where to go on when someone paused the job on the plotter itself.
fn state_lines(live: Option<&JobView>, word: &str) -> String {
    if live.is_some_and(mp::paused_on_plotter) {
        format!("State: {word}\n{}", mp::PAUSED_ON_PLOTTER)
    } else {
        format!("State: {word}")
    }
}

/// The line that names the job a row was run or saved again from, with its day
/// while the log has it: "Run again from Fox, 20 Dec 2026."
pub fn earlier_line(of: &Earlier, saved: bool, tz: &jiff::tz::TimeZone) -> String {
    let day = of
        .at
        .and_then(|at| jiff::Timestamp::from_second(at).ok())
        .map_or(String::new(), |at| {
            tz.to_datetime(at).strftime(", %-d %b %Y").to_string()
        });
    let how = if saved { "Saved" } else { "Run" };
    format!("{how} again from {}{day}.", of.name)
}

/// On the card of a job that repeats one of the cut list and is not counted
/// there.
pub const STAY_LISTED: &str = "Its pieces stay on the cut list.";

/// Whether [`STAY_LISTED`] is true for `row`: it repeats a joined job that
/// broke off, whole after a restart or only one step of it, so it takes
/// nothing off the list, and a design of it is still there.
fn stays_listed(st: &JobsState, row: &JobRow) -> bool {
    let Some(of) = &row.earlier else {
        return false;
    };
    if !of.broke_off || !matches!(row.end, End::Active | End::Done) {
        return false;
    }
    let listed = |d: &CutDesign| {
        let mut entries = st.cut.entries().iter();
        d.entry
            .as_ref()
            .is_some_and(|id| entries.any(|e| e.id.0 == *id))
    };
    let back = of.job.and_then(|job| st.cut.ticks.came_back(job));
    back.unwrap_or(true) && row.designs.iter().any(listed)
}

/// The most designs a card or the journal lists.
const MAX_DESIGNS: usize = 12;

/// The designs of a joined job with the numbers of their pieces, a line
/// each: "8 x Rocket".
pub(crate) fn design_lines(designs: &[CutDesign]) -> Vec<String> {
    let line = |d: &CutDesign| format!("{} x {}", d.count, d.name);
    let mut lines: Vec<String> = designs.iter().take(MAX_DESIGNS).map(line).collect();
    if let Some(more) = designs.len().checked_sub(MAX_DESIGNS).filter(|n| *n > 0) {
        lines.push(format!("and {more} more"));
    }
    lines
}

/// The card of a job row: its machine, every material with its values,
/// its size, its state, when it ended, the job it was run again from and
/// its rating.
pub fn job_card(row: &JobRow, tz: &jiff::tz::TimeZone) -> String {
    let mut lines = vec![format!("Machine: {}", row.machine)];
    let designs = design_lines(&row.designs);
    lines.extend(designs.into_iter().map(|l| format!("Design: {l}")));
    let mut seen: Vec<String> = Vec::new();
    for s in &row.steps {
        if s.material.is_empty() {
            continue;
        }
        let line = match s.values {
            Some(v) => format!("{}: {}", s.material, values_text(v)),
            None => s.material.clone(),
        };
        if !seen.contains(&line) {
            seen.push(line);
        }
    }
    lines.extend(seen.into_iter().map(|l| format!("Material: {l}")));
    match row.bounds {
        Some(b) => lines.push(format!("Size: {}", size_text(b))),
        // An ended job of an earlier FlatCraft: its log line has no box.
        None if row.live.is_none() => lines.push(NO_SIZE.into()),
        None => {}
    }
    let (word, _) = state_word(row);
    lines.push(state_lines(row.live.as_ref(), &word));
    match &row.end {
        End::Failed(why) => lines.push(why.clone()),
        End::CancelledAtPlotter => lines.push(cancelled_card(row.not_sent)),
        _ => {}
    }
    lines.extend(row.warnings.iter().cloned());
    lines.extend(row.design_not_kept.clone());
    lines.extend(row.not_ticked.clone());
    if row.live.is_none()
        && row.at > 0
        && let Ok(ts) = jiff::Timestamp::from_second(row.at)
    {
        lines.push(format!("Ended: {}", crate::ui::journal::sent_at(ts, tz)));
    }
    if let Some(of) = &row.earlier {
        lines.push(earlier_line(of, row.saved, tz));
    }
    if let Some((word, what)) = &row.rating {
        lines.push(format!("Rating: {word}. {what}"));
    } else if let Some(why) = row.not_rated {
        lines.push(format!("{NOT_RATED}: {why}"));
    }
    lines.join("\n")
}

/// The card of step row `s` of `row`.
pub fn step_card(row: &JobRow, s: &StepRow) -> String {
    let mut lines = vec![format!("Machine: {}", s.machine)];
    if !s.material.is_empty() {
        lines.push(match s.values {
            Some(v) => format!("Material: {}: {}", s.material, values_text(v)),
            None => format!("Material: {}", s.material),
        });
    }
    match s.bounds {
        Some(b) => lines.push(format!("Size: {}", size_text(b))),
        None if row.live.is_none() => lines.push(NO_SIZE.into()),
        None => {}
    }
    let (word, _) = step_word(row, s);
    // Only the step the job is at is paused.
    let here = row
        .live
        .as_ref()
        .filter(|j| matches!(&j.state, JobState::Running { step, .. } if *step == s.index));
    lines.push(state_lines(here, &word));
    lines.join("\n")
}

// ---------------------------------------------------------------- drawing

/// What a frame of the panel asked for.
#[derive(Default)]
struct Out {
    asks: Vec<Ask>,
    pick: Option<Pick>,
    toggle: Option<RowKey>,
    reveal: Option<std::path::PathBuf>,
    /// Of the cut list and the tick boxes of Recent.
    cut: Vec<CutAsk>,
}

/// Draws the panel: the header with its chevron, then the rows.
pub fn content(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    let t = cx.app.tokens;
    // A wait holds the panel open, whatever the person chose: the button
    // would only store a fold that comes once the wait ends.
    let held = cx.app.ui.prepare.panels.jobs_wait.then_some(FOLD_WAITS);
    let title = SidePanel::Jobs.title();
    let fold = rails::header_held(ui, SidePanel::Jobs, Side::Right, title, held);
    ui.add_space(metrics::SPACE_8);
    let marked = cx.app.marked_idle();
    let (keyboard, config_dir) = {
        let s = crate::ui::lock(&cx.app.session);
        (s.prefs.keyboard_start, s.config_dir.clone())
    };
    let now = (cx.app.clock)();
    let mut out = Out::default();
    // Looked up once a frame, for the dates in the cards.
    let tz = jiff::tz::TimeZone::system();
    let state = &mut cx.app.ui;
    let st = &mut state.jobs;
    let sc = &mut state.start_check;
    let room = ui.available_rect_before_wrap();
    st.foot.job = foot_job(st, sc, room.height());
    // The buttons' height as they were drawn last.
    let foot_h = match st.foot.job {
        Some(_) => st.foot.height.max(metrics::CONTROL) + metrics::SPACE_8,
        None => 0.0,
    };
    // Between the rows and those buttons, or among the rows where they would
    // have no room left.
    let ticked_h = together::foot_height(st);
    let in_rows = ticked_h > 0.0 && room.height() - foot_h - ticked_h < LEAST_ROWS;
    let ticked_foot = if in_rows { 0.0 } else { ticked_h };
    let mut cards = Cards {
        sc,
        keyboard,
        now,
        at_foot: st.foot.job,
        foot: None,
    };
    let mut area = egui::ScrollArea::vertical();
    if std::mem::take(&mut st.cut.reveal) {
        area = area.vertical_scroll_offset(0.0);
    }
    let shown = area
        .id_salt("flatcraft-jobs-tree")
        .auto_shrink([false, true])
        .max_height((room.height() - foot_h - ticked_foot).max(0.0))
        .show(ui, |ui| {
            let spacing = ui.spacing().item_spacing.y;
            ui.spacing_mut().item_spacing.y = 0.0;
            cut_list::rows(ui, &t, st, &config_dir, &tz, &mut out.cut);
            if in_rows {
                let size = egui::vec2(ui.available_width(), ticked_h);
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                together::foot_ui(ui, &t, st, rect);
            }
            ui.spacing_mut().item_spacing.y = spacing;
            if st.rows.is_empty() && marked.is_empty() {
                let line = RichText::new(EMPTY)
                    .font(metrics::secondary())
                    .color(t.text_dim);
                ui.add(egui::Label::new(line).wrap());
            }
            tree(ui, &t, st, &mut cards, &marked, &tz, &mut out)
        });
    st.cut.pictures.ask(ui.ctx());
    st.foot.all = shown.content_size.y + foot_h + ticked_foot;
    if ticked_foot > 0.0 {
        let bottom = room.bottom() - foot_h;
        let at = egui::pos2(room.left(), bottom - ticked_foot);
        let rect = egui::Rect::from_min_max(at, egui::pos2(room.right(), bottom));
        together::foot_ui(ui, &t, st, rect);
        ui.advance_cursor_after_rect(rect);
    }
    if let Some(foot) = cards.foot {
        let at = egui::pos2(room.left(), room.bottom() - foot_h + metrics::SPACE_8);
        let rect = egui::Rect::from_min_max(at, room.max);
        let layout = egui::Layout::top_down(egui::Align::Min);
        let mut buttons = child(ui, rect, layout);
        start_check::foot_ui(&mut buttons, sc, foot, &t);
        let height = buttons.min_rect().height();
        if (height - st.foot.height).abs() > 0.5 {
            st.foot.height = height;
            ui.ctx().request_repaint();
        }
        ui.advance_cursor_after_rect(rect);
    }
    let st = &mut cx.app.ui.jobs;
    st.asked.extend(out.asks);
    if !out.cut.is_empty() {
        let packs = |a: &CutAsk| matches!(a, CutAsk::Tick(..) | CutAsk::Count(..));
        if out.cut.iter().any(packs) {
            st.together.look_at_sheet(true);
        }
        st.cut.apply(out.cut);
        // The next frame writes it.
        ui.ctx().request_repaint();
    }
    if let Some(p) = out.pick {
        st.picked = Some(p);
        st.together.look_at_sheet(false);
        // The next frame reads the job of the pick.
        ui.ctx().request_repaint();
    }
    if let Some(key) = out.toggle
        && !st.open.remove(&key)
    {
        st.open.insert(key);
    }
    if let Some(file) = out.reveal {
        cx.actions.push(Action::Reveal(file));
    }
    if fold {
        cx.app
            .ui
            .prepare
            .panels
            .set_collapsed(SidePanel::Jobs, true);
    }
}

/// The least room the rows keep above the feet of the panel.
const LEAST_ROWS: f32 = 3.0 * metrics::ROW;

/// The start check whose buttons stand at the foot of the panel, below the
/// rows that scroll, so they are always on the screen.
#[derive(Debug, Default)]
pub(super) struct FootPlace {
    job: Option<JobId>,
    /// How high its buttons were drawn last.
    height: f32,
    /// How high everything was: the rows, the cards and all buttons.
    all: f32,
}

/// The job of [`FootPlace`] in a panel with `room` points under its header:
/// the only open card. With more open cards each keeps its buttons while
/// everything fits, else the picked one's stand at the foot, or the first
/// one's while another row is picked.
fn foot_job(st: &JobsState, sc: &StartChecks, room: f32) -> Option<JobId> {
    let open: Vec<JobId> = sc
        .cards
        .iter()
        .map(|c| c.job)
        .filter(|job| !sc.folded(*job))
        .collect();
    if let [] | [_] = open[..] {
        return open.first().copied();
    }
    let picked = st.picked_row().and_then(|r| r.live.as_ref()).map(|j| j.id);
    let job = picked
        .filter(|j| open.contains(j))
        .or(open.first().copied())?;
    // On a card the buttons may take two lines more than at the foot, so
    // they go back only with room to spare, never to and fro.
    let spare = match st.foot.job {
        Some(_) => 3.0 * metrics::ROW,
        None => 0.0,
    };
    (st.foot.all + spare > room).then_some(job)
}

/// The start check cards, drawn under the steps their jobs wait at.
struct Cards<'a> {
    sc: &'a mut StartChecks,
    /// The person's "Reach the start button with the keyboard".
    keyboard: bool,
    /// The window's clock, for the cards' quiet moment.
    now: std::time::Instant,
    /// The card without its buttons ([`FootPlace`]), and what it hands on
    /// for them.
    at_foot: Option<JobId>,
    foot: Option<start_check::Foot>,
}

/// The groups with their rows.
fn tree(
    ui: &mut Ui,
    t: &Tokens,
    st: &mut JobsState,
    cards: &mut Cards<'_>,
    marked: &[Marked],
    tz: &jiff::tz::TimeZone,
    out: &mut Out,
) {
    // Tab reaches the start button of the picked job's card only.
    let picked_job = st.picked_row().and_then(|r| r.live.as_ref()).map(|j| j.id);
    let spacing = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 0.0;
    for (group, title, what) in [
        (Group::Now, NOW_TITLE, NOW_CARD),
        (Group::Next, NEXT_TITLE, NEXT_CARD),
        (Group::Recent, RECENT_TITLE, RECENT_CARD),
    ] {
        let machines = if group == Group::Now { marked } else { &[] };
        if machines.is_empty() && !st.rows.iter().any(|r| r.group == group) {
            continue;
        }
        heading(ui, t, title, what);
        for m in machines {
            ui.push_id(("flatcraft-jobs-machine", &m.id.0), |ui| {
                machine_row(ui, t, m, out);
            });
        }
        for i in 0..st.rows.len() {
            if st.rows[i].group != group {
                continue;
            }
            let row = &st.rows[i];
            let open = is_open(st, row);
            let picked = st.picked.as_ref().filter(|p| p.key == row.key);
            let job_picked = picked.is_some_and(|p| p.step.is_none());
            let stays = if row.steps.iter().any(|s| s.waits) {
                Some(STAYS_OPEN_WAITS)
            } else if picked.is_some() {
                Some(STAYS_OPEN_PICKED)
            } else {
                None
            };
            let step_picked = picked.and_then(|p| p.step);
            let file_there = row.file.as_ref().map(|f| st.cache.there(f));
            let row = &st.rows[i];
            let to_put = cut_list::to_put(st, row);
            let ended = picked.filter(|_| row.live.is_none()).map(|p| Ended {
                step: p.step,
                file_there,
                run_why: again::run_why(st),
                use_why: again::use_why(st, row),
                run: again::ask(st),
                save_why: again::save_why(st, row),
                save: again::ask_to_save(st),
                to_put: to_put.clone(),
            });
            let cell = Cell::of_job(st, row);
            let mut says = job_card(row, tz);
            if stays_listed(st, row) {
                says = format!("{says}\n{STAY_LISTED}");
            }
            ui.push_id(("flatcraft-jobs-row", &row.key), |ui| {
                let r = job_row(
                    ui,
                    t,
                    row,
                    cell.as_ref(),
                    open,
                    stays,
                    job_picked,
                    &says,
                    out,
                );
                if let Some(to_put) = to_put {
                    let step = step_picked.is_some();
                    r.context_menu(|ui| {
                        put_item(ui, &row.name, to_put, step, out);
                    });
                }
                // Also while one of its steps is picked.
                if let Some(e) = &ended {
                    ended_actions(ui, t, row, e, out);
                }
                if open {
                    for s in &row.steps {
                        step_row(ui, t, row, s, step_picked == Some(s.index), out);
                        if let Some(e) = ended.as_ref().filter(|e| e.step == Some(s.index)) {
                            // In a column with the buttons of the job.
                            indented(ui, metrics::ICON_BUTTON, spacing, |ui| {
                                run_button(ui, row, &step_name(s), e, out);
                            });
                        }
                        if let Some(j) = &row.live {
                            under_step(ui, t, j, s, spacing, out);
                        }
                        if let Some(j) = row.live.as_ref().filter(|_| s.waits) {
                            check_card(ui, t, cards, j.id, picked_job == Some(j.id), spacing);
                        }
                    }
                }
            });
        }
        ui.add_space(metrics::SPACE_8);
    }
}

/// The start check card of job `job` under its waiting step, indented
/// like the step's text, in the panel's usual spacing.
fn check_card(
    ui: &mut Ui,
    t: &Tokens,
    cards: &mut Cards<'_>,
    job: JobId,
    picked: bool,
    spacing: f32,
) {
    if cards.sc.card(job).is_none() {
        return;
    }
    indented(ui, metrics::INDENT, spacing, |ui| {
        let keyboard = cards.keyboard && picked;
        let at_foot = cards.at_foot == Some(job);
        let foot = start_check::card_in(ui, cards.sc, job, t, keyboard, cards.now, at_foot);
        cards.foot = cards.foot.take().or(foot);
    });
}

/// The two lines of a running job to a plotter over USB: what was sent
/// ("Sent 45%", or [`mp::SENT_ALL`]) and what the plotter does (the time
/// left by the estimate, or [`mp::PAUSED_ON_PLOTTER`]), both with
/// [`mp::WATCH_CARD`]. `s` is the running step.
fn watch_lines(
    ui: &mut Ui,
    t: &Tokens,
    s: &StepRow,
    count: usize,
    progress: f64,
    left_s: f64,
    phase: JobPhase,
) {
    let sent = mp::sent_of_step(s.index, count, progress);
    let (cut, ink) = match phase {
        JobPhase::PausedOnPlotter => (mp::PAUSED_ON_PLOTTER.to_string(), t.warn_text),
        JobPhase::Sending | JobPhase::Cutting => (mp::time_left(s.tool, left_s), t.text_dim),
    };
    for (line, color) in [(sent, t.text), (cut, ink)] {
        let r = ui.add(
            egui::Label::new(RichText::new(&line).color(color))
                .wrap()
                .sense(egui::Sense::hover()),
        );
        card(&r, &line, mp::WATCH_CARD, None, false);
    }
}

/// "Pick a folder" under the step a job waits at for a folder to save
/// into: the way back to the picker once its message is gone.
fn folder_button(ui: &mut Ui, j: &JobView, out: &mut Out) {
    let r = ui.button(toasts::PICK_FOLDER);
    card(
        &r,
        toasts::PICK_FOLDER,
        toasts::PICK_FOLDER_CARD,
        None,
        false,
    );
    if r.clicked() {
        out.asks.push(Ask::Job(JobAsk::new(JobVerb::PickFolder, j)));
    }
}

/// What stands under step `s` of a live job, indented like the step's
/// text in the panel's usual spacing `spacing`: how far the step of a
/// plotter over USB is, or the folder button.
fn under_step(ui: &mut Ui, t: &Tokens, j: &JobView, s: &StepRow, spacing: f32, out: &mut Out) {
    let watched = match &j.state {
        JobState::Running {
            step,
            progress,
            left_s,
            phase,
        } if j.usb && *step == s.index => Some((*progress, *left_s, *phase)),
        _ => None,
    };
    let folder = matches!(&j.state, JobState::Waiting(c)
        if c.reason == CheckReason::Folder && c.step_index == s.index);
    if watched.is_none() && !folder {
        return;
    }
    indented(ui, metrics::INDENT, spacing, |ui| {
        if let Some((progress, left_s, phase)) = watched {
            watch_lines(ui, t, s, j.steps.len(), progress, left_s, phase);
        }
        if folder {
            folder_button(ui, j, out);
        }
    });
}

/// `add` under a step row, `left` points in (`INDENT`: like the step's
/// text), in the panel's usual spacing `spacing`.
fn indented(ui: &mut Ui, left: f32, spacing: f32, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: left as i8,
            right: 0,
            top: metrics::SPACE_4 as i8,
            bottom: metrics::SPACE_8 as i8,
        })
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = spacing;
            add(ui);
        });
}

/// A group's heading, in caption type, with its card.
fn heading(ui: &mut Ui, t: &Tokens, title: &str, what: &str) {
    heading_with(ui, t, title, what, None);
}

/// [`heading`] with a `note` at the right end, left out where it does not
/// fit.
pub(super) fn heading_with(ui: &mut Ui, t: &Tokens, title: &str, what: &str, note: Option<&str>) {
    let r = ui.add(
        egui::Label::new(
            RichText::new(title)
                .font(metrics::caption())
                .color(t.text_dim),
        )
        .selectable(false)
        .sense(egui::Sense::hover()),
    );
    card(&r, title, what, None, false);
    if let Some(note) = note {
        let galley = ui
            .painter()
            .layout_no_wrap(note.into(), metrics::small(), t.text_dim);
        let rect = r.rect;
        let right = ui.max_rect().right() - metrics::SPACE_8;
        let at = egui::pos2(
            right - galley.size().x,
            rect.center().y - galley.size().y / 2.0,
        );
        if at.x >= rect.right() + metrics::SPACE_8 {
            // In a child, so the heading keeps its height.
            let at = egui::Rect::from_min_size(at, galley.size());
            let mut end = child(ui, at, egui::Layout::left_to_right(egui::Align::Center));
            let r = end.add(egui::Label::new(galley).selectable(false));
            card(&r, title, what, None, false);
        }
    }
    ui.add_space(metrics::SPACE_4);
}

/// The height of a row: its line and the caption line under it.
fn row_height(ui: &Ui) -> f32 {
    metrics::ROW + metrics::line_height(ui, &metrics::small())
}

/// The click area of a row, with its accessible name and fill; returns
/// it with the rect of its first line and of its caption line.
fn row_area(ui: &mut Ui, name: &str, picked: bool) -> (egui::Response, egui::Rect, egui::Rect) {
    let h = row_height(ui);
    let (rect, r) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, picked, name));
    let fill = if picked {
        Some(ui.visuals().selection.bg_fill)
    } else if r.hovered() {
        Some(ui.visuals().widgets.hovered.weak_bg_fill)
    } else {
        None
    };
    if let Some(fill) = fill {
        ui.painter().rect_filled(rect, 0.0, fill);
    }
    // What stands at the right end keeps clear of the row's fill.
    let width = rect.width() - metrics::SPACE_8;
    let line = egui::Rect::from_min_size(rect.min, egui::vec2(width, metrics::ROW));
    let below = egui::Rect::from_min_max(
        egui::pos2(rect.left(), line.bottom()),
        egui::pos2(line.right(), rect.bottom()),
    );
    (r, line, below)
}

/// A child ui in `rect`, laid out `layout`.
pub(super) fn child(ui: &mut Ui, rect: egui::Rect, layout: egui::Layout) -> Ui {
    ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout))
}

/// A text that is cut short with "..." when it does not fit, and lets
/// clicks through to its row. The card of the row has the whole text, so
/// it gets no tip of its own, which would hide that card.
pub(super) fn text(ui: &mut Ui, text: RichText) {
    let label = egui::Label::new(text).truncate().selectable(false);
    ui.add(label.show_tooltip_when_elided(false));
}

/// A short text that lets clicks through to its row.
fn word(ui: &mut Ui, text: RichText) -> egui::Response {
    ui.add(egui::Label::new(text).selectable(false))
}

/// A material colour square with a thin edge, so white and black read on
/// both themes.
///
/// It has a card of its own: true while the pointer is on it, so the row it
/// lies on keeps its card back.
pub(in crate::ui) fn swatch(ui: &mut Ui, t: &Tokens, s: &Swatch) -> bool {
    let (rect, r) =
        ui.allocate_exact_size(egui::Vec2::splat(metrics::MARKER_W), egui::Sense::hover());
    paint_swatch(ui, t, s, rect, &r);
    swatch_card(ui, s, &r)
}

/// The card of the square `r` of `s`; true while the pointer is on it.
pub(in crate::ui) fn swatch_card(ui: &Ui, s: &Swatch, r: &egui::Response) -> bool {
    let title = swatch_name(&Swatch::named(s.colour));
    card(r, &title, SWATCH_CARD, None, false);
    ui.rect_contains_pointer(r.rect)
}

/// Paints the square of [`swatch`] at `rect` and names it on `r`, for a row
/// that is painted and has its places worked out already.
pub(in crate::ui) fn paint_swatch(
    ui: &Ui,
    t: &Tokens,
    s: &Swatch,
    rect: egui::Rect,
    r: &egui::Response,
) {
    paint_square(ui, t, s.colour, rect);
    let name = swatch_name(s);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &name));
}

/// The square of a material colour alone, without a name.
pub(in crate::ui) fn paint_square(ui: &Ui, t: &Tokens, colour: [u8; 3], rect: egui::Rect) {
    let [red, green, blue] = colour;
    ui.painter().rect(
        rect,
        0.0,
        egui::Color32::from_rgb(red, green, blue),
        egui::Stroke::new(metrics::HAIRLINE, t.field_border),
        egui::StrokeKind::Inside,
    );
}

/// The colour of a state word: `alert` for a row that waits for the person
/// or failed.
fn word_ink(t: &Tokens, picked: bool, alert: bool) -> egui::Color32 {
    match (picked, alert) {
        (true, _) => t.text,
        (false, true) => t.warn_text,
        (false, false) => t.text_dim,
    }
}

/// One job row. With a `cell`, a row of Recent, it starts with a tick box
/// and ends with a number, and its state word stands in the second line.
#[allow(clippy::too_many_arguments)]
fn job_row(
    ui: &mut Ui,
    t: &Tokens,
    row: &JobRow,
    cell: Option<&Cell>,
    open: bool,
    stays: Option<&str>,
    picked: bool,
    says: &str,
    out: &mut Out,
) -> egui::Response {
    let (r, line, below) = row_area(ui, &row.name, picked);
    if r.clicked() {
        out.pick = Some(Pick::new(row.key.clone(), None));
    }
    let dim = if picked { t.text } else { t.text_dim };
    let (word, waits) = state_word(row);
    let ink = word_ink(t, picked, waits || word == FAILED);
    // Right end first: the buttons of a live job, then its state word.
    let mut right = child(ui, line, egui::Layout::right_to_left(egui::Align::Center));
    if let Some(j) = &row.live {
        live_buttons(&mut right, j, &row.name, out);
    }
    if let Some(cell) = cell {
        cell.number(&mut right, &row.name, &mut out.cut);
    }
    let buttons = right.min_rect();
    if cell.is_none() {
        self::word(&mut right, RichText::new(&word).color(ink));
    }
    let used = right.min_rect().width() + metrics::SPACE_8;
    let left_rect =
        egui::Rect::from_min_max(line.min, egui::pos2(line.right() - used, line.bottom()));
    let mut left = child(
        ui,
        left_rect,
        egui::Layout::left_to_right(egui::Align::Center),
    );
    let tick = cell.map(|cell| cell.tick(&mut left, &row.name, &mut out.cut).rect);
    let caret = caret_name(&row.name, open);
    let icon = if open {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    let why = if open { stays } else { None };
    let caret_r = small_icon_button(&mut left, icon, IconLook::Flat, &caret, CARET_CARD, why);
    if caret_r.clicked() {
        out.toggle = Some(row.key.clone());
    }
    // One card at a time: a button's own while the pointer is on it.
    let on_button = [caret_r.rect, buttons]
        .into_iter()
        .chain(tick)
        .any(|b| b.is_positive() && ui.rect_contains_pointer(b));
    let shown = row.swatches.len().min(MAX_SWATCHES);
    let mut on_square = false;
    for s in &row.swatches[..shown] {
        on_square |= swatch(&mut left, t, s);
    }
    if !on_button && !on_square {
        card(&r, &row.name, &groups::kept(says), None, true);
    }
    if row.swatches.len() > shown {
        self::word(
            &mut left,
            RichText::new(format!("+{}", row.swatches.len() - shown))
                .font(metrics::caption())
                .color(dim),
        );
    }
    text(&mut left, RichText::new(&row.name).color(t.text).strong());
    if let Some(mark) = mark_text(row) {
        self::word(
            &mut left,
            RichText::new(mark).font(metrics::caption()).color(dim),
        );
    }
    // The caption line starts under the name, past the caret.
    let from = caret_r.rect.right() + ui.spacing().item_spacing.x;
    let mut sub = egui::Rect::from_min_max(egui::pos2(from, below.top()), below.max);
    if cell.is_some() {
        let mut end = child(ui, below, egui::Layout::right_to_left(egui::Align::Center));
        let word = RichText::new(&word).font(metrics::small()).color(ink);
        self::word(&mut end, word);
        sub.max.x = end.min_rect().left() - metrics::SPACE_8;
    }
    let mut sub_ui = child(ui, sub, egui::Layout::left_to_right(egui::Align::Center));
    let line = match cell {
        Some(Cell {
            says: Some(says), ..
        }) => says.clone(),
        // The size is there whole or not at all, as in the cut list.
        cell => {
            let left = cell.as_ref().and_then(|cell| cell.left_text());
            let parts: Vec<String> = left.into_iter().chain(job_parts(row)).collect();
            cut_list::second_line(&sub_ui, &parts, "")
        }
    };
    text(
        &mut sub_ui,
        RichText::new(line).font(metrics::small()).color(dim),
    );
    r
}

/// "Put on the cut list" of the row `name` under Recent, in its right-click
/// menu and in the one beside "Run it again". It takes the whole design, also
/// while a `step` of the job is picked, and its card says so then.
fn put_item(
    ui: &mut Ui,
    name: &str,
    to_put: Result<String, &'static str>,
    step: bool,
    out: &mut Out,
) -> egui::Response {
    use crate::ui::put_on_list::{ITEM, JOB_CARD, JOB_STEP_CARD};
    let what = if step { JOB_STEP_CARD } else { JOB_CARD };
    let r = ui.add_enabled(to_put.is_ok(), egui::Button::new(ITEM));
    card(&r, ITEM, what, to_put.as_ref().err().copied(), true);
    if let Ok(entry) = to_put
        && r.clicked()
    {
        let name = name.to_string();
        out.asks.push(Ask::PutOnList { entry, name });
    }
    r
}

/// What Pause or Resume, Stop and Cancel do on the live job `j`, each
/// with why it is dimmed when it does not apply. The rows and the Jobs
/// bar read the same reasons.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LiveVerbs {
    /// [`JobVerb::Pause`] or, on a paused job, [`JobVerb::Resume`].
    pub pause: (JobVerb, Option<&'static str>),
    pub stop: Option<&'static str>,
    pub cancel: Option<&'static str>,
}

/// The [`LiveVerbs`] of the live job `j`: Pause only while it cuts and the
/// runner can pause it (its `can_pause` reason), Stop once a step ran,
/// Cancel only before.
pub(crate) fn live_verbs(j: &JobView) -> LiveVerbs {
    let ran = mp::ran(j);
    let pause = match &j.state {
        JobState::Paused { .. } => (JobVerb::Resume, None),
        JobState::Running { .. } => (JobVerb::Pause, j.pause_refused),
        _ => (JobVerb::Pause, Some(NOT_CUTTING)),
    };
    LiveVerbs {
        pause,
        stop: (!ran).then_some(NOT_STARTED),
        cancel: ran.then_some(NOT_QUEUED),
    }
}

/// The card of Stop on the live job `j`: a plotter over USB says what
/// Stop reaches.
pub(crate) fn stop_hint(j: &JobView) -> &'static str {
    if j.usb {
        mp::STOP_USB_HINT
    } else {
        mp::STOP_HINT
    }
}

/// Pause or Resume, Stop and Cancel of a live job, drawn right to left;
/// each dimmed with its reason when it does not apply.
fn live_buttons(ui: &mut Ui, j: &JobView, name: &str, out: &mut Out) {
    let verbs = live_verbs(j);
    let mut ask = |verb| out.asks.push(Ask::Job(JobAsk::new(verb, j)));
    if small_icon_button(
        ui,
        Icon::Error,
        IconLook::Boxed,
        &action_name(CANCEL, name),
        mp::CANCEL_HINT,
        verbs.cancel,
    )
    .clicked()
    {
        ask(JobVerb::Cancel);
    }
    if small_icon_button(
        ui,
        Icon::Stop,
        IconLook::Boxed,
        &action_name(STOP, name),
        stop_hint(j),
        verbs.stop,
    )
    .clicked()
    {
        ask(JobVerb::Stop);
    }
    let (verb, why) = verbs.pause;
    let (icon, word, hint) = if verb == JobVerb::Resume {
        (Icon::Play, RESUME, mp::RESUME_HINT)
    } else {
        (Icon::Pause, PAUSE, mp::PAUSE_HINT)
    };
    if small_icon_button(
        ui,
        icon,
        IconLook::Boxed,
        &action_name(word, name),
        hint,
        why,
    )
    .clicked()
    {
        ask(verb);
    }
}

/// What the buttons of the picked job that ended show this frame.
struct Ended {
    /// The picked step, `None` for the job itself.
    step: Option<usize>,
    /// Whether the file it wrote is there.
    file_there: Option<bool>,
    /// Why "Run it again" and "Use these settings" are dimmed.
    run_why: Option<String>,
    use_why: Option<&'static str>,
    /// What "Run it again" asks for.
    run: Option<Ask>,
    /// Why "Save as file..." is dimmed, and what it asks for.
    save_why: Option<String>,
    save: Option<Ask>,
    /// The entry "Put on the cut list" takes, or why it is dimmed.
    to_put: Option<Result<String, &'static str>>,
}

/// Why a job failed, then Rate..., the button that shows the file, "Run it
/// again" and "Use these settings" under a picked job that ended, in as many lines as they need.
/// While a step is picked, "Run it again" stands under the step.
fn ended_actions(ui: &mut Ui, t: &Tokens, row: &JobRow, e: &Ended, out: &mut Out) {
    let margin = egui::Margin {
        left: metrics::ICON_BUTTON as i8,
        right: 0,
        top: metrics::SPACE_4 as i8,
        bottom: metrics::SPACE_4 as i8,
    };
    egui::Frame::new().inner_margin(margin).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = metrics::SPACE_4;
        if let End::Failed(why) = &row.end {
            ui.add(egui::Label::new(RichText::new(why).color(t.warn_text)).wrap());
        }
        ui.horizontal_wrapped(|ui| {
            if let Some(entry) = &row.rate {
                let r = line_button(ui, RATE, true);
                card(&r, RATE, RATE_HINT, None, false);
                if r.clicked() {
                    out.asks.push(Ask::Rate(entry.clone()));
                }
            }
            if let Some(file) = &row.file {
                let label = crate::ui::files::show_in_label();
                let why = (e.file_there == Some(false)).then_some(MISSING);
                let r = line_button(ui, label, why.is_none());
                card(&r, label, SHOW_HINT, why, false);
                if r.clicked() {
                    out.reveal = Some(file.clone());
                }
            }
            if e.step.is_none() {
                run_button(ui, row, &row.name, e, out);
            }
            let r = line_button(ui, again::USE, e.use_why.is_none());
            card(&r, again::USE, again::USE_CARD, e.use_why, false);
            if r.clicked()
                && let RowKey::Entry(entry) = &row.key
            {
                out.asks.push(Ask::UseSettings(entry.clone()));
            }
        });
    });
}

/// A button of a line that wraps: it goes to the next line as a whole.
fn line_button(ui: &mut Ui, label: &str, enabled: bool) -> egui::Response {
    let button = egui::Button::new(label).wrap_mode(egui::TextWrapMode::Extend);
    ui.add_enabled(enabled, button)
}

/// "Run it again" of the picked job `row` or its picked step, as one split
/// button: "Save as file..." and "Put on the cut list" wait in the menu of
/// its chevron, as under Send. `name` is what it runs, for the accessible names.
fn run_button(ui: &mut Ui, row: &JobRow, name: &str, e: &Ended, out: &mut Out) {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let ink = egui::Color32::PLACEHOLDER;
    let text = ui
        .painter()
        .layout_no_wrap(again::RUN_AGAIN.into(), font, ink);
    let main_w = text.size().x + 2.0 * ui.spacing().button_padding.x;
    // A new line first, so a line that wraps never parts the two. They go
    // into the row itself and so stand level with its other buttons.
    if ui.available_size_before_wrap().x < main_w + metrics::SPLIT_CHEVRON {
        ui.end_row();
    }
    // The room after a button is that of the moment it is placed: none.
    let gap = ui.spacing().item_spacing.x;
    ui.spacing_mut().item_spacing.x = 0.0;
    let corners = groups::main_part_corners(ui);
    let main = egui::Button::new(again::RUN_AGAIN)
        .wrap_mode(egui::TextWrapMode::Extend)
        .corner_radius(corners);
    let r = ui.add_enabled(e.run_why.is_none(), main);
    ui.spacing_mut().item_spacing.x = gap;
    set_name(ui, &r, &action_name(again::RUN_AGAIN, name));
    let what = again::run_card(Some(row), e.step.is_some());
    card(&r, again::RUN_AGAIN, &what, e.run_why.as_deref(), false);
    if r.clicked() {
        out.asks.extend(e.run.clone());
    }
    run_menu(ui, row, name, r.rect.height(), e, out);
}

/// The chevron of "Run it again" and its menu. It always opens, so a dimmed
/// item still says why.
fn run_menu(ui: &mut Ui, row: &JobRow, name: &str, height: f32, e: &Ended, out: &mut Out) {
    let plain = ui.visuals().widgets.inactive;
    let frame = groups::ChevronFrame {
        fill: plain.weak_bg_fill,
        stroke: plain.bg_stroke,
        ink: None,
        faded: e.run_why.is_some() && e.save_why.is_some() && !matches!(e.to_put, Some(Ok(_))),
    };
    let label = action_name(again::RUN_MENU, name);
    let more = groups::joined_chevron(ui, &label, height, frame);
    // A hairline between the two parts.
    let line = more.rect.shrink2(egui::vec2(0.0, metrics::SPACE_4));
    let at = egui::Stroke::new(metrics::HAIRLINE, plain.fg_stroke.color.gamma_multiply(0.3));
    ui.painter().vline(line.left(), line.y_range(), at);
    card(&more, again::RUN_MENU, again::RUN_MENU_CARD, None, false);
    egui::Popup::menu(&more)
        .style(theme::tight_menu)
        .show(|ui| {
            save_item(ui, row, name, e, out);
            if let Some(to_put) = e.to_put.clone() {
                let r = put_item(ui, &row.name, to_put, e.step.is_some(), out);
                let item = crate::ui::put_on_list::ITEM;
                set_name(ui, &r, &action_name(item, &row.name));
            }
        });
}

/// "Save as file..." of the picked job `row` or its picked step.
fn save_item(ui: &mut Ui, row: &JobRow, name: &str, e: &Ended, out: &mut Out) {
    let button = egui::Button::new(save_file::ITEM);
    let r = ui.add_enabled(e.save_why.is_none(), button);
    set_name(ui, &r, &action_name(save_file::ITEM, name));
    let profile = match &row.source {
        Source::Live(job) | Source::Stored(job) => Some(job.made_for()),
        Source::Logged => None,
    };
    let what = save_file::card_of(save_file::OLD_CARD, profile);
    card(&r, save_file::ITEM, &what, e.save_why.as_deref(), true);
    if r.clicked() {
        out.asks.extend(e.save.clone());
    }
}

/// One step row of an open job, indented: the amber dot of a waiting
/// step, its material colour, "Step <n> <name>" and its state word, with
/// "<machine> · <material> · <size>" under it.
fn step_row(ui: &mut Ui, t: &Tokens, row: &JobRow, s: &StepRow, picked: bool, out: &mut Out) {
    let name = step_name(s);
    let (r, line, below) = row_area(ui, &name, picked);
    if r.clicked() {
        out.pick = Some(Pick::clicked(row.key.clone(), s.index));
    }
    let dim = if picked { t.text } else { t.text_dim };
    let (word, waits) = step_word(row, s);
    let ink = word_ink(t, picked, waits || word == FAILED);
    let mut right = child(ui, line, egui::Layout::right_to_left(egui::Align::Center));
    self::word(&mut right, RichText::new(&word).color(ink));
    let used = right.min_rect().width() + metrics::SPACE_8;
    let start = line.left() + metrics::INDENT;
    let left_rect = egui::Rect::from_min_max(
        egui::pos2(start, line.top()),
        egui::pos2(line.right() - used, line.bottom()),
    );
    let mut left = child(
        ui,
        left_rect,
        egui::Layout::left_to_right(egui::Align::Center),
    );
    // The marker slot: an amber dot while the step waits.
    let (slot, _) =
        left.allocate_exact_size(egui::Vec2::splat(metrics::MARKER_W), egui::Sense::hover());
    if s.waits {
        left.painter()
            .circle_filled(slot.center(), metrics::MARKER_W / 2.0, t.warn);
    }
    let on_square = s.swatch.as_ref().is_some_and(|s| swatch(&mut left, t, s));
    if !on_square {
        card(&r, &name, &groups::kept(&step_card(row, s)), None, true);
    }
    text(&mut left, RichText::new(&name).color(t.text));
    let indent = metrics::INDENT + metrics::MARKER_W + ui.spacing().item_spacing.x;
    let sub = egui::Rect::from_min_max(egui::pos2(below.left() + indent, below.top()), below.max);
    let mut sub_ui = child(ui, sub, egui::Layout::left_to_right(egui::Align::Center));
    text(
        &mut sub_ui,
        RichText::new(step_line(s))
            .font(metrics::small())
            .color(dim),
    );
}

/// A plotter over USB with a mark and no job: its dot and name, then the
/// mark's line and button ([`mp::mark_lines`]).
fn machine_row(ui: &mut Ui, t: &Tokens, m: &Marked, out: &mut Out) {
    ui.horizontal(|ui| {
        ui.set_min_height(metrics::ROW);
        let status = if m.mark == flatcraft_engine::machines::MarkKind::PowerCycle {
            Status::NeedsReset
        } else {
            Status::Waiting
        };
        mp::dot(ui, t, status);
        let r = ui.add(
            egui::Label::new(RichText::new(&m.name).color(t.text).strong())
                .selectable(false)
                .sense(egui::Sense::hover()),
        );
        card(&r, &m.name, MACHINE_CARD, None, false);
    });
    ui.indent("flatcraft-jobs-mark", |ui| {
        ui.spacing_mut().item_spacing.y = metrics::SPACE_4;
        if let Some(a) = mp::mark_lines(ui, t, &m.id, Some(m.mark), m.back_again) {
            out.asks.push(Ask::Mark(a));
        }
    });
    ui.add_space(metrics::SPACE_8);
}

/// The rail's text: how many jobs the list holds, with an amber dot while
/// a row waits for the person (a job at a check or a folder, a paused
/// job, a machine with a mark) and the cut colour while one cuts, by the
/// indicator's own rule ([`mp::waits_for_you`], [`mp::cuts`]).
pub fn summary(cx: &FrameCx<'_>) -> Summary {
    let st = &cx.app.ui.jobs;
    let n = st.count();
    let live = || st.rows.iter().filter_map(|r| r.live.as_ref());
    let waits = live().any(mp::waits_for_you) || !cx.app.marked_idle().is_empty();
    let cuts = live().any(mp::cuts);
    Summary {
        parts: vec![format!("{n} {}", if n == 1 { "job" } else { "jobs" })],
        dot: if waits {
            Some(Dot::WaitsForYou)
        } else if cuts {
            Some(Dot::Cutting)
        } else {
            None
        },
        filter: None,
    }
}
