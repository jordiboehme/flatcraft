//! Applying shape edits to the base geometry: every ring is placed by the
//! edits of the rings that hold it (outermost first), then its own edit,
//! and hidden with any of them.

use flatcraft_core::geometry::CutPath;
use flatcraft_core::shapes::{ShapeEdit, ShapeIndex, ShapeRef, is_identity};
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

/// One shown ring as [`crossing`] reads it: placed, with its box.
struct Placed {
    ring: usize,
    affine: Affine,
    points: Vec<Point>,
    bounds: Rect,
}

/// The shapes and holes whose edits change how the shown rings of the
/// object meet, from the flattened rings, in local mm:
///
/// - two rings whose lines cross now where the base's did not;
/// - a hole whose first point is no longer in its shape's outer ring, or
///   now in another outer ring (or no longer in one it was in).
///
/// Only pairs placed differently are tested (the same placement keeps the
/// base's answer), boxes first. Of each such pair, the rings whose own
/// edits place them apart are named: the edits the two do not share. A
/// point on a line counts as no change. Sorted, each once.
pub fn crossing(index: &ShapeIndex, edits: &[ShapeEdit]) -> Vec<ShapeRef> {
    if edits.is_empty() {
        return Vec::new();
    }
    let shown: Vec<Placed> = (0..index.rings.len())
        .filter(|&r| !is_hidden(index, edits, r) && !index.rings[r].flat.is_empty())
        .map(|r| {
            let affine = placed_affine(index, edits, r);
            let points: Vec<Point> = index.rings[r].flat.iter().map(|p| affine * *p).collect();
            let bounds = bounds_of(&points);
            Placed {
                ring: r,
                affine,
                points,
                bounds,
            }
        })
        .collect();

    let mut named = Vec::new();
    for (i, a) in shown.iter().enumerate() {
        for b in &shown[i + 1..] {
            if a.affine == b.affine || !a.bounds.overlaps(b.bounds) {
                continue;
            }
            let ring = |p: &Placed| &index.rings[p.ring];
            if lines_cross(&a.points, ring(a).closed, &b.points, ring(b).closed)
                && !lines_cross(&ring(a).flat, ring(a).closed, &ring(b).flat, ring(b).closed)
            {
                named.extend(apart(index, edits, a.ring, b.ring));
            }
        }
    }

    // Holes against the outer rings: does the first point lie in it now,
    // and did it in the base? `None` on a line, where the answer is open;
    // a point well outside the box is outside.
    let inside = |p: Point, ring: &[Point], b: Rect| {
        if b.inflate(1.0, 1.0).contains(p) {
            point_in_ring(p, ring)
        } else {
            Some(false)
        }
    };
    let outer = |p: &&Placed| {
        let r = &index.rings[p.ring];
        r.closed && !r.hole && r.flat.len() > 2
    };
    for h in shown.iter().filter(|p| index.rings[p.ring].hole) {
        let first = h.points[0];
        let base_first = index.rings[h.ring].flat[0];
        for o in shown.iter().filter(outer) {
            if o.affine == h.affine {
                continue;
            }
            let base = &index.rings[o.ring];
            let (Some(now), Some(was)) = (
                inside(first, &o.points, o.bounds),
                inside(base_first, &base.flat, base.bounds),
            ) else {
                continue;
            };
            if now != was {
                named.extend(apart(index, edits, h.ring, o.ring));
            }
        }
    }

    named.sort();
    named.dedup();
    named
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

fn bounds_of(points: &[Point]) -> Rect {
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
fn lines_cross(a: &[Point], a_closed: bool, b: &[Point], b_closed: bool) -> bool {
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
