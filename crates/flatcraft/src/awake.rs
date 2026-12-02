//! Keeps the computer and its display awake while a knife moves.
//!
//! A cut can take a while, and a computer that falls asleep in the middle
//! stops talking to the plotter. While a job runs or is paused on a
//! machine that moves a knife (a plotter, the test machine), the window
//! holds the computer awake ([`KeepAwake::set`]) and lets go when no such
//! job is left.
//!
//! The platform call sits behind the [`Awake`] trait: macOS takes two IOKit
//! power assertions (no idle system sleep, no idle display sleep), Windows
//! sets the thread's execution state, and elsewhere nothing happens. Tests
//! give the window a fake. All calls come from the window's thread, which
//! matters on Windows: the execution state belongs to the thread that set
//! it.

/// One platform's way to keep the computer awake.
pub trait Awake: Send {
    /// Keeps the computer from idle sleep and the display from sleeping.
    fn hold(&mut self);
    /// Lets the computer sleep again.
    fn release(&mut self);
}

/// Does nothing: the window's default (tests, and platforms without a
/// call). `main` installs [`system`].
#[derive(Debug, Default)]
pub struct Nothing;

impl Awake for Nothing {
    fn hold(&mut self) {}
    fn release(&mut self) {}
}

/// The hold of the window: calls the platform only when the wish changes,
/// so a frame never takes a second hold, and lets go when it is dropped.
pub struct KeepAwake {
    platform: Box<dyn Awake>,
    held: bool,
}

impl KeepAwake {
    pub fn new(platform: Box<dyn Awake>) -> Self {
        Self {
            platform,
            held: false,
        }
    }

    /// Holds the computer awake while `on`, and lets go once it is not.
    pub fn set(&mut self, on: bool) {
        if on == self.held {
            return;
        }
        if on {
            self.platform.hold();
        } else {
            self.platform.release();
        }
        self.held = on;
    }

    /// The computer is held awake now.
    pub fn held(&self) -> bool {
        self.held
    }
}

impl Default for KeepAwake {
    fn default() -> Self {
        Self::new(Box::new(Nothing))
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        self.set(false);
    }
}

/// The platform's hold: IOKit on macOS, the execution state on Windows,
/// nothing elsewhere.
pub fn system() -> Box<dyn Awake> {
    #[cfg(target_os = "macos")]
    {
        Box::new(mac::Assertions::default())
    }
    #[cfg(windows)]
    {
        Box::new(win::ExecutionState)
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        Box::new(Nothing)
    }
}

/// What the hold says about itself in the system's power report
/// (`pmset -g assertions` on macOS).
#[cfg(target_os = "macos")]
const REASON: &str = "FlatCraft: a machine is cutting";

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;

    use objc2_foundation::NSString;

    /// `IOPMAssertionID` (IOPMLib.h).
    type AssertionId = u32;
    /// `kIOPMAssertionLevelOn`.
    const LEVEL_ON: u32 = 255;
    /// `kIOReturnSuccess`.
    const SUCCESS: i32 = 0;
    /// `kIOPMAssertPreventUserIdleSystemSleep` and
    /// `kIOPMAssertPreventUserIdleDisplaySleep`.
    const KINDS: [&str; 2] = ["PreventUserIdleSystemSleep", "PreventUserIdleDisplaySleep"];

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPMAssertionCreateWithName(
            kind: *const c_void,
            level: u32,
            name: *const c_void,
            id: *mut AssertionId,
        ) -> i32;
        fn IOPMAssertionRelease(id: AssertionId) -> i32;
    }

    /// The assertions this process holds now.
    #[derive(Default)]
    pub struct Assertions(Vec<AssertionId>);

    impl super::Awake for Assertions {
        fn hold(&mut self) {
            if !self.0.is_empty() {
                return;
            }
            let name = NSString::from_str(super::REASON);
            for kind in KINDS {
                let kind = NSString::from_str(kind);
                let mut id: AssertionId = 0;
                // SAFETY: NSString is toll-free bridged to CFString; both
                // strings live until the call returns, and `id` is a valid
                // place for the new assertion's id.
                let r = unsafe {
                    IOPMAssertionCreateWithName(
                        (&*kind as *const NSString).cast(),
                        LEVEL_ON,
                        (&*name as *const NSString).cast(),
                        &mut id,
                    )
                };
                if r == SUCCESS {
                    self.0.push(id);
                }
            }
        }

        fn release(&mut self) {
            for id in self.0.drain(..) {
                // SAFETY: `id` came from IOPMAssertionCreateWithName and is
                // released once.
                unsafe {
                    IOPMAssertionRelease(id);
                }
            }
        }
    }
}

#[cfg(windows)]
mod win {
    /// `ES_CONTINUOUS`, `ES_SYSTEM_REQUIRED` and `ES_DISPLAY_REQUIRED`
    /// (winbase.h).
    const ES_CONTINUOUS: u32 = 0x8000_0000;
    const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
    const ES_DISPLAY_REQUIRED: u32 = 0x0000_0002;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetThreadExecutionState(flags: u32) -> u32;
    }

    /// The execution state of the window's thread.
    pub struct ExecutionState;

    impl super::Awake for ExecutionState {
        fn hold(&mut self) {
            // SAFETY: a plain call with flags; it only changes this
            // thread's execution state.
            unsafe {
                SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED);
            }
        }

        fn release(&mut self) {
            // SAFETY: as above; ES_CONTINUOUS alone clears the hold.
            unsafe {
                SetThreadExecutionState(ES_CONTINUOUS);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Count(Arc<Mutex<(u32, u32)>>);

    impl Awake for Count {
        fn hold(&mut self) {
            self.0.lock().unwrap().0 += 1;
        }
        fn release(&mut self) {
            self.0.lock().unwrap().1 += 1;
        }
    }

    #[test]
    fn the_platform_is_called_only_when_the_wish_changes() {
        let count = Count::default();
        let mut k = KeepAwake::new(Box::new(count.clone()));
        k.set(false);
        k.set(true);
        k.set(true);
        assert!(k.held());
        k.set(false);
        k.set(false);
        assert_eq!(*count.0.lock().unwrap(), (1, 1));
        k.set(true);
        drop(k);
        assert_eq!(*count.0.lock().unwrap(), (2, 2), "dropping lets go");
    }

    #[test]
    fn the_system_hold_can_be_taken_and_released() {
        // Takes the real hold for a moment: nothing to check but that it
        // neither panics nor keeps a hold after the release.
        let mut k = KeepAwake::new(system());
        k.set(true);
        k.set(false);
        assert!(!k.held());
    }
}
