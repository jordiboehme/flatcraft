//! Jobs: every job FlatCraft knows of, as rows of [`tree`] (Now, Next and
//! Recent), with the state that keeps them: what Clear took off, which
//! row is picked and which are open.
//! The texts and helpers every view of a job row shares live here too
//! (the journal, the Machines panel, Home's recipes).
//!
//! Rows are built again only when the jobs changed (not their progress,
//! which the live rows take as it comes), the cut log, the Developer
//! switch or the limit of Recent changed, or the disk said something new
//! about their data ([`kept`]). The runner is only called with the session
//! lock released.

pub mod again;
pub mod bar;
pub mod cut_list;
pub mod kept;
pub mod panel;
pub mod preview;
pub mod together;
pub mod tree;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::{Sense, Ui, Vec2};
use flatcraft_engine::cutlog::{self, CutEntry};
use flatcraft_engine::jobs::state::{JobState, JobView, StepState};
use flatcraft_engine::jobs::{FrozenJob, JobId};
use flatcraft_engine::journal::{default_rest, unsaved_name};
use flatcraft_engine::machines::{self, MachineId, MachineKind};
use flatcraft_engine::prefs::JobsListLimit;

use self::tree::{Group, JobRow, RowKey, TreeInput};
use super::job_picture::{Picture, picture_name};
use super::machines_panel::{JobAsk, MarkAsk};
use super::metrics;
use super::outcome;
use super::theme::Tokens;
use super::{FlatCraftApp, lock};

// ---------------------------------------------------------------- texts

pub use flatcraft_engine::journal::UNSAVED;
pub(crate) use flatcraft_engine::journal::person_name;

/// The state of a job that went through to the end.
pub const DONE: &str = "Done";
/// The state of a job that did not finish.
pub const FAILED: &str = "Failed";
/// The state of a job you stopped.
pub const STOPPED: &str = "Stopped";
/// The state of a job cancelled on the plotter's touchscreen.
pub const CANCELLED_AT_PLOTTER: &str = "Cancelled on the plotter";
/// FlatCraft was closed while the job was cut.
pub const END_UNKNOWN: &str = "End unknown";
/// The first line of the card of [`CANCELLED_AT_PLOTTER`].
const CANCELLED_WHILE_IT_RAN: &str =
    "Someone cancelled this job on the plotter's touchscreen while it ran.";
/// The last line of the card of [`CANCELLED_AT_PLOTTER`].
const CANCELLED_NO_RATING: &str = "It did not finish, so it cannot be rated.";
/// "Rate..." and its card.
pub const RATE: &str = "Rate...";
pub const RATE_HINT: &str = "Opens \"How did it go?\" for this cut: did it go through, and is the backing or the mat cut?\nOn a job FlatCraft wrote for your plotter, a step that worked becomes your setting, and every answer teaches FlatCraft. An export for another app changes no setting.";
/// The rating cell of a cut that cannot be rated.
pub const NOT_RATED: &str = "Not rated";
/// Why the button that shows a file is dimmed.
pub const MISSING: &str = "The file was moved or deleted.";
/// The card of a logged job whose line does not say how it ended.
pub const NO_END: &str = "The cut log does not say how this job ended, so FlatCraft counts it as not finished. Send it again if you need it.";
/// Clear and its card.
pub const CLEAR: &str = "Clear";
pub const CLEAR_CARD: &str = "Takes the jobs that ended since you started FlatCraft off this list. Nothing is deleted on disk.\nEnded means done, failed, stopped, cancelled on the plotter or saved as file. Jobs that run or wait stay. The journal and the data to run these jobs again stay too. Undo clear brings the rows back.";
/// What Clear turns into, and its card.
pub const UNDO_CLEAR: &str = "Undo clear";
pub const UNDO_CLEAR_CARD: &str = "Brings back the rows you just cleared.";
/// Why Clear is dimmed.
pub const NOTHING_TO_CLEAR: &str = "No finished jobs from this session to clear yet.";
/// Why Undo clear is dimmed.
pub const NOTHING_TO_UNDO: &str =
    "Nothing to bring back yet. After a Clear, this puts the cleared rows back.";
/// "Open the journal" and its card.
pub const OPEN_JOURNAL: &str = "Open the journal";
pub const OPEN_JOURNAL_CARD: &str = "Goes to the Journal: every job you ever sent, with its settings and where its project file is.\nUse it to find an older job and get its settings back. This list shows only the latest jobs, but only here can you run a job again.";
/// Why Cancel is dimmed on a job that ran already.
pub const NOT_QUEUED: &str =
    "Cancel takes a job out of the line before it runs. This one runs already: use Stop.";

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
        0 => format!("{CANCELLED_WHILE_IT_RAN} {CANCELLED_NO_RATING}"),
        n => format!(
            "{CANCELLED_WHILE_IT_RAN} {} {CANCELLED_NO_RATING}",
            not_sent_line(n)
        ),
    }
}

/// How many steps of a logged job were never sent (a job cancelled on
/// the plotter), for [`cancelled_card`].
pub fn not_sent_of(e: &CutEntry) -> usize {
    e.steps
        .iter()
        .filter(|s| s.state == StepState::Pending)
        .count()
}

// ---------------------------------------------------------------- sizes

/// The height of a row.
pub const ROW_H: f32 = metrics::ROW + metrics::SPACE_8;
/// A row's picture, a square.
pub const THUMB: f32 = metrics::ROW;
/// The largest side of a row picture's texture: twice its drawn size,
/// sharp on a Retina screen.
pub const THUMB_TEXTURE_PX: usize = 2 * metrics::ROW as usize;
/// The largest job picture FlatCraft decodes. Its own have 1024 pixels on
/// the longer side (320 up to 0.3.1); anybody can put another file in
/// their place.
const MAX_PICTURE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_PICTURE_PIXELS: u64 = 2048 * 2048;

// ---------------------------------------------------------------- pictures

/// Decodes a job picture (a PNG) and uploads it as the texture `name`,
/// shrunk so its larger side is at most [`THUMB_TEXTURE_PX`]: a row draws
/// it at [`metrics::ROW`], and a full-size picture would hold about 4 MB
/// per row. `None` when the bytes are not a PNG.
pub(crate) fn decode_thumbnail(
    ctx: &egui::Context,
    png: &[u8],
    name: String,
) -> Option<egui::TextureHandle> {
    let image = picture_image(png, THUMB_TEXTURE_PX as u32)?;
    Some(ctx.load_texture(name, image, egui::TextureOptions::LINEAR))
}

/// Decodes a job picture (a PNG), shrunk so its larger side is at most
/// `max` pixels. `None` for one [`picture_pixels`] leaves out.
pub(crate) fn picture_image(png: &[u8], max: u32) -> Option<egui::ColorImage> {
    Some(shrunk(picture_pixels(png)?, max))
}

/// Decodes a job picture (a PNG). `None` for one [`picture_size`] refuses,
/// and for one that is broken.
pub(crate) fn picture_pixels(png: &[u8]) -> Option<tiny_skia::Pixmap> {
    picture_size(png)?;
    tiny_skia::Pixmap::decode_png(png).ok()
}

/// `pixels` for a texture, shrunk so the larger side is at most `max`.
pub(crate) fn shrunk(pixels: tiny_skia::Pixmap, max: u32) -> egui::ColorImage {
    let p = shrink(pixels, max);
    egui::ColorImage::from_rgba_premultiplied([p.width() as usize, p.height() as usize], p.data())
}

/// The width and height of the job picture `png`, from its head alone:
/// quick enough for the window's thread. `None` for one that is never
/// drawn: no PNG, without a pixel, or over [`MAX_PICTURE_BYTES`] or
/// [`MAX_PICTURE_PIXELS`]. So no place is kept for it.
pub(crate) fn picture_size(png: &[u8]) -> Option<(u32, u32)> {
    let (w, h) = png_size(png)?;
    let pixels = u64::from(w) * u64::from(h);
    let fits = png.len() as u64 <= MAX_PICTURE_BYTES && (1..=MAX_PICTURE_PIXELS).contains(&pixels);
    fits.then_some((w, h))
}

/// The width and height in the head of a PNG, always its first chunk.
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    let head = png.strip_prefix(b"\x89PNG\r\n\x1a\n")?.get(4..16)?;
    let side = |at: usize| Some(u32::from_be_bytes(head.get(at..at + 4)?.try_into().ok()?));
    head.starts_with(b"IHDR")
        .then(|| Some((side(4)?, side(8)?)))
        .flatten()
}

/// The bytes of the job picture `file`; `None` when it cannot be read, is
/// no plain file (reading a pipe would wait forever) or is over
/// [`MAX_PICTURE_BYTES`].
pub(crate) fn read_picture(file: &Path) -> Option<Vec<u8>> {
    use std::io::Read as _;
    let small = |len: u64| len <= MAX_PICTURE_BYTES;
    let meta = std::fs::metadata(file).ok()?;
    if !meta.is_file() || !small(meta.len()) {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(file)
        .ok()?
        .take(MAX_PICTURE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    small(bytes.len() as u64).then_some(bytes)
}

/// `p` scaled down so its larger side is at most `max` pixels; as it is
/// when it is that small already. By halves first: scaled in one go to a
/// small part of its size, a picture loses whole lines.
fn shrink(mut p: tiny_skia::Pixmap, max: u32) -> tiny_skia::Pixmap {
    loop {
        let side = p.width().max(p.height());
        if side <= max {
            return p;
        }
        let (scale, quality) = if side / 2 >= max {
            (0.5, tiny_skia::FilterQuality::Bilinear)
        } else {
            let scale = max as f32 / side as f32;
            (scale, tiny_skia::FilterQuality::Bicubic)
        };
        let w = ((p.width() as f32 * scale).round() as u32).max(1);
        let h = ((p.height() as f32 * scale).round() as u32).max(1);
        let Some(mut out) = tiny_skia::Pixmap::new(w, h) else {
            return p;
        };
        let paint = tiny_skia::PixmapPaint {
            quality,
            ..tiny_skia::PixmapPaint::default()
        };
        let scale = tiny_skia::Transform::from_scale(
            w as f32 / p.width() as f32,
            h as f32 / p.height() as f32,
        );
        out.draw_pixmap(0, 0, p.as_ref(), &paint, scale, None);
        p = out;
    }
}

/// A row's picture in its square, named `name`; without one, the square
/// with the file icon in it (small and dimmed, like Home's recipe rows).
/// Returns the square.
pub(crate) fn picture(
    ui: &mut Ui,
    t: &Tokens,
    picture: Option<&Picture>,
    name: &str,
) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(THUMB), Sense::hover());
    match picture {
        Some(picture) => {
            let size = picture.fitted(rect.size());
            egui::Image::from_texture(egui::load::SizedTexture::new(picture.tex.id(), size))
                .corner_radius(t.radius)
                .paint_at(ui, egui::Rect::from_center_size(rect.center(), size));
        }
        None => {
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
        }
    }
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, picture_name(name)));
    r
}

// ---------------------------------------------------------------- state

/// The picked row: a job, or one of its steps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub key: RowKey,
    /// 0-based; `None` for the job itself.
    pub step: Option<usize>,
    /// The person clicked the step. FlatCraft picks steps too: the one a
    /// job waits at, the one the Simulator plays.
    clicked: bool,
}

impl Pick {
    /// A job, or the `step` of it that FlatCraft shows.
    pub fn new(key: RowKey, step: Option<usize>) -> Self {
        Self {
            key,
            step,
            clicked: false,
        }
    }

    /// The `step` the person clicked.
    pub fn clicked(key: RowKey, step: usize) -> Self {
        Self {
            key,
            step: Some(step),
            clicked: true,
        }
    }

    /// Follows its job, which ended, to the log `entry`. A step FlatCraft
    /// picked is over with the job; "Run it again" takes the step for the
    /// person's choice, so only a clicked one stays.
    fn follow_to(&mut self, entry: RowKey) {
        self.key = entry;
        if !self.clicked {
            self.step = None;
        }
    }
}

/// Where the pick is after the rows changed to `rows`: `picked` while its
/// row is still there (a step pick needs its step too). Only when it is
/// gone, or nothing was picked, it moves: to the first step that waits
/// for the person, else the first job of Now, else of Next, else of
/// Recent; `None` without rows. A new wait of another job never moves a
/// pick whose row is there (within its job, see
/// [`FlatCraftApp::follow_wait`]).
pub fn pick_after_change(rows: &[JobRow], picked: Option<&Pick>) -> Option<Pick> {
    if let Some(p) = picked
        && rows
            .iter()
            .any(|r| r.key == p.key && p.step.is_none_or(|i| i < r.steps.len()))
    {
        return Some(p.clone());
    }
    let waiting = rows.iter().find_map(|r| {
        let step = r.steps.iter().find(|s| s.waits)?;
        Some(Pick::new(r.key.clone(), Some(step.index)))
    });
    waiting.or_else(|| {
        [Group::Now, Group::Next, Group::Recent]
            .into_iter()
            .find_map(|g| rows.iter().find(|r| r.group == g))
            .map(|r| Pick::new(r.key.clone(), None))
    })
}

/// Whether job row `row` shows open, with its steps: always while one of
/// its steps waits for the person (it cannot be closed then) and while it
/// is picked; else when the person opened it.
pub fn is_open(state: &JobsState, row: &JobRow) -> bool {
    row.steps.iter().any(|s| s.waits)
        || state.picked.as_ref().is_some_and(|p| p.key == row.key)
        || state.open.contains(&row.key)
}

/// What the person asked for in the Jobs panel this frame, done after
/// the frame's drawing ([`FlatCraftApp::jobs_panel`]).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Ask {
    Job(JobAsk),
    /// The Jobs bar's Start: the start of the picked card, which showed
    /// the check `Key` (done with the card's answers, see
    /// [`FlatCraftApp::start_check_cards`]).
    Start(super::start_check::Key),
    /// "Rate..." of a cut log entry.
    Rate(String),
    /// "Run it again" of a cut log entry, or of one step of it.
    RunAgain {
        entry: String,
        step: Option<usize>,
    },
    /// "Use these settings" of a cut log entry.
    UseSettings(String),
    /// "Save as file..." of a cut log entry, or of one step of it.
    SaveFile {
        entry: String,
        step: Option<usize>,
    },
    Mark(MarkAsk),
    /// "Put on the cut list" of a cut log entry, of the job `name`.
    PutOnList {
        entry: String,
        name: String,
    },
    /// The Jobs bar's Clear, Undo clear and "Open the journal".
    Clear,
    UndoClear,
    OpenJournal,
}

/// The rows and what keeps them.
#[derive(Default)]
pub struct JobsState {
    pub rows: Vec<JobRow>,
    /// A "Save as file..." is being made or written, as this frame has it.
    pub file_busy: bool,
    /// The main view of Jobs: its pan and zoom, where it was drawn (the
    /// notices stand over it) and what it keeps between frames.
    pub preview: preview::PreviewState,
    pub picked: Option<Pick>,
    /// The job rows shown open, with their steps.
    pub open: HashSet<RowKey>,
    /// The rows Clear took off the list: the finished jobs of this
    /// session and their cut log entries. Kept while FlatCraft runs; only
    /// the view changes.
    cleared: HashSet<RowKey>,
    /// The keys the last Clear added, for Undo clear.
    pub(crate) undo: Option<HashSet<RowKey>>,
    /// The keys of this session's finished jobs at the last build, also
    /// those not listed.
    finished: HashSet<RowKey>,
    /// When the window started, in seconds since 1970: files saved since
    /// then count as this session's for Clear.
    pub(crate) since: Option<i64>,
    /// What the rows were built from: the runner (its address), the
    /// shape of its jobs ([`shape`]: not their progress), the cut log
    /// (held, so a new read is a new log), the Developer switch and the
    /// limit.
    built: Option<Built>,
    /// The runner revision the live rows were last read at.
    read_at: Option<(usize, u64)>,
    /// How often the rows were built, for tests.
    builds: u64,
    pub(crate) cache: Cache,
    /// What the disk says about the jobs of Recent.
    pub kept: kept::Kept,
    /// The cut list above Now, and the ticks of Recent.
    pub cut: cut_list::CutListUi,
    /// The ticked designs as one job.
    pub together: together::Together,
    /// The entry that is read to run again, and the one step of it that
    /// was asked for.
    pub running_again: Option<(String, Option<usize>)>,
    reading: Option<again::Reading>,
    /// "Run it again" rests until then, after a job went into the line.
    rest_until: Option<std::time::Instant>,
    /// Why the design of the picked job that ended must not change now,
    /// and what it was read from.
    held: Option<again::Held>,
    /// What the panel asked for this frame.
    pub(crate) asked: Vec<Ask>,
    /// Which start check has its buttons at the foot of the panel.
    foot: panel::FootPlace,
    /// The playback of a Simulator job in the preview: the run of the
    /// picked step, played after a send. Its document workers stay
    /// unused; Prepare's simulation is `app.ui.cut.sim`.
    pub sim: super::simulate::SimState,
    /// The run of each one-step Simulator send, kept at its reply: the
    /// runner's job holds only its plan.
    pub sent_runs: HashMap<JobId, Arc<flatcraft_engine::simulate::SimRun>>,
    /// For each Simulator job: how many of its steps were played, or
    /// counted as played because nobody watched (see
    /// `FlatCraftApp::pump_sim_jobs`). A one-step send counts once its
    /// reply or its agent's note was taken.
    pub played: HashMap<JobId, usize>,
}

/// What the rows look up once per visit.
#[derive(Default)]
pub(crate) struct Cache {
    /// Whether each file shown is still there, checked once per visit.
    exists: HashMap<PathBuf, bool>,
}

impl std::fmt::Debug for JobsState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobsState")
            .field("rows", &self.rows.len())
            .field("picked", &self.picked)
            .finish_non_exhaustive()
    }
}

impl JobsState {
    /// How often the rows were built (tests: progress alone never builds
    /// them again).
    #[doc(hidden)]
    pub fn builds(&self) -> u64 {
        self.builds
    }

    /// How many rows there are: the Machines panel's "Show in Jobs (n)".
    pub fn count(&self) -> usize {
        self.rows.len()
    }

    /// Whether a listed row is a finished job of this session: what Clear
    /// would take off.
    pub fn can_clear(&self) -> bool {
        self.rows.iter().any(|r| self.finished.contains(&r.key))
    }

    /// The row of the pick: the picked job, or the job of the picked
    /// step.
    pub fn picked_row(&self) -> Option<&JobRow> {
        let p = self.picked.as_ref()?;
        self.rows.iter().find(|r| r.key == p.key)
    }

    /// Whether job `id`, or one of its steps, is picked.
    pub fn picks(&self, id: JobId) -> bool {
        self.picked
            .as_ref()
            .is_some_and(|p| p.key == RowKey::Job(id))
    }

    /// Whether Undo clear has rows to bring back.
    pub fn can_undo(&self) -> bool {
        self.undo.is_some()
    }

    /// Clear: takes the listed finished jobs of this session off the list,
    /// and replaces the undo. Rows not listed (a test machine job with
    /// Developer off) stay as they are. Nothing is deleted.
    pub fn clear(&mut self) {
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
    pub fn undo_clear(&mut self) {
        if let Some(added) = self.undo.take() {
            self.cleared.retain(|k| !added.contains(k));
            self.built = None;
        }
    }

    /// Builds the rows from `input`, without the rows Clear took off.
    /// The pick follows a job that ended to its cut log row
    /// ([`Pick::follow_to`]), and moves only when its row is gone
    /// ([`pick_after_change`]).
    pub fn rebuild(&mut self, input: TreeInput<'_>) {
        self.finished = finished_keys(&input.jobs);
        // A job that ended and was logged shows as its log entry's row:
        // the pick and the open row go with it.
        let logged: HashMap<RowKey, RowKey> = input
            .jobs
            .iter()
            .filter(|j| !j.state.is_active())
            .filter_map(|j| {
                let e = j.cut_log_entry.clone()?;
                Some((RowKey::Job(j.id), RowKey::Entry(e)))
            })
            .collect();
        self.rows = tree::build(input, &self.cleared);
        if let Some(since) = self.since {
            let saved = self.rows.iter().filter(|r| r.saved && r.at >= since);
            self.finished.extend(saved.map(|r| r.key.clone()));
        }
        self.builds += 1;
        let keys: HashSet<&RowKey> = self.rows.iter().map(|r| &r.key).collect();
        if let Some(p) = &mut self.picked
            && !keys.contains(&p.key)
            && let Some(entry) = logged.get(&p.key).filter(|e| keys.contains(e))
        {
            p.follow_to(entry.clone());
        }
        self.open = std::mem::take(&mut self.open)
            .into_iter()
            .map(|k| logged.get(&k).cloned().unwrap_or(k))
            .filter(|k| keys.contains(k))
            .collect();
        self.picked = pick_after_change(&self.rows, self.picked.as_ref());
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
    pub(crate) fn there(&mut self, file: &Path) -> bool {
        *self
            .exists
            .entry(file.to_path_buf())
            .or_insert_with(|| file.exists())
    }
}

/// What the rows were built from.
struct Built {
    runner: usize,
    shape: u64,
    log: Arc<cutlog::CutLog>,
    developer: bool,
    limit: JobsListLimit,
    /// The answers of the disk ([`kept::Kept`]).
    answers: u64,
}

/// The shape of the jobs: which jobs there are, their states (a wait with
/// its reason and step), their steps' states, their cut log entries and
/// files. Progress and time left are left out: they change on every tick
/// and are read into the live rows without a new build.
fn shape(jobs: &[JobView]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for j in jobs {
        j.id.hash(&mut h);
        std::mem::discriminant(&j.state).hash(&mut h);
        match &j.state {
            JobState::Waiting(c) => {
                format!("{:?}", c.reason).hash(&mut h);
                c.step_index.hash(&mut h);
            }
            JobState::Failed(why) => why.hash(&mut h),
            JobState::Running { step, .. } | JobState::Paused { step, .. } => step.hash(&mut h),
            _ => {}
        }
        for (_, st) in &j.steps {
            std::mem::discriminant(st).hash(&mut h);
        }
        j.cut_log_entry.hash(&mut h);
        j.not_stored.hash(&mut h);
        j.design_not_kept.hash(&mut h);
        j.not_ticked.hash(&mut h);
        j.files.hash(&mut h);
        j.thumbnail.len().hash(&mut h);
        j.name.hash(&mut h);
        j.machine_name.hash(&mut h);
    }
    h.finish()
}

// ---------------------------------------------------------------- app

impl FlatCraftApp {
    /// The tab's name of the design of the frozen `job` named `name` when
    /// the job has no file name of its own (the design had no file and
    /// nobody named the job): "Untitled 1", "Untitled 1-selection" for
    /// Send selected only, as the tab and the save area name it. `None`
    /// while the job has its own name or the tab is closed. The start
    /// check's title and the Jobs rows share it. Never call it while
    /// holding the session lock.
    pub(crate) fn tab_name_of(&self, job: &FrozenJob, name: &str) -> Option<String> {
        if job.path.is_some() {
            return None;
        }
        let rest = default_rest(name)?;
        let doc = job.at_click.as_ref()?.doc_id;
        lock(&self.session).doc_index(doc).ok()?;
        Some(format!("{}{rest}", self.doc_name(doc)))
    }

    /// The name a person sees for job `id` that the runner calls `name`:
    /// `name` for a job of a file; for a design without a file the tab's
    /// name while it is open ([`Self::tab_name_of`]), else [`UNSAVED`].
    /// The Stop question names the job so, as its row does. Never call it
    /// while holding the session lock.
    pub(crate) fn shown_job_name(&self, frozen: Option<&FrozenJob>, name: &str) -> String {
        let Some(rest) = default_rest(name) else {
            return name.to_string();
        };
        match frozen {
            Some(f) if f.path.is_some() => name.to_string(),
            Some(f) => self
                .tab_name_of(f, name)
                .unwrap_or_else(|| unsaved_name(rest)),
            None => unsaved_name(rest),
        }
    }

    /// Names the rows of jobs of a design without a file as a person
    /// knows them: after the tab while it is open ([`Self::tab_name_of`]),
    /// else [`UNSAVED`]. A row of a file named like the engine's own name
    /// keeps its name.
    fn name_rows(&mut self, log: &cutlog::CutLog) {
        let names: Vec<Option<String>> = self
            .ui
            .jobs
            .rows
            .iter()
            .map(|row| {
                let rest = default_rest(&row.name)?;
                let has_file = match (&row.source, &row.key) {
                    (tree::Source::Live(f), _) => f.path.is_some(),
                    (tree::Source::Stored(_) | tree::Source::Logged, RowKey::Entry(e)) => {
                        log.get(e).is_some_and(|e| e.path.is_some())
                    }
                    (_, RowKey::Job(_)) => false,
                };
                if has_file {
                    return None;
                }
                let tab = match &row.source {
                    tree::Source::Live(f) => self.tab_name_of(f, &row.name),
                    tree::Source::Stored(_) | tree::Source::Logged => None,
                };
                Some(tab.unwrap_or_else(|| unsaved_name(rest)))
            })
            .collect();
        for (row, name) in self.ui.jobs.rows.iter_mut().zip(names) {
            if let Some(name) = name {
                row.name = name;
            }
        }
    }

    /// Shows job `job` in Jobs: the workspace switches to Jobs, the job
    /// is picked (the step it waits at, if it waits) and its start check
    /// card opens if it was folded.
    pub(crate) fn show_job(&mut self, job: JobId) {
        self.ui.workspace = super::Workspace::Jobs;
        self.pick_job(job);
        // Rows for the pick, built now if they are not there yet.
        self.pump_jobs();
    }

    /// Picks job `job` (the step it waits at, if it waits) and opens its
    /// start check card if it was folded.
    fn pick_job(&mut self, job: JobId) {
        let runner = Arc::clone(&lock(&self.session).jobs);
        let step = match runner.get(job).map(|j| j.state) {
            Some(JobState::Waiting(c)) => Some(c.step_index),
            _ => None,
        };
        self.ui.jobs.picked = Some(Pick::new(RowKey::Job(job), step));
        self.ui.jobs.together.look_at_sheet(false);
        self.ui.start_check.show(job);
    }

    /// A step FlatCraft picked goes on with its job to the step that waits
    /// now: the picture shows what the start check speaks of. A step the
    /// person clicked stays. Of a Simulator job the pick follows the step
    /// that plays (`pump_sim_jobs`) and keeps its run until the next one.
    /// Every frame. Never call it while holding the session lock.
    pub(crate) fn follow_wait(&mut self) {
        let st = &self.ui.jobs;
        let Some(p) = st.picked.as_ref().filter(|p| !p.clicked) else {
            return;
        };
        let Some(live) = st.picked_row().and_then(|r| r.live.as_ref()) else {
            return;
        };
        let (job, step) = match &live.state {
            JobState::Waiting(c) => (live.id, c.step_index),
            _ => return,
        };
        if p.step.is_none_or(|at| at == step) {
            return;
        }
        let runner = Arc::clone(&lock(&self.session).jobs);
        if runner.frozen(job).is_none_or(|f| super::simulated(&f)) {
            return;
        }
        if let Some(p) = &mut self.ui.jobs.picked {
            p.step = Some(step);
        }
    }

    /// Shows Jobs with the pick as it is: the Machines panel's "Show in
    /// Jobs (n)".
    pub(crate) fn show_jobs(&mut self) {
        self.ui.workspace = super::Workspace::Jobs;
    }

    /// "Rate..." of a row: opens "How did it go?" for the cut log entry
    /// `entry`, read again, when it can still be rated and no other dialog
    /// is open.
    pub(crate) fn rate(&mut self, entry: &str) {
        if super::modal_open(self) {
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

    /// Does what the person asked for in the Jobs panel or the Jobs bar
    /// this frame ([`super::frame::show`] drew them), with the session
    /// lock released.
    pub(crate) fn jobs_panel(&mut self, ctx: &egui::Context) {
        self.together_asks(ctx);
        let asked = std::mem::take(&mut self.ui.jobs.asked);
        if asked.is_empty() {
            return;
        }
        for a in asked {
            match a {
                Ask::Job(ask) => self.act_on_job(ask),
                Ask::Start(key) => self.ui.start_check.start_from_bar(key),
                Ask::Rate(entry) => self.rate(&entry),
                Ask::RunAgain { entry, step } => self.run_again(ctx, entry, step),
                Ask::UseSettings(entry) => self.use_settings_of(&entry),
                Ask::SaveFile { entry, step } => self.save_old_job(ctx, entry, step),
                Ask::Mark(MarkAsk::Reset(id)) => self.clear_reset_mark(&id),
                Ask::Mark(MarkAsk::Eject(id)) => self.clear_eject_mark(&id),
                Ask::PutOnList { entry, name } => {
                    self.put_job_on_cut_list(&entry, name);
                    ctx.request_repaint();
                }
                Ask::Clear => {
                    self.ui.jobs.clear();
                    self.pump_jobs();
                }
                Ask::UndoClear => {
                    self.ui.jobs.undo_clear();
                    self.pump_jobs();
                }
                Ask::OpenJournal => self.show_journal(),
            }
        }
        ctx.request_repaint();
    }

    /// The time of the wall clock, in seconds since 1970.
    pub(crate) fn now_seconds(&self) -> i64 {
        (self.wall_clock)()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
    }

    /// Builds the rows again when the runner, the cut log, the Developer
    /// switch or the limit of Recent changed, or the disk said something
    /// new, while Jobs shows or the Machines panel (its "Show in Jobs (n)")
    /// is open. Never call it while holding the session lock.
    pub(crate) fn pump_jobs(&mut self) {
        // Away from Jobs, which shows the files, the next visit looks at
        // them again: a file moved meanwhile dims its button.
        if self.ui.workspace != super::Workspace::Jobs {
            self.ui.jobs.cache.exists.clear();
            if !self.machines_open() {
                return;
            }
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
                && b.answers == self.ui.jobs.kept.answers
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
            // built again. Now and Next are the live rows, on top.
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
        let now = self.now_seconds();
        let frozen = |id: JobId| runner.frozen(id);
        // Taken out while the rows are built from it.
        let kept = std::mem::take(&mut self.ui.jobs.kept);
        self.ui.jobs.rebuild(TreeInput {
            jobs,
            frozen: &frozen,
            log: &log,
            developer,
            tests: &tests,
            config_dir: &config_dir,
            limit,
            now,
            kept: &kept.looks,
            stored: kept.stored(),
        });
        let answers = kept.answers;
        self.ui.jobs.kept = kept;
        self.name_rows(&log);
        self.ui.jobs.built = Some(Built {
            runner: at.0,
            shape,
            log,
            developer,
            limit,
            answers,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        tiny_skia::Pixmap::new(w, h).unwrap().encode_png().unwrap()
    }

    /// The rows are built again when it is known that a job is not ticked.
    #[test]
    fn a_job_that_is_not_ticked_changes_the_rows() {
        let mut jobs = vec![tree::tests::one(1, flatcraft_engine::jobs::JobState::Done)];
        let before = shape(&jobs);
        jobs[0].not_ticked = Some("It could not be ticked.".into());
        assert_ne!(shape(&jobs), before);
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

    /// A line of a new picture, 5 of its 1024 pixels wide, is there in the
    /// row's small one wherever it lies: taken in one go it falls between
    /// the pixels that are looked at.
    #[test]
    fn a_small_picture_keeps_the_lines() {
        let mut gone = Vec::new();
        for x in (100..900).step_by(7) {
            let mut p = tiny_skia::Pixmap::new(1024, 1024).unwrap();
            p.fill(tiny_skia::Color::WHITE);
            let line = tiny_skia::Rect::from_xywh(x as f32, 0.0, 5.0, 1024.0).unwrap();
            let ink = tiny_skia::Paint::default();
            p.fill_rect(line, &ink, tiny_skia::Transform::identity(), None);
            let small = shrink(p, THUMB_TEXTURE_PX as u32);
            let row = &small.pixels()[..small.width() as usize];
            if row.iter().all(|c| c.red() > 230) {
                gone.push(x);
            }
        }
        assert!(gone.is_empty(), "no line of {gone:?}");
    }

    /// Reading a pipe nobody writes to never ends, so a picture that is
    /// one is not opened.
    #[cfg(unix)]
    #[test]
    fn a_pipe_is_no_picture() {
        let dir = tempfile::tempdir().unwrap();
        let pipe = dir.path().join("p.png");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(read_picture(&pipe)));
        let patience = std::time::Duration::from_secs(60);
        assert_eq!(rx.recv_timeout(patience), Ok(None), "it reads the pipe");
    }

    /// The size in the head of a picture is read before it is decoded, and
    /// the size of its file before it is read.
    #[test]
    fn a_picture_over_the_limits_is_left_out() {
        let fits = png(2048, 2048);
        assert!(picture_image(&fits, 64).is_some());
        let mut wrong = Vec::new();
        for (name, w, h) in [("wide", 2049, 2048), ("tall", 1, 4_194_305)] {
            if picture_image(&png(w, h), 64).is_some() {
                wrong.push(name);
            }
        }
        let mut long = png(20, 10);
        long.resize(MAX_PICTURE_BYTES as usize + 1, 0);
        if picture_image(&long, 64).is_some() {
            wrong.push("many bytes");
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("p.png");
        std::fs::write(&file, &long).unwrap();
        if read_picture(&file).is_some() {
            wrong.push("a large file");
        }
        if read_picture(dir.path()).is_some() {
            wrong.push("a folder");
        }
        std::fs::write(&file, &fits).unwrap();
        assert_eq!(read_picture(&file), Some(fits));
        assert!(wrong.is_empty(), "{wrong:?}");
    }
}
