//! The blades and pens of a machine on the Machine tab: the list, the
//! values of the picked one, "Add tool..." and the offset of a preset that
//! no blade follows any more.

use crate::common;
use common::held::{self, Hold, LetGo};
use common::{AppHarness, RunPlan, app_mut, harness_sized, import_square, session};

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::{Action, Workspace};
use flatcraft_device::PresetInfo;
use flatcraft_engine::jobs::state::JobState;
use flatcraft_engine::machine_tools::{MachineTool, NewTool, ToolChange};
use flatcraft_engine::machines::{Machine, MachineId, Machines};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;

const CAMEO: &str = "silhouette-cameo-2";
/// The machine file of the test machine.
const TEST_MODEL: &str = "silhouette-cameo-2";
const JINKA: &str = "jinka-xl-pro-721";
const ADD: &str = "Add tool...";
const DIALOG: &str = "Add a tool";
const ADD_BUTTON: &str = "Add tool";
const REMOVE: &str = "Remove tool";
const PUT_IN: &str = "It is in the machine";
const NEW_HERE: &str = "This blade is new";
const NEW_ONE: &str = "I put in a new blade";
const FIRST_ROW: &str = "The blade in the machine now";
const XL_PRO: &str = "From the manual of the Jinka XL Pro.";
const OLDER: &str = "From the manual of the older Jinka XL and JK. Check it with a small test cut.";
const LOOK_UP: &str = "Look it up at the maker of your blade, or keep this value.";
const RUNS: &str = "A job is running on this machine. Change its tools when it is done.";
const LAST_STAYS: &str = "A machine needs a blade, so its last one stays.";
const UNUSED: &str = "Your blades have their own offset. Change it on the Machine tab.";

fn add_machine(s: &SharedSession, profile: &str, name: &str) -> MachineId {
    let mut g = s.lock().unwrap();
    let info = PresetInfo {
        id: profile.into(),
        name: name.into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    };
    let dir = g.config_dir.clone();
    let mut id = None;
    let (fresh, written) = Machines::update(&dir, &g.machines, |m| {
        id = Some(m.add(&info, false));
    });
    written.unwrap();
    g.machines = fresh;
    id.unwrap()
}

fn machine(s: &SharedSession, id: &MachineId) -> Machine {
    s.lock().unwrap().machines.get(id).unwrap().clone()
}

fn tool(s: &SharedSession, id: &MachineId, name: &str) -> MachineTool {
    machine(s, id)
        .tools
        .into_iter()
        .find(|t| t.name == name)
        .unwrap_or_else(|| panic!("no tool {name}"))
}

fn names(s: &SharedSession, id: &MachineId) -> Vec<String> {
    machine(s, id).tools.into_iter().map(|t| t.name).collect()
}

fn blade(s: &SharedSession, id: &MachineId, angle: f64, offset: f64) -> String {
    let new = NewTool::Blade {
        angle_deg: angle,
        offset_mm: offset,
        name: format!("{angle}° blade"),
    };
    s.lock().unwrap().add_tool(id, new, Some(45.0)).unwrap()
}

fn pen(s: &SharedSession, id: &MachineId, name: &str) -> String {
    let new = NewTool::Pen {
        name: name.into(),
        speed: 5,
        force: 10,
    };
    s.lock().unwrap().add_tool(id, new, None).unwrap()
}

/// The window on the Machine tab of `id`.
fn window_sized(
    dir: &tempfile::TempDir,
    s: &SharedSession,
    id: &MachineId,
    size: [f32; 2],
) -> AppHarness {
    let mut h = harness_sized(dir, s.clone(), size, 8, |a| a);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    app_mut(&mut h).ui.manage.selected = Some(id.clone());
    app_mut(&mut h).ui.workspace = Workspace::Machines;
    h.run_plan();
    h.run_plan();
    h
}

fn window(dir: &tempfile::TempDir, s: &SharedSession, id: &MachineId) -> AppHarness {
    window_sized(dir, s, id, [1400.0, 1000.0])
}

fn run(h: &mut AppHarness) {
    h.run_plan();
    h.run_plan();
}

fn click_button(h: &mut AppHarness, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    run(h);
}

fn shows(h: &AppHarness, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

fn disabled(h: &AppHarness, role: Role, label: &str) -> bool {
    h.get_by_role_and_label(role, label)
        .accesskit_node()
        .is_disabled()
}

/// The hover card of the widget `role` `label` says `text`.
fn card_says(h: &mut AppHarness, role: Role, label: &str, text: &str) -> bool {
    h.hover_at(egui::pos2(1.0, 1.0));
    run(h);
    let before = h.query_all_by_label_contains(text).count();
    let at = h.get_by_role_and_label(role, label).rect().center();
    h.hover_at(at);
    run(h);
    h.query_all_by_label_contains(text).count() > before
}

fn value(h: &AppHarness, label: &str) -> String {
    h.get_by_role_and_label(Role::TextInput, label)
        .accesskit_node()
        .value()
        .unwrap_or_default()
        .to_string()
}

/// Replaces the text of the field `label`, without Enter.
fn type_only(h: &mut AppHarness, label: &str, text: &str) {
    h.get_by_role_and_label(Role::TextInput, label).click();
    run(h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    run(h);
    h.get_by_role_and_label(Role::TextInput, label)
        .type_text(text);
    run(h);
}

fn type_into(h: &mut AppHarness, label: &str, text: &str) {
    type_only(h, label, text);
    h.key_press(Key::Enter);
    run(h);
}

/// The row of the list of tools whose name is `name`.
fn row<'a>(h: &'a AppHarness, name: &'a str) -> egui_kittest::Node<'a> {
    let marked = format!("{name}, in the machine");
    h.query_all_by_role(Role::Button)
        .find(|n| {
            let l = n.accesskit_node().label().unwrap_or_default();
            l == name || l == marked
        })
        .unwrap_or_else(|| panic!("no row {name}"))
}

fn pick_tool(h: &mut AppHarness, name: &str) {
    row(h, name).click();
    run(h);
}

fn open_dialog(h: &mut AppHarness) {
    click_button(h, ADD);
    common::dialog(h, DIALOG);
}

fn dialog_open(h: &AppHarness) -> bool {
    h.query_all_by_role(Role::Dialog).next().is_some()
}

fn add_button(h: &AppHarness) -> egui_kittest::Node<'_> {
    common::dialog_button(h, DIALOG, ADD_BUTTON)
}

fn press_add(h: &mut AppHarness) {
    add_button(h).click();
    run(h);
    assert!(!dialog_open(h), "the dialog closed");
}

fn segment(h: &mut AppHarness, label: &str) {
    h.get_by_role_and_label(Role::RadioButton, label).click();
    run(h);
}

/// Gives the machine file `model` a second blade.
fn two_blades(s: &SharedSession, model: &str) {
    let mut g = s.lock().unwrap();
    let mut db = (*flatcraft_materials::Database::shipped()).clone();
    db.machines
        .get_mut(model)
        .unwrap()
        .blades
        .push("silhouette-premium".into());
    db.blades.insert(
        "silhouette-premium".into(),
        flatcraft_materials::model::Blade {
            id: "silhouette-premium".into(),
            name: "Premium blade".into(),
            ..Default::default()
        },
    );
    let own = g.materials.data.own.clone();
    g.replace_materials(flatcraft_materials::Materials::new(
        vec![std::sync::Arc::new(db)],
        own,
    ));
}

// ---------------------------------------------------------------- the tab

#[test]
fn one_blade_looks_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let cameo = add_machine(&s, CAMEO, "Cameo");
    let jinka = add_machine(&s, JINKA, "Jinka");
    let mut h = window(&dir, &s, &cameo);
    h.get_by_label("Ratchet blade");
    h.get_by_role_and_label(Role::Button, NEW_ONE);
    h.get_by_label("No new blade marked yet");
    h.get_by_role_and_label(Role::Button, ADD);
    for gone in [REMOVE, PUT_IN, NEW_HERE] {
        assert!(h.query_by_label(gone).is_none(), "{gone}");
    }
    app_mut(&mut h).ui.manage.selected = Some(jinka.clone());
    run(&mut h);
    h.get_by_label("First blade");
    h.get_by_role_and_label(Role::Button, NEW_ONE);
    h.get_by_role_and_label(Role::Button, ADD);
    click_button(&mut h, NEW_ONE);
    assert!(machine(&s, &jinka).new_blade_at.is_some());
}

#[test]
fn more_tools_are_a_list() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, CAMEO, "Cameo");
    pen(&s, &id, "Fineliner 0.4");
    let new = NewTool::Blade {
        angle_deg: 60.0,
        offset_mm: 0.23,
        name: "60° blade".into(),
    };
    s.lock().unwrap().add_tool(&id, new, None).unwrap();
    let h = &mut window(&dir, &s, &id);
    assert!(h.query_by_role_and_label(Role::Button, NEW_ONE).is_none());
    // Blades first, then pens.
    let tops: Vec<f32> = ["Ratchet blade", "60° blade", "Fineliner 0.4"]
        .iter()
        .map(|n| row(h, n).rect().top())
        .collect();
    assert!(tops[0] < tops[1] && tops[1] < tops[2], "{tops:?}");
    let marked: Vec<_> = h.query_all_by_label_contains(", in the machine").collect();
    assert_eq!(marked.len(), 1);
    // Nothing is picked: no values yet.
    assert!(h.query_by_label(REMOVE).is_none());
    let before = machine(&s, &id);
    pick_tool(h, "60° blade");
    assert_eq!(value(h, "Tool name"), "60° blade");
    assert_eq!(value(h, "Offset (mm)"), "0.23");
    h.get_by_role_and_label(Role::Button, PUT_IN);
    h.get_by_role_and_label(Role::Button, NEW_HERE);
    h.get_by_role_and_label(Role::Button, REMOVE);
    assert_eq!(machine(&s, &id), before, "a click puts nothing in");
    click_button(h, PUT_IN);
    let sixty = tool(&s, &id, "60° blade").id;
    assert_eq!(machine(&s, &id).blade.as_deref(), Some(sixty.as_str()));
    row(h, "60° blade");
    h.get_by_role_and_label(Role::Button, "60° blade, in the machine");
    assert!(disabled(h, Role::Button, PUT_IN), "it is in already");
    // A pen shows its speed and force, no offset and no metres.
    pick_tool(h, "Fineliner 0.4");
    assert_eq!(value(h, "Speed"), "5");
    assert_eq!(value(h, "Force"), "10");
    assert!(h.query_by_label("Offset (mm)").is_none());
    assert!(h.query_by_role_and_label(Role::Button, NEW_HERE).is_none());
    assert!(!shows(h, "No new blade marked yet"));
    // Stored at once.
    type_into(h, "Speed", "7");
    type_into(h, "Force", "12");
    let t = tool(&s, &id, "Fineliner 0.4");
    assert_eq!((t.speed, t.force), (Some(7), Some(12)));
    type_into(h, "Tool name", "Sharpie");
    assert_eq!(tool(&s, &id, "Sharpie").speed, Some(7));
    pick_tool(h, "60° blade");
    type_into(h, "Offset (mm)", "0.31");
    assert_eq!(tool(&s, &id, "60° blade").offset_mm, Some(0.31));
    click_button(h, NEW_HERE);
    assert!(shows(h, "About 0.0 m cut since"));
}

#[test]
fn the_firmware_card_says_the_offset_only_changes_the_simulation() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, CAMEO, "Cameo");
    blade(&s, &id, 60.0, 0.23);
    let h = &mut window(&dir, &s, &id);
    pick_tool(h, "60° blade");
    assert!(card_says(
        h,
        Role::TextInput,
        "Offset (mm)",
        "Your plotter corrects the corners itself, so this only changes the simulation."
    ));
}

// ---------------------------------------------------------------- the dialog

#[test]
fn add_a_blade() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let jinka = add_machine(&s, JINKA, "Jinka");
    let cameo = add_machine(&s, CAMEO, "Cameo");
    let h = &mut window(&dir, &s, &jinka);
    open_dialog(h);
    segment(h, "Angle: 60°");
    assert_eq!(value(h, "Offset (mm)"), "0.23");
    h.get_by_label(XL_PRO);
    segment(h, "Angle: 45°");
    assert_eq!(value(h, "Offset (mm)"), "0.38");
    h.get_by_label(OLDER);
    segment(h, "Angle: 60°");
    press_add(h);
    let t = tool(&s, &jinka, "60° blade");
    assert_eq!((t.angle_deg, t.offset_mm), (Some(60.0), Some(0.23)));
    // A new tool is not in the machine, and its values show.
    assert_ne!(machine(&s, &jinka).blade.as_deref(), Some(t.id.as_str()));
    assert_eq!(value(h, "Tool name"), "60° blade");
    // Where no manual names an offset: the preset's.
    app_mut(h).ui.manage.selected = Some(cameo.clone());
    run(h);
    open_dialog(h);
    segment(h, "Angle: 60°");
    assert_eq!(value(h, "Offset (mm)"), "0.45");
    h.get_by_label(LOOK_UP);
    // Another angle has a field of its own.
    segment(h, "Angle: Other");
    type_only(h, "Angle (degrees)", "30");
    assert_eq!(value(h, "Tool name"), "30° blade");
    h.get_by_label(LOOK_UP);
    press_add(h);
    assert_eq!(tool(&s, &cameo, "30° blade").angle_deg, Some(30.0));
}

#[test]
fn the_name_follows_the_angle_until_it_is_typed() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, CAMEO, "Cameo");
    blade(&s, &id, 60.0, 0.23);
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    segment(h, "Angle: 45°");
    // The blade that was there is the 45 degree one already.
    assert_eq!(value(h, "Tool name"), "45° blade 2");
    // Two blades of one angle need two names.
    segment(h, "Angle: 60°");
    assert_eq!(value(h, "Tool name"), "60° blade 2");
    type_only(h, "Tool name", "60° blade");
    h.get_by_label("Another tool is already called 60° blade.");
    assert!(add_button(h).accesskit_node().is_disabled());
    type_only(h, "Tool name", "Flock blade");
    assert!(!add_button(h).accesskit_node().is_disabled());
    segment(h, "Angle: 45°");
    assert_eq!(value(h, "Tool name"), "Flock blade");
    press_add(h);
    assert_eq!(tool(&s, &id, "Flock blade").angle_deg, Some(45.0));
}

#[test]
fn the_first_blade_is_asked_for_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, CAMEO, "Cameo");
    let other = add_machine(&s, CAMEO, "Other Cameo");
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    h.get_by_label(FIRST_ROW);
    for choice in ["45°", "60°", "Other", "I don't know"] {
        h.get_by_role_and_label(Role::RadioButton, &format!("{FIRST_ROW}: {choice}"));
    }
    // Never for a pen.
    segment(h, "Kind: Pen");
    assert!(h.query_by_label(FIRST_ROW).is_none());
    segment(h, "Kind: Blade");
    segment(h, &format!("{FIRST_ROW}: 60°"));
    // The blade there takes that name, so the new one needs another.
    assert_eq!(value(h, "Tool name"), "60° blade 2");
    press_add(h);
    assert_eq!(names(&s, &id), ["60° blade", "60° blade 2"]);
    let there = tool(&s, &id, "60° blade");
    assert_eq!(
        (there.id.as_str(), there.offset_mm),
        ("silhouette-ratchet", None)
    );
    open_dialog(h);
    assert!(h.query_by_label(FIRST_ROW).is_none(), "asked once");
    h.key_press(Key::Escape);
    run(h);
    // A pen added first leaves the question for the first blade.
    pen(&s, &other, "Fineliner 0.4");
    app_mut(h).ui.manage.selected = Some(other.clone());
    run(h);
    open_dialog(h);
    segment(h, &format!("{FIRST_ROW}: 45°"));
    segment(h, "Angle: 60°");
    press_add(h);
    assert_eq!(
        names(&s, &other),
        ["45° blade", "Fineliner 0.4", "60° blade"]
    );
}

#[test]
fn add_a_pen() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, CAMEO, "Cameo");
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    segment(h, "Kind: Pen");
    assert_eq!(value(h, "Tool name"), "Pen");
    assert_eq!(value(h, "Speed"), "5");
    assert_eq!(value(h, "Force"), "10");
    assert!(h.query_by_label("Offset (mm)").is_none());
    assert!(
        h.query_by_role_and_label(Role::RadioButton, "Angle: 60°")
            .is_none()
    );
    type_only(h, "Force", "99");
    h.get_by_label("The force goes from 1 to 33 here.");
    assert!(add_button(h).accesskit_node().is_disabled());
    type_only(h, "Force", "8");
    type_only(h, "Tool name", "Fineliner 0.4");
    press_add(h);
    assert_eq!(names(&s, &id), ["Ratchet blade", "Fineliner 0.4"]);
    let t = tool(&s, &id, "Fineliner 0.4");
    assert_eq!((t.speed, t.force, t.angle_deg), (Some(5), Some(8), None));
}

#[test]
fn a_wrong_value_says_why_and_keeps_the_keys() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, CAMEO, "Cameo");
    blade(&s, &id, 60.0, 0.23);
    pen(&s, &id, "Fineliner 0.4");
    let h = &mut window(&dir, &s, &id);
    pick_tool(h, "60° blade");
    let focused = |h: &AppHarness, label: &str| {
        h.get_by_role_and_label(Role::TextInput, label)
            .accesskit_node()
            .is_focused()
    };
    type_into(h, "Offset (mm)", "5");
    h.get_by_label("The offset goes above 0 and up to 2 mm.");
    assert!(focused(h, "Offset (mm)"));
    assert_eq!(value(h, "Offset (mm)"), "5");
    assert_eq!(tool(&s, &id, "60° blade").offset_mm, Some(0.23));
    h.key_press(Key::Escape);
    run(h);
    assert_eq!(value(h, "Offset (mm)"), "0.23");
    assert!(!shows(h, "The offset goes above"));
    type_into(h, "Tool name", "Fineliner 0.4");
    h.get_by_label("Another tool is already called Fineliner 0.4.");
    assert!(focused(h, "Tool name"));
    assert_eq!(names(&s, &id)[1], "60° blade");
    pick_tool(h, "Fineliner 0.4");
    type_into(h, "Speed", "40");
    h.get_by_label("The speed goes from 1 to 10 here.");
    assert!(focused(h, "Speed"));
    assert_eq!(tool(&s, &id, "Fineliner 0.4").speed, Some(5));
}

#[test]
fn remove_has_an_undo() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, CAMEO, "Cameo");
    blade(&s, &id, 60.0, 0.23);
    let h = &mut window(&dir, &s, &id);
    pick_tool(h, "60° blade");
    click_button(h, REMOVE);
    assert_eq!(names(&s, &id), ["45° blade"]);
    // The last blade stays.
    pick_tool(h, "45° blade");
    assert!(disabled(h, Role::Button, REMOVE));
    assert!(card_says(h, Role::Button, REMOVE, LAST_STAYS));
    // The app bar has an Undo too: the notice's one is the lower.
    let undo = h
        .query_all_by_role_and_label(Role::Button, "Undo")
        .max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .unwrap();
    undo.click();
    run(h);
    assert_eq!(names(&s, &id), ["45° blade", "60° blade"]);
    assert!(!disabled(h, Role::Button, REMOVE));
}

#[test]
fn a_running_job_dims_the_tools() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let id = held::test_machine(&s);
    let hold = Hold::default();
    s.lock().unwrap().use_transports(Box::new(hold.clone()));
    let _go = LetGo(hold);
    blade(&s, &id, 60.0, 0.23);
    let h = &mut window(&dir, &s, &id);
    pick_tool(h, "60° blade");
    assert!(!disabled(h, Role::Button, ADD));
    let job = held::send(&s, &id);
    held::runner(&s).start(job, Origin::User, false).unwrap();
    held::step_until(h, "the job runs", |_| {
        matches!(held::job(&s, job).state, JobState::Running { .. })
    });
    run(h);
    for name in [ADD, PUT_IN, NEW_HERE, REMOVE] {
        assert!(disabled(h, Role::Button, name), "{name}");
    }
    for name in ["Tool name", "Offset (mm)"] {
        assert!(disabled(h, Role::TextInput, name), "{name}");
    }
    assert!(card_says(h, Role::Button, ADD, RUNS));
    // The list can still be read.
    pick_tool(h, "45° blade");
    assert_eq!(value(h, "Tool name"), "45° blade");
}

#[test]
fn a_running_job_dims_one_blade_too() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let id = held::test_machine(&s);
    let hold = Hold::default();
    s.lock().unwrap().use_transports(Box::new(hold.clone()));
    let _go = LetGo(hold);
    let h = &mut window(&dir, &s, &id);
    assert!(!disabled(h, Role::Button, NEW_ONE));
    let job = held::send(&s, &id);
    held::runner(&s).start(job, Origin::User, false).unwrap();
    held::step_until(h, "the job runs", |_| {
        matches!(held::job(&s, job).state, JobState::Running { .. })
    });
    run(h);
    for name in [NEW_ONE, ADD] {
        assert!(disabled(h, Role::Button, name), "{name}");
    }
    assert!(card_says(h, Role::Button, NEW_ONE, RUNS));
}

/// The blade choice of a machine file with two blades waits like the rest.
#[test]
fn a_running_job_dims_the_blade_choice() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let id = held::test_machine(&s);
    let hold = Hold::default();
    s.lock().unwrap().use_transports(Box::new(hold.clone()));
    let _go = LetGo(hold);
    two_blades(&s, TEST_MODEL);
    let h = &mut window(&dir, &s, &id);
    assert!(!disabled(h, Role::ComboBox, "Blade"));
    let job = held::send(&s, &id);
    held::runner(&s).start(job, Origin::User, false).unwrap();
    held::step_until(h, "the job runs", |_| {
        matches!(held::job(&s, job).state, JobState::Running { .. })
    });
    run(h);
    assert!(disabled(h, Role::ComboBox, "Blade"));
}

#[test]
fn an_unknown_tool_is_dimmed() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, CAMEO, "Cameo");
    pen(&s, &id, "Fineliner 0.4");
    {
        let mut g = s.lock().unwrap();
        let config = g.config_dir.clone();
        let (fresh, written) = Machines::update(&config, &g.machines, |m| {
            let m = m.list.iter_mut().find(|m| m.id == id).unwrap();
            let mut t = toml::Table::new();
            t.insert("id".into(), "roller-1".into());
            t.insert("kind".into(), "roller".into());
            t.insert("name".into(), "Wheel".into());
            m.tools.push(t.into());
        });
        written.unwrap();
        g.machines = fresh;
    }
    let h = &mut window(&dir, &s, &id);
    assert!(disabled(h, Role::Button, "Wheel"));
    assert!(card_says(
        h,
        Role::Button,
        "Wheel",
        "This tool needs a newer FlatCraft."
    ));
}

#[test]
fn the_preset_offset_is_dimmed_when_nobody_uses_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let one = add_machine(&s, JINKA, "One");
    let two = add_machine(&s, JINKA, "Two");
    let own = |id: &MachineId| {
        blade(&s, id, 60.0, 0.23);
        // The blade that was there gets an offset of its own too.
        let first = machine(&s, id).tools[0].id.clone();
        s.lock()
            .unwrap()
            .change_tool(id, &first, ToolChange::Offset(0.3))
            .unwrap();
    };
    own(&one);
    s.lock()
        .unwrap()
        .execute(
            "job.set_plotter",
            serde_json::json!({ "id": JINKA }),
            Origin::User,
        )
        .unwrap();
    let h = &mut window(&dir, &s, &one);
    let ctx = h.ctx.clone();
    app_mut(h).apply(&ctx, vec![Action::ManageMachines]);
    run(h);
    h.get_by_role_and_label(Role::Tab, "Presets").click();
    run(h);
    assert!(!disabled(h, Role::TextInput, "Host offset (mm)"));
    assert!(!disabled(h, Role::TextInput, "Blade offset (mm)"));
    own(&two);
    run(h);
    assert!(disabled(h, Role::TextInput, "Host offset (mm)"));
    assert!(disabled(h, Role::TextInput, "Blade offset (mm)"));
    assert!(card_says(h, Role::TextInput, "Host offset (mm)", UNUSED));
    assert!(card_says(h, Role::TextInput, "Blade offset (mm)", UNUSED));
}

#[test]
fn the_dialog_works_with_the_keyboard() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, CAMEO, "Cameo");
    pen(&s, &id, "Fineliner 0.4");
    blade(&s, &id, 30.0, 0.23);
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    h.key_press(Key::Escape);
    run(h);
    assert!(!dialog_open(h), "Escape closes");
    assert_eq!(names(&s, &id).len(), 3);
    open_dialog(h);
    let focused = |h: &AppHarness| {
        h.query_all(egui_kittest::kittest::by().predicate(|n| n.is_focused()))
            .filter_map(|n| n.accesskit_node().label())
            .collect::<Vec<_>>()
            .join("+")
    };
    let mut order = Vec::new();
    for _ in 0..9 {
        h.key_press(Key::Tab);
        run(h);
        order.push(focused(h));
    }
    assert_eq!(
        order,
        [
            "Kind: Blade",
            "Kind: Pen",
            "Angle: 45°",
            "Angle: 60°",
            "Angle: Other",
            "Offset (mm)",
            "Tool name",
            "Close dialog",
            ADD_BUTTON,
        ]
    );
    // Enter on a choice picks it and adds nothing.
    for _ in 0..7 {
        h.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
        run(h);
    }
    assert_eq!(focused(h), "Kind: Pen");
    h.key_press(Key::Enter);
    run(h);
    assert!(dialog_open(h), "still open");
    assert_eq!(value(h, "Tool name"), "Pen");
    // Enter in a field adds.
    h.get_by_role_and_label(Role::TextInput, "Tool name")
        .focus();
    run(h);
    h.key_press(Key::Enter);
    run(h);
    assert!(!dialog_open(h), "Enter adds");
    assert_eq!(names(&s, &id).last().map(String::as_str), Some("Pen"));
}
