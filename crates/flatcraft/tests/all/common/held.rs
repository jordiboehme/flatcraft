//! A window with the test machine whose steps hold at 42% until let go,
//! and a fake hold of the computer's sleep.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use flatcraft::awake::Awake;
use flatcraft_device::PresetInfo;
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::jobs::JobRunner;
use flatcraft_engine::jobs::state::{JobState, JobView};
use flatcraft_engine::machines::{MachineId, Machines, SaveTo};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

use super::{AppHarness, RunPlan as _, harness_with, import_square, session};

pub fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap()
}

/// Adds a machine of the preset `profile` named `name`, saving into
/// `folder` (a file machine) or with no folder yet.
pub fn add_machine(
    s: &SharedSession,
    profile: &str,
    name: &str,
    folder: Option<PathBuf>,
) -> MachineId {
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
        if let Some(f) = &folder
            && let Some(m) = m.list.iter_mut().find(|m| m.id == new)
        {
            m.save_to = Some(SaveTo::Remember(Some(f.clone())));
        }
        id = Some(new);
    });
    written.unwrap();
    g.machines = fresh;
    id.unwrap()
}

/// The test machine "Workbench test", with the developer switch on and
/// the document on its preset (cardstock).
pub fn test_machine(s: &SharedSession) -> MachineId {
    s.lock().unwrap().prefs.developer = true;
    let id = add_machine(s, "test-machine", "Workbench test", None);
    run(s, "job.set_plotter", json!({ "id": "test-machine" }));
    run(s, "job.set_material", json!({ "id": "cardstock-light" }));
    id
}

pub fn runner(s: &SharedSession) -> Arc<JobRunner> {
    s.lock().unwrap().jobs.clone()
}

pub fn job(s: &SharedSession, id: JobId) -> JobView {
    runner(s).get(id).unwrap()
}

/// A send of the person to `machine`. Returns the job.
pub fn send(s: &SharedSession, machine: &MachineId) -> JobId {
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
pub fn step_until(h: &mut AppHarness, what: &str, done: impl Fn(&AppHarness) -> bool) {
    let start = Instant::now();
    while !done(h) {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Holds every test machine step at 42% until it is let go, honouring
/// pause and stop like a plotter between commands. Other machines run
/// as usual.
#[derive(Clone, Default)]
pub struct Hold(Arc<AtomicBool>, Arc<AtomicBool>);

/// The reason a jammed step fails with.
pub const JAMMED: &str = "The carriage jammed.";

impl Hold {
    pub fn release(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// Steps from now on are held again until let go.
    pub fn hold_again(&self) {
        self.0.store(false, Ordering::SeqCst);
    }

    /// The held steps fail, as a jammed plotter would.
    pub fn jam(&self) {
        self.1.store(true, Ordering::SeqCst);
    }
}

struct HeldTransport(Arc<AtomicBool>, Arc<AtomicBool>);

impl flatcraft_device::Transport for HeldTransport {
    fn send_job(
        &mut self,
        job: &flatcraft_device::gpgl::CheckedJob,
        _name: &str,
        _log: &mut flatcraft_device::bytelog::ByteLog,
        ctl: &mut dyn flatcraft_device::RunControl,
    ) -> Result<flatcraft_device::SendReport, flatcraft_device::TransportError> {
        ctl.progress(0.42);
        while !self.0.load(Ordering::SeqCst) || self.1.load(Ordering::SeqCst) {
            if self.1.load(Ordering::SeqCst) {
                return Err(flatcraft_device::TransportError::Io(JAMMED.into()));
            }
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
            return Ok(Box::new(HeldTransport(self.0.clone(), self.1.clone())));
        }
        flatcraft_engine::jobs::runner::DeviceTransports.open(machine, profile, folder, estimate_s)
    }
}

/// The preset of `machine` in the config dir `dir`, as the app reads it
/// before a job runs again.
pub fn preset_now(
    dir: &std::path::Path,
    machine: &MachineId,
) -> Option<flatcraft_device::PlotterProfile> {
    let machines = Machines::read(dir).ok()?;
    let m = machines.get(machine)?;
    let profiles = flatcraft_device::ProfileStore::load(&dir.join("profiles")).ok()?;
    flatcraft_engine::machines::lined_up_on(&profiles, &m.profile_id, Some(m)).ok()
}

/// Lets the held steps go when a test ends, so no worker outlives it.
pub struct LetGo(pub Hold);

impl Drop for LetGo {
    fn drop(&mut self) {
        self.0.release();
    }
}

/// The fake hold of the computer's sleep: whether it is held now, and
/// how often it was taken and let go.
#[derive(Clone, Default)]
pub struct FakeAwake(pub Arc<Mutex<AwakeLog>>);

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct AwakeLog {
    pub held: bool,
    pub holds: u32,
    pub releases: u32,
}

impl FakeAwake {
    pub fn log(&self) -> AwakeLog {
        self.0.lock().unwrap().clone()
    }
}

impl Awake for FakeAwake {
    fn hold(&mut self) -> bool {
        let mut g = self.0.lock().unwrap();
        g.held = true;
        g.holds += 1;
        true
    }
    fn release(&mut self) {
        let mut g = self.0.lock().unwrap();
        g.held = false;
        g.releases += 1;
    }
}

/// The window's clock, moved by hand.
pub type Clock = Arc<Mutex<Instant>>;

/// A window with a saved square on the test machine, its steps held at
/// 42%, the fake sleep hold and a clock moved by hand.
pub struct Held {
    pub dir: tempfile::TempDir,
    pub s: SharedSession,
    pub h: AppHarness,
    pub clock: Clock,
    pub machine: MachineId,
    pub awake: FakeAwake,
    pub hold: Hold,
    _go: LetGo,
}

pub fn held_window() -> Held {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let machine = test_machine(&s);
    // Saved: no unsaved-changes question comes first.
    run(
        &s,
        "project.save",
        json!({ "path": dir.path().join("Square.flatcraft") }),
    );
    let hold = Hold::default();
    s.lock().unwrap().use_transports(Box::new(hold.clone()));
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let awake = FakeAwake::default();
    let a = awake.clone();
    let mut h = harness_with(&dir, s.clone(), move |app| {
        app.with_clock(move || *c.lock().unwrap())
            .with_awake(Box::new(a))
    });
    h.run_plan();
    Held {
        dir,
        s,
        h,
        clock,
        machine,
        awake,
        hold: hold.clone(),
        _go: LetGo(hold),
    }
}

impl Held {
    /// The person's job on the test machine, started and held at 42%.
    pub fn running_job(&mut self) -> JobId {
        let id = send(&self.s, &self.machine);
        runner(&self.s).start(id, Origin::User, false).unwrap();
        let s = self.s.clone();
        step_until(
            &mut self.h,
            "the job runs at 42%",
            |_| matches!(job(&s, id).state, JobState::Running { progress, .. } if progress > 0.4),
        );
        self.h.run_plan();
        id
    }
}

/// Like [`Hold`], for every machine: a File Output job holds at 42% too.
#[derive(Clone, Default)]
pub struct HoldAll(pub Hold);

impl flatcraft_engine::jobs::TransportFactory for HoldAll {
    fn open(
        &self,
        _machine: &flatcraft_engine::machines::Machine,
        _profile: &flatcraft_device::PlotterProfile,
        _folder: Option<flatcraft_engine::jobs::runner::OutputFolder>,
        _estimate_s: f64,
    ) -> Result<Box<dyn flatcraft_device::Transport + Send>, flatcraft_device::TransportError> {
        Ok(Box::new(HeldTransport(self.0.0.clone(), self.0.1.clone())))
    }
}
