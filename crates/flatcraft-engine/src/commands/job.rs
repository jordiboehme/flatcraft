//! Job preview and send.

use std::collections::BTreeSet;

use flatcraft_core::document::{ObjectId, StepId};
use serde::Deserialize;
use serde_json::{Value, json};

use super::command;
use crate::session::{CommandError, Origin, Session};

/// Most listing lines `job.preview` returns.
const PREVIEW_LINES: usize = 200;

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PreviewParams {
    /// The step to preview (see steps.list). Default: the active step.
    pub step: Option<u32>,
}

/// The step `step` names, else the active step; refused when the active
/// document has no such step.
fn step_or_active(s: &Session, step: Option<u32>) -> Result<StepId, CommandError> {
    let doc = &s.doc().document;
    match step {
        Some(id) => {
            crate::steps::exists(doc, StepId(id))?;
            Ok(StepId(id))
        }
        None => Ok(doc.active_step()),
    }
}

/// The blade or pen step `step` of the active document is planned with.
fn tool_json(s: &Session, step: StepId) -> Value {
    let doc = &s.doc().document;
    let Some(step) = doc.job.step(step) else {
        return Value::Null;
    };
    let facts = super::steps::tool_facts(s, doc, step);
    json!({
        "kind": step.tool,
        "id": facts.tool.id,
        "name": facts.tool.name,
        "note": facts.note,
        "values_note": facts.values_note,
    })
}

/// How `job.preview` reports the mirror of step `step`: off, layout or
/// each_group as it is cut, or null while the question is open for a step
/// cut from the back.
fn preview_mirror(s: &Session, step: StepId) -> Value {
    let facts = crate::mirror::MirrorFacts::from_session(&s.doc().document, s);
    if facts.asks() && facts.asking.contains(&step) {
        return Value::Null;
    }
    json!(facts.applied(step).map_or("off", |m| m.key()))
}

fn run_preview(s: &mut Session, p: PreviewParams, _: Origin) -> Result<Value, CommandError> {
    let step = step_or_active(s, p.step)?;
    let goes = s.goes_to(s.doc().id());
    let tool = tool_json(s, step);
    let mut input = crate::job::JobInput::of_step(s, step)?;
    input.earlier = crate::earlier::around::found(s, s.doc());
    let earlier = crate::earlier::around::said(s, s.doc());
    let with_earlier = |warnings: &[String]| [warnings, &earlier].concat();
    let result = match crate::job::build_classified(&input) {
        Ok(r) => r,
        // A job that cannot be cut for reasons the report explains: the
        // reasons as data, so an agent can run their fixes.
        Err(f) if !f.issues.is_empty() || input.too_large.is_some() => {
            let reason = match &f.error {
                CommandError::Refused(text) | CommandError::Failed(text) => text.clone(),
                other => other.to_string(),
            };
            let mut value = json!({
                "ready": false,
                "step": step.0,
                "tool": tool,
                "mirror": preview_mirror(s, step),
                "start_at_origin": crate::start::state_json(s),
                "nothing_to_cut": f.nothing_to_cut,
                "reason": reason,
                "toolpaths": 0,
                "warnings": with_earlier(&f.warnings),
                "issues": crate::report::issues_json(&f.issues),
            });
            s.name_place(&mut value, &goes);
            return Ok(value);
        }
        Err(f) => return Err(f.error),
    };
    let passes = crate::job::summary(&result).passes;
    let listing: Vec<Value> = result
        .job
        .listing
        .iter()
        .take(PREVIEW_LINES)
        .map(|l| json!({ "command": l.command, "note": l.note }))
        .collect();
    let mut value = json!({
        "ready": true,
        "step": step.0,
        "tool": tool,
        "mirror": preview_mirror(s, step),
        "start_at_origin": crate::start::state_json(s),
        "estimate_s": crate::jobs::freeze::estimate(&result),
        "nothing_to_cut": false,
        "issues": crate::report::issues_json(&result.issues),
        "toolpaths": result.toolpaths_cut(),
        "cut_mm": result.plan.cut_mm,
        "travel_mm": result.plan.travel_mm,
        "warnings": with_earlier(&result.warnings),
        "settings": {
            "speed": result.settings.speed,
            "force": result.settings.force,
            "passes": passes,
            "track_enhancing": result.settings.track_enhancing,
        },
        "bytes": result.job.bytes.len(),
        "listing_total": result.job.listing.len(),
        "listing": listing,
    });
    s.name_place(&mut value, &goes);
    s.doc_mut().set_last_job(result);
    Ok(value)
}

command!(
    JobPreview,
    id: "job.preview",
    title: "Preview job",
    mutates: false,
    params: PreviewParams,
    run: run_preview,
    description: "Plans the cut of one step of the active document (step, default the active step; a project of one step has one) and builds the plotter commands (GPGL or HPGL, by the plotter) without sending anything. Each step is its own job part: it cuts only the objects of that step, with that step's material and settings; a pen step draws every line as it is, with no overcut and no weeding (in GPGL also with FC0). Read the project notes (document.notes or document.state) before a cut. Only visible objects are cut; on a mat, or on a roll with Start at the origin off (job.set_start_at_origin), they must lie inside the cutting area; with it on their place does not matter, only the size of the whole job. Speed, force and passes come from the material for this plotter, then the job overrides. When the job cannot be cut for a reason you can fix (nothing to cut, objects outside the cutting area, or a job too large for the roll) it does not fail: it returns {ready: false, nothing_to_cut (true when no object gives anything to cut), reason (the refusal job.send would give), toolpaths: 0, warnings: [text], issues: [issue]} with every reason that applies, each with fixes to run (codes empty_document, hidden, skipped, cut_alone, auto_arrange_overflow, auto_copy_overflow, fill_ignored, thin_slivers, no_paths, too_small, outside_area, larger_than_area, job_too_large; see document.check for the issue format and the codes). Other problems (a broken profile, passes out of range) are still errors. Both replies hold step (the step id), tool: {kind (blade or pen), id and name (the blade or pen of the machine the step is planned with; null without a list of tools, and id null for a pen that is not in the list), note (null, or what to tell the person about it: a blade step without a picked blade cuts with the one its material was last cut well with on this machine, else with the one that was last in the machine, and the start check names it; or another tool than the project's is used), values_note (null, or that the step's speed, force and passes were typed for another blade, or for no blade FlatCraft knows)}, plotter_id (the plotter preset it was planned with), machine_id and machine (the id and the name of the machine it is for, null for a simulator), the same ones job.send uses without a machine_id, and mirror: how the step is cut (off, layout or each_group, see job.set_mirror; the listing is of the flipped cut), or null while its material is cut from the back and the job has no mirror answer yet (job.send is then refused with \"Choose how to mirror first.\"). Both also hold start_at_origin (see job.set_start_at_origin; null on a mat). On a roll start_at_origin says how far the job was moved to the corner where the cut starts (moved_by_mm); positions in this reply are on the roll, after the move. On a roll an HPGL cutter stops behind the last cut (its last move goes to the furthest feed of the job, at the side) and not at 0,0. It goes back to 0,0 when another step follows and mat_stays_loaded of this step is on, and when only a part of the job is sent (job.send with ids), so the cuts fit together. With Start at the origin off it goes back to 0,0 too when start_at_origin.corner is top_left or top_right; a cutter with a bottom corner still stops behind the cut. Silhouette plotters go back to the start of the roll. Whether the next job begins behind the last cut is up to the cutter: some keep the old origin, so never tell the person that the next job starts on fresh vinyl. A job that can be cut returns {ready: true, step, estimate_s (an estimated time of the step in seconds, from a provisional speed model), nothing_to_cut: false, issues (problems that do not stop the cut, like fill_ignored or thin_slivers, and with mirror each_group objects_close and objects_overlap for two objects that meet only once each is flipped in its place: tell the person before the cut), toolpaths (how many paths are cut, passes counted, without the ones too small for one plotter step), cut_mm (blade-down length incl. overcut and passes), travel_mm, warnings: [text], settings: {speed, force, passes, track_enhancing}, bytes (job size), listing_total, listing: [{command, note}] (the first 200 commands; notes read \"object <id> '<name>', path <i> [<label>], pass <p>\", or \"..., passes 1-<n>\" for a closed path cut <n> times in a row without lifting the blade; weed paths read \"weed line <n>, pass <p>\", \"weed box <n>, pass <p>\" or, without a mat, \"weed box <n> piece, pass <p>\" for the band pieces of a box; with host knife compensation a path the blade lifts inside is cut as several runs, and each of their notes ends in \" run <k>\", counted from 1; with host compensation a blade step may begin with a \"warm-up cut\", a short cut that gives the blade a chance to turn before the first shape, counted in cut_mm but not in toolpaths; FlatCraft looks for a spot for it in the waste, and without one it makes no such cut and a warning says so)}. Warnings also name objects that are not cut (hidden, skipped, greyed by a linked outline, not fitting the frame of their Auto-arrange or Auto-copy group: \"'<name>' does not fit its group's frame, so it is not cut.\", a linked outline is built without its originals that do not fit, and one whose originals all do not fit is not cut: \"'<name>' outlines only objects that don't fit their group's frame, so it is not cut.\", or a test pattern a job.send with ids cut on its own already: \"'<name>' was cut on its own already, so it is left out. Put it back to cut it again.\"), paths too small for the plotter, and a host compensation offset that differs from the blade offset. When the person ticked earlier jobs of the sheet in FlatCraft, warnings also say what of the design (all its steps) lies on one of those cuts or nearer than the distance the person set, and which ticked job cut at a place FlatCraft does not know; job.send says the same of the machine it goes to, and both can still be cut. arrange.next_to_earlier_cuts moves the design clear of them.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SimulateParams {
    /// Simulate the job planned with this strategy instead of the step's own: quality, fast or outlines_last. The step keeps its strategy.
    pub strategy: Option<super::profiles::StrategyParam>,
    /// The step to simulate (see steps.list). Default: the active step.
    pub step: Option<u32>,
}

fn run_simulate(s: &mut Session, p: SimulateParams, _: Origin) -> Result<Value, CommandError> {
    let step = step_or_active(s, p.step)?;
    let run = crate::simulate::current_step(s, p.strategy.map(Into::into), Some(step))?;
    let mut report = run.report_json();
    report["step"] = json!(step.0);
    s.name_place(&mut report, &run.key.goes);
    report["start_at_origin"] = crate::start::state_json(s);
    Ok(super::landed(s, report))
}

command!(
    JobSimulate,
    id: "job.simulate",
    title: "Simulate job",
    mutates: false,
    params: SimulateParams,
    run: run_simulate,
    description: "Simulates where the blade tip really goes for one step of the job of the active document (step, default the active step) and grades the cut, without sending anything. It plans the step like job.preview (optional strategy: quality, fast or outlines_last, for this run only) and runs the drag knife model over every toolpath that is really cut, with every point rounded to the plotter's device grid. mode follows the plotter preset's knife compensation: host (FlatCraft steers the blade, simulated), pen (no compensation, simulated with the preset's blade offset, so a knife set to None shows its real corners; set the blade offset to 0 for a pen) or firmware (not simulated: simulated is false, the note says why, and only the commanded path is reported, with max_turn_per_vertex_deg, the largest heading change at one curve vertex). Returns {doc_id, document_name, step, mode, simulated, note (firmware only), strategy, score (0 to 100: on_target_pct less up to 2 points for how far the trace runs off the line on average, metrics.mean_deviation_mm against end_to_end_mm, so two jobs fully on target still score apart; null in firmware mode), on_target_pct (0 to 100: the share of the cut length that is neither uncut nor stray; null in firmware mode), grade (good, fair or poor; null in firmware mode), metrics: {mean_deviation_mm, max_hausdorff_mm, max_correspondence_mm, max_span_frechet_mm, max_corner_deviation_mm, max_into_kept_mm, max_twist_deg, max_start_deviation_mm, max_closure_gap_mm (where a ring meets its start: the gap from the last tip to the trace of its first half lap), max_start_mark_mm (the part of that gap that comes from a start cut off the line, at the wrong blade heading), uncut_mm, stray_mm, waste_mm, cut_mm, travel_mm, travel_crossings, segments, lifts, pushed} (in firmware mode metrics holds only travel_mm, cut_mm, segments and lifts of the commanded path; the other keys are left out, not null), estimate_s (an estimated job time in seconds, from a provisional speed model), limits: {algorithm_mm, device_mm, end_to_end_mm}, worst_spots: [{x_mm, y_mm, deviation_mm, kind (deviation, uncut, pushed or into_kept), toolpath (the number in the path preview), note}], worst_paths: [up to 20 {toolpath, note, hausdorff_mm, corner_deviation_mm, start_deviation_mm, closure_gap_mm, start_mark_mm, uncut_mm, stray_mm, pushed}, worst first], warnings: [text]}. Good means at least 98 % on target, no point farther than end_to_end_mm from the line, no pushed blade and no cut into kept material. A length that is not a number (nothing of a path was cut) is null. The reply also holds plotter_id (the plotter preset it was planned with), machine_id and machine (the id and the name of the machine it is for, null for a simulator), the same ones job.send uses without a machine_id, and start_at_origin (see job.set_start_at_origin; null on a mat). On a roll start_at_origin says how far the job was moved to the corner where the cut starts (moved_by_mm); positions in this reply are on the roll, after the move.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompareParams {}

fn run_compare(s: &mut Session, _: CompareParams, _: Origin) -> Result<Value, CommandError> {
    let runs = crate::simulate::compare(s)?;
    let name = |r: Option<&crate::simulate::SimRun>| {
        r.map_or(Value::Null, |r| {
            json!(crate::simulate::strategy_name(r.strategy))
        })
    };
    let mut value = json!({
            "strategies": runs.iter().map(|r| r.compare_json()).collect::<Vec<_>>(),
            "best_quality": name(crate::simulate::best_quality(&runs)),
            "fastest": name(crate::simulate::fastest(&runs)),
    });
    if let Some(r) = runs.first() {
        s.name_place(&mut value, &r.key.goes);
    }
    Ok(super::landed(s, value))
}

command!(
    JobCompareStrategies,
    id: "job.compare_strategies",
    title: "Compare cut strategies",
    mutates: false,
    params: CompareParams,
    run: run_compare,
    description: "Simulates the job of the active document with each cut strategy (quality, fast, outlines_last) like job.simulate and compares them, without changing the document. Returns {doc_id, document_name, strategies: [{strategy, score, grade, max_hausdorff_mm, travel_mm, travel_crossings, segments, lifts, estimate_s}], plotter_id, machine_id and machine (what it was planned for, as in job.preview), best_quality (the best grade, then the smallest max_hausdorff_mm, then the highest score; null in firmware mode, where nothing is simulated and score, grade, max_hausdorff_mm and travel_crossings are null), fastest (the smallest estimate_s)}. Set the one you pick with job.set_strategy.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SendParams {
    /// Job name for the output files. Default: the project file name, else "flatcraft-job". Only letters, digits, '.', '_' and '-' are kept; other characters become '_'.
    pub name: Option<String>,
    /// The machine to send to (an id from machines.list). Default: the machine the person picked for the document in the window, which the Send button names, else the one of its plotter preset that was used last.
    pub machine_id: Option<String>,
    /// Object or group ids: send only these once (Send selected only), with the outlines and originals linked to them. Skip stays as it is on every object. An empty list means the current selection. Default: the whole job.
    pub ids: Option<Vec<u64>>,
}

/// The objects of a one-off send, from `ids`.
pub(crate) fn only_of(ids: Option<Vec<u64>>) -> Option<BTreeSet<ObjectId>> {
    ids.map(|ids| ids.into_iter().map(ObjectId).collect())
}

/// The refusal of a one-off send of the selection when nothing is
/// selected: the words of the window's dimmed Send selected only.
pub const NOTHING_SELECTED: &str =
    "Select what to send in Layout first. Send selected only sends just that.";

/// The objects of a one-off send of the active document from `ids`: an
/// empty list means the current selection, refused with
/// [`NOTHING_SELECTED`] when nothing is selected.
pub(crate) fn only_in(
    s: &Session,
    index: usize,
    ids: Option<Vec<u64>>,
) -> Result<Option<BTreeSet<ObjectId>>, CommandError> {
    match ids {
        Some(ids) if ids.is_empty() => {
            let selection = &s.docs[index].selection;
            if selection.is_empty() {
                return Err(CommandError::Refused(NOTHING_SELECTED.into()));
            }
            Ok(Some(selection.clone()))
        }
        ids => Ok(only_of(ids)),
    }
}

fn run_send(s: &mut Session, p: SendParams, origin: Origin) -> Result<Value, CommandError> {
    let only = only_in(s, s.active, p.ids)?;
    crate::job::send(s, p.name, p.machine_id, only, origin)
}

command!(
    JobSend,
    id: "job.send",
    title: "Send job",
    mutates: false,
    session: true,
    params: SendParams,
    run: run_send,
    description: "Builds the job of the active document (as job.preview) and sends it to a machine: machine_id (see machines.list). Without machine_id the job goes where the Send button in Prepare says: to the machine the person picked for this document in the window. An agent cannot change that pick, and a send with a machine_id does not change it. When nobody picked one, and always without a window, it goes to the machine of the document's plotter preset that was used last, else to the one used last on another preset of the same plotter model. The machine cuts with its own preset. Read the project notes (document.notes or document.state) before a cut. While a step's material is cut from the back (iron-on) and the job has no mirror answer, it is refused with \"Choose how to mirror first.\": answer with job.set_mirror. The job is planned on the document as it is now and queued on the machine (see jobs.list); a change made later never reaches it. File Output and export machines (and the simulator) are waited for: File Output writes <name>.<ext> (the exact bytes), <name>.<ext>.txt (a readable listing) and <name>.bytelog.jsonl into the machine's folder, an export machine one file; a taken name gets -2, -3 and so on. They return {files: [path], bytes_sent, toolpaths, cut_mm, travel_mm, warnings: [text], panel (only there on a cutter whose panel sets the force, like a Jinka: [text], what the person sets on it by hand before the cut, or that no value is known; one line, or one for each step with its name when they differ: tell the person), cut_log_entry (the id of its cut log entry, see job.history) or cut_log_error (the log could not be written; the job was still sent), job_id, state: done, plotter_id}. Every reply of a send to a machine (not the simulator) names machine_id and machine (its name), and plotter_id, the plotter preset the job was planned with: a File Output machine writes the format set on it (its preset), so a document on a built-in File Output preset sent there can plan with another preset than the document's. job.preview names the same one, unless you give another machine_id here. File Output and export machines save into the machine's folder (see machines.list); job.send names only the machine, and FlatCraft never makes that folder at a send. A machine with no usable folder (set to ask on every send, no folder yet, or its folder is gone) still takes the job: it is queued and returns {job_id, state: waiting, check, message: \"Waiting for you: pick a folder\"} until the person picks a folder at the window. jobs.start does not answer that wait; jobs.cancel removes the job. Without a window nobody can pick, so such a send is refused. To avoid the wait, set a folder the person gave you with machines.set_folder before the send (not possible for a machine set to ask on every send: that is the person's choice). Agents may not write into the FlatCraft config directory (checked again when the job writes), and a folder with a '..' after a folder that does not exist is refused. A plotter or the developer's test machine returns at once with {job_id, state (queued, or waiting: then check holds the start check, see jobs.get), warnings (only when there is something to say: that the job lies on an earlier cut the person ticked, or that the place of a ticked one is not known; tell the person before it starts)}: the plotter starts only after the start check is confirmed, by the person at the FlatCraft window, or by an agent with jobs.start while the person turned on 'Allow agents to start jobs'. Without a window an agent's send to such a machine is refused unless that preference is on. A USB plotter is opened only once the start check is confirmed. Without 'Allow agents to start jobs' the person has to confirm it at the window, and an agent cannot do that for them. A job fails when the plotter is not connected (machines.list: connected). While its machine needs a reset (a write to the plotter broke off; machines.list: needs_reset) FlatCraft sends nothing more to it, until the person has switched the plotter off and on and said so in the window; an agent cannot clear that mark. Pause is not offered on a USB plotter yet: jobs.stop is. A model that machines.list shows as not tested may work, but suggest a test cut first. A simulator plotter (simulator:<plotter id>, see profiles.list) writes, cuts and logs nothing: it plans and simulates exactly what the imitated plotter would get, is always allowed and follows the same checks as a real send (material, mat, a job that can be cut); it returns {simulated: true, imitates (the plotter id), toolpaths, cut_mm, travel_mm, warnings: [text], simulation (the report of job.simulate), job_id}. A project of several steps sent to a simulator plotter is played step by step instead: it returns {job_id, state (waiting at the check before the next step, or done), check} like a plotter, every step is planned with its own settings, the check between the steps waits for jobs.start (an agent may play on without 'Allow agents to start jobs', since nothing is cut), and job.simulate with step reports each step. With ids it is a one-off send of just those objects (or the members of those groups; an empty list means the current selection, refused when nothing is selected) and the outlines and originals linked to them, planned as if they were alone on the mat, named <project>-selection; Skip stays as it is on every object, each kept object still follows its own Hidden and Skip, an object outside the cutting area that is not in ids does not stop it, on a roll with Start at the origin on the part moves like the whole job, so later parts fit beside it, and the head goes back to 0,0 after it (when the whole job is too large for the roll the part starts at the origin on its own, and other parts will not line up with it; a part that is too large itself is refused), and the simulator refuses it. A test pattern in such a send that ends done is left out of every later full send (the document then has changes to save, but no undo step) (job.preview warns, and nothing else to cut gives the issue cut_alone) until job.put_back puts it back.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveFileParams {
    /// The full path of the file, like /Users/me/Cuts/fox.plt, in a folder that exists. With several steps it is the start of the names, one file per step.
    pub path: std::path::PathBuf,
    /// The machine the file is for (an id from machines.list). Default: the machine job.send would use.
    pub machine_id: Option<String>,
    /// Object or group ids: save only these, with the outlines and originals linked to them, as job.send does. An empty list means the current selection. Default: the whole job. A test pattern saved this way stays in the job.
    pub ids: Option<Vec<u64>>,
    /// What the job is called when the person runs it again from the journal. It does not change the names of the files. Default: the project file name.
    pub name: Option<String>,
}

/// The click of `job.save_file` for the document at `index`, and the path.
pub(crate) fn save_click(
    s: &Session,
    index: usize,
    p: SaveFileParams,
    origin: Origin,
) -> Result<(crate::jobs::send::Click, std::path::PathBuf), CommandError> {
    crate::save_file::full_path(&p.path)?;
    let only = only_in(s, index, p.ids)?;
    let doc_id = s.docs[index].id();
    let machine = p.machine_id.as_deref();
    let click = crate::jobs::send::click_for_file(s, doc_id, machine, p.name, only, origin)?;
    Ok((click, p.path))
}

fn run_save_file(
    s: &mut Session,
    p: SaveFileParams,
    origin: Origin,
) -> Result<Value, CommandError> {
    use crate::save_file::{Taken, not_a_folder, reply, save_in};
    let (click, path) = save_click(s, s.active, p, origin)?;
    not_a_folder(&path)?;
    let job = click.freeze(None)?.into_job();
    let saved = save_in(s, &job, &path, Taken::Refuse, origin)?;
    Ok(reply(&job, &saved))
}

command!(
    JobSaveFile,
    id: "job.save_file",
    title: "Save job as a file",
    mutates: false,
    session: true,
    params: SaveFileParams,
    run: run_save_file,
    description: "Saves the job of the active document as files with exactly the bytes job.send would send to the plotter, for example for a USB stick that the person puts into a cutter that reads files. Its blade offset, its preset and the mirror are already in them. Nothing is cut, sent or queued: the plotter need not be connected or switched on, and it needs no 'Allow agents to start jobs'. The machine is the one job.send would use, or machine_id (see machines.list). The files are .plt for HPGL and .gpgl for GPGL. path is the full path of the file in a folder that exists; ask the person for the folder. FlatCraft never makes a folder, never writes into its config directory for you, and never replaces a file: when a name is there already, nothing is saved and the refusal names it. A missing ending is added. A job of one step gives one file with the name of path. A job of several steps gives one file per step, because the person changes the sheet or the tool between them: path is then the start of their names, <name>_<number>_<step>_<colour>-<material>_<tool>_<machine>, and all of them are saved or none. What stops job.send because of the job stops this too, in the same words (a job too large, no answer to the mirror question, a mat the plotter does not have). File Output, export machines and the test machine are refused with \"This machine already writes files. Press Send.\": use job.send for them. A simulator is refused with \"The simulator only plays the job.\" The journal gets an entry of the job as a saved file, which is no cut until the person rates it. Afterwards tell the person where the files are, what to load for each one and every text in notes, and tell them to try a small one first: not every plotter reads such a file from a stick. Returns {files: [{path, step_id, step (its name), material, material_colour (\"#RRGGBB\": the colour of the sheet, or of the pen for a pen step, or null), panel (what the person sets by hand on the panel of a cutter that takes no force from FlatCraft, or that no value is known; null on every other machine and for a pen), tool (blade or pen), tool_name (the blade or pen, or null)}] in cut order, machine_id, machine (its name), plotter_id, bytes (of all files), same_sheet: [[number]] (the files that go on the same sheet one after the other, counted from 1), notes: [text] (what to tell the person about these files), warnings: [text] (as in job.preview), entry_id (the id of the journal entry, for journal.note) or null with log_error (why the journal has none; the files are saved all the same), not_stored (null, or why the job cannot be run again from the journal), design_not_kept (null, or why FlatCraft kept no design of this job; it runs again all the same)}.",
);

/// How the cut is mirrored, as agents name it.
#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MirrorParam {
    /// Cut the right way round.
    Off,
    /// Whole layout: every mirrored step flips across one common line, the middle of their combined cut box.
    Layout,
    /// Each group in place: each top-level group, and each object in no group, flips across its own middle.
    EachGroup,
}

impl From<MirrorParam> for flatcraft_core::document::Mirror {
    fn from(p: MirrorParam) -> Self {
        use flatcraft_core::document::Mirror;
        match p {
            MirrorParam::Off => Mirror::Off,
            MirrorParam::Layout => Mirror::Layout,
            MirrorParam::EachGroup => Mirror::EachGroup,
        }
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetMirrorParams {
    /// off, layout or each_group; null means not chosen yet.
    pub mirror: Option<MirrorParam>,
}

/// The job's mirror as agents read it: off, layout, each_group or null.
pub fn mirror_json(m: Option<flatcraft_core::document::Mirror>) -> Value {
    m.map_or(Value::Null, |m| json!(m.key()))
}

fn run_set_mirror(s: &mut Session, p: SetMirrorParams, _: Origin) -> Result<Value, CommandError> {
    let mirror = p.mirror.map(Into::into);
    // An answer given while no step is cut from the back is for a plain
    // job: it applies to every step until a step is cut from the back.
    let plain = crate::mirror::MirrorFacts::from_session(&s.doc().document, s)
        .back
        .is_empty();
    let job = &mut s.doc_mut().document.job;
    job.mirror = mirror;
    job.mirror_for_plain = mirror.is_some() && plain;
    let facts = crate::mirror::MirrorFacts::from_session(&s.doc().document, s);
    Ok(json!({
        "mirror": mirror_json(mirror),
        "steps": facts.mirrored().iter().map(|id| id.0).collect::<Vec<_>>(),
        "asks": facts.asks(),
    }))
}

command!(
    JobSetMirror,
    id: "job.set_mirror",
    title: "Set mirror",
    mutates: true,
    params: SetMirrorParams,
    run: run_set_mirror,
    description: "Sets how the cut of the active document is mirrored left to right, in one undo step: one answer for the whole job, not per step. Use it for material cut from the back, face down on the mat, like iron-on (heat transfer) vinyl: its material has cut_from_back true (see materials.get). mirror: off (cut the right way round), layout (Whole layout: every mirrored step flips across one common vertical line, the middle of the combined cut box of all mirrored steps, so layered iron-on keeps its layers in register and the layout stays on the same part of the mat; the usual choice), each_group (Each group in place: each top-level group, and each object in no group, flips across the middle of its own cut box and keeps its place; for designs on separate scraps), or null (not chosen yet). Which steps it flips: the job's mirror applies to every blade step whose material is cut from the back, and to every step when it is set while no step is cut from the back (a job with no cut-from-back material) and none is now. If a job mixes cut-from-back and plain materials, only the cut-from-back steps are mirrored. The answer remembers whether it was given while a step was cut from the back: such an answer never mirrors a job that has no step cut from the back now (for example after its preset was made plain), while an answer given while no step was cut from the back applies to every step. The answer goes back to null when a change turns a job with no step cut from the back into one with such a step, or the other way round (a step's material or tool, a step added or removed), in the same undo step as that change: a job with nothing cut from the back is then cut the right way round and asks nothing, and one with material cut from the back asks again. A change that keeps a step cut from the back (a second iron-on layer) keeps the answer. A test pattern is never flipped and counts in no box. The document and the Layout canvas stay the right way round: only the cut is flipped, at the last moment (job.preview, job.simulate, job.send, and File Output files). Exports for other cutter apps (the export machines) are written the right way round, and the start check says to turn on Mirror in that app. While a step is cut from the back and the mirror is null, job.send is refused with \"Choose how to mirror first.\": answer it here. Objects mirrored by hand (object.mirror) in a step the cut mirrors come out mirrored twice: the start check and job.troubleshoot say so. Saved with the project. Returns {mirror, steps (the ids of the steps the cut flips), asks (true while the question is open)}.",
);

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PutBackParams {
    /// Test pattern or group ids to put back. Default: every test pattern that is left out.
    pub ids: Option<Vec<u64>>,
}

fn run_put_back(s: &mut Session, p: PutBackParams, _: Origin) -> Result<Value, CommandError> {
    let st = s.doc_mut();
    // A group id stands for its members.
    let only: Option<BTreeSet<ObjectId>> = p.ids.map(|ids| {
        let ids: Vec<ObjectId> = ids.into_iter().map(ObjectId).collect();
        st.document.tree().expand(&ids).into_iter().collect()
    });
    let mut back = Vec::new();
    for o in &mut st.document.objects {
        if o.cut_alone && only.as_ref().is_none_or(|ids| ids.contains(&o.id)) {
            o.cut_alone = false;
            back.push(o.id.0);
        }
    }
    if !back.is_empty() {
        // Not an undo step, but a change to save: like the mark.
        st.touch();
        st.dirty = true;
    }
    Ok(json!({ "put_back": back }))
}

command!(
    JobPutBack,
    id: "job.put_back",
    title: "Put the test back",
    mutates: false,
    session: true,
    params: PutBackParams,
    run: run_put_back,
    description: "Puts test patterns that were cut on their own (a job.send with ids that ended done) back into the job of the active document, so the next full send cuts them too: all of them, or only those in ids (a group id stands for its members; ids of objects that are not left out are skipped). It is not an undo step, but the document has changes to save. Returns {put_back: [ids that were put back]}.",
);

/// Most entries `job.history` returns.
const HISTORY_MAX: usize = 500;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryParams {
    /// Only cuts with this material id.
    pub material_id: Option<String>,
    /// Most entries to return, newest first: 1 to 500 (default 20).
    pub limit: Option<usize>,
}

/// The entry as agents see it: the project file and the output files by
/// name only, never as absolute paths.
pub(crate) fn names_only(e: &crate::cutlog::CutEntry) -> crate::cutlog::CutEntry {
    use crate::cutlog::Target;
    let name = |p: &std::path::Path| -> std::path::PathBuf {
        p.file_name()
            .map(std::path::PathBuf::from)
            .unwrap_or_default()
    };
    let mut e = e.clone();
    e.path = e.path.as_deref().map(name);
    match &mut e.target {
        Target::File { files } | Target::Saved { files } => {
            *files = files.iter().map(|f| name(f)).collect();
        }
        Target::Usb | Target::Test => {}
    }
    // The box and the sheet colour of each step are for the window only.
    // Agents get every other field, so a new one needs its words in the
    // description of `job.history`.
    for st in &mut e.steps {
        st.bounds = None;
        st.material_colour = None;
    }
    // The mark is for the window too.
    e.reached = None;
    e
}

/// The result lines that rate the entry `entry`, as agents see them: the
/// record and its local part without the person's machine id.
fn results_json(records: &[flatcraft_materials::record::OwnRecord], entry: &str) -> Value {
    records
        .iter()
        .filter(|r| r.local.entry.as_deref() == Some(entry))
        .map(|r| {
            let mut v = serde_json::to_value(r).unwrap_or(Value::Null);
            if let Some(local) = v.get_mut("local").and_then(Value::as_object_mut) {
                local.remove("machine_id");
            }
            v
        })
        .collect::<Vec<_>>()
        .into()
}

fn run_history(s: &mut Session, p: HistoryParams, _: Origin) -> Result<Value, CommandError> {
    let limit = p.limit.unwrap_or(20);
    if !(1..=HISTORY_MAX).contains(&limit) {
        return Err(CommandError::InvalidParams(format!(
            "limit must be 1 to {HISTORY_MAX}"
        )));
    }
    let log = crate::cutlog::read(&s.config_dir);
    let matching: Vec<&crate::cutlog::CutEntry> = log
        .entries
        .iter()
        .rev()
        .filter(|e| p.material_id.as_ref().is_none_or(|m| e.material_id == *m))
        .collect();
    let entries: Vec<Value> = matching
        .iter()
        .take(limit)
        .map(|e| {
            let mut v = serde_json::to_value(names_only(e)).unwrap_or(Value::Null);
            v["rating"] = e.rating.as_ref().map_or(Value::Null, |r| {
                json!({
                    "steps": r.steps.iter().map(|(step, result)| json!({
                        "step": step,
                        "result": result,
                    })).collect::<Vec<_>>(),
                    "note": r.note,
                })
            });
            v["results"] = results_json(log.records(), &e.id);
            v
        })
        .collect();
    Ok(json!({
        "total": matching.len(),
        "entries": entries,
        "diagnostics": log.plain_diagnostics,
    }))
}

command!(
    JobHistory,
    id: "job.history",
    title: "Cut history",
    mutates: false,
    params: HistoryParams,
    run: run_history,
    description: "Reads the local cut log: one entry per completed send and per job of a plotter that was saved as a file, newest first, with how it went when the person said so. Use it to find settings that worked for a material. Read-only: only the person rates cuts, in the window. Jobs removed from the journal are left out. journal.list also reads the archives and gives full paths. Paths are file names only (the project file, the output files), never absolute paths. Returns {total (matching entries), entries: [{id, date (RFC 3339 UTC), document, path (project file name), plotter_id, plotter, material_id, material, mat_id, mat, speed, force, passes, strategy, keep_mode (pieces, stencil or both when every cut object has it, else mixed), size: {bytes, toolpaths, cut_mm, travel_mm}, target: {kind: file (with files: output file names), usb, test (the developer test machine, which cut nothing: never a cut of the material) or saved (with files: their names; the job of a plotter was saved as a file, for example for a USB stick, and FlatCraft cut nothing: it is no cut of the material until rating is set)}, machine_id and machine (the machine it ran on), end: {state: done, failed (with reason), stopped or cancelled_at_plotter}, steps: [{name, tool, material_id, material, speed, force, passes, state, blade, blade_depth, cut_intent, ladder (on each run of a force ladder: {start_force, step, count}; that run's force is its square), step_id (the id of the document's step it cut; every run of a force ladder has its step's id), material_type (the type of the material, as the step named it), cut_mm (how much this step cuts), blade_cut_m (on a blade step: metres its blade had cut before the job, when known)}], thumbnail (the file name of the job's picture) (these five only on jobs of the job runner), blade (the blade id), blade_depth, cut_intent (kiss or through) (of the first step, as the job resolved them), blade_cut_m (metres the blade of the first step had cut since it was new, when known; for a pen step that of the blade last in the machine), unsaved_changes (only when true: the design had changes that were not saved when it was sent, so the project file may differ), again_of (only on a job the person ran again: the id of the entry it repeats, whole or only one step of it), designs (only on a job of several designs from the cut list packed together: [{entry (the id on the cut list, missing for one from a job under Recent), name, count (how many pieces of it were in the job)}]; document is then the name of the job), test_cut (only when true: test patterns sent on their own with job.send and ids), language (only when hpgl; missing means gpgl), hpgl_speed (only on an hpgl job that sent one: the VS it sent; for an hpgl job speed and force are the material's values, the VS sent is hpgl_speed, and force is never sent: the cutter's panel sets it), calibration: {kind: offset_series, offsets_mm} (only on a calibration cut of tools.offset_series: it tested blade offsets) or {kind: cross, planned_mm: [x, y]} (only on a cross the person cut to line up a mat; planned_mm is its middle on the mat) (neither says anything about the material's settings or counts as a good cut of the material), rating: {steps: [{step (0-based index in steps), result (too_shallow, worked, too_deep or other)}] (one per rated step; a rated force ladder gives one per rated square, at the run of its force, and none for a skipped square), note} or null (null until the person rated it), results: [{record: {schema, app, product, type, reported_as, machine (the machine model, never the person's machine), mapping, blade, blade_depth, blade_age, cut_intent, date (the month), origin, cut: [{speed, force, passes, result (too_shallow, worked, too_deep or other), through, backing}]}, local: {id, material, entry, step, at, note}}] (the result lines the person's rating wrote, one per blade step; they feed your setting and the suggestion, see materials.get)}], diagnostics: [text] (log lines that could not be read and were skipped, like \"cut-log.jsonl line 3 was skipped (damaged)\")}.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TroubleshootParams {
    /// What went wrong: not_through, tore_or_dragged, pieces_moved or wrong_place_or_size.
    pub symptom: crate::troubleshoot::Symptom,
}

fn run_troubleshoot(
    s: &mut Session,
    p: TroubleshootParams,
    _: Origin,
) -> Result<Value, CommandError> {
    let (doc, doc_id) = (&s.doc().document, s.doc().id());
    // The step the fixes change.
    let active = doc.active_step();
    let step = doc.job.step(active).unwrap_or_else(|| doc.job.primary());
    let input = crate::job::JobInput::of(s)?.about(step.id, &s.resolve_step(doc, step)?);
    let last_good = s.last_good(doc_id);
    let list = crate::troubleshoot::checklist(&input, p.symptom, last_good.as_ref());
    let mut v = serde_json::to_value(list).map_err(|e| CommandError::Failed(e.to_string()))?;
    // What the material database knows: your setting, the suggestion
    // with its range, and where the job's values come from.
    let material = &input.material;
    let goes = s.goes_to(s.doc().id());
    let machine = goes.machine.as_ref();
    // Both are about cutting: a pen step has none.
    let pen = input.job.primary().tool == flatcraft_core::document::Tool::Pen;
    let (setting, suggestion) = if pen {
        (None, None)
    } else {
        crate::materials::setting_and_suggestion(
            s,
            &material.id,
            input.job.primary(),
            &input.plotter,
            machine,
        )
    };
    let source = crate::materials::source_with(input.job.primary(), material);
    if let Some(set) = v.get_mut("settings").and_then(Value::as_object_mut) {
        set.insert(
            "range".into(),
            json!(suggestion.as_ref().map(|x| [x.range.0, x.range.1])),
        );
        set.insert("your_setting".into(), json!(setting));
        set.insert("suggestion".into(), json!(suggestion));
        set.insert("source".into(), json!(source));
    }
    // The force item also offers a force ladder: it finds the force.
    // It is offered only when materials.force_ladder would take it, and
    // never for a pen.
    if pen {
        return Ok(v);
    }
    let ladder = crate::materials::ladder_plotter(s, None);
    if let Some(item) = v["items"]
        .as_array_mut()
        .and_then(|items| items.iter_mut().find(|i| i["check"] == "force"))
    {
        match ladder {
            Ok(_) => {
                if let Some(fixes) = item["fixes"].as_array_mut() {
                    fixes.push(json!({
                        "label": LADDER_FIX,
                        "description": format!("Adds a force ladder for {} in a new step at the end of the job: seven squares around the suggestion, each pressing a little harder. Cut it, rate the squares, and FlatCraft learns where this material cuts. Undo takes it back.", material.name),
                        "command": "materials.force_ladder",
                        "args": { "id": material.id },
                    }));
                }
            }
            Err(e) => {
                if let Some(blocked) = item["blocked"].as_array_mut() {
                    blocked.push(json!({ "label": LADDER_FIX, "reason": reason(e) }));
                }
            }
        }
    }
    Ok(v)
}

/// The text of a refusal, without the kind in front.
fn reason(e: CommandError) -> String {
    match e {
        CommandError::UnknownCommand(t)
        | CommandError::InvalidParams(t)
        | CommandError::NotFound(t)
        | CommandError::Refused(t)
        | CommandError::Failed(t)
        | CommandError::UnitMissing { text: t, .. } => t,
    }
}

/// The label of the force item's force ladder fix.
const LADDER_FIX: &str = "Cut a force ladder";

command!(
    JobTroubleshoot,
    id: "job.troubleshoot",
    title: "It didn't cut right",
    mutates: false,
    params: TroubleshootParams,
    run: run_troubleshoot,
    description: "What to check when a cut went wrong, in order, for the active document: the checklist of the window's \"It didn't cut right...\" helper, so give the person this advice in this order, plus what the material database knows (source, your_setting, suggestion and range in settings) and a force ladder fix on the force item. symptom: not_through (the pieces do not come out), tore_or_dragged (ragged edges, torn corners, material pulled along), pieces_moved (material or pieces shifted or lifted), wrong_place_or_size (wrong spot, wrong size or backwards). It is about the active step; a pen step gets the checks of a pen (pen, and none of blade_depth, blade, passes, material_face, cut_order and test_cut), and not_through means there that the line is faint or has gaps. Its speed, force, passes and cut order fixes name that step. Returns {symptom, title, lead, settings: {step (its id), step_name, tool (blade or pen), material_id, material, plotter_id, plotter, speed, force, passes (what the job cuts with now), material_speed, material_force, material_passes (the material's values for cutting it, never for a pen), speed_range, force_range, passes_range, blade_depth (the blade cap setting it cuts at: the step's own, else the material's; null when not known), source (where the job's speed, force and passes come from: setting (your setting), suggestion, override (set by hand), no_machine (an export: the other app sets them) or no_data), your_setting (the person's own values that worked last time on this machine, or null; always null on a pen step, like suggestion and range), suggestion (FlatCraft's suggestion as materials.list shows it, with its note when the values are from another blade, or null), range ([low, high]: the forces the suggestion says work, or null)}, last_good: {entry, date, plotter_id, plotter, speed, force, passes, note, language (only when hpgl: that cutter got no force and not this speed, only the passes), blade (the name of the blade it was cut with, when it is known: with another blade than that of the step the last_good item has no fix, because the values of one blade do not fit another)} or null (the newest cut with the active step's material on the job's machine that the person rated good in the cut log and that its preset can cut now; null on a pen step), items: [{check, title, message, hint, likely, object_ids, fixes: [{label, description, command, args}], blocked: [{label, reason}]}]}. check is one of notes, last_good, blade_depth, force, passes, speed, blade, pen, mat, material_face, tiny_details, cut_order, mirror, scale, position, test_cut. A fix is one registry command with absolute values: run it with execute {command, params: args}; each is one undo step. Speed, force and passes fixes set the job overrides (job.set_overrides), never the material; cut_order runs job.set_strategy, mirror runs object.mirror with mirrored true or false, the force item of a blade step also offers \"Cut a force ladder\" (materials.force_ladder with the material's id: a new step with a row of squares around the suggestion; blocked, with the reason, whenever materials.force_ladder would refuse it, like on an export plotter or a job with 9 steps), test_cut runs tools.test_patterns with preset peel_test and place free_spot (adds the peel test on a free spot of the mat, selected); then send only that pattern with job.send and its id in ids, which leaves Skip as it is. For wrong_place_or_size on heat transfer vinyl that is not mirrored, mirror comes first. blocked lists fixes that cannot run now, with the reason. The blade depth is set by hand on the blade cap and never sent. Propose a change to the person before you run it; the person decides when a cut starts.",
);
