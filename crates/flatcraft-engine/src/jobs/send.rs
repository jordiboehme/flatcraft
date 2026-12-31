//! Sending: every send (the window's Send, an agent's `job.send`, an
//! offset series) picks a machine, passes the refusals at the click, is
//! frozen on the document as it was then and queued on the runner.
//!
//! 1. Under the session lock: [`click`] picks the machine and refuses
//!    what may not be sent, and takes a snapshot of the document.
//! 2. Off the lock: [`Click::freeze`] plans the job on the snapshot.
//! 3. Off the lock: [`Ready::send`] queues it. An instant machine (File
//!    Output, an export, the Simulator) is waited for and answers with
//!    what it wrote; a knife machine (a plotter, the test machine)
//!    answers at once with the job id and its state.
//! 4. Under the lock again: [`Sent::land`] keeps the job as the
//!    document's last sent one.
//!
//! Runner calls never happen under the session lock in the window or the
//! MCP server (`crate::unlocked`): a runner listener may take that lock.
//! Two ways queue under it, so what they checked last is still true, and tell
//! the listeners once it is free: `Ready::send_after` a planned job, and
//! `Click::queue_preparing_after` one that is still to be planned.
//! [`Session::execute`] runs all four steps under it, for tests and
//! callers without listeners that lock the session.

use std::collections::BTreeSet;
use std::convert::Infallible;
use std::path::Path;
use std::sync::Arc;

use flatcraft_core::document::ObjectId;
use flatcraft_device::{PlotterProfile, TransportSpec};
use kurbo::Point;
use serde_json::{Value, json};

use super::runner::JobRunner;
use super::state::{DesignSlot, FrozenJob, JobId, JobState, JobView, Joined, Payload};
use crate::cutlog::Calibration;
use crate::gate::{self, GateDecision};
use crate::job::{self, JobResult};
use crate::machines::{self, Machine, MachineId, MachineKind, SaveTo};
use crate::session::{CommandError, Origin, Session, UnlockedHook};
use crate::unlocked::Planned;

/// Failure of an instant job that was stopped or cancelled before it
/// ended.
pub const NOT_FINISHED: &str = "The job was stopped before it finished.";

/// Refusal of a USB send on a mat the plotter does not list: the job would
/// be planned on another mat, whose grid origin differs.
pub const FALLBACK_MAT: &str =
    "This plotter does not have the mat of this project. Pick a mat on the Job card first.";

/// Refusal of a send to a machine id nobody has.
pub(crate) fn unknown_machine(id: &str) -> CommandError {
    CommandError::NotFound(format!(
        "There is no machine with the id '{id}'. machines.list names them."
    ))
}

/// Refusal of a send on a plotter preset no machine uses.
fn no_machine(profile: &PlotterProfile) -> CommandError {
    CommandError::Refused(format!(
        "No machine uses the plotter preset '{}'. Add a machine for it in Machines, or send to another machine.",
        profile.name
    ))
}

/// The machine a send goes to, with the profile it plans with.
///
/// - `machine_id` given: that machine (a test machine only while the
///   developer preference is on), with its own profile.
/// - else where the design goes ([`Session::destination`]): the machine the
///   person picked for it in the window while that fits, else the one of
///   its plotter preset that was used last, else the one used last on
///   another preset of the same plotter model, with the machine's own
///   profile (the document's preset stays as it is). A Simulator preset
///   is no machine: the job runs on a machine of its own that is never
///   saved. A file preset without a machine of its own runs on the File
///   Output machine, with its folder: a shipped File Output preset with
///   the machine's preset (its Format decides), a preset derived from
///   File Output with its own profile.
///   Any other preset without a machine has none (`None`).
fn pick(
    s: &Session,
    doc_id: u64,
    machine_id: Option<&str>,
) -> Result<(Option<Machine>, PlotterProfile), CommandError> {
    if let Some(id) = machine_id {
        let m = s
            .machines
            .get(&MachineId(id.to_string()))
            .ok_or_else(|| unknown_machine(id))?;
        let profile = s.plotter_on(&m.profile_id, Some(m))?;
        if machines::kind(&profile) == MachineKind::Test && !s.prefs.developer {
            return Err(unknown_machine(id));
        }
        return Ok((Some(m.clone()), profile));
    }
    let to = s.destination(doc_id)?;
    if to.plotter.transport == TransportSpec::Simulator {
        let played = s.values_machine(doc_id).and_then(|id| s.machines.get(&id));
        let mut machine = simulator_machine(&to.plotter);
        machine.zero = played.map(|m| m.zero.clone()).unwrap_or_default();
        return Ok((Some(machine), to.plotter));
    }
    // The File Output machine that writes a design with a preset of its own
    // plans with that one.
    let machine = to.machine.map(|mut m| {
        m.profile_id.clone_from(&to.plotter.id);
        m
    });
    Ok((machine, to.plotter))
}

/// The preset a job of a document on the preset `plotter_id` plans
/// with on `machine`, the document's machine or one picked for it: the
/// machine's own preset while it is one of that plotter model, or while
/// the document is on a shipped File Output preset and the machine is a
/// File Output machine, whose Format decides
/// ([`machines::plans_with_machine`]); else the document's preset (the
/// File Output machine that saves for a derived file preset, a
/// simulator, no machine). [`pick`] plans with it, and the window shows what a job
/// will do with it, so the two cannot drift.
pub fn plan_profile_id<'a>(
    profiles: &flatcraft_device::store::ProfileStore,
    machine: Option<&'a Machine>,
    plotter_id: &'a str,
) -> &'a str {
    machine
        .filter(|m| machines::plans_with_machine(profiles, &m.profile_id, plotter_id))
        .map_or(plotter_id, |m| m.profile_id.as_str())
}

/// The machine a Simulator preset plays on: never saved, never asks. The
/// caller gives it the zero of the machine whose cut it plays.
fn simulator_machine(profile: &PlotterProfile) -> Machine {
    Machine {
        id: MachineId(profile.id.clone()),
        name: profile.name.clone(),
        profile_id: profile.id.clone(),
        save_to: None,
        remembered: Default::default(),
        job_files: None,
        blade: None,
        new_blade_at: None,
        tools: Vec::new(),
        pen_in: None,
        serial: None,
        needs_reset: false,
        eject: None,
        zero: Default::default(),
    }
}

/// True if a job on `profile` is waited for: nothing moves a knife.
fn instant(profile: &PlotterProfile) -> bool {
    !machines::kind(profile).moves_a_knife()
}

/// A save folder that is not there (an unplugged drive, a removed or
/// renamed folder). A send never makes it on its own.
pub fn folder_missing(dir: &Path) -> String {
    format!(
        "The save folder {} is not there, so nothing was written. Plug in its drive, or pick another folder in Machines.",
        dir.display()
    )
}

/// Without a window: a send to an "Always ask" machine.
pub fn headless_asks(machine: &str) -> String {
    format!(
        "The machine '{machine}' asks where to save each file, and there is no FlatCraft window to ask in. Send from the window, or pick another machine."
    )
}

/// Without a window: a send to a machine with no folder yet, or whose
/// folder is gone.
pub fn headless_no_folder(machine: &str) -> String {
    format!(
        "The machine '{machine}' has no folder to save into, and there is no FlatCraft window to pick one. Set a folder the person gave you with machines.set_folder, then send again."
    )
}

/// Checks the folder of a file machine's send at the click. With a
/// window, a machine with no folder to save into (it asks at every send,
/// has no folder yet, or its folder is gone) is not refused: its job
/// waits for the person to pick one (`CheckReason::Folder`). Without a
/// window nobody could pick, so the send is refused. FlatCraft never makes the folder at
/// a send. An agent's folder is never inside the config dir (checked
/// again at the write).
fn file_folder(s: &Session, machine: &Machine, origin: Origin) -> Result<(), CommandError> {
    if let SaveTo::Remember(Some(p)) = &machine.saving()
        && !p.is_absolute()
    {
        return Err(CommandError::Refused(format!(
            "The save folder of the machine '{}' is not an absolute path. Set a full path, like /Users/me/Cuts or C:\\Cuts.",
            p.display()
        )));
    }
    if !s.has_ui && machines::needs_a_pick(machine) {
        return Err(CommandError::Refused(if machine.saving() == SaveTo::Ask {
            headless_asks(&machine.name)
        } else {
            headless_no_folder(&machine.name)
        }));
    }
    // Also a folder that is gone: an agent's job never waits to write
    // into the config dir, or into a folder that cannot be resolved.
    if origin == Origin::Agent
        && let SaveTo::Remember(Some(folder)) = &machine.saving()
    {
        job::agent_folder(folder, &s.config_dir).map_err(CommandError::Refused)?;
    }
    Ok(())
}

/// What may not be sent, at the click, in this order: the gate (an
/// agent's knife job without the person, with the preference read from
/// the file now), a preset without a machine, a USB plotter that does not
/// have the document's mat ([`FALLBACK_MAT`]), and where a file machine
/// saves ([`file_folder`]). Whether the plotter is connected and needs a
/// reset is asked when the job runs, after its start check. Returns the
/// machine.
pub(super) fn refusals(
    s: &Session,
    machine: Option<Machine>,
    profile: &PlotterProfile,
    media_id: &str,
    origin: Origin,
) -> Result<Machine, CommandError> {
    if let GateDecision::Refuse(reason) =
        gate::check_send_now(origin, &profile.transport, &s.config_dir, s.has_ui)
    {
        return Err(CommandError::Refused(reason));
    }
    let machine = on_a_mat_of(machine, profile, media_id)?;
    match &profile.transport {
        TransportSpec::Usb { .. } | TransportSpec::Simulator | TransportSpec::Test => Ok(machine),
        TransportSpec::File { .. } => {
            file_folder(s, &machine, origin)?;
            Ok(machine)
        }
    }
}

/// The part of [`refusals`] that is about the job, not about cutting now: a
/// preset without a machine, and a mat the plotter does not have.
fn on_a_mat_of(
    machine: Option<Machine>,
    profile: &PlotterProfile,
    media_id: &str,
) -> Result<Machine, CommandError> {
    let machine = machine.ok_or_else(|| no_machine(profile))?;
    // Another mat has another grid origin: the knife would cut elsewhere
    // than the person placed the design.
    if matches!(profile.transport, TransportSpec::Usb { .. })
        && profile
            .media_or_first(media_id)
            .is_none_or(|(_, fell_back)| fell_back)
    {
        return Err(CommandError::Refused(FALLBACK_MAT.into()));
    }
    Ok(machine)
}

/// A send that passed the click: the machine, and a snapshot of the
/// document to plan on.
pub struct Click {
    doc_id: u64,
    machine: Machine,
    profile: PlotterProfile,
    name: Option<String>,
    /// The objects of a one-off send (Send selected only); `None` for the
    /// whole job.
    only: Option<BTreeSet<ObjectId>>,
    /// The knife a one-off send was narrowed with at the click.
    knife: Option<crate::cutgeom::Knife>,
    origin: Origin,
    /// What a joined job has from its sheet ([`Click::of_designs`]).
    joined: Joined,
    /// The middle of the cross this job cuts ([`Click::of_assistant`]).
    cross: Option<Point>,
    runner: Arc<JobRunner>,
    snapshot: Session,
}

/// Step 1 of a send of the open document `doc_id`, under the session
/// lock: the machine ([`pick`]) and the refusals at the click, then a
/// snapshot of the document as it is now. `name` names the job (else the
/// project file does). With `only` it is a one-off send of those objects
/// ([`job::restrict`], whose refusals come at the click too), which the
/// Simulator refuses ([`crate::unlocked::SIMULATOR_WHOLE`]).
pub fn click(
    s: &Session,
    doc_id: u64,
    machine_id: Option<&str>,
    name: Option<String>,
    only: Option<BTreeSet<ObjectId>>,
    origin: Origin,
) -> Result<Click, CommandError> {
    click_to(s, doc_id, machine_id, name, only, origin, false)
}

/// [`click`] for a job that is saved as a file ([`crate::save_file`]): with
/// all refusals because of the job, but without the gate for agents' cuts,
/// since nothing moves. A machine that writes files itself and the simulator
/// are refused ([`crate::save_file::can_save`]).
pub fn click_for_file(
    s: &Session,
    doc_id: u64,
    machine_id: Option<&str>,
    name: Option<String>,
    only: Option<BTreeSet<ObjectId>>,
    origin: Origin,
) -> Result<Click, CommandError> {
    click_to(s, doc_id, machine_id, name, only, origin, true)
}

fn click_to(
    s: &Session,
    doc_id: u64,
    machine_id: Option<&str>,
    name: Option<String>,
    only: Option<BTreeSet<ObjectId>>,
    origin: Origin,
    for_file: bool,
) -> Result<Click, CommandError> {
    let index = s.doc_index(doc_id)?;
    let (machine, profile) = pick(s, doc_id, machine_id)?;
    if for_file {
        crate::save_file::can_save(&profile).map_err(|why| CommandError::Refused(why.into()))?;
    }
    if only.is_some() && profile.transport == TransportSpec::Simulator {
        return Err(CommandError::Refused(
            crate::unlocked::SIMULATOR_WHOLE.into(),
        ));
    }
    let media_id = s.docs[index].document.job.media_id.clone();
    let machine = match for_file {
        true => on_a_mat_of(machine, &profile, &media_id)?,
        false => refusals(s, machine, &profile, &media_id, origin)?,
    };
    // A one-off send is checked on what it cuts, with the knife of the
    // preset the machine cuts with (as freeze plans it), which may be a
    // copy of the document's preset.
    let knife = only
        .as_ref()
        .map(|_| crate::commands::knife_of_plotter(&profile));
    let narrowed = match (&only, knife) {
        (Some(ids), Some(knife)) => {
            let seed = s.docs[index].cached_cut_geometry();
            let mut doc = s.docs[index].document.clone();
            job::restrict(&mut doc, ids, knife, seed)?;
            refuse_too_large_part(s, index, &doc, &profile, Some(&machine.id), knife)?;
            Some(doc)
        }
        _ => None,
    };
    // Material cut from the back waits for the job's mirror answer; test
    // patterns alone never flip, so a test cut on its own never waits.
    let doc = narrowed.as_ref().unwrap_or(&s.docs[index].document);
    if crate::mirror::MirrorFacts::from_session(doc, s).asks() {
        return Err(CommandError::Refused(crate::mirror::CHOOSE_FIRST.into()));
    }
    Ok(Click {
        doc_id,
        machine,
        profile,
        name: name.map(|n| job::display_name(&n)),
        only,
        knife,
        origin,
        joined: Joined::default(),
        cross: None,
        runner: Arc::clone(&s.jobs),
        snapshot: super::snapshot_of(s, doc_id)?,
    })
}

/// Refuses a one-off send of `part` that is larger than the roll on its own,
/// at the click. The size of the whole document does not matter.
fn refuse_too_large_part(
    s: &Session,
    index: usize,
    part: &flatcraft_core::document::Document,
    profile: &PlotterProfile,
    machine: Option<&MachineId>,
    knife: crate::cutgeom::Knife,
) -> Result<(), CommandError> {
    let whole = &s.docs[index].document;
    let gap = s.prefs.roll_start_gap();
    let facts = crate::mirror::MirrorFacts::from_session(whole, s);
    let placing = |doc| s.plotter_of_job(doc, profile, machine);
    let place = crate::start::cut_place(whole, &facts, &placing(whole), knife, gap);
    let (place, _) = crate::start::part_place(place, whole, part, &placing(part), knife, gap);
    match place.too_large {
        Some(t) => Err(CommandError::Refused(t.size.text())),
        None => Ok(()),
    }
}

impl Click {
    /// True if the send goes to the Simulator, which plays the job (see
    /// `job::simulator_prepare`) instead of planning it here.
    pub fn simulates(&self) -> bool {
        self.profile.transport == TransportSpec::Simulator
    }

    pub fn machine(&self) -> &Machine {
        &self.machine
    }

    /// The preset the send plans with ([`plan_profile_id`]).
    pub fn profile(&self) -> &PlotterProfile {
        &self.profile
    }

    /// The knife a one-off send was checked with at the click: the one of
    /// the preset the machine cuts with. `None` for a whole job.
    pub fn one_off_knife(&self) -> Option<crate::cutgeom::Knife> {
        self.knife
    }

    /// The design was saved to `path` as it was at the click: the
    /// snapshot's document has that file and no unsaved changes, so the
    /// job is named after the file and its cut log entry names it.
    pub fn saved_as(&mut self, path: &Path) {
        if let Ok(i) = self.snapshot.doc_index(self.doc_id) {
            let st = &mut self.snapshot.docs[i];
            st.path = Some(path.to_path_buf());
            st.dirty = false;
        }
    }

    /// The job is that of a packed sheet. Its document is not one of the person's, so
    /// the job points to none, and is called by its name everywhere.
    pub(crate) fn of_designs(self, joined: Joined) -> Self {
        Self { joined, ..self }
    }

    /// The job is a cross of the assistant that lines up a mat, with its
    /// middle at `planned` ([`crate::assistant`]). Its document is not one of
    /// the person's, so the job points to none and keeps no design.
    pub(crate) fn of_assistant(self, planned: Point) -> Self {
        Self {
            cross: Some(planned),
            ..self
        }
    }

    /// Step 2, off the lock: the job planned on the snapshot (`planned`,
    /// the plan the Plan panel shows, is used when it still fits).
    pub fn freeze(self, planned: Option<Planned>) -> Result<Ready, CommandError> {
        let mut job = super::freeze(
            &self.snapshot,
            self.doc_id,
            &self.machine,
            planned,
            self.only.as_ref().zip(self.knife),
        )?;
        self.ready(&mut job);
        Ok(Ready {
            runner: self.runner,
            job,
            doc_id: self.doc_id,
        })
    }

    /// Where the job will lie and what it cuts, without the plan. Off the
    /// lock like [`Self::freeze`], but quick. Only for a whole job.
    pub fn draft(&self) -> Result<super::draft::Draft, CommandError> {
        super::draft::draft(&self.snapshot, self.doc_id, &self.machine)
    }

    /// Step 2 for a job built already (an offset series, the job the
    /// Simulator played): exactly `result` is sent.
    pub fn freeze_built(self, result: Arc<JobResult>) -> Result<Ready, CommandError> {
        let mut job = super::freeze::freeze_built(
            &self.snapshot,
            self.doc_id,
            &self.machine,
            result,
            self.name.clone(),
        )?;
        self.ready(&mut job);
        Ok(Ready {
            runner: self.runner,
            job,
            doc_id: self.doc_id,
        })
    }

    /// Steps 2 and 3 for a job that still has to be planned: it is queued
    /// at once as Preparing on its machine, holding its place, and planned
    /// on the snapshot on a thread of its own
    /// ([`JobRunner::submit_preparing`]). [`prepared_reply`] gives the
    /// reply once it is placed.
    pub fn queue_preparing(self) -> JobId {
        let Ok(id) = self.queue_preparing_after(None, || Ok::<_, Infallible>(()));
        id
    }

    /// [`Self::queue_preparing`] with the hook of a test, which runs before
    /// the planning, and unless `check`, asked last of all, refuses: see
    /// [`Ready::send_after`].
    pub(crate) fn queue_preparing_after<T, E>(
        self,
        hook: Option<UnlockedHook>,
        check: impl FnOnce() -> Result<T, E>,
    ) -> Result<JobId, E> {
        let runner = Arc::clone(&self.runner);
        // Named as the frozen job will be, so its row does not change name.
        let name = self.name.clone().unwrap_or_else(|| {
            let stem = self
                .snapshot
                .doc_index(self.doc_id)
                .ok()
                .and_then(|i| self.snapshot.docs[i].path.as_ref())
                .and_then(|p| p.file_stem())
                .map(|n| n.to_string_lossy().into_owned());
            let name = job::display_name(stem.as_deref().unwrap_or(job::DEFAULT_NAME));
            if self.only.is_some() {
                super::freeze::selection_name(&name)
            } else {
                name
            }
        });
        let machine = self.machine.id.clone();
        let (origin, joined) = (self.origin, self.joined.clone());
        // Read from the file before the lock that `check` takes.
        let machine_name = runner.name_of(&machine, &machine.0);
        let checked = check()?;
        let id = runner.queue_preparing(name, machine, machine_name, origin, joined);
        drop(checked);
        runner.plan(
            id,
            Box::new(move || {
                if let Some(hook) = hook {
                    (hook.0)("job.send");
                }
                self.freeze(None).map(|r| r.job)
            }),
        );
        Ok(id)
    }

    fn ready(&self, job: &mut FrozenJob) {
        if let Some(name) = &self.name {
            job.name.clone_from(name);
        }
        job.origin = self.origin;
        if !self.joined.designs.is_empty() {
            job.designs.clone_from(&self.joined.designs);
            job.document.clone_from(&job.name);
            job.at_click = None;
            // A joined job keeps no design.
            job.design = DesignSlot::default();
            let first = &mut job.steps[0].summary.warnings;
            first.splice(0..0, self.joined.warnings.iter().cloned());
        }
        if let Some(planned) = self.cross {
            job.assistant = true;
            job.document.clone_from(&job.name);
            job.at_click = None;
            job.design = DesignSlot::default();
            let planned_mm = [planned.x, planned.y];
            for result in job.steps.iter_mut().filter_map(|s| s.result.as_mut()) {
                Arc::make_mut(result).calibration = Some(Calibration::Cross { planned_mm });
            }
        }
    }
}

/// A frozen job, still to be queued.
pub struct Ready {
    runner: Arc<JobRunner>,
    job: FrozenJob,
    doc_id: u64,
}

/// A job that was queued (or ran), with the reply.
pub struct Sent {
    pub value: Value,
    /// The job the document sent last, once it is queued.
    last: Option<Arc<JobResult>>,
    /// The document it was sent from; `None` for a job run again, which
    /// no open document knows of.
    doc_id: Option<u64>,
    /// The test patterns a one-off send cut ([`FrozenJob::tests_alone`]).
    tests_alone: Vec<ObjectId>,
}

impl Ready {
    /// The job itself, for a caller that queues nothing
    /// ([`crate::save_file`]).
    pub fn into_job(self) -> FrozenJob {
        self.job
    }

    /// Step 3 without waiting: queues the job and returns its id. The
    /// window takes the reply later with [`prepared_reply`], so it never
    /// waits on the runner.
    pub fn submit(self) -> JobId {
        self.runner.submit(self.job)
    }

    /// Step 3, off the session lock: queues the job. An instant machine is
    /// waited for: its reply has the files written, `bytes_sent`, the
    /// numbers and warnings of the job, `cut_log_entry` (or
    /// `cut_log_error`), `job_id` and `state`; a job that fails is the
    /// error. A knife machine answers once the job has its place, with
    /// `job_id`, `state` and, while it waits, `check`. An instant job that
    /// waits for a folder, or is queued behind a job of its machine that
    /// waits for the person, answers at once with `job_id` and `state`
    /// (it would wait for as long as the person takes).
    pub fn send(self) -> Result<Sent, CommandError> {
        self.send_after(|| Ok(()))
    }

    /// [`Self::send`] unless `check`, asked last of all, refuses: then
    /// nothing is queued. What it returns is held until the job is in the
    /// queue, so a lock keeps true what it checked; the listeners of the
    /// runner are told after that.
    pub(crate) fn send_after<T>(
        self,
        check: impl FnOnce() -> Result<T, CommandError>,
    ) -> Result<Sent, CommandError> {
        let Ready {
            runner,
            job,
            doc_id,
        } = self;
        let instant = instant(&job.profile);
        let last = last_of(&job);
        let numbers = numbers(&job);
        let tests = job.tests_alone.clone();
        let plotter_id = job.profile.id.clone();
        // Read from the file before the lock that `check` takes.
        let machine_name = runner.name_for(&job);
        let checked = check()?;
        let id = runner.queue(job, machine_name);
        drop(checked);
        runner.changed();
        let lost = || CommandError::Failed(format!("internal: job {} is gone", id.0));
        let view = if instant {
            runner.wait_settled(id)
        } else {
            runner.wait_placed(id)
        }
        .ok_or_else(lost)?;
        reply(
            instant,
            numbers,
            last,
            tests,
            &view,
            Some(doc_id),
            &plotter_id,
        )
    }
}

/// The job a send keeps as the document's last sent one: the built job
/// of its first step. The Simulator only plays a job: it is never the
/// last sent one.
fn last_of(job: &FrozenJob) -> Option<Arc<JobResult>> {
    job.steps
        .first()
        .filter(|s| !matches!(s.payload, Payload::Simulate(_)))
        .and_then(|s| s.result.clone())
}

/// The reply of a send whose job `view` has found its place (a knife
/// machine) or has settled (an instant machine): see [`Ready::send`].
/// Every reply names `plotter_id`, the preset the job was planned with:
/// it may differ from the document's.
fn reply(
    instant: bool,
    numbers: Value,
    last: Option<Arc<JobResult>>,
    tests_alone: Vec<ObjectId>,
    view: &JobView,
    doc_id: Option<u64>,
    plotter_id: &str,
) -> Result<Sent, CommandError> {
    // A knife job answers once placed; a file job without a folder to
    // save into waits for the person to pick one, and one queued behind
    // such a job answers with its place in the queue.
    if !instant || matches!(view.state, JobState::Waiting(_) | JobState::Queued) {
        let mut value = placed_json(view);
        value["plotter_id"] = json!(plotter_id);
        value["machine_id"] = json!(view.machine);
        value["machine"] = json!(view.machine_name);
        return Ok(Sent {
            value,
            last,
            doc_id,
            tests_alone,
        });
    }
    let mut value = match &view.state {
        JobState::Done => numbers,
        JobState::Failed(reason) => return Err(CommandError::Failed(reason.clone())),
        _ => return Err(CommandError::Failed(NOT_FINISHED.into())),
    };
    // The last sent job says what it wrote.
    let last = last.map(|r| {
        let mut r = Arc::unwrap_or_clone(r);
        r.sent = Some(flatcraft_device::SendReport {
            files: view.files.clone(),
            bytes_sent: value["bytes_sent"].as_u64().unwrap_or(0) as usize,
            // Only an instant (file) machine gets here, and a file
            // transport always ends confirmed.
            end_confirmed: true,
        });
        Arc::new(r)
    });
    value["files"] = json!(view.files);
    value["job_id"] = json!(view.id);
    value["state"] = json!(state_name(&view.state));
    value["plotter_id"] = json!(plotter_id);
    value["machine_id"] = json!(view.machine);
    value["machine"] = json!(view.machine_name);
    if let Some(entry) = &view.cut_log_entry {
        value["cut_log_entry"] = json!(entry);
    }
    if let Some(error) = &view.cut_log_error {
        value["cut_log_error"] = json!(error);
    }
    Ok(Sent {
        value,
        last,
        doc_id,
        tests_alone,
    })
}

/// The reply of a job queued with [`Click::queue_preparing`], once it is
/// as far as [`Ready::send`] waits for: `None` while it is still prepared
/// (or, on an instant machine, still runs). A plan that failed is the
/// error. `doc_id` is the document it was sent from, `None` for a job run
/// again. Never call it while holding the session lock.
pub fn prepared_reply(
    runner: &JobRunner,
    id: JobId,
    doc_id: Option<u64>,
) -> Option<Result<Sent, CommandError>> {
    let Some(view) = runner.get(id) else {
        return Some(Err(CommandError::Failed(format!(
            "internal: job {} is gone",
            id.0
        ))));
    };
    let job = match (&view.state, runner.frozen(id)) {
        (JobState::Preparing, _) => return None,
        (JobState::Failed(reason), None) => {
            return Some(Err(CommandError::Failed(reason.clone())));
        }
        (_, Some(job)) => job,
        (_, None) => return Some(Err(CommandError::Failed(NOT_FINISHED.into()))),
    };
    let instant = instant(&job.profile);
    let waits = matches!(&view.state, JobState::Waiting(_));
    if instant && view.state.is_active() && !waits && !runner.waits_behind_person(id) {
        return None;
    }
    Some(reply(
        instant,
        numbers(&job),
        last_of(&job),
        job.tests_alone.clone(),
        &view,
        doc_id,
        &job.profile.id,
    ))
}

/// The reply of a job that ended later than its first reply (one that was
/// queued behind another job): like the reply of an instant send, with
/// the files written, the numbers, `cut_log_entry` and the job the
/// document sent last, for a knife job too. `None` while the job is not
/// done yet; a failed job is the error. Never call it while holding the
/// session lock.
pub fn finished_reply(
    runner: &JobRunner,
    id: JobId,
    doc_id: Option<u64>,
) -> Option<Result<Sent, CommandError>> {
    let view = runner.get(id)?;
    if view.state.is_active() {
        return None;
    }
    let Some(job) = runner.frozen(id) else {
        return Some(Err(CommandError::Failed(NOT_FINISHED.into())));
    };
    Some(reply(
        true,
        numbers(&job),
        last_of(&job),
        job.tests_alone.clone(),
        &view,
        doc_id,
        &job.profile.id,
    ))
}

impl Sent {
    /// Step 4, under the lock: the job is the document's last sent one
    /// while the document is open. A one-off send that is done marks the
    /// test patterns it cut that are still in the document as cut alone
    /// (`Object::cut_alone`): not an undo step, but a change to save, so a
    /// reopened project keeps the test out of the full send. A job run
    /// again touches no document. Returns the reply.
    pub fn land(mut self, s: &mut Session) -> Value {
        if let Some(id) = self.value["job_id"].as_u64() {
            s.tell_blade(JobId(id), &mut self.value);
        }
        let Some(index) = self.doc_id.and_then(|id| s.doc_index(id).ok()) else {
            return self.value;
        };
        let st = &mut s.docs[index];
        if let Some(last) = self.last {
            st.set_last_sent(last);
        }
        if self.value["state"] == "done" && !self.tests_alone.is_empty() {
            let mut marked = false;
            for o in &mut st.document.objects {
                if !o.cut_alone && self.tests_alone.contains(&o.id) {
                    o.cut_alone = true;
                    marked = true;
                }
            }
            if marked {
                st.touch();
                st.dirty = true;
            }
        }
        self.value
    }
}

/// What a job sends, summed over its steps: `bytes_sent`, `toolpaths`,
/// `cut_mm`, `travel_mm` and `warnings`, and `panel` for a cutter whose panel
/// sets the force.
pub(crate) fn numbers(job: &FrozenJob) -> Value {
    let mut bytes = 0;
    let (mut toolpaths, mut cut_mm, mut travel_mm) = (0, 0.0, 0.0);
    for s in &job.steps {
        bytes += match &s.payload {
            Payload::Commands(c) => c.bytes.len(),
            Payload::Export(b) => b.len(),
            Payload::Simulate(_) => 0,
        };
        toolpaths += s.summary.toolpaths;
        cut_mm += s.summary.cut_mm;
        travel_mm += s.summary.travel_mm;
    }
    let mut v = json!({
        "bytes_sent": bytes,
        "toolpaths": toolpaths,
        "cut_mm": cut_mm,
        "travel_mm": travel_mm,
        "warnings": job.warnings_with(&job.earlier.said),
    });
    let panel = panel_lines(job);
    if !panel.is_empty() {
        v["panel"] = json!(panel);
    }
    v
}

/// What to set on the panel of the cutter for `job`: the one line of all its
/// steps, or one for each step with the step's name in front when they
/// differ.
fn panel_lines(job: &FrozenJob) -> Vec<String> {
    let lines = || (job.steps.iter()).filter_map(|s| Some((s, s.panel.as_deref()?)));
    let Some((_, first)) = lines().next() else {
        return Vec::new();
    };
    if lines().all(|(_, line)| line == first) {
        return vec![first.to_string()];
    }
    lines()
        .map(|(s, line)| format!("{}: {line}", s.step.name))
        .collect()
}

/// The name of a job state: preparing, queued, waiting, running, paused,
/// done, failed, stopped, cancelled_at_plotter or cancelled.
pub fn state_name(state: &JobState) -> &'static str {
    match state {
        JobState::Preparing => "preparing",
        JobState::Queued => "queued",
        JobState::Waiting(_) => "waiting",
        JobState::Running { .. } => "running",
        JobState::Paused { .. } => "paused",
        JobState::Done => "done",
        JobState::Failed(_) => "failed",
        JobState::Stopped => "stopped",
        JobState::CancelledAtPlotter => "cancelled_at_plotter",
        JobState::Cancelled => "cancelled",
    }
}

/// The reply of a knife job that found its place: `job_id`, `state`, and
/// the start check while it waits. A joined job has its `warnings` too:
/// nobody saw its sheet as an open document.
fn placed_json(view: &JobView) -> Value {
    let mut v = json!({ "job_id": view.id, "state": state_name(&view.state) });
    if !view.warnings.is_empty() {
        v["warnings"] = json!(view.warnings);
    }
    if let JobState::Waiting(check) = &view.state {
        v["check"] = serde_json::to_value(check).unwrap_or(Value::Null);
        folder_message(&mut v, check);
    }
    v
}

/// A job that waits for a folder says so.
fn folder_message(v: &mut Value, check: &super::state::Check) {
    if check.reason == super::state::CheckReason::Folder {
        v["message"] = json!(super::state::WAITING_FOR_FOLDER);
    }
}

/// A job as agents see it (`jobs.get`, `jobs.list`): `id`, `name`,
/// `machine_id`, `machine`, `state`, `steps: [{name, state}]`, `files`,
/// and by state: `check` (waiting), `step`, `progress`, `left_s` and
/// `phase` (running: sending, cutting or paused_on_plotter), `step` and
/// `progress` (paused), `reason` (failed); a job that ended has
/// `ended_at` and, when it ran, `cut_log_entry`; one that repeats an
/// earlier job has that one's entry in `again_of`, and one of packed
/// designs has these in `designs` and what to watch out for in `warnings`.
pub fn job_json(view: &JobView) -> Value {
    let mut v = json!({
        "id": view.id,
        "name": view.name,
        "machine_id": view.machine,
        "machine": view.machine_name,
        "state": state_name(&view.state),
        "steps": view
            .steps
            .iter()
            .enumerate()
            .map(|(i, (name, state))| {
                let mut step = json!({ "name": name, "state": state });
                if let Some(e) = view.estimates_s.get(i) {
                    step["estimate_s"] = json!(e);
                }
                if let Some(m) = view.mirrors.get(i) {
                    step["mirror"] = json!(m.map_or("off", |m| m.key()));
                }
                step
            })
            .collect::<Vec<_>>(),
        "files": view.files,
    });
    if !view.estimates_s.is_empty() {
        v["estimate_s"] = json!(view.estimates_s.iter().sum::<f64>());
    }
    match &view.state {
        JobState::Waiting(check) => {
            v["check"] = serde_json::to_value(check).unwrap_or(Value::Null);
            folder_message(&mut v, check);
        }
        JobState::Running {
            step,
            progress,
            left_s,
            phase,
        } => {
            v["step"] = json!(step);
            v["progress"] = json!(progress);
            v["left_s"] = json!(left_s);
            v["phase"] = json!(phase);
        }
        JobState::Paused { step, progress } => {
            v["step"] = json!(step);
            v["progress"] = json!(progress);
        }
        JobState::Failed(reason) => v["reason"] = json!(reason),
        _ => {}
    }
    if let Some(at) = &view.ended_at {
        v["ended_at"] = json!(at);
    }
    if let Some(of) = &view.again_of {
        v["again_of"] = json!(of);
    }
    if !view.designs.is_empty() {
        v["designs"] = json!(view.designs);
    }
    if !view.warnings.is_empty() {
        v["warnings"] = json!(view.warnings);
    }
    if let Some(entry) = &view.cut_log_entry {
        v["cut_log_entry"] = json!(entry);
    }
    v
}
