//! Shapes from other apps: PDF files import through their first page, are
//! stored as PDF and are read again on open, reload and relink.

mod common;

use std::path::Path;

use common::{dirs, placed_rings, run, session};
use flatcraft_core::document::{ObjectId, Source};
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_import::pdf::NOT_A_PDF;
use kurbo::Point;
use serde_json::{Value, json};

const SQUARE_PDF: &[u8] = include_bytes!("../../flatcraft-import/tests/fixtures/square_20mm.pdf");
const TWO_PAGES: &[u8] = include_bytes!("../../flatcraft-import/tests/fixtures/two_pages.pdf");
const NOT_PDF: &[u8] = include_bytes!("../../flatcraft-import/tests/fixtures/not_a_pdf.pdf");
const SQUARE_SVG: &[u8] = include_bytes!("fixtures/square_20mm.svg");

const PAGES_TWO: &str = "This PDF has 2 pages. FlatCraft took the first one.";

/// Writes `bytes` to `name` in `dir` and returns the path.
fn file(dir: &Path, name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn import(s: &mut Session, path: &Path) -> Value {
    run(s, "object.import", json!({ "path": path }))
}

fn id_of(v: &Value) -> u64 {
    v["id"].as_u64().unwrap()
}

fn warnings(v: &Value) -> Vec<String> {
    v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap().to_string())
        .collect()
}

fn codes(v: &Value) -> Vec<String> {
    v["report"]["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["code"].as_str().unwrap().to_string())
        .collect()
}

fn source(s: &Session, id: u64) -> &Source {
    &s.doc().document.get(ObjectId(id)).unwrap().source
}

fn kind(s: &mut Session, id: u64) -> String {
    let state = run(s, "document.state", json!({}));
    state["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"].as_u64() == Some(id))
        .unwrap()["kind"]
        .as_str()
        .unwrap()
        .to_string()
}

fn assert_rings_close(a: &[Vec<Point>], b: &[Vec<Point>], tol: f64) {
    assert_eq!(a.len(), b.len(), "ring count: {a:?} vs {b:?}");
    for (ra, rb) in a.iter().zip(b) {
        assert_eq!(ra.len(), rb.len(), "points: {ra:?} vs {rb:?}");
        for (p, q) in ra.iter().zip(rb) {
            assert!((*p - *q).hypot() < tol, "{p:?} vs {q:?}");
        }
    }
}

#[test]
fn a_pdf_file_imports_at_true_size_with_the_shapes_of_its_svg() {
    let d = dirs();
    let mut s = session(&d);
    let dir = tempfile::tempdir().unwrap();
    let pdf = import(&mut s, &file(dir.path(), "square.pdf", SQUARE_PDF));
    let svg = import(&mut s, &file(dir.path(), "square.svg", SQUARE_SVG));
    for v in [&pdf, &svg] {
        let b = &v["bounds_mm"];
        let (w, h) = (
            b["x1"].as_f64().unwrap() - b["x0"].as_f64().unwrap(),
            b["y1"].as_f64().unwrap() - b["y0"].as_f64().unwrap(),
        );
        assert!((w - 20.0).abs() < 0.01 && (h - 20.0).abs() < 0.01, "{v}");
    }
    let (p, q) = (id_of(&pdf), id_of(&svg));
    for id in [p, q] {
        run(
            &mut s,
            "object.move",
            json!({ "ids": [id], "x_mm": 0.0, "y_mm": 0.0 }),
        );
    }
    assert_rings_close(&placed_rings(&s, p), &placed_rings(&s, q), 0.01);
    assert_eq!(kind(&mut s, p), "pdf");
    assert!(!codes(&pdf).contains(&"clip_ignored".to_string()), "{pdf}");
    assert!(warnings(&pdf).iter().all(|w| !w.contains("pages")), "{pdf}");
}

#[test]
fn a_pdf_of_two_pages_takes_the_first_and_warns() {
    let d = dirs();
    let mut s = session(&d);
    let dir = tempfile::tempdir().unwrap();
    let out = import(&mut s, &file(dir.path(), "two.pdf", TWO_PAGES));
    assert!(warnings(&out).iter().any(|w| w == PAGES_TWO), "{out}");
}

#[test]
fn a_pdf_is_stored_as_pdf_and_rebuilt_on_open() {
    let d = dirs();
    let mut s = session(&d);
    let dir = tempfile::tempdir().unwrap();
    let id = id_of(&import(&mut s, &file(dir.path(), "square.pdf", SQUARE_PDF)));
    let before = placed_rings(&s, id);
    let path = dir.path().join("p.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));

    let archive = flatcraft_core::project::Archive::read(&path).unwrap();
    let sha: String = {
        use sha2::Digest;
        sha2::Sha256::digest(SQUARE_PDF)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };
    let entry = format!("sources/{sha}.pdf");
    assert_eq!(
        archive.sources.get(&entry).map(|b| &b[..]),
        Some(SQUARE_PDF),
        "{:?}",
        archive.sources.keys().collect::<Vec<_>>()
    );

    let mut fresh = session(&d);
    run(&mut fresh, "project.open", json!({ "path": path }));
    match source(&fresh, id) {
        Source::Pdf { bytes, .. } => assert_eq!(&bytes[..], SQUARE_PDF),
        other => panic!("not a PDF source: {other:?}"),
    }
    assert_rings_close(&placed_rings(&fresh, id), &before, 1e-9);
}

#[test]
fn reload_reads_a_changed_pdf() {
    let d = dirs();
    let mut s = session(&d);
    let dir = tempfile::tempdir().unwrap();
    let path = file(dir.path(), "art.pdf", SQUARE_PDF);
    let id = id_of(&import(&mut s, &path));
    std::fs::write(&path, TWO_PAGES).unwrap();
    let out = run(&mut s, "object.reload", json!({ "ids": [id] }));
    assert_eq!(out["reloaded"], json!([id]), "{out}");
    assert!(
        warnings(&out).iter().any(|w| w.ends_with(PAGES_TWO)),
        "{out}"
    );
    match source(&s, id) {
        Source::Pdf { bytes, .. } => assert_eq!(&bytes[..], TWO_PAGES),
        other => panic!("not a PDF source: {other:?}"),
    }
}

#[test]
fn relink_keeps_pdf_with_pdf() {
    let d = dirs();
    let mut s = session(&d);
    let dir = tempfile::tempdir().unwrap();
    let id = id_of(&import(&mut s, &file(dir.path(), "art.pdf", SQUARE_PDF)));
    let svg = file(dir.path(), "art.svg", SQUARE_SVG);
    let err = s
        .execute(
            "object.relink",
            json!({ "id": id, "path": svg }),
            Origin::User,
        )
        .unwrap_err();
    match err {
        CommandError::InvalidParams(m) => {
            assert!(m.contains("is a PDF; pick a .pdf file"), "{m}");
        }
        other => panic!("{other:?}"),
    }
    // An SVG object refuses a .pdf with the SVG text.
    let svg_id = id_of(&import(&mut s, &svg));
    let pdf = file(dir.path(), "other.pdf", SQUARE_PDF);
    let err = s
        .execute(
            "object.relink",
            json!({ "id": svg_id, "path": pdf }),
            Origin::User,
        )
        .unwrap_err();
    match err {
        CommandError::InvalidParams(m) => assert!(m.contains("is an SVG"), "{m}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_broken_pdf_is_refused_with_its_reason() {
    let d = dirs();
    let mut s = session(&d);
    let dir = tempfile::tempdir().unwrap();
    let before = run(&mut s, "document.state", json!({}))["objects"].clone();
    let err = s
        .execute(
            "object.import",
            json!({ "path": file(dir.path(), "not_a_pdf.pdf", NOT_PDF) }),
            Origin::User,
        )
        .unwrap_err();
    assert!(err.to_string().contains(NOT_A_PDF), "{err}");
    let after = run(&mut s, "document.state", json!({}))["objects"].clone();
    assert_eq!(before, after);
}

// ------------------------------------------------------------ paste data

const OFF_PAGE: &[u8] = include_bytes!("fixtures/square_off_page.svg");
const DOT_144: &[u8] = include_bytes!("../../flatcraft-import/tests/fixtures/dot_144dpi.png");
const DOT_NO_DPI: &[u8] = include_bytes!("../../flatcraft-import/tests/fixtures/dot_no_dpi.png");
const DOT_5: &[u8] = include_bytes!("../../flatcraft-import/tests/fixtures/dot_5dpi.png");
const DOT_TIFF: &[u8] = include_bytes!("../../flatcraft-import/tests/fixtures/dot_200dpi.tif");

fn b64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// The params of `object.paste_data` for `kind` and `bytes`, with the
/// fields of `extra` added.
fn paste_params(kind: &str, bytes: &[u8], extra: Value) -> Value {
    let mut p = json!({ "kind": kind, "data": b64(bytes) });
    if let (Some(p), Value::Object(e)) = (p.as_object_mut(), extra) {
        p.extend(e);
    }
    p
}

fn try_paste(
    s: &mut Session,
    kind: &str,
    bytes: &[u8],
    extra: Value,
) -> Result<Value, CommandError> {
    s.execute(
        "object.paste_data",
        paste_params(kind, bytes, extra),
        Origin::User,
    )
}

fn paste(s: &mut Session, kind: &str, bytes: &[u8], extra: Value) -> Value {
    try_paste(s, kind, bytes, extra).unwrap_or_else(|e| panic!("object.paste_data failed: {e}"))
}

fn rect_of(v: &Value) -> [f64; 4] {
    ["x0", "y0", "x1", "y1"].map(|k| v[k].as_f64().unwrap())
}

fn close(a: [f64; 4], b: [f64; 4], tol: f64) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < tol)
}

fn undo_len(s: &Session) -> usize {
    s.doc().undo.undo_len()
}

fn selection(s: &Session) -> Vec<u64> {
    s.doc().selection.iter().map(|i| i.0).collect()
}

fn object_name(s: &Session, id: u64) -> String {
    s.doc().document.get(ObjectId(id)).unwrap().name.clone()
}

fn size_mm(v: &Value) -> [f64; 2] {
    [
        v["size_mm"][0].as_f64().unwrap(),
        v["size_mm"][1].as_f64().unwrap(),
    ]
}

fn stored_bytes(s: &Session, id: u64) -> Vec<u8> {
    let (Source::Raster { bytes, .. } | Source::Svg { bytes, .. } | Source::Pdf { bytes, .. }) =
        source(s, id);
    bytes.to_vec()
}

#[test]
fn pasted_svg_lands_at_true_size_centred_on_at_mm() {
    let d = dirs();
    let mut s = session(&d);
    let out = paste(&mut s, "svg", OFF_PAGE, json!({ "at_mm": [100.0, 80.0] }));
    assert!(
        close(rect_of(&out["bounds_mm"]), [90.0, 70.0, 110.0, 90.0], 0.01),
        "{out}"
    );
    let id = id_of(&out);
    let b = flatcraft_engine::commands::arrange_bounds(
        s.doc().document.get(ObjectId(id)).unwrap(),
        flatcraft_engine::commands::knife_of(&s),
    )
    .unwrap();
    assert!(
        close([b.x0, b.y0, b.x1, b.y1], [90.0, 70.0, 110.0, 90.0], 0.01),
        "{b:?}"
    );
}

#[test]
fn the_page_position_in_the_data_is_ignored() {
    let d = dirs();
    let mut s = session(&d);
    let area = rect_of(&run(&mut s, "document.state", json!({}))["cutting_area_mm"]);
    let (cx, cy) = ((area[0] + area[2]) / 2.0, (area[1] + area[3]) / 2.0);
    let out = paste(&mut s, "svg", OFF_PAGE, json!({}));
    assert!(
        close(
            rect_of(&out["bounds_mm"]),
            [cx - 10.0, cy - 10.0, cx + 10.0, cy + 10.0],
            0.01
        ),
        "{out}"
    );
}

#[test]
fn top_left_puts_the_box_corner_at_at_mm() {
    let d = dirs();
    let mut s = session(&d);
    let out = paste(
        &mut s,
        "svg",
        OFF_PAGE,
        json!({ "at_mm": [30.0, 40.0], "anchor": "top_left" }),
    );
    let b = rect_of(&out["bounds_mm"]);
    assert!(
        (b[0] - 30.0).abs() < 0.01 && (b[1] - 40.0).abs() < 0.01,
        "{out}"
    );
}

#[test]
fn a_paste_is_one_undo_step_and_selects_the_new_object() {
    let d = dirs();
    let mut s = session(&d);
    let before = undo_len(&s);
    let id = id_of(&paste(&mut s, "svg", OFF_PAGE, json!({})));
    assert_eq!(undo_len(&s), before + 1);
    assert_eq!(selection(&s), vec![id]);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc().document.get(ObjectId(id)).is_none());
}

#[test]
fn pasted_objects_have_no_file_and_their_names() {
    let d = dirs();
    let mut s = session(&d);
    for (kind, bytes, name) in [
        ("svg", OFF_PAGE, "Pasted SVG"),
        ("pdf", SQUARE_PDF, "Pasted PDF"),
        ("image", DOT_144, "Pasted picture"),
    ] {
        let out = paste(&mut s, kind, bytes, json!({}));
        let id = id_of(&out);
        assert_eq!(out["name"], name, "{out}");
        assert_eq!(object_name(&s, id), name);
        assert!(s.doc().document.get(ObjectId(id)).unwrap().link.is_none());
        let r = run(&mut s, "object.reload", json!({ "ids": [id] }));
        assert!(
            warnings(&r)
                .iter()
                .any(|w| w.contains("has no linked file")),
            "{r}"
        );
    }
}

#[test]
fn a_pasted_pdf_has_the_shapes_of_its_svg_at_true_size() {
    let d = dirs();
    let mut s = session(&d);
    let at = json!({ "at_mm": [60.0, 60.0] });
    let pdf = paste(&mut s, "pdf", SQUARE_PDF, at.clone());
    let svg = paste(&mut s, "svg", SQUARE_SVG, at);
    assert_rings_close(
        &placed_rings(&s, id_of(&pdf)),
        &placed_rings(&s, id_of(&svg)),
        0.01,
    );
    assert!(!codes(&pdf).contains(&"clip_ignored".to_string()), "{pdf}");
}

#[test]
fn pasted_objects_join_the_group_named() {
    let d = dirs();
    let mut s = session(&d);
    let a = id_of(&paste(
        &mut s,
        "svg",
        OFF_PAGE,
        json!({ "at_mm": [40.0, 40.0] }),
    ));
    let b = id_of(&paste(
        &mut s,
        "svg",
        OFF_PAGE,
        json!({ "at_mm": [80.0, 40.0] }),
    ));
    let g = run(&mut s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    let before = undo_len(&s);
    let id = id_of(&paste(&mut s, "pdf", SQUARE_PDF, json!({ "group_id": g })));
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    assert_eq!(o.parent, Some(ObjectId(g)));
    assert_eq!(undo_len(&s), before + 1);
}

#[test]
fn paste_into_an_auto_copy_group_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    let a = id_of(&paste(
        &mut s,
        "svg",
        OFF_PAGE,
        json!({ "at_mm": [20.0, 20.0] }),
    ));
    let g = run(
        &mut s,
        "group.auto_copy",
        json!({ "id": a, "frame": { "x": 0.0, "y": 0.0, "w": 100.0, "h": 50.0 }, "count": 2 }),
    )["group_id"]
        .as_u64()
        .unwrap();
    let before = s.doc().document.clone();
    let undo = undo_len(&s);
    let err = try_paste(&mut s, "svg", OFF_PAGE, json!({ "group_id": g })).unwrap_err();
    match err {
        CommandError::Refused(m) => {
            assert_eq!(m, flatcraft_engine::auto_group::copies::ONLY_OWN)
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(undo_len(&s), undo);
    assert_eq!(s.doc().document.objects.len(), before.objects.len());
}

#[test]
fn a_pasted_png_keeps_its_own_dpi() {
    let d = dirs();
    let mut s = session(&d);
    let out = paste(&mut s, "image", DOT_144, json!({}));
    let [w, h] = size_mm(&out);
    assert!((w - 25.4).abs() < 0.01 && (h - 12.7).abs() < 0.01, "{out}");
    assert_eq!(stored_bytes(&s, id_of(&out)), DOT_144);
}

#[test]
fn a_pasted_png_without_dpi_is_96_dpi() {
    let d = dirs();
    let mut s = session(&d);
    let out = paste(&mut s, "image", DOT_NO_DPI, json!({}));
    let [w, h] = size_mm(&out);
    assert!((w - 38.1).abs() < 0.01 && (h - 19.05).abs() < 0.01, "{out}");
    let dpi = flatcraft_import::dpi::read_dpi(&stored_bytes(&s, id_of(&out))).unwrap();
    assert!((dpi - 96.0).abs() < 0.05, "{dpi}");
}

#[test]
fn an_implausible_dpi_becomes_96() {
    let d = dirs();
    let mut s = session(&d);
    let out = paste(&mut s, "image", DOT_5, json!({}));
    let [w, h] = size_mm(&out);
    assert!((w - 38.1).abs() < 0.01 && (h - 19.05).abs() < 0.01, "{out}");
}

#[test]
fn a_pasted_tiff_is_stored_as_png_with_its_dpi() {
    let d = dirs();
    let mut s = session(&d);
    let out = paste(&mut s, "image", DOT_TIFF, json!({}));
    assert!(stored_bytes(&s, id_of(&out)).starts_with(b"\x89PNG"));
    let [w, h] = size_mm(&out);
    assert!(
        (w - 18.288).abs() < 0.01 && (h - 9.144).abs() < 0.01,
        "{out}"
    );
}

#[test]
fn retrace_with_defaults_keeps_the_pasted_size() {
    let d = dirs();
    let mut s = session(&d);
    let out = paste(&mut s, "image", DOT_NO_DPI, json!({}));
    let id = id_of(&out);
    let before = rect_of(&out["bounds_mm"]);
    let r = run(
        &mut s,
        "object.retrace",
        json!({ "id": id, "settings": {} }),
    );
    assert!(
        close(rect_of(&r["bounds_mm"]), before, 1e-6),
        "{out} vs {r}"
    );
}

#[test]
fn every_pasted_kind_survives_save_and_open() {
    let d = dirs();
    let mut s = session(&d);
    let mut ids = Vec::new();
    for (kind, bytes, ext) in [
        ("svg", OFF_PAGE, "svg"),
        ("pdf", SQUARE_PDF, "pdf"),
        ("image", DOT_TIFF, "png"),
    ] {
        let id = id_of(&paste(&mut s, kind, bytes, json!({})));
        ids.push((id, placed_rings(&s, id), ext));
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let archive = flatcraft_core::project::Archive::read(&path).unwrap();
    for (id, _, ext) in &ids {
        let sha: String = {
            use sha2::Digest;
            sha2::Sha256::digest(stored_bytes(&s, *id))
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect()
        };
        let entry = format!("sources/{sha}.{ext}");
        assert!(
            archive.sources.contains_key(&entry),
            "{entry} in {:?}",
            archive.sources.keys().collect::<Vec<_>>()
        );
    }
    let mut fresh = session(&d);
    run(&mut fresh, "project.open", json!({ "path": path }));
    for (id, rings, _) in &ids {
        assert_rings_close(&placed_rings(&fresh, *id), rings, 1e-9);
    }
}

#[test]
fn bad_data_is_refused_and_changes_nothing() {
    let d = dirs();
    let mut s = session(&d);
    let before = undo_len(&s);
    let err = s
        .execute(
            "object.paste_data",
            json!({ "kind": "svg", "data": "%%%" }),
            Origin::User,
        )
        .unwrap_err();
    match err {
        CommandError::InvalidParams(m) => {
            assert_eq!(m, flatcraft_engine::commands::paste::BAD_BASE64)
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(undo_len(&s), before);
    assert!(s.doc().document.objects.is_empty());
}
