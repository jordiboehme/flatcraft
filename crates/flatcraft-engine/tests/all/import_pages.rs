//! Importing the pages of a PDF or an Illustrator file, and reading the
//! same page again.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use flatcraft_core::document::{Object, Source};
use flatcraft_engine::commands::object::NO_PDF_INSIDE;
use flatcraft_engine::commands::sources::{FileKind, IMPORT_TYPES, is_importable};
use flatcraft_engine::session::{Origin, Session, UnlockedHook};
use flatcraft_engine::unlocked;
use flatcraft_import::pdf::testing::pages_pdf;
use serde_json::{Value, json};

use crate::common::{Dirs, dirs, run, session};

const BOX: &str = "/MediaBox [0 0 200 200]";
const POINT: f64 = 25.4 / 72.0;
const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><rect x="2" y="2" width="5" height="5"/></svg>"#;

/// A rectangle `w` points wide.
fn rect(w: u32) -> String {
    format!("20 20 {w} 30 re S")
}

/// A file whose pages are `(entries, content)`.
fn pdf(pages: &[(&str, String)]) -> Vec<u8> {
    let pages: Vec<(&str, &[u8])> = pages.iter().map(|(e, c)| (*e, c.as_bytes())).collect();
    pages_pdf(&pages, &[])
}

/// A file with one rectangle a page, `widths` points wide; 0 is an empty
/// page.
fn file(widths: &[u32]) -> Vec<u8> {
    let page = |w: &u32| (BOX, if *w == 0 { String::new() } else { rect(*w) });
    pdf(&widths.iter().map(page).collect::<Vec<_>>())
}

fn write(d: &Dirs, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
    let path = d.out.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn objects(s: &Session) -> &[Object] {
    &s.doc().document.objects
}

fn names(s: &Session) -> Vec<&str> {
    objects(s).iter().map(|o| o.name.as_str()).collect()
}

/// The widths of all objects, in points.
fn widths(s: &Session) -> Vec<f64> {
    let width = |o: &Object| (o.local_bounds.width() / POINT * 100.0).round() / 100.0;
    objects(s).iter().map(width).collect()
}

/// The page (from 0) and the size rule of every object.
fn pages(s: &Session) -> Vec<(u32, bool)> {
    let page = |o: &Object| match &o.source {
        Source::Pdf {
            page, real_size, ..
        } => (*page, *real_size),
        other => panic!("not a PDF source: {other:?}"),
    };
    objects(s).iter().map(page).collect()
}

fn texts(v: &Value) -> Vec<String> {
    let text = |w: &Value| w.as_str().unwrap().to_string();
    v.as_array().unwrap().iter().map(text).collect()
}

fn import(s: &mut Session, path: &Path, pages: Value) -> Value {
    run(s, "object.import", json!({ "path": path, "pages": pages }))
}

/// The error of an import, which changed nothing.
#[track_caller]
fn refused(s: &mut Session, params: Value) -> String {
    let before = (objects(s).len(), s.doc().undo.undo_len(), s.doc().dirty);
    let e = s
        .execute("object.import", params, Origin::User)
        .unwrap_err()
        .to_string();
    let after = (objects(s).len(), s.doc().undo.undo_len(), s.doc().dirty);
    assert_eq!(before, after, "{e}");
    e
}

#[test]
fn all_pages_are_objects() {
    let d = dirs();
    let mut s = session(&d);
    let path = write(&d, "space-stickers.pdf", file(&[50, 80, 110]));
    let undo = s.doc().undo.undo_len();
    let r = import(&mut s, &path, json!("all"));
    assert_eq!(
        names(&s),
        [
            "space-stickers - page 1",
            "space-stickers - page 2",
            "space-stickers - page 3"
        ]
    );
    assert_eq!(widths(&s), [50.0, 80.0, 110.0]);
    assert_eq!(pages(&s), [(0, false), (1, false), (2, false)]);
    // One undo step, all of them selected.
    assert_eq!(s.doc().undo.undo_len(), undo + 1);
    assert_eq!(s.doc().selection.len(), 3);
    // The reply of an import of several files.
    let ids: Vec<u64> = objects(&s).iter().map(|o| o.id.0).collect();
    assert_eq!(r["imported"], json!(ids), "{r}");
    assert_eq!(
        (&r["failed"], &r["warnings"]),
        (&json!([]), &json!([])),
        "{r}"
    );
    assert_eq!(r["report"]["shapes"], 3, "{r}");
    // The pages share the bytes of the file, and each is linked to it.
    let bytes = |o: &Object| match &o.source {
        Source::Pdf { bytes, .. } => bytes.clone(),
        other => panic!("{other:?}"),
    };
    let first = bytes(&objects(&s)[0]);
    assert!(objects(&s).iter().all(|o| Arc::ptr_eq(&bytes(o), &first)));
    assert!(objects(&s).iter().all(|o| o.link.is_some()));
    run(&mut s, "edit.undo", json!({}));
    assert!(objects(&s).is_empty());
}

/// Off the session lock, as the window and the MCP server run it: the slow
/// steps are recorded, and replayed when the document changed meanwhile.
#[test]
fn all_pages_land_in_a_document_that_changed_meanwhile() {
    let d = dirs();
    let mut s = session(&d);
    let art = write(&d, "art.svg", SVG);
    let id = run(&mut s, "object.import", json!({ "path": art }))["id"].clone();
    let calls = Arc::new(AtomicUsize::new(0));
    let s = Arc::new(Mutex::new(s));
    let (session, counted) = (Arc::downgrade(&s), calls.clone());
    s.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(move |_: &str| {
        counted.fetch_add(1, Ordering::SeqCst);
        let s = session.upgrade().unwrap();
        let params = json!({ "ids": [id], "dx_mm": 1.0 });
        run(&mut s.lock().unwrap(), "object.move", params);
    })));
    let path = write(&d, "p.pdf", file(&[50, 0, 110]));
    let r = unlocked::execute(
        &s,
        "object.import",
        json!({ "path": path, "pages": "all" }),
        Origin::Agent,
    )
    .unwrap();
    assert_eq!(r["imported"].as_array().unwrap().len(), 2, "{r}");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        names(&s.lock().unwrap()),
        ["art", "p - page 1", "p - page 3"]
    );
}

#[test]
fn picked_pages_come_in_their_order_and_once() {
    let d = dirs();
    let mut s = session(&d);
    let path = write(&d, "p.pdf", file(&[50, 80, 110]));
    import(&mut s, &path, json!([3, 1, 3]));
    assert_eq!(names(&s), ["p - page 3", "p - page 1"]);
    // A file of one page keeps its name.
    let one = write(&d, "one.pdf", file(&[60]));
    let r = import(&mut s, &one, json!([1]));
    assert_eq!(r["imported"].as_array().unwrap().len(), 1, "{r}");
    assert_eq!(names(&s)[2], "one");
}

#[test]
fn several_files_with_their_own_pages_are_one_import() {
    let d = dirs();
    let mut s = session(&d);
    let a = write(&d, "a.pdf", file(&[50, 80, 110]));
    let b = write(&d, "b.pdf", file(&[60, 90]));
    let c = write(&d, "c.svg", SVG);
    let gone = d.out.path().join("gone.pdf");
    let undo = s.doc().undo.undo_len();
    let r = run(
        &mut s,
        "object.import",
        json!({ "files": [
            { "path": a, "pages": [2, 3] },
            { "path": gone, "pages": "all" },
            { "path": b },
            { "path": c },
        ]}),
    );
    // Without pages it is the first one, named as the file, as with paths.
    assert_eq!(names(&s), ["a - page 2", "a - page 3", "b", "c"]);
    assert_eq!(s.doc().undo.undo_len(), undo + 1);
    assert_eq!(s.doc().selection.len(), 4);
    assert_eq!(r["failed"].as_array().unwrap().len(), 1, "{r}");
    assert_eq!(r["failed"][0]["path"], json!(gone));
    assert_eq!(
        texts(&r["warnings"]),
        [format!(
            "{}: This PDF has 2 pages. FlatCraft took the first one.",
            b.display()
        )]
    );
    // For paths, pages counts for every file.
    let mut s = session(&d);
    run(
        &mut s,
        "object.import",
        json!({ "paths": [a, c, b], "pages": "all" }),
    );
    assert_eq!(objects(&s).len(), 3 + 1 + 2);
}

#[test]
fn without_pages_it_is_the_first_with_the_warning() {
    let d = dirs();
    let mut s = session(&d);
    let path = write(&d, "p.pdf", file(&[50, 80, 110]));
    let r = run(&mut s, "object.import", json!({ "path": path }));
    assert_eq!(r["id"], json!(objects(&s)[0].id.0), "{r}");
    assert_eq!(
        texts(&r["warnings"]),
        ["This PDF has 3 pages. FlatCraft took the first one."]
    );
    assert_eq!(names(&s), ["p"]);
    assert_eq!(pages(&s), [(0, false)]);
}

#[test]
fn a_page_that_does_not_exist_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    let three = write(&d, "three.pdf", file(&[50, 80, 110]));
    let one = write(&d, "one.pdf", file(&[60]));
    let svg = write(&d, "c.svg", SVG);
    let e = refused(&mut s, json!({ "path": three, "pages": [1, 4] }));
    assert!(
        e.contains("The PDF has no page 4, it has only 3 pages.") && e.contains("three.pdf"),
        "{e}"
    );
    // Also after files that did import: no half import.
    let e = refused(
        &mut s,
        json!({ "files": [{ "path": one }, { "path": three, "pages": [9] }] }),
    );
    assert!(e.contains("has no page 9"), "{e}");
    let e = refused(&mut s, json!({ "path": svg, "pages": [2] }));
    assert!(
        e.contains("Only a PDF or an Illustrator file has pages"),
        "{e}"
    );
    for (pages, why) in [
        (json!([0]), "Pages count from 1"),
        (json!([1, 0]), "Pages count from 1"),
        (json!([]), "pages is empty"),
        (
            json!("some"),
            "pages must be \"all\" or a list of page numbers",
        ),
        (
            json!([1.5]),
            "pages must be \"all\" or a list of page numbers",
        ),
    ] {
        let e = refused(&mut s, json!({ "path": three, "pages": pages }));
        assert!(e.contains(why), "{pages}: {e}");
    }
}

#[test]
fn exactly_one_of_path_paths_and_files() {
    let d = dirs();
    let mut s = session(&d);
    let path = write(&d, "p.pdf", file(&[50, 80]));
    let entry = json!([{ "path": path }]);
    for params in [
        json!({}),
        json!({ "files": [] }),
        json!({ "path": path, "paths": [path] }),
        json!({ "path": path, "files": entry }),
        json!({ "paths": [path], "files": entry }),
    ] {
        let e = refused(&mut s, params.clone());
        assert!(
            e.contains("exactly one of path, paths and files"),
            "{params}: {e}"
        );
    }
    let e = refused(&mut s, json!({ "files": entry, "pages": "all" }));
    assert!(e.contains("each entry of files"), "{e}");
}

#[test]
fn a_broken_page_is_named_the_others_come() {
    let d = dirs();
    let mut s = session(&d);
    // Page 2 is wider than 100 m.
    let bytes = pdf(&[
        (BOX, rect(50)),
        ("/MediaBox [0 0 300000 100]", rect(80)),
        (BOX, rect(110)),
    ]);
    let path = write(&d, "p.pdf", &bytes);
    let r = import(&mut s, &path, json!("all"));
    assert_eq!(names(&s), ["p - page 1", "p - page 3"]);
    let failed = r["failed"].as_array().unwrap();
    assert_eq!(failed.len(), 1, "{r}");
    assert_eq!(failed[0]["path"], json!(path));
    assert_eq!(failed[0]["page"], 2);
    let reason = failed[0]["reason"].as_str().unwrap();
    assert!(
        reason.contains("page 2: ") && reason.contains("the size of its page cannot be read"),
        "{reason}"
    );
    // Only the broken one: nothing changes, and it is no error.
    let undo = s.doc().undo.undo_len();
    let r = import(&mut s, &path, json!([2]));
    assert_eq!(r["imported"], json!([]), "{r}");
    assert_eq!(r["failed"][0]["page"], 2, "{r}");
    assert_eq!(s.doc().undo.undo_len(), undo);
}

/// The curve of a damaged page is larger than any mat by far. It is refused
/// before its points are counted, which takes long, and only that page.
#[test]
fn a_page_of_an_endless_size_is_named_the_others_come() {
    let d = dirs();
    let mut s = session(&d);
    let huge = "q -99999999999999999999.5 0 0 0.5 10 10 cm 20 20 m 90 20 120 80 60 90 c h f Q";
    let bytes = pdf(&[(BOX, rect(30)), (BOX, huge.into()), (BOX, rect(50))]);
    let path = write(&d, "endless.pdf", bytes);
    let out = import(&mut s, &path, json!("all"));
    assert_eq!(names(&s), ["endless - page 1", "endless - page 3"]);
    assert_eq!(out["failed"][0]["page"], 2, "{out}");
    let reason = out["failed"][0]["reason"].as_str().unwrap();
    assert!(reason.contains("over 1 km in size"), "{reason}");
    assert!(out["failed"][1].is_null(), "{out}");
}

/// A page that no place on the mat can hold is named, and only that one:
/// under 1 km it comes in.
#[test]
fn a_page_over_1_km_is_named_the_others_come() {
    // Points of a metre.
    let long = |m: f64| format!("20 20 {:.0} 30 re S", m * 72_000.0 / 25.4);
    for (m, fits) in [(900.0, true), (1500.0, false), (2500.0, false)] {
        let d = dirs();
        let mut s = session(&d);
        let bytes = pdf(&[(BOX, rect(30)), (BOX, long(m)), (BOX, rect(50))]);
        let path = write(&d, "long.pdf", bytes);
        let undo = s.doc().undo.undo_len();
        let out = import(&mut s, &path, json!("all"));
        assert_eq!(s.doc().undo.undo_len(), undo + 1);
        assert_eq!(objects(&s).len(), if fits { 3 } else { 2 }, "{m}: {out}");
        let failed = out["failed"].as_array().unwrap();
        assert_eq!(failed.len(), usize::from(!fits), "{m}: {out}");
        let why = "This drawing is over 1 km in size. Check its size in the app you made it with, then try again.";
        if !fits {
            assert_eq!(failed[0]["page"], 2);
            assert!(
                failed[0]["reason"].as_str().unwrap().ends_with(why),
                "{out}"
            );
        }
        assert_eq!(s.doc().selection.len(), objects(&s).len());

        // The same words for a file of its own.
        let one = write(&d, "one.pdf", pdf(&[(BOX, long(m))]));
        let said = s.execute("object.import", json!({ "path": one }), Origin::User);
        match said {
            Ok(_) => assert!(fits, "{m}"),
            Err(e) => assert!(!fits && e.to_string().ends_with(why), "{m}: {e}"),
        }
    }
}

/// Only such a page: nothing comes in, so there is no undo step and the
/// document does not count as changed.
#[test]
fn only_a_page_over_1_km_changes_nothing() {
    let d = dirs();
    let mut s = session(&d);
    let long = format!("20 20 {:.0} 30 re S", 1500.0 * 72_000.0 / 25.4);
    let path = write(&d, "long.pdf", pdf(&[(BOX, rect(30)), (BOX, long)]));
    let out = import(&mut s, &path, json!([2]));
    assert_eq!(out["imported"], json!([]), "{out}");
    assert_eq!(out["failed"][0]["page"], 2, "{out}");
    assert_eq!((s.doc().undo.undo_len(), s.doc().dirty), (0, false));
}

#[test]
fn a_file_that_cannot_be_read_fails_as_without_pages() {
    let d = dirs();
    let mut s = session(&d);
    let bad = write(&d, "bad.pdf", "no PDF at all");
    let alone = refused(&mut s, json!({ "path": bad }));
    assert_eq!(
        refused(&mut s, json!({ "path": bad, "pages": "all" })),
        alone
    );
}

#[test]
fn a_file_of_too_many_pages_is_refused_as_a_whole() {
    let d = dirs();
    let mut s = session(&d);
    let path = write(&d, "p.pdf", file(&vec![50; 2001]));
    let e = refused(&mut s, json!({ "path": path, "pages": "all" }));
    let why = "FlatCraft imports up to 2000 pages of a file at once. Pick fewer pages.";
    assert!(e.contains(why), "{e}");
    let many: Vec<u32> = (1..=2001).collect();
    let e = refused(&mut s, json!({ "path": path, "pages": many }));
    assert!(e.contains(why), "{e}");
    import(&mut s, &path, json!([2001]));
    assert_eq!(names(&s), ["p - page 2001"]);
}

#[test]
fn empty_pages_are_left_out_and_named() {
    let d = dirs();
    let mut s = session(&d);
    let path = write(&d, "p.pdf", file(&[0, 50, 0, 80, 0]));
    let r = import(&mut s, &path, json!("all"));
    assert_eq!(names(&s), ["p - page 2", "p - page 4"]);
    let shown = path.display();
    assert_eq!(
        texts(&r["warnings"]),
        [format!(
            "{shown}: Pages 1, 3 and 5 are empty, so they were left out."
        )]
    );
    assert_eq!(r["failed"], json!([]));
    let r = import(&mut s, &path, json!([3]));
    assert_eq!(r["imported"], json!([]));
    assert_eq!(
        texts(&r["warnings"]),
        [format!("{shown}: Page 3 is empty, so it was left out.")]
    );
    assert_eq!(objects(&s).len(), 2);
    // A page with only a picture is not empty, but nothing on it is cut.
    let picture = "q 80 0 0 80 10 10 cm BI /W 1 /H 1 /CS /G /BPC 8 ID \u{1} EI Q";
    let path = write(
        &d,
        "q.pdf",
        pdf(&[(BOX, picture.to_string()), (BOX, rect(50))]),
    );
    let r = import(&mut s, &path, json!("all"));
    assert_eq!(
        texts(&r["warnings"]),
        [format!(
            "{}: Page 1 has only pictures and no lines to cut, so it was left out.",
            path.display()
        )]
    );
}

/// The unit of a page counts for new objects, and only then the object
/// remembers it.
#[test]
fn a_page_with_a_unit_comes_in_its_true_size() {
    let d = dirs();
    let mut s = session(&d);
    let two = format!("{BOX} /UserUnit 2");
    let bytes = pdf(&[(&two, rect(50)), (BOX, rect(50))]);
    let path = write(&d, "p.pdf", bytes);
    run(&mut s, "object.import", json!({ "path": path }));
    import(&mut s, &path, json!("all"));
    assert_eq!(widths(&s), [100.0, 100.0, 50.0]);
    assert_eq!(pages(&s), [(0, true), (0, true), (1, false)]);
}

#[test]
fn an_ai_file_is_read_through_its_pdf() {
    assert!(is_importable(Path::new("a.AI")));
    let ai = IMPORT_TYPES
        .iter()
        .find(|t| t.extensions == ["ai"])
        .unwrap();
    assert_eq!((ai.name, ai.kind), ("Illustrator", FileKind::Pdf));
    let d = dirs();
    let mut s = session(&d);
    let path = write(&d, "art.ai", file(&[50, 80]));
    import(&mut s, &path, json!("all"));
    assert_eq!(names(&s), ["art - page 1", "art - page 2"]);
    assert_eq!(widths(&s), [50.0, 80.0]);
    run(&mut s, "object.import", json!({ "path": path }));
    assert_eq!(names(&s)[2], "art");
}

/// Illustrator's own format is PostScript in old files. Newer ones are a PDF
/// that only says there is none, as text on its one page.
#[test]
fn an_ai_file_without_a_pdf_says_what_to_do() {
    assert_eq!(
        NO_PDF_INSIDE,
        "This Illustrator file has no PDF inside. In Illustrator, save it again with \"Create PDF Compatible File\" switched on, or save it as SVG or PDF."
    );
    let d = dirs();
    let mut s = session(&d);
    let resources =
        "/Resources << /Font << /H << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>";
    let page = format!("{BOX} {resources}");
    let says = "BT /H 9 Tf 5 90 Td (This is an Adobe\\256 Illustrator\\256 File that was ) Tj 0 -9 Td [(sa) 20 (ved without PDF )] TJ (Content.) Tj ET";
    for (name, bytes) in [
        ("old.ai", b"%!PS-Adobe-3.0\n%%Creator: x\n".to_vec()),
        ("new.ai", pdf(&[(&page, says.to_string())])),
    ] {
        let path = write(&d, name, bytes);
        for params in [
            json!({ "path": path }),
            json!({ "path": path, "pages": "all" }),
        ] {
            let e = refused(&mut s, params);
            assert!(e.contains(NO_PDF_INSIDE) && e.contains(name), "{e}");
        }
        let r = run(&mut s, "object.import", json!({ "paths": [path] }));
        let reason = r["failed"][0]["reason"].as_str().unwrap();
        assert!(reason.contains(NO_PDF_INSIDE), "{reason}");
    }
    // A PDF that is broken is still just that.
    let path = write(&d, "b.pdf", "%!PS-Adobe-3.0\n");
    let e = refused(&mut s, json!({ "path": path }));
    assert!(!e.contains("Illustrator"), "{e}");
}

#[test]
fn reload_reads_the_same_page() {
    let d = dirs();
    let mut s = session(&d);
    let path = write(&d, "p.pdf", file(&[50, 80, 110]));
    import(&mut s, &path, json!("all"));
    write(&d, "p.pdf", file(&[60, 90, 120, 150]));
    let r = run(&mut s, "object.reload", json!({}));
    assert_eq!(r["reloaded"].as_array().unwrap().len(), 3, "{r}");
    assert_eq!(widths(&s), [60.0, 90.0, 120.0]);
    assert_eq!(pages(&s), [(0, false), (1, false), (2, false)]);
    // Nothing was "taken": every object has its page.
    assert_eq!(r["warnings"], json!([]));
}

#[test]
fn reload_with_fewer_pages_changes_nothing() {
    let d = dirs();
    let mut s = session(&d);
    let path = write(&d, "p.pdf", file(&[50, 80]));
    import(&mut s, &path, json!([2]));
    let state = |s: &Session| {
        let o = &objects(s)[0];
        (serde_json::to_value(o).unwrap(), o.geometry.clone())
    };
    let before = state(&s);
    let id = objects(&s)[0].id.0;
    write(&d, "p.pdf", file(&[60]));
    let undo = s.doc().undo.undo_len();
    let r = run(&mut s, "object.reload", json!({}));
    assert_eq!(r["failed"], json!([id]), "{r}");
    let warnings = texts(&r["warnings"]);
    assert!(
        warnings[0].contains("The PDF has no page 2, it has only 1 page.")
            && warnings[0].contains("the object was kept as it was"),
        "{warnings:?}"
    );
    let after = state(&s);
    assert!(before.0 == after.0 && Arc::ptr_eq(&before.1, &after.1));
    assert_eq!(s.doc().undo.undo_len(), undo);
}

/// The size rule is decided again from the new file, unless the object is
/// one of a page with a unit that never counted.
#[test]
fn reload_takes_a_unit_the_page_has_now() {
    let d = dirs();
    let mut s = session(&d);
    let unit = |u: &str, w| pdf(&[(&format!("{BOX} {u}"), rect(w))]);
    let path = write(&d, "p.pdf", unit("", 50));
    run(&mut s, "object.import", json!({ "path": path }));
    for (bytes, width, real_size) in [
        (unit("/UserUnit 2", 50), 100.0, true),
        (unit("/UserUnit 3", 50), 150.0, true),
        (unit("", 60), 60.0, false),
    ] {
        write(&d, "p.pdf", bytes);
        run(&mut s, "object.reload", json!({}));
        assert_eq!(widths(&s), [width]);
        assert_eq!(pages(&s), [(0, real_size)]);
    }
    // As 0.5.0 saved it: a page with a unit, not counted.
    let id = objects(&s)[0].id;
    let old: Arc<[u8]> = unit("/UserUnit 2", 50).into();
    let o = s.doc_mut().document.get_mut(id).unwrap();
    o.source = Source::Pdf {
        name: "p".into(),
        bytes: old,
        page: 0,
        real_size: false,
    };
    write(&d, "p.pdf", unit("/UserUnit 2", 70));
    run(&mut s, "object.reload", json!({}));
    assert_eq!(widths(&s), [70.0]);
    assert_eq!(pages(&s), [(0, false)]);
}

#[test]
fn relink_takes_ai_and_pdf() {
    let d = dirs();
    let mut s = session(&d);
    let first = write(&d, "p.pdf", file(&[50, 80]));
    import(&mut s, &first, json!([2]));
    let id = objects(&s)[0].id.0;
    for (name, w) in [("q.ai", 90), ("r.pdf", 100)] {
        let path = write(&d, name, file(&[50, w]));
        let r = run(&mut s, "object.relink", json!({ "id": id, "path": path }));
        assert_eq!(r["reloaded"], json!([id]), "{r}");
        assert_eq!(r["warnings"], json!([]), "{r}");
        assert_eq!(widths(&s), [f64::from(w)]);
        assert_eq!(pages(&s), [(1, false)]);
        assert_eq!(objects(&s)[0].link.as_ref().unwrap().path, path);
        // The link is followed whatever the extension.
        write(&d, name, file(&[50, w + 5]));
        run(&mut s, "object.reload", json!({}));
        assert_eq!(widths(&s), [f64::from(w + 5)]);
    }
    let relink = |s: &mut Session, path: &Path| {
        s.execute(
            "object.relink",
            json!({ "id": id, "path": path }),
            Origin::User,
        )
        .unwrap_err()
        .to_string()
    };
    let e = relink(&mut s, &write(&d, "c.svg", SVG));
    assert!(e.contains("a PDF; pick a .pdf or .ai file"), "{e}");
    let e = relink(&mut s, &write(&d, "old.ai", "%!PS-Adobe-3.0\n"));
    assert!(e.contains(NO_PDF_INSIDE), "{e}");
    let e = relink(&mut s, &write(&d, "short.ai", file(&[50])));
    assert!(e.contains("has no page 2"), "{e}");
    assert_eq!(widths(&s), [105.0]);
}

/// The pages of a file lie on one spot until they are laid out, so the
/// import does not compare them with each other. It does compare them with
/// the design, and `document.check` compares all.
#[test]
fn the_report_does_not_compare_the_pages_of_a_file() {
    let d = dirs();
    let mut s = session(&d);
    let art = write(&d, "art.svg", SVG);
    let art = run(&mut s, "object.import", json!({ "path": art }))["id"].clone();
    // The box of page 1 crosses the art, wherever the pages are put.
    let path = write(&d, "p.pdf", file(&[50, 80]));
    let pairs = |r: &Value| -> Vec<Value> {
        let issues = r["report"]["issues"].as_array().unwrap();
        let ids = issues.iter().map(|i| i["object_ids"].clone());
        ids.filter(|ids| ids.as_array().unwrap().len() == 2)
            .collect()
    };
    let r = import(&mut s, &path, json!("all"));
    let (one, two) = (r["imported"][0].clone(), r["imported"][1].clone());
    assert_eq!(pairs(&r), Vec::<Value>::new(), "{r}");
    let r = run(&mut s, "document.check", json!({}));
    let all = json!({ "report": r });
    assert_eq!(pairs(&all), [json!([one, two])], "{r}");
    // Now the art lies on them.
    run(&mut s, "edit.undo", json!({}));
    let to = json!({ "ids": [art], "dx_mm": 4.0, "dy_mm": 50.0 });
    run(&mut s, "object.move", to);
    let r = import(&mut s, &path, json!("all"));
    let (one, two) = (r["imported"][0].clone(), r["imported"][1].clone());
    assert_eq!(pairs(&r), [json!([art, one]), json!([art, two])], "{r}");
    // Beside the design they still lie on one spot.
    run(&mut s, "edit.undo", json!({}));
    let r = run(
        &mut s,
        "object.import",
        json!({ "path": path, "pages": "all", "place": "beside" }),
    );
    assert_eq!(r["placed_beside"], true, "{r}");
    assert_eq!(pairs(&r), Vec::<Value>::new(), "{r}");
    // Two files are compared as ever.
    run(&mut s, "edit.undo", json!({}));
    let other = write(&d, "q.pdf", file(&[60]));
    let r = run(
        &mut s,
        "object.import",
        json!({ "files": [{ "path": path, "pages": "all" }, { "path": other }], "place": "beside" }),
    );
    assert_eq!(pairs(&r).len(), 2, "{r}");
}
