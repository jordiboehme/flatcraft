//! What every row can be cut together with, worked out on a thread with a
//! private copy of the session, and again only when something it depends on
//! changed ([`fits::Basis`], [`fits::same_facts`]).

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use flatcraft_engine::cut_list::Entry;
use flatcraft_engine::cut_list::fits::{self, Basis, Facts};
use flatcraft_engine::cut_list::ticks::Row;
use flatcraft_mcp::SharedSession;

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

#[derive(Default)]
pub(super) struct Fitting {
    fit: Option<Fit>,
    running: Option<Receiver<Fit>>,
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
        session: &SharedSession,
        ctx: &egui::Context,
    ) {
        if self.running.is_some() {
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
        let ctx = ctx.clone();
        let started = std::thread::Builder::new()
            .name("flatcraft-cut-list-fits".into())
            .spawn(move || {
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
                ctx.request_repaint();
            });
        self.runs += 1;
        self.running = started.is_ok().then_some(rx);
    }
}

fn alike(a: &[Entry], b: &[Entry]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| fits::same_facts(a, b))
}
