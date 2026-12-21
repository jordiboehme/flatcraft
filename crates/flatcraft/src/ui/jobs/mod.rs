//! Jobs: every job FlatCraft knows of, as rows of [`tree`] (Now, Next and
//! Recent), with the state that keeps them: what Clear took off, which
//! row is picked and which are open, and the pictures decoded for them.
//! The texts and helpers every view of a job row shares live here too
//! (the jobs list window, the journal, the Machines panel, Home's
//! recipes).
//!
//! Rows are built again only when the jobs changed (not their progress,
//! which the live rows take as it comes), the cut log, the Developer
//! switch or the jobs list's limit changed. The runner is only called
//! with the session lock released.

pub mod bar;
pub mod panel;
pub mod preview;
pub mod tree;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::{Sense, Ui, Vec2};
use flatcraft_engine::cutlog::{self, CutEntry};
use flatcraft_engine::jobs::state::{JobState, JobView, StepState};
use flatcraft_engine::jobs::{FrozenJob, JobId};
use flatcraft_engine::machines::{self, MachineId, MachineKind};
use flatcraft_engine::prefs::JobsListLimit;

use self::tree::{Group, JobRow, RowKey, Thumb, TreeInput};
use super::machines_panel::{JobAsk, MarkAsk};
use super::metrics;
use super::theme::Tokens;
use super::{FlatCraftApp, lock};

// ---------------------------------------------------------------- texts

/// The state of a job that went through to the end.
pub const DONE: &str = "Done";
/// The state of a job that did not finish.
pub const FAILED: &str = "Failed";
/// The state of a job you stopped.
pub const STOPPED: &str = "Stopped";
/// The state of a job cancelled on the plotter's touchscreen.
pub const CANCELLED_AT_PLOTTER: &str = "Cancelled on the plotter";
/// The first line of the card of [`CANCELLED_AT_PLOTTER`].
const CANCELLED_WHILE_CUT: &str =
    "Someone cancelled this job on the plotter's touchscreen while it cut.";
/// The last line of the card of [`CANCELLED_AT_PLOTTER`].
const CANCELLED_NO_RATING: &str = "There is no finished cut, so it cannot be rated.";
/// "Rate..." and its card.
pub const RATE: &str = "Rate...";
pub const RATE_HINT: &str = "Opens \"How did it go?\" for this cut: did it go through, and is the backing or the mat cut? On a job FlatCraft wrote for your plotter, a step that worked becomes your setting, and every answer teaches FlatCraft. An export for another app changes no setting.";
/// The rating cell of a cut that cannot be rated.
pub const NOT_RATED: &str = "Not rated";
/// Why the button that shows a file is dimmed.
pub const MISSING: &str = "The file was moved or deleted.";
/// The card of a logged job whose line does not say how it ended.
pub const NO_END: &str = "The cut log does not say how this job ended, so FlatCraft counts it as not finished. Send it again if you need it.";
/// Clear and its card.
pub const CLEAR: &str = "Clear";
pub const CLEAR_CARD: &str = "Takes the finished jobs of this session off the list: done, failed, stopped and cancelled on the plotter. Jobs that run, wait for you or wait in line stay. The cut log on disk is not touched, and Undo clear brings the rows back.";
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
pub const OPEN_JOURNAL_CARD: &str = "Opens the journal: every job you ever sent, with its file and settings, so you can find it and make it again. This list shows only the latest ones.";
/// The accessible name of a row's picture.
pub const PICTURE_NAME: &str = "Job picture";
/// The title of the card of a job of several steps.
pub const STEPS_CARD: &str = "Steps of this job";
/// What a job of a design without a file reads as once its tab is
/// closed: never the engine's own name for it.
pub const UNSAVED: &str = "Unsaved design";

/// What follows the engine's name of a job of a design without a file
/// ([`flatcraft_engine::job::DEFAULT_NAME`]): "" or "-selection" (Cut
/// selected only); `None` for a job named after its file.
fn default_rest(name: &str) -> Option<&str> {
    let rest = name.strip_prefix(flatcraft_engine::job::DEFAULT_NAME)?;
    (rest.is_empty() || rest == "-selection").then_some(rest)
}

/// [`UNSAVED`] for the engine's name `rest` follows ([`default_rest`]).
fn unsaved_name(rest: &str) -> String {
    if rest.is_empty() {
        UNSAVED.to_string()
    } else {
        format!("{UNSAVED} (selection)")
    }
}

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
        0 => format!("{CANCELLED_WHILE_CUT} {CANCELLED_NO_RATING}"),
        n => format!(
            "{CANCELLED_WHILE_CUT} {} {CANCELLED_NO_RATING}",
            not_sent_line(n)
        ),
    }
}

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

// ---------------------------------------------------------------- pictures

/// Decodes a job picture (a PNG) and uploads it as the texture `name`,
/// shrunk so its larger side is at most [`THUMB_TEXTURE_PX`]: a row draws
/// it at [`metrics::ROW`], and a full-size picture would hold about 400 KB
/// per row. `None` when the bytes are not a PNG.
pub(crate) fn decode_thumbnail(
    ctx: &egui::Context,
    png: &[u8],
    name: String,
) -> Option<egui::TextureHandle> {
    decode_picture(ctx, png, name, THUMB_TEXTURE_PX as u32)
}

/// Decodes a job picture (a PNG) and uploads it as the texture `name`,
/// shrunk so its larger side is at most `max` pixels. `None` when the
/// bytes are not a PNG.
pub(crate) fn decode_picture(
    ctx: &egui::Context,
    png: &[u8],
    name: String,
    max: u32,
) -> Option<egui::TextureHandle> {
    let p = shrink(tiny_skia::Pixmap::decode_png(png).ok()?, max);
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

// ---------------------------------------------------------------- state

/// The picked row: a job, or one of its steps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub key: RowKey,
    /// 0-based; `None` for the job itself.
    pub step: Option<usize>,
}

/// Where the pick is after the rows changed to `rows`: `picked` while its
/// row is still there (a step pick needs its step too). Only when it is
/// gone, or nothing was picked, it moves: to the first step that waits
/// for the person, else the first job of Now, else of Next, else of
/// Recent; `None` without rows. A new wait never moves a pick whose row
/// is there.
pub fn pick_after_change(rows: &[JobRow], picked: Option<&Pick>) -> Option<Pick> {
    if let Some(p) = picked
        && rows
            .iter()
            .any(|r| r.key == p.key && p.step.is_none_or(|i| i < r.steps.len()))
    {
        return Some(p.clone());
    }
    let waiting = rows.iter().find_map(|r| {
        r.steps.iter().find(|s| s.waits).map(|s| Pick {
            key: r.key.clone(),
            step: Some(s.index),
        })
    });
    waiting.or_else(|| {
        [Group::Now, Group::Next, Group::Recent]
            .into_iter()
            .find_map(|g| rows.iter().find(|r| r.group == g))
            .map(|r| Pick {
                key: r.key.clone(),
                step: None,
            })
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
    Mark(MarkAsk),
    /// The Jobs bar's Clear, Undo clear and "Open the journal".
    Clear,
    UndoClear,
    OpenJournal,
}

/// The rows and what keeps them.
#[derive(Default)]
pub struct JobsState {
    pub rows: Vec<JobRow>,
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
    /// What the panel asked for this frame.
    pub(crate) asked: Vec<Ask>,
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

/// What the rows look up once per opening.
#[derive(Default)]
pub(crate) struct Cache {
    /// The decoded thumbnails, by row; `None` when there is none.
    thumbs: HashMap<RowKey, Option<egui::TextureHandle>>,
    /// Whether each file shown is still there, checked once per opening.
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

    /// How many rows there are: the panel's "All jobs (n)".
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

    /// Builds the rows from `input` (its `cleared` is replaced by the
    /// rows Clear took off here).
    /// The pick follows a job that ended to its cut log row, and moves
    /// only when its row is gone ([`pick_after_change`]).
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
        let cleared = self.cleared.clone();
        self.rows = tree::build(TreeInput {
            cleared: &cleared,
            ..input
        });
        self.builds += 1;
        let keys: HashSet<&RowKey> = self.rows.iter().map(|r| &r.key).collect();
        if let Some(p) = &mut self.picked
            && !keys.contains(&p.key)
            && let Some(entry) = logged.get(&p.key).filter(|e| keys.contains(e))
        {
            p.key = entry.clone();
        }
        self.open = std::mem::take(&mut self.open)
            .into_iter()
            .map(|k| logged.get(&k).cloned().unwrap_or(k))
            .filter(|k| keys.contains(k))
            .collect();
        self.picked = pick_after_change(&self.rows, self.picked.as_ref());
        // Forget the pictures of rows no longer listed.
        self.cache.thumbs.retain(|k, _| keys.contains(k));
    }

    /// Files and pictures are looked at again, and the rows built again.
    pub(crate) fn refresh(&mut self) {
        self.cache = Cache::default();
        self.built = None;
        self.read_at = None;
    }

    /// The view that showed the rows closed: the undo and the pictures
    /// go, the preview's too.
    pub(crate) fn closed(&mut self) {
        self.undo = None;
        self.cache = Cache::default();
        self.preview.forget();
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
    pub(crate) fn thumb(
        &mut self,
        ctx: &egui::Context,
        row: &JobRow,
    ) -> Option<egui::TextureHandle> {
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
    /// Cut selected only, as the tab and the save area name it. `None`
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
                    (tree::Source::Logged, RowKey::Entry(e)) => {
                        log.get(e).is_some_and(|e| e.path.is_some())
                    }
                    (tree::Source::Logged, RowKey::Job(_)) => false,
                };
                if has_file {
                    return None;
                }
                let tab = match &row.source {
                    tree::Source::Live(f) => self.tab_name_of(f, &row.name),
                    tree::Source::Logged => None,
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
    /// card opens if it was folded. The jobs list window closes: Jobs
    /// stands in its place.
    pub(crate) fn show_job(&mut self, job: JobId) {
        if self.ui.jobs_list.open {
            self.close_jobs_list();
        }
        self.ui.workspace = super::Workspace::Jobs;
        let runner = Arc::clone(&lock(&self.session).jobs);
        let step = match runner.get(job).map(|j| j.state) {
            Some(JobState::Waiting(c)) => Some(c.step_index),
            _ => None,
        };
        self.ui.jobs.picked = Some(Pick {
            key: RowKey::Job(job),
            step,
        });
        self.ui.start_check.show(job);
        // Rows for the pick, built now if they are not there yet.
        self.pump_jobs();
    }

    /// Does what the person asked for in the Jobs panel or the Jobs bar
    /// this frame ([`super::frame::show`] drew them), with the session
    /// lock released.
    pub(crate) fn jobs_panel(&mut self, ctx: &egui::Context) {
        let asked = std::mem::take(&mut self.ui.jobs.asked);
        if asked.is_empty() {
            return;
        }
        for a in asked {
            match a {
                Ask::Job(ask) => self.act_on_job(ask),
                Ask::Start(key) => self.ui.start_check.start_from_bar(key),
                Ask::Rate(entry) => self.rate(&entry),
                Ask::Mark(MarkAsk::Reset(id)) => self.clear_reset_mark(&id),
                Ask::Mark(MarkAsk::Eject(id)) => self.clear_eject_mark(&id),
                Ask::Clear => {
                    self.ui.jobs.clear();
                    self.pump_jobs();
                }
                Ask::UndoClear => {
                    self.ui.jobs.undo_clear();
                    self.pump_jobs();
                }
                Ask::OpenJournal => self.open_journal(),
            }
        }
        ctx.request_repaint();
    }

    /// Builds the rows again when the runner, the cut log, the Developer
    /// switch or the jobs list's limit changed, while the jobs list or
    /// the Machines panel (its "All jobs (n)") is open. Never call it
    /// while holding the session lock.
    pub(crate) fn pump_jobs(&mut self) {
        if std::mem::take(&mut self.ui.jobs_list.fresh) {
            self.ui.jobs.refresh();
        }
        // Away from every view that shows the files, the next one looks
        // at them again: a file moved meanwhile dims its button.
        if !self.ui.jobs_list.open && self.ui.workspace != super::Workspace::Jobs {
            self.ui.jobs.cache.exists.clear();
        }
        if !self.ui.jobs_list.open
            && !self.machines_open()
            && self.ui.workspace != super::Workspace::Jobs
        {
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
        let now = (self.wall_clock)()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        let frozen = |id: JobId| runner.frozen(id);
        self.ui.jobs.rebuild(TreeInput {
            jobs,
            frozen: &frozen,
            log: &log,
            developer,
            tests: &tests,
            config_dir: &config_dir,
            cleared: &HashSet::new(),
            limit,
            now,
        });
        self.name_rows(&log);
        self.ui.jobs.built = Some(Built {
            runner: at.0,
            shape,
            log,
            developer,
            limit,
        });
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
