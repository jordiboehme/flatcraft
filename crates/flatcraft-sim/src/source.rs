//! Distances to the source geometry: how far the cut lies from the shapes
//! as drawn, before flattening. The simulator's own metrics compare the
//! trace with the intended (flattened) path; this measures the end-to-end
//! error (R7, [`crate::END_TO_END_LIMIT_MM`]) and the upstream error of the
//! intended path itself, both two-sided.

use std::collections::HashMap;

use flatcraft_path::{Toolpath, ToolpathKind, WASTE_SEG};
use kurbo::{BezPath, PathEl, Point};

use crate::SimTrace;

/// The tolerance the source shapes are flattened with before measuring:
/// far below every limit, so the flattening adds nothing that matters.
pub const SOURCE_FLATTEN_MM: f64 = 1e-4;

/// The spacing of the samples along the source shapes.
pub const SAMPLE_STEP_MM: f64 = 0.01;

/// The cell size of [`SegmentIndex`]: a query looks one cell round its
/// own, so any segment within this distance is found.
pub const CELL_MM: f64 = 0.1;

/// The distance of `p` from the segment `a`-`b`.
pub fn segment_distance(p: Point, a: Point, b: Point) -> f64 {
    let ab = b - a;
    let len2 = ab.hypot2();
    if len2 == 0.0 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    p.distance(a + t * ab)
}

/// Segments in square cells of [`CELL_MM`], to find the segment near a
/// point.
pub struct SegmentIndex {
    cells: HashMap<(i64, i64), Vec<usize>>,
    segments: Vec<(Point, Point)>,
}

fn cell(v: f64) -> i64 {
    (v / CELL_MM).floor() as i64
}

impl SegmentIndex {
    pub fn new(segments: Vec<(Point, Point)>) -> Self {
        let mut cells: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
        for (k, &(a, b)) in segments.iter().enumerate() {
            for x in cell(a.x.min(b.x))..=cell(a.x.max(b.x)) {
                for y in cell(a.y.min(b.y))..=cell(a.y.max(b.y)) {
                    cells.entry((x, y)).or_default().push(k);
                }
            }
        }
        Self { cells, segments }
    }

    /// The distance from `p` to the nearest segment, or infinity when no
    /// segment lies within [`CELL_MM`].
    pub fn distance(&self, p: Point) -> f64 {
        let (cx, cy) = (cell(p.x), cell(p.y));
        let mut best = f64::INFINITY;
        for x in cx - 1..=cx + 1 {
            for y in cy - 1..=cy + 1 {
                for &k in self.cells.get(&(x, y)).into_iter().flatten() {
                    let (a, b) = self.segments[k];
                    best = best.min(segment_distance(p, a, b));
                }
            }
        }
        if best <= CELL_MM { best } else { f64::INFINITY }
    }

    /// The distance from `p` to the nearest segment, searched over all of
    /// them when none lies within [`CELL_MM`].
    pub fn distance_any(&self, p: Point) -> f64 {
        let near = self.distance(p);
        if near.is_finite() {
            return near;
        }
        self.segments
            .iter()
            .map(|&(a, b)| segment_distance(p, a, b))
            .fold(f64::INFINITY, f64::min)
    }
}

/// The segments of `paths`, flattened at [`SOURCE_FLATTEN_MM`].
pub fn source_segments(paths: &[BezPath]) -> Vec<(Point, Point)> {
    let mut out = Vec::new();
    for p in paths {
        let (mut start, mut here) = (None::<Point>, None::<Point>);
        kurbo::flatten(p.iter(), SOURCE_FLATTEN_MM, |el| match el {
            PathEl::MoveTo(q) => {
                start = Some(q);
                here = Some(q);
            }
            PathEl::LineTo(q) => {
                if let Some(h) = here {
                    out.push((h, q));
                }
                here = Some(q);
            }
            PathEl::ClosePath => {
                if let (Some(h), Some(s)) = (here, start) {
                    out.push((h, s));
                }
                here = start;
            }
            PathEl::QuadTo(..) | PathEl::CurveTo(..) => {}
        });
    }
    out
}

/// The segments of a polyline.
pub fn polyline_segments(points: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    points.windows(2).map(|w| (w[0], w[1]))
}

/// Points along `segments`, at most [`SAMPLE_STEP_MM`] apart, both ends
/// of each segment included.
fn samples(segments: &[(Point, Point)]) -> impl Iterator<Item = Point> + '_ {
    segments.iter().flat_map(|&(a, b)| {
        let n = (a.distance(b) / SAMPLE_STEP_MM).ceil().max(1.0) as usize;
        (0..=n).map(move |k| a.lerp(b, k as f64 / n as f64))
    })
}

/// The two-sided (Hausdorff) distance between the polyline segments
/// `line` and the source shapes `source` (as [`source_segments`] gives
/// them): (the largest distance of a point of `line` from the source, the
/// largest distance of a point of the source from `line`). Both sides are
/// sampled every [`SAMPLE_STEP_MM`].
pub fn two_sided(source: &[(Point, Point)], line: &[(Point, Point)]) -> (f64, f64) {
    let to_source = SegmentIndex::new(source.to_vec());
    let to_line = SegmentIndex::new(line.to_vec());
    let line_to_source = samples(line)
        .map(|q| to_source.distance_any(q))
        .fold(0.0, f64::max);
    let source_to_line = samples(source)
        .map(|q| to_line.distance_any(q))
        .fold(0.0, f64::max);
    (line_to_source, source_to_line)
}

/// The cut moves of `trace`: each move into a blade-down sample that cuts
/// a `Cut` toolpath (not waste), as tip segments.
pub fn cut_moves(toolpaths: &[Toolpath], trace: &SimTrace) -> Vec<(Point, Point)> {
    cut_moves_where(toolpaths, trace, |_| true)
}

/// [`cut_moves`] of the toolpaths whose index `of` accepts.
pub fn cut_moves_where(
    toolpaths: &[Toolpath],
    trace: &SimTrace,
    of: impl Fn(usize) -> bool,
) -> Vec<(Point, Point)> {
    trace
        .samples
        .windows(2)
        .filter(|w| {
            let x = &w[1];
            x.down
                && w[0].down
                && x.seg != WASTE_SEG
                && toolpaths[x.toolpath].kind == ToolpathKind::Cut
                && of(x.toolpath)
        })
        .map(|w| (w[0].tip, w[1].tip))
        .collect()
}

/// The end-to-end deviation of a simulated job from its source shapes
/// `source` (as [`source_segments`] gives them), both ways: (the largest
/// distance of a cut tip from the source, an over-cut; the largest
/// distance of a point of the source from the cut, an under-cut such as a
/// corner the tip never reaches). Only the cut moves of `Cut` toolpaths
/// count ([`cut_moves`]).
pub fn end_to_end(
    source: &[(Point, Point)],
    toolpaths: &[Toolpath],
    trace: &SimTrace,
) -> (f64, f64) {
    two_sided(source, &cut_moves(toolpaths, trace))
}

/// Two cut segments closer than this, side by side, are one edge cut
/// twice or a slit: the join tolerance of the plan.
pub const DOUBLE_EDGE_NEAR_MM: f64 = 0.01;

/// The shortest run side by side that counts as a double edge. Longer than
/// the short stubs a visible outline keeps where its cut meets a front
/// shape's edge (up to three join tolerances), shorter than any slit that
/// matters (the 20b seam was 25 mm).
pub const DOUBLE_EDGE_MIN_RUN_MM: f64 = 0.05;

/// Segments closer to parallel than this are side by side.
pub const PARALLEL_DEG: f64 = 1.0;

/// The flaws of cut outlines that cut into a part the person wants whole,
/// one line each, empty when there are none:
///
/// - a **back-and-forth segment**: a path that turns round on itself (a
///   turn within [`PARALLEL_DEG`] of 180 deg), a zero-area spur;
/// - a **double edge**: two segments side by side, within
///   [`DOUBLE_EDGE_NEAR_MM`] over at least [`DOUBLE_EDGE_MIN_RUN_MM`],
///   whether they run the same way or against each other. Inside one ring
///   that is a slit (an edge with fill on both sides); across pieces it is
///   one edge cut twice.
///
/// `paths` are flattened at [`SOURCE_FLATTEN_MM`].
pub fn outline_flaws(paths: &[BezPath]) -> Vec<String> {
    let mut flaws = Vec::new();
    let parallel = PARALLEL_DEG.to_radians().sin();
    // The polylines of every subpath, closed ones with their first point
    // again at the end.
    let mut lines: Vec<(Vec<Point>, bool)> = Vec::new();
    for p in paths {
        let (mut points, mut closed) = (Vec::<Point>::new(), false);
        let mut flush = |points: &mut Vec<Point>, closed: &mut bool| {
            if points.len() >= 2 {
                lines.push((std::mem::take(points), *closed));
            }
            points.clear();
            *closed = false;
        };
        kurbo::flatten(p.iter(), SOURCE_FLATTEN_MM, |el| match el {
            PathEl::MoveTo(q) => {
                flush(&mut points, &mut closed);
                points.push(q);
            }
            PathEl::LineTo(q) => {
                if points.last() != Some(&q) {
                    points.push(q);
                }
            }
            PathEl::ClosePath => {
                if let Some(&first) = points.first()
                    && points.last() != Some(&first)
                {
                    points.push(first);
                }
                closed = true;
                flush(&mut points, &mut closed);
            }
            PathEl::QuadTo(..) | PathEl::CurveTo(..) => {}
        });
        flush(&mut points, &mut closed);
    }
    for (points, closed) in &lines {
        let n = points.len();
        let turns = (1..n - 1).chain(closed.then_some(0).filter(|_| n >= 3));
        for k in turns {
            let (a, b, c) = if k == 0 {
                (points[n - 2], points[0], points[1])
            } else {
                (points[k - 1], points[k], points[k + 1])
            };
            let (u, v) = (b - a, c - b);
            let scale = u.hypot() * v.hypot();
            if scale > 0.0 && u.dot(v) < 0.0 && u.cross(v).abs() <= parallel * scale {
                flaws.push(format!(
                    "back-and-forth segment at ({:.4}, {:.4})",
                    b.x, b.y
                ));
            }
        }
    }
    let segments: Vec<(Point, Point)> = lines
        .iter()
        .flat_map(|(points, _)| polyline_segments(points))
        .filter(|(a, b)| a != b)
        .collect();
    let index = SegmentIndex::new(segments.clone());
    let mut seen = std::collections::HashSet::new();
    for (i, &(a, b)) in segments.iter().enumerate() {
        let d = b - a;
        let len = d.hypot();
        if len < DOUBLE_EDGE_MIN_RUN_MM {
            continue;
        }
        let dir = d / len;
        let mut near = Vec::new();
        // Every segment that comes within the cell size of this one.
        let steps = (len / CELL_MM).ceil() as usize;
        for s in 0..=steps {
            let q = a.lerp(b, s as f64 / steps.max(1) as f64);
            let (cx, cy) = (cell(q.x), cell(q.y));
            for x in cx - 1..=cx + 1 {
                for y in cy - 1..=cy + 1 {
                    near.extend(index.cells.get(&(x, y)).into_iter().flatten().copied());
                }
            }
        }
        near.sort_unstable();
        near.dedup();
        for j in near {
            if j == i || !seen.insert((i.min(j), i.max(j))) {
                continue;
            }
            let (c, e) = segments[j];
            let w = e - c;
            let wl = w.hypot();
            if wl < DOUBLE_EDGE_MIN_RUN_MM || dir.cross(w).abs() > parallel * wl {
                continue;
            }
            // The run of `c`-`e` along this segment, and how far it lies
            // off it at the ends of that run.
            let (t0, t1) = ((c - a).dot(dir), (e - a).dot(dir));
            let (lo, hi) = (t0.min(t1).max(0.0), t0.max(t1).min(len));
            if hi - lo < DOUBLE_EDGE_MIN_RUN_MM {
                continue;
            }
            let off = |t: f64| {
                let s = ((t - t0) / (t1 - t0)).clamp(0.0, 1.0);
                (c.lerp(e, s) - a).cross(dir).abs()
            };
            if off(lo).max(off(hi)) <= DOUBLE_EDGE_NEAR_MM {
                let (p, q) = (a + dir * lo, a + dir * hi);
                flaws.push(format!(
                    "double edge from ({:.4}, {:.4}) to ({:.4}, {:.4}), {} way",
                    p.x,
                    p.y,
                    q.x,
                    q.y,
                    if dir.dot(w) > 0.0 {
                        "the same"
                    } else {
                        "the other"
                    }
                ));
            }
        }
    }
    flaws
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::{Circle, Rect, Shape};

    fn poly(points: &[(f64, f64)], closed: bool) -> BezPath {
        let mut p = BezPath::new();
        p.move_to(points[0]);
        for q in &points[1..] {
            p.line_to(*q);
        }
        if closed {
            p.close_path();
        }
        p
    }

    /// The welded ring of Task 20b, exactly as the merged outline cut it:
    /// a 1.7e-6 mm slit from y 20 to 45 at x = 70 (two 90 deg turns, no
    /// reversal), so only the double-edge test finds it.
    #[test]
    fn the_20b_seam_is_a_double_edge() {
        let ring = poly(
            &[
                (20.000000572204584, 69.99999890327453),
                (20.000000572204584, 20.000000572204584),
                (69.99999890327453, 20.000000572204584),
                (69.99999890327453, 45.000000572204584),
                (70.00000057220458, 45.000000572204584),
                (70.00000057220458, 20.000000572204584),
                (119.99999890327453, 20.000000572204584),
                (119.99999890327453, 69.99999890327453),
                (94.99999890327453, 69.99999890327453),
                (94.99999890327453, 94.99999890327453),
                (45.000000572204584, 94.99999890327453),
                (45.000000572204584, 69.99999890327453),
            ],
            true,
        );
        let flaws = outline_flaws(&[ring]);
        assert_eq!(flaws.len(), 1, "{flaws:?}");
        assert!(flaws[0].contains("double edge"), "{flaws:?}");
        assert!(flaws[0].contains("the other way"), "{flaws:?}");
    }

    #[test]
    fn a_there_and_back_line_is_a_flaw() {
        let line = poly(&[(0.0, 0.0), (10.0, 0.0), (4.0, 0.0)], false);
        let flaws = outline_flaws(&[line]);
        assert!(
            flaws.iter().any(|f| f.contains("back-and-forth")),
            "{flaws:?}"
        );
        // A spike of zero area inside a closed ring, too.
        let ring = poly(
            &[
                (0.0, 0.0),
                (10.0, 0.0),
                (10.0, 5.0),
                (10.0, 10.0),
                (10.0, 5.0),
            ],
            true,
        );
        assert!(!outline_flaws(&[ring]).is_empty());
    }

    #[test]
    fn an_edge_cut_twice_is_a_flaw() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0).to_path(0.01);
        let b = Rect::new(10.0, 0.0, 20.0, 10.0).to_path(0.01);
        let flaws = outline_flaws(&[a, b]);
        assert_eq!(flaws.len(), 1, "{flaws:?}");
    }

    #[test]
    fn clean_outlines_have_no_flaws() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0).to_path(0.01);
        let b = Rect::new(10.1, 0.0, 20.0, 10.0).to_path(0.01);
        let c = Circle::new((50.0, 50.0), 5.0).to_path(0.01);
        // A sharp star tip of 15 deg, and a short stub along an edge.
        let tip = poly(&[(30.0, 0.0), (40.0, 1.3), (30.0, 2.6)], true);
        let stub = poly(&[(5.0, 10.005), (5.03, 10.005)], false);
        assert_eq!(outline_flaws(&[a, b, c, tip, stub]), Vec::<String>::new());
    }

    #[test]
    fn a_line_against_itself_is_zero() {
        let a = vec![(Point::new(0.0, 0.0), Point::new(10.0, 0.0))];
        let (x, y) = two_sided(&a, &a);
        assert!(x < 1e-12 && y < 1e-12, "{x} {y}");
    }

    #[test]
    fn both_sides_are_measured() {
        let source = vec![(Point::new(0.0, 0.0), Point::new(10.0, 0.0))];
        // A shorter line, 0.02 off: 0.02 from the source, but the source
        // reaches 2 mm past its end.
        let line = vec![(Point::new(0.0, 0.02), Point::new(8.0, 0.02))];
        let (over, under) = two_sided(&source, &line);
        assert!((over - 0.02).abs() < 1e-12, "{over}");
        assert!((under - (2.0f64.hypot(0.02))).abs() < 1e-9, "{under}");
    }

    #[test]
    fn source_circles_are_flattened_finely() {
        let c = Circle::new((50.0, 50.0), 5.0).to_path(1e-6);
        let segs = source_segments(&[c]);
        for &(a, b) in &segs {
            let mid = a.midpoint(b);
            let r = mid.distance(Point::new(50.0, 50.0));
            assert!((r - 5.0).abs() <= SOURCE_FLATTEN_MM + 1e-6, "{r}");
        }
        // Closed: the last segment ends where the first starts.
        assert!(segs.last().unwrap().1.distance(segs[0].0) < 1e-9);
    }
}
