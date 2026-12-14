//! Snapping on the canvas: what a drag lines up with, built once when the
//! drag starts, and the snap of each frame. The rules themselves live in
//! the pure core, `flatcraft_engine::snapping`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use egui::{Color32, Pos2, Stroke, Vec2};
use flatcraft_core::document::ObjectId;
use flatcraft_engine::prefs::SnapPrefs;
use flatcraft_engine::snapping::{
    self, Axis, Feature, Gap, Grid, Kind, Match, Resize, Scene, Source, TargetIndex,
};

use super::canvas::{self, CanvasView, GRID_MM, RULER};
use super::help::{self, PrepareKey};
use super::metrics;
use super::prepare::{Drag, ObjView, PrepareState, Snapshot};

/// The one rule for what snapping lines things up with: what the canvas
/// shows. Objects of the other shown steps count (to line up a pen
/// drawing with the blade's cut), those of a hidden step do not.
pub fn counts_as_target(o: &ObjView) -> bool {
    o.shown()
}

/// The box an object lines up by: a test pattern's page (the frame the
/// person sees and sizes), a bridge's points (its ends and corners, not
/// the edges of its band), else its bounds.
fn target_box(o: &ObjView) -> Option<kurbo::Rect> {
    if o.is_bridge() {
        return o
            .bridge_points()
            .into_iter()
            .map(|p| kurbo::Rect::from_points(p, p))
            .reduce(|a, b| a.union(b));
    }
    o.page.or_else(|| o.bounds())
}

/// The targets of one drag: what was on screen when it started. Kept for
/// the drag only (see [`forget`]); the key tells a stale one apart.
#[derive(Debug, Clone)]
pub struct SnapCache {
    pub doc_id: u64,
    pub doc_rev: u64,
    pub dragged: Vec<u64>,
    /// Built for a resize: linked copies of the dragged objects are left
    /// out, since they change with them.
    pub resize: bool,
    pub index: TargetIndex,
    /// The box of each candidate by id, for the feedback of a frame.
    pub boxes: HashMap<u64, kurbo::Rect>,
    /// The box of the dragged objects and what moves along with them
    /// ([`Snapshot::followers`]) when the targets were built (as
    /// [`canvas::drag_box`] has it), so a move does not work it out again
    /// every frame. A resize snaps the edges of its own box instead (an
    /// outline keeps its distance, it does not scale). Set by [`index`];
    /// `None` from [`SnapCache::new`].
    pub start_box: Option<kurbo::Rect>,
    /// The hidden steps when it was built: they change without a new
    /// revision, and their objects are no targets.
    pub hidden: BTreeSet<flatcraft_core::document::StepId>,
}

impl SnapCache {
    /// The cache of `index`, with its candidate boxes by id.
    pub fn new(
        doc_id: u64,
        doc_rev: u64,
        dragged: Vec<u64>,
        resize: bool,
        index: TargetIndex,
    ) -> Self {
        let boxes = index
            .candidates()
            .iter()
            .map(|c| (c.id, c.bounds))
            .collect();
        Self {
            doc_id,
            doc_rev,
            dragged,
            resize,
            index,
            boxes,
            start_box: None,
            hidden: BTreeSet::new(),
        }
    }

    fn fits(&self, snap: &Snapshot, dragged: &[u64], resize: bool) -> bool {
        self.doc_id == snap.doc_id
            && self.doc_rev == snap.doc_rev
            && self.hidden == snap.step_view.hidden
            && self.dragged == dragged
            && self.resize == resize
    }
}

/// The targets of the drag of `dragged`: the cached ones, or new ones built
/// and stored when the document, its revision, the dragged objects or the
/// kind of drag differ. Every counted object goes in (a group's box needs
/// all its members) except linked outlines that change with the drag; the
/// core then keeps what touches the visible canvas and is not dragged.
pub fn index(
    snap: &Snapshot,
    st: &mut PrepareState,
    dragged: &[u64],
    resize: bool,
) -> Arc<SnapCache> {
    if let Some(c) = &st.snap_cache
        && c.fits(snap, dragged, resize)
    {
        return Arc::clone(c);
    }
    // A resize changes the linked copies of what it scales too.
    let links: BTreeSet<u64> = if resize {
        dragged
            .iter()
            .filter_map(|id| snap.object(*id)?.link_group)
            .collect()
    } else {
        BTreeSet::new()
    };
    // What moves along: the sources of a dragged outline, and an outline
    // all of whose sources move. None of it is a target, and a move snaps
    // their box, so a sticker lines up by its border.
    let moving = snap.followers(dragged);
    // An outline only some of whose sources move stays put during the
    // drag, but it is made again at the drop: its old box is no place to
    // line up with either.
    let remade: HashSet<u64> = moving
        .iter()
        .filter_map(|id| snap.links.by_source.get(id))
        .flatten()
        .copied()
        .filter(|o| !moving.contains(o))
        .collect();
    let boxes: Vec<(ObjectId, kurbo::Rect)> = snap
        .objects
        .iter()
        .filter(|o| counts_as_target(o))
        .filter(|o| !o.link_group.is_some_and(|g| links.contains(&g)))
        .filter(|o| !remade.contains(&o.id))
        .filter_map(|o| Some((ObjectId(o.id), target_box(o)?)))
        .collect();
    // What lies under the rulers is not on screen.
    let mut r = st.canvas_rect;
    if st.show_rulers {
        r.min += egui::vec2(RULER, RULER);
    }
    let screen = r.is_positive().then(|| {
        kurbo::Rect::from_points(st.view.screen_to_mm(r.min), st.view.screen_to_mm(r.max))
    });
    let ids: Vec<ObjectId> = moving.iter().map(|id| ObjectId(*id)).collect();
    let candidates = snapping::candidates(&snap.tree, &boxes, &ids, screen);
    let mut cache = SnapCache::new(
        snap.doc_id,
        snap.doc_rev,
        dragged.to_vec(),
        resize,
        TargetIndex::new(candidates, snap.placement_area()),
    );
    cache.start_box = canvas::drag_box(snap, &moving);
    cache.hidden.clone_from(&snap.step_view.hidden);
    let cache = Arc::new(cache);
    st.snap_cache = Some(Arc::clone(&cache));
    cache
}

/// Everything one frame's snap looks at. The grid counts only while it is
/// shown, the document has a mat, and its lines are far enough apart on
/// screen at this zoom.
pub fn scene<'a>(
    index: &'a TargetIndex,
    prefs: &SnapPrefs,
    px_per_mm: f64,
    show_grid: bool,
    mat_grid: Option<(f64, f64)>,
) -> Scene<'a> {
    let targets = prefs.targets;
    let grid = mat_grid
        .filter(|_| {
            targets.grid && show_grid && snapping::grid_counts(GRID_MM, px_per_mm, prefs.distance())
        })
        .map(|(width_mm, height_mm)| Grid {
            step_mm: GRID_MM,
            width_mm,
            height_mm,
        });
    Scene {
        index,
        grid,
        targets,
        tolerance_mm: prefs.distance() / px_per_mm,
    }
}

/// The scene of this frame's snap on the canvas: the view's zoom, the
/// grid as shown, and the document's mat.
fn frame_scene<'a>(snap: &Snapshot, st: &PrepareState, index: &'a TargetIndex) -> Scene<'a> {
    scene(
        index,
        &st.snapping,
        f64::from(st.view.px_per_mm),
        st.show_grid,
        snap.mat
            .as_ref()
            .map(|m| (m.grid.width_mm, m.grid.height_mm)),
    )
}

/// Snapping works right now: it is on, and the key that suspends it is not
/// held. Read every frame, so pressing or letting go of the key mid-drag
/// counts at once.
pub fn active(st: &PrepareState, mods: egui::Modifiers) -> bool {
    st.snapping.on && !help::held(mods, PrepareKey::SuspendSnap)
}

/// Why the switch of target `kind` on the ribbon is dimmed, the most
/// specific reason first: no mat (for the grid and the mat edges), then
/// the hidden grid (for the grid), then Snap off (for all six). `None`
/// while it applies.
pub fn target_why(
    kind: Kind,
    snap_on: bool,
    has_mat: bool,
    grid_shown: bool,
) -> Option<&'static str> {
    let needs_mat = matches!(kind, Kind::Grid | Kind::MatEdge);
    if needs_mat && !has_mat {
        Some(
            "This document has no mat yet, so there is no grid and no cutting area. Pick a machine with a mat on the Job card.",
        )
    } else if kind == Kind::Grid && !grid_shown {
        Some(
            "The grid is hidden, so there is nothing to snap to. Show it with Grid on the View tab.",
        )
    } else if !snap_on {
        Some("Snap is off, so this waits. Switch Snap on to use it; your choices are kept.")
    } else {
        None
    }
}

/// Whether `drag` is a kind that snaps (a rotate drag never does).
pub fn snaps(drag: Option<&Drag>) -> bool {
    matches!(
        drag,
        Some(
            Drag::Move { .. }
                | Drag::Scale { .. }
                | Drag::PatternSize { .. }
                | Drag::FrameSize { .. }
                | Drag::BridgePoint { .. }
                | Drag::LineEnd { .. }
        )
    )
}

/// Inside an object nothing snaps (the arrow keys and the fields give
/// exact moves), and neither does a drag of picked shapes: true then, and
/// this frame has no lines.
fn no_snap_inside(st: &mut PrepareState) -> bool {
    let inside = st.inside.is_some()
        || st
            .drag
            .as_ref()
            .and_then(super::inside::drag_shapes)
            .is_some();
    if inside {
        st.snap_matches.clear();
    }
    inside
}

/// Drops the targets and the lines of the last drag: it ended or was
/// cancelled, so the next one starts from what is on screen then.
pub fn forget(st: &mut PrepareState) {
    st.snap_cache = None;
    st.snap_matches.clear();
}

/// The box a move snaps this frame, where the snap put it: the box of the
/// dragged objects and what moves along ([`SnapCache::start_box`]) moved
/// by the pointer and the snap. `None` for any other drag.
fn snapped_box(st: &PrepareState, cache: Option<&SnapCache>) -> Option<kurbo::Rect> {
    let Some(Drag::Move {
        start,
        current,
        offset,
        ..
    }) = &st.drag
    else {
        return None;
    };
    Some(cache?.start_box? + (*current - *start + *offset))
}

/// Snaps a move drag for this frame: the dragged box (the drag's own ids
/// and what moves along, see [`SnapCache::start_box`]) moved by the
/// pointer, snapped as one box. Writes the drag's `offset` and this
/// frame's lines; while snapping is not active, no offset and no lines.
pub fn snap_move_drag(snap: &Snapshot, st: &mut PrepareState, mods: egui::Modifiers) {
    if no_snap_inside(st) {
        return;
    }
    let Some(Drag::Move {
        ids,
        start,
        current,
        ..
    }) = &st.drag
    else {
        return;
    };
    let raw = *current - *start;
    let ids = ids.clone();
    // The targets are built on the first frame of the drag, even with the
    // key held: what is on screen when the drag starts. The dragged box
    // comes with them.
    let cache = st.snapping.on.then(|| index(snap, st, &ids, false));
    let moving = cache.as_ref().and_then(|c| c.start_box).map(|b| b + raw);
    let (offset, matches) = match (moving, cache) {
        (Some(moving), Some(cache)) if active(st, mods) => {
            let snapped = snapping::snap_move(moving, &frame_scene(snap, st, &cache.index));
            (snapped.offset(), one_per_line(snapped.matches()))
        }
        _ => (kurbo::Vec2::ZERO, Vec::new()),
    };
    if let Some(Drag::Move { offset: o, .. }) = &mut st.drag {
        *o = offset;
    }
    st.snap_matches = matches;
}

/// Snaps a handle drag for this frame: the moving edges of the stretched
/// selection box to the lines of a move and to matching sizes. A corner
/// moves both axes, a side its own, and both when the shape is kept; the
/// Keep rule of the drag (not equal factors) says whether both factors
/// stay one. Linked copies of the dragged objects are no targets, since
/// they scale along. A snap past the size limits of the texts in it is
/// refused. Writes the drag's `snapped` and this frame's lines; while
/// snapping is not active, neither.
pub fn snap_scale_drag(snap: &Snapshot, st: &mut PrepareState, mods: egui::Modifiers) {
    if no_snap_inside(st) {
        return;
    }
    let Some(
        d @ Drag::Scale {
            ids,
            handle,
            start,
            centre,
            ..
        },
    ) = &st.drag
    else {
        return;
    };
    let Some(raw) = canvas::raw_stretch(d) else {
        return;
    };
    let uniform = canvas::drag_keeps_shape(d);
    let r = Resize {
        start: *start,
        anchor: raw.anchor,
        fx: raw.fx,
        fy: raw.fy,
        uniform,
        centre: *centre,
        moves_x: matches!(handle, 0..=3 | 5 | 7) || uniform,
        moves_y: matches!(handle, 0..=3 | 4 | 6) || uniform,
        min_factor: canvas::MIN_FACTOR,
    };
    let ids = ids.clone();
    let limits = match d {
        Drag::Scale { limits, .. } => *limits,
        _ => None,
    };
    // Built on the first frame, even with the key held (see `snap_move_drag`).
    let cache = st.snapping.on.then(|| index(snap, st, &ids, true));
    let result = cache
        .filter(|_| active(st, mods))
        .and_then(|c| snapping::snap_resize(&r, &frame_scene(snap, st, &c.index)));
    // A snap past the size limits of the texts is refused, guide and all:
    // the box stops at the limit (`canvas::drag_stretch`) and would not
    // meet the line.
    let result = result.filter(|s| {
        let uniform = (s.fx - s.fy).abs() < 1e-12;
        !uniform || limits.is_none_or(|(lo, hi)| (lo..=hi).contains(&s.fx))
    });
    if let Some(Drag::Scale { snapped, .. }) = &mut st.drag {
        *snapped = result.as_ref().map(|s| (s.fx, s.fy));
    }
    st.snap_matches = result.map_or_else(Vec::new, |s| one_per_line(s.matches.iter()));
}

/// Snaps the side drag of a lone test pattern for this frame: the dragged
/// side of its page, on its own axis, like a side handle without Keep
/// aspect (the other side follows the packing, so it never snaps). The
/// smallest size is the one the tests allow. Writes the drag's `snapped`
/// size and this frame's lines; while snapping is not active, neither.
pub fn snap_pattern_drag(snap: &Snapshot, st: &mut PrepareState, mods: egui::Modifiers) {
    let Some(
        d @ Drag::PatternSize {
            id, handle, start, ..
        },
    ) = &st.drag
    else {
        return;
    };
    let (id, handle, start) = (*id, *handle, *start);
    let Some((_, raw, min)) = canvas::pattern_drag_raw(snap, d) else {
        return;
    };
    let across = handle % 2 == 1;
    let size = if across {
        start.width()
    } else {
        start.height()
    };
    let c = start.center();
    let anchor = match handle {
        5 => kurbo::Point::new(start.x0, c.y),
        7 => kurbo::Point::new(start.x1, c.y),
        6 => kurbo::Point::new(c.x, start.y0),
        _ => kurbo::Point::new(c.x, start.y1),
    };
    // The size the page shows: never below the smallest, so the snapped
    // edge is the one you see (and a drag past the anchor does not mirror).
    let factor = raw.max(min) / size;
    let cache = (st.snapping.on && size > 1e-9).then(|| index(snap, st, &[id], true));
    let result = cache.filter(|_| active(st, mods)).and_then(|c| {
        let r = Resize {
            start,
            anchor,
            fx: if across { factor } else { 1.0 },
            fy: if across { 1.0 } else { factor },
            uniform: false,
            centre: false,
            moves_x: across,
            moves_y: !across,
            min_factor: min / size,
        };
        snapping::snap_resize(&r, &frame_scene(snap, st, &c.index))
    });
    // A snap past the most the command takes is refused, guide and all:
    // the page stops at the maximum and shows no line it does not meet.
    let max = flatcraft_engine::patterns::OPEN_HEIGHT_MM.max(min);
    let size_of = |s: &snapping::ResizeSnap| if across { s.fx } else { s.fy } * size;
    let result = result.filter(|s| (min..=max).contains(&size_of(s)));
    if let Some(Drag::PatternSize { snapped, .. }) = &mut st.drag {
        *snapped = result.as_ref().map(size_of);
    }
    st.snap_matches = result.map_or_else(Vec::new, |s| one_per_line(s.matches.iter()));
}

/// Snaps a handle drag of the frame of an Auto-arrange or Auto-copy
/// group for this frame: the edges the handle holds (a corner both axes,
/// a side its own), to the lines of a move and to matching sizes, like a
/// handle drag without Keep aspect. The members arrange again inside, so
/// none of them is a target. A snap that would make the frame smaller
/// than the smallest frame is refused, guide and all. Writes the drag's
/// `snapped` frame and this frame's lines; while snapping is not active,
/// neither.
pub fn snap_frame_drag(snap: &Snapshot, st: &mut PrepareState, mods: egui::Modifiers) {
    let Some(Drag::FrameSize {
        group,
        handle,
        start,
        current,
        ..
    }) = &st.drag
    else {
        return;
    };
    let (group, handle, start) = (*group, *handle, *start);
    let raw = super::auto_group::frame_drag_rect(start, handle, *current);
    let (w, h) = (start.width(), start.height());
    let moves_x = matches!(handle, 0..=3 | 5 | 7) && w > 1e-9;
    let moves_y = matches!(handle, 0..=3 | 4 | 6) && h > 1e-9;
    // The fixed side of each axis: the one the handle does not hold.
    let anchor = kurbo::Point::new(
        if matches!(handle, 0 | 3 | 7) {
            start.x1
        } else {
            start.x0
        },
        if matches!(handle, 0 | 1 | 4) {
            start.y1
        } else {
            start.y0
        },
    );
    let members = snap.leaves_of(group);
    // The members keep their size: linked copies outside the group stay
    // where they are, so they count (not a resize of the members).
    let cache = (st.snapping.on && (moves_x || moves_y)).then(|| index(snap, st, &members, false));
    let r = Resize {
        start,
        anchor,
        fx: if moves_x { raw.width() / w } else { 1.0 },
        fy: if moves_y { raw.height() / h } else { 1.0 },
        uniform: false,
        centre: false,
        moves_x,
        moves_y,
        min_factor: f64::MIN_POSITIVE,
    };
    let result = cache
        .filter(|_| active(st, mods))
        .and_then(|c| snapping::snap_resize(&r, &frame_scene(snap, st, &c.index)));
    let frame_of = |s: &snapping::ResizeSnap| {
        let along = |a: f64, e: f64, f: f64| a + f * (e - a);
        kurbo::Rect::new(
            along(anchor.x, start.x0, s.fx),
            along(anchor.y, start.y0, s.fy),
            along(anchor.x, start.x1, s.fx),
            along(anchor.y, start.y1, s.fy),
        )
        .abs()
    };
    // The smallest frame the command takes, as the pointer's frame keeps it.
    let min = flatcraft_core::auto_arrange::MIN_FRAME_MM - 1e-9;
    let result = result.filter(|s| {
        let f = frame_of(s);
        f.width() >= min && f.height() >= min
    });
    if let Some(Drag::FrameSize { snapped, .. }) = &mut st.drag {
        *snapped = result.as_ref().map(frame_of);
    }
    st.snap_matches = result.map_or_else(Vec::new, |s| one_per_line(s.matches.iter()));
}

/// Snaps a free point a drag places (the end of a line), the objects of
/// `dragged` no targets: where it lands, and this frame's lines. While
/// snapping is not active, `raw` and no lines.
pub fn snap_free_point(
    snap: &Snapshot,
    st: &mut PrepareState,
    raw: kurbo::Point,
    dragged: &[u64],
    mods: egui::Modifiers,
) -> kurbo::Point {
    if !active(st, mods) {
        st.snap_matches.clear();
        return raw;
    }
    let cache = index(snap, st, dragged, false);
    let snapped = snapping::snap_point(raw, &frame_scene(snap, st, &cache.index));
    st.snap_matches = one_per_line(snapped.matches());
    raw + snapped.offset()
}

/// Snaps the free `corner` of a box being drawn from `anchor` (its centre
/// with `centre`), the objects of `dragged` no targets: where it lands, and
/// this frame's lines. While snapping is not active, `corner` and no lines.
pub fn snap_free_corner(
    snap: &Snapshot,
    st: &mut PrepareState,
    anchor: kurbo::Point,
    corner: kurbo::Point,
    centre: bool,
    dragged: &[u64],
    mods: egui::Modifiers,
) -> kurbo::Point {
    if !active(st, mods) {
        st.snap_matches.clear();
        return corner;
    }
    let cache = index(snap, st, dragged, false);
    let scene = frame_scene(snap, st, &cache.index);
    let snapped = snapping::snap_corner(anchor, corner, centre, &scene);
    st.snap_matches = one_per_line(snapped.matches());
    corner + snapped.offset()
}

/// Snaps the free corner of the frame of a new Auto-arrange or Auto-copy
/// group, drawn from `anchor` to the pointer at `raw`, as a shape's corner:
/// where it lands, and this frame's lines. `members` go into the group and
/// get new places there, so they are no targets. A drag too small for a
/// frame is a click and stays one. A snap that would make the frame smaller
/// than the smallest frame, or put it on the other side of the anchor, is
/// refused, guide and all.
pub fn snap_drawn_frame(
    snap: &Snapshot,
    st: &mut PrepareState,
    members: &[u64],
    anchor: kurbo::Point,
    raw: kurbo::Point,
    mods: egui::Modifiers,
) -> kurbo::Point {
    if super::auto_group::too_small(kurbo::Rect::from_points(anchor, raw)) {
        st.snap_matches.clear();
        return raw;
    }
    let at = snap_free_corner(snap, st, anchor, raw, false, members, mods);
    let same_side =
        (at.x < anchor.x) == (raw.x < anchor.x) && (at.y < anchor.y) == (raw.y < anchor.y);
    if same_side && !super::auto_group::too_small(kurbo::Rect::from_points(anchor, at)) {
        at
    } else {
        st.snap_matches.clear();
        raw
    }
}

/// The matches with each line once: a box of no width or height has its
/// start, centre and end on one place, and each would match the same line.
fn one_per_line<'a>(matches: impl Iterator<Item = &'a Match>) -> Vec<Match> {
    let mut out: Vec<Match> = Vec::new();
    for m in matches {
        if !out.iter().any(|o| o.axis == m.axis && o.line == m.line) {
            out.push(m.clone());
        }
    }
    out
}

// ------------------------------------------------------------ drawing

/// How far a guide runs past the boxes it joins, in points.
pub const GUIDE_OVERHANG: f32 = 8.0;
/// The length of a tick across a guide or a marker, in points.
pub const TICK: f32 = 6.0;
/// The arm of the x cross that marks a centre, in points.
pub const CROSS_ARM: f32 = 3.0;
/// How far outside its box a size marker sits, in points.
pub const SIZE_OFFSET: f32 = 6.0;
/// Two places closer than this (mm) are one, as in the core.
const SAME_MM: f64 = snapping::SAME_PLACE_MM;

/// The range of `r` on `axis`.
fn on(axis: Axis, r: kurbo::Rect) -> (f64, f64) {
    match axis {
        Axis::X => (r.x0, r.x1),
        Axis::Y => (r.y0, r.y1),
    }
}

/// The range of `r` across `axis`: along a guide of that axis.
fn across(axis: Axis, r: kurbo::Rect) -> (f64, f64) {
    match axis {
        Axis::X => (r.y0, r.y1),
        Axis::Y => (r.x0, r.x1),
    }
}

/// The point at `at` on `axis` and `t` across it.
fn point(axis: Axis, at: f64, t: f64) -> kurbo::Point {
    match axis {
        Axis::X => kurbo::Point::new(at, t),
        Axis::Y => kurbo::Point::new(t, at),
    }
}

/// The screen direction along a guide of `axis` (a line of constant x
/// runs down) and the direction across it.
fn dirs(axis: Axis) -> (Vec2, Vec2) {
    match axis {
        Axis::X => (Vec2::Y, Vec2::X),
        Axis::Y => (Vec2::X, Vec2::Y),
    }
}

fn join(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    (a.0.min(b.0), a.1.max(b.1))
}

/// A marker on a guide: a tick across it for an edge, an x cross for a
/// centre.
#[derive(Clone, Copy)]
struct Mark {
    at: Pos2,
    centre: bool,
}

/// Where a guide meets box `b`: both ends of the box along the guide for
/// an edge, its middle for a centre.
fn marks(axis: Axis, at: f64, b: kurbo::Rect, centre: bool, view: &CanvasView) -> Vec<Mark> {
    let (t0, t1) = across(axis, b);
    let ts = if centre {
        vec![(t0 + t1) / 2.0]
    } else {
        vec![t0, t1]
    };
    ts.into_iter()
        .map(|t| Mark {
            at: view.mm_to_screen(point(axis, at, t)),
            centre,
        })
        .collect()
}

/// A line from `a` to `b` with a tick across it at each end; `across` is
/// the direction of the ticks.
fn ticked(painter: &egui::Painter, a: Pos2, b: Pos2, across: Vec2, stroke: Stroke) {
    painter.line_segment([a, b], stroke);
    for p in [a, b] {
        painter.line_segment([p - across * TICK / 2.0, p + across * TICK / 2.0], stroke);
    }
}

/// Where the marker of gap `g` goes across its axis: the stored range,
/// except for a gap that ends at the dragged box. That one was found
/// before the other axis snapped, so it is the range the box shares now
/// with the neighbour on the gap's other side, found in `row`.
fn gap_across(g: &Gap, moving: kurbo::Rect, row: &[kurbo::Rect]) -> Option<(f64, f64)> {
    let (s0, s1) = on(g.axis, moving);
    let (c0, c1) = across(g.axis, moving);
    let mid = (g.across.0 + g.across.1) / 2.0;
    // The neighbour: the row member whose side is the gap's other end.
    let neighbour = |end: f64, side: fn((f64, f64)) -> f64| {
        row.iter().find(|b| {
            let (n0, n1) = across(g.axis, **b);
            (side(on(g.axis, **b)) - end).abs() <= SAME_MM
                && n0 <= mid + SAME_MM
                && mid <= n1 + SAME_MM
        })
    };
    let n = if (g.to - s0).abs() <= SAME_MM {
        neighbour(g.from, |r| r.1)
    } else if (g.from - s1).abs() <= SAME_MM {
        neighbour(g.to, |r| r.0)
    } else {
        return Some(g.across);
    };
    let Some(n) = n else {
        return Some(g.across);
    };
    let (n0, n1) = across(g.axis, *n);
    let (lo, hi) = (n0.max(c0), n1.min(c1));
    (lo <= hi + SAME_MM).then_some((lo, hi))
}

/// A mark's place on screen to half a point, to draw each mark once.
fn mark_key(m: &Mark) -> (i64, i64, bool) {
    (
        (m.at.x * 2.0).round() as i64,
        (m.at.y * 2.0).round() as i64,
        m.centre,
    )
}

/// Groups items sorted by `key` whose key is within [`SAME_MM`] of the
/// first of their group.
fn runs<T>(items: &[T], key: impl Fn(&T) -> f64) -> Vec<&[T]> {
    let mut out = Vec::new();
    let mut start = 0;
    for i in 1..=items.len() {
        if i == items.len() || key(&items[i]) - key(&items[start]) > SAME_MM {
            out.push(&items[start..i]);
            start = i;
        }
    }
    out
}

/// Draws what this frame snapped to, over the objects and under the
/// selection frame: a guide through each matched line with its markers
/// and a light highlight on each matched object, a brighter grid line,
/// gap markers with their width, and size markers. In the selection
/// colour of the mat; nothing while the drag snaps on neither axis.
pub fn draw(
    painter: &egui::Painter,
    view: &CanvasView,
    snap: &Snapshot,
    st: &PrepareState,
    mat_rgb: [u8; 3],
    contrast: Color32,
) {
    // A shape being drawn draws its own, against the box it draws.
    if st.snap_matches.is_empty() || super::shape_tool::drawing(st) {
        return;
    }
    let cache = st.snap_cache.as_deref();
    let Some(moving) = snapped_box(st, cache)
        .or_else(|| super::auto_group::drawn_frame(st))
        .or_else(|| canvas::live_box(snap, st))
    else {
        return;
    };
    draw_for(painter, view, snap, st, moving, mat_rgb, contrast);
}

/// [`draw`] for the box `moving` (mm): what lines up with it this frame.
pub fn draw_for(
    painter: &egui::Painter,
    view: &CanvasView,
    snap: &Snapshot,
    st: &PrepareState,
    moving: kurbo::Rect,
    mat_rgb: [u8; 3],
    contrast: Color32,
) {
    if st.snap_matches.is_empty() {
        return;
    }
    let cache = st.snap_cache.as_deref();
    let pick = canvas::rgb(canvas::selection_colour(mat_rgb));
    let stroke = Stroke::new(metrics::HAIRLINE, pick);
    let target = |id: u64| cache.and_then(|c| c.boxes.get(&id).copied());
    let matches = &st.snap_matches;

    // The matched objects, lit.
    let mut lit: HashSet<u64> = HashSet::new();
    for m in matches {
        if let Source::Object(id) = m.line.source
            && lit.insert(id)
            && let Some(b) = target(id)
        {
            let r = view.rect_to_screen(b);
            painter.rect_filled(r, 0.0, pick.gamma_multiply(0.08));
            painter.rect_stroke(
                r,
                0.0,
                Stroke::new(metrics::HAIRLINE, pick.gamma_multiply(0.5)),
                egui::StrokeKind::Middle,
            );
        }
    }

    // One guide per line: every match on it widens it to its box.
    let mut guided: Vec<&Match> = matches
        .iter()
        .filter(|m| {
            matches!(
                m.line.kind,
                Kind::ObjectEdge | Kind::ObjectCentre | Kind::Grid | Kind::MatEdge
            )
        })
        .collect();
    guided.sort_by(|a, b| {
        (a.axis as u8)
            .cmp(&(b.axis as u8))
            .then(a.line.at.total_cmp(&b.line.at))
    });
    let mut lines: Vec<&[&Match]> = Vec::new();
    for ax in [Axis::X, Axis::Y] {
        let lo = guided.partition_point(|m| (m.axis as u8) < ax as u8);
        let hi = guided.partition_point(|m| (m.axis as u8) <= ax as u8);
        lines.extend(runs(&guided[lo..hi], |m| m.line.at));
    }
    for same in lines {
        let (axis, at) = (same[0].axis, same[0].line.at);
        let mut span = across(axis, moving);
        let mut grid_line = None;
        let mut points: Vec<Mark> = Vec::new();
        for o in same {
            points.extend(marks(axis, at, moving, o.moving == Feature::Centre, view));
            match (&o.line.kind, &o.line.source) {
                (Kind::Grid, _) => {
                    if let Some(m) = &snap.mat {
                        let g = point(axis, m.grid.width_mm, m.grid.height_mm);
                        let line = (
                            0.0,
                            match axis {
                                Axis::X => g.y,
                                Axis::Y => g.x,
                            },
                        );
                        span = join(span, line);
                        grid_line = Some(line);
                    }
                }
                (Kind::MatEdge, _) => {
                    if let Some(a) = snap.placement_area() {
                        span = join(span, across(axis, a));
                    }
                }
                (k, Source::Object(id)) => {
                    if let Some(b) = target(*id) {
                        span = join(span, across(axis, b));
                        points.extend(marks(axis, at, b, *k == Kind::ObjectCentre, view));
                    }
                }
                _ => {}
            }
        }
        let (along, across) = dirs(axis);
        // The matched grid line, brighter, under its guide.
        if let Some((g0, g1)) = grid_line {
            painter.line_segment(
                [
                    view.mm_to_screen(point(axis, at, g0)),
                    view.mm_to_screen(point(axis, at, g1)),
                ],
                Stroke::new(metrics::HAIRLINE, contrast.gamma_multiply(0.8)),
            );
        }
        painter.line_segment(
            [
                view.mm_to_screen(point(axis, at, span.0)) - along * GUIDE_OVERHANG,
                view.mm_to_screen(point(axis, at, span.1)) + along * GUIDE_OVERHANG,
            ],
            stroke,
        );
        let mut placed: HashSet<(i64, i64, bool)> = HashSet::new();
        for p in points.iter().filter(|p| placed.insert(mark_key(p))) {
            if p.centre {
                let a = CROSS_ARM;
                painter.line_segment([p.at - Vec2::splat(a), p.at + Vec2::splat(a)], stroke);
                painter.line_segment([p.at + Vec2::new(-a, a), p.at + Vec2::new(a, -a)], stroke);
            } else {
                painter.line_segment(
                    [p.at - across * TICK / 2.0, p.at + across * TICK / 2.0],
                    stroke,
                );
            }
        }
    }

    // Each equal gap once, with its width centred on it: above a gap
    // across, beside a gap down.
    let mut gaps: Vec<Gap> = matches
        .iter()
        .filter_map(|m| match &m.line.source {
            Source::Gaps(gs) => Some(gs.iter().copied()),
            _ => None,
        })
        .flatten()
        .collect();
    gaps.sort_by(|a, b| {
        (a.axis as u8)
            .cmp(&(b.axis as u8))
            .then(a.from.total_cmp(&b.from))
            .then(a.to.total_cmp(&b.to))
    });
    gaps.dedup_by(|b, a| {
        a.axis == b.axis && (a.from - b.from).abs() <= SAME_MM && (a.to - b.to).abs() <= SAME_MM
    });
    // The rows the gaps lie in, found once a frame by the rule the snap
    // itself uses; the dragged box is in them too, for the labels.
    let rows: Vec<(Axis, Vec<kurbo::Rect>)> = [Axis::X, Axis::Y]
        .into_iter()
        .filter(|ax| gaps.iter().any(|g| g.axis == *ax))
        .map(|ax| (ax, cache.map_or_else(Vec::new, |c| c.index.row(ax, moving))))
        .collect();
    let row_of = |ax: Axis| {
        rows.iter()
            .find(|(a, _)| *a == ax)
            .map_or(&[][..], |(_, r)| r.as_slice())
    };
    for g in &gaps {
        let row = row_of(g.axis);
        let Some((c0, c1)) = gap_across(g, moving, row) else {
            continue;
        };
        let mid = (c0 + c1) / 2.0;
        let (a, b) = (
            view.mm_to_screen(point(g.axis, g.from, mid)),
            view.mm_to_screen(point(g.axis, g.to, mid)),
        );
        // A gap on x is marked by a line across it, so its ticks run down.
        let (tick, _) = dirs(g.axis);
        ticked(painter, a, b, tick, stroke);
        let galley = painter.layout_no_wrap(gap_label(g.to - g.from), metrics::small(), pick);
        let pad = metrics::SPACE_2;
        let size = galley.size() + Vec2::splat(2.0 * pad);
        let centre = a + (b - a) / 2.0;
        let boxes = || {
            row.iter()
                .chain(std::iter::once(&moving))
                .map(|b| view.rect_to_screen(*b))
        };
        // Centred on the gap, just off its marker. When the gap is too
        // narrow for it, past every box of the row it would cover.
        let (anchor, align) = match g.axis {
            Axis::X if size.x <= (b.x - a.x).abs() => (
                centre - Vec2::Y * metrics::SPACE_2,
                egui::Align2::CENTER_BOTTOM,
            ),
            Axis::X => {
                let (l, r) = (centre.x - size.x / 2.0, centre.x + size.x / 2.0);
                let top = boxes()
                    .filter(|s| s.left() < r && s.right() > l)
                    .map(|s| s.top())
                    .fold(centre.y, f32::min);
                (
                    Pos2::new(centre.x, top - metrics::SPACE_2),
                    egui::Align2::CENTER_BOTTOM,
                )
            }
            Axis::Y if size.y <= (b.y - a.y).abs() => (
                centre + Vec2::X * metrics::SPACE_4,
                egui::Align2::LEFT_CENTER,
            ),
            Axis::Y => {
                let (t, u) = (centre.y - size.y / 2.0, centre.y + size.y / 2.0);
                let right = boxes()
                    .filter(|s| s.top() < u && s.bottom() > t)
                    .map(|s| s.right())
                    .fold(centre.x, f32::max);
                (
                    Pos2::new(right + metrics::SPACE_4, centre.y),
                    egui::Align2::LEFT_CENTER,
                )
            }
        };
        // On a patch of the mat, so grid and guide lines do not run
        // through the text.
        let r = align.anchor_size(anchor, size);
        painter.rect_filled(r, metrics::SPACE_2, canvas::rgb(mat_rgb));
        painter.galley(r.min + Vec2::splat(pad), galley, pick);
    }

    // A size marker on the resized box and on each box of the size it
    // took: below it for a width, right of it for a height.
    let mut sized: HashSet<(u8, [u64; 4])> = HashSet::new();
    for m in matches {
        let Source::Size { ids, .. } = &m.line.source else {
            continue;
        };
        for b in std::iter::once(Some(moving)).chain(ids.iter().map(|id| target(*id))) {
            let Some(b) = b else { continue };
            let key = (
                m.axis as u8,
                [
                    b.x0.to_bits(),
                    b.y0.to_bits(),
                    b.x1.to_bits(),
                    b.y1.to_bits(),
                ],
            );
            if !sized.insert(key) {
                continue;
            }
            let r = view.rect_to_screen(b);
            let (a, z, across) = match m.axis {
                Axis::X => {
                    let y = r.bottom() + SIZE_OFFSET;
                    (Pos2::new(r.left(), y), Pos2::new(r.right(), y), Vec2::Y)
                }
                Axis::Y => {
                    let x = r.right() + SIZE_OFFSET;
                    (Pos2::new(x, r.top()), Pos2::new(x, r.bottom()), Vec2::X)
                }
            };
            ticked(painter, a, z, across, stroke);
        }
    }
}

/// A gap in mm as its marker shows it: one decimal, none for a whole
/// number ("12.5 mm", "10 mm").
pub fn gap_label(mm: f64) -> String {
    let s = format!("{mm:.1}");
    let s = s.strip_suffix(".0").unwrap_or(&s);
    format!("{s} mm")
}
