//! The geometry of a linked outline: an area and some lines in mat mm, and
//! the closed rings of the outline at a distance around them.
//!
//! The steps of [`compute`]:
//!
//! 1. The area is united (non-zero). With Fill holes on, only the outer
//!    contour of each shape is kept.
//! 2. Offset: Outside grows the area by `d`, Inside shrinks it by `d`,
//!    Both is the grown area minus the shrunk one.
//! 3. Lines: for Outside and Both each line becomes a band of width `2 d`
//!    (round caps for Round corners, square caps for Sharp). A band is
//!    already the area within `d` of its line, so it joins the grown area
//!    and is not grown again. A line of one point (a dot) becomes a disc of
//!    radius `d` (a square of side `2 d` for Sharp). A line adds to the
//!    outside only: for Inside it adds nothing, and the inner ring of Both
//!    is the shrunk area alone.
//! 4. The grown area and the bands are united again, so islands that now
//!    touch merge. With Fill holes on, only outer contours stay here too:
//!    a gap that merging islands close (a ring of dots) is filled, as a
//!    sticker wants it.
//! 5. Inside, and the inner ring of Both, can make parts vanish: a shape
//!    of step 1 with nothing of the shrunk area in it is a lost part.
//! 6. Rings with fewer than 3 points or an area below `TOL²` are dropped.
//!    Each ring starts at its smallest point, and the rings are sorted, so
//!    the same input gives the same rings whatever its order.
//!
//! Speed: a smooth 5 000-point shape takes a few milliseconds, but a star
//! of 2 500 needles that all merge takes about 250 ms in release, because
//! i_overlay builds a round join at every corner and unites all the
//! overlapping pieces.
//!
//! All offsets and booleans use i_overlay's Integer math with `i64`, so
//! the result is the same on every platform.
//!
//! Tolerance: the input is flattened within `TOL/4`, arcs stay within
//! `TOL/2` of the true circle, and the booleans clean up to `TOL`: about
//! `1.75 TOL` (0.0175 mm) at worst, below the 0.05 mm plotter step. The
//! round arc step `sqrt(0.04 / d)` keeps the chord error `d θ² / 8` at
//! `TOL/2`; its lower clamp is only reached past 40 mm, the end of the
//! distance range. Sharp corners keep interior angles down to
//! `2 asin(1/4)` (the SVG miter limit 4); sharper ones are cut off flat.

use flatcraft_core::offset::{Corners, DISTANCE_MM, Offset, Side};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::core::solver::Solver;
use i_overlay::float::overlay::{FloatOverlay, OverlayOptions};
use i_overlay::mesh::float::outline::offset::OutlineOffset;
use i_overlay::mesh::float::stroke::offset::StrokeOffset;
use i_overlay::mesh::float::style::{LineCap, LineJoin, OutlineStyle, StrokeStyle};
use kurbo::Rect;

use crate::cutgeom::Contour;

/// The flatten and cleaning tolerance of the outline, in mm.
pub const TOLERANCE_MM: f64 = flatcraft_path::plan::DEFAULT_TOLERANCE_MM;

/// The narrowest feature of the default blade, in mm: what the input area
/// is built with, so the outline never depends on the job's blade.
pub fn min_width_mm() -> f64 {
    crate::cutgeom::Knife::default().min_width_mm
}

/// The arc step (segment length over radius) of round corners and caps at
/// `distance_mm`: the chord error stays at `TOL/2`, held in
/// `0.01 π..=0.25 π`.
pub fn round_step(distance_mm: f64) -> f64 {
    use std::f64::consts::PI;
    (0.04 / distance_mm).sqrt().clamp(0.01 * PI, 0.25 * PI)
}

/// The smallest interior angle a sharp corner keeps, in radians: the SVG
/// miter limit 4, so a spike is at most 4 times the distance long.
pub fn miter_angle() -> f64 {
    2.0 * 0.25f64.asin()
}

/// The settings of one outline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    pub distance_mm: f64,
    pub side: Side,
    pub corners: Corners,
    pub fill_holes: bool,
}

impl Params {
    pub fn of(o: &Offset) -> Self {
        Self {
            distance_mm: o.distance_mm,
            side: o.side,
            corners: o.corners,
            fill_holes: o.fill_holes,
        }
    }
}

/// A line in mat mm: an open path, a centre-line stroke or an unfilled
/// path, as the cut area gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub points: Vec<[f64; 2]>,
    pub closed: bool,
}

/// What an outline is made from, in mat mm. `area` is read with the
/// non-zero rule.
#[derive(Debug, Clone, PartialEq)]
pub struct Input {
    pub area: Vec<Contour>,
    pub lines: Vec<Line>,
    pub params: Params,
}

/// The closed rings of an outline, in mat mm, and how many parts of the
/// input have no inside outline.
#[derive(Debug, Clone, PartialEq)]
pub struct Outline {
    pub rings: Vec<Contour>,
    pub parts_lost: usize,
}

impl Outline {
    pub fn is_empty(&self) -> bool {
        self.rings.is_empty()
    }

    /// The box around every ring; `None` without rings.
    pub fn bounds(&self) -> Option<Rect> {
        let mut points = self.rings.iter().flatten();
        let first = points.next()?;
        let start = Rect::new(first[0], first[1], first[0], first[1]);
        Some(points.fold(start, |r, p| {
            Rect::new(
                r.x0.min(p[0]),
                r.y0.min(p[1]),
                r.x1.max(p[0]),
                r.y1.max(p[1]),
            )
        }))
    }
}

/// A shape: its outer contour first, then its holes.
type Shape = Vec<Contour>;

/// The outline of `input`, computed afresh.
pub fn compute(input: &Input) -> Outline {
    let p = input.params;
    let d = p.distance_mm;
    debug_assert!(DISTANCE_MM.contains(&d), "distance {d} out of range");
    let shapes = holes_filled(
        overlay(&input.area, &[], OverlayRule::Subject),
        p.fill_holes,
    );
    let join = match p.corners {
        Corners::Round => LineJoin::Round(round_step(d)),
        Corners::Sharp => LineJoin::Miter(miter_angle()),
    };
    let offset = |by: f64| -> Vec<Contour> {
        if shapes.is_empty() {
            return Vec::new();
        }
        let style = OutlineStyle::new(by).line_join(join.clone());
        shapes
            .outline_as::<i64>(&style)
            .into_iter()
            .flatten()
            .collect()
    };
    // A line's band is already the area within `d` of it, so it joins the
    // grown area and is not grown again.
    let grown = || {
        let mut grown = offset(d);
        grown.extend(line_areas(&input.lines, d, p.corners));
        holes_filled(overlay(&grown, &[], OverlayRule::Subject), p.fill_holes)
    };
    let shrunk = || overlay(&offset(-d), &[], OverlayRule::Subject);
    let (result, parts_lost) = match p.side {
        Side::Outside => (grown(), 0),
        Side::Inside => {
            let inner = shrunk();
            let lost = lost(&shapes, &inner);
            (inner, lost)
        }
        Side::Both => {
            let outer: Vec<Contour> = grown().into_iter().flatten().collect();
            let inner = shrunk();
            let lost = lost(&shapes, &inner);
            let inner: Vec<Contour> = inner.into_iter().flatten().collect();
            (overlay(&outer, &inner, OverlayRule::Difference), lost)
        }
    };
    Outline {
        rings: rings(result),
        parts_lost,
    }
}

/// `shapes` with only their outer contours when `fill_holes`.
fn holes_filled(mut shapes: Vec<Shape>, fill_holes: bool) -> Vec<Shape> {
    if fill_holes {
        for s in &mut shapes {
            s.truncate(1);
        }
    }
    shapes
}

/// The lines as areas of width `2 d`: one stroke for the open lines, one
/// for the closed ones.
fn line_areas(lines: &[Line], d: f64, corners: Corners) -> Vec<Contour> {
    let mut out = Vec::new();
    // Repeated points say nothing; a line left with one point is a dot.
    let lines: Vec<(Contour, bool)> = lines
        .iter()
        .map(|l| {
            let mut points = l.points.clone();
            points.dedup();
            if l.closed && points.len() > 1 && points.first() == points.last() {
                points.pop();
            }
            (points, l.closed)
        })
        .collect();
    out.extend(
        lines
            .iter()
            .filter(|(points, _)| points.len() == 1)
            .map(|(points, _)| dot(points[0], d, corners)),
    );
    for closed in [false, true] {
        let paths: Vec<&Contour> = lines
            .iter()
            .filter(|(points, c)| *c == closed && points.len() >= 2)
            .map(|(points, _)| points)
            .collect();
        if paths.is_empty() {
            continue;
        }
        let (cap, join) = match corners {
            Corners::Round => (
                LineCap::Round(round_step(d)),
                LineJoin::Round(round_step(d)),
            ),
            Corners::Sharp => (LineCap::Square, LineJoin::Miter(miter_angle())),
        };
        let style = StrokeStyle::new(2.0 * d)
            .start_cap(cap.clone())
            .end_cap(cap)
            .line_join(join);
        let paths: Vec<Contour> = paths.into_iter().cloned().collect();
        out.extend(paths.stroke_as::<i64>(style, closed).into_iter().flatten());
    }
    out
}

/// The area within `d` of the point `c`: a disc with its points on the
/// circle, `round_step(d)` apart, or a square of side `2 d` for Sharp.
/// Counter-clockwise, like the outer contours i_overlay gives.
fn dot(c: [f64; 2], d: f64, corners: Corners) -> Contour {
    match corners {
        Corners::Sharp => vec![
            [c[0] - d, c[1] - d],
            [c[0] + d, c[1] - d],
            [c[0] + d, c[1] + d],
            [c[0] - d, c[1] + d],
        ],
        Corners::Round => {
            let n = (std::f64::consts::TAU / round_step(d)).ceil() as usize;
            (0..n)
                .map(|k| {
                    let a = k as f64 / n as f64 * std::f64::consts::TAU;
                    [c[0] + d * a.cos(), c[1] + d * a.sin()]
                })
                .collect()
        }
    }
}

/// The shapes of `subj` and `clip` under `rule` (non-zero), with slivers
/// below `TOL²` dropped.
fn overlay(subj: &[Contour], clip: &[Contour], rule: OverlayRule) -> Vec<Shape> {
    if subj.is_empty() {
        return Vec::new();
    }
    let mut options = OverlayOptions::<f64, i64>::default();
    options.min_output_area = TOLERANCE_MM * TOLERANCE_MM;
    FloatOverlay::<[f64; 2], i64>::from_subj_and_clip_custom(subj, clip, options, Solver::default())
        .overlay(rule, FillRule::NonZero)
}

/// How many of `shapes` have no part of `inner` (their inside offset) in
/// them. Every shape of `inner` lies inside one shape of `shapes`, so one
/// point of its outer contour tells which.
fn lost(shapes: &[Shape], inner: &[Shape]) -> usize {
    let points: Vec<[f64; 2]> = inner
        .iter()
        .filter_map(|s| s.first().and_then(|c| c.first()).copied())
        .collect();
    shapes
        .iter()
        .filter(|s| !points.iter().any(|&p| in_shape(s, p)))
        .count()
}

/// True when `p` lies in `shape`: inside its outer contour and outside
/// its holes (even-odd over all its contours).
fn in_shape(shape: &Shape, p: [f64; 2]) -> bool {
    shape.iter().filter(|c| crosses(c, p)).count() % 2 == 1
}

/// True when a ray from `p` towards +x crosses `contour` an odd number of
/// times.
fn crosses(contour: &Contour, p: [f64; 2]) -> bool {
    let mut inside = false;
    let n = contour.len();
    for k in 0..n {
        let (a, b) = (contour[k], contour[(k + n - 1) % n]);
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x = a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
            if p[0] < x {
                inside = !inside;
            }
        }
    }
    inside
}

/// The rings of `shapes`, cleaned and in a fixed order: each ring starts at
/// its smallest point (x, then y), and the rings are sorted by that point,
/// then by their number of points, then by all their points.
fn rings(shapes: Vec<Shape>) -> Vec<Contour> {
    let min_area = TOLERANCE_MM * TOLERANCE_MM;
    let cmp_point = |a: &[f64; 2], b: &[f64; 2]| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1]));
    let mut rings: Vec<Contour> = shapes
        .into_iter()
        .flatten()
        .filter(|c| c.len() >= 3 && area(c).abs() >= min_area)
        .map(|mut c| {
            let start = (0..c.len())
                .min_by(|&i, &j| cmp_point(&c[i], &c[j]))
                .unwrap_or(0);
            c.rotate_left(start);
            c
        })
        .collect();
    rings.sort_by(|a, b| {
        cmp_point(&a[0], &b[0])
            .then(a.len().cmp(&b.len()))
            .then_with(|| {
                a.iter()
                    .zip(b)
                    .map(|(p, q)| cmp_point(p, q))
                    .find(|o| o.is_ne())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });
    rings
}

/// The signed area of `contour` (shoelace).
fn area(contour: &Contour) -> f64 {
    let n = contour.len();
    (0..n)
        .map(|k| {
            let (a, b) = (contour[k], contour[(k + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f64>()
        / 2.0
}
