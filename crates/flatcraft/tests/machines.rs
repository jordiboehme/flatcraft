//! The Machines workspace: your machines on the left, the picked one in
//! the middle, "Add machine" and "Remove" in the bar.

mod common;
use common::RunPlan as _;

use std::path::Path;
use std::sync::{Arc, Mutex};

use common::held::{self, run, runner, step_until};
use common::{AppHarness, app, app_mut, harness, import_square, session};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::devices::{self as usb_ui, Polling};
use flatcraft::ui::manage_machines as manage;
use flatcraft::ui::menu_model::Cmd;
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

fn go(h: &mut AppHarness, w: Workspace) {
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
fn usb(dir: &tempfile::TempDir, preset: &str) -> (SharedSession, Arc<FakeFinder>, MachineId) {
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
fn usb_window(dir: &tempfile::TempDir, s: &SharedSession) -> AppHarness {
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

/// Preset edits in Settings are not dropped by the way to Machines either:
/// the question comes first, and Keep editing keeps them.
#[test]
fn the_way_from_settings_asks_about_preset_edits() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s, false);
    h.get_by_role_and_label(Role::Button, "Settings").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Tab, "Plotters").click();
    h.run_plan();
    let draft = app_mut(&mut h).ui.profiles.plotter.as_mut();
    draft.expect("a preset is loaded").edit.name.push_str(" 2");
    h.get_by_role_and_label(Role::Tab, "Jobs").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, manage::SETTINGS_OPEN)
        .click();
    h.run_plan();
    assert!(app(&h).ui.show_settings, "Settings stays for the question");
    assert!(app(&h).ui.profiles.leave.is_some());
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
    // The rest still draws, and it can be taken out.
    h.get_by_role_and_label(Role::TextInput, manage::NAME);
    h.get_by_role_and_label(Role::Button, manage::REMOVE)
        .click();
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
    s.lock().unwrap().mark_new_blade(&id).unwrap();
    let mut h = harness(&dir, s.clone(), false);
    go(&mut h, Workspace::Machines);
    let walks = app(&h).ui.manage.walks();
    assert!(walks > 0, "read once");
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(app(&h).ui.manage.walks(), walks);
    assert!(shows(&h, "About 0.0 m cut since"));
    // A new mark counts again.
    s.lock().unwrap().mark_new_blade(&id).unwrap();
    h.run_plan();
    assert!(app(&h).ui.manage.walks() >= walks);
}
