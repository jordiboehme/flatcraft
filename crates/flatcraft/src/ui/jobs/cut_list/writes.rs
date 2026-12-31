//! The writes of the cut list: numbers, a new name, how to mirror, a removal
//! and its Undo, one after the other, each on a thread.
//!
//! A write leaves the queue only when it is done, or when it failed and the
//! window knows what of. Without a thread for it, or after a crash of one,
//! it stays first in line and is tried again ([`Writer::again_after`]). One
//! that crashes [`TRIES`] times counts as failed, so the ones behind it go
//! on. A new design that crashes counts as failed at once: it would crash
//! again, and nothing of it is on the list.

use std::collections::VecDeque;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use flatcraft_core::document::Mirror;
use flatcraft_engine::cut_list::take::{self, Taken};
use flatcraft_engine::cut_list::ticks::{self, Unsaved};
use flatcraft_engine::cut_list::{self as engine, EntryId, GivenBack, Removed};
use flatcraft_engine::session::CommandError;
use flatcraft_mcp::SharedSession;

use crate::ui::put_on_list::why_not_written;

/// How often a write is tried that crashes.
const TRIES: u32 = 3;
/// How long closing FlatCraft waits for the last writes.
const EXIT_WAIT: Duration = Duration::from_secs(5);

/// One change of the list on disk.
#[derive(Clone)]
pub(super) enum Work {
    Save(Vec<Unsaved>),
    Rename(EntryId, String),
    /// How to mirror these, each with the name its row has.
    Mirror(Vec<(EntryId, String)>, Mirror),
    /// With the name the row has.
    TakeOff(EntryId, String),
    PutBack(Arc<Removed>),
    /// A new design, with the name the note gives it.
    Put(Arc<Taken>, String),
    /// The pieces a FlatCraft had out that is gone.
    GiveBack,
}

/// What a write came to.
pub(super) enum Done {
    Saved(Vec<(Unsaved, io::Error)>),
    Renamed(EntryId, String, io::Result<bool>),
    /// The ones that are not written with their names, and why; the others.
    Mirrored(Vec<(EntryId, String, io::Error)>, Vec<EntryId>),
    TakenOff(EntryId, String, io::Result<Option<Arc<Removed>>>),
    PutBack(Arc<Removed>, io::Result<()>),
    /// With its name.
    Put(String, Result<PutOn, CommandError>),
    GivenBack(GivenBack),
}

/// A new design that is on the list.
pub(super) struct PutOn {
    /// How many are on the list now.
    pub waiting: usize,
    /// Without a machine it cannot be ticked.
    pub has_machine: bool,
}

impl Work {
    fn run(self, session: &SharedSession) -> Done {
        match self {
            Self::Save(unsaved) => Done::Saved(ticks::save(session, &unsaved)),
            Self::Rename(id, name) => {
                let done = engine::change(session, &id, |e| e.name.clone_from(&name));
                Done::Renamed(id, name, done)
            }
            Self::Mirror(rows, mirror) => {
                let (mut failed, mut written) = (Vec::new(), Vec::new());
                for (id, name) in rows {
                    match engine::change(session, &id, |e| e.answer_mirror(mirror)) {
                        Ok(_) => written.push(id),
                        Err(e) => failed.push((id, name, e)),
                    }
                }
                Done::Mirrored(failed, written)
            }
            Self::TakeOff(id, name) => {
                let done = engine::take_off(session, &id);
                Done::TakenOff(id, name, done.map(|r| r.map(Arc::new)))
            }
            Self::PutBack(removed) => {
                let done = engine::put_back(session, &removed);
                Done::PutBack(removed, done)
            }
            Self::Put(taken, name) => match take::put(session, Taken::clone(&taken)) {
                Ok(entry) => {
                    let waiting = crate::ui::lock(session).cut_list.entries().len();
                    let has_machine = entry.machine.is_some();
                    let on = PutOn {
                        waiting,
                        has_machine,
                    };
                    Done::Put(entry.name, Ok(on))
                }
                Err(e) => Done::Put(name, Err(e)),
            },
            Self::GiveBack => Done::GivenBack(engine::give_back(session)),
        }
    }

    /// The answer for a write that is given up.
    fn failed(self) -> Done {
        let e = || io::Error::other("something went wrong in FlatCraft");
        match self {
            Self::Save(unsaved) => Done::Saved(unsaved.into_iter().map(|u| (u, e())).collect()),
            Self::Rename(id, name) => Done::Renamed(id, name, Err(e())),
            Self::Mirror(rows, _) => {
                let failed = rows.into_iter().map(|(id, name)| (id, name, e()));
                Done::Mirrored(failed.collect(), Vec::new())
            }
            Self::TakeOff(id, name) => Done::TakenOff(id, name, Err(e())),
            Self::PutBack(removed) => Done::PutBack(removed, Err(e())),
            Self::Put(_, name) => {
                let why = "Something went wrong in FlatCraft. Try it again.";
                Done::Put(name, Err(CommandError::Refused(why.into())))
            }
            // The marks stay for the next start.
            Self::GiveBack => Done::GivenBack(GivenBack::default()),
        }
    }
}

/// What a thread does.
pub type Job = Box<dyn FnOnce() + Send>;

/// Gives each write its thread. Tests put a failing or a slow one in.
pub struct Writer {
    pub start: Arc<dyn Fn(Job) -> io::Result<()> + Send + Sync>,
    /// How long a write waits that no thread could do.
    pub again_after: Duration,
    /// How long closing FlatCraft waits for the last writes.
    pub exit_wait: Duration,
    /// Takes what nobody can be shown any more while FlatCraft closes.
    pub warn: Arc<dyn Fn(&str) + Send + Sync>,
}

impl Default for Writer {
    fn default() -> Self {
        Self {
            start: Arc::new(|job| {
                let name = "flatcraft-cut-list".to_string();
                std::thread::Builder::new().name(name).spawn(job).map(drop)
            }),
            again_after: Duration::from_secs(2),
            exit_wait: EXIT_WAIT,
            warn: Arc::new(|text| eprintln!("warning: {text}")),
        }
    }
}

/// The writes in line and the one that runs.
#[derive(Default)]
pub(super) struct Writes {
    queue: VecDeque<Work>,
    running: Option<(Work, Receiver<Done>)>,
    /// When the first in line is tried again.
    again: Option<Instant>,
    crashes: u32,
    /// No thread did the first in line yet, and that was told.
    stuck: bool,
}

impl Writes {
    pub fn push(&mut self, work: Work) {
        self.queue.push_back(work);
    }

    /// Whether `is` holds for a write in line.
    pub fn any(&self, is: impl Fn(&Work) -> bool) -> bool {
        self.queue.iter().any(is)
    }

    /// The pieces of a FlatCraft that is gone are on their way back.
    pub fn gives_back(&self) -> bool {
        let of = |w: &Work| matches!(w, Work::GiveBack);
        self.running.as_ref().is_some_and(|(w, _)| of(w)) || self.any(of)
    }

    /// Whether numbers of `id` are on their way to the disk.
    pub fn saves(&self, id: &EntryId) -> bool {
        let of = |w: &Work| matches!(w, Work::Save(rows) if rows.iter().any(|row| row.id == *id));
        self.running.as_ref().is_some_and(|(w, _)| of(w)) || self.any(of)
    }

    /// Nothing runs and nothing is in line.
    pub fn idle(&self) -> bool {
        self.queue.is_empty() && self.running.is_none()
    }

    /// The writes wait for a thread that works.
    pub fn stuck(&self) -> bool {
        self.stuck
    }

    /// What the write that ran came to; the error the first time it did
    /// not even get that far.
    pub fn take(&mut self, writer: &Writer) -> Option<Result<Done, io::Error>> {
        let (_, rx) = self.running.as_ref()?;
        let answer = match rx.try_recv() {
            Err(TryRecvError::Empty) => return None,
            answer => answer.ok(),
        };
        let (work, _) = self.running.take()?;
        if answer.is_none() {
            self.crashes += 1;
            if self.crashes < TRIES && !matches!(work, Work::Put(..)) {
                let e = io::Error::other("something went wrong in FlatCraft");
                return self.back(work, writer, e).map(Err);
            }
        }
        self.crashes = 0;
        self.stuck = false;
        Some(Ok(answer.unwrap_or_else(|| work.failed())))
    }

    /// `work` goes back to the front of the line.
    fn back(&mut self, work: Work, writer: &Writer, e: io::Error) -> Option<io::Error> {
        self.queue.push_front(work);
        self.again = Some(Instant::now() + writer.again_after);
        (!std::mem::replace(&mut self.stuck, true)).then_some(e)
    }

    /// Starts the next write, if none runs; the error the first time that
    /// is not possible.
    pub fn next(
        &mut self,
        writer: &Writer,
        session: &SharedSession,
        ctx: &egui::Context,
    ) -> Option<io::Error> {
        if self.running.is_some() || self.queue.is_empty() {
            return None;
        }
        if let Some(wait) = (self.again).and_then(|at| at.checked_duration_since(Instant::now())) {
            ctx.request_repaint_after(wait);
            return None;
        }
        self.again = None;
        let work = self.queue.pop_front()?;
        let (tx, rx) = mpsc::channel();
        let (mine, session, repaint) = (work.clone(), Arc::clone(session), ctx.clone());
        let started = (writer.start)(Box::new(move || {
            // Wakes the window also after a crash, once `tx` is gone.
            let _wake = Wake(repaint);
            let tx = tx;
            let _ = tx.send(mine.run(&session));
        }));
        match started {
            Ok(()) => {
                self.running = Some((work, rx));
                None
            }
            Err(e) => {
                ctx.request_repaint_after(writer.again_after);
                self.back(work, writer, e)
            }
        }
    }

    /// FlatCraft closes: does everything in line and `last`, in their order,
    /// and waits for that no longer than [`Writer::exit_wait`]. Then nothing
    /// more is started. Without a thread it is done right here: a write
    /// that hangs on its thread holds it no longer than that either, only
    /// one that hangs right here cannot be left. No note can be shown any
    /// more, so a new design that did not make it is named in a warning, and
    /// so is one whose write still runs then and may land after all.
    pub fn finish(&mut self, last: Vec<Unsaved>, writer: &Writer, session: &SharedSession) {
        let running = self.running.take();
        let mut work = std::mem::take(&mut self.queue);
        // Nobody could be told: the next start does it.
        work.retain(|w| !matches!(w, Work::GiveBack));
        work.push_back(Work::Save(last));
        let puts = Arc::new(Puts::of(running.iter().map(|(w, _)| w).chain(&work)));
        if let Some((Work::Put(..), _)) = &running {
            puts.start();
        }
        let (mine, warn) = (Arc::clone(&puts), Arc::clone(&writer.warn));
        let (tx, rx) = mpsc::channel();
        let session = Arc::clone(session);
        let until = Instant::now() + writer.exit_wait;
        let job: Job = Box::new(move || {
            // What failed or crashed a moment ago gets one more try, before
            // the newer changes.
            let again = match running {
                None => None,
                Some((work, rx)) => {
                    let left = until.saturating_duration_since(Instant::now());
                    match rx.recv_timeout(left) {
                        Ok(Done::Saved(failed)) => {
                            Some(Work::Save(failed.into_iter().map(|(row, _)| row).collect()))
                        }
                        Ok(done) => {
                            mine.settle(&done, &*warn);
                            None
                        }
                        Err(RecvTimeoutError::Disconnected) => Some(work),
                        // It still runs: a newer one never overtakes it.
                        Err(RecvTimeoutError::Timeout) => return,
                    }
                }
            };
            for work in again.into_iter().chain(work) {
                if Instant::now() >= until {
                    return;
                }
                if matches!(work, Work::Put(..)) {
                    mine.start();
                }
                // One that crashes takes none of the others with it.
                let once = || catch_unwind(AssertUnwindSafe(|| work.clone().run(&session))).ok();
                let done = once().or_else(once);
                mine.settle(&done.unwrap_or_else(|| work.failed()), &*warn);
            }
            let _ = tx.send(());
        });
        let job = Arc::new(Mutex::new(Some(job)));
        let take =
            |job: &Mutex<Option<Job>>| job.lock().unwrap_or_else(PoisonError::into_inner).take();
        let theirs = Arc::clone(&job);
        let started = (writer.start)(Box::new(move || {
            if let Some(job) = take(&theirs) {
                job();
            }
        }));
        match started {
            Ok(()) => {
                let _ = rx.recv_timeout(writer.exit_wait);
            }
            Err(_) => {
                if let Some(job) = take(&job) {
                    job();
                }
            }
        }
        let (started, left) = puts.left();
        for (i, name) in left.iter().enumerate() {
            (writer.warn)(&match i == 0 && started {
                true => format!(
                    "the design '{name}' was not finished before FlatCraft closed, look at the list next time"
                ),
                false => not_on_list(name, "it was not written before FlatCraft closed"),
            });
        }
    }
}

/// The new designs whose end is open while FlatCraft closes, by name and in
/// their order: they are written one after the other.
struct Puts(Mutex<Open>);

#[derive(Default)]
struct Open {
    names: VecDeque<String>,
    /// The write of the first one was started.
    started: bool,
}

impl Puts {
    fn of<'a>(work: impl Iterator<Item = &'a Work>) -> Self {
        let names = work.filter_map(|w| match w {
            Work::Put(_, name) => Some(name.clone()),
            _ => None,
        });
        Self(Mutex::new(Open {
            names: names.collect(),
            started: false,
        }))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Open> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The write of the first one starts.
    fn start(&self) {
        self.lock().started = true;
    }

    /// `done` is the end of the first one, if it is one of them at all: a
    /// refused one is named, unless the wait for it is over and it was.
    fn settle(&self, done: &Done, warn: &dyn Fn(&str)) {
        let Done::Put(name, end) = done else {
            return;
        };
        let mut open = self.lock();
        open.started = false;
        if open.names.pop_front().is_some()
            && let Err(e) = end
        {
            warn(&not_on_list(name, &why_not_written(e)));
        }
    }

    /// Takes the ones that are still open, and whether the write of the
    /// first one was started.
    fn left(&self) -> (bool, VecDeque<String>) {
        let open = std::mem::take(&mut *self.lock());
        (open.started, open.names)
    }
}

fn not_on_list(name: &str, why: &str) -> String {
    format!("the design '{name}' is not on the cut list: {why}")
}

struct Wake(egui::Context);

impl Drop for Wake {
    fn drop(&mut self) {
        self.0.request_repaint();
    }
}
