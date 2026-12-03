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

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use flatcraft_engine::recovery;
use flatcraft_mcp::SharedSession;

/// Set when the hook wrote copies; the window then prunes the copies of
/// documents that are clean by now ([`take_flushed`]).
static FLUSHED: AtomicBool = AtomicBool::new(false);

/// Whether the hook wrote copies since the last call.
pub fn take_flushed() -> bool {
    FLUSHED.swap(false, Ordering::Relaxed)
}

/// Installs the hook for `session`, writing into the folder `dir`.
pub fn install(session: SharedSession, dir: PathBuf) {
    let previous = std::panic::take_hook();
    let last = AtomicU64::new(0);
    std::panic::set_hook(Box::new(move |info| {
        previous(info);
        // A panic in here would abort the process: nothing may escape.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
            if !due(&last, now) {
                return;
            }
            if recovery::flush(&session, &dir, now / 1000) > 0 {
                FLUSHED.store(true, Ordering::Relaxed);
            }
        }));
    }));
}

/// Whether a flush may run at `now_ms` (unix milliseconds): the last one
/// (`last`, 0 for none) was at least [`recovery::FLUSH_GAP`] ago. Takes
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
        // A clock that went back waits too.
        assert!(!due(&last, 5_000));
    }
}
