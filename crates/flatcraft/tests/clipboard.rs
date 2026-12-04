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

/// What the window asked for while the key was pressed (a text field's
/// Cut, Copy and Paste go out as viewport commands).
fn press_capture(h: &mut AppHarness, modifiers: Modifiers, key: Key) -> Vec<ViewportCommand> {
    common::capture(h, |h| press(h, modifiers, key)).viewport
}

#[test]
fn a_text_field_gets_its_cut_copy_and_paste() {
    let (_d, s, mut h, id) = rig();
    h.get_by_label("Search commands").click();
    h.run_plan();
    assert!(h.ctx.text_edit_focused());
    let cases = [
        (Modifiers::COMMAND, Key::C, ViewportCommand::RequestCopy),
        (Modifiers::COMMAND, Key::X, ViewportCommand::RequestCut),
        (Modifiers::COMMAND, Key::V, ViewportCommand::RequestPaste),
        (CMD_SHIFT, Key::V, ViewportCommand::RequestPaste),
        // The keyboard's own clipboard keys.
        (Modifiers::NONE, Key::Copy, ViewportCommand::RequestCopy),
        (Modifiers::NONE, Key::Cut, ViewportCommand::RequestCut),
        (Modifiers::NONE, Key::Paste, ViewportCommand::RequestPaste),
    ];
    for (m, k, want) in cases {
        let got = press_capture(&mut h, m, k);
        assert!(got.contains(&want), "{k:?}: {got:?}");
    }
    assert_eq!(clipboard_info(&s), None);
    assert_eq!(ids(&s), vec![id]);
}

#[test]
fn the_keyboards_own_clipboard_keys_work_on_objects() {
    let (_d, s, mut h, id) = rig();
    press(&mut h, Modifiers::NONE, Key::Copy);
    assert_eq!(clipboard_info(&s).map(|c| c.count), Some(1));
    press(&mut h, Modifiers::NONE, Key::Paste);
    assert_eq!(ids(&s).len(), 2);
    select(&s, &[id]);
    h.run_plan();
    press(&mut h, Modifiers::NONE, Key::Cut);
    assert!(!ids(&s).contains(&id));
}

#[test]
fn the_edit_menu_runs_the_clipboard_on_objects() {
    use flatcraft::ui::Action;
    use flatcraft::ui::menu_model::Cmd;
    let (_d, s, mut h, id) = rig();
    let ctx = h.ctx.clone();
    let menu = |h: &mut AppHarness, cmd: Cmd| {
        app_mut(h).apply(&ctx, vec![Action::Menu(cmd)]);
        h.run_plan();
    };
    let before = object_centre(&s, id);
    menu(&mut h, Cmd::Copy);
    assert_eq!(clipboard_info(&s).map(|c| c.count), Some(1));
    menu(&mut h, Cmd::Paste);
    assert_eq!(ids(&s).len(), 2);
    menu(&mut h, Cmd::PasteInPlace);
    let all = ids(&s);
    assert_eq!(all.len(), 3);
    let last = *all.iter().find(|i| selection(&s) == vec![**i]).unwrap();
    assert!((object_centre(&s, last) - before).hypot() < 1e-6);
    // Cut takes the pasted copy off again.
    menu(&mut h, Cmd::Cut);
    assert_eq!(ids(&s).len(), 2);
    assert!(!ids(&s).contains(&last));
    // Outside Prepare the menu does nothing to objects.
    app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Home;
    h.run_plan();
    menu(&mut h, Cmd::Paste);
    assert_eq!(ids(&s).len(), 2);
}

#[test]
fn a_one_object_auto_arrange_group_is_copied_as_the_group() {
    let (_d, s, mut h, id) = rig();
    let exec = |cmd: &str, p: serde_json::Value| {
        s.lock()
            .unwrap()
            .execute(cmd, p, flatcraft_engine::session::Origin::User)
            .unwrap()
    };
    let g = exec("group.auto_arrange", serde_json::json!({ "ids": [id] }))["group_id"]
        .as_u64()
        .unwrap();
    // The member is selected, as a click selects it.
    select(&s, &[id]);
    h.run_plan();
    let autos = |s: &SharedSession| {
        s.lock()
            .unwrap()
            .doc()
            .document
            .groups
            .iter()
            .filter(|n| n.auto_arrange.is_some())
            .count()
    };
    assert_eq!(autos(&s), 1);
    press(&mut h, Modifiers::COMMAND, Key::C);
    press(&mut h, Modifiers::COMMAND, Key::V);
    assert_eq!(ids(&s).len(), 2);
    assert_eq!(autos(&s), 2, "the group came along");
    assert!(ids(&s).contains(&id));
    assert!(
        s.lock()
            .unwrap()
            .doc()
            .document
            .groups
            .iter()
            .any(|n| n.id.0 == g)
    );
}

#[test]
fn a_member_cut_from_an_entered_group_pastes_back_into_it() {
    let (_d, s, mut h, a) = rig();
    let b = square_at(&s, 80.0);
    let c = square_at(&s, 160.0);
    let g = s
        .lock()
        .unwrap()
        .execute(
            "object.group",
            serde_json::json!({ "ids": [a, b, c] }),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap()["group_id"]
        .as_u64()
        .unwrap();
    let doc_id = s.lock().unwrap().doc().id();
    // Inside the group, member a picked (a double-click does this).
    app_mut(&mut h).ui.prepare.entered = Some((doc_id, g));
    select(&s, &[a]);
    h.run_plan();
    assert_eq!(snap(&mut h).entered, Some(g));
    press(&mut h, Modifiers::COMMAND, Key::X);
    assert!(!ids(&s).contains(&a));
    assert!(selection(&s).is_empty());
    // Still in the group: the paste joins it.
    assert_eq!(snap(&mut h).entered, Some(g));
    press(&mut h, Modifiers::COMMAND, Key::V);
    let pasted = selection(&s);
    assert_eq!(pasted.len(), 1);
    let parent = s
        .lock()
        .unwrap()
        .doc()
        .document
        .tree()
        .parent(flatcraft_core::document::ObjectId(pasted[0]));
    assert_eq!(parent.map(|p| p.0), Some(g));
}
