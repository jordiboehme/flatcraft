//! Shapes from other apps: PDF files import through their first page, are
//! stored as PDF and are read again on open, reload and relink.

use crate::common;

use std::path::Path;

use common::{dirs, placed_rings, run, session, text_session};
use flatcraft_core::document::{ObjectId, Source};
use flatcraft_engine::paste::out::{Outgoing, snapshot};
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_import::pdf::NOT_A_PDF;
use flatcraft_import::text::library::{FontLibrary, Lookup};
use flatcraft_import::text::testing::fixture_font;
use kurbo::Point;
use serde_json::{Value, json};

const SQUARE_PDF: &[u8] =
    include_bytes!("../../../flatcraft-import/tests/fixtures/square_20mm.pdf");
const TWO_PAGES: &[u8] = include_bytes!("../../../flatcraft-import/tests/fixtures/two_pages.pdf");
const NOT_PDF: &[u8] = include_bytes!("../../../flatcraft-import/tests/fixtures/not_a_pdf.pdf");
const SQUARE_SVG: &[u8] = include_bytes!("../fixtures/square_20mm.svg");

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
    // The object has its page: nothing was taken instead of the others.
    assert!(warnings(&out).is_empty(), "{out}");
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
            assert!(m.contains("is a PDF; pick a .pdf or .ai file"), "{m}");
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

const OFF_PAGE: &[u8] = include_bytes!("../fixtures/square_off_page.svg");
const DOT_144: &[u8] = include_bytes!("../../../flatcraft-import/tests/fixtures/dot_144dpi.png");
const DOT_NO_DPI: &[u8] = include_bytes!("../../../flatcraft-import/tests/fixtures/dot_no_dpi.png");
const DOT_5: &[u8] = include_bytes!("../../../flatcraft-import/tests/fixtures/dot_5dpi.png");
const DOT_TIFF: &[u8] = include_bytes!("../../../flatcraft-import/tests/fixtures/dot_200dpi.tif");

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
    let (Source::Raster { bytes, .. }
    | Source::Svg { bytes, .. }
    | Source::Pdf { bytes, .. }
    | Source::Dxf { bytes, .. }) = source(s, id);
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
fn without_at_mm_svg_and_pdf_land_as_import_places_them() {
    let d = dirs();
    let dir = tempfile::tempdir().unwrap();
    for (kind, bytes, name) in [
        ("svg", OFF_PAGE, "off_page.svg"),
        ("svg", SQUARE_SVG, "square.svg"),
        ("pdf", SQUARE_PDF, "square.pdf"),
    ] {
        let mut s = session(&d);
        let imported = import(&mut s, &file(dir.path(), name, bytes));
        let pasted = paste(&mut s, kind, bytes, json!({}));
        assert!(
            close(
                rect_of(&pasted["bounds_mm"]),
                rect_of(&imported["bounds_mm"]),
                1e-6
            ),
            "{name}: {pasted} {imported}"
        );
    }
    // The page position counts: the off-page square stays at 150,100.
    let mut s = session(&d);
    let out = paste(&mut s, "svg", OFF_PAGE, json!({}));
    assert!(
        close(
            rect_of(&out["bounds_mm"]),
            [150.0, 100.0, 170.0, 120.0],
            0.01
        ),
        "{out}"
    );
}

#[test]
fn without_at_mm_a_picture_is_centred_on_the_cutting_area() {
    let d = dirs();
    let mut s = session(&d);
    let area = rect_of(&run(&mut s, "document.state", json!({}))["cutting_area_mm"]);
    let out = paste(&mut s, "image", DOT_NO_DPI, json!({}));
    let b = rect_of(&out["bounds_mm"]);
    let centre = |r: [f64; 4]| ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
    let (a, c) = (centre(area), centre(b));
    assert!(
        (a.0 - c.0).abs() < 0.01 && (a.1 - c.1).abs() < 0.01,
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
fn a_pasted_dashed_svg_keeps_its_dashes() {
    let d = dirs();
    let mut s = session(&d);
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="80mm" height="20mm" viewBox="0 0 80 20"><path d="M10 10H70" fill="none" stroke="#000" stroke-dasharray="3 2"/></svg>"##;
    let id = id_of(&paste(&mut s, "svg", svg, json!({})));
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    let flatcraft_core::line_style::LineStyle::Dashed {
        pattern_mm,
        offset_mm,
    } = &o.line_style
    else {
        panic!("not dashed: {:?}", o.line_style);
    };
    assert_eq!(pattern_mm.len(), 2);
    assert!((pattern_mm[0] - 3.0).abs() < 1e-6, "{pattern_mm:?}");
    assert!((pattern_mm[1] - 2.0).abs() < 1e-6, "{pattern_mm:?}");
    assert!(offset_mm.abs() < 1e-6, "{offset_mm}");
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
    let text_id = id_of(&paste_text(
        &mut s,
        "Hello\nWorld",
        json!({ "font": { "family": "IBM Plex Sans", "size_pt": 30.0, "bold": true } }),
    ));
    let words = text_of(&s, text_id);
    let text_rings = placed_rings(&s, text_id);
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
    let after = text_of(&fresh, text_id);
    assert_eq!(after.string, words.string);
    assert_eq!(after.font, words.font);
    assert_eq!(after.size_mm, words.size_mm);
    assert_rings_close(&placed_rings(&fresh, text_id), &text_rings, 1e-9);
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

// ------------------------------------------------------------ paste text

const WORDS_RTF: &str = include_str!("../fixtures/words.rtf");

const MIXED: &str = "Some parts of the copied text used other fonts.";
const CUT: &str =
    "FlatCraft took the first 2000 characters. A cutting mat is no place for a novel.";

fn try_paste_text(s: &mut Session, words: &str, extra: Value) -> Result<Value, CommandError> {
    let mut p = json!({ "kind": "text", "data": words });
    if let (Some(p), Value::Object(e)) = (p.as_object_mut(), extra) {
        p.extend(e);
    }
    s.execute("object.paste_data", p, Origin::User)
}

fn paste_text(s: &mut Session, words: &str, extra: Value) -> Value {
    try_paste_text(s, words, extra).unwrap_or_else(|e| panic!("object.paste_data failed: {e}"))
}

fn text_of(s: &Session, id: u64) -> flatcraft_core::text::Text {
    s.doc()
        .document
        .get(ObjectId(id))
        .unwrap()
        .text
        .clone()
        .expect("a text object")
}

/// The size a text of `pt` points gets in the face of `font`.
fn true_size(s: &Session, font: &flatcraft_core::text::FontId, pt: f64) -> f64 {
    let Lookup::Found(face) = s.fonts().try_find(font) else {
        panic!("{font:?} not found");
    };
    let em = f64::from(face.font.units_per_em());
    pt * 25.4 / 72.0 * flatcraft_import::text::layout::cap_units(&face) / em
}

#[test]
fn plain_text_gets_the_default_font_and_size() {
    let d = dirs();
    let mut s = text_session(&d);
    let out = paste_text(&mut s, "Hello", json!({}));
    let t = text_of(&s, id_of(&out));
    assert_eq!(t.string, "Hello");
    assert_eq!(t.font, FontLibrary::default_font());
    assert_eq!(t.size_mm, 10.0);
    assert_eq!(object_name(&s, id_of(&out)), "Hello");
    assert!(warnings(&out).is_empty(), "{out}");
}

#[test]
fn font_facts_give_the_installed_font_at_true_size() {
    let d = dirs();
    let mut s = text_session(&d);
    let font = json!({ "family": "IBM Plex Mono Var", "size_pt": 24.0, "bold": true });
    let out = paste_text(&mut s, "Hello", json!({ "font": font }));
    let t = text_of(&s, id_of(&out));
    assert_eq!(t.font.family, "IBM Plex Mono Var");
    assert_eq!(t.font.postscript_name, "IBMPlexMonoVar-Bold");
    let want = true_size(&s, &t.font, 24.0);
    assert!((t.size_mm - want).abs() < 1e-9, "{} vs {want}", t.size_mm);
    assert!(codes(&out).iter().all(|c| c != "missing_font"), "{out}");
}

#[test]
fn plain_true_ignores_the_font() {
    let d = dirs();
    let mut s = text_session(&d);
    let font = json!({ "family": "IBM Plex Mono Var", "size_pt": 24.0, "bold": true });
    let out = paste_text(&mut s, "Hello", json!({ "font": font, "plain": true }));
    let t = text_of(&s, id_of(&out));
    assert_eq!(t.font, FontLibrary::default_font());
    assert_eq!(t.size_mm, 10.0);
}

#[test]
fn a_missing_font_falls_back_to_plex_with_its_issue() {
    let d = dirs();
    let mut s = text_session(&d);
    let font = json!({ "family": "Futura-Medium", "size_pt": 18.0 });
    let out = paste_text(&mut s, "Hello", json!({ "font": font }));
    let id = id_of(&out);
    let t = text_of(&s, id);
    assert_eq!(t.font.family, "IBM Plex Sans");
    assert_eq!(t.font.postscript_name, "IBMPlexSans");
    let want = true_size(&s, &t.font, 18.0);
    assert!((t.size_mm - want).abs() < 1e-9, "{} vs {want}", t.size_mm);
    let issue = out["report"]["issues"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["code"] == "missing_font")
        .unwrap_or_else(|| panic!("no missing_font issue: {out}"));
    assert_eq!(
        issue["message"],
        "The copied text used Futura-Medium, which is not installed on this computer."
    );
    assert_eq!(issue["object_ids"], json!([id]));
}

#[test]
fn an_rtf_copy_gives_its_installed_font() {
    let d = dirs();
    let mut s = text_session(&d);
    let facts = flatcraft_engine::paste::rich::rtf_facts(WORDS_RTF).expect("facts");
    let out = paste_text(
        &mut s,
        "Hello",
        json!({ "font": serde_json::to_value(&facts).unwrap() }),
    );
    let t = text_of(&s, id_of(&out));
    assert_eq!(t.font.postscript_name, "IBMPlexMonoVar-Bold");
    let want = true_size(&s, &t.font, 24.0);
    assert!((t.size_mm - want).abs() < 1e-9, "{} vs {want}", t.size_mm);
}

#[test]
fn mixed_fonts_give_a_hint() {
    let d = dirs();
    let mut s = text_session(&d);
    let font = json!({ "family": "IBM Plex Mono Var", "mixed": true });
    let out = paste_text(&mut s, "Hello", json!({ "font": font }));
    let w = warnings(&out);
    assert_eq!(
        w,
        [format!(
            "{MIXED} FlatCraft set it all in IBM Plex Mono Var {}.",
            text_of(&s, id_of(&out)).font.style
        )],
        "{out}"
    );
    // A text with no size named is 12 pt.
    let t = text_of(&s, id_of(&out));
    let want = true_size(&s, &t.font, 12.0);
    assert!((t.size_mm - want).abs() < 1e-9, "{} vs {want}", t.size_mm);
}

#[test]
fn line_breaks_are_kept_and_blank_ends_dropped() {
    let d = dirs();
    let mut s = text_session(&d);
    let out = paste_text(&mut s, "\n\nA\r\nB\n\n", json!({}));
    assert_eq!(text_of(&s, id_of(&out)).string, "A\nB");
}

#[test]
fn blank_words_are_refused() {
    let d = dirs();
    let mut s = text_session(&d);
    let before = undo_len(&s);
    match try_paste_text(&mut s, "\n  \n", json!({})) {
        Err(CommandError::InvalidParams(m)) => assert_eq!(m, flatcraft_engine::text::EMPTY_WORDS),
        other => panic!("{other:?}"),
    }
    assert_eq!(undo_len(&s), before);
}

#[test]
fn text_over_2000_characters_is_cut_with_a_warning() {
    let d = dirs();
    let mut s = text_session(&d);
    let out = paste_text(&mut s, &"x".repeat(2100), json!({}));
    assert_eq!(text_of(&s, id_of(&out)).string.chars().count(), 2000);
    assert_eq!(warnings(&out), [CUT]);
}

#[test]
fn a_size_outside_1_to_500_mm_is_clamped_with_a_warning() {
    let d = dirs();
    let mut s = text_session(&d);
    let font = json!({ "family": "IBM Plex Sans", "size_pt": 3000.0 });
    let out = paste_text(&mut s, &"x".repeat(2100), json!({ "font": font }));
    assert_eq!(text_of(&s, id_of(&out)).size_mm, 500.0);
    let w = warnings(&out);
    assert_eq!(w.len(), 2, "{w:?}");
    // The cut comes first, then the clamp.
    assert_eq!(w[0], CUT);
    assert_eq!(
        w[1],
        "The copied text is 3000 pt, so its capitals would be 739 mm tall. FlatCraft text is 1 to 500 mm, so it is 500 mm now."
    );

    let font = json!({ "family": "IBM Plex Sans", "size_pt": 1.0 });
    let out = paste_text(&mut s, "Hi", json!({ "font": font }));
    assert_eq!(text_of(&s, id_of(&out)).size_mm, 1.0);
    let w = warnings(&out);
    assert_eq!(w.len(), 1, "{w:?}");
    assert_eq!(
        w[0],
        "The copied text is 1 pt, so its capitals would be 0.25 mm tall. FlatCraft text is 1 to 500 mm, so it is 1 mm now."
    );
}

#[test]
fn a_text_paste_waits_for_the_fonts() {
    let d = dirs();
    let mut s = text_session(&d);
    let (tx, rx) = std::sync::mpsc::channel();
    s.set_fonts(FontLibrary::loading_until(
        vec![fixture_font("IBMPlexMonoVar-Roman.ttf")],
        rx,
    ));
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        tx.send(()).unwrap();
    });
    let font = json!({ "family": "IBM Plex Mono Var", "size_pt": 24.0 });
    let out = paste_text(&mut s, "Hello", json!({ "font": font }));
    release.join().unwrap();
    assert_eq!(text_of(&s, id_of(&out)).font.family, "IBM Plex Mono Var");
}

#[test]
fn a_pasted_text_is_one_undo_step_at_at_mm() {
    let d = dirs();
    let mut s = text_session(&d);
    let before = undo_len(&s);
    let out = paste_text(&mut s, "Hello\nWorld", json!({ "at_mm": [60.0, 60.0] }));
    let b = rect_of(&out["bounds_mm"]);
    assert!(((b[0] + b[2]) / 2.0 - 60.0).abs() < 0.01, "{b:?}");
    assert!(((b[1] + b[3]) / 2.0 - 60.0).abs() < 0.01, "{b:?}");
    assert_eq!(undo_len(&s), before + 1);
    assert_eq!(selection(&s), [id_of(&out)]);
}

#[test]
fn a_pasted_text_keeps_the_last_text_settings_as_they_were() {
    let d = dirs();
    let mut s = text_session(&d);
    // A last text with wide letter spacing and right alignment.
    run(
        &mut s,
        "object.text",
        json!({ "text": "Big", "at": { "x": 10.0, "y": 10.0 }, "size_mm": 40.0,
                "letter_spacing_mm": 20.0, "align": "right" }),
    );
    let font = json!({ "family": "IBM Plex Sans", "size_pt": 12.0 });
    let out = paste_text(&mut s, "small", json!({ "font": font }));
    let t = text_of(&s, id_of(&out));
    assert_eq!(t.align, flatcraft_core::text::Align::Right);
    // The spacing stays within the small size.
    assert!(t.letter_spacing_mm <= t.size_mm, "{t:?}");
    // The next text still starts with the last text's settings.
    let next = run(
        &mut s,
        "object.text",
        json!({ "text": "Next", "at": { "x": 10.0, "y": 100.0 } }),
    );
    let n = text_of(&s, id_of(&next));
    assert_eq!(n.size_mm, 40.0);
    assert_eq!(n.letter_spacing_mm, 20.0);
}

#[test]
fn characters_the_font_lacks_come_back() {
    let d = dirs();
    let mut s = text_session(&d);
    let out = paste_text(&mut s, "Hiשלום", json!({}));
    assert_eq!(out["missing_chars"], json!(["ש", "ל", "ו", "ם"]), "{out}");
    assert_eq!(text_of(&s, id_of(&out)).string, "Hiשלום");
    // With every character there, the reply has no list.
    let out = paste_text(&mut s, "Hi", json!({}));
    assert!(out.get("missing_chars").is_none(), "{out}");
}

#[test]
fn words_with_no_letter_in_the_font_are_refused() {
    let d = dirs();
    let mut s = text_session(&d);
    let before = undo_len(&s);
    match try_paste_text(&mut s, "שלום", json!({})) {
        Err(CommandError::Refused(m)) => {
            assert_eq!(m, "None of these characters is in IBM Plex Sans SemiBold.")
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(undo_len(&s), before);
    assert!(s.doc().document.objects.is_empty());
}

#[test]
fn a_size_of_0_or_below_is_the_default_size() {
    let d = dirs();
    let mut s = text_session(&d);
    for pt in [0.0, -5.0] {
        let font = json!({ "family": "IBM Plex Sans", "size_pt": pt });
        let out = paste_text(&mut s, "Hi", json!({ "font": font }));
        let t = text_of(&s, id_of(&out));
        let want = true_size(&s, &t.font, 12.0);
        assert!(
            (t.size_mm - want).abs() < 1e-9,
            "{pt}: {} vs {want}",
            t.size_mm
        );
        assert!(warnings(&out).is_empty(), "{pt}: {out}");
    }
}

#[test]
fn a_missing_bold_font_falls_back_to_plex_semibold() {
    let d = dirs();
    let mut s = text_session(&d);
    let font = json!({ "family": "Futura-Bold", "size_pt": 18.0, "bold": true });
    let out = paste_text(&mut s, "Hello", json!({ "font": font }));
    let t = text_of(&s, id_of(&out));
    assert_eq!(t.font.postscript_name, "IBMPlexSans-SmBld");
    assert!(codes(&out).iter().any(|c| c == "missing_font"), "{out}");
}

#[test]
fn italic_without_an_italic_face_keeps_the_family_upright() {
    let d = dirs();
    let mut s = text_session(&d);
    // The test fonts have no italic face: the upright style of the asked
    // weight is used, and the font is not reported missing.
    for (family, bold, ps) in [
        ("IBM Plex Mono Var", true, "IBMPlexMonoVar-Bold"),
        ("Futura-MediumItalic", false, "IBMPlexSans"),
    ] {
        let font = json!({ "family": family, "bold": bold, "italic": true });
        let out = paste_text(&mut s, "Hello", json!({ "font": font }));
        let t = text_of(&s, id_of(&out));
        assert_eq!(t.font.postscript_name, ps, "{family}");
        assert_eq!(
            codes(&out).iter().any(|c| c == "missing_font"),
            family.starts_with("Futura"),
            "{family}: {out}"
        );
    }
}

#[test]
fn the_reply_tells_wide_letters() {
    let d = dirs();
    let mut s = text_session(&d);
    let out = paste_text(&mut s, "Hello", json!({}));
    assert_eq!(out["wide_letters"], 0, "{out}");
}

// ------------------------------------------------------------ copy out

/// A 20 mm square from the fixture, its top-left moved to `x`,`y`.
fn square_at(s: &mut Session, dir: &Path, x: f64, y: f64) -> u64 {
    let id = id_of(&import(s, &file(dir, "square.svg", SQUARE_SVG)));
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": y }),
    );
    id
}

fn outgoing(s: &Session, ids: &[u64]) -> Outgoing {
    snapshot(s, ids).unwrap().outgoing()
}

/// The points of every `<path d>` of `svg`.
fn svg_points(svg: &str) -> Vec<Vec<Point>> {
    svg.split("<path d=\"")
        .skip(1)
        .map(|rest| {
            let d = &rest[..rest.find('"').unwrap()];
            let nums: Vec<f64> = d
                .split(|c: char| c.is_ascii_alphabetic() || c == ',' || c.is_whitespace())
                .filter(|n| !n.is_empty())
                .map(|n| n.parse().unwrap())
                .collect();
            nums.chunks(2).map(|p| Point::new(p[0], p[1])).collect()
        })
        .collect()
}

/// The `/MediaBox` numbers of `pdf`.
fn media_box(pdf: &[u8]) -> Vec<f64> {
    let text = String::from_utf8_lossy(pdf);
    let at = text.find("/MediaBox [").unwrap() + "/MediaBox [".len();
    let rest = &text[at..];
    rest[..rest.find(']').unwrap()]
        .split_whitespace()
        .map(|n| n.parse().unwrap())
        .collect()
}

#[test]
fn copy_snapshot_moves_to_a_worker() {
    fn send<T: Send + 'static>() {}
    send::<flatcraft_engine::paste::out::CopySnapshot>();
}

#[test]
fn outgoing_holds_only_the_selected_cut_lines_cropped() {
    let d = dirs();
    let mut s = session(&d);
    let dir = tempfile::tempdir().unwrap();
    square_at(&mut s, dir.path(), 20.0, 20.0);
    let b = square_at(&mut s, dir.path(), 100.0, 100.0);
    run(&mut s, "object.select", json!({ "ids": [b] }));
    let out = outgoing(&s, &[]);
    let svg = out.svg.expect("an SVG");
    assert!(svg.contains("width=\"20mm\" height=\"20mm\""), "{svg}");
    assert!(svg.contains(&format!("id=\"object-{b}\"")), "{svg}");
    let paths = svg_points(&svg);
    assert_eq!(paths.len(), 1, "{svg}");
    for p in &paths[0] {
        assert!(
            (-1e-6..=20.0 + 1e-6).contains(&p.x) && (-1e-6..=20.0 + 1e-6).contains(&p.y),
            "{p:?} in {svg}"
        );
    }
    let mb = media_box(&out.pdf.expect("a PDF"));
    let pt = 20.0 * 72.0 / 25.4;
    assert!(
        (mb[2] - pt).abs() < 0.01 && (mb[3] - pt).abs() < 0.01,
        "{mb:?}"
    );
    assert_eq!(out.text, None);
}

#[test]
fn outgoing_has_no_weed_shapes() {
    let d = dirs();
    let mut s = session(&d);
    let dir = tempfile::tempdir().unwrap();
    let a = square_at(&mut s, dir.path(), 100.0, 100.0);
    run(
        &mut s,
        "job.set_weeding",
        json!({ "box": true, "margin_mm": 3.0 }),
    );
    // The export of the same square has the weed box.
    let path = d.out.path().join("weed.svg");
    run(
        &mut s,
        "document.export",
        json!({ "path": path, "format": "svg", "scope": "all" }),
    );
    let exported = std::fs::read_to_string(&path).unwrap();
    assert!(exported.contains("id=\"weed\""), "{exported}");
    let svg = outgoing(&s, &[a]).svg.expect("an SVG");
    assert!(!svg.contains("id=\"weed\""), "{svg}");
    assert_eq!(svg_points(&svg).len(), 1, "{svg}");
}

#[test]
fn outgoing_leaves_out_hidden_and_skipped_objects() {
    let d = dirs();
    let mut s = session(&d);
    let dir = tempfile::tempdir().unwrap();
    let hidden = square_at(&mut s, dir.path(), 20.0, 20.0);
    let skipped = square_at(&mut s, dir.path(), 60.0, 20.0);
    let shown = square_at(&mut s, dir.path(), 100.0, 20.0);
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [hidden], "visible": false }),
    );
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [skipped], "cut": false }),
    );
    let svg = outgoing(&s, &[hidden, skipped, shown]).svg.expect("an SVG");
    assert_eq!(svg_points(&svg).len(), 1, "{svg}");
    assert!(svg.contains(&format!("id=\"object-{shown}\"")), "{svg}");
    assert!(svg.contains("width=\"20mm\" height=\"20mm\""), "{svg}");
    assert_eq!(outgoing(&s, &[hidden]), Outgoing::default());
    assert_eq!(outgoing(&s, &[skipped]), Outgoing::default());
}

#[test]
fn outgoing_svg_pasted_back_gives_the_same_shapes() {
    let d = dirs();
    let mut s = session(&d);
    let dir = tempfile::tempdir().unwrap();
    let a = square_at(&mut s, dir.path(), 100.0, 100.0);
    let svg = outgoing(&s, &[a]).svg.expect("an SVG");
    let back = paste(
        &mut s,
        "svg",
        svg.as_bytes(),
        json!({ "at_mm": [110.0, 110.0] }),
    );
    assert_rings_close(&placed_rings(&s, a), &placed_rings(&s, id_of(&back)), 0.01);
}

#[test]
fn outgoing_svg_names_where_its_shapes_were() {
    let d = dirs();
    let mut s = session(&d);
    let dir = tempfile::tempdir().unwrap();
    let a = square_at(&mut s, dir.path(), 100.0, 60.0);
    let svg = outgoing(&s, &[a]).svg.expect("an SVG");
    let at = flatcraft_engine::paste::out::origin_of(svg.as_bytes()).expect("the origin");
    let b = flatcraft_engine::commands::arrange_bounds(
        s.doc().document.get(ObjectId(a)).unwrap(),
        flatcraft_engine::commands::knife_of(&s),
    )
    .unwrap();
    assert!(
        (at.x - b.x0).abs() < 0.01 && (at.y - b.y0).abs() < 0.01,
        "{at:?} {b:?}"
    );
}

#[test]
fn a_flatcraft_svg_pasted_without_at_mm_goes_back_where_it_was() {
    let d = dirs();
    let dir = tempfile::tempdir().unwrap();
    // Copied in one window...
    let mut one = session(&d);
    let a = square_at(&mut one, dir.path(), 100.0, 60.0);
    let b = square_at(&mut one, dir.path(), 140.0, 90.0);
    let svg = outgoing(&one, &[a, b]).svg.expect("an SVG");
    // ...and pasted in another, at the same place.
    let mut two = session(&d);
    let back = paste(&mut two, "svg", svg.as_bytes(), json!({}));
    let mut want = placed_rings(&one, a);
    want.extend(placed_rings(&one, b));
    let mut got = placed_rings(&two, id_of(&back));
    let key = |r: &Vec<Point>| (r[0].x * 1000.0).round() as i64;
    want.sort_by_key(key);
    got.sort_by_key(key);
    assert_rings_close(&want, &got, 0.01);
    // at_mm still wins.
    let mut three = session(&d);
    let moved = paste(
        &mut three,
        "svg",
        svg.as_bytes(),
        json!({ "at_mm": [30.0, 40.0], "anchor": "top_left" }),
    );
    let r = rect_of(&moved["bounds_mm"]);
    assert!(
        (r[0] - 30.0).abs() < 0.01 && (r[1] - 40.0).abs() < 0.01,
        "{moved}"
    );
}

/// The box of every placed ring point of `ids` in `s`.
fn rings_box(s: &Session, ids: &[u64]) -> [f64; 4] {
    let mut r = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for id in ids {
        for p in placed_rings(s, *id).into_iter().flatten() {
            r = [r[0].min(p.x), r[1].min(p.y), r[2].max(p.x), r[3].max(p.y)];
        }
    }
    r
}

#[test]
fn a_round_trip_of_circles_lands_exactly_where_they_were() {
    const TARGET: &[u8] = include_bytes!("../fixtures/target.svg");
    let d = dirs();
    let dir = tempfile::tempdir().unwrap();
    let mut one = session(&d);
    let t = id_of(&import(&mut one, &file(dir.path(), "target.svg", TARGET)));
    run(
        &mut one,
        "object.move",
        json!({ "ids": [t], "x_mm": 73.3, "y_mm": 41.7 }),
    );
    let sq = square_at(&mut one, dir.path(), 150.0, 120.0);
    let svg = outgoing(&one, &[t, sq]).svg.expect("an SVG");
    let mut two = session(&d);
    let back = id_of(&paste(&mut two, "svg", svg.as_bytes(), json!({})));
    let want = rings_box(&one, &[t, sq]);
    let got = rings_box(&two, &[back]);
    // usvg reads coordinates as f32: 1e-4 mm is that noise at 200 mm.
    assert!(close(got, want, 1e-4), "{got:?} vs {want:?}");
    // The page's 0,0 is the box of the cut lines: the same box.
    let at = flatcraft_engine::paste::out::origin_of(svg.as_bytes()).unwrap();
    assert!(
        (at.x - want[0]).abs() < 1e-9 && (at.y - want[1]).abs() < 1e-9,
        "{at:?} {want:?}"
    );
}

#[test]
fn outgoing_text_lists_the_words_of_text_objects() {
    let d = dirs();
    let mut s = text_session(&d);
    let dir = tempfile::tempdir().unwrap();
    let text = |s: &mut Session, words: &str, y: f64| {
        id_of(&run(
            s,
            "object.text",
            json!({ "text": words, "at": { "x": 10.0, "y": y } }),
        ))
    };
    let a = text(&mut s, "A", 10.0);
    let bc = text(&mut s, "B\nC", 60.0);
    let sq = square_at(&mut s, dir.path(), 100.0, 100.0);
    // Document order, whatever order the ids come in.
    let out = outgoing(&s, &[sq, bc, a]);
    assert_eq!(out.text.as_deref(), Some("A\n\nB\nC"));
    assert!(out.svg.is_some() && out.pdf.is_some());
    // A square alone has no words.
    assert_eq!(outgoing(&s, &[sq]).text, None);
}

#[test]
fn outgoing_without_a_plotter_has_no_shapes_but_no_error() {
    let d = dirs();
    let mut s = text_session(&d);
    let a = id_of(&run(
        &mut s,
        "object.text",
        json!({ "text": "A", "at": { "x": 10.0, "y": 10.0 } }),
    ));
    s.doc_mut().document.job.plotter_id = "gone".into();
    let out = outgoing(&s, &[a]);
    assert_eq!(out.svg, None);
    assert_eq!(out.pdf, None);
    assert_eq!(out.text.as_deref(), Some("A"));
}

#[test]
fn a_text_greyed_by_its_outline_still_gives_its_words() {
    let d = dirs();
    let mut s = text_session(&d);
    let a = id_of(&run(
        &mut s,
        "object.text",
        json!({ "text": "A", "at": { "x": 10.0, "y": 10.0 } }),
    ));
    let b = id_of(&run(
        &mut s,
        "object.text",
        json!({ "text": "B", "at": { "x": 10.0, "y": 60.0 } }),
    ));
    run(
        &mut s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 3 }),
    );
    let st = run(&mut s, "document.state", json!({}));
    let src = st["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"].as_u64() == Some(a))
        .unwrap();
    assert_eq!(src["cut_by_outline"], true, "{src}");
    // The words follow what the person sees; the shapes follow the cut.
    let out = outgoing(&s, &[a]);
    assert_eq!(out.text.as_deref(), Some("A"));
    assert_eq!(out.svg, None);
    // A text the person set to Skip gives no words.
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [b], "cut": false }),
    );
    assert_eq!(outgoing(&s, &[a, b]).text.as_deref(), Some("A"));
}

#[test]
fn a_hidden_text_gives_no_words() {
    let d = dirs();
    let mut s = text_session(&d);
    let a = id_of(&run(
        &mut s,
        "object.text",
        json!({ "text": "A", "at": { "x": 10.0, "y": 10.0 } }),
    ));
    assert_eq!(outgoing(&s, &[a]).text.as_deref(), Some("A"));
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [a], "visible": false }),
    );
    assert_eq!(outgoing(&s, &[a]), Outgoing::default());
}
