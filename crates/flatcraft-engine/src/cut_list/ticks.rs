//! The tick and the number of every row of the cut list, and what a click
//! on "Cut together" does to them.
//!
//! [`Ticks`] touches no disk. Numbers and "left" of entries that changed
//! are collected for [`Ticks::take_unsaved`] and written by the caller
//! with [`save`], away from the window's thread. Ticks are never saved,
//! and nothing of a Recent row is.

use std::collections::HashMap;
use std::io;

use super::{CutList, Entry, EntryId, MAX_COUNT};
use crate::jobs::JobId;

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
    /// When the person ticked it last: the place in [`Ticks::ticked`].
    clicked: u64,
    unsaved: bool,
}

/// The rows of the list with their ticks and numbers. It holds only the
/// rows last given to [`Ticks::rows`]; a tick or number for another one
/// is ignored.
#[derive(Debug, Clone, Default)]
pub struct Ticks {
    rows: HashMap<Row, State>,
    ticked: Vec<Row>,
    clicks: u64,
    /// The pieces each running job took, without the rows the person
    /// changed after its click.
    jobs: HashMap<JobId, Vec<(Row, u32)>>,
}

impl Ticks {
    /// Learns which rows there are: the entries of the list and the ids of
    /// the Recent rows. A new entry brings its number and "left", a new
    /// Recent row starts at 1. A row that is gone is forgotten, also by
    /// running jobs. A known row keeps what it has here, which may not be
    /// saved yet.
    pub fn rows(&mut self, entries: &[Entry], recent: &[String]) {
        let present: HashMap<Row, (u32, Option<u32>)> = entries
            .iter()
            .map(|e| (Row::Entry(e.id.clone()), (e.count, e.left)))
            .chain(recent.iter().map(|id| (Row::Recent(id.clone()), (1, None))))
            .collect();
        self.rows.retain(|row, _| present.contains_key(row));
        self.ticked.retain(|row| present.contains_key(row));
        for took in self.jobs.values_mut() {
            took.retain(|(row, _)| present.contains_key(row));
        }
        for (row, (count, left)) in present {
            self.rows.entry(row).or_insert(State {
                count,
                left,
                clicked: 0,
                unsaved: false,
            });
        }
    }

    /// The person ticks or unticks a row.
    pub fn tick(&mut self, row: Row, on: bool) {
        if !self.rows.contains_key(&row) || self.ticked.contains(&row) == on {
            return;
        }
        self.keep_as_is(&row);
        if on {
            self.clicks += 1;
            if let Some(state) = self.rows.get_mut(&row) {
                state.clicked = self.clicks;
            }
            self.ticked.push(row);
        } else {
            self.ticked.retain(|r| *r != row);
        }
    }

    /// The ticked rows in the order of the clicks; the first one leads.
    pub fn ticked(&self) -> &[Row] {
        &self.ticked
    }

    /// The person types or steps the number. It ends "left", also when the
    /// number is the one that was there.
    pub fn set_count(&mut self, row: Row, count: u32) {
        let count = count.clamp(1, MAX_COUNT);
        let Some(state) = self.rows.get_mut(&row) else {
            return;
        };
        if state.count == count && state.left.is_none() {
            return;
        }
        state.count = count;
        state.left = None;
        state.unsaved = true;
        self.keep_as_is(&row);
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
        self.left(row).unwrap_or_else(|| self.count(row))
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
            if *pieces == 0 || !self.ticked.contains(row) {
                continue;
            }
            let rest = left.iter().find(|(r, _)| r == row).map(|(_, n)| *n);
            self.set_left(row, rest.filter(|n| *n > 0));
            if self.left(row).is_none() {
                self.ticked.retain(|r| r != row);
            }
            took.push((row.clone(), *pieces));
        }
        if !took.is_empty() {
            self.jobs.insert(job, took);
        }
    }

    /// `job` is over, `done` or else cancelled or failed. A job that was
    /// not done gives the pieces it took back to the rows the person has
    /// not ticked, unticked, renumbered or removed since its click: they
    /// are ticked again, and what they ask for grows by those pieces, up to
    /// their number. True when that happened to a row.
    ///
    /// Each job gives back only its own pieces. Example: 8 wanted, a first
    /// job takes 6 and a second the other 2. When the first is cancelled
    /// and the second is done, the row is ticked with "6 of 8 left", in
    /// whichever order they end. When in doubt a piece is offered again
    /// rather than lost.
    pub fn ended(&mut self, job: JobId, done: bool) -> bool {
        let Some(took) = self.jobs.remove(&job) else {
            return false;
        };
        if done {
            return false;
        }
        for (row, pieces) in &took {
            // An unticked row here was all sent: nothing of it is asked for.
            let ticked = self.ticked.contains(row);
            let asked = if ticked { self.wanted(row) } else { 0 };
            let wanted = asked + pieces;
            self.set_left(row, Some(wanted).filter(|n| *n < self.count(row)));
            if !ticked {
                let clicked = |r: &Row| self.rows.get(r).map_or(0, |state| state.clicked);
                let at = self.ticked.partition_point(|r| clicked(r) < clicked(row));
                self.ticked.insert(at, row.clone());
            }
        }
        !took.is_empty()
    }

    /// The numbers and "left" of entries that changed since the last call,
    /// each entry once, in no order. The caller writes them with [`save`].
    pub fn take_unsaved(&mut self) -> Vec<Unsaved> {
        self.rows
            .iter_mut()
            .filter_map(|(row, state)| match row {
                Row::Entry(id) if std::mem::take(&mut state.unsaved) => {
                    Some((id.clone(), state.count, state.left))
                }
                _ => None,
            })
            .collect()
    }

    fn set_left(&mut self, row: &Row, left: Option<u32>) {
        if let Some(state) = self.rows.get_mut(row)
            && state.left != left
        {
            state.left = left;
            state.unsaved = true;
        }
    }

    /// The person changed the row: no running job gives anything back to it.
    fn keep_as_is(&mut self, row: &Row) {
        for took in self.jobs.values_mut() {
            took.retain(|(r, _)| r != row);
        }
    }
}

/// Writes what [`Ticks::take_unsaved`] gave. An entry removed meanwhile is
/// passed over. One that cannot be written does not stop the others; the
/// first error is returned.
pub fn save(list: &mut CutList, unsaved: &[Unsaved]) -> io::Result<()> {
    let mut result = Ok(());
    for (id, count, left) in unsaved {
        let Some(entry) = list.entries().iter().find(|e| e.id == *id) else {
            continue;
        };
        let mut entry = entry.clone();
        entry.count = *count;
        entry.left = *left;
        result = result.and(list.update(entry));
    }
    result
}
