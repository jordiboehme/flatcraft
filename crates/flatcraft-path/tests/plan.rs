use flatcraft_core::document::{CutStrategy, ObjectId};
use flatcraft_path::clean::length;
use flatcraft_path::strategy::StrategySettings;
use flatcraft_path::{
    Compensation, CornerFeel, CornerSpeed, CutPlan, DeviceGrid, HostSettings, KeepSide, PathRef,
    PipelineSettings, PlacedPath, PlanError, SettingsField, plan,
};
use kurbo::{BezPath, Circle, Point, Rect, Shape};
use proptest::prelude::*;

fn point_at(ring: &[Point], mut d: f64) -> Point {
    for w in ring.windows(2) {
        let seg = w[0].distance(w[1]);
        if d <= seg {
            return w[0].lerp(w[1], d / seg);
        }
        d -= seg;
    }
    *ring.last().unwrap()
}

fn settings() -> PipelineSettings {
    PipelineSettings {
        overcut_mm: 0.0,
        ..PipelineSettings::with_defaults(Rect::new(5.0, 5.0, 295.0, 395.0), Point::ZERO)
    }
}

fn rect_path(x: f64, y: f64, w: f64, h: f64) -> BezPath {
    let mut p = BezPath::new();
    p.move_to((x, y));
    p.line_to((x + w, y));
    p.line_to((x + w, y + h));
    p.line_to((x, y + h));
    p.close_path();
    p
}

fn placed(id: u64, path: BezPath) -> PlacedPath {
    PlacedPath {
        path,
        source: PathRef {
            object: ObjectId(id),
            path_index: 0,
        },
    }
}

#[test]
fn align_to_margin_is_inside() {
    let out = plan(&[placed(1, rect_path(5.0, 5.0, 10.0, 10.0))], &settings());
    assert!(out.is_ok(), "{out:?}");
}

#[test]
fn just_outside_margin_is_refused() {
    let out = plan(&[placed(1, rect_path(4.99, 5.0, 10.0, 10.0))], &settings());
    assert_eq!(
        out,
        Err(PlanError::OutOfArea {
            objects: vec![ObjectId(1)]
        })
    );
}

#[test]
fn out_of_area_names_objects() {
    let input = vec![
        placed(5, rect_path(-1.0, 10.0, 10.0, 10.0)),
        placed(1, rect_path(10.0, 10.0, 10.0, 10.0)),
        placed(2, rect_path(10.0, 390.0, 10.0, 10.0)),
        placed(5, rect_path(300.0, 10.0, 10.0, 10.0)),
    ];
    let err = plan(&input, &settings()).unwrap_err();
    assert_eq!(
        err,
        PlanError::OutOfArea {
            objects: vec![ObjectId(2), ObjectId(5)]
        }
    );
    assert!(!err.to_string().contains('\u{2014}'));
}

/// A MoveTo with no drawing after it moves no blade: it does not count
/// for the area check, wherever it lies.
#[test]
fn a_stray_move_outside_the_area_is_ignored() {
    for stray in [
        // before the drawing, followed by another move
        {
            let mut p = BezPath::new();
            p.move_to((-50.0, -50.0));
            p.extend(rect_path(10.0, 10.0, 10.0, 10.0));
            p
        },
        // after the drawing, at the end of the path
        {
            let mut p = rect_path(10.0, 10.0, 10.0, 10.0);
            p.move_to((500.0, 500.0));
            p
        },
        // followed by a close only
        {
            let mut p = rect_path(10.0, 10.0, 10.0, 10.0);
            p.move_to((500.0, 500.0));
            p.close_path();
            p
        },
    ] {
        let out = plan(&[placed(1, stray.clone())], &settings());
        let out = out.unwrap_or_else(|e| panic!("{e}: {stray:?}"));
        assert_eq!(out.toolpaths.len(), 1);
    }
}

/// The MoveTo that starts a drawn line is where the blade goes down: it
/// is checked.
#[test]
fn a_move_that_starts_a_line_outside_the_area_is_refused() {
    let mut p = BezPath::new();
    p.move_to((1.0, 10.0));
    p.line_to((20.0, 10.0));
    assert_eq!(
        plan(&[placed(1, p)], &settings()),
        Err(PlanError::OutOfArea {
            objects: vec![ObjectId(1)]
        })
    );
}

#[test]
fn curve_bulging_out_of_area_is_caught() {
    // control points inside, but circle edge pokes out: area check uses flattened points
    let c = Circle::new((8.0, 100.0), 5.0).to_path(0.01);
    let out = plan(&[placed(3, c)], &settings());
    assert_eq!(
        out,
        Err(PlanError::OutOfArea {
            objects: vec![ObjectId(3)]
        })
    );
}

#[test]
fn empty_is_refused() {
    assert_eq!(plan(&[], &settings()), Err(PlanError::Empty));
    assert_eq!(
        plan(&[placed(1, BezPath::new())], &settings()),
        Err(PlanError::Empty)
    );
}

#[test]
fn nearest_neighbour_order() {
    let input = vec![
        placed(200, rect_path(200.0, 10.0, 10.0, 10.0)),
        placed(10, rect_path(10.0, 10.0, 10.0, 10.0)),
        placed(100, rect_path(100.0, 10.0, 10.0, 10.0)),
    ];
    let out = plan(&input, &settings()).unwrap();
    let ids: Vec<u64> = out.toolpaths.iter().map(|t| t.source.object.0).collect();
    assert_eq!(ids, vec![10, 100, 200]);
}

#[test]
fn overcut_extends_closed_square_in_plan() {
    let mut s = settings();
    s.overcut_mm = 0.5;
    let out = plan(&[placed(1, rect_path(10.0, 10.0, 10.0, 10.0))], &s).unwrap();
    let t = &out.toolpaths[0];
    assert!(t.closed);
    assert!((length(&t.points) - 40.5).abs() < 1e-9);
    // Counter-clockwise from the corner nearest the home: down the left
    // side first, so the overcut runs down from (10, 10) too.
    assert_eq!(t.points[0], Point::new(10.0, 10.0));
    assert_eq!(t.points[1], Point::new(10.0, 20.0));
    assert_eq!(*t.points.last().unwrap(), Point::new(10.0, 10.5));
    assert!((out.cut_mm - 40.5).abs() < 1e-9);
}

#[test]
fn open_paths_get_no_overcut() {
    let mut s = settings();
    s.overcut_mm = 0.5;
    let mut p = BezPath::new();
    p.move_to((10.0, 10.0));
    p.line_to((30.0, 10.0));
    let out = plan(&[placed(1, p)], &s).unwrap();
    assert_eq!(out.toolpaths[0].points.len(), 2);
    assert!((out.cut_mm - 20.0).abs() < 1e-9);
}

#[test]
fn travel_and_cut_totals() {
    let mut s = settings();
    s.passes = 2;
    let input = vec![
        placed(1, rect_path(10.0, 10.0, 10.0, 10.0)),
        placed(2, rect_path(40.0, 10.0, 10.0, 10.0)),
    ];
    let out = plan(&input, &s).unwrap();
    // Each square is one toolpath with two chained laps.
    assert_eq!(out.toolpaths.len(), 2);
    assert!(out.toolpaths.iter().all(|t| t.laps == 2 && t.pass == 1));
    assert!((out.cut_mm - 160.0).abs() < 1e-9);
    // The entry DP enters the first square at (20,20), so it ends heading
    // +x and the second square, entered at (40,20), needs no blade turn:
    // origin -> (20,20); (20,20) -> (40,20)
    assert_eq!(out.toolpaths[0].points[0], Point::new(20.0, 20.0));
    assert_eq!(out.toolpaths[1].points[0], Point::new(40.0, 20.0));
    let expected = Point::ZERO.distance(Point::new(20.0, 20.0)) + 20.0;
    assert!((out.travel_mm - expected).abs() < 1e-9, "{}", out.travel_mm);
}

#[test]
fn closed_passes_chain_in_the_plan() {
    let mut s = settings();
    s.overcut_mm = 0.5;
    s.passes = 3;
    let out = plan(&[placed(1, rect_path(10.0, 10.0, 10.0, 10.0))], &s).unwrap();
    assert_eq!(out.toolpaths.len(), 1);
    let t = &out.toolpaths[0];
    assert_eq!((t.pass, t.laps), (1, 3));
    assert!((out.cut_mm - 120.5).abs() < 1e-9, "{}", out.cut_mm);
    assert!((length(t.lap()) - 40.0).abs() < 1e-9);
}

#[test]
fn unchained_closed_passes_are_lifted_laps() {
    // Ruling F6: with `chain_closed_passes` off, closed passes are separate
    // lifted laps, each with its own overcut, as before.
    let mut s = settings();
    s.overcut_mm = 0.5;
    s.passes = 3;
    s.chain_closed_passes = false;
    let out = plan(&[placed(1, rect_path(10.0, 10.0, 10.0, 10.0))], &s).unwrap();
    assert_eq!(out.toolpaths.len(), 3);
    assert_eq!(
        out.toolpaths
            .iter()
            .map(|t| (t.pass, t.laps))
            .collect::<Vec<_>>(),
        [(1, 1), (2, 1), (3, 1)]
    );
    for t in &out.toolpaths {
        assert!((length(&t.points) - 40.5).abs() < 1e-9);
        assert_eq!(t.points[0], out.toolpaths[0].points[0]);
    }
    assert!((out.cut_mm - 121.5).abs() < 1e-9, "{}", out.cut_mm);
}

#[test]
fn reversed_even_passes_exit_where_the_last_pass_really_ends() {
    // The order predicts the exit of a ring cut with an even number of
    // reversed passes: the entry, coming back along the first edge. This
    // ties the prediction to the planned points, so moving the overcut in
    // `passes` breaks it.
    let mut s = settings();
    s.overcut_mm = 0.5;
    s.passes = 2;
    s.reverse_alternate_passes = true;
    let input = [
        placed(1, rect_path(10.0, 10.0, 10.0, 10.0)),
        placed(2, rect_path(40.0, 10.0, 10.0, 10.0)),
    ];
    let out = plan(&input, &s).unwrap();
    assert_eq!(out.toolpaths.len(), 4);
    let (first, last) = (&out.toolpaths[0], &out.toolpaths[1]);
    assert_eq!(last.source, first.source);
    assert_eq!((first.pass, last.pass), (1, 2));
    let p0 = first.points[0];
    let n = last.points.len();
    let end = last.points[n - 1];
    // The last pass ends at the entry P0, not at the overcut end.
    assert_eq!(end, p0);
    assert_ne!(end, *first.points.last().unwrap());
    // The predicted exit is that real end, with the real last heading.
    let unit = flatcraft_path::order::Unit::new(first, &s);
    let entry = unit
        .candidates
        .iter()
        .find(|e| e.at == p0)
        .expect("the entry is a candidate");
    assert_eq!(entry.exit, end);
    let real = (end - last.points[n - 2]).normalize();
    assert!(
        (entry.exit_heading - real).hypot() < 1e-12,
        "{:?} != {real:?}",
        entry.exit_heading
    );
    // The travel to the next ring starts at that real end.
    let next = &out.toolpaths[2];
    assert_ne!(next.source, first.source);
    let legs: Vec<f64> = out
        .toolpaths
        .windows(2)
        .map(|w| w[0].points.last().unwrap().distance(w[1].points[0]))
        .collect();
    assert_eq!(legs[1], p0.distance(next.points[0]));
    let travel = s.home.distance(p0) + legs.iter().sum::<f64>();
    assert!((out.travel_mm - travel).abs() < 1e-9, "{}", out.travel_mm);
}

#[test]
fn circle_becomes_closed_polygon() {
    let c = Circle::new((100.0, 100.0), 10.0).to_path(0.001);
    let out = plan(&[placed(1, c)], &settings()).unwrap();
    assert_eq!(out.toolpaths.len(), 1);
    let t = &out.toolpaths[0];
    assert!(t.closed);
    assert_eq!(t.points.first(), t.points.last());
}

#[test]
fn reversed_closed_pass_keeps_overcut_overlap() {
    let mut s = settings();
    s.overcut_mm = 0.5;
    s.passes = 2;
    s.reverse_alternate_passes = true;
    let out = plan(&[placed(1, rect_path(10.0, 10.0, 10.0, 10.0))], &s).unwrap();
    assert_eq!(out.toolpaths.len(), 2);
    let (a, b) = (&out.toolpaths[0], &out.toolpaths[1]);
    assert_eq!((a.pass, b.pass), (1, 2));
    assert_eq!(b.points[0], *a.points.last().unwrap());
    assert_eq!(b.points[1], Point::new(10.0, 10.0));
    assert_eq!(*b.points.last().unwrap(), Point::new(10.0, 10.0));
    assert!((length(&b.points) - 40.5).abs() < 1e-9);
    for corner in [(20.0, 10.0), (20.0, 20.0), (10.0, 20.0)] {
        assert!(b.points.contains(&Point::new(corner.0, corner.1)));
    }
    assert!((out.cut_mm - 81.0).abs() < 1e-9);
    // pass 2 starts where pass 1 ended: no travel after the first approach
    assert!((out.travel_mm - Point::ZERO.distance(Point::new(10.0, 10.0))).abs() < 1e-9);
}

#[test]
fn two_closed_subpaths_stay_two_rings() {
    let mut o = rect_path(10.0, 10.0, 30.0, 30.0);
    o.extend(rect_path(20.0, 20.0, 10.0, 10.0));
    let out = plan(&[placed(7, o)], &settings()).unwrap();
    assert_eq!(out.toolpaths.len(), 2);
    assert!(
        out.toolpaths
            .iter()
            .all(|t| t.closed && t.source.object == ObjectId(7))
    );
}

#[test]
fn nan_input_is_out_of_area() {
    let mut p = BezPath::new();
    p.move_to((10.0, 10.0));
    p.line_to((f64::NAN, 20.0));
    assert_eq!(
        plan(&[placed(4, p)], &settings()),
        Err(PlanError::OutOfArea {
            objects: vec![ObjectId(4)]
        })
    );
}

#[test]
fn close_right_after_move_is_dropped() {
    let mut p = BezPath::new();
    p.move_to((10.0, 10.0));
    p.close_path();
    assert_eq!(
        plan(&[placed(1, p.clone())], &settings()),
        Err(PlanError::Empty)
    );
    p.extend(rect_path(20.0, 20.0, 5.0, 5.0));
    assert_eq!(
        plan(&[placed(1, p)], &settings()).unwrap().toolpaths.len(),
        1
    );
}

#[test]
fn flat_ring_becomes_open_cut() {
    // a "ring" along one line collapses to [a, c, a]: the 20 mm line is still cut, once
    let mut p = BezPath::new();
    p.move_to((10.0, 10.0));
    p.line_to((20.0, 10.0));
    p.line_to((30.0, 10.0));
    p.close_path();
    let mut s = settings();
    s.overcut_mm = 0.5;
    let out = plan(&[placed(1, p)], &s).unwrap();
    assert_eq!(out.toolpaths.len(), 1);
    let t = &out.toolpaths[0];
    assert!(!t.closed);
    assert_eq!(
        t.points,
        vec![Point::new(10.0, 10.0), Point::new(30.0, 10.0)]
    );
    assert!((out.cut_mm - 20.0).abs() < 1e-9);
}

#[test]
fn zero_length_ring_is_dropped() {
    // a ring far below the flatten tolerance collapses to [a, a]
    let mut p = BezPath::new();
    p.move_to((10.0, 10.0));
    p.line_to((10.0005, 10.0));
    p.line_to((10.0, 10.0005));
    p.close_path();
    assert_eq!(
        plan(&[placed(1, p.clone())], &settings()),
        Err(PlanError::TooShort {
            dropped: 1,
            min_cut_mm: 0.025
        })
    );
    // With no shortest cut there is nothing to be shorter than.
    let mut s = settings();
    s.min_cut_mm = 0.0;
    assert_eq!(plan(&[placed(1, p)], &s), Err(PlanError::Empty));
}

#[test]
fn invalid_settings_message_is_readable() {
    let msg = PlanError::InvalidSettings {
        field: SettingsField::FlattenTolerance,
        value: f64::NAN,
    }
    .to_string();
    assert_eq!(
        msg,
        "The flatten tolerance must be a number from 0.001 to 1 mm (got NaN)."
    );
    for (field, label) in [
        (SettingsField::JoinTolerance, "join tolerance"),
        (SettingsField::Overcut, "overcut"),
        (SettingsField::Passes, "number of passes"),
        (SettingsField::CuttingArea, "cutting area"),
    ] {
        let msg = PlanError::InvalidSettings { field, value: -1.0 }.to_string();
        assert!(msg.starts_with(&format!("The {label} must")), "{msg}");
        assert!(!msg.contains('\u{2014}') && !msg.contains('_'), "{msg}");
    }
}

fn invalid(s: PipelineSettings, field: SettingsField) {
    let out = plan(&[placed(1, rect_path(10.0, 10.0, 10.0, 10.0))], &s);
    match out {
        Err(PlanError::InvalidSettings { field: f, .. }) => {
            assert_eq!(f, field);
            assert!(
                !PlanError::InvalidSettings {
                    field: f,
                    value: 0.0
                }
                .to_string()
                .contains('\u{2014}')
            );
        }
        other => panic!("expected InvalidSettings({field:?}), got {other:?}"),
    }
}

#[test]
fn zero_flatten_tolerance_is_refused() {
    let mut s = settings();
    s.flatten_tolerance_mm = 0.0;
    invalid(s, SettingsField::FlattenTolerance);
}

#[test]
fn bad_flatten_tolerances_are_refused() {
    for v in [-0.01, f64::NAN, f64::INFINITY, 0.0005] {
        let mut s = settings();
        s.flatten_tolerance_mm = v;
        invalid(s, SettingsField::FlattenTolerance);
    }
}

#[test]
fn bad_join_tolerances_are_refused() {
    for v in [0.0, -1.0, f64::NAN, f64::INFINITY, 0.0005] {
        let mut s = settings();
        s.join_tolerance_mm = v;
        invalid(s, SettingsField::JoinTolerance);
    }
}

#[test]
fn minimum_tolerances_are_accepted() {
    let mut s = settings();
    s.flatten_tolerance_mm = 0.001;
    s.join_tolerance_mm = 0.001;
    assert!(plan(&[placed(1, rect_path(10.0, 10.0, 10.0, 10.0))], &s).is_ok());
}

#[test]
fn bad_overcut_is_refused() {
    for v in [-0.1, f64::NAN, f64::INFINITY] {
        let mut s = settings();
        s.overcut_mm = v;
        invalid(s, SettingsField::Overcut);
    }
}

#[test]
fn zero_passes_is_refused() {
    let mut s = settings();
    s.passes = 0;
    invalid(s, SettingsField::Passes);
}

#[test]
fn bad_cutting_area_is_refused() {
    for r in [
        Rect::new(5.0, 5.0, 5.0, 100.0),
        Rect::new(5.0, 5.0, 100.0, 4.0),
        Rect::new(f64::NAN, 5.0, 100.0, 100.0),
        Rect::new(5.0, 5.0, f64::INFINITY, 100.0),
    ] {
        let mut s = settings();
        s.cutting_area = r;
        invalid(s, SettingsField::CuttingArea);
    }
}

#[test]
fn overcut_larger_than_the_ring_is_one_lap() {
    // Found by closed_rings_stay_closed: a triangle whose requested overcut
    // (2.49 x its first edge) exceeds its perimeter. The pipeline caps at one lap.
    // Shrunk to 4 % so the overcut stays below the 5 mm limit.
    let k = 0.04;
    let pts = [
        (150.0 + k * 24.63864338450413, 200.0),
        (150.0 - k * 13.237620590007365, 200.0 + k * 22.93),
        (150.0 - k * 2.5, 200.0 - k * 4.330127018922193),
    ];
    let mut path = BezPath::new();
    path.move_to(pts[0]);
    path.line_to(pts[1]);
    path.line_to(pts[2]);
    path.close_path();
    let mut ring: Vec<Point> = pts.iter().map(|&p| p.into()).collect();
    ring.push(ring[0]);
    let perimeter = length(&ring);
    let mut s = settings();
    s.flatten_tolerance_mm = 0.001;
    s.overcut_mm = 2.5 * ring[0].distance(ring[1]);
    assert!(s.overcut_mm > perimeter);
    let out = plan(&[placed(1, path)], &s).unwrap();
    let t = &out.toolpaths[0];
    assert!(t.closed);
    assert!((length(&t.points) - 2.0 * perimeter).abs() < 1e-6);
    // The order may start the ring at another corner: one full lap of
    // overcut ends where the cut started.
    assert!(ring.contains(&t.points[0]));
    assert!(t.points.last().unwrap().distance(t.points[0]) < 1e-9);
}

/// The seed of every property run in CI, as `CI_SEED` in
/// flatcraft-path's `tests/support/shapes.rs`: CI draws the same cases on
/// every run and every OS, so a red run is real and repeats. A failure
/// still writes its `cc` line to the `proptest-regressions` file, which
/// replays first.
const CI_SEED: u64 = 0x5eed_f1a7_c4af_7016;

/// The proptest settings of a CI property run of `cases` cases.
fn ci_config(cases: u32) -> proptest::test_runner::Config {
    proptest::test_runner::Config {
        cases,
        rng_seed: proptest::test_runner::RngSeed::Fixed(CI_SEED),
        ..proptest::test_runner::Config::default()
    }
}

proptest! {
    #![proptest_config(ci_config(256))]
    #[test]
    fn closed_rings_stay_closed(
        radii in proptest::collection::vec(5.0f64..40.0, 3..64),
        overcut_factor in 0.0f64..2.5,
    ) {
        // star-shaped polygon: increasing angles, so it is simple
        let n = radii.len();
        let pts: Vec<Point> = radii
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let a = std::f64::consts::TAU * i as f64 / n as f64;
                Point::new(150.0 + r * a.cos(), 200.0 + r * a.sin())
            })
            .collect();
        let mut path = BezPath::new();
        path.move_to(pts[0]);
        for p in &pts[1..] {
            path.line_to(*p);
        }
        path.close_path();
        let mut ring = pts.clone();
        ring.push(pts[0]);
        // overcut up to 2.5x the first edge, so it often crosses a corner,
        // but never above the pipeline's limit (it refuses larger ones)
        let overcut = (overcut_factor * ring[0].distance(ring[1]))
            .min(flatcraft_core::limits::MAX_OVERCUT_MM);
        // the plan merges collinear points with the same tolerance
        let ring = flatcraft_path::flatten::merge_collinear(&ring, 0.001);
        let perimeter = length(&ring);

        let mut s = settings();
        s.overcut_mm = overcut;
        s.flatten_tolerance_mm = 0.001;
        let out = plan(&[placed(1, path)], &s).unwrap();
        prop_assert_eq!(out.toolpaths.len(), 1);
        let t = &out.toolpaths[0];
        prop_assert!(t.closed);
        // The order turns the ring counter-clockwise and may start it at
        // any source vertex, so the expectations follow its own lap.
        let lap = t.lap();
        prop_assert_eq!(lap.first(), lap.last());
        prop_assert!(flatcraft_path::containment::signed_area(lap) < 0.0);
        prop_assert!(pts.contains(&t.points[0]));
        prop_assert!((length(lap) - perimeter).abs() < 1e-9);
        // the overcut is capped at one lap of the ring, and the generator can
        // ask for more than that on a small polygon
        prop_assert!(length(&t.points) >= perimeter + overcut.min(perimeter) - 1e-6);
        let expect = point_at(lap, overcut);
        prop_assert!(t.points.last().unwrap().distance(expect) < 1e-9);
        // against the unmerged source ring, in the same direction and from
        // the same start
        let mut src = pts.clone();
        if flatcraft_path::containment::signed_area(&src) > 0.0 {
            src[1..].reverse();
        }
        let at = src.iter().position(|p| *p == t.points[0]).unwrap();
        src.rotate_left(at);
        src.push(src[0]);
        let expect_src = point_at(&src, overcut);
        prop_assert!(t.points.last().unwrap().distance(expect_src) <= 2.0 * 0.001);
    }

    #[test]
    fn rings_stay_closed_with_merge_and_reversed_passes(
        radii in proptest::collection::vec(5.0f64..40.0, 3..16),
        overcut in 0.0f64..1.0,
    ) {
        let n = radii.len();
        let mut path = BezPath::new();
        for (i, r) in radii.iter().enumerate() {
            let a = std::f64::consts::TAU * i as f64 / n as f64;
            let p = Point::new(150.0 + r * a.cos(), 200.0 + r * a.sin());
            if i == 0 { path.move_to(p) } else { path.line_to(p) }
        }
        path.close_path();
        let mut s = settings();
        s.overcut_mm = overcut;
        s.passes = 2;
        s.reverse_alternate_passes = true;
        let out = plan(&[placed(1, path)], &s).unwrap();
        prop_assert_eq!(out.toolpaths.len(), 2);
        let (a, b) = (&out.toolpaths[0], &out.toolpaths[1]);
        prop_assert!(a.closed && b.closed);
        prop_assert_eq!(a.points.first(), b.points.last());
        prop_assert_eq!(a.points.last(), b.points.first());
        let mut rev = b.points.clone();
        rev.reverse();
        prop_assert_eq!(&a.points, &rev);
    }
}

#[test]
fn huge_tolerances_and_overcut_are_refused() {
    let mut s = settings();
    s.flatten_tolerance_mm = 50.0;
    invalid(s, SettingsField::FlattenTolerance);
    let mut s = settings();
    s.join_tolerance_mm = 50.0;
    invalid(s, SettingsField::JoinTolerance);
    let mut s = settings();
    s.overcut_mm = 80.0;
    invalid(s, SettingsField::Overcut);
}

#[test]
fn travel_starts_at_the_device_home() {
    // The grid starts 10 mm right and 20 mm down from the media corner, so
    // the device home is at -10,-20 in app coordinates.
    let mut s = settings();
    s.home = Point::new(-10.0, -20.0);
    let out = plan(&[placed(1, rect_path(20.0, 30.0, 10.0, 10.0))], &s).unwrap();
    let expected = Point::new(-10.0, -20.0).distance(Point::new(20.0, 30.0));
    assert!((out.travel_mm - expected).abs() < 1e-9, "{}", out.travel_mm);
}

#[test]
fn the_first_path_is_the_one_nearest_the_home() {
    let mut s = settings();
    s.home = Point::new(300.0, 0.0);
    let out = plan(
        &[
            placed(1, rect_path(10.0, 10.0, 10.0, 10.0)),
            placed(2, rect_path(270.0, 10.0, 10.0, 10.0)),
        ],
        &s,
    )
    .unwrap();
    assert_eq!(out.toolpaths[0].source.object, ObjectId(2));
}

#[test]
fn lap_is_the_first_ring_without_overcut_in_every_pass() {
    let mut s = settings();
    s.overcut_mm = 0.5;
    for (passes, reverse) in [1, 2, 3].into_iter().flat_map(|n| [(n, false), (n, true)]) {
        s.passes = passes;
        s.reverse_alternate_passes = reverse;
        let input = [
            placed(1, rect_path(10.0, 10.0, 10.0, 10.0)),
            placed(2, Circle::new((60.0, 60.0), 5.0).to_path(0.1)),
        ];
        let out = plan(&input, &s).unwrap();
        // Without reverse each ring is one toolpath of chained laps.
        let per_ring = if reverse { passes } else { 1 };
        assert_eq!(out.toolpaths.len(), 2 * per_ring as usize);
        for t in &out.toolpaths {
            let lap = t.lap();
            assert_eq!(
                lap.first(),
                lap.last(),
                "reverse {reverse}, pass {}",
                t.pass
            );
            assert_eq!(t.laps, passes / per_ring);
            // the ring is one lap of the toolpath without the 0.5 mm overcut
            assert!(
                (f64::from(t.laps) * length(lap) - (length(&t.points) - 0.5)).abs() < 1e-9,
                "reverse {reverse}, pass {}",
                t.pass
            );
        }
        let square = &out.toolpaths[0];
        assert_eq!(square.lap().len(), 5);
    }
}

#[test]
fn lap_of_an_open_path_is_the_whole_path() {
    let mut p = BezPath::new();
    p.move_to((10.0, 10.0));
    p.line_to((20.0, 10.0));
    p.line_to((20.0, 30.0));
    let mut s = settings();
    s.passes = 2;
    s.reverse_alternate_passes = true;
    let out = plan(&[placed(1, p)], &s).unwrap();
    for t in &out.toolpaths {
        assert_eq!(t.lap(), &t.points[..]);
    }
}

/// Structural: the default run restates `points` with `seg = [WASTE_SEG, 0, 1, ..]`.
#[test]
fn default_run_is_the_points_with_their_segments() {
    let out = plan(&[placed(1, rect_path(10.0, 10.0, 10.0, 10.0))], &settings()).unwrap();
    let t = &out.toolpaths[0];
    assert_eq!(t.axis, None);
    let runs = t.runs();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].points, t.points);
    assert_eq!(
        runs[0].seg,
        vec![flatcraft_path::WASTE_SEG, 0, 1, 2, 3],
        "moving to points[j] executes segment j - 1"
    );
    assert_eq!(out.compensation, flatcraft_path::AppliedCompensation::Tip);
    assert_eq!(
        (t.laps, t.keep, t.kind),
        (
            1,
            // A lone closed ring is a piece (Ruling M2-P13).
            flatcraft_path::KeepSide::Inside,
            flatcraft_path::ToolpathKind::Cut
        )
    );
}

/// Structural: `runs()` returns explicit axis runs unchanged.
#[test]
fn explicit_axis_runs_are_returned_as_they_are() {
    let mut out = plan(&[placed(1, rect_path(10.0, 10.0, 10.0, 10.0))], &settings()).unwrap();
    let t = &mut out.toolpaths[0];
    let runs = vec![
        flatcraft_path::AxisRun {
            points: vec![Point::new(10.0, 10.0), Point::new(20.0, 10.0)],
            seg: vec![flatcraft_path::WASTE_SEG, 0],
            speed: Vec::new(),
        },
        flatcraft_path::AxisRun {
            points: vec![Point::new(20.0, 10.0), Point::new(20.0, 20.0)],
            seg: vec![flatcraft_path::WASTE_SEG, 1],
            speed: Vec::new(),
        },
    ];
    t.axis = Some(runs.clone());
    assert_eq!(t.runs(), runs);
}

#[test]
fn plan_sets_the_keep_side_of_every_toolpath() {
    // Object 1: an outline with a hole. Object 2: a piece on object 1's
    // hole-free band, and an open line. Pieces is the default mode.
    let mut frame = rect_path(10.0, 10.0, 100.0, 100.0);
    frame.extend(rect_path(40.0, 40.0, 20.0, 20.0));
    let mut line = BezPath::new();
    line.move_to((200.0, 20.0));
    line.line_to((220.0, 20.0));
    let out = plan(
        &[
            placed(1, frame),
            placed(2, rect_path(15.0, 15.0, 10.0, 10.0)),
            placed(3, line),
        ],
        &settings(),
    )
    .unwrap();
    let side = |x: f64, y: f64| {
        out.toolpaths
            .iter()
            .find(|t| t.lap().contains(&Point::new(x, y)))
            .map(|t| t.keep)
            .unwrap()
    };
    assert_eq!(side(10.0, 10.0), KeepSide::Inside, "outline");
    assert_eq!(side(40.0, 40.0), KeepSide::Outside, "hole");
    assert_eq!(
        side(15.0, 15.0),
        KeepSide::Inside,
        "piece of another object"
    );
    assert_eq!(side(200.0, 20.0), KeepSide::Both, "open line");
}

fn poly_path(pts: &[(f64, f64)]) -> BezPath {
    let mut p = BezPath::new();
    p.move_to(pts[0]);
    for &q in &pts[1..] {
        p.line_to(q);
    }
    p.close_path();
    p
}

/// An L whose only concave corner is (60, 60).
const L: [(f64, f64); 6] = [
    (40.0, 40.0),
    (80.0, 40.0),
    (80.0, 60.0),
    (60.0, 60.0),
    (60.0, 80.0),
    (40.0, 80.0),
];

#[test]
fn all_rings_follow_direction() {
    use flatcraft_core::geometry::RingDirection;
    use flatcraft_path::containment::signed_area;
    // An outline with a hole, a piece in the hole, a circle drawn the
    // other way round and an L.
    let mut frame = rect_path(10.0, 10.0, 100.0, 100.0);
    frame.extend(rect_path(30.0, 30.0, 60.0, 60.0));
    frame.extend(rect_path(50.0, 50.0, 10.0, 10.0));
    let circle = Circle::new((200.0, 200.0), 20.0)
        .to_path(0.01)
        .reverse_subpaths();
    let input = [
        placed(1, frame),
        placed(2, circle),
        placed(3, poly_path(&L.map(|(x, y)| (x + 100.0, y + 200.0)))),
    ];
    for (dir, sign) in [(RingDirection::Ccw, -1.0), (RingDirection::Cw, 1.0)] {
        let mut s = settings();
        s.direction = dir;
        s.overcut_mm = 0.5;
        let out = plan(&input, &s).unwrap();
        assert_eq!(out.toolpaths.len(), 5);
        for t in &out.toolpaths {
            assert!(t.closed);
            assert!(signed_area(t.lap()) * sign > 0.0, "{dir:?}: {:?}", t.lap());
        }
    }
}

#[test]
fn outline_starts_on_a_waste_side_corner() {
    use flatcraft_path::rings::extension_in_waste;
    // The home sits next to the L's concave corner, the nearest vertex by
    // far; its extension runs into the piece, so the cut starts elsewhere.
    let mut s = settings();
    s.home = Point::new(62.0, 62.0);
    let out = plan(&[placed(1, poly_path(&L))], &s).unwrap();
    let t = &out.toolpaths[0];
    assert_eq!(t.keep, KeepSide::Inside);
    assert_ne!(t.points[0], Point::new(60.0, 60.0));
    assert!(extension_in_waste(t.lap(), 0, KeepSide::Inside));
    // Of the waste-side corners, the nearest by travel.
    assert_eq!(t.points[0], Point::new(60.0, 80.0));
}

#[test]
fn hole_avoids_kept_side_corner_when_possible() {
    use flatcraft_path::rings::extension_in_waste;
    // An L hole in a frame. Its convex corners point into the piece; only
    // the concave corner (60, 60) runs out into the falling-out waste, and
    // it is the farthest corner from the home.
    let mut frame = rect_path(20.0, 20.0, 100.0, 100.0);
    frame.extend(poly_path(&L));
    let out = plan(&[placed(1, frame)], &settings()).unwrap();
    let hole = &out.toolpaths[0];
    assert_eq!(hole.keep, KeepSide::Outside);
    assert_eq!(hole.points[0], Point::new(60.0, 60.0));
    assert!(extension_in_waste(hole.lap(), 0, KeepSide::Outside));
    assert_eq!(out.toolpaths[1].keep, KeepSide::Inside);
}

#[test]
fn sub_resolution_line_is_dropped_and_counted() {
    // 0.02 mm: longer than the join tolerance, shorter than half a step
    // of a 20 units per mm plotter.
    let mut short = BezPath::new();
    short.move_to((50.0, 50.0));
    short.line_to((50.02, 50.0));
    let input = [
        placed(1, short),
        placed(2, rect_path(10.0, 10.0, 10.0, 10.0)),
    ];
    let s = settings();
    assert_eq!(s.min_cut_mm, 0.025);
    let out = plan(&input, &s).unwrap();
    assert_eq!(out.dropped_short, 1);
    assert_eq!(out.toolpaths.len(), 1);
    assert_eq!(out.toolpaths[0].source.object, ObjectId(2));
    // With no shortest cut the line stays.
    let mut s = settings();
    s.min_cut_mm = 0.0;
    let out = plan(&input, &s).unwrap();
    assert_eq!((out.dropped_short, out.toolpaths.len()), (0, 2));
}

#[test]
fn only_short_paths_are_refused_with_their_count() {
    let line = |x: f64| {
        let mut p = BezPath::new();
        p.move_to((x, 50.0));
        p.line_to((x + 0.02, 50.0));
        p
    };
    let err = plan(&[placed(1, line(50.0)), placed(2, line(60.0))], &settings()).unwrap_err();
    assert_eq!(
        err,
        PlanError::TooShort {
            dropped: 2,
            min_cut_mm: 0.025
        }
    );
    assert_eq!(
        err.to_string(),
        "there is nothing to cut: all 2 cut paths are shorter than 0.025 mm"
    );
    let one = plan(&[placed(1, line(50.0))], &settings()).unwrap_err();
    assert_eq!(
        one.to_string(),
        "there is nothing to cut: the only cut path is shorter than 0.025 mm"
    );
}

#[test]
fn bad_min_cut_is_refused() {
    for v in [-0.1, f64::NAN, f64::INFINITY] {
        let mut s = settings();
        s.min_cut_mm = v;
        invalid(s, SettingsField::MinCut);
    }
}

/// Structural: restates the spec defaults.
#[test]
fn with_defaults_uses_the_spec_defaults() {
    use flatcraft_core::geometry::RingDirection;
    let area = Rect::new(0.0, 0.0, 200.0, 300.0);
    let s = PipelineSettings::with_defaults(area, Point::new(-3.0, -4.0));
    assert_eq!(s.cutting_area, area);
    assert_eq!(s.home, Point::new(-3.0, -4.0));
    assert_eq!((s.flatten_tolerance_mm, s.join_tolerance_mm), (0.01, 0.01));
    assert_eq!(
        (s.overcut_mm, s.passes, s.reverse_alternate_passes),
        (0.5, 1, false)
    );
    assert_eq!(s.direction, RingDirection::Ccw);
    assert!(!s.monotonic_feed);
    assert!(s.chain_closed_passes);
    assert_eq!(s.strategy, flatcraft_path::StrategySettings::default());
    assert_eq!(s.min_cut_mm, 0.025);
}

/// Wall-clock check (Ruling F30) of the whole pipeline on a large, dense
/// job (20000 overlapping squares): run by hand with --ignored.
/// The counters are the real check; this one only catches a gross slowdown.
/// Measured 1.5 to 1.9 s with the improvement scoring crossings (Apple
/// silicon, test profile, load about 50; 0.42 s on a quieter machine),
/// with single runs up to 4.2 s at load 58, so the bound is about 3 times
/// the busy measured time: 5.7 s.
#[test]
#[ignore = "wall-clock perf check, run by hand with --ignored"]
fn plan_of_20000_squares_is_fast() {
    let mut seed = 11u64;
    let mut next = || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    let input: Vec<PlacedPath> = (0..20_000)
        .map(|k| {
            let (x, y) = (10.0 + next() * 270.0, 10.0 + next() * 370.0);
            placed(k, rect_path(x, y, 0.5 + next() * 2.0, 0.5 + next() * 2.0))
        })
        .collect();
    let t0 = std::time::Instant::now();
    let out = plan(&input, &settings()).unwrap();
    let secs = t0.elapsed().as_secs_f64();
    assert_eq!(out.toolpaths.len(), 20_000);
    assert!(secs < 5.7, "{secs} s");
}

// ---------------------------------------------------------------- shape lines

#[test]
fn shape_lines_are_the_polylines_the_plan_cuts() {
    // A circle and an open zig-zag: the export reads the same polylines as
    // the cut, before the order, the overcut and the passes.
    let mut zig = BezPath::new();
    zig.move_to((20.0, 20.0));
    zig.line_to((30.0, 25.0));
    zig.line_to((40.0, 20.0));
    let paths = [
        Circle::new((100.0, 100.0), 20.0).to_path(0.1),
        zig,
        rect_path(150.0, 150.0, 30.0, 10.0),
    ];
    let s = settings();
    let mut lines = Vec::new();
    for p in &paths {
        lines.extend(flatcraft_path::shape_lines(
            p,
            s.flatten_tolerance_mm,
            s.join_tolerance_mm,
        ));
    }
    let input: Vec<PlacedPath> = paths
        .iter()
        .enumerate()
        .map(|(i, p)| placed(i as u64 + 1, p.clone()))
        .collect();
    let cut = plan(&input, &s).unwrap();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines.iter().filter(|l| l.closed).count(), 2);
    for line in &lines {
        // Every line of the export is a lap of the cut, maybe rotated or
        // reversed: the same set of points.
        let mut ours: Vec<(i64, i64)> = line
            .points
            .iter()
            .map(|p| ((p.x * 1e6) as i64, (p.y * 1e6) as i64))
            .collect();
        if line.closed {
            ours.pop();
        }
        ours.sort();
        let found = cut.toolpaths.iter().any(|t| {
            let lap = t.lap();
            let mut theirs: Vec<(i64, i64)> = lap
                .iter()
                .map(|p| ((p.x * 1e6) as i64, (p.y * 1e6) as i64))
                .collect();
            if t.closed {
                theirs.pop();
            }
            theirs.sort();
            theirs == ours
        });
        assert!(found, "{line:?}");
    }
}

#[test]
fn shape_lines_drop_a_ring_without_length() {
    let mut dot = BezPath::new();
    dot.move_to((10.0, 10.0));
    dot.line_to((10.0, 10.0));
    dot.line_to((10.0, 10.0));
    dot.close_path();
    assert!(flatcraft_path::shape_lines(&dot, 0.01, 0.01).is_empty());
}

fn line_path(a: (f64, f64), b: (f64, f64)) -> BezPath {
    let mut p = BezPath::new();
    p.move_to(a);
    p.line_to(b);
    p
}

#[test]
fn a_tick_is_cut_toward_the_line_it_touches() {
    // The two rulers of the test pattern: a 100 mm line and 11 ticks of
    // 5 mm that start on it, every 10 mm, each its own path. The 9 ticks at
    // the line's side must start at their free end and end on the line.
    // The first and the last tick meet the line's ends: there the rule
    // weighs 2 mm against the travel like anywhere else.
    let mut input = vec![
        placed(100, line_path((10.0, 250.0), (110.0, 250.0))),
        placed(200, line_path((260.0, 70.0), (260.0, 170.0))),
    ];
    for i in 0..=10 {
        let d = 10.0 * i as f64;
        input.push(placed(
            101 + i,
            line_path((10.0 + d, 250.0), (10.0 + d, 245.0)),
        ));
        input.push(placed(
            201 + i,
            line_path((260.0, 70.0 + d), (255.0, 70.0 + d)),
        ));
    }
    for strategy in [CutStrategy::Quality, CutStrategy::OutlinesLast] {
        let s = PipelineSettings {
            strategy: StrategySettings::for_strategy(strategy),
            ..settings()
        };
        let out = plan(&input, &s).unwrap();
        let side_ticks: Vec<&[Point]> = out
            .toolpaths
            .iter()
            .map(|t| t.points.as_slice())
            .filter(|t| t.len() == 2 && (length(t) - 5.0).abs() < 1e-9)
            .filter(|t| (20.0..=100.0).contains(&t[0].x) || (80.0..=160.0).contains(&t[0].y))
            .collect();
        assert_eq!(side_ticks.len(), 18, "{strategy:?}: 9 per ruler");
        for t in side_ticks {
            let on_the_line = t[1].y == 250.0 || t[1].x == 260.0;
            assert!(on_the_line, "{strategy:?}: {t:?} must end on its line");
        }
    }
}

#[test]
fn a_tick_ending_on_a_line_cuts_nothing_beyond_the_line() {
    // Open paths get no overcut, also with the default overcut on: the
    // tick's cut stops on the line. What lies past the line at the end of
    // a tick is the knife axis, d ahead of the tip, not a cut.
    let s = PipelineSettings {
        overcut_mm: 0.5,
        ..settings()
    };
    let input = [
        placed(1, line_path((10.0, 250.0), (110.0, 250.0))),
        placed(2, line_path((50.0, 250.0), (50.0, 245.0))),
    ];
    let out = plan(&input, &s).unwrap();
    let tick = out
        .toolpaths
        .iter()
        .find(|t| t.source.object.0 == 2)
        .unwrap();
    assert_eq!(
        tick.points,
        [Point::new(50.0, 245.0), Point::new(50.0, 250.0)]
    );
    assert!((length(&tick.points) - 5.0).abs() < 1e-12);
}

/// The blade-down length of the toolpaths of piece `piece` of object `id`.
fn piece_length(plan: &flatcraft_path::CutPlan, id: u64, piece: usize) -> f64 {
    plan.toolpaths
        .iter()
        .filter(|t| t.source.object == ObjectId(id) && t.source.path_index == piece)
        .flat_map(|t| t.runs())
        .map(|r| {
            r.points
                .windows(2)
                .map(|w| w[0].distance(w[1]))
                .sum::<f64>()
        })
        .sum()
}

#[test]
fn a_piece_overcut_wins_over_the_object_overcut() {
    let piece = |i: usize, x: f64| PlacedPath {
        path: rect_path(x, 20.0, 20.0, 20.0),
        source: PathRef {
            object: ObjectId(1),
            path_index: i,
        },
    };
    let input = [piece(0, 20.0), piece(1, 60.0)];
    let mut s = settings();
    s.overcut_mm = 0.5;
    s.overcuts.insert(ObjectId(1), 1.0);
    s.piece_overcuts.insert((ObjectId(1), 0), 0.0);
    assert_eq!(
        s.overcut_of_path(PathRef {
            object: ObjectId(1),
            path_index: 0
        }),
        0.0
    );
    assert_eq!(
        s.overcut_of_path(PathRef {
            object: ObjectId(1),
            path_index: 1
        }),
        1.0
    );
    assert_eq!(
        s.overcut_of_path(PathRef {
            object: ObjectId(2),
            path_index: 0
        }),
        0.5
    );
    let out = plan(&input, &s).unwrap();
    let (a, b) = (piece_length(&out, 1, 0), piece_length(&out, 1, 1));
    assert!((a - 80.0).abs() < 1e-6, "{a}");
    assert!((b - 81.0).abs() < 1e-6, "{b}");

    // A piece overcut is checked like any other.
    s.piece_overcuts.insert((ObjectId(1), 1), -1.0);
    assert!(matches!(
        plan(&input, &s),
        Err(PlanError::InvalidSettings {
            field: SettingsField::Overcut,
            ..
        })
    ));
}

/// Host compensation of 0.45 mm on 20 units per mm.
fn host_settings() -> PipelineSettings {
    let mut h = HostSettings::new(0.45, 0.0);
    h.device_grid = Some(DeviceGrid::new(20.0, Point::ZERO));
    PipelineSettings {
        compensation: Compensation::Host(h),
        ..PipelineSettings::with_defaults(Rect::new(5.0, 5.0, 295.0, 395.0), Point::ZERO)
    }
}

const SPEED_10: CornerSpeed = CornerSpeed {
    set: 10,
    min: 1,
    mm_s: 10.0,
    feel: CornerFeel {
        v90_mm_s: 20.0,
        ease_mm: 1.0,
        change_s: 0.1,
    },
};

/// "FCS", 10 mm high: straight stems, wide curves and tight ones.
fn text() -> Vec<PlacedPath> {
    [
        "M10 10 H16 V12 H12 V14 H15 V16 H12 V20 H10 Z",
        "M27 12 L25.5 13.3 A3 3 0 1 0 25.5 16.7 L27 18 A5 5 0 1 1 27 12 Z",
        "M36 12.5 C35 9 29 9 29.5 12.5 C30 16 35 15 34.6 17 C34 19 31 19 30.6 17 L29 17.5 \
         C30 21 36 21 36.2 17 C36.4 13.5 31 14 31.1 12.4 C31.3 11 34 11 34.4 13 Z",
    ]
    .iter()
    .enumerate()
    .map(|(i, d)| placed(i as u64 + 1, BezPath::from_svg(d).unwrap()))
    .collect()
}

#[test]
fn off_means_the_same_plan() {
    assert_eq!(host_settings().corner_speed, None);
    let off = plan(&text(), &host_settings()).unwrap();
    assert_eq!(off.speed_work, 0);
    let runs = |p: &CutPlan| {
        p.toolpaths
            .iter()
            .flat_map(|t| t.runs())
            .collect::<Vec<_>>()
    };
    assert!(runs(&off).iter().all(|r| r.speed.is_empty()));

    // On, it only adds points and speeds.
    let mut s = host_settings();
    s.corner_speed = Some(SPEED_10);
    let on = plan(&text(), &s).unwrap();
    assert!(on.speed_work > 0);
    assert_eq!((on.end, on.end_heading), (off.end, off.end_heading));
    assert_eq!(on.travel_mm, off.travel_mm);
    assert_eq!(on.rounding, off.rounding);
    assert!((on.cut_mm - off.cut_mm).abs() < 0.1);
    for (a, b) in runs(&off).iter().zip(&runs(&on)) {
        assert_eq!(b.speed.len(), b.points.len());
        let mut left = b.points.iter();
        assert!(a.points.iter().all(|q| left.any(|r| r == q)));
    }

    // Without host compensation there is no run to give a speed to.
    s.compensation = Compensation::Tip;
    let tip = plan(&text(), &s).unwrap();
    assert_eq!(tip.speed_work, 0);
    s.corner_speed = None;
    assert_eq!(tip, plan(&text(), &s).unwrap());
}

#[test]
fn the_speed_work_of_a_text_is_small() {
    let mut s = host_settings();
    s.corner_speed = Some(SPEED_10);
    let out = plan(&text(), &s).unwrap();
    let points: usize = out
        .toolpaths
        .iter()
        .flat_map(|t| t.runs())
        .map(|r| r.points.len())
        .sum();
    assert!(out.speed_work > 0);
    assert!(
        out.speed_work <= 4 * points as u64 * 10,
        "{} for {points} points",
        out.speed_work
    );
}

/// A plan is the same one or none at all, and the flag counts only for the
/// work it was set for.
#[test]
fn a_plan_nobody_waits_for_ends() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let s = host_settings();
    let whole = plan(&text(), &s).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let until = |stop| flatcraft_path::stop::until(stop, || plan(&text(), &s));
    assert_eq!(until(&stop), Ok(whole.clone()));
    stop.store(true, Ordering::Relaxed);
    assert_eq!(until(&stop), Err(PlanError::Stopped));
    assert_eq!(plan(&text(), &s), Ok(whole));
}
