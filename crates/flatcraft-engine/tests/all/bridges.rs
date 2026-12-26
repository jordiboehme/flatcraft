//! Bridges in the cut: a strip that keeps the waste it crosses between
//! kept parts, so the parts stay joined.

use crate::common;

use std::sync::Arc;

use common::{dirs, id_call, import_svg, placed_rings, run, session, text_session};
use flatcraft_core::document::ObjectId;
use flatcraft_core::project::Archive;
use flatcraft_engine::Session;
use flatcraft_engine::bridge::span::{self, Status};
use flatcraft_engine::commands::bridge::{
    NO_CUT, NO_FILE, NO_HEIGHT, NO_LINK, NOT_A_BRIDGE, POINTS_FOR_ONE,
};
use flatcraft_engine::cutgeom::{CutGeometry, CutPiece};
use flatcraft_engine::session::{CommandError, Origin};
use kurbo::{BezPath, PathEl, Point, Rect, Shape};
use serde_json::{Value, json};

/// An O, 20 mm wide: a 4 mm stroke round a 12 mm counter, one even-odd
/// path of two circles.
const O_RING: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path fill-rule="evenodd" d="M0 10A10 10 0 1 0 20 10A10 10 0 1 0 0 10Z M4 10A6 6 0 1 0 16 10A6 6 0 1 0 4 10Z"/></svg>"#;

/// A square frame, 60 mm wide, with a 10 mm stroke.
const FRAME: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="60mm" viewBox="0 0 60 60"><path fill-rule="evenodd" d="M0 0H60V60H0Z M10 10V50H50V10Z"/></svg>"#;

/// A five-point star, 6 mm wide.
const STAR: &str = include_str!("../fixtures/star.svg");

/// A 4 mm square.
const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="4mm" height="4mm" viewBox="0 0 4 4"><path d="M0 0H4V4H0Z"/></svg>"#;

/// Imports `svg` with its box's top-left at `(x, y)`, kept as `keep`.
fn place(s: &mut Session, svg: &str, x: f64, y: f64, keep: &str) -> u64 {
    place_named(s, "shape", svg, x, y, keep)
}

/// [`place`] with the object named `name`.
fn place_named(s: &mut Session, name: &str, svg: &str, x: f64, y: f64, keep: &str) -> u64 {
    let id = import_svg(s, name, svg);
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
    run(
        s,
        "object.add_bridge",
        json!({ "points_mm": points, "width_mm": width }),
    )["id"]
        .as_u64()
        .unwrap()
}

/// The error of `id` run as the person; panics when it runs.
fn fails(s: &mut Session, id: &str, params: Value) -> CommandError {
    match s.execute(id, params, Origin::User) {
        Ok(v) => panic!("{id} was not refused: {v}"),
        Err(e) => e,
    }
}

/// The text of a refusal; panics on any other error.
fn refused(e: CommandError) -> String {
    match e {
        CommandError::Refused(why) => why,
        e => panic!("not a refusal: {e:?}"),
    }
}

fn undo_len(s: &Session) -> usize {
    s.doc().undo.undo_len()
}

/// The `document.state` entry of object `id`.
fn state_of(s: &mut Session, id: u64) -> Value {
    let st = run(s, "document.state", json!({}));
    st["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == id)
        .cloned()
        .unwrap_or_else(|| panic!("no object {id} in {st}"))
}

/// The placed points of bridge `id`, mat mm.
fn placed(s: &Session, id: u64) -> Vec<[f64; 2]> {
    flatcraft_engine::bridge::object::placed_points(s.doc().document.get(ObjectId(id)).unwrap())
}

fn same_points(a: &[[f64; 2]], b: &[[f64; 2]], tol: f64) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(p, q)| (p[0] - q[0]).abs() <= tol && (p[1] - q[1]).abs() <= tol)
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
    let thin = include_str!("../fixtures/thin_o.svg");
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
        include_str!("../fixtures/star_hairline.svg"),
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

/// The width of the gap a bridge across the left side of the O at 50,50
/// leaves in its one ring: twice the distance from y = 60 of the ring's
/// points on the left half.
fn left_gap(c: &CutGeometry, o: u64) -> f64 {
    let rings = flattened(c.pieces(ObjectId(o)));
    assert_eq!(rings.len(), 1, "a C");
    2.0 * rings[0]
        .iter()
        .filter(|p| p.x < 57.0)
        .map(|p| (p.y - 60.0).abs())
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn add_bridge_returns_its_hosts_and_spans() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let undo = undo_len(&s);
    let r = run(
        &mut s,
        "object.add_bridge",
        json!({ "points_mm": [[46.0, 60.0], [56.0, 60.0]] }),
    );
    let b = r["id"].as_u64().unwrap();
    assert_eq!(r["hosts"], json!([o]), "{r}");
    assert_eq!(r["spans_used"], 1, "{r}");
    let selected: Vec<u64> = s.doc().selection.iter().map(|i| i.0).collect();
    assert_eq!(selected, vec![b]);
    assert_eq!(undo_len(&s), undo + 1, "one undo step");
    let o2 = s.doc().document.get(ObjectId(b)).unwrap().clone();
    assert_eq!(o2.name, "Bridge 1");
    assert_eq!(o2.bridge.unwrap().hosts, vec![ObjectId(o)]);
}

#[test]
fn add_bridge_refuses_bad_values() {
    let d = dirs();
    let mut s = session(&d);
    o_ring(&mut s, "stencil");
    let undo = undo_len(&s);
    let n = s.doc().document.objects.len();
    let line = |k: usize| -> Vec<[f64; 2]> { (0..k).map(|i| [40.0 + i as f64, 60.0]).collect() };
    for params in [
        json!({ "points_mm": line(1) }),
        json!({ "points_mm": line(33) }),
        json!({ "points_mm": line(2), "width_mm": 0.4 }),
        json!({ "points_mm": line(2), "width_mm": 21.0 }),
    ] {
        let e = fails(&mut s, "object.add_bridge", params.clone());
        assert!(
            matches!(e, CommandError::InvalidParams(_)),
            "{params}: {e:?}"
        );
    }
    assert_eq!(s.doc().document.objects.len(), n);
    assert_eq!(undo_len(&s), undo);
}

#[test]
fn document_state_lists_a_bridge() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let points = [[46.0, 60.0], [56.0, 60.0]];
    let b = add_bridge(&mut s, &points, 2.0);
    let v = state_of(&mut s, b);
    assert_eq!(v["kind"], "bridge", "{v}");
    let br = &v["bridge"];
    let got: Vec<[f64; 2]> = serde_json::from_value(br["points_mm"].clone()).unwrap();
    assert!(same_points(&got, &points, 1e-9), "{br}");
    assert_eq!(br["width_mm"], 2.0);
    assert_eq!(br["auto"], false);
    assert_eq!(br["hosts"], json!([o]));
    assert_eq!(br["spans_used"], 1);
    assert_eq!(br["status"], "holds");
}

#[test]
fn a_width_change_alone_is_one_step_and_rebuilds_the_cut() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    let first = cut(&s);
    assert!((left_gap(&first, o) - 2.0).abs() <= 0.05);
    let undo = undo_len(&s);
    run(
        &mut s,
        "object.set_bridge",
        json!({ "ids": [b], "width_mm": 4.0 }),
    );
    assert_eq!(undo_len(&s), undo + 1, "one undo step");
    let wide = cut(&s);
    assert!(!Arc::ptr_eq(&first, &wide));
    let gap = left_gap(&wide, o);
    assert!((gap - 4.0).abs() <= 0.05, "{gap}");
    run(&mut s, "edit.undo", json!({}));
    let back = cut(&s);
    assert!(!Arc::ptr_eq(&wide, &back));
    let gap = left_gap(&back, o);
    assert!((gap - 2.0).abs() <= 0.05, "{gap}");
}

#[test]
fn set_bridge_refuses_what_is_not_a_bridge() {
    let d = dirs();
    let mut s = session(&d);
    let sq = place(&mut s, SQUARE, 100.0, 100.0, "pieces");
    let e = fails(
        &mut s,
        "object.set_bridge",
        json!({ "ids": [sq], "width_mm": 3.0 }),
    );
    assert_eq!(refused(e), NOT_A_BRIDGE);
    let a = add_bridge(&mut s, &[[10.0, 10.0], [20.0, 10.0]], 2.0);
    let b = add_bridge(&mut s, &[[10.0, 30.0], [20.0, 30.0]], 2.0);
    let undo = undo_len(&s);
    let e = fails(
        &mut s,
        "object.set_bridge",
        json!({ "ids": [a, b], "points_mm": [[0.0, 0.0], [5.0, 0.0]] }),
    );
    assert_eq!(refused(e), POINTS_FOR_ONE);
    let e = fails(
        &mut s,
        "object.set_bridge",
        json!({ "ids": [a], "width_mm": 25.0 }),
    );
    assert!(matches!(e, CommandError::InvalidParams(_)), "{e:?}");
    assert_eq!(undo_len(&s), undo);
}

#[test]
fn linked_bridges_share_their_width() {
    let d = dirs();
    let mut s = session(&d);
    let o1 = o_ring(&mut s, "stencil");
    let o2 = place(&mut s, O_RING, 100.0, 50.0, "stencil");
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    let r = run(
        &mut s,
        "object.copies",
        json!({ "id": b, "count": 1, "linked": true }),
    );
    let c = r["ids"]
        .as_array()
        .and_then(|a| a.iter().filter_map(Value::as_u64).find(|id| *id != b))
        .unwrap_or_else(|| panic!("a copy: {r}"));
    // Across the left side of the second O.
    run(
        &mut s,
        "object.move",
        json!({ "ids": [c], "x_mm": 95.0, "y_mm": 59.0 }),
    );
    run(
        &mut s,
        "object.set_bridge",
        json!({ "ids": [c], "width_mm": 2.0 }),
    );
    let at = (placed(&s, b), placed(&s, c));
    run(
        &mut s,
        "object.set_bridge",
        json!({ "ids": [c], "width_mm": 3.0 }),
    );
    let doc = &s.doc().document;
    let (ob, oc) = (doc.get(ObjectId(b)).unwrap(), doc.get(ObjectId(c)).unwrap());
    assert!(ob.shares_with(oc), "still linked");
    let (bb, bc) = (ob.bridge.as_ref().unwrap(), oc.bridge.as_ref().unwrap());
    assert_eq!((bb.width_mm, bc.width_mm), (3.0, 3.0));
    assert_eq!(bb.hosts, vec![ObjectId(o1)]);
    assert_eq!(bc.hosts, vec![ObjectId(o2)]);
    assert!(!bb.auto && !bc.auto);
    assert!(same_points(&placed(&s, b), &at.0, 1e-9), "b stays");
    assert!(same_points(&placed(&s, c), &at.1, 1e-9), "c stays");
}

#[test]
fn scaling_a_bridge_scales_its_points_not_its_width() {
    let d = dirs();
    let mut s = session(&d);
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    run(&mut s, "object.scale", json!({ "ids": [b], "factor": 2.0 }));
    let p = placed(&s, b);
    let len = (p[1][0] - p[0][0]).hypot(p[1][1] - p[0][1]);
    assert!((len - 20.0).abs() < 1e-9, "{p:?}");
    let o = s.doc().document.get(ObjectId(b)).unwrap();
    assert_eq!(o.bridge.as_ref().unwrap().width_mm, 2.0);
    assert_eq!((o.transform.scale_x, o.transform.scale_y), (1.0, 1.0));
}

#[test]
fn a_bridge_has_no_cut_options_or_keep() {
    let d = dirs();
    let mut s = session(&d);
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    for (cmd, params) in [
        (
            "object.set_cut_options",
            json!({ "ids": [b], "mode": "all_lines" }),
        ),
        ("object.set_keep", json!({ "ids": [b], "keep": "stencil" })),
        (
            "object.keep_at",
            json!({ "ids": [b], "points": [{ "x_mm": 50.0, "y_mm": 60.0 }] }),
        ),
    ] {
        assert_eq!(refused(fails(&mut s, cmd, params)), NO_CUT, "{cmd}");
    }
}

#[test]
fn checks_skip_bridges_and_bridged_pairs() {
    let d = dirs();
    let mut s = session(&d);
    o_ring(&mut s, "stencil");
    let a = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    let b = add_bridge(&mut s, &[[64.0, 60.0], [74.0, 60.0]], 2.0);
    let check = run(&mut s, "document.check", json!({}));
    for i in check["issues"].as_array().unwrap() {
        let named = i["object_ids"]
            .as_array()
            .unwrap()
            .iter()
            .any(|id| *id == a || *id == b);
        let code = i["code"].as_str().unwrap();
        assert!(
            !(named
                && ["open_paths", "no_paths", "objects_close", "objects_overlap"].contains(&code)),
            "{i}"
        );
    }

    // Two Pieces squares half a millimetre apart, joined by a bridge.
    let d = dirs();
    let mut s = session(&d);
    let p = place(&mut s, SQUARE, 40.0, 60.0, "pieces");
    let q = place(&mut s, SQUARE, 44.5, 60.0, "pieces");
    let close = |s: &mut Session| {
        run(s, "document.check", json!({}))["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["code"] == "objects_close" && i["object_ids"] == json!([p, q]))
    };
    assert!(close(&mut s), "close without the bridge");
    add_bridge(&mut s, &[[42.0, 62.0], [46.5, 62.0]], 2.0);
    assert!(!close(&mut s), "no pair once bridged");

    // Two stencil Os half a millimetre apart, each held by one bridge from
    // its counter to the sheet between them: both keep their rings.
    let d = dirs();
    let mut s = session(&d);
    let o1 = o_ring(&mut s, "stencil");
    let o2 = place(&mut s, O_RING, 70.5, 50.0, "stencil");
    let close = |s: &mut Session| {
        run(s, "document.check", json!({}))["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["code"] == "objects_close" && i["object_ids"] == json!([o1, o2]))
    };
    assert!(close(&mut s), "close without the bridge");
    let b = add_bridge(&mut s, &[[60.0, 60.0], [80.5, 60.0]], 2.0);
    let c = cut(&s);
    assert_eq!(
        layer(&c).hosts_of(ObjectId(b)),
        vec![ObjectId(o1), ObjectId(o2)]
    );
    assert!(!c.pieces(ObjectId(o1)).is_empty() && !c.pieces(ObjectId(o2)).is_empty());
    assert!(!close(&mut s), "no pair once one bridge holds both");
}

#[test]
fn only_bridges_is_nothing_to_cut_without_a_skipped_line() {
    let d = dirs();
    let mut s = session(&d);
    add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    let v = run(&mut s, "job.preview", json!({}));
    assert_eq!(v["ready"], false, "{v}");
    let codes: Vec<&str> = v["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, vec!["empty_document"], "{v}");
    let text = v.to_string().to_lowercase();
    assert!(!text.contains("skipped") && !text.contains("hidden"), "{v}");
}

#[test]
fn a_job_with_a_bridge_has_no_warning_about_it() {
    let d = dirs();
    let mut s = session(&d);
    o_ring(&mut s, "stencil");
    add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    let hidden = add_bridge(&mut s, &[[64.0, 60.0], [74.0, 60.0]], 2.0);
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [hidden], "visible": false }),
    );
    let v = run(&mut s, "job.preview", json!({}));
    assert_eq!(v["ready"], true, "{v}");
    let said = format!("{} {}", v["warnings"], v["issues"]);
    assert!(!said.contains("Bridge"), "{said}");
}

#[test]
fn a_selection_without_its_bridge_is_sent_bridged() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let plain = run(&mut s, "job.send", json!({ "ids": [o] }))["toolpaths"]
        .as_u64()
        .unwrap();
    add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    let all = run(&mut s, "job.send", json!({}))["toolpaths"]
        .as_u64()
        .unwrap();
    let only = run(&mut s, "job.send", json!({ "ids": [o] }))["toolpaths"]
        .as_u64()
        .unwrap();
    assert!(all < plain, "the bridge joins the two rings: {all} {plain}");
    assert_eq!(only, all, "sent alone, the O is still bridged");
    let input = flatcraft_engine::job::JobInput::of(&s).unwrap();
    let ex = flatcraft_engine::export::collect(&input, Some(&[ObjectId(o)]), false).unwrap();
    let shapes: usize = ex.objects.iter().map(|x| x.shapes.len()).sum();
    assert_eq!(shapes, 1, "one C");
    assert!(ex.objects.iter().all(|x| x.shapes.iter().all(|s| s.closed)));
}

#[test]
fn every_id_command_refuses_or_keeps_a_bridge_whole() {
    let d = dirs();
    for c in flatcraft_engine::registry::all() {
        let mut s = session(&d);
        o_ring(&mut s, "stencil");
        let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
        let Some(params) = id_call(c.id(), b) else {
            continue;
        };
        // Whatever it answers, every bridge left is whole.
        let _ = s.execute(c.id(), params, Origin::User);
        for o in &s.doc().document.objects {
            let Some(br) = &o.bridge else { continue };
            assert!(br.check().is_ok(), "{}: {:?}", c.id(), br.check());
            assert_eq!(o.geometry.len(), 1, "{}", c.id());
            let p = &o.geometry[0];
            assert!(
                !is_closed(&p.path) && p.paint.fill.is_none() && p.paint.stroke.is_none(),
                "{}: the centre line",
                c.id()
            );
            assert_eq!(
                (o.transform.scale_x.abs(), o.transform.scale_y.abs()),
                (1.0, 1.0),
                "{}",
                c.id()
            );
        }
    }
    // The one-object commands refuse.
    let mut s = session(&d);
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    let file = d.out.path().join("x.svg");
    std::fs::write(&file, SQUARE).unwrap();
    for (cmd, params, why) in [
        ("object.shapes", json!({ "id": b }), NO_CUT),
        ("object.break_apart", json!({ "ids": [b] }), NO_CUT),
        (
            "object.offset",
            json!({ "ids": [b], "distance_mm": 2.0 }),
            NO_CUT,
        ),
        ("object.text_to_paths", json!({ "ids": [b] }), NO_CUT),
        ("object.reload", json!({ "ids": [b] }), NO_FILE),
        (
            "object.retrace",
            json!({ "id": b, "settings": {} }),
            NO_FILE,
        ),
        ("object.relink", json!({ "id": b, "path": file }), NO_FILE),
    ] {
        assert_eq!(refused(fails(&mut s, cmd, params)), why, "{cmd}");
    }
    let sq = place(&mut s, SQUARE, 100.0, 100.0, "pieces");
    assert_eq!(
        refused(fails(&mut s, "object.link", json!({ "ids": [b, sq] }))),
        NO_LINK
    );
}

#[test]
fn the_height_of_a_straight_bridge_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    let undo = undo_len(&s);
    let e = fails(
        &mut s,
        "object.scale",
        json!({ "ids": [b], "height_mm": 5.0, "keep_aspect": false }),
    );
    assert_eq!(refused(e), NO_HEIGHT);
    assert_eq!(undo_len(&s), undo, "no undo step");
    // In a selection the bridge is passed by and the rest scales.
    let o = o_ring(&mut s, "stencil");
    let before = (placed(&s, b), placed_rings(&s, o));
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [o, b], "height_mm": 30.0, "keep_aspect": false }),
    );
    assert!(
        same_points(&placed(&s, b), &before.0, 1e-9),
        "the bridge stays"
    );
    assert_ne!(placed_rings(&s, o), before.1, "the O changes");
    // Its width moves its points.
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [b], "width_mm": 22.0, "keep_aspect": false }),
    );
    let p = placed(&s, b);
    assert!((p[1][0] - p[0][0] - 20.0).abs() <= 1e-9, "{p:?}");
}

#[test]
fn a_bridge_survives_save_and_open() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 3.0);
    let before = s.doc().document.get(ObjectId(b)).unwrap().clone();
    let path = d.out.path().join("b.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let mut s2 = session(&d);
    let r = run(&mut s2, "project.open", json!({ "path": path }));
    assert_eq!(r["warnings"], json!([]), "{r}");
    let after = s2.doc().document.get(ObjectId(b)).unwrap().clone();
    let (x, y) = (before.bridge.unwrap(), after.bridge.clone().unwrap());
    assert_eq!(x.points_mm, y.points_mm);
    assert_eq!((x.width_mm, x.auto), (y.width_mm, y.auto));
    assert_eq!(y.hosts, vec![ObjectId(o)]);
    assert!(same_points(&placed(&s, b), &placed(&s2, b), 1e-9));
    assert_eq!(spans_used(&s2, b), 1);
    assert_eq!(after.geometry.len(), 1);
    assert!(!is_closed(&after.geometry[0].path), "the centre line");
}

#[test]
fn linked_bridges_stay_linked_after_save_and_open() {
    let d = dirs();
    let mut s = session(&d);
    o_ring(&mut s, "stencil");
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    let r = run(
        &mut s,
        "object.copies",
        json!({ "id": b, "count": 1, "linked": true }),
    );
    let c = r["ids"]
        .as_array()
        .and_then(|a| a.iter().filter_map(Value::as_u64).find(|id| *id != b))
        .unwrap();
    let path = d.out.path().join("l.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let mut s2 = session(&d);
    let r = run(&mut s2, "project.open", json!({ "path": path }));
    assert_eq!(r["warnings"], json!([]), "{r}");
    let doc = &s2.doc().document;
    let (ob, oc) = (doc.get(ObjectId(b)).unwrap(), doc.get(ObjectId(c)).unwrap());
    assert!(ob.shares_with(oc));
    assert!(ob.link_group.is_some() && ob.link_group == oc.link_group);
    assert!(same_points(&placed(&s, c), &placed(&s2, c), 1e-9));
}

#[test]
fn a_stencil_text_is_held_by_bridges() {
    let d = dirs();
    let mut s = text_session(&d);
    let t = run(
        &mut s,
        "object.text",
        json!({ "text": "BOOK", "at": { "x": 20.0, "y": 60.0 }, "size_mm": 20.0 }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [t], "keep": "stencil" }),
    );
    let boxes: Vec<Rect> = cut(&s)
        .pieces(ObjectId(t))
        .iter()
        .map(|p| p.path.bounding_box())
        .collect();
    // A counter is a ring inside another; its letter is the smallest such.
    let inside =
        |a: &Rect, b: &Rect| a != b && b.x0 <= a.x0 && b.y0 <= a.y0 && b.x1 >= a.x1 && b.y1 >= a.y1;
    let counters: Vec<(Rect, Rect)> = boxes
        .iter()
        .filter_map(|c| {
            let letter = boxes
                .iter()
                .filter(|l| inside(c, l))
                .min_by(|a, b| a.area().total_cmp(&b.area()))?;
            Some((*c, *letter))
        })
        .collect();
    assert_eq!(counters.len(), 4, "B has two, each O one: {boxes:?}");
    // From the middle of each counter left, out of its letter.
    let bridges: Vec<u64> = counters
        .iter()
        .map(|(c, l)| {
            let y = c.center().y;
            add_bridge(&mut s, &[[c.center().x, y], [l.x0 - 0.3, y]], 1.0)
        })
        .collect();
    let c = cut(&s);
    for b in bridges {
        assert_eq!(layer(&c).spans_used(ObjectId(b)), 1, "bridge {b}");
        assert_eq!(layer(&c).hosts_of(ObjectId(b)), vec![ObjectId(t)]);
    }
}

#[test]
fn a_damaged_bridge_is_removed_on_open() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    let path = d.out.path().join("d.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let mut archive = Archive::read(&path).unwrap();
    let objects = archive.project["objects"].as_array_mut().unwrap();
    let k = objects.iter().position(|v| v["id"] == b).unwrap();
    objects[k]["bridge"]["width_mm"] = json!(0.1);
    let p2 = d.out.path().join("d2.flatcraft");
    archive.write(&p2).unwrap();
    let mut s2 = session(&d);
    let r = run(&mut s2, "project.open", json!({ "path": p2 }));
    let warnings = r["warnings"].to_string();
    assert!(
        warnings.contains("'Bridge 1' was damaged and was removed."),
        "{r}"
    );
    let doc = &s2.doc().document;
    assert!(doc.get(ObjectId(b)).is_none());
    assert!(doc.get(ObjectId(o)).is_some());
}

/// A bridge's points, the scale asked, and the width and height it must
/// get.
type Case<'a> = (&'a [[f64; 2]], Value, Option<f64>, Option<f64>);

#[test]
fn a_size_asked_of_a_bridge_is_the_size_it_gets() {
    let d = dirs();
    let mut s = session(&d);
    let size = |s: &mut Session, id: u64| {
        let b = &state_of(s, id)["bounds_mm"];
        (
            b["x1"].as_f64().unwrap() - b["x0"].as_f64().unwrap(),
            b["y1"].as_f64().unwrap() - b["y0"].as_f64().unwrap(),
        )
    };
    let cases: [Case; 5] = [
        // Slanted, the same both ways.
        (
            &[[40.0, 40.0], [50.0, 50.0]],
            json!({ "width_mm": 22.0 }),
            Some(22.0),
            None,
        ),
        // Slanted, the width alone.
        (
            &[[40.0, 40.0], [50.0, 50.0]],
            json!({ "width_mm": 22.0, "keep_aspect": false }),
            Some(22.0),
            None,
        ),
        // Bent, the height.
        (
            &[[40.0, 40.0], [50.0, 40.0], [50.0, 50.0]],
            json!({ "height_mm": 30.0 }),
            None,
            Some(30.0),
        ),
        // Straight across, its length.
        (
            &[[46.0, 60.0], [56.0, 60.0]],
            json!({ "width_mm": 22.0, "keep_aspect": false }),
            Some(22.0),
            None,
        ),
        // Straight down, its length.
        (
            &[[60.0, 40.0], [60.0, 55.0]],
            json!({ "height_mm": 7.0 }),
            None,
            Some(7.0),
        ),
    ];
    for (points, mut params, w, h) in cases {
        let b = add_bridge(&mut s, points, 2.0);
        params["ids"] = json!([b]);
        run(&mut s, "object.scale", params.clone());
        let (gw, gh) = size(&mut s, b);
        if let Some(w) = w {
            assert!((gw - w).abs() <= 1e-6, "{params}: width {gw}");
        }
        if let Some(h) = h {
            assert!((gh - h).abs() <= 1e-6, "{params}: height {gh}");
        }
        let o = s.doc().document.get(ObjectId(b)).unwrap();
        assert_eq!(o.bridge.as_ref().unwrap().width_mm, 2.0);
    }
    // A size the band's own width already takes is refused.
    let b = add_bridge(&mut s, &[[40.0, 80.0], [50.0, 90.0]], 2.0);
    let e = fails(
        &mut s,
        "object.scale",
        json!({ "ids": [b], "width_mm": 1.0 }),
    );
    assert!(matches!(e, CommandError::InvalidParams(_)), "{e:?}");
}

// ---------------------------------------------------------------- follow

/// "BOOK" in plain paths, 20 mm tall with 3 mm strokes, one object: the B
/// has two counters and each O one.
const BOOK: &str = include_str!("../fixtures/book.svg");

/// BOOK with its box's top-left at 20,20, kept as a stencil.
fn book(s: &mut Session) -> u64 {
    place_named(s, "BOOK", BOOK, 20.0, 20.0, "stencil")
}

/// BOOK with a bridge from each of its 4 counters left, out through the
/// stroke to the sheet.
fn book_with_bridges(s: &mut Session) -> (u64, Vec<u64>) {
    let b = book(s);
    let lines = [
        [[27.0, 25.75], [19.0, 25.75]],
        [[27.0, 34.25], [19.0, 34.25]],
        [[45.0, 30.0], [37.0, 30.0]],
        [[63.0, 30.0], [55.0, 30.0]],
    ];
    let bridges: Vec<u64> = lines.iter().map(|l| add_bridge(s, l, 2.0)).collect();
    for id in &bridges {
        assert_eq!(hosts(s, *id), vec![b], "bridge {id}");
    }
    (b, bridges)
}

fn bridge_of(s: &Session, id: u64) -> flatcraft_core::bridge::Bridge {
    s.doc()
        .document
        .get(ObjectId(id))
        .and_then(|o| o.bridge.clone())
        .unwrap()
}

fn hosts(s: &Session, id: u64) -> Vec<u64> {
    bridge_of(s, id).hosts.iter().map(|h| h.0).collect()
}

/// Where object `id` is placed: local mm to mat mm.
fn placement(s: &Session, id: u64) -> kurbo::Affine {
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    o.transform.affine(o.local_bounds)
}

fn moved(points: &[[f64; 2]], d: kurbo::Affine) -> Vec<[f64; 2]> {
    points
        .iter()
        .map(|p| {
            let q = d * Point::new(p[0], p[1]);
            [q.x, q.y]
        })
        .collect()
}

fn set_auto(s: &mut Session, id: u64) {
    s.doc_mut()
        .document
        .get_mut(ObjectId(id))
        .and_then(|o| o.bridge.as_mut())
        .unwrap()
        .auto = true;
}

/// The two squares 2 mm apart, as pieces, with a bridge joining them.
fn two_squares(s: &mut Session) -> (u64, u64, u64) {
    let a = place(s, SQUARE, 40.0, 40.0, "pieces");
    let c = place(s, SQUARE, 46.0, 40.0, "pieces");
    let b = add_bridge(s, &[[42.0, 42.0], [48.0, 42.0]], 1.0);
    assert_eq!(hosts(s, b), vec![a, c]);
    (a, c, b)
}

#[test]
fn bridges_follow_a_rigid_move_of_their_hosts() {
    let d = dirs();
    let mut s = session(&d);
    let (b, bridges) = book_with_bridges(&mut s);
    let before: Vec<_> = bridges.iter().map(|id| placed(&s, *id)).collect();
    let undo = undo_len(&s);
    run(
        &mut s,
        "object.move",
        json!({ "ids": [b], "dx_mm": 10.0, "dy_mm": 5.0 }),
    );
    assert_eq!(undo_len(&s), undo + 1, "one undo step");
    let shift = kurbo::Affine::translate((10.0, 5.0));
    for (id, was) in bridges.iter().zip(&before) {
        assert!(
            same_points(&placed(&s, *id), &moved(was, shift), 1e-9),
            "bridge {id}: {:?}",
            placed(&s, *id)
        );
        assert_eq!(hosts(&s, *id), vec![b]);
    }
    run(&mut s, "edit.undo", json!({}));
    for (id, was) in bridges.iter().zip(&before) {
        assert!(same_points(&placed(&s, *id), was, 1e-9), "bridge {id}");
    }
}

#[test]
fn bridges_follow_rotate_and_mirror() {
    let d = dirs();
    let mut s = session(&d);
    let (b, bridges) = book_with_bridges(&mut s);
    for (cmd, params) in [
        ("object.rotate", json!({ "ids": [b], "degrees": 90.0 })),
        ("object.mirror", json!({ "ids": [b], "axis": "horizontal" })),
    ] {
        let at = placement(&s, b);
        let before: Vec<_> = bridges.iter().map(|id| placed(&s, *id)).collect();
        run(&mut s, cmd, params);
        let d = placement(&s, b) * at.inverse();
        for (id, was) in bridges.iter().zip(&before) {
            assert!(
                same_points(&placed(&s, *id), &moved(was, d), 1e-9),
                "{cmd}: bridge {id}"
            );
            assert_eq!(hosts(&s, *id), vec![b], "{cmd}");
        }
    }
}

#[test]
fn a_bridge_on_two_hosts_follows_only_when_both_move_alike() {
    let d = dirs();
    let mut s = session(&d);
    let (a, c, b) = two_squares(&mut s);
    let before = placed(&s, b);
    run(&mut s, "object.move", json!({ "ids": [a], "dx_mm": 1.0 }));
    assert!(
        same_points(&placed(&s, b), &before, 0.0),
        "the bridge stays"
    );
    assert_eq!(hosts(&s, b), vec![a, c]);
    run(
        &mut s,
        "object.move",
        json!({ "ids": [a, c], "dy_mm": 3.0 }),
    );
    let down = moved(&before, kurbo::Affine::translate((0.0, 3.0)));
    assert!(same_points(&placed(&s, b), &down, 1e-9), "both moved alike");
}

#[test]
fn a_hand_moved_auto_bridge_becomes_a_hand_bridge() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    set_auto(&mut s, b);
    assert_eq!(hosts(&s, b), vec![o]);
    run(&mut s, "object.move", json!({ "ids": [b], "dx_mm": 40.0 }));
    let br = bridge_of(&s, b);
    assert!(!br.auto, "moved by hand");
    assert_eq!(br.hosts, Vec::<ObjectId>::new(), "it holds nothing there");
    // Back on the O, it holds the O again.
    run(&mut s, "object.move", json!({ "ids": [b], "dx_mm": -40.0 }));
    assert_eq!(hosts(&s, b), vec![o]);
}

#[test]
fn a_bridge_follows_its_host_on_the_first_move_after_open() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    let path = d.out.path().join("f.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let mut s2 = session(&d);
    run(&mut s2, "project.open", json!({ "path": path }));
    let before = placed(&s2, b);
    run(&mut s2, "object.move", json!({ "ids": [o], "dx_mm": 10.0 }));
    let right = moved(&before, kurbo::Affine::translate((10.0, 0.0)));
    assert!(same_points(&placed(&s2, b), &right, 1e-9));
    assert_eq!(hosts(&s2, b), vec![o]);
}

#[test]
fn after_a_scale_of_the_host_a_later_move_still_carries_the_bridge() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    let before = placed(&s, b);
    run(&mut s, "object.scale", json!({ "ids": [o], "factor": 1.2 }));
    assert!(
        same_points(&placed(&s, b), &before, 0.0),
        "a scale is not carried"
    );
    run(&mut s, "object.move", json!({ "ids": [o], "dx_mm": 10.0 }));
    let right = moved(&before, kurbo::Affine::translate((10.0, 0.0)));
    assert!(same_points(&placed(&s, b), &right, 1e-9));
}

#[test]
fn a_bridge_without_hosts_never_moves() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let sq = place(&mut s, SQUARE, 100.0, 40.0, "pieces");
    let free = add_bridge(&mut s, &[[150.0, 150.0], [160.0, 150.0]], 2.0);
    assert!(hosts(&s, free).is_empty());
    let before = placed(&s, free);
    run(
        &mut s,
        "object.move",
        json!({ "ids": [o, sq], "dx_mm": 10.0, "dy_mm": 4.0 }),
    );
    assert!(same_points(&placed(&s, free), &before, 0.0));
}

#[test]
fn scaling_a_stencil_with_its_auto_bridges_keeps_them_auto() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    set_auto(&mut s, b);
    let at = placement(&s, o);
    let before = placed(&s, b);
    // Scaled together, about one anchor, the bridge stays where it holds.
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [o, b], "factor": 1.5, "group": true }),
    );
    let d = placement(&s, o) * at.inverse();
    assert!(same_points(&placed(&s, b), &moved(&before, d), 1e-9));
    let br = bridge_of(&s, b);
    assert!(br.auto, "still placed by Auto bridges");
    assert_eq!(br.hosts, vec![ObjectId(o)]);
    assert_eq!(br.width_mm, 2.0);
}

#[test]
fn a_group_move_keeps_an_auto_bridge_auto() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    set_auto(&mut s, b);
    let g = run(&mut s, "object.group", json!({ "ids": [o, b] }))["group_id"]
        .as_u64()
        .unwrap();
    let before = placed(&s, b);
    run(&mut s, "object.move", json!({ "ids": [g], "dx_mm": 10.0 }));
    let right = moved(&before, kurbo::Affine::translate((10.0, 0.0)));
    assert!(same_points(&placed(&s, b), &right, 1e-9));
    let br = bridge_of(&s, b);
    assert!(br.auto);
    assert_eq!(br.hosts, vec![ObjectId(o)]);
}

#[test]
fn a_deleted_host_leaves_the_list() {
    let d = dirs();
    let mut s = session(&d);
    let (a, c, b) = two_squares(&mut s);
    run(&mut s, "object.delete", json!({ "ids": [a] }));
    // Its other end now lies on the open sheet, so it holds no place: its
    // hosts are what it holds in the cut.
    let live: Vec<u64> = layer(&cut(&s))
        .hosts_of(ObjectId(b))
        .iter()
        .map(|h| h.0)
        .collect();
    assert_eq!(hosts(&s, b), live);
    assert!(!live.contains(&a) && !live.contains(&c), "{live:?}");
}

#[test]
fn a_command_that_changes_nothing_leaves_bridges_alone() {
    let d = dirs();
    let mut s = session(&d);
    let (b, bridges) = book_with_bridges(&mut s);
    set_auto(&mut s, bridges[0]);
    let before: Vec<_> = bridges
        .iter()
        .map(|id| {
            let o = s.doc().document.get(ObjectId(*id)).unwrap().clone();
            (o.transform, o.bridge.unwrap())
        })
        .collect();
    run(&mut s, "object.rename", json!({ "id": b, "name": "Book" }));
    for (id, (t, was)) in bridges.iter().zip(&before) {
        let o = s.doc().document.get(ObjectId(*id)).unwrap();
        let now = o.bridge.as_ref().unwrap();
        let bits = |p: &[[f64; 2]]| -> Vec<[u64; 2]> {
            p.iter().map(|q| [q[0].to_bits(), q[1].to_bits()]).collect()
        };
        assert_eq!(bits(&now.points_mm), bits(&was.points_mm), "bridge {id}");
        assert_eq!(now.width_mm.to_bits(), was.width_mm.to_bits());
        assert_eq!((now.auto, &now.hosts), (was.auto, &was.hosts));
        assert_eq!(
            [
                o.transform.center_mm.x.to_bits(),
                o.transform.center_mm.y.to_bits(),
                o.transform.rotation_deg.to_bits()
            ],
            [
                t.center_mm.x.to_bits(),
                t.center_mm.y.to_bits(),
                t.rotation_deg.to_bits()
            ]
        );
        assert_eq!(o.transform.mirror, t.mirror);
    }
}

#[test]
fn copies_of_a_stencil_with_its_bridges_follow_their_own_hosts() {
    let d = dirs();
    let mut s = session(&d);
    let (b, bridges) = book_with_bridges(&mut s);
    let mut ids = vec![b];
    ids.extend(&bridges);
    let known: Vec<u64> = s.doc().document.objects.iter().map(|o| o.id.0).collect();
    run(
        &mut s,
        "object.duplicate",
        json!({ "ids": ids, "offset_mm": [0.0, 40.0] }),
    );
    let doc = &s.doc().document;
    let new: Vec<_> = doc
        .objects
        .iter()
        .filter(|o| !known.contains(&o.id.0))
        .collect();
    let copy = new.iter().find(|o| o.bridge.is_none()).unwrap().id;
    let copied: Vec<u64> = new
        .iter()
        .filter(|o| o.bridge.is_some())
        .map(|o| o.id.0)
        .collect();
    assert_eq!(copied.len(), 4);
    for id in &copied {
        assert_eq!(hosts(&s, *id), vec![copy.0], "copied bridge {id}");
    }
    let copies_before: Vec<_> = copied.iter().map(|id| placed(&s, *id)).collect();
    for id in &bridges {
        assert_eq!(hosts(&s, *id), vec![b], "the originals keep theirs");
    }
    // The copies follow their own stencil.
    let before = placed(&s, bridges[0]);
    run(
        &mut s,
        "object.move",
        json!({ "ids": [copy.0], "dx_mm": 7.0 }),
    );
    assert!(same_points(&placed(&s, bridges[0]), &before, 0.0));
    let right = kurbo::Affine::translate((7.0, 0.0));
    for (id, was) in copied.iter().zip(&copies_before) {
        assert!(
            same_points(&placed(&s, *id), &moved(was, right), 1e-9),
            "copied bridge {id} follows the copy"
        );
    }
}

#[test]
fn a_bridge_on_a_linked_outline_follows_its_original() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "pieces");
    let outline = run(
        &mut s,
        "object.offset",
        json!({ "ids": [o], "distance_mm": 3.0 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [outline], "keep": "stencil" }),
    );
    // Across the whole disc, sheet to sheet.
    let b = add_bridge(&mut s, &[[44.0, 60.0], [76.0, 60.0]], 2.0);
    assert_eq!(hosts(&s, b), vec![outline]);
    let (before, at) = (placed(&s, b), placement(&s, outline));
    run(&mut s, "object.move", json!({ "ids": [o], "dx_mm": 10.0 }));
    let d = placement(&s, outline) * at.inverse();
    assert!(
        (d.translation().x - 10.0).abs() < 1e-9,
        "the outline follows"
    );
    let right = moved(&before, kurbo::Affine::translate((10.0, 0.0)));
    assert!(same_points(&placed(&s, b), &right, 1e-9));
    assert_eq!(hosts(&s, b), vec![outline]);
}

#[test]
fn a_bridge_copied_alone_has_no_hosts() {
    let d = dirs();
    let mut s = session(&d);
    o_ring(&mut s, "stencil");
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    run(&mut s, "object.copy", json!({ "ids": [b] }));
    let r = run(&mut s, "object.paste", json!({}));
    let copy = r["objects"][0].as_u64().unwrap();
    assert_ne!(copy, b);
    assert!(hosts(&s, copy).is_empty());
    // Copied with its host, it holds the host's copy.
    let o = s.doc().document.objects[0].id.0;
    run(&mut s, "object.copy", json!({ "ids": [o, b] }));
    let r = run(&mut s, "object.paste", json!({}));
    let pasted: Vec<u64> = r["objects"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_u64)
        .collect();
    let doc = &s.doc().document;
    let (shape, bridge): (Vec<u64>, Vec<u64>) = pasted
        .iter()
        .partition(|id| doc.get(ObjectId(**id)).unwrap().bridge.is_none());
    assert_eq!(hosts(&s, bridge[0]), shape);
}

#[test]
fn arrange_once_carries_bridges_and_never_packs_them() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    let free = add_bridge(&mut s, &[[150.0, 150.0], [160.0, 150.0]], 2.0);
    let centre = |s: &Session| placement(s, o) * Point::new(10.0, 10.0);
    let (c0, p0) = (centre(&s), placed(&s, b));
    let r = run(&mut s, "arrange.auto", json!({ "ids": [o, b] }));
    let listed = |k: &str| -> Vec<u64> {
        r[k].as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_u64)
            .collect()
    };
    assert_eq!(listed("placed"), vec![o], "{r}");
    assert!(!listed("fixed").contains(&free), "{r}");
    assert!(!listed("fixed").contains(&b), "{r}");
    let c1 = centre(&s);
    assert!(c1.distance(c0) > 1.0, "the O moved");
    let shift = kurbo::Affine::translate(c1 - c0);
    assert!(same_points(&placed(&s, b), &moved(&p0, shift), 1e-9));
    assert_eq!(hosts(&s, b), vec![o]);
    // A bridge alone is never packed, and nothing else is packed for it.
    let c1 = centre(&s);
    let r = run(&mut s, "arrange.auto", json!({ "ids": [free] }));
    assert_eq!(r["placed"], json!([]), "{r}");
    assert_eq!(centre(&s), c1);
}

#[test]
fn a_bridge_follows_a_stencil_it_started_to_hold() {
    let d = dirs();
    let mut s = session(&d);
    // On Pieces the counter is no waste: the bridge holds nothing yet.
    let o = o_ring(&mut s, "pieces");
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    assert!(hosts(&s, b).is_empty());
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [o], "keep": "stencil" }),
    );
    assert_eq!(hosts(&s, b), vec![o], "it holds the O now");
    let before = placed(&s, b);
    let at = placement(&s, o);
    run(
        &mut s,
        "object.move",
        json!({ "ids": [o], "dx_mm": 30.0, "dy_mm": 10.0 }),
    );
    let d = placement(&s, o) * at.inverse();
    assert!(
        same_points(&placed(&s, b), &moved(&before, d), 1e-9),
        "it came along with the O"
    );
    assert_eq!(hosts(&s, b), vec![o]);
    assert_eq!(layer(&cut(&s)).hosts_of(ObjectId(b)), vec![ObjectId(o)]);
    // Back to Pieces it holds nothing, and stays when the O moves.
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [o], "keep": "pieces" }),
    );
    assert!(hosts(&s, b).is_empty());
    let here = placed(&s, b);
    run(&mut s, "object.move", json!({ "ids": [o], "dx_mm": 20.0 }));
    assert!(same_points(&placed(&s, b), &here, 0.0), "it stays");
}

/// Moves `o` by `dx` mm and tells whether bridge `b` came along.
fn moves_along(s: &mut Session, o: u64, b: u64, dx: f64) -> bool {
    let was = placed(s, b);
    run(s, "object.move", json!({ "ids": [o], "dx_mm": dx }));
    let shift = kurbo::Affine::translate((dx, 0.0));
    same_points(&placed(s, b), &moved(&was, shift), 1e-9)
}

#[test]
fn a_skipped_or_hidden_host_still_carries_its_bridge() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    assert_eq!(hosts(&s, b), vec![o]);
    // Skipped for a test cut of something else, moved, then cut again.
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [o], "cut": false }),
    );
    assert_eq!(hosts(&s, b), vec![o], "a skipped host stays a host");
    assert!(moves_along(&mut s, o, b, 30.0), "it follows a skipped host");
    run(&mut s, "object.set_cut", json!({ "ids": [o], "cut": true }));
    assert_eq!(hosts(&s, b), vec![o]);
    assert_eq!(layer(&cut(&s)).hosts_of(ObjectId(b)), vec![ObjectId(o)]);
    // Hidden, moved, shown again.
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [o], "visible": false }),
    );
    assert!(moves_along(&mut s, o, b, 30.0), "it follows a hidden host");
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [o], "visible": true }),
    );
    assert_eq!(hosts(&s, b), vec![o]);
    assert_eq!(layer(&cut(&s)).hosts_of(ObjectId(b)), vec![ObjectId(o)]);
}

#[test]
fn a_carried_bridge_takes_on_no_shape_that_stayed() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let b = add_bridge(&mut s, &[[36.0, 60.0], [56.0, 60.0]], 2.0);
    // A second O whose counter the bridge's outer end lands in.
    let x = place(&mut s, O_RING, 86.0, 50.0, "stencil");
    assert_eq!(hosts(&s, b), vec![o]);
    assert!(moves_along(&mut s, o, b, 60.0));
    let live = layer(&cut(&s)).hosts_of(ObjectId(b));
    assert!(live.contains(&ObjectId(x)), "it lies across X: {live:?}");
    assert_eq!(hosts(&s, b), vec![o], "X did not move with it");
    assert!(moves_along(&mut s, o, b, 40.0), "it goes on with the O");
}

#[test]
fn a_drag_across_another_stencil_leaves_no_bridge_behind() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let b = add_bridge(&mut s, &[[36.0, 60.0], [56.0, 60.0]], 2.0);
    let x = place(&mut s, O_RING, 86.0, 50.0, "stencil");
    let was = placed(&s, b);
    // Over X and beyond, as a window drag sends it.
    for _ in 0..24 {
        run(
            &mut s,
            "object.move",
            json!({ "ids": [o], "dx_mm": 5.0, "coalesce_key": "drag" }),
        );
    }
    let shift = kurbo::Affine::translate((120.0, 0.0));
    assert!(
        same_points(&placed(&s, b), &moved(&was, shift), 1e-9),
        "{:?}",
        placed(&s, b)
    );
    assert_eq!(hosts(&s, b), vec![o]);
    let live = layer(&cut(&s)).hosts_of(ObjectId(b));
    assert_eq!(live, vec![ObjectId(o)], "the O's counter is held");
    assert!(!live.contains(&ObjectId(x)));
}

#[test]
fn a_knife_change_finds_the_hosts_again() {
    let d = dirs();
    let plotters = d.config.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("blade.toml"),
        "id = \"blade\"\nname = \"blade\"\ninherits = \"file-output-gpgl-cameo2\"\nblade_offset_mm = 0.5\n",
    )
    .unwrap();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    // A cache that went stale, the way a change that is no command
    // (a preset edit in Settings) leaves it.
    s.doc_mut()
        .document
        .get_mut(ObjectId(b))
        .and_then(|o| o.bridge.as_mut())
        .unwrap()
        .hosts
        .clear();
    run(&mut s, "job.set_plotter", json!({ "id": "blade" }));
    assert_eq!(hosts(&s, b), vec![o]);
}

#[test]
fn auto_arrange_folds_a_bridge_that_started_to_hold() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "pieces");
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [o], "keep": "stencil" }),
    );
    let g = run(&mut s, "group.auto_arrange", json!({ "ids": [o] }))["group_id"]
        .as_u64()
        .unwrap();
    let units = children_of(&s, g);
    assert_eq!(units.len(), 1, "one unit");
    assert_eq!(split(&s, units[0]), (vec![b], vec![o]));
}

#[test]
fn align_moves_a_selected_bridge() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 2.0);
    let sq = place(&mut s, SQUARE, 10.0, 100.0, "pieces");
    assert_eq!(hosts(&s, b), vec![o]);
    let before = placed(&s, b);
    run(
        &mut s,
        "arrange.align",
        json!({ "ids": [b, sq], "mode": "left" }),
    );
    let now = placed(&s, b);
    let dx = now[0][0] - before[0][0];
    assert!(dx < -30.0, "{now:?}");
    let left = moved(&before, kurbo::Affine::translate((dx, 0.0)));
    assert!(same_points(&now, &left, 1e-9), "{now:?}");
    assert!(hosts(&s, b).is_empty(), "off the O it holds nothing");
}

#[test]
fn arrange_once_packs_a_group_by_its_shape_not_its_bridge() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    // From the counter out past the O's left edge by 1 mm.
    let b = add_bridge(&mut s, &[[56.0, 60.0], [49.0, 60.0]], 2.0);
    assert_eq!(hosts(&s, b), vec![o]);
    let g = run(&mut s, "object.group", json!({ "ids": [o, b] }))["group_id"]
        .as_u64()
        .unwrap();
    let r = run(&mut s, "arrange.auto", json!({ "ids": [g] }));
    assert_eq!(r["placed"], json!([g]), "{r}");
    assert_eq!(r["did_not_fit"], json!([]), "{r}");
}

#[test]
fn a_selection_send_keeps_a_bridge_its_host_grew_under() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    // It ends in the O's stroke: it holds nothing yet.
    let b = add_bridge(&mut s, &[[38.0, 60.0], [52.0, 60.0]], 2.0);
    assert!(hosts(&s, b).is_empty());
    // Twice the size, the counter reaches under the bridge.
    run(&mut s, "object.scale", json!({ "ids": [o], "factor": 2.0 }));
    assert_eq!(
        hosts(&s, b),
        vec![o],
        "its hosts are what it holds now, as in the cut"
    );
    assert_eq!(layer(&cut(&s)).hosts_of(ObjectId(b)), vec![ObjectId(o)]);
    let all = run(&mut s, "job.send", json!({}))["toolpaths"]
        .as_u64()
        .unwrap();
    let only = run(&mut s, "job.send", json!({ "ids": [o] }))["toolpaths"]
        .as_u64()
        .unwrap();
    assert_eq!(
        only, all,
        "sent alone, the O is bridged as in the whole job"
    );
}

// ---------------------------------------------------------------- auto groups

/// The centre of the O `o` on the mat.
fn o_centre(s: &Session, o: u64) -> Point {
    placement(s, o) * Point::new(10.0, 10.0)
}

/// A bridge from the counter of the O `o` out to the sheet on its left
/// (`side` -1) or right (`side` 1), at `dy` below its centre.
fn across(s: &mut Session, o: u64, side: f64, dy: f64) -> Value {
    let c = o_centre(s, o);
    run(
        s,
        "object.add_bridge",
        json!({ "points_mm": [[c.x + side * 4.0, c.y + dy], [c.x + side * 14.0, c.y + dy]] }),
    )
}

fn bridge_across(s: &mut Session, o: u64, side: f64) -> u64 {
    across(s, o, side, 0.0)["id"].as_u64().unwrap()
}

/// The direct members of group `g`, in group order.
fn children_of(s: &Session, g: u64) -> Vec<u64> {
    s.doc()
        .document
        .tree()
        .children(Some(ObjectId(g)))
        .into_iter()
        .map(|c| c.0)
        .collect()
}

fn leaves(s: &Session, id: u64) -> Vec<u64> {
    s.doc()
        .document
        .tree()
        .leaves_of(ObjectId(id))
        .into_iter()
        .map(|c| c.0)
        .collect()
}

fn parent_of(s: &Session, id: u64) -> Option<u64> {
    s.doc().document.tree().parent(ObjectId(id)).map(|p| p.0)
}

fn is_a_bridge(s: &Session, id: u64) -> bool {
    s.doc()
        .document
        .get(ObjectId(id))
        .is_some_and(|o| o.bridge.is_some())
}

/// The bridges and the other objects of `id` (an object or a group).
fn split(s: &Session, id: u64) -> (Vec<u64>, Vec<u64>) {
    leaves(s, id).into_iter().partition(|l| is_a_bridge(s, *l))
}

fn link_of(s: &Session, id: u64) -> Option<u64> {
    s.doc()
        .document
        .get(ObjectId(id))
        .and_then(|o| o.link_group)
        .map(|g| g.0)
}

fn copy_source(s: &Session, g: u64) -> u64 {
    s.doc()
        .document
        .group_node(ObjectId(g))
        .and_then(|n| n.auto_arrange.as_ref())
        .and_then(|a| a.copies)
        .unwrap()
        .source
        .0
}

/// An Auto-copy group of 3 copies of `id` side by side, never turned.
fn three_copies(s: &mut Session, id: u64) -> u64 {
    run(
        s,
        "group.auto_copy",
        json!({
            "id": id,
            "frame": { "x": 20.0, "y": 100.0, "w": 120.0, "h": 40.0 },
            "count": 3,
            "allow_turning": false,
        }),
    )["group_id"]
        .as_u64()
        .unwrap()
}

/// The copies of Auto-copy group `g`: its members but the source.
fn copy_units(s: &Session, g: u64) -> Vec<u64> {
    let src = copy_source(s, g);
    children_of(s, g)
        .into_iter()
        .filter(|u| *u != src)
        .collect()
}

#[test]
fn a_bridge_on_a_lone_member_wraps_it_in_a_group() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let sq = place(&mut s, SQUARE, 100.0, 50.0, "pieces");
    let g = run(&mut s, "group.auto_arrange", json!({ "ids": [o, sq] }))["group_id"]
        .as_u64()
        .unwrap();
    assert_eq!(children_of(&s, g), vec![o, sq]);
    let steps = undo_len(&s);
    let r = across(&mut s, o, -1.0, 0.0);
    let b = r["id"].as_u64().unwrap();
    let w = r["wrapped"].as_u64().expect("wrapped");
    assert_eq!(hosts(&s, b), vec![o]);
    assert_eq!(children_of(&s, g), vec![w, sq], "at O's place");
    assert_eq!(parent_of(&s, o), Some(w));
    assert_eq!(parent_of(&s, b), Some(w));
    let node = s.doc().document.group_node(ObjectId(w)).unwrap().clone();
    assert!(node.auto_arrange.is_none(), "a plain group");
    assert_eq!(undo_len(&s), steps + 1, "one undo step");
    // A second bridge goes into the same group.
    let r = across(&mut s, o, 1.0, 0.0);
    assert_eq!(r["wrapped"], Value::Null, "{r}");
    assert_eq!(parent_of(&s, r["id"].as_u64().unwrap()), Some(w));
    assert_eq!(children_of(&s, g), vec![w, sq]);
}

/// An O and a square in an Auto-arrange group, the O bridged: (O, its
/// bridge, the group).
fn bridged_member(s: &mut Session) -> (u64, u64, u64) {
    let o = o_ring(s, "stencil");
    let sq = place(s, SQUARE, 100.0, 50.0, "pieces");
    let g = run(s, "group.auto_arrange", json!({ "ids": [o, sq] }))["group_id"]
        .as_u64()
        .unwrap();
    let b = bridge_across(s, o, -1.0);
    (o, b, g)
}

/// Moves the frame of Auto-arrange group `g` 80 mm down: the pass moves
/// every unit.
fn frame_down(s: &mut Session, g: u64) {
    let f = s
        .doc()
        .document
        .group_node(ObjectId(g))
        .and_then(|n| n.auto_arrange.as_ref())
        .unwrap()
        .frame;
    run(
        s,
        "group.set_auto_arrange",
        json!({
            "group_id": g,
            "frame": { "x": f.x0, "y": f.y0 + 80.0, "w": f.width() + 10.0, "h": f.height() },
        }),
    );
}

#[test]
fn a_bridged_member_moves_with_its_bridges_in_an_auto_group() {
    let d = dirs();
    let mut s = session(&d);
    let (o, b, g) = bridged_member(&mut s);
    let (c0, p0) = (o_centre(&s, o), placed(&s, b));
    frame_down(&mut s, g);
    let c1 = o_centre(&s, o);
    assert!(c1.distance(c0) > 1.0, "the pass moved the O");
    let shift = kurbo::Affine::translate(c1 - c0);
    assert!(same_points(&placed(&s, b), &moved(&p0, shift), 1e-9));
    assert_eq!(hosts(&s, b), vec![o]);
}

#[test]
fn undo_and_redo_after_an_auto_arrange_pass_moved_the_unit() {
    let d = dirs();
    let mut s = session(&d);
    let (o, b, g) = bridged_member(&mut s);
    let p0 = placed(&s, b);
    frame_down(&mut s, g);
    let p1 = placed(&s, b);
    assert!(!same_points(&p0, &p1, 1.0), "the pass carried the bridge");
    run(&mut s, "edit.undo", json!({}));
    assert!(same_points(&placed(&s, b), &p0, 0.0));
    run(&mut s, "edit.redo", json!({}));
    assert!(same_points(&placed(&s, b), &p1, 0.0));
    assert_eq!(hosts(&s, b), vec![o]);
}

#[test]
fn bridging_an_auto_copy_source_gives_the_copies_linked_bridges() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let g = three_copies(&mut s, o);
    assert_eq!(copy_source(&s, g), o);
    let r = across(&mut s, o, -1.0, 0.0);
    let b = r["id"].as_u64().unwrap();
    let w = r["wrapped"].as_u64().expect("wrapped");
    assert_eq!(copy_source(&s, g), w, "the source is a group now");
    assert_eq!(split(&s, w), (vec![b], vec![o]));
    let copies = copy_units(&s, g);
    assert_eq!(copies.len(), 2);
    let set = link_of(&s, b);
    assert!(set.is_some());
    for c in copies {
        let (bridges, shapes) = split(&s, c);
        assert_eq!((bridges.len(), shapes.len()), (1, 1), "copy {c}");
        assert_eq!(link_of(&s, bridges[0]), set, "a linked copy");
        assert_eq!(hosts(&s, bridges[0]), shapes, "it holds its own O");
        assert_eq!(spans_used(&s, bridges[0]), 1);
    }
}

#[test]
fn a_bridge_on_an_auto_copy_copy_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let g = three_copies(&mut s, o);
    let copy = copy_units(&s, g)[0];
    let (steps, count) = (undo_len(&s), s.doc().document.objects.len());
    let c = o_centre(&s, copy);
    let e = fails(
        &mut s,
        "object.add_bridge",
        json!({ "points_mm": [[c.x - 4.0, c.y], [c.x - 14.0, c.y]] }),
    );
    assert_eq!(refused(e), flatcraft_engine::commands::bridge::ON_A_COPY);
    assert_eq!(undo_len(&s), steps);
    assert_eq!(s.doc().document.objects.len(), count);
}

#[test]
fn a_second_bridge_on_a_wrapped_source() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let g = three_copies(&mut s, o);
    let b1 = bridge_across(&mut s, o, -1.0);
    let b2 = bridge_across(&mut s, o, 1.0);
    let w = copy_source(&s, g);
    assert_eq!(split(&s, w), (vec![b1, b2], vec![o]));
    let mut sets = vec![link_of(&s, b1).unwrap(), link_of(&s, b2).unwrap()];
    sets.sort_unstable();
    for c in copy_units(&s, g) {
        let (bridges, shapes) = split(&s, c);
        assert_eq!(shapes.len(), 1);
        let mut have: Vec<u64> = bridges.iter().map(|b| link_of(&s, *b).unwrap()).collect();
        have.sort_unstable();
        assert_eq!(have, sets, "copy {c} holds both, linked");
        for b in bridges {
            assert_eq!(hosts(&s, b), shapes);
        }
    }
}

#[test]
fn deleting_a_bridge_of_an_auto_copy_source() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let g = three_copies(&mut s, o);
    let b1 = bridge_across(&mut s, o, -1.0);
    let b2 = bridge_across(&mut s, o, 1.0);
    run(&mut s, "object.delete", json!({ "ids": [b1] }));
    for c in copy_units(&s, g) {
        assert_eq!(split(&s, c).0.len(), 1, "copy {c}");
    }
    run(&mut s, "object.delete", json!({ "ids": [b2] }));
    assert_eq!(copy_source(&s, g), o, "the lone O again");
    let copies = copy_units(&s, g);
    assert_eq!(copies.len(), 2);
    for c in copies {
        assert_eq!(split(&s, c), (vec![], vec![c]), "a lone copy");
        assert_eq!(link_of(&s, c), link_of(&s, o));
    }
}

#[test]
fn a_point_drag_on_a_source_bridge_reaches_the_copies() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let g = three_copies(&mut s, o);
    let b = bridge_across(&mut s, o, -1.0);
    let c = o_centre(&s, o);
    run(
        &mut s,
        "object.set_bridge",
        json!({ "ids": [b], "points_mm": [[c.x - 3.0, c.y + 1.0], [c.x - 15.0, c.y + 2.0]] }),
    );
    let want = bridge_of(&s, b).points_mm;
    let relative = |s: &Session, b: u64, o: u64| placement(s, b) * placement(s, o).inverse();
    let at = relative(&s, b, o);
    for copy in copy_units(&s, g) {
        let (bridges, shapes) = split(&s, copy);
        assert_eq!(bridge_of(&s, bridges[0]).points_mm, want, "copy {copy}");
        let d = relative(&s, bridges[0], shapes[0]);
        assert!(
            (d.translation() - at.translation()).hypot() < 1e-9,
            "in the same place on its O"
        );
    }
    // A move of the source's bridge by hand reaches the copies too.
    run(&mut s, "object.move", json!({ "ids": [b], "dy_mm": 0.5 }));
    let at = relative(&s, b, o);
    for copy in copy_units(&s, g) {
        let (bridges, shapes) = split(&s, copy);
        let d = relative(&s, bridges[0], shapes[0]);
        assert!(
            (d.translation() - at.translation()).hypot() < 1e-9,
            "copy {copy} follows the move"
        );
    }
}

#[test]
fn auto_arrange_over_a_bridged_object_folds_its_bridges() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let b1 = bridge_across(&mut s, o, -1.0);
    let b2 = bridge_across(&mut s, o, 1.0);
    let g = run(&mut s, "group.auto_arrange", json!({ "ids": [o, b1, b2] }))["group_id"]
        .as_u64()
        .unwrap();
    let units = children_of(&s, g);
    assert_eq!(units.len(), 1, "one unit");
    let w = units[0];
    assert!(
        s.doc().document.group_node(ObjectId(w)).is_some(),
        "a group"
    );
    assert_eq!(split(&s, w), (vec![b1, b2], vec![o]));
    // A bridge alone, its host outside.
    let o2 = place(&mut s, O_RING, 150.0, 50.0, "stencil");
    let b3 = bridge_across(&mut s, o2, -1.0);
    let steps = undo_len(&s);
    let e = fails(&mut s, "group.auto_arrange", json!({ "ids": [b3] }));
    assert_eq!(refused(e), flatcraft_engine::bridge::units::ALONE);
    assert_eq!(undo_len(&s), steps);
}

#[test]
fn auto_copy_of_an_object_with_bridges_copies_them() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let b = bridge_across(&mut s, o, -1.0);
    assert_eq!(parent_of(&s, b), None, "a top-level bridge");
    let g = three_copies(&mut s, o);
    let src = copy_source(&s, g);
    assert_eq!(split(&s, src), (vec![b], vec![o]));
    let set = link_of(&s, b);
    let copies = copy_units(&s, g);
    assert_eq!(copies.len(), 2);
    for c in copies {
        let (bridges, shapes) = split(&s, c);
        assert_eq!(bridges.len(), 1, "copy {c}");
        assert_eq!(link_of(&s, bridges[0]), set);
        assert_eq!(hosts(&s, bridges[0]), shapes);
    }
}

#[test]
fn moving_a_bridged_object_into_an_auto_group_folds_it() {
    let d = dirs();
    let mut s = session(&d);
    let sq = place(&mut s, SQUARE, 150.0, 50.0, "pieces");
    let g = run(&mut s, "group.auto_arrange", json!({ "ids": [sq] }))["group_id"]
        .as_u64()
        .unwrap();
    let o = o_ring(&mut s, "stencil");
    let b = bridge_across(&mut s, o, -1.0);
    run(
        &mut s,
        "object.move_to_group",
        json!({ "ids": [o], "group_id": g }),
    );
    let units = children_of(&s, g);
    assert_eq!(units.len(), 2, "{units:?}");
    let w = parent_of(&s, o).unwrap();
    assert_ne!(w, g);
    assert!(units.contains(&w));
    assert_eq!(split(&s, w), (vec![b], vec![o]));
}

#[test]
fn a_long_bridge_does_not_widen_its_unit() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    // From the counter out 10 mm past the O's left edge.
    let b = add_bridge(&mut s, &[[56.0, 60.0], [40.0, 60.0]], 2.0);
    assert_eq!(hosts(&s, b), vec![o]);
    let r = run(&mut s, "group.auto_arrange", json!({ "ids": [o, b] }));
    let place = &r["places"][0]["bounds_mm"];
    let unit = Rect::new(
        place["x0"].as_f64().unwrap(),
        place["y0"].as_f64().unwrap(),
        place["x1"].as_f64().unwrap(),
        place["y1"].as_f64().unwrap(),
    );
    let knife = flatcraft_engine::commands::knife_of(&s);
    let shape = flatcraft_engine::commands::arrange_bounds(
        s.doc().document.get(ObjectId(o)).unwrap(),
        knife,
    )
    .unwrap();
    assert!(
        (unit.width() - shape.width()).abs() < 1e-9,
        "{unit:?} {shape:?}"
    );
    assert!(
        (unit.height() - shape.height()).abs() < 1e-9,
        "{unit:?} {shape:?}"
    );
}

#[test]
fn an_auto_copy_group_with_bridges_survives_save_and_open() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let g = three_copies(&mut s, o);
    let b = bridge_across(&mut s, o, -1.0);
    let path = d.out.path().join("c.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let mut s2 = session(&d);
    let r = run(&mut s2, "project.open", json!({ "path": path }));
    assert_eq!(r["warnings"], json!([]), "{r}");
    let bridges: Vec<u64> = s2
        .doc()
        .document
        .objects
        .iter()
        .filter(|o| o.bridge.is_some())
        .map(|o| o.id.0)
        .collect();
    assert_eq!(bridges.len(), 3);
    let sets: std::collections::BTreeSet<Option<u64>> =
        bridges.iter().map(|id| link_of(&s2, *id)).collect();
    assert_eq!(sets.len(), 1, "one link group");
    let doc = &s2.doc().document;
    let source = doc.get(ObjectId(b)).unwrap();
    for id in &bridges {
        assert!(source.shares_with(doc.get(ObjectId(*id)).unwrap()));
    }
    // The group takes the next change as before: no guard refusal.
    run(
        &mut s2,
        "object.rename",
        json!({ "id": g, "name": "Badges" }),
    );
    let c = o_centre(&s2, o);
    run(
        &mut s2,
        "object.set_bridge",
        json!({ "ids": [b], "points_mm": [[c.x - 3.0, c.y], [c.x - 15.0, c.y]] }),
    );
    assert_eq!(copy_units(&s2, g).len(), 2);
}

#[test]
fn bridges_are_not_obstacles_for_arrange_around_others() {
    let d = dirs();
    let mut s = session(&d);
    let sq = place(&mut s, SQUARE, 20.0, 20.0, "pieces");
    let g = run(
        &mut s,
        "group.auto_arrange",
        json!({ "ids": [sq], "frame": { "x": 20.0, "y": 20.0, "w": 25.0, "h": 25.0 } }),
    )["group_id"]
        .as_u64()
        .unwrap();
    let o = o_ring(&mut s, "stencil");
    // A long bridge from the O's counter to just beside the frame.
    add_bridge(&mut s, &[[56.0, 60.0], [47.0, 60.0], [47.0, 30.0]], 2.0);
    let knife = flatcraft_engine::commands::knife_of(&s);
    let doc = &s.doc().document;
    let obstacles = flatcraft_engine::auto_group::pass::obstacles(doc, ObjectId(g), knife);
    let shape =
        flatcraft_engine::commands::arrange_bounds(doc.get(ObjectId(o)).unwrap(), knife).unwrap();
    assert_eq!(obstacles, vec![shape], "the O, and no bridge");
}

#[test]
fn a_plain_group_of_an_object_and_its_bridge_becomes_an_auto_group() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let b = bridge_across(&mut s, o, -1.0);
    let g = run(&mut s, "object.group", json!({ "ids": [o, b] }))["group_id"]
        .as_u64()
        .unwrap();
    run(&mut s, "group.auto_arrange", json!({ "group_id": g }));
    let units = children_of(&s, g);
    assert_eq!(units.len(), 1, "one unit");
    assert!(s.doc().document.group_node(ObjectId(units[0])).is_some());
    assert_eq!(split(&s, units[0]), (vec![b], vec![o]));
}

#[test]
fn a_member_the_group_turned_stays_turned_when_it_is_wrapped() {
    let d = dirs();
    let mut s = session(&d);
    let book = book(&mut s);
    let at = placement(&s, book);
    // Narrower than BOOK is wide: Pack tight turns it.
    let g = run(
        &mut s,
        "group.auto_arrange",
        json!({ "ids": [book], "frame": { "x": 20.0, "y": 20.0, "w": 30.0, "h": 80.0 } }),
    )["group_id"]
        .as_u64()
        .unwrap();
    let turned = |s: &Session| {
        s.doc()
            .document
            .group_node(ObjectId(g))
            .and_then(|n| n.auto_arrange.as_ref())
            .unwrap()
            .turned
            .iter()
            .map(|t| t.0)
            .collect::<Vec<u64>>()
    };
    assert_eq!(turned(&s), vec![book], "turned");
    let now = placement(&s, book);
    // The first counter line of BOOK, where BOOK lies now.
    let line = moved(&[[27.0, 25.75], [19.0, 25.75]], now * at.inverse());
    let r = run(&mut s, "object.add_bridge", json!({ "points_mm": line }));
    let b = r["id"].as_u64().unwrap();
    let w = r["wrapped"].as_u64().expect("wrapped");
    assert_eq!(hosts(&s, b), vec![book]);
    assert_eq!(turned(&s), vec![w], "the wrap is turned");
    let after = placement(&s, book);
    assert!(
        (after.as_coeffs().iter().zip(now.as_coeffs())).all(|(x, y)| (x - y).abs() < 1e-9),
        "the book stays where it is"
    );
    assert!(same_points(&placed(&s, b), &line, 1e-9));
}

#[test]
fn auto_copy_of_a_selected_object_and_its_bridge() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let b = bridge_across(&mut s, o, -1.0);
    run(&mut s, "object.select", json!({ "ids": [o, b] }));
    let g = run(
        &mut s,
        "group.auto_copy",
        json!({
            "frame": { "x": 20.0, "y": 100.0, "w": 120.0, "h": 40.0 },
            "count": 3,
            "allow_turning": false,
        }),
    )["group_id"]
        .as_u64()
        .unwrap();
    let src = copy_source(&s, g);
    assert_eq!(split(&s, src), (vec![b], vec![o]), "the wrap is the source");
    assert_eq!(copy_units(&s, g).len(), 2);
}

#[test]
fn set_bridge_on_a_source_names_only_bridges_that_stay() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    three_copies(&mut s, o);
    let b = bridge_across(&mut s, o, -1.0);
    let r = run(
        &mut s,
        "object.set_bridge",
        json!({ "ids": [b], "width_mm": 3.0 }),
    );
    let named: Vec<u64> = r["hosts"]
        .as_object()
        .unwrap()
        .keys()
        .map(|k| k.parse().unwrap())
        .collect();
    assert_eq!(named, vec![b], "{r}");
    for id in named {
        assert!(s.doc().document.get(ObjectId(id)).is_some());
    }
}

/// What undo must give back: every object's id, placement and bridge
/// points and width, and the group tree.
fn snapshot(s: &Session) -> Value {
    let doc = &s.doc().document;
    let objects: Vec<Value> = doc
        .objects
        .iter()
        .map(|o| {
            json!({
                "id": o.id.0,
                "parent": o.parent.map(|p| p.0),
                "transform": serde_json::to_value(o.transform).unwrap(),
                "link": o.link_group.map(|g| g.0),
                "bridge": o.bridge.as_ref().map(|b| json!([b.points_mm, b.width_mm, b.hosts])),
            })
        })
        .collect();
    let groups: Vec<Value> = doc
        .groups
        .iter()
        .map(|g| serde_json::to_value(g).unwrap())
        .collect();
    json!({ "objects": objects, "groups": groups })
}

#[test]
fn undo_and_redo_after_a_source_bridge_edit_remade_the_copies() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let g = three_copies(&mut s, o);
    let b = bridge_across(&mut s, o, -1.0);
    let (was, steps, copies) = (snapshot(&s), undo_len(&s), copy_units(&s, g));
    let c = o_centre(&s, o);
    run(
        &mut s,
        "object.set_bridge",
        json!({ "ids": [b], "points_mm": [[c.x - 3.0, c.y + 1.0], [c.x - 15.0, c.y + 1.0]] }),
    );
    assert_eq!(undo_len(&s), steps + 1, "one undo step");
    assert_ne!(copy_units(&s, g), copies, "the copies were made again");
    let now = snapshot(&s);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(snapshot(&s), was);
    assert_eq!(copy_units(&s, g), copies, "the old copies are back");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(snapshot(&s), now);
}

#[test]
fn a_bridge_of_a_copy_is_changed_on_the_source() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let g = three_copies(&mut s, o);
    bridge_across(&mut s, o, -1.0);
    let copy = copy_units(&s, g)[0];
    let cb = split(&s, copy).0[0];
    let e = fails(&mut s, "object.move", json!({ "ids": [cb], "dx_mm": 1.0 }));
    assert_eq!(refused(e), flatcraft_engine::commands::bridge::ON_A_COPY);
}

#[test]
fn a_bridge_alone_never_goes_into_an_auto_group() {
    let d = dirs();
    let mut s = session(&d);
    let sq = place(&mut s, SQUARE, 150.0, 50.0, "pieces");
    let g = run(&mut s, "group.auto_arrange", json!({ "ids": [sq] }))["group_id"]
        .as_u64()
        .unwrap();
    let o = o_ring(&mut s, "stencil");
    let b = bridge_across(&mut s, o, -1.0);
    let alone = flatcraft_engine::bridge::units::ALONE;
    let e = fails(
        &mut s,
        "object.move_to_group",
        json!({ "ids": [b], "group_id": g }),
    );
    assert_eq!(refused(e), alone);
    let e = fails(
        &mut s,
        "group.auto_copy",
        json!({ "id": b, "frame": { "x": 20.0, "y": 100.0, "w": 120.0, "h": 40.0 } }),
    );
    assert_eq!(refused(e), alone);
}

// ---------------------------------------------------------------- islands

/// Three nested rings, 60 mm wide: stroke 5 mm, 5 mm apart.
const TARGET: &str = include_str!("../fixtures/target.svg");

/// A ring 20 mm wide with a 4 mm dot in its middle.
const RING_DOT: &str = include_str!("../fixtures/ring_dot.svg");

/// Twelve rings 10 mm wide in a grid of 4 by 3, 15 mm apart.
const STICKERS: &str = include_str!("../fixtures/stickers.svg");

fn paper(s: &mut Session) {
    run(s, "job.set_material", json!({ "id": "copy-paper" }));
}

/// The `floating_islands` issues of a whole check.
fn falling(s: &mut Session) -> Vec<Value> {
    run(s, "document.check", json!({}))["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["code"] == "floating_islands")
        .cloned()
        .collect()
}

/// The issues of a whole check with `code` that name `id`.
fn issues_of(s: &mut Session, code: &str, id: u64) -> Vec<Value> {
    run(s, "document.check", json!({}))["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["code"] == code && i["object_ids"] == json!([id]))
        .cloned()
        .collect()
}

#[test]
fn book_on_paper_has_four_parts_that_fall_out() {
    let d = dirs();
    let mut s = session(&d);
    paper(&mut s);
    let b = book(&mut s);
    let found = falling(&mut s);
    assert_eq!(found.len(), 1, "{found:?}");
    let i = &found[0];
    assert_eq!(i["severity"], "warning");
    assert_eq!(i["object_ids"], json!([b]));
    assert_eq!(i["paths"], 4);
    assert_eq!(i["message"], "'BOOK': 4 parts fall out when you cut it.");
    assert_eq!(i["hint"], flatcraft_engine::report::FLOATING_ISLANDS_HINT);
    assert_eq!(i["fixes"][0]["label"], "Add bridges");
}

#[test]
fn bridged_counters_no_longer_fall_out() {
    let d = dirs();
    let mut s = session(&d);
    paper(&mut s);
    book_with_bridges(&mut s);
    assert!(falling(&mut s).is_empty());
}

#[test]
fn a_dot_in_a_pieces_ring_is_an_inner_piece() {
    let d = dirs();
    let mut s = session(&d);
    paper(&mut s);
    let r = place(&mut s, RING_DOT, 50.0, 50.0, "pieces");
    let found = falling(&mut s);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["object_ids"], json!([r]));
    assert_eq!(found[0]["paths"], 1);
    assert_eq!(
        found[0]["message"],
        "'shape': 1 part falls out when you cut it."
    );
    // A ring alone as pieces: its middle is waste, nothing falls out.
    let d = dirs();
    let mut s = session(&d);
    paper(&mut s);
    o_ring(&mut s, "pieces");
    assert!(falling(&mut s).is_empty());
}

#[test]
fn separate_pieces_are_never_islands_in_the_check() {
    // One object of 12 ring stickers.
    let d = dirs();
    let mut s = session(&d);
    paper(&mut s);
    place(&mut s, STICKERS, 30.0, 30.0, "pieces");
    assert!(falling(&mut s).is_empty());
    // 12 objects, one ring each.
    let d = dirs();
    let mut s = session(&d);
    paper(&mut s);
    for k in 0..12 {
        let (col, row) = ((k % 4) as f64, (k / 4) as f64);
        place(
            &mut s,
            O_RING,
            20.0 + 25.0 * col,
            20.0 + 25.0 * row,
            "pieces",
        );
    }
    assert!(falling(&mut s).is_empty());
}

#[test]
fn vinyl_has_no_floating_islands() {
    let d = dirs();
    let mut s = session(&d);
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    book(&mut s);
    place(&mut s, RING_DOT, 100.0, 20.0, "pieces");
    assert!(falling(&mut s).is_empty());
}

/// Checks that `islands::count` and `islands::find` agree on object `id`,
/// and gives the number.
fn count_and_find(s: &Session, id: u64) -> usize {
    use flatcraft_engine::bridge::islands;
    let doc = &s.doc().document;
    let input = flatcraft_engine::job::JobInput::from_parts(
        doc,
        s.profiles.plotter(&doc.job.plotter_id).unwrap(),
        &s.resolve_step(doc, doc.job.primary()).unwrap(),
    );
    let c = input.cut_geometry();
    let keep = input
        .objects
        .iter()
        .find(|o| o.id == ObjectId(id))
        .unwrap()
        .keep;
    let n = islands::count(
        c.pieces(ObjectId(id)),
        keep,
        input.plotter.flatten_tolerance_mm,
    );
    let found = islands::find(&input, &c, &[ObjectId(id)], false);
    assert_eq!(found.len(), n, "count and find of {id}");
    for i in &found {
        assert_eq!(i.object, ObjectId(id));
        assert!(!i.area.is_empty());
        assert!(i.box_.area() > 0.0);
    }
    n
}

#[test]
fn count_and_find_agree() {
    let d = dirs();
    let mut s = session(&d);
    let b = book(&mut s);
    assert_eq!(count_and_find(&s, b), 4);

    let d = dirs();
    let mut s = session(&d);
    let (b, _) = book_with_bridges(&mut s);
    assert_eq!(count_and_find(&s, b), 0);

    let d = dirs();
    let mut s = session(&d);
    let t = place(&mut s, TARGET, 20.0, 20.0, "stencil");
    assert_eq!(count_and_find(&s, t), 3, "the three middles");
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [t], "keep": "pieces" }),
    );
    assert_eq!(count_and_find(&s, t), 2, "the two inner rings");

    let d = dirs();
    let mut s = session(&d);
    let r = place(&mut s, RING_DOT, 50.0, 50.0, "pieces");
    assert_eq!(count_and_find(&s, r), 1, "the dot");
    let o = o_ring(&mut s, "pieces");
    run(
        &mut s,
        "object.move",
        json!({ "ids": [o], "x_mm": 100, "y_mm": 50 }),
    );
    assert_eq!(count_and_find(&s, o), 0, "a ring alone");
}

#[test]
fn a_thin_bridge_and_an_unused_bridge_are_info() {
    let d = dirs();
    let mut s = session(&d);
    o_ring(&mut s, "stencil");
    let thin = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 0.5);
    assert_eq!(spans_used(&s, thin), 1);
    let name = state_of(&mut s, thin)["name"].as_str().unwrap().to_string();
    let found = issues_of(&mut s, "bridge_thin", thin);
    assert_eq!(found.len(), 1);
    let i = &found[0];
    assert_eq!(i["severity"], "info");
    assert_eq!(i["message"], format!("'{name}' is 0.5 mm wide."));
    assert_eq!(
        i["hint"],
        "That is below the smallest detail your blade cuts cleanly (1.5 mm), so it may tear."
    );
    let fix = &i["fixes"][0];
    assert_eq!(fix["label"], "Make it wider");
    assert_eq!(fix["command"], "object.set_bridge");
    assert_eq!(fix["args"], json!({ "ids": [thin], "width_mm": 1.5 }));
    assert!(
        issues_of(&mut s, "bridge_unused", thin).is_empty(),
        "it holds"
    );

    // A bridge on open sheet.
    let unused = add_bridge(&mut s, &[[150.0, 150.0], [160.0, 150.0]], 2.0);
    let name = state_of(&mut s, unused)["name"]
        .as_str()
        .unwrap()
        .to_string();
    let found = issues_of(&mut s, "bridge_unused", unused);
    assert_eq!(found.len(), 1);
    let i = &found[0];
    assert_eq!(i["severity"], "info");
    assert_eq!(
        i["message"],
        format!("'{name}' crosses no waste, so it does nothing.")
    );
    let fix = &i["fixes"][0];
    assert_eq!(fix["label"], "Delete the bridge");
    assert_eq!(fix["command"], "object.delete");
    assert_eq!(fix["args"], json!({ "ids": [unused] }));
    assert!(
        issues_of(&mut s, "bridge_thin", unused).is_empty(),
        "2 mm wide"
    );

    // The fixes end the issues.
    for (code, id) in [("bridge_thin", thin), ("bridge_unused", unused)] {
        let fix = issues_of(&mut s, code, id)[0]["fixes"][0].clone();
        run(
            &mut s,
            fix["command"].as_str().unwrap(),
            fix["args"].clone(),
        );
    }
    let check = run(&mut s, "document.check", json!({}));
    let codes: Vec<&str> = check["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["code"].as_str().unwrap())
        .collect();
    assert!(
        !codes.contains(&"bridge_thin") && !codes.contains(&"bridge_unused"),
        "{check}"
    );
    // Linked copies share the width: one line names both.
    let d = dirs();
    let mut s = session(&d);
    o_ring(&mut s, "stencil");
    place(&mut s, O_RING, 100.0, 50.0, "stencil");
    let b = add_bridge(&mut s, &[[46.0, 60.0], [56.0, 60.0]], 0.5);
    let r = run(
        &mut s,
        "object.copies",
        json!({ "id": b, "count": 1, "linked": true }),
    );
    let c = r["ids"]
        .as_array()
        .and_then(|a| a.iter().filter_map(Value::as_u64).find(|id| *id != b))
        .unwrap_or_else(|| panic!("a copy: {r}"));
    let check = run(&mut s, "document.check", json!({}));
    let thin: Vec<&Value> = check["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["code"] == "bridge_thin")
        .collect();
    assert_eq!(thin.len(), 1, "{check}");
    assert_eq!(thin[0]["object_ids"], json!([b, c]));
    assert_eq!(
        thin[0]["fixes"][0]["args"],
        json!({ "ids": [b], "width_mm": 1.5 })
    );
    // A hidden bridge does nothing, but it is no fault.
    let hidden = add_bridge(&mut s, &[[150.0, 150.0], [160.0, 150.0]], 2.0);
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [hidden], "visible": false }),
    );
    assert!(issues_of(&mut s, "bridge_unused", hidden).is_empty());
}

// ---------------------------------------------------------------- auto bridges

/// Three nested rings like [`TARGET`], with only 1 mm of waste between
/// the middle ring and the dot in the middle.
const TARGET_THIN: &str = include_str!("../fixtures/target_thin.svg");

/// A 130 by 120 mm stencil hole with two 15 mm islands in it: one 5 mm
/// from the hole's left edge, one more than 50 mm from every edge.
const TWO_ISLANDS: &str = include_str!("../fixtures/two_islands.svg");

/// A 130 mm stencil hole with a 10 mm island in its middle, 60 mm from
/// every edge.
const FAR_ISLAND: &str = include_str!("../fixtures/far_island.svg");

/// A letter L, 10 by 20 mm, with a 3 mm stroke.
const LETTER_L: &str = include_str!("../fixtures/letter_l.svg");

/// An O, 20 mm wide, with a 2 mm stroke round a 16 mm counter.
const THIN_O: &str = include_str!("../fixtures/thin_o.svg");

fn auto_bridges(s: &mut Session, params: Value) -> Value {
    run(s, "object.auto_bridges", params)
}

/// The bridges of an `object.auto_bridges` reply.
fn listed(r: &Value) -> Vec<Value> {
    r["bridges"]
        .as_array()
        .unwrap_or_else(|| panic!("no bridges: {r}"))
        .clone()
}

/// The two points of a listed bridge.
fn ends(b: &Value) -> [[f64; 2]; 2] {
    let p = |k: usize| {
        [
            b["points_mm"][k][0].as_f64().unwrap(),
            b["points_mm"][k][1].as_f64().unwrap(),
        ]
    };
    [p(0), p(1)]
}

fn ids_of(r: &Value) -> Vec<u64> {
    listed(r)
        .iter()
        .map(|b| b["id"].as_u64().unwrap_or_else(|| panic!("no id: {b}")))
        .collect()
}

fn inside(r: Rect, p: [f64; 2]) -> bool {
    r.contains(Point::new(p[0], p[1]))
}

fn distance(a: [f64; 2], b: Point) -> f64 {
    (a[0] - b.x).hypot(a[1] - b.y)
}

#[test]
fn auto_bridges_holds_every_part_of_book() {
    let d = dirs();
    let mut s = session(&d);
    paper(&mut s);
    let b = book(&mut s);
    let steps = undo_len(&s);
    let r = auto_bridges(&mut s, json!({ "ids": [b] }));
    assert_eq!(listed(&r).len(), 8, "{r}");
    assert_eq!(r["islands"], 4);
    assert_eq!(r["unreached"], json!([]));
    assert_eq!(r["replaced"], json!([]));
    assert_eq!(undo_len(&s), steps + 1, "one undo step");
    for island in 0..4 {
        let n = listed(&r).iter().filter(|x| x["island"] == island).count();
        assert_eq!(n, 2, "island {island}: {r}");
    }
    for id in ids_of(&r) {
        let bridge = bridge_of(&s, id);
        assert!(bridge.auto, "bridge {id} is auto");
        assert_eq!(bridge.width_mm, 2.0);
        assert_eq!(hosts(&s, id), vec![b], "bridge {id}");
        assert_eq!(spans_used(&s, id), 1, "bridge {id}");
    }
    assert!(falling(&mut s).is_empty());
}

#[test]
fn a_ring_in_a_ring_is_held_through_its_neighbour() {
    let d = dirs();
    let mut s = session(&d);
    let t = place(&mut s, TARGET, 20.0, 20.0, "stencil");
    let r = auto_bridges(&mut s, json!({ "ids": [t], "per_island": 1 }));
    assert_eq!(r["islands"], 3);
    assert_eq!(r["unreached"], json!([]));
    assert_eq!(listed(&r).len(), 3, "{r}");
    // The middle: the dot of 5 mm radius round 50,50.
    let centre = Point::new(50.0, 50.0);
    let dot = listed(&r)
        .into_iter()
        .find(|b| ends(b).iter().any(|p| distance(*p, centre) < 5.0))
        .unwrap_or_else(|| panic!("no bridge on the dot: {r}"));
    let other = ends(&dot)
        .into_iter()
        .find(|p| distance(*p, centre) >= 5.0)
        .unwrap();
    let at = distance(other, centre);
    assert!(at > 10.0 && at < 15.0, "on the ring round it: {at}");
}

#[test]
fn a_ring_in_a_ring_with_a_thin_inner_gap_is_still_held_to_the_sheet() {
    for per_island in [1, 2] {
        let d = dirs();
        let mut s = session(&d);
        paper(&mut s);
        let t = place(&mut s, TARGET_THIN, 20.0, 20.0, "stencil");
        let r = auto_bridges(&mut s, json!({ "ids": [t], "per_island": per_island }));
        assert_eq!(r["islands"], 3, "{r}");
        assert_eq!(r["unreached"], json!([]), "{r}");
        assert_eq!(listed(&r).len(), 3 * per_island, "{r}");
        assert!(falling(&mut s).is_empty(), "per island {per_island}");
    }
}

#[test]
fn two_islands_where_only_one_reaches_the_sheet() {
    let d = dirs();
    let mut s = session(&d);
    paper(&mut s);
    let t = place(&mut s, TWO_ISLANDS, 20.0, 20.0, "stencil");
    let r = auto_bridges(&mut s, json!({ "ids": [t], "per_island": 1 }));
    assert_eq!(r["islands"], 2);
    assert_eq!(r["unreached"], json!([]));
    assert_eq!(listed(&r).len(), 2, "{r}");
    let near = Rect::new(25.0, 72.0, 40.0, 87.0);
    let far = Rect::new(80.0, 72.0, 95.0, 87.0);
    let held = listed(&r)
        .into_iter()
        .find(|b| ends(b).iter().any(|p| inside(far, *p)))
        .unwrap_or_else(|| panic!("no bridge on the far island: {r}"));
    assert!(
        ends(&held).iter().any(|p| inside(near, *p)),
        "held through the near one: {held}"
    );
    assert!(falling(&mut s).is_empty());
}

#[test]
fn auto_bridges_holds_every_counter_of_a_stencil_text() {
    let d = dirs();
    let mut s = text_session(&d);
    paper(&mut s);
    let t = run(
        &mut s,
        "object.text",
        json!({ "text": "BOOK", "at": { "x": 20.0, "y": 60.0 }, "size_mm": 20.0 }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [t], "keep": "stencil" }),
    );
    assert_eq!(falling(&mut s).len(), 1);
    let r = auto_bridges(&mut s, json!({ "ids": [t] }));
    assert_eq!(r["islands"], 4, "{r}");
    assert_eq!(r["unreached"], json!([]));
    assert!(falling(&mut s).is_empty());
}

/// The "Add bridges" fix of the one `floating_islands` issue.
fn add_bridges_fix(s: &mut Session) -> Value {
    let found = falling(s);
    assert_eq!(found.len(), 1, "{found:?}");
    let fixes = found[0]["fixes"].as_array().unwrap().clone();
    assert_eq!(fixes.len(), 1, "{fixes:?}");
    fixes[0].clone()
}

#[test]
fn the_add_bridges_fix_names_auto_bridges() {
    let d = dirs();
    let mut s = session(&d);
    paper(&mut s);
    let b = book(&mut s);
    let r = run(
        &mut s,
        "object.copies",
        json!({ "id": b, "count": 1, "linked": true }),
    );
    let c = r["ids"]
        .as_array()
        .and_then(|a| a.iter().filter_map(Value::as_u64).find(|id| *id != b))
        .unwrap_or_else(|| panic!("a copy: {r}"));
    let found = falling(&mut s);
    assert_eq!(found[0]["object_ids"], json!([b, c]));
    let fix = add_bridges_fix(&mut s);
    assert_eq!(fix["label"], "Add bridges");
    assert_eq!(
        fix["description"],
        "Adds 2 bridges across each part that would fall out, 2 mm wide or as wide as your blade needs. Bridges it added before are replaced; bridges you drew stay."
    );
    assert_eq!(fix["command"], "object.auto_bridges");
    assert_eq!(
        fix["args"],
        json!({
            "ids": [b, c],
            "width_mm": 2.0,
            "direction": "shortest",
            "per_island": 2,
            "replace": true,
        })
    );
    let r = run(&mut s, "object.auto_bridges", fix["args"].clone());
    assert_eq!(listed(&r).len(), 16, "{r}");
    assert!(falling(&mut s).is_empty());
}

#[test]
fn the_dry_run_changes_nothing() {
    let d = dirs();
    let mut s = session(&d);
    paper(&mut s);
    let b = book(&mut s);
    let steps = undo_len(&s);
    let before = format!("{:?}", s.doc().document);
    let r = auto_bridges(&mut s, json!({ "ids": [b], "dry_run": true }));
    assert_eq!(listed(&r).len(), 8, "{r}");
    for x in listed(&r) {
        assert_eq!(x["id"], Value::Null, "{x}");
        assert_eq!(x["width_mm"], 2.0);
    }
    assert_eq!(r["islands"], 4);
    assert_eq!(undo_len(&s), steps);
    assert_eq!(format!("{:?}", s.doc().document), before);
}

#[test]
fn replace_keeps_hand_bridges() {
    let d = dirs();
    let mut s = session(&d);
    paper(&mut s);
    let b = book(&mut s);
    let first = ids_of(&auto_bridges(&mut s, json!({ "ids": [b] })));
    assert_eq!(first.len(), 8);
    let hand = first[0];
    run(
        &mut s,
        "object.move",
        json!({ "ids": [hand], "dy_mm": 0.5 }),
    );
    assert!(!bridge_of(&s, hand).auto, "moved by hand");
    let r = auto_bridges(&mut s, json!({ "ids": [b] }));
    assert_eq!(r["islands"], 3, "the hand bridge holds its island: {r}");
    let mut replaced: Vec<u64> = r["replaced"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    replaced.sort_unstable();
    assert_eq!(replaced, first[1..].to_vec());
    assert!(is_a_bridge(&s, hand), "the hand bridge stays");
    assert!(!bridge_of(&s, hand).auto);
    for id in &first[1..] {
        assert!(s.doc().document.get(ObjectId(*id)).is_none(), "{id} went");
    }
    assert!(falling(&mut s).is_empty());
}

#[test]
fn add_bridges_twice_is_the_same() {
    let d = dirs();
    let mut s = session(&d);
    paper(&mut s);
    book(&mut s);
    let fix = add_bridges_fix(&mut s);
    let command = fix["command"].as_str().unwrap().to_string();
    let one = run(&mut s, &command, fix["args"].clone());
    let two = run(&mut s, &command, fix["args"].clone());
    assert_eq!(listed(&one).len(), 8);
    assert_eq!(listed(&two).len(), 8);
    for (a, b) in listed(&one).iter().zip(listed(&two).iter()) {
        assert!(
            same_points(&ends(a), &ends(b), 1e-9),
            "same points: {a} {b}"
        );
        assert_eq!(a["island"], b["island"]);
    }
    let mut replaced: Vec<u64> = two["replaced"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    replaced.sort_unstable();
    let mut was = ids_of(&one);
    was.sort_unstable();
    assert_eq!(replaced, was);
    assert!(falling(&mut s).is_empty());
}

#[test]
fn add_bridges_twice_in_an_auto_copy_group() {
    let d = dirs();
    let mut s = session(&d);
    let o = o_ring(&mut s, "stencil");
    let g = three_copies(&mut s, o);
    let one = auto_bridges(&mut s, json!({ "ids": [o] }));
    assert_eq!(listed(&one).len(), 2, "{one}");
    let two = auto_bridges(&mut s, json!({ "ids": [o] }));
    assert_eq!(listed(&two).len(), 2, "{two}");
    for (a, b) in listed(&one).iter().zip(listed(&two).iter()) {
        assert!(same_points(&ends(a), &ends(b), 1e-9), "{a} {b}");
    }
    let mut replaced: Vec<u64> = two["replaced"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    replaced.sort_unstable();
    let mut was = ids_of(&one);
    was.sort_unstable();
    assert_eq!(replaced, was);
    let src = copy_source(&s, g);
    assert_eq!(split(&s, src), (ids_of(&two), vec![o]));
    let copies = copy_units(&s, g);
    assert_eq!(copies.len(), 2);
    for c in copies {
        let (bridges, shapes) = split(&s, c);
        assert_eq!((bridges.len(), shapes.len()), (2, 1), "copy {c}");
        for x in bridges {
            assert_eq!(hosts(&s, x), shapes, "it holds its own O");
        }
    }
}

#[test]
fn join_separate_pieces_joins_letters_into_one() {
    let d = dirs();
    let mut s = session(&d);
    let letters: Vec<u64> = [20.0, 32.0, 44.0]
        .into_iter()
        .map(|x| place(&mut s, LETTER_L, x, 20.0, "pieces"))
        .collect();
    let r = auto_bridges(
        &mut s,
        json!({ "ids": letters, "join_pieces": true, "per_island": 1 }),
    );
    assert_eq!(r["islands"], 2, "{r}");
    assert_eq!(r["unreached"], json!([]));
    assert_eq!(listed(&r).len(), 2, "{r}");
    let c = cut(&s);
    for l in &letters[1..] {
        assert_eq!(
            c.merged_into.get(&ObjectId(*l)),
            Some(&ObjectId(letters[0])),
            "letter {l}"
        );
    }
    // Without the switch, separate pieces are no islands.
    let d = dirs();
    let mut s = session(&d);
    let letters: Vec<u64> = [20.0, 32.0, 44.0]
        .into_iter()
        .map(|x| place(&mut s, LETTER_L, x, 20.0, "pieces"))
        .collect();
    let r = auto_bridges(&mut s, json!({ "ids": letters }));
    assert_eq!(r["islands"], 0, "{r}");
    assert_eq!(listed(&r).len(), 0);
}

#[test]
fn an_island_too_far_away_is_unreached() {
    let d = dirs();
    let mut s = session(&d);
    paper(&mut s);
    let f = place(&mut s, FAR_ISLAND, 20.0, 20.0, "stencil");
    let r = auto_bridges(&mut s, json!({ "ids": [f] }));
    assert_eq!(r["islands"], 1);
    assert_eq!(listed(&r).len(), 0, "{r}");
    let unreached = r["unreached"].as_array().unwrap();
    assert_eq!(unreached.len(), 1, "{r}");
    assert_eq!(unreached[0]["object_id"], f);
    let at = &unreached[0]["at_mm"];
    assert!((at[0].as_f64().unwrap() - 85.0).abs() < 1e-3, "{at}");
    assert!((at[1].as_f64().unwrap() - 85.0).abs() < 1e-3, "{at}");
    let found = falling(&mut s);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["fixes"], json!([]), "withheld");
}

/// A 130 mm stencil hole with a 10 mm island 5 mm from its corner and one
/// in its middle, more than 50 mm from the hole's edges and the other.
const NEAR_FAR: &str = include_str!("../fixtures/near_far.svg");

#[test]
fn add_bridges_ends_when_only_unreachable_parts_are_left() {
    let d = dirs();
    let mut s = session(&d);
    paper(&mut s);
    let o = place(&mut s, NEAR_FAR, 20.0, 20.0, "stencil");
    let fix = add_bridges_fix(&mut s);
    let r = run(&mut s, "object.auto_bridges", fix["args"].clone());
    assert_eq!(r["islands"], 2);
    assert_eq!(r["unreached"].as_array().unwrap().len(), 1, "{r}");
    let found = falling(&mut s);
    assert_eq!(found.len(), 1, "the far one still falls out");
    assert_eq!(found[0]["object_ids"], json!([o]));
    assert_eq!(found[0]["paths"], 1);
    assert_eq!(found[0]["fixes"], json!([]), "nothing more to add");
}

#[test]
fn a_dot_in_a_pieces_ring_is_held_to_its_ring() {
    // Alone: no sheet.
    let d = dirs();
    let mut s = session(&d);
    paper(&mut s);
    let r = place(&mut s, RING_DOT, 50.0, 50.0, "pieces");
    let out = auto_bridges(&mut s, json!({ "ids": [r] }));
    assert_eq!(out["islands"], 1, "{out}");
    assert_eq!(out["unreached"], json!([]), "{out}");
    assert!(falling(&mut s).is_empty());
    // Next to a stencil, whose sheet is the main part.
    let d = dirs();
    let mut s = session(&d);
    paper(&mut s);
    book(&mut s);
    let r = place(&mut s, RING_DOT, 120.0, 20.0, "pieces");
    let out = auto_bridges(&mut s, json!({ "ids": [r] }));
    assert_eq!(out["islands"], 1, "{out}");
    assert_eq!(out["unreached"], json!([]), "{out}");
    let centre = Point::new(130.0, 30.0);
    for b in listed(&out) {
        for p in ends(&b) {
            assert!(distance(p, centre) < 10.0, "inside the ring: {b}");
        }
    }
    assert!(
        falling(&mut s)
            .iter()
            .all(|i| i["object_ids"] != json!([r])),
        "the dot is held"
    );
}

#[test]
fn a_piece_in_a_stencil_counter_never_holds_the_counter() {
    let d = dirs();
    let mut s = session(&d);
    paper(&mut s);
    let o = place(&mut s, THIN_O, 50.0, 50.0, "stencil");
    // The star lies in the counter, round 60,60.
    place(&mut s, STAR, 57.0, 57.0, "pieces");
    let out = auto_bridges(&mut s, json!({ "ids": [o] }));
    assert_eq!(out["islands"], 1, "{out}");
    assert_eq!(out["unreached"], json!([]), "{out}");
    let centre = Point::new(60.0, 60.0);
    for b in listed(&out) {
        let [a, c] = ends(&b);
        let (near, far) = if distance(a, centre) < distance(c, centre) {
            (a, c)
        } else {
            (c, a)
        };
        assert!(distance(near, centre) < 8.0, "from the counter: {b}");
        assert!(distance(far, centre) > 10.0, "to the sheet: {b}");
    }
    assert!(
        falling(&mut s)
            .iter()
            .all(|i| i["object_ids"] != json!([o]))
    );
}

#[test]
fn auto_bridges_chooses_the_selection_or_everything() {
    let d = dirs();
    let mut s = session(&d);
    book(&mut s);
    let t = place(&mut s, TARGET, 120.0, 20.0, "stencil");
    run(&mut s, "object.select", json!({ "ids": [t] }));
    let r = auto_bridges(&mut s, json!({ "dry_run": true }));
    assert_eq!(r["islands"], 3, "the selection: {r}");
    run(&mut s, "object.select", json!({ "ids": [] }));
    let r = auto_bridges(&mut s, json!({ "dry_run": true }));
    assert_eq!(r["islands"], 7, "everything: {r}");
}
