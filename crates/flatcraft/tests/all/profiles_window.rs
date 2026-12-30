//! The tabs Presets and Mats of Machines, and the preferences of the
//! Settings window that came from the old App tab, driven through
//! egui_kittest.

use crate::common;
use common::RunPlan;

use common::preset_page::{ask_save_as, button, unfold, value};
use common::{AppHarness, app, app_mut, harness_steps, painted, session};
use egui::accesskit::{Role, Toggled};
use egui::{Color32, Modifiers, Shape};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft_device::ProfileStore;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::json;

/// The app, with room for the window's grids to settle.
fn harness(dir: &tempfile::TempDir, s: &SharedSession) -> AppHarness {
    harness_steps(dir, s.clone(), 8, |app| app)
}

/// An own export preset "Cut file": a built-in one shows no values.
fn own_export(dir: &tempfile::TempDir) {
    let plotters = dir.path().join("profiles/plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("user-cut-file.toml"),
        "id = \"user-cut-file\"\nname = \"Cut file\"\ninherits = \"cricut-design-space-svg\"\n",
    )
    .unwrap();
}

/// Goes to Machines and opens a tab there: "Plotters" is Presets. Every
/// group and the whole list are open.
fn to_tab(h: &mut AppHarness, tab: &str) {
    unfold(h);
    let ctx = h.ctx.clone();
    let go = flatcraft::ui::Action::SetWorkspace(flatcraft::ui::Workspace::Machines);
    app_mut(h).apply(&ctx, vec![go]);
    h.run_plan();
    let tab = if tab == "Plotters" { "Presets" } else { tab };
    h.get_by_role_and_label(Role::Tab, tab).click();
    h.run_plan();
}

/// Opens "Plotters" and "Mats" in Machines, any other page in Settings.
fn open(h: &mut AppHarness, tab: &str) {
    if matches!(tab, "Plotters" | "Mats") {
        return to_tab(h, tab);
    }
    h.get_by_role_and_label(Role::Button, "Settings").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Tab, tab).click();
    h.run_plan();
}

/// Shows another tab of Machines, or another page of the open window.
fn page(h: &mut AppHarness, name: &str) {
    open(h, name);
}

/// The control `label`. The machine list says the preset of a machine
/// too, as plain text: then the button is meant.
fn control<'a>(h: &'a AppHarness, label: &'a str) -> egui_kittest::Node<'a> {
    if h.query_all_by_label(label).count() > 1 {
        if app(h).ui.workspace == Workspace::Machines {
            return button(h, label).expect("one in the main view");
        }
        return h.get_by_role_and_label(Role::Button, label);
    }
    h.get_by_label(label)
}

fn click(h: &mut AppHarness, label: &str) {
    let label = &value(h, label);
    // The form is taller than the window: scroll the control into view
    // first, so the click lands on it.
    control(h, label).scroll_to_me();
    h.run_plan();
    control(h, label).click();
    h.run_plan();
}

fn type_into(h: &mut AppHarness, label: &str, text: &str) {
    let label = &value(h, label);
    h.get_by_label(label).click();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.run_plan();
    h.get_by_label(label).type_text(text);
    h.run_plan();
    h.key_press(egui::Key::Enter);
    h.run_plan();
}

fn disabled(h: &AppHarness, label: &str) -> bool {
    let label = &value(h, label);
    control(h, label).accesskit_node().is_disabled()
}

/// Selects the system Cameo 2 and saves it as the user preset "My Cameo".
fn save_as_my_cameo(h: &mut AppHarness) {
    open(h, "Plotters");
    click(h, "Silhouette Cameo 2");
    ask_save_as(h);
    // Enter in the name field creates it.
    type_into(h, "Preset name", "My Cameo");
}

fn plotter_toml(dir: &tempfile::TempDir, id: &str) -> toml::Table {
    let path = dir
        .path()
        .join("profiles/plotters")
        .join(format!("{id}.toml"));
    std::fs::read_to_string(path).unwrap().parse().unwrap()
}

fn keys(t: &toml::Table) -> Vec<&str> {
    t.keys().map(String::as_str).collect()
}

fn store(s: &SharedSession) -> ProfileStore {
    s.lock().unwrap().profiles.clone()
}

/// How many plotter presets there are, without the simulator entries.
fn presets(s: &SharedSession) -> usize {
    store(s).plotters().iter().filter(|p| !p.simulator).count()
}

/// Makes `id` the plotter of the active document and goes to Layout.
fn use_plotter(h: &mut AppHarness, s: &SharedSession, id: &str) {
    s.lock()
        .unwrap()
        .execute("job.set_plotter", json!({ "id": id }), Origin::User)
        .unwrap();
    app_mut(h).ui.workspace = Workspace::Layout;
    h.run_plan();
}

#[test]
fn save_as_user_preset_inherits() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    save_as_my_cameo(&mut h);
    type_into(&mut h, "Scale x", "1.01");
    click(&mut h, "Save");

    let st = store(&s);
    let info = st
        .plotters()
        .into_iter()
        .find(|p| p.id == "user-my-cameo")
        .unwrap();
    assert!(!info.system);
    assert_eq!(info.name, "My Cameo");
    assert_eq!(info.inherits.as_deref(), Some("silhouette-cameo-2"));
    assert_eq!(st.modified_plotter_fields("user-my-cameo"), ["scale_x"]);
    assert_eq!(st.plotter("user-my-cameo").unwrap().scale_x, 1.01);

    let t = plotter_toml(&dir, "user-my-cameo");
    assert_eq!(keys(&t), ["id", "inherits", "name", "scale_x"]);
    assert_eq!(t["inherits"].as_str(), Some("silhouette-cameo-2"));
    assert_eq!(t["scale_x"].as_float(), Some(1.01));
    // The modified dot.
    h.get_by_label("Scale x (modified)");
    assert!(h.query_by_label("Scale y (modified)").is_none());
}

/// Every value of a built-in preset can be changed, and nothing is written
/// before it is saved.
#[test]
fn the_values_of_a_built_in_preset_can_be_changed() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Plotters");
    for preset in [
        "Silhouette Cameo 2",
        "File Output (GPGL Cameo 2)",
        "File Output (HPGL)",
    ] {
        click(&mut h, preset);
        for field in ["Scale x", "Knife compensation", "Mirror x"] {
            assert!(!disabled(&h, field), "{preset}: {field} is dimmed");
        }
        assert!(button(&h, "Save").is_none());
        assert!(h.query_by_label("Delete preset").is_none());
        // The mats of the same preset, on the Mats page.
        page(&mut h, "Mats");
        for field in ["Mat name", "Grid origin y (mm)"] {
            assert!(!disabled(&h, field), "{preset}: {field} is dimmed");
        }
        type_into(&mut h, "Grid origin y (mm)", "7");
        page(&mut h, "Plotters");
        type_into(&mut h, "Scale x", "1.01");
        click(&mut h, "Revert");
        assert!(!app(&h).ui.profiles.plotter.as_ref().unwrap().changed());
    }
    // Nothing was written.
    assert!(!dir.path().join("profiles").exists());
}

#[test]
fn allow_agent_cuts_persists() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Agents");
    h.get_by_label("Allow agents to start jobs");
    assert!(h.query_by_label_contains("without asking you").is_some());
    click(&mut h, "Allow agents to start jobs");
    // Staged until OK.
    assert!(!s.lock().unwrap().prefs.allow_agent_cuts);
    click(&mut h, "OK");

    assert!(s.lock().unwrap().prefs.allow_agent_cuts);
    let stored = Preferences::load(dir.path());
    assert!(stored.allow_agent_cuts);
    // Other preferences are kept.
    assert_eq!(
        stored.default_material,
        Preferences::default().default_material
    );
}

#[test]
fn auto_reload_switch_persists() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "General");
    h.get_by_label(
        "When an imported file changes on disk, FlatCraft reloads it and keeps your placement and cut settings.",
    );
    click(&mut h, "Reload changed files automatically");
    assert!(!s.lock().unwrap().prefs.auto_reload);
    click(&mut h, "Apply");
    assert!(s.lock().unwrap().prefs.auto_reload);
    assert!(Preferences::load(dir.path()).auto_reload);
    let node = h.get_by_label("Reload changed files automatically");
    assert_eq!(node.accesskit_node().toggled(), Some(Toggled::True));
}

#[test]
fn edit_one_mat_keeps_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    save_as_my_cameo(&mut h);
    page(&mut h, "Mats");
    click(&mut h, "Mat 12x12");
    type_into(&mut h, "Grid origin y (mm)", "12.7");
    click(&mut h, "Save");

    let p = store(&s).plotter("user-my-cameo").unwrap();
    let ids: Vec<&str> = p.media.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["mat-12x12", "mat-12x24", "no-mat"]);
    assert_eq!(p.media[0].grid.origin_y_mm, 12.7);
    assert_eq!(
        store(&s).modified_plotter_fields("user-my-cameo"),
        ["media.mat-12x12"]
    );

    let t = plotter_toml(&dir, "user-my-cameo");
    let media = t["media"].as_array().unwrap();
    assert_eq!(media.len(), 1);
    let mat = media[0].as_table().unwrap();
    assert_eq!(mat["id"].as_str(), Some("mat-12x12"));
    // A complete entry, not only the changed field.
    for k in ["name", "kind", "width_mm", "height_mm", "grid"] {
        assert!(mat.contains_key(k), "missing {k}");
    }
    // A mat on the default colour stores none.
    assert!(!mat.contains_key("color"));
    h.get_by_label("Mat 12x12 (modified)");
    // The dot sits on the field that differs from the built-in mat.
    h.get_by_label("Grid origin y (mm) (modified)");
    h.get_by_label("Grid origin x (mm)");
}

#[test]
fn hide_builtin_mat() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    save_as_my_cameo(&mut h);
    page(&mut h, "Mats");
    click(&mut h, "Mat 12x24");
    click(&mut h, "Hidden");
    click(&mut h, "Save");

    let t = plotter_toml(&dir, "user-my-cameo");
    let media = t["media"].as_array().unwrap();
    assert_eq!(media.len(), 1);
    let mat = media[0].as_table().unwrap();
    assert_eq!(keys(mat), ["hidden", "id"]);
    assert_eq!(mat["id"].as_str(), Some("mat-12x24"));
    // A built-in mat can be hidden, never deleted.
    assert!(
        h.query_by_label("Delete mat")
            .is_none_or(|n| n.accesskit_node().is_disabled())
    );

    use_plotter(&mut h, &s, "user-my-cameo");
    h.get_by_role_and_label(Role::ComboBox, "Mat").click();
    h.run_plan();
    // The popup is open: "Roll" is only listed there.
    assert!(h.query_by_label("Roll").is_some());
    assert!(h.query_by_label("Mat 12x24").is_none());
}

#[test]
fn invalid_mat_disables_save() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    save_as_my_cameo(&mut h);
    page(&mut h, "Mats");
    click(&mut h, "Mat 12x12");
    let before =
        std::fs::read_to_string(dir.path().join("profiles/plotters/user-my-cameo.toml")).unwrap();
    // 50 + 304.8 is more than the 330.2 mm of the mat.
    type_into(&mut h, "Grid origin y (mm)", "50");
    h.get_by_label("The grid (origin plus size) must lie inside the physical mat.");
    assert!(disabled(&h, "Save"));
    button(&h, "Save").unwrap().click();
    h.run_plan();
    let after =
        std::fs::read_to_string(dir.path().join("profiles/plotters/user-my-cameo.toml")).unwrap();
    assert_eq!(before, after);
    assert_eq!(
        store(&s).plotter("user-my-cameo").unwrap().media[0]
            .grid
            .origin_y_mm,
        0.0
    );
    // Back to a valid value: Save works again.
    type_into(&mut h, "Grid origin y (mm)", "10");
    assert!(!disabled(&h, "Save"));
}

#[test]
fn mat_colour_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    save_as_my_cameo(&mut h);
    page(&mut h, "Mats");
    click(&mut h, "Mat 12x12");
    click(&mut h, "Custom");
    type_into(&mut h, "Mat colour (hex)", "#336699");
    click(&mut h, "Save");

    let t = plotter_toml(&dir, "user-my-cameo");
    let mat = t["media"].as_array().unwrap()[0].as_table().unwrap();
    assert_eq!(mat["color"].as_str(), Some("#336699"));
    let reloaded = ProfileStore::load(&dir.path().join("profiles")).unwrap();
    assert_eq!(
        reloaded.plotter("user-my-cameo").unwrap().media[0].color,
        Some([0x33, 0x66, 0x99])
    );

    use_plotter(&mut h, &s, "user-my-cameo");
    let colour = Color32::from_rgb(0x33, 0x66, 0x99);
    let hit = painted(&h).iter().any(|shape| match shape {
        Shape::Rect(r) => r.fill == colour,
        _ => false,
    });
    assert!(hit, "no rect in the new mat colour");
}

#[test]
fn delete_user_preset() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    save_as_my_cameo(&mut h);
    let file = dir.path().join("profiles/plotters/user-my-cameo.toml");
    assert!(file.exists());
    // The foot of the page: the notice of the save would lie over it.
    app_mut(&mut h).ui.toasts.clear();
    click(&mut h, "Delete preset");
    click(&mut h, "Yes, delete");
    assert!(!file.exists());
    assert!(store(&s).plotter("user-my-cameo").is_err());
    // The notice names the preset, not its id.
    assert!(
        app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text == "Deleted My Cameo."),
        "{:?}",
        app(&h)
            .ui
            .toasts
            .iter()
            .map(|t| &t.text)
            .collect::<Vec<_>>()
    );
    assert!(h.query_by_label("My Cameo").is_none());
}

#[test]
fn preset_in_use_is_not_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    save_as_my_cameo(&mut h);
    s.lock()
        .unwrap()
        .execute(
            "job.set_plotter",
            json!({ "id": "user-my-cameo" }),
            Origin::User,
        )
        .unwrap();
    // The foot of the page: the notice of the save would lie over it.
    app_mut(&mut h).ui.toasts.clear();
    click(&mut h, "Delete preset");
    click(&mut h, "Yes, delete");
    assert!(
        dir.path()
            .join("profiles/plotters/user-my-cameo.toml")
            .exists()
    );
    assert!(store(&s).plotter("user-my-cameo").is_ok());
    assert!(app(&h).ui.toasts.iter().any(|t| t.text.contains("in use")));
}

/// The plotter ignores an FC value of 100 or more, so nobody types one. A
/// stored 100 loads, shows as it is and stays with the other changes.
#[test]
fn the_fc_value_goes_up_to_99() {
    let dir = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("profiles/plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    let own = "id = \"fc100\"\nname = \"fc100\"\ninherits = \"silhouette-cameo-2\"\nknife_compensation = { Firmware = { fc = 100 } }\n";
    std::fs::write(plotters.join("fc100.toml"), own).unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Plotters");
    click(&mut h, "fc100");
    let shown = |h: &AppHarness| {
        let label = value(h, "FC value");
        h.get_by_label(&label).accesskit_node().value()
    };
    let fc = || {
        let p = store(&s).plotter("fc100").unwrap();
        p.knife_compensation.fc_value()
    };
    assert_eq!((shown(&h).as_deref(), fc()), (Some("100"), 100));
    type_into(&mut h, "Scale x", "1.01");
    click(&mut h, "Save");
    assert_eq!(store(&s).plotter("fc100").unwrap().scale_x, 1.01);
    assert_eq!((shown(&h).as_deref(), fc()), (Some("100"), 100));
    type_into(&mut h, "FC value", "99");
    click(&mut h, "Save");
    assert_eq!(fc(), 99);
    type_into(&mut h, "FC value", "100");
    assert!(h.query_by_label_contains("give at most 99").is_some());
    let card = flatcraft::ui::tools::Setting::FcValue.card();
    assert!(card.ends_with("FlatCraft accepts 0 to 99, and a stored 100 stays."));
}

#[test]
fn a_preset_a_machine_uses_is_not_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("profiles/plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    let file = plotters.join("fc20.toml");
    std::fs::write(
        &file,
        "id = \"fc20\"\nname = \"fc20\"\ninherits = \"silhouette-cameo-2\"\nknife_compensation = { Firmware = { fc = 20 } }\n",
    )
    .unwrap();
    let s = session(&dir);
    {
        let mut s = s.lock().unwrap();
        let info = s
            .profiles
            .plotters()
            .into_iter()
            .find(|p| p.id == "fc20")
            .unwrap();
        let mut machines = flatcraft_engine::machines::Machines::read(dir.path()).unwrap();
        let id = machines.add_with_serial(&info, false, Some("SER1".into()));
        machines.rename(&id, "Cameo").unwrap();
        machines.save(dir.path()).unwrap();
        s.machines = machines;
    }
    let mut h = harness(&dir, &s);
    open(&mut h, "Plotters");
    click(&mut h, "fc20");
    // The foot of the page: the notice of the save would lie over it.
    app_mut(&mut h).ui.toasts.clear();
    click(&mut h, "Delete preset");
    click(&mut h, "Yes, delete");
    assert!(file.exists());
    assert!(store(&s).plotter("fc20").is_ok());
    let toast = app(&h)
        .ui
        .toasts
        .iter()
        .find(|t| {
            t.text
                .contains("The machine Cameo uses it, so it was not deleted.")
        })
        .map(|t| t.text.clone())
        .expect("a toast names the machine");
    assert!(toast.contains("Pick another preset for Cameo in the Machine tab first."));
    assert!(!toast.contains('\u{2014}'));
}

#[test]
fn theme_switch_applies_and_persists() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Appearance");
    click(&mut h, "Theme: Light");
    click(&mut h, "OK");
    assert_eq!(
        Preferences::load(dir.path()).theme,
        flatcraft_engine::prefs::Theme::Light
    );
    assert_eq!(app(&h).tokens, flatcraft::ui::theme::Tokens::light());
}

#[test]
fn the_material_cards_are_not_rebuilt_while_nothing_changes() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Jobs");
    h.run_plan();
    let before = app(&h).ui.profiles.cards_cache.builds;
    assert!(before >= 1);
    for _ in 0..5 {
        h.run_plan();
    }
    assert_eq!(app(&h).ui.profiles.cards_cache.builds, before);
}

#[test]
fn default_material_combo_has_the_picker_group_headings() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Jobs");
    h.get_by_label("Default material").click();
    h.run_plan();
    for group in ["Vinyl", "Iron-on", "Paper and card"] {
        assert!(
            h.query_by_label(group).is_some(),
            "no group heading {group}"
        );
    }
}

#[test]
fn default_material_persists_and_new_documents_use_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Jobs");
    h.get_by_label("Default material").click();
    h.run_plan();
    // The list is longer than the popup: scroll the entry into view.
    h.get_by_label("Adhesive vinyl (permanent)").scroll_to_me();
    h.run_plan();
    click(&mut h, "Adhesive vinyl (permanent)");
    click(&mut h, "OK");
    assert_eq!(
        Preferences::load(dir.path()).default_material,
        "adhesive-vinyl-permanent"
    );
    let mut session = s.lock().unwrap();
    session
        .execute("document.new", serde_json::json!({}), Origin::User)
        .unwrap();
    assert_eq!(
        session.doc().document.job.primary().material_id,
        "adhesive-vinyl-permanent"
    );
}

#[test]
fn a_broken_preset_file_is_named_in_the_window() {
    let dir = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("profiles/plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(plotters.join("broken.toml"), "id = [").unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Plotters");
    h.get_by_label_contains("This preset file can't be read:");
    h.get_by_label_contains("broken.toml");
}

#[test]
fn a_huge_flatten_tolerance_blocks_save() {
    let p = {
        let dir = tempfile::tempdir().unwrap();
        let store = ProfileStore::load(dir.path()).unwrap();
        store.plotter("silhouette-cameo-2").unwrap()
    };
    let mut wild = p.clone();
    wild.flatten_tolerance_mm = 50.0;
    let problems = flatcraft::ui::profiles_window::plotter_problems(&wild);
    assert!(
        problems.iter().any(|x| x.contains("flatten tolerance")),
        "{problems:?}"
    );
    assert!(flatcraft::ui::profiles_window::plotter_problems(&p).is_empty());
}

#[test]
fn save_as_treats_an_unreadable_file_as_taken() {
    let dir = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("profiles/plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    let file = plotters.join("user-my-cameo.toml");
    std::fs::write(&file, "id = [").unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    save_as_my_cameo(&mut h);
    // The unreadable file keeps its id: the new preset takes the next one.
    assert!(store(&s).plotter("user-my-cameo-2").is_ok());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "id = [");
    // The window's own request is refused by the store too.
    let mut p = store(&s).plotter("silhouette-cameo-2").unwrap();
    p.id = "user-my-cameo".into();
    p.name = "My Cameo".into();
    flatcraft::ui::profiles_window::apply(
        app_mut(&mut h),
        flatcraft::ui::profiles_window::Request::SavePlotter {
            profile: Box::new(p),
            parent: Some("silhouette-cameo-2".into()),
            new: true,
        },
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "id = [");
}

#[test]
fn reload_presets_clears_a_fixed_file() {
    let dir = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("profiles/plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(plotters.join("fixme.toml"), "id = [").unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Plotters");
    h.get_by_label_contains("This preset file can't be read:");
    std::fs::write(
        plotters.join("fixme.toml"),
        "id = \"fixme\"\nname = \"Fixed\"\ninherits = \"silhouette-cameo-2\"\n",
    )
    .unwrap();
    click(&mut h, "Reload presets");
    assert!(
        h.query_by_label_contains("This preset file can't be read:")
            .is_none()
    );
    assert!(store(&s).diagnostics().is_empty());
    assert_eq!(store(&s).plotter("fixme").unwrap().name, "Fixed");
}

#[test]
fn save_as_a_taken_name_gets_the_next_id() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    save_as_my_cameo(&mut h);
    ask_save_as(&mut h);
    type_into(&mut h, "Preset name", "My Cameo");
    assert!(store(&s).plotter("user-my-cameo-2").is_ok());
    assert_eq!(presets(&s), 29);
}

#[test]
fn add_copy_rename_and_delete_own_mats() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    save_as_my_cameo(&mut h);
    page(&mut h, "Mats");
    click(&mut h, "Add mat");
    h.get_by_label("New mat");
    type_into(&mut h, "Mat name", "Scrap mat");
    click(&mut h, "Copy mat");
    h.get_by_label("Scrap mat copy");
    click(&mut h, "Delete mat");
    assert!(h.query_by_label("Scrap mat copy").is_none());
    click(&mut h, "Save");

    let p = store(&s).plotter("user-my-cameo").unwrap();
    let names: Vec<&str> = p.media.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["Mat 12x12", "Mat 12x24", "Roll", "Scrap mat"]);
    let t = plotter_toml(&dir, "user-my-cameo");
    let media = t["media"].as_array().unwrap();
    assert_eq!(media.len(), 1);
    assert_eq!(media[0]["id"].as_str(), Some("my-mat"));
}

#[test]
fn invalid_field_blocks_save_and_save_as() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    save_as_my_cameo(&mut h);
    let file = dir.path().join("profiles/plotters/user-my-cameo.toml");
    let before = std::fs::read_to_string(&file).unwrap();
    type_into(&mut h, "Scale x", "0");
    h.get_by_label("The scale must be above 0.");
    assert!(disabled(&h, "Save"));
    click(&mut h, flatcraft::ui::machines::save_bar::MORE);
    assert!(disabled(&h, flatcraft::ui::profiles_window::SAVE_AS));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
    assert_eq!(presets(&s), 28);
}

#[test]
fn apply_refuses_an_invalid_preset() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    let mut p = store(&s).plotter("silhouette-cameo-2").unwrap();
    p.id = "broken".into();
    p.name = "Broken".into();
    p.speed_range = [5, 2];
    let req = flatcraft::ui::profiles_window::Request::SavePlotter {
        profile: Box::new(p),
        parent: Some("silhouette-cameo-2".into()),
        new: true,
    };
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::Profiles(req)]);
    assert!(store(&s).plotter("broken").is_err());
    assert!(!dir.path().join("profiles/plotters/broken.toml").exists());
    assert!(
        app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text.contains("speed range"))
    );
}

const MAT_IN_USE: &str = "This mat is in use. Pick another mat in the job first.";

#[test]
fn hiding_a_mat_in_use_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    save_as_my_cameo(&mut h);
    page(&mut h, "Mats");
    for (cmd, p) in [
        ("job.set_plotter", json!({ "id": "user-my-cameo" })),
        ("job.set_media", json!({ "id": "mat-12x24" })),
    ] {
        s.lock().unwrap().execute(cmd, p, Origin::User).unwrap();
    }
    click(&mut h, "Mat 12x24");
    click(&mut h, "Hidden");
    assert!(app(&h).ui.toasts.iter().any(|t| t.text == MAT_IN_USE));
    let node = h.get_by_label("Hidden");
    assert_eq!(node.accesskit_node().toggled(), Some(Toggled::False));
    assert!(button(&h, "Save").is_none(), "nothing changed");
}

#[test]
fn saving_without_a_mat_in_use_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    save_as_my_cameo(&mut h);
    let file = dir.path().join("profiles/plotters/user-my-cameo.toml");
    let before = std::fs::read_to_string(&file).unwrap();
    // The default device starts new documents on its default mat, mat-12x12.
    s.lock().unwrap().prefs.default_plotter = "user-my-cameo".into();
    let mut p = store(&s).plotter("user-my-cameo").unwrap();
    p.media.retain(|m| m.id != "mat-12x12");
    let req = flatcraft::ui::profiles_window::Request::SavePlotter {
        profile: Box::new(p),
        parent: Some("silhouette-cameo-2".into()),
        new: false,
    };
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::Profiles(req)]);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
    assert!(
        app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text.contains(MAT_IN_USE))
    );
}

#[test]
fn mat_errors_land_on_their_row() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    save_as_my_cameo(&mut h);
    page(&mut h, "Mats");
    click(&mut h, "Mat 12x12");
    let rows = [
        (
            "Physical width (mm)",
            "304.8",
            "The physical size must be above 0.",
        ),
        (
            "Physical height (mm)",
            "330.2",
            "The physical size must be above 0.",
        ),
        (
            "Grid origin x (mm)",
            "0",
            "The grid origin must not be negative.",
        ),
        (
            "Grid origin y (mm)",
            "0",
            "The grid origin must not be negative.",
        ),
        ("Grid width (mm)", "304.8", "The grid size must be above 0."),
        (
            "Grid height (mm)",
            "304.8",
            "The grid size must be above 0.",
        ),
    ];
    let next = [
        "Physical height (mm)",
        "Grid origin x (mm)",
        "Grid origin y (mm)",
        "Grid width (mm)",
        "Grid height (mm)",
        "Calibrated",
    ];
    for ((field, good, text), below) in rows.into_iter().zip(next) {
        let bad = if field.starts_with("Grid origin") {
            "-1"
        } else {
            "0"
        };
        type_into(&mut h, field, bad);
        let err = h.get_by_label(text).rect();
        let f = h.get_by_label(&value(&h, field)).rect();
        let n = h.get_by_label(&value(&h, below)).rect();
        assert!(
            err.top() >= f.bottom() && err.bottom() <= n.top(),
            "{text} is not between {field} and {below}"
        );
        type_into(&mut h, field, good);
        assert!(
            h.query_by_label(text).is_none(),
            "{field} still shows an error"
        );
    }
}

#[test]
fn switching_presets_asks_before_dropping_edits() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    save_as_my_cameo(&mut h);
    type_into(&mut h, "Scale x", "1.5");
    click(&mut h, "Silhouette Cameo 2");
    h.get_by_label("Discard your changes?");
    click(&mut h, "Keep editing");
    assert!(h.query_by_label("Discard your changes?").is_none());
    let d = app(&h).ui.profiles.plotter.as_ref().unwrap();
    assert_eq!((d.id.as_str(), d.edit.scale_x), ("user-my-cameo", 1.5));
    click(&mut h, "Silhouette Cameo 2");
    click(&mut h, "Discard");
    let d = app(&h).ui.profiles.plotter.as_ref().unwrap();
    assert_eq!(d.id, "silhouette-cameo-2");
    assert_eq!(store(&s).plotter("user-my-cameo").unwrap().scale_x, 1.0);
}

#[test]
fn theme_buttons_offer_system_and_follow_the_os() {
    use flatcraft_engine::prefs::Theme;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock()
        .unwrap()
        .update_prefs(|p| p.theme = Theme::Dark)
        .unwrap();
    let mut h = harness(&dir, &s);
    open(&mut h, "Appearance");
    h.input_mut().system_theme = Some(egui::Theme::Light);
    click(&mut h, "Theme: System");
    // The picked option explains itself under the buttons.
    assert!(
        h.query_by_label_contains(flatcraft::ui::profiles_window::THEME_HELP)
            .is_some()
    );
    click(&mut h, "OK");
    assert_eq!(Preferences::load(dir.path()).theme, Theme::System);
    assert_eq!(app(&h).tokens, flatcraft::ui::theme::Tokens::light());
}

/// One control of a window: its accessible name, its centre and whether
/// it is dimmed.
struct Control {
    /// The accesskit node id, as text.
    id: String,
    label: String,
    disabled: bool,
}

/// The main view of Machines, for [`window_controls`].
const MAIN_VIEW: &str = "";

/// The controls of the window (an accesskit dialog) that holds a node
/// named `anchor`, or of the [`MAIN_VIEW`]: buttons, text and number fields, choices and
/// checkboxes. Only that window's own nodes count, so a control of the
/// same name elsewhere in the app neither hides nor adds one.
fn window_controls(h: &AppHarness, anchor: &str) -> Vec<Control> {
    let (window, area) = if anchor == MAIN_VIEW {
        let area = app(h).ui.manage.rect.expect("Machines shows");
        (h.root(), area)
    } else {
        let window = h
            .root()
            .children_recursive()
            .filter(|n| n.accesskit_node().role() == Role::Dialog)
            .find(|d| {
                d.children_recursive()
                    .any(|n| n.accesskit_node().label().as_deref() == Some(anchor))
            })
            .unwrap_or_else(|| panic!("no window holds {anchor}"));
        (window, egui::Rect::EVERYTHING)
    };
    window
        .children_recursive()
        .filter(|n| n.accesskit_node().bounding_box().is_some() && area.contains_rect(n.rect()))
        // The notices stand over the main view and are no part of it.
        .filter(|n| n.accesskit_node().label().as_deref() != Some("Close message"))
        .filter(|n| {
            matches!(
                n.accesskit_node().role(),
                Role::Button
                    | Role::Tab
                    | Role::TextInput
                    | Role::SpinButton
                    | Role::ComboBox
                    | Role::CheckBox
            )
        })
        .map(|n| {
            let a = n.accesskit_node();
            Control {
                id: format!("{:?}", a.id()),
                label: a.label().unwrap_or_default(),
                disabled: a.is_disabled(),
            }
        })
        .collect()
}

/// Every text the app shows now (a label node keeps its text as value).
fn texts(h: &AppHarness) -> std::collections::BTreeSet<String> {
    h.root()
        .children_recursive()
        .filter_map(|n| {
            let a = n.accesskit_node();
            if a.role() == Role::Label {
                a.value()
            } else {
                a.label()
            }
        })
        .collect()
}

/// Moves the pointer to an empty corner and waits until no hover card is
/// left, so the next card can only come from the next hovered control.
fn clear_hover(h: &mut AppHarness) -> std::collections::BTreeSet<String> {
    h.hover_at(egui::pos2(1395.0, 2395.0));
    let mut before = texts(h);
    for _ in 0..10 {
        h.run_plan();
        let now = texts(h);
        if now == before {
            return now;
        }
        before = now;
    }
    panic!("a hover card did not go away");
}

/// Hovers every control of the window that holds `anchor` and returns how
/// many there were (and how many dimmed) and the ones that show no card.
fn controls_without_a_card(h: &mut AppHarness, anchor: &str) -> (usize, usize, Vec<String>) {
    let controls = window_controls(h, anchor);
    let mut missing = Vec::new();
    for c in &controls {
        // Scroll the control into view, then find where it is now.
        let node = |h: &AppHarness| {
            h.root()
                .children_recursive()
                .find(|n| format!("{:?}", n.accesskit_node().id()) == c.id)
                .map(|n| n.rect().center())
        };
        if let Some(n) = h
            .root()
            .children_recursive()
            .find(|n| format!("{:?}", n.accesskit_node().id()) == c.id)
        {
            n.scroll_to_me();
        }
        h.run_plan();
        let before = clear_hover(h);
        let Some(at) = node(h) else {
            missing.push(format!("{} (gone)", c.label));
            continue;
        };
        h.hover_at(at);
        // The card is the new text the hover brought: its title and body.
        // A card waits for the tooltip delay, so give it some frames.
        let shown = (0..40).any(|_| {
            h.run_plan();
            texts(h)
                .difference(&before)
                .any(|t| t.len() > 20 && t.ends_with(['.', '!', '?']))
        });
        if !shown {
            missing.push(format!("{} (dimmed {})", c.label, c.disabled));
        }
    }
    clear_hover(h);
    let dimmed = controls.iter().filter(|c| c.disabled).count();
    (controls.len(), dimmed, missing)
}

#[test]
fn every_control_in_the_preset_pages_has_a_hover_card() {
    let dir = tempfile::tempdir().unwrap();
    own_export(&dir);
    let s = session(&dir);
    // Tall enough that every control of a page is on screen to hover.
    let mut h = common::harness_sized(&dir, s.clone(), [1400.0, 2400.0], 8, |app| app);
    let (mut seen, mut dimmed) = (0, 0);
    let mut check = |h: &mut AppHarness, anchor: &str, what: &str| {
        let (n, d, missing) = controls_without_a_card(h, anchor);
        assert_eq!(missing, Vec::<String>::new(), "{what}");
        seen += n;
        dimmed += d;
    };
    // Built-in ones, unchanged.
    open(&mut h, "Plotters");
    for preset in [
        "Silhouette Cameo 2",
        "File Output (GPGL Cameo 2)",
        "File Output (HPGL)",
    ] {
        click(&mut h, preset);
        check(&mut h, MAIN_VIEW, preset);
    }
    // The Save as question.
    ask_save_as(&mut h);
    check(&mut h, "Create", "the Save as question");
    h.root()
        .children_recursive()
        .filter(|n| n.accesskit_node().role() == Role::Dialog)
        .find(|d| d.query_by_label("Create").is_some())
        .unwrap()
        .get_by_label("Cancel")
        .click();
    h.run_plan();
    // The mats of a built-in one, and the exports: a sentence, and
    // the values of an own one.
    page(&mut h, "Mats");
    check(&mut h, MAIN_VIEW, "Mats of a system preset");
    page(&mut h, "Plotters");
    click(&mut h, "Cricut Design Space (SVG)");
    check(&mut h, MAIN_VIEW, "an export");
    click(&mut h, "Cut file");
    check(&mut h, MAIN_VIEW, "an own export");
    click(&mut h, "File Output (HPGL)");
    // An own one with a changed value and a mat of its own: the save bar,
    // an arrow and Delete mat show.
    page(&mut h, "Plotters");
    ask_save_as(&mut h);
    type_into(&mut h, "Preset name", "My Cameo");
    type_into(&mut h, "Scale x", "1.01");
    check(&mut h, MAIN_VIEW, "a changed user plotter");
    page(&mut h, "Mats");
    click(&mut h, "Add mat");
    check(&mut h, MAIN_VIEW, "Mats of a user preset");
    // The Delete question.
    page(&mut h, "Plotters");
    // The foot of the page: the notice of the save would lie over it.
    app_mut(&mut h).ui.toasts.clear();
    click(&mut h, "Delete preset");
    check(&mut h, "Yes, delete", "the Delete question");
    click(&mut h, "Keep it");
    // Picking another preset with unsaved changes asks first.
    page(&mut h, "Plotters");
    click(&mut h, "Silhouette Cameo 2");
    h.get_by_label("Discard your changes?");
    check(&mut h, MAIN_VIEW, "the Discard question");
    // The counts catch a page that stopped showing its controls.
    // 548 today, 28 of them dimmed.
    assert!(seen >= 548 && dimmed >= 28, "{seen}, {dimmed}");
}

/// Moves the pointer away, then onto the control named `label` with
/// `role`, and lets its card show.
fn hover_role(h: &mut AppHarness, role: Role, label: &str) {
    clear_hover(h);
    let at = h.get_by_role_and_label(role, label).rect().center();
    h.hover_at(egui::pos2(at.x, at.y));
    for _ in 0..10 {
        h.run_plan();
    }
}

#[test]
fn copy_mat_says_why_it_is_dimmed() {
    use flatcraft::ui::profiles_window::{HIDDEN_NO_COPY, PICK_A_MAT};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = common::harness_sized(&dir, s.clone(), [1400.0, 2400.0], 8, |app| app);
    save_as_my_cameo(&mut h);
    page(&mut h, "Mats");
    // A hidden built-in mat is picked: it cannot be copied.
    h.get_by_role_and_label(Role::Button, "Mat 12x24").click();
    h.run_plan();
    click(&mut h, "Hidden");
    assert!(disabled(&h, "Copy mat"));
    hover_role(&mut h, Role::Button, "Copy mat");
    assert!(h.query_by_label(HIDDEN_NO_COPY).is_some());
    assert!(h.query_by_label(PICK_A_MAT).is_none());
    // Hide the other built-in mats, add one of your own and delete it:
    // no mat is picked any more.
    for mat in ["Mat 12x12", "Roll"] {
        h.get_by_role_and_label(Role::Button, mat).click();
        h.run_plan();
        click(&mut h, "Hidden");
    }
    click(&mut h, "Add mat");
    click(&mut h, "Delete mat");
    assert!(disabled(&h, "Copy mat"));
    hover_role(&mut h, Role::Button, "Copy mat");
    assert!(h.query_by_label(PICK_A_MAT).is_some());
    assert!(h.query_by_label(HIDDEN_NO_COPY).is_none());
}

#[test]
fn reload_presets_has_a_hover_card() {
    let dir = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("profiles/plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(plotters.join("broken.toml"), "id = [").unwrap();
    let s = session(&dir);
    let mut h = common::harness_sized(&dir, s.clone(), [1400.0, 2400.0], 8, |app| app);
    open(&mut h, "Plotters");
    hover_role(&mut h, Role::Button, "Reload presets");
    h.get_by_label("Fixed the file? This reads the preset folder again.");
}

#[test]
fn a_mat_field_takes_a_calculation_with_units() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    save_as_my_cameo(&mut h);
    page(&mut h, "Mats");
    click(&mut h, "Mat 12x12");
    let x = store(&s).plotter("user-my-cameo").unwrap().media[0]
        .grid
        .origin_x_mm;
    // One it cannot read, kept by Enter: it says why.
    type_into(&mut h, "Grid origin x (mm)", "5+");
    h.get_by_label("Can't read '5+': something is missing after +. Press Esc to go back.");
    // Typed and not left: Save counts it first. (The click into
    // the next field gives up the bad text with a toast.)
    h.get_by_label("Grid origin y (mm)").click();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.run_plan();
    h.get_by_label("Grid origin y (mm)").type_text("1/2in");
    h.run_plan();
    click(&mut h, "Save");
    for _ in 0..3 {
        h.run_plan();
    }
    let p = store(&s).plotter("user-my-cameo").unwrap();
    assert!((p.media[0].grid.origin_y_mm - 12.7).abs() < 1e-9);
    assert_eq!(p.media[0].grid.origin_x_mm, x);
}

#[test]
fn a_usb_id_field_reads_hex_and_follows_the_click_rules() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    save_as_my_cameo(&mut h);
    let vid = |s: &SharedSession| match store(s).plotter("user-my-cameo").unwrap().transport {
        flatcraft_device::profile::TransportSpec::Usb { vid, .. } => vid,
        _ => panic!("no USB"),
    };
    let before = vid(&s);
    h.get_by_label("USB vendor id").scroll_to_me();
    h.run_plan();
    common::check_click_rules(&mut h, "USB vendor id");
    // Hex digits count; a calculation is no hex id.
    type_into(&mut h, "USB vendor id", "1+1");
    h.get_by_label("Can't read '1+1': type up to 4 hex digits, 0-9 and A-F. Press Esc to go back.");
    h.key_press(egui::Key::Escape);
    h.run_plan();
    type_into(&mut h, "USB vendor id", "0x1a2b");
    let vendor = value(&h, "USB vendor id");
    assert_eq!(common::field_text(&h, &vendor), "1A2B");
    click(&mut h, "Save");
    for _ in 0..3 {
        h.run_plan();
    }
    assert_ne!(before, 0x1a2b);
    assert_eq!(vid(&s), 0x1a2b);
}

#[test]
fn ring_direction_saves_to_user_plotter() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    save_as_my_cameo(&mut h);
    click(&mut h, "Ring direction");
    click(&mut h, "Clockwise");
    click(&mut h, "Save");
    let st = store(&s);
    assert_eq!(
        st.modified_plotter_fields("user-my-cameo"),
        ["ring_direction"]
    );
    assert_eq!(
        st.plotter("user-my-cameo").unwrap().ring_direction,
        flatcraft_device::RingDirection::Cw
    );
    let t = plotter_toml(&dir, "user-my-cameo");
    assert_eq!(t["ring_direction"].as_str(), Some("cw"));
}

#[test]
fn host_fields_save_to_user_plotter() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    save_as_my_cameo(&mut h);
    click(&mut h, "Knife compensation");
    click(&mut h, "Host");
    type_into(&mut h, "Host offset (mm)", "0.3");
    type_into(&mut h, "Pivot threshold (deg)", "10");
    click(&mut h, "Save");
    let st = store(&s);
    assert_eq!(
        st.modified_plotter_fields("user-my-cameo"),
        ["knife_compensation"]
    );
    assert_eq!(
        st.plotter("user-my-cameo").unwrap().knife_compensation,
        flatcraft_device::KnifeCompensation::Host {
            offset_mm: 0.3,
            pivot_threshold_deg: 10.0
        }
    );
    let t = plotter_toml(&dir, "user-my-cameo");
    let host = &t["knife_compensation"]["Host"];
    assert_eq!(host["offset_mm"].as_float(), Some(0.3), "{t}");
    assert_eq!(host["pivot_threshold_deg"].as_float(), Some(10.0), "{t}");
}

#[test]
fn profiles_window_lists_no_simulator() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock()
        .unwrap()
        .execute(
            "job.set_plotter",
            json!({ "id": "simulator:silhouette-cameo-2" }),
            Origin::User,
        )
        .unwrap();
    // Without a machine the preset of the open design shows.
    s.lock().unwrap().machines.list.clear();
    let mut h = harness(&dir, &s);
    open(&mut h, "Plotters");
    h.get_by_label("Silhouette Cameo 2");
    assert!(
        h.query_by_label("Simulator (Silhouette Cameo 2)").is_none(),
        "the simulator is not a preset to edit"
    );
    // A job on the simulator opens the plotter it imitates.
    let draft = app(&h).ui.profiles.plotter.as_ref().map(|d| d.id.clone());
    assert_eq!(draft.as_deref(), Some("silhouette-cameo-2"));
    assert!(app(&h).ui.profiles.load_error.is_none());
}

/// The list shows short names with the detail dimmed, keeping the
/// whole name as the row's name.
#[test]
fn the_list_shows_short_names() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Plotters");
    // The whole name is the row's name; the painted text is split.
    let row = h
        .get_by_role_and_label(Role::Button, "File Output (GPGL Cameo 2)")
        .rect();
    let shown: Vec<(String, egui::Color32)> = common::painted(&h)
        .into_iter()
        .filter_map(|sh| match sh {
            egui::Shape::Text(t) if row.contains(t.pos) => Some(
                t.galley
                    .job
                    .sections
                    .iter()
                    .map(|x| {
                        (
                            t.galley.job.text[x.byte_range.start.0..x.byte_range.end.0].to_string(),
                            x.format.color,
                        )
                    })
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .flatten()
        .collect();
    let t = app(&h).tokens;
    assert!(
        shown.contains(&("File Output".to_string(), t.text)),
        "{shown:?}"
    );
    assert!(
        shown
            .iter()
            .any(|(s, c)| s.starts_with("GPGL") && *c == t.text_dim),
        "{shown:?}"
    );
}

/// An own export preset speaks no plotter language: its Protocol row says
/// Export, and there is no GPGL dialect to pick.
#[test]
fn an_export_preset_shows_its_protocol_with_a_card() {
    let dir = tempfile::tempdir().unwrap();
    own_export(&dir);
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Plotters");
    click(&mut h, "Cut file");
    h.get_by_label("Units per mm").scroll_to_me();
    h.run_plan();
    assert!(
        common::painted_texts(&h)
            .iter()
            .any(|t| t == "Export (SVG file)"),
        "{:?}",
        common::painted_texts(&h)
    );
    assert!(h.query_by_label("Dialect").is_none());
    click(&mut h, "Silhouette Cameo 2");
    assert!(h.query_by_label("Dialect").is_some());
    let card = flatcraft::ui::tools::Setting::Protocol.card();
    assert!(card.contains("export preset"), "{card}");
}

/// The Cameo3Plus dialect makes Cameo 3 bytes only, so its label says so
/// (the Cameo 4 line is a dialect of its own).
#[test]
fn the_cameo3_dialect_is_named_cameo_3() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    save_as_my_cameo(&mut h);
    h.get_by_label("Dialect").scroll_to_me();
    h.run_plan();
    h.get_by_role_and_label(Role::ComboBox, "Dialect").click();
    h.run_plan();
    assert!(h.query_by_label("Cameo 3").is_some());
    assert!(h.query_by_label("Cameo 3 and later").is_none());
    let card = flatcraft::ui::tools::Setting::Dialect.card();
    assert!(!card.contains("Cameo 3 and later"), "{card}");
    assert!(!card.contains("cannot be built yet"), "{card}");
}

#[test]
fn resizing_the_grid_of_a_mat_drops_its_mat_code() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Plotters");
    click(&mut h, "Silhouette Cameo 4 Plus");
    ask_save_as(&mut h);
    type_into(&mut h, "Preset name", "My Plus");
    page(&mut h, "Mats");
    click(&mut h, "Mat 15x15");
    let code = |h: &AppHarness| {
        app(h)
            .ui
            .profiles
            .plotter
            .as_ref()
            .unwrap()
            .edit
            .media
            .iter()
            .find(|m| m.id == "mat-15x15")
            .unwrap()
            .mat_code
    };
    assert_eq!(code(&h), Some(8), "selecting the mat changes nothing");
    // Another field leaves it alone.
    type_into(&mut h, "Mat name", "Big mat");
    assert_eq!(code(&h), Some(8));
    type_into(&mut h, "Grid width (mm)", "300");
    assert_eq!(code(&h), None, "a resized grid has no code of its own");
}

/// A user copy of an HPGL preset picks its HPGL form and whether the file
/// sends a speed; Protocol, Transport and Units per mm stay fixed, and
/// Knife compensation offers no Firmware.
#[test]
fn an_hpgl_user_preset_edits_its_form_and_speed() {
    use flatcraft::ui::profiles_window::{
        HPGL_FILE_ONLY, HPGL_NO_FIRMWARE, HPGL_PROTOCOL_FIXED, HPGL_UNITS_FIXED, SPEED_OFF,
    };
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = common::harness_sized(&dir, s.clone(), [1400.0, 2400.0], 8, |app| app);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    open(&mut h, "Plotters");
    click(&mut h, "File Output (HPGL)");
    ask_save_as(&mut h);
    type_into(&mut h, "Preset name", "My Vinyl Cutter");
    assert!(h.query_by_label("Dialect").is_none());
    // The Protocol is a label, which a label query leaves out.
    let label_node = |h: &AppHarness, label: &str| {
        let label = label.to_string();
        h.get_by(move |n| n.role() == Role::Label && n.label().as_deref() == Some(&label))
            .rect()
    };
    let protocol =
        h.get_by(|n| n.role() == Role::Label && n.label().as_deref() == Some("Protocol"));
    assert!(protocol.accesskit_node().is_disabled());
    assert_eq!(protocol.accesskit_node().value().as_deref(), Some("HPGL"));
    for label in ["Transport", "Units per mm", "Speed (VS)"] {
        assert!(disabled(&h, label), "{label}");
    }
    assert!(!disabled(&h, "HPGL form"));
    assert!(!disabled(&h, "Send speed (VS)"));
    let says = |h: &mut AppHarness, label: &str, text: &str| {
        clear_hover(h);
        let at = h
            .query_by_label(label)
            .map_or_else(|| label_node(h, label), |n| n.rect())
            .center();
        h.hover_at(egui::pos2(at.x, at.y));
        for _ in 0..10 {
            h.run_plan();
        }
        h.query_all_by_label_contains(text).next().is_some()
    };
    assert!(says(&mut h, "Protocol", HPGL_PROTOCOL_FIXED));
    assert!(says(&mut h, "Transport", HPGL_FILE_ONLY));
    assert!(says(&mut h, "Units per mm", HPGL_UNITS_FIXED));
    assert!(says(&mut h, "Speed (VS)", SPEED_OFF));
    assert!(says(&mut h, "Knife compensation", HPGL_NO_FIRMWARE));
    clear_hover(&mut h);
    // Knife compensation: Host and None, no Firmware.
    h.get_by_role_and_label(Role::ComboBox, "Knife compensation")
        .click();
    h.run_plan();
    assert!(h.query_by_label("None").is_some());
    assert!(h.query_by_label("Firmware").is_none());
    h.key_press(egui::Key::Escape);
    h.run_plan();
    // The form and the speed.
    h.get_by_role_and_label(Role::ComboBox, "HPGL form").click();
    h.run_plan();
    assert!(h.query_by_label("With pen select").is_some());
    click(&mut h, "One command per line");
    click(&mut h, "Send speed (VS)");
    assert!(!disabled(&h, "Speed (VS)"));
    click(&mut h, "Send speed (VS)");
    assert!(disabled(&h, "Speed (VS)"));
    click(&mut h, "Send speed (VS)");
    click(&mut h, "Save");
    let t = plotter_toml(&dir, "user-my-vinyl-cutter");
    assert_eq!(t["inherits"].as_str(), Some("file-output-hpgl"));
    let hpgl = &t["protocol"]["Hpgl"];
    assert_eq!(hpgl["variant"].as_str(), Some("LinePerCommand"));
    assert_eq!(hpgl["speed"].as_integer(), Some(20));
}

/// The row that slows the plotter down at corners.
const CORNERS: &str = "Slow down at corners";

/// Whether the checkbox `label` has its tick.
fn ticked(h: &AppHarness, label: &str) -> bool {
    let label = &value(h, label);
    h.get_by_label(label).accesskit_node().toggled() == Some(Toggled::True)
}

/// The texts the hover card of `label` shows.
fn card_of(h: &mut AppHarness, label: &str) -> String {
    let label = &value(h, label);
    h.get_by_label(label).scroll_to_me();
    h.run_plan();
    let before = clear_hover(h);
    let at = h.get_by_label(label).rect().center();
    h.hover_at(egui::pos2(at.x, at.y));
    for _ in 0..10 {
        h.run_plan();
    }
    let shown: Vec<String> = texts(h).difference(&before).cloned().collect();
    clear_hover(h);
    shown.join("\n")
}

/// Picks `choice` as the knife compensation.
fn compensate(h: &mut AppHarness, choice: &str) {
    let knife = value(h, "Knife compensation");
    h.get_by_role_and_label(Role::ComboBox, &knife).click();
    h.run_plan();
    click(h, choice);
}

/// A window tall enough for every row, whose cards show at once, on the
/// page of a user copy of the preset `from`.
fn copy_of(dir: &tempfile::TempDir, s: &SharedSession, from: &str) -> AppHarness {
    let mut h = common::harness_sized(dir, s.clone(), [1400.0, 2400.0], 8, |app| app);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    open(&mut h, "Plotters");
    click(&mut h, from);
    ask_save_as(&mut h);
    type_into(&mut h, "Preset name", "Mine");
    h
}

/// Every reason corner speed cannot apply: the row stays in view, dimmed
/// and without its tick, and its card says why and what to do.
#[test]
fn the_corner_switch_dims_with_its_reason() {
    use flatcraft::ui::profiles_window as pw;
    use flatcraft_device::NoCornerSpeed as Why;
    let check = |h: &mut AppHarness, why: Why| {
        assert!(disabled(h, CORNERS), "{why:?}");
        assert!(!ticked(h, CORNERS), "{why:?}: nothing slows down here");
        let card = card_of(h, CORNERS);
        assert!(card.contains(pw::no_corner_speed(why)), "{why:?}: {card}");
    };
    let with = |from: &str, cases: &mut dyn FnMut(&mut AppHarness)| {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        cases(&mut copy_of(&dir, &s, from));
    };
    with("Silhouette Cameo 2", &mut |h| {
        check(h, Why::FirmwareKnife);
        compensate(h, "None");
        check(h, Why::NoKnifeCompensation);
        assert!(!card_of(h, CORNERS).contains("Send speed"));
        // What the card says to do works.
        compensate(h, "Host");
        assert!(!disabled(h, CORNERS));
        assert!(ticked(h, CORNERS), "on by default");
        let card = card_of(h, CORNERS);
        assert!(!card.contains(pw::CORNERS_PANEL_NOTE), "{card}");
    });
    with("File Output (HPGL)", &mut |h| {
        check(h, Why::NoSpeedSent);
        // Two steps are missing, and the card names both.
        compensate(h, "None");
        check(h, Why::NoKnifeCompensation);
        assert!(card_of(h, CORNERS).contains(pw::CORNERS_THEN_SPEED));
        compensate(h, "Host");
        click(h, "Send speed (VS)");
        assert!(!disabled(h, CORNERS));
        assert!(ticked(h, CORNERS), "on by default");
        let card = card_of(h, CORNERS);
        assert!(card.contains(pw::CORNERS_PANEL_NOTE), "{card}");
        assert!(card.contains("A job you stop"), "{card}");
    });
    with("Jinka XL Pro 721", &mut |h| check(h, Why::FixedSpeedForm));
    // Nobody can turn on a speed here, so the card does not send the
    // person to a dimmed control.
    with("USCutter MH MK2", &mut |h| {
        check(h, Why::UnknownSpeedUnit);
        assert!(disabled(h, "Send speed (VS)"));
        assert!(!card_of(h, CORNERS).contains("Send speed"));
        compensate(h, "None");
        check(h, Why::UnknownSpeedUnit);
    });
    with("Cricut Design Space (SVG)", &mut |h| check(h, Why::Export));
}

/// A built-in preset gives the same reason as an own one: what it says to
/// do works right there.
#[test]
fn the_corner_switch_of_a_built_in_preset_gives_its_reason() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = copy_of(&dir, &s, "Silhouette Cameo 2");
    click(&mut h, "Silhouette Cameo 2");
    assert!(disabled(&h, CORNERS));
    assert!(!ticked(&h, CORNERS));
    let card = card_of(&mut h, CORNERS);
    let why = flatcraft_device::NoCornerSpeed::FirmwareKnife;
    let why = flatcraft::ui::profiles_window::no_corner_speed(why);
    assert!(card.contains(why), "{card}");
    compensate(&mut h, "Host");
    assert!(!disabled(&h, CORNERS));
}

#[test]
fn a_dimmed_switch_keeps_its_choice() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = copy_of(&dir, &s, "Silhouette Cameo 2");
    let saved = |s: &SharedSession| store(s).plotter("user-mine").unwrap().corner_speed;
    compensate(&mut h, "Host");
    click(&mut h, CORNERS);
    assert!(!ticked(&h, CORNERS));
    for other in ["Firmware", "None"] {
        compensate(&mut h, other);
        assert!(disabled(&h, CORNERS), "{other}");
        // A click on the dimmed box changes nothing.
        click(&mut h, CORNERS);
        compensate(&mut h, "Host");
        assert!(!ticked(&h, CORNERS), "off, as before {other}");
    }
    // It is kept in the file too, while it is dimmed.
    compensate(&mut h, "Firmware");
    click(&mut h, "Save");
    assert!(!saved(&s));
    let t = plotter_toml(&dir, "user-mine");
    assert_eq!(t["corner_speed"].as_bool(), Some(false), "{t}");
    h.get_by_label(&format!("{CORNERS} (modified)"));
    // On stays on, although the box shows no tick while it is dimmed.
    compensate(&mut h, "Host");
    click(&mut h, &format!("{CORNERS} (modified)"));
    compensate(&mut h, "Firmware");
    click(&mut h, "Save");
    assert!(saved(&s));
    compensate(&mut h, "Host");
    assert!(ticked(&h, CORNERS));
}

/// A preset for a pen has a blade offset of 0. Host alone would start with
/// that and could not be saved, so the card names the blade offset first.
/// Following it ends in a saved preset with a switch that works.
#[test]
fn the_corner_switch_of_a_pen_preset_leads_to_a_usable_one() {
    const PEN: &str = "The blade offset is 0, so this preset is for a pen, and a pen always draws at one speed. For a blade, set Blade offset first, then set Knife compensation to Host.";
    const SPEED: &str = "Then turn on Send speed (VS).";
    for (from, knives, speed) in [
        ("Silhouette Cameo 2", &["None", "Firmware"][..], false),
        ("File Output (HPGL)", &["None"], true),
    ] {
        for knife in knives {
            let what = format!("{from}, {knife}");
            let dir = tempfile::tempdir().unwrap();
            let s = session(&dir);
            let mut h = copy_of(&dir, &s, from);
            // Firmware is what the copy starts with.
            if *knife != "Firmware" {
                compensate(&mut h, knife);
            }
            // A field out of sight takes no click.
            h.get_by_label("Blade offset (mm)").scroll_to_me();
            h.run_plan();
            type_into(&mut h, "Blade offset (mm)", "0");
            click(&mut h, "Save");
            let p = store(&s).plotter("user-mine").unwrap();
            assert_eq!(p.blade_offset_mm, 0.0, "{what}");
            assert!(disabled(&h, CORNERS), "{what}");
            let card = card_of(&mut h, CORNERS);
            assert!(card.contains(PEN), "{what}: {card}");
            assert_eq!(card.contains(SPEED), speed, "{what}: {card}");
            // Label and field have the mark of a saved change by now.
            let offset = h
                .query_by_label("Blade offset (mm)")
                .map_or("Blade offset (mm) (modified)", |_| "Blade offset (mm)");
            type_into(&mut h, offset, "0.3");
            assert!(!card_of(&mut h, CORNERS).contains(PEN), "{what}");
            let knife = h
                .query_by_role_and_label(Role::ComboBox, "Knife compensation")
                .map_or("Knife compensation (modified)", |_| "Knife compensation");
            h.get_by_role_and_label(Role::ComboBox, knife).click();
            h.run_plan();
            click(&mut h, "Host");
            if speed {
                click(&mut h, "Send speed (VS)");
            }
            assert!(!disabled(&h, CORNERS), "{what}");
            assert!(ticked(&h, CORNERS), "{what}");
            click(&mut h, "Save");
            let p = store(&s).plotter("user-mine").unwrap();
            assert_eq!(p.corner_speed_why(), None, "{what}");
            assert!(p.corner_speed, "{what}");
            assert_eq!(
                p.knife_compensation,
                flatcraft_device::KnifeCompensation::Host {
                    offset_mm: 0.3,
                    pivot_threshold_deg: 0.0
                },
                "{what}"
            );
        }
    }
}

/// The one cutter whose switch is off at the start says why, also before a
/// speed is set, and no other one does.
#[test]
fn the_vevor_eh_720ts_says_why_the_switch_starts_off() {
    const WHY: &str = "This cutter stores every speed it gets in its panel, and nobody knows yet if many changes wear it out. That is why this is off at the start.";
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = copy_of(&dir, &s, "Vevor EH-720TS");
    assert!(disabled(&h, CORNERS));
    assert!(card_of(&mut h, CORNERS).contains(WHY));
    click(&mut h, "Send speed (VS)");
    assert!(!disabled(&h, CORNERS));
    assert!(!ticked(&h, CORNERS), "off at the start");
    let card = card_of(&mut h, CORNERS);
    assert!(card.contains(WHY), "{card}");
    click(&mut h, CORNERS);
    assert!(ticked(&h, CORNERS), "the person can turn it on");
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = copy_of(&dir, &s, "Vevor SK-720T");
    assert!(!card_of(&mut h, CORNERS).contains("wear it out"));
}

/// Host starts with the blade offset the page shows.
#[test]
fn picking_host_fills_in_0_45() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = copy_of(&dir, &s, "Silhouette Cameo 2");
    compensate(&mut h, "Host");
    click(&mut h, "Save");
    let p = store(&s).plotter("user-mine").unwrap();
    assert_eq!(p.blade_offset_mm, 0.45);
    assert_eq!(
        p.knife_compensation,
        flatcraft_device::KnifeCompensation::Host {
            offset_mm: 0.45,
            pivot_threshold_deg: 0.0
        }
    );
}

/// What the Blade offset card says about small details is what the preset
/// does.
#[test]
fn the_blade_offset_card_says_what_counts_from_it() {
    use flatcraft::ui::profiles_window::{BLADE_ALONE, BLADE_AND_DETAILS};
    for (from, separate) in [("Silhouette Cameo 2", true), ("File Output (HPGL)", false)] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let mut h = copy_of(&dir, &s, from);
        let card = card_of(&mut h, "Blade offset (mm)");
        assert_eq!(card.contains(BLADE_ALONE), separate, "{from}: {card}");
        assert_eq!(
            card.contains(BLADE_AND_DETAILS),
            !separate,
            "{from}: {card}"
        );
        let limit = store(&s).plotter("user-mine").unwrap().limit_offset_mm();
        type_into(&mut h, "Blade offset (mm)", "0.6");
        click(&mut h, "Save");
        let now = store(&s).plotter("user-mine").unwrap().limit_offset_mm();
        assert_eq!(now, if separate { limit } else { 0.6 }, "{from}");
    }
}

/// The Protocol of an export preset is a dimmed label that still shows
/// its card on hover, as the HPGL one does.
#[test]
fn the_export_protocol_label_shows_its_card() {
    let dir = tempfile::tempdir().unwrap();
    own_export(&dir);
    let s = session(&dir);
    let mut h = common::harness_sized(&dir, s.clone(), [1400.0, 2400.0], 8, |app| app);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    open(&mut h, "Plotters");
    click(&mut h, "Cut file");
    let at = h
        .get_by(|n| n.role() == Role::Label && n.label().as_deref() == Some("Protocol"))
        .rect()
        .center();
    clear_hover(&mut h);
    h.hover_at(egui::pos2(at.x, at.y));
    for _ in 0..10 {
        h.run_plan();
    }
    assert!(
        h.query_all_by_label_contains("An HPGL preset writes HPGL into a file.")
            .next()
            .is_some(),
        "the Protocol card shows on the export label"
    );
}

/// A user copy of an HPGL cutter on USB: every HPGL form, the USB ids
/// dimmed, and Send speed (VS) only where the speed unit is known.
#[test]
fn an_hpgl_usb_preset_dims_speed_without_a_range() {
    use flatcraft::ui::profiles_window::{HPGL_FILE_ONLY, HPGL_USB_IDS_FIXED, SPEED_UNKNOWN};
    use flatcraft_device::store::HPGL_USB_IDS_ONLY;
    assert!(HPGL_FILE_ONLY.starts_with("HPGL goes into a file here."));
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = common::harness_sized(&dir, s.clone(), [1400.0, 2400.0], 8, |app| app);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    open(&mut h, "Plotters");
    click(&mut h, "Jinka XL Pro 721");
    ask_save_as(&mut h);
    type_into(&mut h, "Preset name", "My Jinka");
    assert!(!disabled(&h, "HPGL form"));
    assert!(disabled(&h, "Send speed (VS)"), "no speed unit known");
    assert!(disabled(&h, "Transport"));
    assert!(disabled(&h, "USB vendor id"));
    assert!(disabled(&h, "USB product id"));
    let says = |h: &mut AppHarness, label: &str, text: &str| {
        clear_hover(h);
        let at = h.get_by_label(label).rect().center();
        h.hover_at(egui::pos2(at.x, at.y));
        for _ in 0..10 {
            h.run_plan();
        }
        h.query_all_by_label_contains(text).next().is_some()
    };
    assert!(says(&mut h, "Send speed (VS)", SPEED_UNKNOWN));
    assert!(says(&mut h, "Transport", HPGL_USB_IDS_ONLY));
    // The id rows give their own reason: the Transport card's advice
    // (set the transport to File) cannot be followed on them.
    for row in ["USB vendor id", "USB product id"] {
        assert!(says(&mut h, row, HPGL_USB_IDS_FIXED), "{row}");
        assert!(
            h.query_all_by_label_contains(HPGL_USB_IDS_ONLY)
                .next()
                .is_none(),
            "{row} shows the Transport card"
        );
    }
    clear_hover(&mut h);
    h.get_by_role_and_label(Role::ComboBox, "HPGL form").click();
    h.run_plan();
    for v in flatcraft_device::HpglVariant::ALL {
        assert!(h.query_by_label(v.label()).is_some(), "{}", v.label());
    }
    h.key_press(egui::Key::Escape);
    h.run_plan();
    click(&mut h, "Save");
    let t = plotter_toml(&dir, "user-my-jinka");
    let speed = t
        .get("protocol")
        .and_then(|p| p.get("Hpgl"))
        .and_then(|p| p.get("speed"));
    assert!(speed.is_none(), "{t:?}");
    // A Vevor knows its speed unit: Send speed (VS) is on offer, and its
    // first speed is in its range.
    click(&mut h, "Vevor EH-720TS");
    ask_save_as(&mut h);
    type_into(&mut h, "Preset name", "My Vevor");
    assert!(!disabled(&h, "Send speed (VS)"));
    click(&mut h, "Send speed (VS)");
    assert!(!disabled(&h, "Speed (VS)"));
    click(&mut h, "Save");
    let t = plotter_toml(&dir, "user-my-vevor");
    assert_eq!(t["protocol"]["Hpgl"]["speed"].as_integer(), Some(20));
}

/// On a Silhouette that FlatCraft steers 0.9 is the size of the blade.
#[test]
fn the_host_offset_knows_the_size_of_a_blade() {
    let size = "That looks like the size of the blade. The offset is half of it: 0.45 mm.";
    for (from, hints) in [("silhouette-cameo-2", true), ("jinka-xl-pro-721", false)] {
        let dir = tempfile::tempdir().unwrap();
        let plotters = dir.path().join("profiles/plotters");
        std::fs::create_dir_all(&plotters).unwrap();
        let own = format!(
            "id = \"own\"\nname = \"own\"\ninherits = \"{from}\"\nknife_compensation = {{ Host = {{ offset_mm = 0.3, pivot_threshold_deg = 0.0 }} }}\n"
        );
        std::fs::write(plotters.join("own.toml"), own).unwrap();
        let s = session(&dir);
        let mut h = harness(&dir, &s);
        open(&mut h, "Plotters");
        click(&mut h, "own");
        assert!(h.query_by_label(size).is_none());
        type_into(&mut h, "Host offset (mm)", "0.9");
        assert_eq!(h.query_by_label(size).is_some(), hints, "{from}");
        if hints {
            click(&mut h, "Use 0.45");
            assert!(h.query_by_label(size).is_none());
            let label = value(&h, "Host offset (mm)");
            let shown = h.get_by_label(&label).accesskit_node().value();
            assert_eq!(shown.as_deref(), Some("0.45"));
        }
    }
}
