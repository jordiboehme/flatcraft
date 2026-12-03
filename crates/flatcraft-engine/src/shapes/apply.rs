//! Applying shape edits to the base geometry: every ring is placed by the
//! edits of the rings that hold it (outermost first), then its own edit,
//! and hidden with any of them.

use flatcraft_core::geometry::CutPath;
use std::borrow::Cow;

use flatcraft_core::shapes::{Ring, ShapeEdit, ShapeIndex, ShapeRef, is_identity};
use flatcraft_path::containment::point_in_ring;
use kurbo::{Affine, BezPath, Point, Rect};

use super::index::subpaths;

/// The edit of `ring`: the one whose key equals the ring's key exactly.
pub fn edit_of<'a>(
    index: &ShapeIndex,
    edits: &'a [ShapeEdit],
    ring: usize,
) -> Option<&'a ShapeEdit> {
    let key = &index.rings[ring].key;
    edits.iter().find(|e| e.ring == *key)
}

/// Where `ring` is placed: the edits of its holders, outermost first, times
/// its own edit. A hole moves with its shape, an island with its hole and
/// that hole's shape. Identity where none of them is edited.
pub fn placed_affine(index: &ShapeIndex, edits: &[ShapeEdit], ring: usize) -> Affine {
    index
        .holders(ring)
        .into_iter()
        .chain([ring])
        .filter_map(|r| edit_of(index, edits, r))
        .fold(Affine::IDENTITY, |placed, e| placed * e.affine())
}

/// True if `ring` or one of the rings that hold it is hidden: a hidden
/// shape hides its holes and islands, a hidden hole is filled and hides the
/// islands in it.
pub fn is_hidden(index: &ShapeIndex, edits: &[ShapeEdit], ring: usize) -> bool {
    index
        .holders(ring)
        .into_iter()
        .chain([ring])
        .any(|r| edit_of(index, edits, r).is_some_and(|e| e.hidden))
}

/// The base geometry with its edits applied.
#[derive(Debug, Clone, Default)]
pub struct Applied {
    /// The shown rings, placed, per base path; a path with no shown ring
    /// is left out.
    pub paths: Vec<CutPath>,
    /// `ring_map[p][s]` is the base ring of subpath `s` of `paths[p]`.
    pub ring_map: Vec<Vec<usize>>,
    /// One path per hidden ring, placed, in base order.
    pub hidden: Vec<CutPath>,
    /// The shapes and holes whose edits make lines cross, or a hole leave
    /// its shape or come into another one, where the base did not
    /// ([`crossing`]).
    pub crossing: Vec<ShapeRef>,
}

/// Applies `edits` to `base`, whose rings `index` holds. Each written path
/// is its base path's shown subpaths with their real curves placed; colour,
/// label and paint are kept. A path whose rings are all shown and in place
/// is written as it was.
pub fn apply(base: &[CutPath], index: &ShapeIndex, edits: &[ShapeEdit]) -> Applied {
    let mut ring_at: Vec<Vec<Option<usize>>> = vec![Vec::new(); base.len()];
    for (i, r) in index.rings.iter().enumerate() {
        let subs = &mut ring_at[r.path];
        if subs.len() <= r.sub {
            subs.resize(r.sub + 1, None);
        }
        subs[r.sub] = Some(i);
    }

    let mut out = Applied::default();
    for (p, cut) in base.iter().enumerate() {
        // Per subpath: its ring, where it is placed and whether it is hidden.
        let placed: Vec<Option<(usize, Affine, bool)>> = ring_at[p]
            .iter()
            .map(|r| {
                r.map(|r| {
                    let affine = placed_affine(index, edits, r);
                    (r, affine, is_hidden(index, edits, r))
                })
            })
            .collect();
        if placed
            .iter()
            .flatten()
            .all(|(_, a, h)| !h && *a == Affine::IDENTITY)
        {
            out.paths.push(cut.clone());
            out.ring_map
                .push(placed.iter().flatten().map(|(r, ..)| *r).collect());
            continue;
        }

        let with_path = |path| CutPath {
            path,
            color: cut.color,
            label: cut.label.clone(),
            paint: cut.paint,
        };
        let mut path = BezPath::new();
        let mut map = Vec::new();
        for ((part, _), at) in subpaths(&cut.path).into_iter().zip(&placed) {
            let Some((r, affine, hidden)) = *at else {
                continue;
            };
            let part = affine * part;
            if hidden {
                out.hidden.push(with_path(part));
            } else {
                path.extend(part);
                map.push(r);
            }
        }
        if !map.is_empty() {
            out.paths.push(with_path(path));
            out.ring_map.push(map);
        }
    }
    out.crossing = crossing(index, edits);
    out
}

/// One shown ring as [`crossing`] reads it: where it is placed, its
/// points and box there. An unmoved ring borrows its base points.
struct Placed<'a> {
    ring: usize,
    affine: Affine,
    moved: bool,
    points: Cow<'a, [Point]>,
    bounds: Rect,
}

/// The shapes and holes whose edits change how the shown rings of the
/// object meet, from the flattened rings, in local mm:
///
/// - two rings whose lines cross now where the base's did not;
/// - a closed ring whose depth changed from odd to even or back: its first
///   point lies in an odd number of the closed rings it entered or left,
///   like a hole moved out of its shape, or a shape moved into the solid
///   of another. An island moved from one hole into another hole keeps its
///   depth and is not named;
/// - a hole that entered or left a shape's outer ring, like a hole moved
///   into an island: its depth may keep its parity, but it is a hole of
///   another shape now.
///
/// Only pairs with a moved ring and placed differently are tested (the
/// same placement keeps the base's answer), boxes first, so a nudge costs
/// the moved rings times all rings. Of each such pair, the rings whose own
/// edits place them apart are named: the edits the two do not share. A
/// point on a line counts as no change. Sorted, each once.
pub fn crossing(index: &ShapeIndex, edits: &[ShapeEdit]) -> Vec<ShapeRef> {
    if edits.is_empty() {
        return Vec::new();
    }
    let shown: Vec<Placed> = (0..index.rings.len())
        .filter(|&r| !is_hidden(index, edits, r) && !index.rings[r].flat.is_empty())
        .map(|r| {
            let base = &index.rings[r];
            let affine = placed_affine(index, edits, r);
            if affine == Affine::IDENTITY {
                return Placed {
                    ring: r,
                    affine,
                    moved: false,
                    points: Cow::Borrowed(&base.flat),
                    bounds: base.bounds,
                };
            }
            let points: Vec<Point> = base.flat.iter().map(|p| affine * *p).collect();
            let bounds = bounds_of(&points);
            Placed {
                ring: r,
                affine,
                moved: true,
                points: Cow::Owned(points),
                bounds,
            }
        })
        .collect();

    let mut named = Vec::new();
    // Per shown ring: the closed rings whose holding of its first point
    // changed. Each one changes its depth by one.
    let mut entered: Vec<Vec<usize>> = vec![Vec::new(); shown.len()];
    let moved: Vec<usize> = (0..shown.len()).filter(|&i| shown[i].moved).collect();
    for &i in &moved {
        let a = &shown[i];
        // Each pair once: a moved ring with every unmoved one, and with
        // the moved ones after it.
        for (j, b) in shown
            .iter()
            .enumerate()
            .filter(|(_, b)| !b.moved || b.ring > a.ring)
            .filter(|(_, b)| b.affine != a.affine)
        {
            let (ra, rb) = (&index.rings[a.ring], &index.rings[b.ring]);
            if a.bounds.overlaps(b.bounds)
                && lines_cross(&a.points, ra.closed, &b.points, rb.closed)
                && !lines_cross(&ra.flat, ra.closed, &rb.flat, rb.closed)
            {
                named.extend(apart(index, edits, a.ring, b.ring));
            }
            if depth_changed(a, ra, b, rb) {
                entered[i].push(j);
            }
            if depth_changed(b, rb, a, ra) {
                entered[j].push(i);
            }
        }
    }
    for (i, outers) in entered.iter().enumerate() {
        let hole = index.rings[shown[i].ring].hole;
        let owner_changed = hole && outers.iter().any(|&j| !index.rings[shown[j].ring].hole);
        if outers.len() % 2 == 1 || owner_changed {
            for &j in outers {
                named.extend(apart(index, edits, shown[i].ring, shown[j].ring));
            }
        }
    }
    named.sort();
    named.dedup();
    named
}

/// True if the first point of the closed ring `inner` lies in the closed
/// ring `outer` now and not in the base, or the other way round. `None`
/// from the point test (on a line) counts as no change; a point outside
/// the box is outside.
fn depth_changed(inner: &Placed, ri: &Ring, outer: &Placed, ro: &Ring) -> bool {
    if !ri.closed || !ro.closed || ro.flat.len() < 3 {
        return false;
    }
    let inside = |p: Point, ring: &[Point], b: Rect| {
        if b.inflate(1.0, 1.0).contains(p) {
            point_in_ring(p, ring)
        } else {
            Some(false)
        }
    };
    match (
        inside(inner.points[0], &outer.points, outer.bounds),
        inside(ri.flat[0], &ro.flat, ro.bounds),
    ) {
        (Some(now), Some(was)) => now != was,
        _ => false,
    }
}

/// How many shapes and holes are hidden themselves: a hidden ring that no
/// hidden ring holds. A hole hidden with its shape counts with the shape.
pub fn hidden_count(index: &ShapeIndex, edits: &[ShapeEdit]) -> usize {
    (0..index.rings.len())
        .filter(|&r| edit_of(index, edits, r).is_some_and(|e| e.hidden))
        .filter(|&r| {
            index.rings[r]
                .parent
                .is_none_or(|p| !is_hidden(index, edits, p))
        })
        .count()
}

/// The rings with an edit that places `a` and `b` apart: those holding (or
/// being) one of the two but not the other, whose edit moves, scales or
/// turns. An edit both share moves them together.
fn apart(index: &ShapeIndex, edits: &[ShapeEdit], a: usize, b: usize) -> Vec<ShapeRef> {
    let chain = |r: usize| {
        let mut c = index.holders(r);
        c.push(r);
        c
    };
    let (ca, cb) = (chain(a), chain(b));
    ca.iter()
        .filter(|r| !cb.contains(r))
        .chain(cb.iter().filter(|r| !ca.contains(r)))
        .filter(|&&r| edit_of(index, edits, r).is_some_and(|e| !is_identity(&e.affine)))
        .map(|&r| index.ref_of(r))
        .collect()
}

/// The box of `points`, which must not be empty.
pub(crate) fn bounds_of(points: &[Point]) -> Rect {
    points
        .iter()
        .fold(Rect::from_points(points[0], points[0]), |b, p| {
            b.union_pt(*p)
        })
}

/// The segments of a flattened ring, with the closing one when closed.
fn segments(points: &[Point], closed: bool) -> impl Iterator<Item = (Point, Point)> + '_ {
    let closing = (closed && points.len() > 2).then(|| (points[points.len() - 1], points[0]));
    points.windows(2).map(|w| (w[0], w[1])).chain(closing)
}

/// True if a line of `a` crosses a line of `b`: each meets the other's
/// line on both of its sides. Lines that only touch or run along each
/// other do not cross. Only segments within the other's box are tested.
pub(crate) fn lines_cross(a: &[Point], a_closed: bool, b: &[Point], b_closed: bool) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let (box_a, box_b) = (bounds_of(a), bounds_of(b));
    let near = |s: &(Point, Point), other: Rect| Rect::from_points(s.0, s.1).overlaps(other);
    let sa: Vec<_> = segments(a, a_closed).filter(|s| near(s, box_b)).collect();
    if sa.is_empty() {
        return false;
    }
    let sb: Vec<_> = segments(b, b_closed).filter(|s| near(s, box_a)).collect();
    sa.iter().any(|&(p, q)| {
        let sp = Rect::from_points(p, q);
        sb.iter()
            .any(|&(r, t)| sp.overlaps(Rect::from_points(r, t)) && segments_cross(p, q, r, t))
    })
}

/// True if the segments `p`-`q` and `r`-`t` cross at one point inside
/// both.
fn segments_cross(p: Point, q: Point, r: Point, t: Point) -> bool {
    let side = |a: Point, b: Point, c: Point| (b - a).cross(c - a);
    let (d1, d2) = (side(r, t, p), side(r, t, q));
    let (d3, d4) = (side(p, q, r), side(p, q, t));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

/// `edits` without the shown ones that change nothing.
pub fn identity_free(mut edits: Vec<ShapeEdit>) -> Vec<ShapeEdit> {
    edits.retain(|e| e.hidden || !is_identity(&e.affine));
    edits
}
