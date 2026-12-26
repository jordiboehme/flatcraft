//! Roll media: the width comes from the job, the length from the design.

use crate::common;

use common::*;
use flatcraft_engine::roll::{ROLL_FEED_OUT_MM, ROLL_MIN_LENGTH_MM, used_area};
use kurbo::Rect;
use serde_json::{Value, json};

/// A Cameo 2 session on its roll (`no-mat`).
fn roll_session(d: &Dirs) -> flatcraft_engine::Session {
    let mut s = session(d);
    run(&mut s, "job.set_media", json!({ "id": "no-mat" }));
    // Where Layout has it: these tests are about the area there.
    run(&mut s, "job.set_start_at_origin", json!({ "on": false }));
    s
}

/// A 20 mm square whose box is `x..x+20`, `y..y+20`.
fn square_at(s: &mut flatcraft_engine::Session, x: f64, y: f64) -> u64 {
    run(
        s,
        "object.add_basic_shape",
        json!({ "kind": "rectangle", "settings": { "width_mm": 20, "height_mm": 20 },
                "center_mm": [x + 10.0, y + 10.0] }),
    )["id"]
        .as_u64()
        .unwrap()
}

fn rect_of(v: &Value) -> Rect {
    let f = |k: &str| v[k].as_f64().unwrap();
    Rect::new(f("x0"), f("y0"), f("x1"), f("y1"))
}

/// The used area, as `document.state` reports it.
fn used(s: &mut flatcraft_engine::Session) -> Rect {
    rect_of(&run(s, "document.state", json!({}))["cutting_area_mm"])
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn used_area_is_the_design_plus_the_feed_out() {
    let limit = Rect::new(5.0, 5.0, 299.8, 2995.0);
    assert_eq!(ROLL_FEED_OUT_MM, 10.0);
    assert_eq!(ROLL_MIN_LENGTH_MM, 50.0);
    assert!(near(used_area(limit, Some(412.0)).y1, 422.0));
    assert!(near(used_area(limit, Some(2994.0)).y1, 2995.0));
    assert!(near(used_area(limit, None).y1, 55.0));
    assert!(near(used_area(limit, Some(1.0)).y1, 55.0));
    assert_eq!(used_area(limit, Some(412.0)).x1, 299.8);
}

#[test]
fn a_roll_job_plans_on_the_used_length() {
    let d = dirs();
    let mut s = roll_session(&d);
    square_at(&mut s, 100.0, 100.0);
    let a = used(&mut s);
    assert!(near(a.y1, 130.0), "{a:?}");
    assert!(near(a.x1, 304.8 - 5.0), "{a:?}");
    run(&mut s, "job.preview", json!({}));
    assert!(s.doc().last_job().is_some());
}

#[test]
fn the_roll_width_narrows_the_area() {
    let d = dirs();
    let mut s = roll_session(&d);
    s.doc_mut().document.job.roll_width_mm = Some(200.0);
    square_at(&mut s, 250.0, 20.0);
    assert!(near(used(&mut s).x1, 195.0));
    let r = run(&mut s, "job.preview", json!({}));
    assert_eq!(r["issues"][0]["code"], "outside_area", "{r}");
}

#[test]
fn an_object_far_down_a_roll_stays_inside() {
    let d = dirs();
    let mut s = roll_session(&d);
    square_at(&mut s, 50.0, 2000.0);
    assert!(near(used(&mut s).y1, 2030.0));
    let r = run(&mut s, "job.preview", json!({}));
    assert_eq!(r["ready"], true, "{r}");
}

#[test]
fn an_empty_roll_has_the_shortest_length() {
    let d = dirs();
    let mut s = roll_session(&d);
    let a = used(&mut s);
    assert!(near(a.y1 - a.y0, ROLL_MIN_LENGTH_MM), "{a:?}");
    // Placed without a position, a shape lands on the roll, centred on the
    // used length.
    let v = run(
        &mut s,
        "object.add_basic_shape",
        json!({ "kind": "rectangle", "settings": { "width_mm": 20, "height_mm": 20 } }),
    );
    let b = rect_of(&v["bounds_mm"]);
    assert!(b.y0 >= 5.0 && b.y1 <= 2995.0 && b.x1 <= 299.8, "{b:?}");
    assert!(
        b.y0 < 100.0,
        "centred on the used length, not the whole roll: {b:?}"
    );
}

#[test]
fn a_wide_roll_width_is_clamped_after_a_machine_change() {
    let d = dirs();
    let mut s = roll_session(&d);
    s.doc_mut().document.job.roll_width_mm = Some(1000.0);
    square_at(&mut s, 250.0, 20.0);
    assert!(near(used(&mut s).x1, 304.8 - 5.0));
    let r = run(&mut s, "job.preview", json!({}));
    assert_eq!(r["ready"], true, "{r}");
}

/// The text of a refusal of `id`.
fn refused(s: &mut flatcraft_engine::Session, id: &str, params: Value) -> String {
    match s.execute(id, params, flatcraft_engine::Origin::User) {
        Ok(v) => panic!("{id} was not refused: {v}"),
        Err(flatcraft_engine::CommandError::Refused(why)) => why,
        Err(e) => panic!("{id}: not a refusal: {e:?}"),
    }
}

#[test]
fn set_roll_width_changes_the_area() {
    let d = dirs();
    let mut s = roll_session(&d);
    let r = run(&mut s, "job.set_roll_width", json!({ "width_mm": 210 }));
    assert_eq!(r["width_mm"], 210.0, "{r}");
    assert_eq!(r["max_width_mm"], 304.8, "{r}");
    assert!(near(rect_of(&r["cutting_area_mm"]).x1, 205.0), "{r}");
    assert_eq!(s.doc().document.job.roll_width_mm, Some(210.0));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc().document.job.roll_width_mm, None);
    run(&mut s, "job.set_roll_width", json!({ "width_mm": 210 }));
    let r = run(&mut s, "job.set_roll_width", json!({ "width_mm": null }));
    assert_eq!(r["width_mm"], 304.8, "{r}");
    assert_eq!(s.doc().document.job.roll_width_mm, None);
}

#[test]
fn set_roll_width_refuses_too_wide_and_too_narrow() {
    let d = dirs();
    let mut s = roll_session(&d);
    let why = refused(&mut s, "job.set_roll_width", json!({ "width_mm": 400 }));
    assert_eq!(why, "This machine takes rolls up to 304.8 mm.");
    let why = refused(&mut s, "job.set_roll_width", json!({ "width_mm": 5 }));
    assert_eq!(why, "A roll is at least 10 mm wide.");
    assert_eq!(s.doc().document.job.roll_width_mm, None);
}

#[test]
fn set_roll_width_on_a_mat_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    run(&mut s, "job.set_media", json!({ "id": "mat-12x12" }));
    let why = refused(&mut s, "job.set_roll_width", json!({ "width_mm": 200 }));
    assert_eq!(
        why,
        "The mat is not a roll. Pick the Roll first (job.set_media)."
    );
    assert_eq!(s.doc().document.job.roll_width_mm, None);
}

#[test]
fn document_state_shows_the_roll() {
    let d = dirs();
    let mut s = roll_session(&d);
    square_at(&mut s, 10.0, 100.0);
    let st = run(&mut s, "document.state", json!({}));
    assert_eq!(st["mat"]["kind"], "roll", "{st}");
    let used = rect_of(&st["cutting_area_mm"]);
    let roll = &st["mat"]["roll"];
    assert!(
        near(roll["used_length_mm"].as_f64().unwrap(), used.y1),
        "{st}"
    );
    assert_eq!(roll["max_width_mm"], 304.8, "{st}");
    assert_eq!(roll["width_mm"], 304.8, "{st}");
    assert_eq!(roll["longest_feed_mm"], 3000.0, "{st}");
    assert!(near(rect_of(&st["limit_area_mm"]).y1, 2995.0), "{st}");
    // On a mat both areas are the same and there is no roll.
    run(&mut s, "job.set_media", json!({ "id": "mat-12x12" }));
    let st = run(&mut s, "document.state", json!({}));
    assert_eq!(st["mat"]["kind"], "mat");
    assert!(st["mat"].get("roll").is_none(), "{st}");
    assert_eq!(st["cutting_area_mm"], st["limit_area_mm"]);
}

// ---------------------------------------------------------------- review fixes

#[test]
fn a_hidden_object_below_the_design_is_not_outside() {
    let d = dirs();
    let mut s = roll_session(&d);
    square_at(&mut s, 50.0, 100.0);
    let low = square_at(&mut s, 50.0, 400.0);
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [low], "visible": false }),
    );
    let r = run(&mut s, "document.check", json!({}));
    let outside = r["issues"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["code"] == "outside_area");
    assert!(!outside, "{r}");
}

#[test]
fn a_tall_new_shape_starts_inside_an_empty_roll() {
    let d = dirs();
    let mut s = roll_session(&d);
    let v = run(
        &mut s,
        "object.add_basic_shape",
        json!({ "kind": "rectangle", "settings": { "width_mm": 30, "height_mm": 120 } }),
    );
    let b = rect_of(&v["bounds_mm"]);
    assert!(b.y0 >= 5.0 - 1e-6, "{b:?}");
}

#[test]
fn a_weed_box_margin_lengthens_the_roll() {
    let d = dirs();
    let mut s = roll_session(&d);
    square_at(&mut s, 50.0, 100.0);
    run(
        &mut s,
        "job.set_weeding",
        json!({ "box": true, "margin_mm": 30.0 }),
    );
    assert!(
        near(used(&mut s).y1, 120.0 + 30.0 + 10.0),
        "{:?}",
        used(&mut s)
    );
}

#[test]
fn the_preview_image_is_as_long_as_the_used_roll() {
    let d = dirs();
    let mut s = roll_session(&d);
    // A turned ellipse: the box of its turned frame reaches lower than
    // what is cut, so a loose rule makes the image longer than the roll.
    run(
        &mut s,
        "object.add_basic_shape",
        json!({ "kind": "ellipse", "settings": { "width_mm": 80, "height_mm": 20 },
                "center_mm": [150, 300], "rotation_deg": 45 }),
    );
    let used = used(&mut s);
    let png = flatcraft_engine::preview::render_png(
        &s,
        flatcraft_engine::preview::PreviewKind::Canvas,
        2000,
    )
    .unwrap();
    let img = image::load_from_memory(&png).unwrap();
    // The roll keeps its 5 mm inset, the image's long side is 2000 px.
    let height_mm = used.y1 + 5.0;
    let want_w = (304.8 * 2000.0 / height_mm).round() as u32;
    assert_eq!(img.height(), 2000);
    assert_eq!(img.width(), want_w, "used {used:?}");
}
