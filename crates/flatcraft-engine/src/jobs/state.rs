//! What a job is: frozen at the click, then a state the runner moves on.

use std::collections::BTreeSet;
use std::fs::File;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use flatcraft_core::document::{CutStrategy, Document, ObjectId, Step, Tool};
use flatcraft_device::gpgl::CheckedJob;
use flatcraft_device::{Media, PlotterProfile};
use flatcraft_path::Toolpath;
use serde::{Deserialize, Serialize};

use crate::cut_list::CutDesign;
use crate::cutlog::Calibration;
use crate::job::JobResult;
use crate::machines::MachineId;
use crate::session::{JobSummary, Origin};

/// A job's id, unique in the runner of one process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct JobId(pub u64);

/// The tool line of a start check: a blade with the setting to turn its
/// cap to, or a pen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ToolLine {
    Blade {
        setting: Option<String>,
        /// The blade's name in the list of tools of its machine; `None`
        /// (and then not written) for the one blade of a machine without a
        /// list.
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    Pen {
        /// The pen's name; `None` (and then not written) while the person
        /// picked no pen of the list for the step.
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
}

impl ToolLine {
    /// The line for `tool`: the step's own blade setting when it has one
    /// (`step_setting`, see `Step::blade_setting`), else the depth the
    /// material resolved to (`material_depth`).
    pub fn of(tool: Tool, step_setting: Option<u8>, material_depth: Option<u8>) -> Self {
        match tool {
            Tool::Pen => Self::Pen { name: None },
            Tool::Blade => Self::Blade {
                setting: step_setting.or(material_depth).map(|n| n.to_string()),
                name: None,
            },
        }
    }

    pub fn tool(&self) -> Tool {
        match self {
            Self::Blade { .. } => Tool::Blade,
            Self::Pen { .. } => Tool::Pen,
        }
    }

    /// The blade setting, `None` for a pen or a blade without one.
    pub fn setting(&self) -> Option<&str> {
        match self {
            Self::Blade { setting, .. } => setting.as_deref(),
            Self::Pen { .. } => None,
        }
    }

    /// The tool's name in the list of its machine.
    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Blade { name, .. } | Self::Pen { name } => name.as_deref(),
        }
    }

    /// The line without a blade setting.
    pub fn without_cap(mut self) -> Self {
        if let Self::Blade { setting, .. } = &mut self {
            *setting = None;
        }
        self
    }

    /// The line with the name `tool`.
    pub fn named(mut self, tool: Option<String>) -> Self {
        match &mut self {
            Self::Blade { name, .. } | Self::Pen { name } => *name = tool,
        }
        self
    }
}

/// Why a job waits for the start check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "reason", rename_all = "snake_case")]
pub enum CheckReason {
    /// The job's first step.
    Start,
    /// A step after the first.
    NextStep,
    /// The job was paused and goes on.
    Resume,
    /// The job before it on this machine failed, with that reason.
    AfterFailure(String),
    /// A file or export machine has no folder to save into (it asks at
    /// every send, has no folder yet, or its folder is gone): the person
    /// picks one at the window ([`super::runner::JobRunner::set_folder`]).
    /// `jobs.start` does not answer it.
    Folder,
}

/// What a job waiting for a folder says.
pub const WAITING_FOR_FOLDER: &str = "Waiting for you: pick a folder";

/// The start check: what the person (or an agent allowed to start jobs)
/// confirms before the machine starts. The window and `jobs.get` show the
/// same content.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Check {
    /// Which check this is, counted in this session: a job that asks again
    /// because its machine changed waits at a check with another number. A
    /// go for one never starts the other.
    pub number: u64,
    pub reason: CheckReason,
    pub job: String,
    pub machine: String,
    /// The plotter model the machine is (the test machine names the model
    /// it imitates).
    pub model: String,
    pub connected: bool,
    /// Why a USB job cannot start on the plotter now, as it was when the
    /// check opened: it needs a reset, or another FlatCraft window or an
    /// agent is sending to it. `None` (null) when nothing stands in the way.
    pub blocked: Option<String>,
    /// A plotter over USB of a model nobody has cut with in FlatCraft yet
    /// (its preset is not `tested`): the window marks it "Untested".
    pub untested: bool,
    /// The developer's test machine: it moves nothing and is always ready.
    pub test_machine: bool,
    /// A cutter over USB that never answers (an HPGL cutter): FlatCraft
    /// cannot see when a step ends, so every step asks whether it is ready
    /// ([`super::check::READY_AT_ORIGIN`], [`super::check::READY_AT_ORIGIN_ROLL`]).
    pub send_only: bool,
    /// 0-based.
    pub step_index: usize,
    pub step_count: usize,
    pub step_name: String,
    pub mat: String,
    /// The mat is still loaded from the step before: do not move it.
    pub mat_stays_loaded: bool,
    pub material: String,
    /// The colour of the sheet the step is cut from, or of the pen it draws
    /// with; `None` when nobody said it.
    #[serde(with = "flatcraft_core::colour::hex_opt")]
    pub material_colour: Option<[u8; 3]>,
    /// The material line with the values and their source
    /// ([`super::check::values_line`]).
    pub values: String,
    /// What to set on the panel of a cutter that takes no force from
    /// FlatCraft ([`crate::session::Session::panel_line`]); `None` (null)
    /// everywhere else and for a pen.
    pub panel: Option<String>,
    /// Where the step's speed, force and passes come from.
    pub source: flatcraft_materials::ValueSource,
    pub speed: u8,
    pub force: u8,
    pub passes: u32,
    pub tool: ToolLine,
    /// Whether the window has a line for the tool: not for a blade that has
    /// neither a name nor a cap with numbers.
    #[serde(skip)]
    pub names_tool: bool,
    /// What the person does by hand before this step, in order, one
    /// sentence each ("Do this now"): the step's note, the tool swap, the
    /// blade cap, the material and the mat. Against the step before, or
    /// for the first step against what the machine held before.
    pub hand_actions: Vec<String>,
    /// What FlatCraft changes on its own: force, speed, passes and
    /// strategy, only those that differ ([`Change::line`]).
    pub machine_changes: Vec<Change>,
    pub note: String,
    /// The step is hidden in the window (it is still cut).
    pub hidden: bool,
    /// Lines that ask nothing of the person: a hidden step that is still
    /// cut, a step left out because it has nothing to cut, objects
    /// mirrored by hand in a cut that mirrors them again, and first how the
    /// job lies to the earlier cuts on its sheets.
    pub info: Vec<String>,
    /// How many lines of `info`, from the first on, the window makes easy to
    /// notice: that the job lies on an earlier cut, and what is about the tool
    /// of a step (values set for another blade, another tool than the
    /// project's).
    #[serde(skip)]
    pub tool_notes: usize,
    /// How the step is cut mirrored: layout or each_group; `None` (null)
    /// for the right way round. The material line says it
    /// ([`crate::mirror::line`]).
    pub mirror: Option<flatcraft_core::document::Mirror>,
    /// What changed on the machine since the job this one repeats
    /// ([`super::again::compare`]). Not empty: only the person starts it,
    /// at the window ([`super::runner::JobRunner::start_as_then`]). Always
    /// empty for a job that repeats none.
    pub changed_since: Vec<String>,
}

/// A setting FlatCraft changes on its own between steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Force,
    Speed,
    Passes,
    Strategy,
}

impl ChangeKind {
    /// Its name in the line of changes.
    pub fn label(self) -> &'static str {
        match self {
            Self::Force => "Force",
            Self::Speed => "Speed",
            Self::Passes => "Passes",
            Self::Strategy => "Strategy",
        }
    }
}

/// One setting FlatCraft changes on its own, from the value before to the
/// value of the step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Change {
    pub what: ChangeKind,
    pub from: String,
    pub to: String,
}

impl Change {
    /// The changes in one line: "Force 10 -> 22 · Speed 5 -> 3".
    pub fn line(changes: &[Change]) -> String {
        changes
            .iter()
            .map(|c| format!("{} {} -> {}", c.what.label(), c.from, c.to))
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// What a running step does now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobPhase {
    /// Bytes of the step still go out.
    Sending,
    /// The plotter has the whole step and works on it; FlatCraft watches for
    /// its end.
    Cutting,
    /// Someone paused the plotter on its touchscreen during the watch.
    PausedOnPlotter,
}

/// Where a job is.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", content = "detail", rename_all = "snake_case")]
#[expect(
    clippy::large_enum_variant,
    reason = "a few jobs at a time; the check is matched on, not boxed"
)]
pub enum JobState {
    /// Planned on a worker from a snapshot taken at the click.
    Preparing,
    Queued,
    /// Waits for the start check.
    Waiting(Check),
    Running {
        step: usize,
        /// The share of the step sent, exact from the bytes.
        progress: f64,
        /// About how many seconds the step has left. On a USB plotter the
        /// step's estimate less the time since it started, in every phase;
        /// 0 means it should be done soon. Elsewhere the estimate times
        /// the share not sent yet.
        left_s: f64,
        phase: JobPhase,
    },
    Paused {
        step: usize,
        progress: f64,
    },
    Done,
    Failed(String),
    Stopped,
    /// Cancelled on the plotter's touchscreen after the whole step went
    /// out: the later steps were not sent.
    CancelledAtPlotter,
    /// Removed before it ran.
    Cancelled,
}

impl JobState {
    /// True for a job that still holds or waits for its machine.
    pub fn is_active(&self) -> bool {
        matches!(
            self,
            Self::Preparing
                | Self::Queued
                | Self::Waiting(_)
                | Self::Running { .. }
                | Self::Paused { .. }
        )
    }
}

/// Where a step of a job is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    Pending,
    Running,
    Done,
    Failed,
    Stopped,
}

/// What a step sends.
#[derive(Debug, Clone, PartialEq)]
pub enum Payload {
    /// Plotter commands, GPGL or HPGL (File Output, the test machine, a
    /// plotter); the job's language says which.
    Commands(CheckedJob),
    /// The bytes of an export file. An export machine writes one file with
    /// a layer per step: the first step carries it, later steps carry
    /// nothing.
    Export(Vec<u8>),
    /// A job for the Simulator: nothing is written or cut.
    Simulate(Arc<JobResult>),
}

/// A box on the mat, in mm, in mat coordinates (the app's, before the
/// device transform and mirror): `x0`, `y0` the top left corner, `x1`,
/// `y1` the bottom right. All steps of a job share these coordinates, so
/// a job's box is the [`Bounds::union`] of its steps' boxes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Bounds {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Bounds {
    /// The box around `pts`; `None` for no points.
    pub fn of_points<'a>(pts: impl IntoIterator<Item = &'a kurbo::Point>) -> Option<Bounds> {
        pts.into_iter().fold(None, |b, p| {
            let one = Bounds {
                x0: p.x,
                y0: p.y,
                x1: p.x,
                y1: p.y,
            };
            Some(b.map_or(one, |b| Bounds::union(b, one)))
        })
    }

    /// The box around both `a` and `b`.
    pub fn union(a: Bounds, b: Bounds) -> Bounds {
        Bounds {
            x0: a.x0.min(b.x0),
            y0: a.y0.min(b.y0),
            x1: a.x1.max(b.x1),
            y1: a.y1.max(b.y1),
        }
    }

    pub fn width_mm(self) -> f64 {
        self.x1 - self.x0
    }

    pub fn height_mm(self) -> f64 {
        self.y1 - self.y0
    }

    /// The box of the cut and weed paths of `plan` (not the alignment
    /// stroke, not travel); `None` when it cuts nothing.
    pub fn of_plan(plan: &flatcraft_path::CutPlan) -> Option<Bounds> {
        Bounds::of_toolpaths(&plan.toolpaths)
    }

    /// [`Bounds::of_plan`] of its toolpaths alone.
    pub fn of_toolpaths(toolpaths: &[Toolpath]) -> Option<Bounds> {
        Bounds::of_points(
            toolpaths
                .iter()
                .filter(|t| {
                    matches!(
                        t.kind,
                        flatcraft_path::ToolpathKind::Cut | flatcraft_path::ToolpathKind::Weed
                    )
                })
                .flat_map(|t| t.points.iter()),
        )
    }
}

/// One step, frozen at the click.
#[derive(Debug, Clone, PartialEq)]
pub struct FrozenStep {
    pub step: Step,
    /// The material's name.
    pub material: String,
    pub speed: u8,
    pub force: u8,
    pub passes: u32,
    /// Where speed, force and passes come from.
    pub source: flatcraft_materials::ValueSource,
    /// The blade id the step cuts with; `None` for a pen.
    pub blade: Option<String>,
    /// The blade cap setting: the step's own, else the material's
    /// resolved depth; `None` for a pen or when not known.
    pub blade_depth: Option<u8>,
    /// Whether the material is cut through or only its top layer; `None`
    /// for a pen.
    pub cut_intent: Option<flatcraft_materials::facts::CutIntent>,
    pub tool: ToolLine,
    /// The id of the step's tool in the list of the machine; `None` for the
    /// one blade of a machine without a list and for a pen without a name.
    pub tool_id: Option<String>,
    /// The offset of the step's blade, when it is another one than the
    /// preset's: what the bytes were made with.
    pub offset_mm: Option<f64>,
    /// What the start check says of values typed for another blade than
    /// the step cuts with ([`crate::session::Session::values_note`]).
    pub values_note: Option<String>,
    /// What it says of a picked tool that is not the one that cuts or
    /// draws ([`crate::session::Session::tool_note`]).
    pub tool_note: Option<String>,
    /// What to set on the cutter's panel ([`Check::panel`]).
    pub panel: Option<String>,
    /// The speed and force of the step are those of its picked pen: the
    /// check does not call them set by hand.
    pub pen_values: bool,
    /// Metres the step's blade had cut since it was new, at the click;
    /// `None` for a pen and for a blade without a new-blade mark.
    pub blade_cut_m: Option<f64>,
    pub payload: Payload,
    pub summary: JobSummary,
    pub estimate_s: f64,
    /// The built job of a GPGL step (File Output, the test machine, a
    /// plotter, the Simulator): the document's last sent job, and the
    /// calibration a series tested.
    pub result: Option<Arc<JobResult>>,
    /// The plan of a step read back from disk ([`super::stored`]), in
    /// place of `result`; `None` for a step frozen at a click.
    pub stored: Option<Arc<StoredPlan>>,
    /// The step was hidden in the window at the click (it is cut all the
    /// same).
    pub hidden: bool,
    /// The force of a run of a test pattern's force ladder, added after
    /// the step that holds the pattern; `None` for a step of the document.
    pub ladder: Option<u8>,
    /// The ladder that run belongs to (logged with the run).
    pub ladder_of: Option<flatcraft_core::test_pattern::Ladder>,
    /// For the Simulator: the step simulated at the click, which the
    /// window plays in its Simulate view once the step ran. `None` for
    /// every other machine, a job of one step the Simulator played
    /// already, and a step that could not be simulated.
    pub sim: Option<SimPlay>,
    /// For the Simulator: why the step could not be simulated at the
    /// click, in plain words. The step still runs; the window says why
    /// it has nothing to play.
    pub sim_error: Option<String>,
    /// How the step is cut mirrored (material cut from the back), `None`
    /// for the right way round. On an export machine it says how the
    /// person mirrors it in the other app: the file is not flipped.
    pub mirror: Option<flatcraft_core::document::Mirror>,
    /// The box of what the step cuts, in mat coordinates: the cut and
    /// weed paths of a plotter step, the shapes of an export step; `None`
    /// for a step with nothing to cut.
    pub bounds: Option<Bounds>,
    /// The shapes its material colour fills in the Jobs preview, placed
    /// as the step cuts them. Empty for a step without a material colour
    /// and for the tiles of a calibration series, which are no objects of
    /// the document.
    pub shapes: Vec<StepShape>,
}

/// The plan of a step read back from disk, for the preview and the log.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredPlan {
    /// Points in whole micrometres, without axis runs.
    pub toolpaths: Vec<Toolpath>,
    /// Where the first travel move starts.
    pub home: kurbo::Point,
    /// What a calibration job tested.
    pub calibration: Option<Calibration>,
    /// The medium the step was emitted on (`JobResult::media`).
    pub media: Option<flatcraft_device::Media>,
}

impl FrozenStep {
    /// The medium the step was emitted on, from the built job or the plan
    /// read back from disk; `None` for an export.
    pub fn media(&self) -> Option<&flatcraft_device::Media> {
        match &self.result {
            Some(r) => Some(&r.media),
            None => self.stored.as_ref()?.media.as_ref(),
        }
    }

    /// The step's toolpaths and where the first travel move starts, from
    /// the built job or the plan read back from disk; `None` for an
    /// export.
    pub fn toolpaths(&self) -> Option<(&[Toolpath], kurbo::Point)> {
        if let Some(r) = &self.result {
            return Some((&r.plan.toolpaths, r.plan.home));
        }
        self.stored.as_ref().map(|p| (&p.toolpaths[..], p.home))
    }

    /// What a calibration step tested, from the same place.
    pub fn calibration(&self) -> Option<&Calibration> {
        if let Some(r) = &self.result {
            return r.calibration.as_ref();
        }
        self.stored.as_ref().and_then(|p| p.calibration.as_ref())
    }
}

/// One object a frozen step cuts: its paths, shared with the document as
/// it was at the click, and where the cut puts them (mirrored like the
/// cut). `place` maps the paths' own mm onto the mat.
#[derive(Debug, Clone, PartialEq)]
pub struct StepShape {
    pub object: ObjectId,
    pub paths: Arc<Vec<flatcraft_core::geometry::CutPath>>,
    pub place: kurbo::Affine,
    /// How its lines are cut: a line inside it may be a hole.
    pub cut: crate::line_styles::CutAs,
}

impl StepShape {
    /// The shapes of `objects` that `step` cuts, for its material colour;
    /// none without one.
    pub(crate) fn of_step(step: &Step, objects: &[crate::job::JobObject]) -> Vec<Self> {
        if step.material_colour.is_none() {
            return Vec::new();
        }
        objects
            .iter()
            .filter(|o| o.step == step.id && o.bridge.is_none())
            .filter(|o| o.cut_enabled)
            .map(|o| Self {
                object: o.id,
                paths: Arc::clone(&o.geometry),
                place: o.transform.affine(o.local_bounds),
                cut: crate::line_styles::CutAs::of(o.cut.mode, o.line_styles.as_deref()),
            })
            .collect()
    }
}

/// A step's simulation, frozen with the job. Two are equal only when
/// they are the same run.
#[derive(Debug, Clone)]
pub struct SimPlay(pub Arc<crate::simulate::SimRun>);

impl PartialEq for SimPlay {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// What was in a machine before a job: tool, blade cap setting, material and
/// mat, with names, and the settings it ran with, for the lists of the
/// first step's check. `None` is not known.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Setup {
    pub tool: Option<Tool>,
    /// The id and the name of that tool in the list of the machine. A tool
    /// that got another name is still the same one.
    pub tool_id: Option<String>,
    pub tool_name: Option<String>,
    pub blade: Option<String>,
    pub material_id: Option<String>,
    pub material: Option<String>,
    /// The colour of the sheet, or of the pen when `tool` is one.
    pub material_colour: Option<[u8; 3]>,
    pub mat_id: Option<String>,
    pub mat: Option<String>,
    pub speed: Option<u8>,
    pub force: Option<u8>,
    pub passes: Option<u32>,
    pub strategy: Option<CutStrategy>,
}

/// The document a job was frozen from, as it was at the click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocAtClick {
    pub doc_id: u64,
    /// `DocState::revision` at the click.
    pub revision: u64,
    /// It had unsaved changes at the click.
    pub dirty: bool,
}

/// A job run again: what it was, for the log and the comparison with today.
#[derive(Debug, Clone, PartialEq)]
pub struct Again {
    /// The cut log entry it was run again from.
    pub of: String,
    /// The entry's own ([`crate::cutlog::CutEntry::unsaved_changes`]).
    pub unsaved_changes: bool,
    pub then: Then,
}

/// What shaped the bytes: the preset and each step's medium as then.
#[derive(Debug, Clone, PartialEq)]
pub struct Then {
    pub profile: PlotterProfile,
    /// One for each step; `None` for a step of an export.
    pub media: Vec<Option<Media>>,
}

/// A job, frozen at the click: everything it sends and shows. A document
/// changed later never leaks into it.
#[derive(Debug, Clone, PartialEq)]
pub struct FrozenJob {
    /// The job name as the person sees it (see `job::display_name`); the
    /// files it writes take it through `job::sanitize_name`.
    pub name: String,
    /// The document's name.
    pub document: String,
    pub path: Option<PathBuf>,
    pub machine: MachineId,
    /// What the machine was called at the click.
    pub machine_name: String,
    /// PNG.
    pub thumbnail: Arc<Vec<u8>>,
    pub mat_id: String,
    pub mat: String,
    pub steps: Vec<FrozenStep>,
    pub origin: Origin,
    /// The machine's profile as it was at the click.
    pub profile: PlotterProfile,
    /// Where a file or export machine writes, as it was at the click;
    /// `None` for a machine that asks (the person picks one for the job).
    /// On a machine that remembers its folder, the runner reads the
    /// machine's folder again when the job gets to its write, so a pick
    /// for a job ahead of it counts. A file job without a folder fails
    /// before anything is written.
    pub folder: Option<PathBuf>,
    /// The keep mode of the objects the job cuts, for the cut log.
    pub keep_mode: Option<String>,
    /// What the machine had in it last, as remembered at the click. A job
    /// that ran on the machine in this process since says it better.
    pub previous: Setup,
    /// The test patterns a one-off send cuts (Send selected only): once the
    /// job is done they are left out of the full job (`Object::cut_alone`).
    /// Empty for every other job.
    pub tests_alone: Vec<ObjectId>,
    /// The names of the steps of the document left out of the job because
    /// they have nothing to cut, in cut order.
    pub left_out: Vec<String>,
    /// How many cut objects are mirrored by hand in steps the cut mirrors
    /// too ([`crate::mirror::mirrored_twice`]).
    pub mirrored_twice: usize,
    /// Metres the machine had cut since its new-blade mark, at the click
    /// (`None` without a mark).
    pub blade_cut_m: Option<f64>,
    /// The document the job was frozen from, as it was at the click.
    /// `None` for jobs not frozen from an open document: a job run again, a
    /// joined one ([`Self::designs`]).
    pub at_click: Option<DocAtClick>,
    /// How wide the roll is that the job is cut on, as the document said
    /// at the click (`JobSettings::roll_width_mm`); `None` is the widest
    /// roll, and a mat ignores it. The Jobs preview draws the roll so.
    pub roll_width_mm: Option<f64>,
    /// Set for a job made from the data to run it again: its bytes were
    /// made for [`Again::then`], not for `profile`. `None` for a job frozen
    /// from a document.
    pub again: Option<Again>,
    /// The job starts at the origin of the roll and not where Layout has
    /// it, so the start check says so. A job run again repeats its bytes
    /// and has false; a stored job does not keep it.
    pub moved: bool,
    /// A one-off send of a part whose whole job is too large for the roll:
    /// it starts at the origin on its own, and no other part lines up with
    /// it. Not stored either.
    pub on_its_own: bool,
    /// A one-off send of a part of a job: it lies where the whole job has
    /// it. Not stored either.
    pub part_of_a_job: bool,
    /// The job starts at the origin although a test was cut on its own
    /// already ([`crate::start::Start::without_a_test`]). Not stored either.
    pub without_a_test: bool,
    /// A whole job that lies on the roll where Layout has it, with the head
    /// back at the origin after it: the same job again cuts over it. Not
    /// stored either.
    pub goes_back: bool,
    /// Where it cuts on a mat, to see before the start check whether that is on
    /// an earlier cut. Not stored either: a job run again goes by its lines.
    pub earlier: crate::earlier::ahead::Ahead,
    /// The designs of the cut list that were packed together for this job;
    /// empty for any other job. A joined job belongs to no open document
    /// ([`Self::at_click`]) and to no file ([`Self::path`]).
    pub designs: Vec<CutDesign>,
    /// What the job's design under Recent is made of once it ran
    /// ([`super::stored::design`]).
    pub design: DesignSlot,
    /// A cross of the assistant that lines up a mat ([`crate::assistant`]):
    /// a cut of no design. Not stored, since such a job is never kept.
    pub assistant: bool,
}

/// What a job's design under Recent is made of.
#[derive(Debug)]
pub(crate) enum Design {
    /// The document a send was frozen from, not yet narrowed.
    Frozen {
        document: Arc<Document>,
        /// The objects a one-off send cuts of it; `None` for a whole job.
        only: Option<Arc<BTreeSet<ObjectId>>>,
        /// The name of the preset the document is set to, which is not
        /// always the one the job was planned with; empty when not known.
        plotter_name: String,
    },
    /// The design file of the job `of`, open since the click of a repeat:
    /// it reads even when that job is removed meanwhile. A repeat takes it
    /// over as it is.
    Kept { file: File, len: u64, of: String },
    /// That file is there and cannot be opened.
    Unreadable,
}

/// The [`Design`] a job holds until it ended. Empty for a joined job, a
/// calibration series and a job from data that had no design. Clones share
/// it, and two are equal when they are the same one or both empty.
#[derive(Debug, Clone, Default)]
pub struct DesignSlot(Arc<Mutex<Option<Design>>>);

impl DesignSlot {
    pub(crate) fn new(design: Design) -> Self {
        Self(Arc::new(Mutex::new(Some(design))))
    }

    fn lock(&self) -> MutexGuard<'_, Option<Design>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn is_held(&self) -> bool {
        self.lock().is_some()
    }

    /// Lets go of it, once it is written or nothing will write it.
    pub(crate) fn release(&self) {
        self.lock().take();
    }

    pub(crate) fn with<T>(&self, f: impl FnOnce(Option<&Design>) -> T) -> T {
        f(self.lock().as_ref())
    }
}

impl PartialEq for DesignSlot {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || (!self.is_held() && !other.is_held())
    }
}

impl FrozenJob {
    /// The preset the bytes were made for: a job run again has the one of
    /// then. What describes the bytes reads this one, what describes the
    /// machine that runs them reads [`Self::profile`].
    pub fn made_for(&self) -> &PlotterProfile {
        self.again
            .as_ref()
            .map_or(&self.profile, |a| &a.then.profile)
    }

    /// What the plan of every step has to say, and in a joined job first
    /// what opening its designs said. How it lies to the earlier cuts is in
    /// [`Self::earlier`].
    pub fn warnings(&self) -> Vec<String> {
        let all = self.steps.iter().flat_map(|s| &s.summary.warnings);
        all.cloned().collect()
    }

    /// [`Self::warnings`] with `earlier`, what there is to say of the earlier
    /// cuts. The sheet of a joined job may have said some of it.
    pub(super) fn warnings_with(&self, earlier: &[String]) -> Vec<String> {
        let mut all = self.warnings();
        for said in earlier {
            if !all.contains(said) {
                all.push(said.clone());
            }
        }
        all
    }

    /// Whether designs of the cut list were packed together for this job.
    pub fn is_joined(&self) -> bool {
        !self.designs.is_empty()
    }
}

/// What a joined job brings along from its packed sheet, before it is
/// planned; empty for any other job.
#[derive(Debug, Clone, Default)]
pub struct Joined {
    /// [`FrozenJob::designs`].
    pub designs: Vec<CutDesign>,
    /// What opening the designs said.
    pub warnings: Vec<String>,
}

/// A job as the window and agents see it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct JobView {
    pub id: JobId,
    pub name: String,
    pub machine: MachineId,
    pub machine_name: String,
    pub state: JobState,
    /// Each step's name and state.
    pub steps: Vec<(String, StepState)>,
    /// Each step's estimated time in seconds, in the order of `steps`;
    /// empty while the job is prepared.
    pub estimates_s: Vec<f64>,
    /// How each step is cut mirrored, in the order of `steps`; empty
    /// while the job is prepared.
    pub mirrors: Vec<Option<flatcraft_core::document::Mirror>>,
    /// Each step's tool, in the order of `steps`; empty while the job is
    /// prepared.
    #[serde(skip)]
    pub tools: Vec<Tool>,
    pub files: Vec<PathBuf>,
    /// Who asked for the job.
    #[serde(skip)]
    pub origin: Origin,
    /// PNG; empty while the job is prepared.
    #[serde(skip)]
    pub thumbnail: Arc<Vec<u8>>,
    /// The id the job's cut log entry gets, minted at submit; `cut_log_entry` is set only once
    /// the entry is written.
    pub entry_id: String,
    /// The entry this job was run again from; `None` for any other job.
    #[serde(skip)]
    pub again_of: Option<String>,
    /// The designs of a joined job ([`FrozenJob::designs`]); empty for any
    /// other job.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub designs: Vec<CutDesign>,
    /// What to show before the knife moves: how the job lies to the earlier
    /// cuts on its sheets ([`crate::earlier::ahead`]), and for a joined job
    /// all its warnings ([`FrozenJob::warnings`]); until that one is planned
    /// only those of its designs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// The id of the job's cut log entry, once a job that ran ended.
    pub cut_log_entry: Option<String>,
    /// Why the cut log entry of a job that ran could not be written.
    pub cut_log_error: Option<String>,
    /// Why a job that ran could not be ticked as an earlier cut of its sheet
    /// ([`crate::earlier`]): FlatCraft will not keep the next job away from
    /// it until the person ticks it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_ticked: Option<String>,
    /// Why the data to run the job again could not be saved, once a job
    /// that ran ended. `None` too for a job that is never kept
    /// ([`super::stored::not_kept`]).
    #[serde(skip)]
    pub not_stored: Option<String>,
    /// Why the design of a job that ran was not kept, though it has one.
    /// The job runs again all the same.
    #[serde(skip)]
    pub design_not_kept: Option<String>,
    /// Why the job cannot be paused (a job on a USB plotter), or `None`.
    #[serde(skip)]
    pub pause_refused: Option<&'static str>,
    /// The job goes to a plotter over USB: the window shows its sending
    /// and the plotter's cutting apart ([`JobPhase`]).
    #[serde(skip)]
    pub usb: bool,
    /// When the job ended, RFC 3339 UTC.
    pub ended_at: Option<String>,
}

impl JobView {
    /// The tool of the step that runs right now; `None` while none runs.
    pub fn running_tool(&self) -> Option<Tool> {
        match self.state {
            JobState::Running { step, .. } => self.tools.get(step).copied(),
            _ => None,
        }
    }
}
