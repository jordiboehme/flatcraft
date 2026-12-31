//! What a session knows about `machines.toml`: when to read it again, so it
//! follows the changes of another FlatCraft process, and whether what it read
//! is new ([`crate::session::Session::follow_tools`]).

use std::path::Path;
use std::time::{Instant, SystemTime};

use crate::file_watch::{Look, Seen};
use crate::machines::{FILE_NAME, Machines};
use crate::machines_problem::{MachinesProblem, ProblemState, ReadError};

/// The time, the size and the permissions of the file. The permissions:
/// taking them away changes neither time nor size.
type Stamp = (Option<SystemTime>, u64, u32);

/// `None` when there is no file.
fn stamp(config_dir: &Path) -> Option<Stamp> {
    let m = std::fs::metadata(config_dir.join(FILE_NAME)).ok()?;
    #[cfg(unix)]
    let mode = std::os::unix::fs::PermissionsExt::mode(&m.permissions());
    #[cfg(not(unix))]
    let mode = u32::from(m.permissions().readonly());
    Some((m.modified().ok(), m.len(), mode))
}

/// See the module.
#[derive(Debug, Clone)]
pub(crate) struct MachinesWatch {
    seen: Seen<Stamp>,
    /// The machines as the file had them when it was read last.
    held: Machines,
    /// [`crate::jobs::JobRunner::tools_put_in`] at the last look.
    tools_put_in: u64,
    /// Why the file cannot be read, if it cannot.
    problem: ProblemState,
}

impl MachinesWatch {
    /// For a session that just loaded `held`. The first look reads the file.
    pub(crate) fn new(held: Machines) -> Self {
        Self {
            seen: Seen::default(),
            held,
            tools_put_in: 0,
            problem: ProblemState::default(),
        }
    }

    /// What the load at the start of the session found.
    pub(crate) fn started_with(&mut self, config_dir: &Path, error: Option<&ReadError>) {
        self.problem.take(config_dir, error, true);
    }

    pub(crate) fn problem(&self) -> Option<&MachinesProblem> {
        self.problem.get()
    }

    /// The session has a new job runner, which counts from 0.
    pub(crate) fn new_runner(&mut self) {
        self.tools_put_in = 0;
    }

    /// The machines of the file, when it changed since the last look, or when
    /// it can be read again. A file that is missing, broken or half written
    /// changes nothing but [`MachinesWatch::problem`], and is read again at
    /// the next look. `tools_put_in`: a job of this process that
    /// changed the file is never missed.
    pub(crate) fn look(
        &mut self,
        config_dir: &Path,
        look: Look,
        tools_put_in: u64,
    ) -> Option<Machines> {
        let by_a_job = std::mem::replace(&mut self.tools_put_in, tools_put_in) != tools_put_in;
        // Both are taken before the read: a change in between only means
        // one more read.
        let now = Instant::now();
        let due = self.due(stamp(config_dir), now, look);
        if !due && !by_a_job {
            return None;
        }
        let read = Machines::read_checked(config_dir);
        let was_broken = self.problem.get().is_some();
        self.problem.take(config_dir, read.as_ref().err(), false);
        // Whatever the session holds by now, the file counts again.
        if was_broken && self.problem.get().is_none() {
            self.held = Machines::default();
        }
        self.took(read.ok(), now)
    }

    /// The session took over `new`, most often its own change. When that is
    /// what the file has, it is no news at the next look. When it could not
    /// be written, or another FlatCraft was faster, nothing changes here.
    pub(crate) fn session_has(&mut self, config_dir: &Path, new: &Machines) {
        if self.held != *new && Machines::read(config_dir).is_ok_and(|read| read == *new) {
            self.held = new.clone();
        }
    }

    /// Whether the file with this stamp has to be read at `now`.
    fn due(&mut self, stamp: Option<Stamp>, now: Instant, look: Look) -> bool {
        self.seen.due(stamp, now, look)
    }

    /// Takes what the file read at `now` holds; the machines when they are
    /// not those of the last read.
    fn took(&mut self, read: Option<Machines>, now: Instant) -> Option<Machines> {
        self.seen.read(now, read.is_some());
        let read = read.filter(|read| *read != self.held)?;
        self.held = read.clone();
        Some(read)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::file_watch::FRESH;

    const LATER: Duration = Duration::from_millis(500);

    fn at(secs: u64, size: u64) -> Option<Stamp> {
        Some((
            Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)),
            size,
            0,
        ))
    }

    #[test]
    fn a_frame_reads_a_new_file_once_and_once_more_when_it_is_old_enough() {
        let mut w = MachinesWatch::new(Machines::default());
        let start = Instant::now();
        let mut reads = Vec::new();
        // 10 s of frames; the file changes after 5 s.
        for frame in 0..600u32 {
            let t = Duration::from_secs(1) * frame / 60;
            let file = at(u64::from(frame >= 300), 9);
            if w.due(file, start + t, Look::Frame) {
                w.took(Some(Machines::default()), start + t);
                reads.push(t.as_secs());
            }
        }
        assert_eq!(reads, [0, 2, 5, 7]);
    }

    #[test]
    fn a_command_reads_while_the_file_is_fresh() {
        let mut w = MachinesWatch::new(Machines::default());
        let start = Instant::now();
        for (after, reads) in [
            (Duration::ZERO, true),
            (LATER, true),
            (FRESH - LATER, true),
            // The last change with this time is over; read once more.
            (FRESH, true),
            (FRESH + LATER, false),
            (FRESH * 100, false),
        ] {
            assert_eq!(w.due(at(1, 9), start + after, Look::Command), reads);
            if reads {
                w.took(Some(Machines::default()), start + after);
            }
        }
        // Another time, also an older one, or another size.
        for file in [at(0, 9), at(0, 8), None] {
            assert!(w.due(file, start + FRESH * 101, Look::Command));
            w.took(Some(Machines::default()), start + FRESH * 101);
        }
    }

    #[test]
    fn a_file_that_cannot_be_read_is_tried_again_and_changes_nothing() {
        let mut w = MachinesWatch::new(Machines::default());
        let start = Instant::now();
        for n in 0..5 {
            let now = start + FRESH * n;
            assert!(w.due(at(1, 9), now, Look::Command), "{n}");
            assert_eq!(w.took(None, now), None);
            assert!(!w.due(at(1, 9), now + LATER, Look::Frame), "{n}");
        }
        let new = Machines::seeded(None);
        let now = start + FRESH * 5;
        assert!(w.due(at(1, 9), now, Look::Frame));
        assert_eq!(w.took(Some(new.clone()), now), Some(new.clone()));
        assert_eq!(w.took(Some(new), now), None, "nothing new");
    }
}
