//! Shape edits and copies: duplicates, copies and patterns carry the
//! edits, linked copies share them, unlinked copies keep them,
//! `object.link` gives the members the first object's edits, and undo and
//! redo put back the shapes with what they were built on.

use crate::common;

use std::sync::Arc;

use common::{DONKEY, dirs, import_svg, placed_rings, run, session};
use flatcraft_core::document::{Object, ObjectId};
use flatcraft_engine::session::Session;
use kurbo::Point;
use serde_json::{Value, json};

// The donkey's rings in base order: 0 the body (shape 1), 1 the window
// hole (shape 1 hole 1), 2 the island in it (shape 2), 3 the belly hole
// (shape 1 hole 2), 4 the open line (shape 3).

const BODY: usize = 0;
const BELLY: usize = 3;
const LINE: usize = 4;

fn object(s: &Session, id: u64) -> &Object {
    s.doc().document.get(ObjectId(id)).unwrap()
}

fn ids(reply: &Value) -> Vec<u64> {
    reply["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect()
}

fn undo_len(s: &Session) -> usize {
    s.doc().undo.undo_len()
}

fn redo_len(s: &Session) -> usize {
    s.doc().undo.redo_states().len()
}

/// Moves the belly hole of `id` up 2 mm.
fn move_belly(s: &mut Session, id: u64) {
    run(
        s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 2 }], "dy_mm": -2.0 }),
    );
}

/// The belly's points less the body's first point: where the belly sits
/// in its body, the same for every copy that is only moved.
fn belly_in_body(s: &Session, id: u64) -> Vec<Point> {
    let rings = placed_rings(s, id);
    let corner = rings[BODY][0];
    rings[BELLY]
        .iter()
        .map(|p| Point::new(p.x - corner.x, p.y - corner.y))
        .collect()
}

fn assert_same_points(a: &[Point], b: &[Point], what: &str) {
    assert_eq!(a.len(), b.len(), "{what}");
    for (p, q) in a.iter().zip(b) {
        assert!(
            (p.x - q.x).abs() < 1e-9 && (p.y - q.y).abs() < 1e-9,
            "{what}: {p:?}, want {q:?}"
        );
    }
}

/// Asserts that copy `c` has the original's edits: `object.shapes` says
/// edited 1 on the belly, and its belly sits in its body as the
/// original's does.
fn assert_carries(s: &mut Session, id: u64, c: u64) {
    let listed = run(s, "object.shapes", json!({ "id": c }));
    assert_eq!(listed["edited"], json!(1), "copy {c}: {listed}");
    assert_eq!(
        listed["shapes"][0]["holes"][1]["edited"],
        json!(true),
        "copy {c}: {listed}"
    );
    assert_eq!(object(s, c).shapes, object(s, id).shapes, "copy {c}");
    assert_same_points(
        &belly_in_body(s, c),
        &belly_in_body(s, id),
        &format!("copy {c}"),
    );
}

#[test]
fn duplicate_copies_and_patterns_carry_the_edits() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let unedited = belly_in_body(&s, id);
    move_belly(&mut s, id);
    // The belly is 2 mm higher in its body than the file has it.
    let edited = belly_in_body(&s, id);
    for (p, q) in edited.iter().zip(&unedited) {
        assert!((p.y - (q.y - 2.0)).abs() < 1e-9, "{p:?} {q:?}");
    }

    let mut all = ids(&run(
        &mut s,
        "object.duplicate",
        json!({ "ids": [id], "count": 2 }),
    ));
    all.extend(ids(&run(
        &mut s,
        "object.copies",
        json!({ "id": id, "count": 2 }),
    )));
    all.extend(ids(&run(
        &mut s,
        "object.circular_copies",
        json!({ "ids": [id], "count": 3, "rotate_copies": false }),
    )));
    assert_eq!(all.len(), 6);
    for c in all {
        assert!(object(&s, c).link_group.is_none(), "copy {c} is not linked");
        assert_carries(&mut s, id, c);
    }
}

#[test]
fn linked_copies_share_and_unlink_keeps() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let copies = ids(&run(
        &mut s,
        "object.copies",
        json!({ "id": id, "count": 2, "linked": true }),
    ));
    let members = [id, copies[0], copies[1]];
    // An edit on any member: all of them share one Arc and the edits.
    move_belly(&mut s, copies[1]);
    for m in members {
        assert!(
            Arc::ptr_eq(&object(&s, id).geometry, &object(&s, m).geometry),
            "member {m}"
        );
        assert_carries(&mut s, id, m);
    }

    // Unlinked, each keeps what it had.
    let geometry = object(&s, id).geometry.clone();
    let shapes = object(&s, id).shapes.clone();
    let reply = run(&mut s, "object.unlink_copies", json!({ "ids": members }));
    assert_eq!(ids(&reply).len(), 3, "{reply}");
    for m in members {
        let o = object(&s, m);
        assert!(o.link_group.is_none(), "member {m}");
        assert!(Arc::ptr_eq(&geometry, &o.geometry), "member {m}");
        assert_eq!(o.shapes, shapes, "member {m}");
    }

    // A later edit of one changes only that one.
    let line = placed_rings(&s, copies[0])[LINE].clone();
    run(
        &mut s,
        "shape.hide",
        json!({ "id": copies[0], "shapes": [{ "shape": 3 }] }),
    );
    let hidden = run(&mut s, "object.shapes", json!({ "id": copies[0] }));
    assert_eq!(hidden["edited"], json!(2), "{hidden}");
    assert_eq!(hidden["shapes"][2]["hidden"], json!(true), "{hidden}");
    assert!(!line.is_empty());
    assert!(placed_rings(&s, copies[0])[LINE].is_empty());
    for m in [id, copies[1]] {
        let o = object(&s, m);
        assert!(Arc::ptr_eq(&geometry, &o.geometry), "member {m}");
        assert_eq!(o.shapes, shapes, "member {m}");
        let listed = run(&mut s, "object.shapes", json!({ "id": m }));
        assert_eq!(listed["edited"], json!(1), "member {m}: {listed}");
        assert_eq!(listed["hidden"], json!(0), "member {m}: {listed}");
    }
}

#[test]
fn link_copies_gives_members_the_leads_edits() {
    let d = dirs();
    let mut s = session(&d);
    let a = import_svg(&mut s, "donkey", DONKEY);
    let b = ids(&run(&mut s, "object.duplicate", json!({ "ids": [a] })))[0];
    move_belly(&mut s, a);
    assert!(object(&s, b).shapes.is_none());
    let undo = undo_len(&s);
    let reply = run(&mut s, "object.link", json!({ "ids": [a, b] }));
    assert_eq!(undo_len(&s), undo + 1, "one step");
    assert_eq!(ids(&reply).len(), 2, "{reply}");
    assert!(Arc::ptr_eq(
        &object(&s, a).geometry,
        &object(&s, b).geometry
    ));
    assert_carries(&mut s, a, b);
}

#[test]
fn link_copies_with_an_unedited_lead_puts_the_members_shapes_back() {
    let d = dirs();
    let mut s = session(&d);
    let a = import_svg(&mut s, "donkey", DONKEY);
    let base = object(&s, a).geometry.clone();
    let b = ids(&run(&mut s, "object.duplicate", json!({ "ids": [a] })))[0];
    let unedited = belly_in_body(&s, b);
    move_belly(&mut s, b);
    run(&mut s, "object.link", json!({ "ids": [a, b] }));
    let o = object(&s, b);
    assert!(o.shapes.is_none());
    assert!(Arc::ptr_eq(&base, &o.geometry));
    assert_same_points(&belly_in_body(&s, b), &unedited, "belly");
    let listed = run(&mut s, "object.shapes", json!({ "id": b }));
    assert_eq!(listed["edited"], json!(0), "{listed}");
}

/// What undo and redo must put back: the geometry, the edits, the build
/// they were made from, and what `object.shapes` says.
struct State {
    geometry: Arc<Vec<flatcraft_core::geometry::CutPath>>,
    shapes: Option<flatcraft_core::shapes::ShapeEdits>,
    written: Option<Arc<Vec<flatcraft_core::geometry::CutPath>>>,
    listed: Value,
}

fn state(s: &mut Session, id: u64) -> State {
    let listed = run(s, "object.shapes", json!({ "id": id }));
    let o = object(s, id);
    let built = o.shapes.as_ref().and_then(|e| e.basis.0.as_ref());
    if let Some(b) = built {
        // The build is the one of these edits, and wrote this geometry.
        assert_eq!(b.edits, o.shapes.as_ref().unwrap().edits);
        assert!(Arc::ptr_eq(&b.written, &o.geometry));
    }
    State {
        geometry: o.geometry.clone(),
        shapes: o.shapes.clone(),
        written: built.map(|b| b.written.clone()),
        listed,
    }
}

fn assert_state(s: &mut Session, id: u64, want: &State, what: &str) {
    let got = state(s, id);
    assert!(Arc::ptr_eq(&got.geometry, &want.geometry), "{what}");
    assert_eq!(got.shapes, want.shapes, "{what}");
    match (&got.written, &want.written) {
        (Some(a), Some(b)) => assert!(Arc::ptr_eq(a, b), "{what}"),
        (None, None) => {}
        _ => panic!("{what}: a build where there was none, or none where there was one"),
    }
    assert_eq!(got.listed, want.listed, "{what}");
}

#[test]
fn undo_and_redo_of_shape_commands_restore_the_shapes_and_their_basis() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let plain = state(&mut s, id);
    assert!(plain.shapes.is_none());
    move_belly(&mut s, id);
    let moved = state(&mut s, id);
    assert_eq!(moved.listed["edited"], json!(1));
    run(
        &mut s,
        "shape.hide",
        json!({ "id": id, "shapes": [{ "shape": 3 }] }),
    );
    let hidden = state(&mut s, id);
    assert_eq!(hidden.listed["hidden"], json!(1));
    assert!(placed_rings(&s, id)[LINE].is_empty());
    let undo = undo_len(&s);

    run(&mut s, "edit.undo", json!({}));
    assert_eq!((undo_len(&s), redo_len(&s)), (undo - 1, 1), "nothing new");
    assert_state(&mut s, id, &moved, "after the first undo");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!((undo_len(&s), redo_len(&s)), (undo - 2, 2), "nothing new");
    assert_state(&mut s, id, &plain, "after the second undo");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!((undo_len(&s), redo_len(&s)), (undo - 1, 1), "nothing new");
    assert_state(&mut s, id, &moved, "after the redo");
}
