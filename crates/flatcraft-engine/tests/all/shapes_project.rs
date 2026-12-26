//! Shape edits in a project file: saved in `project.json` on format
//! version 1, built again on every load path before outlines, shared by
//! linked copies, and a broken or no longer fitting edit opens without it
//! and says so.

use crate::common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::{DONKEY, Dirs, dirs, import_svg, placed_rings, placed_rings_of, run, session};
use flatcraft_core::document::{Document, Object, ObjectId};
use flatcraft_core::project::Archive;
use flatcraft_engine::commands::project;
use flatcraft_engine::session::{Origin, Session};
use kurbo::{Point, Rect};
use serde_json::{Value, json};

const NO_FIT: &str = "'donkey': 1 shape changes no longer fit its shapes on this computer, so those shapes are back as imported.";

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

/// Moves the belly hole (shape 1, hole 2) of `id` by `dy` mm.
fn move_belly(s: &mut Session, id: u64, dy: f64) {
    run(
        s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 2 }], "dy_mm": dy }),
    );
}

fn save(s: &mut Session, d: &Dirs) -> PathBuf {
    let path = d.out.path().join("p.flatcraft");
    run(s, "project.save", json!({ "path": path }));
    path
}

/// Opens `path` in a new session; returns it and the reply.
fn open(d: &Dirs, path: &Path) -> (Session, Value) {
    let mut s = session(d);
    let r = run(&mut s, "project.open", json!({ "path": path }));
    (s, r)
}

/// Changes every object's saved edits in the project file at `path`.
fn edit_edits(path: &Path, change: impl Fn(&mut Vec<Value>)) {
    Archive::edit(path, |ar| {
        for x in ar.project["objects"].as_array_mut().unwrap() {
            if let Some(edits) = x
                .get_mut("shapes")
                .and_then(|s| s.get_mut("edits"))
                .and_then(Value::as_array_mut)
            {
                change(edits);
            }
        }
    })
    .unwrap();
}

fn warnings(reply: &Value) -> Vec<String> {
    reply["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap().to_string())
        .collect()
}

fn assert_same_rings(a: &[Vec<Point>], b: &[Vec<Point>], what: &str) {
    assert_eq!(a.len(), b.len(), "{what}: ring count");
    for (r, (x, y)) in a.iter().zip(b).enumerate() {
        assert_eq!(x.len(), y.len(), "{what}: ring {r}");
        for (p, q) in x.iter().zip(y) {
            assert!(
                (p.x - q.x).abs() < 1e-9 && (p.y - q.y).abs() < 1e-9,
                "{what}: ring {r}: {p:?}, want {q:?}"
            );
        }
    }
}

/// The local bounds of `o` placed on the mat.
fn placed_box(o: &Object) -> Rect {
    o.transform
        .affine(o.local_bounds)
        .transform_rect_bbox(o.local_bounds)
}

fn assert_same_box(a: Rect, b: Rect, what: &str) {
    for (p, q) in [(a.x0, b.x0), (a.y0, b.y0), (a.x1, b.x1), (a.y1, b.y1)] {
        assert!((p - q).abs() < 1e-6, "{what}: {a:?}, want {b:?}");
    }
}

#[test]
fn a_project_with_edits_round_trips_on_format_version_1() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    run(
        &mut s,
        "object.move",
        json!({ "ids": [id], "x_mm": 40, "y_mm": 30 }),
    );
    move_belly(&mut s, id, -2.0);
    run(
        &mut s,
        "shape.hide",
        json!({ "id": id, "shapes": [{ "shape": 3 }] }),
    );
    let before = placed_rings(&s, id);
    let path = save(&mut s, &d);

    let ar = Archive::read(&path).unwrap();
    assert_eq!(ar.project["format_version"], json!(1));
    let saved = &ar.project["objects"][0]["shapes"];
    assert_eq!(saved["edits"].as_array().unwrap().len(), 2, "{saved}");
    assert!(saved.get("basis").is_none(), "{saved}");

    let (s2, r) = open(&d, &path);
    assert_eq!(r["warnings"], json!([]));
    assert!(r.get("shape_edits_reset").is_none(), "{r}");
    assert_same_rings(&placed_rings(&s2, id), &before, "reopened");
    assert!(placed_rings(&s2, id)[4].is_empty(), "the line stays hidden");
}

#[test]
fn every_load_path_rebuilds_anchors_and_matches_before_outlines() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    // The line moves right past the body: the outline grows with it.
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 3 }], "dx_mm": 30 }),
    );
    let outline = run(
        &mut s,
        "object.offset",
        json!({ "ids": [id], "distance_mm": 3 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    let rings = placed_rings(&s, id);
    let around = placed_box(object(&s, outline));
    assert!(
        around.x1 > placed_box(object(&s, id)).x0 + 100.0,
        "the outline holds the moved line: {around:?}"
    );
    let path = save(&mut s, &d);
    let bytes = std::fs::read(&path).unwrap();

    let check = |doc: &Document, what: &str| {
        let o = doc.get(ObjectId(id)).unwrap();
        assert_same_rings(&placed_rings_of(o), &rings, what);
        assert_same_box(
            placed_box(doc.get(ObjectId(outline)).unwrap()),
            around,
            what,
        );
    };

    let (s2, r) = open(&d, &path);
    assert_eq!(r["warnings"], json!([]), "project.open");
    check(&s2.doc().document, "project.open");

    let mut s3 = session(&d);
    let r = project::open_bytes(&mut s3, &bytes, "Sample").unwrap();
    assert_eq!(r["warnings"], json!([]), "open_bytes");
    check(&s3.doc().document, "open_bytes");

    let doc = project::load_rebuilt(&s.profiles, &path).unwrap();
    check(&doc, "load_rebuilt");
    let doc = project::load_rebuilt_bytes(&s.profiles, &bytes, "Sample").unwrap();
    check(&doc, "load_rebuilt_bytes");
}

#[test]
fn an_edited_svg_raises_no_font_warning() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let base = object(&s, id).local_bounds;
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 3 }], "dx_mm": 30 }),
    );
    assert!(
        object(&s, id).local_bounds.x1 > base.x1 + 10.0,
        "its local bounds grow"
    );
    let path = save(&mut s, &d);
    let (_, r) = open(&d, &path);
    assert!(
        !warnings(&r)
            .iter()
            .any(|w| w.contains("looks different on this computer")),
        "{r}"
    );
}

/// The donkey with its belly moved up 2 mm, saved, the file changed by
/// `change`, then opened. Returns the placed rings of the unedited donkey,
/// of the edited one, the opened session and its reply.
fn open_changed(
    change: impl Fn(&mut Vec<Value>),
) -> (Vec<Vec<Point>>, Vec<Vec<Point>>, Session, Value, u64) {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let plain = placed_rings(&s, id);
    move_belly(&mut s, id, -2.0);
    let edited = placed_rings(&s, id);
    let path = save(&mut s, &d);
    edit_edits(&path, change);
    let (s2, r) = open(&d, &path);
    (plain, edited, s2, r, id)
}

#[test]
fn a_broken_edit_opens_without_it_and_warns() {
    let unreadable =
        "'donkey': 1 saved shape changes could not be read, so those shapes are back as imported.";
    let broken = [
        ("not a number", json!([1, 0, 0, 1, "NaN", 0])),
        ("flat", json!([0, 0, 0, 0, 0, 0])),
    ];
    for (what, affine) in broken {
        let (plain, _, s, r, id) = open_changed(|e| e[0]["affine"] = affine.clone());
        assert!(
            warnings(&r).contains(&unreadable.to_string()),
            "{what}: {r}"
        );
        assert!(object(&s, id).shapes.is_none(), "{what}");
        assert_same_rings(&placed_rings(&s, id), &plain, what);
    }

    // A second edit of one ring: the first stays.
    let (_, edited, s, r, id) = open_changed(|e| {
        let mut second = e[0].clone();
        second["affine"] = json!([1, 0, 0, 1, 0, -5]);
        e.push(second);
    });
    assert!(warnings(&r).contains(&unreadable.to_string()), "{r}");
    assert_eq!(object(&s, id).shapes.as_ref().unwrap().edits.len(), 1);
    assert_same_rings(&placed_rings(&s, id), &edited, "the first edit");
}

#[test]
fn an_edit_that_no_longer_fits_is_reset_with_a_warning_and_in_the_reply() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let copy = ids(&run(
        &mut s,
        "object.copies",
        json!({ "id": id, "count": 1, "linked": true }),
    ))[0];
    let plain = placed_rings(&s, id);
    move_belly(&mut s, id, -2.0);
    let path = save(&mut s, &d);
    // As if the file drew its shapes elsewhere on this computer.
    edit_edits(&path, |e| e[0]["ring"]["centre_mm"] = json!([500, 500]));

    let want = json!([
        { "id": id, "reset": 1, "kept": 0 },
        { "id": copy, "reset": 1, "kept": 0 },
    ]);
    let (s2, r) = open(&d, &path);
    assert_eq!(r["shape_edits_reset"], want, "{r}");
    let said = warnings(&r).iter().filter(|w| *w == NO_FIT).count();
    assert_eq!(said, 1, "once for the group: {r}");
    for m in [id, copy] {
        assert!(object(&s2, m).shapes.is_none(), "member {m}");
        assert!(object(&s2, m).link_group.is_some(), "member {m}");
    }
    assert_same_rings(&placed_rings(&s2, id), &plain, "back as imported");

    // The same off the session lock, as the window opens.
    let bytes: Arc<[u8]> = std::fs::read(&path).unwrap().into();
    let shared = Mutex::new(session(&d));
    let r = flatcraft_engine::unlocked::open_bytes(&shared, bytes, "Sample", Origin::User).unwrap();
    assert_eq!(r["shape_edits_reset"], want, "{r}");
}

#[test]
fn linked_members_share_one_edited_arc_after_open() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let copies = ids(&run(
        &mut s,
        "object.copies",
        json!({ "id": id, "count": 2, "linked": true }),
    ));
    move_belly(&mut s, id, -2.0);
    let members = [id, copies[0], copies[1]];
    let before: Vec<_> = members.iter().map(|m| placed_rings(&s, *m)).collect();
    let path = save(&mut s, &d);

    let (s2, r) = open(&d, &path);
    assert_eq!(r["warnings"], json!([]));
    let lead = object(&s2, id);
    for (m, rings) in members.iter().zip(&before) {
        let o = object(&s2, *m);
        assert!(Arc::ptr_eq(&lead.geometry, &o.geometry), "member {m}");
        assert!(o.link_group.is_some(), "member {m} is still linked");
        assert_eq!(o.link_group, lead.link_group, "member {m}");
        assert!(
            o.shapes.as_ref().unwrap().basis.0.is_some(),
            "member {m} holds the build"
        );
        assert_same_rings(&placed_rings(&s2, *m), rings, "member");
    }
}

#[test]
fn a_linked_group_with_crossing_edits_reports_shapes_cross_after_open() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let copies = ids(&run(
        &mut s,
        "object.copies",
        json!({ "id": id, "count": 2, "linked": true }),
    ));
    // The belly moves down out of the body.
    move_belly(&mut s, id, 12.0);
    let path = save(&mut s, &d);

    let (mut s2, _) = open(&d, &path);
    let found: Vec<Value> = run(&mut s2, "document.check", json!({}))["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["code"] == "shapes_cross")
        .cloned()
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    let mut named: Vec<u64> = found[0]["object_ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    named.sort_unstable();
    let mut want = vec![id, copies[0], copies[1]];
    want.sort_unstable();
    assert_eq!(named, want);
}

#[test]
fn edits_follow_object_changes_through_save_and_open() {
    let d = dirs();
    let mut s = session(&d);
    let a = import_svg(&mut s, "donkey", DONKEY);
    let b = import_svg(&mut s, "donkey", DONKEY);
    run(
        &mut s,
        "object.mirror",
        json!({ "ids": [a], "axis": "horizontal" }),
    );
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [b], "width_mm": 160, "height_mm": 50, "keep_aspect": false }),
    );
    for id in [a, b] {
        move_belly(&mut s, id, -2.0);
        run(
            &mut s,
            "shape.rotate",
            json!({ "id": id, "shapes": [{ "shape": 2 }], "degrees": 15 }),
        );
    }
    run(
        &mut s,
        "object.mirror",
        json!({ "ids": [a, b], "axis": "vertical" }),
    );
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [a, b], "factor": 1.5 }),
    );
    run(
        &mut s,
        "object.move",
        json!({ "ids": [a, b], "dx_mm": 7, "dy_mm": 3 }),
    );
    let before = [placed_rings(&s, a), placed_rings(&s, b)];
    let path = save(&mut s, &d);
    let (s2, r) = open(&d, &path);
    assert_eq!(r["warnings"], json!([]));
    assert_same_rings(&placed_rings(&s2, a), &before[0], "mirrored");
    assert_same_rings(&placed_rings(&s2, b), &before[1], "scaled 2 x 1");
}

#[test]
fn a_frame_zero_object_reopens_in_place() {
    // The donkey starts at its page's corner; the other design 10 mm in.
    let inset = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path d="M10 10H50V40H10Z"/><path d="M20 20H30V30H20Z"/></svg>"#;
    for (svg, hole) in [(DONKEY, 2), (inset, 1)] {
        let d = dirs();
        let mut s = session(&d);
        let id = import_svg(&mut s, "donkey", svg);
        run(
            &mut s,
            "object.move",
            json!({ "ids": [id], "x_mm": 30, "y_mm": 20 }),
        );
        s.doc_mut().document.get_mut(ObjectId(id)).unwrap().frame = Rect::ZERO;
        let plain = placed_rings(&s, id);
        run(
            &mut s,
            "shape.move",
            json!({ "id": id, "shapes": [{ "shape": 1, "hole": hole }], "dy_mm": -2 }),
        );
        let edited = placed_rings(&s, id);
        assert_same_rings(&edited[..1], &plain[..1], "the edit moves nothing else");
        let path = save(&mut s, &d);
        let (s2, _) = open(&d, &path);
        assert_same_rings(&placed_rings(&s2, id), &edited, "reopened");
    }
}

#[test]
fn the_first_command_after_open_records_no_undo_step() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    move_belly(&mut s, id, -2.0);
    let path = save(&mut s, &d);
    let (mut s2, _) = open(&d, &path);
    let geometry = object(&s2, id).geometry.clone();
    let undo = s2.doc().undo.undo_len();
    // Nothing is linked to a file, so there is nothing to read.
    run(&mut s2, "object.reload", json!({}));
    assert_eq!(s2.doc().undo.undo_len(), undo, "no undo step");
    assert!(!s2.doc().dirty, "not dirty");
    assert!(Arc::ptr_eq(&object(&s2, id).geometry, &geometry));
}

#[test]
fn a_broken_edit_in_linked_copies_keeps_them_linked() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let copies = ids(&run(
        &mut s,
        "object.copies",
        json!({ "id": id, "count": 2, "linked": true }),
    ));
    move_belly(&mut s, id, -2.0);
    let path = save(&mut s, &d);
    edit_edits(&path, |e| e[0]["affine"] = json!([1, 0, 0, 1, "NaN", 0]));

    let (s2, r) = open(&d, &path);
    let said = warnings(&r);
    let unreadable =
        "'donkey': 1 saved shape changes could not be read, so those shapes are back as imported.";
    assert_eq!(
        said.iter().filter(|w| *w == unreadable).count(),
        1,
        "once for the group: {r}"
    );
    assert_eq!(said.len(), 1, "nothing is unlinked: {r}");
    let lead = object(&s2, id);
    assert!(lead.link_group.is_some());
    for m in [id, copies[0], copies[1]] {
        let o = object(&s2, m);
        assert_eq!(o.link_group, lead.link_group, "member {m}");
        assert!(o.shapes.is_none(), "member {m}");
        assert!(Arc::ptr_eq(&lead.geometry, &o.geometry), "member {m}");
    }
}
