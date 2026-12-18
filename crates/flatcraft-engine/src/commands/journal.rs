//! `journal.list`: the whole journal (the cut log and its yearly
//! archives) for agents, read-only. An agent runs it off the session
//! lock (`crate::unlocked`): under the lock only [`list_input`] takes a
//! snapshot, and [`list`] reads the files and picks the entries without
//! it.

use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::cutlog::{CutEntry, CutLanguage};
use crate::journal::{self, EndKind, Filter, Sort, When};
use crate::registry::Command;
use crate::session::{CommandError, JournalReader, Origin, Session};

/// Most entries one `journal.list` call returns.
const LIST_MAX: usize = 200;

/// Entries one call returns when no limit is given.
const LIST_DEFAULT: usize = 50;

/// True for the commands that read the journal off the session lock.
pub fn reads_off_the_lock(id: &str) -> bool {
    id == "journal.list"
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
    json!({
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
    })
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

const LIST_DESCRIPTION: &str = "Finds the jobs of the past in the whole journal (the cut log and its yearly archives), newest first, so you can answer how something was made and open its file to make it again. Read-only: agents never remove or restore journal entries; only the person does, in the Journal window. Removed entries are left out, and jobs on the developer test machine are listed only while the developer setting is on. Params: from and to (YYYY-MM-DD, days in local time, both count), machine (a machine id or name, in any case; a renamed machine is found by its name now too), material (a material id or name, in any case, the job's or a step's), text (every word must be found in the document name, a material name, the machine name or the rating note), offset (default 0), limit (1 to 200, default 50). Returns {total (matching entries, before offset and limit), entries: [{id, date (when the send finished, RFC 3339 UTC), document (the document's name), path (the full path of the project file as logged, or null when the design had no file; the file may have changed since, see unsaved_changes), file_name (the project file's name, or null), machine (the machine's name then, else the plotter's), plotter, language (gpgl or hpgl), material, steps: [{name, tool (blade or pen), material, blade (the blade id), blade_depth, speed, force, passes, state}] (every run of the job; a force ladder has one run per square, and that run's force is the square; for an hpgl job speed is the VS it sent or null, and force is null: the cutter's panel set them), end (done, failed, stopped or cancelled_at_plotter), rating: {steps: [{step (0-based index in steps), result (too_shallow, worked, too_deep or other)}], note} or null (null until the person rated it), unsaved_changes (true when the design had changes that were not saved when it was sent, so the file may differ)}], diagnostics: [text] (journal lines or files that could not be read and were skipped)}.";
