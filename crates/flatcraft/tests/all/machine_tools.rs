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
use flatcraft_core::document::Tool;
use flatcraft_device::PresetInfo;
use flatcraft_engine::jobs::state::JobState;
use flatcraft_engine::machine_tools::{MachineTool, NewTool, ToolChange};
use flatcraft_engine::machines::{GoneTool, Machine, MachineId, Machines};
use flatcraft_engine::prefs::Preferences;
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
const PACKET: &str = "Does the packet name another offset? Then take that one.";
const LOOK_UP: &str = "Look it up at the maker of your blade, or keep this value.";
const COUNT_ANGLE: &str = "How steep the tip stands, counted from the material: 60° is the steep one, for thick material. Some makers count from the shaft and call that blade 30°.";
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
        numbered_cap: false,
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

/// Picks a choice of the dialog. On a plotter that FlatCraft steers the angle
/// of a new blade is in the list of blades.
fn segment(h: &mut AppHarness, label: &str) {
    if let Some(angle) = label.strip_prefix("Angle: ")
        && h.query_by_role_and_label(Role::RadioButton, label)
            .is_none()
    {
        open_blades(h);
        match angle {
            "Other" => pick_blade(h, "Other blade"),
            angle => pick_blade(h, &format!("{angle} blade")),
        }
        return;
    }
    h.get_by_role_and_label(Role::RadioButton, label).click();
    run(h);
}

const SEARCH: &str = "Search the blades";
const MAKERS: [&str; 6] = ["GCC", "Graphtec", "Mimaki", "Roland", "Siser", "Summa"];

fn open_blades(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::ComboBox, "Blade").click();
    run(h);
    run(h);
    assert!(blades_open(h));
}

fn blades_open(h: &AppHarness) -> bool {
    h.query_by_role_and_label(Role::TextInput, SEARCH).is_some()
}

fn pick_blade(h: &mut AppHarness, name: &str) {
    // The list may have to scroll to it, like a person does.
    h.get_by_role_and_label(Role::ListBoxOption, name)
        .scroll_to_me();
    run(h);
    h.get_by_role_and_label(Role::ListBoxOption, name).click();
    run(h);
    assert!(!blades_open(h), "{name}");
}

/// The blades the open list shows, from top to bottom.
fn listed(h: &AppHarness) -> Vec<String> {
    let rows = h.query_all_by_role(Role::ListBoxOption);
    rows.filter_map(|n| n.accesskit_node().label()).collect()
}

/// What has the keys.
fn has_keys(h: &AppHarness) -> String {
    h.query_all(egui_kittest::kittest::by().predicate(|n| n.is_focused()))
        .filter_map(|n| n.accesskit_node().label())
        .collect::<Vec<_>>()
        .join("+")
}

/// A machine on a Silhouette preset of the person's own that FlatCraft
/// steers. Call it before the session.
fn silhouette_host(dir: &tempfile::TempDir) {
    let plotters = dir.path().join("profiles/plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    let text = format!(
        "id = \"mine\"\nname = \"mine\"\ninherits = \"{CAMEO}\"\nknife_compensation = {{ Host = {{ offset_mm = 0.45, pivot_threshold_deg = 0.0 }} }}\n"
    );
    std::fs::write(plotters.join("mine.toml"), text).unwrap();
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
        numbered_cap: false,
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

/// The card of the offset says what the question says.
#[test]
fn the_offset_card_has_the_words_of_the_question() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, CAMEO, "Cameo");
    blade(&s, &id, 60.0, 0.23);
    let h = &mut window(&dir, &s, &id);
    pick_tool(h, "60° blade");
    let why = "With the wrong value small circles do not close.";
    assert!(flatcraft::ui::blade_question::WHY_IT_MATTERS.ends_with(why));
    assert!(card_says(h, Role::TextInput, "Offset (mm)", why));
    assert!(!shows(h, "little tails"));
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
    h.get_by_label(PACKET);
    segment(h, "Angle: 45°");
    assert_eq!(value(h, "Offset (mm)"), "0.38");
    h.get_by_label(PACKET);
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
    // The tool that is back is the picked one again.
    assert_eq!(value(h, "Tool name"), "60° blade");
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
    for _ in 0..10 {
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
            "Has a numbered cap",
            "Tool name",
            "Close dialog",
            ADD_BUTTON,
        ]
    );
    // Enter on a choice picks it and adds nothing.
    for _ in 0..3 {
        h.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
        run(h);
    }
    assert_eq!(focused(h), CAP);
    h.key_press(Key::Enter);
    run(h);
    assert!(dialog_open(h) && ticked(h), "only the choice");
    for _ in 0..5 {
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

// ---------------------------------------------------------------- leaving

fn go(h: &mut AppHarness, w: Workspace) {
    let ctx = h.ctx.clone();
    app_mut(h).apply(&ctx, vec![Action::SetWorkspace(w)]);
    run(h);
}

fn toasts(h: &AppHarness) -> Vec<String> {
    common::app(h)
        .ui
        .toasts
        .iter()
        .map(|t| t.text.clone())
        .collect()
}

fn stored(dir: &tempfile::TempDir, id: &MachineId, name: &str) -> Option<MachineTool> {
    let all = Machines::read(dir.path()).unwrap();
    let m = all.get(id).unwrap().clone();
    m.tools.into_iter().find(|t| t.name == name)
}

/// The 45 degree blade that was there, which follows the preset, a 60
/// degree one and a pen.
fn three_tools(s: &SharedSession) -> MachineId {
    let id = add_machine(s, CAMEO, "Cameo");
    blade(s, &id, 60.0, 0.23);
    pen(s, &id, "Fineliner 0.4");
    id
}

#[test]
fn leaving_machines_keeps_a_typed_tool_value() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = three_tools(&s);
    let h = &mut window(&dir, &s, &id);
    let leave = |h: &mut AppHarness, tool: &str, field: &str, text: &str| {
        go(h, Workspace::Machines);
        pick_tool(h, tool);
        type_only(h, field, text);
        go(h, Workspace::Layout);
    };
    leave(h, "60° blade", "Offset (mm)", "0.31");
    assert_eq!(tool(&s, &id, "60° blade").offset_mm, Some(0.31));
    leave(h, "Fineliner 0.4", "Speed", "7");
    leave(h, "Fineliner 0.4", "Force", "12");
    leave(h, "Fineliner 0.4", "Tool name", "Sharpie");
    let pen = stored(&dir, &id, "Sharpie").expect("stored in the file");
    assert_eq!((pen.speed, pen.force), (Some(7), Some(12)));
    assert_eq!(toasts(h), Vec::<String>::new());
    // A field that was only visited stores nothing.
    go(h, Workspace::Machines);
    pick_tool(h, "45° blade");
    h.get_by_role_and_label(Role::TextInput, "Offset (mm)")
        .click();
    run(h);
    go(h, Workspace::Layout);
    assert_eq!(tool(&s, &id, "45° blade").offset_mm, None);
    // A refused one is said once.
    leave(h, "Sharpie", "Speed", "40");
    assert_eq!(tool(&s, &id, "Sharpie").speed, Some(7));
    assert_eq!(
        toasts(h),
        ["The speed goes from 1 to 10 here. The value stays as it was."]
    );
    go(h, Workspace::Machines);
    assert_eq!(value(h, "Speed"), "7");
}

#[test]
fn quitting_keeps_a_typed_tool_value() {
    for by_window in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let id = three_tools(&s);
        let h = &mut window(&dir, &s, &id);
        pick_tool(h, "60° blade");
        type_only(h, "Offset (mm)", "0.31");
        if by_window {
            let viewports = &mut h.input_mut().viewports;
            let root = viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
            root.events.push(egui::ViewportEvent::Close);
            h.step();
        } else {
            let ctx = h.ctx.clone();
            app_mut(h).apply(&ctx, vec![Action::Quit]);
        }
        let t = stored(&dir, &id, "60° blade").unwrap();
        assert_eq!(t.offset_mm, Some(0.31), "{by_window}");
    }
}

/// A click into a field further down takes the keys in the same frame.
#[test]
fn a_value_is_kept_on_a_click_into_a_later_field() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = three_tools(&s);
    let h = &mut window(&dir, &s, &id);
    pick_tool(h, "Fineliner 0.4");
    for (field, text, next) in [("Tool name", "Sharpie", "Speed"), ("Speed", "7", "Force")] {
        type_only(h, field, text);
        h.get_by_role_and_label(Role::TextInput, next).click();
        run(h);
        assert_eq!(value(h, field), text);
    }
    assert_eq!(tool(&s, &id, "Sharpie").speed, Some(7));
}

#[test]
fn a_refused_value_is_said_on_leaving_the_field() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = three_tools(&s);
    let h = &mut window(&dir, &s, &id);
    pick_tool(h, "Fineliner 0.4");
    type_only(h, "Speed", "40");
    h.get_by_role_and_label(Role::TextInput, "Force").click();
    run(h);
    assert_eq!(
        toasts(h),
        ["The speed goes from 1 to 10 here. The value stays as it was."]
    );
    assert_eq!(value(h, "Speed"), "5");
    assert_eq!(tool(&s, &id, "Fineliner 0.4").speed, Some(5));
}

#[test]
fn a_value_half_typed_when_a_job_starts_is_not_kept() {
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
    let job = held::send(&s, &id);
    type_only(h, "Offset (mm)", "0.31");
    held::runner(&s).start(job, Origin::User, false).unwrap();
    held::step_until(h, "the job runs", |_| {
        matches!(held::job(&s, job).state, JobState::Running { .. })
    });
    go(h, Workspace::Layout);
    assert_eq!(tool(&s, &id, "60° blade").offset_mm, Some(0.23));
}

// ---------------------------------------------------------------- refused

/// Another FlatCraft adds a tool: the file has it, the session's copy not.
fn added_elsewhere(s: &SharedSession, id: &MachineId, name: &str) {
    let g = s.lock().unwrap();
    let dir = g.config_dir.clone();
    let (_, written) = Machines::update(&dir, &g.machines, |m| {
        let m = m.list.iter_mut().find(|m| &m.id == id).unwrap();
        let mut t = toml::Table::new();
        t.insert("id".into(), "pen-other".into());
        t.insert("kind".into(), "pen".into());
        t.insert("name".into(), name.into());
        m.tools.push(t.into());
    });
    written.unwrap();
}

#[test]
fn a_refused_add_keeps_the_dialog() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = three_tools(&s);
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    type_only(h, "Tool name", "Flock blade");
    added_elsewhere(&s, &id, "Flock blade");
    add_button(h).click();
    run(h);
    assert!(dialog_open(h), "still open");
    h.get_by_label("Another tool is already called Flock blade.");
    assert_eq!(value(h, "Tool name"), "Flock blade");
    // A file that cannot be read is not written over.
    type_only(h, "Tool name", "Glitter blade");
    std::fs::write(dir.path().join("machines.toml"), "garbage [").unwrap();
    add_button(h).click();
    run(h);
    assert!(dialog_open(h), "still open");
    assert!(shows(h, "The machines could not be saved"));
    assert_eq!(value(h, "Tool name"), "Glitter blade");
    assert!(!names(&s, &id).contains(&"Glitter blade".to_string()));
    // It goes with what it was about.
    type_only(h, "Tool name", "Felt blade");
    assert!(!shows(h, "The machines could not be saved"));
}

#[test]
fn a_dialog_of_a_removed_machine_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = three_tools(&s);
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    {
        let mut g = s.lock().unwrap();
        let config = g.config_dir.clone();
        let (fresh, written) = Machines::update(&config, &g.machines, |m| {
            m.list.retain(|m| m.id != id);
        });
        written.unwrap();
        g.machines = fresh;
    }
    run(h);
    assert!(!dialog_open(h));
    assert_eq!(toasts(h), ["That machine is gone."]);
}

// ---------------------------------------------------------------- texts

#[test]
fn the_preset_sentence_is_only_for_a_blade_without_an_offset() {
    const UNTIL: &str = "Until you type one";
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = three_tools(&s);
    let bare = add_machine(&s, CAMEO, "Bare Cameo");
    let h = &mut window(&dir, &s, &id);
    pick_tool(h, "45° blade");
    assert!(card_says(h, Role::TextInput, "Offset (mm)", UNTIL));
    pick_tool(h, "60° blade");
    assert!(!card_says(h, Role::TextInput, "Offset (mm)", UNTIL));
    assert!(card_says(
        h,
        Role::TextInput,
        "Offset (mm)",
        "how far the tip"
    ));
    // A machine without a list: only the field of the dialog is there.
    app_mut(h).ui.manage.selected = Some(bare);
    run(h);
    open_dialog(h);
    assert!(card_says(
        h,
        Role::TextInput,
        "Offset (mm)",
        "how far the tip"
    ));
    assert!(!card_says(h, Role::TextInput, "Offset (mm)", UNTIL));
}

#[test]
fn an_angle_takes_its_unit() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, CAMEO, "Cameo");
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    segment(h, &format!("{FIRST_ROW}: Other"));
    type_only(h, "Angle of that blade (degrees)", "30 deg");
    segment(h, "Angle: Other");
    type_only(h, "Angle (degrees)", "60°");
    assert_eq!(value(h, "Tool name"), "60° blade");
    press_add(h);
    assert_eq!(tool(&s, &id, "30° blade").angle_deg, Some(30.0));
    assert_eq!(tool(&s, &id, "60° blade").angle_deg, Some(60.0));
}

#[test]
fn a_proposed_name_has_a_short_angle() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = three_tools(&s);
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    segment(h, "Angle: Other");
    type_only(h, "Angle (degrees)", "100/3");
    assert_eq!(value(h, "Tool name"), "33.3° blade");
    press_add(h);
    assert_eq!(tool(&s, &id, "33.3° blade").angle_deg, Some(100.0 / 3.0));
}

#[test]
fn an_offset_typed_in_the_dialog_stays() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, JINKA, "Jinka");
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    h.get_by_label(PACKET);
    type_only(h, "Offset (mm)", "0.3");
    segment(h, "Angle: 45°");
    assert_eq!(value(h, "Offset (mm)"), "0.3");
    for line in [PACKET, LOOK_UP] {
        assert!(h.query_by_label(line).is_none(), "{line}");
    }
}

// ---------------------------------------------------------------- the picked

#[test]
fn a_new_blade_is_the_picked_one() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, CAMEO, "Cameo");
    let sixty = blade(&s, &id, 60.0, 0.23);
    s.lock().unwrap().put_tool_in(&id, &sixty).unwrap();
    let was = tool(&s, &id, "60° blade").new_blade_at;
    let h = &mut window(&dir, &s, &id);
    pick_tool(h, "60° blade");
    assert!(shows(h, "cut since"));
    // The one that is not in.
    pick_tool(h, "45° blade");
    h.get_by_label("No new blade marked yet");
    click_button(h, NEW_HERE);
    assert!(tool(&s, &id, "45° blade").new_blade_at.is_some());
    assert_eq!(tool(&s, &id, "60° blade").new_blade_at, was);
    assert!(shows(h, "About 0.0 m cut since"));
    assert_eq!(machine(&s, &id).blade.as_deref(), Some(sixty.as_str()));
}

#[test]
fn a_tool_off_the_list_in_the_machine_is_said() {
    const NOT_LISTED: &str = "What is in the machine now is not on this list.";
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = three_tools(&s);
    let h = &mut window(&dir, &s, &id);
    assert!(h.query_by_label(NOT_LISTED).is_none());
    {
        let mut g = s.lock().unwrap();
        let config = g.config_dir.clone();
        let (fresh, written) = Machines::update(&config, &g.machines, |m| {
            let m = m.list.iter_mut().find(|m| m.id == id).unwrap();
            m.remembered.gone = Some(GoneTool {
                id: Some("pen-gone".into()),
                name: Some("Gone pen".into()),
            });
            m.remembered.tool = Some(Tool::Pen);
        });
        written.unwrap();
        g.machines = fresh;
    }
    run(h);
    h.get_by_label(NOT_LISTED);
}

// ---------------------------------------------------------------- jobs

/// The Add of the open dialog is dimmed and says why.
fn add_waits(h: &mut AppHarness) {
    assert!(add_button(h).accesskit_node().is_disabled());
    h.hover_at(egui::pos2(1.0, 1.0));
    run(h);
    assert!(!shows(h, RUNS));
    let at = add_button(h).rect().center();
    h.hover_at(at);
    run(h);
    assert!(shows(h, RUNS));
}

#[test]
fn a_job_dims_the_add_of_the_open_dialog() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let id = held::test_machine(&s);
    let hold = Hold::default();
    s.lock().unwrap().use_transports(Box::new(hold.clone()));
    let _go = LetGo(hold);
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    let job = held::send(&s, &id);
    run(h);
    assert!(!add_button(h).accesskit_node().is_disabled());
    held::runner(&s).start(job, Origin::User, false).unwrap();
    held::step_until(h, "the job runs", |_| {
        matches!(held::job(&s, job).state, JobState::Running { .. })
    });
    run(h);
    add_waits(h);
}

#[test]
fn a_job_of_another_window_dims_the_add_of_the_open_dialog() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = held::test_machine(&s);
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    assert!(!add_button(h).accesskit_node().is_disabled());
    // A lock of a handle of its own counts as another process.
    let path = flatcraft_engine::locks::sending_lock_path(dir.path(), &id);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let lock = std::fs::File::create(&path).unwrap();
    lock.lock().unwrap();
    {
        let mut g = s.lock().unwrap();
        let config = g.config_dir.clone();
        g.machines.mark_needs_reset(&config, &id).unwrap();
    }
    run(h);
    add_waits(h);
}

// ------------------------------------------------------- the numbered cap

const CAP: &str = "Has a numbered cap";

fn ticked(h: &AppHarness) -> bool {
    let node = h.get_by_role_and_label(Role::CheckBox, CAP);
    node.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

fn click_cap(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::CheckBox, CAP).click();
    run(h);
}

#[test]
fn a_new_blade_can_have_a_numbered_cap() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, JINKA, "Jinka");
    // On a list, so that only the dialog has the box.
    s.lock().unwrap().list_the_blade(&id).unwrap();
    let h = &mut window(&dir, &s, &id);
    assert!(h.query_by_label(CAP).is_none());
    open_dialog(h);
    segment(h, "Angle: 60°");
    let top = |h: &AppHarness, role, label| h.get_by_role_and_label(role, label).rect().top();
    let cap = top(h, Role::CheckBox, CAP);
    assert!(top(h, Role::TextInput, "Offset (mm)") < cap);
    assert!(cap < top(h, Role::TextInput, "Tool name"));
    assert!(!ticked(h), "a new blade has none");
    assert!(card_says(
        h,
        Role::CheckBox,
        CAP,
        "sets how deep the blade cuts"
    ));
    segment(h, "Kind: Pen");
    assert!(h.query_by_label(CAP).is_none(), "a pen has none");
    segment(h, "Kind: Blade");
    click_cap(h);
    assert!(ticked(h));
    press_add(h);
    assert_eq!(tool(&s, &id, "60° blade").numbered_cap, Some(true));
    // The new blade is the picked one, and its values say it.
    assert!(ticked(h));
    assert!(card_says(
        h,
        Role::CheckBox,
        CAP,
        "sets how deep the blade cuts"
    ));
    click_cap(h);
    assert!(!ticked(h));
    assert_eq!(tool(&s, &id, "60° blade").numbered_cap, None);
    pick_tool(h, "First blade");
    assert!(!ticked(h), "a Jinka has no cap until the person says so");
    click_cap(h);
    assert!(ticked(h));
    let first = s.lock().unwrap().machines.get(&id).unwrap().tools[0].clone();
    assert_eq!(first.numbered_cap, Some(true));
}

/// The card of a blade without a cap leads to the box in Machines. It is
/// there for the one blade of a machine without a list of tools, and a tick
/// brings the number into the ribbon.
#[test]
fn the_one_blade_of_an_hpgl_cutter_can_have_a_cap() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let id = add_machine(&s, JINKA, "Jinka");
    held::run(&s, "job.set_plotter", serde_json::json!({ "id": JINKA }));
    held::run(
        &s,
        "job.set_material",
        serde_json::json!({ "id": "copy-paper" }),
    );
    let h = &mut window(&dir, &s, &id);
    let prepare = |h: &mut AppHarness| {
        app_mut(h).ui.workspace = Workspace::Prepare;
        run(h);
    };
    prepare(h);
    assert!(h.query_by_label("Blade").is_none(), "no number yet");
    // The way the card names.
    let way = flatcraft_engine::materials::NO_NUMBERED_CAP;
    assert!(way.contains(&format!("turn on {CAP} for it in Machines")));
    let file = dir.path().join("machines.toml");
    let before = std::fs::read(&file).unwrap();
    app_mut(h).ui.workspace = Workspace::Machines;
    run(h);
    assert!(!ticked(h));
    let words = "sets how deep the blade cuts";
    assert!(card_says(h, Role::CheckBox, CAP, words));
    assert!(machine(&s, &id).tools.is_empty());
    assert_eq!(std::fs::read(&file).unwrap(), before, "only looked at");
    click_cap(h);
    // The blade is on a list now, picked, with the box still in view.
    assert!(ticked(h));
    let tools = machine(&s, &id).tools;
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].numbered_cap, Some(true));
    prepare(h);
    let blade = h.get_by_label("Blade").accesskit_node();
    let shown = blade.value().unwrap_or_default();
    assert!(shown.contains('2'), "{shown}");
}

/// A Silhouette has its numbers without a word, so its one blade has no box.
#[test]
fn the_one_blade_of_a_silhouette_has_no_box() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, CAMEO, "Cameo");
    let h = &mut window(&dir, &s, &id);
    assert!(shows(h, NEW_ONE), "the Blade row");
    assert!(h.query_by_label(CAP).is_none());
}

/// A plotter that sets the depth of its blade itself has no cap to turn.
#[test]
fn a_plotter_that_sets_the_depth_dims_the_cap() {
    const WHY: &str = "This plotter sets the depth of its blade itself";
    let dir = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("profiles").join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("auto.toml"),
        "id = \"auto\"\nname = \"Auto blade\"\ninherits = \"file-output-gpgl-cameo2\"\n[capabilities]\ntrack_enhancing = true\nregistration_marks = true\nauto_blade = true\n",
    )
    .unwrap();
    let s = session(&dir);
    let id = add_machine(&s, "auto", "Auto");
    blade(&s, &id, 60.0, 0.4);
    let h = &mut window(&dir, &s, &id);
    pick_tool(h, "60° blade");
    assert!(disabled(h, Role::CheckBox, CAP) && !ticked(h));
    assert!(card_says(h, Role::CheckBox, CAP, WHY));
    pick_tool(h, "45° blade");
    assert!(
        disabled(h, Role::CheckBox, CAP) && !ticked(h),
        "no cap that counts"
    );
    open_dialog(h);
    assert_eq!(
        h.query_all_by_role(Role::CheckBox)
            .filter(|n| n.accesskit_node().is_disabled())
            .count(),
        2,
        "in the dialog too"
    );
}

/// The field for an angle says which number is meant, and only while there is
/// a field.
#[test]
fn an_angle_says_how_it_is_counted() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, CAMEO, "Cameo");
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    let lines = |h: &AppHarness| h.query_all_by_label(COUNT_ANGLE).count();
    assert_eq!(lines(h), 0);
    segment(h, "Angle: Other");
    assert_eq!(lines(h), 1);
    type_only(h, "Angle (degrees)", "30");
    assert_eq!(lines(h), 1, "it stays while the angle is typed");
    // With both fields open, once is enough.
    segment(h, &format!("{FIRST_ROW}: Other"));
    assert_eq!(lines(h), 1);
    segment(h, "Angle: 60°");
    assert_eq!(lines(h), 1);
    segment(h, "Kind: Pen");
    assert_eq!(lines(h), 0);
}

/// The angle line has an X that hides it for good, in every dialog.
#[test]
fn the_angle_line_can_be_hidden() {
    use flatcraft::ui::inspector::blocks::HIDE_TIP;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, CAMEO, "Cameo");
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    segment(h, "Angle: Other");
    assert_eq!(h.query_all_by_label(COUNT_ANGLE).count(), 1);
    // The line has the width of the dialog, and the X is level with its
    // first line.
    let text = h.get_by_label(COUNT_ANGLE).rect();
    let x = h.get_by_role_and_label(Role::Button, HIDE_TIP).rect();
    let row = h
        .ctx
        .fonts_mut(|f| f.row_height(&flatcraft::ui::metrics::secondary()));
    let off = x.center().y - (text.top() + row / 2.0);
    assert!(off.abs() <= 0.5, "{off}: {x:?} {text:?}");
    assert!(text.width() > 220.0, "{text:?}");
    click_button(h, HIDE_TIP);
    assert_eq!(h.query_all_by_label(COUNT_ANGLE).count(), 0);
    assert!(h.query_by_label(HIDE_TIP).is_none());
    assert!(dialog_open(h), "the dialog stays");
    assert!(
        Preferences::load(dir.path())
            .hidden_tips
            .contains("tools.blade_angle")
    );
    // Behind the dialog the note waits, dimmed, with its clock standing:
    // after Cancel its Undo brings the line back.
    let undo = |h: &AppHarness| {
        h.query_all_by_role_and_label(Role::Button, flatcraft::ui::toasts::UNDO)
            .last()
            .expect("a note with Undo")
            .accesskit_node()
            .is_disabled()
    };
    assert!(undo(h));
    common::dialog_button(h, DIALOG, "Cancel").click();
    run(h);
    assert!(!undo(h));
    h.query_all_by_role_and_label(Role::Button, flatcraft::ui::toasts::UNDO)
        .last()
        .unwrap()
        .click();
    run(h);
    open_dialog(h);
    segment(h, "Angle: Other");
    assert_eq!(h.query_all_by_label(COUNT_ANGLE).count(), 1);
    assert!(
        !Preferences::load(dir.path())
            .hidden_tips
            .contains("tools.blade_angle")
    );
}

/// Another window changed the tools, and a change here reads the file before
/// the next frame does: the plans made with the old tools are old.
#[test]
fn a_change_of_a_machine_takes_the_tools_of_another_window() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, CAMEO, "Cameo");
    let mut h = window_sized(&dir, &s, &id, [1400.0, 900.0]);
    let revision = |s: &SharedSession| s.lock().unwrap().materials_revision();
    for round in 0..2 {
        let was = revision(&s);
        let (_, written) = Machines::update(dir.path(), &Machines::default(), |all| {
            let m = all.list.iter_mut().find(|m| m.id == id).unwrap();
            m.blade = Some(format!("another-{round}"));
        });
        written.unwrap();
        let app = app_mut(&mut h);
        match round {
            0 => app.pick_plotter(&id, Some("SER1".into())),
            _ => app.clear_eject_mark(&id),
        }
        assert_eq!(machine(&s, &id).blade, Some(format!("another-{round}")));
        assert_ne!(revision(&s), was, "round {round}");
    }
}

/// `Session::take_machines` is the one way to take machines over in the
/// window: it knows when the plans are old.
#[test]
fn the_window_never_sets_the_machines_of_the_session_itself() {
    let mut dirs = vec![std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src"
    ))];
    let mut found = Vec::new();
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                let lines = text.lines().enumerate();
                found.extend(
                    lines
                        .filter(|(_, l)| l.contains("s.machines = "))
                        .map(|(n, _)| format!("{}:{}", path.display(), n + 1)),
                );
            }
        }
    }
    assert!(found.is_empty(), "{found:#?}");
}

/// The field of a typed angle has no label beside it, so its card says its
/// name.
#[test]
fn the_card_of_a_typed_angle_has_a_title() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, CAMEO, "Cameo");
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    segment(h, "Angle: Other");
    let name = "Angle (degrees)";
    assert!(card_says(h, Role::TextInput, name, name));
}

// ---------------------------------------------------------------- by name

#[test]
fn a_blade_is_added_by_its_name() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, JINKA, "Jinka");
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    // The plain angles first, the makers folded, and the way to any other.
    open_blades(h);
    assert_eq!(listed(h), ["45° blade", "60° blade", "Other blade"]);
    for maker in MAKERS {
        h.get_by_role_and_label(Role::Button, maker);
    }
    let one = |h: &AppHarness| h.get_by_label("Other blade").rect();
    let before = one(h);
    click_button(h, "Roland");
    assert_eq!(one(h), before, "nothing jumps");
    assert_eq!(listed(h).len(), 3 + 8);
    pick_blade(h, "Roland ZEC-U3050");
    assert_eq!(value(h, "Offset (mm)"), "0.5");
    assert_eq!(value(h, "Tool name"), "Roland ZEC-U3050");
    h.get_by_label(PACKET);
    // The offset follows the next one, also a typed one, and can be typed.
    type_only(h, "Offset (mm)", "0.4");
    open_blades(h);
    assert!(
        listed(h).contains(&"Roland ZEC-U3075".to_string()),
        "still unfolded"
    );
    pick_blade(h, "Roland ZEC-U3100");
    assert_eq!(value(h, "Offset (mm)"), "1");
    type_only(h, "Offset (mm)", "0.95");
    press_add(h);
    let t = tool(&s, &id, "Roland ZEC-U3100");
    assert_eq!((t.angle_deg, t.offset_mm), (Some(60.0), Some(0.95)));
    // The same once more needs another name.
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    open_blades(h);
    click_button(h, "Roland");
    pick_blade(h, "Roland ZEC-U3100");
    assert_eq!(value(h, "Tool name"), "Roland ZEC-U3100 2");
}

/// Its maker says no angle, so nobody does.
#[test]
fn a_blade_without_an_angle_is_added() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, JINKA, "Jinka");
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    open_blades(h);
    click_button(h, "Graphtec");
    pick_blade(h, "Graphtec CB09");
    press_add(h);
    let t = tool(&s, &id, "Graphtec CB09");
    assert_eq!((t.angle_deg, t.offset_mm), (None, Some(0.45)));
}

#[test]
fn the_search_finds_a_blade() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, JINKA, "Jinka");
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    open_blades(h);
    assert_eq!(has_keys(h), SEARCH);
    for (typed, found) in [
        ("roland small", vec!["Roland ZEC-U3017"]),
        ("cb15u-k30", vec!["Graphtec CB15U"]),
        ("U5025", vec!["Roland 45° blade"]),
        ("juliet 60", vec!["Siser 60° blade"]),
        ("nonsense", vec![]),
    ] {
        type_only(h, SEARCH, typed);
        let mut expected = found.clone();
        expected.push("Other blade");
        assert_eq!(listed(h), expected, "{typed}");
    }
    h.get_by_label_contains("No blade here has that.");
    // Enter without a match picks nothing, and adds no tool either.
    h.key_press(Key::Enter);
    run(h);
    assert!(blades_open(h) && dialog_open(h));
    type_only(h, SEARCH, "391-358");
    h.key_press(Key::Enter);
    run(h);
    assert!(!blades_open(h) && dialog_open(h));
    assert_eq!(value(h, "Tool name"), "Summa 391-358");
    assert_eq!(value(h, "Offset (mm)"), "0.9");
    // The next look starts without a search.
    open_blades(h);
    assert_eq!(value(h, SEARCH), "");
}

#[test]
fn the_list_of_blades_works_with_the_keys() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, JINKA, "Jinka");
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    let press = |h: &mut AppHarness, key| {
        h.key_press(key);
        run(h);
    };
    h.get_by_role_and_label(Role::ComboBox, "Blade").focus();
    run(h);
    press(h, Key::Enter);
    assert!(blades_open(h) && dialog_open(h));
    assert_eq!(has_keys(h), SEARCH);
    // Escape closes the list and not the dialog.
    press(h, Key::Escape);
    assert!(!blades_open(h) && dialog_open(h));
    assert_eq!(has_keys(h), "Blade");
    press(h, Key::Enter);
    for name in ["45° blade", "60° blade", "GCC"] {
        press(h, Key::ArrowDown);
        assert_eq!(has_keys(h), name);
    }
    press(h, Key::ArrowRight);
    assert_eq!(has_keys(h), "GCC");
    press(h, Key::ArrowDown);
    assert_eq!(has_keys(h), "GCC black cap");
    press(h, Key::ArrowLeft);
    assert_eq!(has_keys(h), "GCC");
    press(h, Key::ArrowLeft);
    press(h, Key::ArrowDown);
    assert_eq!(has_keys(h), "Graphtec");
    press(h, Key::End);
    assert_eq!(has_keys(h), "Other blade");
    press(h, Key::Home);
    press(h, Key::ArrowUp);
    assert_eq!(has_keys(h), SEARCH);
    for _ in 0..4 {
        press(h, Key::ArrowDown);
    }
    // Enter unfolds a maker and picks a blade, and adds no tool.
    press(h, Key::Enter);
    press(h, Key::ArrowDown);
    assert_eq!(has_keys(h), "Graphtec CB09");
    press(h, Key::Enter);
    assert!(!blades_open(h) && dialog_open(h));
    assert_eq!(value(h, "Tool name"), "Graphtec CB09");
}

/// A click beside the open list closes the list, not the dialog.
#[test]
fn a_click_beside_the_list_keeps_the_dialog() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, JINKA, "Jinka");
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    open_blades(h);
    common::click_at(h, egui::pos2(20.0, 700.0));
    run(h);
    assert!(!blades_open(h), "the list closed");
    assert!(dialog_open(h), "the dialog is still there");
}

#[test]
fn the_list_of_blades_fits_the_smallest_window() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, JINKA, "Jinka");
    let h = &mut window_sized(&dir, &s, &id, [900.0, 600.0]);
    open_dialog(h);
    open_blades(h);
    let all = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0));
    let search = h.get_by_role_and_label(Role::TextInput, SEARCH).rect();
    let other = h.get_by_role_and_label(Role::ListBoxOption, "Other blade");
    assert!(all.contains_rect(search) && all.contains_rect(other.rect()));
    click_button(h, "GCC");
    pick_blade(h, "GCC green cap");
    assert_eq!(value(h, "Offset (mm)"), "0.5");
}

/// A plotter that corrects the corners itself has the choice of before.
#[test]
fn a_plotter_that_steers_itself_has_no_list_of_blades() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let cameo = add_machine(&s, CAMEO, "Cameo");
    let jinka = add_machine(&s, JINKA, "Jinka");
    let h = &mut window(&dir, &s, &cameo);
    open_dialog(h);
    for angle in ["45°", "60°", "Other"] {
        h.get_by_role_and_label(Role::RadioButton, &format!("Angle: {angle}"));
    }
    assert!(h.query_by_role_and_label(Role::ComboBox, "Blade").is_none());
    h.key_press(Key::Escape);
    run(h);
    app_mut(h).ui.manage.selected = Some(jinka);
    run(h);
    open_dialog(h);
    assert!(
        h.query_by_role_and_label(Role::RadioButton, "Angle: 45°")
            .is_none()
    );
    h.get_by_role_and_label(Role::ComboBox, "Blade");
}

/// The card of a blade says what it sets and which holder takes it.
#[test]
fn the_card_of_a_named_blade_says_which_holder() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, JINKA, "Jinka");
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    open_blades(h);
    let row = Role::ListBoxOption;
    assert!(card_says(
        h,
        row,
        "45° blade",
        "Sets the offset to 0.38 mm."
    ));
    assert!(card_says(h, row, "Other blade", "You type its offset"));
    assert!(card_says(
        h,
        Role::Button,
        "Summa",
        "Shows the blades of Summa."
    ));
    click_button(h, "Graphtec");
    let card = "Sets the offset to 0.45 mm. It is 0.9 mm thick at its shank, the round part that goes into the holder.";
    assert!(card_says(h, row, "Graphtec CB09", card));
}

// ---------------------------------------------------------------- the size

const SIZE: &str = "That looks like the size of the blade. The offset is half of it: 0.45 mm.";

#[test]
fn the_size_of_a_blade_typed_as_its_offset_is_said() {
    let dir = tempfile::tempdir().unwrap();
    silhouette_host(&dir);
    let s = session(&dir);
    let id = add_machine(&s, "mine", "Cameo");
    blade(&s, &id, 60.0, 0.23);
    let h = &mut window(&dir, &s, &id);
    pick_tool(h, "60° blade");
    type_into(h, "Offset (mm)", "1");
    assert!(!shows(h, "That looks like the size"));
    type_into(h, "Offset (mm)", "0.9");
    h.get_by_label(SIZE);
    assert_eq!(
        tool(&s, &id, "60° blade").offset_mm,
        Some(0.9),
        "it is the person's"
    );
    click_button(h, "Use 0.45");
    assert_eq!(tool(&s, &id, "60° blade").offset_mm, Some(0.45));
    assert_eq!(value(h, "Offset (mm)"), "0.45");
    assert!(!shows(h, "That looks like the size"));
    // In the dialog too.
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    type_only(h, "Offset (mm)", "1.5");
    h.get_by_label_contains("The offset is half of it: 0.75 mm.");
    click_button(h, "Use 0.75");
    assert_eq!(value(h, "Offset (mm)"), "0.75");
    assert!(dialog_open(h) && !shows(h, "That looks like the size"));
}

/// A Summa blade has 0.9, and on another plotter any blade can.
#[test]
fn a_blade_that_really_has_0_9_gets_no_hint() {
    let dir = tempfile::tempdir().unwrap();
    silhouette_host(&dir);
    let s = session(&dir);
    let mine = add_machine(&s, "mine", "Cameo");
    let jinka = add_machine(&s, JINKA, "Jinka");
    blade(&s, &jinka, 60.0, 0.23);
    let h = &mut window(&dir, &s, &jinka);
    pick_tool(h, "60° blade");
    for mm in ["0.9", "1", "1.5"] {
        type_into(h, "Offset (mm)", mm);
        assert!(!shows(h, "That looks like the size"), "{mm}");
    }
    app_mut(h).ui.manage.selected = Some(mine);
    run(h);
    open_dialog(h);
    open_blades(h);
    click_button(h, "Summa");
    pick_blade(h, "Summa 391-358");
    assert_eq!(value(h, "Offset (mm)"), "0.9");
    assert!(!shows(h, "That looks like the size"));
    type_only(h, "Offset (mm)", "0.9");
    assert!(!shows(h, "That looks like the size"), "typed, and right");
    press_add(h);
    assert!(!shows(h, "That looks like the size"));
}

// ------------------------------------------------------ what a reader hears

/// The screen reader hears what a row shows beside its name, and the offset.
#[test]
fn a_row_of_the_blades_says_what_it_is_for() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, JINKA, "Jinka");
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    open_blades(h);
    click_button(h, "Roland");
    for (role, name, says) in [
        (Role::Button, "Roland", "8 blades"),
        (
            Role::ListBoxOption,
            "45° blade",
            "any maker, offset 0.38 mm",
        ),
        (
            Role::ListBoxOption,
            "Roland ZEC-U3050",
            "60°, thick material, offset 0.5 mm",
        ),
        // Its name says the angle already.
        (
            Role::ListBoxOption,
            "Roland 30° replacement blade",
            "from a set of three, offset 0.25 mm",
        ),
    ] {
        let node = h.get_by_role_and_label(role, name);
        let said = node.accesskit_node().description();
        assert_eq!(said.as_deref(), Some(says), "{name}");
    }
}

/// The card of the button says only what is known about such blades.
#[test]
fn the_card_of_use_half_says_where_it_is_from() {
    let dir = tempfile::tempdir().unwrap();
    silhouette_host(&dir);
    let s = session(&dir);
    let id = add_machine(&s, "mine", "Cameo");
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    for (typed, half) in [("0.9", "0.45"), ("1.5", "0.75")] {
        type_only(h, "Offset (mm)", typed);
        let card = format!(
            "Puts {half} mm into the field above. 0.9 and 1.5 mm are how thick such blades are. The tip stands half of that off the middle."
        );
        assert!(card_says(h, Role::Button, &format!("Use {half}"), &card));
    }
}

/// A first blade picked by its name is known: the dialog does not ask.
#[test]
fn the_dialog_does_not_ask_about_a_blade_picked_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, JINKA, "Jinka");
    let picked = flatcraft_engine::machine_tools::PickedBlade::Named("graphtec-cb09".into());
    s.lock().unwrap().pick_blade(&id, &picked).unwrap();
    let h = &mut window(&dir, &s, &id);
    open_dialog(h);
    assert!(!shows(h, FIRST_ROW));
}
