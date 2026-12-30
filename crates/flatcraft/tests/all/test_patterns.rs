//! The test patterns in the window: Home's card makes a Quick check at
//! once, nothing else adds one, the window's snapshot knows patterns, and
//! Cut shows how to read a test pattern.

use crate::common;
use common::RunPlan;

use common::{
    app, app_mut, harness_sized, harness_with, import_square, session, wait_for_source_check,
};
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::Workspace;
use flatcraft_core::document::Tool;
use flatcraft_core::test_pattern::{LADDER_AVAILABLE, Preset};
use flatcraft_engine::patterns::{GUIDE, GUIDE_TITLE};
use flatcraft_engine::session::Origin;
use serde_json::json;

/// The hover card of Home's Test patterns card (the spec's text).
const CARD_HINT: &str = "A new project with numbered tests to cut before the real thing. It starts as a quick check across your material: switch tests on or off and drag its sides to fit any piece, even a scrap. The Plan panel in Prepare says how to read each test. Trust, but verify.";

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
        assert!(
            st.doc().document.notes.is_empty(),
            "the notes stay as they are"
        );
    }
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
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
fn only_create_adds_a_pattern_from_the_ribbon_and_the_file_menu() {
    // The ribbon's one entry is Create's Test pattern, which adds the
    // quick check into the open project; Home's sheet has no entry.
    let adds: Vec<&str> = flatcraft::ui::tools::TOOLS
        .iter()
        .filter(|t| t.command() == Some("tools.test_patterns"))
        .map(|t| t.id)
        .collect();
    assert_eq!(adds, ["test_pattern"]);
    let create = flatcraft::ui::tools::by_id("test_pattern").unwrap();
    assert_eq!(create.group, flatcraft::ui::tools::GroupId::Create);
    for t in flatcraft::ui::tools::TOOLS.iter() {
        assert_ne!(t.id, "test_patterns");
        assert_ne!(t.title, "Test patterns");
    }
    assert!(!flatcraft_engine::prefs::RIBBON_PIN_IDS.contains(&"test_patterns"));
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness_with(&dir, s, |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    h.run_plan();
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let a = app(&h);
    let model =
        flatcraft::ui::menu_model::MenuModel::build(&flatcraft::ui::menu_model::MenuInput {
            workspace: a.ui.workspace,
            snap: Some(&snap),
            prepare: &a.ui.prepare,
            can_undo: true,
            can_redo: false,
            text_focused: false,
            send_ready: false,
            selected_ready: false,
            file_ready: false,
            recent: &[],
            modal: false,
        });
    // The File menu lists the Create row, by its table title; the menus
    // run no other test pattern command.
    let pattern_leaves: Vec<_> = model
        .leaves()
        .into_iter()
        .filter(|l| {
            l.title.contains("Test pattern") || format!("{:?}", l.cmd).contains("test_pattern")
        })
        .map(|l| l.cmd.clone())
        .collect();
    assert_eq!(
        pattern_leaves,
        [flatcraft::ui::menu_model::Cmd::Tool("test_pattern")]
    );
    // The ribbon shows no button for Home's sheet either.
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
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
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
            _ => (1..=10).collect(),
        };
        assert_eq!(shown, want, "{layout}");
    }
    // A plain design is no test sheet.
    let dir2 = tempfile::tempdir().unwrap();
    let s = session(&dir2);
    import_square(&s);
    let mut h = harness_sized(&dir2, s, [1600.0, 1400.0], 8, |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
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
    // Everything holds every test, the force ladder (10) too.
    let lines = guide_lines(&h);
    let links: usize = lines
        .iter()
        .map(|l| flatcraft::ui::cut::guide_link(l.setting))
        .collect::<std::collections::BTreeSet<_>>()
        .iter()
        .map(|label| h.query_all_by_role_and_label(Role::Button, label).count())
        .sum();
    assert_eq!(links, lines.len(), "one link per line");

    // Force is a material setting: it is not dimmed.
    let material = h
        .query_all_by_role_and_label(Role::Button, "Force...")
        .next()
        .unwrap();
    assert!(!material.accesskit_node().is_disabled());

    // This plotter corrects the corners itself: its FC value opens the
    // preset in Machines.
    assert!(
        h.query_by_role_and_label(Role::Button, "Blade offset...")
            .is_none()
    );
    h.query_all_by_role_and_label(Role::Button, "FC value...")
        .next()
        .unwrap()
        .scroll_to_me();
    h.run_plan();
    h.query_all_by_role_and_label(Role::Button, "FC value...")
        .next()
        .unwrap()
        .click();
    h.run_plan();
    let a = app(&h);
    assert!(!a.ui.show_settings);
    assert_eq!(a.ui.workspace, Workspace::Machines);
    assert_eq!(a.ui.manage.tab, flatcraft::ui::machines::Tab::Presets);
}

/// The lines of the whole guide for the plotter of the job.
fn guide_lines(h: &common::AppHarness) -> Vec<flatcraft_engine::patterns::GuideLine> {
    let s = app(h).session.lock().unwrap();
    let plotter = s.destination(s.doc().id()).unwrap().plotter;
    let of = |t: &flatcraft_engine::patterns::GuideTest| t.lines_on(Some(&plotter), Tool::Blade);
    GUIDE.iter().flat_map(of).collect()
}

/// Where FlatCraft steers the blade, the guide and the switch of the test
/// speak of the blade offset, elsewhere of the FC value.
#[test]
fn the_advice_fits_who_corrects_the_corners() {
    let dir = tempfile::tempdir().unwrap();
    let h = cut_with(&dir, |s| {
        let mut run = |id, params| s.execute(id, params, Origin::User).unwrap();
        run("job.set_plotter", json!({ "id": "jinka-xl-pro-721" }));
        run(
            "tools.test_patterns",
            json!({ "preset": "everything", "width_mm": 280 }),
        );
    });
    let links = |name| h.query_all_by_role_and_label(Role::Button, name).count();
    assert_eq!((links("Blade offset..."), links("FC value...")), (4, 0));
    let s = app(&h).session.lock().unwrap();
    let host = s.profiles.plotter("jinka-xl-pro-721").unwrap();
    let firmware = s.profiles.plotter("silhouette-cameo-2").unwrap();
    let card = |p| switch_card(PatternTest::Offset, Some(p));
    assert!(card(&host).contains("mean the blade offset is off"));
    assert!(card(&host).contains("small circle"));
    assert!(card(&firmware).contains("change the FC value in the preset"));
    let mut nobody = host.clone();
    nobody.knife_compensation = flatcraft_device::KnifeCompensation::None;
    let card = switch_card(PatternTest::Offset, Some(&nobody));
    assert!(card.contains("Knife compensation in the preset"), "{card}");
    assert!(!card.contains("the blade offset is off"), "{card}");
    assert!(
        card.contains("who corrects the corners, FlatCraft or the plotter"),
        "{card}"
    );
    let link = flatcraft::ui::cut::guide_link_card(
        flatcraft_engine::patterns::GuideSetting::KnifeCompensation,
    );
    assert!(
        link.contains("who corrects the corners, FlatCraft or the plotter"),
        "{link}"
    );
    let export = s.profiles.plotter("cricut-design-space-svg").unwrap();
    let card = switch_card(PatternTest::Offset, Some(&export));
    // Some of those apps have nothing to set, so it sends nobody there.
    assert!(
        card.contains("The app of your cutter steers the blade, so the blade offset in FlatCraft changes nothing."),
        "{card}"
    );
    assert!(!card.contains("change it there"), "{card}");
}

#[test]
fn a_guide_material_link_opens_the_sheets_material() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = cut_with(&dir, |s| {
        s.execute(
            "tools.test_patterns",
            json!({ "preset": "everything", "width_mm": 280 }),
            Origin::User,
        )
        .unwrap();
        s.execute(
            "job.set_material",
            json!({ "id": "adhesive-vinyl-permanent" }),
            Origin::User,
        )
        .unwrap();
        // The sheet is in step 1; step 2, in another material, is shown.
        s.execute("steps.add", json!({}), Origin::User).unwrap();
        s.execute(
            "job.set_material",
            json!({ "id": "cardstock-light", "step": 2 }),
            Origin::User,
        )
        .unwrap();
        s.execute(
            "steps.show",
            json!({ "id": 2, "active": true }),
            Origin::User,
        )
        .unwrap();
    });
    h.query_all_by_role_and_label(Role::Button, "Force...")
        .next()
        .expect("the guide shows")
        .scroll_to_me();
    h.run_plan();
    // It goes to Materials with the material the sheet is cut in
    // (step 1's) picked, not the active step's.
    let link = h
        .query_all_by_role_and_label(Role::Button, "Force...")
        .next()
        .unwrap();
    assert!(!link.accesskit_node().is_disabled());
    link.click();
    h.run_plan();
    let a = app(&h);
    assert!(!a.ui.show_settings);
    assert_eq!(a.ui.workspace, Workspace::Materials);
    assert_eq!(
        a.ui.materials.selected.as_deref(),
        Some("adhesive-vinyl-permanent")
    );
    for setting in [
        flatcraft_engine::patterns::GuideSetting::Force,
        flatcraft_engine::patterns::GuideSetting::Overcut,
    ] {
        let card = flatcraft::ui::cut::guide_link_card(setting);
        assert!(card.contains("Opens your material in Materials"), "{card}");
        assert!(!card.contains("for good"), "{card}");
        assert!(!card.contains('\u{2014}'), "{card}");
    }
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
    app_mut(&mut h).ui.workspace = Workspace::Layout;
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
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    h.run_plan();
    common::wait_for_workers(&mut h);
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let plan = flatcraft::ui::arrange::arrange_once_plan(&snap, 5.0, true).unwrap();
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

// ---------------------------------------------------------------- the section

use egui::accesskit::Toggled;
use egui_kittest::kittest::NodeT as _;
use flatcraft::ui::inspector::pattern::{
    self, LADDER_OFF, LAST_TEST, SECTION_CARD, preset_card, switch_card, test_card,
};
use flatcraft_core::test_pattern::PatternTest;
use flatcraft_engine::commands::object::{
    PATTERN_IN_MIXED, PATTERN_LOCKED, PATTERN_NO_LINKED_COPIES,
};

fn run(s: &flatcraft_mcp::SharedSession, id: &str, params: serde_json::Value) -> serde_json::Value {
    s.lock().unwrap().execute(id, params, Origin::User).unwrap()
}

/// A tall Prepare window with the right panel open and a Quick check
/// selected; `setup` runs on the session first. Cards show at once.
fn pattern_window(
    dir: &tempfile::TempDir,
    setup: impl FnOnce(&flatcraft_mcp::SharedSession, u64),
) -> (flatcraft_mcp::SharedSession, common::AppHarness, u64) {
    let s = session(dir);
    s.lock().unwrap().prefs.panel_settings = flatcraft_engine::prefs::PanelUser::Open;
    let id = run(&s, "tools.test_patterns", json!({}))["id"]
        .as_u64()
        .unwrap();
    setup(&s, id);
    let mut h = harness_sized(dir, s.clone(), [1600.0, 1400.0], 8, |a| a);
    common::to_layout(&mut h);
    common::wait_for_workers(&mut h);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    h.run_plan();
    (s, h, id)
}

/// The pattern `id` as `document.state` lists it.
fn pattern_state(s: &flatcraft_mcp::SharedSession, id: u64) -> serde_json::Value {
    let state = run(s, "document.state", json!({}));
    state["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == json!(id))
        .unwrap()["test_pattern"]
        .clone()
}

fn tests_of(s: &flatcraft_mcp::SharedSession, id: u64) -> std::collections::BTreeSet<PatternTest> {
    let st = s.lock().unwrap();
    st.doc()
        .document
        .get(flatcraft_core::document::ObjectId(id))
        .unwrap()
        .test_pattern
        .as_ref()
        .unwrap()
        .tests
        .clone()
}

/// Hovers the node `role` named `label` and tells whether a shown text
/// contains `text`; then moves the pointer away.
fn card_says(h: &mut common::AppHarness, role: Role, label: &str, text: &str) -> bool {
    // The state of the section stands between the short part and the rest.
    let (short, rest) = flatcraft::ui::groups::parts(text);
    h.get_by_role_and_label(role, label).hover();
    h.run_plan();
    h.run_plan();
    let shows = |t: &str| h.query_all_by_label_contains(t).next().is_some();
    let found = shows(short) && rest.is_none_or(shows);
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    found
}

fn switch<'a>(h: &'a common::AppHarness, t: PatternTest) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::CheckBox, t.label())
}

#[test]
fn the_section_lists_every_test_with_its_card() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _) = pattern_window(&dir, |_, _| {});
    // The section, titled as Troubleshoot names it, with its card.
    assert_eq!(pattern::TITLE, "Test pattern");
    assert!(!SECTION_CARD.contains('\u{2014}'));
    assert!(card_says(&mut h, Role::Button, pattern::NAME, SECTION_CARD));
    let switches = h
        .query_all_by_role(Role::CheckBox)
        .filter(|n| {
            PatternTest::ALL
                .iter()
                .any(|t| n.accesskit_node().label().as_deref() == Some(t.label()))
        })
        .count();
    assert_eq!(switches, 11);
    // As the plotter of the job needs it.
    let plotter = {
        let s = app(&h).session.lock().unwrap();
        s.destination(s.doc().id()).unwrap().plotter
    };
    for t in PatternTest::ALL {
        let card = switch_card(t, Some(&plotter));
        assert!(!card.is_empty() && !test_card(t).is_empty(), "{t:?}");
        assert!(!card.contains('\u{2014}'), "{t:?}");
        assert!(card_says(&mut h, Role::CheckBox, t.label(), &card), "{t:?}");
    }
    for p in Preset::ALL {
        assert!(!preset_card(p).is_empty());
        assert!(!preset_card(p).contains('\u{2014}'));
        assert!(
            card_says(&mut h, Role::Button, p.name(), preset_card(p)),
            "{p:?}"
        );
    }
    // The switches that are on are the Quick check's.
    for t in PatternTest::ALL {
        let on = Preset::QuickCheck.tests(LADDER_AVAILABLE).contains(&t);
        let want = if on { Toggled::True } else { Toggled::False };
        assert_eq!(
            switch(&h, t).accesskit_node().toggled(),
            Some(want),
            "{t:?}"
        );
    }
}

#[test]
fn the_ladder_fields_wait_for_its_switch() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = pattern_window(&dir, |_, _| {});
    // The switch can be clicked; its fields are dimmed while it is off.
    let ladder = switch(&h, PatternTest::ForceLadder);
    assert!(!ladder.accesskit_node().is_disabled());
    assert!(card_says(
        &mut h,
        Role::CheckBox,
        PatternTest::ForceLadder.label(),
        test_card(PatternTest::ForceLadder)
    ));
    for field in ["Start force", "Step", "Squares"] {
        let n = h.get_by_role_and_label(Role::TextInput, field);
        assert!(n.accesskit_node().is_disabled(), "{field}");
        assert!(
            card_says(&mut h, Role::TextInput, field, LADDER_OFF),
            "{field}"
        );
    }
    switch(&h, PatternTest::ForceLadder).click();
    h.run_plan();
    h.run_plan();
    assert!(tests_of(&s, id).contains(&PatternTest::ForceLadder));
    for field in ["Start force", "Step", "Squares"] {
        let n = h.get_by_role_and_label(Role::TextInput, field);
        assert!(!n.accesskit_node().is_disabled(), "{field}");
    }
}

#[test]
fn the_ladder_card_on_an_export_machine_names_the_layers() {
    let dir = tempfile::tempdir().unwrap();
    let profiles = flatcraft_device::ProfileStore::load(dir.path()).unwrap();
    let export = profiles.plotter("cricut-design-space-svg").unwrap();
    let knife = profiles.plotter("silhouette-cameo-2").unwrap();
    let line = flatcraft_engine::jobs::check::LADDER_EXPORT_LINE;
    assert!(switch_card(PatternTest::ForceLadder, Some(&export)).ends_with(line));
    assert!(!switch_card(PatternTest::ForceLadder, Some(&knife)).contains(line));
    assert!(!switch_card(PatternTest::Peel, Some(&export)).contains(line));
    assert!(!switch_card(PatternTest::ForceLadder, Some(&export)).contains('\u{2014}'));
}

#[test]
fn a_switch_is_one_undo_step() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = pattern_window(&dir, |_, _| {});
    let undo = common::undo_len(&s);
    switch(&h, PatternTest::SCurve).click();
    h.run_plan();
    assert!(tests_of(&s, id).contains(&PatternTest::SCurve));
    assert_eq!(common::undo_len(&s), undo + 1);
    h.run_plan();
    assert_eq!(
        switch(&h, PatternTest::SCurve).accesskit_node().toggled(),
        Some(Toggled::True)
    );
    run(&s, "edit.undo", json!({}));
    assert!(!tests_of(&s, id).contains(&PatternTest::SCurve));
    assert_eq!(tests_of(&s, id), Preset::QuickCheck.tests(LADDER_AVAILABLE));
}

#[test]
fn presets_show_which_one_matches() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = pattern_window(&dir, |_, _| {});
    let picked = |h: &common::AppHarness| -> Vec<Preset> {
        Preset::ALL
            .into_iter()
            .filter(|p| {
                h.get_by_role_and_label(Role::Button, p.name())
                    .accesskit_node()
                    .toggled()
                    == Some(Toggled::True)
            })
            .collect()
    };
    assert_eq!(picked(&h), vec![Preset::QuickCheck]);
    let undo = common::undo_len(&s);
    h.get_by_role_and_label(Role::Button, Preset::Everything.name())
        .click();
    h.run_plan();
    h.run_plan();
    assert_eq!(tests_of(&s, id), Preset::Everything.tests(LADDER_AVAILABLE));
    assert_eq!(common::undo_len(&s), undo + 1);
    assert_eq!(picked(&h), vec![Preset::Everything]);
    switch(&h, PatternTest::Circles).click();
    h.run_plan();
    h.run_plan();
    assert!(!tests_of(&s, id).contains(&PatternTest::Circles));
    assert_eq!(picked(&h), Vec::<Preset>::new());
    // The Peel test preset: one step, the peel test alone on its lowest
    // page, and Peel test is the one marked.
    let undo = common::undo_len(&s);
    h.get_by_role_and_label(Role::Button, Preset::PeelTest.name())
        .click();
    h.run_plan();
    h.run_plan();
    assert_eq!(tests_of(&s, id), [PatternTest::Peel].into());
    assert_eq!(common::undo_len(&s), undo + 1);
    assert_eq!(picked(&h), vec![Preset::PeelTest]);
    let state = pattern_state(&s, id);
    assert!(
        (state["width_mm"].as_f64().unwrap() - 53.0).abs() < 0.5
            && (state["height_mm"].as_f64().unwrap() - 28.0).abs() < 0.5,
        "{state}"
    );
}

#[test]
fn four_presets_in_order_and_force_only_adds_the_ladder() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = pattern_window(&dir, |_, _| {});
    let names = ["Peel test", "Quick check", "Everything", "Force only"];
    // In reading order: the row wraps, so by line, then left to right.
    let mut row: Vec<(f32, f32, &str)> = names
        .iter()
        .map(|n| {
            let r = h.get_by_role_and_label(Role::Button, n).rect();
            (r.min.y, r.min.x, *n)
        })
        .collect();
    row.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let order: Vec<&str> = row.iter().map(|r| r.2).collect();
    assert_eq!(order, names);
    let force_only = h.get_by_role_and_label(Role::Button, "Force only");
    assert!(!force_only.accesskit_node().is_disabled());
    assert!(card_says(
        &mut h,
        Role::Button,
        "Force only",
        preset_card(Preset::ForceOnly)
    ));
    // One click gives the peel test and the force ladder.
    h.get_by_role_and_label(Role::Button, "Force only").click();
    h.run_plan();
    h.run_plan();
    assert_eq!(
        tests_of(&s, id),
        [PatternTest::Peel, PatternTest::ForceLadder].into()
    );
    let force_only = h.get_by_role_and_label(Role::Button, "Force only");
    assert_eq!(force_only.accesskit_node().toggled(), Some(Toggled::True));
    // A pattern with the peel test alone marks Peel test, not Force only.
    run(
        &s,
        "object.set_test_pattern",
        json!({ "id": id, "disable": ["force_ladder"] }),
    );
    h.run_plan();
    h.run_plan();
    assert_eq!(tests_of(&s, id), [PatternTest::Peel].into());
    let peel = h.get_by_role_and_label(Role::Button, "Peel test");
    assert_eq!(peel.accesskit_node().toggled(), Some(Toggled::True));
    let force_only = h.get_by_role_and_label(Role::Button, "Force only");
    assert_ne!(force_only.accesskit_node().toggled(), Some(Toggled::True));
}

#[test]
fn the_last_test_stays_on() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = pattern_window(&dir, |s, id| {
        run(
            s,
            "object.set_test_pattern",
            json!({ "id": id, "preset": "peel_test" }),
        );
    });
    assert_eq!(tests_of(&s, id), [PatternTest::Peel].into());
    let peel = switch(&h, PatternTest::Peel);
    assert!(peel.accesskit_node().is_disabled());
    assert_eq!(peel.accesskit_node().toggled(), Some(Toggled::True));
    assert!(card_says(
        &mut h,
        Role::CheckBox,
        PatternTest::Peel.label(),
        LAST_TEST
    ));
    // The others can still be switched on.
    assert!(
        !switch(&h, PatternTest::Offset)
            .accesskit_node()
            .is_disabled()
    );
}

/// Types `text` into the text field named `label` and presses Enter.
fn type_in_field(h: &mut common::AppHarness, label: &str, text: &str) {
    h.get_by_role_and_label(Role::TextInput, label).click();
    h.run_plan();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_plan();
    h.get_by_role_and_label(Role::TextInput, label)
        .type_text(text);
    h.run_plan();
    h.key_press(egui::Key::Enter);
    h.run_plan();
    h.run_plan();
}

#[test]
fn typing_a_width_repacks() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = pattern_window(&dir, |_, _| {});
    let undo = common::undo_len(&s);
    type_in_field(&mut h, "Width", "150");
    let p = pattern_state(&s, id);
    let tests = tests_of(&s, id);
    let ladder = s
        .lock()
        .unwrap()
        .doc()
        .document
        .get(flatcraft_core::document::ObjectId(id))
        .unwrap()
        .test_pattern
        .as_ref()
        .unwrap()
        .ladder;
    let f = flatcraft_engine::patterns::frontier(&tests, &ladder);
    assert_eq!(p["width_mm"].as_f64(), Some(150.0), "{p}");
    let want = f.for_width(150.0).page.y;
    assert!(
        (p["height_mm"].as_f64().unwrap() - want).abs() < 1e-9,
        "{p} {want}"
    );
    assert_eq!(common::undo_len(&s), undo + 1);
    // The height field follows, and typing a height gives the narrowest
    // width for it.
    let h_mm = f.min_height() + 20.0;
    type_in_field(&mut h, "Height", &format!("{h_mm}"));
    let p = pattern_state(&s, id);
    let want = f.for_height(h_mm).page.x;
    assert!(
        (p["width_mm"].as_f64().unwrap() - want).abs() < 1e-9,
        "{p} {want}"
    );
    // Below the smallest is refused, and the message names the smallest.
    type_in_field(&mut h, "Width", "20");
    let p2 = pattern_state(&s, id);
    assert_eq!(p2["width_mm"], p["width_mm"]);
    let smallest = format!(
        "The narrowest this test pattern can be is {:.1} mm",
        (f.min_width() * 10.0 - 1e-6).ceil() / 10.0
    );
    let toasts: Vec<String> = app(&h).ui.toasts.iter().map(|t| t.text.clone()).collect();
    assert!(
        toasts.iter().any(|t| t.contains(&smallest)),
        "{smallest} in {toasts:?}"
    );
}

#[test]
fn a_width_typed_for_one_pattern_never_lands_on_another() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, first) = pattern_window(&dir, |_, _| {});
    let second = run(&s, "tools.test_patterns", json!({}))["id"]
        .as_u64()
        .unwrap();
    run(&s, "object.select", json!({ "ids": [first] }));
    h.run_plan();
    let before = [pattern_state(&s, first), pattern_state(&s, second)];
    // Typing begins in the first pattern's Width...
    h.get_by_role_and_label(Role::TextInput, "Width").click();
    h.run_plan();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_plan();
    h.get_by_role_and_label(Role::TextInput, "Width")
        .type_text("150");
    h.run_plan();
    // ...then an agent selects the other pattern, and Enter is pressed.
    run(&s, "object.select", json!({ "ids": [second] }));
    h.run_plan();
    h.key_press(egui::Key::Enter);
    h.run_plan();
    h.run_plan();
    let after = [pattern_state(&s, first), pattern_state(&s, second)];
    assert_eq!(after[1], before[1], "the other pattern is untouched");
    // The first gets the width typed for it, or nothing.
    assert!(
        after[0] == before[0] || after[0]["width_mm"].as_f64() == Some(150.0),
        "{:?}",
        after[0]
    );
    // The same in another document: a new one, then back.
    run(&s, "object.select", json!({ "ids": [first] }));
    h.run_plan();
    h.get_by_role_and_label(Role::TextInput, "Width").click();
    h.run_plan();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_plan();
    h.get_by_role_and_label(Role::TextInput, "Width")
        .type_text("160");
    h.run_plan();
    run(&s, "document.new", json!({}));
    let other = run(&s, "tools.test_patterns", json!({}))["id"]
        .as_u64()
        .unwrap();
    h.run_plan();
    h.key_press(egui::Key::Enter);
    h.run_plan();
    h.run_plan();
    assert_eq!(
        pattern_state(&s, other)["width_mm"].as_f64(),
        before[0]["width_mm"].as_f64(),
        "the pattern of the new document keeps its width"
    );
}

#[test]
fn rotate_and_mirror_are_dimmed_for_a_pattern() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = pattern_window(&dir, |s, _| {
        // Rotate... and Mirror vertically on the ribbon too.
        s.lock()
            .unwrap()
            .update_prefs(|p| {
                for pin in ["rotate", "mirror.vertical"] {
                    if !p.ribbon_pins.iter().any(|x| x == pin) {
                        p.ribbon_pins.push(pin.into());
                    }
                }
            })
            .unwrap();
    });
    // The big Rotate button is named without its dots.
    for name in [
        "Rotate",
        "Rotate -90",
        "Rotate +90",
        "Mirror horizontally",
        "Mirror vertically",
    ] {
        let b = h.get_by_role_and_label(Role::Button, name);
        assert!(b.accesskit_node().is_disabled(), "{name}");
        assert!(
            card_says(&mut h, Role::Button, name, PATTERN_LOCKED),
            "{name}"
        );
    }
    // Position and size: the scale and the angle are dimmed with the
    // reason, Keep aspect too; W and H set the pattern's page.
    for name in ["Scale (%)", "Angle (degrees)"] {
        let f = h.get_by_role_and_label(Role::TextInput, name);
        assert!(f.accesskit_node().is_disabled(), "{name}");
        assert!(
            card_says(&mut h, Role::TextInput, name, PATTERN_LOCKED),
            "{name}"
        );
    }
    let lock = h
        .query_all_by_role_and_label(Role::CheckBox, "Keep aspect")
        .next()
        .unwrap();
    assert!(lock.accesskit_node().is_disabled());
    assert!(
        !h.get_by_role_and_label(Role::TextInput, "Width (mm)")
            .accesskit_node()
            .is_disabled()
    );
    let undo = common::undo_len(&s);
    type_in_field(&mut h, "Width (mm)", "200");
    let p = pattern_state(&s, id);
    assert_eq!(p["width_mm"].as_f64(), Some(200.0), "{p}");
    assert_eq!(p["size"], json!({ "width_mm": 200.0 }), "{p}");
    assert_eq!(common::undo_len(&s), undo + 1);
}

#[test]
fn every_way_to_turn_or_scale_a_pattern_is_dimmed() {
    use flatcraft::ui::arrange::{self, PanelKind};
    use flatcraft::ui::context_menu::{self, Item};
    use flatcraft::ui::menu_model::{Cmd, MenuInput, MenuModel};
    use flatcraft::ui::tools;
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = pattern_window(&dir, |_, _| {});
    let square = import_square(&s);
    // A second pattern like the first: the same design, so Link copies
    // is offered for the two.
    let twin = run(&s, "tools.test_patterns", json!({}))["id"]
        .as_u64()
        .unwrap();
    for (ids, want) in [
        (vec![id], PATTERN_LOCKED),
        (vec![id, square], PATTERN_IN_MIXED),
        (vec![id, twin], PATTERN_IN_MIXED),
    ] {
        run(&s, "object.select", json!({ "ids": ids }));
        h.run_plan();
        h.run_plan();
        let ctx = h.ctx.clone();
        let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
        let st = app(&h).ui.prepare.clone();
        // The context menu, its Transform submenu too.
        let items: Vec<Item> = context_menu::all_items(&snap, &st, &ids);
        assert_eq!(Item::Transform.why(&snap, &st, &ids), Some(want), "{ids:?}");
        for item in [
            Item::RotateLeft,
            Item::RotateRight,
            Item::MirrorHorizontal,
            Item::MirrorVertical,
        ] {
            assert!(items.contains(&item), "{item:?} {ids:?}");
            assert_eq!(item.why(&snap, &st, &ids), Some(want), "{item:?} {ids:?}");
        }
        // Link copies is left out for different designs (a pattern and a
        // square); where it is listed, it is dimmed with the reason.
        if ids.contains(&square) {
            assert!(!items.contains(&Item::LinkCopies));
        } else {
            assert!(items.contains(&Item::LinkCopies), "{ids:?}");
            assert_eq!(
                Item::LinkCopies.why(&snap, &st, &ids),
                Some(want),
                "{ids:?}"
            );
        }
        // The ribbon's actions, which the menu bar and the tool cards use.
        for t in [
            "rotate",
            "rotate.left",
            "rotate.right",
            "mirror.horizontal",
            "mirror.vertical",
            "pattern.circular",
        ] {
            let tool = tools::by_id(t).unwrap();
            assert_eq!(tool.blocked(&snap), Some(want), "{t} {ids:?}");
        }
        // The menu bar: the same items, dimmed.
        let model = MenuModel::build(&MenuInput {
            workspace: app(&h).ui.workspace,
            snap: Some(&snap),
            prepare: &st,
            can_undo: true,
            can_redo: false,
            text_focused: false,
            send_ready: false,
            selected_ready: false,
            file_ready: false,
            recent: &[],
            modal: false,
        });
        let leaves = model.leaves();
        for t in [
            "rotate",
            "rotate.left",
            "rotate.right",
            "mirror.horizontal",
            "mirror.vertical",
            "pattern.circular",
        ] {
            let cmd = Cmd::Tool(tools::by_id(t).unwrap().id);
            let leaf = leaves.iter().find(|l| l.cmd == cmd).unwrap();
            assert!(!leaf.enabled, "{t} {ids:?}");
        }
        let link = leaves.iter().find(|l| l.cmd == Cmd::LinkCopies).unwrap();
        assert!(!link.enabled, "{ids:?}");
        // The tool cards: OK runs nothing.
        for kind in [PanelKind::Rotate, PanelKind::CircularPattern] {
            let mut st = st.clone();
            arrange::open(&mut st, &snap, kind);
            let panel = st.panel.as_ref().unwrap();
            assert!(arrange::ok_action(&snap, panel).is_none(), "{kind:?}");
        }
        // Scale: the % field (and with others selected W and H) is dimmed.
        let scale = h.get_by_role_and_label(Role::TextInput, "Scale (%)");
        assert!(scale.accesskit_node().is_disabled(), "{ids:?}");
        assert!(
            card_says(&mut h, Role::TextInput, "Scale (%)", want),
            "{ids:?}"
        );
        if ids.len() > 1 {
            for name in ["Width (mm)", "Height (mm)"] {
                let f = h.get_by_role_and_label(Role::TextInput, name);
                assert!(f.accesskit_node().is_disabled(), "{name} {ids:?}");
                assert!(card_says(&mut h, Role::TextInput, name, want), "{name}");
            }
        }
    }
    // The Rotate card on screen: its OK is dimmed and says why.
    run(&s, "object.select", json!({ "ids": [id] }));
    h.run_plan();
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    arrange::open(&mut app_mut(&mut h).ui.prepare, &snap, PanelKind::Rotate);
    h.run_plan();
    let ok = h.get_by_role_and_label(Role::Button, "OK");
    assert!(ok.accesskit_node().is_disabled());
    assert!(card_says(&mut h, Role::Button, "OK", PATTERN_LOCKED));
    // Rectangular pattern with Linked on: OK is dimmed, since linked
    // copies would share the pattern's size.
    {
        let a = app_mut(&mut h);
        arrange::open(&mut a.ui.prepare, &snap, PanelKind::RectangularPattern);
        let panel = a.ui.prepare.panel.as_mut().unwrap();
        panel.card.set("object.copies", "linked", true);
    }
    h.run_plan();
    let ok = h.get_by_role_and_label(Role::Button, "OK");
    assert!(ok.accesskit_node().is_disabled());
    assert!(card_says(
        &mut h,
        Role::Button,
        "OK",
        PATTERN_NO_LINKED_COPIES
    ));
    // Without Linked, plain copies of a pattern are fine.
    app_mut(&mut h)
        .ui
        .prepare
        .panel
        .as_mut()
        .unwrap()
        .card
        .set("object.copies", "linked", false);
    h.run_plan();
    let ok = h.get_by_role_and_label(Role::Button, "OK");
    assert!(!ok.accesskit_node().is_disabled());
}

#[test]
fn troubleshoot_names_the_section_and_its_preset() {
    // Troubleshoot's Size item sends people to this section and preset.
    let text = include_str!("../../../flatcraft-engine/src/troubleshoot.rs");
    let said = format!(
        "pick {} in its {} section so it holds both 100 mm rulers",
        Preset::Everything.name(),
        pattern::TITLE
    );
    assert!(text.contains(&said), "{said}");
    // The window has them under these names.
    let dir = tempfile::tempdir().unwrap();
    let (_s, h, _) = pattern_window(&dir, |_, _| {});
    h.get_by_role_and_label(Role::Button, pattern::NAME);
    h.get_by_role_and_label(Role::Button, Preset::Everything.name());
    assert!(h.query_all_by_label(pattern::TITLE).next().is_some());
}

#[test]
fn everything_at_the_default_width_holds_both_rulers() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = run(&s, "tools.test_patterns", json!({ "preset": "everything" }))["id"]
        .as_u64()
        .unwrap();
    let mut h = harness_with(&dir, s.clone(), |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    h.run_plan();
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let area = snap.area.unwrap();
    let page = snap.object(id).unwrap().page.unwrap();
    // On the mat, inside the cutting area.
    assert!(area.contains(page.origin()), "{page:?} {area:?}");
    assert!(
        page.x1 <= area.x1 + 1e-9 && page.y1 <= area.y1 + 1e-9,
        "{page:?} {area:?}"
    );
    let st = s.lock().unwrap();
    let o = st
        .doc()
        .document
        .get(flatcraft_core::document::ObjectId(id))
        .unwrap();
    let labels: Vec<&str> = o
        .geometry
        .iter()
        .filter_map(|p| p.label.as_deref())
        .collect();
    for ruler in ["ruler-x", "ruler-y"] {
        assert!(
            labels.iter().any(|l| l.contains(ruler)),
            "{ruler} {labels:?}"
        );
    }
}

// ---------------------------------------------------------------- side handles

use flatcraft::ui::canvas::{self, CanvasView, PATTERN_HANDLE_CARD};
use flatcraft_engine::patterns::{Frontier, Layout};

/// The page of object `id` on the mat.
fn page_of(s: &flatcraft_mcp::SharedSession, id: u64) -> kurbo::Rect {
    let st = s.lock().unwrap();
    flatcraft_engine::commands::placed_frame(
        st.doc()
            .document
            .get(flatcraft_core::document::ObjectId(id))
            .unwrap(),
    )
    .unwrap()
}

/// The pattern of object `id`.
fn tp_of(s: &flatcraft_mcp::SharedSession, id: u64) -> flatcraft_core::test_pattern::TestPattern {
    s.lock()
        .unwrap()
        .doc()
        .document
        .get(flatcraft_core::document::ObjectId(id))
        .unwrap()
        .test_pattern
        .clone()
        .unwrap()
}

fn frontier_of(s: &flatcraft_mcp::SharedSession, id: u64) -> std::sync::Arc<Frontier> {
    let tp = tp_of(s, id);
    flatcraft_engine::patterns::frontier(&tp.tests, &tp.ladder)
}

/// A view that shows `around` (mm) whole, with room for a drag past it,
/// at the canvas centre.
fn view_around(h: &mut common::AppHarness, around: kurbo::Rect) -> CanvasView {
    let rect = app(h).ui.prepare.canvas_rect;
    let px =
        (rect.width() / around.width() as f32).min(rect.height() / around.height() as f32) * 0.6;
    let c = around.center();
    let view = CanvasView {
        offset: rect.center().to_vec2() - egui::vec2(c.x as f32, c.y as f32) * px,
        px_per_mm: px,
    };
    let p = &mut app_mut(h).ui.prepare;
    p.view = view;
    p.fit_pending = false;
    h.run_plan();
    view
}

/// The screen point of handle `i` of `r` (0..4 the corners from the
/// top-left clockwise, 4..8 the side middles top, right, bottom, left).
fn grip(v: &CanvasView, r: kurbo::Rect, i: usize) -> egui::Pos2 {
    let c = r.center();
    let p = [
        kurbo::Point::new(r.x0, r.y0),
        kurbo::Point::new(r.x1, r.y0),
        kurbo::Point::new(r.x1, r.y1),
        kurbo::Point::new(r.x0, r.y1),
        kurbo::Point::new(c.x, r.y0),
        kurbo::Point::new(r.x1, c.y),
        kurbo::Point::new(c.x, r.y1),
        kurbo::Point::new(r.x0, c.y),
    ][i];
    v.mm_to_screen(p)
}

/// Presses at `from` and moves to `to` in steps; the button stays down.
fn hold_drag(h: &mut common::AppHarness, from: egui::Pos2, to: egui::Pos2) {
    h.hover_at(from);
    h.run_plan();
    h.drag_at(from);
    h.run_plan();
    for t in [0.25, 0.5, 0.75, 1.0] {
        h.hover_at(from + (to - from) * t);
        h.run_plan();
    }
}

fn release(h: &mut common::AppHarness, at: egui::Pos2) {
    h.drop_at(at);
    h.run_plan();
    h.run_plan();
}

/// What the canvas shows for the drag being held: the live page and its
/// layout.
fn live(h: &mut common::AppHarness) -> (kurbo::Rect, Layout) {
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(h), &ctx);
    let d = app(h).ui.prepare.drag.clone().expect("a drag is held");
    assert!(
        matches!(d, flatcraft::ui::prepare::Drag::PatternSize { .. }),
        "{d:?}"
    );
    let found = canvas::pattern_drag_layout(&snap, &d).expect("a live layout");
    // The Position and size fields show the live page.
    assert_eq!(canvas::live_box(&snap, &app(h).ui.prepare), Some(found.0));
    found
}

fn near_rect(a: kurbo::Rect, b: kurbo::Rect) -> bool {
    [(a.x0, b.x0), (a.y0, b.y0), (a.x1, b.x1), (a.y1, b.y1)]
        .iter()
        .all(|(p, q)| (p - q).abs() < 1e-9)
}

fn cursor(h: &common::AppHarness) -> egui::CursorIcon {
    // output: the cursor is the last frame's state
    h.output().platform_output.cursor_icon
}

#[test]
fn a_pattern_has_side_handles_only() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = pattern_window(&dir, |_, _| {});
    let page = page_of(&s, id);
    let v = view_around(&mut h, page);
    // Its selection box is its page.
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    assert_eq!(canvas::selection_box(&snap), Some(page));
    let resize = [
        egui::CursorIcon::ResizeNwSe,
        egui::CursorIcon::ResizeNeSw,
        egui::CursorIcon::ResizeHorizontal,
        egui::CursorIcon::ResizeVertical,
    ];
    let outward = [
        egui::vec2(-1.0, -1.0),
        egui::vec2(1.0, -1.0),
        egui::vec2(1.0, 1.0),
        egui::vec2(-1.0, 1.0),
    ];
    for (i, out) in outward.into_iter().enumerate() {
        // On the corner, and just outside it where the rotate zone is.
        for at in [grip(&v, page, i), grip(&v, page, i) + out * 9.0] {
            h.hover_at(at);
            h.run_plan();
            h.run_plan();
            assert!(
                !resize.contains(&cursor(&h)),
                "corner {i}: {:?}",
                cursor(&h)
            );
            assert!(app(&h).ui.prepare.rotate_cursor.is_none(), "corner {i}");
            assert!(
                h.query_all_by_label_contains(PATTERN_HANDLE_CARD)
                    .next()
                    .is_none()
            );
        }
    }
    for i in 4..8 {
        h.hover_at(grip(&v, page, i));
        h.run_plan();
        h.run_plan();
        let want = if i % 2 == 0 {
            egui::CursorIcon::ResizeVertical
        } else {
            egui::CursorIcon::ResizeHorizontal
        };
        assert_eq!(cursor(&h), want, "side {i}");
        assert!(
            h.query_all_by_label_contains(PATTERN_HANDLE_CARD)
                .next()
                .is_some(),
            "side {i}"
        );
        h.hover_at(egui::pos2(1.0, 1.0));
        h.run_plan();
    }
    assert!(!PATTERN_HANDLE_CARD.contains('\u{2014}'));
}

#[test]
fn dragging_the_right_side_is_one_undo_step() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = pattern_window(&dir, |_, _| {});
    let before = page_of(&s, id);
    let f = frontier_of(&s, id);
    let v = view_around(&mut h, before);
    let undo = common::undo_len(&s);
    let from = grip(&v, before, 5);
    let to = from - egui::vec2(60.0 * v.px_per_mm, 0.0);
    hold_drag(&mut h, from, to);
    let (live_page, layout) = live(&mut h);
    assert!((live_page.width() - (before.width() - 60.0)).abs() < 0.01);
    assert_eq!(common::undo_len(&s), undo, "nothing is sent while dragging");
    release(&mut h, to);
    let p = pattern_state(&s, id);
    let w = p["width_mm"].as_f64().unwrap();
    assert!((w - live_page.width()).abs() < 1e-9, "{p} {live_page:?}");
    assert!(
        (p["height_mm"].as_f64().unwrap() - f.for_width(w).page.y).abs() < 1e-9,
        "{p}"
    );
    assert_eq!(layout, f.for_width(w));
    let after = page_of(&s, id);
    assert!((after.x0 - before.x0).abs() < 1e-9, "{before:?} {after:?}");
    assert!((after.y0 - before.y0).abs() < 1e-9, "{before:?} {after:?}");
    assert_eq!(common::undo_len(&s), undo + 1, "one undo step");
    run(&s, "edit.undo", json!({}));
    assert!(near_rect(page_of(&s, id), before));
}

#[test]
fn dragging_the_left_side_keeps_the_right_edge() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = pattern_window(&dir, |_, _| {});
    let before = page_of(&s, id);
    let v = view_around(&mut h, before);
    let undo = common::undo_len(&s);
    let from = grip(&v, before, 7);
    let to = from + egui::vec2(50.0 * v.px_per_mm, 0.0);
    hold_drag(&mut h, from, to);
    let (live_page, layout) = live(&mut h);
    assert!((live_page.x1 - before.x1).abs() < 1e-9);
    release(&mut h, to);
    assert!(near_rect(page_of(&s, id), live_page));
    assert_eq!(flatcraft_engine::patterns::layout(&tp_of(&s, id)), layout);
    assert_eq!(common::undo_len(&s), undo + 1, "one undo step");
}

#[test]
fn dragging_the_bottom_gives_the_narrowest_width() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = pattern_window(&dir, |s, id| {
        // Narrow, so it is tall and a lower page is wider.
        let f = frontier_of(s, id);
        run(
            s,
            "object.set_test_pattern",
            json!({ "id": id, "width_mm": f.min_width() + 10.0 }),
        );
    });
    let before = page_of(&s, id);
    let f = frontier_of(&s, id);
    assert!(before.height() - 40.0 > f.min_height(), "{before:?}");
    let v = view_around(&mut h, before.inflate(150.0, 0.0));
    let undo = common::undo_len(&s);
    let from = grip(&v, before, 6);
    let to = from - egui::vec2(0.0, 40.0 * v.px_per_mm);
    hold_drag(&mut h, from, to);
    let (live_page, _) = live(&mut h);
    release(&mut h, to);
    let p = pattern_state(&s, id);
    let hh = p["size"]["height_mm"].as_f64().expect("a height was set");
    assert!((hh - live_page.height()).abs() < 1e-9, "{p}");
    assert!(
        (p["width_mm"].as_f64().unwrap() - f.for_height(hh).page.x).abs() < 1e-9,
        "{p}"
    );
    let after = page_of(&s, id);
    assert!((after.y0 - before.y0).abs() < 1e-9 && (after.x0 - before.x0).abs() < 1e-9);
    assert_eq!(common::undo_len(&s), undo + 1);
}

#[test]
fn a_drag_stops_at_the_smallest_size() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = pattern_window(&dir, |_, _| {});
    let before = page_of(&s, id);
    let f = frontier_of(&s, id);
    let v = view_around(&mut h, before);
    let from = grip(&v, before, 5);
    // Past the left edge.
    let to = v.mm_to_screen(kurbo::Point::new(before.x0 - 20.0, before.center().y));
    hold_drag(&mut h, from, to);
    let (live_page, _) = live(&mut h);
    assert_eq!(live_page.width(), f.min_width());
    release(&mut h, to);
    let p = pattern_state(&s, id);
    assert_eq!(p["width_mm"].as_f64(), Some(f.min_width()), "{p}");
    assert!((page_of(&s, id).x0 - before.x0).abs() < 1e-9);
}

#[test]
fn preview_and_command_agree_across_the_frontier() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = pattern_window(&dir, |_, _| {});
    let start = page_of(&s, id);
    let f = frontier_of(&s, id);
    let v = view_around(&mut h, start);
    // An entry in the middle of the table that the page can reach.
    let entries = f.entries();
    let k = entries
        .iter()
        .rposition(|e| e.0 < start.width() - 2.0)
        .unwrap();
    assert!(k > 0);
    let wk = entries[k].0;
    let mut seen = Vec::new();
    for (handle, w) in [(5, wk - 0.2), (5, wk + 0.2), (7, wk - 0.2), (7, wk + 0.2)] {
        let page = page_of(&s, id);
        let from = grip(&v, page, handle);
        let x = if handle == 5 {
            page.x0 + w
        } else {
            page.x1 - w
        };
        let to = v.mm_to_screen(kurbo::Point::new(x, page.center().y));
        hold_drag(&mut h, from, to);
        let (live_page, layout) = live(&mut h);
        release(&mut h, to);
        let tp = tp_of(&s, id);
        assert_eq!(
            flatcraft_engine::patterns::layout(&tp),
            layout,
            "{handle} {w}"
        );
        assert!(
            near_rect(page_of(&s, id), live_page),
            "{handle} {w}: {:?} {live_page:?}",
            page_of(&s, id)
        );
        seen.push(layout.places.clone());
        run(&s, "edit.undo", json!({}));
        h.run_plan();
    }
    // The two sides of the entry pack differently.
    assert_ne!(seen[0], seen[1]);
    assert_eq!(seen[0], seen[2]);
    assert_eq!(seen[1], seen[3]);
}

#[test]
fn a_mixed_selection_with_a_pattern_has_no_handles() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = pattern_window(&dir, |_, _| {});
    let square = import_square(&s);
    run(&s, "object.select", json!({ "ids": [id, square] }));
    h.run_plan();
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let b = canvas::selection_box(&snap).unwrap();
    let v = view_around(&mut h, b);
    let undo = common::undo_len(&s);
    let before = page_of(&s, id);
    for i in 0..8 {
        h.hover_at(grip(&v, b, i));
        h.run_plan();
        h.run_plan();
        assert!(
            !matches!(
                cursor(&h),
                egui::CursorIcon::ResizeNwSe
                    | egui::CursorIcon::ResizeNeSw
                    | egui::CursorIcon::ResizeHorizontal
                    | egui::CursorIcon::ResizeVertical
            ),
            "handle {i}: {:?}",
            cursor(&h)
        );
        assert!(app(&h).ui.prepare.rotate_cursor.is_none(), "handle {i}");
    }
    // A drag from the right side's middle moves the box, never scales it.
    let from = grip(&v, b, 5);
    let to = from + egui::vec2(0.0, 10.0 * v.px_per_mm);
    common::prepare::drag(&mut h, from, to);
    h.run_plan();
    let after = page_of(&s, id);
    assert!((after.width() - before.width()).abs() < 1e-9);
    assert!(
        (after.y0 - before.y0 - 10.0).abs() < 0.01,
        "{before:?} {after:?}"
    );
    assert_eq!(common::undo_len(&s), undo + 1);
}

#[test]
fn the_position_fields_of_a_pattern_are_its_page() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = pattern_window(&dir, |_, _| {});
    let before = page_of(&s, id);
    type_in_field(&mut h, "Width (mm)", "+=10");
    let p = pattern_state(&s, id);
    assert!(
        (p["width_mm"].as_f64().unwrap() - (before.width() + 10.0)).abs() < 1e-9,
        "{p} {before:?}"
    );
    // X and Y place the page's top-left.
    let before = page_of(&s, id);
    type_in_field(&mut h, "X (mm)", "+=5");
    let after = page_of(&s, id);
    assert!(
        (after.x0 - before.x0 - 5.0).abs() < 1e-9,
        "{before:?} {after:?}"
    );
    type_in_field(&mut h, "Y (mm)", &format!("{}", before.y0 + 7.0));
    let after = page_of(&s, id);
    assert!(
        (after.y0 - before.y0 - 7.0).abs() < 1e-9,
        "{before:?} {after:?}"
    );
}

#[test]
fn a_tiny_pattern_on_screen_still_moves() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = pattern_window(&dir, |_, _| {});
    let before = page_of(&s, id);
    // Zoomed far out: the page is smaller on screen than the side
    // handles' pick areas need, so its middle is no handle.
    let rect = app(&h).ui.prepare.canvas_rect;
    let px = (2.0 * canvas::HANDLE_PICK) / before.width() as f32;
    let c = before.center();
    let v = CanvasView {
        offset: rect.center().to_vec2() - egui::vec2(c.x as f32, c.y as f32) * px,
        px_per_mm: px,
    };
    {
        let p = &mut app_mut(&mut h).ui.prepare;
        p.view = v;
        p.fit_pending = false;
    }
    h.run_plan();
    let undo = common::undo_len(&s);
    let from = v.mm_to_screen(c);
    let to = from + egui::vec2(20.0, 0.0);
    common::prepare::drag(&mut h, from, to);
    h.run_plan();
    let after = page_of(&s, id);
    assert!(
        (after.width() - before.width()).abs() < 1e-9,
        "{before:?} {after:?}"
    );
    assert!(after.x0 - before.x0 > 1.0, "it moved: {before:?} {after:?}");
    assert_eq!(common::undo_len(&s), undo + 1);
}

#[test]
fn a_group_holding_a_pattern_has_no_handles() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = pattern_window(&dir, |_, _| {});
    let square = import_square(&s);
    let g = run(&s, "object.group", json!({ "ids": [id, square] }))["group_id"]
        .as_u64()
        .unwrap();
    run(&s, "object.select", json!({ "ids": [g] }));
    h.run_plan();
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let b = canvas::selection_box(&snap).unwrap();
    let v = view_around(&mut h, b);
    for i in 0..8 {
        h.hover_at(grip(&v, b, i));
        h.run_plan();
        h.run_plan();
        assert!(
            !matches!(
                cursor(&h),
                egui::CursorIcon::ResizeNwSe
                    | egui::CursorIcon::ResizeNeSw
                    | egui::CursorIcon::ResizeHorizontal
                    | egui::CursorIcon::ResizeVertical
            ),
            "handle {i}: {:?}",
            cursor(&h)
        );
        assert!(app(&h).ui.prepare.rotate_cursor.is_none(), "handle {i}");
    }
}

#[test]
fn cut_mode_and_strokes_are_dimmed_for_a_pattern() {
    use flatcraft_engine::commands::object::PATTERN_CUT_FIXED;
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _) = pattern_window(&dir, |_, _| {});
    for name in ["Line mode", "Strokes"] {
        assert!(
            h.query_all_by_label(name)
                .any(|n| n.accesskit_node().is_disabled()),
            "{name} is dimmed"
        );
        h.query_all_by_label(name).next().unwrap().hover();
        h.run_plan();
        h.run_plan();
        assert!(
            h.query_all_by_label_contains(PATTERN_CUT_FIXED)
                .next()
                .is_some(),
            "the card of {name} says why"
        );
        h.hover_at(egui::pos2(1.0, 1.0));
        h.run_plan();
    }
}

// ---------------------------------------------------------------- numbers

/// The test numbers painted last frame inside `page` (screen): the text,
/// the top-left of its digits on screen and its colour.
fn painted_numbers(
    h: &common::AppHarness,
    page: egui::Rect,
) -> Vec<(String, egui::Pos2, egui::Color32)> {
    common::painted(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) => {
                let text = t.galley.text().to_string();
                text.parse::<u8>().ok().filter(|n| (1..=10).contains(n))?;
                let row = &t.galley.rows[0];
                let g = row.row.glyphs.first()?;
                let size = t.galley.job.sections.first()?.format.font_id.size;
                let colour = t.galley.job.sections.first()?.format.color;
                let top = egui::pos2(
                    t.pos.x + row.pos.x + g.pos.x,
                    t.pos.y + row.pos.y + g.pos.y - size * flatcraft::ui::metrics::PLEX_CAP_HEIGHT,
                );
                page.contains(top).then_some((text, top, colour))
            }
            _ => None,
        })
        .collect()
}

/// The screen rect of `r` (mm) in `v`.
fn on_screen(v: &CanvasView, r: kurbo::Rect) -> egui::Rect {
    egui::Rect::from_min_max(
        v.mm_to_screen(kurbo::Point::new(r.x0, r.y0)),
        v.mm_to_screen(kurbo::Point::new(r.x1, r.y1)),
    )
}

/// Checks that the numbers of `tp` laid out as `layout` on `page` are
/// painted where the engine keeps their room, in the dim text colour.
fn assert_numbers_at(
    h: &common::AppHarness,
    v: &CanvasView,
    tp: &flatcraft_core::test_pattern::TestPattern,
    layout: &Layout,
    page: kurbo::Rect,
) {
    let want = flatcraft_engine::patterns::number_labels(tp, layout);
    assert!(!want.is_empty());
    let shown = painted_numbers(h, on_screen(v, page));
    assert_eq!(shown.len(), want.len(), "{shown:?} vs {want:?}");
    let dim = on_the_mat(h);
    // The glyph's origin, before its left side bearing.
    let near = 0.6 * v.px_per_mm;
    for (n, rect) in &want {
        let at = v.mm_to_screen(page.origin() + rect.origin().to_vec2());
        assert!(
            shown.iter().any(|(text, top, c)| {
                *text == n.to_string()
                    && *c == dim
                    && (top.x - at.x).abs() < near
                    && (top.y - at.y).abs() < near
            }),
            "number {n} at {at:?}: {shown:?}"
        );
    }
}

#[test]
fn test_numbers_are_drawn_next_to_each_test_and_never_cut() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = pattern_window(&dir, |_, _| {});
    let page = page_of(&s, id);
    let tp = tp_of(&s, id);
    let v = view_around(&mut h, page);
    let layout = flatcraft_engine::patterns::layout(&tp);
    assert_numbers_at(&h, &v, &tp, &layout, page);
    // Every item has its number: the tips are four items, the details two.
    let shown = painted_numbers(&h, on_screen(&v, page));
    let count = |n: &str| shown.iter().filter(|(t, _, _)| t == n).count();
    assert_eq!((count("6"), count("3"), count("1")), (4, 2, 1), "{shown:?}");
    // They are no part of the object, so of no job, export or simulation.
    let st = s.lock().unwrap();
    let o = st
        .doc()
        .document
        .get(flatcraft_core::document::ObjectId(id))
        .unwrap();
    assert!(
        o.geometry
            .iter()
            .all(|p| !p.label.as_deref().unwrap_or("").ends_with("-number")),
        "a number is cut"
    );
}

/// A pattern drawn dimmed (skipped, or left out after Send selected only)
/// has its numbers dimmed with it: bright numbers would read as cut.
#[test]
fn test_numbers_fade_with_a_pattern_that_is_not_cut() {
    for left_out in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (s, mut h, id) = pattern_window(&dir, |s, id| {
            if left_out {
                let r = run(s, "job.send", json!({ "ids": [id] }));
                assert_eq!(r["state"], "done", "{r}");
            } else {
                run(s, "object.set_cut", json!({ "ids": [id], "cut": false }));
            }
        });
        {
            let st = s.lock().unwrap();
            let o = st
                .doc()
                .document
                .get(flatcraft_core::document::ObjectId(id))
                .unwrap();
            assert_eq!((o.cut_enabled, o.cut_alone), (left_out, left_out));
        }
        let page = page_of(&s, id);
        let v = view_around(&mut h, page);
        let shown = painted_numbers(&h, on_screen(&v, page));
        assert!(!shown.is_empty());
        let faded = on_the_mat(&h).gamma_multiply(0.6);
        assert!(
            shown.iter().all(|(_, _, c)| *c == faded),
            "left out {left_out}: {shown:?}"
        );
    }
}

#[test]
fn test_numbers_follow_the_live_page_while_a_side_is_dragged() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = pattern_window(&dir, |_, _| {});
    let before = page_of(&s, id);
    let tp = tp_of(&s, id);
    let v = view_around(&mut h, before);
    let from = grip(&v, before, 5);
    let to = from - egui::vec2(60.0 * v.px_per_mm, 0.0);
    hold_drag(&mut h, from, to);
    let (live_page, layout) = live(&mut h);
    assert_ne!(
        layout,
        flatcraft_engine::patterns::layout(&tp),
        "it repacks"
    );
    assert_numbers_at(&h, &v, &tp, &layout, live_page);
    release(&mut h, to);
}

#[test]
fn the_cut_view_shows_the_numbers_and_a_single_test_has_none() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = cut_with(&dir, |s| {
        s.execute("tools.test_patterns", json!({}), Origin::User)
            .unwrap();
    });
    h.run_plan();
    // In the dim text colour: the cut order's numbers are drawn in the
    // mat's contrast colour.
    let dim = on_the_mat(&h);
    let canvas_rect = app(&h).ui.cut.canvas_rect;
    let inner = canvas_rect.shrink(canvas::RULER + 1.0);
    let shown = painted_numbers(&h, inner);
    for n in ["1", "2", "3", "4", "5", "6"] {
        assert!(
            shown.iter().any(|(t, _, c)| t == n && *c == dim),
            "{n}: {shown:?}"
        );
    }
    // The simulation shows only what the knife does.
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::ShowSimulation]);
    h.run_plan();
    assert!(app(&h).ui.cut.sim_view);
    let shown = painted_numbers(&h, inner);
    assert!(!shown.iter().any(|(_, _, c)| *c == dim), "{shown:?}");
    // The peel test alone has nothing to tell apart.
    let dir = tempfile::tempdir().unwrap();
    let h = cut_with(&dir, |s| {
        s.execute(
            "tools.test_patterns",
            json!({ "preset": "peel_test" }),
            Origin::User,
        )
        .unwrap();
    });
    let dim = on_the_mat(&h);
    let canvas_rect = app(&h).ui.cut.canvas_rect;
    let inner = canvas_rect.shrink(canvas::RULER + 1.0);
    let shown = painted_numbers(&h, inner);
    assert!(!shown.iter().any(|(_, _, c)| *c == dim), "{shown:?}");
}

/// The dim ink of the numbers on the mat in use.
fn on_the_mat(h: &common::AppHarness) -> egui::Color32 {
    let a = app(h);
    let g = a.session.lock().unwrap();
    let dark = a.tokens.is_dark();
    let mat = if dark {
        g.prefs.mat_color_dark
    } else {
        g.prefs.mat_color_light
    };
    drop(g);
    canvas::mat_dim(mat)
}

/// The mat has a colour of its own whatever the theme is: the numbers read
/// on that.
#[test]
fn the_numbers_read_on_every_mat_in_both_themes() {
    let light = |c: u8| {
        let c = f64::from(c) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let bright = |c: [u8; 3]| 0.2126 * light(c[0]) + 0.7152 * light(c[1]) + 0.0722 * light(c[2]);
    for theme in [
        flatcraft_engine::prefs::Theme::Dark,
        flatcraft_engine::prefs::Theme::Light,
    ] {
        for mat in [
            [0xFF; 3],
            [0xE8, 0xEA, 0xEC],
            [0x80; 3],
            [0x0E, 0x35, 0x33],
            [0x10; 3],
        ] {
            let dir = tempfile::tempdir().unwrap();
            let h = cut_with(&dir, |s| {
                s.prefs.theme = theme;
                s.prefs.mat_color_light = mat;
                s.prefs.mat_color_dark = mat;
                s.execute("tools.test_patterns", json!({}), Origin::User)
                    .unwrap();
            });
            let inner = app(&h).ui.cut.canvas_rect.shrink(canvas::RULER + 1.0);
            let ink = canvas::mat_dim(mat);
            let shown = painted_numbers(&h, inner);
            assert!(shown.iter().any(|(_, _, c)| *c == ink), "{theme:?} {mat:?}");
            let (a, b) = (bright(mat), bright([ink.r(), ink.g(), ink.b()]));
            let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
            // On a mat in between even the strongest ink has no more.
            let least = if mat == [0x80; 3] { 4.0 } else { 4.5 };
            assert!(ratio >= least, "{theme:?} {mat:?}: {ratio}");
        }
    }
}
