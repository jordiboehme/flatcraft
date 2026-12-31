//! Arrange once by shape while its card is open: worked out on a worker
//! thread, so the window keeps drawing, and shown before anything moves. Until
//! then the card shows the result by boxes. A change stops the work and starts
//! it again, and what was worked out before the change is dropped. OK stores
//! what was shown; an OK while it is worked out waits for it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use flatcraft_core::document::{Document, ObjectId, Tool};
use flatcraft_core::transform::Transform;
use flatcraft_engine::CommandError;
use flatcraft_engine::handwriting::Pace;
use flatcraft_engine::offset::links::outline_sources;
use flatcraft_engine::unlocked::{ArrangePreview, preview_arrange};
use flatcraft_mcp::SharedSession;
use flatcraft_path::weed;
use kurbo::Rect;
use serde_json::Value;

use super::inspector::tool_card::Values;
use super::prepare::{ObjView, Snapshot};

/// The name of the worker thread.
pub const WORKER: &str = "flatcraft-by-shape";

/// The note while it is worked out: what the mat shows meanwhile.
pub const BOXES_MEANWHILE: &str = "Until then you see it by boxes.";

/// The note after an OK that has to wait, and why OK is dimmed then.
pub const TAKEN: &str = "The objects move when it is done.";
/// What still runs, in the question before quitting.
pub const ARRANGING: &str = "Arranging by shape...";

/// What the window says when something else was picked after such an OK.
pub const DROPPED: &str = "Arrange once stopped, because you picked something else. Nothing moved.";

/// What a result is worked out for.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub doc_id: u64,
    pub revision: u64,
    pub selection: BTreeSet<u64>,
    /// Counts the changes of what it is packed from that are not in the design,
    /// like the ticks of the earlier cuts
    /// ([`super::arrange::AutoPlanCache::changes`]).
    pub changes: u64,
    /// The params of `arrange.auto`.
    pub params: Value,
}

/// Works out one ask. Tests replace it with one they can hold.
pub type Packer = Arc<
    dyn Fn(&SharedSession, &Ask, Arc<Pace>) -> Result<ArrangePreview, CommandError> + Send + Sync,
>;

struct Running {
    ask: Ask,
    pace: Arc<Pace>,
    rx: mpsc::Receiver<Result<ArrangePreview, CommandError>>,
    /// Set when its thread ends.
    ended: Arc<AtomicBool>,
}

/// What the card shows of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// It is worked out.
    Working,
    /// It is worked out, and OK is taken already.
    Taken,
    /// It is there.
    Done,
}

/// The last result and the worker.
pub struct ShapePreview {
    /// Of the ask that is wanted now, never of an older one.
    done: Option<(Ask, Result<ArrangePreview, CommandError>)>,
    running: Option<Running>,
    /// What is wanted now, while the stopped worker ends.
    queued: Option<Ask>,
    /// [`Running::ended`] of a stopped worker that may still run.
    ending: Option<Arc<AtomicBool>>,
    /// OK is taken: the values the card remembers when it is stored.
    taken: Option<Values>,
    packer: Packer,
    /// How often the work was started (tests).
    pub started: u64,
}

impl Default for ShapePreview {
    fn default() -> Self {
        Self {
            done: None,
            running: None,
            queued: None,
            ending: None,
            taken: None,
            packer: Arc::new(|session, ask, pace| {
                preview_arrange(session, ask.doc_id, ask.params.clone(), pace)
            }),
            started: 0,
        }
    }
}

/// A copy has neither the result nor the worker.
impl Clone for ShapePreview {
    fn clone(&self) -> Self {
        Self {
            packer: self.packer.clone(),
            ..Self::default()
        }
    }
}

impl std::fmt::Debug for ShapePreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShapePreview")
            .field("done", &self.done.as_ref().map(|(ask, _)| ask))
            .field("running", &self.running.as_ref().map(|r| &r.ask))
            .field("queued", &self.queued)
            .field("taken", &self.taken.is_some())
            .finish_non_exhaustive()
    }
}

impl ShapePreview {
    pub fn set_packer(
        &mut self,
        f: impl Fn(&SharedSession, &Ask, Arc<Pace>) -> Result<ArrangePreview, CommandError>
        + Send
        + Sync
        + 'static,
    ) {
        self.packer = Arc::new(f);
    }

    /// It is worked out, or OK waits to be stored.
    pub fn busy(&self) -> bool {
        self.running.is_some() || self.queued.is_some() || self.taken.is_some()
    }

    /// OK is taken and not stored yet.
    pub fn ok_waits(&self) -> bool {
        self.taken.is_some()
    }

    /// What is wanted now.
    fn wanted(&self) -> Option<&Ask> {
        (self.queued.as_ref())
            .or(self.running.as_ref().map(|r| &r.ask))
            .or(self.done.as_ref().map(|(ask, _)| ask))
    }

    /// Says `ask` is the one wanted now. Anything else stops, and its result is
    /// dropped. An OK that waits goes on when only the design changed, not when
    /// the person set something else. True when it is new: the next frame starts
    /// it.
    pub fn want(&mut self, ask: Ask) -> bool {
        if self.wanted() == Some(&ask) {
            return false;
        }
        if self.wanted().is_none_or(|was| was.params != ask.params) {
            self.taken = None;
        }
        self.halt();
        self.queued = Some(ask);
        true
    }

    /// Nothing is wanted any more. True when an OK was waiting.
    pub fn stop(&mut self) -> bool {
        self.halt();
        self.taken.take().is_some()
    }

    fn halt(&mut self) {
        self.done = None;
        self.queued = None;
        if let Some(r) = self.running.take() {
            r.pace.stop();
            self.ending = Some(r.ended);
        }
    }

    /// Takes a result and starts what waits. Never waits itself.
    pub fn poll(&mut self, ctx: &egui::Context, session: &SharedSession) {
        if let Some(r) = &self.running {
            let made = match r.rx.try_recv() {
                Ok(made) => Some(made),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(broken())),
            };
            if let Some(made) = made
                && let Some(r) = self.running.take()
            {
                self.done = Some((r.ask, made));
            }
        }
        // One at a time: a stopped one ends soon.
        if self
            .ending
            .as_ref()
            .is_some_and(|e| e.load(Ordering::SeqCst))
        {
            self.ending = None;
        }
        if self.ending.is_none()
            && let Some(ask) = self.queued.take()
        {
            self.start(ctx, session, ask);
        }
    }

    fn start(&mut self, ctx: &egui::Context, session: &SharedSession, ask: Ask) {
        let (tx, rx) = mpsc::channel();
        let (pace, ended) = (Arc::new(Pace::new()), Arc::new(AtomicBool::new(false)));
        let work = (
            Arc::clone(&self.packer),
            session.clone(),
            ask.clone(),
            Arc::clone(&pace),
        );
        let end = Ended(Arc::clone(&ended), ctx.clone());
        let spawned = std::thread::Builder::new()
            .name(WORKER.into())
            .spawn(move || {
                let _end = end;
                let (packer, session, ask, pace) = work;
                let _ = tx.send(packer(&session, &ask, pace));
            });
        self.started += 1;
        match spawned {
            Ok(_) => {
                self.running = Some(Running {
                    ask,
                    pace,
                    rx,
                    ended,
                })
            }
            Err(e) => {
                eprintln!("flatcraft: cannot start to arrange by shape: {e}");
                self.done = Some((ask, Err(broken())));
            }
        }
    }

    /// How far the one wanted now is; `None` when nothing is.
    pub fn phase(&self) -> Option<Phase> {
        self.wanted()?;
        Some(match (self.done.is_some(), self.taken.is_some()) {
            (true, _) => Phase::Done,
            (false, true) => Phase::Taken,
            (false, false) => Phase::Working,
        })
    }

    /// The result, once it is there.
    pub fn shown(&self) -> Option<&ArrangePreview> {
        self.done.as_ref()?.1.as_ref().ok()
    }

    /// The result for `ask` itself, never that of an older one.
    pub fn shown_for(&self, ask: &Ask) -> Option<&ArrangePreview> {
        self.shown().filter(|_| self.wanted() == Some(ask))
    }

    /// Why there is none.
    pub fn refused(&self) -> Option<&CommandError> {
        self.done.as_ref()?.1.as_ref().err()
    }

    /// OK: it is stored as soon as it is there. `remember` are the values of
    /// the card.
    pub fn take(&mut self, remember: Values) {
        self.taken = Some(remember);
    }

    /// Takes an OK that waits in the project `doc_id` back. True when there was
    /// one.
    pub fn take_back(&mut self, doc_id: u64) -> bool {
        self.wanted().is_some_and(|ask| ask.doc_id == doc_id) && self.taken.take().is_some()
    }

    /// What to store now, with the values to remember.
    pub fn taken(&mut self) -> Option<(Ask, Result<ArrangePreview, CommandError>, Values)> {
        self.done.as_ref()?;
        let remember = self.taken.take()?;
        let (ask, made) = self.done.take()?;
        Some((ask, made, remember))
    }
}

/// Says that the worker ended and asks for a frame, also when it panics.
struct Ended(Arc<AtomicBool>, egui::Context);

impl Drop for Ended {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
        self.1.request_repaint();
    }
}

fn broken() -> CommandError {
    CommandError::Failed("FlatCraft hit an internal error, so nothing was arranged.".into())
}

/// What Arrange once packed by shape in a project, for the note on weed boxes.
#[derive(Debug, Clone, PartialEq)]
pub struct Packed {
    /// What it placed, each with the item it packed as.
    objects: BTreeMap<u64, u64>,
    /// What there was no room for: it lies where it was.
    left: BTreeSet<u64>,
    spacing_mm: f64,
    /// How every object of the design lay then.
    lay: BTreeMap<u64, Transform>,
}

impl Packed {
    /// What `reply` says that `arrange.auto` packed in `doc`; `None` when it
    /// went by boxes.
    pub fn of(doc: &Document, params: &Value, reply: &Value) -> Option<Self> {
        if reply["fit_used"] != "shapes" {
            return None;
        }
        let tree = doc.tree();
        let named = |list: &str| -> Vec<u64> {
            let ids = reply[list].as_array().into_iter().flatten();
            ids.filter_map(Value::as_u64).collect()
        };
        let mut items: BTreeMap<u64, u64> = BTreeMap::new();
        for id in ["placed", "did_not_fit"].map(named).concat() {
            let leaves = tree.leaves_of(ObjectId(id));
            items.extend(leaves.iter().map(|o| (o.0, id)));
        }
        // An item with an outline is named by the outline alone. Its sources
        // are in it, each with its whole group.
        let links = outline_sources(doc);
        loop {
            let mut more = Vec::new();
            for (outline, sources) in &links {
                let all = || std::iter::once(outline).chain(sources);
                let Some(item) = all().find_map(|o| items.get(&o.0)).copied() else {
                    continue;
                };
                for o in all().filter(|o| !items.contains_key(&o.0)) {
                    let with = tree.leaves_of(tree.top(*o));
                    more.extend(with.iter().map(|o| (o.0, item)));
                }
            }
            more.retain(|(o, _)| !items.contains_key(o));
            if more.is_empty() {
                break;
            }
            items.extend(more);
        }
        let without: BTreeSet<u64> = named("did_not_fit").into_iter().collect();
        let (left, objects): (BTreeMap<_, _>, BTreeMap<_, _>) =
            (items.into_iter()).partition(|(_, item)| without.contains(item));
        Some(Self {
            objects,
            left: left.into_keys().collect(),
            spacing_mm: params["spacing_mm"].as_f64()?,
            lay: doc.objects.iter().map(|o| (o.id.0, o.transform)).collect(),
        })
    }

    /// Whether by shape is why weed boxes run together: two become one now, and
    /// by boxes, at the same distance, each object would have its own. What
    /// packed as one item would lie the same by boxes. The shown step counts,
    /// and a whole group is one, as for the weeding.
    pub fn weed_boxes_together(&self, snap: &Snapshot) -> bool {
        let step = snap.step();
        let (weed, margin) = (step.weed, step.weed.margin_mm);
        // At the edge rounding decides, so nothing is promised there.
        let own_by_boxes = self.spacing_mm > weed::own_box_from_mm(margin) + 1e-3;
        if step.tool != Tool::Blade || !weed.weed_box || !weed.per_object || !own_by_boxes {
            return false;
        }
        let lies = |o: &ObjView| self.lay.get(&o.id) == Some(&o.transform);
        let still = snap.objects.iter().filter(|o| lies(o)).map(|o| o.id);
        let still: BTreeSet<u64> = still.collect();
        if !self.objects.keys().all(|id| still.contains(id)) {
            return false;
        }
        let tops = snap.tree.top_of_each();
        // The bounds of each, and the items by shape put there.
        let mut units: BTreeMap<u64, (Rect, BTreeSet<u64>)> = BTreeMap::new();
        let mut left = BTreeSet::new();
        let cut = |o: &&ObjView| o.is_cut() && !o.is_bridge() && o.step == step.id.0;
        for o in snap.objects.iter().filter(cut) {
            // What was moved or came since is not where by shape went by it.
            let Some(b) = o.bounds().filter(|_| still.contains(&o.id)) else {
                continue;
            };
            let unit = tops.get(&ObjectId(o.id)).map_or(o.id, |g| g.0);
            if self.left.contains(&o.id) {
                left.insert(unit);
            }
            let of_it = units.entry(unit).or_insert((b, BTreeSet::new()));
            of_it.0 = of_it.0.union(b);
            of_it.1.extend(self.objects.get(&o.id));
        }
        units.retain(|unit, _| !left.contains(unit));
        let mut units: Vec<(Rect, BTreeSet<u64>)> = units.into_values().collect();
        units.sort_by(|a, b| a.0.x0.total_cmp(&b.0.x0));
        let reach = weed::own_box_from_mm(margin);
        let by_shape =
            |a: &BTreeSet<u64>, b: &BTreeSet<u64>| a.union(b).count() > 1 || a.len() != b.len();
        units.iter().enumerate().any(|(n, (a, items))| {
            let next = units[n + 1..].iter();
            let mut next = next.take_while(|(b, _)| b.x0 < a.x1 + reach);
            next.any(|(b, others)| by_shape(items, others) && weed::is_one_box(*a, *b, margin))
        })
    }
}
