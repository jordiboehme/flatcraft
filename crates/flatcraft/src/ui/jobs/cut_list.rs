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
//! Every write goes to one thread, one after the other: the numbers once no
//! button of the mouse is down, a new name, a removal and its Undo. What
//! each row fits with is worked out on a thread too, with a private copy of
//! the session, and again only when something it depends on changed
//! ([`fits::Basis`]). When FlatCraft closes, what is typed and not written
//! yet is written first ([`FlatCraftApp::close_cut_list`]).

use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use egui::{Id, Rect, RichText, Ui, pos2, vec2};
use flatcraft_engine::cut_list::fits::{self, Basis, Facts};
use flatcraft_engine::cut_list::ticks::{self, Row, Ticks, Unsaved};
use flatcraft_engine::cut_list::{self as engine, Entry, EntryId, MAX_COUNT, Removed, store};
use flatcraft_engine::jobs::stored::NoDesign;
use flatcraft_mcp::SharedSession;

use super::panel::{MAX_SWATCHES, child, heading_with, swatch, text};
use super::tree::{Group, JobRow, LOOKING, RowKey, Swatch};
use super::{FlatCraftApp, JobsState, picture};
use crate::ui::groups::card;
use crate::ui::icons::Icon;
use crate::ui::job_picture::RowPictures;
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
/// Why a design is dimmed that FlatCraft could not check.
const CANNOT_CHECK: &str =
    "FlatCraft can't check this design. Remove it and put it on the cut list again.";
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

/// Narrower than this the rows have no picture, so the name keeps room.
const PICTURE_FROM: f32 = 240.0;
/// How long closing FlatCraft waits for the last writes.
const EXIT_WAIT: Duration = Duration::from_secs(5);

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

/// One change of the list on disk.
enum Work {
    Save(Vec<Unsaved>),
    Rename(EntryId, String),
    TakeOff(EntryId),
    PutBack(Box<Removed>),
}

enum Done {
    Saved(Vec<(Unsaved, io::Error)>),
    Renamed(EntryId, io::Result<bool>),
    TakenOff(EntryId, io::Result<Option<Box<Removed>>>),
    PutBack(Box<Removed>, io::Result<()>),
}

/// Does `work`, on a thread.
fn run(session: &SharedSession, work: Work) -> Done {
    match work {
        Work::Save(unsaved) => Done::Saved(ticks::save(session, &unsaved)),
        Work::Rename(id, name) => {
            let done = engine::change(session, &id, |e| e.name = name);
            Done::Renamed(id, done)
        }
        Work::TakeOff(id) => {
            let done = engine::take_off(session, &id);
            Done::TakenOff(id, done.map(|r| r.map(Box::new)))
        }
        Work::PutBack(removed) => {
            let done = engine::put_back(session, &removed);
            Done::PutBack(removed, done)
        }
    }
}

/// What every row fits with, and what that was worked out from.
struct Fit {
    basis: Basis,
    revision: u64,
    heads: u64,
    facts: HashMap<Row, Result<Facts, String>>,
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
    /// The entries as the engine has them, newest first.
    entries: Arc<Vec<Entry>>,
    revision: Option<u64>,
    /// The rows of Recent by the ids of their log entries.
    recent: Vec<String>,
    fit: Option<Fit>,
    fitting: Option<Receiver<Fit>>,
    /// The number box that is typed into.
    typing: Option<(Row, Id)>,
    rename: Option<Rename>,
    /// New names on their way to the disk.
    names: HashMap<EntryId, String>,
    /// Rows on their way off the list.
    leaving: HashSet<EntryId>,
    /// What Undo can bring back.
    removed: Vec<Removed>,
    queue: VecDeque<Work>,
    running: Option<Receiver<Done>>,
    /// Numbers changed since the last write of them.
    due: bool,
    /// A failed write of numbers was told, and none worked since.
    told: bool,
    told_not_read: bool,
    pub(crate) pictures: EntryPictures,
    /// For the field that is typed into when FlatCraft closes.
    ctx: Option<egui::Context>,
}

impl CutListUi {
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
        let facts = &self.fit.as_ref()?.facts;
        self.ticks
            .ticked()
            .iter()
            .find_map(|row| Some((row, facts.get(row)?.as_ref().ok()?)))
    }

    /// Why `row` cannot be cut with the ticked ones: something it needs is
    /// gone, or it differs from [`CutListUi::leader`]. `None` also while
    /// that is still being worked out.
    pub fn why_not(&self, row: &Row) -> Option<Unfit> {
        match self.fit.as_ref()?.facts.get(row)? {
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

    /// A thread is at work for the list or its rows.
    pub fn busy(&self) -> bool {
        self.fitting.is_some()
            || self.running.is_some()
            || !self.queue.is_empty()
            || self.due
            || self.pictures.busy()
    }

    /// Does what the rows asked for.
    pub(super) fn apply(&mut self, asks: Vec<CutAsk>) {
        for ask in asks {
            match ask {
                CutAsk::Tick(row, on) => self.ticks.tick(row, on),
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
                    if self.leaving.insert(id.clone()) {
                        self.queue.push_back(Work::TakeOff(id));
                    }
                }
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
        self.queue.push_back(Work::Rename(r.id, name.to_string()));
    }

    /// Takes what is typed in a field that is not drawn any more, or in any
    /// field when FlatCraft closes (`all`).
    fn leave_fields(&mut self, ctx: &egui::Context, all: bool) {
        if let Some((row, id)) = self.typing.clone()
            && (all || !number_box::drawn(ctx, id))
        {
            self.typing = None;
            if let Some(n) = number_box::finish(ctx, id, 1..=MAX_COUNT) {
                self.apply(vec![CutAsk::Count(row, n)]);
            }
        }
        let now = ctx.cumulative_pass_nr();
        let left = |r: &Rename| r.pass != u64::MAX && r.pass + 1 < now;
        if self.rename.as_ref().is_some_and(|r| all || left(r)) {
            self.end_rename(true);
        }
    }

    /// Starts the next write, if none runs.
    fn work(&mut self, session: &SharedSession, ctx: &egui::Context) {
        if self.running.is_some() {
            return;
        }
        // A button of the mouse that is held may still count.
        if self.queue.is_empty() && self.due && !ctx.input(|i| i.pointer.any_down()) {
            self.due = false;
            let unsaved = self.ticks.take_unsaved();
            if !unsaved.is_empty() {
                self.queue.push_back(Work::Save(unsaved));
            }
        }
        let Some(work) = self.queue.pop_front() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let (session, ctx) = (Arc::clone(session), ctx.clone());
        let started = std::thread::Builder::new()
            .name("flatcraft-cut-list".into())
            .spawn(move || {
                let _ = tx.send(run(&session, work));
                ctx.request_repaint();
            });
        match started {
            Ok(_) => self.running = Some(rx),
            Err(e) => eprintln!("warning: the cut list is not written: {e}"),
        }
    }

    /// Takes what a write came to; the note about it.
    fn take_done(&mut self) -> Option<Toast> {
        let done = match self.running.as_ref()?.try_recv() {
            Err(TryRecvError::Empty) => return None,
            Ok(done) => done,
            Err(TryRecvError::Disconnected) => {
                // It crashed: the rows show what the engine has.
                self.running = None;
                self.names.clear();
                self.leaving.clear();
                return None;
            }
        };
        self.running = None;
        match done {
            Done::Saved(failed) => {
                self.ticks.put_back(&failed);
                let first = failed.first();
                let news = first.filter(|_| !self.told).map(|(_, e)| not_saved(e));
                self.told = first.is_some();
                news.map(Toast::error)
            }
            Done::Renamed(id, done) => {
                // A newer name may be on its way.
                let more = |w: &Work| matches!(w, Work::Rename(i, _) if *i == id);
                if !self.queue.iter().any(more) {
                    self.names.remove(&id);
                }
                done.err()
                    .map(|e| Toast::error(format!("The new name is not saved: {e}")))
            }
            Done::TakenOff(id, done) => {
                self.leaving.remove(&id);
                let entry = self.entries.iter().find(|e| e.id == id);
                let name = entry.map_or("The design", |e| self.name_of(e)).to_string();
                match done {
                    Ok(Some(removed)) => {
                        self.removed.push(*removed);
                        let undo = ToastAction::UndoRemove { id };
                        Some(Toast::info(removed_note(&name)).with_action(undo))
                    }
                    Ok(None) => Some(Toast::info(removed_note(&name))),
                    Err(e) => Some(Toast::error(format!(
                        "{name} is still on the cut list. Its file can't be deleted: {e}"
                    ))),
                }
            }
            Done::PutBack(_, Ok(())) => None,
            Done::PutBack(removed, Err(e)) => {
                let entry = removed.entry();
                let text = format!("{} is not back on the cut list: {e}", entry.name);
                let undo = ToastAction::UndoRemove {
                    id: entry.id.clone(),
                };
                self.removed.push(*removed);
                Some(Toast::error(text).with_action(undo))
            }
        }
    }

    /// Learns the entries `list` has now and the ids of the rows of Recent.
    fn learn(&mut self, entries: Option<(u64, Vec<Entry>)>, rows: &[JobRow]) {
        let recent = || {
            rows.iter().filter_map(|r| match &r.key {
                RowKey::Entry(id) if r.group == Group::Recent => Some(id),
                _ => None,
            })
        };
        if entries.is_none() && recent().eq(&self.recent) {
            return;
        }
        if let Some((revision, entries)) = entries {
            self.revision = Some(revision);
            let ids: HashSet<&str> = entries.iter().map(|e| e.id.0.as_str()).collect();
            self.pictures.retain(|id| ids.contains(id.as_str()));
            self.entries = Arc::new(entries);
        }
        self.recent = recent().cloned().collect();
        self.ticks.rows(&self.entries, &self.recent);
        // One that came back may have a number that is not saved.
        self.due = true;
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
        let unfit = cut.why_not(&row);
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
            on: false,
            count: row.as_ref().map_or(1, |r| st.cut.ticks.count(r)),
            left: None,
            why: Some(why.to_string()),
            how: TICK_CARD,
            says: None,
            row,
        };
        let RowKey::Entry(id) = &row.key else {
            return Some(none(None, NoDesign::NotForThisKind.text()));
        };
        let key = Row::Recent(id.clone());
        Some(match st.kept.designs.get(id) {
            None => none(Some(key), LOOKING),
            Some(Err(why)) => none(Some(key), why.text()),
            Some(Ok(_)) => Self::of(&st.cut, key, UNFIT_CARD),
        })
    }

    /// "2 of 8 left · " in front of a second line.
    pub fn line(&self, rest: &str) -> String {
        match self.left {
            Some(left) => format!("{} · {rest}", left_text(left, self.count)),
            None => rest.to_string(),
        }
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
        if st.cut.leaving.contains(&e.id) {
            continue;
        }
        ui.push_id(("flatcraft-cut-row", &e.id.0), |ui| {
            entry_row(ui, t, &mut st.cut, e, config_dir, tz, asks);
        });
    }
    ui.add_space(metrics::SPACE_8);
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
    e: &Entry,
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
            let parts = [materials(e), size(e)];
            let parts: Vec<String> = parts.into_iter().filter(|p| !p.is_empty()).collect();
            cell.line(&parts.join(" · "))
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
        let note = st.cut.take_done();
        st.cut.pictures.take(ctx);
        if let Some(rx) = &st.cut.fitting {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => {}
                done => {
                    st.cut.fitting = None;
                    st.cut.fit = done.ok().or(st.cut.fit.take());
                }
            }
        }
        let known = st.cut.revision;
        let (fresh, not_read) = {
            let s = lock(&self.session);
            let list = &s.cut_list;
            let changed = known != Some(list.revision());
            let fresh = changed.then(|| (list.revision(), list.entries().to_vec()));
            let tell = !st.cut.told_not_read && !list.not_read().is_empty();
            (fresh, tell.then(|| not_read_note(list.not_read())))
        };
        st.cut.learn(fresh, &st.rows);
        if shown {
            self.pump_fits(ctx);
        }
        let toasts = &self.ui.toasts;
        let cut = &mut self.ui.jobs.cut;
        // A design that no note can bring back any more is let go.
        if !cut.removed.is_empty() && note.is_none() {
            cut.removed.retain(|r| {
                toasts.iter().any(|t| {
                    matches!(&t.action, Some(ToastAction::UndoRemove { id }) if *id == r.entry().id)
                })
            });
        }
        cut.work(&self.session, ctx);
        if let Some(note) = note {
            self.toast(note);
        }
        if let Some(text) = not_read.filter(|_| shown) {
            self.ui.jobs.cut.told_not_read = true;
            self.toast(Toast::warning(text));
        }
    }

    /// Works out again what every row fits with, when that may have
    /// changed.
    fn pump_fits(&mut self, ctx: &egui::Context) {
        let st = &mut self.ui.jobs;
        if st.cut.fitting.is_some() {
            return;
        }
        let revision = st.cut.revision.unwrap_or_default();
        let heads = st.kept.heads;
        let s = lock(&self.session);
        let same = st
            .cut
            .fit
            .as_ref()
            .is_some_and(|f| f.revision == revision && f.heads == heads && f.basis.holds(&s));
        if same {
            return;
        }
        let basis = Basis::of(&s);
        let apart = fits::apart(&s);
        drop(s);
        let entries = Arc::clone(&st.cut.entries);
        let jobs: Vec<(String, Arc<Entry>)> = (st.kept.designs.iter())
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
                let _ = tx.send(Fit {
                    basis,
                    revision,
                    heads,
                    facts: listed.chain(recent).collect(),
                });
                ctx.request_repaint();
            });
        st.cut.fitting = started.is_ok().then_some(rx);
    }

    /// Undo of a removal, on the note `toast`.
    pub(crate) fn undo_remove(&mut self, toast: u64, id: &EntryId) {
        self.ui.toasts.retain(|t| t.id != toast);
        let cut = &mut self.ui.jobs.cut;
        if let Some(i) = cut.removed.iter().position(|r| r.entry().id == *id) {
            let removed = cut.removed.remove(i);
            cut.queue.push_back(Work::PutBack(Box::new(removed)));
        }
    }

    /// FlatCraft closes: what is typed counts, and everything that is not
    /// written yet is written now. Waits for that, but not for a disk that
    /// hangs.
    pub(crate) fn close_cut_list(&mut self) {
        let cut = &mut self.ui.jobs.cut;
        if let Some(ctx) = cut.ctx.clone() {
            cut.leave_fields(&ctx, true);
        }
        let running = cut.running.take();
        let mut work = std::mem::take(&mut cut.queue);
        work.push_back(Work::Save(cut.ticks.take_unsaved()));
        let (tx, rx) = mpsc::channel();
        let session = Arc::clone(&self.session);
        let started = std::thread::Builder::new()
            .name("flatcraft-cut-list".into())
            .spawn(move || {
                // What failed a moment ago gets one more try, before the
                // newer numbers.
                if let Some(Ok(Done::Saved(failed))) = running.map(|r| r.recv()) {
                    let again: Vec<Unsaved> = failed.into_iter().map(|(row, _)| row).collect();
                    ticks::save(&session, &again);
                }
                for work in work {
                    run(&session, work);
                }
                let _ = tx.send(());
            });
        if started.is_ok() {
            let _ = rx.recv_timeout(EXIT_WAIT);
        }
    }
}
