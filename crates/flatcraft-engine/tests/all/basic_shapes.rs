use flatcraft_core::basic_shape::{BasicKind, BasicShape, SIZE_RANGE};
use flatcraft_core::document::{Document, JobSettings, ObjectId};
use flatcraft_engine::basic_shape::{LINE_NO_HEIGHT, free_name, new_object, rescale};
use kurbo::Point;

fn rect(w: f64, h: f64, r: f64) -> flatcraft_core::document::Object {
    new_object(
        ObjectId(1),
        "Rectangle 1".into(),
        BasicShape::Rectangle {
            width_mm: w,
            height_mm: h,
            corner_radius_mm: r,
        },
        Point::new(50.0, 50.0),
        0.0,
    )
}

#[test]
fn rescale_changes_the_settings() {
    let mut o = rect(40.0, 20.0, 4.0);
    rescale(&mut o, 2.0, 0.5).unwrap();
    assert_eq!(
        o.basic_shape,
        Some(BasicShape::Rectangle {
            width_mm: 80.0,
            height_mm: 10.0,
            corner_radius_mm: 2.0
        })
    );
    assert_eq!((o.transform.scale_x, o.transform.scale_y), (1.0, 1.0));
    assert_eq!(o.frame, kurbo::Rect::new(-40.0, -5.0, 40.0, 5.0));
}

#[test]
fn a_squash_scales_the_radius_down() {
    let mut o = rect(40.0, 40.0, 20.0);
    rescale(&mut o, 1.0, 0.25).unwrap();
    assert_eq!(
        o.basic_shape,
        Some(BasicShape::Rectangle {
            width_mm: 40.0,
            height_mm: 10.0,
            corner_radius_mm: 5.0
        })
    );
}

#[test]
fn a_line_refuses_a_height_only_scale() {
    let mut o = new_object(
        ObjectId(2),
        "Line 1".into(),
        BasicShape::Line { length_mm: 30.0 },
        Point::ORIGIN,
        0.0,
    );
    assert_eq!(rescale(&mut o, 1.0, 2.0), Err(LINE_NO_HEIGHT.to_string()));
    rescale(&mut o, 2.0, 1.0).unwrap();
    assert_eq!(o.basic_shape, Some(BasicShape::Line { length_mm: 60.0 }));
}

#[test]
fn rescale_below_the_range_is_refused() {
    let mut o = rect(1.0, 1.0, 0.0);
    let before = o.clone();
    assert_eq!(rescale(&mut o, 0.4, 0.4), Err(SIZE_RANGE.to_string()));
    assert_eq!(o.basic_shape, before.basic_shape);
    assert_eq!(o.geometry, before.geometry);
    assert_eq!(o.frame, before.frame);
}

#[test]
fn free_names_count_up() {
    let mut doc = Document::new(JobSettings::single("cameo2", "cardstock-light", "a4"));
    assert_eq!(free_name(&doc, BasicKind::Rectangle), "Rectangle 1");
    let id = doc.take_id();
    let name = free_name(&doc, BasicKind::Rectangle);
    doc.objects.push(new_object(
        id,
        name,
        BasicShape::new(BasicKind::Rectangle, 10.0, 10.0),
        Point::ORIGIN,
        0.0,
    ));
    assert_eq!(free_name(&doc, BasicKind::Rectangle), "Rectangle 2");
    assert_eq!(free_name(&doc, BasicKind::Star), "Star 1");
}

// ---------------------------------------------------------------- commands

use crate::common;

use common::{dirs, import_svg, run, session};
use flatcraft_core::basic_shape::radius_range;
use flatcraft_engine::Session;
use flatcraft_engine::commands::basic_shape::{ENDS_FOR_ONE_LINE, NOT_A_SHAPE};
use flatcraft_engine::session::{CommandError, Origin};
use serde_json::{Value, json};

/// A 10 mm square, imported.
const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10"><path d="M0 0H10V10H0Z"/></svg>"#;

fn undo_len(s: &Session) -> usize {
    s.doc().undo.undo_len()
}

/// The text of a refusal of `id`; panics when it runs or fails otherwise.
fn refused(s: &mut Session, id: &str, params: Value) -> String {
    match s.execute(id, params, Origin::User) {
        Ok(v) => panic!("{id} was not refused: {v}"),
        Err(CommandError::Refused(why)) => why,
        Err(e) => panic!("{id}: not a refusal: {e:?}"),
    }
}

fn add(s: &mut Session, params: Value) -> Value {
    run(s, "object.add_basic_shape", params)
}

fn id_of(v: &Value) -> u64 {
    v["id"].as_u64().unwrap()
}

/// The `document.state` row of the object `id`.
fn row(s: &mut Session, id: u64) -> Value {
    run(s, "document.state", json!({}))["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == id)
        .cloned()
        .unwrap()
}

fn shape_of(s: &Session, id: u64) -> BasicShape {
    s.doc()
        .document
        .get(ObjectId(id))
        .unwrap()
        .basic_shape
        .clone()
        .unwrap()
}

fn assert_box(b: &Value, want: [f64; 4]) {
    let got = [&b["x0"], &b["y0"], &b["x1"], &b["y1"]].map(|v| v.as_f64().unwrap());
    for (g, w) in got.iter().zip(want) {
        assert!((g - w).abs() < 0.001, "box {got:?}, want {want:?}");
    }
}

fn rectangle(s: &mut Session, w: f64, h: f64, r: f64) -> u64 {
    id_of(&add(
        s,
        json!({ "kind": "rectangle", "center_mm": [60, 60],
                "settings": { "width_mm": w, "height_mm": h, "corner_radius_mm": r } }),
    ))
}

#[test]
fn add_puts_a_rectangle_where_asked() {
    let d = dirs();
    let mut s = session(&d);
    let r = add(
        &mut s,
        json!({ "kind": "rectangle", "x_mm": 10, "y_mm": 20,
                "settings": { "width_mm": 40, "height_mm": 30 } }),
    );
    assert_box(&r["bounds_mm"], [10.0, 20.0, 50.0, 50.0]);
    assert_eq!(r["name"], "Rectangle 1");
    let o = s.doc().document.get(ObjectId(id_of(&r))).unwrap();
    assert_eq!((o.transform.scale_x, o.transform.scale_y), (1.0, 1.0));
}

#[test]
fn add_takes_a_centre() {
    let d = dirs();
    let mut s = session(&d);
    let r = add(
        &mut s,
        json!({ "kind": "ellipse", "center_mm": [100, 80],
                "settings": { "width_mm": 40, "height_mm": 20 } }),
    );
    assert_box(&r["bounds_mm"], [80.0, 70.0, 120.0, 90.0]);
    let o = s.doc().document.get(ObjectId(id_of(&r))).unwrap();
    assert_eq!(o.transform.center_mm, Point::new(100.0, 80.0));
}

#[test]
fn add_draws_a_turned_line() {
    let d = dirs();
    let mut s = session(&d);
    let r = add(
        &mut s,
        json!({ "kind": "line", "center_mm": [50, 50], "rotation_deg": 30,
                "settings": { "length_mm": 30 } }),
    );
    let (c, sn) = (30f64.to_radians().cos(), 30f64.to_radians().sin());
    assert_box(
        &r["bounds_mm"],
        [
            50.0 - 15.0 * c,
            50.0 - 15.0 * sn,
            50.0 + 15.0 * c,
            50.0 + 15.0 * sn,
        ],
    );
    assert_eq!(
        shape_of(&s, id_of(&r)),
        BasicShape::Line { length_mm: 30.0 }
    );
}

#[test]
fn add_defaults_a_polygon_to_its_regular_aspect() {
    let d = dirs();
    let mut s = session(&d);
    let r = add(&mut s, json!({ "kind": "polygon" }));
    let BasicShape::Polygon {
        width_mm,
        height_mm,
        sides,
        ..
    } = shape_of(&s, id_of(&r))
    else {
        panic!("not a polygon");
    };
    assert_eq!((width_mm, sides), (50.0, 6));
    assert!((height_mm - 57.735).abs() < 0.001, "{height_mm}");
    // Neither place given: the middle of the cutting area.
    let area = run(&mut s, "document.state", json!({}))["cutting_area_mm"].clone();
    let mid = |a: &str, b: &str| (area[a].as_f64().unwrap() + area[b].as_f64().unwrap()) / 2.0;
    let o = s.doc().document.get(ObjectId(id_of(&r))).unwrap();
    assert!((o.transform.center_mm.x - mid("x0", "x1")).abs() < 1e-9);
    assert!((o.transform.center_mm.y - mid("y0", "y1")).abs() < 1e-9);
}

#[test]
fn add_refuses_keys_of_another_kind() {
    let d = dirs();
    let mut s = session(&d);
    let why = refused(
        &mut s,
        "object.add_basic_shape",
        json!({ "kind": "rectangle", "settings": { "length_mm": 30 } }),
    );
    assert_eq!(why, "A rectangle has no length.");
    let why = refused(
        &mut s,
        "object.add_basic_shape",
        json!({ "kind": "star", "settings": { "sides": 5 } }),
    );
    assert_eq!(why, "A star has no sides.");
    let why = refused(
        &mut s,
        "object.add_basic_shape",
        json!({ "kind": "line", "settings": { "width_mm": 30 } }),
    );
    assert_eq!(why, "A line has no width.");
    assert!(s.doc().document.objects.is_empty());
}

#[test]
fn add_goes_into_the_asked_step() {
    let d = dirs();
    let mut s = session(&d);
    let step = run(&mut s, "steps.add", json!({}))["id"].as_u64().unwrap();
    let r = add(&mut s, json!({ "kind": "heart", "step": step }));
    let o = s.doc().document.get(ObjectId(id_of(&r))).unwrap();
    assert_eq!(u64::from(o.step.0), step);
    let why = refused(
        &mut s,
        "object.add_basic_shape",
        json!({ "kind": "heart", "step": 99 }),
    );
    assert_eq!(why, "Step 99 does not exist.");
}

#[test]
fn add_is_one_undo_step() {
    let d = dirs();
    let mut s = session(&d);
    let before = undo_len(&s);
    let id = id_of(&add(
        &mut s,
        json!({ "kind": "star", "center_mm": [40, 40] }),
    ));
    assert_eq!(undo_len(&s), before + 1);
    assert_eq!(
        s.doc().selection.iter().map(|i| i.0).collect::<Vec<_>>(),
        vec![id]
    );
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc().document.objects.is_empty());
}

#[test]
fn set_changes_sides_and_keeps_the_centre() {
    let d = dirs();
    let mut s = session(&d);
    let id = id_of(&add(
        &mut s,
        json!({ "kind": "polygon", "center_mm": [60, 70] }),
    ));
    let before = undo_len(&s);
    let r = run(
        &mut s,
        "object.set_basic_shape",
        json!({ "id": id, "settings": { "sides": 8, "width_mm": 30 } }),
    );
    assert_eq!(r["ids"], json!([id]));
    let BasicShape::Polygon {
        sides, width_mm, ..
    } = shape_of(&s, id)
    else {
        panic!("not a polygon");
    };
    assert_eq!((sides, width_mm), (8, 30.0));
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    assert_eq!(o.transform.center_mm, Point::new(60.0, 70.0));
    // A change of the settings alone is one step, and undo brings them back.
    assert_eq!(undo_len(&s), before + 1);
    run(&mut s, "edit.undo", json!({}));
    let BasicShape::Polygon { sides, .. } = shape_of(&s, id) else {
        panic!("not a polygon");
    };
    assert_eq!(sides, 6);
}

#[test]
fn set_refuses_a_radius_too_big() {
    let d = dirs();
    let mut s = session(&d);
    let id = rectangle(&mut s, 40.0, 20.0, 0.0);
    let before = (undo_len(&s), shape_of(&s, id));
    let why = refused(
        &mut s,
        "object.set_basic_shape",
        json!({ "id": id, "settings": { "corner_radius_mm": 15 } }),
    );
    assert_eq!(why, radius_range(10.0));
    assert_eq!((undo_len(&s), shape_of(&s, id)), before);
    let why = refused(
        &mut s,
        "object.set_basic_shape",
        json!({ "id": id, "settings": { "sides": 5 } }),
    );
    assert_eq!(why, "A rectangle has no sides.");
}

#[test]
fn set_passes_other_objects_by() {
    let d = dirs();
    let mut s = session(&d);
    let square = import_svg(&mut s, "square", SQUARE);
    let id = rectangle(&mut s, 40.0, 20.0, 0.0);
    let r = run(
        &mut s,
        "object.set_basic_shape",
        json!({ "ids": [square, id], "settings": { "width_mm": 60 } }),
    );
    assert_eq!(r["ids"], json!([id]));
    assert_eq!(shape_of(&s, id).size(), (60.0, 20.0));
    assert!(
        s.doc()
            .document
            .get(ObjectId(square))
            .unwrap()
            .basic_shape
            .is_none()
    );
    let why = refused(
        &mut s,
        "object.set_basic_shape",
        json!({ "ids": [square], "settings": { "width_mm": 60 } }),
    );
    assert_eq!(why, NOT_A_SHAPE);
    // Neither id nor ids: the selection.
    run(&mut s, "object.select", json!({ "ids": [id] }));
    run(
        &mut s,
        "object.set_basic_shape",
        json!({ "settings": { "height_mm": 25 } }),
    );
    assert_eq!(shape_of(&s, id).size(), (60.0, 25.0));
}

#[test]
fn set_ends_moves_a_line_in_one_step() {
    let d = dirs();
    let mut s = session(&d);
    let id = id_of(&add(
        &mut s,
        json!({ "kind": "line", "center_mm": [15, 0], "settings": { "length_mm": 30 } }),
    ));
    let before = undo_len(&s);
    run(
        &mut s,
        "object.set_basic_shape",
        json!({ "id": id, "ends_mm": [[0, 0], [0, 40]] }),
    );
    assert_eq!(shape_of(&s, id), BasicShape::Line { length_mm: 40.0 });
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    assert!((o.transform.rotation_deg - 90.0).abs() < 1e-9);
    assert!(o.transform.center_mm.distance(Point::new(0.0, 20.0)) < 1e-9);
    assert_eq!(undo_len(&s), before + 1);
    let why = refused(
        &mut s,
        "object.set_basic_shape",
        json!({ "id": id, "ends_mm": [[0, 0], [0, 40]], "settings": { "length_mm": 5 } }),
    );
    assert_eq!(why, ENDS_FOR_ONE_LINE);
}

#[test]
fn set_ends_refuses_a_rectangle() {
    let d = dirs();
    let mut s = session(&d);
    let id = rectangle(&mut s, 40.0, 20.0, 0.0);
    let why = refused(
        &mut s,
        "object.set_basic_shape",
        json!({ "id": id, "ends_mm": [[0, 0], [0, 40]] }),
    );
    assert_eq!(why, ENDS_FOR_ONE_LINE);
    assert_eq!(why, "ends_mm moves the two ends of one line.");
}

#[test]
fn object_scale_resizes_by_settings() {
    let d = dirs();
    let mut s = session(&d);
    let id = rectangle(&mut s, 40.0, 20.0, 0.0);
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [id], "width_mm": 80 }),
    );
    let BasicShape::Rectangle {
        width_mm,
        height_mm,
        ..
    } = shape_of(&s, id)
    else {
        panic!("not a rectangle");
    };
    assert!((width_mm - 80.0).abs() < 1e-9 && (height_mm - 40.0).abs() < 1e-9);
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    assert_eq!(o.transform.scale_x, 1.0);
    assert_eq!(row(&mut s, id)["transform"]["scale_x"], 1.0);
}

#[test]
fn object_scale_squashes_the_radius_down() {
    let d = dirs();
    let mut s = session(&d);
    let id = rectangle(&mut s, 40.0, 40.0, 20.0);
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [id], "width_mm": 40, "height_mm": 10, "keep_aspect": false }),
    );
    let BasicShape::Rectangle {
        height_mm,
        corner_radius_mm,
        ..
    } = shape_of(&s, id)
    else {
        panic!("not a rectangle");
    };
    assert!((height_mm - 10.0).abs() < 1e-6, "{height_mm}");
    assert!((corner_radius_mm - 5.0).abs() < 1e-6, "{corner_radius_mm}");
    let max = shape_of(&s, id).max_corner_radius().unwrap();
    assert!(corner_radius_mm <= max + 1e-9);
}

#[test]
fn document_state_names_the_kind() {
    let d = dirs();
    let mut s = session(&d);
    let id = id_of(&add(
        &mut s,
        json!({ "kind": "star", "center_mm": [40, 40] }),
    ));
    let r = row(&mut s, id);
    assert_eq!(r["kind"], "basic_shape");
    assert_eq!(r["basic_shape"]["kind"], "star");
    assert_eq!(r["basic_shape"]["points"], 5);
    assert_eq!(r["basic_shape"]["depth"], 0.5);
    assert_eq!(r["basic_shape"]["width_mm"], 50.0);
}

#[test]
fn linked_copies_keep_their_centres() {
    let d = dirs();
    let mut s = session(&d);
    let id = rectangle(&mut s, 40.0, 20.0, 0.0);
    let r = run(
        &mut s,
        "object.copies",
        json!({ "id": id, "count": 1, "linked": true }),
    );
    let copy = r["ids"][0].as_u64().unwrap();
    let centre = |s: &Session, id: u64| {
        s.doc()
            .document
            .get(ObjectId(id))
            .unwrap()
            .transform
            .center_mm
    };
    let at = centre(&s, copy);
    run(
        &mut s,
        "object.set_basic_shape",
        json!({ "id": id, "settings": { "width_mm": 70, "height_mm": 10 } }),
    );
    assert_eq!(shape_of(&s, copy).size(), (70.0, 10.0));
    assert!(centre(&s, copy).distance(at) < 1e-9);
    assert!(centre(&s, id).distance(Point::new(60.0, 60.0)) < 1e-9);
    run(&mut s, "object.scale", json!({ "ids": [id], "factor": 2 }));
    assert_eq!(shape_of(&s, copy).size(), (140.0, 20.0));
    assert!(centre(&s, copy).distance(at) < 1e-9);
}

#[test]
fn object_scale_refuses_a_line_height() {
    let d = dirs();
    let mut s = session(&d);
    let id = id_of(&add(
        &mut s,
        json!({ "kind": "line", "center_mm": [50, 50], "settings": { "length_mm": 30 } }),
    ));
    for keep in [true, false] {
        let why = refused(
            &mut s,
            "object.scale",
            json!({ "ids": [id], "height_mm": 10, "keep_aspect": keep }),
        );
        assert_eq!(why, LINE_NO_HEIGHT);
    }
    assert_eq!(shape_of(&s, id), BasicShape::Line { length_mm: 30.0 });
}

/// The two ends of the line `id` on the mat.
fn ends_of(s: &Session, id: u64) -> [Point; 2] {
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    let Some(BasicShape::Line { length_mm }) = o.basic_shape else {
        panic!("not a line");
    };
    let placed = o.transform.affine(o.local_bounds);
    [
        placed * Point::new(-length_mm / 2.0, 0.0),
        placed * Point::new(length_mm / 2.0, 0.0),
    ]
}

/// True if `got` and `want` are the same two ends, in either order.
fn same_ends(got: [Point; 2], want: [Point; 2]) -> bool {
    let near = |a: Point, b: Point| a.distance(b) < 0.01;
    (near(got[0], want[0]) && near(got[1], want[1]))
        || (near(got[0], want[1]) && near(got[1], want[0]))
}

#[test]
fn a_group_height_scale_moves_a_flat_line() {
    let d = dirs();
    let mut s = session(&d);
    // A rectangle from 40,40 to 80,80 and a line at y 100 from 40 to 70.
    let rect = id_of(&add(
        &mut s,
        json!({ "kind": "rectangle", "center_mm": [60, 60],
                "settings": { "width_mm": 40, "height_mm": 40 } }),
    ));
    let line = id_of(&add(
        &mut s,
        json!({ "kind": "line", "center_mm": [55, 100], "settings": { "length_mm": 30 } }),
    ));
    // The group box is 40,40 to 80,100: 60 high, made 120 about its top.
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [rect, line], "group": true, "height_mm": 120,
                "keep_aspect": false, "anchor": "top" }),
    );
    assert_eq!(shape_of(&s, line), BasicShape::Line { length_mm: 30.0 });
    assert!(same_ends(
        ends_of(&s, line),
        [Point::new(40.0, 160.0), Point::new(70.0, 160.0)]
    ));
    assert_eq!(shape_of(&s, rect).size(), (40.0, 80.0));
}

#[test]
fn a_group_scale_stretches_a_turned_line() {
    let d = dirs();
    let mut s = session(&d);
    let rect = id_of(&add(
        &mut s,
        json!({ "kind": "rectangle", "center_mm": [60, 60],
                "settings": { "width_mm": 40, "height_mm": 40 } }),
    ));
    let line = id_of(&add(
        &mut s,
        json!({ "kind": "line", "center_mm": [60, 60], "rotation_deg": 45,
                "settings": { "length_mm": 20 } }),
    ));
    let before = ends_of(&s, line);
    // The group box is the rectangle's, 40,40 to 80,80; width x2 about its left.
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [rect, line], "group": true, "width_mm": 80,
                "keep_aspect": false, "anchor": "left" }),
    );
    let want = before.map(|e| Point::new(40.0 + (e.x - 40.0) * 2.0, e.y));
    assert!(
        same_ends(ends_of(&s, line), want),
        "{:?} vs {want:?}",
        ends_of(&s, line)
    );
    assert!((shape_of(&s, line).size().0 - want[0].distance(want[1])).abs() < 0.01);
    assert_eq!(
        s.doc()
            .document
            .get(ObjectId(line))
            .unwrap()
            .transform
            .scale_x,
        1.0
    );
}

// ---------------------------------------------------------------- with the rest of the app

use flatcraft_core::document::{CutMode, Object, Source};
use flatcraft_engine::basic_shape::CONVERT_FIRST;

fn obj(s: &Session, id: u64) -> &Object {
    s.doc().document.get(ObjectId(id)).unwrap()
}

/// The paths of `o` placed on the mat.
fn placed(o: &Object) -> Vec<kurbo::BezPath> {
    let a = o.transform.affine(o.local_bounds);
    o.geometry.iter().map(|p| a * p.path.clone()).collect()
}

fn same_paths(a: &[kurbo::BezPath], b: &[kurbo::BezPath]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            let (a, b) = (a.elements(), b.elements());
            a.len() == b.len()
                && a.iter().zip(b).all(|(x, y)| {
                    let pts = |e: &kurbo::PathEl| match *e {
                        kurbo::PathEl::MoveTo(p) | kurbo::PathEl::LineTo(p) => vec![p],
                        kurbo::PathEl::QuadTo(p, q) => vec![p, q],
                        kurbo::PathEl::CurveTo(p, q, r) => vec![p, q, r],
                        kurbo::PathEl::ClosePath => vec![],
                    };
                    let (px, py) = (pts(x), pts(y));
                    px.len() == py.len() && px.iter().zip(&py).all(|(p, q)| p.distance(*q) < 1e-6)
                })
        })
}

fn save_and_open(s: &mut Session, d: &common::Dirs) {
    let path = d.out.path().join("shapes.flatcraft");
    run(s, "project.save", json!({ "path": path }));
    run(s, "project.open", json!({ "path": path }));
}

#[test]
fn shapes_reopen_from_their_settings() {
    let d = dirs();
    let mut s = session(&d);
    let star = id_of(&add(
        &mut s,
        json!({ "kind": "star", "center_mm": [40, 40],
                "settings": { "width_mm": 30, "height_mm": 30, "points": 7 } }),
    ));
    let heart = id_of(&add(
        &mut s,
        json!({ "kind": "heart", "center_mm": [90, 40] }),
    ));
    let line = id_of(&add(
        &mut s,
        json!({ "kind": "line", "center_mm": [60, 100], "rotation_deg": 30,
                "settings": { "length_mm": 40 } }),
    ));
    let before: Vec<Object> = [star, heart, line]
        .iter()
        .map(|id| obj(&s, *id).clone())
        .collect();
    save_and_open(&mut s, &d);
    for b in &before {
        let o = obj(&s, b.id.0);
        assert_eq!(*o.geometry, *b.geometry, "{}", o.name);
        assert_eq!(o.basic_shape, b.basic_shape, "{}", o.name);
        assert!(same_paths(&placed(o), &placed(b)), "{}", o.name);
    }
    assert_eq!(obj(&s, line).cut.mode, CutMode::AllLines);
    // The cache SVG is never read: a source that says something else
    // still opens as the star.
    s.doc_mut().document.get_mut(ObjectId(star)).unwrap().source = Source::Svg {
        name: "shape.svg".into(),
        bytes: std::sync::Arc::from(SQUARE.as_bytes().to_vec()),
    };
    save_and_open(&mut s, &d);
    let o = obj(&s, star);
    assert_eq!(*o.geometry, *before[0].geometry);
    assert!(same_paths(&placed(o), &placed(&before[0])));
}

#[test]
fn linked_copies_share_the_settings() {
    let d = dirs();
    let mut s = session(&d);
    let id = id_of(&add(
        &mut s,
        json!({ "kind": "polygon", "center_mm": [60, 60] }),
    ));
    let r = run(
        &mut s,
        "object.copies",
        json!({ "id": id, "count": 1, "linked": true }),
    );
    let copy = r["ids"][0].as_u64().unwrap();
    run(
        &mut s,
        "object.set_basic_shape",
        json!({ "id": copy, "settings": { "sides": 8 } }),
    );
    for o in [id, copy] {
        assert!(matches!(
            shape_of(&s, o),
            BasicShape::Polygon { sides: 8, .. }
        ));
    }
    assert!(std::sync::Arc::ptr_eq(
        &obj(&s, id).geometry,
        &obj(&s, copy).geometry
    ));
    // Open keeps them linked, sharing one built geometry.
    save_and_open(&mut s, &d);
    assert!(std::sync::Arc::ptr_eq(
        &obj(&s, id).geometry,
        &obj(&s, copy).geometry
    ));
    assert!(obj(&s, id).link_group.is_some());
    assert_eq!(obj(&s, id).link_group, obj(&s, copy).link_group);
}

#[test]
fn convert_to_paths_makes_a_plain_object() {
    let d = dirs();
    let mut s = session(&d);
    let id = rectangle(&mut s, 40.0, 20.0, 5.0);
    let before = obj(&s, id).clone();
    let r = run(&mut s, "object.text_to_paths", json!({ "ids": [id] }));
    assert_eq!(r["ids"], json!([id]));
    let o = obj(&s, id);
    assert_eq!(o.basic_shape, None);
    // The same path, now in the black its source draws it in.
    let mut black = (*before.geometry).clone();
    black[0].color = Some([0, 0, 0]);
    assert_eq!(*o.geometry, black);
    assert_eq!(o.transform, before.transform);
    assert!(same_paths(&placed(o), &placed(&before)));
    let Source::Svg { name, .. } = &o.source else {
        panic!("not an SVG: {:?}", o.source)
    };
    assert_eq!(name, "Rectangle 1.svg");
    assert_eq!(row(&mut s, id)["kind"], "svg");
    // Reopened from its source, it stays where it was.
    save_and_open(&mut s, &d);
    let o = obj(&s, id);
    assert_eq!(o.basic_shape, None);
    let (a, b) = (placed(o), placed(&before));
    let bounds = |p: &[kurbo::BezPath]| {
        use kurbo::Shape as _;
        p.iter()
            .map(|p| p.bounding_box())
            .reduce(|a, b| a.union(b))
            .unwrap()
    };
    let (a, b) = (bounds(&a), bounds(&b));
    assert!(
        (a.x0 - b.x0).abs() < 1e-3
            && (a.y0 - b.y0).abs() < 1e-3
            && (a.x1 - b.x1).abs() < 1e-3
            && (a.y1 - b.y1).abs() < 1e-3,
        "{a:?} vs {b:?}"
    );
}

#[test]
fn a_converted_line_reopens_in_its_place() {
    let d = dirs();
    let mut s = session(&d);
    let id = id_of(&add(
        &mut s,
        json!({ "kind": "line", "center_mm": [60, 60], "settings": { "length_mm": 30 } }),
    ));
    let before = placed(obj(&s, id));
    run(&mut s, "object.text_to_paths", json!({ "ids": [id] }));
    save_and_open(&mut s, &d);
    let after = placed(obj(&s, id));
    assert!(same_paths(&after, &before), "{after:?} vs {before:?}");
}

#[test]
fn convert_to_paths_names_a_text_or_a_shape() {
    let d = dirs();
    let mut s = session(&d);
    let square = import_svg(&mut s, "square", SQUARE);
    match s.execute(
        "object.text_to_paths",
        json!({ "ids": [square] }),
        Origin::User,
    ) {
        Err(CommandError::InvalidParams(why)) => {
            assert_eq!(
                why,
                format!("{square} is not a text, handwriting or a shape")
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn shape_commands_refuse_a_shape() {
    let d = dirs();
    let mut s = session(&d);
    let id = id_of(&add(
        &mut s,
        json!({ "kind": "star", "center_mm": [60, 60] }),
    ));
    assert_eq!(
        refused(
            &mut s,
            "shape.hide",
            json!({ "id": id, "shapes": [{ "shape": 1 }] })
        ),
        CONVERT_FIRST
    );
    // Listed, so its lines can get a style of their own.
    let r = run(&mut s, "object.shapes", json!({ "id": id }));
    assert_eq!(r["shapes"].as_array().unwrap().len(), 1, "{r}");
}

#[test]
fn a_line_cuts_once_whatever_the_cut_options() {
    use kurbo::ParamCurveArclen as _;
    let d = dirs();
    let mut s = session(&d);
    let id = id_of(&add(
        &mut s,
        json!({ "kind": "line", "center_mm": [60, 60], "settings": { "length_mm": 30 } }),
    ));
    // Cut through: a new line starts as Fold.
    run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "cut" }),
    );
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "merged_outline", "strokes": "outline", "overcut_mm": 1 }),
    );
    let o = obj(&s, id);
    assert_eq!(o.cut.mode, CutMode::AllLines);
    assert_eq!(
        o.cut.strokes,
        flatcraft_core::document::StrokeMode::CentreLine
    );
    // Other cut options still work.
    assert_eq!(o.cut.overcut_mm, Some(1.0));
    let geo = flatcraft_engine::cutgeom::document_cut_geometry(&s.doc().document, 0.01, 0.125);
    let pieces = geo.pieces(ObjectId(id));
    assert_eq!(pieces.len(), 1, "{pieces:?}");
    let path = &pieces[0].path;
    assert!(
        !path.elements().contains(&kurbo::PathEl::ClosePath),
        "an open piece"
    );
    let length: f64 = path.segments().map(|seg| seg.arclen(1e-6)).sum();
    assert!((length - 30.0).abs() < 0.01, "{length}");
}

#[test]
fn shapes_work_with_offsets_and_copies() {
    let d = dirs();
    let mut s = session(&d);
    let id = id_of(&add(
        &mut s,
        json!({ "kind": "ellipse", "center_mm": [60, 60],
                "settings": { "width_mm": 20, "height_mm": 20 } }),
    ));
    let r = run(
        &mut s,
        "object.offset",
        json!({ "ids": [id], "distance_mm": 2.0, "side": "outside" }),
    );
    let b = &r["outlines"][0]["bounds_mm"];
    let (w, h) = (
        b["x1"].as_f64().unwrap() - b["x0"].as_f64().unwrap(),
        b["y1"].as_f64().unwrap() - b["y0"].as_f64().unwrap(),
    );
    assert!(
        (w - 24.0).abs() < 0.1 && (h - 24.0).abs() < 0.1,
        "{w} x {h}"
    );
    let dup = run(&mut s, "object.duplicate", json!({ "ids": [id] }))["ids"][0]
        .as_u64()
        .unwrap();
    assert_eq!(shape_of(&s, dup), shape_of(&s, id));
    assert_eq!(row(&mut s, dup)["kind"], "basic_shape");
}

/// Two separate 10 mm squares in one drawing.
const TWO_SQUARES: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="10mm" viewBox="0 0 40 10"><path d="M0 0H10V10H0Z M30 0H40V10H30Z"/></svg>"#;

#[test]
fn break_apart_passes_a_shape_by() {
    let d = dirs();
    let mut s = session(&d);
    let star = id_of(&add(
        &mut s,
        json!({ "kind": "star", "center_mm": [60, 60] }),
    ));
    let two = import_svg(&mut s, "two", TWO_SQUARES);
    let before = obj(&s, star).clone();
    let r = run(&mut s, "object.break_apart", json!({ "ids": [star, two] }));
    assert_eq!(r["broken"].as_array().unwrap().len(), 1);
    assert_eq!(r["broken"][0]["from"], two);
    assert_eq!(r["skipped"], json!([{ "id": star, "why": CONVERT_FIRST }]));
    let o = obj(&s, star);
    assert_eq!(o.basic_shape, before.basic_shape);
    assert!(std::sync::Arc::ptr_eq(&o.geometry, &before.geometry));
    assert_eq!(
        refused(&mut s, "object.break_apart", json!({ "ids": [star] })),
        CONVERT_FIRST
    );
}

#[test]
fn copy_and_paste_keeps_a_shape() {
    let d = dirs();
    let mut s = session(&d);
    let id = id_of(&add(
        &mut s,
        json!({ "kind": "polygon", "center_mm": [60, 60],
                "settings": { "sides": 5, "corner_radius_mm": 2 } }),
    ));
    run(&mut s, "object.copy", json!({ "ids": [id] }));
    let pasted = run(&mut s, "object.paste", json!({}))["ids"][0]
        .as_u64()
        .unwrap();
    assert_ne!(pasted, id);
    assert_eq!(shape_of(&s, pasted), shape_of(&s, id));
}

#[test]
fn broken_shape_settings_refuse_the_open() {
    let d = dirs();
    let mut s = session(&d);
    let id = id_of(&add(
        &mut s,
        json!({ "kind": "polygon", "center_mm": [60, 60] }),
    ));
    s.doc_mut()
        .document
        .get_mut(ObjectId(id))
        .unwrap()
        .basic_shape = Some(BasicShape::Polygon {
        width_mm: 50.0,
        height_mm: 50.0,
        sides: 2,
        corner_radius_mm: 1.0,
    });
    let path = d.out.path().join("broken.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    match s.execute("project.open", json!({ "path": path }), Origin::User) {
        Err(CommandError::Failed(why)) => {
            assert!(why.contains("Polygon 1"), "{why}");
            assert!(why.contains("A polygon has 3 to 12 sides."), "{why}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_job_knows_a_shape() {
    let d = dirs();
    let mut s = session(&d);
    let id = id_of(&add(
        &mut s,
        json!({ "kind": "heart", "center_mm": [60, 60] }),
    ));
    let square = import_svg(&mut s, "square", SQUARE);
    let input = flatcraft_engine::job::JobInput::of(&s).unwrap();
    let of = |id: u64| {
        input
            .objects
            .iter()
            .find(|o| o.id == ObjectId(id))
            .unwrap()
            .basic_shape
    };
    assert!(of(id));
    assert!(!of(square));
}

// ---------------------------------------------------------------- projections, keep regular, files

/// Projects the shape `id` into a new step; the projection.
fn projected(s: &mut Session, id: u64) -> u64 {
    let step = run(s, "steps.add", json!({}))["id"].as_u64().unwrap();
    run(s, "object.project", json!({ "ids": [id], "step": step }))["projections"][0]
        .as_u64()
        .unwrap()
}

#[test]
fn settings_on_a_projection_change_its_original() {
    let d = dirs();
    let mut s = session(&d);
    let id = rectangle(&mut s, 40.0, 20.0, 0.0);
    let p = projected(&mut s, id);
    let before = undo_len(&s);
    let r = run(
        &mut s,
        "object.set_basic_shape",
        json!({ "ids": [p, id], "settings": { "width_mm": 70 } }),
    );
    assert_eq!(r["ids"], json!([id]), "the original, once");
    assert_eq!(shape_of(&s, id).size(), (70.0, 20.0));
    assert_eq!(
        shape_of(&s, p).size(),
        (70.0, 20.0),
        "the projection follows"
    );
    assert_eq!(undo_len(&s), before + 1);
}

#[test]
fn ends_of_a_projected_line_move_its_original() {
    let d = dirs();
    let mut s = session(&d);
    let id = id_of(&add(
        &mut s,
        json!({ "kind": "line", "center_mm": [15, 0], "settings": { "length_mm": 30 } }),
    ));
    let p = projected(&mut s, id);
    run(
        &mut s,
        "object.set_basic_shape",
        json!({ "id": p, "ends_mm": [[0, 0], [0, 40]] }),
    );
    for at in [id, p] {
        assert_eq!(
            shape_of(&s, at),
            BasicShape::Line { length_mm: 40.0 },
            "{at}"
        );
        let o = s.doc().document.get(ObjectId(at)).unwrap();
        assert!((o.transform.rotation_deg - 90.0).abs() < 1e-9, "{at}");
        assert!(o.transform.center_mm.distance(Point::new(0.0, 20.0)) < 1e-9);
    }
}

#[test]
fn convert_to_paths_refuses_a_projection() {
    let d = dirs();
    let mut s = session(&d);
    let id = rectangle(&mut s, 40.0, 20.0, 0.0);
    let p = projected(&mut s, id);
    let before = undo_len(&s);
    let why = refused(&mut s, "object.text_to_paths", json!({ "ids": [p] }));
    assert_eq!(why, flatcraft_engine::projection::TO_PATHS);
    assert_eq!(
        why,
        "A projection follows its original's shape, so it cannot be converted to paths. Convert the original, or detach the projection from it first."
    );
    assert_eq!(undo_len(&s), before);
    assert!(
        s.doc()
            .document
            .get(ObjectId(p))
            .unwrap()
            .basic_shape
            .is_some()
    );
}

#[test]
fn keep_regular_refits_each_shape_to_its_new_sides() {
    let d = dirs();
    let mut s = session(&d);
    // A regular hexagon 50 mm wide and one 80 mm wide.
    let a = id_of(&add(
        &mut s,
        json!({ "kind": "polygon", "center_mm": [60, 60],
                "settings": { "width_mm": 50, "height_mm": 57.735 } }),
    ));
    let b = id_of(&add(
        &mut s,
        json!({ "kind": "polygon", "center_mm": [160, 60],
                "settings": { "width_mm": 80, "height_mm": 92.376 } }),
    ));
    let before = undo_len(&s);
    run(
        &mut s,
        "object.set_basic_shape",
        json!({ "ids": [a, b], "settings": { "sides": 3 }, "keep_regular": true }),
    );
    assert_eq!(undo_len(&s), before + 1);
    let (w, h) = shape_of(&s, a).size();
    assert!(
        (w - 50.0).abs() < 1e-9 && (h - 43.301).abs() < 0.01,
        "{w} x {h}"
    );
    let (w, h) = shape_of(&s, b).size();
    assert!(
        (w - 80.0).abs() < 1e-9 && (h - 69.282).abs() < 0.01,
        "{w} x {h}"
    );
    // A star keeps its regular shape when its depth changes.
    let star = id_of(&add(
        &mut s,
        json!({ "kind": "star", "center_mm": [60, 160] }),
    ));
    run(
        &mut s,
        "object.set_basic_shape",
        json!({ "id": star, "settings": { "points": 6, "depth": 0.3 }, "keep_regular": true }),
    );
    let (w, h) = shape_of(&s, star).size();
    let a6 = flatcraft_core::basic_shape::regular_aspect(BasicKind::Star, 6, 0.3);
    assert!((w / h - a6).abs() < 1e-9, "{w} x {h}");
    // Without it the height stays.
    run(
        &mut s,
        "object.set_basic_shape",
        json!({ "id": a, "settings": { "sides": 6 } }),
    );
    assert!((shape_of(&s, a).size().1 - 43.301).abs() < 0.01);
}

#[test]
fn object_scale_keeps_a_polygon_radius_at_most_the_largest() {
    let d = dirs();
    let mut s = session(&d);
    let hex = BasicShape::Polygon {
        width_mm: 50.0,
        height_mm: 57.735,
        sides: 6,
        corner_radius_mm: 0.0,
    };
    let max = hex.max_corner_radius().unwrap();
    let id = id_of(&add(
        &mut s,
        json!({ "kind": "polygon", "center_mm": [80, 80],
                "settings": { "width_mm": 50, "height_mm": 57.735, "corner_radius_mm": max } }),
    ));
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [id], "width_mm": 100, "keep_aspect": false }),
    );
    let shape = shape_of(&s, id);
    let BasicShape::Polygon {
        width_mm,
        corner_radius_mm,
        ..
    } = shape
    else {
        panic!("not a polygon");
    };
    assert!((width_mm - 100.0).abs() < 1e-6, "{width_mm}");
    let new_max = shape.max_corner_radius().unwrap();
    assert!(
        corner_radius_mm <= new_max + 1e-9,
        "{corner_radius_mm} > {new_max}"
    );
    assert!(corner_radius_mm > 0.0);
}

#[test]
fn reload_and_relink_refuse_a_shape() {
    let d = dirs();
    let mut s = session(&d);
    let id = rectangle(&mut s, 40.0, 20.0, 0.0);
    let file = d.out.path().join("square.svg");
    std::fs::write(&file, SQUARE).unwrap();
    let want = "Rectangle 1 is a shape drawn in FlatCraft. It has no file to reload or relink.";
    assert_eq!(
        refused(&mut s, "object.reload", json!({ "ids": [id] })),
        want
    );
    assert_eq!(
        refused(&mut s, "object.relink", json!({ "id": id, "path": file })),
        want
    );
    // In a group, it is passed by.
    let sq = import_svg(&mut s, "square", SQUARE);
    let g = run(&mut s, "object.group", json!({ "ids": [id, sq] }))["group_id"]
        .as_u64()
        .unwrap();
    run(&mut s, "object.reload", json!({ "ids": [g] }));
}

/// A shape made paths has the colour its SVG has, at once and not only
/// after the project was opened again.
#[test]
fn a_shape_made_paths_has_the_same_colour_before_and_after_a_save() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let id = run(
        &mut s,
        "object.add_basic_shape",
        json!({ "kind": "rectangle" }),
    )["id"]
        .as_u64()
        .unwrap();
    run(&mut s, "object.text_to_paths", json!({ "ids": [id] }));
    let colours = |s: &Session| -> Vec<Option<[u8; 3]>> {
        let o = s
            .doc()
            .document
            .get(flatcraft_core::document::ObjectId(id))
            .unwrap();
        o.geometry.iter().map(|p| p.color).collect()
    };
    let now = colours(&s);
    assert_eq!(now, [Some([0, 0, 0])]);
    let path = d.config.path().join("plain.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let mut s2 = common::session(&d);
    run(&mut s2, "project.open", json!({ "path": path }));
    assert_eq!(colours(&s2), now);
}
