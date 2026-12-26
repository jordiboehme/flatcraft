//! Where several imported files land: those with a place of their own on
//! the page stay there, the others lie side by side.

use std::path::{Path, PathBuf};

use crate::common::{
    AppHarness, FakeClipboard, FakePicker, RunPlan as _, app, harness, harness_with, session,
    to_layout, undo_len, wait_for_clipboard, wait_for_long,
};
use crate::import_dialog::{drop_files, write_ring};
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use kurbo::{Rect, Shape as _};
use serde_json::json;

const CAMEO: &str = "silhouette-cameo-2";
/// The gap Auto-arrange keeps by default.
const GAP: f64 = 5.0;

/// An SVG page of `page` mm with one square of `size` mm at `(x, y)`.
fn square_svg(
    dir: &tempfile::TempDir,
    name: &str,
    page: u32,
    at: (u32, u32),
    size: u32,
) -> PathBuf {
    let (x, y) = at;
    let path = dir.path().join(name);
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{page}mm" height="{page}mm" viewBox="0 0 {page} {page}"><rect x="{x}" y="{y}" width="{size}" height="{size}"/></svg>"#
    );
    std::fs::write(&path, svg).unwrap();
    path
}

/// `n` squares of `size` mm drawn far off any mat, so none has a place of
/// its own there.
fn loose(dir: &tempfile::TempDir, n: usize, size: u32) -> Vec<PathBuf> {
    (0..n)
        .map(|i| square_svg(dir, &format!("loose{i:02}.svg"), 2000, (1500, 1500), size))
        .collect()
}

fn pictures(dir: &tempfile::TempDir, n: usize) -> Vec<PathBuf> {
    (0..n)
        .map(|i| {
            let path = dir.path().join(format!("ring{i}.png"));
            write_ring(&path);
            path
        })
        .collect()
}

/// The box of each object, in the order they were added.
fn boxes(s: &SharedSession) -> Vec<Rect> {
    let st = s.lock().unwrap();
    st.doc()
        .document
        .objects
        .iter()
        .map(|o| {
            o.placed_paths()
                .iter()
                .map(|p| p.path.bounding_box())
                .reduce(|a, b| a.union(b))
                .unwrap()
        })
        .collect()
}

fn dropped(dir: &tempfile::TempDir, s: &SharedSession, files: &[PathBuf]) -> AppHarness {
    let mut h = harness(dir, s.clone(), false);
    drop_files(&mut h, files);
    h
}

/// Where one file alone lands.
fn alone(file: &Path) -> Rect {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let r = s
        .lock()
        .unwrap()
        .execute("object.import", json!({ "path": file }), Origin::User);
    r.unwrap();
    boxes(&s)[0]
}

fn assert_apart(boxes: &[Rect]) {
    const EPS: f64 = 1e-6;
    for (i, a) in boxes.iter().enumerate() {
        for b in &boxes[i + 1..] {
            let near = a.x0 < b.x1 + GAP - EPS
                && b.x0 < a.x1 + GAP - EPS
                && a.y0 < b.y1 + GAP - EPS
                && b.y0 < a.y1 + GAP - EPS;
            assert!(!near, "{a:?} and {b:?} are not {GAP} mm apart: {boxes:?}");
        }
    }
}

fn assert_near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-3, "{a} != {b}");
}

/// A session on a mat of 100 x 100 mm.
fn small_mat(dir: &tempfile::TempDir) -> SharedSession {
    let s = session(dir);
    {
        let mut g = s.lock().unwrap();
        let mut p = g.profiles.plotter(CAMEO).unwrap();
        p.id = "small-mats".into();
        for m in &mut p.media {
            m.width_mm = 100.0;
            m.height_mm = 100.0;
            m.grid.width_mm = 100.0;
            m.grid.height_mm = 100.0;
        }
        g.profiles.save_user_plotter(&p, CAMEO).unwrap();
        g.execute(
            "job.set_plotter",
            json!({ "id": "small-mats" }),
            Origin::User,
        )
        .unwrap();
    }
    s
}

#[test]
fn pictures_lie_side_by_side_in_the_order_of_the_import() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let files = pictures(&dir, 3);
    let _h = dropped(&dir, &s, &files);
    let b = boxes(&s);
    assert_eq!(b.len(), 3);
    assert_apart(&b);
    assert_eq!(b[0], alone(&files[0]), "the first lands as it does alone");
    for w in b.windows(2) {
        assert_near(w[1].x0, w[0].x1 + GAP);
        assert_near(w[1].y0, w[0].y0);
    }
}

/// One SVG per colour of the same page: the layers stay on each other.
#[test]
fn files_with_a_place_on_their_page_stay_there() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let red = square_svg(&dir, "red.svg", 100, (20, 30), 40);
    let blue = square_svg(&dir, "blue.svg", 100, (30, 40), 10);
    let _h = dropped(&dir, &s, &[red.clone(), blue.clone()]);
    assert_eq!(boxes(&s), [alone(&red), alone(&blue)]);
    assert_near(boxes(&s)[1].x0, 30.0);
}

#[test]
fn loose_files_keep_clear_of_the_placed_ones_of_the_same_import() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let loose = loose(&dir, 2, 30);
    // Right where the first loose file would go, and listed after it.
    let placed = square_svg(&dir, "placed.svg", 100, (10, 10), 40);
    let files = [loose[0].clone(), placed.clone(), loose[1].clone()];
    let _h = dropped(&dir, &s, &files);
    let b = boxes(&s);
    assert_eq!(b[1], alone(&placed));
    assert_apart(&b);
    assert!(b[2].x0 > b[0].x0, "in the order of the import: {b:?}");
}

#[test]
fn a_full_row_wraps() {
    let dir = tempfile::tempdir().unwrap();
    let s = small_mat(&dir);
    let _h = dropped(&dir, &s, &loose(&dir, 3, 40));
    let b = boxes(&s);
    assert_apart(&b);
    assert_near(b[1].y0, b[0].y0);
    assert_near(b[2].x0, b[0].x0);
    assert_near(b[2].y0, b[0].y1 + GAP);
}

/// What the mat has no room for goes on in rows below it, never on top of
/// another file.
#[test]
fn what_the_mat_cannot_hold_goes_on_below_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = small_mat(&dir);
    let h = dropped(&dir, &s, &loose(&dir, 8, 40));
    let b = boxes(&s);
    assert_eq!(b.len(), 8);
    assert_apart(&b);
    assert!(b.iter().all(|r| r.x1 <= 100.0), "{b:?}");
    assert!(b[7].y0 > 100.0, "{b:?}");
    let card = app(&h).ui.prepare.report.as_ref().expect("the report card");
    assert!(
        card.all()
            .iter()
            .any(|i| i.code == flatcraft_engine::report::Code::OutsideArea),
        "{:?}",
        card.all()
    );
}

#[test]
fn a_roll_has_the_length_for_more_rows() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    for (command, params) in [
        ("job.set_plotter", json!({ "id": "jinka-xl-pro-721" })),
        ("job.set_media", json!({ "id": "roll" })),
        ("job.set_roll_width", json!({ "width_mm": 200 })),
    ] {
        s.lock()
            .unwrap()
            .execute(command, params, Origin::User)
            .unwrap();
    }
    let _h = dropped(&dir, &s, &loose(&dir, 7, 60));
    let b = boxes(&s);
    assert_apart(&b);
    assert!(b.iter().all(|r| r.x1 <= 200.0), "{b:?}");
    assert!(b[6].y0 > b[0].y1, "{b:?}");
}

#[test]
fn one_undo_takes_all_of_them_away() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let undo = undo_len(&s);
    let _h = dropped(&dir, &s, &pictures(&dir, 3));
    assert_eq!(undo_len(&s), undo + 1);
    s.lock()
        .unwrap()
        .execute("edit.undo", json!({}), Origin::User)
        .unwrap();
    assert!(boxes(&s).is_empty());
}

#[test]
fn one_dropped_file_lands_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let file = pictures(&dir, 1);
    let _h = dropped(&dir, &s, &file);
    assert_eq!(boxes(&s), [alone(&file[0])]);
}

#[test]
fn chosen_files_lie_side_by_side() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let picker = FakePicker::choosing(pictures(&dir, 2));
    let mut h = harness_with(&dir, s.clone(), |a| a.with_file_picker(picker.clone()));
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Button, "Import").click();
    h.run_plan();
    wait_for_long(&mut h);
    assert_eq!(boxes(&s).len(), 2);
    assert_apart(&boxes(&s));
}

#[test]
fn pasted_files_lie_side_by_side() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let files = pictures(&dir, 2);
    let fake = FakeClipboard::working();
    fake.copy_in_other_app(&[], Some("ring0.png"));
    fake.link_files(&files.iter().map(PathBuf::as_path).collect::<Vec<_>>());
    let clipboard = fake.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_system_clipboard(clipboard));
    to_layout(&mut h);
    h.run_plan();
    wait_for_clipboard(&mut h);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::V);
    h.run_plan();
    wait_for_clipboard(&mut h);
    wait_for_long(&mut h);
    assert_eq!(boxes(&s).len(), 2);
    assert_apart(&boxes(&s));
}

/// An agent's import of several files is as it was.
#[test]
fn an_agent_import_keeps_each_file_where_it_lands_alone() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let files = pictures(&dir, 2);
    s.lock()
        .unwrap()
        .execute("object.import", json!({ "paths": files }), Origin::Agent)
        .unwrap();
    assert_eq!(boxes(&s), [alone(&files[0]), alone(&files[1])]);
}
