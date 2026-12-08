//! The last layer of the cut geometry: bridges. Each used span of a shown,
//! cut bridge (see [`crate::bridge::span`]) is applied to the objects
//! under it, in document order of the bridges:
//!
//! - **Stencil:** taken out of every Stencil object whose shapes it
//!   overlaps, so the O's ring becomes a C.
//! - **Pieces:** united with the Pieces objects it touches. A span
//!   between objects welds them as Merged outline does: the backmost holds
//!   the rings, the others are `merged_into` it.
//! - **Sheet to a piece:** the piece is taken into the sheet. The Stencil
//!   objects around it lose the span and the piece, so their rings run
//!   round both; the piece is `merged_into` the backmost of them.
//!
//! Spans are always found against the waste of the cut before any bridge
//! (`CutGeometry::waste_now`), filled before a piece changes. Only the
//! groups of rings a span touches are cut again; every other piece passes
//! through as it was. Open cuts inside a used span are left out, so the
//! span is never cut through.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use flatcraft_core::document::{KeepMode, ObjectId};
use i_overlay::core::overlay_rule::OverlayRule;
use kurbo::Shape as _;
use kurbo::{Point, Rect};

use super::{Contour, CutGeometry, CutPiece, PieceFacts, ring};
use crate::bridge::span::{
    self, BridgeSpans, Layer, Owner, Shape, Span, Status, TOUCH_MM, Waste, contours_box, flat,
};
use crate::bridge::{is_bridge, placed_points_of};
use crate::job::JobObject;

/// A ring borders a shape when the middles of its edges lie this close
/// to the shape's edges, mm.
const ON_EDGE_MM: f64 = 1e-4;

/// Applies the bridges of `objects` to the cut in `out` (its pieces after
/// the cross-object modes), and writes the layer. Returns false, with
/// `out` half done, if `stop` said so first; it asks once per bridge.
pub(super) fn apply(
    objects: &[JobObject],
    out: &mut CutGeometry,
    tol: f64,
    _min_width: f64,
    stop: &dyn Fn() -> bool,
) -> bool {
    let waste = out.waste_now(objects);
    let rank: BTreeMap<ObjectId, usize> =
        objects.iter().enumerate().map(|(k, o)| (o.id, k)).collect();
    let mut state = State {
        waste: &waste,
        out,
        rank: &rank,
        works: BTreeMap::new(),
        merged: BTreeMap::new(),
        zones: Vec::new(),
    };
    let mut layer = Layer::default();
    for o in objects.iter().filter(|o| is_bridge(o)) {
        if stop() {
            return false;
        }
        let width = o.bridge.as_ref().map_or(0.0, |b| b.key.width_mm);
        let points = placed_points_of(o);
        let band = span::band(&points, width);
        let spans = if o.cut_enabled {
            span::spans(&points, &band, width, &waste)
        } else {
            Vec::new()
        };
        for s in spans.iter().filter(|s| s.used) {
            state.apply(s, &band);
        }
        let status = Status::of(&spans);
        layer.per_bridge.insert(
            o.id,
            BridgeSpans {
                band,
                spans,
                status,
            },
        );
    }
    let State {
        works,
        merged,
        zones,
        out,
        ..
    } = state;
    write(out, works, &merged);
    clip_open(objects, out, &zones, &waste, tol);
    out.bridges = Some(Arc::new(layer));
    true
}

/// The shapes of one object while bridges change them: the groups of
/// shapes no span touched yet, with the pieces that cut them, and the
/// shapes of the groups that changed.
struct Work {
    clusters: Vec<Cluster>,
    changed: Vec<Shape>,
    /// The pieces the changed groups had, in order.
    replaced: BTreeSet<usize>,
    /// Open pieces of objects welded into this one.
    lines: Vec<CutPiece>,
    /// True once a span changed it.
    touched: bool,
    /// True once it was welded into another object or taken into the
    /// sheet: it keeps no piece.
    emptied: bool,
}

/// Shapes of an object that share a ring (one ring can border two shapes
/// under even-odd), with the pieces along their edges.
struct Cluster {
    shapes: Vec<Shape>,
    pieces: Vec<usize>,
    box_: Option<Rect>,
    live: bool,
}

impl Work {
    /// The groups of `odd` and the closed pieces of `pieces` on their
    /// edges.
    fn new(odd: &[Shape], pieces: &[CutPiece], tol: f64) -> Self {
        let n = odd.len();
        let mut root: Vec<usize> = (0..n).collect();
        fn find(root: &mut [usize], mut a: usize) -> usize {
            while root[a] != a {
                root[a] = root[root[a]];
                a = root[a];
            }
            a
        }
        let boxes: Vec<Option<Rect>> = odd.iter().map(|s| contours_box(s)).collect();
        let mut edges = flatcraft_path::grid::SegmentGrid::default();
        for (i, s) in odd.iter().enumerate() {
            for c in s {
                for k in 0..c.len() {
                    let (a, b) = (c[k], c[(k + 1) % c.len()]);
                    edges.insert(Point::new(a[0], a[1]), Point::new(b[0], b[1]), i);
                }
            }
        }
        // A ring borders every shape one of its edges runs along: the
        // middle of each of its edges tells which.
        let mut owner_of: Vec<Option<usize>> = vec![None; pieces.len()];
        for (k, p) in pieces.iter().enumerate() {
            let lines = flatcraft_path::shape_lines(&p.path, tol, crate::job::JOIN_TOLERANCE_MM);
            if lines.is_empty() || !lines.iter().all(|l| l.closed) {
                continue;
            }
            let mut on: Vec<usize> = lines
                .iter()
                .flat_map(|l| l.points.windows(2))
                .flat_map(|w| edges.tags_within(w[0].midpoint(w[1]), ON_EDGE_MM))
                .collect();
            on.sort_unstable();
            on.dedup();
            for w in on.windows(2) {
                let (a, b) = (find(&mut root, w[0]), find(&mut root, w[1]));
                root[a.max(b)] = a.min(b);
            }
            owner_of[k] = on.first().copied();
        }
        let mut groups: BTreeMap<usize, Cluster> = BTreeMap::new();
        for (i, s) in odd.iter().enumerate() {
            let r = find(&mut root, i);
            let c = groups.entry(r).or_insert_with(|| Cluster {
                shapes: Vec::new(),
                pieces: Vec::new(),
                box_: None,
                live: true,
            });
            c.shapes.push(s.clone());
            c.box_ = match (c.box_, boxes[i]) {
                (Some(a), Some(b)) => Some(a.union(b)),
                (a, b) => a.or(b),
            };
        }
        for (k, o) in owner_of.iter().enumerate() {
            if let Some(i) = o {
                let r = find(&mut root, *i);
                if let Some(c) = groups.get_mut(&r) {
                    c.pieces.push(k);
                }
            }
        }
        Self {
            clusters: groups.into_values().collect(),
            changed: Vec::new(),
            replaced: BTreeSet::new(),
            lines: Vec::new(),
            touched: false,
            emptied: false,
        }
    }

    /// Moves the groups that `region` overlaps into the changed shapes.
    fn mark(&mut self, region: &[Contour]) {
        let Some(rb) = contours_box(region) else {
            return;
        };
        self.touched = true;
        for c in self.clusters.iter_mut().filter(|c| c.live) {
            if c.box_.is_some_and(|b| boxes_meet(b, rb)) && span::overlaps(&flat(&c.shapes), region)
            {
                c.live = false;
                self.changed.append(&mut c.shapes);
                self.replaced.extend(c.pieces.iter().copied());
            }
        }
    }

    fn subtract(&mut self, cut: &[Contour]) {
        self.mark(cut);
        self.changed = span::overlay(&flat(&self.changed), cut, OverlayRule::Difference);
    }

    fn add(&mut self, extra: &[Contour]) {
        self.mark(extra);
        self.changed = span::overlay(&flat(&self.changed), extra, OverlayRule::Union);
    }

    /// The shapes it has now that `region` overlaps: whole groups of
    /// shapes, and changed shapes.
    fn touching(&self, region: &[Contour]) -> Vec<Shape> {
        let mut out: Vec<Shape> = Vec::new();
        for c in self.clusters.iter().filter(|c| c.live) {
            if span::overlaps(&flat(&c.shapes), region) {
                out.extend(c.shapes.iter().cloned());
            }
        }
        out.extend(
            self.changed
                .iter()
                .filter(|s| span::overlaps(s, region))
                .cloned(),
        );
        out
    }

    /// Takes the shapes of [`Work::touching`] away: their pieces are
    /// replaced, and they give no ring here any more.
    fn take_touching(&mut self, region: &[Contour]) {
        self.touched = true;
        for c in self.clusters.iter_mut().filter(|c| c.live) {
            if span::overlaps(&flat(&c.shapes), region) {
                c.live = false;
                c.shapes.clear();
                self.replaced.extend(c.pieces.iter().copied());
            }
        }
        self.changed.retain(|s| !span::overlaps(s, region));
    }

    /// True if it has no shape left.
    fn is_empty(&self) -> bool {
        self.changed.is_empty() && self.clusters.iter().all(|c| !c.live)
    }

    /// Every shape it has now, all of them changed from here on.
    fn take_all(&mut self) -> Vec<Shape> {
        self.touched = true;
        for c in self.clusters.iter_mut().filter(|c| c.live) {
            c.live = false;
            self.changed.append(&mut c.shapes);
            self.replaced.extend(c.pieces.iter().copied());
        }
        std::mem::take(&mut self.changed)
    }
}

/// What [`apply`] keeps while it applies the spans.
struct State<'a> {
    waste: &'a Waste,
    out: &'a mut CutGeometry,
    rank: &'a BTreeMap<ObjectId, usize>,
    works: BTreeMap<ObjectId, Work>,
    /// Objects a bridge welded into another or took into the sheet.
    merged: BTreeMap<ObjectId, ObjectId>,
    /// The used spans grown by [`TOUCH_MM`]: no open cut runs in them.
    zones: Vec<Contour>,
}

impl State<'_> {
    fn work(&mut self, id: ObjectId) -> &mut Work {
        let (waste, out) = (self.waste, &*self.out);
        self.works.entry(id).or_insert_with(|| {
            let odd = waste.per_object.get(&id).map_or(&[][..], |w| &w.odd[..]);
            Work::new(odd, out.pieces(id), out.tolerance_mm)
        })
    }

    /// The object that holds the pieces of `id` now.
    fn root_of(&self, mut id: ObjectId) -> ObjectId {
        while let Some(r) = self.merged.get(&id).or(self.out.merged_into.get(&id)) {
            id = *r;
        }
        id
    }

    fn keep(&self, id: ObjectId) -> Option<KeepMode> {
        self.waste.per_object.get(&id).map(|w| w.keep)
    }

    /// `from` gives its pieces to `into`: it keeps none, and its open cuts
    /// (and those it took over) are cut with `into`.
    fn merge(&mut self, from: ObjectId, into: ObjectId) {
        let tol = self.out.tolerance_mm;
        let own = open_pieces(self.out.pieces(from), tol);
        let w = self.work(from);
        w.emptied = true;
        w.touched = true;
        let mut lines = std::mem::take(&mut w.lines);
        lines.extend(own);
        let w = self.work(into);
        w.touched = true;
        w.lines.extend(lines);
        for v in self.merged.values_mut() {
            if *v == from {
                *v = into;
            }
        }
        self.merged.insert(from, into);
        let b = match (self.out.bounds(into), self.out.bounds(from)) {
            (Some(a), Some(b)) => Some(a.union(b)),
            (a, b) => a.or(b),
        };
        self.out.bounds.insert(into, b);
    }

    /// Applies the used span `s` of `band`.
    fn apply(&mut self, s: &Span, band: &[Contour]) {
        let grown = span::grow(&s.area, TOUCH_MM);
        // The band itself where the span is: its sides are the band's
        // sides, and its ends reach a touch into the kept material, so the
        // booleans meet it cleanly.
        let area = flat(&span::overlay(band, &grown, OverlayRule::Intersect));
        if area.is_empty() {
            return;
        }
        self.zones.extend(grown.iter().cloned());
        let mut pieces: Vec<ObjectId> = Vec::new();
        for o in &s.owners {
            if let Owner::Piece(id) = o {
                let r = self.root_of(*id);
                if self.keep(r) == Some(KeepMode::Pieces) && !pieces.contains(&r) {
                    pieces.push(r);
                }
            }
        }
        pieces.sort_by_key(|id| self.rank.get(id).copied().unwrap_or(usize::MAX));
        if !s.owners.contains(&Owner::Sheet) {
            // Pieces: the backmost holds the weld.
            let Some((&root, others)) = pieces.split_first() else {
                return;
            };
            let mut extra = area;
            for &other in others {
                extra.extend(flat(&self.work(other).take_all()));
                self.merge(other, root);
            }
            self.work(root).add(&extra);
        } else if pieces.is_empty() {
            for &t in &s.stencils {
                self.work(t).subtract(&area);
            }
        } else {
            // The sheet and a piece: the piece goes into the sheet of the
            // stencils around it.
            let mut cut = area;
            let mut into: Vec<(ObjectId, ObjectId)> = Vec::new();
            for &p in &pieces {
                // Only the shapes the span touches go into the sheet; the
                // object's other shapes stay its own.
                let held = flat(&self.work(p).touching(&grown));
                if held.is_empty() {
                    continue;
                }
                let around: Vec<ObjectId> = s
                    .stencils
                    .iter()
                    .copied()
                    .filter(|t| {
                        self.waste
                            .per_object
                            .get(t)
                            .is_some_and(|w| span::overlaps(&flat(&w.odd), &held))
                    })
                    .collect();
                // A piece that lies in no stencil stays a piece.
                if let Some(&t) = around.first() {
                    let w = self.work(p);
                    w.take_touching(&grown);
                    cut.extend(held);
                    if w.is_empty() {
                        into.push((p, t));
                    }
                }
            }
            for &t in &s.stencils {
                self.work(t).subtract(&cut);
            }
            for (p, t) in into {
                self.merge(p, t);
            }
        }
    }
}

/// Writes the pieces of every object a span changed: the pieces of the
/// groups no span touched as they were, then the rings of the changed
/// shapes (with the source and label of the first piece they replace).
fn write(
    out: &mut CutGeometry,
    works: BTreeMap<ObjectId, Work>,
    merged: &BTreeMap<ObjectId, ObjectId>,
) {
    for (id, w) in works {
        if !w.touched {
            continue;
        }
        if w.emptied {
            out.per_object.insert(id, Arc::new(Vec::new()));
            out.facts.insert(id, PieceFacts::default());
            continue;
        }
        let old = out.pieces(id).to_vec();
        let first = w.replaced.first().and_then(|&k| old.get(k));
        let (source, label) = first.map_or((None, None), |p| (p.source, p.label.clone()));
        let mut pieces: Vec<CutPiece> = old
            .iter()
            .enumerate()
            .filter(|(k, _)| !w.replaced.contains(k))
            .map(|(_, p)| p.clone())
            .collect();
        pieces.extend(
            w.changed
                .iter()
                .flatten()
                .filter(|c| c.len() >= 3)
                .map(|c| CutPiece {
                    source,
                    label: label.clone(),
                    path: ring(c),
                    dash: false,
                }),
        );
        pieces.extend(w.lines.into_iter().map(|p| CutPiece {
            source: None,
            label: None,
            path: p.path,
            dash: false,
        }));
        out.per_object.insert(id, Arc::new(pieces));
    }
    for (from, into) in merged {
        out.merged_into.insert(*from, *into);
    }
    // A member of a weld that was welded again names the final holder,
    // so no chain forms.
    let ids: Vec<ObjectId> = out.merged_into.keys().copied().collect();
    for id in ids {
        let mut to = out.merged_into[&id];
        for _ in 0..out.merged_into.len() {
            match out.merged_into.get(&to) {
                Some(next) if *next != to => to = *next,
                _ => break,
            }
        }
        out.merged_into.insert(id, to);
    }
}

/// Leaves the parts of open cuts inside `zones` (the used spans, grown)
/// out, so no span is cut through. Closed rings are never opened, and
/// test patterns and Visible outline objects never change.
fn clip_open(
    objects: &[JobObject],
    out: &mut CutGeometry,
    zones: &[Contour],
    waste: &Waste,
    tol: f64,
) {
    let Some(zb) = contours_box(zones) else {
        return;
    };
    for o in objects {
        if is_bridge(o) || !o.cut_enabled {
            continue;
        }
        if waste.per_object.get(&o.id).is_some_and(|w| w.frozen) {
            continue;
        }
        let pieces = out.pieces(o.id);
        if !pieces
            .iter()
            .any(|p| boxes_meet(p.path.bounding_box(), zb) && !is_ring(p, tol))
        {
            continue;
        }
        let mut next = Vec::with_capacity(pieces.len());
        let mut changed = false;
        for p in pieces {
            let b = p.path.bounding_box();
            if !boxes_meet(b, zb) || is_ring(p, tol) {
                next.push(p.clone());
                continue;
            }
            let cover: Vec<Contour> = zones
                .iter()
                .filter(|c| {
                    contours_box(std::slice::from_ref(c)).is_some_and(|cb| boxes_meet(cb, b))
                })
                .cloned()
                .collect();
            let (parts, clipped) = super::cross::clip_piece(p, &cover, tol);
            changed |= clipped;
            next.extend(parts);
        }
        if changed {
            out.per_object.insert(o.id, Arc::new(next));
        }
    }
}

/// True if the piece is cut as a closed ring, as the planner reads it.
fn is_ring(p: &CutPiece, tol: f64) -> bool {
    let lines = flatcraft_path::shape_lines(&p.path, tol, crate::job::JOIN_TOLERANCE_MM);
    !lines.is_empty() && lines.iter().all(|l| l.closed)
}

fn open_pieces(pieces: &[CutPiece], tol: f64) -> Vec<CutPiece> {
    pieces
        .iter()
        .filter(|p| !is_ring(p, tol))
        .cloned()
        .collect()
}

fn boxes_meet(a: Rect, b: Rect) -> bool {
    a.x0 <= b.x1 && b.x0 <= a.x1 && a.y0 <= b.y1 && b.y0 <= a.y1
}
