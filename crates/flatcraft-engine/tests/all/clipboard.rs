//! The object clipboard: `object.copy`, `object.cut` and the clipboard
//! field of `document.state`.

use crate::common;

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

// ---------------------------------------------------------------- paste

const NOTHING: &str = "Nothing to paste yet. Copy or cut objects first.";

fn paste(s: &mut Session, params: Value) -> Value {
    run(s, "object.paste", params)
}

fn refusal(s: &mut Session, params: Value) -> CommandError {
    s.execute("object.paste", params, Origin::User)
        .expect_err("a paste that is refused")
}

/// The object `id` of `document.state`.
fn object(s: &mut Session, id: u64) -> Value {
    state(s)["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == id)
        .unwrap_or_else(|| panic!("no object {id}"))
        .clone()
}

fn centre(s: &mut Session, id: u64) -> [f64; 2] {
    let c = &object(s, id)["transform"]["center_mm"];
    [c[0].as_f64().unwrap(), c[1].as_f64().unwrap()]
}

fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6
}

/// The one new object of a paste reply.
fn pasted(r: &Value) -> u64 {
    let objects = ids(&r["objects"]);
    assert_eq!(objects.len(), 1, "{r}");
    objects[0]
}

/// The group `id` of `document.state`.
fn group_of(s: &mut Session, id: u64) -> Value {
    state(s)["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["id"] == id)
        .unwrap_or_else(|| panic!("no group {id}"))
        .clone()
}

/// The Auto-arrange frame of group `id` as a rect.
fn frame(s: &mut Session, id: u64) -> kurbo::Rect {
    let f = &group_of(s, id)["auto_arrange"]["frame"];
    let n = |k: &str| f[k].as_f64().unwrap();
    kurbo::Rect::from_origin_size((n("x"), n("y")), (n("w"), n("h")))
}

fn bounds(s: &mut Session, id: u64) -> kurbo::Rect {
    let b = &object(s, id)["bounds_mm"];
    let n = |k: &str| b[k].as_f64().unwrap();
    kurbo::Rect::new(n("x0"), n("y0"), n("x1"), n("y1"))
}

fn inside(inner: kurbo::Rect, outer: kurbo::Rect) -> bool {
    inner.x0 >= outer.x0 - 1e-6
        && inner.y0 >= outer.y0 - 1e-6
        && inner.x1 <= outer.x1 + 1e-6
        && inner.y1 <= outer.y1 + 1e-6
}

fn auto_group(s: &mut Session, ids: &[u64], x: f64, y: f64, w: f64, h: f64) -> u64 {
    run(
        s,
        "group.auto_arrange",
        json!({ "ids": ids, "frame": { "x": x, "y": y, "w": w, "h": h } }),
    )["group_id"]
        .as_u64()
        .unwrap()
}

#[test]
fn paste_with_an_empty_clipboard_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    match refusal(&mut s, json!({})) {
        CommandError::Refused(t) => assert_eq!(t, NOTHING),
        e => panic!("{e:?}"),
    }
    assert_eq!(flatcraft_engine::clipboard::NOTHING_TO_PASTE, NOTHING);
    assert_eq!(object_ids(&mut s).len(), 1);
}

#[test]
fn copy_then_paste_steps_aside() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    let c = centre(&mut s, a);
    run(&mut s, "object.copy", json!({ "ids": [a] }));
    let r = paste(&mut s, json!({}));
    assert_eq!(r["placed"], "offset");
    let n = pasted(&r);
    assert_ne!(n, a);
    assert!(near(centre(&mut s, n), [c[0] + 10.0, c[1] + 10.0]));
    assert_eq!(ids(&r["ids"]), vec![n]);
}

#[test]
fn each_further_paste_steps_once_more() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    let c = centre(&mut s, a);
    run(&mut s, "object.copy", json!({ "ids": [a] }));
    paste(&mut s, json!({}));
    let r = paste(&mut s, json!({}));
    assert_eq!(r["placed"], "offset");
    let n = pasted(&r);
    assert!(near(centre(&mut s, n), [c[0] + 20.0, c[1] + 20.0]));
}

#[test]
fn cut_then_paste_twice_never_stacks() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    let c = centre(&mut s, a);
    run(&mut s, "object.cut", json!({ "ids": [a] }));
    let r = paste(&mut s, json!({}));
    assert_eq!(r["placed"], "same");
    assert!(near(centre(&mut s, pasted(&r)), c));
    let r = paste(&mut s, json!({}));
    assert_eq!(r["placed"], "offset");
    assert!(near(centre(&mut s, pasted(&r)), [c[0] + 10.0, c[1] + 10.0]));
}

#[test]
fn paste_in_place_lands_on_the_originals() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    let c = centre(&mut s, a);
    run(&mut s, "object.copy", json!({ "ids": [a] }));
    let r = paste(&mut s, json!({ "in_place": true }));
    assert_eq!(r["placed"], "same");
    let n = pasted(&r);
    assert_eq!(object_ids(&mut s), vec![a, n]);
    assert!(near(centre(&mut s, a), c));
    assert!(near(centre(&mut s, n), c));
}

#[test]
fn paste_here_puts_the_top_left_at_the_point() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    run(&mut s, "object.copy", json!({ "ids": [a] }));
    let r = paste(&mut s, json!({ "at_mm": [100.0, 50.0] }));
    assert_eq!(r["placed"], "at");
    assert!(
        (r["bounds_mm"]["x0"].as_f64().unwrap() - 100.0).abs() < 1e-6,
        "{r}"
    );
    assert!(
        (r["bounds_mm"]["y0"].as_f64().unwrap() - 50.0).abs() < 1e-6,
        "{r}"
    );
    let b = bounds(&mut s, pasted(&r));
    assert!(
        (b.x0 - 100.0).abs() < 1e-6 && (b.y0 - 50.0).abs() < 1e-6,
        "{b:?}"
    );
}

#[test]
fn anchor_centre_puts_the_centre_of_the_block_at_the_point() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    run(&mut s, "object.copy", json!({ "ids": [a] }));
    let r = paste(
        &mut s,
        json!({ "at_mm": [100.0, 50.0], "anchor": "centre" }),
    );
    assert_eq!(r["placed"], "at");
    let b = bounds(&mut s, pasted(&r));
    assert!(
        (b.x0 - 90.0).abs() < 1e-6 && (b.y0 - 45.0).abs() < 1e-6,
        "{b:?}"
    );
}

#[test]
fn in_place_and_at_mm_together_are_refused() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    run(&mut s, "object.copy", json!({ "ids": [a] }));
    match refusal(&mut s, json!({ "in_place": true, "at_mm": [1.0, 2.0] })) {
        CommandError::InvalidParams(_) => {}
        e => panic!("{e:?}"),
    }
    assert_eq!(object_ids(&mut s), vec![a]);
}

#[test]
fn paste_into_another_tab_lands_where_they_were() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    let c = centre(&mut s, a);
    let doc_a = s.doc().id();
    run(&mut s, "object.copy", json!({ "ids": [a] }));
    s.doc_mut().dirty = false;
    run(&mut s, "document.new", json!({}));
    assert_ne!(s.doc().id(), doc_a);
    let r = paste(&mut s, json!({}));
    assert_eq!(r["placed"], "same");
    assert!(near(centre(&mut s, pasted(&r)), c));
    assert_eq!(state(&mut s)["dirty"], true);
    let r = paste(&mut s, json!({}));
    assert_eq!(r["placed"], "offset");
    run(&mut s, "document.switch", json!({ "doc_id": doc_a }));
    assert_eq!(object_ids(&mut s), vec![a]);
    assert_eq!(state(&mut s)["dirty"], false);
}

#[test]
fn paste_selects_the_new_objects_in_one_undo_step() {
    let d = dirs();
    let mut s = session(&d);
    let (a, b) = two(&mut s);
    run(&mut s, "object.copy", json!({ "ids": [a, b] }));
    let steps_before = s.doc().undo.undo_len();
    let r = paste(&mut s, json!({}));
    let mut new = ids(&r["objects"]);
    new.sort_unstable();
    assert_eq!(new.len(), 2);
    let mut selection = ids(&state(&mut s)["selection"]);
    selection.sort_unstable();
    assert_eq!(selection, new);
    assert_eq!(s.doc().undo.undo_len(), steps_before + 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(object_ids(&mut s), vec![a, b]);
    assert_eq!(state(&mut s)["clipboard"]["count"], 2);
}

#[test]
fn pasting_a_group_makes_a_new_group_with_new_ids() {
    let d = dirs();
    let mut s = session(&d);
    let (a, b) = two(&mut s);
    let g = run(&mut s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    run(&mut s, "object.copy", json!({ "ids": [g] }));
    let r = paste(&mut s, json!({}));
    let units = ids(&r["ids"]);
    assert_eq!(units.len(), 1);
    let g2 = units[0];
    assert_ne!(g2, g);
    assert_eq!(state(&mut s)["groups"].as_array().unwrap().len(), 2);
    let members = ids(&group_of(&mut s, g2)["objects"]);
    assert_eq!(members.len(), 2);
    for m in &members {
        assert!(![a, b].contains(m), "{members:?}");
        assert_eq!(object(&mut s, *m)["group"], g2);
    }
    let mut objects = ids(&r["objects"]);
    objects.sort_unstable();
    assert_eq!(objects, members);
}

#[test]
fn a_pasted_auto_arrange_group_brings_its_frame() {
    let d = dirs();
    let mut s = session(&d);
    let (a, b) = two(&mut s);
    let g = auto_group(&mut s, &[a, b], 0.0, 0.0, 60.0, 40.0);
    run(&mut s, "object.copy", json!({ "ids": [g] }));
    run(&mut s, "document.new", json!({}));
    let r = paste(&mut s, json!({}));
    assert_eq!(r["placed"], "same");
    let g2 = ids(&r["ids"])[0];
    let f = frame(&mut s, g2);
    assert_eq!(f, kurbo::Rect::new(0.0, 0.0, 60.0, 40.0));
    for m in ids(&group_of(&mut s, g2)["objects"]) {
        assert!(inside(bounds(&mut s, m), f), "{m}");
    }
}

#[test]
fn a_copied_auto_arrange_group_pastes_onto_free_mat() {
    let d = dirs();
    let mut s = session(&d);
    let (a, b) = two(&mut s);
    let g = auto_group(&mut s, &[a, b], 0.0, 0.0, 60.0, 40.0);
    let original = frame(&mut s, g);
    run(&mut s, "object.copy", json!({ "ids": [g] }));
    let r = paste(&mut s, json!({}));
    assert_eq!(r["placed"], "offset");
    let g2 = ids(&r["ids"])[0];
    let f = frame(&mut s, g2);
    assert!(
        f.intersect(original).area() <= 0.0,
        "{f:?} overlaps {original:?}"
    );
    let auto = group_of(&mut s, g2)["auto_arrange"].clone();
    assert!(
        auto["overflow"].as_array().is_none_or(Vec::is_empty),
        "{auto}"
    );
    let first = group_of(&mut s, g)["auto_arrange"].clone();
    assert!(
        first["overflow"].as_array().is_none_or(Vec::is_empty),
        "{first}"
    );
}

#[test]
fn paste_into_a_group_joins_it() {
    let d = dirs();
    let mut s = session(&d);
    let (a, b) = two(&mut s);
    let c3 = rect(&mut s, "c", 70.0, 10.0, 10.0, 10.0);
    let g = run(&mut s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    run(&mut s, "object.copy", json!({ "ids": [c3] }));
    let r = paste(&mut s, json!({ "group_id": g }));
    assert_eq!(object(&mut s, pasted(&r))["group"], g);
}

#[test]
fn paste_into_an_auto_arrange_group_lets_it_arrange() {
    let d = dirs();
    let mut s = session(&d);
    let (a, b) = two(&mut s);
    let c3 = rect(&mut s, "c", 150.0, 150.0, 10.0, 10.0);
    let g = auto_group(&mut s, &[a, b], 0.0, 0.0, 100.0, 60.0);
    run(&mut s, "object.copy", json!({ "ids": [c3] }));
    let r = paste(&mut s, json!({ "group_id": g }));
    let n = pasted(&r);
    let grp = group_of(&mut s, g);
    assert!(ids(&grp["objects"]).contains(&n), "{grp}");
    let f = frame(&mut s, g);
    let overflow = grp["auto_arrange"]["overflow"]
        .as_array()
        .map(|_| ids(&grp["auto_arrange"]["overflow"]))
        .unwrap_or_default();
    assert!(inside(bounds(&mut s, n), f) || overflow.contains(&n));
}

#[test]
fn an_auto_arrange_group_never_pastes_into_another() {
    let d = dirs();
    let mut s = session(&d);
    let (a, b) = two(&mut s);
    let c3 = rect(&mut s, "c", 10.0, 100.0, 10.0, 10.0);
    let d3 = rect(&mut s, "d", 30.0, 100.0, 10.0, 10.0);
    let auto1 = auto_group(&mut s, &[a, b], 0.0, 0.0, 60.0, 40.0);
    let auto2 = auto_group(&mut s, &[c3, d3], 0.0, 90.0, 60.0, 40.0);
    run(&mut s, "object.copy", json!({ "ids": [auto1] }));
    let before = state(&mut s);
    match refusal(&mut s, json!({ "group_id": auto2 })) {
        CommandError::Refused(t) => assert_eq!(t, flatcraft_engine::auto_group::NO_NESTING),
        e => panic!("{e:?}"),
    }
    assert_eq!(state(&mut s), before);
}

#[test]
fn a_lone_member_is_pasted_at_the_top_level() {
    let d = dirs();
    let mut s = session(&d);
    let (a, b) = two(&mut s);
    run(&mut s, "object.group", json!({ "ids": [a, b] }));
    run(&mut s, "object.copy", json!({ "ids": [a] }));
    let r = paste(&mut s, json!({}));
    assert!(object(&mut s, pasted(&r))["group"].is_null());
}

#[test]
fn a_later_edit_leaves_the_clipboard_unchanged() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    let c = centre(&mut s, a);
    run(&mut s, "object.copy", json!({ "ids": [a] }));
    run(&mut s, "object.move", json!({ "ids": [a], "dx_mm": 50.0 }));
    run(&mut s, "object.scale", json!({ "ids": [a], "factor": 2.0 }));
    let r = paste(&mut s, json!({ "in_place": true }));
    let n = pasted(&r);
    assert!(near(centre(&mut s, n), c));
    let b = bounds(&mut s, n);
    assert!((b.width() - 20.0).abs() < 1e-3, "{b:?}");
}

#[test]
fn paste_after_undo_steps_aside_again() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    let c = centre(&mut s, a);
    run(&mut s, "object.copy", json!({ "ids": [a] }));
    paste(&mut s, json!({}));
    run(&mut s, "edit.undo", json!({}));
    let r = paste(&mut s, json!({}));
    assert_eq!(r["placed"], "offset");
    assert!(near(centre(&mut s, pasted(&r)), [c[0] + 10.0, c[1] + 10.0]));
}

#[test]
fn paste_after_the_original_moved_lands_where_it_was() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    let c = centre(&mut s, a);
    run(&mut s, "object.copy", json!({ "ids": [a] }));
    run(&mut s, "object.move", json!({ "ids": [a], "dx_mm": 50.0 }));
    let r = paste(&mut s, json!({}));
    assert_eq!(r["placed"], "same");
    assert!(near(centre(&mut s, pasted(&r)), c));
}

#[test]
fn an_auto_arrange_group_inside_a_copied_group_pastes_onto_free_mat() {
    let d = dirs();
    let mut s = session(&d);
    let (a, b) = two(&mut s);
    let c3 = rect(&mut s, "c", 10.0, 100.0, 10.0, 10.0);
    let g = auto_group(&mut s, &[a, b], 0.0, 0.0, 60.0, 40.0);
    let outer = run(&mut s, "object.group", json!({ "ids": [g, c3] }))["group_id"]
        .as_u64()
        .unwrap();
    let original = frame(&mut s, g);
    run(&mut s, "object.copy", json!({ "ids": [outer] }));
    let r = paste(&mut s, json!({}));
    assert_eq!(r["placed"], "offset");
    let outer2 = ids(&r["ids"])[0];
    let inner2 = state(&mut s)["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["parent"] == outer2 && !n["auto_arrange"].is_null())
        .unwrap_or_else(|| panic!("no Auto-arrange group in {outer2}"))["id"]
        .as_u64()
        .unwrap();
    let f = frame(&mut s, inner2);
    assert!(
        f.intersect(original).area() <= 0.0,
        "{f:?} overlaps {original:?}"
    );
    for grp in [g, inner2] {
        let auto = group_of(&mut s, grp)["auto_arrange"].clone();
        assert!(
            auto["overflow"].as_array().is_none_or(Vec::is_empty),
            "{auto}"
        );
    }
}

#[test]
fn a_paste_more_than_1_km_away_is_refused_and_adds_nothing() {
    let d = dirs();
    let mut s = session(&d);
    rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    run(&mut s, "object.copy", json!({}));
    s.doc_mut().dirty = false;
    let before = state(&mut s);
    match refusal(&mut s, json!({ "at_mm": [1_000_000.0, 0.0] })) {
        CommandError::Refused(t) => assert!(t.contains("more than 1 km"), "{t}"),
        e => panic!("{e:?}"),
    }
    assert_eq!(state(&mut s), before);
}

// ---------------------------------------------------------------- links

/// `count` linked copies of `id`: the original first, then the copies.
fn linked(s: &mut Session, id: u64, count: u32) -> Vec<u64> {
    let r = run(
        s,
        "object.copies",
        json!({ "id": id, "count": count, "linked": true }),
    );
    let mut out = vec![id];
    out.extend(ids(&r["ids"]));
    out
}

fn link_group(s: &mut Session, id: u64) -> Value {
    object(s, id)["link_group"].clone()
}

#[test]
fn a_linked_set_pasted_into_another_tab_stays_one_set() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    let set = linked(&mut s, a, 2);
    run(&mut s, "object.copy", json!({ "ids": set }));
    run(&mut s, "document.new", json!({}));
    let r = paste(&mut s, json!({}));
    let new = ids(&r["objects"]);
    assert_eq!(new.len(), 3);
    let g = link_group(&mut s, new[0]);
    assert!(!g.is_null(), "{r}");
    for n in &new {
        assert_eq!(link_group(&mut s, *n), g, "{n}");
    }
    assert!(s.doc().document.link_groups_agree());
}

#[test]
fn link_sets_pasted_into_another_tab_never_share_its_own_set_ids() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    let set = linked(&mut s, a, 2);
    run(&mut s, "object.copy", json!({ "ids": set }));
    run(&mut s, "document.new", json!({}));
    let b = rect(&mut s, "b", 10.0, 100.0, 10.0, 10.0);
    let own = linked(&mut s, b, 1);
    let l = link_group(&mut s, own[0]);
    assert!(!l.is_null());
    let r = paste(&mut s, json!({}));
    let new = ids(&r["objects"]);
    let g = link_group(&mut s, new[0]);
    assert!(!g.is_null());
    assert_ne!(g, l);
    for n in &new {
        assert_eq!(link_group(&mut s, *n), g, "{n}");
    }
    assert_eq!(link_group(&mut s, own[1]), l);
}

#[test]
fn a_lone_linked_copy_rejoins_its_set_in_the_same_tab() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    let set = linked(&mut s, a, 2);
    run(&mut s, "object.copy", json!({ "ids": [set[1]] }));
    let r = paste(&mut s, json!({}));
    let g = link_group(&mut s, set[0]);
    assert!(!g.is_null());
    assert_eq!(link_group(&mut s, pasted(&r)), g);
}

#[test]
fn a_whole_set_pasted_into_its_own_tab_joins_the_set() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    let set = linked(&mut s, a, 2);
    run(&mut s, "object.copy", json!({ "ids": set }));
    let r = paste(&mut s, json!({}));
    let g = link_group(&mut s, set[0]);
    for n in ids(&r["objects"]) {
        assert_eq!(link_group(&mut s, n), g, "{n}");
    }
}

#[test]
fn a_lone_linked_copy_whose_set_changed_makes_its_own_set() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    let set = linked(&mut s, a, 2);
    let mode = object(&mut s, set[1])["cut"]["mode"].clone();
    assert_ne!(mode, "all_lines");
    run(&mut s, "object.copy", json!({ "ids": [set[1]] }));
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [set[0]], "mode": "all_lines" }),
    );
    let r = s
        .execute("object.paste", json!({}), Origin::User)
        .expect("the paste works");
    let n = pasted(&r);
    let g = link_group(&mut s, n);
    assert!(g.is_null() || g != link_group(&mut s, set[0]), "{g}");
    assert_eq!(object(&mut s, n)["cut"]["mode"], mode);
}

/// An outline 2 mm around `id`.
fn outline(s: &mut Session, id: u64) -> u64 {
    run(
        s,
        "object.offset",
        json!({ "ids": [id], "distance_mm": 2.0 }),
    )["created"][0]
        .as_u64()
        .unwrap()
}

#[test]
fn an_outline_pasted_with_its_sources_follows_them_in_another_tab() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    let o = outline(&mut s, a);
    let ob = bounds(&mut s, o);
    run(&mut s, "object.copy", json!({ "ids": [a, o] }));
    run(&mut s, "document.new", json!({}));
    let r = paste(&mut s, json!({}));
    let new = ids(&r["objects"]);
    assert_eq!(new.len(), 2);
    let (na, no) = (new[0], new[1]);
    let v = object(&mut s, no);
    assert_eq!(v["kind"], "offset", "{v}");
    assert_eq!(ids(&v["offset"]["sources"]), vec![na]);
    assert!(
        near_rect(bounds(&mut s, no), ob),
        "{:?} {ob:?}",
        bounds(&mut s, no)
    );
}

#[test]
fn an_outline_pasted_with_its_sources_steps_aside_with_them() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    let o = outline(&mut s, a);
    let ob = bounds(&mut s, o);
    run(&mut s, "object.copy", json!({ "ids": [a, o] }));
    let r = paste(&mut s, json!({}));
    assert_eq!(r["placed"], "offset");
    let new = ids(&r["objects"]);
    let (na, no) = (new[0], new[1]);
    assert_eq!(ids(&object(&mut s, no)["offset"]["sources"]), vec![na]);
    let moved = ob + kurbo::Vec2::new(10.0, 10.0);
    assert!(
        near_rect(bounds(&mut s, no), moved),
        "{:?}",
        bounds(&mut s, no)
    );
    let b = &r["bounds_mm"];
    let n = |k: &str| b[k].as_f64().unwrap();
    let reply = kurbo::Rect::new(n("x0"), n("y0"), n("x1"), n("y1"));
    assert!(near_rect(reply, moved), "{reply:?} {moved:?}");
}

#[test]
fn an_outline_pasted_alone_is_a_plain_shape() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    let o = outline(&mut s, a);
    let ob = bounds(&mut s, o);
    run(&mut s, "object.copy", json!({ "ids": [o] }));
    let n1 = pasted(&paste(&mut s, json!({})));
    assert_eq!(object(&mut s, n1)["kind"], "svg");
    assert!(near_rect(
        bounds(&mut s, n1),
        ob + kurbo::Vec2::new(10.0, 10.0)
    ));
    let n2 = pasted(&paste(&mut s, json!({})));
    assert!(near_rect(
        bounds(&mut s, n2),
        ob + kurbo::Vec2::new(20.0, 20.0)
    ));
}

fn near_rect(a: kurbo::Rect, b: kurbo::Rect) -> bool {
    near([a.x0, a.y0], [b.x0, b.y0]) && near([a.x1, a.y1], [b.x1, b.y1])
}

#[test]
fn a_pasted_test_pattern_is_in_the_next_full_send() {
    let d = dirs();
    let mut s = session(&d);
    let t = run(&mut s, "tools.test_patterns", json!({}))["id"]
        .as_u64()
        .unwrap();
    let i = s
        .doc()
        .document
        .objects
        .iter()
        .position(|o| o.id.0 == t)
        .unwrap();
    s.doc_mut().document.objects[i].cut_alone = true;
    assert_eq!(object(&mut s, t)["cut_alone"], true);
    run(&mut s, "object.copy", json!({ "ids": [t] }));
    let n = pasted(&paste(&mut s, json!({})));
    let v = object(&mut s, n);
    assert_eq!(v["kind"], "test_pattern");
    assert!(v.get("cut_alone").is_none(), "{v}");
}

#[test]
fn pasted_objects_save_and_reopen_with_the_other_project() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    let path = d.out.path().join("dot.png");
    let mut img = image::GrayImage::from_pixel(300, 300, image::Luma([255]));
    for x in 100..200 {
        for y in 100..200 {
            img.put_pixel(x, y, image::Luma([0]));
        }
    }
    img.save(&path).unwrap();
    let p = run(&mut s, "object.import", json!({ "path": path }))["id"]
        .as_u64()
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    run(&mut s, "object.copy", json!({ "ids": [a, p] }));
    run(&mut s, "document.new", json!({}));
    paste(&mut s, json!({}));
    paste(&mut s, json!({}));
    let boxes = |s: &mut Session| -> Vec<Value> {
        state(s)["objects"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["bounds_mm"].clone())
            .collect()
    };
    let before = boxes(&mut s);
    assert_eq!(before.len(), 4);
    let file = d.out.path().join("b.flatcraft");
    run(&mut s, "project.save", json!({ "path": file }));
    // Two pastes of two objects: each source file is stored once.
    let archive = flatcraft_core::project::Archive::read(&file).unwrap();
    assert_eq!(archive.sources.len(), 2, "{:?}", archive.sources.keys());
    let mut fresh = session(&d);
    let out = run(&mut fresh, "project.open", json!({ "path": file }));
    assert_eq!(out["warnings"], json!([]), "{out}");
    let after = boxes(&mut fresh);
    assert_eq!(after.len(), 4);
    for (x, y) in before.iter().zip(&after) {
        let n = |v: &Value, k: &str| v[k].as_f64().unwrap();
        for k in ["x0", "y0", "x1", "y1"] {
            assert!((n(x, k) - n(y, k)).abs() < 1e-6, "{x} {y}");
        }
    }
}

#[test]
fn an_auto_arrange_group_without_a_free_spot_never_pastes_onto_an_earlier_paste() {
    let d = dirs();
    let mut s = session(&d);
    // One object over the whole cutting area: no free spot anywhere.
    rect(&mut s, "wall", -50.0, -50.0, 1000.0, 1000.0);
    let (a, b) = two(&mut s);
    let g = auto_group(&mut s, &[a, b], 1100.0, 0.0, 60.0, 40.0);
    let original = frame(&mut s, g);
    run(&mut s, "object.copy", json!({ "ids": [g] }));
    let g1 = ids(&paste(&mut s, json!({}))["ids"])[0];
    let g2 = ids(&paste(&mut s, json!({}))["ids"])[0];
    let (f1, f2) = (frame(&mut s, g1), frame(&mut s, g2));
    assert_ne!(f1, original);
    assert_ne!(f2, original);
    assert_ne!(f1, f2);
    assert!(f1.intersect(f2).area() <= 0.0, "{f1:?} {f2:?}");
}

#[test]
fn a_linked_set_pasted_into_another_tab_saves_and_reopens_as_its_own_set() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 10.0);
    let set = linked(&mut s, a, 2);
    run(&mut s, "object.copy", json!({ "ids": set }));
    run(&mut s, "document.new", json!({}));
    let b = rect(&mut s, "b", 10.0, 100.0, 10.0, 10.0);
    let own = linked(&mut s, b, 1);
    let new = ids(&paste(&mut s, json!({}))["objects"]);
    let file = d.out.path().join("linked.flatcraft");
    run(&mut s, "project.save", json!({ "path": file }));
    let mut fresh = session(&d);
    let out = run(&mut fresh, "project.open", json!({ "path": file }));
    assert_eq!(out["warnings"], json!([]), "{out}");
    let doc = &fresh.doc().document;
    assert!(doc.link_groups_agree());
    let group = |id: u64| {
        doc.get(flatcraft_core::document::ObjectId(id))
            .unwrap()
            .link_group
            .expect("linked")
    };
    let g = group(new[0]);
    for n in &new {
        assert_eq!(group(*n), g, "{n}");
    }
    assert_eq!(group(own[0]), group(own[1]));
    assert_ne!(group(own[0]), g);
    let first = doc.get(flatcraft_core::document::ObjectId(new[0])).unwrap();
    for n in &new[1..] {
        let o = doc.get(flatcraft_core::document::ObjectId(*n)).unwrap();
        assert!(o.shares_with(first), "{n}");
    }
}

fn overflow_of(s: &mut Session, g: u64) -> Vec<u64> {
    let auto = group_of(s, g)["auto_arrange"].clone();
    auto["overflow"]
        .as_array()
        .map(|_| ids(&auto["overflow"]))
        .unwrap_or_default()
}

#[test]
fn a_pasted_auto_arrange_group_never_lands_on_its_moved_original() {
    let d = dirs();
    let mut s = session(&d);
    let (a, b) = two(&mut s);
    let g = auto_group(&mut s, &[a, b], 0.0, 0.0, 60.0, 40.0);
    run(&mut s, "object.copy", json!({ "ids": [g] }));
    // Every member moves, so no member box matches the clipboard's.
    run(&mut s, "object.move", json!({ "ids": [g], "dx_mm": 3.0 }));
    let moved = frame(&mut s, g);
    assert_eq!(moved.x0, 3.0, "{moved:?}");
    let r = paste(&mut s, json!({}));
    assert_eq!(r["placed"], "offset");
    let g2 = ids(&r["ids"])[0];
    let f = frame(&mut s, g2);
    assert!(f.intersect(moved).area() <= 0.0, "{f:?} overlaps {moved:?}");
    assert_eq!(overflow_of(&mut s, g2), Vec::<u64>::new());
    assert_eq!(overflow_of(&mut s, g), Vec::<u64>::new());
}

#[test]
fn a_pasted_auto_arrange_group_lands_in_place_in_a_tab_without_frames_there() {
    let d = dirs();
    let mut s = session(&d);
    let (a, b) = two(&mut s);
    let g = auto_group(&mut s, &[a, b], 0.0, 0.0, 60.0, 40.0);
    run(&mut s, "object.copy", json!({ "ids": [g] }));
    run(&mut s, "object.move", json!({ "ids": [g], "dx_mm": 100.0 }));
    let r = paste(&mut s, json!({}));
    assert_eq!(r["placed"], "same");
}

#[test]
fn the_clipboard_says_when_it_holds_an_auto_arrange_group() {
    let d = dirs();
    let mut s = session(&d);
    let (a, b) = two(&mut s);
    let c3 = rect(&mut s, "c", 10.0, 100.0, 10.0, 10.0);
    run(&mut s, "object.copy", json!({ "ids": [c3] }));
    assert!(!s.clipboard_info().unwrap().holds_auto);
    let g = auto_group(&mut s, &[a, b], 0.0, 0.0, 60.0, 40.0);
    let outer = run(&mut s, "object.group", json!({ "ids": [g, c3] }))["group_id"]
        .as_u64()
        .unwrap();
    run(&mut s, "object.copy", json!({ "ids": [outer] }));
    assert!(s.clipboard_info().unwrap().holds_auto);
}

#[test]
fn a_turned_member_cut_and_pasted_back_stays_turned_by_its_group() {
    let d = dirs();
    let mut s = session(&d);
    // A wide member in a narrow, tall frame: the group turns it.
    let wide = rect(&mut s, "wide", 10.0, 10.0, 30.0, 8.0);
    let b = rect(&mut s, "b", 50.0, 10.0, 5.0, 5.0);
    let c3 = rect(&mut s, "c", 60.0, 10.0, 5.0, 5.0);
    let g = auto_group(&mut s, &[wide, b, c3], 0.0, 0.0, 15.0, 80.0);
    let turned = |s: &mut Session| ids(&group_of(s, g)["auto_arrange"]["turned"]);
    assert_eq!(turned(&mut s), vec![wide], "{}", group_of(&mut s, g));
    run(&mut s, "object.cut", json!({ "ids": [wide] }));
    let r = paste(&mut s, json!({ "group_id": g }));
    let n = pasted(&r);
    assert_eq!(turned(&mut s), vec![n]);
    let box_ = bounds(&mut s, n);
    assert!(box_.height() > box_.width(), "{box_:?}");
}
