//! The cut list in Jobs: its rows, the number box, a new name, a removal
//! with its Undo, and the tick boxes of Recent.

use std::sync::Arc;

use egui::accesskit::{Role, Toggled};
use egui::{Key, pos2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::jobs::cut_list::{self as list, EMPTY, NOTE, TITLE};
use flatcraft::ui::jobs::{kept, panel};
use flatcraft::ui::{FlatCraftApp, Workspace, number_box, toasts};
use flatcraft_core::document::CutStrategy;
use flatcraft_engine::cut_list::ticks::Row;
use flatcraft_engine::cut_list::{CutList, Entry, EntryId, store, take};
use flatcraft_engine::cutlog::{self, CutEntry, JobEnd, JobSize, Target};
use flatcraft_engine::jobs::stored::NoDesign;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::json;

use crate::common::{
    self, AppHarness, RunPlan as _, app, app_mut, click_at, double_click_at, harness_with,
    jobs::test_machine, session,
};

const KRAFT: &str = "own-kraft-0001";
const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="30mm" viewBox="0 0 40 30"><rect width="40" height="30"/></svg>"#;

/// A design for the list, on Kraft cardstock when `kraft`.
struct Put {
    name: &'static str,
    count: u32,
    kraft: bool,
}

fn put(name: &'static str, count: u32) -> Put {
    Put {
        name,
        count,
        kraft: false,
    }
}

fn kraft(name: &'static str) -> Put {
    Put {
        kraft: true,
        ..put(name, 1)
    }
}

/// A session whose list has `designs`, the first on top. Their ids are
/// their names in lower case with `-` for a space.
fn listed(dir: &tempfile::TempDir, designs: &[Put]) -> SharedSession {
    let s = session(dir);
    common::own_type(
        dir.path(),
        "cardstock-light",
        KRAFT,
        "Kraft cardstock",
        |t| t,
    );
    s.lock().unwrap().reload_materials();
    let machine = test_machine(&s);
    let run = |cmd: &str, params| {
        let mut s = s.lock().unwrap();
        s.execute(cmd, params, Origin::User).unwrap()
    };
    run("object.import_svg", json!({ "svg": SVG, "name": "rect" }));
    for (i, p) in designs.iter().enumerate() {
        let material = if p.kraft { KRAFT } else { "cardstock-light" };
        run("job.set_material", json!({ "id": material }));
        let taken = {
            let s = s.lock().unwrap();
            take::snapshot(&s, s.doc().id(), None, Some(&machine.0)).unwrap()
        };
        let (entry, design, picture) = taken.finish().unwrap();
        let entry = Entry {
            id: EntryId(p.name.to_lowercase().replace(' ', "-")),
            name: p.name.into(),
            date: format!("2026-12-27T10:{:02}:00Z", 59 - i),
            count: p.count,
            ..entry
        };
        let list = &mut s.lock().unwrap().cut_list;
        list.add(entry, &design, &picture).unwrap();
    }
    run("job.set_material", json!({ "id": "cardstock-light" }));
    s
}

/// Jobs on the session `s`, with hover cards that show at once.
fn window_on(
    dir: &tempfile::TempDir,
    s: &SharedSession,
    setup: impl FnOnce(FlatCraftApp) -> FlatCraftApp,
) -> AppHarness {
    let mut h = harness_with(dir, s.clone(), setup);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    h
}

fn window(designs: &[Put]) -> (tempfile::TempDir, SharedSession, AppHarness) {
    let dir = tempfile::tempdir().unwrap();
    let s = listed(&dir, designs);
    let h = window_on(&dir, &s, |a| a);
    (dir, s, h)
}

fn field<'a>(h: &'a AppHarness, name: &str) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::TextInput, leak(list::count_name(name)))
}

fn tick_box<'a>(h: &'a AppHarness, name: &str) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::CheckBox, leak(list::tick_name(name)))
}

fn button<'a>(h: &'a AppHarness, name: String) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::Button, leak(name))
}

fn row<'a>(h: &'a AppHarness, name: &'a str) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::ListItem, name)
}

/// The queries borrow their text as long as the window.
fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn number(h: &AppHarness, name: &str) -> String {
    field(h, name).value().unwrap()
}

fn saved(dir: &tempfile::TempDir, name: &str) -> u32 {
    let list = CutList::load(dir.path());
    let entry = list.entries().iter().find(|e| e.name == name);
    entry.unwrap_or_else(|| panic!("no {name}")).count
}

fn names(dir: &tempfile::TempDir) -> Vec<String> {
    let list = CutList::load(dir.path());
    list.entries().iter().map(|e| e.name.clone()).collect()
}

/// Clicks into the number of `name` and types `text`.
fn type_into(h: &mut AppHarness, name: &str, text: &str) {
    let at = field(h, name).rect().center();
    click_at(h, at);
    h.run_plan();
    if !text.is_empty() {
        h.event(egui::Event::Text(text.into()));
        h.run_plan();
    }
}

fn tick(h: &mut AppHarness, name: &str) {
    tick_box(h, name).click();
    h.run_plan();
}

/// True when the card of `at` has `text`.
fn card_says(h: &mut AppHarness, at: egui::Pos2, text: &str) -> bool {
    h.hover_at(pos2(1.0, 1.0));
    h.run_plan();
    let before = h.query_all_by_label_contains(text).count();
    h.hover_at(at);
    h.run_plan();
    h.run_plan();
    h.query_all_by_label_contains(text).count() > before
}

// --------------------------------------------------------------- the number

#[test]
fn typing_a_number() {
    let (dir, _s, mut h) = window(&[put("Rocket", 8), put("Star", 3)]);
    assert_eq!(number(&h, "Rocket"), "8");
    let mut wrong = Vec::new();
    // What is typed, the key or the click that leaves the field, and the
    // number after it.
    for (text, leave, want) in [
        ("20", Some(Key::Enter), 20),
        ("7", Some(Key::Escape), 20),
        ("31", None, 31),
        ("0", Some(Key::Enter), 1),
        ("501", Some(Key::Enter), 500),
        ("99999999999", Some(Key::Enter), 500),
        ("abc", Some(Key::Enter), 500),
        ("1a2", Some(Key::Tab), 12),
        ("", None, 12),
    ] {
        type_into(&mut h, "Rocket", text);
        match leave {
            Some(key) => h.key_press(key),
            None => click_at(&mut h, pos2(400.0, 500.0)),
        }
        h.run_plan();
        let (shown, disk) = (number(&h, "Rocket"), saved(&dir, "Rocket"));
        if (shown.as_str(), disk) != (want.to_string().as_str(), want) {
            wrong.push(format!("{text:?} {leave:?}: {shown}, on disk {disk}"));
        }
        if field(&h, "Rocket").is_focused() {
            wrong.push(format!("{text:?} {leave:?}: still in the field"));
        }
    }
    // An empty field changes nothing.
    type_into(&mut h, "Rocket", "");
    h.key_press(Key::Backspace);
    h.run_plan();
    assert_eq!(number(&h, "Rocket"), "", "the whole number was selected");
    h.key_press(Key::Enter);
    h.run_plan();
    assert_eq!(number(&h, "Rocket"), "12");
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!(number(&h, "Star"), "3");
}

#[test]
fn plus_minus_and_keys() {
    let (dir, _s, mut h) = window(&[put("Rocket", 8)]);
    let more = number_box::more_name(&list::count_name("Rocket"));
    let less = number_box::fewer_name(&list::count_name("Rocket"));
    let mut wrong = Vec::new();
    let mut check = |h: &AppHarness, what: &str, want: &str| {
        let is = number(h, "Rocket");
        if is != want {
            wrong.push(format!("{what}: {is} instead of {want}"));
        }
    };
    let at = button(&h, more.clone()).rect().center();
    click_at(&mut h, at);
    h.run_plan();
    check(&h, "plus", "9");
    let minus = button(&h, less.clone()).rect().center();
    click_at(&mut h, minus);
    h.run_plan();
    check(&h, "minus", "8");
    // From the keyboard.
    button(&h, more.clone()).focus();
    h.run_plan();
    h.key_press(Key::Space);
    h.run_plan();
    check(&h, "plus by key", "9");

    // Held: it counts on until the button is let go, and is written once
    // then.
    h.hover_at(at);
    h.step();
    h.drag_at(at);
    let start = h.ctx.input(|i| i.time);
    while h.ctx.input(|i| i.time) < start + number_box::HOLD_AFTER + 1.5 {
        h.step();
    }
    let held: u32 = number(&h, "Rocket").parse().unwrap();
    assert!(held > 11, "it did not go on: {held}");
    assert_eq!(saved(&dir, "Rocket"), 9, "written while it is held");
    h.drop_at(at);
    h.run_plan();
    let after: u32 = number(&h, "Rocket").parse().unwrap();
    assert!((held..held + 20).contains(&after), "{held}, then {after}");
    h.run_plan();
    assert_eq!(saved(&dir, "Rocket"), after);

    // Up and Down count in the field, and Escape takes that back.
    type_into(&mut h, "Rocket", "8");
    for (key, want) in [
        (Key::ArrowUp, "9"),
        (Key::ArrowUp, "10"),
        (Key::ArrowDown, "9"),
    ] {
        h.key_press(key);
        h.run_plan();
        check(&h, &format!("{key:?}"), want);
    }
    h.key_press(Key::Enter);
    h.run_plan();
    check(&h, "Enter", "9");
    type_into(&mut h, "Rocket", "");
    h.key_press(Key::ArrowDown);
    h.key_press(Key::Escape);
    h.run_plan();
    check(&h, "Escape", "9");
    // At the ends the button is dimmed and says why.
    type_into(&mut h, "Rocket", "1");
    h.key_press(Key::Enter);
    h.run_plan();
    assert!(button(&h, less).accesskit_node().is_disabled());
    assert!(card_says(&mut h, minus, "1 is the lowest number."));
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A number that is typed counts when Jobs goes away before the field is
/// left, and when FlatCraft closes.
#[test]
fn a_typed_number_is_never_lost() {
    let (dir, _s, mut h) = window(&[put("Rocket", 8)]);
    type_into(&mut h, "Rocket", "21");
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    h.run_plan();
    assert_eq!(saved(&dir, "Rocket"), 21);
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    assert_eq!(number(&h, "Rocket"), "21");

    type_into(&mut h, "Rocket", "33");
    eframe::App::on_exit(app_mut(&mut h), None);
    assert_eq!(saved(&dir, "Rocket"), 33);
}

/// The person is told once, the number stays in the window, and the next
/// change writes it.
#[test]
fn a_number_that_cannot_be_written() {
    let (dir, _s, mut h) = window(&[put("Rocket", 8)]);
    let (folder, away) = (dir.path().join(store::DIR), dir.path().join("away"));
    std::fs::rename(&folder, &away).unwrap();
    std::fs::write(&folder, b"in the way").unwrap();
    for n in ["9", "10"] {
        type_into(&mut h, "Rocket", n);
        h.key_press(Key::Enter);
        h.run_plan();
    }
    let told = |h: &AppHarness| {
        let toasts = &app(h).ui.toasts;
        let numbers = toasts.iter().filter(|t| t.text.contains("not saved"));
        numbers.count()
    };
    assert_eq!(told(&h), 1);
    assert_eq!(number(&h, "Rocket"), "10");
    std::fs::remove_file(&folder).unwrap();
    std::fs::rename(&away, &folder).unwrap();
    assert_eq!(saved(&dir, "Rocket"), 8);
    // Closing FlatCraft tries again too.
    eframe::App::on_exit(app_mut(&mut h), None);
    assert_eq!(saved(&dir, "Rocket"), 10);
}

// --------------------------------------------------------------- the ticks

#[test]
fn a_tick_dims_what_does_not_fit() {
    let (_d, s, mut h) = window(&[put("Rocket", 8), kraft("Tag"), put("Star", 2)]);
    const OTHER: &str = "Other material: Kraft cardstock.";
    let dimmed = |h: &AppHarness, name: &str| tick_box(h, name).accesskit_node().is_disabled();
    for name in ["Rocket", "Tag", "Star"] {
        assert!(!dimmed(&h, name), "{name} without a tick");
    }
    assert!(h.query_by_label(OTHER).is_none());

    tick(&mut h, "Rocket");
    h.get_by_label(OTHER);
    assert!(dimmed(&h, "Tag") && !dimmed(&h, "Rocket") && !dimmed(&h, "Star"));
    assert!(field(&h, "Tag").accesskit_node().is_disabled());
    let at = row(&h, "Tag").rect().left_bottom() + egui::vec2(80.0, -8.0);
    assert!(card_says(&mut h, at, list::UNFIT_ENTRY_CARD));
    let at = tick_box(&h, "Tag").rect().center();
    assert!(card_says(&mut h, at, list::UNFIT_ENTRY_CARD));

    // The other way round, and nothing once no tick is left.
    tick(&mut h, "Rocket");
    assert!(h.query_by_label(OTHER).is_none() && !dimmed(&h, "Tag"));
    tick(&mut h, "Tag");
    assert!(dimmed(&h, "Rocket") && dimmed(&h, "Star"));
    tick(&mut h, "Tag");

    // A ticked one that stops fitting can still be unticked.
    tick(&mut h, "Rocket");
    tick(&mut h, "Star");
    let id = EntryId("star".into());
    let force = |e: &mut Entry| e.job.steps[0].force = Some(31);
    flatcraft_engine::cut_list::change(&s, &id, force).unwrap();
    h.run_plan();
    h.get_by_label_contains("Other force: 31");
    assert!(!dimmed(&h, "Star"));
    tick(&mut h, "Star");
    assert!(dimmed(&h, "Star"));
}

/// What fits follows the machines too, and something that is gone dims the
/// row without any tick.
#[test]
fn a_machine_that_is_gone_dims_its_designs() {
    let (_d, s, mut h) = window(&[put("Rocket", 8)]);
    {
        let mut s = s.lock().unwrap();
        s.machines.list.retain(|m| m.name != "Workbench test");
    }
    h.run_plan();
    h.get_by_label_contains("The machine Workbench test is gone.");
    assert!(tick_box(&h, "Rocket").accesskit_node().is_disabled());
}

#[test]
fn the_list_when_empty() {
    let (_d, _s, h) = window(&[]);
    h.get_by_label(TITLE);
    h.get_by_label(EMPTY);
    assert!(h.query_by_label(NOTE).is_none());
    assert!(EMPTY.contains("Put on the cut list") && !EMPTY.contains('\n'));
    // What says how to get a job is there as well.
    h.get_by_label(panel::EMPTY);

    let (_d, _s, h) = window(&[put("Rocket", 8)]);
    assert!(h.query_by_label(EMPTY).is_none());
    h.get_by_label(NOTE);
    h.get_by_label("Cardstock (light) · 40 x 30 mm");
}

// ---------------------------------------------------- the name, the removal

#[test]
fn rename_with_a_double_click() {
    let (dir, s, mut h) = window(&[put("Rocket", 8), put("Star", 2)]);
    let name_at = |h: &AppHarness, name: &str| {
        h.get_by_role_and_label(Role::Label, leak(name.into()))
            .rect()
            .center()
    };
    let at = name_at(&h, "Rocket");
    // A test frame lasts long, see `double_click_at`.
    h.ctx
        .options_mut(|o| o.input_options.max_double_click_delay = 2.0);
    double_click_at(&mut h, at);
    h.run_plan();
    h.event(egui::Event::Text("Moon rocket".into()));
    h.run_plan();
    h.key_press(Key::Enter);
    h.run_plan();
    row(&h, "Moon rocket");
    assert_eq!(names(&dir), ["Moon rocket", "Star"]);

    // Escape keeps the old name, and so does an empty one.
    for (text, key) in [("Sun", Key::Escape), (" ", Key::Enter)] {
        row(&h, "Star").focus();
        h.run_plan();
        h.key_press(Key::F2);
        h.run_plan();
        h.get_by_role_and_label(Role::TextInput, list::NAME_FIELD);
        h.event(egui::Event::Text(text.into()));
        h.run_plan();
        h.key_press(key);
        h.run_plan();
        assert_eq!(names(&dir), ["Moon rocket", "Star"], "{text:?}");
    }
    drop(h);

    // After a restart.
    s.lock().unwrap().cut_list = CutList::load(dir.path());
    let h = window_on(&dir, &s, |a| a);
    row(&h, "Moon rocket");
    assert_eq!(number(&h, "Moon rocket"), "8");
}

/// The Undo of the last note; the app bar has one too.
fn undo(h: &mut AppHarness) {
    let all = h.query_all_by_role_and_label(Role::Button, toasts::UNDO);
    let low = all.max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
    low.unwrap().click();
    h.run_plan();
}

#[test]
fn remove_and_undo() {
    let (dir, _s, mut h) = window(&[put("Rocket", 8), put("Star", 2), put("Moon", 5)]);
    type_into(&mut h, "Star", "7");
    h.key_press(Key::Enter);
    h.run_plan();
    tick(&mut h, "Star");
    button(&h, list::remove_name("Star")).click();
    h.run_plan();
    assert_eq!(names(&dir), ["Rocket", "Moon"]);
    assert!(h.query_by_role_and_label(Role::ListItem, "Star").is_none());
    h.get_by_label(&list::removed_note("Star"));
    let note = app(&h).ui.toasts.last().unwrap();
    assert_eq!(note.lifetime(), Some(toasts::WARNING_LIFETIME));

    undo(&mut h);
    assert_eq!(names(&dir), ["Rocket", "Star", "Moon"], "its old place");
    assert_eq!((number(&h, "Star").as_str(), saved(&dir, "Star")), ("7", 7));
    let tops = ["Rocket", "Star", "Moon"].map(|n| row(&h, n).rect().top());
    assert!(tops.is_sorted(), "{tops:?}");
    let on = tick_box(&h, "Star").accesskit_node().toggled();
    assert_eq!(on, Some(Toggled::True));

    // With the keys.
    row(&h, "Moon").focus();
    h.run_plan();
    h.key_press(Key::Delete);
    h.run_plan();
    assert_eq!(names(&dir), ["Rocket", "Star"]);
}

/// An Undo that cannot be written says so and can be pressed again.
#[test]
fn an_undo_that_fails_stays() {
    let (dir, _s, mut h) = window(&[put("Rocket", 8)]);
    button(&h, list::remove_name("Rocket")).click();
    h.run_plan();
    let folder = dir.path().join(store::DIR);
    std::fs::remove_dir_all(&folder).unwrap();
    std::fs::write(&folder, b"in the way").unwrap();
    undo(&mut h);
    let note = app(&h).ui.toasts.last().unwrap();
    assert!(note.text.contains("Rocket is not back"), "{}", note.text);
    assert_eq!(note.lifetime(), None);
    std::fs::remove_file(&folder).unwrap();
    undo(&mut h);
    assert_eq!(names(&dir), ["Rocket"]);
    row(&h, "Rocket");
}

/// A file of the list that cannot be read is said once and stays.
#[test]
fn a_damaged_design_is_said_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = listed(&dir, &[put("Rocket", 8)]);
    let bad = dir.path().join(store::DIR).join("bad.fccut");
    std::fs::write(&bad, b"no design").unwrap();
    s.lock().unwrap().cut_list = CutList::load(dir.path());
    let mut h = window_on(&dir, &s, |a| a);
    h.run_plan();
    let said = app(&h).ui.toasts.iter();
    let said = said.filter(|t| t.text.contains("bad.fccut")).count();
    assert_eq!(said, 1);
    row(&h, "Rocket");
    assert!(bad.exists());
}

// --------------------------------------------------------------- the jobs

fn logged(id: &str, name: &str) -> CutEntry {
    let line = json!({
        "id": id, "date": "2026-12-20T10:00:00Z", "document": name,
        "plotter_id": "test-machine", "plotter": "Test machine",
        "material_id": "cardstock-light", "material": "Cardstock (light)",
        "mat_id": "standard", "mat": "Standard mat",
        "speed": 5, "force": 10, "passes": 1, "strategy": CutStrategy::default(),
        "size": JobSize { bytes: 10, toolpaths: 1, cut_mm: 10.0, travel_mm: 5.0 },
        "target": Target::Usb, "end": JobEnd::Done,
    });
    serde_json::from_value(line).unwrap()
}

/// A window with an entry "Tag" on Kraft cardstock, and under Recent a job
/// for each answer about its design.
fn with_recent() -> (tempfile::TempDir, SharedSession, AppHarness) {
    let dir = tempfile::tempdir().unwrap();
    let s = listed(&dir, &[kraft("Tag"), put("Rocket", 8)]);
    for id in ["fine", "missing", "kind", "joined", "damaged"] {
        cutlog::append(dir.path(), &logged(id, &format!("Job {id}"))).unwrap();
    }
    let head = s.lock().unwrap().cut_list.entries()[1].clone();
    let files = kept::Files {
        look: Arc::new(|_, _| Ok(())),
        design: Arc::new(move |_, e: &CutEntry| match e.id.as_str() {
            "missing" => Err(NoDesign::Missing),
            "kind" => Err(NoDesign::NotForThisKind),
            "joined" => Err(NoDesign::Joined),
            "damaged" => Err(NoDesign::Damaged),
            id => Ok(Entry {
                id: EntryId(id.into()),
                ..head.clone()
            }),
        }),
        ..kept::Files::default()
    };
    let h = window_on(&dir, &s, |mut a| {
        a.ui.jobs.kept.files = files;
        a
    });
    (dir, s, h)
}

#[test]
fn recent_rows() {
    let (_d, _s, mut h) = with_recent();
    let mut wrong = Vec::new();
    for (id, why) in [
        ("missing", NoDesign::Missing),
        ("kind", NoDesign::NotForThisKind),
        ("joined", NoDesign::Joined),
        ("damaged", NoDesign::Damaged),
    ] {
        let name = format!("Job {id}");
        let (tick, field) = (tick_box(&h, &name), field(&h, &name));
        if !tick.accesskit_node().is_disabled() || !field.accesskit_node().is_disabled() {
            wrong.push(format!("{id}: not dimmed"));
        }
        let at = tick.rect().center();
        if !card_says(&mut h, at, why.text()) {
            wrong.push(format!("{id}: no reason"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");

    // One with its design is ticked and gets a number like any other.
    type_into(&mut h, "Job fine", "4");
    h.key_press(Key::Enter);
    h.run_plan();
    assert_eq!(number(&h, "Job fine"), "4");
    tick(&mut h, "Job fine");
    let ticks = &app(&h).ui.jobs.cut.ticks;
    assert_eq!(ticks.ticked(), [Row::Recent("fine".into())]);
    h.get_by_label("Other material: Kraft cardstock.");
    tick(&mut h, "Job fine");
    tick(&mut h, "Tag");
    assert!(tick_box(&h, "Job fine").accesskit_node().is_disabled());
    let line = row(&h, "Job fine").rect();
    let says = h
        .query_all_by_label("Other material: Cardstock (light).")
        .filter(|n| line.contains(n.rect().center()));
    assert_eq!(says.count(), 1, "in the row");
}

/// Until the disk answered the tick box waits, and a job that waits or runs
/// has none.
#[test]
fn a_job_that_did_not_end_has_no_tick_box() {
    let (_d, s, mut h) = with_recent();
    app_mut(&mut h).ui.jobs.kept = kept::Kept::default();
    h.step();
    assert!(tick_box(&h, "Job fine").accesskit_node().is_disabled());
    h.run_plan();

    let machine = s.lock().unwrap().machines.list.last().unwrap().id.clone();
    for _ in 0..2 {
        let to = json!({ "machine_id": machine.0 });
        flatcraft_engine::unlocked::execute(&s, "job.send", to, Origin::User).unwrap();
    }
    h.run_plan();
    let live = app(&h).ui.jobs.rows.iter().filter(|r| r.live.is_some());
    let live = live.count();
    assert_eq!(live, 2, "one in Now, one in Next");
    let ticks = h.query_all_by_label_contains("Tick ");
    let boxes = ticks.filter(|n| n.accesskit_node().role() == Role::CheckBox);
    let boxes = boxes.count();
    assert_eq!(boxes, 2 + 5, "the list and Recent");
}

#[test]
fn start_and_pause_still_follow_the_picked_job() {
    let (_d, _s, mut h) = with_recent();
    row(&h, "Job joined").click();
    h.run_plan();
    let picked = app(&h).ui.jobs.picked.clone();
    assert!(picked.is_some());
    tick(&mut h, "Job fine");
    tick(&mut h, "Rocket");
    row(&h, "Rocket").click();
    h.run_plan();
    type_into(&mut h, "Rocket", "4");
    h.key_press(Key::Enter);
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.picked, picked);
    assert_eq!(app(&h).ui.jobs.cut.ticks.ticked().len(), 2);
}

// --------------------------------------------------------------- the width

#[test]
fn the_rows_have_their_pictures() {
    let (_d, _s, h) = window(&[put("Rocket", 8), put("Star", 2)]);
    assert_eq!(app(&h).ui.jobs.cut.pictures(), 2);
}

/// A line that is cut short has no tip of its own over the card.
#[test]
fn a_reason_that_is_cut_short_still_says_what_to_do() {
    let (_d, _s, mut h) = window(&[put("Rocket", 8), kraft("Tag")]);
    narrowest(&mut h);
    tick(&mut h, "Rocket");
    let line = h.get_by_label("Other material: Kraft cardstock.").rect();
    assert!(card_says(&mut h, line.center(), list::UNFIT_ENTRY_CARD));
}

/// Drags the panel as narrow as it gets.
pub fn narrowest(h: &mut AppHarness) {
    let edge = app(h).ui.jobs.preview.rect.unwrap().right() + 5.0;
    h.hover_at(pos2(edge, 700.0));
    h.step();
    h.drag_at(pos2(edge, 700.0));
    h.step();
    for x in [1200.0, 1300.0, 1395.0] {
        h.hover_at(pos2(x, 700.0));
        h.step();
    }
    h.drop_at(pos2(1395.0, 700.0));
    h.run_plan();
}

#[test]
fn a_narrow_panel() {
    const LONG: &str = "A very long name of a road sign for the big parking place";
    let (_d, _s, mut h) = window(&[put(LONG, 500), put("Star", 2)]);
    narrowest(&mut h);
    let left = app(&h).ui.jobs.preview.rect.unwrap().right();
    assert!(1400.0 - left < 240.0, "not narrow: {left}");
    let mut wrong = Vec::new();
    for name in [LONG, "Star"] {
        let count = list::count_name(name);
        let less = button(&h, number_box::fewer_name(&count)).rect();
        let more = button(&h, number_box::more_name(&count)).rect();
        let label = h.get_by_role_and_label(Role::Label, name).rect();
        let tick = tick_box(&h, name).rect();
        if (more.right() - less.left() - number_box::WIDTH).abs() > 0.5 || more.right() > 1400.0 {
            wrong.push(format!("{name}: number {less:?} {more:?}"));
        }
        if tick.left() < left || label.left() < tick.right() || label.right() > less.left() {
            wrong.push(format!("{name}: {tick:?} {label:?} {less:?}"));
        }
        if label.width() < 40.0 && name == LONG {
            wrong.push(format!("no room for the name: {label:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
