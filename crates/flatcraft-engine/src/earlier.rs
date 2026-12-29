//! What is already cut on the sheet that lies on the mat now, as the person
//! says: per machine, mat, material and its colour the jobs they ticked, the
//! distance a new job keeps from them, and where those jobs cut ("ghosts", from
//! [`crate::outlines`]).
//!
//! It is remembered with the machine on this computer
//! ([`crate::machines::Remembered::earlier`]): never in a project, and no
//! undo. FlatCraft cannot see the mat, so only the person ticks, with one
//! exception: a job that is cut while this is on is ticked for the next one
//! ([`tick`]). No registry command changes any of it.
//!
//! [`key`] says which sheet a design is for, [`sheet`] what is remembered of
//! it. Both are cheap. [`Look`] is a copy of what is needed to read the
//! files; reading is slow: never on the UI thread or under the session lock.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use flatcraft_core::colour;
use flatcraft_core::document::{Document, Object, Step, Tool};
use flatcraft_path::ToolpathKind;
use kurbo::{Point, Rect};
use serde::{Deserialize, Deserializer, Serialize};

use crate::commands::effective_media;
use crate::cut_list::fits::reason;
use crate::cut_list::sheet::GAP_MM;
use crate::cutlog::{CutEntry, CutLog, JobEnd, LoggedStep};
use crate::jobs::StepState;
use crate::jobs::state::FrozenJob;
use crate::jobs::stored::Unusable;
use crate::machine_tools::MACHINE_GONE;
use crate::machines::{self, MachineId, MachineKind, Machines};
use crate::machines_problem::ReadError;
use crate::outlines::{self, Outline, OutlineMedia, OutlinePath, OutlineStep};
use crate::session::Session;
use crate::steps::CutFrom;

/// The distance a new job keeps from an earlier cut until the person changes
/// it, mm. The range is that of the cut list ([`GAP_MM`]).
pub const DISTANCE_MM: f64 = 5.0;

/// Why it cannot be on for a roll.
pub const ON_A_ROLL: &str = "Only for mats so far. On a roll the start point moves with every job.";
/// Why it cannot be on for a file, a simulator or a preset without a machine.
pub const ONLY_A_PLOTTER: &str =
    "Only for a plotter on USB. FlatCraft never sees what a file or a simulator cuts.";
/// Which jobs [`Look::offers`] knows, for the person who misses one.
pub const SINCE: &str = "Jobs count from FlatCraft 0.6.0 on. Older ones kept no outline.";

/// Jobs whose place is not known are offered only among so many of the newest
/// cuts of all sheets, and when they are ticked.
pub const NEWEST_WITHOUT_OUTLINE: usize = 100;

const NO_OUTLINE: &str = "FlatCraft has no outline of it.";
const DAMAGED: &str = "The file with its outline is damaged.";
const NEWER: &str = "A newer FlatCraft saved its outline.";
const DELETED: &str = "It was deleted from the journal, and its outline with it.";
const ANOTHER_SHEET: &str =
    "It was not cut on this machine, mat and material, or in another colour.";

/// Which sheet is meant: FlatCraft tells sheets apart by nothing else. Two
/// colours that look the same ([`colour::same`]) are one sheet, as in the
/// start check.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SheetKey {
    pub machine: MachineId,
    pub mat_id: String,
    pub material_id: String,
    /// The material colour of the step; `None` (not set) is a value of its
    /// own.
    pub colour: Option<[u8; 3]>,
}

/// What is remembered of one sheet of a machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sheet {
    pub mat_id: String,
    pub material_id: String,
    /// As [`SheetKey::colour`].
    #[serde(skip_serializing_if = "Option::is_none", with = "colour::hex_opt")]
    pub colour: Option<[u8; 3]>,
    pub on: bool,
    /// The ticked jobs, as [`Offer::id`] names them. They stay while it is
    /// off.
    pub jobs: Vec<String>,
    /// Always in [`GAP_MM`].
    #[serde(deserialize_with = "distance")]
    pub distance_mm: f64,
}

impl Default for Sheet {
    fn default() -> Self {
        Self {
            mat_id: String::new(),
            material_id: String::new(),
            colour: None,
            on: false,
            jobs: Vec::new(),
            distance_mm: DISTANCE_MM,
        }
    }
}

/// Anybody can edit the file.
fn distance<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let mm = f64::deserialize(d)?;
    Ok(if GAP_MM.contains(&mm) {
        mm
    } else {
        DISTANCE_MM
    })
}

impl Sheet {
    fn of(key: &SheetKey) -> Self {
        Self {
            mat_id: key.mat_id.clone(),
            material_id: key.material_id.clone(),
            colour: key.colour,
            ..Self::default()
        }
    }

    /// It says nothing that has to be kept.
    fn is_blank(&self) -> bool {
        !self.on && self.jobs.is_empty() && self.distance_mm == DISTANCE_MM
    }
}

/// The one of `sheets` for this mat, material and colour: the very colour
/// counts before one that looks the same.
fn find(
    sheets: &[Sheet],
    mat_id: &str,
    material_id: &str,
    colour: Option<[u8; 3]>,
) -> Option<usize> {
    let by = |fits: &dyn Fn(&Sheet) -> bool| {
        (sheets.iter()).position(|e| e.mat_id == mat_id && e.material_id == material_id && fits(e))
    };
    by(&|e| e.colour == colour).or_else(|| by(&|e| same_colour(e.colour, colour)))
}

fn find_key(sheets: &[Sheet], key: &SheetKey) -> Option<usize> {
    find(sheets, &key.mat_id, &key.material_id, key.colour)
}

fn same_colour(a: Option<[u8; 3]>, b: Option<[u8; 3]>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => colour::same(a, b),
        (a, b) => a == b,
    }
}

/// An earlier job the person can tick: one sheet of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    /// What [`set_jobs`] takes: the entry id, with `#2` for the second sheet
    /// of a job that cut this material and colour on several.
    pub id: String,
    /// The id of its entry in the cut log, with the picture.
    pub entry: String,
    /// "Rocket", or "Rocket, sheet 2 of 3".
    pub name: String,
    /// When it ended, RFC 3339 UTC.
    pub date: String,
    pub end: JobEnd,
    /// Why it cannot be used, in a sentence.
    pub usable: Result<(), String>,
}

/// Where the ticked jobs cut, in mat mm as the plotter cut it: a mirrored job
/// lies here as it is on the sheet, not as Layout had it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ghosts {
    /// Every line once. A closed one ends where it begins.
    pub rings: Vec<Vec<Point>>,
    /// The room that is taken, one box for each piece, without the distance.
    /// None lies inside another one.
    pub boxes: Vec<Rect>,
    /// What to tell the person of each ticked job whose place is not known.
    pub missing: Vec<String>,
}

// ------------------------------------------------------------ what is remembered

/// The sheet of the active step of the active design, or why there is none:
/// then nothing can be on, and the window says this.
pub fn key(s: &Session) -> Result<SheetKey, String> {
    let doc = &s.doc().document;
    let to = s.destination(s.doc().id()).map_err(reason)?;
    let machine = to
        .machine
        .filter(|_| machines::kind(&to.plotter) == MachineKind::Usb)
        .ok_or(ONLY_A_PLOTTER)?;
    let (mat, _) = effective_media(&to.plotter, &doc.job).map_err(reason)?;
    if mat.is_roll() {
        return Err(ON_A_ROLL.into());
    }
    let step = doc.job.step(doc.active_step()).unwrap_or(doc.job.primary());
    Ok(SheetKey {
        machine: machine.id,
        mat_id: mat.id.clone(),
        material_id: step.material_id.clone(),
        colour: sheet_colour(doc, step),
    })
}

/// The colour of the sheet `step` of the design works on. That of a pen step
/// is the colour of its pen, so the blade steps on the same sheet say it.
fn sheet_colour(doc: &Document, step: &Step) -> Option<[u8; 3]> {
    if step.tool == Tool::Blade {
        return step.material_colour;
    }
    // The job leaves out an empty step, and its "Mat stays loaded" with it.
    let cuts = |s: &Step| {
        let own = |o: &Object| o.step == s.id && o.cut_enabled && o.bridge.is_none();
        s.id == step.id || doc.objects.iter().any(own)
    };
    let steps: Vec<&Step> = doc.job.steps.iter().filter(|s| cuts(s)).collect();
    let numbers = sheet_numbers(steps.iter().map(|s| s.mat_stays_loaded));
    let all: Vec<(usize, CutFrom)> = (numbers.into_iter())
        .zip(steps.iter().map(|s| CutFrom::from(*s)))
        .collect();
    let at = steps.iter().position(|s| s.id == step.id)?;
    colour_at(&all, at)
}

/// What is remembered of the sheet `key`; off and without jobs when nothing
/// is.
pub fn sheet(s: &Session, key: &SheetKey) -> Sheet {
    let machine = s.machines.get(&key.machine);
    let sheets = machine.map_or(&[][..], |m| &m.remembered.earlier);
    let known = find_key(sheets, key).map(|i| sheets[i].clone());
    known.unwrap_or_else(|| Sheet::of(key))
}

/// Switches it on or off for the sheet `key`. The ticks stay.
pub fn set(s: &mut Session, key: &SheetKey, on: bool) -> Result<(), String> {
    change(s, key, |sheet| sheet.on = on)
}

/// Ticks the jobs `ids` ([`Offer::id`]) and no others.
pub fn set_jobs(s: &mut Session, key: &SheetKey, ids: &[String]) -> Result<(), String> {
    change(s, key, |sheet| {
        let mut seen = HashSet::new();
        sheet.jobs = ids.iter().filter(|id| seen.insert(*id)).cloned().collect();
    })
}

/// How far a new job stays away from the ticked ones.
pub fn set_distance(s: &mut Session, key: &SheetKey, mm: f64) -> Result<(), String> {
    if !GAP_MM.contains(&mm) {
        return Err("The distance must be from 0 to 100 mm.".into());
    }
    change(s, key, |sheet| sheet.distance_mm = mm)
}

/// A new sheet lies on the mat: nothing is ticked. It stays on, with its
/// distance.
pub fn new_sheet(s: &mut Session, key: &SheetKey) -> Result<(), String> {
    set_jobs(s, key, &[])
}

/// Changes the sheet as the file has it now, so two windows lose nothing. A
/// change that cannot be written is not made.
fn change(s: &mut Session, key: &SheetKey, change: impl FnOnce(&mut Sheet)) -> Result<(), String> {
    let mut before = None;
    let changed = Machines::try_update(&s.config_dir, &s.machines, |all| {
        before = Some(all.clone());
        let machine = all.list.iter_mut().find(|m| m.id == key.machine);
        let sheets = &mut machine.ok_or(MACHINE_GONE)?.remembered.earlier;
        let known = find_key(sheets, key);
        let mut sheet = known.map_or_else(|| Sheet::of(key), |i| sheets.remove(i));
        change(&mut sheet);
        // What says nothing is not kept.
        if !sheet.is_blank() {
            sheets.insert(known.unwrap_or(sheets.len()), sheet);
        }
        Ok::<_, &str>(())
    });
    match changed {
        Ok(((), fresh, Ok(()))) => {
            s.take_machines(fresh);
            Ok(())
        }
        Ok(((), fresh, Err(e))) => {
            s.take_machines(before.unwrap_or(fresh));
            Err(format!("The machines could not be saved: {e}"))
        }
        Err((why, fresh)) => {
            s.take_machines(fresh);
            Err(why.into())
        }
    }
}

// ---------------------------------------------------------------- several sheets

/// The number of the sheet each step was cut on, from 0; `stays`: whether the
/// mat stayed loaded after it. A new sheet begins when the mat came out.
fn sheet_numbers(stays: impl Iterator<Item = bool>) -> Vec<usize> {
    let mut now = 0;
    let number = |stays: bool| {
        let own = now;
        now += usize::from(!stays);
        own
    };
    stays.map(number).collect()
}

/// The colour of the sheet that the step `at` was cut on; each step with the
/// number of its sheet. For a pen that of the next blade step on this sheet
/// and material, else of the last one before.
fn colour_at(steps: &[(usize, CutFrom)], at: usize) -> Option<[u8; 3]> {
    let (sheet, own) = &steps[at];
    if own.tool == Tool::Blade {
        return own.material_colour;
    }
    let blade = |(n, s): &&(usize, CutFrom)| {
        n == sheet && s.tool == Tool::Blade && s.material_id == own.material_id
    };
    let before = || steps[..at].iter().rev().find(blade);
    let blade = steps[at..].iter().find(blade).or_else(before);
    blade.and_then(|(_, s)| s.material_colour)
}

/// What a step of a job says about its sheet.
#[derive(Debug, Clone, PartialEq)]
struct Part {
    /// From 0.
    sheet: usize,
    material_id: String,
    /// `None`: nobody knows it any more, so it may be any.
    colour: Option<Option<[u8; 3]>>,
    /// Something was cut on this sheet, by this step or another one.
    begun: bool,
}

impl Part {
    fn is_on(&self, material_id: &str, colour: Option<[u8; 3]>) -> bool {
        self.material_id == material_id && self.colour.is_none_or(|c| same_colour(c, colour))
    }
}

/// The parts of a job with these steps: where each was cut from, whether the
/// mat stayed loaded after it, and how it ended.
fn parts_of<'a>(steps: impl Iterator<Item = (CutFrom<'a>, bool, StepState)>) -> Vec<Part> {
    let steps: Vec<_> = steps.collect();
    let numbers = sheet_numbers(steps.iter().map(|(_, stays, _)| *stays));
    let begun: HashSet<usize> = (steps.iter().zip(&numbers))
        .filter(|((.., state), _)| *state != StepState::Pending)
        .map(|(_, n)| *n)
        .collect();
    let all: Vec<(usize, CutFrom)> = (numbers.into_iter())
        .zip(steps.into_iter().map(|(from, ..)| from))
        .collect();
    let part = |(i, (sheet, from)): (usize, &(usize, CutFrom))| Part {
        sheet: *sheet,
        material_id: from.material_id.to_string(),
        colour: Some(colour_at(&all, i)),
        begun: begun.contains(sheet),
    };
    all.iter().enumerate().map(part).collect()
}

/// The sheets of this material and colour that the job `entry` began: the id
/// of each ([`Offer::id`]) and what follows the name when the job has several
/// of them.
fn sheets_of(
    entry: &str,
    parts: &[Part],
    material_id: &str,
    colour: Option<[u8; 3]>,
) -> Vec<(String, String)> {
    let all = parts.last().map_or(0, |last| last.sheet + 1);
    let own = parts.iter().filter(|p| p.is_on(material_id, colour));
    let mut own: Vec<(usize, bool)> = own.map(|p| (p.sheet + 1, p.begun)).collect();
    own.dedup();
    let several = own.len() > 1;
    (own.into_iter().filter(|(_, begun)| *begun))
        .map(|(n, _)| match several {
            true => (format!("{entry}#{n}"), format!(", sheet {n} of {all}")),
            false => (entry.to_string(), String::new()),
        })
        .collect()
}

/// The entry id in the id of an [`Offer`]. No entry id has a `#`.
fn entry_of(id: &str) -> &str {
    id.split_once('#').map_or(id, |(entry, _)| entry)
}

// -------------------------------------------------------------- when a job is cut

/// Ticks the job `entry_id`, which just ended on its plotter with its steps in
/// `states`, on every sheet it cut where this is on. When it cut several
/// sheets of one material and colour, the last one it began lies there now:
/// only that is ticked, and what was ticked before is on a sheet that is off
/// the mat. Only a warning when it fails.
pub(crate) fn tick(config_dir: &Path, job: &FrozenJob, entry_id: &str, states: &[StepState]) {
    outlines::guarded(|| {
        let all = match Machines::read(config_dir) {
            Ok(all) => all,
            Err(e) => {
                say_on_stderr!("warning: the job is not ticked as an earlier cut: {e}");
                return;
            }
        };
        let parts = parts_of(job.steps.iter().enumerate().map(|(i, s)| {
            let state = states.get(i).copied().unwrap_or(StepState::Done);
            ((&s.step).into(), s.step.mat_stays_loaded, state)
        }));
        // Off, as for most jobs: nothing is written.
        if !tick_in(&mut all.clone(), job, entry_id, &parts) {
            return;
        }
        let (_, written) = Machines::update(config_dir, &all, |all| {
            tick_in(all, job, entry_id, &parts);
        });
        if let Err(e) = written {
            say_on_stderr!("warning: the job is not ticked as an earlier cut: {e}");
        }
    });
}

/// Whether a tick changed.
fn tick_in(all: &mut Machines, job: &FrozenJob, entry_id: &str, parts: &[Part]) -> bool {
    let Some(m) = all.list.iter_mut().find(|m| m.id == job.machine) else {
        return false;
    };
    let sheets = &mut m.remembered.earlier;
    let on: BTreeSet<usize> = (parts.iter())
        .filter_map(|p| find(sheets, &job.mat_id, &p.material_id, p.colour.flatten()))
        .filter(|i| sheets[*i].on)
        .collect();
    let mut any = false;
    for i in on {
        let sheet = &mut sheets[i];
        let mut ids = sheets_of(entry_id, parts, &sheet.material_id, sheet.colour);
        if ids.len() > 1 {
            sheet.jobs.clear();
        }
        if let Some((last, _)) = ids.pop()
            && !sheet.jobs.contains(&last)
        {
            sheet.jobs.push(last);
            any = true;
        }
    }
    any
}

/// The entry ids of all jobs that are ticked on any sheet of any machine, as
/// the file has them now; `None` when it cannot be read.
pub(crate) fn ticked(config_dir: &Path) -> Option<Vec<String>> {
    let all = match Machines::read_checked(config_dir) {
        Ok(all) => all,
        Err(ReadError::Missing(_)) => return Some(Vec::new()),
        Err(_) => return None,
    };
    let sheets = all.list.iter().flat_map(|m| &m.remembered.earlier);
    let jobs = sheets.flat_map(|sheet| &sheet.jobs);
    Some(jobs.map(|id| entry_of(id).to_string()).collect())
}

// --------------------------------------------------------------------- reading

/// Everything needed to read the files of a sheet, taken under the session
/// lock ([`Look::of`]) and used without it.
#[derive(Debug, Clone)]
pub struct Look {
    pub key: SheetKey,
    pub sheet: Sheet,
    config_dir: PathBuf,
    log: Arc<CutLog>,
}

/// The jobs that may lie on the sheet of the active design, newest first;
/// none when it has none ([`key`]). Slow, and it takes the session lock only
/// for a moment: call it without the lock.
pub fn offers(session: &Mutex<Session>) -> Vec<Offer> {
    look(session).map_or_else(Vec::new, |look| look.offers())
}

/// Where the ticked jobs of the sheet of the active design cut; nothing while
/// it is off. Slow, as [`offers`].
pub fn ghosts(session: &Mutex<Session>) -> Ghosts {
    look(session).map_or_else(Ghosts::default, |look| look.ghosts())
}

fn look(session: &Mutex<Session>) -> Option<Look> {
    let s = session.lock().unwrap_or_else(PoisonError::into_inner);
    Look::of(&s).ok()
}

impl Look {
    /// For the sheet of the active design; the error is that of [`key`].
    pub fn of(s: &Session) -> Result<Self, String> {
        let key = key(s)?;
        Ok(Self {
            sheet: sheet(s, &key),
            key,
            config_dir: s.config_dir.clone(),
            log: s.cut_log(),
        })
    }

    /// See [`offers`]. Those without a usable outline are left out when they
    /// are older than [`NEWEST_WITHOUT_OUTLINE`] cuts and not ticked.
    pub fn offers(&self) -> Vec<Offer> {
        let here = |e: &CutEntry| {
            e.machine_id.as_ref() == Some(&self.key.machine)
                && e.mat_id == self.key.mat_id
                && (e.steps.iter()).any(|s| s.material_id == self.key.material_id)
        };
        let ticked: HashSet<&str> = self.sheet.jobs.iter().map(|id| entry_of(id)).collect();
        let cuts = self.log.entries.iter().rev();
        cuts.filter(|e| e.reached_plotter() == Some(true))
            .enumerate()
            .filter(|(_, e)| here(e))
            .flat_map(|(age, e)| {
                let also_dimmed = age < NEWEST_WITHOUT_OUTLINE || ticked.contains(e.id.as_str());
                let offers = self.offers_of(e).into_iter();
                offers.filter(move |o| also_dimmed || o.usable.is_ok())
            })
            .collect()
    }

    fn offers_of(&self, e: &CutEntry) -> Vec<Offer> {
        let offer = |id: String, which: &str, usable| Offer {
            id,
            entry: e.id.clone(),
            name: format!("{}{which}", e.document),
            date: e.date.clone(),
            end: e.end.clone().unwrap_or(JobEnd::Done),
            usable,
        };
        let (material, colour) = (&self.key.material_id, self.key.colour);
        match self.outline(&e.id) {
            Ok(o) => sheets_of(&e.id, &self.parts(&e.id, &o), material, colour)
                .into_iter()
                .map(|(id, which)| offer(id, &which, Ok(())))
                .collect(),
            // Only the outline knows which steps shared a sheet: here each
            // step counts for itself, and a pen may have drawn on any.
            Err(why) => {
                let steps = e.steps.iter().map(|s| (from(s), true, s.state));
                let begun = (parts_of(steps).iter().zip(&e.steps))
                    .any(|(p, s)| p.is_on(material, colour) && s.state != StepState::Pending);
                let offer = begun.then(|| offer(e.id.clone(), "", Err(why.into())));
                offer.into_iter().collect()
            }
        }
    }

    /// See [`ghosts`].
    pub fn ghosts(&self) -> Ghosts {
        match self.sheet.on {
            true => self.ghosts_of(&self.sheet.jobs),
            false => Ghosts::default(),
        }
    }

    /// Where the jobs `ids` ([`Offer::id`]) cut on this sheet, whether they
    /// are ticked or not.
    pub fn ghosts_of(&self, ids: &[String]) -> Ghosts {
        let mut read: HashMap<&str, Result<Outline, &str>> = HashMap::new();
        let mut told = HashSet::new();
        let mut drawn = HashSet::new();
        let mut ghosts = Ghosts::default();
        let mut boxes = Vec::new();
        for id in ids {
            let entry = entry_of(id);
            let outline = (read.entry(entry)).or_insert_with(|| self.outline(entry));
            let paths = (outline.as_ref().map_err(|why| *why))
                .and_then(|o| self.paths(o, id).ok_or(ANOTHER_SHEET));
            match paths {
                Ok(paths) => {
                    boxes.extend(boxes_of(&paths));
                    let rings = paths.iter().map(|p| ring(p));
                    ghosts
                        .rings
                        .extend(rings.filter(|r| drawn.insert(whole(r))));
                }
                Err(why) if told.insert(entry) => {
                    ghosts.missing.push(format!("{}: {why}", self.name(entry)));
                }
                Err(_) => {}
            }
        }
        ghosts.boxes = outer(boxes);
        ghosts
    }

    /// The outline of the job `entry`, or why there is none for this sheet.
    fn outline(&self, entry: &str) -> Result<Outline, &'static str> {
        if self.log.removed.contains(entry) {
            return Err(DELETED);
        }
        let o = outlines::read(&self.config_dir, entry).map_err(|e| match e {
            Unusable::Missing => NO_OUTLINE,
            Unusable::Newer => NEWER,
            Unusable::Damaged | Unusable::TooBig => DAMAGED,
        })?;
        let here = o.machine_id == self.key.machine
            && o.mat_id == self.key.mat_id
            && o.media == OutlineMedia::Mat;
        here.then_some(o).ok_or(ANOTHER_SHEET)
    }

    /// The parts of the job `entry` with the outline `o`. The cut log knows
    /// the colours and how each step ended; without its entry (in an archive)
    /// every colour may be the right one and every step was begun.
    fn parts(&self, entry: &str, o: &Outline) -> Vec<Part> {
        let logged = self.log.get(entry).map(|e| &e.steps);
        if let Some(steps) = logged.filter(|steps| steps.len() == o.steps.len()) {
            let both = steps.iter().zip(&o.steps);
            return parts_of(both.map(|(s, o)| (from(s), o.mat_stays_loaded, s.state)));
        }
        let numbers = sheet_numbers(o.steps.iter().map(|s| s.mat_stays_loaded));
        let part = |(sheet, s): (usize, &OutlineStep)| Part {
            sheet,
            material_id: s.material_id.clone(),
            colour: None,
            begun: true,
        };
        numbers.into_iter().zip(&o.steps).map(part).collect()
    }

    /// The lines of `o` on the sheet that `id` names; on all of its sheets of
    /// this material and colour when it names none. `None` when the job began
    /// no such sheet.
    fn paths<'o>(&self, o: &'o Outline, id: &str) -> Option<Vec<&'o OutlinePath>> {
        let only: Option<usize> = match id.split_once('#') {
            Some((_, n)) => Some(n.parse().ok()?),
            None => None,
        };
        let on_it: Vec<bool> = (self.parts(entry_of(id), o).iter())
            .map(|p| {
                p.begun
                    && p.is_on(&self.key.material_id, self.key.colour)
                    && only.is_none_or(|n| p.sheet + 1 == n)
            })
            .collect();
        (on_it.contains(&true)).then(|| o.paths.iter().filter(|p| on_it[p.step]).collect())
    }

    fn name(&self, entry: &str) -> &str {
        let gone = || self.log.removed_entries.iter().find(|e| e.id == entry);
        let known = self.log.get(entry).or_else(gone);
        known.map_or("An earlier job", |e| &e.document)
    }
}

fn from(s: &LoggedStep) -> CutFrom<'_> {
    CutFrom {
        tool: s.tool,
        material_id: &s.material_id,
        material_colour: s.material_colour,
    }
}

/// The line `p` with its end at its beginning when it is closed.
fn ring(p: &OutlinePath) -> Vec<Point> {
    let mut points = p.points_mm.clone();
    if p.closed && points.first() != points.last() {
        points.push(points[0]);
    }
    points
}

/// A line in whole micrometres, as the file has it, to know it again.
fn whole(ring: &[Point]) -> Vec<(i64, i64)> {
    let um = |mm: f64| (mm * 1000.0).round() as i64;
    ring.iter().map(|p| (um(p.x), um(p.y))).collect()
}

/// The boxes of one job: what each object cuts together. A weeding line and
/// the warm-up cut belong to none and have their own.
fn boxes_of(paths: &[&OutlinePath]) -> Vec<Rect> {
    let mut objects: HashMap<u64, Rect> = HashMap::new();
    let mut boxes = Vec::new();
    for p in paths {
        let first = Rect::from_points(p.points_mm[0], p.points_mm[0]);
        let own = p.points_mm.iter().fold(first, |b, p| b.union_pt(*p));
        match p.kind {
            ToolpathKind::Cut => {
                let all = objects.entry(p.object).or_insert(own);
                *all = all.union(own);
            }
            ToolpathKind::Weed | ToolpathKind::Alignment => boxes.push(own),
        }
    }
    boxes.extend(objects.into_values());
    boxes
}

/// `boxes` without those that lie inside another one, in reading order.
fn outer(mut boxes: Vec<Rect>) -> Vec<Rect> {
    // A box around another one is never the smaller one of the two.
    let size = |b: &Rect| b.width() + b.height();
    boxes.sort_by(|a, b| size(b).total_cmp(&size(a)));
    let mut kept: Vec<Rect> = Vec::new();
    for b in boxes {
        let around = |k: &Rect| k.x0 <= b.x0 && k.y0 <= b.y0 && k.x1 >= b.x1 && k.y1 >= b.y1;
        if !kept.iter().any(around) {
            kept.push(b);
        }
    }
    let place = |b: &Rect| [b.y0, b.x0, b.y1, b.x1];
    kept.sort_by(|a, b| {
        let mut both = place(a).into_iter().zip(place(b));
        let first = both.find_map(|(a, b)| Some(a.total_cmp(&b)).filter(|o| o.is_ne()));
        first.unwrap_or(std::cmp::Ordering::Equal)
    });
    kept
}
