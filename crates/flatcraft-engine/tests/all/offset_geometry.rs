//! The offset geometry: outside, inside, both sides, lines as bands, holes,
//! lost parts, determinism and speed.

use crate::common;

use std::sync::Arc;

use flatcraft_core::document::ObjectId;
use flatcraft_core::offset::{Corners, Ends, Side};
use flatcraft_engine::offset::object::{apply, rebase, transform_of};
use flatcraft_engine::offset::*;
use flatcraft_engine::session::Session;
use serde_json::json;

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
        ends: None,
        fill_holes,
    }
}
/// The outline of one line 3 mm thick.
fn thick(points: Vec<[f64; 2]>, closed: bool, corners: Corners, ends: Option<Ends>) -> Outline {
    let p = params(1.5, Side::Outside, corners, false);
    compute(&line(points, closed, Params { ends, ..p }))
}
/// The box as (x0, y0, x1, y1), to the hundredth.
fn box_of(o: &Outline) -> [f64; 4] {
    let b = o.bounds().unwrap();
    [b.x0, b.y0, b.x1, b.y1].map(|v| (v * 100.0).round() / 100.0 + 0.0)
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

/// The input of the spiky star: 5 000 points, 2 500 needles that all merge at 3 mm.
fn spiky_star() -> Input {
    let star = polygon(5000, |k| if k % 2 == 0 { 100.0 } else { 90.0 });
    input(vec![star], params(3.0, Side::Outside, Corners::Round, true))
}

/// 5 000 points on a circle.
fn smooth_circle() -> Input {
    let circle = polygon(5000, |_| 100.0);
    input(
        vec![circle],
        params(3.0, Side::Outside, Corners::Round, true),
    )
}

#[test]
fn a_spiky_star_finishes() {
    // The worst case for i_overlay (about 250 ms in release). No clock here: a hang
    // would stop at nextest's own limit; the speed is `a_spiky_star_is_offset_quickly`.
    let o = compute(&spiky_star());
    assert!(!o.is_empty());
}

#[test]
#[ignore = "speed test, run by hand: cargo test -p flatcraft-engine --test all offset_geometry:: -- --ignored"]
fn a_spiky_star_is_offset_quickly() {
    // A loose bound in every build: it catches a quadratic blow-up.
    let (o, took) = best_of_three(&spiky_star());
    assert!(!o.is_empty());
    assert!(took < std::time::Duration::from_secs(2), "{took:?}");
}

#[test]
fn a_smooth_polygon_is_offset_to_one_ring() {
    let o = compute(&smooth_circle());
    assert_eq!(o.rings.len(), 1);
}

#[test]
#[ignore = "speed test, run by hand: cargo test -p flatcraft-engine --test all offset_geometry:: -- --ignored"]
fn a_smooth_polygon_is_offset_quickly() {
    // A few milliseconds through the whole pipeline, so 50 ms leaves room for a debug
    // build.
    let (o, took) = best_of_three(&smooth_circle());
    assert_eq!(o.rings.len(), 1);
    assert!(took < std::time::Duration::from_millis(50), "{took:?}");
}

// ------------------------------------------------- objects, cache and SVG

/// Imports `body` on a `size` mm page and puts it at `x`, `y`.
fn svg_object(s: &mut Session, name: &str, size: f64, body: &str, x: f64, y: f64) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{size}mm" height="{size}mm" viewBox="0 0 {size} {size}">{body}</svg>"#
    );
    let id = common::run(s, "object.import_svg", json!({ "name": name, "svg": svg }))["id"]
        .as_u64()
        .unwrap();
    common::run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": y }),
    );
    id
}

/// A filled square `size` mm wide at `x`, `y`.
fn square_object(s: &mut Session, name: &str, size: f64, x: f64, y: f64) -> u64 {
    let body = format!(r#"<rect x="0" y="0" width="{size}" height="{size}"/>"#);
    svg_object(s, name, size, &body, x, y)
}

fn fonts() -> Arc<usvg::fontdb::Database> {
    Arc::new(usvg::fontdb::Database::new())
}

#[test]
fn a_filled_square_object_gives_its_area_and_a_stroked_line_its_band() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square_object(&mut s, "a", 20.0, 10.0, 10.0);
    let l = svg_object(
        &mut s,
        "l",
        20.0,
        r#"<path d="M 0 10 L 20 10" fill="none" stroke="black" stroke-width="0.1"/>"#,
        100.0,
        10.0,
    );
    let doc = &s.doc().document;
    let o = doc.get(ObjectId(a)).unwrap();
    let i = input_of(&[o], params(3.0, Side::Outside, Corners::Round, true));
    assert!(!i.area.is_empty() && i.lines.is_empty());
    let b = outline(&i).bounds().unwrap();
    for (got, want) in [(b.x0, 7.0), (b.y0, 7.0), (b.x1, 33.0), (b.y1, 33.0)] {
        assert!(close(got, want, 0.02), "{b:?}");
    }

    let line = doc.get(ObjectId(l)).unwrap();
    let i = input_of(&[line], params(3.0, Side::Outside, Corners::Round, true));
    assert!(i.area.is_empty(), "{:?}", i.area);
    assert_eq!(i.lines.len(), 1);
    assert!(!i.lines[0].closed);
    let b = outline(&i).bounds().unwrap();
    assert!(close(b.height(), 6.0, 0.02), "a band 2 d across: {b:?}");
    assert!(close(b.width(), 26.0, 0.02), "round caps of d: {b:?}");
}

#[test]
fn a_hidden_source_still_counts() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square_object(&mut s, "a", 20.0, 10.0, 10.0);
    let mut o = s.doc().document.get(ObjectId(a)).unwrap().clone();
    o.visible = false;
    o.cut_enabled = false;
    let i = input_of(&[&o], params(3.0, Side::Outside, Corners::Round, true));
    assert!(!i.area.is_empty());
}

#[test]
// The cache is shared by the whole process: this test needs a process of
// its own (nextest runs one per test), so no other test fills the cache
// between its calls.
fn the_cache_hands_back_the_same_outline() {
    let i = input(
        vec![square(0.0, 0.0, 10.0)],
        params(1.5, Side::Outside, Corners::Round, true),
    );
    assert!(Arc::ptr_eq(&outline(&i), &outline(&i.clone())));
    assert_eq!(*outline(&i), compute(&i));
}

#[test]
// The cache is shared by the whole process: this test needs a process of
// its own (nextest runs one per test), so no other test fills the cache
// between its calls.
fn the_cache_keeps_sixteen_outlines() {
    let at = |k: usize| {
        input(
            vec![square(1000.0 + k as f64, 0.0, 10.0)],
            params(1.5, Side::Outside, Corners::Round, true),
        )
    };
    let first = outline(&at(0));
    for k in 1..16 {
        outline(&at(k));
    }
    assert!(Arc::ptr_eq(&first, &outline(&at(0))), "16 entries hold it");
    for k in 100..116 {
        outline(&at(k));
    }
    assert!(
        !Arc::ptr_eq(&first, &outline(&at(0))),
        "16 newer ones push it out"
    );
}

#[test]
fn the_cache_svg_is_the_same_bytes_and_imports_to_the_same_lines() {
    let o = compute(&input(
        vec![square(10.0, 10.0, 20.0)],
        params(3.0, Side::Outside, Corners::Round, true),
    ));
    assert_eq!(cache_svg(&o), cache_svg(&o.clone()));
    let paths = flatcraft_import::svg::import_svg(cache_svg(&o).as_bytes(), fonts())
        .unwrap()
        .paths;
    assert_eq!(paths.len(), 1);
    let b = flatcraft_core::geometry::bounds(&paths).unwrap();
    assert!(
        close(b.width(), 26.0, 1e-4) && close(b.height(), 26.0, 1e-4),
        "{b:?}"
    );
}

#[test]
fn an_empty_outline_writes_a_page_without_paths() {
    let svg = cache_svg(&Outline {
        rings: vec![],
        parts_lost: 0,
    });
    assert!(
        svg.contains(r#"viewBox="0 0 1 1""#) && !svg.contains("<path"),
        "{svg}"
    );
}

#[test]
fn transform_of_rebuilds_any_rigid_affine() {
    let local = kurbo::Rect::new(-3.0, 2.0, 40.0, 17.0);
    for (deg, flip) in [(0.0, false), (37.0, false), (200.0, true), (90.0, true)] {
        let m = if flip {
            kurbo::Affine::FLIP_X
        } else {
            kurbo::Affine::IDENTITY
        };
        let d = kurbo::Affine::translate((12.0, -5.0))
            * kurbo::Affine::rotate(f64::to_radians(deg))
            * m;
        let t = transform_of(d, local);
        let got = t.affine(local).as_coeffs();
        for (g, w) in got.iter().zip(d.as_coeffs()) {
            assert!(close(*g, w, 1e-9), "{deg} {flip}: {got:?}");
        }
    }
}

#[test]
fn apply_makes_an_unpainted_outline_object_built_at_identity() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square_object(&mut s, "a", 20.0, 10.0, 10.0);
    let src = s.doc().document.get(ObjectId(a)).unwrap().clone();
    let mut o = src.clone();
    o.cut.overcut_mm = Some(1.0);
    o.cut.mode = flatcraft_core::document::CutMode::MergedOutline;
    o.offset = Some(flatcraft_core::offset::Offset {
        sources: vec![flatcraft_core::offset::OffsetSource { object: src.id }],
        distance_mm: 3.0,
        side: Side::Outside,
        corners: Corners::Round,
        ends: None,
        fill_holes: true,
        cut_original: false,
        basis: Default::default(),
    });
    flatcraft_engine::offset::object::build(&mut o, &[&src]);
    let b = kurbo::Rect::new(7.0, 7.0, 33.0, 33.0);
    for (got, want) in [(o.local_bounds, b), (o.frame, b)] {
        assert!(
            close(got.x0, want.x0, 0.02) && close(got.y1, want.y1, 0.02),
            "{got:?}"
        );
    }
    assert_eq!(o.frame, o.local_bounds);
    assert_eq!(o.transform.center_mm, o.local_bounds.center());
    assert_eq!(o.transform.affine(o.local_bounds), kurbo::Affine::IDENTITY);
    assert!(
        o.geometry
            .iter()
            .all(|p| p.paint.fill.is_none() && p.paint.stroke.is_none())
    );
    assert_eq!(
        o.cut.mode,
        flatcraft_core::document::CutMode::ObjectOutlines
    );
    assert_eq!(o.cut.auto_threshold_mm, None);
    assert_eq!(o.cut.overcut_mm, Some(1.0), "the overcut stays");
    assert!(
        matches!(&o.source, flatcraft_core::document::Source::Svg { name, .. } if name == SOURCE_NAME)
    );
    let built = o.offset.as_ref().unwrap().basis.0.as_ref().unwrap();
    assert_eq!(built.sources.len(), 1);
    assert_eq!(built.sources[0].id, src.id);
    assert!(Arc::ptr_eq(&built.sources[0].geometry, &src.geometry));
    assert_eq!(
        built.sources[0].placement,
        src.transform.affine(src.local_bounds)
    );
    assert!(!built.facts.vanished);

    // A distance that leaves nothing: the geometry empties and the
    // transform stays.
    let before = o.transform;
    let gone = Outline {
        rings: vec![],
        parts_lost: 1,
    };
    apply(&mut o, &gone, &[&src]);
    assert!(o.geometry.is_empty());
    assert_eq!(o.local_bounds, kurbo::Rect::ZERO);
    assert_eq!(o.transform, before);
    let facts = &o.offset.as_ref().unwrap().basis.0.as_ref().unwrap().facts;
    assert!(facts.vanished && facts.parts_lost == 1);
}

#[test]
fn a_rebased_outline_stays_in_place_and_matches_its_cache_svg() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square_object(&mut s, "a", 20.0, 10.0, 10.0);
    common::run(
        &mut s,
        "object.rotate",
        json!({ "ids": [a], "degrees": 30 }),
    );
    let src = s.doc().document.get(ObjectId(a)).unwrap().clone();
    let mut o = src.clone();
    let out = outline(&input_of(
        &[&src],
        params(3.0, Side::Outside, Corners::Sharp, true),
    ));
    apply(&mut o, &out, &[&src]);
    // Turn the outline too, so the re-base is tested with a real transform.
    o.transform.rotation_deg = 15.0;
    o.transform.mirror = true;
    let placed = |o: &flatcraft_core::document::Object| -> Vec<kurbo::Point> {
        let m = o.transform.affine(o.local_bounds);
        o.geometry
            .iter()
            .flat_map(|p| {
                p.path
                    .elements()
                    .iter()
                    .filter_map(|e| e.end_point())
                    .collect::<Vec<_>>()
            })
            .map(|q| m * q)
            .collect()
    };
    let before = placed(&o);
    let transform = o.transform;
    rebase(&mut o);
    assert_eq!(o.transform, transform);
    let after = placed(&o);
    assert_eq!(before.len(), after.len());
    for (p, q) in before.iter().zip(after) {
        assert!(p.distance(q) < 1e-9, "{p:?} {q:?}");
    }
    let Some(bytes) = (match &o.source {
        flatcraft_core::document::Source::Svg { bytes, .. } => Some(bytes.clone()),
        _ => None,
    }) else {
        panic!("an SVG source");
    };
    let import = flatcraft_import::svg::import_svg(&bytes, fonts()).unwrap();
    let b = flatcraft_core::geometry::bounds(&import.paths).unwrap();
    for (p, q) in [
        (b.x0, o.local_bounds.x0),
        (b.y0, o.local_bounds.y0),
        (b.x1, o.local_bounds.x1),
        (b.y1, o.local_bounds.y1),
    ] {
        assert!(close(p, q, 1e-5), "{b:?} {:?}", o.local_bounds);
    }
    let f = import.page_frame_mm;
    for (p, q) in [
        (f.x0, o.frame.x0),
        (f.y0, o.frame.y0),
        (f.x1, o.frame.x1),
        (f.y1, o.frame.y1),
    ] {
        assert!(close(p, q, 1e-5), "{f:?} {:?}", o.frame);
    }
}

#[test]
fn a_dense_trace_at_the_ends_of_the_range_is_clean() {
    let d = common::dirs();
    let mut s = common::session(&d);
    (flatcraft_engine::bench::case(flatcraft_engine::bench::DENSE_TRACE)
        .unwrap()
        .build)(&mut s);
    let o = s.doc().document.objects.last().unwrap().clone();
    let mut wide = None;
    for p in [
        params(40.0, Side::Outside, Corners::Round, true),
        params(1.0, Side::Inside, Corners::Sharp, false),
    ] {
        let i = input_of(&[&o], p);
        let a = compute(&i);
        assert_eq!(
            cache_svg(&a),
            cache_svg(&compute(&i)),
            "the same bytes twice"
        );
        assert!(
            a.rings
                .iter()
                .all(|r| r.len() >= 3 && r.iter().all(|q| q[0].is_finite() && q[1].is_finite()))
        );
        wide.get_or_insert(a);
    }
    assert_eq!(wide.unwrap().rings.len(), 1, "40 mm merges every island");
}

#[test]
fn a_closed_line_drawn_back_to_its_start_is_a_clean_band() {
    // A 20 mm square as a 0.1 mm stroke: once with `L start Z`, once with
    // its ends 0.005 mm apart and no Z. Both are closed lines and give
    // the same band as the plain closed square: an outer ring and a hole,
    // with no spike at the start.
    let d = common::dirs();
    let mut s = common::session(&d);
    let stroke =
        |d: &str| format!(r#"<path d="{d}" fill="none" stroke="black" stroke-width="0.1"/>"#);
    let plain = svg_object(
        &mut s,
        "plain",
        30.0,
        &stroke("M 5 5 L 25 5 L 25 25 L 5 25 Z"),
        10.0,
        10.0,
    );
    let repeat = svg_object(
        &mut s,
        "repeat",
        30.0,
        &stroke("M 5 5 L 25 5 L 25 25 L 5 25 L 5 5 Z"),
        10.0,
        10.0,
    );
    let near = svg_object(
        &mut s,
        "near",
        30.0,
        &stroke("M 5 5 L 25 5 L 25 25 L 5 25 L 5 5.005"),
        10.0,
        10.0,
    );
    let doc = &s.doc().document;
    let p = params(2.0, Side::Outside, Corners::Sharp, false);
    let want = outline(&input_of(&[doc.get(ObjectId(plain)).unwrap()], p));
    assert_eq!(want.rings.len(), 2, "{:?}", want.rings);
    let wb = want.bounds().unwrap();
    for id in [repeat, near] {
        let i = input_of(&[doc.get(ObjectId(id)).unwrap()], p);
        assert_eq!(i.lines.len(), 1);
        assert!(i.lines[0].closed, "{id}: {:?}", i.lines[0]);
        let got = outline(&i);
        assert_eq!(got.rings.len(), 2, "{id}: {:?}", got.rings);
        let gb = got.bounds().unwrap();
        for (g, w) in [
            (gb.x0, wb.x0),
            (gb.y0, wb.y0),
            (gb.x1, wb.x1),
            (gb.y1, wb.y1),
        ] {
            assert!(close(g, w, 0.02), "{id}: {gb:?} {wb:?}");
        }
        for r in &got.rings {
            assert!(r.len() <= 8, "{id}: a sharp square ring, no spike: {r:?}");
        }
    }
}

// ---------------------------------------------------------------- line ends

#[test]
fn each_end_reaches_as_far_as_it_says() {
    let bar = vec![[0.0, 0.0], [20.0, 0.0]];
    for (ends, over) in [(Ends::Flat, 0.0), (Ends::Square, 1.5), (Ends::Round, 1.5)] {
        for corners in [Corners::Round, Corners::Sharp] {
            let o = thick(bar.clone(), false, corners, Some(ends));
            assert_eq!(o.rings.len(), 1);
            let want = [-over, -1.5, 20.0 + over, 1.5].map(|v| v + 0.0);
            assert_eq!(box_of(&o), want, "{ends:?} {corners:?}");
            let round = ends == Ends::Round;
            assert_eq!(o.rings[0].len() > 4, round, "{ends:?} {corners:?}");
        }
    }
}

#[test]
fn ends_and_corners_are_apart() {
    let l = vec![[0.0, 0.0], [20.0, 0.0], [20.0, 20.0]];
    let has = |o: &Outline, x: f64, y: f64| {
        let at = |p: &[f64; 2]| close(p[0], x, 1e-3) && close(p[1], y, 1e-3);
        o.rings.iter().flatten().any(at)
    };
    // The outer corner of the L is pointed, the end at the start is an arc.
    let o = thick(l.clone(), false, Corners::Sharp, Some(Ends::Round));
    assert!(has(&o, 21.5, -1.5) && !has(&o, -1.5, -1.5), "{:?}", o.rings);
    let o = thick(l, false, Corners::Round, Some(Ends::Square));
    assert!(!has(&o, 21.5, -1.5) && has(&o, -1.5, -1.5), "{:?}", o.rings);
}

/// A dot of handwriting is a short stroke: a flat bar of it is a sliver.
#[test]
fn a_dot_stays_a_dot_with_every_end() {
    for ends in [Ends::Round, Ends::Square, Ends::Flat] {
        let o = thick(vec![[5.0, 5.0]], false, Corners::Round, Some(ends));
        assert_eq!(box_of(&o), [3.5, 3.5, 6.5, 6.5], "{ends:?}");
        assert_eq!(o.rings[0].len() == 4, ends != Ends::Round, "{ends:?}");
    }
    let short = vec![[5.0, 5.0], [5.5, 5.0]];
    for ends in [Ends::Square, Ends::Flat] {
        let o = thick(short.clone(), false, Corners::Round, Some(ends));
        assert_eq!(box_of(&o), [3.75, 3.5, 6.75, 6.5], "{ends:?}");
    }
    // Half the thickness long is a line again.
    let line = vec![[0.0, 0.0], [1.5, 0.0]];
    let o = thick(line, false, Corners::Round, Some(Ends::Flat));
    assert_eq!(box_of(&o), [0.0, -1.5, 1.5, 1.5]);
}

#[test]
fn without_ends_nothing_changes() {
    let short = vec![[0.0, 0.0], [0.5, 0.0]];
    let o = thick(short, false, Corners::Sharp, None);
    assert_eq!(box_of(&o), [-1.5, -1.5, 2.0, 1.5]);
    let bar = vec![[0.0, 0.0], [20.0, 0.0]];
    for (corners, ends) in [
        (Corners::Round, Ends::Round),
        (Corners::Sharp, Ends::Square),
    ] {
        let old = thick(bar.clone(), false, corners, None);
        assert_eq!(old, thick(bar.clone(), false, corners, Some(ends)));
    }
}

/// An o whose ends almost touch is a ring: its hole stays, and the ends
/// leave no notch.
#[test]
fn a_handwritten_loop_keeps_its_hole() {
    let mut s = common::session(&common::dirs());
    let body = r##"<path d="M9 5 A4 4 0 1 1 8.99999 4.995" fill="none" stroke="#000" stroke-width="0.1"/>"##;
    let id = svg_object(&mut s, "o", 10.0, body, 0.0, 0.0);
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    let p = params(1.5, Side::Outside, Corners::Round, false);
    let ends = Some(Ends::Flat);
    let made = compute(&input_of(&[o], Params { ends, ..p }));
    assert_eq!(made.rings.len(), 2, "{:?}", made.bounds());
    let c = made.bounds().unwrap().center();
    for p in made.rings.iter().flatten() {
        let r = (p[0] - c.x).hypot(p[1] - c.y);
        let off = (r - 5.5).abs().min((r - 2.5).abs());
        assert!(off < 0.02, "{p:?} is {r} from the middle");
    }
}

#[test]
fn only_lines_tells_lines_from_shapes() {
    let mut s = common::session(&common::dirs());
    let stroke = r##"<path d="M1 1 L9 9" fill="none" stroke="#000" stroke-width="0.1"/>"##;
    let a = svg_object(&mut s, "line", 10.0, stroke, 0.0, 0.0);
    let b = square_object(&mut s, "square", 10.0, 20.0, 0.0);
    let get = |id| s.doc().document.get(ObjectId(id)).unwrap();
    assert!(only_lines(&[get(a)]));
    assert!(!only_lines(&[get(b)]));
    assert!(!only_lines(&[get(a), get(b)]));
    assert!(!only_lines(&[]));
    let mut empty = get(a).clone();
    empty.geometry = Arc::default();
    assert!(!only_lines(&[&empty]));
    assert!(only_lines(&[&empty, get(a)]));
}

#[test]
fn has_lines_finds_a_line_beside_a_shape() {
    let mut s = common::session(&common::dirs());
    let stroke = r##"<path d="M1 1 L9 9" fill="none" stroke="#000" stroke-width="0.1"/>"##;
    let a = svg_object(&mut s, "line", 10.0, stroke, 0.0, 0.0);
    let b = square_object(&mut s, "square", 10.0, 20.0, 0.0);
    let get = |id| s.doc().document.get(ObjectId(id)).unwrap();
    assert!(has_lines(&[get(a)]) && has_lines(&[get(b), get(a)]));
    assert!(!has_lines(&[get(b)]) && !has_lines(&[]));
}

/// The square of a short stroke turns with the stroke, so an outline that
/// followed a turn is the same when it is built again.
#[test]
fn the_square_of_a_short_stroke_turns_with_it() {
    let bent = [[5.0, 5.0], [5.3, 5.1], [5.5, 5.0]];
    let turn = |p: [f64; 2]| {
        let (s, c) = 0.7f64.sin_cos();
        [c * p[0] - s * p[1], s * p[0] + c * p[1]]
    };
    for ends in [Ends::Square, Ends::Flat] {
        let made = |points| thick(points, false, Corners::Round, Some(ends));
        let flat = made(bent.to_vec());
        let turned = made(bent.map(turn).to_vec());
        assert_eq!((flat.rings[0].len(), turned.rings[0].len()), (4, 4));
        for p in flat.rings[0].iter().map(|p| turn(*p)) {
            let near = |q: &[f64; 2]| (p[0] - q[0]).hypot(p[1] - q[1]) < 0.01;
            assert!(turned.rings[0].iter().any(near), "{p:?} {turned:?}");
        }
    }
}

/// Jordi 2026-12-23: a closed contour without a fill (a cut file, a
/// detached outline) is a shape; lines have at least one open line.
#[test]
fn closed_contours_alone_are_shapes() {
    let mut s = common::session(&common::dirs());
    let thin = r##"fill="none" stroke="#000" stroke-width="0.1""##;
    let closed = format!(r#"<rect x="1" y="1" width="8" height="8" {thin}/>"#);
    let open = format!(r#"<path d="M1 1 L9 9" {thin}/>"#);
    let a = svg_object(&mut s, "closed", 10.0, &closed, 0.0, 0.0);
    let b = svg_object(&mut s, "open", 10.0, &open, 20.0, 0.0);
    let c = svg_object(&mut s, "word", 10.0, &format!("{closed}{open}"), 40.0, 0.0);
    let get = |id| s.doc().document.get(ObjectId(id)).unwrap();
    assert!(!only_lines(&[get(a)]) && !has_lines(&[get(a)]));
    for with_open in [vec![get(b)], vec![get(c)], vec![get(a), get(b)]] {
        assert!(only_lines(&with_open) && has_lines(&with_open));
    }
}
