//! Task 16: structural properties of the whole pipeline on random layouts
//! (`support/shapes.rs`): star-shaped polygons, nestings of them and open
//! polylines, with random passes, overcut, strategies and compensation.
//! Every property here is structural: it checks the planned points
//! against the construction rules. `flatcraft-sim/tests/properties.rs`
//! simulates the same layouts.

#[path = "support/shapes.rs"]
mod shapes;

use std::collections::BTreeMap;

use flatcraft_core::document::{CutStrategy, ObjectId, WeedLines, WeedSettings};
use flatcraft_path::align::{ALIGN_CLEAR_MM, ALIGN_MM, ALIGN_REACH_MM, Alignment, OtherStep, arcs};
use flatcraft_path::clean::length;
use flatcraft_path::containment::signed_area;
use flatcraft_path::model::drag;
use flatcraft_path::quantize::{MAX_DROP_MM, round_runs};
use flatcraft_path::{
    AxisRun, Compensation, CutPlan, DeviceGrid, HostSettings, KeepMode, KeptMaterial, PathRef,
    PipelineSettings, PlacedPath, StrategySettings, Toolpath, ToolpathKind, WASTE_SEG, plan,
};
use kurbo::{Point, Rect, Vec2};
use proptest::prelude::*;

use shapes::Built;

/// The cutting area of the uncalibrated 12x12 mat: its grid, inset by 5 mm.
fn area() -> Rect {
    Rect::new(5.0, 5.0, 299.8, 299.8)
}

/// How much the plan's collinear merge (at the 0.01 mm flatten
/// tolerance) may shorten one path: it drops vertices within the
/// tolerance of the line through their neighbours.
const MERGE_MM: f64 = 1e-3;

const STRATEGIES: [CutStrategy; 3] = [
    CutStrategy::Quality,
    CutStrategy::Fast,
    CutStrategy::OutlinesLast,
];

#[derive(Debug, Clone, Copy)]
struct Knobs {
    overcut_mm: f64,
    passes: u32,
    chain: bool,
    reverse: bool,
    strategy: CutStrategy,
    host: Option<f64>,
}

fn knobs() -> impl Strategy<Value = Knobs> {
    (
        0.0f64..2.0,
        1u32..=3,
        any::<bool>(),
        any::<bool>(),
        0usize..3,
        proptest::option::of(0.1f64..0.5),
    )
        .prop_map(|(overcut_mm, passes, chain, reverse, s, host)| Knobs {
            overcut_mm,
            passes,
            chain,
            reverse,
            strategy: STRATEGIES[s],
            host,
        })
}

fn settings(k: Knobs) -> PipelineSettings {
    PipelineSettings {
        overcut_mm: k.overcut_mm,
        passes: k.passes,
        chain_closed_passes: k.chain,
        reverse_alternate_passes: k.reverse,
        strategy: StrategySettings::for_strategy(k.strategy),
        compensation: match k.host {
            Some(d) => Compensation::Host(HostSettings::new(d, 0.0)),
            None => Compensation::Tip,
        },
        ..PipelineSettings::with_defaults(area(), Point::ZERO)
    }
}

fn planned(built: &[Built], k: Knobs) -> CutPlan {
    plan(&shapes::placed(built), &settings(k)).expect("the layout plans")
}

fn segment_distance(p: Point, a: Point, b: Point) -> f64 {
    let ab = b - a;
    let len2 = ab.hypot2();
    if len2 == 0.0 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    p.distance(a + t * ab)
}

fn polyline_distance(p: Point, line: &[Point]) -> f64 {
    line.windows(2)
        .map(|w| segment_distance(p, w[0], w[1]))
        .fold(f64::INFINITY, f64::min)
}

/// The length two segments share when they lie on one line, else 0.
fn overlap(a: (Point, Point), b: (Point, Point)) -> f64 {
    let u = a.1 - a.0;
    let len = u.hypot();
    if len == 0.0 || (b.1 - b.0).hypot() == 0.0 {
        return 0.0;
    }
    let u = u / len;
    let off = |q: Point| u.cross(q - a.0).abs();
    if off(b.0) > 1e-7 || off(b.1) > 1e-7 {
        return 0.0;
    }
    let (s, t) = (u.dot(b.0 - a.0), u.dot(b.1 - a.0));
    (s.max(t).min(len) - s.min(t).max(0.0)).max(0.0)
}

fn cuts(out: &CutPlan) -> impl Iterator<Item = &Toolpath> {
    out.toolpaths.iter().filter(|t| t.kind == ToolpathKind::Cut)
}

fn of(out: &CutPlan, source: PathRef) -> impl Iterator<Item = &Toolpath> {
    cuts(out).filter(move |t| t.source == source)
}

/// Paths whose rounded runs end where they began, or nearly.
#[derive(Debug, Clone, Copy)]
enum Tricky {
    /// Out and back on the same line, ending `gap` mm before its start.
    OutAndBack { gap: f64 },
    /// A closed ring 0.02 mm high.
    Sliver,
    /// An open square whose end lies `gap` mm from its start.
    NearlyClosed { gap: f64 },
    /// Out, back to `gap` mm before the start, and on to the side.
    BackAndOn { gap: f64 },
    /// Out, most of the way back, and on past the first turn.
    ZigZag { back: f64 },
    /// An open line with a corner.
    Open,
    /// A closed triangle.
    Closed,
}

/// The path along +x from the origin, `len` mm long, and whether it closes.
fn tricky_points(t: Tricky, len: f64) -> (Vec<Point>, bool) {
    let p = Point::new;
    match t {
        Tricky::OutAndBack { gap } => (vec![p(0.0, 0.0), p(len, 0.0), p(gap, 0.0)], false),
        Tricky::Sliver => (
            vec![p(0.0, 0.0), p(len, 0.0), p(len, 0.02), p(0.0, 0.02)],
            true,
        ),
        Tricky::NearlyClosed { gap } => (
            vec![
                p(0.0, 0.0),
                p(len, 0.0),
                p(len, len),
                p(0.0, len),
                p(0.0, gap),
            ],
            false,
        ),
        Tricky::BackAndOn { gap } => (
            vec![p(0.0, 0.0), p(len, 0.0), p(gap, 0.0), p(gap, len)],
            false,
        ),
        Tricky::ZigZag { back } => (
            vec![
                p(0.0, 0.0),
                p(len, 0.0),
                p(back * len, 0.0),
                p(2.0 * len, 0.0),
            ],
            false,
        ),
        Tricky::Open => (vec![p(0.0, 0.0), p(len, 0.0), p(len / 2.0, len)], false),
        Tricky::Closed => (vec![p(0.0, 0.0), p(len, 0.0), p(len / 2.0, len)], true),
    }
}

/// A tricky path, its length, its direction in degrees and its start.
type Placement = (Tricky, f64, f64, (f64, f64));

fn tricky() -> impl Strategy<Value = Placement> {
    let gap = || prop_oneof![Just(0.0), 0.0f64..0.12];
    let kind = prop_oneof![
        3 => gap().prop_map(|gap| Tricky::OutAndBack { gap }),
        2 => Just(Tricky::Sliver),
        2 => gap().prop_map(|gap| Tricky::NearlyClosed { gap }),
        3 => gap().prop_map(|gap| Tricky::BackAndOn { gap }),
        2 => (0.0f64..1.0).prop_map(|back| Tricky::ZigZag { back }),
        1 => Just(Tricky::Open),
        1 => Just(Tricky::Closed),
    ];
    // Half of them along an axis: there the way back lies on the way out
    // on the device units as well.
    let deg = prop_oneof![(0u32..4).prop_map(|q| 90.0 * f64::from(q)), 0.0f64..360.0,];
    (kind, 0.1f64..10.0, deg, (0.0f64..1.0, 0.0f64..1.0))
}

/// A step of one object per shape, crowded so that the shapes overlap and
/// the free waste is small.
#[derive(Debug, Clone)]
struct Crowd {
    shapes: Vec<CrowdShape>,
    weed: WeedSettings,
}

#[derive(Debug, Clone)]
struct CrowdShape {
    /// The rings of one object, one inside the other, or one open line.
    lines: Vec<Vec<Point>>,
    closed: bool,
    mode: KeepMode,
}

/// The cutting area of the crowded sheets.
fn small_area() -> Rect {
    Rect::new(5.0, 5.0, 75.0, 75.0)
}

fn crowd_shape() -> impl Strategy<Value = CrowdShape> {
    let ring = (shapes::star(), 1.0f64..25.0, 1usize..=2);
    let line = proptest::collection::vec((-10.0f64..10.0, -10.0f64..10.0), 2..=4);
    let kind = prop_oneof![
        3 => ring.prop_map(|(star, size, rings)| {
            let nested = |k| star.points(Point::ZERO, size * [1.0, 0.4][k]);
            ((0..rings).map(nested).collect(), true)
        }),
        1 => line.prop_map(|l| (vec![l.into_iter().map(Point::from).collect()], false)),
    ];
    let mode = prop_oneof![
        8 => Just(KeepMode::Pieces),
        2 => Just(KeepMode::Stencil),
        1 => Just(KeepMode::Both),
    ];
    let centre = (5.0f64..75.0, 5.0f64..75.0);
    (kind, mode, centre).prop_map(|((lines, closed), mode, c): ((Vec<Vec<Point>>, _), _, _)| {
        let a = small_area();
        let place = |q: &Point| {
            let q = *q + kurbo::Vec2::from(c);
            Point::new(q.x.clamp(a.x0, a.x1), q.y.clamp(a.y0, a.y1))
        };
        let mut lines: Vec<Vec<Point>> = lines
            .iter()
            .map(|l| l.iter().map(place).collect())
            .collect();
        if closed {
            lines.iter_mut().for_each(|l| l.push(l[0]));
        }
        CrowdShape {
            lines,
            closed,
            mode,
        }
    })
}

fn crowd(max: usize) -> impl Strategy<Value = Crowd> {
    let shapes = proptest::collection::vec(crowd_shape(), 1..=max);
    (shapes, any::<bool>(), any::<bool>()).prop_map(|(shapes, weed_box, lines)| Crowd {
        shapes,
        weed: WeedSettings {
            weed_box,
            lines: if lines {
                WeedLines::Both
            } else {
                WeedLines::Off
            },
            ..WeedSettings::default()
        },
    })
}

impl Crowd {
    fn plan(&self, s: PipelineSettings) -> Option<CutPlan> {
        let mut placed = Vec::new();
        let mut modes = BTreeMap::new();
        for (k, shape) in self.shapes.iter().enumerate() {
            let object = ObjectId(k as u64 + 1);
            modes.insert(object, shape.mode);
            for (path_index, line) in shape.lines.iter().enumerate() {
                placed.push(PlacedPath {
                    path: if shape.closed {
                        shapes::polygon(&line[..line.len() - 1])
                    } else {
                        shapes::polyline(line)
                    },
                    source: PathRef { object, path_index },
                });
            }
        }
        // Shapes squeezed flat at the edge of the area may leave nothing.
        plan(
            &placed,
            &PipelineSettings {
                keep_modes: modes,
                weed: self.weed,
                ..s
            },
        )
        .ok()
    }

    /// Whether `p` is kept, counted ring by ring from the drawn shapes.
    fn keeps(&self, p: Point) -> bool {
        let sheet = |m| m != KeepMode::Pieces;
        let mut on_sheet = self.shapes.iter().any(|s| sheet(s.mode));
        for s in &self.shapes {
            if !s.closed {
                // The sheet round a slit has no end.
                if sheet(s.mode) {
                    return true;
                }
                continue;
            }
            let depth = s.lines.iter().filter(|l| encloses(l, p)).count();
            let inside = depth % 2 == 1;
            match s.mode {
                KeepMode::Pieces | KeepMode::Both if inside => return true,
                KeepMode::Pieces if depth > 0 => on_sheet = false,
                KeepMode::Stencil if inside => on_sheet = false,
                _ => {}
            }
        }
        on_sheet
    }
}

/// Whether the closed line `ring` goes round `p` (even-odd).
fn encloses(ring: &[Point], p: Point) -> bool {
    let crossings = ring.windows(2).filter(|w| {
        let (a, b) = (w[0], w[1]);
        (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x)
    });
    crossings.count() % 2 == 1
}

/// How far `p` may lie in the waste of all `steps`, by the slow way: the
/// distance to the nearest cut line, drawn line and edge of the area.
fn room_at(p: Point, steps: &[(&Crowd, &CutPlan)]) -> f64 {
    let a = small_area();
    let mut room = (p.x - a.x0).min(a.x1 - p.x).min(p.y - a.y0).min(a.y1 - p.y);
    for (crowd, out) in steps {
        if crowd.keeps(p) {
            return 0.0;
        }
        for s in &crowd.shapes {
            for l in &s.lines {
                room = room.min(polyline_distance(p, l));
            }
        }
        for t in &out.toolpaths {
            if t.kind != ToolpathKind::Alignment {
                room = room.min(polyline_distance(p, &t.points));
            }
        }
    }
    room
}

/// The least room along the line `a`-`b`, checked every 0.1 mm.
fn room_along(a: Point, b: Point, steps: &[(&Crowd, &CutPlan)]) -> f64 {
    let n = (a.distance(b) / 0.1).ceil() as usize;
    (0..=n)
        .map(|k| room_at(a.lerp(b, k as f64 / n as f64), steps))
        .fold(f64::INFINITY, f64::min)
}

/// The part of the segment `a`-`b` within `eps` of `p`, as parameters
/// from 0 to 1.
fn free_part(p: Point, a: Point, b: Point, eps: f64) -> Option<(f64, f64)> {
    let ab = b - a;
    let len = ab.hypot();
    if len == 0.0 {
        return (p.distance(a) <= eps).then_some((0.0, 1.0));
    }
    let along = (p - a).dot(ab) / len;
    let off = (p - a).cross(ab) / len;
    let half = (eps * eps - off * off).max(0.0).sqrt();
    let (lo, hi) = ((along - half) / len, (along + half) / len);
    (off.abs() <= eps && hi >= 0.0 && lo <= 1.0).then_some((lo.max(0.0), hi.min(1.0)))
}

/// Whether the Frechet distance of `a` and `b` is at most `eps`: both can
/// be walked from start to end, never backwards, at most `eps` apart. A
/// way that is missing or cut in another order fails it, also where every
/// point of it lies near the other line (Alt and Godau's free space
/// diagram, exact but for rounding).
fn same_way(a: &[Point], b: &[Point], eps: f64) -> bool {
    // A run rounded to one point is that point, twice.
    let line = |l: &[Point]| {
        if l.len() == 1 {
            vec![l[0], l[0]]
        } else {
            l.to_vec()
        }
    };
    let (a, b) = (line(a), line(b));
    let (n, m) = (a.len() - 1, b.len() - 1);
    if a[0].distance(b[0]) > eps || a[n].distance(b[m]) > eps {
        return false;
    }
    // What can be reached on the left side (a[i] against segment j of b)
    // and on the bottom side (b[j] against segment i of a) of each cell.
    let mut left = vec![vec![None; m]; n + 1];
    let mut bottom = vec![vec![None; m + 1]; n];
    let from_start = |part: Option<(f64, f64)>| part.filter(|r| r.0 <= 0.0);
    for j in 0..m {
        if j > 0 && left[0][j - 1].is_none_or(|r: (f64, f64)| r.1 < 1.0) {
            break;
        }
        left[0][j] = from_start(free_part(a[0], b[j], b[j + 1], eps));
    }
    for i in 0..n {
        if i > 0 && bottom[i - 1][0].is_none_or(|r: (f64, f64)| r.1 < 1.0) {
            break;
        }
        bottom[i][0] = from_start(free_part(b[0], a[i], a[i + 1], eps));
    }
    // A side opposite the entry is reached only from the entry point on.
    let after = |free: Option<(f64, f64)>, from: Option<(f64, f64)>, any: bool| {
        let (lo, hi) = free?;
        if any {
            return Some((lo, hi));
        }
        let lo = lo.max(from?.0);
        (lo <= hi).then_some((lo, hi))
    };
    for i in 0..n {
        for j in 0..m {
            let (l, d) = (left[i][j], bottom[i][j]);
            left[i + 1][j] = after(free_part(a[i + 1], b[j], b[j + 1], eps), l, d.is_some());
            bottom[i][j + 1] = after(free_part(b[j + 1], a[i], a[i + 1], eps), d, l.is_some());
        }
    }
    left[n][m - 1].is_some_and(|r| r.1 >= 1.0) || bottom[n - 1][m].is_some_and(|r| r.1 >= 1.0)
}

/// How far the rounded run may lie from the planned one, both walked in
/// step. A kept point goes to one of the four unit points round it, at
/// most the diagonal of a unit away; a dropped one lies within
/// `MAX_DROP_MM` of the step that replaces it. Between two points both
/// runs are straight, so nothing on the way is farther apart than its ends.
fn rounded_bound(units: f64) -> f64 {
    MAX_DROP_MM.max(std::f64::consts::SQRT_2 / units) + 1e-9
}

/// A tricky layout planned for one offset and one device, exactly and
/// rounded.
struct Rounded {
    d: f64,
    units: f64,
    max_drop_mm: f64,
    /// Each planned run with its rounded one.
    runs: Vec<(AxisRun, AxisRun)>,
}

/// `paths` planned with every offset and both device units.
fn rounded_plans(paths: &[Placement]) -> Vec<Rounded> {
    let placed = place_tricky(paths);
    let mut out = Vec::new();
    for units in [20.0, 40.0] {
        for d in [0.005, 0.01, 0.02, 0.03, 0.05, 0.25, 0.45] {
            let planned = |device_grid| {
                let host = HostSettings {
                    device_grid,
                    ..HostSettings::new(d, 0.0)
                };
                let s = PipelineSettings {
                    compensation: Compensation::Host(host),
                    ..PipelineSettings::with_defaults(area(), Point::ZERO)
                };
                plan(&placed, &s).expect("the paths plan")
            };
            let exact = planned(None);
            let rounded = planned(Some(DeviceGrid::new(units, Point::ZERO)));
            assert_eq!(exact.toolpaths.len(), rounded.toolpaths.len());
            let mut runs = Vec::new();
            for (e, r) in exact.toolpaths.iter().zip(&rounded.toolpaths) {
                let (e, r) = (e.runs(), r.runs());
                assert_eq!(e.len(), r.len());
                runs.extend(e.into_iter().zip(r));
            }
            out.push(Rounded {
                d,
                units,
                max_drop_mm: rounded.rounding.max_drop_mm,
                runs,
            });
        }
    }
    out
}

/// The walk of the comparison itself: it sees a way back that is gone,
/// although every point lies on the other line.
#[test]
fn same_way_sees_a_lost_way_back() {
    let p = Point::new;
    let line = [p(0.0, 0.0), p(4.0, 0.0)];
    assert!(same_way(
        &line,
        &[p(0.0, 0.1), p(2.0, 0.1), p(4.0, 0.1)],
        0.101
    ));
    assert!(!same_way(
        &line,
        &[p(0.0, 0.1), p(2.0, 0.1), p(4.0, 0.1)],
        0.099
    ));
    // 1 mm back on the way: 0.5 mm apart at best.
    let zigzag = [p(0.0, 0.0), p(2.0, 0.0), p(1.0, 0.0), p(4.0, 0.0)];
    assert!(same_way(&line, &zigzag, 0.501) && same_way(&zigzag, &line, 0.501));
    assert!(!same_way(&line, &zigzag, 0.499) && !same_way(&zigzag, &line, 0.499));
}

/// A walk of small steps, most of them along one axis: many points on few
/// device units, with ways back of every size.
fn walk() -> impl Strategy<Value = Vec<Point>> {
    let step = (-0.3f64..0.3, prop_oneof![3 => Just(0.0), 1 => -0.1f64..0.1]);
    (proptest::collection::vec(step, 1..12), any::<bool>()).prop_map(|(steps, swap)| {
        let mut at = Point::new(10.0, 10.0);
        let mut out = vec![at];
        for (x, y) in steps {
            at += if swap {
                Vec2::new(y, x)
            } else {
                Vec2::new(x, y)
            };
            out.push(at);
        }
        out
    })
}

/// One path per cell, 40 mm apart.
fn place_tricky(paths: &[Placement]) -> Vec<PlacedPath> {
    paths
        .iter()
        .enumerate()
        .map(|(k, &(kind, len, deg, (x, y)))| {
            let start = Point::new(40.0 * (k as f64 + 1.0) + x, 40.0 + y);
            let turn = kurbo::Affine::rotate(deg.to_radians()).then_translate(start.to_vec2());
            let (pts, closed) = tricky_points(kind, len);
            let pts: Vec<Point> = pts.into_iter().map(|q| turn * q).collect();
            PlacedPath {
                path: if closed {
                    shapes::polygon(&pts)
                } else {
                    shapes::polyline(&pts)
                },
                source: PathRef {
                    object: ObjectId(k as u64 + 1),
                    path_index: 0,
                },
            }
        })
        .collect()
}

proptest! {
    #![proptest_config(shapes::ci_config(256))]

    /// Structural: every closed ring's first lap is a closed ring turning
    /// counter-clockwise (clockwise on a reversed pass), every point of the toolpath lies on that ring,
    /// and the toolpath is its laps plus exactly the overcut (at most one
    /// lap of it). Every ring is cut `passes` times. Open paths get no
    /// overcut.
    #[test]
    fn every_closed_ring_is_closed_and_overcut(
        layout in shapes::layout(6),
        k in knobs(),
    ) {
        let built = shapes::build(&layout);
        let out = planned(&built, k);
        for b in &built {
            let source = b.placed.source;
            let laps: u32 = of(&out, source).map(|t| t.laps).sum();
            prop_assert_eq!(laps, k.passes, "{:?}", source);
            for t in of(&out, source) {
                prop_assert_eq!(t.closed, b.closed);
                let lap = t.lap();
                let len = length(lap);
                prop_assert!(
                    (len - length(&b.points)).abs() <= MERGE_MM,
                    "{:?}: lap {} vs path {}", source, len, length(&b.points)
                );
                if !t.closed {
                    prop_assert_eq!(t.points.as_slice(), lap);
                    continue;
                }
                prop_assert!(lap.len() >= 4);
                prop_assert!(lap[0].distance(*lap.last().unwrap()) < 1e-9);
                // Reversed passes run the other way on purpose.
                let reversed = k.reverse && t.pass % 2 == 0;
                prop_assert_eq!(signed_area(lap) < 0.0, !reversed, "{:?} pass {}", source, t.pass);
                let want = f64::from(t.laps) * len + k.overcut_mm.min(len);
                prop_assert!(
                    (length(&t.points) - want).abs() < 1e-6,
                    "{:?}: {} vs {}", source, length(&t.points), want
                );
                for &q in &t.points {
                    prop_assert!(polyline_distance(q, lap) < 1e-9, "{:?}: {:?} off the ring", source, q);
                }
            }
        }
    }

    /// Structural: the first passes of all `Cut` toolpaths cut each input
    /// path once: no two of their segments overlap, and each input path's
    /// first-pass laps are as long as the path. What is cut beyond that is
    /// only the overcut and the further passes
    /// (`every_closed_ring_is_closed_and_overcut`).
    #[test]
    fn nothing_is_cut_twice_except_overcut_and_passes(
        layout in shapes::layout(6),
        k in knobs(),
    ) {
        let built = shapes::build(&layout);
        let out = planned(&built, k);
        for b in &built {
            let first: f64 = of(&out, b.placed.source)
                .filter(|t| t.pass == 1)
                .map(|t| length(t.lap()))
                .sum();
            prop_assert!((first - length(&b.points)).abs() <= MERGE_MM, "{:?}", b.placed.source);
        }
        let segs: Vec<(Point, Point, usize)> = cuts(&out)
            .enumerate()
            .filter(|(_, t)| t.pass == 1)
            .flat_map(|(i, t)| t.lap().windows(2).map(move |w| (w[0], w[1], i)).collect::<Vec<_>>())
            .collect();
        for (x, a) in segs.iter().enumerate() {
            for b in &segs[x + 1..] {
                let shared = overlap((a.0, a.1), (b.0, b.1));
                prop_assert!(shared < 1e-6, "{:?} and {:?} share {}", a, b, shared);
            }
        }
    }

    /// Structural: every path held by a closed ring (a hole, an island, a
    /// line inside) is cut, all its passes, before any pass of that ring,
    /// with every strategy (the generator knows the true nesting).
    #[test]
    fn children_come_before_parents(
        layout in shapes::layout(6),
        k in knobs(),
    ) {
        let built = shapes::build(&layout);
        let out = planned(&built, k);
        let at = |s: PathRef| -> Vec<usize> {
            out.toolpaths
                .iter()
                .enumerate()
                .filter(|(_, t)| t.kind == ToolpathKind::Cut && t.source == s)
                .map(|(i, _)| i)
                .collect()
        };
        for b in &built {
            let Some(parent) = b.parent else { continue };
            let (child, parent_at) = (at(b.placed.source), at(parent));
            prop_assert!(!child.is_empty() && !parent_at.is_empty());
            prop_assert!(
                child.iter().max() < parent_at.iter().min(),
                "{:?} at {:?} after its parent at {:?}", b.placed.source, child, parent_at
            );
        }
    }

    /// Structural: with host compensation (pivot at every corner, exact
    /// floats) every axis point that cuts segment `i` of the intended path
    /// lies on that segment shifted forward by the offset d along its
    /// direction, or on the pivot arc of radius d round its end vertex.
    #[test]
    fn host_axis_tracks_offset_on_straights(
        layout in shapes::layout(6),
        d in 0.1f64..0.5,
        k in knobs(),
    ) {
        let k = Knobs { host: Some(d), ..k };
        let built = shapes::build(&layout);
        let out = planned(&built, k);
        let mut on_straights = 0usize;
        for t in cuts(&out) {
            let runs = t.axis.as_ref().expect("host compensation gives axis runs");
            for r in runs {
                prop_assert_eq!(r.points.len(), r.seg.len());
                for (q, &i) in r.points.iter().zip(&r.seg) {
                    if i == WASTE_SEG {
                        continue;
                    }
                    let (a, b) = (t.points[i as usize], t.points[i as usize + 1]);
                    let dir: Vec2 = (b - a).normalize();
                    let straight = segment_distance(*q, a + d * dir, b + d * dir);
                    let arc = (q.distance(b) - d).abs();
                    if straight < 1e-9 {
                        on_straights += 1;
                    }
                    prop_assert!(
                        straight < 1e-9 || arc < 1e-9,
                        "seg {} of {:?}: {:?} is {} off the shifted segment, {} off the arc",
                        i, t.source, q, straight, arc
                    );
                }
            }
        }
        prop_assert!(on_straights > 0);
    }

    /// Structural: whatever the blade offset and the device units, the
    /// rounding never drops a planned point farther than `MAX_DROP_MM`
    /// from the rounded run, and no planned axis point is lost: each lies
    /// within that bound of its rounded run, or within the one unit on
    /// each axis a kept point may move.
    #[test]
    fn no_offset_drops_more_than_the_bound(paths in proptest::collection::vec(tricky(), 1..=5)) {
        for Rounded { d, units, max_drop_mm: drop, runs } in rounded_plans(&paths) {
            prop_assert!(drop <= MAX_DROP_MM + 1e-9, "d {d}, {units} units: dropped {drop} mm");
            for (e, r) in &runs {
                for &q in &e.points {
                    let off = r.points.iter().map(|&a| a.distance(q))
                        .fold(polyline_distance(q, &r.points), f64::min);
                    prop_assert!(
                        off <= rounded_bound(units),
                        "d {d}, {units} units: {q:?} is {off} mm off {:?}", r.points
                    );
                }
            }
        }
    }

    /// Structural: the rounded run goes the way of the planned one, in the
    /// same order and with every way back, whatever the blade offset and
    /// the device units ([`rounded_bound`]).
    #[test]
    fn no_offset_loses_a_way_back(paths in proptest::collection::vec(tricky(), 1..=5)) {
        for Rounded { d, units, runs, .. } in rounded_plans(&paths) {
            for (e, r) in &runs {
                prop_assert!(
                    same_way(&e.points, &r.points, rounded_bound(units)),
                    "d {d}, {units} units: {:?} went {:?}", e.points, r.points
                );
            }
        }
    }

    /// Structural: the same for any run, on its own.
    #[test]
    fn rounding_keeps_the_way_of_any_run(
        points in walk(),
        d in prop_oneof![0.005f64..0.05, 0.05f64..0.5],
        units in prop_oneof![Just(20.0), Just(40.0)],
        heading in 0u32..8,
    ) {
        let source = PathRef { object: ObjectId(1), path_index: 0 };
        let mut t = Toolpath::new(points.clone(), false, source);
        let seg = std::iter::once(WASTE_SEG).chain(0..points.len() as u32 - 1).collect();
        t.axis = Some(vec![AxisRun { points: points.clone(), seg, speed: Vec::new() }]);
        let mut paths = [t];
        let kept = KeptMaterial::from_toolpaths(&[], |_| KeepMode::Pieces, area());
        let start = Vec2::from_angle(std::f64::consts::FRAC_PI_4 * f64::from(heading));
        let report = round_runs(&mut paths, &DeviceGrid::new(units, Point::ZERO), d, start, &kept);
        let run = &paths[0].runs()[0].points;
        prop_assert!(report.max_drop_mm <= MAX_DROP_MM + 1e-9);
        prop_assert!(
            same_way(&points, run, rounded_bound(units)),
            "{points:?} went {run:?}"
        );
    }
    /// Structural: wherever the blade points at first, the holder and the
    /// tip of the alignment cut stay in free waste of every step, and no
    /// spot is missed that would have been better.
    #[test]
    fn the_cut_stays_in_free_waste(
        step in crowd(12),
        other in proptest::option::of(crowd(4)),
        d in prop_oneof![Just(0.45), 0.1f64..1.0],
        units in prop_oneof![Just(10.0), Just(20.0), Just(40.0)],
        wrong in proptest::collection::vec(-179.0f64..179.0, 4),
    ) {
        let settings = PipelineSettings {
            compensation: Compensation::Host(HostSettings {
                device_grid: Some(DeviceGrid::new(units, Point::ZERO)),
                ..HostSettings::new(d, 0.0)
            }),
            ..PipelineSettings::with_defaults(small_area(), Point::ZERO)
        };
        let other = other.and_then(|o| Some((o.plan(settings.clone())?, o)));
        let aligned = PipelineSettings {
            align: true,
            other_steps: other.iter().map(|(out, _)| OtherStep { paths: out.toolpaths.clone(), kept: out.kept.clone() }).collect(),
            ..settings
        };
        let out = step.plan(aligned);
        prop_assume!(out.is_some());
        let out = out.unwrap();
        let mut steps = vec![(&step, &out)];
        steps.extend(other.iter().map(|(out, crowd)| (crowd, out)));

        let found = out.alignment == Alignment::Cut;
        prop_assert!(found || out.alignment == Alignment::NoRoom);
        let first = out.toolpaths.iter().find(|t| t.kind != ToolpathKind::Alignment).unwrap();
        let (start, along) = (first.points[0], (first.points[1] - first.points[0]).normalize());
        let eighth = std::f64::consts::FRAC_PI_4;
        let turn_of = |v: Vec2| along.cross(v).atan2(along.dot(v)).abs() / eighth;
        let (mut cost, mut curved) = (f64::INFINITY, false);
        if found {
            prop_assert_eq!(out.toolpaths[0].kind, ToolpathKind::Alignment);
            let planned = &out.toolpaths[0].points;
            let [.., from, end] = planned[..] else { panic!("no line") };
            cost = end.distance(start) + 2.0 * turn_of(end - from);
            curved = planned.len() > 2;
            prop_assert!(end.distance(start) <= ALIGN_REACH_MM + 1e-9);
            // As it is sent, with the blade pointing anywhere.
            let sent = out.toolpaths[0].runs()[0].points.clone();
            for deg in wrong {
                let mut at = sent[0];
                let mut tip = at - d * Vec2::from_angle(deg.to_radians());
                for w in sent.windows(2) {
                    let n = (w[0].distance(w[1]) / 0.1).ceil() as usize;
                    for k in 0..=n {
                        let next = w[0].lerp(w[1], k as f64 / n as f64);
                        tip = drag(at, next, tip, d);
                        at = next;
                        for q in [at, tip] {
                            let room = room_at(q, &steps);
                            prop_assert!(room >= ALIGN_CLEAR_MM, "{:?} has {} mm", q, room);
                        }
                    }
                }
            }
        }
        // Every spot that would have been better, with a hair more room
        // than the search asks for. A cut with an arc is better than any
        // straight one.
        let enough = ALIGN_CLEAR_MM + d + 0.05f64.max(0.5f64.hypot(0.5) / units) + 0.02;
        for ring in 2..=20 {
            for k in 0..16 {
                let round = Vec2::from_angle(std::f64::consts::TAU * f64::from(k) / 16.0);
                let end = start + f64::from(ring) * round;
                for turn in -2..=2 {
                    let dir = Vec2::from_angle(along.atan2() + eighth * f64::from(turn));
                    let better = f64::from(ring) + 2.0 * f64::from(turn).abs() < cost - 1e-6;
                    if room_at(end, &steps) < enough {
                        continue;
                    }
                    let pushes = dir.x < (135.0f64 - 1e-6).to_radians().cos();
                    if better && !curved && !pushes {
                        let room = room_along(end - ALIGN_MM * dir, end, &steps);
                        prop_assert!(room < enough, "missed {:?} going {:?}", end, dir);
                    }
                    if curved && !better {
                        continue;
                    }
                    for arc in arcs(d, end, dir) {
                        let points = arc.points();
                        // The first chord points less far back than the arc
                        // itself, so this leaves out a few spots at the limit.
                        let begins = (points[1] - points[0]).normalize();
                        let pushes = begins.x < 125.0f64.to_radians().cos();
                        let room = || {
                            let moves = points.windows(2).map(|w| room_along(w[0], w[1], &steps));
                            moves.fold(f64::INFINITY, f64::min)
                        };
                        prop_assert!(pushes || room() < enough, "missed an arc to {:?} going {:?}", end, dir);
                    }
                }
            }
        }
    }
}
