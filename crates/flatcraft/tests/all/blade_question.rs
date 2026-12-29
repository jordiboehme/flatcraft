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
use flatcraft::ui::inspector::pattern::switch_card;
use flatcraft::ui::settings_window;
use flatcraft_core::document::Tool;
use flatcraft_core::test_pattern::PatternTest;
use flatcraft_engine::jobs::state::JobState;
use flatcraft_engine::machine_tools::{
    BLADE_TIP, BladeOfJob, BladeQuestion, JOB_RUNS, NamedOffset,
};
use flatcraft_engine::machines::{FILE_NAME, Machine, MachineId};
use flatcraft_engine::prefs::PanelUser;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::json;

const JINKA: &str = "jinka-xl-pro-721";
const VEVOR: &str = "vevor-sk-720t";
const CAMEO: &str = "silhouette-cameo-2";
const FILE: &str = "file-output-hpgl";
const ASKS: &str = "Which blade is in your Garage?";
const OLDER: &str = "From the manual of the older Jinka XL and JK. Check it with a small test cut.";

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
    h.hover_at(egui::pos2(1.0, 1.0));
    run(h);
    let before = count(h, text);
    let at = h.get_by_role_and_label(Role::Button, label).rect().center();
    h.hover_at(at);
    run(h);
    count(h, text) > before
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
fn a_click_on_45_sets_the_offset_of_the_blade_file() {
    for at in [Workspace::Prepare, Workspace::Machines] {
        let dir = tempfile::tempdir().unwrap();
        let (s, id) = garage(&dir, JINKA);
        let before = file(&dir);
        let mut h = window(&dir, &s, &id, at, [1400.0, 1000.0]);
        assert_eq!(count(&h, ASKS), 1, "{at:?}");
        assert_eq!(count(&h, text::WHY_IT_MATTERS), 1);
        assert!(card_says(&mut h, "45°", OLDER));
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

#[test]
fn no_value_known_asks_for_the_offset() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = garage(&dir, VEVOR);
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

/// An answer for a file machine: no blade file knows such a cutter.
#[test]
fn a_file_machine_takes_a_typed_offset() {
    for at in [Workspace::Prepare, Workspace::Machines] {
        let dir = tempfile::tempdir().unwrap();
        let (s, id, _out) = file_garage(&dir);
        let mut h = window(&dir, &s, &id, at, [1400.0, 1000.0]);
        click(&mut h, "45°");
        assert_eq!(count(&h, &text::where_to_find(45.0)), 1, "{at:?}");
        type_offset(&mut h, "0.4");
        click(&mut h, text::SET);
        assert_eq!(offset(&s, &id), Some(0.4));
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

/// The preset is another one now, whose blade file knows the offset.
#[test]
fn a_half_typed_answer_goes_when_the_offset_is_known() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = garage(&dir, VEVOR);
    let mut h = machines(&dir, &s, &id);
    let preset = |to: &str| {
        let mut g = s.lock().unwrap();
        g.machines.put_profile(&id, to);
        g.machines.save(dir.path()).unwrap();
    };
    click(&mut h, "45°");
    type_offset(&mut h, "0.3");
    for to in [JINKA, VEVOR] {
        preset(to);
        run(&mut h);
        assert_eq!(count(&h, "FlatCraft knows no offset"), 0, "{to}");
        assert_eq!(count(&h, text::WHY_IT_MATTERS), 1, "{to}");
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
    let own = "This blade has its own offset, so the one in the preset does not count.";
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
        text::job_line(&BladeOfJob::NotKnown {
            name: name.clone(),
            again,
        })
    };
    let first = "FlatCraft does not know which blade is in your Garage. With the wrong offset small circles do not close.";
    assert_eq!(
        line(false),
        format!(
            "{first} To set it, cancel this job, pick your blade in Machines and send it again."
        )
    );
    assert_eq!(line(true), first);
}

#[test]
fn the_texts_are_plain() {
    assert!(says_we("We cut it.") && says_we("It is our cut") && !says_we("Use it"));
    let named = NamedOffset {
        offset_mm: 0.38,
        source: OLDER.into(),
    };
    let q = BladeQuestion {
        machine: MachineId("m-1".into()),
        name: "Garage".into(),
        offset_mm: 0.23,
        at_45: Some(named),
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
    let presets: Vec<_> = {
        let g = s.lock().unwrap();
        let all = g.profiles.plotters();
        all.iter()
            .map(|p| g.profiles.plotter(&p.id).unwrap())
            .collect()
    };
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
    for t in guide.iter().map(String::as_str).chain([
        &*text::job_line(&unknown(false)),
        &text::job_line(&unknown(true)),
        &text::job_line(&older),
        &text::angle_card(&q, 45.0),
        &text::angle_card(&q, 60.0),
        &text::title(&q.name),
        &text::set_note(&set),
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
