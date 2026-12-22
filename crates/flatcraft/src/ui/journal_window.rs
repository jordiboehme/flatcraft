//! The Journal: one window with every job ever sent, from the cut log and
//! its yearly archives ([`cutlog::read_all`]), newest first. A table on
//! the left (thumbnail, When, Document, Machine, Material, How it ended,
//! Rating) and the detail area on the right.
//!
//! Above the table a tool row searches and filters the jobs (the Recipes
//! toggle lists only the recipes, which always sit at the top), and a
//! click on a column head sorts by it. The filters stay while the window is
//! open, also over a new read, and reset when it closes.
//!
//! The detail area keeps a job as a recipe (pin, rename, unpin) and holds
//! its notes: the person adds and removes them here, an agent only adds
//! (`journal.note`), and each note says who wrote it. Each of these goes
//! to the session with the entry as the window loaded it, so a job only in
//! an archive needs no read here.
//!
//! The journal is read on a thread of its own, never on the UI thread:
//! when the window opens and whenever the session's cut log changes (a
//! send, a rating, a Remove, a pin or a note) while it is open. The table says
//! [`LOADING`] until the first read is in, or [`FAILED_READ`] when the
//! read failed; a read that ends after a newer one started is dropped.
//! Row pictures are read and decoded small on a thread, a few in one go,
//! and only those of rows near the visible ones stay held; the mouse on
//! one shows it large ([`job_picture`]). What was read is kept while the window is
//! open and dropped when it closes.
//!
//! It opens from the Jobs bar's "Open the journal" and from Window >
//! Journal, and counts as a dialog for the document's keys and the menus.
//! Escape closes it when no other dialog, text field or menu has the
//! keys. Test machine jobs show only with the Developer switch on.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use egui::{Align, Layout, Rect, RichText, Sense, Ui, Vec2, pos2, vec2};
use flatcraft_engine::cutlog::{self, CutEntry, CutLog, JobEnd};
use flatcraft_engine::journal::{self, EndKind, Filter, Kind, RatingKind, Sort, SortBy, When};

use super::groups::card;
use super::icons::Icon;
use super::job_picture::{self, OnePicture, Picture, RowPictures, Shows};
use super::jobs;
use super::metrics;
use super::outcome;
use super::picks::{Picks, pickable_row_with};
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
/// The accessible names of the sort mark: the sorted column's chevron.
pub const SORTED_DOWN: &str = "Sorted descending";
pub const SORTED_UP: &str = "Sorted ascending";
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
pub const REMOVE_CARD: &str = "Takes the picked jobs out of the journal and out of Jobs. Their ratings stop counting for your settings. FlatCraft also deletes the data to run them again, for good. Undo, in the notice that follows while the journal is open, and Put back bring the jobs back, but not that data.";
/// Why Remove and Put back are dimmed.
pub const NOTHING_PICKED: &str = "Pick one or more jobs first: click a row, Shift-click for a range, Cmd-click or Ctrl-click to add one.";
/// The toggle that lists the removed jobs, and its card.
pub const REMOVED: &str = "Show removed";
pub const REMOVED_CARD: &str = "Shows the jobs you removed from the journal, so you can put one back. Their ratings do not count for your settings while they are removed.";
/// The button that brings the picked removed jobs back, and its card.
pub const PUT_BACK: &str = "Put back";
pub const PUT_BACK_CARD: &str = "Brings the picked jobs back into the journal and into Jobs, with their settings and ratings. The data to run them again was deleted when you removed them and stays gone.";
/// Why the detail area's actions are dimmed for a removed job (Task 11).
pub const REMOVED_WHY: &str = "This job is removed. Put it back first.";
/// What the table says when the Show removed toggle is on and no job is
/// removed.
pub const NO_REMOVED: &str =
    "Nothing removed. A job you remove waits here, so you can put it back.";
/// The start of the error toast of a Remove that could not be written.
pub const REMOVE_FAILED: &str = "Could not remove the jobs: ";
/// The start of the error toast of a Put back (or an Undo) that could
/// not be written.
pub const PUT_BACK_FAILED: &str = "Could not put the jobs back: ";

/// The notice after a Remove: "Removed 2 jobs from the journal."
/// "Show the file" in the detail area.
pub const SHOW_FILE: &str = "Show the file";
pub const SHOW_FILE_CARD: &str =
    "Opens the folder of the project file this job was sent from, with the file selected.";
/// "Open the file" in the detail area.
pub const OPEN_FILE: &str = "Open the file";
pub const OPEN_FILE_CARD: &str =
    "Opens the project file this job was sent from as a document, so you can cut it again.";
/// Why Show and Open are dimmed: the file is gone.
pub const GONE: &str = "The file is not there any more.";
/// Why Show and Open are dimmed: the job had no file.
pub const NO_FILE: &str =
    "This job was sent from a document that was never saved, so there is no file to show.";
/// The line of a job sent with changes that were not saved.
pub const UNSAVED_CHANGES: &str = "Sent with unsaved changes: the file may differ.";
/// "Use these settings" in the detail area.
pub const USE: &str = "Use these settings";
pub const USE_CARD: &str = "Puts this job's material and passes on the open document, step by step, and speed and force where FlatCraft sent them, as one change you can undo. Use it to cut the same thing again the same way.";
/// Why Use these settings is dimmed on Home.
pub const NO_DOC: &str = "Open a document first: the settings go onto the document that is open.";
/// Why Use these settings is dimmed in Jobs, which does not show the
/// document.
pub const NOT_SHOWN: &str =
    "Use these settings works on the document in Layout or Prepare. Go to one of them first.";

/// Why Use these settings is dimmed in a workspace that does not show
/// the document, or `None` where it shows.
fn away_why(w: super::Workspace) -> Option<&'static str> {
    w.away_why(NO_DOC, NOT_SHOWN)
}
/// The detail area with no job picked.
pub const NONE_PICKED: &str = "Pick a job to see how it was made and to make it again.";
/// The card of a "-" in the step table of an HPGL job.
pub const NOT_SENT: &str = "Set on the cutter's panel. FlatCraft did not send it.";
/// Why a job FlatCraft 0.1.0 logged (no `end`) cannot be rated.
pub const OLD_NOT_RATED: &str = "FlatCraft 0.1.0 did not write down how this job ended, so it cannot be rated. Use these settings still works.";
/// Added to the Use toast's detail when a step gets a new material and
/// something was left out: `steps.apply` starts such a step from the new
/// material's values.
pub const NEW_MATERIAL_VALUES: &str =
    "Steps with a new material start from that material's own values.";

/// The toggle that lists only the recipes, and its card.
pub const RECIPES: &str = "Recipes";
pub const RECIPES_CARD: &str = "Shows only your recipes: the jobs you kept to make again. Recipes always sit at the top of the list.";
/// The detail's Recipe section: its title, the name field and the
/// buttons with their cards.
pub const RECIPE: &str = "Recipe";
pub const RECIPE_CARD: &str = "A recipe is a job you keep to make again. It sits at the top of the journal and on Home under Make it again. Give it a name you will know.";
pub const RECIPE_NAME: &str = "Recipe name";
pub const RECIPE_NAME_CARD: &str =
    "The name the recipe shows in the journal and on Home. It starts as the document's name.";
pub const KEEP: &str = "Keep as a recipe";
pub const KEEP_CARD: &str = "Pins this job as a recipe, so it sits at the top of the journal and on Home under Make it again. One click there opens the file and puts these settings back.";
pub const RENAME: &str = "Rename";
pub const RENAME_CARD: &str = "Gives the recipe the name in the field.";
/// Why Rename is dimmed: the field holds the recipe's name already.
pub const SAME_NAME_WHY: &str = "Type a new name first.";
pub const UNPIN: &str = "Stop keeping it";
pub const UNPIN_CARD: &str =
    "Takes the pin off. The job stays in the journal, only the recipe goes.";
/// Why Keep and Rename are dimmed: the field is empty.
pub const NO_NAME_WHY: &str = "Type a name first.";
/// The detail's Notes section: its title (and the card of each note),
/// the Remove of a note, the new note's field and Add.
pub const NOTES: &str = "Notes";
pub const NOTES_CARD: &str =
    "Your notes on this job, and the ones an agent added when you told it something. Newest last.";
pub const REMOVE_NOTE: &str = "Remove";
pub const REMOVE_NOTE_CARD: &str = "Removes this note. Agents can never remove one.";
pub const NEW_NOTE: &str = "New note";
pub const NEW_NOTE_CARD: &str =
    "A few words to keep with this job: the roll, the room, what to change next time.";
pub const ADD_NOTE: &str = "Add a note";
pub const ADD_NOTE_CARD: &str =
    "Keeps your words with this job in the journal. Agents can add notes too, when you tell them.";
/// Why Add a note is dimmed: the field is empty.
pub const NO_WORDS_WHY: &str = "Write a few words first.";

/// The caption under a recipe's name in its row: "Recipe of Fox".
pub fn recipe_of(document: &str) -> String {
    format!("Recipe of {document}")
}

/// The accessible name of the Remove of the note `i` (1-based): "Remove
/// note 2".
pub fn remove_note_name(i: usize) -> String {
    format!("Remove note {i}")
}

/// The line of a note: "Fri 18 Dec 2026, 13:05 (you): the vinyl lifted",
/// in the local time zone.
pub fn note_line(n: &cutlog::JournalNote) -> String {
    note_line_in(n, &jiff::tz::TimeZone::system())
}

/// [`note_line`] in the time zone `tz`.
pub fn note_line_in(n: &cutlog::JournalNote, tz: &jiff::tz::TimeZone) -> String {
    let by = match n.by {
        cutlog::NoteBy::You => "you",
        cutlog::NoteBy::Agent => "agent",
    };
    format!("{} ({by}): {}", sent_text(&n.at, tz), n.text)
}

/// The detail area's lines and sections.
pub const SENT: &str = "Sent";
pub const PLOTTER: &str = "Plotter";
pub const MACHINE: &str = "Machine";
pub const MAT: &str = "Mat";
pub const HOW_IT_ENDED: &str = "How it ended";
pub const RATING: &str = "Rating";

/// The heads of the detail's step table.
pub const STEP_HEADS: [&str; 7] = [
    "Step", "Tool", "Material", "Blade", "Speed", "Force", "Passes",
];
/// The cards of [`STEP_HEADS`].
const STEP_HEAD_CARDS: [&str; 7] = [
    "The step's name in the document. Steps cut one after the other.",
    "Blade cuts, pen draws.",
    "The material the step was set to.",
    "The blade depth: the number the blade cap was turned to. Empty when FlatCraft did not know it.",
    "How fast the plotter moved.",
    "How hard the blade or the pen pressed. A force ladder cuts a row of squares, each a little harder.",
    "How many times the plotter went over each line.",
];

/// "{n} jobs picked. Pick one to see how it was made."
pub fn many_picked(n: usize) -> String {
    format!("{n} jobs picked. Pick one to see how it was made.")
}

/// The toast after Use these settings.
pub fn used(document: &str) -> String {
    format!("Used the settings of {document}.")
}

/// Why Use these settings is dimmed when nothing of the job fits.
pub fn nothing_to_use(left_out: &[String]) -> String {
    format!(
        "None of this job's settings fit the open document. Left out: {}.",
        left_out.join(", ")
    )
}

/// The local date and time a job was sent, like "Fri 18 Dec 2026,
/// 13:05"; a text that is not a time shows as it is.
pub fn sent_text(date: &str, tz: &jiff::tz::TimeZone) -> String {
    date.parse::<jiff::Timestamp>()
        .map_or_else(|_| date.to_string(), |ts| sent_at(ts, tz))
}

/// [`sent_text`] of the time `ts`.
pub fn sent_at(ts: jiff::Timestamp, tz: &jiff::tz::TimeZone) -> String {
    tz.to_datetime(ts)
        .strftime("%a %-d %b %Y, %H:%M")
        .to_string()
}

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
/// The height of a row.
const ROW_H: f32 = jobs::ROW_H;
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
    /// The Show removed toggle: list the removed jobs in place of the others.
    removed: bool,
    /// The Recipes toggle: list only the recipes.
    recipes: bool,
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
            recipes_only: self.recipes,
        }
    }
}

// ---------------------------------------------------------------- state

/// The entries the table lists from: the removed ones while the Show removed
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
/// Whether a job's file is there (tests and the screenshots put their own
/// in place of `Path::exists`).
pub type FileCheck = Arc<dyn Fn(&Path) -> bool + Send + Sync>;

/// The Journal's state in the window.
pub struct JournalWindow {
    pub open: bool,
    /// Where the window was drawn last frame.
    pub rect: Option<Rect>,
    /// At the end of the last frame a text field or a menu had the keys:
    /// that Escape was theirs.
    keys_taken: bool,
    reader: Reader,
    /// Whether a job's file exists.
    file_check: FileCheck,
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
    /// The thumbnails of the rows, by entry id.
    thumbs: RowPictures,
    /// The large picture of the thumbnail the mouse rests on.
    large: OnePicture,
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
    /// Where the detail area was drawn last frame.
    pub detail: Option<Rect>,
    /// The picked entry whose file was looked at, and whether it is there:
    /// looked at once per pick.
    there: Option<(String, bool)>,
    /// Why Use these settings is dimmed (`None`: it is not), worked out
    /// for (entry id, document id, document revision).
    use_why: Option<(UseKey, Option<String>)>,
    /// The detail's text fields.
    edits: Edits,
}

/// The detail's text fields, for the picked entry they were filled for:
/// the recipe name starts as the recipe's name (else the document's), the
/// new note empty. A new pick fills them again; a new read does not.
#[derive(Debug, Clone, Default)]
struct Edits {
    id: Option<String>,
    recipe: String,
    note: String,
}

/// What [`JournalWindow::use_why`] was worked out for.
type UseKey = (String, u64, u64);

/// What putting a job's settings on the open document came to
/// ([`FlatCraftApp::apply_entry`]).
pub(crate) enum Applied {
    /// Done, as one undo step; `detail` names what was left out.
    Done { detail: Option<String> },
    /// Nothing changed: why (the steps do not match, or nothing fits).
    Refused(String),
    /// `steps.apply` failed; a toast said why already.
    Failed,
}

impl Default for JournalWindow {
    fn default() -> Self {
        JournalWindow {
            open: false,
            rect: None,
            keys_taken: false,
            reader: Arc::new(cutlog::read_all),
            file_check: Arc::new(|p| p.exists()),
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
            thumbs: RowPictures::default(),
            large: OnePicture::new(Shows::Design, job_picture::HOVER_PX),
            failed: false,
            picked: BTreeSet::new(),
            anchor: None,
            scroll_to: None,
            view: None,
            detail: None,
            there: None,
            use_why: None,
            edits: Edits::default(),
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

    /// Lists only the recipes (Home's "All recipes").
    pub(crate) fn only_recipes(&mut self) {
        self.filters.recipes = true;
    }

    /// Reads the journal with `reader` in place of [`cutlog::read_all`]
    /// (tests).
    #[doc(hidden)]
    pub fn with_reader(mut self, f: Reader) -> Self {
        self.reader = f;
        self
    }

    /// Asks `f` whether a job's file is there, in place of `Path::exists`
    /// (tests and the screenshots).
    #[doc(hidden)]
    pub fn with_file_check(mut self, f: FileCheck) -> Self {
        self.file_check = f;
        self
    }

    /// Reads the pictures of the jobs with `f` in place of the disk
    /// (tests).
    #[doc(hidden)]
    pub fn with_picture_reader(mut self, f: job_picture::Reader) -> Self {
        self.thumbs.reader = Arc::clone(&f);
        self.large.reader = f;
        self
    }

    /// Closes the window and drops what was read.
    pub(crate) fn close(&mut self) {
        let pictures = Arc::clone(&self.thumbs.reader);
        let reader = Arc::clone(&self.reader);
        let file_check = Arc::clone(&self.file_check);
        *self = JournalWindow::default()
            .with_reader(reader)
            .with_file_check(file_check)
            .with_picture_reader(pictures);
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

    /// The entry `id` is a removed one.
    fn is_removed(&self, id: &str) -> bool {
        self.log
            .as_ref()
            .is_some_and(|l| l.removed_entries.iter().any(|e| e.id == id))
    }

    /// The one picked entry's id, when exactly one is picked.
    fn one_picked(&self) -> Option<String> {
        match self.picked().as_slice() {
            [id] => Some(id.clone()),
            _ => None,
        }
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
            // Only the Show removed toggle changed: the picked machine and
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
        self.thumbs.retain(|k| ids.contains(k));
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
        self.thumbs.retain(|k| near.contains(k));
    }

    /// How many row pictures are held (tests).
    #[doc(hidden)]
    pub fn thumbs_held(&self) -> usize {
        self.thumbs.count()
    }

    /// The size in pixels of the held picture of the row `id` (tests).
    #[doc(hidden)]
    pub fn thumb_size(&self, id: &str) -> Option<[usize; 2]> {
        self.thumbs.size(id)
    }

    /// The large picture held: the file it is of and its size in pixels
    /// (tests).
    #[doc(hidden)]
    pub fn large_held(&self) -> Option<(&str, [usize; 2])> {
        self.large.held()
    }

    /// Takes the pictures that came in.
    pub(crate) fn take_pictures(&mut self, ctx: &egui::Context) {
        self.thumbs.take(ctx);
        self.large.take(ctx);
    }

    /// Pictures are being read.
    pub fn reads_pictures(&self) -> bool {
        self.thumbs.busy() || self.large.busy()
    }
}

// ---------------------------------------------------------------- texts of a row

/// The local date and time of a cut log time in the list, like "18 Dec
/// 2026, 14:05" ([`sent_text`] without the weekday); a text that is not
/// a time shows as it is.
pub fn list_when(date: &str, tz: &jiff::tz::TimeZone) -> String {
    date.parse::<jiff::Timestamp>().map_or_else(
        |_| date.to_string(),
        |ts| tz.to_datetime(ts).strftime("%-d %b %Y, %H:%M").to_string(),
    )
}

/// How the job ended, in the words of Jobs.
fn end_word(kind: EndKind) -> &'static str {
    match kind {
        EndKind::Done => jobs::DONE,
        EndKind::Failed => jobs::FAILED,
        EndKind::Stopped => jobs::STOPPED,
        EndKind::CancelledAtPlotter => jobs::CANCELLED_AT_PLOTTER,
    }
}

/// How `e` ended for its cell and the detail: the word, its ink and its
/// card (a failure's reason, what a cancel on the plotter left). The ink
/// is for the panel; on the selection fill the cell draws in `text`.
fn end_of(e: &CutEntry, t: &Tokens) -> (&'static str, egui::Color32, Option<String>) {
    let kind = journal::end_kind(e);
    let word = end_word(kind);
    match (&e.end, kind) {
        (Some(JobEnd::Failed { reason }), _) => (word, t.warn_text, Some(reason.clone())),
        (_, EndKind::CancelledAtPlotter) => (
            word,
            t.text_dim,
            Some(jobs::cancelled_card(jobs::not_sent_of(e))),
        ),
        (_, EndKind::Stopped) => (word, t.text_dim, None),
        _ => (word, t.text, None),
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
    /// Show this project file in the file manager.
    Reveal(PathBuf),
    /// Open this project file as a document.
    OpenFile(PathBuf),
    /// "Make it again" of the loaded recipe with this id.
    MakeAgain(String),
    /// "How did it go?" for the loaded entry with this id.
    Rate(String),
    /// Put the settings of the loaded entry with this id on the open
    /// document.
    Use(String),
    /// Keep the loaded entry `id` as a recipe named `name`, or rename it.
    Pin {
        id: String,
        name: String,
    },
    /// Take the pin off the loaded entry with this id.
    Unpin(String),
    /// Add the note `text` to the loaded entry `id`.
    AddNote {
        id: String,
        text: String,
    },
    /// Remove the note `note` of the loaded entry `id`.
    RemoveNote {
        id: String,
        note: String,
    },
}

/// A cell of `w` points in a row: it keeps its whole width whatever its
/// content, so the heads and the cells of every row line up. Its content starts [`GAP`] in.
fn cell<R>(ui: &mut Ui, w: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.allocate_ui_with_layout(vec2(w, ROW_H), Layout::left_to_right(Align::Center), |ui| {
        ui.set_width(w);
        ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
        ui.add_space(GAP);
        add(ui)
    })
    .inner
}

/// A text in a cell, cut short with "..." when it is too long.
fn text(ui: &mut Ui, text: RichText) -> egui::Response {
    // Not selectable: a click goes to the row and picks it.
    ui.add(egui::Label::new(text).selectable(false).truncate())
}

/// The column heads: a click sorts by the column, a second click turns
/// the order around. The sorted column shows a chevron, down (newest or
/// Z first) or the same chevron upside down (ascending).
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
                    sort_mark(ui, t, sort.descending);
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

/// The chevron of the sorted column: Lucide's chevron-down, small and
/// dimmed, drawn upside down for ascending.
fn sort_mark(ui: &mut Ui, t: &Tokens, descending: bool) {
    let tex = super::icons::texture_colored(
        ui.ctx(),
        super::icons::Icon::ChevronDown,
        metrics::ICON_SMALL,
        t.text_dim,
    );
    let uv = if descending {
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))
    } else {
        Rect::from_min_max(pos2(0.0, 1.0), pos2(1.0, 0.0))
    };
    let name = if descending { SORTED_DOWN } else { SORTED_UP };
    let r = ui.add(
        egui::Image::from_texture(egui::load::SizedTexture::new(
            tex.id(),
            Vec2::splat(metrics::ICON_SMALL),
        ))
        .uv(uv),
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, name));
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

/// The tool row: search, the Recipes toggle, When (and its days),
/// Machine, Material, How it ended, Rating and Kind, the Show removed toggle and Remove (or Put back),
/// then a line when some of the journal was skipped. It wraps in a small
/// window. `picked` says whether a listed row is picked; returns whether
/// Remove or Put back was clicked.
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
        // Framed also while off.
        let r = ui.add(egui::Button::new(RECIPES).selected(f.recipes));
        card(&r, RECIPES, RECIPES_CARD, None, false);
        if r.clicked() {
            f.recipes = !f.recipes;
        }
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
        let r = ui.add(egui::Button::new(REMOVED).selected(f.removed));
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
            // One piece: in a wrapped row it starts a line of its own
            // rather than break across two.
            let r = ui.add(egui::Label::new(RichText::new(PARTLY_READ).color(t.text_dim)).extend());
            let what = format!("{PARTLY_READ_LEAD}\n{}", skipped.join("\n"));
            card(&r, PARTLY_READ, &what, None, false);
        }
    });
    act
}

/// One row of the list. A `picked` row stands on the selection fill:
/// its dimmed and amber texts draw in `text` there, so they keep 4.5:1.
/// The mouse on its `picture` shows it large, read into `large`.
#[expect(clippy::too_many_arguments, reason = "the parts of a row")]
fn row_ui(
    ui: &mut Ui,
    t: &Tokens,
    (picture, large): (Option<Picture>, &mut OnePicture),
    config_dir: &Path,
    e: &CutEntry,
    cols: Cols,
    tz: &jiff::tz::TimeZone,
    picked: bool,
) {
    let dim = if picked { t.text } else { t.text_dim };
    // Drawn into the row's own left-to-right space (`pickable_row`).
    {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.allocate_ui_with_layout(
            vec2(THUMB, ROW_H),
            Layout::left_to_right(Align::Center),
            |ui| {
                let r = jobs::picture(ui, t, picture.as_ref(), &e.document);
                if let (Some(small), Some(file)) = (&picture, cutlog::thumbnail_path(config_dir, e))
                {
                    let row = Rect::from_center_size(r.rect.center(), vec2(THUMB, ROW_H));
                    let key = file.to_string_lossy().into_owned();
                    let source = || job_picture::Source::File(file);
                    let large = (large, key.as_str());
                    job_picture::hover_card(&r, row, large, small, source, &e.document, t);
                }
            },
        );
        cell(ui, WHEN_W, |ui| {
            text(ui, RichText::new(list_when(&e.date, tz)).color(dim));
        });
        cell(ui, cols.doc, |ui| match &e.recipe {
            Some(name) => recipe_cell(ui, t, name, &e.document, dim),
            None => {
                text(ui, RichText::new(&e.document).color(t.text).strong());
            }
        });
        if let Some(w) = cols.machine {
            cell(ui, w, |ui| {
                text(ui, RichText::new(journal::machine_name(e)).color(dim));
            });
        }
        if let Some(w) = cols.material {
            cell(ui, w, |ui| {
                text(ui, RichText::new(&e.material).color(dim));
            });
        }
        cell(ui, END_W, |ui| {
            let (word, ink, what) = end_of(e, t);
            let ink = if picked { t.text } else { ink };
            let r = text(ui, RichText::new(word).color(ink));
            if let Some(what) = what {
                card(&r, word, &what, None, false);
            }
        });
        cell(ui, RATING_W, |ui| match outcome::rating_word(e) {
            Some(word) => {
                let r = text(ui, RichText::new(word).color(t.text));
                card(&r, word, &outcome::rating_card(e), None, false);
            }
            None => {
                let r = text(ui, RichText::new(jobs::NOT_RATED).color(dim));
                // An entry without its end (0.1.0) shows Done: its card
                // says why 0.1.0 jobs are not rated, not that it did not
                // finish.
                if let Some(why) = not_rated_why(e) {
                    card(&r, jobs::NOT_RATED, why, None, false);
                }
            }
        });
    }
}

/// The Document cell of a recipe: its name, and under it "Recipe of
/// {document}", the two lines centred in the row; the second in `dim`.
fn recipe_cell(ui: &mut Ui, t: &Tokens, name: &str, document: &str, dim: egui::Color32) {
    let lines =
        metrics::line_height(ui, &metrics::body()) + metrics::line_height(ui, &metrics::caption());
    let room = ((ui.available_height() - lines) / 2.0).max(0.0);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(room);
        text(ui, RichText::new(name).color(t.text).strong());
        text(
            ui,
            RichText::new(recipe_of(document))
                .font(metrics::caption())
                .color(dim),
        );
    });
}

/// A text button of the detail area with its card, dimmed with `why`;
/// returns whether it was clicked.
fn button(ui: &mut Ui, label: &str, hint: &str, why: Option<&str>) -> bool {
    let r = ui.add_enabled(why.is_none(), egui::Button::new(label));
    in_view_on_focus(&r);
    card(&r, label, hint, why, false);
    r.clicked()
}

/// The detail area scrolls: a control that Tab reaches below or above
/// what shows scrolls into view.
fn in_view_on_focus(r: &egui::Response) {
    if r.gained_focus() {
        r.scroll_to_me(None);
    }
}

/// A section's title in the detail area.
fn section(ui: &mut Ui, t: &Tokens, title: &str) -> egui::Response {
    ui.add_space(metrics::SPACE_12);
    ui.label(
        RichText::new(title)
            .font(metrics::section_title())
            .color(t.text),
    )
}

/// A cell of the step table.
enum Cell {
    Text(String),
    /// "-": the cutter's panel set it, FlatCraft sent none ([`NOT_SENT`]).
    NotSent,
    /// A value with its own card.
    Sent(String, &'static str),
    /// A material with no name in the journal or the database: the id
    /// only in the card.
    Unknown(String),
}

/// The names the material database gives to the picked job's material ids.
type Names = std::collections::HashMap<String, String>;

/// Card of an HPGL job's Speed value.
pub const VS_CARD: &str = "The VS speed this job sent, in the cutter's own unit.";
/// Shown for a step whose material has no name anywhere.
pub const UNKNOWN_MATERIAL: &str = "Unknown material";

/// The database names of the picked job's steps that have none of their
/// own, by material id.
fn material_names(app: &FlatCraftApp) -> Names {
    let w = &app.ui.journal;
    let mut names = Names::new();
    let picked = w.picked();
    let [id] = picked.as_slice() else {
        return names;
    };
    let Some(e) = w.loaded(id) else {
        return names;
    };
    let ids: Vec<String> = journal::logged_steps(e)
        .into_iter()
        .filter(|st| st.material.is_empty() && !st.material_id.is_empty())
        .map(|st| st.material_id)
        .collect();
    if ids.is_empty() {
        return names;
    }
    let s = lock(&app.session);
    for id in ids {
        if let Some(m) = s.materials.data.material_ref(&id) {
            names.insert(id, m.display_name());
        }
    }
    names
}

/// The cells of a logged step, in the order of [`STEP_HEADS`]. An HPGL
/// job shows what it sent: the VS as the speed (else "-"), and "-" for
/// the force; never the material's values.
fn step_cells(e: &CutEntry, st: &cutlog::LoggedStep, names: &Names) -> [Cell; 7] {
    let hpgl = e.language == cutlog::CutLanguage::Hpgl;
    let speed = match (hpgl, e.hpgl_speed) {
        (true, Some(vs)) => Cell::Sent(vs.to_string(), VS_CARD),
        (true, None) => Cell::NotSent,
        (false, _) => Cell::Text(st.speed.to_string()),
    };
    let force = match (hpgl, st.ladder) {
        (true, _) => Cell::NotSent,
        (false, Some(l)) => {
            let top = l.forces().last().copied().unwrap_or(l.start_force);
            Cell::Text(format!("Force ladder {} to {top}", l.start_force))
        }
        (false, None) => Cell::Text(st.force.to_string()),
    };
    [
        Cell::Text(st.name.clone()),
        Cell::Text(
            match st.tool {
                flatcraft_core::document::Tool::Blade => "Blade",
                flatcraft_core::document::Tool::Pen => "Pen",
            }
            .into(),
        ),
        if !st.material.is_empty() {
            Cell::Text(st.material.clone())
        } else if let Some(name) = names.get(&st.material_id) {
            Cell::Text(name.clone())
        } else if st.material_id.is_empty() {
            // Nothing to name and no id to show: an empty cell, no card.
            Cell::Text(String::new())
        } else {
            Cell::Unknown(st.material_id.clone())
        },
        // No blade depth: "-" like the other cells without a value.
        Cell::Text(
            st.blade_depth
                .map_or_else(|| "-".to_string(), |d| d.to_string()),
        ),
        speed,
        force,
        Cell::Text(st.passes.to_string()),
    ]
}

/// The step table of `e`, turned on its side for the narrow detail area:
/// one line per head ([`STEP_HEADS`]), one column per step, a force
/// ladder once with its forces. It scrolls sideways when the steps do
/// not fit.
fn step_table(ui: &mut Ui, t: &Tokens, e: &CutEntry, names: &Names) {
    let steps: Vec<[Cell; 7]> = journal::logged_steps(e)
        .iter()
        .map(|st| step_cells(e, st, names))
        .collect();
    egui::Grid::new("flatcraft-journal-steps")
        .num_columns(steps.len() + 1)
        .spacing(vec2(metrics::SPACE_12, metrics::SPACE_4))
        .show(ui, |ui| {
            for (i, (head, hint)) in STEP_HEADS.iter().zip(STEP_HEAD_CARDS).enumerate() {
                let r = ui.label(RichText::new(*head).color(t.text_dim));
                card(&r, head, hint, None, false);
                for cells in &steps {
                    match &cells[i] {
                        Cell::Text(s) => {
                            let text = RichText::new(s).color(t.text);
                            ui.label(if i == 0 { text.strong() } else { text });
                        }
                        Cell::Sent(s, why) => {
                            let r = ui.label(RichText::new(s).color(t.text));
                            card(&r, head, why, None, false);
                        }
                        Cell::Unknown(id) => {
                            let r = ui.label(RichText::new(UNKNOWN_MATERIAL).color(t.text_dim));
                            let why =
                                format!("FlatCraft has no name for this material (id: {id}).");
                            card(&r, UNKNOWN_MATERIAL, &why, None, false);
                        }
                        Cell::NotSent => {
                            let r = ui.label(RichText::new("-").color(t.text_dim));
                            card(&r, head, NOT_SENT, None, false);
                        }
                    }
                }
                ui.end_row();
            }
        });
}

/// `e` was logged by FlatCraft 0.1.0: it has no end, which 0.1.0 wrote
/// only for a send that finished, so it shows Done but cannot be rated.
fn logged_by_0_1_0(e: &CutEntry) -> bool {
    e.end.is_none() && outcome::why_not_rated(e) == Some(cutlog::NOT_DONE_NOT_RATED)
}

/// Why `e` is not rated, for its "Not rated": [`OLD_NOT_RATED`] for a
/// 0.1.0 job, else [`outcome::why_not_rated`].
fn not_rated_why(e: &CutEntry) -> Option<&'static str> {
    if logged_by_0_1_0(e) {
        Some(OLD_NOT_RATED)
    } else {
        outcome::why_not_rated(e)
    }
}

/// The rating of `e`: each rated step and the note, else "Not rated"
/// with why, and Rate... when it can be rated. A removed job and one
/// FlatCraft 0.1.0 logged keep Rate... visible, dimmed.
fn rating_ui(ui: &mut Ui, t: &Tokens, e: &CutEntry, removed: bool, out: &mut Vec<Do>) {
    if let Some(r) = &e.rating {
        for (i, res) in &r.steps {
            let name = match e.steps.get(*i as usize) {
                Some(st) if st.ladder.is_some() => format!("Force {}", st.force),
                Some(st) => st.name.clone(),
                None => format!("Step {}", i + 1),
            };
            ui.label(format!("{name}: {}", outcome::result_name(*res)));
        }
        if !r.note.is_empty() {
            ui.add(egui::Label::new(format!("Note: {}", r.note)).wrap());
        }
        return;
    }
    let old = logged_by_0_1_0(e);
    let r = ui.label(RichText::new(jobs::NOT_RATED).color(t.text_dim));
    if let Some(why) = not_rated_why(e) {
        card(&r, jobs::NOT_RATED, why, None, false);
    }
    if outcome::can_rate(e) || old {
        let why = if removed {
            Some(REMOVED_WHY)
        } else if old {
            Some(OLD_NOT_RATED)
        } else {
            None
        };
        if button(ui, jobs::RATE, jobs::RATE_HINT, why) {
            out.push(Do::Rate(e.id.clone()));
        }
    }
}

/// A one-line text field named `name` with its card, dimmed with `why`,
/// as wide as the detail area; at most `limit` characters.
fn detail_field(
    ui: &mut Ui,
    value: &mut String,
    name: &str,
    hint: &str,
    limit: usize,
    why: Option<&str>,
) {
    let r = ui.add_enabled(
        why.is_none(),
        egui::TextEdit::singleline(value)
            .hint_text(name)
            .char_limit(limit)
            .desired_width(ui.available_width()),
    );
    in_view_on_focus(&r);
    super::settings::set_name(ui, &r, name);
    card(&r, name, hint, why, false);
}

/// The Recipe section of `e`: the name field, then Keep as a recipe, or
/// Make it again, Rename and Stop keeping it. All dimmed for a removed
/// job; Make it again also when the file is gone or there was none
/// (`file_why`).
fn recipe_ui(
    ui: &mut Ui,
    e: &CutEntry,
    removed: bool,
    file_why: Option<&str>,
    edits: &mut Edits,
    out: &mut Vec<Do>,
) {
    let gone = removed.then_some(REMOVED_WHY);
    detail_field(
        ui,
        &mut edits.recipe,
        RECIPE_NAME,
        RECIPE_NAME_CARD,
        flatcraft_engine::session::MAX_RECIPE_NAME_CHARS,
        gone,
    );
    let typed = edits.recipe.trim().to_string();
    let no_name = typed.is_empty().then_some(NO_NAME_WHY);
    ui.add_space(metrics::SPACE_4);
    ui.horizontal_wrapped(|ui| match &e.recipe {
        None => {
            if button(ui, KEEP, KEEP_CARD, gone.or(no_name)) {
                out.push(Do::Pin {
                    id: e.id.clone(),
                    name: typed.clone(),
                });
            }
        }
        Some(current) => {
            if button(
                ui,
                super::recipes::MAKE_AGAIN,
                super::recipes::MAKE_AGAIN_CARD,
                gone.or(file_why),
            ) {
                out.push(Do::MakeAgain(e.id.clone()));
            }
            let same = (typed == *current).then_some(SAME_NAME_WHY);
            if button(ui, RENAME, RENAME_CARD, gone.or(no_name).or(same)) {
                out.push(Do::Pin {
                    id: e.id.clone(),
                    name: typed.clone(),
                });
            }
            if button(ui, UNPIN, UNPIN_CARD, gone) {
                out.push(Do::Unpin(e.id.clone()));
            }
        }
    });
}

/// The Notes section of `e`: one line per note, oldest first, each with
/// its Remove; then the new note's field and Add a note. All dimmed for a
/// removed job; Add a note also at the most notes a job takes.
fn notes_ui(
    ui: &mut Ui,
    t: &Tokens,
    e: &CutEntry,
    removed: bool,
    tz: &jiff::tz::TimeZone,
    edits: &mut Edits,
    out: &mut Vec<Do>,
) {
    let gone = removed.then_some(REMOVED_WHY);
    ui.add_space(metrics::SPACE_12);
    let r = ui.label(
        RichText::new(NOTES)
            .font(metrics::section_title())
            .color(t.text),
    );
    card(&r, NOTES, NOTES_CARD, None, false);
    for (i, n) in e.notes.iter().enumerate() {
        let row = ui.horizontal_top(|ui| {
            // The note wraps in what is left beside its trash button,
            // which stands at the right.
            let text_w =
                (ui.available_width() - metrics::ICON_BUTTON - ui.spacing().item_spacing.x)
                    .max(metrics::LABEL_MIN);
            ui.allocate_ui_with_layout(vec2(text_w, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(text_w);
                let line = note_line_in(n, tz);
                let r = ui.add(egui::Label::new(RichText::new(&line).color(t.text)).wrap());
                card(&r, NOTES, NOTES_CARD, None, false);
            });
            let b = ui
                .with_layout(Layout::right_to_left(Align::Min), |ui| {
                    super::small_icon_button(
                        ui,
                        super::icons::Icon::Delete,
                        super::IconLook::Boxed,
                        REMOVE_NOTE,
                        REMOVE_NOTE_CARD,
                        gone,
                    )
                })
                .inner;
            super::settings::set_name(ui, &b, &remove_note_name(i + 1));
            b
        });
        let b = row.inner;
        // Tab to the trash shows the whole note it removes, not only the
        // button at its top.
        if b.gained_focus() {
            ui.scroll_to_rect(row.response.rect, None);
        }
        if b.clicked() {
            out.push(Do::RemoveNote {
                id: e.id.clone(),
                note: n.note.clone(),
            });
        }
    }
    ui.add_space(metrics::SPACE_4);
    detail_field(
        ui,
        &mut edits.note,
        NEW_NOTE,
        NEW_NOTE_CARD,
        flatcraft_engine::session::MAX_NOTE_CHARS,
        gone,
    );
    ui.add_space(metrics::SPACE_4);
    let empty = edits.note.trim().is_empty().then_some(NO_WORDS_WHY);
    let full = (e.notes.len() >= flatcraft_engine::session::MAX_NOTES_PER_JOB)
        .then_some(flatcraft_engine::session::TOO_MANY_NOTES);
    if button(ui, ADD_NOTE, ADD_NOTE_CARD, gone.or(full).or(empty)) {
        out.push(Do::AddNote {
            id: e.id.clone(),
            text: edits.note.clone(),
        });
    }
}

/// Why the detail's buttons that change a document wait for a job of
/// it, with the Plan panel's reasons (a job runs, or waits at its check,
/// in line or for a folder): see `FlatCraftApp::doc_job_holds_now`.
#[derive(Debug, Clone, Copy, Default)]
struct Held {
    /// For Use these settings: a job of the open document.
    use_why: Option<&'static str>,
    /// For Make it again: a job of the picked recipe's file, when it is
    /// open.
    make_why: Option<&'static str>,
}

/// The detail area: with one job picked, its file, how it was made, how
/// it ended, its rating, its recipe and notes, and Use these settings.
/// `away`: why it is dimmed when no document is shown (Home, Jobs);
/// `held`: a job of the document holds Use these settings or Make
/// it again.
#[expect(
    clippy::too_many_arguments,
    reason = "the detail's parts; the text fields are lent apart from the window's state"
)]
fn detail_ui(
    ui: &mut Ui,
    t: &Tokens,
    st: &JournalWindow,
    (away, held): (Option<&'static str>, Held),
    tz: &jiff::tz::TimeZone,
    names: &Names,
    edits: &mut Edits,
    out: &mut Vec<Do>,
) {
    let dim = |ui: &mut Ui, s: &str| {
        ui.add(egui::Label::new(RichText::new(s).color(t.text_dim)).wrap());
    };
    let picked = st.picked();
    let id = match picked.as_slice() {
        [] => return dim(ui, NONE_PICKED),
        [id] => id,
        many => return dim(ui, &many_picked(many.len())),
    };
    let Some(e) = st.loaded(id) else { return };
    let removed = st.is_removed(id);
    egui::ScrollArea::vertical()
        .id_salt("flatcraft-journal-detail")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(&e.document)
                        .font(metrics::heading())
                        .color(t.text),
                )
                .wrap(),
            );
            if let Some(path) = &e.path {
                ui.add(
                    egui::Label::new(RichText::new(path.display().to_string()).color(t.text_dim))
                        .selectable(true)
                        .wrap(),
                );
            }
            let there = st
                .there
                .as_ref()
                .is_some_and(|(at, there)| at == id && *there);
            let why = match &e.path {
                None => Some(NO_FILE),
                Some(_) if !there => Some(GONE),
                Some(_) => None,
            };
            let file_why = why;
            ui.add_space(metrics::SPACE_4);
            ui.horizontal_wrapped(|ui| {
                if button(ui, SHOW_FILE, SHOW_FILE_CARD, why)
                    && let Some(p) = &e.path
                {
                    out.push(Do::Reveal(p.clone()));
                }
                if button(ui, OPEN_FILE, OPEN_FILE_CARD, why)
                    && let Some(p) = &e.path
                {
                    out.push(Do::OpenFile(p.clone()));
                }
            });
            if e.unsaved_changes {
                ui.add_space(metrics::SPACE_8);
                super::inspector::blocks::tone_card(
                    ui,
                    t,
                    None,
                    None,
                    UNSAVED_CHANGES,
                    &[],
                    None,
                    super::inspector::blocks::Tone::Info,
                    &[],
                );
            }
            ui.add_space(metrics::SPACE_12);
            egui::Grid::new("flatcraft-journal-facts")
                .num_columns(2)
                .spacing(vec2(metrics::SPACE_12, metrics::SPACE_4))
                .show(ui, |ui| {
                    for (what, value) in [
                        (SENT, sent_text(&e.date, tz)),
                        (PLOTTER, e.plotter.clone()),
                        (MACHINE, journal::machine_name(e).to_string()),
                        (MAT, e.mat.clone()),
                    ] {
                        ui.label(RichText::new(what).color(t.text_dim));
                        ui.add(egui::Label::new(RichText::new(value).color(t.text)).wrap());
                        ui.end_row();
                    }
                });
            ui.add_space(metrics::SPACE_12);
            egui::ScrollArea::horizontal()
                .id_salt("flatcraft-journal-step-table")
                .show(ui, |ui| step_table(ui, t, e, names));
            section(ui, t, HOW_IT_ENDED);
            let (word, ink, what) = end_of(e, t);
            let r = ui.label(RichText::new(word).color(ink));
            if let Some(what) = what {
                card(&r, word, &what, None, false);
            }
            // The reason of a failure shows here too, not only on hover.
            if let Some(JobEnd::Failed { reason }) = &e.end {
                ui.add(egui::Label::new(RichText::new(reason).color(t.text_dim)).wrap());
            }
            section(ui, t, RATING);
            rating_ui(ui, t, e, removed, out);
            let r = section(ui, t, RECIPE);
            card(&r, RECIPE, RECIPE_CARD, None, false);
            recipe_ui(ui, e, removed, file_why.or(held.make_why), edits, out);
            notes_ui(ui, t, e, removed, tz, edits, out);
            ui.add_space(metrics::SPACE_16);
            let why = if removed {
                Some(REMOVED_WHY)
            } else if let Some(why) = away {
                Some(why)
            } else if let Some(why) = held.use_why {
                Some(why)
            } else {
                st.use_why
                    .as_ref()
                    .filter(|(key, _)| key.0 == *id)
                    .and_then(|(_, why)| why.as_deref())
            };
            if button(ui, USE, USE_CARD, why) {
                out.push(Do::Use(id.clone()));
            }
        });
}

/// Draws the window and returns what the person asked for.
fn draw(ctx: &egui::Context, app: &mut FlatCraftApp, tz: &jiff::tz::TimeZone) -> Vec<Do> {
    let mut out = Vec::new();
    let t = app.tokens;
    // Escape closes the window, unless a text field, a menu or a dialog
    // over it has it.
    let others = !super::journal_on_top(&app.ui);
    let away = away_why(app.ui.workspace);
    let names = material_names(app);
    // A job of the open document (Use these settings) or of the picked
    // recipe's open file (Make it again) waits or runs: the Plan panel's
    // reasons.
    let held = Held {
        use_why: if away.is_some() {
            None
        } else {
            let doc = lock(&app.session).doc().id();
            app.doc_job_holds_now(doc)
        },
        make_why: app.ui.journal.one_picked().and_then(|id| {
            app.ui
                .journal
                .loaded(&id)
                .and_then(|e| app.make_again_held(e))
        }),
    };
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
                            let dir = &st.config_dir;
                            let small = st.thumbs.get(&e.id, || cutlog::thumbnail_path(dir, e));
                            let pictures = (small, &mut st.large);
                            let mut picks = Picks {
                                selected: &mut st.picked,
                                anchor: &mut st.anchor,
                            };
                            ui.push_id(&e.id, |ui| {
                                pickable_row_with(
                                    ui,
                                    ROW_H,
                                    e.id.clone(),
                                    &mut picks,
                                    &order,
                                    None,
                                    |ui, on| row_ui(ui, &t, pictures, dir, e, cols, tz, on),
                                );
                            });
                        }
                        st.thumbs.ask(ui.ctx());
                        st.keep_thumbs_near(range);
                    });
                    st.view = Some((
                        shown_area.state.clamped_offset().y,
                        shown_area.inner_rect.height(),
                    ));
                },
            );
            let detail = Rect::from_min_max(
                pos2((split + MARGIN).min(inner.right()), inner.top()),
                inner.max,
            );
            st.detail = Some(detail);
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(detail)
                    .layout(Layout::top_down(Align::Min)),
                |ui| {
                    ui.set_clip_rect(detail.intersect(ui.clip_rect()));
                    let mut edits = std::mem::take(&mut st.edits);
                    detail_ui(ui, &t, st, (away, held), tz, &names, &mut edits, &mut out);
                    st.edits = edits;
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
    /// Opens the journal (the Jobs bar's "Open the journal", Window >
    /// Journal). Jobs stays behind the journal as it is, its Undo clear
    /// too.
    pub(crate) fn open_journal(&mut self) {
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

    /// What the detail area of the one picked job needs beyond the entry:
    /// its text fields (filled once per pick), whether its file is there
    /// (looked at once per pick) and why Use these settings is dimmed (worked out again when the pick or the
    /// open document changed).
    fn look_at_pick(&mut self) {
        let away = away_why(self.ui.workspace).is_some();
        let w = &mut self.ui.journal;
        let Some(id) = w.one_picked() else {
            w.there = None;
            w.use_why = None;
            w.edits = Edits::default();
            return;
        };
        let Some(e) = w.loaded(&id).cloned() else {
            return;
        };
        if w.edits.id.as_deref() != Some(id.as_str()) {
            w.edits = Edits {
                id: Some(id.clone()),
                // A document name may be longer than a recipe name.
                recipe: e.recipe.clone().unwrap_or_else(|| {
                    e.document
                        .chars()
                        .take(flatcraft_engine::session::MAX_RECIPE_NAME_CHARS)
                        .collect()
                }),
                note: String::new(),
            };
        }
        if w.there.as_ref().is_none_or(|(at, _)| *at != id) {
            let there = e.path.as_ref().is_some_and(|p| (w.file_check)(p));
            w.there = Some((id.clone(), there));
        }
        if away || w.is_removed(&id) {
            return;
        }
        let s = lock(&self.session);
        let key = (id, s.doc().id(), s.doc().revision());
        if w.use_why.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let why = match journal::use_plan(&s, &e) {
            Err(why) => Some(why),
            Ok(plan) if plan.applied == 0 => Some(nothing_to_use(&plan.left_out)),
            Ok(_) => None,
        };
        drop(s);
        w.use_why = Some((key, why));
    }

    /// "Rate..." in the detail: "How did it go?" for the entry `id` as the
    /// journal loaded it, so a job only in an archive opens too and is
    /// saved from that copy. Only while no other dialog stands over the
    /// journal.
    fn rate_loaded(&mut self, id: &str) {
        if !super::journal_on_top(&self.ui) || self.ui.journal.is_removed(id) {
            return;
        }
        let Some(e) = self.ui.journal.loaded(id).cloned() else {
            return;
        };
        if !outcome::can_rate(&e) {
            return;
        }
        let asked = {
            let s = lock(&self.session);
            outcome::RatingDialog::about(&e, &s).map(|d| d.with_loaded(&e))
        };
        if let Some(d) = asked {
            self.ui.outcome = Some(d);
        }
    }

    /// "Use these settings": the plan of the entry `id` for the open
    /// document, as one `steps.apply` (one undo step), then a notice that
    /// names what was left out.
    fn use_settings(&mut self, id: &str) {
        if away_why(self.ui.workspace).is_some() || self.ui.journal.is_removed(id) {
            return;
        }
        let Some(e) = self.ui.journal.loaded(id).cloned() else {
            return;
        };
        // The click may come from a frame drawn before a job of the open
        // document waited.
        let doc = lock(&self.session).doc().id();
        if let Some(why) = self.doc_job_holds_now(doc) {
            self.toast(Toast::info(why));
            return;
        }
        match self.apply_entry(&e) {
            Applied::Done { detail } => {
                let mut toast = Toast::info(used(&e.document));
                if let Some(detail) = detail {
                    toast = toast.with_detail(detail);
                }
                self.toast(toast);
            }
            Applied::Refused(why) => self.toast(Toast::info(why)),
            Applied::Failed => {}
        }
    }

    /// Puts the settings of the job `e` on the active document: its plan
    /// ([`journal::use_plan`]) as one `steps.apply` (one undo step). Used
    /// by Use these settings and Make it again, which say it in their own
    /// words.
    pub(crate) fn apply_entry(&mut self, e: &CutEntry) -> Applied {
        let (plan, doc_id, new_material) = {
            let s = lock(&self.session);
            let plan = journal::use_plan(&s, e);
            let job = &s.doc().document.job;
            // A step whose material changes starts from that material's
            // values (`steps.apply`).
            let new_material = plan.as_ref().is_ok_and(|p| {
                p.params["steps"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|it| {
                        let step = it["id"]
                            .as_u64()
                            .and_then(|n| u32::try_from(n).ok())
                            .and_then(|n| job.step(flatcraft_core::document::StepId(n)));
                        match (it["material_id"].as_str(), step) {
                            (Some(m), Some(st)) => st.material_id != m,
                            _ => false,
                        }
                    })
            });
            (plan, s.doc().id(), new_material)
        };
        let plan = match plan {
            Ok(p) if p.applied > 0 => p,
            Ok(p) => return Applied::Refused(nothing_to_use(&p.left_out)),
            Err(why) => return Applied::Refused(why),
        };
        if self.run_on(doc_id, "steps.apply", plan.params).is_none() {
            return Applied::Failed;
        }
        let detail = (!plan.left_out.is_empty()).then(|| {
            let mut detail = format!("Left out: {}.", plan.left_out.join(", "));
            if new_material {
                detail.push(' ');
                detail.push_str(NEW_MATERIAL_VALUES);
            }
            detail
        });
        Applied::Done { detail }
    }

    /// Keep as a recipe and Rename (`name`), Stop keeping it (`None`) for
    /// the entry `id` as the journal loaded it, so a job only in an archive
    /// works too without a read here. A refusal is an error toast; the
    /// journal is read again when the cut log changed.
    fn pin_loaded(&mut self, id: &str, name: Option<&str>) {
        if self.ui.journal.is_removed(id) {
            return;
        }
        let Some(e) = self.ui.journal.loaded(id).cloned() else {
            return;
        };
        let done = {
            let mut s = lock(&self.session);
            match name {
                Some(name) => s.pin_recipe(&e, name),
                None => s.unpin_recipe(&e),
            }
        };
        if let Err(why) = done {
            self.toast(Toast::error(why));
        }
    }

    /// Add a note: the person's words on the entry `id` as the journal
    /// loaded it. Written, the field empties; refused, an error toast says
    /// why and the words stay.
    fn note_loaded(&mut self, id: &str, text: &str) {
        if self.ui.journal.is_removed(id) {
            return;
        }
        let Some(e) = self.ui.journal.loaded(id).cloned() else {
            return;
        };
        let done = lock(&self.session).add_journal_note(
            flatcraft_engine::session::NoteTarget::Entry(&e),
            text,
            cutlog::NoteBy::You,
        );
        match done {
            Ok(_) => {
                let edits = &mut self.ui.journal.edits;
                if edits.id.as_deref() == Some(id) {
                    edits.note.clear();
                }
            }
            Err(why) => self.toast(Toast::error(why)),
        }
    }

    /// Remove the note `note` of the entry `id` as the journal loaded it.
    /// Only the person does this. A note already gone (a second quick
    /// click on a copy read before the first went through) says nothing.
    fn unnote_loaded(&mut self, id: &str, note: &str) {
        if self.ui.journal.is_removed(id) {
            return;
        }
        let Some(e) = self.ui.journal.loaded(id).cloned() else {
            return;
        };
        let done = {
            let mut s = lock(&self.session);
            if s.note_gone(&e, note) {
                return;
            }
            s.remove_journal_note(&e, note)
        };
        if let Err(why) = done {
            self.toast(Toast::error(why));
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
        self.look_at_pick();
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
                Do::Reveal(file) => self.apply(ctx, vec![super::Action::Reveal(file)]),
                Do::OpenFile(file) => self.apply(ctx, vec![super::Action::Open(file)]),
                Do::MakeAgain(id) => {
                    if let Some(e) = self.ui.journal.loaded(&id).cloned()
                        && !self.ui.journal.is_removed(&id)
                    {
                        self.apply(ctx, vec![super::Action::MakeAgain(Box::new(e))]);
                    }
                }
                Do::Rate(id) => self.rate_loaded(&id),
                Do::Use(id) => self.use_settings(&id),
                Do::Pin { id, name } => self.pin_loaded(&id, Some(&name)),
                Do::Unpin(id) => self.pin_loaded(&id, None),
                Do::AddNote { id, text } => self.note_loaded(&id, &text),
                Do::RemoveNote { id, note } => self.unnote_loaded(&id, &note),
            }
            ctx.request_repaint();
        }
    }
}
