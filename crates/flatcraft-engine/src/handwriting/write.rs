//! Writing in three steps, so the session lock is free while the network
//! writes:
//!
//! 1. [`begin`], under the lock: checks what is asked and plans which lines
//!    are written.
//! 2. [`write`], without the lock and without a document: words to strokes.
//! 3. [`store`], under the lock again: one command with one undo step. It
//!    refuses when the words changed meanwhile.

use std::collections::HashMap;
use std::hash::BuildHasher as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use flatcraft_core::document::{Document, Object, ObjectId};
use flatcraft_core::handwriting::{HandRef, Handwriting, Line, MAX_LINES, SIZE_MM};
use flatcraft_core::text::Align;
use gargot::{Control, MAX_LINE_CHARS, WriteError, line_length, unsupported};
use kurbo::Point;
use serde_json::{Value, json};

use super::build::{name_of, set};
use super::hands::{self, BUILT_IN_ID, HandId, Hands, Whose};
use super::writer::Needs;
use super::{
    CHANGED, CLOSED, EMPTY, GONE, HAND_GONE, NO_HAND, NOT_HANDWRITING, SIZE_RANGE, STOPPED,
    STOPPED_FIRST, Strokes, TOO_LONG, TOO_MANY_LINES, Turn, UNSUPPORTED, letter_mm, place,
    size_now, strokes_of,
};
use crate::commands::check_exists;
use crate::commands::text::empty_object;
use crate::projection::redirect_one;
use crate::registry::Command;
use crate::session::{CommandError, Origin, Session, internal_error};
use crate::text::snap_size;

/// The commands of a new handwriting and of a changed one.
pub(crate) const NEW: &str = "object.handwriting";
pub(crate) const CHANGE: &str = "object.set_handwriting";

/// A line longer than this is too long without a closer look: spaces and
/// characters nobody can see do not count for [`MAX_LINE_CHARS`], but a
/// line of a file or an agent may hold any number of them.
const MAX_RAW_CHARS: usize = 10 * MAX_LINE_CHARS;

/// The settings a new handwriting starts with: those used last in this
/// session.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HandwritingDefaults {
    pub size_mm: f64,
    pub line_spacing: f64,
    pub align: Align,
    pub neatness: f64,
}

impl Default for HandwritingDefaults {
    fn default() -> Self {
        Self {
            size_mm: 8.0,
            line_spacing: 1.0,
            align: Align::Left,
            neatness: 0.5,
        }
    }
}

impl Session {
    /// The settings a new handwriting starts with: those used last in this
    /// session, else the built-in ones.
    pub fn handwriting_defaults(&self) -> HandwritingDefaults {
        self.last_handwriting.unwrap_or_default()
    }

    /// The person wrote with the hand they picked: the next new handwriting
    /// starts with it. When that cannot be stored, it counts here anyway, and
    /// the next store takes it along ([`Session::write_prefs`]). No registry
    /// command calls this.
    pub fn hand_used(&mut self, hand: &HandRef) {
        let last = HandId::parse(&hand.id);
        if self.prefs.handwriting.last == last && self.hand_not_stored.is_none() {
            return;
        }
        self.hand_not_stored = Some(last);
        let _ = self.update_prefs(|_| {});
    }

    /// The hands there are to write with, and which was used last.
    pub fn hands(&self) -> Hands {
        self.handwriter.hands(&self.prefs.handwriting)
    }
}

/// What to write by hand. A setting that is `None` stays as it is; a new
/// handwriting takes [`Session::handwriting_defaults`].
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub target: Target,
    pub lines: Option<Vec<String>>,
    pub size_mm: Option<f64>,
    pub line_spacing: Option<f64>,
    pub align: Option<Align>,
    pub neatness: Option<f64>,
    /// The hand that writes, by its id. Another one than the handwriting has
    /// writes all lines anew. A new one is written with the hand used last
    /// when it is `None`.
    pub hand: Option<HandRef>,
    /// Write all lines anew, also with the same words.
    pub again: bool,
}

impl Ask {
    /// Nothing asked of `target` yet.
    pub fn new(target: Target) -> Self {
        Self {
            target,
            lines: None,
            size_mm: None,
            line_spacing: None,
            align: None,
            neatness: None,
            hand: None,
            again: false,
        }
    }
}

/// What is written.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Target {
    /// A new object with its starting point at `at` on the mat.
    New { at: [f64; 2] },
    /// This object, and its linked copies.
    Change(ObjectId),
}

/// Where the strokes of a line come from.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Plan {
    /// A line without words has none.
    Blank,
    /// The line at this index of the object as it is.
    Kept(usize),
    /// It is written.
    New,
}

/// How far a point may be off, in letter heights, and still be the same:
/// strokes are taken back from a file with a millionth of a millimetre,
/// at any size.
const SAME_POINT: f64 = 1e-3;

/// What an object said when [`begin`] looked, and how it was written. Is it
/// something else at the end, the result is not used. Its place, size,
/// align and line distance may change meanwhile.
#[derive(Debug, Clone, PartialEq)]
struct Seen {
    words: Vec<String>,
    hard_to_read: Vec<bool>,
    neatness: f64,
    hand: Option<HandRef>,
    strokes: Option<Vec<Strokes>>,
}

impl Seen {
    fn of(h: &Handwriting, strokes: Option<Vec<Strokes>>) -> Self {
        Self {
            words: h.lines.iter().map(|l| l.words.clone()).collect(),
            hard_to_read: h.lines.iter().map(|l| l.hard_to_read).collect(),
            neatness: h.neatness,
            hand: h.hand.clone(),
            strokes,
        }
    }

    /// Whether `o` still is what was seen: also another try at the same
    /// words is something else.
    fn is(&self, o: &Object) -> bool {
        let same_words = o.handwriting.as_ref().is_some_and(|h| self.says(h));
        same_words
            && match (&self.strokes, &strokes_of(o)) {
                (Some(a), Some(b)) => {
                    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_strokes(a, b))
                }
                (a, b) => a.is_none() && b.is_none(),
            }
    }

    fn says(&self, h: &Handwriting) -> bool {
        self.neatness == h.neatness
            && self.hand == h.hand
            && self.words.len() == h.lines.len()
            && self
                .words
                .iter()
                .zip(&self.hard_to_read)
                .zip(&h.lines)
                .all(|((words, hard), l)| *hard == l.hard_to_read && *words == l.words)
    }
}

fn same_strokes(a: &Strokes, b: &Strokes) -> bool {
    let near = |(p, q): (&[f64; 2], &[f64; 2])| {
        (p[0] - q[0]).abs() <= SAME_POINT && (p[1] - q[1]).abs() <= SAME_POINT
    };
    a.paths.len() == b.paths.len()
        && a.paths
            .iter()
            .zip(b.paths.iter())
            .all(|(a, b)| a.len() == b.len() && a.iter().zip(b).all(near))
}

/// One handwriting to write, checked and planned ([`begin`]).
#[derive(Debug, Clone)]
pub struct Job {
    doc_id: u64,
    /// The words and the size are checked, the lines are in `words`.
    ask: Ask,
    words: Vec<String>,
    plan: Vec<Plan>,
    neatness: f64,
    /// Who writes the new lines, `None` without any.
    hand: Option<HandRef>,
    /// Its model, when it is not the built-in one.
    needs: Option<Needs>,
    /// The strokes of the lines that are kept, by line.
    kept: Vec<(usize, Strokes)>,
    /// `None` for a new object.
    seen: Option<Seen>,
    /// Nothing differs from the object as it is.
    idle: bool,
}

impl Job {
    /// The lines the network writes, as indices from 0. Without any the job
    /// needs no [`Turn`] and no model.
    pub fn new_lines(&self) -> Vec<usize> {
        let new = self.plan.iter().enumerate();
        new.filter(|(_, f)| **f == Plan::New)
            .map(|(i, _)| i)
            .collect()
    }

    /// The object it changes: the original when a projection was asked for.
    /// `None` for a new one.
    pub fn object(&self) -> Option<ObjectId> {
        match self.ask.target {
            Target::New { .. } => None,
            Target::Change(id) => Some(id),
        }
    }

    /// The hand that writes the new lines. `None` without any: then no hand
    /// is needed.
    pub fn hand(&self) -> Option<&HandRef> {
        self.hand.as_ref()
    }

    /// The hand somebody picked for the new lines. `None` when it was not
    /// asked for one, or needs none.
    pub fn picked(&self) -> Option<&HandRef> {
        self.hand.as_ref().filter(|_| self.ask.hand.is_some())
    }

    /// The words of all lines.
    pub fn lines(&self) -> &[String] {
        &self.words
    }

    /// The letter size that was asked for. `None` for an object that keeps
    /// the size of its letters, also when the size asked for is the one it
    /// has.
    pub fn size_mm(&self) -> Option<f64> {
        self.ask.size_mm
    }

    /// Whether the result can still be stored: the document is open, the
    /// object has the words and the strokes [`begin`] saw, and the hand is
    /// in the list.
    ///
    /// # Errors
    ///
    /// The refusal [`store`] would give.
    pub fn still_fits(&self, s: &Session) -> Result<(), CommandError> {
        let index = s
            .doc_index(self.doc_id)
            .map_err(|_| CommandError::Refused(CLOSED.into()))?;
        self.fits_in(&s.docs[index].document)?;
        self.has_its_hand(s)
    }

    /// The person may have removed the hand meanwhile, also in another
    /// window.
    fn has_its_hand(&self, s: &Session) -> Result<(), CommandError> {
        let hand = self.hand.as_ref().filter(|h| h.id != BUILT_IN_ID);
        let there = |h: &HandRef| {
            let id = HandId::parse(&h.id);
            id.is_some_and(|id| s.prefs.handwriting.find(&id).is_some())
        };
        match hand.is_none_or(there) {
            true => Ok(()),
            false => Err(CommandError::Refused(HAND_GONE.into())),
        }
    }

    fn fits_in(&self, doc: &Document) -> Result<(), CommandError> {
        let (Target::Change(id), Some(seen)) = (self.ask.target, &self.seen) else {
            return Ok(());
        };
        let o = doc
            .get(id)
            .ok_or_else(|| CommandError::Refused(GONE.into()))?;
        match seen.is(o) {
            true => Ok(()),
            false => Err(CommandError::Refused(CHANGED.into())),
        }
    }
}

fn invalid(why: impl Into<String>) -> CommandError {
    CommandError::InvalidParams(why.into())
}

/// The refusal of the characters `signs`. One that cannot be seen is named
/// by its number.
fn cannot_write(signs: &[char]) -> CommandError {
    let hidden = |c: char| c.is_control() || c.escape_debug().to_string().starts_with("\\u");
    let names: Vec<String> = signs
        .iter()
        .map(|c| match hidden(*c) {
            true => format!("U+{:04X}", u32::from(*c)),
            false => c.to_string(),
        })
        .collect();
    invalid(UNSUPPORTED.replace("{chars}", &names.join(" ")))
}

fn too_long(line: usize) -> CommandError {
    invalid(TOO_LONG.replace("{n}", &(line + 1).to_string()))
}

/// Whether there is nothing to write in `words`: not a character, or only
/// some nobody can see.
fn is_blank(words: &str) -> bool {
    words.chars().nth(MAX_RAW_CHARS).is_none() && line_length(words) == 0
}

/// For each line of `new` the line of `old` with the same words, in order:
/// as many as possible (the longest common subsequence). `None` in `old` is
/// a line that cannot be kept, in `new` one without words.
fn matched<'a>(old: &[Option<&'a str>], new: &[Option<&'a str>]) -> Vec<Option<usize>> {
    // Numbers in place of the words, so words of any length are read once.
    let mut numbers: HashMap<&str, usize> = HashMap::new();
    let mut number = |lines: &[Option<&'a str>]| -> Vec<Option<usize>> {
        let mut out = Vec::with_capacity(lines.len());
        for line in lines {
            let next = numbers.len();
            out.push(line.map(|w| *numbers.entry(w.trim()).or_insert(next)));
        }
        out
    };
    let (old, new) = (number(old), number(new));
    let same = |i: usize, j: usize| old[i].is_some() && old[i] == new[j];
    // The most pairs of the lines from i and from j on.
    let mut best = vec![vec![0_usize; new.len() + 1]; old.len() + 1];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            best[i][j] = match same(i, j) {
                true => best[i + 1][j + 1] + 1,
                false => best[i + 1][j].max(best[i][j + 1]),
            };
        }
    }
    let mut out = vec![None; new.len()];
    let (mut i, mut j) = (0, 0);
    while i < old.len() && j < new.len() {
        if same(i, j) {
            out[j] = Some(i);
            (i, j) = (i + 1, j + 1);
        } else if best[i + 1][j] >= best[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// Checks `ask` for the document `doc_id` and plans which lines are
/// written: those without the same words in the object as it is; all with
/// `again`, with another neatness or hand, or when its strokes cannot be
/// told apart. For a projection its original is changed. The size an object has already
/// ([`size_now`]) is no new size: its letters stay. Changes nothing.
///
/// # Errors
///
/// Anything that would stop the writing later, but for the model: words,
/// characters, ranges, the document and the object.
pub fn begin(s: &Session, doc_id: u64, ask: Ask) -> Result<Job, CommandError> {
    let doc = &s.docs[s.doc_index(doc_id)?].document;
    let mut ask = ask;
    let mut old = None;
    if let Target::Change(id) = &mut ask.target {
        check_exists(doc, *id)?;
        *id = redirect_one(doc, *id);
        old = doc.get(*id);
    }
    let mut job = plan(doc_id, old, s.handwriting_defaults(), &s.hands(), ask)?;
    let id = job.hand.as_ref().and_then(|h| HandId::parse(&h.id));
    job.needs = id.map(|id| Needs::new(&s.config_dir, &id));
    Ok(job)
}

/// What [`begin`] checks and plans, without a session: for `old`, the
/// object of [`Target::Change`] as it is, the settings a new one starts
/// with, and the `hands` there are. The window asks it whether something
/// can be written.
///
/// # Errors
///
/// As [`begin`].
pub fn plan(
    doc_id: u64,
    old: Option<&Object>,
    defaults: HandwritingDefaults,
    hands: &Hands,
    ask: Ask,
) -> Result<Job, CommandError> {
    let mut ask = ask;
    let old = match ask.target {
        Target::New { .. } => None,
        Target::Change(id) => {
            let o = old.ok_or_else(|| internal_error(CHANGE))?;
            let h = o
                .handwriting
                .as_ref()
                .ok_or_else(|| invalid(NOT_HANDWRITING.replace("{id}", &id.0.to_string())))?;
            Some((o, h))
        }
    };
    ask.size_mm = ask.size_mm.map(snap_size);
    if let Some((o, _)) = old {
        ask.size_mm = ask.size_mm.filter(|size| *size != size_now(o));
    }
    if old.is_none() {
        ask.size_mm = ask.size_mm.or(Some(defaults.size_mm));
    }
    let words = match (ask.lines.take(), old) {
        (Some(lines), _) => lines,
        (None, Some((_, h))) => h.lines.iter().map(|l| l.words.clone()).collect(),
        (None, None) => Vec::new(),
    };
    if words.len() > MAX_LINES {
        return Err(invalid(TOO_MANY_LINES));
    }
    let blank: Vec<bool> = words.iter().map(|w| is_blank(w)).collect();
    if blank.iter().all(|b| *b) {
        return Err(invalid(EMPTY));
    }

    // The settings as they will be.
    let now = old.map_or(defaults, |(o, h)| HandwritingDefaults {
        size_mm: size_now(o),
        line_spacing: h.line_spacing,
        align: h.align,
        neatness: h.neatness,
    });
    let wanted = settings(&ask, now);
    if !SIZE_MM.contains(&ask.size_mm.unwrap_or(*SIZE_MM.start())) {
        return Err(invalid(SIZE_RANGE));
    }
    let planned = Handwriting {
        lines: words.iter().map(|w| line(w, 0)).collect(),
        // The size after a resize may lie outside the range.
        size_mm: 1.0,
        line_spacing: wanted.line_spacing,
        align: wanted.align,
        neatness: wanted.neatness,
        baseline: [0.0, 0.0],
        hand: None,
    };
    planned
        .check()
        .map_err(|why| invalid(format!("The handwriting {why}")))?;

    // The hand it has, and the one that writes.
    let has = match old {
        Some((_, h)) => match hands::of(h, hands) {
            Whose::Here(hand) => Some(hand),
            Whose::NotHere(_) | Whose::NotKnown => None,
        },
        None => Some(hands.last().hand.clone()),
    };
    let its_own = |id: &str| {
        let kept = old.and_then(|(_, h)| h.hand.as_ref());
        [has.as_ref(), kept]
            .into_iter()
            .flatten()
            .any(|h| h.id == id)
    };
    let another = ask.hand.as_ref().is_some_and(|h| !its_own(&h.id));
    let hand = match &ask.hand {
        Some(h) => hands.find(&h.id).map(|h| h.hand.clone()),
        None => has.clone(),
    };

    let idle = old.is_some_and(|(_, h)| {
        !ask.again && !another && wanted == now && h.lines.iter().map(|l| &l.words).eq(&words)
    });
    let strokes = old.and_then(|(o, _)| strokes_of(o));
    let keeps = !ask.again && !another && wanted.neatness == now.neatness;
    let plan: Vec<Plan> = {
        let old_lines: Vec<Option<&str>> = match (old, &strokes) {
            (Some((_, h)), Some(strokes)) if keeps => {
                let lines = h.lines.iter().zip(strokes);
                lines
                    .map(|(l, s)| (!s.paths.is_empty()).then_some(&*l.words))
                    .collect()
            }
            _ => Vec::new(),
        };
        let new_lines: Vec<Option<&str>> = words
            .iter()
            .zip(&blank)
            .map(|(w, blank)| (!blank).then_some(&**w))
            .collect();
        let pairs = matched(&old_lines, &new_lines).into_iter().zip(&blank);
        pairs
            .map(|(pair, blank)| match pair {
                _ if *blank || idle => Plan::Blank,
                Some(i) => Plan::Kept(i),
                None => Plan::New,
            })
            .collect()
    };

    // A line that is kept is never refused: it may come from a file.
    let new = || {
        let lines = words.iter().zip(&plan).enumerate();
        lines.filter(|(_, (_, f))| **f == Plan::New)
    };
    for (i, (line, _)) in new() {
        if line.chars().nth(MAX_RAW_CHARS).is_some() || line_length(line) > MAX_LINE_CHARS {
            return Err(too_long(i));
        }
    }
    let mut signs = Vec::new();
    for sign in new().flat_map(|(_, (line, _))| unsupported(line)) {
        if !signs.contains(&sign) {
            signs.push(sign);
        }
    }
    if !signs.is_empty() {
        return Err(cannot_write(&signs));
    }
    let writes = plan.contains(&Plan::New);
    if writes && hand.is_none() {
        return Err(CommandError::Refused(NO_HAND.into()));
    }

    let kept = plan
        .iter()
        .enumerate()
        .filter_map(|(i, f)| match (f, &strokes) {
            (Plan::Kept(old), Some(strokes)) => Some((i, strokes[*old].clone())),
            _ => None,
        })
        .collect();
    Ok(Job {
        doc_id,
        neatness: wanted.neatness,
        hand: hand.filter(|_| writes),
        needs: None,
        seen: old.map(|(_, h)| Seen::of(h, strokes)),
        ask,
        words,
        plan,
        kept,
        idle,
    })
}

/// The settings `now` with those of `ask` in their place.
fn settings(ask: &Ask, now: HandwritingDefaults) -> HandwritingDefaults {
    HandwritingDefaults {
        size_mm: ask.size_mm.unwrap_or(now.size_mm),
        line_spacing: ask.line_spacing.unwrap_or(now.line_spacing),
        align: ask.align.unwrap_or(now.align),
        neatness: ask.neatness.unwrap_or(now.neatness),
    }
}

fn line(words: &str, strokes: usize) -> Line {
    Line {
        words: words.to_owned(),
        strokes,
        model: String::new(),
        hard_to_read: false,
    }
}

/// Stop and progress of one job, shared with whoever watches it
/// ([`Turn::pace`], [`Handwriter::at_work`](super::Handwriter::at_work)).
#[derive(Debug, Default)]
pub struct Pace {
    stopped: AtomicBool,
    at: Mutex<At>,
    /// The document it writes in, once that is known.
    doc: OnceLock<u64>,
}

/// The line at work.
#[derive(Debug, Default)]
struct At {
    /// Its number, from 1; 0 before the first.
    line: usize,
    done: usize,
    /// How many lines there are to write.
    of: usize,
    control: Arc<Control>,
}

impl Pace {
    /// A new one, for one job.
    pub fn new() -> Self {
        Self::default()
    }

    /// Says that the job is for the document `doc`: no open takes the place
    /// of that document while it writes ([`Session::may_be_replaced`]).
    pub fn set_document(&self, doc: u64) {
        let _ = self.doc.set(doc);
    }

    /// The document it writes in.
    pub fn document(&self) -> Option<u64> {
        self.doc.get().copied()
    }

    fn at(&self) -> std::sync::MutexGuard<'_, At> {
        self.at.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Stops the work soon, also in the middle of a line.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.at().control.cancel();
    }

    /// Whether [`stop`](Self::stop) was called.
    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    /// The number of the line at work, counted from 1 with the empty and
    /// the kept ones; 0 before the first.
    pub fn line(&self) -> usize {
        self.at().line
    }

    /// How much of all new lines is written, from 0 to 1.
    pub fn progress(&self) -> f64 {
        let at = self.at();
        (at.done as f64 + at.control.progress()) / at.of.max(1) as f64
    }

    /// The control for the line at the index `line`, the one after `done`
    /// others `of` all. A stop that came before reaches it too.
    fn next(&self, line: usize, done: usize, of: usize) -> Arc<Control> {
        let control = Arc::new(Control::new());
        *self.at() = At {
            line: line + 1,
            done,
            of,
            control: Arc::clone(&control),
        };
        // `stop` sets its flag before it looks for the control, so one of
        // the two always finds the other.
        if self.is_stopped() {
            control.cancel();
        }
        control
    }
}

/// The lines [`write`] made, for [`store`].
#[derive(Debug)]
pub struct Written {
    /// A stop counts until it is stored. `None` without new lines.
    pace: Option<Arc<Pace>>,
    /// What the new lines say wrote them ([`Line::model`]).
    model: String,
    /// The new lines, by index.
    lines: HashMap<usize, Strokes>,
}

/// Writes the new lines of `job`, one after another. It takes seconds:
/// never call it with the session lock. `turn` may be `None` for a job
/// without new lines.
///
/// `on` gets the kept lines first (at once, before the model is loaded),
/// then each finished one, with its index. `still` is asked before each
/// line and stops the work with its error. The [`Pace`] of `turn` stops it
/// too.
///
/// # Errors
///
/// It was stopped, there is no model, the model cannot write a character,
/// or the error of `still`. A panic of the model is the usual internal
/// error.
pub fn write(
    job: &Job,
    turn: Option<&Turn>,
    on: &dyn Fn(usize, &Strokes),
    still: &dyn Fn() -> Result<(), CommandError>,
) -> Result<Written, CommandError> {
    let of = job.new_lines().len();
    write_part(
        job,
        turn,
        on,
        still,
        Part {
            of,
            ..Part::default()
        },
    )
}

/// [`write`] for several jobs, one after the other in the same `turn`. The
/// lines of all of them count as one list, for `on` and for the [`Pace`].
///
/// # Errors
///
/// As [`write`]. Nothing of any job can be stored then.
pub fn write_all(
    jobs: &[Job],
    turn: Option<&Turn>,
    on: &dyn Fn(usize, &Strokes),
    still: &dyn Fn() -> Result<(), CommandError>,
) -> Result<Vec<Written>, CommandError> {
    let mut part = Part {
        of: jobs.iter().map(|j| j.new_lines().len()).sum(),
        ..Part::default()
    };
    let mut all = Vec::with_capacity(jobs.len());
    for job in jobs {
        all.push(write_part(job, turn, on, still, part)?);
        part.first += job.words.len();
        part.done += job.new_lines().len();
    }
    Ok(all)
}

/// Where a job stands among several.
#[derive(Debug, Clone, Copy, Default)]
struct Part {
    /// The lines of the jobs before it.
    first: usize,
    /// The new ones of them.
    done: usize,
    /// The new lines of all jobs.
    of: usize,
}

fn write_part(
    job: &Job,
    turn: Option<&Turn>,
    on: &dyn Fn(usize, &Strokes),
    still: &dyn Fn() -> Result<(), CommandError>,
    part: Part,
) -> Result<Written, CommandError> {
    let mut written = Written {
        pace: None,
        model: String::new(),
        lines: HashMap::new(),
    };
    for (i, strokes) in &job.kept {
        on(part.first + *i, strokes);
    }
    let new = job.new_lines();
    if new.is_empty() {
        return Ok(written);
    }
    let broken = |_| internal_error(job.command());
    let turn = turn.ok_or_else(|| internal_error(job.command()))?;
    let pace = turn.pace();
    job.goes_on(&pace)?;
    let own = job.needs.as_ref().map(Needs::file);
    if own.is_none() && job.hand.as_ref().is_none_or(|h| h.id != BUILT_IN_ID) {
        return Err(internal_error(job.command()));
    }
    let loaded = catch_unwind(AssertUnwindSafe(|| turn.load(own))).map_err(broken)?;
    // Stopped while it loaded, whatever came out.
    job.goes_on(&pace)?;
    let (model, writer) = match loaded {
        Ok(loaded) => loaded,
        // Its file may be gone because the person removed the hand.
        Err(e) => return Err(still().err().unwrap_or(e)),
    };
    // The name in an own model is that of a file, and may be a person's.
    written.model = match (own, &job.hand) {
        (Some(_), Some(hand)) => hand.id.clone(),
        _ => model,
    };
    for (done, i) in new.iter().enumerate() {
        job.goes_on(&pace)?;
        still()?;
        let control = pace.next(part.first + *i, part.done + done, part.of);
        // Fresh keys for every line, so no two tries are the same.
        let seed = std::hash::RandomState::new().hash_one(i);
        let line = catch_unwind(AssertUnwindSafe(|| {
            writer(&job.words[*i], job.neatness, seed, &control)
        }));
        let strokes = line.map_err(broken)?.map_err(|e| match e {
            WriteError::Cancelled => job.stopped(),
            // A model may know fewer characters than Gargot.
            WriteError::Unsupported(signs) => cannot_write(&signs),
            WriteError::TooLong(_) => too_long(*i),
            other => CommandError::Failed(other.to_string()),
        })?;
        job.goes_on(&pace)?;
        on(part.first + *i, &strokes);
        written.lines.insert(*i, strokes);
    }
    written.pace = Some(pace);
    Ok(written)
}

impl Job {
    /// The refusal when somebody stopped it.
    pub fn stopped(&self) -> CommandError {
        let why = match self.ask.target {
            Target::New { .. } => STOPPED_FIRST,
            Target::Change(_) => STOPPED,
        };
        CommandError::Refused(why.into())
    }

    fn goes_on(&self, pace: &Pace) -> Result<(), CommandError> {
        match pace.is_stopped() {
            true => Err(self.stopped()),
            false => Ok(()),
        }
    }

    /// The command it is, for undo and errors.
    fn command(&self) -> &'static str {
        match self.ask.target {
            Target::New { .. } => NEW,
            Target::Change(_) => CHANGE,
        }
    }

    /// Makes the new object, or changes the one there is, with what was
    /// written; kept lines and settings nobody asked to change are those of
    /// now. In the active document of `s`, inside a command.
    pub(crate) fn land(&self, s: &mut Session, written: &Written) -> Result<Value, CommandError> {
        let doc = &s.doc().document;
        self.fits_in(doc)?;
        let old = match self.ask.target {
            Target::New { .. } => None,
            Target::Change(id) => doc.get(id),
        };
        if let Some(o) = old.filter(|_| self.idle) {
            return Ok(self.reply(o));
        }
        let was = old.and_then(|o| o.handwriting.as_ref());
        let defaults = s.handwriting_defaults();
        let now = was.map_or(defaults, |h| HandwritingDefaults {
            size_mm: old.map_or(defaults.size_mm, |o| letter_mm(h, &o.transform)),
            line_spacing: h.line_spacing,
            align: h.align,
            neatness: h.neatness,
        });
        let wanted = settings(&self.ask, now);
        let old_strokes = old.and_then(strokes_of).unwrap_or_default();
        let mut lines = Vec::with_capacity(self.words.len());
        let mut strokes = Vec::with_capacity(self.words.len());
        for (i, (words, plan)) in self.words.iter().zip(&self.plan).enumerate() {
            let mut line = line(words, 0);
            let changed = || CommandError::Refused(CHANGED.into());
            let of_line = match plan {
                Plan::Blank => Strokes::default(),
                Plan::Kept(j) => {
                    line.model = was.ok_or_else(changed)?.lines[*j].model.clone();
                    old_strokes.get(*j).ok_or_else(changed)?.clone()
                }
                Plan::New => {
                    line.model = written.model.clone();
                    let new = written.lines.get(&i);
                    new.ok_or_else(|| internal_error(self.command()))?.clone()
                }
            };
            line.hard_to_read = of_line.hard_to_read;
            line.strokes = of_line.paths.len();
            lines.push(line);
            strokes.push(of_line);
        }
        let placed = place(&strokes, wanted.line_spacing, wanted.align, wanted.size_mm);
        let h = Handwriting {
            lines,
            size_mm: placed.size_mm,
            line_spacing: wanted.line_spacing,
            align: wanted.align,
            neatness: wanted.neatness,
            baseline: placed.baseline,
            hand: (self.hand.clone()).or_else(|| was.and_then(|h| h.hand.clone())),
        };

        let st = s.doc_mut();
        let id = match self.ask.target {
            Target::Change(id) => id,
            Target::New { at: [x, y] } => {
                let doc = &mut st.document;
                let id = doc.take_id();
                let mut o = empty_object(id, name_of(&h), Point::new(x, y));
                o.step = crate::steps::active(doc);
                doc.objects.push(o);
                st.selection.clear();
                st.selection.insert(id);
                id
            }
        };
        set(&mut st.document, id, h, &placed).map_err(CommandError::Failed)?;
        let reply = st.document.get(id).map(|o| self.reply(o));
        // Only what was asked for: nobody typed the size after a resize.
        s.last_handwriting = Some(settings(&self.ask, defaults));
        reply.ok_or_else(|| internal_error(self.command()))
    }

    fn reply(&self, o: &Object) -> Value {
        let written: Vec<usize> = self.new_lines().iter().map(|i| i + 1).collect();
        json!({
            "id": o.id.0,
            "size_mm": size_now(o),
            "written": written,
            "hard_to_read": o.handwriting.as_ref().map(hard_lines).unwrap_or_default(),
        })
    }
}

/// The numbers of the lines that may be hard to read, from 1.
pub(crate) fn hard_lines(h: &Handwriting) -> Vec<usize> {
    let lines = h.lines.iter().enumerate();
    lines
        .filter(|(_, l)| l.hard_to_read)
        .map(|(i, _)| i + 1)
        .collect()
}

/// Puts what was `written` into the document of `job`, active or not, as
/// one undo step. The object may have moved meanwhile: its place, its
/// size and its other settings are those of now.
///
/// # Errors
///
/// It was stopped, the document was closed, the object or the hand is gone,
/// or its words or strokes changed since [`begin`]. Nothing is changed then.
pub fn store(
    s: &mut Session,
    job: Job,
    written: Written,
    origin: Origin,
) -> Result<Value, CommandError> {
    store_all(s, vec![(job, written)], origin)
}

/// [`store`] for several jobs of one document, as one undo step. The reply is
/// that of the first one.
///
/// # Errors
///
/// As [`store`]. One that does not fit any more keeps all of them out.
pub fn store_all(
    s: &mut Session,
    jobs: Vec<(Job, Written)>,
    origin: Origin,
) -> Result<Value, CommandError> {
    for (job, written) in &jobs {
        if let Some(pace) = &written.pace {
            job.goes_on(pace)?;
        }
    }
    let (first, _) = jobs.first().ok_or_else(|| internal_error(CHANGE))?;
    let doc_id = first.doc_id;
    if jobs.iter().any(|(job, _)| job.doc_id != doc_id) {
        return Err(internal_error(CHANGE));
    }
    let index = s
        .doc_index(doc_id)
        .map_err(|_| CommandError::Refused(CLOSED.into()))?;
    for (job, _) in &jobs {
        job.has_its_hand(s)?;
    }
    let command = first.command();
    let active = std::mem::replace(&mut s.active, index);
    let result = s.run_prepared(&Store { command, jobs }, origin);
    s.active = active;
    s.drop_stale_sims();
    result
}

/// The command that stores what was written.
struct Store {
    command: &'static str,
    jobs: Vec<(Job, Written)>,
}

impl Command for Store {
    fn id(&self) -> &'static str {
        self.command
    }
    fn title(&self) -> &'static str {
        ""
    }
    fn description(&self) -> &'static str {
        ""
    }
    fn params_schema(&self) -> schemars::Schema {
        schemars::schema_for!(crate::commands::NoParams)
    }
    fn mutates_document(&self) -> bool {
        true
    }
    fn run(&self, s: &mut Session, _: Value, _: Origin) -> Result<Value, CommandError> {
        let mut reply = None;
        for (job, written) in &self.jobs {
            let landed = job.land(s, written)?;
            reply.get_or_insert(landed);
        }
        reply.ok_or_else(|| internal_error(self.command))
    }
}

/// How a sample is written: always the same, so two hands can be compared.
pub(super) const SAMPLE_NEATNESS: f64 = 0.5;
/// Of the seeds 1 to 40 the one that is read best, with the built-in model
/// and with the same network as an own one: every letter is whole, the t of
/// "sort" has its bar and the full stop stands clear.
pub(super) const SAMPLE_SEED: u64 = 31;

/// Writes the line `words` for nobody but the eye, with the model file
/// `own`, `None` for the built-in one, whichever is in memory. It takes
/// seconds: never call it with the session lock. The [`Pace`] of `turn`
/// stops it.
///
/// # Errors
///
/// It was stopped, the model cannot be used, or it cannot write a
/// character.
pub fn sample(turn: &Turn, own: Option<&Path>, words: &str) -> Result<Strokes, CommandError> {
    let stopped = || CommandError::Refused(STOPPED_FIRST.into());
    let broken = |_| internal_error("handwriting sample");
    let pace = turn.pace();
    if pace.is_stopped() {
        return Err(stopped());
    }
    let loaded = catch_unwind(AssertUnwindSafe(|| turn.load(own))).map_err(broken)?;
    if pace.is_stopped() {
        return Err(stopped());
    }
    let (_, writer) = loaded?;
    let control = pace.next(0, 0, 1);
    let line = catch_unwind(AssertUnwindSafe(|| {
        writer(words, SAMPLE_NEATNESS, SAMPLE_SEED, &control)
    }));
    line.map_err(broken)?.map_err(|e| match e {
        WriteError::Cancelled => stopped(),
        WriteError::Unsupported(signs) => cannot_write(&signs),
        other => CommandError::Failed(other.to_string()),
    })
}
