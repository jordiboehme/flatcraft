//! What the Layout canvas draws of each object: the document's cut
//! geometry (`Session::current_cut_geometry`), so merged and visible
//! outlines, outlined strokes and dropped slivers look as they will be
//! cut.
//!
//! The geometry is never built in a frame. When the document's cache does
//! not fit the document any more, a worker builds it from an input taken
//! under the lock (seeded with the cache, so unchanged objects are not
//! cut again) and the result goes back into the cache. Meanwhile the
//! canvas keeps the geometry it showed: an object that only moved since
//! is drawn with its old pieces moved along, a changed one with its plain
//! shape. Clicks never read this: they hit the objects' own shapes (see
//! `canvas::hit_test`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use flatcraft_core::document::{CutOptions, KeepMode};
use flatcraft_core::geometry::CutPath;
use flatcraft_core::transform::Transform;
use flatcraft_engine::cutgeom::{CutGeometry, CutPiece, StyledLine};
use flatcraft_engine::job::{JobInput, JobObject};
use flatcraft_engine::line_styles::RingStyles;
use flatcraft_engine::offset::links::{self, OutlineCut};

use super::prepare::ObjView;

/// Builds the cut geometry of an input on the worker, or gives `None`
/// when its stop flag (the second argument) says so; tests replace it.
pub type GeomBuilder =
    Arc<dyn Fn(&JobInput, &dyn Fn() -> bool) -> Option<Arc<CutGeometry>> + Send + Sync>;

/// What a build is for: the document, its revision, the profiles'
/// revision and the material data's revision (`MaterialsState::revision`:
/// an edit of an own material); the plotter and the material are part of
/// the document.
pub type GeomKey = (u64, u64, u64, u64);

/// The tolerance of the drawn polylines, mm (the pieces are flattened at
/// the plotter's tolerance already; this only flattens what is left).
const DRAW_TOLERANCE_MM: f64 = 0.02;

/// An object as its cut geometry was built for it. The geometry `Arc` is
/// held, so its address cannot be reused while it is compared.
#[derive(Debug, Clone)]
struct Placed {
    geometry: Arc<Vec<CutPath>>,
    transform: Transform,
    local_bounds: kurbo::Rect,
    cut: CutOptions,
    visible: bool,
    /// Whether it is cut (`ObjView::is_cut`, the job's derived value).
    is_cut: bool,
    keep: KeepMode,
    line_styles: Option<Arc<RingStyles>>,
}

impl Placed {
    fn of_view(o: &ObjView) -> Self {
        Self {
            geometry: o.geometry.clone(),
            transform: o.transform,
            local_bounds: o.local_bounds,
            cut: o.cut,
            visible: o.visible,
            is_cut: o.is_cut(),
            keep: o.keep,
            line_styles: o.line_styles.clone(),
        }
    }

    fn of_job(o: &JobObject) -> Self {
        Self {
            geometry: o.geometry.clone(),
            transform: o.transform,
            local_bounds: o.local_bounds,
            cut: o.cut,
            visible: o.visible,
            is_cut: o.cut_enabled,
            keep: o.keep,
            line_styles: o.line_styles.clone(),
        }
    }

    /// How `o` was moved, turned, scaled or mirrored since the build, as
    /// the affine from its old place to its new one, if nothing else of
    /// it changed. The old pieces under it are close to the new ones (a
    /// scaled outlined stroke keeps its old width) until the build lands.
    fn moved(&self, o: &ObjView) -> Option<kurbo::Affine> {
        let same = Arc::ptr_eq(&self.geometry, &o.geometry)
            && self.local_bounds == o.local_bounds
            && self.cut == o.cut
            && self.visible == o.visible
            && self.is_cut == o.is_cut()
            && self.keep == o.keep
            && self.line_styles == o.line_styles;
        if !same {
            return None;
        }
        if self.transform == o.transform {
            return Some(kurbo::Affine::IDENTITY);
        }
        let old = self.transform.affine(self.local_bounds);
        // A flat transform (scale 0) has no way back.
        (old.determinant().abs() > 1e-12)
            .then(|| o.transform.affine(o.local_bounds) * old.inverse())
    }
}

/// True if two affines place every point within a micrometre of each
/// other on a mat (up to 2 m from its origin).
fn same_affine(a: kurbo::Affine, b: kurbo::Affine) -> bool {
    let (a, b) = (a.as_coeffs(), b.as_coeffs());
    a[..4]
        .iter()
        .zip(&b[..4])
        .all(|(x, y)| (x - y).abs() < 1e-9)
        && a[4..]
            .iter()
            .zip(&b[4..])
            .all(|(x, y)| (x - y).abs() < 1e-6)
}

/// One cut piece as drawn: a polyline in mat mm.
#[derive(Debug, Clone, PartialEq)]
pub struct PieceLine {
    pub points: Vec<kurbo::Point>,
    pub closed: bool,
}

/// The pieces of one object, flattened once: all of them, and its dashes
/// alone (the pieces marked `dash`).
type Flat = (Arc<Vec<CutPiece>>, Arc<Vec<PieceLine>>, Arc<Vec<PieceLine>>);

/// One line not cut in its step, as drawn: a polyline in mat mm and the
/// base ring it is (`None` for a line the cross-object modes made). A
/// None line, or a fold, tear-off or dashed line too short for one dash
/// (`short`).
#[derive(Debug, Clone, PartialEq)]
pub struct NoneLine {
    pub ring: Option<usize>,
    pub line: PieceLine,
    pub short: bool,
}

/// The None lines of one object, flattened once.
type FlatNone = (Arc<Vec<StyledLine>>, Arc<Vec<NoneLine>>);

/// The cut geometry the canvas shows, with what each object was when it
/// was built.
#[derive(Debug)]
pub struct Shown {
    pub doc_id: u64,
    /// What it was built for.
    pub key: GeomKey,
    pub geometry: Arc<CutGeometry>,
    placed: HashMap<u64, Placed>,
    lines: HashMap<u64, Flat>,
    none: HashMap<u64, FlatNone>,
}

/// How the canvas draws one shown object.
#[derive(Debug, Clone)]
pub enum Look {
    /// Its cut pieces as polylines, placed by the affine from where they
    /// were built to where the object is now, how many pieces they are,
    /// and its lines not cut (drawn faint and dotted). An object whose
    /// every line is None or too short for one dash has no piece, only
    /// those lines.
    Pieces(
        kurbo::Affine,
        Arc<Vec<PieceLine>>,
        usize,
        Option<Arc<Vec<NoneLine>>>,
    ),
    /// Its own shape: it changed since the build, or it is being dragged
    /// in a mode where its cut depends on the others.
    Plain,
    /// Nothing of it is cut (all slivers, or covered by objects in front):
    /// its shape, faint and dashed, so it can still be seen and picked.
    Faint,
    /// Its pieces belong to another object of its merged outline, which
    /// draws them.
    Nothing,
}

impl Shown {
    fn new(
        doc_id: u64,
        key: GeomKey,
        geometry: Arc<CutGeometry>,
        placed: HashMap<u64, Placed>,
        before: Option<&Shown>,
    ) -> Self {
        let lines = geometry
            .per_object
            .iter()
            .map(|(id, pieces)| {
                let old = before
                    .and_then(|b| b.lines.get(&id.0))
                    .filter(|(p, _, _)| Arc::ptr_eq(p, pieces));
                let (flat, dashes) = match old {
                    Some((_, lines, dashes)) => (lines.clone(), dashes.clone()),
                    None => {
                        let dashes: Vec<CutPiece> =
                            pieces.iter().filter(|p| p.dash).cloned().collect();
                        (Arc::new(flatten(pieces)), Arc::new(flatten(&dashes)))
                    }
                };
                (id.0, (pieces.clone(), flat, dashes))
            })
            .collect();
        let none = geometry
            .uncut
            .iter()
            .map(|(id, styled)| {
                let old = before
                    .and_then(|b| b.none.get(&id.0))
                    .filter(|(l, _)| Arc::ptr_eq(l, styled));
                let flat = match old {
                    Some((_, lines)) => lines.clone(),
                    None => Arc::new(flatten_none(styled)),
                };
                (id.0, (styled.clone(), flat))
            })
            .collect();
        Self {
            doc_id,
            key,
            geometry,
            placed,
            lines,
            none,
        }
    }

    /// How each shown, cut object of `objects` is drawn. `dragged` tells
    /// the objects a drag moves right now (they are drawn with the drag's
    /// offset on top).
    pub fn looks(&self, objects: &[ObjView], dragged: impl Fn(u64) -> bool) -> HashMap<u64, Look> {
        let by_id: HashMap<u64, &ObjView> = objects.iter().map(|o| (o.id, o)).collect();
        let moved = |id: u64| {
            let o = by_id.get(&id)?;
            self.placed.get(&id)?.moved(o)
        };
        let mut out = HashMap::with_capacity(objects.len());
        // A bridge cuts nothing of its own: the canvas draws its band
        // (`Shown::bridge_spans`), never as an object nothing of which is
        // cut.
        for o in objects.iter().filter(|o| o.is_cut() && !o.is_bridge()) {
            let look = match moved(o.id) {
                None => Look::Plain,
                Some(_) if dragged(o.id) && o.cut.mode.is_cross_object() => Look::Plain,
                Some(d) => match (self.lines.get(&o.id), self.none.get(&o.id)) {
                    (Some((pieces, lines, _)), none) if !lines.is_empty() => {
                        Look::Pieces(d, lines.clone(), pieces.len(), none.map(|(_, l)| l.clone()))
                    }
                    // Nothing cut here, but every line of it is drawn as
                    // not cut: it is not an object with nothing to cut.
                    (_, Some((_, none))) if all_uncut(o, none) => {
                        Look::Pieces(d, Arc::default(), 0, Some(none.clone()))
                    }
                    _ if self
                        .geometry
                        .merged_into
                        .contains_key(&flatcraft_core::document::ObjectId(o.id)) =>
                    {
                        Look::Nothing
                    }
                    _ => Look::Faint,
                },
            };
            out.insert(o.id, look);
        }
        // A merged outline is one drawing: its pieces belong to the
        // backmost object. When its members no longer move as one (one
        // moved alone, changed, or is dragged alone), every member shows
        // its own shape until the weld is built again.
        let mut welds: HashMap<u64, Vec<u64>> = HashMap::new();
        for (member, holder) in &self.geometry.merged_into {
            welds.entry(holder.0).or_default().push(member.0);
        }
        for (holder, members) in welds {
            let all: Vec<u64> = std::iter::once(holder).chain(members).collect();
            // A member hidden, skipped or deleted since has no offset, so
            // the others show their own shapes.
            let offsets: Vec<Option<kurbo::Affine>> = all.iter().map(|id| moved(*id)).collect();
            let first = offsets.first().copied().flatten();
            let together = first.is_some()
                && offsets
                    .iter()
                    .all(|d| d.zip(first).is_some_and(|(d, f)| same_affine(d, f)));
            let drags = all.iter().filter(|id| dragged(**id)).count();
            let as_one = together && (drags == 0 || drags == all.len());
            if !as_one {
                for id in &all {
                    if let Some(l) = out.get_mut(id) {
                        *l = Look::Plain;
                    }
                }
            }
        }
        out
    }
}

/// The hover card of an object of which nothing is cut ([`Look::Faint`]).
pub const FAINT_TITLE: &str = "Nothing of this is cut";
/// What the card says about the faint drawing itself.
pub const FAINT_CARD: &str = "A ghost in the machine: FlatCraft draws it faint and dashed, and the knife passes it by.\nThat way you can still find it, pick it and fix it.";

impl Shown {
    /// The objects of `objects` drawn faint (nothing of them is cut), each
    /// with [`Shown::faint_reason`], and the greyed originals with
    /// [`greyed_reason`]: for the canvas's hover card, the Objects list's
    /// row card and the object inspector.
    pub fn nothing_cut(&self, objects: &[ObjView]) -> HashMap<u64, String> {
        let mut out: HashMap<u64, String> = self
            .looks(objects, |_| false)
            .into_iter()
            .filter(|(_, l)| matches!(l, Look::Faint))
            .map(|(id, _)| (id, self.faint_reason(id)))
            .collect();
        out.extend(greyed_reasons(objects));
        out
    }

    /// The band and spans the build found for the bridge `o`, with the
    /// affine from where it was then to where it is now, when nothing else
    /// of it changed since. `None` for a bridge that changed, or one the
    /// build has no spans for.
    pub fn bridge_spans(
        &self,
        o: &ObjView,
    ) -> Option<(kurbo::Affine, &flatcraft_engine::bridge::span::BridgeSpans)> {
        let moved = self.placed.get(&o.id)?.moved(o)?;
        let spans = self
            .geometry
            .bridges
            .as_ref()?
            .per_bridge
            .get(&flatcraft_core::document::ObjectId(o.id))?;
        Some((moved, spans))
    }

    /// The None lines of `o` with the affine from where they were built to
    /// where it is now, when nothing else of it changed since. `None` for
    /// an object without None lines, or one that changed.
    pub fn none_lines(&self, o: &ObjView) -> Option<(kurbo::Affine, &Arc<Vec<NoneLine>>)> {
        let moved = self.placed.get(&o.id)?.moved(o)?;
        Some((moved, &self.none.get(&o.id)?.1))
    }

    /// The dashes of `o` (its pieces marked `dash`) with the affine from
    /// where they were built to where it is now, when nothing else of it
    /// changed since. `None` for an object that changed, or one this build
    /// has no pieces of its own for.
    pub fn dash_lines(&self, o: &ObjView) -> Option<(kurbo::Affine, &Arc<Vec<PieceLine>>)> {
        let moved = self.placed.get(&o.id)?.moved(o)?;
        Some((moved, &self.lines.get(&o.id)?.2))
    }

    /// Whether it was built for the document as it is now.
    pub fn is_current(&self, key: GeomKey) -> bool {
        self.key == key
    }

    /// Why nothing of object `id` is cut, and what to do, for its hover
    /// card while it is drawn faint.
    pub fn faint_reason(&self, id: u64) -> String {
        let oid = flatcraft_core::document::ObjectId(id);
        if self.geometry.covered.contains(&oid) {
            return "Objects in front of it cover all of it, and its line mode is Visible outline, so none of its lines are cut. Move it out from under them, bring it to the front, or pick another line mode.".into();
        }
        if self.geometry.facts(oid).slivers > 0 {
            return too_thin(self.geometry.min_width_mm);
        }
        "It has nothing to cut around: no filled area and no stroke cut as an outline. Give it a fill or a wider stroke, or pick All lines as its Line mode to cut the paths as drawn.".into()
    }
}

/// Why nothing of an object is cut whose filled shapes are all thinner than
/// `min_width_mm`.
pub fn too_thin(min_width_mm: f64) -> String {
    format!(
        "All of its filled shapes are thinner than {}, too thin to cut around, so the knife would only tear them and they are left out. Make them wider, or give the path a stroke cut as a centre line.",
        flatcraft_engine::report::mm(min_width_mm)
    )
}

/// Why a greyed original is not cut: its linked outline `outline` (the
/// outline's name) is cut instead. The engine's words
/// ([`flatcraft_engine::offset::links::greyed_reason`]), as the job's
/// warning says them.
pub fn greyed_reason(outline: &str) -> String {
    links::greyed_reason(outline, OutlineCut::Cut)
}

/// Why a greyed original is not cut while its outline `outline` is
/// hidden: neither is cut.
pub fn greyed_hidden_reason(outline: &str) -> String {
    links::greyed_reason(outline, OutlineCut::Hidden)
}

/// Why a greyed original is not cut while its outline `outline` is set
/// to Skip: neither is cut.
pub fn greyed_skipped_reason(outline: &str) -> String {
    links::greyed_reason(outline, OutlineCut::Skipped)
}

/// Why a greyed original is not cut while its outline `outline` has
/// nothing left to cut: neither is cut.
pub fn greyed_empty_reason(outline: &str) -> String {
    links::greyed_reason(outline, OutlineCut::Empty)
}

/// The greyed originals of `objects` (`ObjView::is_greyed`), each with
/// why: the engine's [`links::greyed_reason`] for what the greying
/// outline does on the cut ([`OutlineCut::from_parts`], the engine's own
/// order). They are drawn faint whether there is a cut geometry or not,
/// and this reason comes before any other.
pub fn greyed_reasons(objects: &[ObjView]) -> HashMap<u64, String> {
    if !objects.iter().any(ObjView::is_greyed) {
        return HashMap::new();
    }
    let outlines: HashMap<u64, &ObjView> = objects
        .iter()
        .filter(|o| o.is_outline())
        .map(|o| (o.id, o))
        .collect();
    objects
        .iter()
        .filter(|o| o.is_greyed())
        .filter_map(|o| {
            let outline = outlines.get(&o.greyed_by?)?;
            let state =
                OutlineCut::from_parts(outline.visible, outline.is_cut(), outline.offset.as_ref());
            Some((o.id, links::greyed_reason(&outline.name, state)))
        })
        .collect()
}

/// Whether every line of `o` is among its lines not cut, `none`: then
/// they are what it shows. A line of a cross-object mode names no ring,
/// and there the object's own style holds for every line.
fn all_uncut(o: &ObjView, none: &[NoneLine]) -> bool {
    if none.iter().any(|l| l.ring.is_none()) {
        return true;
    }
    let Some(rs) = o.line_styles.as_deref() else {
        return false;
    };
    let rings: std::collections::HashSet<usize> = none.iter().filter_map(|l| l.ring).collect();
    rs.per_path.iter().flatten().all(|(r, _)| rings.contains(r))
}

/// The pieces as polylines.
fn flatten(pieces: &[CutPiece]) -> Vec<PieceLine> {
    let mut out = Vec::new();
    for piece in pieces {
        flatten_path(&piece.path, &mut out);
    }
    out
}

/// The lines not cut as polylines, each with its ring; one that is not
/// None is too short for one dash.
fn flatten_none(lines: &[StyledLine]) -> Vec<NoneLine> {
    let mut out = Vec::new();
    let mut flat = Vec::new();
    for l in lines {
        flatten_path(&l.path, &mut flat);
        let short = l.style != flatcraft_core::line_style::LineStyle::None;
        out.extend(flat.drain(..).map(|line| NoneLine {
            ring: l.ring,
            line,
            short,
        }));
    }
    out
}

/// The polylines of `path`, added to `out`.
fn flatten_path(path: &kurbo::BezPath, out: &mut Vec<PieceLine>) {
    let mut current: Option<PieceLine> = None;
    let push = |l: Option<PieceLine>, out: &mut Vec<PieceLine>| {
        if let Some(l) = l
            && l.points.len() > 1
        {
            out.push(l);
        }
    };
    flatcraft_path::flatten::lines(
        path.elements().iter().copied(),
        DRAW_TOLERANCE_MM,
        |el| match el {
            kurbo::PathEl::MoveTo(p) => {
                push(current.take(), out);
                current = Some(PieceLine {
                    points: vec![p],
                    closed: false,
                });
            }
            kurbo::PathEl::LineTo(p) => {
                if let Some(l) = &mut current
                    && l.points.last() != Some(&p)
                {
                    l.points.push(p);
                }
            }
            kurbo::PathEl::ClosePath => {
                if let Some(mut l) = current.take() {
                    let start = l.points[0];
                    while l.points.len() > 1 && l.points.last() == Some(&start) {
                        l.points.pop();
                    }
                    l.closed = true;
                    push(Some(l), out);
                    current = Some(PieceLine {
                        points: vec![start],
                        closed: false,
                    });
                }
            }
            _ => {}
        },
    );
    push(current, out);
}

/// A build on the worker: its key, where its input and geometry arrive
/// (`None` if it stopped), the flag that stops it, and the flag it sets
/// when its thread ends.
struct Running {
    key: GeomKey,
    rx: mpsc::Receiver<(JobInput, Option<Arc<CutGeometry>>)>,
    stop: Arc<AtomicBool>,
    ended: Arc<AtomicBool>,
}

/// How many stopped builds may still wind down before a newer one waits
/// for them: a build stops between two objects, so a burst of edits never
/// piles up threads.
const MAX_STOPPING: usize = 2;

/// The canvas's cut geometry and its worker.
pub struct CutView {
    shown: Option<Arc<Shown>>,
    running: Option<Running>,
    /// The newest build asked for while another one runs.
    queued: Option<(GeomKey, JobInput)>,
    /// The ended-flags of stopped builds that may still run.
    stopping: Vec<Arc<AtomicBool>>,
    /// A build that could not start (no thread) or whose worker died: not
    /// tried again for the same key.
    failed: Option<GeomKey>,
    builder: GeomBuilder,
    /// How many builds were started (tests).
    pub started: u64,
    /// How many builds were stopped for a newer one (tests).
    pub stopped: u64,
}

impl Default for CutView {
    fn default() -> Self {
        Self {
            shown: None,
            running: None,
            queued: None,
            stopping: Vec::new(),
            failed: None,
            builder: Arc::new(|input, stop| input.cut_geometry_until(stop)),
            started: 0,
            stopped: 0,
        }
    }
}

/// A copy keeps what is shown but not the worker.
impl Clone for CutView {
    fn clone(&self) -> Self {
        Self {
            shown: self.shown.clone(),
            builder: self.builder.clone(),
            ..Self::default()
        }
    }
}

impl std::fmt::Debug for CutView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CutView")
            .field("shown", &self.shown.as_ref().map(|s| s.key))
            .field("running", &self.running.as_ref().map(|r| r.key))
            .field("queued", &self.queued.as_ref().map(|q| q.0))
            .field("stopping", &self.stopping.len())
            .finish_non_exhaustive()
    }
}

impl CutView {
    /// Builds with `f` instead of `JobInput::cut_geometry_until` (tests).
    /// `f` gets the stop flag of the build as its second argument and
    /// gives `None` if it stopped.
    pub fn set_builder(
        &mut self,
        f: impl Fn(&JobInput, &dyn Fn() -> bool) -> Option<Arc<CutGeometry>> + Send + Sync + 'static,
    ) {
        self.builder = Arc::new(f);
    }

    /// A build runs or waits. A stopped build that winds down does not
    /// count: nothing of it lands.
    pub fn busy(&self) -> bool {
        self.running.is_some() || self.queued.is_some()
    }

    /// How many stopped builds may still run (tests).
    pub fn stopping(&mut self) -> usize {
        self.stopping.retain(|ended| !ended.load(Ordering::SeqCst));
        self.stopping.len()
    }

    /// The geometry shown, whatever document it is of.
    pub fn shown(&self) -> Option<&Arc<Shown>> {
        self.shown.as_ref()
    }

    /// The geometry shown for document `doc_id`.
    pub fn shown_for(&self, doc_id: u64) -> Option<Arc<Shown>> {
        self.shown.clone().filter(|s| s.doc_id == doc_id)
    }

    /// The geometry for `key` is shown, built, waiting or failed: there
    /// is nothing to ask.
    pub fn asked(&self, key: GeomKey) -> bool {
        self.shown.as_ref().is_some_and(|s| s.key == key)
            || self.running.as_ref().is_some_and(|r| r.key == key)
            || self.queued.as_ref().is_some_and(|q| q.0 == key)
            || self.failed == Some(key)
    }

    /// Shows `geometry`, the document's cache built for `key`, which is
    /// the state of `objects` now.
    pub fn adopt(&mut self, key: GeomKey, geometry: Arc<CutGeometry>, objects: &[ObjView]) {
        if let Some(s) = &self.shown
            && s.key == key
            && Arc::ptr_eq(&s.geometry, &geometry)
        {
            return;
        }
        let placed = objects.iter().map(|o| (o.id, Placed::of_view(o))).collect();
        let shown = Shown::new(key.0, key, geometry, placed, self.shown.as_deref());
        self.shown = Some(Arc::new(shown));
        // A newer state is shown: an older build waiting is not needed.
        if self
            .queued
            .as_ref()
            .is_some_and(|q| q.0.0 == key.0 && q.0.1 <= key.1 && q.0.2 <= key.2)
        {
            self.queued = None;
        }
    }

    /// Asks for the geometry of `key` from `input` (taken under the lock,
    /// seeded with the document's cache). A newer ask replaces one that
    /// waits, and stops a running build of an older state, so what is
    /// drawn is never a whole build behind.
    pub fn ask(&mut self, ctx: &egui::Context, key: GeomKey, input: JobInput) {
        if self.asked(key) {
            return;
        }
        self.queued = Some((key, input));
        self.pump(ctx);
    }

    /// Takes a finished build and starts the waiting one. Never waits.
    /// Returns the input of the build, with its document and revision, so
    /// the caller offers its geometry to the document's cache. The window
    /// calls it on every frame, whatever shows.
    pub fn poll(&mut self, ctx: &egui::Context) -> Option<(u64, u64, JobInput)> {
        let mut landed = None;
        if let Some(r) = &self.running {
            let key = r.key;
            match r.rx.try_recv() {
                Ok((input, Some(geometry))) => {
                    self.running = None;
                    self.land(key, &input, geometry);
                    landed = Some((key.0, key.1, input));
                }
                // Stopped by itself (a test builder): nothing lands.
                Ok((_, None)) => self.running = None,
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.running = None;
                    self.failed = Some(key);
                }
            }
        }
        self.pump(ctx);
        landed
    }

    /// Shows a finished build unless something newer of its document is
    /// shown. It may be older than the document already; then it is the
    /// previous geometry, drawn while the next one is built.
    fn land(&mut self, key: GeomKey, input: &JobInput, geometry: Arc<CutGeometry>) {
        let newer = self
            .shown
            .as_ref()
            .is_some_and(|s| s.doc_id == key.0 && (s.key.1, s.key.2) > (key.1, key.2));
        if newer {
            return;
        }
        let placed = input
            .objects
            .iter()
            .map(|o| (o.id.0, Placed::of_job(o)))
            .collect();
        let shown = Shown::new(key.0, key, geometry, placed, self.shown.as_deref());
        self.shown = Some(Arc::new(shown));
    }

    /// Starts the waiting build: at once when none runs, else after
    /// stopping the running one (of an older state), unless too many
    /// stopped ones still wind down.
    fn pump(&mut self, ctx: &egui::Context) {
        self.stopping.retain(|ended| !ended.load(Ordering::SeqCst));
        if self.queued.is_none() {
            return;
        }
        if let Some(r) = &self.running {
            if self.stopping.len() >= MAX_STOPPING {
                return;
            }
            r.stop.store(true, Ordering::SeqCst);
            if let Some(r) = self.running.take() {
                self.stopping.push(r.ended);
                self.stopped += 1;
            }
        }
        let Some((key, input)) = self.queued.take() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let builder = self.builder.clone();
        let repaint = ctx.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let ended = Arc::new(AtomicBool::new(false));
        let (stop_flag, ended_flag) = (stop.clone(), ended.clone());
        let spawned = std::thread::Builder::new()
            .name("flatcraft-cut-geometry".into())
            .spawn(move || {
                let stopped = || stop_flag.load(Ordering::SeqCst);
                let geometry = builder(&input, &stopped);
                let _ = tx.send((input, geometry));
                ended_flag.store(true, Ordering::SeqCst);
                repaint.request_repaint();
            });
        match spawned {
            Ok(_) => {
                self.started += 1;
                self.running = Some(Running {
                    key,
                    rx,
                    stop,
                    ended,
                });
            }
            Err(_) => {
                // No thread: the plain shapes stay, and this state is not
                // tried again; the next change asks once more.
                eprintln!("flatcraft: cannot start the cut geometry worker");
                self.failed = Some(key);
            }
        }
    }
}

/// What the canvas drew last frame (tests).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Drawn {
    /// Cut pieces.
    pub pieces: usize,
    /// Cut objects drawn with their own shape instead of their pieces.
    pub plain: usize,
    /// Objects of which nothing is cut, drawn faint.
    pub faint: usize,
    /// None lines (not cut in their step), drawn faint and dotted.
    pub uncut: usize,
    /// The colour cut lines are drawn in.
    pub cut_colour: egui::Color32,
}
