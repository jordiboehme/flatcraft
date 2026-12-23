//! Quits that come from the system, not from the window.
//!
//! The window's own ways to quit (the Quit menu item, its shortcut, the
//! close button) ask first while a cut runs or work is unsaved (see
//! `ui::guard_close`). The system has ways around the window:
//!
//! - macOS: Quit in the Dock menu, Quit in Activity Monitor, logout,
//!   restart and shutdown ask the application delegate
//!   (`applicationShouldTerminate:`). winit's delegate does not answer
//!   that, which means "quit now", so [`install`] adds the answer to it.
//! - Windows: logout, restart and shutdown send `WM_QUERYENDSESSION` to
//!   the window. [`install`] puts a window procedure in front of winit's
//!   that answers it, and the window names its reason
//!   (`ShutdownBlockReasonCreate`) while it would ask.
//!
//! Both answer from [`OsQuit`] alone, never from the session (whose lock a
//! worker or an agent may hold): the window mirrors each frame whether a
//! quit would ask first ([`OsQuit::set_ask_first`]). While it would, the
//! system's quit is refused and the window asks its own question instead
//! ([`OsQuit::take_asked`]). Besides its atomics, a refusal takes two
//! short locks to wake the window: `OsQuit`'s own context slot and egui's
//! context lock (`request_repaint`). That is safe on the window's thread:
//! egui holds its lock only for short sections that never run the event
//! loop or pump messages, so the system's call (between events on macOS,
//! from the message loop on Windows) never lands inside one, and no other
//! thread holds it for long. Words that are being typed are written before
//! the answer ([`OsQuit::save_first`]), with a session that is free that
//! very moment, never one that has to be waited for. A force quit (or Windows ending the session
//! after the person chose "Shut down anyway") cannot be refused.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// The answer to a quit from the system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply {
    /// Quit now: nothing is lost.
    Now,
    /// Not now: the window asks first.
    Cancel,
}

/// Writes what is being typed; false when it could not.
pub type Save = Box<dyn Fn() -> bool + Send>;

/// What the system's quit hooks read, shared with the window.
#[derive(Default)]
pub struct OsQuit {
    ask_first: AtomicBool,
    asked: AtomicBool,
    save: Mutex<Option<Save>>,
    repaint: Mutex<Option<egui::Context>>,
}

/// The one the system's hooks answer from (see [`install`]).
pub static SYSTEM: OsQuit = OsQuit::new();

impl OsQuit {
    pub const fn new() -> Self {
        Self {
            ask_first: AtomicBool::new(false),
            asked: AtomicBool::new(false),
            save: Mutex::new(None),
            repaint: Mutex::new(None),
        }
    }

    /// The window wakes up for an answer of [`Reply::Cancel`].
    pub fn wake(&self, ctx: &egui::Context) {
        *self
            .repaint
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(ctx.clone());
    }

    /// The window's mirror, each frame: true while a quit would ask first
    /// (a job not finished, work still running, unsaved changes). Returns
    /// true when it changed.
    pub fn set_ask_first(&self, on: bool) -> bool {
        let changed = self.ask_first.swap(on, Ordering::SeqCst) != on;
        if changed {
            platform::ask_first_changed(on);
        }
        changed
    }

    /// What a quit writes before it goes through, each frame; `None` when
    /// nothing is being typed. When it cannot be written the window asks
    /// first. It runs on the window's thread and must not wait for a lock.
    pub fn save_first(&self, save: Option<Save>) {
        *self
            .save
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = save;
    }

    /// Nothing is lost: what is being typed is written.
    fn saved(&self) -> bool {
        self.save
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .is_none_or(|save| save())
    }

    /// The system asks to quit: [`Reply::Now`] unless the window would ask
    /// first or something typed cannot be written; then the window is told to ask ([`OsQuit::take_asked`]) and
    /// woken with `request_repaint`, which takes egui's context lock for a
    /// moment (see the module comment for why that is safe here).
    pub fn decide(&self) -> Reply {
        if !self.ask_first.load(Ordering::SeqCst) && self.saved() {
            return Reply::Now;
        }
        self.asked.store(true, Ordering::SeqCst);
        let ctx = self
            .repaint
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
        Reply::Cancel
    }

    /// True once after the system asked to quit and was refused: the
    /// window asks its quit question now.
    pub fn take_asked(&self) -> bool {
        self.asked.swap(false, Ordering::SeqCst)
    }
}

/// Puts the hooks of this platform in place, answering from [`SYSTEM`].
/// Call it once the window exists, from the window's thread. False (with a
/// warning on stderr) when the hook could not be put in place.
#[cfg(not(target_os = "windows"))]
pub fn install(ctx: &egui::Context) -> bool {
    SYSTEM.wake(ctx);
    platform::install()
}

/// Puts the hooks of this platform in place, answering from [`SYSTEM`].
/// Call it once the window exists, from the window's thread, with the
/// window's handle. False (with a warning on stderr) when the hook could
/// not be put in place.
#[cfg(target_os = "windows")]
pub fn install(ctx: &egui::Context, hwnd: isize) -> bool {
    SYSTEM.wake(ctx);
    platform::install(hwnd)
}

#[cfg(target_os = "macos")]
mod platform {
    use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
    use objc2::sel;

    /// winit 0.30's application delegate (`platform_impl/macos/app_state.rs`).
    pub const DELEGATE: &std::ffi::CStr = c"WinitApplicationDelegate";

    /// `NSTerminateCancel` and `NSTerminateNow` (NSApplication.h).
    pub const TERMINATE_CANCEL: usize = 0;
    pub const TERMINATE_NOW: usize = 1;

    /// The Objective-C types of the method: returns an `NSUInteger`, takes
    /// self, the selector and the sender.
    const TYPES: &std::ffi::CStr = c"Q@:@";

    pub fn ask_first_changed(_on: bool) {}

    pub fn install() -> bool {
        match add_answer(DELEGATE) {
            Ok(()) => true,
            Err(e) => {
                eprintln!("warning: a quit from the Dock or the system will not ask first: {e}");
                false
            }
        }
    }

    pub fn reply() -> usize {
        // A panic must not cross into AppKit: one in the answer quits as
        // AppKit would without the hook.
        match std::panic::catch_unwind(|| super::SYSTEM.decide()) {
            Ok(super::Reply::Cancel) => TERMINATE_CANCEL,
            Ok(super::Reply::Now) | Err(_) => TERMINATE_NOW,
        }
    }

    extern "C-unwind" fn should_terminate(
        _this: *mut AnyObject,
        _cmd: Sel,
        _sender: *mut AnyObject,
    ) -> usize {
        reply()
    }

    /// Adds `applicationShouldTerminate:` to the class `name`.
    pub fn add_answer(name: &std::ffi::CStr) -> Result<(), String> {
        let class = AnyClass::get(name)
            .ok_or_else(|| format!("the class {} is not there", name.to_string_lossy()))?;
        let imp: extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize =
            should_terminate;
        // SAFETY: the function has the C ABI of a method with the types
        // in TYPES; the runtime calls it through the matching signature.
        let imp: Imp = unsafe { std::mem::transmute(imp) };
        // SAFETY: the class is registered; adding a method to it is what
        // the runtime offers for that, and TYPES matches `imp`.
        let added = unsafe {
            objc2::ffi::class_addMethod(
                std::ptr::from_ref(class).cast_mut(),
                sel!(applicationShouldTerminate:),
                imp,
                TYPES.as_ptr(),
            )
        };
        if added == Bool::NO {
            return Err(format!(
                "{} answers applicationShouldTerminate: already",
                name.to_string_lossy()
            ));
        }
        Ok(())
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use std::sync::atomic::{AtomicIsize, Ordering};

    /// `WM_QUERYENDSESSION` (winuser.h) and `GWLP_WNDPROC`.
    const WM_QUERYENDSESSION: u32 = 0x0011;
    const GWLP_WNDPROC: i32 = -4;

    /// The reason Windows shows while the window holds up a shutdown.
    const REASON: &str = "FlatCraft has a cut or unsaved work that is not finished.";

    type WndProc = unsafe extern "system" fn(isize, u32, usize, isize) -> isize;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
        fn CallWindowProcW(
            prev: isize,
            hwnd: isize,
            msg: u32,
            wparam: usize,
            lparam: isize,
        ) -> isize;
        fn ShutdownBlockReasonCreate(hwnd: isize, reason: *const u16) -> i32;
        fn ShutdownBlockReasonDestroy(hwnd: isize) -> i32;
    }

    /// The window and winit's window procedure, once installed.
    static HWND: AtomicIsize = AtomicIsize::new(0);
    static PREVIOUS: AtomicIsize = AtomicIsize::new(0);

    pub fn install(hwnd: isize) -> bool {
        let ours: WndProc = window_proc;
        // SAFETY: `hwnd` is the live window of this thread; the new
        // procedure passes every other message to the previous one.
        let previous = unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, ours as usize as isize) };
        if previous == 0 {
            eprintln!("warning: a logout or shutdown will not ask first: SetWindowLongPtrW failed");
            return false;
        }
        PREVIOUS.store(previous, Ordering::SeqCst);
        HWND.store(hwnd, Ordering::SeqCst);
        true
    }

    /// Names the reason while the window would ask (Windows shows it on
    /// its "apps are keeping the PC from shutting down" screen).
    pub fn ask_first_changed(on: bool) {
        let hwnd = HWND.load(Ordering::SeqCst);
        if hwnd == 0 {
            return;
        }
        if on {
            let reason: Vec<u16> = REASON.encode_utf16().chain([0]).collect();
            // SAFETY: a live window of this thread and a NUL-terminated
            // UTF-16 string that outlives the call.
            unsafe { ShutdownBlockReasonCreate(hwnd, reason.as_ptr()) };
        } else {
            // SAFETY: as above.
            unsafe { ShutdownBlockReasonDestroy(hwnd) };
        }
    }

    unsafe extern "system" fn window_proc(
        hwnd: isize,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        // A panic must not cross into Windows: one in the answer falls back
        // to winit's procedure (and so to "end the session").
        let refuse = msg == WM_QUERYENDSESSION
            && std::panic::catch_unwind(|| super::SYSTEM.decide() == super::Reply::Cancel)
                .unwrap_or(false);
        if refuse {
            // FALSE: the session does not end yet.
            return 0;
        }
        // SAFETY: the procedure winit set, called as Windows would.
        unsafe { CallWindowProcW(PREVIOUS.load(Ordering::SeqCst), hwnd, msg, wparam, lparam) }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod platform {
    pub fn ask_first_changed(_on: bool) {}

    pub fn install() -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_may_quit_only_when_nothing_would_ask() {
        let q = OsQuit::new();
        assert_eq!(q.decide(), Reply::Now);
        assert!(!q.take_asked(), "a quit that went through asks nothing");
        assert!(q.set_ask_first(true));
        assert!(!q.set_ask_first(true), "the same wish is no change");
        assert_eq!(q.decide(), Reply::Cancel);
        assert!(q.take_asked(), "the window asks instead");
        assert!(!q.take_asked(), "once");
        q.set_ask_first(false);
        assert_eq!(q.decide(), Reply::Now);
    }

    #[test]
    fn a_refused_quit_wakes_the_window() {
        let ctx = egui::Context::default();
        let q = OsQuit::new();
        q.wake(&ctx);
        q.set_ask_first(true);
        assert_eq!(q.decide(), Reply::Cancel);
        assert!(ctx.has_requested_repaint());
    }

    /// The delegate class is winit's, named in its source: a winit update
    /// must check that the name and the missing answer still hold. Its
    /// version is the one checked.
    #[test]
    fn winit_is_the_version_whose_delegate_was_checked() {
        // A Windows checkout may turn the file's line ends into CRLF.
        let lock = include_str!("../../../Cargo.lock").replace("\r\n", "\n");
        assert!(
            lock.contains("name = \"winit\"\nversion = \"0.30.13\""),
            "winit changed: check that its application delegate is still \
             WinitApplicationDelegate and does not answer \
             applicationShouldTerminate: (os_quit.rs), then update this test"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_answer_is_added_to_a_delegate_class() {
        use objc2::runtime::{AnyClass, AnyObject, ClassBuilder, NSObject};
        use objc2::{ClassType, msg_send, sel};
        let name = c"FlatCraftTestQuitDelegate";
        ClassBuilder::new(name, NSObject::class())
            .unwrap()
            .register();
        platform::add_answer(name).unwrap();
        assert!(
            platform::add_answer(name).is_err(),
            "a second answer is refused"
        );
        let class = AnyClass::get(name).unwrap();
        assert!(class.responds_to(sel!(applicationShouldTerminate:)));
        assert!(platform::add_answer(c"NoSuchFlatCraftClass").is_err());
        // The answer comes from SYSTEM, which nothing holds up here.
        let object: objc2::rc::Retained<AnyObject> = unsafe { msg_send![class, new] };
        let sender: *mut AnyObject = std::ptr::null_mut();
        let reply: usize = unsafe { msg_send![&*object, applicationShouldTerminate: sender] };
        assert_eq!(reply, platform::TERMINATE_NOW);
    }
}
