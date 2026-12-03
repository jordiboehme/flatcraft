//! The shape edit commands: `shape.move`, `shape.scale` and `shape.rotate`
//! change single shapes of an object, one undo step each, and spread to
//! linked copies.

mod common;

use std::sync::Arc;

use common::{DONKEY, dirs, import_svg, placed_rings, run, session};
use flatcraft_core::document::ObjectId;
use flatcraft_core::shapes::ShapeRef;
use flatcraft_engine::commands::shapes::{GROUP, NOT_POSITIVE, TURNED, too_small};
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_engine::shapes::edit::MIN_SHAPE_MM;
use flatcraft_engine::shapes::view::view_of;
use kurbo::{Affine, Point, Rect, Vec2};
use serde_json::{Value, json};

fn shape_ref(shape: usize, hole: Option<usize>) -> ShapeRef {
    ShapeRef { shape, hole }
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

// ---------------------------------------------------------------- shape edits
//
// The donkey's rings in base order: 0 the body (shape 1), 1 the window
// hole (shape 1 hole 1), 2 the island in it (shape 2), 3 the belly hole
// (shape 1 hole 2), 4 the open line (shape 3).

const BODY: usize = 0;
const WINDOW: usize = 1;
const ISLAND: usize = 2;
const BELLY: usize = 3;
const LINE: usize = 4;

fn undo_len(s: &Session) -> usize {
    s.doc().undo.undo_len()
}

/// Asserts that ring `r` lies where `f` puts its points `before`, within
/// `1e-9` mm.
fn assert_ring(before: &[Vec<Point>], after: &[Vec<Point>], r: usize, f: impl Fn(Point) -> Point) {
    assert_eq!(before[r].len(), after[r].len(), "ring {r}");
    for (a, b) in before[r].iter().zip(&after[r]) {
        let want = f(*a);
        assert!(
            (b.x - want.x).abs() < 1e-9 && (b.y - want.y).abs() < 1e-9,
            "ring {r}: {b:?}, want {want:?}"
        );
    }
}

/// Asserts that every ring moved by its entry of `by`.
fn assert_moved(before: &[Vec<Point>], after: &[Vec<Point>], by: [(f64, f64); 5]) {
    for (r, (dx, dy)) in by.into_iter().enumerate() {
        assert_ring(before, after, r, |p| p + Vec2::new(dx, dy));
    }
}

/// The box of a ring's points.
fn box_of(points: &[Point]) -> Rect {
    points
        .iter()
        .fold(Rect::from_points(points[0], points[0]), |b, p| {
            b.union_pt(*p)
        })
}

/// The refusal of `id` with `params`.
fn refusal(s: &mut Session, id: &str, params: Value) -> CommandError {
    match s.execute(id, params, Origin::User) {
        Err(e) => e,
        Ok(v) => panic!("{id}: expected a refusal, got {v}"),
    }
}

#[test]
fn moving_the_belly_hole_up_2_mm_moves_only_it_in_one_step() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let before = placed_rings(&s, id);
    let undo = undo_len(&s);
    let reply = run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 2 }], "dy_mm": -2.0 }),
    );
    assert_eq!(undo_len(&s), undo + 1);
    let after = placed_rings(&s, id);
    assert_moved(
        &before,
        &after,
        [(0.0, 0.0), (0.0, 0.0), (0.0, 0.0), (0.0, -2.0), (0.0, 0.0)],
    );
    // The reply's box is the belly's where it is now, as object.shapes says.
    assert_eq!(reply["id"], json!(id));
    assert_eq!(reply["shapes"], json!([{ "shape": 1, "hole": 2 }]));
    let listed = run(&mut s, "object.shapes", json!({ "id": id }));
    assert_eq!(
        reply["bounds_mm"],
        listed["shapes"][0]["holes"][1]["bounds_mm"]
    );
    let b = box_of(&after[BELLY]);
    assert!(
        near(reply["bounds_mm"]["y0"].as_f64().unwrap(), b.y0),
        "{reply}"
    );
}

#[test]
fn a_shape_and_its_own_hole_move_once() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let before = placed_rings(&s, id);
    let reply = run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 1 }, { "shape": 1, "hole": 2 }], "dx_mm": 5.0 }),
    );
    assert_eq!(reply["shapes"], json!([{ "shape": 1 }]));
    let after = placed_rings(&s, id);
    assert_moved(
        &before,
        &after,
        [(5.0, 0.0), (5.0, 0.0), (5.0, 0.0), (5.0, 0.0), (0.0, 0.0)],
    );
}

#[test]
fn the_island_comes_along_and_can_be_edited_alone() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let before = placed_rings(&s, id);
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 1 }], "dx_mm": 5.0 }),
    );
    let after = placed_rings(&s, id);
    assert_moved(
        &before,
        &after,
        [(5.0, 0.0), (5.0, 0.0), (5.0, 0.0), (5.0, 0.0), (0.0, 0.0)],
    );

    // The window hole turns, and the island in it turns along, about the
    // hole's box centre.
    let before = after;
    let centre = box_of(&before[WINDOW]).center();
    run(
        &mut s,
        "shape.rotate",
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 1 }], "degrees": 90.0 }),
    );
    let after = placed_rings(&s, id);
    let quarter = Affine::rotate_about(90f64.to_radians(), centre);
    assert_ring(&before, &after, WINDOW, |p| quarter * p);
    assert_ring(&before, &after, ISLAND, |p| quarter * p);
    for r in [BODY, BELLY, LINE] {
        assert_ring(&before, &after, r, |p| p);
    }

    // The island alone.
    let before = after;
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 2 }], "dy_mm": 1.0 }),
    );
    let after = placed_rings(&s, id);
    assert_moved(
        &before,
        &after,
        [(0.0, 0.0), (0.0, 0.0), (0.0, 1.0), (0.0, 0.0), (0.0, 0.0)],
    );

    // The body and the island in it, given together: the island moves once.
    let before = after;
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 1 }, { "shape": 2 }], "dx_mm": 3.0 }),
    );
    let after = placed_rings(&s, id);
    assert_moved(
        &before,
        &after,
        [(3.0, 0.0), (3.0, 0.0), (3.0, 0.0), (3.0, 0.0), (0.0, 0.0)],
    );
}

/// A hole turned on its own would be sheared by a free width and height
/// of the shape that holds it: refused, though the shape itself is straight.
#[test]
fn free_width_and_height_of_a_shape_with_a_turned_hole_are_refused() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    run(
        &mut s,
        "shape.rotate",
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 1 }], "degrees": 30.0 }),
    );
    let undo = undo_len(&s);
    let (geometry, shapes) = {
        let o = s.doc().document.get(ObjectId(id)).unwrap();
        (o.geometry.clone(), o.shapes.clone())
    };
    let e = refusal(
        &mut s,
        "shape.scale",
        json!({ "id": id, "shapes": [{ "shape": 1 }], "width_mm": 100.0, "keep_aspect": false }),
    );
    match e {
        CommandError::Refused(t) => assert_eq!(t, TURNED),
        e => panic!("{e:?}"),
    }
    assert_eq!(undo_len(&s), undo);
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    assert!(Arc::ptr_eq(&geometry, &o.geometry));
    assert_eq!(shapes, o.shapes);
    // A uniform size is fine: nothing is sheared.
    run(
        &mut s,
        "shape.scale",
        json!({ "id": id, "shapes": [{ "shape": 1 }], "width_mm": 100.0 }),
    );
}

#[test]
fn free_width_and_height_of_a_turned_shape_are_refused() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let island = json!([{ "shape": 2 }]);
    run(
        &mut s,
        "shape.rotate",
        json!({ "id": id, "shapes": island, "degrees": 30.0 }),
    );
    let undo = undo_len(&s);
    let free = json!({ "id": id, "shapes": island, "width_mm": 12.0, "keep_aspect": false });
    match refusal(&mut s, "shape.scale", free.clone()) {
        CommandError::Refused(t) => assert_eq!(t, TURNED),
        e => panic!("{e:?}"),
    }
    assert_eq!(
        TURNED,
        "A turned shape keeps its proportions: change width and height together, or turn it back to a multiple of 90 degrees first."
    );
    assert_eq!(undo_len(&s), undo);

    // Turned on to 90 degrees, its width changes alone.
    run(
        &mut s,
        "shape.rotate",
        json!({ "id": id, "shapes": island, "angle_deg": 90.0 }),
    );
    run(&mut s, "shape.scale", free);
    let b = box_of(&placed_rings(&s, id)[ISLAND]);
    assert!(close(b.width(), 12.0) && close(b.height(), 10.0), "{b:?}");
}

#[test]
fn a_hole_moved_first_moves_along_with_its_shape_later() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let before = placed_rings(&s, id);
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 2 }], "dy_mm": -2.0 }),
    );
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 1 }], "dx_mm": 5.0 }),
    );
    let after = placed_rings(&s, id);
    assert_moved(
        &before,
        &after,
        [(5.0, 0.0), (5.0, 0.0), (5.0, 0.0), (5.0, -2.0), (0.0, 0.0)],
    );
}

#[test]
fn scale_and_rotate_work_on_the_picked_box() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let island = json!([{ "shape": 2 }]);
    let old = box_of(&placed_rings(&s, id)[ISLAND]);
    let reply = run(
        &mut s,
        "shape.scale",
        json!({ "id": id, "shapes": island, "factor": 2.0 }),
    );
    let new = box_of(&placed_rings(&s, id)[ISLAND]);
    assert!(
        close(new.width(), 20.0) && close(new.height(), 20.0),
        "{new:?}"
    );
    assert!(
        (new.center() - old.center()).hypot() < 1e-9,
        "{new:?} {old:?}"
    );
    assert!(
        near(reply["bounds_mm"]["x0"].as_f64().unwrap(), new.x0),
        "{reply}"
    );

    // A top-left anchor keeps that corner.
    run(
        &mut s,
        "shape.scale",
        json!({ "id": id, "shapes": island, "width_mm": 10.0, "anchor": "top_left" }),
    );
    let small = box_of(&placed_rings(&s, id)[ISLAND]);
    assert!(
        close(small.width(), 10.0) && close(small.height(), 10.0),
        "{small:?}"
    );
    assert!((small.origin() - new.origin()).hypot() < 1e-9);

    run(
        &mut s,
        "shape.rotate",
        json!({ "id": id, "shapes": island, "angle_deg": 90.0 }),
    );
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    let angle = view_of(o).unwrap().angle_of(&[shape_ref(2, None)]).unwrap();
    assert!((angle - 90.0).abs() < 1e-9, "{angle}");
    let undo = undo_len(&s);
    let geometry = o.geometry.clone();
    run(
        &mut s,
        "shape.rotate",
        json!({ "id": id, "shapes": island, "angle_deg": 90.0 }),
    );
    assert_eq!(undo_len(&s), undo, "the same angle again records no step");
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    assert!(Arc::ptr_eq(&geometry, &o.geometry));
}

#[test]
fn rotate_about_each_turns_each_shape_about_its_own_centre() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let before = placed_rings(&s, id);
    run(
        &mut s,
        "shape.rotate",
        json!({ "id": id, "shapes": [{ "shape": 2 }, { "shape": 1, "hole": 2 }], "degrees": 90.0, "about": "each" }),
    );
    let after = placed_rings(&s, id);
    for r in [ISLAND, BELLY] {
        let turn = Affine::rotate_about(90f64.to_radians(), box_of(&before[r]).center());
        assert_ring(&before, &after, r, |p| turn * p);
    }
}

#[test]
fn angle_deg_turns_the_picked_shapes_as_one_unless_each() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let both = json!([{ "shape": 2 }, { "shape": 1, "hole": 2 }]);
    // Both at 0 since the import: they turn as one about their common box.
    let before = placed_rings(&s, id);
    let centre = box_of(&before[ISLAND])
        .union(box_of(&before[BELLY]))
        .center();
    run(
        &mut s,
        "shape.rotate",
        json!({ "id": id, "shapes": both, "angle_deg": 90.0 }),
    );
    let after = placed_rings(&s, id);
    let quarter = Affine::rotate_about(90f64.to_radians(), centre);
    for r in [ISLAND, BELLY] {
        assert_ring(&before, &after, r, |p| quarter * p);
    }

    // Turned differently, they have no one angle: refused, unless each.
    run(
        &mut s,
        "shape.rotate",
        json!({ "id": id, "shapes": [{ "shape": 2 }], "degrees": 10.0 }),
    );
    let undo = undo_len(&s);
    let e = refusal(
        &mut s,
        "shape.rotate",
        json!({ "id": id, "shapes": both, "angle_deg": 45.0, "about": "group" }),
    );
    assert!(matches!(e, CommandError::InvalidParams(_)), "{e:?}");
    assert_eq!(undo_len(&s), undo);
    let before = placed_rings(&s, id);
    run(
        &mut s,
        "shape.rotate",
        json!({ "id": id, "shapes": both, "angle_deg": 45.0, "about": "each" }),
    );
    let after = placed_rings(&s, id);
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    let view = view_of(o).unwrap();
    for (r, by) in [(shape_ref(2, None), -55.0), (shape_ref(1, Some(2)), -45.0)] {
        assert!((view.angle_of(&[r]).unwrap() - 45.0).abs() < 1e-9, "{r:?}");
        let ring = if r.hole.is_some() { BELLY } else { ISLAND };
        let turn = Affine::rotate_about(f64::to_radians(by), box_of(&before[ring]).center());
        assert_ring(&before, &after, ring, |p| turn * p);
    }
}

#[test]
fn mirrored_and_two_by_one_objects_get_the_mat_space_result() {
    let d = dirs();
    let mut s = session(&d);
    let mirrored = import_svg(&mut s, "donkey", DONKEY);
    run(
        &mut s,
        "object.mirror",
        json!({ "ids": [mirrored], "axis": "horizontal" }),
    );
    let wide = import_svg(&mut s, "donkey", DONKEY);
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [wide], "width_mm": 160.0, "keep_aspect": false }),
    );
    for id in [mirrored, wide] {
        let before = placed_rings(&s, id);
        run(
            &mut s,
            "shape.move",
            json!({ "id": id, "shapes": [{ "shape": 1, "hole": 2 }], "dy_mm": -2.0 }),
        );
        let after = placed_rings(&s, id);
        assert_moved(
            &before,
            &after,
            [(0.0, 0.0), (0.0, 0.0), (0.0, 0.0), (0.0, -2.0), (0.0, 0.0)],
        );

        let before = after;
        let turn = Affine::rotate_about(90f64.to_radians(), box_of(&before[ISLAND]).center());
        run(
            &mut s,
            "shape.rotate",
            json!({ "id": id, "shapes": [{ "shape": 2 }], "degrees": 90.0 }),
        );
        let after = placed_rings(&s, id);
        assert_ring(&before, &after, ISLAND, |p| turn * p);
        for r in [BODY, WINDOW, BELLY, LINE] {
            assert_ring(&before, &after, r, |p| p);
        }
    }
}

#[test]
fn nudges_of_two_shapes_are_two_steps() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let undo = undo_len(&s);
    let nudge = |shape: usize| json!({ "id": id, "shapes": [{ "shape": shape }], "dx_mm": 1.0, "coalesce_key": "k" });
    run(&mut s, "shape.move", nudge(2));
    run(&mut s, "shape.move", nudge(2));
    assert_eq!(undo_len(&s), undo + 1, "two nudges of one shape: one step");
    run(&mut s, "shape.move", nudge(3));
    assert_eq!(
        undo_len(&s),
        undo + 2,
        "a nudge of another shape: a step of its own"
    );
}

#[test]
fn bad_sizes_and_far_places_are_refused_whole() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let undo = undo_len(&s);
    let geometry = s.doc().document.get(ObjectId(id)).unwrap().geometry.clone();
    let island = json!([{ "shape": 2 }]);
    let text = |e: CommandError| match e {
        CommandError::Refused(t) | CommandError::InvalidParams(t) => t,
        e => panic!("{e:?}"),
    };
    let scale = |extra: Value| {
        let mut p = json!({ "id": id, "shapes": island });
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        p
    };

    assert_eq!(
        text(refusal(
            &mut s,
            "shape.scale",
            scale(json!({ "factor": 0.0 }))
        )),
        NOT_POSITIVE
    );
    assert_eq!(NOT_POSITIVE, "The new size must be a number above 0.");
    assert_eq!(
        text(refusal(
            &mut s,
            "shape.scale",
            scale(json!({ "width_mm": -1.0 }))
        )),
        NOT_POSITIVE
    );
    // JSON has no NaN: it arrives as null, a factor not given at all.
    assert_eq!(
        text(refusal(
            &mut s,
            "shape.scale",
            scale(json!({ "factor": f64::NAN }))
        )),
        "give either factor, or width_mm and/or height_mm"
    );
    assert_eq!(
        text(refusal(
            &mut s,
            "shape.scale",
            scale(json!({ "width_mm": 0.05 }))
        )),
        too_small("donkey")
    );
    assert_eq!(
        too_small("donkey"),
        "That makes a shape of 'donkey' smaller than 0.1 mm. Pick a larger size."
    );
    assert_eq!(MIN_SHAPE_MM, 0.1);
    // Just under 0.1 mm (the island is 10 mm) is refused too.
    assert_eq!(
        text(refusal(
            &mut s,
            "shape.scale",
            scale(json!({ "factor": 0.0099 }))
        )),
        too_small("donkey")
    );

    // Past the schema's range, and past the 1 km placement limit.
    refusal(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": island, "dx_mm": 2e6 }),
    );
    let far = refusal(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": island, "x_mm": 1e6 }),
    );
    assert!(matches!(far, CommandError::Refused(_)), "{far:?}");

    // A shape that does not exist, and no shape at all.
    assert_eq!(
        text(refusal(
            &mut s,
            "shape.move",
            json!({ "id": id, "shapes": [{ "shape": 1 }, { "shape": 9 }], "dx_mm": 1.0 }),
        )),
        "There is no shape 9 in 'donkey'. It has 3 shapes; object.shapes lists them."
    );
    refusal(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [], "dx_mm": 1.0 }),
    );
    // Two kinds of move at once.
    refusal(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": island, "dx_mm": 1.0, "x_mm": 1.0 }),
    );

    assert_eq!(undo_len(&s), undo);
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    assert!(Arc::ptr_eq(&geometry, &o.geometry));
    assert!(o.shapes.is_none());
}

#[test]
fn the_shape_commands_refuse_what_object_shapes_refuses() {
    let d = dirs();
    let mut s = session(&d);
    let a = import_svg(&mut s, "a", DONKEY);
    let b = import_svg(&mut s, "b", DONKEY);
    let g = run(&mut s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    for (id, change) in [
        ("shape.move", json!({ "dx_mm": 1.0 })),
        ("shape.scale", json!({ "factor": 2.0 })),
        ("shape.rotate", json!({ "degrees": 5.0 })),
    ] {
        let with = |target: u64| {
            let mut p = change.as_object().unwrap().clone();
            p.insert("id".into(), json!(target));
            p.insert("shapes".into(), json!([{ "shape": 1 }]));
            Value::Object(p)
        };
        match refusal(&mut s, id, with(g)) {
            CommandError::Refused(t) => assert_eq!(t, GROUP, "{id}"),
            e => panic!("{id}: {e:?}"),
        }
        let e = refusal(&mut s, id, with(9999));
        assert!(matches!(e, CommandError::NotFound(_)), "{id}: {e:?}");
    }
}

#[test]
fn a_shape_edit_spreads_to_linked_copies() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let copies: Vec<u64> = run(
        &mut s,
        "object.copies",
        json!({ "id": id, "count": 2, "linked": true }),
    )["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    let before = placed_rings(&s, copies[1]);
    let undo = undo_len(&s);
    run(
        &mut s,
        "shape.move",
        json!({ "id": copies[1], "shapes": [{ "shape": 1, "hole": 2 }], "dy_mm": -2.0 }),
    );
    assert_eq!(undo_len(&s), undo + 1);
    let after = placed_rings(&s, copies[1]);
    assert_moved(
        &before,
        &after,
        [(0.0, 0.0), (0.0, 0.0), (0.0, 0.0), (0.0, -2.0), (0.0, 0.0)],
    );
    let doc = &s.doc().document;
    let first = doc.get(ObjectId(id)).unwrap();
    for c in &copies {
        let o = doc.get(ObjectId(*c)).unwrap();
        assert!(Arc::ptr_eq(&first.geometry, &o.geometry), "copy {c}");
        assert_eq!(first.shapes, o.shapes, "copy {c}");
    }
    assert!(first.shapes.is_some());
}

#[test]
fn a_shape_move_and_the_outline_that_follows_are_one_step() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let outline = run(
        &mut s,
        "object.offset",
        json!({ "ids": [id], "distance_mm": 2.0 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    let geometry =
        |s: &Session, id: u64| s.doc().document.get(ObjectId(id)).unwrap().geometry.clone();
    let outline_box = |s: &Session| {
        flatcraft_engine::cutgeom::cut_bounds(
            s.doc().document.get(ObjectId(outline)).unwrap(),
            Default::default(),
        )
        .unwrap()
    };
    let (src0, out0, box0) = (geometry(&s, id), geometry(&s, outline), outline_box(&s));
    let undo = undo_len(&s);
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 1 }], "dx_mm": 5.0 }),
    );
    assert_eq!(undo_len(&s), undo + 1, "the edit and the outline: one step");
    let (src1, out1, box1) = (geometry(&s, id), geometry(&s, outline), outline_box(&s));
    assert!(!Arc::ptr_eq(&out0, &out1), "the outline followed");
    assert!((box1.x0 - box0.x0 - 5.0).abs() < 0.05, "{box0:?} {box1:?}");
    assert!((box1.x1 - box0.x1 - 5.0).abs() < 0.05, "{box0:?} {box1:?}");

    // Undo and redo put back what was there, built nothing new.
    run(&mut s, "edit.undo", json!({}));
    assert!(Arc::ptr_eq(&src0, &geometry(&s, id)));
    assert!(Arc::ptr_eq(&out0, &geometry(&s, outline)));
    run(&mut s, "edit.redo", json!({}));
    assert!(Arc::ptr_eq(&src1, &geometry(&s, id)));
    assert!(Arc::ptr_eq(&out1, &geometry(&s, outline)));
}

/// A command run off the session lock on a twin of the document (here an
/// import) keeps a shape edit as it is: the same geometry, the same edits,
/// one more step. Also when another shape edit lands meanwhile and the
/// import is replayed on the document as it is then.
#[test]
fn an_off_lock_command_keeps_the_shape_edits() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let d = dirs();
    let s = Arc::new(std::sync::Mutex::new(session(&d)));
    let id = import_svg(&mut s.lock().unwrap(), "donkey", DONKEY);
    run(
        &mut s.lock().unwrap(),
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 2 }], "dy_mm": -2.0 }),
    );
    let state = |s: &Session| {
        let o = s.doc().document.get(ObjectId(id)).unwrap();
        (o.geometry.clone(), o.shapes.clone(), placed_rings(s, id))
    };
    let (geometry, shapes, rings) = state(&s.lock().unwrap());
    let undo = undo_len(&s.lock().unwrap());
    flatcraft_engine::unlocked::execute(
        &s,
        "object.import_svg",
        json!({ "svg": DONKEY, "name": "other" }),
        Origin::Agent,
    )
    .unwrap();
    {
        let g = s.lock().unwrap();
        let (g2, sh2, _) = state(&g);
        assert!(Arc::ptr_eq(&geometry, &g2));
        assert_eq!(shapes, sh2);
        assert_eq!(undo_len(&g), undo + 1);
    }

    // The island moves while the import runs: the import is replayed.
    let tries = Arc::new(AtomicUsize::new(0));
    let (t, weak) = (tries.clone(), Arc::downgrade(&s));
    s.lock().unwrap().unlocked_hook = Some(flatcraft_engine::session::UnlockedHook(Arc::new(
        move |_: &str| {
            if t.fetch_add(1, Ordering::SeqCst) == 0
                && let Some(s) = weak.upgrade()
            {
                run(
                    &mut s.lock().unwrap(),
                    "shape.move",
                    json!({ "id": id, "shapes": [{ "shape": 2 }], "dx_mm": 1.0 }),
                );
            }
        },
    )));
    flatcraft_engine::unlocked::execute(
        &s,
        "object.import_svg",
        json!({ "svg": DONKEY, "name": "third" }),
        Origin::Agent,
    )
    .unwrap();
    let g = s.lock().unwrap();
    assert_eq!(tries.load(Ordering::SeqCst), 1, "replayed, not tried again");
    assert_eq!(undo_len(&g), undo + 3, "the import, the island, the import");
    let after = placed_rings(&g, id);
    assert_moved(
        &rings,
        &after,
        [(0.0, 0.0), (0.0, 0.0), (1.0, 0.0), (0.0, 0.0), (0.0, 0.0)],
    );
    assert_eq!(g.doc().document.objects.len(), 3);
}

#[test]
fn the_shape_commands_name_their_reply_and_limits() {
    for id in ["shape.move", "shape.scale", "shape.rotate"] {
        let c = flatcraft_engine::registry::get(id).unwrap();
        for word in [
            "shapes",
            "bounds_mm",
            "object.shapes",
            "undo",
            "Linked copies",
            "1 km",
        ] {
            assert!(c.description().contains(word), "{id}: {word}");
        }
        assert!(c.mutates_document(), "{id}");
    }
}
