//! Snapping on the canvas: what a drag lines up with, built once when the
//! drag starts, and the snap of each frame. The rules themselves live in
//! the pure core, `flatcraft_engine::snapping`.

use std::collections::BTreeSet;
use std::sync::Arc;

use flatcraft_core::document::ObjectId;
use flatcraft_engine::prefs::SnapPrefs;
use flatcraft_engine::snapping::{self, Grid, Match, Resize, Scene, TargetIndex};

use super::canvas::{self, GRID_MM, RULER};
use super::help::{self, PrepareKey};
use super::prepare::{Drag, ObjView, PrepareState, Snapshot};

/// The one rule for what snapping lines things up with. Steps (a later
/// feature) adds: and not in a hidden step.
pub fn counts_as_target(o: &ObjView) -> bool {
    o.visible
}

/// The box an object lines up by: a test pattern's page (the frame the
/// person sees and sizes), else its bounds.
fn target_box(o: &ObjView) -> Option<kurbo::Rect> {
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
}

impl SnapCache {
    fn fits(&self, snap: &Snapshot, dragged: &[u64], resize: bool) -> bool {
        self.doc_id == snap.doc_id
            && self.doc_rev == snap.doc_rev
            && self.dragged == dragged
            && self.resize == resize
    }
}

/// The targets of the drag of `dragged`: the cached ones, or new ones built
/// and stored when the document, its revision, the dragged objects or the
/// kind of drag differ. Every counted object goes in (a group's box needs
/// all its members); the core then keeps what touches the visible canvas.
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
    let boxes: Vec<(ObjectId, kurbo::Rect)> = snap
        .objects
        .iter()
        .filter(|o| counts_as_target(o))
        .filter(|o| !o.link_group.is_some_and(|g| links.contains(&g)))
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
    let ids: Vec<ObjectId> = dragged.iter().map(|id| ObjectId(*id)).collect();
    let candidates = snapping::candidates(&snap.tree, &boxes, &ids, screen);
    let cache = Arc::new(SnapCache {
        doc_id: snap.doc_id,
        doc_rev: snap.doc_rev,
        dragged: dragged.to_vec(),
        resize,
        index: TargetIndex::new(candidates, snap.area),
    });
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

/// Whether `drag` is a kind that snaps (a rotate drag never does).
pub fn snaps(drag: Option<&Drag>) -> bool {
    matches!(
        drag,
        Some(Drag::Move { .. } | Drag::Scale { .. } | Drag::PatternSize { .. })
    )
}

/// Drops the targets and the lines of the last drag: it ended or was
/// cancelled, so the next one starts from what is on screen then.
pub fn forget(st: &mut PrepareState) {
    st.snap_cache = None;
    st.snap_matches.clear();
}

/// Snaps a move drag for this frame: the dragged box (the drag's own ids,
/// as [`canvas::drag_box`] has it) moved by the pointer, snapped as one
/// box. Writes the drag's `offset` and this frame's lines; while snapping
/// is not active, no offset and no lines.
pub fn snap_move_drag(snap: &Snapshot, st: &mut PrepareState, mods: egui::Modifiers) {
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
    let moving = st
        .snapping
        .on
        .then(|| canvas::drag_box(snap, ids))
        .flatten()
        .map(|b| b + raw);
    let ids = ids.clone();
    // The targets are built on the first frame of the drag, even with the
    // key held: what is on screen when the drag starts.
    let cache = moving.map(|_| index(snap, st, &ids, false));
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
/// they scale along. Writes the drag's `snapped` and this frame's lines;
/// while snapping is not active, neither.
pub fn snap_scale_drag(snap: &Snapshot, st: &mut PrepareState, mods: egui::Modifiers) {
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
    // Built on the first frame, even with the key held (see `snap_move_drag`).
    let cache = st.snapping.on.then(|| index(snap, st, &ids, true));
    let result = cache
        .filter(|_| active(st, mods))
        .and_then(|c| snapping::snap_resize(&r, &frame_scene(snap, st, &c.index)));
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
    if let Some(Drag::PatternSize { snapped, .. }) = &mut st.drag {
        *snapped = result
            .as_ref()
            .map(|s| if across { s.fx } else { s.fy } * size);
    }
    st.snap_matches = result.map_or_else(Vec::new, |s| one_per_line(s.matches.iter()));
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
