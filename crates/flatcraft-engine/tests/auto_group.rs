//! Auto-arrange groups: the pass that arranges them after every change,
//! in the same undo step as the change.

use flatcraft_core::auto_arrange::{AutoArrange, Layout};
use flatcraft_core::document::ObjectId;
use flatcraft_core::transform::Transform;
use flatcraft_device::ProfileStore;
use flatcraft_engine::auto_group::pass;
use flatcraft_engine::commands::{arrange_bounds, knife_of};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{Origin, Session};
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
    let prefs = Preferences::default();
    Session::new(profiles, prefs, false, d.config.path().to_path_buf())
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

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

/// A `w` x `h` mm rectangle, placed with its top-left at (x, y).
fn rect(s: &mut Session, name: &str, x: f64, y: f64, w: f64, h: f64) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}"><path d="M 0 0 H {w} V {h} H 0 Z M {a} {a} H {b} V {c} H {a} Z"/></svg>"#,
        a = 1.0,
        b = w - 1.0,
        c = h - 1.0,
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

fn bounds(s: &Session, id: u64) -> Rect {
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    arrange_bounds(o, knife_of(s)).unwrap()
}

fn transforms(s: &Session) -> Vec<(u64, Transform)> {
    s.doc()
        .document
        .objects
        .iter()
        .map(|o| (o.id.0, o.transform))
        .collect()
}

fn undo_len(s: &Session) -> usize {
    s.doc().undo.undo_len()
}

fn auto(s: &mut Session, ids: &[u64], a: AutoArrange) -> u64 {
    let knife = knife_of(s);
    let doc = &mut s.doc_mut().document;
    let before = doc.clone();
    let ids: Vec<ObjectId> = ids.iter().copied().map(ObjectId).collect();
    let g = doc.group_auto(&ids, "Group 1".into(), a);
    pass::run(doc, &before, knife, false);
    g.0
}

/// Edits the settings of group `g` and runs the pass, as a command would.
/// Returns the groups the pass arranged.
fn set(s: &mut Session, g: u64, edit: impl FnOnce(&mut AutoArrange)) -> Vec<ObjectId> {
    let knife = knife_of(s);
    let doc = &mut s.doc_mut().document;
    let before = doc.clone();
    edit(
        doc.group_node_mut(ObjectId(g))
            .unwrap()
            .auto_arrange
            .as_mut()
            .unwrap(),
    );
    pass::run(doc, &before, knife, false)
}

fn settings(s: &Session, g: u64) -> AutoArrange {
    s.doc()
        .document
        .group_node(ObjectId(g))
        .unwrap()
        .auto_arrange
        .clone()
        .unwrap()
}

fn grid(frame: Rect) -> AutoArrange {
    AutoArrange {
        layout: Layout::Grid,
        ..AutoArrange::new(frame)
    }
}

/// The imported rectangles are a few nanometres larger than asked
/// (unit conversion), so positions after a row of them are compared to
/// this, mm.
const ROW_EPS: f64 = 1e-5;

fn close(a: f64, b: f64, eps: f64) -> bool {
    (a - b).abs() <= eps
}

/// `inner` lies inside `outer` (float noise allowed).
fn inside(inner: Rect, outer: Rect) -> bool {
    let e = 1e-6;
    inner.x0 >= outer.x0 - e
        && inner.y0 >= outer.y0 - e
        && inner.x1 <= outer.x1 + e
        && inner.y1 <= outer.y1 + e
}

/// `a` and `b` share some area (touching is not overlapping).
fn overlap(a: Rect, b: Rect) -> bool {
    let e = 1e-6;
    a.x0 < b.x1 - e && b.x0 < a.x1 - e && a.y0 < b.y1 - e && b.y0 < a.y1 - e
}

fn no_two_overlap(boxes: &[Rect]) -> bool {
    boxes
        .iter()
        .enumerate()
        .all(|(i, a)| boxes[i + 1..].iter().all(|b| !overlap(*a, *b)))
}

/// The separation of boxes `a` and `b`: the larger of the gaps on x and y.
fn separation(a: Rect, b: Rect) -> f64 {
    let gx = (b.x0 - a.x1).max(a.x0 - b.x1);
    let gy = (b.y0 - a.y1).max(a.y0 - b.y1);
    gx.max(gy)
}

#[test]
fn members_are_arranged_inside_the_frame() {
    let d = dirs();
    let mut s = session(&d);
    let ids = [
        rect(&mut s, "a", 200.0, 200.0, 20.0, 10.0),
        rect(&mut s, "b", 10.0, 250.0, 20.0, 10.0),
        rect(&mut s, "c", 250.0, 20.0, 20.0, 10.0),
    ];
    let frame = Rect::new(50.0, 50.0, 150.0, 150.0);
    auto(&mut s, &ids, AutoArrange::new(frame));
    let boxes: Vec<Rect> = ids.iter().map(|id| bounds(&s, *id)).collect();
    for b in &boxes {
        assert!(inside(*b, frame), "{b:?} outside {frame:?}");
    }
    assert!(no_two_overlap(&boxes), "{boxes:?}");
}

#[test]
fn reordering_a_member_reflows_the_grid() {
    let d = dirs();
    let mut s = session(&d);
    let ids = [
        rect(&mut s, "a", 200.0, 200.0, 20.0, 10.0),
        rect(&mut s, "b", 230.0, 200.0, 20.0, 10.0),
        rect(&mut s, "c", 260.0, 200.0, 20.0, 10.0),
    ];
    auto(&mut s, &ids, grid(Rect::new(20.0, 20.0, 120.0, 70.0)));
    let xs = |s: &Session| -> Vec<f64> { ids.iter().map(|id| bounds(s, *id).x0).collect() };
    let before = xs(&s);
    assert!(
        close(before[0], 20.0, ROW_EPS)
            && close(before[1], 45.0, ROW_EPS)
            && close(before[2], 70.0, ROW_EPS),
        "{before:?}"
    );
    // In front of the others: last in the group's order, so last in the row.
    run(
        &mut s,
        "object.reorder",
        json!({ "ids": [ids[0]], "to": "front" }),
    );
    let after = xs(&s);
    assert!(close(after[1], 20.0, ROW_EPS), "{after:?}");
    assert!(close(after[2], 45.0, ROW_EPS), "{after:?}");
    assert!(close(after[0], 70.0, ROW_EPS), "{after:?}");
}

#[test]
fn rearranging_twice_changes_nothing() {
    let d = dirs();
    let mut s = session(&d);
    let ids = [
        rect(&mut s, "a", 200.0, 200.0, 20.0, 10.0),
        rect(&mut s, "b", 230.0, 200.0, 15.0, 25.0),
        rect(&mut s, "c", 260.0, 200.0, 30.0, 12.0),
    ];
    let other = rect(&mut s, "other", 250.0, 20.0, 10.0, 10.0);
    auto(
        &mut s,
        &ids,
        AutoArrange::new(Rect::new(50.0, 50.0, 100.0, 120.0)),
    );
    let before = transforms(&s);
    let g = s.doc().document.clone();
    run(
        &mut s,
        "object.rename",
        json!({ "id": other, "name": "renamed" }),
    );
    assert_eq!(transforms(&s), before);
    // Running the pass by hand on the same document changes nothing either.
    let knife = knife_of(&s);
    let mut doc = s.doc().document.clone();
    let arranged = pass::affected(&g, &doc, knife, true);
    assert_eq!(arranged.len(), 1);
    pass::run(&mut doc, &g, knife, true);
    let again: Vec<(u64, Transform)> = doc.objects.iter().map(|o| (o.id.0, o.transform)).collect();
    assert_eq!(again, before);
}

#[test]
fn a_resized_member_rearranges_the_group_in_its_undo_step() {
    let d = dirs();
    let mut s = session(&d);
    let ids = [
        rect(&mut s, "a", 200.0, 200.0, 20.0, 10.0),
        rect(&mut s, "b", 230.0, 200.0, 20.0, 10.0),
        rect(&mut s, "c", 260.0, 200.0, 20.0, 10.0),
    ];
    let frame = Rect::new(50.0, 50.0, 150.0, 150.0);
    auto(&mut s, &ids, AutoArrange::new(frame));
    let before = transforms(&s);
    let groups = s.doc().document.groups.clone();
    let steps = undo_len(&s);
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [ids[0]], "factor": 2.0 }),
    );
    assert_eq!(undo_len(&s), steps + 1);
    let boxes: Vec<Rect> = ids.iter().map(|id| bounds(&s, *id)).collect();
    assert!(close(boxes[0].width(), 40.0, ROW_EPS));
    for b in &boxes {
        assert!(inside(*b, frame), "{b:?} outside {frame:?}");
    }
    assert!(no_two_overlap(&boxes), "{boxes:?}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(transforms(&s), before);
    assert_eq!(s.doc().document.groups, groups);
}

/// A group of three 20 x 10 members in the frame (50,50)-(150,150), and an
/// outside 20 x 20 object far away.
fn group_and_outsider(s: &mut Session, around_others: bool) -> ([u64; 3], u64) {
    let ids = [
        rect(s, "a", 200.0, 200.0, 20.0, 10.0),
        rect(s, "b", 230.0, 200.0, 20.0, 10.0),
        rect(s, "c", 260.0, 200.0, 20.0, 10.0),
    ];
    let x = rect(s, "x", 300.0, 300.0, 20.0, 20.0);
    auto(
        s,
        &ids,
        AutoArrange {
            around_others,
            ..AutoArrange::new(Rect::new(50.0, 50.0, 150.0, 150.0))
        },
    );
    (ids, x)
}

#[test]
fn an_outside_object_that_moves_next_to_the_frame_pushes_the_members() {
    let d = dirs();
    let mut s = session(&d);
    let (ids, x) = group_and_outsider(&mut s, true);
    // Over the members' places at the frame's top-left.
    run(
        &mut s,
        "object.move",
        json!({ "ids": [x], "x_mm": 55.0, "y_mm": 50.0 }),
    );
    let xb = bounds(&s, x);
    let frame = Rect::new(50.0, 50.0, 150.0, 150.0);
    for id in ids {
        let b = bounds(&s, id);
        assert!(inside(b, frame), "{b:?}");
        assert!(separation(b, xb) >= 5.0 - 1e-6, "{b:?} too close to {xb:?}");
    }
}

#[test]
fn an_outside_object_is_ignored_when_around_others_is_off() {
    let d = dirs();
    let mut s = session(&d);
    let (ids, x) = group_and_outsider(&mut s, false);
    let before: Vec<Rect> = ids.iter().map(|id| bounds(&s, *id)).collect();
    run(
        &mut s,
        "object.move",
        json!({ "ids": [x], "x_mm": 55.0, "y_mm": 50.0 }),
    );
    let after: Vec<Rect> = ids.iter().map(|id| bounds(&s, *id)).collect();
    assert_eq!(before, after);
}

#[test]
fn an_object_far_from_the_frame_changes_nothing() {
    let d = dirs();
    let mut s = session(&d);
    let (ids, x) = group_and_outsider(&mut s, true);
    let members = |s: &Session| -> Vec<Transform> {
        ids.iter()
            .map(|id| s.doc().document.get(ObjectId(*id)).unwrap().transform)
            .collect()
    };
    let before = members(&s);
    let doc_before = s.doc().document.clone();
    run(&mut s, "object.move", json!({ "ids": [x], "dx_mm": 10.0 }));
    assert_eq!(members(&s), before);
    // Not even arranged: the group is not affected at all.
    let knife = knife_of(&s);
    assert!(pass::affected(&doc_before, &s.doc().document, knife, false).is_empty());
}

#[test]
fn the_frame_follows_when_every_member_moved_alike() {
    let d = dirs();
    let mut s = session(&d);
    let (ids, _) = group_and_outsider(&mut s, true);
    let g = s
        .doc()
        .document
        .get(ObjectId(ids[0]))
        .unwrap()
        .parent
        .unwrap()
        .0;
    let frame = settings(&s, g).frame;
    let before: Vec<Rect> = ids.iter().map(|id| bounds(&s, *id)).collect();
    run(
        &mut s,
        "object.move",
        json!({ "ids": [g], "dx_mm": 10.0, "dy_mm": 5.0 }),
    );
    let moved = settings(&s, g).frame;
    assert!(close(moved.x0, frame.x0 + 10.0, 1e-9) && close(moved.y0, frame.y0 + 5.0, 1e-9));
    assert!(close(moved.x1, frame.x1 + 10.0, 1e-9) && close(moved.y1, frame.y1 + 5.0, 1e-9));
    for (id, b) in ids.iter().zip(before) {
        let now = bounds(&s, *id);
        assert!(
            close(now.x0, b.x0 + 10.0, 1e-6) && close(now.y0, b.y0 + 5.0, 1e-6),
            "{now:?} from {b:?}"
        );
    }
}

/// Every member box of group `g`.
fn member_boxes(s: &Session, g: u64) -> Vec<Rect> {
    let tree = s.doc().document.tree();
    tree.leaves_of(ObjectId(g))
        .into_iter()
        .map(|id| bounds(s, id.0))
        .collect()
}

#[test]
fn two_groups_arrange_once_each_and_settle() {
    let d = dirs();
    let mut s = session(&d);
    let a_ids: Vec<u64> = (0..5)
        .map(|k| rect(&mut s, "a", 200.0 + 25.0 * f64::from(k), 300.0, 20.0, 10.0))
        .collect();
    let b_ids: Vec<u64> = (0..2)
        .map(|k| rect(&mut s, "b", 200.0 + 25.0 * f64::from(k), 350.0, 20.0, 10.0))
        .collect();
    let a = auto(
        &mut s,
        &a_ids,
        AutoArrange::new(Rect::new(20.0, 20.0, 80.0, 80.0)),
    );
    let b = auto(
        &mut s,
        &b_ids,
        AutoArrange::new(Rect::new(90.0, 20.0, 150.0, 80.0)),
    );
    // A's frame grows over B's side.
    let arranged = set(&mut s, a, |x| x.frame = Rect::new(20.0, 20.0, 160.0, 40.0));
    // A's overflow row reaches B's side, so B arranges after A.
    assert_eq!(arranged, vec![ObjectId(a), ObjectId(b)]);
    let unique: std::collections::BTreeSet<_> = arranged.iter().collect();
    assert_eq!(unique.len(), arranged.len(), "{arranged:?}");
    let mut all = member_boxes(&s, a);
    all.extend(member_boxes(&s, b));
    assert!(no_two_overlap(&all), "{all:?}");
    // A second, different change: again no overlap, each group at most once.
    let arranged = set(&mut s, a, |x| x.frame = Rect::new(20.0, 20.0, 160.0, 60.0));
    let unique: std::collections::BTreeSet<_> = arranged.iter().collect();
    assert_eq!(unique.len(), arranged.len(), "{arranged:?}");
    let mut all = member_boxes(&s, a);
    all.extend(member_boxes(&s, b));
    assert!(no_two_overlap(&all), "{all:?}");
    // The same values again change nothing.
    let before = transforms(&s);
    set(&mut s, a, |x| x.frame = Rect::new(20.0, 20.0, 160.0, 60.0));
    assert_eq!(transforms(&s), before);
}

/// The id of the outline `object.offset` made around `id`.
fn offset(s: &mut Session, id: u64, mm: f64) -> u64 {
    run(
        s,
        "object.offset",
        json!({ "ids": [id], "distance_mm": mm }),
    )["created"][0]
        .as_u64()
        .unwrap()
}

#[test]
fn the_frame_follows_a_group_with_an_outline_inside() {
    let d = dirs();
    let mut s = session(&d);
    let ids = [
        rect(&mut s, "a", 200.0, 200.0, 20.0, 10.0),
        rect(&mut s, "b", 230.0, 200.0, 20.0, 10.0),
    ];
    let g = auto(
        &mut s,
        &ids,
        AutoArrange::new(Rect::new(50.0, 50.0, 150.0, 150.0)),
    );
    let o = offset(&mut s, ids[0], 3.0);
    assert_eq!(
        s.doc().document.get(ObjectId(o)).unwrap().parent,
        Some(ObjectId(g)),
        "the outline is in the group"
    );
    let frame = settings(&s, g).frame;
    let before: Vec<Rect> = [ids[0], ids[1], o]
        .iter()
        .map(|id| bounds(&s, *id))
        .collect();
    run(&mut s, "object.move", json!({ "ids": [g], "dx_mm": 10.0 }));
    assert!(close(settings(&s, g).frame.x0, frame.x0 + 10.0, 1e-9));
    assert!(close(settings(&s, g).frame.y0, frame.y0, 1e-9));
    for (id, b) in [ids[0], ids[1], o].iter().zip(before) {
        let now = bounds(&s, *id);
        assert!(
            close(now.x0, b.x0 + 10.0, 1e-6) && close(now.y0, b.y0, 1e-6),
            "{id}: {now:?} from {b:?}"
        );
    }
    let (ob, ab) = (bounds(&s, o), bounds(&s, ids[0]));
    assert!(
        close(ob.x0, ab.x0 - 3.0, 0.01) && close(ob.y0, ab.y0 - 3.0, 0.01),
        "{ob:?} {ab:?}"
    );
}

#[test]
fn a_source_resized_under_its_outline_keeps_the_spacing_from_the_new_outline() {
    let d = dirs();
    let mut s = session(&d);
    let ids = [
        rect(&mut s, "a", 200.0, 200.0, 20.0, 10.0),
        rect(&mut s, "b", 230.0, 200.0, 20.0, 10.0),
    ];
    auto(&mut s, &ids, grid(Rect::new(20.0, 20.0, 220.0, 120.0)));
    let o = offset(&mut s, ids[0], 3.0);
    assert!(close(bounds(&s, ids[1]).x0, bounds(&s, o).x1 + 5.0, 1e-6));
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [ids[0]], "factor": 1.5 }),
    );
    let (ob, bb) = (bounds(&s, o), bounds(&s, ids[1]));
    assert!(close(ob.x0, 20.0, 1e-6), "{ob:?}");
    assert!(close(bounds(&s, ids[0]).width(), 30.0, ROW_EPS));
    assert!(close(bb.x0, ob.x1 + 5.0, 1e-6), "{bb:?} after {ob:?}");
}

#[test]
fn a_single_unit_turned_by_the_group_leaves_the_group_angle_at_zero() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 30.0, 10.0);
    let frame = Rect::new(50.0, 50.0, 65.0, 90.0);
    let g = auto(&mut s, &[a], AutoArrange::new(frame));
    let doc = &s.doc().document;
    assert_eq!(doc.get(ObjectId(a)).unwrap().transform.rotation_deg, 90.0);
    assert_eq!(doc.group_node(ObjectId(g)).unwrap().rotation_deg, 0.0);
    assert_eq!(settings(&s, g).turned, vec![ObjectId(a)]);
    assert!(inside(bounds(&s, a), frame), "{:?}", bounds(&s, a));
}

#[test]
fn nothing_happens_without_auto_arrange_groups() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 20.0, 20.0, 20.0, 10.0);
    let b = rect(&mut s, "b", 60.0, 20.0, 20.0, 10.0);
    run(&mut s, "object.group", json!({ "ids": [a, b] }));
    let knife = knife_of(&s);
    let before = s.doc().document.clone();
    let mut doc = before.clone();
    // Even an unknown "before" with a moved object does not wake the pass.
    let mut moved = before.clone();
    moved.get_mut(ObjectId(a)).unwrap().transform.center_mm += kurbo::Vec2::new(5.0, 0.0);
    assert!(pass::run(&mut doc, &moved, knife, true).is_empty());
    assert_eq!(doc.groups, before.groups);
    let t = |d: &flatcraft_core::document::Document| -> Vec<Transform> {
        d.objects.iter().map(|o| o.transform).collect()
    };
    assert_eq!(t(&doc), t(&before));
}

#[test]
fn a_member_the_group_turned_turns_back_when_it_leaves() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 30.0, 10.0);
    let b = rect(&mut s, "b", 240.0, 200.0, 5.0, 5.0);
    let g = auto(
        &mut s,
        &[a, b],
        AutoArrange::new(Rect::new(50.0, 50.0, 65.0, 90.0)),
    );
    assert_eq!(
        s.doc()
            .document
            .get(ObjectId(a))
            .unwrap()
            .transform
            .rotation_deg,
        90.0
    );
    let centre = bounds(&s, a).center();
    run(
        &mut s,
        "object.move_to_group",
        json!({ "ids": [a], "group_id": null }),
    );
    let o = s.doc().document.get(ObjectId(a)).unwrap();
    assert_eq!(o.parent, None);
    assert_eq!(o.transform.rotation_deg, 0.0);
    let now = bounds(&s, a).center();
    assert!(
        close(now.x, centre.x, 1e-9) && close(now.y, centre.y, 1e-9),
        "{now:?} {centre:?}"
    );
    assert!(settings(&s, g).turned.is_empty());
}

#[test]
fn switching_turning_off_turns_a_member_back_once() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 30.0, 10.0);
    let b = rect(&mut s, "b", 240.0, 200.0, 5.0, 5.0);
    let g = auto(
        &mut s,
        &[a, b],
        AutoArrange::new(Rect::new(50.0, 50.0, 65.0, 90.0)),
    );
    assert_eq!(
        s.doc()
            .document
            .get(ObjectId(a))
            .unwrap()
            .transform
            .rotation_deg,
        90.0
    );
    set(&mut s, g, |x| x.allow_turning = false);
    assert_eq!(
        s.doc()
            .document
            .get(ObjectId(a))
            .unwrap()
            .transform
            .rotation_deg,
        0.0
    );
    let x = settings(&s, g);
    assert!(x.turned.is_empty());
    // It no longer fits the frame unturned.
    assert_eq!(x.overflow, vec![ObjectId(a)]);
}

#[test]
fn a_knife_change_marks_every_group() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 20.0, 10.0);
    let b = rect(&mut s, "b", 200.0, 250.0, 20.0, 10.0);
    let ga = auto(
        &mut s,
        &[a],
        AutoArrange::new(Rect::new(20.0, 20.0, 80.0, 80.0)),
    );
    let gb = auto(&mut s, &[b], grid(Rect::new(100.0, 20.0, 180.0, 80.0)));
    let doc = &s.doc().document;
    let knife = knife_of(&s);
    assert!(pass::affected(doc, doc, knife, false).is_empty());
    assert_eq!(
        pass::affected(doc, doc, knife, true),
        vec![ObjectId(ga), ObjectId(gb)]
    );
}

/// A 20 x 10 mm filled rectangle and a 0.3 mm wide, 5 mm long sliver
/// right of it (ending 25 mm from the left), top-left at (x, y). A
/// 0.25 mm blade (narrowest shape 0.125 mm) cuts the sliver, so the box is
/// 25 mm wide; a 0.9 mm blade (0.45 mm) leaves it out, so the box is
/// 20 mm wide.
fn with_sliver(s: &mut Session, name: &str, x: f64, y: f64) -> u64 {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="25mm" height="10mm" viewBox="0 0 25 10"><path d="M 0 0 H 20 V 10 H 0 Z M 24.7 2.5 H 25 V 7.5 H 24.7 Z"/></svg>"#;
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

/// A Grid group of a member with a sliver and a 20 x 10 rectangle after it in
/// the row: the rectangle's place depends on the knife. Returns (with sliver,
/// rectangle, group).
fn knife_group(s: &mut Session) -> (u64, u64, u64) {
    let a = with_sliver(s, "a", 200.0, 200.0);
    let b = rect(s, "b", 240.0, 200.0, 20.0, 10.0);
    let g = auto(s, &[a, b], grid(Rect::new(20.0, 20.0, 120.0, 70.0)));
    (a, b, g)
}

#[test]
fn undo_of_a_plotter_change_keeps_redo() {
    let d = dirs();
    let mut s = blade_session(&d, 0.9);
    let a = rect(&mut s, "a", 200.0, 200.0, 20.0, 10.0);
    auto(
        &mut s,
        &[a],
        AutoArrange::new(Rect::new(20.0, 20.0, 80.0, 80.0)),
    );
    run(&mut s, "job.set_plotter", json!({ "id": "blade" }));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc().undo.can_redo());
    assert!(!s.refresh_arrangements());
    assert!(s.doc().undo.can_redo());
}

#[test]
fn a_plotter_change_arranges_in_its_own_undo_step() {
    let d = dirs();
    let mut s = blade_session(&d, 0.9);
    let (a, b, _) = knife_group(&mut s);
    assert!(close(bounds(&s, a).width(), 25.0, ROW_EPS));
    assert!(
        close(bounds(&s, b).x0, 50.0, ROW_EPS),
        "{:?}",
        bounds(&s, b)
    );
    let before = transforms(&s);
    let groups = s.doc().document.groups.clone();
    let steps = undo_len(&s);
    run(&mut s, "job.set_plotter", json!({ "id": "blade" }));
    assert_eq!(undo_len(&s), steps + 1);
    // The sliver is gone for this blade: the rectangle moves up to it.
    assert!(close(bounds(&s, a).width(), 20.0, ROW_EPS));
    assert!(
        close(bounds(&s, b).x0, 45.0, ROW_EPS),
        "{:?}",
        bounds(&s, b)
    );
    run(&mut s, "edit.undo", json!({}));
    assert_ne!(s.doc().document.job.plotter_id, "blade");
    assert_eq!(transforms(&s), before);
    assert_eq!(s.doc().document.groups, groups);
}

#[test]
fn a_preset_edit_rearranges_once() {
    let d = dirs();
    let mut s = blade_session(&d, 0.25);
    run(&mut s, "job.set_plotter", json!({ "id": "blade" }));
    let (_, b, _) = knife_group(&mut s);
    assert!(
        close(bounds(&s, b).x0, 50.0, ROW_EPS),
        "{:?}",
        bounds(&s, b)
    );
    assert!(!s.refresh_arrangements(), "no preset edit yet");
    let before = transforms(&s);
    let groups = s.doc().document.groups.clone();
    s.doc_mut().dirty = false;
    // The Settings window saves a preset: no command, only the revision moves.
    let mut p = s.profiles.plotter("blade").unwrap();
    p.blade_offset_mm = 0.9;
    s.profiles
        .save_user_plotter(&p, "file-output-gpgl-cameo2")
        .unwrap();
    let steps = undo_len(&s);
    assert!(s.refresh_arrangements());
    assert_eq!(undo_len(&s), steps + 1);
    assert!(s.doc().dirty);
    assert!(
        close(bounds(&s, b).x0, 45.0, ROW_EPS),
        "{:?}",
        bounds(&s, b)
    );
    assert!(!s.refresh_arrangements());
    assert_eq!(undo_len(&s), steps + 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(transforms(&s), before);
    assert_eq!(s.doc().document.groups, groups);
}

#[test]
fn a_member_hidden_takes_no_place_and_keeps_its_own() {
    let d = dirs();
    let mut s = session(&d);
    let ids = [
        rect(&mut s, "a", 200.0, 200.0, 20.0, 10.0),
        rect(&mut s, "b", 230.0, 200.0, 20.0, 10.0),
        rect(&mut s, "c", 260.0, 200.0, 20.0, 10.0),
    ];
    let g = auto(&mut s, &ids, grid(Rect::new(20.0, 20.0, 120.0, 70.0)));
    let b_before = s.doc().document.get(ObjectId(ids[1])).unwrap().transform;
    let b_x = bounds(&s, ids[1]).x0;
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [ids[1]], "visible": false }),
    );
    assert_eq!(
        s.doc().document.get(ObjectId(ids[1])).unwrap().transform,
        b_before
    );
    assert!(close(bounds(&s, ids[2]).x0, b_x, 1e-6));
    assert!(settings(&s, g).overflow.is_empty());
}

#[test]
fn overflow_members_are_no_obstacle_for_other_groups() {
    let d = dirs();
    let mut s = session(&d);
    let a1 = rect(&mut s, "a1", 200.0, 200.0, 40.0, 15.0);
    let a2 = rect(&mut s, "a2", 250.0, 200.0, 40.0, 15.0);
    let b1 = rect(&mut s, "b1", 200.0, 250.0, 20.0, 10.0);
    let ga = auto(
        &mut s,
        &[a1, a2],
        AutoArrange::new(Rect::new(20.0, 20.0, 70.0, 40.0)),
    );
    assert_eq!(settings(&s, ga).overflow, vec![ObjectId(a2)]);
    let a2b = bounds(&s, a2);
    assert!(
        close(a2b.x0, 20.0, 1e-6) && close(a2b.y0, 45.0, 1e-6),
        "{a2b:?}"
    );
    // Right under A's frame, over A's overflow row.
    auto(
        &mut s,
        &[b1],
        AutoArrange::new(Rect::new(20.0, 45.0, 120.0, 95.0)),
    );
    let bb = bounds(&s, b1);
    assert!(
        close(bb.x0, 20.0, 1e-6) && close(bb.y0, 45.0, 1e-6),
        "{bb:?}"
    );
    assert_eq!(settings(&s, ga).overflow, vec![ObjectId(a2)]);
}

#[test]
fn a_move_of_one_member_does_not_move_the_frame() {
    let d = dirs();
    let mut s = session(&d);
    let (ids, _) = group_and_outsider(&mut s, true);
    let g = s
        .doc()
        .document
        .get(ObjectId(ids[0]))
        .unwrap()
        .parent
        .unwrap()
        .0;
    let frame = settings(&s, g).frame;
    let before: Vec<Rect> = ids.iter().map(|id| bounds(&s, *id)).collect();
    run(
        &mut s,
        "object.move",
        json!({ "ids": [ids[0]], "dx_mm": 10.0 }),
    );
    assert_eq!(settings(&s, g).frame, frame);
    // The group puts it back in its place.
    let after: Vec<Rect> = ids.iter().map(|id| bounds(&s, *id)).collect();
    for (a, b) in after.iter().zip(&before) {
        assert!(close(a.x0, b.x0, 1e-6) && close(a.y0, b.y0, 1e-6));
    }
}

#[test]
fn a_whole_group_move_keeps_every_place_exactly() {
    let d = dirs();
    let mut s = session(&d);
    let ids = [
        rect(&mut s, "a", 200.0, 200.0, 23.7, 11.3),
        rect(&mut s, "b", 230.0, 200.0, 9.1, 31.9),
        rect(&mut s, "c", 260.0, 200.0, 41.3, 7.7),
        rect(&mut s, "d", 310.0, 200.0, 13.3, 13.3),
        rect(&mut s, "e", 330.0, 200.0, 17.9, 22.1),
    ];
    let g = auto(
        &mut s,
        &ids,
        AutoArrange::new(Rect::new(31.3, 47.9, 112.7, 139.1)),
    );
    let centre = |s: &Session, id: u64| {
        s.doc()
            .document
            .get(ObjectId(id))
            .unwrap()
            .transform
            .center_mm
    };
    let before: Vec<kurbo::Point> = ids.iter().map(|id| centre(&s, *id)).collect();
    run(
        &mut s,
        "object.move",
        json!({ "ids": [g], "dx_mm": 10.37, "dy_mm": 3.11 }),
    );
    for (id, b) in ids.iter().zip(before) {
        let now = centre(&s, *id);
        assert!(
            close(now.x - b.x, 10.37, 1e-9) && close(now.y - b.y, 3.11, 1e-9),
            "{id}: {now:?} from {b:?}"
        );
    }
}

#[test]
fn a_nested_plain_group_turns_as_one_unit_and_keeps_the_auto_angle_at_zero() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 14.0, 10.0);
    let b = rect(&mut s, "b", 216.0, 200.0, 14.0, 10.0);
    let plain = run(&mut s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    let frame = Rect::new(50.0, 50.0, 65.0, 90.0);
    let g = auto(&mut s, &[plain], AutoArrange::new(frame));
    let doc = &s.doc().document;
    assert_eq!(doc.group_node(ObjectId(plain)).unwrap().rotation_deg, 90.0);
    assert_eq!(doc.group_node(ObjectId(g)).unwrap().rotation_deg, 0.0);
    assert_eq!(settings(&s, g).turned, vec![ObjectId(plain)]);
    for id in [a, b] {
        let o = s.doc().document.get(ObjectId(id)).unwrap();
        assert_eq!(o.transform.rotation_deg, 90.0);
        assert!(inside(bounds(&s, id), frame), "{:?}", bounds(&s, id));
    }
}

/// Adds `n` distinct filled 32-gons (each its own geometry) on a grid far
/// right of and below the frames the tests use.
fn many_far_objects(s: &mut Session, n: usize) {
    let doc = &mut s.doc_mut().document;
    for k in 0..n {
        let r = 4.0 + (k % 7) as f64 * 0.1;
        let mut path = kurbo::BezPath::new();
        for i in 0..32 {
            let t = i as f64 / 32.0 * std::f64::consts::TAU + k as f64 * 0.01;
            let p = kurbo::Point::new(r * t.cos(), r * t.sin());
            if i == 0 {
                path.move_to(p);
            } else {
                path.line_to(p);
            }
        }
        path.close_path();
        let id = doc.add(
            format!("far {k}"),
            flatcraft_core::document::Source::Svg {
                name: "far".into(),
                bytes: Vec::new().into(),
            },
            vec![flatcraft_core::geometry::CutPath {
                path,
                color: None,
                label: None,
                paint: Default::default(),
            }],
        );
        doc.get_mut(id).unwrap().transform.center_mm = kurbo::Point::new(
            400.0 + (k % 25) as f64 * 12.0,
            400.0 + (k / 25) as f64 * 12.0,
        );
    }
}

#[test]
fn many_outside_objects_keep_commands_quick() {
    let d = dirs();
    let mut s = session(&d);
    let ids = [
        rect(&mut s, "a", 200.0, 200.0, 20.0, 10.0),
        rect(&mut s, "b", 230.0, 200.0, 20.0, 10.0),
        rect(&mut s, "c", 260.0, 200.0, 20.0, 10.0),
    ];
    let lone = rect(&mut s, "lone", 200.0, 300.0, 10.0, 10.0);
    auto(
        &mut s,
        &ids,
        AutoArrange::new(Rect::new(20.0, 20.0, 120.0, 120.0)),
    );
    many_far_objects(&mut s, 500);
    // A held arrow key on an outside object far from the frame.
    let start = std::time::Instant::now();
    for _ in 0..20 {
        run(
            &mut s,
            "object.move",
            json!({ "ids": [lone], "dx_mm": 0.1 }),
        );
    }
    let nudges = start.elapsed();
    // A resize of a member: the group arranges, among 500 far objects.
    let start = std::time::Instant::now();
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [ids[0]], "factor": 1.5 }),
    );
    let resize = start.elapsed();
    eprintln!("nudges {nudges:?}, resize {resize:?}");
    let bound = std::time::Duration::from_secs(1);
    assert!(nudges < bound, "20 nudges took {nudges:?}");
    assert!(resize < bound, "a resize took {resize:?}");
}
