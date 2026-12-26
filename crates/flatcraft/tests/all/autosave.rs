//! Autosave: a copy of every document with unsaved changes goes into the
//! window's own recovery folder every 30 s, and goes away at once when
//! the document is saved, closed or thrown away.

use crate::common;
use common::RunPlan;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{AppHarness, app_mut, harness_with, import_square, session};
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::Action;
use flatcraft_engine::recovery;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::json;

struct Window {
    h: AppHarness,
    s: SharedSession,
    clock: Arc<Mutex<Instant>>,
    /// The window's recovery folder.
    copies: PathBuf,
}

/// A window with autosave on, its copies written within the frame, and a
/// clock the test moves.
fn window(dir: &tempfile::TempDir) -> Window {
    let s = session(dir);
    let instance = recovery::claim(dir.path(), 1).unwrap();
    let copies = instance.dir().to_path_buf();
    let clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let h = harness_with(dir, s.clone(), |a| {
        a.with_clock(move || *c.lock().unwrap())
            .with_recovery(Arc::new(instance))
            .with_inline_autosave()
    });
    Window {
        h,
        s,
        clock,
        copies,
    }
}

impl Window {
    /// Moves the clock on by `secs` and lets the window draw.
    fn wait(&mut self, secs: u64) {
        *self.clock.lock().unwrap() += Duration::from_secs(secs);
        self.h.run_plan();
    }
}

/// The names in `dir`, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// The doc ids that have a copy (an archive and its sidecar).
fn copies(dir: &Path) -> Vec<String> {
    names(dir)
        .into_iter()
        .filter_map(|n| n.strip_suffix(".json").map(str::to_string))
        .filter(|id| dir.join(format!("{id}.flatcraft")).is_file())
        .collect()
}

#[test]
fn a_change_is_copied_after_the_interval_and_removed_on_save() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window(&dir);
    import_square(&w.s);
    w.wait(29);
    assert!(copies(&w.copies).is_empty(), "not yet");
    w.wait(2);
    let id = w.s.lock().unwrap().doc().id();
    assert_eq!(copies(&w.copies), [id.to_string()]);
    // Nothing changed: the next pass writes nothing new.
    w.wait(31);
    assert_eq!(copies(&w.copies), [id.to_string()]);

    let out = tempfile::tempdir().unwrap();
    w.s.lock()
        .unwrap()
        .execute(
            "project.save",
            json!({ "path": out.path().join("tags.flatcraft") }),
            Origin::User,
        )
        .unwrap();
    w.h.step();
    assert!(copies(&w.copies).is_empty(), "gone in the next frame");
    assert!(names(&w.copies).is_empty(), "{:?}", names(&w.copies));
}

#[test]
fn closing_with_discard_removes_the_copy_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window(&dir);
    import_square(&w.s);
    w.wait(31);
    assert_eq!(copies(&w.copies).len(), 1);
    let id = w.s.lock().unwrap().doc().id();
    let ctx = w.h.ctx.clone();
    app_mut(&mut w.h).apply(&ctx, vec![Action::Close(id)]);
    w.h.run_plan();
    w.h.get_by_role_and_label(Role::Button, "Don't Save")
        .click();
    w.h.step();
    w.h.step();
    assert!(
        w.s.lock().unwrap().docs.iter().all(|d| d.id() != id),
        "the document closed"
    );
    assert!(copies(&w.copies).is_empty());
}

#[test]
fn nothing_is_written_next_to_the_project_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window(&dir);
    let out = tempfile::tempdir().unwrap();
    let project = out.path().join("tags.flatcraft");
    import_square(&w.s);
    w.s.lock()
        .unwrap()
        .execute("project.save", json!({ "path": project }), Origin::User)
        .unwrap();
    import_square(&w.s);
    w.wait(31);
    assert_eq!(copies(&w.copies).len(), 1, "a copy was written");
    let entry: recovery::Entry = serde_json::from_slice(
        &std::fs::read(w.copies.join(format!("{}.json", copies(&w.copies)[0]))).unwrap(),
    )
    .unwrap();
    assert_eq!(entry.name, "tags");
    assert_eq!(entry.original.as_deref(), Some(project.as_path()));
    assert_eq!(names(out.path()), ["tags.flatcraft"]);
}

#[test]
fn the_worker_writes_the_copy_and_a_save_removes_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let instance = recovery::claim(dir.path(), 1).unwrap();
    let folder = instance.dir().to_path_buf();
    let clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let mut h = harness_with(&dir, s.clone(), |a| {
        a.with_clock(move || *c.lock().unwrap())
            .with_recovery(Arc::new(instance))
    });
    import_square(&s);
    *clock.lock().unwrap() += Duration::from_secs(31);
    common::wait_until(&mut h, |a| a.autosave.writing());
    assert_eq!(copies(&folder).len(), 1, "written on the worker");
    let out = tempfile::tempdir().unwrap();
    s.lock()
        .unwrap()
        .execute(
            "project.save",
            json!({ "path": out.path().join("tags.flatcraft") }),
            Origin::User,
        )
        .unwrap();
    h.step();
    assert!(copies(&folder).is_empty());
}

#[test]
fn a_normal_exit_removes_the_folder_and_its_lock() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window(&dir);
    import_square(&w.s);
    w.wait(31);
    assert_eq!(copies(&w.copies).len(), 1);
    let lock = w.copies.with_extension("lock");
    assert!(lock.is_file());
    app_mut(&mut w.h).autosave.exit();
    assert!(!w.copies.exists(), "the folder goes");
    assert!(!lock.exists(), "and its lock");
    assert!(app_mut(&mut w.h).autosave.instance.is_none());
}

#[test]
fn a_copy_the_panic_hook_wrote_goes_after_a_save() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window(&dir);
    import_square(&w.s);
    w.h.run_plan();
    // A caught panic before the first pass: only the hook wrote a copy.
    assert_eq!(flatcraft::recovery_hook::flush_now(&w.s, &w.copies, 1), 1);
    w.h.step();
    assert_eq!(
        copies(&w.copies).len(),
        1,
        "the hook's copy stays while dirty"
    );
    let out = tempfile::tempdir().unwrap();
    w.s.lock()
        .unwrap()
        .execute(
            "project.save",
            json!({ "path": out.path().join("tags.flatcraft") }),
            Origin::User,
        )
        .unwrap();
    w.h.step();
    assert!(copies(&w.copies).is_empty(), "gone in the next frame");
}

#[test]
fn a_copy_written_for_a_document_saved_meanwhile_goes_when_it_lands() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let instance = recovery::claim(dir.path(), 1).unwrap();
    let folder = instance.dir().to_path_buf();
    let clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let mut h = harness_with(&dir, s.clone(), |a| {
        a.with_clock(move || *c.lock().unwrap())
            .with_recovery(Arc::new(instance))
    });
    import_square(&s);
    *clock.lock().unwrap() += Duration::from_secs(31);
    h.step();
    // Saved while the pass may still write.
    let out = tempfile::tempdir().unwrap();
    s.lock()
        .unwrap()
        .execute(
            "project.save",
            json!({ "path": out.path().join("tags.flatcraft") }),
            Origin::User,
        )
        .unwrap();
    common::wait_until(&mut h, |a| a.autosave.writing());
    h.step();
    assert!(copies(&folder).is_empty());
}
