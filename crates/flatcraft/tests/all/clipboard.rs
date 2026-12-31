//! Cut, Copy and Paste of objects in the window: the keys, where they go
//! (a text field, the objects or a note), and the reasons of the dimmed
//! clipboard rows, driven through egui_kittest.

use crate::common;
use common::RunPlan;

use common::{AppHarness, app, app_mut, harness, import_square, session, to_layout};
use egui::{Key, Modifiers, ViewportCommand};
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::clipboard::{self, ClipKey, Landed, Route, route};
use flatcraft::ui::prepare::Snapshot;
use flatcraft::ui::tools;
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
    to_layout(&mut h);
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
    // With nothing known to paste, a Paste still reads the clipboard:
    // another app may hold something, else the card says why.
    assert_eq!(
        route(ClipKey::Paste, false, false, Some((&sn, st))),
        Route::Objects(ClipKey::Paste)
    );
    // Home, or Cut.
    assert_eq!(route(ClipKey::Copy, false, false, None), copy);
    assert_eq!(
        route(ClipKey::Paste, false, false, None),
        Route::Notice(clipboard::ONLY_IN_LAYOUT)
    );
    assert_eq!(
        route(ClipKey::PasteInPlace, false, false, None),
        Route::Notice(clipboard::ONLY_IN_LAYOUT)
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
    assert_eq!(by("paste").blocked(&sn), Some(clipboard::NOTHING_ANYWHERE));
    assert_eq!(
        by("paste_in_place").blocked(&sn),
        Some(clipboard::NOTHING_ANYWHERE)
    );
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
        texts.iter().any(|t| t == clipboard::ONLY_IN_LAYOUT),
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

// ------------------------------------------------- right-click and toast

/// A right-click at `p`, as a person does it.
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
    h.run_plan();
}

/// The accessible name of a menu item, with its key hint.
fn item_name(item: flatcraft::ui::context_menu::Item) -> String {
    match item.hint() {
        Some(hint) => format!("{} {hint}", item.label()),
        None => item.label().to_string(),
    }
}

/// A left-click at `p` that egui sees as a click.
fn click_point(h: &mut AppHarness, p: egui::Pos2) {
    h.hover_at(p);
    h.run_plan();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    h.run_plan();
}

fn toast_texts(h: &AppHarness) -> Vec<String> {
    app(h).ui.toasts.iter().map(|t| t.text.clone()).collect()
}

#[test]
fn paste_here_lands_at_the_right_click() {
    use egui::accesskit::Role;
    use flatcraft::ui::context_menu::Item;
    let (_d, s, mut h, id) = rig();
    let view = known_view(&mut h, kurbo::Point::new(100.0, 100.0));
    copy(&s, &[id]);
    h.run_plan();
    let p = view.mm_to_screen(kurbo::Point::new(150.0, 130.0));
    right_click(&mut h, p);
    let at = view.screen_to_mm(p);
    h.get_by_role(Role::Menu)
        .get_by_label(&item_name(Item::PasteHere))
        .click();
    h.run_plan();
    let all = ids(&s);
    assert_eq!(all.len(), 2);
    let new = *all.iter().find(|i| **i != id).unwrap();
    let b = bounds(&s, new);
    let x0 = b["x0"].as_f64().unwrap();
    let y0 = b["y0"].as_f64().unwrap();
    assert!((x0 - at.x).abs() < 0.01, "{x0} {at:?}");
    assert!((y0 - at.y).abs() < 0.01, "{y0} {at:?}");
}

#[test]
fn paste_is_dimmed_with_its_reason_until_something_is_copied() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT as _;
    use flatcraft::ui::context_menu::Item;
    let (_d, s, mut h, id) = rig();
    h.ctx
        .global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
    let view = known_view(&mut h, kurbo::Point::new(100.0, 100.0));
    let p = view.mm_to_screen(kurbo::Point::new(150.0, 130.0));
    right_click(&mut h, p);
    let paste = item_name(Item::Paste);
    let node = h.get_by_role(Role::Menu).get_by_label(&paste);
    assert!(node.accesskit_node().is_disabled());
    let at = node.rect().center();
    h.hover_at(egui::pos2(at.x, at.y));
    h.run_plan();
    h.run_plan();
    h.get_by_label(clipboard::NOTHING_ANYWHERE);
    // Escape the menu, copy, and it can run.
    press(&mut h, Modifiers::NONE, Key::Escape);
    copy(&s, &[id]);
    h.run_plan();
    right_click(&mut h, p);
    let node = h.get_by_role(Role::Menu).get_by_label(&paste);
    assert!(!node.accesskit_node().is_disabled());
    for item in [Item::PasteHere, Item::PasteInPlace] {
        let name = item_name(item);
        let node = h.get_by_role(Role::Menu).get_by_label(&name);
        assert!(!node.accesskit_node().is_disabled(), "{item:?}");
    }
}

#[test]
fn search_finds_every_clipboard_action() {
    let (_d, s, _h, _) = rig();
    let doc = s.lock().unwrap().doc().id();
    let titles = |q: &str| -> Vec<String> {
        flatcraft::ui::ribbon::search(q, doc)
            .iter()
            .map(|h| h.title())
            .collect()
    };
    let paste = titles("paste");
    for t in ["Paste", "Paste in place", "Paste here"] {
        assert!(paste.iter().any(|p| p == t), "{t}: {paste:?}");
    }
    assert!(titles("copy").iter().any(|t| t == "Copy"));
    assert!(titles("cut").iter().any(|t| t == "Cut to clipboard"));
}

#[test]
fn a_paste_says_how_many_came_in_with_undo() {
    use egui::accesskit::Role;
    use flatcraft::ui::toasts::{ToastAction, UNDO, UNDO_PASTE_CARD};
    let (_d, s, mut h, a) = rig();
    let b = square_at(&s, 80.0);
    select(&s, &[a, b]);
    h.run_plan();
    press(&mut h, Modifiers::COMMAND, Key::C);
    press(&mut h, Modifiers::COMMAND, Key::V);
    assert_eq!(ids(&s).len(), 4);
    assert_eq!(
        clipboard::pasted_text(2, Landed::InView),
        "Pasted 2 objects."
    );
    assert_eq!(
        clipboard::pasted_text(1, Landed::InView),
        "Pasted 1 object."
    );
    let t = app(&h)
        .ui
        .toasts
        .iter()
        .find(|t| t.text == clipboard::pasted_text(2, Landed::InView))
        .expect("the paste toast")
        .clone();
    let action = t.action.expect("an Undo");
    assert!(matches!(action, ToastAction::Undo { .. }));
    assert_eq!(action.card(), UNDO_PASTE_CARD);
    // The notices sit at the bottom, the app bar's Undo at the top.
    let at = h
        .query_all_by_role_and_label(Role::Button, UNDO)
        .map(|n| n.rect())
        .max_by(|a, b| a.min.y.total_cmp(&b.min.y))
        .expect("an Undo button");
    click_point(&mut h, egui::pos2(at.center().x, at.center().y));
    let mut left = ids(&s);
    left.sort_unstable();
    let mut want = vec![a, b];
    want.sort_unstable();
    assert_eq!(left, want);
}

#[test]
fn a_paste_outside_the_view_says_how_to_find_it() {
    let (_d, s, mut h, _) = rig();
    press(&mut h, Modifiers::COMMAND, Key::C);
    // Far away from the square.
    known_view(&mut h, kurbo::Point::new(5000.0, 5000.0));
    press(&mut h, CMD_SHIFT, Key::V);
    assert_eq!(ids(&s).len(), 2);
    // Still on the mat: Zoom to fit shows it.
    let texts = toast_texts(&h);
    assert!(
        texts.contains(&clipboard::pasted_text(1, Landed::OffView)),
        "{texts:?}"
    );
    assert_eq!(
        clipboard::pasted_text(1, Landed::OffView),
        "Pasted 1 object. It landed outside the view: Zoom to fit shows it."
    );
    assert_eq!(
        clipboard::pasted_text(2, Landed::OffView),
        "Pasted 2 objects. They landed outside the view: Zoom to fit shows them."
    );
}

/// Runs a Paste with `params` as the window does.
fn paste_with(h: &mut AppHarness, s: &SharedSession, params: serde_json::Value) {
    let doc = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    app_mut(h).apply(
        &ctx,
        vec![flatcraft::ui::Action::run(doc, "object.paste", params)],
    );
}

#[test]
fn a_paste_off_the_mat_never_promises_zoom_to_fit() {
    let (_d, s, mut h, id) = rig();
    copy(&s, &[id]);
    h.run_plan();
    // Far off the mat, and out of the view.
    paste_with(&mut h, &s, serde_json::json!({ "at_mm": [3000.0, 3000.0] }));
    h.run_plan();
    let texts = toast_texts(&h);
    let want = clipboard::pasted_text(1, Landed::OffMat);
    assert!(texts.contains(&want), "{texts:?}");
    assert!(!want.contains("Zoom to fit"));
    assert_eq!(
        want,
        "Pasted 1 object. It landed off the mat: Arrange once tries to pack it onto the cutting area, or Undo takes it away."
    );
    // What it promises is true: Arrange once packs the pasted object
    // (selected) onto the mat.
    let new = selection(&s);
    assert_eq!(new.len(), 1);
    s.lock()
        .unwrap()
        .execute(
            "arrange.auto",
            serde_json::json!({ "ids": [] }),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap();
    let b = bounds(&s, new[0]);
    assert!(b["x1"].as_f64().unwrap() < 1000.0, "{b}");
}

/// The mat is the one of the preset the machine cuts with, not the one of
/// the preset the design names.
#[test]
fn a_paste_is_on_the_mat_of_the_machines_preset() {
    const CAMEO: &str = "silhouette-cameo-2";
    let (_d, s, mut h, id) = rig();
    {
        let mut g = s.lock().unwrap();
        let mut p = g.profiles.plotter(CAMEO).unwrap();
        p.id = "wide-mats".into();
        for m in &mut p.media {
            m.width_mm = 6000.0;
            m.height_mm = 6000.0;
            m.grid.width_mm = 5000.0;
            m.grid.height_mm = 5000.0;
        }
        g.profiles.save_user_plotter(&p, CAMEO).unwrap();
    }
    common::held::run(&s, "job.set_plotter", serde_json::json!({ "id": CAMEO }));
    common::held::run(
        &s,
        "job.set_media",
        serde_json::json!({ "id": "mat-12x12" }),
    );
    copy(&s, &[id]);
    for (machine, landed) in [(None, Landed::OffMat), (Some("wide-mats"), Landed::OffView)] {
        if let Some(preset) = machine {
            common::held::add_machine(&s, preset, "Garage", None);
        }
        h.run_plan();
        app_mut(&mut h).ui.toasts.clear();
        paste_with(&mut h, &s, serde_json::json!({ "at_mm": [3000.0, 3000.0] }));
        h.run_plan();
        let texts = toast_texts(&h);
        let want = clipboard::pasted_text(1, landed);
        assert!(texts.contains(&want), "{machine:?}: {texts:?}");
    }
}

/// A design on an own mat of 12x24 of the person, on an own preset: with a
/// bad value in it the mat is still the picked one, not the first.
fn on_an_own_mat() -> (tempfile::TempDir, SharedSession, AppHarness, u64) {
    const CAMEO: &str = "silhouette-cameo-2";
    let (d, s, mut h, id) = rig();
    {
        let mut g = s.lock().unwrap();
        let mut p = g.profiles.plotter(CAMEO).unwrap();
        p.id = "mine".into();
        g.profiles.save_user_plotter(&p, CAMEO).unwrap();
        let mat = flatcraft_device::MatType {
            id: String::new(),
            maker: "Green".into(),
            name: "Green 12x24".into(),
            size_in: [12.0, 24.0],
            zero_mm: Some([12.0, 14.5]),
            grid_mm: None,
            glue_mm: None,
            outline_mm: None,
        };
        g.profiles.save_own_mat(mat).unwrap();
    }
    common::held::run(&s, "job.set_plotter", serde_json::json!({ "id": "mine" }));
    let mat = serde_json::json!({ "id": "mat:own-green-12x24" });
    common::held::run(&s, "job.set_media", mat);
    h.run_plan();
    (d, s, h, id)
}

/// Gives the preset "mine" a value it cannot have.
fn spoil_the_preset(s: &SharedSession) {
    let mut g = s.lock().unwrap();
    let dir = g.profiles.user_dir().join("plotters");
    let file = dir.join("mine.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    let rest = text.lines().filter(|l| !l.starts_with("scale_x"));
    let spoilt = std::iter::once("scale_x = 0.0").chain(rest);
    std::fs::write(&file, spoilt.collect::<Vec<_>>().join("\n")).unwrap();
    g.profiles.reload().unwrap();
    assert!(g.profiles.plotter("mine").is_err());
    assert!(g.profiles.plotter_unchecked("mine").is_ok());
}

#[test]
fn prepare_shows_the_picked_mat_of_a_preset_with_a_bad_value() {
    let (_d, s, mut h, _) = on_an_own_mat();
    let good = snap(&mut h).mat.unwrap();
    assert_eq!(good.id, "mat:own-green-12x24");
    spoil_the_preset(&s);
    let snap = snap(&mut h);
    assert!(snap.profile_problem.is_some());
    assert_eq!(snap.mat.unwrap().id, good.id);
    assert_eq!(snap.mat_warning, None);
}

/// The values of a mat and its plotter leave no room on it: it is shown, and
/// the window says why nothing can be cut.
#[test]
fn a_mat_without_room_is_shown_with_its_reason() {
    use flatcraft_device::{MatField, OwnValue, PlotterZero, ValueFrom};
    const CAMEO: &str = "silhouette-cameo-2";
    let (_d, s, mut h, _) = rig();
    common::held::run(&s, "job.set_plotter", serde_json::json!({ "id": CAMEO }));
    common::held::add_machine(&s, CAMEO, "Garage", None);
    {
        let mut g = s.lock().unwrap();
        let typed = |at| OwnValue {
            at: Some(at),
            from: ValueFrom::Typed,
            on: String::new(),
        };
        let mat = g.profiles.plotter(CAMEO).unwrap().media[0].clone();
        let value = Some(typed([0.0, 14.5]));
        (g.profiles.set_mat_value(&mat, MatField::Zero, value)).unwrap();
        let zero = PlotterZero {
            own: Some(typed([304.8, 14.5])),
            check: None,
        };
        let machine = g.destination(g.doc().id()).unwrap().machine.unwrap();
        g.set_plotter_zero(&machine.id, zero).unwrap();
    }
    let mat = serde_json::json!({ "id": "mat-12x12" });
    common::held::run(&s, "job.set_media", mat);
    h.run_plan();
    let shown = snap(&mut h);
    assert_eq!(shown.mat.as_ref().unwrap().id, "mat-12x12");
    assert_eq!(shown.outside_area(), 1);
    app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Prepare;
    h.run_plan();
    let why = "nothing is left to cut from left to right";
    let there = h.query_all_by_label_contains(why).next().is_some()
        || (common::painted_texts(&h).iter()).any(|t| t.contains(why));
    assert!(there, "{:?}", common::painted_texts(&h));
}

#[test]
fn a_paste_is_on_the_picked_mat_of_a_preset_with_a_bad_value() {
    let (_d, s, mut h, id) = on_an_own_mat();
    copy(&s, &[id]);
    for bad in [false, true] {
        if bad {
            spoil_the_preset(&s);
        }
        // Below a mat of 12x12, on one of 12x24, and out of the view.
        let view = &mut app_mut(&mut h).ui.prepare.view;
        view.px_per_mm = 50.0;
        view.offset = egui::Vec2::ZERO;
        app_mut(&mut h).ui.toasts.clear();
        paste_with(&mut h, &s, serde_json::json!({ "at_mm": [150.0, 500.0] }));
        let texts = toast_texts(&h);
        let want = clipboard::pasted_text(1, Landed::OffView);
        assert!(texts.contains(&want), "{bad}: {texts:?}");
    }
}

#[test]
fn no_view_no_claim_about_it() {
    let (_d, s, mut h, id) = rig();
    copy(&s, &[id]);
    h.run_plan();
    // Before the first Prepare frame the canvas has no rect.
    app_mut(&mut h).ui.prepare.canvas_rect = egui::Rect::NOTHING;
    paste_with(&mut h, &s, serde_json::json!({ "in_place": true }));
    let texts = toast_texts(&h);
    assert!(
        texts.contains(&clipboard::pasted_text(1, Landed::InView)),
        "{texts:?}"
    );
}

#[test]
fn a_paste_into_an_auto_arrange_group_makes_no_claim_about_the_view() {
    let (_d, s, mut h, a) = rig();
    let b = square_at(&s, 80.0);
    let g = s
        .lock()
        .unwrap()
        .execute(
            "group.auto_arrange",
            serde_json::json!({ "ids": [b] }),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap()["group_id"]
        .as_u64()
        .unwrap();
    copy(&s, &[a]);
    // Far away: the box before the arrange pass says nothing true.
    known_view(&mut h, kurbo::Point::new(5000.0, 5000.0));
    paste_with(
        &mut h,
        &s,
        serde_json::json!({ "group_id": g, "at_mm": [6000.0, 6000.0] }),
    );
    h.run_plan();
    let texts = toast_texts(&h);
    assert!(
        texts.contains(&clipboard::pasted_text(1, Landed::InView)),
        "{texts:?}"
    );
}

#[test]
fn paste_here_never_reuses_an_old_point() {
    use egui::accesskit::Role;
    use flatcraft::ui::context_menu::Item;
    let (_d, s, mut h, id) = rig();
    copy(&s, &[id]);
    h.run_plan();
    let view = known_view(&mut h, kurbo::Point::new(100.0, 100.0));
    right_click(&mut h, view.mm_to_screen(kurbo::Point::new(150.0, 130.0)));
    assert!(app(&h).ui.prepare.context_at_mm.is_some());
    press(&mut h, Modifiers::NONE, Key::Escape);
    // The menu of an Objects panel row has no point.
    h.query_all_by_role_and_label(Role::Button, "square")
        .next()
        .expect("the row")
        .click_secondary();
    h.run_plan();
    h.run_plan();
    assert_eq!(app(&h).ui.prepare.context_at_mm, None);
    let sn = snap(&mut h);
    let st = &mut app_mut(&mut h).ui.prepare;
    assert_eq!(
        Item::PasteHere.why(&sn, st, &[]),
        Some(clipboard::PASTE_HERE_NEEDS_A_SPOT)
    );
    let mut actions = Vec::new();
    let ran = flatcraft::ui::context_menu::run_item(Item::PasteHere, &sn, st, &[], &mut actions);
    assert!(!ran);
    assert!(actions.is_empty());
    // The ribbon row never has a point.
    assert_eq!(
        tools::by_id("paste_here").unwrap().blocked(&sn),
        Some(clipboard::PASTE_HERE_NEEDS_A_SPOT)
    );
}

#[test]
fn pasting_into_an_entered_group_adds_to_it() {
    let (_d, s, mut h, a) = rig();
    let b = square_at(&s, 80.0);
    let c = square_at(&s, 160.0);
    let g = s
        .lock()
        .unwrap()
        .execute(
            "object.group",
            serde_json::json!({ "ids": [b, c] }),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap()["group_id"]
        .as_u64()
        .unwrap();
    copy(&s, &[a]);
    let doc_id = s.lock().unwrap().doc().id();
    app_mut(&mut h).ui.prepare.entered = Some((doc_id, g));
    select(&s, &[b]);
    h.run_plan();
    press(&mut h, Modifiers::COMMAND, Key::V);
    let pasted = selection(&s);
    assert_eq!(pasted.len(), 1);
    assert!(![a, b, c].contains(&pasted[0]));
    let parent = s
        .lock()
        .unwrap()
        .doc()
        .document
        .tree()
        .parent(flatcraft_core::document::ObjectId(pasted[0]));
    assert_eq!(parent.map(|p| p.0), Some(g));
}

#[test]
fn copy_in_one_tab_pastes_in_another() {
    let (_d, s, mut h, id) = rig();
    let before = bounds(&s, id);
    press(&mut h, Modifiers::COMMAND, Key::C);
    s.lock()
        .unwrap()
        .execute(
            "document.new",
            serde_json::json!({}),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap();
    h.run_plan();
    assert!(ids(&s).is_empty());
    press(&mut h, Modifiers::COMMAND, Key::V);
    let all = ids(&s);
    assert_eq!(all.len(), 1);
    let after = bounds(&s, all[0]);
    for k in ["x0", "y0", "x1", "y1"] {
        let (a, b) = (before[k].as_f64().unwrap(), after[k].as_f64().unwrap());
        assert!((a - b).abs() < 1e-6, "{k}: {a} {b}");
    }
}

#[test]
fn the_clipboard_keys_outside_prepare_say_to_switch() {
    let (_d, s, mut h, id) = rig();
    copy(&s, &[id]);
    app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Prepare;
    h.run_plan();
    press(&mut h, Modifiers::COMMAND, Key::V);
    assert_eq!(ids(&s), vec![id]);
    let t = app(&h)
        .ui
        .toasts
        .iter()
        .find(|t| t.text == clipboard::ONLY_IN_LAYOUT)
        .expect("the notice");
    assert_eq!(t.kind, flatcraft::ui::toasts::ToastKind::Info);
}

#[test]
fn hidden_objects_off_the_mat_name_only_undo() {
    let (_d, s, mut h, id) = rig();
    s.lock()
        .unwrap()
        .execute(
            "object.set_visible",
            serde_json::json!({ "ids": [id], "visible": false }),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap();
    copy(&s, &[id]);
    h.run_plan();
    paste_with(&mut h, &s, serde_json::json!({ "at_mm": [3000.0, 3000.0] }));
    h.run_plan();
    let texts = toast_texts(&h);
    let want = clipboard::pasted_text(1, Landed::OffMatHidden);
    assert!(texts.contains(&want), "{texts:?}");
    assert_eq!(
        want,
        "Pasted 1 object. It is hidden and landed off the mat: Undo takes it away."
    );
    assert_eq!(
        clipboard::pasted_text(2, Landed::OffMatHidden),
        "Pasted 2 objects. They are hidden and landed off the mat: Undo takes them away."
    );
    // Arrange once is dimmed for them, as the text implies.
    let sn = snap(&mut h);
    assert_eq!(
        tools::by_act(tools::Act::ArrangeOnce).blocked(&sn),
        Some(tools::ONLY_HIDDEN_SELECTED)
    );
}

fn exec(s: &SharedSession, id: &str, params: serde_json::Value) -> serde_json::Value {
    s.lock()
        .unwrap()
        .execute(id, params, flatcraft_engine::session::Origin::User)
        .unwrap()
}

/// Two Auto-arrange groups (of a and b, and of c and d); the first is
/// entered with a picked. Returns the groups and a.
fn two_auto_groups(h: &mut AppHarness, s: &SharedSession, a: u64) -> (u64, u64) {
    let b = square_at(s, 80.0);
    let c = square_at(s, 160.0);
    let d = square_at(s, 240.0);
    let ga = exec(
        s,
        "group.auto_arrange",
        serde_json::json!({ "ids": [a, b] }),
    )["group_id"]
        .as_u64()
        .unwrap();
    let gc = exec(
        s,
        "group.auto_arrange",
        serde_json::json!({ "ids": [c, d] }),
    )["group_id"]
        .as_u64()
        .unwrap();
    let doc_id = s.lock().unwrap().doc().id();
    app_mut(h).ui.prepare.entered = Some((doc_id, ga));
    select(s, &[a]);
    h.run_plan();
    (ga, gc)
}

#[test]
fn an_auto_arrange_group_never_pastes_into_an_entered_one() {
    use flatcraft::ui::tools::Act;
    let (_d, s, mut h, a) = rig();
    let (ga, gc) = two_auto_groups(&mut h, &s, a);
    copy(&s, &[gc]);
    assert!(clipboard_info(&s).unwrap().holds_auto);
    h.run_plan();
    let sn = snap(&mut h);
    assert_eq!(sn.entered, Some(ga));
    let no_nesting = flatcraft_engine::auto_group::NO_NESTING;
    for act in [Act::Paste, Act::PasteInPlace] {
        assert_eq!(tools::by_act(act).blocked(&sn), Some(no_nesting), "{act:?}");
    }
    // The key says why and adds nothing.
    let before = ids(&s);
    press(&mut h, Modifiers::COMMAND, Key::V);
    assert_eq!(ids(&s), before);
    let texts = toast_texts(&h);
    assert!(texts.iter().any(|t| t == no_nesting), "{texts:?}");
}

#[test]
fn a_plain_object_still_pastes_into_an_entered_auto_arrange_group() {
    use flatcraft::ui::tools::Act;
    let (_d, s, mut h, a) = rig();
    let e = square_at(&s, 320.0);
    two_auto_groups(&mut h, &s, a);
    copy(&s, &[e]);
    h.run_plan();
    let sn = snap(&mut h);
    for act in [Act::Paste, Act::PasteInPlace] {
        assert_eq!(tools::by_act(act).blocked(&sn), None, "{act:?}");
    }
}

#[test]
fn paste_here_is_dimmed_with_its_reason_inside_an_entered_auto_arrange_group() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT as _;
    use flatcraft::ui::context_menu::Item;
    let (_d, s, mut h, a) = rig();
    let (ga, gc) = two_auto_groups(&mut h, &s, a);
    copy(&s, &[gc]);
    h.run_plan();
    // Empty mat, below the groups: the group stays entered.
    let spot = kurbo::Point::new(150.0, 300.0);
    let view = known_view(&mut h, spot);
    right_click(&mut h, view.mm_to_screen(spot));
    assert_eq!(snap(&mut h).entered, Some(ga));
    for item in [Item::Paste, Item::PasteHere, Item::PasteInPlace] {
        let name = item_name(item);
        let node = h.get_by_role(Role::Menu).get_by_label(&name);
        assert!(node.accesskit_node().is_disabled(), "{item:?}");
    }
}

#[test]
fn the_paste_cards_say_an_entered_auto_arrange_group_places_them() {
    use flatcraft::ui::tools::Act;
    for act in [Act::Paste, Act::PasteInPlace, Act::PasteHere] {
        let card = tools::by_act(act).description;
        assert!(card.contains("Auto-arrange group"), "{act:?}: {card}");
    }
}

#[test]
fn leaving_the_entered_group_by_selecting_outside_it_forgets_it() {
    let (_d, s, mut h, a) = rig();
    let b = square_at(&s, 80.0);
    let c = square_at(&s, 160.0);
    let out = square_at(&s, 240.0);
    let g = exec(&s, "object.group", serde_json::json!({ "ids": [a, b, c] }))["group_id"]
        .as_u64()
        .unwrap();
    let doc_id = s.lock().unwrap().doc().id();
    app_mut(&mut h).ui.prepare.entered = Some((doc_id, g));
    select(&s, &[a]);
    h.run_plan();
    assert_eq!(snap(&mut h).entered, Some(g));
    // Select All, or an agent, picks objects outside the group.
    select(&s, &[a, out]);
    h.run_plan();
    assert_eq!(app(&h).ui.prepare.entered, None);
    // An undo that empties the selection does not bring it back.
    select(&s, &[]);
    h.run_plan();
    assert_eq!(snap(&mut h).entered, None);
}

#[test]
fn an_entered_group_that_is_gone_is_forgotten() {
    let (_d, s, mut h, a) = rig();
    let b = square_at(&s, 80.0);
    let c = square_at(&s, 160.0);
    let g = exec(&s, "object.group", serde_json::json!({ "ids": [a, b, c] }))["group_id"]
        .as_u64()
        .unwrap();
    let doc_id = s.lock().unwrap().doc().id();
    app_mut(&mut h).ui.prepare.entered = Some((doc_id, g));
    select(&s, &[a]);
    h.run_plan();
    exec(&s, "object.ungroup", serde_json::json!({ "ids": [g] }));
    select(&s, &[]);
    h.run_plan();
    assert_eq!(app(&h).ui.prepare.entered, None);
    // Undo brings the group back, but not as the entered one.
    exec(&s, "edit.undo", serde_json::json!({}));
    select(&s, &[]);
    h.run_plan();
    assert_eq!(snap(&mut h).entered, None);
}
