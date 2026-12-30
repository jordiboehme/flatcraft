//! A plotter preset a person made finds its way to their machine: the card
//! on the preset's page, a change of the preset for one machine, and the
//! presets of a machine in the machine list of Prepare and Layout.

use crate::common;
use common::RunPlan as _;

use std::path::Path;
use std::sync::{Arc, Mutex};

use common::held::{run, runner, send};
use common::preset_page::{ask_save_as, press as push, unfold, value};
use common::{AppHarness, app, app_mut, import_square, undo_len};
use egui::Key;
use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::cut_bar;
use flatcraft::ui::devices::Polling;
use flatcraft::ui::machines::{Tab, uses};
use flatcraft::ui::prepare::Snapshot;
use flatcraft::ui::profiles_window as presets;
use flatcraft::ui::toasts::{self, ToastAction};
use flatcraft::ui::{Action, Workspace};
use flatcraft_device::PresetInfo;
use flatcraft_device::link::fake::{FakeEvent, FakeFinder};
use flatcraft_device::link::{Finder, Found};
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::machine_preset::{PRESET_BUSY, PRESET_MARKED};
use flatcraft_engine::machines::{EjectReason, Machine, MachineId, Machines, SaveTo};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{Origin, Session};
use flatcraft_mcp::SharedSession;
use serde_json::json;

const CAMEO: &str = "silhouette-cameo-2";
const NAME: &str = "Silhouette Cameo 2";
const COPY: &str = "user-my-silhouette-cameo-2";
const COPY_NAME: &str = "My Silhouette Cameo 2";
const BUILT_IN_LINE: &str = "Silhouette Cameo 2 (built-in)";

// ---------------------------------------------------------------- helpers

/// A Cameo 2 with `serial` on the port `port`.
fn plotter(serial: Option<&str>, port: &str) -> Found {
    Found {
        port: port.into(),
        vid: 0x0b4d,
        pid: 0x112b,
        serial: serial.map(str::to_string),
        strings: Default::default(),
    }
}

/// An own preset in the store, before the session is made.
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

/// A session with File Output and the USB machines `usb` (preset, name,
/// serial), and the plotters `found` on the bus.
fn rig(
    dir: &tempfile::TempDir,
    usb: &[(&str, &str, &str)],
    found: Vec<Found>,
) -> (SharedSession, Vec<MachineId>, Arc<FakeFinder>) {
    std::fs::create_dir_all(dir.path().join("output")).unwrap();
    let mut machines = Machines::seeded(Some(dir.path().join("output")));
    let ids = usb
        .iter()
        .map(|(preset, name, serial)| {
            let info = PresetInfo {
                id: (*preset).into(),
                name: (*name).into(),
                system: true,
                inherits: None,
                simulator: false,
                developer: false,
                import_hint: None,
            };
            machines.add_with_serial(&info, false, Some((*serial).into()))
        })
        .collect();
    machines.save(dir.path()).unwrap();
    let bus = Arc::new(FakeFinder::new(
        found
            .into_iter()
            .map(|f| (f, vec![FakeEvent::status("0"); 4]))
            .collect(),
    ));
    let profiles = flatcraft_device::ProfileStore::load(&dir.path().join("profiles")).unwrap();
    let s = Session::with_finder(
        profiles,
        Preferences {
            offer_save: false,
            ..Preferences::default()
        },
        true,
        dir.path().to_path_buf(),
        Arc::clone(&bus) as Arc<dyn Finder>,
    );
    let s = Arc::new(Mutex::new(s));
    if usb.iter().any(|(p, ..)| *p == CAMEO) {
        run(&s, "job.set_plotter", json!({ "id": CAMEO }));
    }
    import_square(&s);
    (s, ids, bus)
}

/// The owner's machine: a Cameo 2 on USB, plugged in, on the built-in
/// preset, with a square of the open design on it.
fn cameo(dir: &tempfile::TempDir) -> (SharedSession, MachineId) {
    let found = vec![plotter(Some("SER1"), "usb-1")];
    let (s, ids, _) = rig(dir, &[(CAMEO, NAME, "SER1")], found);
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

const WIDE: [f32; 2] = [1400.0, 900.0];
const SMALL: [f32; 2] = [900.0, 600.0];

fn go(h: &mut AppHarness, w: Workspace) {
    let ctx = h.ctx.clone();
    app_mut(h).apply(&ctx, vec![Action::SetWorkspace(w)]);
    h.run_plan();
    h.run_plan();
}

/// Opens a tab, with every group and the whole preset list open.
fn to_tab(h: &mut AppHarness, tab: Tab) {
    unfold(h);
    go(h, Workspace::Machines);
    h.get_by_role_and_label(Role::Tab, tab.name()).click();
    h.run_plan();
}

fn click(h: &mut AppHarness, name: &str) {
    h.get_by_role_and_label(Role::Button, name).click();
    h.run_plan();
    h.run_plan();
}

/// A row of the preset list, right of the machine list, which may have a
/// machine of that name.
fn click_preset(h: &mut AppHarness, name: &str) {
    let row = |h: &AppHarness| {
        h.query_all_by_role_and_label(Role::Button, name)
            .max_by(|a, b| a.rect().left().total_cmp(&b.rect().left()))
            .expect("a preset")
            .rect()
    };
    h.query_all_by_role_and_label(Role::Button, name)
        .max_by(|a, b| a.rect().left().total_cmp(&b.rect().left()))
        .expect("a preset")
        .scroll_to_me();
    h.run_plan();
    let at = row(h).center();
    common::click_at(h, at);
    h.run_plan();
}

/// A row of the machine list on the left of Machines.
fn click_machine(h: &mut AppHarness, name: &str) {
    h.query_all_by_role_and_label(Role::Button, name)
        .min_by(|a, b| a.rect().left().total_cmp(&b.rect().left()))
        .expect("a machine")
        .click();
    h.run_plan();
}

fn type_into(h: &mut AppHarness, label: &str, text: &str) {
    let label = &value(h, label);
    h.get_by_label(label).scroll_to_me();
    h.run_plan();
    h.get_by_label(label).click();
    h.run_plan();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_plan();
    h.get_by_label(label).type_text(text);
    h.run_plan();
    h.key_press(Key::Enter);
    h.run_plan();
    h.run_plan();
}

/// Presets, the built-in Cameo 2, Save as, `name`, Create.
fn save_as(h: &mut AppHarness, name: &str) {
    to_tab(h, Tab::Presets);
    click_preset(h, NAME);
    ask_save_as(h);
    assert!(shows(h, presets::SAVE_AS_LINE), "the dialog says it");
    h.get_by_label("Preset name").click();
    h.run_plan();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_plan();
    h.get_by_label("Preset name").type_text(name);
    h.run_plan();
    click(h, "Create");
}

fn stored(dir: &Path) -> Vec<Machine> {
    Machines::read(dir).unwrap().list
}

fn preset_of(dir: &Path, id: &MachineId) -> String {
    stored(dir)
        .into_iter()
        .find(|m| &m.id == id)
        .unwrap()
        .profile_id
}

fn shows(h: &AppHarness, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

fn notices(h: &AppHarness, text: &str) -> usize {
    let all = &app(h).ui.toasts;
    all.iter().filter(|t| t.text == text).count()
}

fn dimmed(h: &AppHarness, name: &str) -> bool {
    h.get_by_role_and_label(Role::Button, name)
        .accesskit_node()
        .is_disabled()
}

/// The hover card of the button `name` says `text`.
fn card_says(h: &mut AppHarness, name: &str, text: &str) -> bool {
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    let count = |h: &AppHarness| h.query_all_by_label_contains(text).count();
    let before = count(h);
    let at = h.get_by_role_and_label(Role::Button, name).rect().center();
    h.hover_at(at);
    h.run_plan();
    h.run_plan();
    let says = count(h) > before;
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    says
}

fn snap(h: &mut AppHarness) -> Snapshot {
    let ctx = h.ctx.clone();
    flatcraft::ui::prepare::snapshot(app_mut(h), &ctx)
}

fn draft(h: &AppHarness) -> &presets::Draft<flatcraft_device::PlotterProfile> {
    app(h).ui.profiles.plotter.as_ref().expect("a preset")
}

fn combo_value(h: &AppHarness) -> String {
    h.get_by_role_and_label(Role::ComboBox, "Machine")
        .accesskit_node()
        .value()
        .unwrap_or_default()
}

/// Opens the machine list of the workspace that shows.
fn open_list(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::ComboBox, "Machine").click();
    h.run_plan();
    h.run_plan();
    assert!(shows(h, cut_bar::YOUR_MACHINES), "the list is open");
}

fn list_is_open(h: &AppHarness) -> bool {
    h.query_by_label(cut_bar::YOUR_MACHINES).is_some()
}

/// The pointer on the machine's line: its presets open.
fn open_presets(h: &mut AppHarness, machine: &str) {
    let at = h
        .get_by_role_and_label(Role::Button, machine)
        .rect()
        .center();
    h.hover_at(at);
    h.run_plan();
    h.run_plan();
}

fn ticked(h: &AppHarness, name: &str) -> bool {
    h.get_by_role_and_label(Role::Button, name)
        .accesskit_node()
        .toggled()
        == Some(Toggled::True)
}

fn description(h: &AppHarness, name: &str) -> String {
    h.get_by_role_and_label(Role::Button, name)
        .accesskit_node()
        .description()
        .unwrap_or_default()
}

fn plotter_of(s: &SharedSession, doc: u64) -> String {
    let g = s.lock().unwrap();
    let i = g.doc_index(doc).unwrap();
    g.docs[i].document.job.plotter_id.clone()
}

fn active_doc(s: &SharedSession) -> u64 {
    s.lock().unwrap().doc().id()
}

/// A job that waits at its start check.
fn waiting_job(s: &SharedSession, machine: &MachineId) -> JobId {
    let id = send(s, machine);
    runner(s).wait_settled(id);
    id
}

/// The Undo of the notice: the lowest one, the app bar has an Undo too.
fn click_undo(h: &mut AppHarness) {
    let lowest = |a: &egui_kittest::Node<'_>, b: &egui_kittest::Node<'_>| {
        a.rect().top().total_cmp(&b.rect().top())
    };
    h.query_all_by_role_and_label(Role::Button, toasts::UNDO)
        .max_by(lowest)
        .expect("a notice with Undo")
        .click();
    h.run_plan();
    h.run_plan();
}

fn undo_notices(h: &AppHarness) -> usize {
    let back = |t: &&flatcraft::ui::Toast| matches!(t.action, Some(ToastAction::PresetBack { .. }));
    app(h).ui.toasts.iter().filter(back).count()
}

fn undo_notice(h: &AppHarness) -> bool {
    undo_notices(h) > 0
}

/// Sets the marks of `id` in the file and in the session.
fn mark(s: &SharedSession, dir: &Path, id: &MachineId, reset: bool, eject: Option<EjectReason>) {
    let mut g = s.lock().unwrap();
    g.machines.set_marks(dir, id, reset, eject).unwrap();
}

// ---------------------------------------------------------------- the owner's path

#[test]
fn a_copy_of_the_cameos_preset_reaches_prepare() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    save_as(&mut h, COPY_NAME);
    assert_eq!(draft(&h).id, COPY);
    // Its page says that nothing changed for the machine.
    assert!(shows(&h, uses::UNUSED_TITLE));
    assert!(shows(&h, &uses::unused_text(COPY_NAME)));
    assert_eq!(preset_of(dir.path(), &id), CAMEO);
    let use_it = uses::use_it(NAME);
    assert!(card_says(&mut h, &use_it, &uses::use_card(NAME, COPY_NAME)));
    click(&mut h, &use_it);
    assert_eq!(preset_of(dir.path(), &id), COPY);
    assert!(!shows(&h, uses::UNUSED_TITLE));
    assert!(shows(&h, "Used by Silhouette Cameo 2."));
    assert_eq!(notices(&h, &uses::now_uses(NAME, COPY_NAME)), 1);
    // The open design goes with it.
    assert_eq!(plotter_of(&s, active_doc(&s)), COPY);
    type_into(&mut h, "Blade offset (mm)", "0.6");
    push(&mut h, "Save");
    go(&mut h, Workspace::Prepare);
    assert_eq!(combo_value(&h), format!("{NAME} \u{b7} {COPY_NAME}"));
    let snap = snap(&mut h);
    assert_eq!(snap.cut_plotter.as_ref().unwrap().blade_offset_mm, 0.6);
    assert_eq!(cut_bar::machine_name(&snap), NAME, "the plain name");
    let job = waiting_job(&s, &id);
    let frozen = runner(&s).frozen(job).expect("planned");
    assert_eq!(frozen.profile.id, COPY);
    assert_eq!(frozen.profile.blade_offset_mm, 0.6);
}

#[test]
fn doing_nothing_leaves_the_machine_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = cameo(&dir);
    let before = std::fs::read(dir.path().join("machines.toml")).unwrap();
    let mut h = window(&dir, &s, WIDE);
    save_as(&mut h, COPY_NAME);
    go(&mut h, Workspace::Prepare);
    assert_eq!(
        std::fs::read(dir.path().join("machines.toml")).unwrap(),
        before
    );
    assert_eq!(combo_value(&h), NAME);
    open_list(&mut h);
    open_presets(&mut h, NAME);
    assert!(ticked(&h, BUILT_IN_LINE));
    assert!(!ticked(&h, COPY_NAME));
    h.key_press(Key::Escape);
    h.run_plan();
    assert_eq!(preset_of(dir.path(), &id), CAMEO);
    to_tab(&mut h, Tab::Presets);
    click_preset(&mut h, COPY_NAME);
    assert!(shows(&h, uses::UNUSED_TITLE), "the card is still there");
    // On the Mats tab too: a mat is a value of the preset.
    to_tab(&mut h, Tab::Mats);
    assert!(shows(&h, uses::UNUSED_TITLE));
}

#[test]
fn unsaved_changes_are_saved_before_a_machine_gets_the_preset() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
    let (s, id) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    to_tab(&mut h, Tab::Presets);
    click_preset(&mut h, COPY_NAME);
    let use_it = uses::use_it(NAME);
    assert!(!dimmed(&h, &use_it));
    // A number still being typed when the button is clicked counts too.
    h.get_by_label("Scale x").scroll_to_me();
    h.run_plan();
    h.get_by_label("Scale x").click();
    h.run_plan();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_plan();
    h.get_by_label("Scale x").type_text("1.01");
    h.run_plan();
    if !dimmed(&h, &use_it) {
        click(&mut h, &use_it);
    }
    h.key_press(Key::Enter);
    h.run_plan();
    assert_eq!(preset_of(dir.path(), &id), CAMEO);
    assert_eq!(draft(&h).edit.scale_x, 1.01, "nothing typed is lost");
    assert!(dimmed(&h, &use_it));
    assert!(card_says(&mut h, &use_it, uses::SAVE_FIRST));
    push(&mut h, "Save");
    click(&mut h, &use_it);
    assert_eq!(preset_of(dir.path(), &id), COPY);
}

#[test]
fn undo_puts_the_old_preset_back() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
    let (s, id) = cameo(&dir);
    let doc = active_doc(&s);
    let mut h = window(&dir, &s, WIDE);
    to_tab(&mut h, Tab::Presets);
    click_preset(&mut h, COPY_NAME);
    click(&mut h, &uses::use_it(NAME));
    assert_eq!(plotter_of(&s, doc), COPY);
    let at = h
        .query_all_by_role_and_label(Role::Button, toasts::UNDO)
        .map(|b| b.rect().center())
        .max_by(|a, b| a.y.total_cmp(&b.y))
        .unwrap();
    h.hover_at(at);
    h.run_plan();
    h.run_plan();
    assert!(shows(&h, &uses::back_card(NAME)));
    // The rules hold for the way back too, and the notice stays for later.
    let job = waiting_job(&s, &id);
    h.run_plan();
    click_undo(&mut h);
    assert_eq!(preset_of(dir.path(), &id), COPY);
    assert_eq!(plotter_of(&s, doc), COPY);
    assert_eq!(notices(&h, PRESET_BUSY), 1);
    assert!(undo_notice(&h));
    runner(&s).cancel(job);
    runner(&s).wait_finished(job);
    h.run_plan();
    click_undo(&mut h);
    assert_eq!(preset_of(dir.path(), &id), CAMEO);
    assert_eq!(plotter_of(&s, doc), CAMEO);
    assert!(!undo_notice(&h));
    assert!(
        preset_file(dir.path(), COPY).exists(),
        "a preset the person made stays"
    );
}

/// Only the last change of a machine can be taken back: an older notice
/// would put back a preset nobody remembers.
#[test]
fn an_older_notice_goes_with_the_next_change() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
    copy_of_the_cameo(dir.path(), "user-b", "Thick card");
    let (s, id) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    assert!(app_mut(&mut h).use_preset(&id, COPY, None));
    assert!(app_mut(&mut h).use_preset(&id, "user-b", None));
    h.run_plan();
    assert_eq!(undo_notices(&h), 1);
    click_undo(&mut h);
    assert_eq!(preset_of(dir.path(), &id), COPY);
    // The same preset again is no change and says nothing.
    let n = app(&h).ui.toasts.len();
    assert!(app_mut(&mut h).use_preset(&id, COPY, None));
    assert_eq!(app(&h).ui.toasts.len(), n);
    // The Plotter preset row changes it without a notice of its own.
    assert!(app_mut(&mut h).use_preset(&id, "user-b", None));
    app_mut(&mut h).pick_preset(&id, CAMEO);
    assert!(!undo_notice(&h));
}

/// Two machines of one model on one preset: another preset for one of
/// them never sends a design to the other one.
#[test]
fn a_design_stays_on_its_machine() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
    let two = [(CAMEO, "Kitchen", "SER1"), (CAMEO, "Garage", "SER2")];
    let (s, ids, _) = rig(&dir, &two, Vec::new());
    let first = active_doc(&s);
    run(&s, "document.new", json!({}));
    run(&s, "job.set_plotter", json!({ "id": CAMEO }));
    let second = active_doc(&s);
    let mut h = window(&dir, &s, WIDE);
    // Both designs go to Kitchen, the first of the two.
    let goes_to = |h: &mut AppHarness, doc: u64| {
        run(&s, "document.switch", json!({ "doc_id": doc }));
        h.run_plan();
        snap(h).choice.machine.as_ref().unwrap().name.clone()
    };
    assert_eq!(goes_to(&mut h, first), "Kitchen");
    assert_eq!(goes_to(&mut h, second), "Kitchen");
    // Garage gets the copy: no design moves to it.
    assert!(app_mut(&mut h).use_preset(&ids[1], COPY, Some(second)));
    assert_eq!(plotter_of(&s, second), CAMEO, "it is Kitchen's design");
    assert_eq!(goes_to(&mut h, second), "Kitchen");
    app_mut(&mut h).pick_preset(&ids[1], CAMEO);
    // Kitchen gets it: both stay with Kitchen.
    assert!(app_mut(&mut h).use_preset(&ids[0], COPY, Some(second)));
    assert_eq!(goes_to(&mut h, first), "Kitchen");
    assert_eq!(goes_to(&mut h, second), "Kitchen");
}

// ---------------------------------------------------------------- a change for one machine

/// Another blade offset for machine `id` alone.
fn change_for(h: &mut AppHarness, id: &MachineId, blade: f64) -> bool {
    let done = app_mut(h).change_preset_of(id, SAID.into(), |p| p.blade_offset_mm = blade);
    h.run_plan();
    h.run_plan();
    done
}

const SAID: &str = "The blade is another one now.";

fn blade_of(s: &SharedSession, id: &str) -> f64 {
    let g = s.lock().unwrap();
    g.profiles.plotter(id).unwrap().blade_offset_mm
}

/// A copy of the built-in preset at first, in place from then on, with one
/// notice each time and its Undo.
#[test]
fn a_change_goes_into_a_copy_and_then_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = cameo(&dir);
    let doc = active_doc(&s);
    let mut h = window(&dir, &s, WIDE);
    let here = app(&h).ui.workspace;
    assert!(change_for(&mut h, &id, 0.6));
    assert_eq!(app(&h).ui.workspace, here, "no page opens");
    assert_eq!(preset_of(dir.path(), &id), COPY);
    assert_eq!(plotter_of(&s, doc), COPY);
    assert_eq!((blade_of(&s, CAMEO), blade_of(&s, COPY)), (0.45, 0.6));
    assert_eq!(notices(&h, SAID), 1);
    // Undo: nothing is left of it.
    click_undo(&mut h);
    assert_eq!(preset_of(dir.path(), &id), CAMEO);
    assert_eq!(plotter_of(&s, doc), CAMEO);
    assert!(!preset_file(dir.path(), COPY).exists());
    // In place.
    assert!(change_for(&mut h, &id, 0.6));
    app_mut(&mut h).ui.toasts.clear();
    let count = s.lock().unwrap().profiles.plotters().len();
    assert!(change_for(&mut h, &id, 0.7));
    assert!(change_for(&mut h, &id, 0.8));
    assert_eq!(s.lock().unwrap().profiles.plotters().len(), count);
    assert_eq!(preset_of(dir.path(), &id), COPY);
    assert_eq!(blade_of(&s, COPY), 0.8);
    assert_eq!(notices(&h, SAID), 1, "the older one would put back 0.6");
    click_undo(&mut h);
    assert_eq!(blade_of(&s, COPY), 0.7);
    assert_eq!(notices(&h, SAID), 0);
    // The same value again is no change.
    assert!(change_for(&mut h, &id, 0.7));
    assert_eq!(notices(&h, SAID), 0);
    // A value nobody can store is refused.
    assert!(!change_for(&mut h, &id, -1.0));
    assert_eq!(blade_of(&s, COPY), 0.7);
    let no = "Cannot save My Silhouette Cameo 2: The blade offset must not be negative.";
    assert_eq!(notices(&h, no), 1);
}

/// The page of the preset is open meanwhile: it follows, and what is not
/// saved there stays.
#[test]
fn a_change_in_place_keeps_what_the_page_has() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), "user-shop", "Shop");
    let (s, ids, _) = rig(&dir, &[("user-shop", NAME, "SER1")], Vec::new());
    let mut h = window(&dir, &s, WIDE);
    to_tab(&mut h, Tab::Presets);
    click_machine(&mut h, NAME);
    assert!(change_for(&mut h, &ids[0], 0.6));
    assert_eq!(draft(&h).edit.blade_offset_mm, 0.6);
    assert!(!draft(&h).changed());
    type_into(&mut h, "Scale x", "1.01");
    assert!(change_for(&mut h, &ids[0], 0.7));
    let d = draft(&h);
    assert_eq!((d.edit.blade_offset_mm, d.edit.scale_x), (0.7, 1.01));
    assert_eq!((d.saved.blade_offset_mm, d.saved.scale_x), (0.7, 1.0));
    // Saved by the person: the Undo would take that back too, so it says no.
    push(&mut h, "Save");
    click_undo(&mut h);
    assert_eq!(blade_of(&s, "user-shop"), 0.7);
    assert_eq!(notices(&h, &uses::changed_again("Shop")), 1);
    assert!(app(&h).ui.toasts.iter().all(|t| t.action.is_none()));
}

/// Undo keeps the copy when only its name, its notes or a value that is
/// not saved yet changed, or when something else uses it.
#[test]
fn undo_keeps_a_copy_that_is_no_longer_only_a_copy() {
    type Change = fn(&mut AppHarness, &SharedSession, &Path);
    let changes: [(&str, Change); 5] = [
        ("name", |h, _, _| {
            type_into(h, "Name", "Mine");
            push(h, "Save");
        }),
        ("notes", |h, s, _| {
            s.lock()
                .unwrap()
                .profiles
                .set_plotter_notes(COPY, "Good for card.")
                .unwrap();
            h.run_plan();
        }),
        ("not saved", |h, _, _| {
            type_into(h, "Blade offset (mm)", "0.6")
        }),
        ("another machine", |h, s, dir| {
            let mut g = s.lock().unwrap();
            let (fresh, _) = Machines::update(dir, &g.machines.clone(), |m| {
                let file = m.list[0].id.clone();
                m.put_profile(&file, COPY);
            });
            g.machines = fresh;
            drop(g);
            h.run_plan();
        }),
        ("the default", |h, s, _| {
            let mut g = s.lock().unwrap();
            g.update_prefs(|p| p.default_plotter = COPY.into()).unwrap();
            drop(g);
            h.run_plan();
        }),
    ];
    for (what, change) in changes {
        let dir = tempfile::tempdir().unwrap();
        let (s, id) = cameo(&dir);
        let mut h = window(&dir, &s, WIDE);
        to_tab(&mut h, Tab::Presets);
        click_machine(&mut h, NAME);
        type_into(&mut h, "Blade offset (mm)", "0.5");
        push(&mut h, "Save for Silhouette Cameo 2");
        assert_eq!(draft(&h).id, COPY, "{what}");
        change(&mut h, &s, dir.path());
        click_undo(&mut h);
        assert_eq!(preset_of(dir.path(), &id), CAMEO, "{what}");
        assert!(preset_file(dir.path(), COPY).exists(), "{what}");
        if what == "not saved" {
            assert_eq!(draft(&h).edit.blade_offset_mm, 0.6);
            assert!(shows(&h, presets::DISCARD_TITLE));
        }
    }
}

/// A change for a File Output machine makes a copy that becomes its Format.
#[test]
fn a_change_for_file_output_becomes_its_format() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    to_tab(&mut h, Tab::Presets);
    click_machine(&mut h, "File Output");
    let file = stored(dir.path())[0].id.clone();
    type_into(&mut h, "Blade offset (mm)", "0.6");
    push(&mut h, "Save for File Output");
    let copy = preset_of(dir.path(), &file);
    assert!(copy.starts_with("user-my-file-output"), "{copy}");
    assert_eq!(draft(&h).id, copy);
    click_undo(&mut h);
    let seed = flatcraft_engine::machines::SEED_PROFILE;
    assert_eq!(preset_of(dir.path(), &file), seed);
    assert!(!preset_file(dir.path(), &copy).exists());
    assert_eq!(
        s.lock().unwrap().prefs.default_plotter,
        seed,
        "new designs start on what they started on"
    );
}

// ---------------------------------------------------------------- the rules

/// Every way is dimmed with `why`, and a click that comes too late changes
/// nothing and says it.
fn every_way_is_shut(h: &mut AppHarness, dir: &Path, id: &MachineId, why: &str) {
    let machines = std::fs::read(dir.join("machines.toml")).unwrap();
    // The machine list.
    go(h, Workspace::Prepare);
    open_list(h);
    open_presets(h, NAME);
    assert!(dimmed(h, COPY_NAME), "{why}");
    assert!(!dimmed(h, BUILT_IN_LINE), "the one in use picks");
    assert!(!dimmed(h, NAME), "the machine itself can be picked");
    assert!(card_says(h, COPY_NAME, why) || description(h, COPY_NAME) == why);
    assert_eq!(description(h, COPY_NAME), why);
    h.key_press(Key::Escape);
    h.run_plan();
    // The preset's page.
    to_tab(h, Tab::Presets);
    click_preset(h, COPY_NAME);
    let use_it = uses::use_it(NAME);
    assert!(dimmed(h, &use_it), "{why}");
    assert!(card_says(h, &use_it, why));
    // The built-in one's page.
    click_machine(h, NAME);
    type_into(h, "Scale x", "1.01");
    let save = "Save for Silhouette Cameo 2";
    assert!(dimmed(h, save), "{why}");
    assert!(card_says(h, save, why));
    push(h, "Revert");
    // Too late: the check inside.
    let before = notices(h, why);
    let presets = std::fs::read_dir(dir.join("profiles/plotters"))
        .unwrap()
        .count();
    assert!(!app_mut(h).use_preset(id, COPY, None));
    assert!(!change_for(h, id, 0.6));
    let ctx = h.ctx.clone();
    let doc_id = app(h).session.lock().unwrap().doc().id();
    let undo = app(h).session.clone();
    let undo = undo_len(&undo);
    let pick = Action::PickPreset {
        doc_id,
        machine: id.clone(),
        preset: COPY.into(),
    };
    app_mut(h).apply(&ctx, vec![pick]);
    h.run_plan();
    assert_eq!(notices(h, why), before + 3);
    let session = app(h).session.clone();
    assert_eq!(undo_len(&session), undo, "no design changed");
    assert_eq!(std::fs::read(dir.join("machines.toml")).unwrap(), machines);
    let now = std::fs::read_dir(dir.join("profiles/plotters"))
        .unwrap()
        .count();
    assert_eq!(now, presets, "no copy was made");
}

#[test]
fn a_busy_or_marked_machine_keeps_its_preset() {
    // A job waits.
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
    let (s, id) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    waiting_job(&s, &id);
    h.run_plan();
    every_way_is_shut(&mut h, dir.path(), &id, PRESET_BUSY);
    // Marks.
    for (reset, eject) in [(true, None), (false, Some(EjectReason::EndNotSeen))] {
        let dir = tempfile::tempdir().unwrap();
        copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
        let (s, id) = cameo(&dir);
        mark(&s, dir.path(), &id, reset, eject);
        let mut h = window(&dir, &s, WIDE);
        every_way_is_shut(&mut h, dir.path(), &id, PRESET_MARKED);
    }
}

#[test]
fn a_running_job_keeps_its_machines_preset() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
    let found = vec![plotter(Some("SER1"), "usb-1")];
    let (s, ids, bus) = rig(&dir, &[(CAMEO, NAME, "SER1")], found);
    let (inside_tx, inside_rx) = std::sync::mpsc::channel::<()>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let held = Mutex::new(Some((inside_tx, go_rx)));
    bus.on_write("usb-1", move |bytes| {
        if bytes != [0x1b, 0x05]
            && let Some((inside, go)) = held.lock().unwrap().take()
        {
            inside.send(()).unwrap();
            let _ = go.recv();
        }
    });
    let mut h = window(&dir, &s, WIDE);
    let id = waiting_job(&s, &ids[0]);
    runner(&s).start(id, Origin::User, false).unwrap();
    inside_rx.recv().unwrap();
    h.run_plan();
    every_way_is_shut(&mut h, dir.path(), &ids[0], PRESET_BUSY);
    go_tx.send(()).unwrap();
    runner(&s).wait_finished(id).unwrap();
}

/// Another FlatCraft sends to the machine: its mark is that job's own, so
/// the list says that a job runs, and it notices when that job is over.
#[test]
fn a_job_of_another_flatcraft_keeps_the_preset() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
    let (s, id) = cameo(&dir);
    mark(&s, dir.path(), &id, true, None);
    let path = flatcraft_engine::locks::sending_lock_path(dir.path(), &id);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let sending = std::fs::File::create(&path).unwrap();
    sending.lock().unwrap();
    let mut h = window(&dir, &s, WIDE);
    go(&mut h, Workspace::Prepare);
    let held = |h: &mut AppHarness| snap(h).choice.held.clone();
    assert_eq!(held(&mut h), [(id.clone(), PRESET_BUSY)]);
    assert!(!app_mut(&mut h).use_preset(&id, COPY, None));
    assert_eq!(notices(&h, PRESET_BUSY), 1);
    // The window looks for that job now and then (`devices.elsewhere`).
    drop(sending);
    app_mut(&mut h).devices.elsewhere.clear();
    assert_eq!(held(&mut h), [(id, PRESET_MARKED)]);
}

/// A mark another FlatCraft stored after this window read the file: the
/// write sees it, and a copy that was made for it is gone again.
#[test]
fn a_mark_that_comes_late_leaves_no_copy() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    let mut other = Machines::read(dir.path()).unwrap();
    other.mark_needs_reset(dir.path(), &id).unwrap();
    assert!(!s.lock().unwrap().machines.get(&id).unwrap().needs_reset);
    assert!(!change_for(&mut h, &id, 0.6));
    assert_eq!(notices(&h, PRESET_MARKED), 1);
    assert_eq!(preset_of(dir.path(), &id), CAMEO);
    assert!(!preset_file(dir.path(), COPY).exists());
    assert!(!undo_notice(&h));
}

// ---------------------------------------------------------------- Add a machine with it

#[test]
fn add_a_machine_with_it_needs_its_own_plotter() {
    // Nothing plugged in.
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
    let (s, _, _) = rig(&dir, &[(CAMEO, NAME, "SER1")], Vec::new());
    let mut h = window(&dir, &s, WIDE);
    let page = |h: &mut AppHarness| {
        to_tab(h, Tab::Presets);
        click_preset(h, COPY_NAME);
    };
    page(&mut h);
    assert!(dimmed(&h, uses::ADD_WITH));
    assert!(card_says(&mut h, uses::ADD_WITH, uses::PLUG_IN));
    // The plotter that is a machine already.
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
    let (s, _) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    page(&mut h);
    assert!(dimmed(&h, uses::ADD_WITH));
    let why = uses::plugged_in_is(NAME);
    assert!(card_says(&mut h, uses::ADD_WITH, &why));
    // A second one beside it.
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
    let found = vec![
        plotter(Some("SER1"), "usb-1"),
        plotter(Some("SER2"), "usb-2"),
    ];
    let (s, ids, _) = rig(&dir, &[(CAMEO, NAME, "SER1")], found);
    let mut h = window(&dir, &s, WIDE);
    page(&mut h);
    click(&mut h, uses::ADD_WITH);
    let new = stored(dir.path()).pop().unwrap();
    assert_eq!(
        (new.profile_id.as_str(), new.serial.as_deref()),
        (COPY, Some("SER2"))
    );
    assert_eq!(preset_of(dir.path(), &ids[0]), CAMEO, "the first one stays");
    // A preset that writes a file: at once.
    let dir = tempfile::tempdir().unwrap();
    own_preset(
        dir.path(),
        "user-hp",
        "My HPGL",
        "inherits = \"file-output-hpgl\"\n",
    );
    let (s, _) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    to_tab(&mut h, Tab::Presets);
    click_preset(&mut h, "My HPGL");
    assert!(!dimmed(&h, &uses::use_it("File Output")));
    click(&mut h, uses::ADD_WITH);
    let new = stored(dir.path()).pop().unwrap();
    assert_eq!(
        (new.profile_id.as_str(), new.name.as_str()),
        ("user-hp", "My HPGL")
    );
    // A built-in one without a machine says so and offers the same.
    click_preset_page(&mut h, "Cricut Design Space (SVG)");
    assert!(shows(&h, uses::NO_MACHINE));
    assert!(!shows(&h, uses::UNUSED_TITLE));
    click(&mut h, uses::ADD_WITH);
    let new = stored(dir.path()).pop().unwrap();
    assert_eq!(new.profile_id, "cricut-design-space-svg");
}

fn click_preset_page(h: &mut AppHarness, name: &str) {
    to_tab(h, Tab::Presets);
    click_preset(h, name);
}

#[test]
fn a_file_preset_is_offered_to_file_output() {
    let dir = tempfile::tempdir().unwrap();
    own_preset(
        dir.path(),
        "user-hp",
        "My HPGL",
        "inherits = \"file-output-hpgl\"\n",
    );
    let (s, _) = cameo(&dir);
    let file = stored(dir.path())[0].clone();
    let mut h = window(&dir, &s, WIDE);
    click_preset_page(&mut h, "My HPGL");
    assert!(
        h.query_by_label(&uses::use_it(NAME)).is_none(),
        "not a Cameo"
    );
    click(&mut h, &uses::use_it("File Output"));
    // The design changes, the machine keeps its Format and its folder.
    assert_eq!(stored(dir.path())[0], file);
    assert_eq!(plotter_of(&s, active_doc(&s)), "user-hp");
    assert!(shows(&h, uses::DESIGN_USES));
}

/// A copy that was aimed at another plotter fits no machine, and its page
/// does not send anyone to plug something in.
#[test]
fn a_preset_that_left_its_model_says_so() {
    let dir = tempfile::tempdir().unwrap();
    own_preset(
        dir.path(),
        "user-aimed",
        "Aimed",
        "inherits = \"silhouette-cameo-2\"\ntransport = { Usb = { vid = 0x0b4d, pid = 0x1137 } }\n",
    );
    let (s, _) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    click_preset_page(&mut h, "Aimed");
    assert!(shows(&h, uses::UNUSED_TITLE));
    assert!(h.query_by_label(&uses::use_it(NAME)).is_none());
    assert!(dimmed(&h, uses::ADD_WITH));
    assert!(card_says(&mut h, uses::ADD_WITH, uses::NO_MODEL));
    // The machine list stays quiet: no arrow for one preset.
    go(&mut h, Workspace::Prepare);
    assert!(snap(&mut h).choice.presets.is_empty());
}

/// The offer stays short: the picked machine first, three at most.
#[test]
fn at_most_three_machines_are_offered() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
    let four = [
        (CAMEO, "One", "S1"),
        (CAMEO, "Two", "S2"),
        (CAMEO, "Three", "S3"),
        (CAMEO, "Four", "S4"),
    ];
    let (s, _, _) = rig(&dir, &four, Vec::new());
    let mut h = window(&dir, &s, WIDE);
    to_tab(&mut h, Tab::Presets);
    click_machine(&mut h, "Four");
    click_preset(&mut h, COPY_NAME);
    let at = |name: &str| {
        let r = h.query_by_label(&uses::use_it(name))?.rect();
        Some((r.top(), r.left()))
    };
    assert!(at("Four") < at("One") && at("One") < at("Two"));
    assert!(at("Four").is_some() && at("Three").is_none());
}

// ---------------------------------------------------------------- the machine list

#[test]
fn one_preset_is_a_plain_line_and_two_are_a_submenu() {
    // One preset each: nothing new to see.
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    go(&mut h, Workspace::Prepare);
    open_list(&mut h);
    open_presets(&mut h, NAME);
    assert!(h.query_by_label(cut_bar::PRESETS).is_none());
    assert_eq!(description(&h, NAME), "");
    // Two own ones, out of order in the store, beside the built-in one.
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), "user-b", "Bristol board");
    copy_of_the_cameo(dir.path(), "user-a", "Acetate");
    own_preset(
        dir.path(),
        "user-hp",
        "My HPGL",
        "inherits = \"file-output-hpgl\"\n",
    );
    let (s, _) = cameo(&dir);
    common::held::add_machine(&s, "cricut-design-space-svg", "Cricut", None);
    let mut h = window(&dir, &s, WIDE);
    go(&mut h, Workspace::Prepare);
    open_list(&mut h);
    for plain in ["File Output", "Cricut"] {
        open_presets(&mut h, plain);
        assert!(h.query_by_label(cut_bar::PRESETS).is_none(), "{plain}");
    }
    open_presets(&mut h, NAME);
    let top = |name: &str| h.get_by_label(name).rect().top();
    let order = [cut_bar::PRESETS, BUILT_IN_LINE, "Acetate", "Bristol board"];
    assert!(order.windows(2).all(|w| top(w[0]) < top(w[1])));
    assert!(ticked(&h, BUILT_IN_LINE) && !ticked(&h, "Acetate"));
    assert!(h.query_by_label("My HPGL").is_none());
}

/// The machine list and the way back to it, in Prepare and in Layout.
#[test]
fn the_line_picks_the_machine_and_a_preset_changes_it() {
    for w in [Workspace::Prepare, Workspace::Layout] {
        let dir = tempfile::tempdir().unwrap();
        copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
        let (s, id) = cameo(&dir);
        let first = active_doc(&s);
        let job = waiting_job(&s, &id);
        let sent = runner(&s).frozen(job).unwrap();
        runner(&s).cancel(job);
        runner(&s).wait_finished(job);
        run(&s, "document.new", json!({}));
        import_square(&s);
        let second = active_doc(&s);
        let mut h = window(&dir, &s, WIDE);
        go(&mut h, w);
        if w == Workspace::Layout {
            show_job_card(&mut h, &s);
        }
        let file = dir.path().join("machines.toml");
        let before = std::fs::read(&file).unwrap();
        // The line: the machine with the preset it has.
        open_list(&mut h);
        open_presets(&mut h, NAME);
        click(&mut h, NAME);
        assert!(!list_is_open(&h), "{w:?}: a pick closes the list");
        assert_eq!(plotter_of(&s, second), CAMEO);
        assert_eq!(s.lock().unwrap().machine_pick(second), Some(&id));
        assert_eq!(std::fs::read(&file).unwrap(), before);
        // The preset in use only picks.
        open_list(&mut h);
        click(&mut h, "File Output");
        open_list(&mut h);
        open_presets(&mut h, NAME);
        click(&mut h, BUILT_IN_LINE);
        assert_eq!(plotter_of(&s, second), CAMEO);
        assert_eq!(std::fs::read(&file).unwrap(), before);
        assert!(!undo_notice(&h));
        // Another one changes the machine, for every design.
        open_list(&mut h);
        open_presets(&mut h, NAME);
        assert!(card_says(
            &mut h,
            COPY_NAME,
            &cut_bar::pick_card(NAME, COPY_NAME)
        ));
        open_presets(&mut h, NAME);
        let undo = undo_len(&s);
        click(&mut h, COPY_NAME);
        assert!(!list_is_open(&h));
        assert_eq!(preset_of(dir.path(), &id), COPY);
        assert_eq!(plotter_of(&s, second), COPY);
        assert_eq!(undo_len(&s), undo + 1, "{w:?}: one undo step");
        assert_eq!(notices(&h, &uses::now_uses(NAME, COPY_NAME)), 1);
        run(&s, "document.switch", json!({ "doc_id": first }));
        h.run_plan();
        assert_eq!(snap(&mut h).cut_plotter.as_ref().unwrap().id, COPY);
        // The job sent before keeps what it was sent with.
        assert_eq!(runner(&s).frozen(job).unwrap().profile, sent.profile);
        assert_eq!(sent.profile.id, CAMEO);
        // Undo from here takes the design along.
        run(&s, "document.switch", json!({ "doc_id": second }));
        h.run_plan();
        click_undo(&mut h);
        assert_eq!(preset_of(dir.path(), &id), CAMEO);
        assert_eq!(plotter_of(&s, second), CAMEO);
    }
}

fn press(h: &mut AppHarness, key: Key) {
    h.key_press(key);
    h.run_plan();
    h.run_plan();
}

fn focused(h: &AppHarness, name: &str) -> bool {
    h.query_by_role_and_label(Role::Button, name)
        .is_some_and(|n| n.accesskit_node().is_focused())
}

/// Down until the line `name` has the keys.
fn down_to(h: &mut AppHarness, name: &str) {
    for _ in 0..40 {
        if focused(h, name) {
            return;
        }
        press(h, Key::ArrowDown);
    }
    panic!("no way down to {name}");
}

#[test]
fn the_preset_submenu_works_with_keys_and_at_the_edge() {
    for (w, size) in [
        (Workspace::Prepare, SMALL),
        (Workspace::Layout, SMALL),
        (Workspace::Layout, WIDE),
    ] {
        let dir = tempfile::tempdir().unwrap();
        copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
        // More presets than a small window is high, one with a name wider
        // than half of it.
        for i in 0..30 {
            let name = format!("Preset {i:02}");
            copy_of_the_cameo(dir.path(), &format!("user-p{i:02}"), &name);
        }
        let long = "Z the preset for the thick black glitter card from the shop at the corner of the long street";
        copy_of_the_cameo(dir.path(), "user-z", long);
        let (s, id) = cameo(&dir);
        let mut h = window(&dir, &s, size);
        common::cards::long_name(&h.ctx, long);
        go(&mut h, w);
        if w == Workspace::Layout {
            show_job_card(&mut h, &s);
        }
        let undo = undo_len(&s);
        open_list(&mut h);
        down_to(&mut h, NAME);
        assert_eq!(
            description(&h, NAME),
            cut_bar::line_description(NAME),
            "{w:?}"
        );
        press(&mut h, Key::ArrowRight);
        assert!(focused(&h, BUILT_IN_LINE), "{w:?}: right goes in");
        // Every entry can be reached and is in the window when it is.
        let screen = h.ctx.content_rect();
        let names: Vec<String> = [BUILT_IN_LINE.to_string(), COPY_NAME.to_string()]
            .into_iter()
            .chain((0..30).map(|i| format!("Preset {i:02}")))
            .chain([long.to_string()])
            .collect();
        for (i, name) in names.iter().enumerate() {
            if i > 0 {
                press(&mut h, Key::ArrowDown);
            }
            assert!(focused(&h, name), "{w:?}: {name}");
            let r = h.get_by_role_and_label(Role::Button, name).rect();
            assert!(screen.contains_rect(r), "{w:?}: {name} {r:?} {screen:?}");
            let on = h.ctx.layer_id_at(r.center());
            assert_eq!(
                on.map(|l| l.order),
                Some(egui::Order::Foreground),
                "{w:?}: nothing covers {name}"
            );
        }
        // Left goes back to the line, Right in again, Enter picks.
        press(&mut h, Key::ArrowLeft);
        assert!(focused(&h, NAME), "{w:?}: left goes back");
        press(&mut h, Key::ArrowRight);
        press(&mut h, Key::ArrowDown);
        assert!(focused(&h, COPY_NAME), "{w:?}");
        press(&mut h, Key::Enter);
        assert!(!list_is_open(&h), "{w:?}: a pick closes the list");
        assert_eq!(preset_of(dir.path(), &id), COPY, "{w:?}");
        assert_eq!(undo_len(&s), undo + 1, "{w:?}: the keys moved no object");
        // Escape closes the list and changes nothing.
        open_list(&mut h);
        down_to(&mut h, NAME);
        press(&mut h, Key::ArrowRight);
        assert!(focused(&h, BUILT_IN_LINE));
        press(&mut h, Key::Escape);
        assert!(!list_is_open(&h));
        assert_eq!(preset_of(dir.path(), &id), COPY);
        // Enter on the line picks the machine with the preset it has.
        open_list(&mut h);
        click(&mut h, "File Output");
        open_list(&mut h);
        down_to(&mut h, NAME);
        press(&mut h, Key::Enter);
        assert!(!list_is_open(&h));
        assert_eq!(plotter_of(&s, active_doc(&s)), COPY);
    }
}

/// The Job card of Layout: the right panel open, nothing selected.
fn show_job_card(h: &mut AppHarness, s: &SharedSession) {
    common::select_none(s);
    let panels = &mut app_mut(h).ui.prepare.panels;
    panels.set_collapsed(flatcraft::ui::rails::SidePanel::Settings, false);
    h.run_plan();
    h.run_plan();
}

/// Many machines: the list scrolls. A line that is scrolled out of it opens
/// nothing under the pointer, and the keys bring every line into view.
#[test]
fn a_line_scrolled_out_of_the_list_stays_quiet() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
    let names: Vec<(String, String)> = (0..14)
        .map(|i| (format!("Cameo {i:02}"), format!("S{i}")))
        .collect();
    let usb: Vec<(&str, &str, &str)> = names
        .iter()
        .map(|(n, x)| (CAMEO, n.as_str(), x.as_str()))
        .collect();
    let (s, _, _) = rig(&dir, &usb, Vec::new());
    let mut h = window(&dir, &s, SMALL);
    go(&mut h, Workspace::Prepare);
    open_list(&mut h);
    let list = |h: &AppHarness| {
        let head = h.query_all_by_role(Role::Button);
        let line = head
            .filter(|n| {
                n.accesskit_node()
                    .label()
                    .is_some_and(|l| l.starts_with("Cameo "))
            })
            .map(|n| n.rect().center())
            .find_map(|c| {
                h.ctx
                    .layer_id_at(c)
                    .filter(|l| l.order == egui::Order::Foreground)
            });
        let layer = line.expect("a line in the list");
        h.ctx.memory(|m| m.area_rect(layer.id)).expect("the list")
    };
    down_to(&mut h, "Cameo 13");
    let line = h.get_by_role_and_label(Role::Button, "Cameo 13").rect();
    assert!(list(&h).contains_rect(line), "{line:?} in {:?}", list(&h));
    press(&mut h, Key::Escape);
    open_list(&mut h);
    h.get_by_role_and_label(Role::Button, "Cameo 13")
        .scroll_to_me();
    h.run_plan();
    h.run_plan();
    let hidden = h.get_by_role_and_label(Role::Button, "Cameo 00").rect();
    assert!(!list(&h).intersects(hidden), "{hidden:?}");
    h.hover_at(hidden.center());
    h.run_plan();
    h.run_plan();
    assert!(h.query_by_label(cut_bar::PRESETS).is_none());
}

/// The closed combo says one whole thing instead of two halves: the
/// preset alone when its name has the machine's in it, both while both fit,
/// else the machine. Its card and a screen reader always have both.
#[test]
fn the_combo_names_the_preset_that_is_not_built_in() {
    // On the built-in preset: the machine alone.
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    go(&mut h, Workspace::Prepare);
    assert_eq!(combo_value(&h), NAME);
    assert_eq!(combo_text(&h), NAME);
    // Machine, preset, and what stands at 168 and at 112 points. "..." at
    // the end: cut there.
    let cases = [
        (NAME, COPY_NAME, COPY_NAME, "My Sil..."),
        ("C2", "Thick", "C2 \u{b7} Thick", "C2 \u{b7} Thick"),
        ("cameo", "My Cameo", "My Cameo", "My Cameo"),
        // Only whole words count: this names no machine.
        ("A", "Acetate", "A \u{b7} Acetate", "A \u{b7} Acetate"),
        ("Workshop", "Black glitter card", "Workshop", "Workshop"),
        // A comma belongs to no word.
        (
            "Cameo",
            "My Cameo, thick black card",
            "My Cameo...",
            "My Cam...",
        ),
        (
            "The plotter in the old garage",
            "Thick black glitter card",
            "The plotter...",
            "The...",
        ),
    ];
    for (machine, preset, wide, narrow) in cases {
        let dir = tempfile::tempdir().unwrap();
        copy_of_the_cameo(dir.path(), COPY, preset);
        let (s, _, _) = rig(&dir, &[(COPY, machine, "SER1")], Vec::new());
        run(&s, "job.set_plotter", json!({ "id": COPY }));
        let both = format!("{machine} \u{b7} {preset}");
        for (size, w, text) in [
            (WIDE, cut_bar::COMBO_W, wide),
            ([420.0, 600.0], cut_bar::COMBO_NARROW, narrow),
        ] {
            let mut h = window(&dir, &s, size);
            go(&mut h, Workspace::Prepare);
            let rect = h.get_by_role_and_label(Role::ComboBox, "Machine").rect();
            assert!((rect.width() - w).abs() < 1.0, "{rect:?}");
            let shown = combo_text(&h);
            match text.strip_suffix("...") {
                Some(start) => {
                    assert!(shown.starts_with(start), "{shown}, not {text}");
                    assert!(
                        shown.ends_with("...") && !shown.contains('\u{b7}'),
                        "{shown}"
                    );
                }
                None => assert_eq!(shown, text, "at {w}"),
            }
            assert_eq!(combo_value(&h), both, "a screen reader hears both");
            h.hover_at(rect.center());
            h.run_plan();
            h.run_plan();
            assert!(shows(&h, &format!("Now: {both}.")));
        }
    }
}

/// What the closed Machine combo paints, all of it inside the button and
/// not cut by egui.
fn combo_text(h: &AppHarness) -> String {
    let rect = h.get_by_role_and_label(Role::ComboBox, "Machine").rect();
    let mut found = common::painted(h).into_iter().filter_map(|s| match s {
        egui::Shape::Text(t) => {
            let at = t.galley.rect.translate(t.pos.to_vec2());
            rect.contains(at.left_center()).then_some((t, at))
        }
        _ => None,
    });
    let (t, at) = found.next().expect("a text in the combo");
    assert!(rect.contains_rect(at), "{at:?} in {rect:?}");
    assert!(!t.galley.elided, "egui had to cut {}", t.galley.text());
    t.galley.text().to_string()
}

/// Where a machine saves stays in its card.
#[test]
fn the_card_of_a_machine_names_its_preset() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = cameo(&dir);
    s.lock().unwrap().machines.list[0].save_to = Some(SaveTo::Ask);
    let mut h = window(&dir, &s, WIDE);
    go(&mut h, Workspace::Prepare);
    open_list(&mut h);
    assert!(card_says(
        &mut h,
        NAME,
        "Your machine Silhouette Cameo 2. Pick it and this job goes there. It uses the plotter preset Silhouette Cameo 2."
    ));
    assert!(card_says(
        &mut h,
        "File Output",
        "Pick it and this job goes there. It uses the plotter preset File Output (GPGL Cameo 2). It asks where to save at every send."
    ));
}

// ---------------------------------------------------------------- every open design keeps its machine

/// Shows design `doc`: the machine its job goes to, and the preset it is
/// planned with.
fn goes_to(h: &mut AppHarness, s: &SharedSession, doc: u64) -> (String, String) {
    run(s, "document.switch", json!({ "doc_id": doc }));
    h.run_plan();
    h.run_plan();
    let x = snap(h);
    (
        x.choice
            .machine
            .as_ref()
            .map(|m| m.name.clone())
            .unwrap_or_default(),
        x.cut_plotter
            .as_ref()
            .map(|p| p.id.clone())
            .unwrap_or_default(),
    )
}

/// A new design with a square on the preset `preset`.
fn new_design(s: &SharedSession, preset: &str) -> u64 {
    run(s, "document.new", json!({}));
    run(s, "job.set_plotter", json!({ "id": preset }));
    import_square(s);
    active_doc(s)
}

fn pair(machine: &str, preset: &str) -> (String, String) {
    (machine.to_string(), preset.to_string())
}

/// Garage is on the copy and a design goes there without a pick. Kitchen
/// gets the copy too, and goes back: nobody's knife moves elsewhere.
#[test]
fn a_design_never_moves_to_the_machine_that_changed() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
    let two = [(CAMEO, "Kitchen", "SER1"), (COPY, "Garage", "SER2")];
    let (s, ids, _) = rig(&dir, &two, Vec::new());
    let kitchen = active_doc(&s);
    let garage = new_design(&s, COPY);
    let mut h = window(&dir, &s, WIDE);
    assert_eq!(goes_to(&mut h, &s, garage), pair("Garage", COPY));
    assert_eq!(goes_to(&mut h, &s, kitchen), pair("Kitchen", CAMEO));
    go(&mut h, Workspace::Prepare);
    open_list(&mut h);
    open_presets(&mut h, "Kitchen");
    click(&mut h, COPY_NAME);
    assert_eq!(preset_of(dir.path(), &ids[0]), COPY);
    assert_eq!(goes_to(&mut h, &s, garage), pair("Garage", COPY));
    assert_eq!(goes_to(&mut h, &s, kitchen), pair("Kitchen", COPY));
    click_undo(&mut h);
    assert_eq!(goes_to(&mut h, &s, garage), pair("Garage", COPY));
    assert_eq!(goes_to(&mut h, &s, kitchen), pair("Kitchen", CAMEO));
    // The other way round: Garage takes the preset of Kitchen's design.
    assert!(app_mut(&mut h).use_preset(&ids[1], CAMEO, None));
    assert_eq!(goes_to(&mut h, &s, kitchen), pair("Kitchen", CAMEO));
    assert_eq!(goes_to(&mut h, &s, garage), pair("Garage", CAMEO));
}

/// A machine that is added, and a job on another machine, which makes that
/// one the last used: both would win for a design without a pick.
#[test]
fn a_new_machine_and_a_job_elsewhere_take_no_design() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
    let (s, ids, _) = rig(&dir, &[(COPY, "Garage", "SER2")], Vec::new());
    run(&s, "job.set_plotter", json!({ "id": CAMEO }));
    let doc = active_doc(&s);
    let mut h = window(&dir, &s, WIDE);
    assert_eq!(goes_to(&mut h, &s, doc), pair("Garage", COPY));
    app_mut(&mut h).add_usb_plotter(CAMEO, Some("SER3".into()), CAMEO);
    h.run_plan();
    assert_eq!(goes_to(&mut h, &s, doc), pair("Garage", COPY));
    // A second FlatCraft gives the new one Garage's preset and cuts on it.
    let new = stored(dir.path()).pop().unwrap().id;
    let mine = new_design(&s, COPY);
    assert_eq!(goes_to(&mut h, &s, mine), pair("Garage", COPY));
    {
        let mut g = s.lock().unwrap();
        let (fresh, written) = Machines::update(dir.path(), &g.machines.clone(), |m| {
            m.put_profile(&new, COPY);
            let m = m.list.iter_mut().find(|m| m.id == new).unwrap();
            m.remembered.last_used = Some("2026-12-23T10:00:00Z".into());
        });
        written.unwrap();
        g.machines = fresh;
    }
    h.run_plan();
    assert_eq!(goes_to(&mut h, &s, mine), pair("Garage", COPY));
    assert_eq!(goes_to(&mut h, &s, doc), pair("Garage", COPY));
    // The person's own pick counts, as before.
    go(&mut h, Workspace::Prepare);
    open_list(&mut h);
    let name = stored(dir.path()).pop().unwrap().name;
    click(&mut h, &name);
    assert_eq!(goes_to(&mut h, &s, doc), pair(&name, COPY));
    assert_ne!(ids[0], new);
}

/// The machine of a design is gone, or its preset is: the design has to go
/// elsewhere, and the person is told.
#[test]
fn a_design_that_must_go_elsewhere_says_so() {
    for removed in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
        let two = [(CAMEO, "Kitchen", "SER1"), (COPY, "Garage", "SER2")];
        let (s, ids, _) = rig(&dir, &two, Vec::new());
        let doc = active_doc(&s);
        let mut h = window(&dir, &s, WIDE);
        assert_eq!(goes_to(&mut h, &s, doc), pair("Kitchen", CAMEO));
        let text = "Untitled 1 goes to Garage now. It cannot go to Kitchen any more.";
        {
            let mut g = s.lock().unwrap();
            let (fresh, _) = Machines::update(dir.path(), &g.machines.clone(), |m| {
                if removed {
                    m.remove(&ids[0]);
                } else {
                    m.put_profile(&ids[0], "gone");
                }
            });
            g.machines = fresh;
        }
        h.run_plan();
        assert_eq!(goes_to(&mut h, &s, doc).0, "Garage", "{removed}");
        assert_eq!(notices(&h, text), 1, "removed: {removed}");
    }
}

/// Many designs, one machine gone: one notice. A new design nobody touched
/// is not counted.
#[test]
fn many_designs_that_must_go_elsewhere_give_one_notice() {
    let dir = tempfile::tempdir().unwrap();
    let two = [(CAMEO, "Kitchen", "SER1"), (CAMEO, "Garage", "SER2")];
    let (s, ids, _) = rig(&dir, &two, Vec::new());
    for _ in 0..5 {
        new_design(&s, CAMEO);
    }
    s.lock()
        .unwrap()
        .update_prefs(|p| p.default_plotter = CAMEO.into())
        .unwrap();
    run(&s, "document.new", json!({}));
    assert!(s.lock().unwrap().doc().is_pristine());
    let mut h = window(&dir, &s, WIDE);
    app_mut(&mut h).remove_machine(&ids[0], None);
    h.run_plan();
    h.run_plan();
    let all: Vec<&str> = app(&h).ui.toasts.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(
        all,
        ["6 designs go to Garage now. They cannot go to Kitchen any more."]
    );
    // Only the untouched one left: nothing to say.
    let dir = tempfile::tempdir().unwrap();
    let (s, ids, _) = rig(&dir, &two, Vec::new());
    let first = active_doc(&s);
    s.lock()
        .unwrap()
        .update_prefs(|p| p.default_plotter = CAMEO.into())
        .unwrap();
    run(&s, "document.new", json!({}));
    let close = json!({ "doc_id": first, "discard_changes": true });
    run(&s, "document.close", close);
    let mut h = window(&dir, &s, WIDE);
    app_mut(&mut h).remove_machine(&ids[0], None);
    h.run_plan();
    h.run_plan();
    assert!(app(&h).ui.toasts.is_empty());
}

/// Designs that part ways get one notice for each new machine.
#[test]
fn designs_that_part_ways_get_a_notice_each() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
    copy_of_the_cameo(dir.path(), "user-b", "Thick card");
    let three = [
        (CAMEO, "Kitchen", "SER1"),
        (COPY, "Garage", "SER2"),
        ("user-b", "Attic", "SER3"),
    ];
    let (s, ids, _) = rig(&dir, &three, Vec::new());
    let first = active_doc(&s);
    run(&s, "job.set_plotter", json!({ "id": COPY }));
    let second = new_design(&s, "user-b");
    let mut h = window(&dir, &s, WIDE);
    for doc in [first, second] {
        s.lock().unwrap().pick_machine(doc, Some(ids[0].clone()));
    }
    h.run_plan();
    app_mut(&mut h).remove_machine(&ids[0], None);
    h.run_plan();
    h.run_plan();
    for text in [
        "Untitled 1 goes to Garage now. It cannot go to Kitchen any more.",
        "Untitled 2 goes to Attic now. It cannot go to Kitchen any more.",
    ] {
        assert_eq!(notices(&h, text), 1, "{text}");
    }
}

/// Garage goes too: the notice that the design goes there is no longer true,
/// and only the new one stays.
#[test]
fn an_old_notice_of_where_a_design_goes_leaves_for_the_new_one() {
    let dir = tempfile::tempdir().unwrap();
    let three = [
        (CAMEO, "Kitchen", "SER1"),
        (CAMEO, "Garage", "SER2"),
        (CAMEO, "Shed", "SER3"),
    ];
    let (s, ids, _) = rig(&dir, &three, Vec::new());
    let doc = active_doc(&s);
    let mut h = window(&dir, &s, WIDE);
    let all = |h: &AppHarness| -> Vec<String> {
        let toasts = app(h).ui.toasts.iter();
        toasts.map(|t| t.text.clone()).collect()
    };
    app_mut(&mut h).remove_machine(&ids[0], None);
    h.run_plan();
    let first = goes_to(&mut h, &s, doc).0;
    assert_eq!(all(&h).len(), 1, "{:?}", all(&h));
    let (gone, stays) = match first.as_str() {
        "Garage" => (&ids[1], "Shed"),
        _ => (&ids[2], "Garage"),
    };
    app_mut(&mut h).remove_machine(gone, None);
    h.run_plan();
    let want = format!("Untitled 1 goes to {stays} now. It cannot go to {first} any more.");
    assert_eq!(all(&h), [want]);
}

/// The own preset of the machine changes in place and allows less. Cmd+Z
/// brings no force it does not allow, and says so; the notice's Undo and the
/// design's own work in both orders after that.
#[test]
fn undo_beside_a_change_in_place() {
    for notice_first in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
        let (s, ids, _) = rig(&dir, &[(COPY, "Kitchen", "SER1")], Vec::new());
        run(&s, "job.set_plotter", json!({ "id": COPY }));
        let doc = active_doc(&s);
        let mut h = window(&dir, &s, WIDE);
        for force in [19, 5] {
            run(&s, "job.set_overrides", json!({ "force": force }));
            h.run_plan();
        }
        let force = |s: &SharedSession| cut_values(s, doc).1;
        let said = "Kitchen changed.".to_string();
        let less = |p: &mut flatcraft_device::PlotterProfile| p.force_range = [1, 12];
        assert!(app_mut(&mut h).change_preset_of(&ids[0], said, less));
        h.run_plan();
        assert_eq!(preset_of(dir.path(), &ids[0]), COPY, "in place");
        if notice_first {
            click_undo(&mut h);
            run(&s, "edit.undo", json!({}));
            h.run_plan();
            assert_eq!(force(&s), Some(19), "allowed again");
            continue;
        }
        run(&s, "edit.undo", json!({}));
        h.run_plan();
        assert_eq!(force(&s), None);
        assert!(shows_notice(
            &h,
            "The plotter preset of Kitchen does not allow what you had set."
        ));
        click_undo(&mut h);
        assert_eq!(values(&s, COPY).force_range, [1, 33]);
        run(&s, "edit.redo", json!({}));
        assert_eq!(force(&s), Some(5));
    }
}

/// A pen brings its own values back, as far as the preset allows them, and
/// the notice says so: they are not those of the material.
#[test]
fn undo_says_that_a_pen_draws_with_its_own_values() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
    let (s, ids, _) = rig(&dir, &[(COPY, "Kitchen", "SER1")], Vec::new());
    run(&s, "job.set_plotter", json!({ "id": COPY }));
    let marker = flatcraft_engine::machine_tools::NewTool::Pen {
        name: "Marker".into(),
        speed: 5,
        force: 17,
    };
    let marker = (s.lock().unwrap()).add_tool(&ids[0], marker, None).unwrap();
    run(
        &s,
        "steps.set",
        json!({ "id": 1, "tool": "pen", "tool_id": marker }),
    );
    let doc = active_doc(&s);
    let mut h = window(&dir, &s, WIDE);
    run(&s, "job.set_overrides", json!({ "force": 5 }));
    h.run_plan();
    let less = |p: &mut flatcraft_device::PlotterProfile| p.force_range = [1, 12];
    assert!(app_mut(&mut h).change_preset_of(&ids[0], "Kitchen changed.".into(), less));
    h.run_plan();
    run(&s, "edit.undo", json!({}));
    h.run_plan();
    assert_eq!(cut_values(&s, doc).1, Some(12));
    assert!(
        shows_notice(
            &h,
            "Untitled 1 draws with the force of its pen now, as far as the plotter preset of Kitchen allows."
        ),
        "{:?}",
        app(&h)
            .ui
            .toasts
            .iter()
            .map(|t| &t.text)
            .collect::<Vec<_>>()
    );
}

/// The pick of a design counts, and only a design on the old preset of its
/// machine takes the new one.
#[test]
fn only_the_design_of_the_changed_machine_takes_the_preset() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
    copy_of_the_cameo(dir.path(), "user-b", "Thick card");
    let two = [(CAMEO, "Kitchen", "SER1"), (CAMEO, "Garage", "SER2")];
    let (s, ids, _) = rig(&dir, &two, Vec::new());
    let doc = active_doc(&s);
    let mut h = window(&dir, &s, WIDE);
    s.lock().unwrap().pick_machine(doc, Some(ids[1].clone()));
    h.run_plan();
    assert!(app_mut(&mut h).use_preset(&ids[0], COPY, Some(doc)));
    assert_eq!(plotter_of(&s, doc), CAMEO, "it goes to Garage");
    // On another preset of the model: planned with the machine's anyway.
    run(&s, "job.set_plotter", json!({ "id": "user-b" }));
    h.run_plan();
    assert!(app_mut(&mut h).use_preset(&ids[1], COPY, Some(doc)));
    assert_eq!(plotter_of(&s, doc), "user-b");
    assert_eq!(goes_to(&mut h, &s, doc), pair("Garage", COPY));
}

// ---------------------------------------------------------------- Undo

/// The design gets back what the change took: its mat and the values the
/// new preset does not allow. What the person changed since stays.
#[test]
fn undo_gives_the_design_its_mat_and_values_back() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = cameo(&dir);
    let mats: Vec<String> = {
        let mut g = s.lock().unwrap();
        let mut p = g.profiles.plotter(CAMEO).unwrap();
        let mats = p.media.iter().map(|m| m.id.clone()).collect();
        p.id = COPY.into();
        p.name = COPY_NAME.into();
        p.inherits = Some(CAMEO.into());
        p.media.pop();
        p.speed_range = [1, 5];
        p.force_range = [1, 20];
        g.profiles.save_user_plotter(&p, CAMEO).unwrap();
        mats
    };
    let last = mats.last().unwrap().clone();
    run(&s, "job.set_media", json!({ "id": last }));
    run(&s, "job.set_overrides", json!({ "speed": 8, "force": 30 }));
    let doc = active_doc(&s);
    let job = |s: &SharedSession| {
        let g = s.lock().unwrap();
        let i = g.doc_index(doc).unwrap();
        g.docs[i].document.job.clone()
    };
    let before = job(&s);
    let mut h = window(&dir, &s, WIDE);
    let undo = undo_len(&s);
    // Another design is active when the person takes it back.
    for elsewhere in [false, true] {
        assert!(app_mut(&mut h).use_preset(&id, COPY, Some(doc)));
        h.run_plan();
        assert_ne!(job(&s).media_id, last);
        assert_eq!(job(&s).steps[0].speed, None);
        let other = elsewhere.then(|| new_design(&s, CAMEO));
        h.run_plan();
        click_undo(&mut h);
        assert_eq!(preset_of(dir.path(), &id), CAMEO);
        assert_eq!(job(&s), before, "elsewhere: {elsewhere}");
        if let Some(other) = other {
            assert_eq!(plotter_of(&s, other), CAMEO);
            run(&s, "document.switch", json!({ "doc_id": doc }));
            h.run_plan();
        }
    }
    assert_eq!(undo_len(&s), undo + 4, "one undo step each way");
    // The person picked another mat and a speed meanwhile.
    assert!(app_mut(&mut h).use_preset(&id, COPY, Some(doc)));
    h.run_plan();
    run(&s, "job.set_media", json!({ "id": mats[1] }));
    run(&s, "job.set_overrides", json!({ "speed": 3 }));
    click_undo(&mut h);
    let now = job(&s);
    assert_eq!(now.plotter_id, CAMEO);
    assert_eq!(now.media_id, mats[1]);
    assert_eq!(now.steps[0].speed, Some(3));
    assert_eq!(now.steps[0].force, Some(30));
}

/// A force, speed or number of passes comes back only while everything it
/// was chosen for is still there: the material, the tool and the blade of
/// its step, in every moment since, and no other value was set.
#[test]
fn undo_puts_no_value_on_something_else() {
    type Change = fn(&SharedSession, &Path, &MachineId);
    let changes: [(&str, bool, Change); 11] = [
        ("nothing", true, |_, _, _| {}),
        ("the note", true, |s, _, _| {
            run(s, "steps.set", json!({ "id": 2, "note": "Slowly." }));
        }),
        ("moved to the front", true, |s, _, _| {
            run(s, "steps.move", json!({ "id": 2, "index": 0 }));
        }),
        ("the material", false, |s, _, _| {
            let vinyl = json!({ "id": "cardstock-light", "step": 2 });
            run(s, "job.set_material", vinyl);
        }),
        ("the material and back", false, |s, _, _| {
            for id in ["cardstock-light", "copy-paper"] {
                run(s, "job.set_material", json!({ "id": id, "step": 2 }));
            }
        }),
        ("the tool", false, |s, _, _| {
            run(s, "steps.set", json!({ "id": 2, "tool": "pen" }));
        }),
        ("the blade setting", false, |s, _, _| {
            run(s, "steps.set", json!({ "id": 2, "blade_setting": 7 }));
        }),
        ("another blade in the machine", false, |s, dir, id| {
            let mut g = s.lock().unwrap();
            let (fresh, _) = Machines::update(dir, &g.machines.clone(), |m| {
                let m = m.list.iter_mut().find(|m| &m.id == id).unwrap();
                common::blade_in(m, "another");
            });
            g.machines = fresh;
        }),
        ("a new blade in the machine", true, |s, _, id| {
            s.lock().unwrap().mark_new_blade(id, None).unwrap();
        }),
        ("set by hand and cleared again", false, |s, _, _| {
            for v in [json!(12), json!(null)] {
                run(s, "job.set_overrides", json!({ "force": v, "step": 2 }));
            }
        }),
        ("another step with its number", false, |s, _, _| {
            run(s, "steps.remove", json!({ "id": 2, "objects": "move" }));
            run(s, "steps.add", json!({}));
        }),
    ];
    for (what, back, change) in changes {
        let dir = tempfile::tempdir().unwrap();
        let (s, id) = cameo(&dir);
        {
            let mut g = s.lock().unwrap();
            let mut p = g.profiles.plotter(CAMEO).unwrap();
            p.id = COPY.into();
            p.name = COPY_NAME.into();
            p.inherits = Some(CAMEO.into());
            p.force_range = [1, 20];
            g.profiles.save_user_plotter(&p, CAMEO).unwrap();
        }
        run(&s, "job.set_material", json!({ "id": "copy-paper" }));
        run(&s, "steps.add", json!({}));
        run(&s, "job.set_overrides", json!({ "force": 33, "step": 2 }));
        let doc = active_doc(&s);
        let force = |s: &SharedSession| {
            let g = s.lock().unwrap();
            let i = g.doc_index(doc).unwrap();
            let steps = g.docs[i].document.job.steps.clone();
            assert!(steps.iter().all(|x| x.id.0 == 2 || x.force.is_none()));
            steps.iter().find(|x| x.id.0 == 2).map(|x| x.force)
        };
        assert_eq!(force(&s), Some(Some(33)));
        let mut h = window(&dir, &s, WIDE);
        assert!(app_mut(&mut h).use_preset(&id, COPY, Some(doc)));
        h.run_plan();
        assert_eq!(force(&s), Some(None), "{what}");
        change(&s, dir.path(), &id);
        h.run_plan();
        // A pen gets a force of its own, which stays.
        let left = force(&s).expect("the step");
        click_undo(&mut h);
        assert_eq!(plotter_of(&s, doc), CAMEO, "{what}");
        let want = if back { Some(33) } else { left };
        assert_eq!(force(&s), Some(want), "{what}");
    }
}

/// A preset picked for a machine the design was not on: Undo takes the
/// design back to where it was.
#[test]
fn undo_takes_the_design_back_to_its_old_machine() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
    let two = [(CAMEO, "Kitchen", "SER1"), (COPY, "Garage", "SER2")];
    let (s, _, _) = rig(&dir, &two, Vec::new());
    let doc = active_doc(&s);
    let mut h = window(&dir, &s, WIDE);
    go(&mut h, Workspace::Prepare);
    for start in ["File Output", "Garage"] {
        open_list(&mut h);
        click(&mut h, start);
        let before = (goes_to(&mut h, &s, doc), plotter_of(&s, doc));
        assert_eq!(before.0.0, start);
        open_list(&mut h);
        open_presets(&mut h, "Kitchen");
        click(&mut h, COPY_NAME);
        assert_eq!(goes_to(&mut h, &s, doc), pair("Kitchen", COPY));
        click_undo(&mut h);
        let after = (goes_to(&mut h, &s, doc), plotter_of(&s, doc));
        assert_eq!(after, before);
    }
    // A design the person sent elsewhere since stays there.
    open_list(&mut h);
    open_presets(&mut h, "Kitchen");
    click(&mut h, COPY_NAME);
    open_list(&mut h);
    click(&mut h, "File Output");
    let there = goes_to(&mut h, &s, doc);
    click_undo(&mut h);
    assert_eq!(goes_to(&mut h, &s, doc), there);
}

#[test]
fn undo_to_a_deleted_preset_says_so() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
    copy_of_the_cameo(dir.path(), "user-b", "Thick card");
    let (s, ids, _) = rig(&dir, &[(COPY, NAME, "SER1")], Vec::new());
    let mut h = window(&dir, &s, WIDE);
    assert!(app_mut(&mut h).use_preset(&ids[0], "user-b", None));
    s.lock()
        .unwrap()
        .profiles
        .delete_user_plotter(COPY)
        .unwrap();
    h.run_plan();
    click_undo(&mut h);
    let text =
        "My Silhouette Cameo 2 is not there any more, so Silhouette Cameo 2 stays with Thick card.";
    assert_eq!(notices(&h, text), 1);
    assert!(!undo_notice(&h));
    assert_eq!(preset_of(dir.path(), &ids[0]), "user-b");
}

/// A change for File Output, then another Format: the older notice would
/// take the later choice back.
#[test]
fn a_later_format_takes_the_older_notice_away() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _, _) = rig(&dir, &[], Vec::new());
    let mut h = window(&dir, &s, WIDE);
    let file = stored(dir.path())[0].id.clone();
    assert!(change_for(&mut h, &file, 0.6));
    assert!(undo_notice(&h));
    to_tab(&mut h, Tab::Machine);
    h.get_by_role_and_label(Role::ComboBox, "Format").click();
    h.run_plan();
    let hpgl = "File Output (HPGL)";
    let last = |h: &AppHarness| {
        let all = h.query_all_by_role_and_label(Role::Button, hpgl);
        all.last().unwrap().rect().center()
    };
    let at = last(&h);
    common::click_at(&mut h, at);
    h.run_plan();
    assert_eq!(preset_of(dir.path(), &file), "file-output-hpgl");
    assert!(!undo_notice(&h));
}

#[test]
fn remove_takes_the_notice_with_it() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
    let (s, id) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    assert!(app_mut(&mut h).use_preset(&id, COPY, None));
    assert!(undo_notice(&h));
    app_mut(&mut h).remove_machine(&id, None);
    assert!(stored(dir.path()).iter().all(|m| m.id != id));
    assert!(!undo_notice(&h));
}

// ---------------------------------------------------------------- File Output

/// Two own file presets, two designs, one File Output: every screen names
/// the preset the file is written with.
#[test]
fn file_output_names_the_preset_of_the_design() {
    let dir = tempfile::tempdir().unwrap();
    for (id, name) in [("user-a", "Mine A"), ("user-b", "Mine B")] {
        own_preset(dir.path(), id, name, "inherits = \"file-output-hpgl\"\n");
    }
    let (s, _, _) = rig(&dir, &[], Vec::new());
    let seed = flatcraft_engine::machines::SEED_PROFILE;
    let first = active_doc(&s);
    let third = new_design(&s, seed);
    run(&s, "document.switch", json!({ "doc_id": first }));
    let mut h = window(&dir, &s, WIDE);
    let page = |h: &mut AppHarness, name: &str| {
        to_tab(h, Tab::Presets);
        click_preset(h, name);
    };
    page(&mut h, "Mine A");
    let use_it = uses::use_it("File Output");
    let card =
        "This design writes its file with Mine A from now on. Your other designs keep theirs.";
    assert!(card_says(&mut h, &use_it, card));
    click(&mut h, &use_it);
    assert!(shows(&h, "This design writes its file with this preset."));
    assert!(!shows(&h, uses::UNUSED_TITLE));
    let second = new_design(&s, seed);
    h.run_plan();
    page(&mut h, "Mine B");
    click(&mut h, &use_it);
    let text = "This design writes its file with Mine B now.";
    assert_eq!(notices(&h, text), 1);
    for (doc, preset, name) in [
        (first, "user-a", "File Output \u{b7} Mine A"),
        (second, "user-b", "File Output \u{b7} Mine B"),
        (third, seed, "File Output"),
    ] {
        assert_eq!(goes_to(&mut h, &s, doc), pair("File Output", preset));
        go(&mut h, Workspace::Prepare);
        assert_eq!(combo_value(&h), name);
    }
    // The list says it too, and a click goes back to the machine's Format.
    assert_eq!(goes_to(&mut h, &s, first).1, "user-a");
    open_list(&mut h);
    let card = "This design writes its file with the plotter preset Mine A.";
    assert!(card_says(&mut h, "File Output", card));
    click(&mut h, "File Output");
    assert_eq!(goes_to(&mut h, &s, first), pair("File Output", seed));
    let job = {
        run(&s, "document.switch", json!({ "doc_id": second }));
        let v = run(&s, "job.send", json!({}));
        JobId(v["job_id"].as_u64().unwrap())
    };
    runner(&s).wait_settled(job);
    assert_eq!(runner(&s).frozen(job).unwrap().profile.id, "user-b");
}

#[test]
fn file_output_takes_only_file_presets() {
    use flatcraft_engine::machine_preset::PRESET_NOT_OFFERED;
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = cameo(&dir);
    let file = stored(dir.path())[0].clone();
    let doc = active_doc(&s);
    let mut h = window(&dir, &s, WIDE);
    assert!(!app_mut(&mut h).use_preset(&file.id, "silhouette-cameo-4", Some(doc)));
    assert_eq!(notices(&h, PRESET_NOT_OFFERED), 1);
    assert_eq!(preset_of(dir.path(), &file.id), file.profile_id);
    assert_eq!(plotter_of(&s, doc), CAMEO);
}

// ---------------------------------------------------------------- copies

/// The values of a preset, without what tells it from its copy.
fn values(s: &SharedSession, id: &str) -> flatcraft_device::PlotterProfile {
    let g = s.lock().unwrap();
    let mut p = g.profiles.plotter(id).unwrap();
    p.id = String::new();
    p.name = String::new();
    p.inherits = None;
    // What the size limits count from, however the file says it.
    p.detail_offset_mm = Some(p.limit_offset_mm());
    p
}

fn parent_of(s: &SharedSession, id: &str) -> Option<String> {
    let g = s.lock().unwrap();
    let all = g.profiles.plotters();
    all.into_iter().find(|p| p.id == id).unwrap().inherits
}

const SHOP: &str = "inherits = \"silhouette-cameo-2\"\nknife_compensation = { Host = { offset_mm = 0.3, pivot_threshold_deg = 0.0 } }\nblade_offset_mm = 0.3\nscale_x = 1.01\nspeed_range = [1, 7]\nnotes = \"For the shop.\"\n";

/// A copy of an own preset has the same values and follows only the
/// built-in one, made for one machine or by Save as.
#[test]
fn a_copy_never_follows_another_own_preset() {
    for save_as in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        own_preset(dir.path(), "user-shop", "Shop", SHOP);
        let two = [
            ("user-shop", "Kitchen", "SER1"),
            ("user-shop", "Garage", "SER2"),
        ];
        let (s, ids, _) = rig(&dir, &two, Vec::new());
        let mut h = window(&dir, &s, WIDE);
        to_tab(&mut h, Tab::Presets);
        if save_as {
            click_preset(&mut h, "Shop");
            ask_save_as(&mut h);
            click(&mut h, "Create");
        } else {
            click_machine(&mut h, "Garage");
            let named = |p: &mut flatcraft_device::PlotterProfile| p.name = "Shop 2".into();
            assert!(app_mut(&mut h).change_preset_of(&ids[1], SAID.into(), named));
            h.run_plan();
            h.run_plan();
        }
        assert_eq!(draft(&h).id, "user-shop-2");
        assert_eq!(parent_of(&s, "user-shop-2").as_deref(), Some(CAMEO));
        assert_eq!(values(&s, "user-shop-2"), values(&s, "user-shop"));
        let before = values(&s, "user-shop-2");
        click_preset(&mut h, "Shop");
        type_into(&mut h, "Scale y", "1.05");
        push(&mut h, "Save");
        assert_eq!(values(&s, "user-shop").scale_y, 1.05);
        assert_eq!(values(&s, "user-shop-2"), before, "save as: {save_as}");
    }
}

/// An own preset that inherits from nothing: its copy is a whole preset too,
/// and it can be changed.
#[test]
fn a_copy_of_a_preset_without_a_parent_is_whole() {
    let dir = tempfile::tempdir().unwrap();
    let whole = {
        let store = flatcraft_device::ProfileStore::system();
        let mut p = store.plotter(CAMEO).unwrap();
        p.id = "user-whole".into();
        p.name = "Whole".into();
        p.scale_x = 1.02;
        toml::to_string_pretty(&p).unwrap()
    };
    let plotters = dir.path().join("profiles/plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(plotters.join("user-whole.toml"), whole).unwrap();
    let (s, _) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    to_tab(&mut h, Tab::Presets);
    click_preset(&mut h, "Whole");
    ask_save_as(&mut h);
    click(&mut h, "Create");
    assert_eq!(draft(&h).id, "user-whole-2");
    assert_eq!(parent_of(&s, "user-whole-2"), None);
    assert_eq!(values(&s, "user-whole-2"), values(&s, "user-whole"));
    type_into(&mut h, "Scale x", "1.03");
    push(&mut h, "Save");
    assert_eq!(values(&s, "user-whole-2").scale_x, 1.03);
    assert_eq!(values(&s, "user-whole").scale_x, 1.02);
    // It loads again from its file.
    s.lock().unwrap().profiles.reload().unwrap();
    assert_eq!(values(&s, "user-whole-2").scale_x, 1.03);
}

/// Copies of copies from before stay as they are: a change of the first one
/// reaches the machine on the second one, so its page says so and a change
/// for one machine makes a copy.
#[test]
fn an_old_chain_counts_the_machines_that_follow() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), "user-shop", "Shop");
    own_preset(
        dir.path(),
        "user-old",
        "Shop 2",
        "inherits = \"user-shop\"\n",
    );
    let two = [
        ("user-shop", "Kitchen", "SER1"),
        ("user-old", "Garage", "SER2"),
    ];
    let (s, ids, _) = rig(&dir, &two, Vec::new());
    let mut h = window(&dir, &s, WIDE);
    to_tab(&mut h, Tab::Presets);
    click_preset(&mut h, "Shop");
    assert!(shows(
        &h,
        "Used by Kitchen and Garage. A change counts for all of them."
    ));
    // Nothing follows the second one.
    click_preset(&mut h, "Shop 2");
    assert!(shows(&h, "Used by Garage."));
    assert!(change_for(&mut h, &ids[1], 0.6));
    assert_eq!(preset_of(dir.path(), &ids[1]), "user-old", "in place");
    assert_eq!(blade_of(&s, "user-old"), 0.6);
    assert!(change_for(&mut h, &ids[0], 0.7));
    assert_eq!(preset_of(dir.path(), &ids[0]), "user-shop-2");
    assert_eq!(preset_of(dir.path(), &ids[1]), "user-old");
    assert_eq!(parent_of(&s, "user-old").as_deref(), Some("user-shop"));
}

/// The first preset of an old chain, with a machine only on the second one:
/// it can still be given to a machine.
#[test]
fn the_first_of_an_old_chain_is_still_offered() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), "user-one", "One");
    own_preset(dir.path(), "user-two", "Two", "inherits = \"user-one\"\n");
    let two = [(CAMEO, "Kitchen", "SER1"), ("user-two", "Garage", "SER2")];
    let (s, ids, _) = rig(&dir, &two, Vec::new());
    let mut h = window(&dir, &s, WIDE);
    to_tab(&mut h, Tab::Presets);
    click_preset(&mut h, "One");
    assert!(shows(&h, "Used by Garage."));
    assert!(!shows(&h, uses::UNUSED_TITLE), "Garage follows it");
    assert!(shows(&h, "No machine uses this preset directly"));
    assert!(shows(
        &h,
        "Garage uses a preset that was made from it. You can pick a machine for this one too."
    ));
    assert_eq!(h.query_all_by_label(uses::ADD_WITH).count(), 1);
    click(&mut h, &uses::use_it("Kitchen"));
    assert_eq!(preset_of(dir.path(), &ids[0]), "user-one");
    assert!(shows(
        &h,
        "Used by Kitchen and Garage. A change counts for all of them."
    ));
    assert!(h.query_by_label(uses::ADD_WITH).is_none());
}

/// A whole preset of 0.3 says its size limits only by its blade offset. A
/// new blade offset leaves them where they were, as for any other preset;
/// for HPGL they follow the blade, as the card says.
#[test]
fn a_whole_preset_keeps_its_size_limits() {
    for (from, keeps) in [(CAMEO, true), ("jinka-xl-pro-721", false)] {
        let dir = tempfile::tempdir().unwrap();
        let (s, _) = cameo(&dir);
        {
            let mut g = s.lock().unwrap();
            let mut p = g.profiles.plotter(from).unwrap();
            p.id = "user-whole".into();
            p.name = "Whole".into();
            p.inherits = None;
            p.detail_offset_mm = None;
            p.blade_offset_mm = 0.25;
            g.profiles.save_whole_plotter(&p).unwrap();
        }
        let whole = |s: &SharedSession| {
            let g = s.lock().unwrap();
            g.profiles.plotter("user-whole").unwrap()
        };
        assert_eq!(whole(&s).limit_offset_mm(), 0.25);
        let mut h = window(&dir, &s, WIDE);
        to_tab(&mut h, Tab::Presets);
        click_preset(&mut h, "Whole");
        for (blade, limit) in [("0.6", 0.25), ("0.4", 0.25)] {
            type_into(&mut h, "Blade offset (mm)", blade);
            push(&mut h, "Save");
            let blade: f64 = blade.parse().unwrap();
            assert_eq!(whole(&s).blade_offset_mm, blade);
            let limit = if keeps { limit } else { blade };
            assert_eq!(whole(&s).limit_offset_mm(), limit, "{from}");
        }
    }
}

/// Undo does not delete a copy an open design uses, and a file that cannot
/// be read keeps its name.
#[test]
fn a_copy_in_a_design_stays_and_a_broken_file_keeps_its_id() {
    let dir = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("profiles/plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(preset_file(dir.path(), COPY), "not toml at all").unwrap();
    let (s, id) = cameo(&dir);
    let mut h = window(&dir, &s, WIDE);
    assert!(change_for(&mut h, &id, 0.6));
    let copy = preset_of(dir.path(), &id);
    assert_eq!(copy, format!("{COPY}-2"));
    let text = std::fs::read_to_string(preset_file(dir.path(), COPY)).unwrap();
    assert_eq!(text, "not toml at all");
    let other = new_design(&s, &copy);
    h.run_plan();
    click_undo(&mut h);
    assert_eq!(preset_of(dir.path(), &id), CAMEO);
    assert_eq!(plotter_of(&s, other), copy);
    assert!(preset_file(dir.path(), &copy).exists());
}

/// A plotter without a serial cannot be told from the machine without one.
#[test]
fn a_plotter_without_a_serial_counts_as_taken() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
    let found = vec![plotter(None, "usb-1")];
    let (s, _, _) = rig(&dir, &[(CAMEO, NAME, "")], found);
    let mut h = window(&dir, &s, WIDE);
    to_tab(&mut h, Tab::Presets);
    click_preset(&mut h, COPY_NAME);
    assert!(dimmed(&h, uses::ADD_WITH));
    assert!(card_says(
        &mut h,
        uses::ADD_WITH,
        &uses::plugged_in_is(NAME)
    ));
}

/// The cards promise only what holds: a project that is opened later may go
/// to another machine of the model.
#[test]
fn the_cards_promise_nothing_for_every_design() {
    let text = "Kitchen works with Mine from now on. Jobs you sent already stay as they are.";
    assert_eq!(uses::use_card("Kitchen", "Mine"), text);
    assert_eq!(cut_bar::pick_card("Kitchen", "Mine"), text);
}

// ---------------------------------------------------------------- the way back

/// The machine the design `doc` goes to, by its name.
fn machine_of(s: &SharedSession, doc: u64) -> String {
    let g = s.lock().unwrap();
    let to = g.destination(doc).unwrap();
    to.machine.map(|m| m.name).unwrap_or_default()
}

/// Cmd+Z after the person picked something of another model: the design goes
/// back to the machine it had, not to another one of the model.
#[test]
fn undo_takes_the_design_back_to_its_machine() {
    for other in ["File Output", "Simulator (Silhouette Cameo 2)"] {
        let dir = tempfile::tempdir().unwrap();
        let two = [(CAMEO, "Kitchen", "SER1"), (CAMEO, "Garage", "SER2")];
        let (s, _, _) = rig(&dir, &two, Vec::new());
        let doc = active_doc(&s);
        let mut h = window(&dir, &s, WIDE);
        go(&mut h, Workspace::Prepare);
        for m in ["Garage", other] {
            open_list(&mut h);
            click(&mut h, m);
        }
        assert_ne!(machine_of(&s, doc), "Garage", "{other}");
        for (cmd, garage) in [
            ("edit.undo", true),
            ("edit.redo", false),
            ("edit.undo", true),
        ] {
            run(&s, cmd, json!({}));
            h.run_plan();
            assert_eq!(machine_of(&s, doc) == "Garage", garage, "{other}: {cmd}");
        }
    }
}

/// The design's old machine is removed before the Undo of the notice: it
/// stays on the machine it is on now, never on a third one.
#[test]
fn undo_without_the_old_machine_stays_on_the_new_one() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
    let three = [
        (CAMEO, "Shed", "S0"),
        (CAMEO, "Kitchen", "S1"),
        (CAMEO, "Garage", "S2"),
    ];
    let (s, ids, _) = rig(&dir, &three, Vec::new());
    let doc = active_doc(&s);
    let mut h = window(&dir, &s, WIDE);
    go(&mut h, Workspace::Prepare);
    open_list(&mut h);
    click(&mut h, "Garage");
    open_list(&mut h);
    open_presets(&mut h, "Kitchen");
    click(&mut h, COPY_NAME);
    assert_eq!(machine_of(&s, doc), "Kitchen");
    app_mut(&mut h).remove_machine(&ids[2], None);
    h.run_plan();
    click_undo(&mut h);
    assert_eq!(machine_of(&s, doc), "Kitchen");
    assert_eq!(preset_of(dir.path(), &ids[1]), CAMEO);
}

/// Cmd+Z brings a force back only for the machine and the blade it was set
/// for; else the material's own holds.
#[test]
fn undo_brings_no_force_back_for_another_blade() {
    type Meanwhile = fn(&mut AppHarness, &SharedSession, &MachineId);
    let cases: [(&str, Meanwhile, bool); 4] = [
        ("nothing", |_, _, _| {}, true),
        ("another blade", |_, s, id| put_blade(s, id, false), false),
        ("a new blade", |_, s, id| put_blade(s, id, true), true),
        (
            "removed",
            |h, _, id| {
                app_mut(h).remove_machine(id, None);
            },
            false,
        ),
    ];
    for (what, meanwhile, back) in cases {
        let dir = tempfile::tempdir().unwrap();
        let two = [(CAMEO, "Kitchen", "SER1"), (CAMEO, "Garage", "SER2")];
        let (s, ids, _) = rig(&dir, &two, Vec::new());
        let doc = active_doc(&s);
        let mut h = window(&dir, &s, WIDE);
        go(&mut h, Workspace::Prepare);
        open_list(&mut h);
        click(&mut h, "Garage");
        run(&s, "job.set_overrides", json!({ "force": 33 }));
        h.run_plan();
        let force = |s: &SharedSession| {
            let g = s.lock().unwrap();
            let i = g.doc_index(doc).unwrap();
            g.docs[i].document.job.steps[0].force
        };
        run(&s, "job.set_plotter", json!({ "id": "jinka-xl-pro-1351" }));
        run(&s, "job.set_overrides", json!({ "force": null }));
        h.run_plan();
        meanwhile(&mut h, &s, &ids[1]);
        h.run_plan();
        for _ in 0..2 {
            run(&s, "edit.undo", json!({}));
        }
        h.run_plan();
        assert_eq!(force(&s), back.then_some(33), "{what}");
        let name = if what == "removed" {
            "Kitchen"
        } else {
            "Garage"
        };
        assert_eq!(machine_of(&s, doc), name, "{what}");
        let said = app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text.contains("that was in Garage"));
        assert_eq!(said, !back, "{what}");
    }
}

/// The same without another preset in between: a force for the blade in
/// Kitchen never comes back on Garage, also when an agent undoes and nobody
/// looked yet, and a notice says so.
#[test]
fn undo_past_a_pick_brings_no_force_along() {
    for garage in [CAMEO, COPY] {
        let dir = tempfile::tempdir().unwrap();
        copy_of_the_cameo(dir.path(), COPY, COPY_NAME);
        let two = [(CAMEO, "Kitchen", "SER1"), (CAMEO, "Garage", "SER2")];
        let (s, ids, _) = rig(&dir, &two, Vec::new());
        put_blade(&s, &ids[1], false);
        let doc = active_doc(&s);
        let mut h = window(&dir, &s, WIDE);
        go(&mut h, Workspace::Prepare);
        open_list(&mut h);
        click(&mut h, "Kitchen");
        for force in [19, 5] {
            run(&s, "job.set_overrides", json!({ "force": force }));
            h.run_plan();
        }
        let pick = Action::PickPreset {
            doc_id: doc,
            machine: ids[1].clone(),
            preset: garage.into(),
        };
        let ctx = h.ctx.clone();
        app_mut(&mut h).apply(&ctx, vec![pick]);
        h.run_plan();
        let force = |s: &SharedSession| s.lock().unwrap().doc().document.job.steps[0].force;
        assert_eq!(force(&s), Some(5));
        for _ in 0..if garage == COPY { 2 } else { 1 } {
            run(&s, "edit.undo", json!({}));
        }
        assert_eq!(force(&s), None, "{garage}: before the window looks");
        h.run_plan();
        assert_eq!(machine_of(&s, doc), "Garage");
        assert_eq!(force(&s), None, "{garage}");
        assert!(shows_notice(&h, "that was in Kitchen"), "{garage}");
    }
}

/// Values that were in use on the machine of now stay beside one that was
/// not: the notice names what the material gives again.
#[test]
fn the_notice_names_the_values_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let two = [(CAMEO, "Kitchen", "SER1"), (CAMEO, "Garage", "SER2")];
    let (s, ids, _) = rig(&dir, &two, Vec::new());
    let doc = active_doc(&s);
    let mut h = window(&dir, &s, WIDE);
    go(&mut h, Workspace::Prepare);
    open_list(&mut h);
    click(&mut h, "Kitchen");
    for v in [json!({ "speed": 4, "force": 19 }), json!({ "force": 5 })] {
        run(&s, "job.set_overrides", v);
        h.run_plan();
    }
    s.lock().unwrap().pick_machine(doc, Some(ids[1].clone()));
    h.run_plan();
    run(&s, "edit.undo", json!({}));
    h.run_plan();
    let step = s.lock().unwrap().doc().document.job.steps[0].clone();
    assert_eq!((step.speed, step.force), (Some(4), None));
    assert!(shows_notice(&h, "cuts with the force of its material now"));
}

fn shows_notice(h: &AppHarness, text: &str) -> bool {
    app(h).ui.toasts.iter().any(|t| t.text.contains(text))
}

/// The design was on Kitchen, went to the Jinka with one of its presets, and
/// Kitchen is gone. The notice's Undo puts the preset of the Jinka back and
/// leaves the design where it is: never on a third machine, never on none.
#[test]
fn the_notices_undo_sends_no_design_to_a_third_machine() {
    const JINKA: &str = "jinka-xl-pro-1351";
    const OWN: &str = "own-jinka";
    for third in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        own_preset(
            dir.path(),
            OWN,
            "Own Jinka",
            "inherits = \"jinka-xl-pro-1351\"\n",
        );
        let mut all = vec![(CAMEO, "Kitchen", "SER1"), (JINKA, "Shed", "SER2")];
        if third {
            all.push((CAMEO, "Garage", "SER3"));
        }
        let (s, ids, _) = rig(&dir, &all, Vec::new());
        let doc = active_doc(&s);
        let mut h = window(&dir, &s, WIDE);
        go(&mut h, Workspace::Prepare);
        open_list(&mut h);
        click(&mut h, "Kitchen");
        run(&s, "job.set_overrides", json!({ "force": 19 }));
        h.run_plan();
        let ctx = h.ctx.clone();
        let pick = Action::PickPreset {
            doc_id: doc,
            machine: ids[1].clone(),
            preset: OWN.into(),
        };
        app_mut(&mut h).apply(&ctx, vec![pick]);
        h.run_plan();
        app_mut(&mut h).remove_machine(&ids[0], None);
        h.run_plan();
        let job = |s: &SharedSession| s.lock().unwrap().doc().document.job.clone();
        let before = job(&s);
        click_undo(&mut h);
        assert!(shows_notice(
            &h,
            "Untitled 1 stays on Shed. Kitchen is gone."
        ));
        assert_eq!(machine_of(&s, doc), "Shed", "{third}");
        assert_eq!(preset_of(dir.path(), &ids[1]), JINKA);
        assert_eq!(job(&s), before, "the design is as it was");
    }
}

/// Puts another blade, or a new one of the same kind, into the machine.
fn put_blade(s: &SharedSession, id: &MachineId, new: bool) {
    let mut g = s.lock().unwrap();
    let dir = g.config_dir.clone();
    let (fresh, _) = Machines::update(&dir, &g.machines.clone(), |all| {
        let m = all.list.iter_mut().find(|m| &m.id == id).unwrap();
        if new {
            let at = Some("2026-12-23T08:00:00Z".into());
            match m.tools.first_mut() {
                Some(blade) => blade.new_blade_at = at,
                None => m.new_blade_at = at,
            }
        } else {
            common::blade_in(m, "silhouette-premium");
        }
    });
    g.machines = fresh;
}

// ---------------------------------------------------------------- narrow presets

/// The Cameo 2 with narrow ranges and without its last mat.
fn narrow(s: &SharedSession, id: &str) {
    let mut g = s.lock().unwrap();
    let mut p = g.profiles.plotter(CAMEO).unwrap();
    (p.id, p.name) = (id.into(), id.into());
    p.inherits = Some(CAMEO.into());
    (p.speed_range, p.force_range, p.passes_range) = ([1, 5], [1, 20], [1, 2]);
    p.media.pop();
    g.profiles.save_user_plotter(&p, CAMEO).unwrap();
}

/// Speed, force, passes and mat of a design.
type Cut = (Option<u8>, Option<u8>, Option<u32>, String);

fn cut_values(s: &SharedSession, doc: u64) -> Cut {
    let g = s.lock().unwrap();
    let j = &g.docs[g.doc_index(doc).unwrap()].document.job;
    let step = &j.steps[0];
    (step.speed, step.force, step.passes, j.media_id.clone())
}

fn notes(s: &SharedSession, n: usize) {
    for i in 0..n {
        run(s, "steps.set", json!({ "id": 1, "note": format!("n{i}") }));
    }
}

/// What an Undo brings back of the speed, the force, the passes and the
/// mat, each by itself, after other things happened to the design.
#[test]
fn undo_brings_back_each_value_by_itself() {
    type Change = fn(&SharedSession);
    // What comes back: the speed, the force, the passes, the mat.
    let cases: [(&str, [bool; 4], Change); 11] = [
        ("nothing", [true; 4], |_| {}),
        ("many notes", [true; 4], |s| notes(s, 90)),
        ("more than Undo remembers", [false; 4], |s| notes(s, 110)),
        ("the material", [false, false, false, true], |s| {
            run(s, "job.set_material", json!({ "id": "cardstock-light" }));
        }),
        ("the material and undo", [true; 4], |s| {
            run(s, "job.set_material", json!({ "id": "cardstock-light" }));
            run(s, "edit.undo", json!({}));
        }),
        ("undo and redo", [true; 4], |s| {
            run(s, "edit.undo", json!({}));
            run(s, "edit.redo", json!({}));
        }),
        ("a speed", [false, true, true, true], |s| {
            run(s, "job.set_overrides", json!({ "speed": 3 }));
        }),
        ("passes, cleared again", [true, true, false, true], |s| {
            run(s, "job.set_overrides", json!({ "passes": 2 }));
            run(s, "job.set_overrides", json!({ "passes": null }));
        }),
        ("speeds, cleared again", [false, true, true, true], |s| {
            for v in [json!(3), json!(4), json!(null)] {
                run(s, "job.set_overrides", json!({ "speed": v }));
            }
        }),
        ("a mat and back", [true, true, true, false], |s| {
            for id in ["mat-12x24", "mat-12x12"] {
                run(s, "job.set_media", json!({ "id": id }));
            }
        }),
        (
            "another preset and material, and back",
            [false, false, false, true],
            |s| {
                run(s, "job.set_plotter", json!({ "id": CAMEO }));
                run(s, "job.set_material", json!({ "id": "cardstock-light" }));
                run(s, "job.set_plotter", json!({ "id": COPY }));
            },
        ),
    ];
    let mut wrong = Vec::new();
    for (what, back, change) in cases {
        let dir = tempfile::tempdir().unwrap();
        let (s, id) = cameo(&dir);
        narrow(&s, COPY);
        run(&s, "job.set_material", json!({ "id": "copy-paper" }));
        run(&s, "job.set_media", json!({ "id": "no-mat" }));
        let high = json!({ "speed": 9, "force": 33, "passes": 3 });
        run(&s, "job.set_overrides", high);
        let doc = active_doc(&s);
        let mut h = window(&dir, &s, WIDE);
        assert!(app_mut(&mut h).use_preset(&id, COPY, Some(doc)));
        h.run_plan();
        change(&s);
        h.run_plan();
        let left = cut_values(&s, doc);
        click_undo(&mut h);
        assert_eq!(plotter_of(&s, doc), CAMEO, "{what}");
        let want = (
            if back[0] { Some(9) } else { left.0 },
            if back[1] { Some(33) } else { left.1 },
            if back[2] { Some(3) } else { left.2 },
            if back[3] { "no-mat".into() } else { left.3 },
        );
        let now = cut_values(&s, doc);
        if now != want {
            wrong.push(format!("{what}: {now:?}, not {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The old preset allows less now than when the machine left it: a force
/// above its range does not come back.
#[test]
fn undo_to_a_narrower_preset_keeps_to_its_ranges() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_the_cameo(dir.path(), "user-old", "Old");
    let found = vec![plotter(Some("SER1"), "usb-1")];
    let (s, ids, _) = rig(&dir, &[("user-old", NAME, "SER1")], found);
    run(&s, "job.set_plotter", json!({ "id": "user-old" }));
    narrow(&s, COPY);
    let high = json!({ "speed": 4, "force": 33, "passes": 3 });
    run(&s, "job.set_overrides", high);
    let doc = active_doc(&s);
    let mut h = window(&dir, &s, WIDE);
    assert!(app_mut(&mut h).use_preset(&ids[0], COPY, Some(doc)));
    h.run_plan();
    narrow(&s, "user-old");
    h.run_plan();
    click_undo(&mut h);
    assert_eq!(plotter_of(&s, doc), "user-old");
    let (speed, force, passes, _) = cut_values(&s, doc);
    assert_eq!((speed, force, passes), (Some(4), None, None));
}

/// Save as with another blade offset in the form: the size limits stay
/// those of the preset it is made from, also of a whole one.
#[test]
fn a_copy_with_another_blade_keeps_the_size_limits() {
    for whole in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let old = "inherits = \"silhouette-cameo-2\"\nblade_offset_mm = 0.3\n";
        if !whole {
            own_preset(dir.path(), "user-x", "Xylo", old);
        }
        let (s, _) = cameo(&dir);
        if whole {
            let mut g = s.lock().unwrap();
            let mut p = g.profiles.plotter(CAMEO).unwrap();
            (p.id, p.name, p.inherits) = ("user-x".into(), "Xylo".into(), None);
            (p.detail_offset_mm, p.blade_offset_mm) = (None, 0.3);
            g.profiles.save_whole_plotter(&p).unwrap();
        }
        let mut h = window(&dir, &s, WIDE);
        to_tab(&mut h, Tab::Presets);
        click_preset(&mut h, "Xylo");
        type_into(&mut h, "Blade offset (mm)", "0.6");
        push(&mut h, "More ways to save");
        push(&mut h, presets::SAVE_AS);
        click(&mut h, "Create");
        let copy = draft(&h).id.clone();
        assert_ne!(copy, "user-x");
        let g = s.lock().unwrap();
        let limit = |id: &str| g.profiles.plotter(id).unwrap().limit_offset_mm();
        assert_eq!(limit("user-x"), 0.3, "whole: {whole}");
        assert_eq!(limit(&copy), 0.3, "whole: {whole}");
        assert_eq!(g.profiles.plotter(&copy).unwrap().blade_offset_mm, 0.6);
    }
}

/// A file preset a design in another tab uses is in use.
#[test]
fn a_file_preset_of_another_design_is_in_use() {
    let dir = tempfile::tempdir().unwrap();
    let body = "inherits = \"file-output-hpgl\"\n";
    own_preset(dir.path(), "user-hp", "My HPGL", body);
    let (s, _) = cameo(&dir);
    let first = active_doc(&s);
    new_design(&s, "user-hp");
    let mut h = window(&dir, &s, WIDE);
    click_preset_page(&mut h, "My HPGL");
    assert!(shows(&h, uses::DESIGN_USES));
    run(&s, "document.switch", json!({ "doc_id": first }));
    h.run_plan();
    assert!(!shows(&h, uses::UNUSED_TITLE));
    assert!(shows(&h, uses::OTHER_DESIGN_USES));
}
