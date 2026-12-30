//! Auto-copy groups: a group that fills its frame with linked copies of
//! one object or one plain group, and makes and removes copies after every
//! change, in the same undo step as the change.

use flatcraft_core::document::ObjectId;
use flatcraft_device::ProfileStore;
use flatcraft_engine::auto_group::copies::{
    ARRANGE_IN_COPY, BREAK_IN_COPY, COPIES_SELF, COPY_IN_COPY, LINKED_TWINS, LINKS_STAY,
    NOT_THIS_KIND, ONE_UNIT, ONLY_OWN, TOO_MANY, UNIT_SHAPE,
};
use flatcraft_engine::auto_group::pass;
use flatcraft_engine::commands::{arrange_bounds, knife_of};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{CommandError, Origin, Session};
use kurbo::Rect;
use serde_json::{Value, json};

struct Dirs {
    config: tempfile::TempDir,
    out: tempfile::TempDir,
}

fn dirs() -> Dirs {
    Dirs {
        config: tempfile::tempdir().unwrap(),
        out: tempfile::tempdir().unwrap(),
    }
}

fn session(d: &Dirs) -> Session {
    let profiles = ProfileStore::load(d.config.path()).unwrap();
    flatcraft_engine::machines::Machines::seeded(Some(d.out.path().to_path_buf()))
        .save(d.config.path())
        .unwrap();
    Session::new(
        profiles,
        Preferences::default(),
        false,
        d.config.path().to_path_buf(),
    )
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

fn try_run(s: &mut Session, id: &str, params: Value) -> Result<Value, CommandError> {
    s.execute(id, params, Origin::User)
}

/// A `w` x `h` mm rectangle, placed with its top-left at (x, y).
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

/// A frame sized exactly for 7 x 3 copies of a 10 x 10 mm rectangle at
/// the default spacing of 5 mm (an imported rectangle is a hair bigger:
/// the fit tolerance takes it).
const FRAME: Rect = Rect::new(0.0, 0.0, 100.0, 50.0);

fn frame_json(f: Rect) -> Value {
    json!({ "x": f.x0, "y": f.y0, "w": f.width(), "h": f.height() })
}

/// Runs `group.auto_copy` for `id` with `frame` and `count` (null: as many
/// as fit) and the defaults otherwise.
fn copy_group(s: &mut Session, id: u64, frame: Rect, count: Option<u32>) -> Value {
    run(
        s,
        "group.auto_copy",
        json!({ "id": id, "frame": frame_json(frame), "count": count }),
    )
}

fn group_id(r: &Value) -> u64 {
    r["group_id"].as_u64().unwrap()
}

fn state(s: &mut Session) -> Value {
    run(s, "document.state", json!({}))
}

/// The direct members (units) of group `g`, in group order.
fn members(s: &Session, g: u64) -> Vec<u64> {
    s.doc()
        .document
        .tree()
        .children(Some(ObjectId(g)))
        .into_iter()
        .map(|c| c.0)
        .collect()
}

fn objects_of(s: &Session, id: u64) -> Vec<u64> {
    s.doc()
        .document
        .tree()
        .leaves_of(ObjectId(id))
        .into_iter()
        .map(|c| c.0)
        .collect()
}

fn link_group(s: &Session, id: u64) -> Option<u64> {
    s.doc()
        .document
        .get(ObjectId(id))
        .unwrap()
        .link_group
        .map(|g| g.0)
}

fn settings(s: &Session, g: u64) -> flatcraft_core::auto_arrange::AutoArrange {
    s.doc()
        .document
        .group_node(ObjectId(g))
        .unwrap()
        .auto_arrange
        .clone()
        .unwrap()
}

/// The box of a unit: an object, or the union of a group's objects.
fn unit_box(s: &Session, id: u64) -> Rect {
    let knife = knife_of(s);
    objects_of(s, id)
        .into_iter()
        .map(|o| arrange_bounds(s.doc().document.get(ObjectId(o)).unwrap(), knife).unwrap())
        .reduce(|a, b| a.union(b))
        .unwrap()
}

/// `inner` lies in `outer`, up to the fit tolerance.
fn inside(inner: Rect, outer: Rect) -> bool {
    let e = flatcraft_engine::placement::FRAME_FIT_MM;
    inner.x0 >= outer.x0 - e
        && inner.y0 >= outer.y0 - e
        && inner.x1 <= outer.x1 + e
        && inner.y1 <= outer.y1 + e
}

fn overlap(a: Rect, b: Rect) -> bool {
    let e = 1e-6;
    a.x0 < b.x1 - e && b.x0 < a.x1 - e && a.y0 < b.y1 - e && b.y0 < a.y1 - e
}

fn undo_len(s: &Session) -> usize {
    s.doc().undo.undo_len()
}

fn ids(v: &Value) -> Vec<u64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_u64().unwrap())
        .collect()
}

#[test]
fn a_frame_fills_with_linked_copies() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let steps = undo_len(&s);
    let frame = FRAME;
    let r = copy_group(&mut s, a, frame, None);
    let g = group_id(&r);
    // The packer adds the spacing to each box and to the frame: 105 / 15
    // = 7 across, 55 / 15 = 3 down.
    assert_eq!(r["count"], 21);
    let m = members(&s, g);
    assert_eq!(m.len(), 21);
    assert_eq!(ids(&r["members"]), m);
    assert_eq!(m[0], a, "the source comes first");
    let set = link_group(&s, a);
    assert!(set.is_some());
    for id in &m {
        assert_eq!(link_group(&s, *id), set, "{id}");
        assert!(inside(unit_box(&s, *id), frame), "{id}");
    }
    assert_eq!(r["overflow"], json!([]));
    assert_eq!(r["filled_to_limit"], false);
    assert_eq!(undo_len(&s), steps + 1, "one undo step");
    let sel: Vec<u64> = s.doc().selection.iter().map(|o| o.0).collect();
    assert_eq!(sel, objects_of(&s, g), "the whole group is selected");
}

#[test]
fn a_group_source_gives_group_copies() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let b = rect(&mut s, "b", 212.0, 200.0, 5.0, 5.0);
    let p = group_id(&run(&mut s, "object.group", json!({ "ids": [a, b] })));
    let r = copy_group(&mut s, p, FRAME, None);
    let g = group_id(&r);
    let m = members(&s, g);
    assert!(m.len() > 1, "{m:?}");
    assert_eq!(m[0], p);
    let (la, lb) = (link_group(&s, a), link_group(&s, b));
    assert!(la.is_some() && lb.is_some());
    assert_ne!(la, lb);
    for unit in &m {
        let tree = s.doc().document.tree();
        assert!(tree.is_group(ObjectId(*unit)), "{unit} is a nested group");
        assert!(!tree.is_auto(ObjectId(*unit)));
        let objects = objects_of(&s, *unit);
        assert_eq!(objects.len(), 2, "{unit}");
        assert_eq!(link_group(&s, objects[0]), la, "{unit}");
        assert_eq!(link_group(&s, objects[1]), lb, "{unit}");
    }
}

#[test]
fn a_count_holds_exactly_that_many_and_the_rest_wait() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 20.0, 20.0);
    // 6 fit: 85 / 25 = 3 across, 60 / 25 = 2 down.
    let r = copy_group(&mut s, a, Rect::new(0.0, 0.0, 80.0, 55.0), Some(9));
    let g = group_id(&r);
    assert_eq!(members(&s, g).len(), 9);
    assert_eq!(r["count"], 9);
    assert_eq!(r["overflow"].as_array().unwrap().len(), 3);
    assert_eq!(settings(&s, g).overflow.len(), 3);
}

#[test]
fn the_source_alone_when_nothing_fits() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let r = copy_group(&mut s, a, Rect::new(0.0, 0.0, 5.0, 5.0), None);
    let g = group_id(&r);
    assert_eq!(members(&s, g), vec![a]);
    assert_eq!(r["overflow"], json!([a]));
    assert_eq!(settings(&s, g).overflow, vec![ObjectId(a)]);
}

#[test]
fn a_whole_selected_group_stays_selected_when_copies_come() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let r = copy_group(&mut s, a, Rect::new(0.0, 0.0, 40.0, 40.0), None);
    let g = group_id(&r);
    let before = members(&s, g).len();
    run(&mut s, "object.select", json!({ "ids": [g] }));
    // A whole-group scale resizes the frame only: more copies come.
    run(&mut s, "object.scale", json!({ "ids": [g], "factor": 2.0 }));
    assert!(members(&s, g).len() > before);
    let sel: Vec<u64> = s.doc().selection.iter().map(|o| o.0).collect();
    assert_eq!(sel, objects_of(&s, g));
    // A selection of only some copies stays as it is.
    let some = members(&s, g)[..2].to_vec();
    run(&mut s, "object.select", json!({ "ids": some }));
    run(&mut s, "object.scale", json!({ "ids": [g], "factor": 1.5 }));
    let sel: Vec<u64> = s.doc().selection.iter().map(|o| o.0).collect();
    assert_eq!(sel, some);
}

#[test]
fn a_whole_selected_group_stays_selected_through_undo_and_redo() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(
        &mut s,
        a,
        Rect::new(0.0, 0.0, 40.0, 40.0),
        Some(2),
    ));
    run(&mut s, "object.select", json!({ "ids": [g] }));
    run(
        &mut s,
        "group.set_auto_copy",
        json!({ "group_id": g, "count": 4 }),
    );
    let selected = |s: &Session| -> Vec<u64> { s.doc().selection.iter().map(|o| o.0).collect() };
    assert_eq!(selected(&s), objects_of(&s, g));
    // Undo: the copies that go leave the selection, the rest stays whole.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(members(&s, g).len(), 2);
    assert_eq!(selected(&s), objects_of(&s, g));
    // Redo: the copies that come back join it.
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(members(&s, g).len(), 4);
    assert_eq!(selected(&s), objects_of(&s, g));
    // A selection of only some copies stays as it is.
    let some = members(&s, g)[..1].to_vec();
    run(&mut s, "object.select", json!({ "ids": some }));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(selected(&s), some);
}

#[test]
fn a_resize_that_makes_copies_is_one_undo_step() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(
        &mut s,
        a,
        Rect::new(0.0, 0.0, 40.0, 40.0),
        None,
    ));
    let old = members(&s, g);
    let steps = undo_len(&s);
    run(&mut s, "object.scale", json!({ "ids": [g], "factor": 2.0 }));
    let new = members(&s, g);
    assert!(new.len() > old.len());
    assert_eq!(undo_len(&s), steps + 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(members(&s, g), old);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(members(&s, g), new, "the same ids");
    // The links still agree: a later command is not refused.
    run(&mut s, "object.select", json!({ "ids": [] }));
}

#[test]
fn scaling_the_source_recounts_in_the_same_step() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, None));
    let old = members(&s, g);
    assert_eq!(old.len(), 21);
    let steps = undo_len(&s);
    run(&mut s, "object.scale", json!({ "ids": [a], "factor": 2.0 }));
    let new = members(&s, g);
    // 25 x 25 cells: 105 / 25 = 4, 55 / 25 = 2.
    assert_eq!(new.len(), 8);
    assert_eq!(new, old[..8], "the last copies go, the source stays");
    assert_eq!(undo_len(&s), steps + 1);
    assert!(settings(&s, g).overflow.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(members(&s, g), old);
}

#[test]
fn an_outside_object_near_the_frame_takes_room() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let o = rect(&mut s, "o", 300.0, 200.0, 30.0, 30.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, None));
    assert_eq!(members(&s, g).len(), 21);
    run(
        &mut s,
        "object.move",
        json!({ "ids": [o], "x_mm": 60.0, "y_mm": 10.0 }),
    );
    let fewer = members(&s, g).len();
    assert!(fewer < 21, "{fewer}");
    let ob = unit_box(&s, o);
    for m in members(&s, g) {
        assert!(!overlap(unit_box(&s, m), ob), "{m}");
    }
    run(
        &mut s,
        "group.set_auto_copy",
        json!({ "group_id": g, "around_others": false }),
    );
    assert_eq!(members(&s, g).len(), 21);
}

#[test]
fn the_limit_is_500() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 600.0, 600.0, 2.0, 2.0);
    let r = run(
        &mut s,
        "group.auto_copy",
        json!({ "id": a, "frame": { "x": 0.0, "y": 0.0, "w": 500.0, "h": 500.0 }, "spacing_mm": 0.0 }),
    );
    let g = group_id(&r);
    assert_eq!(members(&s, g).len(), 500);
    assert_eq!(r["count"], 500);
    assert_eq!(r["filled_to_limit"], true);
    let st = state(&mut s);
    assert_eq!(st["groups"][0]["auto_copy"]["filled_to_limit"], true);
}

#[test]
fn refused_sources() {
    let d = dirs();
    let mut s = session(&d);
    let frame = frame_json(FRAME);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let b = rect(&mut s, "b", 220.0, 200.0, 10.0, 10.0);
    let refused = |s: &mut Session, params: Value, says: &str| {
        let doc = s.doc().document.clone();
        let steps = undo_len(s);
        match try_run(s, "group.auto_copy", params) {
            Err(CommandError::Refused(t)) => assert_eq!(t, says),
            other => panic!("expected a refusal {says:?}, got {other:?}"),
        }
        assert_eq!(s.doc().document.objects.len(), doc.objects.len());
        assert_eq!(s.doc().document.groups, doc.groups);
        assert_eq!(undo_len(s), steps);
    };
    // Two loose objects.
    run(&mut s, "object.select", json!({ "ids": [a, b] }));
    refused(&mut s, json!({ "frame": frame }), ONE_UNIT);
    // Nothing selected.
    run(&mut s, "object.select", json!({ "ids": [] }));
    refused(&mut s, json!({ "frame": frame }), ONE_UNIT);
    // A test pattern.
    let tp = run(
        &mut s,
        "tools.test_patterns",
        json!({ "preset": "peel_test", "place": "free_spot" }),
    )["id"]
        .as_u64()
        .unwrap();
    refused(&mut s, json!({ "id": tp, "frame": frame }), NOT_THIS_KIND);
    // A lone linked outline.
    let outline = run(
        &mut s,
        "object.offset",
        json!({ "ids": [b], "distance_mm": 2.0 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    refused(
        &mut s,
        json!({ "id": outline, "frame": frame }),
        NOT_THIS_KIND,
    );
    // A group that holds a test pattern.
    let c = rect(&mut s, "c", 260.0, 200.0, 10.0, 10.0);
    let p = group_id(&run(&mut s, "object.group", json!({ "ids": [tp, c] })));
    refused(&mut s, json!({ "id": p, "frame": frame }), NOT_THIS_KIND);
    // A group that holds an outline whose source is outside it.
    let h = rect(&mut s, "h", 280.0, 200.0, 10.0, 10.0);
    let q = group_id(&run(&mut s, "object.group", json!({ "ids": [outline, h] })));
    refused(&mut s, json!({ "id": q, "frame": frame }), NOT_THIS_KIND);
    // A member of an Auto-arrange group, and the Auto-arrange group itself.
    let e = rect(&mut s, "e", 300.0, 300.0, 10.0, 10.0);
    let arrange = group_id(&run(
        &mut s,
        "group.auto_arrange",
        json!({ "ids": [e], "frame": { "x": 300.0, "y": 300.0, "w": 50.0, "h": 50.0 } }),
    ));
    refused(
        &mut s,
        json!({ "id": e, "frame": frame }),
        "An Auto-copy group cannot go into an Auto-arrange group.",
    );
    refused(
        &mut s,
        json!({ "id": arrange, "frame": frame }),
        ARRANGE_IN_COPY,
    );
    // An Auto-copy group, and one of its copies.
    let x = rect(&mut s, "x", 400.0, 400.0, 10.0, 10.0);
    let copy = group_id(&copy_group(
        &mut s,
        x,
        Rect::new(400.0, 400.0, 450.0, 450.0),
        Some(2),
    ));
    let second = members(&s, copy)[1];
    refused(&mut s, json!({ "id": copy, "frame": frame }), COPY_IN_COPY);
    refused(&mut s, json!({ "id": second, "frame": frame }), ONLY_OWN);
    // Counts out of range.
    for count in [0, 501] {
        let steps = undo_len(&s);
        match try_run(
            &mut s,
            "group.auto_copy",
            json!({ "id": a, "frame": frame, "count": count }),
        ) {
            Err(CommandError::Refused(t)) => assert_eq!(t, TOO_MANY),
            other => panic!("count {count}: {other:?}"),
        }
        assert_eq!(undo_len(&s), steps);
    }
    let copy_groups = s
        .doc()
        .document
        .groups
        .iter()
        .filter(|g| g.auto_arrange.as_ref().is_some_and(|a| a.copies.is_some()))
        .count();
    assert_eq!(copy_groups, 1, "only the group made on purpose");
}

#[test]
fn document_state_shows_an_auto_copy_value() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let frame = Rect::new(10.0, 20.0, 110.0, 70.0);
    let g = group_id(&copy_group(&mut s, a, frame, None));
    let st = state(&mut s);
    let v = &st["groups"][0];
    assert_eq!(v["id"], g);
    assert!(v.get("auto_arrange").is_none());
    let c = &v["auto_copy"];
    assert_eq!(c["count"], Value::Null);
    assert_eq!(c["source"], a);
    assert_eq!(c["filled_to_limit"], false);
    assert_eq!(c["frame"], frame_json(frame));
    assert_eq!(c["layout"], "pack");
    assert_eq!(c["across"], "left");
    assert_eq!(c["down"], "top");
    assert_eq!(c["spacing_mm"], 5.0);
    assert_eq!(c["allow_turning"], true);
    assert_eq!(c["around_others"], true);
    assert_eq!(c["turned"], json!([]));
    assert_eq!(c["overflow"], json!([]));
    // A set count shows.
    let b = rect(&mut s, "b", 300.0, 300.0, 10.0, 10.0);
    copy_group(&mut s, b, Rect::new(300.0, 300.0, 350.0, 350.0), Some(3));
    let st = state(&mut s);
    assert_eq!(st["groups"][1]["auto_copy"]["count"], 3);
}

#[test]
fn a_turned_source_gives_turned_copies() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 30.0, 10.0);
    let r = run(
        &mut s,
        "group.auto_copy",
        json!({ "id": a, "frame": { "x": 0.0, "y": 0.0, "w": 12.0, "h": 100.0 }, "spacing_mm": 0.0 }),
    );
    let g = group_id(&r);
    let m = members(&s, g);
    assert_eq!(m.len(), 3, "100 / 30");
    let turned: Vec<u64> = settings(&s, g).turned.iter().map(|t| t.0).collect();
    assert_eq!(turned, m);
    assert_eq!(r["overflow"], json!([]));
}

#[test]
fn an_auto_copy_group_saves_and_reopens() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, Some(7)));
    let m = members(&s, g);
    let value = settings(&s, g);
    let path = d.out.path().join("copies.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let mut fresh = session(&d);
    let out = run(&mut fresh, "project.open", json!({ "path": path }));
    assert_eq!(out["warnings"], json!([]));
    assert_eq!(members(&fresh, g), m);
    assert_eq!(settings(&fresh, g), value);
}

#[test]
fn two_groups_side_by_side_settle_and_reopen_the_same() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 300.0, 300.0, 10.0, 10.0);
    let b = rect(&mut s, "b", 330.0, 300.0, 7.0, 7.0);
    let fa = Rect::new(0.0, 0.0, 60.0, 50.0);
    let fb = Rect::new(60.0, 0.0, 120.0, 50.0);
    let ga = group_id(&copy_group(&mut s, a, fa, None));
    let gb = group_id(&copy_group(&mut s, b, fb, None));
    for m in members(&s, ga) {
        assert!(!overlap(unit_box(&s, m), fb), "{m}");
    }
    for m in members(&s, gb) {
        assert!(!overlap(unit_box(&s, m), fa), "{m}");
    }
    // Settled: both groups make their copies and arrange again (as after a
    // knife change), and nothing changes.
    let counts = (members(&s, ga).len(), members(&s, gb).len());
    let knife = knife_of(&s);
    let doc = &mut s.doc_mut().document;
    let before = doc.clone();
    let arranged = pass::run(
        doc,
        &before,
        knife,
        true,
        &Default::default(),
        &Default::default(),
    );
    assert!(arranged.contains(&ObjectId(ga)) && arranged.contains(&ObjectId(gb)));
    let ids = |d: &flatcraft_core::document::Document| -> Vec<ObjectId> {
        d.objects.iter().map(|o| o.id).collect()
    };
    assert_eq!(ids(doc), ids(&before), "no copy came or went");
    let moved: Vec<_> = doc
        .objects
        .iter()
        .zip(&before.objects)
        .filter(|(o, b)| o.transform != b.transform)
        .map(|(o, _)| o.id)
        .collect();
    assert!(moved.is_empty(), "{moved:?}");
    assert_eq!((members(&s, ga).len(), members(&s, gb).len()), counts);
    let path = d.out.path().join("two.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let mut fresh = session(&d);
    run(&mut fresh, "project.open", json!({ "path": path }));
    assert_eq!(
        (members(&fresh, ga).len(), members(&fresh, gb).len()),
        counts
    );
}

#[test]
fn a_group_with_its_own_outline_can_be_the_source() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let outline = run(
        &mut s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 1.0 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    let p = group_id(&run(&mut s, "object.group", json!({ "ids": [a, outline] })));
    let g = group_id(&copy_group(&mut s, p, FRAME, Some(3)));
    let m = members(&s, g);
    assert_eq!(m.len(), 3);
    for unit in &m[1..] {
        let objects = objects_of(&s, *unit);
        assert_eq!(objects.len(), 2, "{unit}");
        // The outline copy follows its own source copy.
        let o = s.doc().document.get(ObjectId(objects[1])).unwrap();
        let sources: Vec<u64> = o
            .offset
            .as_ref()
            .expect("an outline")
            .sources
            .iter()
            .map(|x| x.object.0)
            .collect();
        assert_eq!(sources, vec![objects[0]], "{unit}");
        assert_eq!(link_group(&s, objects[0]), link_group(&s, a));
    }
}

/// A session with a user plotter "blade" (the file output plotter with a
/// blade offset of `blade` mm), written before the session starts.
fn blade_session(d: &Dirs, blade: f64) -> Session {
    let plotters = d.config.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("blade.toml"),
        format!(
            "id = \"blade\"\nname = \"blade\"\ninherits = \"file-output-gpgl-cameo2\"\nblade_offset_mm = {blade:?}\n"
        ),
    )
    .unwrap();
    session(d)
}

#[test]
fn a_whole_selected_group_stays_selected_when_a_preset_edit_adds_copies() {
    let d = dirs();
    let mut s = blade_session(&d, 0.25);
    run(&mut s, "job.set_plotter", json!({ "id": "blade" }));
    // A 20 x 10 mm rectangle with a 0.3 mm sliver 25 mm from its left: a
    // 0.25 mm blade cuts the sliver (25 mm wide), a 0.9 mm blade does not
    // (20 mm wide).
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="25mm" height="10mm" viewBox="0 0 25 10"><path d="M 0 0 H 20 V 10 H 0 Z M 24.7 2.5 H 25 V 7.5 H 24.7 Z"/></svg>"#;
    let a = run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg, "name": "a" }),
    )["id"]
        .as_u64()
        .unwrap();
    let r = run(
        &mut s,
        "group.auto_copy",
        json!({ "id": a, "frame": { "x": 0.0, "y": 0.0, "w": 100.0, "h": 10.0 }, "allow_turning": false }),
    );
    let g = group_id(&r);
    // 105 / 30 = 3.
    assert_eq!(members(&s, g).len(), 3);
    run(&mut s, "object.select", json!({ "ids": [g] }));
    let mut p = s.profiles.plotter("blade").unwrap();
    p.blade_offset_mm = 0.9;
    // The size limits count from this one; a new blade alone keeps them.
    p.detail_offset_mm = Some(0.9);
    s.profiles
        .save_user_plotter(&p, "file-output-gpgl-cameo2")
        .unwrap();
    assert!(s.refresh_arrangements());
    // 105 / 25 = 4.
    assert_eq!(members(&s, g).len(), 4);
    let sel: Vec<u64> = s.doc().selection.iter().map(|o| o.0).collect();
    assert_eq!(sel, objects_of(&s, g));
}

#[test]
fn a_frame_on_the_cutting_area_edge_holds_an_exact_fit_inside_it() {
    let d = dirs();
    let mut s = session(&d);
    let st = state(&mut s);
    let a = &st["cutting_area_mm"];
    let area = Rect::new(
        a["x0"].as_f64().unwrap(),
        a["y0"].as_f64().unwrap(),
        a["x1"].as_f64().unwrap(),
        a["y1"].as_f64().unwrap(),
    );
    // The frame ends on the area's right and bottom edges and is sized
    // exactly for 7 x 3 copies of a 10 mm square, which is a hair over
    // 10 mm once imported: the last copies reach a hair past the edges.
    let frame = Rect::new(area.x1 - 100.0, area.y1 - 50.0, area.x1, area.y1);
    let src = rect(&mut s, "a", area.x0 + 1.0, area.y0 + 1.0, 10.0, 10.0);
    let r = copy_group(&mut s, src, frame, None);
    assert_eq!(r["count"], 21, "{r}");
    let g = group_id(&r);
    let reach = members(&s, g)
        .into_iter()
        .map(|m| unit_box(&s, m))
        .fold(f64::NEG_INFINITY, |acc, b| {
            acc.max(b.x1 - area.x1).max(b.y1 - area.y1)
        });
    assert!(reach > 0.0, "a copy reaches past the edge: {reach}");
    assert_eq!(r["overflow"], json!([]));
    let outside = |v: &Value| {
        v["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["code"] == "outside_area")
    };
    let check = run(&mut s, "document.check", json!({}));
    assert!(!outside(&check), "{check}");
    let p = run(&mut s, "job.preview", json!({}));
    assert!(!outside(&p), "{p}");
    assert_eq!(p["ready"], true, "{p}");
    // An object 0.01 mm over the edge is still caught.
    let o = rect(&mut s, "o", area.x0 + 1.0, area.y0 + 1.0, 10.0, 10.0);
    run(
        &mut s,
        "object.move",
        json!({ "ids": [o], "x_mm": area.x0 - 0.01 }),
    );
    let check = run(&mut s, "document.check", json!({}));
    assert!(outside(&check), "{check}");
    let p = run(&mut s, "job.preview", json!({}));
    assert_eq!(p["ready"], false, "{p}");
}

/// The document as data, to see that a refused command changed nothing.
fn snapshot(s: &Session) -> Value {
    serde_json::to_value(&s.doc().document).unwrap()
}

/// The text of a refusal or of invalid parameters.
fn refusal(e: CommandError) -> String {
    match e {
        CommandError::Refused(t) | CommandError::InvalidParams(t) => t,
        other => panic!("not a refusal: {other:?}"),
    }
}

/// Runs `id` and expects `Refused(says)`, with the document and the undo
/// history as they were.
fn refused_with(s: &mut Session, id: &str, params: Value, says: &str) {
    let doc = snapshot(s);
    let steps = undo_len(s);
    match try_run(s, id, params) {
        Err(CommandError::Refused(t)) => assert_eq!(t, says, "{id}"),
        other => panic!("{id}: expected the refusal {says:?}, got {other:?}"),
    }
    assert!(snapshot(s) == doc, "{id} changed nothing");
    assert_eq!(undo_len(s), steps, "{id} recorded no step");
}

/// The object's own angle: its rotation without the quarter turn its
/// Auto-copy group `g` gave its unit.
fn own_angle(s: &Session, g: u64, id: u64) -> f64 {
    let doc = &s.doc().document;
    let tree = doc.tree();
    let unit = tree
        .children(Some(ObjectId(g)))
        .into_iter()
        .find(|u| tree.within(ObjectId(id), *u))
        .unwrap();
    let turned = settings(s, g).turned.contains(&unit);
    let r = doc.get(ObjectId(id)).unwrap().transform.rotation_deg - if turned { 90.0 } else { 0.0 };
    r.rem_euclid(360.0)
}

fn close(a: f64, b: f64) -> bool {
    let d = (a - b).rem_euclid(360.0);
    d < 1e-6 || 360.0 - d < 1e-6
}

#[test]
fn set_a_count_and_go_back_to_as_many_as_fit() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, None));
    assert_eq!(members(&s, g).len(), 21);
    let set = |s: &mut Session, params: Value| {
        let steps = undo_len(s);
        let mut p = params;
        p["group_id"] = json!(g);
        let r = run(s, "group.set_auto_copy", p);
        assert_eq!(undo_len(s), steps + 1, "one step");
        r
    };
    let r = set(&mut s, json!({ "count": 9 }));
    assert_eq!(members(&s, g).len(), 9);
    assert_eq!(r["count"], 9);
    assert_eq!(ids(&r["members"]), members(&s, g));
    assert_eq!(r["filled_to_limit"], false);
    assert_eq!(settings(&s, g).copies.unwrap().count, Some(9));
    let r = set(&mut s, json!({ "count": null }));
    assert_eq!(members(&s, g).len(), 21);
    assert_eq!(r["count"], 21);
    assert_eq!(settings(&s, g).copies.unwrap().count, None);
    set(&mut s, json!({ "count": 9 }));
    set(&mut s, json!({ "as_many_as_fit": true }));
    assert_eq!(members(&s, g).len(), 21);
    // Values that are already set: no step.
    for p in [
        json!({ "group_id": g, "count": null }),
        json!({ "group_id": g, "as_many_as_fit": true }),
        json!({ "group_id": g, "spacing_mm": 5.0 }),
    ] {
        let steps = undo_len(&s);
        run(&mut s, "group.set_auto_copy", p);
        assert_eq!(undo_len(&s), steps);
    }
    // No setting at all.
    assert!(matches!(
        try_run(&mut s, "group.set_auto_copy", json!({ "group_id": g })),
        Err(CommandError::InvalidParams(_))
    ));
}

#[test]
fn the_groups_own_changes_pass_the_guard() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(
        &mut s,
        a,
        Rect::new(0.0, 0.0, 40.0, 40.0),
        None,
    ));
    let small = members(&s, g);
    let steps = undo_len(&s);
    run(
        &mut s,
        "group.set_auto_copy",
        json!({ "group_id": g, "frame": frame_json(FRAME) }),
    );
    let wide = members(&s, g);
    assert_eq!(wide.len(), 21);
    assert_eq!(wide[0], a, "the source first");
    assert_eq!(wide[..small.len()], small, "old copies keep their ids");
    assert_eq!(undo_len(&s), steps + 1);
    run(
        &mut s,
        "group.set_auto_copy",
        json!({ "group_id": g, "frame": frame_json(Rect::new(0.0, 0.0, 40.0, 40.0)) }),
    );
    assert_eq!(members(&s, g), small, "the last go");
    assert_eq!(undo_len(&s), steps + 2);
    run(&mut s, "object.scale", json!({ "ids": [g], "factor": 2.0 }));
    assert!(members(&s, g).len() > small.len());
    assert_eq!(undo_len(&s), steps + 3);
    let copy = members(&s, g)[1];
    refused_with(
        &mut s,
        "object.delete",
        json!({ "ids": [copy] }),
        COPIES_SELF,
    );
}

#[test]
fn the_kinds_refuse_each_others_commands() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, None));
    let e = rect(&mut s, "e", 300.0, 300.0, 10.0, 10.0);
    let arrange = group_id(&run(
        &mut s,
        "group.auto_arrange",
        json!({ "ids": [e], "frame": { "x": 300.0, "y": 300.0, "w": 50.0, "h": 50.0 } }),
    ));
    let x = rect(&mut s, "x", 400.0, 400.0, 10.0, 10.0);
    let y = rect(&mut s, "y", 420.0, 400.0, 10.0, 10.0);
    let plain = group_id(&run(&mut s, "object.group", json!({ "ids": [x, y] })));
    let says = |s: &mut Session, id: &str, params: Value, text: String| {
        let doc = snapshot(s);
        let steps = undo_len(s);
        let e = try_run(s, id, params).expect_err(id);
        assert_eq!(refusal(e), text, "{id}");
        assert!(snapshot(s) == doc, "{id} changed nothing");
        assert_eq!(undo_len(s), steps);
    };
    let copy_text = format!("{g} is an Auto-copy group; change it with group.set_auto_copy");
    says(
        &mut s,
        "group.set_auto_arrange",
        json!({ "group_id": g, "spacing_mm": 2.0 }),
        copy_text.clone(),
    );
    says(
        &mut s,
        "group.set_auto_arrange",
        json!({ "group_id": g, "plain": true }),
        format!("{g} is an Auto-copy group; turn it into a normal group with group.make_plain"),
    );
    says(
        &mut s,
        "group.auto_arrange",
        json!({ "group_id": g }),
        copy_text,
    );
    says(
        &mut s,
        "group.set_auto_copy",
        json!({ "group_id": arrange, "count": 3 }),
        format!("{arrange} is an Auto-arrange group; change it with group.set_auto_arrange"),
    );
    says(
        &mut s,
        "group.set_auto_copy",
        json!({ "group_id": plain, "count": 3 }),
        format!("{plain} is not an Auto-copy group; make one with group.auto_copy"),
    );
}

#[test]
fn a_count_out_of_range_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, None));
    for count in [0, 501] {
        refused_with(
            &mut s,
            "group.set_auto_copy",
            json!({ "group_id": g, "count": count }),
            TOO_MANY,
        );
    }
    let steps = undo_len(&s);
    assert!(matches!(
        try_run(
            &mut s,
            "group.set_auto_copy",
            json!({ "group_id": g, "count": 9, "as_many_as_fit": true }),
        ),
        Err(CommandError::InvalidParams(_))
    ));
    assert_eq!(undo_len(&s), steps);
    assert_eq!(members(&s, g).len(), 21);
}

#[test]
fn turning_one_copy_turns_them_all() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 20.0, 10.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, None));
    let copy = members(&s, g)[2];
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [copy], "degrees": 45.0 }),
    );
    let m = members(&s, g);
    assert!(m.contains(&copy));
    for id in m {
        assert!(close(own_angle(&s, g, id), 45.0), "{id}");
    }
    // Copies the group turned keep their quarter turn on top: in a frame
    // 16 mm wide a 20 x 10 copy fits only turned, and a half turn keeps
    // its size.
    let b = rect(&mut s, "b", 300.0, 300.0, 20.0, 10.0);
    let h = group_id(&run(
        &mut s,
        "group.auto_copy",
        json!({ "id": b, "frame": { "x": 300.0, "y": 0.0, "w": 16.0, "h": 120.0 }, "spacing_mm": 0.0 }),
    ));
    let copy = members(&s, h)[2];
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [copy], "degrees": 180.0 }),
    );
    let m = members(&s, h);
    assert_eq!(
        settings(&s, h).turned,
        m.iter().map(|u| ObjectId(*u)).collect::<Vec<_>>()
    );
    for id in m {
        assert!(close(own_angle(&s, h, id), 180.0), "{id}");
        let r = s
            .doc()
            .document
            .get(ObjectId(id))
            .unwrap()
            .transform
            .rotation_deg;
        assert!(close(r, 270.0), "{id}: {r}");
    }
}

#[test]
fn mirroring_or_hiding_one_member_does_it_to_all() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, Some(5)));
    let copy = members(&s, g)[3];
    run(
        &mut s,
        "object.mirror",
        json!({ "ids": [copy], "axis": "horizontal" }),
    );
    for id in members(&s, g) {
        let o = s.doc().document.get(ObjectId(id)).unwrap();
        assert!(o.transform.mirror, "{id}");
    }
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [copy], "visible": false }),
    );
    for id in members(&s, g) {
        assert!(!s.doc().document.get(ObjectId(id)).unwrap().visible, "{id}");
    }
}

/// A group source of `a` (10 x 10) and `b` (5 x 5) to its right, copied
/// into `FRAME` without turning: (group, source group, a, b).
fn group_copies(s: &mut Session) -> (u64, u64, u64, u64) {
    let a = rect(s, "a", 200.0, 200.0, 10.0, 10.0);
    let b = rect(s, "b", 212.0, 200.0, 5.0, 5.0);
    let p = group_id(&run(s, "object.group", json!({ "ids": [a, b] })));
    let g = group_id(&run(
        s,
        "group.auto_copy",
        json!({ "id": p, "frame": frame_json(FRAME), "allow_turning": false }),
    ));
    (g, p, a, b)
}

/// The object of `unit` linked with `of` (its counterpart).
fn counterpart(s: &Session, unit: u64, of: u64) -> u64 {
    let set = link_group(s, of);
    objects_of(s, unit)
        .into_iter()
        .find(|o| link_group(s, *o) == set)
        .unwrap()
}

fn centre(s: &Session, id: u64) -> kurbo::Point {
    s.doc()
        .document
        .get(ObjectId(id))
        .unwrap()
        .transform
        .center_mm
}

#[test]
fn one_object_turned_inside_a_group_copy_turns_in_all() {
    let d = dirs();
    let mut s = session(&d);
    let (g, _, a, b) = group_copies(&mut s);
    // The source's objects change order: pairs go by linked set.
    run(
        &mut s,
        "object.reorder",
        json!({ "ids": [a], "to": "front" }),
    );
    run(
        &mut s,
        "object.reorder",
        json!({ "ids": [a], "to": "back" }),
    );
    run(
        &mut s,
        "object.reorder",
        json!({ "ids": [a], "to": "front" }),
    );
    let offset = centre(&s, b) - centre(&s, a);
    let unit = members(&s, g)[2];
    let b2 = counterpart(&s, unit, b);
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [b2], "degrees": 30.0 }),
    );
    let m = members(&s, g);
    assert!(m.len() > 1);
    for u in &m {
        let (au, bu) = (counterpart(&s, *u, a), counterpart(&s, *u, b));
        assert!(close(own_angle(&s, g, bu), 30.0), "{u}");
        assert!(close(own_angle(&s, g, au), 0.0), "{u}");
        let o = centre(&s, bu) - centre(&s, au);
        assert!((o - offset).hypot() < 1e-6, "{u}: {o:?} vs {offset:?}");
    }
    // A shape edit of one a: every a gets it, and the count follows.
    let before = m.len();
    let a3 = counterpart(&s, m[1], a);
    run(
        &mut s,
        "shape.scale",
        json!({ "id": a3, "shapes": [{ "shape": 1 }], "factor": 2.0 }),
    );
    let m = members(&s, g);
    assert!(m.len() < before, "{} then {}", before, m.len());
    let knife = knife_of(&s);
    let size = |s: &Session, id: u64| {
        arrange_bounds(s.doc().document.get(ObjectId(id)).unwrap(), knife)
            .unwrap()
            .size()
    };
    let want = size(&s, a);
    assert!(want.width > 19.0, "{want:?}");
    for u in &m {
        let got = size(&s, counterpart(&s, *u, a));
        assert!(
            (got.width - want.width).abs() < 1e-6 && (got.height - want.height).abs() < 1e-6,
            "{u}: {got:?}"
        );
    }
    // One object of a copy is placed by the group; a whole copy cannot
    // turn, mirror or scale.
    let unit = m[1];
    let bu = counterpart(&s, unit, b);
    refused_with(
        &mut s,
        "object.move",
        json!({ "ids": [bu], "dx_mm": 1.0 }),
        flatcraft_engine::auto_group::texts(flatcraft_engine::auto_group::Kind::Copy).member_placed,
    );
    refused_with(
        &mut s,
        "object.rotate",
        json!({ "ids": [unit], "degrees": 90.0 }),
        UNIT_SHAPE,
    );
    refused_with(
        &mut s,
        "object.mirror",
        json!({ "ids": [unit], "axis": "horizontal" }),
        UNIT_SHAPE,
    );
    refused_with(
        &mut s,
        "object.scale",
        json!({ "ids": [unit], "factor": 2.0 }),
        UNIT_SHAPE,
    );
}

#[test]
fn deleting_one_copy_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let x = rect(&mut s, "x", 300.0, 300.0, 10.0, 10.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, None));
    let m = members(&s, g);
    run(&mut s, "object.copy", json!({ "ids": [x] }));
    for id in ["object.delete", "object.cut"] {
        refused_with(&mut s, id, json!({ "ids": [m[4]] }), COPIES_SELF);
        assert_eq!(members(&s, g), m);
    }
    // The refused cut left the clipboard alone.
    assert_eq!(state(&mut s)["clipboard"]["count"], 1);
    let pasted = run(&mut s, "object.paste", json!({}));
    let names: Vec<String> = ids(&pasted["ids"])
        .into_iter()
        .map(|id| s.doc().document.get(ObjectId(id)).unwrap().name.clone())
        .collect();
    assert_eq!(names, vec!["x".to_string()]);
    refused_with(&mut s, "object.delete", json!({ "ids": [a] }), COPIES_SELF);
}

#[test]
fn deleting_one_object_of_a_group_copy_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    let (g, _, _, b) = group_copies(&mut s);
    let unit = members(&s, g)[1];
    let bu = counterpart(&s, unit, b);
    refused_with(&mut s, "object.delete", json!({ "ids": [bu] }), COPIES_SELF);
}

#[test]
fn deleting_the_whole_group_works() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, None));
    let objects = objects_of(&s, g);
    run(&mut s, "object.delete", json!({ "ids": [g] }));
    let doc = &s.doc().document;
    assert!(doc.group_node(ObjectId(g)).is_none());
    assert!(objects.iter().all(|o| doc.get(ObjectId(*o)).is_none()));
}

#[test]
fn a_copy_taken_out_stays_linked_and_the_group_refills() {
    for count in [None, Some(9)] {
        let d = dirs();
        let mut s = session(&d);
        let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
        let g = group_id(&copy_group(&mut s, a, FRAME, count));
        let m = members(&s, g);
        let last = *m.last().unwrap();
        run(
            &mut s,
            "object.move_to_group",
            json!({ "ids": [last], "group_id": null, "moved_by_mm": [0.0, 200.0] }),
        );
        let tree = s.doc().document.tree();
        assert_eq!(tree.parent(ObjectId(last)), None, "{count:?}");
        assert_eq!(link_group(&s, last), link_group(&s, a), "{count:?}");
        let now = members(&s, g);
        assert!(!now.contains(&last));
        assert_eq!(now.len(), m.len(), "{count:?}");
        if count.is_some() {
            assert_eq!(now.len(), 9);
        }
    }
}

#[test]
fn the_source_cannot_leave() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, None));
    refused_with(
        &mut s,
        "object.move_to_group",
        json!({ "ids": [a], "group_id": null }),
        COPIES_SELF,
    );
    refused_with(&mut s, "object.ungroup", json!({ "ids": [a] }), COPIES_SELF);
    assert_eq!(members(&s, g)[0], a);
}

#[test]
fn nothing_else_joins() {
    let d = dirs();
    let mut s = session(&d);
    let (g, _, _, _) = group_copies(&mut s);
    let x = rect(&mut s, "x", 300.0, 300.0, 10.0, 10.0);
    let y = rect(&mut s, "y", 330.0, 300.0, 10.0, 10.0);
    let h = group_id(&copy_group(
        &mut s,
        y,
        Rect::new(300.0, 350.0, 400.0, 400.0),
        None,
    ));
    let m = members(&s, g);
    let one = members(&s, h);
    refused_with(
        &mut s,
        "object.move_to_group",
        json!({ "ids": [x], "group_id": g }),
        ONLY_OWN,
    );
    run(&mut s, "object.copy", json!({ "ids": [x] }));
    refused_with(&mut s, "object.paste", json!({ "group_id": g }), ONLY_OWN);
    refused_with(
        &mut s,
        "object.duplicate",
        json!({ "ids": [one[1]] }),
        ONLY_OWN,
    );
    refused_with(
        &mut s,
        "object.offset",
        json!({ "ids": [one[1]], "distance_mm": 2.0 }),
        ONLY_OWN,
    );
    refused_with(
        &mut s,
        "object.group",
        json!({ "ids": [one[1], one[2]] }),
        ONLY_OWN,
    );
    refused_with(&mut s, "object.ungroup", json!({ "ids": [m[1]] }), ONLY_OWN);
    assert_eq!(members(&s, g), m);
    assert_eq!(members(&s, h), one);
}

#[test]
fn unlinking_a_member_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, None));
    let copy = members(&s, g)[3];
    refused_with(
        &mut s,
        "object.unlink_copies",
        json!({ "ids": [copy] }),
        LINKS_STAY,
    );
}

#[test]
fn ungroup_leaves_linked_copies() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, None));
    let m = members(&s, g);
    run(&mut s, "object.ungroup", json!({ "ids": [g] }));
    assert!(s.doc().document.group_node(ObjectId(g)).is_none());
    let set = link_group(&s, a);
    assert!(set.is_some());
    for id in m {
        assert_eq!(link_group(&s, id), set, "{id}");
        assert_eq!(s.doc().document.tree().parent(ObjectId(id)), None);
    }
}

/// The box of what is cut of object `id`.
fn cut_box(s: &Session, id: u64) -> Rect {
    arrange_bounds(s.doc().document.get(ObjectId(id)).unwrap(), knife_of(s)).unwrap()
}

/// A group source of `a` (the object given) and a 5 x 5 `b` to its right,
/// copied into `FRAME` without turning: (group, b).
fn copies_with(s: &mut Session, a: u64) -> (u64, u64) {
    let b = rect(s, "b", 230.0, 200.0, 5.0, 5.0);
    let p = group_id(&run(s, "object.group", json!({ "ids": [a, b] })));
    let g = group_id(&run(
        s,
        "group.auto_copy",
        json!({ "id": p, "frame": frame_json(FRAME), "allow_turning": false }),
    ));
    (g, b)
}

/// How `of` lies against `from` in every unit of `g`: the centre of the
/// cut box of `of`'s counterpart minus the centre of `from`'s.
fn offsets(s: &Session, g: u64, of: u64, from: u64) -> Vec<kurbo::Vec2> {
    members(s, g)
        .into_iter()
        .map(|u| {
            cut_box(s, counterpart(s, u, of)).center()
                - cut_box(s, counterpart(s, u, from)).center()
        })
        .collect()
}

fn all_alike(v: &[kurbo::Vec2]) -> bool {
    v.iter().all(|o| (*o - v[0]).hypot() < 1e-6)
}

#[test]
fn reloading_an_object_of_a_group_source_changes_every_copy() {
    let d = dirs();
    let mut s = session(&d);
    let file = d.out.path().join("a.svg");
    let svg = |x: f64, w: f64| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path d="M {x} {x} h {w} v {w} h -{w} Z"/></svg>"#
        )
    };
    std::fs::write(&file, svg(0.0, 10.0)).unwrap();
    let a = run(&mut s, "object.import", json!({ "path": file }))["id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "object.move",
        json!({ "ids": [a], "x_mm": 200.0, "y_mm": 200.0 }),
    );
    let (g, b) = copies_with(&mut s, a);
    assert!(members(&s, g).len() >= 3);
    // The square moves 2 mm into its page and grows to 12 mm.
    std::fs::write(&file, svg(2.0, 12.0)).unwrap();
    let f = std::fs::File::options().write(true).open(&file).unwrap();
    f.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60))
        .unwrap();
    let steps = undo_len(&s);
    run(&mut s, "object.reload", json!({ "ids": [a] }));
    assert_eq!(undo_len(&s), steps + 1);
    let m = members(&s, g);
    assert!(m.len() >= 3, "{m:?}");
    for u in &m {
        let size = cut_box(&s, counterpart(&s, *u, a)).size();
        assert!((size.width - 12.0).abs() < 0.01, "{u}: {size:?}");
    }
    assert!(
        all_alike(&offsets(&s, g, a, b)),
        "{:?}",
        offsets(&s, g, a, b)
    );
}

#[test]
fn mirroring_an_object_with_an_off_centre_box_in_a_group_copy() {
    let d = dirs();
    let mut s = blade_session(&d, 0.9);
    run(&mut s, "job.set_plotter", json!({ "id": "blade" }));
    // A 20 x 10 mm rectangle with a 0.3 mm sliver 25 mm from its left,
    // too thin for a 0.9 mm blade: the cut box sits left of the centre.
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="25mm" height="10mm" viewBox="0 0 25 10"><path d="M 0 0 H 20 V 10 H 0 Z M 24.7 2.5 H 25 V 7.5 H 24.7 Z"/></svg>"#;
    let a = run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg, "name": "a" }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "object.move",
        json!({ "ids": [a], "x_mm": 200.0, "y_mm": 200.0 }),
    );
    let (g, b) = copies_with(&mut s, a);
    let m = members(&s, g);
    assert!(m.len() >= 3);
    let was = offsets(&s, g, a, b);
    assert!(all_alike(&was));
    let o = s.doc().document.get(ObjectId(a)).unwrap();
    assert!(
        (cut_box(&s, a).center() - o.transform.center_mm).hypot() > 1.0,
        "off centre {:?} {:?}",
        cut_box(&s, a),
        o.transform.center_mm
    );
    let a2 = counterpart(&s, m[2], a);
    run(
        &mut s,
        "object.mirror",
        json!({ "ids": [a2], "axis": "horizontal" }),
    );
    let m = members(&s, g);
    for u in &m {
        let o = s
            .doc()
            .document
            .get(ObjectId(counterpart(&s, *u, a)))
            .unwrap();
        assert!(o.transform.mirror, "{u}");
    }
    let now = offsets(&s, g, a, b);
    assert!(all_alike(&now), "{now:?}");
    assert!(
        (now[0] - was[0]).hypot() < 1e-6,
        "the cut boxes stay: {now:?} {was:?}"
    );
    // A scale of one object about a point other than its centre is refused:
    // its linked copies would scale about their own centres.
    let m = members(&s, g);
    let a3 = counterpart(&s, m[1], a);
    refused_with(
        &mut s,
        "object.scale",
        json!({ "ids": [a3], "factor": 2.0, "anchor": "top_left" }),
        UNIT_SHAPE,
    );
    // The default anchor is the centre of the cut box, which is not the
    // object's centre here: refused too.
    refused_with(
        &mut s,
        "object.scale",
        json!({ "ids": [a3], "factor": 2.0 }),
        UNIT_SHAPE,
    );
}

#[test]
fn a_group_of_linked_twins_is_refused_as_a_source() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let twin = ids(&run(
        &mut s,
        "object.copies",
        json!({ "id": a, "count": 1, "linked": true }),
    )["ids"])[0];
    let p = group_id(&run(&mut s, "object.group", json!({ "ids": [a, twin] })));
    refused_with(
        &mut s,
        "group.auto_copy",
        json!({ "id": p, "frame": frame_json(FRAME) }),
        LINKED_TWINS,
    );
}

#[test]
fn a_command_next_to_500_copies_of_five_objects_still_runs() {
    // The setup checks that 500 copies of five objects stand and that the moves
    // next to them are accepted. The time is not asked here; see
    // `a_command_next_to_500_copies_of_five_objects_stays_quick`.
    let _ = time_next_to_copies(None);
}

#[test]
#[ignore = "speed test, run by hand: cargo test -p flatcraft-engine --test all auto_copy:: -- --ignored"]
fn a_command_next_to_500_copies_of_five_objects_stays_quick() {
    // The cost grows with the copies, not with their square: ten times
    // the copies may cost about ten times as much, never a hundred. The
    // two runs share the machine, so a slow test machine slows both.
    let few = time_next_to_copies(Some(50));
    let many = time_next_to_copies(None);
    let ratio = many.as_secs_f64() / few.as_secs_f64().max(1e-6);
    assert!(
        ratio < MAX_RATIO,
        "{many:?} next to 500 copies, {few:?} next to 50: {ratio:.1} times"
    );
    // A far looser bound in time, for a check that becomes slow for
    // every count alike.
    assert!(
        many < std::time::Duration::from_millis(MAX_MS),
        "{many:?} per command"
    );
}

/// The shortest time of a small move away from an Auto-copy group of a
/// five-object source with `count` copies (`None`: as many as fit, 500):
/// the guard and the unit sync run on every command.
fn time_next_to_copies(count: Option<u32>) -> std::time::Duration {
    let d = dirs();
    let mut s = session(&d);
    let parts: Vec<u64> = (0..5)
        .map(|k| rect(&mut s, "p", 900.0 + 1.5 * f64::from(k), 900.0, 1.0, 1.0))
        .collect();
    let p = group_id(&run(&mut s, "object.group", json!({ "ids": parts })));
    let far = rect(&mut s, "far", 1500.0, 1500.0, 5.0, 5.0);
    let g = group_id(&run(
        &mut s,
        "group.auto_copy",
        json!({ "id": p, "frame": { "x": 0.0, "y": 0.0, "w": 300.0, "h": 300.0 }, "spacing_mm": 0.5, "count": count }),
    ));
    let n = count.unwrap_or(500) as usize;
    assert_eq!(members(&s, g).len(), n);
    assert_eq!(objects_of(&s, g).len(), 5 * n);
    // Warm up, then keep the quickest of a few runs: it holds the least
    // of whatever else the machine does.
    run(&mut s, "object.move", json!({ "ids": [far], "dx_mm": 1.0 }));
    (0..5)
        .map(|_| {
            let start = std::time::Instant::now();
            run(&mut s, "object.move", json!({ "ids": [far], "dx_mm": 1.0 }));
            start.elapsed()
        })
        .min()
        .unwrap()
}

/// How many times longer a command next to 500 copies may take than next
/// to 50. It is about 10 when the cost follows the copies; a cost that
/// follows their square would give about 100.
const MAX_RATIO: f64 = 40.0;

/// The time one command may take next to 500 copies of five objects, ms.
/// It takes about 15 ms in a test build; the bound only catches a cost
/// many hundred times too high, so slow test machines pass.
const MAX_MS: u64 = 5000;

#[test]
fn a_refused_change_keeps_the_selection() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let x = rect(&mut s, "x", 300.0, 300.0, 10.0, 10.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, None));
    run(&mut s, "object.select", json!({ "ids": [x] }));
    run(&mut s, "object.copy", json!({}));
    refused_with(&mut s, "object.paste", json!({ "group_id": g }), ONLY_OWN);
    let sel: Vec<u64> = s.doc().selection.iter().map(|o| o.0).collect();
    assert_eq!(sel, vec![x]);
}

#[test]
fn the_whole_group_moves_duplicates_and_pastes() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, None));
    let m = members(&s, g);
    let frame = settings(&s, g).frame;
    run(&mut s, "object.move", json!({ "ids": [g], "dy_mm": 100.0 }));
    assert_eq!(settings(&s, g).frame, frame + kurbo::Vec2::new(0.0, 100.0));
    assert_eq!(members(&s, g), m);
    let groups = |s: &Session| {
        s.doc()
            .document
            .groups
            .iter()
            .filter(|n| n.auto_arrange.as_ref().is_some_and(|a| a.copies.is_some()))
            .count()
    };
    run(&mut s, "object.duplicate", json!({ "ids": [g] }));
    assert_eq!(groups(&s), 2);
    assert_eq!(members(&s, g), m);
    run(&mut s, "object.cut", json!({ "ids": [g] }));
    assert_eq!(groups(&s), 1);
    run(&mut s, "object.paste", json!({}));
    assert_eq!(groups(&s), 2);
}

#[test]
fn a_plotter_change_recounts() {
    let d = dirs();
    let mut s = blade_session(&d, 0.9);
    // A 20 x 10 mm rectangle with a 0.3 mm sliver 25 mm from its left: a
    // 0.25 mm blade cuts the sliver (25 mm wide), a 0.9 mm blade does not.
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="25mm" height="10mm" viewBox="0 0 25 10"><path d="M 0 0 H 20 V 10 H 0 Z M 24.7 2.5 H 25 V 7.5 H 24.7 Z"/></svg>"#;
    let a = run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg, "name": "a" }),
    )["id"]
        .as_u64()
        .unwrap();
    let g = group_id(&run(
        &mut s,
        "group.auto_copy",
        json!({ "id": a, "frame": { "x": 0.0, "y": 0.0, "w": 100.0, "h": 10.0 }, "allow_turning": false }),
    ));
    assert_eq!(members(&s, g).len(), 3);
    run(&mut s, "job.set_plotter", json!({ "id": "blade" }));
    assert_eq!(members(&s, g).len(), 4);
}

#[test]
fn undo_and_redo_after_a_refusal_and_a_copy_taken_out() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, None));
    let m = members(&s, g);
    refused_with(
        &mut s,
        "object.delete",
        json!({ "ids": [m[3]] }),
        COPIES_SELF,
    );
    let last = *m.last().unwrap();
    run(
        &mut s,
        "object.move_to_group",
        json!({ "ids": [last], "group_id": null, "moved_by_mm": [0.0, 200.0] }),
    );
    let refilled = members(&s, g);
    assert!(!refilled.contains(&last));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(members(&s, g), m);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(members(&s, g), refilled);
    // The guard still holds after undo and redo.
    refused_with(
        &mut s,
        "object.delete",
        json!({ "ids": [m[3]] }),
        COPIES_SELF,
    );
}

/// The linked sets (`link_group`) of the objects of `id`, each once, in
/// the order of their first object.
fn sets_of(s: &Session, id: u64) -> Vec<Option<u64>> {
    let mut out = Vec::new();
    for o in objects_of(s, id) {
        let set = link_group(s, o);
        if !out.contains(&set) {
            out.push(set);
        }
    }
    out
}

/// An Auto-copy group of 4 copies of a 10 x 10 mm rectangle, its source
/// last in group order (a missing remap would mend the source to the
/// first member). Returns the group and the source.
fn four_copies_source_last(s: &mut Session) -> (u64, u64) {
    let a = rect(s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(s, a, FRAME, Some(4)));
    run(s, "object.reorder", json!({ "ids": [a], "to": "front" }));
    let m = members(s, g);
    assert_eq!(m.len(), 4);
    assert_eq!(*m.last().unwrap(), a, "the source is last");
    assert_eq!(settings(s, g).copies.unwrap().source.0, a);
    (g, a)
}

/// `g2` is an Auto-copy group like `g`: as many members, its source at
/// the place of `g`'s source, and its members in one linked set of their
/// own.
fn a_new_set_like(s: &Session, g: u64, g2: u64) {
    let (m, m2) = (members(s, g), members(s, g2));
    assert_eq!(m2.len(), m.len());
    let src = settings(s, g).copies.unwrap().source.0;
    let src2 = settings(s, g2).copies.unwrap().source.0;
    let at = m.iter().position(|u| *u == src).unwrap();
    assert_eq!(m2[at], src2, "the source is the copy of the source");
    let (sets, sets2) = (sets_of(s, g), sets_of(s, g2));
    assert_eq!(sets.len(), 1);
    assert_eq!(sets2.len(), 1, "{sets2:?}");
    assert!(sets2[0].is_some());
    assert_ne!(sets2[0], sets[0], "a set of its own");
}

#[test]
fn a_duplicated_auto_copy_group_is_a_new_linked_set() {
    let d = dirs();
    let mut s = session(&d);
    let (g, _) = four_copies_source_last(&mut s);
    let sizes: Vec<Rect> = members(&s, g).iter().map(|u| unit_box(&s, *u)).collect();
    let r = run(&mut s, "object.duplicate", json!({ "ids": [g] }));
    let g2 = ids(&r["ids"])[0];
    a_new_set_like(&s, g, g2);
    assert_eq!(members(&s, g).len(), 4, "the original keeps its count");
    let one = members(&s, g2)[0];
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [one], "factor": 1.5 }),
    );
    let after: Vec<Rect> = members(&s, g).iter().map(|u| unit_box(&s, *u)).collect();
    for (b, a) in sizes.iter().zip(&after) {
        assert!((b.width() - a.width()).abs() < 1e-9, "{b:?} vs {a:?}");
        assert!((b.height() - a.height()).abs() < 1e-9, "{b:?} vs {a:?}");
    }
}

#[test]
fn a_duplicated_group_source_gets_one_new_set_per_object() {
    let d = dirs();
    let mut s = session(&d);
    let (g, _, a, b) = group_copies(&mut s);
    let r = run(&mut s, "object.duplicate", json!({ "ids": [g] }));
    let g2 = ids(&r["ids"])[0];
    let (m, m2) = (members(&s, g), members(&s, g2));
    assert_eq!(m2.len(), m.len());
    let (la, lb) = (link_group(&s, a), link_group(&s, b));
    let first = objects_of(&s, m2[0]);
    let (la2, lb2) = (link_group(&s, first[0]), link_group(&s, first[1]));
    assert!(la2.is_some() && lb2.is_some());
    assert_ne!(la2, lb2);
    for l in [la2, lb2] {
        assert!(l != la && l != lb, "{l:?} is a new set");
    }
    for unit in &m2 {
        let objects = objects_of(&s, *unit);
        assert_eq!(objects.len(), 2, "{unit}");
        assert_eq!(link_group(&s, objects[0]), la2, "{unit}");
        assert_eq!(link_group(&s, objects[1]), lb2, "{unit}");
    }
    assert_eq!(settings(&s, g2).copies.unwrap().source.0, m2[0]);
}

#[test]
fn rows_of_an_auto_copy_group_are_new_sets_also_unlinked() {
    for linked in [false, true] {
        let d = dirs();
        let mut s = session(&d);
        let (g, _) = four_copies_source_last(&mut s);
        let set = sets_of(&s, g);
        let r = run(
            &mut s,
            "object.copies",
            json!({ "id": g, "count": 2, "linked": linked }),
        );
        let rows = ids(&r["ids"]);
        assert_eq!(rows.len(), 2);
        for g2 in &rows {
            a_new_set_like(&s, g, *g2);
        }
        assert_ne!(
            sets_of(&s, rows[0]),
            sets_of(&s, rows[1]),
            "linked {linked}"
        );
        assert_eq!(sets_of(&s, g), set, "the original keeps its set");
        assert_eq!(members(&s, g).len(), 4);
    }
}

#[test]
fn a_pasted_auto_copy_group_in_the_same_document_is_a_new_set() {
    let d = dirs();
    let mut s = session(&d);
    let (g, _) = four_copies_source_last(&mut s);
    run(&mut s, "object.copy", json!({ "ids": [g] }));
    let r = run(&mut s, "object.paste", json!({}));
    let g2 = ids(&r["ids"])[0];
    a_new_set_like(&s, g, g2);
    assert_eq!(members(&s, g).len(), 4, "the original keeps its count");
}

#[test]
fn a_copy_picked_alone_pastes_as_a_linked_copy() {
    let d = dirs();
    let mut s = session(&d);
    let (g, _) = four_copies_source_last(&mut s);
    let one = members(&s, g)[1];
    run(&mut s, "object.copy", json!({ "ids": [one] }));
    let r = run(&mut s, "object.paste", json!({}));
    let pasted = ids(&r["ids"])[0];
    let doc = &s.doc().document;
    assert_eq!(doc.get(ObjectId(pasted)).unwrap().parent, None, "top level");
    assert_eq!(link_group(&s, pasted), link_group(&s, one), "joins the set");
    assert_eq!(members(&s, g).len(), 4);
}

/// The one Auto-copy group within `id` (itself or one nested in it).
fn copy_group_in(s: &Session, id: u64) -> u64 {
    let doc = &s.doc().document;
    let tree = doc.tree();
    let found: Vec<u64> = doc
        .groups
        .iter()
        .filter(|g| tree.is_auto_copy(g.id) && tree.within(g.id, ObjectId(id)))
        .map(|g| g.id.0)
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    found[0]
}

#[test]
fn duplicates_of_an_auto_copy_group_each_get_a_set() {
    let d = dirs();
    let mut s = session(&d);
    let (g, _) = four_copies_source_last(&mut s);
    let r = run(
        &mut s,
        "object.duplicate",
        json!({ "ids": [g], "count": 2 }),
    );
    let new = ids(&r["ids"]);
    assert_eq!(new.len(), 2);
    for g2 in &new {
        a_new_set_like(&s, g, *g2);
    }
    assert_ne!(sets_of(&s, new[0]), sets_of(&s, new[1]));
}

#[test]
fn a_plain_group_holding_an_auto_copy_group_copies_it_as_a_new_set() {
    let d = dirs();
    let mut s = session(&d);
    let (g, _) = four_copies_source_last(&mut s);
    let other = rect(&mut s, "o", 150.0, 150.0, 10.0, 10.0);
    let outer = group_id(&run(&mut s, "object.group", json!({ "ids": [g, other] })));
    let r = run(&mut s, "object.duplicate", json!({ "ids": [outer] }));
    let g2 = copy_group_in(&s, ids(&r["ids"])[0]);
    a_new_set_like(&s, g, g2);
    run(&mut s, "object.copy", json!({ "ids": [outer] }));
    let r = run(&mut s, "object.paste", json!({}));
    let g3 = copy_group_in(&s, ids(&r["ids"])[0]);
    a_new_set_like(&s, g, g3);
    assert_ne!(sets_of(&s, g2), sets_of(&s, g3));
}

#[test]
fn every_paste_of_an_auto_copy_group_is_a_new_set() {
    let d = dirs();
    let mut s = session(&d);
    let (g, _) = four_copies_source_last(&mut s);
    let plain = {
        let a = rect(&mut s, "p", 300.0, 10.0, 5.0, 5.0);
        let b = rect(&mut s, "q", 310.0, 10.0, 5.0, 5.0);
        group_id(&run(&mut s, "object.group", json!({ "ids": [a, b] })))
    };
    run(&mut s, "object.copy", json!({ "ids": [g] }));
    let in_place = ids(&run(&mut s, "object.paste", json!({ "in_place": true }))["ids"])[0];
    a_new_set_like(&s, g, in_place);
    let r = run(&mut s, "object.paste", json!({ "group_id": plain }));
    let into = ids(&r["ids"])[0];
    assert_eq!(
        s.doc().document.group_node(ObjectId(into)).unwrap().parent,
        Some(ObjectId(plain))
    );
    a_new_set_like(&s, g, into);
    assert_ne!(sets_of(&s, in_place), sets_of(&s, into));
    // Into another document.
    run(&mut s, "document.new", json!({}));
    let other = ids(&run(&mut s, "object.paste", json!({}))["ids"])[0];
    let m = members(&s, other);
    assert_eq!(m.len(), 4);
    let src = settings(&s, other).copies.unwrap().source.0;
    assert_eq!(*m.last().unwrap(), src);
    assert_eq!(sets_of(&s, other).len(), 1);
    assert!(sets_of(&s, other)[0].is_some());
}

#[test]
fn a_cut_auto_copy_group_pastes_back_whole() {
    let d = dirs();
    let mut s = session(&d);
    let (g, a) = four_copies_source_last(&mut s);
    let set = link_group(&s, a);
    run(&mut s, "object.cut", json!({ "ids": [g] }));
    assert!(s.doc().document.group_node(ObjectId(g)).is_none());
    let g2 = ids(&run(&mut s, "object.paste", json!({}))["ids"])[0];
    let m = members(&s, g2);
    assert_eq!(m.len(), 4);
    assert_eq!(
        settings(&s, g2).copies.unwrap().source.0,
        *m.last().unwrap()
    );
    let sets = sets_of(&s, g2);
    assert_eq!(sets.len(), 1);
    assert!(sets[0].is_some());
    assert!(set.is_some());
}

#[test]
fn a_copied_group_keeps_its_sets_and_source_after_save_and_reopen() {
    let d = dirs();
    let mut s = session(&d);
    let (g, _) = four_copies_source_last(&mut s);
    let g2 = ids(&run(&mut s, "object.duplicate", json!({ "ids": [g] }))["ids"])[0];
    let path = d.out.path().join("sets.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let mut fresh = session(&d);
    run(&mut fresh, "project.open", json!({ "path": path }));
    a_new_set_like(&fresh, g, g2);
    assert_eq!(settings(&fresh, g2), settings(&s, g2));
    run(
        &mut fresh,
        "group.set_auto_copy",
        json!({ "group_id": g2, "count": 6 }),
    );
    assert_eq!(members(&fresh, g2).len(), 6);
    assert_eq!(sets_of(&fresh, g2), sets_of(&s, g2), "the sets stay");
}

#[test]
fn circular_copies_of_a_whole_auto_copy_group_are_refused() {
    for linked in [false, true] {
        let d = dirs();
        let mut s = session(&d);
        let (g, _) = four_copies_source_last(&mut s);
        let doc = snapshot(&s);
        let steps = undo_len(&s);
        let r = try_run(
            &mut s,
            "object.circular_copies",
            json!({ "ids": [g], "count": 3, "linked": linked }),
        );
        assert!(matches!(r, Err(CommandError::Refused(_))), "{r:?}");
        assert!(snapshot(&s) == doc, "linked {linked}: nothing changed");
        assert_eq!(undo_len(&s), steps);
    }
}

/// Every object's transform, in document order.
fn transforms(s: &Session) -> Vec<(u64, flatcraft_core::transform::Transform)> {
    s.doc()
        .document
        .objects
        .iter()
        .map(|o| (o.id.0, o.transform))
        .collect()
}

fn group_name(s: &Session, g: u64) -> String {
    s.doc()
        .document
        .group_node(ObjectId(g))
        .unwrap()
        .name
        .clone()
}

fn is_auto(s: &Session, g: u64) -> bool {
    s.doc()
        .document
        .group_node(ObjectId(g))
        .unwrap()
        .auto_arrange
        .is_some()
}

#[test]
fn make_plain_keeps_every_copy_where_it_is() {
    let d = dirs();
    let mut s = session(&d);
    // 30 x 10 in a frame 12 mm wide: every copy is turned by the group.
    let a = rect(&mut s, "a", 200.0, 200.0, 30.0, 10.0);
    let r = run(
        &mut s,
        "group.auto_copy",
        json!({ "id": a, "frame": { "x": 0.0, "y": 0.0, "w": 12.0, "h": 100.0 }, "spacing_mm": 0.0 }),
    );
    let g = group_id(&r);
    let m = members(&s, g);
    assert_eq!(m.len(), 3);
    assert_eq!(settings(&s, g).turned.len(), 3);
    let name = group_name(&s, g);
    let set = link_group(&s, a);
    let before = transforms(&s);
    let value = settings(&s, g);
    let steps = undo_len(&s);
    let out = run(&mut s, "group.make_plain", json!({ "group_id": g }));
    assert_eq!(
        out,
        json!({ "group_id": g, "plain": true, "outside_frame": [] })
    );
    assert_eq!(undo_len(&s), steps + 1, "one undo step");
    // One undo brings the Auto-copy group back as it was.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(settings(&s, g), value);
    assert_eq!(members(&s, g), m);
    assert_eq!(transforms(&s), before);
    run(&mut s, "edit.redo", json!({}));
    assert!(!is_auto(&s, g), "no auto value");
    assert_eq!(group_name(&s, g), name);
    assert_eq!(members(&s, g), m);
    assert_eq!(transforms(&s), before, "every copy stays as it lies");
    for id in &m {
        assert_eq!(link_group(&s, *id), set, "{id} stays linked");
    }
    let st = state(&mut s);
    assert_eq!(st["groups"][0]["id"], g);
    assert!(st["groups"][0].get("auto_copy").is_none());
    assert!(st["groups"][0].get("auto_arrange").is_none());
    // A normal group: one member moves on its own, the others stay.
    let one = m[1];
    let was = unit_box(&s, one);
    let others: Vec<Rect> = [m[0], m[2]].iter().map(|id| unit_box(&s, *id)).collect();
    run(
        &mut s,
        "object.move",
        json!({ "ids": [one], "dx_mm": 50.0 }),
    );
    let now = unit_box(&s, one);
    assert!((now.x0 - was.x0 - 50.0).abs() < 1e-9, "{now:?}");
    let still: Vec<Rect> = [m[0], m[2]].iter().map(|id| unit_box(&s, *id)).collect();
    assert_eq!(still, others);
    assert_eq!(members(&s, g), m, "nobody refills");
    // A copy can go now, and the group is no Auto-copy group any more.
    run(&mut s, "object.delete", json!({ "ids": [m[2]] }));
    assert_eq!(members(&s, g), vec![m[0], m[1]]);
    assert!(matches!(
        try_run(&mut s, "group.set_auto_copy", json!({ "group_id": g, "count": 3 })),
        Err(CommandError::InvalidParams(t)) if t == format!("{g} is not an Auto-copy group; make one with group.auto_copy")
    ));
}

#[test]
fn make_plain_keeps_overflow_copies_under_the_frame() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 20.0, 20.0);
    // 6 fit: 85 / 25 = 3 across, 60 / 25 = 2 down.
    let g = group_id(&copy_group(
        &mut s,
        a,
        Rect::new(0.0, 0.0, 80.0, 55.0),
        Some(9),
    ));
    let waiting: Vec<u64> = settings(&s, g).overflow.iter().map(|o| o.0).collect();
    assert_eq!(waiting.len(), 3);
    assert!(!s.doc().document.overflow_leaves().is_empty());
    let m = members(&s, g);
    let boxes: Vec<Rect> = waiting.iter().map(|id| unit_box(&s, *id)).collect();
    let before = transforms(&s);
    let out = run(&mut s, "group.make_plain", json!({ "group_id": g }));
    assert_eq!(out["group_id"], g);
    assert_eq!(out["plain"], true);
    assert_eq!(ids(&out["outside_frame"]), waiting);
    assert_eq!(members(&s, g), m, "they stay in the group");
    let now: Vec<Rect> = waiting.iter().map(|id| unit_box(&s, *id)).collect();
    assert_eq!(now, boxes, "they stay where they wait");
    assert_eq!(transforms(&s), before);
    assert!(
        s.doc().document.overflow_leaves().is_empty(),
        "they are cut now"
    );
}

#[test]
fn make_plain_works_for_an_auto_arrange_group() {
    let d = dirs();
    let mut s = session(&d);
    // a only fits turned; c does not fit at all and waits.
    let a = rect(&mut s, "a", 200.0, 200.0, 30.0, 10.0);
    let b = rect(&mut s, "b", 240.0, 200.0, 5.0, 5.0);
    let c = rect(&mut s, "c", 260.0, 200.0, 40.0, 40.0);
    let g = group_id(&run(
        &mut s,
        "group.auto_arrange",
        json!({ "ids": [a, b, c], "frame": { "x": 50.0, "y": 50.0, "w": 15.0, "h": 40.0 }, "name": "Stickers" }),
    ));
    let a_turned = settings(&s, g).turned.contains(&ObjectId(a));
    assert!(a_turned);
    assert_eq!(settings(&s, g).overflow, vec![ObjectId(c)]);
    let before = transforms(&s);
    let value = settings(&s, g);
    let steps = undo_len(&s);
    let out = run(&mut s, "group.make_plain", json!({ "group_id": g }));
    assert_eq!(
        out,
        json!({ "group_id": g, "plain": true, "outside_frame": [c] })
    );
    assert_eq!(undo_len(&s), steps + 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(settings(&s, g), value, "one undo brings it back");
    assert_eq!(transforms(&s), before);
    run(&mut s, "edit.redo", json!({}));
    assert!(!is_auto(&s, g));
    assert_eq!(group_name(&s, g), "Stickers");
    assert_eq!(members(&s, g), vec![a, b, c]);
    assert_eq!(transforms(&s), before, "a keeps its quarter turn");
    assert!(s.doc().document.overflow_leaves().is_empty());
    run(&mut s, "object.move", json!({ "ids": [b], "dx_mm": 30.0 }));
    assert_eq!(transforms(&s)[0], before[0], "a stays");
}

#[test]
fn make_plain_refuses_a_plain_group_or_an_object() {
    let d = dirs();
    let mut s = session(&d);
    let x = rect(&mut s, "x", 0.0, 0.0, 10.0, 10.0);
    let y = rect(&mut s, "y", 20.0, 0.0, 10.0, 10.0);
    let plain = group_id(&run(&mut s, "object.group", json!({ "ids": [x, y] })));
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, Some(3)));
    let copy = members(&s, g)[1];
    for id in [plain, x, copy] {
        refused_with(
            &mut s,
            "group.make_plain",
            json!({ "group_id": id }),
            flatcraft_engine::auto_group::NOT_AUTO,
        );
    }
    assert!(matches!(
        try_run(&mut s, "group.make_plain", json!({ "group_id": 99999 })),
        Err(CommandError::NotFound(_))
    ));
}

#[test]
fn a_group_of_one_dissolves() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, Some(1)));
    assert_eq!(members(&s, g), vec![a]);
    let out = run(&mut s, "group.make_plain", json!({ "group_id": g }));
    assert_eq!(
        out,
        json!({ "group_id": null, "plain": true, "outside_frame": [] })
    );
    assert!(s.doc().document.group_node(ObjectId(g)).is_none());
    assert_eq!(s.doc().document.tree().parent(ObjectId(a)), None);
}

#[test]
fn a_lone_turned_member_turns_back_when_its_group_dissolves() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 30.0, 10.0);
    let g = group_id(&run(
        &mut s,
        "group.auto_copy",
        json!({ "id": a, "frame": { "x": 0.0, "y": 0.0, "w": 12.0, "h": 100.0 }, "spacing_mm": 0.0, "count": 1 }),
    ));
    assert_eq!(settings(&s, g).turned, vec![ObjectId(a)]);
    let centre = unit_box(&s, a).center();
    run(&mut s, "group.make_plain", json!({ "group_id": g }));
    let o = s.doc().document.get(ObjectId(a)).unwrap();
    assert!(close(o.transform.rotation_deg, 0.0), "like after Ungroup");
    let now = unit_box(&s, a).center();
    assert!((now - centre).hypot() < 1e-9, "about its centre");
}

#[test]
fn set_auto_arrange_plain_on_an_auto_copy_group_names_make_plain() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, Some(3)));
    for p in [
        json!({ "group_id": g, "plain": true }),
        json!({ "group_id": g, "auto_arrange": null }),
    ] {
        let doc = snapshot(&s);
        let e = try_run(&mut s, "group.set_auto_arrange", p).unwrap_err();
        assert_eq!(
            refusal(e),
            format!("{g} is an Auto-copy group; turn it into a normal group with group.make_plain")
        );
        assert!(snapshot(&s) == doc);
    }
}

// ---------------------------------------------------------------- texts by kind

/// The text of any error.
fn text_of(e: CommandError) -> String {
    match e {
        CommandError::Refused(t)
        | CommandError::InvalidParams(t)
        | CommandError::Failed(t)
        | CommandError::NotFound(t) => t,
        other => panic!("not a refusal: {other:?}"),
    }
}

/// Runs `id` and returns the text it is refused with.
fn refused(s: &mut Session, id: &str, params: Value) -> String {
    text_of(
        try_run(s, id, params.clone())
            .err()
            .unwrap_or_else(|| panic!("{id} {params} was not refused")),
    )
}

/// What FlatCraft says about the auto group `g`: `member` is one of its
/// members, `waiting` one that waits under the frame, `other` an object
/// outside it.
struct Said {
    move_member: String,
    rotate: String,
    mirror: String,
    circular: String,
    scale_mixed: String,
    arrange_with_other: String,
    send_waiting: String,
    keep_at_waiting: String,
    export_waiting: String,
    check: Value,
    state: Value,
}

fn texts_about(s: &mut Session, g: u64, member: u64, waiting: u64, other: u64) -> Said {
    let check = run(s, "document.check", json!({}));
    let issues: Vec<Value> = check["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| {
            i["object_ids"]
                .as_array()
                .unwrap()
                .contains(&json!(waiting))
        })
        .cloned()
        .collect();
    assert_eq!(issues.len(), 1, "{check}");
    let st = state(s);
    let entry = st["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == json!(g))
        .cloned()
        .unwrap();
    s.doc_mut().selection = s
        .doc()
        .document
        .tree()
        .leaves_of(ObjectId(waiting))
        .into_iter()
        .collect();
    let path = tempfile::tempdir().unwrap();
    let export_waiting = refused(
        s,
        "document.export",
        json!({ "path": path.path().join("x.svg"), "format": "svg", "scope": "selected" }),
    );
    Said {
        move_member: refused(s, "object.move", json!({ "ids": [member], "dx_mm": 5.0 })),
        rotate: refused(s, "object.rotate", json!({ "ids": [g], "degrees": 90.0 })),
        mirror: refused(
            s,
            "object.mirror",
            json!({ "ids": [g], "axis": "horizontal" }),
        ),
        circular: refused(
            s,
            "object.circular_copies",
            json!({ "ids": [g], "count": 3 }),
        ),
        scale_mixed: refused(
            s,
            "object.scale",
            json!({ "ids": [g, other], "factor": 2.0 }),
        ),
        arrange_with_other: refused(s, "group.auto_arrange", json!({ "ids": [g, other] })),
        send_waiting: refused(s, "job.send", json!({ "ids": [waiting] })),
        keep_at_waiting: refused(
            s,
            "object.keep_at",
            json!({ "ids": [waiting], "points": [{ "x_mm": 1.0, "y_mm": 1.0 }] }),
        ),
        export_waiting,
        check: issues[0].clone(),
        state: entry,
    }
}

/// The descriptions that may name the Auto-arrange group next to the
/// Auto-copy group: the texts that name a real Auto-arrange group, and
/// the pointers to its own commands.
const NAMES_AN_AUTO_ARRANGE_GROUP: &[&str] = &[
    ARRANGE_IN_COPY,
    flatcraft_engine::auto_group::NO_NESTING_COPY,
    flatcraft_engine::auto_group::NOT_AUTO,
    "Auto-arrange group (see group.auto_arrange",
    "a source inside an Auto-arrange group",
    "a group that is or holds an Auto-arrange group",
];

#[test]
fn no_text_about_an_auto_copy_group_says_auto_arrange() {
    use flatcraft_engine::auto_group::{Kind, NO_NESTING_COPY, overflow_note, texts};
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 20.0, 20.0);
    // 6 fit, 3 wait.
    let g = group_id(&copy_group(
        &mut s,
        a,
        Rect::new(0.0, 0.0, 80.0, 55.0),
        Some(9),
    ));
    let waiting = settings(&s, g).overflow[0].0;
    let c = members(&s, g)[1];
    let other = rect(&mut s, "other", 300.0, 200.0, 10.0, 10.0);
    let t = texts(Kind::Copy);
    let said = texts_about(&mut s, g, c, waiting, other);
    assert_eq!(said.move_member, t.member_placed);
    assert_eq!(said.rotate, t.no_turn);
    assert_eq!(said.mirror, t.no_turn);
    assert_eq!(said.circular, t.no_turn, "circular copies of the group");
    assert_eq!(said.scale_mixed, t.holds_scale);
    assert_eq!(said.arrange_with_other, NO_NESTING_COPY);
    assert_eq!(said.send_waiting, t.overflow_only);
    assert_eq!(said.keep_at_waiting, t.overflow_only);
    assert!(
        said.export_waiting.ends_with(t.overflow_only),
        "{}",
        said.export_waiting
    );
    assert_eq!(said.check["code"], "auto_copy_overflow");
    assert_eq!(said.check["message"], overflow_note(Kind::Copy, 3));
    assert_eq!(said.check["hint"], t.overflow_hint_packed);
    let all = [
        &said.move_member,
        &said.rotate,
        &said.circular,
        &said.scale_mixed,
        &said.arrange_with_other,
        &said.send_waiting,
        &said.keep_at_waiting,
        &said.export_waiting,
    ];
    for text in all {
        assert!(
            !text.contains("Auto-arrange") || text == NO_NESTING_COPY,
            "{text}"
        );
    }
    let check = said.check.to_string();
    assert!(
        !check.contains("Auto-arrange") && !check.contains("auto_arrange"),
        "{check}"
    );
    let state = said.state.to_string();
    assert!(
        !state.contains("Auto-arrange") && !state.contains("auto_arrange"),
        "{state}"
    );
    // The job's warnings say "their group's frame".
    let p = run(&mut s, "job.preview", json!({}));
    let warnings = p["warnings"].to_string();
    assert!(
        warnings.contains("does not fit its group's frame"),
        "{warnings}"
    );
    assert!(!warnings.contains("Auto-arrange"), "{warnings}");
    // The commands of the Auto-copy group name only real Auto-arrange
    // groups.
    for id in ["group.auto_copy", "group.set_auto_copy", "group.make_plain"] {
        let mut text = flatcraft_engine::registry::get(id)
            .unwrap()
            .description()
            .to_string();
        for allowed in NAMES_AN_AUTO_ARRANGE_GROUP {
            text = text.replace(allowed, "");
        }
        assert!(!text.contains("Auto-arrange"), "{id}: {text}");
    }
}

#[test]
fn an_auto_arrange_group_keeps_its_texts() {
    use flatcraft_engine::auto_group::{
        HOLDS_AUTO_SCALE, MEMBER_PLACED, NO_NESTING, NO_TURN, OVERFLOW_ONLY, overflow_note,
    };
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 30.0, 10.0);
    let b = rect(&mut s, "b", 240.0, 200.0, 5.0, 5.0);
    let c = rect(&mut s, "c", 260.0, 200.0, 40.0, 40.0);
    let g = group_id(&run(
        &mut s,
        "group.auto_arrange",
        json!({ "ids": [a, b, c], "frame": { "x": 50.0, "y": 50.0, "w": 15.0, "h": 40.0 } }),
    ));
    assert_eq!(settings(&s, g).overflow, vec![ObjectId(c)]);
    let other = rect(&mut s, "other", 300.0, 300.0, 10.0, 10.0);
    let said = texts_about(&mut s, g, b, c, other);
    assert_eq!(said.move_member, MEMBER_PLACED);
    assert_eq!(said.rotate, NO_TURN);
    assert_eq!(said.mirror, NO_TURN);
    assert_eq!(said.circular, NO_TURN);
    assert_eq!(said.scale_mixed, HOLDS_AUTO_SCALE);
    assert_eq!(said.arrange_with_other, NO_NESTING);
    assert_eq!(said.send_waiting, OVERFLOW_ONLY);
    assert_eq!(said.keep_at_waiting, OVERFLOW_ONLY);
    assert!(said.export_waiting.ends_with(OVERFLOW_ONLY));
    assert_eq!(said.check["code"], "auto_arrange_overflow");
    assert_eq!(
        said.check["message"],
        overflow_note(flatcraft_engine::auto_group::Kind::Arrange, 1)
    );
    assert_eq!(
        said.check["hint"],
        flatcraft_engine::report::OVERFLOW_HINT_PACKED
    );
    assert!(said.state.get("auto_arrange").is_some());
}

#[test]
fn the_overflow_note_of_a_group_source_counts_copies() {
    use flatcraft_engine::auto_group::{Kind, overflow_note};
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let b = rect(&mut s, "b", 212.0, 200.0, 8.0, 10.0);
    let p = group_id(&run(&mut s, "object.group", json!({ "ids": [a, b] })));
    // 20 x 10 copies, 25 x 15 with spacing: 3 across, 3 down fit; 2 wait.
    let g = group_id(&run(
        &mut s,
        "group.auto_copy",
        json!({ "id": p, "frame": frame_json(Rect::new(0.0, 0.0, 70.0, 40.0)), "count": 11, "allow_turning": false }),
    ));
    let waiting = settings(&s, g).overflow.len();
    assert!(waiting >= 2, "{waiting}");
    let check = run(&mut s, "document.check", json!({}));
    let issue = check["issues"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["code"] == "auto_copy_overflow")
        .cloned()
        .unwrap_or_else(|| panic!("{check}"));
    assert_eq!(issue["message"], overflow_note(Kind::Copy, waiting));
    assert_eq!(
        issue["object_ids"].as_array().unwrap().len(),
        2 * waiting,
        "every object of the waiting copies"
    );
}

#[test]
fn nesting_names_the_kinds() {
    use flatcraft_engine::auto_group::{NO_NESTING_COPY, nesting_refusal};
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, Some(3)));
    let x = rect(&mut s, "x", 300.0, 200.0, 10.0, 10.0);
    let y = rect(&mut s, "y", 320.0, 200.0, 10.0, 10.0);
    let arr = group_id(&run(
        &mut s,
        "group.auto_arrange",
        json!({ "ids": [x, y], "frame": { "x": 300.0, "y": 300.0, "w": 60.0, "h": 40.0 } }),
    ));
    let z = rect(&mut s, "z", 400.0, 200.0, 10.0, 10.0);
    let tree = s.doc().document.tree();
    assert_eq!(
        nesting_refusal(&tree, &[ObjectId(g)], ObjectId(arr)),
        NO_NESTING_COPY
    );
    assert_eq!(
        nesting_refusal(&tree, &[ObjectId(arr)], ObjectId(g)),
        ONLY_OWN
    );
    assert_eq!(
        nesting_refusal(&tree, &[ObjectId(z)], ObjectId(g)),
        ONLY_OWN
    );
    assert_eq!(
        nesting_refusal(&tree, &[ObjectId(z)], ObjectId(arr)),
        flatcraft_engine::auto_group::NO_NESTING
    );
    // The commands answer the same.
    assert_eq!(
        refused(
            &mut s,
            "object.move_to_group",
            json!({ "ids": [g], "group_id": arr })
        ),
        NO_NESTING_COPY
    );
    assert_eq!(
        refused(
            &mut s,
            "object.move_to_group",
            json!({ "ids": [arr], "group_id": g })
        ),
        ONLY_OWN
    );
    let copy = members(&s, g)[1];
    assert_eq!(
        refused(&mut s, "group.auto_arrange", json!({ "ids": [copy] })),
        flatcraft_engine::auto_group::COPIES_NOT_ARRANGED
    );
    run(&mut s, "object.copy", json!({ "ids": [g] }));
    assert_eq!(
        refused(&mut s, "object.paste", json!({ "group_id": arr })),
        NO_NESTING_COPY
    );
    run(&mut s, "object.copy", json!({ "ids": [arr] }));
    assert_eq!(
        refused(&mut s, "object.paste", json!({ "group_id": g })),
        ONLY_OWN
    );
}

#[test]
fn a_broken_auto_copy_in_a_file_opens_as_a_plain_group() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, Some(3)));
    run(
        &mut s,
        "object.rename",
        json!({ "id": g, "name": "Stickers" }),
    );
    let m = members(&s, g);
    let before = transforms(&s);
    let path = d.out.path().join("broken.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    flatcraft_core::project::Archive::edit(&path, |a| {
        let copies = &mut a.project["groups"][0]["auto_arrange"]["copies"];
        assert!(copies.is_object(), "{}", a.project);
        copies["count"] = json!(0);
    })
    .unwrap();
    let mut fresh = session(&d);
    let out = run(&mut fresh, "project.open", json!({ "path": path }));
    assert_eq!(
        out["warnings"],
        json!(["Group 'Stickers' had broken Auto-copy settings and is a plain group now."])
    );
    assert!(
        fresh
            .doc()
            .document
            .group_node(ObjectId(g))
            .unwrap()
            .auto_arrange
            .is_none()
    );
    assert_eq!(members(&fresh, g), m);
    assert_eq!(transforms(&fresh), before);
}

#[test]
fn a_plain_group_holding_an_auto_copy_group_gets_the_copy_texts() {
    use flatcraft_engine::auto_group::{Kind, texts};
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, Some(3)));
    let x = rect(&mut s, "x", 300.0, 200.0, 10.0, 10.0);
    let plain = group_id(&run(&mut s, "object.group", json!({ "ids": [g, x] })));
    let t = texts(Kind::Copy);
    assert_eq!(
        refused(
            &mut s,
            "object.rotate",
            json!({ "ids": [plain], "degrees": 90.0 })
        ),
        t.no_turn
    );
    assert_eq!(
        refused(
            &mut s,
            "object.scale",
            json!({ "ids": [plain], "factor": 2.0 })
        ),
        t.holds_scale
    );
}

#[test]
/// The units of a selection come in document order, so the group made
/// first (here the Auto-copy group) names the refusal, whatever order the
/// ids are given in.
fn a_selection_with_both_kinds_names_the_first() {
    use flatcraft_engine::auto_group::{Kind, texts};
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, Some(3)));
    let x = rect(&mut s, "x", 300.0, 200.0, 10.0, 10.0);
    let y = rect(&mut s, "y", 320.0, 200.0, 10.0, 10.0);
    let arr = group_id(&run(
        &mut s,
        "group.auto_arrange",
        json!({ "ids": [x, y], "frame": { "x": 300.0, "y": 300.0, "w": 60.0, "h": 40.0 } }),
    ));
    for (ids, kind) in [([g, arr], Kind::Copy), ([arr, g], Kind::Copy)] {
        let t = texts(kind);
        assert_eq!(
            refused(
                &mut s,
                "object.rotate",
                json!({ "ids": ids, "degrees": 90.0 })
            ),
            t.no_turn,
            "{ids:?}"
        );
        assert_eq!(
            refused(&mut s, "object.scale", json!({ "ids": ids, "factor": 2.0 })),
            t.holds_scale,
            "{ids:?}"
        );
    }
}

/// An object of two 10 x 10 mm squares side by side, top-left at (x, y).
fn two_squares(s: &mut Session, name: &str, x: f64, y: f64) -> u64 {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="30mm" height="10mm" viewBox="0 0 30 10"><path d="M 0 0 H 10 V 10 H 0 Z"/><path d="M 20 0 H 30 V 10 H 20 Z"/></svg>"#;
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

#[test]
fn break_apart_in_an_auto_copy_group_says_to_make_it_plain() {
    let d = dirs();
    let mut s = session(&d);
    let a = two_squares(&mut s, "a", 0.0, 0.0);
    let g = group_id(&copy_group(&mut s, a, FRAME, None));
    let m = members(&s, g);
    assert!(m.len() > 1);
    let steps = undo_len(&s);
    // The whole group, one copy, and the source: all refused the same way.
    for ids in [vec![g], vec![m[1]], vec![m[0]], vec![a, m[1]]] {
        match try_run(&mut s, "object.break_apart", json!({ "ids": ids })) {
            Err(CommandError::Refused(t)) => assert_eq!(t, BREAK_IN_COPY, "{ids:?}"),
            other => panic!("{ids:?}: {other:?}"),
        }
        assert_eq!(undo_len(&s), steps);
        assert_eq!(members(&s, g), m);
    }
    // The text says what to do, and it works.
    assert!(BREAK_IN_COPY.contains("normal group"), "{BREAK_IN_COPY}");
    run(&mut s, "group.make_plain", json!({ "group_id": g }));
    run(&mut s, "object.break_apart", json!({ "ids": [g] }));
}

#[test]
fn breaking_an_outside_copy_linked_with_a_lone_source_works() {
    let d = dirs();
    let mut s = session(&d);
    let a = two_squares(&mut s, "a", 0.0, 0.0);
    // A linked copy far from the frame.
    let out = run(
        &mut s,
        "object.copies",
        json!({ "id": a, "count": 1, "linked": true }),
    );
    let y = *ids(&out["ids"]).first().unwrap();
    run(
        &mut s,
        "object.move",
        json!({ "ids": [y], "x_mm": 0.0, "y_mm": 200.0 }),
    );
    assert_eq!(link_group(&s, y), link_group(&s, a));
    assert!(link_group(&s, a).is_some());
    // The group holds the source alone.
    let g = group_id(&copy_group(&mut s, a, FRAME, Some(1)));
    assert_eq!(members(&s, g), vec![a]);
    let steps = undo_len(&s);
    run(&mut s, "object.break_apart", json!({ "ids": [y] }));
    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(members(&s, g), vec![a]);
}

#[test]
fn as_many_as_fit_on_a_roll_stays_inside_its_frame() {
    // A roll is as long as the design, but "as many as fit" fills the
    // group's own frame: switching to the roll changes nothing, and a new
    // group on the roll fills its frame as on a mat.
    let d = dirs();
    let mut s = session(&d);
    let id = rect(&mut s, "Tag", 10.0, 10.0, 20.0, 20.0);
    let frame = Rect::new(10.0, 10.0, 110.0, 60.0);
    let r = copy_group(&mut s, id, frame, None);
    let g = group_id(&r);
    let before = members(&s, g).len();
    assert!(before > 1 && before < 500, "{before}");
    run(&mut s, "job.set_media", json!({ "id": "no-mat" }));
    assert_eq!(members(&s, g).len(), before);
    assert_eq!(settings(&s, g).copies.unwrap().count, None);
    let id2 = rect(&mut s, "Tag 2", 10.0, 200.0, 20.0, 20.0);
    let r2 = copy_group(&mut s, id2, Rect::new(10.0, 200.0, 110.0, 250.0), None);
    assert_eq!(members(&s, group_id(&r2)).len(), before);
}
