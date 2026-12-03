//! Recovery copies: every document with unsaved changes is written now and
//! then into `<config_dir>/recovery/<started_unix_ms>-<pid>/`, one folder
//! per running window process, never over or next to the person's own
//! file. After a crash the next start finds the copies of processes that
//! are gone and offers them on Home.
//!
//! A folder belongs to a live process while its `instance.lock` is locked
//! ([`std::fs::File::try_lock`]); a folder whose lock can be taken belongs
//! to a process that is gone, and its copies are recovered. In a folder:
//!
//! - `<doc_id>.flatcraft`: the document as a normal project archive, no
//!   thumbnail.
//! - `<doc_id>.json`: its sidecar ([`Entry`]). Written last and removed
//!   first, so a copy without its sidecar does not count.
//!
//! File names use only the doc id; the document's name stays in the
//! sidecar.

use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, TryLockError as MutexTryLockError};
use std::time::Duration;

use flatcraft_core::document::Document;
use flatcraft_core::fsio;
use flatcraft_core::project;
use serde::{Deserialize, Serialize};

use crate::session::Session;

/// The folder in the config dir that holds the process folders.
pub const DIR: &str = "recovery";
/// How often the window writes the copies of changed documents.
pub const AUTOSAVE_INTERVAL: Duration = Duration::from_secs(30);
/// The panic hook flushes at most once in this time.
pub const FLUSH_GAP: Duration = Duration::from_secs(2);
/// The name of a copy of a document without a path.
pub const UNTITLED: &str = "Untitled project";

const LOCK: &str = "instance.lock";
const ARCHIVE_EXT: &str = "flatcraft";
const SIDECAR_EXT: &str = "json";

/// This process's recovery folder, locked for as long as the value lives.
/// Dropping it without [`Instance::remove`] leaves the folder, unlocked,
/// as a crash does.
pub struct Instance {
    dir: PathBuf,
    lock: File,
}

/// Makes and locks this process's folder `recovery/<now_unix_ms>-<pid>`.
/// It is made as a dot-folder, locked, and only then renamed to its name,
/// so [`found`] never sees a live folder that is not locked yet.
pub fn claim(config_dir: &Path, now_unix_ms: u64) -> io::Result<Instance> {
    let root = config_dir.join(DIR);
    fs::create_dir_all(&root)?;
    let name = format!("{now_unix_ms}-{}", std::process::id());
    let tmp = root.join(format!(".tmp-{name}"));
    fs::create_dir(&tmp)?;
    let locked = (|| {
        let lock = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(tmp.join(LOCK))?;
        lock.try_lock().map_err(|e| match e {
            TryLockError::Error(e) => e,
            TryLockError::WouldBlock => io::Error::new(
                io::ErrorKind::WouldBlock,
                "the new recovery folder is locked already",
            ),
        })?;
        let dir = root.join(&name);
        fs::rename(&tmp, &dir)?;
        Ok(Instance { dir, lock })
    })();
    if locked.is_err() {
        let _ = fs::remove_dir_all(&tmp);
    }
    locked
}

impl Instance {
    /// The folder the copies of this process go to.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Unlocks and deletes the folder with every copy in it: a normal exit.
    pub fn remove(self) -> io::Result<()> {
        let Self { dir, lock } = self;
        let _ = lock.unlock();
        drop(lock);
        match fs::remove_dir_all(&dir) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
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
/// document's shapes and sources are shared `Arc`s.
pub fn copies(s: &Session, written: &HashMap<u64, u64>, now_unix_s: u64) -> Vec<Pending> {
    s.docs
        .iter()
        .filter(|st| st.dirty && written.get(&st.id()) != Some(&st.revision()))
        .map(|st| Pending {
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
            document: st.document.clone(),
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
        let sidecar = serde_json::to_vec_pretty(&self.entry).map_err(io::Error::other)?;
        fsio::write_atomic(&sidecar_in(dir, self.doc_id), &sidecar)
    }
}

fn archive_in(dir: &Path, doc_id: u64) -> PathBuf {
    dir.join(format!("{doc_id}.{ARCHIVE_EXT}"))
}

fn sidecar_in(dir: &Path, doc_id: u64) -> PathBuf {
    dir.join(format!("{doc_id}.{SIDECAR_EXT}"))
}

/// The doc id of a copy's file, if `path` is one (`<id>.flatcraft` or
/// `<id>.json`).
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
/// that were closed, saved or undone back to clean.
pub fn prune(dir: &Path, keep: &BTreeSet<u64>) -> io::Result<()> {
    let ids: BTreeSet<u64> = fs::read_dir(dir)?
        .filter_map(|e| copy_file(&e.ok()?.path()).map(|(id, _)| id))
        .filter(|id| !keep.contains(id))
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
}

/// The copies in every folder whose lock can be taken (a process that is
/// gone), never in `own` and never in a live folder, newest
/// `saved_unix_s` first. A dead folder with no copy left is removed. A
/// sidecar that cannot be read, or whose archive is missing, is skipped.
pub fn found(config_dir: &Path, own: Option<&Path>) -> Vec<Recovered> {
    let Ok(folders) = fs::read_dir(config_dir.join(DIR)) else {
        return Vec::new();
    };
    let own_name = own.and_then(Path::file_name);
    let mut out = Vec::new();
    for folder in folders.filter_map(Result::ok) {
        let name = folder.file_name();
        if name.to_string_lossy().starts_with('.') || Some(name.as_os_str()) == own_name {
            continue;
        }
        let path = folder.path();
        if !path.is_dir() {
            continue;
        }
        // A folder without a lock file was never claimed fully: dead.
        let lock = match File::open(path.join(LOCK)) {
            Ok(lock) => match lock.try_lock() {
                Ok(()) => Some(lock),
                // A live window, or a lock that cannot be checked.
                Err(_) => continue,
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(_) => continue,
        };
        let copies = copies_in(&path);
        drop(lock);
        if copies.is_empty() {
            let _ = fs::remove_dir_all(&path);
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

/// Throws a recovered copy away: both its files, and its folder once no
/// copy is left in it. A copy another window removed first is no error.
pub fn discard(r: &Recovered) -> io::Result<()> {
    remove_copy(&r.folder, r.doc_id)?;
    let any_left = fs::read_dir(&r.folder).is_ok_and(|entries| {
        entries
            .filter_map(Result::ok)
            .any(|e| copy_file(&e.path()).is_some_and(|(_, sidecar)| sidecar))
    });
    if !any_left {
        // Best effort: a folder left here is removed by the next `found`.
        let _ = fs::remove_dir_all(&r.folder);
    }
    Ok(())
}

/// Writes a copy of every dirty document into `dir` at once, for the
/// panic hook. Takes the session only if it is free (`try_lock`; a
/// poisoned lock is taken as it is): when it is held, nothing is written.
/// Returns how many copies were written. Never panics; errors are ignored.
pub fn flush(session: &Mutex<Session>, dir: &Path, now_unix_s: u64) -> usize {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let pending = {
            let s = match session.try_lock() {
                Ok(s) => s,
                Err(MutexTryLockError::Poisoned(p)) => p.into_inner(),
                Err(MutexTryLockError::WouldBlock) => return 0,
            };
            copies(&s, &HashMap::new(), now_unix_s)
        };
        pending.iter().filter(|p| p.write(dir).is_ok()).count()
    }))
    .unwrap_or(0)
}
