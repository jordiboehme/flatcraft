//! The Windows release build shows a startup error or a crash in a message
//! box (`flatcraft::startup_error`). The guard is plain Rust, so it is tested
//! here on every platform with a stand-in for the box. One test: the guard
//! installs a process-wide panic hook.

use std::cell::RefCell;
use std::panic;

use flatcraft::startup_error::{error_text, guard, panic_text};

#[test]
fn errors_and_panics_reach_the_box_and_still_end_the_run() {
    // A run that works shows nothing.
    let shown = RefCell::new(Vec::<String>::new());
    let show = |t: &str| shown.borrow_mut().push(t.to_string());
    assert!(guard(|| Ok(()), show).is_ok());
    assert!(shown.borrow().is_empty());

    // An error is shown and still returned, so main logs it.
    let r = guard(
        || Err(anyhow::anyhow!("no OpenGL here").context("cannot open the window")),
        show,
    );
    let e = r.expect_err("the error is returned");
    assert_eq!(format!("{e:#}"), "cannot open the window: no OpenGL here");
    assert_eq!(
        shown.borrow().as_slice(),
        [error_text("cannot open the window: no OpenGL here")]
    );
    assert!(shown.borrow()[0].starts_with("FlatCraft could not start."));

    // A panic is shown with its message, then passed on.
    shown.borrow_mut().clear();
    let caught = panic::catch_unwind(panic::AssertUnwindSafe(|| {
        guard(|| panic!("the blade fell off"), show)
    }));
    assert!(caught.is_err(), "the panic goes on after the box");
    let texts = shown.borrow();
    assert_eq!(texts.len(), 1);
    assert!(texts[0].starts_with(&panic_text("")[..40]), "{}", texts[0]);
    assert!(texts[0].contains("the blade fell off"), "{}", texts[0]);

    // No em-dash in what people read.
    for t in [error_text("x"), panic_text("x")] {
        assert!(!t.contains('\u{2014}'));
    }
}
