//! What a Windows release build shows when FlatCraft cannot start or stops
//! on a bug. That build is a GUI program (no console window), so the error
//! that Rust writes to stderr is lost when the app was double-clicked. The
//! release `main` runs through [`guard`], which still lets the error and the
//! panic be logged as before and then shows the text in a message box
//! ([`message_box`]).
//!
//! [`guard`] is plain Rust and runs on every platform, so the tests check it
//! with a stand-in for the message box.

use std::panic::{self, AssertUnwindSafe};
use std::sync::Mutex;

use crate::ui::help::BUG_URL;

/// The title of the message box.
pub const TITLE: &str = "FlatCraft";

/// The text when `main` returns an error, for example a profile folder
/// that cannot be read or no OpenGL on this computer.
pub fn error_text(detail: &str) -> String {
    format!(
        "FlatCraft could not start.\n\n{detail}\n\nIf this keeps happening, please tell us: {BUG_URL}"
    )
}

/// The text when FlatCraft stops on a panic, a bug in FlatCraft.
pub fn panic_text(detail: &str) -> String {
    format!(
        "FlatCraft ran into a bug and has to close. Sorry about that.\n\n{detail}\n\nPlease tell us what you did just before: {BUG_URL}"
    )
}

/// The message of the last panic, kept by the hook [`guard`] installs.
static LAST_PANIC: Mutex<Option<String>> = Mutex::new(None);

/// Runs `run` (the app's real `main`). An error it returns is shown with
/// `show` and then returned, so Rust still writes it to stderr. A panic is
/// logged by the panic hooks as before (the recovery hook included), then
/// shown with `show`, then passed on, so the process still ends as a panic.
///
/// Only a panic that ends `run` is shown. A panic on another thread that
/// FlatCraft survives is logged but shows no box.
pub fn guard(run: impl FnOnce() -> anyhow::Result<()>, show: impl Fn(&str)) -> anyhow::Result<()> {
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        previous(info);
        let text = info.to_string();
        if let Ok(mut last) = LAST_PANIC.lock() {
            *last = Some(text);
        }
    }));
    match panic::catch_unwind(AssertUnwindSafe(run)) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => {
            show(&error_text(&format!("{e:#}")));
            Err(e)
        }
        Err(payload) => {
            let detail = LAST_PANIC
                .lock()
                .ok()
                .and_then(|mut last| last.take())
                .unwrap_or_else(|| "(no message)".to_string());
            show(&panic_text(&detail));
            panic::resume_unwind(payload)
        }
    }
}

/// Shows `text` in a Windows message box with an error icon and waits
/// until the person closes it.
#[cfg(windows)]
pub fn message_box(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW,
    };
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let text = wide(text);
    let title = wide(TITLE);
    // SAFETY: both strings are NUL-terminated UTF-16 and live until the
    // call returns; a null owner window is allowed.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}
