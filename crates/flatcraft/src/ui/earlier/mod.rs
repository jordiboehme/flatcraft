//! "Place next to earlier cuts": the box under Material ([`rows`]) and at the
//! foot of the cut list ([`box_ui`]), the picker of the jobs on the sheet
//! ([`pick`]) and the grey cuts on the mat ([`paint`]).
//!
//! What it means is said by the engine ([`flatcraft_engine::earlier`]). The
//! window reads the files with the outlines on a thread and hands them in
//! ([`FlatCraftApp::pump_earlier`]), so a click never waits for a disk.

use std::io;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Instant;

use egui::{Align, Color32, Layout, Pos2, RichText, Stroke, Ui, vec2};
use flatcraft_core::colour;
use flatcraft_core::document::{Mirror, ObjectId, Step};
use flatcraft_core::geometry::FillRule;
use flatcraft_core::numexpr::Field;
use flatcraft_engine::cut_list::sheet::GAP_MM;
use flatcraft_engine::cutlog::CutLog;
use flatcraft_engine::earlier::around::{self, ByObject, Found, PLACE};
use flatcraft_engine::earlier::{self as engine, Ghosts, Known, Reading, Sheet, SheetKey};
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::machines::Machines;
use flatcraft_engine::session::{DocState, Session};
use kurbo::{Point, Rect};
use serde_json::{Value, json};

use super::canvas::{self, CanvasView, FillBudget, MaterialFill, PaintedFills};
use super::groups::card;
use super::inspector::blocks;
use super::metrics;
use super::prepare::Snapshot;
use super::settings::set_name;
use super::theme::Tokens;
use super::toasts::{Toast, ToastAction};
use super::{Action, FlatCraftApp, calc, lock};

pub mod pick;

pub const TICK: &str = "Place next to earlier cuts";
pub const TICK_CARD: &str = "For cutting the rest of a used sheet. Tick the jobs already cut on it: FlatCraft can't see the mat, only your ticks.\nThey show in grey, and what FlatCraft places keeps clear of them. While this is on, a job you cut is ticked for the next one. It stays on for this machine until you switch it off.";
pub const PICK: &str = "Pick...";
pub const PICK_CARD: &str = "Shows the jobs that were cut on this machine, mat and material. Tick the ones that are on the sheet you put on the mat.";
pub const DISTANCE: &str = "Distance";
pub const DISTANCE_CARD: &str = "How far a new job stays away from the earlier cuts, 0 to 100 mm.\nA sheet never goes back on the mat exactly, so leave a few millimetres. It counts for every sheet of this machine. It starts with \"Distance between objects\" in Settings, and a new number there counts here too.";
pub const NEW_SHEET: &str = "New sheet";
pub const NEW_SHEET_CARD: &str = "You put a fresh sheet on the mat: unticks all jobs of this sheet. Nothing else is deleted, Pick... still has them all.";
pub const NEW_SHEET_WHY: &str = "Nothing is ticked, so this counts as a new sheet already.";
pub const MOVE_CLEAR: &str = "Move the design clear";
pub const MOVE_CLEAR_CARD: &str = "Moves the whole design as one block, never turned, to the nearest spot that is clear of the earlier cuts. One step to undo.";
pub const READING: &str = "Reading earlier cuts...";
pub const LOOKING: &str = "Looking for earlier jobs...";
pub const NOT_READ: &str = "I can't read the earlier cuts right now. Pick... tries again.";
/// The same in Prepare, which has no Pick...
pub const NOT_READ_NOTE: &str =
    "I can't read the earlier cuts right now, so the design may lie on one.";
pub const NO_JOBS: &str = "No job ticked yet";
/// While the job is mirrored as a whole, the grey cuts are not where Layout
/// has the design.
pub const MIRRORED: &str = "The whole design is mirrored when it is cut. The grey cuts are where they are on the sheet, so look at them in Prepare.";
/// While each group is mirrored in place.
pub const MIRRORED_GROUPS: &str = "Each group is mirrored in place when it is cut, so parts of it are cut elsewhere than you see here. The grey cuts are where they are on the sheet, so look at them in Prepare.";
/// The look for earlier jobs ended without an answer.
pub const NOT_LOOKED: &str = "I could not look for earlier jobs. Pick... tries again.";
/// Over the canvas of Prepare.
pub const ON_ONE: &str = "Part of the design lies on an earlier cut or too near to one.";
pub const MOVED: &str = "I moved the design next to the earlier cuts.";
pub const NO_ROOM: &str = "The design has no room next to the earlier cuts. Nothing was moved.";
pub const NO_ROOM_TRY: &str =
    "Try a smaller distance, move or turn parts of the design yourself, or take a new sheet.";
pub const UNDO_CARD: &str =
    "Puts the design back where it was. The ticked jobs stay ticked: they belong to the machine.";

/// How many lines of warnings the box has at most.
const MOST_LINES: usize = 3;

/// "3 jobs on this sheet"
pub fn on_this_sheet(n: usize) -> String {
    match n {
        0 => NO_JOBS.into(),
        1 => "1 job on this sheet".into(),
        n => format!("{n} jobs on this sheet"),
    }
}

/// `said` about the sheet `name`, which is not the one the box is about.
pub fn on_the_sheet(name: &str, said: &str) -> String {
    format!("On the sheet {name}: {said}")
}

/// Over the canvas of Prepare: `n` ticked jobs without a known place.
pub fn missing_note(n: usize) -> String {
    match n {
        1 => "I do not know where one of the ticked jobs was cut, so the design may lie on it."
            .into(),
        n => format!(
            "I do not know where {n} of the ticked jobs were cut, so the design may lie on them."
        ),
    }
}

// ---------------------------------------------------------------- threads

/// What a thread does.
pub type Job = Box<dyn FnOnce() + Send>;

/// Gives each reading its thread. Tests put their own in.
pub struct Worker(pub Arc<dyn Fn(Job) -> io::Result<()> + Send + Sync>);

impl std::fmt::Debug for Worker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Worker")
    }
}

impl Default for Worker {
    fn default() -> Self {
        Self(Arc::new(|job| {
            let name = "flatcraft-earlier-cuts".to_string();
            std::thread::Builder::new().name(name).spawn(job).map(drop)
        }))
    }
}

/// Something a thread works out.
#[derive(Debug)]
struct Task<T> {
    answer: Receiver<T>,
    /// A frame waited for it: no other one does.
    waited: bool,
}

impl<T: Send + 'static> Task<T> {
    /// `None` when no thread starts.
    fn start(
        worker: &Worker,
        ctx: &egui::Context,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Option<Self> {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let job = move || {
            if tx.send(work()).is_ok() {
                ctx.request_repaint();
            }
        };
        (worker.0)(Box::new(job)).ok().map(|()| Self {
            answer: rx,
            waited: false,
        })
    }

    /// Takes what came out of `task`: `None` while it runs, and `Err` when it
    /// ended without an answer. The first call waits for it until `until`, so
    /// a quick one is there in the frame that asked.
    fn take(task: &mut Option<Self>, until: Instant) -> Option<Result<T, ()>> {
        let now = task.as_mut()?;
        let left = match std::mem::replace(&mut now.waited, true) {
            true => std::time::Duration::ZERO,
            false => until.saturating_duration_since(Instant::now()),
        };
        let answer = match now.answer.recv_timeout(left) {
            Ok(answer) => Ok(answer),
            Err(RecvTimeoutError::Timeout) => return None,
            Err(RecvTimeoutError::Disconnected) => Err(()),
        };
        *task = None;
        Some(answer)
    }
}

// ---------------------------------------------------------------- state

/// What the person asked for.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    Switch(Box<Place>, bool),
    Pick(Box<Place>),
    Distance(SheetKey, f64),
    NewSheet(SheetKey),
    /// Nothing: the box said that these were unticked ([`engine::MOVED`]).
    Told(Vec<SheetKey>),
}

/// A sheet as the texts name it, with the mat it lies on.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub key: SheetKey,
    pub machine: String,
    pub mat: String,
    pub material: String,
    pub(in crate::ui) media: canvas::MediaDraw,
    /// It is the sheet of designs of the cut list, not of the open one.
    pub(in crate::ui) of_list: bool,
}

impl Place {
    fn of(snap: &Snapshot, sheet: &SheetView) -> Self {
        let mat = snap.mat.as_ref();
        Self {
            key: sheet.key.clone(),
            machine: sheet.machine.clone(),
            mat: mat.map_or_else(String::new, |m| m.name.clone()),
            material: (snap.material.as_ref())
                .map_or_else(|| sheet.key.material_id.clone(), |m| m.name.clone()),
            media: canvas::media_of(snap),
            of_list: false,
        }
    }

    pub fn sheet(&self) -> String {
        sheet_name(&self.material, &self.key)
    }

    /// "Cameo 2 on Mat 12x12, Adhesive vinyl, red"
    fn all(&self) -> String {
        format!("{} on {}, {}", self.machine, self.mat, self.sheet())
    }

    /// Why there is nothing to pick.
    pub fn nothing(&self) -> String {
        format!(
            "Nothing to pick: no job was cut with {} yet. {}",
            self.all(),
            engine::SINCE
        )
    }
}

/// "Adhesive vinyl, red"
fn sheet_name(material: &str, key: &SheetKey) -> String {
    match key.colour {
        Some(c) => format!("{material}, {}", colour::name(c).to_lowercase()),
        None => material.to_string(),
    }
}

/// The name of the material of the sheet `key`, which `steps` are cut from.
pub(in crate::ui) fn material_of<'a>(
    s: &Session,
    mut steps: impl Iterator<Item = &'a Step>,
    key: &SheetKey,
) -> String {
    let step = steps.find(|step| step.material_id == key.material_id);
    let material = step.and_then(|step| s.step_material(step));
    material.map_or_else(|| key.material_id.clone(), |m| m.name.clone())
}

/// The ticks that "Use" sets, once a thread has read what they need.
#[derive(Debug)]
struct Using {
    ticks: pick::Ticks,
    key: SheetKey,
    /// As [`pick::Picker::doc_id`].
    doc_id: Option<u64>,
    task: Option<Task<engine::Picked>>,
}

#[derive(Debug, Default)]
pub struct EarlierUi {
    pub worker: Worker,
    /// The open picker, and the one that still looks for jobs to show.
    pub picker: Option<pick::Picker>,
    reading: Option<Task<Vec<Known>>>,
    /// Prepares the drawings that are not in `drawn`.
    drawing: Option<Task<Vec<Ready>>>,
    /// Reads those again that lacked a job, once.
    again: bool,
    /// The last reading or drawing ended without an answer.
    failed: bool,
    using: Option<Using>,
    /// The document to place once everything that is ticked was read.
    place: Option<u64>,
    /// The sheet that had no job to pick, with the cut log it was asked for.
    nothing: Option<(SheetKey, Arc<CutLog>)>,
    /// The sheet whose jobs could not be looked for.
    not_looked: Option<SheetKey>,
    lies: Option<(LiesKey, Arc<Lies>)>,
    drawn: Vec<Ready>,
    painted: PaintedFills,
    /// The sheets that were unticked because their mat was lined up again:
    /// the note about it stays until the ticks change, which were these then.
    lined_up: Vec<(SheetKey, Vec<String>)>,
    /// Those that could not be saved without the old ticks, with the machines
    /// then: it is tried again once those change.
    not_saved: Vec<(SheetKey, Machines)>,
    /// A dialog is open: nobody reads the box under it.
    behind: bool,
    /// The jobs whose missing tick was told, and the runner's revision then.
    told: (Vec<JobId>, Option<u64>),
}

/// The cuts of one sheet as they were read, ready to be drawn.
type Ready = (Arc<Known>, Arc<Drawn>);

/// How the design lies to the earlier cuts of all its sheets.
#[derive(Debug)]
struct Lies {
    all: Arc<Found>,
    /// By sheet, the one of the active step first, with its name.
    each: Vec<(SheetKey, String, Found)>,
    /// Layout has something at another place than the cut.
    elsewhere: Option<Mirror>,
    by_object: Option<Arc<ByObject>>,
}

/// What [`Lies`] was worked out for: the document, its revision, those of
/// the presets and the materials, the distance, and of each sheet what is
/// ticked and what was read. A sheet that is not read is as good as another
/// one that is not: its ticks tell them apart.
type LiesKey = (
    (u64, u64, u64, u64, u64),
    Vec<(SheetKey, Vec<String>, Option<Arc<Known>>)>,
);

fn same_lies(a: &LiesKey, b: &LiesKey) -> bool {
    let read = |a: &Option<Arc<Known>>, b: &Option<Arc<Known>>| match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (a, b) => a.is_none() && b.is_none(),
    };
    let mut both = a.1.iter().zip(&b.1);
    a.0 == b.0
        && a.1.len() == b.1.len()
        && both.all(|(a, b)| a.0 == b.0 && a.1 == b.1 && read(&a.2, &b.2))
}

impl EarlierUi {
    /// The picker shows.
    pub fn picking(&self) -> bool {
        self.picker.as_ref().is_some_and(pick::Picker::shows)
    }

    /// A thread reads, or was not asked for its answer yet.
    pub fn busy(&self) -> bool {
        self.reading.is_some()
            || self.drawing.is_some()
            || self.using.is_some()
            || self.place.is_some()
            || self.picker.as_ref().is_some_and(pick::Picker::busy)
    }

    /// What the window shows for the active design `st` of `s`. Quick: it
    /// reads no outline.
    pub(in crate::ui) fn view(&mut self, s: &Session, st: &DocState) -> View {
        let keys = match engine::sheets(s) {
            Ok(keys) => keys,
            Err(why) => return View { sheet: Err(why) },
        };
        let mut view = self.sheet_view(s, keys[0].clone(), keys.len() > 1);
        view.failed = self.failed;
        if !view.now.on {
            return View { sheet: Ok(view) };
        }
        let steps = &st.document.job.steps;
        let named = |key: &SheetKey| sheet_name(&material_of(s, steps.iter(), key), key);
        let others = keys[1..].iter().map(|key| (key.clone(), named(key)));
        self.others_moved(s, &mut view, others);
        let read = |key: &SheetKey| {
            let ticks = engine::sheet(s, key).jobs;
            (key.clone(), ticks, engine::known(s, key))
        };
        let read: Vec<_> = keys.iter().map(read).collect();
        let known: Vec<_> = read.iter().map(|(.., known)| known.clone()).collect();
        let revisions = (
            st.id(),
            st.revision(),
            s.profiles.revision(),
            s.materials_revision(),
            view.now.distance_mm.to_bits(),
        );
        let at = (revisions, read);
        if !self.lies.as_ref().is_some_and(|(k, _)| same_lies(k, &at)) {
            // The box says itself what does not count any more.
            let found = around::found(s, st).map(|all| Found {
                moved: false,
                ..all
            });
            self.lies = found.map(|all| (at, Arc::new(Lies::of(s, st, &keys, all))));
        }
        view.lies = self.lies.as_ref().map(|(_, lies)| Arc::clone(lies));
        view.unread = view.lies.as_ref().is_some_and(|l| l.all.unread);
        for (i, known) in known.iter().enumerate() {
            let Some(known) = known else { continue };
            let Some((_, drawn)) = self.drawn.iter().find(|(of, _)| Arc::ptr_eq(of, known)) else {
                view.unread = true;
                continue;
            };
            // Of another sheet only what a warning is about.
            let own = i == 0;
            let lies = view.lies.as_ref().and_then(|l| l.each.get(i));
            if own || lies.is_some_and(|(.., f)| !f.too_near.is_empty() || !f.weeding.is_empty()) {
                view.drawn.push((Arc::clone(drawn), own));
            }
        }
        View { sheet: Ok(view) }
    }

    /// What the box shows of the sheet `key`, without how a design lies to it.
    /// Quick, as [`Self::view`].
    pub(in crate::ui) fn sheet_view(&self, s: &Session, key: SheetKey, several: bool) -> SheetView {
        let now = engine::sheet(s, &key);
        let machine = s.machines.get(&key.machine);
        let nothing = |(of, at): &(SheetKey, Arc<CutLog>)| {
            now.on && *of == key && Arc::ptr_eq(at, &s.cut_log())
        };
        SheetView {
            machine: machine.map_or_else(String::new, |m| m.name.clone()),
            several,
            drawn: Vec::new(),
            lies: None,
            unread: false,
            failed: false,
            looking: self.picker.as_ref().is_some_and(|p| !p.shows()),
            nothing: self.nothing.as_ref().is_some_and(nothing),
            not_looked: self.not_looked.as_ref() == Some(&key),
            moved: self.was_lined_up(s, &key),
            others_moved: Vec::new(),
            untold: self
                .untold(&now, &key)
                .then(|| key.clone())
                .into_iter()
                .collect(),
            now,
            key,
        }
    }

    /// The person has to know that the sheet `key` was unticked.
    fn was_lined_up(&self, s: &Session, key: &SheetKey) -> bool {
        let now = engine::sheet(s, key);
        now.on && (now.moved || self.is_told(key, &now.jobs))
    }

    /// It was told that `key` was unticked, and `jobs` are its ticks since.
    fn is_told(&self, key: &SheetKey, jobs: &[String]) -> bool {
        let mut told = self.lined_up.iter();
        told.any(|(of, then)| of == key && then == jobs)
    }

    /// Tells `view` which of the `others`, with their names, were unticked too.
    pub(in crate::ui) fn others_moved(
        &self,
        s: &Session,
        view: &mut SheetView,
        others: impl Iterator<Item = (SheetKey, String)>,
    ) {
        for (key, name) in others.filter(|(key, _)| self.was_lined_up(s, key)) {
            view.others_moved.push(name);
            if self.untold(&engine::sheet(s, &key), &key) {
                view.untold.push(key);
            }
        }
    }

    /// The sheet `key`, which is as `now`, still has its old ticks in the file,
    /// and they can be told and forgotten now.
    fn untold(&self, now: &Sheet, key: &SheetKey) -> bool {
        !self.behind && now.on && now.moved && !self.not_saved.iter().any(|(of, _)| of == key)
    }

    /// The note about a mat goes once the ticks of its sheet change.
    fn follow_lined_up(&mut self, s: &Session) {
        self.lined_up.retain(|(key, then)| {
            let now = engine::sheet(s, key);
            now.on && now.jobs == *then
        });
        self.not_saved.retain(|(_, then)| s.machines == *then);
    }

    /// The person saw that `sheets` were unticked: now the old ticks go from the
    /// machines file, so it is said once and not at each start. `lined_up` keeps
    /// the note until then.
    fn told_moved(&mut self, s: &mut Session, sheets: &[SheetKey]) {
        for key in sheets {
            let now = engine::sheet(s, key);
            if !self.untold(&now, key) {
                continue;
            }
            if engine::forget_moved(s, key).is_err() {
                // They count no more all the same.
                self.not_saved.push((key.clone(), s.machines.clone()));
            } else {
                self.lined_up.retain(|(of, _)| of != key);
                self.lined_up.push((key.clone(), now.jobs));
            }
        }
    }

    /// Paints the earlier cuts of `view` on a mat of the colour `mat`.
    pub(in crate::ui) fn paint(
        &mut self,
        painter: &egui::Painter,
        at: &CanvasView,
        mat: [u8; 3],
        view: &View,
    ) {
        for (drawn, own) in view.drawn() {
            let fill = own.then_some(&mut self.painted);
            paint(painter, at, mat, drawn, fill);
        }
    }
}

impl Lies {
    /// `keys` as [`engine::sheets`] has them, `all` as [`around::found`].
    fn of(s: &Session, st: &DocState, keys: &[SheetKey], all: Found) -> Self {
        let mut each = around::found_on_each(s, st);
        let name =
            |key: &SheetKey| sheet_name(&material_of(s, st.document.job.steps.iter(), key), key);
        let one = |key: &SheetKey| {
            let i = each.iter().position(|(k, _)| k == key)?;
            let (key, found) = each.swap_remove(i);
            let name = name(&key);
            Some((key, name, found))
        };
        Self {
            each: keys.iter().filter_map(one).collect(),
            all: Arc::new(all),
            elsewhere: around::cut_elsewhere(s, st),
            by_object: ByObject::of(s, st).map(Arc::new),
        }
    }

    /// What there is to say of what is read, each once. What is about another
    /// sheet than that of the active step names it.
    fn said<'a>(&self, name: impl Fn(ObjectId) -> Option<&'a str>) -> Vec<String> {
        let mut told: Vec<&String> = Vec::new();
        let mut all = Vec::new();
        for (i, (_, sheet, found)) in self.each.iter().enumerate() {
            let new = found.missing.iter().filter(|why| !told.contains(why));
            let new: Vec<&String> = new.collect();
            let found = Found {
                unread: false,
                moved: false,
                missing: new.iter().map(|why| why.to_string()).collect(),
                ..found.clone()
            };
            told.extend(new);
            all.extend(found.said(&name).into_iter().map(|said| match i {
                0 => said,
                _ => on_the_sheet(sheet, &said),
            }));
        }
        all
    }
}

/// What the window shows of the earlier cuts of a design.
#[derive(Debug, Clone)]
pub struct View {
    /// The sheet of the active step, or why there is none.
    pub sheet: Result<SheetView, String>,
}

#[derive(Debug, Clone)]
pub struct SheetView {
    pub key: SheetKey,
    pub now: Sheet,
    pub machine: String,
    /// The design is cut from other sheets too.
    pub several: bool,
    /// The earlier cuts of its own (`true`) and those of another sheet that
    /// something of the design is too near to.
    drawn: Vec<(Arc<Drawn>, bool)>,
    /// How the design lies to those of all its sheets.
    lies: Option<Arc<Lies>>,
    /// Something ticked is not read or ready to be drawn yet, on any of its
    /// sheets.
    pub unread: bool,
    failed: bool,
    looking: bool,
    /// There is no job to pick.
    nothing: bool,
    /// Nobody knows whether there is one.
    not_looked: bool,
    /// Its mat was lined up again, so it was unticked ([`engine::MOVED`]).
    moved: bool,
    /// The names of the other sheets with the same.
    others_moved: Vec<String>,
    /// Those of all these that still have the old ticks in the machines file.
    untold: Vec<SheetKey>,
}

impl SheetView {
    /// The notes about a mat that was lined up again.
    fn lined_up_again(&self) -> impl Iterator<Item = String> {
        let own = self.moved.then(|| engine::MOVED.to_string());
        let others = self.others_moved.iter();
        own.into_iter()
            .chain(others.map(|name| on_the_sheet(name, engine::MOVED)))
    }
}

impl View {
    fn drawn(&self) -> &[(Arc<Drawn>, bool)] {
        self.sheet.as_ref().map_or(&[], |s| &s.drawn)
    }

    fn lies(&self) -> Option<&Lies> {
        self.sheet.as_ref().ok()?.lies.as_deref()
    }

    /// The objects that lie on an earlier cut or too near to one.
    pub fn too_near(&self) -> &[ObjectId] {
        self.lies().map_or(&[], |l| &l.all.too_near)
    }

    /// How the design lies to the earlier cuts.
    pub fn found(&self) -> Option<Arc<Found>> {
        self.lies().map(|l| Arc::clone(&l.all))
    }

    /// What a preview needs to go around the earlier cuts; `None` while there
    /// are none.
    pub(in crate::ui) fn by_object(&self) -> Option<&Arc<ByObject>> {
        self.lies()?.by_object.as_ref()
    }

    /// What Prepare says over its canvas, a line each.
    pub fn note(&self) -> Option<String> {
        let sheet = self.sheet.as_ref().ok()?;
        let mut lines: Vec<String> = sheet.lined_up_again().collect();
        if let Some(lies) = &sheet.lies {
            if !lies.all.too_near.is_empty() {
                lines.push(ON_ONE.to_string());
            }
            lines.extend(lies.all.of_weeding());
            if !lies.all.missing.is_empty() {
                lines.push(missing_note(lies.all.missing.len()));
            }
        }
        if sheet.unread {
            lines.push(if sheet.failed { NOT_READ_NOTE } else { READING }.to_string());
        }
        (!lines.is_empty()).then(|| lines.join("\n"))
    }
}

// ---------------------------------------------------------------- the mat

/// Earlier cuts ready to be drawn.
#[derive(Debug)]
pub(in crate::ui) struct Drawn {
    lines: Vec<(Rect, Vec<Point>)>,
    fill: Option<MaterialFill>,
}

impl Drawn {
    pub fn of(ghosts: &Ghosts) -> Self {
        // As much as a frame can take. What is too much has its lines only.
        let mut budget = FillBudget {
            points: 400_000,
            looks: 10_000_000,
            quads: 200_000,
        };
        let closed = |r: &&Vec<Point>| r.len() > 3 && r.first() == r.last();
        let rings: Vec<&[Point]> = (ghosts.rings.iter())
            .filter(closed)
            .map(|r| &r[..r.len() - 1])
            .collect();
        let mesh = canvas::mm_fill_mesh(&(FillRule::EvenOdd, rings), &mut budget);
        let bounds = |ring: &Vec<Point>| {
            let first = ring.first().map(|p| Rect::from_points(*p, *p))?;
            let all = ring.iter().fold(first, |b, p| b.union_pt(*p));
            Some((all, ring.clone()))
        };
        Self {
            lines: ghosts.rings.iter().filter_map(bounds).collect(),
            fill: mesh
                .filter(|m| !m.vertices.is_empty())
                .map(|mesh| MaterialFill {
                    rgb: [0; 3],
                    alpha: FILL_ALPHA,
                    bounds: canvas::mesh_bounds(&mesh),
                    mesh: Arc::new(mesh),
                    place: kurbo::Affine::IDENTITY,
                }),
        }
    }
}

/// How strong the inside of an earlier cut is.
const FILL_ALPHA: f32 = 0.12;
/// A point nearer to the last one than this is not drawn, in points.
const SKIP: f32 = 0.4;

/// The grey of an earlier cut on a mat of the colour `mat`: that of what is
/// written on the mat, a bit fainter where it stays readable.
pub fn ghost_ink(mat: [u8; 3]) -> Color32 {
    let ink = canvas::mat_dim(mat);
    let ink = [ink.r(), ink.g(), ink.b()];
    let mix = |i: usize| (f32::from(ink[i]) * 0.8 + f32::from(mat[i]) * 0.2).round() as u8;
    let fainter = [mix(0), mix(1), mix(2)];
    canvas::rgb(match colour::contrast_ratio(fainter, mat) >= 3.0 {
        true => fainter,
        false => ink,
    })
}

/// Paints `drawn` in grey: nothing to pick, only to see. It takes no pointer.
/// Without `painted` only its lines, for what is on another sheet.
pub(in crate::ui) fn paint(
    painter: &egui::Painter,
    at: &CanvasView,
    mat: [u8; 3],
    drawn: &Drawn,
    painted: Option<&mut PaintedFills>,
) {
    let ink = ghost_ink(mat);
    if let (Some(fill), Some(painted)) = (&drawn.fill, painted) {
        let fill = MaterialFill {
            rgb: [ink.r(), ink.g(), ink.b()],
            ..fill.clone()
        };
        canvas::draw_material_fills(painter, at, &[fill], painted);
    }
    let stroke = Stroke::new(1.25, ink);
    for (bounds, ring) in &drawn.lines {
        let on_screen = at.rect_to_screen(*bounds).expand(stroke.width);
        if !painter.clip_rect().intersects(on_screen) {
            continue;
        }
        let mut points: Vec<Pos2> = Vec::new();
        for (i, p) in ring.iter().enumerate() {
            let p = at.mm_to_screen(*p);
            let far = points.last().is_none_or(|l| l.distance(p) >= SKIP);
            if far || i + 1 == ring.len() {
                points.push(p);
            }
        }
        let closed = ring.len() > 2 && ring.first() == ring.last();
        painter.add(super::lines::line(points, closed, stroke));
    }
}

/// Marks what is too near to an earlier cut, where `place` has it.
pub(in crate::ui) fn mark_too_near(
    painter: &egui::Painter,
    snap: &Snapshot,
    at: &CanvasView,
    warn: Color32,
    place: impl Fn(u64) -> Option<kurbo::Affine>,
) {
    for id in snap.earlier.too_near() {
        let object = snap.object(id.0);
        let Some(b) = object.and_then(super::prepare::ObjView::arrange_bounds) else {
            continue;
        };
        let b = place(id.0).map_or(b, |place| place.transform_rect_bbox(b));
        canvas::mark_box(painter, at.rect_to_screen(b), warn);
    }
}

/// What the canvas of Layout says while the job cuts something elsewhere than
/// Layout has it, since the earlier cuts are where they are on the sheet.
pub(in crate::ui) fn lies_elsewhere(snap: &Snapshot) -> Option<&'static str> {
    let ghosts = snap
        .earlier
        .drawn()
        .iter()
        .any(|(d, _)| !d.lines.is_empty());
    match snap.earlier.lies().filter(|_| ghosts)?.elsewhere? {
        Mirror::Layout => Some(MIRRORED),
        Mirror::EachGroup => Some(MIRRORED_GROUPS),
        Mirror::Off => None,
    }
}

// ---------------------------------------------------------------- the box

/// The box under Material: the tick, and while it is on the ticked jobs, the
/// distance and what is to say.
pub(in crate::ui) fn rows(ui: &mut Ui, snap: &Snapshot, t: &Tokens, actions: &mut Vec<Action>) {
    let sheet = match &snap.earlier.sheet {
        Ok(sheet) => sheet,
        Err(why) => {
            blocks::switch_row(ui, TICK, TICK_CARD, false, Some(why));
            return;
        }
    };
    let place = Place::of(snap, sheet);
    let about = About {
        sheet,
        place: &place,
        why: None,
    };
    let mut asks = Vec::new();
    let which = |ui: &mut Ui| which_sheet(ui, t, &place);
    let below = |ui: &mut Ui| warnings(ui, snap, sheet, t, actions);
    box_ui(ui, t, &about, &mut asks, which, below);
    actions.extend(asks.into_iter().map(Action::Earlier));
}

/// What [`box_ui`] is about.
pub(in crate::ui) struct About<'a> {
    pub sheet: &'a SheetView,
    pub place: &'a Place,
    /// Why nothing of it can be changed now.
    pub why: Option<&'a str>,
}

/// The box: the tick, and while it is on the ticked jobs, the distance and
/// "New sheet". `which` says which of several sheets it is about, and `below`
/// adds what there is to say.
pub(in crate::ui) fn box_ui(
    ui: &mut Ui,
    t: &Tokens,
    about: &About<'_>,
    asks: &mut Vec<Ask>,
    which: impl FnOnce(&mut Ui),
    below: impl FnOnce(&mut Ui),
) {
    let About { sheet, place, why } = *about;
    if !sheet.now.on {
        if blocks::switch_row(ui, TICK, TICK_CARD, false, why).clicked() {
            asks.push(Ask::Switch(Box::new(place.clone()), true));
        }
        return;
    }
    ui.add_space(metrics::SPACE_4);
    egui::Frame::new()
        .fill(t.accent_layout.gamma_multiply(0.08))
        .stroke(Stroke::new(metrics::HAIRLINE, t.accent_layout))
        .corner_radius(t.radius)
        .inner_margin(egui::Margin::symmetric(
            metrics::SPACE_4 as i8,
            metrics::SPACE_4 as i8,
        ))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if blocks::switch_row(ui, TICK, TICK_CARD, true, why).clicked() {
                asks.push(Ask::Switch(Box::new(place.clone()), false));
            }
            // Under the words of the tick.
            let indent = metrics::CONTROL + metrics::SPACE_4;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(indent);
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - metrics::SPACE_4);
                    if sheet.several {
                        which(ui);
                    }
                    settings(ui, about, t, asks);
                    below(ui);
                });
            });
        });
    ui.add_space(metrics::SPACE_4);
}

/// Which of the sheets of the design the box speaks about.
fn which_sheet(ui: &mut Ui, t: &Tokens, place: &Place) {
    let what = format!("Sheet: {}", place.sheet());
    let hint = "The sheet of the step you work on. Pick another step to see its sheet.\nThis design is cut from more than one sheet, and each has its own ticks.";
    line(ui, |ui| {
        square(ui, t, &place.key);
        let text = RichText::new(&what).color(t.text_dim);
        let r = ui.add(egui::Label::new(text).selectable(false).truncate());
        card(&r, &what, hint, None, false);
    });
}

/// The square in the colour of the sheet `key`, when it has one.
pub(in crate::ui) fn square(ui: &mut Ui, t: &Tokens, key: &SheetKey) {
    if let Some(c) = key.colour {
        let size = egui::Vec2::splat(metrics::MARKER_W);
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        super::jobs::panel::paint_square(ui, t, c, rect);
        ui.add_space(metrics::SPACE_4);
    }
}

/// A row as high as the others of the panel.
pub(in crate::ui) fn line<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let size = vec2(ui.available_width(), metrics::ROW);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_size(size);
        add(ui)
    })
    .inner
}

/// A row with `text` at the left and what `end` adds at its right end.
fn row<R>(ui: &mut Ui, text: &str, ink: Color32, end: impl FnOnce(&mut Ui) -> R) -> R {
    line(ui, |ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let r = end(ui);
            ui.add_space(metrics::SPACE_4);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let text = RichText::new(text).color(ink);
                ui.add(egui::Label::new(text).selectable(false).truncate());
            });
            r
        })
        .inner
    })
}

fn settings(ui: &mut Ui, about: &About<'_>, t: &Tokens, asks: &mut Vec<Ask>) {
    let About {
        sheet,
        place,
        why: blocked,
    } = *about;
    let says = match () {
        () if sheet.looking => LOOKING.to_string(),
        () if sheet.unread && !sheet.failed => READING.to_string(),
        () => on_this_sheet(sheet.now.jobs.len()),
    };
    let why = (sheet.nothing && sheet.now.jobs.is_empty()).then(|| place.nothing());
    let picked = row(ui, &says, t.text, |ui| {
        let why = blocked.or(why.as_deref());
        let r = ui.add_enabled(why.is_none(), egui::Button::new(PICK));
        card(&r, PICK, PICK_CARD, why, false);
        r.clicked()
    });
    if picked {
        asks.push(Ask::Pick(Box::new(place.clone())));
    }
    let mut seen = true;
    for note in sheet.lined_up_again() {
        let at = blocks::note(ui, &note, t.warn_text).rect;
        seen &= ui.is_rect_visible(at);
        ui.add_space(metrics::SPACE_4);
    }
    if seen && !sheet.untold.is_empty() {
        asks.push(Ask::Told(sheet.untold.clone()));
    }
    if let Some(why) = &why {
        blocks::note(ui, why, t.text_dim);
    }
    if sheet.not_looked {
        blocks::note(ui, NOT_LOOKED, t.warn_text);
    }
    if sheet.unread && sheet.failed {
        blocks::note(ui, NOT_READ, t.warn_text);
    }
    let mut mm = sheet.now.distance_mm;
    let mut changed = false;
    line(ui, |ui| {
        let field = Field::length().range(*GAP_MM.start(), *GAP_MM.end());
        let spec = calc::Number::new(field).unit("mm");
        let row = ui.max_rect();
        // Painted: the field has its name for a screen reader.
        let font = egui::TextStyle::Body.resolve(ui.style());
        let (p, at) = (ui.painter(), row.left_center());
        blocks::one_line(
            p,
            DISTANCE,
            font.clone(),
            t.text,
            at,
            row.width(),
            Align::Min,
        );
        let unit = p.layout_no_wrap(spec.unit.into(), font, t.text).size().x;
        let used = spec.width + metrics::SPACE_4 + unit;
        ui.add_space((ui.available_width() - used).max(0.0));
        let (r, typed) = calc::number(
            ui,
            "flatcraft-earlier-gap",
            blocked.is_none(),
            &mut mm,
            &spec,
        );
        set_name(ui, &r, DISTANCE);
        card(&r, DISTANCE, DISTANCE_CARD, blocked, false);
        changed = typed;
    });
    if changed {
        asks.push(Ask::Distance(sheet.key.clone(), mm));
    }
    let empty = sheet.now.jobs.is_empty() && !sheet.moved;
    let nothing = blocked.or(empty.then_some(NEW_SHEET_WHY));
    let fresh = line(ui, |ui| {
        let r = ui.add_enabled(nothing.is_none(), egui::Button::new(NEW_SHEET));
        let what = match sheet.several {
            true => crate::ui::groups::with_note(
                NEW_SHEET_CARD,
                &format!(" Only this one: {}.", place.sheet()),
            ),
            false => NEW_SHEET_CARD.to_string(),
        };
        card(&r, NEW_SHEET, &what, nothing, false);
        r.clicked()
    });
    if fresh {
        asks.push(Ask::NewSheet(sheet.key.clone()));
    }
}

/// What lies on an earlier cut, and which ticked job has no outline.
fn warnings(
    ui: &mut Ui,
    snap: &Snapshot,
    sheet: &SheetView,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let Some(lies) = &sheet.lies else {
        return;
    };
    let name = |id: ObjectId| snap.object(id.0).map(|o| o.name.as_str());
    let (found, said) = (&lies.all, lies.said(name));
    for text in said.iter().take(MOST_LINES) {
        blocks::note(ui, text, t.warn_text);
        ui.add_space(metrics::SPACE_4);
    }
    if said.len() > MOST_LINES {
        let more = format!("And {} more.", said.len() - MOST_LINES);
        let r = blocks::note(ui, &more, t.warn_text);
        let others = crate::ui::groups::kept(&said[MOST_LINES..].join("\n"));
        card(&r, &more, &others, None, false);
        ui.add_space(metrics::SPACE_4);
    }
    if !found.too_near.is_empty() || !found.weeding.is_empty() {
        line(ui, |ui| {
            let r = ui.button(MOVE_CLEAR);
            card(&r, MOVE_CLEAR, MOVE_CLEAR_CARD, None, false);
            if r.clicked() {
                actions.push(Action::run(snap.doc_id, PLACE, json!({})));
            }
        });
    }
}

// ---------------------------------------------------------------- the app

impl FlatCraftApp {
    /// In every frame, before anything asks how the design lies to the
    /// earlier cuts: takes what the threads read, and has them read what is
    /// ticked now.
    pub(crate) fn pump_earlier(&mut self, ctx: &egui::Context) {
        self.tell_not_ticked();
        self.set_used_ticks(ctx);
        let until = self.frame_deadline();
        self.ui.earlier.behind = super::notices_behind(&self.ui);
        let e = &mut self.ui.earlier;
        e.follow_lined_up(&lock(&self.session));
        if ctx.input(|i| {
            let back = |e: &egui::Event| matches!(e, egui::Event::WindowFocused(true));
            i.raw.events.iter().any(back)
        }) {
            e.again = true;
        }
        // What was read may be old by now: then the next round reads again.
        for _ in 0..2 {
            if e.reading.is_none() {
                if std::mem::take(&mut e.again) {
                    e.failed = false;
                    let left = around::left_behind(&lock(&self.session));
                    if let Some(at) = left {
                        // The machines file changes with it, and the next
                        // frame reads what is ticked then.
                        let (ctx, session) = (ctx.clone(), self.session.clone());
                        let _ = (e.worker.0)(Box::new(move || {
                            if around::take_in_left(&session, &at) {
                                ctx.request_repaint();
                            }
                        }));
                    }
                    let reading = Reading::of(&lock(&self.session), true);
                    e.read(ctx, reading);
                } else if !e.failed {
                    let reading = Reading::of(&lock(&self.session), false);
                    e.read(ctx, reading);
                }
            }
            match Task::take(&mut e.reading, until) {
                Some(Ok(read)) => around::hand_in(&mut lock(&self.session), read),
                Some(Err(())) => e.failed = true,
                None => break,
            }
        }
        e.prepare_drawings(ctx, &self.session, until);
        if let Some(picker) = &mut e.picker {
            // Nothing waits for a thread while it holds the session.
            let (look, log) = {
                let mut s = lock(&self.session);
                s.follow_tools();
                (engine::Look::at(&s, picker.place.key.clone()), s.cut_log())
            };
            picker.follow(look, &log, &e.worker, ctx, until);
            if picker.could_not_look() {
                e.not_looked = Some(picker.place.key.clone());
                e.picker = None;
            } else if picker.finds_nothing() {
                e.nothing = Some((picker.place.key.clone(), log));
                e.picker = None;
            }
        }
        // The design moves once it is known what it moves away from.
        if let Some(doc_id) = e.place
            && e.reading.is_none()
        {
            let (active, unread) = {
                let s = lock(&self.session);
                (s.doc().id() == doc_id, !Reading::of(&s, false).is_empty())
            };
            if !active || e.failed || !unread {
                e.place = None;
            }
            if active && !unread {
                self.run_on(doc_id, PLACE, json!({}));
            } else if active && !e.failed {
                ctx.request_repaint();
            }
        }
    }

    /// Ticks what "Use" asked for, as soon as a thread read what it needs.
    fn set_used_ticks(&mut self, ctx: &egui::Context) {
        let until = self.frame_deadline();
        let Some(mut using) = self.ui.earlier.using.take() else {
            return;
        };
        for _ in 0..2 {
            let look = {
                let mut s = lock(&self.session);
                s.follow_tools();
                engine::Look::at(&s, using.key.clone())
            };
            // A job that ended since is ticked too.
            if using.task.is_none() || look.sheet.jobs != using.ticks.live {
                using.ticks.live.clone_from(&look.sheet.jobs);
                let ids = using.ticks.ids();
                let worker = &self.ui.earlier.worker;
                using.task = Task::start(worker, ctx, move || look.pick(&ids));
            }
            let Some(picked) = Task::take(&mut using.task, until) else {
                if using.task.is_some() {
                    self.ui.earlier.using = Some(using);
                    return;
                }
                break;
            };
            let Ok(picked) = picked else { break };
            let mut s = lock(&self.session);
            s.follow_tools();
            if engine::sheet(&s, &using.key).jobs != using.ticks.live {
                continue;
            }
            let set = engine::set_jobs(&mut s, picked);
            drop(s);
            match set {
                Ok(()) => self.ui.earlier.place = using.doc_id,
                Err(why) => self.toast(Toast::error(why)),
            }
            return;
        }
        self.toast(Toast::error(
            "The jobs could not be ticked. Nothing changed. Try again in a moment.",
        ));
    }

    pub(in crate::ui) fn earlier_ask(&mut self, ctx: &egui::Context, ask: Ask) {
        let mut s = lock(&self.session);
        if let Ask::Told(sheets) = &ask {
            self.ui.earlier.told_moved(&mut s, sheets);
        }
        if let Ask::NewSheet(key) = &ask {
            self.ui.earlier.lined_up.retain(|(of, _)| of != key);
        }
        let done = match &ask {
            Ask::Switch(place, on) => engine::set(&mut s, &place.key, *on),
            Ask::Distance(key, mm) => engine::set_distance(&mut s, key, *mm),
            Ask::NewSheet(key) => engine::new_sheet(&mut s, key),
            Ask::Pick(_) | Ask::Told(_) => Ok(()),
        };
        let place = match ask {
            Ask::Switch(place, true) if engine::sheet(&s, &place.key).jobs.is_empty() => {
                Some(place)
            }
            Ask::Pick(place) => Some(place),
            _ => None,
        };
        let doc_id = s.doc().id();
        drop(s);
        match (done, place) {
            (Err(why), _) => self.toast(Toast::error(why)),
            (Ok(()), Some(place)) => {
                let doc_id = (!place.of_list).then_some(doc_id);
                let e = &mut self.ui.earlier;
                e.again = true;
                e.not_looked = None;
                e.picker = Some(pick::Picker::new(*place, doc_id));
            }
            _ => {}
        }
        ctx.request_repaint();
    }

    /// The picker, over the window.
    pub(in crate::ui) fn earlier_picker(&mut self, ctx: &egui::Context) {
        let tz = jiff::tz::TimeZone::system();
        let now = jiff::Timestamp::try_from((self.wall_clock)()).unwrap_or_default();
        let e = &mut self.ui.earlier;
        let Some(picker) = &mut e.picker else {
            return;
        };
        match picker.show(ctx, &self.tokens, &self.config_dir, (now, &tz)) {
            Some(pick::Answer::Cancel) => e.picker = None,
            Some(pick::Answer::Use) => {
                e.using = Some(Using {
                    ticks: picker.ticks.clone(),
                    key: picker.place.key.clone(),
                    doc_id: picker.doc_id,
                    task: None,
                });
                e.picker = None;
                ctx.request_repaint();
            }
            None => {}
        }
    }

    /// Says how [`PLACE`] ended.
    pub(in crate::ui) fn placed_next(&mut self, doc_id: u64, reply: &Value) {
        let missing: Vec<&str> = (reply["earlier_cuts"]["missing"].as_array())
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let missing = (!missing.is_empty()).then(|| {
            let these = missing.join(" ");
            format!("I do not know where a ticked job was cut, so look at the mat. {these}")
        });
        let toast = match reply["placed"].as_str() {
            Some("moved") => {
                let s = lock(&self.session);
                let revision = s.doc_index(doc_id).ok().map(|i| s.docs[i].revision());
                drop(s);
                let toast = match missing {
                    Some(why) => Toast::warning(MOVED).with_detail(why),
                    None => Toast::info(MOVED),
                };
                match revision {
                    Some(revision) => toast.with_action(ToastAction::Undo {
                        doc_id,
                        revision,
                        card: UNDO_CARD,
                    }),
                    None => toast,
                }
            }
            Some("no_room") => {
                let try_this = match missing {
                    Some(why) => format!("{NO_ROOM_TRY} {why}"),
                    None => NO_ROOM_TRY.to_string(),
                };
                Toast::warning(NO_ROOM).with_detail(try_this)
            }
            // The box says what is missing.
            _ => return,
        };
        self.toast(toast);
    }

    /// Says once that a job that ended could not be ticked.
    fn tell_not_ticked(&mut self) {
        let runner = Arc::clone(&lock(&self.session).jobs);
        let at = Some(runner.revision());
        let told = &mut self.ui.earlier.told;
        if told.1 == at {
            return;
        }
        told.1 = at;
        let mut toasts = Vec::new();
        for job in runner.jobs() {
            if let Some(why) = job.not_ticked
                && !told.0.contains(&job.id)
            {
                told.0.push(job.id);
                toasts.push(Toast::warning(job.name).with_detail(why).sticky());
            }
        }
        for toast in toasts {
            self.toast(toast);
        }
    }
}

impl EarlierUi {
    fn read(&mut self, ctx: &egui::Context, reading: Reading) {
        if reading.is_empty() {
            return;
        }
        self.reading = Task::start(&self.worker, ctx, move || reading.read());
        self.failed = self.reading.is_none();
    }

    /// Has a thread prepare what was read of the sheets of the active design
    /// and is not ready to be drawn, whoever read it.
    fn prepare_drawings(
        &mut self,
        ctx: &egui::Context,
        session: &crate::ui::SharedSession,
        until: Instant,
    ) {
        let (known, all_read) = {
            let s = lock(session);
            let keys = engine::sheets(&s).unwrap_or_default();
            let keys = keys.iter().filter(|key| engine::sheet(&s, key).on);
            let known: Vec<_> = keys.filter_map(|key| engine::known(&s, key)).collect();
            (known, Reading::of(&s, false).is_empty())
        };
        for _ in 0..2 {
            match Task::take(&mut self.drawing, until) {
                Some(Ok(ready)) => self.drawn.extend(ready),
                Some(Err(())) => self.failed = true,
                None => {}
            }
            (self.drawn).retain(|(of, _)| known.iter().any(|k| Arc::ptr_eq(of, k)));
            let ready = |k: &&Arc<Known>| self.drawn.iter().any(|(of, _)| Arc::ptr_eq(of, k));
            let new: Vec<_> = known.iter().filter(|k| !ready(k)).cloned().collect();
            if new.is_empty() {
                // Nothing that failed is needed any more.
                self.failed &= !all_read;
                return;
            }
            if self.failed || self.drawing.is_some() {
                return;
            }
            let draw = move || {
                let one = |k: Arc<Known>| (Arc::clone(&k), Arc::new(Drawn::of(&k.ghosts)));
                new.into_iter().map(one).collect()
            };
            self.drawing = Task::start(&self.worker, ctx, draw);
            self.failed = self.drawing.is_none();
        }
        // Quick work is ready in the frame that asked.
        if let Some(Ok(ready)) = Task::take(&mut self.drawing, until) {
            self.drawn.extend(ready);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The grey reads on every mat colour: 3 to 1, as a line has to.
    #[test]
    fn the_grey_reads_on_every_mat() {
        let steps = [0u8, 51, 102, 128, 153, 204, 255];
        for r in steps {
            for g in steps {
                for b in steps {
                    let ink = ghost_ink([r, g, b]);
                    let ink = [ink.r(), ink.g(), ink.b()];
                    let ratio = colour::contrast_ratio(ink, [r, g, b]);
                    assert!(ratio >= 3.0, "{r} {g} {b}: {ratio}");
                }
            }
        }
    }
}
