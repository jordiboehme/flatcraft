//! The card "Which blade is in your ...?" in Prepare and in Machines, and
//! its line in the start check. The rules for when it asks are tested in
//! the engine (`blade_question`).

use crate::common;
use common::held::{self, Hold, HoldAll, LetGo, add_machine};
use common::jobs::{Clock, harness_with_clock, past_quiet, press, step_until};
use common::{AppHarness, RunPlan, app, app_mut, harness_sized, import_square, session};

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::blade_question as text;
use flatcraft::ui::cut::SEND_REST;
use flatcraft::ui::inspector::pattern::switch_card;
use flatcraft::ui::settings_window;
use flatcraft_core::document::Tool;
use flatcraft_core::test_pattern::PatternTest;
use flatcraft_engine::jobs::state::JobState;
use flatcraft_engine::machine_tools::{BLADE_TIP, BladeOfJob, BladeQuestion, JOB_RUNS, NewTool};
use flatcraft_engine::machines::{FILE_NAME, Machine, MachineId};
use flatcraft_engine::patterns::GuideSetting;
use flatcraft_engine::prefs::PanelUser;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::json;
use std::time::Duration;

const JINKA: &str = "jinka-xl-pro-721";
const VEVOR: &str = "vevor-sk-720t";
const CAMEO: &str = "silhouette-cameo-2";
const FILE: &str = "file-output-hpgl";
const ASKS: &str = "Which blade is in your Garage?";

/// A square that goes to the machine "Garage" of `preset`.
fn garage(dir: &tempfile::TempDir, preset: &str) -> (SharedSession, MachineId) {
    let s = session(dir);
    import_square(&s);
    let id = add_machine(&s, preset, "Garage", None);
    held::run(&s, "job.set_plotter", json!({ "id": preset }));
    (s, id)
}

fn window(
    dir: &tempfile::TempDir,
    s: &SharedSession,
    id: &MachineId,
    at: Workspace,
    size: [f32; 2],
) -> AppHarness {
    let mut h = harness_sized(dir, s.clone(), size, 8, |a| a);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    app_mut(&mut h).ui.manage.selected = Some(id.clone());
    app_mut(&mut h).ui.workspace = at;
    run(&mut h);
    h
}

fn machines(dir: &tempfile::TempDir, s: &SharedSession, id: &MachineId) -> AppHarness {
    window(dir, s, id, Workspace::Machines, [1400.0, 1000.0])
}

fn prepare(dir: &tempfile::TempDir, s: &SharedSession, id: &MachineId) -> AppHarness {
    window(dir, s, id, Workspace::Prepare, [1400.0, 1000.0])
}

fn run(h: &mut AppHarness) {
    h.run_plan();
    h.run_plan();
}

fn to_jobs(h: &mut AppHarness) {
    go(h, Workspace::Jobs);
}

fn go(h: &mut AppHarness, at: Workspace) {
    app_mut(h).ui.workspace = at;
    run(h);
}

fn click(h: &mut AppHarness, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    run(h);
}

/// The Undo of the notice, drawn after the one of the app bar.
fn undo(h: &mut AppHarness) {
    h.query_all_by_role_and_label(Role::Button, "Undo")
        .last()
        .unwrap()
        .click();
    run(h);
}

fn count(h: &AppHarness, text: &str) -> usize {
    h.query_all_by_label_contains(text).count()
}

fn card_says(h: &mut AppHarness, label: &str, text: &str) -> bool {
    let text = &flatcraft::ui::groups::full(text);
    h.hover_at(egui::pos2(1.0, 1.0));
    run(h);
    let before = count(h, text);
    let at = h.get_by_role_and_label(Role::Button, label).rect().center();
    h.hover_at(at);
    run(h);
    count(h, text) > before
}

/// Picks the blade that is in the machine in its list of tools.
fn show_the_blade(h: &mut AppHarness, s: &SharedSession, id: &MachineId) {
    let name = machine(s, id).blade_tool().unwrap().name.clone();
    let marked = format!("{name}, in the machine");
    h.query_all_by_role(Role::Button)
        .find(|n| {
            let l = n.accesskit_node().label().unwrap_or_default();
            l == name || l == marked
        })
        .unwrap_or_else(|| panic!("no row {name}"))
        .click();
    run(h);
}

fn blades_open(h: &AppHarness) -> bool {
    let search = "Search the blades";
    h.query_by_role_and_label(Role::TextInput, search).is_some()
}

fn open_blades(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::ComboBox, "Blade").click();
    run(h);
    assert!(blades_open(h));
}

fn pick_blade(h: &mut AppHarness, name: &str) {
    // The list may have to scroll to it, like a person does.
    h.get_by_role_and_label(Role::ListBoxOption, name)
        .scroll_to_me();
    run(h);
    h.get_by_role_and_label(Role::ListBoxOption, name).click();
    run(h);
    assert!(!blades_open(h), "{name}");
}

fn type_offset(h: &mut AppHarness, value: &str) {
    h.get_by_role_and_label(Role::TextInput, text::OFFSET)
        .click();
    run(h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_role_and_label(Role::TextInput, text::OFFSET)
        .type_text(value);
    run(h);
}

fn machine(s: &SharedSession, id: &MachineId) -> Machine {
    s.lock().unwrap().machines.get(id).unwrap().clone()
}

fn file(dir: &tempfile::TempDir) -> String {
    std::fs::read_to_string(dir.path().join(FILE_NAME)).unwrap()
}

/// The offset of the blade the machine cuts with, if it has its own.
fn offset(s: &SharedSession, id: &MachineId) -> Option<f64> {
    machine(s, id).blade_tool().and_then(|t| t.offset_mm)
}

#[test]
fn the_card_says_why_in_two_sentences() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = garage(&dir, JINKA);
    let mut h = prepare(&dir, &s, &id);
    let why = "The tip of a blade trails a little behind its middle, and how far depends on the blade. With the wrong value small circles do not close.";
    for at in [Workspace::Prepare, Workspace::Machines] {
        go(&mut h, at);
        assert!(h.query_by_label(why).is_some(), "{at:?}");
    }
}

#[test]
fn a_click_on_45_sets_the_offset_of_the_blade_file() {
    for at in [Workspace::Prepare, Workspace::Machines] {
        let dir = tempfile::tempdir().unwrap();
        let (s, id) = garage(&dir, JINKA);
        let before = file(&dir);
        let mut h = window(&dir, &s, &id, at, [1400.0, 1000.0]);
        assert_eq!(count(&h, ASKS), 1, "{at:?}");
        assert_eq!(count(&h, text::WHY_IT_MATTERS), 1);
        assert!(card_says(&mut h, "45°", "in this machine to 0.38 mm."));
        assert_eq!(file(&dir), before, "looking at it changes nothing");
        click(&mut h, "45°");
        assert_eq!(offset(&s, &id), Some(0.38));
        assert_eq!(count(&h, "Set to 0.38 mm for a 45° blade."), 1);
        for place in [Workspace::Prepare, Workspace::Machines] {
            go(&mut h, place);
            assert_eq!(count(&h, ASKS), 0, "{place:?}");
        }
        // Undo: as before, and the question is there again.
        undo(&mut h);
        assert_eq!(offset(&s, &id), None);
        assert_eq!(count(&h, "Set to 0.38 mm"), 0);
        assert_eq!(count(&h, ASKS), 1);
        click(&mut h, "60°");
        assert_eq!(offset(&s, &id), Some(0.23));
    }
}

const PACKET: &str = "Does the packet name another offset? Then take that one.";
const THICK: &str = "Blades for thick material often have 0.5 mm.";
const CHANGE: &str = "Change...";

/// Nowhere does the app say which manual a value is from.
#[test]
fn no_source_is_shown() {
    let named = |h: &AppHarness| {
        let words = ["manual", "From the", "source"];
        words.into_iter().find(|w| count(h, w) > 0)
    };
    for preset in [JINKA, VEVOR, "skycut-makercraft"] {
        let dir = tempfile::tempdir().unwrap();
        let (s, id) = garage(&dir, preset);
        let mut h = machines(&dir, &s, &id);
        click(&mut h, "Add tool...");
        for angle in ["45° blade", "60° blade"] {
            open_blades(&mut h);
            for maker in ["GCC", "Graphtec", "Mimaki", "Roland", "Siser", "Summa"] {
                if maker != "GCC" {
                    // Fold the one before, so the next is in view.
                    let all = h.query_all_by_role(Role::Button);
                    let open = |n: &egui_kittest::Node<'_>| {
                        n.accesskit_node().data().is_expanded() == Some(true)
                    };
                    let last = all.rev().find(open);
                    if let Some(last) = last {
                        last.click();
                    }
                    run(&mut h);
                }
                click(&mut h, maker);
                assert_eq!(named(&h), None, "{maker}");
            }
            // Opened again it is at its top, everything folded.
            h.key_press(Key::Escape);
            run(&mut h);
            open_blades(&mut h);
            pick_blade(&mut h, angle);
            assert_eq!(named(&h), None, "Add tool... {angle} {preset}");
            assert_eq!(count(&h, PACKET), 1, "{angle} {preset}");
        }
        press(&mut h, "Cancel");
        run(&mut h);
        for angle in ["45°", "60°"] {
            assert!(card_says(&mut h, angle, "Sets the offset of the blade"));
            assert_eq!(named(&h), None, "card {angle} {preset}");
            click(&mut h, angle);
            assert_eq!(count(&h, "Set to 0."), 1);
            assert_eq!(named(&h), None, "notice {angle} {preset}");
            undo(&mut h);
        }
    }
}

#[test]
fn the_notice_names_the_packet() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = garage(&dir, VEVOR);
    let mut h = prepare(&dir, &s, &id);
    click(&mut h, "45°");
    assert_eq!(count(&h, "Set to 0.25 mm for a 45° blade."), 1);
    assert_eq!((count(&h, PACKET), count(&h, THICK)), (1, 0));
    undo(&mut h);
    click(&mut h, "60°");
    assert_eq!(count(&h, "Set to 0.25 mm for a 60° blade."), 1);
    assert_eq!((count(&h, PACKET), count(&h, THICK)), (1, 1));
    // The way to another value: the field of the blade, beside the Undo.
    let change = h.get_by_role_and_label(Role::Button, CHANGE).rect();
    let undo = h.query_all_by_role_and_label(Role::Button, "Undo");
    let undo = undo.last().unwrap().rect();
    assert!((undo.center().y - change.center().y).abs() < 1.0 && !undo.intersects(change));
    click(&mut h, CHANGE);
    assert_eq!(app(&h).ui.workspace, Workspace::Machines);
    let field = h.get_by_role_and_label(Role::TextInput, text::OFFSET);
    assert!(field.accesskit_node().is_focused());
    assert_eq!(field.accesskit_node().value().as_deref(), Some("0.25"));
    // It would not be true any more.
    assert_eq!(count(&h, "Set to 0.25 mm"), 0);
    type_offset(&mut h, "0.5");
    h.key_press(Key::Enter);
    run(&mut h);
    assert_eq!(offset(&s, &id), Some(0.5));
    assert_eq!(count(&h, ASKS), 0);
}

/// The blade was taken off the list while the notice stood there.
#[test]
fn change_says_when_the_blade_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = garage(&dir, VEVOR);
    let mut h = prepare(&dir, &s, &id);
    click(&mut h, "45°");
    {
        let mut g = s.lock().unwrap();
        let first = g.machines.get(&id).unwrap().blade_tool().unwrap();
        let first = first.id.clone();
        let new = NewTool::Blade {
            numbered_cap: false,
            angle_deg: 60.0,
            offset_mm: 0.5,
            name: "Another".into(),
        };
        let other = g.add_tool(&id, new, None).unwrap();
        g.put_tool_in(&id, &other).unwrap();
        g.remove_tool(&id, &first).unwrap();
    }
    run(&mut h);
    click(&mut h, CHANGE);
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
    assert_eq!(count(&h, text::BLADE_GONE), 1);
    assert_eq!(count(&h, "Set to 0.25 mm"), 0);
}

/// The blade files, with an offset for the plotters or without any.
fn blade_files(s: &SharedSession, offsets: bool) {
    let mut db = (*flatcraft_materials::Database::shipped()).clone();
    for blade in db.blades.values_mut().filter(|_| !offsets) {
        blade.offsets.clear();
    }
    let mut g = s.lock().unwrap();
    let own = g.materials.data.own.clone();
    let db = vec![std::sync::Arc::new(db)];
    g.replace_materials(flatcraft_materials::Materials::new(db, own));
}

/// Garage where no blade file names an offset.
fn no_offsets_garage(dir: &tempfile::TempDir) -> (SharedSession, MachineId) {
    let (s, id) = garage(dir, JINKA);
    blade_files(&s, false);
    (s, id)
}

/// Garage is a Silhouette whose blade FlatCraft steers.
fn silhouette_garage(dir: &tempfile::TempDir) -> (SharedSession, MachineId) {
    let plotters = dir.path().join("profiles/plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    let text = format!(
        "id = \"mine\"\nname = \"mine\"\ninherits = \"{CAMEO}\"\nknife_compensation = {{ Host = {{ offset_mm = 0.45, pivot_threshold_deg = 0.0 }} }}\n"
    );
    std::fs::write(plotters.join("mine.toml"), text).unwrap();
    garage(dir, "mine")
}

#[test]
fn no_value_known_asks_for_the_offset() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = no_offsets_garage(&dir);
    let before = file(&dir);
    let mut h = prepare(&dir, &s, &id);
    click(&mut h, "45°");
    assert_eq!(count(&h, &text::where_to_find(45.0)), 1);
    assert_eq!(count(&h, ASKS), 1);
    assert_eq!(file(&dir), before, "nothing is guessed");
    // Set waits for a value, and one that cannot be is refused in place.
    let set = h.get_by_role_and_label(Role::Button, text::SET);
    assert!(set.accesskit_node().is_disabled());
    type_offset(&mut h, "50");
    click(&mut h, text::SET);
    assert_eq!(count(&h, "The offset goes above 0"), 1);
    assert_eq!(file(&dir), before);
    // Back shows the four answers again.
    click(&mut h, text::BACK);
    assert_eq!(count(&h, text::WHY_IT_MATTERS), 1);
    click(&mut h, "45°");
    type_offset(&mut h, "0.3");
    h.key_press(Key::Enter);
    run(&mut h);
    assert_eq!(offset(&s, &id), Some(0.3));
    assert_eq!(count(&h, "Set to 0.3 mm for a 45° blade."), 1);
    assert_eq!(count(&h, PACKET), 0, "the person has just looked");
    assert_eq!(count(&h, ASKS), 0);
}

#[test]
fn i_dont_know_and_the_x_change_nothing() {
    for button in [text::UNKNOWN, text::PUT_AWAY] {
        for at in [Workspace::Prepare, Workspace::Machines] {
            let dir = tempfile::tempdir().unwrap();
            let (s, id) = garage(&dir, JINKA);
            let before = machine(&s, &id);
            let mut h = window(&dir, &s, &id, at, [1400.0, 1000.0]);
            click(&mut h, button);
            assert_eq!(count(&h, ASKS), 0, "{button} {at:?}");
            let mut after = machine(&s, &id);
            assert!(after.remembered.blade_answered);
            after.remembered.blade_answered = false;
            assert_eq!(after, before);
            // Its note has an Undo too.
            assert_eq!(count(&h, text::PUT_AWAY_NOTE), 1);
            undo(&mut h);
            assert_eq!(count(&h, ASKS), 1);
        }
    }
}

#[test]
fn another_one_opens_the_blade_with_its_offset() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = garage(&dir, JINKA);
    let mut h = prepare(&dir, &s, &id);
    click(&mut h, text::ANOTHER);
    assert_eq!(app(&h).ui.workspace, Workspace::Machines);
    assert_eq!(offset(&s, &id), None);
    assert_eq!(count(&h, ASKS), 1, "it is not answered yet");
    // The list of blades is open. "Other blade" leads to the offset.
    let left = |role, label| h.get_by_role_and_label(role, label).rect().left();
    let offset_at = left(Role::TextInput, text::OFFSET);
    assert_eq!(
        left(Role::ComboBox, "Blade"),
        offset_at,
        "in the column of the values"
    );
    assert!(blades_open(&h));
    pick_blade(&mut h, "Other blade");
    assert_eq!(count(&h, ASKS), 1);
    let field = h.get_by_role_and_label(Role::TextInput, text::OFFSET);
    assert!(field.accesskit_node().is_focused());
    assert_eq!(field.accesskit_node().value().as_deref(), Some("0.23"));
    // Enter keeps the value that is there: that is an answer.
    h.key_press(Key::Enter);
    run(&mut h);
    assert_eq!(offset(&s, &id), Some(0.23));
    assert_eq!(count(&h, ASKS), 0);
}

#[test]
fn a_plotter_that_steers_itself_shows_no_card() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = garage(&dir, CAMEO);
    let mut h = prepare(&dir, &s, &id);
    assert_eq!(count(&h, ASKS), 0);
    go(&mut h, Workspace::Machines);
    assert_eq!(count(&h, ASKS), 0);
}

/// Nor does a Silhouette whose blade FlatCraft steers: its offset is known.
/// Its blade can still be picked in Machines, and a file says nothing.
#[test]
fn a_silhouette_shows_no_card() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = silhouette_garage(&dir);
    let mut h = prepare(&dir, &s, &id);
    assert_eq!(count(&h, ASKS), 0);
    go(&mut h, Workspace::Machines);
    assert_eq!(count(&h, ASKS), 0);
    s.lock().unwrap().list_the_blade(&id).unwrap();
    run(&mut h);
    show_the_blade(&mut h, &s, &id);
    open_blades(&mut h);
    click(&mut h, "Graphtec");
    pick_blade(&mut h, "Graphtec CB09");
    assert_eq!(offset(&s, &id), Some(0.45));
}

/// "Add tool..." asks for the angle of the blade that is in the machine. That
/// sets no offset, so the question stays.
#[test]
fn an_angle_said_in_the_dialog_is_one_click_from_its_offset() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = garage(&dir, JINKA);
    let mut h = machines(&dir, &s, &id);
    click(&mut h, "Add tool...");
    let there = "The blade in the machine now: 45°";
    h.get_by_role_and_label(Role::RadioButton, there).click();
    run(&mut h);
    click(&mut h, "Add tool");
    let blade = machine(&s, &id).blade_tool().unwrap().clone();
    assert_eq!((blade.angle_deg, blade.offset_mm), (Some(45.0), None));
    app_mut(&mut h).ui.toasts.clear();
    for at in [Workspace::Prepare, Workspace::Machines] {
        go(&mut h, at);
        assert_eq!(count(&h, ASKS), 1, "{at:?}");
    }
    // The field of the tool says what is known.
    show_the_blade(&mut h, &s, &id);
    let shown = h.get_by_role_and_label(Role::ComboBox, "Blade");
    let shown = shown.accesskit_node().value();
    assert_eq!(shown.as_deref(), Some("45° blade"));
    click(&mut h, "45°");
    assert_eq!(offset(&s, &id), Some(0.38));
    assert_eq!(count(&h, ASKS), 0);
}

/// A long name wraps, and in the smallest window all four buttons are there.
#[test]
fn the_card_fits_the_smallest_window() {
    for at in [Workspace::Prepare, Workspace::Machines] {
        let dir = tempfile::tempdir().unwrap();
        let (s, id) = garage(&dir, JINKA);
        let long = "The big old cutter behind the shelves in the garage";
        {
            let mut g = s.lock().unwrap();
            g.machines.rename(&id, long).unwrap();
            g.machines.save(dir.path()).unwrap();
            // A window this small folds the Plan panel until it is opened.
            g.prefs.panel_cut = PanelUser::Open;
        }
        let h = window(&dir, &s, &id, at, flatcraft::ui::MIN_WINDOW);
        let title = h
            .get_by_label_contains("Which blade is in your The big")
            .rect();
        let x = h.get_by_role_and_label(Role::Button, text::PUT_AWAY).rect();
        assert!(title.right() <= x.left() + 0.5, "{at:?} {title:?} {x:?}");
        let mut last = title;
        for b in ["45°", "60°", text::ANOTHER, text::UNKNOWN] {
            let r = h.get_by_role_and_label(Role::Button, b).rect();
            assert!(
                r.left() >= title.left() - 0.5 && r.right() <= x.right() + 0.5,
                "{at:?} {b}"
            );
            assert!(!last.intersects(r.shrink(0.5)), "{at:?} {b}");
            last = r;
        }
    }
}

/// A window past its Send to Garage: the start check shows in Jobs. The
/// steps hold until the test ends.
fn sent(dir: &tempfile::TempDir, s: &SharedSession) -> (AppHarness, Clock, LetGo) {
    let hold = Hold::default();
    s.lock()
        .unwrap()
        .use_transports(Box::new(HoldAll(hold.clone())));
    let (mut h, clock) = harness_with_clock(dir, s.clone());
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    go(&mut h, Workspace::Prepare);
    click(&mut h, "Send to Garage");
    step_until(&mut h, "a start check", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
    to_jobs(&mut h);
    past_quiet(&mut h, &clock);
    (h, clock, LetGo(hold))
}

const LINE: &str = "FlatCraft does not know which blade is in your Garage.";

fn start(h: &mut AppHarness) {
    let job = app(h).ui.start_check.cards[0].job;
    app_mut(h).ui.start_check.cards[0].ticked = [true; 4];
    h.run_plan();
    press(h, "Start");
    let runner = app(h).session.lock().unwrap().jobs.clone();
    step_until(h, "the job starts", |_| {
        !matches!(runner.get(job).unwrap().state, JobState::Waiting(_))
    });
}

#[test]
fn a_sent_job_counts_as_an_answer() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = garage(&dir, JINKA);
    let (mut h, _clock, _go) = sent(&dir, &s);
    // Sent and not started: the question is still open.
    assert!(!machine(&s, &id).remembered.blade_answered);
    start(&mut h);
    run(&mut h);
    assert!(machine(&s, &id).remembered.blade_answered);
    assert!(file(&dir).contains("blade_answered = true"));
    assert_eq!(offset(&s, &id), None, "the blade is still not known");
    for at in [Workspace::Prepare, Workspace::Machines] {
        go(&mut h, at);
        assert_eq!(count(&h, ASKS), 0, "{at:?}");
    }
}

#[test]
fn the_start_check_says_it_once() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = garage(&dir, JINKA);
    let (mut h, clock, go) = sent(&dir, &s);
    assert_eq!(count(&h, LINE), 1);
    assert_eq!(count(&h, ASKS), 0, "the line, not the card");
    start(&mut h);
    go.0.release();
    let runner = s.lock().unwrap().jobs.clone();
    step_until(&mut h, "the job ends", |_| {
        runner.jobs().iter().all(|j| !j.state.is_active())
    });
    held::send(&s, &id);
    to_jobs(&mut h);
    step_until(&mut h, "the next start check", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
    past_quiet(&mut h, &clock);
    assert_eq!(app(&h).ui.start_check.cards.len(), 1);
    assert_eq!(count(&h, LINE), 0);
}

/// The line about the blade nobody named stands over what to set on the panel.
#[test]
fn the_start_check_has_the_line_of_the_panel_too() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = garage(&dir, JINKA);
    held::run(
        &s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    let (h, _clock, _go) = sent(&dir, &s);
    let panel = "Set on the panel: about 70 g and 200 mm/s. Let the blade stick out 0.15 mm.";
    let blade = h.get_by_label_contains(LINE).rect();
    assert!(blade.bottom() <= h.get_by_label(panel).rect().top());
}

/// The blade is picked while the start check waits.
#[test]
fn a_waiting_job_names_the_offset_it_was_made_with() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = garage(&dir, JINKA);
    let (mut h, _clock, _go) = sent(&dir, &s);
    assert_eq!(count(&h, LINE), 1);
    go(&mut h, Workspace::Machines);
    click(&mut h, "45°");
    assert_eq!(offset(&s, &id), Some(0.38));
    to_jobs(&mut h);
    run(&mut h);
    assert_eq!(count(&h, LINE), 0);
    let older = "This job was made with a blade offset of 0.23 mm, and your blade has 0.38 mm now. To use that, cancel this job and send it again.";
    assert_eq!(count(&h, older), 1);
}

/// HPGL File Output in Garage, saving into a folder of its own.
fn file_garage(dir: &tempfile::TempDir) -> (SharedSession, MachineId, tempfile::TempDir) {
    let out = tempfile::tempdir().unwrap();
    let s = session(dir);
    import_square(&s);
    let id = add_machine(&s, FILE, "Garage", Some(out.path().to_path_buf()));
    held::run(&s, "job.set_plotter", json!({ "id": FILE }));
    (s, id, out)
}

fn files(out: &tempfile::TempDir) -> usize {
    std::fs::read_dir(out.path()).unwrap().count()
}

/// A file has no start check: the card asks, and a written file counts as
/// the sent job.
#[test]
fn a_written_file_counts_as_an_answer() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id, out) = file_garage(&dir);
    let mut h = prepare(&dir, &s, &id);
    assert_eq!(count(&h, ASKS), 1);
    // What an agent sends answers nothing.
    let s2 = s.clone();
    std::thread::spawn(move || {
        flatcraft_engine::unlocked::execute(&s2, "job.send", json!({}), Origin::Agent)
    })
    .join()
    .unwrap()
    .unwrap();
    assert!(files(&out) > 0);
    run(&mut h);
    assert_eq!(count(&h, ASKS), 1);

    click(&mut h, "Send to Garage");
    step_until(&mut h, "the question is put away", |h| {
        machine(&app(h).session, &id).remembered.blade_answered
    });
    run(&mut h);
    assert_eq!(offset(&s, &id), None, "the blade is still not known");
    for at in [Workspace::Prepare, Workspace::Machines] {
        go(&mut h, at);
        assert_eq!(count(&h, ASKS), 0, "{at:?}");
    }
}

/// A pen draws without the offset, so its file answers nothing.
#[test]
fn a_written_drawing_leaves_the_question_open() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id, out) = file_garage(&dir);
    held::run(&s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    let mut h = prepare(&dir, &s, &id);
    click(&mut h, "Send to Garage");
    step_until(&mut h, "the end of the send", |h| {
        files(&out) > 0 && !app(h).sends.busy()
    });
    run(&mut h);
    assert!(!machine(&s, &id).remembered.blade_answered);
    go(&mut h, Workspace::Machines);
    assert_eq!(count(&h, ASKS), 1);
}

const FILE_LINE: &str =
    "Made with the blade offset of the preset, 0.25 mm. Another blade may need another offset.";
const SET_BLADE: &str = "Set the blade...";

/// Sends to the file machine and waits for the notice.
fn write_a_file(h: &mut AppHarness, clock: &Clock, out: &tempfile::TempDir) {
    app_mut(h).ui.toasts.clear();
    // The button rests a moment after a send.
    *clock.lock().unwrap() += SEND_REST + Duration::from_millis(1);
    go(h, Workspace::Prepare);
    click(h, "Send to Garage");
    step_until(h, "the notice of the file", |h| {
        app(h).ui.toasts.iter().any(|t| t.reveal.is_some())
    });
    run(h);
    assert!(files(out) > 0);
}

/// The file that closes the question says so, and no other one.
#[test]
fn the_first_file_names_the_offset_of_the_preset() {
    let start = |more: &dyn Fn(&SharedSession, &MachineId)| {
        let dir = tempfile::tempdir().unwrap();
        let (s, id, out) = file_garage(&dir);
        more(&s, &id);
        let (mut h, clock) = harness_with_clock(&dir, s);
        write_a_file(&mut h, &clock, &out);
        (dir, out, h, clock)
    };
    let (_dir, out, mut h, clock) = start(&|_, _| {});
    assert_eq!(count(&h, FILE_LINE), 1);
    write_a_file(&mut h, &clock, &out);
    assert_eq!(count(&h, FILE_LINE), 0, "the second file");
    let (_dir, _out, h, _) = start(&|s, _| {
        held::run(s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    });
    assert_eq!(count(&h, FILE_LINE), 0, "a drawing");
    let (_dir, _out, h, _) = start(&|s, id| {
        s.lock().unwrap().answer_blade(id, 45.0, Some(0.3)).unwrap();
    });
    assert_eq!(count(&h, FILE_LINE), 0, "after an answer");
}

/// That notice comes once, so it waits, and it leads to the blade also on a
/// machine without a list of tools.
#[test]
fn the_notice_of_the_first_file_waits_and_leads_to_the_blade() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id, out) = file_garage(&dir);
    assert!(machine(&s, &id).tools.is_empty());
    let (mut h, clock) = harness_with_clock(&dir, s.clone());
    write_a_file(&mut h, &clock, &out);
    *clock.lock().unwrap() += Duration::from_secs(3600);
    run(&mut h);
    assert_eq!(count(&h, FILE_LINE), 1);
    click(&mut h, SET_BLADE);
    assert_eq!(count(&h, FILE_LINE), 0);
    assert_eq!(app(&h).ui.workspace, Workspace::Machines);
    assert_eq!(app(&h).ui.manage.selected.as_ref(), Some(&id));
    assert_eq!(offset(&s, &id), None, "nothing is set yet");
    assert!(blades_open(&h), "the list is open");
    h.key_press(Key::Escape);
    run(&mut h);
    h.get_by_role_and_label(Role::TextInput, text::OFFSET);
    // The next file has the short notice.
    write_a_file(&mut h, &clock, &out);
    assert_eq!(count(&h, SET_BLADE), 0);
    *clock.lock().unwrap() += Duration::from_secs(3600);
    run(&mut h);
    assert!(app(&h).ui.toasts.is_empty());
}

#[test]
fn a_file_machine_takes_the_answer() {
    for at in [Workspace::Prepare, Workspace::Machines] {
        let dir = tempfile::tempdir().unwrap();
        let (s, id, _out) = file_garage(&dir);
        let mut h = window(&dir, &s, &id, at, [1400.0, 1000.0]);
        click(&mut h, "45°");
        assert_eq!(offset(&s, &id), Some(0.25), "{at:?}");
        assert_eq!(count(&h, ASKS), 0);
    }
}

#[test]
fn the_answers_wait_while_a_job_cuts() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = garage(&dir, JINKA);
    let (mut h, _clock, _go) = sent(&dir, &s);
    start(&mut h);
    s.lock().unwrap().ask_blade_again(&id).unwrap();
    for at in [Workspace::Prepare, Workspace::Machines] {
        go(&mut h, at);
        for b in ["45°", "60°", text::ANOTHER] {
            let node = h.get_by_role_and_label(Role::Button, b);
            assert!(node.accesskit_node().is_disabled(), "{at:?} {b}");
        }
        assert!(card_says(&mut h, "45°", JOB_RUNS));
    }
    click(&mut h, text::UNKNOWN);
    assert_eq!(count(&h, ASKS), 0);
}

fn settings(h: &mut AppHarness) {
    app_mut(h).ui.show_settings = true;
    run(h);
    let row = settings_window::row(BLADE_TIP);
    app_mut(h).ui.settings.jump(row, std::time::Instant::now());
    run(h);
}

#[test]
fn the_hint_can_be_switched_off_for_all() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = garage(&dir, JINKA);
    let mut h = machines(&dir, &s, &id);
    assert_eq!(count(&h, ASKS), 1);
    settings(&mut h);
    h.get_by_role_and_label(Role::CheckBox, text::HINT_LABEL)
        .click();
    run(&mut h);
    press(&mut h, "OK");
    run(&mut h);
    assert_eq!(count(&h, ASKS), 0);
    // A machine added later does not ask either.
    let later = add_machine(&s, JINKA, "Shed", None);
    app_mut(&mut h).ui.manage.selected = Some(later);
    run(&mut h);
    assert_eq!(count(&h, "Which blade is in your"), 0);
    assert!(!machine(&s, &id).remembered.blade_answered);
}

#[test]
fn show_all_hints_brings_the_question_back() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = garage(&dir, JINKA);
    let mut h = machines(&dir, &s, &id);
    click(&mut h, text::UNKNOWN);
    settings(&mut h);
    press(&mut h, settings_window::SHOW_ALL);
    run(&mut h);
    assert!(machine(&s, &id).remembered.blade_answered, "not stored yet");
    press(&mut h, "Cancel");
    run(&mut h);
    assert!(machine(&s, &id).remembered.blade_answered);
    settings(&mut h);
    press(&mut h, settings_window::SHOW_ALL);
    run(&mut h);
    press(&mut h, "OK");
    run(&mut h);
    assert!(!machine(&s, &id).remembered.blade_answered);
    assert_eq!(count(&h, ASKS), 1);
    // Known now: nothing is left to show again.
    click(&mut h, "45°");
    settings(&mut h);
    let all = h.get_by_role_and_label(Role::Button, settings_window::SHOW_ALL);
    assert!(all.accesskit_node().is_disabled());
}

/// The one button that says "Show all hints" is staged and nothing else:
/// leaving Settings would lose it.
#[test]
fn show_all_hints_waits_to_be_stored() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = garage(&dir, JINKA);
    let mut h = machines(&dir, &s, &id);
    click(&mut h, text::UNKNOWN);
    settings(&mut h);
    let ways = |h: &mut AppHarness| {
        let row = settings_window::row("machines");
        app_mut(h).ui.settings.jump(row, std::time::Instant::now());
        run(h);
        ["Go to Machines", "Go to Materials"].map(|way| {
            let b = h.get_by_role_and_label(Role::Button, way);
            !b.accesskit_node().is_disabled()
        })
    };
    assert_eq!(ways(&mut h), [true; 2]);
    let row = settings_window::row(BLADE_TIP);
    app_mut(&mut h)
        .ui
        .settings
        .jump(row, std::time::Instant::now());
    run(&mut h);
    press(&mut h, settings_window::SHOW_ALL);
    run(&mut h);
    assert_eq!(ways(&mut h), [false; 2]);
}

/// The blade files know the offset now.
#[test]
fn a_half_typed_answer_goes_when_the_offset_is_known() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = no_offsets_garage(&dir);
    let mut h = machines(&dir, &s, &id);
    click(&mut h, "45°");
    type_offset(&mut h, "0.3");
    for offsets in [true, false] {
        blade_files(&s, offsets);
        run(&mut h);
        assert_eq!(count(&h, "FlatCraft knows no offset"), 0, "{offsets}");
        assert_eq!(count(&h, text::WHY_IT_MATTERS), 1, "{offsets}");
    }
    assert_eq!(offset(&s, &id), None);
}

/// Only a start by the person counts: no command answers the question.
#[test]
fn a_start_by_an_agent_leaves_the_question_open() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = garage(&dir, JINKA);
    s.lock()
        .unwrap()
        .update_prefs(|p| p.allow_agent_cuts = true)
        .unwrap();
    let (mut h, _clock, _go) = sent(&dir, &s);
    let job = app(&h).ui.start_check.cards[0].job;
    let s2 = s.clone();
    std::thread::spawn(move || {
        let id = json!({ "id": job.0 });
        flatcraft_engine::unlocked::execute(&s2, "jobs.start", id, Origin::Agent)
    })
    .join()
    .unwrap()
    .unwrap();
    let runner = s.lock().unwrap().jobs.clone();
    step_until(&mut h, "the job starts", |_| {
        !matches!(runner.get(job).unwrap().state, JobState::Waiting(_))
    });
    run(&mut h);
    assert!(!machine(&s, &id).remembered.blade_answered);
    go(&mut h, Workspace::Machines);
    assert_eq!(count(&h, ASKS), 1);
}

const LINK: &str = "Blade offset...";

/// A test sheet in step 1, in Garage.
fn with_a_sheet(s: &SharedSession) {
    let sheet = json!({ "preset": "everything", "width_mm": 280 });
    held::run(s, "tools.test_patterns", sheet);
}

/// Clicks the first button of the guide that leads to the blade offset.
fn follow_the_guide(h: &mut AppHarness) {
    for _ in 0..2 {
        let link = h.query_all_by_role_and_label(Role::Button, LINK).next();
        link.unwrap().scroll_to_me();
        run(h);
    }
    let link = h.query_all_by_role_and_label(Role::Button, LINK).next();
    link.unwrap().click();
    run(h);
}

/// The card of that button, seen with the pointer on it.
fn guide_card_says(h: &mut AppHarness, text: &str) -> bool {
    let text = &flatcraft::ui::groups::full(text);
    for _ in 0..2 {
        let link = h.query_all_by_role_and_label(Role::Button, LINK).next();
        link.unwrap().scroll_to_me();
        run(h);
    }
    let link = h.query_all_by_role_and_label(Role::Button, LINK).next();
    let at = link.unwrap().rect().center();
    h.hover_at(at);
    run(h);
    count(h, text) > 0
}

/// The guide leads to the offset that counts: the preset's, and after an
/// answer the one of the blade.
#[test]
fn the_guide_opens_the_offset_that_counts() {
    use flatcraft::ui::machines::Tab;
    let own = "The one in the preset does not count for this blade.";
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = garage(&dir, JINKA);
    with_a_sheet(&s);
    let mut h = prepare(&dir, &s, &id);
    assert!(!guide_card_says(&mut h, own));
    follow_the_guide(&mut h);
    assert_eq!(app(&h).ui.workspace, Workspace::Machines);
    assert_eq!(app(&h).ui.manage.tab, Tab::Presets);

    app_mut(&mut h).ui.manage.tab = Tab::Machine;
    run(&mut h);
    click(&mut h, "45°");
    // The step that shows is not the one of the sheet: that one counts.
    held::run(&s, "steps.add", json!({}));
    held::run(&s, "steps.set", json!({ "id": 2, "tool": "pen" }));
    held::run(&s, "steps.show", json!({ "id": 2, "active": true }));
    go(&mut h, Workspace::Prepare);
    assert!(guide_card_says(&mut h, own));
    follow_the_guide(&mut h);
    assert_eq!(app(&h).ui.workspace, Workspace::Machines);
    assert_eq!(app(&h).ui.manage.tab, Tab::Machine);
    let field = h.get_by_role_and_label(Role::TextInput, text::OFFSET);
    assert!(field.accesskit_node().is_focused());
    assert_eq!(field.accesskit_node().value().as_deref(), Some("0.38"));
}

#[test]
fn the_guide_of_a_pen_speaks_of_no_blade_offset() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = garage(&dir, JINKA);
    with_a_sheet(&s);
    let h = prepare(&dir, &s, &id);
    assert_eq!(h.query_all_by_role_and_label(Role::Button, LINK).count(), 4);
    drop(h);
    held::run(&s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    let h = prepare(&dir, &s, &id);
    assert_eq!(h.query_all_by_role_and_label(Role::Button, LINK).count(), 0);
    assert_eq!(count(&h, "This test is for a blade"), 2);
}

/// Whether `t` speaks as more than one person.
fn says_we(t: &str) -> bool {
    let t = t.to_lowercase();
    let mut words = t.split(|c: char| !c.is_alphanumeric());
    words.any(|w| ["we", "us", "our", "ours"].contains(&w))
}

#[test]
fn the_start_check_says_what_helps() {
    let name = "Garage".to_string();
    let line = |again| {
        BladeOfJob::NotKnown {
            name: name.clone(),
            again,
        }
        .line()
    };
    let first = "FlatCraft does not know which blade is in your Garage. With the wrong offset small circles do not close.";
    assert_eq!(
        line(false),
        format!(
            "{first} To set it, cancel this job, pick your blade in Machines and send it again."
        )
    );
    // Its bytes stay, so there is nothing to send again.
    let next = "Pick your blade in Machines for the next job.";
    assert_eq!(line(true), format!("{first} {next}"));
}

#[test]
fn the_texts_are_plain() {
    assert!(says_we("We cut it.") && says_we("It is our cut") && !says_we("Use it"));
    let q = BladeQuestion {
        machine: MachineId("m-1".into()),
        name: "Garage".into(),
        offset_mm: 0.23,
        at_45: Some(0.38),
        at_60: None,
    };
    let unknown = |again| BladeOfJob::NotKnown {
        name: "Garage".into(),
        again,
    };
    let older = BladeOfJob::Older {
        was_mm: 0.23,
        now_mm: 0.38,
    };
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = garage(&dir, JINKA);
    let set = s.lock().unwrap().answer_blade(&id, 45.0, None).unwrap();
    let mut presets: Vec<_> = {
        let g = s.lock().unwrap();
        let all = g.profiles.plotters();
        all.iter()
            .map(|p| g.profiles.plotter(&p.id).unwrap())
            .collect()
    };
    // Where nobody corrects the corners.
    let mut nobody = presets.iter().find(|p| p.id == JINKA).unwrap().clone();
    nobody.knife_compensation = flatcraft_device::KnifeCompensation::None;
    presets.push(nobody);
    let mut guide = Vec::new();
    for p in &presets {
        for test in &flatcraft_engine::patterns::GUIDE {
            for tool in [Tool::Blade, Tool::Pen] {
                guide.extend(test.note_on(Some(p), tool).map(str::to_string));
                let lines = test.lines_on(Some(p), tool);
                guide.extend(lines.iter().map(|l| format!("{}: {}.", l.seen, l.fix)));
            }
        }
        guide.push(switch_card(PatternTest::Offset, Some(p)).into_owned());
    }
    use flatcraft::ui::machines::blade_picker as list;
    let blades = flatcraft_materials::Database::shipped();
    for b in blades.blades.values().filter(|b| b.maker.is_some()) {
        guide.extend([list::about(b), list::blade_card(b)]);
    }
    guide.extend([true, false].map(|open| list::maker_card("Roland", open)));
    guide.extend([Some(0.25), None].map(|mm| list::angle_card(60.0, mm)));
    guide.extend([list::size_line(0.45), list::use_half_card(0.45)]);
    let fixed = [
        list::SEARCH_CARD,
        list::OTHER_CARD,
        list::NOTHING,
        list::FIELD_CARD,
        text::SET_BLADE_CARD,
    ];
    guide.extend(fixed.map(str::to_string));
    // The lines of the guide on tests 2 and 6, and the card of the switch.
    let nobody = guide.iter().filter(|t| t.contains("Knife compensation"));
    assert_eq!(nobody.count(), 3);
    for t in guide.iter().map(String::as_str).chain([
        &*unknown(false).line(),
        &unknown(true).line(),
        &older.line(),
        &text::angle_card(&q, 45.0),
        &text::angle_card(&q, 60.0),
        &text::title(&q.name),
        &text::set_note(&set),
        &text::set_detail(&set).unwrap(),
        &text::file_line(0.25),
        text::PACKET,
        text::THICK,
        text::CHANGE_CARD,
        text::BLADE_GONE,
        flatcraft::ui::cut::OWN_OFFSET_CARD,
        &flatcraft::ui::cut::guide_link_card(GuideSetting::KnifeCompensation),
        text::HINT_LABEL,
        text::WHY_IT_MATTERS,
        text::ANOTHER_CARD,
        text::UNKNOWN_CARD,
        text::PUT_AWAY_CARD,
        text::PUT_AWAY_NOTE,
        text::ASK_AGAIN_CARD,
        text::BACK_CARD,
        text::OFFSET_CARD,
        text::SET_CARD,
        text::BACK_BUTTON_CARD,
        text::HINT_CARD,
        settings_window::SHOW_ALL_CARD,
        &text::where_to_find(45.0),
    ]) {
        assert!(!t.contains('\u{2014}'), "{t}");
        assert!(!says_we(t), "{t}");
    }
}

/// "Another one..." leads to the list, and a blade picked there is the
/// answer.
#[test]
fn a_blade_picked_by_name_answers_the_question() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = garage(&dir, JINKA);
    let mut h = prepare(&dir, &s, &id);
    click(&mut h, text::ANOTHER);
    click(&mut h, "Roland");
    pick_blade(&mut h, "Roland ZEC-U3050");
    assert_eq!(offset(&s, &id), Some(0.5));
    let name = machine(&s, &id).blade_tool().unwrap().name.clone();
    assert_eq!(name, "Roland ZEC-U3050");
    assert_eq!(count(&h, "Set to 0.5 mm for a Roland ZEC-U3050."), 1);
    assert_eq!((count(&h, PACKET), count(&h, THICK)), (1, 0));
    assert_eq!(count(&h, ASKS), 0);
    // It is said now: the list is only for a blade nobody named.
    assert!(h.query_by_role_and_label(Role::ComboBox, "Blade").is_none());
    undo(&mut h);
    assert_eq!(offset(&s, &id), None);
    assert_eq!(count(&h, ASKS), 1);
    open_blades(&mut h);
    pick_blade(&mut h, "45° blade");
    assert_eq!(offset(&s, &id), Some(0.38));
}

/// After the first file the question is closed. The list still sets the
/// blade, and Undo does not ask again.
#[test]
fn the_blade_is_picked_from_the_notice_of_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id, out) = file_garage(&dir);
    let (mut h, clock) = harness_with_clock(&dir, s.clone());
    write_a_file(&mut h, &clock, &out);
    click(&mut h, SET_BLADE);
    click(&mut h, "Summa");
    pick_blade(&mut h, "Summa 391-231");
    assert_eq!(offset(&s, &id), Some(0.5));
    undo(&mut h);
    assert_eq!(offset(&s, &id), None);
    assert!(machine(&s, &id).remembered.blade_answered);
}

/// No blade file names an offset for a 45° blade here. The angle is kept
/// until the offset is typed, and stored with it.
#[test]
fn a_picked_angle_waits_for_its_offset() {
    for typed in [Some("0.3"), None] {
        let dir = tempfile::tempdir().unwrap();
        let (s, id) = no_offsets_garage(&dir);
        let mut h = prepare(&dir, &s, &id);
        click(&mut h, text::ANOTHER);
        pick_blade(&mut h, "45° blade");
        let blade = || machine(&s, &id).blade_tool().unwrap().clone();
        let empty = (None, None);
        assert_eq!((blade().angle_deg, blade().offset_mm), empty);
        assert_eq!(count(&h, ASKS), 1, "not answered without an offset");
        let shown = h.get_by_role_and_label(Role::ComboBox, "Blade");
        let shown = shown.accesskit_node().value();
        assert_eq!(shown.as_deref(), Some("45° blade"));
        let field = h.get_by_role_and_label(Role::TextInput, text::OFFSET);
        assert!(field.accesskit_node().is_focused());
        let preset = field.accesskit_node().value().unwrap();
        if let Some(mm) = typed {
            type_offset(&mut h, mm);
        }
        h.key_press(Key::Enter);
        run(&mut h);
        let mm: f64 = typed.unwrap_or(&preset).parse().unwrap();
        assert_eq!(
            (blade().angle_deg, blade().offset_mm),
            (Some(45.0), Some(mm))
        );
        assert_eq!(blade().name, "45° blade");
        assert_eq!(count(&h, ASKS), 0);
        undo(&mut h);
        assert_eq!((blade().angle_deg, blade().offset_mm), empty);
    }
}
