//! The Machines panel and its indicator in the app bar: what each machine
//! is doing, its job and queue, and the way back to a job that waits for
//! the person.

mod common;
use common::RunPlan;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{
    AppHarness, FakePicker, FakeRevealer, app, app_mut, harness_with, import_square, painted,
    session,
};
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::machines_panel as panel;
use flatcraft::ui::{Workspace, metrics, start_check, toasts};
use flatcraft_device::PresetInfo;
use flatcraft_engine::jobs::state::{CheckReason, JobState, JobView};
use flatcraft_engine::jobs::{JobId, JobRunner};
use flatcraft_engine::machines::{MachineId, Machines, SaveTo};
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

/// Adds a machine of the preset `profile` named `name`, saving into
/// `folder` (a file machine) or with no folder yet.
fn add_machine(s: &SharedSession, profile: &str, name: &str, folder: Option<PathBuf>) -> MachineId {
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
        let new = m.add(&info);
        if let Some(f) = &folder
            && let Some(m) = m.list.iter_mut().find(|m| m.id == new)
        {
            m.save_to = SaveTo::Remember(Some(f.clone()));
        }
        id = Some(new);
    });
    written.unwrap();
    g.machines = fresh;
    id.unwrap()
}

/// The test machine "Workbench test", with the developer switch on and
/// the document on its preset (cardstock).
fn test_machine(s: &SharedSession) -> MachineId {
    s.lock().unwrap().prefs.developer = true;
    let id = add_machine(s, "test-machine", "Workbench test", None);
    run(s, "job.set_plotter", json!({ "id": "test-machine" }));
    run(s, "job.set_material", json!({ "id": "cardstock" }));
    id
}

fn runner(s: &SharedSession) -> Arc<JobRunner> {
    s.lock().unwrap().jobs.clone()
}

fn jobs(s: &SharedSession) -> Vec<JobView> {
    runner(s).jobs()
}

fn job(s: &SharedSession, id: JobId) -> JobView {
    runner(s).get(id).unwrap()
}

/// A send of `origin` to `machine`, as an agent or the person's own
/// command would make it. Returns the job.
fn send(s: &SharedSession, machine: &MachineId, origin: Origin) -> JobId {
    let s2 = s.clone();
    let m = machine.0.clone();
    let r = std::thread::spawn(move || {
        flatcraft_engine::unlocked::execute(&s2, "job.send", json!({ "machine_id": m }), origin)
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

/// The window's clock, moved by hand.
type Clock = Arc<Mutex<Instant>>;

fn past_quiet(h: &mut AppHarness, clock: &Clock) {
    *clock.lock().unwrap() += start_check::QUIET + Duration::from_millis(1);
    h.run_plan();
}

/// Holds every test machine step at 42% until it is let go, honouring
/// pause and stop like a plotter between commands. Other machines run
/// as usual.
#[derive(Clone, Default)]
struct Hold(Arc<AtomicBool>);

impl Hold {
    fn release(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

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
        self.0.release();
    }
}

/// A window with a square on the test machine, its steps held at 42%.
fn held_window() -> (
    tempfile::TempDir,
    SharedSession,
    AppHarness,
    Clock,
    MachineId,
    LetGo,
) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let machine = test_machine(&s);
    let hold = Hold::default();
    s.lock().unwrap().use_transports(Box::new(hold.clone()));
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| {
        a.with_clock(move || *c.lock().unwrap())
    });
    h.run_plan();
    (dir, s, h, clock, machine, LetGo(hold))
}

/// The person's job on the test machine, started and held at 42%.
fn running_job(h: &mut AppHarness, s: &SharedSession, machine: &MachineId) -> JobId {
    let id = send(s, machine, Origin::User);
    runner(s).start(id, Origin::User, false).unwrap();
    step_until(
        h,
        "the job runs at 42%",
        |_| matches!(job(s, id).state, JobState::Running { progress, .. } if progress > 0.4),
    );
    h.run_plan();
    id
}

fn indicator(h: &AppHarness) -> String {
    let t = panel::indicator_label(&app(h).ui.machines.counts());
    t.to_string()
}

fn open_panel(h: &mut AppHarness) {
    let label = indicator(h);
    h.get_by_role_and_label(Role::Button, &label).click();
    h.run_plan();
    assert!(app(h).ui.machines.open, "the panel opens");
    h.get_by_role_and_label(Role::Button, panel::CLOSE_NAME);
}

fn panel_shown(h: &AppHarness) -> bool {
    h.query_by_role_and_label(Role::Button, panel::CLOSE_NAME)
        .is_some()
}

/// Every painted text with its colour and whether it is struck through.
fn texts(h: &AppHarness) -> Vec<(String, egui::Color32, bool)> {
    let mut out = Vec::new();
    for shape in painted(h) {
        if let egui::Shape::Text(t) = shape {
            for section in &t.galley.job.sections {
                let text = t.galley.job.text[section.byte_range.start.0..section.byte_range.end.0]
                    .to_string();
                let color = t.override_text_color.unwrap_or(section.format.color);
                out.push((text, color, section.format.strikethrough.width > 0.0));
            }
        }
    }
    out
}

// ---------------------------------------------------------------- tests

#[test]
fn the_indicator_counts_running_and_waiting_jobs() {
    let (_d, s, mut h, _clock, machine, _go) = held_window();
    // Nothing going on: the icon alone, named Machines.
    h.get_by_role_and_label(Role::Button, panel::TITLE);
    assert!(!texts(&h).iter().any(|(t, _, _)| t.contains("cutting")));
    running_job(&mut h, &s, &machine);
    // An agent's job on a file machine without a folder waits for the
    // person.
    let spare = add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    let waiting = send(&s, &spare, Origin::Agent);
    assert!(
        matches!(&job(&s, waiting).state, JobState::Waiting(c) if c.reason == CheckReason::Folder)
    );
    h.run_plan();
    let label = format!("1 cutting{}", panel::waiting_part(1));
    assert_eq!(label, "1 cutting \u{b7} 1 waiting for you");
    h.get_by_role_and_label(Role::Button, &label);
    // "1 cutting" in the bar's text colour, the waiting part in amber.
    let t = app(&h).tokens;
    let shown = texts(&h);
    assert!(
        shown
            .iter()
            .any(|(text, c, _)| text == "1 cutting" && *c != t.warn_text),
        "{shown:?}"
    );
    assert!(
        shown
            .iter()
            .any(|(text, c, _)| text == &panel::waiting_part(1) && *c == t.warn_text),
        "{shown:?}"
    );
    // Its hover card says what it is.
    assert!(panel::INDICATOR_HINT.starts_with("See what each machine is doing"));
    // A click opens the panel, another closes it.
    h.get_by_role_and_label(Role::Button, &label).click();
    h.run_plan();
    assert!(panel_shown(&h));
    h.get_by_role_and_label(Role::Button, &label).click();
    h.run_plan();
    assert!(!panel_shown(&h));
    runner(&s).cancel(waiting);
}

#[test]
fn the_panel_opens_and_closes_without_moving_the_layout() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness_with(&dir, s.clone(), |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Cut;
    h.run_plan();
    let send = "Send to File Output";
    let before = (
        h.get_by_role_and_label(Role::Button, send).rect(),
        app(&h).ui.cut.canvas_rect,
    );
    open_panel(&mut h);
    let after = (
        h.get_by_role_and_label(Role::Button, send).rect(),
        app(&h).ui.cut.canvas_rect,
    );
    assert_eq!(before, after, "nothing in the layout moves");
    // It slides over the right side, under the app bar, at its width.
    let rect = app(&h).ui.machines.rect.expect("the panel's rect");
    let screen = h.ctx.content_rect();
    assert!(
        (rect.width() - metrics::MACHINES_PANEL_W).abs() < 0.5,
        "{rect:?}"
    );
    assert!((rect.right() - screen.right()).abs() < 0.5, "{rect:?}");
    assert!(
        rect.top() >= flatcraft::ui::app_bar::BAR_HEIGHT - 0.5,
        "{rect:?}"
    );
    // One card per machine, and the footer.
    h.get_by_label("File Output");
    h.get_by_role_and_label(Role::Button, &panel::all_jobs(0));
    h.get_by_role_and_label(Role::Button, panel::MANAGE);
    // The x closes it.
    h.get_by_role_and_label(Role::Button, panel::CLOSE_NAME)
        .click();
    h.run_plan();
    assert!(!panel_shown(&h));
    // Escape closes it, and does nothing else (Cut keeps its job view).
    open_panel(&mut h);
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(!panel_shown(&h));
    assert_eq!(app(&h).ui.workspace, Workspace::Cut);
    // The indicator closes it.
    open_panel(&mut h);
    h.get_by_role_and_label(Role::Button, panel::TITLE).click();
    h.run_plan();
    assert!(!panel_shown(&h));
    let closed = (
        h.get_by_role_and_label(Role::Button, send).rect(),
        app(&h).ui.cut.canvas_rect,
    );
    assert_eq!(before, closed);
}

#[test]
fn a_not_connected_machine_shows_greyed_with_last_used() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let cameo = add_machine(&s, "silhouette-cameo-2", "Cameo in the attic", None);
    {
        let mut g = s.lock().unwrap();
        let dir = g.config_dir.clone();
        let (fresh, written) = Machines::update(&dir, &g.machines, |m| {
            let m = m.list.iter_mut().find(|m| m.id == cameo).unwrap();
            m.remembered.last_used = Some("2026-11-30T12:00:00Z".into());
        });
        written.unwrap();
        g.machines = fresh;
    }
    let now = "2026-12-02T12:00:00Z".parse::<jiff::Timestamp>().unwrap();
    let wall = std::time::SystemTime::try_from(now).unwrap();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_wall_clock(move || wall));
    open_panel(&mut h);
    let meta = panel::not_connected(Some("2 days ago"));
    assert_eq!(meta, "Not connected, last used 2 days ago");
    h.get_by_label(&meta);
    assert_eq!(panel::not_connected(None), "Not connected, never used");
    // Greyed: its name and its tag in the dimmed text colour.
    let t = app(&h).tokens;
    let shown = texts(&h);
    for want in ["Cameo in the attic", "Cameo 2"] {
        assert!(
            shown
                .iter()
                .any(|(text, c, _)| text == want && *c == t.text_dim),
            "{want} greyed: {shown:?}"
        );
    }
    // File Output is not greyed.
    assert!(
        shown
            .iter()
            .any(|(text, c, _)| text == "File Output" && *c == t.text),
        "{shown:?}"
    );
}

#[test]
fn a_multi_step_job_lists_its_steps() {
    let (_d, s, mut h, clock, machine, go) = held_window();
    {
        let mut g = s.lock().unwrap();
        let job = &mut g.doc_mut().document.job;
        let material = job.primary().material_id.clone();
        job.steps.push(flatcraft_core::document::Step::new(
            flatcraft_core::document::StepId(2),
            "Draw",
            material,
        ));
    }
    let id = running_job(&mut h, &s, &machine);
    open_panel(&mut h);
    let first = job(&s, id).steps[0].0.clone();
    h.get_by_label(&first);
    h.get_by_label("Draw");
    let line = panel::step_line(0, 2, 0.42);
    assert_eq!(line, "step 1 of 2 \u{b7} 42%");
    h.get_by_label(&line);
    // Step 1 ends: the job waits between its steps, and step 1 is struck
    // through.
    go.0.release();
    step_until(
        &mut h,
        "the job waits for step 2",
        |_| matches!(&job(&s, id).state, JobState::Waiting(c) if c.reason == CheckReason::NextStep),
    );
    past_quiet(&mut h, &clock);
    // The start check of step 2 opened by itself; put it off.
    if app(&h).ui.start_check.open.is_some() {
        h.get_by_role_and_label(Role::Button, start_check::NOT_NOW)
            .click();
        h.run_plan();
    }
    let shown = texts(&h);
    assert!(
        shown
            .iter()
            .any(|(text, _, struck)| text == &first && *struck),
        "{shown:?}"
    );
    assert!(
        shown
            .iter()
            .any(|(text, _, struck)| text == "Draw" && !*struck),
        "{shown:?}"
    );
    runner(&s).stop(id);
}

#[test]
fn stop_asks_first() {
    let (_d, s, mut h, _clock, machine, _go) = held_window();
    let id = running_job(&mut h, &s, &machine);
    open_panel(&mut h);
    let name = job(&s, id).name.clone();
    h.get_by_role_and_label(Role::Button, panel::STOP).click();
    h.run_plan();
    let title = panel::stop_title(&name);
    assert_eq!(title, format!("Stop {name}?"));
    h.get_by_label(&title);
    h.get_by_label(panel::STOP_BODY);
    assert_eq!(panel::STOP_BODY, "The cut stays unfinished.");
    // A dialog: it owns the keys, and nothing stopped yet.
    assert!(flatcraft::ui::modal_open(app(&h)));
    assert!(matches!(job(&s, id).state, JobState::Running { .. }));
    // Keep going: the job goes on.
    h.get_by_role_and_label(Role::Button, panel::KEEP_GOING)
        .click();
    h.run_plan();
    assert!(h.query_by_label(&title).is_none());
    assert!(matches!(job(&s, id).state, JobState::Running { .. }));
    // Asked again and confirmed: the job stops.
    h.get_by_role_and_label(Role::Button, panel::STOP).click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, panel::STOP_CONFIRM)
        .click();
    h.run_plan();
    step_until(&mut h, "the job stops", |_| {
        job(&s, id).state == JobState::Stopped
    });
}

#[test]
fn pause_and_resume_on_a_knife_machine_lead_to_the_start_check() {
    let (_d, s, mut h, _clock, machine, _go) = held_window();
    let id = running_job(&mut h, &s, &machine);
    open_panel(&mut h);
    h.get_by_role_and_label(Role::Button, panel::PAUSE).click();
    h.run_plan();
    assert!(matches!(job(&s, id).state, JobState::Paused { .. }));
    h.get_by_role_and_label(Role::Button, panel::RESUME).click();
    h.run_plan();
    assert!(matches!(&job(&s, id).state, JobState::Waiting(c) if c.reason == CheckReason::Resume));
    // The person's own click: the check opens at once, without the quiet
    // moment.
    step_until(&mut h, "the resume check", |h| {
        app(h).ui.start_check.open.is_some()
    });
    let open = app(&h).ui.start_check.open.as_ref().unwrap();
    assert_eq!(open.check.reason, CheckReason::Resume);
    assert!(open.opened_by_itself.is_none());
    runner(&s).stop(id);
}

#[test]
fn a_done_file_job_offers_show_in_finder() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let revealed = FakeRevealer::default();
    let r = revealed.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_revealer(r));
    app_mut(&mut h).ui.workspace = Workspace::Cut;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Send to File Output")
        .click();
    h.run_plan();
    step_until(&mut h, "the file is written", |_| {
        jobs(&s).iter().any(|j| j.state == JobState::Done)
    });
    h.run_plan();
    let file = jobs(&s)[0].files[0].clone();
    // The send's toast has a link of its own; this is about the panel's.
    app_mut(&mut h).ui.toasts.clear();
    h.run_plan();
    open_panel(&mut h);
    let label = flatcraft::ui::files::show_in_label();
    if cfg!(target_os = "macos") {
        assert_eq!(label, "Show in Finder");
    } else if cfg!(target_os = "windows") {
        assert_eq!(label, "Show in Explorer");
    } else {
        assert_eq!(label, "Show in folder");
    }
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_plan();
    assert_eq!(revealed.0.lock().unwrap().as_slice(), [file]);
}

#[test]
fn turning_developer_off_keeps_a_running_test_job_counted() {
    let (_d, s, mut h, _clock, machine, _go) = held_window();
    let id = running_job(&mut h, &s, &machine);
    // The developer pref goes off while the test machine cuts.
    s.lock().unwrap().prefs.developer = false;
    for _ in 0..3 {
        h.step();
    }
    h.run_plan();
    assert!(matches!(job(&s, id).state, JobState::Running { .. }));
    h.get_by_role_and_label(Role::Button, "1 cutting");
    // The panel still shows its machine while the job is not finished,
    // so it can be stopped.
    open_panel(&mut h);
    h.get_by_label("Workbench test");
    h.get_by_role_and_label(Role::Button, panel::STOP);
    runner(&s).stop(id);
    step_until(&mut h, "the job stops", |_| {
        job(&s, id).state == JobState::Stopped
    });
    h.run_plan();
    // Once it ended, the hidden machine leaves the panel and the count.
    assert!(h.query_by_label("Workbench test").is_none());
    h.get_by_role_and_label(Role::Button, panel::TITLE);
}

#[test]
fn a_waiting_knife_job_offers_the_start_check() {
    let (_d, s, mut h, clock, machine, _go) = held_window();
    let id = send(&s, &machine, Origin::User);
    step_until(&mut h, "the start check", |h| {
        app(h).ui.start_check.open.is_some()
    });
    past_quiet(&mut h, &clock);
    h.get_by_role_and_label(Role::Button, start_check::NOT_NOW)
        .click();
    h.run_plan();
    // The person closes the message that offers the check again.
    h.get_by_role_and_label(Role::Button, toasts::CLOSE_NAME)
        .click();
    h.run_plan();
    assert!(
        h.query_by_role_and_label(Role::Button, start_check::OPEN_AGAIN)
            .is_none()
    );
    // The panel is the way back.
    open_panel(&mut h);
    h.get_by_label(panel::WAITING_CHECK);
    h.get_by_role_and_label(Role::Button, start_check::OPEN_AGAIN)
        .click();
    h.run_plan();
    step_until(&mut h, "the start check again", |h| {
        app(h).ui.start_check.open.is_some()
    });
    let open = app(&h).ui.start_check.open.as_ref().unwrap();
    assert_eq!(open.job, id);
    assert!(open.opened_by_itself.is_none(), "no quiet moment");
    runner(&s).cancel(id);
}

#[test]
fn a_folder_wait_offers_pick_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let spare = add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    let out = dir.path().join("picked");
    std::fs::create_dir_all(&out).unwrap();
    // The person's own pick fails first (no folder), then works.
    let picker = FakePicker::answering([dir.path().join("not-there"), out.clone()]);
    let p = picker.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(p));
    h.run_plan();
    // An agent's job: a message offers the picker; the person closes it.
    let agents = send(&s, &spare, Origin::Agent);
    step_until(&mut h, "the folder message", |h| {
        h.query_by_role_and_label(Role::Button, toasts::PICK_FOLDER)
            .is_some()
    });
    h.get_by_role_and_label(Role::Button, toasts::CLOSE_NAME)
        .click();
    h.run_plan();
    assert!(
        h.query_by_role_and_label(Role::Button, toasts::PICK_FOLDER)
            .is_none()
    );
    open_panel(&mut h);
    h.get_by_label(panel::WAITING_FOLDER);
    h.get_by_role_and_label(Role::Button, toasts::PICK_FOLDER)
        .click();
    h.run_plan();
    // The picker answered a folder that is not there: the job still
    // waits, and the panel still offers the picker.
    step_until(&mut h, "the failed pick", |_| {
        picker.kinds.lock().unwrap().len() == 1
    });
    h.run_plan();
    assert!(
        matches!(&job(&s, agents).state, JobState::Waiting(c) if c.reason == CheckReason::Folder)
    );
    app_mut(&mut h).ui.toasts.clear();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, toasts::PICK_FOLDER)
        .click();
    h.run_plan();
    step_until(&mut h, "the agent's job is written", |_| {
        job(&s, agents).state == JobState::Done
    });
    assert!(job(&s, agents).files[0].starts_with(&out));
    // The person's own job on a machine that always asks: the picker
    // opens at once; a failed pick leaves it waiting, and the panel
    // offers the picker again.
    {
        let mut g = s.lock().unwrap();
        let dir = g.config_dir.clone();
        let (fresh, written) = Machines::update(&dir, &g.machines, |m| {
            m.list.iter_mut().find(|m| m.id == spare).unwrap().save_to = SaveTo::Ask;
        });
        written.unwrap();
        g.machines = fresh;
    }
    picker
        .answers
        .lock()
        .unwrap()
        .extend([dir.path().join("not-there"), out.clone()]);
    let mine = send(&s, &spare, Origin::User);
    step_until(&mut h, "the person's first pick", |_| {
        picker.kinds.lock().unwrap().len() == 3
    });
    h.run_plan();
    assert!(
        matches!(&job(&s, mine).state, JobState::Waiting(c) if c.reason == CheckReason::Folder)
    );
    app_mut(&mut h).ui.toasts.clear();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, toasts::PICK_FOLDER)
        .click();
    h.run_plan();
    step_until(&mut h, "the person's job is written", |_| {
        job(&s, mine).state == JobState::Done
    });
}

#[test]
fn a_queued_job_that_finishes_later_says_sent() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let spare = add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    let out = dir.path().join("picked");
    std::fs::create_dir_all(&out).unwrap();
    let picker = FakePicker::answering([out.clone()]);
    let p = picker.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(p));
    // An agent's job waits for a folder on Spare.
    let agents = send(&s, &spare, Origin::Agent);
    app_mut(&mut h).ui.workspace = Workspace::Cut;
    h.run_plan();
    let doc = s.lock().unwrap().doc().id();
    app_mut(&mut h)
        .ui
        .cut
        .machine_pick
        .insert(doc, spare.clone());
    h.run_plan();
    // The agent's send was the document's last sent job so far.
    let rev = s.lock().unwrap().doc().last_sent_rev();
    // The person's send queues behind it.
    h.get_by_role_and_label(Role::Button, "Send to Spare")
        .click();
    h.run_plan();
    step_until(&mut h, "the send is queued", |h| {
        h.query_by_label(flatcraft::ui::QUEUED).is_some()
    });
    let mine = jobs(&s).into_iter().find(|j| j.id != agents).unwrap().id;
    assert_eq!(job(&s, mine).state, JobState::Queued);
    // Nothing went out yet: it is not the last sent job.
    assert_eq!(s.lock().unwrap().doc().last_sent_rev(), rev);
    app_mut(&mut h).ui.toasts.clear();
    // The agent's job gets its folder: both jobs are written.
    app_mut(&mut h).sends.ask_first(agents);
    h.run_plan();
    step_until(&mut h, "both jobs are written", |_| {
        jobs(&s).iter().all(|j| j.state == JobState::Done)
    });
    // The person's send says so, as an instant send does: the toast with
    // its file, and the document's last sent job.
    step_until(&mut h, "the Sent toast", |h| {
        app(h).ui.toasts.iter().any(|t| t.text.starts_with("Sent"))
    });
    let file = job(&s, mine).files[0].clone();
    let toast = app(&h)
        .ui
        .toasts
        .iter()
        .find(|t| t.text.starts_with("Sent"))
        .unwrap()
        .clone();
    assert_eq!(toast.reveal.as_ref(), Some(&file));
    let last = s.lock().unwrap().doc().last_sent().cloned().unwrap();
    assert_eq!(
        last.sent.as_ref().and_then(|r| r.files.first().cloned()),
        Some(file)
    );
    assert_eq!(s.lock().unwrap().doc().last_sent_rev(), rev + 1);
    // Once.
    for _ in 0..3 {
        h.step();
    }
    let sent = app(&h)
        .ui
        .toasts
        .iter()
        .filter(|t| t.text.starts_with("Sent"))
        .count();
    assert_eq!(sent, 1);
}

#[test]
fn the_panel_reads_what_the_runner_wrote_about_a_machine() {
    let (_d, s, mut h, _clock, machine, go) = held_window();
    let id = running_job(&mut h, &s, &machine);
    open_panel(&mut h);
    h.get_by_label("Pretends to cut and writes nothing");
    go.0.release();
    step_until(&mut h, "the job is done", |_| {
        job(&s, id).state == JobState::Done
    });
    h.run_plan();
    // The runner kept the machine's last use in machines.toml; the window
    // read it again.
    let remembered = {
        let g = s.lock().unwrap();
        g.machines.get(&machine).unwrap().remembered.clone()
    };
    assert!(remembered.last_used.is_some());
    assert_eq!(remembered.material_id.as_deref(), Some("cardstock"));
    assert!(
        h.query_all_by_label_contains("Last: Cardstock")
            .next()
            .is_some(),
        "the card names the last material"
    );
}
