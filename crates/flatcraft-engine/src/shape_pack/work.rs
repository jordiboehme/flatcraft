//! Counting the work, and stopping.

/// After how many looks it asks again whether to stop: around a thousandth
/// of a second.
const ASK_EVERY: u64 = 1 << 16;

/// Why a packing ends early.
#[derive(Debug)]
pub(super) enum Halt {
    Stopped,
    OutOfWork,
}

/// Counts the looks (see [`super::Work`]) and asks whether to stop.
pub(super) struct Meter<'a> {
    used: u64,
    limit: u64,
    ask_at: u64,
    stop: &'a dyn Fn() -> bool,
}

impl<'a> Meter<'a> {
    pub fn new(limit: u64, stop: &'a dyn Fn() -> bool) -> Self {
        Meter {
            used: 0,
            limit,
            ask_at: 0,
            stop,
        }
    }

    pub fn used(&self) -> u64 {
        self.used
    }

    #[inline]
    pub fn spend(&mut self, looks: u64) -> Result<(), Halt> {
        self.used += looks;
        if self.used >= self.ask_at {
            self.ask_at = self.used + ASK_EVERY;
            if (self.stop)() {
                return Err(Halt::Stopped);
            }
        }
        if self.used > self.limit {
            return Err(Halt::OutOfWork);
        }
        Ok(())
    }
}
