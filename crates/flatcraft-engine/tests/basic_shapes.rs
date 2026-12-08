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
    let mut doc = Document::new(JobSettings::single("cameo2", "cardstock", "a4"));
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

mod common;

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
