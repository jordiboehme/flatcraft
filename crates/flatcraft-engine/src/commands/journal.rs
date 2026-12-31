//! `journal.list`: the whole journal (the cut log and its yearly
//! archives) for agents, read-only. An agent runs it off the session
//! lock (`crate::unlocked`): under the lock only [`list_input`] takes a
//! snapshot, and [`list`] reads the files and picks the entries without
//! it.
//!
//! `journal.note`: an agent adds a note to a job, nothing else. A job of
//! this session or one in the cut log is noted under the lock at once
//! ([`note_begin`]); only an archived job needs the archives, which an
//! agent reads off the lock ([`PendingNote::find`]) before it takes the
//! lock again to write ([`note_archived`]).

use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::cutlog::{CutEntry, CutLanguage, NoteBy, Target};
use crate::journal::{self, EndKind, Filter, Sort, When};
use crate::registry::Command;
use crate::session::{CommandError, JournalReader, NoteTarget, Origin, Session};

/// Most entries one `journal.list` call returns.
const LIST_MAX: usize = 200;

/// Entries one call returns when no limit is given.
const LIST_DEFAULT: usize = 50;

/// True for the commands that read the journal off the session lock.
pub fn reads_off_the_lock(id: &str) -> bool {
    id == "journal.list" || id == "journal.note"
}

/// What `journal.list` needs from the session, taken under the lock.
pub struct JournalListInput {
    pub config_dir: PathBuf,
    /// Jobs on the test machine are listed only when true.
    pub developer: bool,
    /// Every machine now: (id, name).
    pub machines: Vec<(String, String)>,
    pub reader: JournalReader,
}

/// The snapshot for [`list`].
pub(crate) fn list_input(s: &Session) -> JournalListInput {
    JournalListInput {
        config_dir: s.config_dir.clone(),
        developer: s.prefs.developer,
        machines: s
            .machines
            .list
            .iter()
            .map(|m| (m.id.0.clone(), m.name.clone()))
            .collect(),
        reader: s.journal_reader.clone(),
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListParams {
    /// The first day, YYYY-MM-DD, in local time (inclusive).
    pub from: Option<String>,
    /// The last day, YYYY-MM-DD, in local time (inclusive).
    pub to: Option<String>,
    /// A machine id or name, in any case.
    pub machine: Option<String>,
    /// A material id or name, in any case: the job's or a step's.
    pub material: Option<String>,
    /// Words that must all be found in the document, a material, the
    /// machine or the rating note.
    pub text: Option<String>,
    /// Entries to skip, newest first (default 0).
    pub offset: Option<usize>,
    /// Most entries to return: 1 to 200 (default 50).
    pub limit: Option<usize>,
}

fn day(what: &str, text: Option<&str>) -> Result<Option<jiff::civil::Date>, CommandError> {
    text.map(|t| {
        t.parse::<jiff::civil::Date>().map_err(|_| {
            CommandError::InvalidParams(format!("{what} must be a date like 2026-12-18"))
        })
    })
    .transpose()
}

/// `journal.list` on a snapshot. Reads the journal with the snapshot's
/// reader; never writes anything.
pub(crate) fn list(input: &JournalListInput, params: Value) -> Result<Value, CommandError> {
    let p: ListParams = crate::commands::parse(params)?;
    let limit = p.limit.unwrap_or(LIST_DEFAULT);
    if !(1..=LIST_MAX).contains(&limit) {
        return Err(CommandError::InvalidParams(format!(
            "limit must be 1 to {LIST_MAX}"
        )));
    }
    let from = day("from", p.from.as_deref())?;
    let to = day("to", p.to.as_deref())?;
    if let (Some(from), Some(to)) = (from, to)
        && to < from
    {
        return Err(CommandError::InvalidParams("to is before from".into()));
    }
    let when = if from.is_none() && to.is_none() {
        When::Any
    } else {
        When::Range {
            from: from.unwrap_or(jiff::civil::Date::MIN),
            to: to.unwrap_or(jiff::civil::Date::MAX),
        }
    };
    let log = (input.reader.0)(&input.config_dir);
    let filter = Filter {
        text: p.text.unwrap_or_default(),
        when,
        developer: input.developer,
        ..Filter::default()
    };
    let picked: Vec<&CutEntry> = journal::select(
        &log.entries,
        &filter,
        Sort::default(),
        jiff::Timestamp::now(),
        &jiff::tz::TimeZone::system(),
    )
    .into_iter()
    .map(|i| &log.entries[i])
    .filter(|e| p.machine.as_deref().is_none_or(|m| on_machine(e, m, input)))
    .filter(|e| p.material.as_deref().is_none_or(|m| of_material(e, m)))
    .collect();
    let entries: Vec<Value> = picked
        .iter()
        .skip(p.offset.unwrap_or(0))
        .take(limit)
        .map(|e| entry_json(e))
        .collect();
    Ok(json!({
        "total": picked.len(),
        "entries": entries,
        "diagnostics": log.plain_diagnostics,
    }))
}

/// The job ran on the machine `m`: its id, its name then (or the
/// plotter's), or the name the machine has now.
fn on_machine(e: &CutEntry, m: &str, input: &JournalListInput) -> bool {
    let id = e.machine_id.as_ref().map(|id| id.0.as_str());
    id.is_some_and(|id| id.eq_ignore_ascii_case(m))
        || journal::machine_name(e).to_lowercase() == m.to_lowercase()
        || input
            .machines
            .iter()
            .any(|(mid, name)| Some(mid.as_str()) == id && name.to_lowercase() == m.to_lowercase())
}

/// The job cut the material `m`: an id or a name, the job's or a step's.
fn of_material(e: &CutEntry, m: &str) -> bool {
    let m = m.to_lowercase();
    journal::material_ids(e)
        .into_iter()
        .chain(std::iter::once(e.material.as_str()))
        .chain(e.steps.iter().map(|s| s.material.as_str()))
        .any(|t| t.to_lowercase() == m)
}

fn end_name(e: &CutEntry) -> &'static str {
    match journal::end_kind(e) {
        EndKind::Done => "done",
        EndKind::Failed => "failed",
        EndKind::Stopped => "stopped",
        EndKind::CancelledAtPlotter => "cancelled_at_plotter",
    }
}

/// One entry as agents see it. The steps are every run the job logged
/// (a force ladder gives one per square), so a rating's step index points
/// into them; an entry without steps (0.1.0) gives one built from its own
/// fields.
fn entry_json(e: &CutEntry) -> Value {
    let hpgl = e.language == CutLanguage::Hpgl;
    let runs = if e.steps.is_empty() {
        journal::logged_steps(e)
    } else {
        e.steps.clone()
    };
    let steps: Vec<Value> = runs
        .iter()
        .map(|s| {
            json!({
                "name": s.name,
                "tool": s.tool,
                "material": s.material,
                "blade": s.blade,
                "blade_depth": s.blade_depth,
                // FlatCraft sends an HPGL job no force, and a speed only
                // as the preset's VS.
                "speed": if hpgl { json!(e.hpgl_speed) } else { json!(s.speed) },
                "force": if hpgl { Value::Null } else { json!(s.force) },
                "passes": s.passes,
                "state": s.state,
            })
        })
        .collect();
    let path = e.path.as_deref();
    let mut v = json!({
        "id": e.id,
        "date": e.date,
        "document": e.document,
        "path": path.map(|p| p.display().to_string()),
        "file_name": path
            .and_then(std::path::Path::file_name)
            .map(|n| n.to_string_lossy().into_owned()),
        "machine": journal::machine_name(e),
        "plotter": e.plotter,
        "language": e.language,
        "material": e.material,
        "steps": steps,
        "end": end_name(e),
        "rating": e.rating.as_ref().map(|r| json!({
            "steps": r.steps.iter().map(|(step, result)| json!({
                "step": step,
                "result": result,
            })).collect::<Vec<_>>(),
            "note": r.note,
        })),
        "unsaved_changes": e.unsaved_changes,
        "recipe": e.recipe,
        "notes": e.notes.iter().map(|n| json!({
            "at": n.at,
            "by": n.by,
            "text": n.text,
        })).collect::<Vec<_>>(),
    });
    if !e.designs.is_empty() {
        v["designs"] = json!(e.designs);
    }
    // Its end is "done" like that of a cut, so this says that it is none.
    if let Some(files) = saved_files(e) {
        v["saved_files"] = files;
    }
    v
}

/// The full paths of a job that was saved as a file, `None` for any other.
fn saved_files(e: &CutEntry) -> Option<Value> {
    match &e.target {
        Target::Saved { files } => Some(files.iter().map(|f| f.display().to_string()).collect()),
        _ => None,
    }
}

/// `journal.list`. [`Session::execute`] runs it under the lock (tests,
/// the window); an agent's call goes through `crate::unlocked`, which
/// reads off the lock.
pub struct JournalList;

impl Command for JournalList {
    fn id(&self) -> &'static str {
        "journal.list"
    }
    fn title(&self) -> &'static str {
        "Journal"
    }
    fn description(&self) -> &'static str {
        LIST_DESCRIPTION
    }
    fn params_schema(&self) -> schemars::Schema {
        schemars::schema_for!(ListParams)
    }
    fn mutates_document(&self) -> bool {
        false
    }
    fn run(&self, s: &mut Session, params: Value, _: Origin) -> Result<Value, CommandError> {
        list(&list_input(s), params)
    }
}

const LIST_DESCRIPTION: &str = "Finds the jobs of the past in the whole journal (the cut log and its yearly archives), recipes first, then newest first, so you can answer how something was made and open its file to make it again. Read-only: agents never remove or restore journal entries; only the person does, in the Journal. Removed entries are left out, and jobs on the developer test machine are listed only while the developer setting is on. Params: from and to (YYYY-MM-DD, days in local time, both count), machine (a machine id or name, in any case; a renamed machine is found by its name now too), material (a material id or name, in any case, the job's or a step's), text (every word must be found in the document name, a material name, the machine name, the rating note, the recipe name or a note), offset (default 0), limit (1 to 200, default 50). Returns {total (matching entries, before offset and limit), entries: [{id, date (when the send finished, RFC 3339 UTC), document (the document's name), path (the full path of the project file as logged, or null when the design had no file; the file may have changed since, see unsaved_changes), file_name (the project file's name, or null), machine (the machine's name then, else the plotter's), plotter, language (gpgl or hpgl), material, steps: [{name, tool (blade or pen), material, blade (the blade id), blade_depth, speed, force, passes, state}] (every run of the job; a force ladder has one run per square, and that run's force is the square; for an hpgl job speed is the VS it sent or null, and force is null: the cutter's panel set them), end (done, failed, stopped or cancelled_at_plotter), rating: {steps: [{step (0-based index in steps), result (too_shallow, worked, too_deep or other)}], note} or null (null until the person rated it), recipe (the name the person keeps the job under as a recipe to make again, or null), notes: [{at (RFC 3339 UTC), by (you: the person, or agent), text}] (notes on the job, oldest first; add one with journal.note), designs (only on a job of several designs from the cut list packed together: [{entry (the id on the cut list, missing for one from a job under Recent), name, count (how many pieces of it were in the job)}]; document is then the name of the job and path is null), unsaved_changes (true when the design had changes that were not saved when it was sent, so the file may differ), saved_files (only on a job that was saved as a file, for example for a USB stick: the full paths of these files; FlatCraft cut nothing, so it is no cut until rating is set)}], diagnostics: [text] (journal lines or files that could not be read and were skipped)}.";

// ------------------------------------------------------- journal.note

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteParams {
    /// The job's id from journal.list (or cut_log_entry from job.send,
    /// jobs.get or job.history). Without it the note goes to the newest
    /// job of this session that is running, else to the newest job in the
    /// journal, a cut or a job saved as a file.
    pub entry_id: Option<String>,
    /// The note, 1 to 1000 characters.
    pub text: String,
}

/// Who an `origin` notes as. Never a parameter.
fn note_by(origin: Origin) -> NoteBy {
    match origin {
        Origin::Agent => NoteBy::Agent,
        Origin::User => NoteBy::You,
    }
}

fn invalid(text: String) -> CommandError {
    CommandError::InvalidParams(text)
}

/// A note whose job is in neither the cut log nor this session: it may be
/// in the archives, read off the lock with [`PendingNote::find`].
pub(crate) struct PendingNote {
    entry_id: String,
    text: String,
    config_dir: PathBuf,
    reader: JournalReader,
}

impl PendingNote {
    /// Reads the whole journal and gives the entry. No session lock is
    /// needed.
    pub(crate) fn find(&self) -> Result<CutEntry, CommandError> {
        let log = (self.reader.0)(&self.config_dir);
        if log.removed.contains(&self.entry_id) {
            return Err(invalid(crate::session::REMOVED_FROM_JOURNAL.into()));
        }
        log.get(&self.entry_id)
            .cloned()
            .ok_or_else(|| invalid("That job is not in the journal.".into()))
    }
}

/// What [`note_begin`] did.
pub(crate) enum NoteStep {
    /// The note was added: the reply.
    Noted(Value),
    /// The `entry_id` is in neither the cut log nor this session.
    Pending(PendingNote),
}

/// The first part of `journal.note`, under the lock: the target and, when
/// that is a job of this session or one in the cut log, the note at once.
pub(crate) fn note_begin(
    s: &mut Session,
    params: Value,
    origin: Origin,
) -> Result<NoteStep, CommandError> {
    let p: NoteParams = crate::commands::parse(params)?;
    // Checked before any archive read.
    crate::session::note_text(&p.text).map_err(invalid)?;
    let target = match p.entry_id {
        Some(id) => match s.note_entry(&id).map_err(invalid)? {
            Some(t) => t,
            None => {
                return Ok(NoteStep::Pending(PendingNote {
                    entry_id: id,
                    text: p.text,
                    config_dir: s.config_dir.clone(),
                    reader: s.journal_reader.clone(),
                }));
            }
        },
        None => s.note_target().ok_or_else(|| {
            invalid(
                "No job to note yet: send one first, or pass entry_id from journal.list.".into(),
            )
        })?,
    };
    add(s, target.as_target(), &p.text, origin).map(NoteStep::Noted)
}

/// The last part of `journal.note` for an archived job, under the lock.
/// `add_journal_note` checks again that the job was not removed meanwhile.
pub(crate) fn note_archived(
    s: &mut Session,
    entry: &CutEntry,
    pending: &PendingNote,
    origin: Origin,
) -> Result<Value, CommandError> {
    add(s, NoteTarget::Entry(entry), &pending.text, origin)
}

fn add(
    s: &mut Session,
    target: NoteTarget<'_>,
    text: &str,
    origin: Origin,
) -> Result<Value, CommandError> {
    // A job that has not ended has no entry yet, and the document name
    // its entry gets (the saved file's, else the job's) is not known.
    let (entry_id, document, files) = match &target {
        NoteTarget::Entry(e) => (e.id.clone(), Some(e.document.clone()), saved_files(e)),
        NoteTarget::Job { entry_id, .. } => (entry_id.clone(), None, None),
    };
    let job_id = s
        .jobs
        .jobs()
        .into_iter()
        .find(|v| v.entry_id == entry_id)
        .map(|v| v.id);
    let note = s
        .add_journal_note(target, text, note_by(origin))
        .map_err(invalid)?;
    let mut v = json!({
        "entry_id": entry_id,
        "note_id": note.note,
        "at": note.at,
        "by": note.by,
        "text": note.text,
        "document": document,
        "job_id": job_id,
    });
    if let Some(files) = files {
        v["saved_files"] = files;
    }
    Ok(v)
}

/// `journal.note`. [`Session::execute`] runs it all under the lock
/// (tests); an agent's call goes through `crate::unlocked`, which reads
/// the archives off the lock.
pub struct JournalNote;

impl Command for JournalNote {
    fn id(&self) -> &'static str {
        "journal.note"
    }
    fn title(&self) -> &'static str {
        "Add a note to a job"
    }
    fn description(&self) -> &'static str {
        NOTE_DESCRIPTION
    }
    fn params_schema(&self) -> schemars::Schema {
        schemars::schema_for!(NoteParams)
    }
    fn mutates_document(&self) -> bool {
        false
    }
    fn run(&self, s: &mut Session, params: Value, origin: Origin) -> Result<Value, CommandError> {
        match note_begin(s, params, origin)? {
            NoteStep::Noted(v) => Ok(v),
            NoteStep::Pending(pending) => {
                let entry = pending.find()?;
                note_archived(s, &entry, &pending, origin)
            }
        }
    }
}

const NOTE_DESCRIPTION: &str = "Adds a short note to a job in the journal, like \"the vinyl lifted at the corners\". Without entry_id the note goes to the newest job of this session that is running (or ended after it), or, with none running, to the newest job in the journal. A job saved as a file counts there too: when there is both a cut and a newer file, ask the person which one they mean, or pass entry_id. text: 1 to 1000 characters; a job takes at most 100 notes. Notes are only ever added: agents never change or remove a note, a rating or a journal entry. Returns {entry_id, note_id, at, by, text, document, job_id, saved_files (only when the job was saved as a file: the paths of these files)}.";
