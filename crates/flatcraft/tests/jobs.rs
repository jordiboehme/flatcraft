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
use flatcraft::ui::start_check;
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
/// sent it, said Not now in the start check, and Jobs shows. Cards show
/// at once.
fn waiting_window() -> (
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
        app(h).ui.start_check.open.is_some()
    });
    past_quiet(&mut h, &clock);
    h.get_by_role_and_label(Role::Button, start_check::NOT_NOW)
        .click();
    h.run_plan();
    assert!(app(&h).ui.start_check.open.is_none());
    to_jobs(&mut h);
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
    app_mut(h)
        .ui
        .prepare
        .panels
        .set_collapsed(flatcraft::ui::rails::SidePanel::Jobs, true);
    h.run_plan();
    h.query_all_by_role(Role::Button)
        .filter_map(|n| n.accesskit_node().label())
        .find(|l| l.starts_with("Open the Jobs panel"))
        .expect("the Jobs rail")
}

#[test]
fn the_rail_marks_a_waiting_job_amber_and_a_cutting_one_magenta() {
    let (_d, _s, mut h, _clock, _m) = waiting_window();
    assert_eq!(
        rail_name(&mut h),
        "Open the Jobs panel. 1 job · A job waits for you"
    );
    let (mut w, _first, _second) = running_and_queued();
    assert_eq!(
        rail_name(&mut w.h),
        "Open the Jobs panel. 2 jobs · A job is cutting"
    );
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
        app(h).ui.start_check.open.is_some()
    });
    past_quiet(&mut h, &clock);
    h.get_by_role_and_label(Role::Button, start_check::NOT_NOW)
        .click();
    h.run_plan();
    to_jobs(&mut h);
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
