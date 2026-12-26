//! Break Apart: `object.break_apart` makes one object per shown shape,
//! with its holes and its edits baked in, in a new group named after the
//! original, and the cut stays what it was.

use crate::common;

use common::{
    DONKEY, LETTER_O, cut_lines, dirs, import_svg, move_in, placed_rings, placed_rings_of, run,
    session, weed_paths,
};
use flatcraft_core::document::{Object, ObjectId, Source};
use flatcraft_engine::commands::shapes::{
    BREAK_OUTLINE, NOT_TRACED, PATTERN, break_single, break_too_many, no_lines,
};
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_engine::shapes::subpaths;
use kurbo::{Line, ParamCurveNearest, Point, Rect, Shape};
use serde_json::{Value, json};

const MODES: [&str; 4] = [
    "all_lines",
    "object_outlines",
    "merged_outline",
    "visible_outline",
];

/// One non-zero path: a square, a second square that starts outside the
/// first and overlaps it, running the same way (an outer ring, not a
/// hole), and a square apart.
const OVERLAP: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="40mm" viewBox="0 0 60 40"><path d="M0 0H20V20H0Z M30 10V30H10V10Z M40 0H50V10H40Z" fill="#000"/></svg>"##;

fn object(s: &Session, id: u64) -> &Object {
    s.doc().document.get(ObjectId(id)).unwrap()
}

fn ids(v: &Value) -> Vec<u64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect()
}

fn break_apart(s: &mut Session, of: &[u64]) -> Value {
    run(s, "object.break_apart", json!({ "ids": of }))
}

fn refused(s: &mut Session, of: &[u64]) -> String {
    match s.execute("object.break_apart", json!({ "ids": of }), Origin::User) {
        Err(CommandError::Refused(t)) => t,
        other => panic!("object.break_apart {of:?}: expected a refusal, got {other:?}"),
    }
}

/// The parts of the one object a reply broke.
fn parts_of(reply: &Value) -> Vec<u64> {
    let broken = reply["broken"].as_array().unwrap();
    assert_eq!(broken.len(), 1, "{reply}");
    ids(&broken[0]["parts"])
}

/// The distance from `p` to the nearest line of `lines`.
fn distance(p: Point, lines: &[Vec<Point>]) -> f64 {
    lines
        .iter()
        .flat_map(|l| {
            let single = (l.len() == 1).then(|| p.distance(l[0]));
            l.windows(2)
                .map(move |w| Line::new(w[0], w[1]).nearest(p, 0.0).distance_sq.sqrt())
                .chain(single)
        })
        .fold(f64::INFINITY, f64::min)
}

/// Every point of `a` lies on a line of `b` within 1e-4 mm.
fn assert_on_lines(a: &[Vec<Point>], b: &[Vec<Point>], what: &str) {
    assert!(!a.is_empty(), "{what}: no lines");
    for p in a.iter().flatten() {
        let d = distance(*p, b);
        assert!(d < 1e-4, "{what}: {p:?} is {d} mm off");
    }
}

/// `a` and `b` go through the same points: every point of each lies on a
/// line of the other within 1e-4 mm. The order of the lines and where a
/// ring starts may differ.
fn assert_same_lines(a: &[Vec<Point>], b: &[Vec<Point>], what: &str) {
    assert_on_lines(a, b, &format!("{what}, before"));
    assert_on_lines(b, a, &format!("{what}, after"));
}

/// The length of all lines of `lines`, in mm.
fn total_length(lines: &[Vec<Point>]) -> f64 {
    lines
        .iter()
        .flat_map(|l| l.windows(2).map(|w| w[0].distance(w[1])))
        .sum()
}

/// `a` and `b` are the same toolpaths: the same points
/// ([`assert_same_lines`]), as many lines and the same length, so a line
/// cut twice or an extra line along another one shows.
fn assert_same_cut(a: &[Vec<Point>], b: &[Vec<Point>], what: &str) {
    assert_same_lines(a, b, what);
    assert_eq!(a.len(), b.len(), "{what}: toolpath count");
    let (la, lb) = (total_length(a), total_length(b));
    assert!(
        (la - lb).abs() < 1e-3,
        "{what}: length {la} before, {lb} after"
    );
}

#[test]
fn a_line_cut_twice_is_not_the_same_cut() {
    let cut = vec![
        vec![Point::new(0.0, 0.0), Point::new(10.0, 0.0)],
        vec![Point::new(0.0, 5.0), Point::new(10.0, 5.0)],
    ];
    let mut twice = cut.clone();
    twice.push(cut[0].clone());
    // The same points: only the count and length tell them apart.
    assert_same_lines(&cut, &twice, "twice");
    let caught = std::panic::catch_unwind(|| assert_same_cut(&cut, &twice, "twice"));
    assert!(caught.is_err());
    assert_same_cut(&cut, &cut, "same");
}

/// Every non-empty ring of `a` has a ring in `b` with the same points
/// within 1e-4 mm, each used once, and none is left over.
fn assert_same_rings(a: &[Vec<Point>], b: &[Vec<Point>], what: &str) {
    let a: Vec<&Vec<Point>> = a.iter().filter(|r| !r.is_empty()).collect();
    let mut left: Vec<&Vec<Point>> = b.iter().filter(|r| !r.is_empty()).collect();
    assert_eq!(a.len(), left.len(), "{what}: ring count");
    for ring in a {
        let k = left
            .iter()
            .position(|r| {
                r.len() == ring.len() && r.iter().zip(ring).all(|(p, q)| p.distance(*q) < 1e-4)
            })
            .unwrap_or_else(|| panic!("{what}: no ring like {ring:?} after"));
        left.remove(k);
    }
}

/// The placed rings of every object in `of`, together.
fn rings_of(s: &Session, of: &[u64]) -> Vec<Vec<Point>> {
    of.iter().flat_map(|id| placed_rings(s, *id)).collect()
}

fn weeding(s: &mut Session, on: bool) {
    run(
        s,
        "job.set_weeding",
        json!({ "box": on, "margin_mm": 4, "per_object": true, "lines": if on { "both" } else { "off" }, "spacing_mm": 10 }),
    );
}

/// The donkey with its belly up 2 mm, turned, mirrored and inside the
/// cutting area.
fn placed_donkey(s: &mut Session) -> u64 {
    let id = import_svg(s, "donkey", DONKEY);
    run(
        s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 2 }], "dy_mm": -2 }),
    );
    run(s, "object.rotate", json!({ "ids": [id], "degrees": 30 }));
    run(
        s,
        "object.mirror",
        json!({ "ids": [id], "axis": "horizontal", "mirrored": true }),
    );
    move_in(s, id);
    id
}

/// The parent group of `id` (an object or a group).
fn parent(s: &Session, id: u64) -> Option<u64> {
    s.doc().document.tree().parent(ObjectId(id)).map(|g| g.0)
}

fn group_name(s: &Session, id: u64) -> String {
    s.doc()
        .document
        .group_node(ObjectId(id))
        .unwrap()
        .name
        .clone()
}

/// The cut, with and without the weed, is the same before and after
/// breaking `id`, in every cut mode; the placed rings too. Returns the
/// group of the parts of the last break.
fn check_cut_kept(s: &mut Session, id: u64) -> u64 {
    let rings = placed_rings(s, id);
    let mut group = 0;
    for weed in [false, true] {
        weeding(s, weed);
        for mode in MODES {
            run(
                s,
                "object.set_cut_options",
                json!({ "ids": [id], "mode": mode }),
            );
            let cut = cut_lines(s);
            let weeds = weed.then(|| weed_paths(s));
            let reply = break_apart(s, &[id]);
            let parts = parts_of(&reply);
            group = reply["broken"][0]["group"].as_u64().unwrap();
            let what = format!("{mode}, weed {weed}");
            if mode == "merged_outline" {
                // A merged outline cuts a line inside one object only where
                // it leaves the union of the object's paths, but welds no
                // object that has no painted area: the line part, a centre
                // line inside the body, is cut on its own after the break.
                // Every other line is the same.
                let after = cut_lines(s);
                let mut with_line = cut.clone();
                with_line.extend(placed_rings(s, parts[2]));
                assert_on_lines(&cut, &after, &format!("{what}, before"));
                assert_on_lines(&after, &with_line, &format!("{what}, after"));
                assert_eq!(after.len(), with_line.len(), "{what}: toolpath count");
                let (la, lb) = (total_length(&with_line), total_length(&after));
                assert!((la - lb).abs() < 1e-3, "{what}: length {la}, {lb} after");
            } else {
                assert_same_cut(&cut, &cut_lines(s), &what);
            }
            if let Some(weeds) = weeds {
                assert_same_cut(&weeds, &weed_paths(s), &format!("{what}: weed"));
            }
            assert_same_rings(&rings, &rings_of(s, &parts), &what);
            if !(weed && mode == "visible_outline") {
                run(s, "edit.undo", json!({}));
            }
        }
    }
    group
}

#[test]
fn break_apart_keeps_placed_paths_and_job_paths_in_every_cut_mode() {
    let d = dirs();
    let mut s = session(&d);
    let id = placed_donkey(&mut s);
    let group = check_cut_kept(&mut s, id);
    assert_eq!(parent(&s, group), None);

    let d = dirs();
    let mut s = session(&d);
    let id = placed_donkey(&mut s);
    let square = common::import_svg(
        &mut s,
        "square",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10"><path d="M0 0H10V10H0Z" fill="#000"/></svg>"##,
    );
    run(
        &mut s,
        "object.move",
        json!({ "ids": [square], "dx_mm": 120 }),
    );
    let old = run(&mut s, "object.group", json!({ "ids": [id, square] }))["group_id"]
        .as_u64()
        .unwrap();
    let group = check_cut_kept(&mut s, id);
    assert_eq!(parent(&s, group), Some(old));
    assert_eq!(parent(&s, square), Some(old));
}

#[test]
fn overlapping_outers_of_one_path_stay_one_part() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "steps", OVERLAP);
    let index = flatcraft_engine::shapes::compute(&object(&s, id).geometry);
    assert_eq!(index.rings.len(), 3);
    assert!(index.rings.iter().all(|r| !r.hole), "{:?}", index.rings);
    assert_eq!(index.shapes.len(), 3);

    for mode in MODES {
        run(
            &mut s,
            "object.set_cut_options",
            json!({ "ids": [id], "mode": mode }),
        );
        let cut = cut_lines(&s);
        let parts = parts_of(&break_apart(&mut s, &[id]));
        assert_eq!(parts.len(), 2, "{mode}");
        let first = &object(&s, parts[0]).geometry;
        assert_eq!(first.len(), 1, "{mode}: one path");
        assert_eq!(subpaths(&first[0].path).len(), 2, "{mode}: both squares");
        assert_same_lines(&cut, &cut_lines(&s), mode);
        run(&mut s, "edit.undo", json!({}));
    }
}

#[test]
fn parts_are_named_in_reading_order_and_selected() {
    let d = dirs();
    let mut s = session(&d);
    let before = import_svg(&mut s, "before", LETTER_O);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let after = import_svg(&mut s, "after", LETTER_O);
    let reply = break_apart(&mut s, &[id]);
    let parts = parts_of(&reply);
    assert_eq!(parts.len(), 3);
    let group = reply["broken"][0]["group"].as_u64().unwrap();
    assert_eq!(reply["broken"][0]["from"], id);
    assert_eq!(reply["broken"][0]["dropped_hidden"], 0);
    assert_eq!(reply["skipped"], json!([]));
    assert_eq!(group_name(&s, group), "donkey");
    assert!(s.doc().document.get(ObjectId(id)).is_none());

    let tree = s.doc().document.tree();
    let top: Vec<u64> = tree.children(None).iter().map(|i| i.0).collect();
    assert_eq!(top, vec![before, group, after]);
    let inside: Vec<u64> = tree
        .children(Some(ObjectId(group)))
        .iter()
        .map(|i| i.0)
        .collect();
    assert_eq!(inside, parts, "the group holds the parts in base order");
    let order: Vec<u64> = s.doc().document.objects.iter().map(|o| o.id.0).collect();
    assert_eq!(order[0], before);
    assert_eq!(&order[1..4], &parts[..]);
    assert_eq!(order[4], after);

    // Body (top 0), island (top 10, left 10), line (top 10, left 60: its
    // stroke does not count).
    let names: Vec<String> = parts.iter().map(|p| object(&s, *p).name.clone()).collect();
    assert_eq!(names, ["donkey 1", "donkey 2", "donkey 3"]);
    for p in &parts {
        let o = object(&s, *p);
        match &o.source {
            Source::Svg { name, .. } => assert_eq!(*name, format!("{}.svg", o.name)),
            other => panic!("{other:?}"),
        }
        assert!(o.link.is_none() && o.link_group.is_none() && o.shapes.is_none());
        assert_eq!(o.parent, Some(ObjectId(group)));
    }
    let selection: Vec<u64> = s.doc().selection.iter().map(|i| i.0).collect();
    assert_eq!(selection, parts);

    // Turned a quarter back, the line is above the island: reading order
    // is on the mat.
    run(&mut s, "edit.undo", json!({}));
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [id], "degrees": -90 }),
    );
    let parts = parts_of(&break_apart(&mut s, &[id]));
    let names: Vec<String> = parts.iter().map(|p| object(&s, *p).name.clone()).collect();
    assert_eq!(names, ["donkey 1", "donkey 3", "donkey 2"]);
}

#[test]
fn hidden_shapes_are_dropped_and_counted() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    run(
        &mut s,
        "shape.hide",
        json!({ "id": id, "shapes": [{ "shape": 2 }] }),
    );
    let before = object(&s, id).clone();
    let reply = break_apart(&mut s, &[id]);
    assert_eq!(parts_of(&reply).len(), 2);
    assert_eq!(reply["broken"][0]["dropped_hidden"], 1);

    run(&mut s, "edit.undo", json!({}));
    let back = object(&s, id);
    assert_eq!(json!(back), json!(before));
    assert!(back.shapes.as_ref().is_some_and(|e| e.edits.len() == 1));
    assert_eq!(back.geometry, before.geometry);
}

/// The placed box of the geometry of object `id`.
fn placed_box(s: &Session, id: u64) -> Rect {
    let o = object(s, id);
    let m = o.transform.affine(o.local_bounds);
    o.geometry
        .iter()
        .map(|p| (m * p.path.clone()).bounding_box())
        .reduce(|a, b| a.union(b))
        .unwrap()
}

fn state_object(s: &mut Session, id: u64) -> Value {
    run(s, "document.state", json!({}))["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == id)
        .cloned()
        .unwrap()
}

#[test]
fn outlines_point_at_all_parts_with_the_same_geometry() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let outline = run(
        &mut s,
        "object.offset",
        json!({ "ids": [id], "distance_mm": 3.0 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    let was = placed_box(&s, outline);
    let parts = parts_of(&break_apart(&mut s, &[id]));
    let sources: Vec<u64> = object(&s, outline)
        .offset
        .as_ref()
        .unwrap()
        .sources
        .iter()
        .map(|x| x.object.0)
        .collect();
    assert_eq!(sources, parts);
    let now = placed_box(&s, outline);
    for (a, b) in [
        (was.x0, now.x0),
        (was.y0, now.y0),
        (was.x1, now.x1),
        (was.y1, now.y1),
    ] {
        assert!((a - b).abs() < 0.02, "{was:?} {now:?}");
    }
    for p in parts {
        assert_eq!(state_object(&mut s, p)["cut_by_outline"], true, "part {p}");
    }
}

#[test]
fn a_linked_copy_breaks_alone() {
    let d = dirs();
    let mut s = session(&d);
    let a = import_svg(&mut s, "donkey", DONKEY);
    let copies = ids(&run(
        &mut s,
        "object.copies",
        json!({ "id": a, "count": 2, "linked": true }),
    )["ids"]);
    let (b, c) = (copies[0], copies[1]);
    let (was_a, was_c) = (object(&s, a).clone(), object(&s, c).clone());
    let parts = parts_of(&break_apart(&mut s, &[b]));
    assert_eq!(parts.len(), 3);
    assert!(s.doc().document.get(ObjectId(b)).is_none());
    let (now_a, now_c) = (object(&s, a), object(&s, c));
    assert!(now_a.link_group.is_some());
    assert_eq!(now_a.link_group, now_c.link_group);
    assert_eq!(json!(now_a), json!(was_a));
    assert_eq!(json!(now_c), json!(was_c));
    assert!(std::sync::Arc::ptr_eq(&now_a.geometry, &was_a.geometry));
    assert!(std::sync::Arc::ptr_eq(&now_c.geometry, &was_c.geometry));
    for p in parts {
        assert!(object(&s, p).link_group.is_none());
    }
}

/// An SVG of `n` squares of 1 mm, 2 mm apart.
fn squares(n: usize) -> String {
    let mut svg = String::from(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">"#,
    );
    for k in 0..n {
        let (x, y) = ((k % 40) * 2, (k / 40) * 2);
        svg.push_str(&format!(r#"<path d="M{x} {y}h1v1h-1Z"/>"#));
    }
    svg.push_str("</svg>");
    svg
}

#[test]
fn refusals() {
    let d = dirs();
    let mut s = session(&d);
    run(
        &mut s,
        "tools.test_patterns",
        json!({ "preset": "quick_check" }),
    );
    let pattern = s
        .doc()
        .document
        .objects
        .iter()
        .find(|o| o.test_pattern.is_some())
        .unwrap()
        .id
        .0;
    let donkey = import_svg(&mut s, "donkey", DONKEY);
    let outline = run(
        &mut s,
        "object.offset",
        json!({ "ids": [donkey], "distance_mm": 2.0 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    let (photo, empty) = {
        let doc = &mut s.doc_mut().document;
        let photo = doc.add(
            "photo".into(),
            Source::Raster {
                name: "photo.png".into(),
                bytes: std::sync::Arc::from(vec![]),
                trace: Default::default(),
            },
            vec![],
        );
        let empty = doc.add(
            "empty".into(),
            Source::Svg {
                name: "empty.svg".into(),
                bytes: std::sync::Arc::from(vec![]),
            },
            vec![],
        );
        (photo.0, empty.0)
    };
    let o = import_svg(&mut s, "o", LETTER_O);
    let many = import_svg(&mut s, "many", &squares(501));

    assert_eq!(refused(&mut s, &[pattern]), PATTERN);
    assert_eq!(refused(&mut s, &[outline]), BREAK_OUTLINE);
    assert_eq!(
        BREAK_OUTLINE,
        "An outline follows its original. Detach it first."
    );
    assert_eq!(refused(&mut s, &[photo]), NOT_TRACED);
    assert_eq!(refused(&mut s, &[empty]), no_lines("empty"));
    assert_eq!(
        no_lines("empty"),
        "'empty' has no lines, so it has no shapes."
    );
    assert_eq!(refused(&mut s, &[o]), break_single("o"));
    assert_eq!(
        break_single("o"),
        "'o' has only one shape, so there is nothing to break apart."
    );
    assert_eq!(refused(&mut s, &[many]), break_too_many("many", 501));
    assert_eq!(
        break_too_many("many", 501),
        "'many' has 501 shapes. Break apart makes at most 500 objects. Trace again with a larger despeckle, or hide the small shapes first."
    );

    let before = json!(s.doc().document);
    let undo = s.doc().undo.undo_len();
    assert_eq!(
        refused(&mut s, &[pattern, outline, photo, empty, o, many]),
        PATTERN
    );
    assert_eq!(json!(s.doc().document), before);
    assert_eq!(s.doc().undo.undo_len(), undo);
}

/// 22,500 squares, one path each: far more than 500 parts. Returns the refusal of the
/// second call and how long it took.
fn refuse_22500_squares() -> (String, std::time::Duration) {
    let mut svg = String::from(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="300mm" height="300mm" viewBox="0 0 300 300">"#,
    );
    for k in 0..22_500 {
        let (x, y) = ((k % 150) * 2, (k / 150) * 2);
        svg.push_str(&format!(r#"<path d="M{x} {y}h1v1h-1Z"/>"#));
    }
    svg.push_str("</svg>");
    let d = dirs();
    let mut s = session(&d);
    let many = import_svg(&mut s, "many", &svg);
    // The first call reads the rings; the second is the refusal alone.
    refused(&mut s, &[many]);
    let t = std::time::Instant::now();
    let why = refused(&mut s, &[many]);
    (why, t.elapsed())
}

#[test]
fn too_many_parts_are_refused() {
    let (why, _) = refuse_22500_squares();
    assert_eq!(why, break_too_many("many", 22_500));
}

#[test]
#[ignore = "speed test, run by hand: cargo test -p flatcraft-engine --test all shapes_break_apart:: -- --ignored"]
fn too_many_parts_are_refused_quickly() {
    // The refusal does not pair every shape with every other first.
    let limit = if cfg!(debug_assertions) { 100 } else { 20 };
    let (why, took) = refuse_22500_squares();
    assert_eq!(why, break_too_many("many", 22_500));
    assert!(took.as_millis() <= limit, "{took:?}");
}

#[test]
fn five_hundred_parts_break() {
    let d = dirs();
    let mut s = session(&d);
    let many = import_svg(&mut s, "many", &squares(500));
    assert_eq!(parts_of(&break_apart(&mut s, &[many])).len(), 500);
}

#[test]
fn several_objects_and_a_group_break_in_one_step() {
    let d = dirs();
    let mut s = session(&d);
    let d1 = import_svg(&mut s, "donkey", DONKEY);
    let d2 = import_svg(&mut s, "donkey", DONKEY);
    let d3 = import_svg(&mut s, "donkey", DONKEY);
    let o = import_svg(&mut s, "o", LETTER_O);
    let old = run(&mut s, "object.group", json!({ "ids": [d3, o] }))["group_id"]
        .as_u64()
        .unwrap();
    let before = json!(s.doc().document);
    let undo = s.doc().undo.undo_len();

    let reply = break_apart(&mut s, &[d1, d2, old]);
    let broken = reply["broken"].as_array().unwrap();
    let from: Vec<u64> = broken.iter().map(|b| b["from"].as_u64().unwrap()).collect();
    assert_eq!(from, vec![d1, d2, d3]);
    let groups: Vec<u64> = broken
        .iter()
        .map(|b| b["group"].as_u64().unwrap())
        .collect();
    for g in &groups {
        assert_eq!(group_name(&s, *g), "donkey");
    }
    assert_eq!(parent(&s, groups[0]), None);
    assert_eq!(parent(&s, groups[1]), None);
    assert_eq!(parent(&s, groups[2]), Some(old));
    let inside: Vec<u64> = s
        .doc()
        .document
        .tree()
        .children(Some(ObjectId(old)))
        .iter()
        .map(|i| i.0)
        .collect();
    assert_eq!(inside, vec![groups[2], o]);
    assert_eq!(
        reply["skipped"],
        json!([{ "id": o, "why": break_single("o") }])
    );
    let mut all: Vec<u64> = broken.iter().flat_map(|b| ids(&b["parts"])).collect();
    all.sort_unstable();
    let selection: Vec<u64> = s.doc().selection.iter().map(|i| i.0).collect();
    assert_eq!(selection, all);
    assert_eq!(s.doc().undo.undo_len(), undo + 1);

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(json!(s.doc().document), before);
}

#[test]
fn a_part_reopens_and_reloads_to_the_same_geometry() {
    let d = dirs();
    let mut s = session(&d);
    let id = placed_donkey(&mut s);
    let parts = parts_of(&break_apart(&mut s, &[id]));
    let rings: Vec<Vec<Vec<Point>>> = parts.iter().map(|p| placed_rings(&s, *p)).collect();
    let path = d.out.path().join("p.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));

    let mut s2 = session(&d);
    let r = run(&mut s2, "project.open", json!({ "path": path }));
    assert_eq!(r["warnings"], json!([]));
    for (p, was) in parts.iter().zip(&rings) {
        let o = s2.doc().document.get(ObjectId(*p)).unwrap();
        assert_same_rings(was, &placed_rings_of(o), &format!("part {p}"));
    }
}

#[test]
fn a_part_svg_imports_to_its_paths_and_paint() {
    use flatcraft_core::geometry::{Cap, CutPath, FillRule, Join, Paint, StrokeInfo};
    use flatcraft_engine::shapes::part::{Colourless, page_of, part_svg};
    let path = |d: &str| kurbo::BezPath::from_svg(d).unwrap();
    let paths = vec![
        CutPath {
            path: path("M10 10H30V30H10Z M15 15V25H25V15Z"),
            color: Some([200, 16, 1]),
            label: Some("a&b \"c\"".into()),
            paint: Paint {
                fill: Some(FillRule::EvenOdd),
                stroke: None,
            },
        },
        CutPath {
            path: path("M12 40C20 35 30 45 40 40"),
            color: None,
            label: None,
            paint: Paint {
                fill: None,
                stroke: Some(StrokeInfo {
                    width_mm: 0.75,
                    join: Join::Round,
                    cap: Cap::Square,
                }),
            },
        },
        CutPath {
            path: path("M10 50L40 50"),
            color: Some([1, 2, 3]),
            label: None,
            paint: Paint {
                fill: None,
                stroke: None,
            },
        },
    ];
    let bounds = flatcraft_core::geometry::bounds(&paths).unwrap();
    let page = page_of(bounds);
    assert_eq!(page, bounds);
    let svg = part_svg(&paths, page, Colourless::Black);
    let import = flatcraft_import::svg::import_svg(
        svg.as_bytes(),
        std::sync::Arc::new(usvg::fontdb::Database::new()),
    )
    .unwrap();
    assert_eq!(import.paths.len(), 3, "{svg}");
    let shift = kurbo::Affine::translate(-bounds.origin().to_vec2());
    for (was, got) in paths.iter().zip(&import.paths) {
        let want = shift * was.path.clone();
        let (a, b) = (want.elements(), got.path.elements());
        assert_eq!(a.len(), b.len(), "{svg}");
        for (x, y) in a.iter().zip(b) {
            let pts = |e: &kurbo::PathEl| match *e {
                kurbo::PathEl::MoveTo(p) | kurbo::PathEl::LineTo(p) => vec![p],
                kurbo::PathEl::QuadTo(p, q) => vec![p, q],
                kurbo::PathEl::CurveTo(p, q, r) => vec![p, q, r],
                kurbo::PathEl::ClosePath => vec![],
            };
            for (p, q) in pts(x).into_iter().zip(pts(y)) {
                assert!(p.distance(q) < 1e-4, "{p:?} {q:?}");
            }
        }
    }
    assert_eq!(import.paths[0].label.as_deref(), Some("a&b \"c\""));
    assert_eq!(import.paths[0].color, Some([200, 16, 1]));
    assert_eq!(import.paths[0].paint, paths[0].paint);
    assert_eq!(import.paths[1].color, Some([0, 0, 0]));
    assert_eq!(import.paths[1].paint.fill, None);
    let stroke = import.paths[1].paint.stroke.unwrap();
    assert!((stroke.width_mm - 0.75).abs() < 1e-4);
    assert_eq!((stroke.join, stroke.cap), (Join::Round, Cap::Square));
    // An unpainted path is written with a thin stroke, so it is kept.
    assert_eq!(import.paths[2].color, Some([1, 2, 3]));
    assert!(import.paths[2].paint.stroke.is_some());

    // A straight line has a flat box; its page gets a side of 1 mm.
    let flat = kurbo::Rect::new(60.0, 10.0, 75.0, 10.0);
    assert_eq!(page_of(flat), kurbo::Rect::new(60.0, 10.0, 75.0, 11.0));
}

/// A box net: a filled 80 x 40 mm sheet with a fold line across each way,
/// each line a path of its own (rings 1 and 2).
const NET: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="80mm" height="40mm" viewBox="0 0 80 40"><path d="M0 0H80V40H0Z" fill="#000"/><path d="M40 0V40" fill="none" stroke="#000" stroke-width="0.5"/><path d="M0 20H80" fill="none" stroke="#000" stroke-width="0.5"/></svg>"##;

/// An O (an outer ring and its hole) and a square apart, in one path.
const O_AND_SQUARE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="20mm" viewBox="0 0 40 20"><path fill-rule="evenodd" d="M0 0H20V20H0Z M5 5V15H15V5Z M30 0H40V10H30Z" fill="#000"/></svg>"##;

/// The net with both fold lines set to Fold.
fn folded_net(s: &mut Session) -> u64 {
    let id = import_svg(s, "net", NET);
    run(
        s,
        "shape.set_line_style",
        json!({ "id": id, "shapes": [{ "shape": 2 }, { "shape": 3 }], "style": "fold" }),
    );
    id
}

#[test]
fn the_parts_keep_their_fold_lines() {
    use flatcraft_core::line_style::LineStyle;
    let d = dirs();
    let mut s = session(&d);
    let id = folded_net(&mut s);
    let parts = parts_of(&break_apart(&mut s, &[id]));
    assert_eq!(parts.len(), 3);
    let mut styles: Vec<LineStyle> = parts
        .iter()
        .map(|p| {
            let o = object(&s, *p);
            assert!(o.line_styles.is_empty(), "{:?}", o.line_styles.list);
            o.line_style.clone()
        })
        .collect();
    styles.sort_by_key(|s| s.key().to_string());
    assert_eq!(
        styles,
        vec![LineStyle::Cut, LineStyle::fold(), LineStyle::fold()]
    );
}

#[test]
fn a_part_with_lines_of_two_styles_keeps_an_exception() {
    use flatcraft_core::line_style::LineStyle;
    use flatcraft_engine::line_styles::style_of_ring;
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "o", O_AND_SQUARE);
    run(
        &mut s,
        "shape.set_line_style",
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 1 }], "style": "fold" }),
    );
    let parts = parts_of(&break_apart(&mut s, &[id]));
    assert_eq!(parts.len(), 2);
    let o = object(&s, parts[0]);
    assert_eq!(o.line_style, LineStyle::Cut);
    assert_eq!(o.line_styles.list.len(), 1, "{:?}", o.line_styles.list);
    assert_eq!(style_of_ring(o, 0), LineStyle::Cut);
    assert_eq!(style_of_ring(o, 1), LineStyle::fold());
    let square = object(&s, parts[1]);
    assert_eq!(square.line_style, LineStyle::Cut);
    assert!(square.line_styles.is_empty());
}

#[test]
fn a_whole_object_style_is_kept_by_every_part() {
    use flatcraft_core::line_style::LineStyle;
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "net", NET);
    run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "tear_off" }),
    );
    let parts = parts_of(&break_apart(&mut s, &[id]));
    assert_eq!(parts.len(), 3);
    for p in parts {
        let o = object(&s, p);
        assert_eq!(o.line_style, LineStyle::tear_off(), "part {p}");
        assert!(o.line_styles.is_empty());
    }
}

#[test]
fn an_object_with_lines_in_another_step_is_not_broken() {
    use flatcraft_engine::commands::shapes::BREAK_PROJECTED;
    let d = dirs();
    let mut s = session(&d);
    let id = folded_net(&mut s);
    let step = run(&mut s, "steps.add", json!({}))["id"].as_u64().unwrap();
    let r = run(
        &mut s,
        "shape.move_to_step",
        json!({ "id": id, "shapes": [{ "shape": 2 }], "step": step }),
    );
    let member = r["member"].as_u64().unwrap();
    let before = s.doc().document.objects.len();
    assert_eq!(refused(&mut s, &[id]), BREAK_PROJECTED);
    assert_eq!(refused(&mut s, &[member]), BREAK_PROJECTED);
    assert_eq!(
        BREAK_PROJECTED,
        "Some lines of this object are cut in another step. Move them back first, then break it apart."
    );
    assert_eq!(s.doc().document.objects.len(), before);
}

/// A square filled with a gradient, in a group named like the gradient a
/// part is written with, and a straight 20 mm line drawn with one.
const GRADIENTS: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="40mm" viewBox="0 0 60 40"><linearGradient id="g" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="60" y2="0"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient><g id="mixed"><path d="M0 0H20V20H0Z" fill="url(#g)"/></g><path d="M30 30H50" fill="none" stroke="url(#g)" stroke-width="0.5"/></svg>"##;

#[test]
fn a_part_without_a_colour_stays_without_one() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "sunset", GRADIENTS);
    assert_eq!(object(&s, id).geometry.len(), 2);
    assert!(object(&s, id).geometry.iter().all(|p| p.color.is_none()));
    let parts = parts_of(&break_apart(&mut s, &[id]));
    assert_eq!(parts.len(), 2);

    let check = |s: &Session, when: &str| {
        for p in &parts {
            let o = object(s, *p);
            assert_eq!(o.geometry.len(), 1, "{when}: part {p}");
            assert_eq!(o.geometry[0].color, None, "{when}: part {p}");
        }
        let square = &object(s, parts[0]).geometry[0];
        assert_eq!(square.label.as_deref(), Some("mixed"), "{when}");
        assert!(square.paint.fill.is_some(), "{when}");
        let line = &object(s, parts[1]).geometry[0];
        assert!(line.paint.fill.is_none(), "{when}");
        assert!(line.paint.stroke.is_some(), "{when}");
        let length = total_length(&placed_rings(s, parts[1]));
        assert!((length - 20.0).abs() < 1e-3, "{when}: {length} mm");
    };
    check(&s, "broken apart");

    let path = d.out.path().join("p.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let mut s2 = session(&d);
    let r = run(&mut s2, "project.open", json!({ "path": path }));
    assert_eq!(r["warnings"], json!([]));
    check(&s2, "opened again");
}

#[test]
fn the_parts_of_a_traced_picture_are_black() {
    let d = dirs();
    let mut s = session(&d);
    let mut img = image::GrayImage::from_pixel(400, 200, image::Luma([255]));
    for y in 50..150 {
        for x in (50..150).chain(250..350) {
            img.put_pixel(x, y, image::Luma([0]));
        }
    }
    let path = d.out.path().join("squares.png");
    img.save(&path).unwrap();
    let id = run(&mut s, "object.import", json!({ "path": path }))["id"]
        .as_u64()
        .unwrap();
    assert!(object(&s, id).geometry.iter().all(|p| p.color.is_none()));
    let parts = parts_of(&break_apart(&mut s, &[id]));
    assert_eq!(parts.len(), 2);
    for p in parts {
        for path in object(&s, p).geometry.iter() {
            assert_eq!(path.color, Some([0, 0, 0]), "part {p}");
        }
    }
}

/// A PDF page of 60 x 40 mm with a square filled with a gradient from red
/// to blue and a red square.
fn gradient_pdf() -> Vec<u8> {
    let content = "/Pattern cs /P1 scn 10 10 50 50 re f 1 0 0 rg 90 10 50 50 re f";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 170 113] /Contents 4 0 R /Resources << /Pattern << /P1 5 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
        "<< /Type /Pattern /PatternType 2 /Shading << /ShadingType 2 /ColorSpace /DeviceRGB /Coords [10 0 60 0] /Extend [true true] /Function << /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >> >> >>".to_string(),
    ];
    let mut pdf = String::from("%PDF-1.7\n");
    let mut at = Vec::new();
    for (k, o) in objects.iter().enumerate() {
        at.push(pdf.len());
        pdf.push_str(&format!("{} 0 obj\n{o}\nendobj\n", k + 1));
    }
    let xref = pdf.len();
    pdf.push_str("xref\n0 6\n0000000000 65535 f \n");
    for a in at {
        pdf.push_str(&format!("{a:010} 00000 n \n"));
    }
    pdf.push_str(&format!(
        "trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
    ));
    pdf.into_bytes()
}

/// The gradients of a PDF are gradients in the parts too, never black.
#[test]
fn a_gradient_of_a_pdf_stays_without_a_colour() {
    let d = dirs();
    let mut s = session(&d);
    let file = d.out.path().join("sunset.pdf");
    std::fs::write(&file, gradient_pdf()).unwrap();
    let id = run(&mut s, "object.import", json!({ "path": file }))["id"]
        .as_u64()
        .unwrap();
    assert!(matches!(object(&s, id).source, Source::Pdf { .. }));
    let want = [None, Some([255, 0, 0])];
    let was: Vec<_> = object(&s, id).geometry.iter().map(|p| p.color).collect();
    assert_eq!(was, want);
    let parts = parts_of(&break_apart(&mut s, &[id]));
    let colours = |s: &Session| -> Vec<_> {
        parts
            .iter()
            .flat_map(|p| object(s, *p).geometry.iter().map(|p| p.color))
            .collect()
    };
    assert_eq!(colours(&s), want, "broken apart");

    let path = d.out.path().join("p.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let mut s2 = session(&d);
    run(&mut s2, "project.open", json!({ "path": path }));
    assert_eq!(colours(&s2), want, "opened again");
}

/// What the person set on the object holds for its parts: hidden, Skip
/// and what is kept.
#[test]
fn the_parts_keep_hidden_skip_and_keep() {
    use flatcraft_core::document::KeepMode;
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [id], "keep": "stencil" }),
    );
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [id], "cut": false }),
    );
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [id], "visible": false }),
    );
    let parts = parts_of(&break_apart(&mut s, &[id]));
    assert_eq!(parts.len(), 3);
    for p in parts {
        let o = object(&s, p);
        assert!(!o.visible, "part {p}");
        assert!(!o.cut_enabled, "part {p}");
        assert_eq!(o.keep, KeepMode::Stencil, "part {p}");
    }
}
