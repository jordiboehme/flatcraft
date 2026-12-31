//! Engine session: open documents, profiles, preferences and command dispatch.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A command result that `project.open` would refuse to place.
const TOO_LARGE: &str = "That would put an object more than 1 km from the mat, or make it over 1 km in size. Undo it, or move or scale it back.";

/// A command result whose linked copies no longer match (a bug).
const LINKS_DRIFTED: &str = "That would make linked copies differ from each other, so nothing was changed. This is a bug, please report it.";

use flatcraft_core::auto_arrange::AutoArrange;
use flatcraft_core::document::{CutOptions, Document, JobSettings, Object, ObjectId, StepId};
use flatcraft_core::geometry::CutPath;
use flatcraft_core::transform::Transform;
use flatcraft_core::undo::UndoStack;
use flatcraft_device::ProfileStore;
use flatcraft_import::text::library::FontLibrary;
use kurbo::Rect;
use thiserror::Error;

use crate::auto_group::shapes::Shaping;
use crate::cut_list::CutList;
use crate::cutgeom::{CutGeometry, Knife};
use crate::destination::Goes;
use crate::earlier::around::Around;
use crate::machines::Machines;
use crate::prefs::Preferences;
use crate::registry;
use crate::sheet::Sheet;
use crate::simulate::{SimRun, SimSummary};

/// Who started a command. Agents get a few extra limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    User,
    Agent,
}

/// A finished send to the simulator (see [`Session::last_simulator_send`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SimulatorSendNote {
    /// How many sends to the simulator this session finished, this one
    /// included: a new send has a higher count.
    pub count: u64,
    /// The document that was sent (`DocState::id`).
    pub doc_id: u64,
    /// Who sent it.
    pub origin: Origin,
}

/// How many finished sends to the simulator a session keeps for a window
/// to look at ([`Session::simulator_sends_since`]).
pub const SIMULATOR_SENDS_KEPT: usize = 32;

/// The most characters a journal note takes.
pub const MAX_NOTE_CHARS: usize = 1000;
/// The number of [`MAX_NOTES_PER_JOB`] as a literal, so that
/// [`TOO_MANY_NOTES`] is built from it and the two cannot drift.
macro_rules! max_notes_per_job {
    () => {
        100
    };
}

/// The most notes one job takes.
pub const MAX_NOTES_PER_JOB: usize = max_notes_per_job!();
/// The most characters a recipe name takes.
pub const MAX_RECIPE_NAME_CHARS: usize = 80;
/// Why a job takes no more notes: it has [`MAX_NOTES_PER_JOB`].
pub const TOO_MANY_NOTES: &str = concat!(
    "This job has ",
    max_notes_per_job!(),
    " notes already. That is the most one job takes."
);
/// Why a note cannot be removed: it is not there (any more).
pub const NOTE_GONE: &str = "That note is not there any more.";

pub(crate) const NOT_IN_JOURNAL: &str = "That job is not in the journal.";
pub(crate) const REMOVED_FROM_JOURNAL: &str = "That job was removed from the journal.";

/// What a note goes to: a journal entry the caller already has (the
/// Journal passes the entry it loaded, so the window never reads
/// the archives), or the minted id of a job of this session that has
/// started and not ended yet.
#[derive(Debug, Clone, PartialEq)]
pub enum NoteTarget<'a> {
    Entry(&'a crate::cutlog::CutEntry),
    Job {
        job: crate::jobs::JobId,
        entry_id: String,
    },
}

/// [`NoteTarget`], owned, as [`Session::note_target`] and
/// [`Session::note_entry`] give it.
#[derive(Debug, Clone, PartialEq)]
pub enum OwnedNoteTarget {
    Entry(Box<crate::cutlog::CutEntry>),
    Job {
        job: crate::jobs::JobId,
        entry_id: String,
    },
}

impl OwnedNoteTarget {
    pub fn as_target(&self) -> NoteTarget<'_> {
        match self {
            OwnedNoteTarget::Entry(e) => NoteTarget::Entry(e),
            OwnedNoteTarget::Job { job, entry_id } => NoteTarget::Job {
                job: *job,
                entry_id: entry_id.clone(),
            },
        }
    }
}

/// A job that has started and not ended: it runs, is paused, or waits
/// between its steps or to go on after a pause. A job at its first start
/// check, a folder or after a failure before it has not.
fn started(state: &crate::jobs::JobState) -> bool {
    use crate::jobs::{CheckReason, JobState};
    match state {
        JobState::Running { .. } | JobState::Paused { .. } => true,
        JobState::Waiting(c) => matches!(c.reason, CheckReason::NextStep | CheckReason::Resume),
        _ => false,
    }
}

/// The note `text` as kept: trimmed, 1 to [`MAX_NOTE_CHARS`] characters.
pub fn note_text(text: &str) -> Result<&str, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Write a few words first.".into());
    }
    if text.chars().count() > MAX_NOTE_CHARS {
        return Err("A note can be at most 1000 characters.".into());
    }
    Ok(text)
}

/// The recipe name `name` as kept: line breaks become spaces, then it is
/// trimmed.
fn recipe_name(name: &str) -> Result<String, String> {
    let name = name.replace("\r\n", " ").replace(['\n', '\r'], " ");
    let name = name.trim();
    if name.is_empty() {
        return Err("Give the recipe a name.".into());
    }
    if name.chars().count() > MAX_RECIPE_NAME_CHARS {
        return Err("A recipe name can be at most 80 characters.".into());
    }
    Ok(name.to_string())
}

fn cut_log_write_error(e: std::io::Error) -> String {
    format!("The cut log could not be written: {e}")
}

/// Errors of a registry command. The texts are read by people and agents.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum CommandError {
    #[error("Unknown command '{0}'. Ask for the command list to see the available commands.")]
    UnknownCommand(String),
    #[error("Invalid parameters: {0}")]
    InvalidParams(String),
    #[error("Not found: {0}")]
    NotFound(String),
    #[error("Refused: {0}")]
    Refused(String),
    #[error("Failed: {0}")]
    Failed(String),
    /// `object.import` of a DXF drawing that does not name its unit, without
    /// a `unit`. `size` is its width and height in that unit, for the
    /// question which one it is.
    #[error("Refused: {text}")]
    UnitMissing { text: String, size: [f64; 2] },
}

pub use crate::job::JobResult;

/// What a job will do: its speed, force, passes and lengths.
#[derive(Debug, Clone, PartialEq)]
pub struct JobSummary {
    pub toolpaths: usize,
    pub cut_mm: f64,
    pub travel_mm: f64,
    pub warnings: Vec<String>,
    pub speed: u8,
    pub force: u8,
    /// The highest pass number: a ring of chained laps counts each lap.
    pub passes: u32,
}

/// What the cached cut log was read at: this session's revision, and the
/// file's length and modification time.
pub(crate) type CutLogKey = (u64, Option<u64>, Option<std::time::SystemTime>);

/// The cut log as read, with the key and the revision of the presets then.
type CutLogRead = ((CutLogKey, u64), Arc<crate::cutlog::CutLog>);

/// Media new documents start on when the plotter lists it (see
/// [`Session::default_media`]).
pub const DEFAULT_MEDIA: &str = "mat-12x12";

/// One open document with its selection and undo history.
#[derive(Debug)]
pub struct DocState {
    /// Stable id, unique for the life of the process. A replaced document
    /// and a clone get a new id.
    id: u64,
    pub document: Document,
    pub selection: BTreeSet<ObjectId>,
    pub undo: UndoStack<Document>,
    pub path: Option<PathBuf>,
    pub dirty: bool,
    /// The revision the last successful save started from, before it moved
    /// the links of imported files and touched the document. `None` when
    /// the document changed while that save was written. A save that moves
    /// links raises the revision, so this tells a job clicked just before
    /// the save that the file holds what it cut
    /// ([`crate::save_offer::job_offer`]).
    pub saved_from: Option<u64>,
    /// The revision the last Undo or Redo left
    /// ([`DocState::came_by_history`]).
    pub(crate) history: Option<u64>,
    /// Where its speed, force and passes were in use.
    pub(crate) in_use: crate::in_use::InUse,
    /// The revision that added each step since the document was opened
    /// ([`DocState::step_added_at`]).
    steps_added: HashMap<StepId, u64>,
    /// The job last built by `job.preview` or `job.send`.
    last_job: Option<Arc<JobResult>>,
    /// The job last sent from this document, kept apart from previews.
    last_sent: Option<Arc<JobResult>>,
    /// The last simulation (`job.simulate`), valid only while its key
    /// matches (see [`Session::last_sim`]). Dropped as soon as the key no
    /// longer matches, so a stale trace never holds memory.
    last_sim: Option<Arc<SimRun>>,
    /// The summary of the last simulation, kept after its run was dropped.
    sim_summary: Option<Arc<SimSummary>>,
    /// How many jobs were sent from this document.
    last_sent_rev: u64,
    /// Counts changes of `document`, so work done outside the session lock
    /// can tell whether the document changed meanwhile.
    revision: u64,
    /// `placed_bounds` of each object, for `document.state`.
    bounds_cache: HashMap<ObjectId, BoundsEntry>,
    /// The burst of coalescing moves whose undo step is the newest one.
    burst: Option<Burst>,
    /// The groups by shape that wait for the end of a run of moves
    /// ([`Session::settle_moves`]).
    waiting: Option<Waiting>,
    /// The groups by shape are cut from another sheet since a change of the job,
    /// and its earlier cuts were not read then: the next change plans them.
    plan_later: bool,
    /// The cut geometry last built for this document, with its key (see
    /// [`DocState::cut_geometry`]). Behind a lock so a reader that holds
    /// the session only for reading can fill it.
    cut_cache: Mutex<Option<(CacheKey, Arc<CutGeometry>)>>,
    /// What lies on the sheets of the document at a revision
    /// ([`DocState::sheet`]).
    sheet_cache: Mutex<Option<(u64, Sheet)>>,
}

/// The document revision of a cut geometry seed's key: no document ever
/// reaches it, so no reader takes the seed as it is.
const SEED_REVISION: u64 = u64::MAX;

/// What a document's cached cut geometry was built for: the document's
/// revision, the profiles' revision, the material data's revision, the
/// plotter and material, and the flatten tolerance and minimum feature
/// width taken from them.
#[derive(Debug, Clone, PartialEq)]
pub struct CacheKey {
    pub doc_revision: u64,
    pub profiles_revision: u64,
    /// [`crate::materials::MaterialsState::revision`]: an edit of an own
    /// material's facts. It is not the whole cut log: a send alone leaves
    /// the geometry as it is. A rating or a saved setting writes result
    /// lines, which bump this revision too
    /// (`Session::note_result_lines`), so the geometry is built again
    /// then, seeded from the one before.
    pub materials_revision: u64,
    pub plotter_id: String,
    pub material_id: String,
    pub tol: f64,
    pub min_width_mm: f64,
}

/// Groups by shape that something was moved beside, step by step.
#[derive(Debug, Clone)]
struct Waiting {
    /// What moves, see [`run_of_moves`].
    run: String,
    groups: Vec<ObjectId>,
}

/// The run of moves that a command of the window goes on with: it moves the
/// same things under one `coalesce_key`, as the arrow keys do. `None` for
/// everything else, and for an agent, who reads the answer of every move.
fn run_of_moves(id: &str, params: &serde_json::Value, origin: Origin) -> Option<String> {
    let moves = origin == Origin::User && matches!(id, "object.move" | "shape.move");
    let key = params.get("coalesce_key").filter(|key| key.is_string());
    key.filter(|_| moves)?;
    let what = ["coalesce_key", "ids", "id", "shapes"].map(|name| params.get(name));
    Some(format!("{id} {what:?}"))
}

/// A run of `object.move` calls with one `coalesce_key` that share one
/// undo step (see [`Session::coalesce_with`]).
#[derive(Debug, Clone)]
struct Burst {
    key: String,
    ids: Vec<ObjectId>,
    /// The document revision after the burst's last move. Any other
    /// command, undo or redo raises it and ends the burst. A save ends it
    /// through [`DocState::end_burst`], since it leaves the revision alone.
    revision: u64,
    /// `dirty` before the burst's first move, for a burst that ends where
    /// it started.
    dirty_before: bool,
    /// The redo steps the burst's first move cleared, given back when the
    /// burst ends where it started.
    redo_before: Vec<Document>,
}

/// Everything `placed_bounds` of an object depends on.
#[derive(Debug, Clone, Copy, PartialEq)]
struct BoundsKey {
    geometry: usize,
    transform: Transform,
    local_bounds: Rect,
    cut: CutOptions,
    /// The knife's tolerance and narrowest feature, as bits (slivers do
    /// not count).
    knife: [u64; 2],
}

/// A cached bounding box. The geometry `Arc` is kept so its address cannot
/// be reused by other geometry while the key names it.
#[derive(Debug, Clone)]
struct BoundsEntry {
    key: BoundsKey,
    _geometry: Arc<Vec<CutPath>>,
    bounds: Option<Rect>,
}

impl BoundsKey {
    fn of(o: &Object, min_width: Knife) -> Self {
        Self {
            geometry: Arc::as_ptr(&o.geometry) as usize,
            transform: o.transform,
            local_bounds: o.local_bounds,
            cut: o.cut,
            knife: [
                min_width.tolerance_mm.to_bits(),
                min_width.min_width_mm.to_bits(),
            ],
        }
    }
}

fn next_doc_id() -> u64 {
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// A clone is a new document: it gets its own id.
impl Clone for DocState {
    fn clone(&self) -> Self {
        Self {
            id: next_doc_id(),
            document: self.document.clone(),
            selection: self.selection.clone(),
            undo: self.undo.clone(),
            path: self.path.clone(),
            dirty: self.dirty,
            saved_from: self.saved_from,
            history: None,
            in_use: self.in_use.clone(),
            steps_added: self.steps_added.clone(),
            last_job: self.last_job.clone(),
            last_sent: self.last_sent.clone(),
            last_sim: self.last_sim.clone(),
            sim_summary: self.sim_summary.clone(),
            last_sent_rev: self.last_sent_rev,
            revision: self.revision,
            bounds_cache: self.bounds_cache.clone(),
            burst: self.burst.clone(),
            waiting: self.waiting.clone(),
            plan_later: self.plan_later,
            cut_cache: Mutex::new(self.cut_cache_entry()),
            sheet_cache: Mutex::default(),
        }
    }
}

impl DocState {
    /// Whether a group by shape in it waits ([`Session::settle_moves`]).
    pub(crate) fn waits(&self) -> bool {
        self.waiting.is_some()
    }

    /// Stable id of this open document.
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn new(document: Document) -> Self {
        Self {
            id: next_doc_id(),
            document,
            selection: BTreeSet::new(),
            undo: UndoStack::default(),
            path: None,
            dirty: false,
            saved_from: None,
            history: None,
            in_use: Default::default(),
            steps_added: HashMap::new(),
            last_job: None,
            last_sent: None,
            last_sim: None,
            sim_summary: None,
            last_sent_rev: 0,
            revision: 0,
            bounds_cache: HashMap::new(),
            burst: None,
            waiting: None,
            plan_later: false,
            cut_cache: Mutex::default(),
            sheet_cache: Mutex::default(),
        }
    }

    /// Replaces the document (undo, redo, a restored state) and notes the
    /// change, so everything keyed on the revision is built again.
    pub fn set_document(&mut self, document: Document) {
        self.document = document;
        self.touch();
    }

    /// Puts back the document a failed command started from. The revision
    /// stays: the document is the one it names again. The cut geometry
    /// cache cannot go stale by this, since it is checked object by object
    /// (see [`DocState::cut_geometry`]). What was read of the failed state
    /// for the sheets goes.
    pub(crate) fn restore_document(&mut self, document: Document) {
        self.document = document;
        self.sheet_cache = Mutex::default();
    }

    /// What lies on the sheets of the document ([`crate::sheet`]), read once
    /// per revision: the inputs of all steps share it. For what the window
    /// shows. A send reads the document itself ([`crate::jobs::freeze`]).
    pub fn sheet(&self) -> Sheet {
        let mut cache = self
            .sheet_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match &*cache {
            Some((revision, sheet)) if *revision == self.revision => sheet.clone(),
            _ => {
                let sheet = Sheet::of(&self.document);
                *cache = Some((self.revision, sheet.clone()));
                sheet
            }
        }
    }

    fn cut_cache_entry(&self) -> Option<(CacheKey, Arc<CutGeometry>)> {
        self.cut_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// The cut geometry for `key`: the cached one when it was built for
    /// this key and still fits the document's objects, else `build`, which
    /// gets the cached one to take unchanged objects from (C2: the cache is
    /// keyed, never cleared by a flag, so undo, redo and profile edits
    /// cannot leave it stale). The object check also covers a command that
    /// reads the geometry half way, before its change raised the revision.
    /// `objects` are this document's objects as a job input reads them.
    pub fn cut_geometry(
        &self,
        key: CacheKey,
        objects: &[crate::job::JobObject],
        build: impl FnOnce(Option<&Arc<CutGeometry>>) -> Arc<CutGeometry>,
    ) -> Arc<CutGeometry> {
        let mut cache = self
            .cut_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((k, g)) = cache.as_ref()
            && *k == key
            && g.is_for(objects, key.tol, key.min_width_mm)
        {
            return g.clone();
        }
        let built = build(cache.as_ref().map(|(_, g)| g));
        *cache = Some((key, built.clone()));
        built
    }

    /// The cached cut geometry, whatever it was built for: a seed for a
    /// build outside the session lock (see `JobInput::with_seed`).
    pub fn cached_cut_geometry(&self) -> Option<Arc<CutGeometry>> {
        self.cut_cache_entry().map(|(_, g)| g)
    }

    /// The key of the cached cut geometry, if any.
    pub fn cut_cache_key(&self) -> Option<CacheKey> {
        self.cut_cache_entry().map(|(k, _)| k)
    }

    /// Stores cut geometry built outside the session lock, but only if the
    /// document is still at the revision of `key`: work done on an older
    /// state is never stored.
    pub fn store_cut_geometry(&self, key: CacheKey, geometry: Arc<CutGeometry>) -> bool {
        if key.doc_revision != self.revision {
            return false;
        }
        *self
            .cut_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((key, geometry));
        true
    }

    /// Counts changes of the document. Commands that change it, undo, redo
    /// and saving (links) raise it.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// `commands::placed_bounds` of every object, in document order, for a
    /// knife whose narrowest feature is `min_width`. Only objects whose
    /// geometry, transform or cut options (or the width) changed since the
    /// last call are computed again.
    pub fn placed_bounds_all(&mut self, min_width: Knife) -> Vec<Option<Rect>> {
        let cache = &mut self.bounds_cache;
        let objects = &self.document.objects;
        let alive: std::collections::HashSet<_> = objects.iter().map(|o| o.id).collect();
        cache.retain(|id, _| alive.contains(id));
        objects
            .iter()
            .map(|o| {
                let key = BoundsKey::of(o, min_width);
                match cache.get(&o.id) {
                    Some(e) if e.key == key => e.bounds,
                    _ => {
                        let bounds = crate::commands::placed_bounds(o, min_width);
                        cache.insert(
                            o.id,
                            BoundsEntry {
                                key,
                                _geometry: o.geometry.clone(),
                                bounds,
                            },
                        );
                        bounds
                    }
                }
            })
            .collect()
    }

    /// The revision that added step `id` to this open document; `None` for
    /// a step it was opened with. The id of a removed last step goes to
    /// the next new one, and its name and material often too: this tells
    /// them apart. Undo and redo add no step.
    pub fn step_added_at(&self, id: StepId) -> Option<u64> {
        self.steps_added.get(&id).copied()
    }

    /// Notes a change of the document.
    pub(crate) fn touch(&mut self) {
        self.revision += 1;
        self.drop_stale_sim(None);
    }

    /// Ends the burst of coalescing moves, so the next move records a step
    /// of its own. A save calls it: the saved file is the new reference
    /// for `dirty`, so the burst can no longer give back its old flag.
    pub(crate) fn end_burst(&mut self) {
        self.burst = None;
    }

    /// The job last built by `job.preview` or `job.send`.
    pub fn last_job(&self) -> Option<&JobResult> {
        self.last_job.as_deref()
    }

    /// The job last sent from this document, whatever was previewed since.
    pub fn last_sent(&self) -> Option<&Arc<JobResult>> {
        self.last_sent.as_ref()
    }

    /// How many jobs were sent from this document, so a viewer can spot a
    /// new send without comparing bytes.
    pub fn last_sent_rev(&self) -> u64 {
        self.last_sent_rev
    }

    /// The last simulation stored in this document, whatever it was run
    /// on: [`Session::last_sim`] gives it only while it is still valid.
    pub fn stored_sim(&self) -> Option<&Arc<SimRun>> {
        self.last_sim.as_ref()
    }

    /// Stores a simulation of this document (see `simulate::store`).
    pub(crate) fn set_last_sim(&mut self, run: Arc<SimRun>) {
        self.sim_summary = Some(Arc::new(run.summary()));
        self.last_sim = Some(run);
    }

    /// The summary of the last simulation of this document, also after
    /// its run (trace, samples and job) was dropped as stale. Its key says
    /// what it was run for.
    pub fn sim_summary(&self) -> Option<&Arc<SimSummary>> {
        self.sim_summary.as_ref()
    }

    /// Drops the last simulation's run when its key no longer matches the
    /// document's revision (or the profiles' and the material data's
    /// revisions, the default distance on a roll and where the job goes, when
    /// given), keeping only its summary.
    pub(crate) fn drop_stale_sim(&mut self, revisions: Option<(u64, u64, u64, Goes)>) {
        let stale = self.last_sim.as_ref().is_some_and(|r| {
            r.key.doc_id != self.id
                || r.key.doc_revision != self.revision
                || revisions.is_some_and(|(p, m, gap, goes)| {
                    p != r.key.profiles_revision
                        || m != r.key.materials_revision
                        || gap != r.key.roll_gap
                        || goes != r.key.goes
                })
        });
        if stale {
            self.last_sim = None;
        }
    }

    /// A built (previewed) job.
    pub(crate) fn set_last_job(&mut self, job: JobResult) {
        self.last_job = Some(Arc::new(job));
    }

    /// A sent job: the last job and the last sent one.
    pub(crate) fn set_last_sent(&mut self, job: Arc<JobResult>) {
        self.last_job = Some(job.clone());
        self.last_sent = Some(job);
        self.last_sent_rev += 1;
    }

    /// Whether the document is as an Undo or a Redo left it.
    pub fn came_by_history(&self) -> bool {
        self.history == Some(self.revision)
    }

    /// True for an empty document nobody has touched: no objects, no
    /// unsaved changes, no path and nothing to undo or redo. Opening a
    /// project or starting a new one may reuse it.
    pub fn is_pristine(&self) -> bool {
        self.document.objects.is_empty()
            && !self.dirty
            && self.path.is_none()
            && !self.undo.can_undo()
            && !self.undo.can_redo()
    }

    /// A copy for a command run off the session lock (`crate::unlocked`):
    /// the same id, revision, document, selection, jobs and caches, but no
    /// undo history (it is not needed and not cheap to copy). Only commands
    /// that never read the undo history or the burst run on it.
    pub(crate) fn twin(&self) -> DocState {
        DocState {
            id: self.id,
            document: self.document.clone(),
            selection: self.selection.clone(),
            undo: UndoStack::default(),
            path: self.path.clone(),
            dirty: self.dirty,
            saved_from: self.saved_from,
            history: None,
            in_use: Default::default(),
            steps_added: self.steps_added.clone(),
            last_job: self.last_job.clone(),
            last_sent: self.last_sent.clone(),
            last_sim: self.last_sim.clone(),
            sim_summary: self.sim_summary.clone(),
            last_sent_rev: self.last_sent_rev,
            revision: self.revision,
            bounds_cache: self.bounds_cache.clone(),
            burst: None,
            waiting: None,
            plan_later: false,
            cut_cache: Mutex::new(self.cut_cache_entry()),
            sheet_cache: Mutex::default(),
        }
    }

    /// Adds the pieces of `extra` (cut geometry a command built on an
    /// older snapshot) to the cached cut geometry, for the objects it does
    /// not hold: a seed only, checked object by object when it is read.
    pub(crate) fn seed_cut_geometry(&self, extra: &Arc<CutGeometry>) {
        let mut cache = self
            .cut_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let seed = match cache.take() {
            Some((_, g)) => crate::cutgeom::merged_seed(&g, extra),
            None => extra.clone(),
        };
        // A key no reader asks for: the merged geometry is only ever a
        // seed for the next build, never read as it is.
        let key = CacheKey {
            doc_revision: SEED_REVISION,
            profiles_revision: u64::MAX,
            materials_revision: u64::MAX,
            plotter_id: String::new(),
            material_id: String::new(),
            tol: f64::NAN,
            min_width_mm: f64::NAN,
        };
        *cache = Some((key, seed));
    }

    /// What a twin started from, so [`DocState::adopt`] can tell what the
    /// command changed from what changed here meanwhile.
    pub(crate) fn twin_base(&self) -> TwinBase {
        TwinBase {
            selection: self.selection.clone(),
            dirty: self.dirty,
            last_job: self.last_job.clone(),
            last_sim: self.last_sim.clone(),
        }
    }

    /// Takes over what a command did on `twin`, a [`DocState::twin`] of
    /// this document taken at `base`, while the document is still at the
    /// revision the twin started from (the caller checks). The result is
    /// the same as if the command had run here: the new document with one
    /// undo step (when the command recorded one), the revision, the dirty
    /// flag, the selection and the job it built, and the caches it filled.
    /// A selection or dirty flag the command left alone keeps the value it
    /// has here, which the window may have changed meanwhile.
    pub(crate) fn adopt(&mut self, base: &TwinBase, twin: DocState) {
        debug_assert_eq!(self.id, twin.id);
        let mut recorded = false;
        if twin.revision != self.revision {
            // `run_command` records at most one step on the empty history.
            if let Some(before) = twin.undo.last() {
                self.undo.record(before.clone());
                self.burst = None;
                recorded = true;
            }
            // Which step is active or hidden is no edit: the view as it
            // is here stays, but for steps the new document does not have.
            let view = self.document.step_view.clone();
            self.document = twin.document;
            self.steps_added = twin.steps_added;
            self.document.step_view = view;
            self.document.prune_step_view();
            self.revision = twin.revision;
        }
        // A recorded change always leaves the document dirty, even when a
        // save finished meanwhile: that file holds the state before it.
        if recorded || twin.dirty != base.dirty {
            self.dirty = twin.dirty;
        }
        if twin.selection != base.selection {
            self.selection = twin.selection;
        }
        self.prune_selection();
        let same_job = match (&twin.last_job, &base.last_job) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same_job {
            self.last_job = twin.last_job;
        }
        let same_sim = match (&twin.last_sim, &base.last_sim) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same_sim {
            self.last_sim = twin.last_sim;
            self.sim_summary = twin.sim_summary;
        }
        self.drop_stale_sim(None);
        self.bounds_cache.extend(twin.bounds_cache);
        let entry = twin
            .cut_cache
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // The cache is what the command left in it, as if it had run
        // here: it is checked object by object on every read, so an entry
        // built half way through the command is as good here as there.
        // A seed (`seed_cut_geometry`) the command never built from stays
        // out: it would push out the live document's own entry.
        let seed = entry
            .as_ref()
            .is_some_and(|(k, _)| k.doc_revision == SEED_REVISION);
        if entry.is_some() && !seed {
            *self
                .cut_cache
                .get_mut()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = entry;
        }
    }

    /// Drops selected ids that no longer exist in the document.
    pub fn prune_selection(&mut self) {
        let doc = &self.document;
        self.selection.retain(|id| doc.get(*id).is_some());
    }
}

/// The selection, dirty flag and last job a [`DocState::twin`] started
/// from.
pub(crate) struct TwinBase {
    selection: BTreeSet<ObjectId>,
    dirty: bool,
    last_job: Option<Arc<JobResult>>,
    last_sim: Option<Arc<SimRun>>,
}

/// Compares embedded sources, the expensive part (up to 50 MB of bytes;
/// shared bytes compare by pointer first).
fn same_source(a: &flatcraft_core::document::Source, b: &flatcraft_core::document::Source) -> bool {
    #[cfg(test)]
    tests::SOURCE_COMPARES.with(|n| n.set(n.get() + 1));
    a == b
}

/// True if two documents differ at most in the objects' source links.
/// The cheap fields of every object first, then geometry (by `Arc`, then by
/// value) and the embedded bytes last.
fn same_except_links(a: &Document, b: &Document) -> bool {
    same_except_links_and(a, b, false)
}

/// How near two transforms must be to count as the same at the end of a
/// burst, in mm and degrees. A text keeps its alignment point by adding
/// the difference to its centre, so words that change and change back
/// may leave the last bits of the centre changed.
const BURST_NOISE: f64 = 1e-9;

/// True if `a` and `b` differ at most by [`BURST_NOISE`].
fn near_transform(a: &Transform, b: &Transform) -> bool {
    let near = |x: f64, y: f64| x == y || (x - y).abs() <= BURST_NOISE;
    a.mirror == b.mirror
        && near(a.center_mm.x, b.center_mm.x)
        && near(a.center_mm.y, b.center_mm.y)
        && near(a.scale_x, b.scale_x)
        && near(a.scale_y, b.scale_y)
        && near(a.rotation_deg, b.rotation_deg)
}

/// [`same_except_links`]. At the end of a burst (`burst_end`) the next
/// free object id is not compared, and transforms may differ by
/// [`BURST_NOISE`].
fn same_except_links_and(a: &Document, b: &Document, burst_end: bool) -> bool {
    let pairs = || a.objects.iter().zip(&b.objects);
    a.job == b.job
        && a.description == b.description
        && a.notes == b.notes
        && (burst_end || a.next_id == b.next_id)
        && a.format_version == b.format_version
        && a.objects.len() == b.objects.len()
        && a.groups == b.groups
        && a.ignored_pairs == b.ignored_pairs
        && a.ignored_groups == b.ignored_groups
        && a.hidden_issues == b.hidden_issues
        && pairs().all(|(x, y)| {
            x.id == y.id
                && x.parent == y.parent
                && x.name == y.name
                && x.visible == y.visible
                && x.cut_enabled == y.cut_enabled
                && x.cut_alone == y.cut_alone
                && x.step == y.step
                && x.projection == y.projection
                && (x.transform == y.transform
                    || burst_end && near_transform(&x.transform, &y.transform))
                && x.cut == y.cut
                && x.keep == y.keep
                && x.frame == y.frame
                && x.local_bounds == y.local_bounds
                && x.link_group == y.link_group
                && x.offset == y.offset
                && x.test_pattern == y.test_pattern
                && x.text == y.text
                && x.handwriting == y.handwriting
                && x.bridge == y.bridge
                && x.basic_shape == y.basic_shape
                && x.shapes == y.shapes
                && x.line_style == y.line_style
                && x.line_styles == y.line_styles
        })
        && pairs().all(|(x, y)| {
            std::sync::Arc::ptr_eq(&x.geometry, &y.geometry) || x.geometry == y.geometry
        })
        && pairs().all(|(x, y)| same_source(&x.source, &y.source))
}

/// True if a command left the document as it was.
fn same_document(a: &Document, b: &Document) -> bool {
    same_links(a, b) && same_except_links(a, b)
}

/// True if a burst of commands ended where it started: the document as it
/// was, but for the next free object id. A burst that made an object and
/// deleted it again moved that id on, and ids are never used twice.
fn same_document_but_next_id(start: &Document, now: &Document) -> bool {
    same_links(start, now) && same_except_links_and(start, now, true)
}

/// True if the objects of two documents have the same source links.
fn same_links(a: &Document, b: &Document) -> bool {
    a.objects.len() == b.objects.len()
        && a.objects
            .iter()
            .zip(&b.objects)
            .all(|(x, y)| x.link == y.link)
}

/// What a command that changes session state may change in one open
/// document, kept to undo a panic (see [`Session::roll_back`]).
struct DocSnapshot {
    id: u64,
    document: Document,
    selection: BTreeSet<ObjectId>,
    undo: UndoStack<Document>,
    path: Option<PathBuf>,
    dirty: bool,
    saved_from: Option<u64>,
    /// Only for a document the command removed: the rest of its state.
    revision: u64,
    last_job: Option<Arc<JobResult>>,
    last_sent: Option<Arc<JobResult>>,
    last_sent_rev: u64,
}

/// The open documents and the active one, before a command.
pub(crate) struct SessionSnapshot {
    docs: Vec<DocSnapshot>,
    active: usize,
}

/// The engine state shared by the GUI, the MCP server and tests.
#[derive(Debug)]
pub struct Session {
    pub docs: Vec<DocState>,
    pub active: usize,
    pub profiles: ProfileStore,
    pub prefs: Preferences,
    /// The saved machines (`machines.toml`).
    pub machines: Machines,
    /// The designs collected to be cut together, newest first.
    pub cut_list: CutList,
    /// The machine the person picked for an open design, by its id
    /// ([`Session::pick_machine`]).
    pub(crate) machine_picks: std::collections::HashMap<u64, crate::machines::MachineId>,
    /// The machine an open design stays on without a pick
    /// ([`Session::keep_on`]).
    pub(crate) machine_keeps: std::collections::HashMap<u64, crate::machines::MachineId>,
    /// See [`Session::destination`].
    pub(crate) goes: crate::destination::Memo,
    /// The job runner: queues and workers per machine, outside the
    /// session lock. Scratch sessions share it.
    pub jobs: Arc<crate::jobs::JobRunner>,
    /// When to read `machines.toml` again ([`Session::follow_tools`]).
    /// `None` in a scratch session, which keeps the machines of its
    /// snapshot.
    machines_watch: Option<crate::machines_watch::MachinesWatch>,
    /// The plotters connected over USB, shared with the job runner, which
    /// lists and opens through it on its own threads. Never hold it while
    /// holding the runner's state, and never during a listing or an open
    /// ([`crate::devices::DeviceWatch::finder`]).
    pub devices: Arc<Mutex<crate::devices::DeviceWatch>>,
    /// The sleep the USB transports hand their waits to
    /// ([`Session::set_usb_sleep`]), shared with the job runner's
    /// transports.
    usb_sleep: UsbSleep,
    pub has_ui: bool,
    /// Directory of the preferences and user presets. Agents may not write here.
    pub config_dir: PathBuf,
    /// The person's home folder, which a debug report writes as `~`. Only
    /// `main` sets it ([`crate::prefs::home_dir`]); `None` in tests that
    /// do not set one, and library code never looks it up.
    pub home_dir: Option<PathBuf>,
    /// When an agent last ran a command, by [`Session::clock`] (see
    /// [`Session::mark_agent_activity`]).
    pub last_agent_activity: Option<Instant>,
    /// The MCP client of a window session (`flatcraft mcp --window`)
    /// closed the connection: no agent can reach this session any more.
    /// The window stays open and says so.
    pub agent_disconnected: bool,
    /// The monotonic clock agent activity is stamped with. The window sets
    /// its own clock here, so its agent pill and the stamps agree; tests
    /// move it without sleeping.
    pub clock: AgentClock,
    /// Set by a mutating command that ended up changing nothing the user
    /// would undo (see `mark_no_user_change`). Reset before every command.
    no_user_change: bool,
    /// Set by a move that may join the undo step of the burst before it
    /// (see `coalesce_with`). Reset before every command.
    coalesce: Option<(String, Vec<ObjectId>)>,
    /// Set by [`Session::watch_prefs_file`] (headless MCP).
    prefs_watch: Option<PrefsWatch>,
    /// The last [`Session::update_prefs`] could not write: `prefs` may name
    /// hands that no stored list has.
    prefs_not_stored: bool,
    /// A person switched "Allow agents to start jobs" off, and the file
    /// still has it on ([`Session::store_prefs`]): it stays off until a
    /// store works.
    agents_off: bool,
    /// The hand a person wrote with last (`None` in it is the built-in one),
    /// while the file does not have it: the next store takes it along.
    pub(crate) hand_not_stored: Option<Option<crate::handwriting::hands::HandId>>,
    /// The hands that were removed since this session began: the documents
    /// open then may still hold an older name of one.
    hands_gone: Vec<crate::handwriting::hands::Gone>,
    /// What the person has to know about jobs that FlatCraft did not see the
    /// end of ([`crate::begun::take_in`]), until it is shown.
    begun_warning: Option<String>,
    /// The last warning about a broken or unreadable preferences file that
    /// nobody showed yet (see [`Session::take_prefs_warning`]).
    prefs_warning: Option<String>,
    /// One save at a time (see [`Session::save_gate`]).
    save_gate: Arc<Mutex<()>>,
    /// Counts the lines this session added to the cut log.
    cut_log_rev: u64,
    /// The [`ProfileStore::revision`] the last
    /// [`Session::refresh_arrangements`] saw.
    arranged_profiles: u64,
    /// The materials it saw: their revision and the default one. They say what
    /// is cut the other way round.
    arranged_materials: (u64, String),
    /// The newest finished sends to the simulator, oldest first, at most
    /// [`SIMULATOR_SENDS_KEPT`].
    simulator_sends: std::collections::VecDeque<SimulatorSendNote>,
    /// The cut log as read at a revision and file stamp (see
    /// [`Session::cut_log`]).
    cut_log_cache: Mutex<Option<CutLogRead>>,
    /// The material database: the shipped tree and the own layer, with the
    /// suggestions asked for so far.
    pub materials: crate::materials::MaterialsState,
    /// The object clipboard (`object.copy`, `object.cut`): one for all
    /// open documents, never saved and not part of undo.
    pub(crate) clipboard: Option<crate::clipboard::Clipboard>,
    /// The fonts texts are set in (see [`Session::fonts`]).
    fonts: Fonts,
    /// The single-line scan over `fonts`, once something asked for it
    /// (see [`Session::font_scan`]).
    font_scan: Option<Arc<crate::text::scan::Scan>>,
    /// The settings of the last text made or changed in this session, for
    /// the next new text. Not part of any document: never saved or undone.
    pub(crate) last_text: Option<crate::text::TextDefaults>,
    /// The settings of the last handwriting made or changed in this
    /// session, for the next new one, like `last_text`.
    pub(crate) last_handwriting: Option<crate::handwriting::HandwritingDefaults>,
    /// Who writes by hand: the model and whose turn it is. A new session
    /// has no model; the app gives it one ([`Session::set_handwriter`]).
    pub handwriter: Arc<crate::handwriting::Handwriter>,
    /// The documents the window has words for handwriting for that are not
    /// written yet.
    pub unwritten: BTreeSet<u64>,
    /// Tests only: runs in the write step of every save, without the
    /// session lock, with the file the save replaces.
    #[doc(hidden)]
    pub save_write_hook: Option<SaveWriteHook>,
    /// How `journal.list` reads the whole journal, off the session lock:
    /// [`crate::cutlog::read_all`]. Tests only change it, to see that the
    /// lock is free while it reads.
    #[doc(hidden)]
    pub journal_reader: JournalReader,
    /// Where the ticked earlier jobs cut, read off the lock
    /// ([`crate::earlier::hand_in`]).
    pub(crate) earlier_known: Vec<Arc<crate::earlier::Known>>,
    /// The earlier cuts that the running call names itself, only for as long
    /// as it runs ([`crate::earlier::around::Named`]).
    pub(crate) earlier_call: Option<Arc<crate::earlier::around::Named>>,
    /// The outlines of shapes that were packed by shape.
    pub(crate) outlines: crate::by_shape::Outlines,
    /// What the groups by shape took of their work in the command that runs.
    pub(crate) shape_spent: crate::auto_group::shapes::Spent,
    /// What stops the command that runs in this scratch session.
    pub(crate) pace: Option<Arc<crate::handwriting::Pace>>,
    /// Tests only: runs in the compute step of every command that runs off
    /// the session lock (`crate::unlocked`), without the lock, with the
    /// command id.
    #[doc(hidden)]
    pub unlocked_hook: Option<UnlockedHook>,
}

/// The font handle of a session. Only so the session can be printed.
#[derive(Clone)]
struct Fonts(FontLibrary);

/// The sleep of the USB transports ([`Session::set_usb_sleep`]).
struct UsbSleep(Arc<Mutex<crate::jobs::usb::Sleep>>);

impl std::fmt::Debug for UsbSleep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("UsbSleep")
    }
}

impl std::fmt::Debug for Fonts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FontLibrary")
    }
}

/// A monotonic clock (see [`Session::clock`]): agent activity goes by it.
#[derive(Clone)]
pub struct AgentClock(pub Arc<dyn Fn() -> Instant + Send + Sync>);

impl Default for AgentClock {
    fn default() -> Self {
        Self(Arc::new(Instant::now))
    }
}

impl std::fmt::Debug for AgentClock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AgentClock")
    }
}

/// A test hook for the compute step of a command that runs off the
/// session lock (see [`Session::unlocked_hook`]).
#[derive(Clone)]
pub struct UnlockedHook(pub Arc<dyn Fn(&str) + Send + Sync>);

impl std::fmt::Debug for UnlockedHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("UnlockedHook")
    }
}

/// How the whole journal is read (see [`Session::journal_reader`]).
#[derive(Clone)]
pub struct JournalReader(pub Arc<dyn Fn(&std::path::Path) -> crate::cutlog::CutLog + Send + Sync>);

impl Default for JournalReader {
    fn default() -> Self {
        Self(Arc::new(crate::cutlog::read_all))
    }
}

impl std::fmt::Debug for JournalReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("JournalReader")
    }
}

/// A test hook for the write step of a save (see
/// [`Session::save_write_hook`]).
#[derive(Clone)]
pub struct SaveWriteHook(pub Arc<dyn Fn(&std::path::Path) + Send + Sync>);

impl std::fmt::Debug for SaveWriteHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SaveWriteHook")
    }
}

/// How often a headless session looks at the preferences file.
pub const PREFS_CHECK_INTERVAL: Duration = Duration::from_secs(1);

/// Modification time and size of the preferences file (see
/// [`Preferences::stamp`]).
type PrefsStamp = Option<(Option<std::time::SystemTime>, u64)>;

/// What a headless session knows about the preferences file.
#[derive(Debug, Clone)]
struct PrefsWatch {
    last_check: Option<Instant>,
    /// The file as it was at the last successful read.
    stamp: PrefsStamp,
    /// The file as it was when a failed read was last reported, so a file
    /// that stays broken is reported once, not every second.
    warned: Option<PrefsStamp>,
}

/// Puts into `p`, as the file has it, what could not be stored in it: that
/// agents may start no jobs (`agents_off`), and the hand used last.
fn keep_unstored(
    p: &mut Preferences,
    agents_off: bool,
    hand: &Option<Option<crate::handwriting::hands::HandId>>,
) {
    p.allow_agent_cuts &= !agents_off;
    if let Some(last) = hand {
        let list = &mut p.handwriting;
        // Another window may have removed it.
        if last.as_ref().is_none_or(|id| list.find(id).is_some()) {
            list.last.clone_from(last);
        }
    }
}

impl Session {
    /// Starts with one empty document that uses the preference defaults and
    /// the default mat ([`Session::default_media`]).
    pub fn new(
        profiles: ProfileStore,
        prefs: Preferences,
        has_ui: bool,
        config_dir: PathBuf,
    ) -> Self {
        let finder: Arc<dyn flatcraft_device::link::Finder> =
            Arc::from(flatcraft_device::link::system_finder());
        Self::with_finder(profiles, prefs, has_ui, config_dir, finder)
    }

    /// [`Session::new`] with the plotters `finder` lists and opens (tests
    /// pass a fake; [`Session::new`] the real USB ports). Nothing is listed
    /// before a USB job runs or [`Session::poll_devices`] is called.
    pub fn with_finder(
        profiles: ProfileStore,
        prefs: Preferences,
        has_ui: bool,
        config_dir: PathBuf,
        finder: Arc<dyn flatcraft_device::link::Finder>,
    ) -> Self {
        let devices = Arc::new(Mutex::new(crate::devices::DeviceWatch::shared(finder)));
        let usb_sleep = Arc::new(Mutex::new(crate::jobs::usb::real_sleep()));
        let arranged_profiles = profiles.revision();
        let profiles_dir = profiles.user_dir().to_path_buf();
        let materials = crate::materials::MaterialsState::load(&config_dir);
        let arranged_materials = (materials.revision, prefs.default_material.clone());
        // Before the machines are read: it ticks the jobs it finds.
        let begun_warning = crate::begun::take_in(&crate::earlier::start::Folders {
            config: config_dir.clone(),
            profiles: profiles_dir.clone(),
        });
        let (machines, unread) = Machines::load_reporting(&config_dir);
        let mut machines_watch = crate::machines_watch::MachinesWatch::new(machines.clone());
        machines_watch.started_with(&config_dir, unread.as_ref());
        let cut_list = CutList::load(&config_dir);
        let mut s = Self {
            cut_list,
            docs: Vec::new(),
            active: 0,
            profiles,
            prefs,
            machines,
            machines_watch: Some(machines_watch),
            jobs: crate::jobs::JobRunner::with_config_dir(
                Box::new(crate::jobs::usb::PlotterTransports::new(
                    Arc::clone(&devices),
                    config_dir.clone(),
                    profiles_dir.clone(),
                    Arc::clone(&usb_sleep),
                )),
                config_dir.clone(),
                profiles_dir,
            ),
            devices,
            usb_sleep: UsbSleep(usb_sleep),
            has_ui,
            config_dir,
            home_dir: None,
            last_agent_activity: None,
            agent_disconnected: false,
            clock: AgentClock::default(),
            no_user_change: false,
            coalesce: None,
            prefs_watch: None,
            prefs_not_stored: false,
            agents_off: false,
            hand_not_stored: None,
            hands_gone: Vec::new(),
            begun_warning,
            prefs_warning: None,
            save_gate: Arc::default(),
            cut_log_rev: 0,
            arranged_profiles,
            arranged_materials,
            machine_picks: Default::default(),
            machine_keeps: Default::default(),
            goes: Default::default(),
            simulator_sends: std::collections::VecDeque::new(),
            cut_log_cache: Mutex::default(),
            materials,
            clipboard: None,
            fonts: Fonts(FontLibrary::shipped()),
            font_scan: None,
            last_text: None,
            last_handwriting: None,
            handwriter: Arc::new(crate::handwriting::Handwriter::none()),
            unwritten: BTreeSet::new(),
            save_write_hook: None,
            journal_reader: JournalReader::default(),
            earlier_known: Vec::new(),
            earlier_call: None,
            outlines: Default::default(),
            shape_spent: Default::default(),
            pace: None,
            unlocked_hook: None,
        };
        s.docs.push(s.new_doc_state());
        s
    }

    /// A private session that holds only a twin of the open document at
    /// `index` ([`DocState::twin`]), active in it, and copies of the
    /// profiles and preferences, for a command run off the session lock
    /// (`crate::unlocked`). It never reads the preferences file, never
    /// sends and never saves.
    pub(crate) fn scratch_of(&self, index: usize) -> Session {
        self.scratch_with(self.docs[index].twin())
    }

    /// [`Session::scratch_of`] with `sheet` as its one, unsaved document,
    /// for a joined job on `machine` (`crate::cut_list::send`): what is open
    /// here stays as it is.
    pub(crate) fn for_sheet(
        &self,
        sheet: Document,
        machine: &crate::machines::MachineId,
    ) -> Session {
        let doc = DocState::new(sheet);
        let picks = std::collections::HashMap::from([(doc.id(), machine.clone())]);
        Session {
            machine_picks: picks,
            ..self.scratch_with(doc)
        }
    }

    pub(crate) fn scratch_with(&self, doc: DocState) -> Session {
        Session {
            docs: vec![doc],
            active: 0,
            profiles: self.profiles.clone(),
            prefs: self.prefs.clone(),
            machines: self.machines.clone(),
            cut_list: self.cut_list.clone(),
            machine_picks: self.machine_picks.clone(),
            machine_keeps: self.machine_keeps.clone(),
            goes: Default::default(),
            jobs: Arc::clone(&self.jobs),
            machines_watch: None,
            devices: Arc::clone(&self.devices),
            usb_sleep: UsbSleep(Arc::clone(&self.usb_sleep.0)),
            has_ui: self.has_ui,
            config_dir: self.config_dir.clone(),
            home_dir: self.home_dir.clone(),
            last_agent_activity: None,
            agent_disconnected: false,
            clock: self.clock.clone(),
            no_user_change: false,
            coalesce: None,
            prefs_watch: None,
            prefs_not_stored: false,
            agents_off: false,
            hand_not_stored: None,
            hands_gone: self.hands_gone.clone(),
            begun_warning: None,
            prefs_warning: None,
            save_gate: Arc::default(),
            cut_log_rev: self.cut_log_rev,
            arranged_profiles: self.profiles.revision(),
            arranged_materials: self.arranged_materials.clone(),
            simulator_sends: self.simulator_sends.clone(),
            cut_log_cache: Mutex::default(),
            materials: self.materials.clone(),
            clipboard: None,
            fonts: self.fonts.clone(),
            font_scan: self.font_scan.clone(),
            last_text: self.last_text.clone(),
            last_handwriting: self.last_handwriting,
            handwriter: Arc::clone(&self.handwriter),
            unwritten: BTreeSet::new(),
            save_write_hook: None,
            journal_reader: self.journal_reader.clone(),
            earlier_known: self.earlier_known.clone(),
            earlier_call: self.earlier_call.clone(),
            outlines: self.outlines.clone(),
            shape_spent: Default::default(),
            pace: None,
            unlocked_hook: None,
        }
    }

    /// The fonts texts are set in. A new session has only the faces
    /// FlatCraft ships; the app gives it the fonts of this computer with
    /// [`Session::set_fonts`]. Cloning shares one library.
    pub fn fonts(&self) -> FontLibrary {
        self.fonts.0.clone()
    }

    /// Sets the fonts texts are set in.
    pub fn set_fonts(&mut self, lib: FontLibrary) {
        self.fonts = Fonts(lib);
        self.font_scan = None;
    }

    /// The single-line scan over the fonts, started now (on its own
    /// thread, with this session's config dir) if nothing started it yet.
    /// Never waits.
    pub fn font_scan(&mut self) -> Arc<crate::text::scan::Scan> {
        let (lib, dir) = (&self.fonts.0, &self.config_dir);
        self.font_scan
            .get_or_insert_with(|| crate::text::scan::Scan::start(lib, dir))
            .clone()
    }

    /// The single-line scan, if something started it.
    pub fn font_scan_now(&self) -> Option<Arc<crate::text::scan::Scan>> {
        self.font_scan.clone()
    }

    /// The settings a new text starts with: those of the last text made or
    /// changed in this session, else the built-in ones.
    pub fn text_defaults(&self) -> crate::text::TextDefaults {
        self.last_text.clone().unwrap_or_default()
    }

    /// Runs `command`, a command whose slow part already ran off the
    /// session lock, with the same bookkeeping as [`Session::execute`]
    /// (undo step, rollback after a panic, linked copies), but without
    /// reading the preferences again: the caller did that when it took
    /// its snapshot.
    pub(crate) fn run_prepared(
        &mut self,
        command: &dyn registry::Command,
        origin: Origin,
    ) -> Result<serde_json::Value, CommandError> {
        self.run_command(command, serde_json::Value::Null, origin)
    }

    /// Replaces the job runner with one that opens its transports through
    /// `transports` (tests pass scripted ones), writing the cut log and the
    /// machines in this session's config dir.
    pub fn use_transports(&mut self, transports: Box<dyn crate::jobs::TransportFactory>) {
        self.jobs = crate::jobs::JobRunner::with_config_dir(
            transports,
            self.config_dir.clone(),
            self.profiles.user_dir().to_path_buf(),
        );
        if let Some(watch) = &mut self.machines_watch {
            watch.new_runner();
        }
    }

    /// Lists the connected plotters now and follows the reset marks
    /// ([`Session::take_device_listing`]). The listing runs without
    /// holding the watch, but under `&mut self`: a caller that holds the
    /// session lock should list on its own (`self.devices` gives the
    /// finder) and hand the listing to [`Session::take_device_listing`].
    ///
    /// No listing ever clears a mark: only the person does, in the window.
    pub fn poll_devices(&mut self) {
        let finder = crate::devices::lock(&self.devices).finder();
        let listing = finder.try_find();
        self.take_device_listing(listing);
    }

    /// Tests: the USB transports hand every wait (the watch after `H`) to
    /// `f` from now on, also those of a job that runs now. By default they
    /// sleep for real.
    pub fn set_usb_sleep(&self, f: crate::jobs::usb::Sleep) {
        *self
            .usb_sleep
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = f;
    }

    /// Takes a listing of the connected plotters made before (the window
    /// lists on a worker thread, without the session lock) and follows the
    /// reset marks: the plotter of every machine marked "needs a reset" is
    /// watched (also a mark saved before this session started), so the
    /// window can say when it saw that plotter go away and come back
    /// ([`crate::devices::DeviceWatch::seen_away_and_back`]). That never
    /// clears a mark (Jordi, 2026-12-14): a re-plug of the cable looks the
    /// same as a switch off and on, but does not reset a plotter on its own
    /// power. The marks and the tools in [`Session::machines`] follow the
    /// file. A failed listing changes nothing.
    ///
    /// Every call reads `machines.toml`: the runner, and another FlatCraft,
    /// save the marks in the file only, so this session's copy cannot say
    /// whether a mark is there to watch.
    pub fn take_device_listing(
        &mut self,
        listing: Result<Vec<flatcraft_device::link::Found>, flatcraft_device::link::LinkError>,
    ) {
        use crate::devices::lock;
        // The file and the profiles are read before the watch is taken:
        // the watch is held for work in memory only (lock order: session,
        // watch, runner).
        let Ok(saved) = Machines::read(&self.config_dir) else {
            // The marks cannot be read: the listing is still taken.
            lock(&self.devices).take_listing(listing);
            return;
        };
        let marked: Vec<(&crate::machines::Machine, flatcraft_device::PlotterProfile)> = saved
            .list
            .iter()
            .filter(|m| m.needs_reset)
            .filter_map(|m| {
                let profile = self.profiles.plotter(&m.profile_id).ok()?;
                (profile.id == m.profile_id).then_some((m, profile))
            })
            .collect();
        {
            let mut watch = lock(&self.devices);
            if !watch.take_listing(listing) {
                return;
            }
            for m in saved.list.iter().filter(|m| !m.needs_reset) {
                watch.unwatch(&m.id);
            }
            for (m, profile) in &marked {
                if !watch.is_watched(&m.id) {
                    watch.watch_for_reset(m, profile);
                }
            }
        }
        // The window and machines.list read the marks from here: take the
        // ones the runner saved, the Eject marks too, and the tools another
        // FlatCraft changed.
        let marks_differ = saved.list.iter().any(|m| {
            self.machines
                .get(&m.id)
                .is_some_and(|mine| mine.needs_reset != m.needs_reset || mine.eject != m.eject)
        });
        if marks_differ || self.tools_differ(&saved) {
            self.take_machines(saved);
        }
    }

    /// Takes the machines as `machines.toml` has them, when the file changed
    /// since the last look: a job notes the tool it put in there only, and
    /// another FlatCraft its tools and offsets. A step without a tool of
    /// its own uses the blade that was last in, so the plans may change.
    /// The window calls it in every frame. It looks at the time and the size
    /// of the file, and reads it only when they changed (and once more a
    /// moment later: a second change may have the time and size of the
    /// first).
    pub fn follow_tools(&mut self) {
        self.look_at_machines(crate::file_watch::Look::Frame);
    }

    /// [`Session::follow_tools`] before a command, which never works with
    /// old tools: a file that just changed is read every time.
    pub fn follow_machines(&mut self) {
        self.look_at_machines(crate::file_watch::Look::Command);
    }

    fn look_at_machines(&mut self, look: crate::file_watch::Look) {
        let now = self.jobs.tools_put_in();
        let Some(watch) = &mut self.machines_watch else {
            return;
        };
        if let Some(saved) = watch.look(&self.config_dir, look, now) {
            self.take_machines(saved);
        }
    }

    /// Whether the jobs may cut in another way with the machines `new`:
    /// other tools, another preset, or another zero of the plotter.
    fn tools_differ(&self, new: &Machines) -> bool {
        use crate::machines::Machine;
        fn with_tools(all: &Machines) -> impl Iterator<Item = &Machine> + Clone {
            (all.list.iter())
                .filter(|m| m.blade.is_some() || m.pen_in.is_some() || !m.tools.is_empty())
        }
        let same_tools = |a: &Machine, b: &Machine| {
            (&a.id, &a.blade, &a.pen_in, &a.tools) == (&b.id, &b.blade, &b.pen_in, &b.tools)
        };
        let other_plotter = |m: &Machine| {
            let same = |mine: &Machine| (&mine.profile_id, &mine.zero) == (&m.profile_id, &m.zero);
            self.machines.get(&m.id).is_some_and(|mine| !same(mine))
        };
        let (mine, theirs) = (with_tools(&self.machines), with_tools(new));
        mine.clone().count() != theirs.clone().count()
            || mine.zip(theirs).any(|(a, b)| !same_tools(a, b))
            || new.list.iter().any(other_plotter)
    }

    /// Takes over `new`, the machines as the file has them now. The one way
    /// to do so: with other tools the plans are old, and the values of the
    /// open designs were in use with the tools of before.
    pub fn take_machines(&mut self, new: Machines) {
        let differs = self.tools_differ(&new);
        if differs {
            self.note_in_use();
        }
        if let Some(watch) = &mut self.machines_watch {
            watch.session_has(&self.config_dir, &new);
        }
        let earlier = |all: &Machines, m: &crate::machines::Machine| {
            let known = all.get(&m.id).map(|m| m.remembered.earlier.clone());
            known.unwrap_or_default()
        };
        let ticked = (new.list.iter()).any(|m| earlier(&self.machines, m) != m.remembered.earlier);
        self.machines = new;
        if differs {
            self.materials.revision += 1;
        }
        if ticked {
            self.jobs.ticks_changed();
        }
    }

    /// Why `machines.toml` cannot be read right now, if it cannot.
    pub fn machines_problem(&self) -> Option<&crate::machines_problem::MachinesProblem> {
        self.machines_watch.as_ref().and_then(|w| w.problem())
    }

    /// The gate every save of this session passes, so two saves never
    /// write at the same time and one finishes before the next begins
    /// (`commands::project::save_unlocked`). Take it before the session
    /// lock, never while holding it.
    pub fn save_gate(&self) -> Arc<Mutex<()>> {
        Arc::clone(&self.save_gate)
    }

    /// The mat new documents on `plotter_id` start on: [`DEFAULT_MEDIA`]
    /// when the plotter lists it (hidden mats are not listed), else the
    /// plotter's first mat. [`DEFAULT_MEDIA`] when the plotter is unknown
    /// or has no mat.
    pub fn default_media(&self, plotter_id: &str) -> String {
        let Ok(p) = self.profiles.plotter(plotter_id) else {
            return DEFAULT_MEDIA.to_string();
        };
        p.media
            .iter()
            .find(|m| m.id == DEFAULT_MEDIA)
            .or_else(|| p.media.first())
            .map_or_else(|| DEFAULT_MEDIA.to_string(), |m| m.id.clone())
    }

    /// A fresh, empty document with the default job settings.
    pub fn new_doc_state(&self) -> DocState {
        DocState::new(Document::new({
            let mut j = JobSettings::single(
                self.prefs.default_plotter.clone(),
                self.prefs.default_material.clone(),
                self.default_media(&self.prefs.default_plotter),
            );
            j.primary_mut().strategy = self.prefs.default_strategy;
            // The type and the name let another computer fall back to the
            // type when it does not have this material.
            if let Ok(m) =
                crate::commands::profiles::material_label(self, &self.prefs.default_material)
            {
                crate::commands::profiles::put_label(j.primary_mut(), &m);
            }
            j
        }))
    }

    /// What the object clipboard holds, `None` before the first
    /// `object.copy` or `object.cut`.
    pub fn clipboard_info(&self) -> Option<crate::clipboard::ClipboardInfo> {
        self.clipboard
            .as_ref()
            .map(crate::clipboard::Clipboard::info)
    }

    /// Whether an open or a new project may take the place of the active
    /// document: nobody has touched it, nobody writes in it, and the window
    /// has no words for it that are not written.
    pub fn may_be_replaced(&self) -> bool {
        let doc = self.doc();
        let writes = self.handwriter.at_work();
        let writes = writes.is_some_and(|(_, pace)| pace.document() == Some(doc.id()));
        doc.is_pristine() && !writes && !self.unwritten.contains(&doc.id())
    }

    pub fn doc(&self) -> &DocState {
        &self.docs[self.active]
    }

    pub fn doc_mut(&mut self) -> &mut DocState {
        &mut self.docs[self.active]
    }

    /// The cut geometry of the active document for its plotter and
    /// material, from the document's cache when it still fits. The job
    /// build, the preview, the export, the report and the window all read
    /// this one copy.
    pub fn cut_geometry(&self) -> Result<Arc<CutGeometry>, CommandError> {
        let input = crate::job::JobInput::of_the_design(self)?;
        Ok(self.cut_geometry_of(&input))
    }

    /// The key of the cut geometry of `input`, taken from the open
    /// document `st`.
    fn cut_key(&self, st: &DocState, input: &crate::job::JobInput) -> CacheKey {
        self.cut_key_for(st, &input.plotter, &input.material.id)
    }

    /// The key of the cut geometry of the open document `st` with
    /// `plotter` and the material `material_id` (the tolerance and the
    /// minimum width come from the plotter, as `JobInput` takes them).
    fn cut_key_for(
        &self,
        st: &DocState,
        plotter: &flatcraft_device::PlotterProfile,
        material_id: &str,
    ) -> CacheKey {
        CacheKey {
            doc_revision: st.revision(),
            profiles_revision: self.profiles.revision(),
            materials_revision: self.materials.revision,
            plotter_id: plotter.id.clone(),
            material_id: material_id.to_string(),
            tol: plotter.flatten_tolerance_mm,
            min_width_mm: crate::report::min_width_mm(plotter.limit_offset_mm()),
        }
    }

    /// The cached cut geometry of the active document, only while it was
    /// built for the document and the profiles as they are now. It never
    /// builds: the window draws it, and a frame must not wait for a build
    /// (an input with `with_seed` builds it off the UI thread).
    pub fn current_cut_geometry(&self) -> Option<Arc<CutGeometry>> {
        let st = self.doc();
        let (key, geometry) = st.cut_cache_entry()?;
        let job = &st.document.job;
        let plotter = self.profiles.plotter(&job.plotter_id).ok()?;
        let material = self.step_material(job.primary())?;
        let now = self.cut_key_for(st, &plotter, &material.id);
        (key == now).then_some(geometry)
    }

    /// The cut geometry of `input`, an input of the active document, from
    /// and into the document's cache.
    pub(crate) fn cut_geometry_of(&self, input: &crate::job::JobInput) -> Arc<CutGeometry> {
        let st = self.doc();
        // The cache is of the design with its own preset.
        if input.plotter.id != st.document.job.plotter_id {
            return input.cut_geometry();
        }
        let key = self.cut_key(st, input);
        let (tol, min_width) = (key.tol, key.min_width_mm);
        st.cut_geometry(key, &input.objects, |prev| {
            crate::cutgeom::objects_cut_geometry(&input.objects, tol, min_width, prev)
        })
    }

    /// Stores the cut geometry a window built outside the session lock
    /// from `input`, an input of the open document `doc_id` taken at
    /// `doc_revision`. Nothing is stored when the document changed since,
    /// is closed, or the geometry was not built, and never the geometry of
    /// one step as a send cuts it (`JobInput::for_step`): one step of a
    /// document of several steps lacks the other steps' objects, and a pen
    /// step's objects are drawn as they are, not as the document shows
    /// them, and an input flipped for a cut that mirrors or moved to the
    /// origin ([`crate::job::JobInput::placed`]) is the cut's, not the
    /// canvas's.
    /// Returns true if stored.
    pub fn offer_cut_geometry(
        &self,
        doc_id: u64,
        doc_revision: u64,
        input: &crate::job::JobInput,
    ) -> bool {
        let (Ok(index), Some(geometry)) = (self.doc_index(doc_id), input.built_cut_geometry())
        else {
            return false;
        };
        let st = &self.docs[index];
        // A flipped or moved input is the cut's, never the document's, and
        // so is one on the preset of the machine the job goes to.
        if input.plotter.id != st.document.job.plotter_id
            || input.job.steps.len() != st.document.job.steps.len()
            || input.pen()
            || input.cut_mirror.is_some()
            || input.start.is_some()
        {
            return false;
        }
        if st.revision() != doc_revision
            || st
                .cached_cut_geometry()
                .is_some_and(|g| Arc::ptr_eq(&g, &geometry))
        {
            return false;
        }
        st.store_cut_geometry(self.cut_key(st, input), geometry)
    }

    /// The last simulation of the active document (`job.simulate`), only
    /// while it is valid: run on this document at its current revision,
    /// with the profiles at their current revision. Any edit, undo, redo
    /// or profile change makes it stale.
    pub fn last_sim(&self) -> Option<&Arc<SimRun>> {
        let st = self.doc();
        st.stored_sim().filter(|r| {
            r.key.doc_id == st.id()
                && r.key.doc_revision == st.revision()
                && r.key.profiles_revision == self.profiles.revision()
                && r.key.materials_revision == self.materials_revision()
                && r.key.roll_gap == self.prefs.roll_start_gap().to_bits()
                && r.key.goes == self.goes_to(st.id())
        })
    }

    /// Index of the open document with this stable id.
    pub fn doc_index(&self, doc_id: u64) -> Result<usize, CommandError> {
        self.docs
            .iter()
            .position(|d| d.id() == doc_id)
            .ok_or_else(|| CommandError::NotFound("That document is no longer open.".into()))
    }

    /// Re-read `preferences.toml` before commands when its modification time
    /// or size changed, checked at most once per [`PREFS_CHECK_INTERVAL`], so
    /// a change made by another FlatCraft process (a window or a headless
    /// `flatcraft mcp`) reaches this one. A window also calls
    /// [`Session::refresh_prefs`] every frame.
    pub fn watch_prefs_file(&mut self) {
        self.prefs_watch = Some(PrefsWatch {
            last_check: None,
            stamp: Preferences::stamp(&self.config_dir),
            warned: None,
        });
    }

    /// Keeps a warning about the preferences file for the window to show
    /// (`main` hands over the one from loading at start). A newer warning
    /// replaces an older one nobody showed yet.
    pub fn note_prefs_warning(&mut self, text: String) {
        self.prefs_warning = Some(text);
    }

    /// The warning about a broken or unreadable preferences file that was
    /// not shown yet, if any. The window shows it as a toast. What was found
    /// about a cut of a FlatCraft that crashed comes first.
    pub fn take_prefs_warning(&mut self) -> Option<String> {
        self.begun_warning
            .take()
            .or_else(|| self.jobs.take_begun_told())
            .or_else(|| self.prefs_warning.take())
    }

    /// [`refresh_prefs`](Self::refresh_prefs) without waiting for the next
    /// look: before and while something is written by hand, another window
    /// may have removed the hand.
    pub fn refresh_prefs_now(&mut self) -> bool {
        if let Some(w) = &mut self.prefs_watch {
            w.last_check = None;
        }
        self.refresh_prefs(Instant::now())
    }

    /// Reloads the preferences when the file changed since the last look,
    /// at most once per [`PREFS_CHECK_INTERVAL`] at `now`. A file that cannot
    /// be read or parsed keeps the preferences as they are, except that
    /// agent jobs turn off (fail closed) until the file is fixed; it is
    /// read again at the next check, so a passing error heals by itself,
    /// and reported once per change of the file (stderr and
    /// [`Session::take_prefs_warning`]). Returns true if it reloaded them.
    /// Never writes the file.
    pub fn refresh_prefs(&mut self, now: Instant) -> bool {
        let Some(w) = &mut self.prefs_watch else {
            return false;
        };
        if w.last_check
            .is_some_and(|t| now.saturating_duration_since(t) < PREFS_CHECK_INTERVAL)
        {
            return false;
        }
        w.last_check = Some(now);
        if self.handwriter.may_be_back() {
            self.follow_hand();
        }
        let Some(w) = &mut self.prefs_watch else {
            return false;
        };
        let stamp = Preferences::stamp(&self.config_dir);
        // After a failed read the file is read again even when it looks
        // like the last good one: an exact restore (`cp -p`) has the same
        // time and size.
        if stamp == w.stamp && w.warned.is_none() {
            return false;
        }
        // The stamp is taken before the read: a change in between only
        // means one more read at the next check, never a missed one.
        match Preferences::read(&self.config_dir) {
            Ok(prefs) => {
                w.stamp = stamp;
                w.warned = None;
                let old = std::mem::replace(&mut self.prefs, prefs);
                self.note_distance(&old);
                // Switched off there too: nothing is left to store.
                self.agents_off &= self.prefs.allow_agent_cuts;
                keep_unstored(&mut self.prefs, self.agents_off, &self.hand_not_stored);
                self.prefs_not_stored = false;
                self.note_gone_hands(&old);
                self.follow_hand();
                true
            }
            Err(e) => {
                // The old stamp stays, so the next check reads again.
                self.prefs.allow_agent_cuts = false;
                if w.warned != Some(stamp) {
                    w.warned = Some(stamp);
                    self.prefs_warning = Some(crate::prefs::warning(
                        &e,
                        "Keeping the preferences read before, with agent jobs off until the file is fixed.",
                    ));
                }
                false
            }
        }
    }

    /// Gives the session who writes by hand, with the hands of the
    /// preferences.
    pub fn set_handwriter(&mut self, handwriter: crate::handwriting::Handwriter) {
        self.handwriter = Arc::new(handwriter);
        self.follow_hand();
    }

    /// Lines are written with the hands of the preferences from here on. A
    /// lost model that was picked again counts, too.
    pub fn follow_hand(&self) {
        let list = &self.prefs.handwriting;
        match self.prefs_not_stored {
            true => (self.handwriter).follow_not_stored(&self.config_dir, list),
            false => self.handwriter.follow(&self.config_dir, list),
        }
    }

    /// After a change of the preferences, which were `old` before.
    fn note_gone_hands(&mut self, old: &Preferences) {
        let copied = self.clipboard.as_ref().map(|c| c.from_doc_id);
        let docs = self.docs.iter().map(DocState::id).chain(copied);
        let (old, now) = (&old.handwriting, &self.prefs.handwriting);
        crate::handwriting::hands::note_gone(&mut self.hands_gone, old, now, docs);
    }

    /// The names the hands in the document `doc` have now. Whatever writes
    /// or tells what is in a document puts them in first.
    pub(crate) fn names(&self, doc: u64) -> crate::handwriting::hands::Names {
        crate::handwriting::hands::Names::new(
            self.handwriter.built_in_name(),
            &self.prefs.handwriting,
            &self.hands_gone,
            doc,
        )
    }

    /// Changes the preferences and stores them: re-reads the file, applies
    /// `change` to the fresh copy and writes it (see
    /// [`Preferences::update`]), so a change another FlatCraft process
    /// stored meanwhile is kept. The session keeps the new preferences even
    /// when writing failed. For the GUI; no registry command calls this.
    pub fn update_prefs(&mut self, change: impl FnOnce(&mut Preferences)) -> std::io::Result<()> {
        let (fresh, written) = self.write_prefs(change);
        self.follow_prefs(fresh, written)
    }

    /// Stores the preferences with `change`, and with what could not be
    /// stored before: that agents lost their permission, and the hand used
    /// last.
    fn write_prefs(
        &self,
        change: impl FnOnce(&mut Preferences),
    ) -> (Preferences, std::io::Result<Option<String>>) {
        Preferences::update(&self.config_dir, &self.prefs, |p| {
            keep_unstored(p, self.agents_off, &self.hand_not_stored);
            change(p);
        })
    }

    /// Whether agents may start no jobs here although the file with the
    /// preferences says they may: that could not be stored.
    pub fn agents_off_not_stored(&self) -> bool {
        self.agents_off
    }

    /// [`Session::update_prefs`] for a window that keeps the change and can
    /// try again: when writing fails, the session keeps what it had. Only a
    /// permission the person took from the agents is gone at once.
    pub fn store_prefs(&mut self, change: impl FnOnce(&mut Preferences)) -> std::io::Result<()> {
        let (fresh, written) = self.write_prefs(change);
        if written.is_err() {
            self.agents_off |= self.prefs.allow_agent_cuts && !fresh.allow_agent_cuts;
            self.prefs.allow_agent_cuts &= fresh.allow_agent_cuts;
        }
        let warning = written?;
        self.follow_prefs(fresh, Ok(warning))
    }

    /// Earlier cuts may keep another distance than with `old`.
    fn note_distance(&self, old: &Preferences) {
        if old.object_distance() != self.prefs.object_distance() {
            self.jobs.ticks_changed();
        }
    }

    fn follow_prefs(
        &mut self,
        fresh: Preferences,
        written: std::io::Result<Option<String>>,
    ) -> std::io::Result<()> {
        let old = std::mem::replace(&mut self.prefs, fresh);
        self.note_distance(&old);
        self.note_gone_hands(&old);
        self.prefs_not_stored = written.is_err();
        self.agents_off &= written.is_err();
        self.hand_not_stored.take_if(|_| written.is_ok());
        self.follow_hand();
        if let Some(w) = &mut self.prefs_watch {
            // Our own write is no news.
            w.stamp = Preferences::stamp(&self.config_dir);
        }
        // A broken file was kept as a copy: the window says so.
        written.map(|warning| {
            if let Some(w) = warning {
                self.note_prefs_warning(w);
            }
        })
    }

    /// The cut log in the config dir. Read again after this session adds
    /// to it and when the file's length or modification time changed (a
    /// send from another FlatCraft), so the window can ask every frame.
    pub fn cut_log(&self) -> Arc<crate::cutlog::CutLog> {
        self.cut_log_keyed().1
    }

    /// [`Session::cut_log`] with the key it was read at.
    pub(crate) fn cut_log_keyed(&self) -> (CutLogKey, Arc<crate::cutlog::CutLog>) {
        let meta = std::fs::metadata(crate::cutlog::path(&self.config_dir)).ok();
        let key: CutLogKey = (
            self.cut_log_rev,
            meta.as_ref().map(std::fs::Metadata::len),
            meta.and_then(|m| m.modified().ok()),
        );
        let mut cache = self
            .cut_log_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // The presets say which model a result without one is of.
        let read_at = (key, self.profiles.revision());
        if let Some((k, log)) = cache.as_ref()
            && *k == read_at
        {
            return (key, log.clone());
        }
        let mut log = crate::cutlog::read(&self.config_dir);
        log.name_models(|e| self.model_of_result(e));
        let log = Arc::new(log);
        *cache = Some((read_at, log.clone()));
        (key, log)
    }

    /// Notes that this session wrote result lines to the cut log: the next
    /// read sees them, and the materials revision goes up, so "Your
    /// setting", the fit and the job's plan follow.
    pub(crate) fn note_result_lines(&mut self) {
        self.cut_log_rev += 1;
        self.materials.revision += 1;
    }

    /// Removes the cut log entries `ids` from the journal: one line each,
    /// in one write. Their results leave what the log gives with them, and
    /// a restore ([`Session::restore_cut_entries`]) brings both back. What
    /// was kept to run the jobs again and their outlines are deleted once
    /// the lines are written, and no restore brings that back. Only the person does
    /// this, in the window: no registry command reaches it.
    pub fn remove_cut_entries(&mut self, ids: &[String]) -> std::io::Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let written = crate::cutlog::append_entries_removed(&self.config_dir, ids);
        if written.is_ok() {
            crate::jobs::stored::remove(&self.config_dir, ids);
            crate::outlines::remove(&self.config_dir, ids);
        }
        // Also after a failed write: a part of it may be on disk.
        self.note_result_lines();
        written
    }

    /// Puts the removed cut log entries `ids` back, with their results.
    /// Only the person does this, in the window: no registry command
    /// reaches it.
    pub fn restore_cut_entries(&mut self, ids: &[String]) -> std::io::Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let written = crate::cutlog::append_entries_restored(&self.config_dir, ids);
        self.note_result_lines();
        written
    }

    /// The log's copy of `entry` when the log has it, else `entry` (an
    /// archived one the caller loaded with [`crate::cutlog::read_all`]).
    /// Refused when the entry is removed from the journal. The journal is
    /// never read here: this runs under the session lock.
    fn journal_copy<'a>(
        log: &'a crate::cutlog::CutLog,
        entry: &'a crate::cutlog::CutEntry,
    ) -> Result<&'a crate::cutlog::CutEntry, String> {
        if log.removed.contains(&entry.id) {
            return Err(REMOVED_FROM_JOURNAL.into());
        }
        Ok(log.get(&entry.id).unwrap_or(entry))
    }

    /// Keeps the entry as a recipe named `name`, or renames it. Line
    /// breaks in the name become spaces. The window only: no registry
    /// command reaches it.
    pub fn pin_recipe(
        &mut self,
        entry: &crate::cutlog::CutEntry,
        name: &str,
    ) -> Result<(), String> {
        let log = self.cut_log();
        let current = Self::journal_copy(&log, entry)?;
        let name = recipe_name(name)?;
        // Already pinned under that name: no line. Only the log's copy
        // tells: an archived copy may be older than a recipe line the log
        // holds for it.
        if log.get(&entry.id).is_some() && current.recipe.as_deref() == Some(name.as_str()) {
            return Ok(());
        }
        let written = crate::cutlog::append_recipe(&self.config_dir, &entry.id, &name);
        // Also after a failed write: a part of it may be on disk.
        self.note_result_lines();
        written.map_err(cut_log_write_error)
    }

    /// Takes the pin off. The window only: no registry command reaches
    /// it.
    pub fn unpin_recipe(&mut self, entry: &crate::cutlog::CutEntry) -> Result<(), String> {
        let log = self.cut_log();
        let current = Self::journal_copy(&log, entry)?;
        // No pin to take off: no line. Only the log's copy tells, as in
        // `pin_recipe`.
        if log.get(&entry.id).is_some() && current.recipe.is_none() {
            return Ok(());
        }
        let written = crate::cutlog::append_recipe_removed(&self.config_dir, &entry.id);
        self.note_result_lines();
        written.map_err(cut_log_write_error)
    }

    /// Adds the note `text` (trimmed) by `by` to `target` and gives it
    /// back. `by` is the caller's: the window passes [`NoteBy::You`],
    /// `journal.note` the one of its [`Origin`]. A `Job` target whose job
    /// ended since it was looked up goes to its entry when the job logged
    /// one.
    ///
    /// [`NoteBy::You`]: crate::cutlog::NoteBy::You
    pub fn add_journal_note(
        &mut self,
        target: NoteTarget<'_>,
        text: &str,
        by: crate::cutlog::NoteBy,
    ) -> Result<crate::cutlog::JournalNote, String> {
        let text = note_text(text)?;
        let (id, count) = match target {
            NoteTarget::Entry(entry) => {
                let log = self.cut_log();
                let e = Self::journal_copy(&log, entry)?;
                // An archived entry: the caller's copy may be older than
                // the notes the log holds for it. Its archive-only notes
                // plus the log's notes now, so two writers holding the
                // same copy cannot pass the limit together.
                let count = if log.get(&e.id).is_some() {
                    e.notes.len()
                } else {
                    let loose = log.loose_notes.get(&e.id).map_or(&[][..], Vec::as_slice);
                    let archived = e
                        .notes
                        .iter()
                        .filter(|n| !loose.iter().any(|l| l.note == n.note))
                        .count();
                    archived + loose.len()
                };
                (e.id.clone(), count)
            }
            NoteTarget::Job { job, entry_id } => {
                // The job first, the log after it: the runner writes the
                // job's entry before it marks the job ended, so a job seen
                // ended here has its entry in the log read below. Read the
                // other way round, a job that ends in between would be
                // refused.
                let live = self
                    .jobs
                    .get(job)
                    .is_some_and(|v| v.entry_id == entry_id && started(&v.state));
                let log = self.cut_log();
                if log.removed.contains(&entry_id) {
                    return Err(REMOVED_FROM_JOURNAL.into());
                }
                let count = match log.get(&entry_id) {
                    Some(e) => e.notes.len(),
                    None => {
                        if !live {
                            return Err(NOT_IN_JOURNAL.into());
                        }
                        log.loose_notes.get(&entry_id).map_or(0, Vec::len)
                    }
                };
                (entry_id, count)
            }
        };
        if count >= MAX_NOTES_PER_JOB {
            return Err(TOO_MANY_NOTES.into());
        }
        let note = crate::cutlog::JournalNote {
            note: crate::cutlog::new_id(),
            at: crate::cutlog::now(),
            by,
            text: text.to_string(),
        };
        let written = crate::cutlog::append_note(&self.config_dir, &id, &note);
        self.note_result_lines();
        written.map_err(cut_log_write_error)?;
        Ok(note)
    }

    /// True when the note `note` of `entry` is not there any more: the
    /// job is still in the journal, and its current copy (the log's, else
    /// `entry`) has no such note. A second quick Remove of the window asks
    /// this first, under the same lock, and then says nothing.
    pub fn note_gone(&self, entry: &crate::cutlog::CutEntry, note: &str) -> bool {
        let log = self.cut_log();
        Self::journal_copy(&log, entry).is_ok_and(|e| !e.notes.iter().any(|n| n.note == note))
    }

    /// Removes the note `note` of `entry`, an agent's too. The window
    /// only: no registry command reaches it.
    pub fn remove_journal_note(
        &mut self,
        entry: &crate::cutlog::CutEntry,
        note: &str,
    ) -> Result<(), String> {
        let log = self.cut_log();
        let e = Self::journal_copy(&log, entry)?;
        if !e.notes.iter().any(|n| n.note == note) {
            return Err(NOTE_GONE.into());
        }
        let written = crate::cutlog::append_note_removed(&self.config_dir, &entry.id, note);
        self.note_result_lines();
        written.map_err(cut_log_write_error)
    }

    /// Where a note without an entry id goes: the newest job of this
    /// session that is Running, Paused, or Waiting with
    /// `CheckReason::NextStep | Resume` (target `Job`), or that ended with
    /// a cut log entry (target that entry). Preparing, Queued, first-start
    /// checks and Cancelled jobs are skipped, and so is an ended job whose
    /// entry is not in [`Session::cut_log`] (removed). While no job is
    /// Running, Paused or Waiting so, the entry of `cut_log()` with the
    /// latest `date`: the job that ended last, or a job saved as a file after
    /// it, the same before and after a restart. `None` only when the log has
    /// no entry either.
    pub fn note_target(&self) -> Option<OwnedNoteTarget> {
        // The jobs first, the log after them: the runner writes a job's
        // entry before it marks the job ended, so every job seen ended
        // here has its entry in the log read below. Read the other way
        // round, a job that ends in between would be skipped and the note
        // would go to an older job.
        let jobs = self.jobs.jobs();
        let log = self.cut_log();
        let one_runs = jobs.iter().any(|v| started(&v.state));
        for v in jobs.into_iter().rev().filter(|_| one_runs) {
            if started(&v.state) {
                return Some(OwnedNoteTarget::Job {
                    job: v.id,
                    entry_id: v.entry_id,
                });
            }
            if let Some(e) = v.cut_log_entry.as_deref().and_then(|id| log.get(id)) {
                return Some(OwnedNoteTarget::Entry(Box::new(e.clone())));
            }
        }
        log.entries
            .iter()
            .max_by_key(|e| e.date.parse::<jiff::Timestamp>().ok())
            .map(|e| OwnedNoteTarget::Entry(Box::new(e.clone())))
    }

    /// `journal.note`'s lookup of an `entry_id` without any archive read
    /// (it runs under the session lock): `cut_log()`, then the started (as
    /// in [`Session::note_target`]) jobs of this session by `entry_id`.
    /// `Ok(None)` when neither has it: the caller then looks in the
    /// archives off the lock. Refused for an id in `cut_log().removed`.
    pub fn note_entry(&self, entry_id: &str) -> Result<Option<OwnedNoteTarget>, String> {
        // The jobs first, the log after them, as in `note_target`: a job
        // that ends in between is then found in the log.
        let jobs = self.jobs.jobs();
        let log = self.cut_log();
        if log.removed.contains(entry_id) {
            return Err(REMOVED_FROM_JOURNAL.into());
        }
        if let Some(e) = log.get(entry_id) {
            return Ok(Some(OwnedNoteTarget::Entry(Box::new(e.clone()))));
        }
        Ok(jobs
            .into_iter()
            .rev()
            .find(|v| v.entry_id == entry_id && started(&v.state))
            .map(|v| OwnedNoteTarget::Job {
                job: v.id,
                entry_id: v.entry_id,
            }))
    }

    /// The newest send to the simulator this session finished: a window
    /// watches it to play a send it did not start itself (an agent's).
    pub fn last_simulator_send(&self) -> Option<SimulatorSendNote> {
        self.simulator_sends.back().copied()
    }

    /// The sends to the simulator after the one counted `count`, oldest
    /// first (the newest [`SIMULATOR_SENDS_KEPT`] are kept), so a window
    /// that looks once a frame misses none.
    pub fn simulator_sends_since(&self, count: u64) -> Vec<SimulatorSendNote> {
        self.simulator_sends
            .iter()
            .filter(|n| n.count > count)
            .copied()
            .collect()
    }

    /// Notes a finished send of the document `doc_id` to the simulator.
    pub(crate) fn note_simulator_send(&mut self, doc_id: u64, origin: Origin) {
        let count = self.last_simulator_send().map_or(0, |n| n.count) + 1;
        if self.simulator_sends.len() >= SIMULATOR_SENDS_KEPT {
            self.simulator_sends.pop_front();
        }
        self.simulator_sends.push_back(SimulatorSendNote {
            count,
            doc_id,
            origin,
        });
    }

    /// Notes that an agent is active now, by [`Session::clock`].
    pub fn mark_agent_activity(&mut self) {
        self.last_agent_activity = Some((self.clock.0)());
    }

    /// Runs a registry command. Commands that change the document record an
    /// undo step and mark it dirty. A failed command leaves the document as it
    /// was and records nothing.
    pub fn execute(
        &mut self,
        id: &str,
        params: serde_json::Value,
        origin: Origin,
    ) -> Result<serde_json::Value, CommandError> {
        if origin == Origin::Agent {
            self.mark_agent_activity();
        }
        self.refresh_prefs(Instant::now());
        let command =
            registry::get(id).ok_or_else(|| CommandError::UnknownCommand(id.to_string()))?;
        let result = self.run_command(command, params, origin);
        self.drop_stale_sims();
        result
    }

    /// Drops every stale simulation run (see [`DocState::drop_stale_sim`]),
    /// also those a profile or material data change made stale.
    pub fn drop_stale_sims(&mut self) {
        let (profiles, materials) = (self.profiles.revision(), self.materials_revision());
        let gap = self.prefs.roll_start_gap().to_bits();
        for i in 0..self.docs.len() {
            if self.docs[i].stored_sim().is_some() {
                let goes = self.goes_to(self.docs[i].id());
                self.docs[i].drop_stale_sim(Some((profiles, materials, gap, goes)));
            }
        }
    }

    /// Runs a registry command in the open document `doc_id`, active or
    /// not, and leaves the active document as it was. For a value typed
    /// into the window for one document and applied after another became
    /// active. Only for commands that change one document's objects
    /// (`object.move`, `object.scale`), never ones that open, close or
    /// switch documents.
    pub fn execute_in(
        &mut self,
        doc_id: u64,
        id: &str,
        params: serde_json::Value,
        origin: Origin,
    ) -> Result<serde_json::Value, CommandError> {
        let index = self.doc_index(doc_id)?;
        let active = std::mem::replace(&mut self.active, index);
        let result = self.execute(id, params, origin);
        self.active = active.min(self.docs.len().saturating_sub(1));
        result
    }

    /// Arranges the Auto-arrange groups of every open document again after
    /// a preset edit in Settings, which is no command: the knife of a
    /// plotter may have changed, so every group's member boxes may have.
    /// The same for an edit of a material: what is cut from the back may be
    /// mirrored now, and the groups by shape look at that.
    /// Does nothing while both are as the last call saw them. A
    /// document that changes gets one undo step and is marked as changed.
    /// Returns true when anything changed. Only the window calls it, once
    /// per frame; undo, redo, open and new never do, so they never record
    /// a step or clear redo.
    pub fn refresh_arrangements(&mut self) -> bool {
        let revision = self.profiles.revision();
        let knife_changed = revision != self.arranged_profiles;
        let (seen, default) = &self.arranged_materials;
        let materials_changed =
            *seen != self.materials.revision || *default != self.prefs.default_material;
        if !(knife_changed || materials_changed) {
            return false;
        }
        self.settle_moves();
        self.arranged_profiles = revision;
        self.arranged_materials = (self.materials.revision, self.prefs.default_material.clone());
        let mut changed = false;
        for index in 0..self.docs.len() {
            let asks = |a: &AutoArrange| knife_changed || a.by_shape();
            let mut groups = self.docs[index].document.groups.iter();
            if !groups.any(|g| g.auto_arrange.as_ref().is_some_and(asks)) {
                continue;
            }
            let before = self.arrange_again(index, |document, before, knife, earlier, with| {
                with.job_changed = true;
                crate::auto_group::pass::run(document, before, knife, knife_changed, earlier, with);
            });
            let Some(before) = before else {
                continue;
            };
            let state = &mut self.docs[index];
            state.undo.record(before);
            state.touch();
            state.dirty = true;
            changed = true;
        }
        changed
    }

    /// Whether a group by shape in an open document waits for the end of a run
    /// of moves ([`Session::settle_moves`]).
    pub fn is_moving(&self) -> bool {
        self.docs.iter().any(DocState::waits)
    }

    /// Arranges the groups by shape that waited while something was moved beside
    /// them step by step ([`run_of_moves`]): it is packed once, at the end, and
    /// belongs to the undo step of the moves. The window calls it when the keys
    /// are quiet, and every other command before it runs, so nobody ever reads
    /// a design with groups that still wait. Returns true when anything changed.
    pub fn settle_moves(&mut self) -> bool {
        let mut changed = false;
        for index in 0..self.docs.len() {
            let Some(waiting) = self.docs[index].waiting.take() else {
                continue;
            };
            let before = self.arrange_again(index, |document, _, knife, earlier, with| {
                let groups = waiting.groups;
                crate::auto_group::pass::arrange_these(document, groups, knife, earlier, with);
            });
            if before.is_some() {
                let state = &mut self.docs[index];
                state.touch();
                state.end_burst();
                changed = true;
            }
        }
        changed
    }

    /// Runs `pass` over the Auto-arrange groups of the document at `index`
    /// outside of a command, and then what follows the objects it moved. Gives
    /// the document as it was, `None` when nothing changed. A panic leaves it as
    /// it was.
    fn arrange_again(
        &mut self,
        index: usize,
        pass: impl FnOnce(&mut Document, &Document, Knife, &Around, &mut Shaping),
    ) -> Option<Document> {
        self.shape_spent = Default::default();
        let document = &self.docs[index].document;
        let knife = crate::commands::knife_for(&self.profiles, &document.job.plotter_id);
        let earlier = Around::of(self, &self.docs[index]);
        let mut shaping = Shaping::of(self, document);
        let state = &mut self.docs[index];
        let before = state.document.clone();
        let whole = crate::auto_group::copies::whole_selected(&before, &state.selection);
        let seed = state.cached_cut_geometry();
        let document = &mut state.document;
        let passes = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            pass(document, &before, knife, &earlier, &mut shaping);
            crate::projection::follow_chain(document, Some(&before), None);
            crate::bridge::follow::follow(document, &before, knife, seed);
        }));
        if passes.is_err() {
            state.restore_document(before);
            state.prune_selection();
            return None;
        }
        if same_document(&before, &state.document) {
            return None;
        }
        crate::auto_group::copies::select_whole(&state.document, &whole, &mut state.selection);
        state.prune_selection();
        Some(before)
    }

    /// What arranging groups by shape took in this session, for tests.
    #[doc(hidden)]
    pub fn shape_work(&self) -> crate::by_shape::Took {
        self.outlines.took()
    }

    /// What was measured to check a design against the earlier cuts, for tests.
    /// Only with the `build-counters` feature, like [`Self::forget_outlines`].
    #[cfg(feature = "build-counters")]
    #[doc(hidden)]
    pub fn earlier_work(&self) -> crate::by_shape::Looked {
        self.outlines.looked()
    }

    /// Forgets every outline and what was found with it, for tests.
    #[cfg(feature = "build-counters")]
    #[doc(hidden)]
    pub fn forget_outlines(&mut self) {
        self.outlines = Default::default();
    }

    /// Called by a mutating command whose run changed nothing the user would
    /// undo (`object.reload` when no file changed). A command that leaves the
    /// document exactly as it was needs no call: `run_command` notices that
    /// itself and records nothing. Small bookkeeping it
    /// did, like a refreshed modification time, stays in the document, but
    /// no undo step is recorded and the document is not marked as changed.
    /// Only link fields may differ from the state before the command; debug
    /// builds check that (`same_except_links`).
    pub(crate) fn mark_no_user_change(&mut self) {
        self.no_user_change = true;
    }

    /// Called by a move with a `coalesce_key`: if the newest undo step is a
    /// burst of moves with this key and these ids, and nothing changed the
    /// document since, this move joins that step instead of recording its
    /// own. A burst that ends where it started leaves no step at all.
    pub(crate) fn coalesce_with(&mut self, key: String, ids: Vec<ObjectId>) {
        self.coalesce = Some((key, ids));
    }

    fn run_command(
        &mut self,
        command: &dyn registry::Command,
        params: serde_json::Value,
        origin: Origin,
    ) -> Result<serde_json::Value, CommandError> {
        // The ranges of the schema hold for every caller.
        if let Some(schema) = crate::commands::meta::schema_of(command.id())
            && let Some(why) = crate::commands::meta::out_of_range(&schema, &params)
        {
            return Err(CommandError::InvalidParams(why));
        }
        self.follow_machines();
        // Only the next step of the same run of moves leaves a group waiting.
        let run = run_of_moves(command.id(), &params, origin);
        let goes_on = |w: &Waiting| run.as_ref() == Some(&w.run);
        if !self.doc().waiting.as_ref().is_some_and(goes_on) {
            self.settle_moves();
        }
        if command.mutates_document() || command.changes_session() {
            self.note_in_use();
        }
        if !command.mutates_document() {
            let open: Vec<u64> = self.docs.iter().map(DocState::id).collect();
            let snapshot = command.changes_session().then(|| self.snapshot());
            let result = run_caught(command, self, params, origin);
            let done = match (result, snapshot) {
                // Linked copies in every open document still agree.
                (Ok(Ok(_)), Some(snapshot)) if !self.links_agree() => {
                    self.roll_back(snapshot);
                    Err(CommandError::Failed(LINKS_DRIFTED.into()))
                }
                (Ok(result), _) => result,
                // A panic: put the open documents back as they were.
                (Err(()), snapshot) => {
                    if let Some(snapshot) = snapshot {
                        self.roll_back(snapshot);
                    }
                    Err(internal_error(command.id()))
                }
            };
            // Only now, for the snapshot held on to the shapes of a project
            // that was closed.
            if open.iter().any(|id| self.doc_index(*id).is_err()) {
                let left = self.docs.iter().map(|d| &d.document);
                self.outlines.forget_closed(left);
            }
            return done;
        }
        // A command that fails or is rolled back leaves the clipboard as
        // it was (and the settings of the next text): `object.cut` fills it before the checks after it.
        // Cheap: the shapes and sources are shared `Arc`s.
        let clipboard = self.clipboard.clone();
        // The next text's settings, too: a refused text leaves them. The
        // same for handwriting.
        let last_text = self.last_text.clone();
        let last_handwriting = self.last_handwriting;
        let result = self.run_mutating(command, params, origin, run);
        if result.is_err() {
            self.clipboard = clipboard;
            self.last_text = last_text;
            self.last_handwriting = last_handwriting;
        }
        result
    }

    /// [`Session::run_command`] of a command that changes the active
    /// document: it is put back when the command fails, panics or breaks
    /// a check after it. While a `run` of moves goes on, the groups by shape
    /// wait ([`Session::settle_moves`]).
    fn run_mutating(
        &mut self,
        command: &dyn registry::Command,
        params: serde_json::Value,
        origin: Origin,
        run: Option<String>,
    ) -> Result<serde_json::Value, CommandError> {
        let index = self.active;
        let doc_id = self.docs[index].id();
        let before = self.docs[index].document.clone();
        let knife_before = crate::commands::knife_for(&self.profiles, &before.job.plotter_id);
        // The other documents, to put back should the command break their
        // linked copies. Cheap: shapes and sources are shared `Arc`s.
        let others: Vec<(u64, Document)> = self
            .docs
            .iter()
            .filter(|d| d.id() != doc_id)
            .map(|d| (d.id(), d.document.clone()))
            .collect();
        let sheets = crate::auto_group::shapes::CutSheets::of(self, &self.docs[index]);
        self.no_user_change = false;
        self.coalesce = None;
        self.shape_spent = Default::default();
        let mut waiting: Vec<ObjectId> = Vec::new();
        let mut plan_later = false;
        // The Auto-copy groups selected whole: their new copies join the
        // selection after the passes.
        let whole = crate::auto_group::copies::whole_selected(&before, &self.docs[index].selection);
        // The selection, to put back should a guard refuse.
        let selection = self.docs[index].selection.clone();
        let caught = run_caught(command, self, params, origin);
        let no_user_change = std::mem::take(&mut self.no_user_change);
        let coalesce = self.coalesce.take();
        let Ok(mut result) = caught else {
            // A panic: the command may have stopped half way. Put the
            // document back, if it is still open.
            if let Some(state) = self.docs.iter_mut().find(|d| d.id() == doc_id) {
                state.restore_document(before);
                state.prune_selection();
            }
            return Err(internal_error(command.id()));
        };
        // An Auto-copy group makes its copies itself and holds only copies
        // of its own object: one check of what the command did, before the
        // passes, instead of a rule in every command.
        if result.is_ok()
            && let Err(why) =
                crate::auto_group::copies::guard(&before, &self.docs[index].document, knife_before)
        {
            let state = &mut self.docs[index];
            state.restore_document(before);
            state.selection = selection;
            state.prune_selection();
            return Err(CommandError::Refused(why.into()));
        }
        // Every object stays in one step of the job, with its group and
        // its outlines: one check of what the command did, as above.
        if result.is_ok()
            && let Err(why) = crate::steps::guard(&before, &self.docs[index].document)
        {
            let state = &mut self.docs[index];
            state.restore_document(before);
            state.selection = selection;
            state.prune_selection();
            return Err(CommandError::Refused(why));
        }
        // A step that asks a hand action of the person has a pause before
        // it: a change that adds one (to the step, or to the step before
        // it) turns the pause back on, in the same undo step.
        if result.is_ok() && !no_user_change {
            crate::steps::restore_pauses(self, index);
        }
        // The mirror answer was given for the steps cut from the back as
        // they were: a change to which steps they are forgets it, in the
        // same undo step, so the question comes again when it matters.
        if result.is_ok() {
            crate::mirror::forget_on_change(
                &before,
                &mut self.docs[index].document,
                &self.materials.data,
                &self.prefs.default_material,
            );
        }
        if result.is_ok() {
            // Objects with shape edits get their edited geometry, before
            // linked outlines follow their sources, so an outline follows
            // an edit in the same undo step. An edit that is not found on
            // a new base is reset, and the reply says so. Linked outlines
            // follow; one whose last source is gone is a plain shape now,
            // and the reply says so too. A panic here is a panic of the
            // command: the document goes back to how it was.
            //
            // Auto-arrange groups whose input changed arrange again
            // (`auto_group::pass`), on a sound group tree and with the
            // outlines where their sources are now; the outlines then
            // follow the moves of the pass too.
            let knife = crate::commands::knife_for(
                &self.profiles,
                &self.docs[index].document.job.plotter_id,
            );
            // Bridges find their hosts again on the waste of this cut
            // while only bridges changed.
            let seed = self.docs[index].cached_cut_geometry();
            // A text projection with its own Draw as is set again in its
            // font when its original's words change.
            let fonts = self.fonts();
            // What earlier jobs cut, for the Auto-arrange groups.
            let earlier = match crate::auto_group::pass::has_auto(&self.docs[index].document) {
                true => Around::of(self, &self.docs[index]),
                false => Default::default(),
            };
            let state = &self.docs[index];
            let was = (&before, &sheets);
            let mut shaping = Shaping::after(self, was, state, &earlier, state.plan_later);
            plan_later = shaping.later;
            shaping.wait = run.is_some();
            let document = &mut self.docs[index].document;
            let passes = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut resets = crate::shapes::rebuild_all(document);
                // Projections take their originals' shapes (edited just
                // above) and places, before linked outlines follow their
                // sources: an outline of a projection follows in the same
                // undo step. Once more after the outlines, so a projection
                // of an outline follows it too.
                let mut projected =
                    crate::projection::follow_with(document, Some(&before), Some(&fonts));
                // Documents without Auto-arrange groups skip the pass and
                // its extra steps.
                let auto = crate::auto_group::pass::has_auto(&before)
                    || crate::auto_group::pass::has_auto(document);
                if auto {
                    document.normalize_groups();
                }
                let followed = crate::offset::follow::follow(document);
                #[cfg(test)]
                if tests::PANIC_IN_FOLLOW.with(std::cell::Cell::get) {
                    panic!("test: the follow pass panics after it ran");
                }
                let mut detached = followed.detached;
                // A projection that moved with an outline it follows may
                // carry outlines of its own: both passes run in turn
                // until the chain has caught up, in this undo step.
                let chain = |document: &mut Document,
                             projected: &mut crate::projection::Projected,
                             detached: &mut Vec<ObjectId>| {
                    let (more, gone) =
                        crate::projection::follow_chain(document, Some(&before), Some(&fonts));
                    projected.merge(more);
                    for id in gone {
                        if !detached.contains(&id) {
                            detached.push(id);
                        }
                    }
                };
                let again = crate::projection::follow_with(document, Some(&before), Some(&fonts));
                let changed = again.changed;
                projected.merge(again);
                if changed {
                    chain(document, &mut projected, &mut detached);
                }
                if auto {
                    let knife_changed = knife != knife_before;
                    let groups = crate::auto_group::pass::run(
                        document,
                        &before,
                        knife,
                        knife_changed,
                        &earlier,
                        &shaping,
                    );
                    if shaping.wait {
                        waiting = groups;
                    }
                    chain(document, &mut projected, &mut detached);
                }
                // Linked copies this command made get the projections of
                // their siblings, so a line moved to another step is cut
                // there for them too; then those follow their originals.
                if crate::line_styles::project_new_copies(document, &before) {
                    let more =
                        crate::projection::follow_with(document, Some(&before), Some(&fonts));
                    projected.merge(more);
                    chain(document, &mut projected, &mut detached);
                }
                // Line styles find their rings again, on the shapes and
                // projections the passes above made.
                let line_resets = crate::line_styles::rematch_all(document);
                // Bridges follow their hosts, wherever the passes put them.
                crate::bridge::follow::follow(document, &before, knife, seed);
                resets.append(&mut projected.resets);
                (resets, line_resets, detached, projected.plain)
            }));
            let Ok((resets, line_resets, detached, plain)) = passes else {
                let state = &mut self.docs[index];
                state.restore_document(before);
                state.prune_selection();
                return Err(internal_error(command.id()));
            };
            if !detached.is_empty()
                && let Ok(serde_json::Value::Object(reply)) = &mut result
            {
                let ids: Vec<u64> = detached.iter().map(|id| id.0).collect();
                reply.insert("detached_outlines".into(), serde_json::json!(ids));
            }
            // Projections that lost their original are plain objects now.
            if let Ok(reply) = &mut result {
                crate::projection::add_to_reply(reply, &plain);
            }
            // A command that built a new base already listed its resets;
            // the pass adds only objects it did not list.
            if let Ok(reply) = &mut result {
                crate::shapes::rebuild::add_to_reply(reply, &resets);
                crate::line_styles::add_to_reply(reply, &line_resets);
            }
            // A group of one is no group, and members never drift apart:
            // the one place every document change passes. Every open
            // document is checked, not only the active one.
            self.docs[index].document.dissolve_lonely_groups();
            // The same for groups of objects: a group of one dissolves.
            self.docs[index].document.normalize_groups();
            // A projected group whose original group dissolved just now
            // is a plain group.
            crate::projection::unlink_lost_groups(&mut self.docs[index].document);
            // A hint hidden for an object that is gone is forgotten, in the
            // same undo step as the delete.
            self.docs[index].document.prune_hidden_issues();
            debug_assert!(self.docs[index].document.groups_valid());
            let state = &mut self.docs[index];
            crate::auto_group::copies::select_whole(&state.document, &whole, &mut state.selection);
            if !self.links_agree() {
                for d in &mut self.docs {
                    if d.id() == doc_id {
                        d.restore_document(before.clone());
                    } else if let Some((_, doc)) = others.iter().find(|(id, _)| *id == d.id()) {
                        d.restore_document(doc.clone());
                    }
                    d.prune_selection();
                }
                return Err(CommandError::Failed(LINKS_DRIFTED.into()));
            }
            if let Ok(reply) = &mut result {
                crate::earlier::around::add_to_answer(self, index, command.id(), reply);
            }
        }
        let state = &mut self.docs[index];
        match result {
            Ok(value) if no_user_change => {
                debug_assert!(
                    same_except_links(&before, &state.document),
                    "a command marked as no user change changed the document"
                );
                state.touch();
                state.prune_selection();
                Ok(value)
            }
            Ok(value) if same_document(&before, &state.document) => {
                // Nothing changed: no undo step, not dirty.
                state.prune_selection();
                Ok(value)
            }
            Ok(_)
                if state
                    .document
                    .objects
                    .iter()
                    .any(|o| !o.placement_is_valid()) =>
            {
                // project.open would refuse this placement, so it could
                // never be saved and reopened.
                state.restore_document(before);
                state.prune_selection();
                Err(CommandError::Refused(TOO_LARGE.into()))
            }
            Ok(value) => {
                // A save after the burst's last move ends it (`end_burst`);
                // a clean document never joins a burst either way.
                let joined = match (&coalesce, state.burst.take()) {
                    (Some((key, ids)), Some(b))
                        if b.key == *key
                            && b.ids == *ids
                            && b.revision == state.revision
                            && state.dirty =>
                    {
                        Some(b)
                    }
                    _ => None,
                };
                let joining = joined.is_some();
                // Every recorded change passes here, undo and redo do not.
                let steps = &state.document.job.steps;
                let new = steps.iter().map(|s| s.id);
                let new: Vec<StepId> = new.filter(|id| before.job.step(*id).is_none()).collect();
                let (dirty_before, redo_before) = match joined {
                    Some(b) => (b.dirty_before, b.redo_before),
                    None => {
                        // A burst's first step: keep what it may give back.
                        let redo = if coalesce.is_some() {
                            state.undo.redo_states().to_vec()
                        } else {
                            Vec::new()
                        };
                        let dirty = state.dirty;
                        state.undo.record(before);
                        (dirty, redo)
                    }
                };
                state.touch();
                state.plan_later = plan_later;
                // The groups by boxes among them have arranged already, and
                // arranging them again changes nothing.
                if let Some(run) = run.filter(|_| !waiting.is_empty()) {
                    let own = state.waiting.get_or_insert(Waiting {
                        run,
                        groups: Vec::new(),
                    });
                    waiting.retain(|g| !own.groups.contains(g));
                    own.groups.append(&mut waiting);
                }
                let revision = state.revision;
                state
                    .steps_added
                    .extend(new.into_iter().map(|id| (id, revision)));
                state.dirty = true;
                if joining
                    && state
                        .undo
                        .last()
                        .is_some_and(|start| same_document_but_next_id(start, &state.document))
                {
                    // Back where the burst started: nothing to undo, the
                    // redo steps it cleared are good again, and nothing
                    // more to save than before it. The start comes back
                    // exactly (a text's centre may differ in its last
                    // bits), but for the next id: ids are never used twice.
                    if let Some(start) = state.undo.last() {
                        let mut start = start.clone();
                        start.next_id = state.document.next_id;
                        start.step_view = state.document.step_view.clone();
                        start.prune_step_view();
                        state.restore_document(start);
                    }
                    // And the groups lie as they did then.
                    state.waiting = None;
                    state.undo.discard_last();
                    state.undo.restore_redo(redo_before);
                    state.dirty = dirty_before;
                } else {
                    state.burst = coalesce.map(|(key, ids)| Burst {
                        key,
                        ids,
                        revision: state.revision,
                        dirty_before,
                        redo_before,
                    });
                }
                state.prune_selection();
                Ok(value)
            }
            Err(e) => {
                state.restore_document(before);
                state.prune_selection();
                Err(e)
            }
        }
    }
}

impl Session {
    /// True if the linked copies of every open document agree
    /// ([`Document::link_groups_agree`]).
    fn links_agree(&self) -> bool {
        self.docs.iter().all(|d| d.document.link_groups_agree())
    }

    /// The open documents as they are, for [`Session::roll_back`]. Never a
    /// `DocState::clone`, which would give new ids.
    pub(crate) fn snapshot(&self) -> SessionSnapshot {
        SessionSnapshot {
            docs: self
                .docs
                .iter()
                .map(|d| DocSnapshot {
                    id: d.id,
                    document: d.document.clone(),
                    selection: d.selection.clone(),
                    undo: d.undo.clone(),
                    path: d.path.clone(),
                    dirty: d.dirty,
                    saved_from: d.saved_from,
                    revision: d.revision,
                    last_job: d.last_job.clone(),
                    last_sent: d.last_sent.clone(),
                    last_sent_rev: d.last_sent_rev,
                })
                .collect(),
            active: self.active,
        }
    }

    /// Puts the open documents back as `snapshot` saw them, after a command
    /// panicked half way. A document that is still open gets its contents
    /// back in place, so its id and its caches stay;
    /// one the command removed or replaced comes back with its old id;
    /// documents the command added are dropped. Every restored document
    /// gets a new revision, so work started on any state meanwhile is not
    /// stored.
    pub(crate) fn roll_back(&mut self, snapshot: SessionSnapshot) {
        let mut current = std::mem::take(&mut self.docs);
        for d in snapshot.docs {
            let st = match current.iter().position(|c| c.id == d.id) {
                Some(i) => {
                    let mut st = current.swap_remove(i);
                    st.set_document(d.document);
                    st.selection = d.selection;
                    st.undo = d.undo;
                    st.path = d.path;
                    st.dirty = d.dirty;
                    st.saved_from = d.saved_from;
                    st
                }
                None => DocState {
                    history: None,
                    in_use: Default::default(),
                    steps_added: HashMap::new(),
                    id: d.id,
                    document: d.document,
                    selection: d.selection,
                    undo: d.undo,
                    path: d.path,
                    dirty: d.dirty,
                    saved_from: d.saved_from,
                    last_job: d.last_job,
                    last_sent: d.last_sent,
                    last_sim: None,
                    sim_summary: None,
                    last_sent_rev: d.last_sent_rev,
                    revision: d.revision + 1,
                    bounds_cache: HashMap::new(),
                    burst: None,
                    waiting: None,
                    plan_later: false,
                    cut_cache: Mutex::default(),
                    sheet_cache: Mutex::default(),
                },
            };
            self.docs.push(st);
        }
        // What is left in `current` was added by the command.
        self.active = snapshot.active.min(self.docs.len().saturating_sub(1));
    }
}

/// The way to report a bug, at the end of every internal error a person
/// reads. The text lives in [`report_issue!`], so a `concat!` can build a
/// constant with it.
pub const REPORT: &str = crate::report_issue!();

/// What the command `id` returns when it panicked. The session state is
/// put back, but a file a command wrote may stay, so those commands do not
/// claim that nothing changed.
pub(crate) fn internal_error(id: &str) -> CommandError {
    let written = match id {
        "project.save" | "tools.test_patterns" | "document.export" | "debug.report" => {
            Some("the file may have been written")
        }
        "job.send" => Some("the job may have been written or sent"),
        "job.save_file" => Some("the files may have been written"),
        "cut_list.cut_together" => Some("the job may have been written or sent"),
        "cut_list.add" | "cut_list.set" | "cut_list.remove" => {
            Some("the cut list may have been changed")
        }
        _ => None,
    };
    CommandError::Failed(match written {
        Some(w) => format!(
            "FlatCraft hit an internal error: {w}; the document state was restored. {REPORT}"
        ),
        None => {
            format!("FlatCraft hit an internal error, so this command changed nothing. {REPORT}")
        }
    })
}

/// Runs a command; `Err(())` if it panicked. The caller turns that into
/// [`internal_error`], so a bug in one command never takes down the window
/// or the MCP server.
fn run_caught(
    command: &dyn registry::Command,
    s: &mut Session,
    params: serde_json::Value,
    origin: Origin,
) -> Result<Result<serde_json::Value, CommandError>, ()> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let result = command.run(s, params, origin);
        #[cfg(test)]
        if tests::PANIC_AFTER.with(std::cell::Cell::get) == Some(command.id()) {
            panic!("test: {} panics after it ran", command.id());
        }
        result
    }))
    .map_err(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flatcraft_core::document::Source;
    use std::cell::Cell;

    thread_local! {
        pub(super) static SOURCE_COMPARES: Cell<usize> = const { Cell::new(0) };
        /// The command that panics right after it ran (it did all its work).
        pub(super) static PANIC_AFTER: Cell<Option<&'static str>> = const { Cell::new(None) };
        /// The follow pass panics right after it ran.
        pub(super) static PANIC_IN_FOLLOW: Cell<bool> = const { Cell::new(false) };
    }

    const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="20" y="20" width="30" height="30"/></svg>"#;

    /// Runs `id` as the user; it panics after it did its work.
    fn panicking(s: &mut Session, id: &'static str, params: serde_json::Value) {
        PANIC_AFTER.with(|p| p.set(Some(id)));
        let e = s.execute(id, params, Origin::User).unwrap_err();
        PANIC_AFTER.with(|p| p.set(None));
        assert!(e.to_string().contains("internal error"), "{id}: {e}");
    }

    fn ok(s: &mut Session, id: &str, params: serde_json::Value) -> serde_json::Value {
        s.execute(id, params, Origin::User)
            .unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    /// A window session with one square in document A and a pristine
    /// document B, active.
    fn two_documents(dir: &tempfile::TempDir) -> Session {
        let profiles = flatcraft_device::ProfileStore::load(dir.path()).unwrap();
        // A send never makes the folder: it is there.
        std::fs::create_dir_all(dir.path().join("output")).unwrap();
        crate::machines::Machines::seeded(Some(dir.path().join("output")))
            .save(dir.path())
            .unwrap();
        let prefs = crate::prefs::Preferences::default();
        let mut s = Session::new(profiles, prefs, true, dir.path().to_path_buf());
        ok(
            &mut s,
            "object.import_svg",
            serde_json::json!({ "svg": SQUARE, "name": "sq" }),
        );
        ok(&mut s, "document.new", serde_json::json!({}));
        s
    }

    fn ids(s: &Session) -> Vec<u64> {
        s.docs.iter().map(DocState::id).collect()
    }

    /// A panic in the follow pass is a panic of the command: the document
    /// is as it was, no undo step is recorded, and the next command works.
    #[test]
    fn a_panicking_follow_pass_puts_the_document_back() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = two_documents(&dir);
        ok(&mut s, "document.switch", serde_json::json!({ "index": 0 }));
        let sq = s.doc().document.objects[0].id;
        let doc = &mut s.doc_mut().document;
        let o = doc.add(
            "outline".into(),
            Source::Svg {
                name: "offset.svg".into(),
                bytes: std::sync::Arc::from(vec![]),
            },
            vec![],
        );
        doc.get_mut(o).unwrap().offset = Some(flatcraft_core::offset::Offset {
            sources: vec![flatcraft_core::offset::OffsetSource { object: sq }],
            distance_mm: 3.0,
            side: flatcraft_core::offset::Side::Outside,
            corners: flatcraft_core::offset::Corners::Round,
            ends: None,
            fill_holes: true,
            cut_original: false,
            basis: Default::default(),
        });
        ok(
            &mut s,
            "object.rename",
            serde_json::json!({ "id": o.0, "name": "outline" }),
        );
        let (before, undo, dirty) = (
            s.doc().document.clone(),
            s.doc().undo.undo_len(),
            s.doc().dirty,
        );
        let mv = serde_json::json!({ "ids": [sq.0], "dx_mm": 5.0 });
        PANIC_IN_FOLLOW.with(|p| p.set(true));
        let e = s
            .execute("object.move", mv.clone(), Origin::User)
            .unwrap_err();
        PANIC_IN_FOLLOW.with(|p| p.set(false));
        assert!(e.to_string().contains("internal error"), "{e}");
        assert!(
            same_document(&s.doc().document, &before),
            "the document is back"
        );
        assert_eq!(s.doc().undo.undo_len(), undo, "no undo step");
        assert_eq!(s.doc().dirty, dirty);
        ok(&mut s, "object.move", mv);
        let doc = &s.doc().document;
        let (a, b) = (doc.get(sq).unwrap(), doc.get(o).unwrap());
        let placed = |x| {
            crate::cutgeom::cut_bounds(x, Default::default())
                .unwrap()
                .center()
        };
        let gap = placed(a) - placed(b);
        assert!(gap.hypot() < 1e-6, "the outline follows again: {gap:?}");
        assert_eq!(s.doc().undo.undo_len(), undo + 1);
    }

    #[test]
    fn panicking_open_keeps_doc_ids() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = two_documents(&dir);
        let file = dir.path().join("p.flatcraft");
        flatcraft_core::project::save(&s.docs[0].document, &file).unwrap();
        let before = ids(&s);
        let revision = s.docs[1].revision();
        // B is pristine: open replaces it in its slot, then panics.
        assert!(s.doc().is_pristine());
        panicking(&mut s, "project.open", serde_json::json!({ "path": file }));
        assert_eq!(ids(&s), before, "the same documents, same ids");
        assert_eq!(s.active, 1);
        assert!(s.doc().is_pristine());
        assert!(s.doc().revision() > revision, "a restored document is news");
        // A is active and not pristine: open pushes a document, then panics.
        ok(&mut s, "document.switch", serde_json::json!({ "index": 0 }));
        let a = s.docs[0].document.clone();
        panicking(&mut s, "project.open", serde_json::json!({ "path": file }));
        assert_eq!(ids(&s), before, "the pushed document is gone");
        assert_eq!(s.active, 0);
        assert!(same_document(&s.docs[0].document, &a));
    }

    #[test]
    fn panicking_close_and_undo_put_the_documents_back() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = two_documents(&dir);
        let before = ids(&s);
        let a = s.docs[0].document.clone();
        let revision = s.docs[0].revision();
        assert!(s.docs[0].dirty);
        panicking(
            &mut s,
            "document.close",
            serde_json::json!({ "index": 0, "discard_changes": true }),
        );
        assert_eq!(ids(&s), before);
        assert_eq!(s.active, 1);
        let st = &s.docs[0];
        assert!(same_document(&st.document, &a));
        assert!(st.dirty && st.undo.can_undo());
        assert!(st.revision() > revision);
        // Undo in A, by id, from B.
        let id = before[0];
        let revision = s.docs[0].revision();
        panicking(&mut s, "edit.undo", serde_json::json!({ "doc_id": id }));
        let st = &s.docs[0];
        assert!(same_document(&st.document, &a), "the undo is undone");
        assert!(st.undo.can_undo() && !st.undo.can_redo());
        assert!(st.revision() > revision);
        assert_eq!(ids(&s), before);
    }

    /// A panic after a command wrote a file does not claim that nothing
    /// changed.
    #[test]
    fn a_panic_after_a_write_says_the_file_may_be_written() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = two_documents(&dir);
        let file = dir.path().join("p.flatcraft");
        PANIC_AFTER.with(|p| p.set(Some("project.save")));
        let e = s
            .execute(
                "project.save",
                serde_json::json!({ "path": file }),
                Origin::User,
            )
            .unwrap_err();
        PANIC_AFTER.with(|p| p.set(None));
        let text = e.to_string();
        assert!(file.exists());
        assert!(!text.contains("changed nothing"), "{text}");
        assert!(text.contains("the file may have been written"), "{text}");
        assert!(text.contains("the document state was restored"), "{text}");
        assert!(s.doc().path.is_none(), "the path is rolled back");
    }

    /// Every command that does not change the document either changes no
    /// session state at all, or is rolled back after a panic. A new
    /// command must pick one.
    #[test]
    fn non_mutating_commands_declare_session_changes() {
        let read_only: Vec<&str> = registry::all()
            .iter()
            .filter(|c| !c.mutates_document() && !c.changes_session())
            .map(|c| c.id())
            .collect();
        assert_eq!(
            read_only,
            [
                "document.state",
                "document.notes",
                "document.check_sources",
                "document.check",
                // Fills only the clipboard, never a document.
                "object.copy",
                "object.shapes",
                "steps.list",
                // Reads the ticks and the outlines, never changes them.
                "earlier.get",
                "profiles.list",
                "profiles.get",
                "materials.list",
                "materials.get",
                "materials.status",
                "job.preview",
                "job.simulate",
                "job.compare_strategies",
                "job.history",
                // Reads the journal files, never writes them.
                "journal.list",
                // Only appends a note line to the cut log, like job.send
                // appends its cut line.
                "journal.note",
                "job.troubleshoot",
                // The jobs live in the runner, outside the session.
                "machines.list",
                "jobs.list",
                "jobs.get",
                "jobs.start",
                "jobs.pause",
                "jobs.stop",
                "jobs.cancel",
                // The cut list lies in files of its own and is no open
                // document, and its jobs live in the runner.
                "cut_list.get",
                "cut_list.add",
                "cut_list.set",
                "cut_list.remove",
                "cut_list.cut_together",
                // Starts the single-line scan at most: a cache, never a
                // document.
                "fonts.list",
                "document.preview",
                "document.export",
                // A zip and a snapshot: never a document or a setting.
                "debug.report",
                "debug.report_inline",
            ]
        );
    }

    /// A mutating command that changes the document and then panics.
    struct HalfDone;

    impl registry::Command for HalfDone {
        fn id(&self) -> &'static str {
            "test.half_done"
        }
        fn title(&self) -> &'static str {
            "Half done"
        }
        fn description(&self) -> &'static str {
            "Renames every object, then panics."
        }
        fn params_schema(&self) -> schemars::Schema {
            schemars::json_schema!({})
        }
        fn mutates_document(&self) -> bool {
            true
        }
        fn run(
            &self,
            s: &mut Session,
            _: serde_json::Value,
            _: Origin,
        ) -> Result<serde_json::Value, CommandError> {
            for o in &mut s.doc_mut().document.objects {
                o.name = "half".into();
            }
            panic!("a bug in the middle of a command");
        }
    }

    #[test]
    fn a_panicking_command_leaves_the_document_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let profiles = flatcraft_device::ProfileStore::load(dir.path()).unwrap();
        let mut s = Session::new(
            profiles,
            Preferences::default(),
            false,
            dir.path().to_path_buf(),
        );
        s.doc_mut().document.add(
            "whole".into(),
            Source::Svg {
                name: "whole.svg".into(),
                bytes: Vec::new().into(),
            },
            Vec::new(),
        );
        let e = s
            .run_command(&HalfDone, serde_json::json!({}), Origin::Agent)
            .unwrap_err();
        assert!(matches!(e, CommandError::Failed(_)), "{e}");
        assert!(e.to_string().contains("internal error"), "{e}");
        assert_eq!(s.doc().document.objects[0].name, "whole");
        assert!(!s.doc().dirty);
        assert!(!s.doc().undo.can_undo());
    }

    /// A mutating command that changes a shared field of one linked copy
    /// only (a bug the session must catch).
    struct Drifts;

    impl registry::Command for Drifts {
        fn id(&self) -> &'static str {
            "test.drifts"
        }
        fn title(&self) -> &'static str {
            "Drifts"
        }
        fn description(&self) -> &'static str {
            "Changes the cut options of the first object only."
        }
        fn params_schema(&self) -> schemars::Schema {
            schemars::json_schema!({})
        }
        fn mutates_document(&self) -> bool {
            true
        }
        fn run(
            &self,
            s: &mut Session,
            _: serde_json::Value,
            _: Origin,
        ) -> Result<serde_json::Value, CommandError> {
            s.doc_mut().document.objects[0].cut.auto_threshold_mm = Some(2.0);
            Ok(serde_json::json!({}))
        }
    }

    #[test]
    fn linked_copies_that_would_drift_apart_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let profiles = flatcraft_device::ProfileStore::load(dir.path()).unwrap();
        // A send never makes the folder: it is there.
        std::fs::create_dir_all(dir.path().join("output")).unwrap();
        crate::machines::Machines::seeded(Some(dir.path().join("output")))
            .save(dir.path())
            .unwrap();
        let prefs = crate::prefs::Preferences::default();
        let mut s = Session::new(profiles, prefs, false, dir.path().to_path_buf());
        let id = ok(
            &mut s,
            "object.import_svg",
            serde_json::json!({ "svg": SQUARE, "name": "sq" }),
        )["id"]
            .as_u64()
            .unwrap();
        ok(
            &mut s,
            "object.copies",
            serde_json::json!({ "id": id, "count": 1, "linked": true }),
        );
        let undo = s.doc().undo.undo_len();
        let revision = s.doc().revision();
        let e = s
            .run_command(&Drifts, serde_json::json!({}), Origin::Agent)
            .unwrap_err();
        assert_eq!(e, CommandError::Failed(LINKS_DRIFTED.into()));
        assert!(s.doc().document.link_groups_agree());
        assert_eq!(s.doc().document.objects[0].cut, CutOptions::default());
        assert_eq!(s.doc().undo.undo_len(), undo);
        assert_eq!(s.doc().revision(), revision);
    }

    /// Like [`Drifts`], but in the first open document, not the active one.
    struct DriftsElsewhere;

    impl registry::Command for DriftsElsewhere {
        fn id(&self) -> &'static str {
            "test.drifts_elsewhere"
        }
        fn title(&self) -> &'static str {
            "Drifts elsewhere"
        }
        fn description(&self) -> &'static str {
            "Changes the cut options of the first object of the first document only."
        }
        fn params_schema(&self) -> schemars::Schema {
            schemars::json_schema!({})
        }
        fn mutates_document(&self) -> bool {
            true
        }
        fn run(
            &self,
            s: &mut Session,
            _: serde_json::Value,
            _: Origin,
        ) -> Result<serde_json::Value, CommandError> {
            s.docs[0].document.objects[0].cut.auto_threshold_mm = Some(2.0);
            Ok(serde_json::json!({}))
        }
    }

    #[test]
    fn linked_copies_of_another_document_are_checked_too() {
        let dir = tempfile::tempdir().unwrap();
        let profiles = flatcraft_device::ProfileStore::load(dir.path()).unwrap();
        // A send never makes the folder: it is there.
        std::fs::create_dir_all(dir.path().join("output")).unwrap();
        crate::machines::Machines::seeded(Some(dir.path().join("output")))
            .save(dir.path())
            .unwrap();
        let prefs = crate::prefs::Preferences::default();
        let mut s = Session::new(profiles, prefs, false, dir.path().to_path_buf());
        let id = ok(
            &mut s,
            "object.import_svg",
            serde_json::json!({ "svg": SQUARE, "name": "sq" }),
        )["id"]
            .as_u64()
            .unwrap();
        ok(
            &mut s,
            "object.copies",
            serde_json::json!({ "id": id, "count": 1, "linked": true }),
        );
        ok(&mut s, "document.new", serde_json::json!({}));
        assert_eq!(s.active, 1);
        let e = s
            .run_command(&DriftsElsewhere, serde_json::json!({}), Origin::Agent)
            .unwrap_err();
        assert_eq!(e, CommandError::Failed(LINKS_DRIFTED.into()));
        assert!(s.docs[0].document.link_groups_agree());
        assert_eq!(s.docs[0].document.objects[0].cut, CutOptions::default());
    }

    #[test]
    fn a_change_of_the_bridge_width_alone_is_a_change() {
        use flatcraft_core::bridge::*;
        let mut a = Document::new(JobSettings::single("p", "m", "mat"));
        a.add(
            "o".into(),
            Source::Svg {
                name: "o".into(),
                bytes: Vec::new().into(),
            },
            Vec::new(),
        );
        a.objects[0].bridge = Some(Bridge::new(vec![[0.0, 0.0], [5.0, 0.0]], 2.0));
        let mut b = a.clone();
        b.objects[0].bridge.as_mut().unwrap().width_mm = 3.0;
        assert!(!same_except_links(&a, &b));
        let mut c = a.clone();
        c.objects[0].bridge.as_mut().unwrap().basis = Basis(Some(Followed {
            hosts: vec![],
            transform: Default::default(),
            points_mm: vec![],
            width_mm: 9.0,
            knife_mm: None,
        }));
        assert!(same_except_links(&a, &c), "the basis is not a change");
    }

    #[test]
    fn a_change_of_the_offset_or_the_test_pattern_alone_is_a_change() {
        use flatcraft_core::document::ObjectId;
        use flatcraft_core::offset::*;
        let mut a = Document::new(JobSettings::single("p", "m", "mat"));
        a.add(
            "o".into(),
            Source::Svg {
                name: "o".into(),
                bytes: Vec::new().into(),
            },
            Vec::new(),
        );
        a.objects[0].offset = Some(Offset {
            sources: vec![OffsetSource {
                object: ObjectId(9),
            }],
            distance_mm: 3.0,
            side: Side::Outside,
            corners: Corners::Round,
            ends: None,
            fill_holes: true,
            cut_original: false,
            basis: Basis::default(),
        });
        let mut b = a.clone();
        b.objects[0].offset.as_mut().unwrap().cut_original = true;
        assert!(!same_except_links(&a, &b));
        let mut c = a.clone();
        c.objects[0].offset.as_mut().unwrap().basis = Basis(Some(Built {
            sources: vec![],
            facts: Facts::default(),
            transform: Default::default(),
        }));
        assert!(same_except_links(&a, &c), "the basis is not a change");
        let mut d = a.clone();
        d.objects[0].test_pattern = Some(flatcraft_core::test_pattern::TestPattern {
            tests: [flatcraft_core::test_pattern::PatternTest::Peel].into(),
            size: flatcraft_core::test_pattern::PatternSize::Width(80.0),
            ladder: flatcraft_core::test_pattern::Ladder {
                start_force: 10,
                step: 2,
                count: 3,
            },
        });
        assert!(
            !same_except_links(&a, &d),
            "a test pattern change alone is an undo step"
        );
    }

    #[test]
    fn a_change_of_the_shape_edits_alone_is_a_change() {
        use flatcraft_core::shapes::*;
        let mut a = Document::new(JobSettings::single("p", "m", "mat"));
        a.add(
            "o".into(),
            Source::Svg {
                name: "o".into(),
                bytes: Vec::new().into(),
            },
            Vec::new(),
        );
        let key = RingKey {
            hole: false,
            closed: true,
            centre_mm: [1.0, 1.0],
            size_mm: [1.0, 1.0],
            measure: 1.0,
        };
        a.objects[0].shapes = Some(ShapeEdits {
            edits: vec![ShapeEdit {
                ring: key,
                affine: IDENTITY,
                hidden: true,
            }],
            basis: Basis::default(),
        });
        let mut b = a.clone();
        b.objects[0].shapes.as_mut().unwrap().edits[0].hidden = false;
        b.objects[0].shapes.as_mut().unwrap().edits[0].affine[4] = 1.0;
        assert!(
            !same_except_links(&a, &b),
            "a show and move is an undo step"
        );
        let mut hidden = b.clone();
        hidden.objects[0].shapes.as_mut().unwrap().edits[0].hidden = true;
        assert!(
            !same_except_links(&b, &hidden),
            "a hide alone is an undo step"
        );
        let mut none = a.clone();
        none.objects[0].shapes = None;
        assert!(
            !same_except_links(&a, &none),
            "a reset of all is an undo step"
        );
        let mut c = a.clone();
        c.objects[0].shapes.as_mut().unwrap().basis = Basis(Some(Built {
            base: Default::default(),
            index: Default::default(),
            edits: vec![],
            written: Default::default(),
            ring_map: Default::default(),
            hidden: Default::default(),
            crossing: vec![],
        }));
        assert!(same_except_links(&a, &c), "the basis is not a change");
    }

    #[test]
    fn a_change_of_the_handwriting_alone_is_a_change() {
        use flatcraft_core::handwriting::{Handwriting, Line};
        let mut a = Document::new(JobSettings::single("p", "m", "x"));
        a.add(
            "a".into(),
            Source::Svg {
                name: "handwriting.svg".into(),
                bytes: Vec::new().into(),
            },
            Vec::new(),
        );
        a.objects[0].handwriting = Some(Handwriting {
            lines: vec![Line {
                words: "Hi".into(),
                strokes: 0,
                model: "m".into(),
                hard_to_read: false,
            }],
            size_mm: 8.0,
            line_spacing: 1.0,
            align: flatcraft_core::text::Align::Left,
            neatness: 0.5,
            baseline: [0.0, 8.0],
            hand: None,
        });
        let mut b = a.clone();
        b.objects[0].handwriting.as_mut().unwrap().neatness = 0.6;
        assert!(!same_document(&a, &b));
        assert!(!same_except_links(&a, &b));
        assert!(!same_document_but_next_id(&a, &b));
    }

    #[test]
    fn a_change_of_the_link_group_alone_is_a_change() {
        let mut a = Document::new(JobSettings::single("p", "m", "x"));
        a.add(
            "a".into(),
            Source::Svg {
                name: "a.svg".into(),
                bytes: Vec::new().into(),
            },
            Vec::new(),
        );
        let mut b = a.clone();
        b.objects[0].link_group = Some(flatcraft_core::document::GroupId(1));
        assert!(!same_document(&a, &b));
        assert!(!same_except_links(&a, &b));
    }

    #[test]
    fn a_burst_may_move_the_next_id_on() {
        let a = Document::new(JobSettings::single("p", "m", "x"));
        let mut b = a.clone();
        b.take_id();
        assert!(!same_document(&a, &b));
        assert!(same_document_but_next_id(&a, &b));
        b.description = "changed".into();
        assert!(!same_document_but_next_id(&a, &b));
    }

    #[test]
    fn a_burst_end_forgives_the_last_bits_of_a_transform() {
        let mut a = Document::new(JobSettings::single("p", "m", "x"));
        a.add(
            "a".into(),
            Source::Svg {
                name: "a.svg".into(),
                bytes: Vec::new().into(),
            },
            Vec::new(),
        );
        a.objects[0].transform.center_mm.x = 100.1;
        let mut b = a.clone();
        b.objects[0].transform.center_mm.x = 100.1 + 1e-12;
        assert!(!same_document(&a, &b), "a command's check stays exact");
        assert!(same_document_but_next_id(&a, &b));
        b.objects[0].transform.center_mm.x = 100.1 + 1e-6;
        assert!(!same_document_but_next_id(&a, &b));
    }

    #[test]
    fn documents_differ_by_cheap_fields_before_any_bytes_are_compared() {
        let mut a = Document::new(JobSettings::single("p", "m", "x"));
        for name in ["one", "two"] {
            a.add(
                name.into(),
                Source::Svg {
                    name: name.into(),
                    bytes: vec![7; 1000].into(),
                },
                Vec::new(),
            );
        }
        let mut b = a.clone();
        b.objects[1].name = "renamed".into();
        SOURCE_COMPARES.with(|n| n.set(0));
        assert!(!same_document(&a, &b));
        assert_eq!(SOURCE_COMPARES.with(Cell::get), 0, "a cheap field decided");
        SOURCE_COMPARES.with(|n| n.set(0));
        assert!(same_document(&a, &a.clone()));
        assert_eq!(SOURCE_COMPARES.with(Cell::get), 2);
    }

    /// A cut that is rolled back keeps the clipboard as it was: the
    /// person still has what they copied before.
    #[test]
    fn a_rolled_back_cut_leaves_the_clipboard_alone() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = two_documents(&dir);
        ok(&mut s, "document.switch", serde_json::json!({ "index": 0 }));
        let first = s.doc().document.objects[0].id;
        let second = ok(
            &mut s,
            "object.import_svg",
            serde_json::json!({ "svg": SQUARE, "name": "two" }),
        )["id"]
            .as_u64()
            .unwrap();
        ok(
            &mut s,
            "object.copy",
            serde_json::json!({ "ids": [first.0] }),
        );
        let units = |s: &Session| s.clipboard.as_ref().unwrap().units.clone();
        assert_eq!(units(&s), vec![first]);
        // A panic right after the cut ran.
        panicking(&mut s, "object.cut", serde_json::json!({ "ids": [second] }));
        assert_eq!(units(&s), vec![first]);
        // A panic in the passes after it.
        PANIC_IN_FOLLOW.with(|p| p.set(true));
        let e = s
            .execute(
                "object.cut",
                serde_json::json!({ "ids": [second] }),
                Origin::User,
            )
            .unwrap_err();
        PANIC_IN_FOLLOW.with(|p| p.set(false));
        assert!(e.to_string().contains("internal error"), "{e}");
        assert_eq!(units(&s), vec![first]);
        assert!(s.doc().document.get(ObjectId(second)).is_some());
        // A cut that works replaces it.
        ok(&mut s, "object.cut", serde_json::json!({ "ids": [second] }));
        assert_eq!(units(&s), vec![ObjectId(second)]);
    }
}
