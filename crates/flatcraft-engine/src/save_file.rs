//! "Save as file...": the job of a plotter as files, for example for a USB
//! stick.
//!
//! The job is the one a send would put on the plotter
//! ([`crate::jobs::send::click_for_file`]), and each step is written with
//! exactly its bytes. It never gets to the runner: nothing is opened, queued
//! or sent, no tool counts as put in and no blade gets metres. The cut log
//! gets an entry of its own kind ([`crate::cutlog::Target::Saved`]), and the
//! machine remembers the folder.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use flatcraft_core::colour::to_hex;
use flatcraft_core::document::Tool;
use flatcraft_device::fsio::Dir;
use flatcraft_device::{PlotterProfile, Protocol, TransportSpec};

use serde_json::{Value, json};

use crate::cutlog::{self, JobEnd, Target};
use crate::job::{display_name, is_reserved, sanitize_name};
use crate::jobs::state::{Again, FrozenJob, FrozenStep, Payload, StepState, Then};
use crate::jobs::{again, check, entry, stored};
use crate::machines::{self, Machine, Machines};
use crate::session::{CommandError, NOT_IN_JOURNAL, Origin, REMOVED_FROM_JOURNAL, Session};

/// Why a machine that writes files already cannot save its job as one.
pub const WRITES_FILES: &str = "This machine already writes files. Press Send.";

/// Why the simulator cannot.
pub const ONLY_PLAYS: &str = "The simulator only plays the job.";

/// The longest name of a file, with its ending: some plotters show few
/// letters, and a stick may not take a long name.
const MAX_NAME: usize = 80;

/// The most letters the tool gets in a name. It is never dropped.
const MAX_TOOL: usize = 24;

/// A part of a name that would be cut shorter than this is left out.
const MIN_PART: usize = 3;

/// The highest `-<n>` tried for a name that is taken.
const MAX_SET: usize = 1_000;

/// Whether the job of a machine with `profile` can be saved as a file, and
/// why not. The test machine counts as one that writes files.
pub fn can_save(profile: &PlotterProfile) -> Result<(), &'static str> {
    match profile.transport {
        TransportSpec::Usb { .. } => Ok(()),
        TransportSpec::Simulator => Err(ONLY_PLAYS),
        TransportSpec::File { .. } | TransportSpec::Test => Err(WRITES_FILES),
    }
}

/// The ending of the files of `job`, by the language of its bytes.
pub fn extension(job: &FrozenJob) -> &'static str {
    match job.made_for().protocol {
        Protocol::Hpgl { .. } => "plt",
        Protocol::Gpgl { .. } | Protocol::Export { .. } => "gpgl",
    }
}

/// What to do when a name is taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Taken {
    /// Replace the file: the person said so for exactly this name. For a
    /// name nobody asked about (an added ending, the files of several steps)
    /// it is [`Taken::NextFree`].
    Replace,
    /// Take the next free name, `-2` and so on. The files of several steps
    /// move together, so files that belong together have the same number.
    NextFree,
    /// Save nothing and say which name is taken.
    Refuse,
}

/// What [`save`] did.
#[derive(Debug, Clone, PartialEq)]
pub struct Saved {
    /// The files, one per step in cut order.
    pub files: Vec<PathBuf>,
    /// The runs of files that go on the same sheet one after the other,
    /// counted from 1 and at least two each.
    pub same_sheet: Vec<Vec<usize>>,
    /// The entry in the cut log.
    pub entry_id: Option<String>,
    /// Why there is none. The files are there all the same.
    pub log_error: Option<String>,
    /// Why the job cannot run again from the Journal. The files are fine.
    pub not_stored: Option<String>,
    /// Why its design was not kept. The files are fine, and it runs again.
    pub design_not_kept: Option<String>,
}

// -------------------------------------------------------- what is said of it

/// Why a job with a force ladder cannot run again.
pub const LADDER_NOT_KEPT: &str =
    "The job has a force ladder, so it cannot run again from the journal.";
/// Why a job of test patterns alone cannot.
pub const TEST_NOT_KEPT: &str =
    "The job holds only test patterns, so it cannot run again from the journal.";

/// What the person has to know about the files that go on the same sheet
/// (`same_sheet` of [`Saved`]), one line for each run of them.
pub fn sheet_notes(job: &FrozenJob, same_sheet: &[Vec<usize>]) -> Vec<String> {
    // Numbered as in the names ([`file_names`]): "02" from ten files on.
    let digits = job.steps.len().to_string().len();
    let number = |n: &usize| format!("{n:0digits$}");
    let line = |run: &Vec<usize>| {
        let which = match run.as_slice() {
            all if all.len() == job.steps.len() => "All files".to_string(),
            [first @ .., last] => {
                let first: Vec<String> = first.iter().map(number).collect();
                format!("Files {} and {}", first.join(", "), number(last))
            }
            [] => return None,
        };
        let steps: Vec<&FrozenStep> = run.iter().filter_map(|n| job.steps.get(n - 1)).collect();
        let on_a_roll = steps.first()?.media().is_some_and(|m| m.is_roll());
        Some(match on_a_roll {
            true => format!(
                "{which} go on the same {}. Cut them one after the other and keep the start point.",
                sheet_word(&steps)
            ),
            false => {
                format!("{which} go on the same sheet. Leave it on the mat between them.")
            }
        })
    };
    same_sheet.iter().filter_map(line).collect()
}

/// What lies on the roll for `steps`: "vinyl" or "paper" when the names of
/// all their materials say it, else "material".
fn sheet_word(steps: &[&FrozenStep]) -> &'static str {
    let says = |word: &str| {
        let mut all = steps.iter();
        all.all(|s| words(&s.material).any(|w| w == word))
    };
    ["vinyl", "paper"]
        .into_iter()
        .find(|w| says(w))
        .unwrap_or("material")
}

/// The reply of `job.save_file`.
pub(crate) fn reply(job: &FrozenJob, saved: &Saved) -> Value {
    let file = |(path, s): (&PathBuf, &FrozenStep)| {
        json!({
            "path": path,
            "step_id": s.step.id.0,
            "step": s.step.name,
            "material": s.material,
            "panel": s.panel,
            "material_colour": s.step.material_colour.map(to_hex),
            "tool": s.tool.tool(),
            "tool_name": s.tool.name(),
        })
    };
    let numbers = crate::jobs::send::numbers(job);
    json!({
        "files": saved.files.iter().zip(&job.steps).map(file).collect::<Vec<_>>(),
        "machine_id": job.machine.0,
        "machine": job.machine_name,
        "plotter_id": job.profile.id,
        "bytes": numbers["bytes_sent"],
        "same_sheet": saved.same_sheet,
        "notes": sheet_notes(job, &saved.same_sheet),
        "warnings": numbers["warnings"],
        "entry_id": saved.entry_id,
        "log_error": saved.log_error,
        "not_stored": saved.not_stored.as_deref().or_else(|| never_kept(job)),
        "design_not_kept": saved.design_not_kept,
    })
}

/// Why a job of this kind is never kept to run again.
fn never_kept(job: &FrozenJob) -> Option<&'static str> {
    match stored::not_kept(job)? {
        stored::NotKept::Ladder => Some(LADDER_NOT_KEPT),
        stored::NotKept::TestCut => Some(TEST_NOT_KEPT),
        // Refused before: the Simulator saves no file, and the assistant only
        // cuts.
        stored::NotKept::Simulator | stored::NotKept::Assistant => None,
    }
}

/// Refuses a `path` that is a folder. It asks the disk, so call it off the
/// session lock.
pub(crate) fn not_a_folder(path: &Path) -> Result<(), CommandError> {
    if path.is_dir() {
        return Err(folder(path));
    }
    Ok(())
}

/// Refuses a `path` no job can be saved to: not a full one, or a folder. It
/// looks at the disk.
pub fn check_path(path: &Path) -> Result<(), CommandError> {
    full_path(path)?;
    not_a_folder(path)
}

fn folder(path: &Path) -> CommandError {
    let shown = path.display();
    CommandError::InvalidParams(format!(
        "'{shown}' is a folder. Add the name of the file, like fox.plt."
    ))
}

/// Refuses a `path` that is not the full path of a file: an agent has no
/// folder it is in, and a folder given as the file would put it beside it.
pub(crate) fn full_path(path: &Path) -> Result<(), CommandError> {
    let shown = path.display();
    let wrong = |why: String| Err(CommandError::InvalidParams(why));
    if !path.is_absolute() {
        return wrong(format!(
            "'{shown}' is not a full path. Give one with its folder, like /Users/me/Cuts/fox.plt or C:\\Cuts\\fox.plt."
        ));
    }
    let ends = path.to_string_lossy().ends_with(std::path::is_separator);
    if ends || path.file_name().is_none() {
        return Err(folder(path));
    }
    Ok(())
}

// ------------------------------------------------------------ older jobs

/// The job of the journal's entry `entry_id` as it was then, for a file: the
/// checked bytes of then, whatever happened to the machine or its preset
/// since. Refused for data that is missing or damaged
/// ([`again::unusable`]), for a job that left the journal and for one of a
/// machine that saves none ([`can_save`]). It looks at the disk and needs no
/// lock.
pub fn stored(config_dir: &Path, entry_id: &str) -> Result<FrozenJob, CommandError> {
    let refused = |text: &str| CommandError::Refused(text.into());
    let kept = again::read(config_dir, entry_id).map_err(|why| refused(again::unusable(why)))?;
    let log = cutlog::read(config_dir);
    if log.removed.contains(entry_id) {
        return Err(refused(REMOVED_FROM_JOURNAL));
    }
    let entry = log.get(entry_id).ok_or_else(|| refused(NOT_IN_JOURNAL))?;
    if !again::is_of(&kept, entry) {
        return Err(refused(again::unusable(stored::Unusable::Damaged)));
    }
    let was = &*kept.frozen;
    can_save(&was.profile).map_err(refused)?;
    // The design it names is the one of the log, not of the file.
    let mut document = entry.document.clone();
    stored::cut_name(&mut document);
    let mut job = FrozenJob {
        document,
        path: entry.path.clone(),
        at_click: None,
        again: Some(Again {
            of: kept.entry_id.clone(),
            unsaved_changes: kept.unsaved_changes,
            then: Then {
                profile: was.profile.clone(),
                media: kept.media.clone(),
            },
        }),
        ..was.clone()
    };
    stored::carry_design(config_dir, entry_id, &mut job);
    Ok(job)
}

/// The step `i` of the [`stored`] `job` alone, counted from 0, named like a
/// run of that step.
pub fn step_of(job: &FrozenJob, i: usize) -> Result<FrozenJob, CommandError> {
    let Some(step) = job.steps.get(i) else {
        return Err(CommandError::NotFound(format!(
            "This job has no step {}.",
            i + 1
        )));
    };
    let mut one = job.clone();
    if job.steps.len() == 1 {
        return Ok(one);
    }
    one.name = display_name(&format!("{} - {}", job.name, step.step.name));
    one.steps = vec![step.clone()];
    if let Some(again) = &mut one.again {
        again.then.media = again.then.media.get(i).cloned().into_iter().collect();
    }
    // Both speak of the whole job.
    one.left_out.clear();
    one.mirrored_twice = 0;
    Ok(one)
}

// -------------------------------------------------------------- the names

/// The names of the files of `job`, one per step in cut order:
/// `<stem>_<n>_<step name>_<colour>-<material>_<tool>_<plotter>.<ending>`,
/// with one step without the number. What is not known is left out.
pub fn file_names(job: &FrozenJob, stem: &str) -> Vec<String> {
    set_names(job, stem, 1)
}

/// [`file_names`] of the `set`th set, `<stem>-2_...` for the second.
fn set_names(job: &FrozenJob, stem: &str, set: usize) -> Vec<String> {
    let ending = format!(".{}", extension(job));
    let set = match set {
        0 | 1 => String::new(),
        n => format!("-{n}"),
    };
    let count = job.steps.len();
    // As many digits as the last number has: simple displays sort 10 before 2.
    let digits = count.to_string().len();
    let parts: Vec<Parts> = job
        .steps
        .iter()
        .enumerate()
        .map(|(i, step)| Parts {
            number: match count {
                1 => String::new(),
                _ => format!("{:0digits$}", i + 1),
            },
            plotter: part(&job.machine_name),
            ..Parts::of(step)
        })
        .collect();
    let room = MAX_NAME - ending.len();
    // The files of a job start with the same stem, however long the rest is.
    let fixed = parts.iter().map(Parts::fixed).max().unwrap_or(0);
    let stem = cut(&sanitize_name(stem), room - set.len() - fixed) + &set;
    parts
        .into_iter()
        .map(|p| p.name(&stem, room) + &ending)
        .collect()
}

/// The parts of the name of a file, empty for one that is left out.
#[derive(Default)]
struct Parts {
    number: String,
    step: String,
    material: String,
    tool: String,
    plotter: String,
}

/// The characters a part takes in a name, with its `_`.
fn takes(part: &str) -> usize {
    match part.len() {
        0 => 0,
        n => n + 1,
    }
}

impl Parts {
    /// What `step` says: its name, its sheet and its tool.
    fn of(step: &FrozenStep) -> Parts {
        let colour = step.step.material_colour;
        let pen = step.tool.tool() == Tool::Pen;
        let with_colour = |text: &str| match check::colour_word(text, colour) {
            Some(c) => format!("{c} {text}"),
            None => text.to_string(),
        };
        // The colour of a pen step is that of its pen.
        let material = match pen {
            true => step.material.to_lowercase(),
            false if step.material.trim().is_empty() => String::new(),
            false => with_colour(&step.material).to_lowercase(),
        };
        let tool = match (step.tool.name(), pen) {
            (Some(name), true) => with_colour(name),
            (Some(name), false) => name.to_string(),
            (None, true) => with_colour("Pen"),
            (None, false) => "Blade".to_string(),
        };
        // A name that FlatCraft gave, or that says what is there already,
        // tells nothing.
        let name = &step.step.name;
        let known: BTreeSet<String> = words(&material).chain(words(&tool)).collect();
        let says_more = !crate::commands::colours::is_numbered(name)
            && words(name).any(|w| !known.contains(&w));
        Parts {
            step: if says_more { part(name) } else { String::new() },
            material: part(&material),
            tool: cut(&part(&tool), MAX_TOOL),
            ..Parts::default()
        }
    }

    /// The characters of what is never dropped: the number and the tool.
    fn fixed(&self) -> usize {
        takes(&self.number) + takes(&self.tool)
    }

    /// The name with `stem`, at most `room` characters: first the plotter
    /// goes, then the name of the step gets shorter, then the material.
    fn name(mut self, stem: &str, room: usize) -> String {
        let left = room.saturating_sub(stem.len() + self.fixed());
        if takes(&self.step) + takes(&self.material) + takes(&self.plotter) > left {
            self.plotter.clear();
        }
        let for_step = left.saturating_sub(takes(&self.material) + 1);
        self.step = cut(&self.step, for_step);
        let for_material = left.saturating_sub(takes(&self.step) + 1);
        self.material = cut(&self.material, for_material);
        let mut name = stem.to_string();
        for p in [
            self.number,
            self.step,
            self.material,
            self.tool,
            self.plotter,
        ] {
            if !p.is_empty() {
                name.push('_');
                name.push_str(&p);
            }
        }
        name
    }
}

/// `text` as a part of a name: plain letters, numbers and dots, with a `-`
/// for everything else, since a `_` parts the parts. Empty when nothing is
/// left of it.
fn part(text: &str) -> String {
    if text.trim().is_empty() {
        return String::new();
    }
    let plain = sanitize_name(text).replace('_', "-");
    let words: Vec<&str> = plain.split('-').filter(|w| !w.is_empty()).collect();
    words.join("-").trim_matches('.').to_string()
}

/// `text`, plain letters only, with at most `most` characters and no
/// separator at its end. Empty when only a snippet would be left.
fn cut(text: &str, most: usize) -> String {
    if text.len() <= most {
        return text.to_string();
    }
    if most < MIN_PART {
        return String::new();
    }
    let text: String = text.chars().take(most).collect();
    text.trim_end_matches(['-', '_', '.']).to_string()
}

/// The words of `text` in small letters.
fn words(text: &str) -> impl Iterator<Item = String> {
    let words = text.to_lowercase();
    let words: Vec<String> = words
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    words.into_iter()
}

// ------------------------------------------------------------- the files

/// The names a job may get in a folder.
struct Names<'a> {
    job: &'a FrozenJob,
    /// The name the person typed, without the ending of the job.
    stem: String,
    /// The ending as typed, else the one of the job.
    ending: String,
    /// Whether the name of the one file is exactly the one typed.
    as_typed: bool,
}

impl<'a> Names<'a> {
    fn new(job: &'a FrozenJob, typed: &OsStr) -> Self {
        let own = extension(job);
        let text = typed.to_string_lossy();
        let split = text
            .rsplit_once('.')
            .filter(|(stem, end)| !stem.is_empty() && end.eq_ignore_ascii_case(own));
        let (stem, ending) = split.unwrap_or((&text, own));
        Self {
            job,
            stem: stem.to_string(),
            ending: ending.to_string(),
            as_typed: job.steps.len() == 1 && split.is_some() && typed.to_str().is_some(),
        }
    }

    /// The names of the `n`th set, counted from 1.
    fn set(&self, n: usize) -> Vec<String> {
        match (self.job.steps.len(), n) {
            (1, 1) => vec![format!("{}.{}", self.stem, self.ending)],
            (1, _) => vec![format!("{}-{n}.{}", self.stem, self.ending)],
            _ => set_names(self.job, &self.stem, n),
        }
    }
}

/// Writes `job` to `to`: with one step the file, with several the start of
/// their names, one file per step ([`file_names`]). A missing ending is added.
/// All files are there afterwards, or none and the error says why. The folder
/// has to be there: FlatCraft makes none.
pub fn write(job: &FrozenJob, to: &Path, taken: Taken) -> Result<Vec<PathBuf>, CommandError> {
    write_for(job, to, taken, None)
}

/// [`write`], for an agent with the config dir, which it stays out of.
fn write_for(
    job: &FrozenJob,
    to: &Path,
    taken: Taken,
    agent: Option<&Path>,
) -> Result<Vec<PathBuf>, CommandError> {
    can_save(job.made_for()).map_err(refused)?;
    let mut steps: Vec<&[u8]> = Vec::with_capacity(job.steps.len());
    for s in &job.steps {
        match &s.payload {
            Payload::Commands(c) => steps.push(&c.bytes),
            Payload::Export(_) => return Err(refused(WRITES_FILES)),
            Payload::Simulate(_) => return Err(refused(ONLY_PLAYS)),
        }
    }
    let (Some(shown), Some(typed)) = (to.parent(), to.file_name()) else {
        return Err(CommandError::InvalidParams(format!(
            "'{}' names no file.",
            to.display()
        )));
    };
    let target =
        crate::jobs::runner::resolve_folder(shown, agent).map_err(CommandError::Refused)?;
    // Several files get plain names anyway.
    if agent.is_some() && steps.len() == 1 {
        for_every_computer(typed)?;
    }
    let (dir, missing) = Dir::open_deepest(&target)
        .map_err(|e| CommandError::Failed(unwritable(shown, &e, false)))?;
    if !missing.is_empty() {
        return Err(CommandError::Failed(folder_missing(shown)));
    }
    let names = Names::new(job, typed);
    let taken = match taken {
        Taken::Replace if !names.as_typed => Taken::NextFree,
        taken => taken,
    };
    let files = put(&dir, shown, &names, &steps, taken)?;
    Ok(files.iter().map(|f| shown.join(f)).collect())
}

/// Refuses a name that Windows, or a stick made for it, does not take. The
/// dialog of a person knows the disk; an agent types blindly.
fn for_every_computer(name: &OsStr) -> Result<(), CommandError> {
    let name = name.to_string_lossy();
    let odd = |c: char| c.is_control() || r#"<>:"/\|?*"#.contains(c);
    if !name.contains(odd) && !is_reserved(&name) {
        return Ok(());
    }
    let shown: String = name.chars().filter(|c| !c.is_control()).collect();
    Err(refused(&format!(
        "'{shown}' is no file name for every computer. Leave out < > : \" / \\ | ? * and names like CON or NUL."
    )))
}

fn refused(why: &str) -> CommandError {
    CommandError::Refused(why.into())
}

/// A folder that is not there (a stick that was pulled out).
fn folder_missing(dir: &Path) -> String {
    format!(
        "The folder {} is not there, so nothing was saved. Plug in its drive, or pick another folder.",
        dir.display()
    )
}

/// Why the system did not let FlatCraft write, in plain words and as a
/// clause. `None` for a rare reason: then only the system can say it.
pub fn plain(e: &io::Error) -> Option<&'static str> {
    Some(match e.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => "the disk is full",
        ErrorKind::ReadOnlyFilesystem => "the disk is write protected",
        ErrorKind::PermissionDenied => "FlatCraft may not write there",
        ErrorKind::NotFound => "its folder is not there any more",
        _ => return None,
    })
}

/// Why `path` could not be written. With `left`, something of it could not
/// be taken away again.
fn unwritable(path: &Path, e: &io::Error, left: bool) -> String {
    let why = plain(e).map_or_else(|| e.to_string(), str::to_owned);
    let end = match left {
        true => "An unfinished file may be left there, so do not cut from it.",
        false => "Nothing was saved.",
    };
    format!("{} could not be saved: {why}. {end}", path.display())
}

fn taken_already(path: &Path) -> String {
    format!(
        "{} is there already, so nothing was saved. Pick another name.",
        path.display()
    )
}

/// The steps of a write that a test can make fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Write,
    Claim,
    Rename,
    Remove,
}

#[cfg(not(test))]
fn may(_: Part) -> io::Result<()> {
    Ok(())
}
#[cfg(test)]
use tests::may;

/// The files of a write that is not done yet.
struct Unfinished<'a> {
    dir: &'a Dir,
    /// Files under names nobody looks for, with the bytes, and the name
    /// each is for.
    temps: Vec<(std::ffi::OsString, String)>,
    /// Files under their names: empty ones that hold the name, or whole ones.
    claimed: Vec<String>,
}

/// A file that may be left in the folder, and why it could not be removed.
type Left = (String, io::Error);

impl Unfinished<'_> {
    /// Takes all files away again, as many as it can. Returns the first one
    /// that may be left, one with its real name before a hidden one.
    fn undo(&mut self) -> Option<Left> {
        let mut left = None;
        for (file, name) in std::mem::take(&mut self.temps) {
            if let Err(e) = self.remove(&file) {
                left.get_or_insert((name, e));
            }
        }
        self.unclaim().or(left)
    }

    /// Gives the names back. Returns the first file that may be left.
    fn unclaim(&mut self) -> Option<Left> {
        let mut left = None;
        for name in std::mem::take(&mut self.claimed) {
            if let Err(e) = self.remove(OsStr::new(&name)) {
                left.get_or_insert((name, e));
            }
        }
        left
    }

    fn remove(&self, file: &OsStr) -> io::Result<()> {
        match may(Part::Remove).and_then(|()| self.dir.remove_file(file)) {
            Err(e) if e.kind() == ErrorKind::NotFound && !self.is_gone() => Ok(()),
            done => done,
        }
    }

    /// Whether the folder itself is gone, with whatever was written.
    fn is_gone(&self) -> bool {
        !self.dir.path().is_dir()
    }
}

/// Writes `steps` into `dir`, which the person knows as `shown`, under the
/// first set of `names` that is free. Returns the names.
///
/// First every file is written whole and synced under a name of its own, so
/// a disk that is full or gone shows before a file has its name. Then all
/// names are taken with empty files, which never replaces one, and last the
/// files get their names.
fn put(
    dir: &Dir,
    shown: &Path,
    names: &Names,
    steps: &[&[u8]],
    taken: Taken,
) -> Result<Vec<String>, CommandError> {
    let first = names.set(1);
    let failed = |name: &str, e: &io::Error, un: &mut Unfinished| {
        let left = un.undo().is_some();
        CommandError::Failed(unwritable(&shown.join(name), e, left))
    };
    // A file that stays is never a plain refusal, and never a success.
    let stays = |(name, e): Left| CommandError::Failed(unwritable(&shown.join(name), &e, true));
    let taken_by = |name: &str, un: &mut Unfinished| match un.undo() {
        Some(left) => stays(left),
        None => CommandError::Refused(taken_already(&shown.join(name))),
    };
    let mut un = Unfinished {
        dir,
        temps: Vec::new(),
        claimed: Vec::new(),
    };
    if taken == Taken::Replace {
        // One file, and a rename that replaces it whole.
        let name = &first[0];
        may(Part::Write)
            .and_then(|()| dir.write_atomic(OsStr::new(name), steps[0]))
            .map_err(|e| failed(name, &e, &mut un))?;
        return Ok(first);
    }
    for (name, bytes) in first.iter().zip(steps) {
        let temp = may(Part::Write).and_then(|()| dir.write_temp(OsStr::new(name), bytes, None));
        match temp {
            Ok(temp) => un.temps.push((temp, name.clone())),
            Err(e) => return Err(failed(name, &e, &mut un)),
        }
    }
    let mut free = None;
    'sets: for n in 1..=MAX_SET {
        let set = names.set(n);
        for name in &set {
            let claimed = may(Part::Claim).and_then(|()| dir.create_new(OsStr::new(name)));
            match claimed {
                Ok(_) => un.claimed.push(name.clone()),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                    if taken == Taken::Refuse {
                        return Err(taken_by(name, &mut un));
                    }
                    if let Some(left) = un.unclaim() {
                        un.undo();
                        return Err(stays(left));
                    }
                    continue 'sets;
                }
                Err(e) => return Err(failed(name, &e, &mut un)),
            }
        }
        free = Some(set);
        break;
    }
    let Some(set) = free else {
        return Err(taken_by(&first[0], &mut un));
    };
    for name in &set {
        let temp = un.temps[0].0.clone();
        match may(Part::Rename).and_then(|()| dir.rename(&temp, OsStr::new(name))) {
            Ok(()) => un.temps.remove(0),
            Err(e) => return Err(failed(name, &e, &mut un)),
        };
    }
    dir.sync_names();
    Ok(set)
}

// -------------------------------------------------------------- the save

fn lock(session: &Mutex<Session>) -> std::sync::MutexGuard<'_, Session> {
    session.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Saves `job` as files ([`write`]), logs it and remembers the folder at its
/// machine. The session is locked only to read where its files are and to
/// take the folder, never while it writes. When the write fails, nothing is
/// logged or remembered.
///
/// An agent never writes into the config folder and never replaces a file
/// ([`Taken::Replace`] is [`Taken::Refuse`] for it), and its folder is not
/// remembered: the next save of the person starts where theirs was.
pub fn save(
    session: &Mutex<Session>,
    job: &FrozenJob,
    to: &Path,
    taken: Taken,
    origin: Origin,
) -> Result<Saved, CommandError> {
    let config_dir = lock(session).config_dir.clone();
    let saved = write_and_log(&config_dir, job, to, taken, origin)?;
    remember(&mut lock(session), job, to, origin);
    Ok(saved)
}

/// [`save`] for a caller that holds the session.
pub(crate) fn save_in(
    s: &mut Session,
    job: &FrozenJob,
    to: &Path,
    taken: Taken,
    origin: Origin,
) -> Result<Saved, CommandError> {
    let config_dir = s.config_dir.clone();
    let saved = write_and_log(&config_dir, job, to, taken, origin)?;
    remember(s, job, to, origin);
    Ok(saved)
}

/// [`save`] without the folder of the machine, which needs no session.
fn write_and_log(
    config_dir: &Path,
    job: &FrozenJob,
    to: &Path,
    taken: Taken,
    origin: Origin,
) -> Result<Saved, CommandError> {
    let (agent, taken) = match (origin, taken) {
        (Origin::Agent, Taken::Replace) => (Some(config_dir), Taken::Refuse),
        (Origin::Agent, taken) => (Some(config_dir), taken),
        (Origin::User, taken) => (None, taken),
    };
    let files = write_for(job, to, taken, agent)?;
    let saved = Saved {
        same_sheet: crate::roll::on_one_sheet(job.steps.iter().map(|s| &s.step)),
        files: files.clone(),
        entry_id: None,
        log_error: None,
        not_stored: None,
        design_not_kept: None,
    };
    let machine = Machines::read(config_dir)
        .ok()
        .and_then(|m| m.get(&job.machine).cloned());
    let (logged, unkept) = log(config_dir, job, files, machine.as_ref());
    let saved = Saved {
        not_stored: unkept.data,
        design_not_kept: unkept.design,
        ..saved
    };
    Ok(match logged {
        Ok(id) => Saved {
            entry_id: Some(id),
            ..saved
        },
        Err(e) => Saved {
            log_error: Some(e),
            ..saved
        },
    })
}

/// The entry of `job`, saved as `files`, in the cut log, with what it needs
/// to run again. Returns its id, and what could not be kept.
fn log(
    dir: &Path,
    job: &FrozenJob,
    files: Vec<PathBuf>,
    machine: Option<&Machine>,
) -> (Result<String, String>, entry::Unkept) {
    let dirty = job.path.is_some() && job.at_click.is_some_and(|d| d.dirty);
    let logged = entry::Ended {
        id: cutlog::new_id(),
        document: job.document.clone(),
        path: job.path.clone(),
        unsaved_changes: job.again.as_ref().map_or(dirty, |a| a.unsaved_changes),
        machine_name: job.machine_name.clone(),
        steps: vec![StepState::Done; job.steps.len()],
        target: Target::Saved { files },
        end: JobEnd::Done,
        reached: None,
    };
    let entry = entry::of(dir, job, logged, machine);
    let angles = entry::new_angles(dir, job, &entry, machine);
    let kept = stored::not_kept(job).is_none();
    let (appended, unkept) =
        entry::log_then_store(dir, angles, &entry, kept, || entry::store(dir, job, &entry));
    let several = job.steps.len() > 1;
    let logged = appended.map(|()| entry.id).map_err(|e| {
        let files = if several { "files were" } else { "file was" };
        eprintln!("warning: the {files} saved, but the cut log could not be written: {e}");
        format!("The {files} saved, but the cut log could not be written: {e}")
    });
    (logged, unkept)
}

/// Notes the folder of `to` at the machine of `job`, for the next file of the
/// person. An agent's changes nothing.
fn remember(s: &mut Session, job: &FrozenJob, to: &Path, origin: Origin) {
    let (Origin::User, Some(folder)) = (origin, to.parent()) else {
        return;
    };
    let known = |m: &Machine| m.job_files.as_deref() == Some(folder);
    if s.machines.get(&job.machine).is_none_or(known) {
        return;
    }
    let (fresh, written) = Machines::update(&s.config_dir, &s.machines, |all| {
        if let Some(m) = all.list.iter_mut().find(|m| m.id == job.machine) {
            m.job_files = Some(folder.to_path_buf());
        }
    });
    s.take_machines(fresh);
    if let Err(e) = written {
        eprintln!("warning: cannot write {}: {e}", machines::FILE_NAME);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use serde_json::json;

    use super::*;
    use crate::cutlog::CutEntry;
    use crate::jobs::send::click_for_file;
    use crate::prefs::Preferences;

    /// What the disk does wrong.
    #[derive(Clone, Copy)]
    struct Fault {
        part: Part,
        /// How many of these steps go well before.
        after: usize,
        kind: ErrorKind,
        /// Nothing works any more after it: the stick was pulled out.
        for_good: bool,
    }

    thread_local! {
        static FAULT: RefCell<Option<(Fault, bool)>> = const { RefCell::new(None) };
    }

    /// Fails where the test wants the disk to.
    pub(super) fn may(part: Part) -> io::Result<()> {
        FAULT.with_borrow_mut(|f| {
            let Some((fault, broken)) = f else {
                return Ok(());
            };
            if *broken {
                return match fault.for_good {
                    true => Err(fault.kind.into()),
                    false => Ok(()),
                };
            }
            if part != fault.part {
                return Ok(());
            }
            if fault.after > 0 {
                fault.after -= 1;
                return Ok(());
            }
            *broken = true;
            Err(fault.kind.into())
        })
    }

    /// `f` on a disk with that fault, which has to show.
    fn with<R>(fault: Fault, f: impl FnOnce() -> R) -> R {
        FAULT.set(Some((fault, false)));
        let r = f();
        assert!(FAULT.take().unwrap().1, "the fault never came");
        r
    }

    /// A session with a job of three steps for a Jinka, and that job.
    fn three_steps(config: &Path) -> (Mutex<Session>, FrozenJob) {
        let profiles = flatcraft_device::ProfileStore::load(config).unwrap();
        let mut all = Machines::seeded(None);
        let info = profiles
            .plotters()
            .into_iter()
            .find(|p| p.id == "jinka-xl-pro-721");
        all.add(&info.unwrap(), false);
        all.save(config).unwrap();
        let mut s = Session::new(profiles, Preferences::default(), false, config.into());
        let mut run = |id: &str, what| s.execute(id, what, Origin::User).unwrap();
        run("job.set_plotter", json!({ "id": "jinka-xl-pro-721" }));
        for step in 1..=3 {
            if step > 1 {
                run("steps.add", json!({ "after": step - 1 }));
            }
            let o = run(
                "object.add_basic_shape",
                json!({ "kind": "rectangle", "center_mm": [30 * step, 40] }),
            );
            let to = json!({ "ids": [o["id"]], "step": step });
            if step > 1 {
                run("object.set_step", to);
            }
            let values = json!({ "id": step, "speed": 5, "force": 10, "passes": 1 });
            run("steps.set", values);
        }
        let click = click_for_file(&s, s.doc().id(), None, None, None, Origin::User).unwrap();
        let job = click.freeze(None).unwrap().into_job();
        assert_eq!(job.steps.len(), 3);
        (Mutex::new(s), job)
    }

    /// The design is written last: when it cannot be, the job stays whole.
    #[test]
    fn a_full_disk_does_not_lose_the_job() {
        let dir = tempfile::tempdir().unwrap();
        let (_s, job) = three_steps(dir.path());
        assert!(job.design.is_held());
        let entry: CutEntry = serde_json::from_value(json!({
            "id": "e", "date": "2026-12-27T11:00:00Z", "document": "Fox",
            "plotter_id": "p", "plotter": "P", "material_id": "v", "material": "V",
            "mat_id": "m", "mat": "M", "speed": 5, "force": 10, "passes": 1,
            "strategy": "quality",
            "size": { "bytes": 1, "toolpaths": 1, "cut_mm": 1.0, "travel_mm": 1.0 },
            "target": { "kind": "usb" },
        }))
        .unwrap();
        // A folder where the design's file would go.
        let path = crate::jobs::stored::design_path(dir.path(), "e").unwrap();
        std::fs::create_dir_all(path.join("in the way")).unwrap();
        let unkept = entry::store(dir.path(), &job, &entry);
        assert_eq!(unkept.data, None);
        let why = unkept.design.expect("it says why");
        assert!(
            why.starts_with("The design of this job could not be kept"),
            "{why}"
        );
        assert_eq!(crate::jobs::stored::look(dir.path(), "e"), Ok(()));
    }

    /// All files in `dir` with their bytes, the hidden ones too.
    fn files(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let all = std::fs::read_dir(dir).unwrap();
        let mut all: Vec<_> = all
            .map(|f| f.unwrap().path())
            .map(|p| (p.clone(), std::fs::read(&p).unwrap()))
            .collect();
        all.sort();
        all
    }

    /// Nothing about the job is in the config folder.
    fn assert_no_trace(config: &Path) {
        assert!(!cutlog::path(config).exists());
        let all = Machines::read(config).unwrap();
        assert!(all.list.iter().all(|m| m.job_files.is_none()));
    }

    #[test]
    fn a_failed_write_leaves_nothing() {
        let config = tempfile::tempdir().unwrap();
        let (s, job) = three_steps(config.path());
        for (kind, why) in [
            (ErrorKind::StorageFull, "the disk is full"),
            (ErrorKind::ReadOnlyFilesystem, "the disk is write protected"),
            (ErrorKind::NotFound, "its folder is not there any more"),
        ] {
            for part in [Part::Write, Part::Claim, Part::Rename] {
                for after in 0..3 {
                    let out = tempfile::tempdir().unwrap();
                    // The first set is taken, so the second is written.
                    let old = out.path().join(&file_names(&job, "fox")[2]);
                    std::fs::write(&old, "old").unwrap();
                    let before = files(out.path());
                    // The third claim finds the old file.
                    let after = after + if part == Part::Claim { 3 } else { 0 };
                    let fault = Fault {
                        part,
                        after,
                        kind,
                        for_good: false,
                    };
                    let to = out.path().join("fox.plt");
                    let save = || save(&s, &job, &to, Taken::NextFree, Origin::User);
                    let Err(CommandError::Failed(text)) = with(fault, save) else {
                        panic!("{part:?} {after} was saved")
                    };
                    let set = if part == Part::Write { 1 } else { 2 };
                    let name = &set_names(&job, "fox", set)[after % 3];
                    let path = out.path().join(name);
                    assert_eq!(
                        text,
                        format!(
                            "{} could not be saved: {why}. Nothing was saved.",
                            path.display()
                        )
                    );
                    assert_eq!(files(out.path()), before, "{part:?} {after}");
                    assert_no_trace(config.path());
                }
            }
        }
        // The same job goes well afterwards.
        let out = tempfile::tempdir().unwrap();
        let to = out.path().join("fox.plt");
        let saved = save(&s, &job, &to, Taken::NextFree, Origin::User).unwrap();
        assert_eq!(saved.files.len(), 3);
        assert_eq!(files(out.path()).len(), 3);
        assert_eq!(cutlog::read(config.path()).entries.len(), 1);
    }

    #[test]
    fn a_file_that_was_to_be_replaced_keeps_its_bytes() {
        let config = tempfile::tempdir().unwrap();
        let (s, mut job) = three_steps(config.path());
        job.steps.truncate(1);
        let out = tempfile::tempdir().unwrap();
        let to = out.path().join("fox.plt");
        std::fs::write(&to, "old").unwrap();
        let before = files(out.path());
        let fault = Fault {
            part: Part::Write,
            after: 0,
            kind: ErrorKind::StorageFull,
            for_good: false,
        };
        let e = with(fault, || {
            save(&s, &job, &to, Taken::Replace, Origin::User).unwrap_err()
        });
        let text = format!(
            "{} could not be saved: the disk is full. Nothing was saved.",
            to.display()
        );
        assert_eq!(e, CommandError::Failed(text));
        assert_eq!(files(out.path()), before);
        assert_no_trace(config.path());
    }

    /// Nobody can tidy up a stick that is gone, so the text says what may be
    /// on it.
    #[test]
    fn a_stick_that_is_pulled_out_may_keep_a_part() {
        let config = tempfile::tempdir().unwrap();
        let (s, job) = three_steps(config.path());
        for part in [Part::Write, Part::Claim, Part::Rename] {
            let out = tempfile::tempdir().unwrap();
            let fault = Fault {
                part,
                after: 1,
                kind: ErrorKind::NotConnected,
                for_good: true,
            };
            let to = out.path().join("fox.plt");
            let e = with(fault, || {
                save(&s, &job, &to, Taken::Refuse, Origin::User).unwrap_err()
            });
            let path = out.path().join(&file_names(&job, "fox")[1]);
            let text = format!(
                "{} could not be saved: {}. An unfinished file may be left there, so do not cut from it.",
                path.display(),
                io::Error::from(ErrorKind::NotConnected)
            );
            assert_eq!(e, CommandError::Failed(text), "{part:?}");
            assert_no_trace(config.path());

            // What is left: whole files under hidden names, and under the
            // real ones only empty files or whole ones.
            let names = file_names(&job, "fox");
            let bytes = |i: usize| match &job.steps[i].payload {
                Payload::Commands(c) => c.bytes.clone(),
                _ => panic!("no commands"),
            };
            let (hidden, shown): (Vec<_>, Vec<_>) = files(out.path()).into_iter().partition(|f| {
                let name = f.0.file_name().unwrap().to_str().unwrap();
                name.starts_with('.') && name.ends_with(".tmp")
            });
            let shown: Vec<(String, Vec<u8>)> = (shown.into_iter())
                .map(|(p, b)| (p.file_name().unwrap().to_str().unwrap().into(), b))
                .collect();
            let hidden: Vec<Vec<u8>> = hidden.into_iter().map(|f| f.1).collect();
            let named = |i: usize, bytes: Vec<u8>| (names[i].clone(), bytes);
            let (left_hidden, left_shown) = match part {
                Part::Write => (vec![bytes(0)], vec![]),
                Part::Claim => (vec![bytes(0), bytes(1), bytes(2)], vec![named(0, vec![])]),
                _ => (
                    vec![bytes(1), bytes(2)],
                    vec![named(0, bytes(0)), named(1, vec![]), named(2, vec![])],
                ),
            };
            assert_eq!(hidden, left_hidden, "{part:?}");
            assert_eq!(shown, left_shown, "{part:?}");
        }
    }

    /// A name that was taken only to be given back: when that fails, an empty
    /// file is left there and the person has to know.
    #[test]
    fn a_name_that_cannot_be_given_back_is_no_success() {
        let config = tempfile::tempdir().unwrap();
        let (s, job) = three_steps(config.path());
        let names = file_names(&job, "fox");
        // With Refuse the three whole files go first, then the two names.
        for (taken, after) in [(Taken::NextFree, 0), (Taken::Refuse, 3)] {
            let out = tempfile::tempdir().unwrap();
            let old = out.path().join(&names[2]);
            std::fs::write(&old, "old").unwrap();
            let fault = Fault {
                part: Part::Remove,
                after,
                kind: ErrorKind::PermissionDenied,
                for_good: false,
            };
            let to = out.path().join("fox.plt");
            let e = with(fault, || {
                save(&s, &job, &to, taken, Origin::User).unwrap_err()
            });
            let left = out.path().join(&names[0]);
            let text = format!(
                "{} could not be saved: FlatCraft may not write there. An unfinished file may be left there, so do not cut from it.",
                left.display()
            );
            assert_eq!(e, CommandError::Failed(text), "{taken:?}");
            let left = vec![(left, vec![]), (old, b"old".to_vec())];
            assert_eq!(files(out.path()), left, "{taken:?}");
            assert_no_trace(config.path());
        }
    }
}
