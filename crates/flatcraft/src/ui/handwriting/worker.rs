//! Writes by hand on a thread of its own, with the three steps of
//! [`flatcraft_engine::handwriting`]: the window only plans the writing,
//! takes the lines as they come and may stop it. A frame never waits for
//! the thread.

use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};

use flatcraft_core::document::ObjectId;
use flatcraft_core::geometry::CutPath;
use flatcraft_core::text::Align;
use flatcraft_engine::CommandError;
use flatcraft_engine::handwriting::{
    self, Ask, BUSY_WINDOW, CLOSED, GONE, Job, Pace, STOPPED, STOPPED_FIRST, Strokes, Target, Turn,
    Written,
};
use flatcraft_engine::session::{Origin, UnlockedHook};
use flatcraft_mcp::SharedSession;
use serde_json::Value;

use super::{LOOK, stop, try_lock};
use crate::ui::lock;

/// The name of the worker thread.
pub const WORKER: &str = "flatcraft-handwriting";

/// What the unlocked hook hears between the store and the last word.
pub const STORED: &str = "flatcraft-handwriting-stored";

/// The thread died: nothing was stored.
const CRASHED: &str = "FlatCraft hit an internal error, so this command changed nothing.";

/// What the thread tells the window.
enum Told {
    /// The line at this index is finished, or kept as it was.
    Line(usize, Strokes),
    /// The last word. The turn to write is free again.
    End(Result<Value, CommandError>),
}

/// What was stored: the document's revision with it, the object and its
/// new geometry, shared with the document.
#[derive(Debug, Clone)]
pub struct Landed {
    pub doc_rev: u64,
    pub object: u64,
    pub geometry: Arc<Vec<CutPath>>,
}

/// One writing as the window draws it.
#[derive(Debug)]
struct Writing {
    /// Which one it is, for what is kept of it between frames.
    number: u64,
    doc_id: u64,
    object: Option<u64>,
    /// The other objects, when several get another hand together.
    others: Vec<u64>,
    at: Option<[f64; 2]>,
    /// The lines of all of them, one object after the other.
    words: Vec<String>,
    size_mm: Option<f64>,
    line_spacing: Option<f64>,
    align: Option<Align>,
    /// The lines the network writes, by index.
    new_lines: Vec<usize>,
    done: Vec<Option<Strokes>>,
    /// Set by the thread under the session lock that stored it, so a
    /// snapshot that has the new writing always finds it set.
    landed: Arc<Mutex<Option<Landed>>>,
}

impl Writing {
    fn landed(&self) -> Option<Landed> {
        let landed = self.landed.lock();
        landed.unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Takes each line that came, and the last word of the thread when it
    /// is there: an error when the thread died without one.
    fn take(&mut self, rx: &Receiver<Told>) -> Option<Result<Value, CommandError>> {
        loop {
            match rx.try_recv() {
                Ok(Told::Line(i, strokes)) => {
                    if let Some(line) = self.done.get_mut(i) {
                        *line = Some(strokes);
                    }
                }
                Ok(Told::End(result)) => return Some(result),
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    return Some(Err(CommandError::Failed(CRASHED.into())));
                }
            }
        }
    }

    fn run(&self, pace: Option<&Pace>) -> Running<'_> {
        let line = pace.map_or(0, Pace::line);
        Running {
            doc_id: self.doc_id,
            object: self.object,
            others: &self.others,
            at: self.at,
            line,
            lines: self.words.len(),
            progress: pace.map_or(1.0, Pace::progress),
            loading: !self.new_lines.is_empty() && pace.is_some() && line == 0,
            new_lines: !self.new_lines.is_empty(),
            new_line: self.new_lines.iter().filter(|i| **i < line).count(),
            new_count: self.new_lines.len(),
            done: &self.done,
            size_mm: self.size_mm,
            line_spacing: self.line_spacing,
            align: self.align,
            landed: self.landed(),
            number: self.number,
        }
    }
}

/// The writing at work.
struct Live {
    writing: Writing,
    session: SharedSession,
    pace: Arc<Pace>,
    rx: Receiver<Told>,
    ctx: egui::Context,
}

/// A stopped writing whose thread still has to give up its line.
struct Ending {
    writing: Writing,
    rx: Receiver<Told>,
    /// Its end is still to be told: the person stopped it.
    tell: bool,
}

/// Writes one handwriting at a time. Its thread lives only while it
/// writes.
#[derive(Default)]
pub struct Worker {
    live: Option<Live>,
    ending: Option<Ending>,
    /// Stored, and drawn by the preview until the object's new shape is
    /// built.
    landed: Option<Writing>,
    started: u64,
}

/// What is written now.
#[derive(Debug, Clone)]
pub struct Running<'a> {
    pub doc_id: u64,
    /// The object it changes; `None` for a new one.
    pub object: Option<u64>,
    /// The other ones, when it writes several. Their lines count as one
    /// list, and the mat shows them only when all are stored.
    pub others: &'a [u64],
    /// The starting point of a new one, mm.
    pub at: Option<[f64; 2]>,
    /// The number of the line at work, from 1; 0 before the first.
    pub line: usize,
    /// How many lines it has, the kept and the empty ones too.
    pub lines: usize,
    /// How much of the new lines is written, from 0 to 1.
    pub progress: f64,
    /// It has not begun to write: the model loads.
    pub loading: bool,
    /// It has lines the network writes; else it only moves lines.
    pub new_lines: bool,
    /// The number of the line at work among the new ones, from 1, and how
    /// many new ones there are.
    pub new_line: usize,
    pub new_count: usize,
    /// The lines there are, by index: the kept ones at once, each new one
    /// when it is finished. An empty line never is.
    pub done: &'a [Option<Strokes>],
    /// The letter size asked for; `None` when the letters keep theirs.
    pub size_mm: Option<f64>,
    /// The other settings that decide the places; `None` stays as it is.
    pub line_spacing: Option<f64>,
    pub align: Option<Align>,
    /// It is stored already, only the thread's last word is missing.
    pub landed: Option<Landed>,
    /// Which writing it is.
    pub number: u64,
}

/// How a writing ended.
#[derive(Debug, Clone, PartialEq)]
pub struct Ended {
    pub doc_id: u64,
    /// The object it was to change; `None` for a new one, whose id is in
    /// `result`.
    pub object: Option<u64>,
    /// The reply of the command. A stop that came too late gives this too.
    pub result: Result<Value, CommandError>,
}

impl std::fmt::Debug for Worker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Worker")
            .field("running", &self.running())
            .field("stopping", &self.stopping())
            .finish_non_exhaustive()
    }
}

/// Nobody is left to see it: the window closed.
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Worker {
    /// Starts to write `ask` in the document `doc_id`. What can be refused
    /// at once is.
    ///
    /// # Errors
    ///
    /// Everything [`handwriting::begin`] refuses, and when something else
    /// is written: also a stopped writing, until its thread gave up.
    pub fn start(
        &mut self,
        ctx: &egui::Context,
        session: SharedSession,
        doc_id: u64,
        ask: Ask,
    ) -> Result<(), CommandError> {
        self.start_all(ctx, session, doc_id, vec![ask])
    }

    /// [`start`](Self::start) for several objects that get another hand:
    /// they are written one after the other and stored as one undo step.
    ///
    /// # Errors
    ///
    /// As [`start`](Self::start), for the first that is refused.
    pub fn start_all(
        &mut self,
        ctx: &egui::Context,
        session: SharedSession,
        doc_id: u64,
        asks: Vec<Ask>,
    ) -> Result<(), CommandError> {
        if self.busy() {
            return Err(CommandError::Refused(BUSY_WINDOW.into()));
        }
        // The preview, which needs these, shows only one.
        let first = asks.first();
        let at = first.and_then(|ask| match ask.target {
            Target::New { at } => Some(at),
            Target::Change(_) => None,
        });
        let line_spacing = first.and_then(|ask| ask.line_spacing);
        let align = first.and_then(|ask| ask.align);
        let pace = Arc::new(Pace::new());
        pace.set_document(doc_id);
        let (jobs, turn, hook) = {
            let mut s = lock(&session);
            s.refresh_prefs_now();
            let jobs = asks
                .into_iter()
                .map(|ask| handwriting::begin(&s, doc_id, ask));
            let jobs = jobs.collect::<Result<Vec<Job>, _>>()?;
            let turn = match jobs.iter().all(|job| job.new_lines().is_empty()) {
                true => None,
                false => Some(s.handwriter.take_with(Origin::User, Arc::clone(&pace))?),
            };
            (jobs, turn, s.unlocked_hook.clone())
        };
        let mut objects = jobs.iter().filter_map(|job| Some(job.object()?.0));
        let object = objects.next();
        let others = objects.collect();
        let mut words = Vec::new();
        let mut new_lines = Vec::new();
        for job in &jobs {
            new_lines.extend(job.new_lines().iter().map(|i| words.len() + i));
            words.extend_from_slice(job.lines());
        }
        self.started += 1;
        let writing = Writing {
            number: self.started,
            doc_id,
            object,
            others,
            at,
            size_mm: jobs.first().and_then(Job::size_mm),
            line_spacing,
            align,
            new_lines,
            done: vec![None; words.len()],
            words,
            landed: Arc::default(),
        };
        let (tx, rx) = mpsc::channel();
        let work = Work {
            session: Arc::clone(&session),
            doc_id,
            pace: Arc::clone(&pace),
            hook,
            landed: Arc::clone(&writing.landed),
            tx: tx.clone(),
            ctx: ctx.clone(),
        };
        std::thread::Builder::new()
            .name(WORKER.into())
            .spawn(move || {
                // Asks for a frame at the very end, also after a panic: the
                // frame then finds the last word, or nobody at the other
                // end.
                struct Ask(egui::Context);
                impl Drop for Ask {
                    fn drop(&mut self) {
                        self.0.request_repaint();
                    }
                }
                let _ask = Ask(work.ctx.clone());
                let tx = tx;
                // Takes the turn with it, so it is free before the window
                // hears of the end.
                let result = work.run(jobs, turn);
                let _ = tx.send(Told::End(result));
            })
            .map_err(|e| {
                CommandError::Failed(format!("FlatCraft could not start to write: {e}"))
            })?;
        self.landed = None;
        self.live = Some(Live {
            writing,
            session,
            pace,
            rx,
            ctx: ctx.clone(),
        });
        ctx.request_repaint();
        Ok(())
    }

    /// Stops the writing: its lines are gone from the next frame on. The
    /// thread may need up to a second to give up its line
    /// ([`stopping`](Self::stopping)); nothing of it is stored then. When
    /// the stop came too late, the writing was stored already and
    /// [`poll`](Self::poll) says so.
    pub fn stop(&mut self) {
        if let Some(live) = self.live.take() {
            stop(&live.session, &live.pace);
            self.end(live, true);
        }
    }

    /// Lets a stopped writing give up on its own.
    fn end(&mut self, live: Live, tell: bool) {
        live.ctx.request_repaint();
        self.ending = Some(Ending {
            writing: live.writing,
            rx: live.rx,
            tell,
        });
    }

    /// What is written now; `None` also for a stopped writing.
    pub fn running(&self) -> Option<Running<'_>> {
        let live = self.live.as_ref()?;
        Some(live.writing.run(Some(&live.pace)))
    }

    /// A stopped writing still has to give up its line: a new one waits
    /// for that.
    pub fn stopping(&self) -> bool {
        self.ending.is_some()
    }

    /// Its thread runs.
    pub fn busy(&self) -> bool {
        self.live.is_some() || self.ending.is_some()
    }

    /// What the preview draws: the writing at work, or the one just stored,
    /// also when a stop came too late for it.
    pub(super) fn shown(&self) -> Option<Running<'_>> {
        let late = || self.ending.as_ref().map(|e| e.writing.run(None));
        let landed = || Some(self.landed.as_ref()?.run(None));
        self.running()
            .or_else(|| late().filter(|run| run.landed.is_some()))
            .or_else(landed)
    }

    /// The stored writing is drawn by its object now.
    pub(super) fn forget_landed(&mut self) {
        self.landed = None;
    }

    /// Takes what the thread told, and ends the work when its document or
    /// its object is gone. Every frame calls it before it looks at the
    /// document, whatever workspace shows. Never waits.
    pub fn poll(&mut self) -> Option<Ended> {
        if let Some(ending) = &mut self.ending
            && let Some(result) = ending.writing.take(&ending.rx)
            && let Some(Ending { writing, tell, .. }) = self.ending.take()
            && tell
        {
            let stopped = match writing.object {
                Some(_) => STOPPED,
                None => STOPPED_FIRST,
            };
            let ended = Ended {
                doc_id: writing.doc_id,
                object: writing.object,
                // Whatever ended it, the person stopped it. An Ok was
                // faster than the stop.
                result: result.map_err(|_| CommandError::Refused(stopped.into())),
            };
            self.landed = ended.result.is_ok().then_some(writing);
            return Some(ended);
        }
        let live = self.live.as_mut()?;
        let (over, gone) = match live.writing.take(&live.rx) {
            Some(result) => (result, false),
            None => match live.gone() {
                Some(why) => (Err(CommandError::Refused(why.into())), true),
                None => {
                    live.ctx.request_repaint_after(LOOK);
                    return None;
                }
            },
        };
        let live = self.live.take()?;
        let ended = Ended {
            doc_id: live.writing.doc_id,
            object: live.writing.object,
            result: over,
        };
        if gone {
            self.end(live, false);
        } else if ended.result.is_ok() {
            self.landed = Some(live.writing);
        }
        Some(ended)
    }
}

impl Live {
    /// Why the writing has nowhere to go any more; it is stopped then.
    /// `None` too while somebody else has the session: a later frame looks.
    fn gone(&self) -> Option<&'static str> {
        let s = try_lock(&self.session)?;
        if self.writing.landed().is_some() {
            return None;
        }
        let why = match s.doc_index(self.writing.doc_id) {
            Err(_) => CLOSED,
            Ok(i) => {
                let doc = &s.docs[i].document;
                let mut all = self.writing.object.iter().chain(&self.writing.others);
                if all.all(|id| doc.get(ObjectId(*id)).is_some()) {
                    return None;
                }
                GONE
            }
        };
        self.pace.stop();
        Some(why)
    }
}

/// What the thread works with.
struct Work {
    session: SharedSession,
    doc_id: u64,
    pace: Arc<Pace>,
    hook: Option<UnlockedHook>,
    landed: Arc<Mutex<Option<Landed>>>,
    tx: Sender<Told>,
    ctx: egui::Context,
}

impl Work {
    /// Writes `jobs` and stores them. The session is locked for a moment
    /// before each line, and to store.
    fn run(&self, jobs: Vec<Job>, turn: Option<Turn>) -> Result<Value, CommandError> {
        if let Some(hook) = &self.hook {
            (hook.0)(WORKER);
        }
        let on = |i: usize, strokes: &Strokes| {
            let _ = self.tx.send(Told::Line(i, strokes.clone()));
            self.ctx.request_repaint();
        };
        let still = || {
            let mut s = lock(&self.session);
            // Another window may have removed the hand.
            s.refresh_prefs_now();
            jobs.iter().try_for_each(|job| job.still_fits(&s))
        };
        let written = handwriting::write_all(&jobs, turn.as_ref(), &on, &still)?;
        let reply = self.store(jobs, written)?;
        if let Some(hook) = &self.hook {
            (hook.0)(STORED);
        }
        Ok(reply)
    }

    fn store(&self, jobs: Vec<Job>, written: Vec<Written>) -> Result<Value, CommandError> {
        let mut s = lock(&self.session);
        s.refresh_prefs_now();
        // `store` asks this only for lines the network wrote.
        if self.pace.is_stopped()
            && let Some(job) = jobs.first()
        {
            return Err(job.stopped());
        }
        // A new object gets selected, unless the person selected something
        // else meanwhile: then they work there.
        let selected = s.doc_index(self.doc_id).ok();
        let selected = selected.map(|i| s.docs[i].selection.clone());
        let new = jobs.iter().any(|job| job.object().is_none());
        let picked = jobs.iter().find_map(Job::picked).cloned();
        let jobs = jobs.into_iter().zip(written).collect();
        let reply = handwriting::store_all(&mut s, jobs, Origin::User)?;
        if let Some(selected) = selected.filter(|x| new && !x.is_empty())
            && let Ok(i) = s.doc_index(self.doc_id)
        {
            s.docs[i].selection = selected;
        }
        if let Ok(i) = s.doc_index(self.doc_id)
            && let Some(object) = reply["id"].as_u64()
            && let Some(o) = s.docs[i].document.get(ObjectId(object))
        {
            *self.landed.lock().unwrap_or_else(PoisonError::into_inner) = Some(Landed {
                doc_rev: s.docs[i].revision(),
                object,
                geometry: Arc::clone(&o.geometry),
            });
        }
        if let Some(hand) = picked {
            s.hand_used(&hand);
        }
        Ok(reply)
    }
}
