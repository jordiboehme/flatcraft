//! Roll media: the width comes from the job, the length from the design.

mod common;

use common::*;
use flatcraft_engine::roll::{ROLL_FEED_OUT_MM, ROLL_MIN_LENGTH_MM, used_area};
use kurbo::Rect;
use serde_json::{Value, json};

/// A Cameo 2 session on its roll (`no-mat`).
fn roll_session(d: &Dirs) -> flatcraft_engine::Session {
    let mut s = session(d);
    run(&mut s, "job.set_media", json!({ "id": "no-mat" }));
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
