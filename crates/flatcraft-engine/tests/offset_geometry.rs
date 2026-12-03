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
    // Every point near a corner lies on the 3 mm circle around it, within TOL/2.
    for p in &o.rings[0] {
        let c = [p[0].clamp(10.0, 30.0), p[1].clamp(10.0, 30.0)];
        let r = ((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2)).sqrt();
        assert!(
            close(r, 3.0, TOLERANCE_MM / 2.0 + 1e-6),
            "{p:?} is {r} from the square"
        );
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
