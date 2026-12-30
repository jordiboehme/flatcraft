//! The app shell, driven through egui_kittest.

use crate::common;
use common::RunPlan;

use common::{
    FakePicker, app, app_mut, capture, harness, harness_with, import_square, session,
    wait_for_source_check,
};
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::{Action, Workspace};
use flatcraft_core::document::ObjectId;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::Origin;
use serde_json::json;

#[test]
fn switcher_changes_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    h.check_accessibility();
    h.get_by_role_and_label(Role::Button, "Workspace").click();
    h.run_plan();
    // The open popup and its cards have accessible names too.
    h.check_accessibility();
    h.get_by_role_and_label(Role::Button, "Layout");
    h.get_by_role_and_label(Role::Button, "Prepare").click();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
}

#[test]
fn undo_button_calls_edit_undo() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (id, before) = {
        let mut s = s.lock().unwrap();
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="20" y="20" width="50" height="50"/></svg>"#;
        let r = s
            .execute(
                "object.import_svg",
                json!({ "svg": svg, "name": "square" }),
                Origin::User,
            )
            .unwrap();
        let id = r["id"].as_u64().unwrap();
        let before = s.doc().document.get(ObjectId(id)).unwrap().transform;
        s.execute(
            "object.move",
            json!({ "ids": [id], "dx_mm": 7.0, "dy_mm": 3.0 }),
            Origin::User,
        )
        .unwrap();
        assert_ne!(
            s.doc().document.get(ObjectId(id)).unwrap().transform,
            before
        );
        (id, before)
    };
    let mut h = harness(&dir, s.clone(), false);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Undo").click();
    h.run_plan();
    let s = s.lock().unwrap();
    assert_eq!(
        s.doc().document.get(ObjectId(id)).unwrap().transform,
        before
    );
}

#[test]
fn new_tab_adds_document() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    h.get_by_role_and_label(Role::Button, "New document")
        .click();
    h.run_plan();
    assert_eq!(s.lock().unwrap().docs.len(), 2);
}

#[test]
fn agent_pill_only_with_agent() {
    let dir = tempfile::tempdir().unwrap();
    let h = harness(&dir, session(&dir), false);
    // The shell is drawn: the app bar is there, the pill is not.
    h.get_by_role_and_label(Role::Button, "Settings");
    assert!(h.query_by_label_contains("Agent").is_none());
    drop(h);

    let h = harness(&dir, session(&dir), true);
    h.get_by_label("Agent idle");
    assert!(h.query_by_label("Agent connected").is_none());
}

/// When the agent's connection closes, the window stays and says so: the
/// pill reads "Agent disconnected" and one notice tells the person, with a
/// hover card on the pill for every state.
#[test]
fn the_window_says_when_the_agent_disconnected() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), true);
    h.get_by_label(flatcraft::ui::AGENT_IDLE);
    s.lock().unwrap().agent_disconnected = true;
    h.run_plan();
    h.get_by_label(flatcraft::ui::AGENT_DISCONNECTED);
    let told = |h: &common::AppHarness| {
        app(h)
            .ui
            .toasts
            .iter()
            .filter(|t| t.text == flatcraft::ui::AGENT_GONE)
            .count()
    };
    assert_eq!(told(&h), 1);
    h.run_plan();
    assert_eq!(told(&h), 1, "said once");
    for status in [
        flatcraft::ui::AGENT_CONNECTED,
        flatcraft::ui::AGENT_IDLE,
        flatcraft::ui::AGENT_DISCONNECTED,
    ] {
        let card = flatcraft::ui::agent_card(status);
        assert!(
            card.contains("MCP") || card.contains("connection"),
            "{card}"
        );
        assert!(!card.contains('\u{2014}'));
    }
    // An agent may write files and play the Simulator by itself, and start
    // a plotter once the person allowed it: the card promises no more.
    for status in [flatcraft::ui::AGENT_CONNECTED, flatcraft::ui::AGENT_IDLE] {
        let card = flatcraft::ui::agent_card(status);
        assert!(
            flatcraft::ui::groups::parts(card)
                .0
                .ends_with("It cannot start a plotter on its own unless you allow it in Settings."),
            "{card}"
        );
    }
    assert!(!flatcraft::ui::AGENT_GONE.contains('\u{2014}'));
}

#[test]
fn agent_pill_shows_recent_activity() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock()
        .unwrap()
        .execute("document.state", json!({}), Origin::Agent)
        .unwrap();
    let h = harness(&dir, s, true);
    h.get_by_label("Agent connected");
}

/// The agent pill and the toasts go by the window's clock: an agent
/// command is stamped by it, and moving it moves the pill to idle and lets
/// a toast expire, without sleeping.
#[test]
fn agent_pill_and_toasts_go_by_the_window_clock() {
    use flatcraft::ui::toasts::{LIFETIME, Toast};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    // An hour ahead of the real clock: a stamp taken from it would look old.
    let now = Arc::new(Mutex::new(Instant::now() + Duration::from_secs(3600)));
    let c = now.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| {
        a.with_agent().with_clock(move || *c.lock().unwrap())
    });
    s.lock()
        .unwrap()
        .execute("document.state", json!({}), Origin::Agent)
        .unwrap();
    app_mut(&mut h).toast(Toast::info("Hello from the clock test."));
    h.run_plan();
    h.get_by_label("Agent connected");
    h.get_by_label_contains("Hello from the clock test.");
    *now.lock().unwrap() += flatcraft::ui::AGENT_ACTIVE.max(LIFETIME) + Duration::from_secs(1);
    h.run_plan();
    h.get_by_label("Agent idle");
    assert!(
        h.query_by_label_contains("Hello from the clock test.")
            .is_none()
    );
}

#[test]
fn home_shows_new_open_and_recent_projects() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock().unwrap().prefs.recent_projects = vec![dir.path().join("coasters.flatcraft")];
    let h = harness(&dir, s.clone(), false);
    assert_eq!(app(&h).ui.workspace, Workspace::Home);
    h.get_by_role_and_label(Role::Button, "New project");
    h.get_by_role_and_label(Role::Button, "Open...");
    // A missing recent project offers Locate and Remove, not a dead row.
    assert!(
        h.query_by_role_and_label(Role::Button, "Open coasters")
            .is_none()
    );
    h.get_by_role_and_label(Role::Button, "Locate...");
    h.get_by_role_and_label(Role::Button, "Remove from list");
}

#[test]
fn home_new_reuses_the_empty_start_document() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    h.get_by_role_and_label(Role::Button, "New project").click();
    h.run_plan();
    assert_eq!(s.lock().unwrap().docs.len(), 1);
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);

    // A document with content stays; New opens a second one.
    h.get_by_role_and_label(Role::Button, "Home").click();
    h.run_plan();
    s.lock().unwrap().doc_mut().dirty = true;
    h.get_by_role_and_label(Role::Button, "New project").click();
    wait_for_source_check(&mut h);
    assert_eq!(s.lock().unwrap().docs.len(), 2);
}

#[test]
fn save_targets_the_document_chosen_before_the_dialog() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    // The person picks Save As on this document ...
    let chosen = s.lock().unwrap().doc().id();
    // ... and while the dialog is open, an agent opens another document.
    s.lock()
        .unwrap()
        .execute("document.new", json!({}), Origin::Agent)
        .unwrap();
    let path = dir.path().join("chosen.flatcraft");
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(
        &ctx,
        vec![Action::SaveTo {
            doc_id: chosen,
            path: path.clone(),
        }],
    );
    let saved = flatcraft_core::project::load(&path).unwrap();
    assert_eq!(saved.objects.len(), 1, "the chosen document was saved");
    let st = s.lock().unwrap();
    assert_eq!(st.docs[0].path.as_deref(), Some(path.as_path()));
    assert!(st.docs[1].path.is_none());
    assert_eq!(st.active, 1, "saving does not switch documents");
    // A successful save lands in the recent projects, on disk too.
    assert_eq!(st.prefs.recent_projects, std::slice::from_ref(&path));
    let stored = Preferences::load(dir.path());
    assert_eq!(stored.recent_projects, [path]);
}

#[test]
fn open_adds_to_recent_projects() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let path = dir.path().join("coasters.flatcraft");
    s.lock()
        .unwrap()
        .execute("project.save", json!({ "path": path }), Origin::User)
        .unwrap();
    let mut h = harness(&dir, session(&dir), false);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::Open(path.clone())]);
    common::wait_for_long(&mut h);
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
    assert_eq!(Preferences::load(dir.path()).recent_projects, [path]);
}

#[test]
fn a_recent_project_save_keeps_what_another_window_stored() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let path = dir.path().join("coasters.flatcraft");
    s.lock()
        .unwrap()
        .execute("project.save", json!({ "path": path }), Origin::User)
        .unwrap();
    let mut h = harness(&dir, session(&dir), false);
    // Another FlatCraft window turns on auto reload after this one started.
    let other = session(&dir);
    other
        .lock()
        .unwrap()
        .update_prefs(|p| p.auto_reload = true)
        .unwrap();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::Open(path.clone())]);
    common::wait_for_long(&mut h);
    let stored = Preferences::load(dir.path());
    assert_eq!(stored.recent_projects, [path]);
    assert!(stored.auto_reload, "the other window's change survives");
}

#[test]
fn close_targets_the_document_by_id() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    let (keep, close) = {
        let mut st = s.lock().unwrap();
        st.execute("document.new", json!({}), Origin::User).unwrap();
        (st.docs[0].id(), st.docs[1].id())
    };
    // An agent closes the first document; the index of `close` shifts.
    s.lock()
        .unwrap()
        .execute("document.close", json!({ "index": 0 }), Origin::Agent)
        .unwrap();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::Close(close)]);
    let ids: Vec<u64> = s.lock().unwrap().docs.iter().map(|d| d.id()).collect();
    assert!(!ids.contains(&close) && !ids.contains(&keep), "{ids:?}");
}

#[test]
fn closing_a_dirty_tab_offers_discard() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    h.get_by_role_and_label(Role::Button, "Close Untitled 1")
        .click();
    h.run_plan();
    assert_eq!(s.lock().unwrap().docs[0].document.objects.len(), 1);
    h.get_by_label("Save changes to Untitled 1?");
    // Cancel keeps it.
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_plan();
    assert!(h.query_by_label("Save changes to Untitled 1?").is_none());
    assert_eq!(s.lock().unwrap().docs[0].document.objects.len(), 1);
    // Discard closes it.
    h.get_by_role_and_label(Role::Button, "Close Untitled 1")
        .click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Don't Save").click();
    h.run_plan();
    let st = s.lock().unwrap();
    assert_eq!(st.docs.len(), 1);
    assert!(st.doc().document.objects.is_empty(), "a fresh document");
}

#[test]
fn closing_a_dirty_tab_can_save_it_first() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let path = dir.path().join("kept.flatcraft");
    let picker = FakePicker::answering([path.clone()]);
    let mut h = harness_with(&dir, s.clone(), |a| a.with_file_picker(picker.clone()));
    h.get_by_role_and_label(Role::Button, "Close Untitled 1")
        .click();
    h.run_plan();
    // The ribbon has a Save button too; the dialog is drawn last.
    h.get_all_by_role_and_label(Role::Button, "Save")
        .last()
        .unwrap()
        .click();
    h.run_plan();
    assert_eq!(
        flatcraft_core::project::load(&path).unwrap().objects.len(),
        1
    );
    assert!(s.lock().unwrap().doc().document.objects.is_empty());
}

#[test]
fn quit_with_unsaved_work_asks_first_and_cancel_keeps_the_app() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    let ctx = h.ctx.clone();
    let got = capture(&mut h, |h| {
        app_mut(h).apply(&ctx, vec![Action::Quit]);
        h.run_plan();
    });
    h.get_by_label("Save changes to Untitled 1?");
    assert!(!got.closes());
    let got = capture(&mut h, |h| {
        h.get_by_role_and_label(Role::Button, "Cancel").click();
        h.run_plan();
    });
    assert!(h.query_by_label("Save changes to Untitled 1?").is_none());
    assert!(!got.closes());
    assert!(!app(&h).ui.closing);
    assert_eq!(s.lock().unwrap().docs[0].document.objects.len(), 1);
}

#[test]
fn quit_without_unsaved_work_closes_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::Quit]);
    assert!(app(&h).ui.unsaved.is_none());
    assert!(app(&h).ui.closing);
}

#[test]
fn discard_on_quit_closes_the_window() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    s.lock()
        .unwrap()
        .execute("document.new", json!({}), Origin::User)
        .unwrap();
    let s2 = s.clone();
    import_square(&s2);
    let mut h = harness(&dir, s.clone(), false);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::Quit]);
    h.run_plan();
    // One document after the other, each by its name.
    h.get_by_label("Save changes to Untitled 1?");
    h.get_by_role_and_label(Role::Button, "Don't Save").click();
    h.run_plan();
    assert!(
        !app(&h).ui.closing,
        "the second document is still asked about"
    );
    h.get_by_label("Save changes to Untitled 2?");
    h.get_by_role_and_label(Role::Button, "Don't Save").click();
    h.run_plan();
    assert!(app(&h).ui.closing, "the window closes");
    assert!(app(&h).ui.unsaved.is_none());
    // The Close command comes back as a close request, which now goes ahead.
    h.input_mut()
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .events
        .push(egui::ViewportEvent::Close);
    let got = capture(&mut h, |h| h.step());
    assert!(!got.viewport.contains(&egui::ViewportCommand::CancelClose));
}

#[test]
fn the_window_close_button_asks_too() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s, false);
    h.input_mut()
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .events
        .push(egui::ViewportEvent::Close);
    let got = capture(&mut h, |h| h.step());
    assert!(got.viewport.contains(&egui::ViewportCommand::CancelClose));
    h.run_plan();
    h.get_by_label("Save changes to Untitled 1?");
}

#[test]
fn save_all_asks_for_a_path_per_untitled_document() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let path = dir.path().join("saved.flatcraft");
    let picker = FakePicker::answering([path.clone()]);
    let mut h = harness_with(&dir, s.clone(), |a| a.with_file_picker(picker.clone()));
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::Quit]);
    h.run_plan();
    // The app bar has a Save button too; the dialog is drawn last.
    h.get_all_by_role_and_label(Role::Button, "Save")
        .last()
        .unwrap()
        .click();
    h.run_plan();
    assert_eq!(picker.requests.lock().unwrap().len(), 1);
    assert_eq!(
        flatcraft_core::project::load(&path).unwrap().objects.len(),
        1
    );
    assert!(!s.lock().unwrap().doc().dirty);
    assert!(app(&h).ui.closing, "the window closes");
}

#[test]
fn a_cancelled_save_all_keeps_the_app_open() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let picker = FakePicker::default();
    let mut h = harness_with(&dir, s.clone(), |a| a.with_file_picker(picker.clone()));
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::Quit]);
    h.run_plan();
    // The app bar has a Save button too; the dialog is drawn last.
    let got = capture(&mut h, |h| {
        h.get_all_by_role_and_label(Role::Button, "Save")
            .last()
            .unwrap()
            .click();
        h.run_plan();
    });
    assert!(!got.closes());
    assert!(!app(&h).ui.closing);
    assert!(s.lock().unwrap().doc().dirty);
}

#[test]
fn untitled_names_stay_with_their_document() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    for _ in 0..2 {
        h.get_by_role_and_label(Role::Button, "New document")
            .click();
        h.run_plan();
    }
    h.get_by_role_and_label(Role::Button, "Close Untitled 2")
        .click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Untitled 1");
    h.get_by_role_and_label(Role::Button, "Untitled 3");
    assert!(h.query_by_label("Untitled 2").is_none());
}

/// Cmd+N: the key handler's on Windows and Linux; on macOS the menu bar has
/// the key and its New item runs the same action.
fn cmd_n(h: &mut common::AppHarness) {
    if cfg!(target_os = "macos") {
        let ctx = h.ctx.clone();
        let n = flatcraft::ui::menu_model::Cmd::New;
        app_mut(h).apply(&ctx, vec![n.action(0, &[]).unwrap()]);
    } else {
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::N);
    }
}

#[test]
fn cmd_n_and_home_new_reuse_the_empty_start_document() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    cmd_n(&mut h);
    h.run_plan();
    assert_eq!(s.lock().unwrap().docs.len(), 1);
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
    s.lock().unwrap().doc_mut().dirty = true;
    cmd_n(&mut h);
    wait_for_source_check(&mut h);
    assert_eq!(s.lock().unwrap().docs.len(), 2);
}

#[test]
fn undo_targets_the_document_clicked() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    let chosen = s.lock().unwrap().doc().id();
    // Between the click and the apply, an agent opens another document.
    s.lock()
        .unwrap()
        .execute("document.new", json!({}), Origin::Agent)
        .unwrap();
    let ctx = h.ctx.clone();
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    app_mut(&mut h).apply(&ctx, vec![Action::Undo(chosen)]);
    let st = s.lock().unwrap();
    assert!(
        st.docs[0].document.objects.is_empty(),
        "the import was undone"
    );
    assert!(app(&h).ui.toasts.is_empty(), "{:?}", app(&h).ui.toasts);
}

#[test]
fn home_cards_line_up_under_the_title() {
    let dir = tempfile::tempdir().unwrap();
    let h = harness(&dir, session(&dir), false);
    let new = h.get_by_role_and_label(Role::Button, "New project").rect();
    let patterns = h
        .get_by_role_and_label(Role::Button, "Test patterns")
        .rect();
    let title = h.get_by_label("Start").rect();
    assert!(
        (new.left() - title.left()).abs() < 2.0,
        "card {new:?}, title {title:?}"
    );
    // 1400 pt: the four cards share one row.
    assert!((new.top() - patterns.top()).abs() < 0.5);
}

#[test]
fn save_as_suggests_the_current_file_name() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let h = harness(&dir, s.clone(), false);
    let id = s.lock().unwrap().doc().id();
    assert_eq!(
        app(&h).save_as_suggestion(id),
        ("Untitled 1.flatcraft".to_string(), None)
    );
    let path = dir.path().join("coasters.flatcraft");
    s.lock().unwrap().doc_mut().path = Some(path);
    assert_eq!(
        app(&h).save_as_suggestion(id),
        (
            "coasters.flatcraft".to_string(),
            Some(dir.path().to_path_buf())
        )
    );
}

/// A preferences file that breaks while the window runs is named in a
/// warning toast, once, not only on stderr.
#[test]
fn a_broken_preferences_file_shows_a_toast_once() {
    use flatcraft::ui::toasts::ToastKind;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock().unwrap().watch_prefs_file();
    let path = dir.path().join(flatcraft_engine::prefs::FILE_NAME);
    std::fs::write(&path, "allow_agent_cuts = [").unwrap();
    let mut h = harness(&dir, s, false);
    h.run_plan();
    let warnings = |h: &common::AppHarness| {
        app(h)
            .ui
            .toasts
            .iter()
            .filter(|t| t.kind == ToastKind::Warning)
            .map(|t| t.text.clone())
            .collect::<Vec<_>>()
    };
    let shown = warnings(&h);
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert!(shown[0].contains("preferences.toml"), "{shown:?}");
    // A second later the file is still broken: no second toast.
    let later = std::time::Instant::now() + std::time::Duration::from_secs(2);
    app_mut(&mut h).clock = std::sync::Arc::new(move || later);
    h.run_plan();
    assert_eq!(warnings(&h).len(), 1);
}

/// The warning from loading the preferences at start reaches the window.
#[test]
fn the_start_up_preferences_warning_shows_a_toast() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock()
        .unwrap()
        .note_prefs_warning("preferences.toml is broken. Using default preferences.".into());
    let mut h = harness(&dir, s, false);
    h.run_plan();
    assert!(
        app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text.contains("Using default preferences")),
        "{:?}",
        app(&h).ui.toasts
    );
}

/// Storing the recent list re-reads the preferences file; a theme another
/// window stored meanwhile reaches this window's colours too.
#[test]
fn a_theme_read_back_by_a_preference_save_is_applied() {
    use flatcraft::ui::theme::Tokens;
    use flatcraft_engine::prefs::Theme;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let path = dir.path().join("coasters.flatcraft");
    s.lock()
        .unwrap()
        .execute("project.save", json!({ "path": path }), Origin::User)
        .unwrap();
    let mut h = harness(&dir, session(&dir), false);
    assert_eq!(app(&h).tokens, Tokens::for_theme(Theme::Dark, None));
    session(&dir)
        .lock()
        .unwrap()
        .update_prefs(|p| p.theme = Theme::Light)
        .unwrap();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::Open(path)]);
    h.run_plan();
    assert_eq!(app(&h).tokens, Tokens::for_theme(Theme::Light, None));
}

/// Storing a preference over a broken file keeps a copy of it, and the
/// window says where.
#[test]
fn a_backup_of_broken_preferences_shows_a_toast() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let path = dir.path().join("coasters.flatcraft");
    s.lock()
        .unwrap()
        .execute("project.save", json!({ "path": path }), Origin::User)
        .unwrap();
    let mut h = harness(&dir, session(&dir), false);
    std::fs::write(
        dir.path().join(flatcraft_engine::prefs::FILE_NAME),
        "allow_agent_cuts = [",
    )
    .unwrap();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::Open(path)]);
    h.run_plan();
    assert!(
        app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text.contains("keeps a copy as")),
        "{:?}",
        app(&h).ui.toasts
    );
}

/// Toasts age by the window's clock, so a test can let one expire.
#[test]
fn toasts_expire_by_the_window_clock() {
    use flatcraft::ui::toasts::Toast;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let now = std::sync::Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
    let clock = now.clone();
    let mut h = harness_with(&dir, s, move |a| {
        a.with_clock(move || *clock.lock().unwrap())
    });
    app_mut(&mut h).toast(Toast::info("Great Scott!"));
    h.run_plan();
    assert_eq!(app(&h).ui.toasts.len(), 1);
    *now.lock().unwrap() += flatcraft::ui::toasts::LIFETIME;
    h.run_plan();
    assert!(
        app(&h).ui.toasts.is_empty(),
        "expired after 5 s on the clock"
    );
}

/// With System the colours follow the operating system's appearance, live:
/// the viewport input changes between frames and no restart is needed.
#[test]
fn the_system_theme_switches_the_tokens_live() {
    use flatcraft::ui::theme::Tokens;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    assert_eq!(
        s.lock().unwrap().prefs.theme,
        flatcraft_engine::prefs::Theme::System
    );
    let mut h = harness(&dir, s, false);
    h.input_mut().system_theme = Some(egui::Theme::Light);
    h.run_plan();
    assert_eq!(app(&h).tokens, Tokens::light());
    assert_eq!(h.ctx.theme(), egui::Theme::Light);
    h.input_mut().system_theme = Some(egui::Theme::Dark);
    h.run_plan();
    assert_eq!(app(&h).tokens, Tokens::dark());
    assert_eq!(h.ctx.theme(), egui::Theme::Dark);
}

/// Dark and Light ignore the system.
#[test]
fn a_fixed_theme_ignores_the_system() {
    use flatcraft::ui::theme::Tokens;
    use flatcraft_engine::prefs::Theme;
    for (pref, want) in [
        (Theme::Dark, Tokens::dark()),
        (Theme::Light, Tokens::light()),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        s.lock().unwrap().update_prefs(|p| p.theme = pref).unwrap();
        import_square(&s);
        let mut h = harness(&dir, s, false);
        for sys in [egui::Theme::Light, egui::Theme::Dark] {
            h.input_mut().system_theme = Some(sys);
            h.run_plan();
            assert_eq!(app(&h).tokens, want, "{pref:?} under system {sys:?}");
        }
    }
}

#[test]
fn tabs_and_dialogs_name_a_project_without_its_extension() {
    use flatcraft::ui::project_name;
    use std::path::Path;
    assert_eq!(project_name(Path::new("/a/Stickers.flatcraft")), "Stickers");
    assert_eq!(
        project_name(Path::new("/a/my.design.flatcraft")),
        "my.design"
    );
    assert_eq!(project_name(Path::new("/a/LOUD.FLATCRAFT")), "LOUD");
    assert_eq!(project_name(Path::new("/a/notes.svg")), "notes.svg");
    assert_eq!(project_name(Path::new("/a/.flatcraft")), ".flatcraft");

    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("Stickers.flatcraft");
    {
        let mut st = s.lock().unwrap();
        st.execute("project.save", json!({ "path": path }), Origin::User)
            .unwrap();
        st.execute("document.new", json!({}), Origin::User).unwrap();
    }
    let mut h = harness(&dir, s.clone(), false);
    h.get_by_role_and_label(Role::Button, "Stickers");
    assert!(h.query_by_label("Stickers.flatcraft").is_none());
    h.get_by_role_and_label(Role::Button, "Close Stickers");
    h.get_by_role_and_label(Role::Button, "Untitled 2");
    // The unsaved-changes dialog uses the same name.
    s.lock().unwrap().docs[0].dirty = true;
    let id = s.lock().unwrap().docs[0].id();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::Close(id)]);
    h.run_plan();
    h.get_by_label("Save changes to Stickers?");
}

// ------------------------------------------------- quitting with jobs

use common::held::{self, held_window};
use flatcraft::ui::start_check;
use flatcraft_engine::jobs::state::JobState;

const QUIT_TITLE: &str = "Quit FlatCraft?";

fn quit_asked(h: &common::AppHarness) -> bool {
    h.query_by_label(QUIT_TITLE).is_some()
}

fn ask_quit(h: &mut common::AppHarness) {
    let ctx = h.ctx.clone();
    let got = capture(h, |h| {
        app_mut(h).apply(&ctx, vec![Action::Quit]);
        h.run_plan();
    });
    assert!(!got.closes(), "the window stays open while it asks");
    assert!(quit_asked(h), "the quit question shows");
}

fn close_request(h: &mut common::AppHarness) -> common::Captured {
    h.input_mut()
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .events
        .push(egui::ViewportEvent::Close);
    capture(h, |h| {
        h.step();
        h.run_plan();
    })
}

#[test]
fn quitting_with_a_waiting_job_asks_first() {
    let mut w = held_window();
    // A job at its start check: its card shows in Jobs.
    let id = held::send(&w.s, &w.machine);
    held::step_until(&mut w.h, "the start check card", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
    app_mut(&mut w.h).ui.workspace = flatcraft::ui::Workspace::Jobs;
    w.h.run_plan();
    *w.clock.lock().unwrap() += start_check::QUIET + std::time::Duration::from_millis(1);
    w.h.run_plan();
    assert!(matches!(held::job(&w.s, id).state, JobState::Waiting(_)));
    ask_quit(&mut w.h);
    w.h.get_by_label("1 job is not finished. A running job stops, and queued jobs are dropped.");
    let got = capture(&mut w.h, |h| {
        h.get_by_role_and_label(Role::Button, "Keep working")
            .click();
        h.run_plan();
    });
    assert!(!got.closes());
    assert!(!quit_asked(&w.h));
    assert!(!app(&w.h).ui.closing);
    // The job still waits, and its card is still there.
    assert!(matches!(held::job(&w.s, id).state, JobState::Waiting(_)));
    held::step_until(&mut w.h, "the start check card", |h| {
        h.query_by_role_and_label(Role::Button, "Start cutting")
            .is_some()
    });
    held::runner(&w.s).cancel(id);
}

#[test]
fn quit_anyway_stops_the_running_step() {
    let mut w = held_window();
    let running = w.running_job();
    let queued = held::send(&w.s, &w.machine);
    w.h.run_plan();
    assert_eq!(held::job(&w.s, queued).state, JobState::Queued);
    ask_quit(&mut w.h);
    w.h.get_by_label("2 jobs are not finished. A running job stops, and queued jobs are dropped.");
    let got = capture(&mut w.h, |h| {
        h.get_by_role_and_label(Role::Button, "Quit anyway").click();
        h.run_plan();
        held::step_until(h, "the window closes", |h| app(h).ui.closing);
    });
    assert!(got.closes(), "the window closes once the jobs stopped");
    // The held step saw Stop at its next checkpoint; the queue is dropped.
    assert_eq!(held::job(&w.s, running).state, JobState::Stopped);
    assert_eq!(held::job(&w.s, queued).state, JobState::Cancelled);
    assert!(!held::runner(&w.s).busy());
    // The close that follows goes ahead.
    let got = close_request(&mut w.h);
    assert!(!got.viewport.contains(&egui::ViewportCommand::CancelClose));
}

#[test]
fn quit_keeps_working_on_enter_and_escape() {
    use egui::{Key, Modifiers};
    let mut w = held_window();
    let id = w.running_job();
    // Enter, Escape, a click outside, and Tab then Enter or Space: the
    // app stays open and the job runs on.
    let answers: [&[Key]; 4] = [
        &[Key::Enter],
        &[Key::Escape],
        &[Key::Tab, Key::Enter],
        &[Key::Tab, Key::Space],
    ];
    for keys in answers {
        ask_quit(&mut w.h);
        let got = capture(&mut w.h, |h| {
            for key in keys {
                common::prepare::press(h, Modifiers::NONE, *key);
            }
            // A second Enter or Space after the focus moved.
            if keys.len() > 1 {
                common::prepare::press(h, Modifiers::NONE, keys[1]);
            }
            h.run_plan();
        });
        assert!(!got.closes(), "{keys:?} quits");
        assert!(!app(&w.h).ui.closing, "{keys:?}");
        if quit_asked(&w.h) {
            // Tab left the question open: Escape closes it.
            common::prepare::press(&mut w.h, Modifiers::NONE, Key::Escape);
        }
        assert!(!quit_asked(&w.h), "{keys:?} keeps working");
        assert!(matches!(
            held::job(&w.s, id).state,
            JobState::Running { .. }
        ));
    }
    ask_quit(&mut w.h);
    let got = capture(&mut w.h, |h| {
        common::click_at(h, egui::pos2(20.0, 450.0));
        h.run_plan();
    });
    assert!(!got.closes());
    assert!(!quit_asked(&w.h), "a click outside keeps working");
    assert!(matches!(
        held::job(&w.s, id).state,
        JobState::Running { .. }
    ));
}

#[test]
fn a_close_request_asks_while_a_job_runs() {
    let mut w = held_window();
    let id = w.running_job();
    // The close button and Alt+F4 reach the window as a close request
    // (the system's quits come through `os_quit`, see
    // a_system_quit_waits_for_the_question_while_a_job_runs).
    let got = close_request(&mut w.h);
    assert!(got.viewport.contains(&egui::ViewportCommand::CancelClose));
    assert!(!got.closes());
    assert!(quit_asked(&w.h));
    w.h.get_by_role_and_label(Role::Button, "Keep working")
        .click();
    w.h.run_plan();
    assert!(!quit_asked(&w.h));
    assert!(matches!(
        held::job(&w.s, id).state,
        JobState::Running { .. }
    ));
    // Without jobs a close request goes ahead.
    held::runner(&w.s).stop(id);
    held::step_until(&mut w.h, "the job stops", |h| {
        !held::runner(&app(h).session).busy()
    });
    let got = close_request(&mut w.h);
    assert!(!got.viewport.contains(&egui::ViewportCommand::CancelClose));
}

#[test]
fn the_quit_question_goes_on_when_the_jobs_end() {
    let mut w = held_window();
    w.running_job();
    ask_quit(&mut w.h);
    let hold = w.hold.clone();
    let got = capture(&mut w.h, |h| {
        hold.release();
        held::step_until(h, "the window closes", |h| app(h).ui.closing);
    });
    assert!(got.closes(), "nothing holds the quit back any more");
}

#[test]
fn quit_anyway_while_working_still_asks_about_the_jobs() {
    let mut w = held_window();
    w.running_job();
    let (release, gate) = std::sync::mpsc::channel::<()>();
    let gate = std::sync::Mutex::new(gate);
    app_mut(&mut w.h).long.set_runner(move |session, work| {
        let _ = gate.lock().unwrap().recv();
        flatcraft::ui::long::run(session, work)
    });
    let ctx = w.h.ctx.clone();
    let project = w.dir.path().join("Square.flatcraft");
    app_mut(&mut w.h).apply(&ctx, vec![Action::Open(project)]);
    assert!(app(&w.h).long.busy());
    app_mut(&mut w.h).apply(&ctx, vec![Action::Quit]);
    w.h.step();
    w.h.step();
    w.h.get_by_label("Quit while FlatCraft is still working?");
    let got = capture(&mut w.h, |h| {
        h.get_by_role_and_label(Role::Button, "Quit anyway").click();
        h.step();
        h.step();
    });
    assert!(!got.closes(), "the jobs are asked about next");
    assert!(quit_asked(&w.h));
    // It opened by itself: a second click meant for the dialog before is
    // ignored for a moment.
    w.h.get_by_role_and_label(Role::Button, "Quit anyway")
        .click();
    w.h.step();
    w.h.step();
    assert!(quit_asked(&w.h), "a click in the quiet moment does nothing");
    assert!(app(&w.h).ui.quit_after_stop.is_none());
    *w.clock.lock().unwrap() += start_check::QUIET + std::time::Duration::from_millis(1);
    w.h.step();
    w.h.get_by_role_and_label(Role::Button, "Keep working")
        .click();
    w.h.step();
    w.h.step();
    assert!(!quit_asked(&w.h));
    assert!(!app(&w.h).ui.closing);
    release.send(()).unwrap();
}

/// A key held since the quiet moment takes no click on the question away.
#[test]
fn a_held_key_takes_no_click_on_the_question_away() {
    let mut w = held_window();
    w.running_job();
    let mut wrong = Vec::new();
    for key in [egui::Key::F5, egui::Key::Space] {
        ask_quit(&mut w.h);
        let button =
            w.h.get_by_role_and_label(Role::Button, "Keep working")
                .rect();
        let at = button.center();
        let held = |pressed: bool| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        w.h.hover_at(at);
        w.h.step();
        app_mut(&mut w.h).ui.jobs_question_since = Some(*w.clock.lock().unwrap());
        w.h.input_mut().events.push(held(true));
        w.h.step();
        *w.clock.lock().unwrap() += start_check::QUIET + std::time::Duration::from_millis(1);
        for pressed in [true, false] {
            let click = egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            w.h.input_mut().events.extend([held(true), click]);
            w.h.step();
        }
        w.h.input_mut().events.push(held(false));
        w.h.step();
        if quit_asked(&w.h) {
            wrong.push(format!("{key:?}: the click is lost"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// What began in the quiet moment of the question that opened by itself
/// does not answer it when it ends after that moment.
#[test]
fn a_press_begun_in_the_quiet_moment_answers_no_question() {
    let mut w = held_window();
    w.running_job();
    let mut wrong = Vec::new();
    let quiet = start_check::QUIET + std::time::Duration::from_millis(1);
    for what in ["Keep working", "outside", "Enter", "Escape", "Quit anyway"] {
        ask_quit(&mut w.h);
        let key = match what {
            "Enter" => Some(egui::Key::Enter),
            "Escape" => Some(egui::Key::Escape),
            _ => None,
        };
        let at = match what {
            "Quit anyway" | "Keep working" => {
                w.h.get_by_role_and_label(Role::Button, what)
                    .rect()
                    .center()
            }
            _ => egui::pos2(20.0, 450.0),
        };
        let press = |h: &mut common::AppHarness, pressed: bool| {
            h.input_mut().events.push(match key {
                Some(key) => egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                },
                None => egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            });
            h.step();
        };
        w.h.hover_at(at);
        w.h.step();
        // As after "Quit anyway" of the dialog before.
        app_mut(&mut w.h).ui.jobs_question_since = Some(*w.clock.lock().unwrap());
        w.h.step();
        press(&mut w.h, true);
        *w.clock.lock().unwrap() += quiet;
        if key.is_some() {
            press(&mut w.h, true);
        }
        press(&mut w.h, false);
        w.h.step();
        if !quit_asked(&w.h) || app(&w.h).ui.quit_after_stop.is_some() {
            wrong.push(format!("{what}: begun too soon, it counts"));
            continue;
        }
        if what == "Quit anyway" {
            // The last one; its own click quits
            // (quit_anyway_stops_the_running_step).
            break;
        }
        press(&mut w.h, true);
        press(&mut w.h, false);
        w.h.step();
        if quit_asked(&w.h) {
            wrong.push(format!("{what}: begun after it, it does not count"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_running_knife_job_holds_the_computer_awake() {
    let mut w = held_window();
    assert!(!w.awake.log().held);
    // Waiting at the check: nothing moves yet.
    let waiting = held::send(&w.s, &w.machine);
    held::step_until(&mut w.h, "the start check card", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
    assert!(!w.awake.log().held, "a job at its check does not hold");
    held::runner(&w.s)
        .start(waiting, flatcraft_engine::session::Origin::User, false)
        .unwrap();
    let a = w.awake.clone();
    held::step_until(&mut w.h, "the hold is taken", |_| a.log().held);
    // Many frames, one hold.
    for _ in 0..5 {
        w.h.step();
    }
    held::runner(&w.s).pause(waiting);
    held::step_until(&mut w.h, "paused", |h| {
        matches!(
            held::job(&app(h).session, waiting).state,
            JobState::Paused { .. }
        )
    });
    w.h.run_plan();
    let log = w.awake.log();
    assert!(log.held, "a paused cut still holds");
    assert_eq!((log.holds, log.releases), (1, 0));
    held::runner(&w.s).stop(waiting);
    held::step_until(&mut w.h, "released", |_| !a.log().held);
}

#[test]
fn the_awake_hold_ends_when_the_job_ends() {
    let mut w = held_window();
    let id = w.running_job();
    assert!(w.awake.log().held);
    w.hold.release();
    held::step_until(&mut w.h, "the job is done", |h| {
        held::job(&app(h).session, id).state == JobState::Done
    });
    let a = w.awake.clone();
    held::step_until(&mut w.h, "the hold ends", |_| !a.log().held);
    assert_eq!((w.awake.log().holds, w.awake.log().releases), (1, 1));
}

#[test]
fn a_failed_job_during_the_quit_question_does_not_quit() {
    let mut w = held_window();
    let id = w.running_job();
    ask_quit(&mut w.h);
    let hold = w.hold.clone();
    let got = capture(&mut w.h, |h| {
        hold.jam();
        held::step_until(h, "the job fails", |h| {
            matches!(held::job(&app(h).session, id).state, JobState::Failed(_))
        });
        h.run_plan();
    });
    assert!(!got.closes(), "a failed job keeps FlatCraft open");
    assert!(!app(&w.h).ui.closing);
    assert!(!quit_asked(&w.h), "the question gives way to the failure");
    assert!(
        app(&w.h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text == flatcraft::ui::QUIT_HELD_BACK)
    );
}

#[test]
fn quit_anyway_says_it_is_stopping() {
    let mut w = held_window();
    w.running_job();
    ask_quit(&mut w.h);
    w.h.get_by_role_and_label(Role::Button, "Quit anyway")
        .click();
    w.h.step();
    assert!(
        app(&w.h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text.starts_with("Stopping...")),
        "{:?}",
        app(&w.h).ui.toasts
    );
    held::step_until(&mut w.h, "the window closes", |h| app(h).ui.closing);
}

#[test]
fn a_system_quit_waits_for_the_question_while_a_job_runs() {
    let q: &'static flatcraft::os_quit::OsQuit =
        Box::leak(Box::new(flatcraft::os_quit::OsQuit::new()));
    let mut w = held_window();
    app_mut(&mut w.h).os_quit = Some(q);
    w.h.step();
    // Nothing to lose: the Dock's Quit (or a logout) goes through.
    assert_eq!(q.decide(), flatcraft::os_quit::Reply::Now);
    w.running_job();
    w.h.step();
    assert_eq!(q.decide(), flatcraft::os_quit::Reply::Cancel);
    w.h.step();
    w.h.step();
    assert!(quit_asked(&w.h), "the window asks its own question");
    assert!(!app(&w.h).ui.closing);
}

#[test]
fn a_job_added_during_the_quit_question_that_fails_does_not_quit() {
    let mut w = held_window();
    let first = w.running_job();
    ask_quit(&mut w.h);
    // A second job comes in while the question is open (queued behind
    // the first, it waits at its check).
    let second = held::send(&w.s, &w.machine);
    w.h.step();
    let hold = w.hold.clone();
    hold.release();
    held::step_until(&mut w.h, "the first job is done", |h| {
        held::job(&app(h).session, first).state == JobState::Done
    });
    assert!(quit_asked(&w.h), "the second job is not finished");
    // The runner moves the second job to its check on its own thread;
    // a slow machine gets there after the first job is done.
    held::step_until(&mut w.h, "the second job waits at its check", |h| {
        matches!(
            held::job(&app(h).session, second).state,
            JobState::Waiting(_)
        )
    });
    hold.hold_again();
    hold.jam();
    let got = capture(&mut w.h, |h| {
        held::runner(&app(h).session)
            .start(second, Origin::User, false)
            .unwrap();
        held::step_until(h, "the second job fails", |h| {
            matches!(
                held::job(&app(h).session, second).state,
                JobState::Failed(_)
            )
        });
        h.run_plan();
    });
    assert!(!got.closes(), "a failed job keeps FlatCraft open");
    assert!(!app(&w.h).ui.closing);
    assert!(!quit_asked(&w.h));
}

#[test]
fn the_awake_hold_stays_at_the_resume_check() {
    let mut w = held_window();
    let id = w.running_job();
    let runner = held::runner(&w.s);
    runner.pause(id);
    held::step_until(&mut w.h, "the job pauses", |h| {
        matches!(
            held::job(&app(h).session, id).state,
            JobState::Paused { .. }
        )
    });
    runner.resume(id).unwrap();
    held::step_until(&mut w.h, "the resume check opens", |h| {
        matches!(
            held::job(&app(h).session, id).state,
            JobState::Waiting(ref c)
                if c.reason == flatcraft_engine::jobs::state::CheckReason::Resume
        )
    });
    w.h.step();
    assert!(w.awake.log().held, "the step is half done");
    assert_eq!(w.awake.log().releases, 0);
}

#[test]
fn quitting_between_the_steps_of_a_job_asks_first() {
    let mut w = held_window();
    {
        let mut g = w.s.lock().unwrap();
        let job = &mut g.doc_mut().document.job;
        let material = job.primary().material_id.clone();
        job.steps.push(flatcraft_core::document::Step::new(
            flatcraft_core::document::StepId(2),
            "Draw",
            material,
        ));
        common::square_in_step(&mut g, 2);
    }
    held::run(
        &w.s,
        "project.save",
        json!({ "path": w.dir.path().join("Square.flatcraft") }),
    );
    let id = w.running_job();
    w.hold.release();
    held::step_until(&mut w.h, "the job waits for its next step", |h| {
        matches!(
            held::job(&app(h).session, id).state,
            JobState::Waiting(ref c)
                if c.reason == flatcraft_engine::jobs::state::CheckReason::NextStep
        )
    });
    ask_quit(&mut w.h);
    w.h.get_by_label("1 job is not finished. A running job stops, and queued jobs are dropped.");
    let got = capture(&mut w.h, |h| {
        h.get_by_role_and_label(Role::Button, "Quit anyway").click();
        h.run_plan();
        held::step_until(h, "the window closes", |h| app(h).ui.closing);
    });
    assert!(got.closes());
    assert_eq!(held::job(&w.s, id).state, JobState::Stopped);
}
