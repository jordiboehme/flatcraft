//! What is already cut on the sheet that lies on the mat now, as the person
//! says: per machine whether this is on and the distance a new job keeps, per
//! mat, material and its colour the jobs they ticked, and where those jobs cut
//! ("ghosts", from [`crate::outlines`]).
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
//! [`around`] places a new job next to the earlier ones.
//!
//! When the grid of a mat starts elsewhere than before, because a value of the
//! mat or of the plotter changed, what is ticked on it lies elsewhere too. Then
//! the ticks do not count ([`Sheet::moved`]) and are gone at the next change
//! ([`start`]).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use flatcraft_core::colour;
use flatcraft_core::document::{Document, JobSettings, Object, Step, Tool};
use flatcraft_device::ProfileStore;
use flatcraft_path::ToolpathKind;
use kurbo::{Point, Rect};
use serde::{Deserialize, Deserializer, Serialize};

use crate::commands::effective_media;
use crate::cut_list::fits::reason;
use crate::cut_list::sheet::GAP_MM;
use crate::cutgeom::Traced;
use crate::cutlog::{self, CutEntry, CutLog, JobEnd, LoggedStep};
use crate::destination::Destination;
use crate::jobs::StepState;
use crate::jobs::state::FrozenJob;
use crate::jobs::stored::Unusable;
use crate::machine_tools::MACHINE_GONE;
use crate::machines::{self, MachineId, MachineKind, Machines};
use crate::machines_problem::ReadError;
use crate::offset::links;
use crate::outlines::{self, Outline, OutlineMedia, OutlinePath, OutlineStep};
use crate::session::Session;
use crate::steps::{CutFrom, surely_another_sheet};
use start::{Folders, Starts};

pub mod ahead;
pub mod around;
pub mod start;

pub use around::{Known, Placed, PlacedNext, Reading, catch_up, hand_in, known, may_read, place};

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
/// Of a job whose mat lay elsewhere in the plotter.
pub const BEFORE: &str = "It was cut before this mat was lined up.";
/// The ticks of a sheet do not count any more ([`Sheet::moved`]).
pub const MOVED: &str =
    "This mat was lined up again. Earlier cuts lie elsewhere now, so I unticked them.";
/// The mat was lined up between [`Look::pick`] and [`set_jobs`].
const MOVED_MEANWHILE: &str =
    "This mat was lined up just now, so nothing was ticked. Pick the jobs again.";
/// Of a job that waited while its mat was lined up.
const WAITED: &str = "This job was made before this mat was lined up, so it lies elsewhere than a new job would. I did not tick it as an earlier cut. Keep clear of it yourself, or take a new sheet.";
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
    /// The colour of the sheet the step is cut from; `None`: no step on this
    /// load of the mat says one. That sheet has ticks of its own, and the jobs
    /// of every colour ([`may_be`]).
    pub colour: Option<[u8; 3]>,
}

/// What is remembered of a machine: the switch and the distance are the same
/// for all its sheets, each sheet has its own ticks.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Earlier {
    pub on: bool,
    /// How far a new job stays away, always in [`GAP_MM`]. `None`: the person
    /// typed none for this machine, so it is the distance between objects of
    /// the settings.
    #[serde(deserialize_with = "distance", skip_serializing_if = "Option::is_none")]
    pub distance_mm: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sheets: Vec<Ticks>,
}

/// The ticked jobs of one sheet of a machine.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ticks {
    pub mat_id: String,
    pub material_id: String,
    /// As [`SheetKey::colour`].
    #[serde(skip_serializing_if = "Option::is_none", with = "colour::hex_opt")]
    pub colour: Option<[u8; 3]>,
    /// Where the grid of the mat started when they were ticked, mm. When it
    /// starts elsewhere now, they do not count. `None`: where the preset has
    /// it, as in 0.6.0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_mm: Option<[f64; 2]>,
    /// As [`Offer::id`] names them.
    pub jobs: Vec<String>,
    /// Only on the sheet without a colour: the jobs that were ticked here and
    /// cut without one, so a sheet of any colour begins with them
    /// ([`Earlier::begins`]). Only the person takes one out: when the mat came
    /// out for a new sheet it leaves `jobs` and stays here, since the sheet of
    /// a colour to come may still be the old one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub any_colour: Vec<String>,
}

/// One sheet of a machine, with what the machine says for all of them.
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    pub mat_id: String,
    pub material_id: String,
    /// As [`SheetKey::colour`].
    pub colour: Option<[u8; 3]>,
    /// Of the machine.
    pub on: bool,
    /// The ticked jobs, as [`Offer::id`] names them. They stay while it is
    /// off.
    pub jobs: Vec<String>,
    /// Others were ticked, and the mat was lined up since: they lie elsewhere
    /// now, so they are not among `jobs`, and the next change of the sheet
    /// forgets them. The person has to be told ([`MOVED`]).
    pub moved: bool,
    /// Of the machine, always in [`GAP_MM`].
    pub distance_mm: f64,
}

/// Anybody can edit the file.
fn distance<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    Ok(Some(f64::deserialize(d)?).filter(|mm| GAP_MM.contains(mm)))
}

impl Earlier {
    /// Nothing has to be kept.
    pub(crate) fn is_blank(&self) -> bool {
        *self == Self::default()
    }

    /// The ticks of a sheet nobody said anything about yet: the jobs that may
    /// lie on it, from the sheets that are remembered. A sheet with a colour
    /// begins with those cut without one, and the sheet without a colour with
    /// those of every colour. Those that do not count any more are left out;
    /// whether there were any.
    fn begins(
        &self,
        mat_id: &str,
        material_id: &str,
        colour: Option<[u8; 3]>,
        starts: &Starts,
    ) -> (Ticks, bool) {
        let mut seen = HashSet::new();
        let (mut jobs, mut moved) = (Vec::new(), false);
        let sheets = self.sheets.iter();
        for e in sheets.filter(|e| e.mat_id == mat_id && e.material_id == material_id) {
            let own = match colour {
                Some(_) => &e.any_colour,
                None => &e.jobs,
            };
            if !starts.is_now(e.start_mm) {
                moved |= !own.is_empty();
                continue;
            }
            jobs.extend(own.iter().filter(|id| seen.insert(*id)).cloned());
        }
        let ticks = Ticks {
            mat_id: mat_id.into(),
            material_id: material_id.into(),
            colour,
            start_mm: starts.now,
            jobs,
            any_colour: Vec::new(),
        };
        (ticks, moved)
    }

    /// The ticks of the sheet `key` that count, and whether others do not any
    /// more.
    fn ticks(&self, key: &SheetKey, starts: &Starts) -> (Ticks, bool) {
        let Some(i) = find_key(&self.sheets, key) else {
            return self.begins(&key.mat_id, &key.material_id, key.colour, starts);
        };
        let mut ticks = self.sheets[i].clone();
        let moved = ticks.follow(starts);
        (ticks, moved)
    }

    /// Remembers `ticks` for the sheet `key`. A sheet without ticks is kept
    /// only when it would begin with some.
    fn set_ticks(&mut self, key: &SheetKey, mut ticks: Ticks, starts: &Starts) {
        let known = find_key(&self.sheets, key);
        let (was, moved) = self.ticks(key, starts);
        if ticks == was && !moved {
            return;
        }
        if let Some(i) = known {
            self.sheets.remove(i);
        }
        let (begins, others) = self.begins(&key.mat_id, &key.material_id, key.colour, starts);
        let says = !ticks.jobs.is_empty() || !ticks.any_colour.is_empty();
        if says || !begins.jobs.is_empty() || others {
            ticks.start_mm = starts.meant(ticks.start_mm);
            self.sheets
                .insert(known.unwrap_or(self.sheets.len()), ticks);
        }
    }
}

impl Ticks {
    /// Lets go what does not count any more; whether a tick was among it.
    fn follow(&mut self, starts: &Starts) -> bool {
        if starts.is_now(self.start_mm) {
            return false;
        }
        self.start_mm = starts.now;
        self.any_colour.clear();
        !std::mem::take(&mut self.jobs).is_empty()
    }
}

/// The one of `sheets` for this mat, material and colour: the very colour
/// counts before one that looks the same.
fn find(
    sheets: &[Ticks],
    mat_id: &str,
    material_id: &str,
    colour: Option<[u8; 3]>,
) -> Option<usize> {
    let by = |fits: &dyn Fn(&Ticks) -> bool| {
        (sheets.iter()).position(|e| e.mat_id == mat_id && e.material_id == material_id && fits(e))
    };
    by(&|e| e.colour == colour).or_else(|| by(&|e| same_colour(e.colour, colour)))
}

fn find_key(sheets: &[Ticks], key: &SheetKey) -> Option<usize> {
    find(sheets, &key.mat_id, &key.material_id, key.colour)
}

/// Whether two sheets of one material may be the same one: they look the
/// same, or nobody said the colour of one of them. That is the question for
/// jobs; which sheet is remembered goes by [`same_colour`].
fn may_be(a: Option<[u8; 3]>, b: Option<[u8; 3]>) -> bool {
    a.is_none() || b.is_none() || same_colour(a, b)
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
    /// of a job that cut this material on several.
    pub id: String,
    /// The id of its entry in the cut log, with the picture.
    pub entry: String,
    /// "Rocket", or "Rocket, sheet 2 of 3".
    pub name: String,
    /// When it ended, RFC 3339 UTC; empty for a ticked job nobody knows any
    /// more.
    pub date: String,
    pub end: JobEnd,
    /// The width and height of all it cut on the sheet, mm; `None` without a
    /// usable outline.
    pub size_mm: Option<[f64; 2]>,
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
    /// The lines of each piece, for what goes by the real shapes: all that an
    /// object cut together, and every weeding line and warm-up cut.
    pub pieces: Vec<Arc<Traced>>,
    /// What to tell the person of each ticked job whose place is not known.
    pub missing: Vec<String>,
}

// ------------------------------------------------------------ what is remembered

/// The sheet of the active step of the active design, or why there is none:
/// then nothing can be on, and the window says this.
pub fn key(s: &Session) -> Result<SheetKey, String> {
    let doc = &s.doc().document;
    let to = s.destination(s.doc().id()).map_err(reason)?;
    let step = doc.job.step(doc.active_step()).unwrap_or(doc.job.primary());
    Ok(OnMat::of(to, &doc.job)?.key(doc, step))
}

/// Why there is no sheet to ask about for a design with `job` that goes to
/// `machine`, as [`key`] says it.
pub fn why_not(s: &Session, machine: Option<&MachineId>, job: &JobSettings) -> Option<String> {
    let to = s.destination_of(machine, &job.plotter_id).map_err(reason);
    to.and_then(|to| OnMat::of(to, job)).err()
}

/// The sheets the active design is cut from: that of the active step first
/// ([`key`]), then those of the other steps that hold something. The error is
/// that of [`key`].
pub fn sheets(s: &Session) -> Result<Vec<SheetKey>, String> {
    let doc = &s.doc().document;
    let to = s.destination(s.doc().id()).map_err(reason)?;
    let on = OnMat::of(to, &doc.job)?;
    let active = doc.job.step(doc.active_step()).unwrap_or(doc.job.primary());
    let mut keys = vec![on.key(doc, active)];
    for step in around::needed(doc) {
        let key = on.key(doc, step);
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    Ok(keys)
}

/// The mat of a job on a plotter: what all its sheets have in common.
struct OnMat {
    machine: MachineId,
    mat_id: String,
}

impl OnMat {
    /// The error is that of [`key`].
    fn of(to: Destination, job: &JobSettings) -> Result<Self, String> {
        let machine = to
            .machine
            .filter(|_| machines::kind(&to.plotter) == MachineKind::Usb)
            .ok_or(ONLY_A_PLOTTER)?;
        let (mat, _) = effective_media(&to.plotter, job).map_err(reason)?;
        if mat.is_roll() {
            return Err(ON_A_ROLL.into());
        }
        Ok(Self {
            machine: machine.id,
            mat_id: mat.id.clone(),
        })
    }

    /// The sheet of `step` of `doc`.
    fn key(&self, doc: &Document, step: &Step) -> SheetKey {
        self.sheet(step, sheet_colour(doc, step))
    }

    fn sheet(&self, step: &Step, colour: Option<[u8; 3]>) -> SheetKey {
        SheetKey {
            machine: self.machine.clone(),
            mat_id: self.mat_id.clone(),
            material_id: step.material_id.clone(),
            colour,
        }
    }
}

/// The colour of the sheet `step` of the design works on: its own, else that
/// of the next step on the same sheet that says one ([`sheet_colours`]), else
/// of the last one before. `None` when the steps there say more than one: then
/// it may be any of them.
fn sheet_colour(doc: &Document, step: &Step) -> Option<[u8; 3]> {
    if step.tool == Tool::Blade && step.material_colour.is_some() {
        return step.material_colour;
    }
    // The job leaves out an empty step, and its "Mat stays loaded" with it.
    let left = links::left_out(doc);
    let cuts = |s: &Step| {
        let own = |o: &Object| o.step == s.id && o.bridge.is_none() && links::is_cut(o, &left);
        s.id == step.id || doc.objects.iter().any(own)
    };
    let steps: Vec<&Step> = doc.job.steps.iter().filter(|s| cuts(s)).collect();
    sheet_colour_among(&steps, step)
}

/// [`sheet_colour`] for a job with these `steps`.
fn sheet_colour_among(steps: &[&Step], step: &Step) -> Option<[u8; 3]> {
    if step.tool == Tool::Blade && step.material_colour.is_some() {
        return step.material_colour;
    }
    let numbers = sheet_numbers(steps.iter().map(|s| s.mat_stays_loaded));
    let at = steps.iter().position(|s| s.id == step.id)?;
    let on_it = |range: std::ops::Range<usize>| {
        let on_it = range.filter(|i| numbers[*i] == numbers[at]);
        on_it.map(|i| CutFrom::from(steps[i])).collect::<Vec<_>>()
    };
    let all = sheet_colours(step.into(), &on_it(0..steps.len()))?;
    // Not only those that look different: a job may look like one of two
    // shades and not like the other.
    if all.iter().any(|x| *x != all[0]) {
        return None;
    }
    let known = |on_it: &[CutFrom]| sheet_colours(step.into(), on_it)?.into_iter().next()?;
    let mut before = on_it(0..at);
    before.reverse();
    known(&on_it(at..steps.len())).or_else(|| known(&before))
}

/// What is remembered of the sheet `key` and its machine.
pub fn sheet(s: &Session, key: &SheetKey) -> Sheet {
    let machine = s.machines.get(&key.machine);
    let between_mm = s.prefs.object_distance();
    machine.map_or_else(
        || sheet_of(&Earlier::default(), key, between_mm, &Starts::default()),
        |m| {
            let starts = start::on_machine(s, m, &key.mat_id);
            sheet_of(&m.remembered.earlier, key, between_mm, &starts)
        },
    )
}

/// `between_mm`: the distance between objects of the settings.
fn sheet_of(earlier: &Earlier, key: &SheetKey, between_mm: f64, starts: &Starts) -> Sheet {
    let (ticks, moved) = earlier.ticks(key, starts);
    Sheet {
        mat_id: ticks.mat_id,
        material_id: ticks.material_id,
        colour: ticks.colour,
        on: earlier.on,
        jobs: ticks.jobs,
        moved,
        distance_mm: earlier.distance_mm.unwrap_or(between_mm),
    }
}

/// Switches it on or off for the machine of `key`, with all its sheets. The
/// ticks stay.
pub fn set(s: &mut Session, key: &SheetKey, on: bool) -> Result<(), String> {
    change(s, key, |earlier, _| earlier.on = on)
}

/// Jobs to tick on a sheet, with what only their files say ([`Look::pick`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Picked {
    key: SheetKey,
    ids: Vec<String>,
    /// Those that were cut without a colour; none for a sheet with a colour.
    any_colour: Vec<String>,
    /// Where the grid started when their files were read.
    start_mm: Option<[f64; 2]>,
}

/// Ticks the jobs of `picked` on its sheet and no others. Quick: it reads no
/// outline.
pub fn set_jobs(s: &mut Session, picked: Picked) -> Result<(), String> {
    let Picked {
        key,
        ids,
        any_colour,
        start_mm,
    } = picked;
    let machine = s.machines.get(&key.machine);
    let now = machine.map(|m| Starts::of(&s.profiles, m, &key.mat_id));
    if start_mm.is_some() && now.is_some_and(|now| !now.is_now(start_mm)) {
        return Err(MOVED_MEANWHILE.into());
    }
    change(s, &key, |earlier, starts| {
        let mut seen = HashSet::new();
        let (mut ticks, _) = earlier.ticks(&key, starts);
        let was = std::mem::take(&mut ticks.jobs);
        ticks.jobs = ids.iter().filter(|id| seen.insert(*id)).cloned().collect();
        // What was not ticked here is not unticked now.
        let unticked = |id: &String| was.contains(id) && !ids.contains(id);
        ticks.any_colour.retain(|id| !unticked(id));
        for id in any_colour {
            if !was.contains(&id) && !ticks.any_colour.contains(&id) {
                ticks.any_colour.push(id);
            }
        }
        earlier.set_ticks(&key, ticks, starts);
    })
}

/// How far a new job stays away from the ticked ones, on every sheet of the
/// machine of `key`.
pub fn set_distance(s: &mut Session, key: &SheetKey, mm: f64) -> Result<(), String> {
    if !GAP_MM.contains(&mm) {
        return Err("The distance must be from 0 to 100 mm.".into());
    }
    // The one of the settings needs no place of its own: both stay until that
    // one changes.
    let own = (mm != s.prefs.object_distance()).then_some(mm);
    change(s, key, |earlier, _| earlier.distance_mm = own)
}

/// The person changed the distance between objects in Settings: it counts for
/// every machine from now on, in place of what was typed there before. One save
/// at most.
pub fn follow_setting(s: &mut Session) -> Result<(), String> {
    change_machines(s, |all, _| {
        let each = all.list.iter_mut().map(|m| &mut m.remembered.earlier);
        // Each of them: no `any`, which stops at the first.
        let had = each
            .filter_map(|earlier| earlier.distance_mm.take())
            .count();
        if had == 0 { Err(None) } else { Ok(()) }
    })
}

/// A new sheet `key` lies on the mat: nothing is ticked on it.
pub fn new_sheet(s: &mut Session, key: &SheetKey) -> Result<(), String> {
    change(s, key, |earlier, starts| {
        let (mut ticks, _) = earlier.ticks(key, starts);
        ticks.jobs.clear();
        ticks.any_colour.clear();
        earlier.set_ticks(key, ticks, starts);
    })
}

/// Forgets the ticks of the sheet `key` that do not count any more
/// ([`Sheet::moved`]). The window does it once it said so, so it is said once
/// and not at each start. Those cut without a colour count for the sheet of
/// every colour, and are told for all of them; the sheet without one keeps its
/// own ticks until its own note.
pub fn forget_moved(s: &mut Session, key: &SheetKey) -> Result<(), String> {
    let done = change(s, key, |earlier, starts| {
        let of_material =
            |e: &&mut Ticks| e.mat_id == key.mat_id && e.material_id == key.material_id;
        for e in earlier.sheets.iter_mut().filter(of_material) {
            if !starts.is_now(e.start_mm) {
                e.any_colour.clear();
            }
        }
        let (ticks, _) = earlier.ticks(key, starts);
        earlier.set_ticks(key, ticks, starts);
    });
    if let Err(why) = &done {
        say_on_stderr!("warning: ticks from before a mat was lined up stay in the file: {why}");
    }
    done
}

/// Changes what is remembered of the machine of `key` as the file has it now,
/// so two windows lose nothing. A change that cannot be written is not made,
/// and one that changes nothing writes nothing.
fn change(
    s: &mut Session,
    key: &SheetKey,
    change: impl FnOnce(&mut Earlier, &Starts),
) -> Result<(), String> {
    change_machines(s, |all, profiles| {
        let machine = all.list.iter_mut().find(|m| m.id == key.machine);
        let machine = machine.ok_or(Some(MACHINE_GONE))?;
        let starts = Starts::of(profiles, machine, &key.mat_id);
        let earlier = &mut machine.remembered.earlier;
        let was = earlier.clone();
        change(earlier, &starts);
        if *earlier == was { Err(None) } else { Ok(()) }
    })
}

/// Saves the machines after `change`, unless it has a reason not to:
/// `Err(None)` when nothing changed.
fn change_machines(
    s: &mut Session,
    change: impl FnOnce(&mut Machines, &ProfileStore) -> Result<(), Option<&'static str>>,
) -> Result<(), String> {
    let mut before = None;
    let changed = Machines::try_update(&s.config_dir, &s.machines, |all| {
        before = Some(all.clone());
        change(all, &s.profiles)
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
            why.map_or(Ok(()), |why: &str| Err(why.into()))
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

/// The colours the sheet of `own` may have; `on_it`: the steps on the same
/// load of the mat, in their order. It has those of the blade steps there
/// that do not surely need another sheet ([`surely_another_sheet`]), so a
/// step without a colour ("Add step" makes one) and a pen take them over, all
/// of them when there are several. `[None]` when those blade steps say no
/// colour, and `None` when there is no such step: a pen alone may have drawn
/// on any sheet of its material.
fn sheet_colours(own: CutFrom, on_it: &[CutFrom]) -> Option<Vec<Option<[u8; 3]>>> {
    let blades: Vec<&CutFrom> = (on_it.iter())
        .filter(|s| s.tool == Tool::Blade && !surely_another_sheet(own, **s))
        .collect();
    let known = blades.iter().filter(|s| s.material_colour.is_some());
    let mut colours: Vec<_> = known.map(|s| s.material_colour).collect();
    if colours.is_empty() && !blades.is_empty() {
        colours.push(None);
    }
    (!colours.is_empty()).then_some(colours)
}

/// What a step of a job says about its sheet.
#[derive(Debug, Clone, PartialEq)]
struct Part {
    /// From 0.
    sheet: usize,
    material_id: String,
    /// As [`sheet_colours`]; `None`: nobody knows it, so it may be any.
    colours: Option<Vec<Option<[u8; 3]>>>,
    /// Something was cut on this sheet, by this step or another one.
    begun: bool,
}

impl Part {
    /// Whether it may be on a sheet of one of `colours`.
    fn is_on(&self, material_id: &str, colours: &[Option<[u8; 3]>]) -> bool {
        let fits = |all: &Vec<_>| (all.iter()).any(|c| colours.iter().any(|k| may_be(*c, *k)));
        self.material_id == material_id && self.colours.as_ref().is_none_or(fits)
    }
}

/// The parts of a job with these steps: where each was cut from, whether the
/// mat stayed loaded after it, and how it ended.
fn parts_of<'a>(steps: impl Iterator<Item = (CutFrom<'a>, bool, StepState)>) -> Vec<Part> {
    let steps: Vec<_> = steps.collect();
    let numbers = sheet_numbers(steps.iter().map(|(_, stays, _)| *stays));
    let part = |((from, ..), sheet): (&(CutFrom, bool, StepState), &usize)| {
        let on_it = || (steps.iter().zip(&numbers)).filter(|(_, n)| *n == sheet);
        let around: Vec<CutFrom> = on_it().map(|((from, ..), _)| *from).collect();
        Part {
            sheet: *sheet,
            material_id: from.material_id.to_string(),
            colours: sheet_colours(*from, &around),
            begun: on_it().any(|((.., state), _)| *state != StepState::Pending),
        }
    };
    steps.iter().zip(&numbers).map(part).collect()
}

/// One sheet that a job began, of the material and colour that was asked for.
struct Begun {
    /// [`Offer::id`].
    id: String,
    /// What follows the name when the job has several sheets of the material.
    which: String,
    /// Its place among all the sheets the job began.
    at: usize,
    /// Its colours that surely are one that was asked for; every one when no
    /// colour was among them. Empty when nobody knows it.
    sure: Vec<Option<[u8; 3]>>,
}

/// The sheets of this material and of one of `colours` that the job `entry`
/// began. A sheet has the same id whatever colour is asked for.
fn sheets_of(
    entry: &str,
    parts: &[Part],
    material_id: &str,
    colours: &[Option<[u8; 3]>],
) -> Vec<Begun> {
    let all = parts.last().map_or(0, |last| last.sheet + 1);
    let begun: BTreeSet<usize> = parts.iter().filter(|p| p.begun).map(|p| p.sheet).collect();
    let mut own: BTreeMap<usize, Vec<Option<[u8; 3]>>> = BTreeMap::new();
    for p in parts.iter().filter(|p| p.is_on(material_id, colours)) {
        let asked = |c: &Option<_>| {
            let mut colours = colours.iter();
            colours.any(|k| k.is_none() || same_colour(*c, *k))
        };
        let sure = p.colours.iter().flatten().copied().filter(asked);
        own.entry(p.sheet).or_default().extend(sure);
    }
    let of_material = parts.iter().filter(|p| p.material_id == material_id);
    let several = of_material.map(|p| p.sheet).collect::<BTreeSet<_>>().len() > 1;
    let begun = begun.iter().enumerate();
    let sheet = |(at, sheet): (usize, &usize)| {
        let (sure, n) = (own.get(sheet)?.clone(), sheet + 1);
        let (id, which) = match several {
            true => (format!("{entry}#{n}"), format!(", sheet {n} of {all}")),
            false => (entry.to_string(), String::new()),
        };
        Some(Begun {
            id,
            which,
            at,
            sure,
        })
    };
    begun.filter_map(sheet).collect()
}

/// The entry id in the id of an [`Offer`]. No entry id has a `#`.
fn entry_of(id: &str) -> &str {
    id.split_once('#').map_or(id, |(entry, _)| entry)
}

// -------------------------------------------------------------- when a job is cut

/// Why a job that ended is not ticked.
#[derive(Debug)]
pub(crate) enum NotTicked {
    /// `machines.toml` cannot be read or written, with the details.
    File(String),
    /// Nobody can say where its mat lies now, with the details.
    Unchecked(String),
    /// Its mat was lined up while it waited or was cut.
    Waited,
}

impl NotTicked {
    /// For the person; agents read it too, so it names no folder.
    pub(crate) fn said(&self) -> String {
        match self {
            Self::File(_) => not_ticked(&format!(
                "since {} could not be read or written",
                machines::FILE_NAME
            )),
            Self::Unchecked(_) => {
                not_ticked("since I could not check whether its mat was lined up meanwhile")
            }
            Self::Waited => WAITED.into(),
        }
    }
}

/// Ticks the job `entry_id`, which just ended on its plotter with its steps in
/// `states`, on every sheet it cut where this is on ([`tick_in`]). Whether
/// `machines.toml` changed; the error is a sentence for the person.
pub(crate) fn tick(
    at: &Folders,
    job: &FrozenJob,
    entry_id: &str,
    states: &[StepState],
) -> Result<bool, String> {
    let mut ticked = None;
    outlines::guarded(|| ticked = Some(try_tick(at, job, entry_id, states)));
    said(ticked)
}

/// What became of the tick, for the person; `None`: it crashed.
fn said(ticked: Option<Result<bool, NotTicked>>) -> Result<bool, String> {
    match ticked {
        Some(Ok(changed)) => Ok(changed),
        Some(Err(why)) => {
            if let NotTicked::File(why) | NotTicked::Unchecked(why) = &why {
                say_on_stderr!("warning: the job is not ticked as an earlier cut: {why}");
            }
            Err(why.said())
        }
        None => Err(not_ticked("because of a mistake in FlatCraft")),
    }
}

fn not_ticked(why: &str) -> String {
    format!(
        "This job could not be ticked as an earlier cut of its sheet, {why}. Tick it yourself before you cut beside it."
    )
}

fn try_tick(
    at: &Folders,
    job: &FrozenJob,
    entry_id: &str,
    states: &[StepState],
) -> Result<bool, NotTicked> {
    if outlines::on_a_roll(job) {
        return Ok(false);
    }
    let parts = parts_of(job.steps.iter().enumerate().map(|(i, s)| {
        let state = states.get(i).copied().unwrap_or(StepState::Done);
        ((&s.step).into(), s.step.mat_stays_loaded, state)
    }));
    let start_mm = start::of_job(job);
    tick_saved(at, (&job.machine, &job.mat_id), start_mm, entry_id, &parts)
}

/// Ticks the job of the log entry `e`, which FlatCraft did not see the end of,
/// as [`tick`] does. `stays`: for each step, whether the next one was cut on
/// the same sheet; `start_mm`: where the grid of its mat started for it, `None`
/// as in 0.6.0 ([`Ticks::start_mm`]).
pub(crate) fn tick_logged(
    at: &Folders,
    e: &CutEntry,
    stays: &[bool],
    start_mm: Option<[f64; 2]>,
) -> Result<bool, NotTicked> {
    let Some(machine) = &e.machine_id else {
        return Ok(false);
    };
    let steps = e.steps.iter().zip(stays);
    let parts = parts_of(steps.map(|(s, stays)| (from(s), *stays, s.state)));
    tick_saved(at, (machine, &e.mat_id), start_mm, &e.id, &parts)
}

fn tick_saved(
    at: &Folders,
    (machine, mat_id): (&MachineId, &str),
    start_mm: Option<[f64; 2]>,
    entry_id: &str,
    parts: &[Part],
) -> Result<bool, NotTicked> {
    let config_dir = &at.config;
    let all = match Machines::read_checked(config_dir) {
        Ok(all) => all,
        // It is off.
        Err(ReadError::Missing(_)) => return Ok(false),
        Err(e) => {
            let why = e.message(&config_dir.join(machines::FILE_NAME));
            return Err(NotTicked::File(why));
        }
    };
    // Off, as for most jobs: nothing more is read or written.
    let Some(own) = all.get(machine).filter(|m| m.remembered.earlier.on) else {
        return Ok(false);
    };
    let starts = Starts::read(at, own, mat_id).map_err(NotTicked::Unchecked)?;
    if !tick_in(&mut all.clone(), machine, mat_id, entry_id, parts, &starts) {
        return Ok(false);
    }
    if !starts.is_now(start_mm) {
        return Err(NotTicked::Waited);
    }
    let (_, written) = Machines::update(config_dir, &all, |all| {
        tick_in(all, machine, mat_id, entry_id, parts, &starts);
    });
    (written.map(|()| true)).map_err(|e| NotTicked::File(e.to_string()))
}

/// Ticks the sheets that the job began while it is on for its machine, each on
/// every remembered sheet it may be; whether that changed something. The
/// sheets of the job are remembered from now on.
///
/// Two of them of one colour right after one another are two sheets: the mat
/// came out for a new one, so what was ticked until then is off the mat. With
/// another sheet between them the first one was put back, and all ticks stay.
/// A sheet that only may be the remembered one takes no tick away.
///
/// Where the job is ticked, what does not count any more goes.
fn tick_in(
    all: &mut Machines,
    machine: &MachineId,
    mat_id: &str,
    entry_id: &str,
    parts: &[Part],
    starts: &Starts,
) -> bool {
    let machine = all.list.iter_mut().find(|m| m.id == *machine);
    let Some(earlier) = machine.map(|m| &mut m.remembered.earlier) else {
        return false;
    };
    if !earlier.on {
        return false;
    }
    let was = earlier.clone();
    for p in parts.iter().filter(|p| p.begun) {
        for c in p.colours.clone().unwrap_or_else(|| vec![None]) {
            if find(&earlier.sheets, mat_id, &p.material_id, c).is_none() {
                let (new, _) = earlier.begins(mat_id, &p.material_id, c, starts);
                earlier.sheets.push(new);
            }
        }
    }
    let sheets = earlier.sheets.iter_mut();
    for sheet in sheets.filter(|e| e.mat_id == mat_id) {
        let mut last: Option<Begun> = None;
        for b in sheets_of(entry_id, parts, &sheet.material_id, &[sheet.colour]) {
            sheet.follow(starts);
            sheet.start_mm = starts.meant(sheet.start_mm);
            let one_colour =
                |a: &Begun| (a.sure.iter()).any(|x| b.sure.iter().any(|y| same_colour(*x, *y)));
            if last.is_some_and(|a| a.at + 1 == b.at && one_colour(&a)) {
                sheet.jobs.clear();
            }
            let add = |to: &mut Vec<String>| {
                if !to.contains(&b.id) {
                    to.push(b.id.clone());
                }
            };
            add(&mut sheet.jobs);
            if sheet.colour.is_none() && b.sure.iter().all(Option::is_none) {
                add(&mut sheet.any_colour);
            }
            last = Some(b);
        }
    }
    *earlier != was
}

/// The entry ids of all jobs that are ticked on any sheet of any machine, or
/// will be on one to come ([`Ticks::any_colour`]), as
/// the file has them now; `None` when it cannot be read.
pub(crate) fn ticked(config_dir: &Path) -> Option<Vec<String>> {
    let all = match Machines::read_checked(config_dir) {
        Ok(all) => all,
        Err(ReadError::Missing(_)) => return Some(Vec::new()),
        Err(_) => return None,
    };
    let sheets = (all.list.iter()).flat_map(|m| &m.remembered.earlier.sheets);
    let jobs = sheets.flat_map(|sheet| sheet.jobs.iter().chain(&sheet.any_colour));
    Some(jobs.map(|id| entry_of(id).to_string()).collect())
}

// --------------------------------------------------------------------- reading

/// Everything needed to read the files of a sheet, taken under the session
/// lock ([`Look::of`]) and used without it.
#[derive(Debug, Clone)]
pub struct Look {
    pub key: SheetKey,
    pub sheet: Sheet,
    starts: Starts,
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
    /// For the sheet of the active design; the error is that of [`key`]. It
    /// goes by what the session knows of `machines.toml`: the window follows
    /// the file in every frame, others call [`Session::follow_tools`] first to
    /// see the tick of a job that just ended.
    pub fn of(s: &Session) -> Result<Self, String> {
        Ok(Self::at(s, key(s)?))
    }

    /// For the sheet `key`, as [`Self::of`].
    pub fn at(s: &Session, key: SheetKey) -> Self {
        let machine = s.machines.get(&key.machine);
        let starts = machine.map(|m| Starts::of(&s.profiles, m, &key.mat_id));
        Self {
            sheet: sheet(s, &key),
            starts: starts.unwrap_or_default(),
            key,
            config_dir: s.config_dir.clone(),
            log: s.cut_log(),
        }
    }

    /// Where the grid of the mat starts now, mm. The jobs that can be ticked
    /// change with it.
    pub fn start_mm(&self) -> Option<[f64; 2]> {
        self.starts.now
    }

    /// The cut log's entry `id` ([`Offer::entry`]), for its picture.
    pub fn entry(&self, id: &str) -> Option<&CutEntry> {
        self.log.get(id)
    }

    /// The jobs `ids` ([`Offer::id`]) for [`set_jobs`], without those that were
    /// cut before the mat was lined up. That is in the outlines of the new
    /// ones, and the sheet without a colour also asks which were cut without
    /// one: call it without the session lock.
    pub fn pick(&self, ids: &[String]) -> Picked {
        let counts = |id: &&String| {
            self.sheet.jobs.contains(id)
                || !matches!(self.outline(entry_of(id)), Err(why) if why == BEFORE)
        };
        let ids: Vec<String> = ids.iter().filter(counts).cloned().collect();
        let any = |id: &&String| self.key.colour.is_none() && self.may_be_any_colour(id);
        Picked {
            key: self.key.clone(),
            any_colour: ids.iter().filter(any).cloned().collect(),
            ids,
            start_mm: self.starts.now,
        }
    }

    /// What a job may have to be on this sheet: the colour it is remembered
    /// with, or that of the design. They look the same, but a third one may
    /// look like only one of them.
    fn colours(&self) -> [Option<[u8; 3]>; 2] {
        [self.sheet.colour, self.key.colour]
    }

    /// Whether the sheet `id` of a job may have any colour: no step says one,
    /// or nobody knows.
    fn may_be_any_colour(&self, id: &str) -> bool {
        let (entry, material) = (entry_of(id), &self.key.material_id);
        let Some(e) = self.log.get(entry) else {
            return true;
        };
        let says = |s: &&LoggedStep| s.tool == Tool::Blade && s.material_colour.is_some();
        let steps = || e.steps.iter().filter(|s| s.material_id == *material);
        match steps().filter(says).count() {
            0 => true,
            all if all == steps().count() => false,
            _ => self.outline(entry).map_or(true, |o| {
                let sheets = sheets_of(entry, &self.parts(entry, &o), material, &[None]);
                let own = sheets.iter().find(|b| b.id == id);
                own.is_none_or(|b| b.sure.iter().all(Option::is_none))
            }),
        }
    }

    /// See [`offers`]. Those without a usable outline are left out when they
    /// are older than [`NEWEST_WITHOUT_OUTLINE`] cuts and not ticked. A ticked
    /// job that is not among them (its entry is in an archive or lost) follows
    /// at the end, so the person can untick it.
    pub fn offers(&self) -> Vec<Offer> {
        let here = |e: &CutEntry| {
            e.machine_id.as_ref() == Some(&self.key.machine)
                && e.mat_id == self.key.mat_id
                && (e.steps.iter()).any(|s| s.material_id == self.key.material_id)
        };
        let ticked: HashSet<&str> = self.sheet.jobs.iter().map(|id| entry_of(id)).collect();
        let cuts = self.log.entries.iter().rev();
        let mut offers: Vec<Offer> = cuts
            .filter(|e| e.reached_plotter() == Some(true))
            .enumerate()
            .filter(|(_, e)| here(e))
            .flat_map(|(age, e)| {
                let also_dimmed = age < NEWEST_WITHOUT_OUTLINE || ticked.contains(e.id.as_str());
                let offers = self.offers_of(e).into_iter();
                offers.filter(move |o| also_dimmed || o.usable.is_ok())
            })
            .collect();
        // Without an outline a job has one row for all its sheets: not beside
        // those that are ticked.
        let jobs = &self.sheet.jobs;
        let numbered = |o: &Offer| {
            jobs.iter()
                .any(|id| *id != o.entry && entry_of(id) == o.entry)
        };
        offers.retain(|o| o.usable.is_ok() || jobs.contains(&o.id) || !numbered(o));
        let listed: HashSet<String> = offers.iter().map(|o| o.id.clone()).collect();
        let all = self.with_archives(&self.sheet.jobs);
        let missed = self
            .sheet
            .jobs
            .iter()
            .rev()
            .filter(|id| !listed.contains(*id) && !all.log.removed.contains(entry_of(id)));
        offers.extend(missed.map(|id| all.ticked_offer(id)));
        offers
    }

    /// The row of the ticked job `id`, whatever is left of it. Its date is
    /// empty when nobody knows it.
    fn ticked_offer(&self, id: &str) -> Offer {
        let entry = entry_of(id);
        let known = self.log.get(entry);
        let outline = self.outline(entry);
        let ended = outline.as_ref().ok().map(|o| o.end.clone());
        let which = id.split_once('#').map(|(_, n)| format!(", sheet {n}"));
        let size = (outline.as_ref().ok()).and_then(|o| self.size(o, id));
        Offer {
            size_mm: size,
            id: id.to_string(),
            entry: entry.to_string(),
            name: format!("{}{}", self.name(entry), which.unwrap_or_default()),
            date: known.map(|e| e.date.clone()).unwrap_or_default(),
            end: (known.and_then(|e| e.end.clone()).or(ended)).unwrap_or(JobEnd::Done),
            usable: outline
                .and_then(|o| self.paths(&o, id).map(|_| ()).ok_or(ANOTHER_SHEET))
                .map_err(String::from),
        }
    }

    /// With the whole journal when the log does not have one of the jobs
    /// `ids` any more: reading the archives takes long.
    fn with_archives(&self, ids: &[String]) -> Cow<'_, Self> {
        let known = |id: &String| {
            let entry = entry_of(id);
            self.log.get(entry).is_some() || self.log.removed.contains(entry)
        };
        if ids.iter().all(known) {
            return Cow::Borrowed(self);
        }
        Cow::Owned(Self {
            log: Arc::new(cutlog::read_all(&self.config_dir)),
            ..self.clone()
        })
    }

    fn offers_of(&self, e: &CutEntry) -> Vec<Offer> {
        let offer = |id: String, which: &str, size_mm, usable| Offer {
            size_mm,
            id,
            entry: e.id.clone(),
            name: format!("{}{which}", e.document),
            date: e.date.clone(),
            end: e.end.clone().unwrap_or(JobEnd::Done),
            usable,
        };
        let (material, colours) = (&self.key.material_id, &self.colours());
        match self.outline(&e.id) {
            Ok(o) => sheets_of(&e.id, &self.parts(&e.id, &o), material, colours)
                .into_iter()
                .map(|b| {
                    let size = self.size(&o, &b.id);
                    offer(b.id, &b.which, size, Ok(()))
                })
                .collect(),
            // Only the outline knows which steps shared a sheet: here a pen
            // may have drawn on any.
            Err(why) => {
                let fits = |c| colours.iter().any(|k| may_be(c, *k));
                let begun = e.steps.iter().any(|s| {
                    s.state != StepState::Pending
                        && s.material_id == *material
                        && (s.tool == Tool::Pen || fits(s.material_colour))
                });
                let offer = begun.then(|| offer(e.id.clone(), "", None, Err(why.into())));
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
        let look = self.with_archives(ids);
        let mut read: HashMap<&str, Result<Outline, &str>> = HashMap::new();
        let mut told = HashSet::new();
        let mut drawn = HashSet::new();
        let mut ghosts = Ghosts::default();
        let mut boxes = Vec::new();
        let mut pieces = Vec::new();
        for id in ids {
            let entry = entry_of(id);
            let outline = (read.entry(entry)).or_insert_with(|| look.outline(entry));
            let paths = (outline.as_ref().map_err(|why| *why))
                .and_then(|o| look.paths(o, id).ok_or(ANOTHER_SHEET));
            match paths {
                Ok(paths) => {
                    boxes.extend(boxes_of(&paths));
                    pieces.extend(pieces_of(&paths));
                    let rings = paths.iter().map(|p| ring(p));
                    ghosts
                        .rings
                        .extend(rings.filter(|r| drawn.insert(whole(r))));
                }
                Err(why) if told.insert(entry) => {
                    ghosts.missing.push(format!("{}: {why}", look.name(entry)));
                }
                Err(_) => {}
            }
        }
        ghosts.boxes = outer(boxes);
        // The same piece at the same place twice is there once.
        let mut known = HashSet::new();
        let lines = |t: &Traced| -> Vec<(bool, Vec<(i64, i64)>)> {
            let loops = t.outline.loops.iter();
            loops.map(|(line, closed)| (*closed, whole(line))).collect()
        };
        pieces.retain(|t| known.insert(lines(t)));
        ghosts.pieces = pieces.into_iter().map(Arc::new).collect();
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
        let o = here.then_some(o).ok_or(ANOTHER_SHEET)?;
        match self.starts.is_now(o.start_mm) {
            true => Ok(o),
            false => Err(BEFORE),
        }
    }

    /// The parts of the job `entry` with the outline `o`. The cut log knows
    /// the colours and how each step ended; without its entry every colour
    /// may be the right one and every step was begun.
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
            colours: None,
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
                    && p.is_on(&self.key.material_id, &self.colours())
                    && only.is_none_or(|n| p.sheet + 1 == n)
            })
            .collect();
        (on_it.contains(&true)).then(|| o.paths.iter().filter(|p| on_it[p.step]).collect())
    }

    /// How large all is that `o` has on the sheet that `id` names.
    fn size(&self, o: &Outline, id: &str) -> Option<[f64; 2]> {
        let paths = self.paths(o, id)?;
        let mut points = paths.iter().flat_map(|p| &p.points_mm);
        let first = points.next()?;
        let all = points.fold(Rect::from_points(*first, *first), |b, p| b.union_pt(*p));
        Some([all.width(), all.height()])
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

/// The lines of the pieces that [`boxes_of`] has the boxes of, each line once
/// however many passes it had.
fn pieces_of(paths: &[&OutlinePath]) -> Vec<Traced> {
    let mut drawn = HashSet::new();
    let mut objects: BTreeMap<u64, Traced> = BTreeMap::new();
    let mut pieces = Vec::new();
    for p in paths {
        let line = ring(p);
        match p.kind {
            ToolpathKind::Cut => {
                let own = objects.entry(p.object).or_default();
                if drawn.insert((p.object, whole(&line))) {
                    own.add_cut(&line, outlines::THINNED_MM);
                }
            }
            ToolpathKind::Weed | ToolpathKind::Alignment => {
                let mut own = Traced::default();
                own.add_cut(&line, outlines::THINNED_MM);
                pieces.push(own);
            }
        }
    }
    pieces.extend(objects.into_values());
    pieces.into_iter().map(Traced::simple).collect()
}

/// The boxes of one job: what each object cuts together. A weeding line and
/// the warm-up cut belong to none and have their own.
fn boxes_of(paths: &[&OutlinePath]) -> Vec<Rect> {
    boxes_of_lines(paths.iter().map(|p| (&p.points_mm[..], p.kind, p.object)))
}

/// [`boxes_of`] for lines with their kind and the id of their object. Each has
/// a point.
fn boxes_of_lines<'a>(lines: impl Iterator<Item = (&'a [Point], ToolpathKind, u64)>) -> Vec<Rect> {
    let mut objects: HashMap<u64, Rect> = HashMap::new();
    let mut boxes = Vec::new();
    for (points, kind, object) in lines {
        let first = Rect::from_points(points[0], points[0]);
        let own = points.iter().fold(first, |b, p| b.union_pt(*p));
        match kind {
            ToolpathKind::Cut => {
                let all = objects.entry(object).or_insert(own);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crash_does_not_blame_the_file() {
        assert_eq!(said(Some(Ok(true))), Ok(true));
        let file = NotTicked::File("cannot read /home/x".into());
        let file = said(Some(Err(file))).unwrap_err();
        assert!(file.contains(machines::FILE_NAME) && !file.contains("home"));
        let crash = said(None).unwrap_err();
        assert!(!crash.contains(machines::FILE_NAME), "{crash}");
        assert!(crash.contains("Tick it yourself"), "{crash}");
    }
}
