//! What the Prepare canvas draws of each object: the document's cut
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
use std::sync::{Arc, mpsc};

use flatcraft_core::document::{CutOptions, KeepMode};
use flatcraft_core::geometry::CutPath;
use flatcraft_core::transform::Transform;
use flatcraft_engine::cutgeom::{CutGeometry, CutPiece};
use flatcraft_engine::job::{JobInput, JobObject};

use super::prepare::ObjView;

/// Builds the cut geometry of an input on the worker; tests replace it.
pub type GeomBuilder = Arc<dyn Fn(&JobInput) -> Arc<CutGeometry> + Send + Sync>;

/// What a build is for: the document, its revision and the profiles'
/// revision (the plotter and the material are part of the document).
pub type GeomKey = (u64, u64, u64);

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
    cut_enabled: bool,
    keep: KeepMode,
}

impl Placed {
    fn of_view(o: &ObjView) -> Self {
        Self {
            geometry: o.geometry.clone(),
            transform: o.transform,
            local_bounds: o.local_bounds,
            cut: o.cut,
            visible: o.visible,
            cut_enabled: o.cut_enabled,
            keep: o.keep,
        }
    }

    fn of_job(o: &JobObject) -> Self {
        Self {
            geometry: o.geometry.clone(),
            transform: o.transform,
            local_bounds: o.local_bounds,
            cut: o.cut,
            visible: o.visible,
            cut_enabled: o.cut_enabled,
            keep: o.keep,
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
            && self.cut_enabled == o.cut_enabled
            && self.keep == o.keep;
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

/// The pieces of one object, flattened once.
type Flat = (Arc<Vec<CutPiece>>, Arc<Vec<PieceLine>>);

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
}

/// How the canvas draws one shown object.
#[derive(Debug, Clone)]
pub enum Look {
    /// Its cut pieces as polylines, placed by the affine from where they
    /// were built to where the object is now, and how many pieces they
    /// are.
    Pieces(kurbo::Affine, Arc<Vec<PieceLine>>, usize),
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
                    .filter(|(p, _)| Arc::ptr_eq(p, pieces));
                let flat = match old {
                    Some((_, lines)) => lines.clone(),
                    None => Arc::new(flatten(pieces)),
                };
                (id.0, (pieces.clone(), flat))
            })
            .collect();
        Self {
            doc_id,
            key,
            geometry,
            placed,
            lines,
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
        for o in objects.iter().filter(|o| o.visible && o.cut_enabled) {
            let look = match moved(o.id) {
                None => Look::Plain,
                Some(_) if dragged(o.id) && o.cut.mode.is_cross_object() => Look::Plain,
                Some(d) => match self.lines.get(&o.id) {
                    Some((pieces, lines)) if !lines.is_empty() => {
                        Look::Pieces(d, lines.clone(), pieces.len())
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

/// The pieces as polylines.
fn flatten(pieces: &[CutPiece]) -> Vec<PieceLine> {
    let mut out = Vec::new();
    for piece in pieces {
        let mut current: Option<PieceLine> = None;
        let push = |l: Option<PieceLine>, out: &mut Vec<PieceLine>| {
            if let Some(l) = l
                && l.points.len() > 1
            {
                out.push(l);
            }
        };
        kurbo::flatten(
            piece.path.elements().iter().copied(),
            DRAW_TOLERANCE_MM,
            |el| match el {
                kurbo::PathEl::MoveTo(p) => {
                    push(current.take(), &mut out);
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
                        push(Some(l), &mut out);
                        current = Some(PieceLine {
                            points: vec![start],
                            closed: false,
                        });
                    }
                }
                _ => {}
            },
        );
        push(current, &mut out);
    }
    out
}

/// A build on the worker: its key, and where its input (with the built
/// geometry) and the geometry arrive.
type Running = (GeomKey, mpsc::Receiver<(JobInput, Arc<CutGeometry>)>);

/// The canvas's cut geometry and its worker.
pub struct CutView {
    shown: Option<Arc<Shown>>,
    running: Option<Running>,
    /// The newest build asked for while another one runs.
    queued: Option<(GeomKey, JobInput)>,
    /// A build that could not start (no thread) or whose worker died: not
    /// tried again for the same key.
    failed: Option<GeomKey>,
    builder: GeomBuilder,
    /// How many builds were started (tests).
    pub started: u64,
}

impl Default for CutView {
    fn default() -> Self {
        Self {
            shown: None,
            running: None,
            queued: None,
            failed: None,
            builder: Arc::new(JobInput::cut_geometry),
            started: 0,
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
            .field("running", &self.running.as_ref().map(|r| r.0))
            .field("queued", &self.queued.as_ref().map(|q| q.0))
            .finish_non_exhaustive()
    }
}

impl CutView {
    /// Builds with `f` instead of `JobInput::cut_geometry` (tests).
    pub fn set_builder(
        &mut self,
        f: impl Fn(&JobInput) -> Arc<CutGeometry> + Send + Sync + 'static,
    ) {
        self.builder = Arc::new(f);
    }

    /// A build runs or waits.
    pub fn busy(&self) -> bool {
        self.running.is_some() || self.queued.is_some()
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
            || self.running.as_ref().is_some_and(|r| r.0 == key)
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
    /// waits; a running build is not stopped.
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
        if let Some((key, rx)) = &self.running {
            let key = *key;
            match rx.try_recv() {
                Ok((input, geometry)) => {
                    self.running = None;
                    self.land(key, &input, geometry);
                    landed = Some((key.0, key.1, input));
                }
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

    /// Starts the waiting build when none runs.
    fn pump(&mut self, ctx: &egui::Context) {
        if self.running.is_some() {
            return;
        }
        let Some((key, input)) = self.queued.take() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let builder = self.builder.clone();
        let repaint = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("flatcraft-cut-geometry".into())
            .spawn(move || {
                let geometry = builder(&input);
                let _ = tx.send((input, geometry));
                repaint.request_repaint();
            });
        match spawned {
            Ok(_) => {
                self.started += 1;
                self.running = Some((key, rx));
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
    /// The colour cut lines are drawn in.
    pub cut_colour: egui::Color32,
}
