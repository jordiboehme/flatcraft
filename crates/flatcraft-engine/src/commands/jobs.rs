//! The jobs of the job runner, for agents: the queue and the history,
//! one job with its start check, and the controls.
//!
//! The controls (`jobs.start`, `jobs.pause`, `jobs.stop`, `jobs.cancel`)
//! call the runner, whose listeners may take the session lock: the MCP
//! server and the window run them through `crate::unlocked`, which calls
//! [`control`] off the lock. [`crate::session::Session::execute`] runs
//! them under it.

use serde::Deserialize;
use serde_json::{Value, json};

use super::command;
use crate::jobs::send::{job_json, state_name};
use crate::jobs::{JobId, JobRunner, JobState, JobView};
use crate::session::{CommandError, Origin, Session};

/// Most history rows `jobs.list` returns.
pub const HISTORY_MAX: usize = 100;

/// True for the commands that control a job (see the module docs).
pub fn controls(id: &str) -> bool {
    matches!(
        id,
        "jobs.start" | "jobs.pause" | "jobs.stop" | "jobs.cancel"
    )
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JobParams {
    /// The job's id (job_id of job.send, id in jobs.list).
    pub id: u64,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StartParams {
    /// The job's id (job_id of job.send, id in jobs.list).
    pub id: u64,
    /// The number of the check you read (check.number of jobs.get). The job
    /// starts only while it still waits at that check.
    #[serde(default)]
    pub check: Option<u64>,
}

fn not_found(id: JobId) -> CommandError {
    CommandError::NotFound(format!(
        "There is no job {} in this session. jobs.list names them.",
        id.0
    ))
}

fn view(runner: &JobRunner, id: JobId) -> Result<JobView, CommandError> {
    runner.get(id).ok_or_else(|| not_found(id))
}

/// Whether an agent may start jobs for the control `command`, with the
/// preference read from the file now (fail closed, see
/// [`crate::gate::agent_cuts_now`]). Only an agent's `jobs.start` reads
/// it; the others never ask.
pub fn agent_cuts_now(config_dir: &std::path::Path, origin: Origin, command: &str) -> bool {
    origin == Origin::Agent
        && command == "jobs.start"
        && crate::gate::agent_cuts_now(config_dir).unwrap_or(false)
}

/// Runs the control `command` (see [`controls`]) on the job in `params`
/// and returns the job as `jobs.get` does. `allow_agent_cuts` is the
/// preference as it is now ([`agent_cuts_now`]). `adopted` is the file
/// the person saved the job's design to meanwhile, exactly as clicked
/// ([`adopted_for`]): a start notes it on the job first, as the window's
/// Start does, so its entry names the file and has no unsaved changes.
/// Call it without the session lock, and [`tell_blade`] with it afterwards.
pub fn control(
    runner: &JobRunner,
    command: &str,
    params: Value,
    origin: Origin,
    allow_agent_cuts: bool,
    adopted: Option<std::path::PathBuf>,
) -> Result<Value, CommandError> {
    let (id, number) = if command == "jobs.start" {
        let p: StartParams = super::parse(params)?;
        (p.id, p.check)
    } else {
        let p: JobParams = super::parse(params)?;
        (p.id, None)
    };
    let id = JobId(id);
    let job = view(runner, id)?;
    match command {
        "jobs.start" => {
            // A paused job goes on through its start check: on a knife
            // machine it asks again, since the mat may have been touched.
            if let JobState::Paused { .. } = job.state {
                // The Simulator cuts nothing: an agent may play it on, as
                // the runner lets it past a check.
                let plays = runner.frozen(id).is_some_and(|j| {
                    matches!(
                        j.steps.first().map(|s| &s.payload),
                        Some(crate::jobs::Payload::Simulate(_))
                    )
                });
                if origin == Origin::Agent && !allow_agent_cuts && !plays {
                    return Err(CommandError::Refused(
                        crate::jobs::runner::AGENT_START_REFUSAL.into(),
                    ));
                }
                if number.is_some() {
                    // It waits at no check: that one was answered.
                    return Err(CommandError::Refused(
                        crate::jobs::runner::OTHER_CHECK.into(),
                    ));
                }
                runner.resume(id)?;
                if matches!(view(runner, id)?.state, JobState::Waiting(_)) {
                    runner.start(id, origin, allow_agent_cuts)?;
                }
            } else {
                // The person's save, noted on the person's job (an agent's
                // job never adopts a file): the agent only starts it. A
                // job past its first check keeps its file.
                if let Some(path) = adopted {
                    let _ = runner.note_saved(id, path, Origin::User);
                }
                runner.start_numbered(id, number, origin, allow_agent_cuts)?;
            }
        }
        "jobs.pause" => {
            runner
                .can_pause(id)
                .map_err(|t| CommandError::Refused(t.into()))?;
            runner.pause(id);
        }
        "jobs.stop" => runner.stop(id),
        "jobs.cancel" => runner.cancel(id),
        other => return Err(CommandError::UnknownCommand(other.to_string())),
    }
    Ok(job_json(&view(runner, id)?))
}

/// `job` for an agent, with what is to say about its blade
/// ([`Session::tell_blade`]).
fn told(s: &Session, job: &JobView) -> Value {
    let mut v = job_json(job);
    s.tell_blade(job.id, &mut v);
    v
}

fn run_get(s: &mut Session, p: JobParams, _: Origin) -> Result<Value, CommandError> {
    Ok(told(s, &view(&s.jobs, JobId(p.id))?))
}

command!(
    JobsGet,
    id: "jobs.get",
    title: "Job",
    mutates: false,
    params: JobParams,
    run: run_get,
    description: "One job of this session's job runner, with everything the window shows. Returns {id, name, machine_id, machine (its name), state (preparing, queued, waiting, running, paused, done, failed, stopped, cancelled_at_plotter (someone cancelled the job on the plotter's touchscreen after it had the whole step: the later steps were not sent, and the machine carries an Eject mark, see machines.list) or cancelled), steps: [{name, state (pending, running, done, failed or stopped), estimate_s (the step's estimated time in seconds), mirror (off, layout or each_group: how the run is cut mirrored, see job.set_mirror; on an export machine the file is not flipped and this says how to mirror it in the other app)}], estimate_s (the whole job's, the sum of its steps'; estimates are left out while the job is prepared), files (written so far), and by state: check (waiting: the start check the person sees, see below), step (0-based), progress (0 to 1, the share sent), left_s and phase (running; step and progress while paused; phase is sending: bytes still go out, cutting: the plotter has the whole job and works on it, progress is 1, left_s is an estimate and 0 means it should be done soon, or paused_on_plotter: someone paused it on the touchscreen and it goes on when they resume it there), reason (failed), ended_at and cut_log_entry (a job that ran; see job.history), again_of (only for a job the person ran again: the job.history id of the job it repeats), designs (only on a job of several designs from the cut list packed together: [{entry (the id on the cut list, missing for one from a job under Recent), name, count (how many pieces of it were in the job)}]), warnings (only on such a job, when there are any: [text] to tell the person before the start, like a shape that looks different on this computer)}. A job on a file or export machine with no usable folder waits with check.reason.kind folder and message \"Waiting for you: pick a folder\": the person picks the folder at the window, jobs.start does not answer it, jobs.cancel removes it. check is {number (which check this is; give it to jobs.start as check. A job that asks again, because its machine changed while the check was open, has a new one), reason: {kind: start, next_step, resume, after_failure (with reason: why the job before it on this machine failed) or folder}, job, machine, model, connected, blocked (a USB plotter: why the job cannot start now, as it was when the check opened: it needs a reset, or another FlatCraft window or agent is sending to it; the person deals with it before the start; null when nothing blocks), send_only (a cutter over USB that never answers; FlatCraft cannot see when a step ends, so every step asks whether it is ready), step_index (0-based), step_count, step_name, mat, mat_stays_loaded (the mat is still in from the step before: do not move it), material, material_colour (the colour of the sheet to load, or of the pen for a pen step, #RRGGBB or null; for the first step only this says it, no hand action does), values (the material line with the values and where they come from, like \"Copy paper: speed 10, force 15, 1 pass, blade 2 (suggestion)\"), panel (what the person sets by hand on the panel of a cutter that takes no force from FlatCraft, or that no value is known; null on every other machine, a Skycut and File Output too, and for a pen), source (setting: your setting, the person's own values that worked; suggestion: FlatCraft's suggestion; override: set by hand in the job; no_machine: an export, the other app sets them; no_data), speed, force, passes, tool: {kind: blade (with setting, the number to turn the blade cap to, or null) or pen, and name when the machine has a list of tools: the blade or pen to put in}, hand_actions: [text] (\"Do this now\": what the person does by hand before this step, in order: the step's note, the tool swap, the blade cap or another pen, the material or another colour of it, the mat; against the step before, or for the first step against what the machine held before; a resume check lists only the step's note), machine_changes: [{what: force, speed, passes or strategy, from, to}] (\"FlatCraft changes on its own\": only what differs, nothing for the person to do), note (the step's note), hidden (the step is hidden in the window; it is still cut), info: [text] (lines that ask nothing: first, on a plotter whose blade FlatCraft steers, that nobody said which blade is in the machine, or that the job was made with another offset than the blade has now, so tell the person before the start; then a hidden step that is still cut, a step left out because it has nothing to cut, between the steps of a USB job that the plotter must stay on, objects mirrored by hand in a cut that mirrors them again, and on an export machine that the file is written the right way round), mirror (layout or each_group when the step is cut mirrored, null otherwise; the window's material line then says \"Cut mirrored (whole layout).\" or \"Cut mirrored (each group in place).\"), changed_since: [text] (what changed on this machine since the job this one repeats, empty for every other job; while it has lines jobs.start is refused whatever the preference says, and only the person starts the job, with \"Run it as then\" on its card in Jobs)}. A later step whose pause is off (steps.set pause_before) and that has no hand actions starts by itself after the step before, with no check, except on a send_only machine. Read the check, and tell the person what it says, before you run jobs.start.",
);

fn run_list(s: &mut Session, _: super::NoParams, _: Origin) -> Result<Value, CommandError> {
    let jobs = s.jobs.jobs();
    let queue: Vec<Value> = jobs
        .iter()
        .filter(|j| j.state.is_active())
        .map(|j| told(s, j))
        .collect();
    // The history: the cut log (jobs that ran, also in other sessions),
    // and the jobs of this session that ended without running, which
    // the cut log does not have.
    let mut rows: Vec<(String, Value)> = Vec::new();
    let log = crate::cutlog::read(&s.config_dir);
    for e in log.entries.iter().rev().take(HISTORY_MAX) {
        let mut v = serde_json::to_value(super::job::names_only(e)).unwrap_or(Value::Null);
        if let Some(job) = jobs
            .iter()
            .find(|j| j.cut_log_entry.as_deref() == Some(e.id.as_str()))
        {
            v["job_id"] = json!(job.id);
        }
        rows.push((e.date.clone(), json!({ "kind": "cut_log", "entry": v })));
    }
    for j in jobs
        .iter()
        .filter(|j| !j.state.is_active() && j.cut_log_entry.is_none())
    {
        let mut v = json!({
            "job_id": j.id,
            "name": j.name,
            "machine_id": j.machine,
            "machine": j.machine_name,
            "state": state_name(&j.state),
            "date": j.ended_at,
        });
        if let JobState::Failed(reason) = &j.state {
            v["reason"] = json!(reason);
        }
        rows.push((
            j.ended_at.clone().unwrap_or_default(),
            json!({ "kind": "ended", "job": v }),
        ));
    }
    // Newest first; RFC 3339 UTC times sort as text.
    rows.sort_by(|a, b| b.0.cmp(&a.0));
    let history: Vec<Value> = rows.into_iter().take(HISTORY_MAX).map(|(_, v)| v).collect();
    Ok(json!({
        "queue": queue,
        "history": history,
        "diagnostics": log.plain_diagnostics,
    }))
}

command!(
    JobsList,
    id: "jobs.list",
    title: "Jobs",
    mutates: false,
    params: super::NoParams,
    run: run_list,
    description: "The job queue and the job history. Returns {queue: [job] (the jobs of this session that are preparing, queued, waiting, running or paused, oldest first, each as jobs.get returns it; a running job has its phase: sending (bytes still go out), cutting (the plotter has the whole job and works on it, left_s is an estimate and 0 means it should be done soon) or paused_on_plotter (someone paused it on the touchscreen)), history: [row] (newest first, at most 100: {kind: cut_log, entry} for a job that ran (also one that ended cancelled_at_plotter) or was saved as a file (target kind saved, nothing was cut), entry as in job.history with job_id when it ran in this session, or {kind: ended, job: {job_id, name, machine_id, machine, state (cancelled or failed), reason (failed), date}} for a job of this session that ended before anything was sent), diagnostics: [text] (cut log lines that could not be read)}.",
);

/// For [`control`]: the file the person saved the design of the job in
/// `params` to meanwhile, for a `jobs.start` ([`crate::save_offer::adopted`]);
/// `None` for the other controls. Call it under the session lock.
pub fn adopted_for(s: &Session, command: &str, params: &Value) -> Option<std::path::PathBuf> {
    if command != "jobs.start" {
        return None;
    }
    let id = params.get("id").and_then(Value::as_u64)?;
    crate::save_offer::adopted(s, JobId(id))
}

/// Adds what is to say about the blade to the reply of [`control`].
pub fn tell_blade(s: &Session, reply: &mut Value) {
    if let Some(id) = reply["id"].as_u64() {
        s.tell_blade(JobId(id), reply);
    }
}

fn run_control(
    s: &mut Session,
    command: &str,
    params: Value,
    origin: Origin,
) -> Result<Value, CommandError> {
    let adopted = adopted_for(s, command, &params);
    let mut reply = control(
        &s.jobs,
        command,
        params,
        origin,
        agent_cuts_now(&s.config_dir, origin, command),
        adopted,
    )?;
    tell_blade(s, &mut reply);
    Ok(reply)
}

fn run_start(s: &mut Session, p: StartParams, origin: Origin) -> Result<Value, CommandError> {
    let params = json!({ "id": p.id, "check": p.check });
    run_control(s, "jobs.start", params, origin)
}

fn run_pause(s: &mut Session, p: JobParams, origin: Origin) -> Result<Value, CommandError> {
    run_control(s, "jobs.pause", json!({ "id": p.id }), origin)
}

fn run_stop(s: &mut Session, p: JobParams, origin: Origin) -> Result<Value, CommandError> {
    run_control(s, "jobs.stop", json!({ "id": p.id }), origin)
}

fn run_cancel(s: &mut Session, p: JobParams, origin: Origin) -> Result<Value, CommandError> {
    run_control(s, "jobs.cancel", json!({ "id": p.id }), origin)
}

command!(
    JobsStart,
    id: "jobs.start",
    title: "Start job",
    mutates: false,
    params: StartParams,
    run: run_start,
    description: "Confirms the start check of a waiting job (read it with jobs.get first; a job waiting for a folder is answered only by the person at the window): starts the job, continues it to its next step or, for a paused job, resumes it. A resume is one call: on a plotter it also confirms the check a resume asks for, so read the job with jobs.get and tell the person before you resume. The plotter starts right after. An agent may only while the person turned on 'Allow agents to start jobs'; otherwise it is refused and the person starts it at the FlatCraft window. While the check has lines in changed_since (the machine changed since the job this one repeats) your start is always refused, whatever the preference says: tell the person the lines, and only they can press \"Run it as then\" at the window. Give check the number of the check you read (check.number): when the machine changed meanwhile, another tool in it for example, the job asks again with a new check and a new number, and a start for the old one is refused. A job that asks again never starts without that number. Read the new check then. Returns the job as jobs.get does.",
);

command!(
    JobsPause,
    id: "jobs.pause",
    title: "Pause job",
    mutates: false,
    params: JobParams,
    run: run_pause,
    description: "Pauses a running job at its next safe point. Always allowed, except for a job on a USB plotter: pausing a real plotter waits for its hardware check, so that is refused (stop it with jobs.stop instead). Continue it with jobs.start. Returns the job as jobs.get does.",
);

command!(
    JobsStop,
    id: "jobs.stop",
    title: "Stop job",
    mutates: false,
    params: JobParams,
    run: run_stop,
    description: "Stops a job: a running step stops at its next safe point and the steps not run are dropped; a job that has not started is cancelled. On a USB plotter Stop ends the sending only: the plotter finishes what it already holds, also in the cutting phase, unless someone cancels on its touchscreen. Always allowed. Returns the job as jobs.get does.",
);

command!(
    JobsCancel,
    id: "jobs.cancel",
    title: "Cancel job",
    mutates: false,
    params: JobParams,
    run: run_cancel,
    description: "Removes a job that is preparing, queued or waiting for its first start. A job that waits between steps or to go on after a pause has run already, so it is stopped instead. Always allowed. Returns the job as jobs.get does.",
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_controls_are_controls() {
        for id in ["jobs.start", "jobs.pause", "jobs.stop", "jobs.cancel"] {
            assert!(controls(id), "{id}");
        }
        for id in ["jobs.get", "jobs.list", "job.send"] {
            assert!(!controls(id), "{id}");
        }
    }
}
