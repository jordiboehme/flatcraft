//! The Settings window: pages, staged changes, Restore page defaults,
//! search and the theme preview, driven through egui_kittest.

mod common;
use common::RunPlan;

use common::{AppHarness, app, app_mut, harness_sized, harness_steps, session, to_layout};
use egui::accesskit::{Role, Toggled};
use egui::{Modifiers, Rect};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::rails::SidePanel;
use flatcraft::ui::settings_window::{self, CLOSE_NAME, Page, ROWS, SEARCH_NAME};
use flatcraft::ui::theme::Tokens;
use flatcraft_core::document::CutStrategy;
use flatcraft_engine::cutlog;
use flatcraft_engine::jobs::stored;
use flatcraft_engine::prefs::{JobsListLimit, PanelUser, Preferences, Theme};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::json;

fn harness(dir: &tempfile::TempDir, s: &SharedSession) -> AppHarness {
    harness_steps(dir, s.clone(), 8, |app| app)
}

fn open(h: &mut AppHarness, page: &str) {
    h.get_by_role_and_label(Role::Button, "Settings").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Tab, page).click();
    h.run_plan();
}

fn click(h: &mut AppHarness, label: &str) {
    h.get_by_label(label).click();
    h.run_plan();
}

fn disabled(h: &AppHarness, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

fn stored_prefs(dir: &tempfile::TempDir) -> Preferences {
    Preferences::load(dir.path())
}

fn is_open(h: &AppHarness) -> bool {
    app(h).ui.show_settings
}

/// The controls of every row of the window (every setting the old
/// Settings and Profiles window had, and the new ones), by row id. The
/// test fails when a row has no entry here, so a new setting needs one.
const REACHABLE: [(&str, &[&str]); 37] = [
    ("hidden_tips", &["Show hidden tips again"]),
    (
        "snap_distance_px",
        &["Snap distance", "Snap distance value"],
    ),
    ("auto_reload", &["Reload changed files automatically"]),
    (
        "developer",
        &[flatcraft::ui::manage_machines::DEVELOPER_SWITCH],
    ),
    ("theme", &["Theme: Dark", "Theme: Light", "Theme: System"]),
    ("mat_color_light", &["Mat colour, light theme"]),
    ("mat_color_dark", &["Mat colour, dark theme"]),
    (
        "show_material_colours",
        &["Fill each step's shapes with its material colour"],
    ),
    (
        "panel_objects",
        &[
            "Objects panel: Auto",
            "Objects panel: Open",
            "Objects panel: Collapsed",
        ],
    ),
    ("panel_settings", &["Object and Job panel: Auto"]),
    ("panel_cut", &["Plan panel: Auto"]),
    ("panel_machines", &["Machines panel: Auto"]),
    ("panel_jobs", &["Jobs panel: Auto"]),
    ("panel_journal", &["Details panel: Auto"]),
    ("panel_machine_list", &["Your machines panel: Auto"]),
    ("ribbon_pins", &["Reset pins"]),
    ("default_plotter", &["Default device"]),
    ("default_material", &["Default material"]),
    (
        "default_strategy",
        &[
            "Cut strategy: Quality",
            "Cut strategy: Fast",
            "Cut strategy: Outlines last",
        ],
    ),
    (
        "rotate_each",
        &["Turn and scale each object about its own centre"],
    ),
    ("machines", &[flatcraft::ui::manage_machines::SETTINGS_OPEN]),
    (
        "materials",
        &[flatcraft::ui::materials_window::text::SETTINGS_OPEN],
    ),
    ("keyboard_start", &[settings_window::KEYBOARD_START]),
    (
        "jobs_list",
        &[
            "Recent jobs: Last jobs",
            "Recent jobs: Last days",
            "Recent jobs count",
        ],
    ),
    ("offer_save", &[settings_window::OFFER_SAVE]),
    ("allow_agent_cuts", &["Allow agents to start jobs"]),
    (
        "mcp",
        &[
            "Copy the Claude Code command",
            "Copy the Claude Desktop config",
        ],
    ),
    ("shortcuts", &["Select all objects"]),
    ("calculations", &["3/4in + 1cm"]),
    (
        "plotter.knife",
        &["Silhouette Cameo 2", "Knife compensation"],
    ),
    ("plotter.corner_speed", &["Slow down at corners"]),
    ("plotter.blade_offset", &["Blade offset (mm)"]),
    // The HPGL rows show on an HPGL preset: its entry in the preset list
    // leads there.
    ("plotter.hpgl_form", &["File Output (HPGL)"]),
    ("plotter.hpgl_speed", &["File Output (HPGL)"]),
    ("plotter.units", &["Units per mm", "Save as user preset..."]),
    (
        "mat.origin",
        &["Mat name", "Grid origin x (mm)", "Mat colour (hex)"],
    ),
    (
        "mat.calibration",
        &[flatcraft::ui::profiles_window::CALIBRATION_LATER],
    ),
];

#[test]
fn every_setting_is_reachable() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "General");
    // Every row has its controls listed, and every listed id is a row.
    for r in ROWS {
        assert!(
            REACHABLE.iter().any(|(id, _)| *id == r.id),
            "row {} has no controls in REACHABLE",
            r.id
        );
    }
    for (id, names) in REACHABLE {
        let page = settings_window::row(id).page;
        h.get_by_role_and_label(Role::Tab, page.name()).click();
        h.run_plan();
        for name in names {
            assert!(
                h.query_by_label(name).is_some(),
                "{name} ({id}) is not on the {} page",
                page.name()
            );
        }
    }
    assert_eq!(REACHABLE.len(), ROWS.len());
}

#[test]
fn settings_has_no_materials_page() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "General");
    assert!(
        h.query_by_role_and_label(Role::Tab, "Materials").is_none(),
        "the materials live in their own window"
    );
    assert!(
        ROWS.iter().all(|r| !r.id.starts_with("material.")),
        "no material setting rows"
    );
    assert!(h.query_by_role_and_label(Role::Tab, "Plotters").is_some());
    assert!(h.query_by_role_and_label(Role::Tab, "Mats").is_some());
}

#[test]
fn cancel_discards_apply_keeps_and_ok_keeps_and_closes() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);

    // Cancel drops the change.
    open(&mut h, "General");
    click(&mut h, "Reload changed files automatically");
    click(&mut h, "Cancel");
    assert!(!is_open(&h));
    assert!(!s.lock().unwrap().prefs.auto_reload);
    assert!(!stored_prefs(&dir).auto_reload);
    // Opening again shows the stored value, not the dropped one.
    open(&mut h, "General");
    let node = h.get_by_label("Reload changed files automatically");
    assert_eq!(node.accesskit_node().toggled(), Some(Toggled::False));

    // Apply stores it and keeps the window open.
    assert!(disabled(&h, "Apply"));
    click(&mut h, "Reload changed files automatically");
    assert!(!disabled(&h, "Apply"));
    click(&mut h, "Apply");
    assert!(is_open(&h));
    assert!(stored_prefs(&dir).auto_reload);
    assert!(disabled(&h, "Apply"));

    // OK stores it and closes.
    h.get_by_role_and_label(Role::Tab, "Agents").click();
    h.run_plan();
    click(&mut h, "Allow agents to start jobs");
    click(&mut h, "OK");
    assert!(!is_open(&h));
    assert!(stored_prefs(&dir).allow_agent_cuts);
    assert!(stored_prefs(&dir).auto_reload);
    // The other preferences are kept.
    assert_eq!(
        stored_prefs(&dir).default_material,
        Preferences::default().default_material
    );
}

#[test]
fn the_close_button_and_escape_drop_the_changes() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    for how in ["x", "escape"] {
        open(&mut h, "Agents");
        click(&mut h, "Allow agents to start jobs");
        if how == "x" {
            click(&mut h, CLOSE_NAME);
        } else {
            h.key_press(egui::Key::Escape);
            h.run_plan();
        }
        assert!(!is_open(&h), "{how}");
        assert!(!s.lock().unwrap().prefs.allow_agent_cuts, "{how}");
    }
}

#[test]
fn restore_page_defaults_only_touches_that_page() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock()
        .unwrap()
        .update_prefs(|p| p.theme = Theme::Dark)
        .unwrap();
    let mut h = harness(&dir, &s);
    open(&mut h, "General");
    click(&mut h, "Reload changed files automatically");
    h.get_by_role_and_label(Role::Tab, "Jobs").click();
    h.run_plan();
    click(&mut h, "Cut strategy: Fast");
    h.get_by_role_and_label(Role::Tab, "Appearance").click();
    h.run_plan();
    assert!(!disabled(&h, "Restore page defaults"));
    click(&mut h, "Restore page defaults");
    assert!(disabled(&h, "Restore page defaults"));
    click(&mut h, "OK");
    let p = stored_prefs(&dir);
    assert_eq!(p.theme, Theme::System);
    // The staged edits of the other pages are kept.
    assert!(p.auto_reload);
    assert_eq!(p.default_strategy, CutStrategy::Fast);
    assert_eq!(p.default_material, Preferences::default().default_material);
}

#[test]
fn a_preset_page_has_no_page_defaults_and_apply_stores_the_other_pages() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "General");
    click(&mut h, "Reload changed files automatically");
    h.get_by_role_and_label(Role::Tab, "Plotters").click();
    h.run_plan();
    assert!(disabled(&h, "Restore page defaults"));
    // Apply stores the staged preferences; the preset keeps its own Save.
    click(&mut h, "Apply");
    assert!(stored_prefs(&dir).auto_reload);
    assert!(!dir.path().join("profiles").exists());
}

#[test]
fn ok_with_an_unsaved_preset_asks_first() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "General");
    click(&mut h, "Reload changed files automatically");
    h.get_by_role_and_label(Role::Tab, "Plotters").click();
    h.run_plan();
    click(&mut h, "Silhouette Cameo 2");
    click(&mut h, "Save as user preset...");
    h.get_by_label("Preset name").type_text(" X");
    h.run_plan();
    click(&mut h, "Create");
    let edit = &mut app_mut(&mut h).ui.profiles.plotter.as_mut().unwrap().edit;
    edit.scale_x = 1.5;
    h.run_plan();
    click(&mut h, "OK");
    assert!(is_open(&h));
    h.get_by_label("Discard your changes?");
    // Moving between the Plotters and the Mats page keeps the edit.
    h.get_by_role_and_label(Role::Tab, "Mats").click();
    h.run_plan();
    assert_eq!(
        app(&h).ui.profiles.plotter.as_ref().unwrap().edit.scale_x,
        1.5
    );
    click(&mut h, "Discard");
    assert!(!is_open(&h));
    // OK stored the staged preference after the question.
    assert!(stored_prefs(&dir).auto_reload);
}

#[test]
fn the_theme_previews_live_and_cancel_takes_it_back() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock()
        .unwrap()
        .update_prefs(|p| p.theme = Theme::Dark)
        .unwrap();
    let mut h = harness(&dir, &s);
    assert_eq!(app(&h).tokens, Tokens::dark());
    open(&mut h, "Appearance");
    click(&mut h, "Theme: Light");
    // Shown at once, not stored.
    assert_eq!(app(&h).tokens, Tokens::light());
    assert_eq!(stored_prefs(&dir).theme, Theme::Dark);
    assert_eq!(s.lock().unwrap().prefs.theme, Theme::Dark);
    click(&mut h, "Cancel");
    assert_eq!(app(&h).tokens, Tokens::dark());
    assert_eq!(stored_prefs(&dir).theme, Theme::Dark);
}

#[test]
fn search_finds_a_setting_by_a_word_from_its_card() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "General");
    // Cmd+F (Ctrl+F) puts the keyboard into the search field.
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::F);
    h.run_plan();
    h.get_by_label(SEARCH_NAME).type_text("Voltron");
    h.run_plan();
    // "Voltron" is only in the card of Each object.
    click(&mut h, "Each object (Jobs)");
    let st = &app(&h).ui.settings;
    assert_eq!(st.page, Page::Cutting);
    assert_eq!(st.highlight.map(|(id, _)| id), Some("rotate_each"));
    assert!(st.search.is_empty());
    h.get_by_label("Turn and scale each object about its own centre");

    // Enter takes the best result, also on a preset page.
    h.get_by_label(SEARCH_NAME).click();
    h.run_plan();
    h.get_by_label(SEARCH_NAME).type_text("resolution");
    h.run_plan();
    h.key_press(egui::Key::Enter);
    h.run_plan();
    let st = &app(&h).ui.settings;
    assert_eq!(st.page, Page::Plotters);
    assert_eq!(st.highlight.map(|(id, _)| id), Some("plotter.units"));
}

#[test]
fn search_unfolds_a_folded_section() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Agents");
    click(&mut h, "Agent jobs section");
    assert!(h.query_by_label("Allow agents to start jobs").is_none());
    h.get_by_label(SEARCH_NAME).click();
    h.run_plan();
    h.get_by_label(SEARCH_NAME).type_text("trust");
    h.run_plan();
    click(&mut h, "Agent jobs (Agents)");
    h.get_by_label("Allow agents to start jobs");
}

#[test]
fn applied_panels_and_each_object_take_effect_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Panels");
    click(&mut h, "Objects panel: Collapsed");
    h.get_by_role_and_label(Role::Tab, "Jobs").click();
    h.run_plan();
    click(&mut h, "Turn and scale each object about its own centre");
    click(&mut h, "OK");
    let a = app(&h);
    assert_eq!(
        a.ui.prepare.panels.user(SidePanel::Objects),
        PanelUser::Collapsed
    );
    assert!(a.ui.prepare.fields.each);
    let p = stored_prefs(&dir);
    assert_eq!(p.panel_objects, PanelUser::Collapsed);
    assert!(p.rotate_each);
    // The ribbon pins reset to the defaults of a new install.
    s.lock()
        .unwrap()
        .update_prefs(|p| p.ribbon_pins.clear())
        .unwrap();
    open(&mut h, "Panels");
    click(&mut h, "Reset pins");
    click(&mut h, "OK");
    assert_eq!(
        stored_prefs(&dir).ribbon_pins,
        flatcraft_engine::prefs::default_ribbon_pins()
    );
}

#[test]
fn the_default_strategy_starts_new_documents_and_the_panel_shows_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Jobs");
    click(&mut h, "Cut strategy: Outlines last");
    click(&mut h, "OK");
    assert_eq!(
        stored_prefs(&dir).default_strategy,
        CutStrategy::OutlinesLast
    );
    s.lock()
        .unwrap()
        .execute("document.new", json!({}), Origin::User)
        .unwrap();
    assert_eq!(
        s.lock().unwrap().doc().document.job.primary().strategy,
        CutStrategy::OutlinesLast
    );
    to_layout(&mut h);
    // The job line shows the strategy of the document.
    h.get_by_label_contains("· Outlines last");
}

#[test]
fn the_window_fits_at_900_by_600() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_sized(&dir, s.clone(), [900.0, 600.0], 8, |app| app);
    h.get_by_role_and_label(Role::Button, "Settings").click();
    h.run_plan();
    let window: Rect = h
        .ctx
        .memory(|m| m.area_rect(egui::Id::unique("flatcraft-settings")))
        .expect("the Settings window is drawn");
    let screen = h.ctx.content_rect();
    assert!(screen.contains_rect(window), "{window:?} in {screen:?}");
    for page in Page::ALL {
        h.get_by_role_and_label(Role::Tab, page.name()).click();
        h.run_plan();
        let mut names: Vec<&str> = vec![
            CLOSE_NAME,
            SEARCH_NAME,
            "Restore page defaults",
            "Cancel",
            "Apply",
            "OK",
        ];
        names.extend(Page::ALL.iter().map(|p| p.name()));
        for name in names {
            let node = h
                .query_by_role_and_label(Role::Tab, name)
                .or_else(|| h.query_by_label(name))
                .unwrap_or_else(|| panic!("{name} missing on {}", page.name()));
            let r = node.rect();
            assert!(
                window.contains_rect(r),
                "{name} at {r:?} is outside the window {window:?} on {}",
                page.name()
            );
        }
        // Nothing of the page runs past the window's right edge: pages
        // scroll down, never sideways. Only what the window paints: the
        // Machines rail behind it, at the window's right edge, is not the
        // page.
        let shapes = common::painted_in(&h, window.expand(1.0));
        assert!(shapes.len() > 20, "the page paints: {}", shapes.len());
        for shape in shapes {
            let r = shape.visual_bounding_rect();
            let inside = r.is_finite()
                && r.min.x >= window.left()
                && r.min.x < window.right()
                && r.min.y >= window.top()
                && r.max.y <= window.bottom();
            if inside {
                assert!(
                    r.max.x <= window.right() + 1.0,
                    "a shape at {r:?} runs past the window {window:?} on {}",
                    page.name()
                );
            }
        }
    }
}

#[test]
fn opening_settings_never_changes_a_stored_value() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    // Stored values other than the defaults, as a person left them.
    s.lock()
        .unwrap()
        .update_prefs(|p| {
            p.rotate_each = true;
            p.default_strategy = CutStrategy::Fast;
            p.auto_reload = true;
        })
        .unwrap();
    let file = dir.path().join("preferences.toml");
    let before = std::fs::read(&file).unwrap();
    let mut h = harness(&dir, &s);
    for page in ["Jobs", "General", "Panels"] {
        open(&mut h, page);
        let st = &app(&h).ui.settings;
        assert!(!st.dirty(), "{page}");
        assert!(disabled(&h, "Apply"), "{page}");
        click(&mut h, "OK");
        assert!(!is_open(&h), "{page}");
        assert_eq!(std::fs::read(&file).unwrap(), before, "{page}");
    }
}

#[test]
fn cancel_with_unsaved_preset_edits_keeps_everything_until_discard() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "General");
    click(&mut h, "Reload changed files automatically");
    h.get_by_role_and_label(Role::Tab, "Plotters").click();
    h.run_plan();
    click(&mut h, "Silhouette Cameo 2");
    click(&mut h, "Save as user preset...");
    h.get_by_label("Preset name").type_text(" X");
    h.run_plan();
    click(&mut h, "Create");
    app_mut(&mut h)
        .ui
        .profiles
        .plotter
        .as_mut()
        .unwrap()
        .edit
        .scale_x = 1.5;
    h.run_plan();
    for how in ["cancel", "escape"] {
        click(&mut h, "Cancel");
        h.get_by_label("Discard your changes?");
        // The staged preference waits for the answer.
        assert!(app(&h).ui.settings.dirty(), "{how}");
        if how == "cancel" {
            click(&mut h, "Keep editing");
        } else {
            // Escape on the question means Keep editing.
            h.key_press(egui::Key::Escape);
            h.run_plan();
        }
        assert!(is_open(&h), "{how}");
        assert!(h.query_by_label("Discard your changes?").is_none(), "{how}");
        assert!(app(&h).ui.settings.dirty(), "{how}");
        assert_eq!(
            app(&h).ui.profiles.plotter.as_ref().unwrap().edit.scale_x,
            1.5
        );
    }
    // Discard after Cancel drops both.
    click(&mut h, "Cancel");
    click(&mut h, "Discard");
    assert!(!is_open(&h));
    assert!(!stored_prefs(&dir).auto_reload);
}

#[test]
fn command_f_alone_gives_the_search_field_the_keyboard() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "General");
    // Without Cmd+F, typed text goes nowhere.
    h.event(egui::Event::Text("theme".into()));
    h.run_plan();
    assert!(app(&h).ui.settings.search.is_empty());
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::F);
    h.run_plan();
    // Raw key events, not aimed at any widget.
    h.event(egui::Event::Text("theme".into()));
    h.run_plan();
    assert_eq!(app(&h).ui.settings.search, "theme");
    h.get_by_label("Theme (Appearance)");
}

#[test]
fn search_scrolls_to_the_calibration_note() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_sized(&dir, s.clone(), [900.0, 600.0], 8, |app| app);
    h.get_by_role_and_label(Role::Button, "Settings").click();
    h.run_plan();
    let window: Rect = h
        .ctx
        .memory(|m| m.area_rect(egui::Id::unique("flatcraft-settings")))
        .unwrap();
    h.get_by_label(SEARCH_NAME).click();
    h.run_plan();
    h.get_by_label(SEARCH_NAME).type_text("wizard");
    h.run_plan();
    click(&mut h, "Calibration (Mats)");
    assert_eq!(app(&h).ui.settings.page, Page::Mats);
    let note = h
        .get_by_label(flatcraft::ui::profiles_window::CALIBRATION_LATER)
        .rect();
    // Far below the mat form at this size: in view only after the scroll.
    assert!(window.contains_rect(note), "{note:?} not in {window:?}");
    let t = app(&h).tokens;
    let outlined = common::painted(&h).iter().any(|shape| match shape {
        egui::Shape::Rect(r) => r.stroke.color == t.accent_layout && r.rect.contains_rect(note),
        _ => false,
    });
    assert!(outlined, "the calibration note is not highlighted");
}

#[test]
fn the_panel_choices_are_explained_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Panels");
    assert_eq!(
        h.query_all_by_label(settings_window::PANELS_HELP).count(),
        1
    );
    assert!(h.query_by_label_contains("Stays open at every").is_none());
}

/// The Keyboard page lists the drag modifiers from the same table as the
/// Help sheet, with this system's key names.
#[test]
fn the_keyboard_page_lists_the_drag_modifiers() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Shortcuts");
    let (option, cmd) = if cfg!(target_os = "macos") {
        ("Option+drag", "Cmd+drag")
    } else {
        ("Alt+drag", "Ctrl+drag")
    };
    // Option (Alt) scales from the centre, starts a lasso and draws a
    // shape from its centre.
    assert_eq!(h.get_all_by_label(option).count(), 3);
    // Cmd (Ctrl) rotates on a corner; Control (Ctrl) suspends snapping.
    if cfg!(target_os = "macos") {
        assert_eq!(h.get_all_by_label(cmd).count(), 1);
        assert_eq!(h.get_all_by_label("Control+drag").count(), 1);
    } else {
        assert_eq!(h.get_all_by_label(cmd).count(), 2);
    }
    h.get_by_label("While moving, resizing or drawing a shape or a frame: hold to place freely, without snapping");
    h.get_by_label("Start a drag on the empty mat: draw a lasso, it selects all it touches");
    h.get_by_label("While dragging a corner handle: rotate instead of resize");
    h.get_by_label("Drag just outside a corner of the selection: rotate it");
    h.get_by_label("While rotating: turn in 15 degree steps");
}

#[test]
fn a_hidden_tip_stays_hidden_until_settings_shows_it_again() {
    use flatcraft::ui::inspector::blocks::{HIDE_TIP, HIDE_TIP_CARD};
    use flatcraft::ui::materials::{TEST_CUT_TIP, TEST_CUT_TITLE, test_cut_fold_id, test_cut_line};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    // The card shows only with something on the mat.
    common::import_square(&s);
    s.lock()
        .unwrap()
        .execute("object.select", json!({ "ids": [] }), Origin::User)
        .unwrap();
    let material = s
        .lock()
        .unwrap()
        .doc()
        .document
        .job
        .primary()
        .material_id
        .clone();
    let mut h = harness(&dir, &s);
    to_layout(&mut h);
    // Nothing hidden: the button is dimmed and says why.
    open(&mut h, "General");
    assert!(disabled(&h, settings_window::SHOW_TIPS));
    h.get_by_label(settings_window::SHOW_TIPS).hover();
    h.run_plan();
    assert!(h.query_by_label(settings_window::NO_HIDDEN_TIPS).is_some());
    h.get_by_label("No tips are hidden.");
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    click(&mut h, "OK");
    // The X of the test cut tip, with its card, in the Plan panel.
    common::app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Prepare;
    h.run_plan();
    h.get_by_label(TEST_CUT_TITLE);
    // A target big enough to hit, even with a small icon.
    let x = h.get_by_role_and_label(Role::Button, HIDE_TIP).rect();
    let min = flatcraft::ui::inspector::blocks::HIDE_TIP_TARGET;
    assert!(x.width() >= min && x.height() >= min, "{x:?}");
    h.get_by_label(HIDE_TIP).hover();
    h.run_plan();
    assert!(h.query_by_label(HIDE_TIP_CARD).is_some());
    // The first X folds the card to one line, for this material.
    h.get_by_role_and_label(Role::Button, HIDE_TIP).click();
    h.run_plan();
    assert!(h.query_by_label(TEST_CUT_TITLE).is_none());
    let ctx = h.ctx.clone();
    let name = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx)
        .material
        .unwrap()
        .name;
    h.get_by_label(&test_cut_line(&name));
    assert!(
        stored_prefs(&dir)
            .hidden_tips
            .contains(&test_cut_fold_id(&material))
    );
    assert!(!stored_prefs(&dir).hidden_tips.contains(TEST_CUT_TIP));
    // Once per material: another one shows the whole card again.
    s.lock()
        .unwrap()
        .execute(
            "job.set_material",
            json!({ "id": "kraft-paper" }),
            Origin::User,
        )
        .unwrap();
    h.run_plan();
    h.get_by_label(TEST_CUT_TITLE);
    // Its X folds it, the line's X hides the tip for good.
    h.get_by_role_and_label(Role::Button, HIDE_TIP).click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, HIDE_TIP).click();
    h.run_plan();
    assert!(h.query_by_label(TEST_CUT_TITLE).is_none());
    assert!(h.query_by_label(HIDE_TIP).is_none());
    assert!(stored_prefs(&dir).hidden_tips.contains(TEST_CUT_TIP));
    // Hidden for every material, not only this one.
    s.lock()
        .unwrap()
        .execute(
            "job.set_material",
            json!({ "id": "adhesive-vinyl-permanent" }),
            Origin::User,
        )
        .unwrap();
    h.run_plan();
    assert!(h.query_by_label(TEST_CUT_TITLE).is_none());
    // And after a restart.
    drop(h);
    let mut h = harness(&dir, &s);
    common::app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Prepare;
    h.run_plan();
    assert!(h.query_by_label(TEST_CUT_TITLE).is_none());
    // An id of a tip that no longer exists counts for nothing.
    s.lock()
        .unwrap()
        .update_prefs(|p| {
            p.hidden_tips.insert("gone.tip".into());
        })
        .unwrap();
    // Settings shows it again: one hidden, the button clears, OK stores.
    open(&mut h, "General");
    h.get_by_label("1 tip is hidden.");
    assert!(!disabled(&h, settings_window::SHOW_TIPS));
    h.get_by_role_and_label(Role::Button, settings_window::SHOW_TIPS)
        .click();
    h.run_plan();
    h.get_by_label("No tips are hidden.");
    assert!(disabled(&h, settings_window::SHOW_TIPS));
    click(&mut h, "OK");
    assert!(stored_prefs(&dir).hidden_tips.is_empty());
    h.get_by_label(TEST_CUT_TITLE);
    for text in [
        HIDE_TIP_CARD,
        settings_window::NO_HIDDEN_TIPS,
        settings_window::SHOW_TIPS,
    ] {
        assert!(!text.contains('\u{2014}'), "{text}");
    }
}

#[test]
fn restore_defaults_on_general_says_it_shows_hidden_tips_again() {
    assert!(settings_window::RESTORE_GENERAL.contains("hidden tips"));
    assert!(!settings_window::RESTORE.contains("tips"));
    for t in [settings_window::RESTORE, settings_window::RESTORE_GENERAL] {
        assert!(!t.contains('\u{2014}'));
    }
}

#[test]
fn settings_mat_colours_restore_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock()
        .unwrap()
        .update_prefs(|p| {
            p.mat_color_light = [0xF0, 0xE0, 0xD0];
            p.mat_color_dark = [0x10, 0x20, 0x30];
        })
        .unwrap();
    let mut h = harness(&dir, &s);
    open(&mut h, "Appearance");
    assert!(h.query_by_label("Mat colour, light theme").is_some());
    assert!(h.query_by_label("Mat colour, dark theme").is_some());
    assert!(!disabled(&h, "Restore page defaults"));
    click(&mut h, "Restore page defaults");
    click(&mut h, "OK");
    let p = stored_prefs(&dir);
    assert_eq!(p.mat_color_light, [0xFF, 0xFF, 0xFF]);
    assert_eq!(p.mat_color_dark, [0xE8, 0xE9, 0xEB]);
}

/// The mat colour and the rest of the window switch theme in the same
/// frame: the staged theme is applied at the start of the next frame, before
/// the snapshot, so the canvas never shows the old mat on the new panels.
#[test]
fn the_mat_colour_switches_with_the_theme_in_one_frame() {
    use egui::{Color32, Shape};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock()
        .unwrap()
        .update_prefs(|p| p.theme = Theme::Dark)
        .unwrap();
    let mut h = harness(&dir, &s);
    to_layout(&mut h);
    // Whether a rect of colour `c` covers the middle of the mat (the window's
    // own background is wider than the mat and does not count).
    let has_mat = |h: &mut AppHarness, c: [u8; 3]| {
        let c = Color32::from_rgb(c[0], c[1], c[2]);
        let at = app(h)
            .ui
            .prepare
            .view
            .mm_to_screen(kurbo::Point::new(150.0, 150.0));
        common::painted(h)
            .iter()
            .any(|s| matches!(s, Shape::Rect(r) if r.fill == c && r.rect.contains(at) && r.rect.width() < 1000.0))
    };
    let (light, dark) = (
        flatcraft_device::DEFAULT_MAT_COLOR_LIGHT,
        flatcraft_device::DEFAULT_MAT_COLOR_DARK,
    );
    assert!(has_mat(&mut h, dark));
    open(&mut h, "Appearance");
    for (click, now_dark) in [("Theme: Light", false), ("Theme: Dark", true)] {
        h.get_by_label(click).click();
        // Every frame the canvas has the mat of the theme the panels have.
        for _ in 0..4 {
            h.step();
            let (mine, other) = if app(&h).tokens.is_dark() {
                (dark, light)
            } else {
                (light, dark)
            };
            assert!(has_mat(&mut h, mine), "the mat is not {mine:?}");
            assert!(!has_mat(&mut h, other), "the mat shows {other:?}");
        }
        assert_eq!(app(&h).tokens.is_dark(), now_dark);
    }
}

#[test]
fn the_keyboard_start_preference_is_off_by_default() {
    let dir = tempfile::tempdir().unwrap();
    assert!(!Preferences::default().keyboard_start);
    assert!(!Preferences::load(dir.path()).keyboard_start);
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Jobs");
    let node = h.get_by_label(settings_window::KEYBOARD_START);
    assert_eq!(node.accesskit_node().toggled(), Some(Toggled::False));
    // Its card says what it does and that off means only a click starts.
    let card = settings_window::row("keyboard_start").card.text();
    assert!(card.contains("Tab"), "{card}");
    assert!(card.contains("only a click"), "{card}");
    // On, OK stores it.
    click(&mut h, settings_window::KEYBOARD_START);
    click(&mut h, "OK");
    assert!(stored_prefs(&dir).keyboard_start);
    assert!(s.lock().unwrap().prefs.keyboard_start);
}

#[test]
fn the_snap_distance_is_a_setting_and_takes_effect_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Jobs");
    // The ribbon turns Snap on while Settings is open: it writes the
    // switch the way its action does.
    assert!(!s.lock().unwrap().prefs.snap.on);
    s.lock()
        .unwrap()
        .update_prefs(|p| p.snap.on = true)
        .unwrap();
    assert!(stored_prefs(&dir).snap.on);
    app_mut(&mut h)
        .ui
        .settings
        .draft
        .as_mut()
        .unwrap()
        .snap
        .distance_px = 12.0;
    h.run_plan();
    click(&mut h, "OK");
    assert_eq!(stored_prefs(&dir).snap.distance_px, 12.0);
    assert_eq!(app(&h).ui.prepare.snapping.distance_px, 12.0);
    // The master switch, written by the ribbon meanwhile, is kept.
    assert!(stored_prefs(&dir).snap.on);
    assert!(app(&h).ui.prepare.snapping.on);
}

#[test]
fn search_finds_the_snap_distance() {
    let hits = flatcraft::ui::settings_window::search("snap");
    assert_eq!(hits.first().map(|r| r.id), Some("snap_distance_px"));
}

#[test]
fn cancel_drops_a_snap_distance_and_a_typed_one_out_of_range_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Jobs");
    app_mut(&mut h)
        .ui
        .settings
        .draft
        .as_mut()
        .unwrap()
        .snap
        .distance_px = 12.0;
    h.run_plan();
    click(&mut h, "Cancel");
    assert_eq!(stored_prefs(&dir).snap.distance_px, 8.0);
    assert_eq!(s.lock().unwrap().prefs.snap.distance_px, 8.0);
    assert_eq!(app(&h).ui.prepare.snapping.distance_px, 8.0);

    // A value outside 2..=20 typed into the field is refused.
    open(&mut h, "Jobs");
    h.get_by_label("Snap distance value").click();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.run_plan();
    h.get_by_label("Snap distance value").type_text("99");
    h.key_press(egui::Key::Enter);
    h.run_plan();
    let draft = app(&h).ui.settings.draft.as_ref().unwrap().snap.distance_px;
    assert_eq!(draft, 8.0);
}

#[test]
fn restoring_the_cutting_page_resets_only_the_snap_distance() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock()
        .unwrap()
        .update_prefs(|p| {
            p.snap.on = true;
            p.snap.targets.grid = !p.snap.targets.grid;
            p.snap.distance_px = 15.0;
        })
        .unwrap();
    let kept = s.lock().unwrap().prefs.snap;
    let mut h = harness(&dir, &s);
    open(&mut h, "Jobs");
    click(&mut h, "Restore page defaults");
    let d = app(&h).ui.settings.draft.as_ref().unwrap().snap;
    assert_eq!(d.distance_px, 8.0);
    assert_eq!(d.on, kept.on);
    assert_eq!(d.targets, kept.targets);
}

/// The HPGL rows of a plotter preset are in the Settings search.
#[test]
fn search_finds_the_hpgl_rows() {
    for (query, id) in [
        ("HPGL form", "plotter.hpgl_form"),
        ("Send speed (VS)", "plotter.hpgl_speed"),
    ] {
        let hits = settings_window::search(query);
        assert_eq!(hits.first().map(|r| r.id), Some(id), "{query}");
        assert_eq!(hits[0].page, Page::Plotters);
    }
}

#[test]
fn the_recent_jobs_choice_is_stored_on_ok() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Jobs");
    click(&mut h, "Recent jobs: Last days");
    h.get_by_label("Recent jobs count").click();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.run_plan();
    h.get_by_label("Recent jobs count").type_text("14");
    h.key_press(egui::Key::Enter);
    h.run_plan();
    click(&mut h, "OK");
    assert_eq!(stored_prefs(&dir).jobs_list, JobsListLimit::Days(14));
    assert_eq!(s.lock().unwrap().prefs.jobs_list, JobsListLimit::Days(14));
}

/// Logs a cut for each of `ids`, oldest first, with a stand-in for its data.
fn recent_jobs(dir: &tempfile::TempDir, ids: &[&str]) {
    let folder = dir.path().join(stored::DIR);
    std::fs::create_dir_all(&folder).unwrap();
    for (i, id) in ids.iter().enumerate() {
        let entry = serde_json::from_value(json!({
            "id": id, "date": format!("2026-12-20T1{i}:00:00Z"), "document": "Fox",
            "plotter_id": "silhouette-cameo-2", "plotter": "Cameo 2",
            "material_id": "vinyl", "material": "Vinyl", "mat_id": "m", "mat": "Mat",
            "speed": 5, "force": 10, "passes": 1, "strategy": "quality",
            "size": { "bytes": 1, "toolpaths": 1, "cut_mm": 1.0, "travel_mm": 1.0 },
            "target": { "kind": "usb" }, "end": { "state": "done" },
        }))
        .unwrap();
        cutlog::append(dir.path(), &entry).unwrap();
        std::fs::write(folder.join(format!("{id}.fcjob")), b"data").unwrap();
    }
}

/// Waits at most ten seconds until the data of exactly `ids` is left.
fn wait_left(dir: &tempfile::TempDir, ids: &[&str]) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let mut left: Vec<String> = std::fs::read_dir(dir.path().join(stored::DIR))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        let want: Vec<String> = ids.iter().map(|id| format!("{id}.fcjob")).collect();
        if left == want {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "{left:?}");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

#[test]
fn a_smaller_recent_list_lets_the_older_data_go() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    // After the start, so only Settings can have cleaned up. The start's
    // own sweep keeps all of them either way: the list shows seven.
    recent_jobs(&dir, &["a", "b", "c"]);
    let type_two = |h: &mut AppHarness| {
        open(h, "Jobs");
        h.get_by_label("Recent jobs count").click();
        h.run_plan();
        h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
        h.run_plan();
        h.get_by_label("Recent jobs count").type_text("2");
        h.key_press(egui::Key::Enter);
        h.run_plan();
    };
    type_two(&mut h);
    click(&mut h, "Cancel");
    assert_eq!(stored_prefs(&dir).jobs_list, JobsListLimit::Last(7));
    wait_left(&dir, &["a", "b", "c"]);
    type_two(&mut h);
    click(&mut h, "OK");
    assert_eq!(stored_prefs(&dir).jobs_list, JobsListLimit::Last(2));
    wait_left(&dir, &["b", "c"]);
}

#[test]
fn a_start_lets_go_of_data_recent_no_longer_shows() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    recent_jobs(&dir, &["a", "b", "c"]);
    s.lock()
        .unwrap()
        .update_prefs(|p| p.jobs_list = JobsListLimit::Last(1))
        .unwrap();
    let _h = harness(&dir, &s);
    wait_left(&dir, &["c"]);
}

#[test]
fn the_save_offer_row_follows_the_recent_jobs_row() {
    let at = |id: &str| ROWS.iter().position(|r| r.id == id).unwrap();
    assert_eq!(at("offer_save"), at("jobs_list") + 1);
}

/// The setting changed its name, not its key: what people stored keeps
/// counting. The card of Recent in Jobs says where it is.
#[test]
fn the_recent_jobs_setting_keeps_its_key() {
    assert!(settings_window::has_pref("jobs_list"));
    let row = settings_window::row("jobs_list");
    assert_eq!((row.section, row.label), ("Jobs", "Recent jobs"));
    assert_eq!(row.card.text(), settings_window::JOBS_LIST_CARD);
    // The group on the page is named like the page, so the path names it
    // once.
    assert_eq!(row.page.name(), row.section);
    let path = format!("Settings > {} > {}", row.page.name(), row.label);
    let card = flatcraft::ui::jobs::panel::RECENT_CARD;
    assert!(card.contains(&path), "{card} names {path}");
    let hits = settings_window::search("recent jobs");
    assert_eq!(hits.first().map(|r| r.id), Some("jobs_list"));
}

/// The setting also says for how many jobs FlatCraft keeps a file to run
/// them again, what is in it and who never gets it, that it goes when the
/// job is too old for the list and that a bigger number brings none back;
/// and what the journal and a debug report have anyway.
#[test]
fn the_recent_jobs_card_says_what_is_kept_and_where() {
    let card = settings_window::JOBS_LIST_CARD;
    let mut wrong = Vec::new();
    for fact in [
        "Recent",
        "a file on this computer with the data to run it again",
        "the lines",
        "a picture",
        "the settings of the job and the plotter",
        "where your project file is",
        "names and notes",
        "gives this file to no agent and puts it in no debug report",
        "its file is deleted for good",
        "smaller number deletes",
        "bigger one helps only from now on",
        "The journal keeps every job either way, with its name, its settings, its picture and where its project file is",
        "A debug report has the newest jobs of the journal",
    ] {
        if !card.contains(fact) {
            wrong.push(fact);
        }
    }
    assert!(wrong.is_empty(), "{wrong:?} is not in {card:?}");
    // The journal names the design to agents and in a debug report.
    assert!(!card.contains("never leaves"), "{card}");
    assert!(!card.contains('\u{2014}'), "{card}");
}

/// What the card says about the journal: a job too old for the list loses
/// only its file.
#[test]
fn a_job_too_old_for_the_list_keeps_its_line_and_picture() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    recent_jobs(&dir, &["a", "b", "c"]);
    let pictures = dir.path().join(cutlog::THUMBNAIL_DIR);
    std::fs::create_dir_all(&pictures).unwrap();
    for id in ["a", "b", "c"] {
        std::fs::write(pictures.join(format!("{id}.png")), b"picture").unwrap();
    }
    s.lock()
        .unwrap()
        .update_prefs(|p| p.jobs_list = JobsListLimit::Last(1))
        .unwrap();
    let _h = harness(&dir, &s);
    wait_left(&dir, &["c"]);
    let log = cutlog::read(dir.path());
    let kept: Vec<(&str, &str)> = log
        .entries
        .iter()
        .map(|e| (e.id.as_str(), e.document.as_str()))
        .collect();
    assert_eq!(kept, [("a", "Fox"), ("b", "Fox"), ("c", "Fox")]);
    for id in ["a", "b", "c"] {
        assert!(pictures.join(format!("{id}.png")).exists(), "{id}");
    }
}

/// The count beside "Recent jobs" names its unit, dimmed: "jobs" or
/// "days", as the choice says.
#[test]
fn the_recent_jobs_count_names_its_unit() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Jobs");
    let field = h.get_by_label("Recent jobs count").rect();
    let unit = |h: &AppHarness, word: &str| {
        h.query_all_by_label(word)
            .map(|n| n.rect())
            .find(|r| r.left() >= field.right() && (r.center().y - field.center().y).abs() < 2.0)
    };
    assert!(unit(&h, "jobs").is_some(), "jobs after the count");
    assert!(unit(&h, "days").is_none());
    let dim = app(&h).tokens.text_dim;
    assert!(
        common::painted(&h).into_iter().any(|s| matches!(
            s,
            egui::Shape::Text(t) if t.galley.text() == "jobs"
                && t.galley.job.sections.iter().all(|x| x.format.color == dim)
        )),
        "dimmed"
    );
    click(&mut h, "Recent jobs: Last days");
    assert!(unit(&h, "days").is_some(), "days after the count");
    assert!(unit(&h, "jobs").is_none());
}

#[test]
fn the_side_panel_choices_are_on_the_panels_page() {
    use flatcraft::ui::settings_window::Page;
    assert_eq!(Page::Panels.name(), "Panels");
    assert!(Page::ALL.iter().all(|p| p.name() != "Layout"));
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Panels");
    assert!(h.query_all_by_label_contains("Objects panel").count() > 0);
    assert!(h.query_all_by_label_contains("Plan panel").count() > 0);
    let card = settings_window::row("panel_objects").card.text();
    assert!(card.contains("left of Layout"), "{card}");
}

#[test]
fn searching_layout_finds_the_panel_rows() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "General");
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::F);
    h.run_plan();
    h.get_by_label(SEARCH_NAME).type_text("layout");
    h.run_plan();
    for row in [
        "Objects panel (Panels)",
        "Object and Job panel (Panels)",
        "Plan panel (Panels)",
        "Machines panel (Panels)",
        "Jobs panel (Panels)",
    ] {
        h.get_by_label(row);
    }
}

/// The settings that changed their names are still found by the old ones.
#[test]
fn the_old_words_still_find_the_renamed_settings() {
    let ids = |q: &str| -> Vec<&str> { settings_window::search(q).iter().map(|r| r.id).collect() };
    assert_eq!(ids("agent cuts").first(), Some(&"allow_agent_cuts"));
    assert_eq!(ids("agent jobs").first(), Some(&"allow_agent_cuts"));
    // "Cutting" was the name of the page: each of its rows shows.
    let cutting = ids("cutting");
    for r in ROWS
        .iter()
        .filter(|r| r.page == settings_window::Page::Cutting)
    {
        assert!(cutting.contains(&r.id), "{} not found", r.id);
    }
    assert!(cutting.contains(&"allow_agent_cuts"));
    assert!(ids("cut and job panel").contains(&"panel_settings"));
    assert!(ids("cut panel").contains(&"panel_cut"));
}

/// Only the words on the screen changed: what a 0.3.0 file holds keeps
/// its meaning, and the lines and the pins keep their keys.
#[test]
fn a_renamed_label_keeps_its_saved_key() {
    use flatcraft_core::line_style::LineStyle;
    use flatcraft_engine::prefs::PanelUser;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("preferences.toml"),
        r#"
allow_agent_cuts = true
panel_settings = "collapsed"
panel_cut = "open"
ribbon_pins = ["zoom.fit", "panel.settings"]

[panel_sections]
"object.cut" = false
"#,
    )
    .unwrap();
    let p = Preferences::load(dir.path());
    assert!(p.allow_agent_cuts);
    assert_eq!(p.panel_settings, PanelUser::Collapsed);
    assert_eq!(p.panel_cut, PanelUser::Open);
    assert_eq!(p.ribbon_pins, ["zoom.fit", "panel.settings"]);
    assert_eq!(p.panel_sections.get("object.cut"), Some(&false));
    for id in ["allow_agent_cuts", "panel_settings", "panel_cut"] {
        assert!(settings_window::has_pref(id), "{id}");
    }
    // The section of the lines folds under the id it always had.
    use flatcraft::ui::inspector::object;
    assert_eq!((object::CUT, "Lines"), object::SECTIONS[0]);
    assert_eq!(object::CUT, "object.cut");
    // A solid line is "cut" in a project file.
    let solid: LineStyle = serde_json::from_str(r#"{"kind":"cut"}"#).unwrap();
    assert_eq!((solid.key(), solid.name()), ("cut", "Solid"));
    assert_eq!(
        serde_json::to_value(LineStyle::Cut).unwrap(),
        serde_json::to_value(solid).unwrap()
    );
}
