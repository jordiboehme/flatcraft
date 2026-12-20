//! The jobs list: one window with the jobs of this run on top (running,
//! paused, waiting for you, in line) and the latest jobs that ended
//! below, newest first, from the cut log, so they survive a restart. How
//! many ended jobs show is the person's choice in Settings (the last few
//! jobs, or the jobs of the last few days, [`JobsListLimit`]); every job
//! stays in the journal. A table: thumbnail,
//! Job, Machine, State, When and Rating, with the filters All, Running
//! (every job that is not finished), Done and Failed (failed or stopped).
//!
//! Row actions are the Machines panel's ([`super::machines_panel::JobAsk`]):
//! Pause, Resume, Stop (asks first), Cancel, the way back to a job that
//! waits for you; after a done file job the button that shows the file
//! (dimmed when it is gone); "Rate..." for a done cut on a plotter that
//! nobody rated, which opens "How did it go?" ([`super::outcome`]).
//!
//! "Open the journal" beside Clear closes the list and opens the Journal
//! ([`super::journal_window`]), which has every job.
//!
//! It opens from the panel's "All jobs" and counts as a window for the
//! document's keys and the menus. The dialogs it opens itself (the Stop
//! question, the start check, "How did it go?") show over it; Escape
//! closes it only when none of them, no text field and no menu has the
//! keys. Rows are built again only when the jobs changed (not their
//! progress, which the live rows take as it comes), the cut log, the
//! Developer switch or the jobs list's limit changed; thumbnails are decoded and files looked for
//! once per row and opening. The runner is only called with the session
//! lock released.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use egui::{Align, Layout, Rect, RichText, Sense, Ui, Vec2, pos2, vec2};
use flatcraft_engine::cutlog::{self, CutEntry, JobEnd, Target};
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::jobs::state::{CheckReason, JobPhase, JobState, JobView, StepState};
use flatcraft_engine::machines::{self, MachineId, MachineKind};
use flatcraft_engine::prefs::JobsListLimit;

use super::groups::card;
use super::icons::Icon;
use super::machines_panel::{self, JobAsk};
use super::metrics;
use super::outcome;
use super::theme::Tokens;
use super::{Action, FlatCraftApp, IconLook, icon_button, lock};

// ---------------------------------------------------------------- texts

/// The window's title.
pub const TITLE: &str = "Jobs";
/// The accessible name of the ×.
pub const CLOSE_NAME: &str = "Close Jobs";
const CLOSE_HINT: &str = "Closes the jobs list. Escape closes it too. Your jobs go on.";
/// The filters.
pub const ALL: &str = "All";
const ALL_HINT: &str = "Shows the jobs going on now and the latest ones that ended, as many as Settings > Cutting > Jobs list shows. The journal has every job.";
pub const RUNNING: &str = "Running";
const RUNNING_HINT: &str =
    "Shows the jobs that are not finished: cutting, paused, waiting for you or in line.";
pub const DONE: &str = "Done";
const DONE_HINT: &str = "Shows the jobs that went through to the end.";
pub const FAILED: &str = "Failed";
const FAILED_HINT: &str = "Shows the jobs that did not finish: a send that failed, a job you stopped, or one cancelled on the plotter.";
/// The column heads.
pub const COL_JOB: &str = "Job";
pub const COL_MACHINE: &str = "Machine";
pub const COL_STATE: &str = "State";
pub const COL_WHEN: &str = "When";
pub const COL_RATING: &str = "Rating";
/// "Rate..." and its card.
pub const RATE: &str = "Rate...";
pub const RATE_HINT: &str = "Opens \"How did it go?\" for this cut: did it go through, and is the backing or the mat cut? On a job FlatCraft wrote for your plotter, a step that worked becomes your setting, and every answer teaches FlatCraft. An export for another app changes no setting.";
/// The rating cell of a cut that cannot be rated.
pub const NOT_RATED: &str = "Not rated";
/// Why the button that shows a file is dimmed.
pub const MISSING: &str = "The file was moved or deleted.";
const SHOW_HINT: &str = "Opens the folder of the file this job wrote, with the file selected.";
/// The When of a job that is going on.
pub const NOW: &str = "Now";
/// The state of a job you stopped.
pub(crate) const STOPPED: &str = "Stopped";
/// The state of a job cancelled on the plotter's touchscreen.
pub const CANCELLED_AT_PLOTTER: &str = "Cancelled on the plotter";
/// The first line of the card of [`CANCELLED_AT_PLOTTER`].
const CANCELLED_WHILE_CUT: &str =
    "Someone cancelled this job on the plotter's touchscreen while it cut.";
/// The last line of the card of [`CANCELLED_AT_PLOTTER`].
const CANCELLED_NO_RATING: &str = "There is no finished cut, so it cannot be rated.";

/// The line the card of a job cancelled on the plotter adds for the `n`
/// steps after the cancelled one, which were not sent.
pub fn not_sent_line(n: usize) -> String {
    match n {
        1 => "The next step was not sent.".to_string(),
        n => format!("The {n} steps after it were not sent."),
    }
}

/// The card of [`CANCELLED_AT_PLOTTER`], with [`not_sent_line`] only when
/// `not_sent` later steps of the job were not sent (a job of one step has
/// none to talk about).
pub fn cancelled_card(not_sent: usize) -> String {
    match not_sent {
        0 => format!("{CANCELLED_WHILE_CUT} {CANCELLED_NO_RATING}"),
        n => format!(
            "{CANCELLED_WHILE_CUT} {} {CANCELLED_NO_RATING}",
            not_sent_line(n)
        ),
    }
}
/// The card of a logged job whose line does not say how it ended.
pub const NO_END: &str = "The cut log does not say how this job ended, so FlatCraft counts it as not finished. Send it again if you need it.";
/// Clear and its card.
pub const CLEAR: &str = "Clear";
pub const CLEAR_CARD: &str = "Takes the finished jobs of this session off the list: done, failed, stopped and cancelled on the plotter. Jobs that run, wait for you or wait in line stay. The cut log on disk is not touched, and Undo clear brings the rows back.";
/// What Clear turns into until the window closes, and its card.
pub const UNDO_CLEAR: &str = "Undo clear";
pub const UNDO_CLEAR_CARD: &str = "Brings back the rows you just cleared.";
/// "Open the journal" and its card.
pub const OPEN_JOURNAL: &str = "Open the journal";
pub const OPEN_JOURNAL_CARD: &str = "Opens the journal: every job you ever sent, with its file and settings, so you can find it and make it again. This list shows only the latest ones.";
/// Why Clear is dimmed.
pub const NOTHING_TO_CLEAR: &str = "No finished jobs from this session to clear yet.";
const NO_JOBS: &str = "No jobs yet. Send one from Prepare, and it shows up here.";
const NONE_HERE: &str = "No jobs here. Pick All to see every job.";
pub const PICTURE_NAME: &str = "Job picture";

// ---------------------------------------------------------------- sizes

/// The window's size on a large screen (a fixed size, see
/// docs/design/ui-rules.md).
const SIZE: Vec2 = vec2(1040.0, 600.0);
/// The height of a row.
pub const ROW_H: f32 = metrics::ROW + metrics::SPACE_8;
/// The thumbnail, a square.
const THUMB: f32 = metrics::ROW;
/// The largest side of a row picture's texture: twice its drawn size,
/// sharp on a Retina screen.
pub const THUMB_TEXTURE_PX: usize = 2 * metrics::ROW as usize;
/// The columns (fixed sizes, see docs/design/ui-rules.md); the actions
/// take the rest.
const JOB_W: f32 = 184.0;
const MACHINE_W: f32 = 152.0;
const STATE_W: f32 = 180.0;
const WHEN_W: f32 = 112.0;
const RATING_W: f32 = 88.0;
const PAD: f32 = metrics::WINDOW_PAD;
const BAR: f32 = metrics::WINDOW_BAR;
const MARGIN: f32 = metrics::SPACE_16;

/// Room the actions keep in a narrow window: "Open the start check"
/// and Cancel side by side.
const ACTIONS_W: f32 = 216.0;

/// The widths of the columns that give way in a narrow window.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Cols {
    job: f32,
    machine: f32,
    state: f32,
}

/// The columns in a table `width` wide: Job, Machine and State at their
/// size, or narrower together so the actions keep [`ACTIONS_W`].
fn columns(width: f32, gap: f32) -> Cols {
    let fixed = THUMB + WHEN_W + RATING_W + 6.0 * gap;
    let flex = JOB_W + MACHINE_W + STATE_W;
    let share = ((width - fixed - ACTIONS_W) / flex).clamp(0.0, 1.0);
    Cols {
        job: JOB_W * share,
        machine: MACHINE_W * share,
        state: STATE_W * share,
    }
}

/// The window's size on a screen of `screen`.
pub fn window_size(screen: Vec2) -> Vec2 {
    SIZE.min(screen - vec2(2.0 * MARGIN, 2.0 * MARGIN))
}

// ---------------------------------------------------------------- state

/// Which rows show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    /// Every job that is not finished.
    Running,
    Done,
    /// Failed or stopped.
    Failed,
}

impl Filter {
    const EVERY: [Filter; 4] = [Filter::All, Filter::Running, Filter::Done, Filter::Failed];

    fn label(self) -> &'static str {
        match self {
            Filter::All => ALL,
            Filter::Running => RUNNING,
            Filter::Done => DONE,
            Filter::Failed => FAILED,
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Filter::All => ALL_HINT,
            Filter::Running => RUNNING_HINT,
            Filter::Done => DONE_HINT,
            Filter::Failed => FAILED_HINT,
        }
    }

    fn holds(self, end: &End) -> bool {
        match self {
            Filter::All => true,
            Filter::Running => *end == End::Active,
            Filter::Done => *end == End::Done,
            Filter::Failed => {
                matches!(end, End::Failed(_) | End::Stopped | End::CancelledAtPlotter)
            }
        }
    }
}

/// Where a row's job is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum End {
    /// Not finished: the live job says more.
    Active,
    Done,
    Failed(String),
    Stopped,
    /// Cancelled on the plotter's touchscreen: never rated.
    CancelledAtPlotter,
}

/// What a row is about.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum RowKey {
    Job(JobId),
    Entry(String),
}

/// Where a row's picture comes from.
#[derive(Debug, Clone)]
enum Thumb {
    None,
    Png(Arc<Vec<u8>>),
    File(PathBuf),
}

/// One row of the table.
#[derive(Debug, Clone)]
struct Row {
    key: RowKey,
    name: String,
    machine: String,
    /// The job of this run that is not finished.
    live: Option<JobView>,
    end: End,
    /// When it ended, in seconds since 1970 (0 when not known), read
    /// once when the row is built.
    at: i64,
    /// The file a done file job wrote.
    file: Option<PathBuf>,
    /// The rated cut's word and its card ([`outcome::rating_word`],
    /// [`outcome::rating_card`]).
    rating: Option<(&'static str, String)>,
    /// The cut log entry "Rate..." asks about.
    rate: Option<String>,
    /// Why a done cut is not rated.
    not_rated: Option<&'static str>,
    /// How many steps were never sent (a job cancelled on the plotter).
    not_sent: usize,
    thumb: Thumb,
}

/// The jobs list's state in the window.
#[derive(Default)]
pub struct JobsWindow {
    pub open: bool,
    pub filter: Filter,
    /// Where the window was drawn last frame.
    pub rect: Option<Rect>,
    /// At the end of the last frame a text field or a menu had the keys:
    /// that Escape was theirs.
    keys_taken: bool,
    /// What the rows were built from: the runner (its address), the
    /// shape of its jobs ([`shape`]: not their progress), the cut log
    /// (held, so a new read is a new log) and the Developer switch.
    built: Option<Built>,
    /// The runner revision the live rows were last read at.
    read_at: Option<(usize, u64)>,
    /// How often the rows were built, for tests.
    builds: u64,
    rows: Vec<Row>,
    cache: Cache,
    /// The rows Clear took off the list: the finished jobs of this
    /// session and their cut log entries. Kept while FlatCraft runs; only
    /// the view changes.
    cleared: HashSet<RowKey>,
    /// The keys the last Clear added, for Undo clear. Dropped when the
    /// window closes.
    undo: Option<HashSet<RowKey>>,
    /// The keys of this session's finished jobs at the last build, also
    /// those not listed.
    finished: HashSet<RowKey>,
}

/// What the rows look up once per opening.
#[derive(Default)]
struct Cache {
    /// The decoded thumbnails, by row; `None` when there is none.
    thumbs: HashMap<RowKey, Option<egui::TextureHandle>>,
    /// Whether each file shown is still there, checked once per opening.
    exists: HashMap<PathBuf, bool>,
}

impl std::fmt::Debug for JobsWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobsWindow")
            .field("open", &self.open)
            .field("filter", &self.filter)
            .field("rows", &self.rows.len())
            .finish_non_exhaustive()
    }
}

impl JobsWindow {
    /// Opens the window. Files and pictures are looked at again.
    pub fn show(&mut self) {
        self.open = true;
        self.cache = Cache::default();
        self.built = None;
        self.read_at = None;
    }

    /// How often the rows were built since the window was made (tests:
    /// progress alone never builds them again).
    #[doc(hidden)]
    pub fn builds(&self) -> u64 {
        self.builds
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
        self.undo = None;
        self.rect = None;
        self.keys_taken = false;
        self.cache = Cache::default();
    }

    /// How many rows the All filter shows: the panel's "All jobs (n)".
    pub fn count(&self) -> usize {
        self.rows.len()
    }

    /// Whether a listed row is a finished job of this session: what Clear
    /// would take off.
    fn can_clear(&self) -> bool {
        self.rows.iter().any(|r| self.finished.contains(&r.key))
    }

    /// Clear: takes the listed finished jobs of this session off the list,
    /// and replaces the undo. Rows the list does not show (a test machine
    /// job with Developer off) stay as they are. Nothing is deleted.
    fn clear(&mut self) {
        let added: HashSet<RowKey> = self
            .rows
            .iter()
            .map(|r| &r.key)
            .filter(|k| self.finished.contains(*k) && !self.cleared.contains(*k))
            .cloned()
            .collect();
        self.cleared.extend(added.iter().cloned());
        self.undo = Some(added);
        self.built = None;
    }

    /// Undo clear: brings back exactly the rows the last Clear took off.
    fn undo_clear(&mut self) {
        if let Some(added) = self.undo.take() {
            self.cleared.retain(|k| !added.contains(k));
            self.built = None;
        }
    }
}

/// The keys of the jobs of this session that are not active: their own
/// row and, when they have one, their cut log entry's.
fn finished_keys(jobs: &[JobView]) -> HashSet<RowKey> {
    jobs.iter()
        .filter(|j| !j.state.is_active())
        .flat_map(|j| {
            std::iter::once(RowKey::Job(j.id)).chain(j.cut_log_entry.clone().map(RowKey::Entry))
        })
        .collect()
}

impl Cache {
    fn thumb(&mut self, ctx: &egui::Context, row: &Row) -> Option<egui::TextureHandle> {
        if let Some(t) = self.thumbs.get(&row.key) {
            return t.clone();
        }
        // A job that is still prepared has no picture yet: not kept, so
        // it shows once the job is planned.
        if matches!(&row.thumb, Thumb::Png(b) if b.is_empty()) {
            return None;
        }
        let bytes = match &row.thumb {
            Thumb::None => None,
            Thumb::Png(b) => Some(b.as_ref().clone()),
            Thumb::File(p) => std::fs::read(p).ok(),
        };
        let name = match &row.key {
            RowKey::Job(id) => format!("flatcraft-jobs-job-{}", id.0),
            RowKey::Entry(e) => format!("flatcraft-jobs-entry-{e}"),
        };
        let tex = bytes.and_then(|b| decode_thumbnail(ctx, &b, name));
        self.thumbs.insert(row.key.clone(), tex.clone());
        tex
    }

    fn there(&mut self, file: &std::path::Path) -> bool {
        *self
            .exists
            .entry(file.to_path_buf())
            .or_insert_with(|| file.exists())
    }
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

/// How many steps of a logged job were never sent (a job cancelled on
/// the plotter), for [`cancelled_card`].
pub(crate) fn not_sent_of(e: &CutEntry) -> usize {
    e.steps
        .iter()
        .filter(|s| s.state == StepState::Pending)
        .count()
}

/// Decodes a job picture (a PNG) and uploads it as the texture `name`,
/// shrunk so its larger side is at most [`THUMB_TEXTURE_PX`]: a row draws
/// it at [`metrics::ROW`], and a full-size picture would hold about 400 KB
/// per row. `None` when the bytes are not a PNG.
pub(crate) fn decode_thumbnail(
    ctx: &egui::Context,
    png: &[u8],
    name: String,
) -> Option<egui::TextureHandle> {
    let p = shrink(
        tiny_skia::Pixmap::decode_png(png).ok()?,
        THUMB_TEXTURE_PX as u32,
    );
    let image = egui::ColorImage::from_rgba_premultiplied(
        [p.width() as usize, p.height() as usize],
        p.data(),
    );
    Some(ctx.load_texture(name, image, egui::TextureOptions::LINEAR))
}

/// `p` scaled down so its larger side is at most `max` pixels; as it is
/// when it is that small already.
fn shrink(p: tiny_skia::Pixmap, max: u32) -> tiny_skia::Pixmap {
    let side = p.width().max(p.height());
    if side <= max {
        return p;
    }
    let scale = max as f32 / side as f32;
    let w = ((p.width() as f32 * scale).round() as u32).max(1);
    let h = ((p.height() as f32 * scale).round() as u32).max(1);
    let Some(mut out) = tiny_skia::Pixmap::new(w, h) else {
        return p;
    };
    let paint = tiny_skia::PixmapPaint {
        quality: tiny_skia::FilterQuality::Bicubic,
        ..tiny_skia::PixmapPaint::default()
    };
    out.draw_pixmap(
        0,
        0,
        p.as_ref(),
        &paint,
        tiny_skia::Transform::from_scale(w as f32 / p.width() as f32, h as f32 / p.height() as f32),
        None,
    );
    out
}

fn entry_row(e: &CutEntry, config_dir: &std::path::Path) -> Row {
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
    Row {
        key: RowKey::Entry(e.id.clone()),
        name: e.document.clone(),
        machine: e.machine.clone().unwrap_or_else(|| e.plotter.clone()),
        live: None,
        end,
        at: seconds(Some(&e.date)),
        file,
        rating: outcome::rating_word(e).map(|w| (w, outcome::rating_card(e))),
        rate: rate_of(e),
        not_rated: not_rated(e),
        not_sent: not_sent_of(e),
        thumb: cutlog::thumbnail_path(config_dir, e).map_or(Thumb::None, Thumb::File),
    }
}

fn job_row(j: JobView) -> Row {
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
    Row {
        key: RowKey::Job(j.id),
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
        live: j.state.is_active().then_some(j),
    }
}

/// What the rows were built from.
struct Built {
    runner: usize,
    shape: u64,
    log: Arc<cutlog::CutLog>,
    developer: bool,
    limit: JobsListLimit,
}

/// The shape of the jobs: which jobs there are, their states (a wait with
/// its reason), their steps' states, their cut log entries and files.
/// Progress and time left are left out: they change on every tick and
/// are read into the live rows without a new build.
fn shape(jobs: &[JobView]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for j in jobs {
        j.id.hash(&mut h);
        std::mem::discriminant(&j.state).hash(&mut h);
        match &j.state {
            JobState::Waiting(c) => format!("{:?}", c.reason).hash(&mut h),
            JobState::Failed(why) => why.hash(&mut h),
            JobState::Running { step, .. } | JobState::Paused { step, .. } => step.hash(&mut h),
            _ => {}
        }
        for (_, st) in &j.steps {
            std::mem::discriminant(st).hash(&mut h);
        }
        j.cut_log_entry.hash(&mut h);
        j.files.hash(&mut h);
        j.thumbnail.len().hash(&mut h);
        j.name.hash(&mut h);
        j.machine_name.hash(&mut h);
    }
    h.finish()
}

/// A time of the log as seconds, for sorting; 0 when it is not one.
fn seconds(when: Option<&str>) -> i64 {
    when.and_then(|w| w.parse::<jiff::Timestamp>().ok())
        .map_or(0, jiff::Timestamp::as_second)
}

/// The rows: the jobs of this run that are not finished on top, oldest
/// first, then the ended ones, newest first: the cut log's entries and
/// the jobs that ended without one (a plan that failed, a log that could
/// not be written). Cancelled jobs never ran and are left out, and so is
/// a job whose entry was removed from the journal; ended test machine
/// jobs show only with the Developer switch on. Of the ended rows only
/// the latest ones show, as `limit` says (`now` in seconds since 1970).
/// The limit is taken before the rows Clear took off (`cleared`, also the
/// cut log entry of a cleared job) are left out, so a Clear never fills
/// the list back up with older jobs.
#[allow(clippy::too_many_arguments)]
fn build(
    jobs: Vec<JobView>,
    log: &cutlog::CutLog,
    developer: bool,
    tests: &HashSet<MachineId>,
    config_dir: &std::path::Path,
    cleared: &HashSet<RowKey>,
    limit: JobsListLimit,
    now: i64,
) -> Vec<Row> {
    let in_log: HashSet<&str> = log.entries.iter().map(|e| e.id.as_str()).collect();
    let mut cleared = cleared.clone();
    for j in &jobs {
        if let Some(e) = &j.cut_log_entry
            && cleared.contains(&RowKey::Job(j.id))
        {
            cleared.insert(RowKey::Entry(e.clone()));
        }
    }
    let mut active = Vec::new();
    let mut ended = Vec::new();
    for j in jobs {
        if j.state.is_active() {
            active.push(job_row(j));
            continue;
        }
        let logged = j
            .cut_log_entry
            .as_deref()
            .is_some_and(|e| in_log.contains(e) || log.removed.contains(e));
        if j.state == JobState::Cancelled || logged || (tests.contains(&j.machine) && !developer) {
            continue;
        }
        ended.push(job_row(j));
    }
    for e in log.entries.iter().rev() {
        if e.is_test() && !developer {
            continue;
        }
        ended.push(entry_row(e, config_dir));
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
    active.extend(ended);
    active
}

// ---------------------------------------------------------------- texts of a row

/// The state line of a live job, and whether it waits for the person.
fn live_state(j: &JobView) -> (String, bool) {
    let count = j.steps.len();
    let at = |step: usize, progress: f64| {
        if count > 1 {
            machines_panel::step_line(step, count, progress)
        } else {
            machines_panel::percent(progress)
        }
    };
    match &j.state {
        // A plotter over USB: what goes down the cable, then what the
        // plotter does with it.
        JobState::Running {
            step,
            progress,
            left_s,
            phase,
        } if j.usb => match phase {
            JobPhase::Sending => (format!("Sending {}", at(*step, *progress)), false),
            JobPhase::Cutting if count > 1 => (
                machines_panel::of_step(*step, count, &machines_panel::cut_left(*left_s)),
                false,
            ),
            JobPhase::Cutting => (machines_panel::cut_left(*left_s), false),
            JobPhase::PausedOnPlotter => (machines_panel::PAUSED_ON_PLOTTER.to_string(), true),
        },
        JobState::Running { step, progress, .. } => {
            (format!("Cutting {}", at(*step, *progress)), false)
        }
        JobState::Paused { step, progress } => {
            (format!("Paused at {}", at(*step, *progress)), true)
        }
        JobState::Waiting(c) => (
            match c.reason {
                CheckReason::Folder => machines_panel::WAITING_FOLDER,
                CheckReason::NextStep => machines_panel::WAITING_STEP,
                _ => machines_panel::WAITING_CHECK,
            }
            .to_string(),
            true,
        ),
        JobState::Preparing => (machines_panel::PREPARING.to_string(), false),
        _ => (machines_panel::QUEUED.to_string(), false),
    }
}

/// The title of the card of a job of several steps.
pub const STEPS_CARD: &str = "Steps of this job";

/// The steps of a live job of several steps, one per line with how far
/// each got, for its state's card; `None` for a job of one step.
pub fn steps_text(steps: &[(String, StepState)]) -> Option<String> {
    (steps.len() > 1).then(|| {
        steps
            .iter()
            .enumerate()
            .map(|(i, (name, st))| {
                let how = match st {
                    StepState::Pending => "to come",
                    StepState::Running => "running",
                    StepState::Done => "done",
                    StepState::Failed => "failed",
                    StepState::Stopped => "stopped",
                };
                format!("{}. {name} - {how}", i + 1)
            })
            .collect::<Vec<_>>()
            .join("\n")
    })
}

/// What the person asked for in the window this frame.
enum Do {
    Close,
    Filter(Filter),
    Job(JobAsk),
    Reveal(PathBuf),
    Rate(String),
    Clear,
    Undo,
    OpenJournal,
}

// ---------------------------------------------------------------- drawing

/// A cell of `w` points in a row.
fn cell<R>(ui: &mut Ui, w: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.allocate_ui_with_layout(vec2(w, ROW_H), Layout::left_to_right(Align::Center), |ui| {
        ui.set_width(w);
        ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
        add(ui)
    })
    .inner
}

/// A text in a cell, cut short with "..." when it is too long.
fn text(ui: &mut Ui, text: RichText) -> egui::Response {
    ui.add(egui::Label::new(text).truncate())
}

/// A row's picture; without one, the square with the file icon in it
/// (small and dimmed, like Home's recipe rows).
pub(crate) fn picture(ui: &mut Ui, t: &Tokens, tex: Option<egui::TextureHandle>) {
    let size = Vec2::splat(THUMB);
    let r = match tex {
        Some(tex) => ui.add(
            egui::Image::from_texture(egui::load::SizedTexture::new(tex.id(), size))
                .fit_to_exact_size(size)
                .corner_radius(t.radius),
        ),
        None => {
            let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
            ui.painter().rect_filled(rect, t.radius, t.surface);
            let icon = super::icons::texture_colored(
                ui.ctx(),
                super::icons::Icon::SvgFile,
                metrics::ICON_SMALL,
                t.text_dim,
            );
            egui::Image::from_texture(egui::load::SizedTexture::new(
                icon.id(),
                Vec2::splat(metrics::ICON_SMALL),
            ))
            .paint_at(
                ui,
                egui::Rect::from_center_size(rect.center(), Vec2::splat(metrics::ICON_SMALL)),
            );
            r
        }
    };
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, PICTURE_NAME));
}

/// A small text button with its card and an optional reason that dims
/// it.
fn button(ui: &mut Ui, label: &str, hint: &str, why: Option<&str>) -> bool {
    let r = ui.add_enabled(why.is_none(), egui::Button::new(label));
    card(&r, label, hint, why, false);
    r.clicked()
}

fn row_ui(
    ui: &mut Ui,
    t: &Tokens,
    st: &mut Cache,
    row: &Row,
    cols: Cols,
    (now, tz): (u64, &jiff::tz::TimeZone),
    out: &mut Vec<Do>,
) {
    ui.horizontal(|ui| {
        ui.set_height(ROW_H);
        let tex = st.thumb(ui.ctx(), row);
        cell(ui, THUMB, |ui| picture(ui, t, tex));
        cell(ui, cols.job, |ui| {
            text(ui, RichText::new(&row.name).color(t.text).strong());
        });
        cell(ui, cols.machine, |ui| {
            text(ui, RichText::new(&row.machine).color(t.text_dim));
        });
        cell(ui, cols.state, |ui| match (&row.live, &row.end) {
            (Some(j), _) => {
                let (line, waits) = live_state(j);
                let ink = if waits { t.warn_text } else { t.text };
                let r = text(ui, RichText::new(line).color(ink));
                if let Some(steps) = steps_text(&j.steps) {
                    card(&r, STEPS_CARD, &steps, None, false);
                }
            }
            (None, End::Failed(why)) => {
                let r = text(ui, RichText::new(FAILED).color(t.warn_text));
                card(&r, FAILED, why, None, false);
            }
            (None, End::Stopped) => {
                text(ui, RichText::new(STOPPED).color(t.text_dim));
            }
            (None, End::CancelledAtPlotter) => {
                let r = text(ui, RichText::new(CANCELLED_AT_PLOTTER).color(t.text_dim));
                card(
                    &r,
                    CANCELLED_AT_PLOTTER,
                    &cancelled_card(row.not_sent),
                    None,
                    false,
                );
            }
            (None, _) => {
                text(ui, RichText::new(DONE).color(t.text));
            }
        });
        cell(ui, WHEN_W, |ui| {
            let when = match (&row.live, u64::try_from(row.at)) {
                (Some(_), _) => NOW.to_string(),
                (None, Ok(then)) => super::home::ago_title(now, then),
                (None, Err(_)) => String::new(),
            };
            let r = text(ui, RichText::new(&when).color(t.text_dim));
            // A finished job's card has the full date.
            if row.live.is_none()
                && !when.is_empty()
                && let Ok(ts) = jiff::Timestamp::from_second(row.at)
            {
                let full = super::journal_window::sent_at(ts, tz);
                card(&r, &when, &full, None, false);
            }
        });
        cell(ui, RATING_W, |ui| {
            if let Some((word, what)) = &row.rating {
                let r = text(ui, RichText::new(*word).color(t.text));
                card(&r, word, what, None, false);
            } else if let Some(why) = row.not_rated {
                let r = text(ui, RichText::new(NOT_RATED).color(t.text_dim));
                card(&r, NOT_RATED, why, None, false);
            }
        });
        // The actions take the rest.
        ui.horizontal(|ui| {
            if let Some(j) = &row.live {
                for ask in machines_panel::job_buttons(ui, j) {
                    out.push(Do::Job(ask));
                }
                return;
            }
            if let Some(file) = &row.file {
                let why = (!st.there(file)).then_some(MISSING);
                if button(ui, super::files::show_in_label(), SHOW_HINT, why) {
                    out.push(Do::Reveal(file.clone()));
                }
            }
            if let Some(entry) = &row.rate
                && button(ui, RATE, RATE_HINT, None)
            {
                out.push(Do::Rate(entry.clone()));
            }
        });
    });
}

/// Draws the window and returns what the person asked for.
fn draw(ctx: &egui::Context, app: &mut FlatCraftApp) -> Vec<Do> {
    let mut out = Vec::new();
    let t = app.tokens;
    let now = (app.wall_clock)()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    // Looked up once a frame, for the full dates in the When cards.
    let tz = jiff::tz::TimeZone::system();
    // Escape closes the window, unless a text field, a menu or a dialog
    // it opened has it.
    let others = super::dialog_open(app);
    let st = &mut app.ui.jobs;
    let idle = !st.keys_taken && !ctx.egui_wants_keyboard_input() && !egui::Popup::is_any_open(ctx);
    let size = window_size(ctx.content_rect().size());
    let shown: Vec<usize> = st
        .rows
        .iter()
        .enumerate()
        .filter(|(_, r)| st.filter.holds(&r.end))
        .map(|(i, _)| i)
        .collect();
    let frame = egui::Frame::new()
        .fill(t.panel)
        .stroke(egui::Stroke::new(metrics::HAIRLINE, t.border))
        .corner_radius(t.ribbon_radius * 3)
        .inner_margin(0);
    let modal = egui::Modal::new(egui::Id::unique("flatcraft-jobs-window"))
        .frame(frame)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            st.rect = Some(rect);
            let header = Rect::from_min_size(rect.min, vec2(size.x, BAR));
            let body = Rect::from_min_max(pos2(rect.left(), header.bottom()), rect.max);
            let stroke = egui::Stroke::new(metrics::HAIRLINE, t.border);
            ui.painter().hline(rect.x_range(), header.bottom(), stroke);
            ui.painter().text(
                pos2(header.left() + PAD, header.center().y),
                egui::Align2::LEFT_CENTER,
                TITLE,
                metrics::title(),
                t.text,
            );
            let title = ui.interact(
                header,
                egui::Id::unique("flatcraft-jobs-title"),
                Sense::hover(),
            );
            title.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, TITLE));
            let x_rect = Rect::from_center_size(
                pos2(
                    header.right() - metrics::CLOSE_INSET - metrics::CLOSE_BUTTON / 2.0,
                    header.center().y,
                ),
                Vec2::splat(metrics::CLOSE_BUTTON),
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(x_rect), |ui| {
                let x = icon_button(
                    ui,
                    Icon::Close,
                    IconLook::Flat,
                    CLOSE_NAME,
                    CLOSE_HINT,
                    None,
                );
                if x.clicked() {
                    out.push(Do::Close);
                }
            });
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(body.shrink2(vec2(PAD, metrics::SPACE_12)))
                    .layout(Layout::top_down(Align::Min)),
                |ui| {
                    ui.set_clip_rect(body);
                    let cols = columns(ui.available_width(), ui.spacing().item_spacing.x);
                    // The filters, and Clear on the right.
                    let can_clear = st.can_clear();
                    let undo = st.undo.is_some();
                    ui.horizontal(|ui| {
                        for f in Filter::EVERY {
                            let on = st.filter == f;
                            let r = ui.add(egui::Button::new(f.label()).selected(on));
                            card(&r, f.label(), f.hint(), None, false);
                            if r.clicked() && !on {
                                out.push(Do::Filter(f));
                            }
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if undo && button(ui, UNDO_CLEAR, UNDO_CLEAR_CARD, None) {
                                out.push(Do::Undo);
                            }
                            // Beside Undo clear only once there is
                            // something new to clear: a new Clear takes
                            // the undo's place.
                            if (!undo || can_clear)
                                && button(
                                    ui,
                                    CLEAR,
                                    CLEAR_CARD,
                                    (!can_clear).then_some(NOTHING_TO_CLEAR),
                                )
                            {
                                out.push(Do::Clear);
                            }
                            if button(ui, OPEN_JOURNAL, OPEN_JOURNAL_CARD, None) {
                                out.push(Do::OpenJournal);
                            }
                        });
                    });
                    ui.add_space(metrics::SPACE_8);
                    // The column heads.
                    ui.horizontal(|ui| {
                        cell(ui, THUMB, |_| {});
                        for (head, w) in [
                            (COL_JOB, cols.job),
                            (COL_MACHINE, cols.machine),
                            (COL_STATE, cols.state),
                            (COL_WHEN, WHEN_W),
                            (COL_RATING, RATING_W),
                        ] {
                            cell(ui, w, |ui| {
                                text(
                                    ui,
                                    RichText::new(head)
                                        .font(metrics::caption())
                                        .color(t.text_dim),
                                );
                            });
                        }
                    });
                    let line = ui.cursor().top();
                    ui.painter().hline(ui.max_rect().x_range(), line, stroke);
                    if shown.is_empty() {
                        ui.add_space(metrics::SPACE_8);
                        let empty = if st.rows.is_empty() {
                            NO_JOBS
                        } else {
                            NONE_HERE
                        };
                        ui.label(RichText::new(empty).color(t.text_dim));
                        return;
                    }
                    // No room between rows, set before `show_rows`: it
                    // counts a row as ROW_H plus this spacing.
                    ui.spacing_mut().item_spacing.y = 0.0;
                    egui::ScrollArea::vertical()
                        .id_salt("flatcraft-jobs-rows")
                        .auto_shrink([false, false])
                        .show_rows(ui, ROW_H, shown.len(), |ui, range| {
                            for &i in &shown[range] {
                                let row = &st.rows[i];
                                ui.push_id(&row.key, |ui| {
                                    row_ui(ui, &t, &mut st.cache, row, cols, (now, &tz), &mut out);
                                });
                            }
                        });
                },
            );
        });
    if idle
        && !others
        && modal.is_top_modal
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        out.push(Do::Close);
    }
    st.keys_taken = ctx.egui_wants_keyboard_input() || egui::Popup::is_any_open(ctx);
    out
}

// ---------------------------------------------------------------- app

impl FlatCraftApp {
    /// Builds the rows again when the runner, the cut log, the
    /// Developer switch or the jobs list's limit changed, while the window or the Machines panel
    /// (its "All jobs (n)") is open. Never call it while holding the
    /// session lock.
    pub(crate) fn pump_jobs_list(&mut self) {
        if !self.ui.jobs.open && !self.machines_open() {
            return;
        }
        let (runner, log, developer, limit) = {
            let s = lock(&self.session);
            (
                Arc::clone(&s.jobs),
                s.cut_log(),
                s.prefs.developer,
                s.prefs.jobs_list,
            )
        };
        let at = (Arc::as_ptr(&runner) as usize, runner.revision());
        let same_rest = self.ui.jobs.built.as_ref().is_some_and(|b| {
            b.runner == at.0
                && Arc::ptr_eq(&b.log, &log)
                && b.developer == developer
                && b.limit == limit
        });
        if same_rest && self.ui.jobs.read_at == Some(at) {
            return;
        }
        let jobs = runner.jobs();
        let shape = shape(&jobs);
        self.ui.jobs.read_at = Some(at);
        if same_rest
            && self
                .ui
                .jobs
                .built
                .as_ref()
                .is_some_and(|b| b.shape == shape)
        {
            // Only progress moved: the live rows take it, nothing is
            // built again.
            let fresh: HashMap<JobId, JobView> = jobs
                .into_iter()
                .filter(|j| j.state.is_active())
                .map(|j| (j.id, j))
                .collect();
            for row in &mut self.ui.jobs.rows {
                let Some(live) = &mut row.live else { break };
                if let Some(j) = fresh.get(&live.id) {
                    *live = j.clone();
                }
            }
            return;
        }
        let (mut tests, config_dir) = {
            let s = lock(&self.session);
            let tests: HashSet<MachineId> = s
                .machines
                .list
                .iter()
                .filter(|m| {
                    s.profiles
                        .plotter(&m.profile_id)
                        .is_ok_and(|p| machines::kind(&p) == MachineKind::Test)
                })
                .map(|m| m.id.clone())
                .collect();
            (tests, s.config_dir.clone())
        };
        // A job whose machine left the list says its kind itself.
        for j in &jobs {
            if !tests.contains(&j.machine)
                && runner
                    .frozen(j.id)
                    .is_some_and(|f| machines::kind(&f.profile) == MachineKind::Test)
            {
                tests.insert(j.machine.clone());
            }
        }
        let now = (self.wall_clock)()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        let w = &mut self.ui.jobs;
        w.finished = finished_keys(&jobs);
        w.rows = build(
            jobs,
            &log,
            developer,
            &tests,
            &config_dir,
            &w.cleared,
            limit,
            now,
        );
        w.builds += 1;
        w.built = Some(Built {
            runner: at.0,
            shape,
            log,
            developer,
            limit,
        });
        // Forget the pictures of rows no longer listed.
        let keys: HashSet<&RowKey> = w.rows.iter().map(|r| &r.key).collect();
        w.cache.thumbs.retain(|k, _| keys.contains(k));
    }

    /// Draws the jobs list while it is open and does what the person
    /// asked for, with the session lock released.
    pub(crate) fn jobs_window(&mut self, ctx: &egui::Context) {
        if !self.ui.jobs.open {
            return;
        }
        let asked = draw(ctx, self);
        for a in asked {
            match a {
                Do::Close => {
                    self.ui.jobs.close();
                    return;
                }
                Do::Filter(f) => self.ui.jobs.filter = f,
                Do::Job(ask) => self.act_on_job(ask),
                Do::Reveal(file) => self.apply(ctx, vec![Action::Reveal(file)]),
                Do::Rate(entry) => self.rate(&entry),
                Do::Clear => {
                    self.ui.jobs.clear();
                    self.pump_jobs_list();
                }
                Do::Undo => {
                    self.ui.jobs.undo_clear();
                    self.pump_jobs_list();
                }
                Do::OpenJournal => {
                    self.open_journal();
                    ctx.request_repaint();
                    return;
                }
            }
            ctx.request_repaint();
        }
    }

    /// "Rate..." of a row: opens "How did it go?" for the cut log entry
    /// `entry`, read again, when it can still be rated and no other dialog
    /// is open.
    fn rate(&mut self, entry: &str) {
        if super::dialog_open(self) {
            return;
        }
        let s = lock(&self.session);
        let log = s.cut_log();
        let asked = log
            .get(entry)
            .filter(|e| outcome::can_rate(e))
            .and_then(|e| outcome::RatingDialog::about(e, &s));
        drop(s);
        if let Some(d) = asked {
            self.ui.outcome = Some(d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        tiny_skia::Pixmap::new(w, h).unwrap().encode_png().unwrap()
    }

    #[test]
    fn a_row_picture_is_uploaded_small() {
        let ctx = egui::Context::default();
        let big = decode_thumbnail(&ctx, &png(320, 160), "big".into()).unwrap();
        assert_eq!(big.resolution(), [THUMB_TEXTURE_PX, THUMB_TEXTURE_PX / 2]);
        let small = decode_thumbnail(&ctx, &png(20, 10), "small".into()).unwrap();
        assert_eq!(
            small.resolution(),
            [20, 10],
            "a small picture stays as it is"
        );
        assert!(decode_thumbnail(&ctx, b"not a png", "x".into()).is_none());
    }
}
