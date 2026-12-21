//! Jobs: the state behind the rows (Clear, Undo clear and what they
//! keep), without a window.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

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
        files: Vec::new(),
        origin: Origin::User,
        thumbnail: Arc::new(Vec::new()),
        entry_id: format!("e-{id}"),
        cut_log_entry: None,
        cut_log_error: None,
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
        cleared: &HashSet::new(),
        limit: JobsListLimit::Last(7),
        now: 1_797_768_000,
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

mod common;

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
        Some(Pick {
            key: RowKey::Job(first),
            step: Some(0)
        })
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
    h.query_all_by_role_and_label(Role::ListItem, "Rect")
        .nth(1)
        .unwrap()
        .click();
    h.run_plan();
    assert_eq!(
        app(&h).ui.jobs.picked,
        Some(Pick {
            key: RowKey::Job(second),
            step: None
        })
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
        Some(Pick {
            key: RowKey::Job(first),
            step: None
        })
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
        Some(Pick {
            key: RowKey::Job(first),
            step: Some(0)
        })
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
        values: "Cardstock: speed 3, force 18, 1 pass".into(),
        source: flatcraft_materials::ValueSource::Suggestion,
        speed: 3,
        force: 18,
        passes: 1,
        tool: flatcraft_engine::jobs::state::ToolLine::Pen,
        hand_actions: Vec::new(),
        machine_changes: Vec::new(),
        note: String::new(),
        hidden: false,
        info: Vec::new(),
        mirror: None,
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
    let pick = |id: u64, step: Option<usize>| Pick { key: job(id), step };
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
    st.picked = Some(Pick {
        key: job(2),
        step: None,
    });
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
        cleared: &HashSet::new(),
        limit: JobsListLimit::Last(7),
        now: 1_797_768_000,
    });
    assert_eq!(
        st.picked,
        Some(Pick {
            key: RowKey::Entry("e-2".into()),
            step: None
        })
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
    st.picked = Some(Pick {
        key: job(1),
        step: None,
    });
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

// The fake USB bus, as tests/usb_machines.rs has it.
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
        }],
        thumbnail: None,
        blade: None,
        blade_depth: None,
        cut_intent: None,
        blade_cut_m: None,
        unsaved_changes: false,
        language: CutLanguage::Gpgl,
        hpgl_speed: None,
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
        Some(Pick {
            key: RowKey::Entry("e1".into()),
            step: None
        })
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
        "Open the Jobs panel. 2 jobs · A job is cutting"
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
            Source::Logged => None,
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
    assert!(h.query_by_label(preview::EMPTY).is_none());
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
    h.query_all_by_role_and_label(Role::ListItem, "Rect")
        .nth(1)
        .unwrap()
        .click();
    h.run_plan();
    let frozen = match &app(&h).ui.jobs.rows[1].source {
        Source::Live(f) => Arc::clone(f),
        Source::Logged => panic!("live"),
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
        Source::Logged => panic!("live"),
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
    h.query_all_by_role_and_label(Role::ListItem, "Untitled 1")
        .next()
        .unwrap()
        .click();
    h.run_plan();
    // The job's second run is the document's step 3: "Step 2 Step 3".
    let name = format!("Step 2 {}", f.steps[1].step.name);
    h.query_all_by_role(Role::ListItem)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l == name))
        .unwrap_or_else(|| {
            let rows: Vec<String> = h
                .query_all_by_role(Role::ListItem)
                .filter_map(|n| n.accesskit_node().label())
                .collect();
            panic!("no row {name} in {rows:?}")
        })
        .click();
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
        ["Job", "List"]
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
        "Tidy the list: clear what ended in this session, or open the journal with every job."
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
    // A Clear before keeps its undo: Jobs stays behind the journal.
    h.get_by_role_and_label(Role::Button, jb::CLEAR).click();
    h.run_plan();
    assert!(app(&h).ui.jobs.can_undo());
    assert!(!app(&h).ui.journal.open);
    h.get_by_role_and_label(Role::Button, jb::OPEN_JOURNAL)
        .click();
    h.run_plan();
    assert!(app(&h).ui.journal.open, "the journal opens");
    assert_eq!(app(&h).ui.workspace, Workspace::Jobs);
    assert!(app(&h).ui.jobs.can_undo(), "the undo stays");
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
    // Every size the window can take: both groups whole, with labels.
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
    // Job keeps its labels.
    let (_d, h, level) = at(500.0);
    assert_eq!(level, Level::Folded(1));
    // List went icon-only: its buttons have no label, Job's keep theirs.
    let width = |name: &str| h.get_by_role_and_label(Role::Button, name).rect().width();
    let (_d, full, _) = at(1000.0);
    let full_width = |name: &str| {
        full.get_by_role_and_label(Role::Button, name)
            .rect()
            .width()
    };
    assert!(width(jb::OPEN_JOURNAL) < full_width(jb::OPEN_JOURNAL));
    assert_eq!(width(bar::START), full_width(bar::START));
    assert!(!list_tile(&h));
    h.get_by_label(&bar::footer_name(JobsGroup::List));
    let (_d, mut h, level) = at(440.0);
    assert_eq!(level, Level::Folded(2));
    assert!(list_tile(&h));
    h.get_by_label(&bar::footer_name(JobsGroup::Job));
    assert!(
        h.query_by_label(&bar::footer_name(JobsGroup::List))
            .is_none()
    );
    // The tile opens the group's buttons with their names.
    h.get_by_role_and_label(Role::Button, JobsGroup::List.title())
        .click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, jb::OPEN_JOURNAL);
    // Even narrower, Job goes icon-only but never becomes a tile.
    let (_d, h, level) = at(380.0);
    assert_eq!(level, Level::Folded(3));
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
        Some(Pick {
            key: RowKey::Job(id),
            step: Some(0)
        })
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
        Some(Pick {
            key: RowKey::Job(second),
            step: Some(0)
        })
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
