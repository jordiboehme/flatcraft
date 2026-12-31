//! The job runner: one queue and one worker per machine, outside the
//! session lock. Machines run in parallel; on one machine a job holds the
//! machine until its last step, and every knife step waits for the start
//! check first.
//!
//! All state lives behind one mutex. Workers never hold it while a
//! transport runs, and `on_change` listeners are called after it is
//! released, so a listener may read the runner.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Instant, SystemTime};

use flatcraft_device::bytelog::{ByteLog, Dir, LogEntry, PROVISIONAL_IN_EP, PROVISIONAL_OUT_EP};
use flatcraft_device::driver::EndWatch;
use flatcraft_device::{
    Checkpoint, FileTransport, PlotterProfile, RunControl, TestTransport, Transport,
    TransportError, TransportSpec,
};

use super::again::{self, Misfit, When};
use super::check;
use super::entry;
use super::freeze;
use super::log::{JobMarker, LogRow, MarkerEdge, MarkerEnd, SessionLog};
use super::state::{
    CheckReason, FrozenJob, JobId, JobPhase, JobState, JobView, Joined, Payload, Setup, StepState,
    Then,
};
use super::stored;
use crate::begun;
use crate::cutlog::{self, JobEnd, Target};
use crate::earlier::start::Folders;
use crate::earlier::{self, ahead::Ahead};
use crate::locks::RunLock;
use crate::machine_tools::{ToolIn, setup_is_in};
use crate::machines::{self, Machine, MachineId, MachineKind, Machines};
use crate::outlines;
use crate::session::{CommandError, Origin};

/// Refusal of a start, a next step or a resume by an agent while "Allow
/// agents to start jobs" is off.
pub const AGENT_START_REFUSAL: &str = "The person has to start this at the FlatCraft window. They can turn on 'Allow agents to start jobs' in the preferences.";

/// Refusal of a start of a job that does not wait for one.
pub const NOT_WAITING: &str = "This job is not waiting for a start.";

/// Refusal of [`JobRunner::start_if`] when the job waits at another check
/// than the one that was shown.
pub const OTHER_CHECK: &str =
    "This job now waits at another check. Look at it again before you start.";

/// Refusal of an agent's start without the number of the check
/// ([`JobRunner::start_numbered`]) when the job asks again.
pub const ASKS_AGAIN: &str = "This machine or what is ticked as cut on its sheets changed while the check was open, so the job asks again. Read its new check with jobs.get, tell the person what it says, and start it with the number of that check.";

/// Refusal of a plain start while [`super::state::Check::changed_since`]
/// has lines, whoever asks, and of [`JobRunner::start_as_then`] from an
/// agent.
pub const CHANGED_START: &str = "This machine changed since that job ran. Only the person can decide to run it as then, on its card in Jobs.";

/// `jobs.start` on a job that waits for a folder.
pub const FOLDER_WAIT_START: &str =
    "This job waits for a folder. The person picks one at the FlatCraft window.";

/// [`JobRunner::set_folder`] from an agent.
pub const ONLY_THE_PERSON_PICKS: &str = "Only the person picks a folder for a job, at the FlatCraft window. An agent can set a machine's folder with machines.set_folder before it sends.";

/// [`JobRunner::note_saved`] from an agent.
pub const ONLY_THE_PERSON_SAVES: &str =
    "Only the person at the window can save a design for a job. An agent's send never saves.";

/// [`JobRunner::note_saved`] for a job past its first start check.
pub const STARTED_ALREADY: &str =
    "This job has started already, so the file it came from cannot change any more.";

/// `jobs.start` by an agent while the person saves the job's design
/// ([`JobRunner::begin_saving`]).
pub const SAVE_RUNNING: &str =
    "The person is saving the design for this job right now. Start it once the file is written.";

/// Failure of a file job without a folder: the machine asks where to save
/// and nobody answered.
pub const NEEDS_FOLDER: &str = "This machine asks where to save each file, and nobody picked a place, so nothing was written. Send it again from the FlatCraft window.";

/// Why a job on a USB plotter cannot be paused.
pub const PAUSE_WAITS: &str = "FlatCraft cannot pause a USB plotter yet. To halt the job now, pause or cancel on the plotter's touchscreen.";

/// Failure of a job whose machine was removed before it ran.
pub const MACHINE_GONE: &str = "The machine of this job was removed, so nothing was sent.";

/// The highest `-<n>` suffix tried for an export file name.
const MAX_SUFFIX: u32 = 10_000;

/// Opens the transport a job is sent through. A file or test machine gets
/// one per step, so each step is its own complete run; a USB plotter's is
/// opened at the first step and held for the whole job (one connection),
/// then dropped at the end, after a stop or after a failure.
pub trait TransportFactory: Send + Sync {
    /// The transport of `machine` with the profile `profile`. `folder` is
    /// where a file machine writes, already resolved, checked and opened by
    /// the runner ([`OutputFolder`]); `estimate_s` the step's estimated
    /// time (the test machine runs for it).
    fn open(
        &self,
        machine: &Machine,
        profile: &PlotterProfile,
        folder: Option<OutputFolder>,
        estimate_s: f64,
    ) -> Result<Box<dyn Transport + Send>, TransportError>;

    /// Whether the plotter of `machine` (with the profile `profile`) is
    /// there now, for the start check. It may list the USB ports, so the
    /// runner asks without holding its state lock. By default only the test
    /// machine is.
    fn connected(&self, _machine: &MachineId, profile: &PlotterProfile) -> bool {
        machines::kind(profile) == MachineKind::Test
    }

    /// What the start check says about the plotter of `machine`: whether
    /// it is there, what stands in the way of a start, and whether the
    /// link may be send-only. Like [`TransportFactory::connected`] it may
    /// list the USB ports. By default only `connected` is known.
    fn plotter_state(&self, machine: &MachineId, profile: &PlotterProfile) -> PlotterState {
        PlotterState {
            connected: self.connected(machine, profile),
            send_only: profile.is_send_only(),
            ..PlotterState::default()
        }
    }

    /// The person confirmed the Eject marks of `machines` (the mat was
    /// unloaded, or the plotter switched off and on): clears them, never a
    /// reset mark. By default there are none.
    fn confirm_eject(&self, _machines: &[MachineId]) -> Result<(), String> {
        Ok(())
    }

    /// The Eject mark of `machine` as saved now, without listing the USB
    /// ports. By default there is none.
    fn eject_mark(&self, _machine: &MachineId) -> Option<machines::EjectReason> {
        None
    }

    /// The preset `machine` uses now, as saved. `None`: cannot be read.
    /// It reads files, so the runner asks without holding its state lock,
    /// and only for a job that runs again ([`FrozenJob::again`]).
    fn profile_now(&self, _machine: &MachineId) -> Option<PlotterProfile> {
        None
    }
}

/// What the start check says about a plotter ([`TransportFactory::plotter_state`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlotterState {
    /// The plotter is there now.
    pub connected: bool,
    /// Why a job cannot start on it now, in plain words with what to do.
    pub blocked: Option<String>,
    /// Its link may turn out to be send-only: the start check asks
    /// whether the plotter is ready ([`check::READY_HEAD_LEFT`]).
    pub may_be_send_only: bool,
    /// The machine is a send-only cutter ([`PlotterProfile::is_send_only`]):
    /// every step asks [`check::READY_AT_ORIGIN`] first.
    pub send_only: bool,
    /// The Eject marks of this machine and of other machines that may
    /// reach the same plotter, skipping machines whose job this process
    /// sends.
    pub eject: Option<super::usb::EjectAsk>,
}

/// The folder a file step writes into: resolved once, checked (for an
/// agent's job: never inside the config dir) and opened along that same
/// resolved path without following links, so a link swapped in after the
/// check cannot redirect the write.
pub struct OutputFolder {
    /// The folder as the machine names it, for reports and errors.
    pub shown: PathBuf,
    /// The folder, opened. A send never makes it: a folder that is not
    /// there fails the job.
    pub dir: flatcraft_device::fsio::Dir,
}

impl std::fmt::Debug for OutputFolder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OutputFolder")
            .field("shown", &self.shown)
            .finish_non_exhaustive()
    }
}

/// Where a test hook runs while the runner opens a step's folder (see
/// [`JobRunner::set_folder_hook`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderStage {
    /// The folder was resolved and checked, not yet opened.
    Checked,
    /// The folder was opened, nothing is written yet.
    Opened,
}

/// The transports that need no plotter: File Output into the job's folder
/// (opened by the runner) and the test machine on the wall clock. A session
/// sends to USB plotters through [`super::usb::PlotterTransports`], which
/// hands everything else to this one.
pub struct DeviceTransports;

impl TransportFactory for DeviceTransports {
    fn open(
        &self,
        _machine: &Machine,
        profile: &PlotterProfile,
        folder: Option<OutputFolder>,
        estimate_s: f64,
    ) -> Result<Box<dyn Transport + Send>, TransportError> {
        match &profile.transport {
            TransportSpec::File { extension } => {
                let f = folder.ok_or_else(|| TransportError::Io(NEEDS_FOLDER.into()))?;
                Ok(Box::new(
                    FileTransport::in_checked_dir(f.dir, Vec::new(), extension.clone())
                        .with_shown_dir(f.shown),
                ))
            }
            TransportSpec::Test => Ok(Box::new(TestTransport::new(
                estimate_s,
                Box::new(flatcraft_device::RealClock),
            ))),
            TransportSpec::Usb { .. } => Err(TransportError::NotAvailable(
                "internal: this job runner cannot reach USB plotters, so nothing was sent.".into(),
            )),
            TransportSpec::Simulator => Err(TransportError::NotAvailable(
                "The Simulator plays a job in the Simulate view; it takes nothing to send.".into(),
            )),
        }
    }
}

/// The resolved path of the folder `dir` a step writes into. For an
/// agent's job (`agent_config_dir` is the config dir) the folder must stay
/// outside the config dir ([`crate::job::agent_folder`]); this runs at
/// the write, not only at the click, since a folder can be swapped for a
/// link in between.
pub(crate) fn resolve_folder(
    dir: &Path,
    agent_config_dir: Option<&Path>,
) -> Result<PathBuf, String> {
    if !dir.is_absolute() {
        return Err(format!(
            "The save folder '{}' is not an absolute path. Set a full path, like /Users/me/Cuts or C:\\Cuts.",
            dir.display()
        ));
    }
    match agent_config_dir {
        Some(config_dir) => crate::job::agent_folder(dir, config_dir),
        None => crate::commands::project::resolve_strict(dir, usize::MAX)
            .map_err(|e| format!("cannot use the folder {}: {e}", dir.display())),
    }
}

/// One job in the runner.
struct Entry {
    id: JobId,
    name: String,
    machine: MachineId,
    machine_name: String,
    /// Who asked for the job.
    origin: Origin,
    state: JobState,
    job: Option<Arc<FrozenJob>>,
    /// What is known of a joined job before it is planned.
    joined: Joined,
    steps: Vec<(String, StepState)>,
    files: Vec<PathBuf>,
    thumbnail: Arc<Vec<u8>>,
    /// Stop was asked for.
    stop: bool,
    /// Pause was asked for and not yet lifted.
    pause: bool,
    /// The start check that waits now was confirmed.
    go: bool,
    /// The step of the last start check the worker asked.
    asked: Option<usize>,
    /// The check that waits now replaced another one of the same step.
    asks_again: bool,
    /// What changed since the job this one repeats, as the person
    /// accepted it with [`JobRunner::start_as_then`], line by line.
    accepted: Vec<String>,
    /// The folder the person picked for a job that waited for one.
    picked_folder: Option<PathBuf>,
    /// The file the person saved the job's document to before the job
    /// started ([`JobRunner::note_saved`]).
    saved: Option<PathBuf>,
    /// How many saves of the job's design run right now
    /// ([`JobRunner::begin_saving`]): no agent starts the job meanwhile.
    saving: u32,
    /// The machine's folder as read once when the job started
    /// ([`JobRunner::folder_now`]): what its folder check and its write
    /// use, unless the person picked one.
    start_folder: Option<PathBuf>,
    /// The running step's share done.
    progress: f64,
    /// The running step and its estimated time.
    step: usize,
    estimate_s: f64,
    /// What the running step does now.
    phase: JobPhase,
    /// When the running step started, on the runner's clock.
    step_started: Option<Instant>,
    /// The id of the cut log entry of a job that ran, or why it could not
    /// be written.
    cut_log_entry: Option<String>,
    cut_log_error: Option<String>,
    not_ticked: Option<String>,
    /// What the start check said of the earlier cuts, once it came.
    earlier: Option<Vec<String>>,
    /// Why its data is not on disk ([`JobView::not_stored`]).
    not_stored: Option<String>,
    design_not_kept: Option<String>,
    /// When the job ended, RFC 3339 UTC.
    ended_at: Option<String>,
    /// The job holds the connection to its USB plotter, from its first
    /// step until it ends.
    holds_plotter: bool,
    /// The id the job's cut log entry gets, minted when the job is submitted.
    entry_id: String,
}

impl Entry {
    /// Lets go of the design of a job that ended: nothing writes it any
    /// more, and the list keeps ended jobs until the app closes.
    fn release_design(&self) {
        if let Some(job) = &self.job {
            job.design.release();
        }
    }

    fn view(&self) -> JobView {
        JobView {
            id: self.id,
            name: self.name.clone(),
            machine: self.machine.clone(),
            machine_name: self.machine_name.clone(),
            state: self.state.clone(),
            steps: self.steps.clone(),
            estimates_s: self
                .job
                .as_ref()
                .map(|j| j.steps.iter().map(|st| st.estimate_s).collect())
                .unwrap_or_default(),
            mirrors: self
                .job
                .as_ref()
                .map(|j| j.steps.iter().map(|st| st.mirror).collect())
                .unwrap_or_default(),
            tools: self
                .job
                .as_ref()
                .map(|j| j.steps.iter().map(|st| st.tool.tool()).collect())
                .unwrap_or_default(),
            files: self.files.clone(),
            origin: self.job.as_ref().map_or(self.origin, |j| j.origin),
            thumbnail: Arc::clone(&self.thumbnail),
            entry_id: self.entry_id.clone(),
            again_of: self
                .job
                .as_ref()
                .and_then(|j| j.again.as_ref())
                .map(|a| a.of.clone()),
            designs: match &self.job {
                Some(job) => job.designs.clone(),
                None => self.joined.designs.clone(),
            },
            warnings: match &self.job {
                Some(job) => {
                    let earlier = self.earlier.as_ref().unwrap_or(&job.earlier.said);
                    match job.is_joined() {
                        true => job.warnings_with(earlier),
                        false => earlier.clone(),
                    }
                }
                None => self.joined.warnings.clone(),
            },
            cut_log_entry: self.cut_log_entry.clone(),
            cut_log_error: self.cut_log_error.clone(),
            not_ticked: self.not_ticked.clone(),
            not_stored: self.not_stored.clone(),
            design_not_kept: self.design_not_kept.clone(),
            ended_at: self.ended_at.clone(),
            pause_refused: self
                .job
                .as_ref()
                .filter(|j| machines::kind(&j.profile) == MachineKind::Usb)
                .map(|_| PAUSE_WAITS),
            usb: self
                .job
                .as_ref()
                .is_some_and(|j| machines::kind(&j.profile) == MachineKind::Usb),
        }
    }

    /// The running state at `now`: on a USB plotter the time left is the
    /// step's estimate less the time since it started, in every phase (the
    /// plotter cuts on after the last byte); elsewhere the estimate times
    /// the share not sent yet.
    fn running(&self, now: Instant) -> JobState {
        let usb = self
            .job
            .as_ref()
            .is_some_and(|j| machines::kind(&j.profile) == MachineKind::Usb);
        let left_s = match self.step_started {
            Some(started) if usb => {
                self.estimate_s - now.saturating_duration_since(started).as_secs_f64()
            }
            _ => self.estimate_s * (1.0 - self.progress),
        };
        JobState::Running {
            step: self.step,
            progress: self.progress,
            left_s: left_s.max(0.0),
            phase: self.phase,
        }
    }
}

#[derive(Default)]
struct Inner {
    next_id: u64,
    /// The number of the last check ([`super::state::Check::number`]).
    last_check: u64,
    jobs: Vec<Entry>,
    /// Machines with a live worker.
    workers: HashSet<MachineId>,
    /// The failure of the last job on a knife machine, for the next job's
    /// check.
    after_failure: HashMap<MachineId, String>,
    /// What each machine holds after the last step that ran on it.
    setups: HashMap<MachineId, Setup>,
    /// The machines whose tool could not be written into `machines.toml`
    /// when their last step began, with what the file said then (`None`:
    /// it could not be read). While it says the same, `setups` knows best.
    unwritten: HashMap<MachineId, Option<ToolIn>>,
    /// Machines whose last step ended without the plotter saying it was
    /// done (`SendReport::end_confirmed` false), on every kind of machine:
    /// the knife may still move, so their next check asks first
    /// ([`check::END_NOT_SEEN`]). Between the steps of one USB job it is the
    /// only source, since the start check skips the Eject mark of a machine
    /// whose job this process sends. The Eject mark "end not seen" in
    /// `machines.toml` covers a restart and other processes.
    unconfirmed: HashSet<MachineId>,
    /// Goes up when other jobs may be ticked as earlier cuts
    /// ([`JobRunner::ticks_changed`]).
    ticks: u64,
}

impl Inner {
    fn entry(&mut self, id: JobId) -> Option<&mut Entry> {
        self.jobs.iter_mut().find(|e| e.id == id)
    }

    /// The number of a new check.
    fn next_check(&mut self) -> u64 {
        self.last_check += 1;
        self.last_check
    }
}

/// The job engine of one process (see the module docs).
pub struct JobRunner {
    inner: Mutex<Inner>,
    /// Counts the changes of the jobs ([`JobRunner::revision`]).
    revision: std::sync::atomic::AtomicU64,
    /// Woken on every change of `inner`.
    cv: Condvar,
    transports: Box<dyn TransportFactory>,
    listeners: Mutex<Vec<Arc<dyn Fn() + Send + Sync>>>,
    /// Tests only: runs on a worker right after it picked a job, before
    /// the job starts, without the state lock.
    pick_hook: Mutex<Option<PickHook>>,
    /// Tests only: runs on a worker while it opens a step's folder.
    folder_hook: Mutex<Option<FolderHook>>,
    /// Where the cut log and the machines are; `None`: neither is written.
    config_dir: Option<PathBuf>,
    /// With `config_dir`, for the earlier cuts.
    folders: Option<Folders>,
    /// The session log: the bytes the steps sent and read, with a marker
    /// where each job starts and ends. Shared with the sink of each step's
    /// byte log, which adds rows while the transport runs. Memory only.
    byte_log: Arc<Mutex<SessionLog>>,
    /// How often a job changed what `machines.toml` says of a machine
    /// ([`JobRunner::tools_put_in`]).
    tools_put_in: std::sync::atomic::AtomicU64,
    /// What a cut that nobody saw the end of leaves to say
    /// ([`JobRunner::tell_begun`]).
    begun_told: Mutex<Option<String>>,
    /// The clock of the time left ([`JobRunner::set_clock`]).
    clock: Mutex<Clock>,
    /// Says that this FlatCraft is still there, for the notes of the jobs it
    /// cuts ([`begun`]). Taken with the first one.
    run_lock: Mutex<Option<RunLock>>,
    me: Weak<JobRunner>,
}

impl std::fmt::Debug for JobRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobRunner")
            .field("config_dir", &self.config_dir)
            .finish_non_exhaustive()
    }
}

/// A test hook (see [`JobRunner::set_pick_hook`]).
type PickHook = Arc<dyn Fn(&JobRunner, JobId) + Send + Sync>;

/// A test hook (see [`JobRunner::set_folder_hook`]).
type FolderHook = Arc<dyn Fn(FolderStage) + Send + Sync>;

/// The runner's clock (see [`JobRunner::set_clock`]).
type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;

/// Gives a machine back when its worker thread ends by a panic, so the
/// next job starts a new worker. A worker that ends normally gave the
/// machine back under the lock already.
struct WorkerGuard<'a> {
    runner: &'a JobRunner,
    machine: MachineId,
}

impl Drop for WorkerGuard<'_> {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            return;
        }
        let mut g = self.runner.lock();
        g.workers.remove(&self.machine);
        let waiting = g.jobs.iter().any(|e| {
            e.machine == self.machine && matches!(e.state, JobState::Preparing | JobState::Queued)
        });
        if waiting {
            self.runner.ensure_worker(&mut g, &self.machine);
        }
    }
}

/// The connection a job holds to its USB plotter, across its steps.
/// Dropped on every way out of [`JobRunner::run`]: the link closes first
/// (a USB plotter's mark is settled then), then the job no longer counts
/// as sending (`JobRunner::sending_on`). Never dropped with the runner's
/// state lock held.
struct HeldLink<'a> {
    runner: &'a JobRunner,
    id: JobId,
    link: Option<Box<dyn Transport + Send>>,
}

impl Drop for HeldLink<'_> {
    fn drop(&mut self) {
        drop(self.link.take());
        let was = self
            .runner
            .lock()
            .entry(self.id)
            .map(|e| std::mem::replace(&mut e.holds_plotter, false));
        if was == Some(true) {
            self.runner.changed();
        }
    }
}

/// How a step ended, when not done.
enum StepEnd {
    Stopped,
    /// Cancelled on the plotter's touchscreen after the whole step went
    /// out.
    CancelledAtPlotter,
    Failed(String),
}

/// How a wait for the person ended ([`JobRunner::wait_for_start`]).
enum Go {
    Yes,
    /// The job was cancelled.
    Cancelled,
    /// The machine changed while the check was open: these lines are what
    /// differs now. Nothing the check asked counts as confirmed.
    Changed(Vec<String>),
    /// Another tool is in the machine than the check said: it asks again.
    OtherTool,
    /// The job lies otherwise to the earlier cuts than the check said: other
    /// jobs are ticked, or an outline is gone. It asks again.
    OtherTicks,
}

/// The text of a command error without its kind.
fn plain(e: &CommandError) -> String {
    match e {
        CommandError::Refused(m)
        | CommandError::Failed(m)
        | CommandError::InvalidParams(m)
        | CommandError::NotFound(m) => m.clone(),
        other => other.to_string(),
    }
}

/// True if the job at `at` is queued behind an earlier job of its machine
/// that waits for the person or is paused.
fn behind_person(jobs: &[Entry], at: usize) -> bool {
    let e = &jobs[at];
    matches!(e.state, JobState::Queued)
        && jobs[..at].iter().any(|o| {
            o.machine == e.machine
                && matches!(o.state, JobState::Waiting(_) | JobState::Paused { .. })
        })
}

impl JobRunner {
    /// A runner that writes no cut log and remembers nothing about
    /// machines (see [`JobRunner::with_config_dir`]).
    pub fn new(transports: Box<dyn TransportFactory>) -> Arc<Self> {
        Self::build(transports, None)
    }

    /// A runner that appends to the cut log and updates the machines in
    /// `config_dir` after each job, and reads machine names from there.
    /// `profiles_dir` has the presets and the values of the mats.
    pub fn with_config_dir(
        transports: Box<dyn TransportFactory>,
        config_dir: PathBuf,
        profiles_dir: PathBuf,
    ) -> Arc<Self> {
        let folders = Folders {
            config: config_dir,
            profiles: profiles_dir,
        };
        Self::build(transports, Some(folders))
    }

    fn build(transports: Box<dyn TransportFactory>, folders: Option<Folders>) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            inner: Mutex::default(),
            revision: std::sync::atomic::AtomicU64::new(0),
            cv: Condvar::new(),
            transports,
            listeners: Mutex::default(),
            pick_hook: Mutex::default(),
            folder_hook: Mutex::default(),
            config_dir: folders.as_ref().map(|f| f.config.clone()),
            folders,
            byte_log: Arc::default(),
            tools_put_in: std::sync::atomic::AtomicU64::new(0),
            begun_told: Mutex::default(),
            clock: Mutex::new(Arc::new(Instant::now)),
            run_lock: Mutex::default(),
            me: me.clone(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, g: MutexGuard<'a, Inner>) -> MutexGuard<'a, Inner> {
        self.cv.wait(g).unwrap_or_else(PoisonError::into_inner)
    }

    /// Other jobs may be ticked as earlier cuts, or the distance to them is
    /// another one: a job that waits at its start check looks again. Quick.
    pub(crate) fn ticks_changed(&self) {
        self.lock().ticks += 1;
        self.cv.notify_all();
    }

    /// Wakes the waiting threads and tells the listeners. Never call it
    /// while holding the state lock.
    pub(super) fn changed(&self) {
        self.revision
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.cv.notify_all();
        let listeners: Vec<_> = self
            .listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        for f in listeners {
            // A listener that panics is reported and skipped: it must never
            // take a worker down with it.
            if catch_unwind(AssertUnwindSafe(|| f())).is_err() {
                say_on_stderr!("warning: a job listener panicked");
            }
        }
    }

    /// True if the machines file no longer holds machine `id` (a runner
    /// without a config dir, or a file that cannot be read, knows nothing
    /// removed).
    fn removed(&self, id: &MachineId) -> bool {
        self.config_dir
            .as_ref()
            .and_then(|dir| Machines::read(dir).ok())
            .is_some_and(|m| m.get(id).is_none())
    }

    /// The machine `id` as saved now.
    fn machine(&self, id: &MachineId) -> Option<Machine> {
        let dir = self.config_dir.as_ref()?;
        Machines::read(dir).ok()?.get(id).cloned()
    }

    /// Starts a worker for `machine` unless it has one.
    fn ensure_worker(&self, g: &mut Inner, machine: &MachineId) {
        if g.workers.contains(machine) {
            return;
        }
        let Some(me) = self.me.upgrade() else {
            return;
        };
        g.workers.insert(machine.clone());
        let m = machine.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("jobs {}", machine.0))
            .spawn(move || me.work(m));
        if spawned.is_err() {
            g.workers.remove(machine);
        }
    }

    fn push(&self, g: &mut Inner, mut entry: Entry) -> JobId {
        g.next_id += 1;
        entry.id = JobId(g.next_id);
        let id = entry.id;
        let machine = entry.machine.clone();
        g.jobs.push(entry);
        self.ensure_worker(g, &machine);
        id
    }

    fn entry_of(
        job: Option<Arc<FrozenJob>>,
        name: String,
        machine: MachineId,
        machine_name: String,
    ) -> Entry {
        let (steps, thumbnail, state) = match &job {
            Some(j) => (
                j.steps
                    .iter()
                    .map(|s| (s.step.name.clone(), StepState::Pending))
                    .collect(),
                Arc::clone(&j.thumbnail),
                JobState::Queued,
            ),
            None => (Vec::new(), Arc::default(), JobState::Preparing),
        };
        let origin = job.as_ref().map_or(Origin::User, |j| j.origin);
        Entry {
            id: JobId(0),
            name,
            machine,
            machine_name,
            origin,
            state,
            job,
            joined: Joined::default(),
            steps,
            files: Vec::new(),
            thumbnail,
            stop: false,
            pause: false,
            go: false,
            asked: None,
            asks_again: false,
            accepted: Vec::new(),
            picked_folder: None,
            saved: None,
            saving: 0,
            start_folder: None,
            progress: 0.0,
            step: 0,
            estimate_s: 0.0,
            phase: JobPhase::Sending,
            step_started: None,
            cut_log_entry: None,
            cut_log_error: None,
            not_ticked: None,
            earlier: None,
            not_stored: None,
            design_not_kept: None,
            ended_at: None,
            holds_plotter: false,
            entry_id: cutlog::new_id(),
        }
    }

    /// Queues a frozen job on its machine.
    pub fn submit(&self, job: FrozenJob) -> JobId {
        let machine_name = self.name_for(&job);
        let id = self.queue(job, machine_name);
        self.changed();
        id
    }

    /// What the machine of `job` is called. Reads the file with the machines:
    /// never under the session lock.
    pub(super) fn name_for(&self, job: &FrozenJob) -> String {
        self.name_of(&job.machine, &job.profile.name)
    }

    /// What the machine `id` is called, `or` when it is gone. As slow as
    /// [`Self::name_for`].
    pub(super) fn name_of(&self, id: &MachineId, or: &str) -> String {
        self.machine(id).map_or_else(|| or.to_string(), |m| m.name)
    }

    /// [`Self::submit`] without telling anyone: the caller holds a lock that
    /// a listener may need, and calls [`Self::changed`] once it is free.
    /// `machine_name` is that of [`Self::name_for`], asked before the lock.
    pub(super) fn queue(&self, job: FrozenJob, machine_name: String) -> JobId {
        let (name, machine) = (job.name.clone(), job.machine.clone());
        let entry = Self::entry_of(Some(Arc::new(job)), name, machine, machine_name);
        self.push(&mut self.lock(), entry)
    }

    /// Queues a job that is still to be planned: `prepare` (planning on a
    /// snapshot taken at the click, see [`super::freeze`]) runs on a
    /// thread of its own. Until it is done the job is `Preparing` and
    /// holds its place in the machine's queue; a plan that fails makes it
    /// `Failed` with the reason, and nothing is sent. `joined` is what a
    /// job of packed designs shows until it is planned, and when that fails.
    pub fn submit_preparing(
        &self,
        name: String,
        machine: MachineId,
        origin: Origin,
        joined: Joined,
        prepare: Box<dyn FnOnce() -> Result<FrozenJob, CommandError> + Send>,
    ) -> JobId {
        let machine_name = self.name_of(&machine, &machine.0);
        let id = self.queue_preparing(name, machine, machine_name, origin, joined);
        self.plan(id, prepare);
        id
    }

    /// The place in the queue of [`Self::submit_preparing`], without telling
    /// anyone: the caller holds a lock that a listener may need, and calls
    /// [`Self::plan`] once it is free. `machine_name` is that of
    /// [`Self::name_of`], asked before the lock.
    pub(super) fn queue_preparing(
        &self,
        name: String,
        machine: MachineId,
        machine_name: String,
        origin: Origin,
        joined: Joined,
    ) -> JobId {
        let mut entry = Self::entry_of(None, name, machine, machine_name);
        entry.origin = origin;
        entry.joined = joined;
        self.push(&mut self.lock(), entry)
    }

    /// Tells the listeners of job `id` and plans it with `prepare`, see
    /// [`Self::submit_preparing`].
    pub(super) fn plan(
        &self,
        id: JobId,
        prepare: Box<dyn FnOnce() -> Result<FrozenJob, CommandError> + Send>,
    ) {
        self.changed();
        let Some(me) = self.me.upgrade() else {
            return;
        };
        let spawned = std::thread::Builder::new()
            .name(format!("prepare job {}", id.0))
            .spawn(move || {
                let result = catch_unwind(AssertUnwindSafe(prepare)).unwrap_or_else(|_| {
                    Err(CommandError::Failed(
                        "internal: planning the job crashed. This is a bug, please report it."
                            .into(),
                    ))
                });
                me.prepared(id, result);
            });
        if spawned.is_err() {
            self.prepared(
                id,
                Err(CommandError::Failed(
                    "cannot start a thread to plan the job".into(),
                )),
            );
        }
    }

    /// The end of planning job `id`.
    fn prepared(&self, id: JobId, result: Result<FrozenJob, CommandError>) {
        {
            let mut g = self.lock();
            let Some(e) = g.entry(id) else { return };
            if e.state != JobState::Preparing {
                return;
            }
            match result {
                Ok(job) if job.machine != e.machine => {
                    e.state = JobState::Failed(
                        "internal: the job was planned for another machine, so nothing was sent."
                            .into(),
                    );
                    e.ended_at = Some(cutlog::now());
                }
                Ok(mut job) => {
                    // The job keeps who asked for it at the click.
                    job.origin = e.origin;
                    let ready = Self::entry_of(
                        Some(Arc::new(job)),
                        String::new(),
                        e.machine.clone(),
                        String::new(),
                    );
                    let job = ready.job.clone().expect("frozen");
                    e.name = job.name.clone();
                    e.steps = ready.steps;
                    e.thumbnail = ready.thumbnail;
                    e.job = Some(job);
                    e.state = JobState::Queued;
                    let m = e.machine.clone();
                    self.ensure_worker(&mut g, &m);
                }
                Err(err) => {
                    e.state = JobState::Failed(plain(&err));
                    e.ended_at = Some(cutlog::now());
                }
            }
        }
        self.changed();
    }

    /// Confirms the start check of job `id`: starts it, continues it to its
    /// next step or resumes it. Agents may only while "Allow agents to
    /// start jobs" is on (`allow_agent_cuts`).
    pub fn start(
        &self,
        id: JobId,
        origin: Origin,
        allow_agent_cuts: bool,
    ) -> Result<(), CommandError> {
        self.start_numbered(id, None, origin, allow_agent_cuts)
    }

    /// [`Self::start`] of the check `number` ([`super::state::Check::number`]):
    /// another one is refused with [`OTHER_CHECK`]. Without a number an
    /// agent's start of a job that asks again, because its machine changed
    /// while its check was open, is refused with [`ASKS_AGAIN`]: the agent
    /// may only know the check of before.
    pub fn start_numbered(
        &self,
        id: JobId,
        number: Option<u64>,
        origin: Origin,
        allow_agent_cuts: bool,
    ) -> Result<(), CommandError> {
        self.start_checked(id, number, None, None, origin, allow_agent_cuts)
    }

    /// [`Self::start`], only while job `id` still waits at the check of
    /// step `step` (0-based) for `reason`, the check `number` that was
    /// shown. A job
    /// that waits at another check is refused with [`OTHER_CHECK`], so a
    /// click on a check that is out of date never starts the next step.
    pub fn start_if(
        &self,
        id: JobId,
        number: u64,
        step: usize,
        reason: &CheckReason,
        origin: Origin,
        allow_agent_cuts: bool,
    ) -> Result<(), CommandError> {
        let shown = Some((step, reason));
        self.start_checked(id, Some(number), shown, None, origin, allow_agent_cuts)
    }

    /// The person's "Run it as then" on the check `number` that showed `lines`
    /// ([`super::state::Check::changed_since`]) for step `step` (0-based)
    /// and `reason`.
    pub fn start_as_then(
        &self,
        id: JobId,
        number: u64,
        step: usize,
        reason: &CheckReason,
        lines: &[String],
        origin: Origin,
    ) -> Result<(), CommandError> {
        if origin == Origin::Agent {
            return Err(CommandError::Refused(CHANGED_START.into()));
        }
        let shown = Some((step, reason));
        self.start_checked(id, Some(number), shown, Some(lines), origin, false)
    }

    /// The one way past a check. `as_then` are the lines the person
    /// decided to run the job in spite of; without them a check with
    /// lines is refused, whoever asks.
    fn start_checked(
        &self,
        id: JobId,
        number: Option<u64>,
        shown: Option<(usize, &CheckReason)>,
        as_then: Option<&[String]>,
        origin: Origin,
        allow_agent_cuts: bool,
    ) -> Result<(), CommandError> {
        // The go of a Resume check lets the bytes run at once, so a
        // repeated job is compared here, before the state lock: it reads
        // files.
        let compared = self.compared_at_resume(id);
        let mut held = Ok(());
        {
            let mut g = self.lock();
            // For a check that asks again.
            let next = g.next_check();
            let e = g
                .entry(id)
                .ok_or_else(|| CommandError::NotFound(format!("job {}", id.0)))?;
            let JobState::Waiting(check) = &e.state else {
                return Err(CommandError::Refused(NOT_WAITING.into()));
            };
            if number.is_some_and(|n| n != check.number) {
                return Err(CommandError::Refused(OTHER_CHECK.into()));
            }
            // An agent may only know the check of before. The lines of a
            // changed preset are the person's to decide, and say so below.
            if number.is_none()
                && origin == Origin::Agent
                && e.asks_again
                && check.changed_since.is_empty()
            {
                return Err(CommandError::Refused(ASKS_AGAIN.into()));
            }
            if let Some((step, reason)) = shown
                && (check.step_index != step || check.reason != *reason)
            {
                return Err(CommandError::Refused(OTHER_CHECK.into()));
            }
            if check.reason == CheckReason::Folder {
                return Err(CommandError::Refused(FOLDER_WAIT_START.into()));
            }
            match as_then {
                Some(lines) if lines != check.changed_since => {
                    return Err(CommandError::Refused(OTHER_CHECK.into()));
                }
                None if !check.changed_since.is_empty() => {
                    return Err(CommandError::Refused(CHANGED_START.into()));
                }
                _ => {}
            }
            // The Simulator cuts nothing: an agent may play it on.
            let plays = e.job.as_ref().is_some_and(|j| {
                matches!(
                    j.steps.first().map(|s| &s.payload),
                    Some(Payload::Simulate(_))
                )
            });
            if origin == Origin::Agent && !allow_agent_cuts && !plays {
                return Err(CommandError::Refused(AGENT_START_REFUSAL.into()));
            }
            // Read in the hold that lets the job go, so no agent start
            // slips in between the save's check and its mark.
            if origin == Origin::Agent && e.saving > 0 {
                return Err(CommandError::Refused(SAVE_RUNNING.into()));
            }
            let resumes = check.reason == CheckReason::Resume;
            if resumes && let Some(job) = e.job.as_ref().filter(|j| j.again.is_some()) {
                let knife = machines::kind(&job.profile).moves_a_knife();
                match compared {
                    Some((step, Ok(now))) if step == check.step_index => {
                        // Without a knife and without a change there is
                        // nothing to ask.
                        if now != check.changed_since && (knife || !now.is_empty()) {
                            let mut c = check.clone();
                            c.changed_since = now;
                            c.number = next;
                            e.asks_again = true;
                            e.state = JobState::Waiting(c);
                            held = Err(CommandError::Refused(OTHER_CHECK.into()));
                        }
                    }
                    // Back to the pause, which was never lifted.
                    Some((step, Err(why))) if step == check.step_index => {
                        e.state = JobState::Paused {
                            step,
                            progress: e.progress,
                        };
                        held = Err(CommandError::Refused(why));
                    }
                    // The check came up after the look, so it was not
                    // compared.
                    _ => return Err(CommandError::Refused(OTHER_CHECK.into())),
                }
            }
            if held.is_ok() {
                e.accepted
                    .extend(as_then.unwrap_or_default().iter().cloned());
                if resumes {
                    e.pause = false;
                    e.state = e.running(self.now());
                } else {
                    e.go = true;
                }
            }
        }
        self.changed();
        held
    }

    /// What [`Self::compared`] says now of a repeated job that waits at its
    /// Resume check, with the step; `None` for every other job.
    fn compared_at_resume(&self, id: JobId) -> Option<(usize, Result<Vec<String>, String>)> {
        let (job, step) = {
            let g = self.lock();
            let e = g.jobs.iter().find(|e| e.id == id)?;
            let job = e.job.as_ref().filter(|j| j.again.is_some())?;
            match &e.state {
                JobState::Waiting(c) if c.reason == CheckReason::Resume => {
                    (Arc::clone(job), c.step_index)
                }
                _ => return None,
            }
        };
        Some((step, self.compared(&job, step, When::Paused)))
    }

    /// The person's answer to a job that waits for a folder: the job saves
    /// into `folder` and goes on. On a machine that remembers its folder,
    /// `folder` becomes that folder (the job is frozen already). Only the
    /// person picks (the window's save dialog); an agent is refused.
    pub fn set_folder(
        &self,
        id: JobId,
        folder: PathBuf,
        origin: Origin,
    ) -> Result<(), CommandError> {
        if origin == Origin::Agent {
            return Err(CommandError::Refused(ONLY_THE_PERSON_PICKS.into()));
        }
        if !folder.is_dir() {
            return Err(CommandError::Refused(format!(
                "{} is not a folder.",
                folder.display()
            )));
        }
        let waiting = |g: &mut Inner| -> Result<MachineId, CommandError> {
            let e = g
                .entry(id)
                .ok_or_else(|| CommandError::NotFound(format!("job {}", id.0)))?;
            match &e.state {
                JobState::Waiting(c) if c.reason == CheckReason::Folder => Ok(e.machine.clone()),
                _ => Err(CommandError::Refused(
                    "This job is not waiting for a folder.".into(),
                )),
            }
        };
        let machine = waiting(&mut self.lock())?;
        // The pick is written before the job goes on: the jobs queued
        // behind it on this machine read it when they start.
        self.remember_folder(&machine, &folder);
        {
            let mut g = self.lock();
            waiting(&mut g)?;
            let e = g.entry(id).expect("checked just now");
            e.picked_folder = Some(folder);
            e.go = true;
        }
        self.changed();
        Ok(())
    }

    /// The person saved the job's document before the job started: its
    /// cut log entry names `path` (and its file stem as the document), and
    /// `unsaved_changes` stays false. Only while job `id` is preparing,
    /// queued, or waits at the start check of its first step (a start or
    /// after a failure); later it is refused with [`STARTED_ALREADY`]. An
    /// agent is refused with [`ONLY_THE_PERSON_SAVES`].
    pub fn note_saved(&self, id: JobId, path: PathBuf, origin: Origin) -> Result<(), CommandError> {
        if origin == Origin::Agent {
            return Err(CommandError::Refused(ONLY_THE_PERSON_SAVES.into()));
        }
        {
            let mut g = self.lock();
            let e = g
                .entry(id)
                .ok_or_else(|| CommandError::NotFound(format!("job {}", id.0)))?;
            let before_start = match &e.state {
                JobState::Preparing | JobState::Queued => true,
                JobState::Waiting(c) => {
                    c.step_index == 0
                        && matches!(c.reason, CheckReason::Start | CheckReason::AfterFailure(_))
                }
                _ => false,
            };
            if !before_start {
                return Err(CommandError::Refused(STARTED_ALREADY.into()));
            }
            e.saved = Some(path);
        }
        self.changed();
        Ok(())
    }

    /// The person starts saving the design of job `id` for it: only while
    /// the job waits at the start check of its first step (a start or
    /// after a failure) and that check was not confirmed yet; else
    /// [`STARTED_ALREADY`]. Until [`Self::end_saving`], an agent's start
    /// of the job is refused with [`SAVE_RUNNING`].
    pub fn begin_saving(&self, id: JobId) -> Result<(), CommandError> {
        let mut g = self.lock();
        let e = g
            .entry(id)
            .ok_or_else(|| CommandError::NotFound(format!("job {}", id.0)))?;
        let first_check = match &e.state {
            JobState::Waiting(c) => {
                c.step_index == 0
                    && matches!(c.reason, CheckReason::Start | CheckReason::AfterFailure(_))
            }
            _ => false,
        };
        if !first_check || e.go {
            return Err(CommandError::Refused(STARTED_ALREADY.into()));
        }
        e.saving += 1;
        Ok(())
    }

    /// True while a save [`Self::begin_saving`] marked for job `id` runs.
    pub fn is_saving(&self, id: JobId) -> bool {
        self.lock().entry(id).is_some_and(|e| e.saving > 0)
    }

    /// One save [`Self::begin_saving`] marked ended, written or not. Call
    /// it once for every `begin_saving` that succeeded, never for one that
    /// was refused: the mark counts the saves that run.
    pub fn end_saving(&self, id: JobId) {
        if let Some(e) = self.lock().entry(id) {
            e.saving = e.saving.saturating_sub(1);
        }
    }

    /// The path [`Self::note_saved`] put on job `id`, if any.
    pub fn saved_path(&self, id: JobId) -> Option<PathBuf> {
        self.lock().jobs.iter().find(|e| e.id == id)?.saved.clone()
    }

    /// Keeps `folder` as the folder of `machine` in `machines.toml`, if
    /// the machine remembers its folder.
    fn remember_folder(&self, machine: &MachineId, folder: &Path) {
        if let Some(dir) = &self.config_dir
            && let Ok(current) = Machines::read(dir)
        {
            let (_, written) = Machines::update(dir, &current, |m| {
                if let Some(m) = m.list.iter_mut().find(|m| &m.id == machine)
                    && matches!(m.saving(), machines::SaveTo::Remember(_))
                {
                    m.save_to = Some(machines::SaveTo::Remember(Some(folder.to_path_buf())));
                }
            });
            if let Err(e) = written {
                say_on_stderr!("warning: cannot remember the folder: {e}");
            }
        }
    }

    /// Notes in `machines.toml` that the tool of step `i` of `job` is in its
    /// machine: the step begins, so the person put it in. Only on a machine
    /// with a list of tools. An export is cut by another app.
    fn put_tool_in(&self, job: &FrozenJob, i: usize) {
        let Some(dir) = &self.config_dir else { return };
        if machines::kind(&job.profile) == MachineKind::Export {
            return;
        }
        let Ok(current) = Machines::read(dir) else {
            self.lock().unwritten.insert(job.machine.clone(), None);
            return;
        };
        let Some(was) = current
            .get(&job.machine)
            .filter(|m| m.blade_tool().is_some())
        else {
            self.lock().unwritten.remove(&job.machine);
            return;
        };
        let setup = check::setup_after(job, i);
        let (_, written) = Machines::update(dir, &current, |all| {
            if let Some(m) = all.list.iter_mut().find(|m| m.id == job.machine) {
                setup_is_in(m, &setup);
            }
        });
        if let Err(e) = written {
            say_on_stderr!("warning: cannot note the tool in the machine: {e}");
            let said = Some(ToolIn::of(was));
            self.lock().unwritten.insert(job.machine.clone(), said);
            return;
        }
        self.lock().unwritten.remove(&job.machine);
        self.tools_put_in
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    /// What is in the machine of `job` before its step `i`. On a machine with
    /// a list of tools `machines.toml` says the tool: other windows and the
    /// person write it there too.
    fn is_in(&self, job: &FrozenJob, i: usize) -> Setup {
        // Read before the state lock.
        let machine = self.machine(&job.machine);
        let mut g = self.lock();
        let before = match i.checked_sub(1) {
            Some(last) => check::setup_after(job, last),
            None => g
                .setups
                .get(&job.machine)
                .cloned()
                .unwrap_or_else(|| job.previous.clone()),
        };
        let Some(m) = machine.filter(|m| m.blade_tool().is_some()) else {
            return before;
        };
        match g.unwritten.get_mut(&job.machine) {
            Some(said) if said.as_ref().is_none_or(|said| *said == ToolIn::of(&m)) => {
                *said = Some(ToolIn::of(&m));
                before
            }
            _ => {
                g.unwritten.remove(&job.machine);
                freeze::with_tool_in(before, &m)
            }
        }
    }

    /// `job` with the blades of its machine that it was made for
    /// ([`entry::with_its_blades`]).
    fn with_its_blades<'a>(&self, job: &'a FrozenJob) -> Cow<'a, FrozenJob> {
        entry::with_its_blades(job, self.machine(&job.machine).as_ref())
    }

    /// `job` as the start check says it: [`Self::with_its_blades`], each tool
    /// under the name it has now, in the notes too, and no number for a blade
    /// that has no numbered cap any more. Only for what is said: the job and
    /// what is noted as in the machine keep the frozen names.
    fn as_said<'a>(&self, job: &'a FrozenJob) -> Cow<'a, FrozenJob> {
        let mut named = self.with_its_blades(job);
        let Some(m) = self.machine(&job.machine) else {
            return named;
        };
        for i in 0..named.steps.len() {
            let then = named.steps[i].tool.name().map(str::to_string);
            if let Some(name) = again::name_today(&named.steps[i], &m) {
                let step = &mut named.to_mut().steps[i];
                step.tool = step.tool.clone().named(Some(name));
            }
            if named.steps[i].values_note.is_some() || named.steps[i].tool_note.is_some() {
                again::notes_today(&mut named.to_mut().steps[i], then.as_deref(), &m);
            }
            // This blade has no numbered cap: nobody can turn it to the number
            // the job was made with.
            if again::lost_its_cap(&named.steps[i], &m, &job.profile) {
                let step = &mut named.to_mut().steps[i];
                step.tool = step.tool.clone().without_cap();
                step.blade_depth = None;
            }
        }
        named
    }

    /// How often a job of this process changed the tool in a machine, or was
    /// ticked as an earlier cut ([`earlier`]): a session reads `machines.toml` again when it grew
    /// ([`crate::session::Session::follow_tools`]).
    pub fn tools_put_in(&self) -> u64 {
        self.tools_put_in.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Keeps what [`begun`] has to say until the window shows it
    /// ([`crate::session::Session::take_prefs_warning`]).
    pub(crate) fn tell_begun(&self, told: Option<String>) {
        let Some(new) = told else { return };
        let mut all = self.begun_told.lock().unwrap_or_else(|e| e.into_inner());
        *all = Some(match all.take() {
            Some(before) => format!("{before}\n{new}"),
            None => new,
        });
    }

    pub(crate) fn take_begun_told(&self) -> Option<String> {
        let mut all = self.begun_told.lock().unwrap_or_else(|e| e.into_inner());
        all.take()
    }

    /// Whether job `id` may be paused: not a job on a USB plotter
    /// ([`PAUSE_WAITS`]). For a job that is not there it says yes; the
    /// pause then does nothing.
    pub fn can_pause(&self, id: JobId) -> Result<(), &'static str> {
        let refused = self
            .lock()
            .jobs
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.view().pause_refused);
        refused.map_or(Ok(()), Err)
    }

    /// Pauses a running job at its next safe point. A job on a USB plotter
    /// is not paused ([`JobRunner::can_pause`]).
    pub fn pause(&self, id: JobId) {
        if self.can_pause(id).is_err() {
            return;
        }
        {
            let mut g = self.lock();
            let Some(e) = g.entry(id) else { return };
            if !matches!(e.state, JobState::Running { .. }) {
                return;
            }
            e.pause = true;
            e.state = JobState::Paused {
                step: e.step,
                progress: e.progress,
            };
        }
        self.changed();
    }

    /// Resumes a paused job. On a knife machine the start check comes
    /// first, since the mat may have been touched. A repeated job is
    /// compared with its machine again: when that changed, the check comes
    /// on every kind of machine and only the person passes it; when the
    /// job does not fit any more, or nobody can tell, the reason comes back
    /// and the job stays paused.
    pub fn resume(&self, id: JobId) -> Result<(), CommandError> {
        // Whether the plotter is there is asked before the state lock: it
        // may list the USB ports. So is what changed: it reads files.
        let (connected, step, changed, said) = {
            let g = self.lock();
            let Some((job, step, paused)) = g.jobs.iter().find(|e| e.id == id).and_then(|e| {
                let paused = matches!(e.state, JobState::Paused { .. });
                Some((e.job.clone()?, e.step, paused))
            }) else {
                return Ok(());
            };
            drop(g);
            let changed = match paused {
                true => self.compared(&job, step, When::Paused),
                false => Ok(Vec::new()),
            };
            let connected = machines::kind(&job.profile)
                .moves_a_knife()
                .then(|| self.transports.connected(&job.machine, &job.profile));
            // The names of now, for the check line.
            let said = self.as_said(&job).into_owned();
            (connected, paused.then_some(step), changed, said)
        };
        {
            let mut g = self.lock();
            let number = g.next_check();
            let Some(e) = g.entry(id) else { return Ok(()) };
            if !matches!(e.state, JobState::Paused { .. }) {
                return Ok(());
            }
            let Some(job) = e.job.clone() else {
                return Ok(());
            };
            // Paused only after the look, or in another step meanwhile:
            // that was not compared.
            if job.again.is_some() && step != Some(e.step) {
                return Err(CommandError::Refused(OTHER_CHECK.into()));
            }
            let changed = changed.map_err(CommandError::Refused)?;
            let knife = machines::kind(&job.profile).moves_a_knife();
            if knife || !changed.is_empty() {
                let before = job.previous.clone();
                let name = e.machine_name.clone();
                let i = e.step;
                let connected = connected.unwrap_or(false);
                let mut c = check::build(CheckReason::Resume, &said, &name, connected, i, &before);
                // A resume goes on with the same step: nothing changes,
                // but the step's note (its first hand action) is said
                // again, since the person may have forgotten it.
                let note = job.steps[i].step.note.trim();
                c.hand_actions = (knife && !note.is_empty())
                    .then(|| note.to_string())
                    .into_iter()
                    .collect();
                c.machine_changes.clear();
                c.info.clear();
                c.tool_notes = 0;
                c.changed_since = changed;
                c.number = number;
                e.asks_again = false;
                e.state = JobState::Waiting(c);
            } else {
                e.pause = false;
                e.state = e.running(self.now());
            }
        }
        self.changed();
        Ok(())
    }

    /// Stops a job: the running step stops at its next checkpoint, a
    /// waiting job ends, and the steps not run are dropped. A job that has
    /// not started is cancelled.
    pub fn stop(&self, id: JobId) {
        {
            let mut g = self.lock();
            let Some(e) = g.entry(id) else { return };
            match e.state {
                JobState::Preparing | JobState::Queued => {
                    e.state = JobState::Cancelled;
                    e.ended_at = Some(cutlog::now());
                    e.release_design();
                }
                JobState::Waiting(_) | JobState::Running { .. } | JobState::Paused { .. } => {
                    e.stop = true;
                }
                _ => return,
            }
        }
        self.changed();
    }

    /// Removes a job that is preparing, queued or waiting for its first
    /// start. A job that waits between steps or to resume has run already:
    /// it is stopped instead.
    pub fn cancel(&self, id: JobId) {
        {
            let mut g = self.lock();
            let Some(e) = g.entry(id) else { return };
            match e.state {
                JobState::Preparing | JobState::Queued => {
                    e.state = JobState::Cancelled;
                    e.ended_at = Some(cutlog::now());
                    e.release_design();
                }
                JobState::Waiting(_) => {
                    if e.steps.iter().all(|(_, s)| *s == StepState::Pending) {
                        e.state = JobState::Cancelled;
                        e.ended_at = Some(cutlog::now());
                        e.release_design();
                    } else {
                        e.stop = true;
                    }
                }
                _ => return,
            }
        }
        self.changed();
    }

    /// A number that changes with every change of a job, so a reader
    /// (the window's Prepare bar) knows when to read the jobs again.
    pub fn revision(&self) -> u64 {
        self.revision.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// What the Prepare bar shows of the machine `machine`: how many of its
    /// jobs are not finished, and the folder its newest done job wrote
    /// into. Reads the jobs in place, without copying them.
    pub fn machine_summary(&self, machine: &MachineId) -> (usize, Option<PathBuf>) {
        let g = self.lock();
        let mine = || g.jobs.iter().filter(|e| &e.machine == machine);
        let active = mine().filter(|e| e.state.is_active()).count();
        let written = mine()
            .filter(|e| e.state == JobState::Done)
            .filter_map(|e| e.files.first())
            .next_back()
            .and_then(|f| f.parent())
            .map(PathBuf::from);
        (active, written)
    }

    /// Every job of this process, oldest first.
    pub fn jobs(&self) -> Vec<JobView> {
        self.lock().jobs.iter().map(Entry::view).collect()
    }

    /// The frozen job of `id`, once it is planned; `None` for a job that
    /// is still prepared, failed to plan, or is unknown.
    pub fn frozen(&self, id: JobId) -> Option<Arc<FrozenJob>> {
        self.lock().jobs.iter().find(|e| e.id == id)?.job.clone()
    }

    /// The document the cut `entry` of the log was sent from in this
    /// process, as it was at the click. A job run again has none of its
    /// own: then it is the one of the job it repeats.
    pub fn sent_from(&self, entry: &str) -> Option<super::state::DocAtClick> {
        let g = self.lock();
        let mut entry = entry.to_string();
        // Each step goes to an older job, so it ends.
        for e in g.jobs.iter().rev() {
            if e.entry_id != entry {
                continue;
            }
            let job = e.job.as_ref()?;
            if job.at_click.is_some() {
                return job.at_click;
            }
            entry.clone_from(&job.again.as_ref()?.of);
        }
        None
    }

    pub fn get(&self, id: JobId) -> Option<JobView> {
        self.lock()
            .jobs
            .iter()
            .find(|e| e.id == id)
            .map(Entry::view)
    }

    /// Tests only: `f` runs on a worker right after it picked job `id` from
    /// its queue and let go of the state lock, before the job starts.
    #[doc(hidden)]
    pub fn set_pick_hook(&self, f: impl Fn(&JobRunner, JobId) + Send + Sync + 'static) {
        *self
            .pick_hook
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(f));
    }

    /// Tests only: `f` becomes the clock the time left of a running step
    /// is counted on (by default [`Instant::now`]). It is called with the
    /// state lock held, so it must not call the runner.
    #[doc(hidden)]
    pub fn set_clock(&self, f: impl Fn() -> Instant + Send + Sync + 'static) {
        *self.clock.lock().unwrap_or_else(PoisonError::into_inner) = Arc::new(f);
    }

    /// Now, on the runner's clock.
    fn now(&self) -> Instant {
        let clock = Arc::clone(&self.clock.lock().unwrap_or_else(PoisonError::into_inner));
        clock()
    }

    /// Tests only: ends job `id` as cancelled whatever its state, as no
    /// public call does for a job that ran a step. It reaches the early
    /// exits of a worker (`run`), which must let go of the plotter too.
    #[doc(hidden)]
    pub fn force_cancel(&self, id: JobId) {
        if let Some(e) = self.lock().entry(id) {
            e.state = JobState::Cancelled;
        }
        self.changed();
    }

    /// Tests only: `f` runs on a worker while it opens the folder of a
    /// file step, once the folder is checked and once it is opened.
    #[doc(hidden)]
    pub fn set_folder_hook(&self, f: impl Fn(FolderStage) + Send + Sync + 'static) {
        *self
            .folder_hook
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(f));
    }

    fn folder_hook(&self, stage: FolderStage) {
        let hook = self
            .folder_hook
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(hook) = hook {
            hook(stage);
        }
    }

    /// Waits until job `id` has ended, waits for the person (a folder to
    /// pick, the check between the steps the Simulator plays), or is queued behind a job of its machine that waits for
    /// the person (which can take forever), and returns it; `None` for an
    /// unknown job. Never call it while holding the session lock.
    pub fn wait_settled(&self, id: JobId) -> Option<JobView> {
        let mut g = self.lock();
        loop {
            let at = g.jobs.iter().position(|e| e.id == id)?;
            let e = &g.jobs[at];
            // A folder to pick, or the check between the steps the
            // Simulator plays: the person acts next.
            let waits = matches!(&e.state, JobState::Waiting(_));
            if !e.state.is_active() || waits || behind_person(&g.jobs, at) {
                return Some(e.view());
            }
            g = self.wait(g);
        }
    }

    /// True if job `id` is queued behind a job of its machine that waits
    /// for the person (a check, a folder) or is paused: it only moves when
    /// the person acts.
    pub fn waits_behind_person(&self, id: JobId) -> bool {
        let g = self.lock();
        g.jobs
            .iter()
            .position(|e| e.id == id)
            .is_some_and(|at| behind_person(&g.jobs, at))
    }

    /// Waits until job `id` has ended (done, failed, stopped or
    /// cancelled) and returns it; `None` for an unknown job. Never call it
    /// while holding the session lock: a listener may need that lock.
    pub fn wait_finished(&self, id: JobId) -> Option<JobView> {
        let mut g = self.lock();
        loop {
            let e = g.jobs.iter().find(|e| e.id == id)?;
            if !e.state.is_active() {
                return Some(e.view());
            }
            g = self.wait(g);
        }
    }

    /// Waits until job `id` has found its place: planned, and either
    /// behind another job of its machine or past being queued (waiting
    /// for its check, running, ended). Returns it; `None` for an unknown
    /// job. Never call it while holding the session lock.
    pub fn wait_placed(&self, id: JobId) -> Option<JobView> {
        let mut g = self.lock();
        loop {
            let at = g.jobs.iter().position(|e| e.id == id)?;
            let e = &g.jobs[at];
            let placed = match e.state {
                JobState::Preparing => false,
                JobState::Queued => g.jobs[..at]
                    .iter()
                    .any(|o| o.machine == e.machine && o.state.is_active()),
                _ => true,
            };
            if placed {
                return Some(e.view());
            }
            g = self.wait(g);
        }
    }

    /// Calls `f` after every change of a job, on the thread that changed
    /// it, without any lock of the runner held.
    pub fn on_change(&self, f: Box<dyn Fn() + Send + Sync>) {
        self.listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Arc::from(f));
    }

    /// True while a job on `machine` is being sent: a step runs or is
    /// paused in the middle, or the job holds its USB connection (also
    /// while it waits for the person between its steps).
    pub fn sending_on(&self, machine: &MachineId) -> bool {
        self.lock().jobs.iter().any(|e| {
            &e.machine == machine
                && (e.holds_plotter
                    || matches!(e.state, JobState::Running { .. } | JobState::Paused { .. }))
        })
    }

    /// True while a step of a job runs on `machine` or is paused in the
    /// middle. A job that waits at its start check does not count.
    pub fn cutting_on(&self, machine: &MachineId) -> bool {
        self.lock().jobs.iter().any(|e| {
            &e.machine == machine
                && matches!(e.state, JobState::Running { .. } | JobState::Paused { .. })
        })
    }

    /// True while a job is preparing, queued, waiting, running or paused.
    pub fn busy(&self) -> bool {
        self.lock().jobs.iter().any(|e| e.state.is_active())
    }

    /// The person said the plotter of `machine` is done with the last job
    /// (the window's "It is done", "I pressed Eject" or "I turned it off
    /// and on again"): its next check does not ask about an end this
    /// process did not see ([`check::END_NOT_SEEN`]) again.
    pub fn end_confirmed_by_person(&self, machine: &MachineId) {
        self.lock().unconfirmed.remove(machine);
    }

    /// How many jobs are not finished: preparing, queued, waiting, running
    /// or paused.
    pub fn unfinished(&self) -> usize {
        self.lock()
            .jobs
            .iter()
            .filter(|e| e.state.is_active())
            .count()
    }

    /// True while a job is at work on a machine that moves a knife (a
    /// plotter, the test machine): it runs, is paused, waits at its Resume
    /// check (its step is half done) or at the check before its next step
    /// (the material is in the machine). A job that waits at its start
    /// check does not count: nothing moves yet.
    pub fn knife_at_work(&self) -> bool {
        self.lock().jobs.iter().any(|e| {
            let at_work = match &e.state {
                JobState::Running { .. } | JobState::Paused { .. } => true,
                JobState::Waiting(c) => {
                    matches!(c.reason, CheckReason::Resume | CheckReason::NextStep)
                }
                _ => false,
            };
            at_work
                && e.job
                    .as_ref()
                    .is_some_and(|j| machines::kind(&j.profile).moves_a_knife())
        })
    }

    /// Stops every job at once, for quitting: jobs that have not started
    /// are cancelled, and a running, paused or waiting job stops at its
    /// next checkpoint. All under one lock, so no worker picks a queued
    /// job in between.
    pub fn stop_all(&self) {
        {
            let mut g = self.lock();
            let now = cutlog::now();
            for e in g.jobs.iter_mut() {
                match e.state {
                    JobState::Preparing | JobState::Queued => {
                        e.state = JobState::Cancelled;
                        e.ended_at = Some(now.clone());
                        e.release_design();
                    }
                    JobState::Waiting(_) | JobState::Running { .. } | JobState::Paused { .. } => {
                        e.stop = true;
                    }
                    _ => {}
                }
            }
        }
        self.changed();
    }

    /// A copy of the bytes the steps of this runner sent and read, without
    /// the markers.
    pub fn byte_log(&self) -> ByteLog {
        let mut copy = ByteLog::new();
        self.with_log(|log| {
            for entry in log.byte_entries() {
                copy.push_entry(entry.clone());
            }
        });
        copy
    }

    /// Runs `f` on the session log, without a copy.
    pub fn with_log<R>(&self, f: impl FnOnce(&SessionLog) -> R) -> R {
        f(&self.byte_log.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Adds an entry to the byte log without a job, as a transport does
    /// (tests).
    #[doc(hidden)]
    pub fn push_byte_log_entry(&self, entry: LogEntry) {
        let ep = match entry.dir {
            Dir::Out => PROVISIONAL_OUT_EP,
            Dir::In => PROVISIONAL_IN_EP,
        };
        self.push_log_row(LogRow::Bytes {
            job: None,
            ep,
            entry,
        });
    }

    /// Adds any row to the session log: the start and end markers of a
    /// run, or bytes tagged with a job (tests add those by hand).
    pub fn push_log_row(&self, row: LogRow) {
        self.byte_log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(row);
    }

    /// The worker of `machine`: runs its jobs in order until none is left.
    fn work(&self, machine: MachineId) {
        let _guard = WorkerGuard {
            runner: self,
            machine: machine.clone(),
        };
        loop {
            let next = {
                let mut g = self.lock();
                loop {
                    let front = g
                        .jobs
                        .iter()
                        .find(|e| {
                            e.machine == machine
                                && matches!(e.state, JobState::Preparing | JobState::Queued)
                        })
                        .map(|e| (e.id, e.state == JobState::Preparing, e.job.clone()));
                    match front {
                        None => {
                            g.workers.remove(&machine);
                            return;
                        }
                        // The job ahead keeps its place while it is planned.
                        Some((_, true, _)) => g = self.wait(g),
                        Some((id, false, job)) => break (id, job),
                    }
                }
            };
            let hook = self
                .pick_hook
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            if let Some(hook) = hook {
                hook(self, next.0);
            }
            if let (id, Some(job)) = next {
                let run = catch_unwind(AssertUnwindSafe(|| self.run(id, &job)));
                // For every way out of the run that ended the job.
                job.design.release();
                if run.is_err() {
                    {
                        let mut g = self.lock();
                        if let Some(e) = g.entry(id) {
                            e.state = JobState::Failed(
                                "internal: the job crashed. This is a bug, please report it."
                                    .into(),
                            );
                            e.ended_at = Some(cutlog::now());
                        }
                    }
                    self.changed();
                }
            }
        }
    }

    /// What differs on the machine for step `i` of `job`, which runs
    /// again, compared with the preset as saved now; no lines for a job
    /// that repeats none, without asking. An error, in words that are true
    /// at `when`: the job does not fit the machine any more, or nobody can
    /// tell. Never call it with the state lock held: it reads files and the
    /// step's bytes.
    fn compared(&self, job: &FrozenJob, i: usize, when: When) -> Result<Vec<String>, String> {
        let Some(repeat) = &job.again else {
            return Ok(Vec::new());
        };
        let Some(now) = self.transports.profile_now(&job.machine) else {
            return Err(Misfit::Unreadable.text(when));
        };
        let step = &job.steps[i];
        let tool = step.tool.tool();
        // The offset its blade has now. Nobody knows that of a blade that is
        // not in the list any more, so it is not compared.
        let machine = self.machine(&job.machine);
        let gone = machine.as_ref().and_then(|m| again::blade_gone(step, m));
        let blade = (machine.as_ref())
            .and_then(|m| m.tool(step.tool_id.as_deref()?))
            .filter(|t| t.is_blade());
        let mut offset_now = blade.map_or(step.offset_mm, |t| t.offset_mm);
        let then = Then {
            profile: repeat.then.profile.with_blade_offset(step.offset_mm),
            media: repeat.then.media.clone(),
        };
        // The blade has its own words, those of the preset are for the preset.
        let offset = (offset_now != step.offset_mm)
            .then(|| again::blade_offset(&then.profile, &now.with_blade_offset(offset_now)))
            .flatten();
        if let Some((was, _)) = &offset {
            offset_now = Some(*was);
        }
        let of_step = now.with_blade_offset(offset_now);
        let lines = again::differences(&then, &of_step, &job.mat_id, i, tool, step.bounds)
            .and_then(|lines| match &step.payload {
                Payload::Commands(c) => {
                    again::runs_on(c, &repeat.then.profile, &now, &job.mat_id).map(|()| lines)
                }
                Payload::Export(_) | Payload::Simulate(_) => Ok(lines),
            })
            .map_err(|m| m.text(when))?;
        let offset = offset.and_then(|(_, line)| line);
        let lines = gone.into_iter().chain(offset).chain(lines).collect();
        // The plotter is opened for the first step and held from then on:
        // that open would refuse a preset with another id after the person
        // decided.
        if when == When::First
            && machines::kind(&job.profile) == MachineKind::Usb
            && now.id != job.profile.id
        {
            let name = self
                .machine(&job.machine)
                .map_or_else(|| job.profile.name.clone(), |m| m.name);
            return Err(super::usb::other_preset(&name));
        }
        Ok(lines)
    }

    /// [`Self::compared`] before step `i` of job `id`. `Ok(None)`: the job
    /// was cancelled. A cancel or stop meanwhile wins over an error.
    fn changes(
        &self,
        id: JobId,
        job: &FrozenJob,
        i: usize,
    ) -> Result<Option<Vec<String>>, StepEnd> {
        let when = if i == 0 { When::First } else { When::Later };
        self.compared(job, i, when).map(Some).or_else(|reason| {
            let mut g = self.lock();
            match g.entry(id) {
                None => Ok(None),
                Some(e) if e.state == JobState::Cancelled => Ok(None),
                Some(e) if e.stop => Err(StepEnd::Stopped),
                Some(_) => Err(StepEnd::Failed(reason)),
            }
        })
    }

    /// Waits for the start check of step `i` of job `id`, or with
    /// `folder` for the person to pick a folder. The check shows `lines`,
    /// what [`Self::changes`] found; after the go it is asked again, and
    /// with another answer the go does not count ([`Go::Changed`]).
    /// `Err(StepEnd::Stopped)`: the job was stopped;
    /// `Err(StepEnd::Failed)`: the Eject marks the person confirmed could
    /// not be cleared, or the job does not fit the machine any more, so
    /// nothing is sent.
    fn wait_for_start(
        &self,
        id: JobId,
        job: &FrozenJob,
        i: usize,
        folder: bool,
        lines: &[String],
    ) -> Result<Go, StepEnd> {
        // Asked before the state lock: it may list the USB ports.
        let plotter = if folder {
            PlotterState::default()
        } else {
            self.transports.plotter_state(&job.machine, &job.profile)
        };
        // A send-only cutter (an HPGL cutter over USB): the plotter state
        // says it, and the job's own profile too. It never has an Eject
        // mark.
        let send_only = !folder && (plotter.send_only || job.profile.is_send_only());
        // Between the steps of one USB job the start check skips the job's
        // own Eject mark ("end not seen" after a step whose end was not
        // seen); the person's go clears it too.
        let own_mark = !folder
            && !send_only
            && i > 0
            && machines::kind(&job.profile) == MachineKind::Usb
            && self.transports.eject_mark(&job.machine).is_some();
        // Read before the state lock too. A list of tools may be new since
        // the click.
        let named = self.as_said(job);
        let before = self.is_in(&named, i);
        let asked = check::hand_actions(&before, &named, i);
        // The job before it may have been ticked since it was planned.
        let knife_on_mat = begun::is_noted(job);
        let ahead = || {
            let dir = self.folders.as_ref().filter(|_| i == 0 && !folder)?;
            // Another FlatCraft may have crashed in the middle of a cut.
            if knife_on_mat {
                let more = begun::take_in_more(dir);
                self.tell_begun(more.told);
                if more.any {
                    self.tools_put_in
                        .fetch_add(1, std::sync::atomic::Ordering::Release);
                }
            }
            Ahead::now(job, dir)
        };
        let mut ticks = self.lock().ticks;
        let earlier = ahead();
        let said_earlier;
        let unconfirmed;
        let failure;
        {
            let mut g = self.lock();
            let reason = if folder {
                CheckReason::Folder
            } else if i == 0 {
                g.after_failure
                    .remove(&job.machine)
                    .map_or(CheckReason::Start, CheckReason::AfterFailure)
            } else {
                CheckReason::NextStep
            };
            failure = match &reason {
                CheckReason::AfterFailure(why) => Some(why.clone()),
                _ => None,
            };
            let Some(e) = g.entry(id) else {
                return Ok(Go::Cancelled);
            };
            // A cancel or stop since the job was picked wins.
            if e.state == JobState::Cancelled {
                return Ok(Go::Cancelled);
            }
            if e.stop {
                return Err(StepEnd::Stopped);
            }
            let mut c = check::build(
                reason,
                &named,
                &e.machine_name,
                plotter.connected,
                i,
                &before,
            );
            if i > 0 {
                c.hand_actions.clone_from(&asked);
            }
            if earlier.is_some() {
                e.earlier = earlier;
            }
            said_earlier = e.earlier.clone().unwrap_or(job.earlier.said.clone());
            if i == 0 {
                c.info.splice(0..0, said_earlier.iter().cloned());
                c.tool_notes += said_earlier.len();
            }
            c.blocked = plotter.blocked.clone();
            c.changed_since = lines.to_vec();
            e.go = false;
            unconfirmed = !folder && g.unconfirmed.contains(&job.machine);
            // What the plotter may still do or hold from the job before
            // comes first, one line: a cancel or a stop before the end asks
            // for Eject, an end nobody saw asks whether it is done. A
            // send-only cutter never answers: every step asks whether it
            // is ready at the origin, and nothing else of the kind.
            let first = match plotter.eject.as_ref().map(|a| a.reason) {
                _ if send_only => Some(check::ready_at_origin(job, i)),
                Some(machines::EjectReason::CancelledAtPlotter)
                | Some(machines::EjectReason::StoppedBeforeHome) => Some(check::EJECT_FIRST),
                Some(machines::EjectReason::EndNotSeen) => Some(check::END_NOT_SEEN),
                None if unconfirmed || own_mark => Some(check::END_NOT_SEEN),
                None => None,
            };
            if i == 0 && plotter.may_be_send_only && !send_only {
                // The link may not answer (spec answer 2): the person looks.
                // Both first lines name Eject already: the ready line then
                // leaves its own Eject sentence out.
                let ready = if first.is_some() {
                    check::READY_HEAD_LEFT_PLAIN
                } else {
                    check::READY_HEAD_LEFT
                };
                c.hand_actions.insert(0, ready.to_string());
            }
            if let Some(line) = first {
                c.hand_actions.insert(0, line.to_string());
            }
            // Nobody swaps a tool for a file.
            if job.again.is_some() && !machines::kind(&job.profile).moves_a_knife() {
                c.hand_actions.clear();
            }
            c.number = g.next_check();
            let Some(e) = g.entry(id) else {
                return Ok(Go::Cancelled);
            };
            e.asks_again = !folder && e.asked == Some(i);
            if !folder {
                e.asked = Some(i);
            }
            e.state = JobState::Waiting(c);
        }
        self.changed();
        // A look that cannot read the files says nothing new.
        let other_ticks = || ahead().is_some_and(|now| now != said_earlier);
        let keep_failure = |why: Option<String>| {
            if let Some(why) = why {
                self.lock().after_failure.insert(job.machine.clone(), why);
            }
        };
        {
            let mut g = self.lock();
            loop {
                if g.ticks != ticks && i == 0 && !folder {
                    ticks = g.ticks;
                    drop(g);
                    if other_ticks() {
                        keep_failure(failure);
                        return Ok(Go::OtherTicks);
                    }
                    g = self.lock();
                }
                let Some(e) = g.entry(id) else {
                    return Ok(Go::Cancelled);
                };
                if e.state == JobState::Cancelled {
                    return Ok(Go::Cancelled);
                }
                if e.stop {
                    return Err(StepEnd::Stopped);
                }
                if e.go {
                    e.go = false;
                    break;
                }
                g = self.wait(g);
            }
        }
        // The preset may have changed while the check was open. The go was
        // for the check as it was: the next one asks all of it again.
        if !folder {
            let now = self.changes(id, job, i);
            if !matches!(&now, Ok(Some(now)) if now == lines) {
                keep_failure(failure);
                return now.map(|n| n.map_or(Go::Cancelled, Go::Changed));
            }
            // So may the tool in the machine: another window cut, or the
            // person said so.
            if machines::kind(&job.profile).moves_a_knife() {
                let named = self.as_said(job);
                if check::hand_actions(&self.is_in(&named, i), &named, i) != asked {
                    keep_failure(failure);
                    return Ok(Go::OtherTool);
                }
            }
            if other_ticks() {
                keep_failure(failure);
                return Ok(Go::OtherTicks);
            }
        }
        if unconfirmed {
            // The person said it is done.
            self.lock().unconfirmed.remove(&job.machine);
        }
        // The person confirmed the Eject marks the check asked for. Saved
        // outside the state lock: it writes the machines file. The list was
        // fixed when the check was built: a mark of a listed machine that
        // changed between the check and the go is cleared too. A
        // power-cycle mark is never cleared here (confirm_eject clears
        // only `eject`).
        // A send-only check never shows an Eject line, so it confirms no
        // Eject mark either.
        let mut confirmed: Vec<MachineId> = match send_only {
            true => Vec::new(),
            false => plotter.eject.map(|a| a.machines).unwrap_or_default(),
        };
        if own_mark && !confirmed.contains(&job.machine) {
            confirmed.push(job.machine.clone());
        }
        if !confirmed.is_empty() {
            self.transports
                .confirm_eject(&confirmed)
                .map_err(StepEnd::Failed)?;
        }
        Ok(Go::Yes)
    }

    /// Whether the person accepted every one of `lines` for job `id`
    /// ([`Self::start_as_then`]); true without lines.
    fn accepted(&self, id: JobId, lines: &[String]) -> bool {
        lines.is_empty()
            || self
                .lock()
                .entry(id)
                .is_some_and(|e| lines.iter().all(|l| e.accepted.contains(l)))
    }

    /// Runs job `id` step by step on this worker.
    fn run(&self, id: JobId, job: &FrozenJob) {
        let kind = machines::kind(&job.profile);
        let knife = kind.moves_a_knife();
        let machine = self.machine(&job.machine);
        let mut end = JobEnd::Done;
        let mut ran = false;
        // Something of the job may have reached the machine: from then on the
        // job takes room on its sheet.
        let mut reached = false;
        // The step the job ran last (0-based), for its end marker.
        let mut last = 0;
        // The connection to a USB plotter, held across the job's steps. On
        // every way out of here (an early return too) it is closed, and
        // then the job no longer counts as sending.
        let mut held = HeldLink {
            runner: self,
            id,
            link: None,
        };
        'steps: {
            // A job queued for a machine that was removed meanwhile (a send
            // that raced a Remove in Machines) sends and writes nothing. The
            // simulator is no saved machine.
            let plays = matches!(
                job.steps.first().map(|s| &s.payload),
                Some(Payload::Simulate(_))
            );
            if !plays && self.removed(&job.machine) {
                end = JobEnd::Failed {
                    reason: MACHINE_GONE.into(),
                };
                break 'steps;
            }
            // A file machine with no folder to save into waits for the person
            // to pick one. A stop meanwhile ends the job at its first step.
            let folder = self.folder_now(job);
            if let Some(e) = self.lock().entry(id) {
                e.start_folder = folder.clone();
            }
            if needs_folder(job, folder.as_ref())
                && let Ok(Go::Cancelled) = self.wait_for_start(id, job, 0, true, &[])
            {
                self.changed();
                return;
            }
            for i in 0..job.steps.len() {
                let mut lines = match self.changes(id, job, i) {
                    Ok(Some(lines)) => lines,
                    Ok(None) => {
                        self.changed();
                        return;
                    }
                    Err(StepEnd::Failed(reason)) => {
                        end = JobEnd::Failed { reason };
                        break 'steps;
                    }
                    Err(_) => {
                        end = JobEnd::Stopped;
                        break 'steps;
                    }
                };
                let mut other_tool = false;
                loop {
                    let named = self.as_said(job);
                    // A repeated job on a machine that changed waits on
                    // every kind of machine, until the person accepted
                    // each line.
                    let asks = !self.accepted(id, &lines);
                    // The Simulator plays a job of several steps with the
                    // check between its steps, as a knife machine shows it. A
                    // later step whose pause is off and that asks nothing of
                    // the person starts by itself.
                    // A step never starts by itself while the plotter may
                    // still move from the step before, or holds an Eject mark
                    // (saved by this process or another).
                    // A send-only cutter never says when a step ended: every
                    // step waits.
                    let waits = !check::starts_by_itself(job, i)
                        || job.profile.is_send_only()
                        || self.lock().unconfirmed.contains(&job.machine)
                        || self.transports.eject_mark(&job.machine).is_some()
                        // Another tool went in during the step before.
                        || other_tool
                        || knife && !check::hand_actions(&self.is_in(&named, i), &named, i).is_empty();
                    if !(asks || (knife || (plays && i > 0)) && waits) {
                        break;
                    }
                    match self.wait_for_start(id, job, i, false, &lines) {
                        Ok(Go::Yes) => break,
                        Ok(Go::Changed(now)) => lines = now,
                        Ok(Go::OtherTool) => other_tool = true,
                        // The first step of a knife always waits.
                        Ok(Go::OtherTicks) => {}
                        Ok(Go::Cancelled) => {
                            self.changed();
                            return;
                        }
                        Err(StepEnd::Failed(reason)) => {
                            // Nothing of this step was sent.
                            end = JobEnd::Failed { reason };
                            break 'steps;
                        }
                        Err(_) => {
                            end = JobEnd::Stopped;
                            break 'steps;
                        }
                    }
                }
                {
                    let mut g = self.lock();
                    let Some(e) = g.entry(id) else { return };
                    if e.state == JobState::Cancelled {
                        drop(g);
                        self.changed();
                        return;
                    }
                    if e.stop {
                        end = JobEnd::Stopped;
                        break;
                    }
                    e.step = i;
                    // A pause belongs to the step it was asked in.
                    e.pause = false;
                    e.progress = 0.0;
                    e.estimate_s = job.steps[i].estimate_s;
                    e.phase = JobPhase::Sending;
                    let now = self.now();
                    e.step_started = Some(now);
                    e.steps[i].1 = StepState::Running;
                    e.state = e.running(now);
                    // From here the machine holds this step's tool and material.
                    g.setups
                        .insert(job.machine.clone(), check::setup_after(job, i));
                }
                self.put_tool_in(&self.with_its_blades(job), i);
                self.changed();
                ran = true;
                last = i;
                let sent = catch_unwind(AssertUnwindSafe(|| {
                    self.send_step(id, job, i, machine.as_ref(), &mut held.link, &mut reached)
                }))
                .unwrap_or_else(|_| {
                    Err(StepEnd::Failed(
                        "internal: the transport crashed. This is a bug, please report it.".into(),
                    ))
                });
                let mut g = self.lock();
                let Some(e) = g.entry(id) else { return };
                e.holds_plotter = held.link.is_some();
                match sent {
                    Ok((files, end_confirmed)) => {
                        e.steps[i].1 = StepState::Done;
                        e.files.extend(files);
                        // A pause asked after the step's last checkpoint ends
                        // with the step.
                        e.pause = false;
                        if !end_confirmed {
                            g.unconfirmed.insert(job.machine.clone());
                        }
                    }
                    Err(StepEnd::Stopped) => {
                        e.steps[i].1 = StepState::Stopped;
                        end = JobEnd::Stopped;
                        break;
                    }
                    // The later steps stay pending: not sent.
                    Err(StepEnd::CancelledAtPlotter) => {
                        e.steps[i].1 = StepState::Stopped;
                        end = JobEnd::CancelledAtPlotter;
                        break;
                    }
                    Err(StepEnd::Failed(reason)) => {
                        e.steps[i].1 = StepState::Failed;
                        end = JobEnd::Failed { reason };
                        break;
                    }
                }
                drop(g);
                // The next step may wait for the person for hours.
                if reached && i + 1 < job.steps.len() {
                    self.note(id, job);
                }
            }
        }
        // The job is over: the connection closes before it is shown as
        // ended (a USB plotter's mark is settled then).
        drop(held);
        // A job of plotter commands ends its rows in the session log with a
        // marker, before it is shown as ended.
        if ran
            && matches!(
                job.steps.first().map(|s| &s.payload),
                Some(Payload::Commands(_))
            )
            && let Some(machine) = machine.as_ref()
        {
            self.push_log_row(LogRow::Marker(marker(
                MarkerEdge::End(MarkerEnd::of(&end)),
                id,
                job,
                last,
                machine,
            )));
        }
        if let JobEnd::Failed { reason } = &end
            && knife
        {
            let mut g = self.lock();
            // A repeat that never ran left the machine as it was: why the
            // job before it failed still counts.
            let keeps = job.again.is_some() && !ran && g.after_failure.contains_key(&job.machine);
            if !keeps {
                g.after_failure.insert(job.machine.clone(), reason.clone());
            }
        }
        let simulated = matches!(
            job.steps.first().map(|s| &s.payload),
            Some(Payload::Simulate(_))
        );
        let recorded = ran && !simulated;
        if recorded {
            self.record(id, job, kind, &end, reached);
        }
        // Before the job shows as ended: from then on FlatCraft may close. A
        // job the cut log does not have leaves no outline, since nothing would
        // name it.
        let logged = (self.lock().entry(id)).and_then(|e| e.cut_log_entry.clone());
        if reached
            && kind == MachineKind::Usb
            && let (Some(folders), Some(entry)) = (&self.folders, &logged)
        {
            outlines::keep(&folders.config, job, entry, &end);
            // After the outline: another window may read it at once.
            let states: Vec<StepState> = (self.lock().entry(id))
                .map(|e| e.steps.iter().map(|(_, state)| *state).collect())
                .unwrap_or_default();
            match earlier::tick(folders, job, entry, &states) {
                // The sessions read the file again.
                Ok(true) => {
                    self.tools_put_in
                        .fetch_add(1, std::sync::atomic::Ordering::Release);
                }
                Ok(false) => {}
                Err(why) => {
                    if let Some(e) = self.lock().entry(id) {
                        e.not_ticked = Some(why);
                    }
                }
            }
        }
        // Last, so a crash before it gives the job once and not never. When
        // the log could not be written the note stays: the next start has all
        // it needs to do it then.
        if ran
            && (logged.is_some() || !reached)
            && let Some(dir) = &self.config_dir
        {
            let entry = self.lock().entry(id).map(|e| e.entry_id.clone());
            if let Some(entry) = entry {
                begun::remove(dir, &entry);
                // That of the note, when nothing went out after all.
                if !reached {
                    outlines::remove(dir, &[entry]);
                }
            }
        }
        {
            let mut g = self.lock();
            if let Some(e) = g.entry(id) {
                e.state = match &end {
                    JobEnd::Done => JobState::Done,
                    JobEnd::Failed { reason } => JobState::Failed(reason.clone()),
                    JobEnd::Stopped => JobState::Stopped,
                    JobEnd::CancelledAtPlotter => JobState::CancelledAtPlotter,
                };
                e.pause = false;
                e.ended_at = Some(cutlog::now());
                e.release_design();
            }
        }
        self.changed();
        // The job is over and shown so; cleaning up can change neither.
        if recorded && let Some(dir) = &self.config_dir {
            let swept = catch_unwind(|| stored::sweep(dir, SystemTime::now()));
            if swept.is_err() {
                say_on_stderr!("warning: internal: cleaning up the recent jobs crashed");
            }
            if let Some(entry) = &logged {
                outlines::clean_up(dir, entry);
            }
        }
    }

    /// Sends step `i` of job `id`, outside the state lock. Returns the
    /// files written and whether the plotter said it was done
    /// (`SendReport::end_confirmed`). `reached` turns true once something of
    /// the step may be in the plotter, also when the transport crashes.
    fn send_step(
        &self,
        id: JobId,
        job: &FrozenJob,
        i: usize,
        machine: Option<&Machine>,
        held: &mut Option<Box<dyn Transport + Send>>,
        reached: &mut bool,
    ) -> Result<(Vec<PathBuf>, bool), StepEnd> {
        let step = &job.steps[i];
        match &step.payload {
            Payload::Simulate(_) => Ok((Vec::new(), true)),
            // The first step wrote the one file with a layer per step.
            Payload::Export(_) if i > 0 => Ok((Vec::new(), true)),
            Payload::Export(bytes) => {
                let TransportSpec::File { extension } = &job.profile.transport else {
                    return Err(StepEnd::Failed(
                        "internal: an export machine without a file transport".into(),
                    ));
                };
                let folder = self.open_folder(id, job).map_err(StepEnd::Failed)?;
                let path = write_export(
                    folder,
                    &crate::job::sanitize_name(&job.name),
                    extension,
                    bytes,
                )
                .map_err(|e| StepEnd::Failed(e.to_string()))?;
                Ok((vec![path], true))
            }
            Payload::Commands(checked) => {
                let machine = machine.ok_or_else(|| StepEnd::Failed(MACHINE_GONE.into()))?;
                // Before the open: a refused open still shows as a start
                // and its failure.
                self.push_log_row(LogRow::Marker(marker(
                    MarkerEdge::Start,
                    id,
                    job,
                    i,
                    machine,
                )));
                let folder = match job.profile.transport {
                    TransportSpec::File { .. } => {
                        Some(self.open_folder(id, job).map_err(StepEnd::Failed)?)
                    }
                    _ => None,
                };
                let whole_job = matches!(job.profile.transport, TransportSpec::Usb { .. });
                let mut own = None;
                let slot = if whole_job { held } else { &mut own };
                if slot.is_none() {
                    *slot = Some(
                        self.transports
                            .open(machine, &job.profile, folder, step.estimate_s)
                            .map_err(|e| StepEnd::Failed(e.to_string()))?,
                    );
                }
                let Some(transport) = slot.as_mut() else {
                    unreachable!("opened above")
                };
                let name = step_file_name(job, i);
                // Each entry is kept in the step's own ByteLog (the one the
                // transport writes into, dropped after the step) and cloned
                // into the session log by this sink the moment the transport
                // adds it, so the status questions of a long watch show
                // while the plotter cuts. The sink locks only the session
                // log, never the state.
                let session_log = Arc::clone(&self.byte_log);
                let mut log = ByteLog::new().with_sink(Arc::new(move |ep, entry: &LogEntry| {
                    session_log
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(LogRow::Bytes {
                            job: Some(id),
                            ep,
                            entry: entry.clone(),
                        });
                }));
                let mut ctl = Control {
                    runner: self,
                    id,
                    job,
                };
                let before = std::mem::replace(reached, true);
                let sent = transport.send_job(checked, &name, &mut log, &mut ctl);
                if let Err(
                    TransportError::Unsafe(_)
                    | TransportError::NotAvailable(_)
                    | TransportError::StoppedNothingSent
                    | TransportError::Refused(_),
                ) = &sent
                {
                    // Nothing of this step left.
                    *reached = before;
                }
                match sent {
                    Ok(report) => Ok((report.files, report.end_confirmed)),
                    // A stop before H leaves an Eject mark (the transport
                    // saved it); the job ends as a stop all the same.
                    Err(
                        TransportError::Stopped
                        | TransportError::StoppedNothingSent
                        | TransportError::StoppedBeforeHome,
                    ) => Err(StepEnd::Stopped),
                    Err(TransportError::CancelledAtPlotter) => Err(StepEnd::CancelledAtPlotter),
                    // NeedsEject, NeedsReset and the rest fail with their
                    // text, which says what to do.
                    Err(e) => Err(StepEnd::Failed(e.to_string())),
                }
            }
        }
    }

    /// The folder a file job writes into, read when it starts: on a
    /// machine that remembers its folder, the folder `machines.toml` holds
    /// now (a pick for a job ahead of it counts); else the folder frozen
    /// at the click. Without the machines file (or the machine), the
    /// frozen folder. A job that does not write files never reads the
    /// machines file. The window asks it too, so its folder picker sees
    /// the folder the runner saw.
    pub fn folder_now(&self, job: &FrozenJob) -> Option<PathBuf> {
        if !matches!(job.profile.transport, TransportSpec::File { .. }) {
            return job.folder.clone();
        }
        let current = self
            .config_dir
            .as_deref()
            .and_then(|dir| Machines::read(dir).ok())
            .and_then(|m| m.get(&job.machine).map(machines::Machine::saving));
        match current {
            Some(machines::SaveTo::Remember(folder)) => folder,
            _ => job.folder.clone(),
        }
    }

    /// The folder of a file job, resolved, checked and opened once
    /// ([`OutputFolder`]): the one the person picked for it, else the
    /// machine's as read when the job started ([`Self::folder_now`]). A folder from an
    /// agent's job is held to the config-dir rule here, at the write; a
    /// folder the person picked is theirs.
    fn open_folder(&self, id: JobId, job: &FrozenJob) -> Result<OutputFolder, String> {
        let (picked, start) = self
            .lock()
            .entry(id)
            .map(|e| (e.picked_folder.clone(), e.start_folder.clone()))
            .unwrap_or_default();
        let (dir, origin) = match picked {
            Some(p) => (p, Origin::User),
            None => (start.ok_or_else(|| NEEDS_FOLDER.to_string())?, job.origin),
        };
        let dir = &dir;
        let agent = match origin {
            Origin::Agent => Some(self.config_dir.as_deref().ok_or_else(|| {
                "internal: an agent's job needs the config dir to check its folder".to_string()
            })?),
            Origin::User => None,
        };
        let target = resolve_folder(dir, agent)?;
        self.folder_hook(FolderStage::Checked);
        let (base, missing) = flatcraft_device::fsio::Dir::open_deepest(&target)
            .map_err(|e| format!("cannot open {}: {e}", dir.display()))?;
        // FlatCraft makes no folder at a send: one that is not there fails
        // the job.
        if !missing.is_empty() {
            return Err(super::send::folder_missing(dir));
        }
        self.folder_hook(FolderStage::Opened);
        Ok(OutputFolder {
            shown: dir.clone(),
            dir: base,
        })
    }

    /// Writes down that job `id` is cut and what of it was cut up to now
    /// ([`begun`]), for the case that this FlatCraft does not see its end.
    /// The job goes on whatever happens in here. Never with the state lock.
    fn note(&self, id: JobId, job: &FrozenJob) {
        let Some(dir) = &self.config_dir else { return };
        if !begun::is_noted(job) {
            return;
        }
        outlines::guarded(|| {
            if let Err(e) = self.try_note(dir, id, job) {
                say_on_stderr!(
                    "warning: the job is cut, but FlatCraft cannot note that. If it is closed before the job ends, the job is not among the earlier cuts: {e}"
                );
            }
        });
    }

    fn try_note(&self, dir: &Path, id: JobId, job: &FrozenJob) -> Result<(), stored::WriteError> {
        let run = {
            let mut lock = self.run_lock.lock().unwrap_or_else(PoisonError::into_inner);
            match &mut *lock {
                Some(run) => run.id.clone(),
                none => none.insert(RunLock::take(dir)?).id.clone(),
            }
        };
        let end = JobEnd::closed_while_cut();
        let Some(mut ended) = self.ended(id, job, MachineKind::Usb, &end, true) else {
            return Ok(());
        };
        for state in &mut ended.steps {
            if *state == StepState::Running {
                *state = StepState::Failed;
            }
        }
        let entry = entry::of(dir, job, ended, self.machine(&job.machine).as_ref());
        begun::write(dir, job, &run, entry)
    }

    /// What the log says of job `id` when it ends as `end` now.
    fn ended(
        &self,
        id: JobId,
        job: &FrozenJob,
        kind: MachineKind,
        end: &JobEnd,
        reached: bool,
    ) -> Option<entry::Ended> {
        let (steps, files, machine_name, saved, entry_id) = {
            let mut g = self.lock();
            let e = g.entry(id)?;
            (
                e.steps.clone(),
                e.files.clone(),
                e.machine_name.clone(),
                e.saved.clone(),
                e.entry_id.clone(),
            )
        };
        // A design saved for the job names that file; one with a file and
        // unsaved changes at the click that was not saved for the job
        // (the person said no, the offer is off, an agent sent it, or it
        // changed after Send) is flagged, since the file may differ.
        let document = saved.as_ref().and_then(|p| p.file_stem()).map_or_else(
            || job.document.clone(),
            |n| n.to_string_lossy().into_owned(),
        );
        // A job run again has no document: its entry then says it.
        let unsaved_changes = match &job.again {
            Some(again) => again.unsaved_changes,
            None => saved.is_none() && job.path.is_some() && job.at_click.is_some_and(|d| d.dirty),
        };
        Some(entry::Ended {
            id: entry_id,
            document,
            path: saved.or_else(|| job.path.clone()),
            unsaved_changes,
            machine_name,
            steps: steps.iter().map(|(_, state)| *state).collect(),
            target: match kind {
                MachineKind::Test => Target::Test,
                MachineKind::Usb => Target::Usb,
                MachineKind::File | MachineKind::Export => Target::File { files },
            },
            end: end.clone(),
            reached: (kind == MachineKind::Usb).then_some(reached),
        })
    }

    /// The cut log entry of a job that ran, and what its machine now
    /// remembers. `reached`: something of it may be in the machine.
    fn record(&self, id: JobId, job: &FrozenJob, kind: MachineKind, end: &JobEnd, reached: bool) {
        let Some(dir) = &self.config_dir else { return };
        let Some(ended) = self.ended(id, job, kind, end, reached) else {
            return;
        };
        let steps = ended.steps.clone();
        let machine = self.machine(&job.machine);
        let entry = entry::of(dir, job, ended, machine.as_ref());
        // The entry first: a cut that happened is in the log whatever
        // happens to its data. A crash between the two leaves an entry
        // without data ([`stored::Unusable::Missing`]).
        let kept = stored::not_kept(job).is_none();
        let angles = match kind {
            MachineKind::Test => Vec::new(),
            _ => entry::new_angles(dir, job, &entry, machine.as_ref()),
        };
        let (appended, unkept) =
            entry::log_then_store(dir, angles, &entry, kept, || entry::store(dir, job, &entry));
        let logged = match appended {
            Ok(()) => Ok(entry.id.clone()),
            Err(e) => {
                say_on_stderr!("warning: the job ran, but the cut log could not be written: {e}");
                // Without an entry it gets no tick now ([`earlier`]). Its
                // note stays, and the next start makes both of it.
                let noted = || begun::path(dir, &entry.id).is_some_and(|p| p.is_file());
                let not_earlier = match kind == MachineKind::Usb && reached {
                    true if begun::is_noted(job) && noted() => {
                        ", so it becomes an earlier cut of its sheet at the next start of FlatCraft"
                    }
                    true => ", so it is not among the earlier cuts of its sheet either",
                    false => "",
                };
                Err(format!(
                    "The job was sent, but the cut log could not be written{not_earlier}: {e}"
                ))
            }
        };
        if let Some(e) = self.lock().entry(id) {
            match logged {
                Ok(entry) => e.cut_log_entry = Some(entry),
                Err(text) => e.cut_log_error = Some(text),
            }
            e.not_stored = unkept.data;
            e.design_not_kept = unkept.design;
        }
        // The last step that ran is what the machine holds now.
        let last = steps
            .iter()
            .rposition(|s| *s != StepState::Pending)
            .unwrap_or(0);
        let setup = check::setup_after(&self.with_its_blades(job), last);
        // On a machine with a list of tools the start of the step noted the
        // tool, and what the person said since counts. Only when that could
        // not be written it is done now.
        let unwritten = self.lock().unwritten.get(&job.machine).cloned();
        let mut noted = false;
        if let Ok(current) = Machines::read(dir) {
            let (_, written) = Machines::update(dir, &current, |m| {
                if let Some(m) = m.list.iter_mut().find(|m| m.id == job.machine) {
                    if m.blade_tool().is_none() {
                        m.remembered.tool = setup.tool;
                        m.remembered.blade.clone_from(&setup.blade);
                    } else if let Some(said) = &unwritten
                        && said.as_ref().is_none_or(|said| *said == ToolIn::of(m))
                    {
                        setup_is_in(m, &setup);
                        noted = true;
                    }
                    let r = &mut m.remembered;
                    r.last_used = Some(cutlog::now());
                    r.mat_id = setup.mat_id.clone();
                    r.material_id = setup.material_id.clone();
                }
            });
            if let Err(e) = written {
                say_on_stderr!("warning: cannot write {}: {e}", machines::FILE_NAME);
            } else if noted {
                self.lock().unwritten.remove(&job.machine);
                self.tools_put_in
                    .fetch_add(1, std::sync::atomic::Ordering::Release);
            }
        }
    }
}

/// A marker row of job `id` at step `i` (0-based) on `machine`.
fn marker(edge: MarkerEdge, id: JobId, job: &FrozenJob, i: usize, machine: &Machine) -> JobMarker {
    // The maker and model ("Silhouette Cameo 2"), else the preset's name.
    let p = &job.profile;
    let plotter = match (p.vendor.trim(), p.model.trim()) {
        (_, "") => p.name.clone(),
        ("", model) => model.to_string(),
        (vendor, model) => format!("{vendor} {model}"),
    };
    JobMarker {
        edge,
        at: cutlog::now(),
        job: id,
        name: job.name.replace(['\n', '\r'], " "),
        step: (job.steps.len() > 1).then_some((i + 1, job.steps.len())),
        machine: machine.name.clone(),
        machine_id: machine.id.clone(),
        plotter,
        serial: machine.serial.clone(),
    }
}

/// The file name of step `i` of `job`: the job name for a job of one step,
/// else `<job>-<n>-<step name>`, sanitised.
fn step_file_name(job: &FrozenJob, i: usize) -> String {
    if job.steps.len() == 1 {
        crate::job::sanitize_name(&job.name)
    } else {
        crate::job::sanitize_name(&format!(
            "{}-{}-{}",
            job.name,
            i + 1,
            job.steps[i].step.name
        ))
    }
}

/// True if `job` writes files and has no folder to write into: `folder`
/// (the machine's folder now, see [`JobRunner::folder_now`]) is none
/// (its machine asks, or has no folder yet), or is gone (only "not
/// found" counts). A folder that cannot be checked (no permission) or a
/// file in its place is not waited for: the write fails with its reason.
fn needs_folder(job: &FrozenJob, folder: Option<&PathBuf>) -> bool {
    let simulated = matches!(
        job.steps.first().map(|s| &s.payload),
        Some(Payload::Simulate(_))
    );
    matches!(job.profile.transport, TransportSpec::File { .. })
        && !simulated
        && folder.is_none_or(|f| crate::machines::folder_gone(f))
}

/// Writes an export file `<name>.<ext>` (`<name>-2.<ext>` and so on when
/// taken) into `folder`. The name is taken with an
/// empty placeholder first and filled through a temp file, so no file is
/// ever replaced and a half-written file never shows under its name.
fn write_export(
    folder: OutputFolder,
    name: &str,
    ext: &str,
    bytes: &[u8],
) -> std::io::Result<PathBuf> {
    let OutputFolder { shown: folder, dir } = folder;
    for n in 1..=MAX_SUFFIX {
        let file = if n == 1 {
            format!("{name}.{ext}")
        } else {
            format!("{name}-{n}.{ext}")
        };
        let file = std::ffi::OsString::from(file);
        match dir.create_new(&file) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
        let written = dir.write_temp(&file, bytes, None).and_then(|tmp| {
            dir.rename(&tmp, &file).inspect_err(|_| {
                let _ = dir.remove_file(&tmp);
            })
        });
        if let Err(e) = written {
            let _ = dir.remove_file(&file);
            return Err(e);
        }
        return Ok(folder.join(file));
    }
    Err(std::io::Error::other(format!(
        "there are already {MAX_SUFFIX} files named '{name}' in {}",
        folder.display()
    )))
}

/// The run control a step's transport reports to.
struct Control<'a> {
    runner: &'a JobRunner,
    id: JobId,
    job: &'a FrozenJob,
}

impl Control<'_> {
    /// The running state again at the runner's clock: changed is true
    /// when the time left shows another whole second (the watch checks
    /// many times a second).
    fn refresh(e: &mut Entry, now: Instant) -> bool {
        let before = match e.state {
            JobState::Running { left_s, phase, .. } => Some((left_s.ceil(), phase)),
            _ => return false,
        };
        e.state = e.running(now);
        let after = match e.state {
            JobState::Running { left_s, phase, .. } => Some((left_s.ceil(), phase)),
            _ => None,
        };
        before != after
    }
}

impl RunControl for Control<'_> {
    fn progress(&mut self, done: f64) {
        {
            let now = self.runner.now();
            let mut g = self.runner.lock();
            let Some(e) = g.entry(self.id) else { return };
            e.progress = done.clamp(0.0, 1.0);
            match e.state {
                JobState::Running { .. } => e.state = e.running(now),
                JobState::Paused { step, .. } => {
                    e.state = JobState::Paused {
                        step,
                        progress: e.progress,
                    };
                }
                _ => {}
            }
        }
        self.runner.changed();
    }

    fn checkpoint(&mut self) -> Checkpoint {
        let now = self.runner.now();
        let mut g = self.runner.lock();
        // During the watch the time left counts down on the clock.
        let ticked = g
            .entry(self.id)
            .filter(|e| e.phase != JobPhase::Sending)
            .is_some_and(|e| Self::refresh(e, now));
        if ticked {
            drop(g);
            self.runner.changed();
            g = self.runner.lock();
        }
        loop {
            let Some(e) = g.entry(self.id) else {
                return Checkpoint::Stop;
            };
            if e.stop {
                return Checkpoint::Stop;
            }
            if !e.pause {
                return Checkpoint::Go;
            }
            g = self.runner.wait(g);
        }
    }

    fn begins(&mut self) {
        self.runner.note(self.id, self.job);
    }

    fn watching(&mut self, w: EndWatch) {
        {
            let now = self.runner.now();
            let mut g = self.runner.lock();
            let Some(e) = g.entry(self.id) else { return };
            e.phase = match w {
                EndWatch::Cutting => JobPhase::Cutting,
                EndWatch::Paused => JobPhase::PausedOnPlotter,
            };
            Self::refresh(e, now);
        }
        self.runner.changed();
    }
}
