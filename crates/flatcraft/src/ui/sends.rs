//! The window's sends on their way: every Send queues its job on the
//! runner and returns at once
//! (`flatcraft_engine::unlocked::queue_window_send`); a job whose plan
//! was no longer the document's is queued as Preparing and planned
//! there. The window never waits on the runner. It takes the reply of
//! each job when it has found its place (the toast, the "How did it go?"
//! question, the test cut card): a file job when it is written, waits
//! for a folder or is queued behind a job that waits for the person; a
//! knife job when it is queued or waits for its start check.
//!
//! The runner tells the window about every change of a job with a repaint
//! ([`Sends::listen`]), so the window shows jobs as they move without
//! polling.

use std::sync::{Arc, Weak};

use flatcraft_engine::CommandError;
use flatcraft_engine::jobs::send::{Sent, prepared_reply};
use flatcraft_engine::jobs::{JobId, JobRunner};

/// A send of the window that the runner prepares.
#[derive(Debug, Clone, PartialEq)]
pub struct Pending {
    pub id: JobId,
    pub doc_id: u64,
    /// The document's material at the click: its test cut card folds
    /// when the send went through.
    pub material: Option<String>,
}

/// The sends that wait for their reply, and the runner the window
/// listens to.
#[derive(Default)]
pub struct Sends {
    pending: Vec<Pending>,
    listening: Option<Weak<JobRunner>>,
}

impl std::fmt::Debug for Sends {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sends")
            .field("pending", &self.pending)
            .finish_non_exhaustive()
    }
}

impl Sends {
    /// Waits for the reply of `pending`.
    pub fn watch(&mut self, pending: Pending) {
        self.pending.push(pending);
    }

    /// True while a send waits for its reply.
    pub fn busy(&self) -> bool {
        !self.pending.is_empty()
    }

    /// True while a send of the document `doc_id` waits for its reply.
    pub fn sending(&self, doc_id: u64) -> bool {
        self.pending.iter().any(|p| p.doc_id == doc_id)
    }

    /// Asks `ctx` for a frame at every change of a job of `runner`. Only
    /// a repaint: a listener runs on the runner's threads and must never
    /// take the session lock. A new runner (tests swap it) gets its own.
    pub fn listen(&mut self, runner: &Arc<JobRunner>, ctx: &egui::Context) {
        let current = self
            .listening
            .as_ref()
            .is_some_and(|w| std::ptr::eq(w.as_ptr(), Arc::as_ptr(runner)));
        if current {
            return;
        }
        let ctx = ctx.clone();
        runner.on_change(Box::new(move || ctx.request_repaint()));
        self.listening = Some(Arc::downgrade(runner));
    }

    /// The sends whose reply is there, with it. Never call it while
    /// holding the session lock.
    pub fn take_ready(&mut self, runner: &JobRunner) -> Vec<(Pending, Result<Sent, CommandError>)> {
        let mut ready = Vec::new();
        self.pending
            .retain(|p| match prepared_reply(runner, p.id, p.doc_id) {
                Some(reply) => {
                    ready.push((p.clone(), reply));
                    false
                }
                None => true,
            });
        ready
    }
}
