//! Machines, sends and a clock for the tests of jobs: the test machine
//! (and a second one), a window on a clock moved by hand, and the steps
//! that wait for a job to get somewhere.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::Workspace;
use flatcraft::ui::start_check;
use flatcraft_device::PresetInfo;
use flatcraft_engine::machines::{MachineId, Machines};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::json;

use super::{AppHarness, RunPlan as _, app, app_mut, harness_with};

/// Adds a machine of the test machine's preset named `name`.
fn add_test_machine(s: &SharedSession, name: &str) -> MachineId {
    let mut g = s.lock().unwrap();
    g.prefs.developer = true;
    let info = PresetInfo {
        id: "test-machine".into(),
        name: name.into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    };
    let dir = g.config_dir.clone();
    let mut id = None;
    let (fresh, written) = Machines::update(&dir, &g.machines, |m| id = Some(m.add(&info, false)));
    written.unwrap();
    g.machines = fresh;
    id.unwrap()
}

fn run(s: &SharedSession, cmd: &str, params: serde_json::Value) {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap();
}

/// A test machine named "Workbench test", picked for the document, with
/// cardstock (blade 3) as the material. The Developer switch is on, so
/// its jobs show.
pub fn test_machine(s: &SharedSession) -> MachineId {
    let id = add_test_machine(s, "Workbench test");
    run(s, "job.set_plotter", json!({ "id": "test-machine" }));
    run(s, "job.set_material", json!({ "id": "cardstock-light" }));
    id
}

/// A second test machine, "Workbench test 2". The document stays on the
/// machine it had.
pub fn second_test_machine(s: &SharedSession) -> MachineId {
    add_test_machine(s, "Workbench test 2")
}

/// The window's clock, moved by hand.
pub type Clock = Arc<Mutex<Instant>>;

/// A window on a clock that stands still until a test moves it.
pub fn harness_with_clock(dir: &tempfile::TempDir, s: SharedSession) -> (AppHarness, Clock) {
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let h = harness_with(dir, s, move |a| a.with_clock(move || *c.lock().unwrap()));
    (h, clock)
}

/// Steps frames until `done` holds; fails after 10 s and says how far each
/// job got.
pub fn step_until(h: &mut AppHarness, what: &str, done: impl Fn(&AppHarness) -> bool) {
    let start = Instant::now();
    while !done(h) {
        if start.elapsed() >= Duration::from_secs(10) {
            let runner = app(h).session.lock().unwrap().jobs.clone();
            let jobs: Vec<_> = runner.jobs().into_iter().map(|j| (j.id, j.state)).collect();
            panic!("{what}: {jobs:?}");
        }
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Moves the window's clock past the quiet moment of a check that opened
/// by itself.
pub fn past_quiet(h: &mut AppHarness, clock: &Clock) {
    // The quiet moment counts from the first frame that draws the card, a
    // frame after a job that waits since the middle of the last one.
    h.run_plan();
    *clock.lock().unwrap() += start_check::QUIET + Duration::from_millis(1);
    h.run_plan();
}

/// The person's Send in Prepare to the machine named `machine_label`:
/// "Send to <machine_label>" clicked. A knife machine's start check
/// opens by itself after it.
pub fn send_to(h: &mut AppHarness, machine_label: &str) {
    app_mut(h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, &format!("Send to {machine_label}"))
        .click();
    h.run_plan();
}

/// Scrolls the button `label` into view (a card in the Jobs panel may be
/// taller than the window) and clicks it.
pub fn press(h: &mut AppHarness, label: &str) {
    h.get_by_role_and_label(Role::Button, label).scroll_to_me();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, label).click();
}
