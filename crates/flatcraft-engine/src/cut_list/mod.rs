//! The cut list: designs collected to be cut together as one job.
//!
//! [`CutList`] is what a session holds of it; [`store`] is how it lies on
//! disk, one file per entry; [`take`] puts a design on it; [`fits`] says
//! which entries can be cut together; [`ticks`] holds the tick and the
//! number of every row; [`sheet`] packs the ticked ones onto one sheet;
//! [`send`] makes one job of that sheet; [`out`] notes the pieces that are in
//! a job.

pub mod fits;
pub mod out;
pub mod send;
pub mod sheet;
pub mod store;
pub mod take;
pub mod ticks;

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Instant, SystemTime};

use flatcraft_core::document::{Document, JobSettings, Mirror};
use serde::{Deserialize, Serialize};

use crate::commands::steps::MAX_NOTE_CHARS;
use crate::file_watch::{Look, Seen};
use crate::jobs::stored::{Unusable, cut_name, cut_text};
use crate::locks::{self, CutListLock};
use crate::machines::MachineId;
use crate::session::Session;

use out::{Out, Run};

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

/// A design in a joined job, with the number of its pieces that are really in
/// that job. Kept with the job and in the journal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CutDesign {
    /// Its entry on the cut list; `None` for one that came from a job under
    /// Recent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    pub name: String,
    pub count: u32,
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
    /// The pieces that are in a job which is not over.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub out: Vec<Out>,
}

impl Entry {
    /// How many copies the entry as saved asks for. A click on "Cut
    /// together" asks [`ticks::Ticks::wanted`] instead: the numbers there
    /// may be newer than the entry.
    pub fn wanted(&self) -> u32 {
        wanted(self.count, self.left)
    }

    /// The person wants `count` of it now, and nothing of before counts any
    /// more: not what was left, and nothing comes back from a job.
    pub(crate) fn want(&mut self, count: u32) {
        self.count = count;
        self.left = None;
        self.out.iter_mut().for_each(|o| o.pieces = 0);
    }

    /// Answers the question how to mirror this design, as its card in
    /// Prepare does ([`fits::asks_mirror`]).
    pub fn answer_mirror(&mut self, mirror: Mirror) {
        self.job.mirror = Some(mirror);
        // It is asked only for material that is cut from the back.
        self.job.mirror_for_plain = false;
    }

    /// Brings numbers, names and ids within their limits, on write and on
    /// read: anybody can edit the file, and a name is laid out in every
    /// frame. An over-long id is cut like a name, as in a stored job: it
    /// then matches nothing, which the row can say, and the design is not
    /// lost with it.
    fn tidy(&mut self) {
        self.count = self.count.clamp(1, MAX_COUNT);
        self.left = self.left.map(|left| left.clamp(1, self.count));
        out::tidy(&mut self.out);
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
///
/// A new entry comes with [`take::put`] or [`CutList::add`]. One that is on
/// the list is changed only by [`change`] and [`set`] and taken off only by
/// [`remove`] or, with an Undo, [`take_off`] and [`put_back`].
///
/// Lock order, for those five, [`take::put`] and [`ticks::save`]: first the
/// writers' gate, which is held for one whole change, then the session
/// lock, held only to look at the list and to change it in memory. So
/// changes of the list never overlap, each one sees the one before, and no
/// write happens under the session lock. None of them may be called while
/// the session lock is held.
///
/// Another FlatCraft process may change the same list. A change is made to
/// what the file has at that moment, under a lock between the processes
/// ([`CutListLock`]), and [`follow`] takes over what the others changed.
#[derive(Debug, Clone)]
pub struct CutList {
    config_dir: PathBuf,
    entries: Vec<Entry>,
    not_read: Vec<String>,
    revision: u64,
    /// The numbers [`set`] gave since [`CutList::take_counts_set`].
    counts_set: HashMap<EntryId, u32>,
    /// The writers' gate.
    gate: Arc<Mutex<()>>,
    /// The folder as it was read last.
    seen: Seen<Option<SystemTime>>,
    run: Run,
}

impl CutList {
    pub fn load(config_dir: &Path) -> Self {
        let listed = store::list(config_dir);
        Self {
            config_dir: config_dir.to_path_buf(),
            entries: listed.entries,
            not_read: listed.not_read,
            revision: 0,
            counts_set: HashMap::new(),
            gate: Arc::default(),
            seen: Seen::default(),
            run: Run::default(),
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

    /// The numbers that [`set`] gave since the last call. The window has the
    /// numbers in its own [`ticks::Ticks`], which may be newer than an entry:
    /// one of these counts there as if the person had typed it.
    pub fn take_counts_set(&mut self) -> Vec<(EntryId, u32)> {
        self.counts_set.drain().collect()
    }

    pub(crate) fn gate(&self) -> Arc<Mutex<()>> {
        Arc::clone(&self.gate)
    }

    pub(crate) fn set_gate(&mut self, gate: Arc<Mutex<()>>) {
        self.gate = gate;
    }

    /// Whether the folder may have changed since it was read last, so that
    /// [`follow`] is worth a thread. For every frame of the window: it only
    /// asks for the time of the folder. Every change of an entry renames a
    /// file in there.
    pub fn may_have_changed(&mut self) -> bool {
        let folder = std::fs::metadata(self.config_dir.join(store::DIR));
        let stamp = folder.ok().map(|m| m.modified().ok());
        self.seen.due(stamp, Instant::now(), Look::Frame)
    }

    /// The entries that have a mark of another run of FlatCraft, which may be
    /// gone ([`give_back`]).
    pub fn marked_by_others(&self) -> impl Iterator<Item = &EntryId> {
        let own = self.run.id();
        let marked = move |e: &&Entry| e.other_runs(own.as_deref()).next().is_some();
        self.entries.iter().filter(marked).map(|e| &e.id)
    }

    /// `e` as [`give_back`] would leave it, when a run that is gone had
    /// pieces of it out. It looks at the disk for an entry with a mark.
    pub(crate) fn after_a_crash(&self, e: &Entry) -> Option<Entry> {
        let gone = out::gone(&self.config_dir, [e], self.run.id().as_deref());
        e.given_back(&gone)
    }

    /// FlatCraft closes, and every job of this run counts as over: what is
    /// still marked is found at the next start.
    pub fn end_run(&self) {
        self.run.end();
    }

    /// How many calls hold or wait for the writers' gate; for tests.
    #[doc(hidden)]
    pub fn writers(&self) -> usize {
        Arc::strong_count(&self.gate) - 1
    }

    /// Puts a new entry on the list. An id that is on it is refused: that
    /// entry is changed with [`change`].
    pub fn add(&mut self, entry: Entry, design: &Document, picture: &[u8]) -> io::Result<()> {
        if self.get(&entry.id).is_some() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "this design is on the cut list already",
            ));
        }
        let entry = written(&self.config_dir, entry, design, picture)?;
        self.hold(entry);
        Ok(())
    }

    fn get(&self, id: &EntryId) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == *id)
    }

    /// Takes `entry`, as its file holds it, into memory, in place of one
    /// with the same id.
    fn hold(&mut self, entry: Entry) {
        self.entries.retain(|e| e.id != entry.id);
        self.entries.push(entry);
        self.changed();
    }

    /// The entry `id` is not on the list any more.
    fn let_go(&mut self, id: &EntryId) {
        self.entries.retain(|e| e.id != *id);
        self.counts_set.remove(id);
        self.changed();
    }

    /// Takes over what the folder had at `now`. True when that is news.
    fn took(&mut self, listed: store::Listed, now: Instant) -> bool {
        let store::Listed {
            mut entries,
            mut not_read,
        } = listed;
        // The folder is there and cannot be read: nothing is known.
        if not_read == [store::DIR] {
            self.seen.read(now, false);
            return false;
        }
        // One that was read before and cannot be read now stays as it is: the
        // file may be busy for a moment.
        let all = not_read.len();
        for e in &self.entries {
            let file = format!("{}.{}", e.id.0, store::EXTENSION);
            if let Some(i) = not_read.iter().position(|f| *f == file) {
                not_read.remove(i);
                entries.push(e.clone());
            }
        }
        self.seen.read(now, not_read.len() == all);
        sort(&mut entries);
        if entries == self.entries && not_read == self.not_read {
            return false;
        }
        self.counts_set
            .retain(|id, _| entries.iter().any(|e| e.id == *id));
        self.entries = entries;
        self.not_read = not_read;
        self.changed();
        true
    }

    fn changed(&mut self) {
        sort(&mut self.entries);
        self.revision += 1;
    }
}

/// Reads the list again and takes over what another FlatCraft process
/// changed. True when something did.
///
/// Call it without the session lock ([`CutList`]).
pub fn follow(session: &Mutex<Session>) -> bool {
    let gate = lock(session).cut_list.gate.clone();
    let _one = lock(&gate);
    let config_dir = lock(session).cut_list.config_dir.clone();
    // Before the read: a change in between only means one more read.
    let now = Instant::now();
    let listed = store::list(&config_dir);
    lock(session).cut_list.took(listed, now)
}

/// The entries that [`give_back`] has something to do for: a process that had
/// pieces of them out is gone. That changes no file, so [`follow`] does not
/// see it.
///
/// Call it without the session lock: it looks at the disk.
pub fn crashed_elsewhere(session: &Mutex<Session>) -> HashSet<EntryId> {
    let (config_dir, own, entries) = {
        let list = &lock(session).cut_list;
        let marked = list.entries.iter().filter(|e| !e.out.is_empty());
        let marked: Vec<Entry> = marked.cloned().collect();
        (list.config_dir.clone(), list.run.id(), marked)
    };
    let gone = out::gone(&config_dir, &entries, own.as_deref());
    let back = entries
        .into_iter()
        .filter(|e| e.given_back(&gone).is_some());
    back.map(|e| e.id).collect()
}

/// What [`give_back`] did.
#[derive(Debug, Default)]
pub struct GivenBack {
    /// The names of the designs that have their pieces again.
    pub names: Vec<String>,
    /// Why others could not be written, with the name of the first.
    pub failed: Option<(String, io::Error)>,
}

/// Gives the pieces back that a FlatCraft process had in a job when it
/// crashed or was closed ([`out`]). A process that is still there keeps its
/// marks. The person has to be told about every design that is named: some of
/// it may be cut.
///
/// Call it without the session lock ([`CutList`]).
pub fn give_back(session: &Mutex<Session>) -> GivenBack {
    let (config_dir, own, marked) = {
        let list = &lock(session).cut_list;
        let marked = list.entries.iter().filter(|e| !e.out.is_empty());
        let marked: Vec<Entry> = marked.cloned().collect();
        (list.config_dir.clone(), list.run.id(), marked)
    };
    let gone = out::gone(&config_dir, &marked, own.as_deref());
    let mut done = GivenBack::default();
    for e in marked.iter().filter(|e| e.given_back(&gone).is_some()) {
        let mut back = false;
        let f = |entry: &mut Entry| {
            if let Some(new) = entry.given_back(&gone) {
                *entry = new;
                back = true;
            }
        };
        match change_and(session, &e.id, f, store::write_head, |_, _| ()) {
            // Another window may have been faster, and says so itself.
            Ok(entry) => done.names.extend(entry.filter(|_| back).map(|e| e.name)),
            Err(why) => {
                done.failed.get_or_insert((e.name.clone(), why));
            }
        }
    }
    for run in &gone {
        locks::clean_up_after(&config_dir, run);
    }
    done
}

/// Changes the entry `id` of the list: `f` gets it as its file has it now,
/// and what it leaves is written and then held. Design and picture stay, and
/// so does the id. False when the entry is not on the list (any more); then
/// nothing is written.
///
/// Call it without the session lock ([`CutList`]). Never call [`change`],
/// [`set`], [`remove`], [`take_off`], [`put_back`], [`follow`],
/// [`give_back`], [`ticks::save`] or [`take::put`] while holding the session lock or inside `f`: they wait for
/// each other and nothing goes on.
pub fn change(
    session: &Mutex<Session>,
    id: &EntryId,
    f: impl FnOnce(&mut Entry),
) -> io::Result<bool> {
    change_writing(session, id, f, store::write_head)
}

/// [`change`] with the write given, for tests.
#[doc(hidden)]
pub fn change_writing(
    session: &Mutex<Session>,
    id: &EntryId,
    f: impl FnOnce(&mut Entry),
    write: impl FnOnce(&Path, &Entry) -> io::Result<()>,
) -> io::Result<bool> {
    change_and(session, id, f, write, |_, _| ()).map(|entry| entry.is_some())
}

/// Gives the entry `id` a name, a number or both, for somebody who is not at
/// the window; the entry then. A number ends "left", and the window takes it
/// over ([`CutList::take_counts_set`]). `None` when the entry is not on the
/// list (any more).
///
/// Call it without the session lock ([`CutList`]).
pub fn set(
    session: &Mutex<Session>,
    id: &EntryId,
    name: Option<String>,
    count: Option<u32>,
) -> io::Result<Option<Entry>> {
    let f = |entry: &mut Entry| {
        if let Some(name) = name {
            entry.name = name;
        }
        if let Some(count) = count {
            entry.want(count);
        }
    };
    change_and(session, id, f, store::write_head, |list, entry| {
        if count.is_some() {
            list.counts_set.insert(entry.id.clone(), entry.count);
        }
    })
}

/// [`change_writing`] that gives the entry it left, and does `also` to the
/// list in the moment it takes that over.
fn change_and(
    session: &Mutex<Session>,
    id: &EntryId,
    f: impl FnOnce(&mut Entry),
    write: impl FnOnce(&Path, &Entry) -> io::Result<()>,
    also: impl FnOnce(&mut CutList, &Entry),
) -> io::Result<Option<Entry>> {
    let gate = lock(session).cut_list.gate.clone();
    let _one = lock(&gate);
    let (config_dir, held) = {
        let list = &lock(session).cut_list;
        let Some(entry) = list.get(id) else {
            return Ok(None);
        };
        (list.config_dir.clone(), entry.clone())
    };
    let _between_processes = CutListLock::wait(&config_dir);
    let mut entry = match store::head(&config_dir, id) {
        Ok(entry) => entry,
        // Another FlatCraft took it off the list.
        Err(Unusable::Missing) => {
            lock(session).cut_list.let_go(id);
            return Ok(None);
        }
        // The write refuses it and knows why.
        Err(_) => held,
    };
    f(&mut entry);
    entry.id = id.clone();
    entry.tidy();
    write(&config_dir, &entry)?;
    let list = &mut lock(session).cut_list;
    also(list, &entry);
    list.hold(entry.clone());
    Ok(Some(entry))
}

/// Takes the entry `id` off the list and deletes its file. An id that is
/// not on the list is no error and touches nothing: a file that could not
/// be read stays.
///
/// Call it without the session lock ([`CutList`]).
pub fn remove(session: &Mutex<Session>, id: &EntryId) -> io::Result<()> {
    remove_after(session, id, |_, _| Ok(())).map(drop)
}

/// [`remove`], with `first` done to the entry before its file goes; an
/// error of it stops the removal. `None` when the entry is not on the list.
fn remove_after<T>(
    session: &Mutex<Session>,
    id: &EntryId,
    first: impl FnOnce(&Path, &Entry) -> io::Result<T>,
) -> io::Result<Option<T>> {
    let gate = lock(session).cut_list.gate.clone();
    let _one = lock(&gate);
    let (config_dir, entry) = {
        let list = &lock(session).cut_list;
        let Some(entry) = list.get(id) else {
            return Ok(None);
        };
        (list.config_dir.clone(), entry.clone())
    };
    let _between_processes = CutListLock::wait(&config_dir);
    // Its file may be newer than what is held.
    let entry = store::head(&config_dir, id).unwrap_or(entry);
    let got = first(&config_dir, &entry)?;
    store::remove(&config_dir, id)?;
    lock(session).cut_list.let_go(id);
    Ok(Some(got))
}

/// An entry taken off the list, with all of its file, so that Undo can put
/// it back ([`put_back`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Removed {
    entry: Entry,
    file: Vec<u8>,
}

impl Removed {
    /// The entry as it was saved last.
    pub fn entry(&self) -> &Entry {
        &self.entry
    }
}

/// [`remove`] for a person, who may want it back with [`put_back`]. `None`
/// when there is nothing to put back: the entry was not on the list, or its
/// file is gone already.
///
/// Call it without the session lock ([`CutList`]).
pub fn take_off(session: &Mutex<Session>, id: &EntryId) -> io::Result<Option<Removed>> {
    let removed = remove_after(session, id, |config_dir, entry| {
        let file = store::read_file(config_dir, id)?;
        Ok(file.map(|file| Removed {
            entry: entry.clone(),
            file,
        }))
    });
    removed.map(Option::flatten)
}

/// Undo of [`take_off`]: the entry is back under its old id, so at its old
/// place, and its file is the one it had. Also when the list is full by
/// now: this adds nothing the person did not have. One that is on the list
/// again already stays as it is. After an error it can be tried again.
///
/// Call it without the session lock ([`CutList`]).
pub fn put_back(session: &Mutex<Session>, removed: &Removed) -> io::Result<()> {
    let gate = lock(session).cut_list.gate.clone();
    let _one = lock(&gate);
    let config_dir = {
        let list = &lock(session).cut_list;
        if list.get(&removed.entry.id).is_some() {
            return Ok(());
        }
        list.config_dir.clone()
    };
    let _between_processes = CutListLock::wait(&config_dir);
    store::write_file(&config_dir, &removed.entry.id, &removed.file)?;
    lock(session).cut_list.hold(removed.entry.clone());
    Ok(())
}
