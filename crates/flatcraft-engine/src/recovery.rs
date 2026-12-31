//! Recovery copies: every document with unsaved changes is written now and
//! then into `<config_dir>/recovery/<started_unix_ms>-<pid>/`, one folder
//! per running window process, never over or next to the person's own
//! file. After a crash the next start finds the copies of processes that
//! are gone and offers them on Home.
//!
//! A folder belongs to a live process while the lock file next to it,
//! `<started_unix_ms>-<pid>.lock`, is locked ([`std::fs::File::try_lock`]).
//! The lock file is made and locked before the folder, so a folder whose
//! lock can be taken, or that has no lock file, belongs to a process that
//! is gone, and its copies are recovered. The lock sits beside the folder,
//! not in it, because Windows cannot rename or remove a folder while a file
//! in it is open. In a folder:
//!
//! - `<doc_id>.flatcraft`: the document as a normal project archive, no
//!   thumbnail.
//! - `<doc_id>.json`: its sidecar ([`Entry`]). Written last and removed
//!   first, so a copy without its sidecar does not count.
//!
//! File names use only the doc id; the document's name stays in the
//! sidecar.
//!
//! A recovered copy is taken by one window only: opening or discarding it
//! first renames its sidecar away, which only one process can do. An open
//! moves the copy into the opening window's own folder under a claim id
//! (an id with [`CLAIM_BIT`] set, never a document's), so the work is on
//! disk at every moment, and [`prune`] leaves claimed copies alone.

use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, TryLockError as MutexTryLockError};
use std::time::{Duration, SystemTime};

use flatcraft_core::document::Document;
use flatcraft_core::fsio;
use flatcraft_core::project;
use serde::{Deserialize, Serialize};

use crate::session::{DocState, Session};

/// The folder in the config dir that holds the process folders.
pub const DIR: &str = "recovery";
/// How often the window writes the copies of changed documents.
pub const AUTOSAVE_INTERVAL: Duration = Duration::from_secs(30);
/// The panic hook flushes at most once in this time.
pub const FLUSH_GAP: Duration = Duration::from_secs(2);
/// The name of a copy of a document without a path.
pub const UNTITLED: &str = "Untitled project";
/// Set in the id of a copy being opened
/// ([`crate::unlocked::open_recovered`]): document ids never reach it.
pub const CLAIM_BIT: u64 = 1 << 63;

const LOCK_EXT: &str = "lock";
const ARCHIVE_EXT: &str = "flatcraft";
const SIDECAR_EXT: &str = "json";
/// Marks a claimed copy that must outlive a normal exit (`<id>.keep`).
const KEEP_EXT: &str = "keep";
/// A lock file without its folder is removed only when it is older than
/// this: a starting process makes the folder right after its lock.
const ORPHAN_LOCK_AGE: Duration = Duration::from_secs(60);

/// This process's recovery folder, locked for as long as the value lives.
/// Dropping it without [`Instance::remove`] leaves the folder, unlocked,
/// as a crash does.
pub struct Instance {
    dir: PathBuf,
    lock: File,
}

/// The lock file of the process folder `dir`: `<dir>.lock`, next to it.
fn lock_of(dir: &Path) -> PathBuf {
    let mut name = dir.file_name().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(LOCK_EXT);
    dir.with_file_name(name)
}

/// Makes and locks this process's folder `recovery/<now_unix_ms>-<pid>`:
/// the lock file `recovery/<now_unix_ms>-<pid>.lock` is made and locked
/// first, the folder only then, so [`found`] never sees a live folder
/// that is not locked.
pub fn claim(config_dir: &Path, now_unix_ms: u64) -> io::Result<Instance> {
    let root = config_dir.join(DIR);
    fs::create_dir_all(&root)?;
    let dir = root.join(format!("{now_unix_ms}-{}", std::process::id()));
    let lock_path = lock_of(&dir);
    let lock = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&lock_path)?;
    let made = lock
        .try_lock()
        .map_err(|e| match e {
            TryLockError::Error(e) => e,
            TryLockError::WouldBlock => io::Error::new(
                io::ErrorKind::WouldBlock,
                "the new recovery lock is locked already",
            ),
        })
        .and_then(|()| fs::create_dir(&dir));
    match made {
        Ok(()) => Ok(Instance { dir, lock }),
        Err(e) => {
            drop(lock);
            let _ = fs::remove_file(&lock_path);
            Err(e)
        }
    }
}

impl Instance {
    /// The folder the copies of this process go to.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Deletes the folder with every copy in it, then unlocks and deletes
    /// the lock file: a normal exit. A recovered copy that could not go
    /// back to its folder after a failed open (marked `<id>.keep`) stays:
    /// then only the other files go, and the folder, without its lock, is
    /// found on the next start like the folder of a crash.
    pub fn remove(self) -> io::Result<()> {
        let Self { dir, lock } = self;
        let kept = kept_in(&dir);
        let removed = if kept.is_empty() {
            remove_dir(&dir)
        } else {
            remove_all_but(&dir, &kept)
        };
        let _ = lock.unlock();
        drop(lock);
        let _ = fs::remove_file(lock_of(&dir));
        removed
    }
}

/// The ids of the copies in `dir` marked to stay (`<id>.keep`).
fn kept_in(dir: &Path) -> BTreeSet<u64> {
    let Ok(entries) = fs::read_dir(dir) else {
        return BTreeSet::new();
    };
    entries
        .filter_map(|e| {
            let path = e.ok()?.path();
            if path.extension()? != KEEP_EXT {
                return None;
            }
            path.file_stem()?.to_str()?.parse().ok()
        })
        .collect()
}

/// Removes every file in `dir` except the copies of `kept`.
fn remove_all_but(dir: &Path, kept: &BTreeSet<u64>) -> io::Result<()> {
    for e in fs::read_dir(dir)?.filter_map(Result::ok) {
        let path = e.path();
        if copy_file(&path).is_some_and(|(id, _)| kept.contains(&id)) {
            continue;
        }
        remove_file(&path)?;
    }
    Ok(())
}

fn remove_dir(dir: &Path) -> io::Result<()> {
    match fs::remove_dir_all(dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The sidecar of a copy (`<doc_id>.json`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Entry {
    /// The file stem of the document's path, else [`UNTITLED`].
    pub name: String,
    /// The document's own file, if it had one.
    pub original: Option<PathBuf>,
    /// When the copy was taken, unix seconds.
    pub saved_unix_s: u64,
    /// How many objects the document has.
    pub objects: usize,
}

/// A copy to write: taken under the session lock ([`copies`]), written
/// without it ([`Pending::write`]).
pub struct Pending {
    pub doc_id: u64,
    pub revision: u64,
    pub entry: Entry,
    document: Document,
}

/// A copy of every dirty document whose revision is not the one in
/// `written` (doc id to the revision of its last copy). Cheap: the
/// document's shapes and sources are shared `Arc`s. None of a document whose
/// groups by shape wait for the end of a run of moves: they do not lie where
/// they belong. Its copy comes later ([`Session::is_moving`]).
pub fn copies(s: &Session, written: &HashMap<u64, u64>, now_unix_s: u64) -> Vec<Pending> {
    let is_new = |st: &DocState| written.get(&st.id()) != Some(&st.revision());
    copies_of(s, now_unix_s, |st| !st.waits() && is_new(st))
}

/// A copy of every dirty document that `wanted` says.
fn copies_of(s: &Session, now_unix_s: u64, wanted: impl Fn(&DocState) -> bool) -> Vec<Pending> {
    s.docs
        .iter()
        .filter(|st| st.dirty && wanted(st))
        .map(|st| {
            let mut document = st.document.clone();
            s.names(st.id()).put_into(&mut document);
            (st, document)
        })
        .map(|(st, document)| Pending {
            doc_id: st.id(),
            revision: st.revision(),
            entry: Entry {
                name: st.path.as_deref().and_then(Path::file_stem).map_or_else(
                    || UNTITLED.to_string(),
                    |n| n.to_string_lossy().into_owned(),
                ),
                original: st.path.clone(),
                saved_unix_s: now_unix_s,
                objects: st.document.objects.len(),
            },
            document,
        })
        .collect()
}

impl Pending {
    /// Writes `<doc_id>.flatcraft`, then `<doc_id>.json`, each crash-safe,
    /// into `dir`.
    pub fn write(&self, dir: &Path) -> io::Result<()> {
        let bytes = project::to_archive(&self.document, None)
            .and_then(|a| a.to_bytes())
            .map_err(io::Error::other)?;
        fsio::write_atomic(&archive_in(dir, self.doc_id), &bytes)?;
        write_sidecar(dir, self.doc_id, &self.entry)
    }
}

fn write_sidecar(dir: &Path, doc_id: u64, entry: &Entry) -> io::Result<()> {
    let sidecar = serde_json::to_vec_pretty(entry).map_err(io::Error::other)?;
    fsio::write_atomic(&sidecar_in(dir, doc_id), &sidecar)
}

fn archive_in(dir: &Path, doc_id: u64) -> PathBuf {
    dir.join(format!("{doc_id}.{ARCHIVE_EXT}"))
}

fn sidecar_in(dir: &Path, doc_id: u64) -> PathBuf {
    dir.join(format!("{doc_id}.{SIDECAR_EXT}"))
}

/// The doc id of a copy's file, if `path` is one (`<id>.flatcraft` or
/// `<id>.json`), and whether it is the sidecar.
fn copy_file(path: &Path) -> Option<(u64, bool)> {
    let id = path.file_stem()?.to_str()?.parse().ok()?;
    match path.extension()?.to_str()? {
        ARCHIVE_EXT => Some((id, false)),
        SIDECAR_EXT => Some((id, true)),
        _ => None,
    }
}

fn remove_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Removes a copy: its sidecar first, so a copy half removed never counts.
fn remove_copy(dir: &Path, doc_id: u64) -> io::Result<()> {
    remove_file(&sidecar_in(dir, doc_id))?;
    remove_file(&archive_in(dir, doc_id))
}

/// Removes the copies in `dir` of every doc id not in `keep`: documents
/// that were closed, saved or undone back to clean. A claimed copy (an id
/// with [`CLAIM_BIT`]) is a recovered copy being opened and stays.
pub fn prune(dir: &Path, keep: &BTreeSet<u64>) -> io::Result<()> {
    let ids: BTreeSet<u64> = fs::read_dir(dir)?
        .filter_map(|e| copy_file(&e.ok()?.path()).map(|(id, _)| id))
        .filter(|id| id & CLAIM_BIT == 0 && !keep.contains(id))
        .collect();
    for id in ids {
        remove_copy(dir, id)?;
    }
    Ok(())
}

/// A copy a process that is gone left behind.
#[derive(Clone, Debug, PartialEq)]
pub struct Recovered {
    /// The process folder it is in.
    pub folder: PathBuf,
    pub doc_id: u64,
    pub entry: Entry,
}

impl Recovered {
    /// The copy's project archive.
    pub fn archive(&self) -> PathBuf {
        archive_in(&self.folder, self.doc_id)
    }

    fn sidecar(&self) -> PathBuf {
        sidecar_in(&self.folder, self.doc_id)
    }
}

/// Whether the process folder `dir` belongs to a process that is gone. A
/// dead folder comes with its lock, held until the value is dropped (none
/// when it has no lock file).
enum Owner {
    Live,
    Dead(Option<File>),
}

fn owner(dir: &Path) -> Owner {
    match File::open(lock_of(dir)) {
        Ok(lock) => match lock.try_lock() {
            Ok(()) => Owner::Dead(Some(lock)),
            // A live window, or a lock that cannot be checked.
            Err(_) => Owner::Live,
        },
        // The lock file is made before the folder: never claimed fully.
        Err(e) if e.kind() == io::ErrorKind::NotFound => Owner::Dead(None),
        Err(_) => Owner::Live,
    }
}

/// Removes a dead folder and then its lock file. `lock` is the folder's
/// lock, held until the folder is gone.
fn remove_dead(dir: &Path, lock: Option<File>) {
    let _ = fs::remove_dir_all(dir);
    drop(lock);
    let _ = fs::remove_file(lock_of(dir));
}

/// The copies in every folder whose lock can be taken (a process that is
/// gone), never in `own` and never in a live folder, newest
/// `saved_unix_s` first. A dead folder with no copy left (also none that
/// cannot be read) is removed, and
/// so is a lock file without its folder that is not locked and not new.
/// A sidecar that cannot be read, or whose archive is missing, is
/// skipped.
pub fn found(config_dir: &Path, own: Option<&Path>) -> Vec<Recovered> {
    let root = config_dir.join(DIR);
    let Ok(entries) = fs::read_dir(&root) else {
        return Vec::new();
    };
    let own_name = own.and_then(Path::file_name);
    let mut out = Vec::new();
    for e in entries.filter_map(Result::ok) {
        let path = e.path();
        let name = e.file_name();
        if name.to_string_lossy().starts_with('.') || Some(name.as_os_str()) == own_name {
            continue;
        }
        if !path.is_dir() {
            if path.extension().is_some_and(|x| x == LOCK_EXT) {
                remove_orphan_lock(&path);
            }
            continue;
        }
        let Owner::Dead(lock) = owner(&path) else {
            continue;
        };
        let copies = copies_in(&path);
        if copies.is_empty() && !holds_a_copy(&path) {
            remove_dead(&path, lock);
        }
        out.extend(copies);
    }
    out.sort_by(|a, b| {
        b.entry
            .saved_unix_s
            .cmp(&a.entry.saved_unix_s)
            .then_with(|| a.folder.cmp(&b.folder))
            .then_with(|| a.doc_id.cmp(&b.doc_id))
    });
    out
}

/// Removes the lock file `path` when it has no folder, is not locked and
/// is older than [`ORPHAN_LOCK_AGE`] (a crash between making the lock and
/// the folder).
fn remove_orphan_lock(path: &Path) {
    if path.with_extension("").is_dir() {
        return;
    }
    let old = fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age >= ORPHAN_LOCK_AGE);
    if !old {
        return;
    }
    if let Ok(lock) = File::open(path)
        && lock.try_lock().is_ok()
    {
        drop(lock);
        let _ = fs::remove_file(path);
    }
}

/// The readable copies in a dead folder.
fn copies_in(folder: &Path) -> Vec<Recovered> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    entries
        .filter_map(|e| {
            let path = e.ok()?.path();
            let (doc_id, true) = copy_file(&path)? else {
                return None;
            };
            if !archive_in(folder, doc_id).is_file() {
                return None;
            }
            let entry = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
            Some(Recovered {
                folder: folder.to_path_buf(),
                doc_id,
                entry,
            })
        })
        .collect()
}

/// Whether `folder` has an archive with its sidecar, also one that does not
/// read, or cannot be listed. Such a folder is never removed: the copy may
/// be the only one of that work.
fn holds_a_copy(folder: &Path) -> bool {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(e) => return e.kind() != io::ErrorKind::NotFound,
    };
    entries.filter_map(Result::ok).any(|e| {
        copy_file(&e.path())
            .is_some_and(|(id, sidecar)| sidecar && archive_in(folder, id).is_file())
    })
}

/// Removes the dead `folder` when no copy is left in it. Best effort: a
/// folder left here is removed by the next [`found`].
fn remove_if_empty(folder: &Path) {
    let Owner::Dead(lock) = owner(folder) else {
        return;
    };
    if !holds_a_copy(folder) {
        remove_dead(folder, lock);
    }
}

/// Counts the names taken here, so two claims of one process never meet.
static CLAIMS: AtomicU64 = AtomicU64::new(0);

/// Takes the sidecar of `r` away atomically, renaming it to `to`. Only one
/// process wins; the others get `NotFound`.
fn take_sidecar(r: &Recovered, to: &Path) -> io::Result<()> {
    fs::rename(r.sidecar(), to)
}

/// Throws a recovered copy away: both its files, and its folder once no
/// copy is left in it. The sidecar is first renamed away, so an open or a
/// discard in another window at the same time either wins or finds
/// nothing; a copy another window took first is no error.
pub fn discard(r: &Recovered) -> io::Result<()> {
    let n = CLAIMS.fetch_add(1, Ordering::Relaxed);
    let taken = r.folder.join(format!(
        ".{}.{SIDECAR_EXT}.discard-{}-{n}",
        r.doc_id,
        std::process::id()
    ));
    match take_sidecar(r, &taken) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        other => other?,
    }
    remove_file(&r.archive())?;
    remove_file(&taken)?;
    remove_if_empty(&r.folder);
    Ok(())
}

/// A recovered copy moved into this process's own folder under a claim id
/// ([`claim_copy`]), while it is opened.
pub(crate) struct Claimed {
    from: Recovered,
    dir: PathBuf,
    id: u64,
    /// When the copy was written (its archive's modified time).
    pub written: Option<SystemTime>,
}

#[cfg(test)]
thread_local! {
    /// Makes [`link_or_copy`] copy, as on a file system without links.
    static NO_LINKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Links `from` to `to` (one file, two names), or copies it where links
/// are not possible ([`copy_new`]). Never replaces a file at `to`
/// (`AlreadyExists`).
fn link_or_copy(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(test)]
    if NO_LINKS.get() {
        return copy_new(from, to);
    }
    match fs::hard_link(from, to) {
        Ok(()) => Ok(()),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::AlreadyExists
            ) =>
        {
            Err(e)
        }
        Err(_) => copy_new(from, to),
    }
}

/// Copies `from` to a new file `to` (`create_new`, so a file there, such
/// as a newer autosave copy, is never replaced), with the modified time of
/// `from`, so the age check of the original still compares with the time
/// the copy was written. A copy that fails half way is removed. A half
/// written archive is never offered: its sidecar comes only after it.
fn copy_new(from: &Path, to: &Path) -> io::Result<()> {
    let mut src = File::open(from)?;
    let modified = src.metadata()?.modified()?;
    let mut dst = File::options().write(true).create_new(true).open(to)?;
    let done = io::copy(&mut src, &mut dst)
        .and_then(|_| dst.set_modified(modified))
        .and_then(|()| dst.sync_all());
    if done.is_err() {
        drop(dst);
        let _ = fs::remove_file(to);
    }
    done
}

/// Claims `r` for this process: its archive is linked into `own` under a
/// claim id, then its sidecar is renamed there (the atomic step: only one
/// process wins), then the old archive goes. A copy another window took
/// first gives `NotFound` and changes nothing. At every step one complete
/// copy is on disk.
pub(crate) fn claim_copy(r: &Recovered, own: &Instance) -> io::Result<Claimed> {
    let id = CLAIM_BIT | CLAIMS.fetch_add(1, Ordering::Relaxed);
    let written = fs::metadata(r.archive()).and_then(|m| m.modified()).ok();
    let archive = archive_in(own.dir(), id);
    link_or_copy(&r.archive(), &archive)?;
    if let Err(e) = take_sidecar(r, &sidecar_in(own.dir(), id)) {
        let _ = fs::remove_file(&archive);
        return Err(e);
    }
    let _ = remove_file(&r.archive());
    // The old folder stays until the open worked, so a failed open can
    // put the copy back into it.
    Ok(Claimed {
        from: r.clone(),
        dir: own.dir().to_path_buf(),
        id,
        written,
    })
}

impl Claimed {
    /// The claimed archive.
    pub fn archive(&self) -> PathBuf {
        archive_in(&self.dir, self.id)
    }

    /// The open failed: the copy goes back where it was, to be offered
    /// again. A folder that is gone meanwhile is not made again (it would
    /// have no lock file); then, and when a step fails, the copy stays in
    /// this process's folder, marked to outlive a normal exit
    /// ([`Instance::remove`]), and is offered on the next start.
    pub fn put_back(self) {
        let r = &self.from;
        let archive = self.archive();
        let back = r.folder.is_dir()
            && match link_or_copy(&archive, &r.archive()) {
                Ok(()) => {
                    let moved = fs::rename(sidecar_in(&self.dir, self.id), r.sidecar()).is_ok();
                    if !moved {
                        let _ = fs::remove_file(r.archive());
                    }
                    moved
                }
                Err(_) => false,
            };
        if back {
            let _ = fs::remove_file(&archive);
        } else {
            let _ = File::create(self.dir.join(format!("{}.{KEEP_EXT}", self.id)));
        }
    }

    /// The copy was opened as the document `doc_id`: it becomes that
    /// document's copy in this process's folder (with `entry`), so a crash
    /// right after the open loses nothing. A copy autosave wrote for the
    /// document meanwhile wins (`AlreadyExists`). When a step fails, the
    /// claimed copy stays as it is (it is removed at a normal exit, when
    /// the open document was saved or thrown away).
    pub fn adopt(self, doc_id: u64, entry: &Entry) {
        remove_if_empty(&self.from.folder);
        let archive = archive_in(&self.dir, doc_id);
        match link_or_copy(&self.archive(), &archive) {
            Ok(()) => {
                if write_sidecar(&self.dir, doc_id, entry).is_err() {
                    let _ = fs::remove_file(&archive);
                    return;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(_) => return,
        }
        let _ = remove_copy(&self.dir, self.id);
    }
}

/// Writes a copy of every dirty document into `dir` at once, for the
/// panic hook. Takes the session only if it is free (`try_lock`; a
/// poisoned lock is taken as it is): when it is held, nothing is written.
/// Returns how many copies were written. Errors are ignored. It never
/// panics because nothing on its path can (no unwrap, no indexing): the
/// `catch_unwind` here does not help inside a panic hook, where a second
/// panic aborts the process.
pub fn flush(session: &Mutex<Session>, dir: &Path, now_unix_s: u64) -> usize {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let pending = {
            let s = match session.try_lock() {
                Ok(s) => s,
                Err(MutexTryLockError::Poisoned(p)) => p.into_inner(),
                Err(MutexTryLockError::WouldBlock) => return 0,
            };
            // Also what waits, as it is: arranging it here could panic again.
            copies_of(&s, now_unix_s, |_| true)
        };
        pending.iter().filter(|p| p.write(dir).is_ok()).count()
    }))
    .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dead process folder in `cfg` with one copy (doc id 5), written at
    /// `written`.
    fn dead_copy(cfg: &Path, written: SystemTime) -> Recovered {
        let folder = cfg.join(DIR).join("1-1");
        fs::create_dir_all(&folder).unwrap();
        let entry = Entry {
            name: "p".into(),
            original: None,
            saved_unix_s: 1,
            objects: 0,
        };
        fs::write(archive_in(&folder, 5), b"archive").unwrap();
        File::options()
            .write(true)
            .open(archive_in(&folder, 5))
            .unwrap()
            .set_modified(written)
            .unwrap();
        write_sidecar(&folder, 5, &entry).unwrap();
        Recovered {
            folder,
            doc_id: 5,
            entry,
        }
    }

    fn mtime(path: &Path) -> SystemTime {
        fs::metadata(path).unwrap().modified().unwrap()
    }

    fn files(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn without_links_a_claim_copies_and_keeps_the_written_time() {
        let cfg = tempfile::tempdir().unwrap();
        let written = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let r = dead_copy(cfg.path(), written);
        let own = claim(cfg.path(), 2).unwrap();
        NO_LINKS.set(true);
        let c = claim_copy(&r, &own).unwrap();
        assert_eq!(c.written, Some(written));
        assert_eq!(mtime(&c.archive()), written, "the copy keeps its time");
        c.adopt(9, &r.entry);
        NO_LINKS.set(false);
        assert_eq!(files(own.dir()), ["9.flatcraft", "9.json"]);
        assert_eq!(mtime(&archive_in(own.dir(), 9)), written);
        assert_eq!(fs::read(archive_in(own.dir(), 9)).unwrap(), b"archive");
        assert!(!r.folder.exists(), "the emptied old folder goes");
    }

    #[test]
    fn a_copy_never_replaces_a_newer_autosave_copy() {
        let cfg = tempfile::tempdir().unwrap();
        let r = dead_copy(cfg.path(), SystemTime::now());
        let own = claim(cfg.path(), 2).unwrap();
        for links in [true, false] {
            NO_LINKS.set(!links);
            let c = claim_copy(&r, &own).unwrap();
            // Autosave wrote the opened document's copy meanwhile.
            fs::write(archive_in(own.dir(), 9), b"newer").unwrap();
            write_sidecar(own.dir(), 9, &r.entry).unwrap();
            c.adopt(9, &r.entry);
            NO_LINKS.set(false);
            assert_eq!(fs::read(archive_in(own.dir(), 9)).unwrap(), b"newer");
            assert_eq!(files(own.dir()), ["9.flatcraft", "9.json"]);
            // The next round claims a fresh copy.
            let _ = fs::remove_file(archive_in(own.dir(), 9));
            let _ = fs::remove_file(sidecar_in(own.dir(), 9));
            let _ = dead_copy(cfg.path(), SystemTime::now());
        }
    }

    #[test]
    fn a_failed_open_puts_the_copy_back_without_links() {
        let cfg = tempfile::tempdir().unwrap();
        let written = SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000);
        let r = dead_copy(cfg.path(), written);
        let own = claim(cfg.path(), 2).unwrap();
        NO_LINKS.set(true);
        let c = claim_copy(&r, &own).unwrap();
        c.put_back();
        NO_LINKS.set(false);
        assert!(files(own.dir()).is_empty());
        assert_eq!(mtime(&r.archive()), written);
        assert_eq!(found(cfg.path(), Some(own.dir())), vec![r]);
    }

    #[test]
    fn a_copy_that_cannot_go_back_outlives_a_normal_exit() {
        let cfg = tempfile::tempdir().unwrap();
        let r = dead_copy(cfg.path(), SystemTime::now());
        let own = claim(cfg.path(), 2).unwrap();
        let c = claim_copy(&r, &own).unwrap();
        // Another window removed the emptied old folder meanwhile.
        fs::remove_dir_all(&r.folder).unwrap();
        c.put_back();
        assert!(!r.folder.exists(), "a dead folder is never made again");
        let dir = own.dir().to_path_buf();
        own.remove().unwrap();
        let list = found(cfg.path(), None);
        assert_eq!(list.len(), 1, "offered on the next start");
        assert_eq!(list[0].folder, dir);
        assert_eq!(list[0].entry, r.entry);
    }
}
