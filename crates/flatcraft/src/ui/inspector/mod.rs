//! The inspector on the right of Layout: the job line on top, always
//! visible, and below it what the selection is cut with, or the Job panel.
//!
//! - Nothing selected: the Job panel.
//! - Objects selected: the object inspector ([`object`]).
//! - A click on the job line shows the Job panel over a selection
//!   ([`InspectorView::Job`]); a second click, Escape or another selection
//!   goes back.
//!
//! The job line and the heading under it stay where they are when the
//! selection changes, so the panel never jumps.

pub mod auto_group;
pub mod basic_shape;
pub mod blocks;
pub mod bridge;
pub mod font_picker;
mod hand_picker;
pub mod handwriting;
pub mod hide;
pub mod job;
pub mod object;
pub mod offset;
pub mod pattern;
pub(crate) mod picker;
pub mod shape;
pub mod text;
pub mod tool_card;

use egui::Ui;

use super::Action;
use super::metrics;
use super::prepare::{PrepareState, Snapshot};
use super::rails::{Dot, SidePanel};
use super::settings_handwriting::Env;
use super::theme::Tokens;

/// What the inspector shows. UI state only: no undo step, never saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InspectorView {
    /// What the selection asks for: the object inspector, or the job when
    /// nothing is selected.
    #[default]
    Selection,
    /// Only the Job panel, also over a selection (the job line asked).
    Job,
}

/// The ids of every tip a person can hide (`Preferences.hidden_tips`).
pub const KNOWN_TIPS: &[&str] = &[
    super::materials::TEST_CUT_TIP,
    super::recall::LAST_GOOD_TIP,
    super::machines::tools::ANGLE_TIP,
    flatcraft_engine::machine_tools::BLADE_TIP,
];

/// Whether the Job panel shows over a selection (the job line is "open").
pub fn job_over_selection(st: &PrepareState, snap: &Snapshot) -> bool {
    st.inspector == InspectorView::Job && !snap.selection.is_empty()
}

/// Goes back to the selection's inspector when the document or the
/// selection changed since the last frame. Call once per frame, before
/// drawing.
pub fn follow_selection(st: &mut PrepareState, snap: &Snapshot) {
    let key = (snap.doc_id, snap.selection.clone());
    if st.inspector_key.as_ref() != Some(&key) {
        st.inspector = InspectorView::Selection;
        st.inspector_key = Some(key);
    }
    st.handwriting.follow(snap);
}

/// The line under "Job": nothing selected, and over a selection (the
/// Job view). The heading's card says the rest ([`SUBTITLES`]).
pub const SUBTITLE_LINES: [&str; 2] = ["nothing selected", "Esc goes back"];

/// The cards of the heading "Job", in the order of [`SUBTITLE_LINES`].
pub const SUBTITLES: [&str; 2] = [
    "Nothing selected: what this job uses. Select objects to choose what is cut of them.",
    "What this job uses, over your selection. Click the job line or press Esc to go back to the selection.",
];

/// The line under "Job" and its card.
pub fn job_subtitle(st: &PrepareState, snap: &Snapshot) -> (&'static str, &'static str) {
    let i = usize::from(!snap.selection.is_empty() && st.inspector == InspectorView::Job);
    (SUBTITLE_LINES[i], SUBTITLES[i])
}

/// Whether the object inspector shows (objects are selected and the job
/// line did not ask for the job).
pub fn shows_objects(st: &PrepareState, snap: &Snapshot) -> bool {
    !snap.selection.is_empty() && st.inspector == InspectorView::Selection
}

/// The inspector: the job line with the panel's fold button, then the
/// heading and the sections in a scroll area: the object inspector with a
/// selection, else the Job panel. Each keeps its own scroll position.
/// `hands` has the samples of the hands to pick from.
pub(super) fn show(
    ui: &mut Ui,
    st: &mut PrepareState,
    snap: &Snapshot,
    hands: &mut Env<'_>,
    dot: Dot,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let open = job_over_selection(st, snap);
    let summary = job::summary(snap, dot, open);
    blocks::panel_spacing(ui);
    // The panel has no right margin: the content keeps it here, so the
    // scroll bar below can sit in it.
    let pad = metrics::PANEL_PAD_X;
    let w = (ui.available_width() - pad).max(0.0);
    let line = ui
        .allocate_ui(egui::vec2(w, blocks::JOB_LINE_H), |ui| {
            blocks::job_line(
                ui,
                &summary,
                t,
                &super::rails::collapse_name(SidePanel::Settings),
                &super::rails::collapse_card(SidePanel::Settings),
            )
        })
        .inner;
    let clicked = line.job.clicked();
    if line.collapse.clicked() {
        // An open tool card holds the panel open: folding it cancels the
        // card.
        st.panel = None;
        st.panels.card_open = false;
        st.panels.set_collapsed(SidePanel::Settings, true);
    }
    // With nothing selected the Job panel is below anyway: the line does
    // not toggle (it does not take clicks then).
    if clicked && !snap.selection.is_empty() {
        st.inspector = match st.inspector {
            InspectorView::Selection => InspectorView::Job,
            InspectorView::Job => InspectorView::Selection,
        };
    }
    ui.add_space(metrics::SPACE_8);
    // A tool card on top of the inspector, the inspector scrolls below it.
    st.panel_rect = ui
        .scope(|ui| {
            ui.set_max_width(w);
            super::arrange::card_ui(ui, st, snap, t, actions)
        })
        .inner;
    if st.panel_rect.is_some() {
        ui.add_space(metrics::SPACE_8);
    }
    let objects = shows_objects(st, snap);
    // Go to Prepare is pinned at the foot, like Send in the Plan panel: laid
    // out first, from the bottom, so the sections scroll above it.
    ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
        job::go_to_prepare(ui, w, t, actions);
        ui.add_space(metrics::SPACE_8);
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            scroll(ui, st, snap, hands, t, actions, objects, pad);
        });
    });
}

/// The inspector's sections in a scroll area: the object inspector with
/// a selection, else the Job panel.
#[allow(clippy::too_many_arguments)]
fn scroll(
    ui: &mut Ui,
    st: &mut PrepareState,
    snap: &Snapshot,
    hands: &mut Env<'_>,
    t: &Tokens,
    actions: &mut Vec<Action>,
    objects: bool,
    pad: f32,
) {
    // A bar that fits the panel's right padding: 2 pt from the content,
    // 6 pt wide, 4 pt from the panel's edge.
    ui.spacing_mut().scroll = egui::style::ScrollStyle {
        bar_width: 6.0,
        bar_inner_margin: metrics::SPACE_2,
        bar_outer_margin: metrics::SPACE_4,
        ..egui::style::ScrollStyle::floating()
    };
    egui::ScrollArea::vertical()
        .id_salt(if objects {
            "flatcraft-inspector-objects"
        } else {
            "flatcraft-inspector"
        })
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // The panel's right padding is the scroll bar's room, so the
            // bar never lies over a reset arrow or the Keep aspect lock.
            ui.set_max_width((ui.available_width() - pad).max(0.0));
            blocks::panel_spacing(ui);
            if objects {
                object::panel(ui, st, snap, hands, t, actions);
            } else {
                let (line, card) = job_subtitle(st, snap);
                blocks::heading(ui, "Job", line, card);
                // The Bridge tool with nothing selected: the width the
                // next bridge gets, above the job.
                if st.bridge_tool.is_some() && snap.selection.is_empty() {
                    bridge::new_bridges(ui, snap, actions);
                }
                // A new handwriting that waits at its marker comes first.
                handwriting::section(ui, st, snap, hands, t, actions);
                job::panel(ui, st, snap, t, actions);
            }
            // Room under the last row, so it scrolls clear of Go to Prepare.
            ui.add_space(metrics::SPACE_8);
        });
}
