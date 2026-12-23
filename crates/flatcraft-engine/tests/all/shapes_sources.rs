//! Retrace, reload and relink give an object a new base: its shape edits
//! are found again on it, the reply already sees the edited geometry and
//! says which edits were reset.

use crate::common;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::*;
use flatcraft_core::document::{Object, ObjectId};
use flatcraft_core::shapes::ShapeRef;
use flatcraft_engine::session::Session;
use kurbo::{Affine, Point};
use serde_json::{Value, json};

/// Pixels per mm at the 300 dpi a PNG without a dpi is traced at.
const PX_PER_MM: f64 = 300.0 / 25.4;

/// The donkey drawn as a 500 x 320 px picture (x, y, w, h in px, black or
/// white): a body with a window hole, an island in the window and a belly
/// hole, and a small speck of 25 x 25 px (about 4.5 mm²) beside it.
const PICTURE: [(u32, u32, u32, u32, u8); 5] = [
    (25, 25, 400, 250, 0),
    (50, 50, 100, 100, 255),
    (75, 75, 50, 50, 0),
    (175, 225, 100, 30, 255),
    (450, 50, 25, 25, 0),
];

/// Points (px) inside each ring, off the rings it holds.
const WINDOW_PX: (f64, f64) = (60.0, 60.0);
const SPECK_PX: (f64, f64) = (462.0, 62.0);

/// The belly hole of the `DONKEY` SVG: shape 1, hole 2.
const BELLY: ShapeRef = ShapeRef {
    shape: 1,
    hole: Some(2),
};

fn picture_png(path: &Path) {
    let mut img = image::GrayImage::from_pixel(500, 320, image::Luma([255]));
    for (x0, y0, w, h, v) in PICTURE {
        for y in y0..y0 + h {
            for x in x0..x0 + w {
                img.put_pixel(x, y, image::Luma([v]));
            }
        }
    }
    img.save(path).unwrap();
}

fn import_file(s: &mut Session, path: &Path) -> u64 {
    run(s, "object.import", json!({ "path": path }))["id"]
        .as_u64()
        .unwrap()
}

/// The traced picture, imported from a file in `dir`.
fn picture(s: &mut Session, dir: &Path) -> u64 {
    let path = dir.join("donkey.png");
    picture_png(&path);
    import_file(s, &path)
}

fn obj(s: &Session, id: u64) -> &Object {
    s.doc().document.get(ObjectId(id)).unwrap()
}

/// The smallest ring of `id`'s base that holds the point `px` of the
/// picture.
fn ring_at(s: &Session, id: u64, px: (f64, f64)) -> ShapeRef {
    let index = flatcraft_engine::shapes::index_of(&base_of(obj(s, id)));
    let p = Point::new(px.0 / PX_PER_MM, px.1 / PX_PER_MM);
    let ring = (0..index.rings.len())
        .filter(|&r| index.rings[r].bounds.contains(p))
        .min_by(|&a, &b| {
            let area = |r: usize| index.rings[r].bounds.area();
            area(a).total_cmp(&area(b))
        })
        .expect("no ring there");
    index.ref_of(ring)
}

fn edits(s: &Session, id: u64) -> usize {
    obj(s, id).shapes.as_ref().map_or(0, |e| e.edits.len())
}

fn retrace(s: &mut Session, id: u64, settings: Value) -> Value {
    run(
        s,
        "object.retrace",
        json!({ "id": id, "settings": settings }),
    )
}

/// The rebuild helper has nothing left to do for `id`.
fn nothing_to_build(s: &Session, id: u64) {
    let mut o = obj(s, id).clone();
    assert!(flatcraft_engine::shapes::rebuild(&mut o).is_none());
    assert!(
        Arc::ptr_eq(&o.geometry, &obj(s, id).geometry),
        "object {id} still needed a build"
    );
}

fn assert_same_rings(a: &[Vec<Point>], b: &[Vec<Point>]) {
    assert_eq!(a.len(), b.len());
    for (r, (x, y)) in a.iter().zip(b).enumerate() {
        assert_eq!(x.len(), y.len(), "ring {r}");
        for (p, q) in x.iter().zip(y) {
            assert!(p.distance(*q) <= 1e-9, "ring {r}: {p:?} != {q:?}");
        }
    }
}

fn up(mm: f64) -> [f64; 6] {
    Affine::translate((0.0, -mm)).as_coeffs()
}

#[test]
fn a_retrace_with_the_same_settings_keeps_every_edit_and_reports_nothing() {
    let d = dirs();
    let mut s = session(&d);
    let id = picture(&mut s, d.out.path());
    let window = ring_at(&s, id, WINDOW_PX);
    assert_eq!(window.hole, Some(1), "the first hole");
    put_edit(&mut s, id, window, up(1.0), false);
    let before = placed_rings(&s, id);

    let r = retrace(&mut s, id, json!({}));

    assert!(r.get("shape_edits_reset").is_none(), "{r}");
    assert_eq!(edits(&s, id), 1);
    assert_same_rings(&before, &placed_rings(&s, id));
    nothing_to_build(&s, id);
}

#[test]
fn a_retrace_reply_sees_the_edited_geometry() {
    let d = dirs();
    let mut s = session(&d);
    let id = picture(&mut s, d.out.path());
    let speck = ring_at(&s, id, SPECK_PX);
    let base_box = run(&mut s, "document.state", json!({}))["objects"][0]["bounds_mm"].clone();
    put_edit(
        &mut s,
        id,
        speck,
        Affine::translate((30.0, 0.0)).as_coeffs(),
        false,
    );

    let r = retrace(&mut s, id, json!({ "threshold": 100 }));

    assert!(r.get("shape_edits_reset").is_none(), "{r}");
    assert_eq!(edits(&s, id), 1);
    let state = run(&mut s, "document.state", json!({}));
    let o = &state["objects"][0];
    assert_eq!(o["id"], id);
    assert_eq!(r["bounds_mm"], o["bounds_mm"], "{r}");
    let width = |b: &Value| b["x1"].as_f64().unwrap() - b["x0"].as_f64().unwrap();
    assert!(
        (width(&r["bounds_mm"]) - width(&base_box) - 30.0).abs() < 0.01,
        "the reply's box holds the moved speck: {r}"
    );
    nothing_to_build(&s, id);
}

#[test]
fn a_retrace_that_loses_a_shape_resets_only_its_edit() {
    let d = dirs();
    let mut s = session(&d);
    let id = picture(&mut s, d.out.path());
    let speck = ring_at(&s, id, SPECK_PX);
    let window = ring_at(&s, id, WINDOW_PX);
    put_edit(&mut s, id, speck, up(3.0), false);
    put_edit(&mut s, id, window, up(1.0), false);
    assert_eq!(edits(&s, id), 2);

    let r = retrace(&mut s, id, json!({ "despeckle_mm2": 8.0 }));

    assert_eq!(
        r["shape_edits_reset"],
        json!([{ "id": id, "reset": 1, "kept": 1 }]),
        "{r}"
    );
    assert_eq!(edits(&s, id), 1);
    nothing_to_build(&s, id);
}

/// `count` linked copies of `id`: the original first, then the copies.
fn linked(s: &mut Session, id: u64, count: u32) -> Vec<u64> {
    let r = run(
        s,
        "object.copies",
        json!({ "id": id, "count": count, "linked": true }),
    );
    let mut out = vec![id];
    out.extend(
        r["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap()),
    );
    out
}

#[test]
fn a_retrace_of_a_linked_member_rebuilds_once() {
    let d = dirs();
    let mut s = session(&d);
    let id = picture(&mut s, d.out.path());
    let ids = linked(&mut s, id, 2);
    let window = ring_at(&s, id, WINDOW_PX);
    put_edit(&mut s, ids[0], window, up(1.0), false);
    let undo = s.doc().undo.undo_len();

    let r = retrace(&mut s, ids[1], json!({ "threshold": 100 }));

    assert!(r.get("shape_edits_reset").is_none(), "{r}");
    assert_eq!(s.doc().undo.undo_len(), undo + 1);
    let lead = obj(&s, ids[1]);
    assert!(lead.link_group.is_some());
    assert_eq!(lead.shapes.as_ref().unwrap().edits.len(), 1);
    for &m in &ids {
        let o = obj(&s, m);
        assert_eq!(o.link_group, lead.link_group, "member {m}");
        assert!(Arc::ptr_eq(&o.geometry, &lead.geometry), "member {m}");
        assert_eq!(o.shapes, lead.shapes, "member {m}");
        nothing_to_build(&s, m);
    }
}

/// The `DONKEY` SVG without its belly hole, with a comment so that its
/// bytes differ also when `tag` is the same.
fn without_belly(tag: &str) -> String {
    DONKEY.replace(
        "<path d=\"M30 40H50V46H30Z\" fill=\"#000\"/>\n",
        &format!("<!-- {tag} -->\n"),
    )
}

fn donkey_file(dir: &Path) -> PathBuf {
    let path = dir.join("donkey.svg");
    std::fs::write(&path, DONKEY).unwrap();
    path
}

#[test]
fn reload_and_relink_report_shape_edits_reset() {
    let d = dirs();
    let mut s = session(&d);
    let path = donkey_file(d.out.path());
    let id = import_file(&mut s, &path);
    put_edit(&mut s, id, BELLY, up(2.0), false);
    assert_eq!(edits(&s, id), 1);
    let want = json!([{ "id": id, "reset": 1, "kept": 0 }]);

    std::fs::write(&path, without_belly("reload")).unwrap();
    let r = run(&mut s, "object.reload", json!({ "ids": [id] }));
    assert_eq!(r["reloaded"], json!([id]), "{r}");
    assert_eq!(r["shape_edits_reset"], want, "{r}");
    assert!(obj(&s, id).shapes.is_none());
    nothing_to_build(&s, id);

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(edits(&s, id), 1, "undo brings the edit back");

    let other = d.out.path().join("other.svg");
    std::fs::write(&other, without_belly("relink")).unwrap();
    let r = run(&mut s, "object.relink", json!({ "id": id, "path": other }));
    assert_eq!(r["reloaded"], json!([id]), "{r}");
    assert_eq!(r["shape_edits_reset"], want, "{r}");
    assert!(obj(&s, id).shapes.is_none());
    nothing_to_build(&s, id);

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(edits(&s, id), 1, "undo brings the edit back");
}

/// Not an SVG any more: the importer cannot read it.
const BROKEN: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\"><path d=";

#[test]
fn a_failed_reload_keeps_the_edits() {
    let d = dirs();
    let mut s = session(&d);
    let path = donkey_file(d.out.path());
    let id = import_file(&mut s, &path);
    put_edit(&mut s, id, BELLY, up(2.0), false);
    let before = placed_rings(&s, id);
    let edits_before = obj(&s, id).shapes.clone();

    std::fs::write(&path, BROKEN).unwrap();
    let r = run(&mut s, "object.reload", json!({ "ids": [id] }));

    assert_eq!(r["failed"], json!([id]), "{r}");
    assert!(r.get("shape_edits_reset").is_none(), "{r}");
    assert_eq!(obj(&s, id).shapes, edits_before);
    assert_same_rings(&before, &placed_rings(&s, id));
    nothing_to_build(&s, id);
}

#[test]
fn a_failed_relink_keeps_the_edits() {
    let d = dirs();
    let mut s = session(&d);
    let path = donkey_file(d.out.path());
    let id = import_file(&mut s, &path);
    put_edit(&mut s, id, BELLY, up(2.0), false);
    let before = placed_rings(&s, id);
    let edits_before = obj(&s, id).shapes.clone();
    let undo = s.doc().undo.undo_len();

    let other = d.out.path().join("broken.svg");
    std::fs::write(&other, BROKEN).unwrap();
    let r = s.execute(
        "object.relink",
        json!({ "id": id, "path": other }),
        flatcraft_engine::session::Origin::User,
    );

    assert!(r.is_err(), "a broken file fails the call: {r:?}");
    assert_eq!(s.doc().undo.undo_len(), undo, "no undo step");
    assert_eq!(obj(&s, id).shapes, edits_before);
    assert_same_rings(&before, &placed_rings(&s, id));
    nothing_to_build(&s, id);

    // With items the call goes on and lists the item as failed.
    let r = run(
        &mut s,
        "object.relink",
        json!({ "items": [{ "id": id, "path": other }] }),
    );
    assert_eq!(r["failed"][0]["id"], json!(id), "{r}");
    assert!(r.get("shape_edits_reset").is_none(), "{r}");
    assert_eq!(obj(&s, id).shapes, edits_before);
    assert_same_rings(&before, &placed_rings(&s, id));
}

#[test]
fn a_reset_in_a_linked_group_is_reported_for_every_member() {
    let d = dirs();
    let mut s = session(&d);
    let path = donkey_file(d.out.path());
    let id = import_file(&mut s, &path);
    let ids = linked(&mut s, id, 2);
    put_edit(&mut s, ids[0], BELLY, up(2.0), false);

    std::fs::write(&path, without_belly("reload")).unwrap();
    let r = run(&mut s, "object.reload", json!({ "ids": [ids[1]] }));

    let want: Vec<Value> = ids
        .iter()
        .map(|m| json!({ "id": m, "reset": 1, "kept": 0 }))
        .collect();
    assert_eq!(r["shape_edits_reset"], json!(want), "{r}");
    for &m in &ids {
        assert!(obj(&s, m).shapes.is_none(), "member {m}");
    }

    run(&mut s, "edit.undo", json!({}));
    let other = d.out.path().join("other.svg");
    std::fs::write(&other, without_belly("relink")).unwrap();
    let r = run(
        &mut s,
        "object.relink",
        json!({ "id": ids[2], "path": other }),
    );
    assert_eq!(r["shape_edits_reset"], json!(want), "{r}");
}

#[test]
fn the_end_pass_reports_a_reset_in_a_linked_group_for_every_member() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let ids = linked(&mut s, id, 2);
    put_edit(&mut s, ids[0], BELLY, up(2.0), false);
    // A new base that came from elsewhere, the same for every member: the
    // donkey without its belly, of the same size.
    let other = import_svg(&mut s, "other", &without_belly("end pass"));
    let new_base = obj(&s, other).geometry.clone();
    run(&mut s, "object.delete", json!({ "ids": [other] }));
    for &m in &ids {
        let o = s.doc_mut().document.get_mut(ObjectId(m)).unwrap();
        o.geometry = new_base.clone();
    }

    let r = run(
        &mut s,
        "object.rename",
        json!({ "id": ids[1], "name": "donkey" }),
    );

    let want: Vec<Value> = ids
        .iter()
        .map(|m| json!({ "id": m, "reset": 1, "kept": 0 }))
        .collect();
    assert_eq!(r["shape_edits_reset"], json!(want), "{r}");
}

#[test]
fn the_trace_preview_counts_the_resets_a_retrace_reports() {
    let d = dirs();
    let mut s = session(&d);
    let id = picture(&mut s, d.out.path());
    let speck = ring_at(&s, id, SPECK_PX);
    let window = ring_at(&s, id, WINDOW_PX);
    put_edit(&mut s, id, speck, up(3.0), false);
    put_edit(&mut s, id, window, up(1.0), false);
    let edits = obj(&s, id).shapes.clone().unwrap();
    let bytes = match &obj(&s, id).source {
        flatcraft_core::document::Source::Raster { bytes, .. } => bytes.clone(),
        _ => panic!("not a picture"),
    };
    let blade = flatcraft_engine::commands::object::limit_offset_mm(&s);
    let trace = |despeckle_mm2: f64| {
        let settings = flatcraft_core::document::TraceSettings {
            despeckle_mm2,
            ..Default::default()
        };
        flatcraft_import::trace::trace(&bytes, &settings, blade).unwrap()
    };

    // The same trace: every edit fits, and the preview is the object.
    let t = trace(flatcraft_core::document::TraceSettings::default().despeckle_mm2);
    let (paths, reset) = flatcraft_engine::shapes::preview(&edits, &t.paths);
    assert_eq!(reset, 0);
    assert_eq!(&paths, &*obj(&s, id).geometry);

    // The speck gone: one reset, as the retrace says.
    let (_, reset) = flatcraft_engine::shapes::preview(&edits, &trace(8.0).paths);
    assert_eq!(reset, 1);
    let r = retrace(&mut s, id, json!({ "despeckle_mm2": 8.0 }));
    assert_eq!(r["shape_edits_reset"][0]["reset"], json!(reset));
}
