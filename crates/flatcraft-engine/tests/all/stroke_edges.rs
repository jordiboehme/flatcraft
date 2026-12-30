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
const LINES: [(&str, &str); 14] = [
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
    let stroke = StrokeInfo {
        width_mm,
        join: Join::Round,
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
    let cut = cut_path(&drawn, &options, Affine::IDENTITY, TOLERANCE_MM, 0.0);
    let edges = |c: &BezPath| {
        let segments = c.segments().map(|s| (s.start(), s.end()));
        segments.collect::<Vec<_>>()
    };
    cut.iter().flat_map(edges).collect()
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
