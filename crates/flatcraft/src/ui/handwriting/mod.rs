//! Handwriting in the window: it is written on a worker ([`worker`]), and
//! the finished lines show on the mat at once ([`preview`]). All of it is
//! window state: no command, save, undo step, export or job can see a line
//! before the whole writing is stored.

pub mod draft;
pub mod drafts;
pub mod preview;
pub mod tool;
pub mod worker;

use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::Duration;

use flatcraft_core::handwriting::HandRef;
use flatcraft_engine::handwriting::hands::Hands;
use flatcraft_engine::handwriting::{Ask, BROKEN, MISSING, OWN_BROKEN, Pace, Ready, Target, plan};
use flatcraft_engine::session::Origin;
use flatcraft_engine::{CommandError, Session};
use flatcraft_mcp::SharedSession;

pub use draft::{Draft, Of, picked, several};
pub use drafts::Drafts;
pub use preview::Preview;
pub use worker::{Ended, Running, Worker};

use super::inspector::InspectorView;
use super::offset_card::object_of;
use super::prepare::{ObjView, PrepareState, Snapshot};
use super::rails::SidePanel;

/// How often the window looks how far the writing is.
const LOOK: Duration = Duration::from_millis(100);

/// What the window knows of handwriting between frames.
#[derive(Debug, Default)]
pub struct HandwritingState {
    /// Writes for the person.
    pub worker: Worker,
    /// The agent that writes by hand now, in any document.
    pub agent: Option<AgentWriting>,
    /// How the last writing of the window ended, until somebody takes it.
    pub ended: Option<Ended>,
    /// What the person changed in the Handwriting section and did not
    /// write yet, for each handwriting.
    pub drafts: Drafts,
    /// Put the cursor behind the words of this object, once the section
    /// shows it.
    pub to_words: Option<Of>,
    /// What was added to the words of this one did not fit in whole.
    pub too_long: Option<(u64, Of)>,
    /// Whose fields the section shows in this frame, and in the last one.
    shows: Vec<(u64, Of)>,
    showed: Vec<(u64, Of)>,
    /// The drafts the worker writes, more than one when several get another
    /// hand: the fields show them until the end.
    sent: Vec<Draft>,
    /// The projects the person closed.
    closed: Vec<u64>,
    /// Where the canvas drew the marker of a new handwriting in the last
    /// frame, mm (tests).
    pub marker: Option<[f64; 2]>,
    /// When it began, in the time of the window.
    began: f64,
    checked: Vec<Checked>,
    placed: preview::Cache,
}

/// Whether an ask can be written: worked out once for each.
#[derive(Debug)]
struct Checked {
    doc_id: u64,
    doc_rev: u64,
    ask: Ask,
    hands: Hands,
    /// The hand that writes its new lines, or why it is refused.
    result: Result<Option<HandRef>, String>,
}

/// A copy has neither the worker nor what it writes.
impl Clone for HandwritingState {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl HandwritingState {
    /// What the canvas draws in place of the old writing now.
    pub fn preview(&mut self, snap: &Snapshot) -> Option<Preview> {
        let shown = self.worker.shown();
        let preview = shown.and_then(|run| preview::preview(&run, snap, &mut self.placed));
        if preview.is_none() {
            self.worker.forget_landed();
        }
        preview
    }

    /// How many times the lines were placed on their page (tests).
    pub fn placed(&self) -> usize {
        self.placed.made
    }

    /// Looks whether an agent writes now, and lets the drafts follow their
    /// objects. While somebody else has the
    /// session it stays as it was, and a later frame looks. True when
    /// somebody else closed a project with words that were not written.
    pub fn look_at_agent(&mut self, ctx: &egui::Context, session: &SharedSession) -> bool {
        let Some(mut s) = try_lock(session) else {
            ctx.request_repaint_after(LOOK);
            return false;
        };
        let closed = self.drafts.follow(&s);
        let lost = closed.iter().any(|doc| !self.closed.contains(doc));
        // No open may take the place of a project with such words.
        s.unwritten = (self.drafts.iter())
            .filter(|d| d.has_words())
            .map(|d| d.doc_id)
            .collect();
        let at_work = s.handwriter.at_work();
        drop(s);
        self.agent = match at_work {
            Some((Origin::Agent, pace)) => Some(AgentWriting {
                session: Arc::clone(session),
                pace,
            }),
            _ => None,
        };
        if self.agent.is_some() {
            ctx.request_repaint_after(LOOK);
        }
        lost
    }
}

/// The section and its draft.
impl HandwritingState {
    /// The draft for `of`; an empty one when nothing changed. While it is
    /// written, that is what the worker got.
    pub fn draft_of(&self, snap: &Snapshot, of: Of) -> Draft {
        let is = |d: &&Draft| d.doc_id == snap.doc_id && same(snap, d.of, of);
        let sent = self.sent.iter().find(is);
        let sent = sent.filter(|_| self.writes(snap, of));
        match sent.or_else(|| self.drafts.get(snap.doc_id, of)) {
            Some(d) => Draft { of, ..d.clone() },
            None => Draft::new(snap.doc_id, of),
        }
    }

    /// Whether the worker writes lines for `of` now, or for a linked copy
    /// of it. Not while it only moves lines, which takes a moment.
    pub fn writes(&self, snap: &Snapshot, of: Of) -> bool {
        self.worker.running().is_some_and(|run| {
            let for_it = match (run.object, run.at) {
                (Some(id), _) => {
                    let mut all = std::iter::once(&id).chain(run.others);
                    all.any(|id| same(snap, Of::Object(*id), of))
                }
                (None, at) => matches!(of, Of::New { at: there } if Some(there) == at),
            };
            run.doc_id == snap.doc_id && run.new_lines && for_it
        })
    }

    /// The writing of `of` was stopped and still has to give up its line.
    pub fn stops(&self, snap: &Snapshot, of: Of) -> bool {
        self.worker.stopping()
            && (self.sent.iter()).any(|d| d.doc_id == snap.doc_id && same(snap, d.of, of))
    }

    /// The objects of this document that are written now, on the person's
    /// order.
    pub fn written_now(&self, doc_id: u64) -> Vec<u64> {
        match self.worker.running() {
            Some(run) if run.doc_id == doc_id && run.new_lines => {
                run.object.iter().chain(run.others).copied().collect()
            }
            _ => Vec::new(),
        }
    }

    /// The section shows its fields for `of` in this frame: it is where a
    /// failure of its writing is told.
    pub fn shows_fields(&mut self, snap: &Snapshot, of: Of) {
        let mut sent = self.sent.iter();
        let sent = sent.find(|d| d.doc_id == snap.doc_id && same(snap, d.of, of));
        let of = sent.map_or(of, |d| d.of);
        self.shows.push((snap.doc_id, of));
    }

    /// The person closed this project: the end of its writing and of its
    /// drafts is no news.
    pub fn person_closed(&mut self, doc_id: u64) {
        self.closed.push(doc_id);
    }

    /// The section showed what is written now in the last frame.
    fn section_has_it(&self) -> bool {
        let mut sent = self.sent.iter().map(|d| (d.doc_id, d.of));
        sent.any(|sent| self.showed.contains(&sent))
    }

    /// What the person has written now, when the section does not show it.
    /// Not while it only moves lines.
    pub fn elsewhere(&self) -> Option<Running<'_>> {
        let run = self.worker.running().filter(|run| run.new_lines)?;
        (!self.section_has_it()).then_some(run)
    }

    /// How long the writing runs, in seconds.
    pub fn runs_for(&self, ctx: &egui::Context) -> f64 {
        ctx.input(|i| i.time) - self.began
    }

    /// Which hand writes the new lines of `ask`, for `o` or a new one: `None`
    /// when it has none. Else why it cannot be written.
    pub fn check(
        &mut self,
        snap: &Snapshot,
        o: Option<&ObjView>,
        ask: &Ask,
    ) -> Result<Option<HandRef>, String> {
        let now = |c: &Checked| {
            c.doc_id == snap.doc_id && c.doc_rev == snap.doc_rev && c.hands == snap.hands
        };
        self.checked.retain(now);
        if let Some(c) = self.checked.iter().find(|c| c.ask == *ask) {
            return c.result.clone();
        }
        let original = o.map(|o| o.projection.and_then(|id| snap.object(id)).unwrap_or(o));
        let old = original.map(object_of);
        let job = plan(
            snap.doc_id,
            old.as_ref(),
            snap.handwriting_defaults,
            &snap.hands,
            ask.clone(),
        );
        let result = match job {
            Ok(job) => Ok(job.hand().cloned()),
            Err(e) => Err(reason(&e)),
        };
        // One for each button and object.
        (self.checked).retain(|c| c.ask.again != ask.again || c.ask.target != ask.target);
        self.checked.push(Checked {
            doc_id: snap.doc_id,
            doc_rev: snap.doc_rev,
            ask: ask.clone(),
            hands: snap.hands.clone(),
            result: result.clone(),
        });
        result
    }

    /// Compares the shown draft with its object: what the object has by now
    /// is no change any more. Layout calls it once per frame, before the
    /// section.
    pub fn follow(&mut self, snap: &Snapshot) {
        let shows = snap.selection.is_empty().then_some(snap.doc_id);
        self.forget_unused(shows);
        let picked = picked(snap);
        let now = picked.map(|o| Of::Object(o.id));
        if let (Some(o), Some(of)) = (picked, now) {
            self.drafts
                .change(snap.doc_id, of, |d| d.settle(o, &snap.hands));
        }
        for o in several(snap) {
            let of = Of::Object(o.id);
            (self.drafts).change(snap.doc_id, of, |d| d.settle(o, &snap.hands));
        }
        if self.to_words.is_some_and(|of| match of {
            Of::New { .. } => !snap.selection.is_empty(),
            Of::Object(_) => now != Some(of),
        }) {
            self.to_words = None;
        }
    }

    /// Starts to write `asks`, which the section asked for. Several change
    /// only the hand: what else was typed for them waits.
    pub(super) fn write(
        &mut self,
        ctx: &egui::Context,
        session: &SharedSession,
        doc_id: u64,
        asks: Vec<Ask>,
    ) {
        // Only what is asked for: several get another hand, and what else
        // was typed for one of them waits.
        let sent = |ask: &Ask| {
            let of = match ask.target {
                Target::New { at } => Of::New { at },
                Target::Change(id) => Of::Object(id.0),
            };
            let d = self.drafts.get(doc_id, of).cloned();
            let d = d.unwrap_or_else(|| Draft::new(doc_id, of));
            Draft {
                doc_id,
                of,
                words: d.words.filter(|_| ask.lines.is_some()),
                size_mm: d.size_mm.filter(|_| ask.size_mm.is_some()),
                line_spacing: ask.line_spacing,
                align: ask.align,
                neatness: ask.neatness,
                hand: ask.hand.clone(),
                failed: None,
            }
        };
        let sent: Vec<Draft> = asks.iter().map(sent).collect();
        // A new one stays with this hand from here on, also after a stop or
        // when somebody just removed it: the reason is about this one.
        for d in sent.iter().filter(|d| matches!(d.of, Of::New { .. })) {
            let hand = d.hand.clone();
            self.drafts.change(doc_id, d.of, |d| d.hand = hand);
        }
        match (self.worker).start_all(ctx, Arc::clone(session), doc_id, asks) {
            Ok(()) => {
                for d in &sent {
                    self.drafts.change(doc_id, d.of, |d| d.failed = None);
                }
                self.sent = sent;
                self.began = ctx.input(|i| i.time);
            }
            Err(e) => {
                let why = reason(&e);
                for d in sent {
                    self.drafts.fail(doc_id, d.of, why.clone());
                }
            }
        }
    }

    /// A new frame: the last writing's end, when there is one.
    pub(super) fn poll(&mut self) -> Option<String> {
        self.showed = std::mem::take(&mut self.shows);
        let ended = self.worker.poll();
        let why = ended.as_ref().and_then(|e| self.finished(e));
        if ended.is_some() {
            self.ended = ended;
        }
        why
    }

    /// What the end of a writing means for the draft. Gives a reason that
    /// nobody would see in the section.
    fn finished(&mut self, ended: &Ended) -> Option<String> {
        use flatcraft_engine::handwriting::{CLOSED, was_stopped};
        let shown = self.section_has_it();
        let sent = std::mem::take(&mut self.sent);
        match &ended.result {
            Ok(_) => {
                for sent in sent {
                    // What was typed while it was stored stays.
                    let (doc_id, of) = (sent.doc_id, sent.of);
                    self.drafts.change(doc_id, of, |d| d.written(&sent));
                    let left = self.drafts.get(doc_id, of);
                    if matches!(of, Of::New { .. }) && left.is_some_and(|d| !d.has_changes()) {
                        self.drafts.discard(doc_id, of);
                    }
                }
                None
            }
            Err(e) => {
                let why = reason(e);
                // What the person did is no news.
                let closed = why == CLOSED && self.closed.contains(&ended.doc_id);
                let known = was_stopped(&why) || closed;
                let mut seen = false;
                for draft in sent {
                    seen = shown;
                    self.drafts.fail(draft.doc_id, draft.of, why.clone());
                }
                (!known && !seen).then_some(why)
            }
        }
    }
}

/// Why `hand` cannot write a line: its model cannot be used.
pub fn cannot_write(snap: &Snapshot, hand: &HandRef) -> Option<&'static str> {
    no_model(&snap.hands.find(&hand.id)?.ready)
}

/// Why no line can be written: there is no model.
pub fn no_model(ready: &Ready) -> Option<&'static str> {
    match ready {
        Ready::Yes { .. } | Ready::NotLoaded => None,
        Ready::Missing => Some(MISSING),
        Ready::Broken(_) => Some(BROKEN),
        Ready::OwnBroken(_) => Some(OWN_BROKEN),
    }
}

/// The handwriting on top whose box holds `mm`, also between its letters.
pub fn under(snap: &Snapshot, mm: kurbo::Point) -> Option<u64> {
    let written = snap
        .objects
        .iter()
        .rev()
        .filter(|o| o.shown() && o.handwriting.is_some());
    let mut hit = written.filter(|o| {
        let at = o.transform.affine(o.local_bounds).inverse() * mm;
        o.local_bounds.contains(at)
    });
    hit.next().map(|o| o.id)
}

/// Shows the section of the handwriting `id`, which is or gets selected,
/// with the cursor behind its words.
pub fn open_words(st: &mut PrepareState, id: u64) {
    st.panel = None;
    st.panels.set_collapsed(SidePanel::Settings, false);
    st.inspector = InspectorView::Selection;
    st.handwriting.to_words = Some(Of::Object(id));
}

/// Why something was refused, as the section says it.
pub(super) fn reason(e: &CommandError) -> String {
    match e {
        CommandError::InvalidParams(why) => why.clone(),
        e => super::person_text(e),
    }
}

/// Whether `a` and `b` are the same writing: also a linked copy or a
/// projection of it.
pub(super) fn same(snap: &Snapshot, a: Of, b: Of) -> bool {
    match (a, b) {
        (Of::Object(a), Of::Object(b)) if a != b => {
            // Of the original of a projection.
            let source = |id: u64| snap.object(id).and_then(|o| o.projection).unwrap_or(id);
            let (a, b) = (source(a), source(b));
            let group = |id: u64| snap.object(id).and_then(|o| o.link_group);
            a == b || (group(a).is_some() && group(a) == group(b))
        }
        (a, b) => a == b,
    }
}

/// An agent that writes by hand, as the window shows and stops it.
#[derive(Clone)]
pub struct AgentWriting {
    session: SharedSession,
    pace: Arc<Pace>,
}

impl std::fmt::Debug for AgentWriting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("AgentWriting").field(&self.pace).finish()
    }
}

impl AgentWriting {
    /// The number of the line at work, from 1; 0 before the first.
    pub fn line(&self) -> usize {
        self.pace.line()
    }

    /// How much of the new lines is written, from 0 to 1.
    pub fn progress(&self) -> f64 {
        self.pace.progress()
    }

    /// It was stopped and only has to give up its line.
    pub fn stopping(&self) -> bool {
        self.pace.is_stopped()
    }

    /// Stops this writing, never a later one. The agent gets the refusal
    /// of a stopped writing, unless it was stored a moment before.
    pub fn stop(&self) {
        stop(&self.session, &self.pace);
    }
}

/// The session lock when it is free right now.
fn try_lock(session: &Mutex<Session>) -> Option<MutexGuard<'_, Session>> {
    match session.try_lock() {
        Ok(s) => Some(s),
        Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

/// Stops the writing of `pace`, with the session lock when it is free: then
/// it is either stored already or never will be. Does not wait for the
/// lock, which a storing writer may hold for seconds.
fn stop(session: &Mutex<Session>, pace: &Pace) {
    let _lock = try_lock(session);
    pace.stop();
}
