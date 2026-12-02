//! The test patterns in the window: Home's card asks for the strip or the
//! square sheet, nothing else adds the sheet, and Cut shows how to read a
//! test sheet.

mod common;
use common::RunPlan;

use common::{
    app, app_mut, harness_sized, harness_with, import_square, session, wait_for_source_check,
};
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::Workspace;
use flatcraft::ui::settings_window::Page;
use flatcraft_engine::patterns::{GUIDE, GUIDE_TITLE};
use flatcraft_engine::session::Origin;
use serde_json::json;

#[test]
fn home_test_patterns_asks_square_or_strip() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_with(&dir, s.clone(), |a| a);

    // The card asks first: nothing is made yet.
    h.get_by_role_and_label(Role::Button, "Test patterns")
        .click();
    h.run_plan();
    assert!(s.lock().unwrap().doc().document.objects.is_empty());
    h.get_by_label(flatcraft::ui::home::TEST_CHOICE_TITLE);
    // The strip comes first, as the usual check before a job: it is
    // the default button and the first line.
    h.get_by_role_and_label(Role::Button, "Strip");
    h.get_by_role_and_label(Role::Button, "Square sheet");
    let body = flatcraft::ui::home::TEST_CHOICE_BODY;
    assert!(body[0].starts_with("Strip") && body[1].starts_with("Square sheet"));
    // The strip says how wide a cutting area it needs.
    assert!(
        body[0].contains("at least 200 mm of cutting width"),
        "{}",
        body[0]
    );

    // Cancel: nothing happens, Home stays.
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_plan();
    assert!(s.lock().unwrap().doc().document.objects.is_empty());
    assert_eq!(app(&h).ui.workspace, Workspace::Home);

    // Strip: a new project with the strip, in Prepare.
    h.get_by_role_and_label(Role::Button, "Test patterns")
        .click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Strip").click();
    wait_for_source_check(&mut h);
    {
        let st = s.lock().unwrap();
        assert_eq!(st.docs.len(), 1, "the empty start document is used");
        let objects = &st.doc().document.objects;
        assert_eq!(objects.len(), 1);
        assert_eq!(objects[0].name, "Test pattern");
        assert!(st.doc().document.notes.contains(GUIDE_TITLE));
    }
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
    assert!(app(&h).ui.toasts.is_empty(), "{:?}", app(&h).ui.toasts);

    // Square sheet: another new project, with the full sheet.
    h.get_by_role_and_label(Role::Button, "Home").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Test patterns")
        .click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Square sheet")
        .click();
    wait_for_source_check(&mut h);
    let st = s.lock().unwrap();
    assert_eq!(st.docs.len(), 2);
    assert_eq!(st.doc().document.objects[0].name, "Test pattern");
}

#[test]
fn no_ribbon_or_menu_entry_adds_the_sheet() {
    for t in flatcraft::ui::tools::TOOLS.iter() {
        assert_ne!(t.id, "test_patterns");
        assert_ne!(t.title, "Test patterns");
    }
    assert!(!flatcraft_engine::prefs::RIBBON_PIN_IDS.contains(&"test_patterns"));
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness_with(&dir, s, |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let a = app(&h);
    let model =
        flatcraft::ui::menu_model::MenuModel::build(&flatcraft::ui::menu_model::MenuInput {
            workspace: a.ui.workspace,
            snap: Some(&snap),
            prepare: &a.ui.prepare,
            show_debug: a.ui.show_debug,
            can_undo: true,
            can_redo: false,
            text_focused: false,
            send_ready: false,
            recent: &[],
            modal: false,
        });
    let text = format!("{model:?}");
    assert!(!text.contains("Test patterns"), "{text}");
    assert!(!text.contains("test_patterns"), "{text}");
    // The ribbon shows no such button either.
    assert!(
        h.query_by_role_and_label(Role::Button, "Test patterns")
            .is_none()
    );
}

/// A window in Cut on a document built by `build`.
fn cut_with(
    dir: &tempfile::TempDir,
    build: impl FnOnce(&mut flatcraft_engine::session::Session),
) -> common::AppHarness {
    let s = session(dir);
    build(&mut s.lock().unwrap());
    let mut h = harness_sized(dir, s, [1600.0, 1400.0], 8, |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Cut;
    h.run_plan();
    h
}

#[test]
fn the_reading_guide_shows_for_a_test_sheet_only() {
    let dir = tempfile::tempdir().unwrap();
    for layout in ["strip", "square"] {
        let h = cut_with(&dir, |s| {
            let params = match layout {
                "strip" => json!({}),
                _ => json!({ "preset": "everything", "width_mm": 280 }),
            };
            s.execute("tools.test_patterns", params, Origin::User)
                .unwrap();
        });
        h.get_by_label(GUIDE_TITLE);
        // Every test of the layout is listed by its number and name.
        let shown: Vec<_> = GUIDE
            .iter()
            .filter(|t| {
                h.query_by_label(&flatcraft::ui::cut::guide_heading(t))
                    .is_some()
            })
            .map(|t| t.number)
            .collect();
        let want: Vec<u8> = match layout {
            "strip" => vec![1, 2, 3, 4, 5, 6],
            _ => (1..=9).collect(),
        };
        assert_eq!(shown, want, "{layout}");
    }
    // The test shape alone is no test sheet.
    let h = cut_with(&dir, |s| {
        s.execute("tools.test_shape", json!({}), Origin::User)
            .unwrap();
    });
    assert!(h.query_by_label(GUIDE_TITLE).is_none());
    // Nor is a plain design.
    let dir2 = tempfile::tempdir().unwrap();
    let s = session(&dir2);
    import_square(&s);
    let mut h = harness_sized(&dir2, s, [1600.0, 1400.0], 8, |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Cut;
    h.run_plan();
    assert!(h.query_by_label(GUIDE_TITLE).is_none());
}

#[test]
fn each_guide_line_links_its_setting() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = cut_with(&dir, |s| {
        s.execute(
            "tools.test_patterns",
            json!({ "preset": "everything", "width_mm": 280 }),
            Origin::User,
        )
        .unwrap();
    });
    // Task 8: the bridge's square sheet holds tests 1 to 9; the force
    // ladder (10) is not on it.
    let shown = || GUIDE.iter().filter(|t| t.number != 10);
    let lines: usize = shown().map(|t| t.lines.len()).sum();
    let links: usize = shown()
        .flat_map(|t| t.lines.iter())
        .map(|l| flatcraft::ui::cut::guide_link(l.setting))
        .collect::<std::collections::BTreeSet<_>>()
        .iter()
        .map(|label| h.query_all_by_role_and_label(Role::Button, label).count())
        .sum();
    assert_eq!(links, lines, "one link per line");

    // Force opens the material in Settings.
    let material = h
        .query_all_by_role_and_label(Role::Button, "Force...")
        .next()
        .unwrap();
    material.scroll_to_me();
    h.run_plan();
    h.query_all_by_role_and_label(Role::Button, "Force...")
        .next()
        .unwrap()
        .click();
    h.run_plan();
    let a = app(&h);
    assert!(a.ui.show_settings);
    assert_eq!(a.ui.settings.page, Page::Materials);
    app_mut(&mut h).ui.show_settings = false;
    h.run_plan();

    // The blade offset opens the plotter in Settings.
    h.query_all_by_role_and_label(Role::Button, "Blade offset...")
        .next()
        .unwrap()
        .scroll_to_me();
    h.run_plan();
    h.query_all_by_role_and_label(Role::Button, "Blade offset...")
        .next()
        .unwrap()
        .click();
    h.run_plan();
    let a = app(&h);
    assert!(a.ui.show_settings);
    assert_eq!(a.ui.settings.page, Page::Plotters);
}
