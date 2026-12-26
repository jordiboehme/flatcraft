//! The end pass: after every command, the one helper writes the edited
//! shapes of each object that needs it, before linked outlines follow.

use crate::common;
use std::sync::Arc;

use common::*;
use flatcraft_core::document::{Object, ObjectId};
use flatcraft_core::shapes::{RingKey, ShapeEdit, ShapeEdits, ShapeRef};
use flatcraft_engine::session::Session;
use kurbo::{Affine, Point, Rect};
use serde_json::json;

/// The belly hole: ring 3, shape 1 hole 2.
const BELLY: ShapeRef = ShapeRef {
    shape: 1,
    hole: Some(2),
};
const BELLY_RING: usize = 3;

fn obj(s: &Session, id: u64) -> &Object {
    s.doc().document.get(ObjectId(id)).unwrap()
}

fn placement(s: &Session, id: u64) -> Affine {
    let o = obj(s, id);
    o.transform.affine(o.local_bounds)
}

fn assert_points(a: &[Point], b: &[Point], what: &str) {
    assert_eq!(a.len(), b.len(), "{what}");
    for (p, q) in a.iter().zip(b) {
        assert!(p.distance(*q) <= 1e-9, "{what}: {p:?} != {q:?}");
    }
}

/// Every ring but `moved` is where it was.
fn others_stay(before: &[Vec<Point>], after: &[Vec<Point>], moved: usize) {
    assert_eq!(before.len(), after.len());
    for (r, (a, b)) in before.iter().zip(after).enumerate() {
        if r != moved {
            assert_points(a, b, &format!("ring {r}"));
        }
    }
}

/// `points` moved by `dx`, `dy` on the mat.
fn shifted(points: &[Point], dx: f64, dy: f64) -> Vec<Point> {
    points.iter().map(|p| *p + (dx, dy)).collect()
}

#[test]
fn the_end_pass_writes_the_edit_and_nothing_else_moves() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    assert_ne!(obj(&s, id).frame, Rect::ZERO);
    let base = obj(&s, id).geometry.clone();
    let before = placed_rings(&s, id);
    let p = placement(&s, id);

    put_edit(
        &mut s,
        id,
        BELLY,
        Affine::translate((0.0, -2.0)).as_coeffs(),
        false,
    );

    let o = obj(&s, id);
    assert!(!Arc::ptr_eq(&o.geometry, &base), "the edit is written");
    let built = o.shapes.as_ref().unwrap().basis.0.as_ref().unwrap();
    assert!(Arc::ptr_eq(&built.written, &o.geometry));
    assert!(Arc::ptr_eq(&built.base, &base));
    let after = placed_rings(&s, id);
    others_stay(&before, &after, BELLY_RING);
    let moved = p * Affine::translate((0.0, -2.0)) * p.inverse();
    let want: Vec<Point> = before[BELLY_RING].iter().map(|q| moved * *q).collect();
    assert_points(&after[BELLY_RING], &want, "belly");
}

#[test]
fn an_object_with_frame_zero_does_not_jump() {
    let d = dirs();
    let mut s = session(&d);
    let file = d.out.path().join("donkey.svg");
    std::fs::write(&file, DONKEY).unwrap();
    // `id` gets an edit; `twin` is the same import without one.
    let [id, twin] = [(); 2].map(|_| {
        let id = run(&mut s, "object.import", json!({ "path": file }))["id"]
            .as_u64()
            .unwrap();
        s.doc_mut().document.get_mut(ObjectId(id)).unwrap().frame = Rect::ZERO;
        id
    });
    let base_bounds = obj(&s, id).local_bounds;
    let before = placed_rings(&s, id);

    // The line (shape 3) moves 15 mm up, past the top of the body: the
    // box of the geometry grows upwards.
    let line = ShapeRef {
        shape: 3,
        hole: None,
    };
    put_edit(
        &mut s,
        id,
        line,
        Affine::translate((0.0, -15.0)).as_coeffs(),
        false,
    );
    assert_eq!(obj(&s, id).frame, base_bounds);
    assert!(obj(&s, id).local_bounds.y0 < base_bounds.y0);
    let edited = placed_rings(&s, id);
    others_stay(&before, &edited, 4);

    // A reload of the same shapes in other bytes. It anchors the old frame
    // to the file's page frame, so the import's float rounding of the
    // base's box may move both objects by the same few nanometres: the
    // edited one moves exactly as the twin does, and keeps its edit.
    let copy = d.out.path().join("donkey copy.svg");
    std::fs::write(&copy, format!("{DONKEY}<!-- the same shapes -->\n")).unwrap();
    let twin_before = placed_rings(&s, twin);
    for o in [id, twin] {
        let r = run(&mut s, "object.relink", json!({ "id": o, "path": copy }));
        assert_eq!(r["reloaded"], json!([o]), "{r}");
    }
    assert!(obj(&s, id).shapes.is_some(), "the edit is found again");
    let after = placed_rings(&s, id);
    let twin_after = placed_rings(&s, twin);
    for r in 0..after.len() {
        let moves = |a: &[Point], b: &[Point]| -> Vec<kurbo::Vec2> {
            a.iter().zip(b).map(|(p, q)| *q - *p).collect()
        };
        let (ours, theirs) = (
            moves(&edited[r], &after[r]),
            moves(&twin_before[r], &twin_after[r]),
        );
        assert_eq!(ours.len(), theirs.len(), "ring {r}");
        for (a, b) in ours.iter().zip(&theirs) {
            assert!((*a - *b).hypot() <= 1e-9, "ring {r}: {a:?} != {b:?}");
            assert!(
                b.hypot() <= 1e-5,
                "ring {r}: the reload moves the twin by {b:?}"
            );
        }
    }
}

#[test]
fn a_command_that_changes_nothing_writes_nothing() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    put_edit(
        &mut s,
        id,
        BELLY,
        Affine::translate((0.0, -2.0)).as_coeffs(),
        false,
    );
    let geometry = obj(&s, id).geometry.clone();
    let undo = s.doc().undo.undo_len();

    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [id], "visible": true }),
    );

    assert!(Arc::ptr_eq(&obj(&s, id).geometry, &geometry));
    assert_eq!(s.doc().undo.undo_len(), undo);
}

#[test]
fn edits_on_a_mirrored_and_a_two_by_one_object_land_where_asked() {
    let d = dirs();
    let mut s = session(&d);
    let mirrored = import_svg(&mut s, "mirrored", DONKEY);
    run(
        &mut s,
        "object.mirror",
        json!({ "ids": [mirrored], "axis": "horizontal" }),
    );
    let wide = import_svg(&mut s, "wide", DONKEY);
    s.doc_mut()
        .document
        .get_mut(ObjectId(wide))
        .unwrap()
        .transform
        .scale_x = 2.0;
    assert!(obj(&s, mirrored).transform.mirror);

    for id in [mirrored, wide] {
        let before = placed_rings(&s, id);
        let p = placement(&s, id);
        let edit = p.inverse() * Affine::translate((0.0, -2.0)) * p;
        put_edit(&mut s, id, BELLY, edit.as_coeffs(), false);
        let after = placed_rings(&s, id);
        others_stay(&before, &after, BELLY_RING);
        assert_points(
            &after[BELLY_RING],
            &shifted(&before[BELLY_RING], 0.0, -2.0),
            &format!("belly of {id}"),
        );
    }
}

#[test]
fn a_reset_is_said_in_the_reply_and_leaves_no_trace() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let base = obj(&s, id).geometry.clone();
    let bounds = obj(&s, id).local_bounds;
    let nowhere = RingKey {
        hole: false,
        closed: true,
        centre_mm: [500.0, 500.0],
        size_mm: [3.0, 3.0],
        measure: 9.0,
    };
    s.doc_mut().document.get_mut(ObjectId(id)).unwrap().shapes = Some(ShapeEdits {
        edits: vec![ShapeEdit {
            ring: nowhere,
            affine: Affine::translate((1.0, 0.0)).as_coeffs(),
            hidden: false,
        }],
        basis: Default::default(),
    });

    let r = run(
        &mut s,
        "object.rename",
        json!({ "id": id, "name": "donkey" }),
    );

    assert_eq!(
        r["shape_edits_reset"],
        json!([{ "id": id, "reset": 1, "kept": 0 }]),
        "{r}"
    );
    let o = obj(&s, id);
    assert!(o.shapes.is_none());
    assert!(Arc::ptr_eq(&o.geometry, &base));
    assert_eq!(o.local_bounds, bounds);

    // The next command has nothing to say.
    let r = run(
        &mut s,
        "object.rename",
        json!({ "id": id, "name": "donkey" }),
    );
    assert!(r.get("shape_edits_reset").is_none(), "{r}");
}

#[test]
fn follow_never_writes_a_source() {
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
    let outline_before = obj(&s, outline).geometry.clone();
    let body = ShapeRef {
        shape: 1,
        hole: None,
    };

    put_edit(
        &mut s,
        id,
        body,
        Affine::translate((5.0, 0.0)).as_coeffs(),
        false,
    );

    let o = obj(&s, id);
    let built = o.shapes.as_ref().unwrap().basis.0.as_ref().unwrap();
    assert!(Arc::ptr_eq(&o.geometry, &built.written));
    assert!(!Arc::ptr_eq(&o.geometry, &built.base));
    assert!(
        !Arc::ptr_eq(&obj(&s, outline).geometry, &outline_before),
        "the outline is built again from the edited shapes"
    );
}

#[test]
fn linked_members_share_one_edited_arc() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let r = run(
        &mut s,
        "object.copies",
        json!({ "id": id, "count": 2, "linked": true }),
    );
    let mut ids = vec![id];
    ids.extend(
        r["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap()),
    );
    assert_eq!(ids.len(), 3);
    let base = obj(&s, id).geometry.clone();

    put_edit(
        &mut s,
        ids[1],
        BELLY,
        Affine::translate((0.0, -2.0)).as_coeffs(),
        false,
    );

    let lead = obj(&s, ids[1]);
    assert!(!Arc::ptr_eq(&lead.geometry, &base));
    for &m in &ids {
        let o = obj(&s, m);
        assert!(Arc::ptr_eq(&o.geometry, &lead.geometry), "member {m}");
        assert_eq!(o.shapes, lead.shapes, "member {m}");
    }
}
