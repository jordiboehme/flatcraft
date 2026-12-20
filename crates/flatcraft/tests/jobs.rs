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
