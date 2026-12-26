//! `object.offset`: one outline per unit or one around everything, placed
//! in front of its frontmost source, named, selected, in one undo step;
//! its refusals; and what `document.state` tells of outlines and sources.

use crate::common;

use common::run;
use flatcraft_core::document::ObjectId;
use flatcraft_engine::session::{Origin, Session};
use serde_json::{Value, json};

/// Imports a square `size` mm wide and puts it at `x`, `y`.
fn square(s: &mut Session, name: &str, size: f64, x: f64, y: f64) -> u64 {
    let body = format!(r#"<rect x="0" y="0" width="{size}" height="{size}"/>"#);
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{size}mm" height="{size}mm" viewBox="0 0 {size} {size}">{body}</svg>"#
    );
    let id = run(s, "object.import_svg", json!({ "name": name, "svg": svg }))["id"]
        .as_u64()
        .unwrap();
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": y }),
    );
    id
}

fn objects(st: &Value) -> &Vec<Value> {
    st["objects"].as_array().unwrap()
}

fn object(st: &Value, id: u64) -> &Value {
    objects(st).iter().find(|o| o["id"] == id).unwrap()
}

fn ids(v: &Value) -> Vec<u64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect()
}

fn refused(s: &mut Session, p: Value) -> String {
    s.execute("object.offset", p, Origin::Agent)
        .unwrap_err()
        .to_string()
}

#[test]
fn offset_makes_one_outline_per_unit_in_one_step_and_selects_them() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 10.0, 10.0);
    let b = square(&mut s, "b", 20.0, 60.0, 10.0);
    let undo = s.doc().undo.undo_len();
    let r = run(
        &mut s,
        "object.offset",
        json!({ "ids": [a, b], "distance_mm": 3 }),
    );
    let created = ids(&r["created"]);
    assert_eq!(created.len(), 2);
    assert_eq!(s.doc().undo.undo_len(), undo + 1);
    assert_eq!(
        s.doc().selection.iter().map(|i| i.0).collect::<Vec<_>>(),
        created
    );
    assert_eq!(r["outlines"][0]["id"], created[0]);
    assert_eq!(r["outlines"][0]["rings"], 1);
    assert_eq!(r["outlines"][0]["parts_lost"], 0);
    let b0 = &r["outlines"][0]["bounds_mm"];
    assert!((b0["x0"].as_f64().unwrap() - 7.0).abs() < 0.02, "{b0}");
    assert!((b0["x1"].as_f64().unwrap() - 33.0).abs() < 0.02, "{b0}");
    assert!(r["report"].is_object());
    let st = run(&mut s, "document.state", json!({}));
    let o = object(&st, created[0]);
    assert_eq!(o["kind"], "offset");
    assert_eq!(o["name"], "a outline");
    assert_eq!(o["offset"]["sources"], json!([a]));
    assert_eq!(o["offset"]["side"], "outside");
    assert_eq!(o["offset"]["corners"], "round");
    assert_eq!(o["offset"]["distance_mm"], 3.0);
    assert_eq!(o["offset"]["fill_holes"], true);
    assert_eq!(o["offset"]["cut_original"], false);
    assert_eq!(o["offset"]["vanished"], false);
    assert_eq!(object(&st, created[1])["name"], "b outline");
    let src = object(&st, a);
    assert_eq!(src["kind"], "svg");
    assert_eq!(src["outlines"], json!([created[0]]));
    assert_eq!(src["cut_by_outline"], true);
    // In front of its source: the next object in the list.
    let order: Vec<u64> = objects(&st)
        .iter()
        .map(|o| o["id"].as_u64().unwrap())
        .collect();
    assert_eq!(order, vec![a, created[0], b, created[1]]);
    // One undo takes both away.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc().document.objects.len(), 2);
}

#[test]
fn a_plain_object_has_no_outline_fields_and_cut_original_keeps_it_cut() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 10.0, 10.0);
    let st = run(&mut s, "document.state", json!({}));
    assert!(object(&st, a).get("outlines").is_none());
    assert!(object(&st, a).get("cut_by_outline").is_none());
    assert!(object(&st, a).get("offset").is_none());
    let r = run(
        &mut s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 2, "side": "both", "corners": "sharp", "fill_holes": false, "cut_original": true }),
    );
    let o = r["created"][0].as_u64().unwrap();
    assert_eq!(r["outlines"][0]["rings"], 2);
    let st = run(&mut s, "document.state", json!({}));
    assert_eq!(object(&st, a)["cut_by_outline"], false);
    let f = &object(&st, o)["offset"];
    assert_eq!(f["side"], "both");
    assert_eq!(f["corners"], "sharp");
    assert_eq!(f["fill_holes"], false);
    assert_eq!(f["cut_original"], true);
}

#[test]
fn one_outline_goes_around_the_whole_selection() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 10.0, 0.0, 0.0);
    let b = square(&mut s, "b", 10.0, 14.0, 0.0);
    let r = run(
        &mut s,
        "object.offset",
        json!({ "ids": [a, b], "distance_mm": 3, "one_outline": true }),
    );
    assert_eq!(r["outlines"].as_array().unwrap().len(), 1);
    assert_eq!(r["outlines"][0]["rings"], 1);
    assert_eq!(r["outlines"][0]["sources"], json!([a, b]));
    let st = run(&mut s, "document.state", json!({}));
    assert!(objects(&st).iter().any(|o| o["name"] == "Outline 1"));
    // In front of the frontmost source.
    let order: Vec<u64> = objects(&st)
        .iter()
        .map(|o| o["id"].as_u64().unwrap())
        .collect();
    assert_eq!(order[2], r["created"][0].as_u64().unwrap());
    // The next one takes the next free name; one unit keeps its own name.
    run(
        &mut s,
        "object.offset",
        json!({ "ids": [a, b], "distance_mm": 5, "one_outline": true }),
    );
    let r = run(
        &mut s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 5, "one_outline": true }),
    );
    let st = run(&mut s, "document.state", json!({}));
    assert!(objects(&st).iter().any(|o| o["name"] == "Outline 2"));
    assert_eq!(
        object(&st, r["created"][0].as_u64().unwrap())["name"],
        "a outline"
    );
    assert_eq!(object(&st, a)["outlines"].as_array().unwrap().len(), 3);
}

#[test]
fn a_group_is_one_unit_and_its_leaves_are_the_sources() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 10.0, 0.0, 0.0);
    let b = square(&mut s, "b", 10.0, 30.0, 0.0);
    let g = run(
        &mut s,
        "object.group",
        json!({ "ids": [a, b], "name": "Pair" }),
    )["group_id"]
        .as_u64()
        .unwrap();
    let r = run(
        &mut s,
        "object.offset",
        json!({ "ids": [g], "distance_mm": 2 }),
    );
    assert_eq!(r["outlines"].as_array().unwrap().len(), 1);
    assert_eq!(r["outlines"][0]["sources"], json!([a, b]));
    let st = run(&mut s, "document.state", json!({}));
    let o = objects(&st).iter().find(|o| o["kind"] == "offset").unwrap();
    assert_eq!(o["group"], g, "in the first source's group");
    run(&mut s, "object.ungroup", json!({ "ids": [g] }));
    let st = run(&mut s, "document.state", json!({}));
    let o = objects(&st).iter().find(|o| o["kind"] == "offset").unwrap();
    assert_eq!(o["name"], "Pair outline");
    assert_eq!(
        o["offset"]["sources"],
        json!([a, b]),
        "ungroup has no effect on the link"
    );
}

#[test]
fn a_group_can_be_offset_again_for_layered_borders() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 10.0, 0.0, 0.0);
    let b = square(&mut s, "b", 10.0, 30.0, 0.0);
    let g = run(
        &mut s,
        "object.group",
        json!({ "ids": [a, b], "name": "Pair" }),
    )["group_id"]
        .as_u64()
        .unwrap();
    let first = run(
        &mut s,
        "object.offset",
        json!({ "ids": [g], "distance_mm": 3 }),
    );
    // The window selects a group as all its objects, the outline too.
    let second = run(
        &mut s,
        "object.offset",
        json!({ "ids": [g], "distance_mm": 6 }),
    );
    assert_eq!(first["outlines"][0]["sources"], json!([a, b]));
    assert_eq!(second["outlines"][0]["sources"], json!([a, b]));
    let leaves = s
        .doc()
        .document
        .tree()
        .leaves_of(flatcraft_core::document::ObjectId(g));
    assert_eq!(leaves.len(), 4);
    run(&mut s, "object.select", json!({ "ids": [g] }));
    let third = run(&mut s, "object.offset", json!({ "distance_mm": 9 }));
    assert_eq!(third["outlines"][0]["sources"], json!([a, b]));
}

#[test]
fn offset_refuses_with_its_reason() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 10.0, 0.0, 0.0);
    let small = square(&mut s, "small", 4.0, 100.0, 100.0);
    let o = run(
        &mut s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 2 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    let undo = s.doc().undo.undo_len();
    let e = refused(&mut s, json!({ "ids": [o], "distance_mm": 2 }));
    assert!(
        e.contains("'a outline' is an outline already. Detach it first, or offset its original with a bigger distance."),
        "{e}"
    );
    assert!(
        refused(&mut s, json!({ "ids": [a, o], "distance_mm": 2 }))
            .contains("is an outline already")
    );
    assert!(refused(&mut s, json!({ "ids": [a], "distance_mm": 40.5 })).contains("distance_mm"));
    assert!(refused(&mut s, json!({ "ids": [a], "distance_mm": 0.05 })).contains("distance_mm"));
    assert!(refused(&mut s, json!({ "ids": [a] })).contains("distance_mm"));
    assert!(
        refused(&mut s, json!({ "ids": [a], "distance_mm": 2, "colour": 1 })).contains("colour")
    );
    let e = refused(
        &mut s,
        json!({ "ids": [a], "distance_mm": 6, "side": "inside" }),
    );
    assert_eq!(
        e,
        "Refused: Nothing would be left: 6 mm inside is more than half of the narrowest part. Use a smaller distance or Outside."
    );
    let e = refused(
        &mut s,
        json!({ "ids": [small], "distance_mm": 2.5, "side": "inside" }),
    );
    assert!(e.contains("Nothing would be left: 2.5 mm inside"), "{e}");
    run(
        &mut s,
        "tools.test_patterns",
        json!({ "preset": "quick_check" }),
    );
    let tp = s
        .doc()
        .document
        .objects
        .iter()
        .find(|o| o.test_pattern.is_some())
        .unwrap();
    let (tp, tp_name) = (tp.id.0, tp.name.clone());
    let undo_tp = s.doc().undo.undo_len();
    let e = refused(&mut s, json!({ "ids": [tp], "distance_mm": 2 }));
    assert!(
        e.contains(&format!(
            "'{tp_name}' is a test pattern. It is always cut as it is, so it gets no outline."
        )),
        "{e}"
    );
    assert_eq!(undo + 1, undo_tp, "only the test pattern added a step");
    assert_eq!(s.doc().undo.undo_len(), undo_tp);
}

#[test]
fn an_outline_inside_a_group_is_never_a_source() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 10.0, 0.0, 0.0);
    let b = square(&mut s, "b", 10.0, 30.0, 0.0);
    let c = square(&mut s, "c", 10.0, 60.0, 0.0);
    // The outline of c goes into a group with a and b, away from c.
    let o = run(
        &mut s,
        "object.offset",
        json!({ "ids": [c], "distance_mm": 2 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    let g = run(&mut s, "object.group", json!({ "ids": [a, b, o] }))["group_id"]
        .as_u64()
        .unwrap();
    let e = refused(&mut s, json!({ "ids": [g], "distance_mm": 2 }));
    assert!(e.contains("'c outline' is an outline already."), "{e}");
}

#[test]
fn an_empty_svg_has_nothing_to_outline() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10"></svg>"#;
    let id = run(
        &mut s,
        "object.import_svg",
        json!({ "name": "blank", "svg": svg }),
    )["id"]
        .as_u64()
        .unwrap();
    let e = refused(&mut s, json!({ "ids": [id], "distance_mm": 2 }));
    assert!(
        e.contains("'blank' has nothing to outline: no lines and no area."),
        "{e}"
    );
}

#[test]
fn an_untraced_picture_is_refused() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let pic = {
        let doc = &mut s.doc_mut().document;
        doc.add(
            "photo".into(),
            flatcraft_core::document::Source::Raster {
                name: "photo.png".into(),
                bytes: std::sync::Arc::from(vec![]),
                trace: Default::default(),
            },
            vec![],
        )
        .0
    };
    let e = refused(&mut s, json!({ "ids": [pic], "distance_mm": 2 }));
    assert!(
        e.contains("'photo' is a picture that is not traced yet. Trace it first, then offset its cut lines."),
        "{e}"
    );
}

#[test]
fn the_descriptions_name_the_params_and_the_state_fields() {
    let c = flatcraft_engine::registry::get("object.offset").unwrap();
    let d = c.description();
    for word in [
        "distance_mm",
        "side",
        "corners",
        "fill_holes",
        "one_outline",
        "cut_original",
        "object.detach_offset",
        "undo step",
        "created",
        "parts_lost",
    ] {
        assert!(d.contains(word), "object.offset description: {word}");
    }
    assert!(!d.contains('\u{2014}'));
    let st = flatcraft_engine::registry::get("document.state")
        .unwrap()
        .description();
    for word in ["offset", "outlines", "cut_by_outline", "vanished"] {
        assert!(st.contains(word), "document.state description: {word}");
    }
}

#[test]
fn the_range_text_is_the_same_from_the_schema_and_from_the_data() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 10.0, 0.0, 0.0);
    for distance in [40.5, 0.05] {
        let e = s
            .execute(
                "object.offset",
                json!({ "ids": [a], "distance_mm": distance }),
                Origin::Agent,
            )
            .unwrap_err();
        let data = flatcraft_core::offset::Offset {
            sources: vec![flatcraft_core::offset::OffsetSource {
                object: flatcraft_core::document::ObjectId(a),
            }],
            distance_mm: distance,
            side: Default::default(),
            corners: Default::default(),
            ends: None,
            fill_holes: true,
            cut_original: false,
            basis: Default::default(),
        }
        .check()
        .unwrap_err();
        assert_eq!(
            e,
            flatcraft_engine::session::CommandError::InvalidParams(data.clone()),
            "{data}"
        );
    }
}

#[test]
fn a_nested_group_keeps_its_own_outline_apart() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 10.0, 0.0, 0.0);
    let b = square(&mut s, "b", 10.0, 30.0, 0.0);
    let c = square(&mut s, "c", 10.0, 60.0, 0.0);
    let h = run(
        &mut s,
        "object.group",
        json!({ "ids": [a, b], "name": "Inner" }),
    )["group_id"]
        .as_u64()
        .unwrap();
    let g = run(
        &mut s,
        "object.group",
        json!({ "ids": [h, c], "name": "Outer" }),
    )["group_id"]
        .as_u64()
        .unwrap();
    let og = run(
        &mut s,
        "object.offset",
        json!({ "ids": [g], "distance_mm": 2 }),
    );
    assert_eq!(og["outlines"][0]["sources"], json!([a, b, c]));
    let og = og["created"][0].as_u64().unwrap();
    let st = run(&mut s, "document.state", json!({}));
    assert_eq!(object(&st, og)["group"], g, "the outline of G sits in G");
    let oh = run(
        &mut s,
        "object.offset",
        json!({ "ids": [h], "distance_mm": 2 }),
    );
    assert_eq!(oh["outlines"][0]["sources"], json!([a, b]));
    let oh = oh["created"][0].as_u64().unwrap();
    let st = run(&mut s, "document.state", json!({}));
    assert_eq!(object(&st, oh)["group"], h);
    // G again: both outlines are its own, so only the originals count.
    let again = run(
        &mut s,
        "object.offset",
        json!({ "ids": [g], "distance_mm": 5 }),
    );
    assert_eq!(again["outlines"][0]["sources"], json!([a, b, c]));
}

#[test]
fn one_outline_over_groups_sits_in_front_and_in_the_first_sources_group() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 10.0, 0.0, 0.0);
    let a2 = square(&mut s, "a2", 10.0, 0.0, 40.0);
    let b = square(&mut s, "b", 10.0, 14.0, 0.0);
    let b2 = square(&mut s, "b2", 10.0, 14.0, 40.0);
    let ga = run(
        &mut s,
        "object.group",
        json!({ "ids": [a, a2], "name": "Outline 1" }),
    )["group_id"]
        .as_u64()
        .unwrap();
    let gb = run(&mut s, "object.group", json!({ "ids": [b, b2] }))["group_id"]
        .as_u64()
        .unwrap();
    let r = run(
        &mut s,
        "object.offset",
        json!({ "ids": [a, b], "distance_mm": 3, "one_outline": true }),
    );
    let o = r["created"][0].as_u64().unwrap();
    assert_eq!(r["outlines"][0]["sources"], json!([a, b]));
    let st = run(&mut s, "document.state", json!({}));
    let order: Vec<u64> = objects(&st)
        .iter()
        .map(|o| o["id"].as_u64().unwrap())
        .collect();
    let at = |id: u64| order.iter().position(|i| *i == id).unwrap();
    assert_eq!(at(o), at(b) + 1, "in front of the frontmost source");
    assert_eq!(object(&st, o)["group"], ga, "in the first source's group");
    assert_ne!(ga, gb);
    assert_eq!(object(&st, o)["name"], "Outline 2", "a group has Outline 1");
}

// ------------------------------------------------- set_offset and detach

fn outline(s: &mut Session, p: Value) -> u64 {
    run(s, "object.offset", p)["created"][0].as_u64().unwrap()
}

/// The lines `id` cuts, placed on the mat, as points every few tenths of
/// a mm.
fn cut_points(s: &Session, id: u64) -> Vec<kurbo::Point> {
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    let knife = flatcraft_engine::cutgeom::Knife::default();
    let placed = o.transform.affine(o.local_bounds);
    let mut out = Vec::new();
    for path in
        flatcraft_engine::cutgeom::cut_paths(o, placed, knife.tolerance_mm, knife.min_width_mm)
    {
        kurbo::flatten(&path, 0.01, |el| match el {
            kurbo::PathEl::MoveTo(p) | kurbo::PathEl::LineTo(p) => out.push(p),
            _ => {}
        });
    }
    out
}

/// True when every point of `a` lies within `eps` of a point of `b` and
/// the other way round.
fn same_lines(a: &[kurbo::Point], b: &[kurbo::Point], eps: f64) -> bool {
    let near = |p: &kurbo::Point, q: &[kurbo::Point]| q.iter().any(|x| (*x - *p).hypot() <= eps);
    !a.is_empty() && a.iter().all(|p| near(p, b)) && b.iter().all(|p| near(p, a))
}

#[test]
fn set_offset_changes_one_setting_in_one_step() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 10.0, 10.0);
    let o = outline(&mut s, json!({ "ids": [a], "distance_mm": 3 }));
    let undo = s.doc().undo.undo_len();
    let r = run(
        &mut s,
        "object.set_offset",
        json!({ "id": o, "cut_original": true }),
    );
    assert_eq!(
        s.doc().undo.undo_len(),
        undo + 1,
        "a settings change alone is an undo step"
    );
    assert_eq!(r["created"], json!([]));
    assert_eq!(r["outlines"][0]["id"], o);
    assert!(s.doc().dirty);
    run(
        &mut s,
        "object.set_offset",
        json!({ "id": o, "cut_original": true }),
    );
    assert_eq!(s.doc().undo.undo_len(), undo + 1, "the same value: no step");
    let r = run(
        &mut s,
        "object.set_offset",
        json!({ "id": o, "distance_mm": 5 }),
    );
    assert!((r["outlines"][0]["bounds_mm"]["x0"].as_f64().unwrap() - 5.0).abs() < 0.02);
    assert_eq!(s.doc().undo.undo_len(), undo + 2);
    let st = run(&mut s, "document.state", json!({}));
    let f = &object(&st, o)["offset"];
    assert_eq!(f["distance_mm"], 5.0);
    assert_eq!(f["cut_original"], true);
    assert_eq!(f["sources"], json!([a]));
    let r = run(
        &mut s,
        "object.set_offset",
        json!({ "id": o, "side": "both", "corners": "sharp", "fill_holes": false }),
    );
    assert_eq!(r["outlines"][0]["rings"], 2);
    run(&mut s, "edit.undo", json!({}));
    let st = run(&mut s, "document.state", json!({}));
    assert_eq!(object(&st, o)["offset"]["side"], "outside");
    assert!(
        s.execute(
            "object.set_offset",
            json!({ "id": o, "one_outline": true }),
            Origin::Agent
        )
        .is_err()
    );
    assert!(
        s.execute(
            "object.set_offset",
            json!({ "id": o, "sources": [a] }),
            Origin::Agent
        )
        .is_err()
    );
    assert!(
        s.execute(
            "object.set_offset",
            json!({ "id": a, "distance_mm": 2 }),
            Origin::Agent
        )
        .is_err()
    );
}

#[test]
fn set_offset_refuses_with_its_reason() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 10.0, 0.0, 0.0);
    let o = outline(&mut s, json!({ "ids": [a], "distance_mm": 2 }));
    let undo = s.doc().undo.undo_len();
    let e = |s: &mut Session, p: Value| {
        s.execute("object.set_offset", p, Origin::Agent)
            .unwrap_err()
            .to_string()
    };
    assert_eq!(
        e(&mut s, json!({ "id": o })),
        "Invalid parameters: give at least one of distance_mm, side, corners, ends, fill_holes and cut_original"
    );
    assert_eq!(
        e(&mut s, json!({ "id": a, "distance_mm": 2 })),
        format!("Invalid parameters: object {a} is not a linked outline; object.offset makes one")
    );
    assert!(e(&mut s, json!({ "id": 9999, "distance_mm": 2 })).contains("9999"));
    assert!(e(&mut s, json!({ "id": o, "distance_mm": 40.5 })).contains("distance_mm"));
    assert!(e(&mut s, json!({ "id": o, "distance_mm": 0.05 })).contains("distance_mm"));
    assert_eq!(
        e(
            &mut s,
            json!({ "id": o, "distance_mm": 6, "side": "inside" })
        ),
        "Refused: Nothing would be left: 6 mm inside is more than half of the narrowest part. Use a smaller distance or Outside."
    );
    assert_eq!(s.doc().undo.undo_len(), undo, "nothing changed");
    let st = run(&mut s, "document.state", json!({}));
    assert_eq!(object(&st, o)["offset"]["distance_mm"], 2.0);
}

#[test]
fn a_vanished_outline_can_still_cut_its_original() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 10.0, 0.0, 0.0);
    let o = outline(
        &mut s,
        json!({ "ids": [a], "distance_mm": 3, "side": "inside" }),
    );
    run(&mut s, "object.scale", json!({ "ids": [a], "factor": 0.5 }));
    let st = run(&mut s, "document.state", json!({}));
    assert_eq!(object(&st, o)["offset"]["vanished"], true);
    let undo = s.doc().undo.undo_len();
    run(
        &mut s,
        "object.set_offset",
        json!({ "id": o, "cut_original": true }),
    );
    assert_eq!(s.doc().undo.undo_len(), undo + 1);
    let st = run(&mut s, "document.state", json!({}));
    assert_eq!(object(&st, a)["cut_by_outline"], false);
}

#[test]
fn detach_keeps_the_shape_and_what_is_cut() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 10.0, 10.0);
    let b = square(&mut s, "b", 20.0, 60.0, 10.0);
    let o = outline(
        &mut s,
        json!({ "ids": [a, b], "distance_mm": 3, "one_outline": true }),
    );
    let o2 = outline(&mut s, json!({ "ids": [b], "distance_mm": 6 }));
    let lines = cut_points(&s, o);
    let name = s.doc().document.get(ObjectId(o)).unwrap().name.clone();
    let undo = s.doc().undo.undo_len();
    let r = run(&mut s, "object.detach_offset", json!({ "ids": [o] }));
    assert_eq!(r["detached"], json!([o]));
    assert_eq!(
        r["skipped_originals"],
        json!([a]),
        "b is still greyed by its other outline"
    );
    assert_eq!(s.doc().undo.undo_len(), undo + 1);
    let doc = &s.doc().document;
    let plain = doc.get(ObjectId(o)).unwrap();
    assert!(plain.offset.is_none());
    assert_eq!(plain.name, name);
    assert!(
        same_lines(&lines, &cut_points(&s, o), 1e-9),
        "the same lines in the same place"
    );
    let doc = &s.doc().document;
    assert!(!doc.get(ObjectId(a)).unwrap().cut_enabled);
    assert!(doc.get(ObjectId(b)).unwrap().cut_enabled);
    let st = run(&mut s, "document.state", json!({}));
    assert_eq!(object(&st, o)["kind"], "svg");
    assert_eq!(object(&st, b)["outlines"], json!([o2]));
    assert!(object(&st, a).get("outlines").is_none());
    // A move of the original leaves the plain shape where it is.
    run(&mut s, "object.move", json!({ "ids": [a], "dx_mm": 5 }));
    assert!(same_lines(&lines, &cut_points(&s, o), 1e-9));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    let doc = &s.doc().document;
    assert!(
        doc.get(ObjectId(o)).unwrap().offset.is_some(),
        "undo links it again"
    );
    assert!(doc.get(ObjectId(a)).unwrap().cut_enabled);
}

#[test]
fn detach_takes_the_selection_and_refuses_a_plain_object() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 10.0, 10.0);
    let b = square(&mut s, "b", 20.0, 60.0, 10.0);
    let o = outline(
        &mut s,
        json!({ "ids": [a], "distance_mm": 3, "cut_original": true }),
    );
    let o2 = outline(&mut s, json!({ "ids": [b], "distance_mm": 3 }));
    let undo = s.doc().undo.undo_len();
    let e = s
        .execute(
            "object.detach_offset",
            json!({ "ids": [o, a] }),
            Origin::Agent,
        )
        .unwrap_err()
        .to_string();
    assert!(
        e.ends_with(&format!("object {a} is not a linked outline")),
        "{e}"
    );
    assert_eq!(s.doc().undo.undo_len(), undo);
    assert!(s.doc().document.get(ObjectId(o)).unwrap().offset.is_some());
    run(&mut s, "object.select", json!({ "ids": [o, o2] }));
    let r = run(&mut s, "object.detach_offset", json!({}));
    assert_eq!(r["detached"], json!([o, o2]));
    assert_eq!(
        r["skipped_originals"],
        json!([b]),
        "a was cut with its outline"
    );
    let doc = &s.doc().document;
    assert!(doc.get(ObjectId(a)).unwrap().cut_enabled);
    assert!(!doc.get(ObjectId(b)).unwrap().cut_enabled);
    assert!(doc.objects.iter().all(|o| o.offset.is_none()));
}

#[test]
fn a_detached_outline_reopens_with_the_same_lines() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 10.0, 10.0);
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [a], "degrees": 30 }),
    );
    let o = outline(
        &mut s,
        json!({ "ids": [a], "distance_mm": 3, "corners": "sharp" }),
    );
    run(&mut s, "object.move", json!({ "ids": [a], "dx_mm": 12 }));
    run(&mut s, "object.detach_offset", json!({ "ids": [o] }));
    let lines = cut_points(&s, o);
    let path = d.config.path().join("detached.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let mut s2 = common::session(&d);
    let r = run(&mut s2, "project.open", json!({ "path": path }));
    assert_eq!(r["warnings"], json!([]));
    assert!(s2.doc().document.get(ObjectId(o)).unwrap().offset.is_none());
    assert!(
        same_lines(&lines, &cut_points(&s2, o), 0.01),
        "the same lines after a reopen"
    );
    assert!(!s2.doc().document.get(ObjectId(a)).unwrap().cut_enabled);
}

/// A plain outline has the colour its SVG has, at once and not only after
/// the project was opened again, however it became plain.
#[test]
fn a_plain_outline_has_the_same_colour_before_and_after_a_save() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 10.0, 10.0);
    let b = square(&mut s, "b", 20.0, 60.0, 10.0);
    let o = outline(&mut s, json!({ "ids": [a], "distance_mm": 3 }));
    let o2 = outline(&mut s, json!({ "ids": [b], "distance_mm": 3 }));
    run(&mut s, "object.detach_offset", json!({ "ids": [o] }));
    run(&mut s, "object.delete", json!({ "ids": [b] }));
    let colours = |s: &Session| -> Vec<Option<[u8; 3]>> {
        [o, o2]
            .iter()
            .flat_map(|id| {
                let o = s.doc().document.get(ObjectId(*id)).unwrap();
                assert!(o.offset.is_none());
                o.geometry.iter().map(|p| p.color).collect::<Vec<_>>()
            })
            .collect()
    };
    let now = colours(&s);
    assert_eq!(now, [Some([0, 0, 0]); 2]);
    let path = d.config.path().join("plain.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let mut s2 = common::session(&d);
    run(&mut s2, "project.open", json!({ "path": path }));
    assert_eq!(colours(&s2), now);
}

#[test]
fn set_and_detach_describe_themselves() {
    let set = flatcraft_engine::registry::get("object.set_offset").unwrap();
    assert_eq!(set.title(), "Offset");
    let d = set.description();
    for word in [
        "distance_mm",
        "side",
        "corners",
        "fill_holes",
        "cut_original",
        "one_outline",
        "undo step",
        "created",
    ] {
        assert!(d.contains(word), "object.set_offset description: {word}");
    }
    let detach = flatcraft_engine::registry::get("object.detach_offset").unwrap();
    assert_eq!(detach.title(), "Detach outline");
    let d = detach.description();
    for word in [
        "undo step",
        "shape, place and name",
        "Skip",
        "Undo links",
        "object.unlink",
        "object.unlink_copies",
        "skipped_originals",
    ] {
        assert!(d.contains(word), "object.detach_offset description: {word}");
    }
    for c in [set, detach] {
        assert!(!c.description().contains('\u{2014}'));
    }
}

#[test]
fn set_offset_with_the_stored_values_leaves_a_saved_document_clean() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 10.0, 10.0);
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [a], "degrees": 33 }),
    );
    let o = outline(&mut s, json!({ "ids": [a], "distance_mm": 3 }));
    let path = d.config.path().join("clean.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    assert!(!s.doc().dirty);
    let undo = s.doc().undo.undo_len();
    run(
        &mut s,
        "object.set_offset",
        json!({ "id": o, "distance_mm": 3, "cut_original": false }),
    );
    assert!(!s.doc().dirty, "the stored values: not dirty");
    assert_eq!(s.doc().undo.undo_len(), undo);
    run(
        &mut s,
        "object.set_offset",
        json!({ "id": o, "cut_original": true }),
    );
    assert!(s.doc().dirty);
    assert_eq!(s.doc().undo.undo_len(), undo + 1);
}

#[test]
fn set_offset_takes_the_distance_range_from_its_schema() {
    let i =
        flatcraft_engine::commands::meta::param_info("object.set_offset", "distance_mm").unwrap();
    assert_eq!((i.min, i.max), (Some(0.1), Some(40.0)));
}

fn x0(s: &mut Session, id: u64) -> f64 {
    let st = run(s, "document.state", json!({}));
    object(&st, id)["bounds_mm"]["x0"].as_f64().unwrap()
}

#[test]
fn detach_by_a_group_or_the_selection_takes_the_outlines_in_it() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 10.0, 10.0);
    let b = square(&mut s, "b", 20.0, 60.0, 10.0);
    let c = square(&mut s, "c", 20.0, 110.0, 10.0);
    let g = run(&mut s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    let o = outline(&mut s, json!({ "ids": [g], "distance_mm": 3 }));
    let oc = outline(&mut s, json!({ "ids": [c], "distance_mm": 3 }));
    let undo = s.doc().undo.undo_len();
    let e = s
        .execute("object.detach_offset", json!({ "ids": [c] }), Origin::Agent)
        .unwrap_err()
        .to_string();
    assert!(
        e.ends_with(&format!("object {c} is not a linked outline")),
        "{e}"
    );
    let r = run(&mut s, "object.detach_offset", json!({ "ids": [g] }));
    assert_eq!(r["detached"], json!([o]));
    assert_eq!(r["skipped_originals"], json!([a, b]));
    let e = s
        .execute("object.detach_offset", json!({ "ids": [g] }), Origin::Agent)
        .unwrap_err()
        .to_string();
    assert!(e.contains("no linked outline"), "{e}");
    // The selection: the outline and its source, only the outline detaches.
    run(&mut s, "object.select", json!({ "ids": [c, oc] }));
    let r = run(&mut s, "object.detach_offset", json!({}));
    assert_eq!(r["detached"], json!([oc]));
    assert_eq!(r["skipped_originals"], json!([c]));
    assert_eq!(s.doc().undo.undo_len(), undo + 2);
    run(&mut s, "object.select", json!({ "ids": [a] }));
    assert!(
        s.execute("object.detach_offset", json!({}), Origin::Agent)
            .unwrap_err()
            .to_string()
            .contains("no linked outline")
    );
}

#[test]
fn an_undone_detach_follows_again_and_redo_detaches_again() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 10.0, 10.0);
    let o = outline(&mut s, json!({ "ids": [a], "distance_mm": 3 }));
    run(&mut s, "object.detach_offset", json!({ "ids": [o] }));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.redo", json!({}));
    let doc = &s.doc().document;
    assert!(
        doc.get(ObjectId(o)).unwrap().offset.is_none(),
        "redo detaches"
    );
    assert!(!doc.get(ObjectId(a)).unwrap().cut_enabled);
    let at = x0(&mut s, o);
    run(&mut s, "object.move", json!({ "ids": [a], "dx_mm": 7 }));
    assert!((x0(&mut s, o) - at).abs() < 1e-9, "a plain shape stays");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc().document.get(ObjectId(a)).unwrap().cut_enabled);
    let before = x0(&mut s, o);
    run(&mut s, "object.move", json!({ "ids": [a], "dx_mm": 7 }));
    assert!(
        (x0(&mut s, o) - (before + 7.0)).abs() < 1e-6,
        "linked again"
    );
}

#[test]
fn an_outline_made_again_by_set_offset_is_carried_on_a_move() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 10.0, 10.0);
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [a], "degrees": 25 }),
    );
    let o = outline(&mut s, json!({ "ids": [a], "distance_mm": 3 }));
    run(
        &mut s,
        "object.set_offset",
        json!({ "id": o, "distance_mm": 5, "corners": "sharp" }),
    );
    let g = s.doc().document.get(ObjectId(o)).unwrap().geometry.clone();
    let before = x0(&mut s, o);
    run(&mut s, "object.move", json!({ "ids": [a], "dx_mm": 9 }));
    assert!(
        std::sync::Arc::ptr_eq(&g, &s.doc().document.get(ObjectId(o)).unwrap().geometry),
        "carried, not made again"
    );
    assert!((x0(&mut s, o) - (before + 9.0)).abs() < 1e-6);
}

// ------------------------------------------------------ files and cut options

/// Writes a 20 mm square SVG into `dir` and returns its path.
fn square_file(dir: &std::path::Path) -> std::path::PathBuf {
    let file = dir.join("square.svg");
    std::fs::write(
        &file,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><rect width="20" height="20"/></svg>"#,
    )
    .unwrap();
    file
}

fn refused_by(s: &mut Session, id: &str, p: Value) -> String {
    s.execute(id, p, Origin::Agent).unwrap_err().to_string()
}

#[test]
fn relink_refuses_an_outline() {
    use flatcraft_engine::commands::object::OUTLINE_NO_FILE;
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    let o = outline(&mut s, json!({ "ids": [a], "distance_mm": 3 }));
    let file = square_file(d.out.path());
    let before = serde_json::to_value(&s.doc().document).unwrap();
    let e = refused_by(&mut s, "object.relink", json!({ "id": o, "path": file }));
    assert!(e.contains(OUTLINE_NO_FILE), "{e}");
    // In a list, it is one failed item and the others still relink.
    let r = run(
        &mut s,
        "object.relink",
        json!({ "items": [{ "id": o, "path": file }, { "id": a, "path": file }] }),
    );
    assert_eq!(r["failed"][0]["id"], o, "{r}");
    assert!(
        r["failed"][0]["reason"]
            .as_str()
            .unwrap()
            .contains(OUTLINE_NO_FILE),
        "{r}"
    );
    assert!(s.doc().document.get(ObjectId(o)).unwrap().link.is_none());
    assert_ne!(serde_json::to_value(&s.doc().document).unwrap(), before);
    assert_eq!(
        OUTLINE_NO_FILE,
        "An outline is made from its original, not from a file. Detach it first."
    );
}

#[test]
fn reload_refuses_a_named_outline_and_passes_it_by_otherwise() {
    use flatcraft_engine::commands::object::OUTLINE_NO_FILE;
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    let o = outline(&mut s, json!({ "ids": [a], "distance_mm": 3 }));
    let file = square_file(d.out.path());
    run(&mut s, "object.relink", json!({ "id": a, "path": file }));
    // An outline with a link (a hand-edited file) is never read from it.
    let link = s.doc().document.get(ObjectId(a)).unwrap().link.clone();
    s.doc_mut().document.get_mut(ObjectId(o)).unwrap().link = link;
    let before = serde_json::to_value(&s.doc().document).unwrap();
    let e = refused_by(&mut s, "object.reload", json!({ "ids": [o] }));
    assert!(e.contains(OUTLINE_NO_FILE), "{e}");
    assert_eq!(serde_json::to_value(&s.doc().document).unwrap(), before);
    let r = run(&mut s, "object.reload", json!({}));
    for list in ["reloaded", "unchanged", "missing", "failed"] {
        assert!(
            !r[list].as_array().unwrap().contains(&json!(o)),
            "{list}: {r}"
        );
    }
    assert!(
        r["unchanged"].as_array().unwrap().contains(&json!(a)),
        "{r}"
    );
}

#[test]
fn a_threshold_on_an_outline_is_refused() {
    use flatcraft_engine::commands::object::OUTLINE_CUT_FIXED;
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    let o = outline(&mut s, json!({ "ids": [a], "distance_mm": 3 }));
    let before = serde_json::to_value(&s.doc().document).unwrap();
    for t in [json!(1.0), json!("blade")] {
        let e = refused_by(
            &mut s,
            "object.set_cut_options",
            json!({ "ids": [o], "auto_threshold_mm": t }),
        );
        assert!(e.contains(OUTLINE_CUT_FIXED), "{e}");
    }
    assert_eq!(serde_json::to_value(&s.doc().document).unwrap(), before);
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [o], "overcut_mm": 1.0 }),
    );
}

// ---------------------------------------------------------------- lines

/// Imports a drawing of 20 mm with `body` in it, at `x` mm.
fn drawing(s: &mut Session, name: &str, body: &str, x: f64) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20">{body}</svg>"#
    );
    let r = run(s, "object.import_svg", json!({ "name": name, "svg": svg }));
    let id = r["id"].as_u64().unwrap();
    let to = json!({ "ids": [id], "x_mm": x, "y_mm": 20 });
    run(s, "object.move", to);
    id
}

const LINE: &str = r##"<path d="M2 10 L18 10" fill="none" stroke="#000" stroke-width="0.1"/>"##;
const LOOP: &str = r##"<path d="M10 2 A8 8 0 1 0 10 18 A8 8 0 1 0 10 2 M10 18 L16 19" fill="none" stroke="#000" stroke-width="0.1"/>"##;
const RING: &str =
    r##"<path fill-rule="evenodd" d="M0 0 H20 V20 H0 Z M5 5 H15 V15 H5 Z" fill="#000"/>"##;

fn settings_of(s: &mut Session, id: u64) -> Value {
    let st = run(s, "document.state", json!({}));
    object(&st, id)["offset"].clone()
}

#[test]
fn offset_takes_ends_and_state_shows_them() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = drawing(&mut s, "line", LINE, 20.0);
    for ends in ["round", "square", "flat"] {
        let o = outline(
            &mut s,
            json!({ "ids": [a], "distance_mm": 1.5, "ends": ends }),
        );
        assert_eq!(settings_of(&mut s, o)["ends"], ends);
    }
    // Not said: they follow the corners.
    for (corners, ends) in [("round", "round"), ("sharp", "square")] {
        let o = outline(
            &mut s,
            json!({ "ids": [a], "distance_mm": 1.5, "corners": corners }),
        );
        assert_eq!(settings_of(&mut s, o)["ends"], ends);
    }
}

#[test]
fn set_offset_changes_the_ends_in_one_step() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = drawing(&mut s, "line", LINE, 20.0);
    let o = outline(&mut s, json!({ "ids": [a], "distance_mm": 1.5 }));
    let undo = s.doc().undo.undo_len();
    let r = run(
        &mut s,
        "object.set_offset",
        json!({ "id": o, "ends": "flat" }),
    );
    let b = &r["outlines"][0]["bounds_mm"];
    let wide = b["x1"].as_f64().unwrap() - b["x0"].as_f64().unwrap();
    assert!((wide - 16.0).abs() < 0.02, "{b}");
    assert_eq!(s.doc().undo.undo_len(), undo + 1);
    assert_eq!(settings_of(&mut s, o)["ends"], "flat");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(settings_of(&mut s, o)["ends"], "round");
}

#[test]
fn holes_stay_open_for_lines_and_filled_for_shapes_when_not_said() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let lines = drawing(&mut s, "loop", LOOP, 20.0);
    let shape = drawing(&mut s, "ring", RING, 60.0);
    for (id, filled) in [(lines, false), (shape, true)] {
        let o = outline(&mut s, json!({ "ids": [id], "distance_mm": 1 }));
        assert_eq!(settings_of(&mut s, o)["fill_holes"], filled);
        // Said, it always counts.
        let o = outline(
            &mut s,
            json!({ "ids": [id], "distance_mm": 1, "fill_holes": !filled }),
        );
        assert_eq!(settings_of(&mut s, o)["fill_holes"], !filled);
    }
    // Each outline by its own shapes; one around both is a border.
    let r = run(
        &mut s,
        "object.offset",
        json!({ "ids": [lines, shape], "distance_mm": 1 }),
    );
    let made = ids(&r["created"]);
    assert_eq!(settings_of(&mut s, made[0])["fill_holes"], false);
    assert_eq!(settings_of(&mut s, made[1])["fill_holes"], true);
    let one = outline(
        &mut s,
        json!({ "ids": [lines, shape], "distance_mm": 1, "one_outline": true }),
    );
    assert_eq!(settings_of(&mut s, one)["fill_holes"], true);
}

/// Jordi's condition: the blade goes around the thick line, never along
/// the line in its middle, also when the outline is a plain shape later.
#[test]
fn the_line_itself_is_not_cut() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = drawing(&mut s, "line", LINE, 20.0);
    let o = outline(&mut s, json!({ "ids": [a], "distance_mm": 1.5 }));
    let on_the_line = |s: &mut Session| {
        run(s, "job.preview", json!({}));
        let job = s.doc().last_job().unwrap();
        let mut points = job.cut_toolpaths().flat_map(|t| t.points.iter());
        assert!(job.cut_toolpaths().next().is_some());
        points.any(|p| (p.y - 30.0).abs() < 0.2 && p.x > 25.0 && p.x < 35.0)
    };
    assert!(!on_the_line(&mut s));
    run(&mut s, "object.detach_offset", json!({ "ids": [o] }));
    assert!(!on_the_line(&mut s));
}

#[test]
fn the_descriptions_name_the_ends_and_the_thickness() {
    for id in ["object.offset", "object.set_offset"] {
        let c = flatcraft_engine::registry::get(id).unwrap();
        for word in ["ends", "flat", "half its thickness"] {
            assert!(c.description().contains(word), "{id}: {word}");
        }
    }
    let st = flatcraft_engine::registry::get("document.state").unwrap();
    assert!(st.description().contains("ends: round|square|flat"));
}

/// The schema states no default that is wrong for lines, and an agent
/// reads what a change of the corners does to ends that were never set.
#[test]
fn the_schema_and_the_help_say_what_is_not_given() {
    use flatcraft_engine::commands::meta;
    for path in ["ends", "fill_holes"] {
        let info = meta::param_info("object.offset", path).unwrap();
        assert!(info.default.is_none_or(|d| d.is_null()), "{path}");
    }
    let c = flatcraft_engine::registry::get("object.set_offset").unwrap();
    assert!(
        c.description()
            .contains("Ends that were never given follow the corners")
    );
}

/// Detach a border and offset it again for a second one: one border, as
/// in 0.4.0, not a second cut inside.
#[test]
fn a_detached_border_gets_one_border_again() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 40.0, 40.0);
    let o = outline(&mut s, json!({ "ids": [a], "distance_mm": 3 }));
    run(&mut s, "object.detach_offset", json!({ "ids": [o] }));
    let r = run(
        &mut s,
        "object.offset",
        json!({ "ids": [o], "distance_mm": 3 }),
    );
    assert_eq!(r["outlines"][0]["rings"], 1);
    let id = r["created"][0].as_u64().unwrap();
    assert_eq!(settings_of(&mut s, id)["fill_holes"], true);
}
