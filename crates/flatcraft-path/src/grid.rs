//! A uniform grid of 1 mm cells over tagged line segments: the index the
//! kept material ([`crate::KeptMaterial`]) and the simulator's metrics
//! share for their nearest-segment, crossing and row queries.
//!
//! Two guards keep broken input cheap:
//! - an edge with an end farther out than [`INDEX_LIMIT_MM`] stays out of
//!   the cells (it could fill countless cells, a vertex at 1e300 from an
//!   import) and every query asks it on its own;
//! - a query point far off the indexed cells checks every segment once
//!   instead of walking rings of empty cells, and its cell numbers are
//!   never worked out, so nothing overflows.

use std::collections::HashMap;

use kurbo::{Point, Rect};

/// The edge of a grid cell, in millimetres.
pub const CELL_MM: f64 = 1.0;

/// Segments are indexed in pieces no longer than this, so a long diagonal
/// fills a band of cells instead of its whole box.
const PIECE_MM: f64 = CELL_MM / 2.0;

/// Cells are grown by this, so a point on a cell line finds the segment
/// in its own cell.
const EPS: f64 = 1e-9;

/// Segments with an end farther out than this, in mm, are not put into
/// the cells (see the module doc). Far beyond any mat or roll.
pub const INDEX_LIMIT_MM: f64 = 1e4;

/// A query point more than this many cells off the indexed cells (and
/// farther than the indexed cells are wide) checks every segment once.
const FAR_CELLS: f64 = 64.0;

/// Cost counters for the tests of this crate and of the simulator (the
/// `cost-counters` feature): cells visited and segment distances worked
/// out by [`SegmentGrid::nearest`], and its calls.
#[cfg(any(test, feature = "cost-counters"))]
#[doc(hidden)]
pub mod counters {
    thread_local! {
        pub static CELL_VISITS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
        pub static SEGMENT_CHECKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
        pub static QUERIES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }

    pub(crate) fn add(counter: &'static std::thread::LocalKey<std::cell::Cell<u64>>) {
        counter.with(|c| c.set(c.get() + 1));
    }
}

macro_rules! count {
    ($name:ident) => {
        #[cfg(any(test, feature = "cost-counters"))]
        counters::add(&counters::$name);
    };
}

/// The cell that holds the coordinate `v`.
pub fn cell(v: f64) -> i64 {
    (v / CELL_MM).floor() as i64
}

/// True when both ends of `a`-`b` lie within [`INDEX_LIMIT_MM`].
fn indexable(a: Point, b: Point) -> bool {
    [a.x, a.y, b.x, b.y]
        .iter()
        .all(|v| v.abs() <= INDEX_LIMIT_MM)
}

/// The distance from `p` to the segment `a`-`b` (a point when `a == b`).
/// A huge segment (an end near 1e300, whose length squared overflows) is
/// measured in scaled units. An edge longer than `f64::MAX` (finite ends,
/// `b - a` overflows) is measured at half scale and the distance doubled.
/// A share along it that still is not a number (a point out at infinity)
/// gives the distance to the nearer end, so the segment is never left out.
pub fn segment_distance(p: Point, a: Point, b: Point) -> f64 {
    let ab = b - a;
    let finite = |q: Point| q.x.is_finite() && q.y.is_finite();
    // Halving finite ends always gives a finite `b - a`: no second round.
    if !(ab.x.is_finite() && ab.y.is_finite()) && finite(a) && finite(b) {
        let half = |q: Point| Point::new(q.x * 0.5, q.y * 0.5);
        return 2.0 * segment_distance(half(p), half(a), half(b));
    }
    let len_sq = ab.hypot2();
    if len_sq == 0.0 {
        return p.distance(a);
    }
    let mut t = (p - a).dot(ab) / len_sq;
    if !(t.is_finite() && len_sq.is_finite()) {
        let scale = ab.x.abs().max(ab.y.abs());
        let (u, v) = ((p - a) / scale, ab / scale);
        t = u.dot(v) / v.hypot2();
    }
    // Still no share: the nearer end, measured directly (`a + t * ab`
    // would not be a number).
    if !t.is_finite() {
        return p.distance(a).min(p.distance(b));
    }
    p.distance(a + t.clamp(0.0, 1.0) * ab)
}

/// The cells along `a`-`b` (both indexable), piece by piece.
pub(crate) fn cells_along(a: Point, b: Point, mut f: impl FnMut(i64, i64)) {
    let pieces = (a.distance(b) / PIECE_MM).ceil().max(1.0) as usize;
    for k in 0..pieces {
        let p0 = a.lerp(b, k as f64 / pieces as f64);
        let p1 = a.lerp(b, (k + 1) as f64 / pieces as f64);
        let r = Rect::from_points(p0, p1).inflate(EPS, EPS);
        for row in cell(r.y0)..=cell(r.y1) {
            for col in cell(r.x0)..=cell(r.x1) {
                f(col, row);
            }
        }
    }
}

/// Line segments with a tag each, indexed in [`CELL_MM`] cells.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SegmentGrid {
    segs: Vec<(Point, Point, usize)>,
    cells: HashMap<(i64, i64), Vec<u32>>,
    /// The last column of each row that holds a segment.
    row_end: HashMap<i64, i64>,
    /// The indexed cells: (col0, row0, col1, row1).
    extent: Option<(i64, i64, i64, i64)>,
    /// The segments outside the cells (see [`INDEX_LIMIT_MM`]).
    far: Vec<u32>,
}

impl SegmentGrid {
    /// Index the segment `a`-`b` under `tag`. Non-finite segments are
    /// skipped.
    pub fn insert(&mut self, a: Point, b: Point, tag: usize) {
        if !(a.is_finite() && b.is_finite()) {
            return;
        }
        let id = self.segs.len() as u32;
        self.segs.push((a, b, tag));
        if !indexable(a, b) {
            self.far.push(id);
            return;
        }
        cells_along(a, b, |col, row| {
            let ids = self.cells.entry((col, row)).or_default();
            // One segment is indexed before the next, so a repeat can
            // only be the last entry.
            if ids.last() != Some(&id) {
                ids.push(id);
            }
            let end = self.row_end.entry(row).or_insert(col);
            *end = (*end).max(col);
            self.extent = Some(match self.extent {
                None => (col, row, col, row),
                Some((c0, r0, c1, r1)) => (c0.min(col), r0.min(row), c1.max(col), r1.max(row)),
            });
        });
    }

    /// How many segments are indexed.
    pub fn len(&self) -> usize {
        self.segs.len()
    }

    /// True when no segment is indexed.
    pub fn is_empty(&self) -> bool {
        self.segs.is_empty()
    }

    /// The segment `id`: start, end and tag.
    pub fn segment(&self, id: u32) -> (Point, Point, usize) {
        self.segs[id as usize]
    }

    /// Every segment, in the order they were inserted.
    pub fn segments(&self) -> impl Iterator<Item = (Point, Point, usize)> + '_ {
        self.segs.iter().copied()
    }

    /// The ids of the segments indexed in cell (`col`, `row`).
    pub fn cell_ids(&self, col: i64, row: i64) -> &[u32] {
        self.cells.get(&(col, row)).map_or(&[], Vec::as_slice)
    }

    /// The ids of the segments outside the cells: every query must ask
    /// them too.
    pub fn far_ids(&self) -> &[u32] {
        &self.far
    }

    /// The indexed cells: (col0, row0, col1, row1), `None` when no segment
    /// is in a cell.
    pub fn extent(&self) -> Option<(i64, i64, i64, i64)> {
        self.extent
    }

    /// The last column of `row` that holds a segment.
    pub fn row_end(&self, row: i64) -> Option<i64> {
        self.row_end.get(&row).copied()
    }

    /// The distance from `p` to the nearest segment whose tag `take`
    /// accepts, `f64::INFINITY` when there is none or `p` is not finite.
    /// The search may stop early: with any value at or below `near` once
    /// one is found, and with any value above `far` once no segment can be
    /// that near. `near = 0` and `far = f64::INFINITY` give the exact
    /// distance.
    pub fn nearest(&self, p: Point, take: impl Fn(usize) -> bool, near: f64, far: f64) -> f64 {
        count!(QUERIES);
        if !p.is_finite() {
            return f64::INFINITY;
        }
        let check = |id: u32, best: &mut f64| {
            count!(SEGMENT_CHECKS);
            let (a, b, tag) = self.segs[id as usize];
            if take(tag) {
                *best = best.min(segment_distance(p, a, b));
            }
        };
        let mut best = f64::INFINITY;
        for &id in &self.far {
            check(id, &mut best);
        }
        let Some((c0, r0, c1, r1)) = self.extent else {
            return best;
        };
        if best <= near {
            return best;
        }
        // The indexed area in millimetres, and how far p lies off it.
        let (x0, y0) = (c0 as f64 * CELL_MM, r0 as f64 * CELL_MM);
        let (x1, y1) = ((c1 + 1) as f64 * CELL_MM, (r1 + 1) as f64 * CELL_MM);
        let off = (x0 - p.x)
            .max(p.x - x1)
            .max(0.0)
            .hypot((y0 - p.y).max(p.y - y1).max(0.0));
        if off >= best {
            return best;
        }
        if off > far {
            return off;
        }
        if off > (x1 - x0).max(y1 - y0).max(FAR_CELLS * CELL_MM) {
            // Far off the cells the rings of cells would be mostly empty:
            // look at every segment once instead.
            for id in 0..self.segs.len() as u32 {
                check(id, &mut best);
            }
            return best;
        }
        // From here p lies within a few extents of the cells, so cell
        // arithmetic cannot overflow.
        let (pc, pr) = (cell(p.x), cell(p.y));
        // Rings of cells nearer to p's cell than the extent hold nothing.
        let k_min = (c0 - pc).max(pc - c1).max(r0 - pr).max(pr - r1).max(0);
        let k_max = (pc - c0).max(c1 - pc).max(pr - r0).max(r1 - pr);
        for k in k_min..=k_max {
            // A segment first met in ring k of cells lies at least (k - 1)
            // cells from p.
            let reach = (k - 1).max(0) as f64 * CELL_MM;
            if best <= near || (k >= 1 && best <= reach) {
                break;
            }
            if k >= 1 && reach > far {
                return best.min(reach);
            }
            for row in (pr - k).max(r0)..=(pr + k).min(r1) {
                let mut visit = |col: i64| {
                    count!(CELL_VISITS);
                    for &id in self.cell_ids(col, row) {
                        check(id, &mut best);
                    }
                };
                if row == pr - k || row == pr + k {
                    ((pc - k).max(c0)..=(pc + k).min(c1)).for_each(&mut visit);
                } else {
                    [pc - k, pc + k]
                        .into_iter()
                        .filter(|c| (c0..=c1).contains(c))
                        .for_each(&mut visit);
                }
            }
        }
        best
    }

    /// Whether a segment lies within `r` of `p`, for callers that bound
    /// their work: `spend` is told how many cells and segments are looked
    /// at next, and `None` from it ends the search with `None`. The search
    /// stops at the first segment that near. A point or radius that is not
    /// finite counts as near.
    pub fn is_near(
        &self,
        p: Point,
        r: f64,
        mut spend: impl FnMut(u64) -> Option<()>,
    ) -> Option<bool> {
        if !(p.is_finite() && r.is_finite() && r >= 0.0) {
            return Some(true);
        }
        let mut look = |ids: &[u32]| {
            for &id in ids {
                spend(1)?;
                let (a, b, _) = self.segs[id as usize];
                if segment_distance(p, a, b) <= r {
                    return Some(true);
                }
            }
            // The cell itself, so that empty cells are not free.
            spend(1)?;
            Some(false)
        };
        if look(&self.far)? {
            return Some(true);
        }
        let Some((c0, r0, c1, r1)) = self.extent else {
            return Some(false);
        };
        // Clamped as numbers, so a point far off never overflows a cell.
        let reach = r + EPS;
        let low = |v: f64, first: i64| (v / CELL_MM).floor().max(first as f64) as i64;
        let high = |v: f64, last: i64| (v / CELL_MM).floor().min(last as f64) as i64;
        for row in low(p.y - reach, r0)..=high(p.y + reach, r1) {
            for col in low(p.x - reach, c0)..=high(p.x + reach, c1) {
                if look(self.cell_ids(col, row))? {
                    return Some(true);
                }
            }
        }
        Some(false)
    }

    /// The tags of every segment within `r` of `p`, sorted, each once.
    /// Empty when `p` or `r` is not finite.
    pub fn tags_within(&self, p: Point, r: f64) -> Vec<usize> {
        if !(p.is_finite() && r.is_finite() && r >= 0.0) {
            return Vec::new();
        }
        let mut tags = Vec::new();
        let mut check = |id: u32| {
            let (a, b, tag) = self.segs[id as usize];
            if segment_distance(p, a, b) <= r {
                tags.push(tag);
            }
        };
        self.far.iter().copied().for_each(&mut check);
        if let Some((c0, r0, c1, r1)) = self.extent {
            let (x0, y0) = (c0 as f64 * CELL_MM, r0 as f64 * CELL_MM);
            let (x1, y1) = ((c1 + 1) as f64 * CELL_MM, (r1 + 1) as f64 * CELL_MM);
            let reach = r + EPS;
            // Off the cells by more than r: no indexed segment is that
            // near, and the cell numbers of p are never worked out.
            if p.x >= x0 - reach && p.x <= x1 + reach && p.y >= y0 - reach && p.y <= y1 + reach {
                let cols = cell(p.x - reach).max(c0)..=cell(p.x + reach).min(c1);
                for row in cell(p.y - reach).max(r0)..=cell(p.y + reach).min(r1) {
                    for col in cols.clone() {
                        self.cell_ids(col, row).iter().copied().for_each(&mut check);
                    }
                }
            }
        }
        tags.sort_unstable();
        tags.dedup();
        tags
    }

    /// The ids of the segments that may meet `a`-`b`: those indexed in
    /// the cells along it and those outside the cells, sorted, each once.
    /// Every segment that meets `a`-`b` is among them.
    pub fn along(&self, a: Point, b: Point) -> Vec<u32> {
        if !(a.is_finite() && b.is_finite()) {
            return Vec::new();
        }
        if !indexable(a, b) {
            // Its cells could be countless: every segment may meet it.
            return (0..self.segs.len() as u32).collect();
        }
        let mut ids = self.far.clone();
        if self.extent.is_some() {
            cells_along(a, b, |col, row| ids.extend(self.cell_ids(col, row)));
        }
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_matches_brute_force() {
        let mut g = SegmentGrid::default();
        let segs = [
            (Point::new(0.0, 0.0), Point::new(10.0, 3.0)),
            (Point::new(4.0, -6.0), Point::new(4.5, 8.0)),
            (Point::new(-3.0, 2.0), Point::new(-3.0, 2.0)),
            (Point::new(20.0, 20.0), Point::new(12.0, 25.0)),
        ];
        for (i, &(a, b)) in segs.iter().enumerate() {
            g.insert(a, b, i);
        }
        for ix in -40..=60 {
            for iy in -40..=60 {
                let p = Point::new(ix as f64 * 0.73 - 8.0, iy as f64 * 0.61 - 9.0);
                let brute = segs
                    .iter()
                    .map(|&(a, b)| segment_distance(p, a, b))
                    .fold(f64::INFINITY, f64::min);
                let got = g.nearest(p, |_| true, 0.0, f64::INFINITY);
                assert!((got - brute).abs() < 1e-12, "{p:?}: {got} vs {brute}");
                let odd = segs
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| i % 2 == 1)
                    .map(|(_, &(a, b))| segment_distance(p, a, b))
                    .fold(f64::INFINITY, f64::min);
                let got = g.nearest(p, |t| t % 2 == 1, 0.0, f64::INFINITY);
                assert!((got - odd).abs() < 1e-12, "{p:?}: {got} vs {odd}");
                // Stopping at `far` only ever says "farther".
                let capped = g.nearest(p, |_| true, 0.0, 2.0);
                if brute <= 2.0 {
                    assert!((capped - brute).abs() < 1e-12, "{p:?}");
                } else {
                    assert!(capped > 2.0, "{p:?}: {capped}");
                }
            }
        }
        // far away, and an empty grid
        let far = Point::new(500.0, -300.0);
        let brute = segs
            .iter()
            .map(|&(a, b)| segment_distance(far, a, b))
            .fold(f64::INFINITY, f64::min);
        assert!((g.nearest(far, |_| true, 0.0, f64::INFINITY) - brute).abs() < 1e-9);
        assert_eq!(
            SegmentGrid::default().nearest(Point::ZERO, |_| true, 0.0, f64::INFINITY),
            f64::INFINITY
        );
        assert_eq!(
            g.nearest(Point::ZERO, |_| false, 0.0, f64::INFINITY),
            f64::INFINITY
        );
    }

    #[test]
    fn tags_within_matches_brute_force() {
        let mut g = SegmentGrid::default();
        let segs = [
            (Point::new(0.0, 0.0), Point::new(10.0, 3.0), 4),
            (Point::new(4.0, -6.0), Point::new(4.5, 8.0), 1),
            (Point::new(-3.0, 2.0), Point::new(-3.0, 2.0), 4),
            (Point::new(1e300, 0.0), Point::new(-1e300, 0.0), 7),
        ];
        for &(a, b, tag) in &segs {
            g.insert(a, b, tag);
        }
        for r in [0.0, 0.01, 0.4, 1.0, 2.5] {
            for ix in -40..=60 {
                for iy in -40..=60 {
                    let p = Point::new(ix as f64 * 0.73 - 8.0, iy as f64 * 0.61 - 9.0);
                    let mut brute: Vec<usize> = segs
                        .iter()
                        .filter(|&&(a, b, _)| segment_distance(p, a, b) <= r)
                        .map(|s| s.2)
                        .collect();
                    brute.sort_unstable();
                    brute.dedup();
                    assert_eq!(g.tags_within(p, r), brute, "{p:?} r {r}");
                    let near = g.is_near(p, r, |_| Some(()));
                    assert_eq!(near, Some(!brute.is_empty()), "{p:?} r {r}");
                }
            }
        }
        // A point on a cell line finds the segment in the next cell.
        assert_eq!(g.tags_within(Point::new(4.0, -6.0), 0.0), vec![1]);
        assert!(g.tags_within(Point::new(1e300, 1e300), 1.0).is_empty());
        assert!(g.tags_within(Point::new(f64::NAN, 0.0), 1.0).is_empty());
        let near = |p, r| g.is_near(p, r, |_| Some(()));
        assert_eq!(near(Point::new(4.0, -6.0), 0.0), Some(true));
        assert_eq!(near(Point::new(1e300, 1e300), 1.0), Some(false));
        assert_eq!(near(Point::new(f64::NAN, 0.0), 1.0), Some(true));
    }

    /// The search ends as soon as the caller has no work left, and tells
    /// about every segment before it looks at it.
    #[test]
    fn is_near_stops_when_the_work_is_used_up() {
        let mut g = SegmentGrid::default();
        for _ in 0..100 {
            g.insert(Point::new(0.1, 0.1), Point::new(0.2, 0.1), 0);
        }
        let look = |bound: u64| {
            let mut left = bound;
            let near = g.is_near(Point::new(0.9, 0.9), 0.1, |n| {
                left = left.checked_sub(n)?;
                Some(())
            });
            (near, bound - left)
        };
        assert_eq!(look(50), (None, 50));
        let (near, work) = look(1000);
        assert_eq!(near, Some(false));
        assert!(work > 100, "{work}");
    }

    #[test]
    fn along_finds_every_crossing_segment() {
        let mut g = SegmentGrid::default();
        g.insert(Point::new(0.0, -5.0), Point::new(0.0, 5.0), 0);
        g.insert(Point::new(30.0, -5.0), Point::new(30.0, 5.0), 1);
        let ids = g.along(Point::new(-3.0, 0.3), Point::new(3.0, 0.9));
        assert_eq!(ids, vec![0]);
        assert_eq!(g.segment(0).2, 0);
    }

    /// Near an end of an edge longer than `f64::MAX` (its `b - a`
    /// overflows to infinity): the distance to that end, never NaN.
    #[test]
    fn an_edge_longer_than_f64_max_measures_to_its_nearer_end() {
        let (a, b) = (Point::new(-f64::MAX, 0.0), Point::new(f64::MAX, 0.0));
        assert_eq!(segment_distance(Point::new(-f64::MAX, 3.0), a, b), 3.0);
        assert_eq!(segment_distance(Point::new(f64::MAX, -4.0), a, b), 4.0);
    }

    /// A point near the middle of an edge longer than `f64::MAX` is
    /// measured to the edge, not to an end.
    #[test]
    fn an_edge_longer_than_f64_max_is_measured_in_its_middle() {
        let (a, b) = (Point::new(-f64::MAX, 0.0), Point::new(f64::MAX, 0.0));
        assert_eq!(segment_distance(Point::new(0.0, 3.0), a, b), 3.0);
        let (c, d) = (Point::new(0.0, -f64::MAX), Point::new(0.0, f64::MAX));
        assert_eq!(segment_distance(Point::new(-2.5, 0.0), c, d), 2.5);
    }

    #[test]
    fn a_segment_out_to_1e300_is_measured_not_left_out() {
        let (a, b) = (Point::new(0.0, 0.0), Point::new(1e300, 0.0));
        // Its length squared overflows: scaled, p lies 2 mm off its middle.
        let d = segment_distance(Point::new(1e10, 2.0), a, b);
        assert!((d - 2.0).abs() < 1e-6, "{d}");
        assert!((segment_distance(Point::new(-3.0, 4.0), a, b) - 5.0).abs() < 1e-9);
        // Only the length squared overflows here: still 0.5 mm off it.
        assert!((segment_distance(Point::new(5.0, -0.5), a, b) - 0.5).abs() < 1e-9);
        // A point out at infinity along it still gives a number.
        let far = segment_distance(Point::new(f64::MAX, f64::MAX), a, Point::new(1e300, 1e300));
        assert!(!far.is_nan(), "{far}");
        let mut g = SegmentGrid::default();
        g.insert(a, b, 0);
        assert!(
            (g.nearest(Point::new(1e10, 2.0), |_| true, 0.0, f64::INFINITY) - 2.0).abs() < 1e-6
        );
    }

    /// Both guards: a huge segment stays out of the cells and is still
    /// found, and far or huge query points neither hang nor overflow.
    #[test]
    fn huge_coordinates_neither_hang_nor_overflow() {
        let mut g = SegmentGrid::default();
        g.insert(Point::new(0.0, 0.0), Point::new(10.0, 0.0), 0);
        g.insert(Point::new(0.0, 1.0), Point::new(1e150, 1.0), 1);
        g.insert(Point::new(-1e300, -1e300), Point::new(-1e300, 1e300), 2);
        assert_eq!(g.far_ids(), &[1, 2]);
        assert_eq!(g.extent(), Some((-1, -1, 10, 0)));
        // The huge segment is found near the indexed one.
        assert!((g.nearest(Point::new(5.0, 3.0), |_| true, 0.0, f64::INFINITY) - 2.0).abs() < 1e-9);
        assert!(
            (g.nearest(Point::new(5.0, 3.0), |t| t == 0, 0.0, f64::INFINITY) - 3.0).abs() < 1e-9
        );
        // Huge, far and broken query points.
        for p in [
            Point::new(1e300, 1e300),
            Point::new(-1e300, 5.0),
            Point::new(5.0, 1e18),
            Point::new(f64::NAN, 0.0),
        ] {
            let d = g.nearest(p, |t| t == 0, 0.0, f64::INFINITY);
            assert!(d > 1e17 || d.is_infinite(), "{p:?}: {d}");
            let _ = g.along(Point::ZERO, p);
        }
        // A query along a huge move asks every segment.
        assert_eq!(g.along(Point::ZERO, Point::new(1e300, 0.0)), vec![0, 1, 2]);
        // A short move asks the cells along it and the far segments.
        assert_eq!(
            g.along(Point::new(5.0, -1.0), Point::new(5.0, 0.5)),
            vec![0, 1, 2]
        );
        assert_eq!(
            g.along(Point::new(50.0, 50.0), Point::new(51.0, 50.0)),
            vec![1, 2]
        );
    }
}
