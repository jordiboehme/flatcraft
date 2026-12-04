//! Auto-copy groups: a group that fills its frame with linked copies of
//! one object or one plain group, and makes and removes copies after every
//! change, in the same undo step as the change.

use flatcraft_core::document::ObjectId;
use flatcraft_device::ProfileStore;
use flatcraft_engine::auto_group::copies::{
    ARRANGE_IN_COPY, COPY_IN_COPY, NOT_THIS_KIND, ONE_UNIT, ONLY_OWN, TOO_MANY,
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
        "group.set_auto_arrange",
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
            Err(CommandError::InvalidParams(t)) => assert_eq!(t, TOO_MANY),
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
    let arranged = pass::run(doc, &before, knife, true);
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
