//! Handwriting in the window: it is written on a worker ([`worker`]), and
//! the finished lines show on the mat at once ([`preview`]). All of it is
//! window state: no command, save, undo step, export or job can see a line
//! before the whole writing is stored.

pub mod preview;
pub mod worker;

use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::Duration;

use flatcraft_engine::Session;
use flatcraft_engine::handwriting::Pace;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;

pub use preview::Preview;
pub use worker::{Ended, Running, Worker};

use super::prepare::Snapshot;

/// How often the window looks how far the writing is.
const LOOK: Duration = Duration::from_millis(100);

/// What the window knows of handwriting between frames.
#[derive(Debug, Default)]
pub struct HandwritingState {
    /// Writes for the person.
    pub worker: Worker,
    /// The agent that writes by hand now, in any document.
    pub agent: Option<AgentWriting>,
    /// How the last writing of the window ended, until somebody takes it.
    pub ended: Option<Ended>,
    placed: preview::Cache,
}

/// A copy has neither the worker nor what it writes.
impl Clone for HandwritingState {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl HandwritingState {
    /// What the canvas draws in place of the old writing now.
    pub fn preview(&mut self, snap: &Snapshot) -> Option<Preview> {
        let shown = self.worker.shown();
        let preview = shown.and_then(|run| preview::preview(&run, snap, &mut self.placed));
        if preview.is_none() {
            self.worker.forget_landed();
        }
        preview
    }

    /// How many times the lines were placed on their page (tests).
    pub fn placed(&self) -> usize {
        self.placed.made
    }

    /// Looks whether an agent writes now. While somebody else has the
    /// session it stays as it was, and a later frame looks.
    pub fn look_at_agent(&mut self, ctx: &egui::Context, session: &SharedSession) {
        let Some(at_work) = try_lock(session).map(|s| s.handwriter.at_work()) else {
            ctx.request_repaint_after(LOOK);
            return;
        };
        self.agent = match at_work {
            Some((Origin::Agent, pace)) => Some(AgentWriting {
                session: Arc::clone(session),
                pace,
            }),
            _ => None,
        };
        if self.agent.is_some() {
            ctx.request_repaint_after(LOOK);
        }
    }
}

/// An agent that writes by hand, as the window shows and stops it.
#[derive(Clone)]
pub struct AgentWriting {
    session: SharedSession,
    pace: Arc<Pace>,
}

impl std::fmt::Debug for AgentWriting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("AgentWriting").field(&self.pace).finish()
    }
}

impl AgentWriting {
    /// The number of the line at work, from 1; 0 before the first.
    pub fn line(&self) -> usize {
        self.pace.line()
    }

    /// How much of the new lines is written, from 0 to 1.
    pub fn progress(&self) -> f64 {
        self.pace.progress()
    }

    /// It was stopped and only has to give up its line.
    pub fn stopping(&self) -> bool {
        self.pace.is_stopped()
    }

    /// Stops this writing, never a later one. The agent gets the refusal
    /// of a stopped writing, unless it was stored a moment before.
    pub fn stop(&self) {
        stop(&self.session, &self.pace);
    }
}

/// The session lock when it is free right now.
fn try_lock(session: &Mutex<Session>) -> Option<MutexGuard<'_, Session>> {
    match session.try_lock() {
        Ok(s) => Some(s),
        Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

/// Stops the writing of `pace`, with the session lock when it is free: then
/// it is either stored already or never will be. Does not wait for the
/// lock, which a storing writer may hold for seconds.
fn stop(session: &Mutex<Session>, pace: &Pace) {
    let _lock = try_lock(session);
    pace.stop();
}
