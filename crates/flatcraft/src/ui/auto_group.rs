//! Auto-arrange groups in the window: the action that makes one (it asks
//! for a frame on the mat first), the frame drawn around a group with its
//! handles and the live preview of a resize, the look of the objects that
//! do not fit, and why the actions a group refuses are dimmed.
//!
//! Units mm, mat coordinates (x right, y down).

use egui::{Color32, Pos2, Stroke};
use flatcraft_core::auto_arrange::MIN_FRAME_MM;
use flatcraft_core::document::ObjectId;
use flatcraft_engine::auto_group::{
    HOLDS_AUTO_SCALE, Kind, MEMBER_PLACED, NEEDS_OBJECTS, NO_NESTING, NO_TURN, overflow_note,
};
use flatcraft_engine::placement::AUTO_TURN_DEG;
use kurbo::{Affine, Point, Rect};
use serde_json::json;

use super::Action;
use super::canvas::{self, CanvasView};
use super::prepare::{Drag, PrepareState, Snapshot};
use super::theme::Tokens;
use super::tools::Act;

/// The hover card of the action.
pub const CARD: &str = "Keeps the selected objects arranged inside a frame you draw. Add, remove or resize one and the others make room, all by themselves. Tetris that plays itself.";

/// What the canvas says while it waits for the frame.
pub const FRAME_PROMPT: &str =
    "Drag a frame on the mat. Click to use the box of the selection. Esc cancels.";

/// The hover card of a handle of a frame.
pub const FRAME_HANDLE_CARD: &str = "Drag to resize the frame. The objects inside arrange again while you drag and keep their own size. Let go to keep it.";

/// What a toast says when a drag held objects of an Auto-arrange group
/// together with other objects (members of two groups, or a member with
/// an object outside it): nothing moved.
pub const MIXED_DRAG: &str = "Nothing moved: the drag held objects of an Auto-arrange group together with other objects. Drag the objects of one group at a time.";

/// The title of the hover card over an Auto-arrange group on the canvas.
pub const GROUP_TITLE: &str = "Auto-arrange group";

/// The hover card over an Auto-arrange group on the canvas.
pub const GROUP_CARD: &str = "This group keeps its objects arranged inside its dashed frame. Select it and drag a handle of the frame to give them more or less room.";

/// The frame tool: the window waits for a frame on the mat before it
/// makes an Auto-arrange group of `ids`. A drag draws the frame; a click
/// (or a drag smaller than [`MIN_FRAME_MM`]) takes `suggestion`, the box
/// of the objects.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameTool {
    pub doc_id: u64,
    pub ids: Vec<u64>,
    /// The plain group `ids` are, whole and nothing else: the group itself
    /// becomes the Auto-arrange group (its objects re-flow), instead of
    /// one unit inside a new group.
    pub group_id: Option<u64>,
    pub suggestion: Rect,
    /// Where the drag began and where the pointer is now, mm.
    pub drag: Option<(Point, Point)>,
}

/// `r` grown about its centre to at least [`MIN_FRAME_MM`] each way.
fn at_least_min(r: Rect) -> Rect {
    let c = r.center();
    let w = r.width().max(MIN_FRAME_MM);
    let h = r.height().max(MIN_FRAME_MM);
    Rect::from_center_size(c, (w, h))
}

/// Starts the frame tool for the objects `ids`; `None` when they have no
/// box (nothing shown yet).
pub fn start(snap: &Snapshot, ids: &[u64]) -> Option<FrameTool> {
    let b = snap.box_of(ids)?;
    let group_id = match snap.units_of(ids).as_slice() {
        [g] if snap.is_group(*g)
            && !snap.tree.holds_auto(ObjectId(*g))
            && snap.tree.auto_of(ObjectId(*g)).is_none() =>
        {
            Some(*g)
        }
        _ => None,
    };
    Some(FrameTool {
        doc_id: snap.doc_id,
        ids: ids.to_vec(),
        group_id,
        suggestion: at_least_min(b),
        drag: None,
    })
}

/// The frame a drag from `a` to `b` draws: their box, or the suggestion
/// when it is smaller than [`MIN_FRAME_MM`] either way (a click).
pub fn frame_of_drag(st: &FrameTool, a: Point, b: Point) -> Rect {
    let r = Rect::from_points(a, b);
    if r.width() < MIN_FRAME_MM || r.height() < MIN_FRAME_MM {
        st.suggestion
    } else {
        r
    }
}

/// The `group.auto_arrange` the frame tool runs with `frame`: for one
/// whole plain group its `group_id`, else the objects' `ids`. A frame
/// smaller than [`MIN_FRAME_MM`] either way counts as a click: the
/// suggestion.
pub fn frame_tool_action(st: &FrameTool, frame: Rect) -> Action {
    let f = if frame.width() < MIN_FRAME_MM || frame.height() < MIN_FRAME_MM {
        st.suggestion
    } else {
        frame
    };
    let frame = json!({ "x": f.x0, "y": f.y0, "w": f.width(), "h": f.height() });
    let params = match st.group_id {
        Some(g) => json!({ "group_id": g, "frame": frame }),
        None => json!({ "ids": st.ids, "frame": frame }),
    };
    Action::run(st.doc_id, "group.auto_arrange", params)
}

// ---------------------------------------------------------------- what is picked

/// The Auto-arrange groups that `ids` hold whole: every object of the
/// group is among them, and the group has 2 or more objects or is not the
/// group the person is in (a lone object picked inside its group is a
/// member, as the engine reads an object's id). For the selection itself
/// the snapshot's answer ([`Snapshot::whole`]), worked out once.
pub fn whole_groups(snap: &Snapshot, ids: &[u64]) -> Vec<u64> {
    if let Some(whole) = &snap.whole
        && ids.iter().eq(snap.selection.iter())
    {
        return whole.clone();
    }
    let set: std::collections::HashSet<u64> = ids.iter().copied().collect();
    snap.tree
        .groups()
        .iter()
        .filter(|g| g.auto_arrange.is_some())
        .map(|g| g.id.0)
        .filter(|g| {
            let leaves = snap.leaves_of(*g);
            !leaves.is_empty()
                && leaves.iter().all(|l| set.contains(l))
                && (leaves.len() >= 2 || snap.entered != Some(*g))
        })
        .collect()
}

/// Whether `ids` hold an object of an Auto-arrange group they do not hold
/// whole: a member picked inside the group.
pub fn member_picked(snap: &Snapshot, ids: &[u64]) -> bool {
    let whole = whole_groups(snap, ids);
    ids.iter().any(|id| {
        snap.tree
            .ancestors(ObjectId(*id))
            .into_iter()
            .filter(|g| snap.tree.is_auto(*g))
            .any(|g| !whole.contains(&g.0))
    })
}

/// The Auto-arrange group `ids` are, whole and nothing else.
pub fn whole_alone(snap: &Snapshot, ids: &[u64]) -> Option<u64> {
    match whole_groups(snap, ids).as_slice() {
        [g] if ids
            .iter()
            .all(|id| snap.tree.within(ObjectId(*id), ObjectId(*g))) =>
        {
            Some(*g)
        }
        _ => None,
    }
}

/// The ids to send for `ids`: with the id of every Auto-arrange group they
/// hold whole, so the engine reads a group of one object as the group and
/// not as its member.
pub fn named_ids(snap: &Snapshot, ids: &[u64]) -> Vec<u64> {
    let mut out = ids.to_vec();
    for g in whole_groups(snap, ids) {
        if snap.leaves_of(g).len() == 1 && !out.contains(&g) {
            out.push(g);
        }
    }
    out
}

/// True when group `g` is an Auto-arrange group or lies in one, so no
/// Auto-arrange group may go into it (`NO_NESTING`).
pub fn in_auto(snap: &Snapshot, g: Option<u64>) -> bool {
    g.is_some_and(|g| {
        let g = ObjectId(g);
        snap.tree.is_auto(g) || snap.tree.auto_of(g).is_some()
    })
}

/// Why `act` cannot run on `ids` because of an Auto-arrange group, as the
/// engine refuses it, or `None`.
pub fn auto_refusal_for(snap: &Snapshot, act: Act, ids: &[u64]) -> Option<&'static str> {
    match act {
        Act::AutoArrangeGroup => {
            if ids.is_empty() {
                Some(NEEDS_OBJECTS)
            } else if ids
                .iter()
                .any(|id| snap.tree.auto_of(ObjectId(*id)).is_some())
            {
                Some(NO_NESTING)
            } else {
                None
            }
        }
        Act::Rotate
        | Act::RotateLeft
        | Act::RotateRight
        | Act::MirrorHorizontal
        | Act::MirrorVertical
        | Act::CircularPattern => (!whole_groups(snap, ids).is_empty()).then_some(NO_TURN),
        Act::MoveCopy
        | Act::Align(..)
        | Act::DistributeHorizontal
        | Act::DistributeVertical
        | Act::ArrangeOnce
        | Act::ArrangeOncePanel => member_picked(snap, ids).then_some(MEMBER_PLACED),
        _ => None,
    }
}

/// Why `act` cannot run on the selection because of an Auto-arrange
/// group, or `None`. `Act::MoveCopy` is its Move mode; `Act::Rotate` also
/// stands for the Angle field.
pub fn auto_refusal(snap: &Snapshot, act: Act) -> Option<&'static str> {
    let ids: Vec<u64> = snap.selection.iter().copied().collect();
    auto_refusal_for(snap, act, &ids)
}

/// Why `ids` cannot be scaled (W, H, % and the scale handles): they hold
/// an Auto-arrange group with other things.
pub fn scale_refusal_for(snap: &Snapshot, ids: &[u64]) -> Option<&'static str> {
    (!whole_groups(snap, ids).is_empty() && whole_alone(snap, ids).is_none())
        .then_some(HOLDS_AUTO_SCALE)
}

/// [`scale_refusal_for`] the selection.
pub fn scale_refusal(snap: &Snapshot) -> Option<&'static str> {
    let ids: Vec<u64> = snap.selection.iter().copied().collect();
    scale_refusal_for(snap, &ids)
}

// ---------------------------------------------------------------- frame drag

/// The frame of a drag of handle `handle` (as `canvas` numbers them) of
/// `start` to `current`: the edges the handle holds follow the pointer,
/// freely, and never come closer than [`MIN_FRAME_MM`].
pub fn frame_drag_rect(start: Rect, handle: usize, current: Point) -> Rect {
    let (mut x0, mut y0, mut x1, mut y1) = (start.x0, start.y0, start.x1, start.y1);
    let (left, top, right, bottom) = match handle {
        0 => (true, true, false, false),
        1 => (false, true, true, false),
        2 => (false, false, true, true),
        3 => (true, false, false, true),
        4 => (false, true, false, false),
        5 => (false, false, true, false),
        6 => (false, false, false, true),
        _ => (true, false, false, false),
    };
    if left {
        x0 = current.x.min(x1 - MIN_FRAME_MM);
    }
    if right {
        x1 = current.x.max(x0 + MIN_FRAME_MM);
    }
    if top {
        y0 = current.y.min(y1 - MIN_FRAME_MM);
    }
    if bottom {
        y1 = current.y.max(y0 + MIN_FRAME_MM);
    }
    Rect::new(x0, y0, x1, y1)
}

/// The group and the live frame of a frame resize, if `d` is one.
pub fn live_frame(d: &Drag) -> Option<(u64, Rect)> {
    match d {
        Drag::FrameSize {
            group,
            handle,
            start,
            current,
            ..
        } => Some((*group, frame_drag_rect(*start, *handle, *current))),
        _ => None,
    }
}

/// The `group.set_auto_arrange` a frame resize sends when it ends, if
/// the frame changed: the frame the preview showed.
pub fn frame_size_action(d: &Drag) -> Option<Action> {
    let Drag::FrameSize {
        doc_id,
        group,
        start,
        ..
    } = d
    else {
        return None;
    };
    let (_, f) = live_frame(d)?;
    if f == *start {
        return None;
    }
    Some(Action::run(
        *doc_id,
        "group.set_auto_arrange",
        json!({
            "group_id": group,
            "frame": { "x": f.x0, "y": f.y0, "w": f.width(), "h": f.height() },
        }),
    ))
}

// ---------------------------------------------------------------- drop to join, drag out

/// What a move drag remembers for its drop: the Auto-arrange groups
/// whose frame its objects overlapped when it began. An object never
/// joins such a group by a drop, so a base shape under a group stays a
/// base shape when it is nudged by mouse.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DragJoin {
    pub start_frames: Vec<u64>,
}

/// Whether `a` and `b` share some area.
fn overlaps(a: Rect, b: Rect) -> bool {
    a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1
}

/// The [`DragJoin`] of a move drag of `ids` that begins now: the frames
/// the box of any of the objects overlaps.
pub fn drag_join(snap: &Snapshot, ids: &[u64]) -> DragJoin {
    let boxes: Vec<Rect> = ids
        .iter()
        .filter_map(|id| snap.object(*id)?.bounds())
        .collect();
    let start_frames = snap
        .tree
        .groups()
        .iter()
        .filter_map(|g| Some((g.id.0, g.auto_arrange.as_ref()?.frame)))
        .filter(|(_, f)| boxes.iter().any(|b| overlaps(*b, *f)))
        .map(|(g, _)| g)
        .collect();
    DragJoin { start_frames }
}

/// The Auto-arrange groups of the members among `ids`: the groups they
/// lie in and do not hold whole (members picked inside their group).
fn member_groups(snap: &Snapshot, ids: &[u64]) -> Vec<u64> {
    let whole = whole_groups(snap, ids);
    let mut out: Vec<u64> = Vec::new();
    for id in ids {
        if let Some(g) = snap.tree.auto_of(ObjectId(*id))
            && !whole.contains(&g.0)
            && !out.contains(&g.0)
        {
            out.push(g.0);
        }
    }
    out
}

/// The shown Auto-arrange groups whose frame holds `mm`, the topmost
/// first.
fn shown_frames_at(snap: &Snapshot, mm: Point) -> impl Iterator<Item = u64> + '_ {
    snap.tree
        .groups()
        .iter()
        .rev()
        .filter_map(|g| Some((g.id.0, g.auto_arrange.as_ref()?.frame)))
        .filter(move |(g, f)| {
            f.contains(mm)
                && snap
                    .leaves_of(*g)
                    .iter()
                    .any(|l| snap.object(*l).is_some_and(|o| o.visible))
        })
        .map(|(g, _)| g)
}

/// The Auto-arrange group a move drag of `ids` may join when it is let
/// go with the pointer at `mm`: the topmost group under the pointer
/// whose frame the objects did not overlap when the drag began and that
/// does not hold them already. `None` when the drag holds an
/// Auto-arrange group (no nesting).
pub fn drop_target(snap: &Snapshot, ids: &[u64], join: &DragJoin, mm: Point) -> Option<u64> {
    if !whole_groups(snap, ids).is_empty() {
        return None;
    }
    shown_frames_at(snap, mm).find(|g| {
        !join.start_frames.contains(g)
            && !ids
                .iter()
                .any(|id| snap.tree.within(ObjectId(*id), ObjectId(*g)))
    })
}

/// What the release of a move drag does. See [`drop_outcome`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropOutcome {
    /// `object.move`.
    Move,
    /// `object.move_to_group` into this group (`None`: the top level).
    Into(Option<u64>),
    /// Nothing: members let go inside their own frame stay at their places.
    Back,
    /// Nothing, and a toast says why: members of several groups, or
    /// members with other objects.
    Mixed,
}

/// What a move drag of `ids` does when it is let go with the pointer at
/// `mm`. The highlight and the release both ask this, so the highlight
/// never promises a join that does not happen.
///
/// - Objects outside Auto-arrange groups over a frame they may join
///   ([`drop_target`]): they join it.
/// - Members picked inside their group: inside its frame they go back to
///   their places, whatever lies over it; outside it they join the frame
///   under the pointer, or leave for the group around theirs (or the top
///   level).
/// - Members of several groups, or members with other objects: nothing.
/// - Anything else: a move.
pub fn drop_outcome(snap: &Snapshot, ids: &[u64], join: &DragJoin, mm: Point) -> DropOutcome {
    let own = member_groups(snap, ids);
    let Some(&g) = own.first() else {
        return match drop_target(snap, ids, join, mm) {
            Some(t) => DropOutcome::Into(Some(t)),
            None => DropOutcome::Move,
        };
    };
    let alone = own.len() == 1
        && ids
            .iter()
            .all(|id| snap.tree.auto_of(ObjectId(*id)) == Some(ObjectId(g)));
    if !alone {
        return DropOutcome::Mixed;
    }
    if snap.frame_of(g).is_some_and(|f| f.contains(mm)) {
        return DropOutcome::Back;
    }
    DropOutcome::Into(
        drop_target(snap, ids, join, mm).or_else(|| snap.tree.parent(ObjectId(g)).map(|p| p.0)),
    )
}

/// The group the drag `d` would join if it were let go now, for the
/// highlight: only a move of objects whose release joins a group.
pub fn drag_target(snap: &Snapshot, d: &Drag) -> Option<u64> {
    match d {
        Drag::Move {
            ids,
            current,
            join,
            shapes: None,
            ..
        } => match drop_outcome(snap, ids, join, *current) {
            DropOutcome::Into(Some(g))
                if snap.frame_of(g).is_some_and(|f| f.contains(*current)) =>
            {
                Some(g)
            }
            _ => None,
        },
        _ => None,
    }
}

/// What the release of a move drag of `ids` by `by` sends, with the
/// pointer at `mm` ([`drop_outcome`]). Each is one step to undo; a
/// mixed drag sends no command and a toast says why. `None` when nothing
/// moved or the members go back to their places.
pub fn move_release(
    snap: &Snapshot,
    doc_id: u64,
    ids: &[u64],
    join: &DragJoin,
    mm: Point,
    by: kurbo::Vec2,
) -> Option<Action> {
    if by.hypot() <= 1e-9 {
        return None;
    }
    match drop_outcome(snap, ids, join, mm) {
        DropOutcome::Move => Some(Action::run(
            doc_id,
            "object.move",
            json!({ "ids": named_ids(snap, ids), "dx_mm": by.x, "dy_mm": by.y }),
        )),
        DropOutcome::Into(group_id) => Some(Action::run(
            doc_id,
            "object.move_to_group",
            json!({ "ids": ids, "group_id": group_id, "moved_by_mm": [by.x, by.y] }),
        )),
        DropOutcome::Back => None,
        DropOutcome::Mixed => Some(Action::Error(MIXED_DRAG.into())),
    }
}

// ---------------------------------------------------------------- drawing

/// How many members of group `g` do not fit its frame: the copies of an
/// Auto-copy group, the objects of an Auto-arrange group.
pub fn overflow_count(snap: &Snapshot, g: u64) -> usize {
    if let Some(a) = snap
        .tree
        .group(ObjectId(g))
        .and_then(|n| n.auto_arrange.as_ref())
        && Kind::of(a) == Kind::Copy
    {
        return a.overflow.len();
    }
    snap.leaves_of(g)
        .iter()
        .filter(|l| snap.object(**l).is_some_and(|o| o.overflow))
        .count()
}

/// What the group's hover card adds: the overflow note, when objects do
/// not fit.
pub fn overflow_why(snap: &Snapshot, g: u64) -> Option<String> {
    match overflow_count(snap, g) {
        0 => None,
        n => Some(overflow_note(
            Kind::of_group(&snap.tree, ObjectId(g)).unwrap_or(Kind::Arrange),
            n,
        )),
    }
}

/// The Auto-arrange group whose frame holds `mm`, the topmost first.
pub fn frame_at(snap: &Snapshot, mm: Point) -> Option<u64> {
    snap.tree
        .groups()
        .iter()
        .rev()
        .filter_map(|g| Some((g.id.0, g.auto_arrange.as_ref()?.frame)))
        .find(|(_, f)| f.contains(mm))
        .map(|(g, _)| g)
}

/// The Auto-arrange groups whose frame shows now: those the selection
/// lies in or holds, and the one under the pointer (`hover`, mm: over a
/// member or the frame).
pub fn shown_frames(snap: &Snapshot, hover: Option<(Option<u64>, Point)>) -> Vec<u64> {
    let mut out: Vec<u64> = Vec::new();
    let mut add = |g: u64| {
        if !out.contains(&g) {
            out.push(g);
        }
    };
    for id in &snap.selection {
        if let Some(g) = snap.tree.auto_of(ObjectId(*id)) {
            add(g.0);
        }
    }
    if let Some((leaf, mm)) = hover {
        if let Some(g) = leaf.and_then(|l| snap.tree.auto_of(ObjectId(l))) {
            add(g.0);
        }
        if let Some(g) = frame_at(snap, mm) {
            add(g);
        }
    }
    out
}

/// Draws the dashed frames of `groups`; the one being resized where the
/// drag has it.
pub fn draw_frames(
    painter: &egui::Painter,
    snap: &Snapshot,
    view: &CanvasView,
    groups: &[u64],
    live: Option<(u64, Rect)>,
    t: &Tokens,
) {
    let stroke = Stroke::new(canvas::SELECTION_STROKE, t.accent_prepare);
    for g in groups {
        let frame = match live {
            Some((lg, f)) if lg == *g => Some(f),
            _ => snap.frame_of(*g),
        };
        if let Some(f) = frame {
            canvas::dashed_rect(painter, view.rect_to_screen(f), stroke);
        }
    }
}

/// The frame a move drag would drop into, drawn solid in the accent
/// colour.
pub fn draw_drop_target(
    painter: &egui::Painter,
    snap: &Snapshot,
    view: &CanvasView,
    drag: Option<&Drag>,
    t: &Tokens,
) {
    let Some(f) = drag
        .and_then(|d| drag_target(snap, d))
        .and_then(|g| snap.frame_of(g))
    else {
        return;
    };
    painter.rect_stroke(
        view.rect_to_screen(f),
        0.0,
        Stroke::new(canvas::SELECTION_STROKE, t.accent_prepare),
        egui::StrokeKind::Middle,
    );
}

/// The objects that do not fit their frame: the did-not-fit look of the
/// Arrange once preview, in the warning colour.
pub fn draw_overflow(painter: &egui::Painter, snap: &Snapshot, view: &CanvasView, warn: Color32) {
    let ids: Vec<u64> = snap
        .objects
        .iter()
        .filter(|o| o.visible && o.overflow)
        .map(|o| o.id)
        .collect();
    canvas::draw_did_not_fit(painter, snap, view, warn, &ids);
}

/// The ghosts of a frame resize: each unit of the group at its preview
/// place (see `Snapshot::frame_preview`), as the Arrange once ghosts.
pub fn preview_ghosts(snap: &Snapshot) -> Vec<(u64, Affine)> {
    let Some((g, _, arranged)) = &snap.frame_preview else {
        return Vec::new();
    };
    let turned_now: Vec<u64> = snap
        .tree
        .group(ObjectId(*g))
        .and_then(|n| n.auto_arrange.as_ref())
        .map(|a| a.turned.iter().map(|i| i.0).collect())
        .unwrap_or_default();
    let mut out = Vec::new();
    for p in &arranged.places {
        let leaves: Vec<u64> = snap
            .leaves_of(p.key.0)
            .into_iter()
            .filter(|l| snap.object(*l).is_some_and(|o| o.visible))
            .collect();
        let Some(now) = leaves
            .iter()
            .filter_map(|l| snap.object(*l)?.arrange_bounds())
            .reduce(|a, b| a.union(b))
        else {
            continue;
        };
        let was = turned_now.contains(&p.key.0);
        let deg = match (was, p.turned) {
            (false, true) => AUTO_TURN_DEG,
            (true, false) => -AUTO_TURN_DEG,
            _ => 0.0,
        };
        let c = now.center();
        let m = Affine::translate(p.at.center().to_vec2())
            * Affine::rotate(deg.to_radians())
            * Affine::translate(-c.to_vec2());
        for l in leaves {
            if let Some(o) = snap.object(l) {
                out.push((l, m * Affine::translate(o.transform.center_mm.to_vec2())));
            }
        }
    }
    out
}

/// The frame tool's frame on screen while it is drawn: a dashed box in
/// the accent colour, and the prompt at the canvas's top left.
pub fn draw_tool(
    painter: &egui::Painter,
    rect: egui::Rect,
    view: &CanvasView,
    tool: &FrameTool,
    t: &Tokens,
) {
    let stroke = Stroke::new(canvas::SELECTION_STROKE, t.accent_prepare);
    let shown = match tool.drag {
        Some((a, b)) => frame_of_drag(tool, a, b),
        None => tool.suggestion,
    };
    canvas::dashed_rect(painter, view.rect_to_screen(shown), stroke);
    painter.text(
        rect.left_top() + egui::Vec2::splat(canvas::RULER + super::metrics::SPACE_8),
        egui::Align2::LEFT_TOP,
        FRAME_PROMPT,
        super::fonts::medium(super::metrics::TEXT_SECONDARY),
        t.text,
    );
}

/// The pointer while the frame tool waits: a drag draws the frame, a
/// click takes the suggestion; either makes the group. Nothing else on
/// the canvas takes the pointer meanwhile.
pub fn tool_pointer(
    ui: &egui::Ui,
    resp: &egui::Response,
    st: &mut PrepareState,
    actions: &mut Vec<Action>,
) {
    ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    let view = st.view;
    let to_mm = |p: Pos2| view.screen_to_mm(p);
    let Some(tool) = st.frame_tool.as_mut() else {
        return;
    };
    if resp.drag_started_by(egui::PointerButton::Primary) {
        let origin = ui
            .input(|i| i.pointer.press_origin())
            .or(resp.interact_pointer_pos())
            .unwrap_or_default();
        let mm = to_mm(origin);
        tool.drag = Some((mm, mm));
    }
    if let (Some((_, cur)), Some(p)) = (tool.drag.as_mut(), resp.interact_pointer_pos()) {
        *cur = to_mm(p);
    }
    let done = if resp.drag_stopped() {
        tool.drag.map(|(a, b)| Rect::from_points(a, b))
    } else if resp.clicked_by(egui::PointerButton::Primary) {
        Some(tool.suggestion)
    } else {
        None
    };
    if let Some(frame) = done
        && let Some(tool) = st.frame_tool.take()
    {
        actions.push(frame_tool_action(&tool, frame));
    }
}
