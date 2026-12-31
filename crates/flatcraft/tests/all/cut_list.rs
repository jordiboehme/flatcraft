//! The cut list in Jobs: its rows, the number box, a new name, a removal
//! with its Undo, and the tick boxes of Recent.

use std::io;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use egui::accesskit::{Role, Toggled};
use egui::{Key, pos2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::jobs::cut_list::{self as list, EMPTY, NOTE, TITLE};
use flatcraft::ui::jobs::tree::RowKey;
use flatcraft::ui::jobs::{Pick, again, bar, kept, panel};
use flatcraft::ui::put_on_list::{self, note_text};
use flatcraft::ui::{FlatCraftApp, Workspace, number_box, toasts};
use flatcraft_core::document::{CutStrategy, Tool};
use flatcraft_engine::cut_list::ticks::Row;
use flatcraft_engine::cut_list::{CutList, Entry, EntryId, store, take};
use flatcraft_engine::cutlog::{self, CutEntry, JobEnd, JobSize, Target};
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::jobs::state::JobState;
use flatcraft_engine::jobs::stored::NoDesign;
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::json;

use crate::common::{
    self, AppHarness, RunPlan as _, app, app_mut, click_at, double_click_at, harness_with,
    jobs::{past_quiet, step_until, test_machine},
    session,
};

const KRAFT: &str = "own-kraft-0001";
const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="30mm" viewBox="0 0 40 30"><rect width="40" height="30"/></svg>"#;

/// A design for the list, on Kraft cardstock when `kraft`.
pub(crate) struct Put {
    pub name: &'static str,
    pub count: u32,
    pub kraft: bool,
}

pub(crate) fn put(name: &'static str, count: u32) -> Put {
    Put {
        name,
        count,
        kraft: false,
    }
}

pub(crate) fn kraft(name: &'static str) -> Put {
    Put {
        kraft: true,
        ..put(name, 1)
    }
}

/// A session whose list has `designs`, the first on top. Their ids are
/// their names in lower case with `-` for a space.
pub(crate) fn listed(dir: &tempfile::TempDir, designs: &[Put]) -> SharedSession {
    let s = session(dir);
    let machine = test_machine(&s);
    let rect = json!({ "svg": SVG, "name": "rect" });
    let done = s
        .lock()
        .unwrap()
        .execute("object.import_svg", rect, Origin::User);
    done.unwrap();
    fill(dir, &s, &machine, designs);
    s
}

/// Puts `designs` on the list of `s`, each a copy of the open project for
/// `machine`.
pub(crate) fn fill(
    dir: &tempfile::TempDir,
    s: &SharedSession,
    machine: &MachineId,
    designs: &[Put],
) {
    common::own_type(
        dir.path(),
        "cardstock-light",
        KRAFT,
        "Kraft cardstock",
        |t| t,
    );
    s.lock().unwrap().reload_materials();
    let material = |id: &str| {
        let mut s = s.lock().unwrap();
        let to = json!({ "id": id });
        s.execute("job.set_material", to, Origin::User).unwrap()
    };
    for (i, p) in designs.iter().enumerate() {
        material(if p.kraft { KRAFT } else { "cardstock-light" });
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
    material("cardstock-light");
}

/// Jobs on the session `s`, with hover cards that show at once.
pub(crate) fn window_on(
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

pub(crate) fn field<'a>(h: &'a AppHarness, name: &str) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::TextInput, leak(list::count_name(name)))
}

pub(crate) fn tick_box<'a>(h: &'a AppHarness, name: &str) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::CheckBox, leak(list::tick_name(name)))
}

pub(crate) fn button<'a>(h: &'a AppHarness, name: String) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::Button, leak(name))
}

pub(crate) fn row<'a>(h: &'a AppHarness, name: &'a str) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::ListItem, name)
}

/// The queries borrow their text as long as the window.
pub(crate) fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

pub(crate) fn number(h: &AppHarness, name: &str) -> String {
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
pub(crate) fn type_into(h: &mut AppHarness, name: &str, text: &str) {
    let at = field(h, name).rect().center();
    click_at(h, at);
    h.run_plan();
    if !text.is_empty() {
        h.event(egui::Event::Text(text.into()));
        h.run_plan();
    }
}

pub(crate) fn tick(h: &mut AppHarness, name: &str) {
    tick_box(h, name).click();
    h.run_plan();
}

/// True when the card of `at` has `text`.
pub(crate) fn card_says(h: &mut AppHarness, at: egui::Pos2, text: &str) -> bool {
    h.hover_at(pos2(1.0, 1.0));
    h.run_plan();
    let before = common::cards_saying(h, text);
    h.hover_at(at);
    h.run_plan();
    h.run_plan();
    common::cards_saying(h, text) > before
}

// --------------------------------------------------------------- an agent

fn agent(s: &SharedSession, id: &str, params: serde_json::Value) -> serde_json::Value {
    flatcraft_engine::unlocked::execute(s, id, params, Origin::Agent)
        .unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn ticked(h: &AppHarness, name: &str) -> bool {
    tick_box(h, name).accesskit_node().toggled() == Some(Toggled::True)
}

/// What an agent does with the list shows in Jobs without a restart, and the
/// person's ticks and numbers stay.
#[test]
fn the_window_sees_it() {
    let (dir, s, mut h) = window(&[put("Rocket", 8), put("Star", 3)]);
    tick(&mut h, "Rocket");
    type_into(&mut h, "Star", "4");
    h.key_press(Key::Enter);
    h.run_plan();

    let added = agent(&s, "cut_list.add", json!({ "name": "Fox", "count": 2 }));
    h.run_plan();
    row(&h, "Fox");
    assert_eq!(number(&h, "Fox"), "2");
    assert!(ticked(&h, "Rocket") && !ticked(&h, "Fox"));

    // A new name and a new number, also where the person set one before.
    agent(
        &s,
        "cut_list.set",
        json!({ "id": "star", "name": "Moon", "count": 7 }),
    );
    agent(&s, "cut_list.set", json!({ "id": "rocket", "count": 20 }));
    h.run_plan();
    assert_eq!((number(&h, "Moon"), saved(&dir, "Moon")), ("7".into(), 7));
    let rocket = (number(&h, "Rocket"), saved(&dir, "Rocket"));
    assert_eq!(rocket, ("20".into(), 20));
    assert!(ticked(&h, "Rocket"));

    // The person's next number counts again.
    type_into(&mut h, "Moon", "9");
    h.key_press(Key::Enter);
    h.run_plan();
    assert_eq!((number(&h, "Moon"), saved(&dir, "Moon")), ("9".into(), 9));

    agent(&s, "cut_list.remove", json!({ "id": added["id"] }));
    h.run_plan();
    assert!(h.query_by_role_and_label(Role::ListItem, "Fox").is_none());
}

/// A number the person typed is still on its way to the disk when an agent
/// gives another one: the later one stays, in the window and on the disk.
#[test]
fn an_agents_number_is_not_lost_to_an_older_write() {
    let (dir, s, mut h) = window(&[put("Rocket", 8)]);
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let wait = Arc::new(Mutex::new(wait));
    app_mut(&mut h).ui.jobs.cut.writer = list::Writer {
        start: Arc::new(move |job| {
            let wait = Arc::clone(&wait);
            std::thread::spawn(move || {
                let _ = wait.lock().unwrap().recv_timeout(common::WORKER_TIMEOUT);
                job();
            });
            Ok(())
        }),
        ..Default::default()
    };
    type_into(&mut h, "Rocket", "6");
    h.key_press(Key::Enter);
    steps(&mut h, 3);
    agent(&s, "cut_list.set", json!({ "id": "rocket", "count": 10 }));
    steps(&mut h, 3);
    assert_eq!(number(&h, "Rocket"), "10");
    // The old write, then the one that puts it right.
    drop(go);
    h.run_plan();
    assert_eq!(number(&h, "Rocket"), "10");
    assert_eq!(saved(&dir, "Rocket"), 10);
}

/// An agent cuts what the person has ticked: tick and number stay, so the
/// person can see and decide.
#[test]
fn a_cut_of_an_agent_leaves_the_ticks() {
    let (dir, s, mut h) = window(&[put("Rocket", 8), put("Star", 3)]);
    tick(&mut h, "Rocket");
    let made = agent(
        &s,
        "cut_list.cut_together",
        json!({ "entries": [{ "id": "rocket", "count": 2 }] }),
    );
    h.run_plan();
    assert!(ticked(&h, "Rocket"));
    assert_eq!(
        (number(&h, "Rocket"), saved(&dir, "Rocket")),
        ("8".into(), 8)
    );
    // Also when the job ends without a cut.
    agent(&s, "jobs.cancel", json!({ "id": made["job_id"] }));
    h.run_plan();
    assert!(ticked(&h, "Rocket") && !ticked(&h, "Star"));
    assert_eq!(number(&h, "Rocket"), "8");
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
    // In the row, and at the foot, as nothing can be cut with it.
    assert!(h.query_all_by_label_contains("Other force: 31").count() > 0);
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
    h.get_by_label("40 x 30 mm · Cardstock (light)");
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

pub(crate) fn logged(id: &str, name: &str) -> CutEntry {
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

fn done_step(name: &str) -> serde_json::Value {
    json!({
        "name": name, "tool": Tool::Blade, "state": flatcraft_engine::jobs::StepState::Done,
        "material_id": "cardstock-light", "material": "Cardstock (light)",
        "speed": 5, "force": 10, "passes": 1,
        "bounds": { "x0": 0.0, "y0": 0.0, "x1": 40.0, "y1": 30.0 },
    })
}

/// The machine of "Job fine", a long name.
const GARAGE: &str = "The big one in the garage";

/// Puts a job for each answer about its design into the log, and gives what
/// reads those designs: "Job fine" has that of `head`.
fn past_jobs(dir: &tempfile::TempDir, head: Entry) -> kept::Files {
    for id in ["fine", "missing", "kind", "joined", "damaged"] {
        let mut line = serde_json::to_value(logged(id, &format!("Job {id}"))).unwrap();
        if id == "fine" {
            line["steps"] = ["Cut", "Fold"].map(done_step).into();
            line["plotter"] = GARAGE.into();
        }
        let line = serde_json::from_value(line).unwrap();
        cutlog::append(dir.path(), &line).unwrap();
    }
    kept::Files {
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
    }
}

/// A window with an entry "Tag" on Kraft cardstock and "Rocket", and under
/// Recent the [`past_jobs`].
pub(crate) fn with_recent() -> (tempfile::TempDir, SharedSession, AppHarness) {
    let dir = tempfile::tempdir().unwrap();
    let s = listed(&dir, &[kraft("Tag"), put("Rocket", 8)]);
    let head = s.lock().unwrap().cut_list.entries()[1].clone();
    let files = past_jobs(&dir, head);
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

/// Clicks everything of the cut list and of Recent that is no row, dimmed
/// or not.
fn click_around(h: &mut AppHarness) {
    tick(h, "Job fine");
    tick(h, "Rocket");
    row(h, "Rocket").click();
    h.run_plan();
    type_into(h, "Rocket", "4");
    h.key_press(Key::Enter);
    h.run_plan();
    for at in dimmed_spots(h) {
        click_at(h, at.1);
        h.run_plan();
    }
}

/// The dimmed tick boxes, numbers and buttons of Recent, with a name each.
fn dimmed_spots(h: &AppHarness) -> Vec<(&'static str, egui::Pos2)> {
    let count = |name: &str| list::count_name(name);
    let at = |n: egui_kittest::Node<'_>| {
        assert!(n.accesskit_node().is_disabled());
        n.rect().center()
    };
    vec![
        (
            "minus at 1",
            at(button(h, number_box::fewer_name(&count("Job fine")))),
        ),
        ("a tick box", at(tick_box(h, "Job missing"))),
        ("a number", at(field(h, "Job missing"))),
        (
            "a dimmed plus",
            at(button(h, number_box::more_name(&count("Job missing")))),
        ),
    ]
}

#[test]
fn a_dimmed_control_keeps_the_click_from_its_row() {
    let (_d, _s, mut h) = with_recent();
    row(&h, "Job joined").click();
    h.run_plan();
    let picked = app(&h).ui.jobs.picked.clone();
    assert!(picked.is_some());
    let mut wrong = Vec::new();
    for (what, at) in dimmed_spots(&h) {
        click_at(&mut h, at);
        h.run_plan();
        if app(&h).ui.jobs.picked != picked {
            wrong.push(what);
            row(&h, "Job joined").click();
            h.run_plan();
        }
    }
    assert!(wrong.is_empty(), "picked by {wrong:?}");
    // The row itself still picks.
    let name = h.get_by_role_and_label(Role::Label, "Job missing").rect();
    click_at(&mut h, name.center());
    h.run_plan();
    assert_ne!(app(&h).ui.jobs.picked, picked);
}

#[test]
fn a_double_click_on_minus_opens_no_rename() {
    let (dir, _s, mut h) = window(&[put("Rocket", 2)]);
    h.ctx
        .options_mut(|o| o.input_options.max_double_click_delay = 2.0);
    let less = number_box::fewer_name(&list::count_name("Rocket"));
    let at = button(&h, less).rect().center();
    double_click_at(&mut h, at);
    h.run_plan();
    assert_eq!(saved(&dir, "Rocket"), 1);
    let field = h.query_by_role_and_label(Role::TextInput, list::NAME_FIELD);
    assert!(field.is_none());
}

#[test]
fn start_and_pause_still_follow_the_picked_job() {
    let mut w = common::held::held_window();
    fill(&w.dir, &w.s, &w.machine, &[put("Rocket", 8)]);
    let head = w.s.lock().unwrap().cut_list.entries()[0].clone();
    app_mut(&mut w.h).ui.jobs.kept.files = past_jobs(&w.dir, head);
    let job = common::held::send(&w.s, &w.machine);
    let s = w.s.clone();
    let state = move || common::held::job(&s, job).state;
    app_mut(&mut w.h).ui.workspace = Workspace::Jobs;
    step_until(&mut w.h, "the start check", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
    past_quiet(&mut w.h, &w.clock);
    app_mut(&mut w.h).ui.jobs.picked = Some(Pick::new(RowKey::Job(job), Some(0)));
    w.h.run_plan();

    click_around(&mut w.h);
    past_quiet(&mut w.h, &w.clock);
    button(&w.h, bar::START.into()).click();
    step_until(&mut w.h, "Start starts it", |_| {
        matches!(state(), JobState::Running { .. })
    });
    w.h.run_plan();
    // Untick again, so the same clicks tick.
    tick(&mut w.h, "Job fine");
    tick(&mut w.h, "Rocket");
    click_around(&mut w.h);
    button(&w.h, panel::PAUSE.into()).click();
    step_until(&mut w.h, "Pause pauses it", |_| {
        matches!(state(), JobState::Paused { .. })
    });
    common::held::runner(&w.s).stop(job);
}

/// A tick stays in sight when the design of its job goes away: it can be
/// taken back.
#[test]
fn a_tick_without_its_design_can_be_taken_back() {
    let (dir, _s, mut h) = with_recent();
    tick(&mut h, "Job fine");
    let files = &mut app_mut(&mut h).ui.jobs.kept.files;
    files.design = Arc::new(|_, _| Err(NoDesign::Damaged));
    // A new line in the log: every design is looked at again.
    cutlog::append(dir.path(), &logged("new", "Job new")).unwrap();
    step_until(&mut h, "the new job", |h| {
        h.query_by_role_and_label(Role::ListItem, "Job new")
            .is_some()
    });
    h.run_plan();
    let node = |h: &AppHarness| {
        let n = tick_box(h, "Job fine");
        let n = n.accesskit_node();
        (n.toggled(), n.is_disabled())
    };
    assert_eq!(node(&h), (Some(Toggled::True), false));
    tick(&mut h, "Job fine");
    assert_eq!(node(&h), (Some(Toggled::False), true));
    assert!(app(&h).ui.jobs.cut.ticks.ticked().is_empty());
}

// ------------------------------------------------------- the writes

type Job = Box<dyn FnOnce() + Send>;

/// A writer that does with each write what `start` says.
fn writer(start: impl Fn(Job) -> io::Result<()> + Send + Sync + 'static) -> list::Writer {
    list::Writer {
        start: Arc::new(start),
        again_after: Duration::from_millis(1),
        ..list::Writer::default()
    }
}

/// How the thread for a write fails.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Trouble {
    CannotStart,
    Crashes,
}

/// A writer that fails while the number is above 0, which counts down.
fn troubled(trouble: Trouble) -> (Arc<AtomicUsize>, list::Writer) {
    let left = Arc::new(AtomicUsize::new(0));
    let fails = Arc::clone(&left);
    let start = move |job: Job| {
        let less = |n: usize| n.checked_sub(1);
        if fails.try_update(SeqCst, SeqCst, less).is_err() {
            std::thread::spawn(job);
            return Ok(());
        }
        match trouble {
            Trouble::CannotStart => Err(io::Error::other("no thread is free")),
            // As a crash of it shows: the answer never comes.
            Trouble::Crashes => Ok(()),
        }
    };
    (left, writer(start))
}

pub(crate) fn steps(h: &mut AppHarness, n: usize) {
    for _ in 0..n {
        h.step();
        std::thread::sleep(Duration::from_millis(3));
    }
}

/// A click that waits for no thread.
pub(crate) fn quick_click(h: &mut AppHarness, at: egui::Pos2) {
    h.drag_at(at);
    h.step();
    h.drop_at(at);
    steps(h, 3);
}

pub(crate) fn notes(h: &AppHarness, text: &str) -> usize {
    let text = &flatcraft::ui::groups::full(text);
    let toasts = app(h).ui.toasts.iter();
    toasts.filter(|t| t.text.contains(text)).count()
}

/// A number, a removal and its Undo are done once a thread works again.
/// Meanwhile the row shows, and one note says that it is not done yet.
#[test]
fn a_write_that_cannot_be_done_is_done_later() {
    for trouble in [Trouble::CannotStart, Trouble::Crashes] {
        let (dir, _s, mut h) = window(&[put("Rocket", 8), put("Star", 2)]);
        let (left, w) = troubled(trouble);
        app_mut(&mut h).ui.jobs.cut.writer = w;
        left.store(2, SeqCst);
        type_into(&mut h, "Rocket", "9");
        h.key_press(Key::Enter);
        steps(&mut h, 3);
        assert_eq!(notes(&h, "tries again"), 1, "{trouble:?}");
        step_until(&mut h, "the number", |_| saved(&dir, "Rocket") == 9);
        h.run_plan();

        if trouble == Trouble::CannotStart {
            left.store(usize::MAX, SeqCst);
            button(&h, list::remove_name("Star")).click();
            steps(&mut h, 6);
            row(&h, "Star");
            assert_eq!(names(&dir), ["Rocket", "Star"]);
        }
        left.store(1, SeqCst);
        if trouble == Trouble::Crashes {
            button(&h, list::remove_name("Star")).click();
        }
        step_until(&mut h, "the removal", |_| names(&dir) == ["Rocket"]);
        step_until(&mut h, "its note", |h| notes(h, "Star is off") == 1);

        left.store(2, SeqCst);
        h.step();
        let all = h.query_all_by_role_and_label(Role::Button, toasts::UNDO);
        let low = all.max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
        low.unwrap().click();
        step_until(&mut h, "the Undo", |_| names(&dir) == ["Rocket", "Star"]);
    }
}

/// A write that crashes again and again is given back to the person.
#[test]
fn a_write_that_always_crashes_comes_back() {
    let (dir, _s, mut h) = window(&[put("Rocket", 8), put("Star", 2)]);
    let (left, w) = troubled(Trouble::Crashes);
    app_mut(&mut h).ui.jobs.cut.writer = w;
    left.store(usize::MAX, SeqCst);
    button(&h, list::remove_name("Star")).click();
    step_until(&mut h, "it is said", |h| {
        notes(h, "Star is still on the cut list") == 1
    });
    h.run_plan();
    row(&h, "Star");

    left.store(0, SeqCst);
    button(&h, list::remove_name("Star")).click();
    h.run_plan();
    left.store(usize::MAX, SeqCst);
    undo(&mut h);
    step_until(&mut h, "it is said", |h| notes(h, "Star is not back") == 1);
    left.store(0, SeqCst);
    undo(&mut h);
    assert_eq!(names(&dir), ["Rocket", "Star"]);
}

/// FlatCraft closes while no thread can be started.
#[test]
fn closing_without_a_thread_still_writes() {
    let (dir, _s, mut h) = window(&[put("Rocket", 8), put("Star", 2)]);
    let (left, w) = troubled(Trouble::CannotStart);
    app_mut(&mut h).ui.jobs.cut.writer = w;
    left.store(usize::MAX, SeqCst);
    button(&h, list::remove_name("Star")).click();
    steps(&mut h, 3);
    type_into(&mut h, "Rocket", "30");
    eframe::App::on_exit(app_mut(&mut h), None);
    assert_eq!(names(&dir), ["Rocket"]);
    assert_eq!(saved(&dir, "Rocket"), 30);
}

/// FlatCraft closes while a write hangs and no thread can be started: it
/// waits only so long, and nothing newer is written before the write that
/// hangs.
#[test]
fn closing_without_a_thread_does_not_wait_for_a_disk_that_hangs() {
    let (dir, _s, mut h) = window(&[put("Rocket", 8), put("Star", 2)]);
    let starts = AtomicUsize::new(0);
    let hangs = Arc::new(Mutex::new(None));
    let keeps = Arc::clone(&hangs);
    let mut w = writer(move |job| {
        if starts.fetch_add(1, SeqCst) > 0 {
            return Err(io::Error::other("no thread is free"));
        }
        *keeps.lock().unwrap() = Some(job);
        Ok(())
    });
    w.exit_wait = Duration::from_millis(50);
    app_mut(&mut h).ui.jobs.cut.writer = w;
    plus(&mut h, "Rocket");
    // Lets go in the end, so the test ends without the limit too.
    let let_go = Arc::clone(&hangs);
    let (closed, wait) = std::sync::mpsc::channel::<()>();
    let saver = std::thread::spawn(move || {
        let in_time = wait.recv_timeout(Duration::from_secs(20)).is_ok();
        drop(let_go.lock().unwrap().take());
        in_time
    });
    // Not with `type_into`, which waits for the write.
    let at = field(&h, "Star").rect().center();
    quick_click(&mut h, at);
    h.event(egui::Event::Text("30".into()));
    steps(&mut h, 2);
    assert_eq!(number(&h, "Star"), "30");
    eframe::App::on_exit(app_mut(&mut h), None);
    let _ = closed.send(());
    assert!(saver.join().unwrap(), "closing waited for the disk");
    assert_eq!((saved(&dir, "Rocket"), saved(&dir, "Star")), (8, 2));
}

/// A window whose writes wait until the test does them.
fn with_held_writes() -> (tempfile::TempDir, SharedSession, AppHarness, Held) {
    let (dir, s, mut h) = window(&[put("Rocket", 8), put("Star", 2)]);
    let held = Held::default();
    let jobs = Arc::clone(&held.0);
    app_mut(&mut h).ui.jobs.cut.writer = writer(move |job| {
        jobs.lock().unwrap().push(job);
        Ok(())
    });
    (dir, s, h, held)
}

#[derive(Default)]
struct Held(Arc<Mutex<Vec<Job>>>);

impl Held {
    /// Does the write that waits; false without one.
    fn one(&self, h: &mut AppHarness) -> bool {
        let job = self.0.lock().unwrap().pop();
        let any = job.is_some();
        if let Some(job) = job {
            job();
        }
        steps(h, 2);
        any
    }
}

fn plus(h: &mut AppHarness, name: &str) {
    button(h, number_box::more_name(&list::count_name(name))).click();
    steps(h, 2);
}

/// Number, name, removal and Undo while the write before still runs.
#[test]
fn writes_in_a_row_land_in_their_order() {
    let (dir, _s, mut h, held) = with_held_writes();
    plus(&mut h, "Rocket");
    row(&h, "Rocket").focus();
    steps(&mut h, 2);
    h.key_press(Key::F2);
    steps(&mut h, 2);
    h.event(egui::Event::Text("Moon rocket".into()));
    steps(&mut h, 1);
    h.key_press(Key::Enter);
    steps(&mut h, 2);
    plus(&mut h, "Moon rocket");
    button(&h, list::remove_name("Moon rocket")).click();
    steps(&mut h, 2);
    assert!(
        h.query_by_role_and_label(Role::ListItem, "Moon rocket")
            .is_none()
    );
    assert_eq!(saved(&dir, "Rocket"), 8, "nothing is written yet");
    while held.one(&mut h) {}
    assert_eq!(names(&dir), ["Star"]);
    assert_eq!(notes(&h, "Moon rocket is off"), 1);

    let all = h.query_all_by_role_and_label(Role::Button, toasts::UNDO);
    let low = all.max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
    low.unwrap().click();
    steps(&mut h, 2);
    plus(&mut h, "Star");
    held.one(&mut h);
    // The file came back with the last number and name.
    assert_eq!(names(&dir), ["Moon rocket", "Star"]);
    assert_eq!(saved(&dir, "Moon rocket"), 10);
    while held.one(&mut h) {}
    assert_eq!(saved(&dir, "Moon rocket"), 10);
    assert_eq!(saved(&dir, "Star"), 3);
    assert_eq!(number(&h, "Moon rocket"), "10");
}

/// The note has the name the design had when it went.
#[test]
fn the_note_of_a_removal_has_the_name_from_the_file() {
    let (_d, s, mut h, held) = with_held_writes();
    button(&h, list::remove_name("Star")).click();
    steps(&mut h, 2);
    let id = EntryId("star".into());
    flatcraft_engine::cut_list::change(&s, &id, |e| e.name = "Comet".into()).unwrap();
    held.one(&mut h);
    assert_eq!(notes(&h, "Comet is off the cut list."), 1);
}

/// A number or a name changes nothing about what fits together.
#[test]
fn numbers_and_names_check_nothing_again() {
    let (dir, s, mut h) = window(&[put("Rocket", 8), put("Star", 2)]);
    let runs = |h: &AppHarness| app(h).ui.jobs.cut.fit_runs();
    let before = runs(&h);
    assert!(before > 0);
    type_into(&mut h, "Rocket", "9");
    h.key_press(Key::Enter);
    h.run_plan();
    let id = EntryId("star".into());
    let edit = |f: fn(&mut Entry)| flatcraft_engine::cut_list::change(&s, &id, f).unwrap();
    edit(|e| e.name = "Comet".into());
    h.run_plan();
    // A job took one of the two.
    tick(&mut h, "Comet");
    let cut = &mut app_mut(&mut h).ui.jobs.cut;
    let one = [(Row::Entry(id.clone()), 1)];
    cut.ticks.sent(JobId(99), &one, &one);
    cut.numbers_changed();
    h.run_plan();
    assert_eq!(saved(&dir, "Rocket"), 9);
    let left = CutList::load(dir.path()).entries()[1].left;
    assert_eq!(left, Some(1));
    h.get_by_label("1 of 2 left · 40 x 30 mm · Cardstock (light)");
    assert_eq!(runs(&h), before);
    edit(|e| e.job.steps[0].force = Some(31));
    h.run_plan();
    assert_eq!(runs(&h), before + 1);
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

/// A size without its end would be another one: in a narrow panel it is
/// left out whole.
#[test]
fn no_size_is_cut_short() {
    let dir = tempfile::tempdir().unwrap();
    let s = listed(&dir, &[put("Rocket", 500), put("Star", 8), put("Moon", 2)]);
    for (name, left) in [("rocket", 137), ("star", 2)] {
        let id = EntryId(name.into());
        flatcraft_engine::cut_list::change(&s, &id, |e| e.left = Some(left)).unwrap();
    }
    let mut h = window_on(&dir, &s, |a| a);
    let lines = |h: &AppHarness| -> Vec<String> {
        let all = h.query_all_by_role(Role::Label);
        let all = all.filter_map(|n| n.accesskit_node().label().or(n.value()));
        all.filter(|t| t.contains(" left") || t.contains(" mm"))
            .collect()
    };
    let wide = lines(&h);
    assert!(
        wide[0].starts_with("137 of 500 left · 40 x 30 mm · "),
        "{wide:?}"
    );
    narrowest(&mut h);
    let narrow = lines(&h);
    assert_eq!(narrow[0], "137 of 500 left", "{narrow:?}");
    assert!(
        narrow[1].starts_with("2 of 8 left · 40 x 30 mm"),
        "{narrow:?}"
    );
    assert!(narrow[2].starts_with("40 x 30 mm · "), "{narrow:?}");
}

/// The same in the rows of Recent.
#[test]
fn no_size_of_a_job_is_cut_short() {
    let (_d, _s, mut h) = with_recent();
    let line = |h: &AppHarness| -> String {
        let row = row(h, "Job fine").rect();
        let all = h.query_all_by_role(Role::Label);
        let all = all.filter(|n| row.contains(n.rect().center()));
        let mut all = all.filter_map(|n| n.accesskit_node().label().or(n.value()));
        all.find(|t| t.contains(GARAGE)).unwrap_or_default()
    };
    let wide = line(&h);
    assert!(wide.ends_with(" · 40 x 30 mm"), "{wide}");
    narrowest(&mut h);
    let narrow = line(&h);
    assert_eq!(narrow, GARAGE);
}

/// Under each other the two buttons of the foot are as wide, with their
/// words in the middle.
#[test]
fn the_buttons_under_each_other_look_alike() {
    use flatcraft::ui::jobs::together::LAYOUT;
    let (_d, _s, mut h) = window(&[put("Rocket", 2)]);
    tick(&mut h, "Rocket");
    narrowest(&mut h);
    let whole = button(&h, LAYOUT.into()).rect();
    let shapes = &h.output().shapes; // output: painted
    let words = shapes.iter().find_map(|c| match &c.shape {
        egui::Shape::Text(t) if t.galley.text() == LAYOUT => Some(t.visual_bounding_rect()),
        _ => None,
    });
    let off = words.unwrap().center().x - whole.center().x;
    assert!(off.abs() < 2.0, "{off} beside the middle of {whole:?}");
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

// ------------------------------------------------- put on the cut list

/// Layout with three designs of 40 x 30 mm side by side, and an empty list.
struct Mat {
    dir: tempfile::TempDir,
    s: SharedSession,
    h: AppHarness,
    ids: Vec<u64>,
}

const THREE: [&str; 3] = ["Rocket", "Star", "Moon"];

fn run(s: &SharedSession, cmd: &str, params: serde_json::Value) -> serde_json::Value {
    let mut s = s.lock().unwrap();
    s.execute(cmd, params, Origin::User).unwrap()
}

fn mat() -> Mat {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    test_machine(&s);
    let mut ids = Vec::new();
    for (i, name) in THREE.iter().enumerate() {
        let id = run(&s, "object.import_svg", json!({ "svg": SVG, "name": name }));
        let id = id["id"].as_u64().unwrap();
        let to = json!({ "ids": [id], "x_mm": 20.0 + 60.0 * i as f64, "y_mm": 20.0 });
        run(&s, "object.move", to);
        ids.push(id);
    }
    run(&s, "object.select", json!({ "ids": [] }));
    let mut h = harness_with(&dir, s.clone(), |a| a);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    common::to_layout(&mut h);
    let rect = app(&h).ui.prepare.canvas_rect;
    let p = &mut app_mut(&mut h).ui.prepare;
    p.view.px_per_mm = 2.0;
    p.view.offset = rect.center().to_vec2() - egui::vec2(100.0, 35.0) * 2.0;
    p.fit_pending = false;
    h.run_plan();
    Mat { dir, s, h, ids }
}

impl Mat {
    fn select(&mut self, which: &[usize]) {
        let ids: Vec<u64> = which.iter().map(|i| self.ids[*i]).collect();
        run(&self.s, "object.select", json!({ "ids": ids }));
        self.h.run_plan();
    }

    /// Right-clicks the design `i` on the mat.
    fn menu_of(&mut self, i: usize) {
        self.right_click(i, |h| {
            h.run_plan();
        });
    }

    fn right_click(&mut self, i: usize, wait: fn(&mut AppHarness)) {
        let at = kurbo::Point::new(40.0 + 60.0 * i as f64, 35.0);
        let at = app(&self.h).ui.prepare.view.mm_to_screen(at);
        self.h.hover_at(at);
        wait(&mut self.h);
        for pressed in [true, false] {
            self.h.event(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        wait(&mut self.h);
        wait(&mut self.h);
    }

    fn put(&mut self, i: usize) {
        self.menu_of(i);
        press_item(&mut self.h);
        self.h.run_plan();
    }
}

fn snapshot(h: &mut AppHarness) -> flatcraft::ui::prepare::Snapshot {
    let ctx = h.ctx.clone();
    flatcraft::ui::prepare::snapshot(app_mut(h), &ctx)
}

fn item(h: &AppHarness) -> egui_kittest::Node<'_> {
    h.get_by_role_and_label(Role::Button, put_on_list::ITEM)
}

/// Clicks the item without waiting for a thread.
fn press_item(h: &mut AppHarness) {
    item(h).click();
    steps(h, 3);
}

/// The item is dimmed and its card says `why`; a click does nothing.
fn item_says(h: &mut AppHarness, why: &str) {
    assert!(item(h).accesskit_node().is_disabled(), "{why}");
    let at = item(h).rect().center();
    assert!(card_says(h, at, why), "{why}");
    let before = names_of(h);
    click_at(h, at);
    h.run_plan();
    assert_eq!(names_of(h), before);
    h.key_press(Key::Escape);
    h.run_plan();
}

fn names_of(h: &AppHarness) -> Vec<String> {
    let s = app(h).session.lock().unwrap();
    s.cut_list
        .entries()
        .iter()
        .map(|e| e.name.clone())
        .collect()
}

/// The names of the objects of the newest design on the list.
fn newest(dir: &tempfile::TempDir) -> Vec<String> {
    let id = CutList::load(dir.path()).entries()[0].id.clone();
    let design = store::design(dir.path(), &id).unwrap();
    design.objects.iter().map(|o| o.name.clone()).collect()
}

fn open_notes(h: &AppHarness) -> Vec<String> {
    let toasts = app(h).ui.toasts.iter();
    let ours = toasts.filter(|t| t.action == Some(toasts::ToastAction::OpenJobs));
    ours.map(|t| t.text.clone()).collect()
}

fn send_menu(h: &mut AppHarness) {
    button(h, flatcraft::ui::cut::SEND_MENU.into()).click();
    h.run_plan();
}

fn row_menu(h: &mut AppHarness, name: &str) {
    row(h, name).scroll_to_me();
    h.run_plan();
    let at = row(h, name).rect().left_bottom() + egui::vec2(80.0, -8.0);
    h.hover_at(at);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.run_plan();
    h.run_plan();
}

/// The list of `s` holds `n` designs.
fn fill_up(s: &SharedSession, n: usize) {
    let mut s = s.lock().unwrap();
    let taken = take::snapshot(&s, s.doc().id(), None, None).unwrap();
    let (entry, design, _) = taken.finish().unwrap();
    for i in s.cut_list.entries().len()..n {
        let entry = Entry {
            id: EntryId(format!("full-{i}")),
            ..entry.clone()
        };
        s.cut_list.add(entry, &design, b"").unwrap();
    }
}

#[test]
fn from_layout() {
    let mut m = mat();
    // Several selected objects are one design, named after the project.
    m.select(&[0, 1]);
    m.menu_of(1);
    let at = item(&m.h).rect().center();
    assert!(card_says(&mut m.h, at, put_on_list::SELECTED_CARD));
    assert!(put_on_list::SELECTED_CARD.contains("It sends nothing"));
    press_item(&mut m.h);
    m.h.run_plan();
    assert_eq!(names(&m.dir), ["Untitled 1"]);
    assert_eq!(newest(&m.dir), ["Rocket", "Star"]);
    // For the machine that Send would take, also when nobody picked one.
    let on = CutList::load(m.dir.path()).entries()[0]
        .machine_name
        .clone();
    assert_eq!(on, "Workbench test");
    let one = "Untitled 1 is on the cut list in Jobs. 1 design waits there.";
    assert_eq!(open_notes(&m.h), [one]);

    // One that is not selected: the right-click selects it.
    m.put(2);
    assert_eq!(names(&m.dir), ["Moon", "Untitled 1"]);
    assert_eq!(newest(&m.dir), ["Moon"]);
    let two = "Moon is on the cut list in Jobs. 2 designs wait there.";
    // The number of the note before is not right any more.
    assert_eq!(open_notes(&m.h), [two]);
    // Again: a new one on top, nothing is replaced.
    m.put(2);
    assert_eq!(names(&m.dir), ["Moon", "Moon", "Untitled 1"]);
    let note = app(&m.h).ui.toasts.last().unwrap();
    assert_eq!(note.lifetime(), Some(toasts::WARNING_LIFETIME));

    app_mut(&mut m.h)
        .ui
        .prepare
        .panels
        .set_collapsed(flatcraft::ui::rails::SidePanel::Jobs, true);
    button(&m.h, put_on_list::OPEN_JOBS.into()).click();
    m.h.run_plan();
    assert_eq!(app(&m.h).ui.workspace, Workspace::Jobs);
    row(&m.h, "Untitled 1");
    assert!(open_notes(&m.h).is_empty());
}

/// "Open Jobs" shows the newest design also when the panel was scrolled.
#[test]
fn open_jobs_goes_to_the_top_of_the_list() {
    let mut m = mat();
    fill_up(&m.s, 40);
    app_mut(&mut m.h).ui.workspace = Workspace::Jobs;
    m.h.run_plan();
    // The oldest one.
    let rows = m.h.query_all_by_role(Role::ListItem);
    let last = rows.max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
    last.unwrap().scroll_to_me();
    m.h.run_plan();
    common::to_layout(&mut m.h);
    m.h.run_plan();
    m.put(2);
    button(&m.h, put_on_list::OPEN_JOBS.into()).click();
    m.h.run_plan();
    m.h.run_plan();
    let screen = m.h.ctx.content_rect();
    let newest = row(&m.h, "Moon").rect();
    assert!(screen.contains_rect(newest), "{newest:?} in {screen:?}");
}

#[test]
fn from_prepare() {
    let mut m = mat();
    m.select(&[0]);
    app_mut(&mut m.h).ui.workspace = Workspace::Prepare;
    m.h.run_plan();
    send_menu(&mut m.h);
    let at = item(&m.h).rect().center();
    assert!(card_says(&mut m.h, at, put_on_list::WHOLE_CARD));
    assert!(put_on_list::WHOLE_CARD.contains("It sends nothing"));
    // The menu is low in the window: the card stands beside it all the same.
    let card =
        m.h.get_by_label(&flatcraft::ui::groups::full(put_on_list::WHOLE_CARD))
            .rect();
    let row = item(&m.h).rect();
    assert!(!card.intersects(row), "{card:?} covers {row:?}");
    press_item(&mut m.h);
    m.h.run_plan();
    // Not only what is selected.
    assert_eq!(newest(&m.dir), THREE);

    // Send waits for a material that is there; the list does not.
    common::own_type(m.dir.path(), "cardstock-light", KRAFT, "Kraft", |t| t);
    m.s.lock().unwrap().reload_materials();
    run(&m.s, "job.set_material", json!({ "id": KRAFT }));
    let own = m.dir.path().join(flatcraft_materials::own::OWN_DIR);
    std::fs::remove_dir_all(own).unwrap();
    m.s.lock().unwrap().reload_materials();
    m.h.run_plan();
    let snap = snapshot(&mut m.h);
    assert!(flatcraft::ui::cut::send_gate(&app(&m.h).ui.cut, &snap).is_err());
    send_menu(&mut m.h);
    press_item(&mut m.h);
    m.h.run_plan();
    assert_eq!(names(&m.dir), ["Untitled 1", "Untitled 1"]);
    assert_eq!(
        open_notes(&m.h),
        ["Untitled 1 is on the cut list in Jobs. 2 designs wait there."]
    );
}

/// Keeps the newest design of the list as the one of the job "fine".
fn keep_for_the_job(dir: &tempfile::TempDir) {
    use flatcraft_engine::jobs::stored;
    let head = CutList::load(dir.path()).entries()[0].clone();
    let design = store::design(dir.path(), &head.id).unwrap();
    let past = stored::design_path(dir.path(), "fine").unwrap();
    std::fs::create_dir_all(past.parent().unwrap()).unwrap();
    let head = Entry {
        id: EntryId("fine".into()),
        name: "Past Rocket".into(),
        ..head
    };
    store::write_at(&past, &head, &design, b"").unwrap();
}

#[test]
fn from_recent() {
    let (dir, s, mut h) = with_recent();
    keep_for_the_job(&dir);
    let picked = app(&h).ui.jobs.picked.clone();
    row_menu(&mut h, "Job fine");
    let at = item(&h).rect().center();
    assert!(card_says(&mut h, at, put_on_list::JOB_CARD));
    assert!(put_on_list::JOB_CARD.contains("It sends nothing"));
    press_item(&mut h);
    h.run_plan();
    assert_eq!(names(&dir), ["Past Rocket", "Tag", "Rocket"]);
    assert_eq!(open_notes(&h), [note_text("Past Rocket", 3)]);
    assert_eq!(app(&h).ui.jobs.picked, picked, "the menu picks no job");

    for (id, why) in [
        ("missing", NoDesign::Missing),
        ("kind", NoDesign::NotForThisKind),
        ("joined", NoDesign::Joined),
        ("damaged", NoDesign::Damaged),
    ] {
        row_menu(&mut h, &format!("Job {id}"));
        item_says(&mut h, why.text());
    }

    // The same in the menu beside "Run it again", for the whole job.
    let key = || RowKey::Entry("fine".into());
    app_mut(&mut h).ui.jobs.picked = Some(Pick::new(key(), None));
    h.run_plan();
    // The job cannot run again and saves no file, but this works.
    let run = button(&h, panel::action_name(again::RUN_AGAIN, "Job fine"));
    assert!(run.accesskit_node().is_disabled());
    let plain = h.ctx.global_style().visuals.widgets.inactive.weak_bg_fill;
    assert_eq!(chevron_fill(&h, "Job fine"), plain, "it looks usable");
    let at = button(&h, panel::action_name(again::RUN_MENU, "Job fine"));
    let at = at.rect().center();
    assert!(card_says(&mut h, at, again::RUN_MENU_CARD));
    assert!(again::RUN_MENU_CARD.contains("cut list"));
    open_run_menu(&mut h, "Job fine");
    let at = under_run(&h, "Job fine").rect().center();
    let file = panel::action_name(flatcraft::ui::save_file::ITEM, "Job fine");
    assert!(
        button(&h, file).rect().bottom() <= at.y,
        "under Save as file"
    );
    assert!(card_says(&mut h, at, put_on_list::JOB_CARD));
    under_run(&h, "Job fine").click();
    h.run_plan();
    assert_eq!(names(&dir)[..2], ["Past Rocket", "Past Rocket"]);
    assert_eq!(open_notes(&h), [note_text("Past Rocket", 4)]);

    // With a step picked it is still the whole design, and the card says so.
    app_mut(&mut h).ui.jobs.open.insert(key());
    app_mut(&mut h).ui.jobs.picked = Some(Pick::clicked(key(), 0));
    h.run_plan();
    let step = panel::step_name(&app(&h).ui.jobs.picked_row().unwrap().steps[0]);
    open_run_menu(&mut h, &step);
    let at = under_run(&h, "Job fine").rect().center();
    assert!(card_says(&mut h, at, put_on_list::JOB_STEP_CARD));
    assert!(put_on_list::JOB_STEP_CARD.contains("the whole design, with all its steps"));
    under_run(&h, "Job fine").click();
    h.run_plan();
    assert_eq!(open_notes(&h), [note_text("Past Rocket", 5)]);
    row_menu(&mut h, "Job fine");
    let at = item(&h).rect().center();
    assert!(card_says(&mut h, at, put_on_list::JOB_STEP_CARD));
    h.key_press(Key::Escape);
    h.run_plan();

    // Dimmed for the same reason, and then the whole menu looks dimmed.
    let gone = RowKey::Entry("missing".into());
    app_mut(&mut h).ui.jobs.picked = Some(Pick::new(gone, None));
    h.run_plan();
    assert_ne!(chevron_fill(&h, "Job missing"), plain);
    open_run_menu(&mut h, "Job missing");
    let node = under_run(&h, "Job missing");
    assert!(node.accesskit_node().is_disabled());
    let at = node.rect().center();
    assert!(card_says(&mut h, at, NoDesign::Missing.text()));
    h.key_press(Key::Escape);
    h.run_plan();

    fill_up(&s, take::FULL_AT);
    h.run_plan();
    row_menu(&mut h, "Job fine");
    item_says(&mut h, take::FULL);
}

/// Opens the menu beside "Run it again" of `what`.
fn open_run_menu(h: &mut AppHarness, what: &str) {
    button(h, panel::action_name(again::RUN_MENU, what)).click();
    h.run_plan();
}

/// "Put on the cut list" in that menu of the job `name`.
fn under_run<'a>(h: &'a AppHarness, name: &str) -> egui_kittest::Node<'a> {
    button(h, panel::action_name(put_on_list::ITEM, name))
}

/// The fill of the chevron beside "Run it again" of `what`.
fn chevron_fill(h: &AppHarness, what: &str) -> egui::Color32 {
    let at = button(h, panel::action_name(again::RUN_MENU, what)).rect();
    let shapes = common::painted(h).into_iter();
    let mut fills = shapes.filter_map(|s| match s {
        egui::Shape::Rect(r) if at.expand(0.5).contains_rect(r.rect) => Some(r.fill),
        _ => None,
    });
    fills.find(|f| f.a() > 0).expect("the chevron is painted")
}

/// A simulator is no machine: the design goes on the list, and the note says
/// at once what it lacks.
#[test]
fn a_design_without_a_machine_is_said_at_once() {
    let mut m = mat();
    let to = json!({ "id": "simulator:silhouette-cameo-2" });
    run(&m.s, "job.set_plotter", to);
    m.h.run_plan();
    m.put(0);
    assert_eq!(names(&m.dir), ["Rocket"]);
    let note = "Rocket is on the cut list in Jobs. 1 design waits there. It has no machine yet. Pick one in Prepare and put it on the list again.";
    assert_eq!(open_notes(&m.h), [note]);
    // Not for one that has a machine.
    run(&m.s, "job.set_plotter", json!({ "id": "test-machine" }));
    m.h.run_plan();
    m.put(1);
    assert_eq!(open_notes(&m.h), [note_text("Star", 2)]);
}

#[test]
fn dimmed_with_a_reason() {
    let mut m = mat();
    let test = run(
        &m.s,
        "tools.test_patterns",
        json!({ "preset": "peel_test", "place": "free_spot" }),
    );
    let test = test["id"].as_u64().unwrap();
    // The whole design would cut the test too.
    app_mut(&mut m.h).ui.workspace = Workspace::Prepare;
    m.h.run_plan();
    send_menu(&mut m.h);
    item_says(&mut m.h, take::TESTS_STAY);
    common::to_layout(&mut m.h);
    let ids = [m.ids[0], test];
    run(&m.s, "object.select", json!({ "ids": ids }));
    m.h.run_plan();
    m.menu_of(0);
    item_says(&mut m.h, take::TESTS_STAY);

    // Skipped: nothing of it is cut.
    let skip = json!({ "ids": [m.ids[1]], "cut": false });
    run(&m.s, "object.set_cut", skip);
    m.select(&[]);
    m.menu_of(1);
    item_says(&mut m.h, take::NOTHING_CUT);

    // The answer follows the list, not only the project.
    m.menu_of(2);
    assert!(!item(&m.h).accesskit_node().is_disabled());
    m.h.key_press(Key::Escape);
    m.h.run_plan();
    run(&m.s, "object.delete", json!({ "ids": [test] }));
    fill_up(&m.s, take::FULL_AT);
    m.h.run_plan();
    m.menu_of(2);
    item_says(&mut m.h, take::FULL);
    assert!(open_notes(&m.h).is_empty());
}

/// Counts what is opened for a machine, and opens nothing.
#[derive(Clone, Default)]
struct NoMachine(Arc<AtomicUsize>);

impl flatcraft_engine::jobs::TransportFactory for NoMachine {
    fn open(
        &self,
        _machine: &flatcraft_engine::machines::Machine,
        _profile: &flatcraft_device::PlotterProfile,
        _folder: Option<flatcraft_engine::jobs::runner::OutputFolder>,
        _estimate_s: f64,
    ) -> Result<Box<dyn flatcraft_device::Transport + Send>, flatcraft_device::TransportError> {
        self.0.fetch_add(1, SeqCst);
        Err(flatcraft_device::TransportError::NotAvailable(String::new()))
    }
}

#[test]
fn nothing_runs() {
    let mut m = mat();
    let opened = NoMachine::default();
    let transports = Box::new(opened.clone());
    m.s.lock().unwrap().use_transports(transports);
    let doc = |s: &SharedSession| {
        let s = s.lock().unwrap();
        (s.doc().revision(), s.doc().path.clone())
    };
    let before = doc(&m.s);
    m.put(0);
    app_mut(&mut m.h).ui.workspace = Workspace::Prepare;
    m.h.run_plan();
    send_menu(&mut m.h);
    press_item(&mut m.h);
    m.h.run_plan();
    app_mut(&mut m.h).ui.workspace = Workspace::Jobs;
    m.h.run_plan();
    // From a job under Recent.
    keep_for_the_job(&m.dir);
    cutlog::append(m.dir.path(), &logged("fine", "Job fine")).unwrap();
    step_until(&mut m.h, "the job", |h| {
        h.query_by_role_and_label(Role::ListItem, "Job fine")
            .is_some()
    });
    m.h.run_plan();
    row_menu(&mut m.h, "Job fine");
    press_item(&mut m.h);
    m.h.run_plan();
    assert_eq!(names(&m.dir), ["Past Rocket", "Untitled 1", "Rocket"]);
    assert!(common::held::runner(&m.s).jobs().is_empty());
    assert_eq!(opened.0.load(SeqCst), 0);
    // The project was never saved, and nobody asks about that.
    assert!(m.h.query_by_role(Role::Dialog).is_none());
    assert_eq!(doc(&m.s), before);
}

/// The design is the one of the click, whatever happens before it is
/// written.
#[test]
fn a_change_after_the_click_is_not_in_the_design() {
    let mut m = mat();
    let held = Held::default();
    let jobs = Arc::clone(&held.0);
    app_mut(&mut m.h).ui.jobs.cut.writer = writer(move |job| {
        jobs.lock().unwrap().push(job);
        Ok(())
    });
    m.select(&[0, 1]);
    m.menu_of(0);
    press_item(&mut m.h);
    run(&m.s, "object.delete", json!({ "ids": [m.ids[0]] }));
    assert!(names(&m.dir).is_empty() && open_notes(&m.h).is_empty());
    assert!(held.one(&mut m.h));
    assert_eq!(newest(&m.dir), ["Rocket", "Star"]);
}

/// FlatCraft closes right after the click.
#[test]
fn closing_right_after_the_click_keeps_the_design() {
    for trouble in [None, Some(Trouble::CannotStart), Some(Trouble::Crashes)] {
        let mut m = mat();
        m.menu_of(0);
        let (left, w) = troubled(trouble.unwrap_or(Trouble::CannotStart));
        left.store(trouble.is_some().into(), SeqCst);
        app_mut(&mut m.h).ui.jobs.cut.writer = w;
        item(&m.h).click();
        m.h.step();
        // The thread that crashes is the one of the design.
        while trouble == Some(Trouble::Crashes) && left.load(SeqCst) > 0 {
            m.h.step();
        }
        eframe::App::on_exit(app_mut(&mut m.h), None);
        assert_eq!(names(&m.dir), ["Rocket"], "{trouble:?}");
    }
}

/// A design that is lost while FlatCraft closes is named in a warning, as no
/// note can be shown any more.
#[test]
fn closing_warns_about_a_design_it_could_not_keep() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Close {
        Fine,
        /// The disk refuses it while FlatCraft closes.
        Refused,
        /// The disk refused it, and no frame ran since.
        RefusedBefore,
        /// Its write hangs, so the one of a second design never starts.
        Hangs,
        /// No thread can be started at all, and the disk refuses it.
        NoThread,
    }
    for close in [
        Close::Fine,
        Close::Refused,
        Close::RefusedBefore,
        Close::Hangs,
        Close::NoThread,
    ] {
        let mut m = mat();
        m.menu_of(0);
        let refused = [Close::Refused, Close::RefusedBefore, Close::NoThread];
        if refused.contains(&close) {
            let folder = m.dir.path().join(store::DIR);
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::write(&folder, b"in the way").unwrap();
        }
        let starts = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&starts);
        let kept = Mutex::new(Vec::new());
        let mut w = writer(move |job| {
            let first = count.fetch_add(1, SeqCst) == 0;
            match close {
                Close::Hangs => kept.lock().unwrap().push(job),
                Close::NoThread => return Err(io::Error::other("no thread is free")),
                Close::Fine | Close::Refused if first => {
                    return Err(io::Error::other("no thread is free"));
                }
                _ => job(),
            }
            Ok(())
        });
        w.again_after = Duration::from_secs(60);
        w.exit_wait = Duration::from_millis(if close == Close::Hangs { 50 } else { 20_000 });
        let warned = Arc::new(Mutex::new(Vec::new()));
        let all = Arc::clone(&warned);
        w.warn = Arc::new(move |text| all.lock().unwrap().push(text.to_string()));
        app_mut(&mut m.h).ui.jobs.cut.writer = w;
        item(&m.h).click();
        while starts.load(SeqCst) == 0 {
            m.h.step();
        }
        if close == Close::Hangs {
            m.right_click(1, |h| steps(h, 4));
            item(&m.h).click();
            m.h.step();
        }
        assert!(warned.lock().unwrap().is_empty(), "{close:?}");
        eframe::App::on_exit(app_mut(&mut m.h), None);
        let warned = warned.lock().unwrap().clone();
        if close == Close::Fine {
            assert_eq!(names(&m.dir), ["Rocket"]);
            assert!(warned.is_empty(), "{warned:?}");
        } else if close == Close::Hangs {
            // The first one may still land, the second one cannot.
            let says = [
                "the design 'Rocket' was not finished before FlatCraft closed, look at the list next time",
                "the design 'Star' is not on the cut list: it was not written before FlatCraft closed",
            ];
            assert_eq!(warned, says);
        } else {
            assert_eq!(warned.len(), 1, "{close:?}: {warned:?}");
            assert!(warned[0].contains("'Rocket'"), "{close:?}: {warned:?}");
        }
    }
}

#[test]
fn a_design_that_cannot_be_written_is_said() {
    // The disk.
    let mut m = mat();
    let folder = m.dir.path().join(store::DIR);
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::write(&folder, b"in the way").unwrap();
    m.put(0);
    assert_eq!(notes(&m.h, "Rocket is not on the cut list."), 1);
    assert_eq!(app(&m.h).ui.toasts.len(), 1);
    assert_eq!(app(&m.h).ui.toasts[0].lifetime(), None);

    // A thread that crashes is not tried again.
    let mut m = mat();
    let (left, w) = troubled(Trouble::Crashes);
    left.store(1, SeqCst);
    app_mut(&mut m.h).ui.jobs.cut.writer = w;
    m.put(0);
    assert_eq!(notes(&m.h, "Rocket is not on the cut list."), 1);
    assert_eq!(app(&m.h).ui.toasts.len(), 1);
    assert!(names(&m.dir).is_empty());

    // Without a thread it is said once, and done later.
    let mut m = mat();
    let (left, w) = troubled(Trouble::CannotStart);
    left.store(3, SeqCst);
    app_mut(&mut m.h).ui.jobs.cut.writer = w;
    m.menu_of(0);
    press_item(&mut m.h);
    step_until(&mut m.h, "it is on the list", |h| !open_notes(h).is_empty());
    assert_eq!(notes(&m.h, "tries again"), 1);
    assert_eq!(names(&m.dir), ["Rocket"]);
}

/// The list fills up between the click and the write: the last place goes
/// to the first one.
#[test]
fn a_list_that_fills_up_meanwhile() {
    let mut m = mat();
    fill_up(&m.s, take::FULL_AT - 1);
    m.h.run_plan();
    m.menu_of(0);
    let held = Held::default();
    let jobs = Arc::clone(&held.0);
    app_mut(&mut m.h).ui.jobs.cut.writer = writer(move |job| {
        jobs.lock().unwrap().push(job);
        Ok(())
    });
    press_item(&mut m.h);
    fill_up(&m.s, take::FULL_AT);
    assert!(held.one(&mut m.h));
    assert_eq!(notes(&m.h, take::FULL), 1);
    assert_eq!(names(&m.dir).len(), take::FULL_AT);
}

/// File > Put on the Cut List: the selected objects in Layout, the whole
/// design in Prepare, nothing anywhere else.
#[test]
fn from_the_menu_bar() {
    use flatcraft::ui::Action;
    let mut m = mat();
    let id = m.s.lock().unwrap().doc().id();
    let asks = |m: &mut Mat, w: Workspace| {
        app_mut(&mut m.h).ui.workspace = w;
        m.h.run_plan();
        let snap = snapshot(&mut m.h);
        put_on_list::of_menu(w, &snap)
    };
    assert!(
        asks(&mut m, Workspace::Layout).is_none(),
        "nothing selected"
    );
    m.select(&[1]);
    let only = |a: Option<Action>| match a {
        Some(Action::PutOnCutList { doc_id, only }) if doc_id == id => only,
        a => panic!("{a:?}"),
    };
    assert_eq!(only(asks(&mut m, Workspace::Layout)), Some(vec![m.ids[1]]));
    assert_eq!(only(asks(&mut m, Workspace::Prepare)), None);
    assert!(asks(&mut m, Workspace::Jobs).is_none());
}

/// A check that finds no thread is tried again after a while, not in every
/// frame.
#[test]
fn a_check_without_a_thread_waits_before_the_next_try() {
    let (_dir, s, mut h) = window(&[put("Rocket", 1)]);
    let tries = Arc::new(AtomicUsize::new(0));
    let count = tries.clone();
    app_mut(&mut h).ui.jobs.cut.checker = list::Checker {
        start: Arc::new(move |_| {
            count.fetch_add(1, SeqCst);
            Err(io::Error::other("no thread"))
        }),
        again_after: Duration::from_secs(600),
        ..list::Checker::default()
    };
    let id = s.lock().unwrap().cut_list.entries()[0].id.clone();
    let turn = |e: &mut Entry| e.job.mirror_for_plain = !e.job.mirror_for_plain;
    flatcraft_engine::cut_list::change(&s, &id, turn).unwrap();
    for _ in 0..20 {
        h.step();
    }
    // One for the check, one for the look at the folder.
    let n = tries.load(SeqCst);
    assert!((1..=2).contains(&n), "{n}");
}

/// Jobs is left while the list is read again: that ends too.
#[test]
fn a_look_at_the_folder_ends_after_jobs_is_left() {
    let (_dir, s, mut h) = window(&[put("Rocket", 1)]);
    let held: Arc<Mutex<Vec<Job>>> = Arc::default();
    let jobs = Arc::clone(&held);
    app_mut(&mut h).ui.jobs.cut.checker.start = Arc::new(move |job| {
        jobs.lock().unwrap().push(job);
        Ok(())
    });
    let id = s.lock().unwrap().cut_list.entries()[0].id.clone();
    flatcraft_engine::cut_list::change(&s, &id, |e| e.count = 2).unwrap();
    step_until(&mut h, "the look", |_| !held.lock().unwrap().is_empty());
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    steps(&mut h, 2);
    let jobs = std::mem::take(&mut *held.lock().unwrap());
    jobs.into_iter().for_each(|job| job());
    step_until(&mut h, "the end of it", |h| !app(h).ui.jobs.cut.busy());
}
