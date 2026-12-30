//! Arrange once by shape while its card is open: worked out on a worker
//! thread, so the window keeps drawing, and shown before anything moves. Until
//! then the card shows the result by boxes. A change stops the work and starts
//! it again, and what was worked out before the change is dropped. OK stores
//! what was shown; an OK while it is worked out waits for it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use flatcraft_core::auto_arrange::WhyBoxes;
use flatcraft_core::document::ObjectId;
use flatcraft_engine::CommandError;
use flatcraft_engine::by_shape::Saved;
use flatcraft_engine::handwriting::Pace;
use flatcraft_engine::unlocked::{ArrangePreview, preview_arrange};
use flatcraft_mcp::SharedSession;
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

/// Whether objects that by shape packed, those in `packed`, lie so close that the
/// weed boxes around each of them run together: one reaches into the box of
/// another. The shown step counts, and a whole group is one, as for the weeding.
pub fn weed_boxes_together(snap: &Snapshot, packed: &BTreeSet<u64>) -> bool {
    let weed = snap.step().weed;
    if !weed.weed_box || !weed.per_object {
        return false;
    }
    let tops = snap.tree.top_of_each();
    let mut units: BTreeMap<u64, Rect> = BTreeMap::new();
    let cut = |o: &&ObjView| o.is_cut() && !o.is_bridge() && o.step == snap.step().id.0;
    for o in snap.objects.iter().filter(cut) {
        let unit = tops.get(&ObjectId(o.id)).map_or(o.id, |g| g.0);
        if packed.contains(&o.id) || packed.contains(&unit) {
            let Some(b) = o.bounds() else { continue };
            let all = units.entry(unit).or_insert(b);
            *all = all.union(b);
        }
    }
    let mut boxes: Vec<Rect> = units.into_values().collect();
    boxes.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    // Boxes that only touch do so by boxes too, without a distance.
    let reaches = |a: &Rect, b: &Rect| {
        let both = a.intersect(*b);
        both.width() > 0.01 && both.height() > 0.01
    };
    boxes.iter().enumerate().any(|(n, a)| {
        let next = boxes[n + 1..].iter().take_while(|b| b.x0 < a.x1);
        next.into_iter().any(|b| reaches(a, b))
    })
}

/// What the card says about a result: what it saves, or why it is by boxes.
pub fn said(shown: &ArrangePreview) -> Option<String> {
    match (shown.saved(), shown.why_boxes()) {
        (Some(saved), _) => Some(saving(&saved)),
        (None, Some(why)) => Some(why_boxes(why).to_string()),
        (None, None) => None,
    }
}

/// What by shape saves, in a short sentence.
pub fn saving(saved: &Saved) -> String {
    match (saved.more, saved.percent()) {
        (1, _) => "1 more fits than by boxes.".into(),
        (0, 0) => "By shape saves almost nothing here.".into(),
        (0, percent) => format!("{percent} % shorter than by boxes."),
        (more, _) => format!("{more} more fit than by boxes."),
    }
}

/// Why it is by boxes although by shape was picked, in a short sentence.
pub fn why_boxes(why: WhyBoxes) -> &'static str {
    match why {
        WhyBoxes::NotBetter => "By shape saves nothing here.",
        WhyBoxes::TooMuchWork => "Too many shapes to do this by shape. Arranged by boxes.",
        WhyBoxes::Stopped => "By shape was stopped. Arranged by boxes.",
        WhyBoxes::AsOne => {
            "Mirror is set to Whole layout, so next to earlier cuts this goes by boxes."
        }
        WhyBoxes::NearEarlierCuts => {
            "By shape comes too near to an earlier cut. Arranged by boxes."
        }
        WhyBoxes::WeedingNearEarlierCuts => {
            "By shape the weeding lines come too near to an earlier cut. Arranged by boxes."
        }
    }
}
