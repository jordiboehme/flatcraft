//! Freezing a job at the click: every step planned and checked on the
//! document as it was then, so a later change never leaks into the job.

use std::collections::BTreeSet;
use std::sync::Arc;

use flatcraft_core::document::{Document, ObjectId, Step, StepId, Tool, WeedSettings};
use flatcraft_core::geometry::CutPath;
use flatcraft_core::test_pattern::PatternTest;
use flatcraft_device::gpgl::CheckedJob;
use flatcraft_device::{JobEnd, PlotterProfile, Protocol, TransportError, TransportSpec};
use flatcraft_path::Toolpath;
use flatcraft_sim::{TimeModel, estimate_seconds};

use super::state::{
    Bounds, Design, DesignSlot, DocAtClick, FrozenJob, FrozenStep, Payload, Setup, SimPlay,
    StepShape, ToolLine,
};
use crate::commands::{effective_media, profile_error};
use crate::cut_list::take;
use crate::cutgeom::Knife;
use crate::destination::Destination;
use crate::earlier::ahead::Ahead;
use crate::earlier::around::sheets_of_job;
use crate::export::{ExportLayer, collect, layer_colour, layer_name, write_layers};
use crate::job::{self, JobInput, JobResult};
use crate::machines::{Machine, SaveTo};
use crate::session::{CommandError, JobSummary, Origin, Session};
use crate::sheet::Sheet;
use crate::unlocked::Planned;

/// The larger side of a job's picture, in pixels: a person knows the job
/// by it in the main view of Jobs, also in a large window. Up to 0.3.1 it
/// was 320. Its lines are as thick for the picture as they were then
/// ([`crate::preview::render_job_png`]). Who draws it small makes a small
/// one of it.
pub const THUMBNAIL_PX: u32 = 1024;

/// A private session with a twin of the open document `doc_id`, taken at
/// the click, for [`freeze`] on a worker: the window or an agent snapshots
/// under the session lock and plans off it, and the document can change
/// meanwhile without reaching the job.
pub fn snapshot_of(s: &Session, doc_id: u64) -> Result<Session, CommandError> {
    let index = s.doc_index(doc_id)?;
    Ok(s.scratch_of(index))
}

/// Whether `step` of `doc` holds something to cut: an object that is no
/// bridge and is cut (not hidden, skipped or greyed; `left` from
/// [`crate::offset::links::left_out`]). A job of several steps runs only
/// such steps.
pub(crate) fn holds_a_cut(
    doc: &Document,
    left: &crate::offset::links::LeftOut,
    step: &Step,
) -> bool {
    doc.objects
        .iter()
        .any(|o| o.step == step.id && o.bridge.is_none() && crate::offset::links::is_cut(o, left))
}

/// How a whole document lies on a machine.
pub(super) struct Lies {
    pub facts: crate::mirror::MirrorFacts,
    /// The preset of the whole job.
    pub placing: PlotterProfile,
    pub place: crate::start::CutPlace,
}

/// Where `machine` with the preset `profile` cuts the whole document `doc`.
pub(super) fn lies(
    s: &Session,
    doc: &Document,
    profile: &PlotterProfile,
    machine: &Machine,
    knife: Knife,
) -> Lies {
    let facts = crate::mirror::MirrorFacts::from_session(doc, s);
    let placing = s.plotter_of_job(doc, profile, Some(&machine.id));
    let gap = s.prefs.roll_start_gap();
    let place = crate::start::cut_place(doc, &facts, &placing, knife, gap);
    Lies {
        facts,
        placing,
        place,
    }
}

/// The open document `doc_id` of `s` frozen as a job for `machine`: one
/// [`FrozenStep`] per step of its job settings that holds an object that
/// is cut, in cut order, each planned and checked on its own from the objects of
/// that step alone ([`JobInput::for_step`]), with the payload the
/// machine's kind takes. A document with nothing to cut in any step gets
/// its first step, which says why. `planned`, the plan the
/// Plan panel shows, is used when it is the plan of the document as it is
/// in `s` (one step, same input); otherwise the job is planned here, so
/// call it on a snapshot ([`snapshot_of`]) off the session lock.
///
/// With `only`, a one-off send of those objects (Send selected only) and
/// the knife it was checked with at the click ([`super::send::click`]):
/// the document is narrowed by [`job::restrict`] with that knife, which
/// the mirror flip uses too (a whole job uses the knife of the preset the
/// machine cuts with), `planned` is ignored and the
/// input gets no seed of the document's cut geometry, so covering in
/// Visible outline and group welding are worked out for the selection
/// alone. Only the steps that hold a selected object that is cut run,
/// each with the selected objects of that step. The test patterns it
/// cuts are in `tests_alone`, and the job is named
/// `<project>-selection`.
///
/// The job is named after the project file (else `flatcraft-job`) and
/// comes from the person; a caller sets `name` and `origin` when it knows
/// better. A machine set to ask leaves `folder` empty for the window to
/// fill.
pub fn freeze(
    s: &Session,
    doc_id: u64,
    machine: &Machine,
    planned: Option<Planned>,
    only: Option<(&BTreeSet<ObjectId>, Knife)>,
) -> Result<FrozenJob, CommandError> {
    let st = &s.docs[s.doc_index(doc_id)?];
    let profile = s
        .profiles
        .plotter(&machine.profile_id)
        .map_err(profile_error)?;
    // The knife of the preset the machine cuts with; a one-off send's is
    // the one it was narrowed with at the click.
    let knife = only.map_or_else(
        || crate::commands::knife_of_plotter(&profile),
        |(_, knife)| knife,
    );
    let only = only.map(|(ids, _)| ids);
    let mut doc = st.document.clone();
    doc.job.plotter_id = profile.id.clone();
    let (media, _) = effective_media(&profile, &doc.job)?;
    let (mat_id, mat) = (media.id.clone(), media.name.clone());
    // Where a run ends that nothing after it has to fit.
    let free_end = crate::roll::end_of_job(&profile, media, &doc.job);
    let same_place_again = crate::roll::same_place_again(&profile, media, &doc.job);
    let mut page_mm = (0.0, 0.0);
    // Mirror for iron-on, then the move to the origin of a roll: one for
    // the whole job, worked out on the whole document the right way round,
    // before a one-off send narrows it, so a recut of a part lands where
    // the whole cut puts it. An export is written as Layout has it: the
    // other app mirrors it.
    let Lies {
        facts,
        placing,
        place,
    } = lies(s, &doc, &profile, machine, knife);
    let export = matches!(profile.protocol, Protocol::Export { .. });
    let gap = s.prefs.roll_start_gap();

    // On a mirroring roll every step, and a one-off send, mirrors across
    // the roll of the whole document, so a recut of a part lands where
    // the whole cut puts it.
    let roll_end = crate::roll::mirror_end(&doc, &profile);
    let cut_of = |doc: &Document| -> BTreeSet<ObjectId> {
        let left = crate::offset::links::left_out(doc);
        let cut = |o: &&flatcraft_core::document::Object| {
            o.bridge.is_none() && crate::offset::links::is_cut(o, &left)
        };
        doc.objects.iter().filter(cut).map(|o| o.id).collect()
    };
    let whole_cut = cut_of(&doc);
    let tests_alone = match only {
        Some(ids) => job::restrict(&mut doc, ids, knife, st.cached_cut_geometry())?,
        None => Vec::new(),
    };
    // Only a part of a job that is too large as a whole starts on its own.
    let (place, on_its_own) = if only.is_some() {
        let placing = s.plotter_of_job(&doc, &profile, Some(&machine.id));
        crate::start::part_place(place, &st.document, &doc, &placing, knife, gap)
    } else {
        (place, false)
    };
    let part = only.is_some() && !whole_cut.is_subset(&cut_of(&doc));
    if let Some(t) = &place.too_large {
        return Err(CommandError::Refused(t.size.text()));
    }
    // The document's cut geometry and the Plan panel's plan are of the
    // whole document: never for a one-off send.
    let seed = if only.is_some() {
        None
    } else {
        st.cached_cut_geometry()
    };
    // The force ladder of a test pattern runs after its step, so a
    // document of one step with a ladder is a job of several runs.
    let several = doc.job.steps.len() > 1 || adds_ladder_runs(&doc);
    let mut planned = planned.filter(|_| !several && only.is_none());
    // A job of several steps runs the steps that hold something to cut
    // (for a one-off send, of the selection): a step that is empty, or
    // holds only bridges or hidden, skipped or greyed objects, is left
    // out.
    let mut left_out = Vec::new();
    let run: Vec<Step> = if several {
        let left = crate::offset::links::left_out(&doc);
        let run: Vec<Step> = doc
            .job
            .steps
            .iter()
            .filter(|st| holds_a_cut(&doc, &left, st))
            .cloned()
            .collect();
        if run.is_empty() {
            // Nothing anywhere: the first step says why.
            vec![doc.job.primary().clone()]
        } else {
            // The start check names the steps left out. A one-off send
            // leaves out the steps without a selected object: no news.
            if only.is_none() {
                left_out = doc
                    .job
                    .steps
                    .iter()
                    .filter(|st| !holds_a_cut(&doc, &left, st))
                    .map(|st| st.name.clone())
                    .collect();
            }
            run
        }
    } else {
        doc.job.steps.clone()
    };
    // The cut geometry of the whole document, step by step: each step's
    // input takes its own part of it, and the thumbnail shows it all.
    let whole = if several {
        let material = s.resolve_material(doc.job.primary(), &profile, Some(&machine.id))?;
        Some(
            // Only its lines are read.
            JobInput::from_parts_on(&doc, profile.clone(), &material, Some(&Sheet::default()))
                .with_seed(seed.clone())
                .cut_geometry(),
        )
    } else {
        None
    };
    let step_seed = whole.clone().or_else(|| seed.clone());
    let run = with_ladder(&doc, run, profile.force_range)?;
    // Every step shares one sheet. A selection, or a run of a force ladder,
    // cuts something else than the document has: the rest of the document
    // lies on the sheet all the same, and may be cut already. A blade the
    // plotter steers itself needs none of this.
    let host = matches!(
        profile.knife_compensation,
        flatcraft_device::KnifeCompensation::Host { .. }
    );
    let sheet = host.then(|| {
        if only.is_none() && run.iter().all(|r| r.doc.is_none()) {
            return Sheet::of(&doc);
        }
        let runs = run
            .iter()
            .map(|r| (&r.step, r.doc.as_ref().unwrap_or(&doc)));
        // A part that starts on its own lies anywhere beside the others.
        let around = if on_its_own { &doc } else { &st.document };
        Sheet::of(around).with_runs(runs)
    });
    let offsets = s.offsets_of_steps(&st.document, &profile, Some(&machine.id));
    let to = Destination {
        machine: Some(machine.clone()),
        plotter: profile.clone(),
    };
    let sheets = sheets_of_job(s, st, to.clone());
    let mut no_go = sheets.no_go(s);
    if let Some(named) = &s.earlier_call {
        no_go = no_go.and(named.no_go(&st.document, to.clone()));
    }
    let mut steps = Vec::with_capacity(run.len());
    let mut layers = Vec::new();
    let mut thumbnail = None;
    if let Some(whole) = &whole {
        thumbnail = crate::preview::render_job_png(
            &profile,
            &doc,
            whole,
            THUMBNAIL_PX,
            s.prefs.mat_color_light,
            place.start.as_ref(),
        )
        .ok();
    }
    for (i, r) in run.iter().enumerate() {
        let step = &r.step;
        let doc = r.doc.as_ref().unwrap_or(&doc);
        let material = s.resolve_material(step, &profile, Some(&machine.id))?;
        // Back to the origin when a later cut has to fit this one: the next
        // run while the sheet stays in, or another part of the same job. A part
        // that starts on its own fits nothing.
        let fits_next = i + 1 < run.len() && crate::roll::next_must_fit(step);
        let end = if fits_next || (part && !on_its_own) {
            JobEnd::Origin
        } else {
            free_end
        };
        // Nothing is known about this material and the step sets no force:
        // no force to cut with.
        crate::materials::refuse_no_data(step, &material)?;
        let plotter = s.plotter_of_step(step, &profile, Some(&machine.id));
        // The seed fits every blade: the limits, and with them the cut lines,
        // do not follow the offset.
        let plain = JobInput::for_step_on(doc, step.id, plotter, &material, sheet.as_ref())
            .with_roll_end(roll_end)
            .with_seed(step_seed.clone())
            .with_mirror(facts.clone())
            .ending(end)
            .with_offsets_of(&offsets)
            .keeping_off(&no_go)
            .in_job_on(&placing);
        // The start check's drawing shows the design the right way round,
        // at its place on the roll.
        let drawing = thumbnail.is_none().then(|| plain.clone());
        let input = plain.placed(&place);
        // How the run is cut: as flipped (a run of test patterns alone,
        // like a force ladder run, is never mirrored); on an export, how
        // the other app should mirror it.
        let mirror = if export {
            facts
                .applied(step.id)
                .filter(|_| r.ladder.is_none() && !only_patterns(doc, step.id))
        } else {
            input.cut_mirror
        };
        let material = input.material.clone();
        // Passes and a blade setting of the step's own are set by hand too
        // (the Job card's rule): compare with the material on its own.
        let plain = s.resolve_material(
            &crate::materials::plain_step(step),
            &profile,
            Some(&machine.id),
        )?;
        let source = crate::materials::source_against(step, &material, &plain);
        let tool = StepsTool::of(s, step, &profile, machine);
        let notes = ToolNotes::of(s, step, &profile, machine, r.ladder.is_some());
        let depth = crate::materials::step_depth(step, &material);
        let line = ToolLine::of(step.tool, None, depth);
        let blade_on = step.tool == Tool::Blade;
        let mut built = None;
        let mut sim = None;
        let mut sim_error = None;
        let bounds;
        let (payload, summary, estimate_s) = match &profile.protocol {
            Protocol::Export { .. } => {
                let export = collect(&input, None, false)?;
                page_mm = (export.width_mm, export.height_mm);
                let mut shapes: Vec<_> = export
                    .objects
                    .iter()
                    .flat_map(|o| o.shapes.iter().cloned())
                    .collect();
                shapes.extend(export.weeds.iter().cloned());
                bounds = Bounds::of_points(shapes.iter().flat_map(|sh| sh.points.iter()));
                let cut_mm = shapes
                    .iter()
                    .map(|sh| {
                        let mut len: f64 = sh.points.windows(2).map(|w| w[0].distance(w[1])).sum();
                        if sh.closed && sh.points.len() > 2 {
                            len += sh.points[sh.points.len() - 1].distance(sh.points[0]);
                        }
                        len
                    })
                    .sum();
                let (speed, force, passes) = crate::materials::values_of_cut(step, &material);
                let summary = JobSummary {
                    toolpaths: shapes.len(),
                    cut_mm,
                    travel_mm: 0.0,
                    warnings: Vec::new(),
                    speed,
                    force,
                    passes,
                };
                layers.push(ExportLayer {
                    name: layer_name(i + 1, &step.name),
                    colour: layer_colour(i + 1),
                    shapes,
                });
                // The file is written once, with a layer per step: the
                // first step carries it (filled in below).
                (Payload::Export(Vec::new()), summary, 0.0)
            }
            // Both plotter languages: `job::emit_plan` picks the emitter.
            Protocol::Gpgl { .. } | Protocol::Hpgl { .. } => {
                let planned = planned.take();
                let result: Arc<JobResult> = if profile.transport == TransportSpec::Simulator {
                    // Simulated now, off the session lock, so the window
                    // plays exactly this step once it ran. A step that
                    // cannot be simulated still runs, with nothing to play.
                    let key = crate::simulate::SimKey {
                        doc_id: st.id(),
                        doc_revision: st.revision(),
                        profiles_revision: s.profiles.revision(),
                        materials_revision: s.materials_revision(),
                        roll_gap: s.prefs.roll_start_gap().to_bits(),
                        goes: s.goes_to(st.id()),
                        strategy: input.job.primary().strategy,
                        grid: crate::simulate::SimGrid::Device,
                        step: step.id,
                    };
                    let frozen =
                        crate::simulate::frozen_input(input.clone(), key, s.prefs.mat_color_light);
                    match crate::simulate::compute(frozen) {
                        Ok(run) => {
                            let result = Arc::new(run.job.clone());
                            sim = Some(SimPlay(Arc::new(run)));
                            result
                        }
                        Err(e) => {
                            sim_error = Some(match e {
                                CommandError::Refused(m) | CommandError::NotFound(m) => m,
                                other => other.to_string(),
                            });
                            Arc::new(job::build_input(&input)?)
                        }
                    }
                } else {
                    match planned {
                        Some((p, r)) if p == input => r,
                        _ => Arc::new(job::build_input(&input)?),
                    }
                };
                if result.simulation_only {
                    return Err(CommandError::Failed(job::SIMULATION_ONLY.into()));
                }
                let summary = job::summary(&result);
                let estimate_s = estimate(&result);
                bounds = Bounds::of_plan(&result.plan);
                built = Some(Arc::clone(&result));
                let payload =
                    if profile.transport == TransportSpec::Simulator {
                        Payload::Simulate(Arc::clone(&result))
                    } else {
                        Payload::Commands(CheckedJob::check(result.job.clone()).map_err(|e| {
                            CommandError::Failed(TransportError::Unsafe(e).to_string())
                        })?)
                    };
                (payload, summary, estimate_s)
            }
        };
        if let Some(drawing) = drawing {
            let mut one = doc.clone();
            one.job.steps = vec![step.clone()];
            thumbnail = crate::preview::render_job_png(
                &profile,
                &one,
                &drawing.cut_geometry(),
                THUMBNAIL_PX,
                s.prefs.mat_color_light,
                place.start.as_ref(),
            )
            .ok();
        }
        steps.push(FrozenStep {
            step: step.clone(),
            material: material.name.clone(),
            speed: summary.speed,
            force: summary.force,
            passes: summary.passes,
            source,
            blade: s
                .blade_of_cut(step, &profile, Some(&machine.id))
                .filter(|_| blade_on),
            blade_depth: crate::materials::step_depth(step, &material),
            cut_intent: blade_on.then_some(material.cut_intent),
            tool: line.named(tool.name),
            tool_id: tool.id,
            offset_mm: tool.offset_mm,
            values_note: notes.values,
            tool_note: notes.tool,
            panel: s.panel_line_of(step, &profile),
            pen_values: notes.pen_values,
            blade_cut_m: None,
            payload,
            summary,
            estimate_s,
            result: built,
            stored: None,
            hidden: r.hidden,
            ladder: r.ladder,
            ladder_of: r.ladder_of,
            sim,
            sim_error,
            mirror,
            bounds,
            shapes: StepShape::of_step(step, &input.objects),
        });
    }
    if let (Protocol::Export { format, flavour }, Some(first)) =
        (&profile.protocol, steps.first_mut())
    {
        first.payload = Payload::Export(write_layers(*format, *flavour, page_mm, &layers));
    }

    let stem = st
        .path
        .as_ref()
        .and_then(|p| p.file_stem())
        .map(|n| n.to_string_lossy().into_owned());
    let name = job::display_name(stem.as_deref().unwrap_or(job::DEFAULT_NAME));
    let log = s.cut_log();
    for step in &mut steps {
        step.blade_cut_m = age_of_blade(&log, machine, step);
    }
    let blade_cut_m = age_for_the_job(&log, machine, &steps);
    let previous = previous_setup(s, machine, &profile);
    let as_cut = (&doc, place.flip.as_ref(), knife);
    let earlier = Ahead::of_design(s, st, to, &sheets, as_cut, &steps);
    Ok(FrozenJob {
        document: stem.unwrap_or_else(|| name.clone()),
        name: if only.is_some() {
            selection_name(&name)
        } else {
            name
        },
        tests_alone,
        path: st.path.clone(),
        machine: machine.id.clone(),
        machine_name: machine.name.clone(),
        thumbnail: Arc::new(thumbnail.unwrap_or_default()),
        mat_id,
        mat,
        steps,
        origin: Origin::User,
        folder: match &machine.saving() {
            SaveTo::Remember(p) => p.clone(),
            SaveTo::Ask => None,
        },
        keep_mode: job::keep_mode_of(&doc),
        previous,
        profile,
        left_out,
        mirrored_twice: if export {
            0
        } else {
            crate::mirror::mirrored_twice(&doc, &facts).len()
        },
        blade_cut_m,
        at_click: Some(at_click(st)),
        roll_width_mm: doc.job.roll_width_mm,
        again: None,
        moved: moved(place.start.as_ref()),
        on_its_own,
        part_of_a_job: part && place.start.is_some(),
        without_a_test: place.start.is_some_and(|s| s.without_a_test),
        goes_back: same_place_again && !part,
        earlier,
        designs: Vec::new(),
        design: DesignSlot::new(Design::Frozen {
            document: Arc::new(take::as_saved(s, st)),
            only: only.map(|ids| Arc::new(ids.clone())),
            plotter_name: take::plotter_name(s, &st.document),
        }),
    })
}

/// Whether a job that starts at `start` lies elsewhere than in Layout.
fn moved(start: Option<&crate::start::Start>) -> bool {
    start.is_some_and(crate::start::Start::moves)
}

/// One run of a frozen job: a step of the document, or a run of the
/// force ladder after it ([`with_ladder`]).
struct Run {
    step: Step,
    /// The document the run is planned from; `None` for the job's own.
    doc: Option<Document>,
    /// The force of a run of the force ladder.
    ladder: Option<u8>,
    /// The ladder of a run of the force ladder.
    ladder_of: Option<flatcraft_core::test_pattern::Ladder>,
    /// The step is hidden in the window. Only one run of a step says so.
    hidden: bool,
}

/// The name of the run of the force ladder at `force`.
pub fn ladder_run_name(force: u8) -> String {
    format!("Force ladder {force}")
}

/// The test patterns of `doc` that bring their force ladder to the cut in
/// step `step`: cut, with the ladder on, in a blade step. A pen draws a
/// pattern as it is: a force means nothing to it.
pub(crate) fn ladder_patterns(
    doc: &Document,
    left: &crate::offset::links::LeftOut,
    step: &Step,
) -> Vec<ObjectId> {
    if step.tool != Tool::Blade {
        return Vec::new();
    }
    doc.objects
        .iter()
        .filter(|o| {
            o.step == step.id
                && o.bridge.is_none()
                && crate::offset::links::is_cut(o, left)
                && o.test_pattern
                    .as_ref()
                    .is_some_and(|p| p.tests.contains(&PatternTest::ForceLadder))
        })
        .map(|o| o.id)
        .collect()
}

/// True if a job of `doc` adds runs of the force ladder: a test pattern
/// with the ladder on is cut in a blade step. Such a job runs several
/// times even with one step.
pub fn adds_ladder_runs(doc: &Document) -> bool {
    let left = crate::offset::links::left_out(doc);
    doc.job
        .steps
        .iter()
        .any(|st| !ladder_patterns(doc, &left, st).is_empty())
}

/// `doc` with the step of `step.id` replaced by `step` and the geometry
/// of the objects in `paths` replaced; an object left with no path, and
/// every other object of that step when `only`, is taken out.
fn with_paths(
    doc: &Document,
    step: &Step,
    paths: &std::collections::BTreeMap<ObjectId, Vec<CutPath>>,
    only: bool,
) -> Document {
    let mut out = doc.clone();
    if let Some(own) = out.job.steps.iter_mut().find(|st| st.id == step.id) {
        *own = step.clone();
    }
    let id = step.id;
    out.objects.retain_mut(|o| match paths.get(&o.id) {
        Some(p) if p.is_empty() => false,
        Some(p) => {
            // The frame and the place stay: only the lines go.
            o.geometry = Arc::new(p.clone());
            true
        }
        None => !(only && o.step == id),
    });
    out.normalize_groups();
    out.prune_hidden_issues();
    out
}

/// The runs of the steps `run` of `doc`: each step, and after a step that
/// cuts a test pattern with its force ladder on, one run per force of the
/// ladder. A run of the ladder cuts only that force's squares and digits,
/// at that force, with no pause, note or weeding (same tool, blade,
/// material and mat, so it starts by itself); the rest of the pattern is
/// cut in its own step. The mat stays loaded through the runs, and the
/// last run keeps what the step says. A step left with nothing to cut is
/// left out, and its first run takes its pause and note. A ladder outside
/// `force_range` (the plotter's) is refused, never clamped.
fn with_ladder(
    doc: &Document,
    run: Vec<Step>,
    force_range: [u8; 2],
) -> Result<Vec<Run>, CommandError> {
    let mut out = Vec::with_capacity(run.len());
    let left = crate::offset::links::left_out(doc);
    for step in run {
        let hidden = doc.step_view.hidden.contains(&step.id);
        let ids = ladder_patterns(doc, &left, &step);
        if ids.is_empty() {
            out.push(Run {
                step,
                doc: None,
                ladder: None,
                ladder_of: None,
                hidden,
            });
            continue;
        }
        // The ladder logged with every run: the first pattern's (patterns
        // of one step with other ladders share the runs of their forces).
        let mut ladder_of = None;
        let mut rest = std::collections::BTreeMap::new();
        let mut forces = std::collections::BTreeMap::<u8, std::collections::BTreeMap<_, _>>::new();
        for id in &ids {
            let Some(o) = doc.get(*id) else { continue };
            if let Some(p) = &o.test_pattern {
                p.ladder.check(force_range).map_err(CommandError::Refused)?;
                ladder_of.get_or_insert(p.ladder);
            }
            let (others, ladder) = crate::patterns::split_ladder(&o.geometry);
            rest.insert(*id, others);
            for (f, paths) in ladder {
                forces.entry(f).or_default().insert(*id, paths);
            }
        }
        let count = forces.len();
        let mut parent = step.clone();
        if count > 0 {
            parent.mat_stays_loaded = true;
        }
        let rest = with_paths(doc, &parent, &rest, false);
        let left = crate::offset::links::left_out(&rest);
        let holds = rest.objects.iter().any(|o| {
            o.step == step.id && o.bridge.is_none() && crate::offset::links::is_cut(o, &left)
        });
        if holds {
            out.push(Run {
                step: parent,
                doc: Some(rest),
                ladder: None,
                ladder_of: None,
                hidden,
            });
        }
        for (i, (force, paths)) in forces.into_iter().enumerate() {
            let mut own = step.clone();
            own.name = ladder_run_name(force);
            own.force = Some(force);
            own.weed = WeedSettings::default();
            if holds || i > 0 {
                own.pause_before = false;
                own.note.clear();
            }
            own.mat_stays_loaded = i + 1 < count || step.mat_stays_loaded;
            let doc = with_paths(doc, &own, &paths, true);
            out.push(Run {
                step: own,
                doc: Some(doc),
                ladder: Some(force),
                ladder_of,
                // A step left out hands its hidden notice to its first run.
                hidden: !holds && i == 0 && hidden,
            });
        }
    }
    Ok(out)
}

/// True when step `step` of `doc` has nothing to cut but test patterns
/// (and bridges): nothing of it is ever mirrored.
fn only_patterns(doc: &Document, step: StepId) -> bool {
    let left = crate::offset::links::left_out(doc);
    !doc.objects.iter().any(|o| {
        o.step == step
            && o.bridge.is_none()
            && o.test_pattern.is_none()
            && crate::offset::links::is_cut(o, &left)
    })
}

/// The name of a one-off send of the job named `name`.
pub(crate) fn selection_name(name: &str) -> String {
    job::display_name(&format!("{name}-selection"))
}

/// The tool of a frozen step ([`Session::tool_of`]).
struct StepsTool {
    id: Option<String>,
    name: Option<String>,
    /// The offset of its blade, when it is not the preset's.
    offset_mm: Option<f64>,
}

impl StepsTool {
    fn of(s: &Session, step: &Step, profile: &PlotterProfile, machine: &Machine) -> Self {
        if matches!(profile.protocol, Protocol::Export { .. }) {
            // The other app cuts, with a blade of its own.
            return Self {
                id: None,
                name: None,
                offset_mm: None,
            };
        }
        let tool = s.tool_of(step, profile, Some(&machine.id));
        Self {
            offset_mm: tool
                .offset_mm
                .filter(|mm| profile.with_blade_offset(Some(*mm)) != *profile),
            id: tool.id,
            name: tool.name,
        }
    }
}

/// What the start check has to say of the tool of a step, frozen with it.
#[derive(Default)]
struct ToolNotes {
    values: Option<String>,
    tool: Option<String>,
    pen_values: bool,
}

impl ToolNotes {
    /// Of `step`; `ladder` for a run of a force ladder, which sets its
    /// force itself. Nothing on an export: the other app cuts.
    fn of(
        s: &Session,
        step: &Step,
        profile: &PlotterProfile,
        machine: &Machine,
        ladder: bool,
    ) -> Self {
        if matches!(profile.protocol, Protocol::Export { .. }) {
            return Self::default();
        }
        let id = Some(&machine.id);
        let mut typed = step.clone();
        if ladder {
            typed.force = None;
        }
        // Every value the picked pen has is the step's.
        let pen = (step.tool == Tool::Pen)
            .then(|| machine.tool(step.tool_id.as_deref()?))
            .flatten();
        let pen_values = pen.is_some_and(|pen| {
            let (speed, force) = pen.pen_values(profile);
            step.speed.is_none_or(|v| Some(v) == speed)
                && step.force.is_none_or(|v| Some(v) == force)
        });
        Self {
            values: s.values_note(&typed, profile, id).1,
            tool: (step.tool_id.is_some())
                .then(|| s.tool_note(step, profile, id))
                .flatten(),
            pen_values,
        }
    }
}

/// Metres the blade of `step` had cut on `machine` since it was new; `None`
/// for a pen.
pub(super) fn age_of_blade(
    log: &crate::cutlog::CutLog,
    machine: &Machine,
    step: &FrozenStep,
) -> Option<f64> {
    if step.tool.tool() == Tool::Pen {
        return None;
    }
    let blade = step.tool_id.as_deref().or(step.blade.as_deref());
    let blade = blade.unwrap_or(crate::machine_tools::FIRST_BLADE);
    crate::machines::blade_cut_m(log, machine, Some(blade))
}

/// The same for a job as a whole: that of its first step, and of a pen that
/// of the blade in the machine.
pub(super) fn age_for_the_job(
    log: &crate::cutlog::CutLog,
    machine: &Machine,
    steps: &[FrozenStep],
) -> Option<f64> {
    match steps.first() {
        Some(first) if first.tool.tool() == Tool::Blade => age_of_blade(log, machine, first),
        _ => crate::machines::blade_cut_m(log, machine, None),
    }
}

/// `setup` with the tool that `machine` says is in it, and the cap setting
/// of that one. Without a list of tools nothing changes: the last job says
/// it.
pub(super) fn with_tool_in(setup: Setup, machine: &Machine) -> Setup {
    let Some(is_in) = machine.holds() else {
        return setup;
    };
    let cap = machine.remembered.blade.clone();
    Setup {
        tool: Some(is_in.tool),
        blade: cap.filter(|_| is_in.tool == Tool::Blade),
        tool_id: is_in.id,
        tool_name: is_in.name,
        ..setup
    }
}

/// What `machine` remembers having in it, with names.
pub(super) fn previous_setup(s: &Session, machine: &Machine, profile: &PlotterProfile) -> Setup {
    let r = &machine.remembered;
    let setup = Setup {
        tool: r.tool,
        blade: r.blade.clone(),
        material_id: r.material_id.clone(),
        material: r.material_id.as_ref().map(|id| {
            s.materials
                .data
                .material_ref(id)
                .map_or_else(|| id.clone(), |m| m.display_name())
        }),
        mat_id: r.mat_id.clone(),
        mat: r.mat_id.as_ref().map(|id| {
            profile
                .media
                .iter()
                .find(|m| &m.id == id)
                .map_or_else(|| id.clone(), |m| m.name.clone())
        }),
        // A machine remembers no settings: they are not compared.
        ..Setup::default()
    };
    with_tool_in(setup, machine)
}

/// A job already built (`result`: an offset series, or the job the
/// Simulator just played) frozen as a job of one step for `machine`, in
/// the open document `doc_id`, named `name` (else after the project
/// file). It sends exactly `result`:
/// the simulator gets it to play, every other machine its checked bytes.
/// `result` must be built for the machine's profile as it is now; anything
/// else is an internal failure and nothing is queued.
pub fn freeze_built(
    s: &Session,
    doc_id: u64,
    machine: &Machine,
    result: Arc<JobResult>,
    name: Option<String>,
) -> Result<FrozenJob, CommandError> {
    let st = &s.docs[s.doc_index(doc_id)?];
    let profile = s
        .profiles
        .plotter(&machine.profile_id)
        .map_err(profile_error)?;
    if result.simulation_only {
        return Err(CommandError::Failed(job::SIMULATION_ONLY.into()));
    }
    let of_step = s.plotter_of_step(st.document.job.primary(), &profile, Some(&machine.id));
    if result.built_for != of_step {
        return Err(CommandError::Failed(job::BUILT_FOR_OTHER_PLOTTER.into()));
    }
    let mut doc = st.document.clone();
    doc.job.plotter_id = profile.id.clone();
    let (media, _) = effective_media(&profile, &doc.job)?;
    let mut step = doc.job.primary().clone();
    let hidden = doc.step_view.hidden.contains(&step.id);
    // The step cuts what the job was built with.
    step.strategy = result.strategy;
    let material = s.resolve_material(&step, &profile, Some(&machine.id))?;
    // A calibration series or a planned job cuts with the material's
    // values too: never with an invented force.
    crate::materials::refuse_no_data(&step, &material)?;
    let plain = s.resolve_material(
        &crate::materials::plain_step(&step),
        &profile,
        Some(&machine.id),
    )?;
    // What its material colour fills, placed as the result cuts it. A
    // calibration series cuts its own tiles, never the document.
    let shapes = if result.calibration.is_some() || step.material_colour.is_none() {
        Vec::new()
    } else {
        let input = JobInput::from_parts(&doc, of_step, &material);
        let place = crate::start::CutPlace {
            flip: result.cut_mirror.and_then(|_| {
                let facts = crate::mirror::MirrorFacts::from_session(&doc, s);
                crate::mirror::cut_flip(&doc, &facts, input.knife())
            }),
            start: result.start,
            too_large: None,
        };
        let input = input.placed(&place);
        StepShape::of_step(&step, &input.objects)
    };
    let source = crate::materials::source_against(&step, &material, &plain);
    let blade_on = step.tool == Tool::Blade;
    // A calibration series has no place in Layout.
    let at_origin = result.calibration.is_none() && moved(result.start.as_ref());
    let without_a_test =
        result.calibration.is_none() && result.start.is_some_and(|s| s.without_a_test);
    let goes_back =
        result.calibration.is_none() && crate::roll::same_place_again(&profile, media, &doc.job);
    let summary = job::summary(&result);
    let mirror = result.cut_mirror;
    // A calibration series cuts its own tiles, not the document.
    let design = (result.calibration.is_none()).then(|| take::as_saved(s, st));
    let payload = if profile.transport == TransportSpec::Simulator {
        Payload::Simulate(Arc::clone(&result))
    } else {
        Payload::Commands(
            CheckedJob::check(result.job.clone())
                .map_err(|e| CommandError::Failed(TransportError::Unsafe(e).to_string()))?,
        )
    };
    let keep_mode = if result.calibration.is_some() {
        // A calibration row cuts only pieces (its tiles), never the
        // document's keep modes.
        Some(flatcraft_core::document::KeepMode::Pieces.key().to_string())
    } else {
        job::keep_mode_of(&doc)
    };
    let stem = st
        .path
        .as_ref()
        .and_then(|p| p.file_stem())
        .map(|n| n.to_string_lossy().into_owned());
    let name =
        name.unwrap_or_else(|| job::display_name(stem.as_deref().unwrap_or(job::DEFAULT_NAME)));
    let tool = StepsTool::of(s, &step, &profile, machine);
    let notes = ToolNotes::of(s, &step, &profile, machine, false);
    let mut frozen = FrozenStep {
        tool: ToolLine::of(
            step.tool,
            None,
            crate::materials::step_depth(&step, &material),
        )
        .named(tool.name),
        tool_id: tool.id,
        offset_mm: tool.offset_mm,
        values_note: notes.values,
        tool_note: notes.tool,
        panel: s.panel_line_of(&step, &profile),
        pen_values: notes.pen_values,
        blade_cut_m: None,
        source,
        blade: s
            .blade_of_cut(&step, &profile, Some(&machine.id))
            .filter(|_| blade_on),
        blade_depth: crate::materials::step_depth(&step, &material),
        cut_intent: blade_on.then_some(material.cut_intent),
        ladder_of: None,
        material: material.name.clone(),
        speed: summary.speed,
        force: summary.force,
        passes: summary.passes,
        step,
        payload,
        estimate_s: estimate(&result),
        summary,
        bounds: Bounds::of_plan(&result.plan),
        result: Some(result),
        stored: None,
        hidden,
        ladder: None,
        sim: None,
        sim_error: None,
        // A job built already (an offset series, a played simulation) was
        // built with its own flip.
        mirror,
        shapes,
    };
    let log = s.cut_log();
    frozen.blade_cut_m = age_of_blade(&log, machine, &frozen);
    let steps = vec![frozen];
    Ok(FrozenJob {
        document: stem.unwrap_or_else(|| name.clone()),
        name,
        path: st.path.clone(),
        machine: machine.id.clone(),
        machine_name: machine.name.clone(),
        thumbnail: Arc::default(),
        mat_id: media.id.clone(),
        mat: media.name.clone(),
        origin: Origin::User,
        folder: match &machine.saving() {
            SaveTo::Remember(p) => p.clone(),
            SaveTo::Ask => None,
        },
        keep_mode,
        previous: previous_setup(s, machine, &profile),
        profile,
        tests_alone: Vec::new(),
        left_out: Vec::new(),
        mirrored_twice: 0,
        blade_cut_m: age_for_the_job(&log, machine, &steps),
        steps,
        at_click: Some(at_click(st)),
        roll_width_mm: doc.job.roll_width_mm,
        again: None,
        moved: at_origin,
        on_its_own: false,
        part_of_a_job: false,
        without_a_test,
        goes_back,
        earlier: Ahead::default(),
        designs: Vec::new(),
        design: design.map_or_else(DesignSlot::default, |document| {
            DesignSlot::new(Design::Frozen {
                document: Arc::new(document),
                only: None,
                plotter_name: take::plotter_name(s, &st.document),
            })
        }),
    })
}

/// The document `st` (a twin taken at the click) as it was at the click.
fn at_click(st: &crate::session::DocState) -> DocAtClick {
    DocAtClick {
        doc_id: st.id(),
        revision: st.revision(),
        dirty: st.dirty,
    }
}

/// The estimated time of `result` in seconds, as the Simulator says it.
pub fn estimate(result: &JobResult) -> f64 {
    let cut: Vec<Toolpath> = result.cut_toolpaths().cloned().collect();
    estimate_of(result, &cut)
}

/// [`estimate`], with the toolpaths of `result` that are really cut.
pub(crate) fn estimate_of(result: &JobResult, cut: &[Toolpath]) -> f64 {
    // HPGL has a speed of its own, in a unit nobody knows, and the speeds
    // at corners are parts of that one.
    let sent = match result.built_for.protocol {
        Protocol::Hpgl { speed: Some(v), .. } => v,
        _ => result.settings.speed.into(),
    };
    estimate_seconds(
        cut,
        result.plan.home,
        result.settings.speed,
        sent,
        &TimeModel::PROVISIONAL,
    )
}
