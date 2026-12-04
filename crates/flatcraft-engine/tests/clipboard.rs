//! The object clipboard: `object.copy`, `object.cut` and the clipboard
//! field of `document.state`.

mod common;

use common::*;
use flatcraft_engine::session::{CommandError, Origin, Session};
use serde_json::{Value, json};

/// A `w` x `h` mm rectangle, placed with its top-left at (x, y).
fn rect(s: &mut Session, name: &str, x: f64, y: f64, w: f64, h: f64) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}"><path d="M 0 0 H {w} V {h} H 0 Z"/></svg>"#,
    );
    let id = import_svg(s, name, &svg);
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": y }),
    );
    id
}

fn state(s: &mut Session) -> Value {
    run(s, "document.state", json!({}))
}

/// Two rectangles, a = 10,10 20x10 and b = 40,10 10x10, both selected.
fn two(s: &mut Session) -> (u64, u64) {
    let a = rect(s, "a", 10.0, 10.0, 20.0, 10.0);
    let b = rect(s, "b", 40.0, 10.0, 10.0, 10.0);
    run(s, "object.select", json!({ "ids": [a, b] }));
    (a, b)
}

fn ids(v: &Value) -> Vec<u64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_u64().unwrap())
        .collect()
}

fn object_ids(s: &mut Session) -> Vec<u64> {
    state(s)["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["id"].as_u64().unwrap())
        .collect()
}

#[test]
fn copy_keeps_the_document_clean_and_fills_the_clipboard() {
    let d = dirs();
    let mut s = session(&d);
    two(&mut s);
    s.doc_mut().dirty = false;
    let steps_before = s.doc().undo.undo_len();
    let r = run(&mut s, "object.copy", json!({}));
    assert_eq!(r["count"], 2);
    assert_eq!(r["bounds_mm"]["x0"].as_f64().unwrap().round(), 10.0);
    assert_eq!(r["bounds_mm"]["x1"].as_f64().unwrap().round(), 50.0);
    let st = state(&mut s);
    assert_eq!(st["dirty"], false);
    assert_eq!(s.doc().undo.undo_len(), steps_before);
    assert_eq!(
        st["clipboard"],
        json!({ "count": 2, "from_doc_id": st["doc_id"] })
    );
    let info = s.clipboard_info().unwrap();
    assert_eq!(info.count, 2);
    assert_eq!(info.from_doc_id, s.doc().id());
}

#[test]
fn document_state_has_no_clipboard_before_a_copy() {
    let d = dirs();
    let mut s = session(&d);
    assert!(state(&mut s)["clipboard"].is_null());
    assert!(s.clipboard_info().is_none());
}

#[test]
fn copy_with_nothing_selected_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    two(&mut s);
    run(&mut s, "object.select", json!({ "ids": [] }));
    let e = s
        .execute("object.copy", json!({}), Origin::User)
        .expect_err("a copy of nothing");
    match e {
        CommandError::InvalidParams(t) => assert!(t.contains("nothing is selected"), "{t}"),
        e => panic!("{e:?}"),
    }
    assert!(state(&mut s)["clipboard"].is_null());
}

#[test]
fn a_new_copy_replaces_the_clipboard() {
    let d = dirs();
    let mut s = session(&d);
    let (a, _) = two(&mut s);
    run(&mut s, "object.copy", json!({}));
    let r = run(&mut s, "object.copy", json!({ "ids": [a] }));
    assert_eq!(r["count"], 1);
    assert_eq!(state(&mut s)["clipboard"]["count"], 1);
}

#[test]
fn cut_deletes_in_one_step_and_undo_brings_them_back() {
    let d = dirs();
    let mut s = session(&d);
    let (a, b) = two(&mut s);
    s.doc_mut().dirty = false;
    let steps_before = s.doc().undo.undo_len();
    let r = run(&mut s, "object.cut", json!({ "ids": [a] }));
    assert_eq!(ids(&r["deleted"]), vec![a]);
    assert_eq!(r["count"], 1);
    assert_eq!(r["bounds_mm"]["x0"].as_f64().unwrap().round(), 10.0);
    assert_eq!(s.doc().undo.undo_len(), steps_before + 1);
    let st = state(&mut s);
    assert_eq!(object_ids(&mut s), vec![b]);
    assert_eq!(ids(&st["selection"]), vec![b]);
    assert_eq!(st["clipboard"]["count"], 1);
    assert_eq!(st["dirty"], true);

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(object_ids(&mut s), vec![a, b]);
    assert_eq!(state(&mut s)["clipboard"]["count"], 1);
}

#[test]
fn copy_takes_a_whole_group_and_an_auto_arrange_group_by_its_frame() {
    let d = dirs();
    let mut s = session(&d);
    let (a, b) = two(&mut s);
    let g = run(&mut s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    let r = run(&mut s, "object.copy", json!({ "ids": [g] }));
    assert_eq!(r["count"], 2);
    run(&mut s, "object.ungroup", json!({ "ids": [g] }));

    let g2 = run(
        &mut s,
        "group.auto_arrange",
        json!({ "ids": [a, b], "frame": { "x": 0.0, "y": 0.0, "w": 120.0, "h": 80.0 } }),
    )["group_id"]
        .as_u64()
        .unwrap();
    let r = run(&mut s, "object.copy", json!({ "ids": [g2] }));
    assert_eq!(r["count"], 2);
    assert_eq!(
        r["bounds_mm"],
        json!({ "x0": 0.0, "y0": 0.0, "x1": 120.0, "y1": 80.0 })
    );
}

#[test]
fn cut_takes_a_whole_group_and_undo_brings_the_group_back() {
    let d = dirs();
    let mut s = session(&d);
    let (a, b) = two(&mut s);
    let g = run(&mut s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    let r = run(&mut s, "object.cut", json!({ "ids": [g] }));
    assert_eq!(r["count"], 2);
    assert_eq!(ids(&r["deleted"]), vec![a, b]);
    assert!(object_ids(&mut s).is_empty());
    run(&mut s, "edit.undo", json!({}));
    let st = state(&mut s);
    assert_eq!(object_ids(&mut s), vec![a, b]);
    assert_eq!(st["groups"][0]["id"], g);
}

#[test]
fn copy_of_a_lone_member_counts_only_that_member() {
    let d = dirs();
    let mut s = session(&d);
    let (a, b) = two(&mut s);
    run(&mut s, "object.group", json!({ "ids": [a, b] }));
    let r = run(&mut s, "object.copy", json!({ "ids": [b] }));
    assert_eq!(r["count"], 1);
    assert_eq!(r["bounds_mm"]["x0"].as_f64().unwrap().round(), 40.0);
}
