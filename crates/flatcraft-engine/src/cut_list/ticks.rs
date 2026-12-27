//! The tick and the number of every row of the cut list, and what a click
//! on "Cut together" does to them.
//!
//! [`Ticks`] touches no disk. Numbers and "left" of entries that changed
//! are collected for [`Ticks::take_unsaved`] and written by the caller
//! with [`save`], away from the window's thread; what fails goes back with
//! [`Ticks::put_back`]. Ticks are never saved, and nothing of a Recent row
//! is.

use std::collections::HashMap;
use std::io;
use std::sync::Mutex;

use super::{Entry, EntryId, MAX_COUNT, lock, store, wanted};
use crate::jobs::JobId;
use crate::session::Session;

/// A row that can be ticked.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Row {
    /// An entry of the cut list.
    Entry(EntryId),
    /// A job under Recent, by the id of its record.
    Recent(String),
}

/// What [`Ticks::take_unsaved`] gives: an entry, its number and what is
/// left.
pub type Unsaved = (EntryId, u32, Option<u32>);

#[derive(Debug, Clone)]
struct State {
    count: u32,
    left: Option<u32>,
    /// When the person ticked it last: its place among the ticks.
    clicked: u64,
    unsaved: bool,
    /// False while the row is gone from the list.
    here: bool,
}

/// What a running job took of one row.
#[derive(Debug, Clone)]
struct Share {
    row: Row,
    pieces: u32,
    /// The person ticked or unticked the row after the click, and no
    /// later click has taken it since.
    tick_changed: bool,
}

#[derive(Debug, Clone)]
struct Job {
    /// The clicks counted when it was made: a later tick has a higher one.
    at: u64,
    took: Vec<Share>,
}

/// The rows of the list with their ticks and numbers, as last given to
/// [`Ticks::rows`]. A tick or number for another row is ignored.
///
/// A row that is gone is only hidden: when it comes back (remove, then
/// Undo) it has its number, "left", tick and share in running jobs again.
#[derive(Debug, Clone, Default)]
pub struct Ticks {
    rows: HashMap<Row, State>,
    /// Every ticked row, hidden ones too.
    order: Vec<Row>,
    /// Those of `order` that are on the list.
    shown: Vec<Row>,
    clicks: u64,
    jobs: HashMap<JobId, Job>,
}

impl Ticks {
    /// Learns which rows there are: the entries of the list and the ids of
    /// the Recent rows. A new entry brings its number and "left", a new
    /// Recent row starts at 1. A known row keeps what it has here, which
    /// may not be saved yet; one that comes back is due for saving when
    /// that differs from the entry.
    pub fn rows(&mut self, entries: &[Entry], recent: &[String]) {
        let present: HashMap<Row, (u32, Option<u32>)> = entries
            .iter()
            .map(|e| (Row::Entry(e.id.clone()), (e.count, e.left)))
            .chain(recent.iter().map(|id| (Row::Recent(id.clone()), (1, None))))
            .collect();
        for (row, state) in &mut self.rows {
            let found = present.get(row);
            if let Some(&saved) = found
                && !state.here
            {
                state.unsaved = (state.count, state.left) != saved;
            }
            state.here = found.is_some();
        }
        for (row, (count, left)) in present {
            self.rows.entry(row).or_insert(State {
                count,
                left,
                clicked: 0,
                unsaved: false,
                here: true,
            });
        }
        self.show();
    }

    /// The person ticks or unticks a row.
    pub fn tick(&mut self, row: Row, on: bool) {
        if !self.here(&row) || self.order.contains(&row) == on {
            return;
        }
        self.mark_tick(&row, true);
        if on {
            self.clicks += 1;
            if let Some(state) = self.rows.get_mut(&row) {
                state.clicked = self.clicks;
            }
            self.order.push(row);
        } else {
            self.order.retain(|r| *r != row);
        }
        self.show();
    }

    /// The ticked rows in the order of the clicks; the first one leads.
    pub fn ticked(&self) -> &[Row] {
        &self.shown
    }

    /// The person types or steps the number. It ends "left", also when the
    /// number is the one that was there, and no running job gives anything
    /// back to the row.
    pub fn set_count(&mut self, row: Row, count: u32) {
        let count = count.clamp(1, MAX_COUNT);
        let Some(state) = self.rows.get_mut(&row).filter(|state| state.here) else {
            return;
        };
        if state.count == count && state.left.is_none() {
            return;
        }
        state.count = count;
        state.left = None;
        state.unsaved = true;
        for job in self.jobs.values_mut() {
            job.took.retain(|share| share.row != row);
        }
    }

    /// The number of the row.
    pub fn count(&self, row: &Row) -> u32 {
        self.rows.get(row).map_or(1, |state| state.count)
    }

    /// How many pieces are still to cut, when a job did not fit them all.
    pub fn left(&self, row: &Row) -> Option<u32> {
        self.rows.get(row)?.left
    }

    /// How many pieces the next click asks for this row.
    pub fn wanted(&self, row: &Row) -> u32 {
        wanted(self.count(row), self.left(row))
    }

    /// A click made `job`; call this at the click, before the person can
    /// change a row. `placed` are the pieces in it, `left` those that
    /// did not fit; a row can be in both. A row that is all in the job
    /// loses its tick and "left". One that is partly in it stays ticked
    /// with the rest as "left". One of which nothing fitted, or that is
    /// not ticked, stays as it is.
    pub fn sent(&mut self, job: JobId, placed: &[(Row, u32)], left: &[(Row, u32)]) {
        let mut took = Vec::new();
        for (row, pieces) in placed {
            if *pieces == 0 || !self.shown.contains(row) {
                continue;
            }
            let rest = left.iter().find(|(r, _)| r == row).map(|(_, n)| *n);
            self.set_left(row, rest.filter(|n| *n > 0));
            if self.left(row).is_none() {
                self.order.retain(|r| r != row);
            }
            // This click used up the person's tick: it says nothing any
            // more about what older jobs took.
            self.mark_tick(row, false);
            took.push(Share {
                row: row.clone(),
                pieces: *pieces,
                tick_changed: false,
            });
        }
        if !took.is_empty() {
            let at = self.clicks;
            self.jobs.insert(job, Job { at, took });
        }
        self.show();
    }

    /// `job` is over, `done` or else cancelled or failed. A job that was
    /// not done gives the pieces it took back, unless the person typed a
    /// number for the row since its click:
    ///
    /// - A row with "left" gets them added to it (no "left" when that makes
    ///   its number), and its tick stays as the person has it.
    /// - A row without "left" is ticked again and asks for those pieces,
    ///   unless the person ticked or unticked it since the click and no
    ///   later click has taken the row since.
    ///
    /// Ticks that come back line up behind the rows ticked since the click,
    /// in their old order. True when a row on the list got pieces back.
    ///
    /// Each job gives back only its own pieces. Example: 8 wanted, a first
    /// job takes 6 and a second the other 2. When the first is cancelled
    /// and the second is done, the row is ticked with "6 of 8 left", in
    /// whichever order they end. When in doubt a piece is offered again
    /// rather than lost.
    pub fn ended(&mut self, job: JobId, done: bool) -> bool {
        let Some(Job { at, took }) = self.jobs.remove(&job) else {
            return false;
        };
        if done {
            return false;
        }
        let mut back = false;
        for share in took {
            let Some(state) = self.rows.get(&share.row) else {
                continue;
            };
            let (count, left, clicked, here) = (state.count, state.left, state.clicked, state.here);
            let part = |n: u32| Some(n).filter(|n| *n < count);
            match left {
                Some(left) => self.set_left(&share.row, part(left + share.pieces)),
                None if share.tick_changed => continue,
                // Without "left", a row the person left alone is unticked
                // only when it is all sent: nothing of it is asked for.
                None if !self.order.contains(&share.row) => {
                    self.set_left(&share.row, part(share.pieces));
                    let place = self.order.iter().position(|r| {
                        let other = self.rows.get(r).map_or(0, |state| state.clicked);
                        other > clicked && other <= at
                    });
                    self.order
                        .insert(place.unwrap_or(self.order.len()), share.row);
                }
                // Ticked and asking for its whole number already.
                None => {}
            }
            back |= here;
        }
        self.show();
        back
    }

    /// The numbers and "left" of entries that changed since the last call,
    /// each entry once, in no order. The caller writes them with [`save`].
    pub fn take_unsaved(&mut self) -> Vec<Unsaved> {
        self.rows
            .iter_mut()
            .filter_map(|(row, state)| match row {
                Row::Entry(id) if state.here && std::mem::take(&mut state.unsaved) => {
                    Some((id.clone(), state.count, state.left))
                }
                _ => None,
            })
            .collect()
    }

    /// What [`save`] could not write is due again, unless the row changed
    /// since: then the newer numbers are due or written already.
    pub fn put_back(&mut self, failed: &[(Unsaved, io::Error)]) {
        for ((id, count, left), _) in failed {
            if let Some(state) = self.rows.get_mut(&Row::Entry(id.clone()))
                && (state.count, state.left) == (*count, *left)
            {
                state.unsaved = true;
            }
        }
    }

    fn here(&self, row: &Row) -> bool {
        self.rows.get(row).is_some_and(|state| state.here)
    }

    fn show(&mut self) {
        let shown = self.order.iter().filter(|row| self.here(row));
        self.shown = shown.cloned().collect();
    }

    /// Notes on the running jobs of `row` whether its tick was changed.
    fn mark_tick(&mut self, row: &Row, changed: bool) {
        for job in self.jobs.values_mut() {
            for share in job.took.iter_mut().filter(|share| share.row == *row) {
                share.tick_changed = changed;
            }
        }
    }

    fn set_left(&mut self, row: &Row, left: Option<u32>) {
        if let Some(state) = self.rows.get_mut(row)
            && state.left != left
        {
            state.left = left;
            state.unsaved = true;
        }
    }
}

/// Writes what [`Ticks::take_unsaved`] gave, and returns what could not be
/// written, each with its error. An entry removed meanwhile is passed over.
///
/// Call it without the session lock, which is held only to look at the list
/// and to change it, and one call after the other: of two at once the older
/// numbers could be written last.
pub fn save(session: &Mutex<Session>, unsaved: &[Unsaved]) -> Vec<(Unsaved, io::Error)> {
    let (config_dir, gate, files) = {
        let list = &lock(session).cut_list;
        (
            list.config_dir.clone(),
            list.gate.clone(),
            list.files.clone(),
        )
    };
    let _one = lock(&gate);
    let mut failed = Vec::new();
    for change in unsaved {
        let (id, count, left) = change;
        // `files` is taken before the session lock is let go, so that no
        // remove comes between this look and the write.
        let (mut entry, writing) = {
            let s = lock(session);
            let Some(entry) = s.cut_list.entries().iter().find(|e| e.id == *id) else {
                continue;
            };
            (entry.clone(), lock(&files))
        };
        entry.count = *count;
        entry.left = *left;
        entry.tidy();
        let written = store::write_head(&config_dir, &entry);
        drop(writing);
        match written {
            Ok(()) => lock(session).cut_list.hold_numbers(&entry),
            Err(e) => failed.push((change.clone(), e)),
        }
    }
    failed
}
