//! Long commands off the session lock (`flatcraft_engine::unlocked`): the
//! lock is free while they compute, a result built on an older document
//! is never stored, and the results are the same as under the lock.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};

use flatcraft_device::ProfileStore;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{CommandError, Origin, Session, UnlockedHook};
use flatcraft_engine::unlocked::{self, changed_error};
use serde_json::{Value, json};

type Shared = Arc<Mutex<Session>>;

/// A session whose config dir is `dir/config`, so agents may write to
/// `dir`.
fn session(dir: &std::path::Path) -> Session {
    let config = dir.join("config");
    let profiles = ProfileStore::load(&config).unwrap();
    flatcraft_engine::machines::Machines::seeded(Some(dir.join("output")))
        .save(&config)
        .unwrap();
    let prefs = Preferences::default();
    Session::new(profiles, prefs, false, config)
}

/// Gives `path` a fixed modification time, so two runs link the same.
fn fixed_time(path: &std::path::Path) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000))
        .unwrap();
}

fn shared(dir: &std::path::Path) -> Shared {
    Arc::new(Mutex::new(session(dir)))
}

/// Runs `f` with the session and the command id in the compute step of
/// every unlocked command. The hook holds the session weakly.
fn set_hook(s: &Shared, f: impl Fn(&Mutex<Session>, &str) + Send + Sync + 'static) {
    let weak: Weak<Mutex<Session>> = Arc::downgrade(s);
    s.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(move |id: &str| {
        if let Some(s) = weak.upgrade() {
            f(&s, id);
        }
    })));
}

/// A 300 x 300 px image, white with a black square.
fn square_png(dir: &std::path::Path) -> std::path::PathBuf {
    let mut img = image::GrayImage::from_pixel(300, 300, image::Luma([255]));
    for y in 50..250 {
        for x in 50..250 {
            img.put_pixel(x, y, image::Luma([0]));
        }
    }
    let path = dir.join("square.png");
    img.save(&path).unwrap();
    fixed_time(&path);
    path
}

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="20" y="20" width="50" height="30"/></svg>"#;

fn unlocked_run(s: &Shared, id: &str, params: Value) -> Result<Value, CommandError> {
    unlocked::execute(s, id, params, Origin::Agent)
}

fn locked_run(s: &Shared, id: &str, params: Value) -> Result<Value, CommandError> {
    s.lock().unwrap().execute(id, params, Origin::Agent)
}

fn add_svg(s: &Shared) -> u64 {
    locked_run(
        s,
        "object.import_svg",
        json!({ "svg": SVG, "name": "rect" }),
    )
    .unwrap()["id"]
        .as_u64()
        .unwrap()
}

fn nudge(s: &Mutex<Session>, id: u64) {
    s.lock()
        .unwrap()
        .execute(
            "object.move",
            json!({ "ids": [id], "dx_mm": 1.0 }),
            Origin::User,
        )
        .unwrap();
}

fn undo_len(s: &Shared) -> usize {
    s.lock().unwrap().doc().undo.undo_len()
}

fn objects(s: &Shared) -> usize {
    s.lock().unwrap().doc().document.objects.len()
}

/// The steps an agent takes, as `(command, params)`. `dir` holds the input
/// files; output files go to `out`.
fn steps(dir: &std::path::Path, out: &std::path::Path) -> Vec<(&'static str, Value)> {
    let png = square_png(dir);
    let svg = dir.join("shape.svg");
    std::fs::write(&svg, SVG).unwrap();
    fixed_time(&svg);
    vec![
        ("object.import", json!({ "path": png })),
        ("object.import_svg", json!({ "svg": SVG, "name": "text" })),
        (
            "object.import",
            json!({ "paths": [svg, dir.join("missing.svg")] }),
        ),
        (
            "object.retrace",
            json!({ "id": 1, "settings": { "threshold": 100 } }),
        ),
        ("object.retrace", json!({ "id": 2, "settings": {} })),
        ("object.reload", json!({ "ids": [1] })),
        // Inside the cutting area, so the plan has something to cut.
        (
            "object.move",
            json!({ "ids": [1], "dx_mm": 30.0, "dy_mm": 30.0 }),
        ),
        ("document.check", json!({})),
        ("job.preview", json!({})),
        (
            "document.preview",
            json!({ "kind": "canvas", "max_px": 128 }),
        ),
        ("document.preview", json!({ "kind": "path", "max_px": 128 })),
        ("document.preview", json!({ "kind": "path", "max_px": 1 })),
        (
            "document.export",
            json!({ "path": out.join("cut.svg"), "format": "svg", "scope": "all" }),
        ),
        ("object.import", json!({ "path": dir.join("nothing.png") })),
    ]
}

/// What a step returned, without the paths that differ between the two
/// runs. A result is JSON text, so its paths are JSON-escaped (on Windows
/// every `\` is doubled); an error message has the plain path.
fn comparable(r: Result<Value, CommandError>, dir: &std::path::Path) -> String {
    let plain = dir.display().to_string();
    match r {
        Ok(v) => {
            let escaped = serde_json::to_string(&plain).unwrap();
            without_doc(v)
                .to_string()
                .replace(escaped.trim_matches('"'), "<dir>")
        }
        Err(e) => format!("error: {e}").replace(&plain, "<dir>"),
    }
}

/// `v` without `doc_id` and `machine_id`: two sessions give their documents
/// and machines other ids.
fn without_doc(mut v: Value) -> Value {
    if let Some(o) = v.as_object_mut() {
        o.remove("doc_id");
        o.remove("machine_id");
    }
    v
}

/// A document as text, its shapes included, with `dir` taken out.
fn doc_text(d: &flatcraft_core::document::Document, dir: &std::path::Path) -> String {
    let shapes: Vec<String> = d
        .objects
        .iter()
        .map(|o| format!("{:?}", o.geometry))
        .collect();
    let text = format!("{} {shapes:?}", serde_json::to_string(d).unwrap());
    let dir = serde_json::to_string(&dir.display().to_string()).unwrap();
    text.replace(dir.trim_matches('"'), "<dir>")
}

#[test]
fn results_and_errors_are_the_same_as_under_the_lock() {
    let a_dir = tempfile::tempdir().unwrap();
    let b_dir = tempfile::tempdir().unwrap();
    let a = shared(a_dir.path());
    let b = shared(b_dir.path());
    let a_steps = steps(a_dir.path(), a_dir.path());
    let b_steps = steps(b_dir.path(), b_dir.path());
    for ((id, pa), (_, pb)) in a_steps.into_iter().zip(b_steps) {
        let locked = comparable(locked_run(&a, id, pa), a_dir.path());
        let unlocked = comparable(unlocked_run(&b, id, pb), b_dir.path());
        assert_eq!(locked, unlocked, "{id}");
        if id == "job.preview" {
            assert!(locked.contains(r#""ready":true"#), "{locked}");
        }
    }
    let (a, b) = (a.lock().unwrap(), b.lock().unwrap());
    let (da, db) = (a.doc(), b.doc());
    assert_eq!(
        doc_text(&da.document, a_dir.path()),
        doc_text(&db.document, b_dir.path())
    );
    assert_eq!(da.revision(), db.revision());
    assert_eq!(
        da.undo.undo_len(),
        db.undo.undo_len(),
        "one undo step per command"
    );
    assert_eq!(da.dirty, db.dirty);
    assert_eq!(da.selection, db.selection);
    assert_eq!(
        da.last_job().map(|j| j.job.bytes.clone()),
        db.last_job().map(|j| j.job.bytes.clone())
    );
    assert!(b.last_agent_activity.is_some());
}

#[test]
fn project_open_gives_the_same_result_as_under_the_lock() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    unlocked_run(
        &s,
        "object.import",
        json!({ "path": square_png(dir.path()) }),
    )
    .unwrap();
    let file = dir.path().join("p.flatcraft");
    locked_run(&s, "project.save", json!({ "path": file })).unwrap();
    for params in [
        json!({ "path": file }),
        json!({ "path": dir.path().join("gone.flatcraft") }),
        json!({ "path": file, "extra": 1 }),
    ] {
        let a = shared(dir.path());
        let b = shared(dir.path());
        let locked = locked_run(&a, "project.open", params.clone());
        let unlocked = unlocked_run(&b, "project.open", params);
        assert_eq!(locked, unlocked);
        let (a, b) = (a.lock().unwrap(), b.lock().unwrap());
        assert_eq!(a.docs.len(), b.docs.len());
        assert_eq!(
            doc_text(&a.doc().document, dir.path()),
            doc_text(&b.doc().document, dir.path())
        );
        assert_eq!(a.doc().path, b.doc().path);
    }
}

#[test]
fn the_lock_is_free_while_long_commands_compute() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let log = seen.clone();
    set_hook(&s, move |s, id| {
        // The window takes the lock now: it is free.
        let guard = s
            .try_lock()
            .expect("the session lock is free while computing");
        drop(guard);
        log.lock().unwrap().push(id.to_string());
    });
    let png = square_png(dir.path());
    unlocked_run(&s, "object.import", json!({ "path": png })).unwrap();
    unlocked_run(
        &s,
        "object.retrace",
        json!({ "id": 1, "settings": { "threshold": 90 } }),
    )
    .unwrap();
    unlocked_run(&s, "document.preview", json!({ "kind": "path" })).unwrap();
    unlocked_run(&s, "job.preview", json!({})).unwrap();
    let file = dir.path().join("p.flatcraft");
    locked_run(&s, "project.save", json!({ "path": file })).unwrap();
    unlocked_run(&s, "project.open", json!({ "path": file })).unwrap();
    unlocked_run(
        &s,
        "document.export",
        json!({ "path": dir.path().join("a.svg"), "format": "svg" }),
    )
    .unwrap();
    assert_eq!(
        *seen.lock().unwrap(),
        [
            "object.import",
            "object.retrace",
            "document.preview",
            "job.preview",
            "project.open",
            "document.export"
        ]
    );
}

/// A raster object imported from `square.png` in `dir`: its id.
fn add_png(s: &Shared, dir: &std::path::Path) -> u64 {
    locked_run(s, "object.import", json!({ "path": square_png(dir) })).unwrap()["id"]
        .as_u64()
        .unwrap()
}

/// An image different from [`square_png`], at `dir/name`.
fn other_png(dir: &std::path::Path, name: &str, size: u32) -> std::path::PathBuf {
    let mut img = image::GrayImage::from_pixel(300, 300, image::Luma([255]));
    for y in 20..20 + size {
        for x in 20..20 + size {
            img.put_pixel(x, y, image::Luma([0]));
        }
    }
    let path = dir.join(name);
    img.save(&path).unwrap();
    path
}

#[test]
fn an_import_lands_on_the_document_as_it_is_now() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let id = add_svg(&s);
    let tries = Arc::new(AtomicUsize::new(0));
    let t = tries.clone();
    set_hook(&s, move |s, _| {
        // The person moves another object on every try.
        t.fetch_add(1, Ordering::SeqCst);
        nudge(s, id);
    });
    let png = square_png(dir.path());
    let r = unlocked_run(&s, "object.import", json!({ "path": png })).unwrap();
    assert_eq!(
        tries.load(Ordering::SeqCst),
        1,
        "traced once, applied to the new state"
    );
    assert_eq!(objects(&s), 2);
    // The import, the move and the import: the move was kept.
    assert_eq!(undo_len(&s), 3);
    let g = s.lock().unwrap();
    let moved = g
        .doc()
        .document
        .get(flatcraft_core::document::ObjectId(id))
        .unwrap();
    assert!(
        (moved.transform.center_mm.x - 46.0).abs() < 1e-6,
        "{:?}",
        moved.transform
    );
    assert_eq!(
        g.doc().selection.iter().map(|i| i.0).collect::<Vec<_>>(),
        vec![r["id"].as_u64().unwrap()]
    );
    drop(g);
    // The same for SVG text.
    let r = unlocked_run(&s, "object.import_svg", json!({ "svg": SVG, "name": "b" }));
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(tries.load(Ordering::SeqCst), 2);
    assert_eq!(objects(&s), 3);
}

#[test]
fn a_pdf_import_and_reload_land_on_the_document_as_it_is_now() {
    const SQUARE: &[u8] =
        include_bytes!("../../../flatcraft-import/tests/fixtures/square_20mm.pdf");
    const TWO: &[u8] = include_bytes!("../../../flatcraft-import/tests/fixtures/two_pages.pdf");
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let id = add_svg(&s);
    let tries = Arc::new(AtomicUsize::new(0));
    let t = tries.clone();
    set_hook(&s, move |s, _| {
        // The person moves another object on every try, so the PDF read
        // and its SVG import are replayed from the memo.
        t.fetch_add(1, Ordering::SeqCst);
        nudge(s, id);
    });
    let pdf = dir.path().join("art.pdf");
    std::fs::write(&pdf, SQUARE).unwrap();
    let r = unlocked_run(&s, "object.import", json!({ "path": pdf })).unwrap();
    assert_eq!(tries.load(Ordering::SeqCst), 1, "read once, then replayed");
    assert_eq!(objects(&s), 2);
    let pdf_id = r["id"].as_u64().unwrap();
    std::fs::write(&pdf, TWO).unwrap();
    let r = unlocked_run(&s, "object.reload", json!({ "ids": [pdf_id] })).unwrap();
    assert_eq!(tries.load(Ordering::SeqCst), 2, "read once, then replayed");
    assert_eq!(r["reloaded"], json!([pdf_id]), "{r}");
    assert_eq!(r["warnings"], json!([]), "{r}");
}

#[test]
fn paste_data_lands_when_another_object_changed_meanwhile() {
    use base64::Engine;
    const SQUARE_PDF: &[u8] =
        include_bytes!("../../../flatcraft-import/tests/fixtures/square_20mm.pdf");
    const SQUARE_SVG: &[u8] = include_bytes!("../fixtures/square_20mm.svg");
    const DOT: &[u8] = include_bytes!("../../../flatcraft-import/tests/fixtures/dot_200dpi.tif");
    assert!(unlocked::runs_unlocked("object.paste_data"));
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let id = add_svg(&s);
    let tries = Arc::new(AtomicUsize::new(0));
    let t = tries.clone();
    set_hook(&s, move |s, _| {
        // The person moves another object on every try, so the slow steps
        // are replayed from the memo: a miss would run the paste again.
        t.fetch_add(1, Ordering::SeqCst);
        nudge(s, id);
    });
    for (n, (kind, bytes)) in [("svg", SQUARE_SVG), ("pdf", SQUARE_PDF), ("image", DOT)]
        .into_iter()
        .enumerate()
    {
        let undo = undo_len(&s);
        let data = base64::engine::general_purpose::STANDARD.encode(bytes);
        let r = unlocked_run(
            &s,
            "object.paste_data",
            json!({ "kind": kind, "data": data, "at_mm": [100.0, 100.0] }),
        )
        .unwrap();
        assert_eq!(
            tries.load(Ordering::SeqCst),
            n + 1,
            "{kind}: made once, then replayed"
        );
        assert_eq!(objects(&s), n + 2, "{kind}");
        // The move and the paste: the move was kept.
        assert_eq!(undo_len(&s), undo + 2, "{kind}");
        let g = s.lock().unwrap();
        assert_eq!(
            g.doc().selection.iter().map(|i| i.0).collect::<Vec<_>>(),
            vec![r["id"].as_u64().unwrap()],
            "{kind}"
        );
    }
}

#[test]
fn a_text_paste_waits_for_the_fonts_off_the_lock() {
    use flatcraft_import::text::library::FontLibrary;
    use flatcraft_import::text::testing::fixture_font;
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let id = add_svg(&s);
    let (release, loaded) = std::sync::mpsc::channel();
    s.lock().unwrap().set_fonts(FontLibrary::loading_until(
        vec![fixture_font("IBMPlexMonoVar-Roman.ttf")],
        loaded,
    ));
    let (started_tx, started) = std::sync::mpsc::channel();
    set_hook(&s, move |_, _| {
        let _ = started_tx.send(());
    });
    let undo = undo_len(&s);
    let paster = {
        let s = s.clone();
        std::thread::spawn(move || {
            unlocked_run(
                &s,
                "object.paste_data",
                json!({ "kind": "text", "data": "Hello", "font": { "family": "IBM Plex Mono Var" } }),
            )
        })
    };
    started.recv_timeout(Duration::from_secs(10)).unwrap();
    // While the paste waits for the fonts, the lock is free: the person
    // moves another object.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(mut g) = s.try_lock() {
            g.execute(
                "object.move",
                json!({ "ids": [id], "dx_mm": 1.0 }),
                Origin::User,
            )
            .unwrap();
            break;
        }
        assert!(Instant::now() < deadline, "the paste held the lock");
        std::thread::yield_now();
    }
    assert!(
        !paster.is_finished(),
        "the paste did not wait for the fonts"
    );
    release.send(()).unwrap();
    let r = paster.join().unwrap().unwrap();
    let g = s.lock().unwrap();
    let text = g
        .doc()
        .document
        .get(flatcraft_core::document::ObjectId(
            r["id"].as_u64().unwrap(),
        ))
        .unwrap()
        .text
        .clone()
        .unwrap();
    assert_eq!(text.font.family, "IBM Plex Mono Var");
    drop(g);
    // The move and the paste: the move was kept.
    assert_eq!(undo_len(&s), undo + 2);
    assert_eq!(objects(&s), 2);
}

#[test]
fn the_apply_step_gives_what_the_locked_command_gives_on_the_new_state() {
    let dir = tempfile::tempdir().unwrap();
    let a = shared(dir.path());
    let b = shared(dir.path());
    let png = square_png(dir.path());
    for s in [&a, &b] {
        add_svg(s);
    }
    // a: the move, then the import under the lock. b: the import starts,
    // the move happens while it traces.
    nudge(&a, 1);
    let locked = locked_run(&a, "object.import", json!({ "path": png })).unwrap();
    set_hook(&b, |s, _| nudge(s, 1));
    let unlocked = unlocked_run(&b, "object.import", json!({ "path": png })).unwrap();
    assert_eq!(without_doc(locked), without_doc(unlocked));
    let (a, b) = (a.lock().unwrap(), b.lock().unwrap());
    assert_eq!(
        doc_text(&a.doc().document, dir.path()),
        doc_text(&b.doc().document, dir.path())
    );
    assert_eq!(a.doc().undo.undo_len(), b.doc().undo.undo_len());
}

#[test]
fn a_retrace_lands_while_another_object_moves() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let other = add_svg(&s);
    let img = add_png(&s, dir.path());
    let tries = Arc::new(AtomicUsize::new(0));
    let t = tries.clone();
    set_hook(&s, move |s, _| {
        t.fetch_add(1, Ordering::SeqCst);
        nudge(s, other);
    });
    let before = undo_len(&s);
    let r = unlocked_run(
        &s,
        "object.retrace",
        json!({ "id": img, "settings": { "threshold": 90 } }),
    );
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(tries.load(Ordering::SeqCst), 1);
    assert_eq!(undo_len(&s), before + 2, "the move and the retrace");
    let g = s.lock().unwrap();
    let o = g
        .doc()
        .document
        .get(flatcraft_core::document::ObjectId(img))
        .unwrap();
    assert!(
        matches!(&o.source, flatcraft_core::document::Source::Raster { trace, .. } if trace.threshold == Some(90))
    );
}

#[test]
fn a_retrace_whose_own_image_changed_runs_again_or_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let img = add_png(&s, dir.path());
    let a = other_png(dir.path(), "a.png", 100);
    let b = other_png(dir.path(), "b.png", 150);
    // Once: the image is replaced while the first try traces; the second
    // try traces the new image and lands.
    let tries = Arc::new(AtomicUsize::new(0));
    let t = tries.clone();
    let first = a.clone();
    set_hook(&s, move |s, id| {
        if id == "object.retrace" && t.fetch_add(1, Ordering::SeqCst) == 0 {
            s.lock()
                .unwrap()
                .execute(
                    "object.relink",
                    json!({ "id": img, "path": first }),
                    Origin::User,
                )
                .unwrap();
        }
    });
    let r = unlocked_run(&s, "object.retrace", json!({ "id": img, "settings": {} }));
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(tries.load(Ordering::SeqCst), 2, "one more try");
    // Every time: the clear message, and the retrace changed nothing.
    let t = tries.clone();
    let flip = Arc::new(AtomicUsize::new(0));
    set_hook(&s, move |s, id| {
        if id != "object.retrace" {
            return;
        }
        t.fetch_add(1, Ordering::SeqCst);
        let path = if flip.fetch_add(1, Ordering::SeqCst).is_multiple_of(2) {
            &b
        } else {
            &a
        };
        s.lock()
            .unwrap()
            .execute(
                "object.relink",
                json!({ "id": img, "path": path }),
                Origin::User,
            )
            .unwrap();
    });
    tries.store(0, Ordering::SeqCst);
    let before = undo_len(&s);
    let r = unlocked_run(
        &s,
        "object.retrace",
        json!({ "id": img, "settings": { "threshold": 90 } }),
    );
    assert_eq!(r, Err(changed_error("the image was traced")));
    assert_eq!(tries.load(Ordering::SeqCst), 2);
    assert_eq!(undo_len(&s), before + 2, "only the two relinks");
    let g = s.lock().unwrap();
    let o = g
        .doc()
        .document
        .get(flatcraft_core::document::ObjectId(img))
        .unwrap();
    assert!(
        matches!(&o.source, flatcraft_core::document::Source::Raster { trace, .. } if trace.threshold.is_none())
    );
}

#[test]
fn whole_document_commands_keep_retry_once_and_the_message() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let id = add_svg(&s);
    let tries = Arc::new(AtomicUsize::new(0));
    let t = tries.clone();
    set_hook(&s, move |s, _| {
        t.fetch_add(1, Ordering::SeqCst);
        nudge(s, id);
    });
    for (command, params, what) in [
        ("job.preview", json!({}), "the job was planned"),
        (
            "document.preview",
            json!({ "kind": "canvas" }),
            "the preview was drawn",
        ),
        ("document.check", json!({}), "the objects were checked"),
    ] {
        tries.store(0, Ordering::SeqCst);
        let before = undo_len(&s);
        let r = unlocked_run(&s, command, params);
        assert_eq!(r, Err(changed_error(what)), "{command}");
        assert_eq!(tries.load(Ordering::SeqCst), 2, "{command}");
        // Only the two moves are new steps.
        assert_eq!(undo_len(&s), before + 2, "{command}");
    }
    assert!(
        s.lock().unwrap().doc().last_job().is_none(),
        "no plan was stored"
    );
    let text = changed_error("the file was imported").to_string();
    assert!(!text.contains('\u{2014}'), "{text}");
}

#[test]
fn an_export_is_written_only_from_the_document_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let id = add_svg(&s);
    let tries = Arc::new(AtomicUsize::new(0));
    let t = tries.clone();
    set_hook(&s, move |s, _| {
        // The person moves the object while the first try makes the file.
        if t.fetch_add(1, Ordering::SeqCst) == 0 {
            nudge(s, id);
        }
    });
    let path = dir.path().join("cut.svg");
    let r = unlocked_run(
        &s,
        "document.export",
        json!({ "path": path, "format": "svg" }),
    )
    .unwrap();
    assert_eq!(r["objects"], 1);
    assert_eq!(tries.load(Ordering::SeqCst), 2, "made once more");
    // The file shows the moved object: the same file as an export now.
    let now = dir.path().join("now.svg");
    locked_run(
        &s,
        "document.export",
        json!({ "path": now, "format": "svg" }),
    )
    .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), std::fs::read(&now).unwrap());

    // A document that keeps changing: no file at all.
    let t = tries.clone();
    set_hook(&s, move |s, _| {
        t.fetch_add(1, Ordering::SeqCst);
        nudge(s, id);
    });
    tries.store(0, Ordering::SeqCst);
    let other = dir.path().join("other.svg");
    let r = unlocked_run(
        &s,
        "document.export",
        json!({ "path": other, "format": "svg" }),
    );
    assert_eq!(r, Err(changed_error("the file was exported")));
    assert_eq!(tries.load(Ordering::SeqCst), 2);
    assert!(
        !other.exists(),
        "nothing built on an older state is written"
    );
}

#[test]
fn open_decides_where_the_project_goes_when_it_is_stored() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    add_svg(&s);
    let file = dir.path().join("p.flatcraft");
    locked_run(&s, "project.save", json!({ "path": file })).unwrap();
    let s = shared(dir.path());
    assert!(s.lock().unwrap().doc().is_pristine());
    // The person imports into the empty document while the project loads:
    // the project must open next to it, never over it.
    set_hook(&s, |s, _| {
        s.lock()
            .unwrap()
            .execute(
                "object.import_svg",
                json!({ "svg": SVG, "name": "mine" }),
                Origin::User,
            )
            .unwrap();
    });
    let r = unlocked_run(&s, "project.open", json!({ "path": file })).unwrap();
    assert_eq!(r["index"], 1);
    let g = s.lock().unwrap();
    assert_eq!(g.docs.len(), 2);
    assert_eq!(g.docs[0].document.objects[0].name, "mine");
}

#[test]
fn open_runs_again_when_the_profiles_change() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    add_svg(&s);
    let file = dir.path().join("p.flatcraft");
    locked_run(&s, "project.save", json!({ "path": file })).unwrap();
    let tries = Arc::new(AtomicUsize::new(0));
    let t = tries.clone();
    set_hook(&s, move |s, _| {
        t.fetch_add(1, Ordering::SeqCst);
        s.lock().unwrap().profiles.reload().unwrap();
    });
    let docs = s.lock().unwrap().docs.len();
    let r = unlocked_run(&s, "project.open", json!({ "path": file }));
    assert_eq!(r, Err(unlocked::profiles_changed("the project was opened")));
    let text = r.unwrap_err().to_string();
    assert!(text.contains("profiles changed"), "{text}");
    assert_eq!(tries.load(Ordering::SeqCst), 2);
    assert_eq!(s.lock().unwrap().docs.len(), docs, "nothing was opened");
    // A sample (bytes built into the window) is never stale: it opens.
    tries.store(0, Ordering::SeqCst);
    let bytes: Arc<[u8]> = std::fs::read(&file).unwrap().into();
    let r = unlocked::open_bytes(&s, bytes, "Sample", Origin::User);
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(tries.load(Ordering::SeqCst), 1, "one try");
    assert_eq!(s.lock().unwrap().docs.len(), docs + 1);
}

/// Two documents: the first with an SVG object, the second new and
/// active. Returns their ids.
fn two_docs(s: &Shared) -> (u64, u64) {
    add_svg(s);
    let a = s.lock().unwrap().doc().id();
    locked_run(s, "document.new", json!({})).unwrap();
    let b = s.lock().unwrap().doc().id();
    (a, b)
}

#[test]
fn a_window_import_lands_in_its_document_after_a_tab_switch() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let (a, b) = two_docs(&s);
    locked_run(&s, "document.switch", json!({ "doc_id": a })).unwrap();
    // The person switches to b while a's import traces.
    set_hook(&s, move |s, _| {
        s.lock()
            .unwrap()
            .execute("document.switch", json!({ "doc_id": b }), Origin::User)
            .unwrap();
    });
    let png = square_png(dir.path());
    let undo_a = s.lock().unwrap().doc().undo.undo_len();
    let r = unlocked::execute_in(&s, a, "object.import", json!({ "path": png }), Origin::User);
    assert!(r.is_ok(), "{r:?}");
    let g = s.lock().unwrap();
    assert_eq!(g.doc().id(), b, "b stays active");
    let ia = g.doc_index(a).unwrap();
    let ib = g.doc_index(b).unwrap();
    assert_eq!(g.docs[ia].document.objects.len(), 2, "it landed in a");
    assert_eq!(g.docs[ia].undo.undo_len(), undo_a + 1, "one undo step in a");
    assert!(g.docs[ib].document.objects.is_empty(), "b is untouched");
    assert_eq!(g.docs[ib].undo.undo_len(), 0);
}

#[test]
fn an_agent_import_stays_in_the_document_it_began_in() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let (a, b) = two_docs(&s);
    locked_run(&s, "document.switch", json!({ "doc_id": a })).unwrap();
    set_hook(&s, move |s, _| {
        s.lock()
            .unwrap()
            .execute("document.switch", json!({ "doc_id": b }), Origin::User)
            .unwrap();
    });
    let png = square_png(dir.path());
    unlocked_run(&s, "object.import", json!({ "path": png })).unwrap();
    let g = s.lock().unwrap();
    let ia = g.doc_index(a).unwrap();
    let ib = g.doc_index(b).unwrap();
    assert_eq!(g.docs[ia].document.objects.len(), 2);
    assert!(g.docs[ib].document.objects.is_empty());
}

#[test]
fn an_import_whose_document_was_closed_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let (a, b) = two_docs(&s);
    // The person closes b (the active, empty one) while its import traces.
    set_hook(&s, move |s, _| {
        s.lock()
            .unwrap()
            .execute("document.close", json!({ "doc_id": b }), Origin::User)
            .unwrap();
    });
    let png = square_png(dir.path());
    let r = unlocked::execute_in(&s, b, "object.import", json!({ "path": png }), Origin::User);
    assert_eq!(r, Err(unlocked::closed("object.import")));
    assert_eq!(
        unlocked::closed("object.import").to_string(),
        "Refused: The import was not added: its document was closed."
    );
    let g = s.lock().unwrap();
    assert_eq!(g.docs.len(), 1);
    assert_eq!(g.doc().id(), a);
    assert_eq!(g.doc().document.objects.len(), 1, "nothing landed in a");
}

#[test]
fn a_rebased_command_never_leaves_a_seed_as_the_cache() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let id = add_svg(&s);
    s.lock().unwrap().cut_geometry().unwrap();
    set_hook(&s, move |s, _| nudge(s, id));
    // Fails on both runs (no such file): the replay never reads the cut
    // geometry, so its cache would be the seed.
    let r = unlocked_run(
        &s,
        "object.import",
        json!({ "path": dir.path().join("gone.png") }),
    );
    assert!(matches!(r, Err(CommandError::NotFound(_))), "{r:?}");
    let key = s.lock().unwrap().doc().cut_cache_key();
    assert!(
        key.as_ref().is_none_or(|k| k.doc_revision != u64::MAX),
        "{key:?}"
    );
}

#[test]
fn an_agent_export_still_refuses_the_config_dir() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    add_svg(&s);
    let inside = dir.path().join("config").join("cut.svg");
    let r = unlocked_run(
        &s,
        "document.export",
        json!({ "path": inside, "format": "svg" }),
    );
    assert!(matches!(r, Err(CommandError::Refused(_))), "{r:?}");
    assert!(!inside.exists(), "nothing was written there");
}

#[test]
fn a_panic_while_computing_is_a_plain_error() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    add_svg(&s);
    set_hook(&s, |_, _| panic!("test: the compute step panics"));
    let r = unlocked_run(&s, "document.preview", json!({ "kind": "canvas" }));
    assert!(
        matches!(&r, Err(CommandError::Failed(t)) if t.contains("internal error")),
        "{r:?}"
    );
    assert_eq!(objects(&s), 1);
    assert!(s.try_lock().is_ok(), "the lock is not poisoned");
}

#[test]
fn other_commands_run_under_the_lock() {
    assert!(unlocked::runs_unlocked("object.import"));
    assert!(unlocked::runs_unlocked("document.preview"));
    assert!(!unlocked::runs_unlocked("object.move"));
    assert!(!unlocked::runs_unlocked("job.send"));
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    set_hook(&s, |_, id| panic!("{id} ran off the lock"));
    let id = add_svg(&s);
    unlocked_run(&s, "object.move", json!({ "ids": [id], "dx_mm": 1.0 })).unwrap();
    assert_eq!(
        unlocked_run(&s, "no.such", json!({})),
        Err(CommandError::UnknownCommand("no.such".into()))
    );
}

#[test]
fn a_save_that_finishes_meanwhile_leaves_the_import_unsaved() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let file = dir.path().join("p.flatcraft");
    locked_run(&s, "project.save", json!({ "path": file })).unwrap();
    add_svg(&s);
    assert!(s.lock().unwrap().doc().dirty);
    let saved = Arc::new(AtomicUsize::new(0));
    let n = saved.clone();
    let f = file.clone();
    set_hook(&s, move |s, _| {
        // The person saves while the agent's file is traced.
        if n.fetch_add(1, Ordering::SeqCst) == 0 {
            s.lock()
                .unwrap()
                .execute("project.save", json!({ "path": f }), Origin::User)
                .unwrap();
            assert!(!s.lock().unwrap().doc().dirty);
        }
    });
    unlocked_run(
        &s,
        "object.import",
        json!({ "path": square_png(dir.path()) }),
    )
    .unwrap();
    assert_eq!(
        saved.load(Ordering::SeqCst),
        1,
        "a save changes no revision"
    );
    let g = s.lock().unwrap();
    assert_eq!(g.doc().document.objects.len(), 2);
    assert!(g.doc().dirty, "the import is not in the saved file");
}

#[test]
fn a_window_command_runs_in_the_document_it_was_meant_for() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let first = s.lock().unwrap().doc().id();
    locked_run(&s, "document.new", json!({})).unwrap();
    let active = s.lock().unwrap().doc().id();
    // A long command runs in the first document while the second stays
    // active.
    let r = unlocked::execute_in(
        &s,
        first,
        "object.import_svg",
        json!({ "svg": SVG, "name": "rect" }),
        Origin::User,
    );
    assert!(r.is_ok(), "{r:?}");
    let g = s.lock().unwrap();
    assert_eq!(g.doc().id(), active);
    let i = g.doc_index(first).unwrap();
    assert_eq!(g.docs[i].document.objects.len(), 1);
    assert_eq!(g.docs[i].undo.undo_len(), 1);
    assert!(g.doc().document.objects.is_empty());
    drop(g);
    // A document that is no longer open.
    locked_run(
        &s,
        "document.close",
        json!({ "doc_id": first, "discard_changes": true }),
    )
    .unwrap();
    for id in ["object.import_svg", "object.move"] {
        let r = unlocked::execute_in(&s, first, id, json!({}), Origin::User);
        assert_eq!(r, Err(unlocked::closed(id)), "{id}");
    }
}

#[test]
fn a_sample_opens_off_the_lock_like_open_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    add_svg(&s);
    let file = dir.path().join("p.flatcraft");
    locked_run(&s, "project.save", json!({ "path": file })).unwrap();
    let bytes: Arc<[u8]> = std::fs::read(&file).unwrap().into();
    let a = shared(dir.path());
    let b = shared(dir.path());
    let locked =
        flatcraft_engine::commands::project::open_bytes(&mut a.lock().unwrap(), &bytes, "Sample");
    set_hook(&b, |s, _| assert!(s.try_lock().is_ok(), "the lock is free"));
    let unlocked = unlocked::open_bytes(&b, bytes, "Sample", Origin::User);
    assert_eq!(locked, unlocked);
    let (a, b) = (a.lock().unwrap(), b.lock().unwrap());
    assert_eq!(b.doc().path, None);
    assert_eq!(
        doc_text(&a.doc().document, dir.path()),
        doc_text(&b.doc().document, dir.path())
    );
}

#[test]
fn long_command_results_name_the_document_they_landed_in() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let file = dir.path().join("My project.flatcraft");
    locked_run(&s, "project.save", json!({ "path": file })).unwrap();
    let a = s.lock().unwrap().doc().id();
    let png = square_png(dir.path());
    let img = locked_run(&s, "object.import", json!({ "path": png })).unwrap()["id"].clone();
    locked_run(&s, "document.new", json!({})).unwrap();
    let b = s.lock().unwrap().doc().id();
    locked_run(&s, "document.switch", json!({ "doc_id": a })).unwrap();
    // The person switches to b while the agent's commands run in a.
    set_hook(&s, move |s, _| {
        s.lock()
            .unwrap()
            .execute("document.switch", json!({ "doc_id": b }), Origin::User)
            .unwrap();
    });
    for (command, params) in [
        ("object.import", json!({ "path": png })),
        ("object.import_svg", json!({ "svg": SVG, "name": "t" })),
        ("object.retrace", json!({ "id": img, "settings": {} })),
        ("object.reload", json!({ "ids": [img] })),
        ("object.relink", json!({ "id": img, "path": png })),
    ] {
        locked_run(&s, "document.switch", json!({ "doc_id": a })).unwrap();
        let r = unlocked_run(&s, command, params).unwrap();
        assert_eq!(r["doc_id"], json!(a), "{command}");
        assert_eq!(r["document_name"], json!("My project"), "{command}");
        let c = flatcraft_engine::registry::get(command).unwrap();
        assert!(
            c.description().contains("doc_id and document_name"),
            "{command}"
        );
    }
    // A document never saved has no name.
    let r = locked_run(&s, "object.import_svg", json!({ "svg": SVG, "name": "u" })).unwrap();
    assert_eq!(r["doc_id"], json!(b));
    assert_eq!(r["document_name"], Value::Null);
}

#[test]
#[cfg_attr(debug_assertions, should_panic(expected = "only long commands"))]
fn execute_in_refuses_other_commands_in_a_document_that_is_not_active() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let first = s.lock().unwrap().doc().id();
    locked_run(&s, "document.new", json!({})).unwrap();
    let r = unlocked::execute_in(&s, first, "document.new", json!({}), Origin::User);
    // Release builds refuse it with the internal error.
    assert!(
        matches!(&r, Err(CommandError::Failed(t)) if t.contains("internal error")),
        "{r:?}"
    );
    assert_eq!(s.lock().unwrap().docs.len(), 2);
}

#[test]
fn journal_list_reads_off_the_session_lock() {
    assert!(unlocked::may_run_unlocked("journal.list"));
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let config = s.lock().unwrap().config_dir.clone();
    std::fs::write(
        flatcraft_engine::cutlog::path(&config),
        concat!(
            r#"{"kind":"cut","id":"a","date":"2026-12-10T12:00:00Z","document":"Fox","plotter_id":"p","plotter":"P","material_id":"m","material":"M","mat_id":"mat","mat":"Mat","speed":5,"force":12,"passes":1,"strategy":"quality","size":{"bytes":1,"toolpaths":1,"cut_mm":1.0,"travel_mm":1.0},"target":{"kind":"usb"}}"#,
            "\n"
        ),
    )
    .unwrap();
    let (reading_tx, reading_rx) = std::sync::mpsc::channel::<()>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let go_rx = Mutex::new(go_rx);
    let reading_tx = Mutex::new(reading_tx);
    s.lock().unwrap().journal_reader =
        flatcraft_engine::session::JournalReader(Arc::new(move |dir: &std::path::Path| {
            reading_tx.lock().unwrap().send(()).unwrap();
            go_rx.lock().unwrap().recv().unwrap();
            flatcraft_engine::cutlog::read_all(dir)
        }));
    let t = {
        let s = Arc::clone(&s);
        std::thread::spawn(move || unlocked_run(&s, "journal.list", json!({})))
    };
    reading_rx.recv().unwrap();
    // The reader runs, and the session lock is free.
    assert!(s.try_lock().is_ok());
    go_tx.send(()).unwrap();
    let v = t.join().unwrap().unwrap();
    assert_eq!(v["total"], 1);
}

#[test]
fn journal_note_reads_the_archives_off_the_session_lock() {
    assert!(unlocked::may_run_unlocked("journal.note"));
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let config = s.lock().unwrap().config_dir.clone();
    std::fs::create_dir_all(config.join(flatcraft_engine::cutlog::ARCHIVE_DIR)).unwrap();
    std::fs::write(
        flatcraft_engine::cutlog::archive_path(&config, 2025),
        concat!(
            r#"{"kind":"cut","id":"old","date":"2025-12-10T12:00:00Z","document":"Fox","plotter_id":"p","plotter":"P","material_id":"m","material":"M","mat_id":"mat","mat":"Mat","speed":5,"force":12,"passes":1,"strategy":"quality","size":{"bytes":1,"toolpaths":1,"cut_mm":1.0,"travel_mm":1.0},"target":{"kind":"usb"}}"#,
            "\n"
        ),
    )
    .unwrap();
    let (reading_tx, reading_rx) = std::sync::mpsc::channel::<()>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let go_rx = Mutex::new(go_rx);
    let reading_tx = Mutex::new(reading_tx);
    s.lock().unwrap().journal_reader =
        flatcraft_engine::session::JournalReader(Arc::new(move |dir: &std::path::Path| {
            reading_tx.lock().unwrap().send(()).unwrap();
            go_rx.lock().unwrap().recv().unwrap();
            flatcraft_engine::cutlog::read_all(dir)
        }));
    let t = {
        let s = Arc::clone(&s);
        std::thread::spawn(move || {
            unlocked_run(
                &s,
                "journal.note",
                json!({ "entry_id": "old", "text": "Still sharp" }),
            )
        })
    };
    reading_rx.recv().unwrap();
    // The reader runs, and the session lock is free.
    assert!(s.try_lock().is_ok());
    go_tx.send(()).unwrap();
    let v = t.join().unwrap().unwrap();
    assert_eq!(v["entry_id"], "old");
    assert_eq!(v["by"], "agent");
    let all = flatcraft_engine::cutlog::read_all(&config);
    let notes = &all.get("old").unwrap().notes;
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].text, "Still sharp");
}

/// `journal.note` for an archived job, with the job removed from the
/// journal while the archives are read off the lock: before the read
/// (`read_first == false`) or after it, when only the second lock can see
/// it.
fn note_while_removed(read_first: bool) {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let config = s.lock().unwrap().config_dir.clone();
    std::fs::create_dir_all(config.join(flatcraft_engine::cutlog::ARCHIVE_DIR)).unwrap();
    std::fs::write(
        flatcraft_engine::cutlog::archive_path(&config, 2025),
        concat!(
            r#"{"kind":"cut","id":"old","date":"2025-12-10T12:00:00Z","document":"Fox","plotter_id":"p","plotter":"P","material_id":"m","material":"M","mat_id":"mat","mat":"Mat","speed":5,"force":12,"passes":1,"strategy":"quality","size":{"bytes":1,"toolpaths":1,"cut_mm":1.0,"travel_mm":1.0},"target":{"kind":"usb"}}"#,
            "\n"
        ),
    )
    .unwrap();
    let (reading_tx, reading_rx) = std::sync::mpsc::channel::<()>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let go_rx = Mutex::new(go_rx);
    let reading_tx = Mutex::new(reading_tx);
    s.lock().unwrap().journal_reader =
        flatcraft_engine::session::JournalReader(Arc::new(move |dir: &std::path::Path| {
            let early = read_first.then(|| flatcraft_engine::cutlog::read_all(dir));
            reading_tx.lock().unwrap().send(()).unwrap();
            go_rx.lock().unwrap().recv().unwrap();
            early.unwrap_or_else(|| flatcraft_engine::cutlog::read_all(dir))
        }));
    let t = {
        let s = Arc::clone(&s);
        std::thread::spawn(move || {
            unlocked_run(
                &s,
                "journal.note",
                json!({ "entry_id": "old", "text": "Still sharp" }),
            )
        })
    };
    reading_rx.recv().unwrap();
    // While the reader waits, the person removes the job from the journal.
    s.lock()
        .unwrap()
        .remove_cut_entries(&["old".to_string()])
        .unwrap();
    let log_before = std::fs::read_to_string(flatcraft_engine::cutlog::path(&config)).unwrap();
    go_tx.send(()).unwrap();
    let err = t.join().unwrap().unwrap_err();
    assert!(
        format!("{err:?}").contains("That job was removed from the journal."),
        "read_first {read_first}: {err:?}"
    );
    let log_after = std::fs::read_to_string(flatcraft_engine::cutlog::path(&config)).unwrap();
    assert_eq!(log_after, log_before, "no note line");
    assert!(!log_after.contains(r#""kind":"note""#));
}

#[test]
fn a_removal_made_while_the_archives_are_read_is_seen() {
    note_while_removed(true);
    note_while_removed(false);
}

#[test]
fn journal_note_on_a_logged_job_reads_no_archive() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let config = s.lock().unwrap().config_dir.clone();
    std::fs::write(
        flatcraft_engine::cutlog::path(&config),
        concat!(
            r#"{"kind":"cut","id":"a","date":"2026-12-10T12:00:00Z","document":"Fox","plotter_id":"p","plotter":"P","material_id":"m","material":"M","mat_id":"mat","mat":"Mat","speed":5,"force":12,"passes":1,"strategy":"quality","size":{"bytes":1,"toolpaths":1,"cut_mm":1.0,"travel_mm":1.0},"target":{"kind":"usb"}}"#,
            "\n"
        ),
    )
    .unwrap();
    s.lock().unwrap().journal_reader =
        flatcraft_engine::session::JournalReader(Arc::new(|_: &std::path::Path| {
            panic!("the archives were read")
        }));
    for params in [
        json!({ "text": "One" }),
        json!({ "entry_id": "a", "text": "Two" }),
    ] {
        let v = unlocked_run(&s, "journal.note", params).unwrap();
        assert_eq!(v["entry_id"], "a");
    }
    let log = flatcraft_engine::cutlog::read(&config);
    assert_eq!(log.get("a").unwrap().notes.len(), 2);
}

const TWO_COLOURS: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="20" y="80" width="50" height="30" fill="#f00"/><rect x="80" y="80" width="50" height="30" fill="#00f"/></svg>"##;

fn add_two_colours(s: &Shared) -> u64 {
    let r = locked_run(
        s,
        "object.import_svg",
        json!({ "svg": TWO_COLOURS, "name": "two" }),
    );
    r.unwrap()["id"].as_u64().unwrap()
}

/// Split by colour runs off the lock, and lands however often another
/// object moves meanwhile. A selection made meanwhile is not split in its
/// place.
#[test]
fn a_split_by_colour_lands_on_the_document_as_it_is_now() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let other = add_svg(&s);
    let design = add_two_colours(&s);
    let tries = Arc::new(AtomicUsize::new(0));
    let t = tries.clone();
    set_hook(&s, move |s, _| {
        t.fetch_add(1, Ordering::SeqCst);
        nudge(s, other);
        s.lock()
            .unwrap()
            .execute("object.select", json!({ "ids": [other] }), Origin::User)
            .unwrap();
    });
    let undo = undo_len(&s);
    // No ids: the selection, which is the design just imported.
    let r = unlocked_run(&s, "object.split_by_colour", json!({})).unwrap();
    assert_eq!(tries.load(Ordering::SeqCst), 1, "split once, then replayed");
    assert_eq!(r["colours_found"], 2, "{r}");
    assert_eq!(r.get("revision"), None, "for the window only");
    assert_eq!(objects(&s), 3);
    assert_eq!(undo_len(&s), undo + 2, "the move and the split");
    let g = s.lock().unwrap();
    let doc = &g.doc().document;
    assert!(
        doc.get(flatcraft_core::document::ObjectId(design))
            .is_none()
    );
    assert!(doc.get(flatcraft_core::document::ObjectId(other)).is_some());
}

/// A design that changed or went away while it was split stays as the
/// person made it.
#[test]
fn a_design_that_changed_meanwhile_is_not_split() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let hide = |id: u64| {
        (
            "shape.hide",
            json!({ "id": id, "shapes": [{ "shape": 1 }] }),
        )
    };
    let delete = |id: u64| ("object.delete", json!({ "ids": [id] }));
    for change in [&hide as &dyn Fn(u64) -> (&'static str, Value), &delete] {
        let design = add_two_colours(&s);
        let (command, params) = change(design);
        let before = objects(&s);
        let undo = undo_len(&s);
        set_hook(&s, move |s, _| {
            s.lock()
                .unwrap()
                .execute(command, params.clone(), Origin::User)
                .unwrap();
        });
        let r = unlocked_run(&s, "object.split_by_colour", json!({ "ids": [design] }));
        assert_eq!(r, Err(unlocked::design_changed()), "{command}");
        s.lock().unwrap().unlocked_hook = None;
        assert_eq!(undo_len(&s), undo + 1, "{command}: only the change");
        let gone = usize::from(command == "object.delete");
        assert_eq!(objects(&s), before - gone, "{command}");
    }
}

/// Three pages with a rectangle each at the same place, and an empty one.
fn four_pages(dir: &std::path::Path) -> std::path::PathBuf {
    let page = "/MediaBox [0 0 200 200]";
    let drawn: &[u8] = b"20 20 50 30 re S";
    let pages = [(page, drawn), (page, b""), (page, drawn), (page, drawn)];
    let path = dir.join("art.pdf");
    let pdf = flatcraft_import::pdf::testing::pages_pdf(&pages, &[]);
    std::fs::write(&path, pdf).unwrap();
    path
}

/// The centre of each object, in the order they came.
fn centres(s: &Shared) -> Vec<(f64, f64)> {
    let s = s.lock().unwrap();
    let centre = |o: &flatcraft_core::document::Object| {
        let c = o.transform.center_mm;
        (c.x, c.y)
    };
    s.doc().document.objects.iter().map(centre).collect()
}

fn own_places(reply: &Value) -> Vec<(u64, f64, f64)> {
    serde_json::from_value(reply["own_places"].clone()).unwrap()
}

#[test]
fn pages_side_by_side_are_one_undo_step_with_a_way_back() {
    let dir = tempfile::tempdir().unwrap();
    let pdf = four_pages(dir.path());
    let svg = dir.path().join("a.svg");
    std::fs::write(&svg, SVG).unwrap();
    let gone = dir.path().join("gone.svg");
    let files = json!([{ "path": pdf, "pages": [1, 2, 3] }, { "path": svg }, { "path": gone }]);

    // Where the files put them.
    let own = shared(dir.path());
    locked_run(&own, "object.import", json!({ "files": files })).unwrap();
    let own = centres(&own);

    let s = shared(dir.path());
    let undo = undo_len(&s);
    let r = unlocked::import_side_by_side(&s, None, files, Vec::new()).unwrap();
    assert_eq!(undo_len(&s), undo + 1);
    assert_eq!(r["imported"].as_array().unwrap().len(), 3, "{r}");
    assert_eq!(r["pages"], 2);
    assert_eq!(
        r["left_out"],
        json!([{ "path": pdf, "pages": [2], "only_pictures": false }])
    );
    assert_eq!(r["failed"].as_array().unwrap().len(), 1);
    assert_eq!(r["revision"], s.lock().unwrap().doc().revision());
    let arranged = centres(&s);
    assert_ne!(arranged[0], arranged[1], "side by side");

    let doc_id = s.lock().unwrap().doc().id();
    let back = own_places(&r);
    unlocked::to_own_places(&mut s.lock().unwrap(), doc_id, &back).unwrap();
    for (a, b) in centres(&s).iter().zip(&own) {
        assert!((a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9);
    }
    assert_eq!(undo_len(&s), undo + 2);
    locked_run(&s, "edit.undo", json!({})).unwrap();
    assert_eq!(centres(&s), arranged);
    locked_run(&s, "edit.undo", json!({})).unwrap();
    assert_eq!(objects(&s), 0);
}

#[test]
fn one_page_alone_stays_where_its_file_puts_it() {
    let dir = tempfile::tempdir().unwrap();
    let files = json!([{ "path": four_pages(dir.path()), "pages": [3] }]);
    let own = shared(dir.path());
    locked_run(&own, "object.import", json!({ "files": files })).unwrap();
    let s = shared(dir.path());
    let r = unlocked::import_side_by_side(&s, None, files, Vec::new()).unwrap();
    assert_eq!(centres(&s), centres(&own));
    assert_eq!(r["own_places"], json!([]));
}

#[test]
fn pages_land_side_by_side_on_the_document_as_it_is_now() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let id = add_svg(&s);
    let tries = Arc::new(AtomicUsize::new(0));
    let t = tries.clone();
    set_hook(&s, move |s, _| {
        t.fetch_add(1, Ordering::SeqCst);
        nudge(s, id);
    });
    let undo = undo_len(&s);
    let files = json!([{ "path": four_pages(dir.path()), "pages": [1, 3, 4] }]);
    unlocked::import_side_by_side(&s, None, files, Vec::new()).unwrap();
    assert_eq!(tries.load(Ordering::SeqCst), 1, "read once, then replayed");
    assert_eq!(objects(&s), 4);
    assert_eq!(undo_len(&s), undo + 2, "the move and the import");
}
