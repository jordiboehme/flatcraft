//! Projections: a live copy of an object in another step. It follows its
//! original's shape and place, and keeps its own name, Keep, cut settings,
//! shape edits and, for a text, its own "Draw as".

use crate::common;

use std::sync::Arc;

use common::{dirs, put_edit, run, session, text_session};
use flatcraft_core::document::{KeepMode, Object, ObjectId, StepId};
use flatcraft_core::shapes::ShapeRef;
use flatcraft_engine::offset::links::object_is_cut;
use flatcraft_engine::session::{CommandError, Origin, Session};
use kurbo::Shape;
use serde_json::{Value, json};

const ARRANGED: &str =
    "A projection follows its original's place, so it cannot be arranged. Detach it first.";

/// A filled `w` x `h` square named `name` with its top-left at `x`, `y`.
fn rect(s: &mut Session, name: &str, x: f64, y: f64, w: f64, h: f64) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}"><path d="M 0 0 H {w} V {h} H 0 Z"/></svg>"#,
    );
    let id = run(s, "object.import_svg", json!({ "svg": svg, "name": name }))["id"]
        .as_u64()
        .unwrap();
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": y }),
    );
    id
}

/// Adds a step after the active one and returns its id.
fn add_step(s: &mut Session) -> u64 {
    run(s, "steps.add", json!({}))["id"].as_u64().unwrap()
}

fn make_active(s: &mut Session, id: u64) {
    run(s, "steps.show", json!({ "id": id, "active": true }));
}

/// Projects `ids` into `step`; the projections.
fn project(s: &mut Session, ids: &[u64], step: u64) -> Vec<u64> {
    run(s, "object.project", json!({ "ids": ids, "step": step }))["projections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect()
}

fn obj(s: &Session, id: u64) -> &Object {
    s.doc().document.get(ObjectId(id)).unwrap()
}

fn source_of(s: &Session, id: u64) -> Option<u64> {
    obj(s, id).projection.map(|p| p.source.0)
}

/// The refusal text of `id`; panics when it runs or fails otherwise.
fn refused(s: &mut Session, id: &str, params: Value) -> String {
    match s.execute(id, params, Origin::User) {
        Ok(v) => panic!("{id} was not refused: {v}"),
        Err(CommandError::Refused(why)) => why,
        Err(e) => panic!("{id}: not a refusal: {e:?}"),
    }
}

/// The ids of a reply list.
fn ids(v: &Value) -> Vec<u64> {
    v.as_array()
        .unwrap_or_else(|| panic!("not a list: {v}"))
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect()
}

/// Saves the active document and opens it again; the project file's
/// checks must take it.
fn save_and_open(s: &mut Session, d: &common::Dirs) {
    let path = d.out.path().join("projections.flatcraft");
    run(s, "project.save", json!({ "path": path }));
    run(s, "project.open", json!({ "path": path }));
}

/// A session with a rect "Art" in step 1 and a second step, which is
/// active; returns (art, step 2).
fn two_steps(s: &mut Session) -> (u64, u64) {
    let a = rect(s, "Art", 20.0, 30.0, 40.0, 20.0);
    let two = add_step(s);
    make_active(s, two);
    (a, two)
}

/// The placed box of object `id`.
fn placed_box(s: &Session, id: u64) -> kurbo::Rect {
    let o = obj(s, id);
    let a = o.transform.affine(o.local_bounds);
    let mut b: Option<kurbo::Rect> = None;
    for p in o.geometry.iter() {
        let r = (a * p.path.clone()).bounding_box();
        b = Some(b.map_or(r, |b| b.union(r)));
    }
    b.unwrap()
}

fn close(a: kurbo::Rect, b: kurbo::Rect) -> bool {
    [a.x0 - b.x0, a.y0 - b.y0, a.x1 - b.x1, a.y1 - b.y1]
        .iter()
        .all(|d| d.abs() < 1e-6)
}

#[test]
fn project_puts_a_live_copy_in_the_other_step() {
    let d = dirs();
    let mut s = session(&d);
    let (a, two) = two_steps(&mut s);
    let undo = s.doc().undo.undo_len();
    let p = project(&mut s, &[a], two);
    assert_eq!(p.len(), 1);
    let p = p[0];
    assert_ne!(p, a);
    assert_eq!(s.doc().undo.undo_len(), undo + 1, "one undo step");
    assert_eq!(obj(&s, p).step, StepId(two as u32));
    assert_eq!(obj(&s, a).step, StepId(1));
    assert_eq!(source_of(&s, p), Some(a));
    assert_eq!(obj(&s, p).name, "Art");
    assert!(Arc::ptr_eq(&obj(&s, p).geometry, &obj(&s, a).geometry));
    assert_eq!(obj(&s, p).transform, obj(&s, a).transform);
    assert_eq!(obj(&s, p).link_group, None);
    let st = run(&mut s, "document.state", json!({}));
    let row = st["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == p)
        .unwrap()
        .clone();
    assert_eq!(row["projection"], json!(a));
    assert_eq!(row["step"], json!(two));
    assert_eq!(
        s.doc().selection.iter().map(|i| i.0).collect::<Vec<_>>(),
        vec![p],
        "the projection is selected"
    );
    save_and_open(&mut s, &d);
    assert_eq!(source_of(&s, p), Some(a), "a projection is saved");
    assert_eq!(obj(&s, p).transform, obj(&s, a).transform);
}

#[test]
fn a_command_that_changes_nothing_records_no_step() {
    let d = dirs();
    let mut s = session(&d);
    let (a, two) = two_steps(&mut s);
    let p = project(&mut s, &[a], two)[0];
    let undo = s.doc().undo.undo_len();
    run(&mut s, "object.rename", json!({ "id": p, "name": "Art" }));
    run(&mut s, "object.move", json!({ "ids": [p], "dx_mm": 0.0 }));
    assert_eq!(s.doc().undo.undo_len(), undo, "nothing changed");
    save_and_open(&mut s, &d);
    let undo = s.doc().undo.undo_len();
    run(&mut s, "object.rename", json!({ "id": p, "name": "Art" }));
    assert_eq!(
        s.doc().undo.undo_len(),
        undo,
        "nothing to catch up after open"
    );
}

#[test]
fn moving_the_source_moves_the_projection() {
    let d = dirs();
    let mut s = session(&d);
    let (a, two) = two_steps(&mut s);
    let p = project(&mut s, &[a], two)[0];
    run(
        &mut s,
        "object.move",
        json!({ "ids": [a], "dx_mm": 10.0, "dy_mm": 5.0 }),
    );
    assert_eq!(obj(&s, p).transform, obj(&s, a).transform);
    let b = placed_box(&s, p);
    assert!(
        (b.x0 - 30.0).abs() < 1e-6 && (b.y0 - 35.0).abs() < 1e-6,
        "{b:?}"
    );
}

#[test]
fn moving_the_projection_moves_the_source() {
    let d = dirs();
    let mut s = session(&d);
    let (a, two) = two_steps(&mut s);
    let p = project(&mut s, &[a], two)[0];
    run(
        &mut s,
        "object.move",
        json!({ "ids": [p], "dx_mm": -5.0, "dy_mm": 10.0 }),
    );
    let b = placed_box(&s, a);
    assert!(
        (b.x0 - 15.0).abs() < 1e-6 && (b.y0 - 40.0).abs() < 1e-6,
        "{b:?}"
    );
    assert_eq!(obj(&s, p).transform, obj(&s, a).transform);
    // An absolute move of the projection too.
    run(
        &mut s,
        "object.move",
        json!({ "ids": [p], "x_mm": 50.0, "y_mm": 60.0 }),
    );
    let b = placed_box(&s, a);
    assert!(
        (b.x0 - 50.0).abs() < 1e-6 && (b.y0 - 60.0).abs() < 1e-6,
        "{b:?}"
    );
}

#[test]
fn undo_of_a_projection_drag_restores_both() {
    let d = dirs();
    let mut s = session(&d);
    let (a, two) = two_steps(&mut s);
    let p = project(&mut s, &[a], two)[0];
    let (ta, tp) = (obj(&s, a).transform, obj(&s, p).transform);
    for _ in 0..3 {
        run(
            &mut s,
            "object.move",
            json!({ "ids": [p], "dx_mm": 2.0, "coalesce_key": "drag" }),
        );
    }
    assert_ne!(obj(&s, a).transform, ta);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(obj(&s, a).transform, ta);
    assert_eq!(obj(&s, p).transform, tp);
    assert_eq!(source_of(&s, p), Some(a));
}

#[test]
fn resizing_and_turning_a_projection_changes_the_source() {
    let d = dirs();
    let mut s = session(&d);
    let (a, two) = two_steps(&mut s);
    let p = project(&mut s, &[a], two)[0];
    run(&mut s, "object.scale", json!({ "ids": [p], "factor": 2.0 }));
    assert!((obj(&s, a).transform.scale_x - 2.0).abs() < 1e-9);
    assert_eq!(obj(&s, p).transform, obj(&s, a).transform);
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [p], "degrees": 30.0 }),
    );
    assert!((obj(&s, a).transform.rotation_deg - 30.0).abs() < 1e-9);
    run(
        &mut s,
        "object.mirror",
        json!({ "ids": [p], "axis": "horizontal" }),
    );
    assert_eq!(obj(&s, p).transform, obj(&s, a).transform);
    assert!(obj(&s, a).transform.mirror);
}

#[test]
fn own_keep_and_cut_switch_stay_own() {
    let d = dirs();
    let mut s = session(&d);
    let (a, two) = two_steps(&mut s);
    let p = project(&mut s, &[a], two)[0];
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [p], "keep": "stencil" }),
    );
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [p], "cut": false }),
    );
    run(
        &mut s,
        "object.rename",
        json!({ "id": p, "name": "Border" }),
    );
    run(&mut s, "object.move", json!({ "ids": [a], "dx_mm": 3.0 }));
    assert_eq!(obj(&s, a).keep, KeepMode::Pieces);
    assert!(obj(&s, a).cut_enabled);
    assert_eq!(obj(&s, a).name, "Art");
    assert_eq!(obj(&s, p).keep, KeepMode::Stencil);
    assert!(!obj(&s, p).cut_enabled);
    assert_eq!(obj(&s, p).name, "Border");
    assert_eq!(obj(&s, p).transform, obj(&s, a).transform);
}

#[test]
fn own_shape_edits_survive_a_source_move() {
    let d = dirs();
    let mut s = session(&d);
    let a = common::import_svg(&mut s, "Donkey", common::DONKEY);
    let two = add_step(&mut s);
    make_active(&mut s, two);
    let p = project(&mut s, &[a], two)[0];
    // The projection hides its belly hole.
    let belly = ShapeRef {
        shape: 1,
        hole: Some(2),
    };
    put_edit(&mut s, p, belly, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], true);
    assert!(obj(&s, p).shapes.is_some());
    assert!(obj(&s, a).shapes.is_none(), "the original keeps its shapes");
    let rings = |s: &Session, id| common::placed_rings(s, id);
    let hidden = |r: &Vec<Vec<kurbo::Point>>| r.iter().filter(|r| r.is_empty()).count();
    assert_eq!(hidden(&rings(&s, p)), 1);
    run(
        &mut s,
        "object.move",
        json!({ "ids": [a], "dx_mm": 7.0, "dy_mm": 3.0 }),
    );
    assert!(obj(&s, p).shapes.is_some(), "the edit stays");
    let (ra, rp) = (rings(&s, a), rings(&s, p));
    assert_eq!(hidden(&rp), 1);
    for (x, y) in ra.iter().zip(&rp) {
        if y.is_empty() {
            continue;
        }
        for (u, v) in x.iter().zip(y) {
            assert!(
                (*u - *v).hypot() < 1e-6,
                "the projection lies on its original"
            );
        }
    }
    // An edit of the original reaches the projection, which keeps its own.
    let island = ShapeRef {
        shape: 2,
        hole: None,
    };
    put_edit(&mut s, a, island, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], true);
    assert_eq!(hidden(&rings(&s, a)), 1);
    assert!(obj(&s, p).shapes.is_some());
    assert_eq!(
        obj(&s, a).geometry.len(),
        4,
        "the original hides its island"
    );
    assert_eq!(
        obj(&s, p).geometry.len(),
        3,
        "the island is gone in the projection too, and so is its belly"
    );
    save_and_open(&mut s, &d);
    assert!(obj(&s, p).shapes.is_some());
    assert_eq!(source_of(&s, p), Some(a));
}

#[test]
fn text_projection_keeps_its_own_draw_as() {
    let d = dirs();
    let mut s = text_session(&d);
    let a = run(
        &mut s,
        "object.text",
        json!({ "text": "Hi", "at": { "x": 20.0, "y": 30.0 }, "draw": "outline" }),
    )["id"]
        .as_u64()
        .unwrap();
    let two = add_step(&mut s);
    make_active(&mut s, two);
    let p = project(&mut s, &[a], two)[0];
    let draw = |s: &Session, id| obj(s, id).text.as_ref().unwrap().draw;
    use flatcraft_core::text::Draw;
    assert_eq!(draw(&s, p), Draw::Outline);
    run(
        &mut s,
        "object.set_text",
        json!({ "id": p, "draw": "centre_line" }),
    );
    assert_eq!(draw(&s, p), Draw::CentreLine);
    assert_eq!(draw(&s, a), Draw::Outline, "the original keeps its own");
    assert!(!Arc::ptr_eq(&obj(&s, p).geometry, &obj(&s, a).geometry));
    let anchor = |s: &Session, id| flatcraft_engine::text::anchor_on_mat(obj(s, id));
    assert!((anchor(&s, p) - anchor(&s, a)).hypot() < 1e-6);
    // New words on the original: the projection follows, in its own draw.
    run(&mut s, "object.set_text", json!({ "id": a, "text": "Ho" }));
    assert_eq!(obj(&s, p).text.as_ref().unwrap().string, "Ho");
    assert_eq!(draw(&s, p), Draw::CentreLine);
    // Words given to the projection go to its original.
    run(&mut s, "object.set_text", json!({ "id": p, "text": "Hu" }));
    assert_eq!(obj(&s, a).text.as_ref().unwrap().string, "Hu");
    assert_eq!(obj(&s, p).text.as_ref().unwrap().string, "Hu");
    assert_eq!(draw(&s, p), Draw::CentreLine);
    run(&mut s, "object.move", json!({ "ids": [a], "dx_mm": 5.0 }));
    assert!((anchor(&s, p) - anchor(&s, a)).hypot() < 1e-6);
    let undo = s.doc().undo.undo_len();
    run(&mut s, "object.rename", json!({ "id": p, "name": "Hu" }));
    run(&mut s, "object.rename", json!({ "id": p, "name": "Hu" }));
    assert_eq!(s.doc().undo.undo_len(), undo + 1, "no step for nothing");
}

#[test]
fn projecting_into_the_same_step_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    let (a, _) = two_steps(&mut s);
    let why = refused(&mut s, "object.project", json!({ "ids": [a], "step": 1 }));
    assert_eq!(why, "'Art' is already in Step 1.");
}

#[test]
fn projecting_a_projection_projects_its_source() {
    let d = dirs();
    let mut s = session(&d);
    let (a, two) = two_steps(&mut s);
    let three = add_step(&mut s);
    let p2 = project(&mut s, &[a], two)[0];
    let p3 = project(&mut s, &[p2], three)[0];
    assert_eq!(source_of(&s, p3), Some(a), "no chains");
    assert_eq!(obj(&s, p3).step, StepId(three as u32));
    // Back into the original's step: that is where the original is.
    let why = refused(&mut s, "object.project", json!({ "ids": [p2], "step": 1 }));
    assert_eq!(why, "'Art' is already in Step 1.");
}

#[test]
fn projecting_twice_returns_the_existing_one() {
    let d = dirs();
    let mut s = session(&d);
    let (a, two) = two_steps(&mut s);
    let p = project(&mut s, &[a], two)[0];
    run(&mut s, "object.select", json!({ "ids": [a] }));
    let n = s.doc().document.objects.len();
    let again = project(&mut s, &[a], two);
    assert_eq!(again, vec![p]);
    assert_eq!(s.doc().document.objects.len(), n, "not doubled");
    assert_eq!(
        s.doc().selection.iter().map(|i| i.0).collect::<Vec<_>>(),
        vec![p],
        "the existing projection is selected"
    );
}

#[test]
fn deleting_the_source_turns_projections_plain() {
    let d = dirs();
    let mut s = session(&d);
    let (a, two) = two_steps(&mut s);
    let three = add_step(&mut s);
    let p2 = project(&mut s, &[a], two)[0];
    let p3 = project(&mut s, &[a], three)[0];
    let t = obj(&s, p2).transform;
    let reply = run(&mut s, "object.delete", json!({ "ids": [a] }));
    let mut plain = ids(&reply["became_plain"]);
    plain.sort();
    assert_eq!(plain, vec![p2, p3]);
    assert_eq!(source_of(&s, p2), None);
    assert_eq!(source_of(&s, p3), None);
    assert_eq!(obj(&s, p2).transform, t, "it stays where it was");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(source_of(&s, p2), Some(a), "undo links it again");
    run(&mut s, "edit.redo", json!({}));
    save_and_open(&mut s, &d);
    assert_eq!(source_of(&s, p2), None);
}

#[test]
fn removing_a_step_turns_projections_of_its_objects_plain() {
    let d = dirs();
    let mut s = session(&d);
    let (a, two) = two_steps(&mut s);
    let p = project(&mut s, &[a], two)[0];
    let reply = run(
        &mut s,
        "steps.remove",
        json!({ "id": 1, "objects": "delete" }),
    );
    assert_eq!(ids(&reply["became_plain"]), vec![p]);
    assert_eq!(source_of(&s, p), None);
    save_and_open(&mut s, &d);
    assert!(s.doc().document.get(ObjectId(a)).is_none());
    assert_eq!(source_of(&s, p), None);
    // Moved into the step of its projection: that one turns plain too.
    let mut s = session(&d);
    let (a, two) = two_steps(&mut s);
    let p = project(&mut s, &[a], two)[0];
    let reply = run(&mut s, "steps.remove", json!({ "id": two }));
    assert_eq!(ids(&reply["became_plain"]), vec![p]);
    save_and_open(&mut s, &d);
}

#[test]
fn moving_the_source_into_the_projections_step_turns_it_plain() {
    let d = dirs();
    let mut s = session(&d);
    let (a, two) = two_steps(&mut s);
    let p = project(&mut s, &[a], two)[0];
    let reply = run(
        &mut s,
        "object.set_step",
        json!({ "ids": [a], "step": two }),
    );
    assert_eq!(ids(&reply["became_plain"]), vec![p]);
    assert_eq!(source_of(&s, p), None);
    assert_eq!(obj(&s, a).step, StepId(two as u32));
    save_and_open(&mut s, &d);
    // And the projection moved into its original's step.
    let mut s = session(&d);
    let (a, two) = two_steps(&mut s);
    let p = project(&mut s, &[a], two)[0];
    let reply = run(&mut s, "object.set_step", json!({ "ids": [p], "step": 1 }));
    assert_eq!(ids(&reply["became_plain"]), vec![p]);
    save_and_open(&mut s, &d);
}

#[test]
fn duplicate_of_a_projection_is_plain() {
    let d = dirs();
    let mut s = session(&d);
    let (a, two) = two_steps(&mut s);
    let p = project(&mut s, &[a], two)[0];
    let copy = ids(&run(
        &mut s,
        "object.duplicate",
        json!({ "ids": [p], "offset_mm": [10.0, 0.0] }),
    )["ids"])[0];
    assert_eq!(source_of(&s, copy), None);
    assert_eq!(obj(&s, copy).step, StepId(two as u32));
    let b = placed_box(&s, copy);
    assert!(
        (b.x0 - 30.0).abs() < 1e-6,
        "the copy is where it was put: {b:?}"
    );
    run(&mut s, "object.move", json!({ "ids": [a], "dx_mm": 50.0 }));
    assert!(
        (placed_box(&s, copy).x0 - 30.0).abs() < 1e-6,
        "it does not follow"
    );
    // Duplicating the original copies none of its projections.
    let n = s.doc().document.objects.len();
    run(&mut s, "object.duplicate", json!({ "ids": [a] }));
    assert_eq!(s.doc().document.objects.len(), n + 1);
    let projections = s
        .doc()
        .document
        .objects
        .iter()
        .filter(|o| o.projection.is_some())
        .count();
    assert_eq!(projections, 1);
    // A linked copy of a projection is plain too.
    let linked = ids(&run(&mut s, "object.copies", json!({ "id": p, "count": 2 }))["ids"]);
    for c in &linked {
        if *c != p {
            assert_eq!(source_of(&s, *c), None);
        }
    }
    assert_eq!(source_of(&s, p), Some(a));
    assert_eq!(
        obj(&s, p).link_group,
        None,
        "a projection is no linked copy"
    );
    run(&mut s, "object.scale", json!({ "ids": [a], "factor": 2.0 }));
    assert_eq!(obj(&s, p).transform, obj(&s, a).transform);
    for c in &linked {
        if *c != p {
            assert!((obj(&s, *c).transform.scale_x - 1.0).abs() < 1e-9);
        }
    }
}

#[test]
fn paste_of_a_projection_is_plain() {
    let d = dirs();
    let mut s = session(&d);
    let (a, two) = two_steps(&mut s);
    let p = project(&mut s, &[a], two)[0];
    run(&mut s, "object.copy", json!({ "ids": [p] }));
    let new = ids(&run(&mut s, "object.paste", json!({}))["objects"]);
    assert_eq!(new.len(), 1);
    assert_eq!(source_of(&s, new[0]), None);
    assert!(s.doc().document.get(ObjectId(new[0])).is_some());
    // Into another step: still plain, never a second projection.
    make_active(&mut s, 1);
    let new = ids(&run(&mut s, "object.paste", json!({}))["objects"]);
    assert_eq!(source_of(&s, new[0]), None);
    save_and_open(&mut s, &d);
}

#[test]
fn projected_group_follows_added_and_removed_members() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "A", 10.0, 10.0, 10.0, 10.0);
    let b = rect(&mut s, "B", 30.0, 10.0, 10.0, 10.0);
    let c = rect(&mut s, "C", 50.0, 10.0, 10.0, 10.0);
    let g = run(&mut s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    let two = add_step(&mut s);
    let pg = project(&mut s, &[g], two);
    assert_eq!(pg.len(), 1);
    let pg = pg[0];
    let doc = &s.doc().document;
    let node = doc.group_node(ObjectId(pg)).expect("a projected group");
    assert_eq!(node.projection.map(|p| p.source.0), Some(g));
    let members = |s: &Session| -> Vec<u64> {
        let doc = &s.doc().document;
        let mut v: Vec<u64> = doc
            .objects
            .iter()
            .filter(|o| o.parent == Some(ObjectId(pg)))
            .map(|o| o.projection.expect("members are projections").source.0)
            .collect();
        v.sort();
        v
    };
    assert_eq!(members(&s), vec![a, b]);
    run(
        &mut s,
        "object.move_to_group",
        json!({ "ids": [c], "group_id": g }),
    );
    assert_eq!(members(&s), vec![a, b, c], "a new member gets a projection");
    let n = s.doc().document.objects.len();
    run(&mut s, "object.delete", json!({ "ids": [b] }));
    assert_eq!(
        members(&s),
        vec![a, c],
        "a deleted member's projection goes"
    );
    assert_eq!(s.doc().document.objects.len(), n - 2);
    // Moving the projected group moves the original group.
    let before = placed_box(&s, a);
    run(&mut s, "object.move", json!({ "ids": [pg], "dx_mm": 4.0 }));
    assert!((placed_box(&s, a).x0 - before.x0 - 4.0).abs() < 1e-6);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(members(&s), vec![a, b, c], "undo brings it back");
    // Turning the projected group turns the original group.
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [pg], "degrees": 30.0 }),
    );
    let angle = |s: &Session, g: u64| {
        s.doc()
            .document
            .group_node(ObjectId(g))
            .unwrap()
            .rotation_deg
    };
    assert!((angle(&s, g) - 30.0).abs() < 1e-9, "{}", angle(&s, g));
    assert_eq!(angle(&s, pg), angle(&s, g));
    save_and_open(&mut s, &d);
    assert_eq!(members(&s), vec![a, b, c]);
    let node = s.doc().document.group_node(ObjectId(pg)).unwrap();
    assert_eq!(node.projection.map(|p| p.source.0), Some(g));
}

#[test]
fn deleting_the_source_group_turns_the_projected_group_plain() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "A", 10.0, 10.0, 10.0, 10.0);
    let b = rect(&mut s, "B", 30.0, 10.0, 10.0, 10.0);
    let g = run(&mut s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    let two = add_step(&mut s);
    let pg = project(&mut s, &[g], two)[0];
    let reply = run(&mut s, "object.delete", json!({ "ids": [g] }));
    assert_eq!(ids(&reply["became_plain"]).len(), 2);
    let node = s.doc().document.group_node(ObjectId(pg)).expect("it stays");
    assert_eq!(node.projection, None);
    save_and_open(&mut s, &d);
}

#[test]
fn ungrouping_the_source_leaves_linked_member_projections() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "A", 10.0, 10.0, 10.0, 10.0);
    let b = rect(&mut s, "B", 30.0, 10.0, 10.0, 10.0);
    let g = run(&mut s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    let two = add_step(&mut s);
    let pg = project(&mut s, &[g], two)[0];
    run(&mut s, "object.ungroup", json!({ "ids": [g] }));
    let doc = &s.doc().document;
    let node = doc.group_node(ObjectId(pg)).expect("the group stays");
    assert_eq!(node.projection, None, "a plain group now");
    let sources: Vec<Option<u64>> = doc
        .objects
        .iter()
        .filter(|o| o.parent == Some(ObjectId(pg)))
        .map(|o| o.projection.map(|p| p.source.0))
        .collect();
    assert_eq!(sources, vec![Some(a), Some(b)], "linked one by one");
    run(&mut s, "object.move", json!({ "ids": [a], "dx_mm": 5.0 }));
    let pa = s
        .doc()
        .document
        .objects
        .iter()
        .find(|o| o.projection.is_some_and(|p| p.source.0 == a))
        .unwrap()
        .id
        .0;
    assert_eq!(obj(&s, pa).transform, obj(&s, a).transform);
    save_and_open(&mut s, &d);
}

#[test]
fn a_projection_cannot_join_an_auto_arrange_group() {
    let d = dirs();
    let mut s = session(&d);
    let (a, two) = two_steps(&mut s);
    let p = project(&mut s, &[a], two)[0];
    let r = rect(&mut s, "Other", 100.0, 100.0, 10.0, 10.0);
    let why = refused(&mut s, "group.auto_arrange", json!({ "ids": [p, r] }));
    assert_eq!(why, ARRANGED);
    let why = refused(
        &mut s,
        "group.auto_copy",
        json!({ "id": p, "frame": { "x": 0.0, "y": 0.0, "w": 200.0, "h": 200.0 }, "count": 2 }),
    );
    assert_eq!(why, ARRANGED);
    let r2 = rect(&mut s, "Other 2", 130.0, 100.0, 10.0, 10.0);
    let g = run(&mut s, "group.auto_arrange", json!({ "ids": [r, r2] }))["group_id"]
        .as_u64()
        .unwrap();
    let why = refused(
        &mut s,
        "object.move_to_group",
        json!({ "ids": [p], "group_id": g }),
    );
    assert_eq!(why, ARRANGED);
    assert_eq!(source_of(&s, p), Some(a));
    assert_eq!(obj(&s, p).parent, None);
}

#[test]
fn offset_of_a_projection_greys_it_and_cuts_the_border() {
    let d = dirs();
    let mut s = session(&d);
    let (a, two) = two_steps(&mut s);
    let p = project(&mut s, &[a], two)[0];
    let border = run(
        &mut s,
        "object.offset",
        json!({ "ids": [p], "distance_mm": 3.0 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    assert_eq!(obj(&s, border).step, StepId(two as u32));
    let doc = &s.doc().document;
    assert!(object_is_cut(doc, obj(&s, a)), "step 1 cuts the art");
    assert!(!object_is_cut(doc, obj(&s, p)), "the projection is greyed");
    assert!(
        object_is_cut(doc, obj(&s, border)),
        "step 2 cuts the border"
    );
    let b = placed_box(&s, border);
    assert!(
        (b.x0 - 17.0).abs() < 1e-3 && (b.y0 - 27.0).abs() < 1e-3,
        "{b:?}"
    );
    // The border follows the art in step 1.
    run(&mut s, "object.move", json!({ "ids": [a], "dx_mm": 10.0 }));
    let b = placed_box(&s, border);
    assert!((b.x0 - 27.0).abs() < 1e-3, "{b:?}");
    // A move of the border reaches the art.
    run(
        &mut s,
        "object.move",
        json!({ "ids": [border], "dy_mm": 5.0 }),
    );
    assert!((placed_box(&s, a).y0 - 35.0).abs() < 1e-6);
    assert!((placed_box(&s, border).y0 - 32.0).abs() < 1e-3);
    save_and_open(&mut s, &d);
}

#[test]
fn a_projection_of_an_outline_follows_its_art() {
    let d = dirs();
    let mut s = session(&d);
    let (a, two) = two_steps(&mut s);
    make_active(&mut s, 1);
    let outline = run(
        &mut s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 2.0 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    let p = project(&mut s, &[outline], two)[0];
    run(&mut s, "object.move", json!({ "ids": [a], "dx_mm": 10.0 }));
    assert!(Arc::ptr_eq(
        &obj(&s, p).geometry,
        &obj(&s, outline).geometry
    ));
    assert!(close(placed_box(&s, p), placed_box(&s, outline)));
    // Turned plain, it stays where it is.
    let b = placed_box(&s, p);
    run(&mut s, "object.delete", json!({ "ids": [outline] }));
    assert_eq!(source_of(&s, p), None);
    assert!(close(placed_box(&s, p), b), "{:?} {b:?}", placed_box(&s, p));
    save_and_open(&mut s, &d);
    // Read back from its saved outline, to the precision the file keeps.
    let now = placed_box(&s, p);
    let near = [now.x0 - b.x0, now.y0 - b.y0, now.x1 - b.x1, now.y1 - b.y1]
        .iter()
        .all(|d| d.abs() < 1e-4);
    assert!(near, "{now:?} {b:?}");
}

#[test]
fn detach_makes_it_plain() {
    let d = dirs();
    let mut s = session(&d);
    let (a, two) = two_steps(&mut s);
    let p = project(&mut s, &[a], two)[0];
    let reply = run(&mut s, "object.detach", json!({ "ids": [p] }));
    assert_eq!(ids(&reply["detached"]), vec![p]);
    assert_eq!(source_of(&s, p), None);
    let b = placed_box(&s, p);
    run(&mut s, "object.move", json!({ "ids": [a], "dx_mm": 10.0 }));
    assert!(close(placed_box(&s, p), b), "it no longer follows");
    let why = match s.execute("object.detach", json!({ "ids": [a] }), Origin::User) {
        Ok(v) => panic!("not refused: {v}"),
        Err(e) => e.to_string(),
    };
    assert!(why.contains("projection"), "{why}");
}

#[test]
fn an_outline_of_a_projection_of_an_outline_follows_in_one_command() {
    let d = dirs();
    let mut s = session(&d);
    let (a, two) = two_steps(&mut s);
    make_active(&mut s, 1);
    let o1 = run(
        &mut s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 2.0 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    let p = project(&mut s, &[o1], two)[0];
    make_active(&mut s, two);
    let o2 = run(
        &mut s,
        "object.offset",
        json!({ "ids": [p], "distance_mm": 3.0 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    let b2 = placed_box(&s, o2);
    run(&mut s, "object.move", json!({ "ids": [a], "dx_mm": 10.0 }));
    assert!((placed_box(&s, p).x0 - 28.0).abs() < 1e-3);
    let now = placed_box(&s, o2);
    assert!((now.x0 - b2.x0 - 10.0).abs() < 1e-3, "{now:?} {b2:?}");
    assert!((now.x1 - b2.x1 - 10.0).abs() < 1e-3, "{now:?} {b2:?}");
    // Nothing is left to catch up in a later command.
    let undo = s.doc().undo.undo_len();
    run(&mut s, "object.rename", json!({ "id": p, "name": "P" }));
    run(&mut s, "object.rename", json!({ "id": p, "name": "P" }));
    assert_eq!(s.doc().undo.undo_len(), undo + 1, "only the rename");
    save_and_open(&mut s, &d);
    let undo = s.doc().undo.undo_len();
    run(&mut s, "object.rename", json!({ "id": p, "name": "P" }));
    assert_eq!(
        s.doc().undo.undo_len(),
        undo,
        "nothing to catch up after open"
    );
    // Read back from the saved outline, to the precision the file keeps.
    let b = placed_box(&s, o2);
    assert!((b.x0 - now.x0).abs() < 1e-3, "{b:?} {now:?}");
}

#[test]
fn a_projection_follows_new_settings() {
    let d = dirs();
    let mut s = session(&d);
    let star = run(
        &mut s,
        "object.add_basic_shape",
        json!({ "kind": "star", "center_mm": [60, 60] }),
    )["id"]
        .as_u64()
        .unwrap();
    let two = add_step(&mut s);
    let p = project(&mut s, &[star], two)[0];
    run(
        &mut s,
        "object.set_basic_shape",
        json!({ "id": star, "settings": { "points": 7 } }),
    );
    let points = |o: &Object| match o.basic_shape {
        Some(flatcraft_core::basic_shape::BasicShape::Star { points, .. }) => points,
        ref other => panic!("not a star: {other:?}"),
    };
    assert_eq!(points(obj(&s, star)), 7);
    assert_eq!(points(obj(&s, p)), 7);
    assert!(Arc::ptr_eq(&obj(&s, p).geometry, &obj(&s, star).geometry));
    // Open builds the projection's original again; the projection shares it.
    save_and_open(&mut s, &d);
    assert_eq!(points(obj(&s, p)), 7);
    assert!(Arc::ptr_eq(&obj(&s, p).geometry, &obj(&s, star).geometry));
}

/// Handwriting with these words, each line one stroke.
fn written(words: &[&str]) -> flatcraft_core::handwriting::Handwriting {
    flatcraft_core::handwriting::Handwriting {
        lines: words
            .iter()
            .map(|w| flatcraft_core::handwriting::Line {
                words: (*w).into(),
                strokes: 1,
                model: "made-up".into(),
                hard_to_read: false,
            })
            .collect(),
        size_mm: 8.0,
        line_spacing: 1.0,
        align: flatcraft_core::text::Align::Left,
        neatness: 0.5,
        baseline: [0.0, 8.0],
        hand: None,
    }
}

#[test]
fn a_projection_takes_new_handwriting() {
    use flatcraft_engine::projection::follow;
    let d = dirs();
    let mut s = session(&d);
    let (a, two) = two_steps(&mut s);
    let other = rect(&mut s, "Other", 0.0, 0.0, 70.0, 10.0);
    let doc = &mut s.doc_mut().document;
    doc.get_mut(ObjectId(a)).unwrap().handwriting = Some(written(&["Liebe Marta"]));
    let p = project(&mut s, &[a], two)[0];
    assert_eq!(obj(&s, p).handwriting, obj(&s, a).handwriting);

    // New words with new strokes.
    let shape = obj(&s, other).clone();
    let doc = &mut s.doc_mut().document;
    let o = doc.get_mut(ObjectId(a)).unwrap();
    o.source = shape.source.clone();
    o.share_geometry_anchored(shape.geometry.clone(), shape.local_bounds, shape.frame);
    o.handwriting = Some(written(&["Liebe Marta", "alles Gute"]));
    assert!(follow(doc).changed);
    let (src, own) = (obj(&s, a), obj(&s, p));
    assert_eq!(own.handwriting, src.handwriting);
    assert!(Arc::ptr_eq(&own.geometry, &src.geometry));
    assert!(close(placed_box(&s, p), placed_box(&s, a)));

    // New words alone are a change too, and the same words are none.
    let doc = &mut s.doc_mut().document;
    doc.get_mut(ObjectId(a)).unwrap().handwriting = Some(written(&["Liebe Marta", "Grüße"]));
    assert!(follow(doc).changed, "only the words changed");
    assert_eq!(obj(&s, p).handwriting, obj(&s, a).handwriting);
    assert!(!follow(&mut s.doc_mut().document).changed);
}
