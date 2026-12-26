//! What is cut with a linked outline: the original it greys is not cut,
//! not exported and says why; "Cut the original too" cuts it first; the
//! person's own Cut switch is never touched.

use crate::common;

use common::run;
use flatcraft_core::document::ObjectId;
use flatcraft_engine::job::{JobInput, JobObject};
use flatcraft_engine::offset::links::OutlineCut;
use flatcraft_engine::session::Session;
use serde_json::json;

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

fn job_objects(s: &Session) -> Vec<JobObject> {
    JobInput::of(s).unwrap().objects.clone()
}

#[test]
fn a_greyed_original_is_not_cut_and_not_exported_and_says_why() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    let o = run(
        &mut s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 3 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    let objs = job_objects(&s);
    let src = objs.iter().find(|x| x.id.0 == a).unwrap();
    assert!(!src.cut_enabled);
    let by = src.greyed_by.as_ref().unwrap();
    assert_eq!(
        (by.id, by.name.as_str(), by.outline),
        (ObjectId(o), "a outline", OutlineCut::Cut)
    );
    let outline = objs.iter().find(|x| x.id.0 == o).unwrap();
    assert!(outline.cut_enabled && outline.greyed_by.is_none());
    assert!(
        s.doc().document.get(ObjectId(a)).unwrap().cut_enabled,
        "the person's switch is untouched"
    );
    let r = run(&mut s, "job.preview", json!({}));
    assert!(
        r.to_string()
            .contains("'a' is not cut itself: its outline 'a outline' is cut instead."),
        "{r}"
    );
    let out = d.out.path().join("x.svg");
    run(
        &mut s,
        "document.export",
        json!({ "path": out, "format": "svg", "include_skipped": true }),
    );
    let svg = std::fs::read_to_string(&out).unwrap();
    assert_eq!(svg.matches("<path").count(), 1, "only the outline: {svg}");
}

#[test]
fn cut_the_original_too_cuts_it_first() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    run(
        &mut s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 3, "cut_original": true }),
    );
    let src = job_objects(&s).into_iter().find(|x| x.id.0 == a).unwrap();
    assert!(src.cut_enabled && src.greyed_by.is_none());
    let job = run(&mut s, "job.preview", json!({}));
    // The original's cut comes before the outline around it (holes
    // before outlines).
    let first = job["listing"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["note"].as_str())
        .find_map(|n| n.strip_prefix("object "))
        .and_then(|n| n.split(' ').next())
        .and_then(|id| id.parse::<u64>().ok());
    assert_eq!(first, Some(a), "{job}");
}

#[test]
fn deleting_the_outline_gives_back_the_persons_own_switch() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    let b = square(&mut s, "b", 20.0, 60.0, 20.0);
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [b], "cut": false }),
    );
    let o = run(
        &mut s,
        "object.offset",
        json!({ "ids": [a, b], "distance_mm": 3 }),
    )["created"]
        .clone();
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [a], "visible": false }),
    );
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [a], "visible": true }),
    );
    run(&mut s, "object.delete", json!({ "ids": o }));
    let objs = job_objects(&s);
    assert!(
        objs.iter().find(|x| x.id.0 == a).unwrap().cut_enabled,
        "a is cut again"
    );
    assert!(
        !objs.iter().find(|x| x.id.0 == b).unwrap().cut_enabled,
        "b stays as the person set it"
    );
}

#[test]
fn a_vanished_outline_keeps_its_original_uncut() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    let o = run(
        &mut s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 4, "side": "inside" }),
    )["created"][0]
        .as_u64()
        .unwrap();
    run(&mut s, "object.scale", json!({ "ids": [a], "factor": 0.3 }));
    let doc = &s.doc().document;
    assert!(doc.get(ObjectId(o)).unwrap().geometry.is_empty());
    assert!(!flatcraft_engine::offset::object_is_cut(
        doc,
        doc.get(ObjectId(a)).unwrap()
    ));
    // Not a "skipped" issue: its "Include it again" fix would change nothing, as the
    // person's switch is on.
    let r = run(&mut s, "job.preview", json!({}));
    let issues = r["issues"].as_array().unwrap();
    assert!(issues.iter().all(|i| i["code"] != "skipped"), "{r}");
}

#[test]
fn one_greying_outline_is_enough_and_all_must_cut_the_original() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    run(
        &mut s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 3, "cut_original": true }),
    );
    let second = run(
        &mut s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 6 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    let doc = &s.doc().document;
    assert!(!flatcraft_engine::offset::object_is_cut(
        doc,
        doc.get(ObjectId(a)).unwrap()
    ));
    let st = run(&mut s, "document.state", json!({}));
    let src = st["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == a)
        .unwrap();
    assert_eq!(src["cut_by_outline"], true);
    run(
        &mut s,
        "object.set_offset",
        json!({ "id": second, "cut_original": true }),
    );
    let doc = &s.doc().document;
    assert!(flatcraft_engine::offset::object_is_cut(
        doc,
        doc.get(ObjectId(a)).unwrap()
    ));
}

#[test]
fn a_hidden_or_skipped_object_is_not_cut() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    let b = square(&mut s, "b", 20.0, 60.0, 20.0);
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [a], "visible": false }),
    );
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [b], "cut": false }),
    );
    let doc = &s.doc().document;
    for id in [a, b] {
        assert!(!flatcraft_engine::offset::object_is_cut(
            doc,
            doc.get(ObjectId(id)).unwrap()
        ));
    }
}

#[test]
fn a_greyed_original_does_not_weld_in_merged_outline() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    let b = square(&mut s, "b", 20.0, 30.0, 20.0);
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [a, b], "mode": "merged_outline" }),
    );
    let merged = |s: &Session| JobInput::of(s).unwrap().cut_geometry().merged_into.clone();
    assert_eq!(merged(&s).get(&ObjectId(b)), Some(&ObjectId(a)));
    run(
        &mut s,
        "object.offset",
        json!({ "ids": [b], "distance_mm": 2, "side": "inside" }),
    );
    assert!(merged(&s).is_empty(), "only cut objects weld");
}

#[test]
fn a_greyed_original_still_covers_in_visible_outline() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    let b = square(&mut s, "b", 20.0, 30.0, 20.0);
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [a], "mode": "visible_outline" }),
    );
    let cut_of = |s: &Session| -> f64 {
        use kurbo::ParamCurveArclen;
        JobInput::of(s)
            .unwrap()
            .cut_geometry()
            .pieces(ObjectId(a))
            .iter()
            .flat_map(|p| p.path.segments())
            .map(|seg| seg.arclen(1e-9))
            .sum()
    };
    let before = cut_of(&s);
    assert!(before < 70.0, "b covers a's right half: {before}");
    // An inside outline lies within b, so only b itself covers a's right
    // half.
    run(
        &mut s,
        "object.offset",
        json!({ "ids": [b], "distance_mm": 2, "side": "inside" }),
    );
    let after = cut_of(&s);
    assert!((after - before).abs() < 1e-6, "{before} {after}");
}

#[test]
fn an_export_of_only_a_greyed_original_does_not_call_it_skipped() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    run(
        &mut s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 4, "side": "inside" }),
    );
    run(&mut s, "object.scale", json!({ "ids": [a], "factor": 0.3 }));
    let out = d.out.path().join("x.svg");
    let err = s
        .execute(
            "document.export",
            json!({ "path": out, "format": "svg", "scope": "all" }),
            flatcraft_engine::session::Origin::Agent,
        )
        .unwrap_err()
        .to_string();
    // Ticking include_skipped would export nothing more.
    assert!(!err.contains("skipped"), "{err}");
}

/// The object ids the job's listing cuts, in order, each once.
fn cut_objects(job: &serde_json::Value) -> Vec<u64> {
    let mut out: Vec<u64> = Vec::new();
    for note in job["listing"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["note"].as_str())
    {
        let id = note
            .strip_prefix("object ")
            .and_then(|n| n.split(' ').next())
            .and_then(|id| id.parse::<u64>().ok());
        if let Some(id) = id.filter(|id| !out.contains(id)) {
            out.push(id);
        }
    }
    out
}

#[test]
fn switching_cut_the_original_too_alone_changes_the_built_job() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    let o = run(
        &mut s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 3 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    // Built once, so the cut geometry and the job are cached.
    assert_eq!(cut_objects(&run(&mut s, "job.preview", json!({}))), vec![o]);
    run(
        &mut s,
        "object.set_offset",
        json!({ "id": o, "cut_original": true }),
    );
    assert_eq!(
        cut_objects(&run(&mut s, "job.preview", json!({}))),
        vec![a, o]
    );
    run(
        &mut s,
        "object.set_offset",
        json!({ "id": o, "cut_original": false }),
    );
    assert_eq!(cut_objects(&run(&mut s, "job.preview", json!({}))), vec![o]);
}

fn codes(s: &mut Session) -> Vec<String> {
    let r = run(s, "document.check", json!({}));
    r["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["code"].as_str().unwrap().to_string())
        .collect()
}

fn issue(s: &mut Session, code: &str) -> Option<serde_json::Value> {
    run(s, "document.check", json!({}))["issues"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["code"] == code)
        .cloned()
}

#[test]
fn an_outline_and_its_original_never_overlap_as_a_hint() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    run(
        &mut s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 0.2, "cut_original": true }),
    );
    let c = codes(&mut s);
    assert!(
        !c.iter()
            .any(|c| c == "objects_overlap" || c == "objects_close"),
        "{c:?}"
    );
}

#[test]
fn an_outline_still_counts_against_other_objects() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    run(
        &mut s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 3 }),
    );
    // Its outline reaches to 17 mm; a neighbour at 16 mm overlaps it.
    square(&mut s, "b", 20.0, 36.0, 20.0);
    let c = codes(&mut s);
    assert!(c.iter().any(|c| c == "objects_overlap"), "{c:?}");
}

#[test]
fn the_outline_hints_vanished_and_thin_band() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    let o = run(
        &mut s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 4, "side": "inside" }),
    )["created"][0]
        .as_u64()
        .unwrap();
    run(&mut s, "object.scale", json!({ "ids": [a], "factor": 0.3 }));
    let v = issue(&mut s, "offset_vanished").expect("vanished");
    assert_eq!(v["message"], "Nothing is left of the outline 'a outline'.");
    assert_eq!(v["severity"], "warning");
    assert!(
        v["hint"]
            .as_str()
            .unwrap()
            .contains("Until then nothing of 'a' is cut either."),
        "{v}"
    );
    assert_eq!(v["fixes"][0]["command"], "object.delete");
    assert_eq!(v["fixes"][0]["args"]["ids"], json!([o]));
    run(&mut s, "object.delete", json!({ "ids": [o] }));
    assert!(issue(&mut s, "offset_vanished").is_none());
    let b = square(&mut s, "b", 20.0, 80.0, 20.0);
    run(
        &mut s,
        "object.offset",
        json!({ "ids": [b], "distance_mm": 0.1, "side": "both" }),
    );
    let t = issue(&mut s, "offset_band_thin").expect("thin band");
    assert_eq!(t["message"], "The band of 'b outline' is 0.2 mm wide.");
    assert_eq!(t["severity"], "info");
}

#[test]
fn a_job_of_only_a_greyed_original_says_the_outline_vanished() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    run(
        &mut s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 4, "side": "inside" }),
    );
    run(&mut s, "object.scale", json!({ "ids": [a], "factor": 0.3 }));
    let p = run(&mut s, "job.preview", json!({}));
    assert_eq!(p["nothing_to_cut"], true, "{p}");
    let codes: Vec<&str> = p["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["code"].as_str().unwrap())
        .collect();
    assert!(codes.contains(&"offset_vanished"), "{codes:?}");
}

#[test]
fn parts_without_an_outline_are_counted() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="30mm" viewBox="0 0 60 30"><rect x="0" y="0" width="20" height="20"/><rect x="30" y="0" width="20" height="2"/></svg>"#;
    let id = run(
        &mut s,
        "object.import_svg",
        json!({ "name": "two", "svg": svg }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "object.move",
        json!({ "ids": [id], "x_mm": 20.0, "y_mm": 20.0 }),
    );
    run(
        &mut s,
        "object.offset",
        json!({ "ids": [id], "distance_mm": 3, "side": "inside" }),
    );
    let i = issue(&mut s, "offset_parts_lost").expect("parts lost");
    assert_eq!(i["message"], "1 part of 'two' has no outline.");
    assert_eq!(i["severity"], "info");
    assert!(issue(&mut s, "offset_vanished").is_none());
}

#[test]
fn an_outline_past_the_mat_says_to_move_the_original() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    run(
        &mut s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 3 }),
    );
    // The original fits the mat at x = 0; its outline sticks out.
    run(
        &mut s,
        "object.move",
        json!({ "ids": [a], "x_mm": 0.5, "y_mm": 20.0 }),
    );
    let r = run(&mut s, "document.check", json!({}));
    let i = r["issues"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| {
            i["code"] == "outside_area" && i["message"].as_str().unwrap().contains("a outline")
        })
        .expect("outside");
    assert_eq!(
        i["hint"],
        "The outline reaches past the cutting area. Move the original, or use a smaller distance."
    );
    assert_eq!(i["fixes"][0]["command"], "object.move");
}

#[test]
fn keep_at_on_a_greyed_original_names_the_outline_way_out() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    run(
        &mut s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 3 }),
    );
    let err = s
        .execute(
            "object.keep_at",
            json!({ "ids": [a], "points": [{ "x_mm": 30.0, "y_mm": 30.0 }] }),
            flatcraft_engine::session::Origin::Agent,
        )
        .unwrap_err()
        .to_string();
    assert!(err.contains("Cut the original too"), "{err}");
    assert!(!err.contains('\u{2014}'));
}

#[test]
fn one_outline_can_have_lost_parts_and_a_thin_band() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="30mm" viewBox="0 0 60 30"><rect x="0" y="0" width="20" height="20"/><rect x="30" y="0" width="20" height="0.3"/><rect x="30" y="10" width="20" height="0.3"/></svg>"#;
    let id = run(
        &mut s,
        "object.import_svg",
        json!({ "name": "two", "svg": svg }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "object.move",
        json!({ "ids": [id], "x_mm": 20.0, "y_mm": 20.0 }),
    );
    run(
        &mut s,
        "object.offset",
        json!({ "ids": [id], "distance_mm": 0.2, "side": "both" }),
    );
    let c = codes(&mut s);
    assert!(c.iter().any(|c| c == "offset_band_thin"), "{c:?}");
    let i = issue(&mut s, "offset_parts_lost").expect("parts lost");
    assert_eq!(i["message"], "2 parts of 'two' have no outline.");
}

/// The job's warnings of `s`, with a plain square beside so there is
/// always something to cut.
fn warnings(s: &mut Session) -> Vec<String> {
    let r = run(s, "job.preview", json!({}));
    r["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn the_greyed_warning_says_what_the_outline_does() {
    use flatcraft_engine::offset::links::greyed_reason;
    for state in [OutlineCut::Hidden, OutlineCut::Skipped, OutlineCut::Empty] {
        let d = common::dirs();
        let mut s = common::session(&d);
        square(&mut s, "b", 10.0, 100.0, 20.0);
        let a = square(&mut s, "a", 20.0, 20.0, 20.0);
        let side = if state == OutlineCut::Empty {
            "inside"
        } else {
            "outside"
        };
        let o = run(
            &mut s,
            "object.offset",
            json!({ "ids": [a], "distance_mm": 3, "side": side }),
        )["created"][0]
            .as_u64()
            .unwrap();
        match state {
            OutlineCut::Hidden => {
                run(
                    &mut s,
                    "object.set_visible",
                    json!({ "ids": [o], "visible": false }),
                );
            }
            OutlineCut::Skipped => {
                run(
                    &mut s,
                    "object.set_cut",
                    json!({ "ids": [o], "cut": false }),
                );
            }
            _ => {
                run(&mut s, "object.scale", json!({ "ids": [a], "factor": 0.2 }));
            }
        }
        let src = job_objects(&s).into_iter().find(|x| x.id.0 == a).unwrap();
        let by = src.greyed_by.expect("still greyed");
        assert_eq!((by.id, by.outline), (ObjectId(o), state));
        let w = warnings(&mut s);
        let reason = greyed_reason("a outline", state);
        assert!(
            w.iter()
                .any(|w| w.starts_with("'a' is not cut") && w.contains(&reason)),
            "{state:?}: {w:?}"
        );
        assert!(
            w.iter().all(|w| !w.contains("is cut instead")),
            "{state:?}: {w:?}"
        );
        assert!(!reason.contains('\u{2014}'));
    }
}
