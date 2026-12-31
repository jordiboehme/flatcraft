//! The Journal, a workspace: every job ever sent, from the cut log and
//! its yearly archives ([`cutlog::read_all`]), newest first. A table in
//! the middle ([`table`]: thumbnail, When, Document, Machine, Material,
//! How it ended, Rating) and the Details panel on the right ([`detail`]).
//!
//! The bar in the ribbon's place ([`bar`]) searches and filters the jobs
//! (the Recipes toggle lists only the recipes, which always sit at the
//! top), and a click on a column head sorts by it.
//!
//! The Details panel keeps a job as a recipe (pin, rename, unpin) and
//! holds its notes: the person adds and removes them here, an agent only
//! adds (`journal.note`), and each note says who wrote it. Each of these
//! goes to the session with the entry as the Journal loaded it, so a job
//! only in an archive needs no read here.
//!
//! The journal is read on a thread of its own, never on the UI thread:
//! on the first visit and, while it shows, whenever the session's cut log
//! changed (a send, a rating, a Remove, a pin or a note). The table says
//! [`LOADING`] until the first read is in, or [`FAILED_READ`] when the
//! read failed; a read that ends after a newer one started is dropped.
//! Row pictures are read and decoded small on a thread, a few in one go,
//! and only those of rows near the visible ones stay held; the mouse on
//! one shows it large ([`job_picture`]).
//!
//! The person finds it as they left it: what was read, the search, the
//! filters, the order, the pick, the scroll place and the half-written note
//! of each job stay while FlatCraft runs. Only the pictures are let go elsewhere, and
//! the notice of a Remove goes ([`FlatCraftApp::pump_journal`]).
//!
//! Test machine jobs show only with the Developer switch on.

pub mod bar;
pub(super) mod detail;
pub(super) mod table;

pub use detail::{UNKNOWN_MATERIAL, VS_CARD};
pub use table::list_when;

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use egui::{Rect, Ui};
use flatcraft_engine::cutlog::{self, CutEntry, CutLog, JobEnd, Target};
use flatcraft_engine::journal::{self as log_view, EndKind, Filter, Kind, RatingKind, Sort, When};
use flatcraft_engine::session::Origin;

use self::detail::Edits;
use crate::ui::cut_bar;
use crate::ui::file_looks::{self, FileLooks};
use crate::ui::frame::FrameCx;
use crate::ui::job_picture::{self, OnePicture, RowPictures, Shows};
use crate::ui::jobs;
use crate::ui::outcome;
use crate::ui::recipes::PutBack;
use crate::ui::save_file;
use crate::ui::theme::Tokens;
use crate::ui::toasts::{Toast, ToastAction};
use crate::ui::{Action, FlatCraftApp, Workspace, lock, person_text};

// ---------------------------------------------------------------- texts

/// What the table says until the journal is read.
pub const LOADING: &str = "Loading the journal...";
/// What the table says when the journal has no job.
pub const EMPTY: &str =
    "No jobs in the journal yet. Every job you send lands here, so you can make it again later.";
/// What the table says when the journal could not be read.
pub const FAILED_READ: &str =
    "The journal could not be read. Go to another workspace and come back to try again.";
/// How many row pictures are held at most.
pub const THUMBS_KEPT: usize = 96;
/// The rows above and below the visible ones whose pictures stay held;
/// fewer in a window so tall that they would be more than [`THUMBS_KEPT`].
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
pub const SORT_CARD: &str =
    "A click sorts by this column, another one reverses it. Newest first is where it starts.";
/// What the table says when jobs are there but none passes the search
/// and the filters.
pub const NONE_MATCH: &str = "No job matches. Press Clear filters to see every job again.";
/// The button that shows every job again, and its card.
pub const CLEAR_FILTERS: &str = "Clear filters";
pub const CLEAR_FILTERS_CARD: &str = "Shows every job again: empties the search, sets every filter back and turns Recipes and Show removed off. The order stays.";
/// Why Clear filters is dimmed.
pub const NOTHING_FILTERED: &str = "Nothing is filtered. You see every job.";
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
pub const RATING_CARD: &str = "Good: every rated step worked. Not good: a step was too shallow, too deep or went wrong in another way.\nA force ladder alone counts as rated, but not as good or not good.";
/// The Kind combo: both, Designs, Calibration.
pub const KIND_CHOICES: [&str; 3] = ["Designs and calibration", "Designs", "Calibration"];
pub const KIND_CARD: &str =
    "Calibration jobs are test series and force ladders: they test settings and cut no design.";
/// The line above the table when some of the journal was
/// skipped; its card lists what, after [`PARTLY_READ_LEAD`].
pub const PARTLY_READ: &str = "Some of the journal could not be read.";
pub const PARTLY_READ_LEAD: &str = "These parts were skipped:";
/// The button that removes the picked jobs, and its card.
pub const REMOVE: &str = "Remove";
pub const REMOVE_CARD: &str = "Takes the picked jobs out of the journal and out of Jobs, and deletes the data to run them again for good.\nTheir ratings stop counting for your settings. Undo in the notice (while you are in the Journal) and Put back bring the jobs back, but not that data.";
/// Why Remove and Put back are dimmed.
pub const NOTHING_PICKED: &str = "Pick one or more jobs first: click a row, Shift-click for a range, Cmd-click or Ctrl-click to add one.";
/// The toggle that lists the removed jobs, and its card.
pub const REMOVED: &str = "Show removed";
pub const REMOVED_CARD: &str = "Shows the jobs you removed from the journal, so you can put one back.\nTheir ratings do not count for your settings while they are removed.";
/// The button that brings the picked removed jobs back, and its card.
pub const PUT_BACK: &str = "Put back";
pub const PUT_BACK_CARD: &str = "Brings the picked jobs back into the journal and Jobs, with settings and ratings. The data to run them again stays gone.\nIt was deleted when you removed them.";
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

/// "Show the project file" in the detail area.
pub const SHOW_FILE: &str = "Show the project file";
pub const SHOW_FILE_CARD: &str =
    "Opens the folder of the project file this job was sent from, with the file selected.";
/// The same words for a job that was saved as a file and never sent.
pub const SHOW_SAVED_FILE_CARD: &str =
    "Opens the folder of the project file this job was saved from, with the file selected.";
pub const OPEN_SAVED_FILE_CARD: &str =
    "Opens the project file this job was saved from as a document, so you can cut it again.";
pub const NO_FILE_SAVED: &str =
    "This job was saved from a document that was never saved, so there is no file to show.";
pub const USE_SAVED_CARD: &str = "Opens this job's project file and puts its material, speed, force and passes back on it, as one change you can undo.\nThen change what you like and send it from Prepare.";
pub const USE_NO_FILE_SAVED: &str = "This design had no project file when the job was saved as a file. Press Use on the open design to put the settings on the design you have open.";
/// "Open the file" in the detail area.
pub const OPEN_FILE: &str = "Open the file";
pub const OPEN_FILE_CARD: &str =
    "Opens the project file this job was sent from as a document, so you can cut it again.";
/// Why Show and Open are dimmed: the file is gone.
pub const GONE: &str = "The file is not there any more.";
/// Why Show and Open are dimmed: the job had no file.
pub const NO_FILE: &str =
    "This job was sent from a document that was never saved, so there is no file to show.";
/// Why Show and Open are dimmed: the job was cut together from the cut list.
pub const JOINED_NO_FILE: &str =
    "This job was cut together from your cut list, so it has no project file of its own.";
/// "Designs" in the detail area of such a job.
pub const DESIGNS: &str = "Designs";
/// The line of a job sent with changes that were not saved.
pub const UNSAVED_CHANGES: &str = "Sent with unsaved changes: the file may differ.";
/// "Use these settings" in the detail area.
pub const USE: &str = "Use these settings";
pub const USE_CARD: &str = "Opens this job's project file and puts its settings back on it, as one change you can undo.\nThese are the material and passes, and speed and force where FlatCraft sent them. Then change what you like and send it from Prepare.";
/// Why it is dimmed for a job of a design without a project file.
pub const USE_NO_FILE: &str = "This design had no project file when the job was sent. Press Use on the open design to put the settings on the design you have open.";
/// Why it is dimmed for a job that was cut together from the cut list.
pub const USE_JOINED: &str = "This job was cut together from your cut list, so there is no single project to open. Press Use on the open design to put the settings on the design you have open.";
/// Why it is dimmed when the project file is gone.
pub const USE_GONE: &str = "The project file is not there any more. Press Use on the open design to put the settings on the design you have open.";
/// "Use on the open design" beside it.
pub const USE_HERE: &str = "Use on the open design";
/// Why it is dimmed on the job's own design.
pub const USE_HERE_OWN: &str = "The open design is the one of this job. Press Use these settings.";
/// The same on a recipe, whose button has another name.
pub const RECIPE_HERE_OWN: &str = "The open design is the one of this job. Press Make it again.";
/// Why it is dimmed while the open design has no object.
pub const USE_HERE_EMPTY: &str = "The open design is empty. Open a design or import one first.";
/// The detail area with no job picked.
pub const NONE_PICKED: &str = "Pick a job to see how it was made and to make it again.";
/// The rail of the Details panel with no job picked.
pub const NONE_PICKED_RAIL: &str = "No job picked";
/// The card of a "-" in the step table of an HPGL job.
pub const NOT_SENT: &str = "Set on the cutter's panel. FlatCraft did not send it.";
/// Why a job FlatCraft 0.1.0 logged (no `end`) cannot be rated.
pub const OLD_NOT_RATED: &str = "FlatCraft 0.1.0 did not write down how this job ended, so it cannot be rated. You can still use its settings.";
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
pub const RECIPE_CARD: &str = "A recipe is a job you keep to make again. Give it a name you will know.\nIt sits at the top of the journal and on Home under Make it again.";
pub const RECIPE_NAME: &str = "Recipe name";
pub const RECIPE_NAME_CARD: &str =
    "The name the recipe shows in the journal and on Home. It starts as the document's name.";
pub const KEEP: &str = "Keep as a recipe";
pub const KEEP_CARD: &str = "Pins this job as a recipe, so it sits at the top of the journal and on Home under Make it again.\nOne click there opens the file and puts these settings back.";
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

/// [`recipe_of`] for the recipe `name`, or only "Recipe" when it is named
/// like its design.
pub fn recipe_line(name: &str, document: &str) -> String {
    if name == document {
        RECIPE.to_string()
    } else {
        recipe_of(document)
    }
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
/// [`SENT`] of a job that was saved as a file.
pub const SAVED_ON: &str = "Saved";
/// The card of "Saved as file" as how a job ended.
pub const SAVED_CARD: &str =
    "FlatCraft wrote this job into a file and cut nothing. Rate it once you cut the file.";
/// [`AGAIN_FROM`] of a job that was saved as a file.
pub const SAVED_FROM: &str = "Saved again from";
/// [`UNSAVED_CHANGES`] of a job that was saved as a file.
pub const UNSAVED_CHANGES_SAVED: &str = "Saved with unsaved changes: the project file may differ.";
/// The line over the files a job was saved to.
pub const SAVED_TO: &str = "Saved to";
pub const PLOTTER: &str = "Plotter";
pub const MACHINE: &str = "Machine";
pub const MAT: &str = "Mat";
/// The line of a job that was run again: the job it repeats, as a link.
pub const AGAIN_FROM: &str = "Run again from";
pub const AGAIN_FROM_CARD: &str =
    "Shows the earlier job that this one repeats, with its settings, its rating and your notes.";
/// The link's card when that job is removed.
pub const EARLIER_REMOVED_CARD: &str = "You removed the earlier job. A click shows it in the list of removed jobs, where you can put it back.";
/// The line without the link when the journal does not have that job.
pub const EARLIER_GONE: &str = "An earlier job that is not in the journal any more.";
/// The same while a part of the journal could not be read: it may be there.
pub const EARLIER_UNREAD: &str =
    "An earlier job that is not in the journal any more, or in a part that could not be read.";
/// The second line of a refusal when the job was run again from another:
/// it may hold only one step of the design.
pub const MAYBE_ONE_STEP: &str = "This job was run again from an earlier one, maybe only one step of it. The earlier job has the settings of all its steps: pick this job in the Journal and click the one after Run again from.";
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

/// The rail of the Details panel with several jobs picked: "3 jobs
/// picked".
pub fn many_picked_rail(n: usize) -> String {
    format!("{n} jobs picked")
}

/// The card of [`USE_HERE`] while the design `design` is open.
pub fn use_here_card(design: &str) -> String {
    let design = crate::ui::groups::kept(design);
    format!(
        "Puts this job's material and passes on {design}, step by step, as one change you can undo.\nSpeed and force go along where FlatCraft sent them. Use it to make another design the same way."
    )
}

/// The notice once the settings of the job `job` are back on a design.
pub fn used(job: &str) -> String {
    format!("Settings from {job} put back.")
}

/// The same when the design had them already.
pub fn same(job: &str) -> String {
    format!("The settings from {job} are on the design already.")
}

/// The same when something was left out: the design has the rest already,
/// and the notice names what it does not have.
pub const NOTHING_CHANGED: &str = "Nothing changed on the design.";

/// Why Use on the open design is dimmed when nothing of the job fits.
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

/// The id of the table, for the keyboard: Tab reaches it as one control.
fn table_id() -> egui::Id {
    egui::Id::unique("flatcraft-journal-table")
}

/// The height of a row.
const ROW_H: f32 = jobs::ROW_H;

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

/// What the bar and the column heads ask for. Kept while FlatCraft runs,
/// also over a new read.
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
    /// How many of time, machine, material, end, rating and kind are set.
    fn set(&self) -> usize {
        [
            self.when != WhenPick::Any,
            self.machine.is_some(),
            self.material.is_some(),
            self.end.is_some(),
            self.rating.is_some(),
            self.kind.is_some(),
        ]
        .into_iter()
        .filter(|set| *set)
        .count()
    }

    /// Something hides jobs: a filter, the search, Recipes or Show removed.
    fn hides(&self) -> bool {
        self.set() > 0 || !self.text.trim().is_empty() || self.recipes || self.removed
    }

    /// Everything back, the order stays.
    fn clear(&mut self) {
        *self = Filters {
            sort: self.sort,
            ..Filters::default()
        };
    }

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

/// Where the entries of a read are, by id: whether in the removed ones,
/// and at which place ([`listed`]).
type Places = HashMap<String, (bool, usize)>;

/// The [`Places`] of `log`, worked out on the thread that read it.
fn places(log: &CutLog) -> Places {
    let mut at = Places::with_capacity(log.entries.len() + log.removed_entries.len());
    for removed in [false, true] {
        for (i, e) in listed(log, removed).iter().enumerate() {
            at.entry(e.id.clone()).or_insert((removed, i));
        }
    }
    at
}

/// What reads the journal: [`cutlog::read_all`], or a test's stand-in.
pub type Reader = Arc<dyn Fn(&Path) -> CutLog + Send + Sync>;
/// Whether a job's file is there (tests and the screenshots put their own
/// in place of `Path::exists`). It runs on a thread.
pub type FileCheck = file_looks::There;

/// The job an entry was run again from ([`JournalState::earlier`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Earlier<'a> {
    /// It is in the journal.
    Here(&'a CutEntry),
    /// The person removed it: Show removed lists it.
    Removed(&'a CutEntry),
    /// The journal does not have it any more; `unread`: or it is in a part
    /// that could not be read.
    Gone { unread: bool },
}

/// The Journal's state.
pub struct JournalState {
    /// The Journal was the workspace in the last frame.
    here: bool,
    /// Where the table was drawn, `None` in another workspace: the notices
    /// stand over it.
    pub rect: Option<Rect>,
    reader: Reader,
    /// Whether a job's file exists.
    file_check: FileCheck,
    /// The session's cut log the last read was started for: when the
    /// session holds another one, the journal changed and is read again.
    read_for: Option<Arc<CutLog>>,
    /// The read under way, the latest one. A newer read replaces it, and
    /// the older one's result then has nowhere to go.
    pending: Option<mpsc::Receiver<(Arc<CutLog>, Places)>>,
    /// The journal as last read, and where its entries are.
    log: Option<Arc<CutLog>>,
    at: Places,
    /// What the rows were built from: the read (held, so a new read is a
    /// new log), the Developer switch, the filters and the day.
    built: Option<(Arc<CutLog>, bool, Filters, jiff::civil::Date)>,
    /// What the bar and the heads ask for.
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
    /// after the bar or a head changed.
    last: Option<(bool, jiff::Timestamp)>,
    /// The listed entries, as indexes into [`listed`], in order.
    shown: Arc<[usize]>,
    /// The ids of the listed entries, in order. A new list is a new one.
    ids: Arc<[String]>,
    /// The config dir the last read was made in, for the thumbnails.
    config_dir: PathBuf,
    /// The thumbnails of the rows, by entry id.
    thumbs: RowPictures,
    /// The large picture of the thumbnail the mouse rests on.
    large: OnePicture,
    /// The last read failed (the reader panicked or no thread started):
    /// no read is tried again until the cut log changes or the person
    /// comes back from another workspace.
    failed: bool,
    /// The picked rows, by entry id. Only those a row shows count.
    picked: BTreeSet<String>,
    /// The picked rows that are listed, in their order: worked out when
    /// the pick or the list changes ([`Self::list_picks`]).
    pick: Vec<String>,
    /// Where the last plain click or Cmd-click picked: a Shift-click picks
    /// from here.
    anchor: Option<String>,
    /// The row to scroll into view when the table draws next.
    scroll_to: Option<ScrollTo>,
    /// The table's scroll offset and height when it was drawn last, and how
    /// many rows it had.
    view: Option<(f32, f32, usize)>,
    /// Where the details were drawn last frame, under the panel's header;
    /// `None` while the panel is folded and in another workspace.
    pub detail: Option<Rect>,
    /// Whether the picked jobs' files are there, asked on threads
    /// ([`FileLooks`]).
    files: FileLooks,
    /// The picked entry whose file was asked for: once per pick.
    looked: Option<String>,
    /// Why Use on the open design is dimmed (`None`: it is not), worked out
    /// for (entry id, document id, document revision).
    use_why: Option<(UseKey, Option<String>)>,
    /// The detail's text fields.
    edits: Edits,
    /// The half-written notes of the jobs that are not picked, by entry id.
    drafts: HashMap<String, String>,
    /// What the person asked for in the Details panel, to do after the
    /// frame drew.
    pub(super) asked: Vec<Do>,
    /// How often the whole list was walked ([`Self::list_walks`]).
    walks: std::cell::Cell<usize>,
}

/// Where the table scrolls to.
#[derive(Debug, Clone, PartialEq)]
enum ScrollTo {
    Top,
    /// The row of the entry with this id: jobs may come in before the table
    /// draws, so its place is looked up then.
    Row(String),
}

/// What [`JournalState::use_why`] was worked out for.
type UseKey = (String, u64, u64);

/// What putting a job's settings on the open document came to
/// ([`FlatCraftApp::apply_entry`]).
pub(crate) enum Applied {
    /// Done. `detail` names what was left out. `undo` is the document and
    /// its revision after this one undo step; `None`: nothing changed, the
    /// settings were there already.
    Done {
        detail: Option<String>,
        undo: Option<(u64, u64)>,
    },
    /// Not done: why (another document is active, the steps do not match,
    /// or nothing fits).
    Refused(String),
    /// `steps.apply` failed; a toast said why already.
    Failed,
}

impl Default for JournalState {
    fn default() -> Self {
        JournalState {
            here: false,
            rect: None,
            reader: Arc::new(cutlog::read_all),
            file_check: Arc::new(|p| p.exists()),
            read_for: None,
            pending: None,
            log: None,
            at: Places::new(),
            built: None,
            filters: Filters::default(),
            machines: Vec::new(),
            materials: Vec::new(),
            listable: 0,
            last: None,
            shown: Arc::default(),
            ids: Arc::default(),
            config_dir: PathBuf::new(),
            thumbs: RowPictures::default(),
            large: OnePicture::new(Shows::Design, job_picture::HOVER_PX),
            failed: false,
            picked: BTreeSet::new(),
            pick: Vec::new(),
            anchor: None,
            scroll_to: None,
            view: None,
            detail: None,
            files: FileLooks::default(),
            looked: None,
            use_why: None,
            edits: Edits::default(),
            drafts: HashMap::new(),
            asked: Vec::new(),
            walks: std::cell::Cell::new(0),
        }
    }
}

impl std::fmt::Debug for JournalState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JournalState")
            .field("here", &self.here)
            .field("loading", &self.loading())
            .field("rows", &self.ids.len())
            .finish_non_exhaustive()
    }
}

impl JournalState {
    /// Lists only the recipes, from the top (Home's "All recipes (n)"):
    /// every other filter goes back, so all n show; the order stays.
    pub(crate) fn only_recipes(&mut self) {
        if self.filters.removed {
            self.unpick();
        }
        self.filters.clear();
        self.filters.recipes = true;
        self.scroll_to = Some(ScrollTo::Top);
    }

    /// Picks nothing.
    fn unpick(&mut self) {
        self.picked.clear();
        self.pick.clear();
        self.anchor = None;
    }

    /// The person came: a moved file is seen, and a read that failed or
    /// missed a part is tried again, once the one under way is over. The
    /// rows stay until the new one is in.
    fn arrive(&mut self) {
        self.looked = None;
        // It may have failed after they left.
        self.take_read();
        let partly = |l: &Arc<CutLog>| !l.plain_diagnostics.is_empty();
        if self.pending.is_none() && (self.failed || self.log.as_ref().is_some_and(partly)) {
            self.failed = false;
            self.read_for = None;
        }
    }

    /// Asks again whether the picked job's file is there: the person comes
    /// back to the window, or clicks the row. The answer from before stays
    /// until the new one is in.
    pub(crate) fn look_again(&mut self) {
        self.looked = None;
    }

    /// The person went elsewhere: the pictures are let go, the rest waits
    /// for them.
    fn leave(&mut self) {
        self.thumbs.let_go();
        self.large.let_go();
        self.rect = None;
        self.detail = None;
    }

    /// Reads the journal with `reader` in place of [`cutlog::read_all`]
    /// (tests).
    #[doc(hidden)]
    pub fn with_reader(mut self, f: Reader) -> Self {
        self.reader = f;
        self
    }

    /// A thread still looks whether a job's file is there.
    pub fn looks_for_files(&self) -> bool {
        self.files.looking()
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

    /// How often the entries or the rows were walked from end to end
    /// (tests): a frame in which nothing changed walks none.
    #[doc(hidden)]
    pub fn list_walks(&self) -> usize {
        self.walks.get()
    }

    /// Counts one walk over the whole list.
    fn walked(&self) {
        self.walks.set(self.walks.get() + 1);
    }

    /// The ids of the listed entries, in order.
    pub fn rows(&self) -> &[String] {
        &self.ids
    }

    /// The ids of the picked rows that are listed, in their order. A pick
    /// no row shows counts as none.
    pub fn picked(&self) -> &[String] {
        &self.pick
    }

    /// Works out [`Self::picked`], after the pick or the list changed.
    fn list_picks(&mut self) {
        self.walked();
        let ids = self.ids.iter().filter(|id| self.picked.contains(*id));
        self.pick = ids.cloned().collect();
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
        self.pick = vec![id.clone()];
        self.anchor = Some(id.clone());
        self.scroll_to = Some(ScrollTo::Row(id));
    }

    /// The scroll offset that shows the row `to` whole, from the table's
    /// last offset and height; `None` when it shows already or is not listed.
    fn offset_for(&self, to: &ScrollTo) -> Option<f32> {
        let (offset, height, _) = self.view?;
        let to = match to {
            ScrollTo::Top => 0,
            ScrollTo::Row(id) => self.ids.iter().position(|i| i == id)?,
        };
        let top = to as f32 * ROW_H;
        if top < offset {
            Some(top)
        } else if top + ROW_H > offset + height {
            Some(top + ROW_H - height)
        } else {
            None
        }
    }

    /// The Journal shows and is not read yet (nor failed).
    pub fn loading(&self) -> bool {
        self.here && self.log.is_none() && !self.failed
    }

    /// The entry `id` as read, also a removed one.
    pub fn loaded(&self, id: &str) -> Option<&CutEntry> {
        let &(removed, i) = self.at.get(id)?;
        listed(self.log.as_ref()?, removed).get(i)
    }

    /// The job `e` was run again from; `None` for a job that repeats none.
    pub fn earlier(&self, e: &CutEntry) -> Option<Earlier<'_>> {
        let id = e.again_of.as_deref()?;
        Some(match self.loaded(id) {
            Some(of) if self.is_removed(id) => Earlier::Removed(of),
            Some(of) => Earlier::Here(of),
            None => Earlier::Gone {
                unread: (self.log.as_ref()).is_some_and(|l| !l.plain_diagnostics.is_empty()),
            },
        })
    }

    /// Picks the entry `id` alone and scrolls to it. Turns Show removed on
    /// or off as it needs, and clears the filters when they hide it. For
    /// the rest it is a pick like a click on the row.
    fn go_to(&mut self, id: &str, tz: &jiff::tz::TimeZone) {
        if self.loaded(id).is_none() {
            return;
        }
        let removed = self.is_removed(id);
        self.filters.removed = removed;
        self.rebuild(tz);
        if !self.ids.iter().any(|i| i == id) {
            self.filters.clear();
            self.filters.removed = removed;
            // The combos too: a machine kept for the filter goes.
            self.built = None;
            self.rebuild(tz);
        }
        self.picked = BTreeSet::from([id.to_string()]);
        self.anchor = Some(id.to_string());
        self.list_picks();
        self.scroll_to = Some(ScrollTo::Row(id.to_string()));
    }

    /// The entry `id` is a removed one.
    fn is_removed(&self, id: &str) -> bool {
        self.at.get(id).is_some_and(|(removed, _)| *removed)
    }

    /// The one picked entry's id, when exactly one is picked.
    fn one_picked(&self) -> Option<String> {
        match self.picked() {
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
                let at = places(&log);
                // Gone when a newer read started.
                if tx.send((Arc::new(log), at)).is_ok() {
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
            Ok((log, at)) => {
                self.log = Some(log);
                self.at = at;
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
        self.walked();
        self.shown = log_view::select(list, &f.filter(developer), f.sort, now, tz).into();
        self.ids = self.shown.iter().map(|&i| list[i].id.clone()).collect();
        self.built = Some((Arc::clone(&log), developer, self.filters.clone(), today));
        let ids: std::collections::HashSet<&String> = self.ids.iter().collect();
        self.thumbs.retain(|k| ids.contains(k));
        self.list_picks();
    }

    /// Lists again as the last [`Self::build`] did, after the bar or a head
    /// changed the filters.
    fn rebuild(&mut self, tz: &jiff::tz::TimeZone) {
        if let Some((developer, now)) = self.last {
            self.build(developer, now, tz);
        }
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
            let m = log_view::machine_name(e);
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
        let margin = (THUMBS_KEPT.saturating_sub(rows.len()) / 2).min(THUMB_MARGIN);
        let from = rows.start.saturating_sub(margin);
        let to = (rows.end + margin).min(self.ids.len());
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
    if e.is_saved_file() {
        return (save_file::SAVED, t.text, Some(SAVED_CARD.into()));
    }
    let kind = log_view::end_kind(e);
    let word = match &e.end {
        Some(end) if end.is_unknown() => jobs::END_UNKNOWN,
        _ => end_word(kind),
    };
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

/// What the person asked for in the bar or the details this frame.
pub(super) enum Do {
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
    /// Put the settings of the loaded entry with this id back on its own
    /// design.
    Use(String),
    /// Put them on the open design.
    UseHere(String),
    /// Keep the loaded entry `id` as a recipe named `name`, or rename it.
    Pin { id: String, name: String },
    /// Take the pin off the loaded entry with this id.
    Unpin(String),
    /// Add the note `text` to the loaded entry `id`.
    AddNote { id: String, text: String },
    /// Remove the note `note` of the loaded entry `id`.
    RemoveNote { id: String, note: String },
    /// Pick the loaded entry with this id, whatever hides it
    /// ([`JournalState::go_to`]).
    GoTo(String),
}

/// Before the panels draw: Up and Down move the pick, unless a dialog
/// (`cx.modal`), another control or an open list has the keys, also one of
/// the bar's footers ([`cut_bar::list_open`]). Then the rows
/// follow what the bar changed in this frame, and the details what is
/// picked now.
pub(crate) fn before_panels(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    let ctx = ui.ctx();
    let st = &mut cx.app.ui.journal;
    let list_open = egui::Popup::is_any_open(ctx) || cut_bar::list_open(ctx);
    let elsewhere = ctx
        .memory(|m| m.focused())
        .is_some_and(|id| id != table_id());
    if !cx.modal && !elsewhere && !list_open {
        for (key, down) in [(egui::Key::ArrowUp, false), (egui::Key::ArrowDown, true)] {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key)) {
                st.step_pick(down);
                ctx.request_repaint();
            }
        }
    }
    st.rebuild(&jiff::tz::TimeZone::system());
    cx.app.look_at_pick(ui.ctx());
}

// ---------------------------------------------------------------- app

impl FlatCraftApp {
    /// Goes to the Journal (the Jobs bar's "Open the journal").
    pub(crate) fn show_journal(&mut self) {
        self.ui.workspace = Workspace::Journal;
    }

    /// Removes the jobs `ids` from the journal (only the person does
    /// this): a notice says how many and has Undo while the Journal
    /// shows. A failed write says why; the list stays as it was.
    fn remove_entries(&mut self, ids: Vec<String>) {
        let written = lock(&self.session).remove_cut_entries(&ids);
        match written {
            Ok(()) => {
                self.ui.journal.unpick();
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
                self.ui.journal.unpick();
                self.toast(Toast::info(put_back(ids.len())));
            }
            Err(e) => self.toast(Toast::error(format!("{PUT_BACK_FAILED}{e}"))),
        }
    }

    /// What the detail area of the one picked job needs beyond the entry:
    /// its text fields (filled for each new pick, with the note begun there;
    /// they stay while a search or a filter hides the job), whether its file is there
    /// (asked on a thread, once per pick) and why Use on the open design is
    /// dimmed (worked out again when the pick or the open document changed).
    fn look_at_pick(&mut self, ctx: &egui::Context) {
        let w = &mut self.ui.journal;
        let Some(id) = w.one_picked() else {
            w.looked = None;
            w.use_why = None;
            return;
        };
        let Some(e) = w.loaded(&id).cloned() else {
            return;
        };
        if w.edits.id.as_deref() != Some(id.as_str()) {
            let begun = w.drafts.remove(&id).unwrap_or_default();
            let left = std::mem::take(&mut w.edits);
            if let Some(job) = left.id.filter(|_| !left.note.trim().is_empty()) {
                w.drafts.insert(job, left.note);
            }
            w.edits = Edits {
                id: Some(id.clone()),
                // A document name may be longer than a recipe name.
                recipe: e.recipe.clone().unwrap_or_else(|| {
                    detail::design_name(&e)
                        .chars()
                        .take(flatcraft_engine::session::MAX_RECIPE_NAME_CHARS)
                        .collect()
                }),
                note: begun,
            };
        }
        if let Some(file) = &e.path {
            if w.looked.as_ref() != Some(&id) {
                w.files.stale(file);
            }
            w.files.ask(file, &w.file_check, ctx);
        }
        if let Target::Saved { files } = &e.target {
            for file in files {
                if w.looked.as_ref() != Some(&id) {
                    w.files.stale(file);
                }
                w.files.ask(file, &w.file_check, ctx);
            }
        }
        w.looked = Some(id.clone());
        if w.is_removed(&id) {
            return;
        }
        let s = lock(&self.session);
        let key = (id, s.doc().id(), s.doc().revision());
        if w.use_why.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let why = match log_view::use_plan(&s, &e) {
            Err(why) => Some(why),
            Ok(plan) if plan.applied == 0 => Some(nothing_to_use(&plan.left_out)),
            Ok(_) => None,
        };
        drop(s);
        w.use_why = Some((key, why));
    }

    /// "Rate..." in the detail: "How did it go?" for the entry `id` as the
    /// journal loaded it, so a job only in an archive opens too and is
    /// saved from that copy. Only while no dialog is open.
    fn rate_loaded(&mut self, id: &str) {
        if crate::ui::modal_open(self) || self.ui.journal.is_removed(id) {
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

    /// "Use these settings": puts the settings of the entry `id` back on its
    /// own design, whose tab comes to the front or whose file opens
    /// ([`Self::make_again`]).
    fn use_settings(&mut self, id: &str) {
        if let Some((e, after)) = self.settings_of(id) {
            self.make_again(e, after);
        }
    }

    /// "Use on the open design": the same on the design the details named.
    /// Refused, the person stays here.
    fn use_here(&mut self, id: &str) {
        let shown = self.ui.journal.use_why.as_ref();
        let Some(doc_id) = shown.filter(|(k, _)| k.0 == id).map(|(k, _)| k.1) else {
            return;
        };
        if let Some((e, after)) = self.settings_of(id) {
            self.put_back_here(doc_id, &e, after);
        }
    }

    /// The loaded entry `id` and what follows once its settings are back;
    /// `None` for a removed job.
    fn settings_of(&self, id: &str) -> Option<(CutEntry, PutBack)> {
        let w = &self.ui.journal;
        let e = w.loaded(id).filter(|_| !w.is_removed(id))?.clone();
        let after = PutBack::settings(&detail::design_name(&e));
        Some((e, after))
    }

    /// Puts the settings of the job `e` on the document `doc_id` while it is
    /// the active one: its plan ([`log_view::use_plan`]) as one
    /// `steps.apply` (one undo step). Planned, done and compared under one
    /// lock, so a change of an agent never counts as this one. Used by
    /// [`Self::put_back_here`], which says it.
    pub(crate) fn apply_entry(&mut self, doc_id: u64, e: &CutEntry) -> Applied {
        let (result, left_out, new_material, undo) = {
            let mut s = lock(&self.session);
            if s.doc().id() != doc_id {
                return Applied::Refused(flatcraft_engine::unlocked::NOT_ACTIVE.into());
            }
            let plan = match log_view::use_plan(&s, e) {
                Ok(p) if p.applied > 0 => p,
                Ok(p) => return Applied::Refused(nothing_to_use(&p.left_out)),
                Err(why) => return Applied::Refused(why),
            };
            let job = &s.doc().document.job;
            // A step whose material changes starts from that material's
            // values (`steps.apply`).
            let new_material = plan.params["steps"]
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
                });
            let before = s.doc().revision();
            let result = s.execute("steps.apply", plan.params, Origin::User);
            let after = s.doc().revision();
            // The same revision: nothing changed and there is no undo step.
            let undo = (after != before).then_some((doc_id, after));
            (result, plan.left_out, new_material, undo)
        };
        match result {
            Ok(v) => self.after_command("steps.apply", &v),
            Err(why) => {
                self.toast(Toast::error(person_text(&why)));
                return Applied::Failed;
            }
        }
        let detail = (!left_out.is_empty()).then(|| {
            let mut detail = format!("Left out: {}.", left_out.join(", "));
            if new_material {
                detail.push(' ');
                detail.push_str(NEW_MATERIAL_VALUES);
            }
            detail
        });
        Applied::Done { detail, undo }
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

    /// While the Journal shows: reads the journal again when the session's
    /// cut log changed, takes a read that came in and lists its entries.
    /// Elsewhere nothing is read or asked, only the answers about files are
    /// taken, and in the first frame there the pictures and the notices of a Remove go, with their Undo. Never call
    /// it while holding the session lock.
    pub(crate) fn pump_journal(&mut self, ctx: &egui::Context) {
        let here = self.ui.workspace == Workspace::Journal;
        let w = &mut self.ui.journal;
        // In every workspace: a look may end after the person left.
        w.files.take();
        let was = std::mem::replace(&mut w.here, here);
        if !here {
            if was {
                w.leave();
                self.ui
                    .toasts
                    .retain(|t| !matches!(t.action, Some(ToastAction::RestoreEntries { .. })));
            }
            return;
        }
        if !was {
            w.arrive();
        }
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
        w.build(developer, now, &jiff::tz::TimeZone::system());
    }

    /// After the Journal drew: lists again when a head changed the order,
    /// and does what the person asked for in the bar and the details, with
    /// the session lock released.
    pub(crate) fn journal_asks(&mut self, ctx: &egui::Context) {
        let w = &mut self.ui.journal;
        if !w.here {
            return;
        }
        let before = Arc::clone(&w.ids);
        w.rebuild(&jiff::tz::TimeZone::system());
        // The details drew before the table: a new pick shows in the next
        // frame.
        let new_pick = w.one_picked().filter(|id| w.edits.id.as_ref() != Some(id));
        if !Arc::ptr_eq(&w.ids, &before) || new_pick.is_some() {
            ctx.request_repaint();
        }
        for a in std::mem::take(&mut w.asked) {
            match a {
                Do::Remove(ids) => self.remove_entries(ids),
                Do::PutBack(ids) => self.put_entries_back(ids),
                Do::Reveal(file) => self.apply(ctx, vec![Action::Reveal(file)]),
                Do::OpenFile(file) => self.apply(ctx, vec![Action::Open(file)]),
                Do::MakeAgain(id) => {
                    if let Some(e) = self.ui.journal.loaded(&id).cloned()
                        && !self.ui.journal.is_removed(&id)
                    {
                        self.apply(ctx, vec![Action::MakeAgain(Box::new(e))]);
                    }
                }
                Do::Rate(id) => self.rate_loaded(&id),
                Do::Use(id) => self.use_settings(&id),
                Do::UseHere(id) => self.use_here(&id),
                Do::Pin { id, name } => self.pin_loaded(&id, Some(&name)),
                Do::Unpin(id) => self.pin_loaded(&id, None),
                Do::AddNote { id, text } => self.note_loaded(&id, &text),
                Do::RemoveNote { id, note } => self.unnote_loaded(&id, &note),
                Do::GoTo(id) => {
                    let tz = jiff::tz::TimeZone::system();
                    self.ui.journal.go_to(&id, &tz);
                }
            }
            ctx.request_repaint();
        }
    }
}
