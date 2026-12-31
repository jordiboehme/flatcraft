//! Job building: document -> cut plan -> GPGL or HPGL bytes, and sending.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use flatcraft_core::document::{
    CutOptions, Document, GroupId, JobSettings, KeepMode, Mirror, ObjectId, Step, StepId, Tool,
    WeedSettings,
};
use flatcraft_core::geometry::{Cap, CutPath};
use flatcraft_core::names::plain_letters;
use flatcraft_core::shapes::ShapeRef;
use flatcraft_core::transform::Transform;
use flatcraft_device::gpgl::command::speed_range;
use flatcraft_device::gpgl::{
    CheckedJob, CutSettings, EmitError, EmitPath, EmittedJob, GeometryKind, emit_job_ending,
};
use flatcraft_device::{
    HPGL_SPEED_RANGE, JobEnd, KnifeCompensation, PlotterProfile, Protocol, SendReport,
    TransportError,
};
use flatcraft_materials::MaterialProfile;
use flatcraft_materials::facts::CornerModeSpec;
use flatcraft_path::{
    Alignment, AppliedCompensation, Compensation, CornerFeel, CornerMode, CornerSpeed, CutPlan,
    HostSettings, PathRef, PenDots, PipelineSettings, PlacedPath, PlanError, StrategySettings,
    Toolpath, ToolpathKind, plan_with_regions,
};
use serde_json::{Value, json};

use crate::commands::project::{in_config, resolve_strict};
use crate::cutgeom::{self, CutGeometry, CutPiece};
use crate::cutlog;
use crate::destination::Destination;
use crate::gate::{self, GateDecision};
use crate::report::{self, BuildFacts, Issue};
use crate::session::{CommandError, JobSummary, Origin, Session};
use crate::sheet::{self, Sheet};
use crate::start::{CutPlace, Oversize, Start};

/// Join tolerance of the pipeline: path ends closer than this are joined.
pub const JOIN_TOLERANCE_MM: f64 = 0.01;

/// Name of a job when there is no project file to name it after.
pub const DEFAULT_NAME: &str = "flatcraft-job";

/// Longest job name, in characters.
pub const MAX_NAME_LEN: usize = 100;

/// Why an object is left out of a job by the person's own choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LeftOutKind {
    /// The object is hidden.
    Hidden,
    /// The object is set to skip (cut turned off).
    Skipped,
}

/// One object a job leaves out by the person's own choice, for the Plan
/// panel's notes. Its text is in [`JobResult::warnings`] too.
#[derive(Debug, Clone, PartialEq)]
pub struct LeftOut {
    pub kind: LeftOutKind,
    pub id: ObjectId,
    pub name: String,
    /// The index of its text in [`JobResult::warnings`].
    pub warning: usize,
}

/// Result of the last job build.
#[derive(Debug, Clone, PartialEq)]
pub struct JobResult {
    pub plan: CutPlan,
    pub job: EmittedJob,
    pub settings: CutSettings,
    pub warnings: Vec<String>,
    /// How many of `warnings` only repeat the person's own choice (a hidden
    /// or a skipped object). The others are real problems of the job (a
    /// path outside the area, a mat that is not there, paths that are not
    /// cut). The window's state dot counts only those.
    pub choice_warnings: usize,
    /// The hidden and skipped objects the job leaves out, in document
    /// order, each with the index of its warning.
    pub left_out: Vec<LeftOut>,
    /// Problems of a job that does cut (filled shapes the cut mode cuts
    /// nothing of), with their fixes. See `report`.
    pub issues: Vec<Issue>,
    /// The indexes of `warnings` that `issues` say again, with a fix: a
    /// window that shows the issues leaves these warnings out.
    pub covered_warnings: Vec<usize>,
    pub sent: Option<SendReport>,
    /// The plotter profile the job was built for, with every setting as
    /// it was then. [`send_built`] refuses to send it with another one.
    pub built_for: PlotterProfile,
    /// What a calibration job tests (an offset series); `None` for the
    /// job of a design. Its cut log entry carries it.
    pub calibration: Option<cutlog::Calibration>,
    /// The cut strategy the job was planned with; its cut log entry
    /// names it.
    pub strategy: flatcraft_core::document::CutStrategy,
    /// Planned in exact floats for the float simulation
    /// ([`PlanUnits::Float`]): not a real job. Its `job.bytes` are empty
    /// and [`send_built`] refuses it.
    pub simulation_only: bool,
    /// How the job is cut mirrored (the input's
    /// [`JobInput::cut_mirror`]), `None` for the right way round.
    pub cut_mirror: Option<flatcraft_core::document::Mirror>,
    /// The medium the job was planned and emitted on
    /// ([`crate::roll::cut_media`]): on a roll of a plotter that mirrors,
    /// the job's own roll; else the preset's medium. The simulator rounds
    /// on its device grid.
    pub media: flatcraft_device::Media,
    /// How the job starts at the origin of a roll ([`JobInput::start`]).
    pub start: Option<Start>,
}

/// The failure when a job planned only for the float simulation is sent.
pub const SIMULATION_ONLY: &str = "internal: this job was planned only for the float simulation, in exact numbers the plotter cannot take, so it is not sent. Build the job again.";

/// The failure when a built job is sent with another plotter profile than
/// it was built for, or with the same one after its settings changed.
pub const BUILT_FOR_OTHER_PLOTTER: &str = "internal: the job was built for another plotter preset or for other settings of it, so it is not sent. Build the job again.";

/// Replaces line breaks and other control characters with spaces, so a note
/// stays on one listing line.
fn one_line(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// The warning of a test pattern left out of the job because a one-off
/// send cut it on its own already (`Object::cut_alone`).
pub fn cut_alone_warning(name: &str) -> String {
    format!(
        "'{}' was cut on its own already, so it is left out. Put it back to cut it again.",
        one_line(name)
    )
}

/// Listing note of one toolpath. The File Output listing, `job.preview`
/// and the Debug panel show it to people and agents, so keep the format
/// stable. A single lap reads `pass {p}`; a ring of chained laps reads
/// `passes {p}-{q}` (for example `passes 1-3`).
fn note(
    id: ObjectId,
    name: &str,
    path: usize,
    label: Option<&str>,
    pass: u32,
    laps: u32,
) -> String {
    let label = label
        .map(|l| format!(" [{}]", one_line(l)))
        .unwrap_or_default();
    let passes = if laps > 1 {
        format!("passes {pass}-{}", last_pass(pass, laps))
    } else {
        format!("pass {pass}")
    };
    format!(
        "object {} '{}', path {path}{label}, {passes}",
        id.0,
        one_line(name)
    )
}

/// Listing note of a weed toolpath, numbered from 1: `weed line {n},
/// pass {p}`, `weed box {n}, passes {p}-{q}`, or `weed box {n} piece, pass
/// {p}` for a band piece of a box (no mat).
fn weed_note(t: &flatcraft_path::Toolpath, pass: u32, laps: u32) -> String {
    let n = t.source.path_index + 1;
    let what = match (
        t.source.object == flatcraft_path::weed::WEED_BOX_OBJECT,
        t.closed,
    ) {
        (true, true) => format!("weed box {n}"),
        (true, false) => format!("weed box {n} piece"),
        _ => format!("weed line {n}"),
    };
    format!("{what}, {}", passes_text(pass, laps))
}

fn passes_text(pass: u32, laps: u32) -> String {
    if laps > 1 {
        format!("passes {pass}-{}", last_pass(pass, laps))
    } else {
        format!("pass {pass}")
    }
}

/// The warning when weed boxes do not fit inside the cutting area.
/// `at_origin`: the job starts at the origin of a roll, where its place in
/// Layout does not matter.
pub(crate) fn weed_box_warning(dropped: usize, per_object: bool, at_origin: bool) -> String {
    let what = if per_object && dropped > 1 {
        format!("{dropped} weed boxes do not fit")
    } else if per_object {
        "1 weed box does not fit".to_string()
    } else {
        "The weed box does not fit".to_string()
    };
    let it = if dropped > 1 { "they are" } else { "it is" };
    if at_origin {
        return format!(
            "{what} on the roll with 1 mm to spare around the design, so {it} not cut. Make the design or the weed box margin smaller."
        );
    }
    format!(
        "{what} inside the cutting area with 1 mm to spare around the design, so {it} not cut. Move the design away from the edge or make the weed box margin smaller."
    )
}

/// The warning when weed boxes would cut material that is kept.
pub(crate) fn weed_box_blocked_warning(blocked: usize) -> String {
    if blocked == 1 {
        "A weed box would cut through material you keep, so it is not cut.".to_string()
    } else {
        format!("{blocked} weed boxes would cut through material you keep, so they are not cut.")
    }
}

/// The number of the last pass in a toolpath of `laps` chained laps that
/// starts with pass `pass`.
fn last_pass(pass: u32, laps: u32) -> u32 {
    pass.saturating_add(laps.max(1) - 1)
}

/// What the points of a plan are, for the emitter's compensation check.
fn geometry_kind(c: AppliedCompensation) -> GeometryKind {
    match c {
        AppliedCompensation::Tip => GeometryKind::Tip,
        AppliedCompensation::Host { offset_mm } => GeometryKind::HostAxis { offset_mm },
        AppliedCompensation::HostCalibration => GeometryKind::HostCalibration,
    }
}

/// The warning when the plan left out paths shorter than half a device
/// step. With [`collapsed_warning`] it counts every path that is not cut
/// for being too small, each path once: the plan drops these before the
/// emitter sees them.
pub(crate) fn dropped_short_warning(n: usize) -> String {
    if n == 1 {
        "1 path is shorter than half a plotter step and is not cut.".to_string()
    } else {
        format!("{n} paths are shorter than half a plotter step and are not cut.")
    }
}

/// The warnings a plan itself gives, once per job, in this order: paths
/// too short to cut, weed boxes left out (`per_object`: the job weeds a
/// box per object) or blocked, no room for the alignment cut, and what
/// rounding to plotter steps left
/// ([`rounding_warnings`]). The job build and the offset series both use
/// it.
/// `earlier`: only earlier cuts leave no room for the alignment cut.
pub(crate) fn plan_warnings(
    plan: &CutPlan,
    per_object: bool,
    at_origin: bool,
    earlier: bool,
) -> Vec<String> {
    let mut out = Vec::new();
    if plan.dropped_short > 0 {
        out.push(dropped_short_warning(plan.dropped_short));
    }
    if plan.dropped_weed_boxes > 0 {
        out.push(weed_box_warning(
            plan.dropped_weed_boxes,
            per_object,
            at_origin,
        ));
    }
    if plan.blocked_weed_boxes > 0 {
        out.push(weed_box_blocked_warning(plan.blocked_weed_boxes));
    }
    if plan.freed_early > 0 {
        out.push(freed_early_warning(plan.freed_early));
    }
    if plan.alignment == Alignment::NoRoom {
        let why = match earlier {
            true => NO_ROOM_BESIDE_EARLIER,
            false => NO_ROOM_TO_ALIGN,
        };
        out.push(why.to_string());
    }
    out.extend(rounding_warnings(&plan.rounding));
    out
}

/// The note when `plan` goes past the edge of its roll ([`crate::reach`]).
pub(crate) fn past_the_roll(
    plan: &CutPlan,
    plotter: &PlotterProfile,
    media_id: &str,
    job: &JobSettings,
) -> Option<String> {
    let cuts = crate::jobs::state::Bounds::of_plan(plan);
    crate::reach::note(plotter, media_id, job.roll_width_mm, cuts)
}

/// The note when no free spot was found for the alignment cut. The blade
/// then turns at the first shape, as in every job before 0.4.0.
pub const NO_ROOM_TO_ALIGN: &str = "No free spot for a warm-up cut near the first shape, so its first corner may get a tiny tail. A bit of free space beside it helps.";

/// [`NO_ROOM_TO_ALIGN`] when there would be a spot without the earlier cuts on
/// the sheet.
pub const NO_ROOM_BESIDE_EARLIER: &str = "The earlier cuts on this sheet leave no free spot for a warm-up cut near the first shape, so its first corner may get a tiny tail. A bit more distance to them helps.";

/// The warning that `n` holes or inner pieces of a visible outline are cut
/// after their piece comes free: without a mat the sheet only feeds
/// forward, and every cut around the piece lies further up.
pub(crate) fn freed_early_warning(n: usize) -> String {
    let what = if n == 1 {
        "1 hole or inner piece of a visible outline is".to_string()
    } else {
        format!("{n} holes or inner pieces of a visible outline are")
    };
    format!(
        "{what} cut after the piece around it is already free: without a mat the sheet only feeds forward, so the cuts are made top to bottom. The free piece can shift before its holes are cut. Use a mat for this design, or let a front object cover less of the piece's lower edge."
    )
}

/// The warnings of rounding host runs to plotter steps: blade moves at a
/// start or a corner (lead-ins, swivels, overshoots) it could not keep
/// fully out of a piece you keep, and moves that still push the blade.
/// Each once per job, only when it happened.
pub(crate) fn rounding_warnings(r: &flatcraft_path::quantize::RoundReport) -> Vec<String> {
    let mut out = Vec::new();
    match r.kept_left {
        0 => {}
        1 => out.push("1 blade move at a start or a corner could not be kept fully out of a piece you keep after rounding to plotter steps. Run the simulation to see where.".to_string()),
        n => out.push(format!("{n} blade moves at a start or a corner could not be kept fully out of a piece you keep after rounding to plotter steps. Run the simulation to see where.")),
    }
    match r.pushes_kept {
        0 => {}
        1 => out.push("1 blade move still pushes the blade from behind after rounding to plotter steps. Run the simulation to see where.".to_string()),
        n => out.push(format!("{n} blade moves still push the blade from behind after rounding to plotter steps. Run the simulation to see where.")),
    }
    out
}

/// The warning when the emitter left out paths whose points all round to
/// one plotter step.
pub(crate) fn collapsed_warning(n: usize) -> String {
    if n == 1 {
        "1 path fits inside one plotter step and is not cut.".to_string()
    } else {
        format!("{n} paths fit inside one plotter step and are not cut.")
    }
}

/// The warning when host compensation steers with another offset than the
/// plotter's blade offset.
pub(crate) fn offset_mismatch_warning(host_mm: f64, blade_mm: f64) -> String {
    format!(
        "Host compensation uses {host_mm} mm, the blade offset is {blade_mm} mm. The simulator uses the blade offset."
    )
}

/// How far apart the host offset and the blade offset may be before the
/// job warns: closer is the same number typed twice.
const OFFSET_SAME_MM: f64 = 1e-9;

/// Where the knife is steered for `plotter` on `media` with `strategy`:
/// the tip path for firmware and no compensation; host compensation with
/// the profile's offset, rounded to the plotter's device grid (so plan,
/// preview, simulation and send share the points the plotter gets). The
/// pivot threshold is the larger of the profile's and the strategy's, so
/// a profile can only make it coarser.
fn compensation(
    plotter: &PlotterProfile,
    media: &flatcraft_device::Media,
    strategy: &StrategySettings,
) -> Compensation {
    match plotter.knife_compensation {
        KnifeCompensation::Host {
            offset_mm,
            pivot_threshold_deg,
        } => Compensation::Host(HostSettings {
            device_grid: Some(flatcraft_device::gpgl::quantize::device_grid(
                plotter, media,
            )),
            ..HostSettings::new(
                offset_mm,
                pivot_threshold_deg.max(strategy.host_pivot_threshold_deg),
            )
        }),
        KnifeCompensation::Firmware { .. } | KnifeCompensation::None => Compensation::Tip,
    }
}

/// Which way the feed bands of a job on `media` run: up from the device
/// home on a roll whose feed axis is mirrored, else down from the top.
fn feed_direction(
    plotter: &PlotterProfile,
    media: &flatcraft_device::Media,
) -> flatcraft_path::feed::FeedDirection {
    if media.is_roll() && plotter.axis.mirror_y {
        flatcraft_path::feed::FeedDirection::Up {
            origin_y: plotter.home_mm(media).y,
        }
    } else {
        flatcraft_path::feed::FeedDirection::Down
    }
}

/// The corner mode of a material, for the knife stage.
fn corner_mode(spec: CornerModeSpec) -> CornerMode {
    match spec {
        CornerModeSpec::Arc => CornerMode::Arc,
        CornerModeSpec::LiftOvershoot { overshoot_mm } => {
            CornerMode::LiftOvershoot { overshoot_mm }
        }
    }
}

/// An export machine writes a file for other cutting software: its job
/// has no plotter commands to build or show.
pub const NO_PLOTTER_COMMANDS: &str = "This machine writes a file for other cutting software, so its job has no plotter commands. Send the job to write the file.";

/// Problems the person can fix (settings, placement, media, a plan made
/// for another knife compensation) are refusals; broken profiles and
/// internal errors are failures. `language` names the plotter language
/// ("GPGL", "HPGL") in the text.
fn emit_error(e: EmitError, language: &str) -> CommandError {
    if matches!(e, EmitError::NotGpgl | EmitError::NotHpgl) {
        return CommandError::Refused(NO_PLOTTER_COMMANDS.into());
    }
    let text = format!("cannot build the {language} job: {e}");
    match e {
        EmitError::OutOfRange { .. }
        | EmitError::CoordinateOutOfRange { .. }
        | EmitError::UnknownMedia { .. }
        | EmitError::NoMatCode { .. }
        | EmitError::EmptyJob => CommandError::Refused(text),
        EmitError::CompensationMismatch { profile, geometry } => {
            let fix = if geometry == GeometryKind::HostCalibration.describe() {
                "An offset test series needs Host knife compensation: set it in the plotter preset in Machines, under Presets."
            } else if profile == "host" {
                "Build the job again, so it is planned for this plotter preset."
            } else {
                "Build the job again, so it is planned for this plotter preset, or set Host knife compensation in Machines, under Presets."
            };
            CommandError::Refused(format!("{text}. {fix}"))
        }
        EmitError::SpeedInPath { .. } => CommandError::Refused(format!(
            "{text}. Build the job again, so it is planned for this plotter preset and speed."
        )),
        EmitError::DialectNotSupported
        | EmitError::NotGpgl
        | EmitError::NotHpgl
        | EmitError::EmptyDraw
        | EmitError::InvalidProfile { .. } => CommandError::Failed(text),
    }
}

/// The refusal of a plan whose axis runs do not fit its own compensation.
pub const PLAN_MISMATCH: &str = "internal: compensation mismatch in the plan";

/// The names of a job's objects and the source index and label of every
/// cut piece, for the listing notes. A toolpath's `path_index` is the index
/// of its piece in the object's [`CutPiece`] list; the note names the
/// piece's source path.
struct NoteNames<'a> {
    names: std::collections::BTreeMap<ObjectId, &'a str>,
    pieces: std::collections::BTreeMap<ObjectId, Arc<Vec<CutPiece>>>,
}

impl<'a> NoteNames<'a> {
    fn of(objects: &'a [JobObject], cut: &CutGeometry) -> Self {
        let names = objects.iter().map(|o| (o.id, o.name.as_str())).collect();
        Self {
            names,
            pieces: cut.per_object.clone(),
        }
    }

    /// The listing note of toolpath `t`, without a run number.
    fn note(&self, t: &Toolpath) -> String {
        match t.kind {
            ToolpathKind::Weed => weed_note(t, t.pass, t.laps),
            ToolpathKind::Alignment => "warm-up cut".to_string(),
            ToolpathKind::Cut => {
                let id = t.source.object;
                let name = self.names.get(&id).copied().unwrap_or("");
                let piece = self
                    .pieces
                    .get(&id)
                    .and_then(|p| p.get(t.source.path_index));
                // A piece of several source paths has no one index: it is
                // named by its own.
                let path = piece.and_then(|p| p.source).unwrap_or(t.source.path_index);
                let label = piece.and_then(|p| p.label.as_deref());
                note(id, name, path, label, t.pass, t.laps)
            }
        }
    }
}

/// The listing note of every toolpath of `plan`, without run numbers:
/// what `job.simulate` names a toolpath by.
pub(crate) fn toolpath_notes(
    plan: &CutPlan,
    objects: &[JobObject],
    cut: &CutGeometry,
) -> Vec<String> {
    let names = NoteNames::of(objects, cut);
    plan.toolpaths.iter().map(|t| names.note(t)).collect()
}

/// For each toolpath of `result`'s plan, whether it is really cut (see
/// [`JobResult::cut_toolpaths`]).
pub(crate) fn cut_mask(result: &JobResult) -> Vec<bool> {
    dropped_paths(&result.plan, &result.job.collapsed)
        .into_iter()
        .map(|out| !out)
        .collect()
}

/// How many blade-down runs toolpath `t` is emitted as.
fn run_count(t: &Toolpath) -> usize {
    t.axis.as_ref().map_or(1, Vec::len)
}

/// The paths a plan sends: one per blade-down run, the alignment stroke
/// included, each with its speeds and its listing note. A toolpath of
/// several runs gets ` run {k}` (from 1) on each note.
fn emit_paths(plan: &CutPlan, objects: &[JobObject], cut: &CutGeometry) -> Vec<EmitPath> {
    let names = NoteNames::of(objects, cut);
    plan.toolpaths
        .iter()
        .flat_map(|t| {
            let text = names.note(t);
            let several = run_count(t) > 1;
            t.runs()
                .into_iter()
                .enumerate()
                .map(move |(k, r)| EmitPath {
                    points: r.points,
                    note: if several {
                        format!("{text} run {}", k + 1)
                    } else {
                        text.clone()
                    },
                    speeds: r.speed,
                })
        })
        .collect()
}

/// Emits a plan for `plotter`: the one way from a [`CutPlan`] to GPGL or
/// HPGL bytes, by the plotter's protocol. The geometry kind is what the
/// plan says it applied, never a claim of the caller, and every toolpath
/// must carry axis runs exactly when that compensation is host
/// compensation: a plan that does not is refused before anything is
/// emitted. The emitter then refuses geometry that does not fit the
/// plotter's knife compensation. `objects` and the pieces of `cut` name
/// the toolpaths in the listing. `end` is where the head stops after the
/// last cut of a roll ([`JobInput::end`]); on a mat it changes nothing.
pub fn emit_plan(
    plan: &CutPlan,
    objects: &[JobObject],
    cut: &CutGeometry,
    plotter: &PlotterProfile,
    media_id: &str,
    settings: &CutSettings,
    end: JobEnd,
) -> Result<EmittedJob, CommandError> {
    let host = matches!(
        plan.compensation,
        AppliedCompensation::Host { .. } | AppliedCompensation::HostCalibration
    );
    // Every kind, not only cuts: under host compensation the knife stage
    // gives weed lines and the alignment stroke axis runs too, and an axis
    // run sent as a tip path would cut off the intended line.
    if plan.toolpaths.iter().any(|t| t.axis.is_some() != host) {
        return Err(CommandError::Failed(PLAN_MISMATCH.into()));
    }
    let paths = emit_paths(plan, objects, cut);
    let geometry = geometry_kind(plan.compensation);
    match plotter.protocol {
        // HPGL has no speed, force or passes commands: `settings` is not used.
        Protocol::Hpgl { .. } => {
            flatcraft_device::hpgl::emit_job_ending(&paths, geometry, plotter, media_id, end)
                .map_err(|e| emit_error(e, "HPGL"))
        }
        // An export machine reaches the GPGL emitter, which refuses it.
        Protocol::Gpgl { .. } | Protocol::Export { .. } => {
            emit_job_ending(&paths, geometry, plotter, media_id, settings, end)
                .map_err(|e| emit_error(e, "GPGL"))
        }
    }
}

/// For each toolpath of `plan`, whether the emitter left out every one of
/// its runs because each rounds to one device point (`collapsed`, the
/// indexes of the emitted runs, in order).
fn dropped_paths(plan: &CutPlan, collapsed: &[usize]) -> Vec<bool> {
    let mut first = 0;
    plan.toolpaths
        .iter()
        .map(|t| {
            let runs = first..first + run_count(t);
            first = runs.end;
            runs.clone().all(|i| collapsed.binary_search(&i).is_ok())
        })
        .collect()
}

/// How many paths of `plan` the emitter left out. A path counts once:
/// only its first pass is looked at, the alignment stroke never.
pub(crate) fn paths_not_cut(plan: &CutPlan, collapsed: &[usize]) -> usize {
    plan.toolpaths
        .iter()
        .zip(dropped_paths(plan, collapsed))
        .filter(|(t, out)| *out && t.pass == 1 && t.kind != ToolpathKind::Alignment)
        .count()
}

/// The build's warning about `name`, a member of an Auto-arrange or
/// Auto-copy group that does not fit its frame, or (`outline`) a linked
/// outline whose every original is such a member. One text for both
/// kinds: a warning list can hold members of both.
pub(crate) fn overflow_warning(name: &str, outline: bool) -> String {
    if outline {
        format!(
            "'{}' outlines only objects that don't fit their group's frame, so it is not cut.",
            one_line(name)
        )
    } else {
        format!(
            "'{}' does not fit its group's frame, so it is not cut.",
            one_line(name)
        )
    }
}

/// One object as the job build reads it. The geometry `Arc` is shared with
/// the document, so taking a [`JobInput`] is cheap.
#[derive(Debug, Clone)]
pub struct JobObject {
    pub id: ObjectId,
    pub name: String,
    /// The step it is cut in: the cut geometry works out welds, covering
    /// and bridges among the objects of one step only.
    pub step: StepId,
    pub visible: bool,
    /// Whether it is cut ([`crate::offset::object_is_cut`]): false for a
    /// hidden object, one the person set to skip, and an original a linked
    /// outline greys. The one value every reader of the input goes by.
    pub cut_enabled: bool,
    /// The linked outline (id, name and what it does on the cut) that
    /// leaves this original uncut ([`crate::offset::links::greyed`]);
    /// `None` when no outline greys it.
    pub greyed_by: Option<crate::offset::links::GreyedBy>,
    /// The Auto-arrange group whose overflow it is: it does not fit the
    /// group's frame and waits under it, so it is not cut, not exported
    /// and not checked for its place ([`Document::overflow_leaves`]).
    pub overflow_of: Option<ObjectId>,
    /// The kind of the group in `overflow_of`, for the texts that name it.
    pub overflow_kind: Option<crate::auto_group::Kind>,
    /// A test pattern a one-off send cut already
    /// ([`flatcraft_core::document::Object::cut_alone`]): not cut, and
    /// the build says why, until it is put back.
    pub cut_alone: bool,
    pub transform: Transform,
    pub local_bounds: kurbo::Rect,
    pub cut: CutOptions,
    /// What is kept after cutting: the planner keeps lead-ins and
    /// overshoots in the waste.
    pub keep: KeepMode,
    pub geometry: Arc<Vec<CutPath>>,
    /// The group of linked copies it belongs to: a fix of shared settings
    /// changes every member.
    pub link_group: Option<GroupId>,
    /// What it counts as for the weed box per object: its top-level group
    /// (see [`flatcraft_core::nodes`]), or itself.
    pub unit: ObjectId,
    /// The test pattern it is
    /// ([`flatcraft_core::document::Object::test_pattern`]): its square
    /// without overcut is cut without overcut ([`JobInput::piece_overcuts`]),
    /// and the report offers to fit its width to the cutting area.
    pub test_pattern: Option<flatcraft_core::test_pattern::TestPattern>,
    /// What the hints need of a linked outline; `None` for any other
    /// object.
    pub outline: Option<OutlineFacts>,
    /// What the hints need of its shape edits; `None` for an object
    /// without them.
    pub shapes: Option<ShapeFacts>,
    /// The shapes the person hid inside it, in its own mm: not cut, but they
    /// may be cut already ([`crate::sheet`]).
    pub hidden_shapes: Option<Arc<Vec<CutPath>>>,
    /// True for a text ([`flatcraft_core::document::Object::text`]): its
    /// shapes are not edited, so the hints do not offer Edit shapes.
    pub text: bool,
    /// Whether it is handwriting: its strokes are for a pen.
    pub handwriting: bool,
    /// True for a basic shape
    /// ([`flatcraft_core::document::Object::basic_shape`]): its shapes are
    /// not edited before it is converted to paths, so the hints do not
    /// offer Edit shapes.
    pub basic_shape: bool,
    /// Whether it follows a file on disk, so it can be read again from there.
    pub linked: bool,
    /// The line, width and hosts of a bridge
    /// ([`flatcraft_core::document::Object::bridge`]); `None` for any
    /// other object.
    pub bridge: Option<crate::bridge::BridgeFacts>,
    /// The style of each of its lines ([`crate::line_styles::resolve`]);
    /// `None` when every line is cut solid.
    pub line_styles: Option<Arc<crate::line_styles::RingStyles>>,
    /// The original it projects (see `object.project`), itself when it is
    /// no projection: the objects of one family share it.
    pub original: ObjectId,
}

/// The shape edits of an object as the hints read them.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeFacts {
    /// How many shapes and holes are hidden themselves: one held by a
    /// hidden one is not counted again. Before the first build every
    /// hidden edit counts.
    pub hidden: usize,
    /// The shapes and holes whose edits make lines cross, or a hole leave
    /// its shape, where the base did not; sorted.
    pub crossing: Vec<ShapeRef>,
}

impl ShapeFacts {
    fn of(o: &flatcraft_core::document::Object) -> Option<Self> {
        let shapes = o.shapes.as_ref()?;
        let built = shapes.basis.0.as_ref();
        Some(Self {
            hidden: built.map_or_else(
                || shapes.hidden(),
                |b| crate::shapes::apply::hidden_count(&b.index, &b.edits),
            ),
            crossing: built.map(|b| b.crossing.clone()).unwrap_or_default(),
        })
    }
}

/// A linked outline as the hints read it: what it is made from and what
/// its last build found.
#[derive(Debug, Clone, PartialEq)]
pub struct OutlineFacts {
    /// The originals it follows that still exist, in listed order.
    pub sources: Vec<ObjectId>,
    /// Their names joined with ", ", for the hints that name the original.
    pub source_name: String,
    pub distance_mm: f64,
    pub side: flatcraft_core::offset::Side,
    /// The build left nothing of the outline.
    pub vanished: bool,
    /// How many parts of the originals have no outline.
    pub parts_lost: usize,
}

impl OutlineFacts {
    fn of(doc: &Document, o: &flatcraft_core::document::Object) -> Option<Self> {
        let offset = o.offset.as_ref()?;
        let sources = crate::offset::links::sources_of(doc, o);
        let facts = offset
            .basis
            .0
            .as_ref()
            .map(|b| b.facts.clone())
            .unwrap_or_default();
        Some(Self {
            sources: sources.iter().map(|s| s.id).collect(),
            source_name: sources
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            distance_mm: offset.distance_mm,
            side: offset.side,
            vanished: facts.vanished,
            parts_lost: facts.parts_lost,
        })
    }
}

/// Two inputs are equal when the same geometry `Arc` is placed the same
/// way. The comparison never walks the geometry, so a GUI can compare
/// inputs every frame; it holds the `Arc`s, so an address cannot be reused.
impl PartialEq for JobObject {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.name == other.name
            && self.step == other.step
            && self.visible == other.visible
            && self.cut_enabled == other.cut_enabled
            && self.greyed_by == other.greyed_by
            && self.overflow_of == other.overflow_of
            && self.overflow_kind == other.overflow_kind
            && self.cut_alone == other.cut_alone
            && self.transform == other.transform
            && self.local_bounds == other.local_bounds
            && self.cut == other.cut
            && self.keep == other.keep
            && Arc::ptr_eq(&self.geometry, &other.geometry)
            && self.link_group == other.link_group
            && self.unit == other.unit
            && self.test_pattern == other.test_pattern
            && self.outline == other.outline
            && self.shapes == other.shapes
            && same_shapes(self.hidden_shapes.as_ref(), other.hidden_shapes.as_ref())
            && self.text == other.text
            && self.handwriting == other.handwriting
            && self.basic_shape == other.basic_shape
            && self.linked == other.linked
            && self.bridge == other.bridge
            && crate::cutgeom::same_styles(self.line_styles.as_ref(), other.line_styles.as_ref())
    }
}

/// Whether two objects hide the same shapes: the same `Arc` or none.
pub(crate) fn same_shapes(a: Option<&Arc<Vec<CutPath>>>, b: Option<&Arc<Vec<CutPath>>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (a, b) => a.is_none() && b.is_none(),
    }
}

/// Everything a job build reads, taken from a session under its lock, so
/// the build itself can run without the lock ([`build_input`]).
#[derive(Debug, Clone, PartialEq)]
pub struct JobInput {
    pub objects: Vec<JobObject>,
    pub job: JobSettings,
    pub plotter: PlotterProfile,
    /// What the first step cuts with on this plotter, from the material
    /// database ([`Session::resolve_material`]). Its values are the
    /// resolved ones; the step's overrides win in the build, and the
    /// source says [`flatcraft_materials::ValueSource::Override`] when one
    /// differs.
    pub material: MaterialProfile,
    /// The object pairs whose hints the person turned off
    /// (`Document::ignored_pairs`).
    pub ignored_pairs: Vec<flatcraft_core::document::IgnoredPair>,
    /// The top-level groups whose close-members hint is turned off
    /// (`Document::ignored_groups`).
    pub ignored_groups: Vec<ObjectId>,
    /// The other hints the person hid (`Document::hidden_issues`). Only the
    /// report reads these three: nothing that is cut depends on them.
    pub hidden_issues: Vec<flatcraft_core::document::HiddenIssue>,
    /// The name of every group, for the hints that name one.
    pub group_names: std::collections::BTreeMap<ObjectId, String>,
    /// The layout of every Auto-arrange group, for the hint about objects
    /// that do not fit.
    pub auto_layouts: std::collections::BTreeMap<ObjectId, flatcraft_core::auto_arrange::Layout>,
    /// How many members (units) of every auto group wait under its frame,
    /// for the note of an Auto-copy group, which counts copies.
    pub auto_waiting: std::collections::BTreeMap<ObjectId, usize>,
    /// The frames a free spot keeps clear of
    /// ([`crate::auto_group::taken_frames`]).
    pub auto_frames: Vec<kurbo::Rect>,
    /// The cut geometry of `objects` (see [`JobInput::cut_geometry`]).
    pub cut: CutSeed,
    /// The job's mirror answer and the steps cut from the back.
    pub mirror: crate::mirror::MirrorFacts,
    /// How this input is cut: `Some` once [`JobInput::flipped`] flipped
    /// its step. A flipped input is never the document's: its geometry
    /// never goes into the document's cache.
    pub cut_mirror: Option<flatcraft_core::document::Mirror>,
    /// The flip of a cut that mirrors each group in place, for the check of
    /// pairs, whether this input is flipped already or is still the design.
    pub in_place: Option<InPlace>,
    /// The lines of the document that no step cuts
    /// ([`report::cut_nowhere_issues`]), read from the whole document
    /// even for the input of one step, as every step counts.
    pub cut_nowhere: Vec<report::NowhereIssue>,
    /// On a roll of a plotter that mirrors: the end of the whole
    /// document's design ([`crate::roll::mirror_end`]), so the input of
    /// one step, or of a one-off send, mirrors across the same roll as
    /// the whole job. `None` elsewhere: the input's own objects give the
    /// roll's length.
    pub roll_end_mm: Option<f64>,
    /// Where the head stops after the last cut of a roll
    /// ([`crate::roll::end_of_step`]); on a mat always the origin.
    pub end: JobEnd,
    /// What else lies on the sheet, for the alignment cut
    /// ([`crate::sheet`]). Empty for a step that gets none, so another step
    /// changes nothing here.
    pub sheet: Sheet,
    /// Set once [`JobInput::moved`] moved the objects to the origin of the
    /// roll. Such an input is the cut's, never the document's.
    pub start: Option<Start>,
    /// The blade offset the room of the whole job on a roll is worked out
    /// with ([`JobInput::in_job_on`]), `None` for that of `plotter`.
    pub placing_offset_mm: Option<f64>,
    /// The whole job is larger than the roll, so no part of it is built.
    pub too_large: Option<Oversize>,
    /// How the design lies to the earlier cuts on its sheets. Only the
    /// report reads it, and only who asks for one fills it in.
    pub earlier: Option<crate::earlier::around::Found>,
    /// Where the alignment cut may not go because of earlier cuts
    /// ([`JobInput::keeping_off`]).
    pub no_go: crate::earlier::around::NoGo,
}

/// The flip of a cut that mirrors each group in place.
#[derive(Debug, Clone, PartialEq)]
pub struct InPlace {
    pub flip: Arc<crate::mirror::CutFlip>,
    /// The objects of the input are flipped already.
    pub done: bool,
}

/// The cut geometry of a [`JobInput`]: a cached build to start from (the
/// document's, see `DocState::cut_geometry`), and the geometry once it was
/// asked for. Two seeds are always equal: the geometry follows from the
/// input's objects and profiles, and a seed only saves time (a stale seed
/// is checked object by object and never gives a wrong piece). So a new
/// seed never makes a window build its plan again.
#[derive(Debug, Clone, Default)]
pub struct CutSeed {
    seed: Option<Arc<CutGeometry>>,
    /// Set for objects that were moved: their cut is worked out where they
    /// were, then moved as a whole.
    moved: Option<Moved>,
    resolved: std::sync::OnceLock<Arc<CutGeometry>>,
    /// The key under which workers share one build (see [`ShareKey`]).
    share: Option<ShareKey>,
}

impl CutSeed {
    /// A seed that starts from `seed`.
    pub fn new(seed: Option<Arc<CutGeometry>>) -> Self {
        Self {
            seed,
            ..Self::default()
        }
    }

    /// Where the input's objects were, when they were moved.
    pub(crate) fn moved_from(&self) -> Option<Moved> {
        self.moved.clone()
    }

    pub(crate) fn set_moved(&mut self, moved: Option<Moved>) {
        self.moved = moved;
    }

    /// The seed of the same objects once each of them is moved by `by`;
    /// `objects` are they before that.
    fn moved(self, objects: &[JobObject], by: kurbo::Vec2) -> Self {
        // Moved before: the first place counts, and what was built there.
        if let Some(before) = &self.moved {
            let moved = Moved {
                by: before.by + by,
                ..before.clone()
            };
            return Self {
                moved: Some(moved),
                ..Self::new(self.seed)
            };
        }
        Self {
            moved: Some(Moved::of(objects, by)),
            ..Self::new(self.resolved.into_inner().or(self.seed))
        }
    }
}

/// Where the objects of an input were before they were moved.
#[derive(Debug, Clone)]
pub(crate) struct Moved {
    /// The centre of each. Kept as it was and not worked out from the
    /// move, so a cut that is there already fits exactly.
    from: Arc<std::collections::BTreeMap<ObjectId, kurbo::Point>>,
    by: kurbo::Vec2,
}

impl Moved {
    /// The move by `by` of `objects`, which are still where they were.
    pub(crate) fn of(objects: &[JobObject], by: kurbo::Vec2) -> Self {
        let from = objects.iter().map(|o| (o.id, o.transform.center_mm));
        Self {
            from: Arc::new(from.collect()),
            by,
        }
    }

    /// The moved `objects` where they were.
    fn back(&self, objects: &[JobObject]) -> Vec<JobObject> {
        let mut out = objects.to_vec();
        for o in &mut out {
            let c = &mut o.transform.center_mm;
            *c = self.from.get(&o.id).copied().unwrap_or(*c - self.by);
        }
        out
    }
}

/// The key under which the window's workers share one build of the cut
/// geometry: the document, its revision, the profiles' revision and the
/// material data's revision (`MaterialsState::revision`). Two
/// inputs with the same key have the same objects and the same knife, so
/// while one worker builds, another one of the same key waits for that
/// build instead of making its own. Only workers wait; a frame never
/// builds (it reads `cut_geometry_if_ready`).
pub type ShareKey = (u64, u64, u64, u64);

/// One build of a shared key: its result once it ended (`Some(None)` when
/// it stopped), and how many wait for it.
#[derive(Default)]
struct Flight {
    result: std::sync::Mutex<Option<Option<Arc<CutGeometry>>>>,
    done: std::sync::Condvar,
    waiting: std::sync::atomic::AtomicUsize,
}

/// The shared builds running now, and the last one that ended (held
/// weakly: the document's cache keeps it alive while it is used).
#[derive(Default)]
struct Flights {
    running: std::collections::HashMap<ShareKey, Arc<Flight>>,
    last: Option<(ShareKey, std::sync::Weak<CutGeometry>)>,
}

static FLIGHTS: std::sync::LazyLock<std::sync::Mutex<Flights>> =
    std::sync::LazyLock::new(Default::default);

/// How many cut geometry builds keyed inputs started, per key, for the
/// last [`CUT_BUILDS_KEPT`] keys. Test instrumentation: only with the
/// `build-counters` feature, which the tests turn on through their
/// dev-dependencies, so the app never counts.
#[cfg(feature = "build-counters")]
static CUT_BUILDS: std::sync::Mutex<std::collections::VecDeque<(ShareKey, u64)>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());

/// How many keys [`CUT_BUILDS`] remembers. Large, because `cargo test`
/// runs the tests of one binary as threads of one process: the keys of
/// the other tests must not push out a key between a test's build and its
/// read.
#[cfg(feature = "build-counters")]
const CUT_BUILDS_KEPT: usize = 4096;

/// How often a waiting worker looks at its own stop flag.
const SHARE_POLL: std::time::Duration = std::time::Duration::from_millis(10);

fn flights() -> std::sync::MutexGuard<'static, Flights> {
    FLIGHTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// How many builds of the cut geometry inputs with the share key `key`
/// started, leaving out the ones their seed answered (tests: two workers
/// of one key start one). Per key, so other documents and tests running
/// at the same time do not count. Only with the `build-counters` feature.
#[cfg(feature = "build-counters")]
pub fn cut_builds(key: ShareKey) -> u64 {
    CUT_BUILDS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .find(|(k, _)| *k == key)
        .map_or(0, |(_, n)| *n)
}

/// How many workers wait for the running build of `key` (tests).
pub fn waiting_for(key: ShareKey) -> usize {
    flights()
        .running
        .get(&key)
        .map_or(0, |f| f.waiting.load(std::sync::atomic::Ordering::SeqCst))
}

/// The cut geometry of `key`: the build another worker runs for it, or the
/// one that just ended, else `build`, which then runs here and is shared
/// with every worker that asks meanwhile. A waiting worker gives up with
/// `None` when its own `stop` says so; when the build it waits for stopped,
/// it builds itself.
fn shared_build(
    key: ShareKey,
    stop: &dyn Fn() -> bool,
    build: impl FnOnce() -> Option<Arc<CutGeometry>>,
) -> Option<Arc<CutGeometry>> {
    use std::sync::atomic::Ordering;
    let mut build = Some(build);
    loop {
        let (flight, mine) = {
            let mut f = flights();
            if let Some((k, g)) = &f.last
                && *k == key
                && let Some(g) = g.upgrade()
            {
                return Some(g);
            }
            match f.running.get(&key) {
                Some(flight) => (flight.clone(), false),
                None => {
                    let flight = Arc::new(Flight::default());
                    f.running.insert(key, flight.clone());
                    (flight, true)
                }
            }
        };
        if mine {
            // Ends the flight even when the build panics: the waiters then
            // see a stopped build and build themselves, and the key is free
            // for the next ask.
            let mut guard = FlightGuard {
                key,
                flight,
                ended: false,
            };
            let got = build.take().and_then(|b| b());
            guard.end(got.clone());
            return got;
        }
        flight.waiting.fetch_add(1, Ordering::SeqCst);
        let waited = loop {
            {
                let r = flight
                    .result
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(got) = r.as_ref() {
                    break Some(got.clone());
                }
                let (r, _) = flight
                    .done
                    .wait_timeout(r, SHARE_POLL)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(got) = r.as_ref() {
                    break Some(got.clone());
                }
            }
            // Asked outside the lock: a stop flag is the caller's code.
            if stop() {
                break None;
            }
        };
        flight.waiting.fetch_sub(1, Ordering::SeqCst);
        match waited {
            // Stopped here: nothing is kept.
            None => return None,
            Some(Some(g)) => return Some(g),
            // The other build stopped (a newer state was asked, or it
            // panicked): build here; the loop starts one. This worker still
            // needs the geometry of this key, so its build runs under its
            // own stop flag only. `cut_geometry` (the plan) has none: a
            // plan is never stopped part way, its worker drops a stale
            // result when it lands, as it did before the builds were
            // shared.
            Some(None) => {}
        }
    }
}

/// Ends a flight: on `end`, or on drop when the build panicked (then as a
/// stopped build).
struct FlightGuard {
    key: ShareKey,
    flight: Arc<Flight>,
    ended: bool,
}

impl FlightGuard {
    fn end(&mut self, got: Option<Arc<CutGeometry>>) {
        self.ended = true;
        {
            let mut f = flights();
            f.running.remove(&self.key);
            if let Some(g) = &got {
                f.last = Some((self.key, Arc::downgrade(g)));
            }
        }
        *self
            .flight
            .result
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(got);
        self.flight.done.notify_all();
    }
}

impl Drop for FlightGuard {
    fn drop(&mut self) {
        if !self.ended {
            self.end(None);
        }
    }
}

impl CutSeed {
    /// The cached build it starts from.
    pub fn seed(&self) -> Option<Arc<CutGeometry>> {
        self.seed.clone()
    }
}

impl PartialEq for CutSeed {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl JobInput {
    /// The flatten tolerance of the cut geometry, mm.
    pub fn tolerance_mm(&self) -> f64 {
        self.plotter.flatten_tolerance_mm
    }

    /// The minimum feature width of the cut geometry, mm (see
    /// [`report::min_width_mm`]).
    pub fn min_width_mm(&self) -> f64 {
        report::min_width_mm(self.plotter.limit_offset_mm())
    }

    /// What the cut geometry is built with, for a box of what is cut.
    pub fn knife(&self) -> cutgeom::Knife {
        cutgeom::Knife {
            tolerance_mm: self.tolerance_mm(),
            min_width_mm: self.min_width_mm(),
        }
    }

    /// The cut geometry of the objects: built once per input, from the
    /// seed where it still fits. Every reader of the input (the build, the
    /// export, the report) shares it.
    pub fn cut_geometry(&self) -> Arc<CutGeometry> {
        if let Some(key) = self.cut.share
            && self.cut.resolved.get().is_none()
            && let Some(g) = shared_build(key, &|| false, || Some(self.build_cut_geometry()))
        {
            return self.cut.resolved.get_or_init(|| g).clone();
        }
        self.cut
            .resolved
            .get_or_init(|| self.build_cut_geometry())
            .clone()
    }

    fn build_cut_geometry(&self) -> Arc<CutGeometry> {
        self.count_build();
        self.cut_of(&self.objects, self.cut.seed.as_ref(), &|| false)
            .expect("a build that is never stopped ends")
    }

    /// The cut geometry of `objects` with the knife of this input, from
    /// `seed` where it fits. Objects this input moved are cut where they
    /// were, and the cut is moved: the same lines as in Layout. `None` if
    /// `stop` said so.
    pub(crate) fn cut_of(
        &self,
        objects: &[JobObject],
        seed: Option<&Arc<CutGeometry>>,
        stop: &dyn Fn() -> bool,
    ) -> Option<Arc<CutGeometry>> {
        let build = |objects: &[JobObject]| {
            cutgeom::objects_cut_geometry_until(
                objects,
                self.tolerance_mm(),
                self.min_width_mm(),
                seed,
                stop,
            )
        };
        match &self.cut.moved {
            None => build(objects),
            Some(m) => Some(Arc::new(build(&m.back(objects))?.moved(objects, m.by))),
        }
    }

    /// Counts a build its seed does not answer (see `cut_builds`; nothing
    /// without the `build-counters` feature).
    #[cfg(not(feature = "build-counters"))]
    fn count_build(&self) {}

    /// Counts a build its seed does not answer (see [`cut_builds`]).
    #[cfg(feature = "build-counters")]
    fn count_build(&self) {
        let seeded = self
            .cut
            .seed
            .as_ref()
            .is_some_and(|g| g.is_for(&self.objects, self.tolerance_mm(), self.min_width_mm()));
        if let Some(key) = self.cut.share
            && !seeded
        {
            let mut builds = CUT_BUILDS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match builds.iter_mut().find(|(k, _)| *k == key) {
                Some((_, n)) => *n += 1,
                None => {
                    if builds.len() >= CUT_BUILDS_KEPT {
                        builds.pop_front();
                    }
                    builds.push_back((key, 1));
                }
            }
        }
    }

    /// The input with the key its workers share a build under (see
    /// [`ShareKey`]).
    pub fn shared(mut self, key: ShareKey) -> Self {
        self.cut.share = Some(key);
        self
    }

    /// [`JobInput::cut_geometry`] that gives up when `stop` says so
    /// (see [`cutgeom::objects_cut_geometry_until`]); `None` if it
    /// stopped, and then nothing is kept.
    pub fn cut_geometry_until(&self, stop: &dyn Fn() -> bool) -> Option<Arc<CutGeometry>> {
        if let Some(g) = self.cut.resolved.get() {
            return Some(g.clone());
        }
        let build = || {
            self.count_build();
            self.cut_of(&self.objects, self.cut.seed.as_ref(), stop)
        };
        let built = match self.cut.share {
            Some(key) => shared_build(key, stop, build)?,
            None => build()?,
        };
        Some(self.cut.resolved.get_or_init(|| built).clone())
    }

    /// The cut geometry without building it: the one this input has
    /// already, else its seed when the seed fits the input's objects (then
    /// the seed becomes the input's geometry, so every later reader of the
    /// input gets it for free). `None` means a build would be needed. The
    /// window calls this in a frame and skips the work until a worker has
    /// filled the document's cache.
    pub fn cut_geometry_if_ready(&self) -> Option<Arc<CutGeometry>> {
        if let Some(g) = self.cut.resolved.get() {
            return Some(g.clone());
        }
        let seed = self.cut.seed.as_ref()?;
        // Moving a cut is work for a worker.
        if self.cut.moved.is_some() {
            return None;
        }
        seed.is_for(&self.objects, self.tolerance_mm(), self.min_width_mm())
            .then(|| self.cut.resolved.get_or_init(|| seed.clone()).clone())
    }

    /// The cut geometry built already, else the build to start from: a
    /// seed for a build of other objects.
    pub(crate) fn seed_geometry(&self) -> Option<Arc<CutGeometry>> {
        self.cut
            .resolved
            .get()
            .cloned()
            .or_else(|| self.cut.seed.clone())
    }

    /// The cut geometry if it was built (or taken from the seed) already.
    pub fn built_cut_geometry(&self) -> Option<Arc<CutGeometry>> {
        self.cut.resolved.get().cloned()
    }

    /// The objects of `doc` as the build reads them.
    pub(crate) fn objects_of(doc: &Document) -> Vec<JobObject> {
        let tops = doc.tree().top_of_each();
        let left = crate::offset::links::left_out(doc);
        let families = crate::line_styles::Families::of(doc);
        doc.objects
            .iter()
            .map(|o| JobObject {
                id: o.id,
                name: o.name.clone(),
                step: o.step,
                visible: o.visible,
                cut_enabled: crate::offset::links::is_cut(o, &left),
                greyed_by: left
                    .greyed
                    .get(&o.id)
                    .map(|g| crate::offset::links::GreyedBy::of(doc, *g)),
                overflow_of: left.overflow.get(&o.id).copied(),
                overflow_kind: left.overflow.get(&o.id).and_then(|g| {
                    doc.group_node(*g)
                        .and_then(|n| n.auto_arrange.as_ref())
                        .map(crate::auto_group::Kind::of)
                }),
                cut_alone: o.cut_alone,
                transform: o.transform,
                local_bounds: o.local_bounds,
                cut: o.cut,
                keep: o.keep,
                geometry: o.geometry.clone(),
                link_group: o.link_group,
                unit: tops.get(&o.id).copied().unwrap_or(o.id),
                test_pattern: o.test_pattern.clone(),
                outline: OutlineFacts::of(doc, o),
                shapes: ShapeFacts::of(o),
                hidden_shapes: o
                    .shapes
                    .as_ref()
                    .and_then(|s| s.basis.0.as_ref())
                    .filter(|b| !b.hidden.is_empty())
                    .map(|b| b.hidden.clone()),
                text: o.text.is_some(),
                handwriting: o.handwriting.is_some(),
                basic_shape: o.basic_shape.is_some(),
                linked: o.link.is_some(),
                bridge: o.bridge.as_ref().map(crate::bridge::BridgeFacts::of),
                line_styles: crate::line_styles::resolve(o),
                original: families.original(o.id).unwrap_or(o.id),
            })
            .collect()
    }

    /// The top-level group of every grouped object, for the weed box per
    /// object: one box per group. Objects not listed are their own.
    pub fn weed_units(&self) -> std::collections::BTreeMap<ObjectId, ObjectId> {
        self.objects
            .iter()
            .filter(|o| o.unit != o.id)
            .map(|o| (o.id, o.unit))
            .collect()
    }

    /// The keep mode of every object that is not [`KeepMode::Pieces`]
    /// (the default of objects not listed).
    pub fn keep_modes(&self) -> std::collections::BTreeMap<ObjectId, KeepMode> {
        self.objects
            .iter()
            .filter(|o| o.keep != KeepMode::Pieces)
            .map(|o| (o.id, o.keep))
            .collect()
    }

    /// The overcut of every object with an overcut of its own
    /// ([`flatcraft_core::document::CutOptions::overcut_mm`]).
    pub fn overcuts(&self) -> std::collections::BTreeMap<ObjectId, f64> {
        self.objects
            .iter()
            .filter_map(|o| Some((o.id, o.cut.overcut_mm?)))
            .collect()
    }

    /// The overcut of single cut pieces, by object and piece index: 0 for
    /// every cut piece of a test pattern labelled
    /// [`crate::patterns::NO_OVERCUT_LABEL`], whatever the material's or
    /// the object's overcut is. Reads the cut geometry only when there is
    /// a test pattern.
    pub fn piece_overcuts(&self) -> std::collections::BTreeMap<(ObjectId, usize), f64> {
        let mut out = std::collections::BTreeMap::new();
        if !self.objects.iter().any(|o| o.test_pattern.is_some()) {
            return out;
        }
        let cut = self.cut_geometry();
        for o in self.objects.iter().filter(|o| o.test_pattern.is_some()) {
            let Some(pieces) = cut.per_object.get(&o.id) else {
                continue;
            };
            // A dash is an open line: no overcut to take away.
            for (i, p) in pieces.iter().enumerate().filter(|(_, p)| !p.dash) {
                if p.label.as_deref() == Some(crate::patterns::NO_OVERCUT_LABEL) {
                    out.insert((o.id, i), 0.0);
                }
            }
        }
        out
    }

    /// The active document's job where it goes ([`Session::destination`]),
    /// with its cut geometry (the document's where they are the same).
    pub fn of(session: &Session) -> Result<Self, CommandError> {
        let input = Self::unbuilt(session)?;
        let cut = session.cut_geometry_of(&input);
        let _ = input.cut.resolved.set(cut);
        Ok(input)
    }

    /// [`JobInput::of`] without its cut geometry: cheap, for a comparison
    /// with the input of a job built before, or for a build off the lock
    /// (with the document's cached geometry as seed).
    pub fn unbuilt(session: &Session) -> Result<Self, CommandError> {
        Self::on(session, session.destination(session.doc().id())?)
    }

    /// The active document as it is, on its own plotter preset with the mat
    /// of where it goes ([`Session::design_plotter`]) and never built: what
    /// the Layout canvas, a bridge and an export read. No job is planned with
    /// it.
    pub fn of_the_design(session: &Session) -> Result<Self, CommandError> {
        let plotter = session.design_plotter(session.doc().id())?;
        let machine = None;
        Self::on(session, Destination { machine, plotter })
    }

    fn on(session: &Session, to: Destination) -> Result<Self, CommandError> {
        let st = session.doc();
        let doc = &st.document;
        let step = doc.job.primary();
        let material = session.resolve_material(step, &to.plotter, to.machine_id())?;
        let plotter = session.plotter_of_step(step, &to.plotter, to.machine_id());
        Ok(Self::from_parts(doc, plotter, &material)
            .with_seed(st.cached_cut_geometry())
            .to_be_mirrored(doc, crate::mirror::MirrorFacts::from_session(doc, session))
            .with_offsets_of(&session.offsets_of_steps(doc, &to.plotter, to.machine_id()))
            .keeping_off(&crate::earlier::around::Around::of(session, st).no_go())
            .in_job_on(&session.plotter_of_job(doc, &to.plotter, to.machine_id())))
    }

    /// This input of a whole design about its step `step`, which cuts with
    /// `material`: that step comes first, so it is the one
    /// [`JobSettings::primary`] and [`JobInput::material`] speak of. The
    /// objects of all steps stay. For the troubleshooter
    /// ([`crate::troubleshoot::checklist`]), never for a plan.
    pub fn about(&self, step: StepId, material: &MaterialProfile) -> Self {
        let mut input = self.clone();
        if let Some(i) = input.job.steps.iter().position(|s| s.id == step) {
            input.job.steps[..=i].rotate_right(1);
            input.material = material.clone();
            input.material.source =
                crate::materials::source_with(input.job.primary(), &input.material);
        }
        input
    }

    /// The input of the step `step` of the active document, with its
    /// material: what `job.preview` and `job.simulate` build. Its cut
    /// geometry is the step's part of the document's (see
    /// [`CutGeometry::part_for`]). For a document of one blade step this
    /// is [`JobInput::of`]; a pen step draws its lines as a send does.
    /// It is flipped and moved as the cut is ([`JobInput::for_cut`]).
    /// Refused when the document has no step `step`.
    pub fn of_step(session: &Session, step: StepId) -> Result<Self, CommandError> {
        let st = session.doc();
        let doc = &st.document;
        let own = doc
            .job
            .step(step)
            .ok_or_else(|| crate::steps::missing(step))?;
        let facts = crate::mirror::MirrorFacts::from_session(doc, session);
        let placing = session.placing_plotter()?;
        let gap = session.prefs.roll_start_gap();
        if doc.job.steps.len() == 1 && own.tool == Tool::Blade {
            return Ok(Self::of(session)?.for_cut(doc, &facts, &placing, gap));
        }
        let to = session.destination(st.id())?;
        let material = session.resolve_material(own, &to.plotter, to.machine_id())?;
        let whole = Self::of(session)?.cut_geometry();
        let plotter = session.plotter_of_step(own, &to.plotter, to.machine_id());
        Ok(Self::for_step(doc, step, plotter, &material)
            .with_seed(Some(whole))
            .with_offsets_of(&session.offsets_of_steps(doc, &to.plotter, to.machine_id()))
            .keeping_off(&crate::earlier::around::Around::of(session, st).no_go())
            .for_cut(doc, &facts, &placing, gap))
    }

    /// The input of the step `step` of `doc` (the plotter of `doc.job`
    /// and the step's material), for a job of that step alone: the
    /// document narrowed to the objects of the step, with the step as its
    /// only step, so the keep modes, bridges, outlines and weeds of one
    /// step never see another step's objects. A pen step draws (see
    /// [`JobInput::pen`]): every path of its objects as it is (their cut
    /// mode taken as All lines, its bridges left out), with no weed box
    /// or weed lines. For a
    /// document of one step that holds every object this is
    /// [`JobInput::from_parts`]; a step `doc` does not have gives the
    /// input of the whole document.
    pub fn for_step(
        doc: &Document,
        step: StepId,
        plotter: PlotterProfile,
        material: &MaterialProfile,
    ) -> Self {
        Self::for_step_on(doc, step, plotter, material, None)
    }

    /// [`JobInput::for_step`] with the [`Sheet`] of `doc`, when the caller
    /// has it: the inputs of all steps share one.
    pub fn for_step_on(
        doc: &Document,
        step: StepId,
        plotter: PlotterProfile,
        material: &MaterialProfile,
        sheet: Option<&Sheet>,
    ) -> Self {
        let Some(own) = doc.job.step(step) else {
            return Self::from_parts_on(doc, plotter, material, sheet);
        };
        let all_in_step = doc.objects.iter().all(|o| o.step == step);
        if doc.job.steps.len() == 1 && all_in_step && own.tool == Tool::Blade {
            return Self::from_parts_on(doc, plotter, material, sheet);
        }
        let mut one = doc.clone();
        one.job.steps = vec![own.clone()];
        let pen = own.tool == Tool::Pen;
        let has_bridge = pen
            && one
                .objects
                .iter()
                .any(|o| o.step == step && o.bridge.is_some());
        if !all_in_step || has_bridge {
            // A pen draws every line as it is: a bridge changes nothing.
            one.objects
                .retain(|o| o.step == step && !(pen && o.bridge.is_some()));
            one.normalize_groups();
            one.prune_hidden_issues();
        }
        if pen {
            // Every path of every object is drawn as it is (All lines):
            // no fill outline, weld or cover leaves a line out.
            one.job.primary_mut().weed = WeedSettings::default();
            for o in &mut one.objects {
                o.cut.mode = flatcraft_core::document::CutMode::AllLines;
            }
        }
        // The step alone cannot tell which lines another step cuts: the
        // issues are read from the whole document, each shown in the step
        // of any member of its family.
        let in_step: std::collections::HashSet<ObjectId> =
            one.objects.iter().map(|o| o.id).collect();
        let nowhere = report::cut_nowhere_issues(doc)
            .into_iter()
            .filter(|n| n.family.iter().any(|m| in_step.contains(m)))
            .collect();
        let roll_end_mm = crate::roll::mirror_end(doc, &plotter);
        let mut input =
            Self::with_nowhere(&one, plotter, material, nowhere).with_roll_end(roll_end_mm);
        // The step alone does not know that another one follows.
        input.end = crate::roll::end_of_step(doc, own, &input.plotter);
        if input.steers_a_blade() {
            input.sheet = sheet.map_or_else(|| Sheet::of(doc), Sheet::clone);
        }
        input
    }

    /// True if the input's step is a pen step: it draws every visible
    /// path as it is, with no blade compensation, overcut, keep order or
    /// weeding, and sends `FC0`.
    pub fn pen(&self) -> bool {
        self.job.primary().tool == Tool::Pen
    }

    /// The input of `doc` with profiles the caller already resolved: the
    /// plotter of `doc.job` and what its first step cuts with
    /// ([`Session::resolve_material`]). Its source is marked when a step
    /// override differs ([`crate::materials::source_with`]). The GUI uses it
    /// with the profiles of its snapshot, so it never assembles an input
    /// itself. It holds every object of the document: what reads the
    /// whole document (its cut geometry, the free spots, the report)
    /// takes it. A job of a document of several steps is built step by
    /// step from [`JobInput::for_step`].
    pub fn from_parts(doc: &Document, plotter: PlotterProfile, material: &MaterialProfile) -> Self {
        Self::from_parts_on(doc, plotter, material, None)
    }

    /// [`JobInput::from_parts`] with the [`Sheet`] of `doc`, when the caller
    /// has it.
    pub fn from_parts_on(
        doc: &Document,
        plotter: PlotterProfile,
        material: &MaterialProfile,
        sheet: Option<&Sheet>,
    ) -> Self {
        let mut input = Self::with_nowhere(doc, plotter, material, report::cut_nowhere_issues(doc));
        if input.steers_a_blade() {
            input.sheet = sheet.map_or_else(
                || Sheet::of_objects(&doc.job.steps, &input.objects),
                Sheet::clone,
            );
        }
        input
    }

    /// The input with `sheet`, whatever the plotter does with the blade.
    pub(crate) fn with_sheet(mut self, sheet: &Sheet) -> Self {
        if !self.pen() {
            self.sheet = sheet.clone();
        }
        self
    }

    /// The input in a job whose blade steps are cut with `offsets`
    /// ([`Session::offsets_of_steps`]), for what the other steps have on the
    /// sheet. Call it once the input has its sheet.
    pub fn with_offsets_of(mut self, offsets: &crate::step_tools::StepOffsets) -> Self {
        self.sheet = self.sheet.with_offsets(offsets);
        self
    }

    /// The input whose alignment cut keeps off earlier cuts. Nothing changes
    /// for a step that gets none.
    pub fn keeping_off(mut self, no_go: &crate::earlier::around::NoGo) -> Self {
        if self.steers_a_blade() {
            self.no_go = no_go.clone();
        }
        self
    }

    /// Whether FlatCraft steers the blade of this input's step itself.
    pub fn steers_a_blade(&self) -> bool {
        !self.pen()
            && matches!(
                self.plotter.knife_compensation,
                KnifeCompensation::Host { .. }
            )
    }

    /// The same job without an object and with an empty sheet, seeded like
    /// this one.
    pub(crate) fn without_objects(&self) -> Self {
        let mut job = self.job.clone();
        job.steps.truncate(1);
        Self {
            objects: Vec::new(),
            job,
            plotter: self.plotter.clone(),
            material: self.material.clone(),
            ignored_pairs: Vec::new(),
            ignored_groups: Vec::new(),
            hidden_issues: Vec::new(),
            group_names: Default::default(),
            auto_layouts: Default::default(),
            auto_waiting: Default::default(),
            auto_frames: Vec::new(),
            // The first seed is the whole document's.
            cut: CutSeed::new(self.cut.seed.clone().or_else(|| self.seed_geometry())),
            mirror: self.mirror.clone(),
            cut_mirror: self.cut_mirror,
            in_place: self.in_place.clone(),
            cut_nowhere: Vec::new(),
            roll_end_mm: self.roll_end_mm,
            end: self.end,
            sheet: Sheet::default(),
            start: self.start,
            placing_offset_mm: self.placing_offset_mm,
            too_large: self.too_large.clone(),
            earlier: None,
            no_go: Default::default(),
        }
    }

    /// [`JobInput::from_parts`] with the `lines_cut_nowhere` issues
    /// `cut_nowhere` read already.
    fn with_nowhere(
        doc: &Document,
        plotter: PlotterProfile,
        material: &MaterialProfile,
        cut_nowhere: Vec<report::NowhereIssue>,
    ) -> Self {
        let primary = doc.job.primary();
        let mut material = material.clone();
        material.source = crate::materials::source_with(primary, &material);
        let same = |s: &Step| s.material_id == primary.material_id;
        let mut mirror = crate::mirror::MirrorFacts::of(doc, |s| same(s) && material.cut_from_back);
        mirror.materials = doc
            .job
            .steps
            .iter()
            .filter(|s| same(s))
            .map(|s| (s.id, material.name.clone()))
            .collect();
        let auto_layouts: std::collections::BTreeMap<_, _> = doc
            .groups
            .iter()
            .filter_map(|g| Some((g.id, g.auto_arrange.as_ref()?.layout)))
            .collect();
        let auto_waiting = doc
            .groups
            .iter()
            .filter_map(|g| Some((g.id, g.auto_arrange.as_ref()?.overflow.len())))
            .collect();
        let auto_frames = if auto_layouts.is_empty() {
            Vec::new()
        } else {
            crate::auto_group::taken_frames(&doc.tree(), |l| doc.get(l).is_some_and(|o| o.visible))
        };
        let roll_end_mm = crate::roll::mirror_end(doc, &plotter);
        let end = crate::roll::end_of_step(doc, primary, &plotter);
        Self {
            objects: Self::objects_of(doc),
            job: doc.job.clone(),
            plotter,
            material,
            ignored_pairs: doc.ignored_pairs.clone(),
            ignored_groups: doc.ignored_groups.clone(),
            hidden_issues: doc.hidden_issues.clone(),
            group_names: doc.groups.iter().map(|g| (g.id, g.name.clone())).collect(),
            auto_layouts,
            auto_waiting,
            auto_frames,
            cut: CutSeed::default(),
            mirror,
            cut_mirror: None,
            in_place: None,
            cut_nowhere,
            roll_end_mm,
            end,
            sheet: Sheet::default(),
            start: None,
            placing_offset_mm: None,
            too_large: None,
            earlier: None,
            no_go: Default::default(),
        }
    }

    /// The input with the job's mirror facts (a window passes the ones of
    /// its snapshot, worked out with every step's material).
    pub fn with_mirror(mut self, facts: crate::mirror::MirrorFacts) -> Self {
        self.mirror = facts;
        self
    }

    /// The input in a job whose room on a roll is that of `placing`, the
    /// preset of the whole job ([`Session::plotter_of_job`]).
    pub fn in_job_on(mut self, placing: &PlotterProfile) -> Self {
        self.placing_offset_mm = match placing.knife_compensation {
            KnifeCompensation::Host { offset_mm, .. } => Some(offset_mm),
            _ => None,
        };
        self
    }

    /// [`Self::with_mirror`] for the input of the whole design `doc`, which
    /// stays as it is: only its check of pairs looks at the cut.
    pub fn to_be_mirrored(mut self, doc: &Document, facts: crate::mirror::MirrorFacts) -> Self {
        if facts.choice == Some(Mirror::EachGroup) {
            let flip = crate::mirror::cut_flip(doc, &facts, self.knife());
            self.in_place = flip.map(|f| InPlace {
                flip: Arc::new(f),
                done: false,
            });
        }
        self.with_mirror(facts)
    }

    /// The other side of a cut that mirrors each group in place: the cut for
    /// the design, and the design for the cut.
    pub(crate) fn turned_in_place(&self, flip: &crate::mirror::CutFlip) -> Self {
        let mut other = self.clone();
        for o in &mut other.objects {
            if let Some(x) = flip.axes.get(&o.id) {
                crate::mirror::reflect(&mut o.transform, *x);
            }
        }
        other.cut = CutSeed::new(self.seed_geometry());
        other
    }

    /// The input as the cut flips it ([`crate::mirror::cut_flip`]): every
    /// object `flip` names reflected across its line, and the input marked
    /// as cut with the flip's mirror when its step is one it flips. The
    /// cut geometry is built again (seeded) and never shared with the
    /// document's build.
    pub fn flipped(mut self, flip: &crate::mirror::CutFlip) -> Self {
        let mut any = false;
        for o in &mut self.objects {
            if let Some(x) = flip.axes.get(&o.id) {
                crate::mirror::reflect(&mut o.transform, *x);
                any = true;
            }
        }
        // Marked mirrored only when something of it flipped: a run of
        // test patterns alone (a ladder run, a test cut on its own) is
        // cut the right way round.
        if any && flip.steps.contains(&self.job.primary().id) {
            self.cut_mirror = Some(flip.mirror);
        }
        if any {
            self.cut = CutSeed::new(self.seed_geometry());
        }
        let in_place = any && flip.mirror == Mirror::EachGroup;
        self.in_place = in_place.then(|| InPlace {
            flip: Arc::new(flip.clone()),
            done: true,
        });
        self.sheet = self.sheet.flipped(flip);
        self
    }

    /// The input moved to the origin of its roll as `start` says: every
    /// object, what else lies on the sheet and the frames a free spot keeps
    /// clear of. The cut geometry is the one of the objects where they were,
    /// moved as a whole, and never shared with the document's build.
    pub fn moved(mut self, start: &Start) -> Self {
        // First, while the objects are still where they were.
        if start.by != kurbo::Vec2::ZERO {
            self.cut = self.cut.moved(&self.objects, start.by);
        }
        for o in &mut self.objects {
            o.transform.center_mm += start.by;
        }
        for f in &mut self.auto_frames {
            *f = *f + start.by;
        }
        if let Some(p) = &mut self.in_place {
            for x in Arc::make_mut(&mut p.flip).axes.values_mut() {
                *x += start.by.x;
            }
        }
        self.sheet = self.sheet.moved(start.by);
        // The length of the roll is in the start.
        self.roll_end_mm = None;
        let before = self.start.map_or(kurbo::Vec2::ZERO, |m| m.by);
        self.start = Some(Start {
            by: before + start.by,
            ..*start
        });
        self
    }

    /// The input as `place` lays the cut: flipped, then moved.
    pub fn placed(self, place: &CutPlace) -> Self {
        let input = match &place.flip {
            Some(flip) => self.flipped(flip),
            None => self,
        };
        let mut input = match &place.start {
            Some(start) => input.moved(start),
            None => input,
        };
        input.too_large = place.too_large.clone();
        input
    }

    /// The input as the cut of the whole document `doc` lies with the
    /// mirror `facts` ([`crate::start::cut_place`]). `placing` is the preset
    /// of the whole job ([`Session::plotter_of_job`]), `default_mm` is
    /// `Preferences::roll_start_gap()`.
    pub fn for_cut(
        self,
        doc: &Document,
        facts: &crate::mirror::MirrorFacts,
        placing: &PlotterProfile,
        default_mm: f64,
    ) -> Self {
        let place = crate::start::cut_place(doc, facts, placing, self.knife(), default_mm);
        self.with_mirror(facts.clone())
            .in_job_on(placing)
            .placed(&place)
    }

    /// What a free spot keeps clear of: the cut-aware box of every object
    /// (hidden, skipped and cut-alone ones too: they may be cut later) and
    /// the frames of the Auto-arrange groups ([`Self::auto_frames`]).
    pub fn taken_boxes(&self) -> Vec<kurbo::Rect> {
        self.objects
            .iter()
            .filter_map(|o| report::object_bounds(self, o))
            .chain(self.auto_frames.iter().copied())
            .collect()
    }

    /// The input with the cut geometry `seed` to start from (a window
    /// passes the document's cached one, see `DocState::cached_cut_geometry`).
    /// The input with `end` as the end of the whole design on the roll
    /// ([`JobInput::roll_end_mm`]): a one-off send keeps the end of the
    /// whole document it was narrowed from.
    pub fn with_roll_end(mut self, end: Option<f64>) -> Self {
        self.roll_end_mm = end;
        self
    }

    /// The input with the head stopping at `end` ([`JobInput::end`]).
    pub fn ending(mut self, end: JobEnd) -> Self {
        self.end = end;
        self
    }

    pub fn with_seed(mut self, seed: Option<Arc<CutGeometry>>) -> Self {
        self.cut = CutSeed {
            share: self.cut.share,
            moved: self.cut.moved,
            ..CutSeed::new(seed)
        };
        self
    }
}

/// Builds the job of the active document: the visible objects' cut paths
/// (per their cut options, see `cutgeom`), the material values for this
/// plotter, then the job overrides.
pub fn build(session: &Session) -> Result<JobResult, CommandError> {
    build_input(&JobInput::of(session)?)
}

impl JobResult {
    /// How many toolpaths are really cut: the plan's toolpaths without the
    /// ones the emitter left out (too small for one plotter step). The
    /// "Paths" count of `job.preview`, the send reply and the Prepare stage.
    /// The alignment cut is no path of the person's design.
    pub fn toolpaths_cut(&self) -> usize {
        self.cut_toolpaths()
            .filter(|t| t.kind != ToolpathKind::Alignment)
            .count()
    }

    /// The toolpaths that are really cut, in order: the plan's toolpaths
    /// without the ones the emitter left out. Every count of cut paths
    /// (all of them, the weed paths) reads them here.
    pub fn cut_toolpaths(&self) -> impl Iterator<Item = &Toolpath> {
        self.plan
            .toolpaths
            .iter()
            .zip(dropped_paths(&self.plan, &self.job.collapsed))
            .filter(|(_, out)| !out)
            .map(|(t, _)| t)
    }

    /// Whether the warning at `index` is only a fact for whoever reads all of
    /// them: no room for the alignment cut. On a stencil or a full sheet it is
    /// always there, so a window shows it with the numbers of the job.
    pub fn is_quiet(&self, index: usize) -> bool {
        self.warnings
            .get(index)
            .is_some_and(|w| w == NO_ROOM_TO_ALIGN || w == NO_ROOM_BESIDE_EARLIER)
    }

    /// Whether only the earlier cuts on the sheet leave no room for the
    /// alignment cut.
    pub fn earlier_cuts_in_the_way(&self) -> bool {
        self.warnings.iter().any(|w| w == NO_ROOM_BESIDE_EARLIER)
    }

    /// The warnings that are real problems, not the person's own choices and
    /// not quiet ([`Self::is_quiet`]).
    pub fn problem_warnings(&self) -> usize {
        let quiet = (0..self.warnings.len())
            .filter(|i| self.is_quiet(*i))
            .count();
        self.warnings
            .len()
            .saturating_sub(self.choice_warnings + quiet)
    }
}

/// Why a job could not be built, for a caller that needs to tell "nothing
/// to cut" from a real refusal without reading the text.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildFailure {
    pub error: CommandError,
    /// No visible object has cut paths.
    pub nothing_to_cut: bool,
    /// Every reason the job cannot be cut that a person or an agent can
    /// fix, with the fixes: the reasons there is nothing to cut, or the
    /// objects outside the cutting area. Empty for other refusals.
    pub issues: Vec<Issue>,
    /// The warnings of the build so far (hidden and skipped objects, a
    /// mat that is not there); empty for other refusals.
    pub warnings: Vec<String>,
}

impl From<CommandError> for BuildFailure {
    fn from(error: CommandError) -> Self {
        Self {
            error,
            nothing_to_cut: false,
            issues: Vec::new(),
            warnings: Vec::new(),
        }
    }
}

/// Builds a job from a [`JobInput`]. It does not need the session, so the
/// GUI runs it without holding the session lock.
pub fn build_input(input: &JobInput) -> Result<JobResult, CommandError> {
    build_classified(input).map_err(|f| f.error)
}

/// The pipeline settings of `input` on `media`, whose cutting area is
/// `area`: the material values for this plotter, then the job overrides.
/// The job build and the offset series (`crate::calibrate`) both start
/// from it. Refused when the passes do not fit the plotter. The overcut of
/// single pieces ([`JobInput::piece_overcuts`]) is left empty: the job
/// build adds it, and the series' tiles have no pieces of the document.
pub(crate) fn pipeline_settings(
    input: &JobInput,
    media: &flatcraft_device::Media,
    area: kurbo::Rect,
) -> Result<PipelineSettings, CommandError> {
    let JobInput {
        job,
        plotter,
        material,
        ..
    } = input;
    let (_, _, passes) = crate::materials::values_of_cut(job.primary(), material);
    let [lo, hi] = plotter.passes_range;
    if !input.pen() && (passes < lo.max(1) || passes > hi) {
        let from = if job.primary().passes.is_some() {
            "The pass override"
        } else {
            "The material"
        };
        return Err(CommandError::Refused(format!(
            "{from} asks for {passes} passes, but this plotter takes {} to {hi}. Set passes in the job settings or pick another material.",
            lo.max(1)
        )));
    }
    let strategy = StrategySettings::for_strategy(job.primary().strategy);
    let mut settings = PipelineSettings {
        flatten_tolerance_mm: plotter.flatten_tolerance_mm,
        join_tolerance_mm: JOIN_TOLERANCE_MM,
        overcut_mm: material.overcut_mm,
        passes,
        reverse_alternate_passes: material.reverse_alternate_passes,
        strategy,
        direction: plotter.ring_direction,
        compensation: compensation(plotter, media, &strategy),
        corner_mode: corner_mode(material.corner_mode),
        // Without a mat the feed motor moves the sheet: cut it in bands.
        monotonic_feed: media.is_roll(),
        // A roll whose feed axis is mirrored has its origin below the
        // design: cut from the origin outward, so the vinyl only moves one
        // way (hpgl.md section 2, "Cut order on a mirrored feed").
        feed: feed_direction(plotter, media),
        // Half a plotter step: anything shorter moves no motor at all.
        min_cut_mm: 0.5 / plotter.units_per_mm,
        weed: job.primary().weed,
        weed_units: input.weed_units(),
        keep_modes: input.keep_modes(),
        overcuts: input.overcuts(),
        corner_speed: corner_speed(input),
        ..PipelineSettings::with_defaults(area, plotter.home_mm(media))
    };
    if input.pen() {
        // A pen draws each line once as it is: one pass of the tip path,
        // no overcut, no keep order and no weeding.
        settings.compensation = Compensation::Tip;
        settings.overcut_mm = 0.0;
        settings.overcuts.clear();
        settings.keep_modes.clear();
        settings.weed = WeedSettings::default();
        settings.reverse_alternate_passes = false;
        // What is too short for a step is still a dot on paper: the dot of
        // an i, a full stop.
        settings.dots = Some(PenDots {
            step_mm: 1.0 / (plotter.units_per_mm * plotter.scale_x.min(plotter.scale_y)),
            length_mm: PEN_DOT_MM,
            no_length: Default::default(),
        });
    }
    // One short cut in the waste turns the blade before the first path.
    // The caller says what else is on the sheet (`crate::sheet`).
    settings.align = matches!(settings.compensation, Compensation::Host(_));
    Ok(settings)
}

/// How long a pen moves for a dot, mm: three steps of a Silhouette and six of
/// an HPGL plotter. In any direction and at any place at least two of them are
/// left after rounding, so the pen surely moves. And it is half the width of a
/// thin pen (0.3 mm), so it still looks like a dot and not like a dash.
pub const PEN_DOT_MM: f64 = 0.15;

/// The pieces, by object and piece index, whose lines without length are dots:
/// SVG draws them when the ends of the stroke are round or square, and
/// nothing when they are flat.
fn dots_of_svg(objects: &[JobObject], cut: &CutGeometry) -> BTreeSet<(ObjectId, usize)> {
    let mut out = BTreeSet::new();
    for o in objects {
        for (i, piece) in cut.pieces(o.id).iter().enumerate() {
            let path = piece.source.and_then(|s| o.geometry.get(s));
            let stroke = path.and_then(|p| p.paint.stroke);
            if !piece.dash && stroke.is_some_and(|s| s.cap != Cap::Butt) {
                out.insert((o.id, i));
            }
        }
    }
    out
}

/// One step of the GPGL speed, mm/s. Measured on the Cameo 2 (gpgl.md
/// question 20), assumed for the other Silhouettes.
const GPGL_MM_S: f64 = 10.0;

/// The set speed of an HPGL preset counts as this, mm/s, since nobody knows
/// the unit of its `VS`: the speeds at corners are parts of it.
const HPGL_SET_MM_S: f64 = 100.0;

/// No corner of an HPGL job gets less than the set speed through this.
const HPGL_SLOWEST_PART: u16 = 5;

/// Whether jobs of `plotter` slow down at corners: the switch is on and can
/// apply. The switch alone shapes no bytes.
pub(crate) fn slows_at_corners(plotter: &PlotterProfile) -> bool {
    plotter.corner_speed && plotter.corner_speed_why().is_none()
}

/// The lowest speed `plotter` may get at a corner of a step at speed `set`:
/// the lowest it takes, on HPGL never below a fifth of `set`.
pub(crate) fn slowest_corner(plotter: &PlotterProfile, set: u16) -> u16 {
    match plotter.protocol {
        Protocol::Gpgl { dialect } => {
            let [low, _] = speed_range(dialect);
            plotter.speed_range[0].max(low).into()
        }
        Protocol::Hpgl { vs_range, .. } => vs_range.unwrap_or(HPGL_SPEED_RANGE)[0]
            .max(set.div_ceil(HPGL_SLOWEST_PART))
            .min(set),
        Protocol::Export { .. } => set,
    }
}

/// The corner speed of `input`'s job; `None` for a pen, with the switch
/// off, and where it cannot apply ([`PlotterProfile::corner_speed_why`]).
fn corner_speed(input: &JobInput) -> Option<CornerSpeed> {
    let plotter = &input.plotter;
    if input.pen() || !slows_at_corners(plotter) {
        return None;
    }
    let (set, mm_s) = match plotter.protocol {
        Protocol::Gpgl { .. } => (cut_settings(input).speed.into(), GPGL_MM_S),
        Protocol::Hpgl { speed, .. } => {
            let set = speed?;
            (set, HPGL_SET_MM_S / f64::from(set))
        }
        Protocol::Export { .. } => return None,
    };
    Some(CornerSpeed {
        set,
        min: slowest_corner(plotter, set),
        mm_s,
        feel: CornerFeel::default(),
    })
}

/// Speed, force and track enhancing of `input`'s job: the job overrides,
/// else the material's values. Track enhancing only where the plotter
/// may be asked for it ([`crate::materials::steady_feed_why`]).
pub(crate) fn cut_settings(input: &JobInput) -> CutSettings {
    let JobInput {
        job,
        plotter,
        material,
        ..
    } = input;
    let (speed, force, _) = crate::materials::values_of_cut(job.primary(), material);
    CutSettings {
        speed,
        force,
        track_enhancing: material.track_enhancing
            && crate::materials::steady_feed_why(plotter).is_none(),
    }
}

/// [`build_input`], and a failure says whether it was "nothing to cut".
pub fn build_classified(input: &JobInput) -> Result<JobResult, BuildFailure> {
    build_planned(input, PlanUnits::Device)
}

/// What units host compensation plans for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlanUnits {
    /// The plotter's device grid: what is sent.
    Device,
    /// Exact floats, no rounding: the algorithm alone. Only the float
    /// simulation (`simulate::SimGrid::Float`) builds this; such a job is
    /// never sent.
    Float,
}

/// [`build_classified`], with host compensation planned for `units`.
/// The sheet a job is planned on: the cutting area, and on a roll its used
/// part (see [`crate::roll`]).
pub(crate) fn plan_area(
    input: &JobInput,
    media: &flatcraft_device::Media,
) -> Result<kurbo::Rect, CommandError> {
    let limit = crate::commands::area_of(&input.plotter, media, input.job.roll_width_mm)?;
    if !media.is_roll() {
        return Ok(limit);
    }
    if let Some(start) = &input.start {
        return Ok(start.area);
    }
    let bottom = crate::roll::design_bottom(
        input
            .objects
            .iter()
            .filter(|o| o.visible && o.overflow_of.is_none())
            .filter_map(|o| crate::report::object_bounds(input, o)),
    );
    let reach = crate::roll::weed_reach(&input.job);
    Ok(crate::roll::used_area(limit, bottom.map(|b| b + reach)))
}

/// The medium `input` is cut on, whose plan area is `area`
/// ([`crate::roll::cut_media`]): on a roll of a plotter that mirrors, the
/// job's roll, as long as the whole document's design
/// ([`JobInput::roll_end_mm`]) and never shorter than `area`, or as a job
/// that starts at the origin has it; else `media` as it is.
pub(crate) fn cut_media(
    input: &JobInput,
    media: &flatcraft_device::Media,
    area: kurbo::Rect,
) -> flatcraft_device::Media {
    let limit = input
        .plotter
        .cutting_area_for(&media.id, input.job.roll_width_mm);
    if let (Some(start), Some(limit)) = (&input.start, limit) {
        return if crate::roll::mirrors_on_roll(&input.plotter, media) {
            crate::roll::moved_media(media, limit.x0 + limit.x1, start)
        } else {
            media.clone()
        };
    }
    let used = match (input.roll_end_mm, limit) {
        (Some(end), Some(limit)) => {
            let whole = crate::roll::used_area(limit, Some(end));
            kurbo::Rect {
                y1: whole.y1.max(area.y1),
                ..whole
            }
        }
        _ => area,
    };
    crate::roll::cut_media(&input.plotter, media, used)
}

/// `plotter` with its medium of the same id as `media` replaced by
/// `media`, for the emitter, which looks the medium up by its id: a job
/// on a mirroring roll is emitted on the job's roll
/// ([`crate::roll::cut_media`]).
pub(crate) fn on_media(
    plotter: &PlotterProfile,
    media: &flatcraft_device::Media,
) -> PlotterProfile {
    let mut p = plotter.clone();
    for m in p.media.iter_mut().filter(|m| m.id == media.id) {
        *m = media.clone();
    }
    p
}

pub(crate) fn build_planned(input: &JobInput, units: PlanUnits) -> Result<JobResult, BuildFailure> {
    build_planned_with(input, units, |_| {})
}

/// [`build_planned`], with `tweak` applied to the pipeline settings just
/// before the plan: the benchmark's comparison variants (`crate::bench`)
/// change settings the document cannot.
pub(crate) fn build_planned_with(
    input: &JobInput,
    units: PlanUnits,
    tweak: impl FnOnce(&mut PipelineSettings),
) -> Result<JobResult, BuildFailure> {
    let JobInput {
        objects,
        job,
        plotter,
        ..
    } = input;
    if let Some(t) = &input.too_large {
        return Err(BuildFailure {
            issues: vec![report::job_too_large(input, t)],
            ..CommandError::Refused(t.size.text()).into()
        });
    }
    let cut = input.cut_geometry();
    let (media, mat_warning) = crate::commands::effective_media(plotter, job)?;
    let area = plan_area(input, media)?;
    let media = &cut_media(input, media, area);
    let names: std::collections::BTreeMap<ObjectId, &str> =
        objects.iter().map(|o| (o.id, o.name.as_str())).collect();

    let mut warnings: Vec<String> = mat_warning.into_iter().collect();
    let mut choice_warnings = 0;
    let mut left_out = Vec::new();
    let mut facts = BuildFacts {
        objects: objects
            .iter()
            .filter(|o| !crate::bridge::is_bridge(o))
            .count(),
        ..BuildFacts::default()
    };
    let mut issues = Vec::new();
    let mut covered_warnings = Vec::new();
    let mut placed = Vec::new();
    for o in objects {
        // A bridge cuts nothing of its own: it changed the cuts of the
        // objects under it.
        if crate::bridge::is_bridge(o) {
            continue;
        }
        if !o.visible {
            facts.hidden.push(o.id);
            choice_warnings += 1;
            left_out.push(LeftOut {
                kind: LeftOutKind::Hidden,
                id: o.id,
                name: o.name.clone(),
                warning: warnings.len(),
            });
            warnings.push(format!(
                "'{}' is hidden and will not be cut.",
                one_line(&o.name)
            ));
            continue;
        }
        // Before the greyed case: an overflowing original waits with its
        // outline, which is not cut instead.
        if o.overflow_of.is_some() {
            facts.overflow.push(o.id);
            choice_warnings += 1;
            warnings.push(overflow_warning(&o.name, o.outline.is_some()));
            continue;
        }
        if let Some(by) = &o.greyed_by {
            facts.greyed.push(o.id);
            choice_warnings += 1;
            let outline = one_line(&by.name);
            warnings.push(match by.outline {
                crate::offset::links::OutlineCut::Cut => format!(
                    "'{}' is not cut itself: its outline '{outline}' is cut instead.",
                    one_line(&o.name)
                ),
                state => format!(
                    "'{}' is not cut. {}",
                    one_line(&o.name),
                    crate::offset::links::greyed_reason(&outline, state)
                ),
            });
            continue;
        }
        if o.cut_alone {
            facts.cut_alone.push(o.id);
            choice_warnings += 1;
            warnings.push(cut_alone_warning(&o.name));
            continue;
        }
        if !o.cut_enabled {
            facts.skipped.push(o.id);
            choice_warnings += 1;
            left_out.push(LeftOut {
                kind: LeftOutKind::Skipped,
                id: o.id,
                name: o.name.clone(),
                warning: warnings.len(),
            });
            warnings.push(format!(
                "'{}' is skipped and will not be cut.",
                one_line(&o.name)
            ));
            continue;
        }
        if let Some(whole) = cut.whole.get(&o.id) {
            // The issue says the same.
            covered_warnings.push(warnings.len());
            warnings.push(cutgeom::whole_warning(&o.name, whole.lines));
        }
        if cut.merged_into.contains_key(&o.id) {
            // Welded into the merged outline of the group's backmost
            // object, which holds the pieces and says what was left out.
            continue;
        }
        if cut.covered.contains(&o.id) {
            warnings.push(format!(
                "'{}' is in visible outline and completely covered by objects in front of it, so nothing of it is cut.",
                one_line(&o.name)
            ));
            continue;
        }
        let before = placed.len();
        place_pieces(o.id, cut.pieces(o.id), &mut placed);
        let left = cut.facts(o.id);
        let no_area = left.no_area;
        if left.slivers > 0 {
            warnings.push(cutgeom::sliver_warning(&o.name, left, cut.min_width_mm));
            if placed.len() > before {
                // The issue says the same as the warning just pushed.
                covered_warnings.push(warnings.len() - 1);
            }
        }
        if placed.len() > before {
            // Thin strips between two paths are cut, so only the issue
            // names them.
            issues.extend(report::thin_slivers_issue(input, o, left, cut.pieces(o.id)));
        }
        if no_area > 0 {
            let what = if no_area == 1 {
                "1 filled path has no area or is thinner than the cut tolerance".to_string()
            } else {
                format!("{no_area} filled paths have no area or are thinner than the cut tolerance")
            };
            let end = if no_area == 1 { "is" } else { "are" };
            warnings.push(format!(
                "'{}': {what} ({} mm) and {end} not cut.",
                one_line(&o.name),
                plotter.flatten_tolerance_mm
            ));
        }
        if placed.len() == before {
            facts.nothing_placed.push((o.id, no_area));
        } else {
            facts.placed.push(o.id);
            if no_area > 0 {
                // The no-area warning just pushed says the same.
                covered_warnings.push(warnings.len() - 1);
                issues.extend(report::fill_ignored_issue(
                    input,
                    o,
                    no_area,
                    plotter.flatten_tolerance_mm,
                ));
            }
        }
        if placed.len() == before {
            warnings.push(format!(
                "'{}' has no cut paths, so nothing of it is cut.",
                one_line(&o.name)
            ));
        }
    }

    let mut pipeline = pipeline_settings(input, media, area)?;
    if !input.pen() {
        pipeline.piece_overcuts = input.piece_overcuts();
    }
    if let Some(dots) = &mut pipeline.dots {
        dots.no_length = dots_of_svg(objects, &cut);
    }
    if let Some(start) = &input.start {
        hold_inside(&mut placed, room_of_cuts(input, start));
    }
    if let (PlanUnits::Float, Compensation::Host(h)) = (units, &mut pipeline.compensation) {
        h.device_grid = None;
    }
    if let Some(start) = &input.start {
        pipeline.weed_area = start.weed_area;
        pipeline.weed_line_end_mm = flatcraft_path::weed::PLACED_LINE_END_MM;
    }
    if pipeline.align {
        pipeline.start_strip = input.start.map(|start| start.strip(plotter));
        pipeline.other_steps = sheet::others(input, area, true).into();
    }
    tweak(&mut pipeline);
    // A clipped visible outline is no ring: what is seen of it stands
    // for its rings in the kept material and the weeds.
    let placed_ids: std::collections::BTreeSet<ObjectId> =
        placed.iter().map(|p| p.source.object).collect();
    let regions = cut.kept_regions(|id| placed_ids.contains(&id));
    let cut_plan = plan_with_regions(&placed, &pipeline, &regions).map_err(|e| match e {
        PlanError::Empty => {
            let nothing_to_cut = true;
            let mut text = String::from("Nothing to send: no visible object has cut paths.");
            for w in &warnings {
                text.push(' ');
                text.push_str(w);
            }
            BuildFailure {
                error: CommandError::Refused(text),
                nothing_to_cut,
                issues: report::nothing_to_cut(input, &facts, false),
                warnings: warnings.clone(),
            }
        }
        PlanError::TooShort {
            dropped,
            min_cut_mm,
        } => {
            let mut text = format!(
                "Nothing to send: {} shorter than half a plotter step ({min_cut_mm} mm).",
                short_paths(dropped)
            );
            for w in &warnings {
                text.push(' ');
                text.push_str(w);
            }
            BuildFailure {
                error: CommandError::Refused(text),
                nothing_to_cut: true,
                issues: report::nothing_to_cut(input, &facts, true),
                warnings: warnings.clone(),
            }
        }
        PlanError::OutOfArea { objects } => {
            let names: Vec<String> = objects
                .iter()
                .map(|id| {
                    names
                        .get(id)
                        .map_or_else(|| format!("object {}", id.0), |n| one_line(n))
                })
                .collect();
            let names = names.join(", ");
            BuildFailure {
                error: CommandError::Refused(if input.start.is_some() {
                    format!(
                        "These objects reach past the edge of the roll: {names}. Make them smaller, or give the job a larger distance from the edge."
                    )
                } else {
                    format!(
                        "These objects are outside the cutting area: {names}. Move or scale them, or pick a bigger mat."
                    )
                }),
                nothing_to_cut: false,
                issues: report::out_of_area(input, &objects),
                warnings: warnings.clone(),
            }
        }
        other @ (PlanError::InvalidSettings { .. } | PlanError::Stopped) => {
            CommandError::Refused(other.to_string()).into()
        }
    })?;
    // Rare, so it may take a second plan to say why.
    let earlier =
        cut_plan.alignment == Alignment::NoRoom && input.no_go.takes_room(job.primary().id) && {
            let mut without = input.clone();
            without.no_go = Default::default();
            pipeline.other_steps = sheet::others(&without, area, true).into();
            plan_with_regions(&placed, &pipeline, &regions)
                .is_ok_and(|p| p.alignment == Alignment::Cut)
        };
    warnings.extend(plan_warnings(
        &cut_plan,
        job.primary().weed.per_object,
        input.start.is_some(),
        earlier,
    ));

    issues.extend(report::crossing_in_the_cut(input));

    let settings = cut_settings(input);
    // A pen gets no knife compensation from the plotter either: `FC0`.
    let pen_plotter;
    let emit_for = if input.pen() {
        pen_plotter = PlotterProfile {
            knife_compensation: KnifeCompensation::None,
            ..plotter.clone()
        };
        &pen_plotter
    } else {
        plotter
    };
    let emit_for = &on_media(emit_for, media);
    let mut emitted = emit_plan(
        &cut_plan, objects, &cut, emit_for, &media.id, &settings, input.end,
    )?;
    let simulation_only = units == PlanUnits::Float;
    if simulation_only {
        // Emitted only to learn which paths collapse, so the float run
        // simulates the same paths as the device run. No bytes are kept:
        // a float plan is never a job.
        emitted.bytes.clear();
        emitted.listing.clear();
    }
    let not_cut = paths_not_cut(&cut_plan, &emitted.collapsed);
    if not_cut > 0 {
        warnings.push(collapsed_warning(not_cut));
    }
    // Plan decision (spec 8.5 vs 9): host compensation steers with the
    // profile's offset, the value the offset series tunes; the simulator
    // uses the physical blade offset.
    if let KnifeCompensation::Host { offset_mm, .. } = plotter.knife_compensation
        && !input.pen()
        && (offset_mm - plotter.blade_offset_mm).abs() > OFFSET_SAME_MM
    {
        warnings.push(offset_mismatch_warning(offset_mm, plotter.blade_offset_mm));
    }
    warnings.extend(past_the_roll(&cut_plan, plotter, &media.id, job));
    Ok(JobResult {
        plan: cut_plan,
        job: emitted,
        settings,
        warnings,
        choice_warnings,
        left_out,
        issues,
        covered_warnings,
        sent: None,
        built_for: plotter.clone(),
        calibration: None,
        strategy: job.primary().strategy,
        simulation_only,
        cut_mirror: input.cut_mirror,
        media: media.clone(),
        start: input.start,
    })
}

/// The farthest a cut line is pulled back into its room, mm. The outline of
/// a stroke is worked out in short lines and may stick out of the box it
/// was measured with by a few hundredths.
const PULL_BACK_MM: f64 = 0.1;

/// Where the lines of a job that starts at the origin as `start` says may
/// lie: its area, and at the two start edges as far in as the holder of a
/// steered blade needs.
fn room_of_cuts(input: &JobInput, start: &Start) -> kurbo::Rect {
    let ahead = match input.plotter.knife_compensation {
        KnifeCompensation::Host { offset_mm, .. } if input.steers_a_blade() => {
            offset_mm + flatcraft_path::weed::HOST_EDGE_ROUNDING_MM
        }
        _ => 0.0,
    };
    let (x, y) = (ahead.min(start.across_mm), ahead.min(start.along_mm));
    let mut r = start.area;
    if input.plotter.axis.mirror_x {
        r.x1 -= x;
    } else {
        r.x0 += x;
    }
    match crate::start::edge(&input.plotter) {
        crate::start::Edge::Top => r.y0 += y,
        crate::start::Edge::Bottom => r.y1 -= y,
    }
    r
}

impl JobInput {
    /// The paths this input cuts where they lie, before anything is planned.
    pub(crate) fn placed_cuts(&self) -> Vec<PlacedPath> {
        let cut = self.cut_geometry();
        let mut placed = Vec::new();
        for o in &self.objects {
            let is_cut = o.visible && o.cut_enabled && !o.cut_alone && o.overflow_of.is_none();
            if is_cut && !crate::bridge::is_bridge(o) {
                place_pieces(o.id, cut.pieces(o.id), &mut placed);
            }
        }
        if let Some(start) = &self.start {
            hold_inside(&mut placed, room_of_cuts(self, start));
        }
        placed
    }
}

/// Pulls the points of straight lines that lie outside `room` by up to
/// [`PULL_BACK_MM`] onto its edge. What lies further out stays, and the
/// plan refuses it.
fn hold_inside(placed: &mut [PlacedPath], room: kurbo::Rect) {
    use kurbo::PathEl;
    let held = |v: f64, lo: f64, hi: f64| {
        let to = v.max(lo).min(hi);
        if (v - to).abs() <= PULL_BACK_MM {
            to
        } else {
            v
        }
    };
    for p in placed {
        let b = kurbo::Shape::bounding_box(&p.path);
        if b.x0 >= room.x0 && b.y0 >= room.y0 && b.x1 <= room.x1 && b.y1 <= room.y1 {
            continue;
        }
        for el in p.path.elements_mut() {
            if let PathEl::MoveTo(q) | PathEl::LineTo(q) = el {
                q.x = held(q.x, room.x0, room.x1);
                q.y = held(q.y, room.y0, room.y1);
            }
        }
    }
}

/// Places the cut pieces of object `id` (in mat millimetres, the grid's
/// 0,0, y down; see [`CutGeometry`]): what the cut and the export both
/// start from. A placed path's `path_index` is the index of its piece.
pub(crate) fn place_pieces(id: ObjectId, pieces: &[CutPiece], placed: &mut Vec<PlacedPath>) {
    for (i, p) in pieces.iter().enumerate() {
        placed.push(PlacedPath {
            path: p.path.clone(),
            source: PathRef {
                object: id,
                path_index: i,
            },
        });
    }
}

/// "the only cut path is" or "all {n} cut paths are".
fn short_paths(n: usize) -> String {
    if n == 1 {
        "the only cut path is".to_string()
    } else {
        format!("all {n} cut paths are")
    }
}

/// True for an invisible format character (Unicode category Cf) that
/// could change how a name reads: the bidi controls (an agent's name must
/// not turn the start check's title around), soft hyphens, invisible
/// separators, tags. The zero-width joiner and non-joiner stay: emoji and
/// some scripts need them, and they move nothing.
fn is_format(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{0600}'..='\u{0605}'
            | '\u{061C}'
            | '\u{06DD}'
            | '\u{070F}'
            | '\u{0890}'..='\u{0891}'
            | '\u{08E2}'
            | '\u{180E}'
            | '\u{200B}'
            | '\u{200E}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{110BD}'
            | '\u{110CD}'
            | '\u{13430}'..='\u{1343F}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0001}'
            | '\u{E0020}'..='\u{E007F}'
    )
}

/// The name a job shows everywhere (the window, the cut log, agents):
/// `name` as the person wrote it, without control and format characters
/// (see [`is_format`]) and spaces at the ends, at most 100 characters;
/// empty gives `flatcraft-job`. Only the files a job writes use
/// [`sanitize_name`].
pub fn display_name(name: &str) -> String {
    let kept: String = name
        .chars()
        .filter(|c| !c.is_control() && !is_format(*c))
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_NAME_LEN)
        .collect();
    if kept.is_empty() {
        DEFAULT_NAME.to_string()
    } else {
        kept
    }
}

/// `name` reduced to `[A-Za-z0-9._-]`: a letter with a mark becomes plain
/// ([`plain_letters`]) and any other character `_`; without leading
/// dots, at most 100 characters; empty gives `flatcraft-job`, and a name
/// Windows keeps for a device gets a `_`.
pub fn sanitize_name(name: &str) -> String {
    let mapped: String = plain_letters(name)
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed: String = mapped
        .trim_start_matches('.')
        .chars()
        .take(MAX_NAME_LEN)
        .collect();
    if trimmed.is_empty() {
        return DEFAULT_NAME.to_string();
    }
    match is_reserved(&trimmed) {
        true => {
            let stem = trimmed.split('.').next().unwrap_or_default();
            format!("{stem}_{}", &trimmed[stem.len()..])
        }
        false => trimmed,
    }
}

/// Whether Windows keeps the name `file` for a device, with any ending.
pub(crate) fn is_reserved(file: &str) -> bool {
    let stem = file.split('.').next().unwrap_or_default().trim_end();
    RESERVED.iter().any(|r| r.eq_ignore_ascii_case(stem))
}

/// The names Windows gives no file.
const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// True if an agent may write into the folder `given`, which resolves
/// to `target` (see `resolve_strict`): anywhere outside the config dir,
/// never inside it.
fn agent_may_write(target: &Path, given: &Path, config_dir: &Path) -> bool {
    !in_config(target, given, config_dir)
}

/// The folder `dir` an agent's job writes into, resolved: refused (with
/// the text why) inside the config dir ([`agent_may_write`]), and when it
/// cannot be resolved (a `..` after a folder that does not exist), which
/// is never guessed. The click checks it, and the runner again right
/// before it writes, along the path it returns.
pub(crate) fn agent_folder(dir: &Path, config_dir: &Path) -> Result<PathBuf, String> {
    let target = resolve_strict(dir, usize::MAX).map_err(|_| {
        // No config dir path: it would show the account name.
        format!(
            "agents may not write into the FlatCraft config directory, and the output folder {} cannot be resolved",
            dir.display()
        )
    })?;
    if !agent_may_write(&target, dir, config_dir) {
        return Err("agents may not write into the FlatCraft config directory".into());
    }
    Ok(target)
}

/// The summary of a built job, for the start check, the cut log and the
/// Prepare workspace.
pub fn summary(result: &JobResult) -> JobSummary {
    JobSummary {
        toolpaths: result.toolpaths_cut(),
        cut_mm: result.plan.cut_mm,
        travel_mm: result.plan.travel_mm,
        warnings: result.warnings.clone(),
        speed: result.settings.speed,
        force: result.settings.force,
        // A ring of chained laps carries several passes in one toolpath.
        passes: result
            .plan
            .toolpaths
            .iter()
            .map(|t| last_pass(t.pass, t.laps))
            .max()
            .unwrap_or(0),
    }
}

/// The refusal of a one-off send whose ids name nothing in the document.
pub const NOT_IN_DOCUMENT: &str = "None of those objects is in this document.";

/// The refusal of a one-off send where nothing kept is cut.
pub const NOTHING_SELECTED_IS_CUT: &str =
    "Nothing you selected can be sent: it is hidden or set to Skip.";

/// The refusal of a one-off send where nothing kept is cut, and some of
/// it (not all) waits under the frame of its Auto-arrange or Auto-copy
/// group.
pub const NOTHING_SELECTED_IS_CUT_OR_FITS: &str = "Nothing you selected can be sent: it is hidden, set to Skip, or does not fit its group's frame.";

/// Which refusal says why nothing kept is cut: the `overflow_only` text
/// of the groups' kind ([`crate::auto_group::overflow_only`]) when all of
/// it waits under the frame of its auto group,
/// [`NOTHING_SELECTED_IS_CUT_OR_FITS`] when some of it does, else
/// [`NOTHING_SELECTED_IS_CUT`]. `overflow` gives for each object the kind
/// of the group it waits under, `None` when it does not wait.
pub fn nothing_cut_reason(
    overflow: impl IntoIterator<Item = Option<crate::auto_group::Kind>>,
) -> &'static str {
    let (mut kinds, mut all) = (Vec::new(), true);
    for o in overflow {
        match o {
            Some(k) => kinds.push(k),
            None => all = false,
        }
    }
    let any = !kinds.is_empty();
    if any && all {
        crate::auto_group::overflow_only(kinds)
    } else if any {
        NOTHING_SELECTED_IS_CUT_OR_FITS
    } else {
        NOTHING_SELECTED_IS_CUT
    }
}

/// The objects of `ids`, the members of the groups in `ids`, and every
/// object joined to one of them by an outline link, followed until none is
/// added.
pub(crate) fn with_linked(doc: &Document, ids: &BTreeSet<ObjectId>) -> BTreeSet<ObjectId> {
    let wanted: Vec<ObjectId> = ids.iter().copied().collect();
    let mut keep: BTreeSet<ObjectId> = doc.tree().expand(&wanted).into_iter().collect();
    let mut todo: Vec<ObjectId> = keep.iter().copied().collect();
    while let Some(id) = todo.pop() {
        let Some(o) = doc.get(id) else {
            continue;
        };
        let mut partners = crate::offset::links::outlines_of(doc, id);
        partners.extend(
            crate::offset::links::sources_of(doc, o)
                .iter()
                .map(|s| s.id),
        );
        for p in partners {
            if keep.insert(p) {
                todo.push(p);
            }
        }
    }
    keep
}

/// Narrows `doc` to a one-off send of `ids` (Send selected only): keeps
/// the objects in `ids`, the members of the groups in `ids`, and every
/// object joined to a kept one by an outline link (the linked outlines of
/// a kept original, the originals of a kept outline, followed until none
/// is added, so greying stays as it is), and every bridge that holds a
/// kept object in the whole cut (cut with `knife`, taking unchanged
/// objects from `seed`). Kept objects lose `cut_alone`: a
/// test cut on its own before is cut again when it is picked. Everything
/// else is removed, and the groups it leaves empty or alone with it.
/// Each kept object still follows its own Hidden, Skip and
/// greying. Returns the kept test patterns that are cut (the ones a done
/// send marks as cut alone).
///
/// Refused with [`NOT_IN_DOCUMENT`] when no id names an object or a
/// group, and with [`nothing_cut_reason`] when nothing kept is cut.
pub fn restrict(
    doc: &mut Document,
    ids: &BTreeSet<ObjectId>,
    knife: crate::cutgeom::Knife,
    seed: Option<Arc<CutGeometry>>,
) -> Result<Vec<ObjectId>, CommandError> {
    let mut keep = with_linked(doc, ids);
    if keep.is_empty() {
        return Err(CommandError::Refused(NOT_IN_DOCUMENT.into()));
    }
    // The bridges that hold a kept object in the whole job come along:
    // they cut nothing themselves, but keep its cut as it is there. What
    // they hold is read from the whole cut itself, at this knife.
    if doc.objects.iter().any(|o| o.bridge.is_some()) {
        let whole = crate::commands::bridge::bridged_cut(doc, knife, seed);
        if let Some(layer) = whole.bridges.as_deref() {
            for o in doc.objects.iter().filter(|o| o.bridge.is_some()) {
                if layer.hosts_of(o.id).iter().any(|h| keep.contains(h)) {
                    keep.insert(o.id);
                }
            }
        }
    }
    doc.objects.retain(|o| keep.contains(&o.id));
    for o in &mut doc.objects {
        o.cut_alone = false;
    }
    doc.normalize_groups();
    doc.prune_hidden_issues();
    let left = crate::offset::links::left_out(doc);
    let cut: Vec<&flatcraft_core::document::Object> = doc
        .objects
        .iter()
        .filter(|o| o.bridge.is_none() && crate::offset::links::is_cut(o, &left))
        .collect();
    if cut.is_empty() {
        return Err(CommandError::Refused(
            nothing_cut_reason(doc.objects.iter().map(|o| {
                left.overflow.get(&o.id).and_then(|g| {
                    doc.group_node(*g)
                        .and_then(|n| n.auto_arrange.as_ref())
                        .map(crate::auto_group::Kind::of)
                })
            }))
            .into(),
        ));
    }
    Ok(cut
        .iter()
        .filter(|o| o.test_pattern.is_some())
        .map(|o| o.id)
        .collect())
}

/// Sends the active document's job as `job.send` (see
/// [`crate::jobs::send`]), all under the session lock: to `machine_id`,
/// else the document's machine, named `name`, else after the project
/// file. With `only`, a one-off send of those objects ([`restrict`]).
pub(crate) fn send(
    s: &mut Session,
    name: Option<String>,
    machine_id: Option<String>,
    only: Option<BTreeSet<ObjectId>>,
    origin: Origin,
) -> Result<Value, CommandError> {
    let doc_id = s.doc().id();
    let click = crate::jobs::send::click(s, doc_id, machine_id.as_deref(), name, only, origin)?;
    // A job of several steps (or with the runs of a force ladder) goes
    // through the runner, which plays the steps one after another with
    // the checks between them.
    let doc = &s.doc().document;
    if click.simulates() && doc.job.steps.len() == 1 && !crate::jobs::freeze::adds_ladder_runs(doc)
    {
        let (mut value, run) = send_to_simulator(s, click.profile(), origin)?;
        let sent = click.freeze_built(Arc::new(run.job.clone()))?.send()?;
        value["job_id"] = sent.value["job_id"].clone();
        return Ok(value);
    }
    let sent = click.freeze(None)?.send()?;
    Ok(sent.land(s))
}

/// The reply of a send to the simulator: nothing is written, cut, logged
/// or kept as the last sent job. `simulated: true`, `imitates` (the
/// plotter id) and the numbers of a send.
fn simulator_reply(plotter_id: &str, sum: &JobSummary) -> Value {
    json!({
        "simulated": true,
        "imitates": flatcraft_device::imitated(plotter_id),
        "toolpaths": sum.toolpaths,
        "cut_mm": sum.cut_mm,
        "travel_mm": sum.travel_mm,
        "warnings": sum.warnings,
    })
}

/// What a send of the active document to the simulator needs next.
pub(crate) enum SimulatorSend {
    /// The stored simulation is still valid for the document as it is.
    Ready(Arc<crate::simulate::SimRun>),
    /// The job must be planned and simulated ([`crate::simulate::compute`]),
    /// off the session lock when the caller can.
    Compute(Box<crate::simulate::SimInput>),
}

/// Step 1 of a send to the simulator, under the lock: the gate (always
/// allowed: nothing is cut), then the stored simulation while it is
/// valid, else the snapshot to plan and simulate. The checks a real send
/// makes (plotter, material, mat, a job that can be cut) fail here or in
/// the plan, with the same errors.
pub(crate) fn simulator_prepare(
    s: &Session,
    plotter: &PlotterProfile,
    origin: Origin,
) -> Result<SimulatorSend, CommandError> {
    if let GateDecision::Refuse(reason) =
        gate::check_send(origin, &plotter.transport, &s.prefs, s.has_ui)
    {
        return Err(CommandError::Refused(reason));
    }
    // Only a job of one step without ladder runs plays here (`send`
    // queues every other job, and `freeze` refuses its steps): its one
    // step is refused as a freeze refuses it, when nothing gives it a
    // force.
    let doc = &s.doc().document;
    let step = doc.job.primary();
    crate::materials::refuse_no_data(step, &s.resolve_material(step, plotter, None)?)?;
    let input = crate::simulate::snapshot(s, None, crate::simulate::SimGrid::Device)?;
    Ok(match crate::simulate::reusable(s, &input.key) {
        Some(run) => SimulatorSend::Ready(run),
        None => SimulatorSend::Compute(Box::new(input)),
    })
}

/// Step 3 of a send to the simulator, under the lock: the reply for `run`,
/// the planned and simulated job of the active document. The job the
/// simulation ran on is the one checked and summed up, so the reply is
/// exactly what the imitated plotter would get. The run is kept as the
/// document's last simulation while it is valid, and the send is noted
/// with `origin` ([`Session::last_simulator_send`]); nothing else is
/// stored.
pub(crate) fn simulator_finish(
    s: &mut Session,
    run: Arc<crate::simulate::SimRun>,
    origin: Origin,
) -> Result<Value, CommandError> {
    checked(run.job.job.clone())?;
    let sum = summary(&run.job);
    let mut value = simulator_reply(&run.job.built_for.id, &sum);
    value["simulation"] = run.report_json();
    s.note_simulator_send(run.key.doc_id, origin);
    crate::simulate::store(s, run);
    Ok(crate::commands::landed(s, value))
}

/// A send of the active document to the simulator, all under the lock
/// (a caller that holds it, like [`Session::execute`]): the reply and the
/// run. The window and the MCP server plan and simulate off the lock
/// (`crate::unlocked`).
fn send_to_simulator(
    s: &mut Session,
    plotter: &PlotterProfile,
    origin: Origin,
) -> Result<(Value, Arc<crate::simulate::SimRun>), CommandError> {
    let run = match simulator_prepare(s, plotter, origin)? {
        SimulatorSend::Ready(run) => run,
        SimulatorSend::Compute(input) => Arc::new(crate::simulate::compute(*input)?),
    };
    Ok((simulator_finish(s, Arc::clone(&run), origin)?, run))
}

/// The keep mode of the objects a job cuts (visible, not skipped), for
/// the cut log: its name when they all share it, "mixed" when they do
/// not, `None` when nothing is cut.
pub(crate) fn keep_mode_of(doc: &Document) -> Option<String> {
    let left = crate::offset::links::left_out(doc);
    let mut modes = doc
        .objects
        .iter()
        .filter(|o| crate::offset::links::is_cut(o, &left))
        .map(|o| o.keep);
    let first = modes.next()?;
    Some(if modes.all(|m| m == first) {
        first.key().to_string()
    } else {
        "mixed".to_string()
    })
}

/// Runs the safety check. Only a checked job can be sent, so an unsafe
/// job is refused at once and nothing is sent.
fn checked(job: EmittedJob) -> Result<CheckedJob, CommandError> {
    CheckedJob::check(job).map_err(|e| CommandError::Failed(TransportError::Unsafe(e).to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flatcraft_path::plan;

    /// A job at a speed below the preset's range is refused elsewhere. Here
    /// the corner keeps the lowest speed of the range on GPGL, and on HPGL it
    /// never gets faster than the job.
    #[test]
    fn the_slowest_corner_with_a_range_above_the_speed() {
        let store = flatcraft_device::ProfileStore::system();
        let mut gpgl = store.plotter("silhouette-cameo-2").unwrap();
        gpgl.speed_range = [6, 10];
        assert_eq!(slowest_corner(&gpgl, 4), 6);
        let mut hpgl = store.plotter("file-output-hpgl").unwrap();
        let Protocol::Hpgl { vs_range, .. } = &mut hpgl.protocol else {
            unreachable!()
        };
        *vs_range = Some([30, 400]);
        assert_eq!(slowest_corner(&hpgl, 20), 20);
    }

    #[test]
    fn weed_box_warnings_read_right() {
        assert_eq!(
            weed_box_blocked_warning(1),
            "A weed box would cut through material you keep, so it is not cut."
        );
        assert!(weed_box_blocked_warning(2).starts_with("2 weed boxes would cut"));
        assert!(weed_box_warning(1, false, false).starts_with("The weed box does not fit"));
        assert!(weed_box_warning(3, true, false).starts_with("3 weed boxes do not fit"));
    }

    #[test]
    fn rounding_warnings_say_what_the_rounding_left() {
        use flatcraft_path::quantize::RoundReport;
        assert!(rounding_warnings(&RoundReport::default()).is_empty());
        // Points it moved out of kept material need no warning.
        let moved = RoundReport {
            kept_moved: 4,
            ..RoundReport::default()
        };
        assert!(rounding_warnings(&moved).is_empty());
        let one = rounding_warnings(&RoundReport {
            kept_left: 1,
            ..RoundReport::default()
        });
        assert_eq!(
            one,
            [
                "1 blade move at a start or a corner could not be kept fully out of a piece you keep after rounding to plotter steps. Run the simulation to see where."
            ]
        );
        let both = rounding_warnings(&RoundReport {
            kept_left: 3,
            pushes_kept: 2,
            ..RoundReport::default()
        });
        assert_eq!(both.len(), 2, "{both:?}");
        assert!(both[0].starts_with("3 blade moves at a start or a corner could not be kept fully out of a piece you keep after rounding to plotter steps."));
        assert!(both[1].starts_with(
            "2 blade moves still push the blade from behind after rounding to plotter steps."
        ));
        assert!(both.iter().all(|w| !w.contains('\u{2014}')));
    }

    /// The tile plans of an offset series merge into one report: one
    /// warning with the sum, not one per tile.
    #[test]
    fn a_merged_rounding_report_counts_each_job_once() {
        use flatcraft_path::quantize::RoundReport;
        let r = RoundReport {
            kept_left: 1,
            ..RoundReport::default()
        };
        let w = rounding_warnings(&r.merge(r));
        assert_eq!(w.len(), 1);
        assert!(w[0].starts_with("2 blade moves"), "{w:?}");
    }

    /// The warnings of a real plan, with its rounding counts set by hand:
    /// both rounding warnings come once, after the plan's other ones, and
    /// a plan with nothing to say gives none.
    #[test]
    fn plan_warnings_carry_the_rounding_counts() {
        let square = kurbo::BezPath::from_svg("M20 20 H30 V30 H20 Z").unwrap();
        let input = [PlacedPath {
            path: square,
            source: PathRef {
                object: ObjectId(1),
                path_index: 0,
            },
        }];
        let s = PipelineSettings::with_defaults(
            kurbo::Rect::new(5.0, 5.0, 295.0, 295.0),
            kurbo::Point::ZERO,
        );
        let mut p = plan(&input, &s).unwrap();
        assert!(plan_warnings(&p, false, false, false).is_empty());
        p.rounding.kept_left = 1;
        p.rounding.pushes_kept = 2;
        p.dropped_short = 1;
        let w = plan_warnings(&p, false, false, false);
        assert_eq!(w.len(), 3, "{w:?}");
        assert_eq!(w[0], dropped_short_warning(1));
        assert!(
            w[1].starts_with("1 blade move at a start or a corner could not be kept fully out"),
            "{w:?}"
        );
        assert!(
            w[2].starts_with("2 blade moves still push the blade from behind"),
            "{w:?}"
        );
    }

    #[test]
    fn user_fixable_emit_errors_are_refusals() {
        let refused = [
            EmitError::OutOfRange {
                field: "speed",
                value: 0,
                min: 1,
                max: 10,
            },
            EmitError::CoordinateOutOfRange {
                note: "n".into(),
                axis: "x",
                mm: -1.0,
                origin_mm: 0.0,
                max_mm: 300.0,
                value: -20.0,
                max: 6000,
            },
            EmitError::UnknownMedia { id: "m".into() },
            EmitError::EmptyJob,
            EmitError::CompensationMismatch {
                profile: "host",
                geometry: "plain tip paths",
            },
            EmitError::SpeedInPath { reason: "r".into() },
        ];
        for e in refused {
            assert!(matches!(emit_error(e, "GPGL"), CommandError::Refused(_)));
        }
        let failed = [
            EmitError::DialectNotSupported,
            EmitError::EmptyDraw,
            EmitError::InvalidProfile { reason: "r".into() },
        ];
        for e in failed {
            assert!(matches!(emit_error(e, "GPGL"), CommandError::Failed(_)));
        }
    }

    #[test]
    fn emit_errors_name_the_language() {
        for e in [EmitError::NotGpgl, EmitError::NotHpgl] {
            assert_eq!(
                emit_error(e, "HPGL"),
                CommandError::Refused(NO_PLOTTER_COMMANDS.into())
            );
        }
        let CommandError::Refused(text) = emit_error(EmitError::EmptyJob, "HPGL") else {
            panic!("not a refusal")
        };
        assert!(text.starts_with("cannot build the HPGL job: "), "{text}");
        let CommandError::Refused(text) = emit_error(EmitError::EmptyJob, "GPGL") else {
            panic!("not a refusal")
        };
        assert!(text.starts_with("cannot build the GPGL job: "), "{text}");
    }

    #[test]
    fn the_emitted_geometry_is_what_the_plan_applied() {
        assert_eq!(geometry_kind(AppliedCompensation::Tip), GeometryKind::Tip);
        assert_eq!(
            geometry_kind(AppliedCompensation::Host { offset_mm: 0.3 }),
            GeometryKind::HostAxis { offset_mm: 0.3 }
        );
        assert_eq!(
            geometry_kind(AppliedCompensation::HostCalibration),
            GeometryKind::HostCalibration
        );
        assert!(!collapsed_warning(2).contains('\u{2014}'));
    }

    /// A mismatch the person can fix says how, in plain words.
    #[test]
    fn compensation_mismatches_say_the_fix() {
        let series = emit_error(
            EmitError::CompensationMismatch {
                profile: "firmware",
                geometry: GeometryKind::HostCalibration.describe(),
            },
            "GPGL",
        );
        let CommandError::Refused(text) = series else {
            panic!("{series}")
        };
        assert!(text.contains("needs Host knife compensation"), "{text}");
        let stale = emit_error(
            EmitError::CompensationMismatch {
                profile: "host",
                geometry: GeometryKind::Tip.describe(),
            },
            "GPGL",
        );
        let CommandError::Refused(text) = stale else {
            panic!("{stale}")
        };
        assert!(text.ends_with("Build the job again, so it is planned for this plotter preset."));
        let speeds = emit_error(EmitError::SpeedInPath { reason: "r".into() }, "GPGL");
        let CommandError::Refused(text) = speeds else {
            panic!("{speeds}")
        };
        assert!(
            text.ends_with(
                ": r. Build the job again, so it is planned for this plotter preset and speed."
            ),
            "{text}"
        );
        for t in [
            dropped_short_warning(1),
            dropped_short_warning(3),
            collapsed_warning(1),
            collapsed_warning(3),
            offset_mismatch_warning(0.3, 0.25),
        ] {
            assert!(!t.contains('\u{2014}'), "{t}");
        }
        assert_eq!(
            dropped_short_warning(2),
            "2 paths are shorter than half a plotter step and are not cut."
        );
        assert_eq!(
            offset_mismatch_warning(0.3, 0.25),
            "Host compensation uses 0.3 mm, the blade offset is 0.25 mm. The simulator uses the blade offset."
        );
    }

    #[test]
    fn unsafe_bytes_are_never_sent() {
        let bad = EmittedJob {
            bytes: b"FB1\x03H\x03".to_vec(),
            listing: vec![],
            collapsed: vec![],
            language: flatcraft_device::JobLanguage::Gpgl(flatcraft_device::GpglDialect::Cameo12),
        };
        let e = checked(bad).unwrap_err();
        assert!(matches!(e, CommandError::Failed(_)), "{e}");
        assert!(e.to_string().contains("safety check"), "{e}");
        let unterminated = EmittedJob {
            bytes: b"\x1b\x04".to_vec(),
            listing: vec![],
            collapsed: vec![],
            language: flatcraft_device::JobLanguage::Gpgl(flatcraft_device::GpglDialect::Cameo12),
        };
        assert!(checked(unterminated).is_err());
        let good = EmittedJob {
            bytes: b"\x1b\x04H\x03".to_vec(),
            listing: vec![],
            collapsed: vec![],
            language: flatcraft_device::JobLanguage::Gpgl(flatcraft_device::GpglDialect::Cameo12),
        };
        checked(good).unwrap();
    }
}
