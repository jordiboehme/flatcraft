//! A plotter preset is changed by changing it: every value of a built-in
//! preset can be edited, and one button saves the changes for the machine.
//! See docs/design/ui-rules.md, "Changing a preset".

use crate::common;
use common::RunPlan as _;

use std::path::Path;
use std::sync::{Arc, Mutex};

use common::held::{add_machine, run, runner, send};
use common::preset_page::{CONNECTION, button, dimmed, fold, press, value};
use common::{AppHarness, app, app_mut, import_square};
use egui::accesskit::Role;
use egui::{Key, Modifiers, Rect};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::devices::Polling;
use flatcraft::ui::machines::Tab;
use flatcraft::ui::profiles_window::{self as presets, OTHERS, SAVE_AS};
use flatcraft::ui::{Action, Workspace};
use flatcraft_device::PresetInfo;
use flatcraft_device::link::fake::{FakeEvent, FakeFinder};
use flatcraft_device::link::{Finder, Found};
use flatcraft_engine::machine_preset::{PRESET_BUSY, PRESET_MARKED};
use flatcraft_engine::machines::{EjectReason, MachineId, Machines};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::Session;
use flatcraft_mcp::SharedSession;
use serde_json::json;

const CAMEO: &str = "silhouette-cameo-2";
const NAME: &str = "Silhouette Cameo 2";
const COPY: &str = "user-my-silhouette-cameo-2";
const BLADE: &str = "Blade offset (mm)";
const SAVE_FOR: &str = "Save for Silhouette Cameo 2";
const SAVE_NEW: &str = "Save as my own preset";
const MORE: &str = "More ways to save";

const WIDE: [f32; 2] = [1400.0, 900.0];
const TALL: [f32; 2] = [1400.0, 2400.0];
const SMALL: [f32; 2] = [900.0, 600.0];

// ---------------------------------------------------------------- helpers

fn own_preset(dir: &Path, id: &str, name: &str, body: &str) {
    let plotters = dir.join("profiles/plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    let text = format!("id = \"{id}\"\nname = \"{name}\"\n{body}");
    std::fs::write(plotters.join(format!("{id}.toml")), text).unwrap();
}

fn copy_of_the_cameo(dir: &Path, id: &str, name: &str) {
    own_preset(dir, id, name, "inherits = \"silhouette-cameo-2\"\n");
}

fn preset_file(dir: &Path, id: &str) -> std::path::PathBuf {
    dir.join("profiles/plotters").join(format!("{id}.toml"))
}

/// A session with File Output and the USB machines `usb` (preset, name), and
/// one Cameo 2 plugged in; a square on the design, which is for the Cameo 2
/// when there is one.
fn rig(dir: &tempfile::TempDir, usb: &[(&str, &str)]) -> (SharedSession, Vec<MachineId>) {
    std::fs::create_dir_all(dir.path().join("output")).unwrap();
    let mut machines = Machines::seeded(Some(dir.path().join("output")));
    let ids = usb
        .iter()
        .enumerate()
        .map(|(i, (preset, name))| {
            let info = PresetInfo {
                id: (*preset).into(),
                name: (*name).into(),
                system: true,
                inherits: None,
                simulator: false,
                developer: false,
                import_hint: None,
            };
            machines.add_with_serial(&info, false, Some(format!("SER{}", i + 1)))
        })
        .collect();
    machines.save(dir.path()).unwrap();
    let found = Found {
        port: "usb-1".into(),
        vid: 0x0b4d,
        pid: 0x112b,
        serial: Some("SER1".into()),
        strings: Default::default(),
    };
    let bus = FakeFinder::new(vec![(found, vec![FakeEvent::status("0"); 4])]);
    let profiles = flatcraft_device::ProfileStore::load(&dir.path().join("profiles")).unwrap();
    let prefs = Preferences {
        offer_save: false,
        ..Preferences::default()
    };
    let bus = Arc::new(bus) as Arc<dyn Finder>;
    let s = Session::with_finder(profiles, prefs, true, dir.path().to_path_buf(), bus);
    let s = Arc::new(Mutex::new(s));
    if usb.iter().any(|(p, _)| *p == CAMEO) {
        run(&s, "job.set_plotter", json!({ "id": CAMEO }));
    }
    import_square(&s);
    (s, ids)
}

fn cameo(dir: &tempfile::TempDir) -> (SharedSession, MachineId) {
    let (s, ids) = rig(dir, &[(CAMEO, NAME)]);
    (s, ids[0].clone())
}

fn window(dir: &tempfile::TempDir, s: &SharedSession, size: [f32; 2]) -> AppHarness {
    let start = std::time::Instant::now();
    let mut h = common::harness_sized(dir, s.clone(), size, 8, move |a| {
        a.with_clock(move || start)
            .with_device_polling(Polling::Inline)
    });
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    h.run_plan();
    h
}

fn go(h: &mut AppHarness, w: Workspace) {
    let ctx = h.ctx.clone();
    app_mut(h).apply(&ctx, vec![Action::SetWorkspace(w)]);
    h.run_plan();
    h.run_plan();
}

fn to_tab(h: &mut AppHarness, tab: Tab) {
    go(h, Workspace::Machines);
    h.get_by_role_and_label(Role::Tab, tab.name()).click();
    h.run_plan();
}

/// Presets, on the preset of the machine `name`.
fn page_of(h: &mut AppHarness, name: &str) {
    to_tab(h, Tab::Presets);
    click_machine(h, name);
}

/// A click on a machine of the list, or its pick when the list is folded
/// to its rail.
fn click_machine(h: &mut AppHarness, name: &str) {
    let main = app(h).ui.manage.rect.expect("Machines shows");
    let listed = h
        .query_all_by_role_and_label(Role::Button, name)
        .any(|n| n.rect().right() <= main.left());
    if !listed {
        let machines = app(h).session.lock().unwrap().machines.clone();
        let m = machines.list.into_iter().find(|m| m.name == name);
        let manage = &mut app_mut(h).ui.manage;
        manage.selected = Some(m.expect("a machine").id);
        h.run_plan();
        h.run_plan();
        return;
    }
    h.query_all_by_role_and_label(Role::Button, name)
        .min_by(|a, b| a.rect().left().total_cmp(&b.rect().left()))
        .expect("a machine")
        .click();
    h.run_plan();
}

fn click_preset(h: &mut AppHarness, name: &str) {
    let row = |h: &AppHarness| preset_row(h, name).expect("a preset").center();
    h.query_all_by_role_and_label(Role::Button, name)
        .max_by(|a, b| a.rect().left().total_cmp(&b.rect().left()))
        .expect("a preset")
        .scroll_to_me();
    h.run_plan();
    let at = row(h);
    common::click_at(h, at);
    h.run_plan();
}

/// The row of a preset in the list, right of the machines.
fn preset_row(h: &AppHarness, name: &str) -> Option<Rect> {
    let left = app(h).ui.manage.rect?.left();
    h.query_all_by_role_and_label(Role::Button, name)
        .map(|n| n.rect())
        .find(|r| r.left() > left && r.left() < left + 100.0)
}

/// Types into a value without leaving its field.
fn type_only(h: &mut AppHarness, label: &str, text: &str) {
    let label = value(h, label);
    h.get_by_label(&label).scroll_to_me();
    h.run_plan();
    h.get_by_label(&label).click();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_plan();
    h.get_by_label(&label).type_text(text);
    h.run_plan();
}

fn type_into(h: &mut AppHarness, label: &str, text: &str) {
    type_only(h, label, text);
    h.key_press(Key::Enter);
    h.run_plan();
    h.run_plan();
}

fn shows(h: &AppHarness, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

fn notices(h: &AppHarness, text: &str) -> usize {
    let all = &app(h).ui.toasts;
    all.iter().filter(|t| t.text == text).count()
}

/// The hover card at `at` says `text`.
fn card_at(h: &mut AppHarness, at: egui::Pos2, text: &str) -> bool {
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    let count = |h: &AppHarness| h.query_all_by_label_contains(text).count();
    let before = count(h);
    h.hover_at(at);
    for _ in 0..4 {
        h.run_plan();
    }
    let says = count(h) > before;
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    says
}

fn card_says(h: &mut AppHarness, name: &str, text: &str) -> bool {
    let at = button(h, name).unwrap().rect().center();
    card_at(h, at, text)
}

fn preset_of(dir: &Path, id: &MachineId) -> String {
    let all = Machines::read(dir).unwrap();
    all.get(id).unwrap().profile_id.clone()
}

fn offset(s: &SharedSession, id: &str) -> f64 {
    let g = s.lock().unwrap();
    g.profiles.plotter(id).unwrap().blade_offset_mm
}

/// The blade offset Prepare plans the open design with.
fn planned(h: &mut AppHarness) -> f64 {
    go(h, Workspace::Prepare);
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(h), &ctx);
    snap.cut_plotter.as_ref().unwrap().blade_offset_mm
}

fn draft(h: &AppHarness) -> &presets::Draft<flatcraft_device::PlotterProfile> {
    app(h).ui.profiles.plotter.as_ref().expect("a preset")
}

/// The Undo of the notice: the lowest one, the app bar has an Undo too.
fn click_undo(h: &mut AppHarness) {
    h.query_all_by_role_and_label(Role::Button, "Undo")
        .max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .expect("a notice with Undo")
        .click();
    h.run_plan();
    h.run_plan();
}

fn own_files(dir: &Path) -> usize {
    std::fs::read_dir(dir.join("profiles/plotters")).map_or(0, Iterator::count)
}

// ---------------------------------------------------------------- one value

/// The owner's path: change a value of the built-in preset, press the one
/// button, and the machine cuts with it.
#[test]
fn a_changed_value_reaches_the_machine() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    page_of(&mut h, NAME);
    assert_eq!(draft(&h).id, CAMEO);
    assert!(!h.get_by_label(BLADE).accesskit_node().is_disabled());
    assert!(button(&h, SAVE_FOR).is_none(), "nothing is changed");
    assert!(shows(&h, "Used by Silhouette Cameo 2."));
    type_into(&mut h, BLADE, "0.40");
    assert!(shows(&h, "You changed 1 value."));
    assert!(card_says(
        &mut h,
        SAVE_FOR,
        "Makes your own preset My Silhouette Cameo 2 with these values and uses it for Silhouette Cameo 2. The built-in one stays as it is, so you can always go back."
    ));
    press(&mut h, SAVE_FOR);
    assert_eq!(preset_of(dir.path(), &id), COPY);
    let text = "Silhouette Cameo 2 uses My Silhouette Cameo 2 now.";
    assert_eq!(notices(&h, text), 1);
    assert_eq!(draft(&h).id, COPY, "the page shows the new one");
    assert!(button(&h, "Save").is_none(), "nothing is left to save");
    assert_eq!(offset(&s, CAMEO), 0.45, "the built-in one never changes");
    assert_eq!(offset(&s, COPY), 0.4);
    assert_eq!(planned(&mut h), 0.4);
    // Undo brings everything back.
    click_undo(&mut h);
    assert_eq!(preset_of(dir.path(), &id), CAMEO);
    assert!(!preset_file(dir.path(), COPY).exists());
    assert_eq!(planned(&mut h), 0.45);
    // What was typed is back in the page, not saved.
    to_tab(&mut h, Tab::Presets);
    assert_eq!(draft(&h).id, CAMEO);
    assert_eq!(draft(&h).edit.blade_offset_mm, 0.4);
    assert_eq!(draft(&h).saved.blade_offset_mm, 0.45);
    assert!(button(&h, SAVE_FOR).is_some());
}

#[test]
fn an_own_preset_is_saved_in_place() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), "user-mine", "Mine");
    let (s, ids) = rig(&dir, &[("user-mine", "Kitchen")]);
    let mut h = window(&dir, &s, WIDE);
    page_of(&mut h, "Kitchen");
    type_into(&mut h, BLADE, "0.4");
    type_into(&mut h, "Scale x", "1.01");
    assert!(shows(&h, "You changed 2 values."));
    assert!(
        !shows(&h, "The change counts for"),
        "it is this one's alone"
    );
    press(&mut h, "Save");
    assert_eq!(notices(&h, "Saved Mine."), 1);
    assert_eq!(offset(&s, "user-mine"), 0.4);
    assert_eq!(preset_of(dir.path(), &ids[0]), "user-mine");
    assert_eq!(own_files(dir.path()), 1, "no copy");
    // It differs from the built-in one, and says so.
    h.get_by_label("Blade offset (mm) (modified)");
    assert!(!draft(&h).changed());
}

/// Two machines on one own preset: Save counts for both and says it, and
/// "Save only for ..." gives one of them its own.
#[test]
fn a_shared_preset_changes_for_all_or_for_one() {
    let garage = [("user-shop", "Kitchen"), ("user-shop", "Garage")];
    let three = [garage[0], garage[1], ("user-shop", "Attic")];
    for (all, line) in [
        (
            &garage[..],
            "Kitchen and Garage use it. The change counts for both.",
        ),
        (
            &three[..],
            "Kitchen, Garage and Attic use it. The change counts for all of them.",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        copy_of_the_cameo(dir.path(), "user-shop", "Shop");
        let (s, _) = rig(&dir, all);
        let mut h = window(&dir, &s, WIDE);
        page_of(&mut h, "Garage");
        assert!(!shows(&h, line));
        type_into(&mut h, BLADE, "0.4");
        assert!(shows(&h, line));
        press(&mut h, "Save");
        assert_eq!(offset(&s, "user-shop"), 0.4);
        assert_eq!(own_files(dir.path()), 1);
    }
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), "user-shop", "Shop");
    let (s, ids) = rig(&dir, &garage);
    let mut h = window(&dir, &s, WIDE);
    page_of(&mut h, "Garage");
    type_into(&mut h, BLADE, "0.4");
    press(&mut h, MORE);
    press(&mut h, "Save only for Garage");
    assert_eq!(preset_of(dir.path(), &ids[0]), "user-shop");
    assert_eq!(preset_of(dir.path(), &ids[1]), "user-shop-2");
    assert_eq!(offset(&s, "user-shop"), 0.45);
    assert_eq!(offset(&s, "user-shop-2"), 0.4);
    assert_eq!(notices(&h, "Garage uses Shop (2) now."), 1);
    assert_eq!(draft(&h).id, "user-shop-2");
    click_undo(&mut h);
    assert_eq!(preset_of(dir.path(), &ids[1]), "user-shop");
    assert!(!preset_file(dir.path(), "user-shop-2").exists());
}

/// The machine of the page is not among those that use the preset.
#[test]
fn a_preset_of_another_machine_says_whose_it_is() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), "user-shop", "Shop");
    let (s, ids) = rig(&dir, &[("user-shop", "Kitchen"), (CAMEO, "Garage")]);
    let mut h = window(&dir, &s, WIDE);
    page_of(&mut h, "Garage");
    click_preset(&mut h, "Shop");
    type_into(&mut h, BLADE, "0.4");
    assert!(shows(&h, "Used by Kitchen."));
    press(&mut h, MORE);
    press(&mut h, "Save only for Garage");
    assert_eq!(preset_of(dir.path(), &ids[1]), "user-shop-2");
    assert_eq!(offset(&s, "user-shop"), 0.45);
}

/// The menu makes a new preset with the changes in it, under the name the
/// person types.
#[test]
fn the_menu_saves_the_changes_as_a_new_preset() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    page_of(&mut h, NAME);
    type_into(&mut h, BLADE, "0.4");
    press(&mut h, MORE);
    assert!(
        button(&h, "Save only for Silhouette Cameo 2").is_none(),
        "that is what the button does already"
    );
    press(&mut h, SAVE_AS);
    h.get_by_label("Preset name").click();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_plan();
    h.get_by_label("Preset name").type_text("Thin");
    h.run_plan();
    h.key_press(Key::Enter);
    h.run_plan();
    h.run_plan();
    assert_eq!(offset(&s, "user-thin"), 0.4);
    assert_eq!(preset_of(dir.path(), &id), CAMEO, "no machine changed");
    assert!(shows(&h, "No machine uses this preset yet"));
}

/// A name typed into an own preset is the name the new one gets.
#[test]
fn a_typed_name_goes_with_the_copy() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), "user-shop", "Shop");
    let (s, ids) = rig(&dir, &[("user-shop", "Kitchen"), ("user-shop", "Garage")]);
    let mut h = window(&dir, &s, WIDE);
    page_of(&mut h, "Garage");
    type_into(&mut h, "Name", "Garage values");
    press(&mut h, MORE);
    press(&mut h, "Save only for Garage");
    assert_eq!(preset_of(dir.path(), &ids[1]), "user-garage-values");
    let g = s.lock().unwrap();
    assert_eq!(g.profiles.plotter("user-shop").unwrap().name, "Shop");
}

// ---------------------------------------------------------------- when it cannot be saved

/// A machine with a job or a mark keeps its preset; the values can still be
/// saved as a new one, and nothing typed is lost.
#[test]
fn a_busy_or_marked_machine_waits_and_keeps_the_changes() {
    for busy in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let (s, id) = cameo(&dir);
        if busy {
            let job = send(&s, &id);
            runner(&s).wait_settled(job);
        } else {
            let mut g = s.lock().unwrap();
            let why = Some(EjectReason::EndNotSeen);
            g.machines.set_marks(dir.path(), &id, false, why).unwrap();
        }
        let why = if busy { PRESET_BUSY } else { PRESET_MARKED };
        let mut h = window(&dir, &s, WIDE);
        page_of(&mut h, NAME);
        type_into(&mut h, BLADE, "0.4");
        assert!(dimmed(&h, SAVE_FOR), "{why}");
        assert!(card_says(&mut h, SAVE_FOR, why));
        assert_eq!(draft(&h).edit.blade_offset_mm, 0.4);
        press(&mut h, MORE);
        assert!(!dimmed(&h, SAVE_AS));
        press(&mut h, SAVE_AS);
        press_dialog(&mut h, "Create");
        assert_eq!(offset(&s, COPY), 0.4);
        assert_eq!(preset_of(dir.path(), &id), CAMEO);
    }
}

fn press_dialog(h: &mut AppHarness, name: &str) {
    h.get_by_role_and_label(Role::Button, name).click();
    h.run_plan();
    h.run_plan();
}

/// The mark came after the frame that drew the button: the write says no,
/// no copy stays behind and the changes are still there.
#[test]
fn a_refused_save_keeps_the_changes() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    page_of(&mut h, NAME);
    type_into(&mut h, BLADE, "0.4");
    let mut other = Machines::read(dir.path()).unwrap();
    other.mark_needs_reset(dir.path(), &id).unwrap();
    press(&mut h, SAVE_FOR);
    assert_eq!(notices(&h, PRESET_MARKED), 1);
    assert_eq!(preset_of(dir.path(), &id), CAMEO);
    assert_eq!(own_files(dir.path()), 0);
    assert_eq!(draft(&h).id, CAMEO);
    assert_eq!(draft(&h).edit.blade_offset_mm, 0.4);
}

#[test]
fn a_built_in_preset_that_fits_no_machine_makes_a_copy_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    page_of(&mut h, NAME);
    fold(&mut h, OTHERS, true);
    click_preset(&mut h, "Silhouette Cameo 4");
    type_into(&mut h, BLADE, "0.4");
    assert!(button(&h, SAVE_FOR).is_none(), "another model");
    press(&mut h, SAVE_NEW);
    assert_eq!(draft(&h).id, "user-my-silhouette-cameo-4");
    assert_eq!(offset(&s, "user-my-silhouette-cameo-4"), 0.4);
    assert!(shows(&h, "No machine uses this preset yet"));
    assert_eq!(preset_of(dir.path(), &id), CAMEO);
}

/// Aimed at another plotter it cannot be this machine's any more.
#[test]
fn another_dialect_is_not_for_this_machine() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    page_of(&mut h, NAME);
    type_into(&mut h, BLADE, "0.4");
    assert!(button(&h, SAVE_FOR).is_some());
    fold(&mut h, CONNECTION, true);
    type_into(&mut h, "USB product id", "1137");
    assert!(button(&h, SAVE_FOR).is_none());
    assert!(button(&h, SAVE_NEW).is_some());
}

/// A form and a speed of its own are still for the same cutter.
#[test]
fn a_speed_for_an_hpgl_cutter_is_saved_for_it() {
    let dir = tempfile::tempdir().unwrap();
    let (s, ids) = rig(&dir, &[("vevor-eh-720ts", "Vevor")]);
    let mut h = window(&dir, &s, TALL);
    page_of(&mut h, "Vevor");
    h.get_by_label("Send speed (VS)").click();
    h.run_plan();
    press(&mut h, "Save for Vevor");
    let copy = preset_of(dir.path(), &ids[0]);
    assert_eq!(copy, "user-my-vevor-eh-720ts");
    click_undo(&mut h);
    assert_eq!(preset_of(dir.path(), &ids[0]), "vevor-eh-720ts");
}

/// The bar's button says which value is wrong, the value says it in red,
/// and a folded group with it opens.
#[test]
fn a_value_out_of_its_limits_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = cameo(&dir);
    let mut h = window(&dir, &s, TALL);
    page_of(&mut h, NAME);
    type_into(&mut h, "Scale x", "0");
    let why = "The scale must be above 0.";
    assert!(dimmed(&h, SAVE_FOR));
    assert!(card_says(&mut h, SAVE_FOR, why));
    let row = h.get_by_label("Scale x (modified)").rect();
    let line = h.get_by_label(why).rect();
    assert!(line.top() >= row.bottom() - 1.0 && line.top() < row.bottom() + 12.0);
    press(&mut h, MORE);
    assert!(dimmed(&h, SAVE_AS), "nothing stores such a value");
    h.key_press(Key::Escape);
    h.run_plan();
    press(&mut h, "Revert");
    assert!(!shows(&h, why));
    // A folded group.
    fold(&mut h, CONNECTION, true);
    type_into(&mut h, "Flatten tolerance (mm)", "50");
    fold(&mut h, CONNECTION, false);
    h.get_by_label("Flatten tolerance (mm) (modified)");
    assert!(shows(&h, "The flatten tolerance must be"));
}

// ---------------------------------------------------------------- back

#[test]
fn one_value_goes_back_by_its_arrow() {
    let dir = tempfile::tempdir().unwrap();
    own_preset(
        dir.path(),
        "user-mine",
        "Mine",
        "inherits = \"silhouette-cameo-2\"\nscale_x = 1.02\n",
    );
    let (s, _) = rig(&dir, &[(CAMEO, NAME), ("user-mine", "Kitchen")]);
    let mut h = window(&dir, &s, TALL);
    page_of(&mut h, NAME);
    assert!(button(&h, "Reset blade offset (mm)").is_none());
    type_into(&mut h, BLADE, "0.4");
    type_into(&mut h, "Scale x", "1.01");
    let card = "Back to 0.45, the value of Silhouette Cameo 2.";
    assert!(card_says(&mut h, "Reset blade offset (mm)", card));
    press(&mut h, "Reset blade offset (mm)");
    assert_eq!(draft(&h).edit.blade_offset_mm, 0.45);
    assert_eq!(draft(&h).edit.scale_x, 1.01, "the others stay");
    assert!(shows(&h, "You changed 1 value."));
    press(&mut h, "Reset scale x");
    assert!(!shows(&h, "You changed"));
    // An own preset goes back to the built-in one, not to what was stored.
    click_machine(&mut h, "Kitchen");
    assert_eq!(draft(&h).edit.scale_x, 1.02);
    press(&mut h, "Reset scale x");
    assert_eq!(draft(&h).edit.scale_x, 1.0);
    assert!(shows(&h, "You changed 1 value."), "it is not saved yet");
    press(&mut h, "Save");
    let g = s.lock().unwrap();
    assert_eq!(g.profiles.plotter("user-mine").unwrap().scale_x, 1.0);
}

/// Without a built-in one behind it, a value goes back to what is stored.
#[test]
fn a_preset_without_a_root_goes_back_to_what_is_stored() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = cameo(&dir);
    {
        let mut g = s.lock().unwrap();
        let mut p = g.profiles.plotter(CAMEO).unwrap();
        (p.id, p.name) = ("user-whole".into(), "Whole".into());
        (p.inherits, p.scale_y) = (None, 1.03);
        g.profiles.save_whole_plotter(&p).unwrap();
    }
    let mut h = window(&dir, &s, TALL);
    page_of(&mut h, NAME);
    click_preset(&mut h, "Whole");
    assert!(button(&h, "Reset scale y").is_none());
    type_into(&mut h, "Scale y", "1.5");
    let card = "Back to 1.03, the stored value.";
    assert!(card_says(&mut h, "Reset scale y", card));
    press(&mut h, "Reset scale y");
    assert_eq!(draft(&h).edit.scale_y, 1.03);
}

#[test]
fn revert_puts_all_values_back() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = cameo(&dir);
    let mut h = window(&dir, &s, TALL);
    page_of(&mut h, NAME);
    type_into(&mut h, BLADE, "0.4");
    type_only(&mut h, "Preset notes", "Tap it.");
    assert!(
        shows(&h, "You changed 1 value."),
        "the notes of a built-in preset have their own button"
    );
    let card = "Puts all values back as they were stored.";
    assert!(card_says(&mut h, "Revert", card));
    press(&mut h, "Revert");
    assert_eq!(draft(&h).edit.blade_offset_mm, 0.45);
    assert!(!shows(&h, "You changed"));
    assert_eq!(draft(&h).edit.notes.as_deref(), Some("Tap it."));
    // Notes alone make no copy.
    assert!(button(&h, SAVE_FOR).is_none());
    assert!(!dimmed(&h, "Save notes"));
}

#[test]
fn leaving_a_changed_built_in_preset_asks() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    page_of(&mut h, NAME);
    type_into(&mut h, BLADE, "0.4");
    click_machine(&mut h, "File Output");
    assert!(shows(&h, presets::DISCARD_TITLE));
    press(&mut h, presets::KEEP_EDITING);
    go(&mut h, Workspace::Layout);
    assert!(shows(&h, &presets::leave_body(NAME)));
    press_dialog(&mut h, presets::KEEP_EDITING);
    assert_eq!(draft(&h).edit.blade_offset_mm, 0.4);
    // The picked machine asks nothing: its preset shows already.
    click_machine(&mut h, NAME);
    assert!(!shows(&h, presets::DISCARD_TITLE));
}

// ---------------------------------------------------------------- the bar

/// The bar stays over the form, and it moves nothing when it comes: the
/// click into the next field must not miss.
#[test]
fn the_bar_stays_in_view_and_moves_nothing() {
    for size in [SMALL, WIDE] {
        for shared in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            copy_of_the_cameo(dir.path(), "user-shop", "Shop");
            let two = [("user-shop", "Kitchen"), ("user-shop", "Garage")];
            let one = [(CAMEO, "Kitchen")];
            let (s, _) = rig(&dir, if shared { &two[..] } else { &one[..] });
            let mut h = window(&dir, &s, size);
            page_of(&mut h, "Kitchen");
            let top = |h: &AppHarness| h.get_by_label("Knife compensation").rect().top();
            let before = top(&h);
            // Counted while it is typed.
            type_only(&mut h, "FC value", "19");
            assert!(shows(&h, "You changed 1 value."), "{size:?}");
            assert_eq!(top(&h), before, "{size:?}, shared: {shared}");
            h.key_press(Key::Enter);
            h.run_plan();
            // The last value of the page.
            h.get_by_label("Preset notes").scroll_to_me();
            h.run_plan();
            h.run_plan();
            let main = app(&h).ui.manage.rect.unwrap();
            let save = if shared { "Save" } else { "Save for Kitchen" };
            for name in [save, MORE, "Revert"] {
                let at = button(&h, name).unwrap_or_else(|| panic!("{name}, {size:?}"));
                assert!(main.contains_rect(at.rect()), "{name}: {:?}", at.rect());
            }
        }
    }
}

/// A click on the button while the number is still being typed counts it.
#[test]
fn a_number_being_typed_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    page_of(&mut h, NAME);
    type_only(&mut h, BLADE, "0.4");
    press(&mut h, SAVE_FOR);
    h.run_plan();
    assert_eq!(preset_of(dir.path(), &id), COPY);
    assert_eq!(offset(&s, COPY), 0.4);
}

/// A text that is no number: the click saves nothing, and no later change
/// is saved by it either.
#[test]
fn a_click_with_an_unreadable_number_saves_nothing_later() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    page_of(&mut h, NAME);
    type_only(&mut h, BLADE, "0.4");
    h.key_press(Key::X);
    h.get_by_label(BLADE).type_text("x");
    h.run_plan();
    press(&mut h, SAVE_FOR);
    h.run_plan();
    assert_eq!(preset_of(dir.path(), &id), CAMEO);
    assert!(!shows(&h, "You changed"));
    type_into(&mut h, "Scale x", "1.01");
    h.run_plan();
    assert_eq!(preset_of(dir.path(), &id), CAMEO, "nobody clicked");
    assert!(shows(&h, "You changed 1 value."));
}

#[test]
fn a_double_click_saves_once() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    page_of(&mut h, NAME);
    type_into(&mut h, BLADE, "0.4");
    let at = button(&h, SAVE_FOR).unwrap().rect().center();
    common::double_click_at(&mut h, at);
    h.run_plan();
    assert_eq!(preset_of(dir.path(), &id), COPY);
    assert_eq!(own_files(dir.path()), 1);
    assert_eq!(app(&h).ui.toasts.len(), 1);
}

/// Everything by keyboard: the value, the button, its menu.
#[test]
fn the_bar_works_with_the_keyboard() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    page_of(&mut h, NAME);
    type_into(&mut h, BLADE, "0.4");
    button(&h, SAVE_FOR).unwrap().focus();
    h.run_plan();
    for next in [MORE, "Revert"] {
        h.key_press(Key::Tab);
        h.run_plan();
        let on = button(&h, next).unwrap().accesskit_node().is_focused();
        assert!(on, "{next}");
    }
    button(&h, MORE).unwrap().focus();
    h.run_plan();
    h.key_press(Key::Enter);
    h.run_plan();
    assert!(button(&h, SAVE_AS).is_some(), "the menu is open");
    h.key_press(Key::Escape);
    h.run_plan();
    h.run_plan();
    assert!(button(&h, SAVE_AS).is_none());
    button(&h, SAVE_FOR).unwrap().focus();
    h.run_plan();
    h.key_press(Key::Enter);
    h.run_plan();
    h.run_plan();
    assert_eq!(preset_of(dir.path(), &id), COPY);
}

// ---------------------------------------------------------------- the page

/// The rows of the form of 56b09a31 for the Cameo 2, for a preset that
/// speaks HPGL into a file, and for an export.
const ROWS: [&str; 20] = [
    "Transport",
    "Units per mm",
    "Mirror x",
    "Mirror y",
    "Scale x",
    "Scale y",
    "Knife compensation",
    "Slow down at corners",
    "Ring direction",
    "Blade offset (mm)",
    "Speed min",
    "Speed max",
    "Force min",
    "Force max",
    "Passes min",
    "Passes max",
    "Steady feed",
    "Registration marks",
    "Auto blade",
    "Flatten tolerance (mm)",
];

/// A label or the text of a field that only shows a value.
fn has_row(h: &AppHarness, label: &str) -> bool {
    h.query_all_by(|n| n.label().as_deref() == Some(label))
        .next()
        .is_some()
}

#[test]
fn the_groups_hold_every_row_there_was() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), "user-mine", "Mine");
    let (s, _) = cameo(&dir);
    let mut h = window(&dir, &s, TALL);
    page_of(&mut h, NAME);
    assert!(!has_row(&h, "Transport"), "Connection starts folded");
    fold(&mut h, CONNECTION, true);
    fold(&mut h, OTHERS, true);
    let gpgl = [
        "Protocol",
        "Dialect",
        "USB vendor id",
        "USB product id",
        "FC value",
    ];
    let file = [
        "Protocol",
        "File extension",
        "HPGL form",
        "Send speed (VS)",
        "Speed (VS)",
    ];
    for (preset, more, own) in [
        (NAME, &gpgl[..], false),
        ("Mine", &gpgl[..], true),
        ("File Output (HPGL)", &file[..], false),
    ] {
        click_preset(&mut h, preset);
        for row in ROWS
            .iter()
            .chain(more)
            .chain(&["Vendor", "Model", "Preset notes"])
        {
            assert!(has_row(&h, row), "{preset}: {row}");
        }
        // The name of a built-in one is the heading; it is no field.
        let field = |l: &str| h.query_by_role_and_label(Role::TextInput, l).is_some();
        for l in ["Name", "Vendor", "Model"] {
            assert_eq!(field(l), own, "{preset}: {l}");
        }
        // From top to bottom.
        let y = |l: &str| {
            let n = h.query_all_by(|n| n.label().as_deref() == Some(l)).next();
            n.unwrap_or_else(|| panic!("{preset}: {l}")).rect().top()
        };
        let order = [
            "Blade",
            "Knife compensation",
            "Blade offset (mm)",
            "Slow down at corners",
            "Speed and force",
            "Speed min",
            "Force min",
            "Passes min",
            "Steady feed",
            "Size",
            "Scale x",
            "Scale y",
            "Direction",
            "Mirror x",
            "Mirror y",
            "Ring direction",
            "Connection",
            "Protocol",
            "Transport",
            "Units per mm",
            "Preset notes",
        ];
        for pair in order.windows(2) {
            assert!(y(pair[0]) < y(pair[1]), "{preset}: {pair:?}");
        }
    }
}

/// An export has no plotter values: one sentence stands in place of the
/// form. The values of another machine are there again when it is picked.
#[test]
fn an_export_preset_says_why_in_place_of_its_values() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = cameo(&dir);
    add_machine(&s, "cricut-design-space-svg", "Cricut", None);
    let stored = |s: &SharedSession| {
        let g = s.lock().unwrap();
        g.profiles.plotter("cricut-design-space-svg").unwrap()
    };
    let before = stored(&s);
    let why =
        "This machine writes a file for another program, so there are no plotter values to change.";
    let mut h = window(&dir, &s, TALL);
    page_of(&mut h, "Cricut");
    h.get_by_label(why);
    let there = |h: &AppHarness, l: &str| h.query_all_by_label(l).next().is_some();
    let rows = [
        "Blade",
        BLADE,
        "Speed and force",
        "Speed min",
        "Size",
        "Scale x",
        "Direction",
        "Mirror x",
        "Connection",
    ];
    for l in rows {
        assert!(!there(&h, l), "{l}");
    }
    // Its notes can still be written.
    assert!(
        !h.get_by_label("Preset notes")
            .accesskit_node()
            .is_disabled()
    );
    assert_eq!(stored(&s), before);
    page_of(&mut h, NAME);
    assert!(!there(&h, why));
    for l in rows {
        assert!(there(&h, l), "{l}");
    }
}

/// The mats of a built-in preset are changed the same way.
#[test]
fn a_mat_of_a_built_in_preset_is_changed_the_same_way() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    to_tab(&mut h, Tab::Mats);
    click_machine(&mut h, NAME);
    press(&mut h, "Mat 12x12");
    type_into(&mut h, "Grid origin y (mm)", "7");
    type_into(&mut h, "Grid origin x (mm)", "3");
    assert!(shows(&h, "You changed 2 values."));
    let card = "Back to 0, the value of Silhouette Cameo 2.";
    assert!(card_says(&mut h, "Reset grid origin x (mm)", card));
    press(&mut h, "Reset grid origin x (mm)");
    assert!(shows(&h, "You changed 1 value."));
    press(&mut h, SAVE_FOR);
    assert_eq!(preset_of(dir.path(), &id), COPY);
    assert_eq!(app(&h).ui.manage.tab, Tab::Mats, "still on Mats");
    let g = s.lock().unwrap();
    let grid = &g.profiles.plotter(COPY).unwrap().media[0].grid;
    assert_eq!((grid.origin_x_mm, grid.origin_y_mm), (0.0, 7.0));
}

/// "Delete preset" is at the foot of the page of an own preset only.
#[test]
fn delete_is_at_the_foot_of_the_page() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), "user-mine", "Mine");
    let (s, _) = cameo(&dir);
    let mut h = window(&dir, &s, TALL);
    page_of(&mut h, NAME);
    assert!(button(&h, "Delete preset").is_none());
    click_preset(&mut h, "Mine");
    let delete = button(&h, "Delete preset").unwrap().rect();
    assert!(delete.top() > h.get_by_label("Preset notes").rect().bottom());
}

// ---------------------------------------------------------------- the list

#[test]
fn an_open_preset_is_never_folded_away() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), "user-mine", "Mine");
    own_preset(
        dir.path(),
        "user-hp",
        "My HPGL",
        "inherits = \"file-output-hpgl\"\n",
    );
    let (s, _) = cameo(&dir);
    let mut h = window(&dir, &s, TALL);
    page_of(&mut h, NAME);
    // Its own first, the person's others, and the rest folded.
    let others = {
        let g = s.lock().unwrap();
        let all = g.profiles.plotters();
        all.iter().filter(|p| p.system && !p.simulator).count() - 1
    };
    let head = format!("Other presets ({others})");
    let jinka = "Jinka XL Pro 721";
    for name in [NAME, "Mine", "My HPGL"] {
        assert!(preset_row(&h, name).is_some(), "{name}");
    }
    assert!(button(&h, &head).is_some(), "{head}");
    assert!(preset_row(&h, jinka).is_none());
    // Open one of them, then fold the rest away.
    press(&mut h, &head);
    click_preset(&mut h, jinka);
    press(&mut h, &head);
    assert!(preset_row(&h, "Silhouette Cameo 4").is_none(), "folded");
    assert!(preset_row(&h, jinka).is_some(), "the open one stays");
    // Without a machine nothing is folded.
    s.lock().unwrap().machines.list.clear();
    h.run_plan();
    h.run_plan();
    for name in [NAME, "Mine", "My HPGL", jinka, "Silhouette Cameo 4"] {
        assert!(preset_row(&h, name).is_some(), "{name}");
    }
}

// ---------------------------------------------------------------- the Machine tab

#[test]
fn the_machine_tab_leads_to_the_values() {
    let dir = tempfile::tempdir().unwrap();
    let (s, ids) = rig(&dir, &[(CAMEO, "Kitchen"), (CAMEO, "Garage")]);
    let mut h = window(&dir, &s, WIDE);
    to_tab(&mut h, Tab::Machine);
    for (name, id) in [("Garage", &ids[1]), ("Kitchen", &ids[0])] {
        to_tab(&mut h, Tab::Machine);
        click_machine(&mut h, name);
        press(&mut h, "Show its settings");
        assert_eq!(app(&h).ui.manage.tab, Tab::Presets);
        assert_eq!(app(&h).ui.manage.selected.as_ref(), Some(id), "{name}");
        assert_eq!(draft(&h).id, CAMEO);
    }
    assert_eq!(own_files(dir.path()), 0, "no copy is made");
}

// ---------------------------------------------------------------- whose changes

/// Changes for Kitchen, then a click on Garage: they stay Kitchen's.
#[test]
fn changes_belong_to_the_machine_they_were_made_for() {
    for keep in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        copy_of_the_cameo(dir.path(), "user-shop", "Shop");
        let (s, ids) = rig(&dir, &[(CAMEO, "Kitchen"), ("user-shop", "Garage")]);
        let mut h = window(&dir, &s, WIDE);
        page_of(&mut h, "Kitchen");
        type_only(&mut h, BLADE, "0.4");
        // The click itself ends the typing.
        click_machine(&mut h, "Garage");
        h.run_plan();
        assert!(shows(&h, presets::DISCARD_TITLE));
        assert!(button(&h, "Save for Garage").is_none());
        assert!(button(&h, "Save for Kitchen").is_some());
        if keep {
            press(&mut h, presets::KEEP_EDITING);
            assert_eq!(app(&h).ui.manage.selected.as_ref(), Some(&ids[0]));
            assert_eq!(draft(&h).edit.blade_offset_mm, 0.4);
            assert!(!shows(&h, presets::DISCARD_TITLE));
        }
        press(&mut h, "Save for Kitchen");
        assert_ne!(preset_of(dir.path(), &ids[0]), CAMEO);
        assert_eq!(offset(&s, &preset_of(dir.path(), &ids[0])), 0.4);
        assert_eq!(preset_of(dir.path(), &ids[1]), "user-shop");
        // Kitchen is picked, and nothing asks any more.
        assert_eq!(app(&h).ui.manage.selected.as_ref(), Some(&ids[0]));
        assert!(!shows(&h, presets::DISCARD_TITLE));
    }
    // Both on one preset: no question, and still Kitchen's.
    let dir = tempfile::tempdir().unwrap();
    let (s, ids) = rig(&dir, &[(CAMEO, "Kitchen"), (CAMEO, "Garage")]);
    let mut h = window(&dir, &s, WIDE);
    page_of(&mut h, "Kitchen");
    type_into(&mut h, BLADE, "0.4");
    click_machine(&mut h, "Garage");
    assert!(!shows(&h, presets::DISCARD_TITLE));
    press(&mut h, "Save for Kitchen");
    assert_eq!(preset_of(dir.path(), &ids[1]), CAMEO);
    // Without changes the next ones are for the machine that is picked.
    click_machine(&mut h, "Garage");
    type_into(&mut h, BLADE, "0.5");
    assert!(button(&h, "Save for Garage").is_some());
    // From another workspace Keep editing picks it again too.
    click_machine(&mut h, "Kitchen");
    go(&mut h, Workspace::Layout);
    press_dialog(&mut h, presets::KEEP_EDITING);
    assert_eq!(app(&h).ui.manage.selected.as_ref(), Some(&ids[1]));
    assert_eq!(draft(&h).edit.blade_offset_mm, 0.5);
}

/// Undo of "Save for ...": the typed values are back, also when another
/// machine is clicked before the page shows again.
#[test]
fn undo_brings_the_typed_values_back() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), "user-shop", "Shop");
    let (s, ids) = rig(&dir, &[("user-shop", "Kitchen"), ("user-shop", "Garage")]);
    let mut h = window(&dir, &s, WIDE);
    page_of(&mut h, "Garage");
    type_into(&mut h, "Name", "Thin");
    type_into(&mut h, BLADE, "0.4");
    press(&mut h, MORE);
    press(&mut h, "Save only for Garage");
    to_tab(&mut h, Tab::Machine);
    click_undo(&mut h);
    assert_eq!(preset_of(dir.path(), &ids[1]), "user-shop");
    assert_eq!(own_files(dir.path()), 1);
    click_machine(&mut h, "File Output");
    to_tab(&mut h, Tab::Presets);
    assert_eq!(draft(&h).id, "user-shop");
    assert_eq!(draft(&h).edit.name, "Thin");
    assert_eq!(draft(&h).edit.blade_offset_mm, 0.4);
    assert_eq!(offset(&s, "user-shop"), 0.45);
    assert!(shows(&h, presets::DISCARD_TITLE), "File Output was clicked");
    press(&mut h, presets::KEEP_EDITING);
    assert_eq!(app(&h).ui.manage.selected.as_ref(), Some(&ids[1]));
    // Other changes on the page meanwhile: neither is lost.
    press(&mut h, MORE);
    press(&mut h, "Save only for Garage");
    click_preset(&mut h, NAME);
    type_into(&mut h, "Scale x", "1.01");
    click_undo(&mut h);
    assert_eq!(preset_of(dir.path(), &ids[1]), "user-shop");
    assert_eq!(draft(&h).edit.scale_x, 1.01);
    assert_eq!(offset(&s, "user-thin"), 0.4, "the copy stays");
}

/// The preset was saved again after "Save only for ...": Undo brings back
/// what was typed and nothing else, or the next save would take the other
/// machine's values away.
#[test]
fn undo_brings_back_only_what_was_typed() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), "user-shop", "Shop");
    let (s, _ids) = rig(&dir, &[("user-shop", "Kitchen"), ("user-shop", "Garage")]);
    let mut h = window(&dir, &s, WIDE);
    page_of(&mut h, "Kitchen");
    type_into(&mut h, BLADE, "0.4");
    press(&mut h, MORE);
    press(&mut h, "Save only for Kitchen");
    page_of(&mut h, "Garage");
    type_into(&mut h, "Scale x", "1.02");
    press(&mut h, "Save");
    click_undo(&mut h);
    h.run_plan();
    let d = draft(&h);
    assert_eq!(d.id, "user-shop");
    assert_eq!(d.edit.blade_offset_mm, 0.4, "typed");
    assert_eq!(
        (d.edit.scale_x, d.saved.scale_x),
        (1.02, 1.02),
        "saved since"
    );
    assert!(shows(&h, "You changed 1 value."));
}

/// Both machines get a new mat, one after the other, and both mats have the
/// same id: Undo brings the typed one back beside the stored one.
#[test]
fn undo_leaves_the_mat_of_the_other_machine() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), "user-shop", "Shop");
    let (s, _ids) = rig(&dir, &[("user-shop", "Kitchen"), ("user-shop", "Garage")]);
    let mut h = window(&dir, &s, WIDE);
    let add = |h: &mut AppHarness, machine: &str, name: &str| {
        to_tab(h, Tab::Mats);
        click_machine(h, machine);
        press(h, "Add mat");
        type_into(h, "Mat name", name);
    };
    add(&mut h, "Kitchen", "Kitchen mat");
    press(&mut h, MORE);
    press(&mut h, "Save only for Kitchen");
    add(&mut h, "Garage", "Garage mat");
    press(&mut h, "Save");
    click_undo(&mut h);
    h.run_plan();
    let own = |p: &flatcraft_device::PlotterProfile| -> Vec<(String, String)> {
        let own = p.media.iter().filter(|m| m.id.starts_with("my-mat"));
        own.map(|m| (m.id.clone(), m.name.clone())).collect()
    };
    let mat = |id: &str, name: &str| (id.to_string(), name.to_string());
    let garage = mat("my-mat", "Garage mat");
    let d = draft(&h);
    assert_eq!(d.id, "user-shop");
    assert_eq!(own(&d.saved), std::slice::from_ref(&garage));
    assert_eq!(own(&d.edit), [garage, mat("my-mat-2", "Kitchen mat")]);
}

/// Undo in another workspace, and the preset breaks before the person comes
/// back to its page: the list goes on answering. The design is on that
/// preset, too, so the page has no other one to fall back to.
#[test]
fn the_list_answers_after_a_preset_broke() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), "user-shop", "Shop");
    copy_of_the_cameo(dir.path(), "user-shed", "Shed");
    let (s, _ids) = rig(&dir, &[("user-shop", "Kitchen"), ("user-shop", "Garage")]);
    run(&s, "job.set_plotter", json!({ "id": "user-shop" }));
    let mut h = window(&dir, &s, WIDE);
    page_of(&mut h, "Garage");
    type_into(&mut h, BLADE, "0.4");
    press(&mut h, MORE);
    press(&mut h, "Save only for Garage");
    go(&mut h, Workspace::Layout);
    click_undo(&mut h);
    std::fs::write(preset_file(dir.path(), "user-shop"), "id = ").unwrap();
    s.lock().unwrap().profiles.reload().unwrap();
    to_tab(&mut h, Tab::Presets);
    assert!(app(&h).ui.profiles.load_error.is_some());
    click_preset(&mut h, "Shed");
    let open = app(&h).ui.profiles.plotter.as_ref();
    assert_eq!(open.map(|d| d.id.as_str()), Some("user-shed"));
}

// ---------------------------------------------------------------- change_preset_of

#[test]
fn a_change_that_changes_nothing_makes_no_copy() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    assert!(app_mut(&mut h).change_preset_of(&id, "Said.".into(), |_| {}));
    assert_eq!(preset_of(dir.path(), &id), CAMEO);
    assert_eq!(own_files(dir.path()), 0);
    assert_eq!(notices(&h, "Said."), 0);
}

/// Another FlatCraft gave Garage the preset this window thinks is only
/// Kitchen's: Garage keeps its values.
#[test]
fn a_change_sees_what_another_flatcraft_shares() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), "user-shop", "Shop");
    let (s, ids) = rig(&dir, &[("user-shop", "Kitchen"), (CAMEO, "Garage")]);
    let mut h = window(&dir, &s, WIDE);
    let other = Machines::read(dir.path()).unwrap();
    let (_, written) = Machines::update(dir.path(), &other, |m| {
        m.put_profile(&ids[1], "user-shop");
    });
    written.unwrap();
    let app = app_mut(&mut h);
    assert!(app.change_preset_of(&ids[0], "Said.".into(), |p| p.blade_offset_mm = 0.4));
    assert_eq!(preset_of(dir.path(), &ids[0]), "user-shop-2");
    assert_eq!(preset_of(dir.path(), &ids[1]), "user-shop");
    assert_eq!(offset(&s, "user-shop"), 0.45);
}

/// While a job of the machine waits its preset does not change in place
/// either; the Save of the person works, and the job keeps what it has.
#[test]
fn a_waiting_job_keeps_its_machines_values() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), "user-shop", "Shop");
    let (s, ids) = rig(&dir, &[("user-shop", "Kitchen")]);
    run(&s, "job.set_plotter", json!({ "id": "user-shop" }));
    let job = send(&s, &ids[0]);
    runner(&s).wait_settled(job);
    let before = runner(&s).frozen(job).unwrap().profile.clone();
    let mut h = window(&dir, &s, WIDE);
    let mirror = |p: &mut flatcraft_device::PlotterProfile| p.axis.mirror_y = true;
    assert!(!app_mut(&mut h).change_preset_of(&ids[0], "Said.".into(), mirror));
    assert_eq!(notices(&h, PRESET_BUSY), 1);
    page_of(&mut h, "Kitchen");
    type_into(&mut h, BLADE, "0.4");
    press(&mut h, "Save");
    assert_eq!(offset(&s, "user-shop"), 0.4);
    assert_eq!(runner(&s).frozen(job).unwrap().profile, before);
}

/// The open page follows a change in place with all of it: back at its
/// stored values nothing counts as changed.
#[test]
fn the_page_follows_with_the_size_limits() {
    let dir = tempfile::tempdir().unwrap();
    let old = "inherits = \"silhouette-cameo-2\"\nblade_offset_mm = 0.3\n";
    own_preset(dir.path(), "user-shop", "Shop", old);
    let (s, ids) = rig(&dir, &[("user-shop", "Kitchen")]);
    let mut h = window(&dir, &s, TALL);
    page_of(&mut h, "Kitchen");
    type_into(&mut h, "Scale x", "1.01");
    let blade = |p: &mut flatcraft_device::PlotterProfile| p.blade_offset_mm = 0.5;
    assert!(app_mut(&mut h).change_preset_of(&ids[0], "Said.".into(), blade));
    h.run_plan();
    assert_eq!(draft(&h).edit.scale_x, 1.01);
    type_into(&mut h, "Scale x", "1");
    assert!(!draft(&h).changed());
    assert!(!shows(&h, "You changed"));
}

/// Whatever a change does to the id, it stays the preset it was.
#[test]
fn a_change_in_place_keeps_the_id() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), "user-shop", "Shop");
    let (s, ids) = rig(&dir, &[("user-shop", "Kitchen")]);
    let mut h = window(&dir, &s, WIDE);
    let odd = |p: &mut flatcraft_device::PlotterProfile| {
        p.id = "user-odd".into();
        p.blade_offset_mm = 0.4;
    };
    assert!(app_mut(&mut h).change_preset_of(&ids[0], "Said.".into(), odd));
    assert_eq!(offset(&s, "user-shop"), 0.4);
    assert_eq!(own_files(dir.path()), 1);
}

// ---------------------------------------------------------------- small rules

/// An export machine keeps its preset: no button promises another one, and
/// no way makes a copy for it.
#[test]
fn an_export_machine_gets_no_copy() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = cameo(&dir);
    let id = add_machine(&s, "cricut-design-space-svg", "Cricut", None);
    let mut h = window(&dir, &s, WIDE);
    to_tab(&mut h, Tab::Mats);
    click_machine(&mut h, "Cricut");
    press(&mut h, "Add mat");
    assert!(button(&h, "Save for Cricut").is_none());
    assert!(button(&h, SAVE_NEW).is_some());
    let app = app_mut(&mut h);
    assert!(!app.change_preset_of(&id, "Said.".into(), |p| p.scale_x = 1.01));
    assert_eq!(own_files(dir.path()), 0);
}

#[test]
fn save_only_for_needs_another_machine_on_the_preset() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), "user-shop", "Shop");
    let (s, _) = rig(&dir, &[("user-shop", "Kitchen"), (CAMEO, "Garage")]);
    let mut h = window(&dir, &s, WIDE);
    page_of(&mut h, "Kitchen");
    type_into(&mut h, BLADE, "0.4");
    press(&mut h, MORE);
    assert!(button(&h, SAVE_AS).is_some());
    assert!(button(&h, "Save only for Kitchen").is_none());
}

/// The number is no number: the field takes its text back, and the click
/// on Save has nothing to store.
#[test]
fn save_without_a_change_stores_nothing() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), "user-shop", "Shop");
    let (s, _) = rig(&dir, &[("user-shop", "Kitchen")]);
    let mut h = window(&dir, &s, WIDE);
    page_of(&mut h, "Kitchen");
    type_only(&mut h, BLADE, "0.4");
    h.get_by_label(BLADE).type_text("x");
    h.run_plan();
    press(&mut h, "Save");
    h.run_plan();
    assert_eq!(notices(&h, "Saved Shop."), 0);
    assert_eq!(offset(&s, "user-shop"), 0.45);
}

/// A red line comes while the pointer is down on a field below it: the
/// keys go into that field.
#[test]
fn a_red_line_keeps_the_field_that_was_clicked() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    page_of(&mut h, NAME);
    type_only(&mut h, BLADE, "-1");
    let at = h.get_by_label("Speed min").rect().center();
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.hover_at(at);
    h.run_plan();
    h.event(button(true));
    h.step();
    h.step();
    h.event(button(false));
    h.run_plan();
    assert!(shows(&h, "The blade offset must not be negative."));
    assert!(h.get_by_label("Speed min").accesskit_node().is_focused());
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_plan();
    h.event(egui::Event::Text("2".into()));
    h.key_press(Key::Enter);
    h.run_plan();
    assert_eq!(draft(&h).edit.speed_range[0], 2);
}
