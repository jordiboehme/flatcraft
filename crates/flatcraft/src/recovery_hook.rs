//! The window's panic hook: after the hook that was there before (it
//! prints the message), every document with unsaved changes is written
//! once more into this process's recovery folder
//! ([`flatcraft_engine::recovery::flush`]), so a crash loses at most what
//! happened since that moment. Only `main` installs it, for the window; a
//! test never does (the hook is process-wide).
//!
//! The hook also runs for panics that are caught (in commands, saves and
//! workers), so it flushes at most once per
//! [`flatcraft_engine::recovery::FLUSH_GAP`]. It never waits for the
//! session: `flush` takes it only when it is free.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use flatcraft_engine::recovery;
use flatcraft_engine::session::Session;
use flatcraft_mcp::SharedSession;

/// How often the hook wrote copies. The window compares it with the
/// count it saw last, then tracks the copies of every dirty document, so
/// a document saved after a caught panic loses its copy too.
static FLUSHES: AtomicU64 = AtomicU64::new(0);

/// How often the hook wrote copies so far.
pub fn flushes() -> u64 {
    FLUSHES.load(Ordering::Relaxed)
}

/// Writes a copy of every dirty document of `session` into `dir`
/// ([`recovery::flush`]) and counts it in [`flushes`]. What the hook
/// runs; tests call it by hand.
pub fn flush_now(session: &Mutex<Session>, dir: &Path, now_unix_s: u64) -> usize {
    let n = recovery::flush(session, dir, now_unix_s);
    if n > 0 {
        FLUSHES.fetch_add(1, Ordering::Relaxed);
    }
    n
}

/// Installs the hook for `session`, writing into the folder `dir`.
pub fn install(session: SharedSession, dir: PathBuf) {
    let previous = std::panic::take_hook();
    let last = AtomicU64::new(0);
    // The gap is measured on a monotonic clock, so a wall clock set back
    // never holds the flushes off.
    let started = Instant::now();
    std::panic::set_hook(Box::new(move |info| {
        previous(info);
        // A second panic inside a panic hook aborts the process before
        // any unwinding, so `catch_unwind` cannot save it: nothing on
        // this path may panic (no unwrap, no indexing; `flush` is built
        // the same way). The wrapper only guards against a future change.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let since = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            if !due(&last, since) {
                return;
            }
            let now_s = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            flush_now(&session, &dir, now_s);
        }));
    }));
}

/// Whether a flush may run at `now_ms` (milliseconds on a monotonic
/// clock): the last one (`last`, 0 for none) was at least
/// [`recovery::FLUSH_GAP`] ago. Takes
/// the slot when it says yes, so two panics at once flush only once.
pub fn due(last: &AtomicU64, now_ms: u64) -> bool {
    let gap = u64::try_from(recovery::FLUSH_GAP.as_millis()).unwrap_or(u64::MAX);
    let before = last.load(Ordering::Relaxed);
    if before != 0 && now_ms.saturating_sub(before) < gap {
        return false;
    }
    last.compare_exchange(before, now_ms.max(1), Ordering::Relaxed, Ordering::Relaxed)
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flush_comes_at_most_once_per_gap() {
        let last = AtomicU64::new(0);
        assert!(due(&last, 10_000), "the first one");
        assert!(!due(&last, 10_001));
        assert!(!due(&last, 11_999));
        assert!(due(&last, 12_000), "two seconds later");
        assert!(!due(&last, 12_500));
        // The very first moment of the clock counts as a flush too.
        let early = AtomicU64::new(0);
        assert!(due(&early, 0));
        assert!(!due(&early, 1_000));
    }
}
