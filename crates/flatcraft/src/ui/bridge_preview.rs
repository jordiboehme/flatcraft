//! The bridges' preview worker: the waste of the document's cut, which
//! the Bridge tool reads to show where a bridge holds. Building it needs
//! the cut geometry, so it never runs in a frame. One job runs at a time;
//! a newer ask stops a running one for another revision and waits for it
//! to end. The window takes the result on every frame and offers the cut
//! geometry the worker built back to the document's cache.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use flatcraft_engine::bridge::span::Waste;
use flatcraft_engine::job::JobInput;

/// The name of the worker thread.
pub const WORKER: &str = "flatcraft-bridges";

/// What a waste is for: the document and its revision.
pub type WasteKey = (u64, u64);

/// A job on the worker: its key, where its answer arrives, and the flag
/// that stops it.
struct Running {
    key: WasteKey,
    rx: mpsc::Receiver<Option<(Arc<Waste>, JobInput)>>,
    stop: Arc<AtomicBool>,
}

/// The last waste and its worker.
#[derive(Default)]
pub struct BridgePreview {
    done: Option<(WasteKey, Arc<Waste>)>,
    running: Option<Running>,
    /// The newest ask, while another job runs.
    queued: Option<(WasteKey, JobInput)>,
    /// A key whose worker could not start or died: not tried again.
    failed: Option<WasteKey>,
    /// For starting a waiting job from `poll`.
    ctx: Option<egui::Context>,
    /// How many jobs were started (tests).
    pub started: u64,
}

/// A copy keeps the result but not the worker.
impl Clone for BridgePreview {
    fn clone(&self) -> Self {
        Self {
            done: self.done.clone(),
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

    /// A job runs or waits.
    pub fn busy(&self) -> bool {
        self.running.is_some() || self.queued.is_some()
    }

    /// Takes a finished job and starts the waiting one. Returns the input
    /// of a finished job with its document and revision, so its cut
    /// geometry goes back into the document's cache. Never waits.
    pub fn poll(&mut self, ctx: &egui::Context) -> Option<(u64, u64, JobInput)> {
        self.ctx = Some(ctx.clone());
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
        offer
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
