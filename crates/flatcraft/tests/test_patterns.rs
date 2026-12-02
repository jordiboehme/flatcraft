//! The test patterns in the window: Home's card makes a Quick check at
//! once, nothing else adds one, the window's snapshot knows patterns, and
//! Cut shows how to read a test pattern.

mod common;
use common::RunPlan;

use common::{
    app, app_mut, harness_sized, harness_with, import_square, session, wait_for_source_check,
};
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::Workspace;
use flatcraft::ui::settings_window::Page;
use flatcraft_core::test_pattern::{LADDER_AVAILABLE, Preset};
use flatcraft_engine::patterns::{GUIDE, GUIDE_TITLE};
use flatcraft_engine::session::Origin;
use serde_json::json;

/// The hover card of Home's Test patterns card (the spec's text).
const CARD_HINT: &str = "A new project with numbered tests to cut before the real thing. It starts as a quick check across your material: switch tests on or off and drag its sides to fit any piece, even a scrap. The project notes and the Cut panel say how to read each test. Trust, but verify.";

#[test]
fn home_test_patterns_makes_a_quick_check_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_with(&dir, s.clone(), |a| a);

    // No question first: one click makes the project.
    h.get_by_role_and_label(Role::Button, "Test patterns")
        .click();
    wait_for_source_check(&mut h);
    assert!(
        h.query_by_label("Which test do you want to cut?").is_none(),
        "no dialog"
    );
    {
        let st = s.lock().unwrap();
        assert_eq!(st.docs.len(), 1, "the empty start document is used");
        let objects = &st.doc().document.objects;
        assert_eq!(objects.len(), 1);
        assert_eq!(objects[0].name, "Test pattern");
        let p = objects[0].test_pattern.as_ref().expect("a test pattern");
        assert_eq!(p.tests, Preset::QuickCheck.tests(LADDER_AVAILABLE));
        assert!(st.doc().document.notes.contains(GUIDE_TITLE));
    }
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
    assert!(app(&h).ui.toasts.is_empty(), "{:?}", app(&h).ui.toasts);

    // Again from Home: another new project, still without a question.
    h.get_by_role_and_label(Role::Button, "Home").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Test patterns")
        .click();
    wait_for_source_check(&mut h);
    let st = s.lock().unwrap();
    assert_eq!(st.docs.len(), 2);
    assert_eq!(st.doc().document.objects[0].name, "Test pattern");
}

#[test]
fn the_home_card_says_it_fits_any_piece() {
    let card = flatcraft::ui::home::NEW_CARDS
        .iter()
        .find(|c| c.title == "Test patterns")
        .unwrap();
    assert_eq!(card.hint, CARD_HINT);
    assert!(!card.hint.contains('\u{2014}'));
    assert_eq!((card.line)(), "Check force, blade and size");
    // The window shows it on hover.
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness_with(&dir, session(&dir), |a| a);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    h.get_by_role_and_label(Role::Button, "Test patterns")
        .hover();
    h.run_plan();
    h.run_plan();
    h.get_by_label(CARD_HINT);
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
    // Everything holds tests 1 to 9 while the force ladder (10) waits for
    // Steps (`LADDER_AVAILABLE`).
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

#[test]
fn the_snapshot_knows_a_pattern_and_its_page() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let plain = import_square(&s);
    let r = s
        .lock()
        .unwrap()
        .execute("tools.test_patterns", json!({}), Origin::User)
        .unwrap();
    let id = r["id"].as_u64().unwrap();
    let mut h = harness_with(&dir, s.clone(), |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let view = |i: u64| snap.objects.iter().find(|o| o.id == i).unwrap();

    let pattern = view(id);
    assert!(pattern.is_pattern());
    let st = s.lock().unwrap();
    let o = st
        .doc()
        .document
        .get(flatcraft_core::document::ObjectId(id))
        .unwrap();
    assert_eq!(pattern.test_pattern, o.test_pattern);
    // The page on the mat: the Quick check across the whole cutting
    // width, its top-left at the area's top-left.
    let page = pattern.page.expect("a pattern has a page");
    assert_eq!(Some(page), flatcraft_engine::commands::placed_frame(o));
    let area = snap.area.unwrap();
    assert!((page.x0 - area.x0).abs() < 1e-9, "{page:?} {area:?}");
    assert!((page.y0 - area.y0).abs() < 1e-9, "{page:?} {area:?}");
    assert!(
        (page.width() - area.width()).abs() < 1e-9,
        "{page:?} {area:?}"
    );

    // A plain design is no pattern and has no page.
    let other = view(plain);
    assert!(!other.is_pattern());
    assert_eq!(other.test_pattern, None);
    assert_eq!(other.page, None);
}

/// A session on a roll fed without a mat, `width` mm wide (its cutting
/// area is 10 mm narrower) and 1000 mm long.
fn narrow_roll_session(dir: &tempfile::TempDir, width: f64) -> flatcraft_mcp::SharedSession {
    let plotters = dir.path().join("profiles").join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("narrow.toml"),
        format!(
            "id = \"narrow\"\nname = \"Narrow\"\ninherits = \"silhouette-cameo-2\"\n\
             media = [{{ id = \"roll\", name = \"Roll\", kind = \"NoMat\", width_mm = {width:.1}, \
             height_mm = 1000.0, calibrated = false, grid = {{ origin_x_mm = 0.0, \
             origin_y_mm = 0.0, width_mm = {width:.1}, height_mm = 1000.0 }} }}]\n"
        ),
    )
    .unwrap();
    let s = session(dir);
    {
        let mut g = s.lock().unwrap();
        g.execute("job.set_plotter", json!({ "id": "narrow" }), Origin::User)
            .unwrap();
        g.execute("job.set_media", json!({ "id": "roll" }), Origin::User)
            .unwrap();
    }
    s
}

#[test]
fn the_arrange_preview_never_turns_a_pattern() {
    // A Quick check 300 mm wide on a roll whose cutting area is 140 mm
    // wide: it fits only turned, and a test pattern never turns. The
    // preview says what `arrange.auto` does.
    let dir = tempfile::tempdir().unwrap();
    let s = narrow_roll_session(&dir, 150.0);
    let id = s
        .lock()
        .unwrap()
        .execute(
            "tools.test_patterns",
            json!({ "width_mm": 300 }),
            Origin::User,
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let mut h = harness_with(&dir, s.clone(), |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    common::wait_for_workers(&mut h);
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let plan = flatcraft::ui::arrange::auto_arrange_plan(&snap, 5.0, true).unwrap();
    assert!(plan.turned.is_empty(), "{plan:?}");
    assert_eq!(plan.did_not_fit, vec![id], "{plan:?}");
    let r = s
        .lock()
        .unwrap()
        .execute(
            "arrange.auto",
            json!({ "ids": [id], "allow_turning": true }),
            Origin::User,
        )
        .unwrap();
    assert_eq!(r["turned"], json!([]), "{r}");
    assert_eq!(r["did_not_fit"], json!([id]), "{r}");
}
