//! The outline of a stroke is measured against the stroke itself: all that is
//! within half the width of its line. kurbo makes these outlines, and another
//! version of it makes other points. Where the points lie does not matter
//! here, only how far they are off.

use flatcraft_core::document::{CutMode, CutOptions, StrokeMode};
use flatcraft_core::geometry::{Cap, CutPath, Join, Paint, StrokeInfo};
use flatcraft_engine::cutgeom::cut_path;
use kurbo::{
    Affine, BezPath, ParamCurve as _, ParamCurveDeriv as _, ParamCurveNearest as _, PathSeg, Point,
    Rect, Shape as _, Vec2,
};

/// The tolerance every cut is made with, mm.
const TOLERANCE_MM: f64 = 0.01;

const WIDTHS_MM: [f64; 7] = [0.1, 0.3, 1.0, 2.0, 5.0, 12.0, 25.0];

/// Curves that are hard for a stroke: narrow turns, cusps, loops, a line that
/// goes back along itself, circles smaller than the stroke is wide.
const LINES: [(&str, &str); 25] = [
    // It turns at one end of a curve. From a sample project.
    (
        "comet",
        "M74.943,82.833 \
         C75.254,82.68 75.549,82.489 75.874,82.368 \
         C76.081,82.29 75.878,82.339 76.124,82.27 \
         C76.412,82.19 76.724,82.205 77.002,82.313",
    ),
    // kurbo flattens the first two to nothing.
    ("straight out and back", "M70,80 Q90,80 70,80"),
    ("straight and back a bit", "M70,75 Q90,85 75,77.5"),
    ("out and nearly back", "M70,80 Q90,80 70,80.001"),
    ("quad hairpin", "M70,80 Q90,80.2 70,80.4"),
    (
        "circle 0.01",
        "M79.99,80 A0.01,0.01 0 1 1 80.01,80 A0.01,0.01 0 1 1 79.99,80 Z",
    ),
    (
        "circle 0.02",
        "M79.98,80 A0.02,0.02 0 1 1 80.02,80 A0.02,0.02 0 1 1 79.98,80 Z",
    ),
    (
        "circle 0.05",
        "M79.95,80 A0.05,0.05 0 1 1 80.05,80 A0.05,0.05 0 1 1 79.95,80 Z",
    ),
    (
        "5 corners",
        "M80.02,80 L80.00618,80.019021 L79.98382,80.011756 L79.98382,79.988244 L80.00618,79.980979 Z",
    ),
    ("tight turn", "M80,80 C79.9,80 90,80.5 90,80"),
    ("eight", "M80,80 C85,70 95,90 100,80 C95,70 85,90 80,80 Z"),
    (
        "circle 0.15",
        "M79.85,80 A0.15,0.15 0 1 1 80.15,80 A0.15,0.15 0 1 1 79.85,80 Z",
    ),
    (
        "circle 0.5",
        "M79.5,80 A0.5,0.5 0 1 1 80.5,80 A0.5,0.5 0 1 1 79.5,80 Z",
    ),
    ("circle 2", "M78,80 A2,2 0 1 1 82,80 A2,2 0 1 1 78,80 Z"),
    ("circle 5", "M75,80 A5,5 0 1 1 85,80 A5,5 0 1 1 75,80 Z"),
    ("ellipse", "M50,80 A30,8 0 1 1 110,80 A30,8 0 1 1 50,80 Z"),
    (
        "flat ellipse",
        "M50,80 A30,0.6 0 1 1 110,80 A30,0.6 0 1 1 50,80 Z",
    ),
    ("s", "M50,80 C70,40 90,120 110,80"),
    ("cusp", "M50,80 C110,40 50,40 110,80"),
    ("nearly a cusp", "M50,80 C109,40 51,40 110,80"),
    ("loop", "M50,80 C130,30 30,30 110,80"),
    ("hairpin", "M50,80 C100,80 100,80.5 50,80.5"),
    ("there and back", "M50,80 C120,80 40,80 110,80"),
    (
        "blob",
        "M60,80 C60,50 100,50 100,80 C100,95 90,85 80,95 C70,105 60,100 60,80 Z",
    ),
    ("star", "M80,50 L98,104 L51,71 L109,71 L62,104 Z"),
];

/// A line that knows how far a point is from it.
struct Line(Vec<(PathSeg, Rect)>);

/// Where an open line ends, and the way it goes there.
type End = (Point, Vec2);

/// The two ends of `path`.
fn ends(path: &BezPath) -> [End; 2] {
    let all: Vec<PathSeg> = path.segments().collect();
    let (first, last) = (all[0], all[all.len() - 1]);
    // Close enough: none of the curves here has a handle without length.
    let back = first.start() - first.eval(1e-6);
    let on = last.end() - last.eval(1.0 - 1e-6);
    [
        (first.start(), back.normalize()),
        (last.end(), on.normalize()),
    ]
}

impl Line {
    fn distance(&self, p: Point) -> f64 {
        let mut best = f64::MAX;
        for (s, b) in &self.0 {
            let dx = (b.x0 - p.x).max(p.x - b.x1).max(0.0);
            let dy = (b.y0 - p.y).max(p.y - b.y1).max(0.0);
            if dx * dx + dy * dy < best {
                // Near a cusp the nearest point is not always found.
                let by_hand = (0..=16).map(|i| (s.eval(f64::from(i) / 16.0) - p).hypot2());
                best = by_hand.fold(best.min(s.nearest(p, 1e-9).distance_sq), f64::min);
            }
        }
        best.sqrt()
    }

    /// Points `half` beside the line and around its ends and corners.
    fn beside(&self, half: f64) -> Vec<Point> {
        let mut out = Vec::new();
        for (s, _) in &self.0 {
            for i in 0..=60 {
                let t = f64::from(i) / 60.0;
                let along = match s {
                    PathSeg::Line(l) => l.deriv().eval(t).to_vec2(),
                    PathSeg::Quad(q) => q.deriv().eval(t).to_vec2(),
                    PathSeg::Cubic(c) => c.deriv().eval(t).to_vec2(),
                };
                if along.hypot() > 1e-9 {
                    let side = along.normalize().turn_90() * half;
                    out.extend([s.eval(t) + side, s.eval(t) - side]);
                }
            }
            for p in [s.start(), s.end()] {
                out.extend(around(p, half));
            }
        }
        out
    }
}

fn around(p: Point, r: f64) -> impl Iterator<Item = Point> {
    (0..48).map(move |i| p + Vec2::from_angle(f64::from(i) * std::f64::consts::TAU / 48.0) * r)
}

/// How far `p` is from the line from `a` to `b`.
fn off(p: Point, (a, b): (Point, Point)) -> f64 {
    let v = b - a;
    let t = ((p - a).dot(v) / v.hypot2().max(1e-12)).clamp(0.0, 1.0);
    (a + v * t - p).hypot()
}

/// What is cut of the stroke `width_mm` wide along `path`: the edges.
fn cut(path: &BezPath, width_mm: f64, cap: Cap) -> Vec<(Point, Point)> {
    let rings = rings(path, width_mm, cap, Join::Round);
    rings.iter().flat_map(edges).collect()
}

fn edges(ring: &BezPath) -> Vec<(Point, Point)> {
    ring.segments().map(|s| (s.start(), s.end())).collect()
}

fn rings(path: &BezPath, width_mm: f64, cap: Cap, join: Join) -> Vec<BezPath> {
    let stroke = StrokeInfo {
        width_mm,
        join,
        cap,
    };
    let drawn = CutPath {
        path: path.clone(),
        color: None,
        label: None,
        paint: Paint {
            fill: None,
            stroke: Some(stroke),
        },
    };
    let options = CutOptions {
        mode: CutMode::ObjectOutlines,
        strokes: StrokeMode::Outline,
        ..CutOptions::default()
    };
    cut_path(&drawn, &options, Affine::IDENTITY, TOLERANCE_MM, 0.0)
}

/// How far `p` is from the paint of a stroke with flat ends along `path`: the
/// paint is every line square across it, `half` to each side.
fn off_paint(path: &BezPath, p: Point, half: f64) -> f64 {
    let across = |s: PathSeg| {
        (0..=8000).map(move |i| {
            let t = f64::from(i) / 8000.0;
            let side = (s.eval(t + 1e-5) - s.eval(t - 1e-5)).normalize().turn_90() * half;
            off(p, (s.eval(t) + side, s.eval(t) - side))
        })
    };
    path.segments().flat_map(across).fold(f64::MAX, f64::min)
}

/// Points along the edge from `a` to `b`.
fn along((a, b): (Point, Point)) -> impl Iterator<Item = Point> {
    let n = ((b - a).hypot() / 0.2).ceil().clamp(2.0, 40.0);
    (0..n as i32).map(move |i| a.lerp(b, f64::from(i) / n))
}

fn line_of(path: &BezPath) -> Line {
    Line(path.segments().map(|s| (s, s.bounding_box())).collect())
}

#[test]
fn the_outline_of_a_stroke_is_its_edge() {
    let mut bad = Vec::new();
    for (name, d) in LINES {
        let path = BezPath::from_svg(d).unwrap();
        let line = line_of(&path);
        for width_mm in WIDTHS_MM {
            let half = width_mm / 2.0;
            let edges = cut(&path, width_mm, Cap::Round);
            // Every line lies on the edge.
            let points = edges.iter().copied().flat_map(along);
            let worst = points
                .map(|p| (line.distance(p) - half).abs())
                .fold(0.0, f64::max);
            // Every edge has a line. Where two edges only touch there is none:
            // no way leads out from there.
            let missing = line
                .beside(half)
                .into_iter()
                .filter(|p| line.distance(*p) > half - 1e-7)
                .filter(|p| around(*p, 0.02).any(|q| line.distance(q) > half + 0.012))
                .map(|p| edges.iter().map(|e| off(p, *e)).fold(f64::MAX, f64::min))
                .fold(0.0, f64::max);
            if worst > TOLERANCE_MM || missing > TOLERANCE_MM {
                bad.push(format!(
                    "{name}, {width_mm} mm wide: off by {worst:.4}, an edge without a line {missing:.4}"
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A stroke with flat ends stops where its line stops. It used to reach past
/// it, up to 0.1 mm at 12 mm wide.
#[test]
fn a_flat_end_stops_at_the_end_of_the_line() {
    let mut bad = Vec::new();
    for (name, d) in [
        ("arc", "M50,80 A30,30 0 0 1 110,80"),
        ("s", "M50,80 C70,40 90,120 110,80"),
        ("hook", "M60,80 C60,78.5 63,78.5 63,80"),
        ("line and arc", "M50,80 H60 A20,20 0 0 1 80,100"),
    ] {
        let path = BezPath::from_svg(d).unwrap();
        let line = line_of(&path);
        for width_mm in WIDTHS_MM {
            let half = width_mm / 2.0;
            let edges = cut(&path, width_mm, Cap::Butt);
            let points: Vec<Point> = edges.iter().copied().flat_map(along).collect();
            for (end, way) in ends(&path) {
                // Only what is nearest to this end lies past it.
                let past = points
                    .iter()
                    .filter(|p| (line.distance(**p) - p.distance(end)).abs() < 1e-9)
                    .filter(|p| (**p - end).dot(way) > TOLERANCE_MM)
                    .map(|p| off_paint(&path, *p, half))
                    .fold(0.0, f64::max);
                // The corners of the end, where nothing else covers them.
                let side = way.turn_90() * half;
                let missing = [end + side, end - side]
                    .into_iter()
                    .filter(|p| line.distance(*p) > half - 1e-7)
                    .map(|p| edges.iter().map(|e| off(p, *e)).fold(f64::MAX, f64::min))
                    .fold(0.0, f64::max);
                if past > TOLERANCE_MM || missing > TOLERANCE_MM {
                    bad.push(format!(
                        "{name}, {width_mm} mm wide: {past:.4} off the paint past its end {end}, a corner off by {missing:.4}"
                    ));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

fn circle(r: f64) -> BezPath {
    let (a, b) = (80.0 - r, 80.0 + r);
    BezPath::from_svg(&format!(
        "M{a},80 A{r},{r} 0 1 1 {b},80 A{r},{r} 0 1 1 {a},80 Z"
    ))
    .unwrap()
}

fn polygon(r: f64, corners: usize) -> Vec<Point> {
    let at = |i| f64::from(i) * std::f64::consts::TAU / corners as f64;
    let corner = |i| Point::new(80.0, 80.0) + Vec2::from_angle(at(i)) * r;
    (0..corners as i32).map(corner).collect()
}

fn line_through(points: &[Point], closed: bool) -> BezPath {
    let mut path = BezPath::new();
    path.move_to(points[0]);
    points[1..].iter().for_each(|p| path.line_to(*p));
    if closed {
        path.close_path();
    }
    path
}

/// A wide stroke along a small shape covers its middle. It used to get cuts
/// inside, up to 25 of them.
#[test]
fn a_wide_stroke_along_a_small_shape_is_one_ring() {
    let mut bad = Vec::new();
    let mut one = |name: &str, path: &BezPath, width_mm: f64| {
        let n = rings(path, width_mm, Cap::Round, Join::Round).len();
        if n != 1 {
            bad.push(format!("{name}, {width_mm} mm wide: {n} rings"));
        }
    };
    for width_mm in [0.3, 0.5, 1.0, 2.0, 3.0, 5.0] {
        for r in [0.001, 0.01, 0.02, 0.05] {
            one(&format!("circle {r}"), &circle(r), width_mm);
        }
        for (r, n) in [(0.02, 5), (0.02, 12), (0.1, 7)] {
            let path = line_through(&polygon(r, n), true);
            one(&format!("{n} corners {r}"), &path, width_mm);
        }
    }
    let turn = BezPath::from_svg("M80,80 C79.9,80 90,80.5 90,80").unwrap();
    one("tight turn", &turn, 25.0);
    // A long line that jitters, and a circle drawn in many short lines.
    let jitter = |i: i32| {
        let (x, y) = (f64::from(i), f64::from(i * 7919 % 101) / 101.0);
        Point::new(20.0 + x * 0.05, 80.0 + y * 0.3)
    };
    let jitter: Vec<Point> = (0..2000).map(jitter).collect();
    one("jitter", &line_through(&jitter, false), 3.0);
    one("400 corners", &line_through(&polygon(2.0, 400), true), 5.0);
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A hole is only gone when the stroke covers it, however small it is.
#[test]
fn a_small_hole_that_is_there_stays() {
    for hole in [0.012, 0.02, 0.05] {
        for width_mm in [0.3, 1.0, 5.0, 25.0] {
            let path = circle(width_mm / 2.0 + hole);
            let mut rings = rings(&path, width_mm, Cap::Round, Join::Round);
            rings.sort_by(|a, b| a.area().abs().total_cmp(&b.area().abs()));
            assert_eq!(rings.len(), 2, "hole {hole}, {width_mm} mm wide");
            let size = rings[0].bounding_box().size() / 2.0;
            assert!(
                (size.width - hole).abs() <= TOLERANCE_MM
                    && (size.height - hole).abs() <= TOLERANCE_MM,
                "hole {hole}, {width_mm} mm wide: {size:?}"
            );
        }
    }
    // A slit of 0.02 mm between two lines.
    let slit = BezPath::from_svg("M50,80 h20 v1 h-20 Z").unwrap();
    assert_eq!(rings(&slit, 0.98, Cap::Round, Join::Round).len(), 2);
}

/// Whether `p` is in the triangle.
fn in_triangle(p: Point, [a, b, c]: [Point; 3]) -> bool {
    let sides = [(a, b), (b, c), (c, a)].map(|(a, b)| (b - a).cross(p - a));
    sides.iter().all(|s| *s >= 0.0) || sides.iter().all(|s| *s <= 0.0)
}

/// Whether the stroke along straight lines paints `p`, from what SVG says of a
/// stroke: a rectangle along every line, a join at every corner, two ends.
fn paints(lines: &[(Point, Point)], closed: bool, half: f64, ends: (Cap, Join), p: Point) -> bool {
    let (cap, join) = ends;
    let along = |(a, b): (Point, Point)| (b - a).normalize();
    let last = lines.len() - 1;
    let on_line = |(i, &(a, b)): (usize, &(Point, Point))| {
        let u = along((a, b));
        let (x, y) = ((p - a).dot(u), (p - a).cross(u).abs());
        let (start, end) = (!closed && i == 0, !closed && i == last);
        let more = |is_end| match cap {
            Cap::Square if is_end => half,
            _ => 0.0,
        };
        let round = matches!(cap, Cap::Round);
        (y <= half && x >= -more(start) && x <= (b - a).hypot() + more(end))
            // Half a disk.
            || (round && start && x <= 0.0 && p.distance(a) <= half)
            || (round && end && x >= (b - a).hypot() && p.distance(b) <= half)
    };
    let in_corner = |i: usize| {
        let (one, two) = (lines[i], lines[(i + 1) % lines.len()]);
        let (u, v, at) = (along(one), along(two), one.1);
        // To the outside of the turn.
        let out = if u.cross(v) > 0.0 { -half } else { half };
        let (n, m) = (u.turn_90() * out, v.turn_90() * out);
        if in_triangle(p, [at, at + n, at + m]) {
            return true;
        }
        match join {
            Join::Bevel => false,
            Join::Round => {
                let q = p - at;
                let (a, b) = (n.cross(q), q.cross(m));
                let between = if n.cross(m) >= 0.0 {
                    a >= 0.0 && b >= 0.0
                } else {
                    a <= 0.0 && b <= 0.0
                };
                between && q.hypot() <= half
            }
            Join::Miter { limit } => {
                let k = 1.0 + u.dot(v);
                (2.0 / k).sqrt() <= limit && in_triangle(p, [at + n, at + (n + m) / k, at + m])
            }
        }
    };
    let corners = if closed { lines.len() } else { last };
    lines.iter().enumerate().any(on_line) || (0..corners).any(in_corner)
}

#[test]
fn every_end_and_join_is_painted_as_svg_says() {
    let points = |all: &[(f64, f64)]| all.iter().map(|p| Point::from(*p)).collect::<Vec<_>>();
    let zigzag = |step: f64| {
        let y = |i: i32| 80.0 + f64::from(i % 2) * step * 1.5;
        let at = |i| Point::new(70.0 + f64::from(i) * step, y(i));
        (0..6).map(at).collect::<Vec<_>>()
    };
    let stairs = |i: i32| {
        Point::new(
            70.0 + f64::from((i + 1) / 2) * 0.1,
            80.0 + f64::from(i / 2) * 0.1,
        )
    };
    let star = [
        (80.0, 50.0),
        (98.0, 104.0),
        (51.0, 71.0),
        (109.0, 71.0),
        (62.0, 104.0),
    ];
    let shapes: [(&str, Vec<Point>, bool); 11] = [
        ("zigzag", zigzag(2.0), false),
        ("small zigzag", zigzag(0.2), false),
        ("star", points(&star), true),
        ("square", polygon(14.0, 4), true),
        ("small square", polygon(0.2, 4), true),
        ("tiny hexagon", polygon(0.1, 6), true),
        ("40 corners", polygon(0.3, 40), true),
        ("30 of 40 corners", polygon(0.3, 40)[..30].to_vec(), false),
        (
            "hook",
            points(&[(70.0, 80.0), (80.0, 80.0), (80.0, 80.2), (70.0, 80.4)]),
            false,
        ),
        (
            "spike",
            points(&[(70.0, 80.0), (80.0, 80.0), (70.0, 80.5)]),
            false,
        ),
        ("stairs", (0..20).map(stairs).collect(), false),
    ];
    let mut bad = Vec::new();
    for (name, points, closed) in &shapes {
        let path = line_through(points, *closed);
        let lines = edges(&path);
        for width_mm in [0.5, 2.0, 6.0] {
            for cap in [Cap::Butt, Cap::Square, Cap::Round] {
                for join in [Join::Miter { limit: 4.0 }, Join::Bevel, Join::Round] {
                    let rings = rings(&path, width_mm, cap, join);
                    let edges: Vec<_> = rings.iter().flat_map(edges).collect();
                    let area = path.bounding_box().inflate(width_mm, width_mm);
                    // Points spread evenly, and never on a line of the shape.
                    let spread = |i: i32| {
                        let part = |by: f64| (f64::from(i) * by).fract();
                        let (x, y) = (part(0.754_877_666_2), part(0.569_840_290_9));
                        Point::new(area.x0 + x * area.width(), area.y0 + y * area.height())
                    };
                    let wrong = |p: &Point| {
                        let inside = rings.iter().filter(|r| r.winding(*p) != 0).count() % 2 == 1;
                        inside != paints(&lines, *closed, width_mm / 2.0, (cap, join), *p)
                    };
                    let worst = (0..2000)
                        .map(spread)
                        .filter(wrong)
                        .map(|p| edges.iter().map(|e| off(p, *e)).fold(f64::MAX, f64::min))
                        .fold(0.0, f64::max);
                    if worst > TOLERANCE_MM {
                        bad.push(format!(
                            "{name}, {width_mm} mm wide, {cap:?}, {join:?}: off by {worst:.4}"
                        ));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A damaged file can have any number for a width or a place.
#[test]
fn a_size_that_makes_no_sense_stops_nothing() {
    let lines = [
        "M1e300,1e300 L-1e300,1e300 L0,0 Z",
        "M1e150,0 C1e150,1e150 0,1e150 0,0",
        "M10,10 h5 C1e30,1e30 1e30,0 20,20 h5 L1e30,0 L30,30 Z",
        "M0,0 L1e-300,0 L1e-300,1e-300",
        "M0,0 C1e-200,0 1e-200,1e-200 0,1e-200",
        "M1e9,1e9 l0.001,0 l0,0.001",
        "M0,0 L5e-324,0",
        "M0,0 Z",
        "M0,0 C0,0 0,0 0,0 Z",
        "M10,10 h5 M50,60 z",
    ];
    let widths = [
        5e-324,
        1e-9,
        0.5,
        1e6,
        1e30,
        1e300,
        f64::MAX,
        f64::INFINITY,
        f64::NAN,
        -1.0,
    ];
    for d in lines {
        let path = BezPath::from_svg(d).unwrap();
        for width_mm in widths {
            for cap in [Cap::Butt, Cap::Round, Cap::Square] {
                for join in [Join::Miter { limit: 1e300 }, Join::Bevel, Join::Round] {
                    for ring in rings(&path, width_mm, cap, join) {
                        let b = ring.bounding_box();
                        assert!(b.is_finite(), "{d}, {width_mm} mm wide: {b:?}");
                    }
                }
            }
        }
    }
    // What has a place is still cut.
    let line = BezPath::from_svg("M10,10 h5 M1e300,0 h5").unwrap();
    let cut = rings(&line, 2.0, Cap::Butt, Join::Round);
    assert_eq!(cut.len(), 1);
    let (b, want) = (cut[0].bounding_box(), Rect::new(10.0, 9.0, 15.0, 11.0));
    assert!((b.x0 - want.x0).abs() + (b.x1 - want.x1).abs() < TOLERANCE_MM);
    assert!((b.y0 - want.y0).abs() + (b.y1 - want.y1).abs() < TOLERANCE_MM);
}
