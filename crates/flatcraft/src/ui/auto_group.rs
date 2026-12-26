//! Auto-arrange and Auto-copy groups in the window: the actions that make
//! one (they ask for a frame on the mat first) and turn one into a normal
//! group, the frame drawn around a group with its handles and the live
//! preview of a resize, the look of the objects that do not fit, and why
//! the actions a group refuses are dimmed. Every text about one group
//! names its kind ([`Kind`]).
//!
//! Units mm, mat coordinates (x right, y down).

use egui::{Color32, Pos2, Stroke};
use flatcraft_core::auto_arrange::MIN_FRAME_MM;
use flatcraft_core::document::ObjectId;
use flatcraft_engine::auto_group::copies::{
    BREAK_IN_COPY, COPIES_SELF, LINKS_STAY, ONE_UNIT, ONLY_OWN, SourceLeaf, UNIT_SHAPE,
    source_refusal_in,
};
use flatcraft_engine::auto_group::{
    Kind, NEEDS_OBJECTS, NO_NESTING_COPY, NOT_AUTO, arrange_refusal, nesting_text,
    outside_frame_note, overflow_note, texts,
};
use flatcraft_engine::placement::AUTO_TURN_DEG;
use kurbo::{Affine, Point, Rect};
use serde_json::json;

use super::Action;
use super::canvas::{self, CanvasView};
use super::canvas_snap;
use super::prepare::{Drag, PrepareState, Snapshot};
use super::theme::Tokens;
use super::tools::Act;

/// The hover card of the Auto-arrange group action.
pub const CARD: &str = "Keeps the selected objects arranged inside a frame you draw. The frame snaps to the grid and to other objects while you draw it. Add, remove or resize one and the others make room, all by themselves. Tetris that plays itself.";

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

/// The hover card of the Auto-copy group action.
pub const COPY_CARD: &str = "Fills a frame you draw with linked copies of the selected object or group, as many as fit. The frame snaps to the grid and to other objects while you draw it. Resize the frame and copies come and go. Change one and they all follow. A sticker press in a box.";

/// What the canvas says while it waits for the frame of an Auto-copy
/// group.
pub const COPY_FRAME_PROMPT: &str = "Drag a frame on the mat to fill it with copies. A click makes a group of one copy that you can grow. Esc cancels.";

/// The hover card of a handle of an Auto-copy group's frame.
pub const COPY_FRAME_HANDLE_CARD: &str =
    "Drag to resize the frame. Copies come and go while you drag. Let go to keep it.";

/// The hover card over an Auto-copy group on the canvas and in the
/// layers list.
pub const COPY_GROUP_CARD: &str = "This group fills its dashed frame with linked copies of one object or group. Drag a handle of the frame for more or fewer, or set a count in the inspector.";

/// What a toast says when a drag held copies of an Auto-copy group
/// together with other objects: nothing moved.
pub const COPY_MIXED_DRAG: &str = "Nothing moved: the drag held copies of an Auto-copy group together with other objects. Drag the copies of one group at a time.";

/// The name of the action that turns an auto group into a normal group.
pub const MAKE_PLAIN_LABEL: &str = "Turn into a normal group";

/// The hover card of "Turn into a normal group".
pub const MAKE_PLAIN_CARD: &str = "Keeps the objects where they are and stops arranging or copying them: the group becomes a normal group. Use it when the layout is right and you want to fine-tune single pieces.";

/// The hover card of "Turn into a normal group" for an Auto-copy group.
pub const MAKE_PLAIN_COPY_CARD: &str = "Keeps the copies where they are and stops adding or removing them. Copies that wait under the frame stay there and are cut again. A group that holds only the original becomes the original on its own. Use it when the layout is right and you want to fine-tune single copies.";

/// The kind of group `g`; `None` when it is no auto group.
pub fn kind_of(snap: &Snapshot, g: u64) -> Option<Kind> {
    Kind::of_group(&snap.tree, ObjectId(g))
}

/// The title, the hover card and the frame handle's hover card of auto
/// group `g`, by its kind.
pub fn group_texts(snap: &Snapshot, g: u64) -> (&'static str, &'static str, &'static str) {
    match kind_of(snap, g) {
        Some(Kind::Copy) => (
            texts(Kind::Copy).name,
            COPY_GROUP_CARD,
            COPY_FRAME_HANDLE_CARD,
        ),
        _ => (GROUP_TITLE, GROUP_CARD, FRAME_HANDLE_CARD),
    }
}

/// The frame tool: the window waits for a frame on the mat before it
/// makes an Auto-arrange group of `ids`, or an Auto-copy group of the one
/// unit `ids` are. A drag draws the frame; a click (or a drag smaller
/// than [`MIN_FRAME_MM`]) takes `suggestion`, the box of the objects.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameTool {
    pub doc_id: u64,
    pub ids: Vec<u64>,
    /// The plain group `ids` are, whole and nothing else: the group itself
    /// becomes the Auto-arrange group (its objects re-flow), instead of
    /// one unit inside a new group.
    pub group_id: Option<u64>,
    pub suggestion: Rect,
    /// Where the drag began (as pressed, not snapped) and the free corner
    /// now, snapped, mm. The preview, the guides, the copy badge and the
    /// made frame all read it.
    pub drag: Option<(Point, Point)>,
    /// It makes an Auto-copy group of `source` instead.
    pub copies: bool,
    /// The one object or whole group `ids` are, for an Auto-copy group.
    pub source: Option<u64>,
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
        copies: false,
        source: None,
    })
}

/// Starts the frame tool for an Auto-copy group of `ids`, which must be
/// one object or one whole group: the unit's box is the suggestion.
/// `None` for anything else, or when it has no box.
pub fn start_copies(snap: &Snapshot, ids: &[u64]) -> Option<FrameTool> {
    let [unit] = snap.units_of(ids)[..] else {
        return None;
    };
    let b = snap.box_of(&snap.leaves_of(unit))?;
    Some(FrameTool {
        doc_id: snap.doc_id,
        ids: ids.to_vec(),
        group_id: None,
        suggestion: at_least_min(b),
        drag: None,
        copies: true,
        source: Some(unit),
    })
}

/// [`start_copies`] or [`start`], as `copies` says: the frame tool again
/// for what it was started with.
pub fn restart(snap: &Snapshot, ids: &[u64], copies: bool) -> Option<FrameTool> {
    if copies {
        start_copies(snap, ids)
    } else {
        start(snap, ids)
    }
}

/// `r` is smaller than the smallest frame either way: a click, no frame.
pub fn too_small(r: Rect) -> bool {
    r.width() < MIN_FRAME_MM || r.height() < MIN_FRAME_MM
}

/// The frame being drawn with the frame tool now; `None` while the tool is
/// off or waits for the press. Its snap targets stay for the whole drag.
pub fn drawn_frame(st: &PrepareState) -> Option<Rect> {
    let tool = st.frame_tool.as_ref()?;
    let (a, b) = tool.drag?;
    Some(frame_of_drag(tool, a, b))
}

/// The frame a drag from `a` to `b` draws: their box, or the suggestion
/// when it is smaller than [`MIN_FRAME_MM`] either way (a click).
pub fn frame_of_drag(st: &FrameTool, a: Point, b: Point) -> Rect {
    let r = Rect::from_points(a, b);
    if too_small(r) { st.suggestion } else { r }
}

/// The command the frame tool runs with `frame`: `group.auto_copy` of
/// its source when it makes copies; else `group.auto_arrange`, for one
/// whole plain group its `group_id`, else the objects' `ids`. A frame
/// smaller than [`MIN_FRAME_MM`] either way counts as a click: the
/// suggestion.
pub fn frame_tool_action(st: &FrameTool, frame: Rect) -> Action {
    let f = if too_small(frame) {
        st.suggestion
    } else {
        frame
    };
    let frame = json!({ "x": f.x0, "y": f.y0, "w": f.width(), "h": f.height() });
    if st.copies {
        let params = match st.source {
            Some(id) => json!({ "id": id, "frame": frame }),
            None => json!({ "frame": frame }),
        };
        return Action::run(st.doc_id, "group.auto_copy", params);
    }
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

/// True when group `g` is an Auto-arrange or Auto-copy group or lies in
/// one, so no auto group may go into it.
pub fn in_auto(snap: &Snapshot, g: Option<u64>) -> bool {
    g.is_some_and(|g| {
        let g = ObjectId(g);
        snap.tree.is_auto(g) || snap.tree.auto_of(g).is_some()
    })
}

/// True when group `g` is an Auto-copy group or lies in one, so nothing
/// may go into it.
pub fn in_copy(snap: &Snapshot, g: Option<u64>) -> bool {
    g.is_some_and(|g| {
        let g = ObjectId(g);
        snap.tree.is_auto_copy(g) || snap.tree.auto_copy_of(g).is_some()
    })
}

/// The kind of the first auto group `ids` pick members of without holding
/// it whole.
fn picked_kind(snap: &Snapshot, ids: &[u64]) -> Option<Kind> {
    let whole = whole_groups(snap, ids);
    ids.iter().find_map(|id| {
        snap.tree
            .ancestors(ObjectId(*id))
            .into_iter()
            .find(|g| snap.tree.is_auto(*g) && !whole.contains(&g.0))
            .and_then(|g| kind_of(snap, g.0))
    })
}

/// The kind of the first auto group `ids` hold whole.
fn whole_kind(snap: &Snapshot, ids: &[u64]) -> Option<Kind> {
    whole_groups(snap, ids)
        .first()
        .and_then(|g| kind_of(snap, *g))
}

/// The units of `ids` that lie in an Auto-copy group `ids` do not hold
/// whole (copies, the source, or objects inside a group copy picked),
/// each with that group.
fn copy_units(snap: &Snapshot, ids: &[u64]) -> Vec<(u64, u64)> {
    let whole = whole_groups(snap, ids);
    snap.units_of(ids)
        .into_iter()
        .filter_map(|u| {
            let g = snap.tree.auto_copy_of(ObjectId(u))?.0;
            (!whole.contains(&g)).then_some((u, g))
        })
        .collect()
}

/// The source of Auto-copy group `g`.
fn source_of(snap: &Snapshot, g: u64) -> Option<u64> {
    snap.tree
        .group(ObjectId(g))?
        .auto_arrange
        .as_ref()?
        .copies
        .map(|c| c.source.0)
}

/// True when unit `u` is a whole group copy of Auto-copy group `g` (a
/// nested group the group holds as one copy).
fn is_group_copy(snap: &Snapshot, u: u64, g: u64) -> bool {
    snap.is_group(u) && snap.tree.parent(ObjectId(u)) == Some(ObjectId(g))
}

/// True when `ids` hold every object of group `g`: taken out or deleted
/// together, the group is left empty and goes, which the engine allows.
fn all_of(snap: &Snapshot, g: u64, ids: &[u64]) -> bool {
    let picked: std::collections::HashSet<u64> =
        ids.iter().flat_map(|i| snap.leaves_of(*i)).collect();
    snap.leaves_of(g).iter().all(|l| picked.contains(l))
}

/// True when unit `u` of Auto-copy group `g` may not leave its place in
/// the group: it is the source, or an object inside a group copy.
fn leaves_place(snap: &Snapshot, u: u64, g: u64) -> bool {
    snap.tree.parent(ObjectId(u)) != Some(ObjectId(g)) || source_of(snap, g) == Some(u)
}

/// Why `ids` cannot become the source of an Auto-copy group, as
/// `group.auto_copy` refuses it, or `None`.
fn copy_source_refusal(snap: &Snapshot, ids: &[u64]) -> Option<&'static str> {
    let [unit] = snap.units_of(ids)[..] else {
        return Some(ONE_UNIT);
    };
    let leaf = |id: ObjectId| {
        snap.object(id.0).map(|o| SourceLeaf {
            test_pattern: o.test_pattern.is_some(),
            offset: o.offset.as_ref(),
            link_group: o.link_group,
        })
    };
    if let Some(why) = source_refusal_in(&snap.tree, ObjectId(unit), leaf) {
        return Some(why);
    }
    snap.tree.auto_of(ObjectId(unit)).map(|g| {
        if snap.tree.is_auto_copy(g) {
            ONLY_OWN
        } else {
            NO_NESTING_COPY
        }
    })
}

/// Why `act` cannot run on `ids` because of an Auto-arrange or Auto-copy
/// group, as the engine refuses it, or `None`. Each text names the kind
/// of the group concerned.
pub fn auto_refusal_for(snap: &Snapshot, act: Act, ids: &[u64]) -> Option<&'static str> {
    // Worked out only for the actions that ask: `blocked` runs for every
    // action every frame.
    let any_copy = || !copy_units(snap, ids).is_empty();
    let whole_copy = || {
        copy_units(snap, ids)
            .iter()
            .any(|(u, g)| is_group_copy(snap, *u, *g))
    };
    match act {
        Act::AutoArrangeGroup => {
            if ids.is_empty() {
                return Some(NEEDS_OBJECTS);
            }
            let units: Vec<ObjectId> = snap.units_of(ids).into_iter().map(ObjectId).collect();
            units
                .iter()
                .any(|u| snap.tree.holds_auto(*u) || snap.tree.auto_of(*u).is_some())
                .then(|| arrange_refusal(&snap.tree, &units))
        }
        Act::AutoCopyGroup => copy_source_refusal(snap, ids),
        Act::MakePlainGroup => whole_alone(snap, ids).is_none().then_some(NOT_AUTO),
        Act::Rotate
        | Act::RotateLeft
        | Act::RotateRight
        | Act::MirrorHorizontal
        | Act::MirrorVertical => whole_kind(snap, ids)
            .map(|k| texts(k).no_turn)
            .or_else(|| whole_copy().then_some(UNIT_SHAPE)),
        Act::CircularPattern => whole_kind(snap, ids)
            .map(|k| texts(k).no_turn)
            .or_else(|| any_copy().then_some(ONLY_OWN)),
        Act::MoveCopy
        | Act::Align(..)
        | Act::DistributeHorizontal
        | Act::DistributeVertical
        | Act::ArrangeOnce
        | Act::ArrangeOncePanel => picked_kind(snap, ids).map(|k| texts(k).member_placed),
        // Every object of a group gone at once takes the group with it;
        // anything less takes copies the group makes itself.
        Act::Delete | Act::CutToClipboard => copy_units(snap, ids)
            .iter()
            .any(|(_, g)| !all_of(snap, *g, ids))
            .then_some(COPIES_SELF),
        // The parts would take the place of a copy, also with the whole
        // group picked.
        Act::BreakApart => ids
            .iter()
            .flat_map(|id| snap.leaves_of(*id))
            .any(|l| snap.tree.auto_copy_of(ObjectId(l)).is_some())
            .then_some(BREAK_IN_COPY),
        // A text, handwriting or basic shape leaves its linked copies: the copies of an
        // Auto-copy group stay linked.
        Act::ConvertToPaths => ids
            .iter()
            .flat_map(|id| snap.leaves_of(*id))
            .any(|l| {
                snap.tree.auto_copy_of(ObjectId(l)).is_some()
                    && snap.object(l).is_some_and(|o| {
                        o.text.is_some() || o.handwriting.is_some() || o.basic_shape.is_some()
                    })
            })
            .then_some(LINKS_STAY),
        Act::Duplicate | Act::Copies | Act::RectangularPattern | Act::Offset => {
            any_copy().then_some(ONLY_OWN)
        }
        // The source, or an object out of a group copy, would leave its
        // place; copies alone would become a new unit.
        Act::Group => {
            let units = copy_units(snap, ids);
            if units.iter().any(|(u, g)| leaves_place(snap, *u, *g)) {
                Some(COPIES_SELF)
            } else {
                (!units.is_empty()).then_some(ONLY_OWN)
            }
        }
        // A group copy taken apart is no copy any more; the source, or an
        // object out of a group copy, may not leave. A lone copy leaves
        // its group, which refills.
        Act::Ungroup => copy_units(snap, ids).into_iter().find_map(|(u, g)| {
            if is_group_copy(snap, u, g) {
                Some(ONLY_OWN)
            } else if leaves_place(snap, u, g) {
                Some(COPIES_SELF)
            } else {
                None
            }
        }),
        _ => None,
    }
}

/// Why `ids` cannot be unlinked: they hold objects of an Auto-copy
/// group, also a whole one (its copies stay linked).
pub fn links_refusal(snap: &Snapshot, ids: &[u64]) -> Option<&'static str> {
    ids.iter()
        .any(|id| snap.tree.auto_copy_of(ObjectId(*id)).is_some())
        .then_some(LINKS_STAY)
}

/// The objects of `ids` that lie in an Auto-copy group.
fn copy_objects(snap: &Snapshot, ids: &[u64]) -> Vec<u64> {
    ids.iter()
        .copied()
        .filter(|id| snap.tree.auto_copy_of(ObjectId(*id)).is_some())
        .collect()
}

/// Why `ids` cannot be linked: `object.link` gives every object the set
/// of the first one, so the objects of Auto-copy groups among them must
/// all be in one set already, which then leads. Objects of two sets, or
/// one without a set, would leave theirs.
pub fn link_refusal(snap: &Snapshot, ids: &[u64]) -> Option<&'static str> {
    let copies = copy_objects(snap, ids);
    let first = copies.first()?;
    let set = snap.object(*first).and_then(|o| o.link_group);
    (set.is_none()
        || copies
            .iter()
            .any(|id| snap.object(*id).and_then(|o| o.link_group) != set))
    .then_some(LINKS_STAY)
}

/// The ids `object.link` gets for `ids`: an object of an Auto-copy group
/// first, so the other objects join its set (the engine allows that).
pub fn link_ids(snap: &Snapshot, ids: &[u64]) -> Vec<u64> {
    let mut out = ids.to_vec();
    if let Some(i) = out
        .iter()
        .position(|id| snap.tree.auto_copy_of(ObjectId(*id)).is_some())
    {
        let lead = out.remove(i);
        out.insert(0, lead);
    }
    out
}

/// What the scale fields and handles say for one object inside a copy.
pub const COPY_CENTRE_NOTE: &str = "Inside a copy of an Auto-copy group, the object always changes about its own centre, so every copy follows.";

/// The objects `ids` pick inside a group copy of an Auto-copy group they
/// do not hold whole (not a whole copy).
fn in_group_copy(snap: &Snapshot, ids: &[u64]) -> Vec<u64> {
    copy_units(snap, ids)
        .into_iter()
        .filter(|(u, g)| !snap.is_group(*u) && snap.tree.parent(ObjectId(*u)) != Some(ObjectId(*g)))
        .map(|(u, _)| u)
        .collect()
}

/// True when `ids` are one object inside a group copy of an Auto-copy
/// group: the W, H and % fields and the handles scale it about its own
/// centre, so every copy follows ([`COPY_CENTRE_NOTE`]). Not with shapes
/// picked inside the object: then they work on the shapes.
pub fn scales_about_centre(snap: &Snapshot, ids: &[u64]) -> bool {
    ids.len() == 1 && super::inside::picks(snap).is_none() && in_group_copy(snap, ids).len() == 1
}

/// [`scales_about_centre`] for the selection.
pub fn selection_scales_about_centre(snap: &Snapshot) -> bool {
    let ids: Vec<u64> = snap.selection.iter().copied().collect();
    scales_about_centre(snap, &ids)
}

/// Why `act` cannot run on the selection because of an auto group, or
/// `None`. `Act::MoveCopy` is its Move mode; `Act::Rotate` also stands
/// for the Angle field.
pub fn auto_refusal(snap: &Snapshot, act: Act) -> Option<&'static str> {
    let ids: Vec<u64> = snap.selection.iter().copied().collect();
    auto_refusal_for(snap, act, &ids)
}

/// Why `ids` cannot be scaled (W, H, % and the scale handles): they hold
/// an auto group with other things, or they are a whole copy inside an
/// Auto-copy group.
pub fn scale_refusal_for(snap: &Snapshot, ids: &[u64]) -> Option<&'static str> {
    if whole_alone(snap, ids).is_none()
        && let Some(k) = whole_kind(snap, ids)
    {
        return Some(texts(k).holds_scale);
    }
    if copy_units(snap, ids)
        .iter()
        .any(|(u, g)| is_group_copy(snap, *u, *g))
    {
        return Some(UNIT_SHAPE);
    }
    // Objects inside group copies scale only one at a time, about their
    // own centre, and only when their box is centred on it (the engine
    // keeps the object's centre, not the box's).
    let inner = in_group_copy(snap, ids);
    if inner.is_empty() {
        return None;
    }
    let off_centre = inner.iter().any(|id| {
        snap.object(*id).is_some_and(|o| {
            o.bounds()
                .is_some_and(|b| (b.center() - o.transform.center_mm).hypot() > CENTRE_EPS_MM)
        })
    });
    (ids.len() > 1 || off_centre).then_some(UNIT_SHAPE)
}

/// How far an object's box centre may lie from its own centre for a scale
/// about the box centre to keep it.
const CENTRE_EPS_MM: f64 = 1e-6;

/// [`scale_refusal_for`] the selection.
pub fn scale_refusal(snap: &Snapshot) -> Option<&'static str> {
    let ids: Vec<u64> = snap.selection.iter().copied().collect();
    scale_refusal_for(snap, &ids)
}

/// The `group.make_plain` of "Turn into a normal group" on `ids`, which
/// must be one whole auto group.
pub fn make_plain_action(snap: &Snapshot, ids: &[u64]) -> Option<Action> {
    let g = whole_alone(snap, ids)?;
    Some(Action::run(
        snap.doc_id,
        "group.make_plain",
        json!({ "group_id": g }),
    ))
}

/// What the window says after `group.make_plain` turned a group of `kind`
/// into a normal group: how many members waited outside the frame and
/// are cut now. `None` when none waited.
pub fn made_plain_note(kind: Kind, result: &serde_json::Value) -> Option<String> {
    match result["outside_frame"].as_array().map_or(0, Vec::len) {
        0 => None,
        n => Some(outside_frame_note(kind, n)),
    }
}

/// Why the rows `units` of the layers list cannot go into group
/// `target`: [`COPIES_SELF`] for the source of an Auto-copy group, or an
/// object of one of its group copies, taken out of it (as the canvas
/// says); [`ONLY_OWN`] for an Auto-copy group (or a group in one); the
/// nesting text when they hold an auto group and `target` is (in) an
/// Auto-arrange group. `None` when they may go in.
pub fn into_refusal(snap: &Snapshot, units: &[u64], target: u64) -> Option<&'static str> {
    let out = units.iter().any(|u| {
        snap.tree.auto_copy_of(ObjectId(*u)).is_some_and(|g| {
            !snap.tree.within(ObjectId(target), g)
                && leaves_place(snap, *u, g.0)
                && !all_of(snap, g.0, units)
        })
    });
    if out {
        return Some(COPIES_SELF);
    }
    let units: Vec<ObjectId> = units.iter().map(|u| ObjectId(*u)).collect();
    let t = Some(target);
    if in_copy(snap, t) {
        return units
            .iter()
            .any(|u| snap.tree.parent(*u) != Some(ObjectId(target)))
            .then_some(ONLY_OWN);
    }
    (in_auto(snap, t) && units.iter().any(|u| snap.tree.holds_auto(*u))).then(|| {
        nesting_text(
            false,
            units
                .iter()
                .any(|u| flatcraft_engine::auto_group::holds_copy(&snap.tree, *u)),
        )
    })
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

/// The group and the live frame of a frame resize, if `d` is one: the
/// snapped frame of this frame, else the pointer's. The preview, the
/// guides and the release all read it, so the drop is what was shown.
pub fn live_frame(d: &Drag) -> Option<(u64, Rect)> {
    match d {
        Drag::FrameSize {
            group,
            handle,
            start,
            current,
            snapped,
            ..
        } => Some((
            *group,
            snapped.unwrap_or_else(|| frame_drag_rect(*start, *handle, *current)),
        )),
        _ => None,
    }
}

/// The command a frame resize sends when it ends, if the frame changed:
/// the frame the preview showed. `group.set_auto_copy` for an Auto-copy
/// group (its count stays), else `group.set_auto_arrange`.
pub fn frame_size_action(snap: &Snapshot, d: &Drag) -> Option<Action> {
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
    let command = match kind_of(snap, *group) {
        Some(Kind::Copy) => "group.set_auto_copy",
        _ => "group.set_auto_arrange",
    };
    Some(Action::run(
        *doc_id,
        command,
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
/// first. An Auto-copy group takes nothing in, so it is never one.
fn shown_frames_at(snap: &Snapshot, mm: Point) -> impl Iterator<Item = u64> + '_ {
    snap.tree
        .groups()
        .iter()
        .rev()
        .filter(|g| !snap.tree.is_auto_copy(g.id))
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
    /// Nothing, and a toast says this: the source of an Auto-copy group
    /// (or an object of a copy) let go outside the frame.
    Refused(&'static str),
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
/// - The source of an Auto-copy group, or objects out of one of its
///   copies, outside the frame: refused. A whole copy leaves.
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
    if snap.tree.is_auto_copy(ObjectId(g)) {
        let stays = !all_of(snap, g, ids)
            && snap
                .units_of(ids)
                .into_iter()
                .any(|u| leaves_place(snap, u, g));
        if stays {
            return DropOutcome::Refused(COPIES_SELF);
        }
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
        DropOutcome::Mixed => Some(Action::Error(mixed_drag(snap, ids).into())),
        DropOutcome::Refused(why) => Some(Action::Error(why.into())),
    }
}

/// Why a mixed drag of `ids` moved nothing: [`COPY_MIXED_DRAG`] when it
/// held copies of an Auto-copy group, else [`MIXED_DRAG`].
pub fn mixed_drag(snap: &Snapshot, ids: &[u64]) -> &'static str {
    if member_groups(snap, ids)
        .iter()
        .any(|g| snap.tree.is_auto_copy(ObjectId(*g)))
    {
        COPY_MIXED_DRAG
    } else {
        MIXED_DRAG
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

/// What the group's hover card adds: the overflow note of its kind, when
/// members do not fit.
pub fn overflow_why(snap: &Snapshot, g: u64) -> Option<String> {
    match overflow_count(snap, g) {
        0 => None,
        n => Some(overflow_note(kind_of(snap, g)?, n)),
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
    let stroke = Stroke::new(canvas::SELECTION_STROKE, t.accent_layout);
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
        Stroke::new(canvas::SELECTION_STROKE, t.accent_layout),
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

/// The objects of the copies a frame resize of an Auto-copy group will
/// remove (the frame now holds fewer): the units the preview has no place
/// for. The canvas draws them faint while the drag lasts.
pub fn copies_going(snap: &Snapshot) -> Vec<u64> {
    let Some((g, _, arranged)) = &snap.frame_preview else {
        return Vec::new();
    };
    if snap.copy_badge.is_none() || kind_of(snap, *g) != Some(Kind::Copy) {
        return Vec::new();
    }
    let kept: std::collections::HashSet<u64> = arranged
        .places
        .iter()
        .map(|p| p.key.0)
        .chain(arranged.overflow.iter().map(|k| k.0))
        .collect();
    snap.tree
        .children(Some(ObjectId(*g)))
        .into_iter()
        .filter(|u| !kept.contains(&u.0))
        .flat_map(|u| snap.leaves_of(u.0))
        .collect()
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
    let stroke = Stroke::new(canvas::SELECTION_STROKE, t.accent_layout);
    let shown = match tool.drag {
        Some((a, b)) => frame_of_drag(tool, a, b),
        None => tool.suggestion,
    };
    canvas::dashed_rect(painter, view.rect_to_screen(shown), stroke);
    let prompt = if tool.copies {
        COPY_FRAME_PROMPT
    } else {
        FRAME_PROMPT
    };
    painter.text(
        rect.left_top() + egui::Vec2::splat(canvas::RULER + super::metrics::SPACE_8),
        egui::Align2::LEFT_TOP,
        prompt,
        super::fonts::medium(super::metrics::TEXT_SECONDARY),
        t.text,
    );
}

/// The count badge of an Auto-copy group's frame while it is drawn or
/// resized ("12 copies"): a small box right of and below the pointer
/// `at`.
pub fn draw_copy_badge(
    painter: &egui::Painter,
    at: Pos2,
    within: egui::Rect,
    text: &str,
    t: &Tokens,
) {
    use super::metrics::{HAIRLINE, SPACE_4, SPACE_8, TEXT_SECONDARY};
    let galley = painter.layout_no_wrap(
        text.to_owned(),
        super::fonts::medium(TEXT_SECONDARY),
        t.text,
    );
    let pad = egui::vec2(SPACE_8, SPACE_4);
    let rect = copy_badge_rect(at, galley.size() + 2.0 * pad, within);
    painter.rect(
        rect,
        t.radius,
        t.surface,
        Stroke::new(HAIRLINE, t.border),
        egui::StrokeKind::Inside,
    );
    painter.galley(rect.min + pad, galley, t.text);
}

/// Where the count badge of `size` goes for the pointer `at`:
/// [`SPACE_12`](super::metrics::SPACE_12) right of and below it, moved
/// back inside `within` (the canvas) when it would stick out.
pub fn copy_badge_rect(at: Pos2, size: egui::Vec2, within: egui::Rect) -> egui::Rect {
    let r = egui::Rect::from_min_size(at + egui::Vec2::splat(super::metrics::SPACE_12), size);
    let dx = (within.max.x - r.max.x)
        .min(0.0)
        .max(within.min.x - r.min.x);
    let dy = (within.max.y - r.max.y)
        .min(0.0)
        .max(within.min.y - r.min.y);
    r.translate(egui::vec2(dx, dy))
}

/// The pointer while the frame tool waits: a drag draws the frame, its
/// free corner snapped (`canvas_snap::snap_drawn_frame`), a click takes the
/// suggestion; either makes the group. Nothing else on the canvas takes
/// the pointer meanwhile.
pub fn tool_pointer(
    ui: &egui::Ui,
    resp: &egui::Response,
    snap: &Snapshot,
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
    // Before the release below, so the frame made is the one shown.
    if let (Some((anchor, _)), Some(p)) = (tool.drag, resp.interact_pointer_pos()) {
        let members = tool.ids.clone();
        let mods = ui.input(|i| i.modifiers);
        let at = canvas_snap::snap_drawn_frame(snap, st, &members, anchor, to_mm(p), mods);
        if let Some(tool) = st.frame_tool.as_mut() {
            tool.drag = Some((anchor, at));
        }
    }
    let Some(tool) = st.frame_tool.as_ref() else {
        return;
    };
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
        canvas_snap::forget(st);
        actions.push(frame_tool_action(&tool, frame));
    }
}
