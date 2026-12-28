//! The ticks and numbers of the cut list.

use std::path::Path;
use std::sync::Mutex;

use flatcraft_engine::cut_list::ticks::{self, Changed, Row, Ticks, Unsaved};
use flatcraft_engine::cut_list::{self, CutList, Entry, EntryId, store};
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::session::Session;

use crate::common::{Dirs, dirs, session};

const FIRST: JobId = JobId(1);
const SECOND: JobId = JobId(2);

fn entry(id: &str, count: u32, left: Option<u32>) -> Entry {
    let d = dirs();
    Entry {
        id: EntryId(id.into()),
        name: id.into(),
        date: "2026-12-27T10:00:00Z".into(),
        machine: None,
        machine_name: String::new(),
        plotter_name: String::new(),
        media_name: String::new(),
        job: session(&d).doc().document.job.clone(),
        size_mm: (80.0, 50.0),
        count,
        left,
        out: Vec::new(),
    }
}

/// Whether no number has to be written; a mark of a job may.
fn no_number(t: &mut Ticks) -> bool {
    let all = t.take_unsaved();
    all.iter().all(|u| u.changed == Changed::Nothing)
}

/// The numbers in what is written, without what goes with them.
fn numbers(unsaved: Vec<Unsaved>) -> Vec<(EntryId, u32, Option<u32>)> {
    let all = unsaved.into_iter();
    all.map(|u| (u.id, u.count, u.left)).collect()
}

fn row(id: &str) -> Row {
    Row::Entry(EntryId(id.into()))
}

/// The entries `a`, `b` and `c`, each 8 times, nothing ticked.
fn three() -> Vec<Entry> {
    ["a", "b", "c"].map(|id| entry(id, 8, None)).to_vec()
}

fn model() -> Ticks {
    let mut t = Ticks::default();
    t.rows(&three(), &[]);
    t
}

/// Ticks `ids` in this order.
fn ticked(ids: &[&str]) -> Ticks {
    let mut t = model();
    for id in ids {
        t.tick(row(id), true);
    }
    t
}

/// Sends all ticked rows as they are.
fn send_all(t: &mut Ticks, job: JobId) {
    let placed: Vec<_> = t
        .ticked()
        .iter()
        .map(|r| (r.clone(), t.wanted(r)))
        .collect();
    t.sent(job, &placed, &[]);
}

/// 6 of the 8 pieces of `a` fit.
fn two_left(t: &mut Ticks, job: JobId) {
    t.sent(job, &[(row("a"), 6)], &[(row("a"), 2)]);
}

/// The number, what is left, and whether it is ticked.
fn shows(t: &Ticks, id: &str) -> (u32, Option<u32>, bool) {
    let r = row(id);
    (t.count(&r), t.left(&r), t.ticked().contains(&r))
}

#[test]
fn a_click_takes_the_ticks_away() {
    let mut t = ticked(&["b", "a"]);
    send_all(&mut t, FIRST);
    assert!(t.ticked().is_empty());
    send_all(&mut t, SECOND);
    assert!(!t.ended(SECOND, false), "the second click took nothing");
    assert_eq!(shows(&t, "a"), (8, None, false));
    assert_eq!(shows(&t, "b"), (8, None, false));
    assert!(no_number(&mut t));
}

#[test]
fn two_of_eight_left() {
    let mut t = ticked(&["a"]);
    two_left(&mut t, FIRST);
    assert_eq!(shows(&t, "a"), (8, Some(2), true));
    assert_eq!(t.wanted(&row("a")), 2);
    assert_eq!(
        numbers(t.take_unsaved()),
        [(EntryId("a".into()), 8, Some(2))]
    );
    send_all(&mut t, SECOND);
    assert_eq!(shows(&t, "a"), (8, None, false));
    assert_eq!(t.wanted(&row("a")), 8);
    assert_eq!(numbers(t.take_unsaved()), [(EntryId("a".into()), 8, None)]);
}

#[test]
fn a_row_of_which_nothing_fits_stays_as_it_is() {
    let mut t = ticked(&["a"]);
    t.sent(FIRST, &[], &[(row("a"), 8)]);
    assert_eq!(shows(&t, "a"), (8, None, true));
    assert!(!t.ended(FIRST, false));
}

#[test]
fn cancelled_and_failed_bring_the_ticks_back() {
    let mut t = ticked(&["b", "a", "c"]);
    send_all(&mut t, FIRST);
    assert!(t.ended(FIRST, false));
    assert_eq!(t.ticked(), [row("b"), row("a"), row("c")]);
    assert_eq!(shows(&t, "a"), (8, None, true));

    // `left` as before the click.
    let mut t = ticked(&["a"]);
    two_left(&mut t, FIRST);
    assert!(t.ended(FIRST, false));
    assert_eq!(shows(&t, "a"), (8, None, true));
    two_left(&mut t, FIRST);
    t.sent(SECOND, &[(row("a"), 1)], &[(row("a"), 1)]);
    assert!(t.ended(SECOND, false));
    assert_eq!(shows(&t, "a"), (8, Some(2), true));
    send_all(&mut t, SECOND);
    assert!(t.ended(SECOND, false));
    assert_eq!(shows(&t, "a"), (8, Some(2), true));
}

/// A sheet saved as a file has no job that could end. It is final at once,
/// and no job gives anything of it back.
#[test]
fn a_saved_sheet_is_final_at_once() {
    let mut t = ticked(&["a", "b"]);
    t.saved(&[(row("a"), 6), (row("b"), 8)], &[(row("a"), 2)]);
    assert_eq!(shows(&t, "a"), (8, Some(2), true));
    assert_eq!(shows(&t, "b"), (8, None, false));
    assert_eq!(
        numbers(t.take_unsaved()),
        [(EntryId("a".into()), 8, Some(2))]
    );
    for id in 0..50 {
        assert!(!t.ended(JobId(id), false), "{id}");
    }
    assert_eq!(shows(&t, "a"), (8, Some(2), true));
    assert_eq!(shows(&t, "b"), (8, None, false));
}

/// A job that runs meanwhile gives back only its own pieces.
#[test]
fn a_saved_sheet_leaves_a_running_job_alone() {
    let mut t = ticked(&["a"]);
    two_left(&mut t, FIRST);
    t.saved(&[(row("a"), 2)], &[]);
    assert_eq!(shows(&t, "a"), (8, None, false));
    assert!(t.ended(FIRST, false));
    assert_eq!(shows(&t, "a"), (8, Some(6), true));
}

#[test]
fn a_job_that_is_done_brings_nothing_back() {
    let mut t = ticked(&["a"]);
    send_all(&mut t, FIRST);
    assert!(!t.ended(FIRST, true));
    assert!(!t.ended(FIRST, false), "a job ends once");
    assert_eq!(shows(&t, "a"), (8, None, false));
}

#[test]
fn an_unknown_job_and_a_second_end_change_nothing() {
    let mut t = ticked(&["a"]);
    two_left(&mut t, FIRST);
    assert!(!t.ended(SECOND, false));
    assert_eq!(shows(&t, "a"), (8, Some(2), true));
    assert!(t.ended(FIRST, false));
    assert!(!t.ended(FIRST, false));
    assert_eq!(shows(&t, "a"), (8, None, true));
}

#[test]
fn what_the_person_did_meanwhile_stays() {
    let mut t = ticked(&["a", "b", "c"]);
    send_all(&mut t, FIRST);
    t.set_count(row("a"), 3);
    t.tick(row("b"), true);
    t.tick(row("b"), false);
    t.rows(&three()[..2], &[]);
    assert!(!t.ended(FIRST, false));
    assert_eq!(shows(&t, "a"), (3, None, false));
    assert_eq!(shows(&t, "b"), (8, None, false));
    assert!(t.ticked().is_empty());
}

#[test]
fn a_changed_tick_loses_no_piece_of_a_row_with_left() {
    for ticked_again in [false, true] {
        // Cancelled and failed are the same to `ended`.
        for done in [false, true] {
            let mut t = ticked(&["a"]);
            two_left(&mut t, FIRST);
            t.tick(row("a"), false);
            if ticked_again {
                t.tick(row("a"), true);
            }
            assert_eq!(t.ended(FIRST, done), !done);
            let left = done.then_some(2);
            assert_eq!(
                shows(&t, "a"),
                (8, left, ticked_again),
                "{ticked_again} {done}"
            );
            assert_eq!(numbers(t.take_unsaved()), [(EntryId("a".into()), 8, left)]);
        }
    }
}

#[test]
fn ticks_that_come_back_line_up_behind_newer_ones() {
    let mut t = ticked(&["a", "b"]);
    send_all(&mut t, FIRST);
    t.tick(row("c"), true);
    assert!(t.ended(FIRST, false));
    assert_eq!(t.ticked(), [row("c"), row("a"), row("b")]);

    // Among themselves the old order stays, also with a row that kept its
    // tick.
    let mut t = ticked(&["b", "a"]);
    t.sent(FIRST, &[(row("a"), 6), (row("b"), 8)], &[(row("a"), 2)]);
    assert!(t.ended(FIRST, false));
    assert_eq!(t.ticked(), [row("b"), row("a")]);
}

#[test]
fn a_removed_row_comes_back_as_it_was() {
    let mut t = ticked(&["a"]);
    two_left(&mut t, FIRST);
    t.take_unsaved();
    t.rows(&three()[1..], &[]);
    assert!(t.ticked().is_empty());
    assert!(t.take_unsaved().is_empty());
    // The entry as it was saved.
    let saved = [entry("a", 8, Some(2))];
    t.rows(&saved, &[]);
    assert_eq!(shows(&t, "a"), (8, Some(2), true));
    assert!(t.take_unsaved().is_empty(), "nothing differs");
    assert!(t.ended(FIRST, false));
    assert_eq!(shows(&t, "a"), (8, None, true));

    // The job ends while the row is gone: it is due when it is back.
    let mut t = ticked(&["a"]);
    two_left(&mut t, FIRST);
    t.take_unsaved();
    t.rows(&[], &[]);
    assert!(
        !t.ended(FIRST, false),
        "nothing to say of a row that is gone"
    );
    assert!(t.take_unsaved().is_empty());
    t.rows(&saved, &[]);
    assert_eq!(shows(&t, "a"), (8, None, true));
    assert_eq!(numbers(t.take_unsaved()), [(EntryId("a".into()), 8, None)]);
}

#[test]
fn a_tick_or_number_that_changes_nothing_is_no_change() {
    let mut t = ticked(&["a"]);
    send_all(&mut t, FIRST);
    t.tick(row("a"), false);
    t.set_count(row("a"), 8);
    assert!(no_number(&mut t));
    assert!(t.ended(FIRST, false));
    assert_eq!(shows(&t, "a"), (8, None, true));
}

#[test]
fn a_row_unticked_before_the_job_was_made_keeps_that() {
    let mut t = ticked(&["a"]);
    t.tick(row("a"), false);
    t.sent(FIRST, &[(row("a"), 8)], &[]);
    assert!(!t.ended(FIRST, false));
    assert_eq!(shows(&t, "a"), (8, None, false));
}

#[test]
fn two_jobs_at_once() {
    let mut t = ticked(&["a"]);
    send_all(&mut t, FIRST);
    t.tick(row("b"), true);
    send_all(&mut t, SECOND);
    assert!(t.ended(SECOND, false));
    assert_eq!(t.ticked(), [row("b")]);
    assert!(t.ended(FIRST, false));
    // `b` was ticked after the first click, so it goes on leading.
    assert_eq!(t.ticked(), [row("b"), row("a")]);
}

#[test]
fn two_jobs_of_one_row() {
    // How the two end, and what `a` shows after both.
    for (first_done, second_done, second_ends_first, left, tick) in [
        (false, true, false, Some(6), true),
        (false, true, true, Some(6), true),
        (true, false, false, Some(2), true),
        (false, false, false, None, true),
        (false, false, true, None, true),
        (true, true, false, None, false),
    ] {
        let mut t = ticked(&["a"]);
        two_left(&mut t, FIRST);
        send_all(&mut t, SECOND);
        let mut ends = [(FIRST, first_done), (SECOND, second_done)];
        if second_ends_first {
            ends.reverse();
        }
        for (job, done) in ends {
            assert_eq!(t.ended(job, done), !done);
        }
        assert_eq!(
            shows(&t, "a"),
            (8, left, tick),
            "{first_done} {second_done} {second_ends_first}"
        );
    }
}

#[test]
fn a_tick_used_up_by_a_later_click_loses_nothing() {
    // How job 2 ends, if it does, before and after job 1 is cancelled, and
    // what `a` offers then.
    for (before, after, left) in [
        (None, None, Some(6)),
        (Some(true), None, Some(6)),
        (None, Some(true), Some(6)),
        (Some(false), None, None),
        (None, Some(false), None),
    ] {
        let mut t = ticked(&["a"]);
        two_left(&mut t, FIRST);
        t.tick(row("a"), false);
        t.tick(row("a"), true);
        send_all(&mut t, SECOND);
        if let Some(done) = before {
            t.ended(SECOND, done);
        }
        assert!(t.ended(FIRST, false), "{before:?} {after:?}");
        if let Some(done) = after {
            t.ended(SECOND, done);
        }
        assert_eq!(shows(&t, "a"), (8, left, true), "{before:?} {after:?}");
    }
}

/// One thing that can happen to a row, without typing.
#[derive(Debug, Clone, Copy)]
enum Step {
    /// A click that takes all of it, or about three quarters.
    Send {
        all: bool,
    },
    Tick(bool),
    /// The oldest or the newest running job ends.
    End {
        oldest: bool,
        done: bool,
    },
}

const STEPS: [Step; 8] = [
    Step::Send { all: true },
    Step::Send { all: false },
    Step::Tick(true),
    Step::Tick(false),
    Step::End {
        oldest: true,
        done: true,
    },
    Step::End {
        oldest: true,
        done: false,
    },
    Step::End {
        oldest: false,
        done: true,
    },
    Step::End {
        oldest: false,
        done: false,
    },
];

/// The row `a` and what became of its pieces.
#[derive(Clone)]
struct World {
    t: Ticks,
    running: Vec<(JobId, u32)>,
    done: u32,
    /// The person's untick is the last word on the row.
    unticked: bool,
    jobs: u64,
}

impl World {
    /// The pieces offered for the next click, or turned down by an untick.
    fn held(&self) -> u32 {
        let r = row("a");
        if self.unticked || self.t.ticked().contains(&r) {
            self.t.wanted(&r)
        } else {
            0
        }
    }

    /// False when `step` cannot happen now.
    fn take(&mut self, step: Step) -> bool {
        let r = row("a");
        let ticked = self.t.ticked().contains(&r);
        match step {
            Step::Send { all } => {
                let wanted = self.t.wanted(&r);
                let placed = if all { wanted } else { wanted * 3 / 4 };
                if !ticked || placed == 0 {
                    return false;
                }
                self.jobs += 1;
                let job = JobId(self.jobs);
                let left = [(r.clone(), wanted - placed)];
                self.t.sent(job, &[(r, placed)], &left);
                self.running.push((job, placed));
            }
            Step::Tick(on) => {
                if ticked == on {
                    return false;
                }
                self.t.tick(r, on);
                self.unticked = !on;
            }
            Step::End { oldest, done } => {
                // With one job the newest is the oldest.
                if self.running.len() < if oldest { 1 } else { 2 } {
                    return false;
                }
                let at = if oldest { 0 } else { self.running.len() - 1 };
                let (job, pieces) = self.running.remove(at);
                let held = self.held();
                self.t.ended(job, done);
                if done {
                    self.done += pieces;
                    assert_eq!(self.held(), held, "a job that is done");
                } else {
                    // All that the job took is held again, and nothing that
                    // was cut.
                    assert_eq!(self.held(), (held + pieces).min(8), "cancelled");
                }
            }
        }
        true
    }
}

/// Every order of up to `more` further steps. After each one, the pieces of
/// done and running jobs and those held are at least the number.
fn every_order(world: &World, steps: &mut Vec<Step>, more: u32) {
    for step in STEPS {
        let mut next = world.clone();
        steps.push(step);
        let happened = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| next.take(step)));
        let happened = happened.unwrap_or_else(|_| panic!("after {steps:?}"));
        if happened {
            let running: u32 = next.running.iter().map(|(_, pieces)| pieces).sum();
            let covered = next.done + running + next.held();
            assert!(covered >= 8, "{covered} of 8 after {steps:?}");
            if more > 1 {
                every_order(&next, steps, more - 1);
            }
        }
        steps.pop();
    }
}

#[test]
fn no_order_of_clicks_ticks_and_ends_loses_a_piece() {
    let world = World {
        t: ticked(&["a"]),
        running: Vec::new(),
        done: 0,
        unticked: false,
        jobs: 0,
    };
    every_order(&world, &mut Vec::new(), 7);
}

#[test]
fn typing_ends_the_counting() {
    let mut t = ticked(&["a"]);
    two_left(&mut t, FIRST);
    t.take_unsaved();
    // The number typed is the one that was there.
    t.set_count(row("a"), 8);
    assert_eq!(shows(&t, "a"), (8, None, true));
    assert_eq!(numbers(t.take_unsaved()), [(EntryId("a".into()), 8, None)]);
    assert!(!t.ended(FIRST, false));
}

#[test]
fn limits() {
    let mut t = model();
    t.set_count(row("a"), 0);
    assert_eq!(t.count(&row("a")), 1);
    t.set_count(row("a"), 501);
    assert_eq!(t.count(&row("a")), 500);
}

#[test]
fn five_changes_are_one_write() {
    let mut t = model();
    for n in 1..=5 {
        t.set_count(row("a"), n);
    }
    assert_eq!(numbers(t.take_unsaved()), [(EntryId("a".into()), 5, None)]);
    assert!(t.take_unsaved().is_empty());
}

#[test]
fn the_first_ticked_row_leads() {
    let mut t = ticked(&["c", "a", "b"]);
    assert_eq!(t.ticked(), [row("c"), row("a"), row("b")]);
    t.tick(row("c"), true);
    assert_eq!(t.ticked()[0], row("c"));
    t.tick(row("c"), false);
    assert_eq!(t.ticked()[0], row("a"));
    t.tick(row("c"), true);
    assert_eq!(t.ticked(), [row("a"), row("b"), row("c")]);
}

#[test]
fn rows_follow_the_list() {
    let mut t = ticked(&["a", "b"]);
    t.set_count(row("a"), 3);
    // The list still holds the old number of `a`.
    t.rows(&three(), &[]);
    assert_eq!(t.count(&row("a")), 3);
    t.set_count(row("b"), 4);
    t.rows(&[entry("a", 8, None), entry("d", 5, Some(2))], &[]);
    assert_eq!(t.ticked(), [row("a")]);
    assert_eq!(shows(&t, "d"), (5, Some(2), false));
    assert_eq!(numbers(t.take_unsaved()), [(EntryId("a".into()), 3, None)]);
    // A row that is gone takes no tick.
    t.tick(row("b"), true);
    t.set_count(row("b"), 2);
    assert_eq!(t.ticked(), [row("a")]);
    assert!(t.take_unsaved().is_empty());
}

#[test]
fn recent_rows_are_kept_in_memory_only() {
    let recent = Row::Recent("job-1".into());
    let ids = ["job-1".to_string()];
    let mut t = Ticks::default();
    t.rows(&[], &ids);
    assert_eq!(t.count(&recent), 1);
    t.set_count(recent.clone(), 4);
    t.tick(recent.clone(), true);
    t.sent(FIRST, &[(recent.clone(), 3)], &[(recent.clone(), 1)]);
    t.rows(&[], &ids);
    assert_eq!((t.count(&recent), t.left(&recent)), (4, Some(1)));
    assert!(t.take_unsaved().is_empty());
    t.rows(&[], &[]);
    assert!(t.ticked().is_empty());
    assert!(!t.ended(FIRST, false));
}

fn on_disk(config: &Path) -> Ticks {
    let mut t = Ticks::default();
    t.rows(CutList::load(config).entries(), &[]);
    t
}

/// A session with the entries of [`three`] on its list.
fn listed(d: &Dirs) -> Mutex<Session> {
    let mut s = session(d);
    let design = s.doc().document.clone();
    for e in three() {
        s.cut_list.add(e, &design, b"").unwrap();
    }
    Mutex::new(s)
}

fn by_id(mut unsaved: Vec<ticks::Unsaved>) -> Vec<ticks::Unsaved> {
    unsaved.sort_by(|a, b| a.id.0.cmp(&b.id.0));
    unsaved
}

#[test]
fn after_a_restart() {
    let d = dirs();
    let session = listed(&d);
    let mut t = on_disk(d.config.path());
    t.set_count(row("b"), 12);
    t.tick(row("a"), true);
    two_left(&mut t, FIRST);
    t.set_count(row("c"), 3);
    let unsaved = t.take_unsaved();
    // An entry removed before the write is passed over and stays gone.
    cut_list::remove(&session, &EntryId("c".into())).unwrap();
    assert!(ticks::save(&session, &unsaved).is_empty());

    let t = on_disk(d.config.path());
    assert!(t.ticked().is_empty());
    assert_eq!(shows(&t, "a"), (8, Some(2), false));
    assert_eq!(shows(&t, "b"), (12, None, false));
    assert_eq!(CutList::load(d.config.path()).entries().len(), 2);
    let s = session.lock().unwrap();
    let mut held: Vec<_> = (s.cut_list.entries().iter())
        .map(|e| (e.id.0.as_str(), e.count, e.left))
        .collect();
    held.sort();
    assert_eq!(held, [("a", 8, Some(2)), ("b", 12, None)]);
}

#[test]
fn a_failed_write_is_due_again() {
    let d = dirs();
    let session = listed(&d);
    let mut t = on_disk(d.config.path());
    t.set_count(row("a"), 3);
    t.set_count(row("b"), 4);
    // A file in place of the folder blocks every write.
    let folder = d.config.path().join("cut-list");
    let away = d.config.path().join("away");
    std::fs::rename(&folder, &away).unwrap();
    std::fs::write(&folder, b"").unwrap();
    let failed = ticks::save(&session, &t.take_unsaved());
    assert_eq!(failed.len(), 2);
    let count = |s: &Mutex<Session>| s.lock().unwrap().cut_list.entries()[0].count;
    assert_eq!(count(&session), 8, "memory follows the disk");
    // `b` changes, and its newer number is taken for writing.
    t.set_count(row("b"), 5);
    let newer = t.take_unsaved();
    t.put_back(&failed);
    let again = t.take_unsaved();
    assert_eq!(numbers(again.clone()), [(EntryId("a".into()), 3, None)]);

    std::fs::remove_file(&folder).unwrap();
    std::fs::rename(&away, &folder).unwrap();
    let due = by_id([again, newer].concat());
    assert!(ticks::save(&session, &due).is_empty());
    let t = on_disk(d.config.path());
    assert_eq!((t.count(&row("a")), t.count(&row("b"))), (3, 5));
}

/// Starts `other` on a thread of `scope` and comes back once it waits for
/// the running write, or is over.
fn start_during_a_write<'s>(
    scope: &'s std::thread::Scope<'s, '_>,
    session: &Mutex<Session>,
    other: impl FnOnce() + Send + 's,
) {
    let other = scope.spawn(other);
    while session.lock().unwrap().cut_list.writers() < 2 && !other.is_finished() {
        std::thread::yield_now();
    }
}

fn names_and_counts(entries: &[Entry]) -> Vec<(&str, &str, u32)> {
    let mut all: Vec<_> = (entries.iter())
        .map(|e| (e.id.0.as_str(), e.name.as_str(), e.count))
        .collect();
    all.sort();
    all
}

#[test]
fn a_rename_during_the_write_of_a_number_keeps_both() {
    let d = dirs();
    let session = listed(&d);
    let id = EntryId("a".into());
    std::thread::scope(|scope| {
        let written = cut_list::change_writing(
            &session,
            &id,
            |e| e.count = 12,
            |config, entry| {
                start_during_a_write(scope, &session, || {
                    assert!(cut_list::change(&session, &id, |e| e.name = "new".into()).unwrap());
                });
                store::write_head(config, entry)
            },
        );
        assert!(written.unwrap());
    });
    let both = ("a", "new", 12);
    let on_disk = CutList::load(d.config.path());
    assert_eq!(names_and_counts(on_disk.entries())[0], both);
    let s = session.lock().unwrap();
    assert_eq!(names_and_counts(s.cut_list.entries())[0], both);
}

#[test]
fn a_remove_during_a_write_wins() {
    let d = dirs();
    let session = listed(&d);
    let id = EntryId("a".into());
    std::thread::scope(|scope| {
        cut_list::change_writing(
            &session,
            &id,
            |e| e.count = 12,
            |config, entry| {
                start_during_a_write(scope, &session, || {
                    cut_list::remove(&session, &id).unwrap();
                });
                store::write_head(config, entry)
            },
        )
        .unwrap();
    });
    assert_eq!(CutList::load(d.config.path()).entries().len(), 2);
    assert_eq!(session.lock().unwrap().cut_list.entries().len(), 2);
    // What is gone is not written again.
    let late = Unsaved {
        id: id.clone(),
        count: 3,
        left: None,
        changed: Changed::Count,
        out: Some(2),
    };
    assert!(!cut_list::change(&session, &id, |e| e.count = 3).unwrap());
    assert!(ticks::save(&session, &[late]).is_empty());
    assert_eq!(CutList::load(d.config.path()).entries().len(), 2);
}

#[test]
fn the_session_is_free_while_a_write_is_under_way() {
    let d = dirs();
    let session = listed(&d);
    let written = cut_list::change_writing(
        &session,
        &EntryId("a".into()),
        |e| e.count = 12,
        |config, entry| {
            let free = std::thread::scope(|scope| {
                let other = scope.spawn(|| session.try_lock().is_ok());
                other.join().unwrap()
            });
            assert!(free);
            store::write_head(config, entry)
        },
    );
    assert!(written.unwrap());
}

/// The mark follows the job: it is written when the job is made, when a tick
/// changes what would come back, and when the job ends.
#[test]
fn the_mark_says_what_would_come_back() {
    let mut t = ticked(&["a"]);
    let mark = |t: &mut Ticks| -> Vec<(Option<u32>, Changed)> {
        let all = t.take_unsaved().into_iter();
        all.map(|u| (u.out, u.changed)).collect()
    };
    two_left(&mut t, FIRST);
    assert_eq!(mark(&mut t), [(Some(6), Changed::Left)]);
    send_all(&mut t, SECOND);
    assert_eq!(mark(&mut t), [(Some(8), Changed::Left)]);
    t.ended(SECOND, true);
    assert_eq!(mark(&mut t), [(Some(6), Changed::Nothing)]);
    // Ticked again it asks for all 8 anyway.
    t.tick(row("a"), true);
    assert_eq!(mark(&mut t), [(Some(0), Changed::Nothing)]);
    t.ended(FIRST, true);
    assert_eq!(mark(&mut t), [(None, Changed::Nothing)]);
    assert!(mark(&mut t).is_empty());

    // Stopped while FlatCraft closes: the pieces are back, the mark stays.
    send_all(&mut t, FIRST);
    t.take_unsaved();
    assert!(t.ended_untold(FIRST));
    assert_eq!(mark(&mut t), [(Some(0), Changed::Nothing)]);
}

/// The numbers of another window are taken over, but not over one's own.
#[test]
fn numbers_of_another_window_are_followed() {
    let mut t = ticked(&["a"]);
    let theirs = |count, left| entry("a", count, left);
    t.follow(&theirs(8, Some(5)));
    assert_eq!(shows(&t, "a"), (8, Some(5), true));
    assert!(t.take_unsaved().is_empty(), "it is not written back");
    t.set_count(row("a"), 9);
    t.follow(&theirs(20, None));
    assert_eq!(shows(&t, "a"), (9, None, true));
    t.take_unsaved();
    t.follow(&theirs(20, None));
    assert_eq!(shows(&t, "a"), (20, None, true));
    // Nothing comes back to a number that was set meanwhile.
    send_all(&mut t, FIRST);
    t.take_unsaved();
    t.follow(&theirs(3, None));
    assert!(!t.ended(FIRST, false));
    assert_eq!(shows(&t, "a"), (3, None, false));
}
