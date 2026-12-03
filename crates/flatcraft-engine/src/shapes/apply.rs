//! Applying shape edits to the base geometry: every ring is placed by the
//! edits of the rings that hold it (outermost first), then its own edit,
//! and hidden with any of them.

use flatcraft_core::geometry::CutPath;
use std::borrow::Cow;

use flatcraft_core::shapes::{Ring, RingKey, ShapeEdit, ShapeIndex, ShapeRef, is_identity};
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

/// A ring key as bits, so keys can be hashed: two finite keys that are
/// equal give the same bits (a negative zero reads as zero).
pub type KeyBits = (bool, bool, [u64; 5]);

/// The bits of `key`; `None` when a number is not finite (such a key
/// equals no key).
pub fn key_bits(key: &RingKey) -> Option<KeyBits> {
    let n = [
        key.centre_mm[0],
        key.centre_mm[1],
        key.size_mm[0],
        key.size_mm[1],
        key.measure,
    ];
    n.iter()
        .all(|v| v.is_finite())
        .then(|| (key.hole, key.closed, n.map(|v| (v + 0.0).to_bits())))
}

/// The edits of every ring of an index, looked up once: a pass over all
/// rings reads its edit, where it is placed and whether it is hidden
/// without searching the edits again. It gives what [`edit_of`],
/// [`placed_affine`] and [`is_hidden`] give for each ring.
#[derive(Debug, Clone)]
pub struct RingEdits<'a> {
    own: Vec<Option<&'a ShapeEdit>>,
    placed: Vec<Affine>,
    hidden: Vec<bool>,
}

impl<'a> RingEdits<'a> {
    pub fn new(index: &ShapeIndex, edits: &'a [ShapeEdit]) -> Self {
        let n = index.rings.len();
        let own: Vec<Option<&ShapeEdit>> = if edits.is_empty() {
            vec![None; n]
        } else {
            // The first edit with a key wins, as in `edit_of`.
            let mut by_key = std::collections::HashMap::with_capacity(edits.len());
            for e in edits {
                if let Some(bits) = key_bits(&e.ring) {
                    by_key.entry(bits).or_insert(e);
                }
            }
            index
                .rings
                .iter()
                .map(|r| key_bits(&r.key).and_then(|b| by_key.get(&b).copied()))
                .collect()
        };
        let mut placed = vec![Affine::IDENTITY; n];
        let mut hidden = vec![false; n];
        // Each ring after its holders: walk up to a ring already done (or
        // the top), then down again.
        let mut done = vec![false; n];
        let mut chain = Vec::new();
        for r in 0..n {
            let mut at = Some(r);
            while let Some(c) = at.filter(|&c| !done[c]) {
                chain.push(c);
                at = index.rings[c].parent;
            }
            let (mut affine, mut hid) =
                at.map_or((Affine::IDENTITY, false), |p| (placed[p], hidden[p]));
            while let Some(c) = chain.pop() {
                if let Some(e) = own[c] {
                    affine *= e.affine();
                    hid |= e.hidden;
                }
                placed[c] = affine;
                hidden[c] = hid;
                done[c] = true;
            }
        }
        RingEdits {
            own,
            placed,
            hidden,
        }
    }

    /// The edit of `ring` itself.
    pub fn own(&self, ring: usize) -> Option<&'a ShapeEdit> {
        self.own[ring]
    }

    /// Where the edits put `ring` ([`placed_affine`]).
    pub fn placed(&self, ring: usize) -> Affine {
        self.placed[ring]
    }

    /// True if `ring` or a ring that holds it is hidden ([`is_hidden`]).
    pub fn hidden(&self, ring: usize) -> bool {
        self.hidden[ring]
    }

    /// How many shapes and holes are hidden themselves ([`hidden_count`]).
    pub fn hidden_count(&self, index: &ShapeIndex) -> usize {
        (0..self.own.len())
            .filter(|&r| self.own[r].is_some_and(|e| e.hidden))
            .filter(|&r| index.rings[r].parent.is_none_or(|p| !self.hidden[p]))
            .count()
    }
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

    let looked = RingEdits::new(index, edits);
    let mut out = Applied::default();
    for (p, cut) in base.iter().enumerate() {
        // Per subpath: its ring, where it is placed and whether it is hidden.
        let placed: Vec<Option<(usize, Affine, bool)>> = ring_at[p]
            .iter()
            .map(|r| r.map(|r| (r, looked.placed(r), looked.hidden(r))))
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
    out.crossing = crossing_of(index, &looked);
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
/// - a hole that left its own outer ring, or lies in another outer ring
///   now that does not hold its own, like a hole moved into an island: its
///   depth may keep its parity, but it is a hole of another shape now.
///
/// Only pairs with a moved ring and placed differently are tested (the
/// same placement keeps the base's answer), boxes first, so a nudge costs
/// the moved rings times all rings. Of each such pair, the rings whose own
/// edits place them apart are named: the edits the two do not share. A
/// point on a line counts as no change. Sorted, each once.
pub fn crossing(index: &ShapeIndex, edits: &[ShapeEdit]) -> Vec<ShapeRef> {
    crossing_of(index, &RingEdits::new(index, edits))
}

/// [`crossing`] with the edits looked up already.
fn crossing_of(index: &ShapeIndex, edits: &RingEdits) -> Vec<ShapeRef> {
    if edits.own.iter().all(Option::is_none) {
        return Vec::new();
    }
    let shown: Vec<Placed> = (0..index.rings.len())
        .filter(|&r| !edits.hidden(r) && !index.rings[r].flat.is_empty())
        .map(|r| {
            let base = &index.rings[r];
            let affine = edits.placed(r);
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

    // The shown rings in groups of the same placement: a pair within a
    // group keeps the base's answer and is never visited, so moving every
    // shape together costs nothing here.
    let bits = |a: Affine| a.as_coeffs().map(|v| (v + 0.0).to_bits());
    let mut order: Vec<usize> = (0..shown.len()).collect();
    order.sort_by_key(|&i| bits(shown[i].affine));
    let mut group = vec![0; shown.len()];
    let mut groups: Vec<std::ops::Range<usize>> = Vec::new();
    for (at, &i) in order.iter().enumerate() {
        let same = at > 0 && bits(shown[order[at - 1]].affine) == bits(shown[i].affine);
        if !same {
            groups.push(at..at);
        }
        let last = groups.len() - 1;
        groups[last].end = at + 1;
        group[i] = last;
    }

    let mut named = Vec::new();
    // Per shown ring: the closed rings whose holding of its first point
    // changed. Each one changes its depth by one.
    let mut entered: Vec<Vec<usize>> = vec![Vec::new(); shown.len()];
    let moved: Vec<usize> = (0..shown.len()).filter(|&i| shown[i].moved).collect();
    for &i in &moved {
        let a = &shown[i];
        // Each pair once: a moved ring with every unmoved one, and with
        // the moved ones after it, placed differently.
        let others = groups
            .iter()
            .enumerate()
            .filter(|&(g, _)| g != group[i])
            .flat_map(|(_, range)| order[range.clone()].iter().copied())
            .filter(|&j| !shown[j].moved || shown[j].ring > a.ring);
        for j in others {
            let b = &shown[j];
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
    let at: std::collections::HashMap<usize, usize> =
        shown.iter().enumerate().map(|(i, p)| (p.ring, i)).collect();
    for (i, outers) in entered.iter().enumerate() {
        if outers.len() % 2 == 1 || owner_changed(index, &shown, &at, i, outers) {
            for &j in outers {
                named.extend(apart(index, edits, shown[i].ring, shown[j].ring));
            }
        }
    }
    named.sort();
    named.dedup();
    named
}

/// True if the hole `shown[i]`, whose holding changed for the rings
/// `outers`, belongs to another shape now: it left its own outer ring, or
/// it lies in an outer ring now that does not hold its own outer ring. A
/// shape moved with its hole into another shape's hole keeps its hole.
fn owner_changed(
    index: &ShapeIndex,
    shown: &[Placed],
    at: &std::collections::HashMap<usize, usize>,
    i: usize,
    outers: &[usize],
) -> bool {
    let ring = &index.rings[shown[i].ring];
    if !ring.hole {
        return false;
    }
    let own = ring.parent.and_then(|p| at.get(&p)).map(|&p| &shown[p]);
    outers.iter().any(|&j| {
        let o = &shown[j];
        if own.is_some_and(|p| p.ring == o.ring) {
            return true;
        }
        let holds = |p: Point| {
            o.bounds.inflate(1.0, 1.0).contains(p) && point_in_ring(p, &o.points) == Some(true)
        };
        !index.rings[o.ring].hole
            && holds(shown[i].points[0])
            && own.is_none_or(|p| !holds(p.points[0]))
    })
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
    RingEdits::new(index, edits).hidden_count(index)
}

/// The rings with an edit that places `a` and `b` apart: those holding (or
/// being) one of the two but not the other, whose edit moves, scales or
/// turns. An edit both share moves them together.
fn apart(index: &ShapeIndex, edits: &RingEdits, a: usize, b: usize) -> Vec<ShapeRef> {
    let chain = |r: usize| {
        let mut c = index.holders(r);
        c.push(r);
        c
    };
    let (ca, cb) = (chain(a), chain(b));
    ca.iter()
        .filter(|r| !cb.contains(r))
        .chain(cb.iter().filter(|r| !ca.contains(r)))
        .filter(|&&r| edits.own(r).is_some_and(|e| !is_identity(&e.affine)))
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
