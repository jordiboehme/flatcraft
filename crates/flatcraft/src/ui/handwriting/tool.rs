//! The Handwriting tool: a click on the mat sets where the first line
//! starts, and the Handwriting section takes the words. Nothing gets into
//! the project before Apply.

use egui::{Align2, Color32, Painter, Pos2, Rect, Response, Stroke, Ui, Vec2, vec2};
use flatcraft_core::text::Align;
use kurbo::Point;
use serde_json::json;

use super::super::canvas::{self, CanvasView};
use super::super::inspector::InspectorView;
use super::super::prepare::{PrepareState, Snapshot};
use super::super::rails::SidePanel;
use super::super::theme::Tokens;
use super::super::{Action, fonts, metrics};
use super::{Draft, HandwritingState, Of};

/// The title of the tool.
pub const TITLE: &str = "Handwriting";

/// The hover card of the Handwriting button.
pub const CARD: &str = "Click on the mat and type a few lines. FlatCraft writes them with a pen like a person would, no two letters quite the same. Made for cards, envelopes and gift tags.";

/// The one line the canvas shows while the tool is on.
pub const HINT: &str = "Click where the first line starts. Esc: back to selecting.";

/// The card of the section while the marker waits for the first Apply.
pub const MARKER_CARD: &str = "The first line starts at the marker on the mat. Apply writes it.";

/// Esc with words that are not written: they stay.
pub const WORDS_WAIT: &str = "Your words are still here and not written yet. Click Apply to write them, or Discard changes to forget them.";

/// A click while the first writing is made.
pub const STILL_WRITING: &str =
    "FlatCraft is still writing here. Wait until it is done, or click Stop.";

/// The marker, in points: an arm of the cross, and the baseline.
const ARM: f32 = 4.0;
const BASELINE: f32 = 24.0;
/// A double-click so near to the marker, in points, goes to its words.
const NEAR: f32 = 12.0;

/// Starts the tool: the next click on the mat sets the starting point.
/// Any other tool ends, so only one owns the pointer.
pub fn start(st: &mut PrepareState) {
    super::super::text_edit::end_tool(st);
    super::super::bridge_tool::end(st);
    super::super::shape_tool::end(st);
    st.frame_tool = None;
    st.keep_pick = None;
    st.handwriting_tool = true;
}

/// Leaves the tool, for another one or for selecting. A marker without
/// words goes, words wait.
pub fn leave(st: &mut PrepareState) {
    st.handwriting_tool = false;
    st.handwriting.forget_unused(None);
}

/// The pointer while the tool is on. A click on the mat, or a drag where
/// it starts, sets the starting point, and the tool ends.
pub fn pointer(
    ui: &Ui,
    resp: &Response,
    snap: &Snapshot,
    st: &mut PrepareState,
    actions: &mut Vec<Action>,
) {
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }
    let button = egui::PointerButton::Primary;
    let at = if resp.drag_started_by(button) {
        ui.input(|i| i.pointer.press_origin())
            .or(resp.interact_pointer_pos())
    } else if resp.clicked_by(button) {
        resp.interact_pointer_pos()
    } else {
        None
    };
    let Some(at) = at else { return };
    st.handwriting_tool = false;
    let doc_id = snap.doc_id;
    if st.handwriting.writes_new(doc_id) {
        actions.push(Action::Info(STILL_WRITING.into()));
        return;
    }
    let mm = st.view.screen_to_mm(at);
    st.handwriting.drafts.place(doc_id, [mm.x, mm.y]);
    let none: [u64; 0] = [];
    actions.push(Action::run(doc_id, "object.select", json!({ "ids": none })));
    open(st, doc_id);
    ui.ctx().request_repaint();
}

/// Shows the section of the new handwriting, with the cursor in its words.
fn open(st: &mut PrepareState, doc_id: u64) {
    let Some(of) = st.handwriting.drafts.new_one(doc_id).map(|d| d.of) else {
        return;
    };
    st.panel = None;
    st.panels.set_collapsed(SidePanel::Settings, false);
    st.inspector = InspectorView::Selection;
    st.handwriting.to_words = Some(of);
}

/// A double-click at `p` on the empty mat: on the marker it goes to the
/// words.
pub fn double_click(st: &mut PrepareState, snap: &Snapshot, p: Pos2) -> bool {
    let at = st.handwriting.waiting(snap).map(|d| d.of);
    let Some(Of::New { at: [x, y] }) = at else {
        return false;
    };
    let near = st.view.mm_to_screen(Point::new(x, y)).distance(p) <= NEAR;
    if near {
        open(st, snap.doc_id);
    }
    near
}

/// Esc with nothing else to leave: takes a marker without words off the
/// mat. True when there was a marker.
pub fn escape(st: &mut PrepareState, snap: &Snapshot, actions: &mut Vec<Action>) -> bool {
    let Some(d) = st.handwriting.waiting(snap) else {
        return false;
    };
    let words = d.has_words();
    if st.handwriting.writes_new(snap.doc_id) {
        // Only Stop ends it.
    } else if words {
        actions.push(Action::Info(WORDS_WAIT.into()));
    } else {
        st.handwriting.forget_unused(None);
    }
    true
}

impl HandwritingState {
    /// The new handwriting whose marker shows: it waits while something is
    /// selected.
    pub fn waiting(&self, snap: &Snapshot) -> Option<&Draft> {
        let shown = snap.selection.is_empty() && snap.inside.is_none();
        self.drafts.new_one(snap.doc_id).filter(|_| shown)
    }

    /// The first writing of a new handwriting in this document is made, or
    /// was stopped a moment ago.
    pub fn writes_new(&self, doc_id: u64) -> bool {
        let sent = self.sent.as_ref().map(|s| &s.draft);
        sent.is_some_and(|d| d.doc_id == doc_id && matches!(d.of, Of::New { .. }))
    }

    /// Takes the markers without words off the mats, but the one of the
    /// document `keep`.
    pub fn forget_unused(&mut self, keep: Option<u64>) {
        self.drafts.forget_unused(keep);
    }
}

/// Draws the marker of the new handwriting: a small cross on the line the
/// words will stand on, in the colour of the active step.
pub fn draw_marker(
    painter: &Painter,
    snap: &Snapshot,
    st: &mut PrepareState,
    view: &CanvasView,
    t: &Tokens,
    mat_rgb: [u8; 3],
) {
    let waiting = st.handwriting.waiting(snap);
    let align = waiting.and_then(|d| d.align);
    let of = waiting.map(|d| d.of);
    st.handwriting.marker = None;
    let Some(Of::New { at: [x, y] }) = of else {
        return;
    };
    st.handwriting.marker = Some([x, y]);
    let colour: Color32 = canvas::step_rgb(t, snap.step_colour(snap.active_step.0), mat_rgb);
    let line = Stroke::new(1.5, colour);
    let at = view.mm_to_screen(Point::new(x, y));
    let from = match align.unwrap_or(snap.handwriting_defaults.align) {
        Align::Left => 0.0,
        Align::Centre => -BASELINE / 2.0,
        Align::Right => -BASELINE,
    };
    let left = at + vec2(from, 0.0);
    painter.line_segment([left, left + vec2(BASELINE, 0.0)], line);
    for arm in [vec2(ARM, ARM), vec2(ARM, -ARM)] {
        painter.line_segment([at - arm, at + arm], line);
    }
}

/// The hint while the tool is on.
pub fn draw_hint(painter: &Painter, rect: Rect, t: &Tokens) {
    painter.text(
        rect.left_top() + Vec2::splat(canvas::RULER + metrics::SPACE_8),
        Align2::LEFT_TOP,
        HINT,
        fonts::medium(metrics::TEXT_SECONDARY),
        t.text,
    );
}
