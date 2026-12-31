//! The cut list for agents: read it, put a design on it, change or remove
//! one, and cut several together.
//!
//! Every command here takes the shared session and does its slow part
//! (reading, joining, planning, writing) without the session lock:
//! `crate::unlocked` calls [`execute`], for the MCP server and the window.
//! [`Session::execute`] runs them under it ([`under_lock`]).

use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};

use flatcraft_core::document::ObjectId;
use serde::{Deserialize, Deserializer, de::Error as _};
use serde_json::{Value, json};

use super::command;
use super::shapes::round3;
use crate::cut_list::send::{self, NOTHING_FITS};
use crate::cut_list::sheet::{self, MAX_PIECES, NoRoom, Options, Pick, Sheet};
use crate::cut_list::ticks::Row;
use crate::cut_list::{self as list, CutDesign, Entry, EntryId, fits, store, take};
use crate::earlier::around::{Asked, OnSheet};
use crate::job::{DEFAULT_NAME, display_name};
use crate::jobs::{JobId, JobState};
use crate::machines::MachineId;
use crate::session::{CommandError, Origin, Session};
use crate::unlocked::{begin, compute};

const GET: &str = "cut_list.get";
const ADD: &str = "cut_list.add";
const SET: &str = "cut_list.set";
const REMOVE: &str = "cut_list.remove";
const CUT: &str = "cut_list.cut_together";

/// True for the commands of this module.
pub(crate) fn is_one(id: &str) -> bool {
    matches!(id, GET | ADD | SET | REMOVE | CUT)
}

/// Runs the command `id` of this module. Call it without the session lock.
pub(crate) fn execute(
    session: &Mutex<Session>,
    id: &str,
    params: Value,
    origin: Origin,
) -> Result<Value, CommandError> {
    // The ranges of the schema, in the words of [`Session::execute`].
    if let Some(schema) = super::meta::schema_of(id)
        && let Some(why) = super::meta::out_of_range(&schema, &params)
    {
        return Err(CommandError::InvalidParams(why));
    }
    match id {
        GET => told(session, super::parse(params)?, origin, get),
        ADD => told(session, super::parse(params)?, origin, add),
        SET => told(session, super::parse(params)?, origin, set),
        REMOVE => told(session, super::parse(params)?, origin, remove),
        CUT => told(session, super::parse(params)?, origin, cut_together),
        _ => Err(CommandError::UnknownCommand(id.into())),
    }
}

pub(super) type Run<P> = fn(&Mutex<Session>, P, Origin) -> Result<Value, CommandError>;

/// Runs `command` on the list as the disk has it now: another FlatCraft may
/// have changed it. An error an agent gets does not say where FlatCraft
/// keeps its own files.
pub(super) fn told<P>(
    session: &Mutex<Session>,
    p: P,
    origin: Origin,
    command: Run<P>,
) -> Result<Value, CommandError> {
    list::follow(session);
    let done = command(session, p, origin);
    if origin != Origin::Agent {
        return done;
    }
    done.map_err(|e| {
        let config_dir = lock(session).config_dir.clone();
        let less = |text: String| without_folder(&text, &config_dir);
        match e {
            CommandError::Failed(why) => CommandError::Failed(less(why)),
            CommandError::Refused(why) => CommandError::Refused(less(why)),
            CommandError::InvalidParams(why) => CommandError::InvalidParams(less(why)),
            CommandError::NotFound(why) => CommandError::NotFound(less(why)),
            // Only an import says these.
            other @ (CommandError::UnknownCommand(_) | CommandError::UnitMissing { .. }) => other,
        }
    })
}

/// `text` with the paths in `config_dir` told from there: "the folder
/// cut-list".
fn without_folder(text: &str, config_dir: &Path) -> String {
    let mut text = text.to_string();
    // The resolved one first: the other can be a part of it.
    let resolved = config_dir.canonicalize().ok();
    for dir in resolved.iter().map(PathBuf::as_path).chain([config_dir]) {
        let dir = dir.display().to_string();
        if !dir.is_empty() {
            text = text.replace(&format!("{dir}{MAIN_SEPARATOR}"), "");
            text = without_name(&text, &dir);
        }
    }
    text
}

/// `text` with "FlatCraft's own folder" for each `dir` that ends there. One
/// whose name goes on, as in "FlatCraft-old", is another folder.
fn without_name(text: &str, dir: &str) -> String {
    let mut parts = text.split(dir);
    let mut told = parts.next().unwrap_or_default().to_string();
    for rest in parts {
        let mut next = rest.chars();
        let goes_on = match next.next() {
            Some('.') => next.next().is_some_and(char::is_alphanumeric),
            Some(c) => c.is_alphanumeric() || matches!(c, '-' | '_'),
            None => false,
        };
        told += if goes_on {
            dir
        } else {
            "FlatCraft's own folder"
        };
        told += rest;
    }
    told
}

/// Runs `command` for a caller that holds the session lock. The list's own
/// lock comes before the session's ([`list::CutList`]), so this never waits
/// for it: whoever has it may be waiting for this session.
pub(super) fn under_lock<P>(
    s: &mut Session,
    p: P,
    origin: Origin,
    command: Run<P>,
) -> Result<Value, CommandError> {
    let gate = s.cut_list.gate();
    let _one = match gate.try_lock() {
        Ok(one) => one,
        Err(TryLockError::Poisoned(e)) => e.into_inner(),
        Err(TryLockError::WouldBlock) => {
            return Err(CommandError::Failed(
                "The cut list is being changed right now, so nothing was done. Try again.".into(),
            ));
        }
    };
    let stand_in = s.scratch_with(s.new_doc_state());
    let mut own = std::mem::replace(s, stand_in);
    // The real one is held here for the whole command.
    own.cut_list.set_gate(Arc::default());
    let shared = Mutex::new(own);
    let done = catch_unwind(AssertUnwindSafe(|| told(&shared, p, origin, command)));
    *s = shared.into_inner().unwrap_or_else(PoisonError::into_inner);
    s.cut_list.set_gate(Arc::clone(&gate));
    done.unwrap_or_else(|panic| resume_unwind(panic))
}

fn lock(session: &Mutex<Session>) -> MutexGuard<'_, Session> {
    session.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A number of copies; anything else than a whole number is refused in
/// plain words. The schema has the range.
fn copies<'de, D: Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    u32::deserialize(d).map_err(|_| D::Error::custom(COPIES))
}

fn maybe_copies<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    Option::deserialize(d).map_err(|_| D::Error::custom(COPIES))
}

const COPIES: &str = "count must be a whole number from 1 to 500";

fn gap<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    Option::deserialize(d).map_err(|_| D::Error::custom("gap_mm must be a number from 0 to 100"))
}

/// `name` as the list shows it.
fn name_of(name: &str) -> Result<String, CommandError> {
    let shown = display_name(name);
    if shown == DEFAULT_NAME && name.trim() != DEFAULT_NAME {
        return Err(CommandError::InvalidParams(
            "name must have a letter or a number".into(),
        ));
    }
    Ok(shown)
}

/// The entry `id` of the list.
pub(super) fn find(s: &Session, id: &str) -> Result<Entry, CommandError> {
    let mut all = s.cut_list.entries().iter();
    all.find(|e| e.id.0 == id)
        .cloned()
        .ok_or_else(|| not_on_list(id))
}

fn not_on_list(id: &str) -> CommandError {
    CommandError::NotFound(format!(
        "There is no design with the id '{id}' on the cut list. cut_list.get names them."
    ))
}

fn not_written(e: &std::io::Error) -> CommandError {
    CommandError::Failed(format!("The cut list could not be written: {e}"))
}

/// `e` as an error names it.
fn called(e: &Entry) -> String {
    format!("{} ({})", e.name, e.id.0)
}

/// Why `e` cannot be cut while nobody said how to mirror it. An entry is a
/// copy: only a new one takes an answer from the project.
fn mirror_open(s: &Session, e: &Entry) -> Option<String> {
    fits::asks_mirror(s, e).then(|| {
        "Nobody has chosen how to mirror this design yet, and it is cut from the back. Ask the person. Then set the answer in its project with job.set_mirror, put the design on the list again with cut_list.add, use that new entry and take this one off with cut_list.remove: an entry is a copy, so job.set_mirror alone does not change it. The person can also answer in Jobs, where Cut together asks.".to_string()
    })
}

/// An entry as agents see it. `s` is a private session ([`fits::apart`]).
fn entry_json(s: &Session, e: &Entry) -> Value {
    // The window gives the pieces back for good, and tells the person.
    let back = s.cut_list.after_a_crash(e);
    let warning = back.as_ref().map(|_| list::out::CLOSED);
    let e = back.as_ref().unwrap_or(e);
    let machine = e.machine.as_ref().and_then(|id| s.machines.get(id));
    let plotter = s.plotter_on(&e.job.plotter_id, machine).ok();
    let media = plotter
        .as_ref()
        .and_then(|p| p.media.iter().find(|m| m.id == e.job.media_id));
    let roll = media.is_some_and(|m| m.is_roll());
    let width = plotter
        .as_ref()
        .filter(|_| roll)
        .and_then(|p| p.cutting_area_for(&e.job.media_id, e.job.roll_width_mm))
        .map(|area| round3(area.x0 + area.x1));
    let or_null = |text: &str| match text.trim() {
        "" => Value::Null,
        text => json!(text),
    };
    let steps: Vec<Value> = (e.job.steps.iter())
        .map(|step| {
            json!({
                "name": step.name,
                "tool": step.tool,
                "tool_name": or_null(&step.tool_name),
                "material_id": step.material_id,
                "material": or_null(&step.material_name),
                "material_colour": step.material_colour.map(flatcraft_core::colour::to_hex),
            })
        })
        .collect();
    json!({
        "id": e.id,
        "name": e.name,
        "count": e.count,
        "left": e.left,
        "size_mm": [round3(e.size_mm.0), round3(e.size_mm.1)],
        "machine_id": e.machine,
        "machine": machine.map_or_else(|| or_null(&e.machine_name), |m| json!(m.name)),
        "mat": media.map_or_else(|| or_null(&e.media_name), |m| json!(m.name)),
        "roll": roll,
        "roll_width_mm": width,
        "mirror": super::job::mirror_json(e.job.mirror),
        "steps": steps,
        "added": e.date,
        "warning": warning,
        "cannot_cut": fits::facts(s, e).err().or_else(|| mirror_open(s, e)),
    })
}

/// [`entry_json`] of an entry that was just written.
fn shown(session: &Mutex<Session>, e: &Entry) -> Value {
    let own = fits::apart(&lock(session));
    entry_json(&own, e)
}

// ---------------------------------------------------------------- get

fn get(
    session: &Mutex<Session>,
    _: super::NoParams,
    origin: Origin,
) -> Result<Value, CommandError> {
    let (own, hook) = {
        let mut s = lock(session);
        begin(&mut s, origin);
        (fits::apart(&s), s.unlocked_hook.clone())
    };
    compute(GET, hook, || {
        let entries = own.cut_list.entries().iter();
        Ok(json!({
            "entries": entries.map(|e| entry_json(&own, e)).collect::<Vec<_>>(),
            "not_read": own.cut_list.not_read().len(),
        }))
    })
}

fn run_get(s: &mut Session, p: super::NoParams, origin: Origin) -> Result<Value, CommandError> {
    under_lock(s, p, origin, get)
}

command!(
    CutListGet,
    id: "cut_list.get",
    title: "Cut list",
    mutates: false,
    params: super::NoParams,
    run: run_get,
    description: "The cut list of Jobs: designs that the person collects, also from several projects, to cut them together in one job. Returns {entries: [entry], newest first as in the window, not_read (how many designs of the list have a file that cannot be read; they stay where they are)}. An entry is a copy of a design with its machine and settings: {id, name, count (how many the person wants of it, 1 to 500), left (null, or how many of them are still to cut because a sheet of the person had no room for all), size_mm: [width, height], machine_id and machine (its name; null: the design has no machine), mat (the name of the mat or roll), roll (true on a roll), roll_width_mm (null on a mat), mirror (off, layout, each_group or null for no answer), steps: [{name, tool (blade or pen), tool_name (null when no tool was picked), material_id, material (its name), material_colour (\"#RRGGBB\" or null)}], added (when it was put on the list), warning (null, or that FlatCraft was closed while pieces of it were in a job: ask the person to look at what is cut before anything of it is cut again), cannot_cut (null, or why it cannot be cut now and what to do, for example when its machine or its material is gone)}. Two designs go into one job only when their machine, mat and settings are the same: cut_list.cut_together says what differs.",
);

// ---------------------------------------------------------------- add

fn one() -> u32 {
    1
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddParams {
    /// The open project to take the design from (see document.state). Default: the active one.
    pub doc_id: Option<u64>,
    /// Object or group ids: only these go on the list, as one design, with the outlines, originals and bridges that belong to them. Default: the whole design.
    pub ids: Option<Vec<u64>>,
    /// What the design is called on the list. Default: the name of the one object or group in ids, else the name of the project.
    pub name: Option<String>,
    /// How many of it the person wants, 1 to 500.
    #[serde(default = "one", deserialize_with = "copies")]
    #[schemars(range(min = 1, max = 500))]
    pub count: u32,
}

fn add(session: &Mutex<Session>, p: AddParams, origin: Origin) -> Result<Value, CommandError> {
    let name = p.name.as_deref().map(name_of).transpose()?;
    if p.ids.as_ref().is_some_and(Vec::is_empty) {
        return Err(CommandError::InvalidParams(
            "ids is empty. Name the objects, or leave ids out for the whole design.".into(),
        ));
    }
    let (taken, hook) = {
        let mut s = lock(session);
        begin(&mut s, origin);
        let doc_id = p.doc_id.unwrap_or_else(|| s.doc().id());
        let document = &s.docs[s.doc_index(doc_id)?].document;
        let only = match &p.ids {
            Some(ids) => Some(
                super::expand_ids(document, ids)?
                    .into_iter()
                    .collect::<std::collections::BTreeSet<ObjectId>>(),
            ),
            None => None,
        };
        // The machine Send would take, also when nobody picked one.
        let machine = s.goes_to(doc_id).machine;
        let machine = machine.as_ref().map(|m| m.0.as_str());
        let taken = take::snapshot(&s, doc_id, only, machine)?;
        (taken, s.unlocked_hook.clone())
    };
    let taken = taken.times(p.count);
    let taken = match name {
        Some(name) => taken.named(name),
        None => taken,
    };
    compute(ADD, hook, || {
        let entry = take::put(session, taken)?;
        Ok(shown(session, &entry))
    })
}

fn run_add(s: &mut Session, p: AddParams, origin: Origin) -> Result<Value, CommandError> {
    under_lock(s, p, origin, add)
}

command!(
    CutListAdd,
    id: "cut_list.add",
    title: "Put on the cut list",
    mutates: false,
    params: AddParams,
    run: run_add,
    description: "Puts a copy of a design on the cut list in Jobs, on top, with the machine the Send button in Prepare names and the settings the project has now. Nothing is cut, sent or queued. A later change in the project does not change the copy, and the project may be closed. Every call makes a new entry, also for a design that is there already. Without ids it takes the whole design. What is hidden, skipped or in an empty step does not come along, but for objects that shape a cut. Refused when nothing would be cut, when a test pattern is in it (cut that with job.send), and when the list is full (200 designs). When a material is cut from the back, answer how to mirror with job.set_mirror before this: the copy keeps the answer. Returns the new entry as cut_list.get does; tell the person what cannot_cut says when it is not null.",
);

// ---------------------------------------------------------------- set

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetParams {
    /// The entry's id (see cut_list.get).
    pub id: String,
    /// The new name. Default: it stays.
    pub name: Option<String>,
    /// How many of it the person wants, 1 to 500. Default: it stays.
    #[serde(default, deserialize_with = "maybe_copies")]
    #[schemars(range(min = 1, max = 500))]
    pub count: Option<u32>,
}

fn set(session: &Mutex<Session>, p: SetParams, origin: Origin) -> Result<Value, CommandError> {
    let name = p.name.as_deref().map(name_of).transpose()?;
    if name.is_none() && p.count.is_none() {
        return Err(CommandError::InvalidParams(
            "Nothing to change: give name or count.".into(),
        ));
    }
    let hook = {
        let mut s = lock(session);
        begin(&mut s, origin);
        s.unlocked_hook.clone()
    };
    compute(SET, hook, || {
        let entry = list::set(session, &EntryId(p.id.clone()), name, p.count)
            .map_err(|e| not_written(&e))?
            .ok_or_else(|| not_on_list(&p.id))?;
        Ok(shown(session, &entry))
    })
}

fn run_set(s: &mut Session, p: SetParams, origin: Origin) -> Result<Value, CommandError> {
    under_lock(s, p, origin, set)
}

command!(
    CutListSet,
    id: "cut_list.set",
    title: "Change a design of the cut list",
    mutates: false,
    params: SetParams,
    run: run_set,
    description: "Gives a design of the cut list another name, another number, or both. The person sees it in Jobs; a FlatCraft window that is not this one shows it as soon as the person uses it. A new count is the whole number the person wants: it ends left, the rest of a sheet that had no room for all. You need not change it to cut another number: cut_list.cut_together takes its own. The design and its settings cannot be changed: change the project and put it on the list again with cut_list.add. Returns the entry as cut_list.get does.",
);

// ---------------------------------------------------------------- remove

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveParams {
    /// The entry's id (see cut_list.get).
    pub id: String,
}

fn remove(
    session: &Mutex<Session>,
    p: RemoveParams,
    origin: Origin,
) -> Result<Value, CommandError> {
    let (entry, hook) = {
        let mut s = lock(session);
        begin(&mut s, origin);
        (find(&s, &p.id)?, s.unlocked_hook.clone())
    };
    compute(REMOVE, hook, || {
        list::remove(session, &entry.id).map_err(|e| not_written(&e))?;
        Ok(json!({ "removed": entry.id, "name": entry.name }))
    })
}

fn run_remove(s: &mut Session, p: RemoveParams, origin: Origin) -> Result<Value, CommandError> {
    under_lock(s, p, origin, remove)
}

command!(
    CutListRemove,
    id: "cut_list.remove",
    title: "Remove from the cut list",
    mutates: false,
    params: RemoveParams,
    run: run_remove,
    description: "Takes a design off the cut list and deletes its copy for good: there is no undo for it, and the project it came from may be gone. Ask the person first, unless you put it there yourself. A job that is already queued has its own copy and stays as it is. Returns {removed (the id), name}.",
);

// ---------------------------------------------------------------- cut

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CutEntryParams {
    /// The entry's id (see cut_list.get).
    pub id: String,
    /// How many of it to cut in this job, 1 to 500. The number on the list does not change.
    #[serde(deserialize_with = "copies")]
    #[schemars(range(min = 1, max = 500))]
    pub count: u32,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CutTogetherParams {
    /// The designs to cut, each once, with their numbers: at most 500 pieces in all. The first one leads: the others must have the same machine, mat and settings.
    pub entries: Vec<CutEntryParams>,
    /// The machine the designs are for. Another one is refused. Default: that machine.
    pub machine_id: Option<String>,
    /// The smallest distance between two pieces, 0 to 100 mm. Without it: the distance set in Settings.
    #[serde(default, deserialize_with = "gap")]
    #[schemars(range(min = 0, max = 100))]
    pub gap_mm: Option<f64>,
    /// Turn a piece by 90 degrees when that saves room. Use false for material with a direction, like felt or a film with a pattern.
    #[serde(default = "yes")]
    pub allow_turning: bool,
    /// The earlier jobs to go around in this job, by their ids (see earlier.get): in place of those the person ticked, and also while the person has earlier cuts switched off. An empty list goes around none. The check before the cut still goes by what the person ticked. Default: what the person ticked.
    #[serde(default)]
    pub around: Option<Vec<String>>,
}

impl CutTogetherParams {
    fn check(&self) -> Result<(), CommandError> {
        let invalid = |why: String| Err(CommandError::InvalidParams(why));
        if self.entries.is_empty() {
            return invalid(
                "entries is empty. Name at least one design of the cut list (see cut_list.get)."
                    .into(),
            );
        }
        for (i, e) in self.entries.iter().enumerate() {
            if self.entries[..i].iter().any(|before| before.id == e.id) {
                return invalid(format!(
                    "The design '{}' is in entries twice. Name it once, with the whole count.",
                    e.id
                ));
            }
        }
        let pieces: u64 = self.entries.iter().map(|e| u64::from(e.count)).sum();
        if pieces > u64::from(MAX_PIECES) {
            return invalid(format!(
                "These are {pieces} pieces. At most {MAX_PIECES} go into one job."
            ));
        }
        Ok(())
    }
}

fn cut_together(
    session: &Mutex<Session>,
    p: CutTogetherParams,
    origin: Origin,
) -> Result<Value, CommandError> {
    p.check()?;
    let (own, entries, since, hook) = {
        let mut s = lock(session);
        begin(&mut s, origin);
        let entries: Vec<(Entry, u32)> = (p.entries.iter())
            .map(|e| Ok((find(&s, &e.id)?, e.count)))
            .collect::<Result<_, CommandError>>()?;
        let since = Since {
            entries: entries.iter().map(|(e, _)| e.clone()).collect(),
            last_job: s.jobs.jobs().iter().map(|job| job.id).max(),
        };
        (fits::apart(&s), entries, since, s.unlocked_hook.clone())
    };
    compute(CUT, hook, || {
        let machine = one_machine(&own, &entries, p.machine_id.as_deref())?;
        // One that was taken off has no file any more, but says so.
        let picks = picks(&own, entries).or_else(|e| {
            since.check(&lock(session))?;
            Err(e)
        })?;
        let named = match &p.around {
            Some(ids) => Some(Arc::new(Asked::of_picks(&own, &picks, ids.clone()).read()?)),
            None => None,
        };
        let options = Options {
            gap_mm: p.gap_mm.unwrap_or(own.prefs.object_distance()),
            may_turn: p.allow_turning,
            earlier: match &named {
                Some(named) => named.on_sheet(),
                None => OnSheet::read(&own, &picks),
            },
        };
        let earlier = options.earlier.clone();
        let taken = !earlier.boxes.is_empty();
        let sheet = sheet::join(&own, &picks, options)?;
        let too_large = too_large(&sheet, &picks);
        if sheet.placed.is_empty() {
            let mut whys: Vec<String> = too_large.into_iter().map(|(_, why)| why).collect();
            if taken && !sheet.left.is_empty() {
                whys.push(NO_ROOM_BESIDE.into());
            }
            return Err(CommandError::Refused(format!(
                "{NOTHING_FITS} {}",
                whys.join(" ")
            )));
        }
        let designs: Vec<CutDesign> = (sheet.placed.iter())
            .map(|(row, count)| CutDesign {
                entry: Some(id_of(row).into()),
                name: picked(&picks, row).entry.name.clone(),
                count: *count,
            })
            .collect();
        let placed: Vec<Value> = (designs.iter())
            .map(|d| json!({ "id": d.entry, "name": d.name, "count": d.count }))
            .collect();
        let left = |row: &Row, count: u32, why: Option<&str>| {
            let name = &picked(&picks, row).entry.name;
            json!({ "id": id_of(row), "name": name, "count": count, "too_large": why })
        };
        let left: Vec<Value> = (sheet.left.iter())
            .map(|(row, count)| left(row, *count, None))
            .chain((too_large.iter()).map(|(p, why)| left(&p.row(), p.count, Some(why))))
            .collect();
        let name = send::job_name(&designs);
        let mut value = send::cut_now(
            session,
            &sheet,
            designs,
            &machine,
            origin,
            named.clone(),
            |s| {
                since.check(s)?;
                match earlier.is_current(s) {
                    true => Ok(()),
                    false => Err(CommandError::Refused(TICKED_MEANWHILE.into())),
                }
            },
        )?;
        value["name"] = json!(name);
        value["placed"] = json!(placed);
        value["left"] = json!(left);
        if let Some(named) = &named {
            value["around"] = named.answer();
        } else if taken || !earlier.missing.is_empty() {
            value["earlier_cuts"] =
                json!({ "distance_mm": earlier.distance_mm, "missing": earlier.missing });
        }
        value["used_mm"] = json!([round3(sheet.used_mm.0), round3(sheet.used_mm.1)]);
        Ok(value)
    })
}

const TICKED_MEANWHILE: &str = "What is set for earlier cuts changed while the designs were packed, so nothing was sent. Cut them together again.";

const NO_ROOM_BESIDE: &str = "I found no room next to the earlier cuts on the sheet. Ask the person to put in a new sheet and say so in FlatCraft.";

/// What a call that packs started from.
struct Since {
    entries: Vec<Entry>,
    /// The newest job then.
    last_job: Option<JobId>,
}

impl Since {
    /// Refused when the person took one of the designs off the list
    /// meanwhile, or sent it to be cut from the window. A job of theirs that
    /// is cancelled or failed does not count.
    fn check(&self, s: &Session) -> Result<(), CommandError> {
        for e in &self.entries {
            let here = s.cut_list.entries().iter().any(|now| now.id == e.id);
            if !here || store::is_gone(&s.config_dir, &e.id) {
                return Err(CommandError::Refused(format!(
                    "The cut list changed while the designs were packed: {} is not on it any more. Nothing was sent. Read the list with cut_list.get and try again.",
                    called(e)
                )));
            }
        }
        for job in s.jobs.jobs() {
            let new = Some(job.id) > self.last_job && job.origin == Origin::User;
            if !new || matches!(job.state, JobState::Cancelled | JobState::Failed(_)) {
                continue;
            }
            let of = |e: &&Entry| {
                let mut designs = job.designs.iter();
                designs.any(|d| d.entry.as_deref() == Some(e.id.0.as_str()))
            };
            if let Some(e) = self.entries.iter().find(of) {
                return Err(CommandError::Refused(format!(
                    "{} was just sent from the window: job {} \"{}\" has it. Nothing was sent. Look at jobs.list, and ask the person before you cut it once more.",
                    called(e),
                    job.id.0,
                    job.name
                )));
            }
        }
        Ok(())
    }
}

/// The machine of `entries`, which `asked` must be when it is given, once it
/// is known that each of them can be cut and with the first one. Says which
/// one cannot.
fn one_machine(
    s: &Session,
    entries: &[(Entry, u32)],
    asked: Option<&str>,
) -> Result<MachineId, CommandError> {
    if let Some(id) = asked {
        let asked = MachineId(id.into());
        let to = (s.machines.get(&asked)).ok_or_else(|| crate::jobs::send::unknown_machine(id))?;
        let other = entries.iter().map(|(e, _)| e);
        let other = other.filter(|e| e.machine.as_ref().is_some_and(|m| *m != asked));
        if let Some(e) = other.into_iter().next() {
            let own = e.machine.as_ref().and_then(|m| s.machines.get(m));
            let own = own.map_or(e.machine_name.as_str(), |m| m.name.as_str());
            return Err(CommandError::Refused(format!(
                "{} is for the machine {own}, not for {}. A design keeps the machine it was put on the list with. Leave machine_id out to cut on {own}, or put the design on the list again with the project set to the other machine.",
                called(e),
                to.name
            )));
        }
    }
    let refused = |e: &Entry, why: String| CommandError::Refused(format!("{}: {why}", called(e)));
    let mut first = None;
    let mut open = None;
    for (e, _) in entries {
        let facts = fits::facts(s, e).map_err(|why| refused(e, why))?;
        // Before what differs: an answer changes that.
        open = open.or_else(|| Some(refused(e, mirror_open(s, e)?)));
        let (_, facts_of_first) = first.get_or_insert((e, facts.clone()));
        if open.is_none()
            && let Some(why) = fits::differs(facts_of_first, &facts)
        {
            return Err(refused(e, why));
        }
    }
    if let Some(open) = open {
        return Err(open);
    }
    let machine = first.and_then(|(e, _)| e.machine.clone());
    machine.ok_or_else(|| CommandError::Refused(fits::NO_MACHINE.into()))
}

/// `entries` with their designs, read from the disk.
fn picks(s: &Session, entries: Vec<(Entry, u32)>) -> Result<Vec<Pick>, CommandError> {
    let read = |(entry, count): (Entry, u32)| {
        let design = store::design(&s.config_dir, &entry.id).map_err(|e| {
            CommandError::Failed(format!("{}: {}", called(&entry), fits::reason(e)))
        })?;
        Ok(Pick {
            entry,
            design: Arc::new(design),
            count,
            recent: false,
        })
    };
    entries.into_iter().map(read).collect()
}

/// The designs that fit on no sheet like this, and why.
fn too_large<'a>(sheet: &Sheet, picks: &'a [Pick]) -> Vec<(&'a Pick, String)> {
    let of = |t: &sheet::TooLarge| {
        let pick = picked(picks, &t.row);
        let mut why = t.text(&pick.entry.name);
        if t.why == NoRoom::TurningOff {
            why.push_str(" Here that is allow_turning.");
        }
        (pick, why)
    };
    sheet.too_large.iter().map(of).collect()
}

/// The pick of a row of the sheet that was made of `picks`.
fn picked<'a>(picks: &'a [Pick], row: &Row) -> &'a Pick {
    let pick = picks.iter().find(|p| p.row() == *row);
    pick.expect("a sheet has only the designs it was made of")
}

fn id_of(row: &Row) -> &str {
    match row {
        Row::Entry(id) => &id.0,
        Row::Recent(id) => id,
    }
}

fn run_cut_together(
    s: &mut Session,
    p: CutTogetherParams,
    origin: Origin,
) -> Result<Value, CommandError> {
    under_lock(s, p, origin, cut_together)
}

command!(
    CutListCutTogether,
    id: "cut_list.cut_together",
    title: "Cut together",
    mutates: false,
    params: CutTogetherParams,
    run: run_cut_together,
    description: "Packs designs of the cut list onto one sheet and sends them as one job to their machine, by the rules of job.send. A piece is a whole design with all its steps and is never taken apart. All entries must have the same machine, mat and settings as the first one; else it is refused and says which entry differs in what. A plotter or the test machine waits at its start check: read it with jobs.get, tell the person what it says, and confirm it with jobs.start only while the person turned on 'Allow agents to start jobs'. Without that the person starts the job at the FlatCraft window, and without a window the call is refused. While nobody has chosen how to mirror a design that is cut from the back it is refused: job.set_mirror in its project, then cut_list.add again, since an entry is a copy. gap_mm and allow_turning count for this job only and never change what the person has set in Jobs. The list does not change either: the entries, their numbers and what the person ticked stay, so tell the person what is in the job before they cut the same once more. When the person switched earlier cuts on for the machine and ticked jobs, the pieces go around what those jobs cut, and the answer has earlier_cuts: {distance_mm, missing: [a ticked job whose place is not known, with the reason]}: tell the person what is missing, the job may lie on it. With around the pieces go around the jobs you name in it instead, for this job only: nothing the person set or ticked changes, and the answer has around: {distance_mm, jobs: [{id, name}] (what it went around)} and no earlier_cuts. A job of another machine, mat or material is refused with the reason, and an unknown id with the ids that can be named (see earlier.get). The check before the cut still goes by what the person ticked, so tell the person to tick these jobs in the window. What does not fit is not cut and never queued: call again with the numbers of left for the next sheet. When nothing fits, or the job cannot be planned, or the person takes one of the designs off the list or cuts it meanwhile, it is an error with the reason and nothing is queued. When you got no answer, look at jobs.list before you call again: the job may be there. Returns what job.send returns for this machine (job_id, state, and check while it waits, or files, bytes_sent and cut_log_entry of a machine that writes files; warnings: [text] when there is something to watch out for, tell the person), with name (of the job), placed: [{id, name, count}] (the pieces in the job), left: [{id, name, count, too_large (null: it fits on another sheet, or why it fits on none and what to do)}] and used_mm: [width, height] (the size of what is cut).",
);

#[cfg(test)]
mod tests {
    use super::*;

    /// The parameters of a call are what the window has as its defaults: the
    /// gap is the distance of the settings in both.
    #[test]
    fn the_defaults_are_those_of_the_window() {
        let p: CutTogetherParams = super::super::parse(json!({ "entries": [] })).unwrap();
        let prefs = crate::prefs::Preferences::default();
        assert_eq!((p.gap_mm, prefs.cut_list_gap_mm), (None, None));
        assert_eq!(p.allow_turning, prefs.cut_list_turn);
    }

    /// Only the folder itself is FlatCraft's own, not one beside it whose
    /// name begins the same.
    #[test]
    fn a_folder_beside_the_own_one_keeps_its_name() {
        let dir = tempfile::tempdir().unwrap();
        // On the Mac this one has another name when it is resolved.
        let config = dir.path().join("FlatCraft");
        std::fs::create_dir(&config).unwrap();
        for at in [config.clone(), config.canonicalize().unwrap()] {
            let own = at.display();
            let less = |text: String| without_folder(&text, &config);
            let beside = format!("{own}-old{MAIN_SEPARATOR}a, {own}2, {own}_b and {own}.bak: no");
            assert_eq!(less(beside.clone()), beside);
            assert_eq!(
                less(format!("{own}{MAIN_SEPARATOR}cut-list: no")),
                "cut-list: no"
            );
            for end in [": no", " is full", ". Try again", ", so", "'", ""] {
                let told = less(format!("'{own}{end}"));
                assert_eq!(told, format!("'FlatCraft's own folder{end}"));
            }
        }
    }
}
