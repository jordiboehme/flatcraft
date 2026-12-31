//! The file a job's frozen data is kept in, so it can run again:
//! `recent-jobs/<entry id>.fcjob` in the config dir, a zip.
//!
//! - `head.json`: what the file is, its version and the entry it belongs
//!   to. First, so [`look`] parses nothing else.
//! - `job.json`: everything but the big parts, and the length and sha256
//!   of every other entry.
//! - `steps/<n>.bin`: the bytes of step `n`.
//! - `steps/<n>.listing.json`: its listing, empty for an export.
//! - `steps/<n>.plan.json`: its toolpaths in whole micrometres and the
//!   shapes its material colour fills, for the preview.
//! - `thumbnail.png`: empty for a job without a picture.
//!
//! Anybody can edit the file and its bytes can go to a real plotter, so
//! [`read`] trusts nothing in it: every read is bounded by what really
//! inflates, the entries are the expected ones, hashes and shape must fit,
//! and the bytes pass the safety check of their language again. The hashes
//! find damage, not intent.
//!
//! Beside it lies `recent-jobs/<entry id>.fcdesign`, the design the job was
//! frozen from, in the format of an entry of the cut list
//! ([`crate::cut_list::store`]). [`design_head`] and [`design`] read it. It
//! is a file of its own because 0.5.0 calls a job file with an extra part
//! damaged.
//!
//! [`sweep`] deletes the files of the jobs Recent does not show any more
//! and [`remove`] those of the jobs the person takes out of the journal.
//! The files stay on this computer: no report and no reply to an agent
//! holds anything of them.
//!
//! The types here are the file's own; what they take from elsewhere
//! (`Step`, `PlotterProfile`, `Media`, `Paint`, `Bounds`, `Calibration`)
//! is saved in other files too and keeps loading there.

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;
use std::fs::File;
use std::io::{self, BufReader, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flatcraft_core::document::{CutMode, Document, Mirror, ObjectId, Step, Tool};
use flatcraft_core::geometry::{CutPath, Join, Paint};
use flatcraft_device::fsio;
use flatcraft_device::gpgl::{CheckedJob, EmittedJob};
use flatcraft_device::job::ListingLine;
use flatcraft_device::{KnifeCompensation, Media, PlotterProfile, TransportSpec};
use flatcraft_materials::ValueSource;
use flatcraft_materials::facts::CutIntent;
use flatcraft_path::{PathRef, Toolpath, ToolpathKind};
use kurbo::{Affine, BezPath, PathEl, Point};
use serde::de::{DeserializeOwned, DeserializeSeed, Error as _, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use zip::ZipArchive;

use super::state::{
    Bounds, Design, DesignSlot, FrozenJob, FrozenStep, Payload, Setup, StepShape, StoredPlan,
    ToolLine,
};
use crate::commands::sources::sha256_hex;
use crate::commands::steps::MAX_NOTE_CHARS;
use crate::cut_list::sheet::MAX_PIECES;
use crate::cut_list::{CutDesign, Entry, EntryId, fits, store, take};
use crate::cutlog::{self, Calibration, CutEntry, CutLog};
use crate::line_styles::CutAs;
use crate::machines::MachineId;
use crate::prefs::{JobsListLimit, Preferences};
use crate::session::{JobSummary, Origin};

/// The folder in the config dir.
pub const DIR: &str = "recent-jobs";
pub const EXTENSION: &str = "fcjob";
/// Goes up with every change an older FlatCraft cannot read, so it says
/// [`Unusable::Newer`] and not `Damaged`. A new optional field needs
/// nothing: a field nobody knows is passed over. These need a new version
/// and a way to read every earlier one:
///
/// - a field renamed, dropped or with another meaning
/// - a new name in any enum of the file, those of the preset and the step
///   included (a protocol, a tool, a cut strategy)
/// - any new field of [`TransportSpec`], optional or not: it refuses the
///   fields it does not know
///
/// Version 2 is version 1 with a mat of the plotter that lies where 0.6.0
/// takes it for damaged: its grid starts left of or above the zero of the
/// plotter, or sticks out of the mat size. Only a job with such a mat is
/// written as 2, so 0.6.0 still runs every other one.
pub const FORMAT_VERSION: u32 = 2;
const PLAIN_VERSION: u32 = 1;

const KIND: &str = "flatcraft-recent-job";
const HEAD: &str = "head.json";
const JOB: &str = "job.json";
const THUMBNAIL: &str = "thumbnail.png";

const MIB: u64 = 1024 * 1024;
/// The limits of the inflated entries, on write and on read.
const MAX_HEAD: u64 = 64 * 1024;
const MAX_JOB: u64 = 16 * MIB;
const MAX_ENTRY: u64 = 64 * MIB;
const MAX_TOTAL: u64 = 256 * MIB;
const MAX_STEPS: usize = 1000;
/// Three entries a step, the head, the job and the picture.
const MAX_ENTRIES: u16 = 3 * MAX_STEPS as u16 + 3;
/// The file itself: deflate never makes data much larger, and the zip's
/// own headers are small.
const MAX_FILE: u64 = MAX_TOTAL + 4 * MIB;
/// The path elements of the shapes to fill, in one step and in a job. A
/// dense trace has some ten thousand.
const MAX_STEP_ELEMENTS: usize = 1_000_000;
const MAX_JOB_ELEMENTS: usize = 2_000_000;
/// The farthest anything lies from the mat's 0,0: ten times the largest
/// mat ([`flatcraft_device::profile::MAX_SIZE_MM`]).
const MAX_MM: f64 = 100_000.0;
/// The largest number of a shape's placement. Where it puts the shape is
/// held to [`MAX_MM`].
const MAX_PLACE: f64 = 1e9;
/// About four months.
const MAX_ESTIMATE_S: f64 = 1e7;
/// Passes and laps. The presets allow 20.
const MAX_PASSES: u32 = 1000;
/// The longest entry id. The log's own ids are about 20 characters.
pub(crate) const MAX_ID: usize = 128;
/// How old a file without an entry in the log gets before [`sweep`]
/// deletes it. A job's entry is written first, but a sweep can read the
/// log before that and see the file after it. A temp file of a write that
/// crashed goes at the same age: a younger one may still be written.
const ORPHAN_AGE: Duration = Duration::from_secs(3600);

/// Where the job of the log entry `entry_id` is kept; `None` for an id
/// that is no plain name (the log is a file anybody can edit).
pub fn path(config_dir: &Path, entry_id: &str) -> Option<PathBuf> {
    plain_id(entry_id).then(|| config_dir.join(DIR).join(format!("{entry_id}.{EXTENSION}")))
}

/// Whether an entry id can be a part of a file's name.
pub(crate) fn plain_id(entry_id: &str) -> bool {
    !entry_id.is_empty()
        && entry_id.len() <= MAX_ID
        && !entry_id.starts_with('.')
        && entry_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Why there is no job to run again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unusable {
    /// There is no file.
    Missing,
    /// A later FlatCraft wrote it.
    Newer,
    /// It is not what FlatCraft wrote.
    Damaged,
    /// The file is larger than any job FlatCraft keeps.
    TooBig,
}

/// Why a job is not kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotKept {
    /// It ran on the Simulator, which plays it again by itself.
    Simulator,
    /// It has runs of a test pattern's force ladder.
    Ladder,
    /// "Send selected" of test patterns.
    TestCut,
    /// A cross of the assistant that lines up a mat: it is measured once and
    /// means nothing after that.
    Assistant,
}

/// Why a job could not be written.
#[derive(Debug)]
pub enum WriteError {
    /// The disk said no, or the job holds something the file cannot
    /// (`InvalidInput`): a number that is not finite or does not fit, a
    /// step without its medium, a job of [`not_kept`]. Also the refusal of
    /// a linked folder.
    Io(io::Error),
    /// Over the limits of the format.
    TooBig,
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => e.fmt(f),
            Self::TooBig => f.write_str("the job is too big"),
        }
    }
}

impl From<io::Error> for WriteError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

pub(crate) fn unfit(why: &'static str) -> WriteError {
    WriteError::Io(io::Error::new(io::ErrorKind::InvalidInput, why))
}

/// What the log entry says that the frozen job does not know.
#[derive(Debug, Clone, Copy)]
pub struct Logged<'a> {
    pub entry_id: &'a str,
    pub machine_name: &'a str,
    pub document: &'a str,
    pub path: Option<&'a Path>,
    pub unsaved_changes: bool,
}

/// A job read back from disk.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredJob {
    pub entry_id: String,
    pub machine_name: String,
    pub unsaved_changes: bool,
    /// As then, for the preview only: never submitted, `again::rebuild`
    /// makes the job that runs. What a run has only once is empty here:
    /// folder, what the machine held before, blade wear, the document at
    /// the click, and the origin is the person. The preset has no notes.
    pub frozen: Arc<FrozenJob>,
    /// The medium each step was emitted on; `None` for an export.
    pub media: Vec<Option<Media>>,
}

/// Why a job is not kept; `None` for one that is.
pub fn not_kept(job: &FrozenJob) -> Option<NotKept> {
    if job.profile.transport == TransportSpec::Simulator
        || job
            .steps
            .iter()
            .any(|s| matches!(s.payload, Payload::Simulate(_)))
    {
        Some(NotKept::Simulator)
    } else if job.assistant {
        Some(NotKept::Assistant)
    } else if job
        .steps
        .iter()
        .any(|s| s.ladder.is_some() || s.ladder_of.is_some())
    {
        Some(NotKept::Ladder)
    } else if !job.tests_alone.is_empty() {
        Some(NotKept::TestCut)
    } else {
        None
    }
}

// ------------------------------------------------------------ the file's types

#[derive(Serialize, Deserialize)]
struct Head {
    kind: String,
    format_version: u64,
    /// Another version may name it otherwise.
    #[serde(default)]
    entry_id: String,
}

#[derive(Serialize, Deserialize)]
struct JobFile {
    /// Every entry but the head and this one, by name.
    entries: BTreeMap<String, Sum>,
    name: String,
    document: String,
    path: Option<PathBuf>,
    unsaved_changes: bool,
    machine: String,
    machine_name: String,
    profile: PlotterProfile,
    mat_id: String,
    mat: String,
    roll_width_mm: Option<f64>,
    keep_mode: Option<String>,
    mirrored_twice: usize,
    left_out: Vec<String>,
    /// New in 0.6.0 and not written for a job of one document. Never an
    /// entry of its own in the zip: 0.5.0 refuses a file with one more.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    designs: Vec<CutDesign>,
    steps: Vec<StepFile>,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct Sum {
    len: u64,
    sha256: String,
}

impl Sum {
    fn of(data: &[u8]) -> Self {
        Self {
            len: data.len() as u64,
            sha256: sha256_hex(data),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct StepFile {
    payload: PayloadKind,
    step: Step,
    material: String,
    speed: u8,
    force: u8,
    passes: u32,
    source: SourceFile,
    blade: Option<String>,
    blade_depth: Option<u8>,
    cut_intent: Option<CutIntent>,
    tool: ToolFile,
    /// The id of the tool in the list of its machine. This one, the name in
    /// `tool` and `offset_mm` are new in 0.5.0 and not written while unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tool_id: Option<String>,
    /// The offset of the step's blade, when it was not the preset's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    offset_mm: Option<f64>,
    /// What the start check says of the step's tool. These and
    /// `pen_values` are not written while unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    values_note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tool_note: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pen_values: bool,
    summary: SummaryFile,
    estimate_s: f64,
    hidden: bool,
    mirror: Option<Mirror>,
    bounds: Option<Bounds>,
    /// The medium the step was emitted on; none for an export.
    media: Option<Media>,
    calibration: Option<Calibration>,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PayloadKind {
    Commands,
    Export,
}

impl PayloadKind {
    /// What the preset's protocol sends; `None` for a Simulator, whose
    /// jobs are never kept.
    fn needed(profile: &PlotterProfile) -> Option<Self> {
        if profile.transport == TransportSpec::Simulator {
            return None;
        }
        Some(match profile.protocol.language() {
            Some(_) => Self::Commands,
            None => Self::Export,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SourceFile {
    Setting,
    Suggestion,
    Override,
    NoMachine,
    NoData,
}

impl From<ValueSource> for SourceFile {
    fn from(s: ValueSource) -> Self {
        match s {
            ValueSource::Setting => Self::Setting,
            ValueSource::Suggestion => Self::Suggestion,
            ValueSource::Override => Self::Override,
            ValueSource::NoMachine => Self::NoMachine,
            ValueSource::NoData => Self::NoData,
        }
    }
}

impl From<SourceFile> for ValueSource {
    fn from(s: SourceFile) -> Self {
        match s {
            SourceFile::Setting => Self::Setting,
            SourceFile::Suggestion => Self::Suggestion,
            SourceFile::Override => Self::Override,
            SourceFile::NoMachine => Self::NoMachine,
            SourceFile::NoData => Self::NoData,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ToolFile {
    Blade {
        setting: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    Pen {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
}

#[derive(Serialize, Deserialize)]
struct SummaryFile {
    toolpaths: usize,
    cut_mm: f64,
    travel_mm: f64,
    warnings: Vec<String>,
    speed: u8,
    force: u8,
    passes: u32,
}

/// `steps/<n>.plan.json`.
#[derive(Serialize, Deserialize)]
struct PlanFile {
    /// `None` for an export.
    cut: Option<CutFile>,
    shapes: Vec<ShapeFile>,
}

#[derive(Serialize, Deserialize)]
struct CutFile {
    /// In mm.
    home: [f64; 2],
    toolpaths: Vec<PathFile>,
}

#[derive(Serialize, Deserialize)]
struct PathFile {
    /// Whole micrometres.
    points: Vec<[i32; 2]>,
    closed: bool,
    kind: PathKind,
    pass: u32,
    laps: u32,
    lap_range: [usize; 2],
    object: u64,
    path_index: usize,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PathKind {
    Cut,
    Alignment,
    Weed,
}

impl From<ToolpathKind> for PathKind {
    fn from(k: ToolpathKind) -> Self {
        match k {
            ToolpathKind::Cut => Self::Cut,
            ToolpathKind::Alignment => Self::Alignment,
            ToolpathKind::Weed => Self::Weed,
        }
    }
}

impl From<PathKind> for ToolpathKind {
    fn from(k: PathKind) -> Self {
        match k {
            PathKind::Cut => Self::Cut,
            PathKind::Alignment => Self::Alignment,
            PathKind::Weed => Self::Weed,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct ShapeFile {
    object: u64,
    paths: Vec<DrawnFile>,
    place: [f64; 6],
    /// How it is cut; as object outlines, cut through, in a file without it.
    #[serde(default, skip_serializing_if = "is_object_outlines")]
    mode: CutMode,
    /// The path and subpath of its lines that are not cut through.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    uncut: Vec<(usize, usize)>,
}

fn is_object_outlines(mode: &CutMode) -> bool {
    *mode == CutMode::ObjectOutlines
}

/// A path to fill. Not the SVG text a [`CutPath`] is saved as elsewhere:
/// a few characters of that (an arc with a huge radius) can take a parser
/// all the memory there is.
#[derive(Serialize, Deserialize)]
struct DrawnFile {
    /// One letter an element: `M`ove, `L`ine, `Q`uad, `C`ubic, close (`Z`).
    ops: String,
    /// The points of all elements in their order, in the path's own mm.
    points: Vec<[f64; 2]>,
    color: Option<[u8; 3]>,
    label: Option<String>,
    paint: Paint,
}

impl DrawnFile {
    fn of(p: &CutPath) -> Self {
        let mut ops = String::with_capacity(p.path.elements().len());
        let mut points = Vec::new();
        let mut add = |op, pts: &[Point]| {
            ops.push(op);
            points.extend(pts.iter().map(|p| [p.x, p.y]));
        };
        let mut closed = false;
        for el in p.path.elements() {
            match *el {
                PathEl::MoveTo(a) => add('M', &[a]),
                PathEl::LineTo(a) => add('L', &[a]),
                PathEl::QuadTo(a, b) => add('Q', &[a, b]),
                PathEl::CurveTo(a, b, c) => add('C', &[a, b, c]),
                // A second close in a row draws nothing, and the reader
                // takes only one.
                PathEl::ClosePath if closed => {}
                PathEl::ClosePath => add('Z', &[]),
            }
            closed = *el == PathEl::ClosePath;
        }
        Self {
            ops,
            points,
            color: p.color,
            label: p.label.clone(),
            paint: p.paint,
        }
    }

    /// The known letters with as many points as they take, a move first,
    /// and no close straight after a close.
    fn is_good(&self) -> bool {
        let mut need = 0;
        let mut last = b'Z';
        for (i, op) in self.ops.bytes().enumerate() {
            need += match op {
                b'M' | b'L' => 1,
                b'Q' => 2,
                b'C' => 3,
                b'Z' if last != b'Z' => 0,
                _ => return false,
            };
            if i == 0 && op != b'M' {
                return false;
            }
            last = op;
        }
        let stroke = self.paint.stroke.is_none_or(|s| {
            let limit = match s.join {
                Join::Miter { limit } => limit,
                Join::Round | Join::Bevel => 0.0,
            };
            within(&[s.width_mm, limit], MAX_MM)
        });
        need == self.points.len() && stroke
    }

    /// The path of a good one ([`Self::is_good`]).
    fn path(self) -> CutPath {
        let mut path = BezPath::with_capacity(self.ops.len());
        let mut points = self.points.into_iter().map(|[x, y]| Point::new(x, y));
        let mut next = || points.next().unwrap_or_default();
        for op in self.ops.bytes() {
            path.push(match op {
                b'M' => PathEl::MoveTo(next()),
                b'L' => PathEl::LineTo(next()),
                b'Q' => PathEl::QuadTo(next(), next()),
                b'C' => PathEl::CurveTo(next(), next(), next()),
                _ => PathEl::ClosePath,
            });
        }
        CutPath {
            path,
            color: self.color,
            label: self.label,
            paint: self.paint,
        }
    }
}

// ------------------------------------------------------- what both sides check

fn finite(numbers: &[f64]) -> bool {
    numbers.iter().all(|n| n.is_finite())
}

/// Every number from `-max` to `max`; false for one that is not finite.
fn within(numbers: &[f64], max: f64) -> bool {
    numbers.iter().all(|n| n.abs() <= max)
}

/// Whether the mat `m`, which the job is cut on, is good in a file of
/// `version`.
fn good_mat(m: &Media, version: u32) -> bool {
    let plain = version != PLAIN_VERSION || m.validate().is_ok();
    plain && m.validate_lined_up().is_ok()
}

/// `mat_id` is the mat the job uses. Only that one has to be a mat a job can
/// be cut on: the values of another one may leave it no room. In version 1
/// the sizes of every mat have to be good, as 0.6.0 asks for.
fn good_profile(p: &PlotterProfile, mat_id: &str, version: u32) -> bool {
    let knife = match p.knife_compensation {
        KnifeCompensation::Host {
            offset_mm,
            pivot_threshold_deg,
        } => finite(&[offset_mm, pivot_threshold_deg]),
        KnifeCompensation::Firmware { .. } | KnifeCompensation::None => true,
    };
    // `validate_values` leaves the numbers of an export preset alone.
    knife
        && finite(&[
            p.units_per_mm,
            p.scale_x,
            p.scale_y,
            p.blade_offset_mm,
            p.flatten_tolerance_mm,
        ])
        && p.validate_values().is_ok()
        && {
            let used = p.media.iter().find(|m| m.id == mat_id);
            let good = |m: &Media| good_mat(m, version);
            match version {
                PLAIN_VERSION => {
                    p.media.iter().all(|m| m.validate().is_ok()) && used.is_none_or(good)
                }
                _ => p.media.iter().all(finite_mat) && used.is_some_and(good),
            }
        }
}

fn finite_mat(m: &Media) -> bool {
    let g = &m.grid;
    finite(&[
        m.width_mm,
        m.height_mm,
        g.origin_x_mm,
        g.origin_y_mm,
        g.width_mm,
        g.height_mm,
    ])
}

impl JobFile {
    /// The version it is written with: the first one that can hold its mats.
    fn version(&self) -> u32 {
        let of_steps = self.steps.iter().filter_map(|s| s.media.as_ref());
        let mut mats = self.profile.media.iter().chain(of_steps);
        if mats.all(|m| m.validate().is_ok()) {
            PLAIN_VERSION
        } else {
            FORMAT_VERSION
        }
    }

    /// Everything but the entries, for a file of `version`. The same on write
    /// and on read, so what is written can be read.
    fn is_good(&self, version: u32) -> bool {
        let Some(payload) = PayloadKind::needed(&self.profile) else {
            return false;
        };
        (1..=MAX_STEPS).contains(&self.steps.len())
            && good_profile(&self.profile, &self.mat_id, version)
            && self
                .roll_width_mm
                .is_none_or(|w| (0.0..=MAX_MM).contains(&w))
            && self
                .steps
                .iter()
                .all(|s| s.payload == payload && s.is_good(version))
    }
}

/// The longest name read from a file, in characters: longer than any a
/// person can give a job.
pub const MAX_NAME: usize = 255;

/// Cuts a `name` longer than [`MAX_NAME`] where a character ends.
pub fn cut_name(name: &mut String) {
    cut_text(name, MAX_NAME);
}

/// Cuts a `text` longer than `max` characters where a character ends.
pub(crate) fn cut_text(text: &mut String, max: usize) {
    if let Some((at, _)) = text.char_indices().nth(max) {
        text.truncate(at);
    }
}

impl JobFile {
    /// Cuts every name and note a window shows: anybody can edit the file,
    /// and a name is laid out in every frame. A note may be as long as a
    /// person can write one. The mat's name and the media's are cut alike,
    /// so they still match.
    fn cut_names(&mut self) {
        let of_job = [
            &mut self.name,
            &mut self.document,
            &mut self.machine_name,
            &mut self.mat,
            &mut self.profile.name,
        ];
        of_job.into_iter().for_each(cut_name);
        for m in &mut self.profile.media {
            cut_name(&mut m.name);
        }
        self.left_out.truncate(MAX_STEPS);
        self.left_out.iter_mut().for_each(cut_name);
        self.designs.truncate(MAX_PIECES as usize);
        for d in &mut self.designs {
            cut_name(&mut d.name);
            d.entry.iter_mut().for_each(cut_name);
            d.count = d.count.clamp(1, MAX_PIECES);
        }
        for s in &mut self.steps {
            cut_name(&mut s.step.name);
            cut_text(&mut s.step.note, MAX_NOTE_CHARS);
            cut_name(&mut s.material);
            s.blade.iter_mut().for_each(cut_name);
            s.media.iter_mut().for_each(|m| cut_name(&mut m.name));
            cut_name(&mut s.step.tool_name);
            let notes = [&mut s.values_note, &mut s.tool_note];
            for note in notes.into_iter().flatten() {
                cut_text(note, MAX_NOTE_CHARS);
            }
            let ids = [&mut s.step.tool_id, &mut s.tool_id];
            ids.into_iter().flatten().for_each(cut_name);
            let (setting, name) = match &mut s.tool {
                ToolFile::Blade { setting, name } => (setting.as_mut(), name.as_mut()),
                ToolFile::Pen { name } => (None, name.as_mut()),
            };
            setting.into_iter().chain(name).for_each(cut_name);
        }
    }
}

impl StepFile {
    fn is_good(&self, version: u32) -> bool {
        let tool = match self.tool {
            ToolFile::Blade { .. } => Tool::Blade,
            ToolFile::Pen { .. } => Tool::Pen,
        };
        // Only a blade has an offset, and the limits are those of a tool.
        let offset = self.offset_mm.is_none_or(|mm| {
            tool == Tool::Blade && mm > 0.0 && mm <= flatcraft_core::limits::MAX_HOST_OFFSET_MM
        });
        let of_payload = match self.payload {
            PayloadKind::Commands => (self.media.as_ref()).is_some_and(|m| good_mat(m, version)),
            PayloadKind::Export => self.media.is_none() && self.calibration.is_none(),
        };
        tool == self.step.tool
            && of_payload
            && offset
            && finite(&[
                self.step.weed.margin_mm,
                self.step.weed.spacing_mm,
                self.summary.cut_mm,
                self.summary.travel_mm,
            ])
            && (0.0..=MAX_ESTIMATE_S).contains(&self.estimate_s)
            && [
                self.passes,
                self.summary.passes,
                self.step.passes.unwrap_or(0),
            ]
            .iter()
            .all(|p| *p <= MAX_PASSES)
            && self.bounds.is_none_or(|b| {
                within(&[b.x0, b.y0, b.x1, b.y1], MAX_MM) && b.x0 <= b.x1 && b.y0 <= b.y1
            })
            && match &self.calibration {
                Some(Calibration::OffsetSeries { offsets_mm }) => finite(offsets_mm),
                Some(Calibration::Cross { planned_mm }) => finite(planned_mm),
                None => true,
            }
    }
}

impl PathFile {
    fn is_good(&self) -> bool {
        let [from, to] = self.lap_range;
        let passes = 1..=MAX_PASSES;
        from <= to
            && to <= self.points.len()
            && passes.contains(&self.pass)
            && passes.contains(&self.laps)
            && self
                .points
                .iter()
                .flatten()
                .all(|um| f64::from(*um).abs() <= MAX_MM * 1000.0)
    }
}

impl ShapeFile {
    fn is_good(&self) -> bool {
        let place = Affine::new(self.place);
        within(&self.place, MAX_PLACE)
            && self.paths.iter().all(|p| {
                p.is_good()
                    && p.points.iter().all(|[x, y]| {
                        let on_mat = place * Point::new(*x, *y);
                        within(&[on_mat.x, on_mat.y], MAX_MM)
                    })
            })
    }
}

impl PlanFile {
    fn is_good(&self, payload: PayloadKind) -> bool {
        self.cut.is_some() == (payload == PayloadKind::Commands)
            && self.cut.as_ref().is_none_or(|c| {
                within(&c.home, MAX_MM) && c.toolpaths.iter().all(PathFile::is_good)
            })
            && self.shapes.iter().all(ShapeFile::is_good)
    }

    /// The path elements of its shapes.
    fn elements(&self) -> usize {
        self.shapes
            .iter()
            .flat_map(|s| &s.paths)
            .map(|p| p.ops.len())
            .sum()
    }
}

/// Takes the `n` path elements of a step from those `left` for the job;
/// false when that is over a limit.
fn take_elements(left: &mut usize, n: usize) -> bool {
    if n > MAX_STEP_ELEMENTS || n > *left {
        return false;
    }
    *left -= n;
    true
}

/// How much may still be inflated (or written).
pub(crate) struct Budget {
    left: u64,
}

impl Budget {
    fn new() -> Self {
        Self { left: MAX_TOTAL }
    }

    /// One of its own, for a file with other limits.
    pub(crate) fn of(left: u64) -> Self {
        Self { left }
    }

    /// Takes `len` bytes of an entry of at most `limit`; false when that
    /// is over a limit.
    fn take(&mut self, len: u64, limit: u64) -> bool {
        if len > limit || len > self.left {
            return false;
        }
        self.left -= len;
        true
    }

    /// Reads `r` to its end, at most `limit` bytes. The sizes in the zip's
    /// headers are not trusted: the read itself is bounded.
    fn read(&mut self, r: impl Read, limit: u64) -> Result<Vec<u8>, Unusable> {
        let cap = limit.min(self.left);
        let mut data = Vec::new();
        // The end is read too: the zip's checksum is compared there.
        r.take(cap + 1)
            .read_to_end(&mut data)
            .map_err(|_| Unusable::Damaged)?;
        if self.take(data.len() as u64, cap) {
            Ok(data)
        } else {
            Err(Unusable::Damaged)
        }
    }
}

// -------------------------------------------------------------------- writing

/// Micrometres; `None` for a number that is not finite or does not fit.
pub(crate) fn micrometres(mm: f64) -> Option<i32> {
    let um = (mm * 1000.0).round();
    (um >= f64::from(i32::MIN) && um <= f64::from(i32::MAX)).then_some(um as i32)
}

/// The point at whole micrometres.
pub(crate) fn millimetres([x, y]: [i32; 2]) -> Point {
    Point::new(f64::from(x) / 1000.0, f64::from(y) / 1000.0)
}

/// An entry of step `i`.
fn step_entry(i: usize, what: &str) -> String {
    format!("steps/{i}.{what}")
}

fn path_file(t: &Toolpath) -> Option<PathFile> {
    Some(PathFile {
        points: t
            .points
            .iter()
            .map(|p| Some([micrometres(p.x)?, micrometres(p.y)?]))
            .collect::<Option<_>>()?,
        closed: t.closed,
        kind: t.kind.into(),
        pass: t.pass,
        laps: t.laps,
        lap_range: [t.lap_range.start, t.lap_range.end],
        object: t.source.object.0,
        path_index: t.source.path_index,
    })
}

fn plan_file(s: &FrozenStep) -> Option<PlanFile> {
    let cut = match (&s.payload, s.toolpaths()) {
        (Payload::Commands(_), Some((toolpaths, home))) => Some(CutFile {
            home: [home.x, home.y],
            toolpaths: toolpaths.iter().map(path_file).collect::<Option<_>>()?,
        }),
        _ => None,
    };
    Some(PlanFile {
        cut,
        shapes: s
            .shapes
            .iter()
            .map(|s| ShapeFile {
                object: s.object.0,
                paths: s.paths.iter().map(DrawnFile::of).collect(),
                place: s.place.as_coeffs(),
                mode: s.cut.mode,
                uncut: s.cut.uncut.clone(),
            })
            .collect(),
    })
}

/// The medium step `i` of `job` was emitted on: a job run again has the
/// one of then, like its preset ([`FrozenJob::made_for`]).
fn medium(job: &FrozenJob, i: usize) -> Option<&Media> {
    match &job.again {
        Some(a) => a.then.media.get(i)?.as_ref(),
        None => job.steps[i].result.as_ref().map(|r| &r.media),
    }
}

fn step_file(s: &FrozenStep, media: Option<&Media>) -> StepFile {
    let commands = matches!(s.payload, Payload::Commands(_));
    StepFile {
        payload: if commands {
            PayloadKind::Commands
        } else {
            PayloadKind::Export
        },
        step: s.step.clone(),
        material: s.material.clone(),
        speed: s.speed,
        force: s.force,
        passes: s.passes,
        source: s.source.into(),
        blade: s.blade.clone(),
        blade_depth: s.blade_depth,
        cut_intent: s.cut_intent,
        tool: match &s.tool {
            ToolLine::Blade { setting, name } => ToolFile::Blade {
                setting: setting.clone(),
                name: name.clone(),
            },
            ToolLine::Pen { name } => ToolFile::Pen { name: name.clone() },
        },
        tool_id: s.tool_id.clone(),
        offset_mm: s.offset_mm,
        values_note: s.values_note.clone(),
        tool_note: s.tool_note.clone(),
        pen_values: s.pen_values,
        summary: SummaryFile {
            toolpaths: s.summary.toolpaths,
            cut_mm: s.summary.cut_mm,
            travel_mm: s.summary.travel_mm,
            warnings: s.summary.warnings.clone(),
            speed: s.summary.speed,
            force: s.summary.force,
            passes: s.summary.passes,
        },
        estimate_s: s.estimate_s,
        hidden: s.hidden,
        mirror: s.mirror,
        bounds: s.bounds,
        media: media.filter(|_| commands).cloned(),
        calibration: s.calibration().cloned(),
    }
}

/// The entries of a file being written, within the limits.
struct Entries<'a> {
    budget: Budget,
    list: Vec<(String, Cow<'a, [u8]>)>,
}

impl<'a> Entries<'a> {
    fn add(&mut self, name: String, data: Cow<'a, [u8]>) -> Result<(), WriteError> {
        if !self.budget.take(data.len() as u64, MAX_ENTRY) {
            return Err(WriteError::TooBig);
        }
        self.list.push((name, data));
        Ok(())
    }

    fn add_json(&mut self, name: String, v: &impl Serialize) -> Result<(), WriteError> {
        let data = to_json(v, MAX_ENTRY.min(self.budget.left))?;
        self.add(name, data.into())
    }
}

/// Takes at most `left` more bytes, then fails.
struct UpTo {
    data: Vec<u8>,
    left: u64,
}

impl Write for UpTo {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.left = self
            .left
            .checked_sub(buf.len() as u64)
            .ok_or(io::ErrorKind::FileTooLarge)?;
        self.data.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `v` as JSON. Stops as soon as it is longer than `limit`.
pub(crate) fn to_json(v: &impl Serialize, limit: u64) -> Result<Vec<u8>, WriteError> {
    let mut out = UpTo {
        data: Vec::new(),
        left: limit,
    };
    match serde_json::to_writer(&mut out, v) {
        Ok(()) => Ok(out.data),
        // The writer has no other error.
        Err(e) if e.is_io() => Err(WriteError::TooBig),
        Err(e) => Err(WriteError::Io(e.into())),
    }
}

/// Writes the job of the log entry `logged.entry_id`, crash-safely: the
/// whole file or none. Refused when the folder is a link: [`sweep`] does
/// not follow one, so nothing would ever be deleted there.
pub fn write(config_dir: &Path, job: &FrozenJob, logged: &Logged<'_>) -> Result<(), WriteError> {
    let path = path(config_dir, logged.entry_id).ok_or_else(|| unfit("the id is no plain name"))?;
    if not_kept(job).is_some() {
        return Err(unfit("a job like this is not kept"));
    }
    let dir = config_dir.join(DIR);
    if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_symlink()) {
        return Err(unfit("the folder recent-jobs is a link to another place"));
    }
    let bytes = to_bytes(job, logged)?;
    std::fs::create_dir_all(&dir)?;
    fsio::write_atomic(&path, &bytes)?;
    Ok(())
}

fn to_bytes(job: &FrozenJob, logged: &Logged<'_>) -> Result<Vec<u8>, WriteError> {
    if job.steps.len() > MAX_STEPS {
        return Err(WriteError::TooBig);
    }
    let mut profile = job.made_for().clone();
    // The person's own words on the plotter: no part of the job.
    profile.notes = None;
    let mut file = JobFile {
        entries: BTreeMap::new(),
        name: job.name.clone(),
        document: logged.document.into(),
        path: logged.path.map(Path::to_path_buf),
        unsaved_changes: logged.unsaved_changes,
        machine: job.machine.0.clone(),
        machine_name: logged.machine_name.into(),
        profile,
        mat_id: job.mat_id.clone(),
        mat: job.mat.clone(),
        roll_width_mm: job.roll_width_mm,
        keep_mode: job.keep_mode.clone(),
        mirrored_twice: job.mirrored_twice,
        left_out: job.left_out.clone(),
        designs: job.designs.clone(),
        steps: job
            .steps
            .iter()
            .enumerate()
            .map(|(i, s)| step_file(s, medium(job, i)))
            .collect(),
    };
    let version = file.version();
    if !file.is_good(version) {
        return Err(unfit("the job holds something its file cannot"));
    }

    let mut entries = Entries {
        budget: Budget::new(),
        list: Vec::new(),
    };
    let mut elements = MAX_JOB_ELEMENTS;
    let language = job.made_for().protocol.language();
    for (i, s) in job.steps.iter().enumerate() {
        let (bytes, listing): (&[u8], &[ListingLine]) = match &s.payload {
            Payload::Commands(c) if language == Some(c.language()) => (&c.bytes, &c.listing),
            Payload::Export(b) => (b, &[]),
            Payload::Commands(_) | Payload::Simulate(_) => {
                return Err(unfit("a step is in another language than its preset"));
            }
        };
        if listing.len() > bytes.len() {
            return Err(unfit("a listing is longer than its job"));
        }
        // Counted before they are copied.
        let drawn = s.shapes.iter().flat_map(|s| s.paths.iter());
        if !take_elements(&mut elements, drawn.map(|p| p.path.elements().len()).sum()) {
            return Err(WriteError::TooBig);
        }
        entries.add(step_entry(i, "bin"), bytes.into())?;
        let listing: Vec<(&str, &str)> = listing
            .iter()
            .map(|l| (l.command.as_str(), l.note.as_str()))
            .collect();
        entries.add_json(step_entry(i, "listing.json"), &listing)?;
        let plan = plan_file(s)
            .filter(|p| p.is_good(file.steps[i].payload))
            .ok_or_else(|| unfit("a step's plan holds a number its file cannot"))?;
        entries.add_json(step_entry(i, "plan.json"), &plan)?;
    }
    entries.add(THUMBNAIL.into(), job.thumbnail[..].into())?;
    file.entries = entries
        .list
        .iter()
        .map(|(name, data)| (name.clone(), Sum::of(data)))
        .collect();

    let head = Head {
        kind: KIND.into(),
        format_version: version.into(),
        entry_id: logged.entry_id.into(),
    };
    let head = to_json(&head, MAX_HEAD)?;
    let file = to_json(&file, MAX_JOB)?;
    let budget = &mut entries.budget;
    if !budget.take(head.len() as u64, MAX_HEAD) || !budget.take(file.len() as u64, MAX_JOB) {
        return Err(WriteError::TooBig);
    }
    let first = [(HEAD, &head[..]), (JOB, &file[..])];
    let rest = entries.list.iter().map(|(n, d)| (n.as_str(), &d[..]));
    let bytes = pack(first.into_iter().chain(rest)).map_err(io::Error::from)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(WriteError::TooBig);
    }
    Ok(bytes)
}

pub(crate) fn pack<'a>(
    entries: impl Iterator<Item = (&'a str, &'a [u8])>,
) -> zip::result::ZipResult<Vec<u8>> {
    use zip::CompressionMethod::{Deflated, Stored};
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in entries {
        // A PNG is compressed already.
        let method = if name == THUMBNAIL { Stored } else { Deflated };
        let options = zip::write::SimpleFileOptions::default().compression_method(method);
        z.start_file(name, options)?;
        z.write_all(data)?;
    }
    Ok(z.finish()?.into_inner())
}

// -------------------------------------------------------------------- reading

/// The file of `entry_id` and its length.
fn open(config_dir: &Path, entry_id: &str) -> Result<(File, u64), Unusable> {
    let path = path(config_dir, entry_id).ok_or(Unusable::Missing)?;
    open_file(&path, MAX_FILE)
}

/// Opens a plain file of at most `max` bytes and says its length.
pub(crate) fn open_file(path: &Path, max: u64) -> Result<(File, u64), Unusable> {
    let why = |e: io::Error| match e.kind() {
        io::ErrorKind::NotFound => Unusable::Missing,
        _ => Unusable::Damaged,
    };
    // Asked before it is opened: opening a named pipe would wait forever.
    let meta = std::fs::metadata(path).map_err(why)?;
    if !meta.is_file() {
        return Err(Unusable::Damaged);
    }
    if meta.len() > max {
        return Err(Unusable::TooBig);
    }
    Ok((File::open(path).map_err(why)?, meta.len()))
}

/// Opens the zip once its last record says that it holds no more entries
/// than a job can have: the zip crate reads the whole directory at once.
/// The file must end as [`write`] ends it, with the directory right before
/// that record, no comment and no zip64, so the crate reads the same one.
pub(crate) fn open_zip<R: Read + Seek>(mut r: R, len: u64) -> Result<ZipArchive<R>, Unusable> {
    const END: u64 = 22;
    const LOCATOR: u64 = 20;
    /// More than a directory entry of ours takes.
    const PER_ENTRY: u32 = 256;
    let mut tail = [0; (LOCATOR + END) as usize];
    let at = len.checked_sub(LOCATOR + END).ok_or(Unusable::Damaged)?;
    r.seek(SeekFrom::Start(at)).map_err(|_| Unusable::Damaged)?;
    r.read_exact(&mut tail).map_err(|_| Unusable::Damaged)?;
    let (locator, end) = tail.split_at(LOCATOR as usize);
    let u16_at = |i: usize| u16::from_le_bytes([end[i], end[i + 1]]);
    let u32_at = |i: usize| u32::from_le_bytes([end[i], end[i + 1], end[i + 2], end[i + 3]]);
    let (count, size, start) = (u16_at(10), u32_at(12), u32_at(16));
    let ours = end.starts_with(b"PK\x05\x06")
        && !locator.starts_with(b"PK\x06\x07")
        && u32_at(4) == 0
        && u16_at(8) == count
        && u16_at(20) == 0
        && count <= MAX_ENTRIES
        && size <= u32::from(count) * PER_ENTRY
        && u64::from(start) + u64::from(size) + END == len;
    if !ours {
        return Err(Unusable::Damaged);
    }
    r.rewind().map_err(|_| Unusable::Damaged)?;
    let z = ZipArchive::new(r).map_err(|_| Unusable::Damaged)?;
    if z.has_duplicate_names() {
        return Err(Unusable::Damaged);
    }
    Ok(z)
}

pub(crate) fn entry<R: Read + Seek>(
    z: &mut ZipArchive<R>,
    budget: &mut Budget,
    name: &str,
    limit: u64,
) -> Result<Vec<u8>, Unusable> {
    let f = z.by_name(name).map_err(|_| Unusable::Damaged)?;
    budget.read(f, limit)
}

pub(crate) fn from_json<T: DeserializeOwned>(data: &[u8]) -> Result<T, Unusable> {
    serde_json::from_slice(data).map_err(|_| Unusable::Damaged)
}

/// Reads a listing of at most so many lines: a line is a few bytes of
/// text and many times that in memory, and no job has more commands than
/// bytes. So the listing of an export, with none allowed for it, is empty.
struct Listing(usize);

impl<'de> DeserializeSeed<'de> for Listing {
    type Value = Vec<ListingLine>;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for Listing {
    type Value = Vec<ListingLine>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "at most {} listing lines", self.0)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut lines = Vec::new();
        while let Some((command, note)) = seq.next_element()? {
            if lines.len() == self.0 {
                return Err(A::Error::invalid_length(self.0 + 1, &self));
            }
            lines.push(ListingLine { command, note });
        }
        Ok(lines)
    }
}

fn listing(data: &[u8], max: usize) -> Result<Vec<ListingLine>, Unusable> {
    let mut d = serde_json::Deserializer::from_slice(data);
    Listing(max)
        .deserialize(&mut d)
        .and_then(|lines| d.end().map(|()| lines))
        .map_err(|_| Unusable::Damaged)
}

/// Reads `head.json` and gives the version of the file: the only place that
/// says [`Unusable::Newer`].
fn check_head<R: Read + Seek>(
    z: &mut ZipArchive<R>,
    budget: &mut Budget,
    entry_id: &str,
) -> Result<u32, Unusable> {
    let head: Head = from_json(&entry(z, budget, HEAD, MAX_HEAD)?)?;
    if head.kind != KIND {
        return Err(Unusable::Damaged);
    }
    if head.format_version > u64::from(FORMAT_VERSION) {
        return Err(Unusable::Newer);
    }
    match u32::try_from(head.format_version) {
        Ok(v @ PLAIN_VERSION..=FORMAT_VERSION) if head.entry_id == entry_id => Ok(v),
        _ => Err(Unusable::Damaged),
    }
}

/// Whether the job of `entry_id` is there. Parses only `head.json`: cheap
/// enough for every row of Recent. [`read`] can still find it damaged.
pub fn look(config_dir: &Path, entry_id: &str) -> Result<(), Unusable> {
    let (file, len) = open(config_dir, entry_id)?;
    let mut z = open_zip(BufReader::new(file), len)?;
    check_head(&mut z, &mut Budget::new(), entry_id).map(|_| ())
}

/// The whole file: sizes, hashes, shape and the safety check of its
/// bytes. Whether the job fits the machine of today is not looked at.
pub fn read(config_dir: &Path, entry_id: &str) -> Result<StoredJob, Unusable> {
    let (file, _) = open(config_dir, entry_id)?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Unusable::Damaged)?;
    let len = bytes.len() as u64;
    if len > MAX_FILE {
        return Err(Unusable::TooBig);
    }
    let mut z = open_zip(Cursor::new(bytes), len)?;
    let mut budget = Budget::new();
    let version = check_head(&mut z, &mut budget, entry_id)?;
    let mut job: JobFile = from_json(&entry(&mut z, &mut budget, JOB, MAX_JOB)?)?;
    if !job.is_good(version) {
        return Err(Unusable::Damaged);
    }
    job.cut_names();

    // The entries are exactly the ones a job of these steps has, in the
    // zip and in the list of sums.
    let mut names: BTreeSet<String> = (0..job.steps.len())
        .flat_map(|i| ["bin", "listing.json", "plan.json"].map(|what| step_entry(i, what)))
        .collect();
    names.insert(THUMBNAIL.into());
    if !names.iter().eq(job.entries.keys()) {
        return Err(Unusable::Damaged);
    }
    names.extend([HEAD.into(), JOB.into()]);
    if z.len() != names.len() || !names.iter().all(|n| z.index_for_name(n).is_some()) {
        return Err(Unusable::Damaged);
    }

    let mut summed = |name: &str| {
        let sum = job.entries.get(name).ok_or(Unusable::Damaged)?;
        let data = entry(&mut z, &mut budget, name, sum.len.min(MAX_ENTRY))?;
        if Sum::of(&data) == *sum {
            Ok(data)
        } else {
            Err(Unusable::Damaged)
        }
    };
    let mut steps = Vec::with_capacity(job.steps.len());
    let mut media = Vec::with_capacity(job.steps.len());
    let mut elements = MAX_JOB_ELEMENTS;
    let thumbnail = summed(THUMBNAIL)?;
    for (i, s) in job.steps.into_iter().enumerate() {
        let bytes = summed(&step_entry(i, "bin"))?;
        let lines = match s.payload {
            PayloadKind::Commands => bytes.len(),
            PayloadKind::Export => 0,
        };
        let listing = listing(&summed(&step_entry(i, "listing.json"))?, lines)?;
        let plan: PlanFile = from_json(&summed(&step_entry(i, "plan.json"))?)?;
        if !plan.is_good(s.payload) || !take_elements(&mut elements, plan.elements()) {
            return Err(Unusable::Damaged);
        }
        media.push(s.media.clone());
        steps.push(frozen_step(s, &job.profile, bytes, listing, plan)?);
    }
    Ok(StoredJob {
        entry_id: entry_id.into(),
        machine_name: job.machine_name.clone(),
        unsaved_changes: job.unsaved_changes,
        frozen: Arc::new(FrozenJob {
            name: job.name,
            document: job.document,
            path: job.path,
            machine: MachineId(job.machine),
            machine_name: job.machine_name,
            thumbnail: Arc::new(thumbnail),
            mat_id: job.mat_id,
            mat: job.mat,
            steps,
            origin: Origin::User,
            profile: job.profile,
            folder: None,
            keep_mode: job.keep_mode,
            previous: Setup::default(),
            tests_alone: Vec::new(),
            left_out: job.left_out,
            mirrored_twice: job.mirrored_twice,
            blade_cut_m: None,
            at_click: None,
            roll_width_mm: job.roll_width_mm,
            again: None,
            moved: false,
            on_its_own: false,
            part_of_a_job: false,
            without_a_test: false,
            goes_back: false,
            earlier: Default::default(),
            designs: job.designs,
            assistant: false,
            design: DesignSlot::default(),
        }),
        media,
    })
}

fn toolpath(t: PathFile) -> Toolpath {
    let source = PathRef {
        object: ObjectId(t.object),
        path_index: t.path_index,
    };
    let points = t.points.into_iter().map(millimetres).collect();
    Toolpath {
        pass: t.pass,
        laps: t.laps,
        kind: t.kind.into(),
        lap_range: t.lap_range[0]..t.lap_range[1],
        ..Toolpath::new(points, t.closed, source)
    }
}

/// The step `s` of a good job file with its own entries, `plan` a good one.
fn frozen_step(
    s: StepFile,
    profile: &PlotterProfile,
    bytes: Vec<u8>,
    listing: Vec<ListingLine>,
    plan: PlanFile,
) -> Result<FrozenStep, Unusable> {
    let payload = match profile.protocol.language() {
        Some(language) => {
            let job = EmittedJob {
                bytes,
                listing,
                collapsed: Vec::new(),
                language,
            };
            Payload::Commands(CheckedJob::check(job).map_err(|_| Unusable::Damaged)?)
        }
        None => Payload::Export(bytes),
    };
    let calibration = s.calibration;
    let stored = plan.cut.map(|c| {
        Arc::new(StoredPlan {
            toolpaths: c.toolpaths.into_iter().map(toolpath).collect(),
            home: Point::new(c.home[0], c.home[1]),
            calibration,
            media: s.media,
        })
    });
    Ok(FrozenStep {
        step: s.step,
        material: s.material,
        speed: s.speed,
        force: s.force,
        passes: s.passes,
        source: s.source.into(),
        blade: s.blade,
        blade_depth: s.blade_depth,
        cut_intent: s.cut_intent,
        tool: match s.tool {
            ToolFile::Blade { setting, name } => ToolLine::Blade { setting, name },
            ToolFile::Pen { name } => ToolLine::Pen { name },
        },
        tool_id: s.tool_id,
        offset_mm: s.offset_mm,
        values_note: s.values_note,
        tool_note: s.tool_note,
        // Not kept: whoever runs the job again looks it up ([`super::again`]).
        panel: None,
        pen_values: s.pen_values,
        blade_cut_m: None,
        payload,
        summary: JobSummary {
            toolpaths: s.summary.toolpaths,
            cut_mm: s.summary.cut_mm,
            travel_mm: s.summary.travel_mm,
            warnings: s.summary.warnings,
            speed: s.summary.speed,
            force: s.summary.force,
            passes: s.summary.passes,
        },
        estimate_s: s.estimate_s,
        result: None,
        stored,
        hidden: s.hidden,
        ladder: None,
        ladder_of: None,
        sim: None,
        sim_error: None,
        mirror: s.mirror,
        bounds: s.bounds,
        shapes: plan
            .shapes
            .into_iter()
            .map(|s| StepShape {
                object: ObjectId(s.object),
                paths: Arc::new(s.paths.into_iter().map(DrawnFile::path).collect()),
                place: Affine::new(s.place),
                cut: CutAs {
                    mode: s.mode,
                    uncut: s.uncut,
                },
            })
            .collect(),
    })
}

// ------------------------------------------------------------------ the design

pub const DESIGN_EXTENSION: &str = "fcdesign";

/// Why a job under Recent has no design.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoDesign {
    /// There is no file: the job is older than 0.6.0, cut a test pattern,
    /// or its design could not be written. The log does not say which.
    Missing,
    NotForThisKind,
    Joined,
    Damaged,
}

impl NoDesign {
    pub fn text(self) -> &'static str {
        match self {
            Self::Missing => {
                "FlatCraft has no design of this job. Jobs sent before 0.6.0 and jobs with a test pattern don't keep one."
            }
            Self::NotForThisKind => "FlatCraft keeps no design for this kind of job.",
            Self::Joined => "This job was cut together. \"Run it again\" repeats the whole sheet.",
            Self::Damaged => "The design of this job can't be read any more.",
        }
    }
}

pub fn design_path(config_dir: &Path, entry_id: &str) -> Option<PathBuf> {
    path(config_dir, entry_id).map(|p| p.with_extension(DESIGN_EXTENSION))
}

/// The head of the design of the job logged as `entry`: what a row under
/// Recent is checked with ([`crate::cut_list::fits::facts`]). It reads the
/// head alone, never the design. It looks at the disk, so call it away from
/// the window's thread and keep the answer until the log changes.
pub fn design_head(config_dir: &Path, entry: &CutEntry) -> Result<Entry, NoDesign> {
    read_head(config_dir, &entry.id, || why_none(Some(entry)))
}

/// The design of the job `entry_id`, as it was saved, without its shapes.
pub fn design(config_dir: &Path, entry_id: &str) -> Result<Document, NoDesign> {
    design_with_head(config_dir, entry_id).map(|(_, design)| design)
}

/// [`design_head`] and [`design`] in one.
pub(crate) fn design_with_head(
    config_dir: &Path,
    entry_id: &str,
) -> Result<(Entry, Document), NoDesign> {
    let head = read_head(config_dir, entry_id, || {
        why_none(cutlog::read(config_dir).get(entry_id))
    })?;
    let path = design_path(config_dir, entry_id).ok_or(NoDesign::Damaged)?;
    let design = store::read_design_at(&path).map_err(|_| NoDesign::Damaged)?;
    Ok((head, design))
}

/// Gives `job`, a repeat of the job `entry_id`, that one's design file,
/// opened and not read: nothing about a design delays a cut or stops it.
pub(crate) fn carry_design(config_dir: &Path, entry_id: &str, job: &mut FrozenJob) {
    let Some(path) = design_path(config_dir, entry_id) else {
        return;
    };
    job.design = match open_file(&path, store::MAX_FILE) {
        Ok((file, len)) => DesignSlot::new(Design::Kept {
            file,
            len,
            of: entry_id.into(),
        }),
        Err(Unusable::Missing) => DesignSlot::default(),
        Err(_) => DesignSlot::new(Design::Unreadable),
    };
}

fn read_head(
    config_dir: &Path,
    entry_id: &str,
    missing: impl FnOnce() -> NoDesign,
) -> Result<Entry, NoDesign> {
    let Some(path) = design_path(config_dir, entry_id) else {
        return Err(missing());
    };
    match store::read_head_at(&path) {
        Ok(head) if head.id.0 == entry_id => Ok(head),
        Err(Unusable::Missing) => Err(missing()),
        _ => Err(NoDesign::Damaged),
    }
}

/// Why the job logged as `entry` has no file with its design. A job the log
/// does not have never ran on a plotter or a file machine.
fn why_none(entry: Option<&CutEntry>) -> NoDesign {
    let Some(e) = entry else {
        return NoDesign::NotForThisKind;
    };
    let test = e.test_cut || e.calibration.is_some() || e.steps.iter().any(|s| s.ladder.is_some());
    if !e.designs.is_empty() {
        NoDesign::Joined
    } else if test {
        NoDesign::NotForThisKind
    } else {
        NoDesign::Missing
    }
}

/// Why the design of a repeat is not the old job's.
const OLD_UNREADABLE: &str = "the old design can't be read any more";

/// Writes the design of `job`, logged as `entry`, beside its data: an entry
/// file of the cut list. Nothing for a job that keeps none
/// ([`take::of_job`]). A repeat takes the old file over, under its own
/// entry. Slow.
pub(crate) fn write_design(
    config_dir: &Path,
    job: &FrozenJob,
    entry: &CutEntry,
) -> Result<(), String> {
    let path = || design_path(config_dir, &entry.id).ok_or("the id is no plain name");
    job.design.with(|held| match held {
        None => Ok(()),
        Some(Design::Frozen {
            document,
            only,
            plotter_name,
        }) => {
            let taken = take::of_job(job, document, only.as_deref(), plotter_name, entry)
                .map_err(fits::reason)?;
            let Some((head, design)) = taken else {
                return Ok(());
            };
            store::write_at(&path()?, &head, &design, &job.thumbnail).map_err(|e| e.to_string())
        }
        Some(Design::Kept { file, len, of }) => {
            let renamed = |old: Entry| Entry {
                id: EntryId(entry.id.clone()),
                name: crate::job::display_name(&entry.document),
                date: entry.date.clone(),
                machine: Some(job.machine.clone()),
                machine_name: job.machine_name.clone(),
                ..old
            };
            store::copy_at(file, *len, of, &path()?, renamed)
                .map_err(|_| OLD_UNREADABLE)?
                .map_err(|e| e.to_string())
        }
        Some(Design::Unreadable) => Err(OLD_UNREADABLE.into()),
    })
}

// ------------------------------------------------------------------- cleaning

/// The ids of the entries Recent can show with `limit` at `now` (seconds
/// since 1970). The list hides the test machine's jobs without the
/// Developer switch and takes the limit after that, so both lists count.
/// An entry whose time cannot be read is kept too.
pub fn keep_ids(log: &CutLog, limit: JobsListLimit, now: i64) -> HashSet<String> {
    let mut keep = HashSet::new();
    let mut timed = Vec::new();
    // Of two jobs that ended in the same second the later line is the
    // newer one, as in the list.
    for e in log.entries.iter().rev() {
        match cutlog::seconds(&e.date) {
            Some(at) => timed.push((at, e)),
            None => {
                keep.insert(e.id.clone());
            }
        }
    }
    timed.sort_by_key(|(at, _)| Reverse(*at));
    for with_tests in [true, false] {
        let listed = timed.iter().filter(|(_, e)| with_tests || !e.is_test());
        let id = |(_, e): &(i64, &CutEntry)| e.id.clone();
        match limit.clamped() {
            JobsListLimit::Last(n) => keep.extend(listed.take(n as usize).map(id)),
            JobsListLimit::Days(n) => {
                let since = now - i64::from(n) * 86_400;
                keep.extend(listed.filter(|(at, _)| *at >= since).map(id));
            }
        }
    }
    keep
}

/// Deletes the data of the jobs Recent does not show any more, as the
/// saved preferences and the cut log say. Best effort, and it reads the
/// whole log: never call it on the UI thread or under the session lock.
///
/// A file without an entry goes once it is [`ORPHAN_AGE`] old, but stays
/// when lines of the log were skipped: one of them may be its entry. When
/// the preferences or the log cannot be read, or the log has no jobs, only
/// the data of jobs removed from the journal goes. Temp files of crashed
/// writes go at that age whatever the log says. Nothing but plain files
/// named like ours is touched, and no link is followed.
pub fn sweep(config_dir: &Path, now: SystemTime) {
    let dir = config_dir.join(DIR);
    if !std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
        return;
    }
    let log = cutlog::read(config_dir);
    let keep = match Preferences::read(config_dir) {
        // A log that cannot be read has no entries.
        Ok(prefs) if !log.entries.is_empty() => {
            let now = now
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
            Some(keep_ids(&log, prefs.jobs_list, now))
        }
        _ => None,
    };
    let logged: HashSet<&str> = log.entries.iter().map(|e| e.id.as_str()).collect();
    let files = match std::fs::read_dir(&dir) {
        Ok(files) => files,
        Err(e) => {
            say_on_stderr!("warning: cannot list {}: {e}", dir.display());
            return;
        }
    };
    for file in files.filter_map(Result::ok) {
        let name = file.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        // Not true for a link.
        if !file.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        let goes = if let Some(id) = swept_id(name) {
            log.removed.contains(id)
                || keep.as_ref().is_some_and(|keep| {
                    !keep.contains(id)
                        && (logged.contains(id)
                            || (log.diagnostics.is_empty() && is_old(&file, now)))
                })
        } else {
            is_temp(name) && is_old(&file, now)
        };
        if goes {
            delete(&file.path());
        }
    }
}

/// The entry id in the file name `name`; `None` for a name the sweep
/// leaves alone. The log's own ids have no dot.
fn swept_id(name: &str) -> Option<&str> {
    let (id, extension) = name.rsplit_once('.')?;
    if extension != EXTENSION && extension != DESIGN_EXTENSION {
        return None;
    }
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_');
    (!id.is_empty() && id.bytes().all(plain)).then_some(id)
}

/// The file a temp file of [`fsio::write_atomic`] was written for, from
/// its name `.<file>.<process>.<n>.tmp`.
pub(crate) fn temp_target(name: &str) -> Option<&str> {
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    let (rest, n) = name
        .strip_prefix('.')?
        .strip_suffix(".tmp")?
        .rsplit_once('.')?;
    let (file, process) = rest.rsplit_once('.')?;
    (digits(process) && digits(n)).then_some(file)
}

fn is_temp(name: &str) -> bool {
    temp_target(name).and_then(swept_id).is_some()
}

/// Older than [`ORPHAN_AGE`] at `now`.
pub(crate) fn is_old(file: &std::fs::DirEntry, now: SystemTime) -> bool {
    let written = file.metadata().and_then(|m| m.modified()).ok();
    written
        .and_then(|t| now.duration_since(t).ok())
        .is_some_and(|age| age > ORPHAN_AGE)
}

/// Deletes the data of the jobs `ids`; one without any is no error. What
/// cannot be deleted now goes in a later [`sweep`] when the log says that
/// the job was removed.
pub fn remove(config_dir: &Path, ids: &[String]) {
    let both = |id: &String| [path(config_dir, id), design_path(config_dir, id)];
    for path in ids.iter().flat_map(both).flatten() {
        if std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
            delete(&path);
        }
    }
}

pub(crate) fn delete(path: &Path) {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            say_on_stderr!("warning: cannot delete {}: {e}", path.display());
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Endless zeros that count what is taken from them.
    struct Zeros(u64);

    impl Read for Zeros {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            buf.fill(0);
            self.0 += buf.len() as u64;
            Ok(buf.len())
        }
    }

    #[test]
    fn a_read_stops_at_the_limit_and_at_what_is_left() {
        let mut zeros = Zeros(0);
        let mut b = Budget::new();
        assert_eq!(b.read(&mut zeros, 1000), Err(Unusable::Damaged));
        assert_eq!(zeros.0, 1001);
        let mut b = Budget { left: 100 };
        assert_eq!(b.read(&[0u8; 60][..], 1000).unwrap().len(), 60);
        let mut zeros = Zeros(0);
        assert_eq!(b.read(&mut zeros, 1000), Err(Unusable::Damaged));
        assert_eq!(zeros.0, 41, "the rest of the total");
        assert_eq!(b.read(&[0u8; 40][..], 1000).unwrap().len(), 40);
        assert!(b.take(0, 1000));
        assert!(!b.take(1, 1000));
    }

    #[test]
    fn json_stops_at_the_limit() {
        use std::cell::Cell;
        struct Counted<'a>(&'a Cell<usize>);
        impl Serialize for Counted<'_> {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                self.0.set(self.0.get() + 1);
                s.serialize_u8(7)
            }
        }
        let n = Cell::new(0);
        let list: Vec<_> = (0..1000).map(|_| Counted(&n)).collect();
        assert!(matches!(to_json(&list, 10), Err(WriteError::TooBig)));
        assert!(n.get() <= 10, "{} written", n.get());
        assert_eq!(to_json(&[1, 2], 5).unwrap(), b"[1,2]");
        assert!(matches!(to_json(&[1, 2], 4), Err(WriteError::TooBig)));
    }

    #[test]
    fn elements_have_a_limit_for_a_step_and_for_a_job() {
        let mut left = MAX_JOB_ELEMENTS;
        assert!(!take_elements(&mut left, MAX_STEP_ELEMENTS + 1));
        assert!(take_elements(&mut left, MAX_STEP_ELEMENTS));
        assert!(take_elements(&mut left, MAX_STEP_ELEMENTS));
        assert!(!take_elements(&mut left, 1));
    }

    #[test]
    fn micrometres_never_wrap() {
        assert_eq!(micrometres(1.2346), Some(1235));
        assert_eq!(micrometres(-0.0004), Some(0));
        assert_eq!(micrometres(2_147_483.647), Some(i32::MAX));
        for bad in [2_147_483.648, -2_147_483.649, f64::NAN, f64::INFINITY] {
            assert_eq!(micrometres(bad), None, "{bad}");
        }
    }
}
