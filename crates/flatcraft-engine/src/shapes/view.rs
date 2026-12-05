//! The shapes of one object as they lie on the mat: every ring of its base
//! geometry placed with its edits, hidden ones too. `object.shapes` and the
//! window pick, box and turn shapes with the same view, so a click and an
//! agent's `at_mm` pick the same shape or hole.

use std::sync::Arc;

use flatcraft_core::document::{Object, ObjectId, Source};
use flatcraft_core::geometry::CutPath;
use flatcraft_core::shapes::{ShapeIndex, ShapeRef};
use flatcraft_path::containment::{point_in_ring, signed_area};
use kurbo::{Affine, ParamCurveNearest, Point, Rect};

use super::apply::RingEdits;
use super::index::index_of;

/// How far from a line, in mat mm, a pick still hits it.
pub const PICK_REACH_MM: f64 = 0.5;

/// How much nearer one line may be than another, in mm, and still count
/// as equally near to a pick (lines that lie on each other).
pub const SAME_DISTANCE_MM: f64 = 1e-9;

/// How far apart two turns may be, in degrees, and still be one.
pub(crate) const SAME_TURN_DEG: f64 = 1e-6;

/// One ring of the base geometry as it lies on the mat.
#[derive(Debug, Clone)]
pub struct ViewRing {
    /// Its index in [`ShapesView::index`].
    pub ring: usize,
    /// How agents name it: its shape, or its shape and hole.
    pub at: ShapeRef,
    /// Its flattened points in mat mm, placed with the edits.
    pub points: Vec<Point>,
    pub closed: bool,
    pub hole: bool,
    /// Hidden by its own edit or by a ring that holds it.
    pub hidden: bool,
}

/// The rings of one object on the mat, in base order.
#[derive(Debug, Clone)]
pub struct ShapesView {
    pub id: ObjectId,
    /// The object's name, for texts that name it.
    pub name: String,
    pub index: Arc<ShapeIndex>,
    pub rings: Vec<ViewRing>,
    /// Where the object's local mm lie on the mat.
    placement: Affine,
    /// Per ring, where its edits put it in local mm.
    placed: Vec<Affine>,
}

/// The view of `o`'s shapes; `None` for a test pattern, a linked outline,
/// a bridge, a picture not traced yet, or an object without rings.
pub fn view_of(o: &Object) -> Option<ShapesView> {
    if o.test_pattern.is_some()
        || o.offset.is_some()
        || o.bridge.is_some()
        || (matches!(o.source, Source::Raster { .. }) && o.geometry.is_empty())
    {
        return None;
    }
    let shapes = o.shapes.as_ref();
    let index = index_now(o);
    if index.rings.is_empty() {
        return None;
    }
    let edits = shapes.map_or(&[][..], |s| &s.edits[..]);
    let placement = o.transform.affine(o.local_bounds);
    let looked = RingEdits::new(&index, edits);
    let placed: Vec<Affine> = (0..index.rings.len()).map(|r| looked.placed(r)).collect();
    let rings = index
        .rings
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let m = placement * placed[i];
            ViewRing {
                ring: i,
                at: index.ref_of(i),
                points: r.flat.iter().map(|p| m * *p).collect(),
                closed: r.closed,
                hole: r.hole,
                hidden: looked.hidden(i),
            }
        })
        .collect();
    Some(ShapesView {
        id: o.id,
        name: o.name.clone(),
        index,
        rings,
        placement,
        placed,
    })
}

/// The rings and shapes of `o`'s base: the last build's while the
/// geometry is what that build wrote, else the geometry's own.
pub fn index_now(o: &Object) -> Arc<ShapeIndex> {
    match o.shapes.as_ref().and_then(|s| s.basis.0.as_ref()) {
        Some(b) if Arc::ptr_eq(&b.written, &o.geometry) => b.index.clone(),
        _ => index_of(&o.geometry),
    }
}

/// The base geometry of `o`: the last build's while the geometry is what
/// that build wrote, else the geometry itself ([`index_now`] reads its
/// rings).
pub fn base_now(o: &Object) -> Arc<Vec<CutPath>> {
    match o.shapes.as_ref().and_then(|s| s.basis.0.as_ref()) {
        Some(b) if Arc::ptr_eq(&b.written, &o.geometry) => b.base.clone(),
        _ => o.geometry.clone(),
    }
}

impl ShapesView {
    /// Where the object's local mm lie on the mat.
    pub fn placement(&self) -> Affine {
        self.placement
    }

    /// The same rings with the object placed by `placement` instead: only
    /// the points are placed again, the rings and edits are not read.
    pub fn placed_at(&self, placement: Affine) -> ShapesView {
        let rings = self
            .rings
            .iter()
            .map(|r| {
                let m = placement * self.placed[r.ring];
                ViewRing {
                    ring: r.ring,
                    at: r.at,
                    points: self.index.rings[r.ring]
                        .flat
                        .iter()
                        .map(|p| m * *p)
                        .collect(),
                    closed: r.closed,
                    hole: r.hole,
                    hidden: r.hidden,
                }
            })
            .collect();
        ShapesView {
            id: self.id,
            name: self.name.clone(),
            index: self.index.clone(),
            rings,
            placement,
            placed: self.placed.clone(),
        }
    }

    /// What a click at `p` (mat mm) picks: the ring whose line is nearest
    /// within `reach_mm`, else the deepest closed ring holding `p`. An
    /// outer ring, an island or a line gives its shape; a hole gives the
    /// hole alone. Hidden rings are picked too: inside an object they are
    /// shown faint, so they can be picked and shown again. Of lines equally
    /// near (within [`SAME_DISTANCE_MM`]), a shown one wins over a hidden
    /// one, then the first in base order.
    pub fn pick_at(&self, p: Point, reach_mm: f64) -> Option<ShapeRef> {
        let near: Vec<(f64, &ViewRing)> = self
            .rings
            .iter()
            .filter_map(|r| line_distance(p, &r.points, r.closed).map(|d| (d, r)))
            .filter(|(d, _)| *d <= reach_mm)
            .collect();
        if let Some(least) = near.iter().map(|(d, _)| *d).reduce(f64::min) {
            let ties = || {
                near.iter()
                    .filter(move |(d, _)| *d <= least + SAME_DISTANCE_MM)
                    .map(|(_, r)| *r)
            };
            let r = ties()
                .find(|r| !r.hidden)
                .or_else(|| ties().next())
                .expect("the nearest line is a tie of itself");
            return Some(r.at);
        }
        // The deepest: the most rings holding it, then the smallest.
        self.rings
            .iter()
            .filter(|r| r.closed && r.points.len() > 2)
            .filter(|r| point_in_ring(p, &r.points) == Some(true))
            .max_by(|a, b| {
                let depth = |r: &ViewRing| self.index.holders(r.ring).len();
                let area = |r: &ViewRing| signed_area(&r.points).abs();
                depth(a)
                    .cmp(&depth(b))
                    .then_with(|| area(b).total_cmp(&area(a)))
            })
            .map(|r| r.at)
    }

    /// The placed box of the rings `refs` name, `None` when they name none.
    /// A shape counts its outer ring.
    pub fn box_of(&self, refs: &[ShapeRef]) -> Option<Rect> {
        refs.iter()
            .filter_map(|r| self.index.ring_of(*r))
            .flat_map(|r| &self.rings[r].points)
            .fold(None, |b: Option<Rect>, p| {
                Some(b.map_or(Rect::from_points(*p, *p), |b| b.union_pt(*p)))
            })
    }

    /// The base rings a change of `refs` moves, in base order: each picked
    /// ring and every ring it holds, so a shape brings its holes and
    /// islands and a hole its islands.
    pub fn moving(&self, refs: &[ShapeRef]) -> Vec<usize> {
        let mut out: Vec<usize> = refs
            .iter()
            .filter_map(|r| self.index.ring_of(*r))
            .flat_map(|r| std::iter::once(r).chain(self.index.descendants(r)))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Where the ring `r` names lies on the mat: from its base in local mm
    /// through its edits and the object's placement. `None` when `r` names
    /// no ring.
    pub fn on_mat(&self, r: ShapeRef) -> Option<Affine> {
        self.index.ring_of(r).map(|ring| self.ring_on_mat(ring))
    }

    /// Where base ring `ring` lies on the mat (see [`ShapesView::on_mat`]).
    pub fn ring_on_mat(&self, ring: usize) -> Affine {
        self.placement * self.placed[ring]
    }

    /// The turn on the mat since the trace or import that the rings `refs`
    /// name have in common, in degrees `0..360`; `None` when they name none
    /// or are turned differently.
    pub fn angle_of(&self, refs: &[ShapeRef]) -> Option<f64> {
        let inverse = self.placement.inverse();
        let mut turns = refs
            .iter()
            .filter_map(|r| self.on_mat(*r))
            .map(|m| turn_deg(m * inverse));
        let first = turns.next()?;
        turns
            .all(|t| {
                let d = (t - first).rem_euclid(360.0);
                d.min(360.0 - d) <= SAME_TURN_DEG
            })
            .then_some(first)
    }
}

/// Whether width and height of the rings `refs` name may change apart:
/// every ring a change of them moves ([`ShapesView::moving`]: their holes
/// and islands too) lies straight on the mat, turned by a multiple of 90
/// degrees and not sheared. `shape.scale` refuses width and height apart
/// otherwise, and the window keeps the proportions by the same rule. True
/// when `refs` name nothing.
pub fn free_aspect(view: &ShapesView, refs: &[ShapeRef]) -> bool {
    view.moving(refs)
        .into_iter()
        .all(|ring| straight(view.ring_on_mat(ring)))
}

/// True if the linear part of `m` keeps the axes: no turn but a multiple
/// of 90 degrees, and no shear.
fn straight(m: Affine) -> bool {
    let [a, b, c, d, _, _] = m.as_coeffs();
    let zero = |v: f64| v.abs() <= 1e-9;
    (zero(b) && zero(c)) || (zero(a) && zero(d))
}

/// The turn of the linear part of `m` in degrees `0..360`: the rotation of
/// its polar factor, `atan2(b - c, a + d)`.
pub fn turn_deg(m: Affine) -> f64 {
    let [a, b, c, d, _, _] = m.as_coeffs();
    let deg = (b - c).atan2(a + d).to_degrees().rem_euclid(360.0);
    // A hair below zero rounds up to 360.
    if deg >= 360.0 { 0.0 } else { deg }
}

/// The distance from `p` to the line of `points` (closing back to the
/// first point when `closed`); `None` without a point.
fn line_distance(p: Point, points: &[Point], closed: bool) -> Option<f64> {
    let first = *points.first()?;
    let closing = closed.then_some((*points.last()?, first));
    let segments = points.windows(2).map(|w| (w[0], w[1])).chain(closing);
    let d = segments
        .map(|(a, b)| kurbo::Line::new(a, b).nearest(p, 0.0).distance_sq)
        .fold(p.distance_squared(first), f64::min);
    Some(d.sqrt())
}
