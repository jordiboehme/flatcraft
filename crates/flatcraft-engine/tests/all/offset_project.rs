//! Outlines in a project file: a linked outline opens built from its
//! sources whatever the order in the file; one that lost a source or has
//! settings this FlatCraft cannot use opens as a plain shape with a
//! warning; a detached outline reopens with the same lines.

use crate::common;

use common::run;
use flatcraft_core::document::ObjectId;
use flatcraft_core::project::Archive;
use flatcraft_engine::session::Session;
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

/// `a` with a 3 mm outline, saved; returns (a, outline, path).
fn saved(s: &mut Session, d: &common::Dirs) -> (u64, u64, std::path::PathBuf) {
    let a = square(s, "a", 20.0, 20.0, 20.0);
    let o = run(s, "object.offset", json!({ "ids": [a], "distance_mm": 3 }))["created"][0]
        .as_u64()
        .unwrap();
    let path = d.out.path().join("p.flatcraft");
    run(s, "project.save", json!({ "path": path }));
    (a, o, path)
}

fn open(d: &common::Dirs, path: &std::path::Path) -> (Session, Value) {
    let mut s = common::session(d);
    let r = run(&mut s, "project.open", json!({ "path": path }));
    (s, r)
}

fn state_of(s: &mut Session, id: u64) -> Value {
    run(s, "document.state", json!({}))["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == id)
        .unwrap()
        .clone()
}

fn kind_of(s: &mut Session, id: u64) -> Value {
    state_of(s, id)["kind"].clone()
}

fn save_and_open(s: &mut Session, d: &common::Dirs) -> Value {
    let path = d.out.path().join("q.flatcraft");
    run(s, "project.save", json!({ "path": path }));
    run(s, "project.open", json!({ "path": path }))
}

/// Changes the saved outline in the project file at `path`.
fn edit_outline(path: &std::path::Path, change: impl Fn(&mut Value)) {
    Archive::edit(path, |ar| {
        for x in ar.project["objects"].as_array_mut().unwrap() {
            if x.get("offset").is_some() {
                change(x);
            }
        }
    })
    .unwrap();
}

#[test]
fn a_linked_outline_reopens_built_from_its_sources() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let (a, o, path) = saved(&mut s, &d);
    let before = state_of(&mut s, o)["bounds_mm"].clone();
    let (mut s2, r) = open(&d, &path);
    assert_eq!(
        r["warnings"],
        json!([]),
        "no missing-fonts warning for an outline"
    );
    // Built on open, before any command: only a build from the sources
    // gives a Basis and unpainted rings (an import of the cache SVG gives
    // stroked paths).
    {
        let outline = s2.doc().document.get(ObjectId(o)).unwrap();
        assert!(
            outline.offset.as_ref().unwrap().basis.0.is_some(),
            "built on open"
        );
        assert!(!outline.geometry.is_empty());
        assert!(
            outline
                .geometry
                .iter()
                .all(|p| p.paint.fill.is_none() && p.paint.stroke.is_none()),
            "the rings of a build, not an import"
        );
    }
    assert_eq!(kind_of(&mut s2, o), "offset");
    let after = state_of(&mut s2, o)["bounds_mm"].clone();
    for k in ["x0", "y0", "x1", "y1"] {
        assert!(
            (before[k].as_f64().unwrap() - after[k].as_f64().unwrap()).abs() < 1e-6,
            "{k}: {before} {after}"
        );
    }
    run(&mut s2, "object.move", json!({ "ids": [a], "dx_mm": 10 }));
    let doc = &s2.doc().document;
    assert!(
        doc.get(ObjectId(o))
            .unwrap()
            .offset
            .as_ref()
            .unwrap()
            .basis
            .0
            .is_some()
    );
    let moved = state_of(&mut s2, o)["bounds_mm"].clone();
    assert!(
        (moved["x0"].as_f64().unwrap() - after["x0"].as_f64().unwrap() - 10.0).abs() < 1e-6,
        "follows its source: {after} {moved}"
    );
}

#[test]
fn a_command_that_changes_nothing_after_open_leaves_the_outline_alone() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let (_, o, path) = saved(&mut s, &d);
    let (mut s2, _) = open(&d, &path);
    let before = s2.doc().document.get(ObjectId(o)).unwrap().clone();
    let undo = s2.doc().undo.undo_len();
    // Nothing is linked to a file, so there is nothing to read.
    run(&mut s2, "object.reload", json!({}));
    assert_eq!(s2.doc().undo.undo_len(), undo, "no undo step");
    assert!(!s2.doc().dirty, "not dirty");
    let after = s2.doc().document.get(ObjectId(o)).unwrap();
    assert_eq!(after.transform, before.transform);
    assert!(std::sync::Arc::ptr_eq(&after.geometry, &before.geometry));
}

#[test]
fn an_outline_listed_before_its_source_opens_linked() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let (_, o, path) = saved(&mut s, &d);
    Archive::edit(&path, |ar| {
        ar.project["objects"].as_array_mut().unwrap().reverse()
    })
    .unwrap();
    let (mut s2, r) = open(&d, &path);
    assert_eq!(r["warnings"], json!([]));
    assert_eq!(kind_of(&mut s2, o), "offset");
    assert!(
        s2.doc()
            .document
            .get(ObjectId(o))
            .unwrap()
            .offset
            .as_ref()
            .unwrap()
            .basis
            .0
            .is_some()
    );
}

#[test]
fn a_missing_source_opens_detached_with_the_warning() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let (a, o, path) = saved(&mut s, &d);
    let placed = state_of(&mut s, o)["bounds_mm"].clone();
    edit_outline(&path, |x| x["offset"]["sources"][0]["object"] = json!(999));
    let (mut s2, r) = open(&d, &path);
    assert_eq!(
        r["warnings"],
        json!(["'a outline' lost its original, so it is a plain shape now."]),
        "no missing-fonts warning either"
    );
    assert_eq!(kind_of(&mut s2, o), "svg");
    assert!(
        !s2.doc()
            .document
            .get(ObjectId(o))
            .unwrap()
            .geometry
            .is_empty(),
        "its saved lines"
    );
    let now = state_of(&mut s2, o)["bounds_mm"].clone();
    for k in ["x0", "y0", "x1", "y1"] {
        assert!(
            (placed[k].as_f64().unwrap() - now[k].as_f64().unwrap()).abs() < 0.06,
            "{k}: {placed} {now}"
        );
    }
    // Nothing is written to the source it named.
    assert_eq!(state_of(&mut s2, a)["cut_enabled"], json!(true));
}

#[test]
fn a_repeated_or_outline_source_opens_detached() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let (a, o, path) = saved(&mut s, &d);
    edit_outline(&path, |x| {
        x["offset"]["sources"] = json!([{ "object": a }, { "object": a }])
    });
    let (mut s2, r) = open(&d, &path);
    assert!(
        r["warnings"]
            .to_string()
            .contains("'a outline' lost its original, so it is a plain shape now."),
        "{r}"
    );
    assert_eq!(kind_of(&mut s2, o), "svg");

    edit_outline(&path, |x| x["offset"]["sources"] = json!([{ "object": o }]));
    let (mut s3, r) = open(&d, &path);
    assert!(
        r["warnings"]
            .to_string()
            .contains("'a outline' lost its original, so it is a plain shape now."),
        "{r}"
    );
    assert_eq!(kind_of(&mut s3, o), "svg");
}

#[test]
fn a_broken_distance_opens_detached_never_clamped() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let (_, o, path) = saved(&mut s, &d);
    edit_outline(&path, |x| x["offset"]["distance_mm"] = json!(99.0));
    let (mut s2, r) = open(&d, &path);
    let w = r["warnings"].to_string();
    assert!(
        w.contains("'a outline' has outline settings this FlatCraft cannot use ("),
        "{r}"
    );
    assert!(w.contains("), so it is a plain shape now."), "{r}");
    assert!(!w.contains('\u{2014}'), "{r}");
    assert_eq!(kind_of(&mut s2, o), "svg");
    assert!(s2.doc().document.get(ObjectId(o)).unwrap().offset.is_none());
}

#[test]
fn a_detached_outline_reopens_with_the_same_lines() {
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
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [a], "degrees": 30 }),
    );
    run(&mut s, "object.detach_offset", json!({ "ids": [o] }));
    let before = state_of(&mut s, o)["bounds_mm"].clone();
    let r = save_and_open(&mut s, &d);
    assert_eq!(r["warnings"], json!([]));
    let after = state_of(&mut s, o)["bounds_mm"].clone();
    for k in ["x0", "y0", "x1", "y1"] {
        assert!(
            (before[k].as_f64().unwrap() - after[k].as_f64().unwrap()).abs() < 0.06,
            "{k}: {before} {after}"
        );
    }
}

/// A file of 0.4.0 has no line ends: the outline opens with the rings it
/// had, a very short line with sharp corners too.
#[test]
fn a_sharp_outline_without_ends_opens_with_the_same_rings() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10"><path d="M5 5 L5.5 5" fill="none" stroke="#000" stroke-width="0.1"/></svg>"##;
    let r = run(
        &mut s,
        "object.import_svg",
        json!({ "name": "i", "svg": svg }),
    );
    let r = run(
        &mut s,
        "object.offset",
        json!({ "ids": [r["id"]], "distance_mm": 1.5, "corners": "sharp" }),
    );
    let id = r["created"][0].as_u64().unwrap();
    let path = d.out.path().join("old.flatcraft");
    let rings = |s: &Session| -> Vec<String> {
        let o = s.doc().document.get(ObjectId(id)).unwrap();
        o.geometry.iter().map(|p| p.path.to_svg()).collect()
    };
    let before = rings(&s);
    run(&mut s, "project.save", json!({ "path": path }));
    // Never set, so it is not in the file: the file is one of 0.4.0.
    edit_outline(&path, |x| assert!(x["offset"].get("ends").is_none()));
    let (mut s, _) = open(&d, &path);
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    assert_eq!(o.offset.as_ref().unwrap().ends, None);
    assert_eq!(rings(&s), before);
    let b = &state_of(&mut s, id)["bounds_mm"];
    let side = |a: &str, z: &str| b[z].as_f64().unwrap() - b[a].as_f64().unwrap();
    let (w, h) = (side("x0", "x1"), side("y0", "y1"));
    assert!((w - 3.5).abs() < 1e-3 && (h - 3.0).abs() < 1e-3, "{b}");
}
