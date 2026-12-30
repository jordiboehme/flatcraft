//! The cut list in Jobs: a group above Now with a row for each design on it
//! ([`rows`]), and the tick box and the number of the rows of Recent
//! ([`Cell`]).
//!
//! The engine holds the list ([`flatcraft_engine::cut_list`]); this keeps
//! what the window needs of it ([`CutListUi`]): a copy of the entries, the
//! ticks and numbers, and what each row can be cut together with. The first
//! ticked row sets that, and every row with something different says what
//! (`fits::facts`, `fits::differs`). A tick never picks a job, so Start,
//! Pause and the keys go on following the picked one.
//!
//! Every write is done on a thread, one after the other ([`writes`]): the
//! numbers once no button of the mouse is down, a new name, a removal and
//! its Undo. What each row fits with is worked out on a thread too
//! ([`fitting`]). When FlatCraft closes, what is typed and not written yet
//! is written first ([`FlatCraftApp::close_cut_list`]).

mod fitting;
mod writes;

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;
use std::sync::Arc;

use egui::{Id, Rect, RichText, Ui, pos2, vec2};
use flatcraft_core::document::Mirror;
use flatcraft_engine::cut_list::fits::{self, Facts};
use flatcraft_engine::cut_list::take::{self, Taken};
use flatcraft_engine::cut_list::ticks::{Row, Ticks};
use flatcraft_engine::cut_list::{CutList, Entry, EntryId, MAX_COUNT, Removed, out, store};
use flatcraft_engine::jobs::state::JobState;
use flatcraft_engine::jobs::stored::NoDesign;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;

pub use fitting::Checker;
use fitting::{BackAgain, Fitting, Following};
use writes::{Done, Work, Writes};
pub use writes::{Job, Writer};

use super::panel::{MAX_SWATCHES, child, heading_with, swatch, text};
use super::tree::{Group, JobRow, LOOKING, RowKey, Swatch};
use super::{FlatCraftApp, JobsState, picture};
use crate::ui::groups::{card, keep_clicks};
use crate::ui::icons::Icon;
use crate::ui::job_picture::RowPictures;
use crate::ui::put_on_list;
use crate::ui::settings::set_name;
use crate::ui::theme::Tokens;
use crate::ui::toasts::{Toast, ToastAction};
use crate::ui::{IconLook, Workspace, calc, journal, lock, metrics, number_box, small_icon_button};

// ---------------------------------------------------------------- texts

pub const TITLE: &str = "CUT LIST";
pub const CARD: &str = "Designs you collected from your projects, to cut several of them together. Being on this list starts nothing and sends nothing. The list is still here when you open FlatCraft again.";
/// Right of the title.
pub const NOTE: &str = "Only on your list. Nothing is sent yet.";
pub const EMPTY: &str =
    "Nothing here yet. Right-click a design in Layout and choose \"Put on the cut list\".";
pub const TICK_CARD: &str = "Ticked designs are cut together. The first one you tick sets the machine, the material and the settings, and only what has the same ones fits with it. A tick alone sends nothing.";
/// What to do about a design that does not fit with the first ticked one.
pub const UNFIT_CARD: &str =
    "The first ticked design sets what fits together. Untick it to go on with this one.";
pub const UNFIT_ENTRY_CARD: &str = "The first ticked design sets what fits together. Untick it to go on with this one. Or change the settings in the project of this design and put it on the cut list again.";
/// The end of the card of a design's row.
pub const ROW_CARD: &str = "Double-click the name to change it.";
pub const REMOVE: &str = "Remove";
pub const REMOVE_CARD: &str = "Takes this design off the cut list. Your project stays as it is. The note that comes has an Undo.";
pub const RENAME: &str = "Rename";
pub const RENAME_CARD: &str = "Changes the name on the cut list only. Enter takes the new name, Escape keeps the old one. Your project keeps its name.";
/// The accessible name of the field for a new name.
pub const NAME_FIELD: &str = "Name on the cut list";
/// The card of Undo on the note of a removal.
pub const UNDO_CARD: &str =
    "Puts the design back on the cut list, at its old place and with its number.";

pub fn tick_name(name: &str) -> String {
    format!("Tick {name}")
}

pub fn count_name(name: &str) -> String {
    format!("Number of {name}")
}

pub fn remove_name(name: &str) -> String {
    format!("Remove {name} from the cut list")
}

pub fn left_text(left: u32, count: u32) -> String {
    format!("{left} of {count} left")
}

pub fn removed_note(name: &str) -> String {
    format!("{name} is off the cut list.")
}

fn not_saved(e: &io::Error) -> String {
    format!(
        "The numbers of your cut list are not saved: {e}. They stay here, and FlatCraft tries again when you change one or quit."
    )
}

fn stuck_note(e: &io::Error) -> String {
    format!(
        "Your cut list can't be saved right now: {e}. FlatCraft keeps your changes and tries again."
    )
}

fn not_read_note(files: &[String]) -> String {
    let (what, their) = match files.len() {
        1 => ("One design", "Its file stays where it is"),
        _ => ("Some designs", "Their files stay where they are"),
    };
    format!(
        "{what} of your cut list can't be read. {their}: {}.",
        files.join(", ")
    )
}

/// The row of a design the person removed while no thread can do that.
pub const LEAVING: &str = "You removed this design. It goes as soon as FlatCraft can write the cut list again, and it is not cut any more.";

/// Why a design cannot be ticked while FlatCraft finds out whether another
/// FlatCraft that had it in a job is still there.
pub const COUNTING: &str =
    "FlatCraft looks how many pieces of this are still to cut. That is done in a moment.";

/// The note about designs a FlatCraft had in a job when it was closed or
/// crashed.
fn closed_note(names: &[String]) -> Option<String> {
    let (first, more) = names.split_first()?;
    let what = match more.len() {
        0 => first.clone(),
        n => format!("{first} + {n} more"),
    };
    Some(format!("{what}: {}", out::CLOSED))
}

/// The line in the card of a ticked design that an agent has in the job
/// `name` already.
pub fn also_in(name: &str) -> String {
    format!("Also in a job that waits: {name}.")
}

/// Narrower than this the rows have no picture, so the name keeps room.
const PICTURE_FROM: f32 = 240.0;

// ---------------------------------------------------------------- state

/// What the person asked for in the rows of a frame, done after drawing.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CutAsk {
    Tick(Row, bool),
    Count(Row, u32),
    StartRename(EntryId),
    Remove(EntryId),
}

/// A new name that is being typed.
#[derive(Debug, Clone)]
struct Rename {
    id: EntryId,
    text: String,
    /// The field was not drawn yet: it takes the keys then.
    fresh: bool,
    /// The pass it was drawn in last.
    pass: u64,
}

/// The pictures of the rows. They lie inside the files of the entries.
pub(crate) struct EntryPictures(RowPictures);

impl Default for EntryPictures {
    fn default() -> Self {
        let mut pictures = RowPictures::default();
        pictures.reader = Arc::new(store::read_picture_at);
        Self(pictures)
    }
}

impl std::ops::Deref for EntryPictures {
    type Target = RowPictures;
    fn deref(&self) -> &RowPictures {
        &self.0
    }
}

impl std::ops::DerefMut for EntryPictures {
    fn deref_mut(&mut self) -> &mut RowPictures {
        &mut self.0
    }
}

/// The cut list as the window has it.
#[derive(Default)]
pub struct CutListUi {
    /// After a change here that is not the person's own typing or ticking
    /// (a job was sent or ended) call [`CutListUi::numbers_changed`].
    pub ticks: Ticks,
    /// What gives the writes their threads.
    pub writer: Writer,
    /// The entries as the engine has them, newest first.
    entries: Arc<Vec<Entry>>,
    revision: Option<u64>,
    /// Those that another run of FlatCraft has pieces out of, or had when it
    /// ended.
    marked: HashSet<EntryId>,
    /// Those whose run was found to be gone, until a try to give their
    /// pieces back is over.
    gone: HashSet<EntryId>,
    back_again: BackAgain,
    /// The rows of Recent by the ids of their log entries.
    recent: Vec<String>,
    /// What gives the checks their threads.
    pub checker: Checker,
    fitting: Fitting,
    following: Following,
    /// The entries may have other numbers than the rows here.
    unlike: bool,
    /// The number box that is typed into.
    typing: Option<(Row, Id)>,
    rename: Option<Rename>,
    /// New names on their way to the disk.
    names: HashMap<EntryId, String>,
    /// Answers how to mirror on their way to the disk.
    mirrors: HashMap<EntryId, Mirror>,
    /// Rows on their way off the list.
    leaving: HashSet<EntryId>,
    /// What Undo can bring back.
    removed: Vec<Arc<Removed>>,
    writes: Writes,
    /// Numbers changed since the last write of them.
    due: bool,
    /// A failed write of numbers was told, and none worked since.
    told: bool,
    told_not_read: bool,
    /// The next frame of the panel scrolls up to the list.
    pub(crate) reveal: bool,
    pub(crate) pictures: EntryPictures,
    /// For the field that is typed into when FlatCraft closes.
    ctx: Option<egui::Context>,
}

impl CutListUi {
    /// How often it was worked out what fits together.
    pub fn fit_runs(&self) -> u64 {
        self.fitting.runs
    }

    /// How many rows have their picture.
    pub fn pictures(&self) -> usize {
        self.pictures.count()
    }

    /// Newest first.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The name of `e`, also a new one that is not written yet.
    pub fn name_of<'a>(&'a self, e: &'a Entry) -> &'a str {
        self.names.get(&e.id).unwrap_or(&e.name)
    }

    /// Numbers or "left" changed: they are written soon.
    pub fn numbers_changed(&mut self) {
        self.due = true;
    }

    /// The design that sets what fits together: the first ticked row that
    /// can be cut at all.
    pub fn leader(&self) -> Option<(&Row, &Facts)> {
        let ticked = self.ticks.ticked().iter();
        let mut known =
            ticked.filter_map(|row| Some((row, self.fitting.facts(row)?.as_ref().ok()?)));
        known.next()
    }

    /// Why `row` cannot be cut with the ticked ones: something it needs is
    /// gone, or it differs from [`CutListUi::leader`]. `None` also while
    /// that is still being worked out.
    pub fn why_not(&self, row: &Row) -> Option<Unfit> {
        if matches!(row, Row::Entry(id) if self.leaving.contains(id)) {
            return Some(Unfit::Gone(LEAVING.into()));
        }
        match self.fitting.facts(row)? {
            Err(why) => Some(Unfit::Gone(why.clone())),
            Ok(facts) => {
                let (first, set) = self.leader()?;
                if first == row {
                    return None;
                }
                fits::differs(set, facts).map(Unfit::Differs)
            }
        }
    }

    /// A thread is at work for the list or its rows, or will be in a
    /// moment. Not while the writes wait for a thread that works.
    pub fn busy(&self) -> bool {
        self.fitting.busy()
            || self.following.busy()
            || self.pictures.busy()
            || (!self.writes.stuck() && (self.due || !self.writes.idle()))
    }

    /// Puts `taken`, the design `name`, on the list: worked out and written
    /// on the thread of the writes, after those in line.
    pub(crate) fn put(&mut self, taken: Taken, name: String) {
        self.writes.push(Work::Put(Arc::new(taken), name));
    }

    /// Does what the rows asked for.
    pub(super) fn apply(&mut self, asks: Vec<CutAsk>) {
        for ask in asks {
            match ask {
                CutAsk::Tick(row, on) => {
                    self.ticks.tick(row, on);
                    // It can change what comes back from a job.
                    self.due = true;
                }
                CutAsk::Count(row, count) => {
                    self.ticks.set_count(row, count);
                    self.due = true;
                }
                CutAsk::StartRename(id) => {
                    self.end_rename(true);
                    if let Some(e) = self.entries.iter().find(|e| e.id == id) {
                        let text = self.name_of(e).to_string();
                        self.rename = Some(Rename {
                            id,
                            text,
                            fresh: true,
                            pass: u64::MAX,
                        });
                    }
                }
                CutAsk::Remove(id) => {
                    if self.rename.as_ref().is_some_and(|r| r.id == id) {
                        self.rename = None;
                    }
                    let entry = self.entries.iter().find(|e| e.id == id);
                    let name = entry.map_or(id.0.as_str(), |e| self.name_of(e)).to_string();
                    if self.leaving.insert(id.clone()) {
                        // Undo brings back what the file has: the last
                        // number goes into it first.
                        self.take_typed(Some(&id));
                        self.queue_numbers();
                        self.writes.push(Work::TakeOff(id, name));
                        // It is not cut any more, from this click on.
                        self.show_rows();
                    }
                }
            }
        }
    }

    /// Tells the ticks which rows there are. One on its way off the list is
    /// not there: it is not cut and sets nothing. When the removal fails it
    /// has its tick and its number again.
    fn show_rows(&mut self) {
        let stay = |e: &&Entry| !self.leaving.contains(&e.id);
        let stay: Vec<Entry> = self.entries.iter().filter(stay).cloned().collect();
        self.ticks.rows(&stay, &self.recent);
        // One that came back may have a number that is not saved.
        self.due = true;
    }

    /// Takes over the numbers that somebody else gave the entries, once no
    /// number of the row is on its way to the disk: that one lands last.
    fn follow_numbers(&mut self) {
        if !std::mem::take(&mut self.unlike) {
            return;
        }
        for e in self.entries.iter() {
            match self.writes.saves(&e.id) {
                true => self.unlike = true,
                false => self.ticks.follow(e),
            }
        }
    }

    /// Ends the typing of a name; `take` it, or keep the old one.
    fn end_rename(&mut self, take: bool) {
        let Some(r) = self.rename.take().filter(|_| take) else {
            return;
        };
        let name = r.text.trim();
        let old = self.entries.iter().find(|e| e.id == r.id);
        if name.is_empty() || old.is_none_or(|e| self.name_of(e) == name) {
            return;
        }
        self.names.insert(r.id.clone(), name.to_string());
        self.writes.push(Work::Rename(r.id, name.to_string()));
    }

    /// Takes the number that is being typed, for the row `of` or for any.
    fn take_typed(&mut self, of: Option<&EntryId>) {
        let here = |row: &Row| of.is_none_or(|of| matches!(row, Row::Entry(id) if id == of));
        let Some((row, id)) = self.typing.take_if(|(row, _)| here(row)) else {
            return;
        };
        let Some(ctx) = &self.ctx else {
            return;
        };
        if let Some(n) = number_box::finish(ctx, id, 1..=MAX_COUNT) {
            self.ticks.set_count(row, n);
            self.due = true;
        }
    }

    /// Takes what is typed in a field that is not drawn any more, or in any
    /// field when FlatCraft closes (`all`).
    fn leave_fields(&mut self, ctx: &egui::Context, all: bool) {
        let gone = |(_, id): &(Row, Id)| !number_box::drawn(ctx, *id);
        if all || self.typing.as_ref().is_some_and(gone) {
            self.take_typed(None);
        }
        let now = ctx.cumulative_pass_nr();
        let left = |r: &Rename| r.pass != u64::MAX && r.pass + 1 < now;
        if self.rename.as_ref().is_some_and(|r| all || left(r)) {
            self.end_rename(true);
        }
    }

    /// The numbers that changed go in line.
    fn queue_numbers(&mut self) {
        self.due = false;
        let unsaved = self.ticks.take_unsaved();
        if !unsaved.is_empty() {
            self.writes.push(Work::Save(unsaved));
        }
    }

    /// Starts the next write, if none runs; the note when that is not
    /// possible.
    fn work(&mut self, session: &SharedSession, ctx: &egui::Context) -> Option<Toast> {
        // A button of the mouse that is held may still count.
        if self.due && self.writes.idle() && !ctx.input(|i| i.pointer.any_down()) {
            self.queue_numbers();
        }
        let e = self.writes.next(&self.writer, session, ctx)?;
        Some(Toast::error(stuck_note(&e)))
    }

    /// Takes what a write came to; the note about it.
    fn take_done(&mut self) -> Option<Toast> {
        let done = match self.writes.take(&self.writer)? {
            Ok(done) => done,
            Err(e) => return Some(Toast::error(stuck_note(&e))),
        };
        match done {
            Done::Saved(failed) => {
                self.ticks.put_back(&failed);
                let first = failed.first();
                let news = first.filter(|_| !self.told).map(|(_, e)| not_saved(e));
                self.told = first.is_some();
                news.map(Toast::error)
            }
            Done::Renamed(id, name, done) => {
                // A newer name may be on its way.
                let newer = |w: &Work| matches!(w, Work::Rename(i, _) if *i == id);
                if !self.writes.any(newer) {
                    self.names.remove(&id);
                }
                let e = done.err()?;
                let text = format!("The new name \"{name}\" is not saved: {e}");
                Some(Toast::error(text))
            }
            Done::Mirrored(failed, written) => {
                for id in written {
                    let of = |rows: &[(EntryId, String)]| rows.iter().any(|(i, _)| *i == id);
                    if !(self.writes).any(|w| matches!(w, Work::Mirror(rows, _) if of(rows))) {
                        self.mirrors.remove(&id);
                    }
                }
                // Those answers count until FlatCraft closes.
                let (_, name, e) = failed.first()?;
                let what = match failed.len() {
                    1 => name.clone(),
                    n => format!("{n} designs"),
                };
                Some(Toast::error(format!(
                    "How to mirror {what} is not saved, so FlatCraft asks again next time: {e}"
                )))
            }
            Done::TakenOff(id, name, done) => {
                self.leaving.remove(&id);
                match done {
                    Ok(Some(removed)) => {
                        let note = Toast::info(removed_note(&removed.entry().name));
                        self.removed.push(removed);
                        Some(note.with_action(ToastAction::UndoRemove { id }))
                    }
                    Ok(None) => Some(Toast::info(removed_note(&name))),
                    Err(e) => {
                        self.show_rows();
                        Some(Toast::error(format!(
                            "{name} is still on the cut list. Its file can't be deleted: {e}"
                        )))
                    }
                }
            }
            Done::PutBack(_, Ok(())) => None,
            Done::PutBack(removed, Err(e)) => {
                let entry = removed.entry();
                let text = format!("{} is not back on the cut list: {e}", entry.name);
                let undo = ToastAction::UndoRemove {
                    id: entry.id.clone(),
                };
                self.removed.push(removed);
                Some(Toast::error(text).with_action(undo))
            }
            Done::Put(name, Ok(on)) => {
                let mut text = put_on_list::note_text(&name, on.waiting);
                if !on.has_machine {
                    text = format!("{text} {}", put_on_list::NO_MACHINE_YET);
                }
                Some(Toast::info(text).with_action(ToastAction::OpenJobs))
            }
            Done::GivenBack(back) => {
                self.gone.clear();
                match back.failed {
                    None => self.back_again.worked(),
                    Some((name, e)) => {
                        if self.back_again.failed(&self.checker) {
                            eprintln!(
                                "warning: the pieces of {name} on the cut list are not back: {e}. FlatCraft tries it again from time to time."
                            );
                        }
                    }
                }
                // Until it is closed: the vinyl can lie there for days.
                closed_note(&back.names).map(|text| Toast::warning(text).sticky())
            }
            Done::Put(name, Err(e)) => Some(Toast::error(put_on_list::failed_text(&name, &e))),
        }
    }

    /// The person said how to mirror the designs `ids`: it counts at once
    /// and is written soon.
    pub(super) fn answer_mirror(&mut self, ids: Vec<EntryId>, mirror: Mirror) {
        let mut rows = Vec::new();
        for id in ids {
            let entry = self.entries.iter().find(|e| e.id == id);
            let name = entry.map_or(id.0.as_str(), |e| self.name_of(e)).to_string();
            self.mirrors.insert(id.clone(), mirror);
            rows.push((id, name));
        }
        if !rows.is_empty() {
            self.writes.push(Work::Mirror(rows, mirror));
        }
        self.put_answers();
    }

    /// Puts the answers that are not written yet into the entries.
    fn put_answers(&mut self) {
        if self.mirrors.is_empty() {
            return;
        }
        for e in Arc::make_mut(&mut self.entries) {
            if let Some(mirror) = self.mirrors.get(&e.id) {
                e.answer_mirror(*mirror);
            }
        }
    }

    /// Lets the pieces come back that a FlatCraft had out which is gone. Not
    /// right after that failed, and not while they are on their way: what is
    /// still out then is found by the next look ([`Following`]).
    fn give_back(&mut self) {
        if !self.back_again.waits() && !self.writes.gives_back() {
            self.writes.push(Work::GiveBack);
        }
    }

    /// Learns the entries `list` has now and the ids of the rows of Recent.
    fn learn(&mut self, fresh: Option<Fresh>, rows: &[JobRow]) {
        let recent = || {
            rows.iter().filter_map(|r| match &r.key {
                RowKey::Entry(id) if r.group == Group::Recent => Some(id),
                _ => None,
            })
        };
        if fresh.is_none() && recent().eq(&self.recent) {
            return;
        }
        let mut counts_set = Vec::new();
        if let Some(fresh) = fresh {
            let entries = fresh.entries;
            counts_set = fresh.counts_set;
            self.revision = Some(fresh.revision);
            let ids: HashSet<&str> = entries.iter().map(|e| e.id.0.as_str()).collect();
            self.pictures.retain(|id| ids.contains(id.as_str()));
            self.entries = Arc::new(entries);
            self.put_answers();
            self.unlike = true;
            self.marked = fresh.marked;
            if !self.marked.is_empty() {
                self.give_back();
            }
        }
        self.recent = recent().cloned().collect();
        self.show_rows();
        // The last word counts: an older number may still be on its way to
        // the disk, so this one is saved after it.
        for (id, count) in counts_set {
            self.ticks.set_count(Row::Entry(id), count);
        }
    }
}

/// What the engine's list has when it changed.
struct Fresh {
    revision: u64,
    entries: Vec<Entry>,
    /// Numbers an agent gave ([`flatcraft_engine::cut_list::set`]).
    counts_set: Vec<(EntryId, u32)>,
    /// Another run of FlatCraft had pieces of these out, and may be gone.
    marked: HashSet<EntryId>,
}

impl Fresh {
    /// `None` when `list` is still the one of the revision `known`.
    fn of(list: &mut CutList, known: Option<u64>) -> Option<Self> {
        (known != Some(list.revision())).then(|| Self {
            revision: list.revision(),
            entries: list.entries().to_vec(),
            counts_set: list.take_counts_set(),
            marked: list.marked_by_others().cloned().collect(),
        })
    }
}

/// Why a row cannot be cut with the ticked ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unfit {
    /// Something the design needs is gone; this says what to do too.
    Gone(String),
    /// It differs from the first ticked design.
    Differs(String),
}

impl Unfit {
    pub fn text(&self) -> &str {
        match self {
            Self::Gone(text) | Self::Differs(text) => text,
        }
    }
}

// ---------------------------------------------------------------- drawing

/// The cut log entry of the job `row` when its design is kept, or why there
/// is none to take.
fn kept_by<'a>(st: &JobsState, row: &'a JobRow) -> Result<&'a str, &'static str> {
    let RowKey::Entry(id) = &row.key else {
        return Err(NoDesign::NotForThisKind.text());
    };
    match st.kept.designs.get(id) {
        None => Err(LOOKING),
        Some(Err(why)) => Err(why.text()),
        Some(Ok(_)) => Ok(id),
    }
}

/// "Put on the cut list" of the job `row` under Recent: its cut log entry,
/// or why the item is dimmed; `None` for a row of another group.
pub(super) fn to_put(st: &JobsState, row: &JobRow) -> Option<Result<String, &'static str>> {
    (row.group == Group::Recent).then(|| {
        let id = kept_by(st, row)?;
        if st.cut.entries.len() >= take::FULL_AT {
            return Err(take::FULL);
        }
        Ok(id.to_string())
    })
}

/// The tick box and the number of a row.
pub(super) struct Cell {
    /// `None` for a job that no list can take.
    row: Option<Row>,
    on: bool,
    count: u32,
    left: Option<u32>,
    /// Why both are dimmed, and what to do about it.
    why: Option<String>,
    how: &'static str,
    /// What the row says instead of its second line.
    pub says: Option<String>,
}

impl Cell {
    fn of(cut: &CutListUi, row: Row, how: &'static str) -> Self {
        let mut unfit = cut.why_not(&row);
        // Its number may be another one in a moment.
        let gone = |id| cut.marked.contains(id) && cut.gone.contains(id);
        if matches!(&row, Row::Entry(id) if gone(id)) && cut.writes.gives_back() {
            unfit = Some(Unfit::Gone(COUNTING.into()));
        }
        Self {
            on: cut.ticks.ticked().contains(&row),
            count: cut.ticks.count(&row),
            left: cut.ticks.left(&row),
            how: match &unfit {
                Some(Unfit::Differs(_)) => how,
                _ => TICK_CARD,
            },
            why: unfit.as_ref().map(|u| u.text().to_string()),
            says: match unfit {
                Some(Unfit::Differs(what)) => Some(what),
                _ => None,
            },
            row: Some(row),
        }
    }

    /// The cell of a job row under Recent.
    pub fn of_job(st: &JobsState, row: &JobRow) -> Option<Self> {
        if row.group != Group::Recent {
            return None;
        }
        let none = |row: Option<Row>, why: &str| Self {
            on: (row.as_ref()).is_some_and(|r| st.cut.ticks.ticked().contains(r)),
            count: row.as_ref().map_or(1, |r| st.cut.ticks.count(r)),
            left: None,
            why: Some(why.to_string()),
            how: TICK_CARD,
            says: None,
            row,
        };
        let key = match &row.key {
            RowKey::Entry(id) => Some(Row::Recent(id.clone())),
            RowKey::Job(_) => None,
        };
        Some(match (kept_by(st, row), key) {
            (Ok(_), Some(key)) => Self::of(&st.cut, key, UNFIT_CARD),
            (Ok(_), None) => none(None, NoDesign::NotForThisKind.text()),
            (Err(why), key) => none(key, why),
        })
    }

    /// "2 of 8 left", in front of a second line.
    pub fn left_text(&self) -> Option<String> {
        self.left.map(|left| left_text(left, self.count))
    }

    /// The tick box of the row `name`. One that is ticked can always be
    /// unticked.
    pub fn tick(&self, ui: &mut Ui, name: &str, asks: &mut Vec<CutAsk>) -> egui::Response {
        let mut on = self.on;
        let free = self.on || self.why.is_none();
        let r = ui.add_enabled(free, egui::Checkbox::without_text(&mut on));
        let name = tick_name(name);
        set_name(ui, &r, &name);
        card(&r, &name, self.how, self.why.as_deref(), false);
        if !free {
            keep_clicks(ui, r.rect, r.id);
        }
        if let Some(row) = self.row.clone().filter(|_| r.changed()) {
            asks.push(CutAsk::Tick(row, on));
        }
        r
    }

    /// The number of the row `name`.
    pub fn number(&self, ui: &mut Ui, name: &str, asks: &mut Vec<CutAsk>) {
        let row = self.row.clone();
        let id = match &row {
            Some(row) => Id::unique(("flatcraft-cut-count", row)),
            None => ui.scope_id().with("flatcraft-cut-count"),
        };
        let mut count = self.count;
        let why = self.why.as_deref();
        let set = number_box::show(ui, id, &count_name(name), &mut count, 1..=MAX_COUNT, why);
        if let Some(row) = row {
            if set {
                asks.push(CutAsk::Count(row.clone(), count));
            }
            if number_box::typing(ui.ctx(), id) {
                ui.data_mut(|d| d.insert_temp(typing_id(), Some((row, id))));
            }
        }
    }
}

/// Where the rows note the number box that is typed into.
fn typing_id() -> Id {
    Id::unique("flatcraft-cut-typing")
}

/// The group: its heading, then a row for each design, or how to fill it.
pub(super) fn rows(
    ui: &mut Ui,
    t: &Tokens,
    st: &mut JobsState,
    config_dir: &Path,
    tz: &jiff::tz::TimeZone,
    asks: &mut Vec<CutAsk>,
) {
    let entries = Arc::clone(&st.cut.entries);
    let note = (!entries.is_empty()).then_some(NOTE);
    heading_with(ui, t, TITLE, CARD, note);
    if entries.is_empty() {
        let line = RichText::new(EMPTY)
            .font(metrics::secondary())
            .color(t.text_dim);
        ui.add(egui::Label::new(line).wrap());
    }
    for e in entries.iter() {
        // It shows again while its removal waits for a thread.
        if st.cut.leaving.contains(&e.id) && !st.cut.writes.stuck() {
            continue;
        }
        let also = waits_with_an_agent(st, e);
        ui.push_id(("flatcraft-cut-row", &e.id.0), |ui| {
            entry_row(ui, t, &mut st.cut, (e, also), config_dir, tz, asks);
        });
    }
    ui.add_space(metrics::SPACE_8);
}

/// The line for the card of the ticked design `e` while a job of an agent that
/// waits has it too: the person would cut it twice.
fn waits_with_an_agent(st: &JobsState, e: &Entry) -> Option<String> {
    let ticked = |row: &Row| matches!(row, Row::Entry(id) if *id == e.id);
    if !st.cut.ticks.ticked().iter().any(ticked) {
        return None;
    }
    let has_it = |row: &&JobRow| {
        let of_agent = row.live.as_ref().is_some_and(|j| {
            j.origin == Origin::Agent && matches!(j.state, JobState::Queued | JobState::Waiting(_))
        });
        let mut designs = row.designs.iter();
        of_agent && designs.any(|d| d.entry.as_deref() == Some(e.id.0.as_str()))
    };
    st.rows.iter().find(has_it).map(|row| also_in(&row.name))
}

/// The materials of `e`, each once.
fn materials(e: &Entry) -> String {
    let mut names: Vec<&str> = Vec::new();
    for step in &e.job.steps {
        let name = step.material_name.trim();
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names.join(", ")
}

fn size(e: &Entry) -> String {
    let (w, h) = e.size_mm;
    format!("{} x {} mm", w.round(), h.round())
}

fn row_card(e: &Entry, tz: &jiff::tz::TimeZone) -> String {
    let line = |what: &str, is: &str| (!is.is_empty()).then(|| format!("{what}: {is}"));
    let lines = [
        line("Machine", &e.machine_name),
        line("Mat", &e.media_name),
        line("Material", &materials(e)),
        line("Size", &size(e)),
        line("On the list since", &journal::sent_text(&e.date, tz)),
        Some(ROW_CARD.to_string()),
    ];
    lines.into_iter().flatten().collect::<Vec<_>>().join("\n")
}

fn entry_row(
    ui: &mut Ui,
    t: &Tokens,
    cut: &mut CutListUi,
    (e, also): (&Entry, Option<String>),
    config_dir: &Path,
    tz: &jiff::tz::TimeZone,
    asks: &mut Vec<CutAsk>,
) {
    let name = cut.name_of(e).to_string();
    let cell = Cell::of(cut, Row::Entry(e.id.clone()), UNFIT_ENTRY_CARD);
    let height = metrics::ROW + metrics::ICON_BUTTON;
    let (rect, r) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, true, &name));
    if r.hovered() || r.has_focus() {
        let fill = ui.visuals().widgets.hovered.weak_bg_fill;
        ui.painter().rect_filled(rect, 0.0, fill);
    }
    let right = rect.right() - metrics::SPACE_8;
    let line = Rect::from_min_max(rect.min, pos2(right, rect.top() + metrics::ROW));
    let below = Rect::from_min_max(pos2(rect.left(), line.bottom()), pos2(right, rect.bottom()));
    let gap = ui.spacing().item_spacing.x;
    let to_left = egui::Layout::right_to_left(egui::Align::Center);
    let to_right = egui::Layout::left_to_right(egui::Align::Center);

    let mut end = child(ui, line, to_left);
    cell.number(&mut end, &name, asks);
    let number = end.min_rect();
    let mut end = child(ui, below, to_left);
    let remove = remove_name(&name);
    let bin = small_icon_button(
        &mut end,
        Icon::Delete,
        IconLook::Flat,
        &remove,
        REMOVE_CARD,
        None,
    );

    let mut start = child(
        ui,
        Rect::from_min_max(line.min, pos2(number.left() - gap, line.bottom())),
        to_right,
    );
    let tick = cell.tick(&mut start, &name, asks);
    let mut x = tick.rect.right() + gap;
    let dimmed = cell.why.is_some();
    if rect.width() >= PICTURE_FROM {
        let at = Rect::from_min_size(
            pos2(x, rect.center().y - super::THUMB / 2.0),
            egui::Vec2::splat(super::THUMB),
        );
        let mut ui = child(ui, at, to_right);
        if dimmed {
            ui.multiply_opacity(ui.visuals().disabled_alpha());
        }
        let file = || store::path(config_dir, &e.id);
        let drawn = cut.pictures.get(&e.id.0, file);
        picture(&mut ui, t, drawn.as_ref(), &name);
        x = at.right() + gap;
    }
    let mut names = child(
        ui,
        Rect::from_min_max(
            pos2(x, line.top()),
            pos2(number.left() - gap, line.bottom()),
        ),
        to_right,
    );
    let mut on_square = false;
    for s in swatches(e).iter().take(MAX_SWATCHES) {
        on_square |= swatch(&mut names, t, s);
    }
    let renaming = cut.rename.as_ref().is_some_and(|r| r.id == e.id);
    if renaming {
        if let Some(take) = rename_field(&mut names, cut) {
            cut.end_rename(take);
        }
    } else {
        let ink = if dimmed { t.text_dim } else { t.text };
        text(&mut names, RichText::new(&name).color(ink).strong());
    }
    let mut sub = child(
        ui,
        Rect::from_min_max(
            pos2(x, below.top()),
            pos2(bin.rect.left() - gap, below.bottom()),
        ),
        to_right,
    );
    let second = match &cell.why {
        Some(why) => why.clone(),
        None => {
            let parts: Vec<String> = cell.left_text().into_iter().chain([size(e)]).collect();
            second_line(&sub, &parts, &materials(e))
        }
    };
    text(
        &mut sub,
        RichText::new(second)
            .font(metrics::small())
            .color(t.text_dim),
    );

    // One card at a time: that of the thing the pointer is on.
    let on_other = [tick.rect, number, bin.rect]
        .into_iter()
        .any(|b| ui.rect_contains_pointer(b));
    if !on_other && !on_square && !renaming {
        let what = match &cell.why {
            Some(_) if cell.says.is_some() => format!("{UNFIT_ENTRY_CARD}\n{}", row_card(e, tz)),
            _ => row_card(e, tz),
        };
        let what = match also {
            Some(also) => format!("{also}\n{what}"),
            None => what,
        };
        let what = crate::ui::groups::kept(&what);
        card(&r, &name, &what, cell.why.as_deref(), true);
    }
    // The keys of the row that has them; its fields have their own.
    let key = |key| r.has_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key));
    if r.double_clicked() || key(egui::Key::F2) {
        asks.push(CutAsk::StartRename(e.id.clone()));
    }
    if bin.clicked() || key(egui::Key::Delete) || key(egui::Key::Backspace) {
        asks.push(CutAsk::Remove(e.id.clone()));
    }
    r.context_menu(|ui| {
        let r = ui.button(RENAME);
        card(&r, RENAME, RENAME_CARD, None, false);
        if r.clicked() {
            asks.push(CutAsk::StartRename(e.id.clone()));
            ui.close();
        }
        let r = ui.button(REMOVE);
        card(&r, REMOVE, REMOVE_CARD, None, false);
        if r.clicked() {
            asks.push(CutAsk::Remove(e.id.clone()));
            ui.close();
        }
    });
}

/// The `parts` that have room, each of them whole, and then `last`, which is
/// cut short: a size without its "mm" would say something else.
pub(super) fn second_line(ui: &Ui, parts: &[String], last: &str) -> String {
    let room = ui.available_width();
    let fits = |text: String| {
        let ink = egui::Color32::PLACEHOLDER;
        let line = ui.painter().layout_no_wrap(text, metrics::small(), ink);
        line.size().x <= room
    };
    let mut shown = String::new();
    for part in parts {
        let next = match shown.is_empty() {
            true => part.clone(),
            false => format!("{shown} · {part}"),
        };
        // The first one always shows.
        if !shown.is_empty() && !fits(next.clone()) {
            return shown;
        }
        shown = next;
    }
    match last.is_empty() || !fits(format!("{shown} · …")) {
        true => shown,
        false => format!("{shown} · {last}"),
    }
}

/// The material colours of `e`, each once.
fn swatches(e: &Entry) -> Vec<Swatch> {
    let mut all: Vec<Swatch> = Vec::new();
    for step in &e.job.steps {
        let Some(colour) = step.material_colour else {
            continue;
        };
        let s = Swatch {
            material: step.material_name.clone(),
            colour,
        };
        if !all.contains(&s) {
            all.push(s);
        }
    }
    all
}

/// The field for a new name; whether to take it, once it is left.
fn rename_field(ui: &mut Ui, cut: &mut CutListUi) -> Option<bool> {
    let r = cut.rename.as_mut()?;
    r.pass = ui.ctx().cumulative_pass_nr();
    let (_, escape) = calc::keys(ui.ctx());
    let out = egui::TextEdit::singleline(&mut r.text)
        .desired_width(f32::INFINITY)
        .min_size(vec2(0.0, metrics::CONTROL))
        .show(ui);
    let field = out.response;
    set_name(ui, &field, NAME_FIELD);
    card(&field, RENAME, RENAME_CARD, None, false);
    if r.fresh {
        // All of it is selected, so typing replaces it.
        field.request_focus();
        let mut state = out.state;
        let all = egui::text::CCursorRange::two(
            egui::text::CCursor::new(0),
            egui::text::CCursor::new(r.text.chars().count()),
        );
        state.cursor.set_char_range(Some(all));
        state.store(ui.ctx(), field.id);
        r.fresh = false;
        return None;
    }
    if escape {
        return Some(false);
    }
    (!field.has_focus()).then_some(true)
}

// ---------------------------------------------------------------- app

impl FlatCraftApp {
    /// Follows the engine's list and the rows of Recent, takes what the
    /// threads did and gives them the next thing. Reads and writes no file
    /// itself. Call it in every frame after
    /// [`FlatCraftApp::pump_kept_jobs`], never while holding the session
    /// lock.
    pub(crate) fn pump_cut_list(&mut self, ctx: &egui::Context) {
        let shown = self.ui.workspace == Workspace::Jobs;
        let st = &mut self.ui.jobs;
        st.cut.ctx.get_or_insert_with(|| ctx.clone());
        let typing = ctx.data_mut(|d| d.remove_temp::<Option<(Row, Id)>>(typing_id()));
        if let Some(typing) = typing.flatten() {
            st.cut.typing = Some(typing);
        }
        st.cut.leave_fields(ctx, false);
        let done = st.cut.take_done();
        st.cut.pictures.take(ctx);
        st.cut.fitting.take();
        let gone = st.cut.following.take();
        if !gone.is_empty() {
            st.cut.gone = gone;
            st.cut.give_back();
        }
        let (fresh, not_read) = {
            let list = &mut lock(&self.session).cut_list;
            let tell = !st.cut.told_not_read && !list.not_read().is_empty();
            let note = tell.then(|| not_read_note(list.not_read()));
            (Fresh::of(list, st.cut.revision), note)
        };
        st.cut.learn(fresh, &st.rows);
        st.cut.follow_numbers();
        if shown {
            let cut = &mut st.cut;
            let session = &self.session;
            let marked = !cut.marked.is_empty();
            cut.following.update(marked, &cut.checker, session, ctx);
            cut.fitting
                .update(&cut.entries, &st.kept, &cut.checker, session, ctx);
        }
        let stuck = st.cut.work(&self.session, ctx);
        for note in done.into_iter().chain(stuck) {
            self.note_on_list(note);
        }
        // A design that no note can bring back any more is let go.
        let toasts = &self.ui.toasts;
        self.ui.jobs.cut.removed.retain(|r| {
            toasts.iter().any(|t| {
                matches!(&t.action, Some(ToastAction::UndoRemove { id }) if *id == r.entry().id)
            })
        });
        if let Some(text) = not_read.filter(|_| shown) {
            self.ui.jobs.cut.told_not_read = true;
            self.toast(Toast::warning(text));
        }
    }

    /// Undo of a removal, on the note `toast`.
    pub(crate) fn undo_remove(&mut self, toast: u64, id: &EntryId) {
        self.ui.toasts.retain(|t| t.id != toast);
        let cut = &mut self.ui.jobs.cut;
        if let Some(i) = cut.removed.iter().position(|r| r.entry().id == *id) {
            let removed = cut.removed.remove(i);
            cut.writes.push(Work::PutBack(removed));
        }
    }

    /// FlatCraft closes: what is typed counts, and everything that is not
    /// written yet is written now. Waits for that, but no longer than
    /// [`Writer::exit_wait`].
    pub(crate) fn close_cut_list(&mut self) {
        // A minimised window ran no frame since an agent changed the list,
        // or since these ended.
        let st = &mut self.ui.jobs;
        let fresh = Fresh::of(&mut lock(&self.session).cut_list, st.cut.revision);
        st.cut.learn(fresh, &st.rows);
        self.end_joined_jobs(super::together::Until::Gone);
        self.end_saved_sheet();
        let cut = &mut self.ui.jobs.cut;
        if let Some(ctx) = cut.ctx.clone() {
            cut.leave_fields(&ctx, true);
        }
        let last = cut.ticks.take_unsaved();
        cut.writes.finish(last, &cut.writer, &self.session);
        // What is still marked is found at the next start.
        lock(&self.session).cut_list.end_run();
    }
}
