//! Auto-arrange groups: the pass that arranges them after every change,
//! in the same undo step as the change.

use flatcraft_core::auto_arrange::{AutoArrange, Layout};
use flatcraft_core::document::ObjectId;
use flatcraft_core::transform::Transform;
use flatcraft_device::ProfileStore;
use flatcraft_engine::auto_group::{
    HOLDS_AUTO_SCALE, MEMBER_PLACED, NEEDS_OBJECTS, NO_NESTING, NO_TURN, pass,
};
use flatcraft_engine::commands::arrange::{NO_ROOM, NOTHING_TO_PLACE};
use flatcraft_engine::commands::{arrange_bounds, knife_of};
use flatcraft_engine::placement;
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
    pass::run(
        doc,
        &before,
        knife,
        false,
        &Default::default(),
        &Default::default(),
    )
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

/// `inner` lies in `outer`, up to the fit tolerance (a box sized exactly
/// for a frame may reach a hair past it).
fn inside(inner: Rect, outer: Rect) -> bool {
    let e = placement::FRAME_FIT_MM;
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
fn a_frame_sized_exactly_for_n_imported_squares_holds_n() {
    // 7 x 10 mm + 6 x 5 mm = 100 mm, though an imported 10 mm square is
    // a hair wider than 10 mm.
    for layout in [Layout::Pack, Layout::Grid] {
        let d = dirs();
        let mut s = session(&d);
        let ids: Vec<u64> = (0..14)
            .map(|k| rect(&mut s, "r", 200.0 + 15.0 * f64::from(k), 200.0, 10.0, 10.0))
            .collect();
        let frame = Rect::new(0.0, 0.0, 100.0, 25.0);
        let g = auto(
            &mut s,
            &ids,
            AutoArrange {
                layout,
                allow_turning: false,
                ..AutoArrange::new(frame)
            },
        );
        assert!(settings(&s, g).overflow.is_empty(), "{layout:?}");
        for id in &ids {
            let b = bounds(&s, *id);
            assert!(inside(b, frame.inflate(1e-3, 1e-3)), "{layout:?} {b:?}");
        }
    }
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
    let arranged = pass::affected(&g, &doc, knife, true, false);
    assert_eq!(arranged.len(), 1);
    pass::run(
        &mut doc,
        &g,
        knife,
        true,
        &Default::default(),
        &Default::default(),
    );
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
    assert!(pass::affected(&doc_before, &s.doc().document, knife, false, false).is_empty());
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
    assert!(
        pass::run(
            &mut doc,
            &moved,
            knife,
            true,
            &Default::default(),
            &Default::default()
        )
        .is_empty()
    );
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
    assert!(pass::affected(doc, doc, knife, false, false).is_empty());
    assert_eq!(
        pass::affected(doc, doc, knife, true, false),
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
    // The size limits count from this one; a new blade alone keeps them.
    p.detail_offset_mm = Some(0.9);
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
    // object.move refuses a member; a change that moved one alone (as a
    // window drag that snaps back does) goes through the pass.
    let knife = knife_of(&s);
    let doc = &mut s.doc_mut().document;
    let was = doc.clone();
    doc.get_mut(ObjectId(ids[0])).unwrap().transform.center_mm.x += 10.0;
    pass::run(
        doc,
        &was,
        knife,
        false,
        &Default::default(),
        &Default::default(),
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
#[ignore = "speed test, run by hand: cargo test -p flatcraft-engine --test all auto_group:: -- --ignored"]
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
fn turning_the_group_off_keeps_members_as_they_lie() {
    let d = dirs();
    let mut s = session(&d);
    let (g, a, b) = turned_group(&mut s);
    let a_box = bounds(&s, a);
    let b_box = bounds(&s, b);
    let steps = undo_len(&s);
    let out = run(
        &mut s,
        "group.set_auto_arrange",
        json!({ "group_id": g, "auto_arrange": null }),
    );
    assert_eq!(
        out,
        json!({ "group_id": g, "plain": true, "outside_frame": [] })
    );
    assert_eq!(undo_len(&s), steps + 1);
    let node = s.doc().document.group_node(ObjectId(g)).unwrap();
    assert!(node.auto_arrange.is_none());
    // The quarter turn the group gave a becomes its own angle.
    assert_eq!(rotation(&s, a), 90.0);
    assert_eq!(bounds(&s, a), a_box);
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
    assert_eq!(rotation(&s, a), 90.0, "a keeps the group's quarter turn");
    invalid(
        try_run(
            &mut s,
            "group.set_auto_arrange",
            json!({ "group_id": g, "layout": "grid" }),
        ),
        "not an Auto-arrange group",
    );
}

/// The command turns the objects back, and the change after it not once more.
#[test]
fn turning_off_by_command_gives_the_own_angle_back() {
    for change in [
        json!({ "allow_turning": false }),
        json!({ "layout": "grid" }),
    ] {
        let d = dirs();
        let mut s = session(&d);
        let (g, a, _) = turned_group(&mut s);
        let angle = |s: &Session| {
            let doc = &s.doc().document;
            doc.get(ObjectId(a)).unwrap().transform.rotation_deg
        };
        assert_eq!(angle(&s), 90.0);
        let mut p = change.clone();
        p["group_id"] = json!(g);
        run(&mut s, "group.set_auto_arrange", p);
        assert_eq!(angle(&s), 0.0, "{change}");
        assert!(settings(&s, g).turned.is_empty(), "{change}");
    }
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
            "fit",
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

// ---------------------------------------------------------------- whole-group actions

fn refused(r: Result<Value, CommandError>, says: &str) {
    match r {
        Err(CommandError::Refused(m)) => assert_eq!(m, says),
        other => panic!("expected Refused with {says:?}, got {other:?}"),
    }
}

fn area(s: &mut Session) -> Rect {
    let a = &run(s, "document.state", json!({}))["cutting_area_mm"];
    rect_of(a)
}

fn parent(s: &Session, id: u64) -> Option<u64> {
    s.doc().document.tree().parent(ObjectId(id)).map(|p| p.0)
}

/// The frame of `g` moved by the same vector as every member, and kept
/// its size; returns that vector.
fn moved_alike(s: &Session, g: u64, frame: Rect, members: &[(u64, Rect)]) -> kurbo::Vec2 {
    let now = settings(s, g).frame;
    let d = now.origin() - frame.origin();
    assert!(
        close(now.width(), frame.width(), 1e-9) && close(now.height(), frame.height(), 1e-9),
        "{now:?} from {frame:?}"
    );
    for (id, b) in members {
        let m = bounds(s, *id);
        assert!(
            close(m.x0, b.x0 + d.x, 1e-6) && close(m.y0, b.y0 + d.y, 1e-6),
            "{id}: {m:?} from {b:?} by {d:?}"
        );
    }
    d
}

fn snapshot(s: &Session, g: u64, ids: &[u64]) -> (Rect, Vec<(u64, Rect)>) {
    (
        settings(s, g).frame,
        ids.iter().map(|id| (*id, bounds(s, *id))).collect(),
    )
}

fn group_of(s: &Session, id: u64) -> u64 {
    parent(s, id).unwrap()
}

#[test]
fn whole_group_actions_move_the_frame() {
    let d = dirs();
    let mut s = session(&d);
    let (ids, x) = group_and_outsider(&mut s, true);
    let g = group_of(&s, ids[0]);
    let area = area(&mut s);

    // A relative move.
    let (frame, members) = snapshot(&s, g, &ids);
    run(&mut s, "object.move", json!({ "ids": [g], "dx_mm": 10.0 }));
    let v = moved_alike(&s, g, frame, &members);
    assert!(close(v.x, 10.0, 1e-9) && close(v.y, 0.0, 1e-9), "{v:?}");

    // x_mm puts the frame's left edge there: the box is the frame.
    let (frame, members) = snapshot(&s, g, &ids);
    run(&mut s, "object.move", json!({ "ids": [g], "x_mm": 100.0 }));
    moved_alike(&s, g, frame, &members);
    assert!(close(settings(&s, g).frame.x0, 100.0, 1e-9));

    // Align left to the cutting area: the frame's left edge goes there.
    let (frame, members) = snapshot(&s, g, &ids);
    run(
        &mut s,
        "arrange.align",
        json!({ "ids": [g], "mode": "left", "relative_to": "cutting_area" }),
    );
    moved_alike(&s, g, frame, &members);
    assert!(close(settings(&s, g).frame.x0, area.x0, 1e-9));

    // Arrange once with the group chosen: it packs by its frame, at the
    // top-left of the cutting area.
    run(
        &mut s,
        "object.move",
        json!({ "ids": [g], "dx_mm": 37.0, "dy_mm": 41.0 }),
    );
    let (frame, members) = snapshot(&s, g, &ids);
    let out = run(&mut s, "arrange.auto", json!({ "ids": [g] }));
    assert_eq!(out["placed"], json!([g]), "{out}");
    moved_alike(&s, g, frame, &members);
    let now = settings(&s, g).frame;
    assert!(
        close(now.x0, area.x0, 1e-6) && close(now.y0, area.y0, 1e-6),
        "{now:?} in {area:?}"
    );

    // A plain group around it moves it along.
    let p = run(&mut s, "object.group", json!({ "ids": [g, x] }))["group_id"]
        .as_u64()
        .unwrap();
    let (frame, members) = snapshot(&s, g, &ids);
    run(
        &mut s,
        "object.move",
        json!({ "ids": [p], "dx_mm": 7.0, "dy_mm": 9.0 }),
    );
    let v = moved_alike(&s, g, frame, &members);
    assert!(close(v.x, 7.0, 1e-9) && close(v.y, 9.0, 1e-9), "{v:?}");
}

#[test]
fn distribute_spreads_auto_groups_by_their_frames() {
    let d = dirs();
    let mut s = session(&d);
    let frames = [
        Rect::new(20.0, 20.0, 60.0, 60.0),
        Rect::new(100.0, 20.0, 130.0, 60.0),
        Rect::new(200.0, 20.0, 260.0, 60.0),
    ];
    let mut groups = Vec::new();
    for (k, f) in frames.iter().enumerate() {
        let m = rect(&mut s, "m", 20.0 + 40.0 * k as f64, 200.0, 10.0, 10.0);
        groups.push((auto(&mut s, &[m], AutoArrange::new(*f)), m));
    }
    let (g, m) = groups[1];
    let (frame, members) = snapshot(&s, g, &[m]);
    let ids: Vec<u64> = groups.iter().map(|(g, _)| *g).collect();
    let out = run(
        &mut s,
        "arrange.distribute",
        json!({ "ids": ids, "axis": "horizontal" }),
    );
    // (240 - 130) / 2 between the frames.
    assert!(close(out["gap_mm"].as_f64().unwrap(), 55.0, 1e-9), "{out}");
    moved_alike(&s, g, frame, &members);
    assert!(close(settings(&s, g).frame.x0, 115.0, 1e-9));
}

#[test]
fn copies_copy_the_frame() {
    let d = dirs();
    let mut s = session(&d);
    let (g, a, _) = turned_group(&mut s);
    let frame = settings(&s, g).frame;
    let out = run(
        &mut s,
        "object.copies",
        json!({ "id": g, "count": 2, "gap_mm": 5.0 }),
    );
    let copies: Vec<u64> = out["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    assert_eq!(copies.len(), 2);
    let tree = s.doc().document.tree();
    for (k, c) in copies.iter().enumerate() {
        let copy = settings(&s, *c);
        let step = (k + 1) as f64 * (frame.width() + 5.0);
        assert!(
            close(copy.frame.x0, frame.x0 + step, 1e-9)
                && close(copy.frame.y0, frame.y0, 1e-9)
                && close(copy.frame.width(), frame.width(), 1e-9),
            "{:?}",
            copy.frame
        );
        let leaves = tree.leaves_of(ObjectId(*c));
        assert_eq!(leaves.len(), 2);
        // The copy of the turned member is listed as turned, by its new id.
        assert_eq!(copy.turned, vec![leaves[0]]);
        assert_eq!(rotation(&s, leaves[0].0), rotation(&s, a));
        for l in leaves {
            assert!(inside(bounds(&s, l.0), copy.frame));
        }
    }
}

/// A group with three 20 x 10 members in the frame (20,20)-(80,60).
fn small_group(s: &mut Session, around_others: bool) -> (u64, [u64; 3]) {
    let ids = three(s);
    let g = auto(
        s,
        &ids,
        AutoArrange {
            around_others,
            ..AutoArrange::new(Rect::new(20.0, 20.0, 80.0, 60.0))
        },
    );
    (g, ids)
}

fn new_id(out: &Value) -> u64 {
    out["ids"][0].as_u64().unwrap()
}

#[test]
fn a_duplicated_group_lands_on_the_nearest_free_spot() {
    let d = dirs();
    let mut s = session(&d);
    let (g, _) = small_group(&mut s, true);
    // Something in the way of the plain offset.
    let x = rect(&mut s, "x", 30.0, 70.0, 60.0, 20.0);
    let area = area(&mut s);
    let frame = settings(&s, g).frame;
    let taken = vec![frame, bounds(&s, x)];
    let want = placement::nearest_free_spot(
        area,
        &taken,
        frame.size().to_vec2(),
        5.0,
        frame.origin() + kurbo::Vec2::new(10.0, 10.0),
    )
    .unwrap();
    let steps = undo_len(&s);
    let c = new_id(&run(&mut s, "object.duplicate", json!({ "ids": [g] })));
    assert_eq!(undo_len(&s), steps + 1);
    let copy = settings(&s, c);
    assert!(
        close(copy.frame.x0, want.x, 1e-9) && close(copy.frame.y0, want.y, 1e-9),
        "{:?} wants {want:?}",
        copy.frame
    );
    assert!(close(copy.frame.width(), frame.width(), 1e-9));
    assert!(close(copy.frame.height(), frame.height(), 1e-9));
    assert!(inside(copy.frame, area));
    for b in &taken {
        assert!(
            separation(copy.frame, *b) >= 5.0 - 1e-6,
            "{:?} {b:?}",
            copy.frame
        );
    }
    let tree = s.doc().document.tree();
    let leaves = tree.leaves_of(ObjectId(c));
    assert_eq!(leaves.len(), 3);
    let boxes: Vec<Rect> = leaves.iter().map(|l| bounds(&s, l.0)).collect();
    assert!(boxes.iter().all(|b| inside(*b, copy.frame)), "{boxes:?}");
    assert!(no_two_overlap(&boxes));
    assert!(copy.overflow.is_empty());

    // Two more at once: each takes the next nearest spot, clear of the
    // first ones.
    let out = run(
        &mut s,
        "object.duplicate",
        json!({ "ids": [g], "count": 2 }),
    );
    let a = settings(&s, out["ids"][0].as_u64().unwrap()).frame;
    let b = settings(&s, out["ids"][1].as_u64().unwrap()).frame;
    for f in [a, b] {
        assert!(inside(f, area));
        for o in [frame, copy.frame, bounds(&s, x)] {
            assert!(separation(f, o) >= 5.0 - 1e-6, "{f:?} {o:?}");
        }
    }
    assert!(separation(a, b) >= 5.0 - 1e-6, "{a:?} {b:?}");
}

#[test]
fn a_duplicated_group_without_room_goes_right_of_the_original() {
    let d = dirs();
    let mut s = session(&d);
    let (g, _) = small_group(&mut s, false);
    let area = area(&mut s);
    // One base shape over the whole cutting area: no free spot anywhere.
    rect(
        &mut s,
        "base",
        area.x0,
        area.y0,
        area.width(),
        area.height(),
    );
    let frame = settings(&s, g).frame;
    let c = new_id(&run(&mut s, "object.duplicate", json!({ "ids": [g] })));
    let copy = settings(&s, c).frame;
    assert!(
        close(copy.x0, frame.x1 + 5.0, 1e-9) && close(copy.y0, frame.y0, 1e-9),
        "{copy:?}"
    );
    let tree = s.doc().document.tree();
    for l in tree.leaves_of(ObjectId(c)) {
        assert!(inside(bounds(&s, l.0), copy));
    }
    // Two at once without room: the first right of the original, the
    // second right of the first.
    let out = run(
        &mut s,
        "object.duplicate",
        json!({ "ids": [g], "count": 2 }),
    );
    let first = settings(&s, out["ids"][0].as_u64().unwrap()).frame;
    let second = settings(&s, out["ids"][1].as_u64().unwrap()).frame;
    assert!(close(first.x0, frame.x1 + 5.0, 1e-9), "{first:?}");
    assert!(
        close(second.x0, first.x1 + 5.0, 1e-9) && close(second.y0, frame.y0, 1e-9),
        "{second:?} after {first:?}"
    );
}

#[test]
fn scaling_the_group_resizes_the_frame_only() {
    let d = dirs();
    let mut s = session(&d);
    let (ids, x) = group_and_outsider(&mut s, true);
    let g = group_of(&s, ids[0]);
    let frame = settings(&s, g).frame;
    let sizes: Vec<kurbo::Size> = ids.iter().map(|id| bounds(&s, *id).size()).collect();
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [g], "width_mm": 200.0, "keep_aspect": false }),
    );
    let now = settings(&s, g).frame;
    assert!(close(now.width(), 200.0, 1e-9), "{now:?}");
    assert!(close(now.height(), frame.height(), 1e-9), "{now:?}");
    assert!(close(now.center().x, frame.center().x, 1e-9));
    for (id, size) in ids.iter().zip(&sizes) {
        let b = bounds(&s, *id);
        assert!(close(b.width(), size.width, 1e-9) && close(b.height(), size.height, 1e-9));
        assert!(inside(b, now));
    }
    // A factor scales both sides, about the anchor.
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [g], "factor": 0.5, "anchor": "top_left" }),
    );
    let half = settings(&s, g).frame;
    assert!(close(half.x0, now.x0, 1e-9) && close(half.y0, now.y0, 1e-9));
    assert!(close(half.width(), 100.0, 1e-9) && close(half.height(), now.height() / 2.0, 1e-9));
    // A selection with the group and something else, or a plain group
    // that holds it, is refused.
    let steps = undo_len(&s);
    refused(
        try_run(
            &mut s,
            "object.scale",
            json!({ "ids": [g, x], "factor": 2.0 }),
        ),
        HOLDS_AUTO_SCALE,
    );
    refused(
        try_run(
            &mut s,
            "object.scale",
            json!({ "ids": [g, x], "factor": 2.0, "group": true }),
        ),
        HOLDS_AUTO_SCALE,
    );
    let p = run(&mut s, "object.group", json!({ "ids": [g, x] }))["group_id"]
        .as_u64()
        .unwrap();
    refused(
        try_run(&mut s, "object.scale", json!({ "ids": [p], "factor": 2.0 })),
        HOLDS_AUTO_SCALE,
    );
    assert_eq!(undo_len(&s), steps + 1, "only the group command");
    // A member alone scales, and the group arranges again.
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [ids[0]], "factor": 2.0 }),
    );
    let b = bounds(&s, ids[0]);
    assert!(close(b.width(), sizes[0].width * 2.0, 1e-6), "{b:?}");
}

#[test]
fn turning_or_mirroring_the_group_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    let (g, _) = small_group(&mut s, true);
    let steps = undo_len(&s);
    let before = transforms(&s);
    for (cmd, params) in [
        ("object.rotate", json!({ "ids": [g], "degrees": 90.0 })),
        ("object.rotate", json!({ "ids": [g], "angle_deg": 45.0 })),
        ("object.mirror", json!({ "ids": [g], "axis": "horizontal" })),
        ("object.circular_copies", json!({ "ids": [g], "count": 3 })),
    ] {
        refused(try_run(&mut s, cmd, params), NO_TURN);
    }
    assert_eq!(undo_len(&s), steps);
    assert_eq!(transforms(&s), before);
}

#[test]
fn turning_a_plain_group_that_holds_one_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    let (g, _) = small_group(&mut s, true);
    let x = rect(&mut s, "x", 200.0, 200.0, 10.0, 10.0);
    let p = run(&mut s, "object.group", json!({ "ids": [g, x] }))["group_id"]
        .as_u64()
        .unwrap();
    refused(
        try_run(
            &mut s,
            "object.rotate",
            json!({ "ids": [p], "degrees": 90.0 }),
        ),
        NO_TURN,
    );
    refused(
        try_run(
            &mut s,
            "object.mirror",
            json!({ "ids": [p], "axis": "vertical" }),
        ),
        NO_TURN,
    );
}

#[test]
fn moving_a_member_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    let (g, ids) = small_group(&mut s, true);
    let y = rect(&mut s, "y", 200.0, 260.0, 10.0, 10.0);
    let z = rect(&mut s, "z", 240.0, 260.0, 10.0, 10.0);
    let steps = undo_len(&s);
    let before = transforms(&s);
    for (cmd, params) in [
        ("object.move", json!({ "ids": [ids[0]], "dx_mm": 5.0 })),
        ("object.move", json!({ "ids": [ids[0]], "x_mm": 5.0 })),
        (
            "arrange.align",
            json!({ "ids": [ids[0], ids[1]], "mode": "left" }),
        ),
        (
            "arrange.distribute",
            json!({ "ids": [ids[0], y, z], "axis": "horizontal" }),
        ),
        ("arrange.auto", json!({ "ids": [ids[0]] })),
    ] {
        refused(try_run(&mut s, cmd, params), MEMBER_PLACED);
    }
    // The selection: a member picked inside the entered group.
    run(&mut s, "object.select", json!({ "ids": [ids[1]] }));
    refused(
        try_run(&mut s, "object.move", json!({ "dx_mm": 5.0 })),
        MEMBER_PLACED,
    );
    refused(try_run(&mut s, "arrange.auto", json!({})), MEMBER_PLACED);
    assert_eq!(undo_len(&s), steps);
    assert_eq!(transforms(&s), before);
    // The whole group still moves.
    run(&mut s, "object.move", json!({ "ids": [g], "dx_mm": 5.0 }));
}

#[test]
fn a_member_may_turn_and_the_group_rearranges() {
    let d = dirs();
    let mut s = session(&d);
    let (g, ids) = small_group(&mut s, true);
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [ids[0]], "degrees": 90.0 }),
    );
    assert_eq!(rotation(&s, ids[0]), 90.0);
    let frame = settings(&s, g).frame;
    let boxes: Vec<Rect> = ids.iter().map(|id| bounds(&s, *id)).collect();
    assert!(boxes.iter().all(|b| inside(*b, frame)), "{boxes:?}");
    assert!(no_two_overlap(&boxes));
    // A member mirrors too.
    run(
        &mut s,
        "object.mirror",
        json!({ "ids": [ids[1]], "axis": "horizontal" }),
    );
    let boxes: Vec<Rect> = ids.iter().map(|id| bounds(&s, *id)).collect();
    assert!(boxes.iter().all(|b| inside(*b, frame)), "{boxes:?}");
}

#[test]
fn nesting_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    let (g1, _) = small_group(&mut s, true);
    let m = rect(&mut s, "m", 200.0, 200.0, 10.0, 10.0);
    let g2 = auto(
        &mut s,
        &[m],
        AutoArrange::new(Rect::new(150.0, 20.0, 250.0, 120.0)),
    );
    invalid(
        try_run(
            &mut s,
            "object.move_to_group",
            json!({ "ids": [g1], "group_id": g2 }),
        ),
        NO_NESTING,
    );
    // Into a plain group: fine.
    let y = rect(&mut s, "y", 200.0, 260.0, 10.0, 10.0);
    let z = rect(&mut s, "z", 220.0, 260.0, 10.0, 10.0);
    let p = run(&mut s, "object.group", json!({ "ids": [y, z] }))["group_id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "object.move_to_group",
        json!({ "ids": [g1], "group_id": p }),
    );
    assert_eq!(parent(&s, g1), Some(p));
    assert!(settings(&s, g1).frame.width() > 0.0);
    // That plain group now holds one: it cannot go into g2.
    invalid(
        try_run(
            &mut s,
            "object.move_to_group",
            json!({ "ids": [p], "group_id": g2 }),
        ),
        NO_NESTING,
    );
    // Members picked inside g1 make a plain group inside it, one unit;
    // g2 cannot go into that one either.
    let leaves: Vec<u64> = s
        .doc()
        .document
        .tree()
        .leaves_of(ObjectId(g1))
        .iter()
        .map(|l| l.0)
        .collect();
    let q = run(
        &mut s,
        "object.group",
        json!({ "ids": [leaves[0], leaves[1]] }),
    )["group_id"]
        .as_u64()
        .unwrap();
    assert_eq!(parent(&s, q), Some(g1));
    let units: Vec<ObjectId> = pass::units(&s.doc().document, ObjectId(g1))
        .into_iter()
        .map(|u| u.key)
        .collect();
    assert_eq!(units, vec![ObjectId(q), ObjectId(leaves[2])]);
    invalid(
        try_run(
            &mut s,
            "object.move_to_group",
            json!({ "ids": [g2], "group_id": q }),
        ),
        NO_NESTING,
    );
}

#[test]
fn move_to_group_with_a_move_is_one_undo_step() {
    let d = dirs();
    let mut s = session(&d);
    let (g, _) = small_group(&mut s, true);
    let a = rect(&mut s, "a", 200.0, 200.0, 10.0, 10.0);
    let before = transforms(&s);
    let start = bounds(&s, a);
    let steps = undo_len(&s);
    let out = run(
        &mut s,
        "object.move_to_group",
        json!({ "ids": [a], "group_id": g, "moved_by_mm": [5.0, 5.0] }),
    );
    assert_eq!(out["moved_by_mm"], json!([5.0, 5.0]));
    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(parent(&s, a), Some(g));
    let frame = settings(&s, g).frame;
    assert!(inside(bounds(&s, a), frame), "arranged in the frame");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(parent(&s, a), None);
    assert_eq!(bounds(&s, a), start);
    assert_eq!(transforms(&s), before);
    // Out again by a drag: it leaves and lands where it was dropped.
    run(&mut s, "edit.redo", json!({}));
    let at = bounds(&s, a);
    run(
        &mut s,
        "object.move_to_group",
        json!({ "ids": [a], "moved_by_mm": [150.0, 150.0] }),
    );
    assert_eq!(parent(&s, a), None);
    let now = bounds(&s, a);
    assert!(close(now.x0, at.x0 + 150.0, 1e-9) && close(now.y0, at.y0 + 150.0, 1e-9));
    invalid(
        try_run(
            &mut s,
            "object.move_to_group",
            json!({ "ids": [a], "moved_by_mm": [1.0, 20000.0] }),
        ),
        "moved_by_mm[1] must be from -10000 to 10000; it was 20000",
    );
}

#[test]
fn ungroup_keeps_members_in_place() {
    let d = dirs();
    let mut s = session(&d);
    let (g, ids) = small_group(&mut s, true);
    // The frame is sized exactly for two members and a third one turned;
    // the turned one turns back (checked below), the others stay.
    let turned = settings(&s, g).turned;
    assert_eq!(turned.len(), 1);
    let before: Vec<Rect> = ids.iter().map(|id| bounds(&s, *id)).collect();
    run(&mut s, "object.ungroup", json!({ "ids": [g] }));
    assert!(s.doc().document.group_node(ObjectId(g)).is_none());
    for (id, b) in ids.iter().zip(before) {
        assert_eq!(parent(&s, *id), None);
        if !turned.contains(&ObjectId(*id)) {
            assert_eq!(bounds(&s, *id), b);
        }
    }
    // A member the group turned turns back to its own angle, in place.
    let (g, a, b) = turned_group(&mut s);
    let centre = bounds(&s, a).center();
    let b_box = bounds(&s, b);
    run(&mut s, "object.ungroup", json!({ "ids": [g] }));
    assert_eq!(rotation(&s, a), 0.0);
    let now = bounds(&s, a).center();
    assert!(close(now.x, centre.x, 1e-9) && close(now.y, centre.y, 1e-9));
    assert_eq!(bounds(&s, b), b_box);
}

#[test]
fn an_agent_move_over_a_frame_does_not_join() {
    let d = dirs();
    let mut s = session(&d);
    let (ids, x) = group_and_outsider(&mut s, true);
    let g = group_of(&s, ids[0]);
    let frame = settings(&s, g).frame;
    let c = frame.center();
    try_run(
        &mut s,
        "object.move",
        json!({ "ids": [x], "center_mm": [c.x, c.y] }),
    )
    .unwrap();
    assert_eq!(parent(&s, x), None);
    // It is an obstacle: no member that has a place overlaps it.
    let xb = bounds(&s, x);
    let overflow = settings(&s, g).overflow;
    for id in ids {
        if !overflow.contains(&ObjectId(id)) {
            assert!(!overlap(bounds(&s, id), xb));
        }
    }
}

#[test]
fn a_duplicate_of_a_member_is_a_member() {
    let d = dirs();
    let mut s = session(&d);
    let (g, ids) = small_group(&mut s, true);
    let c = new_id(&run(&mut s, "object.duplicate", json!({ "ids": [ids[0]] })));
    assert_eq!(parent(&s, c), Some(g));
    let frame = settings(&s, g).frame;
    let mut all: Vec<u64> = ids.to_vec();
    all.push(c);
    let overflow = settings(&s, g).overflow;
    let boxes: Vec<Rect> = all
        .iter()
        .filter(|id| !overflow.contains(&ObjectId(**id)))
        .map(|id| bounds(&s, *id))
        .collect();
    assert!(boxes.iter().all(|b| inside(*b, frame)), "{boxes:?}");
    assert!(no_two_overlap(&boxes));
    // Copies of a member are members too.
    let out = run(&mut s, "object.copies", json!({ "id": ids[1], "count": 1 }));
    assert_eq!(parent(&s, new_id(&out)), Some(g));
}

// ---------------------------------------------------------------- a lone member

/// An Auto-arrange group with one 20 x 10 member in the frame
/// (20,20)-(80,60).
fn lone(s: &mut Session) -> (u64, u64) {
    let m = rect(s, "m", 200.0, 200.0, 20.0, 10.0);
    let g = auto(s, &[m], AutoArrange::new(Rect::new(20.0, 20.0, 80.0, 60.0)));
    (g, m)
}

#[test]
fn a_lone_member_cannot_be_moved_on_its_own() {
    let d = dirs();
    let mut s = session(&d);
    let (g, m) = lone(&mut s);
    let y = rect(&mut s, "y", 200.0, 260.0, 10.0, 10.0);
    let z = rect(&mut s, "z", 240.0, 260.0, 10.0, 10.0);
    let steps = undo_len(&s);
    let before = transforms(&s);
    for (cmd, params) in [
        ("object.move", json!({ "ids": [m], "dx_mm": 5.0 })),
        (
            "object.move",
            json!({ "ids": [m], "dx_mm": 1.0, "coalesce_key": "nudge" }),
        ),
        ("object.move", json!({ "ids": [m], "x_mm": 5.0 })),
        (
            "arrange.align",
            json!({ "ids": [m], "mode": "left", "relative_to": "cutting_area" }),
        ),
        (
            "arrange.distribute",
            json!({ "ids": [m, y, z], "axis": "horizontal" }),
        ),
        ("arrange.auto", json!({ "ids": [m] })),
    ] {
        refused(try_run(&mut s, cmd, params), MEMBER_PLACED);
    }
    assert_eq!(undo_len(&s), steps);
    assert_eq!(transforms(&s), before);
    // Its group's id moves the whole group, frame and all.
    let (frame, members) = snapshot(&s, g, &[m]);
    run(&mut s, "object.move", json!({ "ids": [g], "x_mm": 100.0 }));
    moved_alike(&s, g, frame, &members);
    assert!(close(settings(&s, g).frame.x0, 100.0, 1e-9));
}

#[test]
fn a_lone_member_scales_and_turns_on_its_own() {
    let d = dirs();
    let mut s = session(&d);
    let (g, m) = lone(&mut s);
    let frame = settings(&s, g).frame;
    let size = bounds(&s, m).size();
    run(&mut s, "object.scale", json!({ "ids": [m], "factor": 1.5 }));
    assert_eq!(settings(&s, g).frame, frame, "the frame stays");
    assert!(close(bounds(&s, m).width(), size.width * 1.5, 1e-6));
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [m], "degrees": 90.0 }),
    );
    assert_eq!(rotation(&s, m), 90.0);
    run(
        &mut s,
        "object.mirror",
        json!({ "ids": [m], "axis": "horizontal" }),
    );
    assert!(s.doc().document.get(ObjectId(m)).unwrap().transform.mirror);
    assert_eq!(settings(&s, g).frame, frame);
    assert!(inside(bounds(&s, m), frame));
    assert_eq!(parent(&s, m), Some(g));
    // The group's own id still scales the frame.
    run(&mut s, "object.scale", json!({ "ids": [g], "factor": 2.0 }));
    assert!(close(
        settings(&s, g).frame.width(),
        frame.width() * 2.0,
        1e-9
    ));
}

#[test]
fn copies_of_a_lone_member_are_members() {
    let d = dirs();
    let mut s = session(&d);
    let (g, m) = lone(&mut s);
    let frame = settings(&s, g).frame;
    let c = new_id(&run(&mut s, "object.duplicate", json!({ "ids": [m] })));
    assert_eq!(parent(&s, c), Some(g));
    assert_eq!(settings(&s, g).frame, frame);
    let k = new_id(&run(
        &mut s,
        "object.copies",
        json!({ "id": m, "count": 1 }),
    ));
    assert_eq!(parent(&s, k), Some(g));
    assert_eq!(settings(&s, g).frame, frame);
    let boxes: Vec<Rect> = [m, c, k].iter().map(|id| bounds(&s, *id)).collect();
    assert!(boxes.iter().all(|b| inside(*b, frame)), "{boxes:?}");
    assert!(no_two_overlap(&boxes));
}

#[test]
fn a_lone_member_leaves_by_move_to_group() {
    let d = dirs();
    let mut s = session(&d);
    let (g, m) = lone(&mut s);
    let at = bounds(&s, m);
    let steps = undo_len(&s);
    run(
        &mut s,
        "object.move_to_group",
        json!({ "ids": [m], "moved_by_mm": [150.0, 150.0] }),
    );
    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(parent(&s, m), None);
    assert!(
        s.doc().document.group_node(ObjectId(g)).is_none(),
        "an empty group goes"
    );
    let now = bounds(&s, m);
    assert!(close(now.x0, at.x0 + 150.0, 1e-9) && close(now.y0, at.y0 + 150.0, 1e-9));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(parent(&s, m), Some(g));
    // Into another Auto-arrange group: it joins it, and its old group goes.
    let n = rect(&mut s, "n", 260.0, 200.0, 10.0, 10.0);
    let g2 = auto(
        &mut s,
        &[n],
        AutoArrange::new(Rect::new(150.0, 20.0, 250.0, 120.0)),
    );
    run(
        &mut s,
        "object.move_to_group",
        json!({ "ids": [m], "group_id": g2, "moved_by_mm": [130.0, 0.0] }),
    );
    assert_eq!(parent(&s, m), Some(g2));
    assert!(s.doc().document.group_node(ObjectId(g)).is_none());
    assert!(inside(bounds(&s, m), settings(&s, g2).frame));
}

#[test]
fn a_lone_member_the_group_turned_turns_back_when_it_leaves() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 30.0, 10.0);
    let g = auto(
        &mut s,
        &[a],
        AutoArrange::new(Rect::new(50.0, 50.0, 65.0, 90.0)),
    );
    assert_eq!(rotation(&s, a), 90.0);
    assert_eq!(settings(&s, g).turned, vec![ObjectId(a)]);
    let centre = bounds(&s, a).center();
    run(
        &mut s,
        "object.move_to_group",
        json!({ "ids": [a], "moved_by_mm": [0.0, 0.0] }),
    );
    assert_eq!(parent(&s, a), None);
    assert_eq!(rotation(&s, a), 0.0);
    let now = bounds(&s, a).center();
    assert!(close(now.x, centre.x, 1e-9) && close(now.y, centre.y, 1e-9));
}

#[test]
fn copies_remap_the_overflow() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 20.0, 10.0);
    let b = rect(&mut s, "b", 230.0, 200.0, 20.0, 10.0);
    // Room for one: b waits below the frame.
    let g = auto(
        &mut s,
        &[a, b],
        AutoArrange {
            allow_turning: false,
            ..AutoArrange::new(Rect::new(20.0, 20.0, 50.0, 40.0))
        },
    );
    assert_eq!(settings(&s, g).overflow, vec![ObjectId(b)]);
    let c = new_id(&run(
        &mut s,
        "object.copies",
        json!({ "id": g, "count": 1 }),
    ));
    let leaves = s.doc().document.tree().leaves_of(ObjectId(c));
    assert_eq!(settings(&s, c).overflow, vec![leaves[1]]);
    assert_eq!(settings(&s, g).overflow, vec![ObjectId(b)]);
}

#[test]
fn copies_of_a_group_check_the_cutting_area_by_the_frame() {
    let d = dirs();
    let mut s = session(&d);
    let area = area(&mut s);
    let a = rect(&mut s, "a", 200.0, 200.0, 20.0, 10.0);
    let b = rect(&mut s, "b", 230.0, 200.0, 20.0, 10.0);
    // The overflow row hangs below the cutting area; the frame is inside.
    let frame = Rect::new(area.x0 + 5.0, area.y1 - 25.0, area.x0 + 35.0, area.y1 - 5.0);
    let g = auto(
        &mut s,
        &[a, b],
        AutoArrange {
            allow_turning: false,
            ..AutoArrange::new(frame)
        },
    );
    assert_eq!(settings(&s, g).overflow, vec![ObjectId(b)]);
    assert!(!inside(bounds(&s, b), area));
    let out = run(
        &mut s,
        "object.copies",
        json!({ "id": g, "count": 1, "gap_mm": 5.0 }),
    );
    assert_eq!(out["outside_area"], json!([]), "{out}");
}

// ---------------------------------------------------------------- overflow

/// The job input objects of `s` by id.
fn job_object(s: &Session, id: u64) -> flatcraft_engine::job::JobObject {
    flatcraft_engine::job::JobInput::of(s)
        .unwrap()
        .objects
        .into_iter()
        .find(|o| o.id == ObjectId(id))
        .unwrap()
}

/// Whether some point of a path of `plan` lies in `b`, grown by `by`.
fn reaches(points: &[kurbo::Point], b: Rect, by: f64) -> bool {
    let b = b.inflate(by, by);
    points
        .iter()
        .any(|p| p.x >= b.x0 && p.x <= b.x1 && p.y >= b.y0 && p.y <= b.y1)
}

/// Three 40 x 15 rectangles in a frame at the bottom of the cutting area
/// that holds two of them: the third waits under the frame, off the
/// cutting area. Returns the group, the members and the area.
fn overflowing(s: &mut Session) -> (u64, [u64; 3], Rect) {
    let area = area(s);
    let ids = [
        rect(s, "a", 100.0, 100.0, 40.0, 15.0),
        rect(s, "b", 150.0, 100.0, 40.0, 15.0),
        rect(s, "c", 200.0, 100.0, 40.0, 15.0),
    ];
    let frame = Rect::new(
        area.x0 + 20.0,
        area.y1 - 30.0,
        area.x0 + 110.0,
        area.y1 - 1.0,
    );
    let g = auto(s, &ids, AutoArrange::new(frame));
    (g, ids, area)
}

#[test]
fn overflow_is_left_out_of_cut_export_and_checks() {
    let d = dirs();
    let mut s = session(&d);
    let (g, ids, area) = overflowing(&mut s);
    let over = settings(&s, g).overflow;
    assert_eq!(over.len(), 1, "{over:?}");
    let x = over[0].0;
    let xb = bounds(&s, x);
    assert!(
        xb.y0 >= area.y1,
        "the overflow waits off the cutting area: {xb:?}"
    );
    let fitted: Vec<u64> = ids.iter().copied().filter(|id| *id != x).collect();

    // The job input: not cut, and it says which group it waits for.
    let o = job_object(&s, x);
    assert!(!o.cut_enabled);
    assert_eq!(o.overflow_of, Some(ObjectId(g)));
    for id in &fitted {
        let o = job_object(&s, *id);
        assert!(o.cut_enabled && o.overflow_of.is_none());
    }

    // The job: ready, nothing cut near it, no outside-area refusal.
    let p = run(&mut s, "job.preview", json!({}));
    assert_eq!(p["ready"], true, "{p}");
    let codes = |v: &Value| -> Vec<String> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|i| i["code"].as_str().unwrap().to_string())
            .collect()
    };
    assert!(
        !codes(&p["issues"]).contains(&"outside_area".to_string()),
        "{p}"
    );
    let plan = flatcraft_engine::job::build(&s).unwrap().plan;
    assert!(
        fitted
            .iter()
            .all(|id| plan
                .toolpaths
                .iter()
                .any(|t| reaches(&t.points, bounds(&s, *id), 0.5))),
        "the fitted members are cut"
    );
    assert!(
        plan.toolpaths.iter().all(|t| !reaches(&t.points, xb, 0.0)),
        "no toolpath touches the overflow"
    );

    // The checks: one overflow issue, nothing about it being off the mat
    // or close to a neighbour.
    let n = rect(&mut s, "n", 0.0, 0.0, 10.0, 10.0);
    run(
        &mut s,
        "object.move",
        json!({ "ids": [n], "x_mm": xb.x1 + 0.5, "y_mm": xb.y0 }),
    );
    assert_eq!(
        settings(&s, g).overflow,
        over,
        "the neighbour changes nothing"
    );
    let r = run(&mut s, "document.check", json!({}));
    let issues = r["issues"].as_array().unwrap();
    let mine: Vec<&Value> = issues
        .iter()
        .filter(|i| i["code"] == "auto_arrange_overflow")
        .collect();
    assert_eq!(mine.len(), 1, "{r}");
    assert_eq!(mine[0]["object_ids"], json!([x]));
    assert_eq!(mine[0]["severity"], "warning");
    assert_eq!(
        mine[0]["message"],
        "1 object doesn't fit. Make the frame bigger."
    );
    // The group packs tight already: the hint does not suggest it.
    assert_eq!(
        mine[0]["hint"],
        "Make the frame bigger, lower the spacing, or take objects out of the group."
    );
    assert_eq!(mine[0]["fixes"], json!([]));
    for i in issues {
        if i["code"] == "outside_area" || i["code"] == "objects_close" {
            assert!(
                !i["object_ids"].as_array().unwrap().contains(&json!(x)),
                "{i}"
            );
        }
    }
    assert!(
        issues
            .iter()
            .any(|i| i["code"] == "outside_area" && i["object_ids"] == json!([n])),
        "the neighbour is reported, so the check did look: {r}"
    );
    // The check of a selection says the same.
    let r = run(&mut s, "document.check", json!({ "ids": [x] }));
    assert!(
        r["issues"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["code"] == "auto_arrange_overflow"
                || !i["object_ids"].as_array().unwrap().contains(&json!(x))),
        "{r}"
    );
    run(&mut s, "object.delete", json!({ "ids": [n] }));

    // The export, also with the objects that are not cut.
    for include in [false, true] {
        let path = d.out.path().join(format!("overflow-{include}.svg"));
        run(
            &mut s,
            "document.export",
            json!({ "path": path, "format": "svg", "include_skipped": include }),
        );
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains(&format!("id=\"object-{x}\"")), "{text}");
        for id in &fitted {
            assert!(text.contains(&format!("id=\"object-{id}\"")), "{text}");
        }
    }

    // Weed boxes per object: none reaches the overflow.
    run(
        &mut s,
        "job.set_weeding",
        json!({ "box": true, "per_object": true, "margin_mm": 3.0 }),
    );
    let plan = flatcraft_engine::job::build(&s).unwrap().plan;
    let boxes: Vec<_> = plan
        .toolpaths
        .iter()
        .filter(|t| {
            t.kind == flatcraft_path::ToolpathKind::Weed
                && t.source.object == flatcraft_path::weed::WEED_BOX_OBJECT
        })
        .collect();
    assert!(!boxes.is_empty(), "a box around the fitted members");
    assert!(boxes.iter().all(|t| !reaches(&t.points, xb, 0.0)));
}

/// The hint about objects that do not fit suggests Pack tight only to a
/// group in Grid.
#[test]
fn the_overflow_hint_suggests_pack_tight_only_for_a_grid() {
    let d = dirs();
    let mut s = session(&d);
    let (g, _, _) = overflowing(&mut s);
    let hint = |s: &mut Session| {
        let r = run(s, "document.check", json!({}));
        r["issues"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["code"] == "auto_arrange_overflow")
            .map(|i| i["hint"].as_str().unwrap().to_string())
            .expect("an overflow issue")
    };
    assert_eq!(hint(&mut s), flatcraft_engine::report::OVERFLOW_HINT_PACKED);
    run(
        &mut s,
        "group.set_auto_arrange",
        json!({ "group_id": g, "layout": "grid" }),
    );
    assert!(!settings(&s, g).overflow.is_empty());
    assert_eq!(hint(&mut s), flatcraft_engine::report::OVERFLOW_HINT);
    assert!(flatcraft_engine::report::OVERFLOW_HINT.contains("Pack tight"));
    assert!(!flatcraft_engine::report::OVERFLOW_HINT_PACKED.contains("Pack tight"));
}

#[test]
fn an_object_that_fits_again_is_cut_again() {
    let d = dirs();
    let mut s = session(&d);
    let (g, _, area) = overflowing(&mut s);
    let x = settings(&s, g).overflow[0].0;
    assert!(!job_object(&s, x).cut_enabled);
    run(
        &mut s,
        "group.set_auto_arrange",
        json!({ "group_id": g, "frame": { "x": area.x0 + 20.0, "y": area.y1 - 60.0, "w": 90.0, "h": 59.0 } }),
    );
    assert_eq!(settings(&s, g).overflow, Vec::<ObjectId>::new());
    let o = job_object(&s, x);
    assert!(o.cut_enabled && o.overflow_of.is_none());
    assert!(s.doc().document.overflow_leaves().is_empty());
    let r = run(&mut s, "document.check", json!({}));
    assert!(
        r["issues"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["code"] != "auto_arrange_overflow"),
        "{r}"
    );
}

#[test]
fn an_overflowing_outline_is_left_out_with_its_source() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 200.0, 200.0, 20.0, 10.0);
    let b = rect(&mut s, "b", 230.0, 200.0, 20.0, 10.0);
    let g = auto(
        &mut s,
        &[a, b],
        AutoArrange {
            allow_turning: false,
            ..AutoArrange::new(Rect::new(50.0, 50.0, 150.0, 150.0))
        },
    );
    let o = offset(&mut s, a, 3.0);
    assert_eq!(parent(&s, o), Some(g));
    // Room for b (20 x 10), not for a with its outline (26 x 16).
    run(
        &mut s,
        "group.set_auto_arrange",
        json!({ "group_id": g, "frame": { "x": 50.0, "y": 50.0, "w": 22.0, "h": 12.0 } }),
    );
    let mut over = settings(&s, g).overflow;
    over.sort();
    let mut both = vec![ObjectId(a), ObjectId(o)];
    both.sort();
    assert_eq!(over, both);
    let leaves = s.doc().document.overflow_leaves();
    assert_eq!(
        leaves,
        std::collections::BTreeMap::from([(ObjectId(a), ObjectId(g)), (ObjectId(o), ObjectId(g))])
    );
    for id in [a, o] {
        let j = job_object(&s, id);
        assert!(!j.cut_enabled, "{id}");
        assert_eq!(j.overflow_of, Some(ObjectId(g)));
    }
    assert!(job_object(&s, b).cut_enabled);
    assert!(!flatcraft_engine::offset::object_is_cut(
        &s.doc().document,
        s.doc().document.get(ObjectId(o)).unwrap()
    ));
}

/// Every point of the cut pieces of `id` in the job input's cut geometry.
fn cut_points(s: &Session, id: u64) -> Vec<kurbo::Point> {
    use kurbo::PathEl;
    let input = flatcraft_engine::job::JobInput::of(s).unwrap();
    let cut = input.cut_geometry();
    cut.pieces(ObjectId(id))
        .iter()
        .flat_map(|p| p.path.elements().to_vec())
        .filter_map(|e| match e {
            PathEl::MoveTo(p) | PathEl::LineTo(p) => Some(p),
            PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p) => Some(p),
            PathEl::ClosePath => None,
        })
        .collect()
}

#[test]
fn an_outline_leaves_out_its_overflowing_sources() {
    let d = dirs();
    let mut s = session(&d);
    let (g, ids, area) = overflowing(&mut s);
    let x = rect(&mut s, "x", area.x0 + 150.0, area.y0 + 20.0, 20.0, 10.0);
    let a = settings(&s, g).overflow[0].0;
    // Give the group room for all three first, then outline a and x.
    run(
        &mut s,
        "group.set_auto_arrange",
        json!({ "group_id": g, "frame": { "x": area.x0 + 20.0, "y": area.y1 - 60.0, "w": 90.0, "h": 59.0 } }),
    );
    assert!(settings(&s, g).overflow.is_empty());
    let o = run(
        &mut s,
        "object.offset",
        json!({ "ids": [a, x], "distance_mm": 2.0, "one_outline": true }),
    )["created"][0]
        .as_u64()
        .unwrap();
    let both = bounds(&s, o);
    assert!(both.width() > 60.0, "the outline wraps a and x: {both:?}");
    // Back to the small frame: a waits under it again.
    run(
        &mut s,
        "group.set_auto_arrange",
        json!({ "group_id": g, "frame": { "x": area.x0 + 20.0, "y": area.y1 - 30.0, "w": 90.0, "h": 29.0 } }),
    );
    assert!(settings(&s, g).overflow.contains(&ObjectId(a)), "{ids:?}");
    let ab = bounds(&s, a);
    let xb = bounds(&s, x);
    let ob = bounds(&s, o);
    assert!(
        close(ob.x0, xb.x0 - 2.0, 0.05)
            && close(ob.y0, xb.y0 - 2.0, 0.05)
            && close(ob.x1, xb.x1 + 2.0, 0.05)
            && close(ob.y1, xb.y1 + 2.0, 0.05),
        "the outline follows only x: {ob:?} around {xb:?}"
    );
    let j = job_object(&s, o);
    assert!(j.cut_enabled && j.overflow_of.is_none());
    assert!(
        cut_points(&s, o)
            .iter()
            .all(|p| !ab.inflate(2.5, 2.5).contains(*p))
    );
    let plan = flatcraft_engine::job::build(&s).unwrap().plan;
    assert!(plan.toolpaths.iter().all(|t| !reaches(&t.points, ab, 0.0)));
    // It fits again: the outline wraps both again.
    run(
        &mut s,
        "group.set_auto_arrange",
        json!({ "group_id": g, "frame": { "x": area.x0 + 20.0, "y": area.y1 - 60.0, "w": 90.0, "h": 59.0 } }),
    );
    let ob = bounds(&s, o);
    assert!(ob.union(bounds(&s, a)) == ob, "{ob:?}");
}

#[test]
fn an_outline_of_only_overflow_is_not_cut() {
    let d = dirs();
    let mut s = session(&d);
    let (g, _, area) = overflowing(&mut s);
    let a = settings(&s, g).overflow[0].0;
    let o = offset(&mut s, a, 2.0);
    // The outline leaves the group; its original still waits in it.
    run(
        &mut s,
        "object.move_to_group",
        json!({ "ids": [o], "group_id": null }),
    );
    assert_eq!(parent(&s, o), None);
    assert!(settings(&s, g).overflow.contains(&ObjectId(a)));
    assert!(
        !s.doc()
            .document
            .overflow_leaves()
            .contains_key(&ObjectId(o))
    );
    let j = job_object(&s, o);
    assert!(!j.cut_enabled, "an outline of only overflow is not cut");
    assert_eq!(j.overflow_of, Some(ObjectId(g)));
    assert!(
        bounds(&s, o).y0 >= area.y1 - 2.0 - 1e-6,
        "it still follows a: {:?} {:?} {area:?}",
        bounds(&s, o),
        bounds(&s, a)
    );
    let p = run(&mut s, "job.preview", json!({}));
    assert_eq!(p["ready"], true, "{p}");
    assert!(
        p["warnings"].as_array().unwrap().iter().any(|w| w
            .as_str()
            .unwrap()
            .contains("outlines only objects that don't fit their group's frame")),
        "{p}"
    );
    let r = run(&mut s, "document.check", json!({}));
    for i in r["issues"].as_array().unwrap() {
        if i["code"] == "outside_area" || i["code"] == "larger_than_area" {
            assert!(
                !i["object_ids"].as_array().unwrap().contains(&json!(o)),
                "{i}"
            );
        }
    }
    let path = d.out.path().join("outline.svg");
    // Only the outline is selected: nothing to export, and it says why.
    let e = s
        .execute(
            "document.export",
            json!({ "path": path, "format": "svg", "include_skipped": true }),
            Origin::User,
        )
        .expect_err("the outline is not exported");
    assert!(
        e.to_string()
            .contains(flatcraft_engine::auto_group::OVERFLOW_ONLY),
        "{e}"
    );
    run(
        &mut s,
        "document.export",
        json!({ "path": path, "format": "svg", "include_skipped": true, "scope": "all" }),
    );
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains(&format!("id=\"object-{o}\"")), "{text}");
}

#[test]
fn a_group_where_nothing_fits_cuts_nothing_and_says_why() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 100.0, 100.0, 40.0, 15.0);
    let b = rect(&mut s, "b", 150.0, 100.0, 40.0, 15.0);
    let g = auto(
        &mut s,
        &[a, b],
        AutoArrange {
            allow_turning: false,
            ..AutoArrange::new(Rect::new(20.0, 20.0, 50.0, 30.0))
        },
    );
    assert_eq!(settings(&s, g).overflow.len(), 2);
    let p = run(&mut s, "job.preview", json!({}));
    assert_eq!(p["ready"], false, "{p}");
    assert_eq!(p["nothing_to_cut"], true, "{p}");
    let issue = p["issues"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["code"] == "auto_arrange_overflow")
        .cloned()
        .unwrap_or_else(|| panic!("{p}"));
    assert_eq!(issue["object_ids"], json!([a, b]));
    assert_eq!(
        issue["message"],
        "2 objects don't fit. Make the frame bigger."
    );
    let e = s
        .execute("job.send", json!({}), Origin::User)
        .expect_err("nothing to send");
    assert!(
        e.to_string().contains("does not fit its group's frame"),
        "{e}"
    );
    // Send selected only of the overflow names the same reason.
    let e = s
        .execute("job.send", json!({ "ids": [a] }), Origin::User)
        .expect_err("nothing selected is cut");
    assert!(
        e.to_string()
            .contains(flatcraft_engine::auto_group::OVERFLOW_ONLY),
        "{e}"
    );
    // So does Keep at.
    let e = s
        .execute(
            "object.keep_at",
            json!({ "ids": [a], "points": [{ "x_mm": 120.0, "y_mm": 107.0 }] }),
            Origin::User,
        )
        .expect_err("nothing of it is cut");
    assert!(
        e.to_string()
            .contains(flatcraft_engine::auto_group::OVERFLOW_ONLY),
        "{e}"
    );
    // With a hidden object too, the reason is true for both.
    let hidden = rect(&mut s, "hidden", 250.0, 200.0, 10.0, 10.0);
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [hidden], "visible": false }),
    );
    let e = s
        .execute("job.send", json!({ "ids": [a, hidden] }), Origin::User)
        .expect_err("nothing selected is cut");
    assert!(
        e.to_string()
            .contains(flatcraft_engine::job::NOTHING_SELECTED_IS_CUT_OR_FITS),
        "{e}"
    );
    let e = s
        .execute("job.send", json!({ "ids": [hidden] }), Origin::User)
        .expect_err("nothing selected is cut");
    assert!(
        e.to_string()
            .contains(flatcraft_engine::job::NOTHING_SELECTED_IS_CUT),
        "{e}"
    );
    let e = s
        .execute(
            "object.keep_at",
            json!({ "ids": [a, hidden], "points": [{ "x_mm": 120.0, "y_mm": 107.0 }] }),
            Origin::User,
        )
        .expect_err("nothing of them is cut");
    let e = e.to_string();
    assert!(
        e.contains("hidden, skipped or do not fit their group's frame"),
        "{e}"
    );
}

#[test]
fn an_outline_and_its_source_are_one_unit_by_the_outlines_box() {
    let d = dirs();
    let mut s = session(&d);
    let ids = [
        rect(&mut s, "a", 200.0, 200.0, 20.0, 10.0),
        rect(&mut s, "b", 230.0, 200.0, 20.0, 10.0),
    ];
    let g = auto(&mut s, &ids, grid(Rect::new(20.0, 20.0, 220.0, 120.0)));
    let o = offset(&mut s, ids[0], 3.0);
    assert_eq!(parent(&s, o), Some(g));
    let units = pass::units(&s.doc().document, ObjectId(g));
    assert_eq!(units.len(), 2, "{units:?}");
    let unit = units.iter().find(|u| u.objects.contains(&ObjectId(o)));
    let unit = unit.expect("the outline is in a unit");
    assert!(unit.objects.contains(&ObjectId(ids[0])));
    assert_eq!(unit.children.len(), 2);
    let (ob, bb) = (bounds(&s, o), bounds(&s, ids[1]));
    assert!(close(ob.x0, 20.0, 1e-6), "{ob:?}");
    assert!(
        close(bb.x0, ob.x1 + settings(&s, g).spacing_mm, 1e-6),
        "{bb:?} after {ob:?}"
    );
}

#[test]
fn the_outline_follows_in_the_same_undo_step() {
    let d = dirs();
    let mut s = session(&d);
    let ids = [
        rect(&mut s, "a", 200.0, 200.0, 20.0, 10.0),
        rect(&mut s, "b", 230.0, 200.0, 20.0, 10.0),
    ];
    let g = auto(&mut s, &ids, grid(Rect::new(20.0, 20.0, 220.0, 120.0)));
    let o = offset(&mut s, ids[0], 3.0);
    let steps = undo_len(&s);
    run(
        &mut s,
        "group.set_auto_arrange",
        json!({ "group_id": g, "frame": { "x": 60.0, "y": 40.0, "w": 200.0, "h": 100.0 } }),
    );
    assert_eq!(undo_len(&s), steps + 1);
    let (ob, ab) = (bounds(&s, o), bounds(&s, ids[0]));
    assert!(
        close(ab.x0, 63.0, 1e-4) && close(ab.y0, 43.0, 1e-4),
        "{ab:?}"
    );
    for (got, want) in [
        (ob.x0, ab.x0 - 3.0),
        (ob.y0, ab.y0 - 3.0),
        (ob.x1, ab.x1 + 3.0),
        (ob.y1, ab.y1 + 3.0),
    ] {
        assert!(close(got, want, 0.01), "{ob:?} around {ab:?}");
    }
}

#[test]
fn an_outline_around_the_whole_group_is_no_obstacle() {
    let d = dirs();
    let mut s = session(&d);
    let ids = [
        rect(&mut s, "a", 200.0, 200.0, 20.0, 10.0),
        rect(&mut s, "b", 230.0, 200.0, 20.0, 10.0),
    ];
    let g = auto(&mut s, &ids, grid(Rect::new(20.0, 20.0, 220.0, 120.0)));
    let before: Vec<Rect> = ids.iter().map(|id| bounds(&s, *id)).collect();
    let out = run(
        &mut s,
        "object.offset",
        json!({ "ids": [g], "distance_mm": 3.0 }),
    );
    let o = out["created"][0].as_u64().unwrap();
    assert_eq!(parent(&s, o), None, "the outline is beside the group");
    let knife = knife_of(&s);
    assert!(
        pass::obstacles(&s.doc().document, ObjectId(g), knife).is_empty(),
        "an outline of the group's own members is no obstacle"
    );
    let units = pass::units(&s.doc().document, ObjectId(g));
    assert_eq!(units.len(), 2);
    assert!(units.iter().all(|u| !u.objects.contains(&ObjectId(o))));
    for (id, b) in ids.iter().zip(before) {
        assert_eq!(bounds(&s, *id), b, "{id} keeps its place");
    }
    assert!(settings(&s, g).overflow.is_empty());
}

#[test]
fn an_outline_with_a_source_outside_the_group_is_no_unit() {
    let d = dirs();
    let mut s = session(&d);
    let ids = [
        rect(&mut s, "a", 200.0, 200.0, 20.0, 10.0),
        rect(&mut s, "b", 230.0, 200.0, 20.0, 10.0),
    ];
    let x = rect(&mut s, "x", 300.0, 200.0, 20.0, 10.0);
    let g = auto(&mut s, &ids, grid(Rect::new(20.0, 20.0, 220.0, 120.0)));
    let out = run(
        &mut s,
        "object.offset",
        json!({ "ids": [ids[0], x], "distance_mm": 3.0, "one_outline": true }),
    );
    let created = out["created"].as_array().unwrap();
    assert_eq!(created.len(), 1);
    let o = created[0].as_u64().unwrap();
    let units = pass::units(&s.doc().document, ObjectId(g));
    assert_eq!(units.len(), 2, "the group still has its two members");
    assert_eq!(parent(&s, o), Some(g), "the outline sits in the group");
    assert!(
        units.iter().all(|u| !u.objects.contains(&ObjectId(o))),
        "an outline with a source outside is no unit"
    );
}

#[test]
fn a_single_member_group_arranges_its_member_and_goes_with_it() {
    let d = dirs();
    let mut s = session(&d);
    let (g, m) = lone(&mut s);
    let b = bounds(&s, m);
    assert!(
        close(b.x0, 20.0, ROW_EPS) && close(b.y0, 20.0, ROW_EPS),
        "{b:?}"
    );
    run(
        &mut s,
        "group.set_auto_arrange",
        json!({ "group_id": g, "frame": { "x": 100.0, "y": 80.0, "w": 60.0, "h": 40.0 } }),
    );
    let b = bounds(&s, m);
    assert!(
        close(b.x0, 100.0, ROW_EPS) && close(b.y0, 80.0, ROW_EPS),
        "{b:?}"
    );
    run(&mut s, "object.delete", json!({ "ids": [m] }));
    assert!(
        s.doc().document.group_node(ObjectId(g)).is_none(),
        "the last member took the group with it"
    );
}

#[test]
fn an_outline_around_every_member_inside_the_group_follows_and_is_no_unit() {
    let d = dirs();
    let mut s = session(&d);
    let ids = three(&mut s);
    let o = run(
        &mut s,
        "object.offset",
        json!({ "ids": ids, "distance_mm": 3.0, "one_outline": true }),
    )["created"][0]
        .as_u64()
        .unwrap();
    let mut all = ids.to_vec();
    all.push(o);
    let g = auto(&mut s, &all, grid(Rect::new(20.0, 20.0, 220.0, 120.0)));
    assert_eq!(parent(&s, o), Some(g), "the outline is inside the group");
    let units = pass::units(&s.doc().document, ObjectId(g));
    assert_eq!(units.len(), 3, "{units:?}");
    assert!(units.iter().all(|u| !u.objects.contains(&ObjectId(o))));
    let places: Vec<Rect> = ids.iter().map(|id| bounds(&s, *id)).collect();
    run(
        &mut s,
        "group.set_auto_arrange",
        json!({ "group_id": g, "frame": { "x": 60.0, "y": 40.0, "w": 200.0, "h": 100.0 } }),
    );
    let after: Vec<Rect> = ids.iter().map(|id| bounds(&s, *id)).collect();
    for (b, a) in places.iter().zip(&after) {
        assert!(a.x0 > b.x0 + 30.0, "{a:?} from {b:?}");
    }
    let (ob, first) = (bounds(&s, o), after[0]);
    let all_boxes = after.iter().fold(first, |u, b| u.union(*b));
    for (got, want) in [
        (ob.x0, all_boxes.x0 - 3.0),
        (ob.y0, all_boxes.y0 - 3.0),
        (ob.x1, all_boxes.x1 + 3.0),
        (ob.y1, all_boxes.y1 + 3.0),
    ] {
        assert!(close(got, want, 0.02), "{ob:?} around {all_boxes:?}");
    }
    // The same values again change nothing.
    let before = transforms(&s);
    set(&mut s, g, |_| {});
    assert_eq!(transforms(&s), before);
}

// ---------------------------------------------------------------- place beside

/// Writes an SVG page of 200 x 200 mm with a `w` x `h` rectangle at
/// (x, y) into the test's folder, and returns its path.
fn svg_file(d: &Dirs, name: &str, x: f64, y: f64, w: f64, h: f64) -> std::path::PathBuf {
    let path = d.out.path().join(format!("{name}.svg"));
    std::fs::write(
        &path,
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="{x}" y="{y}" width="{w}" height="{h}"/></svg>"#
        ),
    )
    .unwrap();
    path
}

/// The Place beside view of the document with `moving` as what moves.
fn beside(s: &Session, moving: &[u64]) -> placement::Beside {
    let doc = &s.doc().document;
    let knife = knife_of(s);
    let objects: Vec<placement::BesideObject> = doc
        .objects
        .iter()
        .map(|o| (o.id, o.visible, arrange_bounds(o, knife)))
        .collect();
    let moving: Vec<ObjectId> = moving.iter().map(|i| ObjectId(*i)).collect();
    placement::beside_boxes(&doc.tree(), &objects, &moving)
}

#[test]
fn place_beside_moves_the_block_to_the_nearest_free_spot_with_spacing() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 40.0, 40.0, 60.0, 60.0);
    let b = rect(&mut s, "b", 110.0, 40.0, 30.0, 30.0);
    // Two new ones on top of a.
    let c = rect(&mut s, "c", 50.0, 50.0, 20.0, 10.0);
    let e = rect(&mut s, "e", 60.0, 65.0, 20.0, 10.0);
    let area = area(&mut s);
    let (cb, eb) = (bounds(&s, c), bounds(&s, e));
    let block = cb.union(eb);
    let taken = [bounds(&s, a), bounds(&s, b)];
    let want =
        placement::nearest_free_spot(area, &taken, block.size().to_vec2(), 5.0, block.origin())
            .unwrap();
    let steps = undo_len(&s);
    let out = run(&mut s, "object.place_beside", json!({ "ids": [c, e] }));
    assert_eq!(undo_len(&s), steps + 1);
    let moved = kurbo::Vec2::new(
        out["moved_by_mm"][0].as_f64().unwrap(),
        out["moved_by_mm"][1].as_f64().unwrap(),
    );
    assert!(close(moved.x, want.x - block.x0, 1e-9) && close(moved.y, want.y - block.y0, 1e-9));
    assert_eq!(out["ids"], json!([c, e]));
    // As one block: both moved alike, clear of a and b by the spacing.
    for (id, was) in [(c, cb), (e, eb)] {
        let now = bounds(&s, id);
        assert!(close(now.x0, was.x0 + moved.x, 1e-6) && close(now.y0, was.y0 + moved.y, 1e-6));
        assert!(inside(now, area));
        for t in taken {
            assert!(separation(now, t) >= 5.0 - 1e-6, "{now:?} {t:?}");
        }
    }
    // A spacing of its own, and a block that is clear stays.
    let before = transforms(&s);
    let out = run(
        &mut s,
        "object.place_beside",
        json!({ "ids": [c, e], "spacing_mm": 2.0 }),
    );
    assert_eq!(out["moved_by_mm"], json!([0.0, 0.0]));
    assert_eq!(transforms(&s), before);
    assert_eq!(
        undo_len(&s),
        steps + 1,
        "a block that stays is no undo step"
    );
}

#[test]
fn place_beside_without_room_is_refused_with_the_reason() {
    let d = dirs();
    let mut s = session(&d);
    let area = area(&mut s);
    // A sheet over all of the cutting area but a strip too thin.
    rect(
        &mut s,
        "big",
        area.x0,
        area.y0,
        area.width(),
        area.height() - 10.0,
    );
    let c = rect(&mut s, "c", 50.0, 50.0, 30.0, 30.0);
    let before = transforms(&s);
    let steps = undo_len(&s);
    refused(
        try_run(&mut s, "object.place_beside", json!({ "ids": [c] })),
        NO_ROOM,
    );
    assert_eq!(transforms(&s), before);
    assert_eq!(undo_len(&s), steps);
    // Nothing with a box: hidden objects have no place to move.
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [c], "visible": false }),
    );
    refused(
        try_run(&mut s, "object.place_beside", json!({ "ids": [c] })),
        NOTHING_TO_PLACE,
    );
    assert_eq!(undo_len(&s), steps + 1, "only the hide");
    // An object inside an Auto-arrange group stays the group's.
    let (_, ids) = small_group(&mut s, true);
    refused(
        try_run(&mut s, "object.place_beside", json!({ "ids": [ids[0]] })),
        MEMBER_PLACED,
    );
}

#[test]
fn import_place_beside_lands_clear_of_the_design() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 20.0, 20.0, 60.0, 60.0);
    let path = svg_file(&d, "new", 30.0, 30.0, 20.0, 20.0);
    // As in the file (the default): on top of a.
    let out = run(&mut s, "object.import", json!({ "path": path }));
    let first = out["id"].as_u64().unwrap();
    assert!(overlap(bounds(&s, first), bounds(&s, a)));
    assert!(out.get("placed_beside").is_none());
    // Beside: clear of everything, in one undo step, and the reply says
    // where it is now.
    let steps = undo_len(&s);
    let out = run(
        &mut s,
        "object.import",
        json!({ "path": path, "place": "beside" }),
    );
    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(out["placed_beside"], json!(true));
    let id = out["id"].as_u64().unwrap();
    let now = bounds(&s, id);
    let area = area(&mut s);
    assert!(inside(now, area));
    for other in [a, first] {
        assert!(separation(now, bounds(&s, other)) >= 5.0 - 1e-6);
    }
    assert!(!beside(&s, &[id]).needed(area));
    let placed = rect_of(&out["bounds_mm"]);
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    let shown = flatcraft_engine::commands::placed_bounds(o, knife_of(&s)).unwrap();
    assert!(close(placed.x0, shown.x0, 1e-9) && close(placed.y0, shown.y0, 1e-9));
    // Several files move as one block and keep their places to each other.
    let p2 = svg_file(&d, "two", 60.0, 30.0, 10.0, 10.0);
    let out = run(
        &mut s,
        "object.import",
        json!({ "paths": [path, p2], "place": "beside" }),
    );
    assert_eq!(out["placed_beside"], json!(true));
    let ids: Vec<u64> = out["imported"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    let (b0, b1) = (bounds(&s, ids[0]), bounds(&s, ids[1]));
    assert!(
        close(b1.x0 - b0.x0, 30.0, ROW_EPS) && close(b1.y0 - b0.y0, 0.0, ROW_EPS),
        "{b0:?} {b1:?}"
    );
    assert!(!beside(&s, &ids).needed(area));
}

#[test]
fn import_place_beside_without_room_stays_and_warns() {
    let d = dirs();
    let mut s = session(&d);
    let area = area(&mut s);
    rect(&mut s, "big", area.x0, area.y0, area.width(), area.height());
    let path = svg_file(&d, "new", 30.0, 30.0, 20.0, 20.0);
    let plain = run(&mut s, "object.import", json!({ "path": path }));
    let out = run(
        &mut s,
        "object.import",
        json!({ "path": path, "place": "beside" }),
    );
    assert_eq!(out["placed_beside"], json!(false));
    assert_eq!(out["bounds_mm"], plain["bounds_mm"]);
    assert!(
        out["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w == NO_ROOM),
        "{out}"
    );
}

#[test]
fn place_beside_counts_an_import_on_a_frame_as_overlap() {
    let d = dirs();
    let mut s = session(&d);
    let (g, ids) = small_group(&mut s, true);
    let frame = settings(&s, g).frame;
    // Dropped on the frame: the members make room for it.
    let path = svg_file(&d, "new", 25.0, 25.0, 10.0, 10.0);
    let new = run(&mut s, "object.import", json!({ "path": path }))["id"]
        .as_u64()
        .unwrap();
    let nb = bounds(&s, new);
    assert!(overlap(nb, frame), "{nb:?} {frame:?}");
    let members: Vec<Rect> = ids.iter().map(|id| bounds(&s, *id)).collect();
    let area = area(&mut s);
    assert!(
        !placement::needs_place_beside(&[nb], &members, area),
        "no member overlaps it"
    );
    let view = beside(&s, &[new]);
    assert!(view.taken.contains(&frame));
    assert!(view.needed(area), "the frame does");
    run(&mut s, "object.place_beside", json!({ "ids": [new] }));
    let nb = bounds(&s, new);
    assert!(separation(nb, frame) >= 5.0 - 1e-6, "{nb:?} {frame:?}");
    // With the object gone, the members are arranged inside the frame.
    assert_eq!(settings(&s, g).frame, frame);
    for id in ids {
        assert!(inside(bounds(&s, id), frame));
    }
    // A group that ignores other objects keeps no frame clear.
    run(
        &mut s,
        "group.set_auto_arrange",
        json!({ "group_id": g, "around_others": false }),
    );
    assert!(!beside(&s, &[new]).taken.contains(&frame));
}

#[test]
fn place_beside_moves_a_whole_group_with_its_frame() {
    let d = dirs();
    let mut s = session(&d);
    // A group that ignores other objects, with one in a free corner of
    // its frame: the members stay, the frame is in the way.
    let (g, ids) = small_group(&mut s, false);
    let x = rect(&mut s, "x", 62.0, 47.0, 10.0, 10.0);
    let (frame, members) = snapshot(&s, g, &ids);
    assert!(overlap(frame, bounds(&s, x)));
    let steps = undo_len(&s);
    let out = run(&mut s, "object.place_beside", json!({ "ids": [g] }));
    assert_eq!(undo_len(&s), steps + 1);
    let d = moved_alike(&s, g, frame, &members);
    assert!(d.hypot() > 1.0, "{out}");
    assert!(close(out["moved_by_mm"][0].as_f64().unwrap(), d.x, 1e-9));
    assert!(close(out["moved_by_mm"][1].as_f64().unwrap(), d.y, 1e-9));
    let now = settings(&s, g).frame;
    assert!(separation(now, bounds(&s, x)) >= 5.0 - 1e-6, "{now:?}");
}

/// A test pattern put on a free spot keeps clear of the frame of an
/// Auto-arrange group (grown by its spacing), even where the frame is
/// empty, so the group does not arrange again and nothing drops out of
/// the next cut. The troubleshoot's test cut reads the same boxes.
#[test]
fn a_test_pattern_on_a_free_spot_keeps_clear_of_auto_arrange_frames() {
    let d = dirs();
    let mut s = session(&d);
    let area = area(&mut s);
    let a = rect(&mut s, "a", 100.0, 150.0, 20.0, 20.0);
    let b = rect(&mut s, "b", 130.0, 150.0, 20.0, 20.0);
    // A wide frame at the top-left of the cutting area: Pack tight leaves
    // most of it empty.
    let frame = Rect::new(area.x0, area.y0, area.x0 + 200.0, area.y0 + 100.0);
    let g = auto(&mut s, &[a, b], AutoArrange::new(frame));
    let spacing = settings(&s, g).spacing_mm;
    let before = [bounds(&s, a), bounds(&s, b)];
    let taken = flatcraft_engine::job::JobInput::of(&s)
        .unwrap()
        .taken_boxes();
    assert!(
        taken.contains(&frame.inflate(spacing, spacing)),
        "{taken:?}"
    );
    let r = run(
        &mut s,
        "tools.test_patterns",
        json!({ "preset": "peel_test", "place": "free_spot" }),
    );
    let p = bounds(&s, r["id"].as_u64().unwrap());
    let grown = frame.inflate(spacing, spacing);
    assert!(
        p.x0 >= grown.x1 || p.x1 <= grown.x0 || p.y0 >= grown.y1 || p.y1 <= grown.y0,
        "the pattern {p:?} lies in the frame {grown:?}"
    );
    assert_eq!([bounds(&s, a), bounds(&s, b)], before, "the group stays");
    assert!(settings(&s, g).overflow.is_empty());
}
