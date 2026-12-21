//! The Jobs row model: every job FlatCraft knows of, as rows in three
//! groups. Now holds what to focus on, the top of the queue: jobs that
//! wait for you (a start check or a folder), run or are paused. Next
//! holds the jobs being prepared or waiting in line. Recent holds the
//! jobs that ended, newest first: this run's ended jobs and the cut log's
//! entries, as many as the person's limit keeps ([`JobsListLimit`]),
//! less the rows Clear took off and the entries removed in the journal.
//!
//! A row has its steps, with the material of each, its colour swatch
//! (only a step with a material colour has one) and the box it cuts. A
//! row also says where its preview comes from ([`Source`]): the frozen
//! job while the runner still holds it, else the cut log. Pure: no
//! window, no session, no files read.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use flatcraft_core::document::Tool;
use flatcraft_engine::cutlog::{self, CutEntry, CutLog, JobEnd, Target};
use flatcraft_engine::jobs::state::{JobState, JobView, StepState};
use flatcraft_engine::jobs::{Bounds, FrozenJob, JobId};
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::prefs::JobsListLimit;

use super::super::outcome;
use super::NO_END;

/// The small mark of a job run again from an earlier one.
pub const CUT_AGAIN_MARK: &str = "run again";

/// The group a row is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    /// Waiting for you, running or paused.
    Now,
    /// Being prepared or waiting in line.
    Next,
    /// Ended.
    Recent,
}

/// What a row is about: a job of this run, or a cut log entry.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RowKey {
    Job(JobId),
    Entry(String),
}

/// Where a row's preview comes from.
#[derive(Debug, Clone)]
pub enum Source {
    /// The runner still holds the frozen job: also for a cut log entry
    /// whose job ran in this run.
    Live(Arc<FrozenJob>),
    /// Nothing frozen to draw from: a cut log entry of an earlier run, or
    /// a job of this run that is still being prepared.
    Logged,
}

/// Where a row's job is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// Not finished: the live job says more.
    Active,
    Done,
    Failed(String),
    Stopped,
    /// Cancelled on the plotter's touchscreen: never rated.
    CancelledAtPlotter,
}

/// Where a row's picture comes from.
#[derive(Debug, Clone)]
pub enum Thumb {
    None,
    Png(Arc<Vec<u8>>),
    File(PathBuf),
}

/// The colour of the sheet a step is cut from, with the material's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Swatch {
    pub material: String,
    pub colour: [u8; 3],
}

/// One step of a job row.
#[derive(Debug, Clone)]
pub struct StepRow {
    /// 0-based.
    pub index: usize,
    pub name: String,
    pub state: StepState,
    /// Its tool; `None` when not known yet (a job being prepared).
    pub tool: Option<Tool>,
    pub machine: String,
    /// The material's name; empty when not known yet (a job being
    /// prepared).
    pub material: String,
    /// Only for a step with a material colour.
    pub swatch: Option<Swatch>,
    /// Speed, force and passes; `None` when not known yet (a job being
    /// prepared).
    pub values: Option<(u8, u8, u32)>,
    /// The box the step cuts, in mat coordinates; `None` for a step that
    /// cuts nothing and on cut log lines before 0.4.0.
    pub bounds: Option<Bounds>,
    /// The step the job's start check waits at.
    pub waits: bool,
}

/// One job row.
#[derive(Debug, Clone)]
pub struct JobRow {
    pub key: RowKey,
    pub group: Group,
    pub name: String,
    pub machine: String,
    /// The job of this run that is not finished.
    pub live: Option<JobView>,
    pub end: End,
    /// When it ended, in seconds since 1970 (0 when not known), read once
    /// when the row is built.
    pub at: i64,
    /// The file a done file job wrote.
    pub file: Option<PathBuf>,
    /// The rated cut's word and its card ([`outcome::rating_word`],
    /// [`outcome::rating_card`]).
    pub rating: Option<(&'static str, String)>,
    /// The cut log entry "Rate..." asks about.
    pub rate: Option<String>,
    /// Why a done cut is not rated.
    pub not_rated: Option<&'static str>,
    /// How many steps were never sent (a job cancelled on the plotter).
    pub not_sent: usize,
    pub thumb: Thumb,
    pub source: Source,
    pub steps: Vec<StepRow>,
    /// Each distinct material and colour of the steps once, in step
    /// order; empty when no step has a material colour.
    pub swatches: Vec<Swatch>,
    /// The union of the steps' boxes when every step has one.
    pub bounds: Option<Bounds>,
    /// The cut log entry this job was cut again from. Part 2 never fills
    /// it.
    pub again_of: Option<String>,
}

/// What the rows are built from.
pub struct TreeInput<'a> {
    /// The runner's jobs, in its order.
    pub jobs: Vec<JobView>,
    /// The frozen job of a job of this run, while the runner holds it.
    pub frozen: &'a dyn Fn(JobId) -> Option<Arc<FrozenJob>>,
    pub log: &'a CutLog,
    /// The Developer switch: ended test machine jobs show only with it.
    pub developer: bool,
    /// The test machines.
    pub tests: &'a HashSet<MachineId>,
    pub config_dir: &'a Path,
    pub limit: JobsListLimit,
    /// Seconds since 1970.
    pub now: i64,
}

/// A job's size: the whole millimetres of its width and height,
/// "200 x 170 mm".
pub fn size_text(b: Bounds) -> String {
    format!(
        "{} x {} mm",
        b.width_mm().round() as i64,
        b.height_mm().round() as i64
    )
}

/// The mark of a row: [`CUT_AGAIN_MARK`] for a job run again.
pub fn mark_text(row: &JobRow) -> Option<&'static str> {
    row.again_of.as_ref().map(|_| CUT_AGAIN_MARK)
}

/// The rows: Now, then Next, each in the runner's order, then Recent,
/// newest first: the cut log's entries and the jobs that ended without
/// one (a plan that failed, a log that could not be written). Cancelled
/// jobs never ran and are left out, and so is a job whose entry was
/// removed from the journal; ended test machine jobs show only with the
/// Developer switch on. Of the ended rows only the latest ones show, as
/// `limit` says. The limit is taken before the rows Clear took off
/// (`cleared`, also the cut log entry of a cleared job) are left out, so
/// a Clear never fills the list back up with older jobs.
pub fn build(input: TreeInput<'_>, cleared: &HashSet<RowKey>) -> Vec<JobRow> {
    let TreeInput {
        jobs,
        frozen,
        log,
        developer,
        tests,
        config_dir,
        limit,
        now,
    } = input;
    let in_log: HashSet<&str> = log.entries.iter().map(|e| e.id.as_str()).collect();
    let mut cleared = cleared.clone();
    // The jobs of this run by their cut log entry, for the preview of an
    // entry row.
    let mut by_entry: HashMap<String, JobId> = HashMap::new();
    for j in &jobs {
        if let Some(e) = &j.cut_log_entry {
            by_entry.insert(e.clone(), j.id);
            if cleared.contains(&RowKey::Job(j.id)) {
                cleared.insert(RowKey::Entry(e.clone()));
            }
        }
    }
    let mut now_rows = Vec::new();
    let mut next = Vec::new();
    let mut ended = Vec::new();
    for j in jobs {
        if j.state.is_active() {
            let row = job_row(j, frozen);
            if row.group == Group::Now {
                now_rows.push(row);
            } else {
                next.push(row);
            }
            continue;
        }
        let logged = j
            .cut_log_entry
            .as_deref()
            .is_some_and(|e| in_log.contains(e) || log.removed.contains(e));
        if j.state == JobState::Cancelled || logged || (tests.contains(&j.machine) && !developer) {
            continue;
        }
        ended.push(job_row(j, frozen));
    }
    for e in log.entries.iter().rev() {
        if e.is_test() && !developer {
            continue;
        }
        let source = by_entry
            .get(&e.id)
            .and_then(|id| frozen(*id))
            .map_or(Source::Logged, Source::Live);
        ended.push(entry_row(e, config_dir, source));
    }
    ended.sort_by_key(|r| std::cmp::Reverse(r.at));
    match limit.clamped() {
        JobsListLimit::Last(n) => ended.truncate(n as usize),
        JobsListLimit::Days(n) => {
            let since = now - i64::from(n) * 86_400;
            ended.retain(|r| r.at >= since);
        }
    }
    ended.retain(|r| !cleared.contains(&r.key));
    now_rows.extend(next);
    now_rows.extend(ended);
    now_rows
}

/// The group of a job of this run.
fn group_of(state: &JobState) -> Group {
    match state {
        JobState::Waiting(_) | JobState::Running { .. } | JobState::Paused { .. } => Group::Now,
        JobState::Preparing | JobState::Queued => Group::Next,
        _ => Group::Recent,
    }
}

/// Each distinct material and colour of `steps` once, in step order.
fn swatches_of(steps: &[StepRow]) -> Vec<Swatch> {
    let mut out: Vec<Swatch> = Vec::new();
    for s in steps.iter().filter_map(|s| s.swatch.as_ref()) {
        if !out.contains(s) {
            out.push(s.clone());
        }
    }
    out
}

/// The union of the steps' boxes when every step has one.
fn bounds_of(steps: &[StepRow]) -> Option<Bounds> {
    steps
        .iter()
        .map(|s| s.bounds)
        .reduce(|a, b| Some(Bounds::union(a?, b?)))
        .flatten()
}

fn swatch(material: &str, colour: Option<[u8; 3]>) -> Option<Swatch> {
    colour.map(|colour| Swatch {
        material: material.to_string(),
        colour,
    })
}

/// Whether a cut log entry offers "Rate...": [`outcome::can_rate`].
fn rate_of(e: &CutEntry) -> Option<String> {
    outcome::can_rate(e).then(|| e.id.clone())
}

/// Why a done cut of `e` is not rated, for its rating cell: a test
/// machine job, a calibration or a pen drawing
/// ([`outcome::why_not_rated`]); and a job cancelled on the plotter, which
/// is never rated ([`cutlog::CANCELLED_NOT_RATED`]).
fn not_rated(e: &CutEntry) -> Option<&'static str> {
    if e.end == Some(JobEnd::CancelledAtPlotter) {
        return Some(cutlog::CANCELLED_NOT_RATED);
    }
    if e.rating.is_some() || e.end != Some(JobEnd::Done) {
        return None;
    }
    outcome::why_not_rated(e)
}

fn entry_row(e: &CutEntry, config_dir: &Path, source: Source) -> JobRow {
    let end = match &e.end {
        Some(JobEnd::Done) => End::Done,
        Some(JobEnd::Failed { reason }) => End::Failed(reason.clone()),
        Some(JobEnd::Stopped) => End::Stopped,
        Some(JobEnd::CancelledAtPlotter) => End::CancelledAtPlotter,
        None => End::Failed(NO_END.to_string()),
    };
    let file = match (&end, &e.target) {
        (End::Done, Target::File { files }) => files.first().cloned(),
        _ => None,
    };
    let machine = e.machine.clone().unwrap_or_else(|| e.plotter.clone());
    let steps: Vec<StepRow> = e
        .steps
        .iter()
        .enumerate()
        .map(|(index, s)| StepRow {
            index,
            name: s.name.clone(),
            state: s.state,
            tool: Some(s.tool),
            machine: machine.clone(),
            material: s.material.clone(),
            swatch: swatch(&s.material, s.material_colour),
            values: Some((s.speed, s.force, s.passes)),
            bounds: s.bounds,
            waits: false,
        })
        .collect();
    JobRow {
        key: RowKey::Entry(e.id.clone()),
        group: Group::Recent,
        name: e.document.clone(),
        machine,
        live: None,
        end,
        at: seconds(Some(&e.date)),
        file,
        rating: outcome::rating_word(e).map(|w| (w, outcome::rating_card(e))),
        rate: rate_of(e),
        not_rated: not_rated(e),
        not_sent: super::not_sent_of(e),
        thumb: cutlog::thumbnail_path(config_dir, e).map_or(Thumb::None, Thumb::File),
        source,
        swatches: swatches_of(&steps),
        bounds: bounds_of(&steps),
        steps,
        again_of: None,
    }
}

fn job_row(j: JobView, frozen: &dyn Fn(JobId) -> Option<Arc<FrozenJob>>) -> JobRow {
    let end = match &j.state {
        JobState::Done => End::Done,
        JobState::Failed(why) => End::Failed(why.clone()),
        JobState::Stopped | JobState::Cancelled => End::Stopped,
        JobState::CancelledAtPlotter => End::CancelledAtPlotter,
        _ => End::Active,
    };
    let not_rated = (end == End::CancelledAtPlotter).then_some(cutlog::CANCELLED_NOT_RATED);
    let file = (end == End::Done)
        .then(|| j.files.first().cloned())
        .flatten();
    let job = frozen(j.id);
    let waits_at = match &j.state {
        JobState::Waiting(c) => Some(c.step_index),
        _ => None,
    };
    let steps: Vec<StepRow> = j
        .steps
        .iter()
        .enumerate()
        .map(|(index, (name, state))| {
            let fs = job.as_ref().and_then(|f| f.steps.get(index));
            let material = fs.map(|s| s.material.clone()).unwrap_or_default();
            StepRow {
                index,
                name: name.clone(),
                state: *state,
                tool: j.tools.get(index).copied(),
                machine: j.machine_name.clone(),
                swatch: swatch(&material, fs.and_then(|s| s.step.material_colour)),
                values: fs.map(|s| (s.speed, s.force, s.passes)),
                material,
                bounds: fs.and_then(|s| s.bounds),
                waits: waits_at == Some(index),
            }
        })
        .collect();
    JobRow {
        key: RowKey::Job(j.id),
        group: group_of(&j.state),
        name: j.name.clone(),
        machine: j.machine_name.clone(),
        at: seconds(j.ended_at.as_deref()),
        end,
        file,
        rating: None,
        rate: None,
        not_rated,
        not_sent: j
            .steps
            .iter()
            .filter(|(_, s)| *s == StepState::Pending)
            .count(),
        thumb: Thumb::Png(Arc::clone(&j.thumbnail)),
        source: job.map_or(Source::Logged, Source::Live),
        swatches: swatches_of(&steps),
        bounds: bounds_of(&steps),
        steps,
        again_of: None,
        live: j.state.is_active().then_some(j),
    }
}

/// A time of the log as seconds, for sorting; 0 when it is not one.
fn seconds(when: Option<&str>) -> i64 {
    when.and_then(|w| w.parse::<jiff::Timestamp>().ok())
        .map_or(0, jiff::Timestamp::as_second)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::Path;
    use std::sync::Arc;

    use flatcraft_core::document::CutStrategy;
    use flatcraft_engine::cutlog::{
        CutEntry, CutLanguage, CutLog, JobEnd, JobSize, LoggedStep, Target,
    };
    use flatcraft_engine::jobs::state::{
        CheckReason, JobPhase, JobState, JobView, Setup, StepState,
    };
    use flatcraft_engine::jobs::{Bounds, FrozenJob, JobId};
    use flatcraft_engine::machines::MachineId;
    use flatcraft_engine::prefs::JobsListLimit;
    use flatcraft_engine::session::Origin;

    use super::*;

    /// 2026-12-20 12:00 UTC, in seconds.
    const NOW: i64 = 1_797_768_000;

    fn at(seconds_ago: i64) -> String {
        jiff::Timestamp::from_second(NOW - seconds_ago)
            .unwrap()
            .to_string()
    }

    fn view(id: u64, state: JobState, steps: &[(&str, StepState)]) -> JobView {
        let ended = !state.is_active();
        JobView {
            id: JobId(id),
            name: format!("Job {id}"),
            machine: MachineId("m-1".into()),
            machine_name: "Cameo".into(),
            state,
            steps: steps.iter().map(|(n, s)| ((*n).to_string(), *s)).collect(),
            estimates_s: Vec::new(),
            mirrors: Vec::new(),
            tools: Vec::new(),
            files: Vec::new(),
            origin: Origin::User,
            thumbnail: Arc::new(Vec::new()),
            entry_id: format!("e-{id}"),
            cut_log_entry: None,
            cut_log_error: None,
            not_stored: None,
            pause_refused: None,
            usb: false,
            ended_at: ended.then(|| at(id as i64)),
        }
    }

    fn one(id: u64, state: JobState) -> JobView {
        view(id, state, &[("Step 1", StepState::Pending)])
    }

    fn running() -> JobState {
        JobState::Running {
            step: 0,
            progress: 0.5,
            left_s: 10.0,
            phase: JobPhase::Sending,
        }
    }

    fn logged_step(name: &str, material: &str, colour: Option<[u8; 3]>) -> LoggedStep {
        LoggedStep {
            name: name.into(),
            tool: flatcraft_core::document::Tool::Blade,
            material_id: "adhesive-vinyl-permanent".into(),
            material: material.into(),
            speed: 5,
            force: 10,
            passes: 1,
            state: StepState::Done,
            blade: None,
            blade_depth: None,
            cut_intent: None,
            ladder: None,
            step_id: Some(1),
            material_type: String::new(),
            bounds: None,
            material_colour: colour,
        }
    }

    fn entry(id: &str, seconds_ago: i64, steps: Vec<LoggedStep>) -> CutEntry {
        CutEntry {
            id: id.into(),
            date: at(seconds_ago),
            document: format!("Doc {id}"),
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
            strategy: CutStrategy::default(),
            keep_mode: None,
            size: JobSize {
                bytes: 10,
                toolpaths: 1,
                cut_mm: 10.0,
                travel_mm: 5.0,
            },
            target: Target::Usb,
            calibration: None,
            machine_id: None,
            machine: Some("Cameo".into()),
            end: Some(JobEnd::Done),
            steps,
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
            rating: None,
            recipe: None,
            notes: Vec::new(),
        }
    }

    fn log_of(entries: Vec<CutEntry>) -> CutLog {
        CutLog {
            entries,
            ..CutLog::default()
        }
    }

    fn no_frozen(_: JobId) -> Option<Arc<FrozenJob>> {
        None
    }

    /// The rows of `jobs` and `log` with nothing cleared, Developer off and
    /// no test machines.
    fn rows_of(
        jobs: Vec<JobView>,
        frozen: &dyn Fn(JobId) -> Option<Arc<FrozenJob>>,
        log: &CutLog,
        limit: JobsListLimit,
    ) -> Vec<JobRow> {
        let input = TreeInput {
            jobs,
            frozen,
            log,
            developer: false,
            tests: &HashSet::new(),
            config_dir: Path::new("/nowhere"),
            limit,
            now: NOW,
        };
        build(input, &HashSet::new())
    }

    /// A job of one step frozen from a real session (a 40 x 30 mm square on
    /// File Output), the step with `colour` as its material colour.
    fn frozen_job(colour: Option<[u8; 3]>) -> FrozenJob {
        let dir = tempfile::tempdir().unwrap();
        let profiles = flatcraft_device::ProfileStore::load(&dir.path().join("profiles")).unwrap();
        std::fs::create_dir_all(dir.path().join("output")).unwrap();
        flatcraft_engine::machines::Machines::seeded(Some(dir.path().join("output")))
            .save(dir.path())
            .unwrap();
        let mut s = flatcraft_engine::session::Session::with_finder(
            profiles,
            flatcraft_engine::prefs::Preferences::default(),
            false,
            dir.path().to_path_buf(),
            Arc::new(flatcraft_device::link::fake::FakeFinder::new(Vec::new())),
        );
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="30mm" viewBox="0 0 40 30"><path d="M0 0H40V30H0Z"/></svg>"#;
        s.execute(
            "object.import_svg",
            serde_json::json!({ "svg": svg, "name": "square" }),
            Origin::User,
        )
        .unwrap();
        if let Some([r, g, b]) = colour {
            s.execute(
                "steps.set",
                serde_json::json!({ "id": 1, "material_colour": format!("#{r:02X}{g:02X}{b:02X}") }),
                Origin::User,
            )
            .unwrap();
        }
        let m = s
            .machines
            .list
            .iter()
            .find(|m| m.name == "File Output")
            .unwrap()
            .clone();
        flatcraft_engine::jobs::freeze(&s, s.doc().id(), &m, None, None).unwrap()
    }

    const RED: [u8; 3] = [0xD6, 0x28, 0x28];
    const GOLD: [u8; 3] = [0xD4, 0xA0, 0x17];

    #[test]
    fn jobs_fall_into_now_next_and_recent() {
        let paused = JobState::Paused {
            step: 0,
            progress: 0.2,
        };
        let job = frozen_job(None);
        let check = flatcraft_engine::jobs::check::build(
            CheckReason::Start,
            &job,
            "Cameo",
            true,
            0,
            &Setup::default(),
        );
        let jobs = vec![
            one(1, JobState::Preparing),
            one(2, JobState::Waiting(check)),
            one(3, JobState::Queued),
            one(4, running()),
            one(5, paused),
            one(6, JobState::Done),
            one(7, JobState::Failed("cable".into())),
            one(8, JobState::Stopped),
            one(9, JobState::CancelledAtPlotter),
            one(10, JobState::Cancelled),
        ];
        let rows = rows_of(
            jobs,
            &no_frozen,
            &CutLog::default(),
            JobsListLimit::Last(20),
        );
        let groups: Vec<(RowKey, Group)> = rows.iter().map(|r| (r.key.clone(), r.group)).collect();
        let job = |id| RowKey::Job(JobId(id));
        assert_eq!(
            groups,
            vec![
                // Now and Next in the runner's order, Recent newest first.
                (job(2), Group::Now),
                (job(4), Group::Now),
                (job(5), Group::Now),
                (job(1), Group::Next),
                (job(3), Group::Next),
                (job(6), Group::Recent),
                (job(7), Group::Recent),
                (job(8), Group::Recent),
                (job(9), Group::Recent),
            ],
            "a cancelled job never ran and is left out"
        );
    }

    #[test]
    fn recent_keeps_the_jobs_list_limit() {
        let day = 86_400;
        let log = log_of(vec![
            entry("old", 2 * day, Vec::new()),
            entry("mid", 3_600, Vec::new()),
            entry("new", 60, Vec::new()),
        ]);
        let keys = |rows: Vec<JobRow>| rows.into_iter().map(|r| r.key).collect::<Vec<_>>();
        let e = |id: &str| RowKey::Entry(id.into());
        assert_eq!(
            keys(rows_of(
                vec![one(1, running())],
                &no_frozen,
                &log,
                JobsListLimit::Last(2)
            )),
            vec![RowKey::Job(JobId(1)), e("new"), e("mid")],
            "Last(2) keeps the 2 newest; a running job always shows"
        );
        assert_eq!(
            keys(rows_of(
                Vec::new(),
                &no_frozen,
                &log,
                JobsListLimit::Days(1)
            )),
            vec![e("new"), e("mid")],
            "Days(1) drops an entry 2 days old"
        );
    }

    #[test]
    fn a_job_with_two_material_colours_has_two_swatches_and_one_with_the_same_twice_has_one() {
        let log = log_of(vec![
            entry(
                "two",
                60,
                vec![
                    logged_step("Base", "White vinyl", Some(RED)),
                    logged_step("Top", "Gold vinyl", Some(GOLD)),
                ],
            ),
            entry(
                "same",
                120,
                vec![
                    logged_step("Base", "Red vinyl", Some(RED)),
                    logged_step("Text", "Red vinyl", Some(RED)),
                ],
            ),
        ]);
        let rows = rows_of(Vec::new(), &no_frozen, &log, JobsListLimit::Last(7));
        assert_eq!(
            rows[0].swatches,
            vec![
                Swatch {
                    material: "White vinyl".into(),
                    colour: RED
                },
                Swatch {
                    material: "Gold vinyl".into(),
                    colour: GOLD
                },
            ]
        );
        assert_eq!(
            rows[1].swatches,
            vec![Swatch {
                material: "Red vinyl".into(),
                colour: RED
            }]
        );
    }

    #[test]
    fn a_step_without_a_material_colour_has_no_swatch() {
        let log = log_of(vec![entry(
            "mixed",
            60,
            vec![
                logged_step("Base", "White vinyl", None),
                logged_step("Top", "Gold vinyl", Some(GOLD)),
            ],
        )]);
        let rows = rows_of(Vec::new(), &no_frozen, &log, JobsListLimit::Last(7));
        assert_eq!(rows[0].steps[0].swatch, None);
        assert_eq!(rows[0].swatches.len(), 1, "{:?}", rows[0].swatches);
        // A live job whose frozen step has no colour has none either, and a
        // job without any colour has no swatches at all.
        let job = Arc::new(frozen_job(None));
        let frozen = move |_| Some(Arc::clone(&job));
        let rows = rows_of(
            vec![one(1, running())],
            &frozen,
            &CutLog::default(),
            JobsListLimit::Last(7),
        );
        assert_eq!(rows[0].steps[0].swatch, None);
        assert!(rows[0].swatches.is_empty());
    }

    #[test]
    fn a_live_step_takes_its_swatch_and_size_from_the_frozen_job() {
        let job = Arc::new(frozen_job(Some(RED)));
        let material = job.steps[0].material.clone();
        let bounds = job.steps[0].bounds;
        let frozen = move |_| Some(Arc::clone(&job));
        let rows = rows_of(
            vec![one(1, running())],
            &frozen,
            &CutLog::default(),
            JobsListLimit::Last(7),
        );
        let step = &rows[0].steps[0];
        assert_eq!(step.material, material);
        assert_eq!(
            step.swatch,
            Some(Swatch {
                material: material.clone(),
                colour: RED
            })
        );
        assert!(bounds.is_some());
        assert_eq!(step.bounds, bounds);
        assert_eq!(rows[0].bounds, bounds, "one step: the job's box is its box");
        assert!(matches!(rows[0].source, Source::Live(_)));
    }

    #[test]
    fn a_logged_step_keeps_its_swatch() {
        let log = log_of(vec![entry(
            "one",
            60,
            vec![logged_step("Base", "Gold vinyl", Some(GOLD))],
        )]);
        let rows = rows_of(Vec::new(), &no_frozen, &log, JobsListLimit::Last(7));
        assert_eq!(
            rows[0].steps[0].swatch,
            Some(Swatch {
                material: "Gold vinyl".into(),
                colour: GOLD
            })
        );
    }

    #[test]
    fn the_waiting_step_is_marked() {
        let mut job = frozen_job(None);
        let second = job.steps[0].clone();
        job.steps.push(second.clone());
        job.steps.push(second);
        let check = flatcraft_engine::jobs::check::build(
            CheckReason::NextStep,
            &job,
            "Cameo",
            true,
            1,
            &Setup::default(),
        );
        assert_eq!(check.step_index, 1);
        let waiting = view(
            1,
            JobState::Waiting(check),
            &[
                ("Step 1", StepState::Done),
                ("Step 2", StepState::Pending),
                ("Step 3", StepState::Pending),
            ],
        );
        let rows = rows_of(
            vec![waiting],
            &no_frozen,
            &CutLog::default(),
            JobsListLimit::Last(7),
        );
        let waits: Vec<bool> = rows[0].steps.iter().map(|s| s.waits).collect();
        assert_eq!(waits, vec![false, true, false]);
        // A running job has no waiting step.
        let rows = rows_of(
            vec![one(2, running())],
            &no_frozen,
            &CutLog::default(),
            JobsListLimit::Last(7),
        );
        assert!(rows[0].steps.iter().all(|s| !s.waits));
    }

    #[test]
    fn a_logged_entry_is_a_recent_row_without_size() {
        // A 0.3.0 entry: its steps have no box and no colour.
        let mut e = entry(
            "old",
            60,
            vec![
                logged_step("Base", "White vinyl", None),
                logged_step("Top", "Gold vinyl", None),
            ],
        );
        e.steps[1].state = StepState::Pending;
        let rows = rows_of(
            Vec::new(),
            &no_frozen,
            &log_of(vec![e]),
            JobsListLimit::Last(7),
        );
        let row = &rows[0];
        assert_eq!(row.group, Group::Recent);
        assert!(matches!(row.source, Source::Logged));
        assert_eq!(row.bounds, None);
        let steps: Vec<(usize, &str, &str, StepState)> = row
            .steps
            .iter()
            .map(|s| (s.index, s.name.as_str(), s.material.as_str(), s.state))
            .collect();
        assert_eq!(
            steps,
            vec![
                (0, "Base", "White vinyl", StepState::Done),
                (1, "Top", "Gold vinyl", StepState::Pending),
            ]
        );
        assert!(
            row.steps
                .iter()
                .all(|s| s.bounds.is_none() && s.machine == "Cameo")
        );
        assert!(row.swatches.is_empty());
    }

    #[test]
    fn a_job_size_is_the_union_of_its_steps_only_when_each_has_one() {
        let b = |x0, x1| Bounds {
            x0,
            y0: 10.0,
            x1,
            y1: 50.0,
        };
        let mut both = entry(
            "both",
            60,
            vec![
                logged_step("A", "Vinyl", None),
                logged_step("B", "Vinyl", None),
            ],
        );
        both.steps[0].bounds = Some(b(10.0, 40.0));
        both.steps[1].bounds = Some(b(60.0, 90.0));
        let mut half = both.clone();
        half.id = "half".into();
        half.date = at(120);
        half.steps[1].bounds = None;
        let rows = rows_of(
            Vec::new(),
            &no_frozen,
            &log_of(vec![half, both]),
            JobsListLimit::Last(7),
        );
        assert_eq!(rows[0].bounds, Some(b(10.0, 90.0)), "side by side adds up");
        assert_eq!(rows[1].bounds, None);
    }

    #[test]
    fn a_log_entry_of_this_run_previews_from_its_frozen_job() {
        let job = Arc::new(frozen_job(None));
        let mut done = one(1, JobState::Done);
        done.cut_log_entry = Some("e-1".into());
        let log = log_of(vec![
            entry("e-1", 60, vec![logged_step("Step 1", "Vinyl", None)]),
            entry("e-0", 120, vec![logged_step("Step 1", "Vinyl", None)]),
        ]);
        let frozen = move |id: JobId| (id == JobId(1)).then(|| Arc::clone(&job));
        let rows = rows_of(vec![done], &frozen, &log, JobsListLimit::Last(7));
        assert_eq!(rows.len(), 2, "the job shows once, by its log entry");
        assert_eq!(rows[0].key, RowKey::Entry("e-1".into()));
        assert!(matches!(rows[0].source, Source::Live(_)));
        assert!(
            matches!(rows[1].source, Source::Logged),
            "an entry of an earlier run has no frozen job"
        );
    }

    #[test]
    fn size_text_is_whole_millimetres() {
        assert_eq!(
            size_text(Bounds {
                x0: 10.0,
                y0: 5.0,
                x1: 209.6,
                y1: 175.2
            }),
            "200 x 170 mm"
        );
    }

    #[test]
    fn only_a_job_cut_again_has_a_mark() {
        let log = log_of(vec![entry("one", 60, Vec::new())]);
        let mut row = rows_of(Vec::new(), &no_frozen, &log, JobsListLimit::Last(7))
            .pop()
            .unwrap();
        assert_eq!(row.again_of, None, "part 2 never fills it");
        assert_eq!(mark_text(&row), None);
        row.again_of = Some("zero".into());
        assert_eq!(mark_text(&row), Some(CUT_AGAIN_MARK));
        assert_eq!(CUT_AGAIN_MARK, "run again");
    }

    // ------------------------------------------------ the ended rows and the limit

    #[test]
    fn cleared_rows_leave_after_the_limit_with_their_log_entry() {
        let mut done = one(1, JobState::Done);
        done.cut_log_entry = Some("e-1".into());
        let failed = one(2, JobState::Failed("cable".into()));
        let log = log_of(vec![
            entry("e-0", 3_600, Vec::new()),
            entry("e-1", 60, Vec::new()),
        ]);
        let cleared: HashSet<RowKey> = [RowKey::Job(JobId(1)), RowKey::Job(JobId(2))].into();
        let input = TreeInput {
            jobs: vec![done, failed, one(3, running())],
            frozen: &no_frozen,
            log: &log,
            developer: false,
            tests: &HashSet::new(),
            config_dir: Path::new("/nowhere"),
            // The limit counts the cleared rows too: the old entry does not
            // move up into their place.
            limit: JobsListLimit::Last(2),
            now: NOW,
        };
        let rows = build(input, &cleared);
        let keys: Vec<RowKey> = rows.into_iter().map(|r| r.key).collect();
        assert_eq!(keys, vec![RowKey::Job(JobId(3))]);
    }

    #[test]
    fn ended_test_machine_jobs_show_only_for_developers() {
        let test = MachineId("m-test".into());
        let mut ended = one(1, JobState::Done);
        ended.machine = test.clone();
        let mut live = one(2, running());
        live.machine = test.clone();
        let mut logged = entry("t", 60, Vec::new());
        logged.target = Target::Test;
        let log = log_of(vec![logged]);
        let tests: HashSet<MachineId> = [test].into();
        let rows = |developer| {
            let input = TreeInput {
                jobs: vec![ended.clone(), live.clone()],
                frozen: &no_frozen,
                log: &log,
                developer,
                tests: &tests,
                config_dir: Path::new("/nowhere"),
                limit: JobsListLimit::Last(7),
                now: NOW,
            };
            build(input, &HashSet::new()).len()
        };
        assert_eq!(rows(false), 1, "only the running job");
        assert_eq!(rows(true), 3);
    }

    #[test]
    fn a_removed_entry_of_this_run_leaves_the_list() {
        let mut done = one(1, JobState::Done);
        done.cut_log_entry = Some("gone".into());
        let mut log = CutLog::default();
        log.removed.insert("gone".into());
        let rows = rows_of(vec![done], &no_frozen, &log, JobsListLimit::Last(7));
        assert!(rows.is_empty());
    }

    #[test]
    fn a_logged_end_reads_as_the_row_end() {
        let mut failed = entry("f", 60, Vec::new());
        failed.end = Some(JobEnd::Failed {
            reason: "cable".into(),
        });
        let mut unknown = entry("u", 120, Vec::new());
        unknown.end = None;
        let rows = rows_of(
            Vec::new(),
            &no_frozen,
            &log_of(vec![unknown, failed]),
            JobsListLimit::Last(7),
        );
        assert_eq!(rows[0].end, End::Failed("cable".into()));
        assert_eq!(rows[1].end, End::Failed(super::super::NO_END.into()));
        assert!(rows.iter().all(|r| r.live.is_none()));
    }
}
