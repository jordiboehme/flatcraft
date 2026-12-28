//! What every row can be cut together with, worked out on a thread with a
//! private copy of the session, and again only when something it depends on
//! changed ([`fits::Basis`], [`fits::same_facts`]). And the look at what
//! another FlatCraft process did to the list ([`Following`]).

use std::collections::HashMap;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use flatcraft_engine::cut_list::fits::{self, Basis, Facts};
use flatcraft_engine::cut_list::ticks::Row;
use flatcraft_engine::cut_list::{self, Entry};
use flatcraft_mcp::SharedSession;

use super::Job;
use crate::ui::jobs::kept::Kept;
use crate::ui::lock;

/// Why a design is dimmed that FlatCraft could not check.
const CANNOT_CHECK: &str =
    "FlatCraft can't check this design. Remove it and put it on the cut list again.";

/// The facts of every row, and what they were worked out from.
struct Fit {
    basis: Basis,
    entries: Arc<Vec<Entry>>,
    heads: u64,
    facts: HashMap<Row, Result<Facts, String>>,
}

/// Gives each check of the rows, and each new look at the list, its thread.
/// Tests put a failing one in.
pub struct Checker {
    pub start: Arc<dyn Fn(Job) -> io::Result<()> + Send + Sync>,
    /// How long it waits when no thread could be started.
    pub again_after: Duration,
}

impl Default for Checker {
    fn default() -> Self {
        Self {
            start: Arc::new(|job| {
                let name = "flatcraft-cut-list-fits".to_string();
                std::thread::Builder::new().name(name).spawn(job).map(drop)
            }),
            again_after: Duration::from_secs(2),
        }
    }
}

/// When the next try is due after one that found no thread.
#[derive(Default)]
struct Again(Option<Instant>);

impl Again {
    /// Whether it is too early for a try. The window wakes up when it is due.
    fn waits(&mut self, ctx: &egui::Context) -> bool {
        let wait = self
            .0
            .and_then(|at| at.checked_duration_since(Instant::now()));
        if let Some(wait) = wait.filter(|wait| !wait.is_zero()) {
            ctx.request_repaint_after(wait);
            return true;
        }
        self.0 = None;
        false
    }

    fn failed(&mut self, after: Duration, ctx: &egui::Context) {
        self.0 = Some(Instant::now() + after);
        ctx.request_repaint_after(after);
    }
}

/// Takes over what another FlatCraft process changed on the list
/// ([`cut_list::follow`]), on a thread.
#[derive(Default)]
pub(super) struct Following {
    running: Option<Receiver<()>>,
    again: Again,
}

impl Following {
    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    /// Notes that the thread is done. In every frame, also when the list is
    /// not shown any more.
    pub fn take(&mut self) {
        let done = |rx: &Receiver<()>| !matches!(rx.try_recv(), Err(TryRecvError::Empty));
        if self.running.as_ref().is_some_and(done) {
            self.running = None;
        }
    }

    /// In every frame that shows the list.
    pub fn update(&mut self, checker: &Checker, session: &SharedSession, ctx: &egui::Context) {
        if self.running.is_some() {
            return;
        }
        if self.again.waits(ctx) || !lock(session).cut_list.may_have_changed() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let (mine, wake) = (Arc::clone(session), ctx.clone());
        let started = (checker.start)(Box::new(move || {
            cut_list::follow(&mine);
            let _ = tx.send(());
            wake.request_repaint();
        }));
        match started {
            Ok(()) => self.running = Some(rx),
            Err(_) => self.again.failed(checker.again_after, ctx),
        }
    }
}

#[derive(Default)]
pub(super) struct Fitting {
    fit: Option<Fit>,
    running: Option<Receiver<Fit>>,
    again: Again,
    /// How often it was worked out.
    pub runs: u64,
}

impl Fitting {
    /// What the row fits with, or why it cannot be cut at all. `None` until
    /// that is known.
    pub fn facts(&self, row: &Row) -> Option<&Result<Facts, String>> {
        self.fit.as_ref()?.facts.get(row)
    }

    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    /// Takes what the thread worked out.
    pub fn take(&mut self) {
        let Some(rx) = &self.running else {
            return;
        };
        match rx.try_recv() {
            Err(TryRecvError::Empty) => {}
            done => {
                self.running = None;
                self.fit = done.ok().or(self.fit.take());
            }
        }
    }

    /// Works it out again for `entries` and the rows of Recent, when it may
    /// have changed.
    pub fn update(
        &mut self,
        entries: &Arc<Vec<Entry>>,
        kept: &Kept,
        checker: &Checker,
        session: &SharedSession,
        ctx: &egui::Context,
    ) {
        if self.running.is_some() || self.again.waits(ctx) {
            return;
        }
        let s = lock(session);
        if let Some(fit) = &mut self.fit
            && fit.heads == kept.heads
            && fit.basis.holds(&s)
            && (Arc::ptr_eq(&fit.entries, entries) || alike(&fit.entries, entries))
        {
            // Compared once for each change of the list.
            fit.entries = Arc::clone(entries);
            return;
        }
        let (basis, apart) = (Basis::of(&s), fits::apart(&s));
        drop(s);
        let (entries, heads) = (Arc::clone(entries), kept.heads);
        let jobs: Vec<(String, Arc<Entry>)> = (kept.designs.iter())
            .filter_map(|(id, head)| Some((id.clone(), Arc::clone(head.as_ref().ok()?))))
            .collect();
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        let started = (checker.start)(Box::new(move || {
            // A design that crashes the check cannot be cut either.
            let of = |e: &Entry| {
                catch_unwind(AssertUnwindSafe(|| fits::facts(&apart, e)))
                    .unwrap_or_else(|_| Err(CANNOT_CHECK.into()))
            };
            let listed = entries.iter().map(|e| (Row::Entry(e.id.clone()), of(e)));
            let recent = jobs.iter().map(|(id, e)| (Row::Recent(id.clone()), of(e)));
            let facts = listed.chain(recent).collect();
            let _ = tx.send(Fit {
                basis,
                entries,
                heads,
                facts,
            });
            wake.request_repaint();
        }));
        self.runs += 1;
        match started {
            Ok(()) => self.running = Some(rx),
            Err(_) => self.again.failed(checker.again_after, ctx),
        }
    }
}

fn alike(a: &[Entry], b: &[Entry]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| fits::same_facts(a, b))
}
