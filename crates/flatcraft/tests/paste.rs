//! Paste from other apps and Copy to them, in the window, with a fake
//! system clipboard (never the real one).

mod common;
use common::RunPlan;

use common::held::run;
use common::prepare::{press, select, state};
use common::{
    AppHarness, FakeClipboard, app, app_mut, harness_with, import_square, session, to_prepare,
    wait_for_clipboard,
};
use egui::{Key, Modifiers};
use flatcraft::ui::Action;
use flatcraft::ui::sysclip::{self, WRITE_NAMES};
use flatcraft_engine::paste::offer::MARKER;
use flatcraft_engine::session::Origin;
use flatcraft_import::text::testing;
use flatcraft_mcp::SharedSession;
use serde_json::json;

/// A session with the test fonts.
fn text_session(dir: &tempfile::TempDir) -> SharedSession {
    let s = session(dir);
    s.lock().unwrap().set_fonts(testing::fixed_library());
    s
}

/// Prepare on `s`, with `fake` as the system clipboard (and as an agent's
/// window with `agent`).
fn rig(
    dir: &tempfile::TempDir,
    s: &SharedSession,
    fake: &FakeClipboard,
    agent: bool,
) -> AppHarness {
    let fake = fake.clone();
    let mut h = harness_with(dir, s.clone(), move |app| {
        let app = app.with_system_clipboard(fake);
        if agent { app.with_agent() } else { app }
    });
    to_prepare(&mut h);
    h.run_plan();
    h
}

fn text(s: &SharedSession, words: &str) -> u64 {
    run(
        s,
        "object.text",
        json!({ "text": words, "at": { "x": 100.0, "y": 150.0 } }),
    )["id"]
        .as_u64()
        .unwrap()
}

fn ids(s: &SharedSession) -> Vec<u64> {
    state(s)["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["id"].as_u64().unwrap())
        .collect()
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|n| (*n).to_string()).collect()
}

const ALL_FOUR: [&str; 4] = [MARKER, WRITE_NAMES.svg, WRITE_NAMES.pdf, WRITE_NAMES.png];

#[test]
fn copy_writes_marker_svg_pdf_png_and_text_in_one_write() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let sq = import_square(&s);
    let t = text(&s, "Hello\nthere");
    select(&s, &[t, sq]);
    let fake = FakeClipboard::working();
    let mut h = rig(&dir, &s, &fake, false);
    press(&mut h, Modifiers::COMMAND, Key::C);
    wait_for_clipboard(&mut h);
    let g = fake.state();
    assert_eq!(g.writes, vec![names(&ALL_FOUR)]);
    assert_eq!(g.text.as_deref(), Some("Hello\nthere"));
    // The marker holds this window's token.
    assert_eq!(g.formats[MARKER], app(&h).sysclip.token());
    assert_eq!(app(&h).sysclip.token().len(), 32);
    assert_eq!(app(&h).sysclip.copies_made(), 1);
    let svg = String::from_utf8(g.formats[WRITE_NAMES.svg].clone()).unwrap();
    assert!(svg.contains(&format!("object-{sq}")), "{svg}");
    assert!(g.formats[WRITE_NAMES.pdf].starts_with(b"%PDF"));
    let png = &g.formats[WRITE_NAMES.png];
    let dpi = flatcraft_import::dpi::read_dpi(png).unwrap();
    assert!((dpi - sysclip::PNG_DPI).abs() < 0.05, "{dpi}");
    // The bytes were made and written on the worker, never in a frame.
    assert_eq!(
        g.write_threads,
        vec![Some("flatcraft-clipboard".to_string())]
    );
    // The object clipboard got both, as before.
    let count = s.lock().unwrap().clipboard_info().map(|c| c.count);
    assert_eq!(count, Some(2));
}

#[test]
fn cut_writes_the_same_before_the_objects_go() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let sq = import_square(&s);
    select(&s, &[sq]);
    let want = flatcraft_engine::paste::out::snapshot(&s.lock().unwrap(), &[sq])
        .unwrap()
        .outgoing()
        .svg
        .expect("the square's SVG");
    let fake = FakeClipboard::working();
    let mut h = rig(&dir, &s, &fake, false);
    press(&mut h, Modifiers::COMMAND, Key::X);
    wait_for_clipboard(&mut h);
    {
        let g = fake.state();
        assert_eq!(g.writes, vec![names(&ALL_FOUR)]);
        assert_eq!(g.formats[WRITE_NAMES.svg], want.as_bytes());
        assert_eq!(g.text, None);
    }
    assert!(ids(&s).is_empty());
    run(&s, "edit.undo", json!({}));
    assert_eq!(ids(&s), vec![sq]);
}

#[test]
fn copy_without_a_plotter_still_writes_the_marker() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let sq = import_square(&s);
    select(&s, &[sq]);
    s.lock().unwrap().doc_mut().document.job.plotter_id = "gone".into();
    let fake = FakeClipboard::working();
    let mut h = rig(&dir, &s, &fake, false);
    press(&mut h, Modifiers::COMMAND, Key::C);
    wait_for_clipboard(&mut h);
    let g = fake.state();
    assert_eq!(g.writes, vec![names(&[MARKER])]);
    assert_eq!(g.text, None);
    assert_eq!(s.lock().unwrap().clipboard_info().map(|c| c.count), Some(1));
}

#[test]
fn an_agents_copy_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let sq = import_square(&s);
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(&[("public.utf8-plain-text", b"old")], Some("old"));
    let mut h = rig(&dir, &s, &fake, true);
    s.lock()
        .unwrap()
        .execute("object.copy", json!({ "ids": [sq] }), Origin::Agent)
        .unwrap();
    h.run_plan();
    wait_for_clipboard(&mut h);
    assert_eq!(s.lock().unwrap().clipboard_info().map(|c| c.count), Some(1));
    let g = fake.state();
    assert!(g.writes.is_empty(), "{:?}", g.writes);
    assert_eq!(g.text.as_deref(), Some("old"));
}

#[test]
fn a_refused_cut_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let sq = import_square(&s);
    let g = run(
        &s,
        "group.auto_copy",
        json!({ "id": sq, "frame": { "x": 10.0, "y": 10.0, "w": 130.0, "h": 70.0 } }),
    )["group_id"]
        .as_u64()
        .unwrap();
    let units: Vec<u64> = {
        let tree = s.lock().unwrap().doc().document.tree();
        tree.children(Some(flatcraft_core::document::ObjectId(g)))
            .into_iter()
            .map(|u| u.0)
            .collect()
    };
    assert!(units.len() >= 2, "{units:?}");
    let copy = units[1];
    select(&s, &[copy]);
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(&[("public.utf8-plain-text", b"old")], Some("old"));
    let mut h = rig(&dir, &s, &fake, false);
    let before = ids(&s);
    // The key, as the person presses it (the row is dimmed), and the
    // action itself, which the engine refuses.
    press(&mut h, Modifiers::COMMAND, Key::X);
    let doc_id = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(
        &ctx,
        vec![Action::CopyOut {
            doc_id,
            ids: vec![copy],
            cut: true,
        }],
    );
    h.run_plan();
    wait_for_clipboard(&mut h);
    assert_eq!(ids(&s), before);
    let g = fake.state();
    assert!(g.writes.is_empty(), "{:?}", g.writes);
    assert_eq!(g.text.as_deref(), Some("old"));
    assert_eq!(
        g.formats.keys().cloned().collect::<Vec<_>>(),
        names(&["public.utf8-plain-text"])
    );
}

/// A clipboard that cannot be reached gets no SVG, PDF or PNG made for
/// it: the old tests (with the harness's unavailable fake) stay cheap,
/// and so does a copy while the system clipboard is broken.
#[test]
fn an_unavailable_clipboard_gets_no_bytes_made() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let sq = import_square(&s);
    select(&s, &[sq]);
    let fake = FakeClipboard::unavailable();
    let mut h = rig(&dir, &s, &fake, false);
    press(&mut h, Modifiers::COMMAND, Key::C);
    wait_for_clipboard(&mut h);
    assert_eq!(s.lock().unwrap().clipboard_info().map(|c| c.count), Some(1));
    assert_eq!(app(&h).sysclip.copies_made(), 0);
    assert!(fake.state().writes.is_empty());
}

#[test]
fn the_harness_never_builds_a_native_clipboard() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let sq = import_square(&s);
    select(&s, &[sq]);
    let mut h = common::harness(&dir, s.clone(), false);
    to_prepare(&mut h);
    press(&mut h, Modifiers::COMMAND, Key::C);
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_clipboard(&mut h);
    assert_eq!(ids(&s).len(), 2);
    assert_eq!(sysclip::native_contexts_made(), 0);
}

/// The bytes for other apps are made on the clipboard worker only: no
/// other code of the window calls `outgoing`.
#[test]
fn outgoing_runs_only_on_the_clipboard_worker() {
    fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                rust_files(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    let needle = concat!(".outgoing", "()");
    let callers: Vec<_> = files
        .iter()
        .filter(|f| std::fs::read_to_string(f).unwrap().contains(needle))
        .map(|f| f.strip_prefix(&src).unwrap().display().to_string())
        .collect();
    assert_eq!(
        callers,
        vec![format!("ui{}sysclip.rs", std::path::MAIN_SEPARATOR)]
    );
    let text = std::fs::read_to_string(src.join("ui/sysclip.rs")).unwrap();
    let work = text.find("\nfn work(").expect("the worker's loop");
    let end = work + 1 + text[work + 1..].find("\nfn ").expect("the next fn");
    let at: Vec<usize> = text.match_indices(needle).map(|(i, _)| i).collect();
    assert_eq!(at.len(), 1, "{at:?}");
    assert!(
        (work..end).contains(&at[0]),
        "outgoing is called outside the worker's loop"
    );
}
