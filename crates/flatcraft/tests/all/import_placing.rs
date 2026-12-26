//! Several imported files lie side by side, in a second undo step that the
//! notice can take back on its own.

use std::path::{Path, PathBuf};

use crate::common::{
    AppHarness, FakeClipboard, FakePicker, RunPlan as _, app, app_mut, harness, harness_with,
    session, to_layout, undo_len, wait_for_clipboard, wait_for_long,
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

/// `n` squares of `size` mm, all drawn at the same place of the same page.
fn squares(dir: &tempfile::TempDir, n: usize, size: u32) -> Vec<PathBuf> {
    (0..n)
        .map(|i| square_svg(dir, &format!("part{i:02}.svg"), 100, (20, 30), size))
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
    assert_near(b[0].x0, 5.0);
    assert_near(b[0].y0, 5.0);
    for w in b.windows(2) {
        assert_near(w[1].x0, w[0].x1 + GAP);
        assert_near(w[1].y0, w[0].y0);
    }
}

/// Layers of one page are no exception: the notice gives their places back.
#[test]
fn layers_of_one_page_lie_side_by_side_too() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let red = square_svg(&dir, "red.svg", 100, (20, 30), 40);
    let blue = square_svg(&dir, "blue.svg", 100, (30, 40), 10);
    let _h = dropped(&dir, &s, &[red, blue]);
    let b = boxes(&s);
    assert_apart(&b);
    assert_near(b[0].x0, 5.0);
    assert_near(b[0].y0, 5.0);
    assert_near(b[1].x0, b[0].x1 + GAP);
    assert_near(b[1].y0, b[0].y0);
}

#[test]
fn a_full_row_wraps() {
    let dir = tempfile::tempdir().unwrap();
    let s = small_mat(&dir);
    let _h = dropped(&dir, &s, &squares(&dir, 3, 40));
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
    let h = dropped(&dir, &s, &squares(&dir, 8, 40));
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
    let _h = dropped(&dir, &s, &squares(&dir, 7, 60));
    let b = boxes(&s);
    assert_apart(&b);
    assert!(b.iter().all(|r| r.x1 <= 200.0), "{b:?}");
    assert!(b[6].y0 > b[0].y1, "{b:?}");
}

const BUTTON: &str = "Use their own places";

fn layers(dir: &tempfile::TempDir) -> Vec<PathBuf> {
    vec![
        square_svg(dir, "red.svg", 100, (20, 30), 40),
        square_svg(dir, "blue.svg", 100, (30, 40), 10),
    ]
}

fn pages_of(files: &[PathBuf]) -> Vec<Rect> {
    files.iter().map(|f| alone(f)).collect()
}

/// What Cmd+Z and Ctrl+Z do. On macOS the key is the menu bar's, which a
/// test window does not have, so the action goes in directly.
fn undo_key(h: &mut AppHarness, s: &SharedSession) {
    let doc_id = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    app_mut(h).apply(&ctx, vec![flatcraft::ui::Action::Undo(doc_id)]);
    h.run_plan();
}

fn has_button(h: &AppHarness) -> bool {
    h.query_by_role_and_label(Role::Button, BUTTON).is_some()
}

fn click_button(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, BUTTON).click();
    h.run_plan();
}

fn titles(h: &AppHarness) -> Vec<String> {
    app(h).ui.toasts.iter().map(|t| t.text.clone()).collect()
}

#[test]
fn undo_gives_the_places_of_the_files_first_and_then_removes_them() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let files = layers(&dir);
    let undo = undo_len(&s);
    let mut h = dropped(&dir, &s, &files);
    assert_eq!(undo_len(&s), undo + 2);
    undo_key(&mut h, &s);
    assert_eq!(boxes(&s), pages_of(&files));
    assert!(!has_button(&h), "nothing left to take back");
    undo_key(&mut h, &s);
    assert!(boxes(&s).is_empty());
}

#[test]
fn the_button_gives_the_places_of_the_files_back_and_keeps_the_import() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let files = layers(&dir);
    let undo = undo_len(&s);
    let mut h = dropped(&dir, &s, &files);
    assert_eq!(titles(&h), ["2 files imported side by side"]);
    assert_eq!(app(&h).ui.toasts[0].lifetime(), None, "it stays");
    assert_eq!(
        app(&h).ui.toasts[0].detail.as_deref(),
        Some(
            "Do they belong on top of each other, like one file per colour? Put them back where the files have them."
        )
    );
    click_button(&mut h);
    assert_eq!(boxes(&s), pages_of(&files));
    assert_eq!(undo_len(&s), undo + 1);
    assert!(!has_button(&h));
    assert_eq!(
        app(&h).ui.toasts[0].detail,
        None,
        "no question without a button"
    );
}

#[test]
fn after_another_change_the_button_is_gone_and_the_notice_stays() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = dropped(&dir, &s, &layers(&dir));
    assert!(has_button(&h));
    s.lock()
        .unwrap()
        .execute(
            "object.move",
            json!({ "ids": [], "dx_mm": 1.0 }),
            Origin::Agent,
        )
        .unwrap();
    h.run_plan();
    assert!(!has_button(&h));
    assert_eq!(titles(&h), ["2 files imported side by side"]);
}

#[test]
fn closing_the_design_takes_the_button_away() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = dropped(&dir, &s, &layers(&dir));
    let doc_id = s.lock().unwrap().doc().id();
    s.lock()
        .unwrap()
        .execute(
            "document.close",
            json!({ "doc_id": doc_id, "discard_changes": true }),
            Origin::User,
        )
        .unwrap();
    h.run_plan();
    assert!(!has_button(&h));
}

#[test]
fn with_another_design_in_front_the_button_acts_on_the_imports_design() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let files = layers(&dir);
    let mut h = dropped(&dir, &s, &files);
    let doc_id = s.lock().unwrap().doc().id();
    s.lock()
        .unwrap()
        .execute("document.new", json!({}), Origin::User)
        .unwrap();
    h.run_plan();
    click_button(&mut h);
    assert!(boxes(&s).is_empty(), "the front design is left alone");
    s.lock()
        .unwrap()
        .execute("document.switch", json!({ "doc_id": doc_id }), Origin::User)
        .unwrap();
    assert_eq!(boxes(&s), pages_of(&files));
}

#[test]
fn one_file_alone_shows_no_such_notice() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let undo = undo_len(&s);
    let h = dropped(&dir, &s, &pictures(&dir, 1));
    assert!(!has_button(&h), "{:?}", titles(&h));
    assert_eq!(undo_len(&s), undo + 1);
}

/// One of two fails: what is left is a single import.
#[test]
fn one_file_left_of_several_is_a_single_import() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let good = square_svg(&dir, "good.svg", 100, (20, 30), 40);
    let bad = dir.path().join("bad.svg");
    std::fs::write(&bad, "<svg").unwrap();
    let undo = undo_len(&s);
    let h = dropped(&dir, &s, &[good.clone(), bad]);
    assert_eq!(boxes(&s), [alone(&good)]);
    assert_eq!(undo_len(&s), undo + 1);
    assert!(!has_button(&h));
    assert_eq!(titles(&h), ["FlatCraft cannot read bad.svg."]);
}

#[test]
fn a_failed_file_is_named_in_the_same_notice() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut files = layers(&dir);
    let bad = dir.path().join("bad.svg");
    std::fs::write(&bad, "<svg").unwrap();
    files.push(bad);
    let mut h = dropped(&dir, &s, &files);
    assert_eq!(
        titles(&h),
        ["2 files imported side by side. FlatCraft cannot read bad.svg."]
    );
    let detail = app(&h).ui.toasts[0].detail.clone().unwrap();
    // The question is about the files that came in, not the bad one: it
    // stands apart from the reason.
    assert!(detail.contains("\n\nDo they belong on top"), "{detail}");
    click_button(&mut h);
    let left = app(&h).ui.toasts[0].detail.clone().expect("why it failed");
    assert!(!left.contains("Do they belong"), "{left}");
}

/// Files that already lie as they would be put need no second step, and a
/// button would undo the import.
#[test]
fn files_already_side_by_side_get_no_button() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let files = [
        square_svg(&dir, "a.svg", 100, (5, 5), 20),
        square_svg(&dir, "b.svg", 100, (30, 5), 20),
    ];
    let undo = undo_len(&s);
    let h = dropped(&dir, &s, &files);
    assert_eq!(undo_len(&s), undo + 1);
    assert!(!has_button(&h), "{:?}", titles(&h));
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

/// One file per colour, on one page, and one file of two colours.
fn colour_files(dir: &tempfile::TempDir) -> Vec<PathBuf> {
    let svg = |name: &str, body: &str| {
        let path = dir.path().join(name);
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">{body}</svg>"#
        );
        std::fs::write(&path, svg).unwrap();
        path
    };
    vec![
        svg(
            "red.svg",
            r##"<rect x="20" y="30" width="40" height="40" fill="#ff0000"/>"##,
        ),
        svg(
            "blue.svg",
            r##"<rect x="30" y="40" width="10" height="10" fill="#0000ff"/>"##,
        ),
        svg(
            "both.svg",
            r##"<rect x="62" y="30" width="8" height="8" fill="#ff0000"/><rect x="80" y="50" width="8" height="8" fill="#0000ff"/>"##,
        ),
    ]
}

/// The box of everything, step by step, in the order of the steps: what a
/// split leaves where, whatever ids its parts got.
fn by_step(s: &SharedSession) -> Vec<Vec<String>> {
    let st = s.lock().unwrap();
    let document = &st.doc().document;
    document
        .job
        .steps
        .iter()
        .map(|step| {
            let mut found: Vec<String> = document
                .objects
                .iter()
                .filter(|o| o.step == step.id)
                .map(|o| {
                    let b = o
                        .placed_paths()
                        .iter()
                        .map(|p| p.path.bounding_box())
                        .reduce(|a, b| a.union(b))
                        .unwrap();
                    format!("{} {:.2} {:.2} {:.2} {:.2}", o.name, b.x0, b.y0, b.x1, b.y1)
                })
                .collect();
            found.sort();
            found
        })
        .collect()
}

/// What a split of the files at their own places gives.
fn split_at_own_places() -> Vec<Vec<String>> {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut g = s.lock().unwrap();
    let r = g
        .execute(
            "object.import",
            json!({ "paths": colour_files(&dir) }),
            Origin::User,
        )
        .unwrap();
    g.execute(
        "object.split_by_colour",
        json!({ "ids": r["imported"] }),
        Origin::User,
    )
    .unwrap();
    drop(g);
    by_step(&s)
}

fn click_split(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, "Make one step per colour")
        .click();
    h.run_plan();
    wait_for_long(h);
}

#[test]
fn the_button_stays_after_the_colour_split_and_keeps_the_steps() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let undo = undo_len(&s);
    let mut h = dropped(&dir, &s, &colour_files(&dir));
    click_split(&mut h);
    let arranged = by_step(&s);
    assert_eq!(arranged.len(), 2, "{arranged:?}");
    assert!(has_button(&h), "{:?}", titles(&h));
    click_button(&mut h);
    assert_eq!(by_step(&s), split_at_own_places());
    assert!(!has_button(&h));
    assert_eq!(undo_len(&s), undo + 2, "the import and the split");
    undo_key(&mut h, &s);
    assert_eq!(by_step(&s).len(), 1, "the split alone is taken back");
    assert_eq!(boxes(&s).len(), 3);
}

#[test]
fn a_change_after_the_colour_split_still_takes_the_button_away() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = dropped(&dir, &s, &colour_files(&dir));
    click_split(&mut h);
    s.lock()
        .unwrap()
        .execute(
            "object.move",
            json!({ "ids": [], "dx_mm": 1.0 }),
            Origin::Agent,
        )
        .unwrap();
    h.run_plan();
    assert!(!has_button(&h));
}

#[test]
fn an_undo_of_the_colour_split_takes_the_button_away() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = dropped(&dir, &s, &colour_files(&dir));
    click_split(&mut h);
    undo_key(&mut h, &s);
    assert!(!has_button(&h));
}

#[test]
fn the_colour_split_after_the_button_works_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = dropped(&dir, &s, &colour_files(&dir));
    click_button(&mut h);
    click_split(&mut h);
    assert_eq!(by_step(&s), split_at_own_places());
}

/// A square of 60 mm at the top left of the mat, as the design that is
/// already there. Returns its box.
fn design_there(dir: &tempfile::TempDir, s: &SharedSession) -> Rect {
    let file = square_svg(dir, "design.svg", 100, (5, 5), 60);
    s.lock()
        .unwrap()
        .execute("object.import", json!({ "path": file }), Origin::User)
        .unwrap();
    boxes(s)[0]
}

#[test]
fn files_keep_clear_of_the_design_and_undo_gives_their_places_back() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let design = design_there(&dir, &s);
    let files = layers(&dir);
    let undo = undo_len(&s);
    let mut h = dropped(&dir, &s, &files);
    let b = boxes(&s);
    assert_eq!(b[0], design, "the design stays");
    assert_apart(&b);
    assert_near(b[1].x0, design.x1 + GAP);
    assert_near(b[1].y0, 5.0);
    assert_eq!(titles(&h), ["2 files imported side by side"]);
    assert_eq!(undo_len(&s), undo + 2);
    undo_key(&mut h, &s);
    let own: Vec<Rect> = [design].into_iter().chain(pages_of(&files)).collect();
    assert_eq!(boxes(&s), own);
}

/// One step per colour after such an import: every part stays where its
/// file lies, clear of the design.
#[test]
fn the_colour_split_leaves_the_files_clear_of_the_design() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let design = design_there(&dir, &s);
    let mut h = dropped(&dir, &s, &colour_files(&dir));
    let whole = boxes(&s);
    assert_apart(&whole);
    click_split(&mut h);
    assert!(by_step(&s).len() > 1, "{:?}", by_step(&s));
    let parts = boxes(&s);
    assert!(parts.len() > whole.len(), "{parts:?}");
    let in_a_file = |p: &Rect| {
        let f = |w: &Rect| w.inflate(1e-3, 1e-3).union(*p) == w.inflate(1e-3, 1e-3);
        whole.iter().any(f)
    };
    assert!(parts.iter().all(in_a_file), "{parts:?} in {whole:?}");
    assert!(parts.contains(&design));
    click_button(&mut h);
    assert!(boxes(&s).contains(&design));
    assert!(!has_button(&h));
}
