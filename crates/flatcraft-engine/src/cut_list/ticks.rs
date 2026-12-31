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

use super::out::Out;
use super::{Entry, EntryId, MAX_COUNT, wanted};
use crate::cut_list;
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

/// Which numbers of a row have to be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Changed {
    #[default]
    Nothing,
    /// "Left", by a job. It belongs to the number the row has here: when the
    /// file has another one by now, that one counts.
    Left,
    /// The number, by the person.
    Count,
}

/// What [`Ticks::take_unsaved`] gives of an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsaved {
    pub id: EntryId,
    pub count: u32,
    pub left: Option<u32>,
    pub changed: Changed,
    /// The pieces that come back when this run of FlatCraft is gone
    /// ([`super::out`]); `None` when nothing of it is in a job.
    pub out: Option<u32>,
}

#[derive(Debug, Clone)]
struct State {
    count: u32,
    left: Option<u32>,
    /// When the person ticked it last: its place among the ticks.
    clicked: u64,
    unsaved: Changed,
    /// [`Unsaved::out`] as it was given for writing last.
    out: Option<u32>,
    /// A job of the row ended when nobody could be told any more that some
    /// of it may be cut ([`Ticks::ended_untold`]).
    look: bool,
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
    /// The job it repeats ([`Ticks::sent_again`]).
    again: Option<JobId>,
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
    /// What a job that was not done gave back, for when it is run again;
    /// nothing once a repeat has it.
    given: HashMap<JobId, Vec<(Row, u32)>>,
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
                state.unsaved = match saved {
                    (count, _) if count != state.count => Changed::Count,
                    (_, left) if left != state.left => Changed::Left,
                    _ => Changed::Nothing,
                };
            }
            state.here = found.is_some();
        }
        for (row, (count, left)) in present {
            self.rows.entry(row).or_insert(State {
                count,
                left,
                clicked: 0,
                unsaved: Changed::Nothing,
                out: None,
                look: false,
                here: true,
            });
        }
        self.show();
    }

    /// Takes over the numbers the entry has by now, when another window or an
    /// agent changed them. A row with numbers of its own that are not taken
    /// for writing keeps those. Ask only for a row that no write is under way
    /// for.
    pub fn follow(&mut self, entry: &Entry) {
        let row = Row::Entry(entry.id.clone());
        let Some(state) = self.rows.get_mut(&row) else {
            return;
        };
        if !state.here || state.unsaved != Changed::Nothing {
            return;
        }
        let other = state.count != entry.count;
        (state.count, state.left) = (entry.count, entry.left);
        if other {
            self.forget_shares(&row);
        }
    }

    /// Nothing comes back to `row` from the jobs that run.
    fn forget_shares(&mut self, row: &Row) {
        if let Some(state) = self.rows.get_mut(row) {
            state.look = false;
        }
        for job in self.jobs.values_mut() {
            job.took.retain(|share| share.row != *row);
        }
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
        state.unsaved = Changed::Count;
        self.forget_shares(&row);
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
        let took = self.take(placed, left);
        if !took.is_empty() {
            let (at, again) = (self.clicks, None);
            self.jobs.insert(job, Job { at, took, again });
        }
        self.show();
    }

    /// `job` repeats `of`, which was not done and gave its pieces back. Those
    /// the list still asks for are in `job` now, as with [`Self::sent`]: never
    /// more than a row asks for by now, and none for a row that is gone, or
    /// that has neither a tick nor "left". True when it took any.
    pub fn sent_again(&mut self, job: JobId, of: JobId) -> bool {
        let mut took = Vec::new();
        let given = self.given.get_mut(&of).map(std::mem::take);
        for (row, given) in given.unwrap_or_default() {
            let asks = self.shown.contains(&row) || self.left(&row).is_some();
            if !self.here(&row) || !asks {
                continue;
            }
            let wanted = self.wanted(&row);
            let pieces = given.min(wanted);
            took.push(self.take_of(&row, pieces, Some(wanted - pieces)));
        }
        let any = !took.is_empty();
        if any {
            let (at, again) = (self.clicks, Some(of));
            self.jobs.insert(job, Job { at, took, again });
        }
        self.show();
        any
    }

    /// Whether the pieces of `job`, which broke off, are back on the list and
    /// in no repeat of it. `None` when it is not known here what it took.
    pub fn came_back(&self, job: JobId) -> Option<bool> {
        self.given.get(&job).map(|given| !given.is_empty())
    }

    /// The sheet of a click was saved as a file: the rows change as with
    /// [`Self::sent`]. No job runs that could end, so this is final at once.
    pub fn saved(&mut self, placed: &[(Row, u32)], left: &[(Row, u32)]) {
        self.take(placed, left);
        self.show();
    }

    /// Takes the pieces `placed` out of their rows; what each gave.
    fn take(&mut self, placed: &[(Row, u32)], left: &[(Row, u32)]) -> Vec<Share> {
        let mut took = Vec::new();
        for (row, pieces) in placed {
            if *pieces == 0 || !self.shown.contains(row) {
                continue;
            }
            let rest = left.iter().find(|(r, _)| r == row).map(|(_, n)| *n);
            took.push(self.take_of(row, *pieces, rest));
        }
        took
    }

    /// Takes `pieces` out of `row`, which then asks for `rest`.
    fn take_of(&mut self, row: &Row, pieces: u32, rest: Option<u32>) -> Share {
        self.set_left(row, rest.filter(|n| *n > 0));
        if self.left(row).is_none() {
            self.order.retain(|r| r != row);
        }
        // This click used up the person's tick: it says nothing any
        // more about what older jobs took.
        self.mark_tick(row, false);
        if let Some(state) = self.rows.get_mut(row) {
            state.look = false;
        }
        Share {
            row: row.clone(),
            pieces,
            tick_changed: false,
        }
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
        let Some(Job { at, took, again }) = self.jobs.remove(&job) else {
            return false;
        };
        if done {
            return false;
        }
        let given: Vec<(Row, u32)> = took.iter().map(|s| (s.row.clone(), s.pieces)).collect();
        // The person may run either of the two again.
        if let Some(of) = again {
            self.given.insert(of, given.clone());
        }
        self.given.insert(job, given);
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

    /// [`Self::ended`] of a job that was not done, while FlatCraft closes and
    /// some of it may be cut: the entry keeps a mark, and the next start says
    /// so.
    pub fn ended_untold(&mut self, job: JobId) -> bool {
        let took = self.jobs.get(&job).map(|job| job.took.clone());
        for share in took.into_iter().flatten() {
            if let Some(state) = self.rows.get_mut(&share.row) {
                state.look = true;
            }
        }
        self.ended(job, false)
    }

    /// FlatCraft stays open after all, so the person was told about the jobs
    /// that ended with [`Self::ended_untold`]: no entry needs a mark for
    /// them. True when one had one.
    pub fn told(&mut self) -> bool {
        let mut any = false;
        for state in self.rows.values_mut() {
            any |= std::mem::take(&mut state.look);
        }
        any
    }

    /// The pieces that [`Self::ended`] would give back to `row` if every job
    /// that runs were cancelled; `None` when nothing of it is in a job.
    fn out(&self, row: &Row, state: &State) -> Option<u32> {
        let shares = self.jobs.values().flat_map(|job| &job.took);
        let (mut any, mut pieces, mut changed) = (false, 0, false);
        for share in shares.filter(|share| share.row == *row) {
            any = true;
            pieces += share.pieces;
            changed |= share.tick_changed;
        }
        if !any {
            return state.look.then_some(0);
        }
        let asks_for_all = state.left.is_none() && (changed || self.order.contains(row));
        Some(if asks_for_all { 0 } else { pieces })
    }

    /// The numbers, "left" and marks of entries that changed since the last
    /// call, each entry once, in no order. The caller writes them with
    /// [`save`].
    pub fn take_unsaved(&mut self) -> Vec<Unsaved> {
        let due = self.rows.iter().filter_map(|(row, state)| {
            let Row::Entry(id) = row else {
                return None;
            };
            let out = self.out(row, state);
            let due = state.unsaved != Changed::Nothing || out != state.out;
            (state.here && due).then(|| Unsaved {
                id: id.clone(),
                count: state.count,
                left: state.left,
                changed: state.unsaved,
                out,
            })
        });
        let due: Vec<Unsaved> = due.collect();
        for unsaved in &due {
            if let Some(state) = self.rows.get_mut(&Row::Entry(unsaved.id.clone())) {
                state.unsaved = Changed::Nothing;
                state.out = unsaved.out;
            }
        }
        due
    }

    /// What [`save`] could not write is due again, unless the row changed
    /// since: then the newer numbers are due or written already.
    pub fn put_back(&mut self, failed: &[(Unsaved, io::Error)]) {
        for (row, _) in failed {
            if let Some(state) = self.rows.get_mut(&Row::Entry(row.id.clone()))
                && (state.count, state.left) == (row.count, row.left)
            {
                // The mark goes with every write of a row.
                state.unsaved = state.unsaved.max(row.changed).max(Changed::Left);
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
            state.unsaved = state.unsaved.max(Changed::Left);
        }
    }
}

/// Writes what [`Ticks::take_unsaved`] gave, each row with
/// [`cut_list::change`], and returns what could not be written, each with
/// its error. An entry removed meanwhile is passed over.
///
/// Call it without the session lock, and one call after the other: of two
/// at once the older numbers could be written last.
pub fn save(session: &Mutex<Session>, unsaved: &[Unsaved]) -> Vec<(Unsaved, io::Error)> {
    let mut failed = Vec::new();
    for row in unsaved {
        let run = own_run(session, row.out.is_some());
        let written = cut_list::change(session, &row.id, |entry| {
            let same = entry.count == row.count;
            match row.changed {
                Changed::Nothing => {}
                Changed::Left if !same => {}
                Changed::Left => entry.left = row.left,
                Changed::Count => entry.want(row.count),
            }
            if row.changed == Changed::Count {
                entry.left = row.left;
            }
            let Some(run) = run else {
                return;
            };
            entry.out.retain(|o| o.run != run);
            // Another number was set meanwhile: then nothing comes back.
            let same = same || row.changed == Changed::Count;
            entry.out.extend(row.out.map(|pieces| Out {
                run,
                pieces: if same { pieces } else { 0 },
            }));
        });
        if let Err(e) = written {
            failed.push((row.clone(), e));
        }
    }
    failed
}

/// The id of this run of FlatCraft, made now if it has none and `needed`.
/// Without one the numbers are written all the same.
fn own_run(session: &Mutex<Session>, needed: bool) -> Option<String> {
    let (run, config_dir) = {
        let list = &super::lock(session).cut_list;
        (list.run.clone(), list.config_dir.clone())
    };
    if !needed {
        return run.id();
    }
    run.start(&config_dir)
        .map_err(|e| eprintln!("warning: a crash now could lose pieces of the cut list: {e}"))
        .ok()
}
