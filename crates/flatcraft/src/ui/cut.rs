//! Draws the Prepare workspace (`Workspace::Prepare`).
//!
//! The Prepare workspace on one screen: the Prepare bar on top
//! ([`super::cut_bar`]), the mat canvas with the planned cut and the
//! playback bar under it, and the Plan panel on the right with the hints,
//! the folded Details and the Send button.
//!
//! The job is planned with the engine's `job::build_classified`, the same
//! build `job.preview` runs. The input is taken in the frame's snapshot
//! (one short lock) and the build runs on a worker thread, only when the
//! input changed: the same geometry `Arc`s placed the same way with the
//! same settings and profiles give the same plan. A frame waits a moment
//! ([`PLAN_WAIT`]) for a plan it just asked for, so a small job shows at
//! once; a big one lands in a later frame. Meanwhile the canvas shows the
//! last plan faded with a "Planning..." note, and everything that counts
//! (stats, legend, timeline, kept overlay) reads only the plan of the
//! current input. A plan built for an older input is never shown.

use crate::ui::metrics;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use egui::{Align2, Color32, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};
use flatcraft_core::document::Mirror;
use flatcraft_device::{PlotterProfile, TransportSpec};
use flatcraft_engine::CommandError;
use flatcraft_engine::destination::Goes;
use flatcraft_engine::job::{BuildFailure, JobInput, JobResult, build_classified};
use flatcraft_engine::preview::{LinePattern, PlanInk, PlanLine, PlanLook, plan_look};
use flatcraft_path::{Alignment, Toolpath, ToolpathKind};

use super::canvas::{self, CanvasView};
use super::inspector::blocks;
use super::jobs::tree::Swatch;
use super::machines::roll::Roll;
use super::prepare::Snapshot;
use super::rails::{self, Side, SidePanel};
use super::save_offer::{NO_FOLDER_FILE, OfferState, SAVE_BUSY, SAVING_FIRST, Where};
use super::theme::Tokens;
use super::timeline::{self, Timeline};
use super::{Action, FlatCraftApp, fonts, person_text, settings};
use flatcraft_engine::patterns::{GUIDE, GUIDE_INTRO, GUIDE_TITLE, GuideSetting, GuideTest};

/// Where a label sits from its start point, in points.
const LABEL_OFFSET: Vec2 = Vec2::new(5.0, -4.0);
/// Rough size of label text at the label font: width per character and
/// line height, in points.
const LABEL_CHAR_W: f32 = 6.5;
const LABEL_H: f32 = 11.0;
/// The half size of the room a start's dot keeps free of labels.
const LABEL_DOT: f32 = 4.0;

/// Order numbers and arrows are left out while more starts than this are
/// on screen; a hint asks to zoom in.
pub const MAX_LABELS: usize = 300;
/// The hint shown instead of the order numbers.
pub const ZOOM_HINT: &str = "Zoom in to see the order numbers";
/// The colour of `look` from the canvas's colours of its inks (contrast,
/// cut, weed), at the look's opacity.
pub fn plan_colour(look: PlanLook, (contrast, cut, weed): (Color32, Color32, Color32)) -> Color32 {
    let base = match look.ink {
        PlanInk::Cut => cut,
        PlanInk::Weed => weed,
        PlanInk::Contrast => contrast,
    };
    if look.alpha < 1.0 {
        base.gamma_multiply(look.alpha)
    } else {
        base
    }
}

/// The most dashes of weed paths in one drawing; with more, all of them
/// are plain lines. Each dash is a shape in every frame, also outside the
/// canvas, and a file somebody edited can hold lines of any length. A
/// design's own weed paths can get here too, on a long roll zoomed in far.
const MAX_DASHES: f64 = 500_000.0;

/// How the weed paths of all `plans` that are drawn together look at
/// `view`'s zoom: dashed, or plain when that were more than
/// [`MAX_DASHES`].
pub(crate) fn weed_look<'a>(
    plans: impl Iterator<Item = &'a [Toolpath]>,
    view: &CanvasView,
) -> PlanLook {
    let look = plan_look(PlanLine::Weed);
    let LinePattern::Dashed { dash, gap } = look.pattern else {
        return look;
    };
    let long: f64 = plans
        .flatten()
        .filter(|tp| tp.kind == flatcraft_path::ToolpathKind::Weed)
        .flat_map(|tp| tp.points.windows(2))
        .map(|w| w[0].distance(w[1]))
        .sum();
    if long * f64::from(view.px_per_mm) / f64::from(dash + gap) <= MAX_DASHES {
        return look;
    }
    PlanLook {
        pattern: LinePattern::Solid,
        ..look
    }
}

/// Draws `pts` as `look` says (the table the plan picture uses too), in
/// `colour`, `width` points wide.
pub fn plan_stroke(
    painter: &egui::Painter,
    pts: &[Pos2],
    look: PlanLook,
    colour: Color32,
    width: f32,
) {
    let stroke = Stroke::new(width, colour);
    match look.pattern {
        LinePattern::Solid => {
            painter.add(super::lines::line(pts.to_vec(), false, stroke));
        }
        LinePattern::Dashed { dash, gap } => {
            painter.extend(egui::Shape::dashed_line(pts, stroke, dash, gap));
        }
        LinePattern::Dotted { spacing, radius } => {
            painter.extend(egui::Shape::dotted_line(pts, colour, spacing, radius));
        }
    }
}

/// The plan of the current input, or why there is none.
pub type Plan = Result<Arc<JobResult>, CommandError>;

/// How long a frame waits for a plan it just asked for. Small jobs land in
/// the same frame; a big one is taken in a later frame.
pub const PLAN_WAIT: std::time::Duration = std::time::Duration::from_millis(50);

/// The note on the canvas and in the Plan panel while a plan is built.
pub const PLANNING: &str = "Planning...";

/// The hover card of the note and of a value that waits for the plan.
pub const PLANNING_CARD: &str = "FlatCraft is working out the cut for your latest change. Everything else in the window keeps working meanwhile.\nIt plans the order, the knife moves and the weeding. The faded lines are the plan before it.";

/// Why Send is dimmed while the plan is built.
pub const PLANNING_SEND: &str =
    "Wait a moment: FlatCraft is still planning the cut for your latest change.";

/// The error card of a plan whose build crashed.
pub const PLAN_CRASHED: &str = "FlatCraft hit an internal error while it planned this cut, so there is nothing to send. Change something to plan it again; if it keeps happening, restart FlatCraft and tell me on GitHub.";

/// Builds a plan; tests replace it with a slow one.
pub type PlanBuilder = Arc<dyn Fn(&JobInput) -> Result<JobResult, BuildFailure> + Send + Sync>;

/// What a plan worker gives back: its document, revision and input (with
/// the cut geometry it built), and the plan.
type Built = (u64, u64, JobInput, Result<JobResult, BuildFailure>);

/// The worker that builds plans, one at a time. A copy starts idle.
struct PlanWorker {
    builder: PlanBuilder,
    /// The plan being built: its document and input, and where its result
    /// arrives.
    running: Option<((u64, JobInput), std::sync::mpsc::Receiver<Built>)>,
    /// The newest input asked for while another one was built.
    queued: Option<(u64, u64, JobInput)>,
    /// How many plans were built, for tests.
    built: usize,
}

impl Default for PlanWorker {
    fn default() -> Self {
        Self {
            builder: Arc::new(build_classified),
            running: None,
            queued: None,
            built: 0,
        }
    }
}

impl Clone for PlanWorker {
    fn clone(&self) -> Self {
        Self {
            builder: self.builder.clone(),
            ..Self::default()
        }
    }
}

impl std::fmt::Debug for PlanWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlanWorker")
            .field("running", &self.running.is_some())
            .field("queued", &self.queued.is_some())
            .finish_non_exhaustive()
    }
}

/// The document, its revision, the profiles' revision, the materials
/// revision (`Session::materials_revision`: a new setting changes the
/// speed), the default distance on a roll ([`Snapshot::roll_gap`]) and
/// where the job goes ([`Snapshot::goes`]) the times of the steps are
/// worked out for.
pub type EstimateKey = (u64, u64, u64, u64, u64, Goes);

/// What the place of a cut is worked out from: the document, its revision
/// (the mirror answer is in it), the profiles' revision, the materials
/// revision (which materials are cut from the back), the default distance
/// on a roll ([`Snapshot::roll_gap`]) and where the job goes
/// ([`Snapshot::goes`]: the blades of the machine say how much room it needs).
pub type PlaceKey = (u64, u64, u64, u64, u64, Goes);

/// What the Plan panel's "what differs from the last good cut" was worked
/// out from: the document, its revision, the profiles' revision, the
/// materials' revision (which holds the cut log's), the active step, the
/// preset a send plans with, the machine and the default material (a step
/// whose material is gone cuts with it).
pub type RecallKey = (
    u64,
    u64,
    u64,
    u64,
    u32,
    Option<String>,
    Option<flatcraft_engine::machines::Machine>,
    String,
);

/// The input of every step of one document state, in cut order, for the
/// time of each step ([`Estimates`]).
#[derive(Debug, Clone)]
pub struct StepInputs {
    pub key: EstimateKey,
    pub inputs: Vec<(u32, Result<JobInput, CommandError>)>,
}

/// The time of one step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StepTime {
    /// It is worked out.
    Working,
    /// The step has nothing to cut.
    Nothing,
    /// Its plan cannot be built. `issues` when the build named reasons a
    /// person can fix (objects outside the cutting area, say); without
    /// them on an export machine the plan stops only because that
    /// machine has no plotter commands.
    Failed { issues: bool },
    /// Its estimated time in seconds.
    Seconds(f64),
}

impl StepTime {
    /// The time of a build's result.
    fn of(built: &Result<JobResult, BuildFailure>) -> Self {
        match built {
            Ok(r) => Self::Seconds(flatcraft_engine::jobs::freeze::estimate(r)),
            Err(f) if f.nothing_to_cut => Self::Nothing,
            Err(f) => Self::Failed {
                issues: !f.issues.is_empty(),
            },
        }
    }

    /// True when the step stops a send of the job: its plan failed, other
    /// than only for an export machine (`export`).
    pub fn blocks(self, export: bool) -> bool {
        match self {
            Self::Failed { issues } => issues || !export,
            _ => false,
        }
    }
}

/// The time and plan of one step, and the input they belong to.
#[derive(Debug, Clone)]
struct StepEstimate {
    id: u32,
    /// `None` when the step's input could not be made.
    input: Option<JobInput>,
    time: StepTime,
    plan: Option<Arc<JobResult>>,
}

/// The step a worker plans, and where its result arrives.
type EstimateRun = (
    u32,
    JobInput,
    std::sync::mpsc::Receiver<Result<JobResult, BuildFailure>>,
);

/// The estimated time of each step of a document of several steps, and
/// the plans of the steps other than the active one, drawn under the
/// active step's in the preview. Each step is planned as a send cuts it
/// (`JobInput::for_step`), and its time is the one a job freezes
/// (`flatcraft_engine::jobs::freeze::estimate`). One worker plans one
/// step at a time, the steps the newest document state asks for; a step
/// whose input did not change keeps its time. The active step is never
/// planned here: its time comes from the Prepare workspace's own plan. A
/// document of one step has none: its plan is the job.
#[derive(Default)]
pub struct Estimates {
    key: Option<EstimateKey>,
    steps: Vec<StepEstimate>,
    /// The step the Prepare workspace plans itself.
    active: u32,
    running: Option<EstimateRun>,
    /// How many steps were planned here, for tests.
    built: usize,
}

impl Clone for Estimates {
    /// A copy keeps the times and starts idle.
    fn clone(&self) -> Self {
        Self {
            key: self.key.clone(),
            steps: self.steps.clone(),
            active: self.active,
            running: None,
            built: self.built,
        }
    }
}

impl std::fmt::Debug for Estimates {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Estimates")
            .field("key", &self.key)
            .field("steps", &self.steps)
            .field("running", &self.running.as_ref().map(|r| r.0))
            .finish()
    }
}

impl Estimates {
    /// The document state the times belong to (or are worked out for).
    pub fn key(&self) -> Option<&EstimateKey> {
        self.key.as_ref()
    }

    /// True while the time of a step other than the active one is still
    /// worked out (the active step's comes with the Prepare workspace's plan).
    pub fn busy(&self) -> bool {
        self.running.is_some()
            || self
                .steps
                .iter()
                .any(|e| e.id != self.active && e.time == StepTime::Working)
    }

    /// How many steps were planned for their time, for tests.
    pub fn built(&self) -> usize {
        self.built
    }

    /// The time of each step of the document state `key`, in cut order,
    /// `None` when they belong to another state.
    pub fn of(&self, key: &EstimateKey) -> Option<Vec<(u32, StepTime)>> {
        (self.key.as_ref() == Some(key))
            .then(|| self.steps.iter().map(|e| (e.id, e.time)).collect())
    }

    /// The plans of the steps of the document state `key` other than
    /// `active`, in cut order, as far as they are built.
    pub fn other_plans(&self, key: &EstimateKey, active: u32) -> Vec<&Arc<JobResult>> {
        if self.key.as_ref() != Some(key) {
            return Vec::new();
        }
        self.steps
            .iter()
            .filter(|e| e.id != active)
            .filter_map(|e| e.plan.as_ref())
            .collect()
    }

    /// Takes the inputs of a new document state: a step whose input is
    /// the same as before keeps its time and plan, the others are worked
    /// out again.
    fn ask(&mut self, inputs: StepInputs) {
        self.key = Some(inputs.key);
        let old = std::mem::take(&mut self.steps);
        self.steps = inputs
            .inputs
            .into_iter()
            .map(|(id, input)| {
                let input = input.ok();
                let kept = old
                    .iter()
                    .find(|e| e.id == id && e.input == input && e.time != StepTime::Working);
                match (kept, input) {
                    (Some(e), _) => e.clone(),
                    (None, None) => StepEstimate {
                        id,
                        input: None,
                        time: StepTime::Failed { issues: false },
                        plan: None,
                    },
                    (None, Some(input)) => StepEstimate {
                        id,
                        input: Some(input),
                        time: StepTime::Working,
                        plan: None,
                    },
                }
            })
            .collect();
    }

    /// Takes the time of the active step from the Prepare workspace's plan of
    /// `input`, when that is the step's input now (`nothing` and `issues`
    /// as the plan's [`BuildFailure`] said).
    fn take_active(&mut self, input: &JobInput, plan: &Plan, nothing: bool, issues: bool) {
        let active = self.active;
        let Some(e) = self
            .steps
            .iter_mut()
            .find(|e| e.id == active && e.input.as_ref() == Some(input))
        else {
            return;
        };
        if e.time != StepTime::Working {
            return;
        }
        match plan {
            Ok(r) => {
                e.time = StepTime::Seconds(flatcraft_engine::jobs::freeze::estimate(r));
                e.plan = Some(r.clone());
            }
            Err(_) if nothing => e.time = StepTime::Nothing,
            Err(_) => e.time = StepTime::Failed { issues },
        }
    }

    /// Takes the step the worker finished, and starts the next step that
    /// waits (never the active one) when the worker is free.
    fn pump(&mut self, ctx: &egui::Context, builder: &PlanBuilder) {
        if let Some((id, input, rx)) = &self.running {
            let done = match rx.try_recv() {
                Ok(built) => Some(Some(built)),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                // The build panicked: the step has no time.
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(None),
            };
            let Some(built) = done else {
                return;
            };
            self.built += 1;
            // A result for an input no step asks for any more is dropped.
            if let Some(e) = self
                .steps
                .iter_mut()
                .find(|e| e.id == *id && e.input.as_ref() == Some(input))
            {
                e.time = built
                    .as_ref()
                    .map_or(StepTime::Failed { issues: false }, StepTime::of);
                e.plan = built.and_then(Result::ok).map(Arc::new);
            }
            self.running = None;
        }
        let active = self.active;
        let Some(next) = self
            .steps
            .iter()
            .find(|e| e.id != active && e.time == StepTime::Working)
        else {
            return;
        };
        let (id, Some(input)) = (next.id, next.input.clone()) else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let builder = builder.clone();
        let repaint = ctx.clone();
        let work = input.clone();
        let spawned = std::thread::Builder::new()
            .name("flatcraft-estimates".into())
            .spawn(move || {
                let built = builder(&work);
                let _ = tx.send(built);
                repaint.request_repaint();
            });
        match spawned {
            Ok(_) => self.running = Some((id, input, rx)),
            Err(_) => {
                eprintln!("flatcraft: cannot start the estimate worker");
                for e in &mut self.steps {
                    if e.time == StepTime::Working {
                        e.time = StepTime::Failed { issues: false };
                    }
                }
            }
        }
    }
}

/// What the Prepare canvas shows of the planned cut (the Prepare bar's Show
/// group). Session state, not preferences; the grid is Layout's
/// `show_grid`, shared by both workspaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CutShow {
    /// The order numbers, start dots and direction arrows.
    pub order: bool,
    /// The dotted travel moves between cuts.
    pub travel: bool,
    /// The weed box and weed lines.
    pub weed: bool,
    /// Kept material and waste.
    pub kept: bool,
}

impl Default for CutShow {
    fn default() -> Self {
        Self {
            order: true,
            travel: true,
            weed: true,
            kept: true,
        }
    }
}

/// Everything Prepare remembers between frames.
#[derive(Debug, Clone)]
pub struct CutState {
    /// What the canvas shows of the plan.
    pub show: CutShow,
    /// The simulation view is open: the canvas, the playback bar and the
    /// panel show the simulation of the job (`simulate`).
    pub sim_view: bool,
    /// The document the simulation view was opened for.
    sim_doc: Option<u64>,
    /// Something had the keys at the end of the last frame: a text field,
    /// a combo box, a footer list. Escape closes that first, never the
    /// simulation view in the same press.
    pub keys_taken: bool,
    pub view: CanvasView,
    pub fit_pending: bool,
    /// The document the view was fitted for.
    pub view_doc: Option<u64>,
    /// The move and the length of the roll the view was fitted for.
    view_start: Option<(kurbo::Vec2, f64)>,
    /// The end of the roll where the cut began then.
    view_edge: Option<flatcraft_engine::start::Edge>,
    /// The band at the start of the roll is held.
    pub start_drag: Option<StartDrag>,
    /// The document and revision in which a drag set the distance: with the
    /// next one the job stays where it is on the screen.
    hold_job: Option<(u64, u64)>,
    /// The view as it was fitted, and whether the folded panel's Send stood
    /// over the end of the canvas where the job starts.
    view_fitted: Option<(CanvasView, bool)>,
    /// The canvas area of the last frame, in points.
    pub canvas_rect: Rect,
    /// Whether the canvas hatches what the plotter cannot get to.
    hatched: bool,
    /// The compact Send block on the canvas in this frame, if it shows:
    /// the notices stay off it.
    pub compact_send_rect: Option<Rect>,
    pub timeline: Timeline,
    /// The document and input the plan was built from.
    plan_key: Option<(u64, JobInput)>,
    /// The plan of the current input: `None` while it is built.
    pub plan: Option<Plan>,
    /// The plan before, while the plan of a newer input is built: its
    /// cuts are drawn faded and the panel keeps its hint cards, so
    /// nothing jumps. Nothing counts from it.
    pub previous: Option<Plan>,
    /// The document and input of the newest request.
    wanted: Option<(u64, JobInput)>,
    worker: PlanWorker,
    /// The plan failed because no visible object has cut paths.
    pub nothing_to_cut: bool,
    /// Why the plan failed, with fixes (`BuildFailure::issues`); empty
    /// when it worked or failed for another reason.
    pub issues: Vec<flatcraft_engine::report::Issue>,
    /// The active plotter's transport.
    pub transport: Option<TransportSpec>,
    pub labels: LabelCache,
    /// The kept and waste overlay of the plan, for Prepare and Layout.
    pub kept: super::kept::KeptCache,
    /// The meshes of the material colour fills on the Prepare canvas.
    pub fills: canvas::FillMeshes,
    /// The simulation view: the simulation, its timeline and the
    /// strategy comparison.
    pub sim: super::simulate::SimState,
    /// The document and the time of the last Send click that went to
    /// the engine: Send rests for [`SEND_REST`] after it, so a double
    /// click sends once.
    pub sent_at: Option<(u64, std::time::Instant)>,
    /// The job of the last send from this window, per document: once it
    /// ended, the Plan panel offers to rate it ([`rate_offer`]) until it is
    /// rated or the next send replaces it.
    pub last_job: HashMap<u64, flatcraft_engine::jobs::JobId>,
    /// The machine choice of the last snapshot and what it was made from
    /// (`cut_bar::ChoiceKey`): made again only when that changed.
    pub machine_cache: Option<(
        super::cut_bar::ChoiceKey,
        Arc<super::cut_bar::MachineChoice>,
    )>,
    /// How the last snapshot's cut lies and what it was worked out from:
    /// worked out again only when that changed.
    pub place_cache: Option<(PlaceKey, flatcraft_engine::start::CutPlace)>,
    /// The Plan panel's recall of the last snapshot and what it was worked
    /// out from: worked out again only when that changed, never by reading
    /// the cut log every frame.
    pub recall_cache: Option<(RecallKey, Vec<flatcraft_engine::recall::StepRecall>)>,
    /// Cut the test's one-off send, left for the next frame of the Prepare
    /// workspace: the document and the objects to cut. It fires once, with
    /// Send selected only's own gate, for its own document only
    /// (`take_pending_selected`).
    pub pending_selected: Option<(u64, Vec<u64>)>,
    /// The time of each step of a document of several steps.
    pub estimates: Estimates,
    /// The document whose Cut the test fired its one-off send in this
    /// frame (`take_pending_selected`): the send names Cut the test as
    /// the way back when the save area holds it ([`CHECK_SAVE_FIRST_TEST`]).
    pub test_send: Option<u64>,
    /// The document whose save before a send to a file machine runs
    /// (`FlatCraftApp::send`): Send waits for it ([`SAVING_FIRST`]).
    pub saving: Option<u64>,
    /// The window's one save worker is busy (copied every frame before
    /// the workspace draws): an area that would save waits ([`SAVE_BUSY`]).
    pub save_busy: bool,
    /// A "Save as file..." is being made or written, as this frame has it.
    pub file_busy: bool,
    /// "Offer to save before sending" (copied every frame before the
    /// workspace draws): the area shows, and holds Send back, only then.
    pub offer_on: bool,
    /// The save area above Send per document, with the case it was built
    /// for: `None` no file, `Some` changes to that file.
    offers: HashMap<u64, (Option<PathBuf>, OfferState)>,
    /// The passes the area of a document was drawn in, without a gap: the
    /// first and the last.
    offer_drawn: HashMap<u64, (u64, u64)>,
    /// The height the area took in the last pass: the room kept for it
    /// above Send.
    offer_h: f32,
}

/// The case of the save area above Send for a document with the file
/// `project` (`dirty`: unsaved changes), sent with the preset
/// `cut_plotter`, with "Offer to save" `on`: `None` when no area shows,
/// `Some(None)` for a design without a file, `Some(Some(file))` for
/// changes to `file`. Only a file or export machine gets it, never the
/// Simulator (which `machines::kind` counts as a file kind).
pub fn offer_case(
    cut_plotter: Option<&flatcraft_device::profile::PlotterProfile>,
    project: Option<&std::path::Path>,
    dirty: bool,
    on: bool,
) -> Option<Option<PathBuf>> {
    use flatcraft_engine::machines::{self, MachineKind};
    let p = cut_plotter?;
    let file_kind = matches!(machines::kind(p), MachineKind::File | MachineKind::Export)
        && !matches!(p.transport, TransportSpec::Simulator);
    if !on || !file_kind {
        return None;
    }
    match project {
        None => Some(None),
        Some(file) if dirty => Some(Some(file.to_path_buf())),
        Some(_) => None,
    }
}

/// True when Send of `snap` gets the save area: "Offer to save" is on
/// (`offer_save`), Send goes to a file or export machine (not the
/// Simulator), and the design has no file or unsaved changes. Never for an
/// empty document: there is nothing to send, so nothing to save first.
pub fn file_offer_applies(snap: &Snapshot, offer_save: bool) -> bool {
    !snap.objects.is_empty()
        && offer_case(
            snap.cut_plotter.as_ref(),
            snap.project.as_deref(),
            snap.dirty,
            offer_save,
        )
        .is_some()
}

impl CutState {
    /// The area of `doc_id`: kept while the document stays in the same
    /// case (no file, or changes to the same file), built fresh when the
    /// case changes; `None` when no area shows. The caller checks
    /// [`file_offer_applies`] first.
    pub fn offer(
        &mut self,
        snap: &Snapshot,
        build: impl FnOnce() -> OfferState,
    ) -> Option<&mut OfferState> {
        let Some(case) = offer_case(
            snap.cut_plotter.as_ref(),
            snap.project.as_deref(),
            snap.dirty,
            true,
        ) else {
            self.offers.remove(&snap.doc_id);
            self.offer_drawn.remove(&snap.doc_id);
            return None;
        };
        let kept = self
            .offers
            .get(&snap.doc_id)
            .is_some_and(|(c, _)| *c == case);
        if !kept {
            // A new area: it counts as seen only once drawn again.
            self.offer_drawn.remove(&snap.doc_id);
            self.offers.insert(snap.doc_id, (case, build()));
        }
        self.offers.get_mut(&snap.doc_id).map(|(_, o)| o)
    }

    /// True when the area of `doc_id` was drawn in this pass or the one
    /// before, and already in a pass before this one: a send that fires
    /// in the very pass the area first shows (Cut the test, on the first
    /// frame of Prepare) never saves with picks nobody saw.
    pub fn offer_seen(&self, doc_id: u64, pass: u64) -> bool {
        self.offer_drawn
            .get(&doc_id)
            .is_some_and(|&(first, last)| first < pass && last + 1 >= pass)
    }

    /// Notes that the area of `doc_id` was drawn in `pass`.
    fn offer_drawn_in(&mut self, doc_id: u64, pass: u64) {
        let e = self.offer_drawn.entry(doc_id).or_insert((pass, pass));
        if e.1 + 1 < pass {
            e.0 = pass;
        }
        e.1 = pass;
    }

    /// The area of `doc_id` kept for `case` ([`offer_case`]), if any.
    pub fn offer_in(&mut self, doc_id: u64, case: &Option<PathBuf>) -> Option<&mut OfferState> {
        self.offers
            .get_mut(&doc_id)
            .filter(|(c, _)| c == case)
            .map(|(_, o)| o)
    }

    /// Every kept save area with its document.
    pub(crate) fn offers_mut(&mut self) -> impl Iterator<Item = (u64, &mut OfferState)> {
        self.offers.iter_mut().map(|(d, (_, o))| (*d, o))
    }

    /// The save area of `doc_id`, if one is kept.
    pub fn offer_of(&mut self, doc_id: u64) -> Option<&mut OfferState> {
        self.offers.get_mut(&doc_id).map(|(_, o)| o)
    }

    /// The area that holds Send of `snap` now: the kept one, while the
    /// area applies and the design is still in its case. An area that
    /// went away (saved by hand, the offer turned off, another machine)
    /// holds nothing back, also while the panel is folded.
    fn offer_now(&self, snap: &Snapshot) -> Option<&OfferState> {
        if !file_offer_applies(snap, self.offer_on) {
            return None;
        }
        let case = offer_case(
            snap.cut_plotter.as_ref(),
            snap.project.as_deref(),
            snap.dirty,
            self.offer_on,
        )?;
        self.offers
            .get(&snap.doc_id)
            .filter(|(c, _)| *c == case)
            .map(|(_, o)| o)
    }

    /// Drops the areas of documents that are no longer open.
    pub fn keep_offers(&mut self, open: &[u64]) {
        self.offers.retain(|d, _| open.contains(d));
        self.offer_drawn.retain(|d, _| open.contains(d));
        if self.saving.is_some_and(|d| !open.contains(&d)) {
            self.saving = None;
        }
    }
}

impl Default for CutState {
    fn default() -> Self {
        Self {
            show: CutShow::default(),
            sim_view: false,
            sim_doc: None,
            keys_taken: false,
            view: CanvasView::default(),
            fit_pending: true,
            view_doc: None,
            view_start: None,
            view_edge: None,
            start_drag: None,
            hold_job: None,
            view_fitted: None,
            canvas_rect: Rect::NOTHING,
            hatched: false,
            compact_send_rect: None,
            timeline: Timeline::default(),
            plan_key: None,
            plan: None,
            previous: None,
            wanted: None,
            worker: PlanWorker::default(),
            nothing_to_cut: false,
            issues: Vec::new(),
            transport: None,
            labels: LabelCache::default(),
            kept: super::kept::KeptCache::default(),
            fills: Default::default(),
            sim: super::simulate::SimState::default(),
            sent_at: None,
            last_job: HashMap::new(),
            machine_cache: None,
            place_cache: None,
            recall_cache: None,
            pending_selected: None,
            estimates: Estimates::default(),
            test_send: None,
            saving: None,
            save_busy: false,
            file_busy: false,
            offer_on: false,
            offers: HashMap::new(),
            offer_drawn: HashMap::new(),
            offer_h: 0.0,
        }
    }
}

impl CutState {
    /// Builds the plan of `f` instead of the engine's build (tests).
    pub fn set_builder(
        &mut self,
        f: impl Fn(&JobInput) -> Result<JobResult, BuildFailure> + Send + Sync + 'static,
    ) {
        self.worker.builder = Arc::new(f);
    }

    /// Keeps the simulation view open only in Prepare (`in_cut`) and for the
    /// document it was opened for; the first frame it shows takes the
    /// active document `doc` as its own. A Simulator job plays in Jobs
    /// (`app.ui.jobs.sim`), never here.
    pub fn keep_sim_view(&mut self, in_cut: bool, doc: Option<u64>) {
        if !in_cut || doc.is_none() {
            self.sim_view = false;
        }
        if self.sim_view {
            match self.sim_doc {
                None => self.sim_doc = doc,
                Some(d) if Some(d) != doc => self.sim_view = false,
                Some(_) => {}
            }
        }
        if !self.sim_view {
            self.sim_doc = None;
        }
    }

    /// The keys of the Prepare workspace, before it is drawn (and never under
    /// a dialog): Escape leaves the simulation view, unless a text field,
    /// a combo box or a footer list had the keys in the last frame (egui
    /// and the list close themselves on that Escape).
    pub fn keys(&mut self, ctx: &egui::Context) {
        if !self.sim_view
            || self.start_drag.is_some()
            || self.keys_taken
            || ctx.egui_wants_keyboard_input()
            || egui::Popup::is_any_open(ctx)
        {
            return;
        }
        if super::help::cut_pressed(ctx, super::help::CutKey::BackToJob) {
            self.sim_view = false;
        }
    }

    /// Remembers at the end of a Prepare frame whether something has the keys
    /// (see [`Self::keys`]).
    pub fn note_keys(&mut self, ctx: &egui::Context) {
        self.keys_taken = ctx.egui_wants_keyboard_input()
            || egui::Popup::is_any_open(ctx)
            || super::cut_bar::list_open(ctx);
    }

    /// True while a plan is built or waits to be built.
    pub fn planning(&self) -> bool {
        self.worker.running.is_some() || self.worker.queued.is_some()
    }

    /// True while the time of the steps is worked out.
    pub fn estimating(&self) -> bool {
        self.estimates.busy()
    }

    /// How many plans were built, for tests.
    pub fn plans_built(&self) -> usize {
        self.worker.built
    }

    /// Asks for the plan of the snapshot's job input when it changed, and
    /// takes a plan the worker finished. Call it without the session lock.
    /// Returns the input of a plan that landed in this frame, with its
    /// document and revision, so the caller can offer its cut geometry
    /// to the document's cache.
    pub fn update(&mut self, ctx: &egui::Context, snap: &Snapshot) -> Option<(u64, u64, JobInput)> {
        self.update_until(ctx, snap, std::time::Instant::now() + PLAN_WAIT)
    }

    /// [`Self::update`] that waits for a plan it starts at most until
    /// `deadline`: the frame's one wait budget, shared with the window's
    /// long commands, so a frame never waits more than [`PLAN_WAIT`] in
    /// all.
    pub fn update_until(
        &mut self,
        ctx: &egui::Context,
        snap: &Snapshot,
        deadline: std::time::Instant,
    ) -> Option<(u64, u64, JobInput)> {
        self.transport = snap.plotter.as_ref().map(|p| p.transport.clone());
        self.estimates.active = snap.active_step.0;
        if let Some(inputs) = &snap.step_inputs {
            self.estimates.ask(inputs.clone());
        }
        match &snap.step_input {
            None => {}
            Some(Ok(input)) => {
                let current = |k: &Option<(u64, JobInput)>| {
                    k.as_ref()
                        .is_some_and(|(d, i)| *d == snap.doc_id && i == input)
                };
                if !current(&self.plan_key) && !current(&self.wanted) {
                    self.wanted = Some((snap.doc_id, input.clone()));
                    // Nothing counts from the plan of an older input.
                    if let Some(plan) = self.plan.take() {
                        self.previous = Some(plan);
                    }
                    // The timeline counts the plan of this input only.
                    self.timeline.reset(0);
                    self.plan_key = None;
                    self.worker.queued = Some((snap.doc_id, snap.doc_rev, input.clone()));
                } else if current(&self.plan_key) {
                    // Back to the input of the plan shown: nothing to wait for.
                    self.wanted = None;
                    self.worker.queued = None;
                }
            }
            Some(Err(e)) => {
                if !matches!(&self.plan, Some(Err(old)) if old == e) {
                    self.timeline.reset(0);
                }
                self.nothing_to_cut = false;
                self.issues.clear();
                self.plan = Some(Err(e.clone()));
                self.plan_key = None;
                self.wanted = None;
                self.previous = None;
                self.worker.queued = None;
            }
        }
        let landed = self.pump(ctx, deadline);
        // The active step's time is the one of the plan shown.
        if let (Some((doc, input)), Some(plan)) = (&self.plan_key, &self.plan)
            && *doc == snap.doc_id
        {
            self.estimates
                .take_active(input, plan, self.nothing_to_cut, !self.issues.is_empty());
        }
        self.estimates.pump(ctx, &self.worker.builder);
        landed
    }

    /// Takes a plan the worker finished (and starts a queued one) without
    /// a snapshot and without waiting: for frames that show no document
    /// (Home), so a plan never stays running there.
    pub fn poll(&mut self, ctx: &egui::Context) -> Option<(u64, u64, JobInput)> {
        self.estimates.pump(ctx, &self.worker.builder);
        self.pump(ctx, std::time::Instant::now())
    }

    /// Starts the queued plan when the worker is free, and takes a plan it
    /// finished: waits until `deadline` for one it just started.
    fn pump(
        &mut self,
        ctx: &egui::Context,
        deadline: std::time::Instant,
    ) -> Option<(u64, u64, JobInput)> {
        let mut landed = None;
        loop {
            let mut started = false;
            if self.worker.running.is_none() {
                let Some((doc, rev, input)) = self.worker.queued.take() else {
                    return landed;
                };
                let (tx, rx) = std::sync::mpsc::channel();
                let builder = self.worker.builder.clone();
                let repaint = ctx.clone();
                let key = (doc, input.clone());
                let spawned = std::thread::Builder::new()
                    .name("flatcraft-plan".into())
                    .spawn(move || {
                        let built = builder(&input);
                        let _ = tx.send((doc, rev, input, built));
                        repaint.request_repaint();
                    });
                if spawned.is_err() {
                    eprintln!("flatcraft: cannot start the plan worker");
                    return landed;
                }
                self.worker.running = Some((key, rx));
                started = true;
            }
            let Some((_, rx)) = self.worker.running.as_ref() else {
                return landed;
            };
            let got = if started {
                rx.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                    .ok()
            } else {
                match rx.try_recv() {
                    Ok(b) => Some(b),
                    Err(std::sync::mpsc::TryRecvError::Empty) => None,
                    // The worker died (the build panicked): the plan of
                    // that input fails with an error card, once. Asking
                    // again would panic again on every frame.
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        let Some(((doc, input), _)) = self.worker.running.take() else {
                            return landed;
                        };
                        if self
                            .wanted
                            .as_ref()
                            .is_some_and(|(d, i)| *d == doc && *i == input)
                        {
                            let failed =
                                flatcraft_engine::CommandError::Failed(PLAN_CRASHED.into());
                            self.take(doc, input, Err(BuildFailure::from(failed)));
                        }
                        return landed;
                    }
                }
            };
            let Some((doc, rev, input, built)) = got else {
                return landed;
            };
            self.worker.running = None;
            self.worker.built += 1;
            let wanted = self
                .wanted
                .as_ref()
                .is_some_and(|(d, i)| *d == doc && *i == input);
            if wanted {
                if self
                    .worker
                    .queued
                    .as_ref()
                    .is_some_and(|(d, _, i)| *d == doc && *i == input)
                {
                    self.worker.queued = None;
                }
                self.take(doc, input.clone(), built);
                landed = Some((doc, rev, input));
            }
            // A plan of an older input is dropped; the newest one is next.
        }
    }

    /// Makes `built` the plan of the current input.
    fn take(&mut self, doc: u64, input: JobInput, built: Result<JobResult, BuildFailure>) {
        self.nothing_to_cut = built.as_ref().err().is_some_and(|f| f.nothing_to_cut);
        self.issues = built
            .as_ref()
            .err()
            .map(|f| f.issues.clone())
            .unwrap_or_default();
        let plan = built.map_err(|f| f.error).map(Arc::new);
        let total = plan.as_ref().map_or(0, |r| r.plan.toolpaths.len());
        self.timeline.reset(total);
        self.timeline.uncounted = plan.as_ref().map_or(0, |r| {
            let paths = r.plan.toolpaths.iter();
            paths.filter(|t| !is_numbered(t)).count()
        });
        self.plan = Some(plan);
        self.plan_key = Some((doc, input));
        self.wanted = None;
        self.previous = None;
    }

    /// True when the plan stops only because the machine is an export
    /// machine (its protocol, never the error's text): it writes a file
    /// for other cutting software and has no plotter commands to plan.
    /// A plan that names a real problem (issues, nothing to cut) still
    /// stops the send. Send goes ahead and the job is frozen on the
    /// runner as an export file.
    pub fn export_only(&self, snap: &Snapshot) -> bool {
        let export = snap
            .plotter
            .as_ref()
            .is_some_and(|p| matches!(p.protocol, flatcraft_device::Protocol::Export { .. }));
        export
            && matches!(shown_plan(self), Some(Err(_)))
            && self.issues.is_empty()
            && !self.nothing_to_cut
    }

    /// The job shown for the document `doc_id`, with the input it was
    /// planned from, while its plan worked: what Send sends without
    /// planning again ([`flatcraft_engine::unlocked::queue_window_send`]).
    pub fn planned(&self, doc_id: u64) -> Option<flatcraft_engine::unlocked::Planned> {
        match (&self.plan_key, &self.plan) {
            (Some((d, input)), Some(Ok(job))) if *d == doc_id => Some((input.clone(), job.clone())),
            _ => None,
        }
    }

    /// Why Send rests now for the document `doc_id`: a send of it runs
    /// (`sending`), or one went out less than [`SEND_REST`] ago (until
    /// `now`). `None` when it may send.
    pub fn send_rest(
        &self,
        doc_id: u64,
        sending: bool,
        now: std::time::Instant,
    ) -> Option<&'static str> {
        if sending {
            return Some(SENDING);
        }
        match self.sent_at {
            Some((d, at)) if d == doc_id && now.saturating_duration_since(at) < SEND_REST => {
                Some(SENT_JUST_NOW)
            }
            _ => None,
        }
    }

    /// The built job, if the plan worked.
    pub fn job(&self) -> Option<Arc<JobResult>> {
        match &self.plan {
            Some(Ok(j)) => Some(j.clone()),
            _ => None,
        }
    }

    /// How many toolpaths the canvas draws.
    pub fn visible_toolpaths(&self) -> usize {
        self.job()
            .map_or(0, |j| self.timeline.visible().min(j.plan.toolpaths.len()))
    }
}

/// "<machine> → <dir>" for a file or export machine, or "USB 0b4d:112b".
pub fn transport_text(transport: &TransportSpec, snap: &Snapshot) -> String {
    let name = snap
        .choice
        .machine
        .as_ref()
        .map_or("File Output", |m| m.name.as_str());
    match transport {
        TransportSpec::File { .. } => match &snap.output_dir {
            Some(dir) if !snap.choice.asks => format!("{name} → {}", dir.display()),
            _ => format!("{name} → asks where to save"),
        },
        TransportSpec::Usb { vid, pid } => format!("USB {vid:04x}:{pid:04x}"),
        TransportSpec::Simulator => "Simulator: plays the job, nothing is cut".to_string(),
        TransportSpec::Test => "Test machine: plays the job, nothing is cut".to_string(),
    }
}

/// The Send button's name, after where the job goes: "Send to <machine
/// name>", "Send to Simulator (Silhouette Cameo 2)", for a plotter preset
/// without a machine "Send to Cameo 2" (the model of a USB plotter, else
/// "File Output"), or a plain "Send" while no plotter preset is found.
pub fn send_label(snap: &Snapshot) -> String {
    let simulating = snap
        .plotter
        .as_ref()
        .is_some_and(|p| p.transport == TransportSpec::Simulator);
    if let Some(m) = snap.choice.machine.as_ref().filter(|_| !simulating) {
        return format!("Send to {}", m.name);
    }
    match &snap.plotter {
        Some(p) if matches!(p.transport, TransportSpec::Usb { .. }) => {
            let model = p.model.trim();
            let name = if model.is_empty() { &p.name } else { model };
            format!("Send to {name}")
        }
        Some(p) if p.transport == TransportSpec::Simulator => format!("Send to {}", p.name),
        Some(_) => "Send to File Output".to_string(),
        // No plotter preset: nothing to name.
        None => "Send".to_string(),
    }
}

// ---------------------------------------------------------------- layout

/// Before the Prepare workspace's panels draw: Cut the test's pending send
/// and the Prepare look of selections (see
/// [`super::frame::MainView::before_panels`]).
pub fn before_panels(
    ui: &mut Ui,
    app: &mut FlatCraftApp,
    snap: &Snapshot,
    actions: &mut Vec<Action>,
) {
    take_pending_selected(app, snap, actions);
    super::theme::cut_selection(ui.visuals_mut());
}

/// The Prepare workspace's main view, after its side panels: the playback bar
/// under the canvas, and the canvas with the planned cut.
pub fn main_view(ui: &mut Ui, app: &mut FlatCraftApp, snap: &Snapshot, actions: &mut Vec<Action>) {
    let t = app.tokens;
    // Always there, so the canvas never jumps when a plan lands.
    playback_bar(ui, &mut app.ui.cut, snap, &t);
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(t.bg))
        .show(ui, |ui| {
            let rect = ui.max_rect();
            let roll = app.roll_of(snap);
            cut_canvas(
                ui,
                rect,
                snap,
                (&mut app.ui.cut, &mut app.ui.earlier),
                &t,
                (
                    app.ui.prepare.show_grid,
                    app.ui.prepare.show_material_colours,
                    roll.as_ref(),
                ),
                actions,
            );
            // The main action stays in sight at every window size: with
            // the panel folded to its rail, a compact Send sits in the
            // canvas's corner.
            app.ui.cut.compact_send_rect = None;
            if app.ui.prepare.panels.collapsed(SidePanel::Cut) {
                compact_send(ui, rect, app, snap, actions);
            }
        });
}

/// The start of the notice when Cut the test cannot send its peel test:
/// the reason Send selected only gives follows.
pub const PEEL_ON_MAT: &str = "The peel test is on the mat.";

/// Fires Cut the test's one-off send ([`CutState::pending_selected`]) on
/// this frame of the Prepare workspace, once: with Send selected only's gate
/// open, it is sent like that menu item; otherwise the pattern stays on
/// the mat, selected, and a notice says why. A pending send of another
/// document is dropped.
fn take_pending_selected(app: &mut FlatCraftApp, snap: &Snapshot, actions: &mut Vec<Action>) {
    let Some((doc_id, ids)) = app.ui.cut.pending_selected.take() else {
        return;
    };
    if doc_id != snap.doc_id {
        return;
    }
    match selected_gate(&app.ui.cut, snap) {
        Ok(()) => {
            app.ui.cut.test_send = Some(doc_id);
            actions.push(Action::SendSelected {
                doc_id,
                plotter_id: snap.job.plotter_id.clone(),
                ids,
            });
        }
        Err(why) => app.toast(super::toasts::Toast::warning(format!(
            "{PEEL_ON_MAT} {why}"
        ))),
    }
}

/// The notice when Send went while the save area was not on screen.
pub const CHECK_SAVE_FIRST: &str = "Pick how to save the design above Send, then send again.";
/// [`CHECK_SAVE_FIRST`] for Cut the test: Send would cut the whole design.
pub const CHECK_SAVE_FIRST_TEST: &str =
    "Pick how to save the design above Send, then press Cut the test again.";
/// [`CHECK_SAVE_FIRST`] for Send selected only: Send would cut the whole design.
pub const CHECK_SAVE_FIRST_SELECTED: &str =
    "Pick how to save the design above Send, then press Send selected only again.";
/// The compact Send's text for a reason the save area gives.
pub const COMPACT_SAVE: &str = "Open the Plan panel to pick how to save first.";

/// The name of the compact Send block, for tests and screen readers.
pub const COMPACT_SEND: &str = "Send, compact";

/// The compact Send in the canvas's bottom-right corner while the Plan
/// panel is folded: "Back to the job" in the simulation view, the Send
/// button and its line. As wide as the panel's Send, or half the canvas.
fn compact_send(
    ui: &mut Ui,
    canvas: Rect,
    app: &mut FlatCraftApp,
    snap: &Snapshot,
    actions: &mut Vec<Action>,
) {
    let t = app.tokens;
    let pad = metrics::SPACE_8;
    let w = (metrics::RIGHT_PANEL_W - 2.0 * metrics::PANEL_PAD_X)
        .min(canvas.width() / 2.0)
        .max(metrics::BUTTON_MIN_W);
    let area = Rect::from_min_max(
        egui::pos2(
            canvas.right() - pad - w - 2.0 * metrics::CARD_PAD,
            canvas.top() + pad,
        ),
        canvas.max - Vec2::splat(pad),
    );
    let gate = send_gate(&app.ui.cut, snap);
    let line = match gate {
        Ok(()) => send_hint(snap),
        Err(why) => compact_reason(why).to_string(),
    };
    let mut back = false;
    let shown = ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(area)
            .layout(egui::Layout::bottom_up(egui::Align::Min)),
        |ui| {
            egui::Frame::new()
                .fill(t.panel)
                .stroke(egui::Stroke::new(1.0, t.border))
                .corner_radius(t.radius)
                .inner_margin(egui::Margin::same(metrics::CARD_PAD as i8))
                .show(ui, |ui| {
                    // Laid out from the bottom, like the panel's Send block:
                    // the line, the button, then "Back to the job".
                    ui.set_width(w);
                    ui.spacing_mut().item_spacing.y = metrics::SPACE_4;
                    // A fixed slot, so the button does not jump when the
                    // line wraps differently.
                    send_line(ui, &line, &compact_lines(), w, &t);
                    let gates = SendGates::of(&app.ui.cut, snap, gate);
                    send_button(ui, snap, gates, w, &t, actions);
                    if app.ui.cut.sim_view {
                        let b = ui.add(
                            egui::Button::new(BACK_TO_JOB).min_size(Vec2::new(w, metrics::CONTROL)),
                        );
                        super::groups::card(&b, BACK_TO_JOB, BACK_TO_JOB_CARD, None, false);
                        back = b.clicked();
                    }
                })
                .response
        },
    );
    let r = shown.inner;
    app.ui.cut.compact_send_rect = Some(r.rect);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Group, true, COMPACT_SEND));
    settings::set_name(ui, &r, COMPACT_SEND);
    if back {
        app.ui.cut.sim_view = false;
    }
}

/// The playback bar under the canvas: the toolpath timeline, or the
/// simulation's time while the simulation view is open. In firmware mode
/// the simulation plays the sent path: the cut order, the travel and the
/// knife lifts.
fn playback_bar(ui: &mut Ui, cut: &mut CutState, snap: &Snapshot, t: &Tokens) {
    egui::Panel::bottom("flatcraft-timeline")
        .frame(
            egui::Frame::new()
                .fill(t.panel)
                .inner_margin(metrics::SPACE_8),
        )
        .show(ui, |ui| {
            if cut.sim_view {
                let run = match cut.sim.current(snap) {
                    Some(Ok(c)) => Some(c.run.clone()),
                    _ => None,
                };
                let has = run.is_some() && cut.sim.clock.total_mm > 0.0;
                let sent = run.as_ref().is_some_and(|r| r.result.is_none());
                timeline::show_sim(ui, &mut cut.sim.clock, has, sent, t);
            } else {
                if timeline::show(ui, &mut cut.timeline, snap.objects.is_empty(), t) {
                    cut.sim_view = true;
                }
            }
        });
}

/// The plan's problem as a red hint card, in the words of the refusal.
fn error_card(ui: &mut Ui, e: &CommandError, t: &Tokens) {
    blocks::hint_card_with(
        ui,
        t,
        None,
        Some((super::report::nothing_title(false), PROBLEM_CARD)),
        &person_text(e),
        None,
        true,
        &[],
    );
}

/// The card of the problem's title.
pub const PROBLEM_CARD: &str =
    "Something stops this cut. The text says what, and a button fixes it where FlatCraft can.";

/// The label of the "Show me" button of a hint card.
const SHOW_ME: &str = "Show me";

/// Issues as hint cards, the most serious first: the issue's title, its
/// message, and a button per fix plus "Show me" when it names objects.
/// An issue without a fix says what to do.
pub fn issue_cards(
    ui: &mut Ui,
    issues: &[&flatcraft_engine::report::Issue],
    doc_id: u64,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    for (n, issue) in issues.iter().enumerate() {
        if n > 0 {
            ui.add_space(metrics::SPACE_4);
        }
        let fixes: Vec<_> = issue
            .fixes
            .iter()
            .filter_map(|f| Some((f, super::report::fix_action(doc_id, f)?)))
            .collect();
        let cards: Vec<String> = fixes
            .iter()
            .map(|(f, _)| super::groups::by_sentence(&f.description))
            .collect();
        let mut buttons: Vec<blocks::HintButton> = fixes
            .iter()
            .zip(&cards)
            .map(|((f, _), card)| blocks::HintButton {
                label: &f.label,
                card,
                why: None,
            })
            .collect();
        let show_me = !issue.object_ids.is_empty();
        if show_me {
            buttons.push(blocks::HintButton {
                label: SHOW_ME,
                card: super::report::SHOW_ME_HINT,
                why: None,
            });
        }
        let detail = fixes.is_empty().then_some(issue.hint.as_str());
        let clicked = blocks::tone_card(
            ui,
            t,
            None,
            Some((issue.code.title(), &super::groups::by_sentence(&issue.hint))),
            &issue.message,
            &[],
            detail,
            blocks::Tone::of(issue),
            &buttons,
        );
        match clicked {
            Some(i) if i < fixes.len() => actions.push(fixes[i].1.clone()),
            Some(_) => actions.push(Action::ShowMe {
                doc_id,
                ids: issue.object_ids.clone(),
            }),
            None => {}
        }
    }
}

/// Why the plan failed, as hint cards: a red title line, then every
/// reason with its fixes when the engine classified it, else the refusal.
fn problem(
    ui: &mut Ui,
    st: &CutState,
    e: &CommandError,
    snap: &Snapshot,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    if st.issues.is_empty() {
        error_card(ui, e, t);
    } else {
        reasons(ui, &st.issues, st.nothing_to_cut, snap, t, actions);
    }
}

/// What stops the cut: a red title line and a hint card per reason. Two
/// or more objects outside the cutting area share one red card
/// ([`super::left_out::outside_card`]), where the first of them would be.
fn reasons(
    ui: &mut Ui,
    issues: &[flatcraft_engine::report::Issue],
    nothing_to_cut: bool,
    snap: &Snapshot,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    use flatcraft_engine::report::Code;
    let doc_id = snap.doc_id;
    let title = super::report::nothing_title(nothing_to_cut);
    let lead = if nothing_to_cut {
        "The knife is ready, but nothing is in its way. The cards below say why."
    } else {
        "This is what stops the cut. The cards below say what to do."
    };
    // Only info (an empty document): a quiet line, nothing is wrong.
    let quiet = issues
        .iter()
        .all(|i| i.severity == flatcraft_engine::report::Severity::Info);
    let colour = if quiet { t.text_dim } else { t.danger };
    let r = blocks::status_line(ui, title, colour);
    super::groups::card(&r, title, lead, None, false);
    let list = super::report::by_severity(issues.iter());
    let outside: Vec<_> = list
        .iter()
        .copied()
        .filter(|i| i.code == Code::OutsideArea)
        .collect();
    if outside.len() < 2 {
        issue_cards(ui, &list, doc_id, t, actions);
        return;
    }
    let at = list
        .iter()
        .position(|i| i.code == Code::OutsideArea)
        .unwrap_or(0);
    let rest: Vec<_> = list
        .iter()
        .copied()
        .filter(|i| i.code != Code::OutsideArea)
        .collect();
    let (above, below) = rest.split_at(at.min(rest.len()));
    issue_cards(ui, above, doc_id, t, actions);
    if !above.is_empty() {
        ui.add_space(metrics::SPACE_4);
    }
    let name_of = |id: u64| {
        snap.objects
            .iter()
            .find(|o| o.id == id)
            .map(|o| o.name.clone())
    };
    super::left_out::outside_card(ui, &outside, &name_of, doc_id, t, actions);
    if !below.is_empty() {
        ui.add_space(metrics::SPACE_4);
    }
    ui.push_id("cut-reasons-below", |ui| {
        issue_cards(ui, below, doc_id, t, actions);
    });
}

/// The card of the legend.
pub const LEGEND_CARD: &str =
    "What the lines and areas on the mat mean. Hover a row to learn more.";

/// Details without a plan (nothing to cut yet, or a problem stops it):
/// what will show here, instead of rows of dots.
pub const NO_PLAN: &str =
    "No plan yet. Once there is something to cut, its paths and lengths show up here.";
/// The card of that line.
pub const NO_PLAN_CARD: &str = "Details fills in as soon as the job has something to cut.\nIt lists the plan of the cut: how many paths, how far the knife cuts and how far it travels, and what the lines on the mat mean.";

/// The names of the plan rows, in order.
const PLAN_ROWS: [&str; 4] = ["Paths", "Weed paths", "Cut length", "Travel length"];

/// The cards of the plan rows, in the order of [`PLAN_ROWS`].
const PLAN_ROW_CARDS: [&str; 4] = [
    "How many paths the knife cuts, weed paths included.",
    "The weed box and weed lines in the cut, counted in Paths too.\nThey are dashed blue on the mat and cut after the design. Change them in the Prepare bar's Weeding group.",
    "How far the knife cuts with the blade down.",
    "How far the head moves with the blade up, between cuts.",
];

/// The plan rows of a pen step: it cuts nothing.
const PEN_ROWS: [&str; 4] = ["Paths", "Weed paths", "Drawn length", "Travel length"];

/// The cards of [`PEN_ROWS`].
const PEN_ROW_CARDS: [&str; 4] = [
    "How many paths the pen draws.",
    PLAN_ROW_CARDS[1],
    "How far the pen draws with its tip down.",
    "How far the pen moves up, between lines.",
];

/// Whether the active step draws with a pen.
pub fn draws(snap: &Snapshot) -> bool {
    snap.step().tool == flatcraft_core::document::Tool::Pen
}

/// The names and the cards of the plan rows, for the tool of the active
/// step.
fn plan_texts(snap: &Snapshot) -> [(&'static str, &'static str); 4] {
    let (names, cards) = if draws(snap) {
        (PEN_ROWS, PEN_ROW_CARDS)
    } else {
        (PLAN_ROWS, PLAN_ROW_CARDS)
    };
    std::array::from_fn(|i| (names[i], cards[i]))
}

/// The name of the row of the alignment cut. It shows while FlatCraft steers
/// the blade, with or without such a cut.
pub const WARM_UP: &str = "Warm-up cut";
/// Its card.
pub const WARM_UP_CARD: &str = "A short curved cut in the waste right before the first shape, so the tip of the blade turns the right way first.\nThe waste is the part you throw away. A larger blade offset makes a larger curve; a tight spot gets a short straight cut. It counts in Cut length, but not in Paths.";
/// The value of that row when there is no such cut.
pub const NO_WARM_UP: &str = "no free spot";
/// Its card then.
pub const NO_WARM_UP_CARD: &str = "No free spot for this cut near the first shape. The job is fine, only the first corner may get a tiny tail.\nThe cut turns the tip of the blade in the waste first. To get one, leave space beside the first shape. Hidden or skipped objects and other steps count too: they may be cut already.";
/// The same when only the earlier cuts on the sheet are in the way.
pub const NO_WARM_UP_EARLIER_CARD: &str = "Earlier cuts on the sheet leave no free spot for this cut. The job is fine, only the first corner may get a tiny tail.\nThe cut turns the tip of the blade in the waste before the first shape. To get one, place the design a bit farther away from the earlier cuts.";
/// The same in one line, for the simulation.
pub const NO_WARM_UP_LINE: &str = "No free spot for a warm-up cut.";

/// The row of the alignment cut. `job` is `None` while the plan is built.
fn warm_up_row(ui: &mut Ui, job: Option<&JobResult>, snap: &Snapshot) {
    let Some(job) = job else {
        if let Some(Ok(input)) = &snap.job_input
            && input.steers_a_blade()
        {
            blocks::data_row(ui, WARM_UP, WARM_UP_CARD, "...", Some(PLANNING_CARD));
        }
        return;
    };
    match job.plan.alignment {
        Alignment::NotAsked => {}
        Alignment::NoRoom => {
            blocks::data_row(ui, WARM_UP, no_warm_up_card(job), NO_WARM_UP, None);
        }
        Alignment::Cut => {
            let cut = job
                .plan
                .toolpaths
                .iter()
                .filter(|t| t.kind == ToolpathKind::Alignment);
            let mm: f64 = cut
                .flat_map(|t| t.points.windows(2))
                .map(|w| w[0].distance(w[1]))
                .sum();
            blocks::data_row(ui, WARM_UP, WARM_UP_CARD, &mm_text(mm), None);
        }
    }
}

fn no_warm_up_card(job: &JobResult) -> &'static str {
    match job.earlier_cuts_in_the_way() {
        true => NO_WARM_UP_EARLIER_CARD,
        false => NO_WARM_UP_CARD,
    }
}

/// The simulation's line when there was no room for the alignment cut.
/// Returns whether it showed.
pub(super) fn no_warm_up_line(ui: &mut Ui, job: &JobResult, t: &Tokens) -> bool {
    if job.plan.alignment != Alignment::NoRoom {
        return false;
    }
    let r = blocks::status_line(ui, NO_WARM_UP_LINE, t.text_dim);
    super::groups::card(&r, WARM_UP, no_warm_up_card(job), None, false);
    true
}

/// "3 paths · 601.5 mm".
fn plan_summary(job: &JobResult) -> String {
    let n = job.toolpaths_cut();
    let paths = if n == 1 {
        "1 path".to_string()
    } else {
        format!("{n} paths")
    };
    format!("{paths} · {}", mm_text(job.plan.cut_mm))
}

/// The plan rows: paths, weed paths, cut length and travel length.
/// "Weed paths" always shows; dimmed, with the reason, while weeding is
/// off.
fn plan_rows(ui: &mut Ui, job: &JobResult, snap: &Snapshot) {
    let why = weed_why(snap, job.plan.kept.sheet_kept_besides(|_| false));
    let values = [
        job.toolpaths_cut().to_string(),
        weed_count(job).to_string(),
        mm_text(job.plan.cut_mm),
        mm_text(job.plan.travel_mm),
    ];
    for (i, (name, card)) in plan_texts(snap).into_iter().enumerate() {
        let dim = if i == 1 { why } else { None };
        blocks::data_row(ui, name, card, &values[i], dim);
    }
    warm_up_row(ui, Some(job), snap);
}

/// The plan rows while the plan of the latest change is built: the same
/// rows (so nothing jumps), dimmed with "..." for every number.
fn planning_rows(ui: &mut Ui, snap: &Snapshot) {
    for (name, card) in plan_texts(snap) {
        blocks::data_row(ui, name, card, "...", Some(PLANNING_CARD));
    }
    warm_up_row(ui, None, snap);
}

/// "1 hint", "3 hints", "none".
pub fn hints_summary(n: usize) -> String {
    super::inspector::object::hints_summary(n)
}

/// How many weed paths are cut: the weed part of the job's cut
/// toolpaths, so "Weed paths" and "Paths" count the same way.
pub fn weed_count(job: &JobResult) -> usize {
    job.cut_toolpaths()
        .filter(|t| t.kind == flatcraft_path::ToolpathKind::Weed)
        .count()
}

/// A length for the stats, like "200.5 mm".
pub fn mm_text(mm: f64) -> String {
    format!("{mm:.1} mm")
}

// ---------------------------------------------------------------- panel

/// The id of the Details section.
pub const DETAILS: &str = "cut.details";

/// The card of the Details section.
pub const DETAILS_CARD: &str = "The numbers of the planned cut, what the lines on the mat mean, your project notes, and help when a cut went wrong.";

/// The name of the step picker's row of the step `name`.
pub fn step_pick_label(name: &str) -> String {
    format!("Plan of {name}")
}

/// The name of the step picker's total time row.
pub const TOTAL_TIME: &str = "Total time";

/// The card of a row of the step picker.
pub const STEP_PICK_CARD: &str = "Shows the plan of this step on the mat and in this panel, and makes it the step the Prepare bar changes.\nEach step cuts only its own objects, with its own material and settings. The time is an estimate for this step alone.";

/// The card of the total time row.
pub const TOTAL_TIME_CARD: &str = "About how long the whole job takes on the plotter, without the pauses where you change something.\nIt is every step, one after the other: an estimate from a rough speed model until the plotter is measured.";

/// Why a step has no time: it has nothing to cut.
pub const NOTHING_TIME_CARD: &str =
    "This step has no time: it has nothing to send. Pick it to see why.";

/// Why a step has no time: its plan has a problem.
pub const FAILED_TIME_CARD: &str =
    "Its plan has a problem, so the job cannot go out yet. Pick it: its cards say what to do.";

/// The time of a step whose plan has a problem.
pub const FAILED_TIME: &str = "Problem";

/// The text of a step's time: "45 s", "..." while it is worked out, "-"
/// when it has nothing to cut, [`FAILED_TIME`] when its plan has a
/// problem that stops a send (`export` as in [`StepTime::blocks`]).
pub fn step_time_text(t: StepTime, export: bool) -> String {
    match t {
        StepTime::Working => "...".to_string(),
        t if t.blocks(export) => FAILED_TIME.to_string(),
        StepTime::Nothing | StepTime::Failed { .. } => "-".to_string(),
        StepTime::Seconds(s) => super::simulate::time_text(s),
    }
}

/// True when the snapshot's machine is an export machine.
fn export_machine(snap: &Snapshot) -> bool {
    snap.plotter.as_ref().is_some_and(exports)
}

/// Whether a machine of `profile` writes a file for another app.
pub(super) fn exports(profile: &PlotterProfile) -> bool {
    matches!(profile.protocol, flatcraft_device::Protocol::Export { .. })
}

/// The step picker at the top of the Plan panel of a document of several
/// steps: a row per step in cut order, with the square of its material
/// colour, or the dot of its step colour when it has none, and its estimated
/// time; a click makes that step active, so its plan shows. Under it the
/// time of the whole job.
fn step_picker(ui: &mut Ui, st: &CutState, snap: &Snapshot, t: &Tokens, actions: &mut Vec<Action>) {
    let key = snap.estimate_key();
    let times = st.estimates.of(&key);
    let time_of = |id: u32| -> StepTime {
        times
            .as_ref()
            .and_then(|ts| ts.iter().find(|(i, _)| *i == id))
            .map_or(StepTime::Working, |(_, t)| *t)
    };
    let export = export_machine(snap);
    let font = metrics::body();
    for step in &snap.steps {
        let colour = canvas::step_rgb(t, step.colour, snap.mat_colour);
        let (rect, row) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), metrics::ROW),
            Sense::click(),
        );
        let label = step_pick_label(&step.name);
        row.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::accesskit::Role::Button,
                true,
                step.active,
                label.clone(),
            )
        });
        let step_time = time_of(step.id);
        let time = step_time_text(step_time, export);
        let failed = step_time.blocks(export);
        let mut on_square = false;
        if ui.is_rect_visible(rect) {
            // A step with a square shows no second colour.
            let tint = step.material_colour.map_or(colour, |_| t.text_dim);
            let fill = if step.active {
                tint.gamma_multiply(0.2)
            } else if row.hovered() {
                t.surface
            } else {
                Color32::TRANSPARENT
            };
            let p = ui.painter();
            p.rect_filled(rect, t.radius, fill);
            let dot = egui::pos2(
                rect.left() + metrics::SPACE_8 + metrics::ICON_COMPACT / 2.0,
                rect.center().y,
            );
            // One mark a step: the colour of its sheet, else its line colour.
            if step.material_colour.is_none() {
                p.circle_filled(dot, metrics::ICON_COMPACT / 3.0, colour);
            }
            let right = p.text(
                egui::pos2(rect.right() - metrics::SPACE_8, rect.center().y),
                Align2::RIGHT_CENTER,
                &time,
                font.clone(),
                if failed { t.warn_text } else { t.text_dim },
            );
            let left = dot.x + metrics::ICON_COMPACT / 2.0 + metrics::SPACE_4;
            if let Some(colour) = step.material_colour {
                let size = egui::Vec2::splat(metrics::MARKER_W);
                let square = egui::Rect::from_center_size(dot, size);
                let r = ui.interact(square, row.id.with("sheet"), Sense::hover());
                let s = Swatch::named(colour);
                super::jobs::panel::paint_swatch(ui, t, &s, square, &r);
                on_square = super::jobs::panel::swatch_card(ui, &s, &r);
            }
            blocks::one_line(
                p,
                &step.name,
                font.clone(),
                t.text,
                egui::pos2(left, rect.center().y),
                (right.left() - metrics::SPACE_8 - left).max(0.0),
                egui::Align::Min,
            );
        }
        let row = row.on_hover_cursor(egui::CursorIcon::PointingHand);
        let card = if failed {
            crate::ui::groups::with_note(STEP_PICK_CARD, &format!(" {FAILED_TIME_CARD}"))
        } else if time == "-" {
            crate::ui::groups::with_note(STEP_PICK_CARD, &format!(" {NOTHING_TIME_CARD}"))
        } else {
            STEP_PICK_CARD.to_string()
        };
        if !on_square {
            super::groups::card(&row, &step.name, &card, None, false);
        }
        if row.clicked() && !step.active {
            actions.push(Action::run(
                snap.doc_id,
                "steps.show",
                serde_json::json!({ "id": step.id, "active": true }),
            ));
        }
    }
    ui.add_space(metrics::SPACE_4);
    let all: Vec<StepTime> = snap.steps.iter().map(|s| time_of(s.id)).collect();
    let total = if all.contains(&StepTime::Working) {
        StepTime::Working
    } else if let Some(f) = all.iter().find(|t| t.blocks(export)) {
        *f
    } else {
        let secs = all.iter().filter_map(|t| match t {
            StepTime::Seconds(s) => Some(*s),
            _ => None,
        });
        secs.reduce(|a, b| a + b)
            .map_or(StepTime::Nothing, StepTime::Seconds)
    };
    blocks::labels(ui, &[TOTAL_TIME]);
    blocks::data_row(
        ui,
        TOTAL_TIME,
        TOTAL_TIME_CARD,
        &step_time_text(total, export),
        None,
    );
}

/// The heading of the Plan panel, and of the simulation view in it.
pub const PANEL_TITLE: &str = "Plan";
pub const SIMULATION_TITLE: &str = "Simulation";

/// The button that leaves the simulation view, and its card.
pub const BACK_TO_JOB: &str = "Back to the job";
pub const BACK_TO_JOB_CARD: &str =
    "Leaves the simulation and shows the planned cut again. Esc does the same. Nothing changes.";

/// The quiet quality check's card: its title and hover card, its text,
/// its text while the latest change is checked, and its button.
pub const QUALITY_TITLE: &str = "Quality check";
pub const QUALITY_CARD: &str = "FlatCraft checks with a model of the knife where the blade tip really goes. This card shows only when something looks off.\nA drag knife's tip trails a little behind the head, so a corner can come out short. Nothing is checked when the plotter steers the blade itself. It never stops you: you can still send.";
pub const QUALITY_CHECKING: &str = "Checking your latest change...";
pub const QUALITY_SOMETHING: &str = "The simulation found something worth a look";
pub const SHOW_IN_SIMULATOR: &str = "Show in Simulator";
pub const SHOW_IN_SIMULATOR_CARD: &str = "Opens the simulation of this job right here. Nothing changes and nothing is cut.\nYou see the grade, the worst spots (click one to zoom in) and the cut orders side by side. Back to the job or Esc returns.";

/// The quality card's text for `n` worst spots: "The simulation found 2
/// spots worth a look".
pub fn quality_text(n: usize) -> String {
    match n {
        0 => QUALITY_SOMETHING.to_string(),
        1 => "The simulation found 1 spot worth a look".to_string(),
        n => format!("The simulation found {n} spots worth a look"),
    }
}

/// The quiet quality check's card, when it found something (or checks
/// again after it did). Its text keeps the height of the longest one, so
/// its button stays in place.
fn quality_card(
    ui: &mut Ui,
    st: &CutState,
    snap: &Snapshot,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    use super::simulate::Quality;
    let text = match st.sim.quality(snap) {
        Quality::Quiet => return,
        Quality::Found(n) => quality_text(n),
        Quality::Checking => QUALITY_CHECKING.to_string(),
    };
    let many = quality_text(99);
    let slot = [
        text.as_str(),
        many.as_str(),
        QUALITY_CHECKING,
        QUALITY_SOMETHING,
    ];
    let button = blocks::HintButton {
        label: SHOW_IN_SIMULATOR,
        card: SHOW_IN_SIMULATOR_CARD,
        why: None,
    };
    let clicked = blocks::hint_card_slot(
        ui,
        t,
        None,
        Some((QUALITY_TITLE, QUALITY_CARD)),
        &text,
        &slot,
        None,
        false,
        &[button],
    );
    if clicked == Some(0) {
        actions.push(Action::ShowSimulation);
    }
    ui.add_space(metrics::SPACE_8);
}

/// The card of the simulation view's heading.
pub const SIMULATION_CARD: &str = "Plays the cut with a model of the real knife, so you spot a torn corner before your vinyl does.\nA drag knife's tip trails a little behind the head, so it can cut a corner short or start off the line. Green is on your line, amber close, red off. Compare the cut orders here.";

/// The Plan panel: its heading with the collapse button, the hints and the
/// folded Details in a scroll area, and the Send button with its reason
/// at the bottom. The Send block is laid out first, from the bottom, so
/// nothing that comes and goes above it moves it.
pub(crate) fn cut_panel(
    ui: &mut Ui,
    app: &mut FlatCraftApp,
    snap: &Snapshot,
    actions: &mut Vec<Action>,
) {
    blocks::panel_spacing(ui);
    let st = &app.ui.cut;
    let planning = st.planning() && st.plan.is_none();
    let note = planning.then_some((PLANNING, PLANNING_CARD));
    if rails::header_with_note(ui, SidePanel::Cut, Side::Right, PANEL_TITLE, note) {
        app.ui.prepare.panels.set_collapsed(SidePanel::Cut, true);
    }
    if snap.steps.len() > 1 {
        step_picker(ui, &app.ui.cut, snap, &app.tokens, actions);
        ui.add_space(metrics::SPACE_8);
    }
    // The save area above Send, for a file or export machine: built
    // only when its case changed (`CutState::offer`).
    let applies = file_offer_applies(snap, app.ui.cut.offer_on);
    let untitled = (applies && snap.project.is_none()).then(|| app.ui.untitled_name(snap.doc_id));
    let session = app.session.clone();
    let wall = Arc::clone(&app.wall_clock);
    let build = move || match &snap.project {
        None => {
            let last = super::lock(&session).prefs.last_save_folder.clone();
            OfferState::no_file(untitled.unwrap_or_default(), last)
        }
        Some(file) => OfferState::changes(
            file.clone(),
            super::save_offer::today(wall(), &jiff::tz::TimeZone::system()),
        ),
    };
    let t = app.tokens;
    ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
        send_block(
            ui,
            &mut app.ui.cut,
            snap,
            &t,
            actions,
            applies.then_some(build),
        );
        ui.add_space(metrics::SPACE_8);
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            egui::ScrollArea::vertical()
                .id_salt(("flatcraft-cut-panel", app.ui.cut.sim_view))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    blocks::panel_spacing(ui);
                    if app.ui.cut.sim_view {
                        sim_body(ui, app, snap, actions);
                    } else {
                        cut_body(ui, app, snap, actions);
                    }
                    // Room under the last row, so it scrolls clear of Send.
                    ui.add_space(metrics::SPACE_8);
                });
        });
    });
}

/// Why the plotter-only parts of the Plan panel (the plan's numbers, the
/// order and the simulation) are dimmed for an export machine.
pub const EXPORT_NO_PLAN: &str = "This machine writes a file for other cutting software, so FlatCraft has no plan to show here.\nThat software plans the cut and the knife moves itself.";

/// The title of the card that says what an export machine writes.
pub const EXPORT_TITLE: &str = "Written as a file";

/// What an export machine's Send writes: the format, and one layer per
/// step, named "<n> <step name>".
pub fn export_text(snap: &Snapshot) -> String {
    use flatcraft_device::profile::{ExportFile, Protocol};
    let format = match snap.plotter.as_ref().map(|p| &p.protocol) {
        Some(Protocol::Export {
            format: ExportFile::Dxf,
            ..
        }) => "a DXF file",
        _ => "an SVG file",
    };
    let software = snap
        .plotter
        .as_ref()
        .and_then(|p| super::cut_bar::export_software(&p.vendor))
        .unwrap_or("your cutting software");
    let layers: Vec<String> = snap
        .job
        .steps
        .iter()
        .enumerate()
        .map(|(i, s)| format!("{} {}", i + 1, s.name))
        .collect();
    let layer_word = if layers.len() == 1 { "layer" } else { "layers" };
    format!(
        "Send writes {format} for {software}, with one {layer_word} per step: {}. Open it there to cut.",
        layers.join(", ")
    )
}

/// The title of the mirror question card.
pub const MIRROR_TITLE: &str = "Mirror";
/// The question card's line on an export machine.
pub const MIRROR_EXPORT_NOTE: &str = "This machine writes a file for another app, and the file is written the right way round. Your answer is what to set in that app before you cut.";
/// The card of that title.
pub const MIRROR_TITLE_CARD: &str = "Material cut from the back, like iron-on vinyl, must be cut flipped left to right, so it reads right once ironed on.\nIt lies face down on the mat. The Layout canvas stays the right way round: only the cut is flipped. The Prepare bar's Mirror group changes the answer any time.";

/// The answers to the mirror question, the usual one first: each with its
/// button and what that one's card says.
pub(super) fn mirror_choices() -> [(Mirror, &'static str, &'static str); 3] {
    use super::cut_bar as bar;
    [
        (Mirror::Layout, bar::MIRROR_USUAL, bar::MIRROR_LAYOUT_CARD),
        (
            Mirror::EachGroup,
            bar::MIRROR_EACH_GROUP,
            bar::MIRROR_EACH_GROUP_CARD,
        ),
        (Mirror::Off, bar::MIRROR_OFF, bar::MIRROR_OFF_CARD),
    ]
}

/// The mirror question while it is open: the three choices, the usual one
/// first and marked, each with its card; a pick sets `job.set_mirror` and
/// the preview flips at once. Then the info line when objects mirrored by
/// hand would be mirrored again (it never stops the cut).
fn mirror_cards(ui: &mut Ui, snap: &Snapshot, t: &Tokens, actions: &mut Vec<Action>) {
    use flatcraft_engine::mirror;
    if snap.mirror.asks() {
        let choices = mirror_choices();
        let buttons: Vec<blocks::HintButton> = choices
            .iter()
            .map(|(_, label, card)| blocks::HintButton {
                label,
                card,
                why: None,
            })
            .collect();
        let note = export_machine(snap).then_some(MIRROR_EXPORT_NOTE);
        let title_card = if note.is_some() {
            super::cut_bar::MIRROR_EXPORT_CARD
        } else {
            MIRROR_TITLE_CARD
        };
        if let Some(i) = blocks::hint_card_with(
            ui,
            t,
            None,
            Some((MIRROR_TITLE, title_card)),
            mirror::QUESTION,
            note,
            false,
            &buttons,
        ) {
            actions.push(super::cut_bar::set_mirror(snap, choices[i].0));
        }
        ui.add_space(metrics::SPACE_8);
    }
    if snap.mirrored_twice > 0 {
        blocks::tone_card(
            ui,
            t,
            None,
            Some((MIRROR_TITLE, MIRROR_TITLE_CARD)),
            &mirror::twice_line(snap.mirrored_twice),
            &[],
            None,
            blocks::Tone::Info,
            &[],
        );
        ui.add_space(metrics::SPACE_8);
    }
}

/// The card for an export machine, in place of a plan.
fn export_card(ui: &mut Ui, snap: &Snapshot, t: &Tokens) {
    blocks::tone_card(
        ui,
        t,
        None,
        Some((EXPORT_TITLE, EXPORT_NO_PLAN)),
        &export_text(snap),
        &[],
        None,
        blocks::Tone::Info,
        &[],
    );
}

/// The plan the panel's hint cards come from: the current plan, or while
/// the plan of the latest change is built, the plan before (so the cards
/// do not blink).
pub fn shown_plan(st: &CutState) -> Option<&Plan> {
    match &st.plan {
        None if st.planning() => st.previous.as_ref(),
        p => p.as_ref(),
    }
}

/// What differs from the last good cut of the active step's material on
/// the picked machine ([`Snapshot::recall`]), with "Use those": it puts
/// the good values on the step as one undo step and sends nothing.
fn recall_card(
    ui: &mut Ui,
    app: &FlatCraftApp,
    snap: &Snapshot,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    if snap.recall.is_empty() || blocks::tip_hidden(ui.ctx(), super::recall::LAST_GOOD_TIP) {
        return;
    }
    let why = app.recall_use_why(snap.doc_id, &snap.recall);
    // An HPGL cutter takes no force or speed from FlatCraft (ruling X2).
    let card = if snap
        .recall
        .iter()
        .any(flatcraft_engine::recall::StepRecall::hpgl)
    {
        super::recall::USE_CARD_HPGL
    } else {
        super::recall::USE_CARD
    };
    if super::recall::show(ui, t, &snap.recall, card, why, true)
        && why.is_none()
        && let Some(params) = flatcraft_engine::recall::use_params(&snap.recall)
    {
        actions.push(Action::UseLastGood {
            job: None,
            doc_id: snap.doc_id,
            params,
        });
    }
    ui.add_space(metrics::SPACE_8);
}

/// The Plan panel's body: hint cards only when there is something to say
/// (how to mirror material cut from the back, what differs from the last
/// good cut, what stops the cut, the plan's hints, the test cut), then
/// the folded Details.
fn cut_body(ui: &mut Ui, app: &mut FlatCraftApp, snap: &Snapshot, actions: &mut Vec<Action>) {
    let t = app.tokens;
    mirror_cards(ui, snap, &t, actions);
    if let Some((q, why)) = &snap.blade_question {
        if let Some(answer) = super::blade_question::show(ui, &t, q, *why) {
            actions.push(Action::Blade {
                machine: q.machine.clone(),
                answer,
            });
        }
        ui.add_space(metrics::SPACE_8);
    }
    if snap.tool.has_lines() {
        super::step_tool::lines(ui, snap, &t, actions);
        ui.add_space(metrics::SPACE_8);
    }
    recall_card(ui, app, snap, &t, actions);
    let st = &app.ui.cut;
    match shown_plan(st) {
        Some(Err(_)) if st.export_only(snap) => {
            export_card(ui, snap, &t);
            ui.add_space(metrics::SPACE_8);
        }
        Some(Err(e)) => {
            problem(ui, st, e, snap, &t, actions);
            ui.add_space(metrics::SPACE_8);
        }
        Some(Ok(job)) if hint_cards(ui, job, snap, &t, actions) => {
            ui.add_space(metrics::SPACE_8);
        }
        Some(Ok(_)) | None => {}
    }
    quality_card(ui, st, snap, &t, actions);
    // While nothing else is cut, the plan's own card says it (the issue
    // `cut_alone`, with the same title and button).
    let said = st
        .issues
        .iter()
        .any(|i| i.code == flatcraft_engine::report::Code::CutAlone);
    if !said {
        super::materials::left_out_card(ui, snap, &t, actions);
    }
    super::materials::test_cut_hint(ui, snap, &t, actions);
    guide_section(ui, snap, &t, actions);
    details_section(ui, st, snap, &t, actions);
}

// ---------------------------------------------------------------- reading guide

/// The id of the "How to read this test" section.
pub const GUIDE_SECTION: &str = "cut.guide";
/// The card of that section.
pub const GUIDE_CARD: &str = "Tells you how to read the FlatCraft test pattern in this job.\nIt lists every test by its number and name: what it looks like, what to look at, and which setting to change in which direction.";

/// The heading of one test in the guide: "1 Peel test".
pub fn guide_heading(t: &GuideTest) -> String {
    format!("{} {}", t.number, t.name)
}

/// The label of the button a guide line has for its setting: "Force...".
pub fn guide_link(setting: GuideSetting) -> String {
    let name = setting.name();
    let mut c = name.chars();
    let first = c.next().map(|f| f.to_uppercase().collect::<String>());
    format!("{}{}...", first.unwrap_or_default(), c.as_str())
}

/// The card of that button.
pub fn guide_link_card(setting: GuideSetting) -> String {
    let name = setting.name();
    if setting == GuideSetting::Overcut {
        format!(
            "Opens your material in Materials. The {name} is one of its facts: make your own copy there and change it, then cut the test again."
        )
    } else if setting.in_material() {
        format!(
            "Opens your material in Materials: your setting and what FlatCraft suggests.\nTry another {name} for this step in the Material group of the Prepare bar, in small steps, and cut the test again. Rate the cut that works, and it becomes your setting."
        )
    } else {
        let what = if setting == GuideSetting::KnifeCompensation {
            ": who corrects the corners, FlatCraft or the plotter.\n"
        } else {
            ". "
        };
        format!(
            "Opens the preset of your plotter in Machines, where you change its {name}{what}Change one value at a time and cut the test again."
        )
    }
}

/// The card of the button for the blade offset when the blade has its own.
pub const OWN_OFFSET_CARD: &str = "Opens your blade in Machines, where you change its blade offset. The one in the preset does not count for this blade.\nChange one value at a time and cut the test again.";

/// Why that button is dimmed: the job has no such preset.
fn guide_link_why(
    setting: GuideSetting,
    snap: &Snapshot,
    material: Option<&str>,
) -> Option<&'static str> {
    if setting.in_material() {
        material.is_none().then_some(NO_MATERIAL)
    } else {
        snap.plotter.is_none().then_some(NO_PLOTTER)
    }
}

/// The numbers of the test sheet's tests in the job, worked out once per
/// document state from its visible objects (empty when it holds none).
pub fn sheet_tests(ui: &Ui, snap: &Snapshot) -> Vec<u8> {
    sheet_info(ui, snap).0
}

/// The test sheet's tests, and the step of the first object that holds
/// one, worked out once per document state.
fn sheet_info(ui: &Ui, snap: &Snapshot) -> (Vec<u8>, Option<u32>) {
    let id = egui::Id::unique("flatcraft-test-sheet-tests");
    let key = (snap.doc_id, snap.doc_rev);
    type Memo = ((u64, u64), (Vec<u8>, Option<u32>));
    if let Some((k, info)) = ui.ctx().data(|d| d.get_temp::<Memo>(id))
        && k == key
    {
        return info;
    }
    let Some(Ok(input)) = &snap.job_input else {
        return (Vec::new(), None);
    };
    let shown = || input.objects.iter().filter(|o| o.visible);
    let tests: Vec<u8> =
        flatcraft_engine::patterns::sheet_tests(shown().flat_map(|o| o.geometry.iter()))
            .into_iter()
            .collect();
    let step = shown()
        .find(|o| !flatcraft_engine::patterns::sheet_tests(o.geometry.iter()).is_empty())
        .map(|o| o.step.0);
    let info = (tests, step);
    ui.ctx()
        .data_mut(|d| d.insert_temp::<Memo>(id, (key, info.clone())));
    info
}

/// The material the test sheet was cut in: the one of the step that
/// holds it, else of the active step. `None` when that material is not
/// there.
fn sheet_material(snap: &Snapshot, step: Option<u32>) -> Option<String> {
    let id = match step.and_then(|s| snap.job.step(flatcraft_core::document::StepId(s))) {
        Some(s) => s.material_id.clone(),
        None => return snap.material.as_ref().map(|m| m.id.clone()),
    };
    snap.material_cards.iter().any(|m| m.id == id).then_some(id)
}

/// "How to read this test": every test of the sheet in the job, with its
/// lines and a button per line that opens the setting it names. Only when
/// the job holds a test sheet.
fn guide_section(ui: &mut Ui, snap: &Snapshot, t: &Tokens, actions: &mut Vec<Action>) {
    let (tests, sheet_step) = sheet_info(ui, snap);
    if tests.is_empty() {
        return;
    }
    // A link to a material setting opens the material the sheet is cut
    // in, which need not be the active step's.
    let material = sheet_material(snap, sheet_step);
    let step = sheet_step.and_then(|s| snap.job.step(flatcraft_core::document::StepId(s)));
    let tool = step.map_or_else(Default::default, |s| s.tool);
    let own_offset = (snap.own_offsets.iter()).find(|(s, ..)| Some(*s) == sheet_step);
    let summary = format!("{} tests", tests.len());
    blocks::section(
        ui,
        GUIDE_SECTION,
        GUIDE_TITLE,
        GUIDE_CARD,
        &summary,
        true,
        |ui| {
            blocks::note(ui, GUIDE_INTRO, t.text_dim);
            for test in GUIDE.iter().filter(|g| tests.contains(&g.number)) {
                ui.add_space(metrics::SPACE_8);
                let heading = guide_heading(test);
                let r = ui.label(
                    RichText::new(&heading)
                        .font(metrics::subsection_title())
                        .color(t.text),
                );
                super::groups::card(
                    &r,
                    &heading,
                    &super::groups::by_sentence(test.look),
                    None,
                    false,
                );
                blocks::note(ui, test.look, t.text_dim);
                let plotter = snap.plotter.as_ref();
                if let Some(note) = test.note_on(plotter, tool) {
                    ui.add_space(metrics::SPACE_4);
                    blocks::note(ui, note, t.text);
                }
                for (i, line) in test.lines_on(plotter, tool).iter().enumerate() {
                    ui.add_space(metrics::SPACE_4);
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("{}: {}.", line.seen, line.fix))
                                .size(metrics::TEXT_SECONDARY)
                                .color(t.text),
                        )
                        .wrap(),
                    );
                    let label = guide_link(line.setting);
                    let why = guide_link_why(line.setting, snap, material.as_deref());
                    let r = ui
                        .push_id((test.number, i), |ui| {
                            ui.add_enabled(why.is_none(), egui::Button::new(&label).small())
                        })
                        .inner;
                    let blade = own_offset.filter(|_| line.setting == GuideSetting::BladeOffset);
                    let card = match blade {
                        Some(_) => OWN_OFFSET_CARD.to_string(),
                        None => guide_link_card(line.setting),
                    };
                    super::groups::card(&r, &label, &card, why, false);
                    if r.clicked() {
                        // A material setting opens the material in
                        // Materials, a plotter setting the plotter, and the
                        // blade offset the blade that has its own.
                        let target = if line.setting.in_material() {
                            material
                                .clone()
                                .map(|id| Action::OpenMaterials { select: Some(id) })
                        } else if let Some((_, machine, tool)) = blade {
                            Some(Action::ShowBlade {
                                machine: machine.clone(),
                                tool: tool.clone(),
                            })
                        } else {
                            snap.plotter
                                .as_ref()
                                .map(|p| Action::EditPlotter(p.id.clone()))
                        };
                        actions.extend(target);
                    }
                }
            }
            ui.add_space(metrics::ROW_GAP);
        },
        None,
    );
    ui.add_space(metrics::SPACE_8);
}

/// The plan's hints as cards: its warnings, then its issues with their fix
/// buttons, then one quiet note per kind of object the person left out
/// (hidden, skipped; [`super::left_out::left_out_notes`]). A warning an
/// issue or a note says again is left out, and a quiet one is a row of
/// Details ([`warm_up_row`]). Returns whether it showed any.
fn hint_cards(
    ui: &mut Ui,
    job: &JobResult,
    snap: &Snapshot,
    t: &Tokens,
    actions: &mut Vec<Action>,
) -> bool {
    let doc_id = snap.doc_id;
    // A test cut on its own has its own card with Put it back
    // ([`super::materials::left_out_card`]).
    let cut_alone: Vec<String> = snap
        .objects
        .iter()
        .filter(|o| o.cut_alone)
        .map(|o| flatcraft_engine::job::cut_alone_warning(&o.name))
        .collect();
    let warnings: Vec<&String> = job
        .warnings
        .iter()
        .enumerate()
        .filter(|(i, _)| {
            !job.covered_warnings.contains(i)
                && !super::left_out::in_a_note(job, *i)
                && !job.is_quiet(*i)
        })
        .map(|(_, w)| w)
        .filter(|w| !cut_alone.contains(w))
        .collect();
    for (i, w) in warnings.iter().enumerate() {
        if i > 0 {
            ui.add_space(metrics::SPACE_4);
        }
        blocks::hint_card(ui, t, None, None, w, &[]);
    }
    if !job.issues.is_empty() {
        if !warnings.is_empty() {
            ui.add_space(metrics::SPACE_4);
        }
        let list = super::report::by_severity(job.issues.iter());
        issue_cards(ui, &list, doc_id, t, actions);
    }
    let before = !warnings.is_empty() || !job.issues.is_empty();
    if before && !job.left_out.is_empty() {
        ui.add_space(metrics::SPACE_4);
    }
    let notes = super::left_out::left_out_notes(ui, job, doc_id, t, actions);
    before || notes
}

/// Details, open by default (still foldable; the fold is remembered like
/// every section's): the plan's numbers, the legend, the project's notes
/// and the troubleshooter.
fn details_section(
    ui: &mut Ui,
    st: &CutState,
    snap: &Snapshot,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let planning = st.planning() && st.plan.is_none();
    let job = st.job();
    let export = st.export_only(snap);
    let mut summary = match &job {
        _ if planning => PLANNING.to_string(),
        Some(job) => plan_summary(job),
        None if export => "written as a file".to_string(),
        None => "not planned".to_string(),
    };
    // The project's notes are in here: the folded section says so.
    if !snap.notes.trim().is_empty() {
        summary.push_str(" · notes");
    }
    let live = if planning { PLANNING } else { "" };
    blocks::section_live(
        ui,
        DETAILS,
        "Details",
        DETAILS_CARD,
        &summary,
        live,
        true,
        |ui| {
            blocks::labels(ui, &plan_texts(snap).map(|(name, _)| name));
            match &job {
                Some(job) => plan_rows(ui, job, snap),
                None if planning => planning_rows(ui, snap),
                // An export machine: the rows stay, dimmed, with why.
                None if export => {
                    for (name, card) in plan_texts(snap) {
                        blocks::data_row(ui, name, card, "-", Some(EXPORT_NO_PLAN));
                    }
                }
                None => {
                    let r = blocks::note(ui, NO_PLAN, t.text_dim);
                    super::groups::card(&r, "Details", NO_PLAN_CARD, None, false);
                }
            }
            if let Some(job) = &job {
                sub_title(ui, "Legend", LEGEND_CARD, t);
                legend(ui, snap, job, st.hatched, t);
                let order = if draws(snap) {
                    "Numbers show the order, dots the starts and arrows the direction."
                } else {
                    "Numbers show the cut order, dots the starts and arrows the direction."
                };
                blocks::note(ui, order, t.text_dim);
            }
            send_notes(ui, snap, t);
            ui.add_space(metrics::SPACE_8);
            let (label, title) = super::troubleshoot::words(snap);
            let r = ui.button(label);
            super::groups::card(&r, title, super::troubleshoot::OPEN_HINT, None, false);
            if r.clicked() {
                actions.push(Action::Troubleshoot);
            }
            ui.add_space(metrics::ROW_GAP);
        },
    );
}

/// A small title inside a section, with its card.
fn sub_title(ui: &mut Ui, title: &str, card: &str, t: &Tokens) {
    ui.add_space(metrics::SPACE_4);
    let r = ui.label(
        RichText::new(title)
            .font(metrics::subsection_title())
            .color(t.text_dim),
    );
    super::groups::card(&r, title, card, None, false);
}

/// The simulation view's body: "Back to the job", the heading with the
/// grade's status line, then the simulation's sections.
fn sim_body(ui: &mut Ui, app: &mut FlatCraftApp, snap: &Snapshot, actions: &mut Vec<Action>) {
    let t = app.tokens;
    let b = ui.button(BACK_TO_JOB);
    super::groups::card(&b, BACK_TO_JOB, BACK_TO_JOB_CARD, None, false);
    if b.clicked() {
        app.ui.cut.sim_view = false;
    }
    ui.add_space(metrics::SPACE_8);
    let status = sim_status_line(&app.ui.cut, snap);
    blocks::heading(ui, SIMULATION_TITLE, &status, SIMULATION_CARD);
    let cut = &mut app.ui.cut;
    match (&cut.plan, cut.sim.current(snap).cloned()) {
        (Some(Err(_)), _) if cut.export_only(snap) => export_card(ui, snap, &t),
        (Some(Err(e)), _) => problem(ui, cut, e, snap, &t, actions),
        (_, Some(Ok(cur))) => {
            if let Some(at) = super::simulate::panel(ui, &mut cut.sim, &cur, snap, &t, actions) {
                cut.view = super::simulate::centred(&cut.view, cut.canvas_rect, at);
            }
        }
        (_, Some(Err(e))) => error_card(ui, &e, &t),
        (_, None) if cut.sim.simulating() => {
            super::simulate::running(ui, &mut cut.sim, snap, &t, actions)
        }
        (_, None) => {}
    }
}

/// The status line of the simulation: the grade of the current state's
/// simulation ("Good · 100 % on target"), "Not graded" in firmware mode,
/// "Simulating..." while it runs (never the grade of the run before,
/// which may be of another state), or what is missing.
pub fn sim_status_line(st: &CutState, snap: &Snapshot) -> String {
    use flatcraft_engine::simulate::SimMode;
    if snap.plotter.is_none() {
        return "Pick a plotter".into();
    }
    if snap.material.is_none() {
        return "Pick a material".into();
    }
    match shown_plan(st) {
        Some(Err(_)) if st.nothing_to_cut => return "Nothing to send".into(),
        Some(Err(_)) if st.export_only(snap) => return "Not for an export".into(),
        Some(Err(_)) => return "Needs a fix".into(),
        _ => {}
    }
    if super::simulate::mode_of(snap) == Some(SimMode::Firmware) {
        return "Not graded".into();
    }
    match st.sim.current(snap) {
        Some(Ok(c)) => match &c.run.result {
            Some(r) => {
                let m = &r.metrics;
                match super::simulate::grade_reason(m) {
                    Some(_) => super::simulate::grade_short(m),
                    None => format!(
                        "{} · {} % on target",
                        super::simulate::grade_short(m),
                        m.on_target_pct.round() as u32
                    ),
                }
            }
            None => "Not graded".into(),
        },
        Some(Err(_)) => "Could not simulate".into(),
        None if st.sim.simulating() => super::simulate::SIMULATING.into(),
        None => "Not run yet".into(),
    }
}

// ---------------------------------------------------------------- send

/// The card of the Send button.
pub const SEND_CARD: &str = "Sends this job to the machine named on the button.\nA plotter cuts it, File Output and the export machines write it as a file, and a Simulator only plays it: nothing is cut then. When the machine is busy, the job waits its turn in the machine's queue.";

/// Why Send is dimmed when something is missing.
pub const NO_PLOTTER: &str = "Pick a machine first, in the Prepare bar.";
pub const NO_MAT: &str = "Pick a mat first, in the Prepare bar under Machine.";
pub const NO_MATERIAL: &str = "Pick a material first, in the Prepare bar under Material.";
/// Why Send is dimmed for a plotter preset no machine uses.
pub const NO_MACHINE: &str = "No machine uses this plotter yet. Pick one in the Prepare bar under Machine, or add one there.";
/// Why Send is dimmed when the plan failed.
pub const FIX_FIRST: &str = "Fix the problem above first. The cards say what to do.";
pub const NOTHING_TO_SEND: &str = "There is nothing to send yet. The cards above say why.";
/// Why Send is dimmed while a send of the job runs.
pub const SENDING: &str = "Sending the job. Send is back when it is done.";
/// Why Send is dimmed for a moment after a send.
pub const SENT_JUST_NOW: &str =
    "Sent just now. Send is back in a second, so a double click sends once.";
/// How long Send rests after a send ([`SENT_JUST_NOW`]).
pub const SEND_REST: std::time::Duration = std::time::Duration::from_secs(1);

/// Why the job cannot be sent now, or `Ok` when it can: the save area
/// above Send holds nothing back ([`save_gate`]), a plotter, a mat
/// and a material are picked, the plan of the latest change is ready and
/// has no problem (the plan of the snapshot's own input, never an older
/// one), no send of it runs or just went out, and a machine sends it (a
/// simulator needs none). Whether a plotter on USB is plugged in is said
/// by the start check and the Machines panel, not here.
pub fn send_gate(st: &CutState, snap: &Snapshot) -> Result<(), &'static str> {
    save_gate(st, snap)?;
    let p = job_gate(st, snap)?;
    if let Some(why) = snap.send_rest {
        return Err(why);
    }
    if p.transport != TransportSpec::Simulator && snap.choice.machine.is_none() {
        return Err(NO_MACHINE);
    }
    Ok(())
}

/// The part of [`send_gate`] that is about the job: a plotter, a mat and a
/// material, the mirror answer and a plan of the latest change without a
/// problem. Returns the plotter.
fn job_gate<'a>(st: &CutState, snap: &'a Snapshot) -> Result<&'a PlotterProfile, &'static str> {
    let Some(p) = &snap.plotter else {
        return Err(NO_PLOTTER);
    };
    if snap.mat.is_none() {
        return Err(NO_MAT);
    }
    if snap.material.is_none() {
        return Err(NO_MATERIAL);
    }
    if snap.mirror.asks() {
        return Err(flatcraft_engine::mirror::CHOOSE_FIRST);
    }
    // With several steps, Send sends them all: every other step must have
    // its plan, and none may have a problem.
    let others = other_steps(st, snap);
    match others {
        Others::Unknown => return Err(PLANNING_SEND),
        Others::Problem => return Err(STEP_PROBLEM),
        Others::Cut | Others::Nothing => {}
    }
    match &st.plan {
        // An empty active step stops nothing while another step has
        // something to cut.
        Some(Err(_)) if st.nothing_to_cut && others != Others::Cut => {
            return Err(NOTHING_TO_SEND);
        }
        Some(Err(_)) if st.nothing_to_cut => {}
        // An export machine has no plotter plan: its file is written.
        Some(Err(_)) if st.export_only(snap) => {}
        Some(Err(_)) => return Err(FIX_FIRST),
        None => return Err(PLANNING_SEND),
        Some(Ok(_)) => {}
    }
    let shown = match (&st.plan_key, &snap.step_input) {
        (Some((d, shown)), Some(Ok(now))) => *d == snap.doc_id && shown == now,
        _ => false,
    };
    if !shown {
        return Err(PLANNING_SEND);
    }
    Ok(p)
}

/// Why the job cannot be saved as a file now, or `Ok` when it can: the
/// reasons of the job that dim Send, and a machine that saves no file of a
/// plotter. What the plotter does right now (off, a reset, a job in line)
/// and the save area above Send hold nothing back.
pub fn file_gate(st: &CutState, snap: &Snapshot) -> Result<(), &'static str> {
    let Some(p) = &snap.plotter else {
        return Err(NO_PLOTTER);
    };
    // The plotter the job is made for: the machine's, as the click has it.
    flatcraft_engine::save_file::can_save(snap.choice.cut_plotter.as_ref().unwrap_or(p))?;
    job_gate(st, snap)?;
    if st.file_busy {
        return Err(super::save_file::SAVING_FILE);
    }
    if snap.choice.machine.is_none() {
        return Err(NO_MACHINE);
    }
    Ok(())
}

/// What the save area above Send holds back, first in both gates: this
/// document's save runs ([`SAVING_FIRST`]), another save runs while the
/// area would save too ([`SAVE_BUSY`]), or the area's own reason (no
/// folder, a bad name).
fn save_gate(st: &CutState, snap: &Snapshot) -> Result<(), &'static str> {
    if st.saving == Some(snap.doc_id) {
        return Err(SAVING_FIRST);
    }
    let Some(offer) = st.offer_now(snap) else {
        return Ok(());
    };
    if st.save_busy && offer.target().is_some() {
        return Err(SAVE_BUSY);
    }
    match offer.blocked(Where::File) {
        Some(why) => Err(why),
        None => Ok(()),
    }
}

/// What the steps other than the active one hold, for Send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Others {
    /// Their plans are not all there yet.
    Unknown,
    /// One of them has a plan with a problem.
    Problem,
    /// One of them has something to cut.
    Cut,
    /// None has anything to cut (or there are none: one step).
    Nothing,
}

/// What the steps other than the active one hold, by their times (only a
/// document of several steps has them).
fn other_steps(st: &CutState, snap: &Snapshot) -> Others {
    if !snap.several_steps() {
        return Others::Nothing;
    }
    let key = snap.estimate_key();
    let Some(times) = st.estimates.of(&key) else {
        return Others::Unknown;
    };
    let export = export_machine(snap);
    let others: Vec<StepTime> = times
        .into_iter()
        .filter(|(id, _)| *id != snap.active_step.0)
        .map(|(_, t)| t)
        .collect();
    if others.iter().any(|t| t.blocks(export)) {
        Others::Problem
    } else if others.contains(&StepTime::Working) {
        Others::Unknown
    } else if others.iter().any(|t| match t {
        StepTime::Seconds(_) => true,
        // An export machine has no plotter plan: the step is written.
        StepTime::Failed { issues: false } => export,
        _ => false,
    }) {
        Others::Cut
    } else {
        Others::Nothing
    }
}

/// Why Send is dimmed while another step's plan has a problem.
pub const STEP_PROBLEM: &str =
    "Another step's plan has a problem. Pick it in the list above: its cards say what to do.";

/// The line under the Send button when it can be pressed, for a file, a
/// simulator and a plotter.
pub const READY_FILE: &str = "Ready. Send writes the plotter's commands to a file. Nothing is cut. To cut today, pick your cutter's app under Machine.";
pub const READY_SIMULATOR: &str =
    "Ready. The simulator plays the job: nothing is cut, no file is written.";
pub const READY_PLOTTER: &str = "Ready. Load the mat. Make it so.";
/// [`READY_PLOTTER`] on a roll.
pub const READY_ROLL: &str = "Ready. Load the roll. Make it so.";

/// The line under Send for a machine with no folder to save into (it
/// always asks, has none yet, or its folder is gone).
pub const ASKS_WHERE: &str = "Asks where to save.";

/// The line under Send while the machine has jobs that are not finished:
/// a send now queues behind them.
pub fn queued_behind(n: usize) -> String {
    if n == 1 {
        "A new send waits behind 1 job.".to_string()
    } else {
        format!("A new send waits behind {n} jobs.")
    }
}

/// The line under Send after a file job of the machine wrote into `dir`.
pub fn written_to(dir: &std::path::Path) -> String {
    format!("Written to {}.", dir.display())
}

/// Every line the Send button's line can show, for its fixed height.
/// (The lines with a number or a folder in them take the height of one
/// of these; a long folder is shortened in the middle.)
pub const SEND_LINES: [&str; 21] = [
    SAVING_FIRST,
    SAVE_BUSY,
    NO_FOLDER_FILE,
    flatcraft_engine::save_offer::NO_NAME,
    flatcraft_engine::save_offer::BAD_NAME,
    READY_FILE,
    READY_SIMULATOR,
    READY_PLOTTER,
    READY_ROLL,
    ASKS_WHERE,
    NO_MACHINE,
    NO_PLOTTER,
    NO_MAT,
    NO_MATERIAL,
    flatcraft_engine::mirror::CHOOSE_FIRST,
    FIX_FIRST,
    NOTHING_TO_SEND,
    STEP_PROBLEM,
    PLANNING_SEND,
    SENDING,
    SENT_JUST_NOW,
];

/// The line under a Send button that can be pressed: the queue of the
/// machine ("A new send waits behind 2 jobs."), that it asks where to save, where
/// its last file job went ("Written to <folder>."), or else what happens
/// ([`ready_line`]).
pub fn send_hint(snap: &Snapshot) -> String {
    let c = &snap.choice;
    if c.machine.is_none() {
        return ready_line(snap).to_string();
    }
    if c.ahead > 0 {
        return queued_behind(c.ahead);
    }
    if c.asks {
        return ASKS_WHERE.to_string();
    }
    match &c.written {
        Some(dir) => written_to(dir),
        None => ready_line(snap).to_string(),
    }
}

/// What a send does, under a Send button that can be pressed.
pub fn ready_line(snap: &Snapshot) -> &'static str {
    match snap.plotter.as_ref().map(|p| &p.transport) {
        Some(TransportSpec::Simulator) => READY_SIMULATOR,
        Some(TransportSpec::File { .. }) => READY_FILE,
        _ if snap.mat.as_ref().is_some_and(|m| m.is_roll()) => READY_ROLL,
        _ => READY_PLOTTER,
    }
}

/// The Send button, named after the device, with its line under it: why
/// it is dimmed, or what happens. Laid out from the bottom up. Above it,
/// for a file or export machine, the save area (`offer` builds it when
/// its case changed, see [`file_offer_applies`]), then, once the last
/// send of the document ended, "Rate this cut" ([`rate_offer`]): they
/// come and go above Send, so Send never moves.
fn send_block(
    ui: &mut Ui,
    st: &mut CutState,
    snap: &Snapshot,
    t: &Tokens,
    actions: &mut Vec<Action>,
    offer: Option<impl FnOnce() -> OfferState>,
) {
    let gate = send_gate(st, snap);
    let line = match gate {
        Ok(()) => send_hint(snap),
        Err(why) => why.to_string(),
    };
    let w = ui.available_width();
    send_line(ui, &line, &SEND_LINES, w, t);
    ui.add_space(metrics::SPACE_4);
    send_button(ui, snap, SendGates::of(st, snap, gate), w, t, actions);
    if let Some(build) = offer {
        save_area(ui, st, snap, t, w, build);
    }
    if let Some(e) = &snap.rate_now {
        ui.add_space(metrics::SPACE_4);
        let b = ui.add_sized([w, metrics::CONTROL], egui::Button::new(RATE_THIS_CUT));
        super::groups::card(&b, RATE_THIS_CUT, &rate_this_cut_card(e), None, false);
        if b.clicked() {
            actions.push(Action::AskOutcome(e.id.clone()));
        }
    }
}

/// The save area above Send (`Where::File`), `w` wide. In the panel's
/// bottom-up layout it gets the room it took in the last pass, laid out
/// from the top; when its height changed, the pass is drawn again, so it
/// never covers Send. Notes the pass it was drawn in ([`CutState::offer_seen`]).
fn save_area(
    ui: &mut Ui,
    st: &mut CutState,
    snap: &Snapshot,
    t: &Tokens,
    w: f32,
    build: impl FnOnce() -> OfferState,
) {
    let saving = st.saving == Some(snap.doc_id);
    let room = st.offer_h;
    let Some(offer) = st.offer(snap, build) else {
        return;
    };
    // The save runs: the area says so until the answer is in.
    offer.saving = saving;
    ui.add_space(metrics::SPACE_8);
    let drawn = ui.allocate_ui_with_layout(
        Vec2::new(w, room),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.set_width(w);
            // The values start where the values of Details start: its
            // label column and change dot, less the room the row puts
            // between its label and its value.
            let label_w = blocks::label_column_of(ui, &PLAN_ROWS) + metrics::DOT_SLOT
                - ui.spacing().item_spacing.x;
            super::save_offer::area_with_labels(ui, t, offer, Where::File, label_w);
        },
    );
    let h = drawn.response.rect.height();
    if (h - room).abs() > 0.5 {
        st.offer_h = h;
        ui.ctx().request_discard("the save area changed height");
    }
    st.offer_drawn_in(snap.doc_id, ui.ctx().cumulative_pass_nr());
}

/// The button above Send once the last send of the document ended.
pub const RATE_THIS_CUT: &str = "Rate this cut";

/// The card of [`RATE_THIS_CUT`]: what rating does, and which cut it is.
pub fn rate_this_cut_card(e: &flatcraft_engine::cutlog::CutEntry) -> String {
    super::outcome::ask_card(e)
}

/// The cut the Plan panel offers to rate for a job in `state` whose cut
/// log entry is `entry`: none while the job is not finished (the next job
/// started), else the entry while it can still be rated
/// ([`super::outcome::can_rate`]).
pub fn rate_offer<'a>(
    state: &flatcraft_engine::jobs::JobState,
    entry: Option<&str>,
    log: &'a flatcraft_engine::cutlog::CutLog,
) -> Option<&'a flatcraft_engine::cutlog::CutEntry> {
    if state.is_active() {
        return None;
    }
    log.get(entry?).filter(|e| super::outcome::can_rate(e))
}

/// The line under a Send button, `w` wide. It keeps the height of the
/// tallest of `lines` at this width, so the button never moves when the
/// plan lands or a gate changes.
fn send_line(ui: &mut Ui, line: &str, lines: &[&str], w: f32, t: &Tokens) {
    let wrapped = |text: &str| {
        ui.painter()
            .layout(text.to_string(), metrics::secondary(), t.text_dim, w)
    };
    let slot = lines
        .iter()
        .map(|l| wrapped(l).size().y)
        .fold(0.0f32, f32::max);
    // A line taller than the slot (a long folder) is shortened in the
    // middle; its name and its card keep all of it.
    let mut galley = wrapped(line);
    if galley.size().y > slot {
        // The most characters kept at each end that still fit: a binary
        // search, a few layouts at most.
        let chars: Vec<char> = line.chars().collect();
        let short = |keep: usize| {
            let head: String = chars[..keep].iter().collect();
            let tail: String = chars[chars.len() - keep..].iter().collect();
            format!("{head}...{tail}")
        };
        let (mut lo, mut hi) = (0, chars.len() / 2);
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if wrapped(&short(mid)).size().y <= slot {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        galley = wrapped(&short(lo));
    }
    let (rect, r) = ui.allocate_exact_size(Vec2::new(w, slot), Sense::hover());
    ui.painter().galley(rect.left_top(), galley, t.text_dim);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Label, true, line));
    settings::set_name(ui, &r, line);
    super::groups::card(&r, "Send", line, None, false);
}

/// The compact Send's own text for a reason that points at the Plan
/// panel's cards or its save area: in a narrow window they are folded
/// into the rail, not above the button.
pub fn compact_reason(why: &'static str) -> &'static str {
    match why {
        FIX_FIRST => COMPACT_FIX_FIRST,
        NOTHING_TO_SEND => COMPACT_NOTHING_TO_SEND,
        NO_FOLDER_FILE
        | flatcraft_engine::save_offer::NO_NAME
        | flatcraft_engine::save_offer::BAD_NAME => COMPACT_SAVE,
        other => other,
    }
}

/// [`FIX_FIRST`] in the compact Send.
pub const COMPACT_FIX_FIRST: &str =
    "Fix the problem first. Open the Plan panel on the right: its cards say what to do.";
/// [`NOTHING_TO_SEND`] in the compact Send.
pub const COMPACT_NOTHING_TO_SEND: &str =
    "There is nothing to send yet. Open the Plan panel on the right: its cards say why.";

/// Every line the compact Send's line can show, for its fixed height.
fn compact_lines() -> Vec<&'static str> {
    SEND_LINES.iter().map(|l| compact_reason(l)).collect()
}

/// Why the three things the Send button offers cannot run now.
#[derive(Debug, Clone, Copy)]
pub struct SendGates {
    /// [`send_gate`], of the main part.
    pub send: Result<(), &'static str>,
    /// [`selected_gate`].
    pub selected: Result<(), &'static str>,
    /// [`file_gate`].
    pub file: Result<(), &'static str>,
}

impl SendGates {
    /// The gates now, with the one of Send as the caller has it.
    fn of(st: &CutState, snap: &Snapshot, send: Result<(), &'static str>) -> Self {
        Self {
            send,
            selected: selected_gate(st, snap),
            file: file_gate(st, snap),
        }
    }
}

/// The Send button itself, `w` wide: the workspace's one filled button,
/// in the cut magenta with dark text while it can be pressed, a plain
/// dimmed button with its reason in the card while it cannot. The Plan
/// panel and the compact Send of a narrow window both use it.
///
/// It is a split button: the main part sends, the chevron part on its right
/// opens the Send menu ([`send_chevron`]) with Send selected only, Save as
/// file... (`gates` says which of the three can run) and Put on the cut
/// list. The chevron is filled
/// like the main part while Send or Send selected only can be pressed, and it
/// always opens, so a dimmed item still says why. Returns the main part.
pub fn send_button(
    ui: &mut Ui,
    snap: &Snapshot,
    gates: SendGates,
    w: f32,
    t: &Tokens,
    actions: &mut Vec<Action>,
) -> egui::Response {
    // The row is as tall as the main part from the start: in the compact
    // Send's bottom-up layout a row that grows later would grow down,
    // over the gap to the line under it.
    let pad = ui.spacing().button_padding.y;
    let text = ui.text_style_height(&egui::TextStyle::Button);
    let h = metrics::CONTROL
        .max(super::ICON_SIZE + 2.0 * pad)
        .max(text + 2.0 * pad);
    ui.allocate_ui_with_layout(
        Vec2::new(w, h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            // The two parts touch: one button to the eye.
            ui.spacing_mut().item_spacing.x = 0.0;
            let main = send_main(ui, snap, gates.send, w - metrics::SPLIT_CHEVRON, t, actions);
            let height = main.rect.height();
            send_chevron(ui, snap, gates, height, t, actions);
            main
        },
    )
    .inner
}

/// The name of the Send button's chevron part, which opens the Send menu.
pub const SEND_MENU: &str = "Send menu";
/// Its card.
pub const SEND_MENU_CARD: &str = "More ways to send: only the selection, or as a file for a USB stick. Or keep the design on the cut list for later.";
/// The Send menu's first item.
pub const CUT_SELECTED: &str = "Send selected only";

/// Why Send selected only is dimmed while all it would cut waits under the
/// frame of its Auto-arrange group (`job::nothing_cut_reason` gives the
/// text of the group's kind).
pub use flatcraft_engine::auto_group::OVERFLOW_ONLY;
/// Why Send selected only is dimmed while nothing is selected.
pub use flatcraft_engine::commands::job::NOTHING_SELECTED;
/// Why Send selected only is dimmed while nothing selected is cut.
pub use flatcraft_engine::job::NOTHING_SELECTED_IS_CUT as NOTHING_SELECTED_CUT;
/// Why Send selected only is dimmed while nothing selected is cut and
/// some of it does not fit its group's frame.
pub use flatcraft_engine::job::NOTHING_SELECTED_IS_CUT_OR_FITS as NOTHING_SELECTED_CUT_OR_FITS;
/// Why Send selected only is dimmed for a simulator. The engine refuses
/// it with its own text for agents (`unlocked::SIMULATOR_WHOLE`), which
/// have no Prepare bar to look at.
pub const SIMULATOR_WHOLE: &str = "The simulator plays the whole job. Pick a machine in the Prepare bar to send just the selection.";

/// The card of Send selected only while nothing is selected (its reason,
/// [`NOTHING_SELECTED`], says what to do).
pub const CUT_SELECTED_NONE_CARD: &str = "Sends only what you selected in Layout, once.\nSkip stays as it is on every object. A test pattern sent this way is left out of your next full Send.";

/// What that card adds while the whole job is too large for the roll.
pub const CUT_SELECTED_ALONE: &str = "The whole job is too large for the roll, so this part starts at the origin. Other parts will not line up with it.";

/// The card of Send selected only, naming what it cuts: up to three names,
/// then how many more ("Rocket, Tag 1, Tag 2 and 3 more").
pub fn cut_selected_card(names: &[String]) -> String {
    let n = names.len();
    if n == 0 {
        return CUT_SELECTED_NONE_CARD.to_string();
    }
    let count = if n == 1 {
        "1 object".to_string()
    } else {
        format!("{n} objects")
    };
    let listed = match names {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] if n <= 3 => format!("{} and {last}", first.join(", ")),
        _ => format!("{} and {} more", names[..3].join(", "), n - 3),
    };
    let listed = crate::ui::groups::kept(&listed);
    format!(
        "Sends only what you selected in Layout, once: {count} ({listed}).\nSkip stays as it is on every object. A test pattern sent this way is left out of your next full Send."
    )
}

/// The objects Send selected only would send: the selected objects and the
/// members of selected groups, in document order.
fn selected_objects(snap: &Snapshot) -> Vec<&super::prepare::ObjView> {
    use flatcraft_core::document::ObjectId;
    let ids: Vec<ObjectId> = snap.selection.iter().map(|id| ObjectId(*id)).collect();
    let leaves: std::collections::BTreeSet<u64> =
        snap.tree.expand(&ids).into_iter().map(|id| id.0).collect();
    snap.objects
        .iter()
        .filter(|o| leaves.contains(&o.id))
        .collect()
}

/// Why Send selected only cannot run now, or `Ok` when it can: the save
/// area's holds as for Send, the Send gate's own lines for the plotter, the mat, the material, the machine,
/// the rest and USB, a simulator (it plays the whole job), and the
/// selection: something must be selected, and something it keeps must be
/// cut. Like [`flatcraft_engine::job::restrict`], a selected object brings
/// its linked outlines and their sources, and a test cut on its own
/// before is cut again. It never reads the plan: the one-off is planned
/// on the runner for the selection alone.
pub fn selected_gate(st: &CutState, snap: &Snapshot) -> Result<(), &'static str> {
    save_gate(st, snap)?;
    let Some(p) = &snap.plotter else {
        return Err(NO_PLOTTER);
    };
    if snap.mat.is_none() {
        return Err(NO_MAT);
    }
    if snap.material.is_none() {
        return Err(NO_MATERIAL);
    }
    if p.transport == TransportSpec::Simulator {
        return Err(SIMULATOR_WHOLE);
    }
    if snap.choice.machine.is_none() {
        return Err(NO_MACHINE);
    }
    if let Some(why) = snap.send_rest {
        return Err(why);
    }
    let picked = selected_objects(snap);
    if picked.is_empty() {
        return Err(NOTHING_SELECTED);
    }
    // The linked partners the one-off keeps with them, followed until
    // none is added.
    let mut keep: std::collections::BTreeSet<u64> = picked.iter().map(|o| o.id).collect();
    let mut todo: Vec<u64> = keep.iter().copied().collect();
    while let Some(id) = todo.pop() {
        let partners = snap
            .links
            .by_source
            .get(&id)
            .into_iter()
            .chain(snap.links.by_outline.get(&id))
            .flatten();
        for p in partners {
            if keep.insert(*p) {
                todo.push(*p);
            }
        }
    }
    let cut = snap
        .objects
        .iter()
        .any(|o| keep.contains(&o.id) && o.cut_when_selected());
    if !cut {
        return Err(flatcraft_engine::job::nothing_cut_reason(
            snap.objects
                .iter()
                .filter(|o| keep.contains(&o.id))
                .map(|o| {
                    let id = flatcraft_core::document::ObjectId(o.id);
                    o.overflow
                        .then(|| snap.tree.auto_of(id))
                        .flatten()
                        .map(|g| {
                            flatcraft_engine::auto_group::Kind::of_group(&snap.tree, g)
                                .unwrap_or(flatcraft_engine::auto_group::Kind::Arrange)
                        })
                }),
        ));
    }
    // It waits for the mirror answer only when it cuts something a
    // mirror flips: test patterns alone never flip.
    let flips = |o: &super::prepare::ObjView| {
        o.test_pattern.is_none()
            && !o.is_bridge()
            && snap
                .mirror
                .back
                .contains(&flatcraft_core::document::StepId(o.step))
    };
    if snap.mirror.choice.is_none()
        && snap
            .objects
            .iter()
            .filter(|o| keep.contains(&o.id) && o.cut_when_selected())
            .any(flips)
    {
        return Err(flatcraft_engine::mirror::CHOOSE_FIRST);
    }
    Ok(())
}

/// Send selected only, with its card naming the selection, dimmed with
/// [`selected_gate`]'s reason.
fn cut_selected_item(
    ui: &mut Ui,
    snap: &Snapshot,
    selected: Result<(), &'static str>,
    actions: &mut Vec<Action>,
) {
    let r = ui.add_enabled(selected.is_ok(), egui::Button::new(CUT_SELECTED));
    let names: Vec<String> = selected_objects(snap)
        .iter()
        .map(|o| o.name.clone())
        .collect();
    let mut card = cut_selected_card(&names);
    if snap.too_large().is_some() {
        card = crate::ui::groups::with_state(&card, CUT_SELECTED_ALONE);
    }
    super::groups::card(&r, CUT_SELECTED, &card, selected.err(), true);
    settings::set_name(ui, &r, CUT_SELECTED);
    if r.clicked() {
        actions.push(Action::SendSelected {
            doc_id: snap.doc_id,
            plotter_id: snap.job.plotter_id.clone(),
            ids: snap.selection.iter().copied().collect(),
        });
    }
}

/// "Save as file..." under Send selected only, dimmed with [`file_gate`]'s
/// reason.
fn save_file_item(
    ui: &mut Ui,
    snap: &Snapshot,
    file: Result<(), &'static str>,
    actions: &mut Vec<Action>,
) {
    use super::save_file::{CARD, ITEM, card_of};
    let r = ui.add_enabled(file.is_ok(), egui::Button::new(ITEM));
    let plotter = snap.choice.cut_plotter.as_ref().or(snap.plotter.as_ref());
    super::groups::card(&r, ITEM, &card_of(CARD, plotter), file.err(), true);
    settings::set_name(ui, &r, ITEM);
    if r.clicked() {
        actions.push(Action::SaveFile {
            doc_id: snap.doc_id,
            plotter_id: Some(snap.job.plotter_id.clone()),
        });
    }
}

/// "Put on the cut list" under it, for the whole design. It sends nothing,
/// so no gate of Send holds it back.
fn put_on_list_item(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    use super::put_on_list::{ITEM, WHOLE_CARD, why};
    let why = why(snap, None);
    let r = ui.add_enabled(why.is_none(), egui::Button::new(ITEM));
    super::groups::card(&r, ITEM, WHOLE_CARD, why, true);
    settings::set_name(ui, &r, ITEM);
    if r.clicked() {
        actions.push(Action::PutOnCutList {
            doc_id: snap.doc_id,
            only: None,
        });
    }
}

/// The chevron part of the Send button: [`metrics::SPLIT_CHEVRON`] wide,
/// `height` tall (the main part's height), joined to the main part. In
/// the cut magenta while Send (`gate`) or Send selected only (`selected`)
/// can be pressed, else framed like the plain main part and faded with it
/// while Send cannot be pressed. A click opens the Send menu.
fn send_chevron(
    ui: &mut Ui,
    snap: &Snapshot,
    gates: SendGates,
    height: f32,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let SendGates {
        send: gate,
        selected,
        file,
    } = gates;
    let filled = gate.is_ok() || selected.is_ok();
    let dimmed = gate.is_err();
    let (fill, ink) = t.cut_button();
    let plain = ui.visuals().widgets.inactive;
    let frame = if filled {
        super::groups::ChevronFrame {
            fill,
            stroke: Stroke::NONE,
            ink: Some(ink),
            faded: false,
        }
    } else {
        super::groups::ChevronFrame {
            fill: plain.weak_bg_fill,
            stroke: plain.bg_stroke,
            ink: None,
            faded: dimmed,
        }
    };
    let r = super::groups::joined_chevron(ui, SEND_MENU, height, frame);
    // A hairline between the two parts.
    let line = r.rect.shrink2(Vec2::new(0.0, metrics::SPACE_4));
    let colour = if filled { ink } else { t.border };
    ui.painter().vline(
        line.left(),
        line.y_range(),
        Stroke::new(metrics::HAIRLINE, colour.gamma_multiply(0.5)),
    );
    super::groups::card(&r, SEND_MENU, SEND_MENU_CARD, None, false);
    egui::Popup::menu(&r)
        .style(super::theme::tight_menu)
        .show(|ui| {
            cut_selected_item(ui, snap, selected, actions);
            save_file_item(ui, snap, file, actions);
            put_on_list_item(ui, snap, actions);
        });
}

/// The main part of the Send button, `w` wide.
fn send_main(
    ui: &mut Ui,
    snap: &Snapshot,
    gate: Result<(), &'static str>,
    w: f32,
    t: &Tokens,
    actions: &mut Vec<Action>,
) -> egui::Response {
    let label = send_label(snap);
    // A long plotter name is shortened with "..." so the button keeps its
    // width; its accessible name and its card keep the whole name.
    let room =
        w - super::ICON_SIZE - 2.0 * ui.spacing().button_padding.x - ui.spacing().icon_spacing;
    let shown = fit_text(ui, &label, room);
    let ready = gate.is_ok();
    let (fill, ink) = t.cut_button();
    let tex = if ready {
        super::icons::texture_colored(ui.ctx(), super::icons::Icon::Send, super::ICON_SIZE, ink)
    } else {
        super::icons::texture(ui.ctx(), super::icons::Icon::Send, super::ICON_SIZE)
    };
    let image = egui::Image::from_texture(egui::load::SizedTexture::new(
        tex.id(),
        Vec2::splat(super::ICON_SIZE),
    ));
    let mut button = egui::Button::image_and_text(
        image,
        if ready {
            RichText::new(shown.as_str()).color(ink).strong()
        } else {
            RichText::new(shown.as_str())
        },
    )
    .min_size(Vec2::new(w, metrics::CONTROL))
    // Square where the chevron part joins it.
    .corner_radius(super::groups::main_part_corners(ui));
    if ready {
        button = button.fill(fill).stroke(egui::Stroke::new(1.0, fill));
    }
    let r = ui.add_enabled(ready, button);
    let card = match &snap.plotter {
        Some(p) => {
            let to = format!(" Sends to: {}.", transport_text(&p.transport, snap));
            format!(
                "{} {SEND_KEY_NOTE}",
                crate::ui::groups::with_note(SEND_CARD, &to)
            )
        }
        None => format!("{SEND_CARD} {SEND_KEY_NOTE}"),
    };
    super::groups::card(&r, &label, &card, gate.err(), false);
    settings::set_name(ui, &r, &label);
    if r.clicked() {
        send(snap, actions);
    }
    r
}

/// `text` as it fits in `width` points in the button font (strong, which
/// is the wider of the two looks), shortened at the end with "..." when
/// it does not.
pub fn fit_text(ui: &Ui, text: &str, width: f32) -> String {
    let fits = |t: &str| {
        let font = egui::TextStyle::Button.resolve(ui.style());
        let g = ui
            .painter()
            .layout_no_wrap(t.to_string(), font, egui::Color32::WHITE);
        // Strong text is drawn a touch wider; leave a little room.
        g.size().x * 1.05 <= width
    };
    if fits(text) {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut n = chars.len();
    while n > 1 {
        n -= 1;
        let mut t: String = chars[..n].iter().collect::<String>().trim_end().to_string();
        t.push_str("...");
        if fits(&t) {
            return t;
        }
    }
    "...".to_string()
}

/// What the Send button and the compact Send do: send the job to the
/// plotter the button names (the send folds the test cut card).
pub fn send(snap: &Snapshot, actions: &mut Vec<Action>) {
    actions.push(Action::Send {
        doc_id: snap.doc_id,
        plotter_id: snap.job.plotter_id.clone(),
    });
}

/// The Send key's line in the Send button's card.
pub const SEND_KEY_NOTE: &str = "Key: Cmd+Enter (Ctrl+Enter on Windows and Linux).";

/// Why the Send key did nothing while a field is being typed in.
pub const SEND_KEY_FINISH_TYPING: &str =
    "Finish the value you are typing first: press Enter or Tab, then send.";

/// Why the Send key did nothing outside Prepare.
pub const SEND_KEY_ONLY_IN_CUT: &str =
    "Send works in Prepare. Press Cmd+3 (Ctrl+3) to go there and check the job first.";

/// The legend rows of the planned cut: name and hover card.
pub const LEGEND_CUT: (&str, &str) = (
    "Cut",
    "Solid lines are the cuts of your design. The blade goes down and cuts along them.",
);
/// The two rows that name the tool, for a pen step.
pub const LEGEND_DRAWN: (&str, &str) = (
    "Drawn",
    "Solid lines are the lines of your design. The pen goes down and draws along them.",
);
pub const LEGEND_PEN_TRAVEL: (&str, &str) = (
    "Travel",
    "Dotted lines are where the pen moves up, from the end of one line to the start of the next. Nothing is drawn there.",
);
pub const LEGEND_WEED: (&str, &str) = (
    "Weed box and lines",
    "Dashed blue lines are extra cuts through the waste only, so it peels off easily after the cut.\nThey are the weed box and weed lines. Change them in the Prepare bar's Weeding group.",
);
pub const LEGEND_TRAVEL: (&str, &str) = (
    "Travel",
    "Dotted lines are where the knife moves up, from the end of one cut to the start of the next. Nothing is cut there.",
);

pub const LEGEND_KEPT: (&str, &str) = (
    "Kept",
    "Plain paper is what you keep after cutting: the shapes of a sticker, the sheet of a stencil.\nThe blade never starts or overshoots in it. Each object's Keep setting in Layout decides what is kept.",
);
pub const LEGEND_WASTE: (&str, &str) = (
    "Waste",
    "Hatched areas are waste: the part you throw away after cutting.\nLead-ins, the short moves that turn the blade before a cut, and weed lines only go here.",
);

/// The hatch at the edges, only while there is one.
pub const LEGEND_UNREACHED: (&str, &str) = (
    canvas::UNREACHED_TITLE,
    "Hatched edges of the mat or the roll are where the plotter cannot get to.\nPoint at one to see why.",
);

/// Why the weed row of the legend and the weed path count are dimmed.
pub const WEEDING_OFF: &str = "Weeding is off. Turn it on in the Prepare bar's Weeding group.";

/// Why the kept and waste rows and switches are dimmed on a pen step.
pub const PEN_CUTS_NOTHING: &str =
    "This step draws with a pen. Nothing is cut out, so there is nothing to keep or to throw away.";

/// [`PEN_CUTS_NOTHING`] while the active step draws with a pen.
pub fn kept_why(snap: &Snapshot) -> Option<&'static str> {
    draws(snap).then_some(PEN_CUTS_NOTHING)
}

/// True when the shared sheet is kept (an object set to Stencil or Both
/// with a closed cut): the plan's own rule when the plan is current for
/// `snap`, else the document's guess ([`settings::sheet_kept`]).
pub fn sheet_kept_now(cut: &CutState, snap: &Snapshot) -> bool {
    match (&snap.step_input, cut.job()) {
        (Some(Ok(_)), Some(job)) => job.plan.kept.sheet_kept_besides(|_| false),
        _ => settings::sheet_kept(snap),
    }
}

/// Why the weed row and the weed path count are dimmed, if they are: the step
/// draws with a pen, weeding is off, or an object keeps the sheet so nothing
/// is waste to weed.
pub fn weed_why(snap: &Snapshot, sheet_kept: bool) -> Option<&'static str> {
    if draws(snap) {
        super::cut_bar::pen_why(snap)
    } else if !snap.step().weed.any() {
        Some(WEEDING_OFF)
    } else if sheet_kept {
        Some(settings::SHEET_KEPT_NO_WEEDING)
    } else {
        None
    }
}

/// How a legend sample is drawn.
#[derive(Clone, Copy)]
pub enum LegendSample {
    Solid,
    Dashed,
    Dotted,
    /// A swatch of kept paper.
    Kept,
    /// A swatch of hatched waste.
    Waste,
    /// A swatch of the hatch where the plotter cannot get to.
    Unreached,
    /// A thin line (the head's path in the simulation).
    Thin,
    /// A thick line (the alignment stroke).
    Thick,
    /// A worst spot's ring.
    Ring,
}

/// One legend row: its name and card, its sample, its colour, and why it
/// is dimmed (`None` while it applies).
pub type LegendRow<'a> = ((&'a str, &'a str), LegendSample, Color32, Option<&'a str>);

/// A small legend of the Path view: a short line of each kind, drawn on
/// the mat colour with the canvas's own strokes and colours. The weed row
/// is dimmed, with the reason, while weeding is off, and the kept and waste
/// rows while the step draws with a pen. `hatched` adds the row of the
/// edges the plotter cannot get to.
fn legend(ui: &mut Ui, snap: &Snapshot, job: &JobResult, hatched: bool, t: &Tokens) {
    use LegendSample as S;
    let mat = canvas::mat_rgb(snap);
    let contrast = canvas::rgb(canvas::contrast_colour(mat));
    let weed_why = weed_why(snap, job.plan.kept.sheet_kept_besides(|_| false));
    let kept_why = kept_why(snap);
    let (line, travel) = if draws(snap) {
        (LEGEND_DRAWN, LEGEND_PEN_TRAVEL)
    } else {
        (LEGEND_CUT, LEGEND_TRAVEL)
    };
    let mut rows = vec![
        (line, S::Solid, canvas::rgb(canvas::cut_colour(mat)), None),
        (LEGEND_WEED, S::Dashed, canvas::weed_rgb(mat, t), weed_why),
        (
            travel,
            S::Dotted,
            plan_colour(plan_look(PlanLine::Travel), (contrast, contrast, contrast)),
            None,
        ),
        (LEGEND_KEPT, S::Kept, t.kept_paper, kept_why),
        (
            LEGEND_WASTE,
            S::Waste,
            super::kept::hatch_colour(mat, t),
            kept_why,
        ),
    ];
    if hatched {
        let ink = canvas::strip_ink(contrast);
        rows.push((LEGEND_UNREACHED, S::Unreached, ink, None));
    }
    legend_rows(ui, mat, contrast, &rows);
}

/// Draws legend rows on the mat colour `mat`; `contrast` is the mat's
/// contrast colour.
pub fn legend_rows(ui: &mut Ui, mat: [u8; 3], contrast: Color32, rows: &[LegendRow]) {
    ui.scope(|ui| legend_lines(ui, mat, contrast, rows));
}

/// [`legend_rows`] as data lines: one text line high, ROW_GAP apart.
fn legend_lines(ui: &mut Ui, mat: [u8; 3], contrast: Color32, rows: &[LegendRow]) {
    let line = metrics::line_height(ui, &metrics::body());
    ui.spacing_mut().interact_size.y = line;
    for &((name, hint), sample, colour, why) in rows {
        let on = why.is_none();
        // A dimmed row fades its sample like egui fades a disabled label.
        let fade = if on { 1.0 } else { 0.4 };
        let colour = colour.gamma_multiply(fade);
        ui.horizontal(|ui| {
            let (rect, r) = ui.allocate_exact_size(metrics::LEGEND_SWATCH, Sense::hover());
            let p = ui.painter();
            p.rect_filled(rect, 3.0, canvas::rgb(mat).gamma_multiply(fade));
            let line = [
                rect.left_center() + Vec2::new(5.0, 0.0),
                rect.right_center() - Vec2::new(5.0, 0.0),
            ];
            match sample {
                LegendSample::Solid => {
                    p.line_segment(line, Stroke::new(1.5, colour));
                }
                LegendSample::Thin => {
                    p.line_segment(line, Stroke::new(1.0, colour));
                }
                LegendSample::Thick => {
                    p.line_segment(line, Stroke::new(3.0, colour));
                }
                LegendSample::Dashed => {
                    let look = plan_look(PlanLine::Weed);
                    plan_stroke(p, &line, look, colour, look.width);
                }
                LegendSample::Dotted => {
                    let look = plan_look(PlanLine::Travel);
                    plan_stroke(p, &line, look, colour, look.width);
                }
                LegendSample::Ring => {
                    p.circle_stroke(rect.center(), 5.5, Stroke::new(2.0, colour));
                }
                LegendSample::Kept => {
                    // Outlined, so paper reads on a paper mat too.
                    p.rect(
                        rect.shrink(3.0),
                        2.0,
                        colour,
                        Stroke::new(1.0, contrast.gamma_multiply(0.35)),
                        egui::StrokeKind::Inside,
                    );
                }
                LegendSample::Waste => {
                    super::kept::hatch(p, rect.shrink(3.0), colour);
                }
                LegendSample::Unreached => {
                    let r = rect.shrink(3.0);
                    canvas::hatch_strip(p, r, r.min, colour);
                }
            }
            super::groups::card(&r, name, hint, why, false);
            ui.add_space(metrics::SPACE_8);
            let l = ui.add_enabled(on, egui::Label::new(name));
            super::groups::card(&l, name, hint, why, false);
        });
        ui.add_space(metrics::ROW_GAP);
    }
}

/// The card of the Notes title in Details.
pub const SEND_NOTES_HINT: &str = "The notes you keep with this project, right before you cut, so nothing is forgotten. Edit them in Layout, under Objects.";

/// The project's notes in Details, under a "Notes" title. Nothing shows
/// when the project has no notes.
fn send_notes(ui: &mut Ui, snap: &Snapshot, t: &Tokens) {
    let notes = snap.notes.trim();
    if notes.is_empty() {
        return;
    }
    sub_title(ui, "Notes", SEND_NOTES_HINT, t);
    egui::Frame::new()
        .fill(t.surface)
        .corner_radius(t.radius)
        .inner_margin(metrics::CARD_PAD)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(snap.notes.trim_end()).wrap());
        });
}

// ---------------------------------------------------------------- canvas

/// The mat with the toolpaths on top. Only pan and zoom: Prepare edits nothing.
/// The cuts of the last plan, faded, while the plan of the latest change
/// is built. No order numbers, starts or travel: they may be gone.
fn draw_previous(painter: &egui::Painter, view: &CanvasView, job: &JobResult, colour: Color32) {
    let stroke = Stroke::new(1.0, colour.gamma_multiply(0.35));
    for tp in &job.plan.toolpaths {
        let points: Vec<Pos2> = tp.points.iter().map(|p| view.mm_to_screen(*p)).collect();
        if points.len() > 1 {
            painter.add(super::lines::line(points, false, stroke));
        }
    }
}

/// The cut lines of another step's plan, under the active step's: each in
/// its step's colour, without travel or order marks (those belong to the
/// plan shown). Weed paths follow the Show group.
fn draw_step_lines(
    painter: &egui::Painter,
    view: &CanvasView,
    job: &JobResult,
    (contrast, weed): (Color32, Color32),
    steps: &HashMap<u64, (Color32, bool)>,
    show: CutShow,
) {
    for tp in job.cut_toolpaths() {
        if tp.kind == flatcraft_path::ToolpathKind::Weed && !show.weed {
            continue;
        }
        let Some((ink, _)) = steps.get(&tp.source.object.0).copied() else {
            continue;
        };
        let look = plan_look(flatcraft_engine::preview::plan_line(tp.kind));
        let colour = plan_colour(look, (contrast, ink, weed));
        let pts = screen_polyline(view, &tp.points);
        plan_stroke(painter, &pts, look, colour, look.width);
    }
}

/// Where the cut puts object `id` ([`Snapshot::place`]): mirrored across its
/// line, then moved to the origin of the roll. `None` where it lies as in
/// Layout.
pub fn placed_at(snap: &Snapshot, id: u64) -> Option<kurbo::Affine> {
    let id = flatcraft_core::document::ObjectId(id);
    let axis = snap.place.flip.as_ref().and_then(|f| f.axes.get(&id));
    let flip = axis.map(|x| kurbo::Affine::new([-1.0, 0.0, 0.0, 1.0, 2.0 * x, 0.0]));
    let moved = snap.place.start.map(|s| kurbo::Affine::translate(s.by));
    match (flip, moved) {
        (Some(flip), Some(moved)) => Some(moved * flip),
        (flip, moved) => flip.or(moved),
    }
}

/// The edge of the roll where the cut begins, across the roll as far as there
/// is material the plotter gets to, and the corner of the origin on it, in mm.
/// `None` on a mat, outside Prepare, on an export (the other app says where it
/// cuts) and for a job that is too large, which is not sent.
pub fn start_line(snap: &Snapshot) -> Option<(kurbo::Line, kurbo::Point)> {
    use flatcraft_engine::start::{Edge, Stay};
    let hidden = matches!(
        snap.start_stay,
        Some(Stay::Mat | Stay::Export | Stay::TooLarge(_))
    );
    if hidden || !snap.in_prepare {
        return None;
    }
    let (roll, plotter) = (snap.roll?, snap.plotter.as_ref()?);
    let y = match roll.edge {
        Edge::Top => 0.0,
        Edge::Bottom => roll.length_mm,
    };
    let x = if plotter.axis.mirror_x {
        roll.width_mm
    } else {
        0.0
    };
    let (x0, x1) = snap.unreached().map_or((0.0, roll.width_mm), |u| {
        let inside = |x: f64| x.clamp(0.0, roll.width_mm);
        (inside(u.body.x0), inside(u.body.x1))
    });
    let line = kurbo::Line::new((x0, y), (x1, y));
    Some((line, kurbo::Point::new(x, y)))
}

/// What the card of the start line says.
fn start_line_card(snap: &Snapshot) -> String {
    use flatcraft_engine::start::Stay;
    if let Some(why) = snap.start_stay.and_then(Stay::why) {
        return format!("{START_DOT} {why}");
    }
    let Some(start) = &snap.place.start else {
        return format!("{START_DOT} {}", super::cut_bar::START_GAP_OFF);
    };
    let place = if start.moves() {
        MOVED_CARD
    } else {
        NOT_MOVED_CARD
    };
    format!("{place} {DRAG_CARD}")
}

/// The height of the band at the start of a roll, at every zoom.
const BAND_H: f32 = metrics::SPACE_12;
/// The room from one arrow of the band to the next, counted from the origin.
const BAND_PITCH: f32 = 22.0;
/// Half the width and half the height of an arrow.
const BAND_ARROW: Vec2 = Vec2::new(5.0, 2.5);
/// With fewer arrows than this the band has none.
const BAND_MIN_ARROWS: usize = 3;
/// The dot at the origin.
const ORIGIN_DOT: f32 = 5.0;

/// How near a dragged distance snaps to 0 and to the default, mm.
const SNAP_MM: f64 = 2.0;
/// How far along the feed the pointer is away before the band goes with it.
const PULL_FROM: f32 = metrics::SPACE_4;

/// The band at the start of the roll while it is held: only it moves, and
/// the project gets the distance when it is let go.
#[derive(Debug, Clone, PartialEq)]
pub struct StartDrag {
    doc_id: u64,
    doc_rev: u64,
    /// Where the pointer took it, points.
    from: f32,
    /// The distance it stood at then, mm.
    base: f64,
    /// The default distance, mm.
    default: f64,
    /// The project's own distance then.
    own: Option<f64>,
    /// Where it stands now, mm.
    at: f64,
    /// The pointer is away from where it took the band, along the feed. Else
    /// it is a press, a long one, which is a drag for egui too, or a drag
    /// there and back: the band stands where it was.
    moved: bool,
}

impl StartDrag {
    /// Takes the band where it stands: at the distance the project asks for,
    /// or where a job without room for that starts.
    fn new(snap: &Snapshot, from: f32) -> Option<Self> {
        let start = snap.place.start?;
        let default = f64::from_bits(snap.roll_gap);
        let (along, _) = flatcraft_engine::start::wanted(&snap.job, default);
        let base = along.min(start.along_mm);
        Some(Self {
            doc_id: snap.doc_id,
            doc_rev: snap.doc_rev,
            from,
            base,
            default,
            own: snap.job.start_gap_mm,
            at: base,
            moved: false,
        })
    }

    /// The pointer is `points` out of the roll from where it took the band,
    /// at `px_per_mm`: to whole millimetres, and to 0 or the default when
    /// that is near.
    fn pull(&mut self, points: f32, px_per_mm: f32) {
        self.moved = points.abs() >= PULL_FROM;
        if !self.moved {
            self.at = self.base;
            return;
        }
        let mm = f64::from(points / px_per_mm);
        let max = flatcraft_engine::start::MAX_START_GAP_MM;
        let at = (self.base + mm).round().clamp(0.0, max);
        let to = |target: f64| (at - target).abs();
        self.at = if to(self.default) <= SNAP_MM && to(self.default) <= at {
            self.default
        } else if at <= SNAP_MM {
            0.0
        } else {
            at
        };
    }

    /// The project's own distance as it stands, `None` for the default.
    pub fn gap(&self) -> Option<f64> {
        if !self.moved {
            return self.own;
        }
        (self.at != self.default).then_some(self.at)
    }

    /// How far it is from where it was taken, out of the roll, mm.
    fn moved_mm(&self) -> f64 {
        self.at - self.base
    }
}

/// The roll while the band at its start is held: it reaches up to the band.
/// More room is plain, the vinyl that is added.
struct HeldRoll {
    roll: Option<flatcraft_engine::roll::RollExtent>,
    /// The snapshot's area on that roll.
    area: Option<kurbo::Rect>,
    /// A roll is counted from the top of the canvas on. Where the start is
    /// up there, the view of the roll moves with it.
    view: CanvasView,
}

impl HeldRoll {
    fn of(snap: &Snapshot, view: &CanvasView, drag: Option<&StartDrag>) -> Self {
        let mut out = Self {
            roll: snap.roll,
            area: snap.area,
            view: *view,
        };
        let (Some(drag), Some(roll)) = (drag, &mut out.roll) else {
            return out;
        };
        let more = drag.moved_mm();
        roll.length_mm += more;
        roll.used.y1 += more;
        if let Some(area) = &mut out.area {
            area.y1 += more;
        }
        if roll.edge == flatcraft_engine::start::Edge::Top {
            out.view.offset.y -= more as f32 * view.px_per_mm;
        }
        out
    }
}

/// Where the band at the start of the roll lies on the screen.
struct StartBand {
    band: Rect,
    /// The start line, on the roll's side of the band.
    ends: [Pos2; 2],
    /// The origin.
    dot: Pos2,
    /// Above the roll, else below it.
    above: bool,
    /// The canvas without its rulers.
    inner: Rect,
    /// Brighter: the pointer is on it and can drag it, or does.
    bright: bool,
}

impl StartBand {
    /// The band on the canvas `rect`, moved by `drag`; `None` where there is
    /// no start.
    fn of(
        rect: Rect,
        view: &CanvasView,
        snap: &Snapshot,
        drag: Option<&StartDrag>,
    ) -> Option<Self> {
        let (line, dot) = start_line(snap)?;
        let above = snap
            .roll
            .is_some_and(|r| r.edge == flatcraft_engine::start::Edge::Top);
        // Out of the roll: up from its top edge, down from its end.
        let out = if above { -1.0 } else { 1.0 };
        let moved = drag.map_or(0.0, |d| d.moved_mm() as f32) * view.px_per_mm * out;
        let there = |p| view.mm_to_screen(p) + Vec2::new(0.0, moved);
        let ends = [there(line.p0), there(line.p1)];
        let dot = there(dot);
        let band = Rect::from_two_pos(ends[0], Pos2::new(ends[1].x, dot.y + out * BAND_H));
        let inner = Rect::from_min_max(rect.min + Vec2::splat(canvas::RULER), rect.max);
        Some(Self {
            band,
            ends,
            dot,
            above,
            inner,
            bright: false,
        })
    }

    fn in_view(&self) -> bool {
        self.inner.intersects(self.band)
    }

    /// Where a text of `size` stands that begins at `x`: beyond the band, and
    /// on the roll where the view has no room there. Never over the band and
    /// the dot, always inside the canvas.
    fn beside(&self, x: f32, size: Vec2) -> Rect {
        let y = self.dot.y;
        let room = self.inner.shrink(metrics::SPACE_8);
        let beyond = BAND_H + metrics::SPACE_4;
        let (over, under) = if self.above {
            (y - beyond - size.y, y + metrics::SPACE_8)
        } else {
            (y - metrics::SPACE_8 - size.y, y + beyond)
        };
        let over_it = if self.above {
            over >= room.top()
        } else {
            under + size.y > room.bottom()
        };
        let top = if over_it { over } else { under };
        let at = Pos2::new(
            x.min(room.right() - size.x).max(room.left()),
            top.min(room.bottom() - size.y).max(room.top()),
        );
        Rect::from_min_size(at, size)
    }

    /// Where the words of a line `size` large stand: beside the dot.
    fn words(&self, size: Vec2) -> Rect {
        let x = if self.dot.x > self.ends[0].x {
            self.dot.x - size.x
        } else {
            self.dot.x
        };
        self.beside(x, size)
    }
}

/// The words at the start: of the roll, where the machine knows where the
/// roll comes from.
fn start_text(snap: &Snapshot) -> &'static str {
    let known = snap.choice.machine.is_some()
        && (snap.plotter.as_ref())
            .and_then(flatcraft_engine::start::RollFrom::of)
            .is_some();
    if known {
        START_LINE
    } else {
        START_LINE_UNKNOWN
    }
}

fn start_words(painter: &egui::Painter, snap: &Snapshot, t: &Tokens) -> Arc<egui::Galley> {
    painter.layout_no_wrap(start_text(snap).into(), metrics::small(), t.text)
}

/// Band, words and dot under the pointer: the card, the menu of a right
/// click, and the drag that sets the distance. Returns whether the band
/// lights up.
fn start_grip(
    ui: &Ui,
    painter: &egui::Painter,
    (snap, roll): (&Snapshot, Option<&Roll>),
    st: &mut CutState,
    t: &Tokens,
    actions: &mut Vec<Action>,
) -> bool {
    let rect = st.canvas_rect;
    let b = StartBand::of(rect, &st.view, snap, st.start_drag.as_ref());
    let b = b.filter(|b| st.start_drag.is_some() || b.in_view());
    let Some(b) = b else {
        st.start_drag = None;
        return false;
    };
    let drags = snap.place.start.is_some();
    // No stop for Tab: all of it has another place.
    let sense = if drags {
        Sense::CLICK | Sense::DRAG
    } else {
        Sense::CLICK
    };
    let part = |r: Rect| {
        let r = r.intersect(b.inner);
        if r.is_positive() {
            r
        } else {
            Rect::from_min_size(b.inner.min, Vec2::ZERO)
        }
    };
    let id = ui.scope_id().with("flatcraft-start-line");
    let words = part(b.words(start_words(painter, snap, t).size()));
    let words = ui.interact(words, id, sense);
    if st.start_drag.is_none() {
        words.widget_info(|| {
            egui::WidgetInfo::labeled(egui::accesskit::Role::Label, true, start_text(snap))
        });
    }
    let band = ui.interact(part(b.band), id.with("band"), sense);
    let dot = Rect::from_center_size(b.dot, Vec2::splat(2.0 * ORIGIN_DOT + metrics::SPACE_2));
    let dot = ui.interact(part(dot), id.with("dot"), sense);
    let on_band = band.union(dot);
    let grip = on_band.union(words.clone());

    let was_held = st.start_drag.is_some();
    if drags
        && grip.drag_started_by(egui::PointerButton::Primary)
        && let Some(from) = ui.input(|i| i.pointer.press_origin())
    {
        st.start_drag = StartDrag::new(snap, from.y);
    }
    if let Some(drag) = &mut st.start_drag {
        let (_, escape) = super::calc::keys(ui.ctx());
        let stale = (drag.doc_id, drag.doc_rev) != (snap.doc_id, snap.doc_rev);
        if let Some(p) = ui.input(|i| i.pointer.latest_pos()) {
            let out = if b.above { -1.0 } else { 1.0 };
            drag.pull((p.y - drag.from) * out, st.view.px_per_mm);
        }
        if escape || stale || !drags {
            st.start_drag = None;
        } else if grip.drag_stopped_by(egui::PointerButton::Primary) {
            let gap = drag.gap();
            if gap != snap.job.start_gap_mm {
                actions.push(Action::run(
                    snap.doc_id,
                    super::cut_bar::SET_START,
                    serde_json::json!({ "distance_mm": gap }),
                ));
                st.hold_job = Some((snap.doc_id, snap.doc_rev));
            }
            st.start_drag = None;
        } else if !grip.dragged() {
            st.start_drag = None;
        }
    }
    let held = st.start_drag.is_some();
    if !held {
        // It lies over the canvas, which still scrolls under it and pans
        // with the other buttons.
        canvas::scroll_over(ui, &grip, &mut st.view);
        if grip.dragged() && !ui.input(|i| i.pointer.primary_down()) {
            st.view.offset += grip.drag_delta();
        }
        let card = start_line_card(snap);
        super::groups::card(&words, start_text(snap), &card, None, false);
        // As wide as the canvas, so its card opens at the pointer.
        super::groups::card_at_pointer(&on_band, start_text(snap), &card, None, !b.above);
    }
    // A right click while it is held only gives up.
    if !was_held {
        grip.context_menu(|ui| start_menu(ui, snap, roll, actions));
    }
    let bright = held || drags && grip.hovered();
    if bright {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }
    bright
}

/// "Distance: 5 mm (default)", in the menu of the band.
pub fn default_gap(mm: f64) -> String {
    format!("Distance: {} mm (default)", super::tools::trim_number(mm))
}

/// Its card, and why it is dimmed.
pub const DEFAULT_GAP_CARD: &str = "Puts back your default from Settings > Jobs. A project keeps the distance you drag the band to or type in the Machine list.";
pub const DEFAULT_GAP_NOW: &str = "The job has this distance already.";

/// The menu of a right click on the band: the switch, the default distance,
/// and where the roll comes from on a machine that takes only rolls.
/// Everything in it has another place too.
fn start_menu(ui: &mut Ui, snap: &Snapshot, roll: Option<&Roll>, actions: &mut Vec<Action>) {
    use super::cut_bar::{SET_START, START, START_GAP_OFF, start_card, tick};
    use super::machines::roll;
    super::theme::cut_selection(ui.visuals_mut());
    ui.set_min_width(190.0);
    let on = snap.job.start_at_origin;
    let mut entry = |ui: &mut Ui, ticked, name: &str, card: &str, why: Option<&str>, action| {
        let text = (tick(ui, ticked), name.to_string());
        let r = ui.add_enabled(why.is_none(), egui::Button::selectable(ticked, text));
        settings::set_name(ui, &r, name);
        super::groups::card(&r, name, card, why, true);
        if r.clicked() {
            actions.push(action);
            ui.close();
        }
    };
    let set = |params| Action::run(snap.doc_id, SET_START, params);
    let turn = set(serde_json::json!({ "on": !on }));
    entry(ui, on, START, &start_card(snap), None, turn);
    let name = default_gap(f64::from_bits(snap.roll_gap));
    let why = if !on {
        Some(START_GAP_OFF)
    } else {
        snap.job.start_gap_mm.is_none().then_some(DEFAULT_GAP_NOW)
    };
    let default = set(serde_json::json!({ "distance_mm": null }));
    entry(ui, false, &name, DEFAULT_GAP_CARD, why, default);
    let Some(r) = roll else { return };
    ui.separator();
    for from in roll::BOTH {
        let turn = Action::TurnRoll(r.machine.clone(), from);
        let name = roll::entry(from);
        entry(ui, from == r.now, name, roll::ROLL_CARD, r.why, turn);
    }
}

/// Draws the band at the start of the roll with its arrows the way the roll
/// goes on, and the exact edge. Under the objects and the plan: at distance 0
/// their numbers and start marks reach over it.
fn draw_start_band(painter: &egui::Painter, b: &StartBand, t: &Tokens) {
    let out = if b.above { -1.0 } else { 1.0 };
    painter.rect_filled(b.band, 0.0, band_colour(b, t));
    draw_band_arrows(painter, b.band, b.dot.x, out, t);
    // The edge itself, on the band's side of it.
    let y = b.dot.y + out * metrics::HAIRLINE / 2.0;
    let edge = [Pos2::new(b.ends[0].x, y), Pos2::new(b.ends[1].x, y)];
    painter.line_segment(edge, Stroke::new(metrics::HAIRLINE, t.start_band_ink));
}

/// Draws the dot at the origin and, beyond the band, the words, over the
/// plan. While the band is held its distance stands there instead, large and
/// at the pointer.
fn draw_start_words(
    ui: &Ui,
    painter: &egui::Painter,
    b: &StartBand,
    (snap, drag): (&Snapshot, Option<&StartDrag>),
    t: &Tokens,
) {
    let ring = Stroke::new(metrics::SPACE_2, t.start_band_ink);
    let yellow = band_colour(b, t);
    painter.circle(b.dot, ORIGIN_DOT, yellow, ring);
    let Some(drag) = drag else {
        // Readable on the roll too, where a zoomed view pushes them there.
        let galley = start_words(painter, snap, t);
        let words = b.words(galley.size());
        painter.rect_filled(words.expand(metrics::SPACE_2), 0.0, t.bg);
        painter.galley(words.min, galley, t.text);
        return;
    };
    let text = format!("{} mm", super::tools::trim_number(drag.at));
    let galley = painter.layout_no_wrap(text.clone(), metrics::heading(), t.start_band_ink);
    let pad = Vec2::new(metrics::SPACE_8, metrics::SPACE_2);
    let size = galley.size() + 2.0 * pad;
    let x = ui
        .input(|i| i.pointer.latest_pos())
        .map_or(b.dot.x, |p| p.x);
    let plate = b.beside(x - size.x / 2.0, size);
    painter.rect(
        plate,
        t.radius,
        yellow,
        Stroke::new(metrics::HAIRLINE, t.start_band_ink),
        egui::StrokeKind::Inside,
    );
    painter.galley(plate.min + pad, galley, t.start_band_ink);
    let id = ui.scope_id().with("flatcraft-start-distance");
    ui.interact(plate, id, Sense::hover())
        .widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Label, true, &text));
}

/// The yellow of the band, a little brighter while it can be dragged.
fn band_colour(b: &StartBand, t: &Tokens) -> Color32 {
    if b.bright {
        t.start_band.lerp_to_gamma(Color32::WHITE, 0.35)
    } else {
        t.start_band
    }
}

/// The arrows on `band`, against `out`: into the roll. They are counted from
/// the origin at `from`, so they lie still on the roll while the view moves,
/// and only whole ones in view are drawn. A narrow band has none.
fn draw_band_arrows(painter: &egui::Painter, band: Rect, from: f32, out: f32, t: &Tokens) {
    let to_far_end = if from > band.left() { -1.0 } else { 1.0 };
    let fit = ((band.width() - BAND_ARROW.x) / BAND_PITCH)
        .floor()
        .max(0.0) as usize;
    if fit < BAND_MIN_ARROWS {
        return;
    }
    // How far from the origin the view reaches.
    let clip = painter.clip_rect().expand(BAND_ARROW.x);
    let (a, b) = (
        (clip.left() - from) * to_far_end,
        (clip.right() - from) * to_far_end,
    );
    let first = (a.min(b) / BAND_PITCH).ceil().max(1.0) as usize;
    let last = ((a.max(b) / BAND_PITCH).floor().max(0.0) as usize).min(fit);
    let ink = Stroke::new(metrics::SPACE_2, t.start_band_ink);
    let y = band.center().y + out * metrics::HAIRLINE / 2.0;
    for i in first..=last {
        let x = from + to_far_end * i as f32 * BAND_PITCH;
        let foot = y + out * BAND_ARROW.y;
        let points = vec![
            Pos2::new(x - BAND_ARROW.x, foot),
            Pos2::new(x, y - out * BAND_ARROW.y),
            Pos2::new(x + BAND_ARROW.x, foot),
        ];
        painter.add(super::lines::line(points, false, ink));
    }
}

/// The words at the start line.
pub const START_LINE: &str = "Start of the roll";
/// The words where the machine does not say where the roll comes from.
pub const START_LINE_UNKNOWN: &str = "The cut starts here";
/// The card of the start line when the job lies elsewhere than in Layout.
pub const MOVED_CARD: &str = "The cut starts at the dot. FlatCraft moved your job there, so it lies elsewhere than in Layout.\nTurn off Start at the origin beside the Mat to cut it where Layout shows it.";
/// The card of the start line when the job lies as in Layout.
pub const NOT_MOVED_CARD: &str =
    "The cut starts at the dot. Your job is cut where Layout shows it.";

/// Added to it where the band can be dragged.
pub const DRAG_CARD: &str = "Drag the line to change the room.";

/// What the card says before anything is cut, with the reason after it.
const START_DOT: &str = "The cut starts at the dot.";

fn cut_canvas(
    ui: &mut Ui,
    rect: Rect,
    snap: &Snapshot,
    (st, earlier): (&mut CutState, &mut super::earlier::EarlierUi),
    t: &Tokens,
    (show_grid, show_material_colours, roll): (bool, bool, Option<&Roll>),
    actions: &mut Vec<Action>,
) {
    st.canvas_rect = rect;
    if st.view_doc != Some(snap.doc_id) {
        st.view_doc = Some(snap.doc_id);
        st.fit_pending = true;
    }
    // Another start puts the job somewhere else: the view goes with it. The
    // one a drag set leaves the job where it is on the screen.
    let start = snap.place.start.map(|s| (s.by, s.length_mm));
    let hold = st
        .hold_job
        .take_if(|then| *then != (snap.doc_id, snap.doc_rev))
        .is_some_and(|(doc, _)| doc == snap.doc_id);
    // The other end of the roll: what stands beside it needs its room there.
    let edge = snap.roll.map(|r| r.edge);
    if std::mem::replace(&mut st.view_edge, edge) != edge {
        st.fit_pending = true;
    }
    if st.view_start != start {
        match (st.view_start, start) {
            (Some((then, _)), Some((now, _))) if hold => {
                let by = (now - then) * f64::from(st.view.px_per_mm);
                st.view.offset -= Vec2::new(by.x as f32, by.y as f32);
            }
            _ => st.fit_pending = true,
        }
        st.view_start = start;
    }
    // The folded panel's Send lies over the lower end. A job that starts
    // there keeps clear of it, unless the person moved the view.
    let send = start_line(snap)
        .and(snap.roll)
        .filter(|r| r.edge == flatcraft_engine::start::Edge::Bottom)
        .and(st.compact_send_rect);
    if let Some((view, over)) = st.view_fitted
        && over != send.is_some()
        && view == st.view
    {
        st.fit_pending = true;
    }
    if st.fit_pending {
        if let Some(m) = &snap.mat {
            let mut room = canvas::fit_rect(rect);
            if let Some(send) = send {
                room.max.y = room.max.y.min(send.top() - metrics::SPACE_8);
            }
            // The band at the start and its words stand beyond the roll.
            if start_line(snap).is_some() {
                match snap.roll.map(|r| r.edge) {
                    Some(flatcraft_engine::start::Edge::Top) => room.min.y += metrics::SPACE_24,
                    _ => room.max.y -= metrics::SPACE_24,
                }
            }
            st.view = CanvasView::fit(snap.view_rect(m), room);
            st.view_fitted = Some((st.view, send.is_some()));
        }
        st.fit_pending = false;
    }
    let resp = ui.interact(
        rect,
        ui.scope_id().with("flatcraft-cut-canvas"),
        Sense::drag(),
    );
    // The view stands still while the band is held.
    if st.start_drag.is_none() {
        canvas::navigate(ui, &resp, &mut st.view);
    }
    let painter = ui.painter_at(rect);
    let bright = start_grip(ui, &painter, (snap, roll), st, t, actions);
    let view = st.view;
    let HeldRoll {
        roll,
        area,
        view: roll_view,
    } = HeldRoll::of(snap, &view, st.start_drag.as_ref());
    let media = canvas::media_of(snap);
    if st.start_drag.is_none() {
        canvas::strip_card(&resp, rect, &view, &media, true);
    }
    // The legend stands in the panel, which is drawn before.
    let hatched = media.hatched(rect, &view);
    if std::mem::replace(&mut st.hatched, hatched) != hatched {
        ui.ctx().request_repaint();
    }
    let (mat_rgb, contrast) =
        canvas::draw_mat(&painter, rect, snap, roll, &roll_view, show_grid, t);
    // What is on the sheet already, under everything else.
    earlier.paint(&painter, &view, mat_rgb, &snap.earlier);
    let sim_view = st.sim_view;
    // Kept material and waste, under everything the plan draws, unless
    // the Show group hides it (the simulation always shows it). A pen cuts
    // nothing out: a hatched mat would say that all of it is waste.
    let kept = (st.show.kept || sim_view) && !draws(snap);
    if let (Some(job), Some(area), true) = (st.job(), snap.area, kept) {
        let sheet = canvas::on_the_roll(&painter, &view, snap);
        // Where the held band cuts the roll off, the picture ends too.
        let sheet = match (&st.start_drag, roll) {
            (Some(_), Some(r)) => {
                let all = kurbo::Rect::new(0.0, 0.0, r.width_mm, r.length_mm);
                let clip = sheet.clip_rect();
                sheet.with_clip_rect(clip.intersect(roll_view.rect_to_screen(all)))
            }
            _ => sheet,
        };
        st.kept
            .draw(ui.ctx(), &sheet, &view, &job, area, mat_rgb, t);
    }
    let band = StartBand::of(rect, &view, snap, st.start_drag.as_ref())
        .filter(StartBand::in_view)
        .map(|b| StartBand { bright, ..b });
    if let Some(band) = &band {
        draw_start_band(&painter, band, t);
    }
    let layer = canvas::ObjectLayer::UnderToolpaths;
    let strengths = canvas::Strengths::new(snap, t, layer, &[], |_| false);
    // The steps' material colours, where the cut puts the shapes. Not in
    // the simulation: a fill would hide which part is kept.
    if show_material_colours && !sim_view {
        let fills = canvas::material_fills_of(snap, &strengths, &[], &mut st.fills, |id| {
            placed_at(snap, id)
        });
        canvas::draw_material_fills(&painter, &view, &fills, &mut st.fills.painted);
    }
    let job = st.job();
    // While the plan of the latest change is built, the last plan shows
    // faded under a note; it never counts. The simulation shows its own.
    let previous = match &st.previous {
        Some(Ok(prev)) if job.is_none() && st.planning() && !sim_view => Some(prev.clone()),
        _ => None,
    };
    let mut note = None;
    if let Some(prev) = &previous {
        // Never at another place than the objects, and never the other way
        // round: a mirror can leave the box, and so the start, as it was.
        let now = match &snap.step_input {
            Some(Ok(input)) => input.cut_mirror,
            _ => None,
        };
        if prev.start == snap.place.start && prev.cut_mirror == now {
            draw_previous(&painter, &view, prev, contrast);
        }
        note = Some(PLANNING);
    }
    let faded = if job.is_some() { 0.3 } else { 1.0 };
    // The toolpaths on top are the cut; under them the objects show as
    // drawn, so the two read apart. They lie where the cut puts them.
    canvas::draw_objects(
        &painter,
        snap,
        &view,
        t,
        mat_rgb,
        faded,
        layer,
        &strengths,
        &[],
        |id| placed_at(snap, id),
        None,
    );
    // The test numbers, to read the guide against; never in the
    // simulation, which shows only what the knife does.
    if !sim_view {
        canvas::draw_pattern_numbers(&painter, snap, &view, true, None, |id| placed_at(snap, id));
    }
    if !sim_view && snap.several_steps() {
        let key = snap.estimate_key();
        let inks = step_inks(snap, t, mat_rgb);
        for plan in st.estimates.other_plans(&key, snap.active_step.0) {
            draw_step_lines(
                &painter,
                &view,
                plan,
                (contrast, canvas::weed_rgb(mat_rgb, t)),
                &inks,
                st.show,
            );
        }
    }
    if sim_view {
        sim_canvas(ui, &painter, rect, snap, st, t, (mat_rgb, contrast));
    } else if let Some(job) = &job {
        let visible = st.visible_toolpaths();
        let crowded = draw_toolpaths(
            &painter,
            &view,
            rect,
            (&job.plan.toolpaths, job.plan.home),
            visible,
            (
                contrast,
                canvas::rgb(canvas::cut_colour(mat_rgb)),
                (
                    canvas::weed_rgb(mat_rgb, t),
                    weed_look(std::iter::once(&job.plan.toolpaths[..]), &view),
                ),
            ),
            &step_inks(snap, t, mat_rgb),
            &mut st.labels,
            CutShow {
                // It runs to the origin of before.
                travel: st.show.travel && st.start_drag.is_none(),
                ..st.show
            },
            band.as_ref().map(|b| (b.band, band_colour(b, t), t)),
        );
        if crowded {
            // Above the notices while they show there, so both stay
            // readable, and always inside the canvas.
            let galley = canvas::note_galley(&painter, rect, ZOOM_HINT, t);
            let size = canvas::note_size(&galley);
            let at =
                rect.left_bottom() + Vec2::new(canvas::RULER + metrics::SPACE_8, -metrics::SPACE_8);
            let hint =
                egui::Rect::from_min_max(at - Vec2::new(0.0, size.y), at + Vec2::new(size.x, 0.0));
            let at = match super::toasts::stack_rect(ui.ctx()) {
                Some(n) if n.intersects(hint) => egui::pos2(at.x, n.top() - metrics::SPACE_8),
                _ => at,
            };
            let lowest_top = rect.top() + canvas::RULER + metrics::SPACE_8 + size.y;
            let at = egui::pos2(
                at.x,
                at.y.max(lowest_top).min(rect.bottom() - metrics::SPACE_8),
            );
            canvas::note_at(&painter, at - Vec2::new(0.0, size.y), galley, t);
        }
    }
    canvas::draw_area(&painter, snap, area, &roll_view, t, contrast);
    let mut earlier_note = None;
    if !sim_view {
        let place = |id| placed_at(snap, id);
        super::earlier::mark_too_near(&painter, snap, &view, t.warn, place);
        earlier_note = snap.earlier.note();
    }
    if let Some(text) = note.or(earlier_note.as_deref()) {
        // Over the objects, which may lie at the top left too.
        canvas::draw_note(&painter, rect, text, t);
    }
    if let Some(band) = &band {
        draw_start_words(ui, &painter, band, (snap, st.start_drag.as_ref()), t);
    }
    let unreached = snap.unreached();
    canvas::draw_rulers(&painter, rect, &view, unreached.as_ref(), t);
}

/// The simulation view on the canvas: the simulation of the current state
/// up to the timeline's time with its worst spots ringed, or the one
/// before faded under a note while it runs.
fn sim_canvas(
    ui: &Ui,
    painter: &egui::Painter,
    rect: Rect,
    snap: &Snapshot,
    st: &mut CutState,
    t: &Tokens,
    (mat, contrast): ([u8; 3], Color32),
) {
    use super::simulate::{self as sim, DrawInput};
    let travel = st.start_drag.is_none();
    let input = |view, t_mm, faded| DrawInput {
        travel,
        view,
        mat,
        contrast,
        t,
        t_mm,
        faded,
    };
    match st.sim.current(snap).cloned() {
        Some(Ok(cur)) => {
            let view = st.view;
            // While FlatCraft's correction is compared, its tip path stands
            // in for the sent path, and the note says which one shows.
            if let Some(host) = st.sim.host_shown(snap) {
                st.sim.drawn_down =
                    sim::draw(painter, &host, &input(&view, st.sim.clock.t_mm, false));
                sim::canvas_note(painter, rect, sim::HOST_CANVAS, t);
                return;
            }
            st.sim.drawn_down =
                sim::draw(painter, &cur.run, &input(&view, st.sim.clock.t_mm, false));
            if cur.run.result.is_none() {
                sim::canvas_note(painter, rect, sim::FIRMWARE_CANVAS, t);
            }
            if let Some(at) = sim::rings(ui, painter, rect, &view, &cur.spots) {
                st.view = sim::centred(&view, rect, at);
            }
        }
        _ => {
            st.sim.drawn_down = (0, 0);
            if st.sim.simulating() {
                if let Some(prev) = st.sim.previous.clone() {
                    sim::draw(painter, &prev, &input(&st.view, f64::INFINITY, true));
                }
                sim::canvas_note(painter, rect, sim::SIMULATING, t);
            }
        }
    }
}

/// The cut colour of each object's step and whether it is in the active
/// step, by object id, when the document has several steps; empty with
/// one, where every cut is in the cut magenta as before.
fn step_inks(snap: &Snapshot, t: &Tokens, mat_rgb: [u8; 3]) -> HashMap<u64, (Color32, bool)> {
    if !snap.several_steps() {
        return HashMap::new();
    }
    snap.objects
        .iter()
        .map(|o| {
            let colour = canvas::step_rgb(t, snap.step_colour(o.step), mat_rgb);
            (o.id, (colour, snap.in_active_step(o)))
        })
        .collect()
}

/// Whether a toolpath gets an order number and counts as a path: the
/// alignment cut in the waste is no part of the design.
fn is_numbered(t: &Toolpath) -> bool {
    t.kind != flatcraft_path::ToolpathKind::Alignment
}

/// Draws the first `visible` of the toolpaths `paths`: the cut lines, dotted
/// travel moves from the device's `home`, a start dot, a direction arrow and the order
/// number. `show` leaves out the order (numbers, dots and arrows), the
/// travel and the weed paths. Returns true when the order numbers are
/// left out because too many starts are on screen. The alignment cut has no
/// number and no start dot.
/// Cut moves, start dots and arrows are in the cut magenta (`cut`), weed
/// paths dashed in the weed blue (`weed`), travel and the order numbers in
/// the mat's contrast colour, so all read on any mat. With several steps
/// (`steps` not empty) each cut move and start dot is in its object's
/// step colour, and the active step's lines are drawn last, on top.
/// `band` is the band at the start of a roll, which a number may lie on.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_toolpaths(
    painter: &egui::Painter,
    view: &CanvasView,
    rect: Rect,
    (paths, home): (&[Toolpath], kurbo::Point),
    visible: usize,
    (contrast, cut, (weed, weed_line)): (Color32, Color32, (Color32, PlanLook)),
    steps: &HashMap<u64, (Color32, bool)>,
    cache: &mut LabelCache,
    show: CutShow,
    band: Option<(Rect, Color32, &Tokens)>,
) -> bool {
    let inks = (contrast, cut, weed);
    let travel_look = plan_look(PlanLine::Travel);
    let travel = plan_colour(travel_look, inks);
    let font = fonts::medium(10.0);
    let mut at = home;
    // On-screen starts with their order number and direction.
    let mut starts: Vec<(usize, Pos2)> = Vec::new();
    let mut arrows: Vec<(Pos2, Vec2)> = Vec::new();
    // The travel after a hidden weed path starts where nothing is drawn:
    // it is left out too.
    let mut after_hidden = false;
    // The active step's lines and start dots, drawn after the others.
    let mut on_top: Vec<(Vec<Pos2>, PlanLook, Color32, f32)> = Vec::new();
    let mut dots_on_top: Vec<(Pos2, Color32)> = Vec::new();
    let mut number = 0;
    for (i, tp) in paths.iter().take(visible).enumerate() {
        number += usize::from(is_numbered(tp));
        let Some(first) = tp.points.first().copied() else {
            continue;
        };
        let a = view.mm_to_screen(at);
        let start = view.mm_to_screen(first);
        at = *tp.points.last().unwrap_or(&first);
        let weed_path = tp.kind == flatcraft_path::ToolpathKind::Weed;
        if weed_path && !show.weed {
            after_hidden = true;
            continue;
        }
        let from_hidden = std::mem::take(&mut after_hidden);
        if show.travel && !from_hidden {
            plan_stroke(painter, &[a, start], travel_look, travel, travel_look.width);
        }
        let pts = screen_polyline(view, &tp.points);
        let look = if weed_path {
            weed_line
        } else {
            plan_look(flatcraft_engine::preview::plan_line(tp.kind))
        };
        // The newest drawn path stands out while the timeline is scrubbed.
        let width = if i + 1 == visible && visible < paths.len() {
            look.width + 1.0
        } else {
            look.width
        };
        // A closed toolpath already returns to its start and runs on by
        // the overcut, so it is drawn as the open line it is cut as.
        if let Some(next) = pts.iter().find(|p| p.distance(start) > 0.5) {
            arrows.push((start, (*next - start).normalized()));
        }
        // Weed paths are dashed, so they read apart from the design
        // (solid) and the travel (dotted): the table the picture uses.
        let step = steps.get(&tp.source.object.0).copied();
        let ink = step.map_or(cut, |(c, _)| c);
        let colour = plan_colour(look, (contrast, ink, weed));
        let top = step.is_some_and(|(_, active)| active);
        if top {
            on_top.push((pts, look, colour, width));
        } else {
            plan_stroke(painter, &pts, look, colour, width);
        }
        if !show.order || !is_numbered(tp) {
            continue;
        }
        if top {
            dots_on_top.push((start, ink));
        } else {
            painter.circle_filled(start, 3.0, ink);
        }
        if rect.contains(start) {
            starts.push((number, start));
        }
    }
    for (pts, look, colour, width) in on_top {
        plan_stroke(painter, &pts, look, colour, width);
    }
    for (start, ink) in dots_on_top {
        painter.circle_filled(start, 3.0, ink);
    }
    if !show.order {
        return false;
    }
    let Some(labels) = cache.get(&starts) else {
        return true;
    };
    for (start, dir) in arrows {
        painter.arrow(start + dir * 4.0, dir * 12.0, Stroke::new(1.5, cut));
    }
    // Only a number that lies mostly on the band counts as on it: one that
    // touches it reads as it is.
    let on_band = |at: Rect| {
        band.filter(|(band, ..)| {
            let on = band.intersect(at);
            on.is_positive() && on.area() * 2.0 > at.area()
        })
    };
    let numbers: Vec<(Rect, Arc<egui::Galley>)> = labels
        .iter()
        .map(|l| {
            let text = painter.layout_no_wrap(l.text.clone(), font.clone(), contrast);
            (Align2::LEFT_BOTTOM.anchor_size(l.at, text.size()), text)
        })
        .collect();
    // On plates of the band's own yellow, so no arrow runs through the
    // digits. All of them first: none covers a number beside it.
    for (at, _) in &numbers {
        if let Some((band, yellow, _)) = on_band(*at) {
            let plate = at.intersect(band).expand(metrics::SPACE_2);
            painter.rect_filled(plate, 0.0, yellow);
        }
    }
    // Kept material may be as light as the digits on a dark mat: a thin rim
    // of the other end keeps them readable on every ground.
    let rim = if contrast.intensity() > 0.5 {
        Color32::BLACK
    } else {
        Color32::WHITE
    };
    for (at, text) in numbers {
        match on_band(at) {
            // The mat's contrast colour may be white.
            Some((.., t)) => {
                painter.galley_with_override_text_color(at.min, text, t.start_band_ink);
            }
            None => {
                for by in RIM {
                    let text = text.clone();
                    painter.galley_with_override_text_color(at.min + by, text, rim);
                }
                painter.galley(at.min, text, contrast);
            }
        }
    }
    false
}

/// Where the rim of an order number is drawn, around its digits.
const RIM: [Vec2; 8] = [
    Vec2::new(-1.0, 0.0),
    Vec2::new(1.0, 0.0),
    Vec2::new(0.0, -1.0),
    Vec2::new(0.0, 1.0),
    Vec2::new(-0.7, -0.7),
    Vec2::new(0.7, -0.7),
    Vec2::new(-0.7, 0.7),
    Vec2::new(0.7, 0.7),
];

/// An order number label: its bottom-left corner and its text.
#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    /// The start point the label belongs to.
    pub start: Pos2,
    pub at: Pos2,
    pub text: String,
}

/// Where the order numbers go. Starts within 1 point of each other share
/// one label ("6, 17"). A label sits above and right of its start; when
/// that spot covers another label or another start's dot, it tries the
/// other corners (below right, above left, below left), and only then
/// moves down below what it covered, so numbers never sit on each other.
pub fn place_labels(starts: &[(usize, Pos2)]) -> Vec<Label> {
    fn bounds(at: Pos2, text: &str) -> Rect {
        Rect::from_min_max(
            Pos2::new(at.x, at.y - LABEL_H),
            Pos2::new(at.x + LABEL_CHAR_W * text.len() as f32, at.y),
        )
    }
    // A start's dot and the root of its arrow.
    let dot = |p: Pos2| Rect::from_center_size(p, Vec2::splat(2.0 * LABEL_DOT));
    let mut out: Vec<Label> = Vec::new();
    for (n, start) in starts {
        if let Some(l) = out.iter_mut().find(|l| l.start.distance(*start) <= 1.0) {
            l.text.push_str(&format!(", {n}"));
            continue;
        }
        let text = n.to_string();
        let w = LABEL_CHAR_W * text.len() as f32;
        let free = |at: Pos2, out: &[Label]| {
            let mine = bounds(at, &text);
            !out.iter().any(|l| bounds(l.at, &l.text).intersects(mine))
                && !starts
                    .iter()
                    .any(|(_, p)| p.distance(*start) > 1.0 && dot(*p).intersects(mine))
        };
        let corners = [
            *start + LABEL_OFFSET,
            *start + Vec2::new(LABEL_OFFSET.x, LABEL_H - LABEL_OFFSET.y),
            *start + Vec2::new(-LABEL_OFFSET.x - w, LABEL_OFFSET.y),
            *start + Vec2::new(-LABEL_OFFSET.x - w, LABEL_H - LABEL_OFFSET.y),
        ];
        let mut at = corners
            .iter()
            .copied()
            .find(|c| free(*c, &out))
            .unwrap_or(corners[0]);
        // Each move puts the label below one it covered, so this ends
        // after at most one move per placed label.
        for _ in 0..=out.len() {
            let mine = bounds(at, &text);
            match out.iter().find(|l| bounds(l.at, &l.text).intersects(mine)) {
                Some(l) => at.y = l.at.y + LABEL_H + 1.0,
                None => break,
            }
        }
        out.push(Label {
            start: *start,
            at,
            text,
        });
    }
    out
}

/// The order numbers of the last frame, reused while nothing moved: they
/// follow from the starts on screen alone, whatever plan and view those
/// come from.
#[derive(Debug, Clone, Default)]
pub struct LabelCache {
    /// The on-screen starts the labels were placed for.
    starts: Vec<(usize, Pos2)>,
    labels: Option<Arc<Vec<Label>>>,
    /// How often labels were placed (tests).
    pub placed: usize,
}

impl LabelCache {
    /// The labels of `starts` (on-screen starts only), placed when they
    /// changed. `None` when there are more than [`MAX_LABELS`].
    pub fn get(&mut self, starts: &[(usize, Pos2)]) -> Option<Arc<Vec<Label>>> {
        if starts.len() > MAX_LABELS {
            return None;
        }
        if self.labels.is_none() || self.starts != starts {
            self.placed += 1;
            self.starts = starts.to_vec();
            self.labels = Some(Arc::new(place_labels(starts)));
        }
        self.labels.clone()
    }
}

/// Screen points of a toolpath without repeated points. egui's tessellator
/// turns a zero-length segment into a long miter spike, and toolpaths
/// repeat their start point to close.
fn screen_polyline(view: &CanvasView, points: &[kurbo::Point]) -> Vec<Pos2> {
    let mut out: Vec<Pos2> = Vec::with_capacity(points.len());
    for p in points {
        let q = view.mm_to_screen(*p);
        if out.last().is_none_or(|l| l.distance(q) > 0.05) {
            out.push(q);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label_box(l: &Label) -> Rect {
        Rect::from_min_max(
            Pos2::new(l.at.x, l.at.y - LABEL_H),
            Pos2::new(l.at.x + LABEL_CHAR_W * l.text.len() as f32, l.at.y),
        )
    }

    #[test]
    fn same_start_gives_one_merged_label() {
        let p = Pos2::new(100.0, 100.0);
        let labels = place_labels(&[(6, p), (17, p + Vec2::new(0.4, 0.3))]);
        assert_eq!(labels.len(), 1, "{labels:?}");
        assert_eq!(labels[0].text, "6, 17");
    }

    #[test]
    fn close_labels_do_not_cover_each_other() {
        let labels = place_labels(&[
            (1, Pos2::new(100.0, 100.0)),
            (2, Pos2::new(104.0, 101.0)),
            (3, Pos2::new(102.0, 99.0)),
        ]);
        assert_eq!(labels.len(), 3);
        for (i, a) in labels.iter().enumerate() {
            for b in &labels[i + 1..] {
                assert!(!label_box(a).intersects(label_box(b)), "{a:?} covers {b:?}");
            }
        }
        // Far apart labels stay next to their start.
        let far = place_labels(&[(1, Pos2::ZERO), (2, Pos2::new(200.0, 0.0))]);
        assert_eq!(far[1].at, Pos2::new(200.0, 0.0) + LABEL_OFFSET);
    }

    /// A number never sits on another start's dot: crowded starts (the
    /// "9" and "10" of two tags meeting at one corner) take another
    /// corner, and no two labels or a label and a dot overlap.
    #[test]
    fn crowded_numbers_keep_off_each_other_and_the_dots() {
        let starts = [
            (9, Pos2::new(100.0, 100.0)),
            (10, Pos2::new(104.0, 104.0)),
            (11, Pos2::new(108.0, 96.0)),
            (12, Pos2::new(96.0, 108.0)),
        ];
        let labels = place_labels(&starts);
        assert_eq!(labels.len(), 4);
        for (i, a) in labels.iter().enumerate() {
            for b in &labels[i + 1..] {
                assert!(!label_box(a).intersects(label_box(b)), "{a:?} covers {b:?}");
            }
            for (_, p) in &starts {
                if p.distance(a.start) > 1.0 {
                    let d = Rect::from_center_size(*p, Vec2::splat(2.0 * LABEL_DOT));
                    assert!(!label_box(a).intersects(d), "{a:?} covers the dot at {p:?}");
                }
            }
        }
    }

    /// A real plan: a square on the default plotter.
    fn plan() -> Arc<JobResult> {
        let dir = tempfile::tempdir().unwrap();
        let profiles = flatcraft_device::ProfileStore::load(dir.path()).unwrap();
        // A fake bus: no test reaches the real USB ports.
        let mut s = flatcraft_engine::Session::with_finder(
            profiles,
            flatcraft_engine::Preferences::default(),
            false,
            dir.path().to_path_buf(),
            Arc::new(flatcraft_device::link::fake::FakeFinder::new(Vec::new())),
        );
        s.execute(
            "object.import_svg",
            serde_json::json!({ "name": "sq", "svg": r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="20" y="20" width="10" height="10"/></svg>"# }),
            flatcraft_engine::Origin::User,
        )
        .unwrap();
        Arc::new(flatcraft_engine::job::build(&s).unwrap())
    }

    thread_local! {
        static PLAN: Arc<JobResult> = plan();
    }

    #[test]
    fn labels_are_placed_once_while_the_starts_stay() {
        let mut cache = LabelCache::default();
        let starts = [(1, Pos2::new(10.0, 10.0)), (2, Pos2::new(50.0, 10.0))];
        let a = cache.get(&starts).unwrap();
        let b = cache.get(&starts).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(cache.placed, 1);
        // Another place, another number, one less: each is placed again.
        cache.get(&[(1, Pos2::new(10.0, 10.0)), (2, Pos2::new(60.0, 10.0))]);
        cache.get(&[(1, Pos2::new(10.0, 10.0)), (3, Pos2::new(60.0, 10.0))]);
        let one = cache.get(&starts[..1]).unwrap();
        assert_eq!(cache.placed, 4);
        assert_eq!(one.len(), 1);
    }

    #[test]
    fn too_many_starts_show_no_labels() {
        let mut cache = LabelCache::default();
        let many: Vec<(usize, Pos2)> = (0..=MAX_LABELS)
            .map(|i| (i + 1, Pos2::new(i as f32, 0.0)))
            .collect();
        assert!(cache.get(&many).is_none());
        assert!(cache.get(&many[..MAX_LABELS]).is_some());
    }

    /// The travel dots drawn for `job` with `show`: the centres of the
    /// dotted travel lines (circles in the travel colour).
    fn travel_dots(job: &Arc<JobResult>, show: CutShow) -> Vec<Pos2> {
        let ctx = egui::Context::default();
        let contrast = Color32::WHITE;
        let travel = plan_colour(plan_look(PlanLine::Travel), (contrast, contrast, contrast));
        let view = CanvasView {
            offset: Vec2::ZERO,
            px_per_mm: 2.0,
        };
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(1000.0));
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter().clone();
            draw_toolpaths(
                &painter,
                &view,
                rect,
                (&job.plan.toolpaths, job.plan.home),
                job.plan.toolpaths.len(),
                (
                    contrast,
                    Color32::RED,
                    (Color32::BLUE, plan_look(PlanLine::Weed)),
                ),
                &HashMap::new(),
                &mut LabelCache::default(),
                show,
                None,
            );
        });
        out.textures_delta.clear();
        out.shapes
            .into_iter()
            .filter_map(|c| match c.shape {
                egui::Shape::Circle(c) if c.fill == travel => Some(c.center),
                _ => None,
            })
            .collect()
    }

    /// With the weed paths hidden, no travel starts at the end of one.
    #[test]
    fn no_travel_starts_at_a_hidden_weed_path() {
        let mut job = (*PLAN.with(Arc::clone)).clone();
        let square = job.plan.toolpaths[0].clone();
        let mut weed = square.clone();
        weed.kind = flatcraft_path::ToolpathKind::Weed;
        weed.points = vec![kurbo::Point::new(60.0, 60.0), kurbo::Point::new(80.0, 60.0)];
        job.plan.toolpaths = vec![square.clone(), weed, square];
        let job = Arc::new(job);
        let weed_end = Pos2::new(160.0, 120.0);
        let near = |dots: &[Pos2]| dots.iter().any(|d| d.distance(weed_end) < 1.0);
        let all = CutShow::default();
        assert!(
            near(&travel_dots(&job, all)),
            "shown: a travel starts there"
        );
        let hidden = CutShow { weed: false, ..all };
        assert!(
            !near(&travel_dots(&job, hidden)),
            "hidden: no travel from it"
        );
        assert!(
            !travel_dots(&job, hidden).is_empty(),
            "the other travel stays"
        );
    }

    /// The canvas draws weed paths and travel from the same table as the
    /// plan picture (`preview::plan_look`): a weed path's dashes are the
    /// table's dash long, travel is dots at the table's opacity, and the
    /// light theme's weed colour is the picture's.
    #[test]
    fn the_canvas_draws_plan_lines_from_the_picture_table() {
        let mut job = (*PLAN.with(Arc::clone)).clone();
        let square = job.plan.toolpaths[0].clone();
        let mut weed = square.clone();
        weed.kind = flatcraft_path::ToolpathKind::Weed;
        weed.points = vec![
            kurbo::Point::new(60.0, 60.0),
            kurbo::Point::new(160.0, 60.0),
        ];
        job.plan.toolpaths = vec![square, weed];
        let job = Arc::new(job);
        let ctx = egui::Context::default();
        let (contrast, cut, weed_ink) = (Color32::WHITE, Color32::RED, Color32::BLUE);
        let view = CanvasView {
            offset: Vec2::ZERO,
            px_per_mm: 1.0,
        };
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(1000.0));
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter().clone();
            draw_toolpaths(
                &painter,
                &view,
                rect,
                (&job.plan.toolpaths, job.plan.home),
                job.plan.toolpaths.len(),
                (contrast, cut, (weed_ink, plan_look(PlanLine::Weed))),
                &HashMap::new(),
                &mut LabelCache::default(),
                CutShow::default(),
                None,
            );
        });
        out.textures_delta.clear();
        let LinePattern::Dashed { dash, .. } = plan_look(PlanLine::Weed).pattern else {
            panic!("weed paths are dashed");
        };
        let dashes: Vec<f32> = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::LineSegment { points, stroke } if stroke.color == weed_ink => {
                    Some(points[0].distance(points[1]))
                }
                _ => None,
            })
            .collect();
        assert!(dashes.len() > 5, "{dashes:?}");
        assert!(
            dashes.iter().all(|d| *d <= dash + 0.01),
            "{dashes:?}, the table says {dash}"
        );
        assert!(dashes.iter().filter(|d| (**d - dash).abs() < 0.01).count() > 5);
        let travel = plan_colour(plan_look(PlanLine::Travel), (contrast, cut, weed_ink));
        assert!(
            out.shapes
                .iter()
                .any(|c| matches!(&c.shape, egui::Shape::Circle(d) if d.fill == travel))
        );
        // The light theme's weed blue is the picture's.
        let mat = [0xF4, 0xF1, 0xEA];
        let light = Tokens::light();
        assert_eq!(
            canvas::weed_rgb(mat, &light),
            canvas::rgb(flatcraft_engine::preview::picture_ink(PlanInk::Weed, mat))
        );
        assert_eq!(
            canvas::rgb(canvas::cut_colour(mat)),
            canvas::rgb(flatcraft_engine::preview::picture_ink(PlanInk::Cut, mat))
        );
    }

    /// Dashes cost by their length on screen, whatever the number of
    /// points: weed paths of a file somebody edited that are kilometres
    /// long are drawn as plain lines.
    #[test]
    fn weed_paths_too_long_for_dashes_are_plain_lines() {
        let far = 100_000.0;
        let lines = |turns: usize| {
            let points = (0..=turns)
                .map(|i| kurbo::Point::new(if i % 2 == 0 { 0.0 } else { far }, i as f64))
                .collect();
            let mut weed = Toolpath::new(points, false, PLAN.with(|p| p.plan.toolpaths[0].source));
            weed.kind = flatcraft_path::ToolpathKind::Weed;
            let ctx = egui::Context::default();
            let view = CanvasView {
                offset: Vec2::ZERO,
                px_per_mm: 2.0,
            };
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                draw_toolpaths(
                    &ui.painter().clone(),
                    &view,
                    Rect::from_min_size(Pos2::ZERO, Vec2::splat(1000.0)),
                    (std::slice::from_ref(&weed), kurbo::Point::ZERO),
                    1,
                    (
                        Color32::WHITE,
                        Color32::RED,
                        (
                            Color32::BLUE,
                            weed_look(std::iter::once(std::slice::from_ref(&weed)), &view),
                        ),
                    ),
                    &HashMap::new(),
                    &mut LabelCache::default(),
                    CutShow {
                        travel: false,
                        order: false,
                        ..CutShow::default()
                    },
                    None,
                );
            });
            out.textures_delta.clear();
            out.shapes.len()
        };
        assert!(lines(1) > 1000, "a long one is still dashed");
        assert_eq!(lines(40), 1, "one plain line");
    }

    #[test]
    fn repeated_points_are_dropped() {
        let view = CanvasView::default();
        let pts = [
            kurbo::Point::new(0.0, 0.0),
            kurbo::Point::new(10.0, 0.0),
            kurbo::Point::new(10.0, 0.0),
            kurbo::Point::new(10.0, 10.0),
            kurbo::Point::new(0.0, 0.0),
            kurbo::Point::new(0.0, 0.0),
        ];
        let line = screen_polyline(&view, &pts);
        assert_eq!(line.len(), 4);
        assert!(line.windows(2).all(|w| w[0].distance(w[1]) > 0.05));
    }
}
