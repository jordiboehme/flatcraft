//! The shape commands: `object.shapes` lists and picks the shapes of one
//! object; the refusals, and the shapes summary in `document.state`. The
//! commands that change shapes are in `shape_edit_commands.rs`.

use crate::common;

use common::{DONKEY, dirs, import_svg, put_edit, run, session};
use flatcraft_core::document::ObjectId;
use flatcraft_core::shapes::ShapeRef;
use flatcraft_engine::commands::shapes::{
    GROUP, NOT_TRACED, OUTLINE, PATTERN, out_of_range, resolve, target,
};
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_engine::shapes::view::{PICK_REACH_MM, turn_deg, view_of};
use kurbo::{Affine, Point};
use serde_json::{Value, json};

/// The affine that changes nothing: hidden, an edit that only hides; shown,
/// no edit at all.
const SAME: [f64; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// A point given in the donkey's own mm, placed on the mat.
fn on_mat(s: &Session, id: u64, x: f64, y: f64) -> Point {
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    o.transform.affine(o.local_bounds) * Point::new(x, y)
}

fn shape_ref(shape: usize, hole: Option<usize>) -> ShapeRef {
    ShapeRef { shape, hole }
}

/// What `object.shapes` with `at_mm` at the donkey's own point (x, y) gives:
/// the shape and its listed holes.
fn picked(s: &mut Session, id: u64, x: f64, y: f64) -> Vec<(u64, Vec<u64>)> {
    let p = on_mat(s, id, x, y);
    let reply = run(s, "object.shapes", json!({ "id": id, "at_mm": [p.x, p.y] }));
    reply["shapes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|sh| {
            let holes = sh["holes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|h| h["hole"].as_u64().unwrap())
                .collect();
            (sh["shape"].as_u64().unwrap(), holes)
        })
        .collect()
}

fn refused(s: &mut Session, id: u64) -> String {
    match s.execute("object.shapes", json!({ "id": id }), Origin::User) {
        Err(CommandError::Refused(t)) => t,
        other => panic!("object.shapes {id}: expected a refusal, got {other:?}"),
    }
}

/// Equal within what the SVG import (f32) keeps of a length.
fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-4
}

/// Equal within what a reply keeps of a length: rounded to 0.001 mm, on
/// top of the SVG import's f32.
fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn object_shapes_lists_shapes_and_holes_in_base_order() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let r = run(&mut s, "object.shapes", json!({ "id": id }));
    assert_eq!(r["id"], json!(id));
    let shapes = r["shapes"].as_array().unwrap();
    assert_eq!(shapes.len(), 3, "{r}");
    let numbers: Vec<_> = shapes.iter().map(|sh| sh["shape"].clone()).collect();
    assert_eq!(numbers, [json!(1), json!(2), json!(3)]);

    let body = &shapes[0];
    assert_eq!(body["kind"], "shape");
    assert!(
        (body["area_mm2"].as_f64().unwrap() - 4000.0).abs() < 1e-2,
        "{body}"
    );
    let holes = body["holes"].as_array().unwrap();
    assert_eq!(holes.len(), 2);
    assert_eq!(holes[0]["hole"], 1);
    assert_eq!(holes[1]["hole"], 2);
    // The window hole is 5..25 x 5..25 of the donkey, placed on the mat.
    let a = on_mat(&s, id, 5.0, 5.0);
    let b = on_mat(&s, id, 25.0, 25.0);
    let w = &holes[0]["bounds_mm"];
    assert!(near(w["x0"].as_f64().unwrap(), a.x), "{w}");
    assert!(near(w["y0"].as_f64().unwrap(), a.y), "{w}");
    assert!(near(w["x1"].as_f64().unwrap(), b.x), "{w}");
    assert!(near(w["y1"].as_f64().unwrap(), b.y), "{w}");
    for h in holes {
        assert_eq!(h["edited"], false);
        assert_eq!(h["hidden"], false);
    }

    assert_eq!(shapes[1]["kind"], "shape");
    assert!((shapes[1]["area_mm2"].as_f64().unwrap() - 100.0).abs() < 1e-2);
    assert_eq!(shapes[1]["holes"], json!([]));
    assert_eq!(shapes[2]["kind"], "line");
    assert_eq!(shapes[2]["area_mm2"], json!(0.0));
    for sh in shapes {
        assert_eq!(sh["edited"], false);
        assert_eq!(sh["hidden"], false);
    }
    assert_eq!(r["edited"], 0);
    assert_eq!(r["hidden"], 0);
}

#[test]
fn object_shapes_marks_edited_and_hidden_rings() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    put_edit(
        &mut s,
        id,
        shape_ref(1, Some(2)),
        [1.0, 0.0, 0.0, 1.0, 0.0, -2.0],
        false,
    );
    put_edit(&mut s, id, shape_ref(1, Some(1)), SAME, true);
    let r = run(&mut s, "object.shapes", json!({ "id": id }));
    let body = &r["shapes"][0];
    assert_eq!(body["edited"], false);
    assert_eq!(body["hidden"], false);
    assert_eq!(body["holes"][0]["edited"], true);
    assert_eq!(body["holes"][0]["hidden"], true);
    assert_eq!(body["holes"][1]["edited"], true);
    assert_eq!(body["holes"][1]["hidden"], false);
    // The island in the hidden window is hidden with it, not edited itself.
    assert_eq!(r["shapes"][1]["edited"], false);
    assert_eq!(r["shapes"][1]["hidden"], true);
    // The belly moved up 2 mm: its box says so.
    let top = on_mat(&s, id, 30.0, 38.0);
    let belly = &body["holes"][1]["bounds_mm"];
    assert!(near(belly["y0"].as_f64().unwrap(), top.y), "{belly}");
    assert_eq!(r["edited"], 2);
    assert_eq!(r["hidden"], 1);
}

#[test]
fn at_mm_picks_like_a_click() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    picks_like_a_click(&mut s, id);
}

#[test]
fn at_mm_picks_on_a_turned_and_a_mirrored_object() {
    let d = dirs();
    let mut s = session(&d);
    let turned = import_svg(&mut s, "donkey", DONKEY);
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [turned], "degrees": 30.0 }),
    );
    picks_like_a_click(&mut s, turned);
    let mirrored = import_svg(&mut s, "donkey", DONKEY);
    run(
        &mut s,
        "object.mirror",
        json!({ "ids": [mirrored], "axis": "horizontal" }),
    );
    picks_like_a_click(&mut s, mirrored);
}

/// The picks of `at_mm_picks_like_a_click`, given in the donkey's own mm,
/// so they hold wherever and however the donkey lies on the mat.
fn picks_like_a_click(s: &mut Session, id: u64) {
    // On the body fill: the shape with its holes.
    assert_eq!(picked(s, id, 50.0, 20.0), [(1, vec![1, 2])]);
    // Inside the window hole: that hole alone.
    assert_eq!(picked(s, id, 15.0, 7.0), [(1, vec![1])]);
    // On the island in the window: the island, a shape of its own.
    assert_eq!(picked(s, id, 15.0, 15.0), [(2, vec![])]);
    // Inside the belly: the belly hole alone.
    assert_eq!(picked(s, id, 40.0, 43.0), [(1, vec![2])]);
    // Near the open line: the line.
    assert_eq!(picked(s, id, 67.0, 10.2), [(3, vec![])]);
    // On the empty page: nothing.
    assert_eq!(picked(s, id, 90.0, 55.0), []);
    // On the window's line, from inside the body: the hole.
    assert_eq!(picked(s, id, 4.7, 15.0), [(1, vec![1])]);
    // On the body's outer line, outside it: the shape.
    assert_eq!(picked(s, id, -0.3, 20.0), [(1, vec![1, 2])]);
}

#[test]
fn at_mm_picks_a_moved_ring_where_it_is_and_a_hidden_one_too() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    // The belly up 10 mm (local mm, an unturned donkey: mat mm too).
    put_edit(
        &mut s,
        id,
        shape_ref(1, Some(2)),
        [1.0, 0.0, 0.0, 1.0, 0.0, -10.0],
        false,
    );
    assert_eq!(picked(&mut s, id, 40.0, 33.0), [(1, vec![2])]);
    assert_eq!(picked(&mut s, id, 40.0, 43.0), [(1, vec![1, 2])]);
    // A hidden shape is still picked: inside the object it can be shown again.
    put_edit(&mut s, id, shape_ref(2, None), SAME, true);
    assert_eq!(picked(&mut s, id, 15.0, 15.0), [(2, vec![])]);
}

/// Two 10 mm squares side by side that share the line x = 10.
const TWINS: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="10mm" viewBox="0 0 20 10">
<path d="M0 0H10V10H0Z" fill="#000"/>
<path d="M10 0H20V10H10Z" fill="#000"/>
</svg>"##;

#[test]
fn at_mm_on_a_line_a_hidden_and_a_shown_ring_share_picks_the_shown_one() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "twins", TWINS);
    // Nothing hidden: the first in base order.
    assert_eq!(picked(&mut s, id, 10.0, 5.0), [(1, vec![])]);
    // The first hidden: the shown one wins the tie.
    put_edit(&mut s, id, shape_ref(1, None), SAME, true);
    assert_eq!(picked(&mut s, id, 10.0, 5.0), [(2, vec![])]);
    // Off the shared line, the hidden one is still picked by its fill.
    assert_eq!(picked(&mut s, id, 5.0, 5.0), [(1, vec![])]);
}

#[test]
fn the_view_boxes_moves_and_turns_the_picked_rings() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [id], "degrees": 30.0 }),
    );
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    let view = view_of(o).unwrap();
    assert_eq!(view.rings.len(), 5);
    let p = o.transform.affine(o.local_bounds);
    // The island's box on the mat is the box of its turned corners.
    let corners =
        [(10.0, 10.0), (20.0, 10.0), (20.0, 20.0), (10.0, 20.0)].map(|(x, y)| p * Point::new(x, y));
    let b = view.box_of(&[shape_ref(2, None)]).unwrap();
    let x0 = corners.iter().map(|c| c.x).fold(f64::INFINITY, f64::min);
    let y1 = corners
        .iter()
        .map(|c| c.y)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(close(b.x0, x0) && close(b.y1, y1), "{b:?}");
    assert!(view.box_of(&[]).is_none());

    // A shape brings its holes and the island; a hole its island; a line itself.
    assert_eq!(view.moving(&[shape_ref(1, None)]), [0, 1, 2, 3]);
    assert_eq!(view.moving(&[shape_ref(1, Some(1))]), [1, 2]);
    assert_eq!(
        view.moving(&[shape_ref(3, None), shape_ref(2, None)]),
        [2, 4]
    );

    // No turn since the import, though the object is turned on the mat.
    assert!(close(view.angle_of(&[shape_ref(2, None)]).unwrap(), 0.0));
    assert!(view.angle_of(&[]).is_none());
    // An edit turning the island by 90 degrees in local mm turns it by 90
    // on the mat too; the window hole stays, so the two differ.
    let quarter = Affine::rotate_about(90f64.to_radians(), Point::new(15.0, 15.0));
    put_edit(&mut s, id, shape_ref(2, None), quarter.as_coeffs(), false);
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    let view = view_of(o).unwrap();
    assert!(close(view.angle_of(&[shape_ref(2, None)]).unwrap(), 90.0));
    assert!(
        view.angle_of(&[shape_ref(2, None), shape_ref(1, Some(1))])
            .is_none()
    );
    // The window hole turned with the same edit takes the island along:
    // both are turned the same.
    put_edit(&mut s, id, shape_ref(2, None), SAME, false);
    put_edit(
        &mut s,
        id,
        shape_ref(1, Some(1)),
        quarter.as_coeffs(),
        false,
    );
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    let view = view_of(o).unwrap();
    assert!(close(
        view.angle_of(&[shape_ref(2, None), shape_ref(1, Some(1))])
            .unwrap(),
        90.0
    ));
}

#[test]
fn turn_deg_reads_the_turn_of_an_affine() {
    assert_eq!(turn_deg(Affine::IDENTITY), 0.0);
    assert!(close(turn_deg(Affine::rotate(90f64.to_radians())), 90.0));
    assert!(close(turn_deg(Affine::rotate(-30f64.to_radians())), 330.0));
    assert!(close(
        turn_deg(Affine::rotate(45f64.to_radians()) * Affine::scale_non_uniform(2.0, 1.0)),
        45.0
    ));
    // A hair below zero is 0, never 360.
    assert_eq!(turn_deg(Affine::rotate(-1e-17)), 0.0);
}

#[test]
fn the_pick_reach_is_half_a_millimetre() {
    assert_eq!(PICK_REACH_MM, 0.5);
}

#[test]
fn resolve_sorts_drops_held_refs_and_names_what_is_missing() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let (oid, view) = target(&s, id).unwrap();
    assert_eq!(oid, ObjectId(id));
    let got = resolve(
        &view,
        &[
            shape_ref(3, None),
            shape_ref(1, Some(2)),
            shape_ref(3, None),
            shape_ref(1, None),
            shape_ref(2, None),
        ],
    )
    .unwrap();
    // The belly and the island move with shape 1.
    assert_eq!(got, [shape_ref(1, None), shape_ref(3, None)]);
    // The island moves with the window hole.
    let got = resolve(&view, &[shape_ref(2, None), shape_ref(1, Some(1))]).unwrap();
    assert_eq!(got, [shape_ref(1, Some(1))]);

    let text = |refs: &[ShapeRef]| match resolve(&view, refs) {
        Err(CommandError::Refused(t)) => t,
        other => panic!("expected a refusal, got {other:?}"),
    };
    let nine = text(&[shape_ref(1, None), shape_ref(9, None)]);
    assert_eq!(
        nine,
        "There is no shape 9 in 'donkey'. It has 3 shapes; object.shapes lists them."
    );
    assert_eq!(
        nine,
        out_of_range("donkey", shape_ref(9, None), &view.index)
    );
    assert_eq!(
        text(&[shape_ref(1, Some(3))]),
        "There is no hole 3 in shape 1 of 'donkey'. It has 2 holes; object.shapes lists them."
    );
    assert_eq!(
        text(&[shape_ref(2, Some(1))]),
        "There is no hole 1 in shape 2 of 'donkey'. It has no holes; object.shapes lists them."
    );
    assert!(text(&[shape_ref(0, None)]).starts_with("There is no shape 0 in 'donkey'."));
}

#[test]
fn refusals_are_whole_and_say_what_to_do() {
    let d = dirs();
    let mut s = session(&d);
    let donkey = import_svg(&mut s, "donkey", DONKEY);

    run(
        &mut s,
        "tools.test_patterns",
        json!({ "preset": "quick_check" }),
    );
    let tp = s
        .doc()
        .document
        .objects
        .iter()
        .find(|o| o.test_pattern.is_some())
        .unwrap()
        .id
        .0;
    assert_eq!(refused(&mut s, tp), PATTERN);
    assert_eq!(
        PATTERN,
        "A test pattern is made of its tests, so it has no shapes to edit."
    );

    let outline = run(
        &mut s,
        "object.offset",
        json!({ "ids": [donkey], "distance_mm": 2.0 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    assert_eq!(refused(&mut s, outline), OUTLINE);
    assert_eq!(
        OUTLINE,
        "An outline follows its original. Edit the original's shapes, and the outline comes along."
    );

    let photo = {
        let doc = &mut s.doc_mut().document;
        doc.add(
            "photo".into(),
            flatcraft_core::document::Source::Raster {
                name: "photo.png".into(),
                bytes: std::sync::Arc::from(vec![]),
                trace: Default::default(),
            },
            vec![],
        )
        .0
    };
    assert_eq!(refused(&mut s, photo), NOT_TRACED);
    assert_eq!(
        NOT_TRACED,
        "Trace the picture first, then its shapes can be edited."
    );

    let other = import_svg(&mut s, "other", DONKEY);
    let g = run(&mut s, "object.group", json!({ "ids": [donkey, other] }))["group_id"]
        .as_u64()
        .unwrap();
    assert_eq!(refused(&mut s, g), GROUP);
    assert_eq!(
        GROUP,
        "Shapes belong to one object. Give the id of an object, not a group (double-click goes into a group)."
    );

    let e = s.execute("object.shapes", json!({ "id": 9999 }), Origin::User);
    assert!(matches!(e, Err(CommandError::NotFound(_))), "{e:?}");
}

fn state_object(s: &mut Session, id: u64) -> Value {
    let state = run(s, "document.state", json!({}));
    state["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == json!(id))
        .unwrap()
        .clone()
}

#[test]
fn document_state_counts_shapes_only_with_edits() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    assert!(state_object(&mut s, id).get("shapes").is_none());
    put_edit(&mut s, id, shape_ref(3, None), SAME, true);
    assert_eq!(
        state_object(&mut s, id)["shapes"],
        json!({ "count": 3, "edited": 1, "hidden": 1 })
    );
    put_edit(&mut s, id, shape_ref(3, None), SAME, false);
    assert!(state_object(&mut s, id).get("shapes").is_none());
}

/// A hole hidden with its hidden shape counts with the shape, as the
/// window, the hints and `shape.show` count it.
#[test]
fn hidden_counts_a_hole_hidden_with_its_shape_once() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    run(
        &mut s,
        "shape.hide",
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 2 }] }),
    );
    run(
        &mut s,
        "shape.hide",
        json!({ "id": id, "shapes": [{ "shape": 1 }] }),
    );
    assert_eq!(state_object(&mut s, id)["shapes"]["hidden"], json!(1));
    let listed = run(&mut s, "object.shapes", json!({ "id": id }));
    assert_eq!(listed["hidden"], json!(1));
    let shown = run(&mut s, "shape.show", json!({ "id": id, "shapes": [] }));
    assert_eq!(shown["hidden"], json!(0));
}

#[test]
fn the_descriptions_name_the_reply_fields() {
    let shapes = flatcraft_engine::registry::get("object.shapes").unwrap();
    for word in [
        "at_mm",
        "area_mm2",
        "bounds_mm",
        "holes",
        "hidden",
        "edited",
        "line",
    ] {
        assert!(shapes.description().contains(word), "object.shapes: {word}");
    }
    let state = flatcraft_engine::registry::get("document.state").unwrap();
    assert!(
        state
            .description()
            .contains("shapes (only on an object with shape edits): {count, edited, hidden}")
    );
}

#[test]
fn object_shapes_rounds_its_numbers_to_a_thousandth() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [id], "degrees": 30.0 }),
    );
    let r = run(&mut s, "object.shapes", json!({ "id": id }));
    let thousandths = |v: &Value| {
        let v = v.as_f64().unwrap();
        ((v * 1000.0).round() - v * 1000.0).abs() < 1e-6
    };
    for sh in r["shapes"].as_array().unwrap() {
        assert!(thousandths(&sh["area_mm2"]), "{sh}");
        let boxes = std::iter::once(&sh["bounds_mm"]).chain(
            sh["holes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|h| &h["bounds_mm"]),
        );
        for b in boxes {
            for k in ["x0", "y0", "x1", "y1"] {
                assert!(thousandths(&b[k]), "{k} of {b}");
            }
        }
    }
}
