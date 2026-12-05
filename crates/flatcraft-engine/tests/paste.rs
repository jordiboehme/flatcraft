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
