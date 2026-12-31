//! Locks between FlatCraft processes that share one config dir (a window
//! and the headless MCP server an agent runs, or two windows).
//!
//! They are OS file locks (`std::fs::File::try_lock` and `lock`): one open
//! handle holds the lock, and no other handle, in this or another process,
//! gets it until that handle is closed. A crash or a kill closes the handle,
//! so a lock is never left behind. The files themselves stay; only the lock
//! on them counts.
//!
//! - The sending lock of a machine ([`SendingLock`]) is held by the process
//!   that sends a USB job to it, from before the reset mark is saved until
//!   the connection is closed and the mark is settled. Another process that
//!   sees the mark asks [`sending_elsewhere`] first: the mark is then that
//!   job's own crash guard, not a reset to ask for.
//! - The machines file lock ([`MachinesFileLock`]) is held around each
//!   read-change-write of `machines.toml` (`Machines::update`), so a change
//!   another process makes in between is never written over. The lock of the
//!   cut list ([`CutListLock`]) does the same for the entries of the list.
//! - A process that has pieces of the cut list out in a job, or cuts one on
//!   a plotter, holds a [`RunLock`]. The entries and the notes
//!   ([`crate::begun`]) name it, so a later start knows whether that
//!   process is still there ([`is_running`]). A process id would not do: the
//!   system gives it to another program after a crash.

use std::collections::HashSet;
use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use sha2::{Digest, Sha256};

use crate::machines::MachineId;

/// The folder of the sending locks inside the config dir.
pub const LOCKS_DIR: &str = "locks";

/// The machines file lock, next to `machines.toml`.
pub const MACHINES_LOCK: &str = "machines.toml.lock";

/// The sending locks this process holds, by path. A handle of this process
/// that probes a lock it holds itself would be refused like one of another
/// process (the OS lock belongs to the handle), so it asks here first.
static HELD: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn held() -> std::sync::MutexGuard<'static, Vec<PathBuf>> {
    HELD.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The sending lock file of machine `id` in `config_dir`. The name is made
/// from a hash of the id, so an id edited by hand cannot point elsewhere.
pub fn sending_lock_path(config_dir: &Path, id: &MachineId) -> PathBuf {
    let digest = Sha256::digest(id.0.as_bytes());
    let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    config_dir
        .join(LOCKS_DIR)
        .join(format!("sending-{hex}.lock"))
}

/// Opens (and makes) a lock file for reading and writing: Windows does not
/// lock a handle opened only to append.
fn open_lock_file(path: &Path) -> io::Result<File> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
}

/// How often and how long [`SendingLock::take`] tries again when the lock
/// is busy: a probe of another process holds it for a moment only.
const TAKE_TRIES: u32 = 10;
const TAKE_PAUSE: Duration = Duration::from_millis(10);

/// The sending lock of one machine, held by this process while it sends a
/// USB job there. Dropping it lets go.
#[derive(Debug)]
pub struct SendingLock {
    path: PathBuf,
    /// Holds the OS lock until it is unlocked.
    file: File,
}

impl SendingLock {
    /// Takes the sending lock of machine `id`. `Ok(None)`: another FlatCraft
    /// process (or another job of this one) is sending to that machine.
    pub fn take(config_dir: &Path, id: &MachineId) -> io::Result<Option<Self>> {
        let path = sending_lock_path(config_dir, id);
        if held().contains(&path) {
            return Ok(None);
        }
        let file = open_lock_file(&path)?;
        for n in 0..TAKE_TRIES {
            match file.try_lock() {
                Ok(()) => {
                    let mut held = held();
                    if held.contains(&path) {
                        // Another job of this process took it meanwhile.
                        // Unlocked before the file closes (Windows).
                        drop(held);
                        let _ = file.unlock();
                        return Ok(None);
                    }
                    held.push(path.clone());
                    return Ok(Some(Self { path, file }));
                }
                Err(TryLockError::WouldBlock) if n + 1 < TAKE_TRIES => {
                    std::thread::sleep(TAKE_PAUSE);
                }
                Err(TryLockError::WouldBlock) => return Ok(None),
                Err(TryLockError::Error(e)) => return Err(e),
            }
        }
        Ok(None)
    }
}

impl Drop for SendingLock {
    fn drop(&mut self) {
        // Unlocked before the file closes: Windows may let go of a lock
        // that is only closed a while later.
        let _ = self.file.unlock();
        held().retain(|p| p != &self.path);
    }
}

/// True if a job of this process holds the sending lock of machine `id`.
pub fn sending_here(config_dir: &Path, id: &MachineId) -> bool {
    held().contains(&sending_lock_path(config_dir, id))
}

/// True if another FlatCraft process holds the sending lock of machine
/// `id`: a reset mark of that machine is then the crash guard of a job
/// that is being sent, not a reset to ask for. A lock this process holds
/// does not count (its own jobs are known to the runner), and nor does a
/// lock that cannot be checked (the mark then counts as a reset, the safe
/// side for a send).
pub fn sending_elsewhere(config_dir: &Path, id: &MachineId) -> bool {
    let path = sending_lock_path(config_dir, id);
    if held().contains(&path) {
        return false;
    }
    // No file: nobody ever sent from this config dir to that machine.
    let Ok(file) = OpenOptions::new().read(true).write(true).open(&path) else {
        return false;
    };
    // Another window's probe holds the lock for a moment only: a few
    // short tries tell it from a job.
    for n in 0..PROBE_TRIES {
        match file.try_lock() {
            Ok(()) => {
                // Unlocked at once, before the file closes (Windows).
                let _ = file.unlock();
                return false;
            }
            Err(TryLockError::WouldBlock) if n + 1 < PROBE_TRIES => {
                std::thread::sleep(PROBE_PAUSE);
            }
            Err(TryLockError::WouldBlock) => return true,
            Err(TryLockError::Error(_)) => return false,
        }
    }
    false
}

/// How often and how long [`sending_elsewhere`] tries again when the lock
/// is busy, at most about 20 ms in all.
const PROBE_TRIES: u32 = 5;
const PROBE_PAUSE: Duration = Duration::from_millis(5);

/// The lock of `machines.toml`, held around a read-change-write of it.
#[derive(Debug)]
pub struct MachinesFileLock {
    file: File,
}

impl Drop for MachinesFileLock {
    fn drop(&mut self) {
        // Unlocked before the file closes (Windows).
        let _ = self.file.unlock();
    }
}

impl MachinesFileLock {
    /// Waits for the machines file lock of `config_dir`. An error means the
    /// lock file cannot be made or locked.
    pub fn wait(config_dir: &Path) -> io::Result<Self> {
        let file = open_lock_file(&config_dir.join(MACHINES_LOCK))?;
        file.lock()?;
        Ok(Self { file })
    }
}

/// How long [`CutListLock::wait`] waits. Another process holds the lock for
/// one small write only, so by then it hangs. Well below the 5 seconds the
/// window has to write the last numbers while it closes.
const CUT_LIST_WAIT: Duration = Duration::from_secs(2);

/// The lock of the cut list, held around each change of it.
#[derive(Debug)]
pub(crate) struct CutListLock {
    file: File,
}

impl Drop for CutListLock {
    fn drop(&mut self) {
        // Unlocked before the file closes (Windows).
        let _ = self.file.unlock();
    }
}

impl CutListLock {
    /// Waits for the lock of the cut list in `config_dir`. `None` when it
    /// cannot be made or locked, or not in [`CUT_LIST_WAIT`]: the change is
    /// done without it, as good as it can be.
    pub(crate) fn wait(config_dir: &Path) -> Option<Self> {
        Self::wait_for(config_dir, CUT_LIST_WAIT)
    }

    fn wait_for(config_dir: &Path, most: Duration) -> Option<Self> {
        locked_within(config_dir, "cut-list.lock", most).map(|file| Self { file })
    }
}

/// The lock file `name`, locked; `None` when that does not work within `most`.
fn locked_within(config_dir: &Path, name: &str, most: Duration) -> Option<File> {
    let file = open_lock_file(&config_dir.join(LOCKS_DIR).join(name)).ok()?;
    let until = Instant::now() + most;
    loop {
        match file.try_lock() {
            Ok(()) => return Some(file),
            Err(TryLockError::WouldBlock) if Instant::now() < until => {
                std::thread::sleep(PROBE_PAUSE);
            }
            Err(_) => return None,
        }
    }
}

/// Held while the notes of runs that are gone become entries of the cut log
/// ([`crate::begun::take_in`]), so two windows that start at once do not add
/// one twice.
#[derive(Debug)]
pub(crate) struct NotesLock {
    file: File,
}

impl Drop for NotesLock {
    fn drop(&mut self) {
        // Unlocked before the file closes (Windows).
        let _ = self.file.unlock();
    }
}

impl NotesLock {
    /// Waits as [`CutListLock::wait`] does, and `None` means the same.
    pub(crate) fn wait(config_dir: &Path) -> Option<Self> {
        locked_within(config_dir, "cutting.lock", CUT_LIST_WAIT).map(|file| Self { file })
    }
}

/// The file of the run `id`; `None` for an id that is no plain name.
fn run_path(config_dir: &Path, id: &str) -> Option<PathBuf> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-';
    let good = !id.is_empty() && id.len() <= 64 && id.bytes().all(plain);
    good.then(|| config_dir.join(LOCKS_DIR).join(format!("run-{id}.lock")))
}

/// This run of FlatCraft on one config dir, for as long as the value lives:
/// a crash or a kill ends it too.
#[derive(Debug)]
pub(crate) struct RunLock {
    pub(crate) id: String,
    path: PathBuf,
    file: File,
}

impl RunLock {
    pub(crate) fn take(config_dir: &Path) -> io::Result<Self> {
        let id = format!("{}-{}", crate::cutlog::new_id(), std::process::id());
        let path = run_path(config_dir, &id).ok_or(io::ErrorKind::InvalidInput)?;
        std::fs::create_dir_all(config_dir.join(LOCKS_DIR))?;
        clean_up_runs(config_dir);
        let mut options = OpenOptions::new();
        let file = options
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)?;
        file.try_lock()?;
        Ok(Self { id, path, file })
    }
}

impl Drop for RunLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Whether the run `id` ([`RunLock`]) is still there. True as well when that
/// cannot be found out: then nothing is taken from it.
pub(crate) fn is_running(config_dir: &Path, id: &str) -> bool {
    let Some(path) = run_path(config_dir, id) else {
        return false;
    };
    let file = match OpenOptions::new().read(true).write(true).open(&path) {
        Ok(file) => file,
        Err(e) => return e.kind() != io::ErrorKind::NotFound,
    };
    for n in 0..PROBE_TRIES {
        match file.try_lock() {
            Ok(()) => {
                let _ = file.unlock();
                return false;
            }
            // The probe of another window holds it for a moment only.
            Err(TryLockError::WouldBlock) if n + 1 < PROBE_TRIES => {
                std::thread::sleep(PROBE_PAUSE);
            }
            Err(_) => return true,
        }
    }
    true
}

/// A run that is just made has its file before it locks it, so a younger file
/// may belong to one.
const RUN_MADE_AFTER: Duration = Duration::from_secs(60);

/// Deletes the files that runs left behind which are gone, also those that
/// no entry names. A run without a file counts as gone too, so nothing is
/// lost with them.
fn clean_up_runs(config_dir: &Path) {
    let files = std::fs::read_dir(config_dir.join(LOCKS_DIR));
    for file in files.into_iter().flatten().flatten() {
        let name = file.file_name();
        let id = name.to_str().and_then(|n| n.strip_prefix("run-"));
        let Some(id) = id.and_then(|n| n.strip_suffix(".lock")) else {
            continue;
        };
        let made = file.metadata().and_then(|m| m.modified()).ok();
        let age = made.and_then(|at| SystemTime::now().duration_since(at).ok());
        if age.is_some_and(|age| age > RUN_MADE_AFTER) && !is_running(config_dir, id) {
            clean_up_after(config_dir, id);
        }
    }
}

/// Deletes the file that a run left behind that is gone ([`is_running`]). One
/// without a file counts as gone as well.
pub(crate) fn clean_up_after(config_dir: &Path, id: &str) {
    if let Some(path) = run_path(config_dir, id) {
        let _ = std::fs::remove_file(path);
    }
}

/// The machines of `ids` whose sending lock another process holds
/// ([`sending_elsewhere`]).
pub fn sending_elsewhere_of<'a>(
    config_dir: &Path,
    ids: impl IntoIterator<Item = &'a MachineId>,
) -> HashSet<MachineId> {
    ids.into_iter()
        .filter(|id| sending_elsewhere(config_dir, id))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;

    /// Another process that hangs with the lock of the cut list stops nobody
    /// for long.
    #[test]
    fn the_lock_of_the_cut_list_is_not_waited_for_without_end() {
        let dir = tempfile::tempdir().unwrap();
        let short = Duration::from_millis(30);
        let first = CutListLock::wait_for(dir.path(), short).unwrap();
        let begun = Instant::now();
        assert!(CutListLock::wait_for(dir.path(), short).is_none());
        assert!(begun.elapsed() >= short);
        // Free again while somebody waits: that one gets it.
        let at = dir.path();
        std::thread::scope(|s| {
            let long = Duration::from_secs(60);
            let waits = s.spawn(move || CutListLock::wait_for(at, long).is_some());
            std::thread::sleep(short);
            drop(first);
            assert!(waits.join().unwrap());
        });
        assert!(CutListLock::wait_for(dir.path(), short).is_some());
    }

    /// A new run deletes the files of runs that are gone. One that is still
    /// there keeps its file, and so does one that is just being made.
    #[test]
    fn a_new_run_cleans_up_after_the_old_ones() {
        let dir = tempfile::tempdir().unwrap();
        let old = SystemTime::now() - Duration::from_secs(3600);
        let there = RunLock::take(dir.path()).unwrap();
        there.file.set_modified(old).unwrap();
        let left = |id: &str, old: Option<SystemTime>| {
            let file = open_lock_file(&run_path(dir.path(), id).unwrap()).unwrap();
            if let Some(at) = old {
                file.set_modified(at).unwrap();
            }
        };
        left("gone", Some(old));
        left("young", None);
        let other = dir.path().join(LOCKS_DIR).join("sending-1.lock");
        let file = open_lock_file(&other).unwrap();
        file.set_modified(old).unwrap();
        let new = RunLock::take(dir.path()).unwrap();
        let is = |id: &str| run_path(dir.path(), id).unwrap().exists();
        assert!(!is("gone"));
        assert!(is("young") && is(&there.id) && is(&new.id) && other.exists());
    }
}
