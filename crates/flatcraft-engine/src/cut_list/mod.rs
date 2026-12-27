//! The cut list: designs collected to be cut together as one job.
//!
//! [`CutList`] is what a session holds of it; [`store`] is how it lies on
//! disk, one file per entry; [`take`] puts a design on it; [`fits`] says
//! which entries can be cut together; [`ticks`] holds the tick and the
//! number of every row.

pub mod fits;
pub mod store;
pub mod take;
pub mod ticks;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use flatcraft_core::document::{Document, JobSettings};
use serde::{Deserialize, Serialize};

use crate::commands::steps::MAX_NOTE_CHARS;
use crate::jobs::stored::{cut_name, cut_text};
use crate::machines::MachineId;

/// The most copies of one entry.
pub const MAX_COUNT: u32 = 500;

/// How many pieces a row with this number and "left" asks for.
fn wanted(count: u32, left: Option<u32>) -> u32 {
    left.unwrap_or(count)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An entry's id, which is also its file name: letters, digits and `-`.
/// Never reused.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EntryId(pub String);

impl EntryId {
    /// A fresh id (the time and a counter, like the cut log's).
    pub fn generate() -> Self {
        Self(crate::cutlog::new_id())
    }
}

/// One design on the list, without the design itself ([`store::design`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: EntryId,
    pub name: String,
    /// When it was put on the list ([`crate::cutlog::now`]).
    pub date: String,
    pub machine: Option<MachineId>,
    pub machine_name: String,
    /// The names of the plotter preset and the mat of `job`, for the line
    /// that says one is gone. Empty when they were not known.
    #[serde(default)]
    pub plotter_name: String,
    #[serde(default)]
    pub media_name: String,
    pub job: JobSettings,
    pub size_mm: (f64, f64),
    /// How many copies the person wants, 1 to [`MAX_COUNT`].
    pub count: u32,
    /// How many of them are still to cut, when a job did not fit them all.
    pub left: Option<u32>,
}

impl Entry {
    /// How many copies the entry as saved asks for. A click on "Cut
    /// together" asks [`ticks::Ticks::wanted`] instead: the numbers there
    /// may be newer than the entry.
    pub fn wanted(&self) -> u32 {
        wanted(self.count, self.left)
    }

    /// Brings numbers, names and ids within their limits, on write and on
    /// read: anybody can edit the file, and a name is laid out in every
    /// frame. An over-long id is cut like a name, as in a stored job: it
    /// then matches nothing, which the row can say, and the design is not
    /// lost with it.
    fn tidy(&mut self) {
        self.count = self.count.clamp(1, MAX_COUNT);
        self.left = self.left.map(|left| left.clamp(1, self.count));
        cut_name(&mut self.name);
        cut_name(&mut self.date);
        cut_name(&mut self.machine_name);
        cut_name(&mut self.plotter_name);
        cut_name(&mut self.media_name);
        if let Some(machine) = &mut self.machine {
            cut_name(&mut machine.0);
        }
        cut_name(&mut self.job.plotter_id);
        cut_name(&mut self.job.media_id);
        for step in &mut self.job.steps {
            cut_name(&mut step.name);
            cut_text(&mut step.note, MAX_NOTE_CHARS);
            cut_name(&mut step.tool_name);
            cut_name(&mut step.material_id);
            cut_name(&mut step.material_type);
            cut_name(&mut step.material_name);
            step.tool_id.iter_mut().for_each(cut_name);
            step.values_for.iter_mut().for_each(cut_name);
        }
    }
}

/// Writes `entry` and gives it as its file holds it.
fn written(
    config_dir: &Path,
    mut entry: Entry,
    design: &Document,
    picture: &[u8],
) -> io::Result<Entry> {
    entry.tidy();
    store::write(config_dir, &entry, design, picture)?;
    Ok(entry)
}

/// Newest first; the id decides between two of the same date.
fn sort(entries: &mut [Entry]) {
    entries.sort_by(|a, b| (&b.date, &b.id.0).cmp(&(&a.date, &a.id.0)));
}

/// The cut list of a session. Every change is written to disk first and
/// reaches memory only when that worked.
#[derive(Debug, Clone)]
pub struct CutList {
    config_dir: PathBuf,
    entries: Vec<Entry>,
    not_read: Vec<String>,
    revision: u64,
    /// Held by [`take::put`] and [`ticks::save`] while they write.
    gate: Arc<Mutex<()>>,
    /// Held around every change of an existing entry's file, so that
    /// [`ticks::save`], which writes without the session lock, cannot
    /// write back a removed entry. Taken after the session lock, never
    /// before it.
    files: Arc<Mutex<()>>,
}

impl CutList {
    pub fn load(config_dir: &Path) -> Self {
        let listed = store::list(config_dir);
        Self {
            config_dir: config_dir.to_path_buf(),
            entries: listed.entries,
            not_read: listed.not_read,
            revision: 0,
            gate: Arc::default(),
            files: Arc::default(),
        }
    }

    /// Newest first.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The files of the list that could not be read, by name.
    pub fn not_read(&self) -> &[String] {
        &self.not_read
    }

    /// Grows with every change.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Puts `entry` on the list, in place of one with the same id.
    pub fn add(&mut self, entry: Entry, design: &Document, picture: &[u8]) -> io::Result<()> {
        let entry = written(&self.config_dir, entry, design, picture)?;
        self.hold(entry);
        Ok(())
    }

    /// The part of [`CutList::add`] in memory, after [`written`].
    fn hold(&mut self, entry: Entry) {
        self.entries.retain(|e| e.id != entry.id);
        self.entries.push(entry);
        self.changed();
    }

    /// Changes the entry with the id of `entry`; its design and picture
    /// stay.
    pub fn update(&mut self, mut entry: Entry) -> io::Result<()> {
        entry.tidy();
        let Some(at) = self.entries.iter().position(|e| e.id == entry.id) else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "this design is not on the cut list",
            ));
        };
        {
            let _writing = lock(&self.files);
            store::write_head(&self.config_dir, &entry)?;
        }
        self.entries[at] = entry;
        self.changed();
        Ok(())
    }

    /// Takes the entry off the list and deletes its file. An id that is
    /// not on the list is no error and touches nothing: a file that could
    /// not be read stays.
    pub fn remove(&mut self, id: &EntryId) -> io::Result<()> {
        if !self.entries.iter().any(|e| e.id == *id) {
            return Ok(());
        }
        {
            let _writing = lock(&self.files);
            store::remove(&self.config_dir, id)?;
        }
        self.entries.retain(|e| e.id != *id);
        self.changed();
        Ok(())
    }

    /// Takes over the number and "left" that [`ticks::save`] wrote.
    fn hold_numbers(&mut self, written: &Entry) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == written.id) {
            entry.count = written.count;
            entry.left = written.left;
            self.changed();
        }
    }

    fn changed(&mut self) {
        sort(&mut self.entries);
        self.revision += 1;
    }
}
