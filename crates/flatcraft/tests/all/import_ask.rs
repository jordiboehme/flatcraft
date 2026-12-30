//! "Which pages do you want?" and "How big is this drawing?": the windows an
//! import opens for PDF and Illustrator files with several pages, and for DXF
//! files that do not name their unit.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};

use crate::common::{
    AppHarness, FakeClipboard, FakePicker, RunPlan as _, app, app_mut, click_at, dialog_button,
    field_text, harness, harness_sized, harness_with, painted_texts, session, to_layout, undo_len,
    wait_for_clipboard, wait_for_long, wait_until,
};
use crate::import_dialog::drop_files;
use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::import_ask::pages::Pic;
use flatcraft::ui::import_ask::worker::Step;
use flatcraft::ui::import_ask::{ImportAsk, State};
use flatcraft_core::document::ObjectId;
use flatcraft_engine::import_look::Entry;
use flatcraft_engine::session::Origin;
use flatcraft_import::pdf::testing::pages_pdf;
use flatcraft_mcp::SharedSession;
use serde_json::json;

const TITLE: &str = "Which pages do you want?";
/// A page of 60 x 80 mm.
const PAGE: &str = "/MediaBox [0 0 170.08 226.77]";
const SQUARE: &[u8] = b"20 20 m 100 20 l 100 100 l 20 100 l h S";
const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><rect x="2" y="2" width="5" height="5"/></svg>"#;

fn write(dir: &tempfile::TempDir, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
    let path = dir.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// A PDF of `n` pages with a square each, all at the same place.
fn pdf(dir: &tempfile::TempDir, name: &str, n: usize) -> PathBuf {
    write(dir, name, pages_pdf(&vec![(PAGE, SQUARE); n], &[]))
}

fn svg(dir: &tempfile::TempDir, name: &str) -> PathBuf {
    write(dir, name, SVG)
}

fn is_open(h: &AppHarness) -> bool {
    (app(h).ui.import_ask.current.as_ref()).is_some_and(|a| a.open)
}

#[track_caller]
fn ask(h: &AppHarness) -> &ImportAsk {
    let ask = app(h).ui.import_ask.current.as_ref();
    ask.filter(|a| a.open).expect("the window is open")
}

/// Waits until every picture in sight is there.
fn wait_for_pictures(h: &mut AppHarness) {
    // The frame that has scrolled asks for them.
    h.step();
    let asked = |a: &ImportAsk| {
        (a.files.iter().flat_map(|f| f.pics())).any(|pic| matches!(pic, Pic::Asked))
    };
    wait_until(h, |app| {
        app.ui.import_ask.current.as_ref().is_some_and(asked)
    });
}

/// The files dropped on the window, looked at, with their pictures.
fn dropped(dir: &tempfile::TempDir, s: &SharedSession, files: &[PathBuf]) -> AppHarness {
    let mut h = harness(dir, s.clone(), false);
    drop_files(&mut h, files);
    wait_for_long(&mut h);
    wait_for_pictures(&mut h);
    h
}

fn picked(h: &AppHarness, file: usize) -> Vec<usize> {
    ask(h).files[file].picked()
}

fn click(h: &mut AppHarness, name: &str) {
    dialog_button(h, TITLE, name).click();
    h.run_plan();
}

/// Clicks Import, whatever it says, and waits for the import.
fn import(h: &mut AppHarness, name: &str) {
    dialog_button(h, TITLE, name).click();
    h.step();
    wait_for_long(h);
}

fn enabled(h: &AppHarness, name: &str) -> bool {
    !dialog_button(h, TITLE, name).accesskit_node().is_disabled()
}

fn click_page(h: &mut AppHarness, name: &str) {
    h.get_by_role_and_label(Role::CheckBox, name).click();
    h.run_plan();
}

/// Replaces the text of the field `name`.
fn write_field(h: &mut AppHarness, name: &str, text: &str) {
    h.get_by_role_and_label(Role::TextInput, name).focus();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_plan();
    match text {
        "" => h.key_press(Key::Backspace),
        text => h
            .get_by_role_and_label(Role::TextInput, name)
            .type_text(text),
    }
    h.run_plan();
}

fn objects(s: &SharedSession) -> usize {
    s.lock().unwrap().doc().document.objects.len()
}

fn names(s: &SharedSession) -> Vec<String> {
    let s = s.lock().unwrap();
    let names = s.doc().document.objects.iter().map(|o| o.name.clone());
    names.collect()
}

fn centres(s: &SharedSession) -> Vec<(f64, f64)> {
    let s = s.lock().unwrap();
    let at = |o: &flatcraft_core::document::Object| {
        let c = o.transform.center_mm;
        (c.x, c.y)
    };
    s.doc().document.objects.iter().map(at).collect()
}

fn toasts(h: &AppHarness) -> Vec<String> {
    let text = |t: &flatcraft::ui::Toast| match &t.detail {
        Some(detail) => format!("{} | {detail}", t.text),
        None => t.text.clone(),
    };
    app(h).ui.toasts.iter().map(text).collect()
}

#[track_caller]
fn assert_says(h: &AppHarness, text: &str) {
    let all = painted_texts(h);
    assert!(all.iter().any(|t| t.contains(text)), "{text}: {all:#?}");
}

#[test]
fn one_page_asks_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let one = pdf(&dir, "one.pdf", 1);
    let h = dropped(&dir, &s, std::slice::from_ref(&one));
    assert!(!is_open(&h));
    assert_eq!(names(&s), ["one"]);

    // Nor do several of them.
    let s = session(&dir);
    let undo = undo_len(&s);
    let h = dropped(&dir, &s, &[one, svg(&dir, "a.svg")]);
    assert!(!is_open(&h));
    assert_eq!(names(&s), ["one", "a"]);
    assert_eq!(undo_len(&s), undo + 2, "as before: import and arranging");
}

#[test]
fn all_pages_are_ticked_first() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let h = dropped(&dir, &s, &[pdf(&dir, "space-stickers.ai", 8)]);
    assert_eq!(picked(&h, 0), (1..=8).collect::<Vec<_>>());
    assert_eq!(field_text(&h, "Pages"), "1-8");
    assert_says(&h, TITLE);
    assert_says(
        &h,
        "space-stickers.ai has 8 pages. Every page becomes an object of its own, side by side on your mat.",
    );
    assert_says(&h, "8 of 8 picked");
    assert_says(&h, "Page 1 \u{b7} 60 x 80 mm");
    assert!(enabled(&h, "Import 8 pages"));
    assert_eq!(objects(&s), 0);
}

#[test]
fn field_and_ticks_follow_each_other() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = dropped(&dir, &s, &[pdf(&dir, "a.pdf", 8)]);
    click_page(&mut h, "Page 4");
    assert_eq!(field_text(&h, "Pages"), "1-3, 5-8");
    assert_says(&h, "7 of 8 picked");
    let tick = h.get_by_role_and_label(Role::CheckBox, "Page 4");
    assert_eq!(tick.accesskit_node().toggled(), Some(Toggled::False));

    write_field(&mut h, "Pages", "7,1-2");
    assert_eq!(picked(&h, 0), [1, 2, 7]);
    assert_eq!(field_text(&h, "Pages"), "7,1-2", "as typed, while typing");
    assert!(enabled(&h, "Import 3 pages"));
    click_page(&mut h, "Page 3");
    assert_eq!(field_text(&h, "Pages"), "1-3, 7");

    click(&mut h, "None");
    assert_eq!(field_text(&h, "Pages"), "");
    click_page(&mut h, "Page 5");
    assert!(enabled(&h, "Import 1 page"));
    click(&mut h, "All");
    assert_eq!(field_text(&h, "Pages"), "1-8");
}

#[test]
fn a_wrong_field_says_why_and_dims_import() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = dropped(&dir, &s, &[pdf(&dir, "a.pdf", 8)]);
    for (text, why) in [
        ("9", "There are only 8 pages."),
        ("0", "Pages count from 1."),
        ("3-1", "Write 1-3, the smaller page first."),
        ("x", "Write pages like 1-3, 7-8."),
    ] {
        write_field(&mut h, "Pages", text);
        assert_says(&h, why);
        assert!(!enabled(&h, "Import 8 pages"), "{text}");
        // Enter does not go around it.
        h.key_press(Key::Enter);
        h.run_plan();
        assert!(is_open(&h));
        assert_eq!(field_text(&h, "Pages"), text, "stays to be corrected");
    }
    assert_eq!(picked(&h, 0).len(), 8, "the ticks stay");
    write_field(&mut h, "Pages", "2");
    assert!(enabled(&h, "Import 1 page"));
}

#[test]
fn several_files_are_one_window() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let undo = undo_len(&s);
    let files = [
        pdf(&dir, "a.pdf", 3),
        svg(&dir, "b.svg"),
        pdf(&dir, "c.ai", 6),
        write(&dir, "d.pdf", b"%PDF-1.4 broken"),
        pdf(&dir, "e.pdf", 1),
    ];
    let mut h = dropped(&dir, &s, &files);
    assert_says(
        &h,
        "2 files have several pages. Every page becomes an object of its own, side by side on your mat. 2 more files come in with them.",
    );
    assert_says(&h, "9 of 9 pages picked");
    let State::Failed(why) = &ask(&h).files[3].state else {
        panic!("d.pdf can be read");
    };
    assert!(!why.is_empty());
    assert_says(&h, "cannot be read");
    // A heading with its own tick and field.
    h.get_by_role_and_label(Role::CheckBox, "All pages of a.pdf")
        .click();
    h.run_plan();
    assert!(picked(&h, 0).is_empty());
    assert_eq!(picked(&h, 2).len(), 6);
    write_field(&mut h, "Pages of a.pdf", "2-3");
    write_field(&mut h, "Pages of c.ai", "7");
    assert_says(&h, "c.ai: There are only 6 pages.");
    write_field(&mut h, "Pages of c.ai", "1");
    import(&mut h, "Import 3 pages and 2 files");
    assert!(!is_open(&h));
    assert_eq!(
        names(&s),
        ["a - page 2", "a - page 3", "b", "c - page 1", "e"]
    );
    assert_eq!(undo_len(&s), undo + 1);
    let said = toasts(&h);
    assert!(
        said[0].starts_with("3 pages and 2 files imported side by side"),
        "{said:?}"
    );
}

#[test]
fn none_picked_dims_import() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = dropped(&dir, &s, &[pdf(&dir, "a.pdf", 3)]);
    click(&mut h, "None");
    assert!(!enabled(&h, "Import"));
    assert_says(&h, "Pick at least one page.");
    h.key_press(Key::Enter);
    h.run_plan();
    assert!(is_open(&h));
}

#[test]
fn a_page_without_lines_cannot_be_picked() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let some = pages_pdf(&[(PAGE, SQUARE), (PAGE, b""), (PAGE, SQUARE)], &[]);
    let none = pages_pdf(&[(PAGE, b"" as &[u8]), (PAGE, b"")], &[]);
    let mut h = dropped(&dir, &s, &[write(&dir, "some.pdf", some)]);
    assert_eq!(picked(&h, 0), [1, 3]);
    assert_eq!(field_text(&h, "Pages"), "1, 3");
    assert_says(&h, "Empty page");
    click_page(&mut h, "Page 2");
    click(&mut h, "All");
    write_field(&mut h, "Pages", "1-3");
    assert_eq!(picked(&h, 0), [1, 3]);
    click(&mut h, "Cancel");

    drop_files(&mut h, &[write(&dir, "none.pdf", none)]);
    wait_for_long(&mut h);
    wait_for_pictures(&mut h);
    assert!(!enabled(&h, "Import"));
    assert_says(&h, "There is nothing here that I can import.");
}

#[test]
fn cancel_imports_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let undo = undo_len(&s);
    let files = [pdf(&dir, "a.pdf", 3), svg(&dir, "b.svg")];
    let mut h = dropped(&dir, &s, &files);
    click(&mut h, "Cancel");
    assert!(app(&h).ui.import_ask.current.is_none());
    drop_files(&mut h, &files);
    wait_for_long(&mut h);
    assert!(is_open(&h));
    h.key_press(Key::Escape);
    h.run_plan();
    assert!(app(&h).ui.import_ask.current.is_none());
    wait_for_long(&mut h);
    assert_eq!((objects(&s), undo_len(&s)), (0, undo));
}

/// Home makes the project with the import, so Cancel leaves none behind.
#[test]
fn cancel_on_home_makes_no_project() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock()
        .unwrap()
        .execute(
            "object.import_svg",
            json!({ "svg": SVG, "name": "old" }),
            Origin::User,
        )
        .unwrap();
    let file = pdf(&dir, "a.pdf", 3);
    let picker = FakePicker::choosing([file.clone()]);
    let several = picker.several.clone();
    let mut h = harness_with(&dir, s.clone(), |app| app.with_file_picker(picker));
    let begin = |h: &mut AppHarness| {
        app_mut(h).ui.workspace = flatcraft::ui::Workspace::Home;
        h.run_plan();
        h.get_by_role_and_label(Role::Button, "Import design...")
            .click();
        h.step();
        wait_for_long(h);
    };
    begin(&mut h);
    click(&mut h, "Cancel");
    assert_eq!(s.lock().unwrap().docs.len(), 1);
    several.lock().unwrap().push(vec![file]);
    begin(&mut h);
    import(&mut h, "Import 3 pages");
    assert_eq!(s.lock().unwrap().docs.len(), 2);
    assert_eq!(objects(&s), 3);
}

/// Neither Cancel nor the frame waits for a file that takes long.
#[test]
fn a_slow_file_shows_a_sign_and_can_be_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (go, held) = mpsc::channel::<()>();
    let held = Mutex::new(held);
    let mut h = harness_with(&dir, s.clone(), |mut app| {
        app.ui.import_ask.hook = Some(Arc::new(move |step: Step<'_>| {
            if matches!(step, Step::Look(_)) {
                let _ = held.lock().unwrap().recv();
            }
        }));
        app
    });
    h.input_mut()
        .dropped_files
        .push(Arc::new(crate::import_dialog::Dropped(pdf(
            &dir, "a.pdf", 3,
        ))));
    h.step();
    assert!(!app(&h).ui.import_ask.shows(), "not at once");
    for _ in 0..4 {
        h.step();
    }
    dialog_button(&h, "Looking into a.pdf", "Cancel").click();
    h.step();
    h.step();
    assert!(app(&h).ui.import_ask.current.is_none());
    drop(go);
    wait_for_long(&mut h);
    assert!(!is_open(&h));
    assert_eq!(objects(&s), 0);
}

#[test]
fn import_is_one_undo_step_side_by_side() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let undo = undo_len(&s);
    let file = pdf(&dir, "a.pdf", 4);
    let mut h = dropped(&dir, &s, std::slice::from_ref(&file));
    click_page(&mut h, "Page 2");
    import(&mut h, "Import 3 pages");
    assert_eq!(names(&s), ["a - page 1", "a - page 3", "a - page 4"]);
    assert_eq!(undo_len(&s), undo + 1);
    let arranged = centres(&s);
    assert!(arranged[0].0 < arranged[1].0 && arranged[1].0 < arranged[2].0);
    let said = toasts(&h);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].starts_with("3 pages imported side by side | Do they belong"),
        "{said:?}"
    );

    h.get_by_role_and_label(Role::Button, "Use their own places")
        .click();
    h.step();
    wait_for_long(&mut h);
    let own = centres(&s);
    let same = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6;
    assert!(same(own[0], own[1]) && same(own[1], own[2]), "{own:?}");
    let undo_step = || {
        let mut s = s.lock().unwrap();
        s.execute("edit.undo", json!({}), Origin::User).unwrap();
    };
    undo_step();
    assert_eq!(centres(&s), arranged);
    undo_step();
    assert_eq!(objects(&s), 0);
}

/// A split by colour after the import does not take the way back away.
#[test]
fn pages_go_to_their_places_under_a_colour_split() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let two: &[u8] = b"1 0 0 RG 20 20 30 30 re S 0 0 1 RG 90 20 30 30 re S";
    let file = write(&dir, "a.pdf", pages_pdf(&[(PAGE, two), (PAGE, two)], &[]));
    let mut h = dropped(&dir, &s, &[file]);
    import(&mut h, "Import 2 pages");
    let ids: Vec<ObjectId> = {
        let s = s.lock().unwrap();
        s.doc().document.objects.iter().map(|o| o.id).collect()
    };
    let doc_id = s.lock().unwrap().doc().id();
    let ids: Vec<u64> = ids.iter().map(|i| i.0).collect();
    let split = flatcraft::ui::Action::run(doc_id, "object.split_by_colour", json!({ "ids": ids }));
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![split]);
    wait_for_long(&mut h);
    let apart = objects(&s);
    assert!(apart > 2, "{:?}", names(&s));
    h.get_by_role_and_label(Role::Button, "Use their own places")
        .click();
    h.step();
    wait_for_long(&mut h);
    assert_eq!(objects(&s), apart);
    // Both red squares lie on each other now, and both blue ones.
    let mut at: Vec<(i64, i64)> = (centres(&s).iter())
        .map(|c| ((c.0 * 100.0).round() as i64, (c.1 * 100.0).round() as i64))
        .collect();
    at.sort_unstable();
    at.dedup();
    assert_eq!(at.len(), 2, "{at:?}");
}

#[test]
fn shift_click_and_keys() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = dropped(&dir, &s, &[pdf(&dir, "a.pdf", 12)]);
    let shift_click = |h: &mut AppHarness, name: &str| {
        h.get_by_role_and_label(Role::CheckBox, name)
            .click_modifiers(Modifiers::SHIFT);
        h.run_plan();
    };
    click(&mut h, "None");
    click_page(&mut h, "Page 2");
    shift_click(&mut h, "Page 6");
    assert_eq!(picked(&h, 0), [2, 3, 4, 5, 6]);
    shift_click(&mut h, "Page 3");
    assert_eq!(picked(&h, 0), [2, 3], "the range ends at the last click");
    click(&mut h, "All");
    click_page(&mut h, "Page 5");
    shift_click(&mut h, "Page 7");
    assert_eq!(field_text(&h, "Pages"), "1-4, 8-12", "leaves out as well");

    // The keys, from the page clicked last.
    click(&mut h, "None");
    click_page(&mut h, "Page 6");
    let key = |h: &mut AppHarness, key: Key| {
        h.key_press(key);
        h.run_plan();
    };
    key(&mut h, Key::Space);
    assert!(picked(&h, 0).is_empty());
    key(&mut h, Key::ArrowUp);
    key(&mut h, Key::Space);
    assert_eq!(picked(&h, 0), [2]);
    key(&mut h, Key::ArrowDown);
    key(&mut h, Key::ArrowRight);
    for _ in 0..2 {
        h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowRight);
        h.run_plan();
    }
    assert_eq!(picked(&h, 0), [2, 7, 8, 9]);
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowLeft);
    h.run_plan();
    assert_eq!(picked(&h, 0), [2, 7, 8]);
    key(&mut h, Key::Home);
    key(&mut h, Key::ArrowLeft);
    key(&mut h, Key::Space);
    assert_eq!(picked(&h, 0), [1, 2, 7, 8]);
    h.key_press(Key::Enter);
    h.step();
    wait_for_long(&mut h);
    assert!(!is_open(&h));
    assert_eq!(objects(&s), 4);
}

/// Space and Enter on a focused button press only that.
#[test]
fn a_focused_button_keeps_its_keys() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = dropped(&dir, &s, &[pdf(&dir, "a.pdf", 3)]);
    dialog_button(&h, TITLE, "None").focus();
    h.run_plan();
    h.key_press(Key::Enter);
    h.run_plan();
    assert!(is_open(&h));
    assert!(picked(&h, 0).is_empty());
    dialog_button(&h, TITLE, "All").focus();
    h.run_plan();
    h.key_press(Key::Space);
    h.run_plan();
    assert_eq!(picked(&h, 0), [1, 2, 3]);
}

#[test]
fn only_pictures_in_sight_are_drawn() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let drawn: Arc<Mutex<Vec<u32>>> = Arc::default();
    let seen = Arc::clone(&drawn);
    let mut h = harness_with(&dir, s, |mut app| {
        app.ui.import_ask.hook = Some(Arc::new(move |step: Step<'_>| {
            if let Step::Picture(_, Entry::Page(page)) = step {
                seen.lock().unwrap().push(page);
            }
        }));
        app
    });
    drop_files(&mut h, &[pdf(&dir, "a.pdf", 300)]);
    wait_for_long(&mut h);
    wait_for_pictures(&mut h);
    let first = drawn.lock().unwrap().clone();
    assert!(first.contains(&1) && first.len() <= 28, "{first:?}");
    let ready = |h: &AppHarness| -> Vec<u32> {
        let pages = ask(h).files[0].pages().iter();
        let ready = pages.filter(|p| matches!(p.pic, Pic::Ready(_)));
        ready.map(|p| p.number).collect()
    };
    let mut first = first;
    first.sort_unstable();
    assert_eq!(ready(&h), first, "each drawn once");
    let nodes = |h: &AppHarness| {
        h.query_all_by_role(Role::CheckBox)
            .filter(|n| {
                n.accesskit_node()
                    .label()
                    .is_some_and(|l| l.starts_with("Page "))
            })
            .count()
    };
    assert_eq!(nodes(&h), first.len(), "nor is anything else of the others");

    h.key_press(Key::End);
    h.step();
    wait_for_pictures(&mut h);
    let ready_now = ready(&h);
    assert!(ready_now.contains(&300), "{ready_now:?}");
    assert!(!ready_now.contains(&1), "far away, so it is dropped");
    assert!(drawn.lock().unwrap().len() <= 2 * 28);

    // A page less is a page less, the list stays where it is.
    h.key_press(Key::Home);
    h.step();
    wait_for_pictures(&mut h);
    h.key_press(Key::PageDown);
    h.step();
    wait_for_pictures(&mut h);
    assert!(
        h.query_by_role_and_label(Role::CheckBox, "Page 1")
            .is_none()
    );
}

#[test]
fn head_and_foot_stay_in_sight() {
    for size in [[900.0, 600.0], [1400.0, 900.0]] {
        for n in [2, 8, 60, 300] {
            let dir = tempfile::tempdir().unwrap();
            let s = session(&dir);
            let mut h = harness_sized(&dir, s, size, 4, |app| app);
            drop_files(&mut h, &[pdf(&dir, "a.pdf", n)]);
            wait_for_long(&mut h);
            wait_for_pictures(&mut h);
            let screen = h.ctx.content_rect();
            let title = h.get_by_label(TITLE).rect();
            let import = dialog_button(&h, TITLE, &format!("Import {n} pages")).rect();
            let cancel = dialog_button(&h, TITLE, "Cancel").rect();
            let field = h.get_by_role_and_label(Role::TextInput, "Pages").rect();
            let page = h.get_by_role_and_label(Role::CheckBox, "Page 1").rect();
            let what = format!("{n} pages at {size:?}");
            for r in [title, import, cancel, field] {
                assert!(screen.contains_rect(r), "{what}: {r:?}");
            }
            assert!(title.bottom() <= field.top(), "{what}");
            assert!(field.bottom() <= page.top(), "{what}");
            assert!(page.bottom() <= import.top(), "{what}: {page:?} {import:?}");
            // Scrolled to the end they are where they were.
            h.key_press(Key::End);
            h.step();
            wait_for_pictures(&mut h);
            let last = format!("Page {n}");
            let last = h.get_by_role_and_label(Role::CheckBox, &last);
            assert!(last.rect().bottom() <= import.top() + 1.0, "{what}");
            assert_eq!(h.get_by_label(TITLE).rect(), title, "{what}");
        }
    }
}

#[test]
fn drop_and_menu_ask_the_same() {
    let dir = tempfile::tempdir().unwrap();
    let files = [pdf(&dir, "a.pdf", 3), pdf(&dir, "b.pdf", 2)];
    let texts = |h: &AppHarness| -> Vec<String> {
        let dialog = crate::common::dialog(h, TITLE);
        let nodes = dialog.query_all_by_role(Role::CheckBox);
        nodes.filter_map(|n| n.accesskit_node().label()).collect()
    };
    let dropped = {
        let h = dropped(&dir, &session(&dir), &files);
        texts(&h)
    };
    assert_eq!(dropped.len(), 7, "{dropped:?}");

    let s = session(&dir);
    let picker = FakePicker::choosing(files.clone());
    let mut h = harness_with(&dir, s.clone(), |app| app.with_file_picker(picker));
    to_layout(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::I);
    h.step();
    wait_for_long(&mut h);
    assert_eq!(texts(&h), dropped);
    import(&mut h, "Import 5 pages");
    assert_eq!(objects(&s), 5);

    let clipboard = FakeClipboard::working();
    let paths: Vec<&Path> = files.iter().map(PathBuf::as_path).collect();
    clipboard.copy_in_other_app(&[], Some("a.pdf"));
    clipboard.link_files(&paths);
    let mut h = harness_with(&dir, session(&dir), |app| {
        app.with_system_clipboard(clipboard)
    });
    to_layout(&mut h);
    h.run_plan();
    wait_for_clipboard(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::V);
    h.run_plan();
    wait_for_clipboard(&mut h);
    wait_for_long(&mut h);
    assert_eq!(texts(&h), dropped);
}

/// A project file with an object "in the project".
fn saved_project(dir: &tempfile::TempDir) -> PathBuf {
    let project = dir.path().join("p.flatcraft");
    let other = session(dir);
    let mut o = other.lock().unwrap();
    let svg = json!({ "svg": SVG, "name": "in the project" });
    o.execute("object.import_svg", svg, Origin::User).unwrap();
    o.execute("project.save", json!({ "path": project }), Origin::User)
        .unwrap();
    project
}

/// What was dropped behind the pages waits for the answer.
#[test]
fn a_project_dropped_behind_the_pages_opens_after_them() {
    let dir = tempfile::tempdir().unwrap();
    let project = saved_project(&dir);
    let s = session(&dir);
    let files = [pdf(&dir, "a.pdf", 2), project, svg(&dir, "b.svg")];
    let mut h = dropped(&dir, &s, &files);
    assert!(is_open(&h));
    assert_eq!(s.lock().unwrap().docs.len(), 1);
    import(&mut h, "Import 2 pages");
    let of = |i: usize| -> Vec<String> {
        let s = s.lock().unwrap();
        let names = s.docs[i].document.objects.iter().map(|o| o.name.clone());
        names.collect()
    };
    assert_eq!(of(0), ["a - page 1", "a - page 2"]);
    assert_eq!(of(1), ["in the project", "b"]);
}

/// The project dropped with the pages opens, but none of the files comes in,
/// also not those behind it.
#[test]
fn cancel_imports_none_of_the_drop_and_opens_its_project() {
    let dir = tempfile::tempdir().unwrap();
    let project = saved_project(&dir);
    let s = session(&dir);
    let files = [pdf(&dir, "a.pdf", 2), project, svg(&dir, "b.svg")];
    let mut h = dropped(&dir, &s, &files);
    dialog_button(&h, TITLE, "Cancel").hover();
    h.run_plan();
    assert_says(&h, "The project you dropped with the files still opens.");
    click(&mut h, "Cancel");
    wait_for_long(&mut h);
    assert!(!is_open(&h));
    assert_eq!(names(&s), ["in the project"]);
}

/// Another tab is in front when Import is clicked: an agent opened it.
fn other_tab(s: &SharedSession) {
    let mut s = s.lock().unwrap();
    s.execute("document.new", json!({}), Origin::Agent).unwrap();
}

/// The names of the objects of each open document.
fn names_of_all(s: &SharedSession) -> Vec<Vec<String>> {
    let s = s.lock().unwrap();
    let of = |d: &flatcraft_engine::session::DocState| {
        let names = d.document.objects.iter().map(|o| o.name.clone());
        names.collect()
    };
    s.docs.iter().map(of).collect()
}

/// A session whose document has an object, so a new one is another tab.
fn used_session(dir: &tempfile::TempDir) -> SharedSession {
    let s = session(dir);
    let old = json!({ "svg": SVG, "name": "old" });
    s.lock()
        .unwrap()
        .execute("object.import_svg", old, Origin::User)
        .unwrap();
    s
}

#[test]
fn dropped_pages_land_where_they_were_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let s = used_session(&dir);
    let mut h = dropped(&dir, &s, &[pdf(&dir, "a.pdf", 2)]);
    other_tab(&s);
    h.run_plan();
    import(&mut h, "Import 2 pages");
    let pages = ["old", "a - page 1", "a - page 2"].map(String::from);
    assert_eq!(names_of_all(&s), [pages.to_vec(), vec![]]);
}

#[test]
fn pasted_pages_land_where_they_were_pasted() {
    let dir = tempfile::tempdir().unwrap();
    let s = used_session(&dir);
    let file = pdf(&dir, "a.pdf", 2);
    let clipboard = FakeClipboard::working();
    clipboard.copy_in_other_app(&[], Some("a.pdf"));
    clipboard.link_files(&[&file]);
    let mut h = harness_with(&dir, s.clone(), |app| app.with_system_clipboard(clipboard));
    to_layout(&mut h);
    h.run_plan();
    wait_for_clipboard(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::V);
    h.run_plan();
    wait_for_clipboard(&mut h);
    wait_for_long(&mut h);
    assert!(is_open(&h));
    other_tab(&s);
    h.run_plan();
    import(&mut h, "Import 2 pages");
    let pages = ["old", "a - page 1", "a - page 2"].map(String::from);
    assert_eq!(names_of_all(&s), [pages.to_vec(), vec![]]);
}

/// Files that need no question are looked at first as well, and a tab can
/// come to the front meanwhile.
#[test]
fn files_without_a_question_land_where_they_were_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let s = used_session(&dir);
    let (go, held) = mpsc::channel::<()>();
    let held = Mutex::new(held);
    let mut h = harness_with(&dir, s.clone(), |mut app| {
        app.ui.import_ask.hook = Some(Arc::new(move |step: Step<'_>| {
            if matches!(step, Step::Look(_)) {
                let _ = held.lock().unwrap().recv();
            }
        }));
        app
    });
    for file in [pdf(&dir, "one.pdf", 1), svg(&dir, "b.svg")] {
        let file = Arc::new(crate::import_dialog::Dropped(file));
        h.input_mut().dropped_files.push(file);
    }
    h.step();
    assert!(app(&h).ui.import_ask.looking());
    other_tab(&s);
    h.step();
    drop(go);
    wait_for_long(&mut h);
    let all = ["old", "one", "b"].map(String::from);
    assert_eq!(names_of_all(&s), [all.to_vec(), vec![]]);
}

#[test]
fn pages_of_a_closed_project_are_not_imported() {
    let dir = tempfile::tempdir().unwrap();
    let s = used_session(&dir);
    let mut h = dropped(&dir, &s, &[pdf(&dir, "a.pdf", 2)]);
    let doc = s.lock().unwrap().doc().id();
    other_tab(&s);
    let close = json!({ "doc_id": doc, "discard_changes": true });
    s.lock()
        .unwrap()
        .execute("document.close", close, Origin::Agent)
        .unwrap();
    h.run_plan();
    import(&mut h, "Import 2 pages");
    assert!(!is_open(&h));
    assert_eq!(names_of_all(&s), [Vec::<String>::new()]);
    assert_eq!(
        toasts(&h),
        ["The import was not added: its document was closed."]
    );
}

/// The project in front of the pages opens while they are looked at.
#[test]
fn pages_behind_a_project_land_in_it() {
    let dir = tempfile::tempdir().unwrap();
    let project = saved_project(&dir);
    let s = used_session(&dir);
    let mut h = dropped(&dir, &s, &[project, pdf(&dir, "a.pdf", 2)]);
    assert!(is_open(&h));
    other_tab(&s);
    h.run_plan();
    import(&mut h, "Import 2 pages");
    let pages = ["in the project", "a - page 1", "a - page 2"].map(String::from);
    assert_eq!(
        names_of_all(&s),
        [vec!["old".to_string()], pages.to_vec(), vec![]]
    );
}

#[test]
fn a_file_gone_meanwhile_is_said() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let undo = undo_len(&s);
    let (a, b) = (pdf(&dir, "a.pdf", 3), pdf(&dir, "b.pdf", 3));
    // What nobody is asked about counts as well.
    let c = svg(&dir, "c.svg");
    let mut h = dropped(&dir, &s, &[a.clone(), c.clone(), b.clone()]);
    write_field(&mut h, "Pages of b.pdf", "2");
    // Only the SVG first: no half import either.
    std::fs::remove_file(&c).unwrap();
    import(&mut h, "Import 4 pages and 1 file");
    assert!(is_open(&h));
    assert_eq!((objects(&s), undo_len(&s)), (0, undo));
    assert_says(&h, "c.svg has changed or is gone.");
    let State::Failed(why) = &ask(&h).files[1].state else {
        panic!("c.svg is gone");
    };
    assert_eq!(why, "The file was not found.");

    std::fs::remove_file(&a).unwrap();
    std::fs::write(
        &b,
        pages_pdf(&[(PAGE, SQUARE), (PAGE, SQUARE), (PAGE, b"")], &[]),
    )
    .unwrap();
    import(&mut h, "Import 4 pages");
    wait_until(&mut h, |app| {
        let ask = app.ui.import_ask.current.as_ref();
        ask.is_some_and(|a| a.blocked().is_some())
    });
    assert_eq!(
        (objects(&s), undo_len(&s)),
        (0, undo),
        "nothing imported yet"
    );
    assert_says(&h, "a.pdf, b.pdf");
    assert!(matches!(ask(&h).files[0].state, State::Failed(_)));
    assert_eq!(picked(&h, 2), [2], "what was picked stays");
    import(&mut h, "Import 1 page");
    assert_eq!(names(&s), ["b - page 2"]);
}

#[test]
fn a_file_that_cannot_be_read_alone_is_a_notice() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let long = pages_pdf(&vec![(PAGE, b"" as &[u8]); 2001], &[]);
    let long = write(&dir, "long.pdf", long);
    let h = dropped(&dir, &s, std::slice::from_ref(&long));
    let why =
        "It has more than 2000 pages, that is more than I can read. Split it into smaller files.";
    assert_eq!(
        toasts(&h),
        [format!("FlatCraft cannot read long.pdf. | {why}")]
    );
    // The others come in.
    let s = session(&dir);
    let h = dropped(&dir, &s, &[long, svg(&dir, "a.svg")]);
    assert_eq!(names(&s), ["a"]);
    let said = toasts(&h);
    assert!(said.iter().any(|t| t.contains(why)), "{said:?}");
}

/// Pages that turn out empty only in the import: it says so, also when
/// nothing is left of it.
#[test]
fn pages_left_out_are_said() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let bytes = pages_pdf(&[(PAGE, b"" as &[u8]), (PAGE, b"")], &[]);
    let file = write(&dir, "a.pdf", bytes);
    let mut h = harness(&dir, s.clone(), false);
    app_mut(&mut h).long.push(flatcraft::ui::long::LongJob {
        work: flatcraft::ui::long::Work::ImportPages {
            doc_id: None,
            files: json!([{ "path": file, "pages": [1, 2] }]),
            seen: Vec::new(),
        },
        then: flatcraft::ui::long::Then::ImportToPrepare {
            failed: Vec::new(),
            from: flatcraft::ui::Workspace::Layout,
            again: None,
        },
    });
    wait_for_long(&mut h);
    assert_eq!(objects(&s), 0);
    assert_eq!(
        toasts(&h),
        ["Nothing was imported. | Pages 1 and 2 of a.pdf are empty, so I left them out."]
    );
}

/// A tick in one file leaves what is typed in another one alone.
#[test]
fn a_tick_keeps_a_wrong_text_of_another_file() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = dropped(&dir, &s, &[pdf(&dir, "a.pdf", 3), pdf(&dir, "b.pdf", 3)]);
    write_field(&mut h, "Pages of a.pdf", "1-9");
    click_page(&mut h, "Page 2 of b.pdf");
    assert_eq!(field_text(&h, "Pages of a.pdf"), "1-9");
    assert_eq!(field_text(&h, "Pages of b.pdf"), "1, 3");
    assert_says(&h, "a.pdf: There are only 3 pages.");
    // A tick of its own, or All, writes it again.
    click_page(&mut h, "Page 2 of a.pdf");
    assert_eq!(field_text(&h, "Pages of a.pdf"), "1, 3");
    write_field(&mut h, "Pages of a.pdf", "1-9");
    click(&mut h, "All");
    assert_eq!(field_text(&h, "Pages of a.pdf"), "1-3");
}

/// A screen reader hears the page the arrows are on and whether it is picked.
#[test]
fn the_list_says_which_page_the_keyboard_is_on() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let some = pages_pdf(&[(PAGE, SQUARE), (PAGE, SQUARE), (PAGE, b"")], &[]);
    let mut h = dropped(&dir, &s, &[write(&dir, "a.pdf", some)]);
    let says = |h: &AppHarness, text: &str| {
        let text = format!("Pages of the files. {text}");
        assert!(
            h.query_by_role_and_label(Role::Group, &text).is_some(),
            "{text}"
        );
    };
    says(&h, "Page 1, picked");
    h.key_press(Key::ArrowRight);
    h.run_plan();
    says(&h, "Page 2, picked");
    h.key_press(Key::Space);
    h.run_plan();
    says(&h, "Page 2, not picked");
    h.key_press(Key::ArrowRight);
    h.run_plan();
    says(&h, "Page 3, cannot be picked: Empty page");
}

/// Something breaks while a page is drawn: that page has no picture, can be
/// picked, and the others are drawn.
#[test]
fn a_page_whose_picture_breaks_can_be_picked() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_with(&dir, s.clone(), |mut app| {
        app.ui.import_ask.hook = Some(Arc::new(|step: Step<'_>| {
            if let Step::Picture(_, Entry::Page(2)) = step {
                panic!("test: drawing breaks");
            }
        }));
        app
    });
    drop_files(&mut h, &[pdf(&dir, "a.pdf", 3)]);
    wait_for_long(&mut h);
    wait_for_pictures(&mut h);
    let ready = |i: usize| matches!(ask(&h).files[0].pages()[i].pic, Pic::Ready(_));
    assert_eq!([0, 1, 2].map(ready), [true, false, true]);
    assert_says(&h, "No picture");
    assert_eq!(picked(&h, 0), [1, 2, 3]);
    click_page(&mut h, "Page 2");
    click_page(&mut h, "Page 2");
    import(&mut h, "Import 3 pages");
    assert_eq!(objects(&s), 3);
}

/// The same while a file is looked into: it says so and the others go on.
#[test]
fn a_file_whose_look_breaks_is_said() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_with(&dir, s, |mut app| {
        app.ui.import_ask.hook = Some(Arc::new(|step: Step<'_>| {
            if matches!(step, Step::Look(path) if path.ends_with("a.pdf")) {
                panic!("test: looking breaks");
            }
        }));
        app
    });
    drop_files(&mut h, &[pdf(&dir, "a.pdf", 3), pdf(&dir, "b.pdf", 3)]);
    wait_for_long(&mut h);
    wait_for_pictures(&mut h);
    assert!(matches!(ask(&h).files[0].state, State::Failed(_)));
    assert_eq!(picked(&h, 1), [1, 2, 3]);
}

/// What cannot be cut on a page turns up with its picture, and the list stays
/// where it is.
#[test]
fn pages_that_cannot_be_picked_do_not_move_the_list() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (go, held) = mpsc::channel::<()>();
    let held = Mutex::new(held);
    let mut h = harness_with(&dir, s, |mut app| {
        app.ui.import_ask.hook = Some(Arc::new(move |step: Step<'_>| {
            if matches!(step, Step::Picture(..)) {
                let _ = held.lock().unwrap().recv();
            }
        }));
        app
    });
    // Page 30 repeats too much, page 31 is only a picture, page 32 is empty.
    let saves = b"q ".repeat(flatcraft_import::pdf::MAX_OPEN_SAVES + 1);
    let picture = format!(
        "{PAGE} /Resources << /XObject << /Im0 {} 0 R >> >>",
        3 + 2 * 60
    );
    let mut pages: Vec<(&str, &[u8])> = vec![(PAGE, SQUARE); 60];
    pages[29] = (PAGE, &saves);
    pages[30] = (&picture, b"q 80 0 0 80 10 10 cm /Im0 Do Q");
    pages[31] = (PAGE, b"");
    let image = "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8";
    let file = write(&dir, "a.pdf", pages_pdf(&pages, &[(image, b"\x80")]));
    drop_files(&mut h, &[file]);
    wait_for_long(&mut h);
    let mut place = None;
    for _ in 0..40 {
        place = h
            .query_by_role_and_label(Role::CheckBox, "Page 32")
            .map(|n| n.rect());
        if place.is_some() {
            break;
        }
        h.key_press(Key::ArrowDown);
        h.step();
        h.step();
    }
    let place = place.expect("scrolled there");
    drop(go);
    wait_for_pictures(&mut h);
    let now = h.get_by_role_and_label(Role::CheckBox, "Page 32").rect();
    assert_eq!(now, place, "the list stays");
    let why = |i: usize| {
        let why = ask(&h).files[0].pages()[i].why.as_ref();
        why.expect("it cannot be picked").reason.clone()
    };
    assert!(
        why(29).contains("repeats its parts far too often"),
        "{}",
        why(29)
    );
    assert!(why(30).contains("only pictures"), "{}", why(30));
    assert!(why(31).contains("Nothing on this page"), "{}", why(31));
    assert_says(&h, "57 of 60 picked");
    assert_eq!(field_text(&h, "Pages"), "1-29, 33-60");
    assert!(enabled(&h, "Import 57 pages"));
}

fn rgb(c: egui::Color32) -> [u8; 3] {
    [c.r(), c.g(), c.b()]
}

#[test]
fn the_scroll_bar_and_the_drop_hint_are_seen_in_both_themes() {
    use flatcraft::ui::theme::Tokens;
    use flatcraft_core::colour::contrast_ratio;
    use flatcraft_engine::prefs::Theme;
    for theme in [Theme::Dark, Theme::Light] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        s.lock().unwrap().prefs.theme = theme;
        let t = match theme {
            Theme::Light => Tokens::light(),
            _ => Tokens::dark(),
        };
        let mut h = harness(&dir, s, false);
        h.input_mut().hovered_files.push(Default::default());
        h.step();
        let ink = crate::common::painted(&h)
            .into_iter()
            .find_map(|s| match s {
                egui::Shape::Text(text) if text.galley.text().starts_with("Drop it!") => {
                    Some(text.galley.job.sections[0].format.color)
                }
                _ => None,
            });
        // The lightest thing under it, dimmed.
        let veil = crate::common::painted(&h)
            .into_iter()
            .find_map(|s| match s {
                egui::Shape::Rect(r) if r.rect == h.ctx.content_rect() && r.fill.a() < 255 => {
                    (r.fill.a() > 0).then_some(r.fill)
                }
                _ => None,
            });
        let light = if t.is_dark() {
            t.panel
        } else {
            egui::Color32::WHITE
        };
        let under = light.blend(veil.expect("the window is dimmed"));
        let ratio = contrast_ratio(rgb(ink.expect("the hint")), rgb(under));
        assert!(ratio >= 4.5, "{theme:?}: {ratio}");
        h.input_mut().hovered_files.clear();

        drop_files(&mut h, &[pdf(&dir, "a.pdf", 60)]);
        wait_for_long(&mut h);
        wait_for_pictures(&mut h);
        // Right of the pages, above the buttons.
        let page = h.get_by_role_and_label(Role::CheckBox, "Page 4").rect();
        let foot = dialog_button(&h, TITLE, "Import 60 pages").rect();
        let shapes = crate::common::painted(&h).into_iter();
        let bars = shapes.filter_map(|s| match s {
            egui::Shape::Rect(r)
                if (r.rect.width() - 8.0).abs() < 0.1
                    && r.rect.height() > 20.0
                    && r.rect.left() >= page.right()
                    && r.rect.right() <= foot.right() + 1.0
                    && r.rect.bottom() <= foot.top() =>
            {
                Some((r.rect.height(), r.fill))
            }
            _ => None,
        });
        // The track is as high as the list, the handle is shorter.
        let handle = bars.min_by(|a, b| a.0.total_cmp(&b.0)).expect("a bar");
        let ratio = contrast_ratio(rgb(handle.1), rgb(t.panel));
        assert!(ratio >= 3.0, "{theme:?}: {ratio} {handle:?}");
    }
}

/// The note of an import that landed in another tab counts pages as pages.
#[test]
fn failed_pages_in_another_tab_are_counted_as_pages() {
    let dir = tempfile::tempdir().unwrap();
    let s = used_session(&dir);
    let doc_id = s.lock().unwrap().doc().id();
    let mut h = harness(&dir, s.clone(), false);
    app_mut(&mut h).long.set_runner(move |_, _| {
        Ok(json!({
            "doc_id": doc_id,
            "imported": [1],
            "pages": 1,
            "own_places": [],
            "warnings": [],
            "failed": [
                { "path": "/a/art.pdf", "page": 3, "reason": "/a/art.pdf, page 3: It broke." },
                { "path": "/a/art.pdf", "page": 5, "reason": "/a/art.pdf, page 5: It broke." },
                { "path": "/a/b.svg", "reason": "/a/b.svg: It is gone." },
            ],
        }))
    });
    other_tab(&s);
    app_mut(&mut h).long.push(flatcraft::ui::long::LongJob {
        work: flatcraft::ui::long::Work::ImportPages {
            doc_id: Some(doc_id),
            files: json!([]),
            seen: Vec::new(),
        },
        then: flatcraft::ui::long::Then::ImportToPrepare {
            failed: Vec::new(),
            from: flatcraft::ui::Workspace::Layout,
            again: None,
        },
    });
    wait_for_long(&mut h);
    let said = toasts(&h);
    let text = "2 pages and 1 file could not be imported: art.pdf (pages 3 and 5), b.svg.";
    assert!(said.iter().any(|t| t.contains(text)), "{said:?}");
}

/// Runs `then` on the import's thread after each import of the window, which
/// still waits for its result.
fn after_import(
    app: &mut flatcraft::ui::FlatCraftApp,
    then: impl Fn(&SharedSession, &mut serde_json::Value) + Send + Sync + 'static,
) {
    app.long.set_runner(move |s, work| {
        let mut reply = flatcraft::ui::long::run(s, work)?;
        then(s, &mut reply);
        Ok(reply)
    });
}

/// A long import does not throw back who went on to Prepare meanwhile.
#[test]
fn a_long_import_leaves_the_person_where_they_went() {
    use flatcraft::ui::Workspace;
    for went_on in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let mut h = dropped(&dir, &s, &[pdf(&dir, "a.pdf", 2)]);
        let from = app(&h).ui.workspace;
        assert_ne!(from, Workspace::Prepare);
        let (go, held) = mpsc::channel::<()>();
        let held = Mutex::new(held);
        after_import(app_mut(&mut h), move |_, _| {
            let _ = held.lock().unwrap().recv();
        });
        dialog_button(&h, TITLE, "Import 2 pages").click();
        h.step();
        h.step();
        assert!(app(&h).long.busy());
        if went_on {
            app_mut(&mut h).ui.workspace = Workspace::Prepare;
            h.step();
        }
        drop(go);
        wait_for_long(&mut h);
        assert_eq!(objects(&s), 2);
        let want = match went_on {
            true => Workspace::Prepare,
            false => Workspace::Layout,
        };
        assert_eq!(app(&h).ui.workspace, want);
    }
}

/// The project is closed after the pages landed in it and before the window
/// hears of it.
#[test]
fn nothing_is_said_about_a_project_closed_meanwhile() {
    let dir = tempfile::tempdir().unwrap();
    let s = used_session(&dir);
    let mut h = dropped(&dir, &s, &[pdf(&dir, "a.pdf", 3)]);
    after_import(app_mut(&mut h), |s, reply| {
        other_tab(s);
        let close = json!({ "doc_id": reply["doc_id"], "discard_changes": true });
        let mut s = s.lock().unwrap();
        s.execute("document.close", close, Origin::Agent).unwrap();
    });
    import(&mut h, "Import 3 pages");
    assert_eq!(names_of_all(&s), [Vec::<String>::new()]);
    assert_eq!(toasts(&h), Vec::<String>::new());
}

#[test]
fn an_import_that_was_not_checked_says_so() {
    const NOT_CHECKED: &str = "I could not check the new objects for problems.";
    for elsewhere in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let s = used_session(&dir);
        let mut h = dropped(&dir, &s, &[pdf(&dir, "a.pdf", 2)]);
        after_import(app_mut(&mut h), move |s, reply| {
            let warnings = reply["warnings"].as_array_mut().unwrap();
            warnings.push(NOT_CHECKED.into());
            if elsewhere {
                other_tab(s);
            }
        });
        import(&mut h, "Import 2 pages");
        let said = toasts(&h);
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said.iter().any(|t| t == NOT_CHECKED), "{said:?}");
        assert!(!said.iter().any(|t| t.contains("1 warning")), "{said:?}");
    }
}

// ---------------------------------------------------------------- sizes

const SIZE: &str = "How big is this drawing?";
/// The title when no drawing is left to ask about.
const READY: &str = "Ready to import";

/// A DXF of one closed rectangle; `unit` is its `$INSUNITS`, 4 is mm.
fn dxf_text(unit: Option<u8>, w: f64, h: f64) -> String {
    let unit = unit.map_or(String::new(), |u| format!("9\n$INSUNITS\n70\n{u}\n"));
    format!(
        "0\nSECTION\n2\nHEADER\n{unit}0\nENDSEC\n0\nSECTION\n2\nENTITIES\n\
         0\nLWPOLYLINE\n8\n0\n90\n4\n70\n1\n10\n0\n20\n0\n10\n{w}\n20\n0\n10\n{w}\n20\n{h}\n10\n0\n20\n{h}\n\
         0\nENDSEC\n0\nEOF\n"
    )
}

/// A DXF that does not name its unit.
fn dxf(dir: &tempfile::TempDir, name: &str, w: f64, h: f64) -> PathBuf {
    write(dir, name, dxf_text(None, w, h))
}

fn three_drawings(dir: &tempfile::TempDir) -> [PathBuf; 3] {
    [
        dxf(dir, "bracket.dxf", 120.0, 80.0),
        dxf(dir, "gasket.dxf", 96.0, 64.0),
        dxf(dir, "gear_v2.dxf", 2.5, 2.5),
    ]
}

/// "bracket.dxf: Millimetres" of the sizes to pick.
#[track_caller]
fn choice<'a>(h: &'a AppHarness, name: &'a str) -> egui_kittest::Node<'a> {
    let is = |n: &egui_kittest::Node<'_>| {
        let label = n.accesskit_node().label();
        label.is_some_and(|l| l.starts_with(name))
    };
    (h.query_all_by_role(Role::RadioButton).find(is)).unwrap_or_else(|| panic!("no {name}"))
}

#[track_caller]
fn is_on(h: &AppHarness, name: &str) -> bool {
    choice(h, name).accesskit_node().toggled() == Some(Toggled::True)
}

fn choose(h: &mut AppHarness, name: &str) {
    choice(h, name).click();
    h.run_plan();
}

fn click_in(h: &mut AppHarness, title: &str, name: &str) {
    dialog_button(h, title, name).click();
    h.run_plan();
}

fn import_in(h: &mut AppHarness, title: &str, name: &str) {
    dialog_button(h, title, name).click();
    h.step();
    wait_for_long(h);
}

/// The kept unit of each DXF of the document and its size in mm, rounded.
fn drawings(s: &SharedSession) -> Vec<(serde_json::Value, [i64; 2])> {
    use flatcraft_core::document::Source;
    let s = s.lock().unwrap();
    let objects = s.doc().document.objects.iter();
    let found = objects.filter_map(|o| match &o.source {
        Source::Dxf { unit, .. } => {
            let b = flatcraft_core::geometry::bounds(&o.geometry).unwrap();
            let size = [b.width(), b.height()].map(|v| (v + 1e-6).round() as i64);
            Some((json!(unit), size))
        }
        _ => None,
    });
    found.collect()
}

fn doc_ids(s: &SharedSession) -> Vec<u64> {
    let s = s.lock().unwrap();
    s.doc().document.objects.iter().map(|o| o.id.0).collect()
}

#[test]
fn a_known_unit_asks_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let looked: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
    let seen = Arc::clone(&looked);
    let mut h = harness_with(&dir, s.clone(), |mut app| {
        app.ui.import_ask.hook = Some(Arc::new(move |step: Step<'_>| {
            if let Step::Look(path) = step {
                seen.lock().unwrap().push(path.to_path_buf());
            }
        }));
        app
    });
    let known = write(&dir, "known.dxf", dxf_text(Some(4), 120.0, 80.0));
    let inches = write(&dir, "inches.dxf", dxf_text(Some(1), 2.0, 1.0));
    drop_files(&mut h, &[known.clone(), inches.clone()]);
    wait_for_long(&mut h);
    assert!(!is_open(&h));
    assert_eq!(*looked.lock().unwrap(), [known, inches], "on the thread");
    let none = serde_json::Value::Null;
    assert_eq!(
        drawings(&s),
        [(none.clone(), [120, 80]), (none, [51, 25])],
        "as the files say"
    );
}

/// Alone it is a notice as before, whatever is wrong with it.
#[test]
fn a_drawing_that_cannot_be_read_alone_is_a_notice() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let h = dropped(&dir, &s, &[write(&dir, "broken.dxf", "no drawing")]);
    assert!(!is_open(&h));
    let said = toasts(&h);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].starts_with("FlatCraft cannot read broken.dxf. | "),
        "{said:?}"
    );
}

#[test]
fn one_drawing() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let undo = undo_len(&s);
    let file = dxf(&dir, "bracket.dxf", 120.0, 80.0);
    let mut h = dropped(&dir, &s, std::slice::from_ref(&file));
    for text in [
        SIZE,
        "The file does not say if it was drawn in millimetres or inches.",
        "Millimetres",
        "120 x 80 mm (4.72 x 3.15 in)",
        "Inches",
        "120 x 80 in (3048 x 2032 mm)",
        "Larger than your mat",
        "bracket.dxf",
    ] {
        let all = painted_texts(&h);
        assert!(all.iter().any(|t| t == text), "{text}: {all:#?}");
    }
    assert!(is_on(&h, "bracket.dxf: Millimetres"));
    assert!(!is_on(&h, "bracket.dxf: Inches"));
    assert_eq!(objects(&s), 0);
    import_in(&mut h, SIZE, "Import");
    assert!(!is_open(&h));
    assert_eq!(names(&s), ["bracket"]);
    assert_eq!(drawings(&s), [(json!("mm"), [120, 80])]);
    assert_eq!(undo_len(&s), undo + 1);
    assert_eq!(toasts(&h), Vec::<String>::new());

    // The answer is kept: reading the file again does not ask.
    std::fs::write(&file, dxf_text(None, 130.0, 80.0)).unwrap();
    let ids = json!({ "ids": doc_ids(&s) });
    s.lock()
        .unwrap()
        .execute("object.reload", ids, Origin::User)
        .unwrap();
    assert_eq!(drawings(&s), [(json!("mm"), [130, 80])]);
}

#[test]
fn several_drawings() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let undo = undo_len(&s);
    let title = "How big are these 3 drawings?";
    let mut h = dropped(&dir, &s, &three_drawings(&dir));
    for text in [
        title,
        "These files do not say if they were drawn in millimetres or inches. FlatCraft picked what fits your mat.",
        "Millimetres",
        "Inches",
        "120 x 80 mm",
        "(4.72 x 3.15 in)",
        "120 x 80 in",
        "(3048 x 2032 mm)",
        "2.5 x 2.5 mm",
        "(0.1 x 0.1 in)",
        "2.5 x 2.5 in",
        "gear_v2.dxf",
    ] {
        let all = painted_texts(&h);
        assert!(all.iter().any(|t| t == text), "{text}: {all:#?}");
    }
    choose(&mut h, "gasket.dxf: Inches");
    import_in(&mut h, title, "Import 3 files");
    assert_eq!(names(&s), ["bracket", "gasket", "gear_v2"]);
    let inch = 25.4_f64;
    let gasket = [96.0 * inch, 64.0 * inch].map(|v| v.round() as i64);
    assert_eq!(
        drawings(&s),
        [
            (json!("mm"), [120, 80]),
            (json!("in"), gasket),
            (json!("in"), [64, 64])
        ]
    );
    assert_eq!(undo_len(&s), undo + 1);
    let said = toasts(&h);
    assert!(
        said[0].starts_with(
            "3 files imported side by side | Do they belong on top of each other, like one file per colour?"
        ),
        "{said:?}"
    );
}

#[test]
fn the_likely_one_is_picked_and_the_other_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let h = dropped(&dir, &s, &three_drawings(&dir));
    for (name, on) in [
        ("bracket.dxf: Millimetres", true),
        ("bracket.dxf: Inches", false),
        ("gear_v2.dxf: Millimetres", false),
        ("gear_v2.dxf: Inches", true),
    ] {
        assert_eq!(is_on(&h, name), on, "{name}");
    }
    let name = |start: &str| choice(&h, start).accesskit_node().label().unwrap();
    assert_eq!(
        name("bracket.dxf: Inches"),
        "bracket.dxf: Inches, 120 x 80 in (3048 x 2032 mm). Larger than your mat"
    );
    assert_eq!(
        name("gear_v2.dxf: Millimetres"),
        "gear_v2.dxf: Millimetres, 2.5 x 2.5 mm (0.1 x 0.1 in). Very small"
    );
    assert_eq!(
        name("gear_v2.dxf: Inches"),
        "gear_v2.dxf: Inches, 2.5 x 2.5 in (64 x 64 mm)"
    );
}

/// On a roll it is the roll, and in a project that does not exist yet
/// nothing is said about a mat.
#[test]
fn the_reason_names_what_is_there() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    for (id, params) in [
        ("job.set_plotter", json!({ "id": "jinka-xl-pro-1351" })),
        ("job.set_media", json!({ "id": "roll" })),
    ] {
        let mut s = s.lock().unwrap();
        s.execute(id, params, Origin::User).unwrap();
    }
    let h = dropped(&dir, &s, &three_drawings(&dir));
    assert_says(&h, "Larger than your roll");
    assert_says(&h, "FlatCraft picked what fits your roll.");
    drop(h);

    let picker = FakePicker::choosing(three_drawings(&dir));
    let mut h = harness_with(&dir, used_session(&dir), |app| app.with_file_picker(picker));
    app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Home;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Import design...")
        .click();
    h.step();
    wait_for_long(&mut h);
    assert!(is_open(&h));
    assert_says(&h, "FlatCraft picked the more likely size.");
    let all = painted_texts(&h);
    assert!(!all.iter().any(|t| t.contains("your mat")), "{all:#?}");
}

#[test]
fn use_for_all() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let title = "How big are these 3 drawings?";
    let mut h = dropped(&dir, &s, &three_drawings(&dir));
    let units = |h: &AppHarness| {
        ["bracket", "gasket", "gear_v2"].map(|n| is_on(h, &format!("{n}.dxf: Inches")))
    };
    click_in(&mut h, title, "Use inches for all");
    assert_eq!(units(&h), [true; 3]);
    choose(&mut h, "gasket.dxf: Millimetres");
    assert_eq!(units(&h), [true, false, true], "one can still be changed");
    click_in(&mut h, title, "Use millimetres for all");
    assert_eq!(units(&h), [false; 3]);
    import_in(&mut h, title, "Import 3 files");
    let mm = json!("mm");
    assert!(drawings(&s).iter().all(|(unit, _)| *unit == mm));
}

/// `n` drawings, every fifth one small enough for inches.
fn many_drawings(dir: &tempfile::TempDir, n: usize) -> Vec<PathBuf> {
    let side = |i: usize| if i % 5 == 4 { 2.5 } else { 40.0 + i as f64 };
    (0..n)
        .map(|i| dxf(dir, &format!("part-{i:03}.dxf"), side(i), side(i)))
        .collect()
}

#[test]
fn counts_in_the_head() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let title = "How big are these 36 drawings?";
    let mut h = dropped(&dir, &s, &many_drawings(&dir, 36));
    assert_says(&h, title);
    assert_says(&h, "Millimetres \u{b7} 29");
    assert_says(&h, "Inches \u{b7} 7");
    // Low rows have both sizes on one line.
    assert_says(&h, "40 x 40 mm (1.57 x 1.57 in)");
    choose(&mut h, "part-000.dxf: Inches");
    assert_says(&h, "Millimetres \u{b7} 28");
    assert_says(&h, "Inches \u{b7} 8");
    // Also those that are not in sight.
    click_in(&mut h, title, "Use inches for all");
    assert_says(&h, "Millimetres \u{b7} 0");
    assert_says(&h, "Inches \u{b7} 36");
    assert!(
        !dialog_button(&h, title, "Import 36 files")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn rows_get_lower_above_three() {
    let row = |n: usize| {
        let dir = tempfile::tempdir().unwrap();
        let h = dropped(&dir, &session(&dir), &many_drawings(&dir, n));
        let at = |i: usize| choice(&h, &format!("part-{i:03}.dxf: Inches")).rect();
        (at(0).height(), at(1).top() - at(0).top())
    };
    let (three, four, many) = (row(3), row(4), row(36));
    assert!(four.0 < three.0 && four.1 < three.1, "{three:?} {four:?}");
    assert_eq!(four, many);
}

/// A drop with both: two windows, one import, one undo step.
#[test]
fn pages_first_then_sizes() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let undo = undo_len(&s);
    let files = [
        dxf(&dir, "bracket.dxf", 120.0, 80.0),
        pdf(&dir, "a.pdf", 3),
        svg(&dir, "b.svg"),
        dxf(&dir, "gear.dxf", 2.5, 2.5),
    ];
    let title = "How big are these 2 drawings?";
    let mut h = dropped(&dir, &s, &files);
    assert_says(&h, TITLE);
    assert_says(
        &h,
        "1 more file comes in with them. After that I ask how big 2 drawings are.",
    );
    click_page(&mut h, "Page 2");
    click(&mut h, "Next");
    assert!(is_open(&h));
    assert_eq!(objects(&s), 0, "nothing is imported in between");
    assert_says(&h, title);
    assert_says(&h, "2 pages and 1 file come in with them.");
    choose(&mut h, "gear.dxf: Millimetres");
    import_in(&mut h, title, "Import 2 pages and 3 files");
    assert!(!is_open(&h));
    assert_eq!(
        names(&s),
        ["bracket", "a - page 1", "a - page 3", "b", "gear"]
    );
    assert_eq!(
        drawings(&s),
        [(json!("mm"), [120, 80]), (json!("mm"), [3, 3])]
    );
    assert_eq!(undo_len(&s), undo + 1);
    let said = toasts(&h);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].starts_with("2 pages and 3 files imported side by side"),
        "{said:?}"
    );
}

/// The second click of a double click on Next does not answer the next
/// question, whose button lies in the same place.
#[test]
fn a_double_click_answers_one_window() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut files = many_drawings(&dir, 36);
    files.push(pdf(&dir, "a.pdf", 60));
    let mut h = dropped(&dir, &s, &files);
    let at = dialog_button(&h, TITLE, "Next").rect().center();
    let delay = |h: &AppHarness, delay: f64| {
        let set = |o: &mut egui::Options| o.input_options.max_double_click_delay = delay;
        h.ctx.options_mut(set);
    };
    // A frame of the test takes longer than two clicks.
    delay(&h, 60.0);
    click_at(&mut h, at);
    let title = "How big are these 36 drawings?";
    let import = dialog_button(&h, title, "Import 60 pages and 36 files").rect();
    assert!(import.contains(at), "{at:?} in {import:?}");
    click_at(&mut h, at);
    wait_for_long(&mut h);
    assert!(is_open(&h));
    assert_eq!(objects(&s), 0);
}

#[test]
fn cancel_of_the_sizes_imports_no_page_either() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let undo = undo_len(&s);
    let files = [pdf(&dir, "a.pdf", 2), dxf(&dir, "b.dxf", 120.0, 80.0)];
    let mut h = dropped(&dir, &s, &files);
    // By key: one Enter answers one window.
    h.key_press(Key::Enter);
    h.run_plan();
    assert_says(&h, SIZE);
    assert_eq!(objects(&s), 0);
    click_in(&mut h, SIZE, "Cancel");
    wait_for_long(&mut h);
    assert!(app(&h).ui.import_ask.current.is_none());
    assert_eq!((objects(&s), undo_len(&s)), (0, undo));
}

#[test]
fn sizes_by_key() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let title = "How big are these 3 drawings?";
    let mut h = dropped(&dir, &s, &three_drawings(&dir));
    let key = |h: &mut AppHarness, key: Key| {
        h.key_press(key);
        h.run_plan();
    };
    let says = |h: &AppHarness, text: &str| {
        let text = format!("Sizes of the drawings. {text}");
        let node = h.query_by_role_and_label(Role::Group, &text);
        assert!(node.is_some(), "{text}");
    };
    says(
        &h,
        "bracket.dxf, 120 x 80 mm (4.72 x 3.15 in), millimetres picked",
    );
    key(&mut h, Key::ArrowDown);
    key(&mut h, Key::ArrowRight);
    says(&h, "gasket.dxf, 96 x 64 in (2438 x 1626 mm), inches picked");
    key(&mut h, Key::End);
    key(&mut h, Key::Space);
    assert!(is_on(&h, "gear_v2.dxf: Millimetres"));
    key(&mut h, Key::ArrowUp);
    key(&mut h, Key::ArrowLeft);
    assert!(is_on(&h, "gasket.dxf: Millimetres"));
    key(&mut h, Key::Home);
    says(
        &h,
        "bracket.dxf, 120 x 80 mm (4.72 x 3.15 in), millimetres picked",
    );
    // A button that has the keyboard keeps its keys.
    dialog_button(&h, title, "Use inches for all").focus();
    h.run_plan();
    key(&mut h, Key::Enter);
    assert!(is_open(&h) && is_on(&h, "bracket.dxf: Inches"));
    choose(&mut h, "bracket.dxf: Millimetres");
    h.key_press(Key::Enter);
    h.step();
    wait_for_long(&mut h);
    let units: Vec<_> = drawings(&s).into_iter().map(|(unit, _)| unit).collect();
    assert_eq!(units, [json!("mm"), json!("in"), json!("in")]);

    // The two sizes of one drawing lie on each other.
    drop_files(&mut h, &[dxf(&dir, "one.dxf", 100.0, 50.0)]);
    wait_for_long(&mut h);
    key(&mut h, Key::ArrowDown);
    assert!(is_on(&h, "one.dxf: Inches"));
    key(&mut h, Key::ArrowUp);
    assert!(is_on(&h, "one.dxf: Millimetres"));
    key(&mut h, Key::Escape);
    assert!(!is_open(&h));
    assert_eq!(objects(&s), 3);
}

#[test]
fn the_heads_of_the_sizes_stay_in_sight() {
    for size in [[900.0, 600.0], [1400.0, 900.0]] {
        for n in [1, 3, 36, 300] {
            let dir = tempfile::tempdir().unwrap();
            let s = session(&dir);
            let mut h = harness_sized(&dir, s, size, 4, |app| app);
            drop_files(&mut h, &many_drawings(&dir, n));
            wait_for_long(&mut h);
            wait_for_pictures(&mut h);
            let title = match n {
                1 => SIZE.to_string(),
                n => format!("How big are these {n} drawings?"),
            };
            let import = match n {
                1 => "Import".to_string(),
                n => format!("Import {n} files"),
            };
            let what = format!("{n} drawings at {size:?}");
            let screen = h.ctx.content_rect();
            let foot = dialog_button(&h, &title, &import).rect();
            let cancel = dialog_button(&h, &title, "Cancel").rect();
            let mut heads = vec![h.get_by_label(&title).rect()];
            if n > 1 {
                heads.push(dialog_button(&h, &title, "Use inches for all").rect());
            }
            let first = choice(&h, "part-000.dxf: Inches").rect();
            for r in [&heads[..], &[foot, cancel, first]].concat() {
                assert!(screen.contains_rect(r), "{what}: {r:?}");
            }
            for head in &heads {
                assert!(head.bottom() <= first.top(), "{what}");
            }
            assert!(first.bottom() <= foot.top(), "{what}");
            h.key_press(Key::End);
            h.step();
            wait_for_pictures(&mut h);
            let last = format!("part-{:03}.dxf: Inches", n - 1);
            let last = choice(&h, &last).rect();
            assert!(last.bottom() <= foot.top() + 1.0, "{what}");
            assert_eq!(h.get_by_label(&title).rect(), heads[0], "{what}");
        }
    }
}

#[test]
fn only_drawings_in_sight_are_drawn() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let drawn: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
    let seen = Arc::clone(&drawn);
    let mut h = harness_with(&dir, s, |mut app| {
        app.ui.import_ask.hook = Some(Arc::new(move |step: Step<'_>| {
            if let Step::Picture(path, Entry::Drawing(_)) = step {
                seen.lock().unwrap().push(path.to_path_buf());
            }
        }));
        app
    });
    let files = many_drawings(&dir, 100);
    drop_files(&mut h, &files);
    wait_for_long(&mut h);
    wait_for_pictures(&mut h);
    let first = drawn.lock().unwrap().clone();
    assert!(first.contains(&files[0]), "{first:?}");
    assert!((5..=20).contains(&first.len()), "{}", first.len());
    // The other size is the same picture.
    choose(&mut h, "part-000.dxf: Inches");
    wait_for_pictures(&mut h);
    assert_eq!(drawn.lock().unwrap().len(), first.len());
    h.key_press(Key::End);
    h.step();
    wait_for_pictures(&mut h);
    let all = drawn.lock().unwrap().clone();
    assert!(all.contains(&files[99]) && !all.contains(&files[50]));
}

/// A file that cannot be read stands between the others with its reason.
#[test]
fn a_failed_file_stands_among_the_drawings() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let files = [
        dxf(&dir, "a.dxf", 120.0, 80.0),
        write(&dir, "broken.dxf", "no drawing"),
        write(&dir, "known.dxf", dxf_text(Some(4), 30.0, 20.0)),
    ];
    let mut h = dropped(&dir, &s, &files);
    let State::Failed(why) = &ask(&h).files[1].state else {
        panic!("broken.dxf can be read");
    };
    assert_says(&h, SIZE);
    assert_says(&h, "broken.dxf");
    assert_says(&h, &why.clone());
    assert_says(
        &h,
        "1 more file comes in with it. 1 file cannot be read and stays out.",
    );
    // The keyboard gets there, and a screen reader hears the reason.
    let why = why.clone();
    let row = format!("broken.dxf, cannot be read: {why}");
    assert!(h.query_by_role_and_label(Role::Image, &row).is_some());
    h.key_press(Key::ArrowDown);
    h.run_plan();
    let list = format!("Sizes of the drawings. {row}");
    assert!(h.query_by_role_and_label(Role::Group, &list).is_some());
    for key in [Key::ArrowRight, Key::Space] {
        h.key_press(key);
        h.run_plan();
    }
    assert!(is_on(&h, "a.dxf: Millimetres"), "nothing to pick there");
    import_in(&mut h, SIZE, "Import 2 files");
    assert_eq!(names(&s), ["a", "known"]);
    let said = toasts(&h);
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].matches("broken.dxf").count(), 1, "{said:?}");
    assert!(
        said[0].contains("FlatCraft cannot read broken.dxf."),
        "{said:?}"
    );
}

#[test]
fn a_drawing_whose_picture_breaks_can_be_imported() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_with(&dir, s.clone(), |mut app| {
        app.ui.import_ask.hook = Some(Arc::new(|step: Step<'_>| {
            if matches!(step, Step::Picture(..)) {
                panic!("test: drawing breaks");
            }
        }));
        app
    });
    drop_files(&mut h, &[dxf(&dir, "a.dxf", 120.0, 80.0)]);
    wait_for_long(&mut h);
    wait_for_pictures(&mut h);
    assert_says(&h, "No picture");
    import_in(&mut h, SIZE, "Import");
    assert_eq!(names(&s), ["a"]);
}

/// Nothing is imported until the next click, and what was picked stays when
/// the drawing is as big as before.
#[test]
fn a_drawing_changed_meanwhile_is_said() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let files = three_drawings(&dir);
    let title = "How big are these 3 drawings?";
    let mut h = dropped(&dir, &s, &files);
    choose(&mut h, "bracket.dxf: Inches");
    choose(&mut h, "gasket.dxf: Inches");
    // The first one has a line more in its head, the second one is smaller.
    let same = format!("999\nsaved again\n{}", dxf_text(None, 120.0, 80.0));
    std::fs::write(&files[0], same).unwrap();
    std::fs::write(&files[1], dxf_text(None, 9.5, 64.0)).unwrap();
    std::fs::remove_file(&files[2]).unwrap();
    import_in(&mut h, title, "Import 3 files");
    wait_until(&mut h, |app| {
        let ask = app.ui.import_ask.current.as_ref();
        ask.is_some_and(|a| a.blocked().is_some())
    });
    assert_eq!(objects(&s), 0);
    assert_says(
        &h,
        "bracket.dxf, gasket.dxf, gear_v2.dxf have changed or are gone. I looked at them again and imported nothing yet. Check the sizes, then click Import once more.",
    );
    assert_says(&h, "The file was not found.");
    assert!(is_on(&h, "bracket.dxf: Inches"));
    assert!(is_on(&h, "gasket.dxf: Millimetres"), "another drawing");
    import_in(&mut h, "How big are these 2 drawings?", "Import 2 files");
    assert_eq!(names(&s), ["bracket", "gasket"]);
}

/// The pages changed while the sizes were asked for: they have to be picked
/// again.
#[test]
fn changed_pages_are_asked_about_again() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = pdf(&dir, "a.pdf", 3);
    let files = [a.clone(), dxf(&dir, "b.dxf", 120.0, 80.0)];
    let mut h = dropped(&dir, &s, &files);
    click_page(&mut h, "Page 2");
    click(&mut h, "Next");
    std::fs::write(&a, pages_pdf(&[(PAGE, SQUARE); 5], &[])).unwrap();
    import_in(&mut h, SIZE, "Import 2 pages and 1 file");
    wait_until(&mut h, |app| {
        let ask = app.ui.import_ask.current.as_ref();
        ask.is_some_and(|a| a.blocked().is_some())
    });
    assert_eq!(objects(&s), 0);
    assert_says(&h, TITLE);
    assert_says(&h, "a.pdf has changed or is gone.");
    assert_says(&h, "then click Next once more.");
    assert_eq!(picked(&h, 0), [1, 2, 3, 4, 5]);
    click(&mut h, "Next");
    import_in(&mut h, SIZE, "Import 5 pages and 1 file");
    assert_eq!(objects(&s), 6);
}

/// The files named their unit as they were looked at, and do not any more as
/// they are imported.
#[test]
fn a_unit_gone_at_the_import_is_asked_for() {
    for several in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let file = write(&dir, "a.dxf", dxf_text(Some(4), 120.0, 80.0));
        let mut files = vec![file.clone()];
        if several {
            files.push(svg(&dir, "b.svg"));
        }
        let mut h = harness(&dir, s.clone(), false);
        let first = std::sync::atomic::AtomicBool::new(true);
        app_mut(&mut h).long.set_runner(move |s, work| {
            if first.swap(false, std::sync::atomic::Ordering::Relaxed) {
                std::fs::write(&file, dxf_text(None, 120.0, 80.0)).unwrap();
            }
            flatcraft::ui::long::run(s, work)
        });
        drop_files(&mut h, &files);
        wait_for_long(&mut h);
        assert!(is_open(&h), "{:?}", toasts(&h));
        assert_says(&h, SIZE);
        assert_eq!(toasts(&h), Vec::<String>::new(), "no sentence for agents");
        assert_eq!(objects(&s), usize::from(several));
        import_in(&mut h, SIZE, "Import");
        assert_eq!(drawings(&s), [(json!("mm"), [120, 80])]);
    }
}

#[test]
fn drawings_land_where_they_were_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let s = used_session(&dir);
    let mut h = dropped(&dir, &s, &[dxf(&dir, "a.dxf", 120.0, 80.0)]);
    other_tab(&s);
    h.run_plan();
    import_in(&mut h, SIZE, "Import");
    let all = ["old", "a"].map(String::from);
    assert_eq!(names_of_all(&s), [all.to_vec(), vec![]]);
}

/// Beginners read on the cards why FlatCraft has to ask.
#[test]
fn the_cards_say_why_it_asks() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = dropped(&dir, &s, &[dxf(&dir, "bracket.dxf", 120.0, 80.0)]);
    choice(&h, "bracket.dxf: Inches").hover();
    h.run_plan();
    assert_says(&h, "It would not fit on your mat");
    // The rest waits a moment, a screen reader has it at once.
    let why = "The file does not say if its numbers are millimetres or inches.";
    assert!(h.query_by_label_contains(why).is_some());
    for (button, text) in [
        ("Import", "Imports the drawing in the size you picked."),
        ("Cancel", "Closes this window and imports nothing."),
    ] {
        dialog_button(&h, SIZE, button).hover();
        h.run_plan();
        assert_says(&h, text);
    }
}

/// The hover card of the size `name` of a drawing of `w` x `h`, on the 12x12
/// mat or on a roll.
fn size_card(roll: bool, w: f64, h: f64, name: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    if roll {
        for (id, params) in [
            ("job.set_plotter", json!({ "id": "jinka-xl-pro-1351" })),
            ("job.set_media", json!({ "id": "roll" })),
        ] {
            let mut s = s.lock().unwrap();
            s.execute(id, params, Origin::User).unwrap();
        }
    }
    let mut h = dropped(&dir, &s, &[dxf(&dir, "a.dxf", w, h)]);
    choice(&h, &format!("a.dxf: {name}")).hover();
    h.run_plan();
    // All of it, as a screen reader has it.
    let card = h.get_by_label_contains("Imports the drawing as");
    let card = card.accesskit_node();
    card.label().or(card.value()).expect("a text")
}

/// With something against both sizes, none of the cards calls its size the
/// wrong one: FlatCraft picked one of them.
#[test]
fn no_card_advises_against_the_picked_size() {
    let wrong = "probably the wrong one";
    for (roll, w, h, fact, help) in [
        (
            false,
            400.0,
            330.0,
            "It does not fit on your mat.",
            "make it smaller after the import, or cut it on a larger mat",
        ),
        (
            true,
            5000.0,
            90000.0,
            "It is wider or longer than your roll.",
            "inches. You can make it smaller after the import. The wrong one",
        ),
        (
            false,
            0.1,
            0.1,
            "under 5 mm on its longer side",
            "make it larger after the import",
        ),
    ] {
        for name in ["Millimetres", "Inches"] {
            let card = size_card(roll, w, h, name);
            assert!(card.contains(fact) && card.contains(help), "{name}: {card}");
            assert!(!card.contains(wrong), "{name}: {card}");
        }
    }
    // Nothing is against the other one.
    assert!(size_card(false, 120.0, 80.0, "Inches").contains(wrong));
    assert!(size_card(false, 2.5, 2.5, "Millimetres").contains(wrong));
    assert!(!size_card(false, 120.0, 80.0, "Millimetres").contains(wrong));
}

/// Far below the fold: the head counts it and the notice names it.
#[test]
fn a_failed_file_out_of_sight_is_said() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut files = many_drawings(&dir, 36);
    files.push(write(&dir, "broken.dxf", "no drawing"));
    files.push(write(&dir, "worse.dxf", "no drawing"));
    let title = "How big are these 36 drawings?";
    let mut h = dropped(&dir, &s, &files);
    assert!(!painted_texts(&h).iter().any(|t| t == "broken.dxf"));
    assert_says(&h, "2 files cannot be read and stay out.");
    h.key_press(Key::End);
    h.run_plan();
    assert_says(&h, "worse.dxf");
    import_in(&mut h, title, "Import 36 files");
    let said = toasts(&h);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains("Could not import broken.dxf, worse.dxf."),
        "{said:?}"
    );
}

/// The same in the window for the pages.
#[test]
fn a_failed_file_among_pages_is_said() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let files = [
        pdf(&dir, "a.pdf", 2),
        write(&dir, "broken.pdf", b"%PDF-1.4 broken"),
        pdf(&dir, "c.pdf", 2),
    ];
    let mut h = dropped(&dir, &s, &files);
    assert_says(&h, "1 file cannot be read and stays out.");
    let State::Failed(why) = &ask(&h).files[1].state else {
        panic!("broken.pdf can be read");
    };
    let broken = format!("broken.pdf, cannot be read: {why}");
    let mut goes = |key: Key, text: &str| {
        h.key_press(key);
        h.run_plan();
        let text = format!("Pages of the files. {text}");
        let list = h.query_by_role_and_label(Role::Group, &text);
        assert!(list.is_some(), "{key:?}: {text}");
    };
    goes(Key::ArrowRight, "Page 2 of a.pdf, picked");
    goes(Key::ArrowRight, &broken);
    goes(Key::Space, &broken);
    goes(Key::ArrowRight, "Page 1 of c.pdf, picked");
    goes(Key::ArrowLeft, &broken);
    goes(Key::ArrowLeft, "Page 2 of a.pdf, picked");
    goes(Key::ArrowDown, &broken);
    goes(Key::ArrowDown, "Page 1 of c.pdf, picked");
    import(&mut h, "Import 4 pages");
    let said = toasts(&h);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains("FlatCraft cannot read broken.pdf."),
        "{said:?}"
    );
}

/// Pages and files in one import: the notice speaks of both.
#[test]
fn the_way_back_speaks_of_pages_and_files() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = dropped(&dir, &s, &[pdf(&dir, "a.pdf", 2), svg(&dir, "b.svg")]);
    import(&mut h, "Import 2 pages and 1 file");
    let toast = &app(&h).ui.toasts[0];
    assert_eq!(
        toast.detail.as_deref(),
        Some(
            "Do they belong on top of each other, like one page or file per colour? Put them back where their files have them."
        )
    );
    let card = toast.action.as_ref().unwrap().card();
    assert!(card.contains("everything stays imported"), "{card}");
}

/// The last drawing names its unit by the time of the click.
#[test]
fn a_unit_gained_meanwhile_leaves_nothing_to_ask() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let file = dxf(&dir, "a.dxf", 120.0, 80.0);
    let mut h = dropped(&dir, &s, std::slice::from_ref(&file));
    std::fs::write(&file, dxf_text(Some(4), 120.0, 80.0)).unwrap();
    import_in(&mut h, SIZE, "Import");
    wait_until(&mut h, |app| {
        let ask = app.ui.import_ask.current.as_ref();
        ask.is_some_and(|a| a.blocked().is_some())
    });
    assert_eq!(objects(&s), 0);
    assert_says(
        &h,
        "There are no drawings to ask about any more. 1 file comes in.",
    );
    assert_says(&h, READY);
    assert_says(&h, "imported nothing yet. Click Import once more.");
    let all = painted_texts(&h);
    for text in [
        "with them",
        "Check the sizes",
        "Use for all",
        "Inches",
        "How big",
    ] {
        assert!(!all.iter().any(|t| t.contains(text)), "{text}: {all:#?}");
    }
    import_in(&mut h, READY, "Import 1 file");
    assert_eq!(names(&s), ["a"]);
}

/// Pages can be left, but not picked again, in the window for the sizes.
#[test]
fn nothing_left_among_the_sizes_is_said() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let b = dxf(&dir, "b.dxf", 120.0, 80.0);
    let mut h = dropped(&dir, &s, &[pdf(&dir, "a.pdf", 2), b.clone()]);
    click(&mut h, "None");
    click(&mut h, "Next");
    std::fs::remove_file(&b).unwrap();
    import_in(&mut h, SIZE, "Import");
    wait_until(&mut h, |app| {
        let ask = app.ui.import_ask.current.as_ref();
        ask.and_then(|a| a.blocked())
            .is_some_and(|why| why.contains("again"))
    });
    assert_says(&h, "There is nothing here that I can import.");
    assert_says(&h, "Nothing to import");
    let all = painted_texts(&h);
    for text in ["once more", "How big", READY] {
        assert!(!all.iter().any(|t| t.contains(text)), "{text}: {all:#?}");
    }
}

/// The keyboard begins where something can be picked, not on a file that
/// cannot be read. The arrows get there.
#[test]
fn the_keyboard_begins_behind_a_broken_file() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let is = |h: &AppHarness, text: &str| {
        let list = |n: &egui_kittest::Node<'_>| {
            let label = n.accesskit_node().label();
            label.is_some_and(|l| l.starts_with(text))
        };
        assert!(h.query_all_by_role(Role::Group).any(|n| list(&n)), "{text}");
    };
    let files = [
        write(&dir, "broken.pdf", b"%PDF-1.4 broken"),
        pdf(&dir, "a.pdf", 2),
    ];
    let mut h = dropped(&dir, &s, &files);
    is(&h, "Pages of the files. Page 1 of a.pdf, picked");
    h.key_press(Key::Space);
    h.run_plan();
    assert_eq!(picked(&h, 1), [2]);
    h.key_press(Key::ArrowUp);
    h.run_plan();
    is(&h, "Pages of the files. broken.pdf, cannot be read");
    click(&mut h, "Cancel");

    let files = [
        write(&dir, "broken.dxf", "no drawing"),
        dxf(&dir, "a.dxf", 120.0, 80.0),
    ];
    drop_files(&mut h, &files);
    wait_for_long(&mut h);
    wait_for_pictures(&mut h);
    is(&h, "Sizes of the drawings. a.dxf, 120 x 80 mm");
    h.key_press(Key::ArrowUp);
    h.run_plan();
    is(&h, "Sizes of the drawings. broken.dxf, cannot be read");
}

/// What comes after the pages stands beside them, the files that stay out
/// come last.
#[test]
fn what_stays_out_is_said_last() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let files = [
        pdf(&dir, "a.pdf", 2),
        write(&dir, "broken.pdf", b"%PDF-1.4 broken"),
        dxf(&dir, "b.dxf", 120.0, 80.0),
    ];
    let h = dropped(&dir, &s, &files);
    assert_says(
        &h,
        "side by side on your mat. After that I ask how big 1 drawing is. 1 file cannot be read and stays out.",
    );
}

/// The fields of the files end where the pages and the buttons above them do,
/// whether the list scrolls or not.
#[test]
fn the_fields_end_where_the_pages_do() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    for pages in [2, 40] {
        let files = [pdf(&dir, "a.pdf", pages), pdf(&dir, "b.pdf", 2)];
        let h = dropped(&dir, &s, &files);
        let field = h.get_by_role_and_label(Role::TextInput, "Pages of a.pdf");
        let none = dialog_button(&h, TITLE, "None");
        let [field, none] = [field, none].map(|n| n.rect().right());
        assert!((field - none).abs() < 0.5, "{pages}: {field} {none}");
    }
}

/// Waits until no file is looked at again and nobody waits for one.
fn wait_for_looks(h: &mut AppHarness, until: impl Fn(&ImportAsk) -> bool) {
    wait_until(h, |app| {
        !(app.ui.import_ask.current.as_ref()).is_some_and(|a| a.blocked().is_none() && until(a))
    });
}

/// An app saves by deleting the file and writing it again, while the
/// pictures are drawn: the picks come back with the file.
#[test]
fn a_file_away_for_a_moment_keeps_its_picks() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, b) = (pdf(&dir, "a.pdf", 3), dxf(&dir, "b.dxf", 120.0, 80.0));
    let bytes = [&a, &b].map(|p| std::fs::read(p).unwrap());
    let away = Arc::new(AtomicBool::new(false));
    let (gone, files) = (Arc::clone(&away), [a.clone(), b.clone()]);
    let mut h = harness_with(&dir, s.clone(), move |mut app| {
        app.ui.import_ask.hook = Some(Arc::new(move |step: Step<'_>| {
            if let Step::Picture(path, _) = step
                && files.iter().any(|f| f == path)
                && gone.load(Ordering::Relaxed)
            {
                let _ = std::fs::remove_file(path);
            }
        }));
        app
    });
    drop_files(&mut h, &[a.clone(), b.clone()]);
    wait_for_long(&mut h);
    wait_for_pictures(&mut h);
    click_page(&mut h, "Page 2");
    // The pictures are drawn anew for another scale.
    away.store(true, Ordering::Relaxed);
    h.set_pixels_per_point(1.5);
    h.step();
    wait_until(&mut h, |app| {
        let ask = app.ui.import_ask.current.as_ref().unwrap();
        !matches!(ask.files[0].state, State::Failed(_))
    });
    let State::Failed(why) = &ask(&h).files[0].state else {
        panic!("it is gone");
    };
    assert_eq!(why, "The file was not found.");
    assert!(ask(&h).files[0].pages().is_empty());
    away.store(false, Ordering::Relaxed);
    std::fs::write(&a, &bytes[0]).unwrap();
    wait_for_looks(&mut h, |a| !a.files[0].pages().is_empty());
    wait_for_pictures(&mut h);
    assert_eq!(picked(&h, 0), [1, 3]);
    assert_says(&h, "a.pdf has changed or is gone.");

    // The same for a drawing and its unit.
    click(&mut h, "Next");
    wait_for_pictures(&mut h);
    choose(&mut h, "b.dxf: Inches");
    away.store(true, Ordering::Relaxed);
    h.set_pixels_per_point(1.0);
    h.step();
    wait_until(&mut h, |app| {
        let ask = app.ui.import_ask.current.as_ref().unwrap();
        !matches!(ask.files[1].state, State::Failed(_))
    });
    away.store(false, Ordering::Relaxed);
    std::fs::write(&b, &bytes[1]).unwrap();
    wait_for_looks(&mut h, |a| a.files[1].drawing().is_some());
    assert!(is_on(&h, "b.dxf: Inches"));
    import_in(&mut h, SIZE, "Import 2 pages and 1 file");
    assert_eq!(objects(&s), 3);
}

/// A page the file has broken for a moment loses its tick with its picture,
/// and gets it back with the whole file.
#[test]
fn a_tick_a_failed_picture_took_comes_back() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = pdf(&dir, "a.pdf", 3);
    let whole = std::fs::read(&a).unwrap();
    let mut h = harness(&dir, s.clone(), false);
    let some = pages_pdf(&[(PAGE, SQUARE), (PAGE, b""), (PAGE, SQUARE)], &[]);
    std::fs::write(&a, some).unwrap();
    drop_files(&mut h, std::slice::from_ref(&a));
    wait_for_long(&mut h);
    wait_for_pictures(&mut h);
    assert_eq!(picked(&h, 0), [1, 3]);
    std::fs::write(&a, whole).unwrap();
    import(&mut h, "Import 2 pages");
    wait_for_looks(&mut h, |a| !a.files[0].pages().is_empty());
    assert_eq!(picked(&h, 0), [1, 2, 3]);
    // One the person left out stays out.
    wait_for_pictures(&mut h);
    click_page(&mut h, "Page 2");
    std::fs::write(
        &a,
        pages_pdf(&[(PAGE, SQUARE); 3], &[("/Title (again)", b"")]),
    )
    .unwrap();
    import(&mut h, "Import 2 pages");
    wait_for_looks(&mut h, |a| !a.files[0].pages().is_empty());
    assert_eq!(picked(&h, 0), [1, 3]);
}

/// Runs `change` as the first import begins on its thread, after the last
/// look.
fn at_the_import(h: &mut AppHarness, change: impl Fn() + Send + Sync + 'static) {
    let first = std::sync::atomic::AtomicBool::new(true);
    app_mut(h).long.set_runner(move |s, work| {
        if first.swap(false, std::sync::atomic::Ordering::Relaxed) {
            change();
        }
        flatcraft::ui::long::run(s, work)
    });
}

/// The file has fewer pages as it is imported: the window comes back and
/// says so.
#[test]
fn a_file_changed_at_the_import_is_asked_about_again() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let undo = undo_len(&s);
    let (a, b) = (pdf(&dir, "a.pdf", 3), pdf(&dir, "b.pdf", 3));
    let mut h = dropped(&dir, &s, &[a.clone(), b, svg(&dir, "c.svg")]);
    click_page(&mut h, "Page 2 of b.pdf");
    at_the_import(&mut h, move || {
        std::fs::write(&a, pages_pdf(&[(PAGE, SQUARE); 2], &[])).unwrap();
    });
    import(&mut h, "Import 5 pages and 1 file");
    assert!(is_open(&h), "{:?}", toasts(&h));
    assert_eq!((objects(&s), undo_len(&s)), (0, undo), "no half import");
    assert_eq!(toasts(&h), Vec::<String>::new());
    assert_eq!((picked(&h, 0), picked(&h, 1)), (vec![1, 2], vec![1, 3]));
    assert_says(
        &h,
        "a.pdf has changed or is gone. I looked at it again and imported nothing yet. Check the pages, then click Import once more.",
    );
    import(&mut h, "Import 4 pages and 1 file");
    assert_eq!(objects(&s), 5);
    assert_eq!(undo_len(&s), undo + 1);
}

/// The file is gone as it is imported. The others wait for the answer.
#[test]
fn a_file_gone_at_the_import_is_said() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let undo = undo_len(&s);
    let (a, b) = (pdf(&dir, "a.pdf", 3), dxf(&dir, "b.dxf", 120.0, 80.0));
    let mut h = dropped(&dir, &s, &[a.clone(), b]);
    click(&mut h, "Next");
    choose(&mut h, "b.dxf: Inches");
    at_the_import(&mut h, move || std::fs::remove_file(&a).unwrap());
    import_in(&mut h, SIZE, "Import 3 pages and 1 file");
    assert!(is_open(&h), "{:?}", toasts(&h));
    assert_eq!((objects(&s), undo_len(&s)), (0, undo), "no half import");
    assert!(matches!(ask(&h).files[0].state, State::Failed(_)));
    assert!(is_on(&h, "b.dxf: Inches"), "what was picked stays");
    assert_says(&h, "a.pdf has changed or is gone.");
    import_in(&mut h, SIZE, "Import 1 file");
    assert_eq!(names(&s), ["b"]);
}

/// Nothing is left to ask about when the file has one page by then. It still
/// says what changed.
#[test]
fn a_file_with_one_page_left_at_the_import_is_said() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = pdf(&dir, "a.pdf", 3);
    let mut h = dropped(&dir, &s, std::slice::from_ref(&a));
    at_the_import(&mut h, move || {
        std::fs::write(&a, pages_pdf(&[(PAGE, SQUARE)], &[])).unwrap();
    });
    import(&mut h, "Import 3 pages");
    assert!(is_open(&h), "{:?}", toasts(&h));
    assert_eq!(objects(&s), 0);
    assert_says(&h, "a.pdf has changed or is gone.");
    import_in(&mut h, READY, "Import 1 file");
    assert_eq!(names(&s), ["a"]);
}

/// A project dropped with the files waits until the import is answered, also
/// when a file changed and the window comes back: the picks stay, for every
/// page the file still has.
#[test]
fn picks_stay_when_a_file_changed_beside_a_dropped_project() {
    for pages in [3, 2] {
        let dir = tempfile::tempdir().unwrap();
        let project = saved_project(&dir);
        let s = session(&dir);
        let a = pdf(&dir, "a.pdf", 3);
        let mut h = dropped(&dir, &s, &[a.clone(), project, svg(&dir, "b.svg")]);
        click_page(&mut h, "Page 1");
        at_the_import(&mut h, move || {
            let other = pages_pdf(&vec![(PAGE, SQUARE); pages], &[("/Title (again)", b"")]);
            std::fs::write(&a, other).unwrap();
        });
        import(&mut h, "Import 2 pages");
        assert!(is_open(&h), "{:?}", toasts(&h));
        let left: Vec<usize> = (2..=pages).collect();
        assert_eq!(picked(&h, 0), left, "{pages} pages");
        assert_says(&h, "a.pdf has changed or is gone.");
        import(&mut h, ["Import 1 page", "Import 2 pages"][left.len() - 1]);
        wait_for_long(&mut h);
        let names: Vec<String> = left.iter().map(|n| format!("a - page {n}")).collect();
        let project = ["in the project", "b"].map(String::from).to_vec();
        assert_eq!(names_of_all(&s), [names, project], "{:?}", toasts(&h));
    }
}

/// Starts an import of `file` from Home and clicks Import, while the file
/// changes: the window asks a second time.
fn asked_twice_from_home(dir: &tempfile::TempDir, s: &SharedSession) -> AppHarness {
    let file = pdf(dir, "a.pdf", 3);
    let picker = FakePicker::choosing([file.clone()]);
    let mut h = harness_with(dir, s.clone(), |app| app.with_file_picker(picker));
    app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Home;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Import design...")
        .click();
    h.step();
    wait_for_long(&mut h);
    at_the_import(&mut h, move || {
        std::fs::write(&file, pages_pdf(&[(PAGE, SQUARE); 2], &[])).unwrap();
    });
    import(&mut h, "Import 3 pages");
    assert!(is_open(&h), "{:?}", toasts(&h));
    h
}

/// Cancel at the second question leaves no project behind either, and closes
/// none the person had before.
#[test]
fn cancel_on_home_after_asking_again_leaves_no_project() {
    for used in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let s = match used {
            true => used_session(&dir),
            false => session(&dir),
        };
        let tabs = || {
            let s = s.lock().unwrap();
            let docs: Vec<u64> = s.docs.iter().map(|d| d.id()).collect();
            (docs, s.doc().id())
        };
        let before = tabs();
        let mut h = asked_twice_from_home(&dir, &s);
        click(&mut h, "Cancel");
        assert_eq!(tabs(), before, "{used}");
        assert_eq!(app(&h).ui.workspace, flatcraft::ui::Workspace::Home);
    }
}

#[test]
fn import_on_home_after_asking_again_lands_in_the_new_project() {
    let dir = tempfile::tempdir().unwrap();
    let s = used_session(&dir);
    let mut h = asked_twice_from_home(&dir, &s);
    import(&mut h, "Import 2 pages");
    let pages = ["a - page 1", "a - page 2"].map(String::from).to_vec();
    assert_eq!(names_of_all(&s), [vec!["old".to_string()], pages]);
}

/// A file that was gone and is back damaged says so, and one that is fine
/// again says nothing.
#[test]
fn a_file_back_damaged_says_the_new_reason() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = pdf(&dir, "a.pdf", 3);
    let whole = std::fs::read(&a).unwrap();
    let mut h = dropped(&dir, &s, &[a.clone(), pdf(&dir, "b.pdf", 2)]);
    std::fs::remove_file(&a).unwrap();
    import(&mut h, "Import 5 pages");
    wait_for_looks(&mut h, |a| matches!(a.files[0].state, State::Failed(_)));
    let why = |h: &AppHarness| match &ask(h).files[0].state {
        State::Failed(why) => why.clone(),
        _ => String::new(),
    };
    let gone = "The file was not found.";
    assert_eq!(why(&h), gone);
    std::fs::write(&a, "no PDF at all").unwrap();
    wait_until(&mut h, |app| {
        let ask = app.ui.import_ask.current.as_ref();
        ask.is_some_and(|a| matches!(&a.files[0].state, State::Failed(why) if why == gone))
    });
    assert!(!why(&h).is_empty() && why(&h) != gone, "{}", why(&h));
    std::fs::write(&a, whole).unwrap();
    wait_for_looks(&mut h, |a| !a.files[0].pages().is_empty());
    assert_eq!(picked(&h, 0), [1, 2, 3]);
}

/// The project Q, with an object "in Q".
fn second_project(dir: &tempfile::TempDir) -> PathBuf {
    let project = dir.path().join("q.flatcraft");
    let other = session(dir);
    let mut o = other.lock().unwrap();
    let svg = json!({ "svg": SVG, "name": "in Q" });
    o.execute("object.import_svg", svg, Origin::User).unwrap();
    o.execute("project.save", json!({ "path": project }), Origin::User)
        .unwrap();
    project
}

/// Holds every long command until the returned sender is dropped.
fn hold_long(h: &mut AppHarness) -> mpsc::Sender<()> {
    let (go, held) = mpsc::channel::<()>();
    let held = Mutex::new(held);
    app_mut(h).long.set_runner(move |s, work| {
        let _ = held.lock().unwrap().recv();
        flatcraft::ui::long::run(s, work)
    });
    go
}

/// What is dropped during an import comes after what was dropped before it:
/// the projects open in that order, each with the files behind it.
#[test]
fn a_drop_during_an_import_comes_after_the_project_of_the_drop_before() {
    let dir = tempfile::tempdir().unwrap();
    let (p, q) = (saved_project(&dir), second_project(&dir));
    let s = session(&dir);
    let mut h = dropped(&dir, &s, &[pdf(&dir, "a.pdf", 2), p, svg(&dir, "b.svg")]);
    let go = hold_long(&mut h);
    dialog_button(&h, TITLE, "Import 2 pages").click();
    h.step();
    // `drop_files` would wait for the import that is held.
    let second = flatcraft::ui::Action::Dropped(vec![q, pdf(&dir, "c.pdf", 2)]);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![second]);
    h.step();
    drop(go);
    wait_for_long(&mut h);
    assert!(is_open(&h), "{:?}", toasts(&h));
    import(&mut h, "Import 2 pages");
    let docs = [
        vec!["a - page 1", "a - page 2"],
        vec!["in the project", "b"],
        vec!["in Q", "c - page 1", "c - page 2"],
    ];
    assert_eq!(names_of_all(&s), docs, "{:?}", toasts(&h));
    assert_eq!(s.lock().unwrap().doc().document.objects[0].name, "in Q");
}

/// The busy note says that a project comes, though it is queued only when
/// the import is done.
#[test]
fn the_busy_note_says_a_project_is_opening_next() {
    let dir = tempfile::tempdir().unwrap();
    let project = saved_project(&dir);
    let s = session(&dir);
    let mut h = dropped(&dir, &s, &[pdf(&dir, "a.pdf", 2), project]);
    let go = hold_long(&mut h);
    dialog_button(&h, TITLE, "Import 2 pages").click();
    h.step();
    let note = app(&h).long.note();
    assert_eq!(note.as_deref(), Some("Importing... (opening next)"));
    drop(go);
    wait_for_long(&mut h);
}

/// New pages of a file that grew are picked only when all old ones were.
#[test]
fn new_pages_are_picked_when_all_old_ones_were() {
    for all in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let a = pdf(&dir, "a.pdf", 3);
        let mut h = dropped(&dir, &s, std::slice::from_ref(&a));
        if !all {
            click_page(&mut h, "Page 1");
            click_page(&mut h, "Page 3");
        }
        at_the_import(&mut h, move || {
            std::fs::write(&a, pages_pdf(&[(PAGE, SQUARE); 5], &[])).unwrap();
        });
        import(
            &mut h,
            if all {
                "Import 3 pages"
            } else {
                "Import 1 page"
            },
        );
        assert!(is_open(&h), "{:?}", toasts(&h));
        let want = if all { vec![1, 2, 3, 4, 5] } else { vec![2] };
        assert_eq!(picked(&h, 0), want);
    }
}

/// A file that is gone at the import and comes back with another number of
/// pages keeps the pick of every page it still has.
#[test]
fn a_file_gone_at_the_import_keeps_its_picks_by_page() {
    for pages in [2, 5] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let a = pdf(&dir, "a.pdf", 3);
        let mut h = dropped(&dir, &s, std::slice::from_ref(&a));
        click_page(&mut h, "Page 1");
        click_page(&mut h, "Page 3");
        let gone = a.clone();
        at_the_import(&mut h, move || std::fs::remove_file(&gone).unwrap());
        import(&mut h, "Import 1 page");
        assert!(matches!(ask(&h).files[0].state, State::Failed(_)));
        std::fs::write(&a, pages_pdf(&vec![(PAGE, SQUARE); pages], &[])).unwrap();
        wait_until(&mut h, |app| {
            let ask = app.ui.import_ask.current.as_ref();
            ask.is_some_and(|a| a.files[0].pages().is_empty())
        });
        assert_eq!(picked(&h, 0), [2], "{pages} pages");
    }
}

/// Cancel at the second question takes nobody away from a tab that came to
/// the front meanwhile.
#[test]
fn cancel_on_home_after_asking_again_leaves_the_tab_in_front() {
    let dir = tempfile::tempdir().unwrap();
    let s = used_session(&dir);
    let mut h = asked_twice_from_home(&dir, &s);
    other_tab(&s);
    h.run_plan();
    let (front, at) = (s.lock().unwrap().doc().id(), app(&h).ui.workspace);
    click(&mut h, "Cancel");
    assert_eq!(s.lock().unwrap().doc().id(), front);
    assert_eq!(app(&h).ui.workspace, at);
    assert_eq!(names_of_all(&s), [vec!["old".to_string()], vec![]]);
}
