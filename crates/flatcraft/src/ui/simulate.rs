//! The Simulate stage of the Prepare workspace: the knife simulation of the
//! job on the mat, played back on the timeline, with its grade, metrics,
//! worst spots and the comparison of the cut strategies.
//!
//! A simulation runs in the engine's three steps (`simulate::snapshot`,
//! `compute`, `store`): the snapshot is taken under a short session lock,
//! the knife is simulated on a worker thread, and the run is stored as the
//! document's last simulation only while the document and the profiles
//! are as they were. A frame waits a moment for a run it just started
//! (the frame's one wait budget), so a small job shows at once; a big one
//! lands in a later frame. Meanwhile the last run shows faded under a
//! "Simulating..." note, and nothing counts from it. A run of an older
//! state is never shown as the current one.

use crate::ui::metrics;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};
use flatcraft_engine::CommandError;
use flatcraft_engine::destination::Goes;
use flatcraft_engine::simulate::{self, SimGrid, SimInput, SimKey, SimMode, SimRun};
use flatcraft_mcp::SharedSession;
use flatcraft_path::ToolpathKind;
use flatcraft_sim::{DisplaySample, END_TO_END_LIMIT_MM, Grade, is_cut_move};

use super::canvas::{self, CanvasView};
use super::prepare::Snapshot;
use super::theme::Tokens;
use super::timeline::SimClock;
use super::{Action, fonts, lock};

/// The note on the canvas and in the panel while a simulation runs.
pub const SIMULATING: &str = "Simulating...";

/// The hover card of that note.
pub const SIMULATING_CARD: &str = "FlatCraft is running the knife over your latest change: where the blade tip really goes at every corner and start. The faded lines are the simulation before it. Everything else in the window keeps working meanwhile.";

/// The note on the canvas in firmware mode.
pub const FIRMWARE_CANVAS: &str = "The sent path: the plotter adds its own knife compensation.";

/// The note on the canvas while FlatCraft's correction is compared.
pub const HOST_CANVAS: &str = "FlatCraft's corrected knife path, for comparing only: the job still sends your plotter's path.";

/// The card's button while the compare shows, and its card.
pub const BACK_TO_PLOTTER: &str = "Show my plotter's path";
pub const BACK_TO_PLOTTER_CARD: &str = "Ends the compare: the canvas shows the path your plotter gets again. Nothing was changed by the compare.";

/// The teaching card of a firmware plotter in Simulate: its title, its
/// text, its two rows and its button. The canvas says what is drawn (the
/// sent path); the card says why nothing is graded and offers a compare.
pub const FIRMWARE_TITLE: &str = "Your plotter steers the blade";
pub const FIRMWARE_TEACH: &str =
    "Your plotter corrects the knife itself, so there is nothing for FlatCraft to grade here.";
pub const YOUR_PLOTTER: &str = "Your plotter";
pub const YOUR_PLOTTER_CARD: &str = "The grade of the job as it is set up: your plotter corrects the knife inside the machine, where FlatCraft cannot look, so it has no grade.";
pub const NOT_GRADED_SHORT: &str = "Not graded";
pub const FLATCRAFT_FIX: &str = "With FlatCraft's correction";
pub const FLATCRAFT_FIX_CARD: &str = "The grade the same job gets when FlatCraft corrects the knife instead (host compensation, with this plotter's blade offset). FlatCraft simulates it by itself, for this view only: the job, the plotter and what is sent stay exactly as they are. A good grade here means FlatCraft's correction is an option for this plotter; you switch it in Machines, under Presets.";
pub const NOT_COMPARED: &str = "not compared yet";
/// The card's button after a failed compare: it tries again.
pub const COMPARE_HOST: &str = "Compare with FlatCraft's correction";
pub const COMPARE_HOST_CARD: &str = "Simulates this job once more as if FlatCraft corrected the knife, and shows that grade next to yours. Only for this view: the job, the plotter and what is sent stay exactly as they are. Like a test drive, no paperwork.";
/// The card's button that draws FlatCraft's corrected path, and its card.
pub const SHOW_HOST: &str = "Show FlatCraft's path";
pub const SHOW_HOST_CARD: &str = "Draws FlatCraft's corrected knife path on the canvas, so you can compare it with your plotter's. For comparing only: the job still sends your plotter's path.";
/// Why Show FlatCraft's path is dimmed when the compare has no grade.
pub const NO_HOST_PATH: &str =
    "FlatCraft's correction gave no grade for this job, so there is no path to show.";

/// "Your plotter: Not graded".
pub fn plotter_line(value: &str) -> String {
    format!("{YOUR_PLOTTER}: {value}")
}

/// "With FlatCraft's correction: Good".
pub fn fix_line(value: &str) -> String {
    format!("{FLATCRAFT_FIX}: {value}")
}

/// The note under the strategy comparison of a firmware plotter.
pub const FIRMWARE_COMPARE_NOTE: &str =
    "Your plotter steers the blade itself, so only travel and time are compared.";

/// The card of the grade line in firmware mode.
pub const NOT_GRADED_CARD: &str = "Your plotter turns the blade around every corner itself (firmware compensation). FlatCraft cannot look inside the plotter, so it does not grade the cut and colours nothing green, amber or red. Play still shows what is sent: the cut order, the travel and each time the knife goes up and down.";

/// The radius and the width of a worst spot's ring, in points, at every
/// zoom: it marks the place without hiding it.
pub const RING_RADIUS: f32 = 9.0;
pub const RING_WIDTH: f32 = 2.5;

/// The button that compares the strategies, and its card.
pub const COMPARE: &str = "Compare strategies";
pub const COMPARE_CARD: &str = "Simulates this job with each cut order (Quality, Fast and Outlines last) and lists them side by side: the grade, the worst miss, the travel and the time. Use one with its button. The document is not changed until you do.";
/// The note while the strategies are compared.
pub const COMPARING: &str = "Comparing...";

/// Computes a simulation; tests replace it with a slow one.
pub type SimComputer = Arc<dyn Fn(SimInput) -> Result<SimRun, CommandError> + Send + Sync>;

/// The runs of a strategy comparison, or why there are none.
type Runs = Result<Vec<Arc<SimRun>>, CommandError>;

/// What the compare worker gives back.
type Compared = (CompareKey, Runs);

/// What the simulation worker gives back.
type Simulated = (SimKey, Result<SimRun, CommandError>);

/// The document state a strategy comparison is valid for: the document,
/// its revision, the profiles' and the materials' revision (it covers the
/// offset of the blade), the default distance on a roll, the step it simulates
/// and where the job goes.
type CompareKey = (u64, u64, u64, u64, u64, u32, Goes);

/// A worst spot as the window shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct SpotView {
    pub at: kurbo::Point,
    /// Short, for the list: "Strays 0.081 mm".
    pub label: String,
    /// The engine's note, for the card: what and where.
    pub note: String,
}

/// The simulation of the current state, with what the window derives
/// from it once.
#[derive(Debug, Clone)]
pub struct Current {
    pub run: Arc<SimRun>,
    /// The worst spots that are a problem (see [`problem_spots`]).
    pub spots: Vec<SpotView>,
}

impl Current {
    fn new(run: Arc<SimRun>) -> Self {
        Self {
            spots: problem_spots(&run),
            run,
        }
    }
}

/// The worst spots of `run` that are a problem, as the preview image
/// rings them: not a plain deviation within the limit (that is only the
/// least good of a good cut).
pub fn problem_spots(run: &SimRun) -> Vec<SpotView> {
    if run.result.is_none() {
        return Vec::new();
    }
    let report = run.report_json();
    let Some(spots) = report["worst_spots"].as_array() else {
        return Vec::new();
    };
    spots
        .iter()
        .filter_map(|s| {
            let d = s["deviation_mm"].as_f64()?;
            let kind = s["kind"].as_str()?;
            if kind == "deviation" && d <= END_TO_END_LIMIT_MM {
                return None;
            }
            let label = match kind {
                "deviation" => format!("Strays {d:.3} mm"),
                "uncut" => format!("Not cut through ({d:.3} mm off)"),
                "pushed" => "Blade pushed".to_string(),
                _ => format!("Cuts {d:.3} mm into kept"),
            };
            Some(SpotView {
                at: kurbo::Point::new(s["x_mm"].as_f64()?, s["y_mm"].as_f64()?),
                label,
                note: s["note"].as_str().unwrap_or_default().to_string(),
            })
        })
        .collect()
}

/// What the quiet quality check of a host job says (see
/// [`SimState::quality`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    /// Nothing to say: not checked, a good grade, or no grade at all.
    Quiet,
    /// The run of the current state graded Fair or Poor, with this many
    /// worst spots that are a problem.
    Found(usize),
    /// The run before found something; the current state is simulated.
    Checking,
}

/// The strategy comparison.
#[derive(Default)]
struct Compare {
    /// Asked for with the button, taken in the next update.
    requested: bool,
    /// The rows and the state they are valid for.
    rows: Option<Compared>,
    running: Option<(CompareKey, Receiver<Compared>)>,
}

/// The firmware job simulated as if FlatCraft corrected the knife, for
/// the teaching card of a firmware plotter: the same three steps as the
/// strategy comparison, for this view only, never stored or sent.
#[derive(Default)]
struct HostCompare {
    requested: bool,
    /// The person asked to see FlatCraft's corrected path on the canvas.
    /// The compare itself runs by itself; the canvas keeps the sent path
    /// until then.
    shown: bool,
    /// The canvas showed the host run in the last update: when this
    /// changes, the playback clock takes the length of the path shown.
    on_canvas: bool,
    result: Option<(CompareKey, Result<Arc<SimRun>, CommandError>)>,
    running: Option<(CompareKey, Receiver<HostRun>)>,
}

/// A finished host run with the state it is of.
type HostRun = (CompareKey, Result<SimRun, CommandError>);

/// A step of a Simulator job, shown or played in the Jobs preview: the
/// run the step froze at the click (`FrozenStep::sim`), or the run of a
/// one-step send.
#[derive(Clone)]
struct JobPlay {
    job: flatcraft_engine::jobs::JobId,
    /// 0-based.
    step: usize,
    current: Result<Current, CommandError>,
}

/// Everything Simulate remembers between frames.
pub struct SimState {
    /// The step of a Simulator job that plays now, or shows: only the
    /// Jobs preview's copy has one (`app.ui.jobs.sim`); Prepare's
    /// simulates the document.
    job_play: Option<JobPlay>,
    computer: SimComputer,
    /// The key of the newest request.
    wanted: Option<SimKey>,
    /// The simulation of the current state, or why there is none: `None`
    /// while it runs.
    current: Option<(SimKey, Result<Current, CommandError>)>,
    /// The simulation before, while a newer one runs: drawn faded, never
    /// counted.
    pub previous: Option<Arc<SimRun>>,
    running: Option<(SimKey, Receiver<Simulated>)>,
    queued: Option<SimInput>,
    compare: Compare,
    host: HostCompare,
    /// The run before as the panel shows it while a newer one runs.
    faded: Option<Current>,
    /// The timeline of the simulation.
    pub clock: SimClock,
    /// How many simulations finished, for tests.
    pub computed: usize,
    /// Blade-down samples drawn in the last frame, and of the whole run,
    /// for tests.
    pub drawn_down: (usize, usize),
}

impl Default for SimState {
    fn default() -> Self {
        Self {
            job_play: None,
            computer: Arc::new(simulate::compute),
            wanted: None,
            current: None,
            previous: None,
            running: None,
            queued: None,
            compare: Compare::default(),
            host: HostCompare::default(),
            faded: None,
            clock: SimClock::default(),
            computed: 0,
            drawn_down: (0, 0),
        }
    }
}

impl Clone for SimState {
    /// A copy keeps the results and starts idle.
    fn clone(&self) -> Self {
        Self {
            computer: self.computer.clone(),
            current: self.current.clone(),
            previous: self.previous.clone(),
            clock: self.clock,
            ..Self::default()
        }
    }
}

impl std::fmt::Debug for SimState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SimState")
            .field("running", &self.running.is_some())
            .field("queued", &self.queued.is_some())
            .field("comparing", &self.compare.running.is_some())
            .finish_non_exhaustive()
    }
}

/// The key a simulation of `snap` has.
pub fn key_of(snap: &Snapshot) -> SimKey {
    SimKey {
        doc_id: snap.doc_id,
        doc_revision: snap.doc_rev,
        profiles_revision: snap.profiles_rev,
        materials_revision: snap.materials_rev,
        roll_gap: snap.roll_gap,
        goes: snap.goes.clone(),
        strategy: snap.step().strategy,
        grid: SimGrid::Device,
        step: snap.active_step,
    }
}

fn compare_key(snap: &Snapshot) -> CompareKey {
    (
        snap.doc_id,
        snap.doc_rev,
        snap.profiles_rev,
        snap.materials_rev,
        snap.roll_gap,
        snap.active_step.0,
        snap.goes.clone(),
    )
}

fn internal() -> CommandError {
    CommandError::Failed("FlatCraft hit an internal error while simulating. Try again.".into())
}

impl SimState {
    /// Computes simulations with `f` instead of the engine (tests).
    pub fn set_computer(
        &mut self,
        f: impl Fn(SimInput) -> Result<SimRun, CommandError> + Send + Sync + 'static,
    ) {
        self.computer = Arc::new(f);
    }

    /// True while a simulation or a comparison runs or waits.
    pub fn busy(&self) -> bool {
        self.running.is_some()
            || self.queued.is_some()
            || self.compare.running.is_some()
            || self.compare.requested
            || self.host.running.is_some()
            || self.host.requested
    }

    /// Asks for the firmware job simulated with FlatCraft's correction.
    pub fn request_host_compare(&mut self) {
        self.host.requested = true;
    }

    /// True while that run is asked for or goes.
    pub fn host_comparing(&self) -> bool {
        self.host.requested || self.host.running.is_some()
    }

    /// The compared host run the canvas shows instead of the sent path:
    /// a finished, graded compare of `snap`'s state, while the person asked
    /// to see it ([`SimState::show_host_path`]).
    pub fn host_shown(&self, snap: &Snapshot) -> Option<Arc<SimRun>> {
        if !self.host.shown {
            return None;
        }
        match self.host_compared(snap) {
            Some(Ok(run)) if run.result.is_some() => Some(run.clone()),
            _ => None,
        }
    }

    /// Draws FlatCraft's corrected path on the canvas instead of the sent
    /// one.
    pub fn show_host_path(&mut self) {
        self.host.shown = true;
    }

    /// The canvas shows the plotter's own path again. The compare's grade
    /// stays.
    pub fn close_host_compare(&mut self) {
        self.host.shown = false;
    }

    /// That run for `snap`'s state, if it finished.
    pub fn host_compared(&self, snap: &Snapshot) -> Option<&Result<Arc<SimRun>, CommandError>> {
        let key = compare_key(snap);
        self.host
            .result
            .as_ref()
            .filter(|(k, _)| *k == key)
            .map(|(_, r)| r)
    }

    /// True while the simulation of the current state runs.
    pub fn simulating(&self) -> bool {
        self.running.is_some() || self.queued.is_some()
    }

    /// True while the strategies are compared.
    pub fn comparing(&self) -> bool {
        self.compare.running.is_some() || self.compare.requested
    }

    /// Plays `run`, the simulation step `step` (0-based) of the Simulator
    /// job `job` froze at the click (or the run of a one-step send), from
    /// 0, as the job's playback: its end is the holodeck toast.
    pub fn play_step(&mut self, job: flatcraft_engine::jobs::JobId, step: usize, run: Arc<SimRun>) {
        self.show_step(job, step, run);
        self.clock.play_send();
    }

    /// Shows `run`, step `step` (0-based) of the Simulator job `job`, at
    /// its end, without playing it: Play plays it again, and its end says
    /// nothing. A playback of a step before ends quietly.
    pub fn show_step(&mut self, job: flatcraft_engine::jobs::JobId, step: usize, run: Arc<SimRun>) {
        self.clock.drop_send();
        self.clock.reset(total_mm(&run), run.estimate_s);
        self.job_play = Some(JobPlay {
            job,
            step,
            current: Ok(Current::new(run)),
        });
    }

    /// The run of the Simulator job's step that shows, if one does.
    pub fn job_current(&self) -> Option<&Result<Current, CommandError>> {
        self.job_play.as_ref().map(|p| &p.current)
    }

    /// The job and the step (0-based) whose run shows, while one waits to
    /// play or plays.
    pub fn playing_job(&self) -> Option<(flatcraft_engine::jobs::JobId, usize)> {
        self.job_play
            .as_ref()
            .filter(|_| self.clock.sending())
            .map(|p| (p.job, p.step))
    }

    /// The job and the step (0-based) of the run that shows from a
    /// Simulator job, also once it played.
    pub fn job_step(&self) -> Option<(flatcraft_engine::jobs::JobId, usize)> {
        self.job_play.as_ref().map(|p| (p.job, p.step))
    }

    /// Shows no job's step any more; a playback that goes ends quietly.
    pub fn end_job_play(&mut self) {
        if self.job_play.take().is_some() {
            self.clock.drop_send();
            self.clock.reset(0.0, 0.0);
        }
    }

    /// The simulation Simulate shows for `snap`: the simulation of
    /// `snap`'s state, if it finished. A Simulator job's step never shows
    /// here: it plays in Jobs ([`Self::job_current`]).
    pub fn current(&self, snap: &Snapshot) -> Option<&Result<Current, CommandError>> {
        let key = key_of(snap);
        self.current
            .as_ref()
            .filter(|(k, _)| *k == key)
            .map(|(_, c)| c)
    }

    /// The comparison of `snap`'s state, if it finished.
    pub fn compared(&self, snap: &Snapshot) -> Option<&Result<Vec<Arc<SimRun>>, CommandError>> {
        let key = compare_key(snap);
        self.compare
            .rows
            .as_ref()
            .filter(|(k, _)| *k == key)
            .map(|(_, r)| r)
    }

    /// The run before, with its worst spots, for the panel while a newer
    /// run goes; derived once per run.
    pub fn faded(&mut self) -> Option<Current> {
        let prev = self.previous.clone()?;
        if !self
            .faded
            .as_ref()
            .is_some_and(|c| Arc::ptr_eq(&c.run, &prev))
        {
            self.faded = Some(Current::new(prev));
        }
        self.faded.clone()
    }

    /// Asks for the strategy comparison of the current state.
    pub fn request_compare(&mut self) {
        self.compare.requested = true;
    }

    /// Makes `run` the simulation of `key`.
    fn take(&mut self, key: SimKey, run: Result<Arc<SimRun>, CommandError>) {
        let (total, estimate) = run
            .as_ref()
            .map_or((0.0, 0.0), |r| (total_mm(r), r.estimate_s));
        self.clock.reset(total, estimate);
        // A queued copy of the same state would only run again for nothing.
        if self.queued.as_ref().is_some_and(|q| q.key == key) {
            self.queued = None;
        }
        self.current = Some((key, run.map(Current::new)));
        self.previous = None;
        self.wanted = None;
    }

    /// What the quiet quality check says of `snap`'s state: only a graded
    /// run of this very state that came out Fair or Poor finds something,
    /// never a run of a state before. While the state is simulated again
    /// after a run that found something, it is checking.
    pub fn quality(&self, snap: &Snapshot) -> Quality {
        let off = |run: &SimRun| run.grade().is_some_and(|g| g != Grade::Good);
        match self.current(snap) {
            Some(Ok(c)) if off(&c.run) => Quality::Found(c.spots.len()),
            Some(_) => Quality::Quiet,
            None if self.simulating()
                && self
                    .previous
                    .as_ref()
                    .is_some_and(|r| r.key.doc_id == snap.doc_id && off(r)) =>
            {
                Quality::Checking
            }
            None => Quality::Quiet,
        }
    }

    /// Asks for the simulation of `snap` when `active` (the simulation view
    /// shows, or the quiet quality check runs for a host job) and it is
    /// not there yet, and takes what the workers finished. A strategy
    /// comparison starts only while the view shows (`view`). Waits until
    /// `deadline` for a run it starts. Takes the session lock only for a
    /// snapshot and a store.
    pub fn update(
        &mut self,
        ctx: &egui::Context,
        session: &SharedSession,
        snap: &Snapshot,
        deadline: std::time::Instant,
        active: bool,
        view: bool,
    ) {
        let key = key_of(snap);
        // A run of an older state is never the current one.
        if self.current.as_ref().is_some_and(|(k, _)| *k != key) {
            if let Some((_, Ok(c))) = self.current.take() {
                self.previous = Some(c.run);
            }
            self.clock.playing = None;
        }
        // Another document: its runs are never drawn, not even faded.
        if self
            .previous
            .as_ref()
            .is_some_and(|r| r.key.doc_id != key.doc_id)
        {
            self.previous = None;
        }
        let ckey = compare_key(snap);
        if self.compare.rows.as_ref().is_some_and(|(k, _)| *k != ckey) {
            self.compare.rows = None;
        }
        if self.host.result.as_ref().is_some_and(|(k, _)| *k != ckey) {
            self.host.result = None;
            self.host.shown = false;
        }
        // A compare of a state before is forgotten (its worker's answer
        // goes nowhere), so the card of the new state is not stuck on
        // "Comparing...".
        if self.host.running.as_ref().is_some_and(|(k, _)| *k != ckey) {
            self.host.running = None;
        }
        let needs = active && self.current.is_none() && self.wanted.as_ref() != Some(&key);
        if needs {
            let s = lock(session);
            match s.last_sim().filter(|r| r.key == key).cloned() {
                // An agent's job.simulate already ran it.
                Some(run) => {
                    drop(s);
                    self.take(key, Ok(run));
                }
                None => match simulate::snapshot(&s, None, SimGrid::Device) {
                    Ok(input) => {
                        drop(s);
                        self.wanted = Some(input.key.clone());
                        self.queued = Some(input);
                    }
                    Err(e) => {
                        drop(s);
                        self.take(key, Err(e));
                    }
                },
            }
        }
        // A comparison waits for the run of the current state, so the own
        // strategy is reused, never simulated twice. Closing the view
        // drops a request.
        if !view {
            self.compare.requested = false;
            self.host.requested = false;
        } else {
            if self.compare.requested && !self.simulating() {
                self.compare.requested = false;
                self.start_compare(ctx, session, snap);
            }
            // On a firmware plotter FlatCraft's correction is compared by
            // itself, once per state, so the card has a grade to show.
            let firmware = matches!(self.current(snap), Some(Ok(c)) if c.run.result.is_none());
            let has = self.host.result.as_ref().is_some_and(|(k, _)| *k == ckey);
            if firmware && !has && self.host.running.is_none() {
                self.host.requested = true;
            }
            if self.host.requested {
                self.host.requested = false;
                self.start_host(ctx, session, snap);
            }
        }
        self.pump(ctx, session, deadline);
        self.pump_compare(session, snap);
        self.pump_host(snap);
        // The canvas switches between the sent path and the host run: the
        // playback clock takes the length of the one it shows.
        let shown = self.host_shown(snap);
        if shown.is_some() != self.host.on_canvas {
            self.host.on_canvas = shown.is_some();
            let run = shown.or_else(|| match self.current(snap) {
                Some(Ok(c)) => Some(c.run.clone()),
                _ => None,
            });
            if let Some(run) = run {
                self.clock.reset(total_mm(&run), run.estimate_s);
            }
        }
    }

    /// Simulates the job of `snap`'s state as if FlatCraft corrected the
    /// knife, on a worker. Nothing of the document or the profile changes.
    fn start_host(&mut self, ctx: &egui::Context, session: &SharedSession, snap: &Snapshot) {
        if self.host.running.is_some() {
            return;
        }
        let ckey = compare_key(snap);
        let input = simulate::snapshot(&lock(session), None, SimGrid::Device);
        let input = match input {
            Ok(i) => simulate::with_host_compensation(i),
            Err(e) => {
                self.host.result = Some((ckey, Err(e)));
                return;
            }
        };
        let (tx, rx) = mpsc::channel();
        let asked = ckey.clone();
        let computer = self.computer.clone();
        let repaint = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("flatcraft-host-compare".into())
            .spawn(move || {
                let _ = tx.send((asked, computer(input)));
                repaint.request_repaint();
            });
        if spawned.is_err() {
            self.host.result = Some((ckey, Err(internal())));
            return;
        }
        self.host.running = Some((ckey, rx));
    }

    /// Takes a finished host run: kept only for the state it is of.
    fn pump_host(&mut self, snap: &Snapshot) {
        let Some((_, rx)) = &self.host.running else {
            return;
        };
        let (ckey, run) = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => (compare_key(snap), Err(internal())),
        };
        self.host.running = None;
        if ckey == compare_key(snap) {
            self.host.result = Some((ckey, run.map(Arc::new)));
        }
    }

    /// Takes a run the worker finished (and starts a queued one) without a
    /// snapshot and without waiting: for frames that show no document
    /// (Home), so a run never stays running there. A comparison asked for
    /// is dropped, as when Simulate does not show; a finished one is kept
    /// under its key, so Simulate shows it on return when the document did
    /// not change meanwhile.
    pub fn poll(&mut self, ctx: &egui::Context, session: &SharedSession) {
        self.pump(ctx, session, std::time::Instant::now());
        self.compare.requested = false;
        self.host.requested = false;
        if let Some((_, rx)) = &self.host.running {
            match rx.try_recv() {
                Ok((k, run)) => {
                    self.host.running = None;
                    self.host.result = Some((k, run.map(Arc::new)));
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.host.running = None,
            }
        }
        let Some((_, rx)) = &self.compare.running else {
            return;
        };
        match rx.try_recv() {
            Ok(done) => {
                self.compare.running = None;
                self.compare.rows = Some(done);
            }
            Err(TryRecvError::Empty) => {}
            // The worker died: nothing to show; Simulate can ask again.
            Err(TryRecvError::Disconnected) => self.compare.running = None,
        }
    }

    /// Starts the queued run when the worker is free, and takes a run it
    /// finished: waits until `deadline` for one it just started.
    fn pump(&mut self, ctx: &egui::Context, session: &SharedSession, deadline: std::time::Instant) {
        loop {
            let mut started = false;
            if self.running.is_none() {
                let Some(input) = self.queued.take() else {
                    return;
                };
                let (tx, rx) = mpsc::channel();
                let key = input.key.clone();
                let computer = self.computer.clone();
                let repaint = ctx.clone();
                let k = key.clone();
                let spawned = std::thread::Builder::new()
                    .name("flatcraft-simulate".into())
                    .spawn(move || {
                        let _ = tx.send((k, computer(input)));
                        repaint.request_repaint();
                    });
                if spawned.is_err() {
                    eprintln!("flatcraft: cannot start the simulation worker");
                    self.take(key, Err(internal()));
                    return;
                }
                self.running = Some((key, rx));
                started = true;
            }
            let Some((key, rx)) = self.running.as_ref() else {
                return;
            };
            let got = if started {
                rx.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                    .ok()
            } else {
                match rx.try_recv() {
                    Ok(r) => Some(r),
                    Err(TryRecvError::Empty) => None,
                    // The worker died: say so once, never ask again for
                    // this state.
                    Err(TryRecvError::Disconnected) => Some((key.clone(), Err(internal()))),
                }
            };
            let Some((key, result)) = got else {
                return;
            };
            self.running = None;
            self.computed += 1;
            if self.wanted.as_ref() != Some(&key) {
                // A run of an older state is dropped; the newest is next.
                continue;
            }
            match result {
                Ok(run) => {
                    let run = Arc::new(run);
                    if simulate::store(&mut lock(session), run.clone()) {
                        self.take(key, Ok(run));
                    } else {
                        // The document changed meanwhile: the next frame
                        // asks again for its new state.
                        self.previous = Some(run);
                        self.wanted = None;
                    }
                }
                Err(e) => self.take(key, Err(e)),
            }
        }
    }

    /// Snapshots the three strategies under one lock and compares them on
    /// a worker. The run of the current state is reused.
    fn start_compare(&mut self, ctx: &egui::Context, session: &SharedSession, snap: &Snapshot) {
        if self.compare.running.is_some() {
            return;
        }
        let ckey = compare_key(snap);
        let inputs = {
            let s = lock(session);
            simulate::STRATEGIES
                .iter()
                .map(|&st| {
                    let input = simulate::snapshot(&s, Some(st), SimGrid::Device)?;
                    let reuse = match &self.current {
                        Some((k, Ok(c))) if *k == input.key => Some(c.run.clone()),
                        _ => s.last_sim().filter(|r| r.key == input.key).cloned(),
                    };
                    Ok(match reuse {
                        Some(run) => Err(run),
                        None => Ok(input),
                    })
                })
                .collect::<Result<Vec<_>, CommandError>>()
        };
        let inputs = match inputs {
            Ok(i) => i,
            Err(e) => {
                self.compare.rows = Some((ckey, Err(e)));
                return;
            }
        };
        let (tx, rx) = mpsc::channel();
        let asked = ckey.clone();
        let computer = self.computer.clone();
        let repaint = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("flatcraft-compare".into())
            .spawn(move || {
                let runs: Result<Vec<Arc<SimRun>>, CommandError> = std::thread::scope(|scope| {
                    let handles: Vec<_> = inputs
                        .into_iter()
                        .map(|i| match i {
                            Err(run) => Err(run),
                            Ok(input) => {
                                let c = computer.clone();
                                Ok(scope.spawn(move || c(input).map(Arc::new)))
                            }
                        })
                        .collect();
                    handles
                        .into_iter()
                        .map(|h| match h {
                            Err(run) => Ok(run),
                            Ok(h) => h.join().unwrap_or_else(|_| Err(internal())),
                        })
                        .collect()
                });
                let _ = tx.send((asked, runs));
                repaint.request_repaint();
            });
        if spawned.is_err() {
            self.compare.rows = Some((ckey, Err(internal())));
            return;
        }
        self.compare.running = Some((ckey, rx));
    }

    /// Takes a finished comparison: kept only for the current state. The
    /// run of the document's own strategy is stored too.
    fn pump_compare(&mut self, session: &SharedSession, snap: &Snapshot) {
        let Some((_, rx)) = &self.compare.running else {
            return;
        };
        let got = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => (compare_key(snap), Err(internal())),
        };
        self.compare.running = None;
        let (ckey, rows) = got;
        if ckey != compare_key(snap) {
            return;
        }
        if let Ok(runs) = &rows {
            let key = key_of(snap);
            if let Some(own) = runs.iter().find(|r| r.key == key) {
                let stored = simulate::store(&mut lock(session), own.clone());
                if stored && self.current.is_none() {
                    self.take(key, Ok(own.clone()));
                }
            }
        }
        self.compare.rows = Some((ckey, rows));
    }
}

/// The head travel of `run`, mm: the simulated samples, or in firmware
/// mode the sent path from the home (its travel and its cuts).
pub fn total_mm(run: &SimRun) -> f64 {
    if run.result.is_some() {
        run.display.last().map_or(0.0, |s| s.t_mm)
    } else {
        run.commanded.travel_mm + run.commanded.cut_mm
    }
}

// ---------------------------------------------------------------- colours

/// The panel colour of a deviation: within [`END_TO_END_LIMIT_MM`] good,
/// within twice that warn, beyond bad; `None` for no deviation (NaN, the
/// blade is up). For the grade on a panel; the mat picks its own colours
/// ([`tip_colour`]).
pub fn quality_color(dev_mm: f32, t: &Tokens) -> Option<Color32> {
    let d = f64::from(dev_mm);
    if d.is_nan() {
        None
    } else if d <= END_TO_END_LIMIT_MM {
        Some(t.quality_good)
    } else if d <= 2.0 * END_TO_END_LIMIT_MM {
        Some(t.quality_warn)
    } else {
        Some(t.quality_bad)
    }
}

/// The colour of the blade tip on `mat` at `dev_mm`, the same as the
/// engine's preview image (3:1 on the mat); `None` for NaN.
pub fn tip_colour(mat: [u8; 3], dev_mm: f32) -> Option<Color32> {
    (!dev_mm.is_nan())
        .then(|| canvas::rgb(flatcraft_engine::preview::deviation_colour(mat, dev_mm)))
}

/// The panel colour of a grade.
pub fn grade_colour(g: Grade, t: &Tokens) -> Color32 {
    match g {
        Grade::Good => t.quality_good,
        Grade::Fair => t.quality_warn,
        Grade::Poor => t.quality_bad,
    }
}

/// Why a job did not grade Good, as the engine grades it, the most
/// serious reason first: (short, for the stage bar and the comparison;
/// long, a phrase after the grade in the panel). `None` for Good.
///
/// The share of the line on target (`on_target_pct`) only counts the line
/// that is missed or strays, so a job can be 98 % on target and still be
/// Poor (it cuts into what you keep). The grade therefore always comes
/// with its reason, and the window shows that share as what it is.
pub fn grade_reason(m: &flatcraft_sim::JobMetrics) -> Option<(&'static str, String)> {
    if m.grade == Grade::Good {
        return None;
    }
    Some(if m.max_into_kept_mm > 0.0 {
        (
            "cuts into kept",
            format!(
                "cuts up to {:.2} mm into material you keep",
                m.max_into_kept_mm
            ),
        )
    } else if m.on_target_pct < 90.0 {
        (
            "misses the line",
            format!("misses {:.0} % of the line", 100.0 - m.on_target_pct),
        )
    } else if m.pushed > 0 {
        let times = if m.pushed == 1 {
            "once".to_string()
        } else {
            format!("{} times", m.pushed)
        };
        (
            "blade pushed",
            format!("pushes the blade from behind {times}"),
        )
    } else if m.max_hausdorff_mm > END_TO_END_LIMIT_MM {
        (
            "strays from the line",
            format!("strays up to {:.2} mm from your line", m.max_hausdorff_mm),
        )
    } else {
        (
            "misses some line",
            format!("misses {:.0} % of the line", 100.0 - m.on_target_pct),
        )
    })
}

/// The grade with its reason: "Good", "Poor: cuts up to 0.23 mm into
/// material you keep".
pub fn grade_line(m: &flatcraft_sim::JobMetrics) -> String {
    match grade_reason(m) {
        Some((_, why)) => format!("{}: {why}", grade_text(m.grade)),
        None => grade_text(m.grade).to_string(),
    }
}

/// The longest text of [`grade_short`].
const LONGEST: &str = "Poor · strays from the line";

/// The grade with its short reason: "Good", "Poor · cuts into kept".
pub fn grade_short(m: &flatcraft_sim::JobMetrics) -> String {
    match grade_reason(m) {
        Some((why, _)) => format!("{} · {why}", grade_text(m.grade)),
        None => grade_text(m.grade).to_string(),
    }
}

/// The share of the line on target (`on_target_pct`) in words:
/// "98 % of the line on target".
pub fn on_target_text(on_target_pct: f64) -> String {
    format!("{on_target_pct:.0} % of the line on target")
}

/// The name of a grade as the window shows it.
pub fn grade_text(g: Grade) -> &'static str {
    match g {
        Grade::Good => "Good",
        Grade::Fair => "Fair",
        Grade::Poor => "Poor",
    }
}

/// The ring colour of a worst spot.
pub fn ring_colour() -> Color32 {
    canvas::rgb(flatcraft_engine::preview::RING)
}

/// The colour of blade-down waste moves.
pub fn waste_colour() -> Color32 {
    canvas::rgb(flatcraft_engine::preview::WASTE_INK)
}

/// The colour of the head's path.
pub fn head_colour() -> Color32 {
    let [r, g, b] = flatcraft_engine::preview::HEAD_INK;
    Color32::from_rgba_unmultiplied(r, g, b, flatcraft_engine::preview::HEAD_ALPHA)
}

// ---------------------------------------------------------------- drawing

/// How a stretch of tip moves is drawn.
#[derive(Clone, Copy, PartialEq)]
enum Ink {
    Tip(Color32),
    Waste,
    Alignment,
}

/// Screen points without repeats: a tip that stands still while the head
/// turns would make a long miter spike.
fn push_point(line: &mut Vec<Pos2>, p: Pos2) {
    if line.last().is_none_or(|l| l.distance(p) > 0.05) {
        line.push(p);
    }
}

fn lerp(a: kurbo::Point, b: kurbo::Point, f: f64) -> kurbo::Point {
    a + (b - a) * f
}

/// What [`draw`] reads besides the run.
pub struct DrawInput<'a> {
    pub view: &'a CanvasView,
    pub mat: [u8; 3],
    pub contrast: Color32,
    pub t: &'a Tokens,
    /// Head travel to draw up to, mm.
    pub t_mm: f64,
    /// Draws the travel. Not while the start of the roll is held: it runs to
    /// the origin of before.
    pub travel: bool,
    /// The previous run while a newer one runs: faded, no rings, no head.
    pub faded: bool,
}

/// Draws `run` up to `t_mm`: the head's path thin grey, travel dotted, the
/// blade tip in the quality colours of the mat, waste moves dashed, the
/// alignment stroke highlighted, and the head and the blade where the
/// time stands. Firmware mode draws the commanded path. Returns the
/// blade-down samples drawn and the run's total.
pub fn draw(painter: &egui::Painter, run: &SimRun, d: &DrawInput) -> (usize, usize) {
    let fade = if d.faded { 0.35 } else { 1.0 };
    let travel = d.contrast.gamma_multiply(0.45 * fade);
    if run.result.is_none() {
        return draw_commanded(painter, run, d, travel, fade);
    }
    let samples: &[DisplaySample] = &run.display;
    let t_mm = if d.faded { f64::INFINITY } else { d.t_mm };
    let n = samples.partition_point(|s| s.t_mm <= t_mm);
    let total_down = samples.iter().filter(|s| s.down).count();
    let drawn_down = samples[..n].iter().filter(|s| s.down).count();
    // The sample where the time stands, between two samples.
    let tail = (n > 0 && n < samples.len()).then(|| {
        let (a, b) = (samples[n - 1], samples[n]);
        let span = b.t_mm - a.t_mm;
        let f = if span > 0.0 {
            ((t_mm - a.t_mm) / span).clamp(0.0, 1.0)
        } else {
            0.0
        };
        DisplaySample {
            axis: lerp(a.axis, b.axis, f),
            tip: lerp(a.tip, b.tip, f),
            ..b
        }
    });
    let shown: Vec<DisplaySample> = samples[..n].iter().copied().chain(tail).collect();
    let screen = |p: kurbo::Point| d.view.mm_to_screen(p);
    let kind = |s: &DisplaySample| {
        run.plan_index
            .get(s.toolpath)
            .and_then(|&i| run.job.plan.toolpaths.get(i))
            .map(|t| t.kind)
    };
    // Travel, dotted, and the head's path, thin grey. Each as whole
    // polylines: a travel move has many samples, and dots that start over
    // at every sample would run together into a solid line.
    let head = Stroke::new(1.0, head_colour().gamma_multiply(fade));
    let mut axis: Vec<Pos2> = Vec::new();
    let mut up: Vec<Pos2> = Vec::new();
    let flush_axis = |axis: &mut Vec<Pos2>| {
        if axis.len() > 1 {
            painter.add(super::lines::line(std::mem::take(axis), false, head));
        }
        axis.clear();
    };
    let flush_up = |up: &mut Vec<Pos2>| {
        if up.len() > 1 && d.travel {
            painter.extend(egui::Shape::dotted_line(up, travel, 5.0, 0.9));
        }
        up.clear();
    };
    for w in shown.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        let line = if is_cut_move(a, b) {
            flush_up(&mut up);
            &mut axis
        } else {
            flush_axis(&mut axis);
            &mut up
        };
        if line.is_empty() {
            line.push(screen(a.axis));
        }
        push_point(line, screen(b.axis));
    }
    flush_axis(&mut axis);
    flush_up(&mut up);
    // The tip: consecutive moves of one ink as one line.
    let accent = canvas::rgb(canvas::cut_colour(d.mat)).gamma_multiply(fade);
    let flush = |ink: Option<Ink>, line: Vec<Pos2>| {
        if line.len() < 2 {
            return;
        }
        match ink {
            Some(Ink::Tip(c)) => {
                painter.add(super::lines::line(
                    line,
                    false,
                    Stroke::new(1.5, c.gamma_multiply(fade)),
                ));
            }
            Some(Ink::Waste) => {
                painter.extend(egui::Shape::dashed_line(
                    &line,
                    Stroke::new(1.5, waste_colour().gamma_multiply(fade)),
                    3.0,
                    3.0,
                ));
            }
            Some(Ink::Alignment) => {
                painter.add(super::lines::line(line, false, Stroke::new(3.0, accent)));
            }
            None => {}
        }
    };
    let mut ink: Option<Ink> = None;
    let mut line: Vec<Pos2> = Vec::new();
    for w in shown.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if !is_cut_move(a, b) {
            flush(ink.take(), std::mem::take(&mut line));
            continue;
        }
        let this = if kind(b) == Some(ToolpathKind::Alignment) {
            Ink::Alignment
        } else if b.waste {
            Ink::Waste
        } else {
            Ink::Tip(tip_colour(d.mat, b.deviation_mm).unwrap_or(accent))
        };
        if ink != Some(this) {
            flush(ink, std::mem::take(&mut line));
            ink = Some(this);
            line.push(screen(a.tip));
        }
        push_point(&mut line, screen(b.tip));
    }
    flush(ink, line);
    // The head and the blade where the time stands, while not at the end.
    if !d.faded
        && let Some(s) = tail
    {
        let (h, tip) = (screen(s.axis), screen(s.tip));
        painter.line_segment([h, tip], Stroke::new(1.5, d.contrast));
        painter.circle_stroke(h, 5.0, Stroke::new(1.5, d.contrast));
        painter.circle_filled(tip, 2.5, d.contrast);
    }
    (drawn_down, total_down)
}

/// Moves `left` mm along the line from `a` to `b`: the point reached,
/// and true when the whole line fits.
fn advance(a: kurbo::Point, b: kurbo::Point, left: &mut f64) -> (kurbo::Point, bool) {
    let len = a.distance(b);
    // The total is summed in another order: a rounding error of the
    // last bit must not leave the last move short.
    if *left >= len - 1e-9 {
        *left = (*left - len).max(0.0);
        (b, true)
    } else {
        let f = if len > 0.0 {
            (*left / len).max(0.0)
        } else {
            0.0
        };
        *left = 0.0;
        (lerp(a, b, f), false)
    }
}

/// Firmware mode: the sent path, as the plotter gets it, up to `d.t_mm`
/// of head travel from the home: travel dotted, cuts in a colour that is
/// never a grade colour, and the head where the time stands. Returns
/// the cut segments drawn and the run's total.
fn draw_commanded(
    painter: &egui::Painter,
    run: &SimRun,
    d: &DrawInput,
    travel: Color32,
    fade: f32,
) -> (usize, usize) {
    let ink = Stroke::new(
        2.0,
        canvas::rgb(flatcraft_core::colour::commanded_colour(d.mat)).gamma_multiply(fade),
    );
    let screen = |p: kurbo::Point| d.view.mm_to_screen(p);
    let mut left = if d.faded { f64::INFINITY } else { d.t_mm };
    let mut drawn = 0;
    let mut head = None;
    let mut at = run.job.plan.home;
    'runs: for &i in &run.plan_index {
        let Some(tp) = run.job.plan.toolpaths.get(i) else {
            continue;
        };
        for r in tp.runs() {
            let Some(&first) = r.points.first() else {
                continue;
            };
            let (end, whole) = advance(at, first, &mut left);
            if at.distance(end) > 0.0 && d.travel {
                painter.extend(egui::Shape::dotted_line(
                    &[screen(at), screen(end)],
                    travel,
                    5.0,
                    0.9,
                ));
            }
            if !whole {
                head = Some(end);
                break 'runs;
            }
            let mut line = Vec::with_capacity(r.points.len());
            line.push(screen(first));
            let mut stop = false;
            for w in r.points.windows(2) {
                let (end, whole) = advance(w[0], w[1], &mut left);
                push_point(&mut line, screen(end));
                if !whole {
                    head = Some(end);
                    stop = true;
                    break;
                }
                drawn += 1;
            }
            if line.len() > 1 {
                painter.add(super::lines::line(line, false, ink));
            }
            if stop {
                break 'runs;
            }
            at = *r.points.last().unwrap_or(&first);
        }
    }
    // The head where the time stands, while not at the end.
    if !d.faded
        && let Some(h) = head
    {
        let h = screen(h);
        painter.circle_stroke(h, 5.0, Stroke::new(1.5, d.contrast));
        painter.circle_filled(h, 2.5, d.contrast);
    }
    (drawn, run.commanded.segments)
}

/// The rings of the worst spots, each a small button: its card says what
/// happens there, and a click asks to centre the view on it (returned).
pub fn rings(
    ui: &Ui,
    painter: &egui::Painter,
    rect: Rect,
    view: &CanvasView,
    spots: &[SpotView],
) -> Option<kurbo::Point> {
    let mut centre = None;
    let stroke = Stroke::new(RING_WIDTH, ring_colour());
    for (i, spot) in spots.iter().enumerate() {
        let c = view.mm_to_screen(spot.at);
        if !rect.contains(c) {
            continue;
        }
        painter.circle_stroke(c, RING_RADIUS, stroke);
        let hit = Rect::from_center_size(c, Vec2::splat(2.0 * RING_RADIUS + 4.0));
        let r = ui.interact(
            hit,
            ui.scope_id().with(("flatcraft-sim-spot", i)),
            Sense::click(),
        );
        let name = spot_name(i);
        super::settings::set_name(ui, &r, &name);
        super::groups::card(&r, &name, &spot_card(spot), None, false);
        if r.clicked() {
            centre = Some(spot.at);
        }
    }
    centre
}

/// "Worst spot 1".
pub fn spot_name(i: usize) -> String {
    format!("Worst spot {}", i + 1)
}

fn spot_card(spot: &SpotView) -> String {
    format!(
        "{} Click to centre the view here and zoom in.",
        spot.note.trim()
    )
}

/// The view moved so `at` sits in the middle of `rect`, zoomed in to at
/// least 8 points per mm, so the spot can be seen.
pub fn centred(view: &CanvasView, rect: Rect, at: kurbo::Point) -> CanvasView {
    let px_per_mm = view.px_per_mm.max(8.0);
    let mut v = CanvasView {
        offset: Vec2::ZERO,
        px_per_mm,
    };
    let now = v.mm_to_screen(at);
    v.offset = rect.center() - now;
    v
}

/// The note at the top left of the canvas.
pub fn canvas_note(painter: &egui::Painter, rect: Rect, text: &str, t: &Tokens) {
    let galley = painter.layout_no_wrap(
        text.to_string(),
        fonts::medium(metrics::TEXT_SECONDARY),
        t.text_dim,
    );
    let at = rect.left_top()
        + Vec2::new(
            canvas::RULER + metrics::SPACE_8,
            canvas::RULER + metrics::SPACE_8,
        );
    painter.galley(at, galley, t.text_dim);
}

// ---------------------------------------------------------------- panel

/// "45 s" or "3 min 05 s".
pub fn time_text(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as u64;
    if s < 60 {
        format!("{s} s")
    } else {
        format!("{} min {:02} s", s / 60, s % 60)
    }
}

fn mm(v: f64) -> String {
    format!("{v:.3} mm")
}

/// The card of the grade.
pub const GRADE_CARD: &str = "How well the blade follows your lines, after a full simulation of the drag knife: its tip trails a little behind the head, so it can cut a corner short or start off the line. Good means at least 98 % of the line is on target, every spot is within 0.06 mm of the line, nothing you keep is cut and the blade is never pushed. Fair means at least 90 % of the line is on target and nothing you keep is cut, but some spots stray, the blade is pushed or a little of the line is missed. Poor means the blade cuts into material you keep or less than 90 % of the line is on target. The reason after the grade says what counts most.";

/// The card of the share of the line on target.
pub const ON_TARGET_CARD: &str = "How much of your line the blade cuts within the limit, in percent. It only counts the line itself: a cut into material you keep or a pushed blade makes the grade worse even when this is high.";

/// The ids of the Simulate stage's sections.
pub const NUMBERS: &str = "sim.numbers";
pub const HINTS: &str = "sim.hints";
pub const SPOTS: &str = "sim.spots";
pub const STRATEGIES: &str = "sim.strategies";
pub const LEGEND: &str = "sim.legend";

/// The cards of those sections.
pub const NUMBERS_CARD: &str = "The numbers of the simulated cut: how far the blade tip strays, what it misses, how far it cuts and travels, and a rough time.";
pub const SENT_NUMBERS_CARD: &str = "The numbers of the path the plotter is sent: how far it cuts and travels, how often the knife lifts, and a rough time.";
pub const HINTS_CARD: &str = "What the simulation noticed about this job and this simulation.";
pub const SPOTS_CARD: &str = "The places where the blade tip strays most from your line, beyond the limit. Click one to zoom in on it.";
pub const STRATEGIES_CARD: &str = COMPARE_CARD;
pub const LEGEND_CARD: &str =
    "What the lines and areas on the mat mean. Hover a row to learn more.";

/// Why Worst spots is dimmed in firmware mode.
pub const NO_SPOTS_FIRMWARE: &str =
    "Worst spots come with a grade. FlatCraft's correction above has one.";

/// A metric: its name, its card and its value.
type Metric = (&'static str, &'static str, String);

/// The Numbers rows of a graded run (host and pen mode): name and card.
/// [`metrics_of`] gives their values in this order, and the panel of a
/// first run that is still simulating shows the same rows.
const GRADED_ROWS: [(&str, &str); 10] = [
    (
        "Worst miss",
        "The farthest the blade tip strays from your line anywhere in the job. Within 0.06 mm it is green on the mat.",
    ),
    (
        "Worst corner",
        "The farthest the tip misses a corner. A drag knife cuts corners short unless FlatCraft or the plotter steers it around them.",
    ),
    (
        "Closure gap",
        "How far the end of a closed cut misses its start. A gap leaves the piece hanging by a thread.",
    ),
    (
        "Not cut through",
        "The length of line the blade never reaches. The piece will not come out there.",
    ),
    (
        "Into kept material",
        "The deepest the blade tip goes into a part you keep, for example while it turns. Zero is what you want.",
    ),
    (
        "Blade pushed",
        "Moves where the head pushes the blade from behind instead of pulling it. That can tear the material.",
    ),
    (
        "Cut length",
        "How far the blade cuts, waste moves included.",
    ),
    (
        "Travel",
        "How far the head moves with the blade up, between cuts.",
    ),
    (
        "Lifts",
        "How often the blade goes up. Each lift and drop costs a little time.",
    ),
    (
        "Time (estimate)",
        "A rough guess of the cut time at this speed, from the moves and the lifts. Real plotters vary.",
    ),
];

/// The Numbers rows of a firmware run (the sent path): name and card, in
/// the order [`metrics_of`] gives their values.
const SENT_ROWS: [(&str, &str); 6] = [
    ("Cut length", "How far the head moves with the blade down."),
    (
        "Travel",
        "How far the head moves with the blade up, between cuts.",
    ),
    (
        "Segments",
        "The straight moves the plotter gets. Curves are sent as many short ones.",
    ),
    ("Lifts", "How often the blade goes up."),
    (
        "Sharpest bend",
        "The largest change of direction where two of the short straight moves meet, in degrees. Small numbers mean smooth curves.",
    ),
    (
        "Time (estimate)",
        "A rough guess of the cut time at this speed, from the moves and the lifts. Real plotters vary.",
    ),
];

/// The names of the Numbers rows: a graded run's, or in firmware mode the
/// sent path's.
fn metric_names(firmware: bool) -> Vec<&'static str> {
    let rows: &[(&str, &str)] = if firmware { &SENT_ROWS } else { &GRADED_ROWS };
    rows.iter().map(|r| r.0).collect()
}

/// `rows` with their `values`, one each (the lengths match at compile
/// time).
fn with_values<const N: usize>(
    rows: &[(&'static str, &'static str); N],
    values: [String; N],
) -> Vec<Metric> {
    rows.iter()
        .zip(values)
        .map(|(&(name, card), value)| (name, card, value))
        .collect()
}

fn metrics_of(run: &SimRun) -> Vec<Metric> {
    match &run.result {
        Some(r) => {
            let m = &r.metrics;
            with_values(
                &GRADED_ROWS,
                [
                    mm(m.max_hausdorff_mm),
                    mm(m.max_corner_deviation_mm),
                    mm(m.max_closure_gap_mm),
                    format!("{:.1} mm", m.uncut_mm),
                    mm(m.max_into_kept_mm),
                    m.pushed.to_string(),
                    super::cut::mm_text(m.cut_mm),
                    super::cut::mm_text(m.travel_mm),
                    m.lifts.to_string(),
                    time_text(run.estimate_s),
                ],
            )
        }
        None => {
            let c = &run.commanded;
            with_values(
                &SENT_ROWS,
                [
                    super::cut::mm_text(c.cut_mm),
                    super::cut::mm_text(c.travel_mm),
                    c.segments.to_string(),
                    c.lifts.to_string(),
                    format!("{:.1} deg", c.max_turn_per_vertex_deg),
                    time_text(run.estimate_s),
                ],
            )
        }
    }
}

/// The grade line: a dot in the grade's colour (none in firmware mode,
/// where nothing is graded) and the text, with its card.
fn grade_line_ui(
    ui: &mut Ui,
    text: &str,
    colour: Option<Color32>,
    card: (&str, &str),
    why: Option<&str>,
) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let (rect, _) = ui.allocate_exact_size(
            Vec2::new(
                metrics::SPACE_16,
                metrics::line_height(ui, &metrics::heading()),
            ),
            Sense::hover(),
        );
        if let Some(c) = colour {
            ui.painter().circle_filled(rect.center(), 6.0, c);
        }
        let g = ui.add_enabled(
            why.is_none(),
            egui::Label::new(RichText::new(text).font(metrics::heading())).wrap(),
        );
        super::groups::card(&g, card.0, card.1, why, false);
    });
}

/// What the teaching card's FlatCraft row shows.
pub enum HostView {
    /// Not asked for (or another state).
    Idle,
    Running,
    Done(Arc<SimRun>),
    Failed(String),
}

/// What a click on the teaching card's button asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostClick {
    /// Draw FlatCraft's corrected path on the canvas.
    Show,
    /// Draw the plotter's own path again.
    Hide,
    /// Run the failed compare again.
    Retry,
}

/// The teaching card of a firmware plotter, in the grade's place: why
/// nothing is graded, then two lines, "Your plotter: Not graded" and
/// "With FlatCraft's correction: <grade>" (compared by itself), and the
/// button that draws FlatCraft's path on the canvas (`shown`: it is drawn
/// now, so the button hides it). The grade wraps, in room for the longest
/// one, so nothing below moves when the compare lands. Returns what the button asked for.
pub fn firmware_card(ui: &mut Ui, view: HostView, shown: bool, t: &Tokens) -> Option<HostClick> {
    let mut clicked = None;
    egui::Frame::new()
        .fill(t.surface)
        .stroke(egui::Stroke::new(1.0, t.border))
        .corner_radius(t.radius)
        .inner_margin(egui::Margin::same(metrics::CARD_PAD as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = metrics::SPACE_4;
            let card = format!("{NOT_GRADED_CARD}\n\n{}", simulate::FIRMWARE_NOTE);
            let r = ui.label(RichText::new(FIRMWARE_TITLE).font(metrics::section_title()));
            super::groups::card(&r, FIRMWARE_TITLE, &card, None, false);
            ui.add(egui::Label::new(FIRMWARE_TEACH).wrap());
            let mine = plotter_line(NOT_GRADED_SHORT);
            let l = ui.add(egui::Label::new(&mine).truncate());
            super::groups::card(&l, YOUR_PLOTTER, YOUR_PLOTTER_CARD, None, false);
            let value = match &view {
                HostView::Idle => NOT_COMPARED.to_string(),
                HostView::Running => COMPARING.to_string(),
                HostView::Done(run) => match &run.result {
                    Some(r) => grade_short(&r.metrics),
                    None => NOT_GRADED_SHORT.to_string(),
                },
                HostView::Failed(e) => e.clone(),
            };
            let fix = fix_line(&value);
            // Room for the longest grade, so nothing below moves when the
            // compare lands.
            let font = egui::TextStyle::Body.resolve(ui.style());
            let ink = ui.visuals().text_color();
            let width = ui.available_width();
            let longest = ui.painter().layout(fix_line(LONGEST), font, ink, width);
            let room = Vec2::new(width, longest.size().y);
            let l = ui
                .allocate_ui(room, |ui| {
                    ui.set_min_height(room.y);
                    ui.add(egui::Label::new(&fix).wrap())
                })
                .inner;
            super::groups::card(&l, FLATCRAFT_FIX, FLATCRAFT_FIX_CARD, None, false);
            let graded = matches!(&view, HostView::Done(run) if run.result.is_some());
            let (label, card, why, click) = match &view {
                HostView::Done(_) if graded && shown => {
                    (BACK_TO_PLOTTER, BACK_TO_PLOTTER_CARD, None, HostClick::Hide)
                }
                HostView::Done(_) if graded => (SHOW_HOST, SHOW_HOST_CARD, None, HostClick::Show),
                HostView::Done(_) => (
                    SHOW_HOST,
                    SHOW_HOST_CARD,
                    Some(NO_HOST_PATH),
                    HostClick::Show,
                ),
                HostView::Failed(_) => (COMPARE_HOST, COMPARE_HOST_CARD, None, HostClick::Retry),
                HostView::Idle | HostView::Running => (
                    SHOW_HOST,
                    SHOW_HOST_CARD,
                    Some(SIMULATING_CARD),
                    HostClick::Show,
                ),
            };
            let b = ui.add_enabled(why.is_none(), egui::Button::new(label));
            super::groups::card(&b, label, card, why, false);
            if b.clicked() {
                clicked = Some(click);
            }
        });
    clicked
}

/// "..." where the grade goes while a run goes, as tall as the grade line
/// `like` would be, so the sections below keep their place.
fn grade_placeholder(ui: &mut Ui, like: &str) {
    // The grade line laid out unseen takes the room; "..." is painted in.
    let rect = ui
        .scope(|ui| {
            ui.set_invisible();
            grade_line_ui(ui, like, None, ("Grade", GRADE_CARD), None);
        })
        .response
        .rect;
    let text = Rect::from_min_max(
        rect.min + Vec2::new(metrics::SPACE_16, 0.0),
        Pos2::new(
            rect.right(),
            rect.min.y + metrics::line_height(ui, &metrics::heading()),
        ),
    );
    let dim = ui.visuals().weak_text_color();
    ui.painter().text(
        text.left_top(),
        egui::Align2::LEFT_TOP,
        "...",
        metrics::heading(),
        dim,
    );
    let r = ui.interact(
        text,
        ui.scope_id().with("flatcraft-grade-wait"),
        Sense::hover(),
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, false, "..."));
    super::groups::card(&r, "Grade", GRADE_CARD, Some(SIMULATING_CARD), false);
}

/// The stage panel of Simulate for a finished run: the grade and its
/// note, then the sections Numbers, Hints, Worst spots, Strategies and
/// Legend. In firmware mode nothing is graded: no grade colour, no worst
/// spots, and the numbers are of the sent path.
pub fn panel(
    ui: &mut Ui,
    st: &mut SimState,
    cur: &Current,
    snap: &Snapshot,
    t: &Tokens,
    actions: &mut Vec<Action>,
) -> Option<kurbo::Point> {
    panel_with(ui, st, cur, snap, t, actions, false)
}

/// The panel while the simulation of the latest change runs: the run
/// before faded and inert, with "Simulating..." in the Numbers header, so
/// no section moves; without a run before, [`running_panel`].
pub fn running(
    ui: &mut Ui,
    st: &mut SimState,
    snap: &Snapshot,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    match st.faded() {
        Some(cur) => {
            ui.scope(|ui| {
                ui.multiply_opacity(0.5);
                ui.disable();
                panel_with(ui, st, &cur, snap, t, actions, true);
            });
        }
        None => running_panel(ui, snap, t),
    }
}

#[allow(clippy::too_many_arguments)]
fn panel_with(
    ui: &mut Ui,
    st: &mut SimState,
    cur: &Current,
    snap: &Snapshot,
    t: &Tokens,
    actions: &mut Vec<Action>,
    running: bool,
) -> Option<kurbo::Point> {
    use super::inspector::blocks;
    let run = &cur.run;
    let mut centre = None;
    let firmware = run.result.is_none();
    match &run.result {
        // The run before never shows its grade: the new state may grade
        // differently. "..." in the room its grade took, so nothing moves.
        Some(r) if running => {
            grade_placeholder(ui, &grade_line(&r.metrics));
            blocks::status_line(ui, "", t.text_dim);
        }
        None if running => {
            firmware_card(ui, HostView::Idle, false, t);
        }
        Some(r) => {
            let m = &r.metrics;
            // The grade and why first; the share on target after it.
            grade_line_ui(
                ui,
                &grade_line(m),
                Some(grade_colour(m.grade, t)),
                ("Grade", GRADE_CARD),
                None,
            );
            let s = blocks::status_line(ui, &on_target_text(m.on_target_pct), t.text_dim);
            super::groups::card(&s, "On target", ON_TARGET_CARD, None, false);
        }
        None => {
            let view = match st.host_compared(snap) {
                _ if st.host_comparing() => HostView::Running,
                Some(Ok(run)) => HostView::Done(run.clone()),
                Some(Err(e)) => HostView::Failed(super::person_text(e)),
                None => HostView::Idle,
            };
            let shown = st.host_shown(snap).is_some();
            match firmware_card(ui, view, shown, t) {
                Some(HostClick::Show) => st.show_host_path(),
                Some(HostClick::Hide) => st.close_host_compare(),
                Some(HostClick::Retry) => st.request_host_compare(),
                None => {}
            }
        }
    }
    let rows = metrics_of(run);
    let summary = match &run.result {
        Some(r) => format!(
            "worst miss {} · {}",
            mm(r.metrics.max_hausdorff_mm),
            time_text(run.estimate_s)
        ),
        None => format!(
            "travel {:.0} mm · {}",
            run.commanded.travel_mm,
            time_text(run.estimate_s)
        ),
    };
    let card = if firmware {
        SENT_NUMBERS_CARD
    } else {
        NUMBERS_CARD
    };
    let (summary, live) = if running {
        (SIMULATING.to_string(), SIMULATING)
    } else {
        (summary, "")
    };
    blocks::section_live(ui, NUMBERS, "Numbers", card, &summary, live, true, |ui| {
        let names: Vec<&str> = rows.iter().map(|r| r.0).collect();
        blocks::labels(ui, &names);
        for (name, card, value) in &rows {
            blocks::data_row(ui, name, card, value, None);
        }
    });
    // The job's warnings come first in `run.warnings`, at their own
    // indexes: the hidden and skipped objects among them are one note per
    // kind, as in the Plan panel, and a quiet one is a line of its own.
    let warnings: Vec<&String> = run
        .warnings
        .iter()
        .enumerate()
        .filter(|(i, _)| !super::left_out::in_a_note(&run.job, *i) && !run.job.is_quiet(*i))
        .map(|(_, w)| w)
        .collect();
    let n = warnings.len() + super::left_out::note_count(&run.job);
    blocks::section(
        ui,
        HINTS,
        "Hints",
        HINTS_CARD,
        &super::cut::hints_summary(n),
        true,
        |ui| {
            let quiet = super::cut::no_warm_up_line(ui, &run.job, t);
            if n == 0 {
                if !quiet {
                    blocks::status_line(ui, "Nothing to tell.", t.text_dim);
                }
                return;
            }
            for (i, w) in warnings.iter().enumerate() {
                if i > 0 {
                    ui.add_space(metrics::SPACE_4);
                }
                blocks::hint_card(ui, t, None, None, w, &[]);
            }
            if !warnings.is_empty() && !run.job.left_out.is_empty() {
                ui.add_space(metrics::SPACE_4);
            }
            super::left_out::left_out_notes(ui, &run.job, snap.doc_id, t, actions);
            ui.add_space(metrics::SPACE_4);
        },
        None,
    );
    let spots = match cur.spots.len() {
        _ if firmware => "not in firmware mode".to_string(),
        0 => "none".to_string(),
        1 => "1 spot".to_string(),
        n => format!("{n} spots"),
    };
    blocks::section(
        ui,
        SPOTS,
        "Worst spots",
        SPOTS_CARD,
        &spots,
        true,
        |ui| {
            if firmware {
                let r = ui.add_enabled(
                    false,
                    egui::Label::new(RichText::new(NO_SPOTS_FIRMWARE).color(t.text_dim)).wrap(),
                );
                super::groups::card(
                    &r,
                    "Worst spots",
                    SPOTS_CARD,
                    Some(NO_SPOTS_FIRMWARE),
                    false,
                );
                ui.add_space(metrics::ROW_GAP);
                return;
            }
            if cur.spots.is_empty() {
                blocks::status_line(
                    ui,
                    "None beyond the limit. Clean cut, Mr. Sulu.",
                    t.text_dim,
                );
            }
            for (i, spot) in cur.spots.iter().enumerate() {
                let text = format!("{}. {}", i + 1, spot.label);
                let r = ui.button(text);
                let name = spot_name(i);
                super::groups::card(&r, &name, &spot_card(spot), None, false);
                if r.clicked() {
                    centre = Some(spot.at);
                }
                ui.add_space(metrics::ROW_GAP);
            }
        },
        None,
    );
    let compared = if st.comparing() {
        COMPARING.to_string()
    } else if st.compared(snap).is_some() {
        "compared".to_string()
    } else {
        "not compared yet".to_string()
    };
    blocks::section(
        ui,
        STRATEGIES,
        "Strategies",
        STRATEGIES_CARD,
        &compared,
        true,
        |ui| {
            ui.spacing_mut().item_spacing.y = metrics::ROW_GAP;
            compare(ui, st, snap, t, actions);
            ui.add_space(metrics::ROW_GAP);
        },
        None,
    );
    blocks::section(
        ui,
        LEGEND,
        "Legend",
        LEGEND_CARD,
        if firmware {
            "sent path, travel, kept, waste"
        } else {
            "head, tip, travel, spots, kept, waste"
        },
        true,
        |ui| legend(ui, snap, run, t),
        None,
    );
    centre
}

/// The panel while the first simulation of this document runs: the
/// grade with "...", and every section of a finished run in its place,
/// dimmed: Numbers with "Simulating..." in its header and its rows with
/// "...", the others with "..." (or what they will show anyway: the
/// dimmed Compare button, the firmware note of Worst spots) and the
/// reason in their cards. The rows are the ones the run will have (host
/// and pen mode, or firmware mode by the plotter's knife compensation),
/// so no section header moves when the run lands.
pub fn running_panel(ui: &mut Ui, snap: &Snapshot, t: &Tokens) {
    use super::inspector::blocks;
    let firmware = mode_of(snap) == Some(SimMode::Firmware);
    if firmware {
        ui.scope(|ui| {
            ui.disable();
            firmware_card(ui, HostView::Idle, false, t);
        });
    } else {
        grade_placeholder(ui, "...");
        let note = blocks::status_line(ui, "", t.text_dim);
        super::groups::card(&note, SIMULATING, SIMULATING_CARD, None, false);
    }
    let names = metric_names(firmware);
    blocks::section_live(
        ui,
        NUMBERS,
        "Numbers",
        NUMBERS_CARD,
        SIMULATING,
        SIMULATING,
        true,
        |ui| {
            blocks::labels(ui, &names);
            for name in names {
                // Dimmed, and their cards say why.
                blocks::data_row(ui, name, SIMULATING_CARD, "...", Some(SIMULATING_CARD));
            }
        },
    );
    for (id, title, card) in [
        (HINTS, "Hints", HINTS_CARD),
        (SPOTS, "Worst spots", SPOTS_CARD),
        (STRATEGIES, "Strategies", STRATEGIES_CARD),
        (LEGEND, "Legend", LEGEND_CARD),
    ] {
        blocks::section(
            ui,
            id,
            title,
            &format!("{card} {SIMULATING_CARD}"),
            "...",
            true,
            |ui| match id {
                // What a landed run shows here does not depend on the run:
                // the same text, so the height is the same.
                SPOTS if firmware => {
                    let r = ui.add_enabled(
                        false,
                        egui::Label::new(RichText::new(NO_SPOTS_FIRMWARE).color(t.text_dim)).wrap(),
                    );
                    super::groups::card(&r, title, card, Some(NO_SPOTS_FIRMWARE), false);
                    ui.add_space(metrics::ROW_GAP);
                }
                // The Compare button of a run not compared yet, dimmed
                // until the run lands.
                STRATEGIES => {
                    ui.spacing_mut().item_spacing.y = metrics::ROW_GAP;
                    let r = ui.add_enabled(false, egui::Button::new(COMPARE));
                    super::groups::card(&r, COMPARE, COMPARE_CARD, Some(SIMULATING_CARD), false);
                    ui.add_space(metrics::ROW_GAP);
                }
                // One line, as "Nothing to tell." or "None beyond the
                // limit." of a landed run.
                _ => {
                    let r = blocks::status_line(ui, "...", t.text_dim);
                    super::groups::card(&r, title, card, Some(SIMULATING_CARD), false);
                }
            },
            None,
        );
    }
}

/// The legend rows of the Simulate stage: name and hover card.
pub const LEGEND_HEAD: (&str, &str) = (
    "Head",
    "The thin grey line is where the head moves. The blade tip trails a little behind it, so the tip's line is the one that counts.",
);
pub const LEGEND_GOOD: (&str, &str) = (
    "On the line",
    "Green: the blade tip is within 0.06 mm of your line. That is as close as the plotter can cut.",
);
pub const LEGEND_WARN: (&str, &str) = (
    "Close",
    "Amber: the tip is within 0.12 mm of your line, twice the limit. Most materials forgive this.",
);
pub const LEGEND_BAD: (&str, &str) = (
    "Off the line",
    "Red: the tip is more than 0.12 mm from your line. Look here: a corner may be cut short or torn.",
);
pub const LEGEND_WASTE_MOVE: (&str, &str) = (
    "Waste move",
    "Dashed slate lines are blade-down moves in the waste on purpose: the turns and lead-ins that point the blade before a cut. They never touch what you keep.",
);
pub const LEGEND_ALIGNMENT: (&str, &str) = (
    super::cut::WARM_UP,
    "The thick magenta line is the warm-up cut: a short first cut in the waste, usually a small curve, that turns the tip of the blade the right way.",
);
pub const LEGEND_RING: (&str, &str) = (
    "Worst spot",
    "A ring marks a place beyond the limit. Hover it to see what happens there, click it to zoom in.",
);
pub const LEGEND_COMMANDED: (&str, &str) = (
    "Path sent to the plotter",
    "The path the plotter is told to move along (the commanded path). The firmware turns the blade around the corners itself, so FlatCraft cannot show where the tip really goes.",
);

fn legend(ui: &mut Ui, snap: &Snapshot, run: &SimRun, t: &Tokens) {
    use super::cut::LegendSample as S;
    let mat = canvas::mat_rgb(snap);
    let contrast = canvas::rgb(canvas::contrast_colour(mat));
    // A pen cuts nothing out, so the mat shows no kept part and no waste.
    let kept_why = super::cut::kept_why(snap);
    let travel = (
        if super::cut::draws(snap) {
            super::cut::LEGEND_PEN_TRAVEL
        } else {
            super::cut::LEGEND_TRAVEL
        },
        S::Dotted,
        contrast.gamma_multiply(0.45),
    );
    let kept = (super::cut::LEGEND_KEPT, S::Kept, t.kept_paper);
    let waste = (
        super::cut::LEGEND_WASTE,
        S::Waste,
        super::kept::hatch_colour(mat, t),
    );
    let rows: Vec<((&str, &str), S, Color32)> = if run.result.is_some() {
        let [g, a, r] = flatcraft_core::colour::deviation_colours(mat).map(canvas::rgb);
        let mut rows = vec![
            (LEGEND_HEAD, S::Thin, head_colour()),
            (LEGEND_GOOD, S::Solid, g),
            (LEGEND_WARN, S::Solid, a),
            (LEGEND_BAD, S::Solid, r),
            (LEGEND_WASTE_MOVE, S::Dashed, waste_colour()),
        ];
        if run
            .job
            .plan
            .toolpaths
            .iter()
            .any(|t| t.kind == ToolpathKind::Alignment)
        {
            rows.push((
                LEGEND_ALIGNMENT,
                S::Thick,
                canvas::rgb(canvas::cut_colour(mat)),
            ));
        }
        rows.extend([travel, (LEGEND_RING, S::Ring, ring_colour()), kept, waste]);
        rows
    } else {
        vec![
            (
                LEGEND_COMMANDED,
                S::Solid,
                canvas::rgb(flatcraft_core::colour::commanded_colour(mat)),
            ),
            travel,
            kept,
            waste,
        ]
    };
    let rows: Vec<super::cut::LegendRow> = rows
        .into_iter()
        .map(|(text, s, c)| {
            let why = matches!(s, S::Kept | S::Waste)
                .then_some(kept_why)
                .flatten();
            (text, s, c, why)
        })
        .collect();
    super::cut::legend_rows(ui, mat, contrast, &rows);
}

/// The card of the error line when the strategy comparison failed.
pub const COMPARE_FAILED_CARD: &str = "The comparison did not finish, so there are no numbers to show. Nothing in your job changed. Press Compare strategies to run it again.";

/// The card of a strategy's numbers in the comparison.
pub const COMPARE_ROW_CARD: &str = "On target: the share of your line the blade cuts within the limit. Worst miss: the farthest the blade tip strays from your line. Travel: how far the head moves with the blade up. Crossings: blade-up moves over a finished cut, each can snag a loose piece. Time: a rough guess of the cut time.";

fn compare(ui: &mut Ui, st: &mut SimState, snap: &Snapshot, t: &Tokens, actions: &mut Vec<Action>) {
    let comparing = st.comparing();
    let rows = st.compared(snap).cloned();
    let runs = match rows {
        Some(Ok(r)) if !comparing => r,
        rows => {
            // A failed comparison says why, and the button stays under it
            // to try again.
            if let Some(Err(e)) = &rows
                && !comparing
            {
                let text = super::person_text(e);
                let r = ui.add(egui::Label::new(RichText::new(&text).color(t.danger)).wrap());
                super::groups::card(&r, "Compare strategies", COMPARE_FAILED_CARD, None, false);
            }
            let r = ui.add_enabled(!comparing, egui::Button::new(COMPARE));
            let why = comparing.then_some("Wait a moment: the strategies are being compared.");
            super::groups::card(&r, COMPARE, COMPARE_CARD, why, false);
            if r.clicked() {
                st.request_compare();
            }
            if comparing {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(COMPARING).color(t.text_dim));
                });
            }
            return;
        }
    };
    // One small block per strategy, so the panel keeps its width.
    let own = snap.step().strategy;
    for run in &runs {
        let name = super::settings_window::strategy_name(run.strategy);
        let mine = run.strategy == own;
        egui::Frame::new()
            .fill(if mine {
                t.surface
            } else {
                Color32::TRANSPARENT
            })
            .corner_radius(t.radius)
            .inner_margin(egui::Margin::symmetric(metrics::SPACE_8 as i8, metrics::SPACE_4 as i8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(name).strong());
                    if let Some(r) = &run.result {
                        let m = &r.metrics;
                        // The colour on a dot (3:1 for graphics), the
                        // text in the text colour (4.5:1 on any fill).
                        let (dot, _) =
                            ui.allocate_exact_size(
                                Vec2::new(metrics::DOT_SLOT, metrics::line_height(ui, &metrics::body())),
                                Sense::hover(),
                            );
                        ui.painter()
                            .circle_filled(dot.center(), 4.0, grade_colour(m.grade, t));
                        let g = ui.label(grade_short(m));
                        super::groups::card(&g, "Grade", GRADE_CARD, None, false);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let label = if mine { "In use" } else { "Use" };
                        let r = ui.add_enabled(!mine, egui::Button::new(label).small());
                        let title = format!("Use {name}");
                        super::settings::set_name(ui, &r, &title);
                        let why = mine.then_some("This job already cuts in this order.");
                        super::groups::card(
                            &r,
                            &title,
                            "Cuts this document in this order. One undo step.",
                            why,
                            false,
                        );
                        if r.clicked() {
                            actions.push(Action::Run {
                                doc_id: snap.doc_id,
                                command: "job.set_strategy",
                                params: super::inspector::job::with_step(
                                    snap,
                                    serde_json::json!({
                                        "strategy": simulate::strategy_name(run.strategy)
                                    }),
                                ),
                            });
                        }
                    });
                });
                let numbers = match &run.result {
                    Some(r) => {
                        let m = &r.metrics;
                        let crossings = match m.travel_crossings {
                            1 => "1 crossing".to_string(),
                            n => format!("{n} crossings"),
                        };
                        format!(
                            "{:.0} % on target · worst miss {} · travel {:.0} mm · {crossings} · {}",
                            m.on_target_pct,
                            mm(m.max_hausdorff_mm),
                            m.travel_mm,
                            time_text(run.estimate_s)
                        )
                    }
                    None => format!(
                        "Travel {:.0} mm · {}",
                        run.commanded.travel_mm,
                        time_text(run.estimate_s)
                    ),
                };
                let n = ui.add(egui::Label::new(RichText::new(numbers).color(t.text_dim)).wrap());
                super::groups::card(&n, name, COMPARE_ROW_CARD, None, false);
            });
    }
    if runs.iter().all(|r| r.result.is_none()) {
        ui.label(RichText::new(FIRMWARE_COMPARE_NOTE).color(t.text_dim));
    }
}

/// The mode the step the Prepare workspace shows simulates in, if there is
/// a plotter: a pen step is drawn by a pen, else the plotter's mode.
pub fn mode_of(snap: &Snapshot) -> Option<SimMode> {
    if let Some(Ok(input)) = &snap.step_input {
        return Some(SimMode::of_input(input));
    }
    snap.plotter.as_ref().map(SimMode::of)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The metrics of a 50 mm square simulated with the blade offset `d`
    /// and no compensation.
    fn metrics(d: f64) -> flatcraft_sim::JobMetrics {
        let p = |x: f64, y: f64| kurbo::Point::new(x, y);
        let square = flatcraft_path::Toolpath::new(
            vec![
                p(10.0, 10.0),
                p(60.0, 10.0),
                p(60.0, 60.0),
                p(10.0, 60.0),
                p(10.0, 10.0),
            ],
            true,
            flatcraft_path::PathRef {
                object: flatcraft_core::document::ObjectId(1),
                path_index: 0,
            },
        );
        flatcraft_sim::run(
            &[square],
            kurbo::Point::ZERO,
            &flatcraft_sim::SimSettings::float(d),
            5,
            &flatcraft_sim::TimeModel::PROVISIONAL,
        )
        .unwrap()
        .metrics
    }

    /// The grade always comes with the reason that decided it, so a high
    /// share on target next to Poor never reads as a contradiction; the reason
    /// follows the engine's grading order.
    #[test]
    fn grade_reason_explains_a_grade_the_score_does_not() {
        let good = metrics(0.0);
        assert_eq!(good.grade, Grade::Good);
        assert_eq!(grade_reason(&good), None);
        assert_eq!(grade_line(&good), "Good");
        // Poor with a high share on target: cuts into kept material.
        let into_kept = flatcraft_sim::JobMetrics {
            grade: Grade::Poor,
            on_target_pct: 98.0,
            max_into_kept_mm: 0.234,
            ..good.clone()
        };
        assert_eq!(
            grade_line(&into_kept),
            "Poor: cuts up to 0.23 mm into material you keep"
        );
        assert_eq!(grade_short(&into_kept), "Poor · cuts into kept");
        let missed = flatcraft_sim::JobMetrics {
            grade: Grade::Poor,
            on_target_pct: 80.0,
            ..good.clone()
        };
        assert_eq!(grade_line(&missed), "Poor: misses 20 % of the line");
        let pushed = flatcraft_sim::JobMetrics {
            grade: Grade::Fair,
            pushed: 2,
            ..good.clone()
        };
        assert_eq!(
            grade_line(&pushed),
            "Fair: pushes the blade from behind 2 times"
        );
        let strays = flatcraft_sim::JobMetrics {
            grade: Grade::Fair,
            max_hausdorff_mm: 0.1,
            ..good.clone()
        };
        assert_eq!(
            grade_line(&strays),
            "Fair: strays up to 0.10 mm from your line"
        );
        // A real uncompensated square: graded worse than Good, with a reason.
        let pen = metrics(0.3);
        assert_ne!(pen.grade, Grade::Good);
        assert!(grade_reason(&pen).is_some());
        assert_eq!(on_target_text(97.6), "98 % of the line on target");
    }

    #[test]
    fn time_text_reads_plainly() {
        assert_eq!(time_text(4.4), "4 s");
        assert_eq!(time_text(65.0), "1 min 05 s");
    }
}
