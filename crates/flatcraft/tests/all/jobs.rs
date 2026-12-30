//! Jobs: the state behind the rows (Clear, Undo clear and what they
//! keep), without a window.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;

use flatcraft::ui::jobs::JobsState;
use flatcraft::ui::jobs::tree::{Group, RowKey, TreeInput};
use flatcraft_engine::cutlog::CutLog;
use flatcraft_engine::jobs::state::{JobPhase, JobState, JobView, StepState};
use flatcraft_engine::jobs::{FrozenJob, JobId};
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::prefs::JobsListLimit;
use flatcraft_engine::session::Origin;

fn view(id: u64, state: JobState) -> JobView {
    let ended = !state.is_active();
    JobView {
        id: JobId(id),
        name: format!("Job {id}"),
        machine: MachineId("m-1".into()),
        machine_name: "Cameo".into(),
        state,
        steps: vec![("Step 1".into(), StepState::Pending)],
        estimates_s: Vec::new(),
        mirrors: Vec::new(),
        tools: Vec::new(),
        files: Vec::new(),
        origin: Origin::User,
        thumbnail: Arc::new(Vec::new()),
        entry_id: format!("e-{id}"),
        again_of: None,
        designs: Vec::new(),
        warnings: Vec::new(),
        cut_log_entry: None,
        cut_log_error: None,
        not_ticked: None,
        not_stored: None,
        design_not_kept: None,
        pause_refused: None,
        usb: false,
        ended_at: ended.then(|| "2026-12-20T11:00:00Z".to_string()),
    }
}

fn running(id: u64) -> JobView {
    view(
        id,
        JobState::Running {
            step: 0,
            progress: 0.5,
            left_s: 10.0,
            phase: JobPhase::Sending,
        },
    )
}

fn no_frozen(_: JobId) -> Option<Arc<FrozenJob>> {
    None
}

fn rebuild(st: &mut JobsState, jobs: Vec<JobView>) {
    let log = CutLog::default();
    st.rebuild(TreeInput {
        jobs,
        frozen: &no_frozen,
        log: &log,
        developer: false,
        tests: &HashSet::new(),
        config_dir: Path::new("/nowhere"),
        limit: JobsListLimit::Last(7),
        now: 1_797_768_000,
        kept: &HashMap::new(),
        stored: None,
    });
}

fn keys(st: &JobsState) -> Vec<RowKey> {
    st.rows.iter().map(|r| r.key.clone()).collect()
}

fn job(id: u64) -> RowKey {
    RowKey::Job(JobId(id))
}

#[test]
fn clear_takes_the_finished_jobs_off_and_undo_clear_brings_them_back() {
    let jobs = || {
        vec![
            running(1),
            view(2, JobState::Done),
            view(3, JobState::Stopped),
        ]
    };
    let mut st = JobsState::default();
    rebuild(&mut st, jobs());
    assert_eq!(keys(&st), vec![job(1), job(2), job(3)]);
    assert_eq!(st.rows[0].group, Group::Now);
    assert!(st.can_clear());
    assert!(!st.can_undo());

    st.clear();
    rebuild(&mut st, jobs());
    assert_eq!(keys(&st), vec![job(1)], "a running job stays");
    assert!(!st.can_clear(), "nothing finished is listed");
    assert!(st.can_undo());
    assert_eq!(st.count(), 1);

    st.undo_clear();
    rebuild(&mut st, jobs());
    assert_eq!(keys(&st), vec![job(1), job(2), job(3)]);
    assert!(!st.can_undo());
}

#[test]
fn a_second_clear_takes_the_new_finished_jobs_and_replaces_the_undo() {
    let mut st = JobsState::default();
    rebuild(&mut st, vec![running(1), view(2, JobState::Done)]);
    st.clear();
    // Job 1 ends after the first Clear.
    let later = || vec![view(1, JobState::Done), view(2, JobState::Done)];
    rebuild(&mut st, later());
    assert_eq!(keys(&st), vec![job(1)]);
    assert!(st.can_clear());
    st.clear();
    rebuild(&mut st, later());
    assert!(st.rows.is_empty());
    // The undo brings back only what the last Clear took.
    st.undo_clear();
    rebuild(&mut st, later());
    assert_eq!(keys(&st), vec![job(1)]);
}

#[test]
fn every_rebuild_counts() {
    let mut st = JobsState::default();
    let before = st.builds();
    rebuild(&mut st, Vec::new());
    rebuild(&mut st, Vec::new());
    assert_eq!(st.builds(), before + 2);
}

// ---------------------------------------------------------------- the tree

use crate::common;

use common::RunPlan as _;
use common::jobs::{Clock, harness_with_clock, past_quiet, send_to, step_until, test_machine};
use common::last_good::card_says;
use common::{AppHarness, FakeRevealer, app, app_mut, harness_with, session};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::jobs::{self as jb, Pick, panel, pick_after_change};
use flatcraft_engine::cutlog::{self, CutEntry, CutLanguage, JobEnd, JobSize, LoggedStep, Target};
use flatcraft_engine::jobs::state::CheckReason;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

/// A rectangle of 40 x 30 mm.
const RECT_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="20" y="20" width="40" height="30"/></svg>"#;

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap()
}

fn runner_jobs(s: &SharedSession) -> Vec<JobView> {
    let runner = s.lock().unwrap().jobs.clone();
    runner.jobs()
}

/// A send of the person through the command, as the Send button makes
/// it. Returns the job.
fn send(s: &SharedSession, machine: &MachineId) -> JobId {
    let s2 = s.clone();
    let m = machine.0.clone();
    let r = std::thread::spawn(move || {
        flatcraft_engine::unlocked::execute(
            &s2,
            "job.send",
            json!({ "machine_id": m }),
            Origin::User,
        )
    })
    .join()
    .unwrap()
    .unwrap();
    JobId(r["job_id"].as_u64().unwrap())
}

/// Shows Jobs.
fn to_jobs(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    h.run_plan();
}

/// Clicks the `nth` row called `name`, scrolled into view first: the cut
/// list stands above the jobs.
fn click_row(h: &mut AppHarness, name: &str, nth: usize) {
    let find = |h: &AppHarness| {
        let mut rows = h.query_all_by_role_and_label(Role::ListItem, name);
        rows.nth(nth).map(|n| n.scroll_to_me())
    };
    find(h).unwrap_or_else(|| panic!("no row {nth} of {name}"));
    h.run_plan();
    let mut rows = h.query_all_by_role_and_label(Role::ListItem, name);
    rows.nth(nth).unwrap().click();
}

/// A window with a 40 x 30 mm rectangle on the test machine: the person
/// sent it, its start check waits as a card, and Jobs shows. Hover cards
/// show at once.
fn waiting_window() -> (
    tempfile::TempDir,
    SharedSession,
    AppHarness,
    Clock,
    MachineId,
) {
    let (dir, s, mut h, clock, machine) = sent_in_prepare();
    to_jobs(&mut h);
    past_quiet(&mut h, &clock);
    (dir, s, h, clock, machine)
}

/// Like [`waiting_window`], but the person stays in Prepare, where they
/// pressed Send.
fn sent_in_prepare() -> (
    tempfile::TempDir,
    SharedSession,
    AppHarness,
    Clock,
    MachineId,
) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(
        &s,
        "object.import_svg",
        json!({ "svg": RECT_SVG, "name": "rect" }),
    );
    let machine = test_machine(&s);
    // Saved: the job is named after the file, and no save question comes.
    run(
        &s,
        "project.save",
        json!({ "path": dir.path().join("Rect.flatcraft") }),
    );
    let (mut h, clock) = harness_with_clock(&dir, s.clone());
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    send_to(&mut h, "Workbench test");
    step_until(&mut h, "the start check", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
    (dir, s, h, clock, machine)
}

fn waiting_id(s: &SharedSession) -> JobId {
    runner_jobs(s)
        .iter()
        .find(|j| matches!(&j.state, JobState::Waiting(c) if c.reason == CheckReason::Start))
        .expect("a waiting job")
        .id
}

fn swatches(h: &AppHarness) -> usize {
    h.query_all_by_role(Role::Image)
        .filter(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with(panel::SWATCH_NAME))
        })
        .count()
}

/// True when hovering the first row named `label` shows a card with
/// `text`.
fn row_card_says(h: &mut AppHarness, label: &str, text: &str) -> bool {
    let text = &flatcraft::ui::groups::full(text);
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    let before = h.query_all_by_label_contains(text).count();
    h.query_all_by_role_and_label(Role::ListItem, label)
        .next()
        .unwrap_or_else(|| panic!("no row {label}"))
        .hover();
    h.run_plan();
    h.run_plan();
    h.query_all_by_label_contains(text).count() > before
}

fn row<'a>(h: &'a AppHarness, label: &'a str) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::ListItem, label)
}

#[test]
fn a_sent_job_shows_under_now_with_its_swatch_and_size() {
    let (_d, s, mut h, _clock, machine) = waiting_window();
    h.get_by_label(panel::NOW_TITLE);
    assert!(h.query_by_label(panel::EMPTY).is_none());
    row(&h, "Rect");
    // The box of what the step cuts: the overcut runs along the edge.
    h.get_by_label("Workbench test · 40 x 30 mm");
    assert!(h.query_all_by_label(panel::WAITS).next().is_some());
    assert_eq!(swatches(&h), 0, "no step has a material colour");
    // A step with a material colour: the next job has one swatch.
    let steps = run(&s, "steps.list", json!({}));
    let id = steps["steps"][0]["id"].clone();
    run(
        &s,
        "steps.set",
        json!({ "id": id, "material_colour": "#D62828" }),
    );
    send(&s, &machine);
    h.run_plan();
    h.get_by_label(panel::NEXT_TITLE);
    assert_eq!(swatches(&h), 1);
    let red = egui::Color32::from_rgb(0xD6, 0x28, 0x28);
    assert!(
        common::painted(&h).iter().any(|sh| matches!(sh,
            egui::Shape::Rect(r) if r.fill == red && r.stroke.width > 0.0)),
        "a red square with an edge"
    );
    // The card of the square names the colour, the row has its material.
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    h.query_all_by_role_and_label(Role::ListItem, "Rect")
        .last()
        .unwrap()
        .scroll_to_me();
    h.run_plan();
    let square = h
        .query_all_by_role(Role::Image)
        .find(|n| {
            let label = n.accesskit_node().label();
            label.is_some_and(|l| l.starts_with(panel::SWATCH_NAME))
        })
        .unwrap()
        .rect();
    h.hover_at(square.center());
    h.run_plan();
    h.run_plan();
    h.get_by_label("Material colour: red");
    h.get_by_label_contains(panel::SWATCH_CARD);
    assert!(
        h.query_by_label_contains("Machine: Workbench test")
            .is_none(),
        "one card at a time"
    );
}

#[test]
fn the_current_job_is_open_and_the_others_closed() {
    let (_d, s, mut h, _clock, machine) = waiting_window();
    let first = waiting_id(&s);
    let second = send(&s, &machine);
    h.run_plan();
    // The waiting job is the current one: picked, at its waiting step.
    assert_eq!(
        app(&h).ui.jobs.picked,
        Some(Pick::new(RowKey::Job(first), Some(0)))
    );
    let st = &app(&h).ui.jobs;
    let open: Vec<bool> = st.rows.iter().map(|r| jb::is_open(st, r)).collect();
    assert_eq!(open, vec![true, false]);
    // One step row shows: the waiting job's.
    assert_eq!(
        h.query_all_by_role(Role::ListItem)
            .filter(|n| n
                .accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("Step ")))
            .count(),
        1
    );
    // Picking the second opens it; the first stays open while it waits.
    click_row(&mut h, "Rect", 1);
    h.run_plan();
    assert_eq!(
        app(&h).ui.jobs.picked,
        Some(Pick::new(RowKey::Job(second), None))
    );
    let st = &app(&h).ui.jobs;
    assert!(st.rows.iter().all(|r| jb::is_open(st, r)));
}

#[test]
fn a_waiting_job_cannot_be_closed() {
    let (_d, _s, mut h, _clock, _m) = waiting_window();
    let caret = panel::caret_name("Rect", true);
    let node = h.get_by_role_and_label(Role::Button, &caret);
    assert!(node.accesskit_node().is_disabled());
    node.click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, &caret);
    assert!(
        h.query_all_by_label(panel::WAITS).count() == 2,
        "still open: the job and its step wait"
    );
    assert!(card_says(&mut h, &caret, panel::STAYS_OPEN_WAITS));
}

#[test]
fn picking_a_step_picks_that_step() {
    let (_d, s, mut h, _clock, machine) = waiting_window();
    let first = waiting_id(&s);
    send(&s, &machine);
    h.run_plan();
    // Pick the job, then its step.
    h.query_all_by_role_and_label(Role::ListItem, "Rect")
        .next()
        .unwrap()
        .click();
    h.run_plan();
    assert_eq!(
        app(&h).ui.jobs.picked,
        Some(Pick::new(RowKey::Job(first), None))
    );
    let step = h
        .query_all_by_role(Role::ListItem)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("Step 1"))
        })
        .unwrap();
    step.click();
    h.run_plan();
    assert_eq!(
        app(&h).ui.jobs.picked,
        Some(Pick::clicked(RowKey::Job(first), 0))
    );
}

fn waits_at(id: u64, step: usize) -> JobView {
    let mut v = view(id, JobState::Waiting(start_check_of(step)));
    v.steps = vec![
        ("Step 1".into(), StepState::Pending),
        ("Step 2".into(), StepState::Pending),
    ];
    v
}

/// A start check at step `step` of two, made by hand.
fn start_check_of(step: usize) -> flatcraft_engine::jobs::state::Check {
    flatcraft_engine::jobs::state::Check {
        number: 0,
        reason: CheckReason::Start,
        job: "Rocket tags".into(),
        machine: "Workbench test".into(),
        model: "Test machine".into(),
        connected: true,
        blocked: None,
        untested: false,
        test_machine: true,
        send_only: false,
        step_index: step,
        step_count: 2,
        step_name: "Cut".into(),
        mat: "Standard 12 x 12".into(),
        mat_stays_loaded: false,
        material: "Cardstock".into(),
        material_colour: None,
        values: "Cardstock: speed 3, force 18, 1 pass".into(),
        source: flatcraft_materials::ValueSource::Suggestion,
        speed: 3,
        force: 18,
        passes: 1,
        tool: flatcraft_engine::jobs::state::ToolLine::Pen { name: None },
        panel: None,
        names_tool: true,
        hand_actions: Vec::new(),
        machine_changes: Vec::new(),
        note: String::new(),
        hidden: false,
        info: Vec::new(),
        tool_notes: 0,
        mirror: None,
        changed_since: Vec::new(),
    }
}

fn rows_of(jobs: Vec<JobView>) -> Vec<flatcraft::ui::jobs::tree::JobRow> {
    let mut st = JobsState::default();
    rebuild(&mut st, jobs);
    st.rows
}

#[test]
fn the_pick_moves_only_when_its_row_is_gone() {
    let queued = || view(3, JobState::Queued);
    let rows = rows_of(vec![
        running(1),
        waits_at(2, 1),
        queued(),
        view(4, JobState::Done),
    ]);
    let pick = |id: u64, step: Option<usize>| Pick::new(job(id), step);
    // Nothing picked yet: the waiting step first.
    assert_eq!(pick_after_change(&rows, None), Some(pick(2, Some(1))));
    // A pick whose row is there stays, also when another job starts to
    // wait.
    for p in [
        pick(1, None),
        pick(3, None),
        pick(4, None),
        pick(2, Some(0)),
    ] {
        assert_eq!(pick_after_change(&rows, Some(&p)), Some(p.clone()));
    }
    // Gone: to the waiting step.
    assert_eq!(
        pick_after_change(&rows, Some(&pick(9, None))),
        Some(pick(2, Some(1)))
    );
    // A step that is not there is gone too.
    assert_eq!(
        pick_after_change(&rows, Some(&pick(1, Some(5)))),
        Some(pick(2, Some(1)))
    );
    // Without a wait: the first Now job, else Next, else Recent.
    let rows = rows_of(vec![queued(), running(1), view(4, JobState::Done)]);
    assert_eq!(
        pick_after_change(&rows, Some(&pick(9, None))),
        Some(pick(1, None))
    );
    let rows = rows_of(vec![view(4, JobState::Done), queued()]);
    assert_eq!(pick_after_change(&rows, None), Some(pick(3, None)));
    let rows = rows_of(vec![view(4, JobState::Done)]);
    assert_eq!(pick_after_change(&rows, None), Some(pick(4, None)));
    assert_eq!(pick_after_change(&[], Some(&pick(4, None))), None);
}

#[test]
fn a_picked_job_that_ends_keeps_the_pick_on_its_log_row() {
    let mut st = JobsState::default();
    rebuild(&mut st, vec![running(1), running(2)]);
    st.picked = Some(Pick::new(job(2), None));
    rebuild(&mut st, vec![running(1), running(2)]);
    assert_eq!(st.picked.as_ref().map(|p| p.key.clone()), Some(job(2)));
    // Job 2 ends and is logged: its row is the log entry's now.
    let mut done = view(2, JobState::Done);
    done.cut_log_entry = Some("e-2".into());
    let log = CutLog {
        entries: vec![log_entry("e-2")],
        ..CutLog::default()
    };
    st.rebuild(TreeInput {
        jobs: vec![running(1), done],
        frozen: &no_frozen,
        log: &log,
        developer: false,
        tests: &HashSet::new(),
        config_dir: Path::new("/nowhere"),
        limit: JobsListLimit::Last(7),
        now: 1_797_768_000,
        kept: &HashMap::new(),
        stored: None,
    });
    assert_eq!(
        st.picked,
        Some(Pick::new(RowKey::Entry("e-2".into()), None))
    );
}

#[test]
fn the_picked_job_is_open_and_a_waiting_one_too() {
    let mut st = JobsState::default();
    rebuild(&mut st, vec![running(1), waits_at(2, 0), running(3)]);
    let open =
        |st: &JobsState| -> Vec<bool> { st.rows.iter().map(|r| jb::is_open(st, r)).collect() };
    // Auto-picked: the waiting step's job.
    assert_eq!(open(&st), vec![false, true, false]);
    st.picked = Some(Pick::new(job(1), None));
    assert_eq!(open(&st), vec![true, true, false]);
    // The person opened job 3.
    st.open.insert(job(3));
    assert_eq!(open(&st), vec![true, true, true]);
}

/// A window with the test machine whose steps hold at 42%: one job runs,
/// a second one waits in line behind it. Jobs shows.
fn running_and_queued() -> (common::held::Held, JobId, JobId) {
    let mut w = common::held::held_window();
    w.h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    let first = w.running_job();
    let second = common::held::send(&w.s, &w.machine);
    let s = w.s.clone();
    step_until(&mut w.h, "the second job waits in line", |_| {
        common::held::job(&s, second).state == JobState::Queued
    });
    to_jobs(&mut w.h);
    (w, first, second)
}

/// Two machines at once, one with a pen and one with a knife: the count
/// names no tool. With one kind it does.
#[test]
fn jobs_with_different_tools_count_as_running() {
    let mut w = common::held::held_window();
    let one = w.running_job();
    let label = |h: &AppHarness| {
        flatcraft::ui::machines_panel::indicator_label(&app(h).ui.machines.counts())
    };
    assert_eq!(label(&w.h), "1 cutting");
    let other = common::held::add_machine(&w.s, "test-machine", "Pen test", None);
    run(&w.s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    let two = common::held::send(&w.s, &other);
    runner(&w.s).start(two, Origin::User, false).unwrap();
    let s = w.s.clone();
    step_until(
        &mut w.h,
        "both run",
        |_| matches!(common::held::job(&s, two).state, JobState::Running { progress, .. } if progress > 0.4),
    );
    w.h.run_plan();
    assert_eq!(label(&w.h), "2 running");
    w.h.get_by_role_and_label(Role::Button, "2 running");
    runner(&w.s).stop(one);
    runner(&w.s).wait_finished(one);
    w.h.run_plan();
    assert_eq!(label(&w.h), "1 drawing");
}

/// A click on a dimmed button of a row does nothing: it does not pick the
/// row under it.
#[test]
fn a_dimmed_button_keeps_the_click_from_its_row() {
    let (mut w, first, second) = running_and_queued();
    let h = &mut w.h;
    app_mut(h).ui.jobs.picked = Some(Pick::new(job(first.0), None));
    h.run_plan();
    let mut wrong = Vec::new();
    // The running job is picked, so its caret cannot close it.
    let caret = panel::caret_name("Square", true);
    let cancel = panel::action_name(panel::CANCEL, "Square");
    let stop = panel::action_name(panel::STOP, "Square");
    let pause = panel::action_name(panel::PAUSE, "Square");
    for (name, nth, other) in [
        (&caret, 0, second),
        (&cancel, 0, second),
        (&stop, 1, first),
        (&pause, 1, first),
    ] {
        // Another row is picked, but for the caret, which is dimmed only
        // while its own is.
        let pick = match name == &caret {
            true => Pick::new(job(first.0), Some(0)),
            false => Pick::new(job(other.0), None),
        };
        app_mut(h).ui.jobs.picked = Some(pick.clone());
        h.run_plan();
        let at = {
            let button = h
                .query_all_by_role_and_label(Role::Button, name)
                .nth(nth)
                .unwrap();
            assert!(button.accesskit_node().is_disabled(), "{name}");
            button.rect().center()
        };
        common::click_at(h, at);
        h.run_plan();
        if app(h).ui.jobs.picked != Some(pick) {
            wrong.push(name.clone());
        }
    }
    assert!(wrong.is_empty(), "picked by {wrong:?}");
}

#[test]
fn every_live_job_row_has_pause_stop_and_cancel() {
    let (mut w, first, second) = running_and_queued();
    let h = &mut w.h;
    let buttons = |h: &AppHarness, verb: &str| -> Vec<bool> {
        h.query_all_by_role_and_label(Role::Button, &panel::action_name(verb, "Square"))
            .map(|n| n.accesskit_node().is_disabled())
            .collect()
    };
    // Running first, queued second; dimmed is true.
    assert_eq!(buttons(h, panel::PAUSE), vec![false, true]);
    assert_eq!(buttons(h, panel::STOP), vec![false, true]);
    assert_eq!(buttons(h, panel::CANCEL), vec![true, false]);
    let cancel = panel::action_name(panel::CANCEL, "Square");
    assert!(card_says(h, &cancel, jb::NOT_QUEUED));
    assert_eq!(
        jb::NOT_QUEUED,
        "Cancel takes a job out of the line before it runs. This one runs already: use Stop."
    );
    // Cancel on the queued one takes it out of the line.
    h.query_all_by_role_and_label(Role::Button, &cancel)
        .nth(1)
        .unwrap()
        .click();
    h.run_plan();
    assert_eq!(common::held::job(&w.s, second).state, JobState::Cancelled);
    // Pause on the running one pauses it.
    w.h.get_by_role_and_label(Role::Button, &panel::action_name(panel::PAUSE, "Square"))
        .click();
    w.h.run_plan();
    let s = w.s.clone();
    step_until(&mut w.h, "the job pauses", |_| {
        matches!(common::held::job(&s, first).state, JobState::Paused { .. })
    });
    w.h.run_plan();
    w.h.get_by_role_and_label(Role::Button, &panel::action_name(panel::RESUME, "Square"));
}

// The fake USB bus, as tests/all/usb_machines.rs has it.
use flatcraft_device::PresetInfo;
use flatcraft_device::link::fake::{FakeEvent, FakeFinder};
use flatcraft_device::link::{Finder, Found};
use flatcraft_engine::machines::Machines;
use flatcraft_engine::session::Session;

#[test]
fn an_idle_machine_with_a_reset_mark_shows_in_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let bus = Arc::new(FakeFinder::new(vec![(
        Found {
            strings: Default::default(),
            vid: 0x0b4d,
            pid: 0x112b,
            serial: Some("SER1".into()),
            port: "usb-1".into(),
        },
        vec![FakeEvent::status("0"); 4],
    )]));
    std::fs::create_dir_all(dir.path().join("output")).unwrap();
    let mut machines = Machines::seeded(Some(dir.path().join("output")));
    let info = PresetInfo {
        id: "silhouette-cameo-2".into(),
        name: "Cameo".into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    };
    let id = machines.add_with_serial(&info, false, Some("SER1".into()));
    machines.save(dir.path()).unwrap();
    Machines::read(dir.path())
        .unwrap()
        .mark_needs_reset(dir.path(), &id)
        .unwrap();
    let profiles = flatcraft_device::ProfileStore::load(&dir.path().join("profiles")).unwrap();
    let s: SharedSession = Arc::new(std::sync::Mutex::new(Session::with_finder(
        profiles,
        flatcraft_engine::prefs::Preferences::default(),
        true,
        dir.path().to_path_buf(),
        Arc::clone(&bus) as Arc<dyn Finder>,
    )));
    let mut h = harness_with(&dir, s.clone(), |a| {
        a.with_device_polling(flatcraft::ui::devices::Polling::Inline)
    });
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    to_jobs(&mut h);
    h.get_by_label(panel::NOW_TITLE);
    assert!(h.query_by_label(panel::EMPTY).is_none());
    h.get_by_label("Cameo");
    assert!(card_says(&mut h, "Cameo", panel::MACHINE_CARD));
    h.get_by_label(flatcraft_engine::jobs::usb::NEEDS_RESET);
    let reset = flatcraft::ui::devices::RESET_BUTTON;
    assert_eq!(reset, "I turned it off and on again");
    assert!(card_says(&mut h, reset, flatcraft::ui::devices::RESET_HINT));
    // The rail would say it waits: the same count as the indicator.
    assert_eq!(app(&h).indicator_counts().waiting, 1);
    h.get_by_role_and_label(Role::Button, reset).click();
    h.run_plan();
    assert!(!s.lock().unwrap().machines.get(&id).unwrap().needs_reset);
    assert!(h.query_by_label("Cameo").is_none());
    h.get_by_label(panel::EMPTY);
}

fn log_entry(id: &str) -> CutEntry {
    file_entry(id, Target::File { files: Vec::new() })
}

fn file_entry(id: &str, target: Target) -> CutEntry {
    CutEntry {
        id: id.into(),
        date: "2026-11-01T10:00:00Z".into(),
        document: "Kept sticker".into(),
        path: None,
        plotter_id: "silhouette-cameo-2".into(),
        plotter: "Silhouette Cameo 2".into(),
        material_id: "adhesive-vinyl-permanent".into(),
        material: "Adhesive vinyl".into(),
        mat_id: "standard".into(),
        mat: "Standard mat".into(),
        speed: 5,
        force: 10,
        passes: 1,
        strategy: flatcraft_core::document::CutStrategy::default(),
        keep_mode: None,
        size: JobSize {
            bytes: 10,
            toolpaths: 1,
            cut_mm: 10.0,
            travel_mm: 5.0,
        },
        target,
        calibration: None,
        machine_id: None,
        machine: Some("Cameo in the attic".into()),
        end: Some(JobEnd::Done),
        steps: vec![LoggedStep {
            name: "Step 1".into(),
            tool: flatcraft_core::document::Tool::Blade,
            material_id: "adhesive-vinyl-permanent".into(),
            material: "Adhesive vinyl".into(),
            speed: 5,
            force: 10,
            passes: 1,
            state: StepState::Done,
            blade: None,
            blade_depth: None,
            cut_intent: None,
            ladder: None,
            step_id: Some(1),
            material_type: "adhesive-vinyl-permanent".into(),
            bounds: None,
            material_colour: None,
            cut_mm: None,
            blade_cut_m: None,
            blade_name: None,
        }],
        thumbnail: None,
        blade: None,
        blade_depth: None,
        cut_intent: None,
        blade_cut_m: None,
        unsaved_changes: false,
        language: CutLanguage::Gpgl,
        hpgl_speed: None,
        again_of: None,
        test_cut: false,
        designs: Vec::new(),
        reached: None,
        rating: None,
        recipe: None,
        notes: Vec::new(),
    }
}

#[test]
fn the_picked_done_file_job_offers_to_show_its_file() {
    let dir = tempfile::tempdir().unwrap();
    let there = dir.path().join("output/there.gpgl");
    std::fs::create_dir_all(there.parent().unwrap()).unwrap();
    std::fs::write(&there, b"H").unwrap();
    cutlog::append(
        dir.path(),
        &file_entry(
            "e1",
            Target::File {
                files: vec![there.clone()],
            },
        ),
    )
    .unwrap();
    let revealed = FakeRevealer::default();
    let r = revealed.clone();
    let s = session(&dir);
    let mut h = harness_with(&dir, s, move |a| a.with_revealer(r));
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    to_jobs(&mut h);
    h.get_by_label(panel::RECENT_TITLE);
    row(&h, "Kept sticker");
    // The only row is picked: its file and Rate... show under it.
    assert_eq!(
        app(&h).ui.jobs.picked,
        Some(Pick::new(RowKey::Entry("e1".into()), None))
    );
    let show = flatcraft::ui::files::show_in_label();
    h.get_by_role_and_label(Role::Button, jb::RATE);
    // The size of a 0.3 cut is not known: the row's card says so.
    assert!(card_says(&mut h, "Kept sticker", panel::NO_SIZE));
    assert!(card_says(&mut h, panel::RECENT_TITLE, panel::RECENT_CARD));
    assert!(card_says(&mut h, jb::RATE, "How did it go?"));
    assert!(card_says(&mut h, show, panel::SHOW_HINT));
    // A picked step of the job keeps them.
    h.get_by_role_and_label(Role::Button, &panel::caret_name("Kept sticker", true));
    row(&h, "Step 1").click();
    h.run_plan();
    assert_eq!(
        app(&h).ui.jobs.picked.as_ref().and_then(|p| p.step),
        Some(0)
    );
    h.get_by_role_and_label(Role::Button, jb::RATE);
    h.get_by_role_and_label(Role::Button, show).click();
    h.run_plan();
    assert_eq!(
        revealed.0.lock().unwrap().as_slice(),
        std::slice::from_ref(&there)
    );
    // Rate... opens "How did it go?" for that cut.
    h.get_by_role_and_label(Role::Button, jb::RATE).click();
    h.run_plan();
    assert!(app(&h).ui.outcome.is_some());
    app_mut(&mut h).ui.outcome = None;
    // A file moved while Jobs was away dims the button when it is back.
    std::fs::remove_file(&there).unwrap();
    app_mut(&mut h).ui.workspace = Workspace::Home;
    h.run_plan();
    to_jobs(&mut h);
    let b = h.get_by_role_and_label(Role::Button, show);
    assert!(b.accesskit_node().is_disabled());
    assert!(card_says(&mut h, show, jb::MISSING));
}

#[test]
fn every_row_and_group_has_a_hover_card() {
    let (mut w, _first, _second) = running_and_queued();
    let h = &mut w.h;
    // Open the queued job too, so its step row shows.
    h.get_by_role_and_label(Role::Button, &panel::caret_name("Square", false))
        .click();
    h.run_plan();
    for (label, text) in [
        (panel::NOW_TITLE, panel::NOW_CARD),
        (panel::NEXT_TITLE, panel::NEXT_CARD),
        (&panel::action_name(panel::PAUSE, "Square"), "Pause"),
        (&panel::action_name(panel::STOP, "Square"), "Ends this job"),
        (&panel::caret_name("Square", true), panel::STAYS_OPEN_PICKED),
    ] {
        assert!(card_says(h, label, text), "{label}: {text}");
    }
    // The rows: a job's card names its machine, materials and state.
    assert!(row_card_says(h, "Square", "Machine: Workbench test"));
    assert!(row_card_says(h, "Square", "Material: Cardstock"));
    assert!(row_card_says(h, "Step 1", "State: 42%"));
    // Every card text and word here is plain: no em-dash.
    for text in [
        panel::NOW_CARD,
        panel::NEXT_CARD,
        panel::RECENT_CARD,
        panel::NO_SIZE,
        panel::STAYS_OPEN_PICKED,
        panel::STAYS_OPEN_WAITS,
        panel::CARET_CARD,
        panel::NOT_CUTTING,
        panel::NOT_STARTED,
        jb::NOT_QUEUED,
    ] {
        assert!(!text.contains('\u{2014}'), "{text}");
    }
}

/// The accessible name of the Jobs rail, while the panel is folded.
fn rail_name(h: &mut AppHarness) -> String {
    rail_name_folded(h).expect("the Jobs rail")
}

/// The Jobs rail's name once the person folded the panel, if it shows.
fn rail_name_folded(h: &mut AppHarness) -> Option<String> {
    app_mut(h)
        .ui
        .prepare
        .panels
        .set_collapsed(flatcraft::ui::rails::SidePanel::Jobs, true);
    h.run_plan();
    h.query_all_by_role(Role::Button)
        .filter_map(|n| n.accesskit_node().label())
        .find(|l| l.starts_with("Open the Jobs panel"))
}

#[test]
fn the_rail_marks_a_waiting_job_amber_and_a_cutting_one_magenta() {
    // A job at its start check keeps the panel open (its card shows):
    // no rail then.
    let (_d, _s, mut h, _clock, _m) = waiting_window();
    assert!(
        rail_name_folded(&mut h).is_none(),
        "the panel stays while a card waits"
    );
    let (mut w, first, _second) = running_and_queued();
    assert_eq!(
        rail_name(&mut w.h),
        "Open the Jobs panel. 2 jobs · A job is running"
    );
    // A paused job waits for the person too.
    common::held::runner(&w.s).pause(first);
    common::held::step_until(&mut w.h, "it pauses", |h| {
        matches!(
            common::held::job(&app(h).session, first).state,
            JobState::Paused { .. }
        )
    });
    assert_eq!(
        rail_name(&mut w.h),
        "Open the Jobs panel. 2 jobs · A job waits for you"
    );
    common::held::runner(&w.s).stop(first);
}

#[test]
fn an_unsaved_designs_job_is_named_after_its_tab() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(
        &s,
        "object.import_svg",
        json!({ "svg": RECT_SVG, "name": "rect" }),
    );
    test_machine(&s);
    let (mut h, clock) = harness_with_clock(&dir, s.clone());
    send_to(&mut h, "Workbench test");
    step_until(&mut h, "the start check", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
    to_jobs(&mut h);
    past_quiet(&mut h, &clock);
    // The tab, the start check and the row say the same name.
    row(&h, "Untitled 1");
    h.get_by_role_and_label(Role::Button, &panel::action_name(panel::STOP, "Untitled 1"));
    assert!(
        h.query_all_by_label_contains(flatcraft_engine::job::DEFAULT_NAME)
            .next()
            .is_none(),
        "the engine's name never shows"
    );
}

#[test]
fn an_unsaved_design_without_its_tab_reads_as_unsaved() {
    let mut e = log_entry("e-9");
    e.document = flatcraft_engine::job::DEFAULT_NAME.into();
    let mut sel = log_entry("e-10");
    sel.document = format!("{}-selection", flatcraft_engine::job::DEFAULT_NAME);
    let dir = tempfile::tempdir().unwrap();
    cutlog::append(dir.path(), &e).unwrap();
    cutlog::append(dir.path(), &sel).unwrap();
    let s = session(&dir);
    let mut h = harness_with(&dir, s, |a| a);
    to_jobs(&mut h);
    row(&h, "Unsaved design");
    row(&h, "Unsaved design (selection)");
    assert!(
        h.query_all_by_label_contains(flatcraft_engine::job::DEFAULT_NAME)
            .next()
            .is_none()
    );
}

// ---------------------------------------------------------------- the preview

use flatcraft::ui::jobs::preview;
use flatcraft::ui::jobs::tree::Source;

/// The frozen job of the first live row.
fn live_frozen(h: &AppHarness) -> Arc<FrozenJob> {
    app(h)
        .ui
        .jobs
        .rows
        .iter()
        .find_map(|r| match &r.source {
            Source::Live(f) => Some(Arc::clone(f)),
            Source::Stored(_) | Source::Logged => None,
        })
        .expect("a live row")
}

/// The meshes painted last frame whose every vertex is `colour`, with
/// the area they cover in square points.
fn fills_in(h: &AppHarness, colour: egui::Color32) -> Vec<f32> {
    common::painted(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Mesh(m)
                if !m.vertices.is_empty() && m.vertices.iter().all(|v| v.color == colour) =>
            {
                Some(mesh_area(&m))
            }
            _ => None,
        })
        .collect()
}

fn mesh_area(m: &egui::Mesh) -> f32 {
    m.indices
        .chunks(3)
        .map(|t| {
            let [a, b, c] = [0, 1, 2].map(|k| m.vertices[t[k] as usize].pos);
            ((b - a).x * (c - a).y - (b - a).y * (c - a).x).abs() / 2.0
        })
        .sum()
}

#[test]
fn the_preview_names_the_machine_and_the_mat() {
    let (_d, _s, h, _clock, _m) = waiting_window();
    let texts = common::painted_texts(&h);
    assert!(
        texts.iter().any(|t| t == "Workbench test · Mat 12x12"),
        "{texts:?}"
    );
    // A screen reader reads it, and the arrows' texts too.
    h.get_by_label("Workbench test · Mat 12x12");
    h.get_by_label("40 mm");
    h.get_by_label("30 mm");
}

#[test]
fn the_preview_shows_width_and_height_of_the_pick() {
    let (_d, _s, h, _clock, _m) = waiting_window();
    let texts = common::painted_texts(&h);
    // The same whole millimetres as the row's "40 x 30 mm".
    assert!(texts.iter().any(|t| t == "40 mm"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "30 mm"), "{texts:?}");
}

#[test]
fn a_logged_job_shows_its_picture_and_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let png = tiny_skia::Pixmap::new(64, 48)
        .unwrap()
        .encode_png()
        .unwrap();
    let mut e = log_entry("e1");
    e.thumbnail = Some(cutlog::write_thumbnail(dir.path(), "e1", &png).unwrap());
    cutlog::append(dir.path(), &e).unwrap();
    let s = session(&dir);
    let mut h = harness_with(&dir, s, |a| a);
    to_jobs(&mut h);
    h.get_by_role_and_label(Role::Image, preview::PICTURE_NAME);
    let texts = common::painted_texts(&h);
    assert!(
        texts.iter().any(|t| t == preview::NO_PLAN_LOGGED),
        "{texts:?}"
    );
    h.get_by_label(preview::NO_PLAN_LOGGED);
    h.get_by_label("Cameo in the attic · Standard mat");
    // Its machine and mat as the log has them.
    assert!(
        texts
            .iter()
            .any(|t| t == "Cameo in the attic · Standard mat"),
        "{texts:?}"
    );
}

#[test]
fn a_coloured_step_fills_its_shapes() {
    let red = egui::Color32::from_rgb(0xD6, 0x28, 0x28);
    // Without a material colour: no fill.
    let (_d, s, mut h, _clock, machine) = waiting_window();
    assert!(preview::material_fills(&live_frozen(&h), None).is_empty());
    assert!(fills_in(&h, red).is_empty());
    // A step with one: its closed square is filled in it, under its
    // toolpaths, which keep the step colour.
    let steps = run(&s, "steps.list", json!({}));
    let id = steps["steps"][0]["id"].clone();
    run(
        &s,
        "steps.set",
        json!({ "id": id, "material_colour": "#D62828" }),
    );
    send(&s, &machine);
    h.run_plan();
    click_row(&mut h, "Rect", 1);
    h.run_plan();
    let frozen = match &app(&h).ui.jobs.rows[1].source {
        Source::Live(f) => Arc::clone(f),
        Source::Stored(_) | Source::Logged => panic!("live"),
    };
    let fills = preview::material_fills(&frozen, None);
    assert_eq!(fills.len(), 1, "one object, one fill");
    assert_eq!(fills[0].rgb, [0xD6, 0x28, 0x28]);
    let px = app(&h).ui.jobs.preview.view.px_per_mm;
    let areas = fills_in(&h, red);
    assert_eq!(areas.len(), 1, "{areas:?}");
    let mm2 = areas[0] / (px * px);
    assert!((mm2 - 1200.0).abs() < 20.0, "40 x 30 mm filled: {mm2}");
    // The lines are not in the sheet colour.
    assert!(!common::painted(&h).iter().any(|sh| match sh {
        egui::Shape::Path(p) => p.stroke.color == egui::epaint::ColorMode::Solid(red),
        egui::Shape::LineSegment { stroke, .. } => stroke.color == red,
        _ => false,
    }));
}

#[test]
fn two_passes_fill_once() {
    let (_d, s, mut h, _clock, machine) = waiting_window();
    let steps = run(&s, "steps.list", json!({}));
    let id = steps["steps"][0]["id"].clone();
    run(
        &s,
        "steps.set",
        json!({ "id": id, "material_colour": "#D62828", "passes": 2 }),
    );
    send(&s, &machine);
    h.run_plan();
    let frozen = match &app(&h).ui.jobs.rows[1].source {
        Source::Live(f) => Arc::clone(f),
        Source::Stored(_) | Source::Logged => panic!("live"),
    };
    assert_eq!(frozen.steps[0].passes, 2);
    let fills = preview::material_fills(&frozen, None);
    assert_eq!(fills.len(), 1);
    let area = mesh_area(&fills[0].mesh);
    assert!(
        (area - 1200.0).abs() < 20.0,
        "filled once, not cancelled: {area}"
    );
}

#[test]
fn the_preview_never_reads_the_open_document() {
    let (_d, s, mut h, _clock, _m) = waiting_window();
    let id = s.lock().unwrap().doc().document.objects[0].id.0;
    run(&s, "object.delete", json!({ "ids": [id] }));
    assert!(s.lock().unwrap().doc().document.objects.is_empty());
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    h.run_plan();
    to_jobs(&mut h);
    let texts = common::painted_texts(&h);
    assert!(texts.iter().any(|t| t == "40 mm"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "30 mm"), "{texts:?}");
}

#[test]
fn the_view_fits_again_when_the_pick_changes() {
    let (_d, _s, mut h, _clock, _m) = waiting_window();
    let fitted = app(&h).ui.jobs.preview.view;
    app_mut(&mut h).ui.jobs.preview.view.px_per_mm *= 3.0;
    h.run_plan();
    assert_ne!(app(&h).ui.jobs.preview.view, fitted, "a zoom stays");
    // Pick the job instead of its waiting step: fitted again.
    h.query_all_by_role_and_label(Role::ListItem, "Rect")
        .next()
        .unwrap()
        .click();
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.preview.view, fitted);
}

/// The job the person would send now to `machine`, frozen.
fn frozen_on(s: &SharedSession, machine: &MachineId) -> FrozenJob {
    let g = s.lock().unwrap();
    let m = g.machines.get(machine).unwrap().clone();
    flatcraft_engine::jobs::freeze(&g, g.doc().id(), &m, None, None).unwrap()
}

/// The box of the cut toolpaths of every step of `f`: where the preview
/// draws the lines.
fn lines_box(f: &FrozenJob) -> kurbo::Rect {
    f.steps
        .iter()
        .flat_map(|st| st.result.as_ref().unwrap().plan.toolpaths.iter())
        .filter(|tp| tp.kind == flatcraft_path::ToolpathKind::Cut)
        .flat_map(|tp| tp.points.iter())
        .map(|p| kurbo::Rect::from_points(*p, *p))
        .reduce(|a, b| a.union(b))
        .unwrap()
}

fn same_box(a: kurbo::Rect, b: kurbo::Rect) -> bool {
    (a.x0 - b.x0).abs() < 1e-9
        && (a.y0 - b.y0).abs() < 1e-9
        && (a.x1 - b.x1).abs() < 1e-9
        && (a.y1 - b.y1).abs() < 1e-9
}

#[test]
fn a_roll_is_named_by_its_width() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(
        &s,
        "object.import_svg",
        json!({ "svg": RECT_SVG, "name": "rect" }),
    );
    let machine = test_machine(&s);
    assert_eq!(
        preview::label(&frozen_on(&s, &machine), "Workbench test"),
        "Workbench test · Mat 12x12"
    );
    run(&s, "job.set_media", json!({ "id": "no-mat" }));
    let f = frozen_on(&s, &machine);
    assert_eq!(
        preview::label(&f, "Workbench test"),
        "Workbench test · Roll 305 mm wide"
    );
    assert!(same_box(
        preview::picked_bounds(&f, None).unwrap(),
        lines_box(&f)
    ));
    assert!((preview::media_rect(&f).unwrap().width() - 304.8).abs() < 1e-6);
    // A narrower roll on a plotter that does not mirror: its own width.
    run(&s, "job.set_roll_width", json!({ "width_mm": 200.0 }));
    let f = frozen_on(&s, &machine);
    assert_eq!(
        preview::label(&f, "Workbench test"),
        "Workbench test · Roll 200 mm wide"
    );
    let drawn = preview::media_rect(&f).unwrap();
    assert!((drawn.width() - 200.0).abs() < 1e-6, "{drawn:?}");
}

#[test]
fn a_plotter_job_without_its_mat_says_so_and_an_export_says_it_is_one() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(
        &s,
        "object.import_svg",
        json!({ "svg": RECT_SVG, "name": "rect" }),
    );
    let machine = test_machine(&s);
    let mut f = frozen_on(&s, &machine);
    assert_eq!(preview::no_plan_reason(&f, None), None);
    // The machine's profile no longer knows the mat.
    f.profile.media.clear();
    assert_eq!(
        preview::no_plan_reason(&f, None),
        Some(preview::NO_PLAN_MAT)
    );
    assert!(!preview::NO_PLAN_MAT.contains("export"));
    // An export machine.
    let export = {
        let mut g = s.lock().unwrap();
        let info = flatcraft_device::PresetInfo {
            id: "cricut-design-space-svg".into(),
            name: "Cricut".into(),
            system: true,
            inherits: None,
            simulator: false,
            developer: false,
            import_hint: None,
        };
        let dir = g.config_dir.clone();
        let mut id = None;
        let (fresh, written) =
            flatcraft_engine::machines::Machines::update(&dir, &g.machines, |m| {
                id = Some(m.add(&info, false))
            });
        written.unwrap();
        g.machines = fresh;
        id.unwrap()
    };
    let e = frozen_on(&s, &export);
    assert_eq!(
        preview::no_plan_reason(&e, None),
        Some(preview::NO_PLAN_EXPORT)
    );
}

/// A 20 x 10 mm rectangle.
const SMALL_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="100" y="100" width="20" height="10"/></svg>"#;

#[test]
fn a_picked_step_shows_its_own_box_also_after_an_empty_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(
        &s,
        "object.import_svg",
        json!({ "svg": RECT_SVG, "name": "rect" }),
    );
    // Step 2 holds nothing and is left out of the job; step 3 holds the
    // small rectangle.
    run(&s, "steps.add", json!({}));
    let small = run(
        &s,
        "object.import_svg",
        json!({ "svg": SMALL_SVG, "name": "small" }),
    )["id"]
        .as_u64()
        .unwrap();
    run(&s, "steps.add", json!({ "ids": [small] }));
    let machine = test_machine(&s);
    let (mut h, clock) = harness_with_clock(&dir, s.clone());
    send(&s, &machine);
    // The job waits at its start check in Jobs.
    step_until(&mut h, "the start check", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
    to_jobs(&mut h);
    past_quiet(&mut h, &clock);
    let f = live_frozen(&h);
    assert_eq!(f.steps.len(), 2, "the empty step is left out");
    // Open the job and pick its second step row.
    click_row(&mut h, "Untitled 1", 0);
    h.run_plan();
    // The job's second run is the document's step 3: "Step 2 Step 3".
    let name = format!("Step 2 {}", f.steps[1].step.name);
    click_row(&mut h, &name, 0);
    h.run_plan();
    assert_eq!(
        app(&h).ui.jobs.picked.as_ref().and_then(|p| p.step),
        Some(1)
    );
    let texts = common::painted_texts(&h);
    assert!(texts.iter().any(|t| t == "20 mm"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "10 mm"), "{texts:?}");
    assert!(!texts.iter().any(|t| t == "40 mm"), "{texts:?}");
}

#[test]
fn the_arrows_measure_where_a_mirrored_job_cuts() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(
        &s,
        "object.import_svg",
        json!({ "svg": RECT_SVG, "name": "rect" }),
    );
    // A second rectangle in a step of its own: a mirror for iron-on flips
    // the layout across both.
    let r = run(
        &s,
        "object.import_svg",
        json!({ "svg": RECT_SVG, "name": "right" }),
    );
    let right = r["id"].as_u64().unwrap();
    run(
        &s,
        "object.move",
        json!({ "ids": [right], "x_mm": 100.0, "y_mm": 20.0 }),
    );
    run(&s, "steps.add", json!({ "ids": [right] }));
    let machine = test_machine(&s);
    run(&s, "job.set_mirror", json!({ "mirror": "layout" }));
    let f = frozen_on(&s, &machine);
    assert!(f.steps[0].mirror.is_some());
    // Step 1's arrows stand over its lines, where the blade cuts it.
    let one = preview::picked_bounds(&f, Some(0)).unwrap();
    let lines = f.steps[0]
        .result
        .as_ref()
        .unwrap()
        .plan
        .toolpaths
        .iter()
        .flat_map(|tp| tp.points.iter())
        .map(|p| kurbo::Rect::from_points(*p, *p))
        .reduce(|a, b| a.union(b))
        .unwrap();
    assert!(same_box(one, lines), "{one:?} vs {lines:?}");
    assert!((one.x0 - 100.0).abs() < 0.6, "flipped over: {one:?}");
    assert!(same_box(
        preview::picked_bounds(&f, None).unwrap(),
        lines_box(&f)
    ));
}

#[test]
fn a_roll_that_mirrors_y_shows_its_own_width_and_the_box_where_the_lines_are() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(
        &s,
        "object.import_svg",
        json!({ "svg": RECT_SVG, "name": "rect" }),
    );
    let machine = {
        let mut g = s.lock().unwrap();
        let info = flatcraft_device::PresetInfo {
            id: "jinka-xl-pro-721".into(),
            name: "Jinka".into(),
            system: true,
            inherits: None,
            simulator: false,
            developer: false,
            import_hint: None,
        };
        let dir = g.config_dir.clone();
        let mut id = None;
        let (fresh, written) =
            flatcraft_engine::machines::Machines::update(&dir, &g.machines, |m| {
                id = Some(m.add(&info, false))
            });
        written.unwrap();
        g.machines = fresh;
        id.unwrap()
    };
    run(&s, "job.set_plotter", json!({ "id": "jinka-xl-pro-721" }));
    run(&s, "job.set_roll_width", json!({ "width_mm": 400.0 }));
    run(&s, "job.set_start_at_origin", json!({ "on": false }));
    let f = frozen_on(&s, &machine);
    assert!(f.profile.axis.mirror_y);
    assert_eq!(preview::label(&f, "Jinka"), "Jinka · Roll 400 mm wide");
    let b = preview::picked_bounds(&f, None).unwrap();
    assert!(same_box(b, lines_box(&f)), "{b:?} vs {:?}", lines_box(&f));
    assert!(
        (b.x0 - 20.0).abs() < 0.6 && (b.y0 - 20.0).abs() < 0.6,
        "{b:?}"
    );
}

#[test]
fn a_drag_that_starts_on_a_label_pans_the_preview() {
    let (_d, _s, mut h, _clock, _m) = waiting_window();
    let before = app(&h).ui.jobs.preview.view;
    let at = h.get_by_label("40 mm").rect().center();
    common::prepare::drag(&mut h, at, at + egui::vec2(60.0, 40.0));
    let after = app(&h).ui.jobs.preview.view;
    assert_eq!(after.px_per_mm, before.px_per_mm);
    assert!(
        (after.offset - before.offset - egui::vec2(60.0, 40.0)).length() < 1.0,
        "{before:?} -> {after:?}"
    );
}

// ---------------------------------------------------------------- the bar

use flatcraft::ui::collapse::{self, Level};
use flatcraft::ui::jobs::bar::{self, JobsGroup};

/// True when the bar's button `name` is dimmed.
fn bar_dimmed(h: &AppHarness, name: &str) -> bool {
    h.get_by_role_and_label(Role::Button, name)
        .accesskit_node()
        .is_disabled()
}

#[test]
fn the_bar_acts_on_the_picked_job() {
    let (mut w, first, second) = running_and_queued();
    let h = &mut w.h;
    assert_eq!(
        bar::GROUPS.iter().map(|g| g.title()).collect::<Vec<_>>(),
        ["Job", "Again", "List"]
    );
    // Pick the job that waits in line (Next, under the running one).
    h.query_all_by_role_and_label(Role::ListItem, "Square")
        .nth(1)
        .unwrap()
        .click();
    h.run_plan();
    assert_eq!(app(h).ui.jobs.picked.as_ref().unwrap().key, job(second.0));
    assert!(bar_dimmed(h, panel::PAUSE));
    assert!(bar_dimmed(h, panel::STOP));
    assert!(card_says(h, panel::STOP, panel::NOT_STARTED));
    assert!(bar_dimmed(h, bar::START));
    assert!(card_says(h, bar::START, bar::NOT_WAITING));
    assert!(!bar_dimmed(h, panel::CANCEL));
    h.get_by_role_and_label(Role::Button, panel::CANCEL).click();
    h.run_plan();
    assert_eq!(common::held::job(&w.s, second).state, JobState::Cancelled);
    // Pick the running one: Cancel is dimmed, Pause pauses it.
    let h = &mut w.h;
    row(h, "Square").click();
    h.run_plan();
    assert_eq!(app(h).ui.jobs.picked.as_ref().unwrap().key, job(first.0));
    assert!(bar_dimmed(h, panel::CANCEL));
    assert!(card_says(h, panel::CANCEL, jb::NOT_QUEUED));
    assert!(!bar_dimmed(h, panel::PAUSE));
    h.get_by_role_and_label(Role::Button, panel::PAUSE).click();
    h.run_plan();
    let s = w.s.clone();
    step_until(&mut w.h, "the job pauses", |_| {
        matches!(common::held::job(&s, first).state, JobState::Paused { .. })
    });
    w.h.run_plan();
    // Paused, the bar offers Resume in Pause's place.
    assert!(!bar_dimmed(&w.h, panel::RESUME));
    assert!(
        w.h.query_by_role_and_label(Role::Button, panel::PAUSE)
            .is_none()
    );
    // Stop asks first, with the name the row shows.
    assert!(app(&w.h).ui.machines.stop.is_none());
    w.h.get_by_role_and_label(Role::Button, panel::STOP).click();
    w.h.run_plan();
    let ask = app(&w.h)
        .ui
        .machines
        .stop
        .clone()
        .expect("the Stop question");
    assert_eq!(ask.job, first);
    w.h.get_by_label(&flatcraft::ui::machines_panel::stop_title("Square"));
    assert!(common::held::job(&w.s, first).state.is_active());
}

#[test]
fn bar_buttons_without_a_pick_are_dimmed_and_say_why() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_with(&dir, s, |a| a);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    to_jobs(&mut h);
    assert!(app(&h).ui.jobs.picked.is_none());
    for name in [bar::START, panel::PAUSE, panel::STOP, panel::CANCEL] {
        assert!(bar_dimmed(&h, name), "{name}");
        assert!(card_says(&mut h, name, bar::NOTHING_PICKED), "{name}");
    }
    assert!(bar_dimmed(&h, jb::CLEAR));
    assert!(card_says(&mut h, jb::CLEAR, jb::NOTHING_TO_CLEAR));
    assert!(bar_dimmed(&h, jb::UNDO_CLEAR));
    assert!(card_says(&mut h, jb::UNDO_CLEAR, jb::NOTHING_TO_UNDO));
    assert!(!bar_dimmed(&h, jb::OPEN_JOURNAL));
    // Each group's footer says what the group is for.
    for g in bar::GROUPS {
        assert!(card_says(&mut h, &bar::footer_name(g), g.card()), "{g:?}");
    }
    assert_eq!(
        JobsGroup::Job.card(),
        "What to do with the picked job: start it at its check, pause, stop or take it out of the line."
    );
    assert_eq!(
        JobsGroup::List.card(),
        "Tidies the list: clears what ended in this session, or opens the journal with every job."
    );
    assert_eq!(bar::NOTHING_PICKED, "Pick a job on the right first.");
    assert_eq!(
        bar::NOT_WAITING,
        "The picked job does not wait for you. Start works on a job at its start check."
    );
    assert_eq!(
        bar::NOT_LIVE,
        "The picked job has ended. Only a job that runs or waits can be paused, stopped or cancelled."
    );
    // A job that ended: only Start says it does not wait.
    cutlog::append(dir.path(), &log_entry("e1")).unwrap();
    app_mut(&mut h).ui.workspace = Workspace::Home;
    h.run_plan();
    to_jobs(&mut h);
    row(&h, "Kept sticker");
    assert!(app(&h).ui.jobs.picked.is_some());
    assert!(card_says(&mut h, bar::START, bar::NOT_WAITING));
    for name in [panel::PAUSE, panel::STOP, panel::CANCEL] {
        assert!(bar_dimmed(&h, name), "{name}");
        assert!(card_says(&mut h, name, bar::NOT_LIVE), "{name}");
    }
    for text in [
        bar::NOTHING_PICKED,
        bar::NOT_WAITING,
        bar::NOT_LIVE,
        bar::NO_CARD,
        bar::FOLDED,
        bar::START_CARD,
        jb::NOTHING_TO_CLEAR,
        jb::NOTHING_TO_UNDO,
        JobsGroup::Job.card(),
        JobsGroup::List.card(),
    ] {
        assert!(!text.contains('\u{2014}'), "{text}");
    }
}

#[test]
fn a_job_waiting_for_a_folder_says_what_it_waits_for() {
    let mut check = start_check_of(0);
    check.reason = CheckReason::Folder;
    let mut st = JobsState::default();
    rebuild(&mut st, vec![view(1, JobState::Waiting(check))]);
    assert!(st.picked.is_some());
    let none = flatcraft::ui::start_check::StartChecks::default();
    let why = bar::start_why_of(&st, &none);
    assert_eq!(why.as_deref(), Some(bar::WAITS_FOR_FOLDER));
    assert!(!why.unwrap().contains("does not wait"));
    assert!(bar::WAITS_FOR_FOLDER.contains(flatcraft::ui::toasts::PICK_FOLDER));
    assert!(!bar::WAITS_FOR_FOLDER.contains('\u{2014}'));
    // At its start check without a card yet: the card is on its way.
    rebuild(&mut st, vec![view(1, JobState::Waiting(start_check_of(0)))]);
    assert_eq!(bar::start_why_of(&st, &none).as_deref(), Some(bar::NO_CARD));
    // Start moves whatever the machine holds, a pen too.
    assert!(bar::START_CARD.contains("the machine moves right away"));
    assert!(!bar::START_CARD.contains("knife"));
}

/// A square sent to File Output from this session: it is done and
/// logged, and Jobs shows.
fn one_done_job() -> (tempfile::TempDir, SharedSession, AppHarness) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    common::import_square(&s);
    let file_output = s.lock().unwrap().machines.list[0].id.clone();
    let mut h = harness_with(&dir, s.clone(), |a| a);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    h.run_plan();
    let done = send(&s, &file_output);
    step_until(&mut h, "the job is done and logged", |_| {
        runner_jobs(&s)
            .iter()
            .any(|j| j.id == done && j.state == JobState::Done && j.cut_log_entry.is_some())
    });
    h.run_plan();
    // A held back "How did it go?" is not part of these tests.
    app_mut(&mut h).ui.outcome = None;
    app_mut(&mut h).ui.outcome_next.clear();
    to_jobs(&mut h);
    (dir, s, h)
}

#[test]
fn clear_and_undo_clear_work_from_the_bar() {
    let (dir, s, mut h) = one_done_job();
    assert_eq!(app(&h).ui.jobs.count(), 1);
    let log_bytes = std::fs::read(cutlog::path(dir.path())).unwrap();
    assert!(!bar_dimmed(&h, jb::CLEAR));
    assert!(card_says(&mut h, jb::CLEAR, jb::CLEAR_CARD));
    assert!(bar_dimmed(&h, jb::UNDO_CLEAR));
    h.get_by_role_and_label(Role::Button, jb::CLEAR).click();
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.count(), 0);
    h.get_by_label(panel::EMPTY);
    // Nothing is deleted.
    assert_eq!(std::fs::read(cutlog::path(dir.path())).unwrap(), log_bytes);
    assert_eq!(runner_jobs(&s).len(), 1);
    assert!(bar_dimmed(&h, jb::CLEAR));
    assert!(!bar_dimmed(&h, jb::UNDO_CLEAR));
    assert!(card_says(&mut h, jb::UNDO_CLEAR, jb::UNDO_CLEAR_CARD));
    h.get_by_role_and_label(Role::Button, jb::UNDO_CLEAR)
        .click();
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.count(), 1);
    assert!(!bar_dimmed(&h, jb::CLEAR));
    assert!(bar_dimmed(&h, jb::UNDO_CLEAR));
}

#[test]
fn open_the_journal_from_the_bar() {
    let (_dir, _s, mut h) = one_done_job();
    assert!(card_says(&mut h, jb::OPEN_JOURNAL, jb::OPEN_JOURNAL_CARD));
    // A Clear before keeps its undo: it works after a look in the Journal.
    h.get_by_role_and_label(Role::Button, jb::CLEAR).click();
    h.run_plan();
    assert!(app(&h).ui.jobs.can_undo());
    h.get_by_role_and_label(Role::Button, jb::OPEN_JOURNAL)
        .click();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Journal);
    to_jobs(&mut h);
    assert_eq!(app(&h).ui.jobs.count(), 0);
    h.get_by_role_and_label(Role::Button, jb::UNDO_CLEAR)
        .click();
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.count(), 1, "Undo clear still works");
}

/// The bar folds List first and Job last, and Job never becomes a tile
/// (D16). Seven buttons fit the bar down to the smallest window
/// (`MIN_WINDOW`, 900 pt), so the folds show only in a test window
/// narrower than that.
#[test]
fn the_bar_folds_list_first() {
    let at = |width: f32| {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let mut h = common::harness_sized(&dir, s, [width, 700.0], 8, |a| a);
        to_jobs(&mut h);
        let level = collapse::level(&h.ctx, bar::bar_id()).expect("drawn");
        // It stays as it is.
        h.step();
        assert_eq!(collapse::level(&h.ctx, bar::bar_id()), Some(level));
        (dir, h, level)
    };
    let list_tile = |h: &AppHarness| {
        h.query_by_role_and_label(Role::Button, JobsGroup::List.title())
            .is_some()
    };
    // Every size the window can take: all groups whole, with labels.
    for width in [flatcraft::ui::MIN_WINDOW[0], 1000.0, 1400.0] {
        let (_d, h, level) = at(width);
        assert_eq!(level, Level::Full, "{width}");
        assert!(!list_tile(&h), "{width}");
        let debug = h.get_by_label("Debug panel").rect();
        for g in bar::GROUPS {
            let r = h.get_by_label(&bar::footer_name(g)).rect();
            assert!(r.right() < debug.left(), "{width}: {g:?}");
        }
    }
    // Narrower, List goes icon-only first, then becomes its tile while
    // Again and Job keep their labels.
    let (_d, h, level) = at(600.0);
    assert_eq!(level, Level::Folded(1));
    // List went icon-only: its buttons have no label, the others keep theirs.
    let width = |name: &str| h.get_by_role_and_label(Role::Button, name).rect().width();
    let (_d, full, _) = at(1000.0);
    let full_width = |name: &str| {
        full.get_by_role_and_label(Role::Button, name)
            .rect()
            .width()
    };
    assert!(width(jb::OPEN_JOURNAL) < full_width(jb::OPEN_JOURNAL));
    for name in [bar::START, ra::RUN_AGAIN] {
        assert_eq!(width(name), full_width(name), "{name}");
    }
    assert!(!list_tile(&h));
    h.get_by_label(&bar::footer_name(JobsGroup::List));
    let (_d, mut h, level) = at(520.0);
    assert_eq!(level, Level::Folded(2));
    assert!(list_tile(&h));
    for g in [JobsGroup::Job, JobsGroup::Again] {
        h.get_by_label(&bar::footer_name(g));
    }
    assert!(
        h.query_by_label(&bar::footer_name(JobsGroup::List))
            .is_none()
    );
    // The tile opens the group's buttons with their names.
    h.get_by_role_and_label(Role::Button, JobsGroup::List.title())
        .click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, jb::OPEN_JOURNAL);
    // Then Again the same way: icon-only, then its tile.
    let again_tile = |h: &AppHarness| {
        h.query_by_role_and_label(Role::Button, JobsGroup::Again.title())
            .is_some()
    };
    let (_d, h, level) = at(475.0);
    assert_eq!(level, Level::Folded(3));
    let again = h.get_by_role_and_label(Role::Button, ra::RUN_AGAIN);
    assert!(again.rect().width() < full_width(ra::RUN_AGAIN));
    assert!(!again_tile(&h));
    let (_d, h, level) = at(460.0);
    assert_eq!(level, Level::Folded(4));
    assert!(again_tile(&h));
    // Even narrower, Job goes icon-only but never becomes a tile.
    let (_d, h, level) = at(380.0);
    assert_eq!(level, Level::Folded(5));
    assert!(
        h.query_by_role_and_label(Role::Button, JobsGroup::Job.title())
            .is_none()
    );
    h.get_by_role_and_label(Role::Button, bar::START);
}

// ---------------------------------------------------------------- notices

use flatcraft::ui::frame;
use flatcraft::ui::toasts::{self, ToastAction};

/// The notices that lead to Jobs: their text and their job.
fn show_job_notices(h: &AppHarness) -> Vec<(String, JobId)> {
    app(h)
        .ui
        .toasts
        .iter()
        .filter_map(|t| match &t.action {
            Some(ToastAction::ShowJob(id)) => Some((t.text.clone(), *id)),
            _ => None,
        })
        .collect()
}

fn titles(cmds: &[egui::ViewportCommand]) -> Vec<String> {
    cmds.iter()
        .filter_map(|c| match c {
            egui::ViewportCommand::Title(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_wait_elsewhere_gives_one_notice_and_no_switch() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(
        &s,
        "object.import_svg",
        json!({ "svg": RECT_SVG, "name": "rect" }),
    );
    test_machine(&s);
    run(
        &s,
        "project.save",
        json!({ "path": dir.path().join("Rect.flatcraft") }),
    );
    let (mut h, _clock) = harness_with_clock(&dir, s.clone());
    let sent = common::capture(&mut h, |h| {
        send_to(h, "Workbench test");
        step_until(h, "the start check", |h| {
            !app(h).ui.start_check.cards.is_empty()
        });
        for _ in 0..3 {
            h.step();
        }
    })
    .viewport;
    assert_eq!(titles(&sent), ["Waiting: FlatCraft"], "{sent:?}");
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare, "no switch");
    let id = waiting_id(&s);
    assert_eq!(
        show_job_notices(&h),
        vec![(toasts::waits_notice("Rect", "Workbench test"), id)]
    );
    assert_eq!(
        toasts::waits_notice("Rect", "Workbench test"),
        "Rect waits for you on Workbench test."
    );
    // More frames bring no second notice for the same wait.
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(show_job_notices(&h).len(), 1);
    // Nothing took the keyboard: no widget has the focus.
    assert!(h.ctx.memory(|m| m.focused()).is_none());
    // The notice's button leads to Jobs, the waiting step picked.
    h.get_by_role_and_label(Role::Button, toasts::SHOW_JOB)
        .click();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Jobs);
    assert_eq!(
        app(&h).ui.jobs.picked,
        Some(Pick::new(RowKey::Job(id), Some(0)))
    );
    h.run_plan();
    assert!(show_job_notices(&h).is_empty(), "the notice did its job");
    common::held::runner(&s).stop(id);
}

#[test]
fn the_notice_goes_when_the_wait_ends() {
    let (_d, s, mut h, _clock, _m) = sent_in_prepare();
    h.run_plan();
    assert_eq!(show_job_notices(&h).len(), 1);
    let id = waiting_id(&s);
    common::held::runner(&s).stop(id);
    step_until(&mut h, "the notice goes", |h| {
        show_job_notices(h).is_empty()
    });
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
}

#[test]
fn no_notice_while_in_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(
        &s,
        "object.import_svg",
        json!({ "svg": RECT_SVG, "name": "rect" }),
    );
    let machine = test_machine(&s);
    let (mut h, _clock) = harness_with_clock(&dir, s.clone());
    to_jobs(&mut h);
    send(&s, &machine);
    step_until(&mut h, "the start check", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
    h.run_plan();
    assert!(show_job_notices(&h).is_empty());
    // The wait was seen in Jobs: leaving brings no notice for it.
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    h.run_plan();
    h.run_plan();
    assert!(show_job_notices(&h).is_empty());
    common::held::runner(&s).stop(waiting_id(&s));
}

#[test]
fn a_job_behind_another_says_up_next_with_a_way_to_jobs() {
    let mut w = common::held::held_window();
    let first = w.running_job();
    send_to(&mut w.h, "Workbench test");
    let s = w.s.clone();
    let second = || {
        common::held::runner(&s)
            .jobs()
            .into_iter()
            .find(|j| j.state == JobState::Queued)
            .map(|j| j.id)
    };
    step_until(&mut w.h, "the second job waits in line", |_| {
        second().is_some()
    });
    let second = second().unwrap();
    step_until(&mut w.h, "the notice", |h| !show_job_notices(h).is_empty());
    assert_eq!(
        show_job_notices(&w.h),
        vec![(toasts::up_next_notice("Workbench test"), second)]
    );
    assert_eq!(
        toasts::up_next_notice("Workbench test"),
        "Up next on Workbench test."
    );
    assert!(
        !app(&w.h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text == flatcraft::ui::QUEUED),
        "a plotter job says where it is next"
    );
    assert_eq!(app(&w.h).ui.workspace, Workspace::Prepare);
    // Its turn comes: the notice says it waits for you now.
    w.hold.release();
    let want = vec![(toasts::waits_notice("Square", "Workbench test"), second)];
    step_until(&mut w.h, "the waiting notice replaces it", |h| {
        show_job_notices(h) == want
    });
    assert_eq!(app(&w.h).ui.workspace, Workspace::Prepare);
    w.h.get_by_role_and_label(Role::Button, toasts::SHOW_JOB)
        .click();
    w.h.run_plan();
    assert_eq!(app(&w.h).ui.workspace, Workspace::Jobs);
    assert_eq!(
        app(&w.h).ui.jobs.picked,
        Some(Pick::new(RowKey::Job(second), Some(0)))
    );
    assert_eq!(common::held::job(&w.s, first).state, JobState::Done);
    common::held::runner(&w.s).stop(second);
}

#[test]
fn up_next_shows_its_job_in_jobs() {
    let mut w = common::held::held_window();
    let first = w.running_job();
    send_to(&mut w.h, "Workbench test");
    step_until(&mut w.h, "the notice", |h| !show_job_notices(h).is_empty());
    let second = show_job_notices(&w.h)[0].1;
    w.h.get_by_role_and_label(Role::Button, toasts::SHOW_JOB)
        .click();
    w.h.run_plan();
    assert_eq!(app(&w.h).ui.workspace, Workspace::Jobs);
    assert_eq!(
        app(&w.h).ui.jobs.picked.as_ref().map(|p| p.key.clone()),
        Some(RowKey::Job(second))
    );
    w.h.run_plan();
    assert!(show_job_notices(&w.h).is_empty());
    common::held::runner(&w.s).stop(first);
    common::held::runner(&w.s).cancel(second);
}

#[test]
fn a_paused_job_counts_in_the_marker() {
    let mut w = common::held::held_window();
    let first = w.running_job();
    let marker = |h: &AppHarness| (frame::row(Workspace::Jobs).marker)(app(h));
    assert_eq!(marker(&w.h), 0, "a running job waits for nobody");
    common::held::runner(&w.s).pause(first);
    let s = w.s.clone();
    step_until(&mut w.h, "it pauses", |_| {
        matches!(common::held::job(&s, first).state, JobState::Paused { .. })
    });
    w.h.run_plan();
    assert_eq!(marker(&w.h), 1);
    assert_eq!(marker(&w.h), app(&w.h).indicator_counts().waiting);
    to_jobs(&mut w.h);
    let row = app(&w.h)
        .ui
        .jobs
        .rows
        .iter()
        .find(|r| r.key == RowKey::Job(first))
        .expect("the paused job's row")
        .group;
    assert_eq!(row, Group::Now);
    common::held::runner(&w.s).stop(first);
}

#[test]
fn the_marker_and_the_indicator_agree() {
    let dir = tempfile::tempdir().unwrap();
    let bus = Arc::new(FakeFinder::new(vec![(
        Found {
            strings: Default::default(),
            vid: 0x0b4d,
            pid: 0x112b,
            serial: Some("SER1".into()),
            port: "usb-1".into(),
        },
        vec![FakeEvent::status("0"); 4],
    )]));
    std::fs::create_dir_all(dir.path().join("output")).unwrap();
    let mut machines = Machines::seeded(Some(dir.path().join("output")));
    let info = PresetInfo {
        id: "silhouette-cameo-2".into(),
        name: "Cameo".into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    };
    let cameo = machines.add_with_serial(&info, false, Some("SER1".into()));
    machines.save(dir.path()).unwrap();
    Machines::read(dir.path())
        .unwrap()
        .mark_needs_reset(dir.path(), &cameo)
        .unwrap();
    let profiles = flatcraft_device::ProfileStore::load(&dir.path().join("profiles")).unwrap();
    let s: SharedSession = Arc::new(std::sync::Mutex::new(Session::with_finder(
        profiles,
        flatcraft_engine::prefs::Preferences::default(),
        true,
        dir.path().to_path_buf(),
        Arc::clone(&bus) as Arc<dyn Finder>,
    )));
    common::import_square(&s);
    let hold = common::held::Hold::default();
    let _go = common::held::LetGo(hold.clone());
    s.lock().unwrap().use_transports(Box::new(hold.clone()));
    let one = common::held::test_machine(&s);
    let two = common::held::add_machine(&s, "test-machine", "Workbench test 2", None);
    let mut h = harness_with(&dir, s.clone(), |a| {
        a.with_device_polling(flatcraft::ui::devices::Polling::Inline)
    });
    // A paused job on one test machine.
    let paused = common::held::send(&s, &one);
    common::held::runner(&s)
        .start(paused, Origin::User, false)
        .unwrap();
    step_until(
        &mut h,
        "it runs",
        |_| matches!(common::held::job(&s, paused).state, JobState::Running { progress, .. } if progress > 0.4),
    );
    common::held::runner(&s).pause(paused);
    step_until(&mut h, "it pauses", |_| {
        matches!(common::held::job(&s, paused).state, JobState::Paused { .. })
    });
    // A job at its start check on the other.
    let waiting = common::held::send(&s, &two);
    step_until(&mut h, "it waits", |_| {
        matches!(common::held::job(&s, waiting).state, JobState::Waiting(_))
    });
    h.run_plan();
    assert_eq!(app(&h).indicator_counts().waiting, 3);
    assert_eq!((frame::row(Workspace::Jobs).marker)(app(&h)), 3);
    common::held::runner(&s).stop(paused);
    common::held::runner(&s).stop(waiting);
}

// ---------------------------------------------------------------- the rows, their buttons and what Clear keeps

use flatcraft::ui::machines_panel as mp;
use flatcraft::ui::{outcome, start_check};
use flatcraft_engine::jobs::JobRunner;

/// The tab of the unsaved design these tests send.
const UNSAVED_TAB: &str = "Untitled 1";

fn runner(s: &SharedSession) -> Arc<JobRunner> {
    s.lock().unwrap().jobs.clone()
}

/// A cut log entry of the job `document`, ended `end` on `target` at
/// `date`.
fn entry(id: &str, document: &str, target: Target, end: JobEnd, date: &str) -> CutEntry {
    let mut e = file_entry(id, target);
    e.document = document.into();
    e.end = Some(end);
    e.date = date.into();
    e
}

fn log(dir: &tempfile::TempDir, e: &CutEntry) {
    cutlog::append(dir.path(), e).unwrap();
}

/// A window on a session without jobs of this run, its hover cards shown
/// at once.
fn plain_window(
    dir: &tempfile::TempDir,
    setup: impl FnOnce(flatcraft::ui::FlatCraftApp) -> flatcraft::ui::FlatCraftApp,
) -> (SharedSession, AppHarness) {
    let s = session(dir);
    let mut h = harness_with(dir, s.clone(), setup);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    h.run_plan();
    (s, h)
}

/// The job rows named `label`, top to bottom.
fn rows<'a>(h: &'a AppHarness, label: &'a str) -> Vec<egui_kittest::Node<'a>> {
    let mut found: Vec<_> = h
        .query_all_by_role_and_label(Role::ListItem, label)
        .collect();
    found.sort_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
    found
}

fn top_of(h: &AppHarness, label: &str) -> f32 {
    rows(h, label)
        .first()
        .unwrap_or_else(|| panic!("{label} is in the list"))
        .rect()
        .top()
}

/// Picks the row named `label`: what it offers shows under it.
fn pick(h: &mut AppHarness, label: &str) {
    row(h, label).click();
    h.run_plan();
}

/// Whether the picked row offers "Rate...".
fn rate_offered(h: &AppHarness) -> bool {
    h.query_by_role_and_label(Role::Button, jb::RATE).is_some()
}

fn press_bar(h: &mut AppHarness, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_plan();
}

/// A File Output send of this session, done; its held back "How did it
/// go?" is not part of these tests.
fn file_job(s: &SharedSession, h: &mut AppHarness) -> JobId {
    let file_output = s
        .lock()
        .unwrap()
        .machines
        .list
        .iter()
        .find(|m| m.name == "File Output")
        .unwrap()
        .id
        .clone();
    let id = send(s, &file_output);
    step_until(h, "the file job is done", |_| {
        runner(s)
            .get(id)
            .is_some_and(|j| j.state == JobState::Done && j.cut_log_entry.is_some())
    });
    h.run_plan();
    app_mut(h).ui.outcome = None;
    app_mut(h).ui.outcome_next.clear();
    h.run_plan();
    id
}

#[test]
fn the_live_rows_stand_above_history() {
    let (mut w, first, second) = running_and_queued();
    // History, newer than both: still below them.
    log(
        &w.dir,
        &entry(
            "h1",
            "Old birthday card",
            Target::File { files: vec![] },
            JobEnd::Done,
            "2099-01-01T00:00:00Z",
        ),
    );
    w.h.run_plan();
    let h = &mut w.h;
    let live = rows(h, "Square");
    assert_eq!(live.len(), 2, "the running and the queued job");
    let history = top_of(h, "Old birthday card");
    assert!(live.iter().all(|r| r.rect().top() < history));
    // Each row's card names its machine and its state.
    assert!(row_card_says(h, "Square", "Machine: Workbench test"));
    assert!(row_card_says(
        h,
        "Old birthday card",
        "Machine: Cameo in the attic"
    ));
    assert!(row_card_says(h, "Old birthday card", "State: Done"));
    // Cancel takes the queued job out; its row leaves the line.
    let cancel = panel::action_name(panel::CANCEL, "Square");
    h.query_all_by_role_and_label(Role::Button, &cancel)
        .find(|n| !n.accesskit_node().is_disabled())
        .expect("the queued job's Cancel")
        .click();
    h.run_plan();
    assert_eq!(common::held::job(&w.s, second).state, JobState::Cancelled);
    assert!(common::held::job(&w.s, first).state.is_active());
    assert_eq!(rows(&w.h, "Square").len(), 1);
}

/// Rates the one step of `entry`: all the way through, a clean backing.
fn rate_worked(s: &SharedSession, entry: &str, note: &str) {
    let block = flatcraft_engine::materials::StepAnswer {
        step: 0,
        through: flatcraft_engine::materials::Through::Yes,
        backing: Some(flatcraft_engine::materials::Backing::No),
        something_else: false,
        blade_depth: None,
    };
    s.lock()
        .unwrap()
        .record_rating(entry, &[block], note, false)
        .unwrap();
}

#[test]
fn rate_opens_the_outcome_dialog_for_that_job() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = plain_window(&dir, |a| a);
    let failed = JobEnd::Failed {
        reason: "Jam.".into(),
    };
    let file = Target::File {
        files: vec![dir.path().join("output/x.gpgl")],
    };
    for (id, name, target, end, day) in [
        ("u1", "First cut", Target::Usb, JobEnd::Done, 1),
        ("u2", "Second cut", Target::Usb, JobEnd::Done, 2),
        ("u3", "Rated cut", Target::Usb, JobEnd::Done, 3),
        ("u4", "Torn cut", Target::Usb, failed, 4),
        ("u5", "File job", file, JobEnd::Done, 5),
    ] {
        let date = format!("2026-11-0{day}T10:00:00Z");
        log(&dir, &entry(id, name, target, end, &date));
    }
    rate_worked(&s, "u3", "clean");
    to_jobs(&mut h);
    // Newest first.
    assert!(top_of(&h, "File job") < top_of(&h, "Second cut"));
    assert!(top_of(&h, "Second cut") < top_of(&h, "First cut"));
    // The unrated done cuts offer Rate, a File Output job too; a rated
    // and a failed one do not (`outcome::can_rate`).
    for (name, offers) in [
        ("File job", true),
        ("Torn cut", false),
        ("Rated cut", false),
        ("Second cut", true),
        ("First cut", true),
    ] {
        pick(&mut h, name);
        assert_eq!(rate_offered(&h), offers, "{name}");
    }
    // The rated one says its result in a word.
    assert!(row_card_says(&mut h, "Rated cut", "Rating: Worked"));
    press_bar(&mut h, jb::RATE);
    let open = app(&h).ui.outcome.as_ref().expect("How did it go? opens");
    assert_eq!(open.entry, "u1");
    h.get_by_label(outcome::THROUGH_Q);
    // Escape closes the question; Jobs stays with its pick.
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(app(&h).ui.outcome.is_none());
    assert_eq!(app(&h).ui.workspace, Workspace::Jobs);
    // Saving a rating takes the Rate button away.
    pick(&mut h, "File job");
    press_bar(&mut h, jb::RATE);
    assert_eq!(app(&h).ui.outcome.as_ref().unwrap().entry, "u5");
    h.get_by_role_and_label(Role::RadioButton, outcome::THROUGH_NO)
        .click();
    h.run_plan();
    h.root()
        .children_recursive()
        .filter(|n| n.accesskit_node().role() == Role::Dialog)
        .find(|d| d.query_by_label(outcome::THROUGH_Q).is_some())
        .expect("the question is open")
        .get_by_role_and_label(Role::Button, outcome::SAVE)
        .click();
    h.run_plan();
    assert!(app(&h).ui.outcome.is_none());
    pick(&mut h, "File job");
    assert!(!rate_offered(&h));
    // A Rate click never opens over another dialog.
    pick(&mut h, "Second cut");
    app_mut(&mut h).ui.machines.stop = Some(mp::StopAsk {
        job: JobId(999),
        name: "Elsewhere".into(),
        plotter: false,
    });
    press_bar(&mut h, jb::RATE);
    assert!(app(&h).ui.outcome.is_none(), "not over another dialog");
    app_mut(&mut h).ui.machines.stop = None;
    h.run_plan();
}

/// An entry that does not say how its job ended is no Done job: no Rate
/// and no rating, as the rating itself sees it.
#[test]
fn an_entry_without_its_end_is_not_done() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = plain_window(&dir, |a| a);
    let mut e = entry(
        "n1",
        "Unknown end",
        Target::Usb,
        JobEnd::Done,
        "2026-11-01T10:00:00Z",
    );
    e.end = None;
    log(&dir, &e);
    to_jobs(&mut h);
    pick(&mut h, "Unknown end");
    assert!(!rate_offered(&h));
    assert!(row_card_says(&mut h, "Unknown end", "State: Failed"));
    assert!(row_card_says(&mut h, "Unknown end", jb::NO_END));
    assert!(!row_card_says(&mut h, "Unknown end", jb::NOT_RATED));
}

#[test]
fn test_jobs_have_no_rate() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = plain_window(&dir, |a| a);
    s.lock().unwrap().prefs.developer = true;
    let mut fake = entry(
        "t1",
        "Pretend cut",
        Target::Test,
        JobEnd::Done,
        "2026-11-01T10:00:00Z",
    );
    fake.machine = Some("Workbench test".into());
    log(&dir, &fake);
    log(
        &dir,
        &entry(
            "u1",
            "Real cut",
            Target::Usb,
            JobEnd::Done,
            "2026-11-02T10:00:00Z",
        ),
    );
    to_jobs(&mut h);
    // Shown with the developer switch on; only the real cut has Rate,
    // and the other says why not.
    pick(&mut h, "Real cut");
    assert!(rate_offered(&h));
    pick(&mut h, "Pretend cut");
    assert!(!rate_offered(&h));
    assert!(row_card_says(&mut h, "Pretend cut", cutlog::TEST_NOT_RATED));
    // With the switch off, finished test jobs leave the list.
    s.lock().unwrap().prefs.developer = false;
    h.run_plan();
    assert!(rows(&h, "Pretend cut").is_empty());
    assert_eq!(rows(&h, "Real cut").len(), 1);
}

/// A cut on a plotter that only drew with the pen offers no Rate, and its
/// card says why. A force ladder offers Rate (its grid rates it), and
/// once rated it reads "Rated".
#[test]
fn a_pen_job_says_why_it_is_not_rated_and_a_ladder_is_rated() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = plain_window(&dir, |a| a);
    let mut pen = entry(
        "p1",
        "Pen drawing",
        Target::Usb,
        JobEnd::Done,
        "2026-11-01T10:00:00Z",
    );
    pen.steps[0].tool = flatcraft_core::document::Tool::Pen;
    log(&dir, &pen);
    let mut ladder = entry(
        "l1",
        "Force ladder",
        Target::Usb,
        JobEnd::Done,
        "2026-11-02T10:00:00Z",
    );
    ladder.steps[0].ladder = Some(flatcraft_core::test_pattern::Ladder {
        start_force: 8,
        step: 2,
        count: 3,
    });
    log(&dir, &ladder);
    to_jobs(&mut h);
    pick(&mut h, "Force ladder");
    assert!(rate_offered(&h));
    pick(&mut h, "Pen drawing");
    assert!(!rate_offered(&h));
    assert!(row_card_says(&mut h, "Pen drawing", cutlog::PEN_NOT_RATED));
    s.lock()
        .unwrap()
        .record_ladder(
            "l1",
            0,
            &[(10, Some(flatcraft_materials::record::CutResult::Worked))],
            "",
        )
        .unwrap();
    h.run_plan();
    pick(&mut h, "Force ladder");
    assert!(!rate_offered(&h));
    assert!(row_card_says(&mut h, "Force ladder", "Rating: Rated"));
}

/// Stop in a row asks first; Escape keeps the job going.
#[test]
fn stop_in_a_row_asks_first() {
    let mut w = common::held::held_window();
    let id = w.running_job();
    to_jobs(&mut w.h);
    let stop = panel::action_name(panel::STOP, "Square");
    press_bar(&mut w.h, &stop);
    w.h.get_by_label(&mp::stop_title("Square"));
    w.h.key_press(egui::Key::Escape);
    w.h.run_plan();
    assert!(app(&w.h).ui.machines.stop.is_none());
    assert_eq!(app(&w.h).ui.workspace, Workspace::Jobs);
    assert!(common::held::job(&w.s, id).state.is_active());
    // Asked again, a click stops it.
    press_bar(&mut w.h, &stop);
    press_bar(&mut w.h, mp::STOP_CONFIRM);
    let s = w.s.clone();
    step_until(&mut w.h, "the job stops", |_| {
        common::held::job(&s, id).state == JobState::Stopped
    });
}

#[test]
fn a_row_acts_only_on_the_state_it_showed() {
    let (mut w, running, next) = running_and_queued();
    let s = w.s.clone();
    let now = |id| common::held::job(&s, id);
    // The row showed the job queued.
    let seen = now(next);
    assert_eq!(seen.state, JobState::Queued);
    // Meanwhile it moved on: the job before it stopped, and it started.
    runner(&s).stop(running);
    step_until(&mut w.h, "the next job waits at its check", |_| {
        matches!(now(next).state, JobState::Waiting(_))
    });
    runner(&s).start(next, Origin::User, false).unwrap();
    step_until(&mut w.h, "the next job runs", |_| {
        matches!(now(next).state, JobState::Running { .. })
    });
    // The row's Cancel lands now: it does nothing, it does not ask to
    // stop a job that runs.
    app_mut(&mut w.h).act_on_job(mp::JobAsk::new(mp::JobVerb::Cancel, &seen));
    assert!(app(&w.h).ui.machines.stop.is_none());
    assert!(matches!(now(next).state, JobState::Running { .. }));
    // Stop of a job that ended meanwhile asks nothing either.
    let shown = now(next);
    runner(&s).stop(next);
    step_until(&mut w.h, "it stops", |_| !now(next).state.is_active());
    app_mut(&mut w.h).act_on_job(mp::JobAsk::new(mp::JobVerb::Stop, &shown));
    assert!(app(&w.h).ui.machines.stop.is_none());
}

/// Resume in a row opens the job's check under its step; after the quiet
/// moment its start button lets the job go on.
#[test]
fn resume_in_a_row_shows_the_start_check() {
    let mut w = common::held::held_window();
    let id = w.running_job();
    let s = w.s.clone();
    let now = move || common::held::job(&s, id).state;
    to_jobs(&mut w.h);
    press_bar(&mut w.h, &panel::action_name(panel::PAUSE, "Square"));
    step_until(&mut w.h, "the job pauses", |_| {
        matches!(now(), JobState::Paused { .. })
    });
    w.h.run_plan();
    press_bar(&mut w.h, &panel::action_name(panel::RESUME, "Square"));
    let card = app(&w.h).ui.start_check.card(id).expect("the check's card");
    assert_eq!(card.check.reason, CheckReason::Resume);
    let start = start_check::start_label(&card.check);
    past_quiet(&mut w.h, &w.clock);
    w.h.get_by_role_and_label(Role::Button, &start)
        .scroll_to_me();
    w.h.run_plan();
    press_bar(&mut w.h, &start);
    step_until(&mut w.h, "the job runs again", |_| {
        matches!(now(), JobState::Running { .. })
    });
    assert!(app(&w.h).ui.start_check.card(id).is_none());
}

/// In the smallest window the buttons of a row stay whole.
#[test]
fn a_narrow_window_keeps_the_row_buttons_whole() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    common::import_square(&s);
    let machine = test_machine(&s);
    let mut h = common::harness_sized(&dir, s.clone(), [900.0, 600.0], 4, |a| a);
    let id = send(&s, &machine);
    step_until(&mut h, "the start check card", |h| {
        app(h).ui.start_check.card(id).is_some()
    });
    app_mut(&mut h).ui.toasts.clear();
    app_mut(&mut h)
        .ui
        .prepare
        .panels
        .set_collapsed(flatcraft::ui::rails::SidePanel::Jobs, false);
    to_jobs(&mut h);
    let window = h.ctx.content_rect();
    for verb in [panel::PAUSE, panel::STOP, panel::CANCEL] {
        let r = h
            .get_by_role_and_label(Role::Button, &panel::action_name(verb, UNSAVED_TAB))
            .rect();
        assert!(window.contains_rect(r), "{verb}: {r:?} in {window:?}");
    }
    runner(&s).cancel(id);
}

/// Holds a test machine step and reports one more point of progress for
/// each count of the shared number, until it is stopped.
struct Ticking(Arc<std::sync::atomic::AtomicU64>);

struct TickingTransport(Arc<std::sync::atomic::AtomicU64>);

impl flatcraft_device::Transport for TickingTransport {
    fn send_job(
        &mut self,
        _job: &flatcraft_device::gpgl::CheckedJob,
        _name: &str,
        _log: &mut flatcraft_device::bytelog::ByteLog,
        ctl: &mut dyn flatcraft_device::RunControl,
    ) -> Result<flatcraft_device::SendReport, flatcraft_device::TransportError> {
        let mut told = None;
        loop {
            let ticks = self.0.load(std::sync::atomic::Ordering::SeqCst);
            if told != Some(ticks) {
                told = Some(ticks);
                ctl.progress((42.5 + ticks as f64) / 100.0);
            }
            if ctl.checkpoint() == flatcraft_device::Checkpoint::Stop {
                return Err(flatcraft_device::TransportError::Stopped);
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
}

impl flatcraft_engine::jobs::TransportFactory for Ticking {
    fn open(
        &self,
        _machine: &flatcraft_engine::machines::Machine,
        _profile: &flatcraft_device::PlotterProfile,
        _folder: Option<flatcraft_engine::jobs::runner::OutputFolder>,
        _estimate_s: f64,
    ) -> Result<Box<dyn flatcraft_device::Transport + Send>, flatcraft_device::TransportError> {
        Ok(Box::new(TickingTransport(self.0.clone())))
    }
}

#[test]
fn progress_ticks_do_not_rebuild_the_rows() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    common::import_square(&s);
    let machine = test_machine(&s);
    let ticks = Arc::new(std::sync::atomic::AtomicU64::new(0));
    s.lock()
        .unwrap()
        .use_transports(Box::new(Ticking(ticks.clone())));
    let mut h = harness_with(&dir, s.clone(), |a| a);
    h.run_plan();
    let id = send(&s, &machine);
    runner(&s).start(id, Origin::User, false).unwrap();
    let at = |want: f64| {
        matches!(runner(&s).get(id).unwrap().state,
            JobState::Running { progress, .. } if progress > want)
    };
    step_until(&mut h, "the job runs", |_| at(0.42));
    to_jobs(&mut h);
    let builds = app(&h).ui.jobs.builds();
    assert!(h.query_all_by_label("42%").next().is_some());
    for n in 1..=5u64 {
        ticks.store(n, std::sync::atomic::Ordering::SeqCst);
        step_until(&mut h, "the tick lands", |_| at((42 + n) as f64 / 100.0));
        h.run_plan();
        let want = format!("{}%", 42 + n);
        assert!(h.query_all_by_label(&want).next().is_some(), "{want}");
    }
    assert_eq!(
        app(&h).ui.jobs.builds(),
        builds,
        "progress alone builds nothing"
    );
    // A change of state does build them again.
    runner(&s).stop(id);
    step_until(&mut h, "it stops", |_| {
        !runner(&s).get(id).unwrap().state.is_active()
    });
    h.run_plan();
    assert!(app(&h).ui.jobs.builds() > builds);
}

/// A held back "How did it go?" opens in Jobs, but never over another
/// dialog.
#[test]
fn a_held_back_question_waits_for_manage_or_stop_in_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = plain_window(&dir, |a| a);
    let e = entry(
        "q1",
        "Held back cut",
        Target::Usb,
        JobEnd::Done,
        "2026-11-01T10:00:00Z",
    );
    log(&dir, &e);
    let q = outcome::RatingDialog::about(&e, &s.lock().unwrap()).unwrap();
    to_jobs(&mut h);
    // The Remove question of Machines.
    app_mut(&mut h).ui.manage.remove = Some(flatcraft::ui::manage_machines::RemoveAsk {
        machine: flatcraft_engine::machines::MachineId("m-elsewhere".into()),
        name: "Elsewhere".into(),
        jobs: vec![flatcraft_engine::jobs::JobId(1)],
        mark: None,
    });
    h.run_plan();
    app_mut(&mut h).ui.outcome_next.push_back(q.clone());
    h.run_plan();
    assert!(app(&h).ui.outcome.is_none(), "not over the Remove question");
    app_mut(&mut h).ui.manage.remove = None;
    h.run_plan();
    assert!(
        app(&h).ui.outcome.is_some(),
        "once the Remove question closed"
    );
    app_mut(&mut h).ui.outcome = None;
    // The same with Stop's question.
    app_mut(&mut h).ui.machines.stop = Some(mp::StopAsk {
        job: JobId(999),
        name: "Elsewhere".into(),
        plotter: false,
    });
    app_mut(&mut h).ui.outcome_next.push_back(q);
    h.run_plan();
    assert!(app(&h).ui.outcome.is_none(), "not over the Stop question");
    app_mut(&mut h).ui.machines.stop = None;
    h.run_plan();
    assert!(
        app(&h).ui.outcome.is_some(),
        "once the Stop question closed"
    );
    h.get_by_label(outcome::THROUGH_Q);
    assert_eq!(app(&h).ui.workspace, Workspace::Jobs);
}

#[test]
fn a_job_cancelled_on_the_plotter_says_so_and_cannot_be_rated() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = plain_window(&dir, |a| a);
    let e = entry(
        "c1",
        "Cancelled star",
        Target::Usb,
        JobEnd::CancelledAtPlotter,
        "2026-11-03T10:00:00Z",
    );
    log(&dir, &e);
    assert!(!outcome::can_rate(&e));
    to_jobs(&mut h);
    pick(&mut h, "Cancelled star");
    assert_eq!(jb::CANCELLED_AT_PLOTTER, "Cancelled on the plotter");
    assert!(
        h.query_all_by_label(jb::CANCELLED_AT_PLOTTER)
            .next()
            .is_some()
    );
    assert!(!rate_offered(&h));
    assert!(row_card_says(
        &mut h,
        "Cancelled star",
        cutlog::CANCELLED_NOT_RATED
    ));
}

/// The card of the row `name` of a job cancelled on the plotter.
fn cancelled_card_of(h: &mut AppHarness, name: &str) -> String {
    to_jobs(h);
    row(h, name).hover();
    h.run_plan();
    h.run_plan();
    h.query_all_by_label_contains("cancelled this job")
        .map(|n| {
            let a = n.accesskit_node();
            a.value().or(a.label()).unwrap_or_default().to_string()
        })
        .next()
        .expect("the row's card")
}

/// The card for a cut log entry with `later` steps after the cancelled
/// one, which were not sent.
fn cancelled_card_shown(later: usize) -> String {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = plain_window(&dir, |a| a);
    let mut e = entry(
        "c1",
        "Cancelled star",
        Target::Usb,
        JobEnd::CancelledAtPlotter,
        "2026-11-03T10:00:00Z",
    );
    e.steps[0].state = StepState::Stopped;
    for n in 0..later {
        let mut s = e.steps[0].clone();
        s.name = format!("Step {}", n + 2);
        s.state = StepState::Pending;
        e.steps.push(s);
    }
    log(&dir, &e);
    cancelled_card_of(&mut h, "Cancelled star")
}

/// A job of one step has no later step to talk about; a job of several
/// says how many of its steps were not sent.
#[test]
fn the_cancelled_card_names_later_steps_only_when_there_were_some() {
    assert_eq!(
        jb::cancelled_card(0),
        "Someone cancelled this job on the plotter's touchscreen while it ran. It did not finish, so it cannot be rated."
    );
    assert_eq!(
        jb::cancelled_card(1),
        "Someone cancelled this job on the plotter's touchscreen while it ran. The next step was not sent. It did not finish, so it cannot be rated."
    );
    assert_eq!(jb::not_sent_line(1), "The next step was not sent.");
    assert_eq!(jb::not_sent_line(2), "The 2 steps after it were not sent.");
    let one = cancelled_card_shown(0);
    assert!(one.contains(&jb::cancelled_card(0)), "{one}");
    assert!(!one.contains("not sent"), "{one}");
    let two = cancelled_card_shown(1);
    assert!(two.contains(&jb::cancelled_card(1)), "{two}");
}

/// Cancels the first job as if on the plotter's touchscreen; every later
/// job gets the real transports.
#[derive(Default)]
struct CancelFirst(std::sync::atomic::AtomicBool);

struct CancelledTransport;

impl flatcraft_device::Transport for CancelledTransport {
    fn send_job(
        &mut self,
        _job: &flatcraft_device::gpgl::CheckedJob,
        _name: &str,
        _log: &mut flatcraft_device::bytelog::ByteLog,
        _ctl: &mut dyn flatcraft_device::RunControl,
    ) -> Result<flatcraft_device::SendReport, flatcraft_device::TransportError> {
        Err(flatcraft_device::TransportError::CancelledAtPlotter)
    }
}

impl flatcraft_engine::jobs::TransportFactory for CancelFirst {
    fn open(
        &self,
        machine: &flatcraft_engine::machines::Machine,
        profile: &flatcraft_device::PlotterProfile,
        folder: Option<flatcraft_engine::jobs::runner::OutputFolder>,
        estimate_s: f64,
    ) -> Result<Box<dyn flatcraft_device::Transport + Send>, flatcraft_device::TransportError> {
        if !self.0.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return Ok(Box::new(CancelledTransport));
        }
        flatcraft_engine::jobs::runner::DeviceTransports.open(machine, profile, folder, estimate_s)
    }
}

/// A job of this run cancelled on the plotter in its first of two steps,
/// whose cut log entry could not be written: its row comes from the
/// runner, and its card says the next step was not sent.
#[test]
fn a_live_job_cancelled_on_the_plotter_names_the_step_not_sent() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    common::import_square(&s);
    let machine = test_machine(&s);
    {
        let mut g = s.lock().unwrap();
        let step = g.execute("steps.add", json!({}), Origin::User).unwrap()["id"]
            .as_u64()
            .unwrap();
        common::square_in_step(&mut g, u32::try_from(step).unwrap());
    }
    // The cut log cannot be written: a folder stands in its place.
    std::fs::create_dir(cutlog::path(dir.path())).unwrap();
    s.lock()
        .unwrap()
        .use_transports(Box::new(CancelFirst::default()));
    let mut h = harness_with(&dir, s.clone(), |a| a);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    h.run_plan();
    let id = send(&s, &machine);
    runner(&s).start(id, Origin::User, false).unwrap();
    step_until(&mut h, "the job is cancelled on the plotter", |_| {
        runner(&s).get(id).unwrap().state == JobState::CancelledAtPlotter
    });
    let j = runner(&s).get(id).unwrap();
    assert_eq!(j.cut_log_entry, None, "the runner's own row shows");
    assert_eq!(
        j.steps.iter().map(|(_, st)| *st).collect::<Vec<_>>(),
        [StepState::Stopped, StepState::Pending]
    );
    let card = cancelled_card_of(&mut h, UNSAVED_TAB);
    assert!(card.contains(&jb::cancelled_card(1)), "{card}");
}

#[test]
fn clear_hides_finished_jobs_of_this_session_only() {
    let (mut w, running, queued) = running_and_queued();
    // History from before this session.
    log(
        &w.dir,
        &entry(
            "old1",
            "Old birthday card",
            Target::Usb,
            JobEnd::Done,
            "2026-11-01T10:00:00Z",
        ),
    );
    // A job of this session that ended: File Output, logged.
    run(
        &w.s,
        "job.set_plotter",
        json!({ "id": "silhouette-cameo-2" }),
    );
    file_job(&w.s, &mut w.h);
    let h = &mut w.h;
    assert_eq!(rows(h, "Square").len(), 3, "running, in line and ended");
    assert_eq!(rows(h, "Old birthday card").len(), 1);
    let count = app(h).ui.jobs.count();
    let prefs = w.s.lock().unwrap().prefs.clone();
    let log_bytes = std::fs::read(cutlog::path(w.dir.path())).unwrap();
    let jobs = runner(&w.s).jobs().len();
    press_bar(h, jb::CLEAR);
    assert_eq!(
        rows(h, "Square").len(),
        2,
        "the running job and the one in line stay"
    );
    assert_eq!(common::held::job(&w.s, queued).state, JobState::Queued);
    assert!(common::held::job(&w.s, running).state.is_active());
    assert_eq!(rows(h, "Old birthday card").len(), 1, "older rows stay");
    assert_eq!(app(h).ui.jobs.count(), count - 1);
    // Nothing is deleted.
    assert_eq!(w.s.lock().unwrap().prefs, prefs);
    assert_eq!(
        std::fs::read(cutlog::path(w.dir.path())).unwrap(),
        log_bytes
    );
    assert_eq!(runner(&w.s).jobs().len(), jobs);
    press_bar(h, jb::UNDO_CLEAR);
    assert_eq!(rows(h, "Square").len(), 3);
    assert_eq!(app(h).ui.jobs.count(), count);
    for text in [jb::CLEAR_CARD, jb::UNDO_CLEAR_CARD, jb::NOTHING_TO_CLEAR] {
        assert!(!text.contains('\u{2014}'));
    }
}

/// Clear and Undo clear never change what a row offers: a job of this
/// session cancelled on the plotter comes back without "Rate...", a done
/// blade cut beside it with one.
#[test]
fn undo_clear_brings_a_cancelled_job_back_without_rate() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    common::import_square(&s);
    s.lock()
        .unwrap()
        .use_transports(Box::new(CancelFirst::default()));
    let m = s.lock().unwrap().machines.list[0].id.0.clone();
    let mut h = harness_with(&dir, s.clone(), |a| a);
    h.run_plan();
    // A send to File Output runs at once; this one says it was cancelled.
    let s2 = s.clone();
    std::thread::spawn(move || {
        flatcraft_engine::unlocked::execute(
            &s2,
            "job.send",
            json!({ "machine_id": m }),
            Origin::User,
        )
    })
    .join()
    .unwrap()
    .unwrap_err();
    let cancelled = runner(&s).jobs().last().unwrap().id;
    step_until(&mut h, "the job is cancelled on the plotter", |_| {
        let j = runner(&s).get(cancelled).unwrap();
        j.state == JobState::CancelledAtPlotter && j.cut_log_entry.is_some()
    });
    let done = file_job(&s, &mut h);
    to_jobs(&mut h);
    let entry_of = |id| RowKey::Entry(runner(&s).get(id).unwrap().cut_log_entry.unwrap());
    let (cancelled, done) = (entry_of(cancelled), entry_of(done));
    let check = |h: &mut AppHarness| {
        assert_eq!(app(h).ui.jobs.count(), 2);
        for (key, offers) in [(&cancelled, false), (&done, true)] {
            app_mut(h).ui.jobs.picked = Some(Pick::new(key.clone(), None));
            h.run_plan();
            assert_eq!(rate_offered(h), offers, "{key:?}");
        }
        assert!(
            h.query_all_by_label(jb::CANCELLED_AT_PLOTTER)
                .next()
                .is_some()
        );
    };
    check(&mut h);
    press_bar(&mut h, jb::CLEAR);
    assert_eq!(app(&h).ui.jobs.count(), 0);
    assert!(!rate_offered(&h));
    press_bar(&mut h, jb::UNDO_CLEAR);
    check(&mut h);
}

#[test]
fn clear_is_dimmed_with_nothing_finished_in_this_session() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = plain_window(&dir, |a| a);
    // Only history from before this session.
    log(
        &dir,
        &entry(
            "old1",
            "Old birthday card",
            Target::Usb,
            JobEnd::Done,
            "2026-11-01T10:00:00Z",
        ),
    );
    to_jobs(&mut h);
    row(&h, "Old birthday card");
    assert!(bar_dimmed(&h, jb::CLEAR));
    assert!(card_says(&mut h, jb::CLEAR, jb::NOTHING_TO_CLEAR));
}

/// With a cleared job and a new finished one, the bar offers both, and
/// the second Clear replaces what Undo clear brings back.
#[test]
fn the_bar_offers_clear_again_for_a_new_finished_job() {
    let (_dir, s, mut h) = one_done_job();
    press_bar(&mut h, jb::CLEAR);
    assert_eq!(app(&h).ui.jobs.count(), 0);
    assert!(bar_dimmed(&h, jb::CLEAR));
    file_job(&s, &mut h);
    assert_eq!(app(&h).ui.jobs.count(), 1);
    assert!(!bar_dimmed(&h, jb::CLEAR) && !bar_dimmed(&h, jb::UNDO_CLEAR));
    press_bar(&mut h, jb::CLEAR);
    assert_eq!(app(&h).ui.jobs.count(), 0);
    press_bar(&mut h, jb::UNDO_CLEAR);
    assert_eq!(app(&h).ui.jobs.count(), 1);
    assert!(bar_dimmed(&h, jb::UNDO_CLEAR));
}

/// Test machine jobs the list does not show (Developer off) are not
/// cleared behind the person's back.
#[test]
fn clear_leaves_hidden_test_jobs_alone() {
    let mut w = common::held::held_window();
    let id = w.running_job();
    runner(&w.s).stop(id);
    let s = w.s.clone();
    step_until(&mut w.h, "the test job ends", |_| {
        !common::held::job(&s, id).state.is_active()
    });
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
    file_job(&s, &mut w.h);
    s.lock().unwrap().prefs.developer = false;
    to_jobs(&mut w.h);
    assert_eq!(app(&w.h).ui.jobs.count(), 1, "the test job is hidden");
    press_bar(&mut w.h, jb::CLEAR);
    assert_eq!(app(&w.h).ui.jobs.count(), 0);
    // With Developer on, the test job is still listed.
    s.lock().unwrap().prefs.developer = true;
    w.h.run_plan();
    assert_eq!(app(&w.h).ui.jobs.count(), 1);
}

/// `n` logged USB cuts named "Old job <i>", one a minute, the newest
/// first in `0..n`.
fn log_old_jobs(dir: &tempfile::TempDir, n: usize) {
    for i in 0..n {
        let date = format!("2026-11-01T10:{:02}:00Z", 59 - i);
        let name = format!("Old job {i}");
        log(
            dir,
            &entry(&format!("old{i}"), &name, Target::Usb, JobEnd::Done, &date),
        );
    }
}

/// The preference that kept the old jobs list short keeps Recent short,
/// and the Machines panel's footer counts what is left.
#[test]
fn the_list_shows_only_the_last_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = plain_window(&dir, |a| a);
    assert_eq!(s.lock().unwrap().prefs.jobs_list, JobsListLimit::Last(7));
    log_old_jobs(&dir, 9);
    to_jobs(&mut h);
    assert_eq!(app(&h).ui.jobs.count(), 7);
    let listed: Vec<&str> = app(&h)
        .ui
        .jobs
        .rows
        .iter()
        .map(|r| r.name.as_str())
        .collect();
    assert_eq!(listed.first(), Some(&"Old job 0"), "the newest first");
    assert_eq!(listed.last(), Some(&"Old job 6"));
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    app_mut(&mut h).set_machines_open(true);
    h.run_plan();
    h.get_by_role_and_label(Role::Button, &mp::show_in_jobs(7));
}

#[test]
fn the_list_shows_the_jobs_of_the_last_days() {
    let dir = tempfile::tempdir().unwrap();
    let now = "2026-12-18T12:00:00Z".parse::<jiff::Timestamp>().unwrap();
    let wall = std::time::SystemTime::try_from(now).unwrap();
    let (s, mut h) = plain_window(&dir, move |a| a.with_wall_clock(move || wall));
    s.lock().unwrap().prefs.jobs_list = JobsListLimit::Days(2);
    for (days, name) in [
        (1, "One day old"),
        (3, "Three days old"),
        (5, "Five days old"),
    ] {
        let date = now
            .checked_sub(jiff::SignedDuration::from_hours(24 * days))
            .unwrap()
            .to_string();
        log(&dir, &entry(name, name, Target::Usb, JobEnd::Done, &date));
    }
    to_jobs(&mut h);
    assert_eq!(app(&h).ui.jobs.count(), 1);
    row(&h, "One day old");
}

#[test]
fn running_jobs_always_show() {
    let mut w = common::held::held_window();
    w.running_job();
    w.s.lock().unwrap().prefs.jobs_list = JobsListLimit::Last(1);
    log_old_jobs(&w.dir, 3);
    to_jobs(&mut w.h);
    assert_eq!(app(&w.h).ui.jobs.count(), 2, "the running job and one more");
    row(&w.h, "Square");
    row(&w.h, "Old job 0");
}

#[test]
fn a_removed_job_of_this_session_leaves_the_list() {
    let (_dir, s, mut h) = one_done_job();
    assert_eq!(app(&h).ui.jobs.count(), 1);
    let entry = runner_jobs(&s)[0].cut_log_entry.clone().unwrap();
    s.lock().unwrap().remove_cut_entries(&[entry]).unwrap();
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.count(), 0, "no row for the removed job");
}

#[test]
fn clear_does_not_fill_the_list_from_older_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    common::import_square(&s);
    s.lock().unwrap().prefs.jobs_list = JobsListLimit::Last(2);
    log_old_jobs(&dir, 2);
    let mut h = harness_with(&dir, s.clone(), |a| a);
    h.run_plan();
    file_job(&s, &mut h);
    file_job(&s, &mut h);
    to_jobs(&mut h);
    assert_eq!(app(&h).ui.jobs.count(), 2);
    assert!(rows(&h, "Old job 0").is_empty());
    press_bar(&mut h, jb::CLEAR);
    assert_eq!(app(&h).ui.jobs.count(), 0, "no history rows");
}

/// The card of a finished row has the date it ended.
#[test]
fn an_ended_rows_card_has_the_date() {
    let dir = tempfile::tempdir().unwrap();
    let date = "2026-11-28T16:30:00Z";
    let file = Target::File { files: vec![] };
    log(
        &dir,
        &entry("h1", "Old birthday card", file, JobEnd::Done, date),
    );
    let (_s, mut h) = plain_window(&dir, |a| a);
    to_jobs(&mut h);
    let full = flatcraft::ui::journal::sent_text(date, &jiff::tz::TimeZone::system());
    assert!(row_card_says(
        &mut h,
        "Old birthday card",
        &format!("Ended: {full}")
    ));
}

/// The Jobs bar sends the person to "Pick a folder" under the step, so a
/// folder wait holds the panel open as a start check does: also in a
/// narrow window and when the person folded it.
#[test]
fn a_folder_wait_holds_the_jobs_panel_open() {
    use flatcraft::ui::rails::SidePanel;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    common::import_square(&s);
    let spare = common::held::add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    let mut h = common::harness_sized(&dir, s.clone(), [1000.0, 760.0], 8, |a| a);
    app_mut(&mut h)
        .ui
        .prepare
        .panels
        .set_collapsed(SidePanel::Jobs, true);
    to_jobs(&mut h);
    assert!(app(&h).ui.prepare.panels.collapsed(SidePanel::Jobs));
    // An agent's send: the person's own would open the picker at once.
    let m = spare.0.clone();
    let s2 = s.clone();
    std::thread::spawn(move || {
        flatcraft_engine::unlocked::execute(
            &s2,
            "job.send",
            json!({ "machine_id": m }),
            Origin::Agent,
        )
    })
    .join()
    .unwrap()
    .unwrap();
    h.run_plan();
    let j = runner_jobs(&s)[0].clone();
    assert!(
        matches!(&j.state, JobState::Waiting(c) if c.reason == CheckReason::Folder),
        "{:?}",
        j.state
    );
    assert!(app(&h).ui.start_check.cards.is_empty(), "no start check");
    assert!(!app(&h).ui.prepare.panels.collapsed(SidePanel::Jobs));
    app_mut(&mut h).ui.toasts.clear();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, toasts::PICK_FOLDER);
    // Once nothing waits, the person's choice holds again.
    runner(&s).cancel(j.id);
    step_until(&mut h, "the panel folds again", |h| {
        app(h).ui.prepare.panels.collapsed(SidePanel::Jobs)
    });
}

/// The card of a job row and of its step says where a job is paused: on
/// the plotter's touchscreen the word "Paused" alone does not help.
#[test]
fn the_card_of_a_job_paused_on_the_plotter_says_why() {
    use flatcraft_engine::jobs::JobPhase;
    let tz = jiff::tz::TimeZone::UTC;
    let cards = |phase| {
        let mut v = view(
            1,
            JobState::Running {
                step: 0,
                progress: 1.0,
                left_s: 60.0,
                phase,
            },
        );
        v.usb = true;
        let row = rows_of(vec![v]).remove(0);
        [
            panel::job_card(&row, &tz),
            panel::step_card(&row, &row.steps[0]),
        ]
    };
    for c in cards(JobPhase::PausedOnPlotter) {
        assert!(
            c.contains(&format!("State: Paused\n{}", mp::PAUSED_ON_PLOTTER)),
            "{c}"
        );
    }
    for c in cards(JobPhase::Cutting) {
        assert!(!c.contains(mp::PAUSED_ON_PLOTTER), "{c}");
    }
}

/// "Pick a folder" stands under the step of a job that waits for one,
/// with its card, also once the message that offered it is closed.
#[test]
fn a_folder_wait_has_its_button_under_the_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    common::import_square(&s);
    let spare = common::held::add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    let out = dir.path().join("picked");
    std::fs::create_dir_all(&out).unwrap();
    let picker = common::FakePicker::answering([out.clone()]);
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(picker));
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    h.run_plan();
    let m = spare.0.clone();
    let s2 = s.clone();
    std::thread::spawn(move || {
        flatcraft_engine::unlocked::execute(
            &s2,
            "job.send",
            json!({ "machine_id": m }),
            Origin::Agent,
        )
    })
    .join()
    .unwrap()
    .unwrap();
    to_jobs(&mut h);
    app_mut(&mut h).ui.toasts.clear();
    h.run_plan();
    let button = h.get_by_role_and_label(Role::Button, toasts::PICK_FOLDER);
    assert!(button.rect().top() >= top_of(&h, "Step 1"));
    // The state word reads the same: hover the button.
    button.hover();
    h.run_plan();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(&flatcraft::ui::groups::full(toasts::PICK_FOLDER_CARD))
            .next()
            .is_some()
    );
    press_bar(&mut h, toasts::PICK_FOLDER);
    step_until(&mut h, "the job is written", |_| {
        runner_jobs(&s)[0].state == JobState::Done
    });
    assert!(runner_jobs(&s)[0].files[0].starts_with(&out));
}

/// While a job waits for the person the Jobs panel stays open, so its fold
/// button is dimmed, says why, and stores nothing: the panel never folds
/// by itself once the wait ends.
#[test]
fn the_fold_button_is_dimmed_while_a_job_waits() {
    use flatcraft::ui::rails::{SidePanel, collapse_name};
    use flatcraft_engine::prefs::PanelUser;
    let (_d, s, mut h, _clock, _m) = waiting_window();
    let name = collapse_name(SidePanel::Jobs);
    let user = |h: &AppHarness| app(h).ui.prepare.panels.user(SidePanel::Jobs);
    assert_eq!(user(&h), PanelUser::None);
    let b = h.get_by_role_and_label(Role::Button, &name);
    assert!(b.accesskit_node().is_disabled(), "dimmed");
    let at = b.rect().center();
    assert!(card_says(&mut h, &name, panel::FOLD_WAITS));
    common::click_at(&mut h, at);
    h.run_plan();
    assert_eq!(user(&h), PanelUser::None, "nothing is stored");
    assert_eq!(s.lock().unwrap().prefs.panel_jobs, PanelUser::None);
    // Once nothing waits it folds the panel again.
    let id = runner_jobs(&s)[0].id;
    runner(&s).cancel(id);
    step_until(&mut h, "nothing waits", |h| {
        !app(h).ui.prepare.panels.jobs_wait
    });
    h.run_plan();
    assert!(!app(&h).ui.prepare.panels.collapsed(SidePanel::Jobs));
    h.get_by_role_and_label(Role::Button, &name).click();
    h.run_plan();
    assert!(app(&h).ui.prepare.panels.collapsed(SidePanel::Jobs));
}

// ---------------------------------------------------------------- the stored jobs of Recent

use std::sync::Condvar;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use flatcraft::ui::jobs::kept::Files;
use flatcraft::ui::jobs::tree::{self, CanRun};
use flatcraft_engine::jobs::again;
use flatcraft_engine::jobs::stored::{self, StoredJob, Unusable};

/// How long these tests wait for an answer that comes.
const PATIENCE: Duration = Duration::from_secs(60);

/// Steps frames until `done` holds.
fn step_patiently(h: &mut AppHarness, what: &str, done: impl Fn(&AppHarness) -> bool) {
    let start = std::time::Instant::now();
    while !done(h) {
        assert!(start.elapsed() < PATIENCE, "{what}");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Shows Jobs without waiting for the disk.
fn show_jobs_now(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Jobs;
    h.step();
    h.step();
}

fn job_row<'a>(h: &'a AppHarness, name: &str) -> &'a tree::JobRow {
    let rows = &app(h).ui.jobs.rows;
    let row = rows.iter().find(|r| r.name == name);
    row.unwrap_or_else(|| panic!("no row {name}"))
}

fn no(why: Unusable) -> CanRun {
    CanRun::No(again::whats_wrong(why).into())
}

/// Everything drawn in the preview, with where: the lines, the fills, the
/// texts and the mat.
fn drawn_in_preview(h: &AppHarness) -> Vec<(String, Vec<egui::Pos2>)> {
    let area = app(h).ui.jobs.preview.rect.expect("the preview shows");
    common::painted_in(h, area)
        .into_iter()
        .map(|s| match s {
            egui::Shape::Path(p) => (format!("path {:?} {:?}", p.fill, p.stroke), p.points),
            egui::Shape::LineSegment { points, stroke } => {
                (format!("line {stroke:?}"), points.to_vec())
            }
            egui::Shape::Rect(r) => (format!("rect {:?}", r.fill), vec![r.rect.min, r.rect.max]),
            egui::Shape::Mesh(m) => (
                format!("mesh {:?}", m.vertices.first().map(|v| v.color)),
                m.vertices.iter().map(|v| v.pos).collect(),
            ),
            egui::Shape::Text(t) => (format!("text {}", t.galley.text()), vec![t.pos]),
            other => (format!("{other:?}"), Vec::new()),
        })
        .collect()
}

/// A done job of a file "Fox" with a red 40 x 30 mm rectangle, in the
/// window that sent it.
fn fox_window(
    setup: impl FnOnce(flatcraft::ui::FlatCraftApp) -> flatcraft::ui::FlatCraftApp,
) -> (tempfile::TempDir, SharedSession, AppHarness) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(
        &s,
        "object.import_svg",
        json!({ "svg": RECT_SVG, "name": "rect" }),
    );
    run(
        &s,
        "steps.set",
        json!({ "id": 1, "material_colour": "#D62828" }),
    );
    run(
        &s,
        "project.save",
        json!({ "path": dir.path().join("Fox.flatcraft") }),
    );
    let mut h = harness_with(&dir, s.clone(), setup);
    file_job(&s, &mut h);
    (dir, s, h)
}

/// The config dir of [`fox_window`], and what the preview drew while the
/// runner still held the job.
fn fox_sent() -> (tempfile::TempDir, Vec<(String, Vec<egui::Pos2>)>) {
    let (dir, _s, mut h) = fox_window(|a| a);
    to_jobs(&mut h);
    assert!(matches!(job_row(&h, "Fox").source, Source::Live(_)));
    let drawn = drawn_in_preview(&h);
    (dir, drawn)
}

/// The next start of FlatCraft on `dir`, on Home, reading the stored jobs
/// with `files`.
fn next_start(dir: &tempfile::TempDir, files: Files) -> AppHarness {
    next_start_with(dir, files, |a| a)
}

/// [`next_start`] at the moment the job "Fox" ended, and time stands
/// still: a slow computer does not make it a job of long ago.
fn next_start_as_fox_ended(dir: &tempfile::TempDir, files: Files) -> AppHarness {
    let log = cutlog::read(dir.path());
    let fox = log.entries.iter().find(|e| e.document == "Fox");
    let at: jiff::Timestamp = fox.expect("a line of Fox").date.parse().unwrap();
    let at = Duration::from_secs(at.as_second() as u64);
    next_start_with(dir, files, move |a| {
        a.with_wall_clock(move || std::time::UNIX_EPOCH + at)
    })
}

fn next_start_with(
    dir: &tempfile::TempDir,
    files: Files,
    setup: impl FnOnce(flatcraft::ui::FlatCraftApp) -> flatcraft::ui::FlatCraftApp,
) -> AppHarness {
    let s = session(dir);
    let h = harness_with(dir, s, |mut a| {
        a.ui.jobs.kept.files = files;
        setup(a)
    });
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    h
}

#[test]
fn after_a_restart_a_recent_job_shows_its_plan() {
    let (dir, before) = fox_sent();
    let red = egui::Color32::from_rgb(0xD6, 0x28, 0x28);
    let mut h = next_start(&dir, Files::default());
    to_jobs(&mut h);
    let fox = job_row(&h, "Fox");
    assert!(matches!(fox.source, Source::Stored(_)), "{:?}", fox.source);
    assert_eq!(fox.can_run, CanRun::Yes);
    // The plan, not the picture.
    assert!(
        h.query_by_role_and_label(Role::Image, preview::PICTURE_NAME)
            .is_none()
    );
    assert_eq!(fills_in(&h, red).len(), 1, "the fill in the sheet colour");
    h.get_by_label("File Output · Mat 12x12");
    h.get_by_label("40 mm");
    h.get_by_label("30 mm");
    // Each line, fill and text is where it was: the file has whole
    // micrometres.
    let after = drawn_in_preview(&h);
    let names = |d: &[(String, Vec<egui::Pos2>)]| -> Vec<(String, usize)> {
        d.iter().map(|(n, p)| (n.clone(), p.len())).collect()
    };
    assert_eq!(names(&after), names(&before));
    assert!(after.iter().any(|(n, _)| n.starts_with("path")));
    for ((name, a), (_, b)) in after.iter().zip(&before) {
        for (a, b) in a.iter().zip(b) {
            assert!(a.distance(*b) < 0.05, "{name}: {a:?}, before {b:?}");
        }
    }
    // Its step shows alone too, and the view was fitted for the plan.
    let view = app(&h).ui.jobs.preview.view;
    let step = h
        .query_all_by_role(Role::ListItem)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("Step 1"))
        })
        .expect("the picked job is open");
    step.click();
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.preview.view, view);
    assert_eq!(fills_in(&h, red).len(), 1);
}

/// A cut log of 0.3.0: no data on disk and none of the later fields.
#[test]
fn an_old_entry_shows_its_picture_and_says_what_is_missing() {
    const LINE_0_3_0: &str = r#"{"kind":"cut","id":"c-0003","date":"2026-12-19T10:00:00.250000000Z","document":"Bee","path":"/designs/Bee.flatcraft","plotter_id":"jinka-xl-pro-1351","plotter":"Jinka XL Pro 1351","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","mat_id":"roll","mat":"Roll","speed":5,"force":12,"passes":1,"strategy":"quality","keep_mode":"pieces","size":{"bytes":900,"toolpaths":2,"cut_mm":300.0,"travel_mm":80.0},"target":{"kind":"usb"},"machine_id":"m-fedcba9876543210","machine":"Jinka","end":{"state":"done"},"steps":[{"name":"Cut","tool":"blade","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","speed":5,"force":12,"passes":1,"state":"done","step_id":1,"material_type":"vinyl"}],"thumbnail":"c-0003.png","unsaved_changes":true,"language":"hpgl","hpgl_speed":20}"#;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(cutlog::FILE), format!("{LINE_0_3_0}\n")).unwrap();
    let png = tiny_skia::Pixmap::new(64, 48).unwrap();
    cutlog::write_thumbnail(dir.path(), "c-0003", &png.encode_png().unwrap()).unwrap();
    let mut h = next_start(&dir, Files::default());
    to_jobs(&mut h);
    h.get_by_role_and_label(Role::Image, preview::PICTURE_NAME);
    h.get_by_label(preview::NO_PLAN_LOGGED);
    h.get_by_label("Jinka · Roll");
    assert_eq!(job_row(&h, "Bee").can_run, no(Unusable::Missing));
    assert!(card_says(
        &mut h,
        ra::RUN_AGAIN,
        again::whats_wrong(Unusable::Missing)
    ));
}

#[test]
fn the_card_of_a_repeated_job_names_the_earlier_one() {
    let dir = tempfile::tempdir().unwrap();
    let file = || Target::File { files: vec![] };
    let at = |time: &str| format!("2026-12-20T{time}:00Z");
    let mut fox = entry("fox", "Fox", file(), JobEnd::Done, &at("11:00"));
    fox.path = Some("/designs/Fox.flatcraft".into());
    let mut again = entry("again", "Fox, later", file(), JobEnd::Done, &at("12:00"));
    again.path = fox.path.clone();
    again.again_of = Some("fox".into());
    let mut lost = entry("lost", "Bee", file(), JobEnd::Done, &at("12:30"));
    lost.again_of = Some("gone".into());
    for e in [&fox, &again, &lost] {
        log(&dir, e);
    }
    let mut h = next_start(&dir, Files::default());
    to_jobs(&mut h);
    let marks = common::painted_texts(&h);
    let marks = marks.iter().filter(|t| *t == tree::CUT_AGAIN_MARK);
    assert_eq!(marks.count(), 2, "on the two that were run again");
    let mut wrong = Vec::new();
    for (row, text) in [
        ("Fox, later", "Run again from Fox, 20 Dec 2026."),
        ("Bee", "Run again from Bee."),
    ] {
        if !row_card_says(&mut h, row, text) {
            wrong.push(text);
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    assert!(!row_card_says(&mut h, "Fox", "Run again from"));
}

/// A disk that answers only when the test lets it.
#[derive(Clone, Default)]
struct SlowDisk {
    open: Arc<(Mutex<bool>, Condvar)>,
    /// How often it was asked, and whether it was given up on: on the
    /// window's own thread the wait runs out.
    asked: Arc<AtomicUsize>,
    late: Arc<AtomicBool>,
}

impl SlowDisk {
    fn wait(&self) {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let (open, bell) = &*self.open;
        let wait = bell.wait_timeout_while(open.lock().unwrap(), PATIENCE, |open| !*open);
        if wait.unwrap().1.timed_out() {
            self.late.store(true, Ordering::SeqCst);
        }
    }

    fn answer(&self) {
        *self.open.0.lock().unwrap() = true;
        self.open.1.notify_all();
    }
}

#[test]
fn a_disk_that_hangs_keeps_the_window_going() {
    let (dir, _) = fox_sent();
    for hangs in ["look", "read"] {
        let disk = SlowDisk::default();
        let (look, read) = (disk.clone(), disk.clone());
        let mut h = next_start(
            &dir,
            Files {
                look: Arc::new(move |dir, id| {
                    if hangs == "look" {
                        look.wait();
                    }
                    stored::look(dir, id)
                }),
                read: Arc::new(move |dir, id| {
                    if hangs == "read" {
                        read.wait();
                    }
                    stored::read(dir, id)
                }),
                ..Files::default()
            },
        );
        show_jobs_now(&mut h);
        step_patiently(&mut h, "the disk is asked", |_| {
            disk.asked.load(Ordering::SeqCst) == 1
        });
        for _ in 0..20 {
            h.step();
        }
        // Leaving and coming back starts no second one behind it.
        app_mut(&mut h).ui.workspace = Workspace::Home;
        h.step();
        show_jobs_now(&mut h);
        assert_eq!(disk.asked.load(Ordering::SeqCst), 1, "{hangs}");
        assert!(!disk.late.load(Ordering::SeqCst), "{hangs}: it waited");
        let can_run = if hangs == "look" {
            CanRun::Looking
        } else {
            CanRun::Yes
        };
        assert_eq!(job_row(&h, "Fox").can_run, can_run, "{hangs}");
        h.get_by_label(tree::LOOKING);
        if hangs == "look" {
            assert!(bar_dimmed(&h, ra::RUN_AGAIN));
            h.get_by_role_and_label(Role::Button, ra::RUN_AGAIN).hover();
            h.step();
            h.step();
            let said = h.query_all_by_label_contains(tree::LOOKING).count();
            assert_eq!(said, 2, "in the preview and on the button's card");
        }
        disk.answer();
        step_patiently(&mut h, "the plan", |h| {
            matches!(job_row(h, "Fox").source, Source::Stored(_))
        });
        assert_eq!(job_row(&h, "Fox").can_run, CanRun::Yes);
    }
}

/// The threads that worked for Jobs, and the ones that asked for a frame.
/// Each asks once, as the last thing it does.
#[derive(Default, Clone)]
struct Threads {
    worked: Arc<Mutex<HashSet<ThreadId>>>,
    asked: Arc<Mutex<HashSet<ThreadId>>>,
}

impl Threads {
    fn works(&self) {
        let me = std::thread::current().id();
        self.worked.lock().unwrap().insert(me);
    }

    /// Whether each thread that worked asked for its frame.
    fn done(&self) -> bool {
        let asked = self.asked.lock().unwrap();
        self.worked.lock().unwrap().is_subset(&asked)
    }
}

/// A thread hands over its answer and then asks for a frame. The window may
/// draw between the two and take the answer already: the frame asked for
/// comes a moment later, whenever the thread runs on. So the test counts
/// the threads that asked before it calls the window idle.
#[test]
fn idle_frames_read_no_files() {
    let (dir, _) = fox_sent();
    let looks = Arc::new(AtomicUsize::new(0));
    let reads = Arc::new(AtomicUsize::new(0));
    let (l, r) = (looks.clone(), reads.clone());
    let threads = Threads::default();
    let [t1, t2, t3, t4] = std::array::from_fn(|_| threads.clone());
    let plain = Files::default();
    let mut h = next_start_with(
        &dir,
        Files {
            look: Arc::new(move |dir, id| {
                t1.works();
                l.fetch_add(1, Ordering::SeqCst);
                stored::look(dir, id)
            }),
            read: Arc::new(move |dir, id| {
                t2.works();
                r.fetch_add(1, Ordering::SeqCst);
                stored::read(dir, id)
            }),
            fills: Arc::new(move |job| {
                t3.works();
                (plain.fills)(job)
            }),
            there: Arc::new(move |file| {
                t4.works();
                (plain.there)(file)
            }),
            ..Files::default()
        },
        // Home draws its pictures in the frame, not on a thread.
        |a| a.with_inline_pictures(true),
    );
    let asks = threads.asked.clone();
    h.ctx.set_repaint_observer(move |_| {
        asks.lock().unwrap().insert(std::thread::current().id());
    });
    let asked = || (looks.load(Ordering::SeqCst), reads.load(Ordering::SeqCst));
    let quiet = Duration::MAX;
    let idle = |h: &mut AppHarness, want: (usize, usize), what: &str| {
        step_patiently(h, what, |_| asked() == want && threads.done());
        for _ in 0..20 {
            h.step();
        }
        assert_eq!(asked(), want, "{what}");
        assert!(threads.done(), "{what}: a thread started");
        assert_eq!(repaint_delay(h), quiet, "{what}: it asks for frames");
    };
    idle(&mut h, (0, 0), "Home asks nothing");
    to_jobs(&mut h);
    idle(&mut h, (1, 1), "one row, picked");
    // A new line in the log: both rows are looked at, the pick stays.
    log(
        &dir,
        &entry(
            "bee",
            "Bee",
            Target::File { files: vec![] },
            JobEnd::Done,
            "2026-12-01T10:00:00Z",
        ),
    );
    step_patiently(&mut h, "the new row", |h| app(h).ui.jobs.count() == 2);
    h.run_plan();
    idle(&mut h, (3, 1), "after a new line");
    app_mut(&mut h).ui.workspace = Workspace::Home;
    h.run_plan();
    idle(&mut h, (3, 1), "Home again");
    to_jobs(&mut h);
    idle(&mut h, (5, 1), "shown again");
    // Another pick and back: read each time, never looked at.
    pick(&mut h, "Bee");
    idle(&mut h, (5, 2), "another pick");
    pick(&mut h, "Fox");
    idle(&mut h, (5, 3), "the first again");
}

#[test]
fn a_damaged_file_found_on_the_pick_changes_the_reason() {
    let (dir, _) = fox_sent();
    let mut bee = log_entry("bee");
    bee.document = "Bee".into();
    log(&dir, &bee);
    // The look finds nothing wrong with either; the read does with Fox.
    let whole = Arc::new(AtomicBool::new(false));
    let good = whole.clone();
    let mut h = next_start(
        &dir,
        Files {
            look: Arc::new(|_, _| Ok(())),
            read: Arc::new(move |dir, id| {
                if id != "bee" && !good.load(Ordering::SeqCst) {
                    return Err(Unusable::Damaged);
                }
                stored::read(dir, id)
            }),
            ..Files::default()
        },
    );
    to_jobs(&mut h);
    assert_eq!(job_row(&h, "Fox").can_run, no(Unusable::Damaged));
    assert_eq!(job_row(&h, "Bee").can_run, CanRun::Yes, "not read yet");
    h.get_by_label(preview::NO_PLAN_USABLE);
    h.get_by_role_and_label(Role::Image, preview::PICTURE_NAME);
    // From then on: with another pick, and after a new look at all.
    pick(&mut h, "Bee");
    assert_eq!(job_row(&h, "Bee").can_run, no(Unusable::Missing));
    assert_eq!(job_row(&h, "Fox").can_run, no(Unusable::Damaged));
    app_mut(&mut h).ui.workspace = Workspace::Home;
    h.run_plan();
    to_jobs(&mut h);
    assert_eq!(job_row(&h, "Fox").can_run, no(Unusable::Damaged));
    // A read that works says otherwise.
    whole.store(true, Ordering::SeqCst);
    pick(&mut h, "Fox");
    assert_eq!(job_row(&h, "Fox").can_run, CanRun::Yes);
    assert!(matches!(job_row(&h, "Fox").source, Source::Stored(_)));
}

/// A job that ends while Jobs shows: its line is in the log before its
/// data is on disk, so the look comes again when it ended.
#[test]
fn a_job_that_just_ended_can_run_again() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    common::import_square(&s);
    let mut h = harness_with(&dir, s.clone(), |a| a);
    to_jobs(&mut h);
    file_job(&s, &mut h);
    to_jobs(&mut h);
    let rows = &app(&h).ui.jobs.rows;
    assert_eq!(rows.len(), 1);
    assert!(matches!(rows[0].source, Source::Live(_)));
    assert_eq!(rows[0].can_run, CanRun::Yes);
}

/// [`stored::read`] with the job changed by `change`, as somebody could
/// change the file.
fn edited(change: impl Fn(&mut FrozenJob) + Send + Sync + 'static) -> Files {
    Files {
        read: Arc::new(move |dir, id| {
            let job = stored::read(dir, id)?;
            let mut frozen = (*job.frozen).clone();
            change(&mut frozen);
            Ok(StoredJob {
                frozen: Arc::new(frozen),
                ..job
            })
        }),
        ..Files::default()
    }
}

/// Gives the first step of `job` lines with `points` points in all.
fn with_points(job: &mut FrozenJob, points: usize) {
    let mut plan = (**job.steps[0].stored.as_ref().expect("a plan from disk")).clone();
    let at = |i: usize| kurbo::Point::new((i % 200) as f64, (i / 200 % 200) as f64);
    plan.toolpaths[0].points = (0..points).map(at).collect();
    plan.toolpaths[0].lap_range = 0..points;
    plan.toolpaths.truncate(1);
    job.steps[0].stored = Some(Arc::new(plan));
}

#[test]
fn a_stored_job_with_too_many_lines_shows_its_picture() {
    let (dir, _) = fox_sent();
    let mut h = next_start(&dir, edited(|job| with_points(job, 500_000)));
    to_jobs(&mut h);
    h.get_by_label(preview::NO_PLAN_BIG);
    h.get_by_role_and_label(Role::Image, preview::PICTURE_NAME);
    assert_eq!(job_row(&h, "Fox").can_run, CanRun::Yes, "it may still run");
    let mut h = next_start(&dir, edited(|job| with_points(job, 1_000)));
    to_jobs(&mut h);
    assert!(h.query_by_label(preview::NO_PLAN_BIG).is_none());
}

/// A shape with more work than its fill may take has none, whether the
/// job is read from disk or was run again from it; its lines show.
#[test]
fn a_fill_that_never_ends_is_left_out() {
    let (dir, _) = fox_sent();
    let id = cutlog::read(dir.path()).entries[0].id.clone();
    let stored = stored::read(dir.path(), &id).unwrap();
    let mut job = (*stored.frozen).clone();
    assert_eq!(preview::material_fills(&job, None).len(), 1);
    // Twelve thousand edges side by side, each from top to bottom and
    // each with an end at a height of its own.
    let mut path = kurbo::BezPath::new();
    path.move_to((0.0, 0.0));
    for i in 1..12_000 {
        let (x, off) = (f64::from(i) * 0.02, f64::from(i) * 0.005);
        path.line_to((x, if i % 2 == 0 { off } else { 200.0 - off }));
    }
    path.close_path();
    let mut paths = (*job.steps[0].shapes[0].paths).clone();
    paths[0].path = path;
    job.steps[0].shapes[0].paths = Arc::new(paths);
    assert!(preview::material_fills(&job, None).is_empty());
    assert_eq!(preview::no_plan_reason(&job, None), None);
}

/// A job run again is drawn where its bytes go: on the preset and the mat
/// of then, not on today's.
#[test]
fn a_repeated_job_is_drawn_on_the_mat_of_then() {
    let (dir, _) = fox_sent();
    let id = cutlog::read(dir.path()).entries[0].id.clone();
    let stored = stored::read(dir.path(), &id).unwrap();
    let then = (*stored.frozen).clone();
    let mut again = then.clone();
    again.again = Some(flatcraft_engine::jobs::Again {
        of: id,
        unsaved_changes: false,
        then: flatcraft_engine::jobs::Then {
            profile: then.profile.clone(),
            media: stored.media.clone(),
        },
    });
    for m in &mut again.profile.media {
        m.grid.origin_x_mm += 7.0;
    }
    assert!(preview::media_rect(&then).is_some());
    assert_eq!(preview::media_rect(&again), preview::media_rect(&then));
    // The mat gone today does not take the plan away.
    again.profile.media.clear();
    assert_eq!(preview::no_plan_reason(&again, None), None);
}

/// The name of the mat comes from the file: a long one is cut.
#[test]
fn a_long_mat_name_is_cut() {
    let (dir, _) = fox_sent();
    let id = cutlog::read(dir.path()).entries[0].id.clone();
    let mut job = (*stored::read(dir.path(), &id).unwrap().frozen).clone();
    job.mat = "\u{e4}".repeat(1_000_000);
    let label = preview::label(&job, "File Output");
    assert_eq!(label, format!("File Output · {}...", "\u{e4}".repeat(100)));
}

/// When the window wants its next frame, as the last one said.
fn repaint_delay(h: &AppHarness) -> Duration {
    // output: the repaint delay is the last frame's state
    let out = &h.output().viewport_output;
    out.get(&egui::ViewportId::ROOT)
        .map_or(Duration::MAX, |v| v.repaint_delay)
}

/// That FlatCraft has no plan of the job is only said where it is true:
/// where there is no data.
#[test]
fn the_preview_says_no_plan_was_kept_only_when_none_was() {
    let (dir, _) = fox_sent();
    let mut wrong = Vec::new();
    for (why, says) in [
        (Unusable::Missing, preview::NO_PLAN_LOGGED),
        (Unusable::Damaged, preview::NO_PLAN_USABLE),
        (Unusable::Newer, preview::NO_PLAN_USABLE),
        (Unusable::TooBig, preview::NO_PLAN_USABLE),
    ] {
        let mut h = next_start(
            &dir,
            Files {
                read: Arc::new(move |_, _| Err(why)),
                ..Files::default()
            },
        );
        to_jobs(&mut h);
        h.get_by_role_and_label(Role::Image, preview::PICTURE_NAME);
        if h.query_by_label(says).is_none() {
            wrong.push(why);
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// A dash is a shape of its own. The limit holds for all steps of a job
/// together: many steps, each under it, are not many times its shapes.
#[test]
fn the_dash_limit_holds_for_all_steps_together() {
    let (dir, _) = fox_sent();
    let mut h = next_start(
        &dir,
        edited(|job| {
            let mut plan = (**job.steps[0].stored.as_ref().expect("a plan")).clone();
            plan.toolpaths.truncate(1);
            let weed = &mut plan.toolpaths[0];
            weed.kind = flatcraft_path::ToolpathKind::Weed;
            let at = |i: usize| kurbo::Point::new((i % 2 * 300) as f64, i as f64 * 0.1);
            weed.points = (0..3_000).map(at).collect();
            weed.lap_range = 0..3_000;
            job.steps[0].stored = Some(Arc::new(plan));
            job.steps = vec![job.steps[0].clone(); 4];
        }),
    );
    to_jobs(&mut h);
    let shapes = |h: &AppHarness| {
        let area = app(h).ui.jobs.preview.rect.expect("the preview shows");
        common::painted_in(h, area).len()
    };
    let all = shapes(&h);
    app_mut(&mut h)
        .ui
        .jobs
        .picked
        .as_mut()
        .expect("a pick")
        .step = Some(0);
    h.run_plan();
    let one = shapes(&h);
    assert!(one > 100_000, "one step alone is under it: {one} shapes");
    assert!(all < 2_000, "all four are plain lines: {all} shapes");
}

/// Files whose look says there is no data the first `times` times it is
/// asked for each entry, and how often it was asked.
fn late(times: usize, again_after: Duration) -> (Files, Arc<AtomicUsize>) {
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    let files = Files {
        look: Arc::new(move |dir, id| {
            if count.fetch_add(1, Ordering::SeqCst) < times {
                return Err(Unusable::Missing);
            }
            stored::look(dir, id)
        }),
        again_after,
        ..Files::default()
    };
    (files, asked)
}

/// The line of a job is in the log before its data is on disk, also when
/// another FlatCraft writes both: a job that just ended is looked at
/// again before its row says that there is nothing.
#[test]
fn a_job_being_written_is_looked_at_again() {
    let (dir, _) = fox_sent();
    let (files, asked) = late(3, Duration::from_millis(20));
    let mut h = next_start_as_fox_ended(&dir, files);
    show_jobs_now(&mut h);
    assert!(bar_dimmed(&h, ra::RUN_AGAIN));
    step_patiently(&mut h, "its data came", |h| {
        let can_run = &job_row(h, "Fox").can_run;
        assert!(!matches!(can_run, CanRun::No(_)), "{can_run:?}");
        *can_run == CanRun::Yes
    });
    // Nobody moved the pointer: the button is back by itself.
    h.step();
    assert!(offered(&h, ra::RUN_AGAIN));
    assert_eq!(asked.load(Ordering::SeqCst), 4);
    h.run_plan();
    assert!(matches!(job_row(&h, "Fox").source, Source::Stored(_)));
}

/// Waiting for the data asks for one frame when the next look is due, and
/// only the job that just ended is looked at again.
#[test]
fn waiting_for_the_data_of_a_job_is_no_busy_loop() {
    let (dir, _) = fox_sent();
    log(&dir, &log_entry("old"));
    let wait = Duration::from_secs(3600);
    let (files, asked) = late(usize::MAX, wait);
    let mut h = next_start_as_fox_ended(&dir, files);
    to_jobs(&mut h);
    for _ in 0..20 {
        h.step();
    }
    assert_eq!(asked.load(Ordering::SeqCst), 2, "one look at each row");
    assert_eq!(job_row(&h, "Kept sticker").can_run, no(Unusable::Missing));
    assert_eq!(job_row(&h, "Fox").can_run, CanRun::Looking);
    h.get_by_label(tree::LOOKING);
    let next = repaint_delay(&h);
    assert!(next > Duration::from_secs(60) && next <= wait, "{next:?}");
}

/// A job whose data never comes is looked at a few times, then its row
/// says so and nothing is asked any more.
#[test]
fn a_job_whose_data_never_comes_says_so_in_the_end() {
    let (dir, _) = fox_sent();
    let (files, asked) = late(usize::MAX, Duration::from_millis(1));
    let mut h = next_start_as_fox_ended(&dir, files);
    show_jobs_now(&mut h);
    step_patiently(&mut h, "it says so", |h| {
        job_row(h, "Fox").can_run == no(Unusable::Missing)
    });
    h.run_plan();
    let looks = asked.load(Ordering::SeqCst);
    assert!((2..=20).contains(&looks), "{looks} looks");
    for _ in 0..20 {
        h.step();
    }
    // The thread of the last look asks for a frame after its answer, on a
    // busy computer long after. Then nothing asks for one any more.
    step_patiently(&mut h, "it asks for frames", |h| {
        repaint_delay(h) == Duration::MAX
    });
    assert_eq!(asked.load(Ordering::SeqCst), looks);
}

/// The shapes of a job run again come from the file too: its fills are
/// made on a thread, and its lines show meanwhile.
#[test]
fn the_fills_of_a_repeated_job_do_not_hold_the_window() {
    let red = egui::Color32::from_rgb(0xD6, 0x28, 0x28);
    let slow = SlowDisk::default();
    let wait = slow.clone();
    let (dir, s, mut h) = fox_window(|mut a| {
        a.ui.jobs.kept.files.fills = Arc::new(move |job| {
            wait.wait();
            vec![preview::material_fills(job, None)]
        });
        a
    });
    let id = cutlog::read(dir.path()).entries[0].id.clone();
    let again = flatcraft_engine::unlocked::run_again(&s, &id, None).unwrap();
    step_until(&mut h, "the repeated job is done", |_| {
        runner(&s)
            .get(again)
            .is_some_and(|j| j.state == JobState::Done && j.cut_log_entry.is_some())
    });
    let key = runner(&s).get(again).unwrap().cut_log_entry.unwrap();
    app_mut(&mut h).ui.jobs.picked = Some(Pick::new(RowKey::Entry(key), None));
    show_jobs_now(&mut h);
    step_patiently(&mut h, "the fills are asked for", |_| {
        slow.asked.load(Ordering::SeqCst) == 1
    });
    for _ in 0..20 {
        h.step();
    }
    assert!(!slow.late.load(Ordering::SeqCst), "the window waited");
    assert!(fills_in(&h, red).is_empty());
    h.get_by_label("40 mm");
    slow.answer();
    step_patiently(&mut h, "the fill", |h| fills_in(h, red).len() == 1);
    h.run_plan();
    assert_eq!(slow.asked.load(Ordering::SeqCst), 1, "made once");
}

// ---------------------------------------------------------------- run it again

use flatcraft::ui::cut::SEND_REST;
use flatcraft::ui::jobs::again as ra;
use flatcraft::ui::journal as jn;
use flatcraft::ui::recall;
use flatcraft::ui::toasts::ToastKind;
use flatcraft_engine::jobs::runner::MACHINE_GONE;
use flatcraft_engine::unlocked;

fn error_toasts(h: &AppHarness) -> Vec<String> {
    let toasts = app(h).ui.toasts.iter();
    toasts
        .filter(|t| t.kind == ToastKind::Error)
        .map(|t| t.text.clone())
        .collect()
}

fn pick_entry(h: &mut AppHarness, entry: &str, step: Option<usize>) {
    let key = RowKey::Entry(entry.into());
    app_mut(h).ui.jobs.picked = Some(match step {
        Some(step) => Pick::clicked(key, step),
        None => Pick::new(key, None),
    });
    h.run_plan();
}

/// Where "Run it again" of the picked row can be pressed: its names.
fn run_in_panel(what: &str) -> String {
    panel::action_name(ra::RUN_AGAIN, what)
}

fn offered(h: &AppHarness, name: &str) -> bool {
    h.query_by_role_and_label(Role::Button, name)
        .is_some_and(|b| !b.accesskit_node().is_disabled())
}

/// The newest job of the runner that `known` does not have.
fn new_job(s: &SharedSession, known: &HashSet<JobId>) -> Option<JobView> {
    let jobs = runner_jobs(s);
    jobs.into_iter().rfind(|j| !known.contains(&j.id))
}

fn known(s: &SharedSession) -> HashSet<JobId> {
    runner_jobs(s).iter().map(|j| j.id).collect()
}

/// Moves the window's clock past the rest after a job went into the line.
fn past_rest(h: &mut AppHarness, clock: &Clock) {
    *clock.lock().unwrap() += SEND_REST + Duration::from_millis(1);
    h.run_plan();
}

/// Sends the design to `machine`, confirms its checks and waits for its
/// end: its log entry. Jobs shows.
fn run_through(s: &SharedSession, h: &mut AppHarness, machine: &MachineId) -> String {
    let id = send(s, machine);
    step_patiently(h, "the job is done", |_| {
        let j = runner(s).get(id).unwrap();
        if matches!(j.state, JobState::Waiting(_)) {
            let _ = runner(s).start(id, Origin::User, false);
        }
        j.state == JobState::Done && j.cut_log_entry.is_some()
    });
    to_jobs(h);
    let entry = runner(s).get(id).unwrap().cut_log_entry.unwrap();
    step_patiently(h, "its data is on disk", |h| {
        let rows = &app(h).ui.jobs.rows;
        let row = rows.iter().find(|r| r.key == RowKey::Entry(entry.clone()));
        row.is_some_and(|r| r.can_run == CanRun::Yes)
    });
    entry
}

/// The transports of a session in the config dir it holds, but the test
/// machine ends each step at once instead of after its estimated time.
struct NoWait(std::path::PathBuf);

struct NoSleep;

impl flatcraft_device::Clock for NoSleep {
    fn sleep(&mut self, _secs: f64) {}
}

impl flatcraft_engine::jobs::TransportFactory for NoWait {
    fn open(
        &self,
        machine: &flatcraft_engine::machines::Machine,
        profile: &flatcraft_device::PlotterProfile,
        folder: Option<flatcraft_engine::jobs::runner::OutputFolder>,
        estimate_s: f64,
    ) -> Result<Box<dyn flatcraft_device::Transport + Send>, flatcraft_device::TransportError> {
        if profile.transport == flatcraft_device::TransportSpec::Test {
            let test = flatcraft_device::TestTransport::new(estimate_s, Box::new(NoSleep));
            return Ok(Box::new(test));
        }
        flatcraft_engine::jobs::runner::DeviceTransports.open(machine, profile, folder, estimate_s)
    }

    fn profile_now(&self, machine: &MachineId) -> Option<flatcraft_device::PlotterProfile> {
        let machines = Machines::read(&self.0).ok()?;
        let preset = &machines.get(machine)?.profile_id;
        let profiles = flatcraft_device::ProfileStore::load(&self.0.join("profiles")).ok()?;
        profiles.plotter(preset).ok()
    }
}

/// A design "Rect" with two steps in a window on a clock moved by hand.
fn two_steps(
    setup: impl FnOnce(flatcraft::ui::FlatCraftApp) -> flatcraft::ui::FlatCraftApp,
) -> (tempfile::TempDir, SharedSession, AppHarness, Clock) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let transports = Box::new(NoWait(dir.path().into()));
    s.lock().unwrap().use_transports(transports);
    let svg = |x: u32| {
        let svg = RECT_SVG.replace("x=\"20\"", &format!("x=\"{x}\""));
        json!({ "name": "rect", "svg": svg })
    };
    run(&s, "object.import_svg", svg(20));
    let other = run(&s, "object.import_svg", svg(100))["id"].clone();
    run(&s, "steps.add", json!({ "ids": [other] }));
    run(
        &s,
        "project.save",
        json!({ "path": dir.path().join("Rect.flatcraft") }),
    );
    let clock: Clock = Arc::new(Mutex::new(std::time::Instant::now()));
    let c = clock.clone();
    let h = harness_with(&dir, s.clone(), |a| {
        setup(a.with_clock(move || *c.lock().unwrap()))
    });
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    (dir, s, h, clock)
}

#[test]
fn run_it_again_queues_a_new_job_and_picks_it() {
    let (_d, s, mut h, clock) = two_steps(|mut a| {
        // The card can show before the window hears of the new job.
        a.ui.jobs.kept.files.run = Arc::new(|s, entry, only| {
            let id = unlocked::run_again(s, entry, only)?;
            wait_for_its_check(s, id);
            std::thread::sleep(Duration::from_millis(100));
            Ok(id)
        });
        a
    });
    let machine = test_machine(&s);
    let entry = run_through(&s, &mut h, &machine);
    let mut wrong = Vec::new();
    for (what, step, button, name, steps) in [
        ("the bar", None, ra::RUN_AGAIN.to_string(), "Rect", 2),
        ("the row", None, run_in_panel("Rect"), "Rect", 2),
        (
            "a step",
            Some(1),
            run_in_panel("Step 2"),
            "Rect - Step 2",
            1,
        ),
        (
            "the bar on a step",
            Some(0),
            ra::RUN_AGAIN.to_string(),
            "Rect - Step 1",
            1,
        ),
    ] {
        past_rest(&mut h, &clock);
        pick_entry(&mut h, &entry, step);
        if !offered(&h, &button) {
            wrong.push(format!("{what}: no button"));
            continue;
        }
        let before = known(&s);
        press_bar(&mut h, &button);
        step_patiently(&mut h, "the new job's card", |h| {
            app(h).ui.jobs.running_again.is_none()
                && new_job(&s, &before).is_some_and(|j| app(h).ui.start_check.card(j.id).is_some())
        });
        h.run_plan();
        let new = new_job(&s, &before).unwrap();
        let picked = app(&h).ui.jobs.picked.clone().unwrap();
        let row = app(&h).ui.jobs.picked_row().expect("its row");
        let got = (
            picked.key,
            tree::mark_text(row),
            row.name.as_str(),
            row.steps.len(),
            matches!(new.state, JobState::Waiting(_)),
        );
        let want = (
            RowKey::Job(new.id),
            Some(tree::CUT_AGAIN_MARK),
            name,
            steps,
            true,
        );
        if got != want {
            wrong.push(format!("{what}: {got:?}"));
        }
        runner(&s).cancel(new.id);
        h.run_plan();
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// One click, one job: while the job is read the button is dimmed, and for
/// a moment after. A file job is written so fast that its own row offers
/// the button under the second click.
#[test]
fn a_double_click_makes_one_job() {
    let slow = SlowDisk::default();
    let asked = slow.clone();
    let (_d, s, mut h, clock) = two_steps(move |mut a| {
        a.ui.jobs.kept.files.run = Arc::new(move |s, entry, only| {
            asked.wait();
            unlocked::run_again(s, entry, only)
        });
        a
    });
    let file_output = s.lock().unwrap().machines.list[0].id.clone();
    let entry = run_through(&s, &mut h, &file_output);
    pick_entry(&mut h, &entry, None);
    let at = h
        .get_by_role_and_label(Role::Button, ra::RUN_AGAIN)
        .rect()
        .center();
    common::double_click_at(&mut h, at);
    assert_eq!(
        app(&h).ui.jobs.running_again,
        Some((entry.clone(), None)),
        "it is read"
    );
    assert!(bar_dimmed(&h, ra::RUN_AGAIN));
    assert_eq!(ra::run_why(&app(&h).ui.jobs).as_deref(), Some(ra::BUSY));
    // Another job says that it is not the one being read.
    let mut other = app(&h).ui.jobs.running_again.clone().unwrap();
    other.0 = "other".into();
    app_mut(&mut h).ui.jobs.running_again = Some(other);
    assert_eq!(
        ra::run_why(&app(&h).ui.jobs).as_deref(),
        Some(ra::BUSY_OTHER)
    );
    app_mut(&mut h).ui.jobs.running_again = Some((entry, None));
    slow.answer();
    step_patiently(&mut h, "the new job is done and can run again", |h| {
        let st = &app(h).ui.jobs;
        runner_jobs(&s).len() == 2
            && st
                .picked_row()
                .is_some_and(|r| r.again_of.is_some() && r.can_run == CanRun::Yes)
    });
    // The clock stood still: this is the second click of a double click.
    assert_eq!(ra::run_why(&app(&h).ui.jobs).as_deref(), Some(ra::JUST_RUN));
    common::click_at(&mut h, at);
    assert_eq!(slow.asked.load(Ordering::SeqCst), 1);
    assert_eq!(runner_jobs(&s).len(), 2);
    past_rest(&mut h, &clock);
    assert!(offered(&h, ra::RUN_AGAIN));
}

/// A person who looks at another job, or at another step of this one, while
/// it is read stays there.
#[test]
fn a_new_pick_while_a_job_is_read_stays() {
    let mut wrong = Vec::new();
    for (what, asked_step, other_job, step) in [
        ("another job", None, true, None),
        ("another step", Some(0), false, Some(1)),
        ("a step of the job", None, false, Some(1)),
        ("the job of the step", Some(0), false, None),
    ] {
        let slow = SlowDisk::default();
        let asked = slow.clone();
        let (_d, s, mut h, clock) = two_steps(move |mut a| {
            a.ui.jobs.kept.files.run = Arc::new(move |s, entry, only| {
                asked.wait();
                unlocked::run_again(s, entry, only)
            });
            a
        });
        let machine = test_machine(&s);
        let first = run_through(&s, &mut h, &machine);
        past_rest(&mut h, &clock);
        let second = run_through(&s, &mut h, &machine);
        pick_entry(&mut h, &first, asked_step);
        press_bar(&mut h, ra::RUN_AGAIN);
        assert!(app(&h).ui.jobs.running_again.is_some(), "{what}");
        let entry = if other_job { second } else { first };
        pick_entry(&mut h, &entry, step);
        let other = app(&h).ui.jobs.picked.clone();
        slow.answer();
        step_patiently(&mut h, "the new job's card", |h| {
            let new = runner_jobs(&s).last().cloned().unwrap();
            runner_jobs(&s).len() == 3 && app(h).ui.start_check.card(new.id).is_some()
        });
        h.run_plan();
        let picked = &app(&h).ui.jobs.picked;
        if *picked != other {
            wrong.push(format!("{what}: {picked:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Starts each step of the job `id` and waits until its log entry, which
/// it returns, has a row.
fn run_to_its_entry(s: &SharedSession, h: &mut AppHarness, id: JobId) -> String {
    step_patiently(h, "the job's entry", |h| {
        let j = runner(s).get(id).unwrap();
        if matches!(j.state, JobState::Waiting(_)) {
            let _ = runner(s).start(id, Origin::User, false);
        }
        let mut rows = app(h).ui.jobs.rows.iter();
        j.cut_log_entry.is_some_and(|e| {
            rows.any(|r| r.key == RowKey::Entry(e.clone()) && r.can_run == CanRun::Yes)
        })
    });
    h.run_plan();
    runner(s).get(id).unwrap().cut_log_entry.unwrap()
}

/// Waits until the new job `id` is at its start check, without a frame:
/// the window first sees it there and picks the step it waits at.
fn wait_for_its_check(s: &Mutex<Session>, id: JobId) {
    let runner = s.lock().unwrap().jobs.clone();
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while !matches!(runner.get(id).unwrap().state, JobState::Waiting(_)) {
        assert!(std::time::Instant::now() < deadline, "no start check");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// FlatCraft picks the step a job waits at. Once the job ended, that pick
/// is of the whole job, so "Run it again" runs all of it; only a step the
/// person clicked stays picked.
#[test]
fn an_ended_job_keeps_only_a_step_the_person_clicked() {
    let click_step_2 = |h: &mut AppHarness| {
        // The start check under step 1 can push it out of sight.
        row(h, "Step 2").scroll_to_me();
        h.run_plan();
        row(h, "Step 2").click();
        h.run_plan();
        assert_eq!(app(h).ui.jobs.picked.as_ref().unwrap().step, Some(1));
    };
    let mut wrong = Vec::new();
    for (what, click_sent, click_again) in [
        ("nothing clicked", false, false),
        ("a step of the send", true, false),
        ("a step of the repeat", false, true),
    ] {
        let (_d, s, mut h, clock) = two_steps(|mut a| {
            a.ui.jobs.kept.files.run = Arc::new(|s, entry, only| {
                let id = unlocked::run_again(s, entry, only)?;
                wait_for_its_check(s, id);
                Ok(id)
            });
            a
        });
        let mut id = send(&s, &test_machine(&s));
        wait_for_its_check(&s, id);
        to_jobs(&mut h);
        for (flow, click) in [("send", click_sent), ("repeat", click_again)] {
            step_patiently(&mut h, "the waiting step is picked", |h| {
                let st = &app(h).ui.jobs;
                st.picks(id) && st.picked.as_ref().unwrap().step == Some(0)
            });
            if click {
                click_step_2(&mut h);
            }
            let entry = run_to_its_entry(&s, &mut h, id);
            let picked = app(&h).ui.jobs.picked.clone().unwrap();
            let want = click.then_some(1);
            if (&picked.key, picked.step) != (&RowKey::Entry(entry), want) {
                wrong.push(format!("{what}, {flow}: {picked:?}"));
            }
            if flow == "send" {
                past_rest(&mut h, &clock);
                let before = known(&s);
                press_bar(&mut h, ra::RUN_AGAIN);
                step_patiently(&mut h, "the new job", |_| new_job(&s, &before).is_some());
                let new = new_job(&s, &before).unwrap();
                id = new.id;
                let steps = if click { 1 } else { 2 };
                if new.steps.len() != steps {
                    wrong.push(format!("{what}: {} steps run again", new.steps.len()));
                    if click_again {
                        // No second step to click.
                        break;
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A job writes its log entry before it is over (its data and what its
/// machine remembers follow). Until then it shows once, as the job that
/// runs: no second row in Recent, and the pick goes over when it ended.
#[test]
fn a_job_that_is_still_being_logged_shows_once() {
    let (dir, s, mut h, _clock) = two_steps(|a| a);
    let id = send(&s, &test_machine(&s));
    wait_for_its_check(&s, id);
    to_jobs(&mut h);
    // The job cannot note what its machine remembers while this is held.
    let lock = flatcraft_engine::locks::MachinesFileLock::wait(dir.path()).unwrap();
    step_patiently(&mut h, "the log entry", |_| {
        let j = runner(&s).get(id).unwrap();
        if matches!(j.state, JobState::Waiting(_)) {
            let _ = runner(&s).start(id, Origin::User, false);
        }
        j.cut_log_entry.is_some()
    });
    h.run_plan();
    let j = runner(&s).get(id).unwrap();
    assert!(j.state.is_active(), "it is not over: {:?}", j.state);
    let entry = RowKey::Entry(j.cut_log_entry.unwrap());
    let keys = |h: &AppHarness| -> Vec<RowKey> {
        app(h).ui.jobs.rows.iter().map(|r| r.key.clone()).collect()
    };
    assert_eq!(keys(&h), [RowKey::Job(id)]);
    drop(lock);
    step_patiently(&mut h, "the end", |h| keys(h) == [entry.clone()]);
    assert_eq!(app(&h).ui.jobs.picked, Some(Pick::new(entry, None)));
}

#[test]
fn run_it_again_after_a_restart() {
    let (dir, _) = fox_sent();
    let written = || -> HashMap<std::path::PathBuf, Vec<u8>> {
        let files = std::fs::read_dir(dir.path().join("output")).unwrap();
        files
            .map(|f| f.unwrap().path())
            .map(|f| (f.clone(), std::fs::read(f).unwrap()))
            .collect()
    };
    let before = written();
    // The same machines as before, which the next session would seed anew.
    let machines = Machines::read(dir.path()).unwrap();
    let mut h = next_start(&dir, Files::default());
    machines.save(dir.path()).unwrap();
    app(&h).session.lock().unwrap().machines = machines;
    to_jobs(&mut h);
    let old = job_row(&h, "Fox").key.clone();
    assert!(offered(&h, ra::RUN_AGAIN));
    press_bar(&mut h, ra::RUN_AGAIN);
    step_patiently(&mut h, "the new entry", |h| {
        let row = app(h).ui.jobs.picked_row();
        row.is_some_and(|r| r.key != old && matches!(r.key, RowKey::Entry(_)))
    });
    let log = cutlog::read(dir.path());
    let [first, new] = &log.entries[..] else {
        panic!("{:?}", log.entries);
    };
    assert_eq!(new.again_of.as_ref(), Some(&first.id));
    assert_eq!(new.end, Some(JobEnd::Done));
    let after = written();
    assert_eq!(after.len(), 2 * before.len(), "new files");
    let kept = before.iter().all(|(f, bytes)| after.get(f) == Some(bytes));
    assert!(kept, "an old file changed");
}

/// An entry of an earlier FlatCraft, "Bee", without the data to run it again, that was
/// sent from `path`.
fn old_entry(dir: &tempfile::TempDir, path: Option<std::path::PathBuf>) {
    let mut bee = log_entry("bee");
    bee.document = "Bee".into();
    bee.path = path;
    bee.speed = 7;
    bee.force = 21;
    bee.steps[0].speed = 7;
    bee.steps[0].force = 21;
    log(dir, &bee);
}

/// A saved project "Bee" with one square that no window has open.
fn bee_file(dir: &tempfile::TempDir) -> std::path::PathBuf {
    let s = session(dir);
    common::import_square(&s);
    let file = dir.path().join("Bee.flatcraft");
    run(&s, "project.save", json!({ "path": file }));
    file
}

#[test]
fn a_row_that_cannot_run_says_why_and_offers_the_settings() {
    let dir = tempfile::tempdir().unwrap();
    let file = bee_file(&dir);
    old_entry(&dir, Some(file.clone()));
    let mut h = next_start(&dir, Files::default());
    to_jobs(&mut h);
    let why = again::unusable(Unusable::Missing);
    for button in [ra::RUN_AGAIN.to_string(), run_in_panel("Bee")] {
        assert!(bar_dimmed(&h, &button), "{button}");
        assert!(card_says(&mut h, &button, why), "{button}");
    }
    // The button says it, so the row's card does not say it too.
    assert!(!row_card_says(&mut h, "Bee", why));
    assert!(card_says(&mut h, ra::USE, ra::USE_CARD));
    press_bar(&mut h, ra::USE);
    step_patiently(&mut h, "the design with its settings", |h| {
        let s = app(h).session.lock().unwrap();
        s.doc().path.as_deref() == Some(&*file) && s.doc().undo.undo_len() == 1
    });
    let s = app(&h).session.clone();
    let step = s.lock().unwrap().doc().document.job.steps[0].clone();
    assert_eq!((step.speed, step.force), (Some(7), Some(21)));
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
    assert_eq!(undo_of(&h, "Settings from Bee put back."), Some(true));
    assert!(runner_jobs(&s).is_empty(), "nothing is sent");
}

/// Whether the notice `text` has the Undo of settings put back; `None`
/// without such a notice.
fn undo_of(h: &AppHarness, text: &str) -> Option<bool> {
    use flatcraft::ui::toasts::{ToastAction, UNDO_SETTINGS_CARD};
    let t = app(h).ui.toasts.iter().find(|t| t.text == text)?;
    Some(matches!(
        t.action,
        Some(ToastAction::Undo {
            card: UNDO_SETTINGS_CARD,
            ..
        })
    ))
}

#[test]
fn use_these_settings_needs_the_file() {
    let mut wrong = Vec::new();
    for (what, saved, why) in [
        ("never saved", false, ra::NEVER_SAVED),
        ("moved", true, ra::FILE_GONE),
    ] {
        let dir = tempfile::tempdir().unwrap();
        old_entry(&dir, saved.then(|| dir.path().join("moved/Bee.flatcraft")));
        let mut h = next_start(&dir, Files::default());
        to_jobs(&mut h);
        if !bar_dimmed(&h, ra::USE) || !card_says(&mut h, ra::USE, why) {
            wrong.push(what);
        }
        // What to do, too, and it works: the Journal needs no file.
        for way in ["Layout", "go to the Journal", jn::USE_HERE] {
            assert!(why.contains(way), "{way:?} is not in {why:?}");
        }
        let s = app(&h).session.clone();
        common::import_square(&s);
        use_in_the_journal(&mut h, "Bee");
        let step = s.lock().unwrap().doc().document.job.steps[0].clone();
        assert_eq!(
            (step.speed, step.force),
            (Some(7), Some(21)),
            "{what}: {:?}",
            app(&h).ui.toasts
        );
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// The same rule as in the Journal: a design that is open needs no file,
/// its tab comes to the front.
#[test]
fn use_these_settings_works_on_an_open_design_whose_file_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let file = bee_file(&dir);
    old_entry(&dir, Some(file.clone()));
    let mut h = next_start(&dir, Files::default());
    let s = app(&h).session.clone();
    run(&s, "project.open", json!({ "path": file }));
    run(&s, "document.new", json!({}));
    std::fs::remove_file(&file).unwrap();
    to_jobs(&mut h);
    step_patiently(&mut h, "the disk's answer", |h| {
        !app(h).ui.jobs.kept.looking()
    });
    h.run_plan();
    assert!(!bar_dimmed(&h, ra::USE));
    assert!(card_says(&mut h, ra::RUN_AGAIN, ra::USE_WORKS));
    press_bar(&mut h, ra::USE);
    let g = s.lock().unwrap();
    assert_eq!(g.doc().path.as_deref(), Some(&*file), "its tab");
    let step = &g.doc().document.job.steps[0];
    assert_eq!((step.speed, step.force), (Some(7), Some(21)));
    assert!(error_toasts(&h).is_empty(), "{:?}", error_toasts(&h));
}

/// Goes to Layout and picks the job `name` in the Journal.
fn pick_in_the_journal(h: &mut AppHarness, name: &str) {
    app_mut(h).ui.workspace = Workspace::Layout;
    h.run_plan();
    let ctx = h.ctx.clone();
    app_mut(h).apply(
        &ctx,
        vec![flatcraft::ui::Action::SetWorkspace(Workspace::Journal)],
    );
    step_patiently(h, "the job in the Journal", |h| {
        h.query_all_by_label(name).next().is_some()
    });
    h.get_all_by_label(name).next().unwrap().click();
    h.run_plan();
}

/// Presses "Use on the open design" of the job `name` in the Journal.
fn use_in_the_journal(h: &mut AppHarness, name: &str) {
    pick_in_the_journal(h, name);
    step_patiently(h, "the button in the Journal", |h| offered(h, jn::USE_HERE));
    // It can stand below the end of the detail area.
    h.get_by_role_and_label(Role::Button, jn::USE_HERE)
        .scroll_to_me();
    h.run_plan();
    press_bar(h, jn::USE_HERE);
}

/// The way over the Journal needs an open design with as many steps as
/// the job, so every text that names the way says so.
#[test]
fn the_way_over_the_journal_needs_as_many_steps() {
    for (text, says) in [
        (ra::NEVER_SAVED, "as many steps as this job"),
        (ra::FILE_GONE, "as many steps as this job"),
        (ra::USE_IN_JOURNAL, "as many steps as this job"),
        (ra::NEVER_SAVED_INSTEAD, "as many steps as the earlier job"),
        (ra::FILE_GONE_INSTEAD, "as many steps as the earlier job"),
    ] {
        assert!(text.contains(says), "{says:?} is not in {text:?}");
    }
    let dir = tempfile::tempdir().unwrap();
    let mut e = log_entry("bee");
    e.document = "Bee".into();
    e.steps[0].speed = 7;
    let mut second = e.steps[0].clone();
    second.step_id = Some(2);
    second.speed = 9;
    e.steps.push(second);
    log(&dir, &e);
    let mut h = next_start(&dir, Files::default());
    let s = app(&h).session.clone();
    common::import_square(&s);
    let speeds = |s: &SharedSession| -> Vec<Option<u8>> {
        let s = s.lock().unwrap();
        s.doc().document.job.steps.iter().map(|x| x.speed).collect()
    };
    assert_eq!(speeds(&s).len(), 1);
    pick_in_the_journal(&mut h, "Bee");
    let why = "This job had 2 steps and the open document has 1, so FlatCraft cannot tell which settings go where.";
    step_patiently(&mut h, "the dimmed button", |h| {
        h.query_by_role_and_label(Role::Button, jn::USE_HERE)
            .is_some()
    });
    h.get_by_role_and_label(Role::Button, jn::USE_HERE)
        .scroll_to_me();
    h.run_plan();
    assert!(bar_dimmed(&h, jn::USE_HERE), "one step");
    assert!(card_says(&mut h, jn::USE_HERE, why));

    let svg = RECT_SVG.replace("x=\"20\"", "x=\"100\"");
    let params = json!({ "name": "rect", "svg": svg });
    let other = run(&s, "object.import_svg", params)["id"].clone();
    run(&s, "steps.add", json!({ "ids": [other] }));
    h.key_press(egui::Key::Escape);
    h.run_plan();
    use_in_the_journal(&mut h, "Bee");
    assert_eq!(speeds(&s), [Some(7), Some(9)], "two steps: put back");
}

/// A design can be saved after its job was sent, so no text says that it
/// never was. The job that waits is not in the journal: its card names the
/// earlier one, and says what to do with this one.
#[test]
fn the_ways_without_a_file_are_true() {
    let mut wrong = Vec::new();
    for text in [ra::NEVER_SAVED, ra::NEVER_SAVED_INSTEAD] {
        if !text.contains("no project file when the job was sent") || text.contains("never saved") {
            wrong.push(text);
        }
    }
    for text in [ra::NEVER_SAVED_INSTEAD, ra::FILE_GONE_INSTEAD] {
        if !text.contains("pick that job") || !text.contains("Cancel this one") {
            wrong.push(text);
        }
    }
    if !start_check::CHANGED_CARD.contains("only while no part of the job has run") {
        wrong.push(start_check::CHANGED_CARD);
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// What a job runs again from has one name, and the plotter presets have
/// one place.
#[test]
fn the_data_and_the_presets_have_one_name() {
    let mut texts: Vec<&str> = vec![
        again::DAMAGED,
        again::PRESET_UNREADABLE,
        again::PRESET_UNREADABLE_LATER,
        again::PRESET_UNREADABLE_PAUSED,
        flatcraft_engine::cutlog::CALIBRATION_NOT_RATED,
        jn::REMOVE_CARD,
        jn::PUT_BACK_CARD,
        panel::RECENT_CARD,
        flatcraft::ui::settings_window::JOBS_LIST_CARD,
    ];
    let all = flatcraft_engine::registry::all();
    texts.extend(all.iter().map(|c| c.description()));
    for why in [Unusable::Missing, Unusable::Damaged, Unusable::TooBig] {
        for text in [again::whats_wrong(why), again::unusable(why)] {
            assert!(text.contains("data to run this job again"), "{text}");
            texts.push(text);
        }
    }
    texts.retain(|t| {
        ["stored data", "kept data", "Profiles window"]
            .iter()
            .any(|old| t.contains(old))
    });
    assert!(texts.is_empty(), "{texts:#?}");
    for text in [
        again::PRESET_UNREADABLE,
        again::PRESET_UNREADABLE_LATER,
        again::PRESET_UNREADABLE_PAUSED,
    ] {
        let place = "in Machines, under Presets";
        assert!(text.contains(place), "{text}");
    }
    let missing = again::whats_wrong(Unusable::Missing);
    assert!(missing.contains("full disk"), "{missing}");
}

/// The card of a dimmed "Run it again" names a way that works: the button
/// beside it, or the Journal while that button is dimmed too.
#[test]
fn a_dimmed_run_it_again_never_points_to_a_dimmed_button() {
    let mut wrong = Vec::new();
    for kind in ["old", "ladder", "test cut"] {
        for (file, ways) in [
            ("there", (true, false)),
            ("moved", (false, true)),
            ("never saved", (false, true)),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let mut e = log_entry("bee");
            e.document = "Bee".into();
            e.path = match file {
                "there" => Some(bee_file(&dir)),
                "moved" => Some(dir.path().join("moved/Bee.flatcraft")),
                _ => None,
            };
            e.test_cut = kind == "test cut";
            if kind == "ladder" {
                e.steps[0].ladder = Some(flatcraft_core::test_pattern::Ladder {
                    start_force: 5,
                    step: 2,
                    count: 3,
                });
            }
            log(&dir, &e);
            let mut h = next_start(&dir, Files::default());
            to_jobs(&mut h);
            step_patiently(&mut h, "the disk's answers", |h| {
                !app(h).ui.jobs.kept.looking()
            });
            h.run_plan();
            assert_eq!(offered(&h, ra::USE), ways.0, "{kind}, {file}");
            for button in [ra::RUN_AGAIN.to_string(), run_in_panel("Bee")] {
                let says = (
                    card_says(&mut h, &button, ra::USE_WORKS),
                    card_says(&mut h, &button, ra::USE_IN_JOURNAL),
                );
                if says != ways {
                    wrong.push(format!("{kind}, {file}, {button}: {says:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// While the disk did not say whether the project file is there, nobody
/// knows which way works: the card says only what is wrong.
#[test]
fn a_dimmed_run_it_again_names_no_way_while_the_file_is_looked_for() {
    let dir = tempfile::tempdir().unwrap();
    old_entry(&dir, Some(bee_file(&dir)));
    let drive = SlowDisk::default();
    let slow = drive.clone();
    let mut h = next_start(
        &dir,
        Files {
            there: Arc::new(move |file| {
                slow.wait();
                file.exists()
            }),
            ..Files::default()
        },
    );
    show_jobs_now(&mut h);
    let missing = again::whats_wrong(Unusable::Missing);
    let why = |h: &AppHarness| ra::run_why(&app(h).ui.jobs);
    step_patiently(&mut h, "the reason", |h| {
        why(h).is_some_and(|w| w.starts_with(missing))
    });
    let looking = why(&h);
    drive.answer();
    step_patiently(&mut h, "the button beside it", |h| offered(h, ra::USE));
    assert_eq!(why(&h), Some(format!("{missing} {}", ra::USE_WORKS)));
    assert_eq!(looking.as_deref(), Some(missing));
}

/// The texts around running a job again are read for a pen plotter and an
/// export too: a knife is named only where the plotter's compensation for
/// it changed. "Test cut" is the name of a thing in FlatCraft.
#[test]
fn no_text_of_running_again_talks_only_of_knives() {
    use flatcraft::ui::settings_window::JOBS_LIST_CARD;
    let mut texts: Vec<String> = [
        ra::RUN_AGAIN,
        ra::BUSY,
        ra::BUSY_OTHER,
        ra::JUST_RUN,
        ra::USE,
        ra::USE_CARD,
        ra::FILE_LOOKING,
        ra::NEVER_SAVED,
        ra::NEVER_SAVED_INSTEAD,
        ra::FILE_GONE,
        ra::FILE_GONE_INSTEAD,
        ra::NOT_LOGGED,
        ra::USE_WORKS,
        ra::USE_LATER,
        ra::USE_IN_JOURNAL,
        tree::CUT_AGAIN_MARK,
        tree::LOOKING,
        tree::LADDER_WHY,
        tree::TEST_CUT_WHY,
        tree::NEVER_RAN,
        tree::SIMULATOR_WHY,
        tree::NOT_ENDED,
        bar::CHANGED_BAR,
        start_check::CHANGED,
        start_check::CHANGED_CARD,
        start_check::AS_THEN,
        start_check::AS_THEN_CARD,
        start_check::USE_INSTEAD,
        start_check::USE_INSTEAD_CARD,
        start_check::USE_LATE_WHY,
        recall::AGAIN_WHY,
        recall::WAITING_CHECK_WHY,
        recall::WAITING_LINE_WHY,
        recall::WAITING_FOLDER_WHY,
        recall::WAITING_AGENT_WHY,
        recall::WAITING_PART_WHY,
        preview::NO_PLAN_LOGGED,
        preview::NO_PLAN_USABLE,
        preview::NO_PLAN_BIG,
        panel::RECENT_CARD,
        jb::CLEAR_CARD,
        jb::OPEN_JOURNAL_CARD,
        jn::REMOVE_CARD,
        jn::PUT_BACK_CARD,
        JOBS_LIST_CARD,
        again::OTHER_PLOTTER,
        again::OTHER_PLOTTER_LATER,
        again::OTHER_PLOTTER_PAUSED,
        again::PRESET_UNREADABLE,
        again::PRESET_UNREADABLE_LATER,
        again::PRESET_UNREADABLE_PAUSED,
        again::OUT_OF_RANGE,
        again::OUT_OF_RANGE_LATER,
        again::OUT_OF_RANGE_PAUSED,
        again::DAMAGED,
        again::EXPORT_IS_ONE_FILE,
    ]
    .map(Into::into)
    .into();
    texts.extend([ra::run_card(None, false), ra::run_card(None, true)]);
    for of in [
        again::mat_gone,
        again::mat_gone_later,
        again::mat_gone_paused,
        again::past_the_mat,
        again::past_the_mat_later,
        again::past_the_mat_paused,
    ] {
        texts.push(of("Mat 12 x 12 inch"));
    }
    for why in [
        Unusable::Missing,
        Unusable::Newer,
        Unusable::Damaged,
        Unusable::TooBig,
    ] {
        texts.push(again::whats_wrong(why).into());
        texts.push(again::unusable(why).into());
    }
    texts.retain(|t| {
        let plain = t.to_lowercase().replace("test cut", "");
        let knife = plain
            .split(|c: char| !c.is_alphabetic())
            .any(|w| ["cut", "cuts", "cutting", "knife", "knives", "blade"].contains(&w));
        knife || t.contains('\u{2014}')
    });
    assert!(texts.is_empty(), "{texts:#?}");
}

/// Clear only hides rows; what a job loses when it gets too old for
/// Recent is said where Recent is explained.
#[test]
fn the_list_cards_say_what_stays_on_disk() {
    let mut wrong = Vec::new();
    let missing = again::whats_wrong(Unusable::Missing);
    for (text, facts) in [
        (
            jb::CLEAR_CARD,
            &["Nothing is deleted", "run these jobs again", jb::UNDO_CLEAR][..],
        ),
        (
            panel::RECENT_CARD,
            &[
                "can run again",
                "data to run it again",
                "too old",
                "journal",
            ][..],
        ),
        (
            missing,
            &["0.4.0", "Recent", "removed from the journal"][..],
        ),
        (
            preview::NO_PLAN_LOGGED,
            &["does not have it any more", "picture"][..],
        ),
    ] {
        for fact in facts {
            if !text.contains(fact) {
                wrong.push(format!("{fact:?} is not in {text:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Like Make it again on Home and in the Journal: the settings of a design
/// do not change under a job of it that waits or runs.
#[test]
fn use_these_settings_waits_for_a_job_of_its_design() {
    let (dir, s, mut h, clock) = two_steps(|a| a);
    // An older job of the same design that cannot run again.
    old_entry(&dir, Some(dir.path().join("Rect.flatcraft")));
    let machine = test_machine(&s);
    let entry = run_through(&s, &mut h, &machine);
    // The repeated job belongs to no design, so it holds nothing.
    pick_entry(&mut h, &entry, None);
    let before = known(&s);
    past_rest(&mut h, &clock);
    press_bar(&mut h, ra::RUN_AGAIN);
    step_patiently(&mut h, "the repeated job waits", |h| {
        // Else its answer still moves the pick below.
        app(h).ui.jobs.running_again.is_none()
            && new_job(&s, &before).is_some_and(|j| matches!(j.state, JobState::Waiting(_)))
    });
    pick_entry(&mut h, &entry, None);
    step_patiently(&mut h, "a repeated job holds nothing", |h| {
        offered(h, ra::USE)
    });
    runner(&s).cancel(new_job(&s, &before).unwrap().id);
    let id = send(&s, &machine);
    step_patiently(&mut h, "the start check", |_| {
        matches!(runner(&s).get(id).unwrap().state, JobState::Waiting(_))
    });
    pick_entry(&mut h, &entry, None);
    // The start check above can push the button out of sight.
    let held = |h: &mut AppHarness, why| {
        h.get_by_role_and_label(Role::Button, ra::USE)
            .scroll_to_me();
        h.run_plan();
        bar_dimmed(h, ra::USE) && card_says(h, ra::USE, why)
    };
    let mut wrong = Vec::new();
    if !held(&mut h, recall::WAITING_CHECK_WHY) {
        wrong.push("a job at its start check");
    }
    pick_entry(&mut h, "bee", None);
    if !card_says(&mut h, ra::RUN_AGAIN, ra::USE_LATER) {
        wrong.push("the way out of the older job");
    }
    pick_entry(&mut h, &entry, None);
    // Between its steps the job is on its way.
    runner(&s).start(id, Origin::User, false).unwrap();
    step_patiently(&mut h, "the check of step 2", |_| {
        let state = runner(&s).get(id).unwrap().state;
        matches!(state, JobState::Waiting(c) if c.step_index == 1)
    });
    h.run_plan();
    if !held(&mut h, recall::RUNNING_WHY) {
        wrong.push("a job between its steps");
    }
    runner(&s).stop(id);
    step_patiently(&mut h, "the button is back", |h| offered(h, ra::USE));
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// The project may be on a drive that does not answer: the look for it
/// holds neither the window nor the job's own data.
#[test]
fn a_drive_that_hangs_only_holds_use_these_settings() {
    let (dir, _) = fox_sent();
    let drive = SlowDisk::default();
    let slow = drive.clone();
    let mut h = next_start(
        &dir,
        Files {
            there: Arc::new(move |file| {
                slow.wait();
                file.exists()
            }),
            ..Files::default()
        },
    );
    show_jobs_now(&mut h);
    step_patiently(&mut h, "the plan", |h| {
        matches!(job_row(h, "Fox").source, Source::Stored(_))
    });
    for _ in 0..20 {
        h.step();
    }
    assert!(offered(&h, ra::RUN_AGAIN));
    assert!(bar_dimmed(&h, ra::USE));
    h.get_by_role_and_label(Role::Button, ra::USE).hover();
    h.step();
    h.step();
    h.get_by_label(ra::FILE_LOOKING);
    // Leaving and coming back asks no second time.
    app_mut(&mut h).ui.workspace = Workspace::Home;
    h.step();
    show_jobs_now(&mut h);
    assert_eq!(drive.asked.load(Ordering::SeqCst), 1);
    assert!(!drive.late.load(Ordering::SeqCst), "the window waited");
    drive.answer();
    step_patiently(&mut h, "the button", |h| offered(h, ra::USE));
}

#[test]
fn a_step_of_an_export_is_dimmed_with_why() {
    let (_d, s, mut h, _clock) = two_steps(|a| a);
    let out = s.lock().unwrap().config_dir.join("output");
    let export =
        common::held::add_machine(&s, "cricut-design-space-svg", "Design Space", Some(out));
    let entry = run_through(&s, &mut h, &export);
    pick_entry(&mut h, &entry, None);
    assert!(offered(&h, ra::RUN_AGAIN), "the whole job");
    pick_entry(&mut h, &entry, Some(1));
    for button in [ra::RUN_AGAIN.to_string(), run_in_panel("Step 2")] {
        assert!(bar_dimmed(&h, &button), "{button}");
        assert!(
            card_says(&mut h, &button, again::EXPORT_IS_ONE_FILE),
            "{button}"
        );
    }
}

#[test]
fn the_bar_is_dimmed_without_a_pick_and_on_a_live_job() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = next_start(&dir, Files::default());
    to_jobs(&mut h);
    assert!(bar_dimmed(&h, ra::RUN_AGAIN));
    assert!(card_says(&mut h, ra::RUN_AGAIN, bar::NOTHING_PICKED));
    let (_d, _s, mut h, _clock, _m) = waiting_window();
    assert!(bar_dimmed(&h, ra::RUN_AGAIN));
    assert!(card_says(&mut h, ra::RUN_AGAIN, tree::NOT_ENDED));
    assert_eq!(
        tree::NOT_ENDED,
        "This job is still on its way. Only a job that ended can run again."
    );
}

/// What the button does is said for a job and for a step, and for a
/// machine that moves and one that writes a file.
#[test]
fn the_card_says_what_runs_and_what_comes_first() {
    let mut wrong = Vec::new();
    for (knife, lasts) in [
        (
            true,
            "Nothing moves yet. On a roll it may miss the old lines.\nMakes one more of the same; your open design stays as it is. The start check comes first. On a roll the plotter can start elsewhere: to go over the lines twice, set more passes.",
        ),
        (
            false,
            "It writes a new file and replaces none.\nMakes one more of the same; your open design stays as it is.",
        ),
    ] {
        let (_d, s, mut h, _clock) = two_steps(|a| a);
        let machine = if knife {
            test_machine(&s)
        } else {
            s.lock().unwrap().machines.list[0].id.clone()
        };
        let entry = run_through(&s, &mut h, &machine);
        for (step, what) in [(None, "this job"), (Some(0), "only this step")] {
            pick_entry(&mut h, &entry, step);
            let card = format!("Puts {what} in the line again, as it was sent then. {lasts}");
            let row = run_in_panel(if step.is_none() { "Rect" } else { "Step 1" });
            for button in [ra::RUN_AGAIN, &row] {
                if !card_says(&mut h, button, &card) {
                    wrong.push(format!("{button}: {card}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_refused_repeat_is_an_error_toast_and_no_job() {
    let (dir, s, mut h, _clock) = two_steps(|a| a);
    let machine = test_machine(&s);
    let entry = run_through(&s, &mut h, &machine);
    pick_entry(&mut h, &entry, None);
    {
        let mut g = s.lock().unwrap();
        g.machines.list.retain(|m| m.id != machine);
        g.machines.save(dir.path()).unwrap();
    }
    let before = known(&s);
    press_bar(&mut h, ra::RUN_AGAIN);
    step_patiently(&mut h, "the refusal", |h| !error_toasts(h).is_empty());
    assert_eq!(error_toasts(&h), [MACHINE_GONE]);
    assert_eq!(known(&s), before);
    assert_eq!(app(&h).ui.jobs.running_again, None);
    let picked = app(&h).ui.jobs.picked.clone().unwrap();
    assert_eq!(picked.key, RowKey::Entry(entry), "the pick stays");
    assert!(offered(&h, ra::RUN_AGAIN), "nothing went into the line");
}

/// A crash over a file that somebody changed is a refusal like any other.
#[test]
fn a_crash_while_the_job_is_read_is_a_refusal() {
    let (_d, s, mut h, _clock) = two_steps(|mut a| {
        a.ui.jobs.kept.files.run = Arc::new(|_, _, _| panic!("crash"));
        a
    });
    let file_output = s.lock().unwrap().machines.list[0].id.clone();
    let entry = run_through(&s, &mut h, &file_output);
    pick_entry(&mut h, &entry, None);
    press_bar(&mut h, ra::RUN_AGAIN);
    step_patiently(&mut h, "the refusal", |h| !error_toasts(h).is_empty());
    assert_eq!(error_toasts(&h), [again::DAMAGED]);
    assert!(offered(&h, ra::RUN_AGAIN));
}

#[test]
fn a_repeated_job_has_no_save_offer_and_leaves_the_document_alone() {
    let (_d, s, mut h, clock) = two_steps(|a| a);
    let machine = test_machine(&s);
    let entry = run_through(&s, &mut h, &machine);
    // The design has changes nobody saved, and the offer is on.
    let offer = |p: &mut flatcraft_engine::prefs::Preferences| p.offer_save = true;
    s.lock().unwrap().update_prefs(offer).unwrap();
    s.lock().unwrap().prefs.developer = true;
    run(
        &s,
        "steps.apply",
        json!({ "steps": [{ "id": 1, "passes": 3 }] }),
    );
    let doc = || {
        let g = s.lock().unwrap();
        let d = g.doc();
        (
            serde_json::to_value(&d.document).unwrap(),
            (d.revision(), d.dirty, d.undo.undo_len(), d.last_sent_rev()),
        )
    };
    let before = doc();
    assert!(before.1.1, "unsaved changes");
    h.run_plan();
    pick_entry(&mut h, &entry, None);
    let old = known(&s);
    press_bar(&mut h, ra::RUN_AGAIN);
    step_patiently(&mut h, "the card", |h| {
        new_job(&s, &old).is_some_and(|j| app(h).ui.start_check.card(j.id).is_some())
    });
    let id = new_job(&s, &old).unwrap().id;
    let card = app(&h).ui.start_check.card(id).unwrap();
    assert!(card.offer.is_none(), "it offers to save");
    past_quiet(&mut h, &clock);
    runner(&s).start(id, Origin::User, false).unwrap();
    step_patiently(&mut h, "it is done", |h| {
        if matches!(runner(&s).get(id).unwrap().state, JobState::Waiting(_)) {
            let _ = runner(&s).start(id, Origin::User, false);
        }
        runner(&s).get(id).unwrap().state == JobState::Done && !app(h).sends.busy()
    });
    h.run_plan();
    assert!(doc() == before, "{:?}, before {:?}", doc().1, before.1);
    assert!(app(&h).ui.cut.sent_at.is_none(), "Send of the design rests");
}

/// "Use those" of the last good cut would change the open design, which a
/// repeated job does not follow.
#[test]
fn use_those_is_dimmed_on_a_repeated_job() {
    let (dir, s, mut h, _clock) = two_steps(|a| a);
    let machine = test_machine(&s);
    run(
        &s,
        "steps.apply",
        json!({ "steps": [{ "id": 1, "speed": 3, "force": 18, "passes": 1 }] }),
    );
    let entry = run_through(&s, &mut h, &machine);
    common::last_good::good_cut(dir.path(), "good", "test-machine", 14, 1, json!({}));
    pick_entry(&mut h, &entry, None);
    let old = known(&s);
    press_bar(&mut h, ra::RUN_AGAIN);
    step_patiently(&mut h, "the hint", |h| {
        new_job(&s, &old).is_some_and(|j| {
            let card = app(h).ui.start_check.card(j.id);
            card.is_some_and(|c| !c.recall.is_empty() && c.use_why.is_some())
        })
    });
    let id = new_job(&s, &old).unwrap().id;
    let card = app(&h).ui.start_check.card(id).unwrap();
    assert_eq!(card.use_why, Some(recall::AGAIN_WHY));
}

#[test]
fn a_repeated_file_job_that_needs_a_folder_opens_the_picker() {
    let (dir, s, mut h, _clock) = two_steps(|a| a);
    let first = dir.path().join("first");
    let picked = dir.path().join("picked");
    for d in [&first, &picked] {
        std::fs::create_dir_all(d).unwrap();
    }
    let spare =
        common::held::add_machine(&s, "file-output-gpgl-cameo2", "Spare", Some(first.clone()));
    let entry = run_through(&s, &mut h, &spare);
    pick_entry(&mut h, &entry, None);
    // Its folder is gone by now.
    std::fs::remove_dir_all(&first).unwrap();
    let picker = common::FakePicker::answering([picked.clone()]);
    app_mut(&mut h).files = Box::new(picker.clone());
    press_bar(&mut h, ra::RUN_AGAIN);
    step_patiently(&mut h, "the file is written", |h| {
        let row = app(h).ui.jobs.picked_row();
        row.is_some_and(|r| r.again_of.is_some() && r.end == tree::End::Done)
    });
    assert_eq!(*picker.kinds.lock().unwrap(), ["pick_folder"], "once");
    let row = app(&h).ui.jobs.picked_row().unwrap();
    assert!(row.file.as_ref().unwrap().starts_with(&picked));
    h.run_plan();
    assert_eq!(error_toasts(&h), [""; 0]);
}

/// The narrowest the panel gets by its edge, with every button an ended
/// job can have.
#[test]
fn the_buttons_fit_the_narrowest_jobs_panel() {
    let (_d, s, mut h, _clock) = two_steps(|a| a);
    let file_output = s.lock().unwrap().machines.list[0].id.clone();
    let entry = run_through(&s, &mut h, &file_output);
    pick_entry(&mut h, &entry, Some(1));
    let edge = |h: &AppHarness| app(h).ui.jobs.preview.rect.unwrap().right();
    // The edge a person drags is a few points right of the view.
    h.hover_at(egui::pos2(edge(&h) + 5.0, 500.0));
    h.step();
    h.drag_at(egui::pos2(edge(&h) + 5.0, 500.0));
    h.step();
    for x in [1200.0, 1300.0, 1395.0] {
        h.hover_at(egui::pos2(x, 500.0));
        h.step();
    }
    h.drop_at(egui::pos2(1395.0, 500.0));
    h.run_plan();
    let left = edge(&h);
    let show = flatcraft::ui::files::show_in_label();
    let mut wrong = Vec::new();
    let mut seen: Vec<egui::Rect> = Vec::new();
    for name in [jb::RATE, show, ra::USE, &run_in_panel("Step 2")] {
        let r = h.get_by_role_and_label(Role::Button, name).rect();
        if r.left() < left || r.right() > 1400.0 || seen.iter().any(|s| s.intersects(r.shrink(0.5)))
        {
            wrong.push(format!("{name}: {r:?}"));
        }
        seen.push(r);
    }
    assert!(wrong.is_empty(), "from {left}: {wrong:#?}");
}

// ------------------------------------------- run again on a changed machine

use flatcraft_engine::jobs::state::Check;

/// The transports of a machine that is calibrated again: today's preset
/// has its grid `shift` mm further right. The test machine ends each step
/// at once unless its steps are held.
#[derive(Clone)]
struct Shop {
    config_dir: std::path::PathBuf,
    shift: Arc<Mutex<f64>>,
    hold: common::held::Hold,
    /// How often a machine was opened: nothing is sent without that.
    opened: Arc<AtomicUsize>,
}

impl flatcraft_engine::jobs::TransportFactory for Shop {
    fn open(
        &self,
        machine: &flatcraft_engine::machines::Machine,
        profile: &flatcraft_device::PlotterProfile,
        folder: Option<flatcraft_engine::jobs::runner::OutputFolder>,
        estimate_s: f64,
    ) -> Result<Box<dyn flatcraft_device::Transport + Send>, flatcraft_device::TransportError> {
        self.opened.fetch_add(1, Ordering::SeqCst);
        self.hold.open(machine, profile, folder, estimate_s)
    }

    fn profile_now(&self, machine: &MachineId) -> Option<flatcraft_device::PlotterProfile> {
        let mut p = NoWait(self.config_dir.clone()).profile_now(machine)?;
        for m in &mut p.media {
            m.grid.origin_x_mm += *self.shift.lock().unwrap();
        }
        Some(p)
    }
}

/// A done job "Rect" of two steps in the log of a window on [`Shop`].
struct Bench {
    dir: tempfile::TempDir,
    s: SharedSession,
    h: AppHarness,
    clock: Clock,
    shop: Shop,
    /// Its log entry.
    entry: String,
    _go: common::held::LetGo,
}

/// Which machine the job of a [`Bench`] ran on.
#[derive(Clone, Copy, PartialEq)]
enum On {
    Plotter,
    FileOutput,
}

impl Bench {
    fn new(on: On) -> Self {
        Self::with(on, |_| {}, |a| a)
    }

    /// `before` changes the session before the job is sent.
    fn with(
        on: On,
        before: impl FnOnce(&SharedSession),
        setup: impl FnOnce(flatcraft::ui::FlatCraftApp) -> flatcraft::ui::FlatCraftApp,
    ) -> Self {
        let (dir, s, mut h, clock) = two_steps(setup);
        let shop = Shop {
            config_dir: dir.path().into(),
            shift: Arc::default(),
            hold: common::held::Hold::default(),
            opened: Arc::default(),
        };
        shop.hold.release();
        s.lock().unwrap().use_transports(Box::new(shop.clone()));
        let machine = match on {
            On::Plotter => test_machine(&s),
            On::FileOutput => s.lock().unwrap().machines.list[0].id.clone(),
        };
        before(&s);
        let entry = run_through(&s, &mut h, &machine);
        past_rest(&mut h, &clock);
        Self {
            dir,
            s,
            h,
            clock,
            _go: common::held::LetGo(shop.hold.clone()),
            shop,
            entry,
        }
    }

    /// The machine's grid now starts `mm` further right than then.
    fn calibrate(&self, mm: f64) {
        *self.shop.shift.lock().unwrap() = mm;
    }

    /// "Run it again" of the job, or of its `step`, up to the first frame
    /// of its card.
    fn again(&mut self, step: Option<usize>) -> JobId {
        let entry = self.entry.clone();
        pick_entry(&mut self.h, &entry, step);
        let before = known(&self.s);
        press_bar(&mut self.h, ra::RUN_AGAIN);
        step_patiently(&mut self.h, "the card", |h| {
            app(h).ui.jobs.running_again.is_none()
                && new_job(&self.s, &before)
                    .is_some_and(|j| app(h).ui.start_check.card(j.id).is_some())
        });
        self.h.run_plan();
        new_job(&self.s, &before).unwrap().id
    }

    /// The job run again on a machine calibrated 1.5 mm off, past the
    /// quiet moment of its card.
    fn changed(&mut self, step: Option<usize>) -> JobId {
        self.calibrate(1.5);
        let id = self.again(step);
        past_quiet(&mut self.h, &self.clock);
        id
    }

    fn state(&self, id: JobId) -> JobState {
        runner(&self.s).get(id).unwrap().state
    }

    /// The check job `id` waits at.
    fn check(&self, id: JobId) -> Check {
        match self.state(id) {
            JobState::Waiting(c) => c,
            other => panic!("it does not wait: {other:?}"),
        }
    }

    fn opened(&self) -> usize {
        self.shop.opened.load(Ordering::SeqCst)
    }

    /// Whether job `id` waits and goes on waiting, with nothing sent: the
    /// runner's own thread takes a start a little after the click.
    fn waits_on(&self, id: JobId) -> bool {
        let opened = self.opened();
        let until = std::time::Instant::now() + Duration::from_millis(400);
        while std::time::Instant::now() < until {
            if !matches!(self.state(id), JobState::Waiting(_)) || self.opened() != opened {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }

    /// Waits for a state of job `id`, without a frame.
    fn until(&self, what: &str, id: JobId, f: impl Fn(&JobState) -> bool) {
        let start = std::time::Instant::now();
        while !f(&self.state(id)) {
            assert!(start.elapsed() < PATIENCE, "{what}: {:?}", self.state(id));
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The middle of the button `label`, scrolled into view.
    fn button(&mut self, label: &str) -> egui::Pos2 {
        self.h
            .get_by_role_and_label(Role::Button, label)
            .scroll_to_me();
        self.h.run_plan();
        self.h
            .get_by_role_and_label(Role::Button, label)
            .rect()
            .center()
    }

    /// Whether hovering the button `label` shows `text`.
    fn says(&mut self, label: &str, text: &str) -> bool {
        self.button(label);
        card_says(&mut self.h, label, text)
    }

    fn has_button(&self, label: &str) -> bool {
        self.h
            .query_by_role_and_label(Role::Button, label)
            .is_some()
    }

    /// The preset changes to `mm` while the card of job `id` shows, and the
    /// runner finds out: it waits with other lines, which no frame showed.
    fn new_lines_behind_the_window(&self, id: JobId, mm: f64) {
        let c = self.check(id);
        self.calibrate(mm);
        runner(&self.s)
            .start_as_then(
                id,
                c.number,
                c.step_index,
                &c.reason,
                &c.changed_since,
                Origin::User,
            )
            .unwrap();
        self.until(
            "the new lines",
            id,
            |s| matches!(s, JobState::Waiting(now) if now.changed_since != c.changed_since),
        );
    }
}

/// The lines of the texts that name what is off by `mm`.
fn lands_off(mm: &str) -> String {
    format!("This job lands up to {mm} mm from where a new one would.")
}

#[test]
fn a_changed_machine_shows_its_lines_and_two_ways() {
    let mut b = Bench::new(On::Plotter);
    let id = b.changed(None);
    let lines = b.check(id).changed_since;
    assert!(lines.contains(&lands_off("1.5")), "{lines:?}");
    b.h.get_by_label(start_check::CHANGED);
    for line in &lines {
        b.h.get_by_label_contains(line);
    }
    assert!(b.says(start_check::AS_THEN, start_check::AS_THEN_CARD));
    assert!(b.says(start_check::USE_INSTEAD, start_check::USE_INSTEAD_CARD));
    assert!(card_says(
        &mut b.h,
        start_check::CHANGED,
        start_check::CHANGED_CARD
    ));
    for button in [start_check::AS_THEN, start_check::USE_INSTEAD] {
        assert!(!bar_dimmed(&b.h, button), "{button}");
    }
    assert!(!b.has_button("Start cutting"), "a plain start");
    // The rest of the check is as for any job.
    for line in ["Machine", "Mat", "Material", "Blade"] {
        b.h.get_by_role_and_label(Role::CheckBox, line);
    }
}

#[test]
fn run_it_as_then_starts_after_the_quiet_moment() {
    let mut b = Bench::new(On::Plotter);
    b.calibrate(1.5);
    let id = b.again(Some(0));
    let at = b.button(start_check::AS_THEN);
    *b.clock.lock().unwrap() += start_check::QUIET - Duration::from_millis(1);
    common::click_at(&mut b.h, at);
    assert!(b.waits_on(id), "started in its quiet moment");
    let before = b.opened();
    *b.clock.lock().unwrap() += Duration::from_millis(1);
    b.h.run_plan();
    common::double_click_at(&mut b.h, at);
    step_patiently(&mut b.h, "the job is done", |_| {
        b.shop.opened.load(Ordering::SeqCst) > before
            && runner(&b.s).get(id).unwrap().state == JobState::Done
    });
    assert_eq!(b.opened(), before + 1, "one start");
    assert_eq!(error_toasts(&b.h), [""; 0]);
}

/// The choice is made where the lines are, so the bar never starts such a
/// job, however its Start comes.
#[test]
fn the_bar_does_not_start_a_changed_job() {
    let mut b = Bench::new(On::Plotter);
    let id = b.changed(None);
    let mut wrong = Vec::new();
    if !bar_dimmed(&b.h, bar::START) || !card_says(&mut b.h, bar::START, bar::CHANGED_BAR) {
        wrong.push("open");
    }
    let key = app(&b.h).ui.start_check.card(id).unwrap().key();
    app_mut(&mut b.h).ui.start_check.start_from_bar(key);
    b.h.run_plan();
    if !b.waits_on(id) {
        wrong.push("a start of the bar went through");
    }
    let at = b.button(start_check::NOT_NOW);
    common::click_at(&mut b.h, at);
    assert!(app(&b.h).ui.start_check.folded(id));
    if bar::start_why(app(&b.h)).as_deref() != Some(bar::CHANGED_BAR) {
        wrong.push("folded");
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// Presses and lets go of `keys` in one frame.
fn keys_in_one_frame(h: &mut AppHarness, keys: &[egui::Key]) {
    for key in keys {
        for pressed in [true, false] {
            h.input_mut().events.push(egui::Event::Key {
                key: *key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
        }
    }
    h.step();
}

fn as_then_focused(h: &AppHarness) -> bool {
    h.query_by_role_and_label(Role::Button, start_check::AS_THEN)
        .is_some_and(|b| b.accesskit_node().is_focused())
}

/// Tabs, one frame each, until "Run it as then" has the focus.
fn tab_to_as_then(h: &mut AppHarness) -> bool {
    for _ in 0..80 {
        if as_then_focused(h) {
            return true;
        }
        keys_in_one_frame(h, &[egui::Key::Tab]);
        h.run_plan();
    }
    false
}

#[test]
fn keyboard_start_reaches_as_then_under_the_same_guard() {
    let mut b = Bench::new(On::Plotter);
    b.calibrate(1.5);
    let id = b.again(Some(0));
    let mut wrong = Vec::new();
    // Without the preference no key reaches it.
    past_quiet(&mut b.h, &b.clock);
    if tab_to_as_then(&mut b.h) {
        wrong.push("reached without the preference");
    }
    b.s.lock().unwrap().prefs.keyboard_start = true;
    // Shown again, the card is quiet.
    app_mut(&mut b.h).ui.workspace = Workspace::Home;
    b.h.run_plan();
    to_jobs(&mut b.h);
    if tab_to_as_then(&mut b.h) {
        wrong.push("reached in the quiet moment");
    }
    past_quiet(&mut b.h, &b.clock);
    if !tab_to_as_then(&mut b.h) {
        wrong.push("never reached");
    }
    keys_in_one_frame(&mut b.h, &[egui::Key::Tab, egui::Key::Enter]);
    b.h.run_plan();
    if !b.waits_on(id) {
        wrong.push("Tab and Enter in one frame");
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    // That Enter may have picked the row after the card, and Tab reaches
    // only the picked job's start.
    app_mut(&mut b.h).ui.jobs.picked = Some(Pick::new(RowKey::Job(id), None));
    b.h.run_plan();
    assert!(tab_to_as_then(&mut b.h));
    keys_in_one_frame(&mut b.h, &[egui::Key::Enter]);
    step_patiently(&mut b.h, "Enter starts it", |_| {
        runner(&b.s).get(id).unwrap().state == JobState::Done
    });
}

/// A press and a release at `at` in one frame.
fn click_in_one_frame(h: &mut AppHarness, at: egui::Pos2) {
    h.input_mut().events.push(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.step();
}

/// Whatever was meant for the card with the old lines starts nothing on
/// the one with the new.
#[test]
fn new_lines_make_a_new_card() {
    let mut wrong = Vec::new();
    for what in ["a click", "a press held over", "a focus", "a folded card"] {
        let mut b = Bench::new(On::Plotter);
        b.s.lock().unwrap().prefs.keyboard_start = true;
        let id = b.changed(Some(0));
        b.h.get_by_role_and_label(Role::CheckBox, "Machine")
            .scroll_to_me();
        b.h.run_plan();
        b.h.get_by_role_and_label(Role::CheckBox, "Machine").click();
        b.h.run_plan();
        let key = app(&b.h).ui.start_check.card(id).unwrap().key();
        assert!(app(&b.h).ui.start_check.card(id).unwrap().ticked[0]);
        let at = b.button(start_check::AS_THEN);
        match what {
            "a click" => {
                b.new_lines_behind_the_window(id, 2.5);
                click_in_one_frame(&mut b.h, at);
            }
            "a press held over" => {
                b.h.drag_at(at);
                b.h.step();
                b.new_lines_behind_the_window(id, 2.5);
                // The frame of the new card, and the end of its quiet
                // moment before the finger lifts.
                b.h.step();
                *b.clock.lock().unwrap() += start_check::QUIET + Duration::from_millis(1);
                b.h.drop_at(at);
                b.h.step();
            }
            "a focus" => {
                assert!(tab_to_as_then(&mut b.h));
                b.new_lines_behind_the_window(id, 2.5);
                keys_in_one_frame(&mut b.h, &[egui::Key::Enter]);
                if as_then_focused(&b.h) {
                    wrong.push(format!("{what}: it stays"));
                }
            }
            _ => {
                let fold = b.button(start_check::NOT_NOW);
                common::click_at(&mut b.h, fold);
                assert!(app(&b.h).ui.start_check.folded(id));
                b.new_lines_behind_the_window(id, 2.5);
            }
        }
        if !b.waits_on(id) {
            wrong.push(format!("{what}: it started"));
            continue;
        }
        b.h.run_plan();
        let sc = &app(&b.h).ui.start_check;
        let card = sc.card(id).unwrap();
        assert_eq!(card.key(), key, "{what}: the same check otherwise");
        if card.check.changed_since != b.check(id).changed_since {
            wrong.push(format!("{what}: it shows {:?}", card.check.changed_since));
        }
        if card.ticked != [false; 4] {
            wrong.push(format!("{what}: the ticks stay"));
        }
        if sc.folded(id) {
            wrong.push(format!("{what}: it stays folded"));
        }
        if what != "a press held over" && !sc.quiet(id, *b.clock.lock().unwrap()) {
            wrong.push(format!("{what}: it is not quiet"));
        }
        if b.h.query_by_label_contains(&lands_off("2.5")).is_none() {
            wrong.push(format!("{what}: the new line is not there"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn use_these_settings_instead_cancels_and_opens_the_design() {
    let mut wrong = Vec::new();
    for open in [true, false] {
        let mut b = Bench::new(On::Plotter);
        // The design moved on since: three passes, one then.
        run(
            &b.s,
            "steps.apply",
            json!({ "steps": [{ "id": 1, "passes": 3 }] }),
        );
        let file = b.dir.path().join("Rect.flatcraft");
        run(&b.s, "project.save", json!({ "path": file }));
        if !open {
            let doc = b.s.lock().unwrap().doc().id();
            run(&b.s, "document.close", json!({ "doc_id": doc }));
            b.h.run_plan();
        }
        b.calibrate(1.5);
        let id = b.again(None);
        let (opened, logged) = (b.opened(), cutlog::read(b.dir.path()).entries.len());
        let at = b.button(start_check::USE_INSTEAD);
        common::click_at(&mut b.h, at);
        if !matches!(b.state(id), JobState::Waiting(_)) {
            wrong.push(format!("open {open}: not quiet"));
            continue;
        }
        past_quiet(&mut b.h, &b.clock);
        common::click_at(&mut b.h, at);
        if b.state(id) != JobState::Cancelled {
            wrong.push(format!("open {open}: {:?}", b.state(id)));
            continue;
        }
        step_patiently(&mut b.h, "the settings", |h| {
            let used = jn::used("Rect");
            app(h).ui.toasts.iter().any(|t| t.text == used)
        });
        let passes = {
            let g = b.s.lock().unwrap();
            assert_eq!(g.doc().path.as_deref(), Some(&*file));
            g.doc().document.job.steps[0].passes
        };
        let ui = &app(&b.h).ui;
        let picked = ui.jobs.picked.as_ref().map(|p| p.key.clone());
        let got = (
            passes.unwrap_or(1),
            ui.workspace,
            ui.start_check.card(id).is_none(),
            picked,
            b.opened(),
            cutlog::read(b.dir.path()).entries.len(),
            (error_toasts(&b.h), undo_of(&b.h, &jn::used("Rect"))),
        );
        let want = (
            1,
            Workspace::Prepare,
            true,
            Some(RowKey::Entry(b.entry.clone())),
            opened,
            logged,
            (Vec::new(), Some(true)),
        );
        if got != want {
            wrong.push(format!("open {open}: {got:?}"));
        }
        // Back in Jobs the pick is still not on the job that is gone.
        to_jobs(&mut b.h);
        if app(&b.h).ui.jobs.picks(id) {
            wrong.push(format!("open {open}: the pick is on the cancelled job"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// An agent closes a tab and makes a design of its own while the file
/// opens: the settings go on neither, from both buttons.
#[test]
fn settings_never_go_on_an_agents_new_design() {
    use flatcraft::ui::long;
    /// Right behind each long command, before the window takes its reply:
    /// closes the first tab and makes a design with a square.
    fn agent_steps_in(h: &mut AppHarness, s: &SharedSession) {
        common::import_square(s);
        let first = s.lock().unwrap().doc().id();
        app_mut(h).long.set_runner(move |s, work| {
            let done = long::run(s, work);
            let close = json!({ "doc_id": first, "discard_changes": true });
            run(s, "document.close", close);
            run(s, "document.new", json!({}));
            common::import_square(s);
            done
        });
    }
    let untouched = |s: &SharedSession| {
        let g = s.lock().unwrap();
        let step = &g.doc().document.job.steps[0];
        g.docs.len() == 2 && g.doc().path.is_none() && step.speed.is_none()
    };
    // The button in Jobs.
    let dir = tempfile::tempdir().unwrap();
    old_entry(&dir, Some(bee_file(&dir)));
    let mut h = next_start(&dir, Files::default());
    to_jobs(&mut h);
    let s = app(&h).session.clone();
    agent_steps_in(&mut h, &s);
    press_bar(&mut h, ra::USE);
    step_patiently(&mut h, "the open", |h| !app(h).long.busy());
    assert!(untouched(&s), "{:?}", app(&h).ui.toasts);
    assert_eq!(undo_of(&h, &jn::used("Bee")), None);
    // "Use these settings instead".
    let mut b = Bench::new(On::Plotter);
    let doc = b.s.lock().unwrap().doc().id();
    let close = json!({ "doc_id": doc, "discard_changes": true });
    run(&b.s, "document.close", close);
    b.changed(None);
    step_patiently(&mut b.h, "the disk's answer", |h| {
        !app(h).ui.jobs.kept.looking()
    });
    agent_steps_in(&mut b.h, &b.s);
    b.h.run_plan();
    let at = b.button(start_check::USE_INSTEAD);
    common::click_at(&mut b.h, at);
    step_patiently(&mut b.h, "the open", |h| !app(h).long.busy());
    assert!(untouched(&b.s), "{:?}", app(&b.h).ui.toasts);
    assert_eq!(undo_of(&b.h, &jn::used("Rect")), None);
}

/// The file goes after the last look at it: the open finds out, and says
/// it like the dimmed button does.
#[test]
fn a_file_that_goes_after_the_look_is_said_in_plain_words() {
    let mut b = Bench::new(On::Plotter);
    let doc = b.s.lock().unwrap().doc().id();
    let close = json!({ "doc_id": doc, "discard_changes": true });
    run(&b.s, "document.close", close);
    let id = b.changed(None);
    step_patiently(&mut b.h, "the disk's answer", |h| {
        !app(h).ui.jobs.kept.looking()
    });
    b.h.run_plan();
    assert!(!bar_dimmed(&b.h, start_check::USE_INSTEAD));
    let at = b.button(start_check::USE_INSTEAD);
    std::fs::remove_file(b.dir.path().join("Rect.flatcraft")).unwrap();
    common::click_at(&mut b.h, at);
    step_patiently(&mut b.h, "what came of it", |h| !error_toasts(h).is_empty());
    assert_eq!(error_toasts(&b.h), [ra::FILE_GONE]);
    assert_eq!(b.state(id), JobState::Cancelled);
}

/// The design is open: its settings can go back though its file is gone.
#[test]
fn the_other_way_works_on_an_open_design_whose_file_is_gone() {
    let mut b = Bench::new(On::Plotter);
    std::fs::remove_file(b.dir.path().join("Rect.flatcraft")).unwrap();
    let id = b.changed(None);
    step_patiently(&mut b.h, "the disk's answer", |h| {
        !app(h).ui.jobs.kept.looking()
    });
    b.h.run_plan();
    assert!(!bar_dimmed(&b.h, start_check::USE_INSTEAD));
    let at = b.button(start_check::USE_INSTEAD);
    common::click_at(&mut b.h, at);
    b.h.run_plan();
    assert_eq!(b.state(id), JobState::Cancelled);
    assert!(error_toasts(&b.h).is_empty(), "{:?}", error_toasts(&b.h));
    assert_eq!(app(&b.h).ui.workspace, Workspace::Prepare);
}

/// Dimmed with the reason of "Use these settings", and a click on it does
/// not take the job out of the line.
#[test]
fn without_a_file_the_other_way_is_dimmed_with_why() {
    let mut wrong = Vec::new();
    for (what, why) in [
        ("never saved", ra::NEVER_SAVED_INSTEAD),
        ("moved", ra::FILE_GONE_INSTEAD),
        ("removed from the journal", ra::NOT_LOGGED),
        ("a job of the design waits", recall::WAITING_CHECK_WHY),
    ] {
        let mut b = Bench::with(
            On::Plotter,
            |s| {
                if what == "never saved" {
                    s.lock().unwrap().doc_mut().path = None;
                }
            },
            |a| a,
        );
        let file = b.dir.path().join("Rect.flatcraft");
        match what {
            "moved" => {
                std::fs::rename(&file, b.dir.path().join("Other.flatcraft")).unwrap();
                // Open, it would need no file.
                let doc = b.s.lock().unwrap().doc().id();
                let close = json!({ "doc_id": doc, "discard_changes": true });
                run(&b.s, "document.close", close);
            }
            "a job of the design waits" => {
                let other = common::held::add_machine(&b.s, "test-machine", "Other", None);
                let id = send(&b.s, &other);
                step_patiently(&mut b.h, "the design's own job", |h| {
                    app(h).ui.start_check.card(id).is_some()
                });
            }
            _ => {}
        }
        let id = b.changed(None);
        if what == "removed from the journal" {
            let entry = b.entry.clone();
            b.s.lock().unwrap().remove_cut_entries(&[entry]).unwrap();
            b.h.run_plan();
        }
        let card = |h: &AppHarness| -> Option<egui::Pos2> {
            let mut all = h.query_all_by_role_and_label(Role::Button, start_check::USE_INSTEAD);
            all.next().map(|b| b.rect().center())
        };
        if card(&b.h).is_none() {
            wrong.push(format!("{what}: no button"));
            continue;
        }
        step_patiently(&mut b.h, "the disk's answer", |h| {
            !app(h).ui.jobs.kept.looking()
        });
        b.h.run_plan();
        let at = b.button(start_check::USE_INSTEAD);
        if !bar_dimmed(&b.h, start_check::USE_INSTEAD) || !b.says(start_check::USE_INSTEAD, why) {
            wrong.push(format!("{what}: active, or another reason"));
        }
        if bar_dimmed(&b.h, start_check::AS_THEN) {
            wrong.push(format!("{what}: no way at all"));
        }
        common::click_at(&mut b.h, at);
        if !matches!(b.state(id), JobState::Waiting(_)) {
            wrong.push(format!("{what}: {:?}", b.state(id)));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The project may be on a drive that does not answer.
#[test]
fn a_drive_that_hangs_only_holds_the_other_way() {
    let drive = SlowDisk::default();
    let mut b = Bench::new(On::Plotter);
    // Open, the design would need no file.
    let doc = b.s.lock().unwrap().doc().id();
    let close = json!({ "doc_id": doc, "discard_changes": true });
    run(&b.s, "document.close", close);
    let slow = drive.clone();
    app_mut(&mut b.h).ui.jobs.kept.files.there = Arc::new(move |file| {
        slow.wait();
        file.exists()
    });
    b.calibrate(1.5);
    let id = unlocked::run_again(&b.s, &b.entry, None).unwrap();
    step_patiently(&mut b.h, "the card", |h| {
        app(h).ui.start_check.card(id).is_some()
    });
    for _ in 0..5 {
        b.h.step();
    }
    let dimmed = |h: &AppHarness, label: &str| {
        let button = h.query_by_role_and_label(Role::Button, label);
        button.map(|b| b.accesskit_node().is_disabled())
    };
    assert_eq!(dimmed(&b.h, start_check::USE_INSTEAD), Some(true));
    assert_eq!(dimmed(&b.h, start_check::AS_THEN), Some(false));
    assert!(!drive.late.load(Ordering::SeqCst), "the window waited");
    drive.answer();
    step_patiently(&mut b.h, "the button", |h| {
        dimmed(h, start_check::USE_INSTEAD) == Some(false)
    });
}

/// At a resume the runner refuses the go in the click itself, and the
/// window shows another card for the same check at once: the second click
/// of a double click lands on that one, unread.
#[test]
fn new_lines_at_a_resume_make_a_quiet_card() {
    let mut wrong = Vec::new();
    for (what, before) in [("a plain card", 0.0), ("a changed card", 1.5)] {
        let mut b = Bench::new(On::Plotter);
        let id = b.again(None);
        past_quiet(&mut b.h, &b.clock);
        b.shop.hold.hold_again();
        common::jobs::press(&mut b.h, "Start cutting");
        step_patiently(
            &mut b.h,
            "step 1 runs",
            |_| matches!(runner(&b.s).get(id).unwrap().state, JobState::Running { progress, .. } if progress > 0.4),
        );
        runner(&b.s).pause(id);
        b.until("the pause", id, |s| matches!(s, JobState::Paused { .. }));
        b.calibrate(before);
        runner(&b.s).resume(id).unwrap();
        step_patiently(&mut b.h, "the card", |h| {
            app(h).ui.start_check.card(id).is_some()
        });
        assert_eq!(b.check(id).changed_since.is_empty(), before == 0.0);
        past_quiet(&mut b.h, &b.clock);
        let tick = |h: &AppHarness| {
            h.get_by_role_and_label(Role::CheckBox, "Machine")
                .rect()
                .center()
        };
        b.h.get_by_role_and_label(Role::CheckBox, "Machine")
            .scroll_to_me();
        b.h.run_plan();
        let at = tick(&b.h);
        common::click_at(&mut b.h, at);
        assert!(app(&b.h).ui.start_check.card(id).unwrap().ticked[0]);
        let at = b.button(&start_check::start_label(&b.check(id)));
        b.calibrate(2.5);
        click_in_one_frame(&mut b.h, at);
        b.h.step();
        let (sc, now) = (&app(&b.h).ui.start_check, *b.clock.lock().unwrap());
        let card = sc.card(id).unwrap();
        if card.check.changed_since != b.check(id).changed_since {
            wrong.push(format!("{what}: it shows {:?}", card.check.changed_since));
        }
        if card.ticked != [false; 4] {
            wrong.push(format!("{what}: the ticks stay"));
        }
        if !sc.quiet(id, now) {
            wrong.push(format!("{what}: it is not quiet"));
        }
        if b.h.query_by_label_contains(&lands_off("2.5")).is_none() {
            wrong.push(format!("{what}: the new line is not there"));
        }
        let at = b.button(start_check::AS_THEN);
        click_in_one_frame(&mut b.h, at);
        if !b.waits_on(id) {
            wrong.push(format!("{what}: the second click started it"));
        }
        b.shop.hold.release();
        runner(&b.s).stop(id);
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A card can be there before a frame drew it. [`past_quiet`] draws it
/// first; else the clock stands still in its quiet moment for ever.
#[test]
fn past_quiet_is_past_it_for_a_card_not_drawn_yet() {
    let (_d, s, mut h, clock) = two_steps(|a| a);
    let id = send(&s, &test_machine(&s));
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    step_patiently(&mut h, "the card", |h| {
        app(h).ui.start_check.card(id).is_some()
    });
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    past_quiet(&mut h, &clock);
    let now = *clock.lock().unwrap();
    assert!(!app(&h).ui.start_check.quiet(id, now));
}

/// Before a later step and at a resume a part of the job ran, so only the
/// rest can run as then, or the job stops.
#[test]
fn once_a_part_ran_only_the_rest_can_run_as_then() {
    let mut wrong = Vec::new();
    for paused in [false, true] {
        let mut b = Bench::new(On::Plotter);
        let id = b.again(None);
        past_quiet(&mut b.h, &b.clock);
        b.shop.hold.hold_again();
        common::jobs::press(&mut b.h, "Start cutting");
        step_patiently(
            &mut b.h,
            "step 1 runs",
            |_| matches!(runner(&b.s).get(id).unwrap().state, JobState::Running { progress, .. } if progress > 0.4),
        );
        if paused {
            runner(&b.s).pause(id);
            b.until("the pause", id, |s| matches!(s, JobState::Paused { .. }));
            b.calibrate(1.5);
            runner(&b.s).resume(id).unwrap();
        } else {
            b.calibrate(1.5);
            b.shop.hold.release();
        }
        step_patiently(&mut b.h, "the card", |h| {
            let card = app(h).ui.start_check.card(id);
            card.is_some_and(|c| !c.check.changed_since.is_empty())
        });
        past_quiet(&mut b.h, &b.clock);
        let c = b.check(id);
        let reason = if paused {
            CheckReason::Resume
        } else {
            CheckReason::NextStep
        };
        assert_eq!(c.reason, reason);
        if !b.has_button(start_check::AS_THEN) || !b.has_button(start_check::USE_INSTEAD) {
            wrong.push(format!("paused {paused}: no buttons"));
            continue;
        }
        b.button(start_check::STOP_JOB);
        if !bar_dimmed(&b.h, start_check::USE_INSTEAD)
            || !b.says(start_check::USE_INSTEAD, start_check::USE_LATE_WHY)
        {
            wrong.push(format!("paused {paused}: the other way is there"));
        }
        if !card_says(&mut b.h, bar::START, bar::CHANGED_BAR) {
            wrong.push(format!("paused {paused}: the bar"));
        }
        b.shop.hold.release();
        let at = b.button(start_check::AS_THEN);
        common::click_at(&mut b.h, at);
        b.until("the rest runs", id, |s| *s != JobState::Waiting(c.clone()));
        if !error_toasts(&b.h).is_empty() {
            wrong.push(format!("paused {paused}: {:?}", error_toasts(&b.h)));
        }
        runner(&b.s).stop(id);
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_changed_file_job_has_a_card_without_a_mat() {
    let mut b = Bench::new(On::FileOutput);
    let id = b.changed(None);
    b.h.get_by_label(start_check::CHANGED);
    b.h.get_by_label_contains(&lands_off("1.5"));
    for button in [
        start_check::NOT_NOW,
        start_check::AS_THEN,
        start_check::USE_INSTEAD,
    ] {
        assert!(!bar_dimmed(&b.h, button), "{button}");
    }
    let mut wrong = Vec::new();
    let model = b.check(id).model;
    for text in ["File Output", &model] {
        if b.h.query_by_label(text).is_none() {
            wrong.push(text);
        }
    }
    for line in ["Machine", "Mat", "Material", "Blade", "Pen"] {
        if b.h.query_by_role_and_label(Role::CheckBox, line).is_some() {
            wrong.push(line);
        }
    }
    for text in [
        start_check::LEAD,
        start_check::DO_THIS_NOW,
        start_check::BLADE_SUB,
        start_check::DRAWING_NAME,
        start_check::FOOTER,
    ] {
        if b.h.query_by_label(text).is_some() {
            wrong.push(text);
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    let at = b.button(start_check::AS_THEN);
    common::click_at(&mut b.h, at);
    step_patiently(&mut b.h, "the file is written", |_| {
        let j = runner(&b.s).get(id).unwrap();
        j.state == JobState::Done && !j.files.is_empty()
    });
}

#[test]
fn an_unchanged_repeat_has_the_usual_card() {
    let mut b = Bench::new(On::Plotter);
    let id = b.again(Some(0));
    past_quiet(&mut b.h, &b.clock);
    assert!(b.h.query_by_label(start_check::CHANGED).is_none());
    for button in [start_check::AS_THEN, start_check::USE_INSTEAD] {
        assert!(!b.has_button(button), "{button}");
    }
    assert!(!bar_dimmed(&b.h, bar::START));
    let at = b.button("Start cutting");
    common::click_at(&mut b.h, at);
    step_patiently(&mut b.h, "it is done", |_| {
        runner(&b.s).get(id).unwrap().state == JobState::Done
    });
}

/// What is wrong when `lines` are not one text each, in their order, with
/// a gap between them.
fn lines_apart(h: &AppHarness, lines: &[String], place: &str) -> Vec<String> {
    let mut wrong = Vec::new();
    let mut above = f32::MIN;
    for line in lines {
        let Some(text) = h.query_by_label(line) else {
            wrong.push(format!("{place}: no line of its own: {line}"));
            continue;
        };
        if text.rect().top() < above + flatcraft::ui::metrics::SPACE_8 - 0.5 {
            wrong.push(format!("{place}: no gap above: {line}"));
        }
        above = text.rect().bottom();
    }
    wrong
}

/// Every button of the card stays whole in the narrowest Jobs panel, and
/// what changed stands apart line by line there too.
#[test]
fn the_card_of_a_changed_job_fits_the_narrowest_jobs_panel() {
    let mut b = Bench::new(On::Plotter);
    let id = b.changed(None);
    let lines = b.check(id).changed_since;
    assert!(lines.len() > 1, "{lines:?}");
    let mut wrong = lines_apart(&b.h, &lines, "as it opens");
    let edge = |h: &AppHarness| app(h).ui.jobs.preview.rect.unwrap().right();
    let at = |x: f32| egui::pos2(x, 850.0);
    // The edge a person drags is a few points right of the view.
    let from = edge(&b.h) + 5.0;
    b.h.hover_at(at(from));
    b.h.step();
    b.h.drag_at(at(from));
    b.h.step();
    for x in [1200.0, 1300.0, 1395.0] {
        b.h.hover_at(at(x));
        b.h.step();
    }
    b.h.drop_at(at(1395.0));
    b.h.run_plan();
    let left = edge(&b.h);
    assert!(left > 1150.0, "the panel is narrow: {left}");
    wrong.extend(lines_apart(&b.h, &lines, "narrow"));
    for name in [
        start_check::USE_INSTEAD,
        start_check::NOT_NOW,
        start_check::AS_THEN,
    ] {
        let r = b.h.get_by_role_and_label(Role::Button, name).rect();
        if r.left() < left || r.right() > 1400.0 {
            wrong.push(format!("{name}: {r:?}"));
        }
    }
    assert!(wrong.is_empty(), "from {left}: {wrong:#?}");
}

/// What changed and the button that runs the job as then are on the screen
/// together in the smallest window, without scrolling.
#[test]
fn what_changed_shows_with_run_it_as_then_in_the_smallest_window() {
    let mut b = Bench::new(On::Plotter);
    b.h.set_size(flatcraft::ui::MIN_WINDOW.into());
    b.h.run_plan();
    let id = b.changed(None);
    let screen = b.h.ctx.content_rect();
    let start =
        b.h.get_by_role_and_label(Role::Button, start_check::AS_THEN);
    let start = start.rect();
    assert!(screen.contains_rect(start), "{start:?}");
    for line in b.check(id).changed_since {
        let r = b.h.get_by_label(&line).rect();
        assert!(r.bottom() < start.top(), "{line}: {r:?} over {start:?}");
    }
}

/// The preset "vs-cutter": a test machine that speaks HPGL and sends
/// `VS` `speed`. The session reads it at once.
fn vs_preset(s: &SharedSession, speed: u16) {
    let mut s = s.lock().unwrap();
    let presets = s.config_dir.join("profiles").join("plotters");
    std::fs::create_dir_all(&presets).unwrap();
    let text = format!(
        "id = \"vs-cutter\"\nname = \"VS cutter\"\ninherits = \"test-machine\"\nunits_per_mm = 40.0\nknife_compensation = \"None\"\nprotocol = {{ Hpgl = {{ variant = \"Plain\", speed = {speed} }} }}\n"
    );
    std::fs::write(presets.join("vs-cutter.toml"), text).unwrap();
    s.profiles.reload().unwrap();
    s.profiles.plotter("vs-cutter").unwrap();
}

/// The bytes of a repeated job carry the speed of the preset of then: the
/// two cards beside each other both read that one, not today's.
#[test]
fn both_cards_of_a_repeated_hpgl_job_say_the_speed_it_sends() {
    use flatcraft::ui::recall::HEADING;
    for (good, line) in [(10, None), (20, Some("Speed 10 (last good: 20)"))] {
        let mut b = Bench::with(
            On::Plotter,
            |s| {
                vs_preset(s, 10);
                let mut g = s.lock().unwrap();
                let test = g.machines.list.iter_mut();
                let test = test.last().unwrap();
                assert_eq!(test.profile_id, "test-machine");
                test.profile_id = "vs-cutter".into();
                let dir = g.config_dir.clone();
                g.machines.save(&dir).unwrap();
                drop(g);
                run(s, "job.set_plotter", json!({ "id": "vs-cutter" }));
            },
            |a| a,
        );
        let hpgl = json!({ "language": "hpgl", "hpgl_speed": good });
        common::last_good::good_cut(b.dir.path(), "good", "vs-cutter", 14, 1, hpgl);
        vs_preset(&b.s, 30);
        let id = b.again(None);
        past_quiet(&mut b.h, &b.clock);
        let sends = "The preset's speed was 10 and is 30 now. This job still sends 10.";
        assert_eq!(b.check(id).changed_since, [sends]);
        b.h.get_by_label_contains(sends);
        let speeds: Vec<String> =
            b.h.query_all_by_label_contains("(last good: ")
                .filter_map(|n| n.accesskit_node().label().or(n.accesskit_node().value()))
                .collect();
        assert!(!speeds.iter().any(|l| l.contains("30")), "{speeds:?}");
        match line {
            Some(line) => assert!(speeds.iter().any(|l| l.contains(line)), "{speeds:?}"),
            None => {
                assert!(speeds.is_empty(), "nothing differs: {speeds:?}");
                assert!(b.h.query_by_label(HEADING).is_none());
            }
        }
    }
}

/// A file that opens but does not say one thing never runs. The read of
/// the pick finds out, so the button dims before a click is refused.
#[test]
fn a_file_that_contradicts_itself_dims_run_it_again() {
    let (dir, s, h) = fox_window(|a| a);
    drop(h);
    let id = cutlog::read(dir.path()).entries[0].id.clone();
    let sent = runner(&s).jobs().last().unwrap().id;
    let mut job = (*runner(&s).frozen(sent).unwrap()).clone();
    job.mat = "Another mat".into();
    let logged = stored::Logged {
        entry_id: &id,
        machine_name: "File Output",
        document: "Fox",
        path: None,
        unsaved_changes: false,
    };
    std::fs::remove_file(stored::path(dir.path(), &id).unwrap()).unwrap();
    stored::write(dir.path(), &job, &logged).unwrap();
    assert_eq!(stored::look(dir.path(), &id), Ok(()), "a look sees nothing");
    assert!(stored::read(dir.path(), &id).is_ok(), "it can be read");
    let mut h = next_start(&dir, Files::default());
    to_jobs(&mut h);
    assert_eq!(job_row(&h, "Fox").can_run, no(Unusable::Damaged));
    assert!(bar_dimmed(&h, ra::RUN_AGAIN));
    let why = again::whats_wrong(Unusable::Damaged);
    assert!(card_says(&mut h, ra::RUN_AGAIN, why));
}

// -------------------------------------------- another tool, another check

impl Bench {
    /// Another blade goes into the machine while the card of job `id`
    /// shows, and the runner finds out by a start from elsewhere: it asks
    /// again, which no frame showed.
    fn new_tool_behind_the_window(&self, id: JobId, tool: &str) {
        let c = self.check(id);
        let machine = runner(&self.s).get(id).unwrap().machine;
        self.s.lock().unwrap().put_tool_in(&machine, tool).unwrap();
        runner(&self.s).start(id, Origin::User, false).unwrap();
        self.until(
            "the new check",
            id,
            |s| matches!(s, JobState::Waiting(now) if now.hand_actions != c.hand_actions),
        );
    }
}

/// Whatever was meant for the card of before starts nothing once another
/// tool is in the machine: the new card asks to take it out.
#[test]
fn another_tool_makes_a_new_card() {
    use flatcraft_engine::machine_tools::NewTool;
    const SWAP: &str = "Take out the Wide";
    let focused = |h: &AppHarness| {
        h.query_by_role_and_label(Role::Button, "Start cutting")
            .is_some_and(|b| b.accesskit_node().is_focused())
    };
    let mut wrong = Vec::new();
    for what in ["a click", "a press held over", "a focus", "a folded card"] {
        let mut wide = String::new();
        let mut b = Bench::with(
            On::Plotter,
            |s| {
                let mut s = s.lock().unwrap();
                let m = s.machines.for_profile("test-machine").unwrap().id.clone();
                let new = NewTool::Blade {
                    numbered_cap: false,
                    angle_deg: 60.0,
                    offset_mm: 0.38,
                    name: "Wide".into(),
                };
                wide = s.add_tool(&m, new, Some(45.0)).unwrap();
            },
            |a| a,
        );
        b.s.lock().unwrap().prefs.keyboard_start = true;
        let id = b.again(Some(0));
        past_quiet(&mut b.h, &b.clock);
        b.button("Start cutting");
        let tick = b.h.get_by_role_and_label(Role::CheckBox, "Machine");
        tick.scroll_to_me();
        b.h.run_plan();
        b.h.get_by_role_and_label(Role::CheckBox, "Machine").click();
        b.h.run_plan();
        assert!(app(&b.h).ui.start_check.card(id).unwrap().ticked[0]);
        let at = b.button("Start cutting");
        match what {
            "a click" => {
                b.new_tool_behind_the_window(id, &wide);
                click_in_one_frame(&mut b.h, at);
            }
            "a press held over" => {
                b.h.drag_at(at);
                b.h.step();
                b.new_tool_behind_the_window(id, &wide);
                b.h.step();
                *b.clock.lock().unwrap() += start_check::QUIET + Duration::from_millis(1);
                b.h.drop_at(at);
                b.h.step();
            }
            "a focus" => {
                for _ in 0..80 {
                    if !focused(&b.h) {
                        keys_in_one_frame(&mut b.h, &[egui::Key::Tab]);
                        b.h.run_plan();
                    }
                }
                assert!(focused(&b.h));
                b.new_tool_behind_the_window(id, &wide);
                keys_in_one_frame(&mut b.h, &[egui::Key::Enter]);
                if focused(&b.h) {
                    wrong.push(format!("{what}: it stays"));
                }
            }
            _ => {
                let fold = b.button(start_check::NOT_NOW);
                common::click_at(&mut b.h, fold);
                assert!(app(&b.h).ui.start_check.folded(id));
                b.new_tool_behind_the_window(id, &wide);
            }
        }
        if !b.waits_on(id) {
            wrong.push(format!("{what}: it started"));
            continue;
        }
        b.h.run_plan();
        let sc = &app(&b.h).ui.start_check;
        let card = sc.card(id).unwrap();
        if !card.check.hand_actions.iter().any(|a| a.contains(SWAP)) {
            wrong.push(format!("{what}: it shows {:?}", card.check.hand_actions));
        }
        if card.ticked != [false; 4] {
            wrong.push(format!("{what}: the ticks stay"));
        }
        if sc.folded(id) {
            wrong.push(format!("{what}: it stays folded"));
            continue;
        }
        if what != "a press held over" && !sc.quiet(id, *b.clock.lock().unwrap()) {
            wrong.push(format!("{what}: it is not quiet"));
        }
        // Past its quiet moment the new card starts the job.
        past_quiet(&mut b.h, &b.clock);
        let at = b.button("Start cutting");
        common::click_at(&mut b.h, at);
        step_patiently(&mut b.h, "the new card starts it", |_| {
            runner(&b.s).get(id).unwrap().state == JobState::Done
        });
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
