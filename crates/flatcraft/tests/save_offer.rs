//! The save offer before a send: the window's save bookkeeping.

mod common;

use common::{app_mut, harness, import_square, session, wait_for_long};
use flatcraft::ui::Action;
use flatcraft_engine::prefs::Preferences;

#[test]
fn saving_a_project_remembers_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    let elsewhere = dir.path().join("Elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let other = elsewhere.join("Other.flatcraft");
    s.lock()
        .unwrap()
        .execute(
            "project.save",
            serde_json::json!({ "path": other }),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap();
    let mut h = harness(&dir, s.clone(), false);
    let ctx = h.ctx.clone();
    let doc_id = s.lock().unwrap().doc().id();
    let path = projects.join("Card.flatcraft");
    app_mut(&mut h).apply(&ctx, vec![Action::SaveTo { doc_id, path }]);
    let want = std::path::absolute(&projects).unwrap();
    assert_eq!(
        Preferences::load(dir.path()).last_save_folder,
        Some(want.clone())
    );
    // An open is no save.
    app_mut(&mut h).apply(&ctx, vec![Action::Open(other)]);
    wait_for_long(&mut h);
    assert_eq!(Preferences::load(dir.path()).last_save_folder, Some(want));
}
