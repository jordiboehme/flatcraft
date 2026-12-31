//! Stage 1 and 4: flatten curves to lines and drop collinear points.

use kurbo::{BezPath, CubicBez, ParamCurve as _, PathEl, PathSeg, Point, QuadBez};

/// Flatten all curves to lines. The output has only MoveTo, LineTo and ClosePath.
pub fn flatten(p: &BezPath, tol: f64) -> BezPath {
    let mut out = BezPath::new();
    lines(p.iter(), tol, |el| out.push(el));
    out
}

/// `kurbo::flatten`, the same to the last bit, but every point of a finite
/// path is finite. All of FlatCraft flattens with this one.
///
/// kurbo makes parabolas of a curve. One that is straight to the last bits, as
/// in the middle of an even "S", gives it a zero to divide by, and the point
/// there is no number. Such a curve is divided evenly instead, finely enough
/// for `tol` everywhere. So is one that is farther out than any drawing, into
/// [`MOST_LINES`] at most.
pub fn lines(path: impl IntoIterator<Item = PathEl>, tol: f64, mut callback: impl FnMut(PathEl)) {
    let mut last: Option<Point> = None;
    let mut flat: Vec<Point> = Vec::new();
    for el in path {
        let (end, seg) = match (el, last) {
            (PathEl::MoveTo(p) | PathEl::LineTo(p), _) => (Some(p), None),
            (PathEl::ClosePath, _) => (None, None),
            (PathEl::QuadTo(a, b), Some(p)) => {
                (Some(b), Some(PathSeg::Quad(QuadBez::new(p, a, b))))
            }
            (PathEl::CurveTo(a, b, c), Some(p)) => {
                (Some(c), Some(PathSeg::Cubic(CubicBez::new(p, a, b, c))))
            }
            // As kurbo has it: a curve that begins nowhere is left out.
            (PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p), None) => {
                last = Some(p);
                continue;
            }
        };
        let start = std::mem::replace(&mut last, end);
        let (Some(seg), Some(start)) = (seg, start) else {
            callback(el);
            continue;
        };
        flat.clear();
        // Only a damaged file has such a curve. kurbo would never end.
        let sensible = even_steps(&seg, tol) < MOST_LINES;
        let endless = seg.is_finite() && !sensible;
        if !endless {
            kurbo::flatten([PathEl::MoveTo(start), el], tol, |el| {
                if let PathEl::LineTo(p) = el {
                    flat.push(p);
                }
            });
        }
        if endless || flat.iter().any(|p| !p.is_finite()) && seg.is_finite() {
            divided(seg, tol, &mut flat);
        }
        for p in &flat {
            callback(PathEl::LineTo(*p));
        }
    }
}

/// The most lines [`divided`] makes of one curve.
const MOST_LINES: f64 = 65536.0;

/// How many even steps divide `curve` finely enough for `tol`. A step of `h` is
/// off by at most `h * h / 8` of the second derivative.
fn even_steps(curve: &PathSeg, tol: f64) -> f64 {
    let bend = |a: Point, b: Point, c: Point| ((a - b) + (c - b)).hypot();
    let most = match curve {
        PathSeg::Line(_) => 0.0,
        PathSeg::Quad(q) => 2.0 * bend(q.p0, q.p1, q.p2),
        PathSeg::Cubic(c) => 6.0 * bend(c.p0, c.p1, c.p2).max(bend(c.p1, c.p2, c.p3)),
    };
    (most / (8.0 * tol)).sqrt().ceil()
}

/// The points after the first of `curve` in even steps.
fn divided(curve: PathSeg, tol: f64, out: &mut Vec<Point>) {
    let n = even_steps(&curve, tol).clamp(1.0, MOST_LINES);
    out.clear();
    out.extend((1..n as usize).map(|i| curve.eval(i as f64 / n)));
    out.push(curve.end());
}

/// Douglas-Peucker simplification: drop points that lie within `tol` of the
/// segment between the points kept around them. The first and last point are
/// always kept, and every dropped point stays within `tol` of the result, so
/// there is no drift on gentle curves. A spike is never dropped.
pub fn merge_collinear(points: &[Point], tol: f64) -> Vec<Point> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0, points.len() - 1)];
    while let Some((lo, hi)) = stack.pop() {
        let far = (lo + 1..hi)
            .map(|i| (i, segment_distance(points[lo], points[hi], points[i])))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((i, d)) = far
            && d >= tol
        {
            keep[i] = true;
            stack.push((lo, i));
            stack.push((i, hi));
        }
    }
    points
        .iter()
        .zip(keep)
        .filter_map(|(p, k)| k.then_some(*p))
        .collect()
}

/// Distance from `p` to the segment `a`-`b`.
fn segment_distance(a: Point, b: Point, p: Point) -> f64 {
    let ab = b - a;
    let len_sq = ab.hypot2();
    if len_sq == 0.0 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::{Circle, ParamCurveNearest, Shape};

    #[test]
    fn flatten_circle_within_tolerance() {
        let tol = 0.01;
        let circle = Circle::new((50.0, 50.0), 10.0).to_path(0.001);
        let flat = flatten(&circle, tol);
        let mut pts = vec![];
        for el in flat.elements() {
            match el {
                PathEl::MoveTo(p) | PathEl::LineTo(p) => pts.push(*p),
                PathEl::ClosePath => pts.push(pts[0]),
                other => panic!("curve left in flattened path: {other:?}"),
            }
        }
        assert!(pts.len() > 8);
        let c = Point::new(50.0, 50.0);
        for w in pts.windows(2) {
            let r = c.distance(w[0]);
            assert!((r - 10.0).abs() <= tol + 1e-9, "vertex radius {r}");
            let r = c.distance(w[0].midpoint(w[1]));
            assert!((r - 10.0).abs() <= tol + 1e-9, "midpoint radius {r}");
        }
    }

    #[test]
    fn a_curve_of_no_sensible_size_ends() {
        for d in [
            "M0,0 C1e30,1e30 1e30,0 20,20",
            "M0,0 Q1e300,1e300 20,20",
            "M-1e308,0 C1e308,1e308 -1e308,1e308 1e308,0",
        ] {
            let path = BezPath::from_svg(d).unwrap();
            let flat = flatten(&path, 0.001);
            assert!(flat.elements().len() <= MOST_LINES as usize + 1, "{d}");
            assert_eq!(
                flat.elements().last().and_then(PathEl::end_point),
                path.elements().last().and_then(PathEl::end_point),
                "{d}"
            );
        }
    }

    /// A curve whose middle is straight to the last bits: kurbo gives a point
    /// that is no number, here at a tolerance of 0.005. And the drawing it comes
    /// from.
    #[test]
    fn a_curve_that_is_straight_in_its_middle_stays_finite_and_exact() {
        let mut even = BezPath::new();
        even.move_to((11.033734822273257, 1.3557800227109098));
        even.curve_to(
            (0.0, 12.389514844984166),
            (0.0, -9.677954799562343),
            (-11.033734822273253, 1.3557800227109098),
        );
        let d = "M0 11.033735610575695C22.06747122115139 -6.620241366345417 0 22.06747122115139 22.06747122115139 11.033735610575695C11.033735610575695 22.06747122115139 11.033735610575695 0 0 11.033735610575695Z";
        for (n, path) in [even, BezPath::from_svg(d).unwrap()].iter().enumerate() {
            for tol in [0.0025, 0.005, 0.01, 0.1] {
                let flat = flatten(path, tol);
                let finite = |el: &PathEl| el.end_point().is_none_or(|p| p.is_finite());
                assert!(flat.elements().iter().all(finite), "{n} {tol}");
                // kurbo aims at the tolerance and does not promise it.
                let chords: Vec<_> = flat.segments().collect();
                for seg in path.segments() {
                    for i in 0..=400 {
                        let p = seg.eval(f64::from(i) / 400.0);
                        let off = chords.iter().map(|c| c.nearest(p, 1e-9).distance_sq);
                        let off = off.fold(f64::MAX, f64::min).sqrt();
                        assert!(off <= tol * 2.0, "{off} at {n} {tol}");
                    }
                }
            }
        }
    }

    /// Any other path is what kurbo makes of it.
    #[test]
    fn it_flattens_as_kurbo_does() {
        let d = "M0 0C10 -8 25 9 20 20Q3 31 0 12L4 4ZM5 5Q9 9 5 9Z M1 1Q2 2 3 1C4 0 5 0 6 1";
        let path = BezPath::from_svg(d).unwrap();
        for tol in [0.0025, 0.01, 0.3] {
            let mut theirs = Vec::new();
            kurbo::flatten(path.iter(), tol, |el| theirs.push(el));
            assert_eq!(flatten(&path, tol).elements(), theirs);
        }
    }

    #[test]
    fn merge_collinear_reduces_line() {
        let pts: Vec<Point> = (0..100).map(|i| Point::new(i as f64, 0.0)).collect();
        let m = merge_collinear(&pts, 0.001);
        assert_eq!(m, vec![Point::new(0.0, 0.0), Point::new(99.0, 0.0)]);
    }

    #[test]
    fn merge_collinear_keeps_corners_and_ring_ends() {
        let ring = vec![
            Point::new(0.0, 0.0),
            Point::new(5.0, 0.0),
            Point::new(10.0, 0.0),
            Point::new(10.0, 10.0),
            Point::new(0.0, 10.0),
            Point::new(0.0, 0.0),
        ];
        let m = merge_collinear(&ring, 0.001);
        assert_eq!(m.len(), 5);
        assert_eq!(m.first(), m.last());
    }

    #[test]
    fn merge_collinear_does_not_drift_on_curves() {
        let tol = 0.01;
        let pts: Vec<Point> = (0..=200)
            .map(|i| {
                let a = i as f64 * 0.005;
                Point::new(10.0 * a.cos(), 10.0 * a.sin())
            })
            .collect();
        let m = merge_collinear(&pts, tol);
        assert!(m.len() < pts.len());
        // every dropped point stays near the simplified polyline
        for p in &pts {
            let d = m
                .windows(2)
                .map(|w| {
                    kurbo::Line::new(w[0], w[1])
                        .nearest(*p, 1e-9)
                        .distance_sq
                        .sqrt()
                })
                .fold(f64::MAX, f64::min);
            assert!(d <= tol + 1e-9, "drifted {d}");
        }
    }

    #[test]
    fn merge_collinear_keeps_spikes() {
        let pts = vec![
            Point::new(0.0, 0.0),
            Point::new(10.0, 0.0),
            Point::new(5.0, 0.0),
        ];
        assert_eq!(merge_collinear(&pts, 0.01), pts);
    }
}
