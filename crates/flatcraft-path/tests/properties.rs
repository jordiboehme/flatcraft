//! Task 16: structural properties of the whole pipeline on random layouts
//! (`support/shapes.rs`): star-shaped polygons, nestings of them and open
//! polylines, with random passes, overcut, strategies and compensation.
//! Every property here is structural: it checks the planned points
//! against the construction rules. `flatcraft-sim/tests/properties.rs`
//! simulates the same layouts.

#[path = "support/shapes.rs"]
mod shapes;

use flatcraft_core::document::{CutStrategy, ObjectId};
use flatcraft_path::clean::length;
use flatcraft_path::containment::signed_area;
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
    MAX_DROP_MM.max(std::f64::consts::SQRT_2 / units) + 1e-6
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
        let placed = place_tricky(&paths);
        for units in [20.0, 40.0] {
            for d in [0.005, 0.01, 0.02, 0.03, 0.05, 0.25, 0.45] {
                let planned = |device_grid| {
                    let host = HostSettings { device_grid, ..HostSettings::new(d, 0.0) };
                    let s = PipelineSettings {
                        compensation: Compensation::Host(host),
                        ..PipelineSettings::with_defaults(area(), Point::ZERO)
                    };
                    plan(&placed, &s).expect("the paths plan")
                };
                let exact = planned(None);
                let rounded = planned(Some(DeviceGrid::new(units, Point::ZERO)));
                let drop = rounded.rounding.max_drop_mm;
                prop_assert!(drop <= MAX_DROP_MM + 1e-9, "d {d}, {units} units: dropped {drop} mm");
                let bound = MAX_DROP_MM.max(std::f64::consts::SQRT_2 / units) + 1e-9;
                prop_assert_eq!(exact.toolpaths.len(), rounded.toolpaths.len());
                for (e, r) in exact.toolpaths.iter().zip(&rounded.toolpaths) {
                    let (e, r) = (e.runs(), r.runs());
                    prop_assert_eq!(e.len(), r.len());
                    for (e, r) in e.iter().zip(&r) {
                        for &q in &e.points {
                            let off = r.points.iter().map(|&a| a.distance(q))
                                .fold(polyline_distance(q, &r.points), f64::min);
                            prop_assert!(
                                off <= bound,
                                "d {d}, {units} units: {q:?} is {off} mm off {:?}", r.points
                            );
                        }
                    }
                }
            }
        }
    }

    /// Structural: the rounded run goes the way of the planned one, in the
    /// same order and with every way back, whatever the blade offset and
    /// the device units ([`rounded_bound`]).
    #[test]
    fn no_offset_loses_a_way_back(paths in proptest::collection::vec(tricky(), 1..=5)) {
        let placed = place_tricky(&paths);
        for units in [20.0, 40.0] {
            for d in [0.005, 0.01, 0.02, 0.03, 0.05, 0.25, 0.45] {
                let planned = |device_grid| {
                    let host = HostSettings { device_grid, ..HostSettings::new(d, 0.0) };
                    let s = PipelineSettings {
                        compensation: Compensation::Host(host),
                        ..PipelineSettings::with_defaults(area(), Point::ZERO)
                    };
                    plan(&placed, &s).expect("the paths plan")
                };
                let exact = planned(None);
                let rounded = planned(Some(DeviceGrid::new(units, Point::ZERO)));
                for (e, r) in exact.toolpaths.iter().zip(&rounded.toolpaths) {
                    for (e, r) in e.runs().iter().zip(&r.runs()) {
                        prop_assert!(
                            same_way(&e.points, &r.points, rounded_bound(units)),
                            "d {d}, {units} units: {:?} went {:?}", e.points, r.points
                        );
                    }
                }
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
        t.axis = Some(vec![AxisRun { points: points.clone(), seg }]);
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
}
