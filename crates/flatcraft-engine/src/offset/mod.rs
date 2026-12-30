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
//!    with the ends of [`Params::ends`] (when not set: round for Round
//!    corners, square for Sharp). A band is
//!    already the area within `d` of its line, so it joins the grown area
//!    and is not grown again. A line of one point (a dot) becomes a disc of
//!    radius `d` (a square of side `2 d` when the ends are not round); so
//!    does a line shorter than `d` whose ends are set to square or flat,
//!    or it would be a sliver across. A line adds to the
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
//!
//! [`input_of`] reads the input from objects, [`outline`] keeps the last
//! outlines in a cache shared by the whole process, and [`object`] makes
//! the outline object from them.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use flatcraft_core::document::Object;
use flatcraft_core::geometry::{CutPath, Paint};
use flatcraft_core::offset::{Corners, DISTANCE_MM, Ends, Offset, Side};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::core::solver::Solver;
use i_overlay::float::overlay::{FloatOverlay, OverlayOptions};
use i_overlay::mesh::float::outline::offset::OutlineOffset;
use i_overlay::mesh::float::stroke::offset::StrokeOffset;
use i_overlay::mesh::float::style::{LineCap, LineJoin, OutlineStyle, StrokeStyle};
use kurbo::{PathEl, Rect};

use crate::cutgeom::{Contour, for_overlay};

pub mod follow;
pub mod links;
pub mod object;

pub use links::object_is_cut;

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
    /// How lines end; `None`: by the corners, as before 0.5.0.
    pub ends: Option<Ends>,
    pub fill_holes: bool,
}

impl Params {
    pub fn of(o: &Offset) -> Self {
        Self {
            distance_mm: o.distance_mm,
            side: o.side,
            corners: o.corners,
            ends: o.ends,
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

/// The input of an outline around `sources` with `params`, in mat mm: the
/// painted area and the lines of every path of every source, as the cut
/// sees them with the default blade. Hidden and uncut sources count too.
pub fn input_of(sources: &[&Object], params: Params) -> Input {
    let mut area = Vec::new();
    let mut lines = Vec::new();
    for o in sources {
        let placement = o.transform.affine(o.local_bounds);
        for path in o.geometry.iter() {
            let painted =
                crate::cutgeom::painted(path, &o.cut, placement, TOLERANCE_MM, min_width_mm());
            area.extend(painted.area);
            for l in &painted.lines {
                lines.extend(flattened(l));
            }
        }
    }
    Input {
        area,
        lines,
        params,
    }
}

/// True when `path` has a line that is not a closed contour. A closed one
/// without a fill, as in a cut file or a detached outline, is a shape:
/// people want one border around it. A dot counts as a line.
fn is_open(path: &kurbo::BezPath) -> bool {
    flattened(path)
        .iter()
        .any(|l| !l.closed || l.points.len() < 3)
}

/// True when an outline of `sources` finds no area and at least one open
/// line: they get a thickness instead of a border. It stops at the first path with an area.
pub fn only_lines(sources: &[&Object]) -> bool {
    let mut lines = false;
    for o in sources {
        // Pen strokes are lines, also a ring such as an "o".
        if o.handwriting.is_some() {
            lines = true;
            continue;
        }
        let placement = o.transform.affine(o.local_bounds);
        for path in o.geometry.iter() {
            let painted =
                crate::cutgeom::painted(path, &o.cut, placement, TOLERANCE_MM, min_width_mm());
            if !painted.area.is_empty() {
                return false;
            }
            lines = lines || painted.lines.iter().any(is_open);
        }
    }
    lines
}

/// True when an outline of `sources` finds an open line. It looks only at the
/// paths without a fill: a filled one gives a line only where it is a
/// sliver, and finding those takes long.
pub fn has_lines(sources: &[&Object]) -> bool {
    sources.iter().any(|o| {
        if o.handwriting.is_some() {
            return true;
        }
        let placement = o.transform.affine(o.local_bounds);
        o.geometry
            .iter()
            .filter(|p| p.paint.fill.is_none())
            .any(|p| {
                crate::cutgeom::painted(p, &o.cut, placement, TOLERANCE_MM, min_width_mm())
                    .lines
                    .iter()
                    .any(is_open)
            })
    })
}

/// The subpaths of `path` flattened within `TOL/4`. A subpath is closed
/// when it closes, or when its ends meet within the cut's close tolerance.
fn flattened(path: &kurbo::BezPath) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    let finish = |out: &mut Vec<Line>| {
        if let Some(l) = out.last_mut()
            && !l.closed
            && l.points.len() > 1
            && let (Some(a), Some(b)) = (l.points.first(), l.points.last())
        {
            l.closed = (a[0] - b[0]).hypot(a[1] - b[1]) < crate::cutgeom::CLOSE_TOLERANCE_MM;
        }
    };
    flatcraft_path::flatten::lines(path, TOLERANCE_MM / 4.0, |el| match el {
        PathEl::MoveTo(p) => {
            finish(&mut out);
            out.push(Line {
                points: vec![[p.x, p.y]],
                closed: false,
            });
        }
        PathEl::LineTo(p) => {
            if let Some(l) = out.last_mut() {
                l.points.push([p.x, p.y]);
            }
        }
        PathEl::ClosePath => {
            if let Some(l) = out.last_mut() {
                l.closed = true;
            }
        }
        // `flatten` only gives moves, lines and closes.
        PathEl::QuadTo(..) | PathEl::CurveTo(..) => {}
    });
    finish(&mut out);
    out
}

/// How many outlines the cache keeps.
const CACHE_LEN: usize = 16;

/// The last outlines, the newest first: a hash of the input, the input and
/// its outline. Shared by every session in the process, so a scratch
/// session off the lock and the document find each other's outlines.
type Cache = VecDeque<(u64, Arc<Input>, Arc<Outline>)>;
static CACHE: Mutex<Cache> = Mutex::new(VecDeque::new());

/// The outline of `input`: from the cache when an equal input was computed
/// lately, else computed and kept. The lock is not held while computing.
pub fn outline(input: &Input) -> Arc<Outline> {
    let key = hash_of(input);
    if let Some(found) = take_hit(
        &mut CACHE.lock().unwrap_or_else(|e| e.into_inner()),
        key,
        input,
    ) {
        return found;
    }
    let computed = Arc::new(compute(input));
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    // Another thread may have computed the same outline meanwhile.
    if let Some(found) = take_hit(&mut cache, key, input) {
        return found;
    }
    cache.push_front((key, Arc::new(input.clone()), computed.clone()));
    cache.truncate(CACHE_LEN);
    computed
}

/// The outline of `input` in `cache`, moved to the front.
fn take_hit(cache: &mut Cache, key: u64, input: &Input) -> Option<Arc<Outline>> {
    let k = cache
        .iter()
        .position(|(h, i, _)| *h == key && **i == *input)?;
    let hit = cache.remove(k)?;
    let found = hit.2.clone();
    cache.push_front(hit);
    Some(found)
}

/// A hash of every number of `input` (their bits) and its settings.
fn hash_of(input: &Input) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let point = |h: &mut std::collections::hash_map::DefaultHasher, p: &[f64; 2]| {
        p[0].to_bits().hash(h);
        p[1].to_bits().hash(h);
    };
    input.area.len().hash(&mut h);
    for c in &input.area {
        c.len().hash(&mut h);
        c.iter().for_each(|p| point(&mut h, p));
    }
    input.lines.len().hash(&mut h);
    for l in &input.lines {
        l.closed.hash(&mut h);
        l.points.len().hash(&mut h);
        l.points.iter().for_each(|p| point(&mut h, p));
    }
    let p = input.params;
    p.distance_mm.to_bits().hash(&mut h);
    p.side.key().hash(&mut h);
    p.corners.key().hash(&mut h);
    p.ends.map(Ends::key).hash(&mut h);
    p.fill_holes.hash(&mut h);
    h.finish()
}

/// The source name of an outline object.
pub const SOURCE_NAME: &str = "offset.svg";

/// The rings of `o` as cut paths: one closed polyline each, unpainted, with
/// no colour and no label.
pub fn paths_of(o: &Outline) -> Vec<CutPath> {
    o.rings
        .iter()
        .map(|ring| {
            let mut path = kurbo::BezPath::new();
            for (k, p) in ring.iter().enumerate() {
                let p = (p[0], p[1]);
                if k == 0 {
                    path.move_to(p);
                } else {
                    path.line_to(p);
                }
            }
            path.close_path();
            CutPath {
                path,
                color: None,
                label: None,
                paint: Paint {
                    fill: None,
                    stroke: None,
                },
            }
        })
        .collect()
}

/// The source bytes of an outline object: an SVG page around the outline
/// with one path per ring, drawn with a 0.1 mm hairline (as the test
/// patterns are), so the importer keeps the paths. The viewBox starts at
/// the outline's box: an import gives the rings moved by minus its
/// origin, on a page frame from (0, 0) (see [`object::rebase`]). An empty
/// outline is a 1 mm page without paths. The same outline gives the same
/// bytes.
pub fn cache_svg(o: &Outline) -> String {
    let mut svg = String::new();
    let (x0, y0, w, h) = match o.bounds() {
        Some(b) => (b.x0, b.y0, b.width(), b.height()),
        None => (0.0, 0.0, 1.0, 1.0),
    };
    let (x0, y0, w, h) = (num(x0), num(y0), num(w), num(h));
    let _ = write!(
        svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="{x0} {y0} {w} {h}" fill="none" stroke="#000000" stroke-width="0.1">"##
    );
    for ring in &o.rings {
        svg.push_str(r#"<path d=""#);
        for (k, p) in ring.iter().enumerate() {
            let op = if k == 0 { "M" } else { " L" };
            let _ = write!(svg, "{op} {} {}", num(p[0]), num(p[1]));
        }
        svg.push_str(r#" Z"/>"#);
    }
    svg.push_str("</svg>");
    svg
}

/// A number for the cache SVG: 6 decimals, no trailing zeros, never `-0`.
pub(crate) fn num(v: f64) -> String {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() {
        "0".into()
    } else {
        s.into()
    }
}

/// A shape: its outer contour first, then its holes.
pub(crate) type Shape = Vec<Contour>;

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
        grown.extend(line_areas(&input.lines, &p));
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
fn line_areas(lines: &[Line], p: &Params) -> Vec<Contour> {
    let d = p.distance_mm;
    let ends = p.ends.unwrap_or(match p.corners {
        Corners::Round => Ends::Round,
        Corners::Sharp => Ends::Square,
    });
    // Only when the ends are set, so an older outline keeps its rings.
    let short_is_a_dot = matches!(p.ends, Some(Ends::Square | Ends::Flat));
    let mut out = Vec::new();
    // Repeated points say nothing; a line left with one point is a dot.
    // The short lines that are dots keep their direction.
    let mut dots: Vec<([f64; 2], [f64; 2])> = Vec::new();
    let lines: Vec<(Contour, bool)> = lines
        .iter()
        .map(|l| {
            let mut points = l.points.clone();
            points.dedup();
            if l.closed && points.len() > 1 && points.first() == points.last() {
                points.pop();
            }
            if short_is_a_dot && !l.closed && points.len() > 1 && length(&points) < d {
                dots.push(along(&points));
                points.clear();
            }
            (points, l.closed)
        })
        .collect();
    out.extend(
        lines
            .iter()
            .filter(|(points, _)| points.len() == 1)
            .map(|(points, _)| dot(points[0], d, ends, [1.0, 0.0])),
    );
    out.extend(dots.iter().map(|(u, c)| dot(*c, d, ends, *u)));
    for closed in [false, true] {
        let paths: Vec<&Contour> = lines
            .iter()
            .filter(|(points, c)| *c == closed && points.len() >= 2)
            .map(|(points, _)| points)
            .collect();
        if paths.is_empty() {
            continue;
        }
        let cap = match ends {
            Ends::Round => LineCap::Round(round_step(d)),
            Ends::Square => LineCap::Square,
            Ends::Flat => LineCap::Butt,
        };
        let join = match p.corners {
            Corners::Round => LineJoin::Round(round_step(d)),
            Corners::Sharp => LineJoin::Miter(miter_angle()),
        };
        let style = StrokeStyle::new(2.0 * d)
            .start_cap(cap.clone())
            .end_cap(cap)
            .line_join(join);
        let paths: Vec<Contour> = paths.into_iter().cloned().collect();
        let paths = for_overlay(&paths).into_owned();
        out.extend(paths.stroke_as::<i64>(style, closed).into_iter().flatten());
    }
    out
}

/// The length of an open line, in mm.
fn length(points: &Contour) -> f64 {
    points
        .windows(2)
        .map(|w| (w[0][0] - w[1][0]).hypot(w[0][1] - w[1][1]))
        .sum()
}

/// The direction of a short open line, from its first to its last point,
/// and the middle of the box around it that lies along that direction. So
/// the dot of a turned line is the turned dot.
fn along(points: &Contour) -> ([f64; 2], [f64; 2]) {
    let (a, b) = (points[0], points[points.len() - 1]);
    let len = (b[0] - a[0]).hypot(b[1] - a[1]);
    let u = if len > 0.0 {
        [(b[0] - a[0]) / len, (b[1] - a[1]) / len]
    } else {
        [1.0, 0.0]
    };
    let mid = |axis: [f64; 2]| {
        let at = points.iter().map(|p| p[0] * axis[0] + p[1] * axis[1]);
        let (lo, hi) = at.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(v), hi.max(v))
        });
        (lo + hi) / 2.0
    };
    let (m, n) = (mid(u), mid([-u[1], u[0]]));
    (u, [m * u[0] - n * u[1], m * u[1] + n * u[0]])
}

/// The dot at `c`: a disc of radius `d` with its points on the circle,
/// `round_step(d)` apart, for round ends, else a square of side `2 d`
/// along the direction `u`.
/// Counter-clockwise, like the outer contours i_overlay gives.
fn dot(c: [f64; 2], d: f64, ends: Ends, u: [f64; 2]) -> Contour {
    match ends {
        Ends::Square | Ends::Flat => [(-d, -d), (d, -d), (d, d), (-d, d)]
            .map(|(x, y)| [c[0] + x * u[0] - y * u[1], c[1] + x * u[1] + y * u[0]])
            .to_vec(),
        Ends::Round => {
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
pub(crate) fn overlay(subj: &[Contour], clip: &[Contour], rule: OverlayRule) -> Vec<Shape> {
    let (subj, clip) = (&*for_overlay(subj), &*for_overlay(clip));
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
