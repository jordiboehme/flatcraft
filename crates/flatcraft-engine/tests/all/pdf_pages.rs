//! A saved PDF object keeps its page and its size rule, and a DXF drawing
//! is refused as long as it cannot be read.

use std::path::Path;
use std::sync::{Arc, Mutex};

use flatcraft_core::document::{Document, JobSettings, ObjectId, Source, SourceLink};
use flatcraft_core::project;
use flatcraft_engine::session::{Origin, Session};
use flatcraft_engine::unlocked;
use flatcraft_import::pdf::testing::pages_pdf;
use serde_json::{Value, json};
use sha2::Digest;

use crate::common::{Dirs, dirs, run, session};

const BOX: &str = "/MediaBox [0 0 200 200]";
const POINT: f64 = 25.4 / 72.0;

/// A file with one rectangle a page, `widths` points wide.
fn file(widths: &[u32]) -> Arc<[u8]> {
    let content: Vec<String> = widths
        .iter()
        .map(|w| format!("20 20 {w} 30 re S"))
        .collect();
    let pages: Vec<(&str, &[u8])> = content.iter().map(|c| (BOX, c.as_bytes())).collect();
    pages_pdf(&pages, &[]).into()
}

fn pdf(bytes: &Arc<[u8]>, page: u32, real_size: bool) -> Source {
    Source::Pdf {
        name: "s.pdf".into(),
        bytes: bytes.clone(),
        page,
        real_size,
    }
}

/// The path of a saved project with one object for each of `sources`.
fn saved(d: &Dirs, sources: Vec<(Source, Option<SourceLink>)>) -> std::path::PathBuf {
    let mut doc = Document::new(JobSettings::single("cameo2", "cardstock-light", "a4"));
    for (i, (source, link)) in sources.into_iter().enumerate() {
        let id = doc.add(format!("o{i}"), source, vec![]);
        doc.get_mut(id).unwrap().link = link;
    }
    let path = d.out.path().join("p.flatcraft");
    project::save(&doc, &path).unwrap();
    path
}

fn open(s: &mut Session, path: &Path) -> Value {
    run(s, "project.open", json!({ "path": path }))
}

fn widths(s: &Session) -> Vec<f64> {
    let objects = &s.doc().document.objects;
    objects.iter().map(|o| o.local_bounds.width()).collect()
}

fn near(got: &[f64], points: &[f64]) {
    let want: Vec<f64> = points.iter().map(|p| p * POINT).collect();
    assert_eq!(got.len(), want.len(), "{got:?}");
    for (g, w) in got.iter().zip(&want) {
        assert!((g - w).abs() < 0.01, "{got:?} instead of {want:?}");
    }
}

#[test]
fn every_object_opens_with_its_own_page() {
    let d = dirs();
    let bytes = file(&[50, 80, 110]);
    let path = saved(
        &d,
        [2, 0, 1]
            .map(|p| (pdf(&bytes, p, false), None))
            .into_iter()
            .collect(),
    );
    let mut s = session(&d);
    open(&mut s, &path);
    near(&widths(&s), &[110.0, 50.0, 80.0]);
    // The same off the session lock, where the slow steps are recorded.
    let s = Mutex::new(session(&d));
    unlocked::execute(&s, "project.open", json!({ "path": path }), Origin::User).unwrap();
    near(&widths(&s.lock().unwrap()), &[110.0, 50.0, 80.0]);
}

#[test]
fn only_a_marked_object_takes_the_unit_of_its_page() {
    let d = dirs();
    let bytes: Arc<[u8]> = pages_pdf(
        &[(
            "/MediaBox [0 0 200 200] /UserUnit 2",
            b"20 20 50 30 re S" as &[u8],
        )],
        &[],
    )
    .into();
    let path = saved(
        &d,
        vec![(pdf(&bytes, 0, false), None), (pdf(&bytes, 0, true), None)],
    );
    let mut s = session(&d);
    open(&mut s, &path);
    near(&widths(&s), &[50.0, 100.0]);
}

#[test]
fn reload_reads_the_same_page_again() {
    let d = dirs();
    let bytes = file(&[50, 80]);
    let linked = d.out.path().join("s.pdf");
    std::fs::write(&linked, &bytes).unwrap();
    let link = SourceLink {
        path: linked.clone(),
        relative: None,
        sha256: sha2::Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
        modified: None,
        anchor_dir: None,
    };
    let path = saved(&d, vec![(pdf(&bytes, 1, false), Some(link))]);
    let mut s = session(&d);
    open(&mut s, &path);

    std::fs::write(&linked, file(&[50, 140])).unwrap();
    let reply = run(&mut s, "object.reload", json!({}));
    near(&widths(&s), &[140.0]);
    // It is not "the first one" that was taken.
    assert_eq!(reply["warnings"], json!([]));

    std::fs::write(&linked, file(&[60])).unwrap();
    let reply = run(&mut s, "object.reload", json!({}));
    near(&widths(&s), &[140.0]);
    let warnings = reply["warnings"].to_string();
    assert!(
        warnings.contains("The PDF has no page 2, it has only 1 page"),
        "{warnings}"
    );
}

#[test]
fn two_pages_are_no_copies_of_each_other() {
    let d = dirs();
    let bytes = file(&[50, 80]);
    let path = saved(
        &d,
        vec![(pdf(&bytes, 0, false), None), (pdf(&bytes, 1, false), None)],
    );
    let mut s = session(&d);
    open(&mut s, &path);
    let ids: Vec<ObjectId> = s.doc().document.objects.iter().map(|o| o.id).collect();
    let e = s
        .execute(
            "object.link",
            json!({ "ids": [ids[0].0, ids[1].0] }),
            Origin::User,
        )
        .unwrap_err();
    assert!(
        e.to_string().contains(
            "only copies of the same SVG or image, or of the same page of a PDF, can be linked"
        ),
        "{e}"
    );
    near(&widths(&s), &[50.0, 80.0]);
}

#[test]
fn a_dxf_says_that_it_cannot_be_read_yet() {
    let d = dirs();
    let dxf = Source::Dxf {
        name: "d.dxf".into(),
        bytes: b"0\nEOF\n".to_vec().into(),
        unit: None,
    };
    let path = saved(&d, vec![(dxf, None)]);
    let mut s = session(&d);
    let reply = open(&mut s, &path);
    assert_eq!(
        reply["warnings"],
        json!(["o0: cannot rebuild the shape: DXF drawings cannot be read yet."])
    );
}
