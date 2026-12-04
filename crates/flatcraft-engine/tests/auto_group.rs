//! Auto-arrange groups: the pass that arranges them after every change,
//! in the same undo step as the change.

use flatcraft_core::auto_arrange::{AutoArrange, Layout};
use flatcraft_core::document::ObjectId;
use flatcraft_core::transform::Transform;
use flatcraft_device::ProfileStore;
use flatcraft_engine::auto_group::{NEEDS_OBJECTS, NO_NESTING, pass};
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

/// The frame of `a` as `group.auto_arrange` takes it.
fn frame_json(f: Rect) -> Value {
    json!({ "x": f.x0, "y": f.y0, "w": f.width(), "h": f.height() })
}

/// Makes an Auto-arrange group of `ids` with the frame and settings of
/// `a` through `group.auto_arrange`. Returns the group id.
fn auto(s: &mut Session, ids: &[u64], a: AutoArrange) -> u64 {
    let out = run(
        s,
        "group.auto_arrange",
        json!({
            "ids": ids,
            "frame": frame_json(a.frame),
            "layout": a.layout.key(),
            "across": a.across.key(),
            "down": a.down.key(),
            "spacing_mm": a.spacing_mm,
            "allow_turning": a.allow_turning,
            "around_others": a.around_others,
        }),
    );
    out["group_id"].as_u64().unwrap()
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
    let bound = std::time::Duration::from_secs(1);
    assert!(nudges < bound, "20 nudges took {nudges:?}");
    assert!(resize < bound, "a resize took {resize:?}");
}

// ---------------------------------------------------------------- commands

fn try_run(s: &mut Session, id: &str, params: Value) -> Result<Value, CommandError> {
    s.execute(id, params, Origin::Agent)
}

fn invalid(r: Result<Value, CommandError>, says: &str) {
    match r {
        Err(CommandError::InvalidParams(m)) => assert!(m.contains(says), "{m}"),
        other => panic!("expected InvalidParams with {says:?}, got {other:?}"),
    }
}

fn rect_of(v: &Value) -> Rect {
    let n = |k: &str| v[k].as_f64().unwrap();
    Rect::new(n("x0"), n("y0"), n("x1"), n("y1"))
}

fn three(s: &mut Session) -> [u64; 3] {
    [
        rect(s, "a", 200.0, 200.0, 20.0, 10.0),
        rect(s, "b", 230.0, 200.0, 20.0, 10.0),
        rect(s, "c", 260.0, 200.0, 20.0, 10.0),
    ]
}

fn rotation(s: &Session, id: u64) -> f64 {
    s.doc()
        .document
        .get(ObjectId(id))
        .unwrap()
        .transform
        .rotation_deg
}

#[test]
fn group_auto_arrange_makes_a_group_and_returns_places() {
    let d = dirs();
    let mut s = session(&d);
    let ids = three(&mut s);
    let before = transforms(&s);
    let steps = undo_len(&s);
    let out = run(
        &mut s,
        "group.auto_arrange",
        json!({ "ids": ids, "frame": { "x": 50.0, "y": 50.0, "w": 100.0, "h": 60.0 } }),
    );
    let frame = Rect::new(50.0, 50.0, 150.0, 110.0);
    let g = out["group_id"].as_u64().unwrap();
    let node = s.doc().document.group_node(ObjectId(g)).unwrap();
    assert_eq!(node.name, "Group 1");
    assert_eq!(node.auto_arrange.as_ref().unwrap().frame, frame);
    let places = out["places"].as_array().unwrap();
    assert_eq!(places.len(), 3, "{out}");
    for p in places {
        let id = p["id"].as_u64().unwrap();
        assert!(ids.contains(&id));
        let b = rect_of(&p["bounds_mm"]);
        assert!(inside(b, frame), "{b:?}");
        // The reply is where the member is after the command.
        let now = bounds(&s, id);
        assert!(close(now.x0, b.x0, 1e-9) && close(now.y0, b.y0, 1e-9));
        assert_eq!(p["turned"], false);
    }
    assert_eq!(out["overflow"], json!([]));
    assert_eq!(undo_len(&s), steps + 1);
    let selected: Vec<u64> = s.doc().selection.iter().map(|i| i.0).collect();
    assert_eq!(selected, ids.to_vec());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(transforms(&s), before);
    assert!(s.doc().document.groups.is_empty());
}

#[test]
fn one_object_is_enough() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 20.0, 10.0);
    run(&mut s, "object.select", json!({ "ids": [a] }));
    let out = run(
        &mut s,
        "group.auto_arrange",
        json!({ "frame": { "x": 50.0, "y": 50.0, "w": 40.0, "h": 40.0 }, "name": "Stickers" }),
    );
    let g = ObjectId(out["group_id"].as_u64().unwrap());
    let doc = &s.doc().document;
    assert_eq!(doc.group_node(g).unwrap().name, "Stickers");
    assert_eq!(doc.tree().children(Some(g)), vec![ObjectId(a)]);
    let b = bounds(&s, a);
    assert!(close(b.x0, 50.0, 1e-9) && close(b.y0, 50.0, 1e-9), "{b:?}");
}

#[test]
fn the_frame_defaults_to_the_box_of_the_objects() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 20.0, 20.0, 20.0, 10.0);
    let b = rect(&mut s, "b", 60.0, 40.0, 20.0, 10.0);
    let expect = bounds(&s, a).union(bounds(&s, b));
    let out = run(&mut s, "group.auto_arrange", json!({ "ids": [a, b] }));
    let g = out["group_id"].as_u64().unwrap();
    let frame = settings(&s, g).frame;
    assert!(
        close(frame.x0, expect.x0, 1e-9)
            && close(frame.y0, expect.y0, 1e-9)
            && close(frame.x1, expect.x1, 1e-9)
            && close(frame.y1, expect.y1, 1e-9),
        "{frame:?} {expect:?}"
    );
    assert_eq!(out["overflow"], json!([]));
    assert_eq!(out["places"].as_array().unwrap().len(), 2);
}

#[test]
fn group_auto_arrange_turns_a_plain_group_into_one() {
    let d = dirs();
    let mut s = session(&d);
    let ids = three(&mut s);
    let g = run(&mut s, "object.group", json!({ "ids": ids }))["group_id"]
        .as_u64()
        .unwrap();
    let out = run(
        &mut s,
        "group.auto_arrange",
        json!({ "group_id": g, "frame": { "x": 50.0, "y": 50.0, "w": 100.0, "h": 60.0 }, "layout": "grid" }),
    );
    assert_eq!(out["group_id"], json!(g));
    let doc = &s.doc().document;
    assert_eq!(doc.groups.len(), 1);
    assert_eq!(settings(&s, g).layout, Layout::Grid);
    let frame = Rect::new(50.0, 50.0, 150.0, 110.0);
    for id in ids {
        assert!(inside(bounds(&s, id), frame));
    }
    // ids and group_id together, and a group that is one already.
    invalid(
        try_run(
            &mut s,
            "group.auto_arrange",
            json!({ "ids": [ids[0]], "group_id": g }),
        ),
        "not both",
    );
    invalid(
        try_run(&mut s, "group.auto_arrange", json!({ "group_id": g })),
        "group.set_auto_arrange",
    );
    invalid(
        try_run(&mut s, "group.auto_arrange", json!({ "group_id": ids[0] })),
        "not a group",
    );
}

#[test]
fn setting_the_same_values_records_no_undo_step() {
    let d = dirs();
    let mut s = session(&d);
    let ids = three(&mut s);
    let g = auto(
        &mut s,
        &ids,
        AutoArrange::new(Rect::new(50.0, 50.0, 150.0, 110.0)),
    );
    let before = transforms(&s);
    let doc = s.doc().document.clone();
    let steps = undo_len(&s);
    let out = run(
        &mut s,
        "group.set_auto_arrange",
        json!({ "group_id": g, "layout": "pack", "spacing_mm": 5.0, "frame": { "x": 50.0, "y": 50.0, "w": 100.0, "h": 60.0 } }),
    );
    assert_eq!(out["places"].as_array().unwrap().len(), 3);
    assert_eq!(undo_len(&s), steps);
    assert_eq!(transforms(&s), before);
    assert_eq!(s.doc().document.groups, doc.groups);
}

#[test]
fn changing_the_frame_reflows_the_members() {
    let d = dirs();
    let mut s = session(&d);
    let ids = three(&mut s);
    let g = auto(&mut s, &ids, grid(Rect::new(50.0, 50.0, 150.0, 110.0)));
    let rows = |s: &Session| -> usize {
        let mut ys: Vec<i64> = ids
            .iter()
            .map(|id| (bounds(s, *id).y0 * 1000.0).round() as i64)
            .collect();
        ys.sort_unstable();
        ys.dedup();
        ys.len()
    };
    assert_eq!(rows(&s), 1);
    let steps = undo_len(&s);
    let out = run(
        &mut s,
        "group.set_auto_arrange",
        json!({ "group_id": g, "frame": { "x": 50.0, "y": 50.0, "w": 50.0, "h": 60.0 } }),
    );
    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(rows(&s), 2);
    assert_eq!(out["overflow"], json!([]));
    assert_eq!(settings(&s, g).frame, Rect::new(50.0, 50.0, 100.0, 110.0));
    for id in ids {
        assert!(inside(bounds(&s, id), settings(&s, g).frame));
    }
}

/// A group that turns its member `a` (30 x 10 in a 15 mm wide frame).
fn turned_group(s: &mut Session) -> (u64, u64, u64) {
    let a = rect(s, "a", 200.0, 200.0, 30.0, 10.0);
    let b = rect(s, "b", 240.0, 200.0, 5.0, 5.0);
    let g = auto(
        s,
        &[a, b],
        AutoArrange::new(Rect::new(50.0, 50.0, 65.0, 90.0)),
    );
    assert_eq!(rotation(s, a), 90.0);
    (g, a, b)
}

#[test]
fn turning_the_group_off_turns_members_back() {
    let d = dirs();
    let mut s = session(&d);
    let (g, a, b) = turned_group(&mut s);
    let centre = bounds(&s, a).center();
    let b_box = bounds(&s, b);
    let steps = undo_len(&s);
    let out = run(
        &mut s,
        "group.set_auto_arrange",
        json!({ "group_id": g, "auto_arrange": null }),
    );
    assert_eq!(out, json!({ "group_id": g, "plain": true }));
    assert_eq!(undo_len(&s), steps + 1);
    let node = s.doc().document.group_node(ObjectId(g)).unwrap();
    assert!(node.auto_arrange.is_none());
    assert_eq!(rotation(&s, a), 0.0);
    let now = bounds(&s, a).center();
    assert!(close(now.x, centre.x, 1e-9) && close(now.y, centre.y, 1e-9));
    assert_eq!(bounds(&s, b), b_box);
    // The plain group no longer arranges: a member moves on its own.
    run(&mut s, "object.move", json!({ "ids": [b], "dx_mm": 30.0 }));
    assert!(close(bounds(&s, b).x0, b_box.x0 + 30.0, 1e-9));
}

#[test]
fn auto_arrange_accepts_only_null() {
    let d = dirs();
    let mut s = session(&d);
    let (g, _, _) = turned_group(&mut s);
    for v in [json!(true), json!(false), json!({}), json!("plain")] {
        invalid(
            try_run(
                &mut s,
                "group.set_auto_arrange",
                json!({ "group_id": g, "auto_arrange": v }),
            ),
            "auto_arrange takes only null",
        );
    }
    invalid(
        try_run(
            &mut s,
            "group.set_auto_arrange",
            json!({ "group_id": g, "auto_arrange": null, "spacing_mm": 2.0 }),
        ),
        "give no settings",
    );
    invalid(
        try_run(&mut s, "group.set_auto_arrange", json!({ "group_id": g })),
        "at least one setting",
    );
    let schema = flatcraft_engine::commands::meta::schema_of("group.set_auto_arrange").unwrap();
    assert_eq!(
        schema["properties"]["auto_arrange"]["type"],
        json!("null"),
        "{schema}"
    );
    assert!(settings(&s, g).allow_turning);
}

#[test]
fn plain_true_turns_the_group_off_like_null() {
    let d = dirs();
    let mut s = session(&d);
    let (g, a, _) = turned_group(&mut s);
    invalid(
        try_run(
            &mut s,
            "group.set_auto_arrange",
            json!({ "group_id": g, "plain": true, "layout": "grid" }),
        ),
        "plain turns the group off; give no settings with it",
    );
    let out = run(
        &mut s,
        "group.set_auto_arrange",
        json!({ "group_id": g, "plain": true }),
    );
    assert_eq!(out["plain"], true);
    assert!(
        s.doc()
            .document
            .group_node(ObjectId(g))
            .unwrap()
            .auto_arrange
            .is_none()
    );
    assert_eq!(rotation(&s, a), 0.0);
    invalid(
        try_run(
            &mut s,
            "group.set_auto_arrange",
            json!({ "group_id": g, "layout": "grid" }),
        ),
        "not an Auto-arrange group",
    );
}

#[test]
fn a_project_keeps_its_auto_arrange_groups() {
    let d = dirs();
    let mut s = session(&d);
    let ids = three(&mut s);
    let g = auto(
        &mut s,
        &ids,
        AutoArrange {
            layout: Layout::Grid,
            across: flatcraft_core::auto_arrange::Across::Spread,
            spacing_mm: 3.0,
            around_others: false,
            ..AutoArrange::new(Rect::new(50.0, 50.0, 150.0, 110.0))
        },
    );
    let saved = settings(&s, g);
    let before = transforms(&s);
    let path = d.out.path().join("auto.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let out = run(&mut s, "project.open", json!({ "path": path }));
    assert_eq!(out["warnings"], json!([]));
    assert_eq!(settings(&s, g), saved);
    assert_eq!(transforms(&s), before);
}

#[test]
fn a_broken_auto_arrange_in_a_file_opens_as_a_plain_group() {
    for (key, value) in [("x1", None), ("spacing_mm", Some(500.0))] {
        let d = dirs();
        let mut s = session(&d);
        let ids = three(&mut s);
        let g = auto(
            &mut s,
            &ids,
            AutoArrange::new(Rect::new(50.0, 50.0, 150.0, 110.0)),
        );
        run(
            &mut s,
            "object.rename",
            json!({ "id": g, "name": "Stickers" }),
        );
        let before = transforms(&s);
        let path = d.out.path().join("broken.flatcraft");
        run(&mut s, "project.save", json!({ "path": path }));
        flatcraft_core::project::Archive::edit(&path, |a| {
            let auto = &mut a.project["groups"][0]["auto_arrange"];
            assert!(auto.is_object(), "{}", a.project);
            match value {
                // A frame 0 mm wide.
                None => auto["frame"][key] = auto["frame"]["x0"].clone(),
                Some(v) => auto[key] = json!(v),
            }
        })
        .unwrap();
        let out = run(&mut s, "project.open", json!({ "path": path }));
        assert_eq!(
            out["warnings"],
            json!(["Group 'Stickers' had broken Auto-arrange settings and is a plain group now."]),
            "{key}"
        );
        let node = s.doc().document.group_node(ObjectId(g)).unwrap();
        assert!(node.auto_arrange.is_none());
        assert_eq!(transforms(&s), before);
        assert!(s.doc().document.groups_valid());
    }
}

#[test]
fn document_state_shows_the_auto_arrange_value() {
    let d = dirs();
    let mut s = session(&d);
    let (g, a, _) = turned_group(&mut s);
    let plain_a = rect(&mut s, "p", 300.0, 300.0, 10.0, 10.0);
    let plain_b = rect(&mut s, "q", 320.0, 300.0, 10.0, 10.0);
    let p = run(&mut s, "object.group", json!({ "ids": [plain_a, plain_b] }))["group_id"]
        .as_u64()
        .unwrap();
    let state = run(&mut s, "document.state", json!({}));
    let groups = state["groups"].as_array().unwrap();
    let of = |id: u64| groups.iter().find(|x| x["id"] == json!(id)).unwrap();
    assert!(of(p).get("auto_arrange").is_none());
    let v = &of(g)["auto_arrange"];
    let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "across",
            "allow_turning",
            "around_others",
            "down",
            "frame",
            "layout",
            "overflow",
            "spacing_mm",
            "turned"
        ]
    );
    assert_eq!(
        v["frame"],
        json!({ "x": 50.0, "y": 50.0, "w": 15.0, "h": 40.0 })
    );
    assert_eq!(v["layout"], "pack");
    assert_eq!(v["across"], "left");
    assert_eq!(v["down"], "top");
    assert_eq!(v["spacing_mm"], 5.0);
    assert_eq!(v["allow_turning"], true);
    assert_eq!(v["around_others"], true);
    assert_eq!(v["turned"], json!([a]));
    assert_eq!(v["overflow"], json!([]));
}

#[test]
fn the_refusals_say_why() {
    let d = dirs();
    let mut s = session(&d);
    let ids = three(&mut s);
    let other = rect(&mut s, "x", 300.0, 300.0, 10.0, 10.0);
    // Nothing given, nothing selected.
    run(&mut s, "object.select", json!({ "ids": [] }));
    invalid(
        try_run(&mut s, "group.auto_arrange", json!({})),
        NEEDS_OBJECTS,
    );
    let g = auto(
        &mut s,
        &ids[..2],
        AutoArrange::new(Rect::new(50.0, 50.0, 150.0, 110.0)),
    );
    // The Auto-arrange group itself, a member of it, a plain group that
    // holds it.
    invalid(
        try_run(&mut s, "group.auto_arrange", json!({ "ids": [g, other] })),
        NO_NESTING,
    );
    invalid(
        try_run(&mut s, "group.auto_arrange", json!({ "ids": [ids[0]] })),
        NO_NESTING,
    );
    let outer = run(&mut s, "object.group", json!({ "ids": [g, ids[2]] }))["group_id"]
        .as_u64()
        .unwrap();
    invalid(
        try_run(&mut s, "group.auto_arrange", json!({ "group_id": outer })),
        NO_NESTING,
    );
    // Frames too small or too far away.
    for frame in [
        json!({ "x": 0.0, "y": 0.0, "w": 0.5, "h": 10.0 }),
        json!({ "x": 0.0, "y": 0.0, "w": 10.0, "h": 0.0 }),
        json!({ "x": 2e6, "y": 0.0, "w": 10.0, "h": 10.0 }),
    ] {
        let r = try_run(
            &mut s,
            "group.auto_arrange",
            json!({ "ids": [other], "frame": frame }),
        );
        assert!(matches!(r, Err(CommandError::InvalidParams(_))), "{r:?}");
        let r = try_run(
            &mut s,
            "group.set_auto_arrange",
            json!({ "group_id": g, "frame": frame }),
        );
        assert!(matches!(r, Err(CommandError::InvalidParams(_))), "{r:?}");
    }
    invalid(
        try_run(
            &mut s,
            "group.auto_arrange",
            json!({ "ids": [other], "spacing_mm": 101.0 }),
        ),
        "spacing_mm must be from 0 to 100",
    );
}
