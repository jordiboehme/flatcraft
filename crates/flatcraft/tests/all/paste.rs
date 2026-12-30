//! Paste from other apps and Copy to them, in the window, with a fake
//! system clipboard (never the real one).

use crate::common;
use common::RunPlan;

use common::held::run;
use common::prepare::{press, select, state};
use common::{
    AppHarness, FakeClipboard, app, app_mut, harness_with, import_square, session, to_layout,
    wait_for_clipboard, wait_for_long,
};
use egui::{Key, Modifiers};
use flatcraft::ui::Action;
use flatcraft::ui::sysclip::{self, WRITE_NAMES};
use flatcraft_engine::paste::offer::{Kind, MARKER};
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
    to_layout(&mut h);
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
    to_layout(&mut h);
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

// ------------------------------------------------------- paste from apps

const SQUARE_20: &[u8] = include_bytes!("../../../flatcraft-engine/tests/fixtures/square_20mm.svg");
const DOT_NO_DPI: &[u8] = include_bytes!("../../../flatcraft-import/tests/fixtures/dot_no_dpi.png");
const MISSING_FONT_RTF: &[u8] =
    include_bytes!("../../../flatcraft-engine/tests/fixtures/missing_font.rtf");

/// A view where 1 mm is 8 points and `mm` sits at the canvas centre: the
/// canvas then shows only mat, so the view centre is `mm`.
fn close_view(h: &mut AppHarness, mm: kurbo::Point) -> flatcraft::ui::canvas::CanvasView {
    let rect = app(h).ui.prepare.canvas_rect;
    let view = flatcraft::ui::canvas::CanvasView {
        offset: rect.center().to_vec2() - egui::vec2(mm.x as f32, mm.y as f32) * 8.0,
        px_per_mm: 8.0,
    };
    let p = &mut app_mut(h).ui.prepare;
    p.view = view;
    p.fit_pending = false;
    h.run_plan();
    view
}

/// Right-clicks `p` (press and release in one frame).
fn right_click(h: &mut AppHarness, p: egui::Pos2) {
    common::wait_for_workers(h);
    h.event(egui::Event::PointerMoved(p));
    h.run_plan();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    h.run_plan();
}

/// Waits for the read of a Paste, then for its long command.
fn wait_for_paste(h: &mut AppHarness) {
    wait_for_clipboard(h);
    wait_for_long(h);
}

fn objects(s: &SharedSession) -> Vec<serde_json::Value> {
    state(s)["objects"].as_array().unwrap().clone()
}

/// The object that came last, and its box.
fn newest(s: &SharedSession) -> (serde_json::Value, [f64; 4]) {
    let o = objects(s).last().cloned().unwrap();
    let b = &o["bounds_mm"];
    let f = |k: &str| b[k].as_f64().unwrap();
    let r = [f("x0"), f("y0"), f("x1"), f("y1")];
    (o, r)
}

fn close(a: [f64; 4], b: [f64; 4], tol: f64) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < tol)
}

fn centre(r: [f64; 4]) -> [f64; 2] {
    [(r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0]
}

fn toast_texts(h: &AppHarness) -> Vec<(String, Option<String>)> {
    app(h)
        .ui
        .toasts
        .iter()
        .map(|t| (t.text.clone(), t.detail.clone()))
        .collect()
}

/// The box an import of `bytes` as a file gets in a fresh session.
fn imported_box(dir: &tempfile::TempDir, name: &str, bytes: &[u8]) -> [f64; 4] {
    let s = session(dir);
    let path = dir.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    let id = run(&s, "object.import", json!({ "path": path }))["id"]
        .as_u64()
        .unwrap();
    let b = common::prepare::bounds(&s, id);
    let f = |k: &str| b[k].as_f64().unwrap();
    [f("x0"), f("y0"), f("x1"), f("y1")]
}

#[test]
fn copy_in_flatcraft_then_cmd_v_pastes_the_objects() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let sq = import_square(&s);
    select(&s, &[sq]);
    let before = common::prepare::bounds(&s, sq);
    let fake = FakeClipboard::working();
    let mut h = rig(&dir, &s, &fake, false);
    press(&mut h, Modifiers::COMMAND, Key::C);
    wait_for_clipboard(&mut h);
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    let all = ids(&s);
    assert_eq!(all.len(), 2);
    let (o, b) = newest(&s);
    assert_eq!(o["name"], "square");
    // Where it was, a step aside.
    let x0 = before["x0"].as_f64().unwrap();
    let y0 = before["y0"].as_f64().unwrap();
    assert!(
        (b[0] - x0 - 10.0).abs() < 1e-6 && (b[1] - y0 - 10.0).abs() < 1e-6,
        "{b:?}"
    );
}

#[test]
fn a_newer_copy_in_another_app_wins_over_the_object_clipboard() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let sq = import_square(&s);
    select(&s, &[sq]);
    let fake = FakeClipboard::working();
    let mut h = rig(&dir, &s, &fake, false);
    press(&mut h, Modifiers::COMMAND, Key::C);
    wait_for_clipboard(&mut h);
    fake.copy_in_other_app(&[], Some("Hello"));
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    let (o, _) = newest(&s);
    assert_eq!(o["kind"], "text", "{o}");
    assert_eq!(o["name"], "Hello", "{o}");
    assert_eq!(ids(&s).len(), 2);
}

/// A Copy whose write fails, or lands without FlatCraft's marker, still
/// pastes its objects: the other app's older copy never wins (also with
/// Cmd+V before the write is answered), until another app had the focus
/// or the next Copy lands.
#[test]
fn a_copy_that_missed_the_clipboard_still_pastes_the_objects() {
    for broken in ["the write fails", "the marker is left out"] {
        let dir = tempfile::tempdir().unwrap();
        let s = text_session(&dir);
        let sq = import_square(&s);
        select(&s, &[sq]);
        let fake = FakeClipboard::working();
        fake.copy_in_other_app(&[], Some("Hello"));
        if broken == "the write fails" {
            fake.state().fail_writes = true;
        } else {
            fake.state().drop_marker = true;
        }
        let mut h = rig(&dir, &s, &fake, false);
        press(&mut h, Modifiers::COMMAND, Key::C);
        press(&mut h, Modifiers::COMMAND, Key::V);
        wait_for_paste(&mut h);
        assert_eq!(ids(&s).len(), 2, "{broken}");
        assert_eq!(newest(&s).0["name"], "square", "{broken}");
        // Another app had the focus: what the clipboard holds wins again.
        h.event(egui::Event::WindowFocused(false));
        h.run_plan();
        h.event(egui::Event::WindowFocused(true));
        h.run_plan();
        wait_for_clipboard(&mut h);
        press(&mut h, Modifiers::COMMAND, Key::V);
        wait_for_paste(&mut h);
        let (o, _) = newest(&s);
        if broken == "the write fails" {
            assert_eq!(o["name"], "Hello", "{broken}: {o}");
        } else {
            // The shapes the write left are pasted as another app's.
            assert_eq!(o["name"], "Pasted SVG", "{broken}: {o}");
        }
    }
}

/// The next Copy that lands ends the fallback.
#[test]
fn a_copy_that_lands_ends_the_fallback_to_the_objects() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let sq = import_square(&s);
    select(&s, &[sq]);
    let fake = FakeClipboard::working();
    fake.state().fail_writes = true;
    let mut h = rig(&dir, &s, &fake, false);
    press(&mut h, Modifiers::COMMAND, Key::C);
    wait_for_clipboard(&mut h);
    fake.state().fail_writes = false;
    press(&mut h, Modifiers::COMMAND, Key::C);
    wait_for_clipboard(&mut h);
    // Another app copies without taking the focus (a clipboard tool).
    fake.copy_in_other_app(&[], Some("Hello"));
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    let (o, _) = newest(&s);
    assert_eq!(o["name"], "Hello", "{o}");
}

#[test]
fn a_marker_from_another_flatcraft_pastes_its_svg() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let sq = import_square(&s);
    run(&s, "object.copy", json!({ "ids": [sq] }));
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(&[(MARKER, b"other"), (WRITE_NAMES.svg, SQUARE_20)], None);
    let mut h = rig(&dir, &s, &fake, false);
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    let (o, b) = newest(&s);
    assert_eq!(o["name"], "Pasted SVG");
    assert!(
        close(
            [0.0, 0.0, b[2] - b[0], b[3] - b[1]],
            [0.0, 0.0, 20.0, 20.0],
            0.01
        ),
        "{b:?}"
    );
}

#[test]
fn cmd_v_of_an_svg_keeps_its_place_on_the_page_as_import_does() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(&[(WRITE_NAMES.svg, SQUARE_20)], None);
    let mut h = rig(&dir, &s, &fake, false);
    close_view(&mut h, kurbo::Point::new(100.0, 80.0));
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    let (_, b) = newest(&s);
    let want = imported_box(&dir, "square.svg", SQUARE_20);
    assert!(close(b, want, 1e-6), "{b:?} vs {want:?}");
    assert!(
        (b[2] - b[0] - 20.0).abs() < 0.01 && (b[3] - b[1] - 20.0).abs() < 0.01,
        "{b:?}"
    );
}

#[test]
fn cmd_v_of_a_picture_lands_centred_in_the_view_at_true_size() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(&[("public.png", DOT_NO_DPI)], None);
    let mut h = rig(&dir, &s, &fake, false);
    close_view(&mut h, kurbo::Point::new(100.0, 80.0));
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    let (o, b) = newest(&s);
    assert_eq!(o["name"], "Pasted picture");
    let c = centre(b);
    assert!(
        (c[0] - 100.0).abs() < 0.5 && (c[1] - 80.0).abs() < 0.5,
        "{b:?}"
    );
    // At 96 dpi, as the engine reads a picture without one.
    let id = o["id"].as_u64().unwrap();
    let png = match &s
        .lock()
        .unwrap()
        .doc()
        .document
        .get(flatcraft_core::document::ObjectId(id))
        .unwrap()
        .source
    {
        flatcraft_core::document::Source::Raster { bytes, .. } => bytes.to_vec(),
        other => panic!("{other:?}"),
    };
    let dpi = flatcraft_import::dpi::read_dpi(&png).unwrap();
    assert!((dpi - 96.0).abs() < 0.05, "{dpi}");
}

#[test]
fn paste_here_puts_the_pasted_svg_top_left_at_the_click() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(&[(WRITE_NAMES.svg, SQUARE_20)], None);
    let mut h = rig(&dir, &s, &fake, false);
    let view = close_view(&mut h, kurbo::Point::new(100.0, 80.0));
    let spot = kurbo::Point::new(120.0, 90.0);
    let p = view.mm_to_screen(spot);
    right_click(&mut h, p);
    // The menu's look at the clipboard.
    wait_for_clipboard(&mut h);
    let at = app(&h).ui.prepare.context_at_mm.expect("the point");
    let menu = h.get_by_role(Role::Menu);
    let row = menu
        .query_all_by_role(Role::Button)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("Paste here"))
        })
        .expect("the Paste here row");
    assert!(!row.accesskit_node().is_disabled());
    row.click();
    h.run_plan();
    wait_for_paste(&mut h);
    let (o, b) = newest(&s);
    assert_eq!(o["name"], "Pasted SVG");
    assert!(
        (b[0] - at[0]).abs() < 0.5 && (b[1] - at[1]).abs() < 0.5,
        "{b:?} {at:?}"
    );
}

/// A picture carries no place, so Paste in place lands it like Paste: in
/// the middle of the view, also inside an entered group (which it
/// joins). Shapes keep their page place there instead
/// (`paste_in_place_inside_an_entered_group_keeps_the_page_place`).
#[test]
fn paste_in_place_of_a_picture_lands_like_paste() {
    let dir = tempfile::tempdir().unwrap();
    for in_group in [false, true] {
        let mut boxes = Vec::new();
        for mods in [Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::SHIFT] {
            let s = session(&dir);
            let fake = FakeClipboard::working();
            fake.copy_in_other_app(&[("public.png", DOT_NO_DPI)], None);
            let mut h = rig(&dir, &s, &fake, false);
            let g = in_group.then(|| entered_group(&mut h, &s));
            close_view(&mut h, kurbo::Point::new(100.0, 80.0));
            let before = ids(&s).len();
            press(&mut h, mods, Key::V);
            wait_for_paste(&mut h);
            assert_eq!(ids(&s).len(), before + 1, "{mods:?}");
            let (o, b) = newest(&s);
            assert_eq!(o["name"], "Pasted picture");
            assert_eq!(parent_of(&s, o["id"].as_u64().unwrap()), g, "{mods:?}");
            let c = centre(b);
            assert!(
                (c[0] - 100.0).abs() < 0.5 && (c[1] - 80.0).abs() < 0.5,
                "{mods:?} {b:?}"
            );
            boxes.push(b);
        }
        assert!(close(boxes[0], boxes[1], 1e-6), "{boxes:?}");
    }
}

/// A plain group of two squares, entered in the window.
fn entered_group(h: &mut AppHarness, s: &SharedSession) -> u64 {
    let a = import_square(s);
    let b = import_square(s);
    run(
        s,
        "object.move",
        json!({ "ids": [b], "x_mm": 60.0, "y_mm": 10.0 }),
    );
    let g = run(s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    select(s, &[a]);
    let doc = s.lock().unwrap().doc().id();
    app_mut(h).ui.prepare.entered = Some((doc, g));
    h.run_plan();
    g
}

fn parent_of(s: &SharedSession, id: u64) -> Option<u64> {
    let st = s.lock().unwrap();
    let tree = st.doc().document.tree();
    tree.parent(flatcraft_core::document::ObjectId(id))
        .map(|g| g.0)
}

#[test]
fn an_external_paste_inside_an_entered_group_joins_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(&[(WRITE_NAMES.svg, SQUARE_20)], None);
    let mut h = rig(&dir, &s, &fake, false);
    let g = entered_group(&mut h, &s);
    close_view(&mut h, kurbo::Point::new(100.0, 80.0));
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    let (o, b) = newest(&s);
    assert_eq!(o["name"], "Pasted SVG");
    assert_eq!(parent_of(&s, o["id"].as_u64().unwrap()), Some(g));
    // Into a group it lands in the view, not at its page place.
    let c = centre(b);
    assert!(
        (c[0] - 100.0).abs() < 0.5 && (c[1] - 80.0).abs() < 0.5,
        "{b:?}"
    );
}

#[test]
fn own_objects_pasted_inside_an_entered_group_land_centred_in_the_view() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let fake = FakeClipboard::working();
    let mut h = rig(&dir, &s, &fake, false);
    let g = entered_group(&mut h, &s);
    press(&mut h, Modifiers::COMMAND, Key::C);
    wait_for_clipboard(&mut h);
    close_view(&mut h, kurbo::Point::new(100.0, 80.0));
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    let (o, b) = newest(&s);
    assert_eq!(o["name"], "square");
    assert_eq!(parent_of(&s, o["id"].as_u64().unwrap()), Some(g));
    let c = centre(b);
    assert!(
        (c[0] - 100.0).abs() < 0.5 && (c[1] - 80.0).abs() < 0.5,
        "{b:?}"
    );
}

#[test]
fn an_external_paste_is_one_undo_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(&[(WRITE_NAMES.svg, SQUARE_20)], None);
    let mut h = rig(&dir, &s, &fake, false);
    let undo = common::undo_len(&s);
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    assert_eq!(common::undo_len(&s), undo + 1);
    assert_eq!(ids(&s).len(), 1);
    // Cmd+Z: on macOS the menu bar takes the key and sends Undo.
    if cfg!(target_os = "macos") {
        let ctx = h.ctx.clone();
        app_mut(&mut h).apply(
            &ctx,
            vec![Action::Menu(flatcraft::ui::menu_model::Cmd::Undo)],
        );
        h.run_plan();
    } else {
        press(&mut h, Modifiers::COMMAND, Key::Z);
    }
    assert!(ids(&s).is_empty());
}

#[test]
fn a_pasted_picture_gets_the_card_of_an_imported_one() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    // A square where the picture lands: the card offers Place beside.
    let sq = import_square(&s);
    let b = common::prepare::bounds(&s, sq);
    let f = |k: &str| b[k].as_f64().unwrap();
    let under = kurbo::Point::new((f("x0") + f("x1")) / 2.0, (f("y0") + f("y1")) / 2.0);
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(&[("public.png", DOT_NO_DPI)], None);
    let mut h = rig(&dir, &s, &fake, false);
    close_view(&mut h, under);
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    let card = app(&h).ui.prepare.report.clone().expect("the paste card");
    assert_eq!(card.title, "Pasted a picture");
    assert!(card.shows());
    // It went through the import's branch: traced with the default
    // settings, ready for Trace again, and no dialog in the way.
    assert!(app(&h).ui.trace.is_none());
    let (o, _) = newest(&s);
    assert_eq!(o["kind"], "raster", "{o}");
}

#[test]
fn nothing_usable_shows_the_card_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let sq = import_square(&s);
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(&[("com.example.thing", b"x")], None);
    let mut h = rig(&dir, &s, &fake, false);
    let undo = common::undo_len(&s);
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    let (title, detail) = toast_texts(&h).last().cloned().expect("a card");
    assert_eq!(title, "Nothing FlatCraft can paste");
    let detail = detail.unwrap();
    assert!(
        detail.contains("something FlatCraft cannot read"),
        "{detail}"
    );
    assert_eq!(common::undo_len(&s), undo);
    assert_eq!(ids(&s), vec![sq]);
}

#[test]
fn a_file_link_to_nothing_import_takes_gives_the_card() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let notes = dir.path().join("notes.txt");
    std::fs::write(&notes, "hi").unwrap();
    let gone = dir.path().join("a.svg");
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(&[], Some("notes.txt\na.svg"));
    fake.link_files(&[&notes, &gone]);
    let mut h = rig(&dir, &s, &fake, false);
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    let (title, detail) = toast_texts(&h).last().cloned().expect("a card");
    assert_eq!(title, "Nothing FlatCraft can paste");
    let detail = detail.unwrap();
    assert!(
        detail.contains("a file link to a file FlatCraft cannot import")
            && detail.contains("Import"),
        "{detail}"
    );
    assert!(ids(&s).is_empty());
}

const DOT_TIFF: &[u8] = include_bytes!("../../../flatcraft-import/tests/fixtures/dot_200dpi.tif");

/// Looks at the clipboard and gives the kinds Paste would take.
fn offer(h: &mut AppHarness) -> Option<Vec<Kind>> {
    app_mut(h).sysclip.look();
    wait_for_clipboard(h);
    app(h).sysclip.offer(false)
}

#[test]
fn a_pixelmator_copy_pastes_the_picture_not_the_file_link() {
    // Pixelmator Pro's select all and copy: a link to a file it wrote,
    // the picture as TIFF, and its own formats.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let written = dir.path().join("Gruppe.tiff");
    std::fs::write(&written, DOT_TIFF).unwrap();
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(
        &[
            ("public.tiff", DOT_TIFF),
            ("NeXT TIFF v4.0 pasteboard type", DOT_TIFF),
            ("com.pixelmatorteam.pixelmator.layers", b"x"),
        ],
        None,
    );
    fake.state().image_png = Some(DOT_NO_DPI.to_vec());
    fake.link_files(&[&written]);
    let mut h = rig(&dir, &s, &fake, false);
    assert_eq!(offer(&mut h), Some(vec![Kind::Picture]));
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    assert!(
        toast_texts(&h)
            .iter()
            .all(|(t, _)| t != "Nothing FlatCraft can paste"),
        "{:?}",
        toast_texts(&h)
    );
    let (o, _) = newest(&s);
    assert_eq!(o["kind"], "raster", "{o}");
    assert_eq!(o["name"], "Pasted picture", "{o}");
    assert_eq!(ids(&s).len(), 1);
}

/// Keynote and Preview copy a photo as a PDF that only holds the photo,
/// next to the photo itself: Cmd+V pastes the photo, not an empty PDF.
#[test]
fn shapes_with_no_cut_lines_give_way_to_the_picture_next_to_them() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let fake = FakeClipboard::working();
    let pdf = flatcraft_import::pdf::testing::picture_pdf(8, 8);
    fake.copy_in_other_app(&[("com.adobe.pdf", &pdf), ("public.tiff", DOT_TIFF)], None);
    let mut h = rig(&dir, &s, &fake, false);
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    assert_eq!(ids(&s).len(), 1);
    let (o, _) = newest(&s);
    assert_eq!(o["name"], "Pasted picture", "{o}");
    // The PDF alone: the card, and nothing comes in.
    fake.copy_in_other_app(&[("com.adobe.pdf", &pdf)], None);
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    assert_eq!(ids(&s).len(), 1);
    let (title, detail) = toast_texts(&h).last().cloned().expect("a card");
    assert_eq!(title, "Nothing FlatCraft can paste");
    assert_eq!(detail.as_deref(), Some(sysclip::NO_CUT_LINES_CARD));
}

#[test]
fn a_finder_copy_of_an_svg_imports_it_like_a_drop() {
    // Finder: the link, the file's icon and its name as text.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let svg = dir.path().join("square.svg");
    std::fs::write(&svg, SQUARE_20).unwrap();
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(
        &[("com.apple.icns", b"icns"), ("public.tiff", b"icon")],
        Some("square.svg"),
    );
    fake.state().image_png = Some(DOT_NO_DPI.to_vec());
    fake.link_files(&[&svg]);
    let mut h = rig(&dir, &s, &fake, false);
    assert_eq!(offer(&mut h), Some(vec![Kind::Files]));
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    let (o, b) = newest(&s);
    assert_eq!(ids(&s).len(), 1);
    assert_eq!(o["name"], "square", "{o}");
    // As a drop: the same object as an import of the file.
    let s2 = session(&tempfile::tempdir().unwrap());
    run(&s2, "object.import", json!({ "path": svg }));
    let (o2, b2) = newest(&s2);
    assert_eq!(o["kind"], o2["kind"]);
    assert!(close(b, b2, 1e-9), "{b:?} {b2:?}");
    assert_eq!(
        state(&s)["objects"][0]["source"],
        state(&s2)["objects"][0]["source"]
    );
}

#[test]
fn an_unreadable_clipboard_falls_back_to_the_object_clipboard() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let sq = import_square(&s);
    select(&s, &[sq]);
    let fake = FakeClipboard::unavailable();
    let mut h = rig(&dir, &s, &fake, false);
    press(&mut h, Modifiers::COMMAND, Key::C);
    wait_for_clipboard(&mut h);
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    assert_eq!(ids(&s).len(), 2);
    assert_eq!(newest(&s).0["name"], "square");
}

#[test]
fn an_empty_clipboard_falls_back_to_the_object_clipboard() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let sq = import_square(&s);
    let fake = FakeClipboard::working();
    let mut h = rig(&dir, &s, &fake, true);
    s.lock()
        .unwrap()
        .execute("object.copy", json!({ "ids": [sq] }), Origin::Agent)
        .unwrap();
    h.run_plan();
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    assert_eq!(ids(&s).len(), 2);
    assert_eq!(newest(&s).0["name"], "square");
}

#[test]
fn cmd_v_reaches_the_card_while_paste_is_dimmed() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let fake = FakeClipboard::working();
    let mut h = rig(&dir, &s, &fake, false);
    // A look finds the clipboard empty.
    common::prepare::focus_window(&mut h);
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    assert_eq!(snap.clip_offer, Some(vec![]));
    assert_eq!(
        flatcraft::ui::tools::by_act(flatcraft::ui::tools::Act::Paste).blocked(&snap),
        Some(flatcraft::ui::clipboard::NOTHING_ANYWHERE)
    );
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    let (title, detail) = toast_texts(&h).last().cloned().expect("a card");
    assert_eq!(title, "Nothing FlatCraft can paste");
    assert!(detail.unwrap().contains("holds nothing"));
}

#[test]
fn a_text_in_a_font_that_is_not_installed_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(&[("public.rtf", MISSING_FONT_RTF)], Some("Hello"));
    let mut h = rig(&dir, &s, &fake, false);
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    let card = app(&h).ui.prepare.report.clone().expect("the paste card");
    assert_eq!(card.title, "Pasted 'Hello'");
    let codes: Vec<_> = card.found.iter().map(|i| i.code).collect();
    assert!(
        codes.contains(&flatcraft_engine::report::Code::MissingFont),
        "{codes:?}"
    );
    assert!(card.shows());
}

#[test]
fn copy_all_and_paste_into_a_new_tab_keeps_everything_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = import_square(&s);
    let c = import_square(&s);
    run(
        &s,
        "object.move",
        json!({ "ids": [b], "x_mm": 60.0, "y_mm": 30.0 }),
    );
    run(
        &s,
        "object.move",
        json!({ "ids": [c], "x_mm": 120.0, "y_mm": 80.0 }),
    );
    run(&s, "object.group", json!({ "ids": [a, b] }));
    run(&s, "object.set_cut", json!({ "ids": [c], "cut": false }));
    let fake = FakeClipboard::working();
    let mut h = rig(&dir, &s, &fake, false);
    let shape = |s: &SharedSession| {
        let st = state(s);
        let objects: Vec<_> = st["objects"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| {
                (
                    o["name"].clone(),
                    o["bounds_mm"].clone(),
                    o["cut_enabled"].clone(),
                    o["group"].is_null(),
                )
            })
            .collect();
        let groups = st["groups"].as_array().map_or(0, Vec::len);
        (objects, groups)
    };
    let before = shape(&s);
    assert_eq!(before.1, 1, "one group");
    assert_eq!(before.0.iter().filter(|o| !o.3).count(), 2, "{before:?}");
    assert!(before.0.iter().any(|o| o.2 == false), "{before:?}");
    press(&mut h, Modifiers::COMMAND, Key::A);
    press(&mut h, Modifiers::COMMAND, Key::C);
    wait_for_clipboard(&mut h);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::NewDocument]);
    h.run_plan();
    let first = s.lock().unwrap().docs[0].id();
    assert_ne!(s.lock().unwrap().doc().id(), first);
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    assert_eq!(shape(&s), before);
}

#[test]
fn a_copy_in_another_flatcraft_window_lands_where_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeClipboard::working();
    // The first window copies two squares.
    let one = session(&dir);
    let a = import_square(&one);
    let b = import_square(&one);
    run(
        &one,
        "object.move",
        json!({ "ids": [a], "x_mm": 40.0, "y_mm": 50.0 }),
    );
    run(
        &one,
        "object.move",
        json!({ "ids": [b], "x_mm": 90.0, "y_mm": 70.0 }),
    );
    select(&one, &[a, b]);
    let mut h1 = rig(&dir, &one, &fake, false);
    press(&mut h1, Modifiers::COMMAND, Key::C);
    wait_for_clipboard(&mut h1);
    let want = {
        let ba = common::prepare::bounds(&one, a);
        let bb = common::prepare::bounds(&one, b);
        let f = |v: &serde_json::Value, k: &str| v[k].as_f64().unwrap();
        [
            f(&ba, "x0").min(f(&bb, "x0")),
            f(&ba, "y0").min(f(&bb, "y0")),
            f(&ba, "x1").max(f(&bb, "x1")),
            f(&ba, "y1").max(f(&bb, "y1")),
        ]
    };
    // The second one (its own token) gets the SVG.
    let dir2 = tempfile::tempdir().unwrap();
    let two = session(&dir2);
    let mut h2 = rig(&dir2, &two, &fake, false);
    assert_ne!(app(&h1).sysclip.token(), app(&h2).sysclip.token());
    press(&mut h2, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h2);
    let (o, got) = newest(&two);
    assert_eq!(o["name"], "Pasted SVG");
    assert!(close(got, want, 0.01), "{got:?} vs {want:?}");
}

#[test]
fn an_svg_that_cannot_be_read_gives_way_to_the_text() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let sq = import_square(&s);
    run(&s, "object.copy", json!({ "ids": [sq] }));
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(&[(WRITE_NAMES.svg, SQUARE_20)], Some("Hello"));
    fake.state().unreadable = vec![WRITE_NAMES.svg.to_string()];
    let mut h = rig(&dir, &s, &fake, false);
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    let (o, _) = newest(&s);
    assert_eq!(o["kind"], "text", "{o}");
    assert_eq!(o["name"], "Hello", "{o}");
    assert_eq!(ids(&s).len(), 2);
}

#[test]
fn nothing_readable_from_another_app_never_pastes_the_older_objects() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let sq = import_square(&s);
    run(&s, "object.copy", json!({ "ids": [sq] }));
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(&[(WRITE_NAMES.svg, SQUARE_20)], None);
    fake.state().unreadable = vec![WRITE_NAMES.svg.to_string()];
    let mut h = rig(&dir, &s, &fake, false);
    let undo = common::undo_len(&s);
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    let (title, detail) = toast_texts(&h).last().cloned().expect("a card");
    assert_eq!(title, "Nothing FlatCraft can paste");
    assert!(
        detail.unwrap().contains("something FlatCraft cannot read"),
        "the card"
    );
    assert_eq!(common::undo_len(&s), undo);
    assert_eq!(ids(&s), vec![sq]);
}

#[test]
fn paste_in_place_inside_an_entered_group_keeps_the_page_place() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(&[(WRITE_NAMES.svg, SQUARE_20)], None);
    let mut h = rig(&dir, &s, &fake, false);
    let g = entered_group(&mut h, &s);
    close_view(&mut h, kurbo::Point::new(100.0, 80.0));
    press(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::V);
    wait_for_paste(&mut h);
    let (o, b) = newest(&s);
    assert_eq!(o["name"], "Pasted SVG");
    assert_eq!(parent_of(&s, o["id"].as_u64().unwrap()), Some(g));
    let want = imported_box(&dir, "square.svg", SQUARE_20);
    assert!(close(b, want, 1e-6), "{b:?} vs {want:?}");
}

#[test]
fn a_paste_from_another_app_selects_what_came_in() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let sq = import_square(&s);
    select(&s, &[sq]);
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(&[(WRITE_NAMES.svg, SQUARE_20)], None);
    let mut h = rig(&dir, &s, &fake, false);
    press(&mut h, Modifiers::COMMAND, Key::V);
    wait_for_paste(&mut h);
    let (o, _) = newest(&s);
    let id = o["id"].as_u64().unwrap();
    assert_ne!(id, sq);
    assert_eq!(common::prepare::selection(&s), vec![id]);
    assert_eq!(app(&h).ui.prepare.entered, None);
}

// ------------------------------------------------------------ paste as...

const SQUARE_PDF: &[u8] =
    include_bytes!("../../../flatcraft-import/tests/fixtures/square_20mm.pdf");
const WORDS_RTF: &[u8] = include_bytes!("../../../flatcraft-engine/tests/fixtures/words.rtf");

/// Right-clicks the empty mat at `p` and waits for the menu's look at the
/// clipboard.
fn mat_menu_at(h: &mut AppHarness, p: egui::Pos2) {
    right_click(h, p);
    wait_for_clipboard(h);
    h.run_plan();
}

/// Right-clicks the middle of the empty mat.
fn mat_menu(h: &mut AppHarness) {
    let p = app(h).ui.prepare.canvas_rect.center();
    mat_menu_at(h, p);
}

/// The "Paste as..." row of the open right-click menu.
fn paste_as_row(h: &AppHarness) -> egui_kittest::Node<'_> {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable as _;
    h.get_by_role(Role::Menu)
        .get_by_role_and_label(Role::Button, sysclip::PASTE_AS)
}

/// Opens the submenu of the right-click menu row `parent` and gives
/// its rows.
fn open_sub(h: &mut AppHarness, parent: &str) -> Vec<String> {
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    h.get_by_role(Role::Menu)
        .get_by_role_and_label(Role::Button, parent)
        .click();
    h.run_plan();
    h.run_plan();
    // The submenu sits inside the right-click menu: it is the menu
    // without the parent row.
    let sub = h
        .query_all_by_role(Role::Menu)
        .find(|m| {
            !m.query_all_by_role(Role::Button)
                .any(|b| b.accesskit_node().label().as_deref() == Some(parent))
        })
        .unwrap_or_else(|| panic!("the {parent} submenu is not open"));
    sub.query_all_by_role(Role::Button)
        .filter_map(|b| b.accesskit_node().label())
        .collect()
}

/// Opens the "Paste as..." submenu and gives its rows.
fn open_paste_as(h: &mut AppHarness) -> Vec<String> {
    open_sub(h, sysclip::PASTE_AS)
}

/// Clicks the row `label` of the open "Paste as..." submenu.
fn pick(h: &mut AppHarness, label: &str) {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable as _;
    h.query_all_by_role(Role::Button)
        .find(|b| {
            use egui_kittest::kittest::NodeT as _;
            b.accesskit_node().label().as_deref() == Some(label)
        })
        .unwrap_or_else(|| panic!("no row {label}"))
        .click();
    h.run_plan();
}

/// Hovers `rect` with the cards shown at once.
fn hover(h: &mut AppHarness, rect: egui::Rect) {
    h.ctx
        .global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
    h.hover_at(rect.center());
    h.run_plan();
    h.run_plan();
}

#[test]
fn paste_as_lists_only_the_kinds_on_the_clipboard_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(
        &[(WRITE_NAMES.svg, SQUARE_20), (WRITE_NAMES.pdf, SQUARE_PDF)],
        Some("Hello"),
    );
    let mut h = rig(&dir, &s, &fake, false);
    mat_menu(&mut h);
    use egui_kittest::kittest::NodeT as _;
    assert!(!paste_as_row(&h).accesskit_node().is_disabled());
    assert_eq!(
        open_paste_as(&mut h),
        ["Shapes (SVG)", "Shapes (PDF)", "Plain text"]
    );
}

#[test]
fn paste_as_is_dimmed_with_one_kind_or_nothing() {
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    for (text, why) in [
        (Some("Hello"), sysclip::ONE_KIND),
        (None, flatcraft::ui::clipboard::NOTHING_ANYWHERE),
        // A clipboard that cannot be read: nothing is known about it.
        (Some("unreadable"), sysclip::CLIPBOARD_UNKNOWN),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let fake = if text == Some("unreadable") {
            FakeClipboard::unavailable()
        } else {
            FakeClipboard::working()
        };
        fake.copy_in_other_app(&[], text);
        let mut h = rig(&dir, &s, &fake, false);
        mat_menu(&mut h);
        let row = paste_as_row(&h);
        assert!(row.accesskit_node().is_disabled(), "{why}");
        let r = row.rect();
        hover(&mut h, r);
        h.get_by_label(why);
        h.get_by_label(&flatcraft::ui::groups::full(sysclip::PASTE_AS_CARD));
        // A click on the dimmed row pastes nothing.
        paste_as_row(&h).click();
        h.run_plan();
        wait_for_paste(&mut h);
        assert!(ids(&s).is_empty(), "{why}");
    }
}

#[test]
fn paste_as_pdf_when_svg_is_also_there() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(
        &[(WRITE_NAMES.svg, SQUARE_20), (WRITE_NAMES.pdf, SQUARE_PDF)],
        None,
    );
    let mut h = rig(&dir, &s, &fake, false);
    let view = close_view(&mut h, kurbo::Point::new(100.0, 80.0));
    mat_menu_at(&mut h, view.mm_to_screen(kurbo::Point::new(120.0, 90.0)));
    open_paste_as(&mut h);
    pick(&mut h, "Shapes (PDF)");
    wait_for_paste(&mut h);
    assert_eq!(ids(&s).len(), 1);
    let (o, b) = newest(&s);
    assert_eq!(o["kind"], "pdf", "{o}");
    assert_eq!(o["name"], "Pasted PDF", "{o}");
    // Where Paste puts it: its place on its page, as Import.
    let want = imported_box(&dir, "square.pdf", SQUARE_PDF);
    assert!(close(b, want, 1e-6), "{b:?} vs {want:?}");
}

/// A row picked after another app copied something else says the
/// clipboard changed, not that it holds something unreadable.
#[test]
fn a_paste_as_row_whose_kind_is_gone_says_the_clipboard_changed() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(
        &[(WRITE_NAMES.svg, SQUARE_20), (WRITE_NAMES.pdf, SQUARE_PDF)],
        None,
    );
    let mut h = rig(&dir, &s, &fake, false);
    mat_menu(&mut h);
    open_paste_as(&mut h);
    fake.copy_in_other_app(&[], Some("Hello"));
    pick(&mut h, "Shapes (PDF)");
    wait_for_paste(&mut h);
    assert!(ids(&s).is_empty());
    let (title, detail) = toast_texts(&h).last().cloned().expect("a card");
    assert_eq!(title, sysclip::CHANGED);
    assert_eq!(detail.as_deref(), Some(sysclip::CHANGED_CARD));
}

#[test]
fn paste_as_svg_on_the_empty_mat_keeps_its_page_place() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(&[(WRITE_NAMES.svg, SQUARE_20)], Some("words"));
    let mut h = rig(&dir, &s, &fake, false);
    // The right-click far from the page place: only Paste here uses it.
    let view = close_view(&mut h, kurbo::Point::new(150.0, 150.0));
    mat_menu_at(&mut h, view.mm_to_screen(kurbo::Point::new(160.0, 170.0)));
    assert_eq!(open_paste_as(&mut h), ["Shapes (SVG)", "Plain text"]);
    pick(&mut h, "Shapes (SVG)");
    wait_for_paste(&mut h);
    let (o, b) = newest(&s);
    assert_eq!(o["name"], "Pasted SVG", "{o}");
    let want = imported_box(&dir, "square.svg", SQUARE_20);
    assert!(close(b, want, 1e-6), "{b:?} vs {want:?}");
}

#[test]
fn paste_as_plain_text_ignores_the_font() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(&[("public.rtf", WORDS_RTF)], Some("Hello"));
    let mut h = rig(&dir, &s, &fake, false);
    mat_menu(&mut h);
    assert_eq!(open_paste_as(&mut h), ["Text with its font", "Plain text"]);
    pick(&mut h, "Plain text");
    wait_for_paste(&mut h);
    let (o, _) = newest(&s);
    assert_eq!(o["kind"], "text", "{o}");
    let plain = flatcraft_import::text::library::FontLibrary::default_font();
    let font = &o["text"]["font"];
    assert_eq!(font["family"], plain.family.as_str(), "{o}");
    assert_eq!(
        font["postscript_name"],
        plain.postscript_name.as_str(),
        "{o}"
    );
    assert_eq!(o["text"]["size_mm"], 10.0, "{o}");
}

#[test]
fn every_paste_as_row_has_a_card() {
    use flatcraft_engine::paste::offer::Kind;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let sq = import_square(&s);
    select(&s, &[sq]);
    let fake = FakeClipboard::working();
    let mut h = rig(&dir, &s, &fake, false);
    // FlatCraft's copy (objects, SVG, PDF, picture), then rich text next
    // to it: every kind there is.
    press(&mut h, Modifiers::COMMAND, Key::C);
    wait_for_clipboard(&mut h);
    {
        let mut g = fake.state();
        g.formats.insert("public.rtf".into(), WORDS_RTF.to_vec());
        g.text = Some("Hello".into());
    }
    close_view(&mut h, kurbo::Point::new(150.0, 200.0));
    mat_menu(&mut h);
    let all = [
        Kind::Objects,
        Kind::Svg,
        Kind::Pdf,
        Kind::Picture,
        Kind::RichText,
        Kind::PlainText,
    ];
    // The card of the "Paste as..." row itself: see
    // `paste_as_is_dimmed_with_one_kind_or_nothing` (egui hides a card
    // while the submenu it opens on hover is open).
    let rows = open_paste_as(&mut h);
    assert_eq!(rows, all.map(sysclip::kind_label));
    for k in all {
        use egui::accesskit::Role;
        use egui_kittest::kittest::{NodeT as _, Queryable as _};
        let r = {
            let row = h
                .query_all_by_role(Role::Button)
                .find(|b| b.accesskit_node().label().as_deref() == Some(sysclip::kind_label(k)))
                .unwrap_or_else(|| panic!("{k:?}"));
            row.rect()
        };
        hover(&mut h, r);
        h.get_by_label(sysclip::kind_card(k));
        assert!(!sysclip::kind_card(k).contains('\u{2014}'));
    }
}

#[test]
fn paste_special_on_objects_has_paste_in_place_then_the_kinds() {
    use flatcraft::ui::context_menu::{Item, PASTE_SPECIAL};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let sq = import_square(&s);
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(
        &[(WRITE_NAMES.svg, SQUARE_20), (WRITE_NAMES.pdf, SQUARE_PDF)],
        None,
    );
    let mut h = rig(&dir, &s, &fake, false);
    let b = common::prepare::bounds(&s, sq);
    let f = |k: &str| b[k].as_f64().unwrap();
    let mid = kurbo::Point::new((f("x0") + f("x1")) / 2.0, (f("y0") + f("y1")) / 2.0);
    let view = close_view(&mut h, mid);
    mat_menu_at(&mut h, view.mm_to_screen(mid));
    {
        use egui::accesskit::Role;
        use egui_kittest::kittest::{NodeT as _, Queryable as _};
        let row = h
            .get_by_role(Role::Menu)
            .get_by_role_and_label(Role::Button, PASTE_SPECIAL);
        assert!(!row.accesskit_node().is_disabled());
    }
    let rows = open_sub(&mut h, PASTE_SPECIAL);
    let in_place = format!(
        "{} {}",
        Item::PasteInPlace.label(),
        Item::PasteInPlace.hint().unwrap()
    );
    assert_eq!(rows, [in_place.as_str(), "Shapes (SVG)", "Shapes (PDF)"]);
    pick(&mut h, "Shapes (PDF)");
    wait_for_paste(&mut h);
    assert_eq!(ids(&s).len(), 2);
    let (o, _) = newest(&s);
    assert_eq!(o["kind"], "pdf", "{o}");
}

/// The paste card names a text by its words, and SVG, PDF and pictures,
/// which come without a name, by their kind.
#[test]
fn the_paste_card_title_reads_naturally() {
    use flatcraft::ui::clipboard::paste_card_title as title;
    assert_eq!(title("Pasted picture"), "Pasted a picture");
    assert_eq!(title("Pasted SVG"), "Pasted an SVG");
    assert_eq!(title("Pasted PDF"), "Pasted a PDF");
    assert_eq!(title("Hello"), "Pasted 'Hello'");
}

/// The clipboard cards say that other apps take part: Copy and Cut give
/// them the cut lines, Paste and Paste in place take what they copied, and
/// Paste names file links. The Files row speaks of every copied file.
#[test]
fn the_clipboard_cards_name_other_apps() {
    use flatcraft::ui::tools::{Act, by_act};
    for act in [Act::CopyToClipboard, Act::CutToClipboard] {
        let card = by_act(act).description;
        assert!(
            card.contains("Other apps get its cut lines"),
            "{act:?}: {card}"
        );
    }
    let paste = by_act(Act::Paste).description;
    for part in [
        "another app",
        "SVG or PDF",
        "turned into cut lines",
        "file copied in Finder",
        "like a drop on the mat, not in the group",
    ] {
        assert!(paste.contains(part), "{part}: {paste}");
    }
    let in_place = by_act(Act::PasteInPlace).description;
    assert!(in_place.contains("another app"), "{in_place}");
    let here = by_act(Act::PasteHere).description;
    assert!(here.contains("from other apps"), "{here}");
    let files = sysclip::kind_card(Kind::Files);
    assert!(files.contains("the copied files"), "{files}");
    for card in [paste, in_place, here, files] {
        assert!(!card.contains('\u{2014}'), "{card}");
    }
}
