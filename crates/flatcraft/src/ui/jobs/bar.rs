//! The Jobs bar, right of the workspace tile: a panel as tall as the
//! tile, drawn like the Prepare bar (groups with footers, folding
//! Full -> Icons -> Tile through [`collapse::show`]).
//!
//! - Job: Start, Pause or Resume, Stop and Cancel of the picked job (a
//!   picked step acts on its job). Start is the start button of the
//!   picked job's start check card, with its guard: only a click presses
//!   it, not in the card's quiet moment, dimmed with the card's reasons,
//!   and it counts only while the card shows the check it showed. The
//!   others ask through the same path as the row buttons
//!   ([`FlatCraftApp::act_on_job`]): the job must still be as the bar
//!   showed it, and Stop asks first.
//! - Again: "Run it again" of the picked job that ended, or of the picked
//!   step of it ([`again`]).
//! - List: Clear, Undo clear and "Open the journal".
//!
//! List folds first, then Again; Job goes icon-only last and never becomes
//! a tile.
//! The Debug panel switch sits at the right end, as on the Prepare bar.
//! What does not apply stays in place, dimmed, and its card says why.

use std::borrow::Cow;

use egui::{Id, Ui};
use flatcraft_engine::jobs::state::JobState;

use super::again;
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
use crate::ui::start_check::StartChecks;
use crate::ui::{FlatCraftApp, cut_bar, ribbon, start_check, theme};

// ---------------------------------------------------------------- texts

/// The Start button.
pub const START: &str = "Start";
/// The card of Start.
pub const START_CARD: &str = "Starts the picked job at its start check. Check first, then go: the machine moves right away.\nPress it once the machine is set up the way the check says.";
/// Why the job buttons are dimmed while nothing is picked.
pub const NOTHING_PICKED: &str = "Pick a job on the right first.";
/// Why Start is dimmed on a job that does not wait at its start check.
pub const NOT_WAITING: &str =
    "The picked job does not wait for you. Start works on a job at its start check.";
/// Why Pause, Stop and Cancel are dimmed on a job that ended.
pub const NOT_LIVE: &str =
    "The picked job has ended. Only a job that runs or waits can be paused, stopped or cancelled.";
/// Why Start is dimmed on a job at its start check whose card is not
/// there yet (for a moment after the job came to its check).
pub const NO_CARD: &str = "The start check of the picked job is still on its way. It shows under its step on the right in a moment, then Start works.";
/// Why Start is dimmed while the picked job's card is folded.
pub const FOLDED: &str = "The start check of the picked job is folded. Press Show the check under its step on the right and look it over first, then start.";
/// Why Start is dimmed on a job whose machine changed: that choice is made
/// where the lines are.
pub const CHANGED_BAR: &str = "This machine changed since that job. Read what changed on its card on the right and decide there.";

// ---------------------------------------------------------------- groups

/// The groups of the bar, left to right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JobsGroup {
    Job,
    Again,
    List,
}

/// The groups in the bar's order.
pub const GROUPS: [JobsGroup; 3] = [JobsGroup::Job, JobsGroup::Again, JobsGroup::List];

impl JobsGroup {
    pub fn title(self) -> &'static str {
        match self {
            JobsGroup::Job => "Job",
            JobsGroup::Again => "Again",
            JobsGroup::List => "List",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            JobsGroup::Job => Icon::Play,
            JobsGroup::Again => Icon::RotateLeft,
            JobsGroup::List => Icon::Jobs,
        }
    }

    /// The card of the group's footer and of its tile.
    pub fn card(self) -> &'static str {
        match self {
            JobsGroup::Job => {
                "What to do with the picked job: start it at its check, pause, stop or take it out of the line."
            }
            JobsGroup::Again => {
                "Puts a job that ended in the line once more, or only the step you picked."
            }
            JobsGroup::List => {
                "Tidies the list: clears what ended in this session, or opens the journal with every job."
            }
        }
    }

    /// Its place in the bar's fold order: List goes icon-only, then
    /// becomes its tile, then Again the same way; Job goes icon-only last
    /// and never becomes a tile.
    fn fold(self) -> Fold {
        match self {
            JobsGroup::List => Fold {
                icons: 1,
                tile: Some(2),
            },
            JobsGroup::Again => Fold {
                icons: 3,
                tile: Some(4),
            },
            JobsGroup::Job => Fold {
                icons: 5,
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
            JobsGroup::Again => |ui, m, cx| group(ui, m, JobsGroup::Again, cx),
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
pub const WAITS_FOR_FOLDER: &str = "The picked job waits for a folder to save its file into, not for Start. Press \"Pick a folder\" under its step on the right, and it goes on.";

/// Why Start is dimmed: nothing picked, the picked job waits for a
/// folder or does not wait at all, its card is not there yet, its machine
/// changed ([`CHANGED_BAR`]), its card is folded, or what its card's own
/// start button waits for.
pub fn start_why(app: &FlatCraftApp) -> Option<String> {
    start_why_of(&app.ui.jobs, &app.ui.start_check)
}

/// [`start_why`] of the rows and the pick `st` and the cards `sc`.
pub fn start_why_of(st: &JobsState, sc: &StartChecks) -> Option<String> {
    let Some(row) = st.picked_row() else {
        return Some(NOTHING_PICKED.into());
    };
    match row.live.as_ref().map(|j| (j.id, &j.state)) {
        Some((id, JobState::Waiting(c))) if start_check::is_start_check(c) => {
            let Some(card) = sc.card(id) else {
                return Some(NO_CARD.into());
            };
            if !card.check.changed_since.is_empty() {
                return Some(CHANGED_BAR.into());
            }
            if sc.folded(id) {
                return Some(FOLDED.into());
            }
            // The same reasons as the card's start button.
            card.check
                .blocked
                .clone()
                .or_else(|| card.save_hold().map(str::to_string))
                .or_else(|| card.hold.map(str::to_string))
        }
        Some((_, JobState::Waiting(_))) => Some(WAITS_FOR_FOLDER.into()),
        _ => Some(NOT_WAITING.into()),
    }
}

/// The check the bar's Start would start now: the picked card's, when
/// nothing holds it, its quiet moment is over and the press of this frame
/// did not begin in it ([`StartChecks::too_soon`]).
/// The card must have been drawn in the frame before (the bar is drawn
/// before the cards): in the frame a card shows again, Start is quiet.
fn start_key(
    app: &FlatCraftApp,
    why: Option<&str>,
    ctx: &egui::Context,
) -> Option<start_check::Key> {
    if why.is_some() {
        return None;
    }
    let job = app.ui.jobs.picked_row()?.live.as_ref()?.id;
    let sc = &app.ui.start_check;
    let card = sc.card(job)?;
    let shown = sc.on_screen(job, ctx.cumulative_pass_nr());
    (shown && !sc.too_soon(job, (app.clock)(), ctx)).then(|| card.key())
}

// ---------------------------------------------------------------- drawing

/// What the bar draws with and works on.
struct BarCx<'a> {
    jobs: &'a mut JobsState,
    start_why: Option<String>,
    /// The check Start starts now (see [`start_key`]).
    start: Option<start_check::Key>,
}

/// One button of the bar, as it shows this frame.
struct Button {
    icon: Icon,
    label: &'static str,
    card: Cow<'static, str>,
    why: Option<String>,
    /// Only a click presses it: the keyboard never reaches it (Start).
    click_only: bool,
    ask: fn(&BarCx) -> Option<Ask>,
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
    let why = |f: fn(&LiveVerbs) -> Option<&'static str>| {
        verbs
            .as_ref()
            .map_or_else(|w| Some(*w), f)
            .map(str::to_string)
    };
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
            card: START_CARD.into(),
            why: cx.start_why.clone(),
            click_only: true,
            ask: |cx| cx.start.map(Ask::Start),
        },
        Button {
            icon,
            label,
            card: card.into(),
            why: why(|v| v.pause.1),
            click_only: false,
            ask: |cx| job_ask(cx.jobs, |v| v.pause.0),
        },
        Button {
            icon: Icon::Stop,
            label: panel::STOP,
            card: stop_card.into(),
            why: why(|v| v.stop),
            click_only: false,
            ask: |cx| job_ask(cx.jobs, |_| JobVerb::Stop),
        },
        Button {
            icon: Icon::Error,
            label: panel::CANCEL,
            card: mp::CANCEL_HINT.into(),
            why: why(|v| v.cancel),
            click_only: false,
            ask: |cx| job_ask(cx.jobs, |_| JobVerb::Cancel),
        },
    ]
}

/// The ask of `verb` on the picked live job, as the bar shows it.
fn job_ask(st: &JobsState, verb: fn(&LiveVerbs) -> JobVerb) -> Option<Ask> {
    let j = st.picked_row()?.live.as_ref()?;
    Some(Ask::Job(JobAsk::new(verb(&live_verbs(j)), j)))
}

/// "Run it again" for the pick: the job, or only the picked step of it.
fn again_button(cx: &BarCx) -> Button {
    let step = cx.jobs.picked.as_ref().is_some_and(|p| p.step.is_some());
    Button {
        icon: Icon::RotateLeft,
        label: again::RUN_AGAIN,
        card: again::run_card(cx.jobs.picked_row(), step).into(),
        why: again::run_why(cx.jobs),
        click_only: false,
        ask: |cx| again::ask(cx.jobs),
    }
}

/// The list buttons: Clear, Undo clear, "Open the journal".
fn list_buttons(cx: &BarCx) -> [Button; 3] {
    [
        Button {
            icon: Icon::Delete,
            label: CLEAR,
            card: CLEAR_CARD.into(),
            why: (!cx.jobs.can_clear()).then(|| NOTHING_TO_CLEAR.into()),
            click_only: false,
            ask: |_| Some(Ask::Clear),
        },
        Button {
            icon: Icon::Undo,
            label: UNDO_CLEAR,
            card: UNDO_CLEAR_CARD.into(),
            why: (!cx.jobs.can_undo()).then(|| NOTHING_TO_UNDO.into()),
            click_only: false,
            ask: |_| Some(Ask::UndoClear),
        },
        Button {
            icon: Icon::Journal,
            label: OPEN_JOURNAL,
            card: OPEN_JOURNAL_CARD.into(),
            why: None,
            click_only: false,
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
    let start = start_key(cx.app, start_why.as_deref(), ui.ctx());
    let (full, rest) = panel(ui, &t, &mut cx.app.ui.show_debug);
    let mut bar = BarCx {
        jobs: &mut cx.app.ui.jobs,
        start_why,
        start,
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

/// The panel of a bar with the Debug panel switch at its right end, as
/// tall as the workspace tile. Returns the whole panel and the room left
/// of the switch for the groups. The bars of Jobs and Machines share it.
pub(crate) fn panel(
    ui: &mut Ui,
    t: &theme::Tokens,
    show_debug: &mut bool,
) -> (egui::Rect, egui::Rect) {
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
                    show_debug,
                );
            },
        )
        .response
        .rect;
    ui.spacing_mut().item_spacing.x = BUTTON_GAP;
    let gap = ui.spacing().item_spacing.x;
    let mut rest = inner;
    rest.set_right((debug.left() - gap).max(inner.left()));
    (full, rest)
}

/// What the widths of the groups depend on, besides the window: the
/// labels shown (Pause or Resume). Start keeps one label whatever its
/// card says ("Start cutting", "Start step 2" stay on the card), so the
/// widths never move with the pick.
fn signature(cx: &BarCx) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let again = [again_button(cx)];
    for b in job_buttons(cx)
        .iter()
        .chain(&again)
        .chain(&list_buttons(cx))
    {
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
pub(crate) fn list_popup(resp: &egui::Response, add: impl FnOnce(&mut Ui)) {
    egui::Popup::menu(resp).style(theme::tight_menu).show(|ui| {
        ui.vertical(add);
    });
}

/// The buttons of `g` in `mode`; a click asks for its action, done after
/// the frame ([`FlatCraftApp::jobs_panel`]).
fn buttons(ui: &mut Ui, mode: Mode, g: JobsGroup, cx: &mut BarCx) {
    let shown: Vec<Button> = match g {
        JobsGroup::Job => job_buttons(cx).into(),
        JobsGroup::Again => vec![again_button(cx)],
        JobsGroup::List => list_buttons(cx).into(),
    };
    for b in shown {
        let enabled = b.why.is_none();
        // Never focusable: Tab never reaches it, so Enter or Space cannot
        // press it.
        let sense = if b.click_only {
            egui::Sense::CLICK
        } else {
            egui::Sense::click()
        };
        let r = match mode {
            Mode::Full | Mode::Icons => groups::big_button_sensing(
                ui,
                b.icon,
                b.label,
                b.label,
                mode == Mode::Full,
                enabled,
                None,
                sense,
            ),
            Mode::Collapsed | Mode::List => {
                groups::wide_button_sensing(ui, Mode::List, b.icon, b.label, enabled, sense)
            }
        };
        groups::card(&r, b.label, &b.card, b.why.as_deref(), false);
        if r.clicked()
            && enabled
            && let Some(ask) = (b.ask)(cx)
        {
            cx.jobs.asked.push(ask);
        }
    }
}
