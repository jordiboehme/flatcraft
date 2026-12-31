//! When to read a file or a folder again that another FlatCraft process may
//! change ([`crate::machines_watch`], [`crate::cut_list`]).

use std::time::{Duration, Instant};

/// How long after a change another one may have the same time in the file:
/// the coarsest file system (FAT) counts in steps of 2 s.
pub(crate) const FRESH: Duration = Duration::from_secs(2);

/// Who asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    /// A command: it must not miss a change.
    Command,
    /// A frame of the window: it must not read the file every time, and may
    /// see a change that has the time and size of the one before a little
    /// later.
    Frame,
}

/// What was seen of a file. `S` is what tells one state of it from the next:
/// its time, and what else there is.
#[derive(Debug, Clone)]
pub(crate) struct Seen<S> {
    stamp: Option<S>,
    /// When this session saw `stamp` for the first time, by its own clock:
    /// the clock of the file may be that of a server.
    first_seen: Option<Instant>,
    last_read: Option<Instant>,
    /// The file was read when `stamp` was old enough: any later change has
    /// another time.
    settled: bool,
}

impl<S> Default for Seen<S> {
    fn default() -> Self {
        Self {
            stamp: None,
            first_seen: None,
            last_read: None,
            settled: false,
        }
    }
}

impl<S: PartialEq> Seen<S> {
    /// Whether the file with this stamp has to be read at `now`.
    pub(crate) fn due(&mut self, stamp: Option<S>, now: Instant, look: Look) -> bool {
        if self.first_seen.is_none() || self.stamp != stamp {
            self.stamp = stamp;
            self.first_seen = Some(now);
            self.settled = false;
            return true;
        }
        !self.settled && (look == Look::Command || since(self.last_read, now) >= FRESH)
    }

    /// The file was read at `now`; `whole` when nothing of it was missed.
    pub(crate) fn read(&mut self, now: Instant, whole: bool) {
        self.last_read = Some(now);
        self.settled = whole && since(self.first_seen, now) >= FRESH;
    }
}

fn since(then: Option<Instant>, now: Instant) -> Duration {
    then.map_or(Duration::MAX, |then| now.saturating_duration_since(then))
}
