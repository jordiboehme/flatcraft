//! Shape edits on the cut: hidden shapes are not cut, exported or weeded,
//! and the report says when shapes cross after edits (`shapes_cross`) and
//! when shapes are hidden (`shapes_hidden`).

use crate::common;

use common::{DONKEY, cut_points, dirs, import_svg, move_in, run, session, weed_paths};
use flatcraft_core::document::ObjectId;
use flatcraft_engine::export;
use flatcraft_engine::job::JobInput;
use flatcraft_engine::session::Session;
use kurbo::{Point, Rect};
use serde_json::{Value, json};

/// The donkey without its island (the path 10..20 x 10..20).
fn donkey_without_island() -> String {
    DONKEY.replace("<path d=\"M10 10H20V20H10Z\" fill=\"#000\"/>\n", "")
}

/// The box `local` of object `id` placed on the mat.
fn placed_box(s: &Session, id: u64, local: Rect) -> Rect {
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    o.transform
        .affine(o.local_bounds)
        .transform_rect_bbox(local)
}

/// The issues of `document.check` with the code `code`.
fn issues(s: &mut Session, code: &str) -> Vec<Value> {
    run(s, "document.check", json!({}))["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["code"] == code)
        .cloned()
        .collect()
}

/// Every point the export draws.
fn export_points(s: &Session) -> Vec<Point> {
    let input = JobInput::of(s).unwrap();
    export::collect(&input, None, false)
        .unwrap()
        .objects
        .iter()
        .flat_map(|o| o.shapes.iter())
        .flat_map(|sh| sh.points.iter().copied())
        .collect()
}

fn weeding_on(s: &mut Session) {
    run(
        s,
        "job.set_weeding",
        json!({ "box": true, "margin_mm": 4, "lines": "both", "spacing_mm": 10 }),
    );
}

#[test]
fn hidden_shapes_are_not_cut_exported_or_weeded() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    // Around the island, clear of the window hole's lines at 5 and 25.
    let island = placed_box(&s, id, Rect::new(9.0, 9.0, 21.0, 21.0));
    assert!(cut_points(&s).iter().any(|p| island.contains(*p)));
    assert!(export_points(&s).iter().any(|p| island.contains(*p)));

    run(
        &mut s,
        "shape.hide",
        json!({ "id": id, "shapes": [{ "shape": 2 }] }),
    );
    assert_eq!(placed_box(&s, id, Rect::new(9.0, 9.0, 21.0, 21.0)), island);
    let cut = cut_points(&s);
    assert!(!cut.is_empty());
    assert!(
        !cut.iter().any(|p| island.contains(*p)),
        "the island is cut"
    );
    let exported = export_points(&s);
    assert!(!exported.is_empty());
    assert!(
        !exported.iter().any(|p| island.contains(*p)),
        "the island is exported"
    );

    move_in(&mut s, id);
    weeding_on(&mut s);
    let hidden = weed_paths(&s);
    assert!(!hidden.is_empty());
    let d2 = dirs();
    let mut plain = session(&d2);
    let other = import_svg(&mut plain, "donkey", &donkey_without_island());
    move_in(&mut plain, other);
    weeding_on(&mut plain);
    assert_eq!(
        placed_box(&plain, other, Rect::new(0.0, 0.0, 80.0, 50.0)),
        placed_box(&s, id, Rect::new(0.0, 0.0, 80.0, 50.0)),
        "both donkeys lie in the same place"
    );
    let want = weed_paths(&plain);
    assert_eq!(hidden.len(), want.len());
    for (a, b) in hidden.iter().zip(&want) {
        assert_eq!(a.len(), b.len());
        for (p, q) in a.iter().zip(b) {
            assert!(p.distance(*q) < 1e-6, "{p:?} != {q:?}");
        }
    }
}

#[test]
fn shapes_cross_says_a_hole_moved_out_and_not_the_base() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    assert!(issues(&mut s, "shapes_cross").is_empty());

    // The belly moves down out of the body, clear of its bottom edge.
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 2 }], "dy_mm": 12 }),
    );
    let found = issues(&mut s, "shapes_cross");
    assert_eq!(found.len(), 1, "{found:?}");
    let i = &found[0];
    assert_eq!(i["severity"], "warning");
    assert_eq!(i["object_ids"], json!([id]));
    assert_eq!(i["message"], "Shapes of 'donkey' cross after your edits.");
    assert_eq!(
        i["hint"],
        "Where lines cross, the blade cuts both and the bits in between come out as extra pieces. A hole moved out of its shape comes out as a piece. Move the shape back, or reset it."
    );
    let fix = &i["fixes"][0];
    assert_eq!(fix["label"], "Reset these shapes");
    assert_eq!(fix["command"], "shape.reset");
    assert_eq!(
        fix["args"],
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 2 }] })
    );

    run(
        &mut s,
        fix["command"].as_str().unwrap(),
        fix["args"].clone(),
    );
    assert!(issues(&mut s, "shapes_cross").is_empty());
    assert!(s.doc().document.get(ObjectId(id)).unwrap().shapes.is_none());
}

#[test]
fn shapes_cross_names_the_moved_shape_whose_lines_cross() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    // The island moves right by 10 mm: it crosses the window's right edge.
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 2 }], "dx_mm": 10 }),
    );
    let found = issues(&mut s, "shapes_cross");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(
        found[0]["fixes"][0]["args"],
        json!({ "id": id, "shapes": [{ "shape": 2 }] })
    );
    // A move that stays inside the window crosses nothing.
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 2 }], "dx_mm": -8 }),
    );
    assert!(issues(&mut s, "shapes_cross").is_empty());
}

#[test]
fn an_island_moved_from_one_hole_into_another_does_not_cross() {
    // A body with two holes side by side; an island in the left hole.
    const TWO_HOLES: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="60mm" viewBox="0 0 100 60">
<path d="M0 0H80V50H0Z" fill="#000"/>
<path d="M5 5H25V25H5Z" fill="#000"/>
<path d="M10 10H20V20H10Z" fill="#000"/>
<path d="M40 5H60V25H40Z" fill="#000"/>
</svg>"##;
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "plate", TWO_HOLES);
    let shapes = run(&mut s, "object.shapes", json!({ "id": id }));
    assert_eq!(shapes["shapes"].as_array().unwrap().len(), 2, "{shapes}");
    assert!(issues(&mut s, "shapes_cross").is_empty());

    // Into the right hole: still an island in a hole, nothing crosses.
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 2 }], "dx_mm": 35 }),
    );
    assert!(issues(&mut s, "shapes_cross").is_empty());

    // Down into the solid between the holes and the bottom edge: it lies
    // in the body's solid now, so it is reported.
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 2 }], "dx_mm": -35, "dy_mm": 25 }),
    );
    let found = issues(&mut s, "shapes_cross");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(
        found[0]["fixes"][0]["args"],
        json!({ "id": id, "shapes": [{ "shape": 2 }] })
    );
}

#[test]
fn a_shape_with_a_hole_moved_into_another_shapes_hole_does_not_cross() {
    // A frame (shape 1, its window hole 1) and apart from it a small
    // square with a hole of its own (shape 2, hole 1).
    const FRAME_AND_O: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="60mm" viewBox="0 0 100 60">
<path d="M0 0H50V50H0Z" fill="#000"/>
<path d="M5 5H45V45H5Z" fill="#000"/>
<path d="M60 10H70V20H60Z" fill="#000"/>
<path d="M63 13H67V17H63Z" fill="#000"/>
</svg>"##;
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "frame", FRAME_AND_O);
    let shapes = run(&mut s, "object.shapes", json!({ "id": id }));
    assert_eq!(shapes["shapes"].as_array().unwrap().len(), 2, "{shapes}");
    assert_eq!(shapes["shapes"][1]["holes"].as_array().unwrap().len(), 1);
    assert!(issues(&mut s, "shapes_cross").is_empty());

    // Dropped into the frame's window with its hole: an island with a
    // hole, nothing crosses.
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 2 }], "dx_mm": -40, "dy_mm": 10 }),
    );
    assert!(issues(&mut s, "shapes_cross").is_empty());
}

#[test]
fn shapes_that_crossed_in_the_file_are_not_reported() {
    // Two squares that overlap in the file, and one apart.
    const OVERLAP: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="60mm" viewBox="0 0 100 60">
<path d="M0 0H20V20H0Z" fill="#000"/>
<path d="M30 30H10V10H30Z" fill="#000"/>
<path d="M50 0H60V10H50Z" fill="#000"/>
</svg>"##;
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "squares", OVERLAP);
    assert!(issues(&mut s, "shapes_cross").is_empty());
    // Moving the square apart keeps it apart.
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 3 }], "dy_mm": 5 }),
    );
    assert!(issues(&mut s, "shapes_cross").is_empty());
    // The other two still cross after a move, as they did in the file.
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 2 }], "dx_mm": 1 }),
    );
    assert!(issues(&mut s, "shapes_cross").is_empty());
    // Moved clear of each other and back over the far square, the lines
    // of shapes 2 and 3 cross where the file's did not.
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 2 }], "dx_mm": 25 }),
    );
    let found = issues(&mut s, "shapes_cross");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(
        found[0]["fixes"][0]["args"],
        json!({ "id": id, "shapes": [{ "shape": 2 }, { "shape": 3 }] })
    );
}

#[test]
fn shapes_hidden_counts_and_its_fix_shows_them() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    assert!(issues(&mut s, "shapes_hidden").is_empty());

    run(
        &mut s,
        "shape.hide",
        json!({ "id": id, "shapes": [{ "shape": 3 }] }),
    );
    let found = issues(&mut s, "shapes_hidden");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["message"], "1 shape of 'donkey' is hidden.");

    run(
        &mut s,
        "shape.hide",
        json!({ "id": id, "shapes": [{ "shape": 2 }, { "shape": 3 }] }),
    );
    let found = issues(&mut s, "shapes_hidden");
    assert_eq!(found.len(), 1, "{found:?}");
    let i = &found[0];
    assert_eq!(i["severity"], "info");
    assert_eq!(i["object_ids"], json!([id]));
    assert_eq!(i["message"], "2 shapes of 'donkey' are hidden.");
    assert_eq!(
        i["hint"],
        "Hidden shapes are not cut. Show them again if you need them."
    );
    let fix = &i["fixes"][0];
    assert_eq!(fix["label"], "Show them");
    assert_eq!(fix["command"], "shape.show");
    assert_eq!(fix["args"], json!({ "id": id }));
    assert!(issues(&mut s, "shapes_cross").is_empty());

    run(
        &mut s,
        fix["command"].as_str().unwrap(),
        fix["args"].clone(),
    );
    assert!(issues(&mut s, "shapes_hidden").is_empty());
}

#[test]
fn the_job_input_knows_hidden_and_crossing_shapes() {
    use flatcraft_core::shapes::ShapeRef;
    use flatcraft_engine::job::ShapeFacts;
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let facts = |s: &Session| {
        JobInput::of(s)
            .unwrap()
            .objects
            .iter()
            .find(|o| o.id == ObjectId(id))
            .unwrap()
            .shapes
            .clone()
    };
    assert_eq!(facts(&s), None);
    run(
        &mut s,
        "shape.hide",
        json!({ "id": id, "shapes": [{ "shape": 3 }] }),
    );
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 2 }], "dy_mm": 12 }),
    );
    assert_eq!(
        facts(&s),
        Some(ShapeFacts {
            hidden: 1,
            crossing: vec![ShapeRef {
                shape: 1,
                hole: Some(2)
            }],
        })
    );
}

#[test]
fn an_island_moved_into_the_body_is_reported() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    // The island leaves the window and lands at 40..50 x 10..20, in the
    // solid body: no line crosses, but the cut takes a piece out.
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 2 }], "dx_mm": 30 }),
    );
    let found = issues(&mut s, "shapes_cross");
    assert_eq!(found.len(), 1, "{found:?}");
    let fix = &found[0]["fixes"][0];
    assert_eq!(fix["args"], json!({ "id": id, "shapes": [{ "shape": 2 }] }));
    run(
        &mut s,
        fix["command"].as_str().unwrap(),
        fix["args"].clone(),
    );
    assert!(issues(&mut s, "shapes_cross").is_empty());
}

#[test]
fn a_hole_moved_into_another_shape_is_reported() {
    // A body 0..60 x 0..40 with a small hole (shape 1 hole 1) and a big
    // hole (shape 1 hole 2) holding an island (shape 2).
    const NEST: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="60mm" viewBox="0 0 100 60">
<path d="M0 0H60V40H0Z" fill="#000"/>
<path d="M5 5H10V10H5Z" fill="#000"/>
<path d="M20 5H55V35H20Z" fill="#000"/>
<path d="M25 10H50V30H25Z" fill="#000"/>
</svg>"##;
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "nest", NEST);
    assert!(issues(&mut s, "shapes_cross").is_empty());
    // The small hole moves into the island: still in its own body, but now
    // in another outer ring too, and no line crosses.
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 1 }], "dx_mm": 25, "dy_mm": 10 }),
    );
    let found = issues(&mut s, "shapes_cross");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(
        found[0]["fixes"][0]["args"],
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 1 }] })
    );
}

#[test]
fn a_moved_holder_is_named_for_what_follows_it() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    // The window moves down to 40..60: it and the island in it (45..55)
    // cross the body's bottom edge. The window's edit does it.
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 1 }], "dy_mm": 35 }),
    );
    let found = issues(&mut s, "shapes_cross");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(
        found[0]["fixes"][0]["args"],
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 1 }] })
    );
}

#[test]
fn a_hole_hidden_with_its_shape_counts_once() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    run(
        &mut s,
        "shape.hide",
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 2 }] }),
    );
    run(
        &mut s,
        "shape.hide",
        json!({ "id": id, "shapes": [{ "shape": 1 }] }),
    );
    let found = issues(&mut s, "shapes_hidden");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["message"], "1 shape of 'donkey' is hidden.");
}
