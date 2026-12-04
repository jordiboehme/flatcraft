//! Cut, Copy and Paste of objects in the window: the keys, where they go
//! (a text field, the objects or a note), and the reasons of the dimmed
//! clipboard rows, driven through egui_kittest.

mod common;
use common::RunPlan;

use common::{AppHarness, app, app_mut, harness, import_square, session, to_prepare};
use egui::{Key, Modifiers, ViewportCommand};
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::clipboard::{self, ClipKey, Route, route};
use flatcraft::ui::prepare::Snapshot;
use flatcraft::ui::tools;
use flatcraft_engine::clipboard::NOTHING_TO_PASTE;
use flatcraft_mcp::SharedSession;

use common::prepare::*;

const CMD_SHIFT: Modifiers = Modifiers {
    command: true,
    shift: true,
    ..Modifiers::NONE
};

/// One square, selected, in Prepare.
fn rig() -> (tempfile::TempDir, SharedSession, AppHarness, u64) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    select(&s, &[id]);
    let mut h = harness(&dir, s.clone(), false);
    to_prepare(&mut h);
    h.run_plan();
    (dir, s, h, id)
}

fn ids(s: &SharedSession) -> Vec<u64> {
    state(s)["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["id"].as_u64().unwrap())
        .collect()
}

fn snap(h: &mut AppHarness) -> Snapshot {
    let ctx = h.ctx.clone();
    flatcraft::ui::prepare::snapshot(app_mut(h), &ctx)
}

fn copy(s: &SharedSession, ids: &[u64]) {
    s.lock()
        .unwrap()
        .execute(
            "object.copy",
            serde_json::json!({ "ids": ids }),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap();
}

fn clipboard_info(s: &SharedSession) -> Option<flatcraft_engine::clipboard::ClipboardInfo> {
    s.lock().unwrap().clipboard_info()
}

#[test]
fn cmd_c_then_cmd_v_pastes_a_step_aside() {
    let (_d, s, mut h, id) = rig();
    let before = object_centre(&s, id);
    press(&mut h, Modifiers::COMMAND, Key::C);
    assert_eq!(clipboard_info(&s).map(|c| c.count), Some(1));
    press(&mut h, Modifiers::COMMAND, Key::V);
    let all = ids(&s);
    assert_eq!(all.len(), 2);
    let new = *all.iter().find(|i| **i != id).unwrap();
    assert_eq!(selection(&s), vec![new]);
    let after = object_centre(&s, new);
    assert!((after.x - before.x - 10.0).abs() < 1e-6, "{after:?}");
    assert!((after.y - before.y - 10.0).abs() < 1e-6, "{after:?}");
}

#[test]
fn cmd_x_then_cmd_v_puts_it_back() {
    let (_d, s, mut h, id) = rig();
    let before = object_centre(&s, id);
    press(&mut h, Modifiers::COMMAND, Key::X);
    assert!(ids(&s).is_empty());
    press(&mut h, Modifiers::COMMAND, Key::V);
    let all = ids(&s);
    assert_eq!(all.len(), 1);
    let after = object_centre(&s, all[0]);
    assert!((after - before).hypot() < 1e-6, "{after:?} {before:?}");
}

#[test]
fn cmd_shift_v_pastes_in_place() {
    let (_d, s, mut h, id) = rig();
    press(&mut h, Modifiers::COMMAND, Key::C);
    press(&mut h, CMD_SHIFT, Key::V);
    let all = ids(&s);
    assert_eq!(all.len(), 2);
    let a = object_centre(&s, all[0]);
    let b = object_centre(&s, all[1]);
    assert!((a - b).hypot() < 1e-6, "{a:?} {b:?}");
    assert!(all.contains(&id));
}

#[test]
fn clipboard_keys_in_a_text_field_leave_the_objects_alone() {
    let (_d, s, mut h, id) = rig();
    h.get_by_label("Search commands").click();
    h.run_plan();
    assert!(h.ctx.text_edit_focused());
    press(&mut h, Modifiers::COMMAND, Key::C);
    press(&mut h, Modifiers::COMMAND, Key::X);
    press(&mut h, Modifiers::COMMAND, Key::V);
    press(&mut h, CMD_SHIFT, Key::V);
    assert_eq!(clipboard_info(&s), None);
    assert_eq!(ids(&s), vec![id]);
    assert_eq!(selection(&s), vec![id]);
}

#[test]
fn the_clipboard_keys_wait_inside_an_object() {
    let (_d, s, mut h, id) = rig();
    let doc_id = s.lock().unwrap().doc().id();
    flatcraft::ui::inside::enter(&mut app_mut(&mut h).ui.prepare, doc_id, id, Vec::new());
    h.run_plan();
    assert!(snap(&mut h).inside.is_some());
    press(&mut h, Modifiers::COMMAND, Key::X);
    assert_eq!(ids(&s), vec![id]);
    assert_eq!(clipboard_info(&s), None);
    press(&mut h, Modifiers::COMMAND, Key::C);
    assert_eq!(clipboard_info(&s), None);
}

#[test]
fn cmd_c_without_objects_still_copies_label_text() {
    let (_d, s, mut h, _) = rig();
    select(&s, &[]);
    h.run_plan();
    let sn = snap(&mut h);
    let st = &app(&h).ui.prepare;
    let copy = Route::Text(ViewportCommand::RequestCopy);
    // In Prepare with nothing selected, Cut and Copy go to label text.
    assert_eq!(route(ClipKey::Copy, false, false, Some((&sn, st))), copy);
    assert_eq!(
        route(ClipKey::Cut, false, false, Some((&sn, st))),
        Route::Text(ViewportCommand::RequestCut)
    );
    // An empty clipboard says why.
    assert_eq!(
        route(ClipKey::Paste, false, false, Some((&sn, st))),
        Route::Notice(NOTHING_TO_PASTE)
    );
    // Home, or Cut.
    assert_eq!(route(ClipKey::Copy, false, false, None), copy);
    assert_eq!(
        route(ClipKey::Paste, false, false, None),
        Route::Notice(clipboard::ONLY_IN_PREPARE)
    );
    assert_eq!(
        route(ClipKey::PasteInPlace, false, false, None),
        Route::Notice(clipboard::ONLY_IN_PREPARE)
    );
    // A text field in a dialog.
    assert_eq!(route(ClipKey::Copy, true, true, Some((&sn, st))), copy);
    assert_eq!(
        route(ClipKey::Paste, true, true, None),
        Route::Text(ViewportCommand::RequestPaste)
    );
    // A dialog without a focused text field: label text still copies,
    // and a Paste does nothing.
    assert_eq!(route(ClipKey::Copy, false, true, Some((&sn, st))), copy);
    assert_eq!(
        route(ClipKey::Paste, false, true, Some((&sn, st))),
        Route::Nothing
    );
    assert_eq!(route(ClipKey::Paste, false, true, None), Route::Nothing);
}

#[test]
fn the_objects_get_the_keys_in_prepare() {
    let (_d, s, mut h, _) = rig();
    let sn = snap(&mut h);
    let st = &app(&h).ui.prepare;
    assert_eq!(
        route(ClipKey::Copy, false, false, Some((&sn, st))),
        Route::Objects(ClipKey::Copy)
    );
    // A dialog keeps the keys from the objects.
    assert_eq!(
        route(ClipKey::Cut, false, true, Some((&sn, st))),
        Route::Text(ViewportCommand::RequestCut)
    );
    // A text field first.
    assert_eq!(
        route(ClipKey::Cut, true, false, Some((&sn, st))),
        Route::Text(ViewportCommand::RequestCut)
    );
    copy(&s, &[]);
    h.run_plan();
    let sn = snap(&mut h);
    let st = &app(&h).ui.prepare;
    assert_eq!(
        route(ClipKey::PasteInPlace, false, false, Some((&sn, st))),
        Route::Objects(ClipKey::PasteInPlace)
    );
}

#[test]
fn the_clipboard_rows_say_why_they_are_dimmed() {
    let (_d, s, mut h, id) = rig();
    let by = |id: &str| tools::by_id(id).unwrap();
    let sn = snap(&mut h);
    assert_eq!(by("copy").blocked(&sn), None);
    assert_eq!(by("cut").blocked(&sn), None);
    assert_eq!(by("paste").blocked(&sn), Some(NOTHING_TO_PASTE));
    assert_eq!(by("paste_in_place").blocked(&sn), Some(NOTHING_TO_PASTE));
    assert_eq!(
        by("paste_here").blocked(&sn),
        Some(clipboard::PASTE_HERE_NEEDS_A_SPOT)
    );
    select(&s, &[]);
    h.run_plan();
    let sn = snap(&mut h);
    assert_eq!(by("copy").blocked(&sn), Some(clipboard::SELECT_OBJECTS));
    assert_eq!(by("cut").blocked(&sn), Some(clipboard::SELECT_OBJECTS));
    assert_eq!(clipboard::SELECT_OBJECTS, "Select something first.");
    // Something on the clipboard: the Pastes can run, Paste here still
    // needs its point.
    copy(&s, &[id]);
    h.run_plan();
    let sn = snap(&mut h);
    assert_eq!(by("paste").blocked(&sn), None);
    assert_eq!(by("paste_in_place").blocked(&sn), None);
    assert_eq!(
        by("paste_here").blocked(&sn),
        Some(clipboard::PASTE_HERE_NEEDS_A_SPOT)
    );
    // Inside an object they all wait.
    select(&s, &[id]);
    h.run_plan();
    let doc_id = s.lock().unwrap().doc().id();
    flatcraft::ui::inside::enter(&mut app_mut(&mut h).ui.prepare, doc_id, id, Vec::new());
    h.run_plan();
    let sn = snap(&mut h);
    for t in ["cut", "copy", "paste", "paste_in_place", "paste_here"] {
        assert_eq!(by(t).blocked(&sn), Some(clipboard::INSIDE), "{t}");
    }
}

#[test]
fn a_paste_outside_prepare_says_where_to_go() {
    let (_d, s, mut h, id) = rig();
    copy(&s, &[id]);
    app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Home;
    h.run_plan();
    press(&mut h, Modifiers::COMMAND, Key::V);
    assert_eq!(ids(&s), vec![id]);
    let texts: Vec<String> = app(&h).ui.toasts.iter().map(|t| t.text.clone()).collect();
    assert!(
        texts.iter().any(|t| t == clipboard::ONLY_IN_PREPARE),
        "{texts:?}"
    );
}
