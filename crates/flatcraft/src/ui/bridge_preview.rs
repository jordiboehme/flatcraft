//! The bridges' preview worker. It makes two things, and neither ever
//! in a frame, as both need the cut geometry:
//!
//! - the waste of the document's cut, which the Bridge tool reads to show
//!   where a bridge holds. One job runs at a time; a newer ask stops a
//!   running one for another revision and waits for it to end.
//! - the plan of the Auto bridges card: where `object.auto_bridges` would
//!   put its bridges, made with the engine's own `bridge::auto::plan`
//!   from the very params OK sends, so the preview and the result cannot
//!   differ. The newest ask wins: a running plan for something else is
//!   left to finish and its answer dropped (as the Offset card's preview,
//!   `offset_preview`).
//!
//! The window takes the results on every frame and offers the cut
//! geometry the worker built back to the document's cache.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use flatcraft_core::document::ObjectId;
use flatcraft_engine::bridge::auto::{self, Plan, Settings};
use flatcraft_engine::bridge::span::Waste;
use flatcraft_engine::commands::bridge::AutoBridgesParams;
use flatcraft_engine::job::JobInput;

use super::arrange::{ArrangePanel, PanelKind};
use super::prepare::Snapshot;

/// The name of the worker thread.
pub const WORKER: &str = "flatcraft-bridges";

/// What a waste is for: the document and its revision.
pub type WasteKey = (u64, u64);

/// What a plan is made for: the document, its revision, the selection
/// and the card's params as JSON text.
pub type PreviewKey = (u64, u64, Vec<u64>, String);

/// Makes one plan: `bridge::auto::plan`; tests replace it (a slow one).
pub type Planner = Arc<dyn Fn(&JobInput, &[ObjectId], &Settings, bool) -> Plan + Send + Sync>;

/// How many plans left to finish may still run before a newer one waits
/// for them: a plan cannot stop halfway, so a burst of edits never piles
/// up threads.
const MAX_LEFT: usize = 2;

/// The note and OK's reason when the plan places no bridge.
pub const NOTHING: &str = "Nothing to bridge: no part falls out here.";

/// What a plan is made from: the document's job input, the objects whose
/// islands it holds, the settings and Replace.
#[derive(Debug, Clone)]
pub struct PlanAsk {
    pub input: JobInput,
    pub ids: Vec<ObjectId>,
    pub settings: Settings,
    pub replace: bool,
}

/// A plan on the worker: its key, where its answer arrives (the plan and
/// the input, whose cut geometry goes back into the cache), and the flag
/// it sets when its thread ends.
struct PlanJob {
    key: PreviewKey,
    rx: mpsc::Receiver<(Arc<Plan>, JobInput)>,
    ended: Arc<AtomicBool>,
}

/// A job on the worker: its key, where its answer arrives, and the flag
/// that stops it.
struct Running {
    key: WasteKey,
    rx: mpsc::Receiver<Option<(Arc<Waste>, JobInput)>>,
    stop: Arc<AtomicBool>,
}

/// The last waste and plan, and their worker.
pub struct BridgePreview {
    done: Option<(WasteKey, Arc<Waste>)>,
    running: Option<Running>,
    /// The newest ask, while another job runs.
    queued: Option<(WasteKey, JobInput)>,
    /// A key whose worker could not start or died: not tried again.
    failed: Option<WasteKey>,
    /// The last plan, with its key.
    plan_done: Option<(PreviewKey, Arc<Plan>)>,
    plan_running: Option<PlanJob>,
    /// The newest plan asked for while another one runs.
    plan_queued: Option<(PreviewKey, PlanAsk)>,
    /// The ended-flags of plans left to finish; their answers are dropped.
    plan_left: Vec<Arc<AtomicBool>>,
    /// A plan whose worker could not start or died: not tried again for
    /// the same key.
    plan_failed: Option<PreviewKey>,
    planner: Planner,
    /// For starting a waiting job from `poll`.
    ctx: Option<egui::Context>,
    /// How many waste jobs were started (tests).
    pub started: u64,
    /// How many plans were started (tests).
    pub plans_started: u64,
}

impl Default for BridgePreview {
    fn default() -> Self {
        Self {
            done: None,
            running: None,
            queued: None,
            failed: None,
            plan_done: None,
            plan_running: None,
            plan_queued: None,
            plan_left: Vec::new(),
            plan_failed: None,
            planner: Arc::new(auto::plan),
            ctx: None,
            started: 0,
            plans_started: 0,
        }
    }
}

/// A copy keeps the results but not the worker.
impl Clone for BridgePreview {
    fn clone(&self) -> Self {
        Self {
            done: self.done.clone(),
            plan_done: self.plan_done.clone(),
            planner: self.planner.clone(),
            ..Self::default()
        }
    }
}

impl std::fmt::Debug for BridgePreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BridgePreview")
            .field("done", &self.done.as_ref().map(|(k, _)| k))
            .field("running", &self.running.as_ref().map(|r| r.key))
            .field("queued", &self.queued.as_ref().map(|q| q.0))
            .field("plan_done", &self.plan_done.as_ref().map(|(k, _)| k))
            .field("plan_running", &self.plan_running.as_ref().map(|r| &r.key))
            .field("plan_queued", &self.plan_queued.as_ref().map(|q| &q.0))
            .field("plan_left", &self.plan_left.len())
            .finish_non_exhaustive()
    }
}

impl BridgePreview {
    /// The waste of `doc_id` at revision `rev` is there, made, waiting or
    /// failed: there is nothing to ask.
    pub fn asked(&self, doc_id: u64, rev: u64) -> bool {
        let key = (doc_id, rev);
        self.done.as_ref().is_some_and(|(k, _)| *k == key)
            || self.running.as_ref().is_some_and(|r| r.key == key)
            || self.queued.as_ref().is_some_and(|(k, _)| *k == key)
            || self.failed == Some(key)
    }

    /// Asks for the waste of the snapshot's document at its revision,
    /// worked out from `input` (an input of that document at that
    /// revision, seeded with its cached cut geometry). The latest ask
    /// wins: a running job for another revision is stopped.
    pub fn ask_waste(
        &mut self,
        ctx: &egui::Context,
        snap: &super::prepare::Snapshot,
        input: JobInput,
    ) {
        self.ctx = Some(ctx.clone());
        if self.asked(snap.doc_id, snap.doc_rev) {
            return;
        }
        let key = (snap.doc_id, snap.doc_rev);
        if let Some(r) = &self.running
            && r.key != key
        {
            r.stop.store(true, Ordering::SeqCst);
        }
        self.queued = Some((key, input));
        self.pump();
    }

    /// The waste of `doc_id` at revision `rev`, once the worker made it.
    pub fn waste(&self, doc_id: u64, rev: u64) -> Option<Arc<Waste>> {
        self.done
            .as_ref()
            .filter(|(k, _)| *k == (doc_id, rev))
            .map(|(_, w)| w.clone())
    }

    /// A job runs or waits, a waste or a plan. A plan left to finish
    /// does not count: nothing of it lands.
    pub fn busy(&self) -> bool {
        self.running.is_some()
            || self.queued.is_some()
            || self.plan_running.is_some()
            || self.plan_queued.is_some()
    }

    /// Takes the finished jobs and starts the waiting ones. Returns the
    /// input of each finished job with its document and revision, so its
    /// cut geometry goes back into the document's cache. Never waits.
    pub fn poll(&mut self, ctx: &egui::Context) -> Vec<(u64, u64, JobInput)> {
        self.ctx = Some(ctx.clone());
        let mut offers = self.poll_plan();
        let mut offer = None;
        if let Some(r) = &self.running {
            match r.rx.try_recv() {
                Ok(answer) => {
                    if let Some(r) = self.running.take()
                        && let Some((waste, input)) = answer
                    {
                        offer = Some((r.key.0, r.key.1, input));
                        self.done = Some((r.key, waste));
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
                // The worker died: this revision is not tried again.
                Err(mpsc::TryRecvError::Disconnected) => {
                    if let Some(r) = self.running.take() {
                        self.failed = Some(r.key);
                    }
                }
            }
        }
        self.pump();
        offers.extend(offer);
        offers
    }

    /// Starts the waiting job once the worker is free.
    fn pump(&mut self) {
        if self.running.is_some() {
            return;
        }
        let (Some((key, input)), Some(ctx)) = (self.queued.take(), self.ctx.clone()) else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let spawned = std::thread::Builder::new()
            .name(WORKER.into())
            .spawn(move || {
                // Asks for a frame when it ends, also when it panics.
                struct Ended(egui::Context);
                impl Drop for Ended {
                    fn drop(&mut self) {
                        self.0.request_repaint();
                    }
                }
                let _ended = Ended(ctx);
                let answer = input
                    .cut_geometry_until(&|| stopped.load(Ordering::SeqCst))
                    .map(|g| (g.waste_now(&input.objects), input));
                let _ = tx.send(answer);
            });
        match spawned {
            Ok(_) => {
                self.started += 1;
                self.running = Some(Running { key, rx, stop });
            }
            Err(e) => {
                eprintln!("flatcraft: cannot start the bridge preview: {e}");
                self.failed = Some(key);
            }
        }
    }
}

// ---------------------------------------------------------------- plans

impl BridgePreview {
    /// Makes plans with `f` instead of `bridge::auto::plan` (tests).
    pub fn set_planner(
        &mut self,
        f: impl Fn(&JobInput, &[ObjectId], &Settings, bool) -> Plan + Send + Sync + 'static,
    ) {
        self.planner = Arc::new(f);
    }

    /// The plan of `key` is shown, made, waiting or failed: there is
    /// nothing to ask.
    pub fn plan_asked(&self, key: &PreviewKey) -> bool {
        self.plan_done.as_ref().is_some_and(|(k, _)| k == key)
            || self.plan_running.as_ref().is_some_and(|r| &r.key == key)
            || self.plan_queued.as_ref().is_some_and(|(k, _)| k == key)
            || self.plan_failed.as_ref() == Some(key)
    }

    /// Says `key` is the one wanted now. True when it was asked already
    /// (see [`BridgePreview::plan_asked`]): then a newer job waiting or
    /// running is not needed any more (the person went back to these
    /// values).
    fn want(&mut self, key: &PreviewKey) -> bool {
        if !self.plan_asked(key) {
            return false;
        }
        if self.plan_queued.as_ref().is_some_and(|(k, _)| k != key) {
            self.plan_queued = None;
        }
        if self.plan_running.as_ref().is_some_and(|r| &r.key != key) {
            self.leave_running();
        }
        true
    }

    /// Asks for the plan of `ask` for `key`. The latest ask wins: one
    /// waiting is replaced, and a running job for another key is left to
    /// finish and its answer dropped.
    pub fn ask_plan(&mut self, ctx: &egui::Context, key: PreviewKey, ask: PlanAsk) {
        self.ctx = Some(ctx.clone());
        if self.want(&key) {
            return;
        }
        self.plan_queued = Some((key, ask));
        self.pump_plan();
    }

    /// The plan of `key` itself, once the worker made it.
    pub fn current(&self, key: &PreviewKey) -> Option<&Arc<Plan>> {
        self.plan_done
            .as_ref()
            .filter(|(k, _)| k == key)
            .map(|(_, p)| p)
    }

    /// The last plan for the document and selection of `key`: the plan
    /// of `key` itself, or while the next one is made, the one before.
    pub fn shown(&self, key: &PreviewKey) -> Option<&Arc<Plan>> {
        let busy = self.plan_running.is_some() || self.plan_queued.is_some();
        self.plan_done
            .as_ref()
            .filter(|(k, _)| k == key || (busy && k.0 == key.0 && k.2 == key.2))
            .map(|(_, p)| p)
    }

    /// Drops the plan that waits (the card closed). A running one still
    /// lands.
    pub fn drop_waiting(&mut self) {
        self.plan_queued = None;
    }

    /// What the Auto bridges card shows of its preview this frame: whether
    /// the plan is made now, and why OK would be refused (no job input, or
    /// a plan that places no bridge). Asks for the plan when these values
    /// have none yet; the job input is the snapshot's (the window takes
    /// one while the card is open).
    pub fn card_state(
        &mut self,
        ctx: &egui::Context,
        snap: &Snapshot,
        panel: &ArrangePanel,
    ) -> (bool, Option<String>) {
        let Some((key, params)) = request(snap, panel) else {
            return (false, None);
        };
        // The selection is in another step: nothing to plan, OK says why.
        if let Some(why) = &snap.bridge_refusal {
            return (false, Some(why.clone()));
        }
        let input = match &snap.job_input {
            Some(Ok(input)) => input,
            Some(Err(e)) => return (false, Some(e.to_string())),
            // No input in this snapshot: the next one has it.
            None => {
                ctx.request_repaint();
                return (true, None);
            }
        };
        // Only new values build an ask: the same ones cost a lookup.
        if !self.want(&key) {
            let ids = snap.bridge_chosen.iter().map(|i| ObjectId(*i)).collect();
            let ask = PlanAsk {
                input: input.clone(),
                ids,
                settings: settings(&params),
                replace: params.replace,
            };
            self.ask_plan(ctx, key.clone(), ask);
        }
        let working = self.current(&key).is_none() && self.plan_failed.as_ref() != Some(&key);
        let refused = self.current(&key).and_then(|p| refusal(p));
        (working, refused)
    }

    /// Takes a finished plan and starts the waiting one. Returns the input
    /// of a plan that landed, with its document and revision.
    fn poll_plan(&mut self) -> Vec<(u64, u64, JobInput)> {
        let mut offers = Vec::new();
        if let Some(r) = &self.plan_running {
            match r.rx.try_recv() {
                Ok((plan, input)) => {
                    if let Some(r) = self.plan_running.take() {
                        offers.push((r.key.0, r.key.1, input));
                        self.plan_done = Some((r.key, plan));
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
                // The worker died: the last plan stays, and this key is
                // not tried again.
                Err(mpsc::TryRecvError::Disconnected) => {
                    if let Some(r) = self.plan_running.take() {
                        self.plan_failed = Some(r.key);
                    }
                }
            }
        }
        self.pump_plan();
        offers
    }

    /// Lets the running plan finish on its own; its answer is dropped.
    fn leave_running(&mut self) {
        if let Some(r) = self.plan_running.take() {
            self.plan_left.push(r.ended);
        }
    }

    /// Starts the waiting plan, after leaving the running one (of an
    /// older key) to finish, unless too many left ones still run: then it
    /// waits, and the running one still lands.
    fn pump_plan(&mut self) {
        self.plan_left.retain(|ended| !ended.load(Ordering::SeqCst));
        if self.plan_queued.is_none() {
            return;
        }
        if self.plan_left.len() + usize::from(self.plan_running.is_some()) > MAX_LEFT {
            return;
        }
        self.leave_running();
        let (Some((key, ask)), Some(ctx)) = (self.plan_queued.take(), self.ctx.clone()) else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let ended = Arc::new(AtomicBool::new(false));
        let ended_flag = ended.clone();
        let planner = self.planner.clone();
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
                let plan = planner(&ask.input, &ask.ids, &ask.settings, ask.replace);
                let _ = tx.send((Arc::new(plan), ask.input));
            });
        match spawned {
            Ok(_) => {
                self.plans_started += 1;
                self.plan_running = Some(PlanJob { key, rx, ended });
            }
            Err(e) => {
                eprintln!("flatcraft: cannot start the Auto bridges preview: {e}");
                self.plan_failed = Some(key);
            }
        }
    }
}

/// The key of the open Auto bridges card's plan and the params OK sends;
/// `None` for another card, or params the command would not take.
pub fn request(snap: &Snapshot, p: &ArrangePanel) -> Option<(PreviewKey, AutoBridgesParams)> {
    if p.kind != PanelKind::AutoBridges {
        return None;
    }
    let (_, params) = p.params(snap);
    let parsed: AutoBridgesParams = serde_json::from_value(params.clone()).ok()?;
    let key = (
        snap.doc_id,
        snap.doc_rev,
        snap.selection.iter().copied().collect(),
        params.to_string(),
    );
    Some((key, parsed))
}

/// The key of the open Auto bridges card's plan.
pub fn key(snap: &Snapshot, p: &ArrangePanel) -> Option<PreviewKey> {
    request(snap, p).map(|(k, _)| k)
}

/// The settings of `object.auto_bridges` with `p`.
fn settings(p: &AutoBridgesParams) -> Settings {
    Settings {
        width_mm: p.width_mm,
        direction: p.direction,
        per_island: p.per_island,
        join_pieces: p.join_pieces,
    }
}

/// Why OK would add nothing with `plan`: it places no bridge. The note
/// says why: no island, or none a bridge reaches.
pub fn refusal(plan: &Plan) -> Option<String> {
    plan.bridges
        .is_empty()
        .then(|| note(plan).unwrap_or_else(|| NOTHING.into()))
}

/// The card's note for `plan`: what it holds, or the islands it leaves.
/// `None` when it found no island.
pub fn note(plan: &Plan) -> Option<String> {
    let n = plan.unreached.len();
    if n > 0 {
        return Some(if n == 1 {
            "1 island has no place for a bridge. Move it or draw one by hand.".into()
        } else {
            format!("{n} islands have no place for a bridge. Move them or draw bridges by hand.")
        });
    }
    if plan.one_only > 0 {
        let n = plan.one_only;
        return Some(if n == 1 {
            "1 island gets one bridge: there is no room for a second.".into()
        } else {
            format!("{n} islands get one bridge: there is no room for a second.")
        });
    }
    if plan.islands == 0 {
        return None;
    }
    let islands = match plan.islands {
        1 => "1 island".to_string(),
        i => format!("{i} islands"),
    };
    let bridges = match plan.bridges.len() {
        1 => "1 bridge".to_string(),
        b => format!("{b} bridges"),
    };
    Some(format!("Holds {islands} with {bridges}."))
}
