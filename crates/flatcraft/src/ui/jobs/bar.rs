//! The Jobs bar, right of the workspace tile: a panel as tall as the
//! tile, drawn like the Prepare bar (groups with footers, folding
//! Full -> Icons -> Tile through [`collapse::show`]).
//!
//! - Job: Start, Pause or Resume, Stop and Cancel of the picked job (a
//!   picked step acts on its job). They ask through the same path as the
//!   row buttons ([`FlatCraftApp::act_on_job`]): the job must still be as
//!   the bar showed it, and Stop asks first.
//! - List: Clear, Undo clear and "Open the journal".
//!
//! List folds first; Job goes icon-only last and never becomes a tile.
//! The Debug panel switch sits at the right end, as on the Prepare bar.
//! What does not apply stays in place, dimmed, and its card says why.

use egui::{Id, Ui};
use flatcraft_engine::jobs::state::JobState;

use super::panel::{self, LiveVerbs, live_verbs};
use super::{
    Ask, CLEAR, CLEAR_CARD, JobsState, NOTHING_TO_CLEAR, NOTHING_TO_UNDO, OPEN_JOURNAL,
    OPEN_JOURNAL_CARD, UNDO_CLEAR, UNDO_CLEAR_CARD,
};
use crate::ui::collapse::{self, Fold, Group, Mode};
use crate::ui::frame::FrameCx;
use crate::ui::groups;
use crate::ui::icons::Icon;
use crate::ui::machines_panel::{self as mp, JobAsk, JobVerb};
use crate::ui::metrics::{self, BUTTON_GAP, CUT_ROW, CUT_TOOLS_ROW, GROUP_GAP, RIBBON_PAD};
use crate::ui::settings::set_name;
use crate::ui::{FlatCraftApp, cut_bar, ribbon, start_check, theme};

// ---------------------------------------------------------------- texts

/// The Start button.
pub const START: &str = "Start";
/// The card of Start.
pub const START_CARD: &str = "Starts the picked job at its start check, once the machine is set up the way the check says. Check first, then go: the machine moves right away.";
/// Why the job buttons are dimmed while nothing is picked.
pub const NOTHING_PICKED: &str = "Pick a job on the right first.";
/// Why Start is dimmed on a job that does not wait at its start check.
pub const NOT_WAITING: &str =
    "The picked job does not wait for you. Start works on a job at its start check.";
/// Why Pause, Stop and Cancel are dimmed on a job that ended.
pub const NOT_LIVE: &str =
    "The picked job has ended. Only a job that runs or waits can be paused, stopped or cancelled.";
/// Why Start is dimmed on a job at its start check, until the check
/// moves into Jobs.
pub const NO_CARD: &str = "For now this job's start check opens in its own window: start the job there. The message at the bottom of the window opens it again.";

// ---------------------------------------------------------------- groups

/// The groups of the bar, left to right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JobsGroup {
    Job,
    List,
}

/// The groups in the bar's order.
pub const GROUPS: [JobsGroup; 2] = [JobsGroup::Job, JobsGroup::List];

impl JobsGroup {
    pub fn title(self) -> &'static str {
        match self {
            JobsGroup::Job => "Job",
            JobsGroup::List => "List",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            JobsGroup::Job => Icon::Play,
            JobsGroup::List => Icon::Jobs,
        }
    }

    /// The card of the group's footer and of its tile.
    pub fn card(self) -> &'static str {
        match self {
            JobsGroup::Job => {
                "What to do with the picked job: start it at its check, pause, stop or take it out of the line."
            }
            JobsGroup::List => {
                "Tidy the list: clear what ended in this session, or open the journal with every job."
            }
        }
    }

    /// Its place in the bar's fold order: List goes icon-only, then
    /// becomes its tile; Job goes icon-only last and never becomes a tile.
    fn fold(self) -> Fold {
        match self {
            JobsGroup::List => Fold {
                icons: 1,
                tile: Some(2),
            },
            JobsGroup::Job => Fold {
                icons: 3,
                tile: None,
            },
        }
    }

    fn id(self) -> Id {
        Id::unique(("flatcraft-jobs-bar-group", self))
    }

    fn draw(self) -> fn(&mut Ui, Mode, &mut BarCx) {
        match self {
            JobsGroup::Job => |ui, m, cx| group(ui, m, JobsGroup::Job, cx),
            JobsGroup::List => |ui, m, cx| group(ui, m, JobsGroup::List, cx),
        }
    }
}

/// The id of the bar, for [`collapse::level`].
pub fn bar_id() -> Id {
    Id::unique("flatcraft-jobs-bar")
}

/// The accessible name of the footer button of `g`.
pub fn footer_name(g: JobsGroup) -> String {
    format!("{} actions", g.title())
}

/// Why Start is dimmed on a job that waits for a folder to save into.
pub const WAITS_FOR_FOLDER: &str = "The picked job waits for a folder to save its file into, not for Start. Use \"Pick a folder\" in its message at the bottom of the window, and it goes on.";

/// Why Start is dimmed: nothing picked, the picked job waits for a
/// folder, it does not wait at all, or ([`NO_CARD`]) its start check
/// still opens in its own window.
pub fn start_why(app: &FlatCraftApp) -> Option<&'static str> {
    start_why_of(&app.ui.jobs)
}

/// [`start_why`] of the rows and the pick `st`.
pub fn start_why_of(st: &JobsState) -> Option<&'static str> {
    let Some(row) = st.picked_row() else {
        return Some(NOTHING_PICKED);
    };
    match row.live.as_ref().map(|j| &j.state) {
        Some(JobState::Waiting(c)) if start_check::is_start_check(c) => Some(NO_CARD),
        Some(JobState::Waiting(_)) => Some(WAITS_FOR_FOLDER),
        _ => Some(NOT_WAITING),
    }
}

// ---------------------------------------------------------------- drawing

/// What the bar draws with and works on.
struct BarCx<'a> {
    jobs: &'a mut JobsState,
    start_why: Option<&'static str>,
}

/// One button of the bar, as it shows this frame.
struct Button {
    icon: Icon,
    label: &'static str,
    card: &'static str,
    why: Option<&'static str>,
    ask: fn(&JobsState) -> Option<Ask>,
}

/// The job buttons for the pick: Start, Pause or Resume, Stop, Cancel.
fn job_buttons(cx: &BarCx) -> [Button; 4] {
    let live = cx.jobs.picked_row().map(|r| r.live.as_ref());
    // No pick, a job that ended, or the live job's own reasons.
    let (verbs, stop_card) = match live {
        Some(Some(j)) => (Ok(live_verbs(j)), panel::stop_hint(j)),
        Some(None) => (Err(NOT_LIVE), mp::STOP_HINT),
        None => (Err(NOTHING_PICKED), mp::STOP_HINT),
    };
    let why =
        |f: fn(&LiveVerbs) -> Option<&'static str>| verbs.as_ref().map_or_else(|w| Some(*w), f);
    let resume = matches!(&verbs, Ok(v) if v.pause.0 == JobVerb::Resume);
    let (icon, label, card) = if resume {
        (Icon::Play, panel::RESUME, mp::RESUME_HINT)
    } else {
        (Icon::Pause, panel::PAUSE, mp::PAUSE_HINT)
    };
    [
        Button {
            icon: Icon::Play,
            label: START,
            card: START_CARD,
            why: cx.start_why,
            // Task 11 gives Start its card; until then it stays dimmed.
            ask: |_| None,
        },
        Button {
            icon,
            label,
            card,
            why: why(|v| v.pause.1),
            ask: |st| job_ask(st, |v| v.pause.0),
        },
        Button {
            icon: Icon::Stop,
            label: panel::STOP,
            card: stop_card,
            why: why(|v| v.stop),
            ask: |st| job_ask(st, |_| JobVerb::Stop),
        },
        Button {
            icon: Icon::Error,
            label: panel::CANCEL,
            card: mp::CANCEL_HINT,
            why: why(|v| v.cancel),
            ask: |st| job_ask(st, |_| JobVerb::Cancel),
        },
    ]
}

/// The ask of `verb` on the picked live job, as the bar shows it.
fn job_ask(st: &JobsState, verb: fn(&LiveVerbs) -> JobVerb) -> Option<Ask> {
    let j = st.picked_row()?.live.as_ref()?;
    Some(Ask::Job(JobAsk::new(verb(&live_verbs(j)), j)))
}

/// The list buttons: Clear, Undo clear, "Open the journal".
fn list_buttons(cx: &BarCx) -> [Button; 3] {
    [
        Button {
            icon: Icon::Delete,
            label: CLEAR,
            card: CLEAR_CARD,
            why: (!cx.jobs.can_clear()).then_some(NOTHING_TO_CLEAR),
            ask: |_| Some(Ask::Clear),
        },
        Button {
            icon: Icon::Undo,
            label: UNDO_CLEAR,
            card: UNDO_CLEAR_CARD,
            why: (!cx.jobs.can_undo()).then_some(NOTHING_TO_UNDO),
            ask: |_| Some(Ask::UndoClear),
        },
        Button {
            icon: Icon::Jobs,
            label: OPEN_JOURNAL,
            card: OPEN_JOURNAL_CARD,
            why: None,
            ask: |_| Some(Ask::OpenJournal),
        },
    ]
}

/// Draws the bar: a panel as tall as the workspace tile with the groups,
/// and the Debug panel switch at the right, icon-only. The switch is drawn
/// first, so the groups get the room that is left.
pub fn show(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    theme::tight(ui.style_mut());
    let t = cx.app.tokens;
    let start_why = start_why(cx.app);
    let mut full = ui.available_rect_before_wrap();
    full.set_height(metrics::TILE_HEIGHT);
    ui.painter().rect(
        full,
        t.ribbon_radius,
        t.panel,
        egui::Stroke::new(metrics::HAIRLINE, t.border),
        egui::StrokeKind::Inside,
    );
    let inner = full.shrink2(RIBBON_PAD);
    let row = egui::Rect::from_min_size(inner.min, egui::vec2(inner.width(), CUT_ROW));
    let debug = ui
        .scope_builder(
            egui::UiBuilder::new()
                .max_rect(row)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
            |ui| {
                ribbon::toggle(
                    ui,
                    Mode::Icons,
                    Icon::Debug,
                    "Debug panel",
                    cut_bar::DEBUG_CARD,
                    &mut cx.app.ui.show_debug,
                );
            },
        )
        .response
        .rect;
    ui.spacing_mut().item_spacing.x = BUTTON_GAP;
    let gap = ui.spacing().item_spacing.x;
    let mut rest = inner;
    rest.set_right((debug.left() - gap).max(inner.left()));
    let mut bar = BarCx {
        jobs: &mut cx.app.ui.jobs,
        start_why,
    };
    let sig = signature(&bar);
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rest)
            .layout(egui::Layout::left_to_right(egui::Align::Min)),
        |ui| {
            let groups: Vec<Group<BarCx>> = GROUPS
                .iter()
                .map(|g| Group {
                    title: g.title(),
                    keep: g.fold().tile.is_none(),
                    tile: g
                        .fold()
                        .tile
                        .is_some()
                        .then(|| groups::tile_width(ui, g.title())),
                    draw: g.draw(),
                    fold: Some(g.fold()),
                })
                .collect();
            collapse::show(ui, bar_id(), sig, CUT_TOOLS_ROW, &groups, &mut bar);
        },
    );
    ui.advance_cursor_after_rect(full);
}

/// What the widths of the groups depend on, besides the window: the
/// labels shown (Pause or Resume).
fn signature(cx: &BarCx) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for b in job_buttons(cx).iter().chain(&list_buttons(cx)) {
        b.label.hash(&mut h);
    }
    h.finish()
}

/// A group: its buttons in a row [`CUT_ROW`] tall with its footer under
/// them, or only its tile. The footer and the tile open the group's list,
/// its buttons with their names.
fn group(ui: &mut Ui, mode: Mode, g: JobsGroup, cx: &mut BarCx) {
    if matches!(mode, Mode::Collapsed | Mode::List) {
        let resp = groups::tile_of(ui, g.id(), g.icon(), g.title(), CUT_TOOLS_ROW);
        groups::card(&resp, g.title(), g.card(), None, false);
        list_popup(&resp, |ui| buttons(ui, Mode::List, g, cx));
        return;
    }
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = GROUP_GAP;
        let top = ui
            .allocate_ui_with_layout(
                egui::vec2(ui.available_width(), CUT_ROW),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_height(CUT_ROW);
                    buttons(ui, mode, g, cx);
                },
            )
            .response
            .rect;
        let resp = groups::footer_button(ui, g.id(), g.title(), top.width());
        set_name(ui, &resp, &footer_name(g));
        groups::card(&resp, g.title(), g.card(), None, false);
        list_popup(&resp, |ui| buttons(ui, Mode::List, g, cx));
    });
}

/// The list a footer or a tile opens: the group's buttons with their
/// names, one per line. A click on one does it and closes the list.
fn list_popup(resp: &egui::Response, add: impl FnOnce(&mut Ui)) {
    egui::Popup::menu(resp).style(theme::tight_menu).show(|ui| {
        ui.vertical(add);
    });
}

/// The buttons of `g` in `mode`; a click asks for its action, done after
/// the frame ([`FlatCraftApp::jobs_panel`]).
fn buttons(ui: &mut Ui, mode: Mode, g: JobsGroup, cx: &mut BarCx) {
    let shown: Vec<Button> = match g {
        JobsGroup::Job => job_buttons(cx).into(),
        JobsGroup::List => list_buttons(cx).into(),
    };
    for b in shown {
        let enabled = b.why.is_none();
        let r = match mode {
            Mode::Full => groups::big_button(ui, b.icon, b.label, b.label, true, enabled, None),
            Mode::Icons => groups::big_button(ui, b.icon, b.label, b.label, false, enabled, None),
            Mode::Collapsed | Mode::List => {
                groups::wide_button(ui, Mode::List, b.icon, b.label, enabled, None)
            }
        };
        groups::card(&r, b.label, b.card, b.why, false);
        if r.clicked()
            && enabled
            && let Some(ask) = (b.ask)(cx.jobs)
        {
            cx.jobs.asked.push(ask);
        }
    }
}
