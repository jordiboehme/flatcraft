//! What an Arrange group by shape saves against by boxes, for the line in its
//! section. It takes as long as arranging the group by boxes, so a worker does
//! it: the lock is held only to copy the design.

use std::sync::{Arc, mpsc};

use flatcraft_core::document::ObjectId;
use flatcraft_engine::auto_group::shapes;
use flatcraft_engine::by_shape::Saved;
use flatcraft_engine::commands::knife_for;
use flatcraft_engine::cutgeom::Knife;
use flatcraft_engine::earlier::around::{Around, Seen};
use flatcraft_engine::session::DocState;
use flatcraft_mcp::SharedSession;

/// The name of the worker thread.
const WORKER: &str = "flatcraft-group-saving";

/// What it is worked out for.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub doc_id: u64,
    pub revision: u64,
    pub group: u64,
    pub knife: Knife,
    /// The earlier cuts it goes around.
    pub earlier: Seen,
}

impl Ask {
    fn of(s: &flatcraft_engine::Session, st: &DocState, group: u64) -> Self {
        Self {
            doc_id: st.id(),
            revision: st.revision(),
            group,
            knife: knife_for(&s.profiles, &st.document.job.plotter_id),
            earlier: Seen::of(s, st),
        }
    }
}

/// Works one out: for what, and what is saved. `None` when the design or the
/// group is gone. Tests replace it with one they can hold.
pub type Work = Arc<dyn Fn(&SharedSession, u64, u64) -> Option<(Ask, Option<Saved>)> + Send + Sync>;

type Done = Option<(Ask, Option<Saved>)>;

/// The last one and the worker.
pub struct GroupSaving {
    done: Done,
    running: Option<mpsc::Receiver<Done>>,
    work: Work,
    /// How often one was started (tests).
    pub started: u64,
}

impl Default for GroupSaving {
    fn default() -> Self {
        Self {
            done: None,
            running: None,
            work: Arc::new(work_out),
            started: 0,
        }
    }
}

/// A copy has neither the last one nor the worker.
impl Clone for GroupSaving {
    fn clone(&self) -> Self {
        Self {
            work: Arc::clone(&self.work),
            ..Self::default()
        }
    }
}

impl std::fmt::Debug for GroupSaving {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GroupSaving")
            .field("done", &self.done)
            .field("busy", &self.busy())
            .finish_non_exhaustive()
    }
}

/// Copies the design under the lock and works it out without.
pub fn work_out(session: &SharedSession, doc_id: u64, group: u64) -> Done {
    let (ask, doc, around) = {
        let s = super::lock(session);
        let st = &s.docs[s.doc_index(doc_id).ok()?];
        let ask = Ask::of(&s, st, group);
        (ask, st.document.clone(), Around::of(&s, st))
    };
    let saved = shapes::saved(&doc, ObjectId(group), ask.knife, &around);
    Some((ask, saved))
}

impl GroupSaving {
    pub fn set_work(
        &mut self,
        f: impl Fn(&SharedSession, u64, u64) -> Done + Send + Sync + 'static,
    ) {
        self.work = Arc::new(f);
    }

    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    /// What `group` saves: `None` while it is worked out. One at a time, and
    /// one that is no longer true is dropped.
    pub fn look(
        &mut self,
        ctx: &egui::Context,
        session: &SharedSession,
        (doc_id, group): (u64, u64),
    ) -> Option<Option<Saved>> {
        self.take();
        let now = {
            let s = super::lock(session);
            Ask::of(&s, &s.docs[s.doc_index(doc_id).ok()?], group)
        };
        if let Some((ask, saved)) = &self.done
            && *ask == now
        {
            return Some(*saved);
        }
        self.done = None;
        if self.running.is_none() {
            self.start(ctx, session, (doc_id, group));
        }
        None
    }

    /// Takes what is done.
    pub fn take(&mut self) {
        let Some(rx) = &self.running else {
            return;
        };
        match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => {}
            Ok(done) => (self.done, self.running) = (done, None),
            Err(mpsc::TryRecvError::Disconnected) => self.running = None,
        }
    }

    fn start(&mut self, ctx: &egui::Context, session: &SharedSession, (doc, group): (u64, u64)) {
        let (tx, rx) = mpsc::channel();
        let (work, session, ctx) = (Arc::clone(&self.work), session.clone(), ctx.clone());
        let spawned = std::thread::Builder::new()
            .name(WORKER.into())
            .spawn(move || {
                let _ = tx.send(work(&session, doc, group));
                ctx.request_repaint();
            });
        self.started += 1;
        match spawned {
            Ok(_) => self.running = Some(rx),
            Err(e) => eprintln!("flatcraft: cannot work out what a group saves: {e}"),
        }
    }
}
