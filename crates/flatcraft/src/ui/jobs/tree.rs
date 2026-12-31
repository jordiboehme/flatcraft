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
//! job while the runner still holds it, else its data on disk once it is
//! read, else the cut log; and whether it can run again ([`CanRun`]).
//! Pure: no window, no session, no files read.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use flatcraft_core::document::Tool;
use flatcraft_engine::cut_list::CutDesign;
use flatcraft_engine::cutlog::{self, CutEntry, CutLog, JobEnd, Target};
use flatcraft_engine::jobs::state::{JobState, JobView, StepState};
use flatcraft_engine::jobs::stored::{NotKept, Unusable, cut_name, not_kept};
use flatcraft_engine::jobs::{Bounds, FrozenJob, JobId, again};
use flatcraft_engine::machines::{self, MachineId};
use flatcraft_engine::prefs::JobsListLimit;

use super::super::outcome;
use super::{NO_END, person_name};

/// The small mark of a job run again from an earlier one.
pub const CUT_AGAIN_MARK: &str = "run again";
/// What a row says until the disk said whether the job's data is there.
pub const LOOKING: &str = "FlatCraft is looking for this job's data.";
/// Why a job with a force ladder does not run again.
pub const LADDER_WHY: &str = "A force ladder writes its own test series, so it does not run again from here. Send the test pattern again from Prepare.";
/// Why a test cut of "Send selected" does not run again.
pub const TEST_CUT_WHY: &str = "A test cut writes its own test series, so it does not run again from here. Send the test pattern again from Prepare.";
/// Why a cross of the assistant that lines up a mat does not run again.
pub const CROSS_WHY: &str =
    "A cross to line up a mat is measured only once, so it does not run again.";
/// Why a job that never started has nothing to run again.
pub const NEVER_RAN: &str =
    "Nothing of this job was sent, so there is nothing to run again. Send it again from Prepare.";
/// Why a job the Simulator played does not run again.
pub const SIMULATOR_WHY: &str = "The Simulator only plays a job, so there is nothing to run again. Press Play to see it once more, or send it again from Prepare.";
/// Why a job that has not ended does not run again yet.
pub const NOT_ENDED: &str = "This job is still on its way. Only a job that ended can run again.";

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
    /// The job as its data on disk says: a cut log entry of an earlier run
    /// that is picked, once it is read.
    Stored(Arc<FrozenJob>),
    /// Nothing to draw from: a cut log entry of an earlier run without data
    /// on disk, or whose data is not read (yet), or a job of this run that
    /// is still being prepared.
    Logged,
}

/// Whether a row can run again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CanRun {
    Yes,
    /// The disk did not answer yet ([`LOOKING`]).
    Looking,
    /// Why not. For a log entry, "Run it again" adds what to do instead.
    No(String),
}

/// The job a row was run again from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Earlier {
    pub name: String,
    /// When it ended, in seconds since 1970; `None` when the log does not
    /// have it any more.
    pub at: Option<i64>,
    /// It is known that it was not done.
    pub broke_off: bool,
    /// The job itself, when it is of this run.
    pub job: Option<JobId>,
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

impl Swatch {
    /// The swatch of a line that names the material itself or has none: it
    /// goes by the colour's own name, "red".
    pub fn named(colour: [u8; 3]) -> Self {
        Self {
            material: flatcraft_core::colour::name(colour).to_lowercase(),
            colour,
        }
    }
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
    /// It writes files, no plotter moves.
    pub writes_file: bool,
    /// Whether the job was saved as a file and nothing was cut.
    pub saved: bool,
    /// The project file its log entry names.
    pub project: Option<PathBuf>,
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
    /// The cut log entry this job was run again from.
    pub again_of: Option<String>,
    /// That job, for the card.
    pub earlier: Option<Earlier>,
    pub can_run: CanRun,
    /// Why this run kept no design of the job. It runs again all the same.
    pub design_not_kept: Option<String>,
    /// Why the job could not be ticked as an earlier cut
    /// ([`JobView::not_ticked`]).
    pub not_ticked: Option<String>,
    /// The designs that were cut together in it; empty for any other job.
    pub designs: Vec<CutDesign>,
    /// What to watch out for in a joined job of this run.
    pub warnings: Vec<String>,
}

impl JobRow {
    /// Cuts every name the rows and their cards show ([`cut_name`]):
    /// anybody can edit the log, and a name is laid out in every frame.
    /// The log itself stays as it is.
    fn cut_names(&mut self) {
        cut_name(&mut self.name);
        cut_name(&mut self.machine);
        self.earlier.iter_mut().for_each(|e| cut_name(&mut e.name));
        self.designs.iter_mut().for_each(|d| cut_name(&mut d.name));
        for s in &mut self.steps {
            cut_name(&mut s.name);
            cut_name(&mut s.machine);
            cut_name(&mut s.material);
        }
        let of_steps = self.steps.iter_mut().filter_map(|s| s.swatch.as_mut());
        for s in of_steps.chain(&mut self.swatches) {
            cut_name(&mut s.material);
        }
    }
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
    /// Whether the data of an entry is on disk, as far as it was looked
    /// at.
    pub kept: &'a HashMap<String, Result<(), Unusable>>,
    /// The picked entry with its job read from disk.
    pub stored: Option<(&'a str, &'a Arc<FrozenJob>)>,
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

/// The mark of a row: [`CUT_AGAIN_MARK`] for a job run again, none for one
/// that was only saved as a file.
pub fn mark_text(row: &JobRow) -> Option<&'static str> {
    let again = row.again_of.as_ref().filter(|_| !row.saved);
    again.map(|_| CUT_AGAIN_MARK)
}

/// Whether the job of the log entry `e` can run again: the first reason
/// that fits, else yes. `kept` is what the disk said about its data, and
/// `not_stored` why this run could not save it.
pub fn can_run(
    e: &CutEntry,
    kept: Option<&Result<(), Unusable>>,
    not_stored: Option<&str>,
) -> CanRun {
    let why = if e.test_cut {
        TEST_CUT_WHY.to_string()
    } else if e.is_cross() {
        CROSS_WHY.to_string()
    } else if e.steps.iter().any(|s| s.ladder.is_some()) {
        LADDER_WHY.to_string()
    } else if let Some(why) = not_stored {
        format!("{why}.")
    } else {
        match kept {
            None => return CanRun::Looking,
            Some(Ok(())) => return CanRun::Yes,
            Some(Err(why)) => again::whats_wrong(*why).to_string(),
        }
    };
    CanRun::No(why)
}

/// [`can_run`] of the job `j` of this run, which has no log entry (yet).
/// `job` is its frozen job, when the runner has it.
fn can_run_unlogged(j: &JobView, job: Option<&FrozenJob>) -> CanRun {
    let why = if j.state.is_active() {
        NOT_ENDED.to_string()
    } else if let Some(why) = j.not_stored.as_ref().or(j.cut_log_error.as_ref()) {
        // The journal does not have it either.
        format!("{why}. Send it again from Prepare.")
    } else if j.state == JobState::Done
        && job.is_none_or(|job| not_kept(job) == Some(NotKept::Simulator))
    {
        SIMULATOR_WHY.to_string()
    } else {
        NEVER_RAN.to_string()
    };
    CanRun::No(why)
}

/// The job of the entry `of`, for a job of the design `document` that was
/// run again from it. Without the entry the design's name is what is left:
/// both jobs are of the same one.
fn earlier(log: &CutLog, of: &str, document: &str, path: Option<&Path>) -> Earlier {
    match log.get(of) {
        Some(e) => Earlier {
            name: person_name(&e.document, e.path.is_some()),
            at: Some(seconds(Some(&e.date))).filter(|at| *at > 0),
            broke_off: e.end.as_ref().is_some_and(|end| *end != JobEnd::Done),
            job: None,
        },
        None => Earlier {
            name: person_name(document, path.is_some()),
            at: None,
            broke_off: false,
            job: None,
        },
    }
}

/// What this run knows of a job that is in the cut log.
struct OfThisRun {
    id: JobId,
    not_stored: Option<String>,
    design_not_kept: Option<String>,
    not_ticked: Option<String>,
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
        kept,
        stored,
    } = input;
    let in_log: HashSet<&str> = log.entries.iter().map(|e| e.id.as_str()).collect();
    let mut cleared = cleared.clone();
    // The jobs of this run by their cut log entry, for the preview of an
    // entry row, with why their data or their design could not be saved.
    let mut by_entry: HashMap<String, OfThisRun> = HashMap::new();
    for j in &jobs {
        if let Some(e) = &j.cut_log_entry {
            let of_this_run = OfThisRun {
                id: j.id,
                not_stored: j.not_stored.clone(),
                design_not_kept: j.design_not_kept.clone(),
                not_ticked: j.not_ticked.clone(),
            };
            by_entry.insert(e.clone(), of_this_run);
            if cleared.contains(&RowKey::Job(j.id)) {
                cleared.insert(RowKey::Entry(e.clone()));
            }
        }
    }
    let mut now_rows = Vec::new();
    let mut next = Vec::new();
    let mut ended = Vec::new();
    // A job is in the log a moment before it is over: until then its own
    // row is the only one.
    let mut not_over: HashSet<String> = HashSet::new();
    for j in jobs {
        if j.state.is_active() {
            not_over.insert(j.entry_id.clone());
            let row = job_row(j, frozen, log);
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
        ended.push(job_row(j, frozen, log));
    }
    for e in log.entries.iter().rev() {
        if (e.is_test() && !developer) || not_over.contains(&e.id) {
            continue;
        }
        let of_this_run = by_entry.get(&e.id);
        let source = if let Some(job) = of_this_run.and_then(|j| frozen(j.id)) {
            Source::Live(job)
        } else if let Some((_, job)) = stored.filter(|(id, _)| *id == e.id) {
            Source::Stored(Arc::clone(job))
        } else {
            Source::Logged
        };
        let not_stored = of_this_run.and_then(|j| j.not_stored.as_deref());
        let can_run = can_run(e, kept.get(&e.id), not_stored);
        let mut row = entry_row(e, log, config_dir, source, can_run);
        row.design_not_kept = of_this_run.and_then(|j| j.design_not_kept.clone());
        row.not_ticked = of_this_run.and_then(|j| j.not_ticked.clone());
        ended.push(row);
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
    for row in &mut now_rows {
        if let (Some(of), Some(earlier)) = (&row.again_of, &mut row.earlier) {
            earlier.job = by_entry.get(of).map(|j| j.id);
        }
        row.cut_names();
    }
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

fn entry_row(
    e: &CutEntry,
    log: &CutLog,
    config_dir: &Path,
    source: Source,
    can_run: CanRun,
) -> JobRow {
    let end = match &e.end {
        Some(JobEnd::Done) => End::Done,
        Some(JobEnd::Failed { reason }) => End::Failed(reason.clone()),
        Some(JobEnd::Stopped) => End::Stopped,
        Some(JobEnd::CancelledAtPlotter) => End::CancelledAtPlotter,
        None => End::Failed(NO_END.to_string()),
    };
    let file = match (&end, &e.target) {
        (End::Done, Target::File { files } | Target::Saved { files }) => files.first().cloned(),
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
        writes_file: matches!(e.target, Target::File { .. }),
        saved: e.is_saved_file(),
        project: e.path.clone(),
        rating: outcome::rating_word(e).map(|w| (w, outcome::rating_card(e))),
        rate: rate_of(e),
        not_rated: not_rated(e),
        not_sent: super::not_sent_of(e),
        thumb: cutlog::thumbnail_path(config_dir, e).map_or(Thumb::None, Thumb::File),
        source,
        swatches: swatches_of(&steps),
        bounds: bounds_of(&steps),
        steps,
        again_of: e.again_of.clone(),
        earlier: e
            .again_of
            .as_deref()
            .map(|of| earlier(log, of, &e.document, e.path.as_deref())),
        can_run,
        design_not_kept: None,
        not_ticked: None,
        designs: e.designs.clone(),
        warnings: Vec::new(),
    }
}

fn job_row(j: JobView, frozen: &dyn Fn(JobId) -> Option<Arc<FrozenJob>>, log: &CutLog) -> JobRow {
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
    let again = job
        .as_ref()
        .and_then(|f| Some((f, f.again.as_ref()?.of.as_str())));
    JobRow {
        key: RowKey::Job(j.id),
        group: group_of(&j.state),
        name: j.name.clone(),
        machine: j.machine_name.clone(),
        at: seconds(j.ended_at.as_deref()),
        end,
        file,
        writes_file: job
            .as_ref()
            .is_some_and(|f| machines::saves_files(&f.profile)),
        saved: false,
        project: None,
        rating: None,
        rate: None,
        not_rated,
        not_sent: j
            .steps
            .iter()
            .filter(|(_, s)| *s == StepState::Pending)
            .count(),
        thumb: Thumb::Png(Arc::clone(&j.thumbnail)),
        again_of: again.map(|(_, of)| of.to_string()),
        earlier: again.map(|(f, of)| earlier(log, of, &f.document, f.path.as_deref())),
        can_run: can_run_unlogged(&j, job.as_deref()),
        design_not_kept: j.design_not_kept.clone(),
        not_ticked: j.not_ticked.clone(),
        designs: j.designs.clone(),
        warnings: j.warnings.clone(),
        source: job.map_or(Source::Logged, Source::Live),
        swatches: swatches_of(&steps),
        bounds: bounds_of(&steps),
        steps,
        live: j.state.is_active().then_some(j),
    }
}

/// A time of the log as seconds, for sorting; 0 when it is not one.
fn seconds(when: Option<&str>) -> i64 {
    when.and_then(|w| w.parse::<jiff::Timestamp>().ok())
        .map_or(0, jiff::Timestamp::as_second)
}

#[cfg(test)]
pub(super) mod tests {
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
            ended_at: ended.then(|| at(id as i64)),
        }
    }

    pub fn one(id: u64, state: JobState) -> JobView {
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
            cut_mm: None,
            blade_cut_m: None,
            blade_name: None,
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
            designs: Vec::new(),
            reached: None,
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
            kept: &HashMap::new(),
            stored: None,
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
    fn a_job_that_is_logged_but_not_over_shows_once() {
        // Its entry is in the log a moment before the job is over.
        let log = log_of(vec![entry("e-1", 0, vec![]), entry("e-0", 120, vec![])]);
        let rows = rows_of(
            vec![one(1, running())],
            &no_frozen,
            &log,
            JobsListLimit::Last(7),
        );
        let keys: Vec<_> = rows.iter().map(|r| r.key.clone()).collect();
        assert_eq!(keys, [RowKey::Job(JobId(1)), RowKey::Entry("e-0".into())]);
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
    fn the_mark_comes_from_the_live_job_and_from_the_log() {
        assert_eq!(CUT_AGAIN_MARK, "run again");
        let fresh = Arc::new(frozen_job(None));
        let mut again = (*fresh).clone();
        again.document = "Fox".into();
        again.path = Some("/designs/Fox.flatcraft".into());
        again.again = Some(flatcraft_engine::jobs::Again {
            of: "first".into(),
            unsaved_changes: false,
            then: flatcraft_engine::jobs::Then {
                profile: again.profile.clone(),
                media: Vec::new(),
            },
        });
        let again = Arc::new(again);
        // The odd jobs are run again: running, queued and failed without
        // an entry; the even ones are not.
        let frozen = move |id: JobId| Some(Arc::clone(if id.0 % 2 == 1 { &again } else { &fresh }));
        let jobs = vec![
            one(1, running()),
            one(2, running()),
            one(3, JobState::Queued),
            one(4, JobState::Queued),
            one(5, JobState::Failed("cable".into())),
            one(6, JobState::Failed("cable".into())),
        ];
        let mut first = entry("first", 7200, Vec::new());
        first.document = "Fox at first".into();
        let mut second = entry("second", 3600, Vec::new());
        second.again_of = Some("first".into());
        // A repeat of a repeat names the one it was run from.
        let mut third = entry("third", 1800, Vec::new());
        third.again_of = Some("second".into());
        let mut lost = entry("lost", 900, Vec::new());
        lost.document = flatcraft_engine::job::DEFAULT_NAME.into();
        lost.again_of = Some("gone".into());
        let log = log_of(vec![first, second, third, lost]);
        let rows = rows_of(jobs, &frozen, &log, JobsListLimit::Last(20));
        let first = Earlier {
            name: "Fox at first".into(),
            at: Some(NOW - 7200),
            broke_off: false,
            job: None,
        };
        let job = |id| RowKey::Job(JobId(id));
        let e = |id: &str| RowKey::Entry(id.into());
        let cases = [
            (job(1), Group::Now, Some(first.clone())),
            (job(2), Group::Now, None),
            (job(3), Group::Next, Some(first.clone())),
            (job(4), Group::Next, None),
            (job(5), Group::Recent, Some(first.clone())),
            (job(6), Group::Recent, None),
            (e("first"), Group::Recent, None),
            (e("second"), Group::Recent, Some(first)),
            (
                e("third"),
                Group::Recent,
                Some(Earlier {
                    name: "Doc second".into(),
                    at: Some(NOW - 3600),
                    broke_off: false,
                    job: None,
                }),
            ),
            (
                e("lost"),
                Group::Recent,
                Some(Earlier {
                    name: "Unsaved design".into(),
                    at: None,
                    broke_off: false,
                    job: None,
                }),
            ),
        ];
        let mut wrong = Vec::new();
        for (key, group, earlier) in cases {
            let row = rows.iter().find(|r| r.key == key).expect("a row");
            let mark = earlier.is_some().then_some(CUT_AGAIN_MARK);
            if (row.group, mark_text(row), &row.earlier) != (group, mark, &earlier) {
                wrong.push(format!("{key:?}: {:?} {:?}", mark_text(row), row.earlier));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Anybody can edit the log, and a name is laid out in every frame.
    #[test]
    fn long_names_are_cut_for_showing() {
        let long = |of: &str| of.repeat(5000);
        let mut old = entry(
            "old",
            60,
            vec![logged_step(&long("s"), &long("\u{fc}"), Some(RED))],
        );
        old.document = long("\u{1f98a}");
        old.machine = Some(long("m"));
        let mut again = old.clone();
        again.id = "again".into();
        again.again_of = Some("old".into());
        let mut live = view(1, running(), &[(&long("s"), StepState::Running)]);
        live.name = long("\u{1f98a}");
        live.machine_name = long("m");
        let mut job = frozen_job(Some(RED));
        job.steps[0].material = long("\u{fc}");
        let job = Arc::new(job);
        let frozen = move |_| Some(Arc::clone(&job));
        let log = log_of(vec![old, again]);
        let rows = rows_of(vec![live], &frozen, &log, JobsListLimit::Last(7));
        assert_eq!(rows.len(), 3);
        let mut wrong = Vec::new();
        for r in &rows {
            let (step, key) = (&r.steps[0], &r.key);
            let mut names = vec![
                ("job", &r.name, "\u{1f98a}"),
                ("machine", &r.machine, "m"),
                ("step", &step.name, "s"),
                ("machine of the step", &step.machine, "m"),
                ("material", &step.material, "\u{fc}"),
                ("swatch", &step.swatch.as_ref().unwrap().material, "\u{fc}"),
                ("swatch of the job", &r.swatches[0].material, "\u{fc}"),
            ];
            names.extend(
                r.earlier
                    .as_ref()
                    .map(|e| ("earlier", &e.name, "\u{1f98a}")),
            );
            for (what, name, of) in names {
                if *name != of.repeat(255) {
                    wrong.push(format!("{key:?} {what}: {}", name.chars().count()));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        assert_eq!(log.entries[0].document, long("\u{1f98a}"), "the log stays");
    }

    #[test]
    fn can_run_says_the_first_reason_that_fits() {
        const NOT_STORED: &str = "The data to run this job again could not be saved: disk full";
        let plain = entry("e", 60, vec![logged_step("Outline", "Vinyl", None)]);
        let mut ladder = plain.clone();
        ladder.steps.push(LoggedStep {
            ladder: Some(flatcraft_core::test_pattern::Ladder {
                start_force: 5,
                step: 2,
                count: 3,
            }),
            ..logged_step("Force 5", "Vinyl", None)
        });
        let mut test = plain.clone();
        test.test_cut = true;
        let mut both = ladder.clone();
        both.test_cut = true;
        let mut cross = plain.clone();
        cross.calibration = Some(cutlog::Calibration::Cross {
            planned_mm: [50.0, 50.0],
        });
        let no = |t: &str| CanRun::No(t.into());
        let not_stored = no(&format!("{NOT_STORED}."));
        let missing = Err(Unusable::Missing);
        let cases = [
            ("fine", &plain, Some(Ok(())), None, CanRun::Yes),
            ("not looked at", &plain, None, None, CanRun::Looking),
            (
                "missing",
                &plain,
                Some(missing),
                None,
                no(again::whats_wrong(Unusable::Missing)),
            ),
            (
                "newer",
                &plain,
                Some(Err(Unusable::Newer)),
                None,
                no(again::whats_wrong(Unusable::Newer)),
            ),
            (
                "damaged",
                &plain,
                Some(Err(Unusable::Damaged)),
                None,
                no(again::whats_wrong(Unusable::Damaged)),
            ),
            (
                "too big",
                &plain,
                Some(Err(Unusable::TooBig)),
                None,
                no(again::whats_wrong(Unusable::TooBig)),
            ),
            (
                "not stored",
                &plain,
                Some(missing),
                Some(NOT_STORED),
                not_stored.clone(),
            ),
            (
                "not stored, not looked at",
                &plain,
                None,
                Some(NOT_STORED),
                not_stored,
            ),
            ("ladder", &ladder, None, Some(NOT_STORED), no(LADDER_WHY)),
            ("test cut", &test, Some(missing), None, no(TEST_CUT_WHY)),
            ("a test cut first", &both, None, None, no(TEST_CUT_WHY)),
            ("cross", &cross, Some(missing), None, no(CROSS_WHY)),
        ];
        let mut wrong = Vec::new();
        for (name, e, kept, not_stored, want) in cases {
            let got = can_run(e, kept.as_ref(), not_stored);
            if got != want {
                wrong.push(format!("{name}: {got:?}"));
            }
            // Whether that button works here is not the row's to say.
            if matches!(&got, CanRun::No(why) if why.contains("Use these settings")) {
                wrong.push(format!("{name} names a button: {got:?}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// The row of a job of this run: what the disk said about its entry,
    /// why the runner could not save it, and for a job without an entry
    /// why there is none.
    #[test]
    fn a_row_says_whether_its_job_can_run_again() {
        let plain = Arc::new(frozen_job(None));
        let mut sim = (*plain).clone();
        sim.profile.transport = flatcraft_device::TransportSpec::Simulator;
        let sim = Arc::new(sim);
        let frozen = move |id: JobId| Some(Arc::clone(if id.0 == 7 { &sim } else { &plain }));
        let mut fine = one(1, JobState::Done);
        fine.cut_log_entry = Some("fine".into());
        fine.design_not_kept = Some("No design: junk".into());
        fine.not_ticked = Some("Not ticked: junk".into());
        let mut full = one(2, JobState::Done);
        full.cut_log_entry = Some("full".into());
        full.not_stored = Some("Not saved: disk full".into());
        let mut lost = one(3, JobState::Done);
        lost.not_stored = Some("Not saved: no log".into());
        lost.cut_log_error = Some("No log".into());
        let mut unlogged = one(4, JobState::Done);
        unlogged.cut_log_error = Some("No log".into());
        let jobs = vec![
            fine,
            full,
            lost,
            unlogged,
            one(5, JobState::Failed("plan".into())),
            one(6, running()),
            one(7, JobState::Done),
            one(8, JobState::Queued),
        ];
        let step = || vec![logged_step("Outline", "Vinyl", None)];
        let log = log_of(vec![
            entry("fine", 60, step()),
            entry("full", 60, step()),
            entry("old", 90, step()),
            entry("new", 95, step()),
        ]);
        let kept = HashMap::from([
            ("fine".to_string(), Ok(())),
            ("full".to_string(), Err(Unusable::Missing)),
            ("old".to_string(), Err(Unusable::Missing)),
        ]);
        let input = TreeInput {
            jobs,
            frozen: &frozen,
            log: &log,
            developer: false,
            tests: &HashSet::new(),
            config_dir: Path::new("/nowhere"),
            limit: JobsListLimit::Last(20),
            now: NOW,
            kept: &kept,
            stored: None,
        };
        let rows = build(input, &HashSet::new());
        let job = |id| RowKey::Job(JobId(id));
        let e = |id: &str| RowKey::Entry(id.into());
        let no = |t: &str| CanRun::No(t.into());
        let cases = [
            (e("fine"), CanRun::Yes),
            (e("full"), no("Not saved: disk full.")),
            (e("old"), no(again::whats_wrong(Unusable::Missing))),
            (e("new"), CanRun::Looking),
            (job(3), no("Not saved: no log. Send it again from Prepare.")),
            (job(4), no("No log. Send it again from Prepare.")),
            (job(5), no(NEVER_RAN)),
            (job(6), no(NOT_ENDED)),
            (job(7), no(SIMULATOR_WHY)),
            (job(8), no(NOT_ENDED)),
        ];
        let wrong: Vec<_> = cases
            .iter()
            .filter_map(|(key, want)| {
                let got = &rows.iter().find(|r| r.key == *key).expect("a row").can_run;
                (got != want).then(|| format!("{key:?}: {got:?}"))
            })
            .collect();
        assert!(wrong.is_empty(), "{wrong:#?}");
        // A missing design is said on the card and stops nothing.
        let fine = rows.iter().find(|r| r.key == e("fine")).expect("a row");
        let card = crate::ui::jobs::panel::job_card(fine, &jiff::tz::TimeZone::UTC);
        assert!(card.contains("No design: junk"), "{card}");
        // Nor does a job that could not be ticked as an earlier cut.
        assert!(card.contains("Not ticked: junk"), "{card}");
    }

    #[test]
    fn a_picked_entry_shows_from_its_data_on_disk() {
        let job = Arc::new(frozen_job(None));
        let mut done = one(1, JobState::Done);
        done.cut_log_entry = Some("live".into());
        let log = log_of(vec![
            entry("live", 60, Vec::new()),
            entry("picked", 90, Vec::new()),
            entry("other", 95, Vec::new()),
        ]);
        let source = |stored: &str| {
            let live = Arc::clone(&job);
            let frozen = move |_| Some(Arc::clone(&live));
            let rows = build(
                TreeInput {
                    jobs: vec![done.clone()],
                    frozen: &frozen,
                    log: &log,
                    developer: false,
                    tests: &HashSet::new(),
                    config_dir: Path::new("/nowhere"),
                    limit: JobsListLimit::Last(7),
                    now: NOW,
                    kept: &HashMap::new(),
                    stored: Some((stored, &job)),
                },
                &HashSet::new(),
            );
            rows.iter()
                .map(|r| match r.source {
                    Source::Live(_) => "live",
                    Source::Stored(_) => "stored",
                    Source::Logged => "logged",
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(source("picked"), ["live", "stored", "logged"]);
        assert_eq!(source("live"), ["live", "logged", "logged"]);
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
            kept: &HashMap::new(),
            stored: None,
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
                kept: &HashMap::new(),
                stored: None,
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
