//! Long commands with the session lock held only to take a snapshot and to
//! store the result (R30), so a window keeps drawing while an agent
//! imports, traces, opens a project, plans or draws a preview.
//!
//! The pattern is the one of `project.save` and `document.check_sources`:
//!
//! 1. Under the lock: the agent activity, the preferences, and a snapshot
//!    of the document the command runs in (the active one, or the one the
//!    window started it for): a twin with the same id and revision (see
//!    `Session::scratch_of`), with copies of the profiles and preferences.
//! 2. Without the lock: the command itself runs on the snapshot, the same
//!    code [`Session::execute`] runs, so the result and the errors are the
//!    same for the same document.
//! 3. Under the lock again: if the document is still open at the same
//!    revision, with the same path and profiles, the result is stored
//!    (`DocState::adopt`): the same undo step, dirty flag, selection, last
//!    job and caches the command left. Otherwise an import, paste, trace,
//!    reload, relink or split by colour is applied to the document as it is now
//!    ([`rebase`]), and any other command runs once more on a new
//!    snapshot; when the document changed again it fails with
//!    [`changed_error`]. A closed document fails with [`closed`].
//!
//! `document.export` makes its bytes on the snapshot and writes the file
//! only after that check, without the lock. `project.open` reads no
//! document, so only its rebuild runs without the lock and the document
//! is placed at store time.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use flatcraft_core::document::{Document, ObjectId};
use flatcraft_core::geometry::CutPath;
use serde_json::Value;

use crate::commands::export::{ExportParams, PreparedExport, prepare_export};
use crate::commands::import::SeenFile;
use crate::commands::project::{LoadNotes, OpenParams, install_open, load_open, load_open_bytes};
use crate::jobs::stored::{self, Unusable};
use crate::jobs::{FrozenJob, JobId, again};
use crate::registry::Command;
use crate::session::{
    CommandError, NOT_IN_JOURNAL, Origin, REMOVED_FROM_JOURNAL, Session, internal_error,
};

mod arrange;

pub use arrange::{ArrangePreview, preview_arrange};

/// What a command that runs off the lock was doing, for the error when
/// the document changed on both tries ([`changed_error`]); `None` for a
/// command that runs under the lock.
///
/// Every command here retries once: nothing built on an older state is
/// stored or written, and the agent's request still holds on the new
/// state, so one more try usually wins.
/// - The imports, the paste of data, retrace, reload, relink and the
///   split by colour change the document: their result on an older state
///   would undo the change made meanwhile. A design that itself changed is
///   not split ([`design_changed`]).
/// - `job.preview` stores the plan as the last job, and an agent decides
///   on a send by its numbers.
/// - `job.simulate` and `job.compare_strategies` store the simulation as
///   the document's last one, and an agent decides on its grade.
/// - `tools.offset_series` places its row away from the document's
///   objects and is planned for the profiles; with `send` it is sent only
///   when both are as they were ([`series`]).
/// - `document.preview` and `document.check`: an agent decides its next
///   step from the picture or the issues, so they must show the document
///   as it is.
/// - `document.export` writes the file only when its bytes are of the
///   document as it is.
/// - `project.open` reads no document; only a change of the profiles (the
///   blade offset of the rebuild) makes it stale.
pub fn stale_policy(id: &str) -> Option<&'static str> {
    Some(match id {
        "object.import" => "the file was imported",
        "object.import_svg" => "the SVG was imported",
        "object.paste_data" => "the paste was made",
        "object.retrace" => "the image was traced",
        "object.reload" => "the files were read again",
        "object.relink" => "the file was read",
        SPLIT => "the design was split",
        "job.preview" => "the job was planned",
        "job.simulate" => "the job was simulated",
        "job.compare_strategies" => "the strategies were compared",
        "tools.offset_series" => "the offset series was planned",
        "document.preview" => "the preview was drawn",
        "document.check" => "the objects were checked",
        "document.export" => "the file was exported",
        "project.open" => "the project was opened",
        _ => return None,
    })
}

/// True if [`execute`] runs `id` off the session lock.
pub fn runs_unlocked(id: &str) -> bool {
    stale_policy(id).is_some()
}

/// True if [`execute`] may run `id` off the session lock: the commands of
/// [`runs_unlocked`], `job.send` (planned and queued off the lock),
/// `job.save_file` (planned and written off the lock) and the
/// job controls `jobs.start`, `jobs.pause`, `jobs.stop` and
/// `jobs.cancel`, which call the job runner, whose listeners may take the
/// session lock, and the debug reports (`debug.report` and
/// `debug.report_inline`), built off the lock, `journal.list`, which
/// reads the whole journal off the lock, `journal.note`, which reads
/// the archives off it, and `object.handwriting` and
/// `object.set_handwriting`, which write off it, and the commands of the
/// cut list, which read, join, plan and write off it, and `earlier.get`,
/// which reads the outlines off it. A caller that does not hold the
/// lock sends these through [`execute`].
pub fn may_run_unlocked(id: &str) -> bool {
    runs_unlocked(id)
        || id == "job.send"
        || id == "job.save_file"
        || crate::commands::jobs::controls(id)
        || crate::commands::debug::is_report(id)
        || crate::commands::journal::reads_off_the_lock(id)
        || crate::commands::handwriting::writes(id)
        || crate::commands::cut_list::is_one(id)
        || id == crate::commands::earlier::GET
}

/// The error of a command whose document changed on both tries.
pub fn changed_error(what: &str) -> CommandError {
    CommandError::Failed(format!(
        "The document changed while {what}, so the result was dropped. Try again."
    ))
}

/// How often a command runs at most when the document changes meanwhile.
const TRIES: usize = 2;

fn lock(session: &Mutex<Session>) -> std::sync::MutexGuard<'_, Session> {
    session.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What must stay the same between the snapshot and the store.
#[derive(Debug, Clone, PartialEq)]
struct Key {
    doc_id: u64,
    revision: u64,
    profiles_revision: u64,
    /// [`Session::materials_revision`]: what the job cuts with.
    materials_revision: u64,
    /// `Preferences::roll_start_gap()` as bits: where a job on a roll
    /// starts.
    roll_gap: u64,
    /// Where the job goes.
    goes: crate::destination::Goes,
    /// A save gives the document a path without changing its revision; a
    /// new link is relative to it.
    path: Option<PathBuf>,
}

impl Key {
    /// The key of the open document at `index`.
    fn of(s: &Session, index: usize) -> Self {
        let st = &s.docs[index];
        Self {
            doc_id: st.id(),
            revision: st.revision(),
            profiles_revision: s.profiles.revision(),
            materials_revision: s.materials_revision(),
            roll_gap: s.prefs.roll_start_gap().to_bits(),
            goes: s.goes_to(st.id()),
            path: st.path.clone(),
        }
    }
}

/// The first step of every command here, under the lock: what
/// [`Session::execute`] does before it runs a command.
pub(crate) fn begin(s: &mut Session, origin: Origin) {
    if origin == Origin::Agent {
        s.mark_agent_activity();
    }
    s.refresh_prefs(std::time::Instant::now());
    s.follow_machines();
    // What it takes from the design is after the moves, not in the middle.
    s.settle_moves();
}

/// Runs the hook of the test, if any, then `step`; a panic in either is
/// the plain internal error of `id`.
pub(crate) fn compute<T>(
    id: &str,
    hook: Option<crate::session::UnlockedHook>,
    step: impl FnOnce() -> Result<T, CommandError>,
) -> Result<T, CommandError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if let Some(h) = &hook {
            (h.0)(id);
        }
        step()
    }))
    .unwrap_or_else(|_| Err(internal_error(id)))
}

/// Runs the registry command `id` like [`Session::execute`], with the
/// slow part off the session lock when [`runs_unlocked`] says so (else
/// simply under the lock).
pub fn execute(
    session: &Mutex<Session>,
    id: &str,
    params: Value,
    origin: Origin,
) -> Result<Value, CommandError> {
    execute_on(session, None, id, params, origin, None)
}

/// [`execute`], and `pace` stops a command that writes by hand
/// (`object.handwriting`, `object.set_handwriting`), also before it starts.
/// Every other command runs to its end.
pub fn execute_stoppable(
    session: &Mutex<Session>,
    id: &str,
    params: Value,
    origin: Origin,
    pace: std::sync::Arc<crate::handwriting::Pace>,
) -> Result<Value, CommandError> {
    execute_on(session, None, id, params, origin, Some(pace))
}

/// What [`execute_in`] says when the document is no longer the active one.
pub const NOT_ACTIVE: &str = "Another document became active, so nothing was changed.";

/// What a send says when its document is no longer the active one.
pub const SEND_NOT_ACTIVE: &str = "Another document became active, so nothing was sent.";

/// The error of a command that must run in the active document when
/// another one is active (a command the window runs under the lock).
pub fn not_active() -> CommandError {
    CommandError::Refused(NOT_ACTIVE.into())
}

/// The error of [`import_side_by_side`] when a file changed since it was
/// looked at.
pub fn files_changed() -> CommandError {
    CommandError::Refused(
        "A file changed before I could import it, so I imported nothing. Import it again.".into(),
    )
}

/// The error of a command whose document was closed (or replaced, as a
/// pristine document is by an open) before its result could be stored.
pub fn closed(id: &str) -> CommandError {
    CommandError::Refused(
        match id {
            "object.import" | "object.import_svg" => {
                "The import was not added: its document was closed."
            }
            "object.paste_data" => "The paste was not added: its document was closed.",
            "object.retrace" => "The trace was not applied: its document was closed.",
            "object.reload" => "The files were not read again: their document was closed.",
            "object.relink" => "The file was not linked: its document was closed.",
            SPLIT => "The design was not split: its document was closed.",
            "document.export" => "The export was not written: its document was closed.",
            _ if crate::commands::handwriting::writes(id) => crate::handwriting::CLOSED,
            _ => "Nothing was changed: the document was closed.",
        }
        .into(),
    )
}

/// [`execute`] in the open document `doc_id`, active or not, and the
/// active document stays as it is (like [`Session::execute_in`]): for a
/// long command ([`runs_unlocked`]) the window started on the document
/// the person saw. A tab switch meanwhile never drops it. Fails with
/// [`closed`] when the document was closed before the result could be
/// stored. Any other command runs only while `doc_id` is active.
pub fn execute_in(
    session: &Mutex<Session>,
    doc_id: u64,
    id: &str,
    params: Value,
    origin: Origin,
) -> Result<Value, CommandError> {
    execute_on(session, Some(doc_id), id, params, origin, None)
}

/// The index of the document a command runs in: `doc` while it is open,
/// else the active one when no document was given.
fn target(s: &Session, doc: Option<u64>, id: &str) -> Result<usize, CommandError> {
    match doc {
        Some(d) => s.doc_index(d).map_err(|_| closed(id)),
        None => Ok(s.active),
    }
}

fn execute_on(
    session: &Mutex<Session>,
    doc: Option<u64>,
    id: &str,
    params: Value,
    origin: Origin,
    pace: Option<std::sync::Arc<crate::handwriting::Pace>>,
) -> Result<Value, CommandError> {
    if let Some(again) = crate::earlier::around::reads(id) {
        crate::earlier::around::catch_up_in(session, doc, again);
    }
    if id == "job.send" {
        return send(session, doc, params, origin, None);
    }
    if id == "job.save_file" {
        return save_file(session, doc, params, origin);
    }
    if crate::commands::jobs::controls(id) {
        let (runner, config_dir, adopted) = {
            let mut s = lock(session);
            begin(&mut s, origin);
            let adopted = crate::commands::jobs::adopted_for(&s, id, &params);
            (
                std::sync::Arc::clone(&s.jobs),
                s.config_dir.clone(),
                adopted,
            )
        };
        // Read from the file, off the lock.
        let allow = crate::commands::jobs::agent_cuts_now(&config_dir, origin, id);
        let mut reply =
            crate::commands::jobs::control(&runner, id, params, origin, allow, adopted)?;
        crate::commands::jobs::tell_blade(&lock(session), &mut reply);
        return Ok(reply);
    }
    if id == "journal.note" {
        // The target and, for a job of this session or one in the cut
        // log, the note under the lock at once. Only for an archived job
        // the lock is let go while the archives are read, then taken again
        // to write.
        let (begun, hook) = {
            let mut s = lock(session);
            begin(&mut s, origin);
            (
                crate::commands::journal::note_begin(&mut s, params, origin)?,
                s.unlocked_hook.clone(),
            )
        };
        let pending = match begun {
            crate::commands::journal::NoteStep::Noted(v) => return Ok(v),
            crate::commands::journal::NoteStep::Pending(pending) => pending,
        };
        let entry = compute(id, hook, || pending.find())?;
        let mut s = lock(session);
        return crate::commands::journal::note_archived(&mut s, &entry, &pending, origin);
    }
    if crate::commands::journal::reads_off_the_lock(id) {
        // The snapshot under the lock; the journal read off it.
        let (input, hook) = {
            let mut s = lock(session);
            begin(&mut s, origin);
            (
                crate::commands::journal::list_input(&s),
                s.unlocked_hook.clone(),
            )
        };
        return compute(id, hook, || crate::commands::journal::list(&input, params));
    }
    if crate::commands::debug::is_report(id) {
        // The schema's ranges, in the words `Session::execute` uses.
        if let Some(schema) = crate::commands::meta::schema_of(id)
            && let Some(why) = crate::commands::meta::out_of_range(&schema, &params)
        {
            return Err(CommandError::InvalidParams(why));
        }
        // The snapshot and the checked target under the lock; the
        // redaction, the USB listing, the zip and the write off it.
        let (prepared, hook) = {
            let mut s = lock(session);
            begin(&mut s, origin);
            (
                crate::commands::debug::prepare(&s, id, params, origin)?,
                s.unlocked_hook.clone(),
            )
        };
        return compute(id, hook, || prepared.finish());
    }
    if crate::commands::cut_list::is_one(id) {
        return crate::commands::cut_list::execute(session, id, params, origin);
    }
    if id == crate::commands::earlier::GET {
        return crate::commands::earlier::execute(session, params, origin);
    }
    if crate::commands::arrange::is_by_shape(id, &params) {
        return by_shape(session, doc, id, params, origin, pace);
    }
    if let Some(ids) = crate::commands::earlier::named_in(id, &params) {
        return around_named(session, doc, id, params, origin, ids);
    }
    if crate::commands::handwriting::writes(id) {
        return by_hand(session, doc, id, params, origin, pace.unwrap_or_default());
    }
    let Some(what) = stale_policy(id) else {
        return locked(session, doc, id, params, origin);
    };
    match id {
        "project.open" => {
            let p: Result<OpenParams, _> = crate::commands::parse(params);
            open(session, origin, what, move || {
                let p = p.as_ref().map_err(Clone::clone)?;
                Ok(Load::File(p.path.clone(), None))
            })
        }
        "document.export" => split(
            session,
            doc,
            id,
            origin,
            what,
            |scratch| {
                let p: ExportParams = crate::commands::parse(params.clone())?;
                prepare_export(scratch, p, origin)
            },
            PreparedExport::write,
        ),
        "tools.offset_series" => series(session, doc, params, origin, what),
        _ if rebases(id) => rebase(session, doc, id, params, origin, what, None),
        _ => split(
            session,
            doc,
            id,
            origin,
            what,
            |scratch| scratch.execute(id, params.clone(), origin),
            Ok,
        ),
    }
}

/// `arrange.auto` by shape: packed off the lock on a snapshot, and stored when
/// the design and the ticks of the earlier cuts are as they were. `pace` stops
/// it, then nothing moves.
fn by_shape(
    session: &Mutex<Session>,
    doc: Option<u64>,
    id: &str,
    params: Value,
    origin: Origin,
    pace: Option<std::sync::Arc<crate::handwriting::Pace>>,
) -> Result<Value, CommandError> {
    let named = match crate::commands::earlier::named_in(id, &params) {
        None => None,
        Some(ids) => {
            let (asked, hook) = {
                let mut s = lock(session);
                begin(&mut s, origin);
                let st = &s.docs[target(&s, doc, id)?];
                let asked = crate::earlier::around::Asked::of_design(&s, st, ids);
                (asked, s.unlocked_hook.clone())
            };
            Some(Arc::new(compute(id, hook, || asked.read())?))
        }
    };
    split(
        session,
        doc,
        id,
        origin,
        "the objects were arranged",
        |scratch| {
            scratch.pace.clone_from(&pace);
            run_known(scratch, id, params.clone(), origin, named.clone())
        },
        Ok,
    )
}

/// `id` in the active document of `s` with the earlier cuts the call names, and
/// how the design lies to them in the answer.
fn run_known(
    s: &mut Session,
    id: &str,
    params: Value,
    origin: Origin,
    named: Option<Arc<crate::earlier::around::Named>>,
) -> Result<Value, CommandError> {
    let mut reply = knowing(s, named.clone(), |s| s.execute(id, params, origin))?;
    if let Some(named) = named {
        reply["around"] = named.answer_in(s, s.doc());
    }
    Ok(reply)
}

/// `id` under the lock, around the earlier cuts `ids` that this call names
/// ([`crate::earlier::around::Named`]). Their outlines are read before, off the
/// lock.
fn around_named(
    session: &Mutex<Session>,
    doc: Option<u64>,
    id: &str,
    params: Value,
    origin: Origin,
    ids: Vec<String>,
) -> Result<Value, CommandError> {
    let (asked, hook) = {
        let mut s = lock(session);
        begin(&mut s, origin);
        let st = &s.docs[target(&s, doc, id)?];
        let asked = crate::earlier::around::Asked::of_design(&s, st, ids);
        (asked, s.unlocked_hook.clone())
    };
    let named = Arc::new(compute(id, hook, || asked.read())?);
    locked_with(session, doc, id, params, origin, Some(named))
}

/// Writes by hand ([`crate::handwriting`]): checked and planned under the
/// lock, written off it, stored under it again in the document it was
/// asked for, unless the words changed meanwhile or `pace` stopped it. The
/// turn is held to the end, so nobody else starts from words that are about
/// to change.
fn by_hand(
    session: &Mutex<Session>,
    doc: Option<u64>,
    id: &str,
    params: Value,
    origin: Origin,
    pace: std::sync::Arc<crate::handwriting::Pace>,
) -> Result<Value, CommandError> {
    use crate::handwriting as hand;
    let ask = crate::commands::handwriting::ask(id, params)?;
    let (job, turn, hook) = {
        let mut s = lock(session);
        begin(&mut s, origin);
        s.refresh_prefs_now();
        let index = target(&s, doc, id)?;
        let doc_id = s.docs[index].id();
        let job = hand::begin(&s, doc_id, ask.of(&s)?)?;
        pace.set_document(doc_id);
        let turn = match job.new_lines().is_empty() {
            true => None,
            false => Some(s.handwriter.take_with(origin, pace)?),
        };
        (job, turn, s.unlocked_hook.clone())
    };
    let still = || {
        let mut s = lock(session);
        // Another window may have removed the hand.
        s.refresh_prefs_now();
        job.still_fits(&s)
    };
    let written = compute(id, hook, || {
        hand::write(&job, turn.as_ref(), &|_, _| (), &still)
    })?;
    let mut s = lock(session);
    s.refresh_prefs_now();
    hand::store(&mut s, job, written, origin)
}

/// `id` under the lock, as [`Session::execute`] runs it: in `doc` only while
/// it is the active document.
fn locked(
    session: &Mutex<Session>,
    doc: Option<u64>,
    id: &str,
    params: Value,
    origin: Origin,
) -> Result<Value, CommandError> {
    locked_with(session, doc, id, params, origin, None)
}

/// [`locked`] with the earlier cuts the call names, and how the design lies to
/// them in the answer.
fn locked_with(
    session: &Mutex<Session>,
    doc: Option<u64>,
    id: &str,
    params: Value,
    origin: Origin,
    named: Option<Arc<crate::earlier::around::Named>>,
) -> Result<Value, CommandError> {
    let mut s = lock(session);
    match doc {
        Some(d) if s.doc_index(d).is_err() => Err(closed(id)),
        // Only the long commands may run in a document that is not
        // active; any other (one that opens, closes or switches
        // documents) would break the active document.
        Some(d) if s.doc().id() != d => {
            debug_assert!(
                false,
                "only long commands run in a document that is not active, not {id}"
            );
            Err(internal_error(id))
        }
        Some(_) | None => run_known(&mut s, id, params, origin, named),
    }
}

/// Runs `run` with the earlier cuts that one call names. They are gone after
/// it, also when it panics: the session goes on, and the next call names its
/// own.
fn knowing<T>(
    s: &mut Session,
    named: Option<Arc<crate::earlier::around::Named>>,
    run: impl FnOnce(&mut Session) -> T,
) -> T {
    struct Call<'a>(&'a mut Session);
    impl Drop for Call<'_> {
        fn drop(&mut self) {
            self.0.earlier_call = None;
        }
    }
    s.earlier_call = named;
    let call = Call(s);
    run(&mut *call.0)
}

/// The refusal of a send whose plotter is no longer the one the person
/// clicked for (see [`send_to_simulator`]).
pub const PLOTTER_CHANGED: &str = "The plotter changed, so nothing was sent.";

/// The refusal of a one-off send (Send selected only, `job.send` with
/// `ids`) to a simulator plotter: it plays only the whole job.
pub const SIMULATOR_WHOLE: &str =
    "The simulator plays the whole job. Pick a machine to send just the selection.";

/// "Run it again" of the window: reads the kept file of the log entry
/// `entry_id`, checks it and queues the job, or only its step `only`
/// (0-based). A refusal queues nothing. Call it off the window's thread
/// and without the session lock. It runs as the person and is no registry
/// command, so no agent reaches it.
pub fn run_again(
    session: &Mutex<Session>,
    entry_id: &str,
    only: Option<usize>,
) -> Result<JobId, CommandError> {
    let refused = |text: &str| CommandError::Refused(text.into());
    let config_dir = lock(session).config_dir.clone();
    let stored = stored::read(&config_dir, entry_id).map_err(|why| {
        refused(match why {
            Unusable::Damaged => again::DAMAGED,
            other => again::unusable(other),
        })
    })?;
    let (today, runner, document, path) = {
        let mut s = lock(session);
        begin(&mut s, Origin::User);
        let log = s.cut_log();
        if log.removed.contains(entry_id) {
            return Err(refused(REMOVED_FROM_JOURNAL));
        }
        let entry = log.get(entry_id).ok_or_else(|| refused(NOT_IN_JOURNAL))?;
        if !again::is_of(&stored, entry) {
            return Err(refused(again::DAMAGED));
        }
        let today = again::today(&s, &stored, Origin::User)?;
        let mut document = entry.document.clone();
        stored::cut_name(&mut document);
        (today, Arc::clone(&s.jobs), document, entry.path.clone())
    };
    // The design it names is the one of the log, not of the file.
    let mut job = FrozenJob {
        document,
        path,
        ..again::rebuild(&stored, today, only)?
    };
    stored::carry_design(&config_dir, entry_id, &mut job);
    Ok(runner.submit(job))
}

/// `job.send` of the document `doc_id` that only ever simulates: the
/// window's "Send to Simulator (...)". When the document's plotter is no
/// longer `plotter_id`, or no longer a simulator, by the time it runs (it
/// waited behind another long command), it is refused with
/// [`PLOTTER_CHANGED`] and nothing is sent, so a click meant for the
/// simulator never becomes a real cut.
pub fn send_to_simulator(
    session: &Mutex<Session>,
    doc_id: u64,
    plotter_id: &str,
    origin: Origin,
) -> Result<Value, CommandError> {
    send(
        session,
        Some(doc_id),
        Value::Object(Default::default()),
        origin,
        Some(plotter_id),
    )
}

/// `job.send`: to a simulator the job is planned and simulated off the
/// lock (`job::simulator_prepare`, `simulate::compute`, then
/// `job::simulator_finish` under the lock again, while the document and
/// the profiles are as they were) and then played on the runner; every
/// other send passes the click under the lock and is planned and queued
/// off it ([`queue_send`]). With `simulator_only` (the plotter id the
/// person sent to) that other send, or a send to another plotter, is
/// refused instead.
fn send(
    session: &Mutex<Session>,
    doc: Option<u64>,
    params: Value,
    origin: Origin,
    simulator_only: Option<&str>,
) -> Result<Value, CommandError> {
    let id = "job.send";
    for _ in 0..TRIES {
        let (input, key, hook) = {
            let mut s = lock(session);
            let index = target(&s, doc, id)?;
            let current = &s.docs[index].document.job.plotter_id;
            if simulator_only.is_some_and(|want| want != current) {
                return Err(CommandError::Refused(PLOTTER_CHANGED.into()));
            }
            let to_machine = params.get("machine_id").is_some_and(|m| !m.is_null());
            let plotter = s
                .profiles
                .plotter(current)
                .ok()
                .filter(|p| p.transport == flatcraft_device::TransportSpec::Simulator)
                .filter(|_| !to_machine);
            // A job of several steps (or with the runs of a force ladder)
            // is played by the runner, step by step with the checks
            // between them.
            let doc = &s.docs[index].document;
            if plotter.is_some()
                && (doc.job.steps.len() > 1 || crate::jobs::freeze::adds_ladder_runs(doc))
            {
                return queue_send(session, s, index, params, origin);
            }
            let Some(plotter) = plotter else {
                if simulator_only.is_some() {
                    return Err(CommandError::Refused(PLOTTER_CHANGED.into()));
                }
                return queue_send(session, s, index, params, origin);
            };
            begin(&mut s, origin);
            let p: crate::commands::job::SendParams = crate::commands::parse(params.clone())?;
            if p.ids.is_some() {
                return Err(CommandError::Refused(SIMULATOR_WHOLE.into()));
            }
            let active = std::mem::replace(&mut s.active, index);
            let prepared = crate::job::simulator_prepare(&s, &plotter, origin);
            s.active = active;
            match prepared? {
                crate::job::SimulatorSend::Ready(run) => {
                    let value = finish_send(&mut s, index, std::sync::Arc::clone(&run), origin)?;
                    return played(s, index, value, &run, origin);
                }
                crate::job::SimulatorSend::Compute(input) => {
                    (input, Key::of(&s, index), s.unlocked_hook.clone())
                }
            }
        };
        let run = compute(id, hook, || crate::simulate::compute(input.without_hook()));
        let mut s = lock(session);
        let Ok(index) = s.doc_index(key.doc_id) else {
            if doc.is_some() {
                return Err(closed(id));
            }
            continue;
        };
        // An agent's command reads the active document: another one
        // active now is a change too.
        if Key::of(&s, index) != key || (doc.is_none() && index != s.active) {
            continue;
        }
        let run = std::sync::Arc::new(run?);
        let value = finish_send(&mut s, index, std::sync::Arc::clone(&run), origin)?;
        return played(s, index, value, &run, origin);
    }
    Err(changed_error("the job was simulated"))
}

/// A send that is not simulated, from the held lock `s` on: the click in
/// the document at `index` (the machine, the refusals, a snapshot), then
/// the job planned and queued off the lock ([`crate::jobs::send`]), and
/// kept as the document's last sent job under the lock again.
fn queue_send(
    session: &Mutex<Session>,
    mut s: std::sync::MutexGuard<'_, Session>,
    index: usize,
    params: Value,
    origin: Origin,
) -> Result<Value, CommandError> {
    begin(&mut s, origin);
    let p: crate::commands::job::SendParams = crate::commands::parse(params)?;
    let doc_id = s.docs[index].id();
    let click = crate::jobs::send::click(
        &s,
        doc_id,
        p.machine_id.as_deref(),
        p.name,
        crate::commands::job::only_in(&s, index, p.ids)?,
        origin,
    )?;
    let hook = s.unlocked_hook.clone();
    drop(s);
    let sent = compute("job.send", hook, || click.freeze(None)?.send())?;
    Ok(sent.land(&mut lock(session)))
}

/// `job.save_file`: the click under the lock (the machine, the refusals, a
/// snapshot), then the job planned and its files written and logged off it.
fn save_file(
    session: &Mutex<Session>,
    doc: Option<u64>,
    params: Value,
    origin: Origin,
) -> Result<Value, CommandError> {
    let id = "job.save_file";
    let (click, path, hook) = {
        let mut s = lock(session);
        let index = target(&s, doc, id)?;
        begin(&mut s, origin);
        let p = crate::commands::parse(params)?;
        let (click, path) = crate::commands::job::save_click(&s, index, p, origin)?;
        (click, path, s.unlocked_hook.clone())
    };
    compute(id, hook, || {
        use crate::save_file::{Taken, not_a_folder, reply, save};
        not_a_folder(&path)?;
        let job = click.freeze(None)?.into_job();
        let saved = save(session, &job, &path, Taken::Refuse, origin)?;
        Ok(reply(&job, &saved))
    })
}

/// The simulator played `run` in the document at `index` (the reply
/// `value` is ready, under the held lock `s`): the job also goes through
/// the runner, off the lock, and the reply gains its `job_id`.
fn played(
    s: std::sync::MutexGuard<'_, Session>,
    index: usize,
    mut value: Value,
    run: &crate::simulate::SimRun,
    origin: Origin,
) -> Result<Value, CommandError> {
    let click = crate::jobs::send::click(&s, s.docs[index].id(), None, None, None, origin)?;
    drop(s);
    let sent = click
        .freeze_built(std::sync::Arc::new(run.job.clone()))?
        .send()?;
    value["job_id"] = sent.value["job_id"].clone();
    Ok(value)
}

/// A job the window shows: the input it was built from and the built job.
pub type Planned = (crate::job::JobInput, std::sync::Arc<crate::job::JobResult>);

/// The window's Send to a machine that is not a simulator (File Output,
/// USB, an export, the test machine): `job.send` of the document
/// `doc_id`, clicked for `plotter_id`, as the person, on the machine
/// picked in the Prepare bar (`machine_id`, see [`window_click`]) or else the
/// document's machine. It never waits on the runner: it returns the id
/// of the queued job, and the window takes the reply later
/// ([`crate::jobs::send::prepared_reply`]).
///
/// `planned`, the job the window planned and showed, is frozen when it
/// is the job of the document as it is now, so a click does not plan
/// again. Otherwise the job is queued at once as Preparing and planned on
/// the runner on a snapshot taken at the click
/// ([`crate::jobs::send::Click::queue_preparing`]).
///
/// Every rule of a send holds: nothing goes when the document is no
/// longer active ([`SEND_NOT_ACTIVE`]) or closed, or the plotter is no
/// longer the clicked one ([`PLOTTER_CHANGED`]); the preferences are read
/// fresh and the refusals of the click come before anything is planned
/// ([`crate::jobs::send::click`]).
pub fn queue_window_send(
    session: &Mutex<Session>,
    doc_id: u64,
    plotter_id: &str,
    machine_id: Option<&str>,
    planned: Option<Planned>,
) -> Result<crate::jobs::JobId, CommandError> {
    let (click, planned) = {
        let mut s = lock(session);
        let click = window_click(&mut s, doc_id, plotter_id, machine_id, None, false)?;
        let planned = still_planned(&s, planned, &click)?;
        (click, planned)
    };
    match planned {
        Some(planned) => Ok(click.freeze(Some(planned))?.submit()),
        None => Ok(click.queue_preparing()),
    }
}

/// "Save as file..." of the window: the click of the document `doc_id` for a
/// file ([`crate::jobs::send::click_for_file`]), with the checks of
/// [`queue_window_send`] on the document and the plotter. Nothing is queued.
/// Also returns the plan the window shows (`planned`) while it is still the
/// document's, for the freeze.
pub fn window_file_click(
    session: &Mutex<Session>,
    doc_id: u64,
    plotter_id: &str,
    machine_id: Option<&str>,
    planned: Option<Planned>,
) -> Result<(crate::jobs::send::Click, Option<Planned>), CommandError> {
    let mut s = lock(session);
    let click = window_click(&mut s, doc_id, plotter_id, machine_id, None, true)?;
    let planned = still_planned(&s, planned, &click)?;
    Ok((click, planned))
}

/// `planned`, while it is the plan of the active document as the cut lies.
/// Never while an outline of an earlier cut on its sheets is not read: that
/// plan could not keep off it, and the click would have to read the file.
fn still_planned(
    s: &Session,
    planned: Option<Planned>,
    click: &crate::jobs::send::Click,
) -> Result<Option<Planned>, CommandError> {
    let to = crate::destination::Destination {
        machine: Some(click.machine().clone()),
        plotter: click.profile().clone(),
    };
    if !crate::earlier::around::is_read(s, s.doc(), to) {
        return Ok(None);
    }
    let doc = &s.doc().document;
    let facts = crate::mirror::MirrorFacts::from_session(doc, s);
    let (placing, gap) = (s.placing_plotter()?, s.prefs.roll_start_gap());
    let now = crate::job::JobInput::unbuilt(s)?.for_cut(doc, &facts, &placing, gap);
    Ok(planned.filter(|(input, _)| *input == now))
}

/// The window's Send selected only: a one-off send of the objects `ids` of
/// the document `doc_id` (see [`crate::job::restrict`]), clicked for
/// `plotter_id`, as the person, on the machine picked in the Prepare bar
/// (`machine_id`) or else the document's machine. Every rule of
/// [`queue_window_send`] holds, and a simulator plotter is refused with
/// [`SIMULATOR_WHOLE`]. It never reuses the Plan panel's plan: the job is
/// always queued as Preparing and planned on the runner, so it never
/// waits for that plan. Returns the id of the queued job; the window
/// takes the reply later ([`crate::jobs::send::prepared_reply`]) and
/// lands it, which marks a test pattern cut this way as cut alone.
pub fn queue_window_send_only(
    session: &Mutex<Session>,
    doc_id: u64,
    plotter_id: &str,
    machine_id: Option<&str>,
    ids: BTreeSet<ObjectId>,
) -> Result<crate::jobs::JobId, CommandError> {
    let click = window_click(
        &mut lock(session),
        doc_id,
        plotter_id,
        machine_id,
        Some(ids),
        false,
    )?;
    Ok(click.queue_preparing())
}

/// The window's Send to a machine that saves its file at once (File
/// Output), with the design saved first to `target`: the click
/// ([`window_click`], every rule of [`queue_window_send`]), the check of
/// the target and the snapshot of the save share one hold of the session
/// lock, so the file holds exactly what the job cuts. The job is queued
/// as Preparing only once the file is written, named after it and logged
/// with it ([`crate::jobs::send::Click::saved_as`]). A refused or failed
/// save queues nothing. Only the window calls it: it is no registry
/// command and runs as the person. `only` makes it a one-off send of
/// those objects. Returns the job's id and the saved file.
pub fn queue_window_send_saving(
    session: &Mutex<Session>,
    doc_id: u64,
    plotter_id: &str,
    machine_id: Option<&str>,
    only: Option<BTreeSet<ObjectId>>,
    target: &crate::save_offer::SaveTarget,
) -> Result<(crate::jobs::JobId, std::path::PathBuf), CommandError> {
    use crate::commands::project::{SaveParams, begin_save, save_with};
    use crate::save_offer::{NO_FILE_YET, SaveTarget, new_file};
    let mut only = Some(only);
    let mut clicked = None;
    save_with(session, &mut |s| {
        let click = window_click(
            s,
            doc_id,
            plotter_id,
            machine_id,
            only.take().expect("runs once"),
            false,
        )?;
        let index = s.doc_index(doc_id).map_err(|_| closed("job.send"))?;
        let (path, reserved) = match target {
            SaveTarget::Over => (
                s.docs[index]
                    .path
                    .clone()
                    .ok_or_else(|| CommandError::Refused(NO_FILE_YET.into()))?,
                None,
            ),
            SaveTarget::NewFile { folder, name } => {
                let reserved = new_file(folder, name)?;
                (reserved.path().to_path_buf(), Some(reserved))
            }
        };
        let params = SaveParams {
            path: Some(path.clone()),
            doc_id: Some(doc_id),
        };
        let mut begun = begin_save(s, params, Origin::User)?;
        begun.reserved = reserved;
        clicked = Some((click, path));
        Ok(begun)
    })?;
    let (mut click, path) = clicked.expect("begun");
    click.saved_as(&path);
    Ok((click.queue_preparing(), path))
}

/// The click of the window's Send under the held lock: the document must
/// still be active and on `plotter_id`. `machine_id` is the machine the
/// person picked in the Prepare bar; it counts only while it is a machine of
/// that plotter model, on that preset or another one of the model, or a
/// File Output machine for a document on a shipped File Output preset
/// ([`crate::machines::plans_with_machine`]); else the document's machine
/// is used. `only` makes
/// it a one-off send of those objects.
fn window_click(
    s: &mut Session,
    doc_id: u64,
    plotter_id: &str,
    machine_id: Option<&str>,
    only: Option<BTreeSet<ObjectId>>,
    for_file: bool,
) -> Result<crate::jobs::send::Click, CommandError> {
    let id = "job.send";
    let origin = Origin::User;
    let index = s.doc_index(doc_id).map_err(|_| closed(id))?;
    if index != s.active {
        return Err(CommandError::Refused(SEND_NOT_ACTIVE.into()));
    }
    if s.docs[index].document.job.plotter_id != plotter_id {
        return Err(CommandError::Refused(PLOTTER_CHANGED.into()));
    }
    begin(s, origin);
    let machine_id = machine_id.filter(|m| {
        s.machines
            .get(&crate::machines::MachineId((*m).to_string()))
            .is_some_and(|m| {
                crate::machines::plans_with_machine(&s.profiles, &m.profile_id, plotter_id)
            })
    });
    let click = match for_file {
        true => crate::jobs::send::click_for_file(s, doc_id, machine_id, None, only, origin)?,
        false => crate::jobs::send::click(s, doc_id, machine_id, None, only, origin)?,
    };
    if click.simulates() {
        return Err(internal_error(id));
    }
    Ok(click)
}

/// The reply of a send to the simulator in the document at `index`, with
/// the bookkeeping of a command ([`Session::run_prepared`]).
fn finish_send(
    s: &mut Session,
    index: usize,
    run: std::sync::Arc<crate::simulate::SimRun>,
    origin: Origin,
) -> Result<Value, CommandError> {
    let finish = FinishSimulatorSend {
        run: Mutex::new(Some(run)),
    };
    let active = std::mem::replace(&mut s.active, index);
    let result = s.run_prepared(&finish, origin);
    s.active = active.min(s.docs.len().saturating_sub(1));
    result
}

/// True for the commands whose slow part depends only on their inputs
/// (files, bytes, settings, the blade offset) and that apply it to the
/// document as it is now: a change of another object meanwhile never
/// loses them (see [`rebase`]).
pub fn rebases(id: &str) -> bool {
    matches!(
        id,
        "object.import"
            | "object.import_svg"
            | "object.paste_data"
            | "object.retrace"
            | "object.reload"
            | "object.relink"
            | SPLIT
    )
}

/// What [`import_side_by_side`] warns of when the check of the objects that
/// landed broke off.
pub const NOT_CHECKED: &str = "I could not check the new objects for problems.";

/// The import of the window's "Which pages do you want?": `object.import`
/// with `files` (its parameter of that name), and with more than one new
/// object also `arrange.side_by_side`, together one undo step. Off the lock,
/// in `doc` or else the active document, as [`execute_in`] and [`execute`]
/// run an import.
///
/// The reply is the one of `object.import` with the report of the new places,
/// and besides:
/// - `pages`: how many of the new objects are pages.
/// - `left_out`: `{path, pages, only_pictures}` of the pages with nothing to
///   cut; they are in `warnings` too.
/// - `own_places`: `[id, dx, dy]` of each object that was moved, what moves
///   it back to the place its file gives it ([`to_own_places`]).
/// - `revision`: the document's revision with it.
///
/// The objects land first and are checked then, once and off the lock. When
/// that breaks off, `warnings` has [`NOT_CHECKED`].
///
/// When a file of `seen` is not the one that was looked at any more, nothing
/// is imported and the error is [`files_changed`].
pub fn import_side_by_side(
    session: &Mutex<Session>,
    doc: Option<u64>,
    files: Value,
    seen: Vec<SeenFile>,
) -> Result<Value, CommandError> {
    let id = "object.import";
    let command = crate::commands::import::ImportSideBySide::new(files, seen)?;
    // They are laid out around the earlier cuts.
    crate::earlier::around::catch_up_in(session, doc, true);
    let what = stale_policy(id).unwrap_or_default();
    let mut reply = rebase(
        session,
        doc,
        id,
        Value::Null,
        Origin::User,
        what,
        Some(&command),
    )?;
    let checked = compute(id, None, || {
        check_landed(session, &mut reply);
        Ok(())
    });
    if checked.is_err()
        && let Some(warnings) = reply["warnings"].as_array_mut()
    {
        // The import is in the document, so it is no error.
        warnings.push(NOT_CHECKED.into());
    }
    Ok(reply)
}

/// Adds the checks of the objects that landed with `reply` to its report.
/// The lock is held only to take the document as it is now and to give the
/// cut geometry back.
fn check_landed(session: &Mutex<Session>, reply: &mut Value) {
    let list = |v: &Value| -> Vec<ObjectId> {
        let ids = v.as_array().into_iter().flatten();
        ids.filter_map(Value::as_u64).map(ObjectId).collect()
    };
    let (ids, doc_id) = (list(&reply["imported"]), reply["doc_id"].as_u64());
    let Some(doc_id) = doc_id.filter(|_| !ids.is_empty()) else {
        return;
    };
    let scratch = {
        let s = lock(session);
        // Closed meanwhile: nobody can look at them.
        let Ok(index) = s.doc_index(doc_id) else {
            return;
        };
        s.scratch_of(index)
    };
    let Ok(mut input) = crate::job::JobInput::unbuilt(&scratch) else {
        return;
    };
    let st = scratch.doc();
    input.earlier = crate::earlier::around::found(&scratch, st);
    if input.plotter.id == st.document.job.plotter_id {
        // The canvas builds the same: one waits for the other.
        input = input.shared((
            doc_id,
            st.revision(),
            scratch.profiles.revision(),
            scratch.materials_revision(),
        ));
    }
    let checks = crate::report::check(&input, Some(&ids));
    lock(session).offer_cut_geometry(doc_id, st.revision(), &input);
    let mut report: crate::report::Report =
        serde_json::from_value(reply["report"].clone()).unwrap_or_default();
    report.extend(checks);
    reply["report"] = report.to_json();
}

/// Moves objects of the open document `doc_id` back by the `own_places` of
/// [`import_side_by_side`], as one undo step. The active document stays.
pub fn to_own_places(
    s: &mut Session,
    doc_id: u64,
    places: &[(u64, f64, f64)],
) -> Result<Value, CommandError> {
    let index = s.doc_index(doc_id)?;
    let active = std::mem::replace(&mut s.active, index);
    let command = crate::commands::import::ToOwnPlaces(places.to_vec());
    let result = s.run_prepared(&command, Origin::User);
    s.active = active.min(s.docs.len().saturating_sub(1));
    result
}

/// The command that splits a design by colour.
const SPLIT: &str = "object.split_by_colour";

/// The error of a split by colour whose design changed or went away while
/// it ran.
pub fn design_changed() -> CommandError {
    CommandError::Refused(
        "The design changed while it was split, so nothing was split. Try again.".into(),
    )
}

/// The objects a split by colour was asked for, as they were then.
struct Design(Vec<(ObjectId, Arc<Vec<CutPath>>)>);

impl Design {
    /// The objects of `params` in the document `st`; the selection of now
    /// is written into `params` when it names none, so a later selection
    /// is never split in its place.
    fn pin(st: &crate::session::DocState, params: &mut Value) -> Self {
        if let Some(p) = params.as_object_mut()
            && p.get("ids")
                .is_none_or(|ids| ids.as_array().is_some_and(Vec::is_empty))
            && !st.selection.is_empty()
        {
            let ids: Vec<u64> = st.selection.iter().map(|i| i.0).collect();
            p.insert("ids".into(), ids.into());
        }
        let ids: Vec<u64> = params["ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .collect();
        // Ids that name nothing are the command's own error.
        let ids = crate::commands::expand_ids(&st.document, &ids).unwrap_or_default();
        Self(
            ids.into_iter()
                .filter_map(|id| Some((id, st.document.get(id)?.geometry.clone())))
                .collect(),
        )
    }

    /// Each of them is still there with the same lines.
    fn is_same_in(&self, doc: &Document) -> bool {
        self.0
            .iter()
            .all(|(id, was)| doc.get(*id).is_some_and(|o| Arc::ptr_eq(&o.geometry, was)))
    }
}

/// The reply `result` of a command of the window whose result was just
/// stored in `st`, with the document's revision there (`"revision"`). The
/// window takes the reply later, when an agent may have changed the document
/// again, and its Undo is for this command alone.
fn stored_at(
    result: Result<Value, CommandError>,
    st: &crate::session::DocState,
    origin: Origin,
) -> Result<Value, CommandError> {
    let mut reply = result?;
    if origin == Origin::User
        && let Some(fields) = reply.as_object_mut()
    {
        fields.insert("revision".into(), st.revision().into());
    }
    Ok(reply)
}

/// A command that runs on a snapshot off the lock with its slow steps
/// recorded (`crate::memo`). If the document is unchanged, that result is
/// stored as it is. Else the command runs again under the lock on the
/// current document with the slow steps replayed, which is cheap: an
/// import lands whatever happened to the other objects. Only when the
/// replay needs a slow step the record did not make (the target object's
/// bytes or settings, or the blade offset changed) is the result dropped
/// and the command tried once more. `prepared` runs instead of the registry
/// command `id`, with its own parameters.
fn rebase(
    session: &Mutex<Session>,
    doc: Option<u64>,
    id: &str,
    params: Value,
    origin: Origin,
    what: &str,
    prepared: Option<&dyn Command>,
) -> Result<Value, CommandError> {
    let go = |s: &mut Session, params: Value| match prepared {
        Some(command) => s.run_prepared(command, origin),
        None => s.execute(id, params, origin),
    };
    // The document it runs in is pinned at the first snapshot, also for
    // an agent: a tab switch meanwhile never moves it to another one.
    let mut doc = doc;
    let mut params = params;
    let mut design: Option<Design> = None;
    for _ in 0..TRIES {
        let (mut scratch, key, base, hook) = {
            let mut s = lock(session);
            begin(&mut s, origin);
            let index = target(&s, doc, id)?;
            doc = Some(s.docs[index].id());
            if id == SPLIT && design.is_none() {
                design = Some(Design::pin(&s.docs[index], &mut params));
            }
            (
                s.scratch_of(index),
                Key::of(&s, index),
                s.docs[index].twin_base(),
                s.unlocked_hook.clone(),
            )
        };
        let mut memo = None;
        let result = compute(id, hook, || {
            let (r, m) = crate::memo::record(|| go(&mut scratch, params.clone()));
            memo = Some(m);
            r
        });
        let mut s = lock(session);
        let twin = scratch
            .docs
            .pop()
            .expect("a scratch session has one document");
        let Ok(index) = s.doc_index(key.doc_id) else {
            return Err(closed(id));
        };
        if Key::of(&s, index) == key {
            s.docs[index].adopt(&base, twin);
            return stored_at(result, &s.docs[index], origin);
        }
        if let Some(d) = &design
            && !d.is_same_in(&s.docs[index].document)
        {
            return Err(design_changed());
        }
        let Some(memo) = memo else {
            // The snapshot run panicked: its error stands.
            return result;
        };
        // Apply on the document as it is now, with the cut pieces the
        // snapshot run built (its new object's among them) as a seed.
        let mut current = s.scratch_of(index);
        if let Some(g) = twin.cached_cut_geometry() {
            current.docs[0].seed_cut_geometry(&g);
        }
        let current_base = s.docs[index].twin_base();
        let mut missed = false;
        let applied = compute(id, None, || {
            let (r, m) = crate::memo::replay(memo, || go(&mut current, params.clone()));
            missed = m;
            r
        });
        if !missed {
            let twin = current
                .docs
                .pop()
                .expect("a scratch session has one document");
            s.docs[index].adopt(&current_base, twin);
            return stored_at(applied, &s.docs[index], origin);
        }
    }
    Err(changed_error(what))
}

/// [`crate::commands::project::open_bytes`] with the rebuild off the
/// session lock: a sample project the window opens. `what` names it in
/// errors.
pub fn open_bytes(
    session: &Mutex<Session>,
    bytes: std::sync::Arc<[u8]>,
    what: &str,
    origin: Origin,
) -> Result<Value, CommandError> {
    let what_text = what.to_string();
    open(session, origin, "the project was opened", move || {
        Ok(Load::Bytes(bytes.clone(), what_text.clone()))
    })
}

/// Where [`Install`] leaves the id of the document it opened. The reply of
/// `project.open` names only its place among the tabs, which is another
/// design's once a tab closes.
type IdSlot = std::sync::Arc<Mutex<Option<u64>>>;

/// Where [`open_design`] found or put the design of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Landed {
    /// In this document, which was open already. It may not be the active
    /// one.
    Tab(u64),
    /// In this document, just opened.
    Opened(u64),
}

/// How long [`open_design`] waits for the disk to tell the real names of
/// the open tabs' files.
const NAMES_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// The design of the project file `path`: its tab when the file is open,
/// also under another name (a link), the active one first; else the file
/// opens as with `project.open`, and the reply is that command's. A tab
/// that is found stays where it is and the reply is null.
pub fn open_design(
    session: &Mutex<Session>,
    path: &std::path::Path,
    origin: Origin,
) -> Result<(Landed, Value), CommandError> {
    let tabs: Vec<(u64, PathBuf)> = {
        let s = lock(session);
        let active = s.doc().id();
        let mut tabs: Vec<_> = s
            .docs
            .iter()
            .filter_map(|d| Some((d.id(), d.path.clone()?)))
            .collect();
        tabs.sort_by_key(|(id, _)| *id != active);
        tabs
    };
    if let Some(id) = tab_of(path, tabs) {
        return Ok((Landed::Tab(id), Value::Null));
    }
    let slot = IdSlot::default();
    let id = slot.clone();
    let path = path.to_path_buf();
    let out = open(session, origin, "the project was opened", move || {
        Ok(Load::File(path.clone(), Some(id.clone())))
    })?;
    let id = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
    let id = id.ok_or_else(|| internal_error("project.open"))?;
    Ok((Landed::Opened(id), out))
}

/// The first of `tabs` whose file is `path`. Each tab's file is asked for
/// its real name on a thread of its own: one on a drive that does not
/// answer counts as another file and holds nothing.
fn tab_of(path: &std::path::Path, tabs: Vec<(u64, PathBuf)>) -> Option<u64> {
    let absolute = |p: &std::path::Path| std::path::absolute(p).unwrap_or_else(|_| p.into());
    let wanted = absolute(path);
    if let Some((id, _)) = tabs.iter().find(|(_, p)| absolute(p) == wanted) {
        return Some(*id);
    }
    if tabs.is_empty() {
        return None;
    }
    let real = std::fs::canonicalize(path).ok()?;
    let asked: Vec<_> = tabs
        .into_iter()
        .filter_map(|(id, file)| {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::Builder::new()
                .name("flatcraft-real-name".into())
                .spawn(move || tx.send(std::fs::canonicalize(file).ok()))
                .ok()?;
            Some((id, rx))
        })
        .collect();
    let until = std::time::Instant::now() + NAMES_WAIT;
    asked.into_iter().find_map(|(id, rx)| {
        let left = until.saturating_duration_since(std::time::Instant::now());
        let name = rx.recv_timeout(left).ok()??;
        (name == real).then_some(id)
    })
}

/// Opens a recovery copy ([`crate::recovery::found`]) like `project.open`
/// opens a file, with its rebuild off the lock. The document is dirty, its
/// links resolve against the original's folder, and it keeps the
/// original's path, so Save writes there, unless that file is gone,
/// changed after the copy was written, or open in another tab (then it has
/// no path and Save asks where).
///
/// The copy is first claimed for this window: moved into `own`, the
/// window's folder, in one step only one process can win, so two windows
/// never open the same copy (the loser gets `NotFound` and nothing
/// changes). Once the document is open, the moved copy becomes its
/// recovery copy in `own`, so a crash right after the open loses nothing;
/// a failed open puts the copy back. Replies as `project.open` with
/// `"recovered": true`, and `"path"` only when the path was kept.
pub fn open_recovered(
    session: &Mutex<Session>,
    own: &crate::recovery::Instance,
    r: &crate::recovery::Recovered,
) -> Result<Value, CommandError> {
    let name = r.entry.name.clone();
    let cannot = |e: std::io::Error| {
        if e.kind() == std::io::ErrorKind::NotFound {
            // Another window opened or threw it away first.
            CommandError::NotFound(format!("the recovered '{name}'"))
        } else {
            CommandError::Failed(format!("cannot read the recovered '{name}': {e}"))
        }
    };
    let claimed = crate::recovery::claim_copy(r, own).map_err(cannot)?;
    let bytes: std::sync::Arc<[u8]> = match std::fs::read(claimed.archive()) {
        Ok(b) => b.into(),
        Err(e) => {
            claimed.put_back();
            return Err(cannot(e));
        }
    };
    let original = r.entry.original.clone();
    let anchor = crate::commands::sources::project_dir(original.as_deref());
    let written = claimed.written;
    let saved = r.entry.saved_unix_s;
    let slot: RecoveredSlot = Default::default();
    let opened = open(session, Origin::User, "the copy was recovered", {
        let name = name.clone();
        let slot = slot.clone();
        move || {
            Ok(Load::Recovered {
                bytes: bytes.clone(),
                name: name.clone(),
                path: original
                    .clone()
                    .filter(|p| unchanged_since(p, written, saved)),
                anchor: anchor.clone(),
                slot: slot.clone(),
            })
        }
    });
    let taken = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
    match (opened, taken) {
        (Ok(out), Some((doc_id, path))) => {
            let entry = crate::recovery::Entry {
                original: path,
                ..r.entry.clone()
            };
            claimed.adopt(doc_id, &entry);
            Ok(out)
        }
        (Ok(out), None) => {
            // Not reached: an open that worked filled the slot.
            claimed.put_back();
            Ok(out)
        }
        (Err(e), _) => {
            claimed.put_back();
            Err(e)
        }
    }
}

/// Where [`Install`] leaves the id and the path of a recovered document.
type RecoveredSlot = std::sync::Arc<Mutex<Option<(u64, Option<PathBuf>)>>>;

/// True when the file at `path` is there and was not modified after the
/// copy was written: `written`, the copy's own modified time, compared at
/// full precision, else `saved_unix_s` in whole seconds.
fn unchanged_since(
    path: &std::path::Path,
    written: Option<std::time::SystemTime>,
    saved_unix_s: u64,
) -> bool {
    let Ok(modified) = std::fs::metadata(path).and_then(|m| m.modified()) else {
        return false;
    };
    match written {
        Some(w) => modified <= w,
        None => modified
            .duration_since(std::time::UNIX_EPOCH)
            .is_ok_and(|d| d.as_secs() <= saved_unix_s),
    }
}

/// True when `a` and `b` name the same file.
fn same_file(a: &std::path::Path, b: &std::path::Path) -> bool {
    a == b
        || matches!(
            (std::fs::canonicalize(a), std::fs::canonicalize(b)),
            (Ok(x), Ok(y)) if x == y
        )
}

/// The three steps of the module doc: `run` on a snapshot without the
/// lock, the check and the store under it, then `finish` (a file write)
/// without it again, only for a result that was stored.
fn split<T>(
    session: &Mutex<Session>,
    doc: Option<u64>,
    id: &str,
    origin: Origin,
    what: &str,
    run: impl Fn(&mut Session) -> Result<T, CommandError>,
    finish: impl FnOnce(T) -> Result<Value, CommandError>,
) -> Result<Value, CommandError> {
    // What by shape goes around: a tick changes no design.
    let ticks = |s: &Session, index: usize| {
        let asks = id == crate::commands::arrange::AUTO;
        asks.then(|| crate::earlier::around::Around::of(s, &s.docs[index]))
    };
    for _ in 0..TRIES {
        let (mut scratch, key, ticked, base, hook) = {
            let mut s = lock(session);
            begin(&mut s, origin);
            let index = target(&s, doc, id)?;
            (
                s.scratch_of(index),
                Key::of(&s, index),
                ticks(&s, index),
                s.docs[index].twin_base(),
                s.unlocked_hook.clone(),
            )
        };
        let result = compute(id, hook, || run(&mut scratch));
        {
            let mut s = lock(session);
            let Ok(index) = s.doc_index(key.doc_id) else {
                if doc.is_some() {
                    return Err(closed(id));
                }
                continue;
            };
            // An agent's command reads the active document: another one
            // active now is a change too.
            let same = Key::of(&s, index) == key && ticks(&s, index) == ticked;
            let fresh = same && (doc.is_some() || index == s.active);
            if fresh {
                let twin = scratch
                    .docs
                    .pop()
                    .expect("a scratch session has one document");
                s.docs[index].adopt(&base, twin);
            }
            if !fresh {
                continue;
            }
        }
        let done = result?;
        return compute(id, None, || finish(done));
    }
    Err(changed_error(what))
}

/// `tools.offset_series` off the lock (`crate::calibrate`): the snapshot
/// and the checks under the lock, the planning and the simulation of the
/// tiles without it, then the reply and the send under it again, on the
/// real session, so the job is queued on the session's own runner. It runs on a document as it was snapshot; when the
/// document or the profiles changed meanwhile, it runs once more.
fn series(
    session: &Mutex<Session>,
    doc: Option<u64>,
    params: Value,
    origin: Origin,
    what: &str,
) -> Result<Value, CommandError> {
    let id = "tools.offset_series";
    for _ in 0..TRIES {
        let (input, send, key, hook) = {
            let mut s = lock(session);
            begin(&mut s, origin);
            let p: crate::commands::tools::OffsetSeriesParams =
                crate::commands::parse(params.clone())?;
            let index = target(&s, doc, id)?;
            let active = std::mem::replace(&mut s.active, index);
            let input = crate::calibrate::prepare(&s, &p.offsets_mm, p.send, origin);
            s.active = active;
            (input?, p.send, Key::of(&s, index), s.unlocked_hook.clone())
        };
        let run = compute(id, hook, || crate::calibrate::compute(input));
        let mut s = lock(session);
        let Ok(index) = s.doc_index(key.doc_id) else {
            if doc.is_some() {
                return Err(closed(id));
            }
            continue;
        };
        // An agent's command reads the active document: another one
        // active now is a change too.
        if Key::of(&s, index) != key || (doc.is_none() && index != s.active) {
            continue;
        }
        let finish = FinishSeries {
            run: Mutex::new(Some(run?)),
            send,
            ready: Mutex::default(),
        };
        let active = std::mem::replace(&mut s.active, index);
        let result = s.run_prepared(&finish, origin);
        s.active = active.min(s.docs.len().saturating_sub(1));
        let ready = finish
            .ready
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some(ready) = ready else {
            return result;
        };
        let mut out = result?;
        // The series is queued off the lock.
        drop(s);
        let sent = ready.send()?;
        out["sent"] = sent.land(&mut lock(session));
        return Ok(out);
    }
    Err(changed_error(what))
}

/// A series planned and simulated off the lock, finished (the reply, the
/// send) as the command `tools.offset_series`, with its bookkeeping: a
/// panic in the send rolls the session back.
struct FinishSeries {
    run: Mutex<Option<crate::calibrate::SeriesRun>>,
    send: bool,
    /// With `send`: the frozen series, queued after the lock is let go.
    ready: Mutex<Option<crate::jobs::send::Ready>>,
}

impl Command for FinishSeries {
    fn id(&self) -> &'static str {
        "tools.offset_series"
    }
    fn title(&self) -> &'static str {
        "Offset test series"
    }
    fn description(&self) -> &'static str {
        "Finishes an offset series planned off the session lock."
    }
    fn params_schema(&self) -> schemars::Schema {
        schemars::schema_for!(crate::commands::NoParams)
    }
    fn mutates_document(&self) -> bool {
        false
    }
    fn changes_session(&self) -> bool {
        true
    }
    fn run(&self, s: &mut Session, _: Value, origin: Origin) -> Result<Value, CommandError> {
        let run = self
            .run
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .ok_or_else(|| internal_error("tools.offset_series"))?;
        let (out, ready) = crate::calibrate::finish(s, run, self.send, origin)?;
        *self.ready.lock().unwrap_or_else(PoisonError::into_inner) = ready;
        Ok(out)
    }
}

/// A send to the simulator planned and simulated off the lock, finished
/// (stored, the reply) as the command `job.send`.
struct FinishSimulatorSend {
    run: Mutex<Option<std::sync::Arc<crate::simulate::SimRun>>>,
}

impl Command for FinishSimulatorSend {
    fn id(&self) -> &'static str {
        "job.send"
    }
    fn title(&self) -> &'static str {
        "Send job"
    }
    fn description(&self) -> &'static str {
        "Finishes a send to the simulator planned and simulated off the session lock."
    }
    fn params_schema(&self) -> schemars::Schema {
        schemars::schema_for!(crate::commands::NoParams)
    }
    fn mutates_document(&self) -> bool {
        false
    }
    fn changes_session(&self) -> bool {
        true
    }
    fn run(&self, s: &mut Session, _: Value, origin: Origin) -> Result<Value, CommandError> {
        let run = self
            .run
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .ok_or_else(|| internal_error("job.send"))?;
        crate::job::simulator_finish(s, run, origin)
    }
}

/// What `project.open` reads: a file, or a project's bytes and the name
/// they go by in errors.
enum Load {
    /// A file, and where the install leaves the new document's id
    /// ([`open_design`]).
    File(PathBuf, Option<IdSlot>),
    Bytes(std::sync::Arc<[u8]>, String),
    /// A recovery copy's bytes ([`open_recovered`]): the name it goes by,
    /// the path the document keeps (none when the original is gone or
    /// changed) and the folder of the original, for its links.
    Recovered {
        bytes: std::sync::Arc<[u8]>,
        name: String,
        path: Option<PathBuf>,
        anchor: Option<PathBuf>,
        /// Where the install leaves the new document's id and path.
        slot: RecoveredSlot,
    },
}

/// `project.open` off the lock: the file is read and its shapes rebuilt
/// without it, then the document is opened under it, with the bookkeeping
/// of every command that changes the session (a panic rolls back, linked
/// copies are checked). `what` parses the params under the lock, so a bad
/// param fails as it does under [`Session::execute`].
fn open(
    session: &Mutex<Session>,
    origin: Origin,
    changed: &str,
    what: impl Fn() -> Result<Load, CommandError>,
) -> Result<Value, CommandError> {
    let id = "project.open";
    for _ in 0..TRIES {
        let (load, profiles, hook) = {
            let mut s = lock(session);
            begin(&mut s, origin);
            (what()?, s.profiles.clone(), s.unlocked_hook.clone())
        };
        let loaded = compute(id, hook, || match &load {
            Load::File(path, _) => load_open(&profiles, path),
            Load::Bytes(bytes, name) => load_open_bytes(&profiles, bytes, name),
            Load::Recovered {
                bytes,
                name,
                anchor,
                ..
            } => load_open_bytes(&profiles, bytes, name).map(|(mut document, notes)| {
                // A relative link is relative to the original's folder.
                for link in document.objects.iter_mut().filter_map(|o| o.link.as_mut()) {
                    link.anchor_dir = anchor.clone();
                }
                (document, notes)
            }),
        });
        let mut s = lock(session);
        // A file's rebuild is stale when the profiles changed (the blade
        // offset of its traces), and so is a recovered copy's. A sample
        // built into the window opens anyway: it is never stale, the
        // person asked for that sample.
        if !matches!(load, Load::Bytes(..)) && s.profiles.revision() != profiles.revision() {
            continue;
        }
        let (document, notes) = match loaded {
            Ok(l) => l,
            Err(e) => {
                return Err(e);
            }
        };
        let (path, recovered, id) = match load {
            Load::File(path, id) => (Some(path), None, id),
            Load::Bytes(..) => (None, None, None),
            Load::Recovered { path, slot, .. } => (path, Some(slot), None),
        };
        let install = Install {
            opened: Mutex::new(Some((path, document, notes))),
            recovered,
            id,
        };
        return s.run_prepared(&install, origin);
    }
    Err(profiles_changed(changed))
}

/// The error of an open whose profiles changed on both tries.
pub fn profiles_changed(what: &str) -> CommandError {
    CommandError::Failed(format!(
        "The plotter or material profiles changed while {what}, so the result was dropped. Try again."
    ))
}

/// A project read and rebuilt off the lock: its file (none for bytes),
/// the document and what to say about it.
type Opened = (Option<PathBuf>, Document, LoadNotes);

/// A project read and rebuilt off the lock, opened as the command
/// `project.open` (its id, so its errors read the same).
struct Install {
    opened: Mutex<Option<Opened>>,
    /// A recovery copy: it opens dirty, its reply says so, and its id
    /// and path go here.
    recovered: Option<RecoveredSlot>,
    /// Where the new document's id goes, for [`open_design`].
    id: Option<IdSlot>,
}

impl Command for Install {
    fn id(&self) -> &'static str {
        "project.open"
    }
    fn title(&self) -> &'static str {
        "Open project"
    }
    fn description(&self) -> &'static str {
        "Opens a project read and rebuilt off the session lock."
    }
    fn params_schema(&self) -> schemars::Schema {
        schemars::schema_for!(crate::commands::NoParams)
    }
    fn mutates_document(&self) -> bool {
        false
    }
    fn changes_session(&self) -> bool {
        true
    }
    fn run(&self, s: &mut Session, _: Value, _: Origin) -> Result<Value, CommandError> {
        let (path, document, notes) = self
            .opened
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .ok_or_else(|| internal_error("project.open"))?;
        let Some(slot) = &self.recovered else {
            let out = install_open(s, path, document, notes);
            if let Some(id) = &self.id {
                *id.lock().unwrap_or_else(PoisonError::into_inner) = Some(s.doc().id());
            }
            return Ok(out);
        };
        // The original open in another tab keeps its path alone, so a
        // save of the copy never writes over that tab's file.
        let path = path.filter(|p| {
            !s.docs
                .iter()
                .any(|d| d.path.as_deref().is_some_and(|q| same_file(p, q)))
        });
        let mut out = install_open(s, path.clone(), document, notes);
        // Its changes were never saved.
        s.doc_mut().dirty = true;
        out["recovered"] = serde_json::json!(true);
        *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some((s.doc().id(), path));
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cutgeom::tests::OBJECT_CUTS;
    use crate::session::UnlockedHook;
    use std::sync::Arc;

    const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="20" y="20" width="50" height="30"/></svg>"#;

    fn empty_session(dir: &std::path::Path) -> Arc<Mutex<Session>> {
        let config = dir.join("config");
        let profiles = flatcraft_device::ProfileStore::load(&config).unwrap();
        std::fs::create_dir_all(dir.join("output")).unwrap();
        crate::machines::Machines::seeded(Some(dir.join("output")))
            .save(&config)
            .unwrap();
        let prefs = crate::prefs::Preferences::default();
        Arc::new(Mutex::new(Session::new(profiles, prefs, false, config)))
    }

    /// A command that panics leaves nothing of its call to the next one.
    #[test]
    fn what_one_call_names_is_gone_after_a_panic() {
        let dir = tempfile::tempdir().unwrap();
        let s = empty_session(dir.path());
        let call = || {
            let mut s = lock(&s);
            knowing(&mut s, Some(Arc::default()), |s| {
                assert!(s.earlier_call.is_some());
                panic!("a command")
            })
        };
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(call));
        assert!(ended.is_err());
        assert_eq!(lock(&s).earlier_call, None);
    }

    /// An import of pages is checked once, at the final places, and never
    /// while the window waits for the session: not when the document changed
    /// meanwhile either.
    #[test]
    fn pages_are_checked_once_and_never_under_the_lock() {
        use crate::report::tests::SLOW_STEPS;
        let dir = tempfile::tempdir().unwrap();
        // Something tiny, so the check has something to say about each page.
        let page: (&str, &[u8]) = (
            "/MediaBox [0 0 200 200]",
            b"20 20 50 30 re S 100 100 1 1 re f",
        );
        let pdf = dir.path().join("a.pdf");
        let bytes = flatcraft_import::pdf::testing::pages_pdf(&[page; 3], &[]);
        std::fs::write(&pdf, bytes).unwrap();
        let svg = dir.path().join("b.svg");
        std::fs::write(&svg, SVG).unwrap();
        for files in [
            serde_json::json!([{ "path": pdf, "pages": [1, 2, 3] }, { "path": svg }]),
            serde_json::json!([{ "path": pdf, "pages": [2] }]),
        ] {
            let mut replies = Vec::new();
            for nudged in [false, true] {
                let folder = dir.path().join(format!("{nudged}{}", files[0]["pages"]));
                std::fs::create_dir(&folder).unwrap();
                let s = empty_session(&folder);
                let old = serde_json::json!({ "svg": SVG, "name": "old" });
                let old = execute(&s, "object.import_svg", old, Origin::User).unwrap();
                let nudge = move |s: &Mutex<Session>| {
                    let by = serde_json::json!({ "ids": [old["id"]], "dx_mm": 1.0 });
                    let mut s = s.lock().unwrap();
                    s.execute("object.move", by, Origin::User).unwrap();
                };
                if nudged {
                    let weak = Arc::downgrade(&s);
                    s.lock().unwrap().unlocked_hook =
                        Some(UnlockedHook(Arc::new(move |_: &str| {
                            nudge(&weak.upgrade().unwrap());
                        })));
                } else {
                    nudge(&s);
                }
                let steps = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
                let (log, session) = (steps.clone(), s.clone());
                SLOW_STEPS.set(Some(Box::new(move |what| {
                    let held = session.try_lock().is_err();
                    log.borrow_mut().push((what.to_string(), held));
                })));
                let mut r = import_side_by_side(&s, None, files.clone(), Vec::new()).unwrap();
                SLOW_STEPS.set(None);
                let steps = steps.borrow();
                assert!(steps.iter().all(|(_, held)| !held), "{nudged}: {steps:?}");
                let checks = steps.iter().filter(|(what, _)| what == "check").count();
                assert_eq!(checks, 1, "{nudged}: {steps:?}");
                assert!(
                    s.lock().unwrap().current_cut_geometry().is_some(),
                    "the window does not cut it again"
                );
                // The same as a check now, after what the files had.
                let ids = serde_json::json!({ "ids": r["imported"] });
                let mut now = s.lock().unwrap();
                let now = now.execute("document.check", ids, Origin::User).unwrap();
                assert_eq!(r["report"], now, "{nudged}");
                assert!(!now["issues"].as_array().unwrap().is_empty(), "{now}");
                for own in ["doc_id", "revision"] {
                    r.as_object_mut().unwrap().remove(own);
                }
                replies.push(r);
            }
            assert_eq!(replies[0], replies[1]);
        }
    }

    /// The apply step on a changed document cuts only what changed: the
    /// new object's pieces come from the snapshot run.
    #[test]
    fn the_apply_step_takes_the_new_objects_pieces_from_the_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config");
        let profiles = flatcraft_device::ProfileStore::load(&config).unwrap();
        // A send never makes the folder: it is there.
        std::fs::create_dir_all(dir.path().join("output")).unwrap();
        crate::machines::Machines::seeded(Some(dir.path().join("output")))
            .save(&config)
            .unwrap();
        let prefs = crate::prefs::Preferences::default();
        let s = Arc::new(Mutex::new(Session::new(profiles, prefs, false, config)));
        let a = s
            .lock()
            .unwrap()
            .execute(
                "object.import_svg",
                serde_json::json!({ "svg": SVG, "name": "a" }),
                Origin::User,
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        s.lock().unwrap().cut_geometry().unwrap();
        let weak = Arc::downgrade(&s);
        s.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(move |_: &str| {
            if let Some(s) = weak.upgrade() {
                s.lock()
                    .unwrap()
                    .execute(
                        "object.move",
                        serde_json::json!({ "ids": [a], "dx_mm": 1.0 }),
                        Origin::User,
                    )
                    .unwrap();
            }
        })));
        OBJECT_CUTS.with(|n| n.set(0));
        execute(
            &s,
            "object.import_svg",
            serde_json::json!({ "svg": SVG, "name": "b" }),
            Origin::Agent,
        )
        .unwrap();
        // The snapshot cuts b; the apply cuts the moved a, and b again
        // would make three.
        assert_eq!(OBJECT_CUTS.with(std::cell::Cell::get), 2);
    }
}
