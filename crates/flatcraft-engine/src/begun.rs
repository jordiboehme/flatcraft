//! Notes about jobs that are cut right now: `cutting/<entry id>.json` in the
//! config dir. A job gets its line in the cut log and its outline when it is
//! over. When FlatCraft crashes, is killed or is closed before that, the note
//! is all that says that something was cut there.
//!
//! The runner writes the note right before the first byte of a step that can
//! cut, and again after each step that more steps follow. It holds the log
//! entry as it has to be when nothing more is heard of the job: the steps that
//! ended as they ended, the one that was under way as failed, the job as
//! [`cutlog::CLOSED_WHILE_CUT`]. The outline of these steps is written before
//! it, to where [`outlines`] keeps it. When the job is over, its line and its
//! outline are stored first and the note goes last, so a crash between the two
//! gives one entry and not two.
//!
//! [`take_in`] turns the notes that a run left behind into log entries, ticked
//! like a job that ended. A run holds a lock ([`crate::locks::RunLock`]), so
//! the note of a window that is still open is left alone.
//!
//! Only jobs of a plotter on a mat get one: nothing else counts as an earlier
//! cut. A file that cannot be read stays where it is, and the person is told.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use flatcraft_device::fsio;
use serde::{Deserialize, Serialize};

use crate::cutlog::{self, CutEntry, Target};
use crate::jobs::state::FrozenJob;
use crate::jobs::stored::{
    self, Unusable, WriteError, delete, from_json, is_old, plain_id, temp_target, to_json, unfit,
};
use crate::{earlier, locks, outlines};

/// The folder in the config dir.
pub const DIR: &str = "cutting";
/// Goes up with every change an older FlatCraft cannot read. A new optional
/// field needs nothing.
pub const FORMAT_VERSION: u32 = 1;

const KIND: &str = "flatcraft-cutting";
const EXTENSION: &str = "json";
/// The limit of one file, on write and on read.
const MAX_FILE: u64 = 4 * 1024 * 1024;

/// What says whether this FlatCraft can read the rest.
#[derive(Deserialize)]
struct Head {
    kind: String,
    format_version: u64,
}

#[derive(Serialize, Deserialize)]
struct NoteFile {
    kind: String,
    format_version: u32,
    /// The run of FlatCraft that cuts it ([`crate::locks::RunLock`]).
    run: String,
    /// Its line in the log, should nothing more be heard of it.
    entry: CutEntry,
    /// For each step whether the next one is cut on the same sheet.
    stays: Vec<bool>,
}

/// Where the note of the job `entry_id` is; `None` for an id that is no plain
/// name.
pub fn path(config_dir: &Path, entry_id: &str) -> Option<PathBuf> {
    plain_id(entry_id).then(|| config_dir.join(DIR).join(format!("{entry_id}.{EXTENSION}")))
}

/// The entry id in the name of a note.
fn entry_of(name: &str) -> Option<&str> {
    let (id, extension) = name.rsplit_once('.')?;
    (extension == EXTENSION && plain_id(id)).then_some(id)
}

/// Whether a job like `job` gets a note: a plotter cuts it on a mat.
pub(crate) fn is_noted(job: &FrozenJob) -> bool {
    outlines::takes_room(job) && !outlines::on_a_roll(job)
}

/// Writes the note of `job`, cut by the run `run`, crash-safely, and the
/// outline of the steps it began. `entry` is its line in the log, should
/// nothing more be heard of it. An outline that cannot be written is only a
/// warning: without one the entry still says that something was cut.
pub(crate) fn write(
    config_dir: &Path,
    job: &FrozenJob,
    run: &str,
    entry: CutEntry,
) -> Result<(), WriteError> {
    let path = path(config_dir, &entry.id).ok_or_else(|| unfit("the id is no plain name"))?;
    let dir = config_dir.join(DIR);
    if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_symlink()) {
        return Err(unfit("the folder cutting is a link to another place"));
    }
    if let Err(e) = outlines::write_begun(config_dir, job, &entry) {
        say_on_stderr!("warning: the outline of the job that is cut now could not be kept: {e}");
    }
    let note = NoteFile {
        kind: KIND.into(),
        format_version: FORMAT_VERSION,
        run: run.into(),
        entry,
        stays: job.steps.iter().map(|s| s.step.mat_stays_loaded).collect(),
    };
    let bytes = to_json(&note, MAX_FILE)?;
    std::fs::create_dir_all(&dir)?;
    fsio::write_atomic(&path, &bytes)?;
    Ok(())
}

/// Takes the note of the job `entry_id` away: it is over.
pub(crate) fn remove(config_dir: &Path, entry_id: &str) {
    if let Some(path) = path(config_dir, entry_id) {
        delete(&path);
    }
}

/// The jobs that have a note.
pub(crate) fn noted(config_dir: &Path) -> Vec<String> {
    let files = std::fs::read_dir(config_dir.join(DIR));
    let names = (files.into_iter().flatten().flatten()).map(|f| f.file_name());
    names
        .filter_map(|name| entry_of(name.to_str()?).map(str::to_string))
        .collect()
}

fn read(config_dir: &Path, entry_id: &str) -> Result<NoteFile, Unusable> {
    let path = path(config_dir, entry_id).ok_or(Unusable::Missing)?;
    stored::open_file(&path, MAX_FILE)?;
    let json = std::fs::read(&path).map_err(|_| Unusable::Damaged)?;
    let head: Head = from_json(&json)?;
    if head.kind != KIND {
        return Err(Unusable::Damaged);
    }
    if head.format_version > u64::from(FORMAT_VERSION) {
        return Err(Unusable::Newer);
    }
    let note: NoteFile = from_json(&json)?;
    let e = &note.entry;
    let good = note.format_version == FORMAT_VERSION
        && e.id == entry_id
        && e.target == Target::Usb
        && !e.steps.is_empty()
        && e.steps.len() == note.stays.len();
    if !good {
        return Err(Unusable::Damaged);
    }
    Ok(note)
}

/// Turns the notes of runs that are gone into entries of the cut log, ticked
/// as earlier cuts where that is on. Returns what to tell the person, when
/// there is something they have to know. Quick without notes.
pub(crate) fn take_in(config_dir: &Path) -> Option<String> {
    let mut told = None;
    outlines::guarded(|| told = take_in_all(config_dir));
    told
}

fn take_in_all(config_dir: &Path) -> Option<String> {
    let dir = config_dir.join(DIR);
    if !std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
        return None;
    }
    sweep_temps(&dir);
    if noted(config_dir).is_empty() {
        return None;
    }
    // Two windows that start at once: the second finds nothing left.
    let _between_processes = locks::NotesLock::wait(config_dir);
    let mut told = Vec::new();
    let mut ids = noted(config_dir);
    // The ids begin with the time, so the oldest comes first in the log.
    ids.sort();
    for id in ids {
        let file = || dir.join(format!("{id}.{EXTENSION}")).display().to_string();
        match read(config_dir, &id) {
            Ok(note) if locks::is_running(config_dir, &note.run) => {}
            Ok(note) => {
                if let Err(why) = take_in_one(config_dir, &note) {
                    say_on_stderr!("warning: {} stays: {why}", file());
                    told.push(not_taken_in(&note.entry.document));
                }
            }
            // It ended meanwhile.
            Err(Unusable::Missing) => {}
            Err(why) => {
                let text = unread(why == Unusable::Newer, &file());
                say_on_stderr!("warning: {text}");
                told.push(text);
            }
        }
    }
    (!told.is_empty()).then(|| told.join("\n"))
}

/// The note `file` cannot be read.
fn unread(newer: bool, file: &str) -> String {
    let why = match newer {
        true => "It is from a newer FlatCraft.",
        false => "It is damaged.",
    };
    format!(
        "FlatCraft was closed while a job was cut, and I can't read the note about it. {why} Look at the sheet on the mat before you cut on it. Then you can delete the file {file}."
    )
}

fn not_taken_in(document: &str) -> String {
    format!(
        "FlatCraft was closed while \"{document}\" was cut, and I could not add it to the earlier cuts. Look at the sheet on the mat before you cut on it. I try again at the next start."
    )
}

fn take_in_one(config_dir: &Path, note: &NoteFile) -> Result<(), String> {
    let e = &note.entry;
    let log = cutlog::read(config_dir);
    if log.removed.contains(&e.id) {
        outlines::remove(config_dir, std::slice::from_ref(&e.id));
        remove(config_dir, &e.id);
        return Ok(());
    }
    // It is there already when the crash came after the job had ended.
    if log.get(&e.id).is_none() {
        cutlog::append_cut(config_dir, Vec::new(), e).map_err(|e| e.to_string())?;
    }
    earlier::tick_logged(config_dir, e, &note.stays)?;
    remove(config_dir, &e.id);
    Ok(())
}

/// Deletes what a crash in the middle of a write left.
fn sweep_temps(dir: &Path) {
    let now = SystemTime::now();
    for file in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = file.file_name();
        let ours = name.to_str().and_then(temp_target).and_then(entry_of);
        if ours.is_some() && is_old(&file, now) {
            delete(&file.path());
        }
    }
}
