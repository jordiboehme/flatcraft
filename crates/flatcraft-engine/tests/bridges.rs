//! Bridges in the cut: a strip that keeps the waste it crosses between
//! kept parts, so the parts stay joined.

mod common;

use std::sync::Arc;

use common::{dirs, import_svg, run, session};
use flatcraft_core::document::ObjectId;
use flatcraft_engine::Session;
use flatcraft_engine::bridge::span::{self, Status};
use flatcraft_engine::cutgeom::{CutGeometry, CutPiece};
use kurbo::{BezPath, PathEl, Point, Shape};
use serde_json::json;

/// An O, 20 mm wide: a 4 mm stroke round a 12 mm counter, one even-odd
/// path of two circles.
const O_RING: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path fill-rule="evenodd" d="M0 10A10 10 0 1 0 20 10A10 10 0 1 0 0 10Z M4 10A6 6 0 1 0 16 10A6 6 0 1 0 4 10Z"/></svg>"#;

/// A square frame, 60 mm wide, with a 10 mm stroke.
const FRAME: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="60mm" viewBox="0 0 60 60"><path fill-rule="evenodd" d="M0 0H60V60H0Z M10 10V50H50V10Z"/></svg>"#;

/// A five-point star, 6 mm wide.
const STAR: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="6mm" height="6mm" viewBox="0 0 6 6"><path d="M3 0L3.7 2.1L6 2.1L4.1 3.4L4.9 6L3 4.4L1.1 6L1.9 3.4L0 2.1L2.3 2.1Z"/></svg>"#;

/// A 4 mm square.
const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="4mm" height="4mm" viewBox="0 0 4 4"><path d="M0 0H4V4H0Z"/></svg>"#;

/// Imports `svg` with its box's top-left at `(x, y)`, kept as `keep`.
fn place(s: &mut Session, svg: &str, x: f64, y: f64, keep: &str) -> u64 {
    let id = import_svg(s, "shape", svg);
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": y }),
    );
    run(s, "object.set_keep", json!({ "ids": [id], "keep": keep }));
    id
}

/// One O, 20 mm wide, at 50,50: centre 60,60, stroke from radius 6 to 10.
fn o_ring(s: &mut Session, keep: &str) -> u64 {
    place(s, O_RING, 50.0, 50.0, keep)
}

fn add_bridge(s: &mut Session, points: &[[f64; 2]], width: f64) -> u64 {
    flatcraft_engine::bridge::testing::add(&mut s.doc_mut().document, points, width).0
}

fn cut(s: &Session) -> Arc<CutGeometry> {
    s.cut_geometry().unwrap()
}

fn pieces(c: &CutGeometry, id: u64) -> Vec<CutPiece> {
    c.pieces(ObjectId(id)).to_vec()
}

fn is_closed(p: &BezPath) -> bool {
    p.elements().last() == Some(&PathEl::ClosePath)
}

/// How many closed rings object `id` cuts; panics on an open one.
fn closed_rings(c: &CutGeometry, id: u64) -> usize {
    let p = c.pieces(ObjectId(id));
    assert!(p.iter().all(|p| is_closed(&p.path)), "an open piece");
    p.len()
}

fn layer(c: &CutGeometry) -> &span::Layer {
    c.bridges.as_deref().expect("a bridge layer")
}

fn spans_used(s: &Session, id: u64) -> usize {
    layer(&cut(s)).spans_used(ObjectId(id))
}

fn kept_at(s: &Session, p: (f64, f64)) -> bool {
    flatcraft_engine::job::build(s)
        .unwrap()
        .plan
        .kept
        .is_kept(Point::new(p.0, p.1))
}

/// The pieces as point lists, flattened within 0.001 mm.
fn flattened(pieces: &[CutPiece]) -> Vec<Vec<Point>> {
    pieces
        .iter()
        .map(|p| {
            let mut out = Vec::new();
            kurbo::flatten(&p.path, 0.001, |el| match el {
                PathEl::MoveTo(a) | PathEl::LineTo(a) => out.push(a),
                _ => {}
            });
            out
        })
        .collect()
}

/// True if both lists hold the same pieces, point for point within 1e-6.
fn same_rings(a: &[CutPiece], b: &[CutPiece]) -> bool {
    let (a, b) = (flattened(a), flattened(b));
    a.len() == b.len()
        && a.iter().zip(&b).all(|(x, y)| {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| p.distance(*q) <= 1e-6)
        })
}

#[test]
fn a_stencil_o_is_held_by_one_bridge() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    assert!(!kept_at(&s, (52.0, 60.0)), "the stroke is waste");
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    let c = cut(&s);
    assert_eq!(closed_rings(&c, o), 1, "the O became a C");
    assert_eq!(layer(&c).spans_used(ObjectId(b)), 1);
    assert_eq!(layer(&c).status(ObjectId(b)), Status::Holds(1));
    assert_eq!(layer(&c).hosts_of(ObjectId(b)), vec![ObjectId(o)]);
    assert!(kept_at(&s, (60.0, 60.0)), "the counter");
    assert!(kept_at(&s, (52.0, 60.0)), "the bridge");
}

#[test]
fn a_long_bridge_through_an_o_holds_it_from_both_sides() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let b = add_bridge(&mut s, &[[40.0, 60.0], [80.0, 60.0]], 2.0);
    let c = cut(&s);
    assert_eq!(closed_rings(&c, o), 2, "two Cs");
    assert_eq!(spans_used(&s, b), 2);
}

#[test]
fn a_dangling_end_leaves_no_stub() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let before = pieces(&cut(&s), o);
    // From the sheet into the stroke, ending inside it.
    let b = add_bridge(&mut s, &[[44.0, 60.0], [52.0, 60.0]], 2.0);
    let c = cut(&s);
    assert_eq!(layer(&c).spans_used(ObjectId(b)), 0);
    assert_eq!(layer(&c).status(ObjectId(b)), Status::NoWaste);
    assert!(same_rings(&before, &pieces(&c, o)));
}

#[test]
fn the_dot_of_an_i_joins_its_stem_as_pieces() {
    let d = dirs();
    let mut s = session(&d);
    let i = import_svg(
        &mut s,
        "i",
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="3mm" height="23mm" viewBox="0 0 3 23"><path d="M0 0H3V3H0Z M0 6H3V23H0Z"/></svg>"#,
    );
    run(
        &mut s,
        "object.move",
        json!({ "ids": [i], "x_mm": 50, "y_mm": 50 }),
    );
    assert_eq!(closed_rings(&cut(&s), i), 2);
    let b = add_bridge(&mut s, &[[51.5, 51.0], [51.5, 58.0]], 1.0);
    let c = cut(&s);
    assert_eq!(layer(&c).spans_used(ObjectId(b)), 1);
    assert_eq!(closed_rings(&c, i), 1);
}

#[test]
fn a_word_as_pieces_welds_into_the_backmost() {
    let d = dirs();
    let mut s = session(&d);
    let back = place(&mut s, FRAME, 40.0, 40.0, "pieces");
    let front = place(&mut s, SQUARE, 110.0, 60.0, "pieces");
    let b = add_bridge(&mut s, &[[95.0, 62.0], [112.0, 62.0]], 2.0);
    let c = cut(&s);
    assert_eq!(layer(&c).spans_used(ObjectId(b)), 1);
    assert_eq!(c.merged_into.get(&ObjectId(front)), Some(&ObjectId(back)));
    assert!(c.pieces(ObjectId(front)).is_empty());
    // The frame's inner ring stays; its outer ring and the square are one.
    assert_eq!(closed_rings(&c, back), 2);
    assert_eq!(
        layer(&c).hosts_of(ObjectId(b)),
        vec![ObjectId(back), ObjectId(front)]
    );
}

#[test]
fn a_bridge_across_a_pieces_hole_splits_the_hole() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "pieces");
    let b = add_bridge(&mut s, &[[53.0, 60.0], [67.0, 60.0]], 2.0);
    let c = cut(&s);
    assert_eq!(layer(&c).spans_used(ObjectId(b)), 1);
    assert_eq!(closed_rings(&c, o), 3, "the outside and two half holes");
}

#[test]
fn a_span_from_the_sheet_to_a_piece_takes_the_piece_into_the_sheet() {
    let d = dirs();
    let mut s = session(&d);
    let frame = place(&mut s, FRAME, 40.0, 40.0, "stencil");
    let star = place(&mut s, STAR, 42.0, 67.0, "pieces");
    // A square over the frame's right edge, so a hint names the frame.
    place(&mut s, SQUARE, 98.0, 60.0, "pieces");
    let before = closed_rings(&cut(&s), frame);
    let b = add_bridge(&mut s, &[[45.0, 70.0], [35.0, 70.0]], 2.0);
    let c = cut(&s);
    assert_eq!(layer(&c).spans_used(ObjectId(b)), 1);
    assert_eq!(
        layer(&c).hosts_of(ObjectId(b)),
        vec![ObjectId(frame), ObjectId(star)]
    );
    assert!(c.pieces(ObjectId(star)).is_empty());
    assert_eq!(c.merged_into.get(&ObjectId(star)), Some(&ObjectId(frame)));
    // Still the outer and the inner ring, the outer one now runs round the
    // span and the star.
    assert_eq!(closed_rings(&c, frame), before);
    let outer = c
        .pieces(ObjectId(frame))
        .iter()
        .map(|p| p.path.bounding_box())
        .reduce(|a, b| a.union(b))
        .unwrap();
    assert!(outer.x0 <= 40.0 + 1e-6 && outer.x1 >= 100.0 - 1e-6);
    assert!(kept_at(&s, (45.0, 70.0)), "the star");
    assert!(kept_at(&s, (41.0, 70.0)), "the span");
    assert!(!kept_at(&s, (45.0, 60.0)), "the frame's stroke");
    let job = flatcraft_engine::job::build(&s).unwrap();
    let check = run(&mut s, "document.check", json!({}));
    let texts = format!("{:?} {:?} {check}", job.issues, job.warnings);
    assert!(texts.contains("overlap"), "a hint names the frame: {texts}");
    assert!(!texts.contains("merged outline"), "{texts}");
}

#[test]
fn rings_a_bridge_does_not_touch_are_bit_identical() {
    let d = dirs();
    let mut s = session(&d);
    // Two Os in one path, 30 mm apart.
    let two = r#"<svg xmlns="http://www.w3.org/2000/svg" width="50mm" height="20mm" viewBox="0 0 50 20"><path fill-rule="evenodd" d="M0 10A10 10 0 1 0 20 10A10 10 0 1 0 0 10Z M4 10A6 6 0 1 0 16 10A6 6 0 1 0 4 10Z M30 10A10 10 0 1 0 50 10A10 10 0 1 0 30 10Z M34 10A6 6 0 1 0 46 10A6 6 0 1 0 34 10Z"/></svg>"#;
    let o = place(&mut s, two, 50.0, 50.0, "stencil");
    let before = pieces(&cut(&s), o);
    assert_eq!(before.len(), 4);
    // Across the left side of the second O.
    add_bridge(&mut s, &[[76.0, 60.0], [86.0, 60.0]], 2.0);
    let after = pieces(&cut(&s), o);
    assert_eq!(after.len(), 3);
    let first: Vec<&CutPiece> = before
        .iter()
        .filter(|p| p.path.bounding_box().x1 < 71.0)
        .collect();
    assert_eq!(first.len(), 2);
    for p in first {
        assert!(after.contains(p), "the first O's rings stay as they were");
    }
}

#[test]
fn overlapping_rings_in_one_object_keep_their_other_shape() {
    let d = dirs();
    let mut s = session(&d);
    let two = r#"<svg xmlns="http://www.w3.org/2000/svg" width="30mm" height="25mm" viewBox="0 0 30 25"><path d="M0 0H20V20H0Z"/><path d="M10 5H30V25H10Z"/></svg>"#;
    place(&mut s, two, 50.0, 50.0, "stencil");
    let job = flatcraft_engine::job::build(&s).unwrap();
    let before = job.plan.kept;
    // From the sheet left of the first square into the overlap.
    let b = add_bridge(&mut s, &[[45.0, 62.0], [63.0, 62.0]], 2.0);
    assert_eq!(spans_used(&s, b), 1);
    let after = flatcraft_engine::job::build(&s).unwrap().plan.kept;
    assert!(after.is_kept(Point::new(55.0, 62.0)), "the bridge");
    let mut checked = 0;
    let mut y = 45.25;
    while y < 80.0 {
        let mut x = 45.25;
        while x < 85.0 {
            let p = Point::new(x, y);
            let in_band = (y - 62.0).abs() < 1.2 && (44.0..64.0).contains(&x);
            if !in_band && before.distance_to_cut(p) > 0.1 && after.distance_to_cut(p) > 0.1 {
                assert_eq!(after.is_kept(p), before.is_kept(p), "at {x}, {y}");
                checked += 1;
            }
            x += 0.5;
        }
        y += 0.5;
    }
    assert!(checked > 1000);
}

#[test]
fn a_bridge_ending_on_another_bridge_drops_that_leg() {
    let d = dirs();
    let mut s = session(&d);
    // A big Pieces frame: its 40 mm counter is waste.
    let frame = place(&mut s, FRAME, 40.0, 40.0, "pieces");
    let bar = add_bridge(&mut s, &[[48.0, 70.0], [92.0, 70.0]], 2.0);
    let leg = add_bridge(&mut s, &[[70.0, 48.0], [70.0, 70.0]], 2.0);
    let c = cut(&s);
    assert_eq!(layer(&c).spans_used(ObjectId(bar)), 1);
    assert_eq!(layer(&c).spans_used(ObjectId(leg)), 0);
    assert_eq!(layer(&c).status(ObjectId(leg)), Status::NoWaste);
    assert_eq!(closed_rings(&c, frame), 3);
}

#[test]
fn two_crossing_bridges_both_hold() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let a = add_bridge(&mut s, &[[45.0, 45.0], [75.0, 75.0]], 2.0);
    let b = add_bridge(&mut s, &[[75.0, 45.0], [45.0, 75.0]], 2.0);
    let c = cut(&s);
    assert_eq!(
        layer(&c).spans_used(ObjectId(a)) + layer(&c).spans_used(ObjectId(b)),
        4
    );
    assert_eq!(closed_rings(&c, o), 4);
}

#[test]
fn wide_bridges_and_narrow_counters() {
    let d = dirs();
    let mut s = session(&d);
    // A 2 mm stroke under a 6 mm bridge.
    let thin = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path fill-rule="evenodd" d="M0 10A10 10 0 1 0 20 10A10 10 0 1 0 0 10Z M2 10A8 8 0 1 0 18 10A8 8 0 1 0 2 10Z"/></svg>"#;
    let o = place(&mut s, thin, 50.0, 50.0, "stencil");
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 6.0);
    // A 1 mm slot under a 2 mm bridge.
    let slot = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="20mm" viewBox="0 0 10 20"><path fill-rule="evenodd" d="M0 0H10V20H0Z M4.5 5V15H5.5V5Z"/></svg>"#;
    let p = place(&mut s, slot, 100.0, 50.0, "pieces");
    let q = add_bridge(&mut s, &[[103.0, 60.0], [107.0, 60.0]], 2.0);
    let c = cut(&s);
    assert_eq!(layer(&c).spans_used(ObjectId(b)), 1);
    assert_eq!(layer(&c).spans_used(ObjectId(q)), 1);
    assert_eq!(closed_rings(&c, o), 1);
    assert_eq!(closed_rings(&c, p), 3);
    for id in [o, p] {
        for piece in c.pieces(ObjectId(id)) {
            assert!(piece.path.area().abs() > 0.5, "a sliver ring");
        }
    }
}

#[test]
fn open_lines_inside_a_span_are_left_out() {
    let d = dirs();
    let mut s = session(&d);
    o_ring(&mut s, "stencil");
    let line = import_svg(
        &mut s,
        "line",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="40mm" viewBox="0 0 10 40"><path d="M5 0V40" fill="none" stroke="#000" stroke-width="0.1"/></svg>"##,
    );
    // The line runs down through the O's left stroke, at x = 52.
    run(
        &mut s,
        "object.move",
        json!({ "ids": [line], "center_mm": [52.0, 60.0] }),
    );
    let before = pieces(&cut(&s), line);
    assert_eq!(before.len(), 1);
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    let c = cut(&s);
    assert_eq!(layer(&c).spans_used(ObjectId(b)), 1);
    let after = pieces(&c, line);
    assert_eq!(after.len(), 2, "cut in two");
    for p in flattened(&after).into_iter().flatten() {
        assert!(
            !((p.y - 60.0).abs() < 1.0 && (50.0..54.0).contains(&p.x)),
            "a cut inside the span at {p:?}"
        );
    }
}

#[test]
fn both_and_visible_outline_and_test_patterns_are_not_bridged() {
    // Both: a Both square in a stencil frame's stroke, held to the sheet.
    let d = dirs();
    let mut s = session(&d);
    let frame = place(&mut s, FRAME, 40.0, 40.0, "stencil");
    let both = place(&mut s, SQUARE, 43.0, 68.0, "both");
    let before = (pieces(&cut(&s), frame), pieces(&cut(&s), both));
    let b = add_bridge(&mut s, &[[45.0, 70.0], [35.0, 70.0]], 2.0);
    let c = cut(&s);
    assert_eq!(layer(&c).status(ObjectId(b)), Status::Both);
    assert!(same_rings(&before.0, &pieces(&c, frame)));
    assert!(same_rings(&before.1, &pieces(&c, both)));

    // Both: a lone Both O, which keeps both sides of its cuts.
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "both");
    let before = pieces(&cut(&s), o);
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    let c = cut(&s);
    assert_eq!(layer(&c).status(ObjectId(b)), Status::Both);
    assert_eq!(layer(&c).spans_used(ObjectId(b)), 0);
    assert!(same_rings(&before, &pieces(&c, o)));

    // Visible outline: a stencil O.
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [o], "mode": "visible_outline" }),
    );
    let before = pieces(&cut(&s), o);
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    let c = cut(&s);
    assert_eq!(layer(&c).status(ObjectId(b)), Status::VisibleOutline);
    assert!(same_rings(&before, &pieces(&c, o)));

    // A test pattern: across the left side of its largest square.
    let d = dirs();
    let mut s = session(&d);
    let t = run(
        &mut s,
        "tools.test_patterns",
        json!({ "preset": "peel_test" }),
    )["id"]
        .as_u64()
        .unwrap();
    let before = pieces(&cut(&s), t);
    let square = before
        .iter()
        .map(|p| p.path.bounding_box())
        .max_by(|a, b| a.area().total_cmp(&b.area()))
        .unwrap();
    let y = square.center().y;
    let b = add_bridge(&mut s, &[[square.x0 - 4.0, y], [square.x0 + 1.0, y]], 2.0);
    let c = cut(&s);
    assert_eq!(layer(&c).status(ObjectId(b)), Status::TestPattern);
    assert_eq!(
        Status::TestPattern.line(),
        "Test patterns are never bridged."
    );
    assert!(same_rings(&before, &pieces(&c, t)));
}

#[test]
fn a_keep_change_of_the_host_rebuilds_the_bridged_cut() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    assert_eq!(closed_rings(&cut(&s), o), 1);
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [o], "keep": "both" }),
    );
    assert_eq!(closed_rings(&cut(&s), o), 2);
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [o], "keep": "stencil" }),
    );
    assert_eq!(closed_rings(&cut(&s), o), 1);
}

#[test]
fn a_bridge_across_a_rotated_mirrored_scaled_host() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [o], "width_mm": 30.0, "height_mm": 16.0, "keep_aspect": false }),
    );
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [o], "degrees": 30.0 }),
    );
    run(
        &mut s,
        "object.mirror",
        json!({ "ids": [o], "axis": "horizontal" }),
    );
    let c = cut(&s).bounds(ObjectId(o)).unwrap().center();
    // From inside the counter (at least 4.8 mm deep everywhere) to well
    // outside the O, at 17 degrees.
    let (dx, dy) = (17f64.to_radians().cos(), 17f64.to_radians().sin());
    let b = add_bridge(
        &mut s,
        &[
            [c.x + 2.0 * dx, c.y + 2.0 * dy],
            [c.x + 20.0 * dx, c.y + 20.0 * dy],
        ],
        2.0,
    );
    assert_eq!(spans_used(&s, b), 1);
    assert_eq!(closed_rings(&cut(&s), o), 1);
}

#[test]
fn a_hidden_or_skipped_bridge_does_nothing() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let before = pieces(&cut(&s), o);
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [b], "visible": false }),
    );
    let c = cut(&s);
    assert!(same_rings(&before, &pieces(&c, o)));
    assert_eq!(layer(&c).status(ObjectId(b)), Status::NoWaste);
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [b], "visible": true }),
    );
    assert_eq!(closed_rings(&cut(&s), o), 1, "shown again, it holds");
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [b], "cut": false }),
    );
    let c = cut(&s);
    assert!(same_rings(&before, &pieces(&c, o)));
    assert_eq!(layer(&c).status(ObjectId(b)), Status::NoWaste);
    run(&mut s, "object.set_cut", json!({ "ids": [b], "cut": true }));
    assert_eq!(closed_rings(&cut(&s), o), 1, "cut again, it holds");
}

#[test]
fn a_bridge_gives_no_cut_of_its_own() {
    let d = dirs();
    let mut s = session(&d);
    o_ring(&mut s, "stencil");
    let points = [[46.0, 60.0], [56.0, 60.0]];
    let b = add_bridge(&mut s, &points, 2.0);
    let c = cut(&s);
    assert!(c.pieces(ObjectId(b)).is_empty());
    assert_eq!(c.bounds(ObjectId(b)), span::band_box(&points, 2.0));
    let job = flatcraft_engine::job::build(&s).unwrap();
    assert!(
        job.plan
            .toolpaths
            .iter()
            .all(|t| t.source.object != ObjectId(b))
    );
    assert!(
        job.warnings.iter().all(|w| !w.contains("Bridge")),
        "{:?}",
        job.warnings
    );
}

#[test]
fn the_bridged_cut_is_built_once_per_change() {
    let d = dirs();
    let mut s = session(&d);
    o_ring(&mut s, "stencil");
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    let first = cut(&s);
    assert!(Arc::ptr_eq(&first, &cut(&s)));
    run(&mut s, "object.move", json!({ "ids": [b], "dx_mm": 0.5 }));
    let moved = cut(&s);
    assert!(!Arc::ptr_eq(&first, &moved));
    assert!(Arc::ptr_eq(&moved, &cut(&s)));
}

#[test]
fn open_lines_of_a_piece_go_with_it() {
    let d = dirs();
    let mut s = session(&d);
    let frame = place(&mut s, FRAME, 40.0, 40.0, "stencil");
    // A star with an open hairline under it, in the frame's stroke.
    let star = place(
        &mut s,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="6mm" height="8mm" viewBox="0 0 6 8"><path d="M3 0L3.7 2.1L6 2.1L4.1 3.4L4.9 6L3 4.4L1.1 6L1.9 3.4L0 2.1L2.3 2.1Z"/><path d="M0 7.5H6" fill="none" stroke="#000" stroke-width="0.1"/></svg>"##,
        42.0,
        67.0,
        "pieces",
    );
    let open = |c: &CutGeometry, id: u64| {
        c.pieces(ObjectId(id))
            .iter()
            .filter(|p| !is_closed(&p.path))
            .count()
    };
    assert_eq!(open(&cut(&s), star), 1);
    add_bridge(&mut s, &[[45.0, 70.0], [35.0, 70.0]], 2.0);
    let c = cut(&s);
    assert_eq!(c.merged_into.get(&ObjectId(star)), Some(&ObjectId(frame)));
    assert_eq!(open(&c, frame), 1, "the hairline is cut with the frame");
}

#[test]
fn a_weld_into_a_weld_leaves_no_chain() {
    let d = dirs();
    let mut s = session(&d);
    let r = place(&mut s, SQUARE, 40.0, 60.0, "pieces");
    let p = place(&mut s, SQUARE, 60.0, 60.0, "pieces");
    let m = place(&mut s, SQUARE, 62.0, 60.0, "pieces");
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [p, m], "mode": "merged_outline" }),
    );
    assert_eq!(cut(&s).merged_into.get(&ObjectId(m)), Some(&ObjectId(p)));
    let b = add_bridge(&mut s, &[[42.0, 62.0], [61.0, 62.0]], 2.0);
    let c = cut(&s);
    assert_eq!(layer(&c).spans_used(ObjectId(b)), 1);
    assert_eq!(c.merged_into.get(&ObjectId(p)), Some(&ObjectId(r)));
    assert_eq!(c.merged_into.get(&ObjectId(m)), Some(&ObjectId(r)));
    assert_eq!(closed_rings(&c, r), 1);
}

#[test]
fn a_mixed_span_keeps_the_other_shapes_of_the_piece() {
    let d = dirs();
    let mut s = session(&d);
    let frame = place(&mut s, FRAME, 40.0, 40.0, "stencil");
    // One object: a square in the frame's stroke, one on the open sheet.
    let two = place(
        &mut s,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="74mm" height="4mm" viewBox="0 0 74 4"><path d="M0 0H4V4H0Z M70 0H74V4H70Z"/></svg>"#,
        43.0,
        68.0,
        "pieces",
    );
    assert_eq!(closed_rings(&cut(&s), two), 2);
    let b = add_bridge(&mut s, &[[45.0, 70.0], [35.0, 70.0]], 2.0);
    let c = cut(&s);
    assert_eq!(layer(&c).spans_used(ObjectId(b)), 1);
    assert_eq!(c.merged_into.get(&ObjectId(two)), None);
    assert_eq!(closed_rings(&c, two), 1, "the square on the sheet");
    let left = c
        .pieces(ObjectId(two))
        .iter()
        .map(|p| p.path.bounding_box())
        .next()
        .unwrap();
    assert!(left.x0 > 110.0, "{left:?}");
    assert!(kept_at(&s, (45.0, 70.0)), "the first square, now sheet");
    assert!(kept_at(&s, (41.0, 70.0)), "the span");
    let _ = frame;
}

#[test]
fn a_band_that_grazes_a_corner_leaves_no_tail() {
    let d = dirs();
    let mut s = session(&d);
    place(&mut s, SQUARE, 40.0, 60.0, "pieces");
    place(&mut s, SQUARE, 50.0, 60.0, "pieces");
    // Along the bottom edge of both squares, on past the second.
    let b = add_bridge(&mut s, &[[42.0, 64.0], [60.0, 64.0]], 2.0);
    assert_eq!(spans_used(&s, b), 1);
    assert!(kept_at(&s, (47.0, 63.5)), "between the squares");
    assert!(!kept_at(&s, (57.0, 64.5)), "no tail past the second square");
    assert!(!kept_at(&s, (54.5, 64.5)), "no tail past the contact");
}

#[test]
fn a_band_across_a_small_dot_joins_only_up_to_it() {
    let d = dirs();
    let mut s = session(&d);
    place(&mut s, FRAME, 40.0, 40.0, "pieces");
    let dot = r#"<svg xmlns="http://www.w3.org/2000/svg" width="1mm" height="1mm" viewBox="0 0 1 1"><path d="M0 0H1V1H0Z"/></svg>"#;
    place(&mut s, dot, 120.0, 69.5, "pieces");
    // 4 mm wide, from the frame's right side over the 1 mm dot and on.
    let b = add_bridge(&mut s, &[[95.0, 70.0], [126.0, 70.0]], 4.0);
    assert_eq!(spans_used(&s, b), 1);
    assert!(kept_at(&s, (110.0, 70.0)), "between the frame and the dot");
    assert!(!kept_at(&s, (123.0, 70.0)), "no tail past the dot");
}

#[test]
fn a_weld_inside_a_stencil_does_not_hold_the_stencil() {
    let d = dirs();
    let mut s = session(&d);
    let frame = place(&mut s, FRAME, 40.0, 40.0, "stencil");
    // Two Pieces squares in the frame's stroke, bridged to each other.
    let a = place(&mut s, SQUARE, 42.0, 55.0, "pieces");
    let b2 = place(&mut s, SQUARE, 42.0, 65.0, "pieces");
    let b = add_bridge(&mut s, &[[44.0, 57.0], [44.0, 67.0]], 2.0);
    let c = cut(&s);
    assert_eq!(layer(&c).spans_used(ObjectId(b)), 1);
    assert_eq!(
        layer(&c).hosts_of(ObjectId(b)),
        vec![ObjectId(a), ObjectId(b2)],
        "the frame {frame} is no host"
    );
}
