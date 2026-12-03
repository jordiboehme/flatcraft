//! The offset geometry: outside, inside, both sides, lines as bands, holes,
//! lost parts, determinism and speed.

use flatcraft_core::offset::{Corners, Side};
use flatcraft_engine::offset::*;

fn square(x: f64, y: f64, s: f64) -> Vec<[f64; 2]> {
    // Clockwise with y up. The first union reads it with the non-zero
    // rule, so the orientation of the input does not matter.
    vec![[x, y], [x, y + s], [x + s, y + s], [x + s, y]]
}
fn params(d: f64, side: Side, corners: Corners, fill_holes: bool) -> Params {
    Params {
        distance_mm: d,
        side,
        corners,
        fill_holes,
    }
}
fn input(area: Vec<Vec<[f64; 2]>>, p: Params) -> Input {
    Input {
        area,
        lines: vec![],
        params: p,
    }
}
fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

#[test]
fn a_square_grows_by_the_distance_with_round_corners_true_to_the_circle() {
    let o = compute(&input(
        vec![square(10.0, 10.0, 20.0)],
        params(3.0, Side::Outside, Corners::Round, true),
    ));
    assert_eq!(o.rings.len(), 1);
    let b = o.bounds().unwrap();
    for (got, want) in [(b.x0, 7.0), (b.y0, 7.0), (b.x1, 33.0), (b.y1, 33.0)] {
        assert!(close(got, want, TOLERANCE_MM), "{b:?}");
    }
    // Every point, and the middle of every chord between two points, lies
    // on the 3 mm circle around the nearest corner, within TOL/2: so the
    // arc step is checked, not only the points.
    let from_square = |p: [f64; 2]| {
        let c = [p[0].clamp(10.0, 30.0), p[1].clamp(10.0, 30.0)];
        ((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2)).sqrt()
    };
    let ring = &o.rings[0];
    for (k, &p) in ring.iter().enumerate() {
        let q = ring[(k + 1) % ring.len()];
        let mid = [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0];
        for x in [p, mid] {
            let r = from_square(x);
            assert!(
                close(r, 3.0, TOLERANCE_MM / 2.0 + 1e-6),
                "{x:?} is {r} from the square"
            );
        }
    }
}

#[test]
fn sharp_keeps_the_corners() {
    let o = compute(&input(
        vec![square(10.0, 10.0, 20.0)],
        params(3.0, Side::Outside, Corners::Sharp, true),
    ));
    assert_eq!(o.rings[0].len(), 4, "{:?}", o.rings);
    assert!(
        o.rings[0]
            .iter()
            .any(|p| close(p[0], 7.0, 1e-3) && close(p[1], 7.0, 1e-3))
    );
}

#[test]
fn inside_shrinks_and_both_gives_two_rings() {
    let i = compute(&input(
        vec![square(10.0, 10.0, 20.0)],
        params(3.0, Side::Inside, Corners::Round, true),
    ));
    let b = i.bounds().unwrap();
    assert!(
        close(b.x0, 13.0, TOLERANCE_MM) && close(b.x1, 27.0, TOLERANCE_MM),
        "{b:?}"
    );
    let both = compute(&input(
        vec![square(10.0, 10.0, 20.0)],
        params(3.0, Side::Both, Corners::Round, true),
    ));
    assert_eq!(both.rings.len(), 2);
}

#[test]
fn fill_holes_decides_whether_the_hole_gets_an_outline() {
    let mut hole = square(15.0, 15.0, 10.0);
    hole.reverse();
    let ring = vec![square(10.0, 10.0, 20.0), hole];
    let filled = compute(&input(
        ring.clone(),
        params(1.0, Side::Outside, Corners::Round, true),
    ));
    let open = compute(&input(
        ring,
        params(1.0, Side::Outside, Corners::Round, false),
    ));
    assert_eq!((filled.rings.len(), open.rings.len()), (1, 2));
}

#[test]
fn two_squares_four_mm_apart_merge_at_three_mm() {
    let both = vec![square(0.0, 0.0, 10.0), square(14.0, 0.0, 10.0)];
    let o = compute(&input(
        both,
        params(3.0, Side::Outside, Corners::Round, true),
    ));
    assert_eq!(o.rings.len(), 1);
}

#[test]
fn an_open_line_becomes_a_band() {
    let i = Input {
        area: vec![],
        lines: vec![Line {
            points: vec![[0.0, 0.0], [20.0, 0.0]],
            closed: false,
        }],
        params: params(2.0, Side::Outside, Corners::Round, true),
    };
    let b = compute(&i).bounds().unwrap();
    assert!(
        close(b.x0, -2.0, TOLERANCE_MM) && close(b.y1, 2.0, TOLERANCE_MM),
        "{b:?}"
    );
    let inside = Input {
        params: params(2.0, Side::Inside, Corners::Round, true),
        ..i
    };
    assert!(compute(&inside).is_empty());
}

#[test]
fn inside_a_thin_part_vanishes_and_counts_as_lost() {
    let shapes = vec![
        square(0.0, 0.0, 20.0),
        vec![[30.0, 0.0], [30.0, 20.0], [32.0, 20.0], [32.0, 0.0]],
    ];
    let o = compute(&input(
        shapes,
        params(3.0, Side::Inside, Corners::Round, true),
    ));
    assert_eq!((o.rings.len(), o.parts_lost), (1, 1));
}

fn line(points: Vec<[f64; 2]>, closed: bool, p: Params) -> Input {
    Input {
        area: vec![],
        lines: vec![Line { points, closed }],
        params: p,
    }
}

#[test]
fn a_sharp_line_gets_square_caps() {
    let o = compute(&line(
        vec![[0.0, 0.0], [20.0, 0.0]],
        false,
        params(2.0, Side::Outside, Corners::Sharp, true),
    ));
    assert_eq!(o.rings.len(), 1);
    assert_eq!(o.rings[0].len(), 4, "{:?}", o.rings);
    let b = o.bounds().unwrap();
    for (got, want) in [(b.x0, -2.0), (b.y0, -2.0), (b.x1, 22.0), (b.y1, 2.0)] {
        assert!(close(got, want, 1e-3), "{b:?}");
    }
}

#[test]
fn a_closed_line_is_a_band_all_round() {
    let square_line = vec![[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]];
    let filled = compute(&line(
        square_line.clone(),
        true,
        params(2.0, Side::Outside, Corners::Round, true),
    ));
    let open = compute(&line(
        square_line,
        true,
        params(2.0, Side::Outside, Corners::Round, false),
    ));
    let b = filled.bounds().unwrap();
    assert!(
        close(b.x0, -2.0, TOLERANCE_MM) && close(b.x1, 22.0, TOLERANCE_MM),
        "{b:?}"
    );
    // The band's inner edge runs 2 mm inside the line.
    assert_eq!((filled.rings.len(), open.rings.len()), (1, 2));
    let inner = open.rings.iter().map(|r| r[0][0]).fold(f64::MIN, f64::max);
    assert!(close(inner, 2.0, TOLERANCE_MM), "{:?}", open.rings);
}

#[test]
fn a_dot_gets_a_disc_or_a_square() {
    let round = compute(&line(
        vec![[5.0, 5.0]],
        false,
        params(2.0, Side::Outside, Corners::Round, true),
    ));
    assert_eq!(round.rings.len(), 1);
    for p in &round.rings[0] {
        let r = ((p[0] - 5.0).powi(2) + (p[1] - 5.0).powi(2)).sqrt();
        assert!(close(r, 2.0, TOLERANCE_MM / 2.0 + 1e-6), "{p:?}");
    }
    let sharp = compute(&line(
        vec![[5.0, 5.0], [5.0, 5.0]],
        false,
        params(2.0, Side::Both, Corners::Sharp, true),
    ));
    assert_eq!(sharp.rings.len(), 1);
    assert_eq!(sharp.rings[0].len(), 4);
    let b = sharp.bounds().unwrap();
    assert!(close(b.x0, 3.0, 1e-3) && close(b.y1, 7.0, 1e-3), "{b:?}");
    let inside = compute(&line(
        vec![[5.0, 5.0]],
        false,
        params(2.0, Side::Inside, Corners::Round, true),
    ));
    assert!(inside.is_empty());
}

#[test]
fn both_sides_of_a_line_is_its_band_only() {
    // A line adds to the outside only: the square gets two rings, the line
    // one band with no inner ring.
    let i = Input {
        area: vec![square(10.0, 10.0, 20.0)],
        lines: vec![Line {
            points: vec![[50.0, 0.0], [70.0, 0.0]],
            closed: false,
        }],
        params: params(2.0, Side::Both, Corners::Round, true),
    };
    let o = compute(&i);
    assert_eq!((o.rings.len(), o.parts_lost), (3, 0));
}

#[test]
fn merging_islands_close_a_gap_that_fill_holes_fills() {
    // Twelve 1 mm dots on a circle of radius 10, about 5 mm apart: at
    // 3 mm they merge into a ring around an empty middle.
    let dots: Vec<Vec<[f64; 2]>> = (0..12)
        .map(|k| {
            let a = k as f64 / 12.0 * std::f64::consts::TAU;
            square(
                50.0 + 10.0 * a.cos() - 0.5,
                50.0 + 10.0 * a.sin() - 0.5,
                1.0,
            )
        })
        .collect();
    let filled = compute(&input(
        dots.clone(),
        params(3.0, Side::Outside, Corners::Round, true),
    ));
    let open = compute(&input(
        dots,
        params(3.0, Side::Outside, Corners::Round, false),
    ));
    assert_eq!((filled.rings.len(), open.rings.len()), (1, 2));
}

#[test]
fn both_sides_without_fill_holes_outlines_the_hole_too() {
    let mut hole = square(15.0, 15.0, 10.0);
    hole.reverse();
    let ring = vec![square(10.0, 10.0, 20.0), hole];
    let open = compute(&input(
        ring.clone(),
        params(1.0, Side::Both, Corners::Round, false),
    ));
    let filled = compute(&input(ring, params(1.0, Side::Both, Corners::Round, true)));
    assert_eq!((open.rings.len(), filled.rings.len()), (4, 2));
}

#[test]
fn both_sides_count_lost_parts() {
    let shapes = vec![
        square(0.0, 0.0, 20.0),
        vec![[30.0, 0.0], [30.0, 20.0], [32.0, 20.0], [32.0, 0.0]],
    ];
    let o = compute(&input(
        shapes,
        params(3.0, Side::Both, Corners::Round, true),
    ));
    // The square has both rings, the thin part keeps its outside one.
    assert_eq!((o.rings.len(), o.parts_lost), (3, 1));
}

#[test]
fn a_thin_ring_around_a_surviving_island_counts_as_lost() {
    // A frame with a 1 mm wall around a 10 mm island in its hole: 3 mm
    // inside, the frame vanishes and the island stays. The island lies
    // within the frame's outer contour but in its hole, so the frame
    // still counts as lost.
    let mut hole = square(1.0, 1.0, 18.0);
    hole.reverse();
    let shapes = vec![square(0.0, 0.0, 20.0), hole, square(5.0, 5.0, 10.0)];
    let o = compute(&input(
        shapes,
        params(3.0, Side::Inside, Corners::Round, false),
    ));
    assert_eq!((o.rings.len(), o.parts_lost), (1, 1));
}

#[test]
fn round_steps_and_the_miter_angle_are_the_specs() {
    use std::f64::consts::PI;
    assert!(close(round_step(3.0), (0.04f64 / 3.0).sqrt(), 1e-12));
    // The ends of the distance range lie inside the clamps.
    assert!(close(round_step(40.0), 0.001f64.sqrt(), 1e-12));
    assert!(close(round_step(0.1), 0.4f64.sqrt(), 1e-12));
    // The clamps, past the ends of the range.
    assert!(close(round_step(50.0), 0.01 * PI, 1e-12));
    assert!(close(round_step(0.05), 0.25 * PI, 1e-12));
    assert!(close(miter_angle(), 0.5054, 1e-4));
}

proptest::proptest! {
    #[test]
    fn the_same_shapes_in_any_order_give_the_same_rings(seed in 0u64..1000) {
        let mut shapes: Vec<Vec<[f64; 2]>> = (0..6)
            .map(|k| square(k as f64 * 7.0, (k % 3) as f64 * 9.0, 5.0))
            .collect();
        let a = compute(&input(shapes.clone(), params(2.0, Side::Outside, Corners::Round, true)));
        let n = shapes.len();
        shapes.rotate_left((seed as usize) % n);
        let b = compute(&input(shapes, params(2.0, Side::Outside, Corners::Round, true)));
        proptest::prop_assert_eq!(a, b);
    }
}

/// The best of three uncached runs of `compute`, so a busy machine does
/// not decide the time.
fn best_of_three(i: &Input) -> (Outline, std::time::Duration) {
    let mut best = None;
    let mut outline = None;
    for _ in 0..3 {
        let t = std::time::Instant::now();
        let o = compute(i);
        let took = t.elapsed();
        best = Some(best.map_or(took, |b: std::time::Duration| b.min(took)));
        outline = Some(o);
    }
    (outline.unwrap(), best.unwrap())
}

fn polygon(n: usize, radius: impl Fn(usize) -> f64) -> Vec<[f64; 2]> {
    (0..n)
        .map(|k| {
            let a = -(k as f64) / n as f64 * std::f64::consts::TAU;
            let r = radius(k);
            [150.0 + r * a.cos(), 150.0 + r * a.sin()]
        })
        .collect()
}

#[test]
fn a_spiky_star_finishes() {
    // 5 000 points, 2 500 needles that all merge at 3 mm: the worst case
    // for i_overlay (about 250 ms in release). A loose bound in every
    // build: it catches a hang or a quadratic blow-up, not a slow machine.
    let star = polygon(5000, |k| if k % 2 == 0 { 100.0 } else { 90.0 });
    let (o, took) = best_of_three(&input(
        vec![star],
        params(3.0, Side::Outside, Corners::Round, true),
    ));
    assert!(!o.is_empty());
    assert!(took < std::time::Duration::from_secs(2), "{took:?}");
}

#[test]
fn a_smooth_polygon_is_offset_quickly() {
    // 5 000 points on a circle: a few milliseconds through the whole
    // pipeline, so 50 ms leaves room for a debug build on a busy machine.
    let circle = polygon(5000, |_| 100.0);
    let (o, took) = best_of_three(&input(
        vec![circle],
        params(3.0, Side::Outside, Corners::Round, true),
    ));
    assert_eq!(o.rings.len(), 1);
    assert!(took < std::time::Duration::from_millis(50), "{took:?}");
}
