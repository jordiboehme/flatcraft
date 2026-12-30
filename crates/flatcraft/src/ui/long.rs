//! The window's long commands (import, trace, reload, relink, Split by
//! colour, Arrange once by shape, open, export, a send to the Simulator) on a worker thread, through the
//! engine's unlocked path
//! (`flatcraft_engine::unlocked`): the session lock is held only for the
//! snapshot and the store, so the window keeps drawing and an agent keeps
//! working. One runs at a time, in the order they were asked for, so a
//! drop of files and projects keeps its order.
//!
//! A frame waits a moment ([`LONG_WAIT`]) for a command it just started,
//! so a small import is done at once; a long one finishes in a later
//! frame. Meanwhile the app bar shows a busy note ([`LongJobs::note`])
//! and the actions that would start another long command are dimmed,
//! with a card that says why ([`BUSY_CARD`]).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use flatcraft_engine::CommandError;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::Value;

use super::import_ask::is_project;

/// How long a frame waits for a long command it just started.
pub const LONG_WAIT: Duration = Duration::from_millis(50);

/// Why an action that starts a long command is dimmed while one runs.
pub const BUSY_CARD: &str = "Wait a moment: FlatCraft is still busy with the last import, trace, split, arranging, file, export or send. The note at the top right says what it is doing. This one is ready again when that is done.";

/// The hover card of the busy note.
pub const NOTE_CARD: &str = "FlatCraft is working on this in the background. The window keeps working meanwhile: you can look around, zoom and change things. Imports, traces, opening and exporting you ask for now wait their turn, and the note says what comes next.";

/// What a long command works on and runs.
#[derive(Debug, Clone)]
pub enum Work {
    /// A registry command in the document `doc_id` while it is active;
    /// `None` is the document active when the command begins.
    Command {
        doc_id: Option<u64>,
        command: &'static str,
        params: Value,
    },
    /// The import the windows "Which pages do you want?" and "How big is this
    /// drawing?" ask for: `files` of
    /// `object.import`, put side by side in the same undo step
    /// ([`flatcraft_engine::unlocked::import_side_by_side`]). `None` is the
    /// document active when it begins.
    /// `seen` are the files as they were looked at: when one changed since,
    /// nothing is imported.
    ImportPages {
        doc_id: Option<u64>,
        files: Value,
        seen: Vec<flatcraft_engine::commands::import::SeenFile>,
    },
    /// `project.open` of a file.
    Open(PathBuf),
    /// The design of a project file, for a job's settings: its tab when it
    /// is open by the time this runs, else the file opens
    /// ([`flatcraft_engine::unlocked::open_design`]). `landed` says where.
    Design { path: PathBuf, landed: Landing },
    /// A sample project built into the window.
    Sample { bytes: Arc<[u8]>, title: String },
    /// "Send to Simulator (...)" for the document `doc_id`, clicked for
    /// the simulator `plotter_id`: it only ever simulates; when the
    /// plotter is no longer that simulator by the time it runs, nothing is
    /// sent ([`flatcraft_engine::unlocked::send_to_simulator`]). A
    /// simulation is no test cut: it folds no test cut card.
    SimulatorSend { doc_id: u64, plotter_id: String },
    /// Home's Open of a recovered copy
    /// ([`flatcraft_engine::unlocked::open_recovered`]): the copy moves
    /// into this window's own recovery folder `own` and opens dirty.
    Recover {
        recovered: flatcraft_engine::recovery::Recovered,
        own: Own,
    },
}

/// Where [`Work::Design`] landed, left by the worker for the window.
#[derive(Debug, Clone, Default)]
pub struct Landing(Arc<std::sync::Mutex<Option<flatcraft_engine::unlocked::Landed>>>);

impl Landing {
    fn put(&self, landed: flatcraft_engine::unlocked::Landed) {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(landed);
    }

    /// `None` when the work did not say.
    pub fn take(&self) -> Option<flatcraft_engine::unlocked::Landed> {
        let mut landed = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        landed.take()
    }
}

/// This window's recovery folder, for [`Work::Recover`].
#[derive(Clone)]
pub struct Own(pub Arc<flatcraft_engine::recovery::Instance>);

impl std::fmt::Debug for Own {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Own").field(&self.0.dir()).finish()
    }
}

impl Work {
    /// The one file this imports.
    pub fn imports(&self) -> Option<&Path> {
        match self {
            Work::Command {
                command: "object.import" | "object.import_svg",
                params,
                ..
            } => params["path"].as_str().map(Path::new),
            _ => None,
        }
    }

    /// The document of a send to the Simulator; `None` for other work.
    /// (A send to a machine is the runner's job, see
    /// `FlatCraftApp::send`.)
    pub fn send(&self) -> Option<u64> {
        match self {
            Work::SimulatorSend { doc_id, .. } => Some(*doc_id),
            _ => None,
        }
    }
}

/// What the window does with the result.
#[derive(Debug, Clone, PartialEq)]
pub enum Then {
    /// `after_command` while `doc_id` is still active.
    Command { doc_id: Option<u64> },
    /// The same, then Layout (a drop of files), unless the person went
    /// somewhere else since: `from` is the workspace it was asked for in.
    /// `failed` are files that were looked at and cannot be read, and why.
    /// `again` asks about the files once more when one of them changed. It
    /// also holds what was dropped behind the files, until the import is
    /// answered, and names the project an import from Home has made.
    ImportToPrepare {
        failed: Vec<(PathBuf, String)>,
        from: super::Workspace,
        again: Option<super::import_ask::Request>,
    },
    /// The "Exported" toast for `path`.
    Export(PathBuf),
    /// The "Debug report saved" toast for `path`.
    DebugReport(PathBuf),
    /// Recent list, thumbnail, warnings and Layout; `replaces` is a
    /// recent entry the file was located for.
    Open {
        path: PathBuf,
        replaces: Option<PathBuf>,
    },
    /// What [`Then::Open`] does, then the settings of the job `entry` on
    /// the document that opened ("Make it again", "Use these settings").
    MakeAgain {
        path: PathBuf,
        entry: Box<flatcraft_engine::cutlog::CutEntry>,
        /// What follows once the settings are on it.
        after: super::recipes::PutBack,
    },
    /// The warnings and Layout.
    Sample,
    /// The warnings, Layout, the "Recovered" toast and a fresh Recovered
    /// list on Home.
    Recovered,
}

/// A long command and what follows it.
#[derive(Debug, Clone)]
pub struct LongJob {
    pub work: Work,
    pub then: Then,
}

impl LongJob {
    /// The registry command it runs.
    pub fn command(&self) -> &'static str {
        match &self.work {
            Work::Command { command, .. } => command,
            Work::ImportPages { .. } => "object.import",
            Work::Open(_) | Work::Design { .. } | Work::Sample { .. } | Work::Recover { .. } => {
                "project.open"
            }
            Work::SimulatorSend { .. } => "job.send",
        }
    }

    /// What the busy note says while it runs.
    pub fn note(&self) -> &'static str {
        match self.work {
            Work::SimulatorSend { .. } => "Simulating...",
            _ => note(self.command()),
        }
    }

    /// What the busy note says of it while it waits.
    pub fn next_text(&self) -> &'static str {
        match self.work {
            Work::SimulatorSend { .. } => "simulating",
            _ => next_text(self.command()),
        }
    }
}

/// The busy note of `command`.
pub fn note(command: &str) -> &'static str {
    match command {
        "object.import" | "object.import_svg" => "Importing...",
        "object.retrace" => "Tracing...",
        "object.paste_data" => "Pasting...",
        "object.split_by_colour" => "Splitting by colour...",
        "arrange.auto" => "Arranging...",
        "object.reload" => "Reading the files again...",
        "object.relink" => "Reading the file...",
        "document.export" => "Exporting...",
        "debug.report" => "Packing the debug report...",
        "project.open" => "Opening...",
        "job.send" => "Sending...",
        _ => "Working...",
    }
}

/// What the busy note says of a command that waits: "opening".
pub fn next_text(command: &str) -> &'static str {
    match command {
        "object.import" | "object.import_svg" => "importing",
        "object.retrace" => "tracing",
        "object.paste_data" => "pasting",
        "object.split_by_colour" => "splitting by colour",
        "arrange.auto" => "arranging",
        "object.reload" => "reading the files again",
        "object.relink" => "reading the file",
        "document.export" => "exporting",
        "debug.report" => "packing the debug report",
        "project.open" => "opening",
        "job.send" => "sending",
        _ => "more work",
    }
}

/// A finished long command: what it was and what it gave.
pub type Done = (LongJob, Result<Value, CommandError>);

/// What runs a long command's work on the worker.
type Runner = Arc<dyn Fn(&SharedSession, Work) -> Result<Value, CommandError> + Send + Sync>;

impl LongJob {
    /// What was dropped behind the files of this import, now that it is
    /// answered. Not while its window asks again: a project that opens
    /// could replace the document the window imports into.
    pub(super) fn take_rest(&mut self, result: &Result<Value, CommandError>) -> Vec<PathBuf> {
        let asks_again =
            result.as_ref().err() == Some(&flatcraft_engine::unlocked::files_changed());
        match &mut self.then {
            Then::ImportToPrepare {
                again: Some(again), ..
            } if !asks_again => std::mem::take(&mut again.rest),
            _ => Vec::new(),
        }
    }

    /// How many projects open behind it, dropped with its files.
    fn opens_behind(&self) -> usize {
        match &self.then {
            Then::ImportToPrepare {
                again: Some(again), ..
            } => again.rest.iter().filter(|p| is_project(p)).count(),
            _ => 0,
        }
    }
}

/// The queue of long commands and the one that runs.
pub struct LongJobs {
    queue: VecDeque<LongJob>,
    running: Option<(LongJob, Receiver<Result<Value, CommandError>>)>,
    /// What waits while something else is queued ahead of it
    /// ([`LongJobs::hold`]).
    held: VecDeque<LongJob>,
    repaint: egui::Context,
    runner: Runner,
}

impl LongJobs {
    pub fn new(ctx: &egui::Context) -> Self {
        Self {
            queue: VecDeque::new(),
            running: None,
            held: VecDeque::new(),
            repaint: ctx.clone(),
            runner: Arc::new(run),
        }
    }

    /// Runs the work with `f` instead of the engine's unlocked path
    /// (tests: a slow worker). [`run`] is the engine's path.
    pub fn set_runner(
        &mut self,
        f: impl Fn(&SharedSession, Work) -> Result<Value, CommandError> + Send + Sync + 'static,
    ) {
        self.runner = Arc::new(f);
    }

    /// The window its commands wake up.
    pub(super) fn context(&self) -> &egui::Context {
        &self.repaint
    }

    /// The busy note while a long command runs or waits: what runs, and
    /// what waits behind it ("Importing... (opening next)"), so a second
    /// request (an Open by Cmd+O) shows that it was taken.
    pub fn note(&self) -> Option<String> {
        let jobs = || self.running.iter().map(|(j, _)| j).chain(self.queue.iter());
        let first = jobs().next()?;
        // The project dropped behind an import is queued when that is done.
        let texts = jobs().flat_map(|j| {
            let behind = std::iter::repeat_n(next_text("project.open"), j.opens_behind());
            std::iter::once(j.next_text()).chain(behind)
        });
        let waiting: Vec<&str> = texts.skip(1).collect();
        Some(match waiting.as_slice() {
            [] => first.note().to_string(),
            [next] => format!("{} ({next} next)", first.note()),
            [next, rest @ ..] => format!(
                "{} ({next} next, {} more waiting)",
                first.note(),
                rest.len()
            ),
        })
    }

    /// True while a long command runs or waits.
    pub fn busy(&self) -> bool {
        self.running.is_some() || !self.queue.is_empty()
    }

    /// True while the registry command `id` runs or waits.
    pub fn has(&self, id: &str) -> bool {
        self.running
            .iter()
            .map(|(j, _)| j)
            .chain(self.queue.iter())
            .chain(self.held.iter())
            .any(|j| j.command() == id)
    }

    /// How many long commands run or wait.
    pub fn queued(&self) -> usize {
        usize::from(self.running.is_some()) + self.queue.len()
    }

    /// True when the last thing asked for is to put the settings of the job
    /// `entry` on its design with the same follow-up `after`: asking again
    /// changes nothing. Further ahead it does not count, or the settings of
    /// a job asked for in between would land last.
    pub fn ends_with(&self, entry: &str, after: &super::recipes::PutBack) -> bool {
        let last = self.queue.back();
        let last = last.or(self.running.as_ref().map(|(j, _)| j));
        last.is_some_and(|j| {
            matches!(&j.then, Then::MakeAgain { entry: e, after: a, .. }
                if e.id == entry && a == after)
        })
    }

    /// True while the settings of any job are on their way to a design.
    pub fn puts_back(&self) -> bool {
        self.running
            .iter()
            .map(|(j, _)| j)
            .chain(self.queue.iter())
            .any(|j| matches!(j.then, Then::MakeAgain { .. }))
    }

    /// The recovered copies whose Open runs or waits.
    pub fn recovering(&self) -> Vec<flatcraft_engine::recovery::Recovered> {
        self.running
            .iter()
            .map(|(j, _)| j)
            .chain(self.queue.iter())
            .filter_map(|j| match &j.work {
                Work::Recover { recovered, .. } => Some(recovered.clone()),
                _ => None,
            })
            .collect()
    }

    /// True while a send of the document `doc_id` runs or waits.
    pub fn sending(&self, doc_id: u64) -> bool {
        self.running
            .iter()
            .map(|(j, _)| j)
            .chain(self.queue.iter())
            .any(|j| j.work.send() == Some(doc_id))
    }

    /// Queues `job`.
    pub fn push(&mut self, job: LongJob) {
        self.queue.push_back(job);
    }

    /// Sets the waiting jobs aside, so what is queued next runs before
    /// them, until [`LongJobs::release`]. [`LongJobs::has`] still counts
    /// them: a file dropped meanwhile knows that their project will open.
    pub(super) fn hold(&mut self) {
        self.held = std::mem::take(&mut self.queue);
    }

    /// Puts what [`LongJobs::hold`] set aside behind what was queued since.
    pub(super) fn release(&mut self) {
        self.queue.append(&mut self.held);
    }

    /// Starts the next command when none runs, and gives back the one that
    /// finished, if any: waits until `deadline` (the frame's one wait
    /// budget) for one it just started. Call it again after handling a
    /// result, until it gives `None`.
    pub fn poll(&mut self, session: &SharedSession, deadline: std::time::Instant) -> Option<Done> {
        let mut started = false;
        if self.running.is_none() {
            let job = self.queue.pop_front()?;
            let (tx, rx) = mpsc::channel();
            let work = job.work.clone();
            let shared = session.clone();
            let repaint = self.repaint.clone();
            let runner = self.runner.clone();
            let spawned = std::thread::Builder::new()
                .name("flatcraft-long".into())
                .spawn(move || {
                    let _ = tx.send(runner(&shared, work));
                    repaint.request_repaint();
                });
            if spawned.is_err() {
                // No thread: run it here rather than never.
                let result = (self.runner)(session, job.work.clone());
                return Some((job, result));
            }
            self.running = Some((job, rx));
            started = true;
        }
        let (_, rx) = self.running.as_ref()?;
        let result = if started {
            rx.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .ok()
        } else {
            match rx.try_recv() {
                Ok(r) => Some(r),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(CommandError::Failed(
                    "FlatCraft hit an internal error, so this command changed nothing.".into(),
                ))),
            }
        }?;
        let (job, _) = self.running.take()?;
        Some((job, result))
    }
}

impl std::fmt::Debug for LongJobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LongJobs")
            .field("queued", &self.queue.len())
            .field("running", &self.running.as_ref().map(|(j, _)| j.command()))
            .finish()
    }
}

/// Runs `work` as the person, off the session lock.
pub fn run(session: &SharedSession, work: Work) -> Result<Value, CommandError> {
    use flatcraft_engine::unlocked;
    match work {
        Work::Command {
            doc_id: Some(doc),
            command,
            params,
        } => unlocked::execute_in(session, doc, command, params, Origin::User),
        Work::Command {
            doc_id: None,
            command,
            params,
        } => unlocked::execute(session, command, params, Origin::User),
        Work::ImportPages {
            doc_id,
            files,
            seen,
        } => unlocked::import_side_by_side(session, doc_id, files, seen),
        Work::Open(path) => unlocked::execute(
            session,
            "project.open",
            serde_json::json!({ "path": path }),
            Origin::User,
        ),
        Work::Design { path, landed } => {
            let (at, reply) = unlocked::open_design(session, &path, Origin::User)?;
            landed.put(at);
            Ok(reply)
        }
        Work::Sample { bytes, title } => unlocked::open_bytes(session, bytes, &title, Origin::User),
        Work::SimulatorSend {
            doc_id, plotter_id, ..
        } => unlocked::send_to_simulator(session, doc_id, &plotter_id, Origin::User),
        Work::Recover { recovered, own } => unlocked::open_recovered(session, &own.0, &recovered),
    }
}
