//! The Offset card's live preview: the would-be outlines, made on a worker
//! thread with the engine's own `offset::outline` from the very params OK
//! sends, so the preview and the result cannot differ. A frame never
//! waits for it. The newest ask wins: a running job for something else is
//! left to finish and its answer is dropped, and while a new one works the
//! last result for the same document and selection stays on screen.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use flatcraft_core::document::{Object, ObjectId};
use flatcraft_engine::commands::offset::{NOT_TRACED, NOTHING_TO_OUTLINE, OffsetParams};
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

/// One unit's sources as the outline sees them: cheap copies (their
/// geometry is shared), with the unit's name for a refusal.
#[derive(Debug, Clone)]
pub struct Unit {
    pub name: String,
    pub sources: Vec<Object>,
}

/// What a preview is made from: the units, whether one outline goes
/// around all of them, and the settings.
#[derive(Debug, Clone)]
pub struct Request {
    pub units: Vec<Unit>,
    pub one_outline: bool,
    pub params: Params,
}

/// What the worker made: the outlines OK would make, or why OK would be
/// refused (the engine's text).
#[derive(Debug, Clone, Default)]
pub struct Made {
    pub outlines: Vec<Arc<Outline>>,
    pub refused: Option<String>,
}

/// Makes the preview of `req` as `object.offset` makes its outlines:
/// every unit must have something to outline, then one outline per unit,
/// or one around all. Runs on the worker: the input is built here too.
pub fn make(req: &Request, outliner: &dyn Fn(&Input) -> Arc<Outline>) -> Made {
    let mut inputs = Vec::with_capacity(req.units.len());
    for u in &req.units {
        let refs: Vec<&Object> = u.sources.iter().collect();
        let input = offset::input_of(&refs, req.params);
        if input.area.is_empty() && input.lines.is_empty() {
            return Made {
                outlines: Vec::new(),
                refused: Some(NOTHING_TO_OUTLINE.replace("{name}", &u.name)),
            };
        }
        inputs.push(input);
    }
    if req.one_outline && req.units.len() > 1 {
        let mut all: Vec<&Object> = Vec::new();
        for o in req.units.iter().flat_map(|u| u.sources.iter()) {
            if !all.iter().any(|x| x.id == o.id) {
                all.push(o);
            }
        }
        inputs = vec![offset::input_of(&all, req.params)];
    }
    Made {
        outlines: inputs.iter().map(outliner).collect(),
        refused: None,
    }
}

/// A job on the worker: its key, where its outlines arrive, and the flag
/// it sets when its thread ends.
struct Running {
    key: PreviewKey,
    rx: mpsc::Receiver<Made>,
    ended: Arc<AtomicBool>,
}

/// The preview's last result and its worker.
pub struct OffsetPreview {
    done: Option<(PreviewKey, Made)>,
    running: Option<Running>,
    /// The newest job asked for while another one runs.
    queued: Option<(PreviewKey, Request)>,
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
            .field(
                "done",
                &self.done.as_ref().map(|(k, m)| (k, m.outlines.len())),
            )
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

    /// Says `key` is the one wanted now. True when it was asked already
    /// (see [`OffsetPreview::asked`]): then a newer job waiting or running
    /// is not needed any more (the person went back to these values).
    pub fn want(&mut self, key: &PreviewKey) -> bool {
        if !self.asked(key) {
            return false;
        }
        if self.queued.as_ref().is_some_and(|(k, _)| k != key) {
            self.queued = None;
        }
        if self.running.as_ref().is_some_and(|r| &r.key != key) {
            self.leave_running();
        }
        true
    }

    /// Asks for the preview of `req` for `key`. The latest ask wins: one
    /// waiting is replaced, and a running job for another key is left to
    /// finish and its answer dropped.
    pub fn ask(&mut self, ctx: &egui::Context, key: PreviewKey, req: Request) {
        self.ctx = Some(ctx.clone());
        if self.want(&key) {
            return;
        }
        if req.units.is_empty() {
            self.queued = None;
            self.leave_running();
            self.done = Some((key, Made::default()));
            return;
        }
        self.queued = Some((key, req));
        self.pump();
    }

    /// Takes a finished job and starts the waiting one. Never waits.
    pub fn poll(&mut self) {
        if let Some(r) = &self.running {
            match r.rx.try_recv() {
                Ok(made) => {
                    if let Some(r) = self.running.take() {
                        self.done = Some((r.key, made));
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

    /// Drops the job that waits (the card closed). A running one still
    /// lands.
    pub fn drop_waiting(&mut self) {
        self.queued = None;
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
            .map(|(k, m)| (m.outlines.as_slice(), k == key))
    }

    /// Why OK would be refused for `key` itself, as the preview found it.
    pub fn refused(&self, key: &PreviewKey) -> Option<&str> {
        self.done
            .as_ref()
            .filter(|(k, _)| k == key)
            .and_then(|(_, m)| m.refused.as_deref())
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
        let (Some((key, req)), Some(ctx)) = (self.queued.take(), self.ctx.clone()) else {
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
                let _ = tx.send(make(&req, &*outliner));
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

/// The settings of the open card; `None` when its distance is out of
/// range: OK is refused then, and nothing is previewed.
fn settings(op: &OffsetParams) -> Option<Params> {
    (op.distance_mm.is_finite() && flatcraft_core::offset::DISTANCE_MM.contains(&op.distance_mm))
        .then(|| Params {
            distance_mm: op.distance_mm,
            side: op.side.into(),
            corners: op.corners.into(),
            ends: op.ends.map(Into::into),
            fill_holes: op.fill_holes.unwrap_or(true),
        })
}

/// The engine's refusal for a picture among the sources that is not
/// traced yet. Cheap: asked every frame.
fn untraced(snap: &Snapshot) -> Option<String> {
    snap.units()
        .into_iter()
        .flat_map(|u| sources_of_unit(snap, u))
        .filter_map(|id| snap.object(id))
        .find(|o| o.raster() && o.geometry.is_empty())
        .map(|o| NOT_TRACED.replace("{name}", &o.name))
}

/// What the preview of the open Offset card is made from: copies of the
/// units' sources (their geometry is shared). `None` for another card or
/// a distance out of range.
pub fn request(snap: &Snapshot, p: &ArrangePanel) -> Option<Request> {
    let (_, op) = offset_params(snap, p)?;
    let params = settings(&op)?;
    let units = snap
        .units()
        .into_iter()
        .map(|u| Unit {
            name: snap.name_of(u).unwrap_or_default(),
            sources: sources_of_unit(snap, u)
                .iter()
                .filter_map(|id| snap.object(*id))
                .map(|o| {
                    let mut x =
                        Object::shape_only(o.geometry.clone(), o.local_bounds, o.transform, o.cut);
                    x.id = ObjectId(o.id);
                    x
                })
                .collect(),
        })
        .collect();
    Some(Request {
        units,
        one_outline: op.one_outline,
        params,
    })
}

/// Why OK would be refused, as the preview sees it: a picture that is
/// not traced yet, a unit with nothing to outline, or an outline that
/// leaves nothing. `None` while it is not known yet.
fn why(snap: &Snapshot, p: &ArrangePanel, preview: &OffsetPreview) -> Option<String> {
    let k = key(snap, p)?;
    if let Some(why) = untraced(snap) {
        return Some(why);
    }
    if let Some(why) = preview.refused(&k) {
        return Some(why.to_string());
    }
    preview
        .shown(&k)
        .is_some_and(|(o, exact)| exact && o.iter().any(|x| x.is_empty()))
        .then(|| EMPTY.to_string())
}

/// The originals the open Offset card leaves uncut (its Cut the original
/// too is off): they are drawn faint, as they will be. Empty for another
/// card, while Offset is dimmed, and while OK would be refused.
pub fn greyed(snap: &Snapshot, p: &ArrangePanel, preview: &OffsetPreview) -> Vec<u64> {
    if p.kind.tool().blocked(snap).is_some() || why(snap, p, preview).is_some() {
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
/// made now, and why OK would be refused. Asks for the preview when these
/// values have none yet.
pub fn card_state(
    ctx: &egui::Context,
    preview: &mut OffsetPreview,
    snap: &Snapshot,
    p: &ArrangePanel,
) -> (bool, Option<String>) {
    let Some(k) = key(snap, p) else {
        return (false, None);
    };
    if let Some(why) = untraced(snap) {
        return (preview.busy(), Some(why));
    }
    // Only new values build a request: the same ones cost a lookup.
    if !preview.want(&k)
        && let Some(req) = request(snap, p)
    {
        preview.ask(ctx, k, req);
    }
    (preview.busy(), why(snap, p, preview))
}
