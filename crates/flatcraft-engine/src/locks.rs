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
//!   another process makes in between is never written over.

use std::collections::HashSet;
use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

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
