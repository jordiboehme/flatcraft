//! Manage machines: the list of your machines on the left, the one picked
//! on the right (name, kind, where to save), Add machine and Remove; and
//! the Developer switch in Settings that shows the test machine.

use crate::common;
use common::RunPlan;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use common::{AppHarness, FakePicker, app, app_mut, harness_with, import_square, session};
use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::manage_machines as manage;
use flatcraft::ui::{machines_panel, settings_window};
use flatcraft_device::PresetInfo;
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::jobs::state::{JobState, JobView};
use flatcraft_engine::machines::{Machine, MachineId, Machines, SaveTo};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

// ---------------------------------------------------------------- helpers

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap()
}

/// Adds a machine of the preset `profile` named `name`, saving as
/// `save_to`.
fn add_machine(s: &SharedSession, profile: &str, name: &str, save_to: SaveTo) -> MachineId {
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
        let new = m.add(&info, info.id != "test-machine");
        if let Some(m) = m.list.iter_mut().find(|m| m.id == new) {
            m.save_to = Some(save_to.clone());
        }
        id = Some(new);
    });
    written.unwrap();
    g.machines = fresh;
    id.unwrap()
}

/// The machines as `machines.toml` holds them.
fn stored(dir: &tempfile::TempDir) -> Vec<Machine> {
    Machines::read(dir.path()).unwrap().list
}

fn stored_one(dir: &tempfile::TempDir, id: &MachineId) -> Machine {
    stored(dir)
        .into_iter()
        .find(|m| &m.id == id)
        .expect("the machine is stored")
}

fn jobs(s: &SharedSession) -> Vec<JobView> {
    let runner = s.lock().unwrap().jobs.clone();
    runner.jobs()
}

fn job(s: &SharedSession, id: JobId) -> JobView {
    let runner = s.lock().unwrap().jobs.clone();
    runner.get(id).unwrap()
}

/// A send of the person's to `machine`. Returns the job.
fn send(s: &SharedSession, machine: &MachineId) -> JobId {
    let s2 = s.clone();
    let m = machine.0.clone();
    let r = std::thread::spawn(move || {
        flatcraft_engine::unlocked::execute(
            &s2,
            "job.send",
            json!({ "machine_id": m }),
            Origin::User,
        )
    })
    .join()
    .unwrap()
    .unwrap();
    JobId(r["job_id"].as_u64().unwrap())
}

/// Steps frames until `done` holds; fails after 10 s.
fn step_until(h: &mut AppHarness, what: &str, done: impl Fn(&AppHarness) -> bool) {
    let start = Instant::now();
    while !done(h) {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn no_tooltip_delay(h: &mut AppHarness) {
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
}

fn click(h: &mut AppHarness, label: &str) {
    h.get_by_label(label).click();
    h.run_plan();
}

fn shown(h: &AppHarness) -> bool {
    app(h).ui.workspace == Workspace::Machines
}

/// Leaves Machines for Layout, where the Machines panel is.
fn leave(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Layout;
    h.run_plan();
    h.run_plan();
}

/// Opens Machines from the Machines panel's footer.
fn open_from_panel(h: &mut AppHarness) {
    if !app(h).machines_open() {
        let label = machines_panel::indicator_label(&app(h).ui.machines.counts());
        h.get_by_role_and_label(Role::Button, &label).click();
        h.run_plan();
    }
    h.get_by_role_and_label(Role::Button, machines_panel::MANAGE)
        .click();
    h.run_plan();
    assert!(shown(h), "Machines opens from the panel");
    assert!(!app(h).ui.show_settings, "not the Settings window");
}

/// Opens Machines from its row in Settings.
fn open_from_settings(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, "Settings").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Tab, "Jobs").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, manage::SETTINGS_OPEN)
        .click();
    h.run_plan();
    assert!(shown(h), "Machines opens from Settings");
}

/// Picks the machine `name` in the list.
fn pick(h: &mut AppHarness, name: &str) {
    h.get_by_role_and_label(Role::Button, name).click();
    h.run_plan();
}

fn name_field(h: &AppHarness) -> String {
    h.get_by_role_and_label(Role::TextInput, manage::NAME)
        .accesskit_node()
        .value()
        .unwrap_or_default()
        .to_string()
}

fn rename(h: &mut AppHarness, text: &str) {
    h.get_by_role_and_label(Role::TextInput, manage::NAME)
        .click();
    h.run_plan();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_plan();
    h.get_by_role_and_label(Role::TextInput, manage::NAME)
        .type_text(text);
    h.run_plan();
    h.key_press(egui::Key::Enter);
    h.run_plan();
}

fn open_add_menu(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, manage::ADD).click();
    h.run_plan();
}

fn window(dir: &tempfile::TempDir, s: &SharedSession) -> AppHarness {
    harness_with(dir, s.clone(), |a| a)
}

// ------------------------------------------------- a held test machine

/// Holds every test machine step at 42% until it is let go.
#[derive(Clone, Default)]
struct Hold(Arc<AtomicBool>);

struct HeldTransport(Arc<AtomicBool>);

impl flatcraft_device::Transport for HeldTransport {
    fn send_job(
        &mut self,
        job: &flatcraft_device::gpgl::CheckedJob,
        _name: &str,
        _log: &mut flatcraft_device::bytelog::ByteLog,
        ctl: &mut dyn flatcraft_device::RunControl,
    ) -> Result<flatcraft_device::SendReport, flatcraft_device::TransportError> {
        ctl.progress(0.42);
        while !self.0.load(Ordering::SeqCst) {
            if ctl.checkpoint() == flatcraft_device::Checkpoint::Stop {
                return Err(flatcraft_device::TransportError::Stopped);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        ctl.progress(1.0);
        Ok(flatcraft_device::SendReport {
            files: Vec::new(),
            bytes_sent: job.bytes.len(),
            end_confirmed: true,
        })
    }
}

impl flatcraft_engine::jobs::TransportFactory for Hold {
    fn open(
        &self,
        machine: &flatcraft_engine::machines::Machine,
        profile: &flatcraft_device::PlotterProfile,
        folder: Option<flatcraft_engine::jobs::runner::OutputFolder>,
        estimate_s: f64,
    ) -> Result<Box<dyn flatcraft_device::Transport + Send>, flatcraft_device::TransportError> {
        if profile.transport == flatcraft_device::TransportSpec::Test {
            return Ok(Box::new(HeldTransport(self.0.clone())));
        }
        flatcraft_engine::jobs::runner::DeviceTransports.open(machine, profile, folder, estimate_s)
    }
}

/// Lets the held steps go when a test ends, so no worker outlives it.
struct LetGo(Hold);

impl Drop for LetGo {
    fn drop(&mut self) {
        self.0.0.store(true, Ordering::SeqCst);
    }
}

/// A session with a square on the developer's test machine "Bench".
fn bench(dir: &tempfile::TempDir) -> (SharedSession, MachineId, LetGo) {
    let s = session(dir);
    import_square(&s);
    s.lock().unwrap().prefs.developer = true;
    let id = add_machine(&s, "test-machine", "Bench", SaveTo::Remember(None));
    run(&s, "job.set_plotter", json!({ "id": "test-machine" }));
    run(&s, "job.set_material", json!({ "id": "cardstock-light" }));
    let hold = Hold::default();
    s.lock().unwrap().use_transports(Box::new(hold.clone()));
    (s, id, LetGo(hold))
}

// ---------------------------------------------------------------- tests

#[test]
fn manage_lists_machines_and_shows_the_selected() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    add_machine(
        &s,
        "cricut-design-space-svg",
        "Cricut Design Space (SVG)",
        SaveTo::Remember(None),
    );
    let mut h = window(&dir, &s);
    open_from_panel(&mut h);
    // The list: each machine with its kind line.
    h.get_by_role_and_label(Role::Button, "File Output");
    h.get_by_role_and_label(Role::Button, "Cricut Design Space (SVG)");
    h.get_by_label("File Output (GPGL Cameo 2)");
    // The first one is picked: its name, kind and where it saves.
    assert_eq!(name_field(&h), "File Output");
    h.get_by_label("File: File Output (GPGL Cameo 2)");
    let output = dir.path().join("output");
    h.get_by_label(&output.display().to_string());
    h.get_by_role_and_label(Role::RadioButton, manage::ALWAYS_ASK);
    h.get_by_role_and_label(Role::RadioButton, manage::IN_FOLDER);
    h.get_by_label(manage::MISSING_NOTE);
    // Another one: its own details, the import hint of its preset.
    pick(&mut h, "Cricut Design Space (SVG)");
    assert_eq!(name_field(&h), "Cricut Design Space (SVG)");
    let picked = h.get_by_role_and_label(Role::Button, "Cricut Design Space (SVG)");
    assert_eq!(picked.accesskit_node().toggled(), Some(Toggled::True));
    h.get_by_label("Export for another plotter: Cricut Design Space (SVG)");
    h.get_by_label_contains("In Design Space, choose Upload");
    h.get_by_label(manage::NO_FOLDER_YET);
    assert!(h.query_by_label(manage::MISSING_NOTE).is_none(), "one line");
    for text in [
        manage::NO_FOLDER_YET,
        manage::MISSING_NOTE,
        manage::USB_WHY,
        manage::RUNNING_WHY,
        manage::DEVELOPER_CARD,
        manage::ADD_HINT,
        manage::REMOVE_HINT,
        manage::REMOVE_LOSES,
    ] {
        assert!(!text.contains('\u{2014}'), "{text}");
    }
    // It is no dialog.
    assert!(!flatcraft::ui::modal_open(app(&h)));
    leave(&mut h);
    assert!(!shown(&h));
    assert!(!flatcraft::ui::modal_open(app(&h)));
}

#[test]
fn renaming_to_a_used_name_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let cricut = add_machine(
        &s,
        "cricut-design-space-svg",
        "Cricut Design Space (SVG)",
        SaveTo::Remember(None),
    );
    let mut h = window(&dir, &s);
    open_from_settings(&mut h);
    pick(&mut h, "Cricut Design Space (SVG)");
    // Another machine's name, in another case: refused, nothing stored.
    rename(&mut h, "file output");
    assert_eq!(stored_one(&dir, &cricut).name, "Cricut Design Space (SVG)");
    h.get_by_label("Another machine is already called file output.");
    // The field keeps the keys for a fix while the reason shows.
    assert!(
        h.get_by_role_and_label(Role::TextInput, manage::NAME)
            .accesskit_node()
            .is_focused()
    );
    // An empty name too.
    rename(&mut h, "  ");
    assert_eq!(stored_one(&dir, &cricut).name, "Cricut Design Space (SVG)");
    h.get_by_label("A machine needs a name.");
    // A free name is stored, in the file and in the session.
    rename(&mut h, "Cricut in the garage");
    assert_eq!(stored_one(&dir, &cricut).name, "Cricut in the garage");
    assert_eq!(
        s.lock().unwrap().machines.get(&cricut).unwrap().name,
        "Cricut in the garage"
    );
    assert!(h.query_by_label("A machine needs a name.").is_none());
    h.get_by_role_and_label(Role::Button, "Cricut in the garage");
    // Escape in the field only leaves the field and puts the name back.
    h.get_by_role_and_label(Role::TextInput, manage::NAME)
        .click();
    h.run_plan();
    h.get_by_role_and_label(Role::TextInput, manage::NAME)
        .type_text(" 2");
    h.run_plan();
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(shown(&h), "Escape in the name field stays here");
    assert_eq!(stored_one(&dir, &cricut).name, "Cricut in the garage");
    assert_eq!(name_field(&h), "Cricut in the garage");
}

#[test]
fn where_to_save_switches_between_ask_and_folder() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let file_output = s.lock().unwrap().machines.list[0].id.clone();
    let cricut = add_machine(
        &s,
        "cricut-design-space-svg",
        "Cricut Design Space (SVG)",
        SaveTo::Remember(None),
    );
    let elsewhere = tempfile::tempdir().unwrap();
    let picker = FakePicker::answering([elsewhere.path().to_path_buf()]);
    let p = picker.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(p));
    open_from_panel(&mut h);
    let output = dir.path().join("output");
    // Always ask: every send asks where to save.
    h.get_by_role_and_label(Role::RadioButton, manage::ALWAYS_ASK)
        .click();
    h.run_plan();
    assert_eq!(stored_one(&dir, &file_output).saving(), SaveTo::Ask);
    let radio = h.get_by_role_and_label(Role::RadioButton, manage::ALWAYS_ASK);
    assert_eq!(radio.accesskit_node().toggled(), Some(Toggled::True));
    // In this folder again: the folder it had.
    h.get_by_role_and_label(Role::RadioButton, manage::IN_FOLDER)
        .click();
    h.run_plan();
    assert_eq!(
        stored_one(&dir, &file_output).saving(),
        SaveTo::Remember(Some(output.clone()))
    );
    assert_eq!(
        s.lock()
            .unwrap()
            .machines
            .get(&file_output)
            .unwrap()
            .saving(),
        SaveTo::Remember(Some(output.clone()))
    );
    // Choose... asks the system's folder picker, starting at the folder.
    click(&mut h, manage::CHOOSE);
    assert_eq!(picker.kinds.lock().unwrap().as_slice(), ["pick_folder"]);
    assert_eq!(
        picker.requests.lock().unwrap()[0].directory,
        Some(output.clone())
    );
    assert_eq!(
        stored_one(&dir, &file_output).saving(),
        SaveTo::Remember(Some(elsewhere.path().to_path_buf()))
    );
    h.get_by_label(&elsewhere.path().display().to_string());
    // A machine with no folder yet says it asks at the first send; a
    // cancelled pick changes nothing.
    pick(&mut h, "Cricut Design Space (SVG)");
    h.get_by_label(manage::NO_FOLDER_YET);
    click(&mut h, manage::CHOOSE);
    assert_eq!(stored_one(&dir, &cricut).saving(), SaveTo::Remember(None));
    // FlatCraft made no folder on its own.
    let made: Vec<PathBuf> = std::fs::read_dir(elsewhere.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert!(made.is_empty(), "{made:?}");
}

#[test]
fn usb_group_lists_plotters_not_presets() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = window(&dir, &s);
    no_tooltip_delay(&mut h);
    open_from_panel(&mut h);
    open_add_menu(&mut h);
    // The groups, without the developer's while the switch is off.
    for heading in [manage::USB, manage::FILE, manage::EXPORT] {
        h.get_by_label(heading);
    }
    assert!(h.query_by_label(manage::DEVELOPER).is_none());
    assert!(h.query_by_label("Test machine").is_none());
    // The USB group lists the plotters plugged in, not the presets: with
    // none (this window does not poll), it says so, dimmed, and what to
    // do (tests/all/usb_machines.rs adds a plotter found on a fake bus).
    assert!(
        h.query_by_role_and_label(Role::Button, "Silhouette Cameo 2")
            .is_none()
    );
    let none = h.get_by_role_and_label(Role::Button, flatcraft::ui::devices::NO_PLOTTER_FOUND);
    assert!(none.accesskit_node().is_disabled());
    none.hover();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains("Plug the plotter in")
            .next()
            .is_some(),
        "the card says what to do"
    );
    let before = stored(&dir).len();
    h.get_by_role_and_label(Role::Button, flatcraft::ui::devices::NO_PLOTTER_FOUND)
        .click();
    h.run_plan();
    assert_eq!(stored(&dir).len(), before);
    // An export kind is added, picked and named after its preset. A kind
    // you have already can be added again.
    if h.query_by_role_and_label(Role::Button, "Cricut Design Space (SVG)")
        .is_none()
    {
        open_add_menu(&mut h);
    }
    h.get_by_role_and_label(Role::Button, "Cricut Design Space (SVG)")
        .click();
    h.run_plan();
    let list = stored(&dir);
    assert_eq!(list.len(), before + 1);
    assert_eq!(list[before].name, "Cricut Design Space (SVG)");
    assert_eq!(list[before].profile_id, "cricut-design-space-svg");
    assert_eq!(list[before].saving(), SaveTo::Remember(None));
    assert_eq!(name_field(&h), "Cricut Design Space (SVG)");
    open_add_menu(&mut h);
    h.get_by_role_and_label(Role::Button, "File Output (GPGL Cameo 2)")
        .click();
    h.run_plan();
    assert_eq!(stored(&dir).len(), before + 2);
    assert_eq!(s.lock().unwrap().machines.list.len(), before + 2);
}

#[test]
fn remove_asks_and_cancels_queued_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let (s, bench, _go) = bench(&dir);
    let mut h = window(&dir, &s);
    // Machines is open first: the first job waits at its start
    // check, a card in Jobs and no dialog.
    open_from_panel(&mut h);
    let first = send(&s, &bench);
    let second = send(&s, &bench);
    step_until(&mut h, "the jobs wait", |_| {
        matches!(job(&s, first).state, JobState::Waiting(_))
            && job(&s, second).state == JobState::Queued
    });
    h.run_plan();
    assert_eq!(app(&h).ui.start_check.waiting(), 1);
    pick(&mut h, "Bench");
    click(&mut h, manage::REMOVE);
    let title = manage::remove_title("Bench");
    h.get_by_label(&title);
    h.get_by_label(&manage::remove_body(2));
    assert_eq!(manage::remove_body(2), "Its 2 queued jobs are cancelled.");
    assert_eq!(manage::remove_body(1), "Its 1 queued job is cancelled.");
    assert!(flatcraft::ui::modal_open(app(&h)));
    // Enter keeps the machine: only a click removes.
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert!(h.query_by_label(&title).is_none());
    assert!(stored(&dir).iter().any(|m| m.id == bench));
    assert!(job(&s, first).state.is_active());
    assert!(job(&s, second).state.is_active());
    assert!(shown(&h), "Machines stays");
    // A mark that came while the question was open: it asks again, and no
    // job is cancelled before the person knows.
    click(&mut h, manage::REMOVE);
    let mut all = Machines::read(dir.path()).unwrap();
    all.mark_needs_reset(dir.path(), &bench).unwrap();
    common::dialog_button(&h, &title, manage::REMOVE_CONFIRM).click();
    h.run_plan();
    for line in [manage::REMOVE_RESET, &manage::remove_body(2)] {
        common::dialog(&h, &title).get_by_label(line);
    }
    assert!(job(&s, first).state.is_active());
    assert!(job(&s, second).state.is_active());
    all.clear_reset(dir.path(), &bench).unwrap();
    h.key_press(egui::Key::Escape);
    h.run_plan();
    // A click removes it and cancels its jobs.
    click(&mut h, manage::REMOVE);
    common::dialog_button(&h, &title, manage::REMOVE_CONFIRM).click();
    h.run_plan();
    assert!(!stored(&dir).iter().any(|m| m.id == bench));
    assert!(s.lock().unwrap().machines.get(&bench).is_none());
    assert_eq!(job(&s, first).state, JobState::Cancelled);
    assert_eq!(job(&s, second).state, JobState::Cancelled);
    assert!(h.query_by_role_and_label(Role::Button, "Bench").is_none());
    // Nothing waits any more: its card goes.
    leave(&mut h);
    for _ in 0..3 {
        h.step();
    }
    assert!(app(&h).ui.start_check.cards.is_empty());
    assert!(jobs(&s).iter().all(|j| !j.state.is_active()));
}

/// A job that is sent while the question is open (by an agent, say) is not
/// cancelled before the person knows of it, with a mark and without one.
#[test]
fn a_job_sent_while_the_question_is_open_is_asked_about() {
    for marked in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let (s, bench, _go) = bench(&dir);
        let mut h = window(&dir, &s);
        open_from_panel(&mut h);
        // Without a mark only a job makes the question open.
        let first = (!marked).then(|| send(&s, &bench));
        if marked {
            let mut g = s.lock().unwrap();
            g.machines.mark_needs_reset(dir.path(), &bench).unwrap();
        }
        h.run_plan();
        pick(&mut h, "Bench");
        click(&mut h, manage::REMOVE);
        let title = manage::remove_title("Bench");
        if let Some(first) = first {
            common::dialog(&h, &title).get_by_label(&manage::remove_body(1));
            // One goes and another one comes: the number is the same.
            let runner = s.lock().unwrap().jobs.clone();
            runner.cancel(first);
            runner.wait_finished(first);
        }
        let late = send(&s, &bench);
        common::dialog_button(&h, &title, manage::REMOVE_CONFIRM).click();
        h.run_plan();
        assert!(job(&s, late).state.is_active(), "marked: {marked}");
        assert!(stored(&dir).iter().any(|m| m.id == bench));
        common::dialog(&h, &title).get_by_label(&manage::remove_body(1));
        // Now the person knows.
        common::dialog_button(&h, &title, manage::REMOVE_CONFIRM).click();
        h.run_plan();
        assert_eq!(job(&s, late).state, JobState::Cancelled);
        assert!(!stored(&dir).iter().any(|m| m.id == bench));
    }
}

/// A job that comes right before the write, and one that started while the
/// question was open: the machine stays, and no job is cancelled.
#[test]
fn a_job_right_before_the_write_keeps_the_machine() {
    let dir = tempfile::tempdir().unwrap();
    let (s, bench, _go) = bench(&dir);
    let mut h = window(&dir, &s);
    open_from_panel(&mut h);
    let first = send(&s, &bench);
    let second = send(&s, &bench);
    app_mut(&mut h).remove_machine(&bench, None);
    h.run_plan();
    let title = manage::remove_title("Bench");
    common::dialog(&h, &title).get_by_label(&manage::remove_body(2));
    assert!(stored(&dir).iter().any(|m| m.id == bench));
    let runner = s.lock().unwrap().jobs.clone();
    runner.start(first, Origin::User, false).unwrap();
    step_until(&mut h, "the job runs", |_| {
        matches!(job(&s, first).state, JobState::Running { .. })
    });
    common::dialog_button(&h, &title, manage::REMOVE_CONFIRM).click();
    h.run_plan();
    assert!(matches!(job(&s, first).state, JobState::Running { .. }));
    assert!(job(&s, second).state.is_active());
    assert!(stored(&dir).iter().any(|m| m.id == bench));
    let mut toasts = app(&h).ui.toasts.iter();
    assert!(toasts.any(|t| {
        t.text
            .starts_with("A job started on this machine meanwhile")
    }));
}

/// Another FlatCraft begins to send while the question is open: the machine
/// stays, and so do its jobs.
#[test]
fn a_send_from_another_flatcraft_keeps_the_queued_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let (s, bench, _go) = bench(&dir);
    let mut h = window(&dir, &s);
    open_from_panel(&mut h);
    let first = send(&s, &bench);
    let second = send(&s, &bench);
    h.run_plan();
    pick(&mut h, "Bench");
    click(&mut h, manage::REMOVE);
    let title = manage::remove_title("Bench");
    common::dialog(&h, &title).get_by_label(&manage::remove_body(2));
    let path = flatcraft_engine::locks::sending_lock_path(dir.path(), &bench);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let lock = std::fs::File::create(&path).unwrap();
    lock.lock().unwrap();
    common::dialog_button(&h, &title, manage::REMOVE_CONFIRM).click();
    h.run_plan();
    assert!(job(&s, first).state.is_active());
    assert!(job(&s, second).state.is_active());
    assert!(stored(&dir).iter().any(|m| m.id == bench));
    let mut toasts = app(&h).ui.toasts.iter();
    assert!(toasts.any(|t| t.text == manage::REMOVE_ELSEWHERE));
    drop(lock);
}

#[test]
fn remove_is_dimmed_while_a_job_runs() {
    let dir = tempfile::tempdir().unwrap();
    let (s, bench, go) = bench(&dir);
    let mut h = window(&dir, &s);
    no_tooltip_delay(&mut h);
    let id = send(&s, &bench);
    let runner = s.lock().unwrap().jobs.clone();
    runner.start(id, Origin::User, false).unwrap();
    step_until(
        &mut h,
        "the job runs",
        |_| matches!(job(&s, id).state, JobState::Running { progress, .. } if progress > 0.4),
    );
    h.run_plan();
    open_from_panel(&mut h);
    pick(&mut h, "Bench");
    let remove = h.get_by_role_and_label(Role::Button, manage::REMOVE);
    assert!(remove.accesskit_node().is_disabled());
    remove.hover();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(manage::RUNNING_WHY)
            .next()
            .is_some(),
        "the card says why"
    );
    h.get_by_role_and_label(Role::Button, manage::REMOVE)
        .click();
    h.run_plan();
    assert!(h.query_by_label(&manage::remove_title("Bench")).is_none());
    assert!(stored(&dir).iter().any(|m| m.id == bench));
    // Paused, it still has a cut in the middle: still dimmed.
    runner.pause(id);
    step_until(&mut h, "the job pauses", |_| {
        matches!(job(&s, id).state, JobState::Paused { .. })
    });
    h.run_plan();
    assert!(
        h.get_by_role_and_label(Role::Button, manage::REMOVE)
            .accesskit_node()
            .is_disabled()
    );
    // Once it ended, Remove works.
    runner.stop(id);
    drop(go);
    step_until(&mut h, "the job ends", |_| !job(&s, id).state.is_active());
    h.run_plan();
    assert!(
        !h.get_by_role_and_label(Role::Button, manage::REMOVE)
            .accesskit_node()
            .is_disabled()
    );
    // No queued job: it asks all the same.
    click(&mut h, manage::REMOVE);
    assert!(stored(&dir).iter().any(|m| m.id == bench));
    let title = manage::remove_title("Bench");
    common::dialog(&h, &title).get_by_label(manage::REMOVE_LOSES);
    common::dialog_button(&h, &title, manage::REMOVE_CONFIRM).click();
    h.run_plan();
    assert!(!stored(&dir).iter().any(|m| m.id == bench));
}

#[test]
fn the_developer_switch_reveals_the_test_machine_kind() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = window(&dir, &s);
    // The switch, off, with its card.
    h.get_by_role_and_label(Role::Button, "Settings").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Tab, "General").click();
    h.run_plan();
    let switch = h.get_by_label(manage::DEVELOPER_SWITCH);
    assert_eq!(switch.accesskit_node().toggled(), Some(Toggled::False));
    assert_eq!(
        settings_window::row("developer").card.text(),
        manage::DEVELOPER_CARD
    );
    assert_eq!(
        manage::DEVELOPER_CARD,
        "Shows the test machine. It pretends to cut, with real timing, and writes nothing. For developers and screenshots."
    );
    click(&mut h, "Cancel");
    // Off: no developer kinds to add.
    open_from_panel(&mut h);
    open_add_menu(&mut h);
    assert!(h.query_by_label(manage::DEVELOPER).is_none());
    assert!(h.query_by_label("Test machine").is_none());
    h.key_press(egui::Key::Escape);
    h.run_plan();
    if shown(&h) {
        leave(&mut h);
    }
    // On, stored with OK.
    h.get_by_role_and_label(Role::Button, "Settings").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Tab, "General").click();
    h.run_plan();
    click(&mut h, manage::DEVELOPER_SWITCH);
    click(&mut h, "OK");
    assert!(s.lock().unwrap().prefs.developer);
    assert!(flatcraft_engine::prefs::Preferences::load(dir.path()).developer);
    // The Developer group offers the test machine.
    app_mut(&mut h).set_machines_open(false);
    h.run_plan();
    open_from_panel(&mut h);
    open_add_menu(&mut h);
    h.get_by_label(manage::DEVELOPER);
    h.get_by_role_and_label(Role::Button, "Test machine")
        .click();
    h.run_plan();
    assert!(
        stored(&dir)
            .iter()
            .any(|m| m.profile_id == "test-machine" && m.name == "Test machine")
    );
    h.get_by_role_and_label(Role::Button, "Test machine");
}

/// Types `text` into the name field without pressing Enter.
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

#[test]
fn a_typed_name_is_kept_when_the_person_moves_on() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let file_output = s.lock().unwrap().machines.list[0].id.clone();
    let cricut = add_machine(
        &s,
        "cricut-design-space-svg",
        "Cricut Design Space (SVG)",
        SaveTo::Remember(None),
    );
    let mut h = window(&dir, &s);
    open_from_panel(&mut h);
    // Another machine picked: the name typed for the first one is kept.
    type_name(&mut h, "Desk files");
    pick(&mut h, "Cricut Design Space (SVG)");
    assert_eq!(stored_one(&dir, &file_output).name, "Desk files");
    assert_eq!(name_field(&h), "Cricut Design Space (SVG)");
    // Another workspace keeps it too.
    type_name(&mut h, "Garage Cricut");
    leave(&mut h);
    assert!(!shown(&h));
    assert_eq!(stored_one(&dir, &cricut).name, "Garage Cricut");
    // And a way there by the menu or its key.
    // The pick stayed.
    open_from_panel(&mut h);
    assert_eq!(name_field(&h), "Garage Cricut");
    pick(&mut h, "Desk files");
    type_name(&mut h, "Office files");
    let ctx = h.ctx.clone();
    let go = flatcraft::ui::Action::SetWorkspace(Workspace::Prepare);
    app_mut(&mut h).apply(&ctx, vec![go]);
    h.run_plan();
    h.run_plan();
    assert!(!shown(&h));
    assert_eq!(stored_one(&dir, &file_output).name, "Office files");
    // A refused name is dropped on the way out: the machine keeps
    // its name and a message says why.
    open_from_panel(&mut h);
    type_name(&mut h, "garage cricut");
    leave(&mut h);
    assert!(!shown(&h));
    assert_eq!(stored_one(&dir, &file_output).name, "Office files");
    let why = manage::kept_name(
        "Another machine is already called garage cricut.",
        "Office files",
    );
    assert!(app(&h).ui.toasts.iter().any(|t| t.text == why), "{why}");
    // Leaving the field for another machine drops it too.
    open_from_panel(&mut h);
    rename(&mut h, "garage cricut");
    h.get_by_label("Another machine is already called garage cricut.");
    pick(&mut h, "Garage Cricut");
    assert!(
        h.query_by_label("Another machine is already called garage cricut.")
            .is_none()
    );
    assert_eq!(stored_one(&dir, &file_output).name, "Office files");
    pick(&mut h, "Office files");
    assert_eq!(name_field(&h), "Office files");
}

#[test]
fn choosing_a_folder_in_manage_releases_waiting_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let spare = add_machine(
        &s,
        "file-output-gpgl-cameo2",
        "Spare",
        SaveTo::Remember(None),
    );
    let out = tempfile::tempdir().unwrap();
    let picker = FakePicker::answering([out.path().to_path_buf()]);
    let p = picker.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(p));
    // An agent's send waits for a folder (an agent cannot pick one).
    let s2 = s.clone();
    let m = spare.0.clone();
    let r = std::thread::spawn(move || {
        flatcraft_engine::unlocked::execute(
            &s2,
            "job.send",
            json!({ "machine_id": m }),
            Origin::Agent,
        )
    })
    .join()
    .unwrap()
    .unwrap();
    assert_eq!(r["state"], json!("waiting"), "{r}");
    let id = JobId(r["job_id"].as_u64().unwrap());
    h.run_plan();
    // The person picks the folder in Machines: the job goes on.
    open_from_panel(&mut h);
    pick(&mut h, "Spare");
    click(&mut h, manage::CHOOSE);
    step_until(&mut h, "the job is done", |_| {
        job(&s, id).state == JobState::Done
    });
    assert_eq!(
        stored_one(&dir, &spare).saving(),
        SaveTo::Remember(Some(out.path().to_path_buf()))
    );
    let written: Vec<PathBuf> = std::fs::read_dir(out.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert!(!written.is_empty(), "the job wrote into the folder");
}

// ---------------------------------------------------------------- blade

const VINYL: &str = "adhesive-vinyl-permanent";

/// Makes the Cameo 2 of the machine file take a second blade.
fn two_blades(s: &SharedSession) {
    let mut g = s.lock().unwrap();
    let mut db = (*flatcraft_materials::Database::shipped()).clone();
    db.machines
        .get_mut("silhouette-cameo-2")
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
    g.replace_materials(flatcraft_materials::Materials::new(vec![Arc::new(db)], own));
}

fn file_machine(s: &SharedSession) -> MachineId {
    s.lock()
        .unwrap()
        .machines
        .for_profile("file-output-gpgl-cameo2")
        .unwrap()
        .id
        .clone()
}

fn new_blade_mark(dir: &tempfile::TempDir, id: &MachineId) -> Option<String> {
    stored_one(dir, id).new_blade_at
}

/// A cut of 2.5 m on the machine `id`, logged on `date`.
fn logged_cut(id: &MachineId, date: &str) -> flatcraft_engine::cutlog::CutEntry {
    use flatcraft_engine::cutlog::{CutEntry, JobEnd, JobSize, Target};
    CutEntry {
        id: "c1".into(),
        date: date.into(),
        document: "Old sticker".into(),
        path: None,
        plotter_id: "file-output-gpgl-cameo2".into(),
        plotter: "Silhouette Cameo 2".into(),
        material_id: VINYL.into(),
        material: "Adhesive vinyl".into(),
        mat_id: "standard".into(),
        mat: "Standard mat".into(),
        speed: 5,
        force: 10,
        passes: 1,
        strategy: flatcraft_core::document::CutStrategy::default(),
        keep_mode: None,
        size: JobSize {
            bytes: 10,
            toolpaths: 1,
            cut_mm: 2500.0,
            travel_mm: 5.0,
        },
        target: Target::Usb,
        calibration: None,
        machine_id: Some(id.clone()),
        machine: None,
        end: Some(JobEnd::Done),
        steps: Vec::new(),
        thumbnail: None,
        blade: None,
        blade_depth: None,
        cut_intent: None,
        blade_cut_m: None,
        unsaved_changes: false,
        language: flatcraft_engine::cutlog::CutLanguage::Gpgl,
        hpgl_speed: None,
        again_of: None,
        test_cut: false,
        rating: None,
        recipe: None,
        notes: Vec::new(),
    }
}

#[test]
fn new_blade_resets_the_metres() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = file_machine(&s);
    let mut h = window(&dir, &s);
    open_from_panel(&mut h);
    // Nothing marked yet.
    h.get_by_label(manage::NO_NEW_BLADE);
    assert_eq!(new_blade_mark(&dir, &id), None);
    // A mark in 2020, then a cut in 2021: the line counts it.
    {
        let mut g = s.lock().unwrap();
        let d = g.config_dir.clone();
        let (fresh, written) = Machines::update(&d, &g.machines, |m| {
            m.list[0].new_blade_at = Some("2020-01-01T00:00:00Z".into());
        });
        written.unwrap();
        g.machines = fresh;
    }
    flatcraft_engine::cutlog::append(dir.path(), &logged_cut(&id, "2021-06-01T10:00:00Z")).unwrap();
    h.run_plan();
    h.get_by_label(&manage::blade_line(2.5, "1 Jan 2020"));
    // A new blade: the mark is now, after the cut, so the metres start
    // again.
    click(&mut h, manage::NEW_BLADE);
    let mark = new_blade_mark(&dir, &id).expect("the mark is stored");
    assert!(mark.as_str() > "2021-06-01T10:00:00Z", "{mark}");
    let today = flatcraft::ui::outcome::day(&mark);
    h.get_by_label(&manage::blade_line(0.0, &today));
}

#[test]
fn the_blade_combo_shows_only_with_two_blades() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = file_machine(&s);
    let mut h = window(&dir, &s);
    open_from_panel(&mut h);
    // One blade: its name as text, no choice.
    h.get_by_label("Ratchet blade");
    assert!(
        h.query_by_role_and_label(Role::ComboBox, manage::BLADE)
            .is_none()
    );
    // Two blades: a combo with the one in the machine.
    two_blades(&s);
    h.run_plan();
    h.get_by_role_and_label(Role::ComboBox, manage::BLADE);
    h.get_by_role_and_label(Role::ComboBox, manage::BLADE)
        .click();
    h.run_plan();
    h.get_by_label("Premium blade").click();
    h.run_plan();
    assert_eq!(
        stored_one(&dir, &id).blade.as_deref(),
        Some("silhouette-premium")
    );
}

#[test]
fn switching_the_blade_changes_the_setting() {
    use flatcraft_engine::materials::{CutValues, SaveFrom};
    use flatcraft_materials::setting::SettingState;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = file_machine(&s);
    two_blades(&s);
    s.lock()
        .unwrap()
        .save_as_my_setting(
            VINYL,
            &id,
            CutValues {
                speed: 5,
                force: 9,
                passes: 1,
                blade_depth: Some(1),
            },
            SaveFrom::Job { force_typed: false },
        )
        .unwrap();
    let active = |s: &SharedSession| {
        matches!(
            s.lock().unwrap().your_setting(VINYL, &id, None),
            SettingState::Active(_)
        )
    };
    assert!(active(&s), "made with the first blade");
    let mut h = window(&dir, &s);
    open_from_panel(&mut h);
    let pick_blade = |h: &mut AppHarness, name: &str| {
        h.get_by_role_and_label(Role::ComboBox, manage::BLADE)
            .click();
        h.run_plan();
        h.get_by_label(name).click();
        h.run_plan();
    };
    pick_blade(&mut h, "Premium blade");
    assert!(!active(&s), "not used with the other blade");
    pick_blade(&mut h, "Ratchet blade");
    assert!(active(&s), "back with the first blade");
}

#[test]
fn export_machines_have_no_blade_row() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    add_machine(
        &s,
        "cricut-design-space-svg",
        "Cricut Design Space (SVG)",
        SaveTo::Remember(None),
    );
    let mut h = window(&dir, &s);
    open_from_panel(&mut h);
    h.get_by_role_and_label(Role::Button, manage::NEW_BLADE);
    pick(&mut h, "Cricut Design Space (SVG)");
    assert!(h.query_by_label("Ratchet blade").is_none());
    assert!(h.query_by_label(manage::NEW_BLADE).is_none());
    assert!(h.query_by_label(manage::NO_NEW_BLADE).is_none());
}

/// The HPGL File Output presets sit in one submenu of the File group, so
/// the menu stays short.
#[test]
fn add_machine_offers_hpgl_forms_in_one_submenu() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = window(&dir, &s);
    no_tooltip_delay(&mut h);
    open_from_panel(&mut h);
    open_add_menu(&mut h);
    h.get_by_label(manage::FILE);
    h.get_by_role_and_label(Role::Button, "File Output (GPGL Cameo 2)");
    assert!(
        h.query_by_role_and_label(Role::Button, "File Output (HPGL)")
            .is_none()
    );
    // The submenu opens on hover; its caption carries the card.
    h.get_by_label(manage::HPGL_MENU).hover();
    h.run_plan();
    h.run_plan();
    h.get_by_label(manage::HPGL_FORM_CAPTION).hover();
    h.run_plan();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(manage::HPGL_MENU_CARD)
            .next()
            .is_some(),
        "the submenu has its card"
    );
    for name in [
        "File Output (HPGL)",
        "File Output (HPGL, one command per line)",
    ] {
        h.get_by_role_and_label(Role::Button, name);
    }
    let before = stored(&dir).len();
    h.get_by_role_and_label(Role::Button, "File Output (HPGL with pen select)")
        .click();
    h.run_plan();
    let s = s.lock().unwrap();
    let list = &s.machines.list;
    assert_eq!(list.len(), before + 1);
    let added = list.last().unwrap();
    assert_eq!(added.profile_id, "file-output-hpgl-pen-select");
    assert_eq!(added.name, "File Output (HPGL with pen select)");
    let profile = s.profiles.plotter(&added.profile_id).unwrap();
    assert_eq!(
        flatcraft_engine::machines::kind(&profile),
        flatcraft_engine::machines::MachineKind::File
    );
}

/// A File Output machine changes its format in Machines: its
/// preset changes, its folder, id and name stay, and the active document
/// plans for the new format at once.
#[test]
fn the_format_of_file_output_switches_to_hpgl_and_keeps_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(
        &s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    let id = file_machine(&s);
    let out = dir.path().join("output");
    let before = stored_one(&dir, &id);
    assert_eq!(before.saving(), SaveTo::Remember(Some(out.clone())));
    let mut h = window(&dir, &s);
    no_tooltip_delay(&mut h);
    open_from_panel(&mut h);
    pick(&mut h, "File Output");
    let combo = h.get_by_role_and_label(Role::ComboBox, manage::FORMAT);
    combo.hover();
    h.run_plan();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(manage::FORMAT_CARD)
            .next()
            .is_some(),
        "the Format row has its card"
    );
    h.get_by_role_and_label(Role::ComboBox, manage::FORMAT)
        .click();
    h.run_plan();
    // Only File presets: no USB plotter, export or test machine.
    assert!(
        h.query_by_label("Cricut Design Space (SVG)").is_none(),
        "no export preset among the formats"
    );
    h.get_by_label("File Output (HPGL, one command per line)")
        .click();
    h.run_plan();
    let after = stored_one(&dir, &id);
    assert_eq!(after.profile_id, "file-output-hpgl-lines");
    assert_eq!(after.saving(), SaveTo::Remember(Some(out.clone())));
    assert_eq!(after.id, before.id);
    assert_eq!(after.name, before.name);
    assert_eq!(
        s.lock().unwrap().doc().document.job.plotter_id,
        "file-output-hpgl-lines",
        "the active document plans for the new format"
    );
    drop(h);
    let job = send(&s, &id);
    let start = Instant::now();
    while self::job(&s, job).state != JobState::Done {
        assert!(start.elapsed() < Duration::from_secs(10), "the send ends");
        std::thread::sleep(Duration::from_millis(5));
    }
    let plt: Vec<PathBuf> = std::fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "plt"))
        .collect();
    assert_eq!(plt.len(), 1, "one .plt in the folder: {plt:?}");
    let bytes = std::fs::read(&plt[0]).unwrap();
    assert!(
        bytes.starts_with(b"IN;"),
        "{}",
        String::from_utf8_lossy(&bytes)
    );
}

/// Picks `format` in the Format row of the File Output machine, in
/// Manage machines.
fn switch_format(dir: &tempfile::TempDir, s: &SharedSession, format: &str) {
    let mut h = window(dir, s);
    open_from_panel(&mut h);
    pick(&mut h, "File Output");
    h.get_by_role_and_label(Role::ComboBox, manage::FORMAT)
        .click();
    h.run_plan();
    h.get_by_label(format).click();
    h.run_plan();
}

/// Waits until the job `id` is done.
fn wait_done(s: &SharedSession, id: JobId) {
    let start = Instant::now();
    while self::job(s, id).state != JobState::Done {
        assert!(start.elapsed() < Duration::from_secs(10), "the send ends");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The `.plt` files in `out`.
fn plt_files(out: &std::path::Path) -> Vec<PathBuf> {
    std::fs::read_dir(out)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "plt"))
        .collect()
}

/// Ruling: a Format switch moves every open document on the
/// old preset, not only the active one, and new documents start on the
/// new one (the window stores it as the default plotter).
#[test]
fn a_format_switch_moves_every_open_document_and_new_ones() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(&s, "document.new", json!({}));
    import_square(&s);
    assert_eq!(s.lock().unwrap().active, 1);
    switch_format(&dir, &s, "File Output (HPGL, one command per line)");
    let config = {
        let g = s.lock().unwrap();
        for d in &g.docs {
            assert_eq!(d.document.job.plotter_id, "file-output-hpgl-lines");
        }
        assert_eq!(g.prefs.default_plotter, "file-output-hpgl-lines");
        g.config_dir.clone()
    };
    assert_eq!(
        flatcraft_engine::prefs::Preferences::load(&config).default_plotter,
        "file-output-hpgl-lines",
        "the default is stored"
    );
    run(&s, "document.new", json!({}));
    assert_eq!(
        s.lock().unwrap().doc().document.job.plotter_id,
        "file-output-hpgl-lines",
        "a new document starts on the new format"
    );
}

/// A File Output machine on a user preset derived from File Output
/// switches its Format: the active document on that preset follows, as
/// before; other tabs and the default plotter keep the user preset.
#[test]
fn a_format_switch_from_a_user_preset_moves_only_the_active_document() {
    let dir = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("profiles").join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("mine.toml"),
        "id = \"mine\"\nname = \"Mine\"\ninherits = \"file-output-gpgl-cameo2\"\n",
    )
    .unwrap();
    let s = session(&dir);
    common::file_output_format(&s, "mine");
    run(&s, "job.set_plotter", json!({ "id": "mine" }));
    run(&s, "document.new", json!({}));
    run(&s, "job.set_plotter", json!({ "id": "mine" }));
    switch_format(&dir, &s, "File Output (HPGL, one command per line)");
    let g = s.lock().unwrap();
    assert_eq!(g.docs[1].document.job.plotter_id, "file-output-hpgl-lines");
    assert_eq!(g.docs[0].document.job.plotter_id, "mine");
    assert_eq!(g.prefs.default_plotter, "file-output-gpgl-cameo2");
}

/// Ruling: a document still on the old File Output preset
/// (an older project) writes the machine's format through the window's
/// Send, also with the machine picked in the Cut bar, and the Cut bar
/// shows that machine and the preset it writes with.
#[test]
fn an_old_preset_document_sends_the_machines_format_from_the_window() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let id = file_machine(&s);
    {
        let mut g = s.lock().unwrap();
        let dir = g.config_dir.clone();
        let (fresh, written) = Machines::update(&dir, &g.machines, |m| {
            m.list[0].profile_id = "file-output-hpgl".into();
        });
        written.unwrap();
        g.machines = fresh;
    }
    let (doc_id, choice) = {
        let g = s.lock().unwrap();
        let gpgl = g.profiles.plotter("file-output-gpgl-cameo2").unwrap();
        assert_eq!(g.doc().document.job.plotter_id, gpgl.id);
        let choice = flatcraft::ui::cut_bar::MachineChoice::of(
            &g,
            Some(&id),
            "file-output-gpgl-cameo2",
            Some(&gpgl),
        );
        (g.doc().id(), choice)
    };
    assert_eq!(choice.machine.map(|m| m.id), Some(id.clone()));
    assert_eq!(
        choice.cut_plotter.map(|p| p.id).as_deref(),
        Some("file-output-hpgl"),
        "the Cut bar shows the preset the file is written with"
    );
    let job = flatcraft_engine::unlocked::queue_window_send(
        &s,
        doc_id,
        "file-output-gpgl-cameo2",
        Some(id.0.as_str()),
        None,
    )
    .unwrap();
    wait_done(&s, job);
    let plt = plt_files(&dir.path().join("output"));
    assert_eq!(plt.len(), 1, "one .plt in the folder: {plt:?}");
    assert!(std::fs::read(&plt[0]).unwrap().starts_with(b"IN;"));
}

/// Only a File Output machine has a Format row: an export machine has
/// none.
#[test]
fn only_file_machines_have_a_format_row() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    add_machine(
        &s,
        "cricut-design-space-svg",
        "Cricut Design Space (SVG)",
        SaveTo::Remember(None),
    );
    let mut h = window(&dir, &s);
    open_from_panel(&mut h);
    pick(&mut h, "File Output");
    h.get_by_role_and_label(Role::ComboBox, manage::FORMAT);
    pick(&mut h, "Cricut Design Space (SVG)");
    assert!(h.query_by_label(manage::FORMAT).is_none());
}
