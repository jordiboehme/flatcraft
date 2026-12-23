//! Notes on presets: plotter notes are edited in Machines,
//! material notes live in the own layer of the material database; the
//! Job card shows both when the preset is picked.

mod common;
use common::RunPlan;

use common::{AppHarness, app_mut, harness_sized, session, to_layout};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::json;

fn harness(dir: &tempfile::TempDir, s: &SharedSession) -> AppHarness {
    harness_sized(dir, s.clone(), [1400.0, 900.0], 8, |app| app)
}

/// Goes to Machines and opens a tab there: "Plotters" is Presets.
fn open(h: &mut AppHarness, tab: &str) {
    let ctx = h.ctx.clone();
    let go = flatcraft::ui::Action::SetWorkspace(flatcraft::ui::Workspace::Machines);
    app_mut(h).apply(&ctx, vec![go]);
    h.run_plan();
    let tab = if tab == "Plotters" { "Presets" } else { tab };
    h.get_by_role_and_label(Role::Tab, tab).click();
    h.run_plan();
}

/// Scrolls `label` into view and clicks it.
fn click(h: &mut AppHarness, label: &str) {
    h.get_by_label(label).scroll_to_me();
    h.run_plan();
    h.get_by_label(label).click();
    h.run_plan();
}

/// Clicks into the field and types `text` without leaving it.
fn type_into(h: &mut AppHarness, label: &str, text: &str) {
    h.get_by_label(label).scroll_to_me();
    h.run_plan();
    h.get_by_label(label).click();
    h.run_plan();
    h.get_by_label(label).type_text(text);
    h.run_plan();
}

fn disabled(h: &AppHarness, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

/// A user plotter preset without a parent: the whole Cameo 2, as a file
/// of its own.
fn solo_plotter(dir: &tempfile::TempDir) -> std::path::PathBuf {
    let store = flatcraft_device::ProfileStore::load(dir.path()).unwrap();
    let mut p = store.plotter("silhouette-cameo-2").unwrap();
    p.id = "solo".into();
    p.name = "Solo".into();
    p.inherits = None;
    p.notes = None;
    let plotters = dir.path().join("profiles/plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    let file = plotters.join("solo.toml");
    std::fs::write(&file, toml::to_string(&p).unwrap()).unwrap();
    file
}

#[test]
fn notes_on_a_system_preset_are_kept_beside_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Plotters");
    click(&mut h, "Silhouette Cameo 2");
    assert!(disabled(&h, "Scale x"), "the preset stays read-only");
    assert!(
        !disabled(&h, "Preset notes"),
        "but its notes are the person's"
    );
    assert!(disabled(&h, "Save notes"), "nothing to save yet");
    type_into(&mut h, "Preset notes", "Blade holder sticks: tap it.");
    assert!(!disabled(&h, "Save notes"));
    click(&mut h, "Save notes");
    let st = s.lock().unwrap();
    assert_eq!(
        st.profiles
            .plotter("silhouette-cameo-2")
            .unwrap()
            .notes
            .as_deref(),
        Some("Blade holder sticks: tap it.")
    );
    let profiles = dir.path().join("profiles");
    assert!(profiles.join(flatcraft_device::PRESET_NOTES_FILE).exists());
    assert!(
        !profiles.join("plotters").exists(),
        "no user preset was made"
    );
}

#[test]
fn notes_on_a_user_preset_save_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Plotters");
    click(&mut h, "Silhouette Cameo 2");
    click(&mut h, flatcraft::ui::profiles_window::SAVE_AS);
    h.get_by_label("Preset name").click();
    h.run_plan();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_plan();
    h.get_by_label("Preset name").type_text("My Cameo");
    h.run_plan();
    h.key_press(egui::Key::Enter);
    h.run_plan();
    h.run_plan();
    assert!(
        h.query_by_label("Save notes").is_none(),
        "Save preset does it"
    );
    type_into(&mut h, "Preset notes", "Lives on the left desk.");
    click(&mut h, "Save preset");
    let text =
        std::fs::read_to_string(dir.path().join("profiles/plotters/user-my-cameo.toml")).unwrap();
    assert!(text.contains("Lives on the left desk."), "{text}");
}

#[test]
fn the_job_card_shows_the_notes_of_the_picked_presets() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    {
        let mut st = s.lock().unwrap();
        // Material notes are the person's, in the own layer.
        flatcraft_materials::own::save_notes(
            dir.path(),
            &[(
                "adhesive-vinyl-permanent".to_string(),
                "Weed within a day.".to_string(),
            )]
            .into(),
        )
        .unwrap();
        st.reload_materials();
        st.profiles
            .set_plotter_notes("file-output-gpgl-cameo2", "Check the output folder.")
            .unwrap();
        st.execute(
            "job.set_material",
            json!({ "id": "adhesive-vinyl-permanent" }),
            Origin::User,
        )
        .unwrap();
        st.execute(
            "job.set_plotter",
            json!({ "id": "file-output-gpgl-cameo2" }),
            Origin::User,
        )
        .unwrap();
    }
    // The notes are in the Material tips section, which starts folded.
    s.lock()
        .unwrap()
        .prefs
        .panel_sections
        .insert("job.tips".into(), true);
    let mut h = harness(&dir, &s);
    to_layout(&mut h);
    h.run_plan();
    h.get_by_label("Weed within a day.");
    h.get_by_label("Check the output folder.");
    s.lock()
        .unwrap()
        .execute(
            "job.set_material",
            json!({ "id": "cardstock-light" }),
            Origin::User,
        )
        .unwrap();
    h.run_plan();
    assert!(h.query_by_label("Weed within a day.").is_none());
    h.get_by_label("Check the output folder.");
}

#[test]
fn a_user_preset_without_a_parent_saves_its_notes_too() {
    let dir = tempfile::tempdir().unwrap();
    let file = solo_plotter(&dir);
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Plotters");
    click(&mut h, "Solo");
    assert!(disabled(&h, "Save notes"), "nothing to save yet");
    type_into(&mut h, "Preset notes", "The spare one, from the attic.");
    click(&mut h, "Save notes");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("The spare one, from the attic."), "{text}");
    assert!(text.contains("scale_x = 1"), "{text}");
    assert_eq!(
        s.lock()
            .unwrap()
            .profiles
            .plotter("solo")
            .unwrap()
            .notes
            .as_deref(),
        Some("The spare one, from the attic.")
    );
}

#[test]
fn save_notes_keeps_the_other_edits_that_are_not_saved() {
    let dir = tempfile::tempdir().unwrap();
    let file = solo_plotter(&dir);
    let s = session(&dir);
    let mut h = harness(&dir, &s);
    open(&mut h, "Plotters");
    click(&mut h, "Solo");
    // An edit of the scale that is not saved, then the notes.
    let scale = h
        .query_by_label("Scale x (modified)")
        .map_or("Scale x", |_| "Scale x (modified)");
    h.get_by_label(scale).click();
    h.run_plan();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_plan();
    h.get_by_label(scale).type_text("1.01");
    h.run_plan();
    h.key_press(egui::Key::Enter);
    h.run_plan();
    type_into(&mut h, "Preset notes", "The spare one, from the attic.");
    click(&mut h, "Save notes");
    h.run_plan();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("The spare one, from the attic."), "{text}");
    assert!(
        text.contains("scale_x = 1.0\n"),
        "only the notes were written: {text}"
    );
    let d = common::app(&h).ui.profiles.plotter.as_ref().unwrap();
    assert_eq!(d.edit.scale_x, 1.01, "the unsaved scale edit stays");
    assert_eq!(d.saved.scale_x, 1.0);
    assert_eq!(
        d.edit.notes.as_deref(),
        Some("The spare one, from the attic.")
    );
    assert_eq!(d.saved.notes, d.edit.notes, "the notes count as saved");
    assert!(d.changed(), "the scale edit is still unsaved");
}
