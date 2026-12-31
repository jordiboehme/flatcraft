//! The Machines workspace: your machines on the left, the picked one, the
//! plotter presets and the mats as tabs in the middle, "Add machine" and
//! "Remove" in the bar.

use crate::common;
use common::RunPlan as _;

use std::path::Path;
use std::sync::{Arc, Mutex};

use common::held::{self, run, runner, step_until};
use common::preset_page::{ask_save_as, press, unfold, value};
use common::{AppHarness, app, app_mut, harness, import_square, session};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::devices::{self as usb_ui, Polling};
use flatcraft::ui::machines::Tab;
use flatcraft::ui::manage_machines as manage;
use flatcraft::ui::menu_model::Cmd;
use flatcraft::ui::profiles_window::{self as presets, Leave};
use flatcraft::ui::rails::{self, SidePanel};
use flatcraft::ui::{Action, Workspace, help, machines, machines_panel, settings_window};
use flatcraft_device::PresetInfo;
use flatcraft_device::link::fake::{FakeEvent, FakeFinder};
use flatcraft_device::link::{Finder, Found};
use flatcraft_engine::jobs::state::JobState;
use flatcraft_engine::jobs::usb::NEEDS_RESET;
use flatcraft_engine::machines::{EjectReason, Machine, MachineId, Machines};
use flatcraft_engine::prefs::{Preferences, Theme};
use flatcraft_engine::session::{Origin, Session};
use flatcraft_mcp::SharedSession;
use serde_json::json;

// ---------------------------------------------------------------- helpers

pub(crate) fn go(h: &mut AppHarness, w: Workspace) {
    let ctx = h.ctx.clone();
    app_mut(h).apply(&ctx, vec![Action::SetWorkspace(w)]);
    h.run_plan();
    h.run_plan();
}

fn here(h: &AppHarness) -> bool {
    app(h).ui.workspace == Workspace::Machines
}

fn picked(h: &AppHarness) -> Option<MachineId> {
    app(h).ui.manage.selected.clone()
}

fn stored(dir: &Path) -> Vec<Machine> {
    Machines::read(dir).unwrap().list
}

fn stored_one(dir: &Path, id: &MachineId) -> Machine {
    stored(dir).into_iter().find(|m| &m.id == id).unwrap()
}

fn shows(h: &AppHarness, text: &str) -> bool {
    let text = &flatcraft::ui::groups::full(text);
    h.query_all_by_label_contains(text).next().is_some()
}

fn no_tooltip_delay(h: &AppHarness) {
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
}

/// Types `text` into the name field, over what was there, without Enter.
fn type_name(h: &mut AppHarness, text: &str) {
    h.get_by_role_and_label(Role::TextInput, manage::NAME)
        .click();
    h.run_plan();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_plan();
    h.get_by_role_and_label(Role::TextInput, manage::NAME)
        .type_text(text);
    h.run_plan();
}

/// A Cameo 2 on the fake bus.
fn cameo() -> Found {
    Found {
        port: "usb-1".into(),
        vid: 0x0b4d,
        pid: 0x112b,
        serial: Some("SER1".into()),
        strings: Default::default(),
    }
}

/// A session with File Output and the USB machine "Cameo" of `preset`, on
/// a bus with one Cameo 2.
pub(crate) fn usb(
    dir: &tempfile::TempDir,
    preset: &str,
) -> (SharedSession, Arc<FakeFinder>, MachineId) {
    std::fs::create_dir_all(dir.path().join("output")).unwrap();
    let mut machines = Machines::seeded(Some(dir.path().join("output")));
    let info = PresetInfo {
        id: preset.into(),
        name: "Cameo".into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    };
    let id = machines.add_with_serial(&info, false, Some("SER1".into()));
    machines.save(dir.path()).unwrap();
    let bus = Arc::new(FakeFinder::new(vec![(
        cameo(),
        vec![FakeEvent::status("0"); 4],
    )]));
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
    (Arc::new(Mutex::new(s)), bus, id)
}

/// A window on `s` that polls the fake bus on the frame thread.
pub(crate) fn usb_window(dir: &tempfile::TempDir, s: &SharedSession) -> AppHarness {
    let start = std::time::Instant::now();
    let mut h = common::harness_with(dir, s.clone(), move |a| {
        a.with_clock(move || start)
            .with_device_polling(Polling::Inline)
    });
    no_tooltip_delay(&h);
    h.run_plan();
    h
}

// ---------------------------------------------------------------- tests

#[test]
fn machines_draws_without_a_document_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    go(&mut h, Workspace::Machines);
    h.get_by_label(machines::list::TITLE);
    h.get_by_role_and_label(Role::TextInput, manage::NAME);
    let a = app(&h);
    assert!(a.ui.manage.rect.is_some(), "the main view has its rect");
    assert!(!a.ui.prepare.canvas_rect.is_positive());
    assert!(!a.ui.cut.canvas_rect.is_positive());
    assert!(a.ui.cut.plan.is_none(), "no snapshot, so no plan");
}

/// The View menu, the key, the switcher, "Manage machines..." of the
/// Machines panel and the button in Settings.
#[test]
fn every_way_leads_to_machines() {
    let item = Cmd::parse("flatcraft.workspace.Machines").expect("View > Machines");
    assert_eq!(item, Cmd::Workspace(Workspace::Machines));
    let row = help::SHORTCUTS
        .iter()
        .find(|r| r.key() == Some(egui::Key::Num7) && r.modifiers == egui::Modifiers::COMMAND)
        .expect("a row for Cmd+7");
    assert_eq!((row.what, help::SHOW_MACHINES), ("Show Machines", row.what));
    let key = (row.run.expect("a global key"))(0);
    for action in [item.action(0, &[]).unwrap(), key] {
        assert_eq!(action, Action::SetWorkspace(Workspace::Machines));
        let dir = tempfile::tempdir().unwrap();
        let mut h = harness(&dir, session(&dir), false);
        let ctx = h.ctx.clone();
        app_mut(&mut h).apply(&ctx, vec![action]);
        h.run_plan();
        assert!(here(&h));
    }
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    // The switcher.
    go(&mut h, Workspace::Jobs);
    h.get_by_role_and_label(Role::Button, "Workspace").click();
    h.run_plan();
    h.run_plan();
    h.query_all_by_role_and_label(Role::Button, "Machines")
        .max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .expect("a row in the list")
        .click();
    h.run_plan();
    assert!(here(&h), "from the switcher");
    // The Machines panel's footer.
    go(&mut h, Workspace::Prepare);
    app_mut(&mut h).set_machines_open(true);
    h.run_plan();
    assert_eq!(machines_panel::MANAGE, "Manage machines...");
    h.get_by_role_and_label(Role::Button, machines_panel::MANAGE)
        .click();
    h.run_plan();
    assert!(here(&h), "from the panel");
    // Settings.
    go(&mut h, Workspace::Layout);
    open_settings_machines(&mut h);
    h.get_by_role_and_label(Role::Button, manage::SETTINGS_OPEN)
        .click();
    h.run_plan();
    assert!(here(&h), "from Settings");
}

/// Opens Settings on the page with the Machines row.
fn open_settings_machines(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, "Settings").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Tab, "Jobs").click();
    h.run_plan();
}

#[test]
fn the_pick_starts_on_the_machine_of_the_design() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _bus, cameo) = usb(&dir, "silhouette-cameo-2");
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
    let mut h = usb_window(&dir, &s);
    assert_eq!(picked(&h), None);
    go(&mut h, Workspace::Machines);
    assert_eq!(picked(&h), Some(cameo), "not the first of the list");
    // A pick stays, whatever the design.
    let first = s.lock().unwrap().machines.list[0].id.clone();
    h.get_by_role_and_label(Role::Button, "File Output").click();
    h.run_plan();
    go(&mut h, Workspace::Layout);
    go(&mut h, Workspace::Machines);
    assert_eq!(picked(&h), Some(first.clone()));
    // A design on a preset without a machine: the first one.
    let dir = tempfile::tempdir().unwrap();
    let (s, _bus, _) = usb(&dir, "silhouette-cameo-2");
    run(
        &s,
        "job.set_plotter",
        json!({ "id": "cricut-design-space-svg" }),
    );
    let mut h = usb_window(&dir, &s);
    go(&mut h, Workspace::Machines);
    let first = s.lock().unwrap().machines.list[0].id.clone();
    assert_eq!(picked(&h), Some(first));
}

#[test]
fn machines_without_a_machine_says_how_to_add_one() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    {
        let mut g = s.lock().unwrap();
        g.machines.list.clear();
        g.machines.save(dir.path()).unwrap();
    }
    let mut h = harness(&dir, s, false);
    no_tooltip_delay(&h);
    go(&mut h, Workspace::Machines);
    h.get_by_role_and_label(Role::Button, manage::REMOVE)
        .hover();
    h.run_plan();
    h.run_plan();
    assert!(shows(
        &h,
        "There is no machine to remove. Press Add machine to get one."
    ));
    assert_eq!(
        machines::view::EMPTY,
        "No machines yet. Press Add machine in the toolbar."
    );
    h.get_by_label(machines::view::EMPTY);
    assert!(
        h.query_by_role_and_label(Role::TextInput, manage::NAME)
            .is_none()
    );
    let remove = h.get_by_role_and_label(Role::Button, manage::REMOVE);
    assert!(remove.accesskit_node().is_disabled());
    // Adding one from the bar picks it.
    h.get_by_role_and_label(Role::Button, manage::ADD).click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "File Output (GPGL Cameo 2)")
        .click();
    h.run_plan();
    h.run_plan();
    let all = stored(dir.path());
    assert_eq!(all.len(), 1);
    assert_eq!(picked(&h).as_ref(), Some(&all[0].id));
    assert!(h.query_by_label(machines::view::EMPTY).is_none());
}

#[test]
fn leaving_machines_keeps_a_typed_name() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let first = s.lock().unwrap().machines.list[0].id.clone();
    held::add_machine(&s, "cricut-design-space-svg", "Cricut", None);
    let mut h = harness(&dir, s.clone(), false);
    go(&mut h, Workspace::Machines);
    type_name(&mut h, "Garage");
    go(&mut h, Workspace::Layout);
    assert_eq!(stored_one(dir.path(), &first).name, "Garage");
    assert_eq!(
        s.lock().unwrap().machines.get(&first).unwrap().name,
        "Garage"
    );
    assert!(app(&h).ui.toasts.is_empty(), "nothing to say");
    // A name another machine has: dropped, with a notice.
    go(&mut h, Workspace::Machines);
    type_name(&mut h, "cricut");
    go(&mut h, Workspace::Layout);
    assert_eq!(stored_one(dir.path(), &first).name, "Garage");
    let why = manage::kept_name("Another machine is already called cricut.", "Garage");
    assert!(app(&h).ui.toasts.iter().any(|t| t.text == why), "{why}");
    // Shift+Tab out of the field keeps the name too.
    go(&mut h, Workspace::Machines);
    type_name(&mut h, "Desk");
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
    h.run_plan();
    assert_eq!(stored_one(dir.path(), &first).name, "Desk");
}

#[test]
fn the_way_from_settings_closes_settings() {
    assert_eq!(manage::SETTINGS_OPEN, "Go to Machines");
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    no_tooltip_delay(&h);
    open_settings_machines(&mut h);
    h.get_by_role_and_label(Role::Button, manage::SETTINGS_OPEN)
        .hover();
    h.run_plan();
    h.run_plan();
    assert!(shows(&h, manage::OPEN_HINT), "its card");
    h.get_by_role_and_label(Role::Button, manage::SETTINGS_OPEN)
        .click();
    h.run_plan();
    assert!(here(&h) && !app(&h).ui.show_settings);
    assert!(app(&h).ui.settings.draft.is_none(), "nothing staged stays");
    // With a change that is not stored yet the way is dimmed.
    go(&mut h, Workspace::Layout);
    let before = Preferences::load(dir.path());
    assert_ne!(before.theme, Theme::Light);
    h.get_by_role_and_label(Role::Button, "Settings").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Tab, "Appearance").click();
    h.run_plan();
    h.get_by_label("Theme: Light").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Tab, "Jobs").click();
    h.run_plan();
    let b = h.get_by_role_and_label(Role::Button, manage::SETTINGS_OPEN);
    assert!(b.accesskit_node().is_disabled());
    b.hover();
    h.run_plan();
    h.run_plan();
    assert_eq!(
        settings_window::STORE_FIRST,
        "You changed something here that is not stored yet. Press Apply first, or Cancel to drop it."
    );
    assert!(shows(&h, settings_window::STORE_FIRST), "the card says why");
    h.get_by_role_and_label(Role::Button, manage::SETTINGS_OPEN)
        .click();
    h.run_plan();
    assert!(!here(&h) && app(&h).ui.show_settings);
    assert_eq!(Preferences::load(dir.path()).theme, before.theme);
}

/// Going to Machines asks the bus at once, not at the next poll.
#[test]
fn the_plotters_are_listed_when_machines_opens() {
    let dir = tempfile::tempdir().unwrap();
    let (s, bus, _) = usb(&dir, "silhouette-cameo-2");
    bus.unplug("usb-1");
    let mut h = usb_window(&dir, &s);
    bus.plug_in("usb-1");
    h.run_plan();
    // The clock stands, so no poll is due.
    go(&mut h, Workspace::Machines);
    h.get_by_role_and_label(Role::Button, "Cameo").click();
    h.run_plan();
    assert!(shows(&h, "Connected, never used"));
}

#[test]
fn no_dock_in_machines_and_the_card_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    no_tooltip_delay(&h);
    app_mut(&mut h).set_machines_open(true);
    go(&mut h, Workspace::Machines);
    assert!(app(&h).ui.machines.rect.is_none(), "no dock");
    assert!(app(&h).ui.machines.rail.is_none(), "no rail");
    let why = machines_panel::no_dock(Workspace::Machines).unwrap();
    assert_eq!(
        why,
        "Machines shows every machine in the list on the left, so it has no Machines panel."
    );
    assert_eq!(
        machines_panel::no_dock(Workspace::Journal),
        Some(
            "The Machines panel shows in Home, Layout and Prepare. Go to Machines to see your machines."
        )
    );
    assert_eq!(
        machines_panel::no_dock(Workspace::Jobs),
        Some(machines_panel::NO_DOCK)
    );
    for w in [Workspace::Home, Workspace::Layout, Workspace::Prepare] {
        assert_eq!(machines_panel::no_dock(w), None);
    }
    let n = h.get_by_role_and_label(Role::Button, machines_panel::TITLE);
    assert!(n.accesskit_node().is_disabled());
    n.hover();
    h.run_plan();
    h.run_plan();
    assert!(shows(&h, why));
}

#[test]
fn debug_opens_in_machines() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    go(&mut h, Workspace::Machines);
    h.get_by_role_and_label(Role::Button, "Debug panel").click();
    h.run_plan();
    h.run_plan();
    assert!(app(&h).ui.show_debug);
    assert!(app(&h).ui.debug.window_rect.is_some());
}

#[test]
fn the_machine_tab_shows_the_eject_mark_and_clears_it() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _bus, cameo) = usb(&dir, "silhouette-cameo-2");
    s.lock()
        .unwrap()
        .machines
        .set_marks(
            dir.path(),
            &cameo,
            false,
            Some(EjectReason::CancelledAtPlotter),
        )
        .unwrap();
    let mut h = usb_window(&dir, &s);
    go(&mut h, Workspace::Machines);
    h.get_by_role_and_label(Role::Button, "Cameo").click();
    h.run_plan();
    h.get_by_label(usb_ui::EJECT_TEXT);
    h.get_by_role_and_label(Role::Button, usb_ui::EJECT_BUTTON)
        .click();
    h.run_plan();
    assert_eq!(stored_one(dir.path(), &cameo).eject, None);
    assert!(!s.lock().unwrap().machines.get(&cameo).unwrap().has_mark());
    assert!(h.query_by_label(usb_ui::EJECT_TEXT).is_none());
}

#[test]
fn a_running_job_is_one_click_from_jobs() {
    let mut r = held::held_window();
    let id = held::send(&r.s, &r.machine);
    runner(&r.s).wait_settled(id);
    runner(&r.s).start(id, Origin::User, false).unwrap();
    step_until(
        &mut r.h,
        "it runs",
        |_| matches!(held::job(&r.s, id).state, JobState::Running { progress, .. } if progress > 0.4),
    );
    go(&mut r.h, Workspace::Machines);
    assert_eq!(picked(&r.h).as_ref(), Some(&r.machine));
    // Remove waits for the job, and its card says why.
    let remove = r.h.get_by_role_and_label(Role::Button, manage::REMOVE);
    assert!(remove.accesskit_node().is_disabled());
    r.h.get_by_role_and_label(Role::Button, machines_panel::SHOW_IN_JOBS)
        .click();
    r.h.run_plan();
    assert_eq!(app(&r.h).ui.workspace, Workspace::Jobs);
    let pick = app(&r.h).ui.jobs.picked.clone().expect("a pick");
    assert_eq!(pick.key, flatcraft::ui::jobs::tree::RowKey::Job(id));
    runner(&r.s).stop(id);
}

#[test]
fn a_machine_without_its_preset_keeps_its_reset() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _bus, old) = usb(&dir, "gone-plotter");
    s.lock()
        .unwrap()
        .machines
        .mark_needs_reset(dir.path(), &old)
        .unwrap();
    let mut h = usb_window(&dir, &s);
    go(&mut h, Workspace::Machines);
    h.get_by_role_and_label(Role::Button, "Cameo").click();
    h.run_plan();
    // Its line is there once, with its button.
    assert_eq!(h.query_all_by_label(NEEDS_RESET).count(), 1);
    h.get_by_role_and_label(Role::Button, usb_ui::RESET_BUTTON)
        .click();
    h.run_plan();
    assert!(!stored_one(dir.path(), &old).needs_reset);
    assert!(h.query_by_label(NEEDS_RESET).is_none());
    // The rest still draws, and it can be taken out, asked like any other.
    h.get_by_role_and_label(Role::TextInput, manage::NAME);
    h.get_by_role_and_label(Role::Button, manage::REMOVE)
        .click();
    h.run_plan();
    let ask = manage::remove_title(&stored_one(dir.path(), &old).name);
    common::dialog_button(&h, &ask, manage::REMOVE_CONFIRM).click();
    h.run_plan();
    assert!(stored(dir.path()).iter().all(|m| m.id != old));
}

/// The mark of a job that is being sent is that job's own: it is no reset
/// to ask for. Here another FlatCraft sends (it holds the lock).
#[test]
fn no_mark_shows_while_its_job_is_sent() {
    for preset in ["silhouette-cameo-2", "gone-plotter"] {
        let dir = tempfile::tempdir().unwrap();
        let (s, _bus, id) = usb(&dir, preset);
        s.lock()
            .unwrap()
            .machines
            .mark_needs_reset(dir.path(), &id)
            .unwrap();
        let path = flatcraft_engine::locks::sending_lock_path(dir.path(), &id);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let lock = std::fs::File::create(&path).unwrap();
        lock.lock().unwrap();
        let mut h = usb_window(&dir, &s);
        go(&mut h, Workspace::Machines);
        h.get_by_role_and_label(Role::Button, "Cameo").click();
        h.run_plan();
        assert!(h.query_by_label(NEEDS_RESET).is_none(), "{preset}");
        assert!(h.query_by_label(usb_ui::RESET_BUTTON).is_none(), "{preset}");
        assert!(stored_one(dir.path(), &id).needs_reset, "{preset}: kept");
    }
}

/// The sending lock of machine `id`, held as another FlatCraft does while
/// it sends there.
fn other_flatcraft_sends(dir: &Path, id: &MachineId) -> std::fs::File {
    let path = flatcraft_engine::locks::sending_lock_path(dir, id);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let lock = std::fs::File::create(&path).unwrap();
    lock.lock().unwrap();
    lock
}

/// The marks a plotter can have, each with what the question says of it.
fn marks() -> [(bool, Option<EjectReason>, &'static str); 4] {
    [
        (true, None, manage::REMOVE_RESET),
        (
            true,
            Some(EjectReason::StoppedBeforeHome),
            manage::REMOVE_RESET,
        ),
        (
            false,
            Some(EjectReason::CancelledAtPlotter),
            usb_ui::EJECT_TEXT,
        ),
        (
            false,
            Some(EjectReason::EndNotSeen),
            usb_ui::END_NOT_SEEN_TEXT,
        ),
    ]
}

/// Machines on "Cameo", and Remove pressed.
fn press_remove(h: &mut AppHarness) {
    go(h, Workspace::Machines);
    h.get_by_role_and_label(Role::Button, "Cameo").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, manage::REMOVE)
        .click();
    h.run_plan();
}

/// The plotter may hold half a command, and a machine added again has no
/// mark: FlatCraft never forgets it without a word.
#[test]
fn removing_a_marked_machine_asks_first() {
    let title = manage::remove_title("Cameo");
    for (reset, eject, says) in marks() {
        let dir = tempfile::tempdir().unwrap();
        let (s, _bus, id) = usb(&dir, "silhouette-cameo-2");
        s.lock()
            .unwrap()
            .machines
            .set_marks(dir.path(), &id, reset, eject)
            .unwrap();
        let mut h = usb_window(&dir, &s);
        press_remove(&mut h);
        h.get_by_label(&title);
        for line in [says, manage::REMOVE_FORGETS] {
            common::dialog(&h, &title).get_by_label(line);
        }
        assert!(!shows(&h, "queued job"), "it has none");
        // Enter keeps the machine and its mark.
        h.key_press(egui::Key::Enter);
        h.run_plan();
        assert!(h.query_by_label(&title).is_none());
        let m = stored_one(dir.path(), &id);
        assert_eq!((m.needs_reset, m.eject), (reset, eject));
        press_remove(&mut h);
        common::dialog_button(&h, &title, manage::KEEP_IT).click();
        h.run_plan();
        assert!(stored(dir.path()).iter().any(|m| m.id == id));
        // Only a click on Remove takes it out.
        press_remove(&mut h);
        common::dialog_button(&h, &title, manage::REMOVE_CONFIRM).click();
        h.run_plan();
        assert!(stored(dir.path()).iter().all(|m| m.id != id));
        assert!(h.query_by_label(&title).is_none());
    }
}

/// The session has not read the mark yet (the runner and another FlatCraft
/// save it in the file only), or it comes while the question is open: the
/// file counts, at the moment of the write.
#[test]
fn a_mark_that_comes_late_is_asked_about_too() {
    let title = manage::remove_title("Cameo");
    let mark = |dir: &Path, id: &MachineId, eject: Option<EjectReason>| {
        let mut all = Machines::read(dir).unwrap();
        all.set_marks(dir, id, eject.is_none(), eject).unwrap();
    };
    let dir = tempfile::tempdir().unwrap();
    let (s, _bus, id) = usb(&dir, "silhouette-cameo-2");
    let mut h = usb_window(&dir, &s);
    mark(dir.path(), &id, Some(EjectReason::CancelledAtPlotter));
    press_remove(&mut h);
    h.get_by_label(&title);
    common::dialog(&h, &title).get_by_label(usb_ui::EJECT_TEXT);
    // Another mark while the question is open: asked again.
    mark(dir.path(), &id, None);
    common::dialog_button(&h, &title, manage::REMOVE_CONFIRM).click();
    h.run_plan();
    assert!(stored_one(dir.path(), &id).needs_reset, "it stays");
    common::dialog(&h, &title).get_by_label(manage::REMOVE_RESET);
    // The mark is gone by now: nothing speaks against it.
    let mut all = Machines::read(dir.path()).unwrap();
    all.clear_reset(dir.path(), &id).unwrap();
    common::dialog_button(&h, &title, manage::REMOVE_CONFIRM).click();
    h.run_plan();
    assert!(stored(dir.path()).iter().all(|m| m.id != id));
}

/// While another FlatCraft sends to the machine it stays: Remove is
/// dimmed, and a click from before says why.
#[test]
fn a_machine_another_flatcraft_sends_to_stays() {
    assert_eq!(
        manage::REMOVE_ELSEWHERE,
        "Another FlatCraft window or an agent is sending to this plotter right now. Wait until that job ends, then remove the machine."
    );
    let dir = tempfile::tempdir().unwrap();
    let (s, _bus, id) = usb(&dir, "silhouette-cameo-2");
    s.lock()
        .unwrap()
        .machines
        .mark_needs_reset(dir.path(), &id)
        .unwrap();
    let lock = other_flatcraft_sends(dir.path(), &id);
    let mut h = usb_window(&dir, &s);
    press_remove(&mut h);
    let remove = h.get_by_role_and_label(Role::Button, manage::REMOVE);
    assert!(remove.accesskit_node().is_disabled());
    remove.hover();
    h.run_plan();
    h.run_plan();
    assert!(shows(&h, manage::REMOVE_ELSEWHERE), "its card");
    assert!(app(&h).ui.manage.remove.is_none());
    assert!(stored_one(dir.path(), &id).needs_reset);
    drop(lock);

    // It starts to send after the button was drawn, with no mark yet, or
    // while the question is open.
    for marked in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (s, _bus, id) = usb(&dir, "silhouette-cameo-2");
        if marked {
            let mut g = s.lock().unwrap();
            g.machines.mark_needs_reset(dir.path(), &id).unwrap();
        }
        let mut h = usb_window(&dir, &s);
        let lock = if marked {
            press_remove(&mut h);
            let lock = other_flatcraft_sends(dir.path(), &id);
            let title = manage::remove_title("Cameo");
            common::dialog_button(&h, &title, manage::REMOVE_CONFIRM).click();
            h.run_plan();
            lock
        } else {
            let lock = other_flatcraft_sends(dir.path(), &id);
            press_remove(&mut h);
            lock
        };
        assert_eq!(stored_one(dir.path(), &id).needs_reset, marked);
        let told = |h: &AppHarness| {
            let mut toasts = app(h).ui.toasts.iter();
            toasts.any(|t| t.text == manage::REMOVE_ELSEWHERE)
        };
        assert!(told(&h), "marked: {marked}");
        drop(lock);
    }
}

/// An Eject mark is about the plotter the machine was on: it does not move
/// to another one.
#[test]
fn a_machine_with_an_eject_mark_keeps_its_plotter() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _bus, id) = usb(&dir, "silhouette-cameo-2");
    let mut h = usb_window(&dir, &s);
    let mut all = Machines::read(dir.path()).unwrap();
    all.set_marks(dir.path(), &id, false, Some(EjectReason::EndNotSeen))
        .unwrap();
    app_mut(&mut h).pick_plotter(&id, Some("SER2".into()));
    let m = stored_one(dir.path(), &id);
    assert_eq!(m.serial.as_deref(), Some("SER1"));
    assert_eq!(m.eject, Some(EjectReason::EndNotSeen));
    let mut toasts = app(&h).ui.toasts.iter();
    assert!(toasts.any(|t| t.text == manage::PLOTTER_EJECT));
}

/// The question stands over every place the person goes to: a dialog that
/// is open but not drawn would lock the window.
#[test]
fn the_remove_question_follows_to_every_workspace() {
    let title = manage::remove_title("Cameo");
    for w in [Workspace::Layout, Workspace::Home, Workspace::Jobs] {
        let dir = tempfile::tempdir().unwrap();
        let (s, _bus, id) = usb(&dir, "silhouette-cameo-2");
        s.lock()
            .unwrap()
            .machines
            .mark_needs_reset(dir.path(), &id)
            .unwrap();
        let mut h = usb_window(&dir, &s);
        press_remove(&mut h);
        go(&mut h, w);
        assert_eq!(app(&h).ui.workspace, w);
        h.get_by_label(&title);
        common::dialog_button(&h, &title, manage::KEEP_IT).click();
        h.run_plan();
        assert!(h.query_by_label(&title).is_none(), "{w:?}");
        assert!(!flatcraft::ui::modal_open(app(&h)), "{w:?}");
        assert!(stored_one(dir.path(), &id).needs_reset);
    }
}

/// The rail of the folded list says which machine is picked.
#[test]
fn the_rail_names_the_picked_machine() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    go(&mut h, Workspace::Machines);
    app_mut(&mut h)
        .ui
        .prepare
        .panels
        .set_collapsed(SidePanel::MachineList, true);
    h.run_plan();
    assert!(h.query_by_label(machines::list::TITLE).is_none());
    assert!(shows(&h, "File Output"));
    h.get_by_role_and_label(Role::Button, "Open the machine list. File Output");
    assert_eq!(
        rails::collapse_name(SidePanel::MachineList),
        "Collapse the machine list"
    );
    // The other panels keep their words.
    assert_eq!(
        rails::collapse_name(SidePanel::Objects),
        "Collapse the Objects panel"
    );
}

/// The metres a blade cut are summed from the whole cut log: a frame in
/// which nothing changed does not walk it again.
#[test]
fn an_idle_frame_walks_no_cut_log() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let id = s.lock().unwrap().machines.list[0].id.clone();
    s.lock().unwrap().mark_new_blade(&id, None).unwrap();
    let mut h = harness(&dir, s.clone(), false);
    go(&mut h, Workspace::Machines);
    let walks = app(&h).ui.manage.walks();
    assert!(walks > 0, "read once");
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(app(&h).ui.manage.walks(), walks);
    assert!(shows(&h, "About 0.0 m cut since"));
    // A new cut counts, while Machines shows.
    let job = held::send(&s, &id);
    runner(&s).wait_settled(job);
    step_until(&mut h, "the metres of the new cut", |h| {
        shows(h, "About 0.2 m cut since")
    });
    assert!(app(&h).ui.manage.walks() > walks);
    // A new mark counts from here.
    let walks = app(&h).ui.manage.walks();
    let mark = s.lock().unwrap().machines.get(&id).unwrap().clone();
    step_until(&mut h, "another moment", |_| {
        s.lock().unwrap().mark_new_blade(&id, None).unwrap();
        s.lock().unwrap().machines.get(&id).unwrap().new_blade_at != mark.new_blade_at
    });
    h.run_plan();
    assert!(app(&h).ui.manage.walks() > walks, "summed for the new mark");
}

/// The window closes with nothing to save and no question: a half-typed
/// name counts all the same.
#[test]
fn quitting_keeps_a_typed_name() {
    for by_window in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let first = s.lock().unwrap().machines.list[0].id.clone();
        let mut h = harness(&dir, s, false);
        go(&mut h, Workspace::Machines);
        type_name(&mut h, "Garage");
        if by_window {
            let viewports = &mut h.input_mut().viewports;
            let root = viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
            root.events.push(egui::ViewportEvent::Close);
            h.step();
        } else {
            let ctx = h.ctx.clone();
            app_mut(&mut h).apply(&ctx, vec![Action::Quit]);
        }
        assert_eq!(stored_one(dir.path(), &first).name, "Garage", "{by_window}");
    }
}

/// A taken name, then a click on another machine: one notice.
#[test]
fn a_refused_name_is_said_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    held::add_machine(&s, "cricut-design-space-svg", "Cricut", None);
    let mut h = harness(&dir, s, false);
    go(&mut h, Workspace::Machines);
    type_name(&mut h, "cricut");
    h.get_by_role_and_label(Role::Button, "Cricut").click();
    h.run_plan();
    let texts: Vec<&str> = app(&h).ui.toasts.iter().map(|t| t.text.as_str()).collect();
    let why = manage::kept_name("Another machine is already called cricut.", "File Output");
    assert_eq!(texts, [why.as_str()]);
}

/// Many machines: the picked one is in view on every visit, and a new one
/// at once.
#[test]
fn the_picked_machine_is_in_view() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut last = None;
    for n in 0..30 {
        let name = format!("Cricut {n:02}");
        last = Some(held::add_machine(
            &s,
            "cricut-design-space-svg",
            &name,
            None,
        ));
    }
    let mut h = harness(&dir, s.clone(), false);
    let in_view = |h: &AppHarness, name: &str| {
        let list = h.get_by_label(machines::list::TITLE).rect().bottom();
        let row = h.get_by_role_and_label(Role::Button, name).rect();
        row.top() >= list && row.bottom() <= h.ctx.content_rect().bottom()
    };
    go(&mut h, Workspace::Machines);
    assert!(in_view(&h, "File Output"));
    assert!(
        !in_view(&h, "Cricut 29"),
        "the list is longer than the window"
    );
    go(&mut h, Workspace::Jobs);
    app_mut(&mut h).ui.manage.selected = last;
    go(&mut h, Workspace::Machines);
    assert!(in_view(&h, "Cricut 29"), "on a new visit");
    // The list stays where the person scrolls it.
    h.get_by_role_and_label(Role::Button, "File Output")
        .scroll_to_me();
    h.run_plan();
    h.run_plan();
    assert!(in_view(&h, "File Output") && !in_view(&h, "Cricut 29"));
    // Add, from another tab too: the Machine tab has the name field.
    for (tab, preset) in [
        (Tab::Presets, "Cricut Design Space (SVG)"),
        (Tab::Mats, "Brother ScanNCut (SVG)"),
    ] {
        app_mut(&mut h).ui.manage.tab = tab;
        h.run_plan();
        h.get_by_role_and_label(Role::Button, manage::ADD).click();
        h.run_plan();
        // The menu hangs left of the preset list.
        click_machine(&mut h, preset);
        h.run_plan();
        let id = picked(&h).unwrap();
        let name = stored_one(dir.path(), &id).name;
        assert!(in_view(&h, &name), "{name}");
        assert_eq!(app(&h).ui.manage.tab, Tab::Machine);
        h.get_by_role_and_label(Role::TextInput, manage::NAME);
    }
}

/// The dots in the list and in the main view say the same.
#[test]
fn a_mark_makes_the_dots_amber_without_the_preset_too() {
    for preset in ["silhouette-cameo-2", "gone-plotter"] {
        for (reset, eject, _) in marks() {
            let dir = tempfile::tempdir().unwrap();
            let (s, _bus, id) = usb(&dir, preset);
            s.lock()
                .unwrap()
                .machines
                .set_marks(dir.path(), &id, reset, eject)
                .unwrap();
            let mut h = usb_window(&dir, &s);
            go(&mut h, Workspace::Machines);
            click_machine(&mut h, "Cameo");
            let warn = app(&h).tokens.warn;
            let list = app(&h).ui.manage.rect.unwrap().left();
            let dots: Vec<f32> = common::painted(&h)
                .iter()
                .filter_map(|x| match x {
                    egui::Shape::Circle(c) if c.fill == warn => Some(c.center.x),
                    _ => None,
                })
                .collect();
            let what = format!("{preset} {reset} {eject:?}: {dots:?}");
            assert!(dots.iter().any(|x| *x < list), "in the list, {what}");
            assert!(dots.iter().any(|x| *x > list), "in the view, {what}");
        }
    }
}

/// What the Add menu offers is kept between frames: the Developer switch
/// and a new preset count at once.
#[test]
fn the_add_menu_follows_the_switch_and_new_presets() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    go(&mut h, Workspace::Machines);
    let offers = |h: &mut AppHarness, name: &str| {
        h.get_by_role_and_label(Role::Button, manage::ADD).click();
        h.run_plan();
        let there = h.query_by_role_and_label(Role::Button, name).is_some();
        h.key_press(egui::Key::Escape);
        h.run_plan();
        there
    };
    let test_machine = {
        let g = s.lock().unwrap();
        g.profiles.developer_plotters()[0].name.clone()
    };
    assert!(!offers(&mut h, &test_machine));
    s.lock().unwrap().prefs.developer = true;
    h.run_plan();
    assert!(offers(&mut h, &test_machine));
    s.lock().unwrap().prefs.developer = false;
    h.run_plan();
    assert!(!offers(&mut h, &test_machine));
    assert!(!offers(&mut h, "Mine"));
    {
        let mut g = s.lock().unwrap();
        let mut p = g.profiles.plotter("cricut-design-space-svg").unwrap();
        p.id = MINE.into();
        p.name = "Mine".into();
        g.profiles
            .save_user_plotter(&p, "cricut-design-space-svg")
            .unwrap();
    }
    h.run_plan();
    assert!(offers(&mut h, "Mine"));
}

/// A file that was missing may be there after the next job.
#[test]
fn show_file_looks_again_when_a_job_ends() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let id = s.lock().unwrap().machines.list[0].id.clone();
    let out = dir.path().join("cricut");
    std::fs::create_dir_all(&out).unwrap();
    let other = held::add_machine(&s, "cricut-design-space-svg", "Cricut", Some(out));
    let job = held::send(&s, &id);
    runner(&s).wait_settled(job);
    let file = held::job(&s, job).files[0].clone();
    let bytes = std::fs::read(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    let mut h = harness(&dir, s.clone(), false);
    go(&mut h, Workspace::Machines);
    let label = flatcraft::ui::files::show_in_label();
    let dimmed = |h: &AppHarness| {
        let b = h.get_by_role_and_label(Role::Button, label);
        b.accesskit_node().is_disabled()
    };
    assert!(dimmed(&h), "the file is missing");
    std::fs::write(&file, bytes).unwrap();
    let job = held::send(&s, &other);
    runner(&s).wait_settled(job);
    step_until(&mut h, "the button works", |h| !dimmed(h));
}

// ---------------------------------------------------------------- presets

const CAMEO: &str = "silhouette-cameo-2";
const MINE: &str = "user-mine";

/// Writes the own preset "Mine", a copy of the Cameo 2, and returns its
/// file. Before the session is made.
fn own_preset(dir: &tempfile::TempDir) -> std::path::PathBuf {
    let plotters = dir.path().join("profiles/plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    let file = plotters.join("user-mine.toml");
    let text = "id = \"user-mine\"\nname = \"Mine\"\ninherits = \"silhouette-cameo-2\"\n";
    std::fs::write(&file, text).unwrap();
    file
}

/// Opens a tab, with every group and the whole preset list open.
fn to_tab(h: &mut AppHarness, tab: Tab) {
    unfold(h);
    h.get_by_role_and_label(Role::Tab, tab.name()).click();
    h.run_plan();
    assert_eq!(app(h).ui.manage.tab, tab);
}

/// The id of the preset the tabs show, and its scale x with the edits.
fn draft(h: &AppHarness) -> (String, f64) {
    let d = app(h).ui.profiles.plotter.as_ref().expect("a preset");
    (d.id.clone(), d.edit.scale_x)
}

fn shows_preset(h: &AppHarness, id: &str) -> bool {
    app(h).ui.profiles.plotter.as_ref().map(|d| d.id.as_str()) == Some(id)
}

/// The row of a machine in the list on the left.
fn click_machine(h: &mut AppHarness, name: &str) {
    h.query_all_by_role_and_label(Role::Button, name)
        .min_by(|a, b| a.rect().left().total_cmp(&b.rect().left()))
        .expect("a machine")
        .click();
    h.run_plan();
}

/// A row of the preset list.
fn click_preset(h: &mut AppHarness, name: &str) {
    h.get_by_role_and_label(Role::Button, name).scroll_to_me();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, name).click();
    h.run_plan();
}

fn click_button(h: &mut AppHarness, name: &str) {
    h.get_by_role_and_label(Role::Button, name).click();
    h.run_plan();
}

/// Types into the number field `label` without leaving it.
fn type_number(h: &mut AppHarness, label: &str, text: &str) {
    let label = &value(h, label);
    h.get_by_label(label).scroll_to_me();
    h.run_plan();
    h.get_by_label(label).click();
    h.run_plan();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_plan();
    h.get_by_label(label).type_text(text);
    h.run_plan();
}

/// Types a scale x without leaving the field.
fn type_scale(h: &mut AppHarness, text: &str) {
    type_number(h, "Scale x", text);
}

/// Machines, Presets, on the own preset "Mine" with a changed scale x.
fn changed(h: &mut AppHarness) {
    go(h, Workspace::Machines);
    to_tab(h, Tab::Presets);
    click_preset(h, "Mine");
    type_scale(h, "1.01");
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert_eq!(draft(h), (MINE.to_string(), 1.01));
}

fn asks(h: &AppHarness) -> bool {
    h.query_by_label(&presets::leave_body("Mine")).is_some()
}

#[test]
fn the_tabs_have_names_and_cards() {
    assert_eq!(Tab::ALL.map(Tab::name), ["Machine", "Presets", "Mats"]);
    assert_eq!(
        flatcraft::ui::frame::Toolbar::MachinesBar.group_names(),
        ["Machine", "Presets", "Mats"]
    );
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    no_tooltip_delay(&h);
    go(&mut h, Workspace::Machines);
    assert_eq!(app(&h).ui.manage.tab, Tab::Machine, "the first one");
    for tab in Tab::ALL {
        to_tab(&mut h, tab);
        let n = h.get_by_role_and_label(Role::Tab, tab.name());
        let on = n.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
            || n.accesskit_node().is_selected() == Some(true);
        assert!(on, "{tab:?} is the open one");
        n.hover();
        h.run_plan();
        h.run_plan();
        assert!(shows(&h, tab.card()), "{tab:?}");
        let name = h.query_by_role_and_label(Role::TextInput, manage::NAME);
        assert!(name.is_some() || tab != Tab::Machine);
    }
    // With the keyboard too.
    h.get_by_role_and_label(Role::Tab, "Presets").focus();
    h.run_plan();
    h.key_press(egui::Key::Space);
    h.run_plan();
    assert_eq!(app(&h).ui.manage.tab, Tab::Presets);
}

#[test]
fn picking_a_machine_shows_its_preset() {
    let dir = tempfile::tempdir().unwrap();
    own_preset(&dir);
    let (s, _bus, _) = usb(&dir, MINE);
    let mut h = usb_window(&dir, &s);
    go(&mut h, Workspace::Machines);
    to_tab(&mut h, Tab::Presets);
    assert!(
        shows_preset(&h, "file-output-gpgl-cameo2"),
        "the first pick"
    );
    click_machine(&mut h, "Cameo");
    assert!(shows_preset(&h, MINE));
    // Also when it is picked on the Machine tab, and in Mats.
    to_tab(&mut h, Tab::Machine);
    click_machine(&mut h, "File Output");
    to_tab(&mut h, Tab::Mats);
    assert!(shows_preset(&h, "file-output-gpgl-cameo2"));
    // Another preset may show meanwhile: the pick stays, and so does the
    // preset over a visit elsewhere.
    to_tab(&mut h, Tab::Presets);
    click_preset(&mut h, "Jinka XL Pro 721");
    let shown = draft(&h).0;
    assert_ne!(shown, "file-output-gpgl-cameo2");
    go(&mut h, Workspace::Layout);
    go(&mut h, Workspace::Machines);
    assert_eq!(draft(&h).0, shown);
    // The machine gets another preset: the tabs follow.
    click_machine(&mut h, "Cameo");
    let id = picked(&h).unwrap();
    app_mut(&mut h).pick_preset(&id, CAMEO);
    h.run_plan();
    h.run_plan();
    assert!(shows_preset(&h, CAMEO));
}

/// Its preset is missing: the other tabs stay as they are, whatever they
/// show.
#[test]
fn a_machine_without_its_preset_changes_no_tab() {
    let dir = tempfile::tempdir().unwrap();
    own_preset(&dir);
    let (s, _bus, _) = usb(&dir, "gone-plotter");
    let mut h = usb_window(&dir, &s);
    go(&mut h, Workspace::Machines);
    to_tab(&mut h, Tab::Presets);
    // A preset of no machine, neither the design's nor the pick's.
    click_preset(&mut h, "Jinka XL Pro 721");
    let before = draft(&h);
    assert_ne!(before.0, "file-output-gpgl-cameo2");
    click_machine(&mut h, "Cameo");
    assert_eq!(draft(&h), before);
    assert!(app(&h).ui.profiles.load_error.is_none());
    assert!(h.query_by_label(presets::FOR_THIS_MACHINE).is_none());
    // With changes: they stay, and nothing is asked.
    changed(&mut h);
    click_machine(&mut h, "Cameo");
    assert_eq!(draft(&h), (MINE.to_string(), 1.01));
    assert_eq!(app(&h).ui.profiles.leave, None);
}

/// A click on a machine always shows its preset, whatever the tabs show.
#[test]
fn a_click_on_the_picked_machine_shows_its_preset() {
    let dir = tempfile::tempdir().unwrap();
    own_preset(&dir);
    let (s, _bus, _) = usb(&dir, CAMEO);
    let mut h = usb_window(&dir, &s);
    go(&mut h, Workspace::Machines);
    to_tab(&mut h, Tab::Presets);
    click_machine(&mut h, "Cameo");
    click_preset(&mut h, "Jinka XL Pro 721");
    assert!(!shows_preset(&h, CAMEO));
    click_machine(&mut h, "Cameo");
    assert!(shows_preset(&h, CAMEO), "after a look at another one");
    // With changes it asks, as often as it is clicked.
    changed(&mut h);
    for _ in 0..2 {
        click_machine(&mut h, "Cameo");
        assert_eq!(
            app(&h).ui.profiles.leave,
            Some(Leave::Plotter(CAMEO.into()))
        );
        click_button(&mut h, "Keep editing");
        assert_eq!(draft(&h), (MINE.to_string(), 1.01));
    }
    press(&mut h, "Save");
    h.run_plan();
    click_machine(&mut h, "Cameo");
    assert!(shows_preset(&h, CAMEO), "after Keep editing and Save");
}

#[test]
fn a_deleted_preset_gives_way_to_the_machines() {
    let dir = tempfile::tempdir().unwrap();
    let file = own_preset(&dir);
    // The design is for File Output: its preset is not the one to show.
    let (s, _bus, _) = usb(&dir, CAMEO);
    let mut h = usb_window(&dir, &s);
    go(&mut h, Workspace::Machines);
    to_tab(&mut h, Tab::Presets);
    click_machine(&mut h, "Cameo");
    click_preset(&mut h, "Mine");
    h.get_by_label("Delete preset").scroll_to_me();
    h.run_plan();
    click_button(&mut h, "Delete preset");
    click_button(&mut h, "Yes, delete");
    h.run_plan();
    assert!(!file.exists());
    assert!(shows_preset(&h, CAMEO));
}

/// The reading guide of a simulator job asks for the simulator: the preset
/// it imitates is open already, with its changes.
#[test]
fn the_preset_that_is_open_is_not_asked_about() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _bus, _) = usb(&dir, CAMEO);
    let mut h = usb_window(&dir, &s);
    go(&mut h, Workspace::Machines);
    to_tab(&mut h, Tab::Presets);
    click_preset(&mut h, "Silhouette Cameo 2");
    let draft = app_mut(&mut h).ui.profiles.plotter.as_mut().unwrap();
    draft.edit.notes = Some("Tap it.".into());
    h.run_plan();
    let ctx = h.ctx.clone();
    let guide = Action::EditPlotter("simulator:silhouette-cameo-2".into());
    app_mut(&mut h).apply(&ctx, vec![guide]);
    h.run_plan();
    assert_eq!(app(&h).ui.profiles.leave, None);
    assert!(shows_preset(&h, CAMEO));
    let d = app(&h).ui.profiles.plotter.as_ref().unwrap();
    assert_eq!(d.edit.notes.as_deref(), Some("Tap it."));
}

/// A text that is no number is dropped when the workspace switches under
/// its field, with the notice the field gives when it is left.
#[test]
fn a_number_that_cannot_be_read_is_said() {
    let dir = tempfile::tempdir().unwrap();
    own_preset(&dir);
    let mut h = harness(&dir, session(&dir), false);
    go(&mut h, Workspace::Machines);
    to_tab(&mut h, Tab::Presets);
    click_preset(&mut h, "Mine");
    type_scale(&mut h, "1.0x");
    go(&mut h, Workspace::Layout);
    assert!(!asks(&h), "nothing to save");
    let toasts: Vec<&str> = app(&h).ui.toasts.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(toasts.len(), 1, "{toasts:?}");
    assert!(
        toasts[0].contains("1.0x") && toasts[0].ends_with("Nothing changed."),
        "{toasts:?}"
    );
    go(&mut h, Workspace::Machines);
    assert_eq!(draft(&h).1, 1.0);
    assert_eq!(app(&h).ui.toasts.len(), 1, "said once");
}

/// An export machine has no list of formats: its own preset comes first.
#[test]
fn an_export_machine_shows_its_own_preset_first() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    held::add_machine(&s, "cricut-design-space-svg", "Cricut", None);
    let all = s.lock().unwrap().profiles.plotters();
    let mut h = common::harness_sized(&dir, s, [1400.0, 1600.0], 8, |a| a);
    go(&mut h, Workspace::Machines);
    to_tab(&mut h, Tab::Presets);
    click_machine(&mut h, "Cricut");
    let groups = preset_groups(&h, &all);
    assert_eq!(groups[0].0, presets::FOR_THIS_MACHINE);
    assert_eq!(groups[0].1, ["Cricut Design Space (SVG)"]);
    let shown: usize = groups.iter().map(|(_, l)| l.len()).sum();
    assert_eq!(shown, all.iter().filter(|p| !p.simulator).count());
}

/// Discard answers for good: leaving right after it, before the picked
/// preset was read, asks nothing.
#[test]
fn discard_in_the_banner_asks_no_second_time() {
    let dir = tempfile::tempdir().unwrap();
    own_preset(&dir);
    let (s, _bus, _) = usb(&dir, CAMEO);
    let mut h = usb_window(&dir, &s);
    changed(&mut h);
    click_machine(&mut h, "Cameo");
    // On the Machine tab no preset is read.
    to_tab(&mut h, Tab::Machine);
    click_button(&mut h, "Discard");
    go(&mut h, Workspace::Layout);
    assert!(!asks(&h));
    assert!(!flatcraft::ui::modal_open(app(&h)));
    go(&mut h, Workspace::Machines);
    to_tab(&mut h, Tab::Presets);
    assert!(shows_preset(&h, CAMEO));
}

/// The numbers of the Mats tab count as those of Presets do.
#[test]
fn a_mat_number_still_being_typed_is_not_dropped() {
    let dir = tempfile::tempdir().unwrap();
    own_preset(&dir);
    let mut h = harness(&dir, session(&dir), false);
    go(&mut h, Workspace::Machines);
    to_tab(&mut h, Tab::Mats);
    click_preset(&mut h, "Mine");
    click_button(&mut h, "Mat 12x12");
    type_number(&mut h, "Grid origin y (mm)", "7");
    go(&mut h, Workspace::Layout);
    assert!(asks(&h));
    click_button(&mut h, "Keep editing");
    assert_eq!(app(&h).ui.manage.tab, Tab::Mats);
    let d = app(&h).ui.profiles.plotter.as_ref().unwrap();
    assert_eq!(d.edit.media[0].grid.origin_y_mm, 7.0);
    assert_eq!(d.saved.media[0].grid.origin_y_mm, 0.0);
}

/// Escape in a field is the field's own, also with the question over the
/// tabs: the next one answers it.
#[test]
fn a_field_keeps_its_escape_from_the_banner() {
    let dir = tempfile::tempdir().unwrap();
    own_preset(&dir);
    let (s, _bus, _) = usb(&dir, CAMEO);
    let mut h = usb_window(&dir, &s);
    changed(&mut h);
    click_machine(&mut h, "Cameo");
    type_scale(&mut h, "1.5");
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert_eq!(draft(&h).1, 1.01, "the typing is taken back");
    assert!(app(&h).ui.profiles.leave.is_some(), "the question stays");
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert_eq!(app(&h).ui.profiles.leave, None);
    assert_eq!(draft(&h).1, 1.01);
}

/// How the heading of the fold in the preset list begins.
const OTHER: &str = "Other presets (";

/// The names of the preset list under each heading, from top to bottom.
fn preset_groups(h: &AppHarness, all: &[PresetInfo]) -> Vec<(String, Vec<String>)> {
    let left = app(h).ui.manage.rect.unwrap().left();
    let mut rows: Vec<(f32, bool, String)> = Vec::new();
    for heading in [
        presets::FOR_THIS_MACHINE,
        presets::BUILT_IN,
        presets::YOURS,
        OTHER,
    ] {
        for n in h.query_all_by_label_contains(heading) {
            if n.rect().left() < left + 60.0 {
                rows.push((n.rect().top(), true, heading.to_string()));
            }
        }
    }
    for p in all {
        for n in h.query_all_by_role_and_label(Role::Button, &p.name) {
            if n.rect().left() > left {
                rows.push((n.rect().top(), false, p.name.clone()));
            }
        }
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for (_, heading, text) in rows {
        if heading {
            out.push((text, Vec::new()));
        } else {
            out.last_mut().expect("a heading first").1.push(text);
        }
    }
    out
}

#[test]
fn every_preset_stays_reachable_and_none_shows_twice() {
    let dir = tempfile::tempdir().unwrap();
    own_preset(&dir);
    let other = dir.path().join("profiles/plotters/user-other.toml");
    let text = "id = \"user-other\"\nname = \"Other\"\ninherits = \"file-output-hpgl\"\n";
    std::fs::write(other, text).unwrap();
    let (s, _bus, _) = usb(&dir, CAMEO);
    let all: Vec<PresetInfo> = {
        let g = s.lock().unwrap();
        let all = g.profiles.plotters().into_iter();
        all.filter(|p| !p.simulator).collect()
    };
    let mut names: Vec<String> = all.iter().map(|p| p.name.clone()).collect();
    names.sort();
    let mut h = common::harness_sized(&dir, s.clone(), [1400.0, 1600.0], 8, |a| a);
    go(&mut h, Workspace::Machines);
    to_tab(&mut h, Tab::Presets);
    for (machine, fits, own) in [
        ("Cameo", vec!["Silhouette Cameo 2", "Mine"], vec!["Other"]),
        ("File Output", vec![], vec!["Mine"]),
    ] {
        click_machine(&mut h, machine);
        let groups = preset_groups(&h, &all);
        let heads: Vec<&str> = groups.iter().map(|(g, _)| g.as_str()).collect();
        assert_eq!(heads, ["For this machine", "Yours", OTHER], "{machine}");
        if machine == "Cameo" {
            assert_eq!(groups[0].1, fits, "the built-in one first");
        } else {
            assert!(groups[0].1.len() > 1, "each format: {:?}", groups[0].1);
            for format in ["File Output (HPGL)", "Other"] {
                assert!(groups[0].1.contains(&format.to_string()), "{format}");
            }
        }
        assert_eq!(groups[1].1, own, "{machine}");
        let mut listed: Vec<String> = groups.into_iter().flat_map(|(_, l)| l).collect();
        listed.sort();
        assert_eq!(listed, names, "{machine}: each preset once");
    }
    // Without a machine: the two groups, with everything.
    s.lock().unwrap().machines.list.clear();
    h.run_plan();
    h.run_plan();
    let groups = preset_groups(&h, &all);
    let heads: Vec<&str> = groups.iter().map(|(g, _)| g.as_str()).collect();
    assert_eq!(heads, ["Yours", "Built-in"]);
    let mut listed: Vec<String> = groups.into_iter().flat_map(|(_, l)| l).collect();
    listed.sort();
    assert_eq!(listed, names);
}

/// "None yet" shows only without a machine and without a preset of the
/// person: next to a machine the way is to change its preset.
#[test]
fn none_yet_says_it_only_without_an_own_preset() {
    for own in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        if own {
            own_preset(&dir);
        }
        let (s, _bus, _) = usb(&dir, CAMEO);
        let mut h = common::harness_sized(&dir, s.clone(), [1400.0, 1600.0], 8, |a| a);
        go(&mut h, Workspace::Machines);
        to_tab(&mut h, Tab::Presets);
        click_machine(&mut h, "Cameo");
        assert!(h.query_by_label(presets::NONE_YET).is_none());
        assert!(h.query_by_label(presets::YOURS).is_none());
        s.lock().unwrap().machines.list.clear();
        h.run_plan();
        h.run_plan();
        assert_eq!(h.query_by_label(presets::NONE_YET).is_none(), own);
        assert!(h.query_by_label(presets::YOURS).is_some());
    }
}

#[test]
fn leaving_with_preset_changes_asks() {
    let dir = tempfile::tempdir().unwrap();
    let file = own_preset(&dir);
    let before = std::fs::read(&file).unwrap();
    let mut h = harness(&dir, session(&dir), false);
    no_tooltip_delay(&h);
    changed(&mut h);
    go(&mut h, Workspace::Layout);
    // The question stands over the place the person went to.
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
    h.get_by_label("Discard your changes?");
    h.get_by_label("You changed the plotter preset Mine and did not save it.");
    assert!(flatcraft::ui::modal_open(app(&h)));
    for (button, card) in [
        (
            "Discard",
            "Drops the changes. The preset stays as it was stored.",
        ),
        (
            "Keep editing",
            "Goes back to Machines with your changes, so you can save them.",
        ),
    ] {
        h.get_by_role_and_label(Role::Button, button).hover();
        h.run_plan();
        h.run_plan();
        assert!(shows(&h, card), "{button}");
    }
    // Escape: back, with the changes.
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(here(&h));
    assert_eq!(app(&h).ui.manage.tab, Tab::Presets);
    assert_eq!(draft(&h), (MINE.to_string(), 1.01));
    assert!(!flatcraft::ui::modal_open(app(&h)));
    // Enter keeps them too: only a click discards.
    go(&mut h, Workspace::Jobs);
    assert!(asks(&h));
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert!(here(&h));
    assert_eq!(draft(&h).1, 1.01);
    // From the Machine tab as well, and Mats comes back as Mats.
    to_tab(&mut h, Tab::Machine);
    go(&mut h, Workspace::Layout);
    click_button(&mut h, "Keep editing");
    assert_eq!(app(&h).ui.manage.tab, Tab::Presets);
    to_tab(&mut h, Tab::Mats);
    go(&mut h, Workspace::Home);
    click_button(&mut h, "Keep editing");
    assert_eq!(app(&h).ui.manage.tab, Tab::Mats);
    assert_eq!(draft(&h).1, 1.01);
    // Discard: the person stays where they went.
    go(&mut h, Workspace::Layout);
    click_button(&mut h, "Discard");
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
    assert!(!flatcraft::ui::modal_open(app(&h)));
    assert_eq!(draft(&h), (MINE.to_string(), 1.0));
    assert_eq!(
        std::fs::read(&file).unwrap(),
        before,
        "the file is as it was"
    );
    go(&mut h, Workspace::Machines);
    go(&mut h, Workspace::Layout);
    assert!(!asks(&h), "nothing left to ask about");
}

/// A number that was typed and not left yet is a change too, also when a
/// key or the menu bar switches the workspace under the field.
#[test]
fn a_number_still_being_typed_is_not_dropped() {
    // On a Mac the menu bar has the keys of the workspaces.
    let ways = ["menu", "key"];
    for how in &ways[..if cfg!(target_os = "macos") { 1 } else { 2 }] {
        let dir = tempfile::tempdir().unwrap();
        own_preset(&dir);
        let mut h = harness(&dir, session(&dir), false);
        go(&mut h, Workspace::Machines);
        to_tab(&mut h, Tab::Presets);
        click_preset(&mut h, "Mine");
        type_scale(&mut h, "1.0");
        assert!(!asks(&h));
        let field = value(&h, "Scale x");
        h.get_by_label(&field).type_text("2");
        h.run_plan();
        assert_eq!(draft(&h).1, 1.0, "it does not count yet");
        if *how == "key" {
            h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num2);
            h.run_plan();
        } else {
            go(&mut h, Workspace::Layout);
        }
        assert_eq!(app(&h).ui.workspace, Workspace::Layout, "{how}");
        assert!(asks(&h), "{how}");
        click_button(&mut h, "Keep editing");
        assert_eq!(draft(&h), (MINE.to_string(), 1.02), "{how}");
    }
    // A click on another preset, a tab or a machine takes it as well.
    let dir = tempfile::tempdir().unwrap();
    own_preset(&dir);
    let mut h = harness(&dir, session(&dir), false);
    go(&mut h, Workspace::Machines);
    to_tab(&mut h, Tab::Presets);
    click_preset(&mut h, "Mine");
    type_scale(&mut h, "1.02");
    click_preset(&mut h, "Jinka XL Pro 721");
    assert!(matches!(app(&h).ui.profiles.leave, Some(Leave::Plotter(_))));
    assert_eq!(draft(&h), (MINE.to_string(), 1.02));
    click_button(&mut h, "Keep editing");
    type_scale(&mut h, "1.03");
    to_tab(&mut h, Tab::Machine);
    assert_eq!(draft(&h).1, 1.03);
    // Esc in the field takes the typing back: no change of it stays.
    to_tab(&mut h, Tab::Presets);
    type_scale(&mut h, "1.04");
    h.key_press(egui::Key::Escape);
    h.run_plan();
    go(&mut h, Workspace::Layout);
    assert_eq!(draft(&h).1, 1.03);
}

/// A file dropped on the window.
#[derive(Debug)]
struct Dropped(std::path::PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

/// A dropped picture lands in Layout with the question over it, and the
/// Trace dialog that is open there keeps its picture: the question comes
/// after it.
#[test]
fn the_question_waits_for_another_dialog() {
    let dir = tempfile::tempdir().unwrap();
    own_preset(&dir);
    let png = dir.path().join("ring.png");
    let mut px = tiny_skia::Pixmap::new(60, 60).unwrap();
    px.fill(tiny_skia::Color::WHITE);
    let black = tiny_skia::Rect::from_xywh(10.0, 10.0, 40.0, 40.0).unwrap();
    let paint = tiny_skia::Paint::default();
    px.fill_rect(black, &paint, tiny_skia::Transform::identity(), None);
    px.save_png(&png).unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    changed(&mut h);
    let file = Arc::new(Dropped(png));
    h.input_mut().dropped_files.push(file);
    common::wait_for_source_check(&mut h);
    step_until(&mut h, "the question over Layout", |h| {
        app(h).ui.workspace == Workspace::Layout && asks(h)
    });
    let (doc_id, id) = {
        let g = s.lock().unwrap();
        let doc = g.doc();
        (
            doc.id(),
            doc.document.objects.last().expect("the picture").id.0,
        )
    };
    click_button(&mut h, "Keep editing");
    assert_eq!(draft(&h).1, 1.01);
    // Back to Layout, where Trace opens at once.
    let ctx = h.ctx.clone();
    let trace = Action::TraceDialog { doc_id, id };
    app_mut(&mut h).apply(&ctx, vec![Action::SetWorkspace(Workspace::Layout), trace]);
    for _ in 0..5 {
        h.step();
        assert!(app(&h).ui.trace.is_some(), "Trace keeps its picture");
        assert!(!asks(&h), "one dialog at a time");
    }
    h.key_press(egui::Key::Escape);
    step_until(&mut h, "the question", asks);
    assert!(app(&h).ui.trace.is_none());
    // The same when the other dialog opens over the question.
    app_mut(&mut h).ui.about.open = true;
    h.step();
    h.step();
    assert!(!asks(&h), "it steps back");
    app_mut(&mut h).ui.about.open = false;
    h.step();
    h.step();
    assert!(asks(&h));
    assert_eq!(draft(&h).1, 1.01);
}

/// Save as and Delete are drawn by the tabs only: left open they would
/// lock the window unseen.
#[test]
fn no_preset_question_stays_behind_when_machines_is_left() {
    // The dialogs behind the menu of the save bar and at the foot.
    let click_open = |h: &mut AppHarness, open: &str| match open {
        "Delete preset" => {
            h.get_by_role_and_label(Role::Button, open).scroll_to_me();
            h.run_plan();
            click_button(h, open);
        }
        _ => ask_save_as(h),
    };
    for open in [presets::SAVE_AS, "Delete preset"] {
        let dir = tempfile::tempdir().unwrap();
        let file = own_preset(&dir);
        let mut h = harness(&dir, session(&dir), false);
        go(&mut h, Workspace::Machines);
        to_tab(&mut h, Tab::Presets);
        click_preset(&mut h, "Mine");
        click_open(&mut h, open);
        assert!(flatcraft::ui::modal_open(app(&h)), "{open}");
        go(&mut h, Workspace::Layout);
        assert!(!flatcraft::ui::modal_open(app(&h)), "{open}");
        // Nor on the Machine tab.
        go(&mut h, Workspace::Machines);
        click_open(&mut h, open);
        assert!(flatcraft::ui::modal_open(app(&h)), "{open}");
        app_mut(&mut h).ui.manage.tab = Tab::Machine;
        h.run_plan();
        assert!(!flatcraft::ui::modal_open(app(&h)), "{open}");
        assert!(file.exists());
        // With changes as well the one question shows.
        changed(&mut h);
        click_open(&mut h, open);
        go(&mut h, Workspace::Layout);
        assert!(asks(&h), "{open}");
        assert!(app(&h).ui.profiles.save_as.is_none());
        assert!(app(&h).ui.profiles.confirm_delete.is_none());
        click_button(&mut h, "Discard");
        assert!(!flatcraft::ui::modal_open(app(&h)), "{open}");
    }
}

#[test]
fn the_reading_guide_opens_the_preset() {
    let dir = tempfile::tempdir().unwrap();
    own_preset(&dir);
    let (s, _bus, cameo) = usb(&dir, CAMEO);
    let mut h = usb_window(&dir, &s);
    let guide = |h: &mut AppHarness, id: &str| {
        let ctx = h.ctx.clone();
        app_mut(h).apply(&ctx, vec![Action::EditPlotter(id.into())]);
        h.run_plan();
        h.run_plan();
        assert!(here(h) && !app(h).ui.show_settings);
        assert_eq!(app(h).ui.manage.tab, Tab::Presets);
    };
    // Its machine is picked, also when it cuts with another preset of the
    // same model, and the preset asked for shows.
    guide(&mut h, MINE);
    assert_eq!(picked(&h), Some(cameo.clone()));
    assert!(shows_preset(&h, MINE));
    // A preset without a machine: the pick stays.
    guide(&mut h, "cricut-design-space-svg");
    assert_eq!(picked(&h), Some(cameo));
    assert!(shows_preset(&h, "cricut-design-space-svg"));
    // The job on a simulator leads to the plotter it imitates.
    guide(&mut h, "simulator:silhouette-cameo-2");
    assert!(shows_preset(&h, CAMEO));
    // As the first way into Machines, without a pick, too.
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    guide(&mut h, "cricut-design-space-svg");
    assert!(picked(&h).is_some());
    assert!(shows_preset(&h, "cricut-design-space-svg"));
}

#[test]
fn another_machine_with_preset_changes_asks_first() {
    let dir = tempfile::tempdir().unwrap();
    own_preset(&dir);
    let (s, _bus, cameo) = usb(&dir, CAMEO);
    let mut h = usb_window(&dir, &s);
    changed(&mut h);
    let banner = |h: &AppHarness| h.query_by_label("Discard your changes?").map(|n| n.rect());
    for tab in Tab::ALL {
        to_tab(&mut h, tab);
        click_machine(&mut h, "Cameo");
        assert_eq!(picked(&h), Some(cameo.clone()), "the machine is picked");
        assert_eq!(
            app(&h).ui.profiles.leave,
            Some(Leave::Plotter(CAMEO.into()))
        );
        // Over the tabs, whichever is open, and no dialog.
        for other in Tab::ALL {
            to_tab(&mut h, other);
            let tabs = h.get_by_role_and_label(Role::Tab, "Mats").rect();
            assert!(banner(&h).expect("the question").bottom() <= tabs.top());
        }
        assert!(!flatcraft::ui::modal_open(app(&h)));
        assert_eq!(draft(&h), (MINE.to_string(), 1.01));
        // Keep editing, by the button or with Escape.
        if tab == Tab::Mats {
            h.key_press(egui::Key::Escape);
            h.run_plan();
        } else {
            click_button(&mut h, "Keep editing");
        }
        assert!(banner(&h).is_none(), "{tab:?}");
        assert_eq!(draft(&h), (MINE.to_string(), 1.01));
        click_machine(&mut h, "File Output");
        click_button(&mut h, "Keep editing");
    }
    // Leaving with the banner open asks the other question.
    click_machine(&mut h, "Cameo");
    go(&mut h, Workspace::Layout);
    assert!(asks(&h));
    click_button(&mut h, "Keep editing");
    assert_eq!(draft(&h).1, 1.01);
    // Discard shows the preset of the machine.
    click_machine(&mut h, "File Output");
    no_tooltip_delay(&h);
    h.get_by_role_and_label(Role::Button, "Discard").hover();
    h.run_plan();
    h.run_plan();
    assert!(shows(
        &h,
        "Drops the changes you did not save and shows the preset you picked."
    ));
    click_button(&mut h, "Discard");
    to_tab(&mut h, Tab::Presets);
    assert!(shows_preset(&h, "file-output-gpgl-cameo2"));
    assert!(banner(&h).is_none());
}

/// Saved, or taken back by hand: the question over the tabs has nothing to
/// ask about any more.
#[test]
fn the_question_over_the_tabs_goes_with_the_changes() {
    for how in ["Save", "Revert"] {
        let dir = tempfile::tempdir().unwrap();
        own_preset(&dir);
        let mut h = harness(&dir, session(&dir), false);
        changed(&mut h);
        click_preset(&mut h, "Jinka XL Pro 721");
        assert!(h.query_by_label("Discard your changes?").is_some());
        press(&mut h, how);
        assert!(h.query_by_label("Discard your changes?").is_none(), "{how}");
        assert!(shows_preset(&h, MINE), "{how}");
        let want = if how == "Revert" { 1.0 } else { 1.01 };
        assert_eq!(draft(&h).1, want);
        // A save and a switch in one go: nothing to ask.
        go(&mut h, Workspace::Layout);
        assert!(!asks(&h), "{how}");
    }
}

#[test]
fn presets_are_called_built_in_or_yours() {
    let dir = tempfile::tempdir().unwrap();
    own_preset(&dir);
    let mut h = harness(&dir, session(&dir), false);
    no_tooltip_delay(&h);
    go(&mut h, Workspace::Machines);
    to_tab(&mut h, Tab::Presets);
    click_preset(&mut h, "Silhouette Cameo 2");
    h.get_by_label("Built-in preset");
    click_preset(&mut h, "Mine");
    h.get_by_label("Your preset, based on Silhouette Cameo 2");
    assert_eq!(presets::SAVE_AS, "Save as a new preset...");
    type_scale(&mut h, "1.01");
    h.key_press(egui::Key::Enter);
    h.run_plan();
    press(&mut h, flatcraft::ui::machines::save_bar::MORE);
    press(&mut h, presets::SAVE_AS);
    h.get_by_label("Save as a new preset");
    // An own preset is offered its own name with a number.
    let name = app(&h).ui.profiles.save_as.as_ref().unwrap().name.clone();
    assert_eq!(name, "Mine (2)");
}
