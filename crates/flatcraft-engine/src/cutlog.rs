//! The cut log: what was sent, with which settings, and how it went. One
//! JSON object per line in `<config dir>/cut-log.jsonl`, appended to and
//! never sent anywhere. Above 8 MB it is compacted before the next line
//! (see `compact`): rated cuts and the newest cuts per material stay.
//!
//! The kinds of line:
//! - `{"kind":"cut", ...}`: a completed send ([`CutEntry`]), written by
//!   every send that finished, from the window or from an agent;
//! - `{"kind":"saved_file", ...}`: a job of a plotter that was saved as a
//!   file, in the shape of a cut ([`Target::Saved`]). Nothing was cut:
//!   [`CutEntry::was_cut`] says from when on it counts. FlatCraft 0.4.0
//!   skips it as a line of a newer FlatCraft, and so never counts it;
//! - `{"kind":"result", "record": ..., "local": ...}`: an own result
//!   ([`OwnRecord`]), which only the person records in the window. A later
//!   result for the same entry and step replaces an earlier one when the
//!   log is read;
//! - `{"kind":"result_removed","id":"..."}`: the person removed a result;
//! - `{"kind":"entry_removed","id":"..."}` and
//!   `{"kind":"entry_restored","id":"..."}`: the person removed a job from
//!   the journal or put it back. The later of the two lines for an id
//!   counts. A removed entry and its results leave what the log gives
//!   ([`CutLog::removed_entries`] keeps it for the journal); the lines
//!   stay on disk. FlatCraft 0.1.0 and 0.2.0 skip these two kinds as
//!   damaged lines (one diagnostic each) and so show a removed job again;
//! - `{"kind":"recipe","id":"...","name":"..."}` and
//!   `{"kind":"recipe_removed","id":"..."}`: the person kept a job as a
//!   recipe (or renamed it), or no longer. The later of the two lines for
//!   an id counts, over the archives and the log ([`CutEntry::recipe`]);
//! - `{"kind":"note","id":"...","note":"<note id>","at":"...","by":"you"|"agent","text":"..."}`
//!   and `{"kind":"note_removed","id":"...","note":"<note id>"}`: a note on
//!   a job ([`JournalNote`], [`CutEntry::notes`]) and its removal, which
//!   hides the note wherever it stands. A note may name a job that has not
//!   ended yet ([`CutLog::loose_notes`]).
//!
//! FlatCraft 0.1.0 and 0.2.0 skip the four recipe and note kinds as
//! damaged lines (one diagnostic each) and show the jobs without recipes
//! and notes. Lines of the old thumbs (`"kind":"outcome"`) are skipped
//! with one diagnostic for all of them, and so are a file's lines of a
//! kind this version does not know, a newer FlatCraft's ([`newer_lines`]).
//!
//! What a compaction drops goes to the journal archives,
//! `<config dir>/journal/archive-<year>.jsonl` ([`archive_path`]), with the
//! same line kinds: cut lines with their recipe and note lines, and
//! superseded or removed result lines with their removal. Removal and
//! restore lines of entries and the result lines `read` counts never leave
//! the log, since the material tips read only the log.
//!
//! Four more folders stand beside the log, with files named by entry id:
//! the pictures of the jobs (`cut-log-thumbnails/`, [`THUMBNAIL_DIR`]), what
//! the jobs in Recent need to run again (`recent-jobs/`,
//! [`crate::jobs::stored`]) and where the jobs of a plotter cut
//! (`cut-outlines/`, [`crate::outlines`]). The second is deleted as soon as
//! Recent does not show the job any more or the person removes it; its log
//! line stays. The third stays longer, but goes with a removal too. The
//! fourth (`cutting/`, [`crate::begun`]) has a note for each job that is cut
//! right now, and becomes a line here when FlatCraft does not see the end.
//!
//! A line that cannot be read (a crash cut it short, a hand edit broke it)
//! is skipped and named in [`CutLog::diagnostics`]; the rest of the log
//! still counts.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use flatcraft_core::document::{CutStrategy, Step, Tool};
use flatcraft_core::test_pattern::Ladder;
use flatcraft_materials::Materials;
use flatcraft_materials::facts::CutIntent;
use flatcraft_materials::record::{CutResult, Local, OwnRecord, RecordOrigin, ResultRecord};
use serde::{Deserialize, Serialize};

use crate::cut_list::CutDesign;
use crate::machines::MachineId;

/// The log's file name in the config dir.
pub const FILE: &str = "cut-log.jsonl";

/// The most of the log that is read: the newest part of a larger file.
const MAX_READ_BYTES: u64 = 16 * 1024 * 1024;

/// The lock file beside the log. Every append and compaction holds an
/// exclusive lock on it, so the window and a headless `flatcraft mcp`
/// that share the config dir never lose each other's lines.
pub const LOCK_FILE: &str = "cut-log.lock";

/// A log larger than this is compacted before the next line is appended
/// (see [`compact`]), so it stays well inside [`MAX_READ_BYTES`] and old
/// rated cuts never fall out of what is read.
const COMPACT_ABOVE_BYTES: u64 = 8 * 1024 * 1024;

/// What a compaction shrinks the log to, about.
const COMPACT_TO_BYTES: u64 = 4 * 1024 * 1024;

/// How many of the newest cuts per material a compaction always keeps,
/// rated or not: as many as `job.history` returns at most.
const KEEP_PER_MATERIAL: usize = 500;

/// How the person rated a cut, merged in from its result lines when the
/// log is read: the result of each rated step, and the note.
#[derive(Debug, Clone, PartialEq)]
pub struct EntryRating {
    /// `(index in the entry's steps, result)`, by step. A rated force
    /// ladder gives one pair per rated square, with the index of that
    /// square's run; skipped squares give none.
    pub steps: Vec<(u32, CutResult)>,
    /// A few words on it, maybe empty.
    pub note: String,
}

/// Where a job went.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Target {
    /// File Output: the files written.
    File { files: Vec<PathBuf> },
    /// A plotter on USB.
    Usb,
    /// The developer's test machine: it cut nothing, so no material reader
    /// counts it and nobody is asked how it went.
    Test,
    /// The files a job of a plotter was saved as, for example for a USB
    /// stick. FlatCraft cut nothing: it is a cut only once the person rated
    /// it ([`CutEntry::was_cut`]). Only in lines of the kind `saved_file`.
    Saved { files: Vec<PathBuf> },
}

/// How a job ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum JobEnd {
    Done,
    Failed {
        reason: String,
    },
    Stopped,
    /// The person cancelled the job on the plotter's own panel: never
    /// rated ([`CANCELLED_NOT_RATED`]).
    CancelledAtPlotter,
}

impl JobEnd {
    /// The end of a job that FlatCraft did not see the end of.
    pub(crate) fn closed_while_cut() -> Self {
        Self::Failed {
            reason: CLOSED_WHILE_CUT.into(),
        }
    }

    /// Whether nobody knows how the job ended ([`CLOSED_WHILE_CUT`]).
    pub fn is_unknown(&self) -> bool {
        matches!(self, Self::Failed { reason } if reason == CLOSED_WHILE_CUT)
    }
}

/// One step of a logged job, with the settings it ran with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoggedStep {
    pub name: String,
    pub tool: flatcraft_core::document::Tool,
    pub material_id: String,
    pub material: String,
    pub speed: u8,
    pub force: u8,
    pub passes: u32,
    pub state: crate::jobs::StepState,
    /// The blade id this step cut with; steps differ in `blade_setting`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blade: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blade_depth: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut_intent: Option<CutIntent>,
    /// Set on every run of a force ladder; that run's `force` is the square.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ladder: Option<Ladder>,
    /// The id of the document's step this run cut (every run of a force
    /// ladder has its step's id), so a rating finds the step again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_id: Option<u32>,
    /// The type of the material, as the step named it: a rating keeps it
    /// when the material itself is gone by then.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub material_type: String,
    /// The box of what the step cut, in mat coordinates (mm). Missing on
    /// lines before 0.4.0, and on a step that cut nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<crate::jobs::Bounds>,
    /// The colour of the sheet the step was cut from (`"#RRGGBB"`), as
    /// the step had it. Missing on lines before 0.4.0 and on a step
    /// without one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "flatcraft_core::colour::hex_opt"
    )]
    pub material_colour: Option<[u8; 3]>,
    /// The cut length of the step, mm: the metres of a machine's blades
    /// count by it ([`crate::machines::blade_cut_m`]). It is the whole step,
    /// also when it did not end. Missing on lines before 0.5.0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut_mm: Option<f64>,
    /// Metres the step's blade had cut since it was new, before this job.
    /// Missing on lines before 0.5.0 ([`CutEntry::blade_cut_m`] says it for
    /// the job), for a pen and for a blade nobody marked as new.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blade_cut_m: Option<f64>,
    /// The name the step's blade had then: once that blade is gone, one of
    /// the same name takes over its cuts ([`CutLog::blade_that_worked`]). Its
    /// angle is in a line of its own ([`CutLog::blade_angle`]). Missing on
    /// lines before 0.5.0, for a pen, and on a machine without a list of
    /// tools.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blade_name: Option<String>,
}

impl LoggedStep {
    /// How far the blade of this step of the job `e` had cut before it.
    pub(crate) fn age_of_blade(&self, e: &CutEntry) -> Option<f64> {
        match self.cut_mm {
            Some(_) => self.blade_cut_m,
            None => e.blade_cut_m,
        }
    }
}

/// What a calibration cut tested. Such a cut is not a cut of a design:
/// it never counts as the material's last cut or last good cut, and it is
/// not rated good or bad (the person picks the best tile instead).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Calibration {
    /// A blade offset test series (`tools.offset_series`): one tile per
    /// host offset, left to right.
    OffsetSeries { offsets_mm: Vec<f64> },
    /// A cross that finds the zero of a plotter ([`crate::assistant`]): its
    /// centre on the grid of the mat, as it was planned.
    Cross { planned_mm: [f64; 2] },
}

/// Why a calibration cut cannot be rated good or bad.
pub const CALIBRATION_NOT_RATED: &str = "This was an offset test series, not a cut of your design, so it is not rated good or bad. Look at the tiles, pick the one that came out best and put its offset into the plotter preset in Machines, under Presets.";

/// Why a cross of the assistant cannot be rated good or bad.
pub const CROSS_NOT_RATED: &str =
    "This was a cross to line up a mat, not a cut of your design, so it is not rated good or bad.";

/// Why a test machine job cannot be rated good or bad.
pub const TEST_NOT_RATED: &str =
    "This job ran on the test machine, which cuts nothing, so it is not rated good or bad.";

/// Why a job that only drew with the pen cannot be rated.
pub const PEN_NOT_RATED: &str = "This job only drew with the pen, so there is no cut to rate.";

/// Why a job that did not finish cannot be rated.
pub const NOT_DONE_NOT_RATED: &str =
    "This job did not finish, so its cut cannot be rated. Send it again and rate that one.";

/// Why a job failed that FlatCraft did not see the end of: it crashed, was
/// killed or was closed meanwhile ([`crate::begun`]). A reason and not an end
/// of its own ([`JobEnd`]), so FlatCraft 0.5.0 reads the line and says the
/// same. This text is saved data: it is in people's cut logs, and
/// [`JobEnd::is_unknown`] compares it. Never change it.
pub const CLOSED_WHILE_CUT: &str =
    "FlatCraft was closed while this was cut. Maybe not all of it is cut.";

/// Why a job cancelled on the plotter's own panel cannot be rated.
pub const CANCELLED_NOT_RATED: &str =
    "This job was cancelled on the plotter, so there is no cut to rate.";

/// The size of a job.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct JobSize {
    pub bytes: usize,
    pub toolpaths: usize,
    pub cut_mm: f64,
    pub travel_mm: f64,
}

/// The plotter language of a logged job. An HPGL job never sends a force
/// and sends a speed only as its preset's `VS` ([`CutEntry::hpgl_speed`]),
/// so the entry's speed and force are the material's, not what was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CutLanguage {
    #[default]
    Gpgl,
    Hpgl,
}

impl CutLanguage {
    /// True for GPGL, the language of every line without the key.
    pub fn is_gpgl(&self) -> bool {
        *self == CutLanguage::Gpgl
    }
}

/// One completed send.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CutEntry {
    /// Unique within the log; result lines name it.
    pub id: String,
    /// When the send finished, RFC 3339 UTC.
    pub date: String,
    /// The document's name: its project file name, else the job name.
    pub document: String,
    /// The project file, when the document had one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    pub plotter_id: String,
    pub plotter: String,
    pub material_id: String,
    pub material: String,
    pub mat_id: String,
    pub mat: String,
    pub speed: u8,
    pub force: u8,
    pub passes: u32,
    pub strategy: CutStrategy,
    /// The keep mode of the objects the job cut: "pieces", "stencil" or
    /// "both" when they all share it, "mixed" when they do not. Entries
    /// written before keep modes have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_mode: Option<String>,
    pub size: JobSize,
    pub target: Target,
    /// Set for a calibration cut ([`Calibration`]); entries of design cuts
    /// have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calibration: Option<Calibration>,
    /// The machine the job ran on (jobs sent through the job runner).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<crate::machines::MachineId>,
    /// The machine's name then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// How the job ended (jobs sent through the job runner).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<JobEnd>,
    /// The job's steps; the fields above name the first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<LoggedStep>,
    /// The job's picture: a PNG file name in [`THUMBNAIL_DIR`] (see
    /// [`thumbnail_path`]), for the rows of Jobs after a restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<String>,
    /// The blade id of the first step, as resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blade: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blade_depth: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut_intent: Option<CutIntent>,
    /// Metres the blade of the first step (or the one in the machine) had cut
    /// since its new-blade mark, before this cut.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blade_cut_m: Option<f64>,
    /// The document had a file and changes that were not saved when it
    /// was sent, so the file at `path` may differ. Part 9 sets it on every
    /// send of such a design that is not saved for the job: Don't save,
    /// the preference off, an agent's send, or a design that changed after
    /// Send.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unsaved_changes: bool,
    /// The plotter language the job was sent in: "hpgl" for an HPGL job to
    /// a file or over USB. A line without the key (0.1.0, 0.2.0, and every
    /// GPGL, export or test machine job) is "gpgl".
    #[serde(default, skip_serializing_if = "CutLanguage::is_gpgl")]
    pub language: CutLanguage,
    /// The `VS` value an HPGL job actually sent, `None` when it sent none.
    /// Always `None` for a GPGL job.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hpgl_speed: Option<u16>,
    /// The entry this job was run again from: the one the person picked,
    /// also when that one was run again itself. `None` for a job sent from
    /// a design.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub again_of: Option<String>,
    /// "Send selected" of test patterns: a test, so its data is not kept
    /// to run it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub test_cut: bool,
    /// The designs of the cut list that were packed together for this job,
    /// with the numbers that were in it; empty for any other job. New in
    /// 0.6.0.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub designs: Vec<CutDesign>,
    /// Whether anything of a job for a plotter may have reached it: false for
    /// one that ended before its first byte. Missing on lines before 0.6.0
    /// and on any other job. Ask [`CutEntry::reached_plotter`], which knows
    /// the rated files too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reached: Option<bool>,
    /// How it went: merged in from the result lines when the log is read,
    /// never written in this line.
    #[serde(skip)]
    pub rating: Option<EntryRating>,
    /// The recipe name when the person kept this job as a recipe: merged in
    /// from the recipe lines when the log is read, never written in this
    /// line.
    #[serde(skip)]
    pub recipe: Option<String>,
    /// The notes, oldest first; removed ones left out. Merged in from the
    /// note lines when the log is read, never written in this line.
    #[serde(skip)]
    pub notes: Vec<JournalNote>,
}

/// Who wrote a note: the person in the window, or an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteBy {
    You,
    Agent,
}

/// A note on a job, besides the rating note.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JournalNote {
    /// The note's own id ([`new_id`]); a `note_removed` line names it.
    pub note: String,
    /// RFC 3339 UTC.
    pub at: String,
    pub by: NoteBy,
    pub text: String,
}

/// The angle of a blade ([`CutLog::blade_angle`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct BladeAngle {
    pub machine_id: String,
    pub blade: String,
    pub angle_deg: f64,
}

/// One line of the log file.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Line {
    Cut(Box<CutEntry>),
    /// A job that was saved as a file ([`Target::Saved`]). New in 0.5.0, and
    /// a kind of its own, so that no older FlatCraft takes it for a cut.
    SavedFile(Box<CutEntry>),
    /// An own result: the record and its local envelope.
    Result {
        record: Box<ResultRecord>,
        local: Box<Local>,
    },
    /// The angle of the blade `blade` (the id its cuts have) of a machine,
    /// for when that blade is gone: its cuts still count for one with the
    /// same angle. New in 0.5.0, and a line of its own: 0.4.0 refuses a
    /// result with a field it does not know. The first blade has the same
    /// id on every machine of a model, so the machine is in it.
    BladeAngle(BladeAngle),
    /// The person removed the result with this `local.id`.
    ResultRemoved {
        id: String,
    },
    /// The person removed the entry with this id from the journal.
    EntryRemoved {
        id: String,
    },
    /// The person put the entry with this id back.
    EntryRestored {
        id: String,
    },
    /// The person kept the entry with this id as a recipe called `name`
    /// (or renamed it).
    Recipe {
        id: String,
        name: String,
    },
    /// The entry with this id is no recipe any more.
    RecipeRemoved {
        id: String,
    },
    /// A note on the entry with this id (also one that has not ended yet).
    Note {
        id: String,
        #[serde(flatten)]
        note: JournalNote,
    },
    /// The note `note` of the entry with this id was removed.
    NoteRemoved {
        id: String,
        note: String,
    },
}

impl Line {
    /// The line of the entry `e`: its target says the kind.
    fn of(e: &CutEntry) -> Self {
        let entry = Box::new(e.clone());
        if e.is_saved_file() {
            Line::SavedFile(entry)
        } else {
            Line::Cut(entry)
        }
    }

    /// The entry this line logs, a cut or a saved file.
    fn entry(&self) -> Option<&CutEntry> {
        match self {
            Line::Cut(e) | Line::SavedFile(e) => Some(e),
            _ => None,
        }
    }

    /// Its `kind` in the file.
    fn kind(&self) -> &'static str {
        match self {
            Line::Cut(_) => "cut",
            Line::SavedFile(_) => "saved_file",
            Line::Result { .. } => "result",
            Line::BladeAngle(_) => "blade_angle",
            Line::ResultRemoved { .. } => "result_removed",
            Line::EntryRemoved { .. } => "entry_removed",
            Line::EntryRestored { .. } => "entry_restored",
            Line::Recipe { .. } => "recipe",
            Line::RecipeRemoved { .. } => "recipe_removed",
            Line::Note { .. } => "note",
            Line::NoteRemoved { .. } => "note_removed",
        }
    }

    /// The entry a recipe or note line names; `None` for other lines.
    fn journal_entry(&self) -> Option<&str> {
        match self {
            Line::Recipe { id, .. }
            | Line::RecipeRemoved { id }
            | Line::Note { id, .. }
            | Line::NoteRemoved { id, .. } => Some(id),
            _ => None,
        }
    }
}

/// The `kind` of every line this version reads, the old thumbs too. A line
/// of another kind comes from a newer FlatCraft ([`newer_lines`]).
const KNOWN_KINDS: [&str; 12] = [
    "cut",
    "saved_file",
    "result",
    "blade_angle",
    "result_removed",
    "entry_removed",
    "entry_restored",
    "recipe",
    "recipe_removed",
    "note",
    "note_removed",
    "outcome",
];

/// The log as read: the cuts, oldest first, with their ratings, and the
/// lines that were skipped.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CutLog {
    /// The cuts that are not removed, and the jobs that were saved as a file
    /// ([`CutEntry::was_cut`] tells them apart).
    pub entries: Vec<CutEntry>,
    /// The own results: removed ones dropped, a re-rating of the same
    /// `(entry, step)` replaced by the later line, and the results of a
    /// removed entry left out (so last time, last good, the cut to rate
    /// and your setting skip them).
    pub records: Vec<OwnRecord>,
    /// The entry ids whose last removal line is later than their last
    /// restore line, also ids with no cut line in this read (an archived
    /// entry).
    pub removed: std::collections::HashSet<String>,
    /// The removed entries of this read, in log order, with their ratings:
    /// the journal lists them to put back, and the blade metres
    /// ([`crate::machines::blade_cut_m`]) count them, since the knife cut
    /// them. Nothing else reads them.
    pub removed_entries: Vec<CutEntry>,
    /// Notes whose entry is not listed in this read: a job that has not
    /// ended yet (or one that never wrote its entry), by entry id, oldest
    /// first. Notes of a removed entry are not here.
    pub loose_notes: std::collections::HashMap<String, Vec<JournalNote>>,
    /// The angle of each blade that has one, by machine id and blade id:
    /// that of the last line for it.
    pub blade_angles: std::collections::HashMap<(String, String), f64>,
    /// The results (their `local.id`) whose line names no machine model,
    /// while their plotter has one by now ([`CutLog::name_models`]).
    pub named_later: HashSet<String>,
    /// One text per skipped line, like "cut-log.jsonl line 3: ...", with
    /// the reason in detail, for the window.
    pub diagnostics: Vec<String>,
    /// The same problems without the details, for agents: a reason can
    /// repeat a text of the line, such as a path.
    pub plain_diagnostics: Vec<String>,
}

impl CutEntry {
    /// True for a calibration cut ([`Calibration`]).
    pub fn is_calibration(&self) -> bool {
        self.calibration.is_some()
    }

    /// True for a cross of the assistant that lines up a mat
    /// ([`Calibration::Cross`]).
    pub fn is_cross(&self) -> bool {
        matches!(self.calibration, Some(Calibration::Cross { .. }))
    }

    /// True for a job on the test machine, which cut nothing.
    pub fn is_test(&self) -> bool {
        self.target == Target::Test
    }

    /// True for a job that was saved as a file ([`Target::Saved`]).
    pub fn is_saved_file(&self) -> bool {
        matches!(self.target, Target::Saved { .. })
    }

    /// Whether something was cut, as far as FlatCraft knows: not by a test
    /// machine job, and by a job that was saved as a file only once the
    /// person rated it, which says that they cut it.
    pub fn was_cut(&self) -> bool {
        !self.is_test() && (!self.is_saved_file() || self.rating.is_some())
    }

    /// Whether a plotter got anything of the job, so that it takes room on
    /// its sheet: `None` when nobody knows. A job that was saved as a file
    /// did once the person rated it.
    pub fn reached_plotter(&self) -> Option<bool> {
        match self.is_saved_file() {
            true => self.rating.is_some().then_some(true),
            false => self.reached,
        }
    }

    /// A cut of a design with this material: what the material's last
    /// cut, last good cut and the cut to rate are taken from. Test machine
    /// jobs never count, saved files only once they are rated.
    fn design_cut_with(&self, material_id: &str) -> bool {
        self.material_id == material_id && self.is_design_cut()
    }

    /// A cut of a design: no calibration cut, and something that
    /// [was cut](CutEntry::was_cut).
    pub fn is_design_cut(&self) -> bool {
        !self.is_calibration() && self.was_cut()
    }

    /// Whether the person can rate this entry: a cut of a design that
    /// ended done, with at least one blade step ([`PEN_NOT_RATED`]
    /// otherwise). Calibration cuts and test machine jobs say why
    /// themselves ([`CALIBRATION_NOT_RATED`], [`CROSS_NOT_RATED`],
    /// [`TEST_NOT_RATED`]), and so
    /// does a job cancelled on the plotter ([`CANCELLED_NOT_RATED`]). A job
    /// that was saved as a file can be rated: the person cuts it later. The
    /// one guard for every way to rate: nothing makes such an entry
    /// rateable later.
    pub fn rateable(&self) -> Result<(), &'static str> {
        if self.is_cross() {
            return Err(CROSS_NOT_RATED);
        }
        if self.is_calibration() {
            return Err(CALIBRATION_NOT_RATED);
        }
        if self.is_test() {
            return Err(TEST_NOT_RATED);
        }
        if self.end == Some(JobEnd::CancelledAtPlotter) {
            return Err(CANCELLED_NOT_RATED);
        }
        if self.end.as_ref().is_some_and(JobEnd::is_unknown) {
            return Err(CLOSED_WHILE_CUT);
        }
        if self.end != Some(JobEnd::Done) {
            return Err(NOT_DONE_NOT_RATED);
        }
        if !self
            .steps
            .iter()
            .any(|s| s.tool == flatcraft_core::document::Tool::Blade)
        {
            return Err(PEN_NOT_RATED);
        }
        Ok(())
    }

    /// The step at `index` is a run of a force ladder, or the rest of a
    /// step that cut one (the pattern's other lines): its squares are
    /// rated in the ladder's grid, never with the two questions.
    pub fn of_a_ladder(&self, index: usize) -> bool {
        let Some(step) = self.steps.get(index) else {
            return false;
        };
        step.ladder.is_some() || self.steps.iter().any(|s| same_ladder(s, step.step_id))
    }

    /// The runs of the force ladder whose first run is the step at
    /// `index`: the indexes in `steps` of it and the runs that follow it
    /// of the same ladder and the same document step. Empty when that
    /// step is no ladder run or not its ladder's first.
    pub fn ladder_runs(&self, index: usize) -> std::ops::Range<usize> {
        let Some(first) = self.steps.get(index).filter(|s| s.ladder.is_some()) else {
            return index..index;
        };
        let same = |s: &LoggedStep| s.ladder == first.ladder && s.step_id == first.step_id;
        if index > 0 && same(&self.steps[index - 1]) {
            return index..index;
        }
        let n = self.steps[index..].iter().take_while(|s| same(s)).count();
        index..index + n
    }
}

/// `s` is a run of a force ladder cut by the document step `step_id`.
fn same_ladder(s: &LoggedStep, step_id: Option<u32>) -> bool {
    s.ladder.is_some() && step_id.is_some() && s.step_id == step_id
}

/// A machine of the person as the cut log knows it: which cuts are its own
/// ([`Session::cuts_of`] makes it).
///
/// [`Session::cuts_of`]: crate::session::Session::cuts_of
#[derive(Debug, Clone, PartialEq)]
pub struct Here {
    /// The machine; `None` for a preset no machine uses.
    pub machine: Option<MachineId>,
    /// The other machines in the list: their cuts are theirs.
    pub others: HashSet<MachineId>,
    /// One of them is of the same plotter model.
    pub twin: bool,
    /// The presets of its plotter model, its own ones too.
    pub presets: BTreeSet<String>,
    /// Its material machine, as a result names it; "" without one.
    pub model: String,
    /// The language it is sent now.
    pub language: CutLanguage,
    /// It writes files.
    pub file: bool,
    /// What its preset takes now.
    pub speed: [u8; 2],
    pub force: [u8; 2],
    pub passes: [u32; 2],
}

/// The blade a material was last cut well with
/// ([`CutLog::blade_that_worked`]).
#[derive(Debug, Clone, PartialEq)]
pub struct WorkedBlade {
    /// The id its cuts have. An entry without one is of the blade that was
    /// there first ([`crate::machine_tools::FIRST_BLADE`]).
    pub blade: String,
    /// Its name and its angle then, as far as the log knows them.
    pub name: Option<String>,
    pub angle_deg: Option<f64>,
    /// When the cut ended, RFC 3339 UTC.
    pub date: String,
    pub whose: Whose,
}

/// Whose a cut is, seen from one machine ([`Here::whose`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whose {
    /// This machine's own.
    Own,
    /// Of the same model, and of no other machine in the list: its machine is
    /// gone, or the entry names none.
    Unclaimed,
}

impl Here {
    /// Whose the cut `e` is; `model` is the machine model of its rating. `None`
    /// for a cut that says nothing about this machine. The preset may be
    /// another one by now, the plotter model and the language may not. Two
    /// plotters of one model press differently, so a cut of another machine in
    /// the list is never one of this one, and neither is an entry that names no
    /// machine while such a [twin](Here::twin) is there: it may be the twin's.
    pub fn whose(&self, e: &CutEntry, model: &str) -> Option<Whose> {
        if e.language != self.language {
            return None;
        }
        let same_preset = self.presets.contains(&e.plotter_id);
        let (is, whose) = match &e.machine_id {
            Some(m) if self.machine.as_ref() == Some(m) => {
                (same_preset || model == self.model, Whose::Own)
            }
            Some(m) if self.others.contains(m) => return None,
            None if self.twin => return None,
            // Its own preset may be gone with the machine.
            _ => {
                let file = matches!(e.target, Target::File { .. });
                let same_model = !model.is_empty() && model == self.model && file == self.file;
                (same_preset || same_model, Whose::Unclaimed)
            }
        };
        is.then_some(whose)
    }

    /// Whether the preset takes the values of `e` now. An HPGL cutter gets
    /// only the passes of it.
    fn takes(&self, e: &CutEntry) -> bool {
        let within = |v: u8, r: [u8; 2]| (r[0]..=r[1]).contains(&v);
        let [lo, hi] = self.passes;
        (lo.max(1)..=hi).contains(&e.passes)
            && (e.language == CutLanguage::Hpgl
                || (within(e.speed, self.speed) && within(e.force, self.force)))
    }
}

impl CutLog {
    /// Gives the results that name no machine model the one their plotter
    /// has now: `model_of` says it for the cut a result rates, with the
    /// first blade of that model. The first blade of such a plotter had
    /// no id of the material data then, so it gets that, too. The file stays
    /// as it is.
    ///
    /// They count from now on where cuts are counted, the fit too. "Your
    /// setting" never reads them ([`CutLog::named_later`]): the person never
    /// saw one on that plotter.
    pub(crate) fn name_models(
        &mut self,
        model_of: impl Fn(Option<&CutEntry>) -> Option<(String, String)>,
    ) {
        if self.records.iter().all(|r| !r.record.machine.is_empty()) {
            return;
        }
        let entries: HashMap<&str, &CutEntry> =
            self.entries.iter().map(|e| (e.id.as_str(), e)).collect();
        for r in &mut self.records {
            if !r.record.machine.is_empty() {
                continue;
            }
            let entry = r.local.entry.as_deref().and_then(|id| entries.get(id));
            let Some((model, first)) = model_of(entry.copied()) else {
                continue;
            };
            r.record.machine = model;
            if r.record.blade.is_empty() || r.record.blade == crate::machine_tools::FIRST_BLADE {
                let key = |blade: &str| (r.local.machine_id.clone(), blade.to_string());
                let was = self
                    .blade_angles
                    .get(&key(crate::machine_tools::FIRST_BLADE));
                if let Some(deg) = was.copied() {
                    self.blade_angles.entry(key(&first)).or_insert(deg);
                }
                r.record.blade = first;
            }
            self.named_later.insert(r.local.id.clone());
        }
    }

    /// The angle the blade `blade` (a blade id of a cut) of the machine
    /// `machine_id` had when it last cut or was rated, when it was known. A blade
    /// that is still there has the one in the machine's list.
    pub fn blade_angle(&self, machine_id: &str, blade: &str) -> Option<f64> {
        let key = (machine_id.to_string(), blade.to_string());
        self.blade_angles.get(&key).copied()
    }

    /// The own results, oldest first.
    pub fn records(&self) -> &[OwnRecord] {
        &self.records
    }

    /// The entry with this id.
    pub fn get(&self, id: &str) -> Option<&CutEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// The cut "Rate the cut of ..." asks about for this material: the
    /// newest design cut nobody rated yet that can be rated
    /// ([`CutEntry::rateable`]).
    pub fn to_rate(&self, material_id: &str) -> Option<&CutEntry> {
        self.entries
            .iter()
            .rev()
            .find(|e| e.design_cut_with(material_id) && e.rating.is_none() && e.rateable().is_ok())
    }

    /// The newest design cut with this material whose primary step (step
    /// 0, the one the entry's own fields name) was rated worked (a rated
    /// force ladder whose first run is step 0 is no such rating): the
    /// troubleshooter's "Last good cut with this material".
    pub fn last_good(&self, material_id: &str) -> Option<&CutEntry> {
        // An export's values were the other app's.
        self.last_good_where(material_id, |_, r| !r.machine.is_empty())
    }

    /// The newest good cut with this material on the machine `here` that its
    /// preset can cut again and, when both `intent` and the entry's
    /// `cut_intent` are set, of that cut intent. An older cut that fits is
    /// found when the newest one does not.
    ///
    /// The machine's own cuts come first: a machine that was removed says
    /// nothing any more once this one has a good cut of its own, not even when
    /// its preset does not take that one now. Only without one an
    /// [unclaimed](Whose::Unclaimed) cut counts, as after a machine was removed
    /// and added again.
    pub fn last_good_here(
        &self,
        material_id: &str,
        here: &Here,
        intent: Option<CutIntent>,
    ) -> Option<&CutEntry> {
        let newest = |whose: Whose, fits: bool| {
            self.last_good_where(material_id, |e, r| {
                // An export's values were the other app's; an HPGL cutter has
                // no material machine either.
                (!r.machine.is_empty() || e.language == CutLanguage::Hpgl)
                    && here.whose(e, &r.machine) == Some(whose)
                    && (!fits || here.takes(e))
                    && match (intent, e.cut_intent) {
                        (Some(want), Some(was)) => want == was,
                        _ => true,
                    }
            })
        };
        match newest(Whose::Own, false) {
            Some(_) => newest(Whose::Own, true),
            None => newest(Whose::Unclaimed, true),
        }
    }

    /// [`CutLog::last_good_here`] for the step `step`. A pen step has none: a
    /// blade's values are nothing for a pen.
    pub fn last_good_for(
        &self,
        step: &Step,
        here: &Here,
        intent: Option<CutIntent>,
    ) -> Option<&CutEntry> {
        (step.tool == Tool::Blade)
            .then(|| self.last_good_here(&step.material_id, here, intent))
            .flatten()
    }

    /// The newest design cut with this material whose step 0 was rated
    /// worked and that `keep` takes, with the record of that rating.
    fn last_good_where(
        &self,
        material_id: &str,
        keep: impl Fn(&CutEntry, &ResultRecord) -> bool,
    ) -> Option<&CutEntry> {
        self.entries.iter().rev().find(|e| {
            e.design_cut_with(material_id)
                && self.records.iter().any(|r| {
                    r.local.entry.as_deref() == Some(e.id.as_str())
                        && r.local.step == Some(0)
                        && r.record.origin == RecordOrigin::Send
                        && r.record.cut.iter().any(|c| c.result == CutResult::Worked)
                        && keep(e, &r.record)
                })
        })
    }

    /// The blade of the newest cut of this material on the machine `here`
    /// that the person rated "Worked", a force ladder with such a square too:
    /// what a step without a picked blade takes. Every step of a job counts,
    /// of several the last one. Other ratings and cuts nobody rated change
    /// nothing, and neither do results that were typed in: nothing was cut
    /// from here. As for [`CutLog::last_good_here`] the machine's own cuts come
    /// first, else those of a machine that is gone. A linked own product and
    /// its shipped product count as one ([`Materials::canonical`]).
    pub fn blade_that_worked(
        &self,
        materials: &Materials,
        material_id: &str,
        here: &Here,
    ) -> Option<WorkedBlade> {
        let id = materials.canonical(material_id);
        // By entry: its last step that worked, with the machine model.
        let mut worked: HashMap<&str, (u32, &str)> = HashMap::new();
        for r in &self.records {
            let (Some(entry), Some(step)) = (r.local.entry.as_deref(), r.local.step) else {
                continue;
            };
            let cut_here = matches!(r.record.origin, RecordOrigin::Send | RecordOrigin::Ladder);
            if cut_here
                && r.record.cut.iter().any(|c| c.result == CutResult::Worked)
                && materials.canonical(&r.local.material) == id
            {
                let last = worked.entry(entry).or_insert((step, &r.record.machine));
                last.0 = last.0.max(step);
            }
        }
        if worked.is_empty() {
            return None;
        }
        let newest = |whose: Whose| {
            self.entries.iter().rev().find_map(|e| {
                let (step, model) = worked.get(e.id.as_str())?;
                if !e.is_design_cut() || here.whose(e, model) != Some(whose) {
                    return None;
                }
                let step = e.steps.get(*step as usize)?;
                let first = || crate::machine_tools::FIRST_BLADE.to_string();
                let blade = step.blade.clone().unwrap_or_else(first);
                let machine = e.machine_id.as_ref().map_or("", |m| m.0.as_str());
                Some(WorkedBlade {
                    angle_deg: self.blade_angle(machine, &blade),
                    blade,
                    name: step.blade_name.clone(),
                    date: e.date.clone(),
                    whose,
                })
            })
        };
        newest(Whose::Own).or_else(|| newest(Whose::Unclaimed))
    }

    /// True when the log has a cut with this material, a calibration cut
    /// too (a test machine job is none, nor is a saved file nobody rated):
    /// the material picker suggests a
    /// test cut for one that was never cut. A linked own product and its
    /// shipped product count as one ([`Materials::canonical`]).
    pub fn has_cut(&self, materials: &Materials, material_id: &str) -> bool {
        let id = materials.canonical(material_id);
        self.entries
            .iter()
            .any(|e| e.was_cut() && materials.canonical(&e.material_id) == id)
    }

    /// The design cut the Job card recalls for this material: the newest
    /// with a rated step of the design, else the newest. A force ladder
    /// alone is never one, rated or not: its squares are tries, not the
    /// cut.
    pub fn last_time(&self, material_id: &str) -> Option<&CutEntry> {
        let mut with_material = self.entries.iter().rev().filter(|e| {
            e.design_cut_with(material_id) && (0..e.steps.len()).any(|i| !e.of_a_ladder(i))
        });
        let newest = with_material.clone().next();
        with_material
            .find(|e| {
                e.rating
                    .as_ref()
                    .is_some_and(|r| r.steps.iter().any(|(i, _)| !e.of_a_ladder(*i as usize)))
            })
            .or(newest)
    }
}

/// The day of an RFC 3339 UTC time (as the log writes them) at
/// `offset_secs` east of UTC, like "2026-11-27" for
/// "2026-11-26T23:30:00Z" at UTC+1. A text that is not such a time shows
/// its first ten characters.
pub fn day_at(date: &str, offset_secs: i32) -> String {
    let Some(secs) = seconds(date) else {
        return date.get(..10).unwrap_or(date).to_string();
    };
    let local = secs + i64::from(offset_secs);
    let (y, m, d) = crate::commands::sources::civil_from_days(local.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// The local day of an RFC 3339 time for a sentence: "12 Dec", and "12 Dec
/// 2025" when that is not the year of `now`. A text that is not a time stays.
pub fn day_in_words(date: &str, now: jiff::Timestamp, tz: &jiff::tz::TimeZone) -> String {
    let Ok(at) = date.parse::<jiff::Timestamp>() else {
        return date.to_string();
    };
    let at = tz.to_datetime(at);
    let this_year = at.year() == tz.to_datetime(now).year();
    let words = if this_year { "%-d %b" } else { "%-d %b %Y" };
    at.strftime(words).to_string()
}

/// Seconds since 1970 of an RFC 3339 UTC time as the log writes them;
/// `None` for any other text.
pub(crate) fn seconds(date: &str) -> Option<i64> {
    let num = |r: std::ops::Range<usize>| date.get(r).and_then(|t| t.parse::<i64>().ok());
    let (Some(y), Some(m), Some(d), Some(h), Some(min), Some(sec)) = (
        num(0..4),
        num(5..7),
        num(8..10),
        num(11..13),
        num(14..16),
        num(17..19),
    ) else {
        return None;
    };
    if date.get(10..11) != Some("T") || !date.ends_with('Z') || !(1..=12).contains(&m) {
        return None;
    }
    Some(days_from_civil(y, m, d) * 86_400 + h * 3600 + min * 60 + sec)
}

/// Days since 1970-01-01 of a date (Howard Hinnant's days-from-civil
/// algorithm, proleptic Gregorian calendar).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The log file in `config_dir`.
pub fn path(config_dir: &Path) -> PathBuf {
    config_dir.join(FILE)
}

/// The folder beside the log that holds the journal archives: what a
/// compaction drops from the log ([`compact`]), one file per year.
pub const ARCHIVE_DIR: &str = "journal";

/// The archive of `year`: `<config>/journal/archive-<year>.jsonl`.
pub fn archive_path(config_dir: &Path, year: i32) -> PathBuf {
    config_dir
        .join(ARCHIVE_DIR)
        .join(format!("archive-{year}.jsonl"))
}

/// The archives that exist, oldest year first. A name that is not
/// `archive-<year>.jsonl` with the year in digits, and anything that is
/// not a file, is ignored.
pub fn archive_files(config_dir: &Path) -> Vec<(i32, PathBuf)> {
    list_archives(config_dir).unwrap_or_default()
}

/// [`archive_files`], with the error when the folder exists but cannot be
/// listed. No folder is no error.
fn list_archives(config_dir: &Path) -> std::io::Result<Vec<(i32, PathBuf)>> {
    let dir = match std::fs::read_dir(config_dir.join(ARCHIVE_DIR)) {
        Ok(dir) => dir,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut files: Vec<(i32, PathBuf)> = dir
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| {
            let name = e.file_name();
            let year = name
                .to_str()?
                .strip_prefix("archive-")?
                .strip_suffix(".jsonl")?;
            (year.len() == 4).then_some(())?;
            Some((year_of(year)?, e.path()))
        })
        .collect();
    files.sort();
    Ok(files)
}

/// The year of a text that starts with it in four digits, like the date of
/// an entry or the `at` of a result.
fn year_of(text: &str) -> Option<i32> {
    let year = text.get(..4)?;
    year.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| year.parse().ok())
        .flatten()
}

/// The folder beside the log that holds the job pictures.
pub const THUMBNAIL_DIR: &str = "cut-log-thumbnails";

/// The picture file of `entry`, when it has one. A name that is not a
/// plain file name is ignored.
pub fn thumbnail_path(config_dir: &Path, entry: &CutEntry) -> Option<PathBuf> {
    let name = entry.thumbnail.as_deref()?;
    let plain = !name.is_empty()
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    plain.then(|| config_dir.join(THUMBNAIL_DIR).join(name))
}

/// Stores `png` as the picture of the entry with id `entry_id` and returns
/// its file name for [`CutEntry::thumbnail`].
pub fn write_thumbnail(config_dir: &Path, entry_id: &str, png: &[u8]) -> std::io::Result<String> {
    let dir = config_dir.join(THUMBNAIL_DIR);
    std::fs::create_dir_all(&dir)?;
    let name = format!("{entry_id}.png");
    flatcraft_device::fsio::write_atomic(&dir.join(&name), png)?;
    Ok(name)
}

/// Now, RFC 3339 UTC.
pub fn now() -> String {
    crate::commands::sources::rfc3339(SystemTime::now()).unwrap_or_default()
}

/// A new entry id: the time in nanoseconds and a counter, so two sends in
/// the same instant still differ.
pub fn new_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("{nanos:x}-{}", COUNTER.fetch_add(1, Ordering::Relaxed))
}

/// Reads the log in `config_dir`. A missing file is an empty log; a file
/// that cannot be read is an empty log with a diagnostic. Of a file larger
/// than 16 MB only the newest part is read; compaction keeps the log well
/// below that. The archives are not read: [`read_all`] reads them too.
pub fn read(config_dir: &Path) -> CutLog {
    let mut reader = Reader::new(&KNOWN_KINDS);
    match read_tail(&path(config_dir)) {
        Ok(Some(t)) => reader.feed(&t, FILE),
        Ok(None) => return CutLog::default(),
        Err(e) => {
            reader.unreadable(FILE, &e);
            return reader.log;
        }
    }
    reader.finish()
}

/// Reads the whole journal: the log in full and every archive
/// ([`archive_files`]), with no size cap. It takes no lock, so it runs off
/// the UI thread and off the session lock.
///
/// The lines count as if the archives came first, oldest year first, then
/// the log: the later line wins, so a removal or restore in the log beats
/// one in an archive. A cut id read twice (in an archive and the log after
/// a crash, or twice in archives after a retried compaction) is one entry:
/// the copy read last, and a note read twice is one. The log is read
/// before the archives are listed, so
/// an entry a compaction moves meanwhile is read twice, never not at all.
/// A file that cannot be read gives a diagnostic and the others still
/// count. Diagnostics name the file, like
/// `journal/archive-2025.jsonl line 3 was skipped (damaged)`.
///
/// The archives are read without the lock: a read during a compaction can
/// see a half-written last archive line once (a false "damaged"
/// diagnostic; the entry is not lost, its log copy was read first).
pub fn read_all(config_dir: &Path) -> CutLog {
    let mut reader = Reader {
        one_per_id: true,
        ..Reader::new(&KNOWN_KINDS)
    };
    let log = read_whole(&path(config_dir));
    let archives = list_archives(config_dir).unwrap_or_else(|e| {
        let plain = "The journal folder could not be read, so older jobs are missing.";
        reader.log.diagnostics.push(format!("{plain} ({e})"));
        reader.log.plain_diagnostics.push(plain.to_string());
        Vec::new()
    });
    for (year, file) in archives {
        let label = format!("{ARCHIVE_DIR}/archive-{year}.jsonl");
        match read_whole(&file) {
            Ok(Some(t)) => reader.feed(&t, &label),
            Ok(None) => {}
            Err(e) => reader.unreadable(&label, &e),
        }
    }
    match log {
        Ok(Some(t)) => reader.feed(&t, FILE),
        Ok(None) => {}
        Err(e) => reader.unreadable(FILE, &e),
    }
    reader.finish()
}

/// The text of `file`, all of it. `None` when there is no file.
fn read_whole(file: &Path) -> std::io::Result<Option<String>> {
    match std::fs::read(file) {
        Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Reads journal files, in the order their lines count, into one
/// [`CutLog`].
struct Reader {
    /// The kinds of line it reads. A line of another kind is a newer
    /// FlatCraft's.
    known: &'static [&'static str],
    log: CutLog,
    /// The ids of the removed results.
    removed_results: std::collections::HashSet<String>,
    /// Lines of the old thumbs.
    old_ratings: usize,
    /// A cut id read twice is one entry, the copy read last.
    one_per_id: bool,
    /// Each entry's recipe name by the last recipe or recipe removal line
    /// read, `None` for a removal.
    recipes: std::collections::HashMap<String, Option<String>>,
    /// The note lines, in read order, with their entry ids.
    notes: Vec<(String, JournalNote)>,
    /// The removed notes: (entry id, note id).
    removed_notes: std::collections::HashSet<(String, String)>,
}

impl Reader {
    fn new(known: &'static [&'static str]) -> Self {
        Reader {
            known,
            log: CutLog::default(),
            removed_results: HashSet::new(),
            old_ratings: 0,
            one_per_id: false,
            recipes: HashMap::new(),
            notes: Vec::new(),
            removed_notes: HashSet::new(),
        }
    }

    /// The file `label` could not be read.
    fn unreadable(&mut self, label: &str, e: &std::io::Error) {
        self.log
            .diagnostics
            .push(format!("{label} cannot be read: {e}"));
        self.log
            .plain_diagnostics
            .push(format!("{label} cannot be read"));
    }

    /// The lines of the file `label`, which count after those fed before.
    fn feed(&mut self, text: &str, label: &str) {
        let log = &mut self.log;
        let mut newer = 0;
        for (i, line) in text.lines().enumerate() {
            let n = i + 1;
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<Line>(line) {
                Ok(l) if !self.known.contains(&l.kind()) => newer += 1,
                Ok(Line::Cut(e)) => log.entries.push(*e),
                Ok(Line::SavedFile(e)) if e.is_saved_file() => log.entries.push(*e),
                // A hand edit: with another target it would count as a cut.
                Ok(Line::SavedFile(_)) => {
                    log.diagnostics.push(format!(
                        "{label} line {n} was skipped: a saved file needs the target \"saved\""
                    ));
                    log.plain_diagnostics.push(damaged(label, n));
                }
                Ok(Line::Result { record, local }) => {
                    if record.schema > flatcraft_materials::SCHEMA {
                        log.diagnostics.push(format!(
                            "{label} line {n} was skipped: the result is schema {}, but this FlatCraft reads {}",
                            record.schema,
                            flatcraft_materials::SCHEMA
                        ));
                        log.plain_diagnostics.push(damaged(label, n));
                    } else {
                        // A re-rating of the same step replaces this one
                        // in `finish`.
                        log.records.push(OwnRecord {
                            record: *record,
                            local: *local,
                        });
                    }
                }
                // In line order over every file, so a corrected angle wins.
                Ok(Line::BladeAngle(a)) => {
                    log.blade_angles
                        .insert((a.machine_id, a.blade), a.angle_deg);
                }
                Ok(Line::ResultRemoved { id }) => {
                    self.removed_results.insert(id);
                }
                // In line order, so the later of a removal and a restore wins.
                Ok(Line::EntryRemoved { id }) => {
                    log.removed.insert(id);
                }
                Ok(Line::EntryRestored { id }) => {
                    log.removed.remove(&id);
                }
                // In line order over every file, so the later line wins.
                Ok(Line::Recipe { id, name }) => {
                    self.recipes.insert(id, Some(name));
                }
                Ok(Line::RecipeRemoved { id }) => {
                    self.recipes.insert(id, None);
                }
                Ok(Line::Note { id, note }) => self.notes.push((id, note)),
                Ok(Line::NoteRemoved { id, note }) => {
                    self.removed_notes.insert((id, note));
                }
                Err(_) if old_rating(line) => self.old_ratings += 1,
                Err(_) if newer_kind(line, self.known) => newer += 1,
                Err(e) => {
                    log.diagnostics
                        .push(format!("{label} line {n} was skipped: {e}"));
                    log.plain_diagnostics.push(damaged(label, n));
                }
            }
        }
        if newer > 0 {
            let text = newer_lines(label, newer);
            log.diagnostics.push(text.clone());
            log.plain_diagnostics.push(text);
        }
    }

    /// The log of every line fed: ratings merged into their entries,
    /// removed entries and their results set apart.
    fn finish(self) -> CutLog {
        let Reader {
            known: _,
            mut log,
            removed_results,
            old_ratings,
            one_per_id,
            recipes,
            notes,
            removed_notes,
        } = self;
        if one_per_id {
            let mut seen = std::collections::HashSet::new();
            let mut entries = std::mem::take(&mut log.entries);
            entries.reverse();
            entries.retain(|e| seen.insert(e.id.clone()));
            entries.reverse();
            log.entries = entries;
        }
        // A re-rating of a step replaces the earlier ones: the last
        // record of each (entry, step) stays, where it was read.
        let mut rated = std::collections::HashSet::new();
        log.records.reverse();
        log.records
            .retain(|r| match (&r.local.entry, r.local.step) {
                (Some(entry), Some(step)) => rated.insert((entry.clone(), step)),
                _ => true,
            });
        log.records.reverse();
        log.records
            .retain(|r| !removed_results.contains(&r.local.id));
        if old_ratings > 0 {
            let text = if old_ratings == 1 {
                "1 old rating was skipped".to_string()
            } else {
                format!("{old_ratings} old ratings were skipped")
            };
            log.diagnostics.push(text.clone());
            log.plain_diagnostics.push(text);
        }
        // Each entry's rating, from its result lines. The first entry of
        // an id, as `CutLog::get` finds it.
        let by_id: std::collections::HashMap<&str, &CutEntry> = log
            .entries
            .iter()
            .rev()
            .map(|e| (e.id.as_str(), e))
            .collect();
        let mut ratings: std::collections::HashMap<&str, EntryRating> = Default::default();
        for r in &log.records {
            let (Some(entry), Some(step)) = (r.local.entry.as_deref(), r.local.step) else {
                continue;
            };
            let rating = ratings.entry(entry).or_insert(EntryRating {
                steps: Vec::new(),
                note: String::new(),
            });
            let runs = by_id.get(entry).map(|e| {
                e.ladder_runs(step as usize)
                    .map(|i| (i as u32, e.steps[i].force))
                    .collect::<Vec<_>>()
            });
            for c in &r.record.cut {
                // A ladder square names the run of its force.
                let at = match r.record.origin {
                    RecordOrigin::Ladder => runs
                        .as_ref()
                        .and_then(|runs| runs.iter().find(|(_, f)| *f == c.force))
                        .map_or(step, |(i, _)| *i),
                    _ => step,
                };
                rating.steps.push((at, c.result));
            }
            if !r.local.note.is_empty() {
                rating.note.clone_from(&r.local.note);
            }
        }
        for rating in ratings.values_mut() {
            rating.steps.sort_by_key(|(i, _)| *i);
        }
        for e in &mut log.entries {
            e.rating = ratings.get(e.id.as_str()).cloned();
        }
        // Recipes and notes, before removed entries leave, so a removed
        // entry's copy keeps them for Undo and Put back. A note read twice
        // (its lines in an archive and the log after a crash) is one, where
        // it was read first.
        let mut seen_notes = std::collections::HashSet::new();
        let mut notes_of: std::collections::HashMap<String, Vec<JournalNote>> = Default::default();
        for (id, note) in notes {
            if removed_notes.contains(&(id.clone(), note.note.clone()))
                || !seen_notes.insert((id.clone(), note.note.clone()))
            {
                continue;
            }
            notes_of.entry(id).or_default().push(note);
        }
        for e in &mut log.entries {
            e.recipe = recipes.get(&e.id).cloned().flatten();
            e.notes = notes_of.remove(&e.id).unwrap_or_default();
        }
        // The notes of an entry no file lists: a job still running, or one
        // that never wrote its entry. Those of a removed entry go nowhere.
        notes_of.retain(|id, _| !log.removed.contains(id));
        log.loose_notes = notes_of;
        // Removed entries leave, with their ratings merged, and so do their
        // results.
        if !log.removed.is_empty() {
            let (removed, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut log.entries)
                .into_iter()
                .partition(|e| log.removed.contains(&e.id));
            log.entries = kept;
            log.removed_entries = removed;
            let gone = &log.removed;
            log.records
                .retain(|r| !r.local.entry.as_ref().is_some_and(|e| gone.contains(e)));
        }
        log
    }
}

/// A line of the old thumbs (`"kind":"outcome"`), which is not read.
fn old_rating(line: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(line)
        .is_ok_and(|v| v.get("kind").and_then(serde_json::Value::as_str) == Some("outcome"))
}

/// A JSON object whose string `kind` is not one of `known`: a line of a
/// newer FlatCraft.
fn newer_kind(line: &str, known: &[&str]) -> bool {
    serde_json::from_str::<serde_json::Value>(line).is_ok_and(|v| {
        v.get("kind")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|k| !known.contains(&k))
    })
}

/// The lines of the file `file` that a newer FlatCraft wrote, which this
/// version skipped: one text for all of them, like
/// "cut-log.jsonl: 3 lines from a newer FlatCraft were skipped".
pub fn newer_lines(file: &str, n: usize) -> String {
    if n == 1 {
        format!("{file}: 1 line from a newer FlatCraft was skipped")
    } else {
        format!("{file}: {n} lines from a newer FlatCraft were skipped")
    }
}

/// A skipped line of the file `label`, said without its content.
fn damaged(label: &str, n: usize) -> String {
    format!("{label} line {n} was skipped (damaged)")
}

/// The file's text, or its newest [`MAX_READ_BYTES`] from the first whole
/// line on. `None` when there is no file.
fn read_tail(file: &Path) -> std::io::Result<Option<String>> {
    let mut f = match std::fs::File::open(file) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let len = f.metadata()?.len();
    let start = len.saturating_sub(MAX_READ_BYTES);
    f.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    f.take(MAX_READ_BYTES).read_to_end(&mut bytes)?;
    if start > 0 {
        // The first line is likely cut in two: start after it.
        let cut = bytes
            .iter()
            .position(|b| *b == b'\n')
            .map_or(bytes.len(), |p| p + 1);
        bytes.drain(..cut);
    }
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

/// Makes a log larger than [`COMPACT_ABOVE_BYTES`] small again, down to
/// about [`COMPACT_TO_BYTES`]. The newest [`KEEP_PER_MATERIAL`] cuts of
/// each material that are not removed from the journal always stay, and as
/// many of the newest saved files, which are cuts in all that follows. Of
/// the older ones, the oldest unrated cuts go first, then, only if that is
/// not enough, the oldest rated ones (a cut is rated when a result line
/// names it).
///
/// What goes is moved, not lost: the dropped cut lines and the superseded
/// and removed result lines (with the removal line) are appended to the
/// journal archive of their year ([`archive_path`]) before the log is
/// rewritten, in their order and as they were written. The year is the
/// entry's date year: a result goes with the entry it names, else with its
/// own `local.at`, else this year. If an archive cannot be written,
/// nothing is trimmed and the error is returned.
///
/// The recipe and note lines of a dropped cut go with it, into its archive
/// right after its cut line, in file order: everything that reads them
/// reads the archives too ([`read_all`]). Those of an entry with no cut
/// line in the log (an archived entry, a running job, a job that never
/// logged) stay.
///
/// What stays: result lines that `read` counts (also when their cut goes),
/// the angles of the blades, the last removal or restore line of each entry (superseded ones go
/// nowhere: `read` must know every removed entry, archived or not), and a
/// line this version cannot read. Lines of the old thumbs
/// (`"kind":"outcome"`) go nowhere. The kept lines stay in their order and
/// as they were written. The file is replaced crash-safely, so a crash
/// leaves the old log or the new one; a crash between the archive and the
/// rewrite may leave lines in both, which the journal reads once.
///
/// A log that cannot shrink to the target is only rewritten (and archives
/// nothing) when that frees at least the room between the two limits, so
/// a log of cuts that all must stay is not rewritten on every append. Such
/// an attempt is noted in the lock file (`lock`, its log size), and the
/// log is read in full again only once it has grown by that room, so it is
/// not read on every append either. A compaction that failed (an archive
/// or the rewrite) is noted the same way, so the next append neither
/// archives the same lines again nor reads the whole log again. The caller holds the log lock
/// ([`LOCK_FILE`]).
fn compact(config_dir: &Path, file: &Path, lock: &mut std::fs::File) -> std::io::Result<()> {
    let len = std::fs::metadata(file)?.len();
    if len <= COMPACT_ABOVE_BYTES {
        return Ok(());
    }
    let step = COMPACT_ABOVE_BYTES - COMPACT_TO_BYTES;
    if last_attempt(lock).is_some_and(|last| len < last.saturating_add(step)) {
        return Ok(());
    }
    #[cfg(test)]
    tests::FULL_READS.with(|n| n.set(n.get() + 1));
    let text = String::from_utf8_lossy(&std::fs::read(file)?).into_owned();
    let lines: Vec<(&str, Option<Line>)> = text
        .lines()
        .map(|l| (l, serde_json::from_str::<Line>(l).ok()))
        .collect();
    // Which result lines `read` still counts, by the same rules: a later
    // rating of the same (entry, step) replaces an earlier one, and a
    // removal drops its result. Only those lines stay, so what `read`
    // returns is the same before and after.
    let removed_ids: std::collections::HashSet<&str> = lines
        .iter()
        .filter_map(|(_, l)| match l {
            Some(Line::ResultRemoved { id }) => Some(id.as_str()),
            _ => None,
        })
        .collect();
    let mut live: Vec<usize> = Vec::new();
    for (i, (_, line)) in lines.iter().enumerate() {
        if let Some(Line::Result { record, local }) = line
            && record.schema <= flatcraft_materials::SCHEMA
        {
            if let (Some(entry), Some(step)) = (&local.entry, local.step) {
                live.retain(|&j| match &lines[j].1 {
                    Some(Line::Result { local: other, .. }) => {
                        !(other.entry.as_ref() == Some(entry) && other.step == Some(step))
                    }
                    _ => true,
                });
            }
            live.push(i);
        }
    }
    live.retain(|&j| match &lines[j].1 {
        Some(Line::Result { local, .. }) => !removed_ids.contains(local.id.as_str()),
        _ => true,
    });
    // A removal goes only with a result this version read and dropped; any
    // other removal (it may name a line only a newer FlatCraft reads) stays.
    let read_ids: std::collections::HashSet<&str> = lines
        .iter()
        .filter_map(|(_, l)| match l {
            Some(Line::Result { record, local })
                if record.schema <= flatcraft_materials::SCHEMA =>
            {
                Some(local.id.as_str())
            }
            _ => None,
        })
        .collect();
    // The cuts a result line that stays names.
    let rated: std::collections::HashSet<&str> = live
        .iter()
        .filter_map(|&j| match &lines[j].1 {
            Some(Line::Result { local, .. }) => local.entry.as_deref(),
            _ => None,
        })
        .collect();
    // The cuts, oldest first: id, bytes, rated, and whether it is one of
    // the newest of its material or a rated HPGL cut. A rated HPGL cut
    // stays with its result line, which never leaves the log: "Your
    // setting" tells an HPGL record by its entry in the log (ruling X2).
    struct Cut<'a> {
        id: &'a str,
        bytes: u64,
        rated: bool,
        keep: bool,
    }
    let line_bytes = |i: usize| lines[i].0.len() as u64 + 1;
    // The recipe and note lines of each cut of the log, in file order: they
    // go where their cut goes. Lines of an entry with no cut line here (an
    // archived entry, a running job) stay in the log.
    let logged: std::collections::HashSet<&str> = lines
        .iter()
        .filter_map(|(_, l)| match l {
            Some(l) => l.entry().map(|e| e.id.as_str()),
            None => None,
        })
        .collect();
    let mut attached: std::collections::HashMap<&str, Vec<usize>> = Default::default();
    for (i, (_, line)) in lines.iter().enumerate() {
        if let Some(id) = line.as_ref().and_then(Line::journal_entry)
            && logged.contains(id)
        {
            attached.entry(id).or_default().push(i);
        }
    }
    // The removed entries, as `read` finds them: the later of a removal and
    // a restore wins. They are not among the newest kept per material, so
    // they never push out a cut that is still shown, and a removed rated HPGL
    // cut is not kept.
    let mut removed_entries: std::collections::HashSet<&str> = Default::default();
    for (_, line) in &lines {
        match line {
            Some(Line::EntryRemoved { id }) => {
                removed_entries.insert(id.as_str());
            }
            Some(Line::EntryRestored { id }) => {
                removed_entries.remove(id.as_str());
            }
            _ => {}
        }
    }
    let mut counted: std::collections::HashSet<&str> = Default::default();
    let mut cuts: Vec<Cut> = Vec::new();
    for (i, (_, line)) in lines.iter().enumerate() {
        if let Some(e) = line.as_ref().and_then(Line::entry) {
            // The attached lines move once, with the first cut of a
            // duplicated id.
            let with = if counted.insert(e.id.as_str()) {
                attached
                    .get(e.id.as_str())
                    .map_or(0, |a| a.iter().map(|&j| line_bytes(j)).sum::<u64>())
            } else {
                0
            };
            cuts.push(Cut {
                id: e.id.as_str(),
                bytes: line_bytes(i) + with,
                rated: rated.contains(e.id.as_str()),
                keep: e.language == CutLanguage::Hpgl
                    && rated.contains(e.id.as_str())
                    && !removed_entries.contains(e.id.as_str()),
            });
        }
    }
    // Saved files count apart: they never push out a cut.
    let mut per_material: std::collections::HashMap<(&str, bool), usize> = Default::default();
    let materials: Vec<(&str, bool)> = lines
        .iter()
        .filter_map(|(_, l)| l.as_ref()?.entry())
        .map(|e| (e.material_id.as_str(), e.is_saved_file()))
        .collect();
    for (cut, material) in cuts.iter_mut().zip(&materials).rev() {
        if removed_entries.contains(cut.id) {
            continue;
        }
        let seen = per_material.entry(*material).or_default();
        *seen += 1;
        cut.keep |= *seen <= KEEP_PER_MATERIAL;
    }
    // The result lines that stay count too: they never go.
    let mut total: u64 = cuts.iter().map(|c| c.bytes).sum::<u64>()
        + live.iter().map(|&j| line_bytes(j)).sum::<u64>();
    let mut drop = std::collections::HashSet::new();
    for rated in [false, true] {
        for c in cuts.iter().filter(|c| c.rated == rated && !c.keep) {
            if total <= COMPACT_TO_BYTES {
                break;
            }
            total -= c.bytes;
            drop.insert(c.id);
        }
    }
    // Where a line that leaves the log goes: the archive of its entry's
    // year (a cut's own date; a result's entry, else its own `at`; a
    // result removal with its result), else of this year.
    let this_year = || year_of(&now()).unwrap_or(1970);
    let entry_dates: std::collections::HashMap<&str, &str> = lines
        .iter()
        .filter_map(|(_, l)| l.as_ref()?.entry())
        .map(|e| (e.id.as_str(), e.date.as_str()))
        .collect();
    let result_years: std::collections::HashMap<&str, i32> = lines
        .iter()
        .filter_map(|(_, l)| match l {
            Some(Line::Result { local, .. }) => {
                let year = local
                    .entry
                    .as_deref()
                    .and_then(|e| entry_dates.get(e))
                    .and_then(|d| year_of(d))
                    .or_else(|| year_of(&local.at))
                    .unwrap_or_else(this_year);
                Some((local.id.as_str(), year))
            }
            _ => None,
        })
        .collect();
    // Of the removal and restore lines of an entry only the last stays:
    // it decides.
    let last_state: std::collections::HashMap<&str, usize> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, (_, l))| match l {
            Some(Line::EntryRemoved { id } | Line::EntryRestored { id }) => Some((id.as_str(), i)),
            _ => None,
        })
        .collect();
    enum Fate {
        Keep,
        Archive(i32),
        Nowhere,
    }
    let mut out = String::new();
    let mut archives: std::collections::BTreeMap<i32, String> = Default::default();
    for (i, (raw, line)) in lines.iter().enumerate() {
        let fate = match line {
            Some(Line::Cut(e) | Line::SavedFile(e)) if drop.contains(e.id.as_str()) => {
                let year = year_of(&e.date).unwrap_or_else(this_year);
                let to = archives.entry(year).or_default();
                to.push_str(raw);
                to.push('\n');
                // Its recipe and note lines right after it, in file order
                // (a note written while the job ran stands before it).
                for j in attached.remove(e.id.as_str()).unwrap_or_default() {
                    to.push_str(lines[j].0);
                    to.push('\n');
                }
                continue;
            }
            Some(Line::Cut(_) | Line::SavedFile(_)) => Fate::Keep,
            // Moved with their dropped cut above.
            Some(l) if l.journal_entry().is_some_and(|id| drop.contains(id)) => Fate::Nowhere,
            Some(
                Line::BladeAngle(_)
                | Line::Recipe { .. }
                | Line::RecipeRemoved { .. }
                | Line::Note { .. }
                | Line::NoteRemoved { .. },
            ) => Fate::Keep,
            Some(Line::Result { record, local }) => {
                if record.schema > flatcraft_materials::SCHEMA || live.contains(&i) {
                    Fate::Keep
                } else {
                    Fate::Archive(result_years[local.id.as_str()])
                }
            }
            Some(Line::ResultRemoved { id }) if read_ids.contains(id.as_str()) => {
                Fate::Archive(result_years[id.as_str()])
            }
            Some(Line::ResultRemoved { .. }) => Fate::Keep,
            Some(Line::EntryRemoved { id } | Line::EntryRestored { id }) => {
                if last_state[id.as_str()] == i {
                    Fate::Keep
                } else {
                    Fate::Nowhere
                }
            }
            // A line this version cannot read may be a newer FlatCraft's
            // own record: it stays as it is. The old thumbs' lines go.
            None if !raw.trim().is_empty() && !old_rating(raw) => Fate::Keep,
            None => Fate::Nowhere,
        };
        let to = match fate {
            Fate::Keep => &mut out,
            Fate::Archive(year) => archives.entry(year).or_default(),
            Fate::Nowhere => continue,
        };
        to.push_str(raw);
        to.push('\n');
    }
    let new_len = out.len() as u64;
    if new_len > COMPACT_TO_BYTES && len.saturating_sub(new_len) < step {
        note_attempt(lock, Some(len));
        return Ok(());
    }
    #[cfg(test)]
    tests::during_compaction();
    // The archives first: if one cannot be written, nothing is trimmed.
    let rewritten = (|| {
        for (year, text) in &archives {
            let archive = archive_path(config_dir, *year);
            std::fs::create_dir_all(config_dir.join(ARCHIVE_DIR))?;
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .read(true)
                .open(&archive)?;
            append_text(&mut f, text)?;
        }
        #[cfg(test)]
        if let Some(fail) = tests::WRITE_ERROR.with(std::cell::Cell::get) {
            return Err(fail());
        }
        flatcraft_device::fsio::write_atomic(file, out.as_bytes())
    })();
    if let Err(e) = rewritten {
        // Archive lines may be written, and the next append must not
        // archive them again; an archive that cannot be written at all
        // must not make every append read the whole log. So the next
        // appends wait for the step, like for a log that cannot shrink.
        note_attempt(lock, Some(len));
        return Err(e);
    }
    // Still above the limit after the rewrite: the cuts that are left must
    // stay, so the next full read waits for the step as well.
    note_attempt(lock, (new_len > COMPACT_ABOVE_BYTES).then_some(new_len));
    Ok(())
}

/// Appends `text` (whole lines) to `f`, opened for appending and reading,
/// and syncs it. A last line that a crash left without its line end gets
/// one first, so the new lines stay readable.
fn append_text(f: &mut std::fs::File, text: &str) -> std::io::Result<()> {
    let mut all = String::new();
    if f.metadata()?.len() > 0 {
        f.seek(SeekFrom::End(-1))?;
        let mut last = [0u8; 1];
        f.read_exact(&mut last)?;
        if last[0] != b'\n' {
            all.push('\n');
        }
    }
    all.push_str(text);
    f.write_all(all.as_bytes())?;
    f.sync_data()
}

/// The log size of the last compaction that could not shrink the log, as
/// noted in the lock file.
fn last_attempt(lock: &mut std::fs::File) -> Option<u64> {
    let mut text = String::new();
    lock.seek(SeekFrom::Start(0)).ok()?;
    lock.read_to_string(&mut text).ok()?;
    text.trim().parse().ok()
}

/// Notes (or with `None` clears) the size of a compaction attempt that
/// could not shrink the log. Best effort: without the note the next append
/// only reads the log once more.
fn note_attempt(lock: &mut std::fs::File, len: Option<u64>) {
    let _ = lock.set_len(0).and_then(|()| {
        lock.seek(SeekFrom::Start(0))?;
        match len {
            Some(len) => lock.write_all(len.to_string().as_bytes()),
            None => Ok(()),
        }
    });
}

/// Takes the exclusive lock on `lock`.
fn take_lock(lock: &std::fs::File) -> std::io::Result<()> {
    #[cfg(test)]
    if let Some(fail) = tests::LOCK_ERROR.with(std::cell::Cell::get) {
        return Err(fail());
    }
    lock.lock()
}

/// `ENOLCK` ("no locks available"): what Linux gives for a lock on an NFS
/// share mounted without locking (37; 77 on the BSDs and macOS).
#[cfg(any(target_os = "linux", target_os = "android"))]
const ENOLCK: Option<i32> = Some(37);
#[cfg(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
))]
const ENOLCK: Option<i32> = Some(77);
#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
)))]
const ENOLCK: Option<i32> = None;

/// Whether `e` says that the file system has no file locks: `Unsupported`,
/// or `ENOLCK` (std has no error kind for it).
fn no_file_locks(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::Unsupported
        || ENOLCK.is_some_and(|code| e.raw_os_error() == Some(code))
}

/// Runs `f` while holding the exclusive log lock ([`LOCK_FILE`]), with the
/// lock file (it also notes the last compaction attempt).
///
/// A file system without file locks (`lock` is unsupported there, or
/// fails with `ENOLCK` as on an NFS share without locking) runs `f`
/// without the lock rather than losing the
/// line: one FlatCraft process at a time is the common case, and only a
/// second process appending during a compaction could lose a line then.
fn locked<T>(
    config_dir: &Path,
    f: impl FnOnce(&mut std::fs::File) -> std::io::Result<T>,
) -> std::io::Result<T> {
    let mut lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(config_dir.join(LOCK_FILE))?;
    let held = match take_lock(&lock) {
        Ok(()) => true,
        Err(e) if no_file_locks(&e) => false,
        Err(e) => return Err(e),
    };
    let result = f(&mut lock);
    if held {
        let _ = lock.unlock();
    }
    result
}

/// Appends one line ([`append_lines`]).
fn append_line(config_dir: &Path, line: &Line) -> std::io::Result<()> {
    append_lines(config_dir, std::slice::from_ref(line))
}

/// Appends `lines` under the log lock, in one write, so a write that fails
/// keeps none of them whole (a torn last line is skipped when the log is
/// read). A last line that a crash left without its line end gets one
/// first, so the new lines stay readable. A large log is compacted first
/// ([`compact`]).
fn append_lines(config_dir: &Path, lines: &[Line]) -> std::io::Result<()> {
    std::fs::create_dir_all(config_dir)?;
    let file = path(config_dir);
    locked(config_dir, |lock| {
        // Best effort: a log that cannot be compacted still takes the line.
        let _ = compact(config_dir, &file, lock);
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .read(true)
            .open(&file)?;
        let mut text = String::new();
        for line in lines {
            text.push_str(&serde_json::to_string(line).map_err(std::io::Error::other)?);
            text.push('\n');
        }
        append_text(&mut f, &text)
    })
}

/// Appends a completed send.
pub fn append(config_dir: &Path, entry: &CutEntry) -> std::io::Result<()> {
    append_cut(config_dir, Vec::new(), entry)
}

/// [`append`], with the `angles` of its blades that the log does not have
/// yet in front, all in one write.
pub(crate) fn append_cut(
    config_dir: &Path,
    angles: Vec<BladeAngle>,
    entry: &CutEntry,
) -> std::io::Result<()> {
    let mut lines: Vec<Line> = angles.into_iter().map(Line::BladeAngle).collect();
    lines.push(Line::of(entry));
    append_lines(config_dir, &lines)
}

/// Appends a job that was saved as a file, with the `angles` of its blades
/// as [`append_cut`]. Refused for an entry with another target: it would be
/// a cut.
pub(crate) fn append_saved_file(
    config_dir: &Path,
    angles: Vec<BladeAngle>,
    entry: &CutEntry,
) -> std::io::Result<()> {
    if !entry.is_saved_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "internal: this job was not saved as a file",
        ));
    }
    append_cut(config_dir, angles, entry)
}

/// Appends own result lines, with the `angles` of their blades that the log
/// does not have yet in front, all in one write. Not reachable from the
/// command registry: only the person rates cuts and records results, in
/// the window ([`crate::session::Session::record_rating`] and its kin).
pub(crate) fn append_results(
    config_dir: &Path,
    angles: Vec<BladeAngle>,
    recs: &[OwnRecord],
) -> std::io::Result<()> {
    let results = recs.iter().map(|rec| Line::Result {
        record: Box::new(rec.record.clone()),
        local: Box::new(rec.local.clone()),
    });
    let angles = angles.into_iter().map(Line::BladeAngle);
    let lines: Vec<Line> = angles.chain(results).collect();
    append_lines(config_dir, &lines)
}

/// Appends the removal of the own result with this `local.id`
/// ([`crate::session::Session::remove_result`]).
pub(crate) fn append_result_removed(config_dir: &Path, id: &str) -> std::io::Result<()> {
    append_line(config_dir, &Line::ResultRemoved { id: id.to_string() })
}

/// Appends the removal of the entries `ids` from the journal, in one write
/// ([`crate::session::Session::remove_cut_entries`]). Not reachable from
/// the command registry.
pub(crate) fn append_entries_removed(config_dir: &Path, ids: &[String]) -> std::io::Result<()> {
    let lines: Vec<Line> = ids
        .iter()
        .map(|id| Line::EntryRemoved { id: id.clone() })
        .collect();
    append_lines(config_dir, &lines)
}

/// Appends that the entries `ids` are back in the journal, in one write
/// ([`crate::session::Session::restore_cut_entries`]). Not reachable from
/// the command registry.
pub(crate) fn append_entries_restored(config_dir: &Path, ids: &[String]) -> std::io::Result<()> {
    let lines: Vec<Line> = ids
        .iter()
        .map(|id| Line::EntryRestored { id: id.clone() })
        .collect();
    append_lines(config_dir, &lines)
}

/// Appends that the entry `id` is kept as the recipe `name` (also a
/// rename). Not reachable from the command registry: only the person pins
/// recipes.
pub(crate) fn append_recipe(config_dir: &Path, id: &str, name: &str) -> std::io::Result<()> {
    append_line(
        config_dir,
        &Line::Recipe {
            id: id.to_string(),
            name: name.to_string(),
        },
    )
}

/// Appends that the entry `id` is no recipe any more. Not reachable from
/// the command registry.
pub(crate) fn append_recipe_removed(config_dir: &Path, id: &str) -> std::io::Result<()> {
    append_line(config_dir, &Line::RecipeRemoved { id: id.to_string() })
}

/// Appends a note on the entry `id`, which need not be logged yet (a job
/// that is still running).
pub(crate) fn append_note(config_dir: &Path, id: &str, note: &JournalNote) -> std::io::Result<()> {
    append_line(
        config_dir,
        &Line::Note {
            id: id.to_string(),
            note: note.clone(),
        },
    )
}

/// Appends the removal of the note `note` of the entry `id`. Not reachable
/// from the command registry: only the person removes notes.
pub(crate) fn append_note_removed(config_dir: &Path, id: &str, note: &str) -> std::io::Result<()> {
    append_line(
        config_dir,
        &Line::NoteRemoved {
            id: id.to_string(),
            note: note.to_string(),
        },
    )
}

/// Whether the window asks "How did it go?" right after a send to
/// `target`. Only a cut on a plotter: File Output and a saved file cut
/// nothing yet, and the test machine cuts nothing at all.
pub fn asks_after(target: &Target) -> bool {
    matches!(target, Target::Usb)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::{Arc, Mutex};

    thread_local! {
        /// Runs once in the next compaction, after the log is read and
        /// before it is replaced.
        static DURING: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::new(None);
        /// How often a compaction read the whole log on this thread.
        pub(super) static FULL_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// Makes taking the log lock fail with this error.
        pub(super) static LOCK_ERROR: std::cell::Cell<Option<fn() -> std::io::Error>> = const { std::cell::Cell::new(None) };
        /// Makes the rewrite of the log in a compaction fail with this error.
        pub(super) static WRITE_ERROR: std::cell::Cell<Option<fn() -> std::io::Error>> = const { std::cell::Cell::new(None) };
    }

    pub(super) fn during_compaction() {
        if let Some(f) = DURING.with(|d| d.borrow_mut().take()) {
            f();
        }
    }

    fn entry(id: &str, material: &str, pad: usize) -> CutEntry {
        CutEntry {
            id: id.into(),
            date: "2026-11-30T10:00:00Z".into(),
            document: "x".repeat(pad),
            path: None,
            plotter_id: "silhouette-cameo-2".into(),
            plotter: "Silhouette Cameo 2".into(),
            material_id: material.into(),
            material: material.into(),
            mat_id: "cutting-mat-12x12".into(),
            mat: "Cutting mat".into(),
            speed: 5,
            force: 10,
            passes: 1,
            strategy: CutStrategy::default(),
            keep_mode: None,
            size: JobSize {
                bytes: 1,
                toolpaths: 1,
                cut_mm: 1.0,
                travel_mm: 1.0,
            },
            target: Target::Usb,
            calibration: None,
            machine_id: None,
            machine: None,
            end: None,
            steps: Vec::new(),
            thumbnail: None,
            blade: None,
            blade_depth: None,
            cut_intent: None,
            blade_cut_m: None,
            unsaved_changes: false,
            language: CutLanguage::Gpgl,
            hpgl_speed: None,
            again_of: None,
            test_cut: false,
            designs: Vec::new(),
            reached: None,
            rating: None,
            recipe: None,
            notes: Vec::new(),
        }
    }

    /// A log of `n` cuts of `material`, each about `pad` bytes, written
    /// directly.
    fn write_log(dir: &Path, n: usize, material: &str, pad: usize) {
        let mut text = String::new();
        for i in 0..n {
            let line = Line::Cut(Box::new(entry(&format!("c{i}"), material, pad)));
            text.push_str(&serde_json::to_string(&line).unwrap());
            text.push('\n');
        }
        std::fs::write(path(dir), text).unwrap();
    }

    /// The window and a headless server share the config dir: a line
    /// another process appends while one compacts is never lost, because
    /// both take the log lock. Two handles of the lock file stand for the
    /// two processes.
    #[test]
    fn an_append_during_a_compaction_waits_and_survives() {
        let dir = tempfile::tempdir().unwrap();
        // 9 MB of old unrated cuts: the next append compacts.
        write_log(dir.path(), 4500, "adhesive-vinyl-permanent", 2000);
        let other: Arc<Mutex<Option<std::thread::JoinHandle<()>>>> = Arc::default();
        let (config, slot) = (dir.path().to_path_buf(), other.clone());
        DURING.with(|d| {
            *d.borrow_mut() = Some(Box::new(move || {
                let second = std::fs::File::options()
                    .write(true)
                    .open(config.join(LOCK_FILE))
                    .expect("the lock file exists while a compaction runs");
                assert!(
                    matches!(second.try_lock(), Err(std::fs::TryLockError::WouldBlock)),
                    "another process could append during the compaction"
                );
                let config = config.clone();
                *slot.lock().unwrap() = Some(std::thread::spawn(move || {
                    append(&config, &entry("other", "adhesive-vinyl-permanent", 10)).unwrap();
                }));
            }));
        });
        append(dir.path(), &entry("mine", "adhesive-vinyl-permanent", 10)).unwrap();
        let handle = other.lock().unwrap().take().expect("the compaction ran");
        handle.join().unwrap();
        let log = read(dir.path());
        assert!(log.get("mine").is_some());
        assert!(
            log.get("other").is_some(),
            "the other process's line was lost"
        );
        assert!(std::fs::metadata(path(dir.path())).unwrap().len() <= COMPACT_TO_BYTES + 4096);
    }

    /// A log whose cuts must all stay (the newest of their material) is
    /// not rewritten on every append: a compaction that frees little does
    /// not replace the file.
    #[cfg(unix)]
    #[test]
    fn a_log_that_cannot_shrink_is_not_rewritten_on_every_append() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        // 500 cuts of one material, 20 KB each: 10 MB that must stay.
        write_log(
            dir.path(),
            KEEP_PER_MATERIAL,
            "adhesive-vinyl-permanent",
            20_000,
        );
        let inode = || std::fs::metadata(path(dir.path())).unwrap().ino();
        let first = inode();
        let reads = || FULL_READS.with(std::cell::Cell::get);
        let before = reads();
        for i in 0..3 {
            append(
                dir.path(),
                &entry(&format!("new{i}"), "adhesive-vinyl-permanent", 20_000),
            )
            .unwrap();
            assert_eq!(inode(), first, "append {i} rewrote the log");
        }
        assert_eq!(
            reads() - before,
            1,
            "only the first append read the whole log"
        );
        let log = read(dir.path());
        assert_eq!(log.entries.len(), KEEP_PER_MATERIAL + 3);
    }

    /// On a file system without file locks the line is still appended,
    /// without the lock.
    #[test]
    fn without_file_locks_the_line_is_still_appended() {
        let dir = tempfile::tempdir().unwrap();
        let r = append_with_lock_error(dir.path(), "unlocked", || {
            std::io::ErrorKind::Unsupported.into()
        });
        r.unwrap();
        assert!(read(dir.path()).get("unlocked").is_some());
    }

    /// Appends one line while taking the log lock fails with `fail`.
    fn append_with_lock_error(
        dir: &Path,
        id: &str,
        fail: fn() -> std::io::Error,
    ) -> std::io::Result<()> {
        LOCK_ERROR.with(|e| e.set(Some(fail)));
        let r = append(dir, &entry(id, "adhesive-vinyl-permanent", 10));
        LOCK_ERROR.with(|e| e.set(None));
        r
    }

    /// An NFS share without locking answers `ENOLCK`: the same as no file
    /// locks, the line is appended.
    #[test]
    fn enolck_counts_as_no_file_locks() {
        let Some(code) = ENOLCK else { return };
        assert!(no_file_locks(&std::io::Error::from_raw_os_error(code)));
        let dir = tempfile::tempdir().unwrap();
        let r = append_with_lock_error(dir.path(), "nfs", || {
            std::io::Error::from_raw_os_error(ENOLCK.unwrap_or_default())
        });
        r.unwrap();
        assert!(read(dir.path()).get("nfs").is_some());
    }

    /// Any other lock error is an error: the line is not written without
    /// the lock.
    #[test]
    fn another_lock_error_fails_the_append() {
        let dir = tempfile::tempdir().unwrap();
        let r = append_with_lock_error(dir.path(), "denied", || {
            std::io::ErrorKind::PermissionDenied.into()
        });
        assert_eq!(r.unwrap_err().kind(), std::io::ErrorKind::PermissionDenied);
        assert!(read(dir.path()).get("denied").is_none());
    }

    /// After a compaction that could not shrink the log, the log is read in
    /// full again once it has grown by the step (the bytes between
    /// [`COMPACT_ABOVE_BYTES`] and [`COMPACT_TO_BYTES`]), not before, and
    /// then compacted.
    #[test]
    fn a_log_that_grew_by_the_step_is_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let size = || std::fs::metadata(path(dir.path())).unwrap().len();
        // 10 MB of the newest cuts of one material: nothing can go.
        write_log(
            dir.path(),
            KEEP_PER_MATERIAL,
            "adhesive-vinyl-permanent",
            20_000,
        );
        let reads = || FULL_READS.with(std::cell::Cell::get);
        let before = reads();
        let attempt = size();
        append(dir.path(), &entry("a", "adhesive-vinyl-permanent", 10)).unwrap();
        assert_eq!(reads() - before, 1);
        // Appends until one sees the log grown by the step since that
        // attempt: none before it reads the log again, that one does, and
        // the oldest cuts beyond the newest 500 can go then.
        let step = COMPACT_ABOVE_BYTES - COMPACT_TO_BYTES;
        let mut i = 0;
        loop {
            let grown = size() - attempt;
            append(
                dir.path(),
                &entry(&format!("v{i}"), "adhesive-vinyl-permanent", 20_000),
            )
            .unwrap();
            i += 1;
            if grown < step {
                assert_eq!(reads() - before, 1, "read again at {grown} of {step} bytes");
            } else {
                assert_eq!(reads() - before, 2, "read once more after the step");
                break;
            }
        }
        // What is left: the newest 500 cuts and the new line.
        let line = serde_json::to_string(&Line::Cut(Box::new(entry(
            "v0",
            "adhesive-vinyl-permanent",
            20_000,
        ))))
        .unwrap()
        .len() as u64
            + 16;
        assert!(
            size() <= (KEEP_PER_MATERIAL as u64 + 1) * line,
            "{}",
            size()
        );
    }

    /// Unrated cuts go first; rated ones beyond the newest per material
    /// go only when that is not enough.
    #[test]
    fn compaction_drops_old_unrated_cuts_before_rated_ones() {
        let dir = tempfile::tempdir().unwrap();
        // Old rated cuts (1 MB), then 9 MB of unrated, then a recent batch.
        let mut text = String::new();
        let mut push = |line: &Line| {
            text.push_str(&serde_json::to_string(line).unwrap());
            text.push('\n');
        };
        for i in 0..500 {
            push(&Line::Cut(Box::new(entry(
                &format!("r{i}"),
                "adhesive-vinyl-permanent",
                2000,
            ))));
            push(
                &serde_json::from_str(&result_json(
                    &format!("res{i}"),
                    Some((&format!("r{i}"), 0)),
                    1,
                ))
                .unwrap(),
            );
        }
        for i in 0..4500 {
            push(&Line::Cut(Box::new(entry(
                &format!("u{i}"),
                "adhesive-vinyl-permanent",
                2000,
            ))));
        }
        std::fs::write(path(dir.path()), text).unwrap();
        append(dir.path(), &entry("now", "adhesive-vinyl-permanent", 10)).unwrap();
        let log = read(dir.path());
        let len = std::fs::metadata(path(dir.path())).unwrap().len();
        assert!(len <= COMPACT_TO_BYTES + 4096, "{len}");
        assert!(
            (0..500).all(|i| log.get(&format!("r{i}")).is_some()),
            "a rated cut went"
        );
        assert!(log.get("u0").is_none());
        assert!(log.get("u4499").is_some() && log.get("now").is_some());
    }

    /// A rated HPGL cut stays in the log: its result line does, and "Your
    /// setting" tells an HPGL record by its entry in the log (ruling X2).
    #[test]
    fn compaction_keeps_rated_hpgl_cuts() {
        let dir = tempfile::tempdir().unwrap();
        let mut text = String::new();
        let mut push = |line: &Line| {
            text.push_str(&serde_json::to_string(line).unwrap());
            text.push('\n');
        };
        // 1500 rated cuts of about 7 KB, the oldest ten of them HPGL.
        for i in 0..1500 {
            let mut e = entry(&format!("r{i}"), "felt", 7_000);
            if i < 10 {
                e.language = CutLanguage::Hpgl;
            }
            push(&Line::Cut(Box::new(e)));
            push(
                &serde_json::from_str(&result_json(
                    &format!("res{i}"),
                    Some((&format!("r{i}"), 0)),
                    1,
                ))
                .unwrap(),
            );
        }
        std::fs::write(path(dir.path()), text).unwrap();
        append(dir.path(), &entry("now", "felt", 10)).unwrap();
        let log = read(dir.path());
        assert!(log.get("r10").is_none(), "the log was compacted");
        assert!(
            (0..10).all(|i| log.get(&format!("r{i}")).is_some()),
            "a rated HPGL cut went"
        );
    }

    /// A removed rated HPGL cut is not kept: it leaves the log like any
    /// other removed cut.
    #[test]
    fn compaction_lets_removed_rated_hpgl_cuts_go() {
        let dir = tempfile::tempdir().unwrap();
        let mut text = String::new();
        let mut push = |line: &Line| {
            text.push_str(&serde_json::to_string(line).unwrap());
            text.push('\n');
        };
        // 1500 rated cuts of about 7 KB, the oldest ten of them HPGL, the
        // oldest five of those removed.
        for i in 0..1500 {
            let mut e = entry(&format!("r{i}"), "felt", 7_000);
            if i < 10 {
                e.language = CutLanguage::Hpgl;
            }
            push(&Line::Cut(Box::new(e)));
            push(
                &serde_json::from_str(&result_json(
                    &format!("res{i}"),
                    Some((&format!("r{i}"), 0)),
                    1,
                ))
                .unwrap(),
            );
        }
        for i in 0..5 {
            push(&Line::EntryRemoved {
                id: format!("r{i}"),
            });
        }
        std::fs::write(path(dir.path()), text).unwrap();
        append(dir.path(), &entry("now", "felt", 10)).unwrap();
        let cut_ids: Vec<String> = std::fs::read_to_string(path(dir.path()))
            .unwrap()
            .lines()
            .filter_map(|l| match serde_json::from_str::<Line>(l) {
                Ok(Line::Cut(e)) => Some(e.id),
                _ => None,
            })
            .collect();
        assert!(
            !cut_ids.iter().any(|id| id == "r10"),
            "the log was compacted"
        );
        assert!(
            (0..5).all(|i| !cut_ids.contains(&format!("r{i}"))),
            "a removed rated HPGL cut stayed in the log"
        );
        assert!(
            (5..10).all(|i| cut_ids.contains(&format!("r{i}"))),
            "a rated HPGL cut went"
        );
    }

    /// Removed entries are not among the newest cuts a compaction keeps
    /// per material: they never push out a cut that is still shown.
    #[test]
    fn removed_entries_do_not_count_toward_the_newest_per_material() {
        let dir = tempfile::tempdir().unwrap();
        let mut text = String::new();
        let mut push = |line: &Line| {
            text.push_str(&serde_json::to_string(line).unwrap());
            text.push('\n');
        };
        // 900 shown cuts, then 100 newer removed ones, about 10 KB each.
        for i in 0..900 {
            push(&Line::Cut(Box::new(entry(
                &format!("c{i}"),
                "felt",
                10_000,
            ))));
        }
        for i in 0..100 {
            push(&Line::Cut(Box::new(entry(
                &format!("x{i}"),
                "felt",
                10_000,
            ))));
        }
        for i in 0..100 {
            push(&Line::EntryRemoved {
                id: format!("x{i}"),
            });
        }
        std::fs::write(path(dir.path()), text).unwrap();
        append(dir.path(), &entry("now", "felt", 10)).unwrap();
        let log = read(dir.path());
        assert!(log.get("c0").is_none(), "the log was compacted");
        let first = 900 - KEEP_PER_MATERIAL;
        assert!(
            (first..900).all(|i| log.get(&format!("c{i}")).is_some()),
            "a removed entry pushed out one of the newest shown cuts"
        );
    }

    #[test]
    fn compaction_keeps_result_lines() {
        let dir = tempfile::tempdir().unwrap();
        let local = |id: &str| flatcraft_materials::record::Local {
            id: id.into(),
            machine_id: "m".into(),
            material: "adhesive-vinyl-permanent".into(),
            entry: None,
            step: None,
            at: "2026-12-01T10:00:00Z".into(),
            note: String::new(),
            same_cut_as: None,
        };
        let record = || -> Box<ResultRecord> {
            Box::new(
                serde_json::from_value(serde_json::json!({
                    "schema": 1, "app": "0.1.0", "type": "t", "machine": "m",
                    "blade": "b", "cut_intent": "kiss", "date": "2026-12",
                    "origin": "saved",
                    "cut": [{ "speed": 5, "force": 10, "passes": 1, "result": "worked" }],
                }))
                .unwrap(),
            )
        };
        let mut text = String::new();
        let mut push = |line: &Line| {
            text.push_str(&serde_json::to_string(line).unwrap());
            text.push('\n');
        };
        for id in ["keep", "gone"] {
            push(&Line::Result {
                record: record(),
                local: Box::new(local(id)),
            });
        }
        push(&Line::ResultRemoved { id: "gone".into() });
        for i in 0..4500 {
            push(&Line::Cut(Box::new(entry(
                &format!("u{i}"),
                "adhesive-vinyl-permanent",
                2000,
            ))));
        }
        std::fs::write(path(dir.path()), text).unwrap();
        append(dir.path(), &entry("now", "adhesive-vinyl-permanent", 10)).unwrap();
        let file = std::fs::read_to_string(path(dir.path())).unwrap();
        assert!(file.len() as u64 <= COMPACT_TO_BYTES + 4096);
        let log = read(dir.path());
        let ids: Vec<_> = log.records().iter().map(|r| r.local.id.as_str()).collect();
        assert_eq!(ids, ["keep"]);
        assert!(!file.contains("result_removed") && !file.contains("\"gone\""));
        assert!(log.get("u0").is_none() && log.get("now").is_some());
    }

    fn result_json(id: &str, entry: Option<(&str, u32)>, schema: u32) -> String {
        let mut local = serde_json::json!({
            "id": id, "machine_id": "m", "material": "adhesive-vinyl-permanent",
            "at": "2026-12-01T10:00:00Z",
        });
        if let Some((e, step)) = entry {
            local["entry"] = e.into();
            local["step"] = step.into();
        }
        serde_json::json!({
            "kind": "result",
            "record": {
                "schema": schema, "app": "0.1.0", "type": "t", "machine": "m",
                "blade": "b", "cut_intent": "kiss", "date": "2026-12", "origin": "send",
                "cut": [{ "speed": 5, "force": 10, "passes": 1, "result": "worked" }],
            },
            "local": local,
        })
        .to_string()
    }

    /// Writes `lines` with 9 MB of old cuts in front, appends once (which
    /// compacts) and returns what `read` gave before and after, and the file.
    fn compacted(lines: &[String]) -> (Vec<OwnRecord>, Vec<OwnRecord>, String) {
        let dir = tempfile::tempdir().unwrap();
        let mut text = String::new();
        for l in lines {
            text.push_str(l);
            text.push('\n');
        }
        for i in 0..4500 {
            let cut = Line::Cut(Box::new(entry(
                &format!("u{i}"),
                "adhesive-vinyl-permanent",
                2000,
            )));
            text.push_str(&serde_json::to_string(&cut).unwrap());
            text.push('\n');
        }
        std::fs::write(path(dir.path()), text).unwrap();
        let before = read(dir.path()).records;
        append(dir.path(), &entry("now", "adhesive-vinyl-permanent", 10)).unwrap();
        let file = std::fs::read_to_string(path(dir.path())).unwrap();
        assert!(file.len() as u64 <= COMPACT_TO_BYTES + 4096, "compacted");
        (before, read(dir.path()).records, file)
    }

    fn removal(id: &str) -> String {
        format!(r#"{{"kind":"result_removed","id":"{id}"}}"#)
    }

    #[test]
    fn compaction_does_not_bring_back_a_removed_result() {
        let (before, after, _) = compacted(&[
            result_json("a", Some(("e", 0)), 1),
            result_json("b", Some(("e", 0)), 1),
            removal("b"),
        ]);
        assert!(before.is_empty());
        assert!(after.is_empty());
    }

    #[test]
    fn compaction_leaves_what_read_returns_unchanged() {
        let sequences: Vec<Vec<String>> = vec![
            vec![
                result_json("a", None, 1),
                result_json("b", None, 1),
                removal("a"),
            ],
            vec![
                result_json("a", Some(("e", 0)), 1),
                result_json("b", Some(("e", 1)), 1),
                result_json("c", Some(("e", 0)), 1),
                removal("b"),
                result_json("d", Some(("e", 1)), 1),
            ],
            vec![
                result_json("a", Some(("e", 0)), 1),
                result_json("b", Some(("e", 0)), 1),
                result_json("c", Some(("e", 0)), 1),
                removal("c"),
                removal("zzz"),
            ],
            vec![
                result_json("a", Some(("e", 0)), 1),
                result_json("x", None, 2),
                removal("x"),
            ],
        ];
        for (n, lines) in sequences.iter().enumerate() {
            let (before, after, _) = compacted(lines);
            assert_eq!(before, after, "sequence {n}");
        }
    }

    /// The angles stay in the log, in their order, and one that an archive
    /// has counts too, before those of the log.
    #[test]
    fn compaction_and_archives_keep_the_angles_of_blades() {
        let angle = |blade: &str, angle_deg: f64| {
            line(Line::BladeAngle(BladeAngle {
                machine_id: "m".into(),
                blade: blade.into(),
                angle_deg,
            }))
        };
        let dir = tempfile::tempdir().unwrap();
        let mut old = vec![
            angle("b", 60.0),
            result_json("a", Some(("u1", 0)), 1),
            angle("b", 45.0),
        ];
        old.extend(cuts("u", 4500, "adhesive-vinyl-permanent", 2000, Y2025));
        let angles = [old[0].clone(), old[2].clone()];
        write_raw(dir.path(), &old);
        append(dir.path(), &now_line()).unwrap();
        let mut archive = archived(dir.path(), 2025);
        assert!(!archive.is_empty(), "it compacted");
        let mut kept = log_lines(dir.path());
        kept.retain(|l| angles.contains(l));
        assert_eq!(kept, angles);
        for log in [read(dir.path()), read_all(dir.path())] {
            assert_eq!(log.blade_angle("m", "b"), Some(45.0));
            assert_eq!(log.blade_angle("m2", "b"), None);
            assert!(log.diagnostics.is_empty());
        }
        archive.extend([angle("b", 30.0), angle("gone", 70.0)]);
        let file = archive_path(dir.path(), 2025);
        std::fs::write(file, archive.join("\n") + "\n").unwrap();
        let log = read_all(dir.path());
        assert_eq!(log.blade_angle("m", "gone"), Some(70.0));
        assert_eq!(log.blade_angle("m", "b"), Some(45.0));
        assert!(log.diagnostics.is_empty());
    }

    #[test]
    fn a_line_of_unknown_shape_survives_compaction_byte_for_byte() {
        let odd = r#"{"kind":"result","record":{"schema":7,"shape":"new"},"extra":[1,2]}"#;
        let foreign = result_json("f", None, 2);
        let (_, after, file) = compacted(&[
            odd.to_string(),
            foreign.clone(),
            removal("f"),
            result_json("a", None, 1),
        ]);
        assert!(file.lines().any(|l| l == odd));
        assert!(file.lines().any(|l| l == foreign));
        assert!(file.lines().any(|l| l == removal("f")));
        assert_eq!(after.len(), 1);
    }

    #[test]
    fn a_removal_naming_an_unreadable_result_stays_after_it() {
        let odd = r#"{"kind":"result","record":{"schema":7},"local":{"id":"n"},"x":1}"#;
        let (_, _, file) = compacted(&[odd.to_string(), removal("n"), result_json("a", None, 1)]);
        let lines: Vec<&str> = file.lines().collect();
        let at = |t: &str| lines.iter().position(|l| *l == t).unwrap();
        assert!(at(odd) < at(&removal("n")));
    }

    // Archives.

    const Y2025: &str = "2025-06-01T10:00:00Z";
    const Y2026: &str = "2026-03-01T10:00:00Z";

    /// A cut line of `id` with `material`, about `pad` bytes, sent at `date`.
    fn cut_at(id: &str, material: &str, pad: usize, date: &str) -> String {
        let mut e = entry(id, material, pad);
        e.date = date.into();
        serde_json::to_string(&Line::Cut(Box::new(e))).unwrap()
    }

    /// `n` cut lines `<prefix><i>` (see [`cut_at`]).
    fn cuts(prefix: &str, n: usize, material: &str, pad: usize, date: &str) -> Vec<String> {
        (0..n)
            .map(|i| cut_at(&format!("{prefix}{i}"), material, pad, date))
            .collect()
    }

    fn write_raw(dir: &Path, lines: &[String]) -> String {
        let mut text = String::new();
        for l in lines {
            text.push_str(l);
            text.push('\n');
        }
        std::fs::write(path(dir), &text).unwrap();
        text
    }

    /// The lines of the archive of `year`, none when it does not exist.
    fn archived(dir: &Path, year: i32) -> Vec<String> {
        std::fs::read_to_string(archive_path(dir, year))
            .map(|t| t.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }

    fn log_lines(dir: &Path) -> Vec<String> {
        std::fs::read_to_string(path(dir))
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn cut_ids(lines: &[String]) -> Vec<String> {
        lines
            .iter()
            .filter_map(|l| match serde_json::from_str::<Line>(l) {
                Ok(Line::Cut(e)) => Some(e.id),
                _ => None,
            })
            .collect()
    }

    fn now_line() -> CutEntry {
        entry("now", "adhesive-vinyl-permanent", 10)
    }

    #[test]
    fn archive_path_and_files() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            archive_path(dir.path(), 2025),
            dir.path().join("journal").join("archive-2025.jsonl")
        );
        assert!(archive_files(dir.path()).is_empty());
        let journal = dir.path().join(ARCHIVE_DIR);
        std::fs::create_dir_all(&journal).unwrap();
        for name in [
            "archive-2026.jsonl",
            "archive-2025.jsonl",
            "archive-+2024.jsonl",
            "archive-x.jsonl",
            "archive-2023.json",
            "notes.txt",
        ] {
            std::fs::write(journal.join(name), "").unwrap();
        }
        std::fs::create_dir(journal.join("archive-2022.jsonl")).unwrap();
        assert_eq!(
            archive_files(dir.path()),
            vec![
                (2025, archive_path(dir.path(), 2025)),
                (2026, archive_path(dir.path(), 2026)),
            ]
        );
    }

    #[test]
    fn compaction_moves_dropped_cuts_into_the_yearly_archive() {
        let dir = tempfile::tempdir().unwrap();
        let m = "adhesive-vinyl-permanent";
        let mut old = cuts("a", 2000, m, 2000, Y2025);
        old.extend(cuts("b", 2500, m, 2000, Y2026));
        write_raw(dir.path(), &old);
        append(dir.path(), &now_line()).unwrap();
        let log = log_lines(dir.path());
        let (a25, a26) = (archived(dir.path(), 2025), archived(dir.path(), 2026));
        assert!(!a25.is_empty() && !a26.is_empty(), "both years archived");
        // Every old line is in exactly one place; the archives hold the
        // dropped lines byte for byte, in their old order.
        let dropped: Vec<&String> = old.iter().filter(|l| !log.contains(l)).collect();
        let moved: Vec<&String> = a25.iter().chain(&a26).collect();
        assert_eq!(moved, dropped);
        assert!(cut_ids(&a25).iter().all(|id| id.starts_with('a')));
        assert!(cut_ids(&a26).iter().all(|id| id.starts_with('b')));
        let mut all = cut_ids(&log);
        all.extend(cut_ids(&a25));
        all.extend(cut_ids(&a26));
        all.sort();
        let mut expected = cut_ids(&old);
        expected.push("now".into());
        expected.sort();
        assert_eq!(all, expected);
        assert!(std::fs::metadata(path(dir.path())).unwrap().len() <= COMPACT_TO_BYTES + 4096);
    }

    #[test]
    fn compaction_leaves_every_thumbnail_in_place() {
        // Journal spec: thumbnails are never deleted, not on archiving.
        let dir = tempfile::tempdir().unwrap();
        let pics = dir.path().join(THUMBNAIL_DIR);
        std::fs::create_dir_all(&pics).unwrap();
        let old: Vec<String> = (0..1000)
            .map(|i| {
                let id = format!("t{i}");
                let mut e = entry(&id, "adhesive-vinyl-permanent", 10_000);
                e.date = Y2025.into();
                let name = format!("{id}.png");
                std::fs::write(pics.join(&name), b"png").unwrap();
                e.thumbnail = Some(name);
                serde_json::to_string(&Line::Cut(Box::new(e))).unwrap()
            })
            .collect();
        write_raw(dir.path(), &old);
        append(dir.path(), &now_line()).unwrap();
        let moved = archived(dir.path(), 2025);
        assert!(!moved.is_empty(), "the log was compacted");
        for line in &moved {
            let Ok(Line::Cut(e)) = serde_json::from_str::<Line>(line) else {
                continue;
            };
            let pic = thumbnail_path(dir.path(), &e).expect("the archived line keeps its picture");
            assert!(pic.exists(), "{} was deleted", pic.display());
        }
        assert_eq!(std::fs::read_dir(&pics).unwrap().count(), old.len());
    }

    #[test]
    fn removal_lines_stay_in_the_log_and_only_the_last_per_id() {
        let dir = tempfile::tempdir().unwrap();
        let mut old = vec![cut_at("a", "felt", 10, Y2025)];
        old.extend(cuts("u", 4500, "adhesive-vinyl-permanent", 2000, Y2026));
        let removed = r#"{"kind":"entry_removed","id":"a"}"#.to_string();
        let restored = r#"{"kind":"entry_restored","id":"a"}"#.to_string();
        old.extend([removed.clone(), restored.clone(), removed.clone()]);
        write_raw(dir.path(), &old);
        append(dir.path(), &now_line()).unwrap();
        let log = log_lines(dir.path());
        assert_eq!(log.iter().filter(|l| **l == removed).count(), 1);
        assert!(!log.contains(&restored));
        let a25 = archived(dir.path(), 2025);
        assert_eq!(cut_ids(&a25), ["a"], "the cut went to its archive");
        for year in [2025, 2026] {
            assert!(
                archived(dir.path(), year)
                    .iter()
                    .all(|l| !l.contains("entry_removed") && !l.contains("entry_restored")),
                "a removal or restore line in archive {year}"
            );
        }
        assert!(read(dir.path()).removed.contains("a"));
    }

    #[test]
    fn a_removal_of_an_archived_entry_stays_in_the_log() {
        let dir = tempfile::tempdir().unwrap();
        let removed = r#"{"kind":"entry_removed","id":"gone"}"#.to_string();
        let mut old = vec![removed.clone()];
        old.extend(cuts("u", 4500, "adhesive-vinyl-permanent", 2000, Y2026));
        write_raw(dir.path(), &old);
        append(dir.path(), &now_line()).unwrap();
        assert!(log_lines(dir.path()).contains(&removed));
        assert!(!archived(dir.path(), 2026).is_empty());
        assert!(read(dir.path()).removed.contains("gone"));
    }

    /// Cut `a` of felt from 2025, rated worked, then `extra`, then 10 MB of
    /// newer unrated felt cuts: compaction drops `a` into the archive.
    fn rated_and_dropped(extra: &[&str]) -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let rating = result_json("ra", Some(("a", 0)), 1);
        let mut old = vec![cut_at("a", "felt", 10, Y2025), rating.clone()];
        old.extend(extra.iter().map(|l| l.to_string()));
        old.extend(cuts("f", 1000, "felt", 10_000, Y2026));
        write_raw(dir.path(), &old);
        append(dir.path(), &now_line()).unwrap();
        assert_eq!(
            cut_ids(&archived(dir.path(), 2025)),
            ["a"],
            "the rated cut went to its archive"
        );
        (dir, rating)
    }

    #[test]
    fn a_removed_rated_entry_stays_out_of_the_tips_after_compaction() {
        let (dir, _) = rated_and_dropped(&[r#"{"kind":"entry_removed","id":"a"}"#]);
        let log = read(dir.path());
        assert!(log.removed.contains("a"));
        assert!(
            log.records()
                .iter()
                .all(|r| r.local.entry.as_deref() != Some("a"))
        );
        assert!(log.last_good("felt").is_none_or(|e| e.id != "a"));
    }

    #[test]
    fn a_restored_rated_entry_counts_again_after_compaction() {
        let (dir, _) = rated_and_dropped(&[
            r#"{"kind":"entry_removed","id":"a"}"#,
            r#"{"kind":"entry_restored","id":"a"}"#,
        ]);
        let log = read(dir.path());
        assert!(log.removed.is_empty());
        assert!(
            log.records()
                .iter()
                .any(|r| r.local.entry.as_deref() == Some("a"))
        );
    }

    #[test]
    fn live_result_lines_stay_in_the_log() {
        let (dir, rating) = rated_and_dropped(&[]);
        assert!(log_lines(dir.path()).contains(&rating));
        assert!(!archived(dir.path(), 2025).contains(&rating));
        assert!(!archived(dir.path(), 2026).contains(&rating));
    }

    /// `result_json` with `local.at` set to `at`.
    fn result_at(id: &str, entry: Option<(&str, u32)>, at: &str) -> String {
        let mut v: serde_json::Value = serde_json::from_str(&result_json(id, entry, 1)).unwrap();
        v["local"]["at"] = at.into();
        v.to_string()
    }

    /// A superseded result goes to the archive of its entry's year; a
    /// removed one without an entry to the year of its own `local.at`,
    /// with its removal after it, so the archive never brings it back.
    #[test]
    fn superseded_and_removed_results_go_to_the_archive_of_their_entry() {
        let dir = tempfile::tempdir().unwrap();
        let first = result_json("r1", Some(("a", 0)), 1);
        let second = result_json("r2", Some(("a", 0)), 1);
        let loose = result_at("r3", None, "2024-02-01T10:00:00Z");
        let mut old = vec![
            cut_at("a", "felt", 10, Y2025),
            first.clone(),
            second.clone(),
            loose.clone(),
            removal("r3"),
        ];
        old.extend(cuts("u", 4500, "adhesive-vinyl-permanent", 2000, Y2026));
        write_raw(dir.path(), &old);
        append(dir.path(), &now_line()).unwrap();
        let log = log_lines(dir.path());
        assert!(log.contains(&second));
        assert!(!log.contains(&first) && !log.contains(&loose) && !log.contains(&removal("r3")));
        // Cut a stays (the newest of felt); its superseded result goes.
        assert_eq!(archived(dir.path(), 2025), [first]);
        assert_eq!(archived(dir.path(), 2024), [loose, removal("r3")]);
        // The archive alone, read as a log, has no live record of r3.
        let alone = tempfile::tempdir().unwrap();
        std::fs::copy(archive_path(dir.path(), 2024), path(alone.path())).unwrap();
        assert!(read(alone.path()).records().is_empty());
    }

    #[test]
    fn a_failed_archive_write_trims_nothing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(ARCHIVE_DIR), "not a folder").unwrap();
        let old = cuts("u", 4500, "adhesive-vinyl-permanent", 2000, Y2025);
        let text = write_raw(dir.path(), &old);
        append(dir.path(), &now_line()).unwrap();
        let after = std::fs::read_to_string(path(dir.path())).unwrap();
        assert!(after.starts_with(&text), "the log was trimmed");
        assert_eq!(cut_ids(&log_lines(dir.path())).len(), 4501);
        // The next appends wait for the step instead of reading the whole
        // log again.
        let noted = std::fs::read_to_string(dir.path().join(LOCK_FILE)).unwrap();
        assert_eq!(noted.trim(), text.len().to_string());
    }

    #[test]
    fn a_torn_archive_line_gets_its_line_end_first() {
        let dir = tempfile::tempdir().unwrap();
        let torn = r#"{"kind":"cut","id":"to"#;
        std::fs::create_dir_all(dir.path().join(ARCHIVE_DIR)).unwrap();
        std::fs::write(archive_path(dir.path(), 2025), torn).unwrap();
        write_raw(
            dir.path(),
            &cuts("u", 4500, "adhesive-vinyl-permanent", 2000, Y2025),
        );
        append(dir.path(), &now_line()).unwrap();
        let lines = archived(dir.path(), 2025);
        assert_eq!(lines[0], torn);
        assert!(lines.len() > 1);
        assert!(
            lines[1..]
                .iter()
                .all(|l| serde_json::from_str::<Line>(l).is_ok())
        );
        // The journal skips the torn line once, names its file and reads
        // the rest.
        let all = read_all(dir.path());
        assert_eq!(
            all.plain_diagnostics,
            ["journal/archive-2025.jsonl line 1 was skipped (damaged)"]
        );
        assert_eq!(all.diagnostics.len(), 1, "{:?}", all.diagnostics);
        assert_eq!(
            all.entries.len(),
            cut_ids(&lines).len() + read(dir.path()).entries.len()
        );
        assert!(all.get("u0").is_some() && all.get("now").is_some());
    }

    /// Dropped cuts of 2025 and 2026 under `setup`, then two appends.
    /// Returns the length of archive-2025 after each, and the dir.
    fn two_failing(setup: impl Fn(&Path)) -> (u64, u64, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        setup(dir.path());
        let mut old = cuts("a", 2000, "adhesive-vinyl-permanent", 2000, Y2025);
        old.extend(cuts("b", 2500, "adhesive-vinyl-permanent", 2000, Y2026));
        let text = write_raw(dir.path(), &old);
        let len = text.len() as u64;
        let archive_len = || {
            std::fs::metadata(archive_path(dir.path(), 2025))
                .unwrap()
                .len()
        };
        append(dir.path(), &entry("n1", "adhesive-vinyl-permanent", 10)).unwrap();
        let first = archive_len();
        assert!(first > 0, "archive-2025 was written");
        let noted = std::fs::read_to_string(dir.path().join(LOCK_FILE)).unwrap();
        assert_eq!(
            noted.trim(),
            len.to_string(),
            "the lock file notes the length"
        );
        append(dir.path(), &entry("n2", "adhesive-vinyl-permanent", 10)).unwrap();
        let second = archive_len();
        let after = std::fs::read_to_string(path(dir.path())).unwrap();
        assert!(after.starts_with(&text), "the log was trimmed");
        assert_eq!(cut_ids(&log_lines(dir.path())).len(), 4502);
        (first, second, dir)
    }

    #[test]
    fn two_failing_compactions_do_not_grow_the_archive_twice() {
        let (first, second, _dir) = two_failing(|dir| {
            std::fs::create_dir_all(archive_path(dir, 2026)).unwrap();
        });
        assert_eq!(first, second);
        WRITE_ERROR.with(|e| e.set(Some(|| std::io::Error::other("disk full"))));
        let (first, second, dir) = two_failing(|_| {});
        WRITE_ERROR.with(|e| e.set(None));
        assert_eq!(first, second);
        assert!(!archived(dir.path(), 2026).is_empty());
    }

    #[test]
    fn a_log_that_cannot_shrink_archives_nothing() {
        let dir = tempfile::tempdir().unwrap();
        // 10 old unrated cuts could go (about 100 KB), but the 500 newest
        // (10 MB) must stay: freeing 100 KB is less than the step.
        let m = "adhesive-vinyl-permanent";
        let mut old = cuts("old", 10, m, 10_000, Y2025);
        old.extend(cuts("c", KEEP_PER_MATERIAL, m, 20_000, Y2026));
        write_raw(dir.path(), &old);
        for i in 0..2 {
            append(
                dir.path(),
                &entry(&format!("new{i}"), "adhesive-vinyl-permanent", 20_000),
            )
            .unwrap();
        }
        assert!(!dir.path().join(ARCHIVE_DIR).exists());
    }

    // Recipe and note lines (0.3.0).

    fn a_note(note: &str, by: NoteBy, text: &str) -> JournalNote {
        JournalNote {
            note: note.into(),
            at: "2026-12-18T10:00:00Z".into(),
            by,
            text: text.into(),
        }
    }

    #[test]
    fn the_new_lines_are_written_as_the_spec_says() {
        let dir = tempfile::tempdir().unwrap();
        append_recipe(dir.path(), "a", "Fox").unwrap();
        append_recipe_removed(dir.path(), "a").unwrap();
        append_note(dir.path(), "a", &a_note("n1", NoteBy::Agent, "Try 14")).unwrap();
        append_note(dir.path(), "a", &a_note("n2", NoteBy::You, "Nice")).unwrap();
        append_note_removed(dir.path(), "a", "n1").unwrap();
        let lines: Vec<serde_json::Value> = log_lines(dir.path())
            .iter()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(
            lines,
            vec![
                serde_json::json!({"kind":"recipe","id":"a","name":"Fox"}),
                serde_json::json!({"kind":"recipe_removed","id":"a"}),
                serde_json::json!({"kind":"note","id":"a","note":"n1","at":"2026-12-18T10:00:00Z","by":"agent","text":"Try 14"}),
                serde_json::json!({"kind":"note","id":"a","note":"n2","at":"2026-12-18T10:00:00Z","by":"you","text":"Nice"}),
                serde_json::json!({"kind":"note_removed","id":"a","note":"n1"}),
            ]
        );
        // The cut line never carries them.
        let mut e = entry("a", "felt", 1);
        e.recipe = Some("Fox".into());
        e.notes = vec![a_note("n1", NoteBy::You, "x")];
        let v = serde_json::to_value(&e).unwrap();
        assert!(v.get("recipe").is_none() && v.get("notes").is_none(), "{v}");
    }

    #[test]
    fn a_note_whose_job_never_logs_stays_loose() {
        let dir = tempfile::tempdir().unwrap();
        let id = new_id();
        let n = a_note("n1", NoteBy::You, "Watch the corners");
        append_note(dir.path(), &id, &n).unwrap();
        append(dir.path(), &entry("other", "felt", 1)).unwrap();
        // A loose note's removal hides it too.
        append_note(dir.path(), &id, &a_note("n2", NoteBy::You, "gone")).unwrap();
        append_note_removed(dir.path(), &id, "n2").unwrap();
        for log in [read(dir.path()), read_all(dir.path())] {
            assert!(log.entries.iter().all(|e| e.id != id && e.notes.is_empty()));
            assert_eq!(log.loose_notes.get(&id), Some(&vec![n.clone()]));
            assert_eq!(log.loose_notes.len(), 1);
        }
        // A compaction leaves the line in the log.
        let note_line = log_lines(dir.path())[0].clone();
        let mut old = vec![note_line.clone()];
        old.extend(cuts("u", 4500, "adhesive-vinyl-permanent", 2000, Y2026));
        write_raw(dir.path(), &old);
        append(dir.path(), &now_line()).unwrap();
        assert!(!archived(dir.path(), 2026).is_empty(), "it compacted");
        assert!(log_lines(dir.path()).contains(&note_line));
        assert!(!archived(dir.path(), 2026).contains(&note_line));
        assert_eq!(read_all(dir.path()).loose_notes.get(&id), Some(&vec![n]));
    }

    fn line(l: Line) -> String {
        serde_json::to_string(&l).unwrap()
    }

    #[test]
    fn a_recipe_moves_with_its_entry_into_the_archive() {
        // A note written while the job ran stands before its cut line.
        let early = line(Line::Note {
            id: "a".into(),
            note: a_note("n0", NoteBy::Agent, "running"),
        });
        let recipe = line(Line::Recipe {
            id: "a".into(),
            name: "Felt fox".into(),
        });
        let gone = line(Line::RecipeRemoved { id: "a".into() });
        let again = line(Line::Recipe {
            id: "a".into(),
            name: "Felt fox 2".into(),
        });
        let note = line(Line::Note {
            id: "a".into(),
            note: a_note("n1", NoteBy::You, "kept"),
        });
        let removed = line(Line::NoteRemoved {
            id: "a".into(),
            note: "n0".into(),
        });
        let dir = tempfile::tempdir().unwrap();
        let mut old = vec![early.clone(), cut_at("a", "felt", 10, Y2025)];
        old.extend(cuts("f", 300, "felt", 10_000, Y2026));
        old.extend([
            recipe.clone(),
            gone.clone(),
            again.clone(),
            note.clone(),
            removed.clone(),
        ]);
        old.extend(cuts("g", 700, "felt", 10_000, Y2026));
        write_raw(dir.path(), &old);
        let before = read_all(dir.path());
        append(dir.path(), &now_line()).unwrap();
        let a25 = archived(dir.path(), 2025);
        assert_eq!(
            a25,
            vec![
                cut_at("a", "felt", 10, Y2025),
                early.clone(),
                recipe.clone(),
                gone.clone(),
                again.clone(),
                note.clone(),
                removed.clone(),
            ],
            "after the cut line, in file order"
        );
        let log = log_lines(dir.path());
        for l in [&early, &recipe, &gone, &again, &note, &removed] {
            assert!(!log.contains(l), "{l} is still in the log");
        }
        let after = read_all(dir.path());
        let a = after.get("a").unwrap();
        assert_eq!(a.recipe.as_deref(), Some("Felt fox 2"));
        assert_eq!(a.notes, vec![a_note("n1", NoteBy::You, "kept")]);
        assert_eq!(before.get("a").unwrap().notes, a.notes);
        assert!(after.loose_notes.is_empty());
    }

    #[test]
    fn compaction_keeps_the_recipe_and_note_lines_of_a_cut_it_keeps() {
        let recipe = line(Line::Recipe {
            id: "g699".into(),
            name: "Kept fox".into(),
        });
        let note = line(Line::Note {
            id: "g699".into(),
            note: a_note("n1", NoteBy::You, "stays"),
        });
        let dir = tempfile::tempdir().unwrap();
        let mut old = vec![cut_at("a", "felt", 10, Y2025)];
        old.extend(cuts("f", 300, "felt", 10_000, Y2026));
        old.extend([recipe.clone(), note.clone()]);
        old.extend(cuts("g", 700, "felt", 10_000, Y2026));
        write_raw(dir.path(), &old);
        let before = read_all(dir.path());
        append(dir.path(), &now_line()).unwrap();
        assert!(!archived(dir.path(), 2025).is_empty(), "it compacted");
        let log = log_lines(dir.path());
        assert!(log.contains(&recipe), "the recipe line stays in the log");
        assert!(log.contains(&note), "the note line stays in the log");
        let after = read_all(dir.path());
        let kept = after.get("g699").unwrap();
        assert_eq!(kept.recipe.as_deref(), Some("Kept fox"));
        assert_eq!(kept.notes, vec![a_note("n1", NoteBy::You, "stays")]);
        assert_eq!(before.get("g699").unwrap().recipe, kept.recipe);
        assert_eq!(before.get("g699").unwrap().notes, kept.notes);
    }

    #[test]
    fn every_line_kind_is_a_known_kind() {
        let result: Line = serde_json::from_str(&result_json(
            "r1",
            Some(("a", 0)),
            flatcraft_materials::SCHEMA,
        ))
        .unwrap();
        let lines = [
            Line::Cut(Box::new(entry("a", "felt", 10))),
            Line::SavedFile(Box::new(saved("a", "felt", 10, Y2026))),
            result,
            Line::BladeAngle(BladeAngle {
                machine_id: "m".into(),
                blade: "b".into(),
                angle_deg: 60.0,
            }),
            Line::ResultRemoved { id: "a".into() },
            Line::EntryRemoved { id: "a".into() },
            Line::EntryRestored { id: "a".into() },
            Line::Recipe {
                id: "a".into(),
                name: "n".into(),
            },
            Line::RecipeRemoved { id: "a".into() },
            Line::Note {
                id: "a".into(),
                note: a_note("n1", NoteBy::You, "t"),
            },
            Line::NoteRemoved {
                id: "a".into(),
                note: "n1".into(),
            },
        ];
        let mut seen = std::collections::BTreeSet::new();
        for l in &lines {
            // No wildcard: a new variant does not compile here until it has
            // its kind, and the set check below then wants a sample of it
            // in `lines` and its kind in KNOWN_KINDS.
            let expected = match l {
                Line::Cut(_) => "cut",
                Line::SavedFile(_) => "saved_file",
                Line::Result { .. } => "result",
                Line::BladeAngle(_) => "blade_angle",
                Line::ResultRemoved { .. } => "result_removed",
                Line::EntryRemoved { .. } => "entry_removed",
                Line::EntryRestored { .. } => "entry_restored",
                Line::Recipe { .. } => "recipe",
                Line::RecipeRemoved { .. } => "recipe_removed",
                Line::Note { .. } => "note",
                Line::NoteRemoved { .. } => "note_removed",
            };
            let v: serde_json::Value = serde_json::to_value(l).unwrap();
            let kind = v["kind"].as_str().unwrap();
            assert_eq!((kind, l.kind()), (expected, expected));
            assert!(KNOWN_KINDS.contains(&kind), "{kind} is not in KNOWN_KINDS");
            assert!(
                !newer_kind(&v.to_string(), &KNOWN_KINDS),
                "{kind} reads as a newer line"
            );
            seen.insert(expected);
        }
        // The old thumbs' kind is known too: skipped as an old line, never
        // counted as a newer FlatCraft's.
        let outcome =
            r#"{"kind":"outcome","entry":"a","verdict":"good","date":"2026-01-02T00:00:00Z"}"#;
        assert!(old_rating(outcome) && !newer_kind(outcome, &KNOWN_KINDS));
        seen.insert("outcome");
        let known: std::collections::BTreeSet<&str> = KNOWN_KINDS.into_iter().collect();
        assert_eq!(seen, known, "every known kind has a sample, and no more");
    }

    #[test]
    fn a_note_of_an_archived_entry_stays_in_the_log() {
        let dir = tempfile::tempdir().unwrap();
        let note = line(Line::Note {
            id: "gone".into(),
            note: a_note("n1", NoteBy::You, "from the archive"),
        });
        let recipe = line(Line::Recipe {
            id: "gone".into(),
            name: "Old one".into(),
        });
        let mut old = vec![note.clone(), recipe.clone()];
        old.extend(cuts("u", 4500, "adhesive-vinyl-permanent", 2000, Y2026));
        write_raw(dir.path(), &old);
        append(dir.path(), &now_line()).unwrap();
        assert!(!archived(dir.path(), 2026).is_empty(), "it compacted");
        let log = log_lines(dir.path());
        assert!(log.contains(&note) && log.contains(&recipe));
        assert!(
            archived(dir.path(), 2026)
                .iter()
                .all(|l| *l != note && *l != recipe)
        );
    }

    /// The files of a job that was saved, as the entry `id`.
    fn saved(id: &str, material: &str, pad: usize, date: &str) -> CutEntry {
        CutEntry {
            date: date.into(),
            target: Target::Saved {
                files: vec!["/Volumes/STICK/Fox_1.plt".into(), "Fox_2.plt".into()],
            },
            end: Some(JobEnd::Done),
            ..entry(id, material, pad)
        }
    }

    fn saved_line(id: &str, material: &str, pad: usize, date: &str) -> String {
        line(Line::SavedFile(Box::new(saved(id, material, pad, date))))
    }

    #[test]
    fn a_saved_file_is_an_entry_of_its_own_kind() {
        let dir = tempfile::tempdir().unwrap();
        let file = saved("file", "felt", 3, Y2026);
        append(dir.path(), &entry("before", "felt", 3)).unwrap();
        let angle = BladeAngle {
            machine_id: "m".into(),
            blade: "b".into(),
            angle_deg: 60.0,
        };
        append_saved_file(dir.path(), vec![angle], &file).unwrap();
        append(dir.path(), &entry("after", "felt", 3)).unwrap();
        let kinds: Vec<String> = log_lines(dir.path())
            .iter()
            .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()["kind"].to_string())
            .collect();
        assert_eq!(
            kinds,
            ["\"cut\"", "\"blade_angle\"", "\"saved_file\"", "\"cut\""]
        );
        for log in [read(dir.path()), read_all(dir.path())] {
            assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
            let ids: Vec<&str> = log.entries.iter().map(|e| e.id.as_str()).collect();
            assert_eq!(ids, ["before", "file", "after"]);
            assert_eq!(log.entries[1], file);
            assert_eq!(log.blade_angle("m", "b"), Some(60.0));
        }
    }

    /// Whoever writes it: an entry with files that were saved is never a line
    /// of the kind "cut", which FlatCraft 0.4.0 would drop as damaged. And
    /// nothing but such an entry is written or read as a saved file.
    #[test]
    fn the_kind_of_the_line_and_the_target_always_agree() {
        let dir = tempfile::tempdir().unwrap();
        append(dir.path(), &saved("file", "felt", 3, Y2026)).unwrap();
        let lines = log_lines(dir.path());
        assert_eq!(lines, [saved_line("file", "felt", 3, Y2026)]);
        let cut = entry("cut", "felt", 3);
        let e = append_saved_file(dir.path(), Vec::new(), &cut).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput);
        assert_eq!(log_lines(dir.path()), lines, "nothing was written");
        // A hand edit: it would count as a cut.
        write_raw(dir.path(), &[line(Line::SavedFile(Box::new(cut)))]);
        let log = read(dir.path());
        assert!(log.entries.is_empty());
        assert_eq!(
            log.plain_diagnostics,
            ["cut-log.jsonl line 1 was skipped (damaged)"]
        );
    }

    /// The line kinds FlatCraft 0.4.0 knows (its `KNOWN_KINDS`).
    const KINDS_0_4_0: &[&str] = &[
        "cut",
        "result",
        "result_removed",
        "entry_removed",
        "entry_restored",
        "recipe",
        "recipe_removed",
        "note",
        "note_removed",
        "outcome",
    ];

    #[test]
    fn an_older_flatcraft_skips_it() {
        let text = [
            cut_at("before", "felt", 3, Y2026),
            saved_line("file", "felt", 3, Y2026),
            result_json("r", Some(("file", 0)), 1),
            cut_at("after", "felt", 3, Y2026),
        ]
        .join("\n");
        let mut old = Reader::new(KINDS_0_4_0);
        old.feed(&text, FILE);
        let log = old.finish();
        let skipped = ["cut-log.jsonl: 1 line from a newer FlatCraft was skipped"];
        assert_eq!(log.diagnostics, skipped);
        assert_eq!(log.plain_diagnostics, skipped);
        let ids: Vec<&str> = log.entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["before", "after"]);
        assert!(
            log.entries.iter().all(|e| e.rating.is_none()),
            "its rating rates no other job"
        );
    }

    #[test]
    fn it_survives_compaction_and_the_archive() {
        let dir = tempfile::tempdir().unwrap();
        let note = |id: &str| {
            line(Line::Note {
                id: id.into(),
                note: a_note(&format!("n-{id}"), NoteBy::You, "for the stick"),
            })
        };
        let recipe = line(Line::Recipe {
            id: "old".into(),
            name: "Felt fox".into(),
        });
        let removed = line(Line::EntryRemoved { id: "gone".into() });
        // Three old ones, of them one rated and one removed, and a rated one
        // for an HPGL cutter, which always stays. As many newer ones as stay
        // push the others out.
        let mut hpgl = saved("hpgl", "felt", 10, Y2025);
        hpgl.language = CutLanguage::Hpgl;
        let mut lines = vec![
            saved_line("old", "felt", 10, Y2025),
            note("old"),
            recipe.clone(),
            saved_line("rated", "felt", 10, Y2025),
            result_json("r1", Some(("rated", 0)), 1),
            note("rated"),
            saved_line("gone", "felt", 10, Y2025),
            line(Line::SavedFile(Box::new(hpgl))),
            result_json("r2", Some(("hpgl", 0)), 1),
        ];
        lines.extend(
            (0..KEEP_PER_MATERIAL).map(|i| saved_line(&format!("s{i}"), "felt", 10, Y2026)),
        );
        lines.extend(cuts("c", 1000, "felt", 10_000, Y2026));
        lines.push(removed.clone());
        write_raw(dir.path(), &lines);
        let before = read_all(dir.path());
        assert!(before.diagnostics.is_empty(), "{:?}", before.diagnostics);
        append(dir.path(), &now_line()).unwrap();

        // Moved as it was written, with what belongs to it.
        let a25 = archived(dir.path(), 2025);
        assert_eq!(a25[..3], [lines[0].clone(), note("old"), recipe]);
        assert!(a25.contains(&lines[3]) && a25.contains(&note("rated")));
        let log = log_lines(dir.path());
        assert!(!log.contains(&lines[0]) && !log.contains(&note("old")));
        assert!(!log.contains(&lines[3]) && !log.contains(&note("rated")));
        assert!(log.contains(&lines[4]), "a rating stays in the log");
        assert!(!a25.contains(&lines[4]), "and is not in the archive");
        assert!(
            log.contains(&lines[7]),
            "a rated one for an HPGL cutter stays"
        );
        assert!(log.contains(&removed));

        let after = read_all(dir.path());
        assert!(after.diagnostics.is_empty(), "{:?}", after.diagnostics);
        for id in ["old", "rated", "hpgl"] {
            let e = after.get(id).unwrap();
            assert_eq!(e, before.get(id).unwrap(), "{id}");
            assert!(e.is_saved_file(), "{id}");
        }
        assert!(after.get("rated").unwrap().rating.is_some());
        assert_eq!(after.get("rated").unwrap().notes.len(), 1);
        assert_eq!(
            after.get("old").unwrap().recipe.as_deref(),
            Some("Felt fox")
        );
        assert_eq!(after.removed_entries, before.removed_entries);
        assert_eq!(after.removed_entries[0].id, "gone");
        assert!(after.removed_entries[0].is_saved_file());
    }

    /// Of each material the newest cuts stay, and files that were only saved
    /// push none of them out.
    #[test]
    fn saved_files_push_no_cut_out_of_the_log() {
        let dir = tempfile::tempdir().unwrap();
        let mut lines = cuts("c", 1000, "felt", 10_000, Y2026);
        lines.extend((0..100).map(|i| saved_line(&format!("s{i}"), "felt", 10_000, Y2026)));
        write_raw(dir.path(), &lines);
        append(dir.path(), &entry("now", "felt", 10)).unwrap();
        let log = read(dir.path());
        assert!(log.get("c0").is_none(), "the log was compacted");
        let first = 1000 - KEEP_PER_MATERIAL;
        assert!((first..1000).all(|i| log.get(&format!("c{i}")).is_some()));
        assert!((0..100).all(|i| log.get(&format!("s{i}")).is_some()));
    }

    /// Nor do many newer cuts push out the files saved before them.
    #[test]
    fn cuts_push_no_saved_file_out_of_the_log() {
        let dir = tempfile::tempdir().unwrap();
        let saved = (0..100).map(|i| saved_line(&format!("s{i}"), "felt", 10, Y2025));
        let mut lines: Vec<String> = saved.collect();
        lines.extend(cuts("c", 1000, "felt", 10_000, Y2026));
        write_raw(dir.path(), &lines);
        append(dir.path(), &entry("now", "felt", 10)).unwrap();
        let log = read(dir.path());
        assert!(log.get("c0").is_none(), "the log was compacted");
        assert!((0..100).all(|i| log.get(&format!("s{i}")).is_some()));
        assert!(archived(dir.path(), 2025).is_empty());
    }

    /// It is in the logs of people: with other words those jobs would be plain
    /// failures ([`JobEnd::is_unknown`]).
    #[test]
    fn the_words_of_an_unknown_end_never_change() {
        assert_eq!(
            CLOSED_WHILE_CUT,
            "FlatCraft was closed while this was cut. Maybe not all of it is cut."
        );
        assert!(JobEnd::closed_while_cut().is_unknown());
    }

    #[test]
    fn nobody_is_asked_how_it_went() {
        let mut e = saved("file", "felt", 3, Y2026);
        assert!(!asks_after(&e.target));
        assert!(asks_after(&Target::Usb));
        let step = |tool: &str| -> LoggedStep {
            serde_json::from_value(serde_json::json!({
                "name": "Felt", "tool": tool, "material_id": "felt", "material": "Felt",
                "speed": 5, "force": 10, "passes": 1, "state": "done",
            }))
            .unwrap()
        };
        // The person can say it: they do cut it later.
        e.steps = vec![step("blade")];
        assert_eq!(e.rateable(), Ok(()));
        e.steps = vec![step("pen")];
        assert_eq!(e.rateable(), Err(PEN_NOT_RATED));
    }
}
