//! The job runner: queues per machine, steps, the start check, stop and
//! failures, with scripted transports.

use crate::common;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use flatcraft_core::document::{Step, StepId, Tool};
use flatcraft_device::bytelog::ByteLog;
use flatcraft_device::gpgl::CheckedJob;
use flatcraft_device::{
    Checkpoint, PlotterProfile, PresetInfo, ProfileStore, RunControl, SendReport, Transport,
    TransportError,
};
use flatcraft_engine::cutlog::{self, JobEnd, Target};
use flatcraft_engine::jobs::runner::OutputFolder;
use flatcraft_engine::jobs::{
    Change, ChangeKind, CheckReason, FrozenJob, JobId, JobRunner, JobState, Joined, Payload,
    StepState, TransportFactory, freeze, snapshot_of,
};
use flatcraft_engine::machines::{EjectReason, Machine, MachineId, Machines};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{CommandError, Origin, Session};
use serde_json::json;

// ------------------------------------------------------------ the fake

/// What the scripted transports share with the test.
#[derive(Default)]
struct Script {
    state: Mutex<ScriptState>,
    cv: Condvar,
}

#[derive(Default)]
struct ScriptState {
    /// Every send that started: machine name, job name, bytes.
    sent: Vec<(String, String, Vec<u8>)>,
    /// Machines whose transports wait for a permit before each unit.
    gated: HashMap<String, usize>,
    /// Machines whose transport waits for a permit right now, with the
    /// unit it waits to do (1-based).
    blocked: HashMap<String, usize>,
    /// Machines whose next send fails after its first unit, with this text.
    fail: HashMap<String, String>,
    /// Machines whose next send ends without the plotter saying it is done
    /// (`end_confirmed` false).
    unconfirmed: std::collections::HashSet<String>,
    /// Machines whose next send ends with another writer saving an Eject
    /// mark for them.
    mark_after: std::collections::HashSet<String>,
    /// The Eject marks as saved now, by machine id.
    eject: HashMap<MachineId, EjectReason>,
}

#[derive(Clone, Default)]
struct Fake(Arc<Script>);

impl Fake {
    fn sent(&self) -> Vec<(String, String, Vec<u8>)> {
        self.0.state.lock().unwrap().sent.clone()
    }
    fn gate(&self, machine: &str) {
        self.0.state.lock().unwrap().gated.insert(machine.into(), 0);
    }
    fn release(&self, machine: &str, n: usize) {
        let mut st = self.0.state.lock().unwrap();
        *st.gated.get_mut(machine).unwrap() += n;
        self.0.cv.notify_all();
    }
    /// Waits until the transport of `machine` waits for the permit of
    /// unit `unit`.
    fn wait_blocked(&self, machine: &str, unit: usize) {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut st = self.0.state.lock().unwrap();
        while st.blocked.get(machine) != Some(&unit) {
            let now = Instant::now();
            assert!(now < deadline, "{machine} never waited for unit {unit}");
            st = self.0.cv.wait_timeout(st, deadline - now).unwrap().0;
        }
    }

    fn unconfirm_next(&self, machine: &str) {
        let mut st = self.0.state.lock().unwrap();
        st.unconfirmed.insert(machine.into());
    }

    /// At the end of the next send of `machine` another writer saves an
    /// Eject mark for it.
    fn mark_after_next(&self, machine: &str) {
        let mut st = self.0.state.lock().unwrap();
        st.mark_after.insert(machine.into());
    }

    fn fail_next(&self, machine: &str, why: &str) {
        let mut st = self.0.state.lock().unwrap();
        st.fail.insert(machine.into(), why.into());
    }
}

/// Units of work per send: a checkpoint before each.
const UNITS: usize = 2;

struct FakeTransport {
    script: Arc<Script>,
    machine: String,
    id: MachineId,
    folder: Option<PathBuf>,
}

impl Transport for FakeTransport {
    fn send_job(
        &mut self,
        job: &CheckedJob,
        name: &str,
        _log: &mut ByteLog,
        ctl: &mut dyn RunControl,
    ) -> Result<SendReport, TransportError> {
        let (fail, unconfirmed) = {
            let mut st = self.script.state.lock().unwrap();
            st.sent
                .push((self.machine.clone(), name.to_string(), job.bytes.clone()));
            (
                st.fail.remove(&self.machine),
                st.unconfirmed.remove(&self.machine),
            )
        };
        // Says it started, so a waiting test wakes up.
        ctl.progress(0.0);
        for k in 1..=UNITS {
            if ctl.checkpoint() == Checkpoint::Stop {
                return Err(TransportError::Stopped);
            }
            {
                let mut st = self.script.state.lock().unwrap();
                while st.gated.get(&self.machine) == Some(&0) {
                    st.blocked.insert(self.machine.clone(), k);
                    self.script.cv.notify_all();
                    st = self.script.cv.wait(st).unwrap();
                }
                st.blocked.remove(&self.machine);
                if let Some(n) = st.gated.get_mut(&self.machine) {
                    *n -= 1;
                }
            }
            if let Some(why) = &fail {
                return Err(TransportError::Io(why.clone()));
            }
            ctl.progress(k as f64 / UNITS as f64);
        }
        {
            let mut st = self.script.state.lock().unwrap();
            if st.mark_after.remove(&self.machine) {
                st.eject
                    .insert(self.id.clone(), EjectReason::StoppedBeforeHome);
            }
        }
        Ok(SendReport {
            files: self
                .folder
                .iter()
                .map(|f| f.join(format!("{name}.gpgl")))
                .collect(),
            bytes_sent: job.bytes.len(),
            end_confirmed: !unconfirmed,
        })
    }
}

impl TransportFactory for Fake {
    fn open(
        &self,
        machine: &Machine,
        _profile: &PlotterProfile,
        folder: Option<OutputFolder>,
        _estimate_s: f64,
    ) -> Result<Box<dyn Transport + Send>, TransportError> {
        Ok(Box::new(FakeTransport {
            script: Arc::clone(&self.0),
            machine: machine.name.clone(),
            id: machine.id.clone(),
            folder: folder.map(|f| f.shown),
        }))
    }

    fn eject_mark(&self, machine: &MachineId) -> Option<EjectReason> {
        self.0.state.lock().unwrap().eject.get(machine).copied()
    }
}

// ------------------------------------------------------------ setup

struct Bench {
    config: tempfile::TempDir,
    out: tempfile::TempDir,
    s: Session,
    fake: Fake,
    changed: Arc<(Mutex<u64>, Condvar)>,
}

fn preset(id: &str, name: &str) -> PresetInfo {
    PresetInfo {
        id: id.into(),
        name: name.into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: id == "test-machine",
        import_hint: None,
    }
}

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="20" y="20" width="30" height="30"/></svg>"#;
const SMALL: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="60" y="60" width="10" height="10"/></svg>"#;

/// A session whose machines are File Output, "Bench" and "Bench 2" (test
/// machines) and "Cricut" (an export machine), with the scripted
/// transports and a square on the mat.
fn bench() -> Bench {
    bench_with(|_| {}, true)
}

/// [`bench`] with the machines changed by `setup` before the session
/// loads them, on the scripted transports when `fake`, else the real ones.
fn bench_with(setup: impl FnOnce(&mut Machines), fake_transports: bool) -> Bench {
    let config = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let mut m = Machines::seeded(Some(out.path().to_path_buf()));
    let a = m.add(&preset("test-machine", "Bench"), false);
    let b = m.add(&preset("test-machine", "Bench 2"), false);
    assert_ne!(a, b);
    let cricut = m.add(&preset("cricut-design-space-svg", "Cricut"), true);
    // The export machine saves into the same folder.
    let export = m.list.iter_mut().find(|m| m.id == cricut).unwrap();
    export.save_to = Some(flatcraft_engine::machines::SaveTo::Remember(Some(
        out.path().to_path_buf(),
    )));
    setup(&mut m);
    m.save(config.path()).unwrap();
    let profiles = ProfileStore::load(config.path()).unwrap();
    let prefs = Preferences {
        developer: true,
        ..Preferences::default()
    };
    let mut s = Session::new(profiles, prefs, false, config.path().to_path_buf());
    let fake = Fake::default();
    if fake_transports {
        s.use_transports(Box::new(fake.clone()));
    }
    let changed = Arc::new((Mutex::new(0u64), Condvar::new()));
    let c = Arc::clone(&changed);
    s.jobs.on_change(Box::new(move || {
        *c.0.lock().unwrap() += 1;
        c.1.notify_all();
    }));
    s.execute(
        "object.import_svg",
        json!({ "svg": SQUARE, "name": "square" }),
        Origin::User,
    )
    .unwrap();
    Bench {
        config,
        out,
        s,
        fake,
        changed,
    }
}

impl Bench {
    fn machine(&self, name: &str) -> Machine {
        self.s
            .machines
            .list
            .iter()
            .find(|m| m.name == name)
            .unwrap_or_else(|| panic!("no machine {name}"))
            .clone()
    }

    fn doc_id(&self) -> u64 {
        self.s.doc().id()
    }

    /// The active document's job frozen for `machine`, named `name`.
    fn frozen(&self, machine: &str, name: &str) -> FrozenJob {
        let mut job = freeze(&self.s, self.doc_id(), &self.machine(machine), None, None)
            .unwrap_or_else(|e| panic!("freeze failed: {e}"));
        job.name = name.into();
        job
    }

    fn submit(&self, machine: &str, name: &str) -> JobId {
        self.s.jobs.submit(self.frozen(machine, name))
    }

    /// Adds a step after the first: `name`, with `tool`, and a small
    /// square for it to cut.
    fn add_step(&mut self, name: &str, tool: Tool) {
        let job = &mut self.s.doc_mut().document.job;
        let material = job.primary().material_id.clone();
        let mut step = Step::new(StepId(2), name, material);
        step.tool = tool;
        step.note = "Leave the mat in.".into();
        job.steps.push(step);
        let id = self
            .s
            .execute(
                "object.import_svg",
                json!({ "svg": SMALL, "name": "small" }),
                Origin::User,
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        self.s
            .execute(
                "object.set_step",
                json!({ "ids": [id], "step": 2 }),
                Origin::User,
            )
            .unwrap();
    }

    /// Adds `step` at the end of the job, with a small square for it to
    /// cut.
    fn push_step(&mut self, step: Step) {
        let id = step.id;
        self.s.doc_mut().document.job.steps.push(step);
        let object = self
            .s
            .execute(
                "object.import_svg",
                json!({ "svg": SMALL, "name": "small" }),
                Origin::User,
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        self.s
            .execute(
                "object.set_step",
                json!({ "ids": [object], "step": id.0 }),
                Origin::User,
            )
            .unwrap();
    }

    /// A blade step `id` named `name` in the material of the first step.
    fn blade_step(&self, id: u32, name: &str) -> Step {
        let material = self.s.doc().document.job.primary().material_id.clone();
        Step::new(StepId(id), name, material)
    }

    fn state(&self, id: JobId) -> JobState {
        self.s.jobs.get(id).expect("job is listed").state
    }

    /// Waits until `f` holds, woken by the runner's `on_change`.
    fn wait(&self, what: &str, f: impl Fn(&JobRunner) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        let (m, cv) = &*self.changed;
        let mut seen = m.lock().unwrap();
        loop {
            if f(&self.s.jobs) {
                return;
            }
            let now = Instant::now();
            assert!(
                now < deadline,
                "timed out waiting for {what}: {:#?}",
                self.s.jobs.jobs()
            );
            seen = cv.wait_timeout(seen, deadline - now).unwrap().0;
        }
    }

    fn wait_state(&self, id: JobId, what: &str, f: impl Fn(&JobState) -> bool) {
        self.wait(what, |r| r.get(id).is_some_and(|v| f(&v.state)));
    }

    /// Waits for the start check of step 0.
    fn wait_waiting(&self, id: JobId) -> flatcraft_engine::jobs::Check {
        self.wait_check(id, 0)
    }

    /// Waits for the start check of step `step` (0-based).
    fn wait_check(&self, id: JobId, step: usize) -> flatcraft_engine::jobs::Check {
        self.wait_state(
            id,
            "the start check",
            |s| matches!(s, JobState::Waiting(c) if c.step_index == step),
        );
        match self.state(id) {
            JobState::Waiting(c) => c,
            other => panic!("not waiting: {other:?}"),
        }
    }

    fn wait_done(&self, id: JobId) {
        self.wait_state(id, "done", |s| *s == JobState::Done);
    }

    fn log(&self) -> cutlog::CutLog {
        cutlog::read(self.config.path())
    }
}

fn steps(r: &JobRunner, id: JobId) -> Vec<StepState> {
    r.get(id).unwrap().steps.iter().map(|(_, s)| *s).collect()
}

// ------------------------------------------------------------ tests

#[test]
fn a_file_job_runs_without_a_check_and_lands_in_the_cut_log() {
    let b = bench();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (r, s2) = (Arc::clone(&b.s.jobs), Arc::clone(&seen));
    b.s.jobs.on_change(Box::new(move || {
        for v in r.jobs() {
            s2.lock().unwrap().push(v.state);
        }
    }));
    let file = b.machine("File Output");
    let id = b.submit("File Output", "tags");
    b.wait_done(id);
    assert!(
        !seen
            .lock()
            .unwrap()
            .iter()
            .any(|s| matches!(s, JobState::Waiting(_))),
        "a file job never waits for a check"
    );
    assert_eq!(b.fake.sent().len(), 1);
    let view = b.s.jobs.get(id).unwrap();
    assert_eq!(view.machine, file.id);
    assert_eq!(view.machine_name, "File Output");
    assert_eq!(view.files.len(), 1);
    assert!(!b.s.jobs.busy());

    let log = b.log();
    assert_eq!(log.entries.len(), 1);
    let e = &log.entries[0];
    assert_eq!(e.machine_id.as_ref(), Some(&file.id));
    assert_eq!(e.machine.as_deref(), Some("File Output"));
    assert_eq!(e.end, Some(JobEnd::Done));
    assert_eq!(e.steps.len(), 1);
    assert_eq!(e.steps[0].state, StepState::Done);
    assert_eq!(e.steps[0].tool, Tool::Blade);
    assert_eq!(
        e.target,
        Target::File {
            files: view.files.clone()
        }
    );
    // The machine remembers what it was used with.
    let m = Machines::read(b.config.path()).unwrap();
    let r = &m.get(&file.id).unwrap().remembered;
    assert!(r.last_used.is_some());
    assert_eq!(r.material_id.as_deref(), Some(e.material_id.as_str()));
    assert_eq!(r.mat_id.as_deref(), Some(e.mat_id.as_str()));
    assert_eq!(r.tool, Some(Tool::Blade));
}

#[test]
fn a_knife_job_waits_for_the_start_check() {
    let b = bench();
    let id = b.submit("Bench", "rocket");
    let check = b.wait_waiting(id);
    assert_eq!(check.reason, CheckReason::Start);
    assert_eq!(check.job, "rocket");
    assert_eq!(check.machine, "Bench");
    assert!(check.connected);
    assert_eq!((check.step_index, check.step_count), (0, 1));
    assert!(b.s.jobs.busy());
    assert!(b.fake.sent().is_empty(), "nothing moves before the check");
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_done(id);
    assert_eq!(b.fake.sent().len(), 1);
}

#[test]
fn two_steps_wait_between_steps_and_hold_the_machine() {
    let mut b = bench();
    b.add_step("Draw", Tool::Blade);
    let first = b.submit("Bench", "two-steps");
    let check = b.wait_waiting(first);
    assert_eq!((check.step_index, check.step_count), (0, 2));
    // A second job on the same machine waits behind both steps.
    b.s.doc_mut().document.job.steps.truncate(1);
    let second = b.submit("Bench", "after");
    b.s.jobs.start(first, Origin::User, false).unwrap();
    let check = b.wait_check(first, 1);
    assert_eq!(check.reason, CheckReason::NextStep);
    assert_eq!((check.step_index, check.step_name.as_str()), (1, "Draw"));
    assert_eq!(check.note, "Leave the mat in.");
    assert!(check.mat_stays_loaded);
    assert_eq!(b.state(second), JobState::Queued);
    assert_eq!(b.fake.sent().len(), 1);
    assert_eq!(
        steps(&b.s.jobs, first),
        [StepState::Done, StepState::Pending]
    );

    b.s.jobs.start(first, Origin::User, false).unwrap();
    b.wait_done(first);
    let check = b.wait_waiting(second);
    assert_eq!(check.reason, CheckReason::Start);
    let sent = b.fake.sent();
    assert_eq!(
        sent.len(),
        2,
        "both steps of the first job ran before the second job"
    );
    // Each step is its own run, named after the job and the step.
    assert_eq!(sent[0].1, "two-steps-1-Step_1");
    assert_eq!(sent[1].1, "two-steps-2-Draw");
}

#[test]
fn two_machines_run_in_parallel() {
    let b = bench();
    b.fake.gate("Bench");
    b.fake.gate("Bench 2");
    let one = b.submit("Bench", "one");
    let two = b.submit("Bench 2", "two");
    b.wait_waiting(one);
    b.wait_waiting(two);
    b.s.jobs.start(one, Origin::User, false).unwrap();
    b.s.jobs.start(two, Origin::User, false).unwrap();
    // Both machines are sending at once: neither finished its first unit.
    b.wait("both sending", |_| b.fake.sent().len() == 2);
    for id in [one, two] {
        assert!(matches!(b.state(id), JobState::Running { .. }));
    }
    b.fake.release("Bench", UNITS);
    b.fake.release("Bench 2", UNITS);
    b.wait_done(one);
    b.wait_done(two);
}

#[test]
fn the_check_names_the_pen_to_blade_change() {
    let mut b = bench();
    b.s.doc_mut().document.job.primary_mut().tool = Tool::Pen;
    b.add_step("Cut", Tool::Blade);
    let id = b.submit("Bench", "card");
    let check = b.wait_waiting(id);
    assert_eq!(
        check.tool,
        flatcraft_engine::jobs::ToolLine::Pen { name: None }
    );
    b.s.jobs.start(id, Origin::User, false).unwrap();
    let check = b.wait_check(id, 1);
    let setting = check
        .tool
        .setting()
        .expect("the blade has a setting")
        .to_string();
    assert!(
        check.hand_actions.contains(&format!(
            "Take out the pen and put in the blade (set to {setting})."
        )),
        "{:?}",
        check.hand_actions
    );
}

const AGENT_REFUSAL: &str = "The person has to start this at the FlatCraft window. They can turn on 'Allow agents to start jobs' in the preferences.";

#[test]
fn an_agent_cannot_start_without_the_preference() {
    let b = bench();
    let id = b.submit("Bench", "rocket");
    b.wait_waiting(id);
    assert_eq!(
        b.s.jobs.start(id, Origin::Agent, false),
        Err(CommandError::Refused(AGENT_REFUSAL.into()))
    );
    assert!(matches!(b.state(id), JobState::Waiting(_)));
    assert!(b.fake.sent().is_empty());
}

#[test]
fn an_agent_can_start_and_continue_with_the_preference() {
    let mut b = bench();
    b.add_step("Draw", Tool::Blade);
    let id = b.submit("Bench", "rocket");
    b.wait_waiting(id);
    b.s.jobs.start(id, Origin::Agent, true).unwrap();
    let check = b.wait_check(id, 1);
    assert_eq!(check.reason, CheckReason::NextStep);
    assert_eq!(
        b.s.jobs.start(id, Origin::Agent, false),
        Err(CommandError::Refused(AGENT_REFUSAL.into())),
        "continuing is a start too"
    );
    b.s.jobs.start(id, Origin::Agent, true).unwrap();
    b.wait_done(id);
    assert_eq!(b.fake.sent().len(), 2);
}

#[test]
fn stop_drops_the_remaining_steps() {
    let mut b = bench();
    b.add_step("Draw", Tool::Blade);
    b.fake.gate("Bench");
    let id = b.submit("Bench", "rocket");
    b.wait_waiting(id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_state(id, "running", |s| matches!(s, JobState::Running { .. }));
    b.s.jobs.stop(id);
    // The transport finishes its unit and stops at the next checkpoint.
    b.fake.release("Bench", 1);
    b.wait_state(id, "stopped", |s| *s == JobState::Stopped);
    assert_eq!(
        steps(&b.s.jobs, id),
        [StepState::Stopped, StepState::Pending]
    );
    assert_eq!(b.fake.sent().len(), 1, "the second step never runs");
    assert!(!b.s.jobs.busy());
    let log = b.log();
    assert_eq!(log.entries.len(), 1);
    assert_eq!(log.entries[0].end, Some(JobEnd::Stopped));
    // A stop is no failure: the next job waits with a plain start.
    b.s.doc_mut().document.job.steps.truncate(1);
    let next = b.submit("Bench", "next");
    assert_eq!(b.wait_waiting(next).reason, CheckReason::Start);
}

/// The markers of the session log, oldest first.
fn markers(r: &JobRunner) -> Vec<flatcraft_engine::jobs::log::JobMarker> {
    use flatcraft_engine::jobs::log::LogRow;
    r.with_log(|l| {
        l.rows()
            .filter_map(|(_, row)| match row {
                LogRow::Marker(m) => Some(m.clone()),
                LogRow::Bytes { .. } => None,
            })
            .collect()
    })
}

#[test]
fn a_stopped_job_ends_its_markers_stopped() {
    use flatcraft_engine::jobs::log::{MarkerEdge, MarkerEnd};
    let b = bench();
    b.fake.gate("Bench");
    let id = b.submit("Bench", "rocket");
    b.wait_waiting(id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_state(id, "running", |s| matches!(s, JobState::Running { .. }));
    b.s.jobs.stop(id);
    b.fake.release("Bench", 1);
    b.wait_state(id, "stopped", |s| *s == JobState::Stopped);
    let m = markers(&b.s.jobs);
    assert_eq!(
        m.iter().map(|m| (m.job, m.edge)).collect::<Vec<_>>(),
        [
            (id, MarkerEdge::Start),
            (id, MarkerEdge::End(MarkerEnd::Stopped))
        ]
    );
    assert_eq!(m[0].machine, "Bench");
    assert_eq!(m[0].machine_id, b.machine("Bench").id);
}

#[test]
fn a_job_without_bytes_writes_no_marker() {
    let b = bench_with(|_| {}, false);
    let id = b.submit("Cricut", "tags");
    b.wait_done(id);
    assert!(markers(&b.s.jobs).is_empty());
    assert!(b.s.jobs.with_log(|l| l.is_empty()));
}

#[test]
fn stop_between_steps_ends_the_job() {
    let mut b = bench();
    b.add_step("Draw", Tool::Blade);
    let id = b.submit("Bench", "rocket");
    b.wait_waiting(id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    assert_eq!(b.wait_check(id, 1).reason, CheckReason::NextStep);
    b.s.jobs.stop(id);
    b.wait_state(id, "stopped", |s| *s == JobState::Stopped);
    assert_eq!(steps(&b.s.jobs, id), [StepState::Done, StepState::Pending]);
    assert_eq!(b.fake.sent().len(), 1);
}

#[test]
fn pause_and_resume_on_a_knife_machine_asks_again() {
    let b = bench();
    b.fake.gate("Bench");
    let id = b.submit("Bench", "rocket");
    b.wait_waiting(id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_state(id, "running", |s| matches!(s, JobState::Running { .. }));
    b.s.jobs.pause(id);
    assert!(matches!(b.state(id), JobState::Paused { .. }));
    b.fake.release("Bench", 1);
    b.s.jobs.resume(id).unwrap();
    let check = b.wait_waiting(id);
    assert_eq!(check.reason, CheckReason::Resume);
    assert_eq!(
        b.s.jobs.start(id, Origin::Agent, false),
        Err(CommandError::Refused(AGENT_REFUSAL.into()))
    );
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.fake.release("Bench", 1);
    b.wait_done(id);
    assert_eq!(
        b.fake.sent().len(),
        1,
        "a resume goes on, it does not send again"
    );
}

#[test]
fn a_resume_check_repeats_the_steps_note() {
    let mut b = bench();
    b.s.doc_mut().document.job.steps[0].note = "Peel the backing first.".into();
    b.fake.gate("Bench");
    let id = b.submit("Bench", "rocket");
    b.wait_waiting(id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_state(id, "running", |s| matches!(s, JobState::Running { .. }));
    b.s.jobs.pause(id);
    b.fake.release("Bench", 1);
    b.s.jobs.resume(id).unwrap();
    let check = b.wait_waiting(id);
    assert_eq!(check.reason, CheckReason::Resume);
    // The note is the first hand action: it is said again at a resume,
    // and nothing else is (the step goes on as it was).
    assert_eq!(
        check.hand_actions,
        vec!["Peel the backing first.".to_string()]
    );
    assert!(check.machine_changes.is_empty());
    b.s.jobs.stop(id);
    b.fake.release("Bench", UNITS);
}

#[test]
fn cancel_removes_a_queued_job() {
    let b = bench();
    let first = b.submit("Bench", "first");
    let second = b.submit("Bench", "second");
    b.wait_waiting(first);
    b.s.jobs.cancel(second);
    assert_eq!(b.state(second), JobState::Cancelled);
    b.s.jobs.cancel(first);
    assert_eq!(b.state(first), JobState::Cancelled);
    assert!(!b.s.jobs.busy());
    assert!(b.fake.sent().is_empty());
    assert!(b.log().entries.is_empty(), "a cancelled job never ran");
}

#[test]
fn a_failed_knife_job_makes_the_next_job_wait_with_the_reason() {
    let b = bench();
    b.fake.fail_next("Bench", "The cable came loose.");
    let first = b.submit("Bench", "first");
    b.wait_waiting(first);
    b.s.jobs.start(first, Origin::User, false).unwrap();
    b.wait_state(first, "failed", |s| matches!(s, JobState::Failed(_)));
    assert_eq!(
        b.state(first),
        JobState::Failed("The cable came loose.".into())
    );
    assert_eq!(steps(&b.s.jobs, first), [StepState::Failed]);
    let second = b.submit("Bench", "second");
    let check = b.wait_waiting(second);
    assert_eq!(
        check.reason,
        CheckReason::AfterFailure("The cable came loose.".into())
    );
    let log = b.log();
    assert_eq!(
        log.entries[0].end,
        Some(JobEnd::Failed {
            reason: "The cable came loose.".into()
        })
    );
}

#[test]
fn a_failed_file_job_does_not_block_the_next() {
    let b = bench();
    b.fake.fail_next("File Output", "The disk is full.");
    let first = b.submit("File Output", "first");
    let second = b.submit("File Output", "second");
    b.wait_state(first, "failed", |s| matches!(s, JobState::Failed(_)));
    b.wait_done(second);
    assert_eq!(b.fake.sent().len(), 2);
}

#[test]
fn a_failed_plan_fails_the_job_and_sends_nothing() {
    let mut b = bench();
    // A document with nothing to cut cannot be planned.
    let doc = b.doc_id();
    let objects: Vec<u64> = b.s.doc().document.objects.iter().map(|o| o.id.0).collect();
    b.s.execute("object.delete", json!({ "ids": objects }), Origin::User)
        .unwrap();
    let machine = b.machine("File Output");
    let snap = snapshot_of(&b.s, doc).unwrap();
    let m = machine.clone();
    let id = b.s.jobs.submit_preparing(
        "empty".into(),
        machine.id.clone(),
        Origin::User,
        Joined::default(),
        Box::new(move || freeze(&snap, doc, &m, None, None)),
    );
    b.wait_state(id, "failed", |s| matches!(s, JobState::Failed(_)));
    assert!(b.fake.sent().is_empty());
    assert!(b.log().entries.is_empty());
}

#[test]
fn the_job_sends_the_revision_seen_at_the_click() {
    let mut b = bench();
    let doc = b.doc_id();
    let machine = b.machine("File Output");
    let at_click = b.frozen("File Output", "click");
    // The click: a snapshot; the plan runs later, on a worker.
    let snap = snapshot_of(&b.s, doc).unwrap();
    // The document changes before the plan runs.
    b.s.execute(
        "object.import_svg",
        json!({ "svg": SMALL, "name": "late" }),
        Origin::User,
    )
    .unwrap();
    let later = b.frozen("File Output", "later");
    let m = machine.clone();
    let id = b.s.jobs.submit_preparing(
        "click".into(),
        machine.id.clone(),
        Origin::User,
        Joined::default(),
        Box::new(move || freeze(&snap, doc, &m, None, None)),
    );
    b.wait_done(id);
    let bytes = |j: &FrozenJob| match &j.steps[0].payload {
        Payload::Commands(c) => c.bytes.clone(),
        other => panic!("not GPGL: {other:?}"),
    };
    let sent = b.fake.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].2,
        bytes(&at_click),
        "the job is the one of the click"
    );
    assert_ne!(sent[0].2, bytes(&later));
}

#[test]
fn test_machine_cuts_are_never_last_good_or_asked_about() {
    let mut b = bench();
    let id = b.submit("Bench", "rocket");
    b.wait_waiting(id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_done(id);
    let log = b.log();
    assert_eq!(log.entries.len(), 1);
    let e = log.entries[0].clone();
    assert_eq!(e.target, Target::Test);
    assert!(!cutlog::asks_after(&e.target));
    assert!(log.to_rate(&e.material_id).is_none());
    assert!(!log.has_cut(&b.s.materials.data, &e.material_id));
    assert!(log.last_time(&e.material_id).is_none());
    // It cannot be rated either, so it never becomes the last good cut.
    assert!(common::rate_all(&mut b.s, &e.id, true, "").is_err());
    assert!(b.log().last_good(&e.material_id).is_none());
}

#[test]
fn the_first_check_compares_with_what_the_machine_remembers() {
    let mut b = bench_with(
        |m| {
            let bench = m.list.iter_mut().find(|m| m.name == "Bench").unwrap();
            let r = &mut bench.remembered;
            r.tool = Some(Tool::Pen);
            r.material_id = Some("adhesive-vinyl-permanent".into());
            r.mat_id = Some("mat-12x24".into());
        },
        true,
    );
    b.s.doc_mut().document.job.primary_mut().material_id = "copy-paper".into();
    let vinyl = common::resolved(&b.s, "adhesive-vinyl-permanent").name;
    let paper = common::resolved(&b.s, "copy-paper").name;
    let id = b.submit("Bench", "rocket");
    let check = b.wait_waiting(id);
    // The machine remembers another mat: it comes out for this one.
    let to = check.mat.clone();
    assert_ne!(to, "Mat 12x24");
    assert_eq!(
        check.hand_actions,
        [
            "Take out the pen and put in the blade (set to 2).".to_string(),
            format!("Load {paper} instead of {vinyl}."),
            format!("Unload the mat, then load it again with {to}."),
        ]
    );
    assert!(
        check.machine_changes.is_empty(),
        "the machine remembers no force"
    );
    // After the job, the machine remembers this one, and the next job
    // with the same setup has nothing to change.
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_done(id);
    let next = b.submit("Bench", "again");
    let again = b.wait_waiting(next);
    // The same mat as remembered: no mat line.
    assert!(again.hand_actions.is_empty(), "{:?}", again.hand_actions);
    assert!(
        again.machine_changes.is_empty(),
        "{:?}",
        again.machine_changes
    );
    let r = Machines::read(b.config.path()).unwrap();
    let r = &r
        .list
        .iter()
        .find(|m| m.name == "Bench")
        .unwrap()
        .remembered;
    assert_eq!(r.blade.as_deref(), Some("2"));
    assert_eq!(r.material_id.as_deref(), Some("copy-paper"));
}

#[test]
fn a_blade_setting_change_is_named() {
    let mut b = bench_with(
        |m| {
            let bench = m.list.iter_mut().find(|m| m.name == "Bench").unwrap();
            bench.remembered.tool = Some(Tool::Blade);
            bench.remembered.blade = Some("1".into());
        },
        true,
    );
    b.s.doc_mut().document.job.primary_mut().tool = Tool::Blade;
    let id = b.submit("Bench", "rocket");
    let check = b.wait_waiting(id);
    assert_eq!(
        check.hand_actions,
        ["Turn the blade cap from 1 to 2.".to_string()]
    );
    let mut b2 = bench();
    b2.s.doc_mut().document.job.primary_mut().tool = Tool::Blade;
    b2.add_step("Draw", Tool::Pen);
    let id = b2.submit("Bench", "card");
    b2.wait_waiting(id);
    b2.s.jobs.start(id, Origin::User, false).unwrap();
    let check = b2.wait_check(id, 1);
    assert_eq!(
        check.hand_actions,
        [
            "Leave the mat in.".to_string(),
            "Take out the blade and put in the pen.".to_string(),
            "Leave the mat in the machine.".to_string(),
        ]
    );
    assert_eq!(
        check.tool,
        flatcraft_engine::jobs::ToolLine::Pen { name: None }
    );
}

#[test]
fn an_export_job_writes_one_file_without_a_check() {
    let b = bench_with(|_| {}, false);
    let id = b.submit("Cricut", "tags");
    b.wait_done(id);
    let view = b.s.jobs.get(id).unwrap();
    assert_eq!(view.files, [b.out.path().join("tags.svg")]);
    let svg = std::fs::read_to_string(&view.files[0]).unwrap();
    assert!(svg.contains("<svg"), "{svg}");
    assert!(
        svg.contains("1 Step 1"),
        "the layer is named after the step"
    );
    // A second send never replaces the first file.
    let again = b.submit("Cricut", "tags");
    b.wait_done(again);
    assert_eq!(
        b.s.jobs.get(again).unwrap().files,
        [b.out.path().join("tags-2.svg")]
    );
    let log = b.log();
    assert_eq!(log.entries.len(), 2);
    assert_eq!(
        log.entries[0].target,
        Target::File {
            files: view.files.clone()
        }
    );
}

#[test]
fn file_output_writes_through_the_real_transport() {
    let b = bench_with(|_| {}, false);
    let id = b.submit("File Output", "tags");
    b.wait_done(id);
    let files = b.s.jobs.get(id).unwrap().files;
    assert_eq!(files[0], b.out.path().join("tags.gpgl"));
    let bytes = std::fs::read(&files[0]).unwrap();
    assert!(bytes.ends_with(b"H\x03"), "a complete job ends with H");
    flatcraft_device::gpgl::check_safe(&bytes).unwrap();
}

#[test]
fn a_file_machine_that_asks_writes_nothing_without_a_folder() {
    let b = bench_with(
        |m| m.list[0].save_to = Some(flatcraft_engine::machines::SaveTo::Ask),
        false,
    );
    let job = b.frozen("File Output", "tags");
    assert_eq!(job.folder, None);
    let id = b.s.jobs.submit(job);
    // It waits for the person to pick a folder.
    b.wait_state(
        id,
        "waiting for a folder",
        |s| matches!(s, JobState::Waiting(c) if c.reason == CheckReason::Folder),
    );
    b.s.jobs.cancel(id);
    b.wait_state(id, "cancelled", |s| matches!(s, JobState::Cancelled));
    assert!(std::fs::read_dir(b.out.path()).unwrap().next().is_none());
}

#[test]
fn every_job_state_serializes_for_agents() {
    let b = bench();
    b.fake.fail_next("File Output", "The disk is full.");
    let failed = b.submit("File Output", "first");
    b.wait_state(failed, "failed", |s| matches!(s, JobState::Failed(_)));
    let waiting = b.submit("Bench", "rocket");
    b.wait_waiting(waiting);
    let v = serde_json::to_value(b.s.jobs.get(failed).unwrap()).unwrap();
    assert_eq!(
        v["state"],
        json!({ "state": "failed", "detail": "The disk is full." })
    );
    let v = serde_json::to_value(b.s.jobs.get(waiting).unwrap()).unwrap();
    assert_eq!(v["state"]["state"], "waiting");
    assert_eq!(v["state"]["detail"]["reason"], json!({ "kind": "start" }));
    assert_eq!(v["state"]["detail"]["tool"]["kind"], "blade");
    assert_eq!(v["steps"], json!([["Step 1", "pending"]]));
    serde_json::to_value(b.s.jobs.jobs()).unwrap();
}

#[test]
fn a_preparing_job_keeps_the_origin_of_the_click() {
    let b = bench();
    let doc = b.doc_id();
    let machine = b.machine("File Output");
    let snap = snapshot_of(&b.s, doc).unwrap();
    let m = machine.clone();
    let id = b.s.jobs.submit_preparing(
        "agent".into(),
        machine.id.clone(),
        Origin::Agent,
        Joined::default(),
        Box::new(move || freeze(&snap, doc, &m, None, None)),
    );
    b.wait_done(id);
    assert_eq!(b.s.jobs.get(id).unwrap().origin, Origin::Agent);
    let own = b.submit("File Output", "mine");
    b.wait_done(own);
    assert_eq!(b.s.jobs.get(own).unwrap().origin, Origin::User);
}

#[test]
fn a_pause_after_the_last_checkpoint_ends_with_its_step() {
    let mut b = bench();
    b.add_step("Draw", Tool::Blade);
    b.fake.gate("Bench");
    let id = b.submit("Bench", "rocket");
    b.wait_waiting(id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    // The last unit of step 1 is under way: its checkpoint has passed.
    b.fake.release("Bench", 1);
    b.fake.wait_blocked("Bench", UNITS);
    b.s.jobs.pause(id);
    assert!(matches!(b.state(id), JobState::Paused { .. }));
    b.fake.release("Bench", 1);
    // Step 1 finishes; step 2 waits for its check and then runs.
    b.wait_check(id, 1);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.fake.release("Bench", UNITS);
    b.wait_done(id);
    assert_eq!(steps(&b.s.jobs, id), [StepState::Done, StepState::Done]);
}

#[test]
fn a_cancel_right_after_the_pick_is_not_lost() {
    let b = bench();
    let once = std::sync::atomic::AtomicBool::new(true);
    b.s.jobs.set_pick_hook(move |r, id| {
        if once.swap(false, std::sync::atomic::Ordering::SeqCst) {
            r.cancel(id);
        }
    });
    let first = b.submit("Bench", "first");
    let second = b.submit("Bench", "second");
    // The worker moved on to the second job, so it is done with the first.
    b.wait_waiting(second);
    assert_eq!(b.state(first), JobState::Cancelled);
    assert!(b.fake.sent().is_empty());
}

#[test]
fn a_panicking_listener_does_not_block_the_machine() {
    let b = bench();
    b.s.jobs.on_change(Box::new(|| {
        if std::thread::current()
            .name()
            .is_some_and(|n| n.starts_with("jobs "))
        {
            panic!("a broken listener");
        }
    }));
    let first = b.submit("File Output", "first");
    b.wait_done(first);
    let second = b.submit("File Output", "second");
    b.wait_done(second);
    assert_eq!(b.fake.sent().len(), 2);
}

#[test]
fn the_cut_log_entry_names_the_job_picture() {
    let b = bench();
    let id = b.submit("File Output", "tags");
    b.wait_done(id);
    let log = b.log();
    let e = &log.entries[0];
    assert!(e.thumbnail.is_some(), "{e:?}");
    let file = cutlog::thumbnail_path(b.config.path(), e).unwrap();
    assert!(file.starts_with(b.config.path().join(cutlog::THUMBNAIL_DIR)));
    let png = std::fs::read(&file).unwrap();
    assert!(png.starts_with(b"\x89PNG"), "the picture is a PNG");
    assert_eq!(png, *b.s.jobs.get(id).unwrap().thumbnail);
}

/// The share of the pixels of `png` that are in the ink of a design
/// without a colour (the grid and the edge are lighter), and its size.
fn ink_share(png: &[u8]) -> (f64, [u32; 2]) {
    let p = tiny_skia::Pixmap::decode_png(png).unwrap();
    let ink = p
        .pixels()
        .iter()
        .filter(|c| c.red().max(c.green()).max(c.blue()) < 0x40)
        .count();
    (
        ink as f64 / p.pixels().len() as f64,
        [p.width(), p.height()],
    )
}

/// A person has to know the job by its picture, also in a large window:
/// 1024 pixels, with lines as thick for their picture as the 320 pixels
/// of earlier versions had them, not hair-thin.
#[test]
fn the_job_picture_is_large_and_its_lines_keep_their_share() {
    let b = bench();
    let id = b.submit("File Output", "tags");
    b.wait_done(id);
    let (large, size) = ink_share(&b.s.jobs.get(id).unwrap().thumbnail);
    assert_eq!(size[0].max(size[1]), 1024);
    let doc = &b.s.doc().document;
    let plotter = b.s.profiles.plotter(&doc.job.plotter_id).unwrap();
    let small = flatcraft_engine::preview::render_document_png(
        &plotter,
        doc,
        320,
        b.s.prefs.mat_color_light,
    )
    .unwrap();
    let (small, _) = ink_share(&small);
    assert!(small > 0.0);
    assert!(
        (0.8..1.3).contains(&(large / small)),
        "{large} of the large picture, {small} of the small one"
    );
}

#[test]
fn stop_all_stops_the_running_step_and_drops_the_queue() {
    let b = bench();
    b.fake.gate("Bench");
    let running = b.submit("Bench", "rocket");
    let queued = b.submit("Bench", "behind");
    b.wait_waiting(running);
    b.s.jobs.start(running, Origin::User, false).unwrap();
    b.fake.wait_blocked("Bench", 1);
    assert!(b.s.jobs.busy());
    assert_eq!(b.s.jobs.unfinished(), 2);
    b.s.jobs.stop_all();
    // The queued job is dropped at once; the running step stops at its
    // next checkpoint.
    assert_eq!(b.state(queued), JobState::Cancelled);
    b.fake.release("Bench", 1);
    b.wait_state(running, "stopped", |s| *s == JobState::Stopped);
    b.wait("nothing left", |r| !r.busy());
    assert_eq!(b.s.jobs.unfinished(), 0);
    let sent: Vec<String> = b.fake.sent().into_iter().map(|(_, n, _)| n).collect();
    assert!(!sent.contains(&"behind".to_string()), "{sent:?}");
}

#[test]
fn a_knife_is_at_work_only_while_a_knife_job_runs_or_pauses() {
    let b = bench();
    assert!(!b.s.jobs.knife_at_work());
    b.fake.gate("Bench");
    let id = b.submit("Bench", "rocket");
    b.wait_waiting(id);
    // Waiting at its check: the knife does not move yet.
    assert!(!b.s.jobs.knife_at_work());
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.fake.wait_blocked("Bench", 1);
    assert!(b.s.jobs.knife_at_work());
    b.s.jobs.pause(id);
    b.wait_state(id, "paused", |s| matches!(s, JobState::Paused { .. }));
    assert!(b.s.jobs.knife_at_work());
    // Resume on a plotter shows its check again: the step is half done,
    // so the hold stays.
    b.s.jobs.resume(id).unwrap();
    b.wait_state(
        id,
        "at its resume check",
        |s| matches!(s, JobState::Waiting(c) if c.reason == CheckReason::Resume),
    );
    assert!(b.s.jobs.knife_at_work(), "a half-done step holds");
    b.s.jobs.stop(id);
    b.fake.release("Bench", UNITS);
    b.wait("nothing left", |r| !r.busy());
    assert!(!b.s.jobs.knife_at_work());
    // A file job never counts.
    b.fake.gate("Cricut");
    let export = b.submit("Cricut", "export");
    b.wait_state(export, "running", |s| matches!(s, JobState::Running { .. }));
    assert!(!b.s.jobs.knife_at_work());
    b.fake.release("Cricut", UNITS);
    b.wait_done(export);
}

#[test]
fn no_agent_command_quits_the_app() {
    for c in flatcraft_engine::registry::all() {
        let id = c.id();
        assert!(
            !["quit", "exit", "shutdown", "terminate", "app."]
                .iter()
                .any(|w| id.contains(w)),
            "{id} could quit the app"
        );
    }
}

#[test]
fn a_job_keeps_its_display_name_with_spaces_and_umlauts() {
    let mut b = bench_with(|_| {}, false);
    let project = b
        .config
        .path()
        .join("Geschenkanhänger Rocket tags.flatcraft");
    b.s.execute("project.save", json!({ "path": project }), Origin::User)
        .unwrap();
    let job = freeze(&b.s, b.doc_id(), &b.machine("File Output"), None, None).unwrap();
    assert_eq!(job.name, "Geschenkanhänger Rocket tags");
    let id = b.s.jobs.submit(job);
    b.wait_done(id);
    let view = b.s.jobs.get(id).unwrap();
    // Every text shows the name as it is; only the file name is made safe.
    assert_eq!(view.name, "Geschenkanhänger Rocket tags");
    assert_eq!(
        view.files[0],
        b.out.path().join("Geschenkanhaenger_Rocket_tags.gpgl")
    );
    let reply =
        b.s.execute("jobs.get", json!({ "id": id.0 }), Origin::Agent)
            .unwrap();
    assert_eq!(reply["name"], "Geschenkanhänger Rocket tags");
}

#[test]
fn a_knife_is_at_work_between_the_steps_of_a_job() {
    let mut b = bench();
    b.add_step("Draw", Tool::Blade);
    let id = b.submit("Bench", "two-steps");
    b.wait_waiting(id);
    assert!(!b.s.jobs.knife_at_work(), "nothing has moved yet");
    b.s.jobs.start(id, Origin::User, false).unwrap();
    let check = b.wait_check(id, 1);
    assert_eq!(check.reason, CheckReason::NextStep);
    // The material is in the machine: the computer stays awake.
    assert!(b.s.jobs.knife_at_work());
    b.s.jobs.cancel(id);
    b.wait("nothing left", |r| !r.busy());
    assert!(!b.s.jobs.knife_at_work());
}

/// A job queued for a machine that was removed in between (an agent's
/// send racing Manage machines) sends and writes nothing.
#[test]
fn a_job_for_a_removed_machine_sends_nothing() {
    let b = bench_with(|_| {}, false);
    let job = b.frozen("File Output", "late");
    let id = b.machine("File Output").id;
    let (_, written) =
        flatcraft_engine::machines::Machines::update(b.config.path(), &b.s.machines, |m| {
            m.remove(&id)
        });
    written.unwrap();
    let job = b.s.jobs.submit(job);
    b.wait_state(job, "failed", |s| {
        *s == JobState::Failed(flatcraft_engine::jobs::runner::MACHINE_GONE.into())
    });
    assert!(std::fs::read_dir(b.out.path()).unwrap().next().is_none());
}

// ------------------------------------------------------------ the pause between steps

/// Every state the job of `id` goes through from now on.
fn record_states(b: &Bench, id: JobId) -> Arc<Mutex<Vec<JobState>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (r, s2) = (Arc::clone(&b.s.jobs), Arc::clone(&seen));
    b.s.jobs.on_change(Box::new(move || {
        if let Some(v) = r.get(id) {
            s2.lock().unwrap().push(v.state);
        }
    }));
    seen
}

#[test]
fn pause_card_lists_hand_actions_in_order() {
    let mut b = bench();
    b.s.doc_mut().document.job.primary_mut().tool = Tool::Pen;
    let vinyl = common::resolved(&b.s, "adhesive-vinyl-permanent").name;
    let mut two = b.blade_step(2, "Cut");
    two.material_id = "adhesive-vinyl-permanent".into();
    two.blade_setting = Some(3);
    two.note = "Weed the art and put on transfer tape.".into();
    b.push_step(two);
    let mut three = b.blade_step(3, "Deep cut");
    three.material_id = "adhesive-vinyl-permanent".into();
    three.blade_setting = Some(6);
    b.push_step(three);
    let id = b.submit("Bench", "sticker");
    b.wait_waiting(id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    let check = b.wait_check(id, 1);
    assert_eq!(
        check.hand_actions,
        [
            "Weed the art and put on transfer tape.".to_string(),
            "Take out the pen and put in the blade (set to 3).".to_string(),
            format!("The sheet is now {vinyl}."),
            "Leave the mat in the machine.".to_string(),
        ]
    );
    b.s.jobs.start(id, Origin::User, false).unwrap();
    let check = b.wait_check(id, 2);
    assert_eq!(
        check.hand_actions,
        [
            "Turn the blade cap from 3 to 6.".to_string(),
            "Leave the mat in the machine.".to_string(),
        ]
    );
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_done(id);
}

/// The colour `RRGGBB`; `None` for anything else.
fn rgb(hex: &str) -> Option<[u8; 3]> {
    flatcraft_core::colour::parse_hex(&format!("#{hex}"))
}

const BLACK: &str = "1C1C1C";
const RED: &str = "D62828";
/// Red by name too, but not the same sheet or pen as [`RED`].
const RED_TOO: &str = "FF6666";
const BLUE: &str = "2563C9";
/// The step of a split's gradients: no colour is known.
const MIXED: &str = "Mixed colours";

/// The hand actions of every step after the first of a job whose steps have
/// the tool and the colour (`""` for none, [`MIXED`]) of `steps`, all in one
/// material, with the material's and the mat's name. `kept`: the mat stays
/// in.
fn asked(steps: &[(Tool, &str)], kept: bool) -> (Vec<Vec<String>>, String, String) {
    let steps: Vec<_> = steps
        .iter()
        .map(|(tool, colour)| (*tool, *colour, "adhesive-vinyl-permanent"))
        .collect();
    asked_of(&steps, kept)
}

/// [`asked`] with a material per step.
fn asked_of(steps: &[(Tool, &str, &str)], kept: bool) -> (Vec<Vec<String>>, String, String) {
    use flatcraft_engine::jobs::check::{hand_actions, setup_after};
    let mut b = bench();
    for (i, (tool, colour, material)) in steps.iter().enumerate() {
        let id = i as u32 + 1;
        if i > 0 {
            let step = b.blade_step(id, &format!("Step {id}"));
            b.push_step(step);
        }
        let step = &mut b.s.doc_mut().document.job.steps[i];
        step.tool = *tool;
        step.material_id = (*material).into();
        step.material_colour = rgb(colour);
        step.mat_stays_loaded = kept;
        // One setting everywhere, so no line is about the blade cap.
        step.blade_setting = (*tool == Tool::Blade).then_some(3);
        if *colour == MIXED {
            step.name = MIXED.into();
        }
    }
    let job = b.frozen("Bench", "colours");
    let lines: Vec<Vec<String>> = (1..steps.len())
        .map(|i| hand_actions(&setup_after(&job, i - 1), &job, i))
        .collect();
    // The step list of the document says the same as the job.
    let doc = &b.s.doc().document;
    for (i, lines) in lines.iter().enumerate() {
        let id = doc.job.steps[i + 1].id;
        let listed = flatcraft_engine::steps::hand_actions_of(&b.s, doc, id);
        assert_eq!(&listed, lines, "step {id:?}");
    }
    let vinyl = common::resolved(&b.s, "adhesive-vinyl-permanent").name;
    (lines, vinyl, job.mat.clone())
}

#[test]
fn another_sheet_colour_asks_for_the_sheet() {
    use Tool::Blade;
    let (lines, vinyl, mat) = asked(&[(Blade, BLACK), (Blade, RED)], false);
    let reload = format!("Unload the mat, then load it again with {mat}.");
    assert_eq!(
        lines,
        [[
            format!("Load {vinyl} in red instead of {vinyl} in black."),
            reload.clone()
        ]]
    );
    let leave = "Leave the mat in the machine.".to_string();
    let (lines, ..) = asked(&[(Blade, BLACK), (Blade, RED)], true);
    assert_eq!(
        lines,
        [[format!("The sheet is now {vinyl} in red."), leave.clone()]]
    );
    // Two reds are two sheets.
    let (lines, ..) = asked(&[(Blade, RED), (Blade, RED_TOO)], false);
    assert_eq!(
        lines,
        [[format!("Load another {vinyl} in red."), reload.clone()]]
    );
    let (lines, ..) = asked(&[(Blade, RED), (Blade, RED_TOO)], true);
    assert_eq!(
        lines,
        [[format!("The sheet is now another {vinyl} in red."), leave]]
    );
    // The same look, or a step nobody knows the colour of: no material line.
    for two in [[BLACK, "000000"], [RED, ""], ["", ""]] {
        let (lines, ..) = asked(&two.map(|c| (Blade, c)), false);
        assert_eq!(lines, [[reload.clone()]], "{two:?}");
        let (lines, ..) = asked(&two.map(|c| (Blade, c)), true);
        assert!(lines[0].is_empty(), "{two:?}: {lines:?}");
    }
}

#[test]
fn a_sheet_colour_nobody_knows_does_not_break_the_chain() {
    use Tool::{Blade, Pen};
    // What each step says about its sheet, "" for nothing.
    let sheets = |steps: &[(Tool, &str)]| -> (Vec<String>, String) {
        let (lines, vinyl, _) = asked(steps, false);
        let sheet = |l: &String| l.starts_with("Load ") || l.starts_with("The sheet");
        let lines = lines
            .into_iter()
            .map(|l| l.into_iter().find(sheet).unwrap_or_default())
            .collect();
        (lines, vinyl)
    };
    let mixed = || "Load the sheet for Mixed colours.".to_string();
    let none = String::new;
    let (lines, vinyl) = sheets(&[(Blade, RED), (Blade, MIXED), (Blade, BLUE)]);
    assert_eq!(lines, [mixed(), format!("Load {vinyl} in blue.")]);
    // Back to the red one: it is not the one that is in.
    let (lines, _) = sheets(&[(Blade, RED), (Blade, MIXED), (Blade, RED)]);
    assert_eq!(lines, [mixed(), format!("Load {vinyl} in red.")]);
    // Not the red one from before.
    let (lines, _) = sheets(&[(Blade, RED), (Blade, MIXED), (Blade, RED_TOO)]);
    assert_eq!(lines, [mixed(), format!("Load another {vinyl} in red.")]);
    let (lines, _) = sheets(&[(Blade, RED), (Blade, BLUE), (Blade, RED_TOO)]);
    assert_eq!(
        lines[1],
        format!("Load another {vinyl} in red instead of {vinyl} in blue.")
    );
    // A step without a colour asks nothing, and hides nothing.
    let (lines, _) = sheets(&[(Blade, RED), (Blade, ""), (Blade, BLUE)]);
    assert_eq!(lines, [none(), format!("Load {vinyl} in blue.")]);
    let (lines, _) = sheets(&[(Blade, RED), (Blade, ""), (Blade, RED)]);
    assert_eq!(lines, [none(), none()]);
    // A pen's colour is no sheet's.
    let (lines, _) = sheets(&[(Blade, RED), (Pen, BLUE), (Blade, RED)]);
    assert_eq!(lines, [none(), none()]);
    let (lines, _) = sheets(&[(Blade, RED), (Pen, BLACK), (Blade, BLUE)]);
    assert_eq!(lines, [none(), format!("Load {vinyl} in blue.")]);
    // The mat stays in: said without a claim about the sheet before.
    let (lines, ..) = asked(&[(Blade, RED), (Blade, MIXED), (Blade, BLUE)], true);
    assert_eq!(lines[0][0], "The sheet is now the one for Mixed colours.");
    assert_eq!(lines[1][0], format!("The sheet is now {vinyl} in blue."));
}

#[test]
fn another_material_names_the_sheet_colours_too() {
    use Tool::{Blade, Pen};
    let vinyl_id = "adhesive-vinyl-permanent";
    let paper_id = "copy-paper";
    let paper = common::resolved(&bench().s, paper_id).name;
    // What the last step says about its sheet.
    let last = |steps: &[(Tool, &str, &str)]| {
        let (mut lines, vinyl, _) = asked_of(steps, false);
        let mut last = lines.pop().unwrap();
        last.retain(|l| l.starts_with("Load "));
        (last, vinyl)
    };
    let (lines, vinyl) = last(&[(Blade, RED, vinyl_id), (Blade, BLUE, paper_id)]);
    assert_eq!(
        lines,
        [format!("Load {paper} in blue instead of {vinyl} in red.")]
    );
    let (lines, _) = last(&[(Blade, "", vinyl_id), (Blade, BLUE, paper_id)]);
    assert_eq!(lines, [format!("Load {paper} in blue instead of {vinyl}.")]);
    // A pen's colour never stands with a material.
    let (lines, _) = last(&[(Blade, RED, vinyl_id), (Pen, BLUE, paper_id)]);
    assert_eq!(lines, [format!("Load {paper} instead of {vinyl}.")]);
    let (lines, _) = last(&[(Pen, BLUE, paper_id), (Blade, RED, vinyl_id)]);
    assert_eq!(lines, [format!("Load {vinyl} in red instead of {paper}.")]);
    // Without any colour every pair reads as it always did, a pen too.
    for (a, b) in [(Blade, Pen), (Pen, Pen), (Pen, Blade), (Blade, Blade)] {
        let (lines, _) = last(&[(Blade, "", vinyl_id), (a, "", vinyl_id), (b, "", paper_id)]);
        assert_eq!(
            lines,
            [format!("Load {paper} instead of {vinyl}.")],
            "{a:?} {b:?}"
        );
    }
    // A pen step between two sheets of the same vinyl.
    let steps = [
        (Blade, RED, vinyl_id),
        (Pen, "", vinyl_id),
        (Blade, BLUE, vinyl_id),
    ];
    let (lines, _, mat) = asked_of(&steps, false);
    assert_eq!(
        lines[1],
        [
            "Take out the pen and put in the blade (set to 3).".to_string(),
            format!("Load {vinyl} in blue."),
            format!("Unload the mat, then load it again with {mat}."),
        ]
    );
    // The paper's own colour is not known: the blue one is asked for, and
    // nothing is said about the one that is in.
    let (lines, _) = last(&[
        (Blade, RED, vinyl_id),
        (Blade, "", paper_id),
        (Blade, BLUE, paper_id),
    ]);
    assert_eq!(lines, [format!("Load {paper} in blue.")]);
}

/// A black title in a step without a colour, then the red of a logo: the
/// red is not cut into the title's sheet, and not drawn with its pen.
#[test]
fn the_first_colour_after_a_step_without_one_is_asked_for() {
    use Tool::{Blade, Pen};
    let (lines, vinyl, mat) = asked(&[(Blade, ""), (Blade, RED), (Blade, "")], false);
    let reload = format!("Unload the mat, then load it again with {mat}.");
    assert_eq!(
        lines,
        [
            vec![format!("Load {vinyl} in red."), reload.clone()],
            vec![reload.clone()]
        ]
    );
    let (lines, ..) = asked(&[(Blade, ""), (Blade, RED)], true);
    assert_eq!(lines[0][0], format!("The sheet is now {vinyl} in red."));
    let (lines, ..) = asked(&[(Blade, ""), (Blade, MIXED)], false);
    assert_eq!(lines[0][0], "Load the sheet for Mixed colours.");
    let (lines, ..) = asked(&[(Pen, ""), (Pen, RED)], true);
    assert_eq!(lines[0][0], "Put in the red pen.");
    // The title was drawn: no sheet was cut yet.
    let (lines, ..) = asked(&[(Pen, ""), (Blade, RED)], false);
    assert_eq!(
        lines[0],
        [
            "Take out the pen and put in the blade (set to 3).".to_string(),
            reload
        ]
    );
}

/// Two reds in one job: the way back to one of them names its step.
#[test]
fn back_to_one_of_two_reds_names_its_step() {
    use Tool::{Blade, Pen};
    let last = |steps: &[(Tool, &str)], kept: bool| {
        let (mut lines, vinyl, _) = asked(steps, kept);
        (lines.pop().unwrap().remove(0), vinyl)
    };
    let sheets = [(Blade, RED), (Blade, RED_TOO), (Blade, BLUE), (Blade, RED)];
    let (line, vinyl) = last(&sheets, false);
    assert_eq!(
        line,
        format!("Load {vinyl} in red again, the sheet of 'Step 1'.")
    );
    let (line, _) = last(&sheets, true);
    assert_eq!(
        line,
        format!("The sheet is now {vinyl} in red again, the one of 'Step 1'.")
    );
    let (line, _) = last(
        &[
            (Blade, RED),
            (Blade, RED_TOO),
            (Blade, BLUE),
            (Blade, RED_TOO),
        ],
        false,
    );
    assert_eq!(
        line,
        format!("Load {vinyl} in red again, the sheet of 'Step 2'.")
    );
    let (line, _) = last(&[(Pen, RED), (Pen, RED_TOO), (Pen, RED)], true);
    assert_eq!(line, "Put in the red pen of 'Step 1' again.");
    let pens = [(Pen, RED), (Pen, RED_TOO), (Pen, BLUE), (Pen, RED)];
    let (line, _) = last(&pens, true);
    assert_eq!(line, "Put in the red pen of 'Step 1' again.");
    let (line, _) = last(&[(Pen, RED), (Pen, RED_TOO), (Blade, ""), (Pen, RED)], true);
    assert_eq!(
        line,
        "Take out the blade and put in the red pen of 'Step 1' again."
    );
    // One red alone needs no step.
    let (line, _) = last(&[(Blade, RED), (Blade, BLUE), (Blade, RED)], false);
    assert_eq!(
        line,
        format!("Load {vinyl} in red instead of {vinyl} in blue.")
    );
}

#[test]
fn another_pen_colour_asks_for_the_pen() {
    use Tool::{Blade, Pen};
    // The last step says `text` first, and no step speaks of a sheet.
    let asks = |steps: &[(Tool, &str)], text: &str| {
        let (lines, ..) = asked(steps, true);
        let leave = "Leave the mat in the machine.";
        assert_eq!(lines.last().unwrap(), &[text, leave], "{steps:?}");
        for line in lines.concat() {
            assert!(!line.contains("sheet"), "{line}");
        }
    };
    asks(
        &[(Pen, BLACK), (Pen, RED)],
        "Put in the red pen instead of the black one.",
    );
    asks(&[(Pen, RED), (Pen, RED_TOO)], "Put in the other red pen.");
    asks(
        &[(Blade, BLACK), (Pen, RED)],
        "Take out the blade and put in the red pen.",
    );
    asks(
        &[(Blade, BLACK), (Pen, "")],
        "Take out the blade and put in the pen.",
    );
    // What is in the holder is not known: nothing is said about it.
    asks(
        &[(Pen, RED), (Pen, ""), (Pen, BLUE)],
        "Put in the blue pen.",
    );
    asks(
        &[(Pen, RED), (Pen, MIXED)],
        "Put in the pen for Mixed colours.",
    );
    asks(
        &[(Pen, RED), (Pen, MIXED), (Pen, BLUE)],
        "Put in the blue pen.",
    );
    // Not the red pen from before.
    asks(
        &[(Pen, RED), (Pen, BLUE), (Pen, RED_TOO)],
        "Put in the other red pen instead of the blue one.",
    );
    asks(
        &[(Pen, RED), (Blade, ""), (Pen, RED_TOO)],
        "Take out the blade and put in the other red pen.",
    );
    // The same pen, or a colour nobody knows.
    for two in [[BLACK, "000000"], [RED, ""]] {
        let (lines, ..) = asked(&two.map(|c| (Pen, c)), true);
        assert!(lines[0].is_empty(), "{two:?}: {lines:?}");
    }
}

#[test]
fn a_name_with_its_colour_is_not_doubled() {
    use flatcraft_engine::jobs::check::in_colour;
    let red = rgb(RED);
    let dark_red = rgb("8B0000");
    assert_eq!(in_colour("Vinyl", red), "Vinyl in red");
    assert_eq!(in_colour("Vinyl", dark_red), "Vinyl in dark red");
    assert_eq!(in_colour("Vinyl", None), "Vinyl");
    assert_eq!(in_colour("Vinyl Red", red), "Vinyl Red");
    assert_eq!(in_colour("Vinyl (red, matt)", red), "Vinyl (red, matt)");
    assert_eq!(in_colour("Vinyl Dark Red", dark_red), "Vinyl Dark Red");
    // Only its own word counts.
    assert_eq!(in_colour("Redwood", red), "Redwood in red");
    assert_eq!(in_colour("Vinyl Dark Red", red), "Vinyl Dark Red in red");
    assert_eq!(in_colour("Vinyl Red", rgb(BLACK)), "Vinyl Red in black");
}

#[test]
fn a_name_with_both_colours_still_says_which() {
    use flatcraft_engine::jobs::check::{hand_actions, setup_after};
    let mut b = bench();
    b.s.doc_mut().document.job.primary_mut().material_colour = rgb(RED);
    b.s.doc_mut().document.job.primary_mut().mat_stays_loaded = false;
    let mut two = b.blade_step(2, "Black");
    two.material_colour = rgb(BLACK);
    b.push_step(two);
    let mut job = b.frozen("Bench", "colours");
    for step in &mut job.steps {
        step.material = "Red and black vinyl".into();
    }
    assert_eq!(
        hand_actions(&setup_after(&job, 0), &job, 1)[0],
        "Load Red and black vinyl in black instead of Red and black vinyl in red."
    );
}

#[test]
fn the_check_names_the_material_colour() {
    let mut b = bench();
    b.s.doc_mut().document.job.primary_mut().material_colour = rgb(RED);
    let two = b.blade_step(2, "Rest");
    b.push_step(two);
    let id = b.submit("Bench", "sticker");
    b.wait_waiting(id);
    let colour = |b: &mut Bench| {
        let v =
            b.s.execute("jobs.get", json!({ "id": id.0 }), Origin::Agent)
                .unwrap();
        v["check"]["material_colour"].clone()
    };
    assert_eq!(colour(&mut b), "#D62828");
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_check(id, 1);
    let v =
        b.s.execute("jobs.get", json!({ "id": id.0 }), Origin::Agent)
            .unwrap();
    let check = v["check"].as_object().unwrap();
    assert_eq!(
        check.get("material_colour"),
        Some(&serde_json::Value::Null),
        "{v}"
    );
    b.s.jobs.cancel(id);
}

#[test]
fn the_first_step_claims_nothing_about_the_colour_before() {
    let mut b = bench();
    let one = |b: &mut Bench, material: &str, colour| {
        let step = b.s.doc_mut().document.job.primary_mut();
        step.material_id = material.into();
        step.material_colour = rgb(colour);
        step.blade_setting = Some(3);
        b.submit("Bench", "sticker")
    };
    let id = one(&mut b, "copy-paper", RED);
    b.wait_waiting(id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_done(id);
    // As after a restart: the machine remembers no colour.
    let id = one(&mut b, "copy-paper", BLUE);
    let lines = b.wait_waiting(id).hand_actions;
    assert!(lines.is_empty(), "{lines:?}");
    b.s.jobs.cancel(id);
    let id = one(&mut b, "adhesive-vinyl-permanent", BLUE);
    let paper = common::resolved(&b.s, "copy-paper").name;
    let vinyl = common::resolved(&b.s, "adhesive-vinyl-permanent").name;
    assert_eq!(
        b.wait_waiting(id).hand_actions,
        [format!("Load {vinyl} in blue instead of {paper}.")]
    );
    b.s.jobs.cancel(id);
}

#[test]
fn a_step_in_another_colour_never_starts_by_itself() {
    let mut b = bench();
    b.s.doc_mut().document.job.primary_mut().material_colour = rgb(RED);
    let mut two = b.blade_step(2, "Blue");
    two.material_colour = rgb(BLUE);
    b.push_step(two);
    let mut job = b.frozen("Bench", "colours");
    // A job may be frozen with the pause off all the same.
    job.steps[1].step.pause_before = false;
    let id = b.s.jobs.submit(job);
    b.wait_waiting(id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    let check = b.wait_check(id, 1);
    assert_eq!(check.hand_actions.len(), 2, "{:?}", check.hand_actions);
    // After a pause in the step nothing is swapped, and its colour is named.
    b.fake.gate("Bench");
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.fake.wait_blocked("Bench", 1);
    b.s.jobs.pause(id);
    b.fake.release("Bench", 1);
    b.wait_state(id, "paused", |s| matches!(s, JobState::Paused { .. }));
    b.s.jobs.resume(id).unwrap();
    let check = b.wait_check(id, 1);
    assert_eq!(check.reason, CheckReason::Resume);
    assert_eq!(check.material_colour, rgb(BLUE));
    assert!(check.hand_actions.is_empty(), "{:?}", check.hand_actions);
    b.s.jobs.stop(id);
    b.fake.release("Bench", 10);
}

/// Three colours, from the import to the last byte: three steps, each asked
/// for by its colour, and together the lines of the design before the split.
#[test]
fn a_split_design_runs_step_by_step() {
    let mut b = bench();
    let user = |b: &mut Bench, id: &str, params: serde_json::Value| {
        b.s.execute(id, params, Origin::User)
            .unwrap_or_else(|e| panic!("{id}: {e:?}"))
    };
    let square = b.s.doc().document.objects[0].id.0;
    user(&mut b, "object.delete", json!({ "ids": [square] }));
    // A yellow ring under a red one of the same size, and two blue shapes.
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path d="M10 10h20v20h-20Z" fill="#FFFF00"/><path d="M10 10h20v20h-20Z" fill="none" stroke="#FF0000" stroke-width="0.2"/><path d="M50 10h12v9h-12Z" fill="#0000FF"/><path d="M50 40L80 45" fill="none" stroke="#0000FF" stroke-width="0.2"/></svg>"##;
    let import = json!({ "svg": svg, "name": "flower" });
    let id = user(&mut b, "object.import_svg", import)["id"].clone();
    // No overcut: a ring may start at another corner after the split.
    let all_lines = json!({ "ids": [id], "mode": "all_lines", "overcut_mm": 0.0 });
    user(&mut b, "object.set_cut_options", all_lines);
    /// What the steps of `job` cut: every straight piece, in no order and
    /// whichever way it is cut.
    fn lines(job: &FrozenJob) -> Vec<String> {
        let mut out = Vec::new();
        for step in &job.steps {
            let plan = &step.result.as_ref().expect("a plotter step").plan;
            for t in &plan.toolpaths {
                assert_eq!(t.kind, flatcraft_path::ToolpathKind::Cut, "weeding is off");
                let at = |p: &kurbo::Point| format!("{:.3},{:.3}", p.x + 0.0, p.y + 0.0);
                for ab in t.points.windows(2) {
                    let mut ends = [at(&ab[0]), at(&ab[1])];
                    ends.sort();
                    out.push(ends.join(" to "));
                }
            }
        }
        out.sort();
        out
    }
    let whole = b.frozen("Bench", "flower");
    assert_eq!(whole.steps.len(), 1);
    user(&mut b, "object.split_by_colour", json!({ "ids": [id] }));
    let split = b.frozen("Bench", "flower");
    assert_eq!(split.steps.len(), 3);
    // Three rings of four sides and one open line.
    assert_eq!(lines(&split).len(), 13);
    assert_eq!(lines(&split), lines(&whole));

    let material = split.steps[0].material.clone();
    let id = b.s.jobs.submit(split);
    let colours = ["FFFF00", "FF0000", "0000FF"].map(rgb);
    let loads = [
        None,
        Some(format!(
            "Load {material} in red instead of {material} in yellow."
        )),
        Some(format!(
            "Load {material} in blue instead of {material} in red."
        )),
    ];
    for (k, (colour, load)) in colours.iter().zip(loads).enumerate() {
        let check = b.wait_check(id, k);
        assert_eq!(check.material_colour, *colour, "step {k}");
        assert_eq!(check.hand_actions.first(), load.as_ref(), "step {k}");
        assert_eq!(b.fake.sent().len(), k, "nothing goes out before its check");
        b.s.jobs.start(id, Origin::User, false).unwrap();
    }
    b.wait_done(id);
    let sent = b.fake.sent();
    assert_eq!(sent.len(), 3);
    for (_, _, bytes) in &sent {
        assert!(bytes.ends_with(b"H\x03"), "a complete job ends with H");
    }
}

#[test]
fn an_unloaded_mat_is_a_hand_action() {
    let mut b = bench();
    b.s.doc_mut().document.job.primary_mut().mat_stays_loaded = false;
    let other = common::resolved(&b.s, "adhesive-vinyl-permanent").name;
    let first =
        b.s.resolve_step(&b.s.doc().document, b.s.doc().document.job.primary())
            .unwrap()
            .name;
    let mut two = b.blade_step(2, "Paper");
    two.material_id = "adhesive-vinyl-permanent".into();
    two.blade_setting = Some(4);
    b.push_step(two);
    let id = b.submit("Bench", "swap");
    b.wait_waiting(id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    let check = b.wait_check(id, 1);
    assert!(!check.mat_stays_loaded);
    assert_eq!(
        check.hand_actions,
        [
            "Turn the blade cap from 2 to 4.".to_string(),
            format!("Load {other} instead of {first}."),
            format!("Unload the mat, then load it again with {}.", check.mat),
        ]
    );
    b.s.jobs.cancel(id);
}

#[test]
fn machine_changes_list_only_what_differs() {
    let mut b = bench();
    {
        let one = b.s.doc_mut().document.job.primary_mut();
        one.force = Some(10);
        one.speed = Some(5);
        one.passes = Some(1);
    }
    let mut two = b.blade_step(2, "Deeper");
    two.force = Some(22);
    two.speed = Some(3);
    two.passes = Some(1);
    b.push_step(two);
    let id = b.submit("Bench", "ladder");
    b.wait_waiting(id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    let check = b.wait_check(id, 1);
    let what: Vec<(ChangeKind, &str, &str)> = check
        .machine_changes
        .iter()
        .map(|c| (c.what, c.from.as_str(), c.to.as_str()))
        .collect();
    assert_eq!(
        what,
        [
            (ChangeKind::Force, "10", "22"),
            (ChangeKind::Speed, "5", "3")
        ],
        "passes stay 1: not listed"
    );
    assert_eq!(
        Change::line(&check.machine_changes),
        "Force 10 -> 22 · Speed 5 -> 3"
    );
    // Same tool, blade setting and material, no note, the mat stays in:
    // nothing to do by hand.
    assert!(check.hand_actions.is_empty(), "{:?}", check.hand_actions);
    b.s.jobs.cancel(id);
}

#[test]
fn a_step_after_an_unconfirmed_end_waits_and_asks_end_not_seen() {
    use flatcraft_engine::jobs::check::END_NOT_SEEN;
    let mut b = bench();
    let mut two = b.blade_step(2, "Second pass");
    two.pause_before = false;
    b.push_step(two);
    b.fake.unconfirm_next("Bench");
    let id = b.submit("Bench", "twice");
    let first = b.wait_waiting(id);
    assert!(!first.hand_actions.iter().any(|a| a == END_NOT_SEEN));
    b.s.jobs.start(id, Origin::User, false).unwrap();
    // Step 2 would start by itself, but the plotter never said step 1 was
    // done: it waits, and asks that first.
    let check = b.wait_check(id, 1);
    assert_eq!(check.hand_actions, [END_NOT_SEEN]);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_done(id);
    // Answered: the next job on the machine does not ask again.
    let id = b.submit("Bench", "again");
    let check = b.wait_waiting(id);
    assert!(!check.hand_actions.iter().any(|a| a == END_NOT_SEEN));
    // A cancel at the question keeps it for the next check.
    b.s.jobs.cancel(id);
    b.fake.unconfirm_next("Bench");
    let id = b.submit("Bench", "third");
    b.wait_waiting(id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    assert_eq!(b.wait_check(id, 1).hand_actions, [END_NOT_SEEN]);
    b.s.jobs.stop(id);
    b.wait_state(id, "stopped", |s| *s == JobState::Stopped);
    for name in ["fourth", "fifth"] {
        let id = b.submit("Bench", name);
        let check = b.wait_waiting(id);
        assert_eq!(
            check.hand_actions.first().map(String::as_str),
            Some(END_NOT_SEEN),
            "{name}"
        );
        b.s.jobs.cancel(id);
    }
}

#[test]
fn a_step_without_pause_starts_by_itself() {
    let mut b = bench();
    let mut two = b.blade_step(2, "Second pass");
    two.pause_before = false;
    two.force = Some(20);
    b.push_step(two);
    let id = b.submit("Bench", "twice");
    b.wait_waiting(id);
    let seen = record_states(&b, id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_done(id);
    assert!(
        !seen
            .lock()
            .unwrap()
            .iter()
            .any(|s| matches!(s, JobState::Waiting(c) if c.step_index == 1)),
        "step 2 started by itself"
    );
    assert_eq!(steps(&b.s.jobs, id), [StepState::Done, StepState::Done]);
    assert_eq!(b.fake.sent().len(), 2);
    let log = b.log();
    assert_eq!(log.entries.len(), 1);
    assert_eq!(
        log.entries[0].steps.len(),
        2,
        "the cut log records each step"
    );

    // A step that needs a hand action waits, whatever its file says.
    let mut b = bench();
    let mut two = b.blade_step(2, "Pen");
    two.pause_before = false;
    two.tool = Tool::Pen;
    b.push_step(two);
    let id = b.submit("Bench", "draw");
    b.wait_waiting(id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    let check = b.wait_check(id, 1);
    assert_eq!(check.reason, CheckReason::NextStep);
    b.s.jobs.cancel(id);
}

#[test]
fn a_send_only_step_waits_even_when_the_end_counts_as_confirmed() {
    let mut b = bench_with(
        |m| {
            m.add(&preset("jinka-xl-pro-721", "Jinka"), false);
        },
        true,
    );
    b.s.execute(
        "job.set_plotter",
        json!({ "id": "jinka-xl-pro-721" }),
        Origin::User,
    )
    .unwrap();
    let mut two = b.blade_step(2, "Second pass");
    two.pause_before = false;
    b.push_step(two);
    let jinka = b.machine("Jinka");
    // The scripted send says the plotter finished each step, so the
    // machine is never on the list of ends not seen, as after the person
    // said the plotter is done.
    let id = b.submit("Jinka", "twice");
    let first = b.wait_waiting(id);
    assert!(first.send_only, "{first:?}");
    b.s.jobs.end_confirmed_by_person(&jinka.id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    // Step 2 asks nothing by hand and has no pause, but a send-only
    // cutter never says when a step ended: it waits.
    let check = b.wait_check(id, 1);
    assert!(check.send_only, "{check:?}");
    assert_eq!(b.fake.sent().len(), 1);
    b.s.jobs.end_confirmed_by_person(&jinka.id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_done(id);
    assert_eq!(b.fake.sent().len(), 2);
}

#[test]
fn an_eject_mark_saved_during_a_job_makes_the_next_step_wait() {
    let mut b = bench();
    let mut two = b.blade_step(2, "Second pass");
    two.pause_before = false;
    b.push_step(two);
    // Step 2 would start by itself; another writer saves an Eject mark
    // for the machine while step 1 runs.
    b.fake.mark_after_next("Bench");
    let id = b.submit("Bench", "twice");
    b.wait_waiting(id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    let check = b.wait_check(id, 1);
    assert_eq!(check.reason, CheckReason::NextStep);
    assert_eq!(b.fake.sent().len(), 1, "step 2 waits for the person");
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_done(id);
    assert_eq!(b.fake.sent().len(), 2);
}

#[test]
fn jobs_get_returns_both_lists() {
    let mut b = bench();
    b.s.doc_mut().document.job.primary_mut().force = Some(10);
    let mut two = b.blade_step(2, "Border");
    two.force = Some(22);
    two.note = "Put on transfer tape.".into();
    b.push_step(two);
    let id = b.submit("Bench", "sticker");
    b.wait_waiting(id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_check(id, 1);
    let v =
        b.s.execute("jobs.get", json!({ "id": id.0 }), Origin::Agent)
            .unwrap();
    let c = &v["check"];
    assert_eq!(
        c["hand_actions"],
        json!(["Put on transfer tape.", "Leave the mat in the machine."]),
        "{v}"
    );
    assert_eq!(
        c["machine_changes"],
        json!([{ "what": "force", "from": "10", "to": "22" }]),
        "{v}"
    );
    assert!(c.get("changes").is_none(), "{v}");
    assert_eq!(c["hidden"], false, "{v}");
    b.s.jobs.cancel(id);
}

#[test]
fn a_hidden_step_says_it_is_still_cut() {
    let mut b = bench();
    let two = b.blade_step(2, "Border");
    b.push_step(two);
    b.s.execute(
        "steps.show",
        json!({ "id": 2, "hidden": true }),
        Origin::User,
    )
    .unwrap();
    let line = "Border is hidden in the window, but it is still cut.".to_string();
    let id = b.submit("Bench", "sticker");
    let check = b.wait_waiting(id);
    assert!(!check.hidden);
    assert_eq!(
        check.info,
        std::slice::from_ref(&line),
        "the start check names it"
    );
    b.s.jobs.start(id, Origin::User, false).unwrap();
    let check = b.wait_check(id, 1);
    assert!(check.hidden);
    assert_eq!(check.info, [line]);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_done(id);
    assert_eq!(b.fake.sent().len(), 2, "the hidden step is cut");
}

#[test]
fn a_step_left_out_is_named_on_the_start_check() {
    let mut b = bench();
    let empty = b.blade_step(2, "Nothing here");
    b.s.doc_mut().document.job.steps.push(empty);
    let three = b.blade_step(3, "Border");
    b.push_step(three);
    let id = b.submit("Bench", "sticker");
    let check = b.wait_waiting(id);
    assert_eq!(check.step_count, 2, "only the steps that run are counted");
    assert_eq!(
        check.info,
        ["Nothing here has nothing to cut, so it is left out.".to_string()]
    );
    b.s.jobs.start(id, Origin::User, false).unwrap();
    let check = b.wait_check(id, 1);
    assert_eq!(check.step_name, "Border");
    assert!(check.info.is_empty(), "{:?}", check.info);
    b.s.jobs.cancel(id);
}

#[test]
fn an_agent_cannot_continue_a_test_machine_job_without_the_preference() {
    let mut b = bench();
    b.add_step("Draw", Tool::Blade);
    let id = b.submit("Bench", "rocket");
    b.wait_waiting(id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_check(id, 1);
    assert_eq!(
        b.s.execute("jobs.start", json!({ "id": id.0 }), Origin::Agent),
        Err(CommandError::Refused(AGENT_REFUSAL.into()))
    );
    assert!(matches!(b.state(id), JobState::Waiting(_)));
    assert_eq!(b.fake.sent().len(), 1);
    b.s.jobs.cancel(id);
}

#[test]
fn an_agent_cannot_resume_a_paused_job_without_the_preference() {
    let mut b = bench();
    // A knife machine: started by the person, then paused.
    b.fake.gate("Bench");
    let id = b.submit("Bench", "rocket");
    b.wait_waiting(id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_state(id, "running", |s| matches!(s, JobState::Running { .. }));
    b.s.jobs.pause(id);
    assert!(matches!(b.state(id), JobState::Paused { .. }));
    assert_eq!(
        b.s.execute("jobs.start", json!({ "id": id.0 }), Origin::Agent),
        Err(CommandError::Refused(AGENT_REFUSAL.into()))
    );
    assert!(
        matches!(b.state(id), JobState::Paused { .. }),
        "the refusal comes before the resume"
    );
    b.s.jobs.stop(id);
    b.fake.release("Bench", UNITS);
    b.wait_state(id, "stopped", |s| *s == JobState::Stopped);

    // A file machine: it writes without a check, and a paused write is
    // not resumed by an agent either.
    b.fake.gate("File Output");
    let id = b.submit("File Output", "tags");
    b.wait_state(id, "running", |s| matches!(s, JobState::Running { .. }));
    b.s.jobs.pause(id);
    assert!(matches!(b.state(id), JobState::Paused { .. }));
    assert_eq!(
        b.s.execute("jobs.start", json!({ "id": id.0 }), Origin::Agent),
        Err(CommandError::Refused(AGENT_REFUSAL.into()))
    );
    assert!(matches!(b.state(id), JobState::Paused { .. }));
    b.s.jobs.stop(id);
    b.fake.release("File Output", UNITS);
    b.wait_state(id, "stopped", |s| *s == JobState::Stopped);
}

#[test]
fn the_entry_id_is_minted_at_submit_and_used_by_the_log() {
    let b = bench();
    let id = b.submit("File Output", "tags");
    let at_submit = b.s.jobs.get(id).unwrap();
    assert!(!at_submit.entry_id.is_empty());
    b.wait_done(id);
    let view = b.s.jobs.get(id).unwrap();
    assert_eq!(view.entry_id, at_submit.entry_id, "the id does not change");
    assert_eq!(view.cut_log_entry.as_deref(), Some(view.entry_id.as_str()));
    let log = b.log();
    assert_eq!(log.entries.len(), 1);
    assert_eq!(log.entries[0].id, view.entry_id);
}

#[test]
fn every_job_gets_its_own_entry_id() {
    let b = bench();
    let a = b.submit("File Output", "tags");
    let c = b.submit("File Output", "tags");
    let preparing = b.s.jobs.submit_preparing(
        "later".into(),
        b.machine("File Output").id,
        Origin::User,
        Joined::default(),
        Box::new(|| Err(CommandError::Failed("no".into()))),
    );
    let ids: Vec<String> = [a, c, preparing]
        .iter()
        .map(|&j| b.s.jobs.get(j).unwrap().entry_id)
        .collect();
    assert!(ids.iter().all(|i| !i.is_empty()));
    assert_ne!(ids[0], ids[1]);
    assert_ne!(ids[0], ids[2]);
    assert_ne!(ids[1], ids[2]);
}

#[test]
fn a_waiting_job_has_no_cut_log_entry_yet() {
    let b = bench();
    let id = b.submit("Bench", "rocket");
    b.wait_waiting(id);
    let view = b.s.jobs.get(id).unwrap();
    assert!(!view.entry_id.is_empty());
    assert_eq!(view.cut_log_entry, None, "nothing is logged before the end");
    assert!(b.log().entries.is_empty());
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_done(id);
    let view = b.s.jobs.get(id).unwrap();
    assert_eq!(view.cut_log_entry.as_deref(), Some(view.entry_id.as_str()));
}

#[test]
fn a_job_whose_prepare_failed_writes_no_entry() {
    let b = bench();
    let id = b.s.jobs.submit_preparing(
        "later".into(),
        b.machine("File Output").id,
        Origin::User,
        Joined::default(),
        Box::new(|| Err(CommandError::Failed("no".into()))),
    );
    let view = b.s.jobs.wait_finished(id).unwrap();
    assert!(
        matches!(view.state, JobState::Failed(_)),
        "{:?}",
        view.state
    );
    assert_eq!(view.cut_log_entry, None);
    assert!(
        b.log().entries.is_empty(),
        "a job that never ran is not logged"
    );
}

// ------------------------------------------------------------ notes

use flatcraft_engine::cutlog::NoteBy;
use flatcraft_engine::session::{MAX_NOTES_PER_JOB, NoteTarget, OwnedNoteTarget};

/// The target as (job, entry id) for a job, or the entry's id.
fn target_of(t: Option<OwnedNoteTarget>) -> Result<(JobId, String), String> {
    match t {
        Some(OwnedNoteTarget::Job { job, entry_id }) => Ok((job, entry_id)),
        Some(OwnedNoteTarget::Entry(e)) => Err(e.id),
        None => Err("none".into()),
    }
}

#[test]
fn the_note_target_is_the_newest_started_or_ended_job() {
    let mut b = bench();
    assert!(b.s.note_target().is_none(), "no job and an empty log");
    let first = b.submit("File Output", "first");
    b.wait_done(first);
    let first_entry = b.s.jobs.get(first).unwrap().cut_log_entry.unwrap();
    assert_eq!(target_of(b.s.note_target()), Err(first_entry.clone()));

    // A job at its first start check has not started.
    b.add_step("Draw", Tool::Blade);
    let second = b.submit("Bench", "second");
    b.wait_waiting(second);
    assert_eq!(target_of(b.s.note_target()), Err(first_entry.clone()));

    // Between its steps it has.
    b.s.jobs.start(second, Origin::User, false).unwrap();
    b.wait_check(second, 1);
    let entry_id = b.s.jobs.get(second).unwrap().entry_id;
    assert_eq!(target_of(b.s.note_target()), Ok((second, entry_id.clone())));

    // A newer job that is queued, then cancelled, is skipped.
    let third = b.submit("Bench", "third");
    assert_eq!(b.state(third), JobState::Queued);
    assert_eq!(target_of(b.s.note_target()), Ok((second, entry_id.clone())));
    b.s.jobs.cancel(third);
    b.wait_state(third, "cancelled", |s| *s == JobState::Cancelled);
    assert_eq!(target_of(b.s.note_target()), Ok((second, entry_id.clone())));
    let third_id = b.s.jobs.get(third).unwrap().entry_id;
    assert_eq!(
        b.s.add_journal_note(
            NoteTarget::Job {
                job: third,
                entry_id: third_id.clone()
            },
            "hi",
            NoteBy::You
        )
        .err()
        .as_deref(),
        Some("That job is not in the journal.")
    );
    assert!(matches!(b.s.note_entry(&third_id), Ok(None)));

    // A note on the running job is loose until the job logs, then its entry has it.
    let target = b.s.note_target().unwrap();
    let n =
        b.s.add_journal_note(target.as_target(), "Mat slipped a bit", NoteBy::Agent)
            .unwrap();
    assert_eq!(
        b.s.cut_log().loose_notes.get(&entry_id),
        Some(&vec![n.clone()])
    );
    b.s.jobs.start(second, Origin::User, false).unwrap();
    b.wait_done(second);
    assert_eq!(target_of(b.s.note_target()), Err(entry_id.clone()));
    let log = b.s.cut_log();
    assert_eq!(log.get(&entry_id).unwrap().notes, vec![n]);
    assert!(log.loose_notes.is_empty());
    // A Job target looked up before the job ended still takes a note: it
    // goes to the job's entry.
    b.s.add_journal_note(target.as_target(), "Looked up earlier", NoteBy::You)
        .unwrap();
    assert_eq!(b.s.cut_log().get(&entry_id).unwrap().notes.len(), 2);
}

#[test]
fn note_entry_finds_a_started_job_by_its_entry_id() {
    let mut b = bench();
    b.add_step("Draw", Tool::Blade);
    let id = b.submit("Bench", "two");
    b.wait_waiting(id);
    let entry_id = b.s.jobs.get(id).unwrap().entry_id;
    assert!(
        matches!(b.s.note_entry(&entry_id), Ok(None)),
        "not started yet"
    );
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_check(id, 1);
    match b.s.note_entry(&entry_id) {
        Ok(Some(OwnedNoteTarget::Job { job, entry_id: e })) => {
            assert_eq!((job, e.as_str()), (id, entry_id.as_str()))
        }
        other => panic!("{other:?}"),
    }
    // A running job takes 100 notes too, counted from the loose notes.
    for i in 0..MAX_NOTES_PER_JOB {
        let t = b.s.note_entry(&entry_id).unwrap().unwrap();
        b.s.add_journal_note(t.as_target(), &format!("note {i}"), NoteBy::Agent)
            .unwrap();
    }
    let t = b.s.note_entry(&entry_id).unwrap().unwrap();
    assert_eq!(
        b.s.add_journal_note(t.as_target(), "one more", NoteBy::Agent)
            .err()
            .as_deref(),
        Some("This job has 100 notes already. That is the most one job takes.")
    );
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_done(id);
    match b.s.note_entry(&entry_id) {
        Ok(Some(OwnedNoteTarget::Entry(e))) => assert_eq!(e.notes.len(), 100),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_paused_job_and_one_waiting_to_resume_count_as_started() {
    let b = bench();
    b.fake.gate("Bench");
    let id = b.submit("Bench", "rocket");
    b.wait_waiting(id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_state(id, "running", |s| matches!(s, JobState::Running { .. }));
    let entry_id = b.s.jobs.get(id).unwrap().entry_id;
    assert_eq!(target_of(b.s.note_target()), Ok((id, entry_id.clone())));
    b.s.jobs.pause(id);
    assert!(matches!(b.state(id), JobState::Paused { .. }));
    assert_eq!(target_of(b.s.note_target()), Ok((id, entry_id.clone())));
    assert!(matches!(
        b.s.note_entry(&entry_id),
        Ok(Some(OwnedNoteTarget::Job { .. }))
    ));
    b.fake.release("Bench", 1);
    b.s.jobs.resume(id).unwrap();
    let check = b.wait_waiting(id);
    assert_eq!(check.reason, CheckReason::Resume);
    assert_eq!(target_of(b.s.note_target()), Ok((id, entry_id.clone())));
    assert!(matches!(
        b.s.note_entry(&entry_id),
        Ok(Some(OwnedNoteTarget::Job { .. }))
    ));
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.fake.release("Bench", 1);
    b.wait_done(id);
}

#[test]
fn with_jobs_but_none_to_note_the_newest_logged_job_takes_it() {
    let mut b = bench();
    // A job that ran, whose entry was then removed from the journal.
    let ran = b.submit("File Output", "ran");
    b.wait_done(ran);
    let ran_entry = b.s.jobs.get(ran).unwrap().cut_log_entry.unwrap();
    let mut other = b.log().get(&ran_entry).unwrap().clone();
    other.id = "other".into();
    other.date = "2026-01-01T10:00:00Z".into();
    cutlog::append(b.config.path(), &other).unwrap();
    b.s.remove_cut_entries(std::slice::from_ref(&ran_entry))
        .unwrap();
    // A job at its first start check, and one cancelled in the queue.
    let waiting = b.submit("Bench", "waiting");
    b.wait_waiting(waiting);
    let cancelled = b.submit("Bench", "cancelled");
    b.s.jobs.cancel(cancelled);
    b.wait_state(cancelled, "cancelled", |s| *s == JobState::Cancelled);
    assert_eq!(target_of(b.s.note_target()), Err("other".to_string()));
    b.s.jobs.cancel(waiting);
}

/// A job saved as a file is noted like one that ended: the newer of both, the
/// same before and after a restart. A job that runs comes first.
#[test]
fn a_saved_file_counts_for_the_note_when_no_job_runs() {
    let mut b = bench();
    let ran = b.submit("File Output", "ran");
    b.wait_done(ran);
    let ran = b.s.jobs.get(ran).unwrap().cut_log_entry.unwrap();
    let restarted = |b: &Bench| {
        let profiles = ProfileStore::load(b.config.path()).unwrap();
        let prefs = b.s.prefs.clone();
        Session::new(profiles, prefs, false, b.config.path().to_path_buf()).note_target()
    };
    let save = |b: &Bench, id: &str, date: String| {
        let mut e = b.log().get(&ran).unwrap().clone();
        (e.id, e.date) = (id.into(), date);
        e.target = cutlog::Target::Saved {
            files: vec!["/Volumes/STICK/Fox.plt".into()],
        };
        cutlog::append(b.config.path(), &e).unwrap();
    };
    save(&b, "before", "2026-01-01T10:00:00Z".into());
    assert_eq!(target_of(b.s.note_target()), Err(ran.clone()));
    assert_eq!(target_of(restarted(&b)), Err(ran.clone()));
    save(&b, "after", cutlog::now());
    assert_eq!(target_of(b.s.note_target()), Err("after".into()));
    assert_eq!(target_of(restarted(&b)), Err("after".into()));

    b.add_step("Draw", Tool::Blade);
    let id = b.submit("Bench", "two");
    b.wait_waiting(id);
    assert_eq!(target_of(b.s.note_target()), Err("after".into()));
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_check(id, 1);
    let entry_id = b.s.jobs.get(id).unwrap().entry_id;
    save(&b, "meanwhile", cutlog::now());
    assert_eq!(target_of(b.s.note_target()), Ok((id, entry_id)));
}

#[test]
fn a_note_on_a_running_job_shows_once_it_ends() {
    let mut b = bench();
    b.add_step("Draw", Tool::Blade);
    let id = b.submit("Bench", "two");
    b.wait_waiting(id);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_check(id, 1);
    let view = b.s.jobs.get(id).unwrap();
    let v =
        b.s.execute(
            "journal.note",
            json!({ "text": "The mat slipped" }),
            Origin::Agent,
        )
        .unwrap();
    assert_eq!(v["entry_id"], view.entry_id.as_str());
    assert_eq!(v["job_id"], json!(id));
    // Not known before the job logs its entry.
    assert_eq!(v["document"], serde_json::Value::Null);
    assert_eq!(v["by"], "agent");
    // With its entry id too.
    b.s.execute(
        "journal.note",
        json!({ "entry_id": view.entry_id, "text": "Second" }),
        Origin::Agent,
    )
    .unwrap();
    assert!(b.s.cut_log().get(&view.entry_id).is_none());
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.wait_done(id);
    let log = b.s.cut_log();
    let notes = &log.get(&view.entry_id).unwrap().notes;
    assert_eq!(notes[0].text, "The mat slipped");
    assert_eq!(notes[1].text, "Second");
    assert_eq!(notes[0].by, NoteBy::Agent);
}
