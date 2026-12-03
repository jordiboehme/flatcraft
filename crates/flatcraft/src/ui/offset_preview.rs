//! The Offset card's live preview: the would-be outlines, made on a worker
//! thread with the engine's own `offset::outline` from the very params OK
//! sends, so the preview and the result cannot differ. A frame never
//! waits for it. The newest ask wins: a running job for something else is
//! left to finish and its answer is dropped, and while a new one works the
//! last result for the same document and selection stays on screen.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use flatcraft_core::document::Object;
use flatcraft_engine::commands::offset::OffsetParams;
use flatcraft_engine::offset::{self, Input, Outline, Params};
use serde_json::Value;

use super::arrange::{ArrangePanel, PanelKind};
use super::prepare::Snapshot;

/// What a preview is made for: the document, its revision, the selection
/// and the card's params as JSON text.
pub type PreviewKey = (u64, u64, Vec<u64>, String);

/// The card's header line while the preview is made.
pub const WORKING: &str = "Working it out...";
/// The note and OK's reason when the preview has no outline at all.
pub const EMPTY: &str = "Nothing is left at this distance. Try a smaller one, or Outside.";

/// The name of the worker thread.
pub const WORKER: &str = "flatcraft-offset";

/// How many jobs left to finish may still run before a newer one waits
/// for them: an outline cannot stop halfway, so a burst of edits never
/// piles up threads.
const MAX_LEFT: usize = 2;

/// Makes one outline: `offset::outline`; tests replace it (a slow one).
pub type Outliner = Arc<dyn Fn(&Input) -> Arc<Outline> + Send + Sync>;

/// A job on the worker: its key, where its outlines arrive, and the flag
/// it sets when its thread ends.
struct Running {
    key: PreviewKey,
    rx: mpsc::Receiver<Vec<Arc<Outline>>>,
    ended: Arc<AtomicBool>,
}

/// The preview's last result and its worker.
pub struct OffsetPreview {
    done: Option<(PreviewKey, Vec<Arc<Outline>>)>,
    running: Option<Running>,
    /// The newest job asked for while another one runs.
    queued: Option<(PreviewKey, Vec<Input>)>,
    /// The ended-flags of jobs left to finish; their answers are dropped.
    left: Vec<Arc<AtomicBool>>,
    /// A job whose worker could not start or died: not tried again for
    /// the same key.
    failed: Option<PreviewKey>,
    /// For starting a waiting job from `poll`.
    ctx: Option<egui::Context>,
    outliner: Outliner,
    /// How many jobs were started (tests).
    pub started: u64,
}

impl Default for OffsetPreview {
    fn default() -> Self {
        Self {
            done: None,
            running: None,
            queued: None,
            left: Vec::new(),
            failed: None,
            ctx: None,
            outliner: Arc::new(offset::outline),
            started: 0,
        }
    }
}

/// A copy keeps the result but not the worker.
impl Clone for OffsetPreview {
    fn clone(&self) -> Self {
        Self {
            done: self.done.clone(),
            outliner: self.outliner.clone(),
            ..Self::default()
        }
    }
}

impl std::fmt::Debug for OffsetPreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OffsetPreview")
            .field("done", &self.done.as_ref().map(|(k, o)| (k, o.len())))
            .field("running", &self.running.as_ref().map(|r| &r.key))
            .field("queued", &self.queued.as_ref().map(|q| &q.0))
            .field("left", &self.left.len())
            .finish_non_exhaustive()
    }
}

impl OffsetPreview {
    /// Makes outlines with `f` instead of `offset::outline` (tests).
    pub fn set_outliner(&mut self, f: impl Fn(&Input) -> Arc<Outline> + Send + Sync + 'static) {
        self.outliner = Arc::new(f);
    }

    /// The outlines of `key` are shown, made, waiting or failed: there is
    /// nothing to ask.
    pub fn asked(&self, key: &PreviewKey) -> bool {
        self.done.as_ref().is_some_and(|(k, _)| k == key)
            || self.running.as_ref().is_some_and(|r| &r.key == key)
            || self.queued.as_ref().is_some_and(|(k, _)| k == key)
            || self.failed.as_ref() == Some(key)
    }

    /// Asks for the outlines of `inputs`, one per input, for `key`. The
    /// latest ask wins: one waiting is replaced, and a running job for
    /// another key is left to finish and its answer dropped.
    pub fn ask(&mut self, ctx: &egui::Context, key: PreviewKey, inputs: Vec<Input>) {
        self.ctx = Some(ctx.clone());
        if self.asked(&key) {
            // Wanted again (the person went back to these values): a
            // newer job waiting or running is not needed any more.
            if self.queued.as_ref().is_some_and(|(k, _)| *k != key) {
                self.queued = None;
            }
            if self.running.as_ref().is_some_and(|r| r.key != key) {
                self.leave_running();
            }
            return;
        }
        if inputs.is_empty() {
            self.queued = None;
            self.leave_running();
            self.done = Some((key, Vec::new()));
            return;
        }
        self.queued = Some((key, inputs));
        self.pump();
    }

    /// Takes a finished job and starts the waiting one. Never waits.
    pub fn poll(&mut self) {
        if let Some(r) = &self.running {
            match r.rx.try_recv() {
                Ok(outlines) => {
                    if let Some(r) = self.running.take() {
                        self.done = Some((r.key, outlines));
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
                // The worker died: the last result stays, and this key is
                // not tried again.
                Err(mpsc::TryRecvError::Disconnected) => {
                    if let Some(r) = self.running.take() {
                        self.failed = Some(r.key);
                    }
                }
            }
        }
        self.pump();
    }

    /// A job runs or waits. One left to finish does not count: nothing of
    /// it lands.
    pub fn busy(&self) -> bool {
        self.running.is_some() || self.queued.is_some()
    }

    /// The last result for the document and selection of `key`, and
    /// whether it is for `key` itself. It stays on screen while a newer
    /// one works.
    pub fn shown(&self, key: &PreviewKey) -> Option<(&[Arc<Outline>], bool)> {
        self.done
            .as_ref()
            .filter(|(k, _)| k.0 == key.0 && k.2 == key.2)
            .map(|(k, o)| (o.as_slice(), k == key))
    }

    /// Lets the running job finish on its own; its answer is dropped.
    fn leave_running(&mut self) {
        if let Some(r) = self.running.take() {
            self.left.push(r.ended);
        }
    }

    /// Starts the waiting job, after leaving the running one (of an older
    /// key) to finish, unless too many left ones still run: then it waits,
    /// and the running one still lands.
    fn pump(&mut self) {
        self.left.retain(|ended| !ended.load(Ordering::SeqCst));
        if self.queued.is_none() {
            return;
        }
        // Counted whether a job runs or not: a job left when values went
        // back to the shown ones still runs too.
        if self.left.len() + usize::from(self.running.is_some()) > MAX_LEFT {
            return;
        }
        self.leave_running();
        let (Some((key, inputs)), Some(ctx)) = (self.queued.take(), self.ctx.clone()) else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let ended = Arc::new(AtomicBool::new(false));
        let ended_flag = ended.clone();
        let outliner = self.outliner.clone();
        let spawned = std::thread::Builder::new()
            .name(WORKER.into())
            .spawn(move || {
                // Says it ended and asks for a frame, also when it panics.
                struct Ended(Arc<AtomicBool>, egui::Context);
                impl Drop for Ended {
                    fn drop(&mut self) {
                        self.0.store(true, Ordering::SeqCst);
                        self.1.request_repaint();
                    }
                }
                let _ended = Ended(ended_flag, ctx);
                let outlines: Vec<Arc<Outline>> = inputs.iter().map(|i| outliner(i)).collect();
                let _ = tx.send(outlines);
            });
        match spawned {
            Ok(_) => {
                self.started += 1;
                self.running = Some(Running { key, rx, ended });
            }
            Err(e) => {
                eprintln!("flatcraft: cannot start the offset preview: {e}");
                self.failed = Some(key);
            }
        }
    }
}

/// The params OK sends for the open card, when it is the Offset card.
fn offset_params(snap: &Snapshot, p: &ArrangePanel) -> Option<(Value, OffsetParams)> {
    if p.kind != PanelKind::Offset {
        return None;
    }
    let (_, params) = p.params(snap);
    let parsed = serde_json::from_value(params.clone()).ok()?;
    Some((params, parsed))
}

/// The key of the open Offset card's preview; `None` for another card.
pub fn key(snap: &Snapshot, p: &ArrangePanel) -> Option<PreviewKey> {
    let (params, _) = offset_params(snap, p)?;
    Some((
        snap.doc_id,
        snap.doc_rev,
        snap.selection.iter().copied().collect(),
        params.to_string(),
    ))
}

/// The objects a unit's outline is made from, as `object.offset` takes
/// them: the object itself, or every object of the group except its
/// linked outlines whose sources all lie in the group.
fn sources_of_unit(snap: &Snapshot, unit: u64) -> Vec<u64> {
    let leaves = snap.leaves_of(unit);
    if !snap.is_group(unit) {
        return leaves;
    }
    let own_outline = |id: &u64| {
        snap.object(*id)
            .and_then(|o| o.offset.as_ref())
            .is_some_and(|f| f.sources.iter().all(|s| leaves.contains(&s.object.0)))
    };
    leaves
        .iter()
        .copied()
        .filter(|id| !own_outline(id))
        .collect()
}

/// The sources of each outline OK would make: one list per unit, or one
/// for all with One outline around all.
fn plans(snap: &Snapshot, one_outline: bool) -> Vec<Vec<u64>> {
    let per_unit: Vec<Vec<u64>> = snap
        .units()
        .into_iter()
        .map(|u| sources_of_unit(snap, u))
        .collect();
    if one_outline && per_unit.len() > 1 {
        let mut all = Vec::new();
        for id in per_unit.into_iter().flatten() {
            if !all.contains(&id) {
                all.push(id);
            }
        }
        vec![all]
    } else {
        per_unit
    }
}

/// The inputs of the outlines OK would make, one per outline. `None`
/// when the distance is out of range: OK is refused then, and nothing is
/// previewed. A unit with nothing to outline adds no input.
pub fn inputs(snap: &Snapshot, p: &ArrangePanel) -> Option<Vec<Input>> {
    let (_, op) = offset_params(snap, p)?;
    if !op.distance_mm.is_finite() || !flatcraft_core::offset::DISTANCE_MM.contains(&op.distance_mm)
    {
        return None;
    }
    let params = Params {
        distance_mm: op.distance_mm,
        side: op.side.into(),
        corners: op.corners.into(),
        fill_holes: op.fill_holes,
    };
    let mut out = Vec::new();
    for sources in plans(snap, op.one_outline) {
        let objects: Vec<Object> = sources
            .iter()
            .filter_map(|id| snap.object(*id))
            .map(|o| Object::shape_only(o.geometry.clone(), o.local_bounds, o.transform, o.cut))
            .collect();
        let refs: Vec<&Object> = objects.iter().collect();
        let input = offset::input_of(&refs, params);
        if !(input.area.is_empty() && input.lines.is_empty()) {
            out.push(input);
        }
    }
    Some(out)
}

/// The originals the open Offset card leaves uncut (its Cut the original
/// too is off): they are drawn faint, as they will be. Empty for another
/// card, while Offset is dimmed, and when the preview of these values
/// has no outline (OK is dimmed then).
pub fn greyed(snap: &Snapshot, p: &ArrangePanel, preview: &OffsetPreview) -> Vec<u64> {
    if p.kind.tool().blocked(snap).is_some() || key(snap, p).is_some_and(|k| empty(preview, &k)) {
        return Vec::new();
    }
    match offset_params(snap, p) {
        Some((_, op)) if !op.cut_original => {
            plans(snap, op.one_outline).into_iter().flatten().collect()
        }
        _ => Vec::new(),
    }
}

/// What the Offset card shows of its preview this frame: whether it is
/// made now, and whether the result for these values has no outline.
/// Asks for the preview when these values have none yet.
pub fn card_state(
    ctx: &egui::Context,
    preview: &mut OffsetPreview,
    snap: &Snapshot,
    p: &ArrangePanel,
) -> (bool, bool) {
    let Some(k) = key(snap, p) else {
        return (false, false);
    };
    if !preview.asked(&k) {
        match inputs(snap, p) {
            Some(i) => preview.ask(ctx, k.clone(), i),
            None => return (preview.busy(), false),
        }
    } else {
        preview.ask(ctx, k.clone(), Vec::new());
    }
    (preview.busy(), empty(preview, &k))
}

/// The preview of `key` itself is made, and none of its outlines is left.
fn empty(preview: &OffsetPreview, key: &PreviewKey) -> bool {
    preview
        .shown(key)
        .is_some_and(|(o, exact)| exact && !o.is_empty() && o.iter().all(|x| x.is_empty()))
}
