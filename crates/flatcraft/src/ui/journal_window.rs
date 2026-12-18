//! The Journal: one window with every job ever sent, from the cut log and
//! its yearly archives ([`cutlog::read_all`]), newest first. A table on
//! the left (thumbnail, When, Document, Machine, Material, How it ended,
//! Rating) and the detail area on the right.
//!
//! Above the table a tool row searches and filters the jobs, and a click
//! on a column head sorts by it. The filters stay while the window is
//! open, also over a new read, and reset when it closes.
//!
//! The journal is read on a thread of its own, never on the UI thread:
//! when the window opens and whenever the session's cut log changes (a
//! send, a rating, a Remove) while it is open. The table says
//! [`LOADING`] until the first read is in, or [`FAILED_READ`] when the
//! read failed; a read that ends after a newer one started is dropped.
//! Row pictures are decoded small, a few a frame, and only those of rows
//! near the visible ones stay held. What was read is kept while the window is
//! open and dropped when it closes.
//!
//! It opens from the jobs list's "Open the journal" and from Window >
//! Journal, and counts as a dialog for the document's keys and the menus.
//! Escape closes it when no other dialog, text field or menu has the
//! keys. Test machine jobs show only with the Developer switch on.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use egui::{Align, Layout, Rect, RichText, Sense, Ui, Vec2, pos2, vec2};
use flatcraft_engine::cutlog::{self, CutEntry, CutLog, JobEnd};
use flatcraft_engine::journal::{self, EndKind, Filter, Kind, RatingKind, Sort, SortBy, When};

use super::groups::card;
use super::icons::Icon;
use super::jobs_window;
use super::metrics;
use super::outcome;
use super::picks::{Picks, pickable_row};
use super::theme::Tokens;
use super::toasts::{Toast, ToastAction};
use super::{FlatCraftApp, IconLook, icon_button, lock};

// ---------------------------------------------------------------- texts

/// The window's title.
pub const TITLE: &str = "Journal";
/// The accessible name of the ×.
pub const CLOSE_NAME: &str = "Close Journal";
/// The card of the ×.
pub const CLOSE_HINT: &str = "Closes the journal. Escape closes it too. Closing removes nothing.";
/// What the table says until the journal is read.
pub const LOADING: &str = "Loading the journal...";
/// What the table says when the journal has no job.
pub const EMPTY: &str =
    "No jobs in the journal yet. Every job you send lands here, so you can make it again later.";
/// What the table says when the journal could not be read.
pub const FAILED_READ: &str = "The journal could not be read. Close it and open it again.";
/// How many row pictures the window holds at most.
pub const THUMBS_KEPT: usize = 96;
/// How many row pictures a frame decodes at most; the rest come in the
/// next frames.
pub const DECODES_PER_FRAME: usize = 8;
/// The rows above and below the visible ones whose pictures stay held.
/// The window shows at most 21 rows (720 pt), so 21 + 2 × 32 stays under
/// [`THUMBS_KEPT`].
const THUMB_MARGIN: usize = 32;
/// The column heads.
pub const COL_WHEN: &str = "When";
pub const COL_DOCUMENT: &str = "Document";
pub const COL_MACHINE: &str = "Machine";
pub const COL_MATERIAL: &str = "Material";
pub const COL_END: &str = "How it ended";
pub const COL_RATING: &str = "Rating";
/// The card of each column head.
pub const SORT_CARD: &str = "Sorts the jobs by this column. Click again to turn the order around. Newest first is where it starts.";
/// What the table says when jobs are there but none passes the search
/// and the filters.
pub const NONE_MATCH: &str = "No job matches. Clear the search or set a filter back to Any.";
/// The search field's name and its card.
pub const SEARCH_NAME: &str = "Search the journal";
pub const SEARCH_CARD: &str =
    "Finds jobs by document name, material, machine or note. Type a few letters of any of them.";
/// The names of the filter combos (their cards' titles).
pub const FILTER_WHEN: &str = "Filter by time";
pub const FILTER_MACHINE: &str = "Filter by machine";
pub const FILTER_MATERIAL: &str = "Filter by material";
pub const FILTER_END: &str = "Filter by how it ended";
pub const FILTER_RATING: &str = "Filter by rating";
pub const FILTER_KIND: &str = "Filter by kind";
/// The When combo: Any, Today, This week, This month, This year, Dates.
pub const WHEN_CHOICES: [&str; 6] = [
    "Any time",
    "Today",
    "This week",
    "This month",
    "This year",
    "Dates...",
];
pub const WHEN_CARD: &str = "Shows the jobs of a time. This week starts on Monday. Dates... lets you type the first and the last day.";
/// The day fields, shown while When is "Dates...".
pub const FROM: &str = "From";
pub const TO: &str = "To";
pub const DATE_CARD: &str = "A day like 2026-12-18. Both days count.";
/// The card of a day field whose text is not a day.
pub const BAD_DATE_CARD: &str = "Type the day as year-month-day, like 2026-12-18.";
pub const ANY_MACHINE: &str = "Any machine";
pub const MACHINE_CARD: &str = "Shows only the jobs of one machine.";
pub const ANY_MATERIAL: &str = "Any material";
pub const MATERIAL_CARD: &str = "Shows only the jobs with this material in any step.";
/// The How it ended combo: Any, Done, Failed, Stopped, Cancelled on the
/// plotter.
pub const END_CHOICES: [&str; 5] = [
    "Any end",
    "Done",
    "Failed",
    "Stopped",
    "Cancelled on the plotter",
];
pub const END_CARD: &str = "Shows only the jobs that ended this way.";
/// The Rating combo: Any, Rated, Not rated, Good, Not good.
pub const RATING_CHOICES: [&str; 5] = ["Any rating", "Rated", "Not rated", "Good", "Not good"];
pub const RATING_CARD: &str = "Good: every rated step worked. Not good: a step was too shallow, too deep or went wrong in another way. A force ladder alone counts as rated, but not as good or not good.";
/// The Kind combo: both, Designs, Calibration.
pub const KIND_CHOICES: [&str; 3] = ["Designs and calibration", "Designs", "Calibration"];
pub const KIND_CARD: &str =
    "Calibration jobs are test series and force ladders: they test settings and cut no design.";
/// The line at the end of the tool row when some of the journal was
/// skipped; its card lists what, after [`PARTLY_READ_LEAD`].
pub const PARTLY_READ: &str = "Some of the journal could not be read.";
pub const PARTLY_READ_LEAD: &str = "These parts were skipped:";
/// The button that removes the picked jobs, and its card.
pub const REMOVE: &str = "Remove";
pub const REMOVE_CARD: &str = "Takes the picked jobs out of the journal and the jobs list. Their ratings stop counting for your settings. The notice that follows has Undo while the journal is open.";
/// Why Remove and Put back are dimmed.
pub const NOTHING_PICKED: &str = "Pick one or more jobs first: click a row, Shift-click for a range, Cmd-click or Ctrl-click to add one.";
/// The toggle that lists the removed jobs, and its card.
pub const REMOVED: &str = "Removed";
pub const REMOVED_CARD: &str = "Shows the jobs you removed from the journal, so you can put one back. Their ratings do not count for your settings while they are removed.";
/// The button that brings the picked removed jobs back, and its card.
pub const PUT_BACK: &str = "Put back";
pub const PUT_BACK_CARD: &str =
    "Brings the picked jobs back into the journal and the jobs list, with their ratings.";
/// Why the detail area's actions are dimmed for a removed job (Task 11).
pub const REMOVED_WHY: &str = "This job is removed. Put it back first.";
/// What the table says when the Removed toggle is on and no job is
/// removed.
pub const NO_REMOVED: &str =
    "Nothing removed. A job you remove waits here, so you can put it back.";
/// The start of the error toast of a Remove that could not be written.
pub const REMOVE_FAILED: &str = "Could not remove the jobs: ";
/// The start of the error toast of a Put back (or an Undo) that could
/// not be written.
pub const PUT_BACK_FAILED: &str = "Could not put the jobs back: ";

/// The notice after a Remove: "Removed 2 jobs from the journal."
pub fn removed(n: usize) -> String {
    if n == 1 {
        "Removed 1 job from the journal.".into()
    } else {
        format!("Removed {n} jobs from the journal.")
    }
}

/// The notice after a Put back: "Put 2 jobs back into the journal."
pub fn put_back(n: usize) -> String {
    if n == 1 {
        "Put 1 job back into the journal.".into()
    } else {
        format!("Put {n} jobs back into the journal.")
    }
}

// ---------------------------------------------------------------- sizes

/// The window's size on a large screen (a fixed size, see
/// docs/design/ui-rules.md).
const SIZE: Vec2 = vec2(1180.0, 720.0);
/// The detail area on the right.
const DETAIL_W: f32 = 320.0;
/// The columns (fixed sizes, see docs/design/ui-rules.md). Each holds the
/// room before its text ([`GAP`]), so together with the thumbnail they
/// fill the table of a window at [`SIZE`].
const WHEN_W: f32 = 128.0;
const DOC_W: f32 = 176.0;
const MACHINE_W: f32 = 128.0;
const MATERIAL_W: f32 = 144.0;
const END_W: f32 = 136.0;
const RATING_W: f32 = 88.0;
/// The thumbnail, a square.
const THUMB: f32 = metrics::ROW;
/// A row is as high as a row of the jobs list.
const ROW_H: f32 = jobs_window::ROW_H;
/// The room before a column's text.
const GAP: f32 = metrics::SPACE_8;
const PAD: f32 = metrics::WINDOW_PAD;
const BAR: f32 = metrics::WINDOW_BAR;
const MARGIN: f32 = metrics::SPACE_16;
/// The tool row (fixed sizes, see docs/design/ui-rules.md): the search
/// field, the combos and the day fields. The row wraps in a small window.
const SEARCH_W: f32 = 200.0;
const WHEN_FILTER_W: f32 = 112.0;
const MACHINE_FILTER_W: f32 = 128.0;
const MATERIAL_FILTER_W: f32 = 128.0;
const END_FILTER_W: f32 = 176.0;
const RATING_FILTER_W: f32 = 104.0;
const KIND_FILTER_W: f32 = 176.0;
const DATE_W: f32 = 96.0;

/// The window's size on a screen of `screen`.
pub fn window_size(screen: Vec2) -> Vec2 {
    SIZE.min(screen - vec2(2.0 * MARGIN, 2.0 * MARGIN))
}

/// The widths of the columns that change with the window: Document takes
/// what the others leave; Material, then Machine, give way when Document
/// would get less than [`DOC_W`].
#[derive(Debug, Clone, Copy, PartialEq)]
struct Cols {
    doc: f32,
    machine: Option<f32>,
    material: Option<f32>,
}

fn columns(width: f32) -> Cols {
    let fixed = THUMB + WHEN_W + END_W + RATING_W;
    // Half a point of slack for a window drawn at exactly its size.
    let fits = |others: f32| width - fixed - others + 0.5 >= DOC_W;
    let material = fits(MACHINE_W + MATERIAL_W);
    let machine = material || fits(MACHINE_W);
    let others = if material { MATERIAL_W } else { 0.0 } + if machine { MACHINE_W } else { 0.0 };
    Cols {
        doc: (width - fixed - others).max(0.0),
        machine: machine.then_some(MACHINE_W),
        material: material.then_some(MATERIAL_W),
    }
}

// ---------------------------------------------------------------- filters

/// The When combo's choice; Dates takes its days from the day fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum WhenPick {
    #[default]
    Any,
    Today,
    ThisWeek,
    ThisMonth,
    ThisYear,
    Dates,
}

/// What the tool row and the column heads ask for. Kept while the window
/// is open, also over a new read; closing resets it.
#[derive(Debug, Clone, PartialEq, Default)]
struct Filters {
    text: String,
    when: WhenPick,
    from: String,
    to: String,
    /// A machine name of the loaded entries.
    machine: Option<String>,
    /// A material id of the loaded entries.
    material: Option<String>,
    end: Option<EndKind>,
    rating: Option<RatingKind>,
    kind: Option<Kind>,
    sort: Sort,
    /// The Removed toggle: list the removed jobs in place of the others.
    removed: bool,
}

/// The day a day field holds: `Ok(None)` when it is empty, `Err` when
/// its text is not a day.
fn day(text: &str) -> Result<Option<jiff::civil::Date>, ()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    text.parse::<jiff::civil::Date>().map(Some).map_err(|_| ())
}

impl Filters {
    /// The engine's filter. A day field that does not read turns the
    /// dates off; an empty one leaves that end open.
    fn filter(&self, developer: bool) -> Filter {
        let when = match self.when {
            WhenPick::Any => When::Any,
            WhenPick::Today => When::Today,
            WhenPick::ThisWeek => When::ThisWeek,
            WhenPick::ThisMonth => When::ThisMonth,
            WhenPick::ThisYear => When::ThisYear,
            WhenPick::Dates => match (day(&self.from), day(&self.to)) {
                (Ok(None), Ok(None)) | (Err(()), _) | (_, Err(())) => When::Any,
                (Ok(from), Ok(to)) => When::Range {
                    from: from.unwrap_or(jiff::civil::Date::MIN),
                    to: to.unwrap_or(jiff::civil::Date::MAX),
                },
            },
        };
        Filter {
            text: self.text.clone(),
            when,
            machine: self.machine.clone(),
            material: self.material.clone(),
            end: self.end,
            rating: self.rating,
            kind: self.kind,
            developer,
        }
    }
}

// ---------------------------------------------------------------- state

/// The entries the table lists from: the removed ones while the Removed
/// toggle is on, else the others.
fn listed(log: &CutLog, removed: bool) -> &[CutEntry] {
    if removed {
        &log.removed_entries
    } else {
        &log.entries
    }
}

/// What reads the journal: [`cutlog::read_all`], or a test's stand-in.
pub type Reader = Arc<dyn Fn(&Path) -> CutLog + Send + Sync>;

/// The Journal's state in the window.
pub struct JournalWindow {
    pub open: bool,
    /// Where the window was drawn last frame.
    pub rect: Option<Rect>,
    /// At the end of the last frame a text field or a menu had the keys:
    /// that Escape was theirs.
    keys_taken: bool,
    reader: Reader,
    /// The session's cut log the last read was started for: when the
    /// session holds another one, the journal changed and is read again.
    read_for: Option<Arc<CutLog>>,
    /// The read under way, the latest one. A newer read replaces it, and
    /// the older one's result then has nowhere to go.
    pending: Option<mpsc::Receiver<Arc<CutLog>>>,
    /// The journal as last read.
    log: Option<Arc<CutLog>>,
    /// What the rows were built from: the read (held, so a new read is a
    /// new log), the Developer switch, the filters and the day.
    built: Option<(Arc<CutLog>, bool, Filters, jiff::civil::Date)>,
    /// What the tool row and the heads ask for.
    filters: Filters,
    /// The machine names of the loaded entries, for the Machine combo.
    machines: Vec<String>,
    /// The material ids and names of the loaded entries, for the
    /// Material combo.
    materials: Vec<(String, String)>,
    /// How many loaded entries could be listed with no filter set: none
    /// says [`EMPTY`], else an empty list says [`NONE_MATCH`].
    listable: usize,
    /// The Developer switch and the time of the last build, to build again
    /// after the tool row changed.
    last: Option<(bool, jiff::Timestamp)>,
    /// The listed entries, as indexes into [`listed`], in order.
    shown: Vec<usize>,
    /// The ids of the listed entries, in order.
    ids: Vec<String>,
    /// The config dir the last read was made in, for the thumbnails.
    config_dir: PathBuf,
    /// The decoded thumbnails, by entry id; `None` when there is none.
    thumbs: HashMap<String, Option<egui::TextureHandle>>,
    /// How many pictures this frame may still decode.
    decodes_left: usize,
    /// The last read failed (the reader panicked or no thread started):
    /// no read is tried again until the cut log changes or the window
    /// opens again.
    failed: bool,
    /// The picked rows, by entry id. Only those a row shows count.
    picked: BTreeSet<String>,
    /// Where the last plain click or Cmd-click picked: a Shift-click picks
    /// from here.
    anchor: Option<String>,
    /// The row (an index into the listed rows) the arrow keys moved the
    /// pick to: the table scrolls it into view.
    scroll_to: Option<usize>,
    /// The table's scroll offset and height when it was drawn last.
    view: Option<(f32, f32)>,
}

impl Default for JournalWindow {
    fn default() -> Self {
        JournalWindow {
            open: false,
            rect: None,
            keys_taken: false,
            reader: Arc::new(cutlog::read_all),
            read_for: None,
            pending: None,
            log: None,
            built: None,
            filters: Filters::default(),
            machines: Vec::new(),
            materials: Vec::new(),
            listable: 0,
            last: None,
            shown: Vec::new(),
            ids: Vec::new(),
            config_dir: PathBuf::new(),
            thumbs: HashMap::new(),
            decodes_left: DECODES_PER_FRAME,
            failed: false,
            picked: BTreeSet::new(),
            anchor: None,
            scroll_to: None,
            view: None,
        }
    }
}

impl std::fmt::Debug for JournalWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JournalWindow")
            .field("open", &self.open)
            .field("loading", &self.loading())
            .field("rows", &self.ids.len())
            .finish_non_exhaustive()
    }
}

impl JournalWindow {
    /// Opens the window. The journal is read on the next frame.
    pub fn show(&mut self) {
        self.open = true;
        self.read_for = None;
    }

    /// Reads the journal with `reader` in place of [`cutlog::read_all`]
    /// (tests).
    #[doc(hidden)]
    pub fn with_reader(mut self, f: Reader) -> Self {
        self.reader = f;
        self
    }

    /// Closes the window and drops what was read.
    pub(crate) fn close(&mut self) {
        let reader = Arc::clone(&self.reader);
        *self = JournalWindow::default().with_reader(reader);
    }

    /// The ids of the listed entries, in order.
    pub fn rows(&self) -> &[String] {
        &self.ids
    }

    /// The ids of the picked rows that are listed, in their order. A pick
    /// no row shows counts as none.
    pub fn picked(&self) -> Vec<String> {
        self.ids
            .iter()
            .filter(|id| self.picked.contains(*id))
            .cloned()
            .collect()
    }

    /// Up or Down (`down`): one row picked, the one above the highest
    /// pick or below the lowest; with nothing picked, the first row (Down)
    /// or the last (Up). The table scrolls it into view.
    fn step_pick(&mut self, down: bool) {
        let Some(last) = self.ids.len().checked_sub(1) else {
            return;
        };
        let at: Vec<usize> = (0..self.ids.len())
            .filter(|&i| self.picked.contains(&self.ids[i]))
            .collect();
        let to = match (down, at.first(), at.last()) {
            (true, _, Some(&i)) => (i + 1).min(last),
            (false, Some(&i), _) => i.saturating_sub(1),
            (true, _, None) => 0,
            (false, None, _) => last,
        };
        let id = self.ids[to].clone();
        self.picked.clear();
        self.picked.insert(id.clone());
        self.anchor = Some(id);
        self.scroll_to = Some(to);
    }

    /// The scroll offset that shows the row `to` whole, from the table's
    /// last offset and height; `None` when it shows already.
    fn offset_for(&self, to: usize) -> Option<f32> {
        let (offset, height) = self.view?;
        let top = to as f32 * ROW_H;
        if top < offset {
            Some(top)
        } else if top + ROW_H > offset + height {
            Some(top + ROW_H - height)
        } else {
            None
        }
    }

    /// The window is open and the journal not read yet (nor failed).
    pub fn loading(&self) -> bool {
        self.open && self.log.is_none() && !self.failed
    }

    /// The entry `id` as read, also a removed one.
    pub fn loaded(&self, id: &str) -> Option<&CutEntry> {
        let log = self.log.as_ref()?;
        log.entries
            .iter()
            .chain(&log.removed_entries)
            .find(|e| e.id == id)
    }

    /// Starts a read of the journal in `config_dir` on a thread of its
    /// own. It replaces the read under way.
    fn start_read(&mut self, ctx: &egui::Context, config_dir: PathBuf) {
        let (tx, rx) = mpsc::channel();
        let reader = Arc::clone(&self.reader);
        let ctx = ctx.clone();
        let started = std::thread::Builder::new()
            .name("flatcraft-journal-read".into())
            .spawn(move || {
                let log = reader(&config_dir);
                // Gone when a newer read started or the window closed.
                if tx.send(Arc::new(log)).is_ok() {
                    ctx.request_repaint();
                }
            });
        self.failed = started.is_err();
        self.pending = started.is_ok().then_some(rx);
    }

    /// Takes the result of the read under way, when it is in.
    fn take_read(&mut self) {
        let Some(rx) = &self.pending else { return };
        match rx.try_recv() {
            Ok(log) => {
                self.log = Some(log);
                self.pending = None;
            }
            Err(mpsc::TryRecvError::Empty) => {}
            // The reader panicked: say so, and do not try again by itself.
            Err(mpsc::TryRecvError::Disconnected) => {
                self.pending = None;
                self.failed = true;
            }
        }
    }

    /// Lists the entries of the last read again when it, the Developer
    /// switch, the filters or the day changed. `now` and `tz` give the day
    /// for the When filter.
    fn build(&mut self, developer: bool, now: jiff::Timestamp, tz: &jiff::tz::TimeZone) {
        self.last = Some((developer, now));
        let Some(log) = self.log.clone() else { return };
        let today = tz.to_datetime(now).date();
        let removed = self.filters.removed;
        let same = |(l, d, _, _): &(Arc<CutLog>, bool, Filters, _)| {
            Arc::ptr_eq(l, &log) && *d == developer
        };
        let toggled = self.built.as_ref().is_some_and(same)
            && self.built.as_ref().is_some_and(|b| b.2.removed != removed);
        let new_read = toggled || !self.built.as_ref().is_some_and(same);
        if new_read {
            // Only the Removed toggle changed: the picked machine and
            // material stay, also when no job of the other list has them.
            self.values(listed(&log, removed), developer, toggled);
        }
        if !new_read
            && self
                .built
                .as_ref()
                .is_some_and(|(_, _, f, d)| *f == self.filters && *d == today)
        {
            return;
        }
        let f = &self.filters;
        let list = listed(&log, removed);
        self.shown = journal::select(list, &f.filter(developer), f.sort, now, tz);
        self.ids = self.shown.iter().map(|&i| list[i].id.clone()).collect();
        self.built = Some((Arc::clone(&log), developer, self.filters.clone(), today));
        let ids: std::collections::HashSet<&String> = self.ids.iter().collect();
        self.thumbs.retain(|k, _| ids.contains(k));
    }

    /// Lists the machines and materials of the `entries` that can be
    /// listed, for the combos. A picked one that is no longer there falls
    /// back to Any, or with `keep` stays in the list.
    fn values(&mut self, entries: &[CutEntry], developer: bool, keep: bool) {
        let listable: Vec<&CutEntry> = entries
            .iter()
            .filter(|e| developer || !e.is_test())
            .collect();
        self.listable = listable.len();
        let mut machines: Vec<String> = Vec::new();
        let mut materials: Vec<(String, String)> = Vec::new();
        for e in &listable {
            let m = journal::machine_name(e);
            if !machines.iter().any(|x| x == m) {
                machines.push(m.to_string());
            }
            let named = std::iter::once((&e.material_id, &e.material))
                .chain(e.steps.iter().map(|s| (&s.material_id, &s.material)));
            for (id, name) in named {
                // A job logged without a material id has nothing to pick.
                if !id.is_empty() && !materials.iter().any(|(x, _)| x == id) {
                    materials.push((id.clone(), name.clone()));
                }
            }
        }
        if let Some(m) = &self.filters.machine
            && !machines.contains(m)
        {
            if keep {
                machines.push(m.clone());
            } else {
                self.filters.machine = None;
            }
        }
        if let Some(m) = &self.filters.material
            && !materials.iter().any(|(id, _)| id == m)
        {
            match self.materials.iter().find(|(id, _)| id == m) {
                Some(kept) if keep => materials.push(kept.clone()),
                _ => self.filters.material = None,
            }
        }
        machines.sort_by_key(|m| m.to_lowercase());
        materials.sort_by_key(|(_, n)| n.to_lowercase());
        self.machines = machines;
        self.materials = materials;
    }

    /// Lets go of the pictures of rows more than [`THUMB_MARGIN`] rows
    /// away from the visible `rows` (indexes into the listed rows).
    fn keep_thumbs_near(&mut self, rows: std::ops::Range<usize>) {
        let from = rows.start.saturating_sub(THUMB_MARGIN);
        let to = (rows.end + THUMB_MARGIN).min(self.ids.len());
        let near: std::collections::HashSet<&String> = self.ids[from..to].iter().collect();
        self.thumbs.retain(|k, _| near.contains(k));
    }

    /// How many row pictures are held (tests).
    #[doc(hidden)]
    pub fn thumbs_held(&self) -> usize {
        self.thumbs.values().filter(|t| t.is_some()).count()
    }

    /// The size in pixels of the held picture of the row `id` (tests).
    #[doc(hidden)]
    pub fn thumb_size(&self, id: &str) -> Option<[usize; 2]> {
        self.thumbs
            .get(id)?
            .as_ref()
            .map(egui::TextureHandle::resolution)
    }

    /// The thumbnail of `e`, decoded once while its row is near the
    /// visible ones, at most [`DECODES_PER_FRAME`] a frame.
    fn thumb(&mut self, ctx: &egui::Context, e: &CutEntry) -> Option<egui::TextureHandle> {
        if let Some(t) = self.thumbs.get(&e.id) {
            return t.clone();
        }
        let file = cutlog::thumbnail_path(&self.config_dir, e);
        if file.is_some() {
            if self.decodes_left == 0 {
                // Its turn comes in a next frame.
                ctx.request_repaint();
                return None;
            }
            self.decodes_left -= 1;
        }
        let tex = file.and_then(|p| std::fs::read(p).ok()).and_then(|b| {
            jobs_window::decode_thumbnail(ctx, &b, format!("flatcraft-journal-entry-{}", e.id))
        });
        self.thumbs.insert(e.id.clone(), tex.clone());
        tex
    }
}

// ---------------------------------------------------------------- texts of a row

/// The local date and time of a cut log time, like "2026-12-18 14:05";
/// a text that is not a time shows as it is.
fn when_text(date: &str, tz: &jiff::tz::TimeZone) -> String {
    date.parse::<jiff::Timestamp>().map_or_else(
        |_| date.to_string(),
        |ts| tz.to_datetime(ts).strftime("%Y-%m-%d %H:%M").to_string(),
    )
}

/// How the job ended, in the jobs list's words.
fn end_word(kind: EndKind) -> &'static str {
    match kind {
        EndKind::Done => jobs_window::DONE,
        EndKind::Failed => jobs_window::FAILED,
        EndKind::Stopped => jobs_window::STOPPED,
        EndKind::CancelledAtPlotter => jobs_window::CANCELLED_AT_PLOTTER,
    }
}

// ---------------------------------------------------------------- drawing

/// What the person asked for in the window this frame.
enum Do {
    Close,
    /// Remove the jobs with these ids.
    Remove(Vec<String>),
    /// Put the removed jobs with these ids back.
    PutBack(Vec<String>),
}

/// A cell of `w` points in a row; its content starts [`GAP`] in.
fn cell<R>(ui: &mut Ui, w: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let (rect, _) = ui.allocate_exact_size(vec2(w, ROW_H), Sense::hover());
    let inner = Rect::from_min_max(
        pos2((rect.left() + GAP).min(rect.right()), rect.top()),
        rect.max,
    );
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.set_clip_rect(inner.intersect(ui.clip_rect()));
            add(ui)
        },
    )
    .inner
}

/// A text in a cell, cut short with "..." when it is too long.
fn text(ui: &mut Ui, text: RichText) -> egui::Response {
    // Not selectable: a click goes to the row and picks it.
    ui.add(egui::Label::new(text).selectable(false).truncate())
}

/// The column heads: a click sorts by the column, a second click turns
/// the order around. The sorted column shows "^" (ascending) or "v".
fn heads(ui: &mut Ui, t: &Tokens, cols: Cols, sort: &mut Sort) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let (_, _) = ui.allocate_exact_size(vec2(THUMB, ROW_H), Sense::hover());
        let mut add = |ui: &mut Ui, head: &str, by: SortBy, w: f32| {
            cell(ui, w, |ui| {
                let caption = |s: &str| RichText::new(s).font(metrics::caption()).color(t.text_dim);
                let r = ui.add(egui::Button::new(caption(head)).frame(false));
                card(&r, head, SORT_CARD, None, false);
                if sort.by == by {
                    ui.add_space(metrics::SPACE_4);
                    ui.label(caption(if sort.descending { "v" } else { "^" }));
                }
                if r.clicked() {
                    *sort = if sort.by == by {
                        Sort {
                            by,
                            descending: !sort.descending,
                        }
                    } else {
                        // Newest first, A to Z, and the rest from the top.
                        Sort {
                            by,
                            descending: by == SortBy::When,
                        }
                    };
                }
            });
        };
        add(ui, COL_WHEN, SortBy::When, WHEN_W);
        add(ui, COL_DOCUMENT, SortBy::Document, cols.doc);
        if let Some(w) = cols.machine {
            add(ui, COL_MACHINE, SortBy::Machine, w);
        }
        if let Some(w) = cols.material {
            add(ui, COL_MATERIAL, SortBy::Material, w);
        }
        add(ui, COL_END, SortBy::End, END_W);
        add(ui, COL_RATING, SortBy::Rating, RATING_W);
    });
}

/// A filter combo named `name`: picks one of `choices` into `value`.
fn combo<T: PartialEq + Clone>(
    ui: &mut Ui,
    name: &str,
    hint: &str,
    width: f32,
    value: &mut T,
    choices: &[(T, String)],
) {
    let shown = choices
        .iter()
        .find(|(v, _)| v == value)
        .map_or("", |(_, n)| n.as_str());
    let r = egui::ComboBox::from_id_salt(("flatcraft-journal-filter", name))
        .selected_text(shown)
        .width(width)
        .truncate()
        .show_ui(ui, |ui| {
            for (v, n) in choices {
                if ui.selectable_label(v == value, n).clicked() {
                    *value = v.clone();
                }
            }
        });
    super::settings::set_name(ui, &r.response, name);
    card(&r.response, name, hint, None, false);
}

/// A day field named `name` ("From" or "To"), red while its text is not
/// a day.
fn day_field(ui: &mut Ui, t: &Tokens, name: &str, value: &mut String) {
    super::settings::painted_label(ui, name);
    let bad = day(value).is_err();
    let r = ui.add(
        egui::TextEdit::singleline(value)
            .desired_width(DATE_W)
            .text_color_opt(bad.then_some(t.danger)),
    );
    if bad {
        ui.painter().rect_stroke(
            r.rect,
            t.radius,
            egui::Stroke::new(metrics::HAIRLINE, t.danger),
            egui::StrokeKind::Outside,
        );
    }
    super::settings::set_name(ui, &r, name);
    card(&r, name, DATE_CARD, bad.then_some(BAD_DATE_CARD), false);
}

/// `values` paired with the words that name them.
fn pick<T>(words: &[&str], values: Vec<T>) -> Vec<(T, String)> {
    values
        .into_iter()
        .zip(words.iter().map(|w| (*w).to_string()))
        .collect()
}

/// The tool row: search, When (and its days), Machine, Material, How it
/// ended, Rating and Kind, then a line when some of the journal was
/// skipped. It wraps in a small window.
/// The tool row, the Removed toggle and Remove (or Put back) included.
/// Returns whether Remove or Put back was clicked; `picked` says whether a
/// listed row is picked.
fn tool_row(
    ui: &mut Ui,
    t: &Tokens,
    f: &mut Filters,
    machines: &[String],
    materials: &[(String, String)],
    skipped: &[String],
    picked: bool,
) -> bool {
    let mut act = false;
    ui.horizontal_wrapped(|ui| {
        let r = ui.add(
            egui::TextEdit::singleline(&mut f.text)
                .hint_text(SEARCH_NAME)
                .desired_width(SEARCH_W),
        );
        super::settings::set_name(ui, &r, SEARCH_NAME);
        card(&r, SEARCH_NAME, SEARCH_CARD, None, false);
        let when = pick(
            &WHEN_CHOICES,
            vec![
                WhenPick::Any,
                WhenPick::Today,
                WhenPick::ThisWeek,
                WhenPick::ThisMonth,
                WhenPick::ThisYear,
                WhenPick::Dates,
            ],
        );
        combo(
            ui,
            FILTER_WHEN,
            WHEN_CARD,
            WHEN_FILTER_W,
            &mut f.when,
            &when,
        );
        if f.when == WhenPick::Dates {
            day_field(ui, t, FROM, &mut f.from);
            day_field(ui, t, TO, &mut f.to);
        }
        let machines: Vec<(Option<String>, String)> = std::iter::once((None, ANY_MACHINE.into()))
            .chain(machines.iter().map(|m| (Some(m.clone()), m.clone())))
            .collect();
        combo(
            ui,
            FILTER_MACHINE,
            MACHINE_CARD,
            MACHINE_FILTER_W,
            &mut f.machine,
            &machines,
        );
        let materials: Vec<(Option<String>, String)> = std::iter::once((None, ANY_MATERIAL.into()))
            .chain(
                materials
                    .iter()
                    .map(|(id, n)| (Some(id.clone()), n.clone())),
            )
            .collect();
        combo(
            ui,
            FILTER_MATERIAL,
            MATERIAL_CARD,
            MATERIAL_FILTER_W,
            &mut f.material,
            &materials,
        );
        let ends = pick(
            &END_CHOICES,
            vec![
                None,
                Some(EndKind::Done),
                Some(EndKind::Failed),
                Some(EndKind::Stopped),
                Some(EndKind::CancelledAtPlotter),
            ],
        );
        combo(ui, FILTER_END, END_CARD, END_FILTER_W, &mut f.end, &ends);
        let ratings = pick(
            &RATING_CHOICES,
            vec![
                None,
                Some(RatingKind::Rated),
                Some(RatingKind::NotRated),
                Some(RatingKind::Good),
                Some(RatingKind::NotGood),
            ],
        );
        combo(
            ui,
            FILTER_RATING,
            RATING_CARD,
            RATING_FILTER_W,
            &mut f.rating,
            &ratings,
        );
        let kinds = pick(
            &KIND_CHOICES,
            vec![None, Some(Kind::Designs), Some(Kind::Calibration)],
        );
        combo(
            ui,
            FILTER_KIND,
            KIND_CARD,
            KIND_FILTER_W,
            &mut f.kind,
            &kinds,
        );
        let r = ui.add(egui::Button::selectable(f.removed, REMOVED));
        card(&r, REMOVED, REMOVED_CARD, None, false);
        if r.clicked() {
            f.removed = !f.removed;
        }
        let (name, hint) = if f.removed {
            (PUT_BACK, PUT_BACK_CARD)
        } else {
            (REMOVE, REMOVE_CARD)
        };
        let r = ui.add_enabled(picked, egui::Button::new(name));
        card(&r, name, hint, (!picked).then_some(NOTHING_PICKED), false);
        act = r.clicked();
        if !skipped.is_empty() {
            let r = ui.label(RichText::new(PARTLY_READ).color(t.text_dim));
            let what = format!("{PARTLY_READ_LEAD}\n{}", skipped.join("\n"));
            card(&r, PARTLY_READ, &what, None, false);
        }
    });
    act
}

fn row_ui(
    ui: &mut Ui,
    t: &Tokens,
    tex: Option<egui::TextureHandle>,
    e: &CutEntry,
    cols: Cols,
    tz: &jiff::tz::TimeZone,
) {
    // Drawn into the row's own left-to-right space (`pickable_row`).
    {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.allocate_ui_with_layout(
            vec2(THUMB, ROW_H),
            Layout::left_to_right(Align::Center),
            |ui| jobs_window::picture(ui, t, tex),
        );
        cell(ui, WHEN_W, |ui| {
            text(ui, RichText::new(when_text(&e.date, tz)).color(t.text_dim));
        });
        cell(ui, cols.doc, |ui| {
            text(ui, RichText::new(&e.document).color(t.text).strong());
        });
        if let Some(w) = cols.machine {
            cell(ui, w, |ui| {
                text(
                    ui,
                    RichText::new(journal::machine_name(e)).color(t.text_dim),
                );
            });
        }
        if let Some(w) = cols.material {
            cell(ui, w, |ui| {
                text(ui, RichText::new(&e.material).color(t.text_dim));
            });
        }
        cell(ui, END_W, |ui| {
            let kind = journal::end_kind(e);
            let word = end_word(kind);
            match (&e.end, kind) {
                (Some(JobEnd::Failed { reason }), _) => {
                    let r = text(ui, RichText::new(word).color(t.warn_text));
                    card(&r, word, reason, None, false);
                }
                (_, EndKind::CancelledAtPlotter) => {
                    let not_sent = jobs_window::not_sent_of(e);
                    let r = text(ui, RichText::new(word).color(t.text_dim));
                    card(
                        &r,
                        word,
                        &jobs_window::cancelled_card(not_sent),
                        None,
                        false,
                    );
                }
                (_, EndKind::Stopped) => {
                    text(ui, RichText::new(word).color(t.text_dim));
                }
                _ => {
                    text(ui, RichText::new(word).color(t.text));
                }
            }
        });
        cell(ui, RATING_W, |ui| match outcome::rating_word(e) {
            Some(word) => {
                let r = text(ui, RichText::new(word).color(t.text));
                card(&r, word, &outcome::rating_card(e), None, false);
            }
            None => {
                let r = text(ui, RichText::new(jobs_window::NOT_RATED).color(t.text_dim));
                // An entry without its end (0.1.0) shows Done: the card
                // that says it did not finish would contradict that.
                if let Some(why) = outcome::why_not_rated(e).filter(|_| e.end.is_some()) {
                    card(&r, jobs_window::NOT_RATED, why, None, false);
                }
            }
        });
    }
}

/// Draws the window and returns what the person asked for.
fn draw(ctx: &egui::Context, app: &mut FlatCraftApp, tz: &jiff::tz::TimeZone) -> Vec<Do> {
    let mut out = Vec::new();
    let t = app.tokens;
    // Escape closes the window, unless a text field, a menu or a dialog
    // over it has it.
    let others = super::other_modal_open(&app.ui) || app.ui.start_check.open.is_some();
    let st = &mut app.ui.journal;
    let idle = !st.keys_taken && !ctx.egui_wants_keyboard_input() && !egui::Popup::is_any_open(ctx);
    let size = window_size(ctx.content_rect().size());
    let frame = egui::Frame::new()
        .fill(t.panel)
        .stroke(egui::Stroke::new(metrics::HAIRLINE, t.border))
        .corner_radius(t.ribbon_radius * 3)
        .inner_margin(0);
    let modal = egui::Modal::new(egui::Id::unique("flatcraft-journal-window"))
        .frame(frame)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            st.rect = Some(rect);
            let header = Rect::from_min_size(rect.min, vec2(size.x, BAR));
            let body = Rect::from_min_max(pos2(rect.left(), header.bottom()), rect.max);
            let stroke = egui::Stroke::new(metrics::HAIRLINE, t.border);
            ui.painter().hline(rect.x_range(), header.bottom(), stroke);
            ui.painter().text(
                pos2(header.left() + PAD, header.center().y),
                egui::Align2::LEFT_CENTER,
                TITLE,
                metrics::title(),
                t.text,
            );
            let title = ui.interact(
                header,
                egui::Id::unique("flatcraft-journal-title"),
                Sense::hover(),
            );
            title.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, TITLE));
            let x_rect = Rect::from_center_size(
                pos2(
                    header.right() - metrics::CLOSE_INSET - metrics::CLOSE_BUTTON / 2.0,
                    header.center().y,
                ),
                Vec2::splat(metrics::CLOSE_BUTTON),
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(x_rect), |ui| {
                let x = icon_button(
                    ui,
                    Icon::Close,
                    IconLook::Flat,
                    CLOSE_NAME,
                    CLOSE_HINT,
                    None,
                );
                if x.clicked() {
                    out.push(Do::Close);
                }
            });
            let inner = body.shrink2(vec2(PAD, metrics::SPACE_12));
            // The table on the left, the detail area on the right.
            let split = (inner.right() - DETAIL_W).max(inner.left());
            let table = Rect::from_min_max(inner.min, pos2(split, inner.bottom()));
            ui.painter().vline(split, body.y_range(), stroke);
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(table)
                    .layout(Layout::top_down(Align::Min)),
                |ui| {
                    ui.set_clip_rect(table.intersect(ui.clip_rect()));
                    let cols = columns(table.width());
                    let skipped = st
                        .log
                        .as_ref()
                        .map(|l| l.plain_diagnostics.clone())
                        .unwrap_or_default();
                    let picked = st.picked();
                    let was_removed = st.filters.removed;
                    let act = tool_row(
                        ui,
                        &t,
                        &mut st.filters,
                        &st.machines,
                        &st.materials,
                        &skipped,
                        !picked.is_empty(),
                    );
                    if act {
                        out.push(if was_removed {
                            Do::PutBack(picked)
                        } else {
                            Do::Remove(picked)
                        });
                    }
                    if st.filters.removed != was_removed {
                        st.picked.clear();
                        st.anchor = None;
                    }
                    ui.add_space(metrics::SPACE_8);
                    heads(ui, &t, cols, &mut st.filters.sort);
                    let line = ui.cursor().top();
                    ui.painter().hline(table.x_range(), line, stroke);
                    let Some(log) = st.log.clone() else {
                        let say = if st.failed { FAILED_READ } else { LOADING };
                        ui.add_space(metrics::SPACE_8);
                        ui.label(RichText::new(say).color(t.text_dim));
                        return;
                    };
                    if st.shown.is_empty() {
                        let say = match (st.listable, st.filters.removed) {
                            (0, true) => NO_REMOVED,
                            (0, false) => EMPTY,
                            _ => NONE_MATCH,
                        };
                        ui.add_space(metrics::SPACE_8);
                        ui.label(RichText::new(say).color(t.text_dim));
                        return;
                    }
                    // No room between rows, set before `show_rows`: it
                    // counts a row as ROW_H plus this spacing.
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let shown = st.shown.clone();
                    // The list the rows were built from: the toggle may
                    // have changed above, and the rows follow next frame.
                    let built_removed = st.built.as_ref().is_some_and(|b| b.2.removed);
                    let list = listed(&log, built_removed);
                    let ids = st.ids.clone();
                    let order = || ids.clone();
                    let mut area = egui::ScrollArea::vertical()
                        .id_salt("flatcraft-journal-rows")
                        .auto_shrink([false, false]);
                    if let Some(offset) = st.scroll_to.take().and_then(|to| st.offset_for(to)) {
                        area = area.vertical_scroll_offset(offset);
                    }
                    let shown_area = area.show_rows(ui, ROW_H, shown.len(), |ui, range| {
                        for &i in &shown[range.clone()] {
                            let e = &list[i];
                            let tex = st.thumb(ui.ctx(), e);
                            let mut picks = Picks {
                                selected: &mut st.picked,
                                anchor: &mut st.anchor,
                            };
                            ui.push_id(&e.id, |ui| {
                                pickable_row(
                                    ui,
                                    ROW_H,
                                    e.id.clone(),
                                    &mut picks,
                                    &order,
                                    None,
                                    |ui| row_ui(ui, &t, tex, e, cols, tz),
                                );
                            });
                        }
                        st.keep_thumbs_near(range);
                    });
                    st.view = Some((
                        shown_area.state.clamped_offset().y,
                        shown_area.inner_rect.height(),
                    ));
                },
            );
        });
    if idle
        && !others
        && modal.is_top_modal
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        out.push(Do::Close);
    }
    // Up and Down move the pick, unless a text field, a menu or a dialog
    // over the journal has the keys.
    if idle && !others && modal.is_top_modal {
        for (key, down) in [(egui::Key::ArrowUp, false), (egui::Key::ArrowDown, true)] {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key)) {
                st.step_pick(down);
                ctx.request_repaint();
            }
        }
    }
    st.keys_taken = ctx.egui_wants_keyboard_input() || egui::Popup::is_any_open(ctx);
    out
}

// ---------------------------------------------------------------- app

impl FlatCraftApp {
    /// Opens the journal (the jobs list's "Open the journal", Window >
    /// Journal). The jobs list closes: one window at a time.
    pub(crate) fn open_journal(&mut self) {
        self.ui.jobs.close();
        self.ui.journal.show();
    }

    /// Closes the journal. The Undo of its Removes goes with it.
    fn close_journal(&mut self) {
        self.ui.journal.close();
        self.ui
            .toasts
            .retain(|t| !matches!(t.action, Some(ToastAction::RestoreEntries { .. })));
    }

    /// Removes the jobs `ids` from the journal (only the person does
    /// this): a notice says how many and has Undo while the window is
    /// open. A failed write says why; the list stays as it was.
    fn remove_entries(&mut self, ids: Vec<String>) {
        let written = lock(&self.session).remove_cut_entries(&ids);
        match written {
            Ok(()) => {
                self.ui.journal.picked.clear();
                self.ui.journal.anchor = None;
                self.toast(
                    Toast::info(removed(ids.len()))
                        .with_action(ToastAction::RestoreEntries { ids }),
                );
            }
            Err(e) => self.toast(Toast::error(format!("{REMOVE_FAILED}{e}"))),
        }
    }

    /// Puts the removed jobs `ids` back (only the person does this).
    fn put_entries_back(&mut self, ids: Vec<String>) {
        let written = lock(&self.session).restore_cut_entries(&ids);
        match written {
            Ok(()) => {
                self.ui.journal.picked.clear();
                self.ui.journal.anchor = None;
                self.toast(Toast::info(put_back(ids.len())));
            }
            Err(e) => self.toast(Toast::error(format!("{PUT_BACK_FAILED}{e}"))),
        }
    }

    /// Reads the journal again when the session's cut log changed, takes
    /// a read that came in and lists its entries, while the window is
    /// open. Never call it while holding the session lock.
    fn pump_journal(&mut self, ctx: &egui::Context, tz: &jiff::tz::TimeZone) {
        let (log, config_dir, developer) = {
            let s = lock(&self.session);
            (s.cut_log(), s.config_dir.clone(), s.prefs.developer)
        };
        let now = (self.wall_clock)()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|d| jiff::Timestamp::from_second(i64::try_from(d.as_secs()).ok()?).ok())
            .unwrap_or(jiff::Timestamp::UNIX_EPOCH);
        let w = &mut self.ui.journal;
        if !w.read_for.as_ref().is_some_and(|l| Arc::ptr_eq(l, &log)) {
            w.read_for = Some(log);
            w.config_dir = config_dir.clone();
            w.start_read(ctx, config_dir);
        }
        w.take_read();
        w.decodes_left = DECODES_PER_FRAME;
        w.build(developer, now, tz);
    }

    /// Draws the journal while it is open and does what the person asked
    /// for.
    pub(crate) fn journal_window(&mut self, ctx: &egui::Context) {
        if !self.ui.journal.open {
            return;
        }
        let tz = jiff::tz::TimeZone::system();
        self.pump_journal(ctx, &tz);
        let asked = draw(ctx, self, &tz);
        // List again at once when the tool row or a head changed.
        let w = &mut self.ui.journal;
        if let Some((developer, now)) = w.last
            && w.open
        {
            let before = w.ids.clone();
            w.build(developer, now, &tz);
            if w.ids != before {
                ctx.request_repaint();
            }
        }
        for a in asked {
            match a {
                Do::Close => {
                    self.close_journal();
                    ctx.request_repaint();
                    return;
                }
                Do::Remove(ids) => self.remove_entries(ids),
                Do::PutBack(ids) => self.put_entries_back(ids),
            }
            ctx.request_repaint();
        }
    }
}
