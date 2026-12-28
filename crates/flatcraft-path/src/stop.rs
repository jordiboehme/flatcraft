//! Giving up a plan nobody waits for any more.
//!
//! Only who plans something just to look at it sets a flag ([`until`]).
//! Without one nothing here has an effect, and a flag never changes a plan:
//! it is the same one or [`PlanError::Stopped`](crate::PlanError::Stopped).

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

thread_local! {
    static FLAG: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
}

/// Puts the flag from before back, after a panic too.
struct Before(Option<Arc<AtomicBool>>);

impl Drop for Before {
    fn drop(&mut self) {
        FLAG.set(self.0.take());
    }
}

/// Does `work`. Once `stop` is set, a plan `work` makes on this thread ends at
/// its next path with [`PlanError::Stopped`](crate::PlanError::Stopped).
pub fn until<T>(stop: &Arc<AtomicBool>, work: impl FnOnce() -> T) -> T {
    let _before = Before(FLAG.replace(Some(Arc::clone(stop))));
    work()
}

/// Whether the plan made on this thread is not wanted any more. Once true it
/// stays true until the work of [`until`] is over.
pub(crate) fn asked() -> bool {
    FLAG.with_borrow(|flag| flag.as_ref().is_some_and(|f| f.load(Ordering::Relaxed)))
}
