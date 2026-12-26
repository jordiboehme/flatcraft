//! Home's Start page: the New cards, the recent projects and the samples.

use crate::common;
use common::RunPlan;

use common::{
    FakePicker, SQUARE_SVG, app, harness_sized, harness_with, session, wait_for_long,
    wait_for_source_check,
};
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::Workspace;

#[test]
fn new_project_card_starts_an_empty_project_in_prepare() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_with(&dir, s.clone(), |a| a);
    h.get_by_role_and_label(Role::Button, "New project").click();
    wait_for_source_check(&mut h);
    let st = s.lock().unwrap();
    assert_eq!(st.docs.len(), 1, "the empty start document is used");
    assert!(st.doc().document.objects.is_empty());
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
}

/// Several files chosen on Home go into one new project, in one step.
#[test]
fn import_card_takes_several_files() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let files: Vec<PathBuf> = ["b.svg", "a.svg"]
        .iter()
        .map(|f| {
            let path = dir.path().join(f);
            std::fs::write(&path, common::SQUARE_SVG).unwrap();
            path
        })
        .collect();
    let picker = FakePicker::choosing(files);
    let mut h = harness_with(&dir, s.clone(), |a| a.with_file_picker(picker.clone()));
    h.get_by_role_and_label(Role::Button, "Import design...")
        .click();
    h.run_plan();
    common::wait_for_long(&mut h);
    let st = s.lock().unwrap();
    let objects = &st.doc().document.objects;
    let names: Vec<&str> = objects.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(names, ["a", "b"]);
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
}

#[test]
fn import_card_asks_first_and_imports_into_a_new_project() {
    let dir = tempfile::tempdir().unwrap();
    let svg = dir.path().join("star.svg");
    std::fs::write(&svg, SQUARE_SVG).unwrap();
    let s = session(&dir);
    // The first document has content, so the import gets a new one.
    s.lock().unwrap().doc_mut().dirty = true;
    let picker = FakePicker::answering([svg.clone()]);
    let requests = picker.requests.clone();
    let mut h = harness_with(&dir, s.clone(), |a| a.with_file_picker(picker));
    h.get_by_role_and_label(Role::Button, "Import design...")
        .click();
    wait_for_source_check(&mut h);
    {
        let st = s.lock().unwrap();
        assert_eq!(st.docs.len(), 2);
        assert_eq!(st.doc().document.objects.len(), 1);
        assert!(st.docs[0].document.objects.is_empty());
    }
    assert_eq!(requests.lock().unwrap()[0].title, "Import");
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);

    // Cancelled: no new project, Home stays.
    h.get_by_role_and_label(Role::Button, "Home").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Import design...")
        .click();
    h.run_plan();
    assert_eq!(s.lock().unwrap().docs.len(), 2);
    assert_eq!(app(&h).ui.workspace, Workspace::Home);
}

#[test]
fn open_card_opens_the_file_dialog() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("coasters.flatcraft");
    s.lock()
        .unwrap()
        .execute(
            "project.save",
            serde_json::json!({ "path": path }),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap();
    let picker = FakePicker::answering([path.clone()]);
    let requests = picker.requests.clone();
    let mut h = harness_with(&dir, s.clone(), |a| a.with_file_picker(picker));
    h.get_by_role_and_label(Role::Button, "Open...").click();
    wait_for_source_check(&mut h);
    assert_eq!(requests.lock().unwrap()[0].title, "Open");
    assert_eq!(
        s.lock().unwrap().doc().path.as_deref(),
        Some(path.as_path())
    );
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
}

#[test]
fn the_new_cards_wrap_at_the_smallest_window() {
    let dir = tempfile::tempdir().unwrap();
    let h = harness_sized(&dir, session(&dir), [900.0, 600.0], 8, |a| a);
    let new = h.get_by_role_and_label(Role::Button, "New project").rect();
    let import = h
        .get_by_role_and_label(Role::Button, "Import design...")
        .rect();
    let open = h.get_by_role_and_label(Role::Button, "Open...").rect();
    // Two columns: Open starts the second row.
    assert!((new.top() - import.top()).abs() < 0.5);
    assert!(open.top() > new.bottom());
    assert!((open.left() - new.left()).abs() < 0.5);
    assert!(import.right() <= 900.0);
}

// ---------------------------------------------------------------- recent

use common::{app_mut, painted, wait_until};
use flatcraft_engine::session::Origin;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A fixed wall clock: 2026-11-25 12:00 UTC.
const NOW: u64 = 1_795_608_000;

fn fixed_clock() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(NOW)
}

/// Saves a project with one square, outside the window, and closes it.
fn saved_project(s: &flatcraft_mcp::SharedSession, path: &Path) {
    let mut st = s.lock().unwrap();
    st.execute(
        "object.import_svg",
        json!({ "svg": SQUARE_SVG, "name": "square" }),
        Origin::User,
    )
    .unwrap();
    st.execute("project.save", json!({ "path": path }), Origin::User)
        .unwrap();
    let id = st.doc().id();
    st.execute("document.new", json!({}), Origin::User).unwrap();
    st.execute("document.close", json!({ "doc_id": id }), Origin::User)
        .unwrap();
}

fn texts(h: &common::AppHarness) -> Vec<String> {
    painted(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) => Some(t.galley.text().to_string()),
            _ => None,
        })
        .collect()
}

/// Steps until Home's picture worker is done.
fn wait_for_pictures(h: &mut common::AppHarness) {
    wait_until(h, |a| a.ui.home.busy());
}

#[test]
fn a_recent_row_opens_its_project_and_says_when_and_where() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("coasters.flatcraft");
    saved_project(&s, &path);
    {
        let mut st = s.lock().unwrap();
        st.prefs.recent_projects = vec![path.clone()];
        st.prefs.recent_details = vec![flatcraft_engine::prefs::RecentDetail {
            path: path.clone(),
            opened_unix_s: NOW - 2 * 3600 - 60,
            workspace: "Cut".into(),
        }];
    }
    let mut h = harness_with(&dir, s.clone(), |a| a.with_wall_clock(fixed_clock));
    wait_for_pictures(&mut h);
    let t = texts(&h);
    assert!(t.contains(&"2 hours ago".to_string()), "{t:?}");
    assert!(t.contains(&Workspace::Prepare.name().to_string()), "{t:?}");
    h.get_by_role_and_label(Role::Button, "Open coasters")
        .click();
    wait_for_source_check(&mut h);
    assert_eq!(
        s.lock().unwrap().doc().path.as_deref(),
        Some(path.as_path())
    );
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
    // Opening made it the newest, opened now.
    let st = s.lock().unwrap();
    let d = st.prefs.recent_detail(&path).unwrap();
    assert_eq!(d.opened_unix_s, NOW);
}

#[test]
fn a_project_last_in_cut_shows_and_comes_back_in_prepare() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("coasters.flatcraft");
    saved_project(&s, &path);
    let picker = FakePicker::default();
    let mut h = harness_with(&dir, s.clone(), |a| a.with_file_picker(picker));
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::Open(path.clone())]);
    common::wait_for_long(&mut h);
    let opened = s.lock().unwrap().doc().id();
    // Go to Prepare, then a new document, then Home.
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    wait_for_source_check(&mut h);
    s.lock()
        .unwrap()
        .execute("document.new", json!({}), Origin::User)
        .unwrap();
    app_mut(&mut h).ui.workspace = Workspace::Home;
    wait_for_pictures(&mut h);
    assert!(texts(&h).contains(&"Open now".to_string()));
    let docs = s.lock().unwrap().docs.len();
    h.get_by_role_and_label(Role::Button, "Go to coasters")
        .click();
    wait_for_source_check(&mut h);
    assert_eq!(s.lock().unwrap().doc().id(), opened);
    assert_eq!(s.lock().unwrap().docs.len(), docs, "no second copy opened");
    // It was last in Prepare, so it comes back in Prepare.
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
    let st = s.lock().unwrap();
    assert_eq!(
        st.prefs.recent_detail(&path).unwrap().workspace,
        "prepare-job"
    );
}

#[test]
fn a_recent_detail_from_0_3_0_says_where_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let coasters = dir.path().join("coasters.flatcraft");
    let plaques = dir.path().join("plaques.flatcraft");
    saved_project(&s, &coasters);
    saved_project(&s, &plaques);
    {
        let mut st = s.lock().unwrap();
        st.prefs.recent_projects = vec![coasters.clone(), plaques.clone()];
        st.prefs.recent_details = vec![
            flatcraft_engine::prefs::RecentDetail {
                path: coasters.clone(),
                opened_unix_s: NOW - 60,
                workspace: "Cut".into(),
            },
            flatcraft_engine::prefs::RecentDetail {
                path: plaques.clone(),
                opened_unix_s: NOW - 120,
                workspace: "Prepare".into(),
            },
        ];
    }
    let mut h = harness_with(&dir, s.clone(), |a| a.with_wall_clock(fixed_clock));
    wait_for_pictures(&mut h);
    let t = texts(&h);
    assert!(t.contains(&Workspace::Prepare.name().to_string()), "{t:?}");
    assert!(t.contains(&Workspace::Layout.name().to_string()), "{t:?}");
    // The "Prepare" project open in a tab, then Home: it comes back in Layout.
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::Open(plaques.clone())]);
    common::wait_for_long(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Home;
    wait_for_pictures(&mut h);
    // Opening stored the new key; put the 0.3.0 text back.
    {
        let mut st = s.lock().unwrap();
        let d = st
            .prefs
            .recent_details
            .iter_mut()
            .find(|d| d.path == plaques)
            .unwrap();
        d.workspace = "Prepare".into();
    }
    wait_for_pictures(&mut h);
    h.get_by_role_and_label(Role::Button, "Go to plaques")
        .click();
    wait_for_source_check(&mut h);
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
}

#[test]
fn a_missing_recent_project_can_be_located_or_removed() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let moved = dir.path().join("new place.flatcraft");
    saved_project(&s, &moved);
    let gone = dir.path().join("old place.flatcraft");
    let other = dir.path().join("lost.flatcraft");
    s.lock().unwrap().prefs.recent_projects = vec![gone.clone(), other.clone()];
    let picker = FakePicker::answering([moved.clone()]);
    let requests = picker.requests.clone();
    let mut h = harness_with(&dir, s.clone(), |a| a.with_file_picker(picker));
    assert!(texts(&h).contains(&"File moved or deleted".to_string()));
    // Locate the first one.
    h.get_all_by_role_and_label(Role::Button, "Locate...")
        .next()
        .unwrap()
        .click();
    wait_for_source_check(&mut h);
    {
        // The dialog's title names the project as the list does; the file
        // name it suggests keeps the extension.
        let asked = requests.lock().unwrap();
        assert_eq!(asked[0].title, "Locate old place");
        assert_eq!(asked[0].file_name.as_deref(), Some("old place.flatcraft"));
    }
    assert_eq!(
        s.lock().unwrap().doc().path.as_deref(),
        Some(moved.as_path())
    );
    assert_eq!(
        s.lock().unwrap().prefs.recent_projects,
        [moved.clone(), other.clone()]
    );
    // Remove the other one.
    app_mut(&mut h).ui.workspace = Workspace::Home;
    wait_for_pictures(&mut h);
    h.get_by_role_and_label(Role::Button, "Remove from list")
        .click();
    h.run_plan();
    assert_eq!(
        s.lock().unwrap().prefs.recent_projects,
        std::slice::from_ref(&moved)
    );
    // Stored, details too.
    let stored = flatcraft_engine::Preferences::load(dir.path());
    assert_eq!(stored.recent_projects, std::slice::from_ref(&moved));
    assert_eq!(stored.recent_details.len(), 1);
    assert_eq!(stored.recent_details[0].path, moved);
}

#[test]
fn right_click_removes_a_recent_project() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("coasters.flatcraft");
    saved_project(&s, &path);
    s.lock().unwrap().prefs.recent_projects = vec![path.clone()];
    let mut h = harness_with(&dir, s.clone(), |a| a);
    wait_for_pictures(&mut h);
    h.get_by_role_and_label(Role::Button, "Open coasters")
        .click_secondary();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Remove from list")
        .click();
    h.run_plan();
    assert!(s.lock().unwrap().prefs.recent_projects.is_empty());
    assert!(path.exists(), "no file is deleted");
}

/// The picture Home shows for `path`: the version it was read at and the
/// texture size, or `None` while there is none.
fn shown(h: &common::AppHarness, path: &Path) -> Option<(String, [usize; 2])> {
    let id = flatcraft_engine::thumbnails::project_id(path);
    match app(h).ui.home.thumbs.get(&id)? {
        (v, flatcraft::ui::home::Thumb::Ready(tex)) => Some((v.clone(), tex.resolution())),
        _ => None,
    }
}

#[test]
fn pictures_come_from_the_project_file_and_refresh_on_save() {
    // The config dir and the project's folder are apart, so a picture
    // next to the project would show.
    let dir = tempfile::tempdir().unwrap();
    let projects = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = projects.path().join("coasters.flatcraft");
    saved_project(&s, &path);
    s.lock().unwrap().prefs.recent_projects = vec![path.clone()];
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| {
        a.with_inline_pictures(false)
            .with_thumbnailer(move |p, f, m| {
                counted.fetch_add(1, Ordering::SeqCst);
                flatcraft::ui::home::render_project(p, f, m)
            })
    });
    wait_for_pictures(&mut h);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let v1 = flatcraft_engine::thumbnails::project_version(&path).unwrap();
    // The picture the save put into the project file, 512 px.
    let (version, size) = shown(&h, &path).expect("a picture");
    assert_eq!(version, v1);
    assert_eq!(size[0].max(size[1]), 512);
    let png = flatcraft_core::project::read_thumbnail(&path)
        .unwrap()
        .unwrap();
    // Nothing next to the project and nothing in the config dir.
    let next_to: Vec<_> = std::fs::read_dir(projects.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(next_to, ["coasters.flatcraft"]);
    assert!(!dir.path().join("thumbnails").exists());
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1, "read once");

    // Open, change and save in the window: the file carries a new
    // picture and Home reads it again.
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::Open(path.clone())]);
    common::wait_for_long(&mut h);
    let doc = s.lock().unwrap().doc().id();
    s.lock()
        .unwrap()
        .execute(
            "object.move",
            json!({ "ids": [1], "dx_mm": 100.0, "dy_mm": 100.0 }),
            Origin::User,
        )
        .unwrap();
    // A file system with coarse times still sees a new size or time.
    std::thread::sleep(Duration::from_millis(20));
    app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::Save { doc_id: doc }]);
    let v2 = flatcraft_engine::thumbnails::project_version(&path).unwrap();
    assert_ne!(v1, v2);
    let png2 = flatcraft_core::project::read_thumbnail(&path)
        .unwrap()
        .unwrap();
    assert_ne!(png, png2, "the picture shows the moved square");
    app_mut(&mut h).ui.workspace = Workspace::Home;
    wait_for_pictures(&mut h);
    assert_eq!(shown(&h, &path).map(|(v, _)| v), Some(v2));
    assert_eq!(calls.load(Ordering::SeqCst), 2, "read again after the save");
}

#[test]
fn home_shows_the_eight_newest_and_show_all_lists_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let paths: Vec<PathBuf> = (1..=11)
        .map(|i| dir.path().join(format!("p{i:02}.flatcraft")))
        .collect();
    s.lock().unwrap().prefs.recent_projects = paths.clone();
    // Tall enough that "Show fewer" is on screen under all eleven rows.
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1600.0], 8, |a| a);
    // All missing: one Remove button per shown row.
    assert_eq!(
        h.get_all_by_role_and_label(Role::Button, "Remove from list")
            .count(),
        8
    );
    h.get_by_role_and_label(Role::Button, "Show all (11)")
        .click();
    h.run_plan();
    assert_eq!(
        h.get_all_by_role_and_label(Role::Button, "Remove from list")
            .count(),
        11
    );
    h.get_by_role_and_label(Role::Button, "Show fewer").click();
    h.run_plan();
    assert_eq!(
        h.get_all_by_role_and_label(Role::Button, "Remove from list")
            .count(),
        8
    );
}

#[test]
fn the_recent_list_keeps_more_than_the_menu_shows() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_with(&dir, s.clone(), |a| a);
    let ctx = h.ctx.clone();
    for i in 0..flatcraft::ui::MAX_RECENT + 2 {
        let p = dir.path().join(format!("p{i:02}.flatcraft"));
        s.lock()
            .unwrap()
            .execute("project.save", json!({ "path": p }), Origin::User)
            .unwrap();
        app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::Open(p)]);
        common::wait_for_long(&mut h);
    }
    let st = s.lock().unwrap();
    assert_eq!(st.prefs.recent_projects.len(), flatcraft::ui::MAX_RECENT);
    assert_eq!(st.prefs.recent_details.len(), flatcraft::ui::MAX_RECENT);
    const { assert!(flatcraft::ui::MAX_RECENT > flatcraft::ui::home::SHOWN_RECENT) };
    const { assert!(flatcraft::ui::MENU_RECENT < flatcraft::ui::MAX_RECENT) };
}

#[test]
fn right_click_removes_a_missing_recent_project() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let gone = dir.path().join("gone.flatcraft");
    s.lock().unwrap().prefs.recent_projects = vec![gone];
    let mut h = harness_with(&dir, s.clone(), |a| a);
    let at = h
        .get_by_role_and_label(Role::Button, "Locate...")
        .rect()
        .left_center()
        - egui::vec2(200.0, 0.0);
    h.hover_at(at);
    h.event(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Secondary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.event(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Secondary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_plan();
    // The row's own button and the menu's.
    let removes: Vec<_> = h
        .get_all_by_role_and_label(Role::Button, "Remove from list")
        .collect();
    assert_eq!(removes.len(), 2, "the menu opened");
    removes.last().unwrap().click();
    h.run_plan();
    assert!(s.lock().unwrap().prefs.recent_projects.is_empty());
}

#[test]
fn a_picture_of_an_old_version_never_replaces_the_newer_one() {
    let dir = tempfile::tempdir().unwrap();
    let projects = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = projects.path().join("coasters.flatcraft");
    saved_project(&s, &path);
    s.lock().unwrap().prefs.recent_projects = vec![path.clone()];
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    // While the worker reads the picture, the project is saved again
    // with another picture.
    let mut h = harness_with(&dir, s.clone(), move |a| {
        a.with_inline_pictures(false)
            .with_thumbnailer(move |p, f, m| {
                let png = flatcraft::ui::home::render_project(p, f, m)?;
                if counted.fetch_add(1, Ordering::SeqCst) == 0 {
                    flatcraft_core::project::Archive::edit(f, |a| a.thumbnail = Some(tiny_png()))
                        .unwrap();
                }
                Ok(png)
            })
    });
    wait_for_pictures(&mut h);
    // The first picture showed an old version and was dropped; the next
    // frame read the new one.
    let start = std::time::Instant::now();
    while calls.load(Ordering::SeqCst) < 2 || app(&h).ui.home.busy() {
        assert!(
            start.elapsed() < common::WORKER_TIMEOUT,
            "the newer picture was not read within {:?}",
            common::WORKER_TIMEOUT
        );
        h.step();
        wait_for_pictures(&mut h);
    }
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let now = flatcraft_engine::thumbnails::project_version(&path).unwrap();
    assert_eq!(shown(&h, &path), Some((now, [2, 2])), "the newer picture");
}

#[test]
fn home_looks_at_recent_files_once_per_visit() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("coasters.flatcraft");
    saved_project(&s, &path);
    s.lock().unwrap().prefs.recent_projects = vec![path.clone(), dir.path().join("gone.flatcraft")];
    let mut h = harness_with(&dir, s.clone(), |a| a);
    let checks = app(&h).ui.home.file_checks;
    assert_eq!(checks, 2);
    for _ in 0..10 {
        h.step();
    }
    assert_eq!(
        app(&h).ui.home.file_checks,
        2,
        "no file looked at per frame"
    );
    // A new visit looks again.
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    wait_for_source_check(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Home;
    h.run_plan();
    assert_eq!(app(&h).ui.home.file_checks, 4);
    // So does the window getting focus.
    h.event(egui::Event::WindowFocused(true));
    h.run_plan();
    assert_eq!(app(&h).ui.home.file_checks, 6);
}

/// A 2 x 2 PNG, unlike any mat picture.
fn tiny_png() -> Vec<u8> {
    tiny_skia::Pixmap::new(2, 2).unwrap().encode_png().unwrap()
}

/// A broken picture in the project file is not shown: the project is drawn
/// as if it had none.
#[test]
fn a_broken_thumbnail_is_drawn_again() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("coasters.flatcraft");
    saved_project(&s, &path);
    flatcraft_core::project::Archive::edit(&path, |a| {
        a.thumbnail = Some(b"\x89PNG\r\n\x1a\n not a picture".to_vec());
    })
    .unwrap();
    let profiles = s.lock().unwrap().profiles.clone();
    let png = flatcraft::ui::home::render_project(
        &profiles,
        &path,
        flatcraft_device::DEFAULT_MAT_COLOR_LIGHT,
    )
    .unwrap();
    let p = tiny_skia::Pixmap::decode_png(&png).expect("a picture that decodes");
    assert_eq!(p.width().max(p.height()), 512);
}

#[test]
fn a_hints_check_that_ends_on_home_frees_the_worker() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let svg = dir.path().join("star.svg");
    std::fs::write(&svg, SQUARE_SVG).unwrap();
    let s = session(&dir);
    s.lock().unwrap().doc_mut().dirty = true;
    let picker = FakePicker::answering([svg.clone()]);
    let mut h = harness_with(&dir, s.clone(), |a| a.with_file_picker(picker));
    // The check waits for the gate, like a slow machine.
    let open = Arc::new(AtomicBool::new(false));
    let gate = open.clone();
    app_mut(&mut h)
        .ui
        .prepare
        .object_hints
        .set_checker(Arc::new(move |input, ids, stop| {
            while !gate.load(Ordering::SeqCst) {
                if stop() {
                    return None;
                }
                std::thread::yield_now();
            }
            flatcraft_engine::report::check_selection_until(input, ids, stop)
        }));
    h.get_by_role_and_label(Role::Button, "Import design...")
        .click();
    wait_for_long(&mut h);
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
    assert!(app(&h).ui.prepare.object_hints.busy(), "the check runs");
    // Home while it runs; it ends there.
    h.get_by_role_and_label(Role::Button, "Home").click();
    h.step();
    assert_eq!(app(&h).ui.workspace, Workspace::Home);
    open.store(true, Ordering::SeqCst);
    wait_until(&mut h, |a| a.ui.prepare.object_hints.busy());
    assert_eq!(app(&h).ui.workspace, Workspace::Home);
}

/// Home's band beside the workspace tile is not empty: it holds the
/// quickest ways in, with a card.
#[test]
fn home_uses_its_band() {
    use flatcraft::ui::switcher::{HOME_BAND_LINE, HOME_BAND_TITLE};
    let dir = tempfile::tempdir().unwrap();
    let h = common::harness(&dir, common::session(&dir), false);
    let title = h.get_by_label(HOME_BAND_TITLE).rect();
    h.get_by_label(HOME_BAND_LINE);
    let tile = h.get_by_label("Workspace").rect();
    // Beside the tile, in the band.
    assert!(title.left() > tile.right() && title.top() < tile.bottom());
    assert!(!HOME_BAND_LINE.contains('\u{2014}'));
}

/// A sample's card lies over that sample, never over its neighbours.
#[test]
fn sample_cards_do_not_cover_their_neighbours() {
    use egui_kittest::kittest::Queryable as _;
    use flatcraft::ui::home::SAMPLES;
    let dir = tempfile::tempdir().unwrap();
    let mut h = common::harness_sized(&dir, common::session(&dir), [1400.0, 1400.0], 8, |a| a);
    let rects: Vec<egui::Rect> = SAMPLES
        .iter()
        .map(|s| {
            h.get_by_role_and_label(egui::accesskit::Role::Button, s.title)
                .rect()
        })
        .collect();
    for (i, s) in SAMPLES.iter().enumerate() {
        h.get_by_role_and_label(egui::accesskit::Role::Button, s.title)
            .hover();
        h.run_plan();
        h.run_plan();
        let card = h.get_by_label(s.hint).rect();
        for (j, r) in rects.iter().enumerate() {
            if j != i {
                assert!(
                    !card.intersects(*r),
                    "{}'s card covers {}",
                    s.title,
                    SAMPLES[j].title
                );
            }
        }
    }
}

// ---------------------------------------------------------------- recovered

use flatcraft::ui::home::{
    DISCARD_BODY, DISCARD_RECOVERED_CARD, DISCARD_UNSAVED_BODY, KEEP_IT, KEEP_IT_CARD,
    OPEN_RECOVERED_CARD, RECOVERED, RECOVERED_CARD, THROW_IT_AWAY, THROW_IT_AWAY_CARD,
    THROW_IT_AWAY_UNSAVED_CARD, discard_question, recovered_gone, recovered_row_card,
    recovered_toast,
};
use flatcraft_engine::recovery;

/// A crash left a copy of "Rocket tags" behind in `dir`: the project was
/// saved to `<out>/Rocket tags.flatcraft`, changed, copied by a window
/// that is gone. Returns the project's path.
fn crashed(dir: &tempfile::TempDir, out: &Path) -> PathBuf {
    let path = out.join("Rocket tags.flatcraft");
    let gone = session(dir);
    {
        let mut st = gone.lock().unwrap();
        st.execute(
            "object.import_svg",
            json!({ "svg": SQUARE_SVG, "name": "square" }),
            Origin::User,
        )
        .unwrap();
        st.execute("project.save", json!({ "path": path }), Origin::User)
            .unwrap();
        st.execute(
            "object.import_svg",
            json!({ "svg": SQUARE_SVG, "name": "second" }),
            Origin::User,
        )
        .unwrap();
        let instance = recovery::claim(dir.path(), 1).unwrap();
        for p in recovery::copies(&st, &Default::default(), NOW - 12 * 60) {
            p.write(instance.dir()).unwrap();
        }
        // Dropped without removing: as a crash leaves it.
    }
    path
}

/// A window on Home with its own recovery folder.
fn recovering(dir: &tempfile::TempDir, s: &flatcraft_mcp::SharedSession) -> common::AppHarness {
    let instance = recovery::claim(dir.path(), 2).unwrap();
    harness_with(dir, s.clone(), |a| {
        a.with_wall_clock(fixed_clock)
            .with_recovery(Arc::new(instance))
            .with_inline_autosave()
    })
}

fn hover(h: &mut common::AppHarness, at: egui::Pos2) {
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    h.hover_at(at);
    for _ in 0..6 {
        h.run_plan();
    }
}

fn shows(h: &common::AppHarness, text: &str) -> bool {
    h.query_by_label(text).is_some()
}

#[test]
fn recovered_copies_show_above_recent_with_open_and_discard() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    crashed(&dir, out.path());
    let s = session(&dir);
    let mut h = recovering(&dir, &s);
    let heading = h.get_by_label(&RECOVERED.to_uppercase()).rect();
    let recent = h.get_by_label("RECENT").rect();
    assert!(heading.bottom() < recent.top(), "above Recent");
    let row = h.get_by_label("Rocket tags").rect();
    assert!(row.top() > heading.bottom() && row.bottom() < recent.top());
    assert!(
        texts(&h).contains(&"Recovered 12 minutes ago".to_string()),
        "{:?}",
        texts(&h)
    );
    let open = h.get_by_role_and_label(Role::Button, "Open").rect();
    let discard = h.get_by_role_and_label(Role::Button, "Discard").rect();
    assert!(row.contains_rect(open) && row.contains_rect(discard));
    assert!(open.right() < discard.left(), "Open, then Discard");
    for (at, card) in [
        (heading.center(), RECOVERED_CARD),
        (open.center(), OPEN_RECOVERED_CARD),
        (discard.center(), DISCARD_RECOVERED_CARD),
    ] {
        assert!(!shows(&h, card), "{card}");
        hover(&mut h, at);
        assert!(shows(&h, card), "no card: {card}");
    }
}

#[test]
fn open_recovered_opens_a_dirty_tab_and_the_row_goes() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let path = crashed(&dir, out.path());
    let s = session(&dir);
    let mut h = recovering(&dir, &s);
    h.get_by_role_and_label(Role::Button, "Open").click();
    wait_for_source_check(&mut h);
    {
        let st = s.lock().unwrap();
        assert!(st.doc().dirty);
        assert_eq!(st.doc().path.as_deref(), Some(path.as_path()));
        assert_eq!(st.doc().document.objects.len(), 2);
    }
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
    let dirty_tab = flatcraft::ui::app_bar::tab_label("Rocket tags", true);
    assert!(shows(&h, &dirty_tab), "the tab shows the dirty dot");
    assert!(
        app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text == recovered_toast("Rocket tags"))
    );
    app_mut(&mut h).ui.workspace = Workspace::Home;
    h.run_plan();
    assert!(app(&h).ui.home.recovered.is_empty());
    assert!(!shows(&h, &RECOVERED.to_uppercase()), "the section is gone");
    assert!(!shows(&h, "Rocket tags"));
}

#[test]
fn a_copy_whose_original_changed_opens_without_its_path() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let path = crashed(&dir, out.path());
    // The original was saved again after the crash.
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(3600))
        .unwrap();
    let s = session(&dir);
    let mut h = recovering(&dir, &s);
    h.get_by_role_and_label(Role::Button, "Open").click();
    wait_for_source_check(&mut h);
    let id = {
        let st = s.lock().unwrap();
        assert!(st.doc().dirty);
        assert_eq!(st.doc().path, None, "never written over");
        st.doc().id()
    };
    let name = app(&h).doc_name(id);
    assert_eq!(name, "Rocket tags (recovered)");
    let dirty_tab = flatcraft::ui::app_bar::tab_label(&name, true);
    assert!(shows(&h, &dirty_tab));
    assert_eq!(
        app(&h).save_as_suggestion(id).0,
        "Rocket tags (recovered).flatcraft"
    );
}

#[test]
fn a_copy_another_window_took_says_so_and_goes() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    crashed(&dir, out.path());
    let s = session(&dir);
    let mut h = recovering(&dir, &s);
    // Another window threw it away meanwhile.
    recovery::discard(&app(&h).ui.home.recovered[0]).unwrap();
    h.get_by_role_and_label(Role::Button, "Open").click();
    wait_for_long(&mut h);
    let toast = app(&h).ui.toasts.last().unwrap();
    assert_eq!(toast.text, recovered_gone("Rocket tags"));
    assert_eq!(toast.kind, flatcraft::ui::toasts::ToastKind::Info);
    assert!(app(&h).ui.home.recovered.is_empty());
    assert!(!s.lock().unwrap().doc().dirty, "nothing opened");
}

#[test]
fn discard_asks_first() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let path = crashed(&dir, out.path());
    let s = session(&dir);
    let mut h = recovering(&dir, &s);
    let archive = app(&h).ui.home.recovered[0].archive();
    let question = discard_question("Rocket tags");
    assert_eq!(question, "Throw away the recovered 'Rocket tags'?");

    h.get_by_role_and_label(Role::Button, "Discard").click();
    h.run_plan();
    assert!(shows(&h, &question));
    h.get_by_role_and_label(Role::Button, KEEP_IT).click();
    h.run_plan();
    assert!(!shows(&h, &question));
    assert!(archive.is_file(), "kept");
    assert!(shows(&h, "Rocket tags"), "the row stays");

    h.get_by_role_and_label(Role::Button, "Discard").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, THROW_IT_AWAY).click();
    h.run_plan();
    assert!(!shows(&h, &question));
    assert!(!archive.exists(), "thrown away");
    assert!(app(&h).ui.home.recovered.is_empty());
    assert!(!shows(&h, &RECOVERED.to_uppercase()));
    assert!(path.is_file(), "the saved project file stays");
}

#[test]
fn no_recovered_section_without_copies() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let h = recovering(&dir, &s);
    assert!(!shows(&h, &RECOVERED.to_uppercase()));
    assert!(shows(&h, "RECENT"));
}

#[test]
fn a_recovered_copy_without_a_path_keeps_its_name_in_later_copies() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let path = crashed(&dir, out.path());
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(3600))
        .unwrap();
    let s = session(&dir);
    let instance = recovery::claim(dir.path(), 2).unwrap();
    let folder = instance.dir().to_path_buf();
    let clock = Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
    let c = clock.clone();
    let mut h = harness_with(&dir, s.clone(), |a| {
        a.with_wall_clock(fixed_clock)
            .with_clock(move || *c.lock().unwrap())
            .with_recovery(Arc::new(instance))
            .with_inline_autosave()
    });
    h.get_by_role_and_label(Role::Button, "Open").click();
    wait_for_source_check(&mut h);
    let id = s.lock().unwrap().doc().id();
    *clock.lock().unwrap() += Duration::from_secs(31);
    h.run_plan();
    let entry: recovery::Entry =
        serde_json::from_slice(&std::fs::read(folder.join(format!("{id}.json"))).unwrap()).unwrap();
    assert_eq!(entry.saved_unix_s, NOW, "written again by autosave");
    assert_eq!(entry.name, "Rocket tags");
    assert_eq!(entry.original, None);
}

#[test]
fn the_row_and_the_discard_buttons_have_cards() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    crashed(&dir, out.path());
    let s = session(&dir);
    let mut h = recovering(&dir, &s);
    let entry = app(&h).ui.home.recovered[0].entry.clone();
    let row_card = recovered_row_card(&entry);
    assert!(row_card.contains("Rocket tags.flatcraft"), "{row_card}");
    let row = h.get_by_label("Rocket tags").rect();
    hover(&mut h, row.left_center() + egui::vec2(80.0, 0.0));
    assert!(shows(&h, &row_card), "no row card");

    h.get_by_role_and_label(Role::Button, "Discard").click();
    h.run_plan();
    assert!(shows(&h, DISCARD_BODY));
    for (button, card) in [(KEEP_IT, KEEP_IT_CARD), (THROW_IT_AWAY, THROW_IT_AWAY_CARD)] {
        let at = h
            .get_all_by_role_and_label(Role::Button, button)
            .last()
            .unwrap()
            .rect()
            .center();
        hover(&mut h, at);
        assert!(shows(&h, card), "no card on {button}");
    }
}

#[test]
fn a_copy_without_a_project_file_never_mentions_one() {
    let dir = tempfile::tempdir().unwrap();
    {
        let gone = session(&dir);
        common::import_square(&gone);
        let instance = recovery::claim(dir.path(), 1).unwrap();
        let st = gone.lock().unwrap();
        for p in recovery::copies(&st, &Default::default(), NOW - 60) {
            p.write(instance.dir()).unwrap();
        }
    }
    let s = session(&dir);
    let mut h = recovering(&dir, &s);
    let entry = app(&h).ui.home.recovered[0].entry.clone();
    assert_eq!(entry.original, None);
    assert!(!recovered_row_card(&entry).contains("project file:"));
    assert!(!recovered_row_card(&entry).contains("never saved"));
    let name = entry.name.clone();
    h.get_by_role_and_label(Role::Button, "Discard").click();
    h.run_plan();
    assert!(shows(&h, &discard_question(&name)));
    assert!(shows(&h, DISCARD_UNSAVED_BODY));
    assert!(!shows(&h, DISCARD_BODY));
    let at = h
        .get_all_by_role_and_label(Role::Button, THROW_IT_AWAY)
        .last()
        .unwrap()
        .rect()
        .center();
    hover(&mut h, at);
    assert!(shows(&h, THROW_IT_AWAY_UNSAVED_CARD));
    assert!(!shows(&h, THROW_IT_AWAY_CARD));
}

#[test]
fn a_focus_while_a_copy_opens_does_not_bring_its_row_back() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    crashed(&dir, out.path());
    let s = session(&dir);
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let wait = std::sync::Mutex::new(wait);
    let instance = recovery::claim(dir.path(), 2).unwrap();
    let mut h = harness_with(&dir, s.clone(), |a| {
        let mut a = a
            .with_wall_clock(fixed_clock)
            .with_recovery(Arc::new(instance))
            .with_inline_autosave();
        // The open waits until the test lets it go.
        a.long.set_runner(move |session, work| {
            let _ = wait.lock().unwrap().recv();
            flatcraft::ui::long::run(session, work)
        });
        a
    });
    h.get_by_role_and_label(Role::Button, "Open").click();
    h.step();
    h.step();
    assert!(app(&h).long.busy(), "the open still runs");
    assert!(app(&h).ui.home.recovered.is_empty(), "the row went");
    h.event(egui::Event::WindowFocused(true));
    h.step();
    assert!(app(&h).ui.home.recovered.is_empty(), "and stays away");
    go.send(()).unwrap();
    wait_for_long(&mut h);
    assert!(s.lock().unwrap().doc().dirty, "it opened");
    assert!(
        !app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text == recovered_gone("Rocket tags"))
    );
}

// ---------------------------------------------------------------- make it again (Part 10 Task 10)

use egui_kittest::kittest::NodeT as _;
use flatcraft::ui::journal as jn;
use flatcraft::ui::recipes;
use flatcraft_engine::cutlog::{self, CutEntry, CutLog};

/// A done cut of adhesive vinyl at speed 5, force 14 and one pass, as
/// 0.1.0 wrote it (one step, no step list).
const CUT: &str = r#"{"kind":"cut","id":"c-0001","date":"2026-12-10T10:00:00Z","document":"Fox","plotter_id":"file-output-gpgl-cameo2","plotter":"File Output (GPGL, Cameo 2)","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","mat_id":"cameo-12x12","mat":"Cameo 12 x 12 in","speed":5,"force":14,"passes":1,"strategy":"quality","keep_mode":"pieces","size":{"bytes":1200,"toolpaths":3,"cut_mm":400.0,"travel_mm":120.0},"target":{"kind":"file","files":["/tmp/out/Fox.gpgl"]},"machine_id":"m-0123456789abcdef","machine":"File Output","end":{"state":"done"}}"#;

/// The job `id` of `document`, sent at `date` from the file `path`.
fn cut(id: &str, document: &str, date: &str, path: Option<&Path>) -> CutEntry {
    let mut e: CutEntry = serde_json::from_str(CUT).unwrap();
    e.id = id.into();
    e.document = document.into();
    e.date = date.into();
    e.path = path.map(Path::to_path_buf);
    e
}

/// Appends `line` to the file `file`.
fn append_line(file: &Path, line: &serde_json::Value) {
    use std::io::Write as _;
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
        .unwrap();
    writeln!(f, "{line}").unwrap();
}

/// Logs `e` and keeps it as the recipe `name`.
fn pinned(dir: &tempfile::TempDir, e: &CutEntry, name: &str) {
    cutlog::append(dir.path(), e).unwrap();
    append_line(
        &cutlog::path(dir.path()),
        &json!({ "kind": "recipe", "id": e.id, "name": name }),
    );
}

/// Saves a one-step project of adhesive vinyl at speed 5 and force 18 at
/// `path`, outside the window, and closes it.
fn fox_project(s: &flatcraft_mcp::SharedSession, path: &Path) {
    let mut st = s.lock().unwrap();
    let mut run = |cmd: &str, params: serde_json::Value| {
        st.execute(cmd, params, Origin::User).unwrap();
    };
    run(
        "object.import_svg",
        json!({ "svg": SQUARE_SVG, "name": "square" }),
    );
    run(
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    run(
        "steps.apply",
        json!({ "steps": [{ "id": 1, "speed": 5, "force": 18, "passes": 1 }] }),
    );
    run("project.save", json!({ "path": path }));
    drop(run);
    let id = st.doc().id();
    st.execute("document.new", json!({}), Origin::User).unwrap();
    st.execute("document.close", json!({ "doc_id": id }), Origin::User)
        .unwrap();
}

/// A window on Home that waited for its recipes.
fn home_window(dir: &tempfile::TempDir, s: &flatcraft_mcp::SharedSession) -> common::AppHarness {
    let mut h = harness_with(dir, s.clone(), |a| a.with_wall_clock(fixed_clock));
    wait_until(&mut h, |a| a.ui.recipes.loading());
    h.run_plan();
    h
}

fn step_force(s: &flatcraft_mcp::SharedSession) -> Option<u8> {
    s.lock().unwrap().doc().document.job.steps[0].force
}

fn heading_shown(h: &common::AppHarness) -> bool {
    h.query_all_by_label(&recipes::HEADING.to_uppercase())
        .next()
        .is_some()
}

fn make_again_buttons(h: &common::AppHarness) -> Vec<egui::Rect> {
    let mut v: Vec<egui::Rect> = h
        .query_all_by_role_and_label(Role::Button, recipes::MAKE_AGAIN)
        .map(|n| n.rect())
        .collect();
    v.sort_by(|a, b| a.top().total_cmp(&b.top()));
    v
}

/// Hovers the node labelled `label` and returns whether a card that holds
/// `card` shows.
fn card_shows(h: &mut common::AppHarness, role: Role, label: &str, card: &str) -> bool {
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    h.get_by_role_and_label(role, label).hover();
    h.run_plan();
    h.run_plan();
    let shows = h.query_all_by_label_contains(card).next().is_some();
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    shows
}

#[test]
fn the_make_it_again_texts_are_as_written() {
    assert_eq!(recipes::HEADING, "Make it again");
    assert_eq!(
        recipes::HEADING_CARD,
        "Your recipes: jobs you kept in the journal to cut again. One click opens the file and puts the job's settings back."
    );
    assert_eq!(recipes::MAKE_AGAIN, "Make it again");
    assert_eq!(
        recipes::MAKE_AGAIN_CARD,
        "Opens the file of this job and puts its material and passes back on it, and speed and force where FlatCraft sent them, as one change you can undo. Check the mat, then send."
    );
    assert_eq!(
        recipes::made_again("Fox"),
        "Ready to make Fox again. Check the mat, then send."
    );
    assert_eq!(recipes::all_recipes(7), "All recipes (7)");
    assert_eq!(
        recipes::ALL_RECIPES_CARD,
        "Goes to the Journal and shows only your recipes."
    );
    assert_eq!(recipes::SHOWN_RECIPES, 4);
    for text in [
        recipes::HEADING,
        recipes::HEADING_CARD,
        recipes::MAKE_AGAIN_CARD,
        recipes::ALL_RECIPES_CARD,
        &recipes::made_again("Fox"),
    ] {
        assert!(!text.contains('\u{2014}'), "{text}");
    }
}

#[test]
fn home_has_no_recipe_section_without_recipes() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let h = home_window(&dir, &s);
    assert!(!heading_shown(&h));
    // Jobs that are no recipes do not bring it either.
    let dir = tempfile::tempdir().unwrap();
    cutlog::append(dir.path(), &cut("c-1", "Fox", "2026-12-10T10:00:00Z", None)).unwrap();
    let s = session(&dir);
    let h = home_window(&dir, &s);
    assert!(!heading_shown(&h));
    assert!(make_again_buttons(&h).is_empty());
}

#[test]
fn home_lists_recipes_newest_first() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let fox = dir.path().join("Fox.flatcraft");
    let owl = dir.path().join("Owl.flatcraft");
    fox_project(&s, &fox);
    fox_project(&s, &owl);
    pinned(
        &dir,
        &cut("f", "Fox", "2026-12-10T10:00:00Z", Some(&fox)),
        "Fox stickers",
    );
    pinned(
        &dir,
        &cut("o", "Owl", "2026-12-12T10:00:00Z", Some(&owl)),
        "Owl cards",
    );
    let mut h = home_window(&dir, &s);
    assert!(heading_shown(&h));
    assert!(card_shows(
        &mut h,
        Role::Label,
        &recipes::HEADING.to_uppercase(),
        recipes::HEADING_CARD
    ));
    let owl_at = h.get_by_label("Owl cards").rect();
    let fox_at = h.get_by_label("Fox stickers").rect();
    assert!(owl_at.top() < fox_at.top(), "newest first");
    assert_eq!(make_again_buttons(&h).len(), 2);
    let tz = jiff::tz::TimeZone::system();
    let t = texts(&h);
    let line = recipes::row_line_in(&cut("o", "Owl", "2026-12-12T10:00:00Z", None), &tz);
    assert!(line.starts_with("Owl - "), "{line}");
    assert!(t.contains(&line), "{t:?}");
    // Between New and Recent.
    let heading = h.get_by_label(&recipes::HEADING.to_uppercase()).rect();
    let new = h.get_by_role_and_label(Role::Button, "New project").rect();
    let recent = h.get_by_label("RECENT").rect();
    assert!(new.bottom() <= heading.top() && heading.bottom() <= recent.top());
}

#[test]
fn home_lists_an_archived_recipe() {
    let dir = tempfile::tempdir().unwrap();
    let e = cut("old", "Old fox", "2026-03-10T10:00:00Z", None);
    let archive = cutlog::archive_path(dir.path(), 2026);
    let mut line = serde_json::to_value(&e).unwrap();
    line["kind"] = "cut".into();
    append_line(&archive, &line);
    append_line(
        &archive,
        &json!({ "kind": "recipe", "id": "old", "name": "Spring fox" }),
    );
    // The log holds another job, no recipe.
    cutlog::append(dir.path(), &cut("c-1", "Owl", "2026-12-10T10:00:00Z", None)).unwrap();
    let s = session(&dir);
    let h = home_window(&dir, &s);
    assert!(heading_shown(&h));
    h.get_by_label("Spring fox");
    assert!(h.query_by_label("Owl").is_none());
}

#[test]
fn make_it_again_opens_the_file_and_applies_the_settings() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("Fox.flatcraft");
    fox_project(&s, &path);
    pinned(
        &dir,
        &cut("f", "Fox", "2026-12-10T10:00:00Z", Some(&path)),
        "Fox",
    );
    let mut h = home_window(&dir, &s);
    assert!(card_shows(
        &mut h,
        Role::Button,
        recipes::MAKE_AGAIN,
        recipes::MAKE_AGAIN_CARD
    ));
    h.get_by_role_and_label(Role::Button, recipes::MAKE_AGAIN)
        .click();
    wait_for_long(&mut h);
    wait_for_source_check(&mut h);
    assert_eq!(
        s.lock().unwrap().doc().path.as_deref(),
        Some(path.as_path()),
        "the project is the active tab"
    );
    assert_ne!(app(&h).ui.workspace, Workspace::Home);
    assert_eq!(step_force(&s), Some(14));
    let toast = app(&h).ui.toasts.last().cloned().expect("a toast");
    assert_eq!(
        toast.text,
        "Ready to make Fox again. Check the mat, then send."
    );
    assert_eq!(toast.kind, flatcraft::ui::toasts::ToastKind::Info);
    s.lock()
        .unwrap()
        .execute("edit.undo", json!({}), Origin::User)
        .unwrap();
    assert_eq!(step_force(&s), Some(18), "one undo step");
}

#[test]
fn make_it_again_on_an_open_file_applies_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("Fox.flatcraft");
    fox_project(&s, &path);
    pinned(
        &dir,
        &cut("f", "Fox", "2026-12-10T10:00:00Z", Some(&path)),
        "Fox",
    );
    let mut h = home_window(&dir, &s);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::Open(path.clone())]);
    wait_for_long(&mut h);
    let opened = s.lock().unwrap().doc().id();
    // Another document is active, and Home shows.
    s.lock()
        .unwrap()
        .execute("document.new", json!({}), Origin::User)
        .unwrap();
    app_mut(&mut h).ui.workspace = Workspace::Home;
    h.run_plan();
    let docs = s.lock().unwrap().docs.len();
    h.get_by_role_and_label(Role::Button, recipes::MAKE_AGAIN)
        .click();
    wait_for_long(&mut h);
    wait_for_source_check(&mut h);
    assert_eq!(s.lock().unwrap().docs.len(), docs, "no second copy");
    assert_eq!(s.lock().unwrap().doc().id(), opened, "its tab is active");
    assert_ne!(app(&h).ui.workspace, Workspace::Home);
    assert_eq!(step_force(&s), Some(14));
    assert_eq!(
        app(&h).ui.toasts.last().unwrap().text,
        recipes::made_again("Fox")
    );
    s.lock()
        .unwrap()
        .execute("edit.undo", json!({}), Origin::User)
        .unwrap();
    assert_eq!(step_force(&s), Some(18), "one undo step");
}

#[test]
fn make_it_again_names_unsaved_changes() {
    for unsaved in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let path = dir.path().join("Fox.flatcraft");
        fox_project(&s, &path);
        let mut e = cut("f", "Fox", "2026-12-10T10:00:00Z", Some(&path));
        e.unsaved_changes = unsaved;
        pinned(&dir, &e, "Fox");
        let mut h = home_window(&dir, &s);
        h.get_by_role_and_label(Role::Button, recipes::MAKE_AGAIN)
            .click();
        wait_for_long(&mut h);
        let toast = app(&h).ui.toasts.last().cloned().unwrap();
        assert_eq!(toast.text, recipes::made_again("Fox"));
        let detail = toast.detail.unwrap_or_default();
        assert_eq!(
            detail.contains("Sent with unsaved changes: the file may differ."),
            unsaved,
            "{detail}"
        );
        assert_eq!(detail.contains(jn::UNSAVED_CHANGES), unsaved, "{detail}");
    }
}

/// An open tab needs no file: one rule on Home, in Jobs and in the
/// Journal.
#[test]
fn make_it_again_needs_no_file_while_its_tab_is_open() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("Fox.flatcraft");
    fox_project(&s, &path);
    let e = cut("f", "Fox", "2026-12-10T10:00:00Z", Some(&path));
    pinned(&dir, &e, "Fox");
    let open = json!({ "path": path });
    let mut g = s.lock().unwrap();
    g.execute("project.open", open, Origin::User).unwrap();
    drop(g);
    std::fs::remove_file(&path).unwrap();
    let mut h = home_window(&dir, &s);
    app_mut(&mut h).ui.workspace = Workspace::Home;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, recipes::MAKE_AGAIN)
        .click();
    h.run_plan();
    assert_eq!(step_force(&s), Some(14));
}

#[test]
fn a_gone_file_offers_only_the_settings() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let gone = dir.path().join("Gone.flatcraft");
    pinned(
        &dir,
        &cut("g", "Gone", "2026-12-10T10:00:00Z", Some(&gone)),
        "Gone fox",
    );
    let mut h = home_window(&dir, &s);
    assert!(heading_shown(&h));
    h.get_by_label("Gone fox");
    assert!(texts(&h).contains(&jn::GONE.to_string()), "{:?}", texts(&h));
    assert!(make_again_buttons(&h).is_empty());
    let use_ = h.get_by_role_and_label(Role::Button, jn::USE);
    assert!(use_.accesskit_node().is_disabled());
    assert!(card_shows(
        &mut h,
        Role::Button,
        jn::USE,
        recipes::NO_FILE_WHY
    ));
    assert_eq!(
        recipes::NO_FILE_WHY,
        "There is no file to open. Open a design first, then pick this recipe in the Journal and press Use on the open design."
    );
}

#[test]
fn the_home_never_reads_the_journal_on_the_ui_thread() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let threads = Arc::new(std::sync::Mutex::new(Vec::new()));
    let t2 = threads.clone();
    let mut e = cut("f", "Fox", "2026-12-10T10:00:00Z", None);
    e.recipe = Some("Fox stickers".into());
    let reader = Arc::new(move |_: &Path| {
        t2.lock().unwrap().push(std::thread::current().id());
        CutLog {
            entries: vec![e.clone()],
            ..CutLog::default()
        }
    });
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_wall_clock(fixed_clock));
    let r = std::mem::take(&mut app_mut(&mut h).ui.recipes);
    app_mut(&mut h).ui.recipes = r.with_reader(reader);
    // A new cut log: read again, with the reader of the test.
    cutlog::append(dir.path(), &cut("c-1", "Owl", "2026-12-11T10:00:00Z", None)).unwrap();
    wait_until(&mut h, |a| a.ui.recipes.loading());
    h.run_plan();
    h.get_by_label("Fox stickers");
    let seen = threads.lock().unwrap().clone();
    assert!(!seen.is_empty());
    assert!(
        seen.iter().all(|t| *t != std::thread::current().id()),
        "{seen:?}"
    );
}

#[test]
fn more_recipes_than_shown_link_to_the_journal() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    for i in 0..6 {
        pinned(
            &dir,
            &cut(
                &format!("c-{i}"),
                "Fox",
                &format!("2026-12-1{i}T10:00:00Z"),
                None,
            ),
            &format!("Fox {i}"),
        );
    }
    let mut h = home_window(&dir, &s);
    assert_eq!(app(&h).ui.recipes.list().len(), 6);
    // The newest four.
    for i in 2..6 {
        h.get_by_label(&format!("Fox {i}"));
    }
    assert!(h.query_by_label("Fox 1").is_none());
    let all = recipes::all_recipes(6);
    assert!(card_shows(
        &mut h,
        Role::Button,
        &all,
        recipes::ALL_RECIPES_CARD
    ));
    h.get_by_role_and_label(Role::Button, &all).click();
    h.step();
    h.step();
    assert_eq!(app(&h).ui.workspace, Workspace::Journal);
    wait_until(&mut h, |a| a.ui.journal.loading());
    h.run_plan();
    assert_eq!(app(&h).ui.journal.rows().len(), 6);
    let toggle = h
        .query_all_by_role_and_label(Role::Button, jn::RECIPES)
        .next()
        .expect("the Recipes toggle");
    assert_eq!(
        toggle.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    );
}

/// "All recipes (6)" lists the six it names, whatever the person left in
/// the Journal: every filter goes back, the order stays.
#[test]
fn all_recipes_shows_all_of_them() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    for i in 0..6 {
        let at = format!("2026-12-1{i}T10:00:00Z");
        let e = cut(&format!("c-{i}"), &format!("Doc {i}"), &at, None);
        pinned(&dir, &e, &format!("Fox {i}"));
    }
    let mut h = home_window(&dir, &s);
    let go = |h: &mut common::AppHarness, to: Workspace| {
        app_mut(h).ui.workspace = to;
        h.step();
        wait_until(h, |a| a.ui.journal.loading());
        h.run_plan();
    };
    let press = |h: &mut common::AppHarness, role: Role, name: &str| {
        h.get_by_role_and_label(role, name).click();
        h.run_plan();
    };
    go(&mut h, Workspace::Journal);
    press(&mut h, Role::Button, jn::COL_DOCUMENT);
    press(&mut h, Role::Button, jn::COL_DOCUMENT);
    let order: Vec<String> = app(&h).ui.journal.rows().to_vec();
    assert_eq!(order.first().map(String::as_str), Some("c-5"));
    press(&mut h, Role::ComboBox, jn::FILTER_MACHINE);
    // The combo's list: its item is a button, the cells are labels.
    press(&mut h, Role::Button, "File Output");
    press(&mut h, Role::Button, jn::REMOVED);
    press(&mut h, Role::TextInput, jn::SEARCH_NAME);
    h.get_by_role_and_label(Role::TextInput, jn::SEARCH_NAME)
        .type_text("zzz");
    h.run_plan();
    assert!(app(&h).ui.journal.rows().is_empty());
    go(&mut h, Workspace::Home);
    press(&mut h, Role::Button, &recipes::all_recipes(6));
    wait_until(&mut h, |a| a.ui.journal.loading());
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Journal);
    assert_eq!(app(&h).ui.journal.rows(), order, "all six, the order stays");
    let on = |h: &common::AppHarness, name: &str| {
        let n = h.get_by_role_and_label(Role::Button, name);
        n.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
    };
    assert!(on(&h, jn::RECIPES) && !on(&h, jn::REMOVED));
}

#[test]
fn the_recipe_controls_have_cards_and_take_tab() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("Fox.flatcraft");
    fox_project(&s, &path);
    for i in 0..5 {
        pinned(
            &dir,
            &cut(
                &format!("c-{i}"),
                "Fox",
                &format!("2026-12-1{i}T10:00:00Z"),
                Some(&path),
            ),
            &format!("Fox {i}"),
        );
    }
    let mut h = home_window(&dir, &s);
    // The row's card names the job.
    assert!(card_shows(
        &mut h,
        Role::Label,
        "Fox 4",
        &jn::recipe_of("Fox")
    ));
    let all = recipes::all_recipes(5);
    let buttons = make_again_buttons(&h);
    assert_eq!(buttons.len(), 4);
    let key = |r: egui::Rect| (r.top().round() as i32, r.left().round() as i32);
    let mut reached = std::collections::BTreeSet::new();
    let mut link = false;
    for _ in 0..40 {
        h.key_press(egui::Key::Tab);
        h.run_plan();
        reached.extend(
            h.query_all_by_role_and_label(Role::Button, recipes::MAKE_AGAIN)
                .filter(|n| n.accesskit_node().is_focused())
                .map(|n| key(n.rect())),
        );
        link |= h
            .get_by_role_and_label(Role::Button, &all)
            .accesskit_node()
            .is_focused();
    }
    let all_four: std::collections::BTreeSet<_> = buttons.into_iter().map(key).collect();
    assert_eq!(reached, all_four, "Tab reaches each Make it again");
    assert!(link, "Tab reaches the link");
}

/// A recipe of two steps on a file of one: the file opens and stays open,
/// and a warning says why nothing was put on it.
#[test]
fn make_it_again_says_why_the_settings_do_not_fit() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("Fox.flatcraft");
    fox_project(&s, &path);
    let mut e = cut("f", "Fox", "2026-12-10T10:00:00Z", Some(&path));
    let step = cutlog::LoggedStep {
        name: "Step 1".into(),
        tool: flatcraft_core::document::Tool::Blade,
        material_id: e.material_id.clone(),
        material: e.material.clone(),
        speed: 5,
        force: 14,
        passes: 1,
        state: flatcraft_engine::jobs::StepState::Done,
        blade: None,
        blade_depth: None,
        cut_intent: None,
        ladder: None,
        step_id: Some(1),
        material_type: e.material_id.clone(),
        bounds: None,
        material_colour: None,
        cut_mm: None,
        blade_cut_m: None,
        blade_name: None,
    };
    e.steps = vec![step.clone(), step];
    pinned(&dir, &e, "Fox");
    let mut h = home_window(&dir, &s);
    h.get_by_role_and_label(Role::Button, recipes::MAKE_AGAIN)
        .click();
    wait_for_long(&mut h);
    assert_eq!(
        s.lock().unwrap().doc().path.as_deref(),
        Some(path.as_path()),
        "the file stays open"
    );
    assert_eq!(step_force(&s), Some(18), "nothing put on it");
    let toast = app(&h).ui.toasts.last().cloned().unwrap();
    assert_eq!(toast.kind, flatcraft::ui::toasts::ToastKind::Warning);
    assert!(
        toast
            .text
            .starts_with("This job had 2 steps and the open document has 1"),
        "{}",
        toast.text
    );
}

/// A file that does not open: the usual open error, nothing else.
#[test]
fn make_it_again_of_a_file_that_does_not_open_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("Broken.flatcraft");
    std::fs::write(&path, b"not a project").unwrap();
    pinned(
        &dir,
        &cut("b", "Broken", "2026-12-10T10:00:00Z", Some(&path)),
        "Broken",
    );
    let mut h = home_window(&dir, &s);
    h.get_by_role_and_label(Role::Button, recipes::MAKE_AGAIN)
        .click();
    wait_for_long(&mut h);
    let toasts: Vec<_> = app(&h)
        .ui
        .toasts
        .iter()
        .map(|t| (t.kind, t.text.clone()))
        .collect();
    assert_eq!(toasts.len(), 1, "{toasts:?}");
    assert_eq!(toasts[0].0, flatcraft::ui::toasts::ToastKind::Error);
    assert_eq!(app(&h).ui.workspace, Workspace::Home);
}

/// Something left out and unsaved changes: the unsaved line comes on its
/// own line after "Left out: ..." (review 2026-12-18).
#[test]
fn make_it_again_names_unsaved_changes_after_what_was_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("Fox.flatcraft");
    fox_project(&s, &path);
    let mut e = cut("f", "Fox", "2026-12-10T10:00:00Z", Some(&path));
    // Above the Cameo's force range: left out, the rest still goes on.
    e.force = 40;
    e.speed = 3;
    e.unsaved_changes = true;
    pinned(&dir, &e, "Fox");
    let mut h = home_window(&dir, &s);
    h.get_by_role_and_label(Role::Button, recipes::MAKE_AGAIN)
        .click();
    wait_for_long(&mut h);
    let toast = app(&h).ui.toasts.last().cloned().unwrap();
    assert_eq!(toast.text, recipes::made_again("Fox"));
    let detail = toast.detail.unwrap();
    let lines: Vec<&str> = detail.lines().collect();
    assert_eq!(lines.len(), 2, "{detail}");
    assert!(lines[0].starts_with("Left out: force 40"), "{detail}");
    assert_eq!(lines[1], jn::UNSAVED_CHANGES);
    assert_eq!(
        s.lock().unwrap().doc().document.job.steps[0].speed,
        Some(3),
        "the speed went on"
    );
}

/// From a tab already open in Cut, Make it again lands in Prepare, as an
/// open does.
#[test]
fn make_it_again_on_an_open_file_lands_in_prepare() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("Fox.flatcraft");
    fox_project(&s, &path);
    let e = cut("f", "Fox", "2026-12-10T10:00:00Z", Some(&path));
    pinned(&dir, &e, "Fox");
    let mut h = home_window(&dir, &s);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::Open(path.clone())]);
    wait_for_long(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    let mut stored = e.clone();
    stored.recipe = Some("Fox".into());
    app_mut(&mut h).apply(
        &ctx,
        vec![flatcraft::ui::Action::MakeAgain(Box::new(stored))],
    );
    wait_for_long(&mut h);
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
    assert_eq!(step_force(&s), Some(14));
}

/// The reply of the open names no document, or another one than the
/// active tab: nothing goes on whatever tab is active, a warning says so.
#[test]
fn make_it_again_applies_only_to_the_document_that_opened() {
    for index in [99_u64, 0] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let path = dir.path().join("Fox.flatcraft");
        fox_project(&s, &path);
        pinned(
            &dir,
            &cut("f", "Fox", "2026-12-10T10:00:00Z", Some(&path)),
            "Fox",
        );
        // Two documents, the second active, each with force 18 on step 1.
        {
            let mut st = s.lock().unwrap();
            for doc in 0..2 {
                if doc == 1 {
                    st.execute("document.new", json!({}), Origin::User).unwrap();
                }
                for (cmd, params) in [
                    (
                        "object.import_svg",
                        json!({ "svg": SQUARE_SVG, "name": "square" }),
                    ),
                    (
                        "job.set_material",
                        json!({ "id": "adhesive-vinyl-permanent" }),
                    ),
                    (
                        "steps.apply",
                        json!({ "steps": [{ "id": 1, "speed": 5, "force": 18, "passes": 1 }] }),
                    ),
                ] {
                    st.execute(cmd, params, Origin::User).unwrap();
                }
            }
            assert_eq!((st.docs.len(), st.active), (2, 1), "{index}");
        }
        let mut h = home_window(&dir, &s);
        // The open runs, but its reply names `index`, not the active tab.
        let p = path.clone();
        app_mut(&mut h).long.set_runner(move |_, _| {
            Ok(json!({ "index": index, "objects": 1, "warnings": [], "path": p }))
        });
        h.get_by_role_and_label(Role::Button, recipes::MAKE_AGAIN)
            .click();
        wait_for_long(&mut h);
        let forces: Vec<Option<u8>> = s
            .lock()
            .unwrap()
            .docs
            .iter()
            .map(|d| d.document.job.steps[0].force)
            .collect();
        assert_eq!(forces, [Some(18), Some(18)], "index {index}");
        let toast = app(&h).ui.toasts.last().cloned().unwrap();
        assert_eq!(toast.kind, flatcraft::ui::toasts::ToastKind::Warning);
        assert_eq!(
            toast.text,
            flatcraft_engine::unlocked::NOT_ACTIVE,
            "index {index}"
        );
    }
}

/// An HPGL cutter takes force and speed from its own panel: Make it again
/// of an HPGL recipe leaves the document's force and speed as they are and
/// puts the rest on.
#[test]
fn make_it_again_of_an_hpgl_recipe_keeps_force_and_speed() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("Fox.flatcraft");
    fox_project(&s, &path);
    let mut e = cut("f", "Fox", "2026-12-10T10:00:00Z", Some(&path));
    e.language = cutlog::CutLanguage::Hpgl;
    e.hpgl_speed = Some(20);
    e.speed = 3;
    e.force = 30;
    e.passes = 2;
    pinned(&dir, &e, "Fox");
    let mut h = home_window(&dir, &s);
    h.get_by_role_and_label(Role::Button, recipes::MAKE_AGAIN)
        .click();
    wait_for_long(&mut h);
    wait_for_source_check(&mut h);
    assert_eq!(
        s.lock().unwrap().doc().path.as_deref(),
        Some(path.as_path())
    );
    let step = s.lock().unwrap().doc().document.job.steps[0].clone();
    assert_eq!(step.force, Some(18), "the document's force");
    assert_eq!(step.speed, Some(5), "the document's speed");
    assert_eq!(step.passes, Some(2), "the passes went on");
    let toast = app(&h).ui.toasts.last().cloned().unwrap();
    assert_eq!(toast.text, recipes::made_again("Fox"));
    let detail = toast.detail.unwrap_or_default();
    assert!(detail.contains("set on the cutter's panel"), "{detail}");
}

/// A recipe that was never saved says so in Home's own words: Home has
/// no button that shows a file.
#[test]
fn a_never_saved_recipe_says_there_is_no_file() {
    use flatcraft::ui::recipes;
    assert_eq!(
        recipes::NEVER_SAVED,
        "This cut was never saved, so FlatCraft has no file of it."
    );
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    pinned(
        &dir,
        &cut("n", "Nameless", "2026-12-10T10:00:00Z", None),
        "Nameless fox",
    );
    let mut h = home_window(&dir, &s);
    h.get_by_label("Nameless fox");
    let line = texts(&h)
        .into_iter()
        .find(|t| t.starts_with("This cut was never saved"));
    assert!(line.is_some(), "{:?}", texts(&h));
    assert!(!texts(&h).iter().any(|t| t.contains("no file to show")));
    assert!(card_shows(
        &mut h,
        Role::Label,
        "Nameless fox",
        recipes::NEVER_SAVED
    ));
}

/// Make it again on a recipe that was never saved says so in the same
/// words as its row.
#[test]
fn make_it_again_without_a_file_says_it_was_never_saved() {
    use flatcraft::ui::{Action, recipes};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let e = cut("n", "Nameless", "2026-12-10T10:00:00Z", None);
    let mut h = home_window(&dir, &s);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::MakeAgain(Box::new(e))]);
    h.run_plan();
    let texts: Vec<String> = app(&h).ui.toasts.iter().map(|t| t.text.clone()).collect();
    assert!(
        texts.contains(&recipes::NEVER_SAVED.to_string()),
        "{texts:?}"
    );
}

/// The card of a recipe of a design without a file has the shown name, not
/// the engine's.
#[test]
fn the_recipe_card_names_an_unsaved_design() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let own = flatcraft_engine::job::DEFAULT_NAME;
    let e = cut("c-0", own, "2026-12-10T10:00:00Z", None);
    pinned(&dir, &e, "Best one");
    let mut h = home_window(&dir, &s);
    let says = jn::recipe_of("Unsaved design");
    assert!(card_shows(&mut h, Role::Label, "Best one", &says));
    assert!(h.query_by_label_contains(own).is_none());
}
