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
//! The types here are the file's own; what they take from elsewhere
//! (`Step`, `PlotterProfile`, `Media`, `CutPath`, `Bounds`, `Calibration`)
//! is saved in other files too and keeps loading there.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, BufReader, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use flatcraft_core::document::{Mirror, ObjectId, Step, Tool};
use flatcraft_core::geometry::CutPath;
use flatcraft_device::fsio;
use flatcraft_device::gpgl::{CheckedJob, EmittedJob};
use flatcraft_device::job::ListingLine;
use flatcraft_device::{KnifeCompensation, Media, PlotterProfile, TransportSpec};
use flatcraft_materials::ValueSource;
use flatcraft_materials::facts::CutIntent;
use flatcraft_path::{PathRef, Toolpath, ToolpathKind};
use kurbo::{Affine, Point};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use zip::ZipArchive;

use super::state::{
    Bounds, FrozenJob, FrozenStep, Payload, Setup, StepShape, StoredPlan, ToolLine,
};
use crate::commands::sources::sha256_hex;
use crate::cutlog::Calibration;
use crate::machines::MachineId;
use crate::session::{JobSummary, Origin};

/// The folder in the config dir.
pub const DIR: &str = "recent-jobs";
pub const EXTENSION: &str = "fcjob";
pub const FORMAT_VERSION: u32 = 1;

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
/// The longest entry id. The log's own ids are about 20 characters.
const MAX_ID: usize = 128;

/// Where the job of the log entry `entry_id` is kept; `None` for an id
/// that is no plain name (the log is a file anybody can edit).
pub fn path(config_dir: &Path, entry_id: &str) -> Option<PathBuf> {
    let plain = !entry_id.is_empty()
        && entry_id.len() <= MAX_ID
        && !entry_id.starts_with('.')
        && entry_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    plain.then(|| config_dir.join(DIR).join(format!("{entry_id}.{EXTENSION}")))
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
}

/// Why a job could not be written.
#[derive(Debug)]
pub enum WriteError {
    /// The disk said no, or the job holds something the file cannot
    /// (`InvalidInput`): a number that is not finite or does not fit, a
    /// step without its medium, a job of [`not_kept`].
    Io(io::Error),
    /// Over the limits of the format.
    TooBig,
}

impl From<io::Error> for WriteError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

fn unfit(why: &'static str) -> WriteError {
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
    Blade { setting: Option<String> },
    Pen,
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
struct PlanFile<'a> {
    /// `None` for an export.
    cut: Option<CutFile>,
    shapes: Vec<ShapeFile<'a>>,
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
enum PathKind {
    Cut,
    Alignment,
    Weed,
}

#[derive(Serialize, Deserialize)]
struct ShapeFile<'a> {
    object: u64,
    paths: Cow<'a, [CutPath]>,
    place: [f64; 6],
}

// ------------------------------------------------------- what both sides check

fn finite(numbers: &[f64]) -> bool {
    numbers.iter().all(|n| n.is_finite())
}

fn good_profile(p: &PlotterProfile) -> bool {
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
        && p.media.iter().all(|m| m.validate().is_ok())
}

impl JobFile {
    /// Everything but the entries. The same on write and on read, so what
    /// is written can be read.
    fn is_good(&self) -> bool {
        let Some(payload) = PayloadKind::needed(&self.profile) else {
            return false;
        };
        (1..=MAX_STEPS).contains(&self.steps.len())
            && good_profile(&self.profile)
            && self.roll_width_mm.is_none_or(f64::is_finite)
            && self
                .steps
                .iter()
                .all(|s| s.payload == payload && s.is_good())
    }
}

impl StepFile {
    fn is_good(&self) -> bool {
        let tool = match self.tool {
            ToolFile::Blade { .. } => Tool::Blade,
            ToolFile::Pen => Tool::Pen,
        };
        let of_payload = match self.payload {
            PayloadKind::Commands => self.media.as_ref().is_some_and(|m| m.validate().is_ok()),
            PayloadKind::Export => self.media.is_none() && self.calibration.is_none(),
        };
        tool == self.step.tool
            && of_payload
            && finite(&[
                self.step.weed.margin_mm,
                self.step.weed.spacing_mm,
                self.summary.cut_mm,
                self.summary.travel_mm,
                self.estimate_s,
            ])
            && self.estimate_s >= 0.0
            && self
                .bounds
                .is_none_or(|b| finite(&[b.x0, b.y0, b.x1, b.y1]) && b.x0 <= b.x1 && b.y0 <= b.y1)
            && match &self.calibration {
                Some(Calibration::OffsetSeries { offsets_mm }) => finite(offsets_mm),
                None => true,
            }
    }
}

impl PlanFile<'_> {
    fn is_good(&self, payload: PayloadKind) -> bool {
        self.cut.is_some() == (payload == PayloadKind::Commands)
            && self.cut.as_ref().is_none_or(|c| {
                finite(&c.home)
                    && c.toolpaths.iter().all(|t| {
                        let [from, to] = t.lap_range;
                        from <= to && to <= t.points.len() && t.pass >= 1 && t.laps >= 1
                    })
            })
            && self
                .shapes
                .iter()
                .all(|s| finite(&s.place) && s.paths.iter().all(|p| p.path.is_finite()))
    }
}

/// How much may still be inflated (or written).
struct Budget {
    left: u64,
}

impl Budget {
    fn new() -> Self {
        Self { left: MAX_TOTAL }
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
fn micrometres(mm: f64) -> Option<i32> {
    let um = (mm * 1000.0).round();
    (um >= f64::from(i32::MIN) && um <= f64::from(i32::MAX)).then_some(um as i32)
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
        kind: match t.kind {
            ToolpathKind::Cut => PathKind::Cut,
            ToolpathKind::Alignment => PathKind::Alignment,
            ToolpathKind::Weed => PathKind::Weed,
        },
        pass: t.pass,
        laps: t.laps,
        lap_range: [t.lap_range.start, t.lap_range.end],
        object: t.source.object.0,
        path_index: t.source.path_index,
    })
}

fn plan_file(s: &FrozenStep) -> Option<PlanFile<'_>> {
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
                paths: Cow::Borrowed(&s.paths[..]),
                place: s.place.as_coeffs(),
            })
            .collect(),
    })
}

fn step_file(s: &FrozenStep) -> StepFile {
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
            ToolLine::Blade { setting } => ToolFile::Blade {
                setting: setting.clone(),
            },
            ToolLine::Pen => ToolFile::Pen,
        },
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
        media: s
            .result
            .as_ref()
            .filter(|_| commands)
            .map(|r| r.media.clone()),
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
}

fn to_json(v: &impl Serialize) -> Result<Vec<u8>, WriteError> {
    serde_json::to_vec(v).map_err(|e| WriteError::Io(e.into()))
}

/// Writes the job of the log entry `logged.entry_id`, crash-safely: the
/// whole file or none.
pub fn write(config_dir: &Path, job: &FrozenJob, logged: &Logged<'_>) -> Result<(), WriteError> {
    let path = path(config_dir, logged.entry_id).ok_or_else(|| unfit("the id is no plain name"))?;
    if not_kept(job).is_some() {
        return Err(unfit("a job like this is not kept"));
    }
    let bytes = to_bytes(job, logged)?;
    std::fs::create_dir_all(config_dir.join(DIR))?;
    fsio::write_atomic(&path, &bytes)?;
    Ok(())
}

fn to_bytes(job: &FrozenJob, logged: &Logged<'_>) -> Result<Vec<u8>, WriteError> {
    if job.steps.len() > MAX_STEPS {
        return Err(WriteError::TooBig);
    }
    let mut profile = job.profile.clone();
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
        steps: job.steps.iter().map(step_file).collect(),
    };
    if !file.is_good() {
        return Err(unfit("the job holds something its file cannot"));
    }

    let mut entries = Entries {
        budget: Budget::new(),
        list: Vec::new(),
    };
    for (i, s) in job.steps.iter().enumerate() {
        let (bytes, listing): (&[u8], &[ListingLine]) = match &s.payload {
            Payload::Commands(c) if job.profile.protocol.language() == Some(c.language()) => {
                (&c.bytes, &c.listing)
            }
            Payload::Export(b) => (b, &[]),
            Payload::Commands(_) | Payload::Simulate(_) => {
                return Err(unfit("a step is in another language than its preset"));
            }
        };
        entries.add(step_entry(i, "bin"), bytes.into())?;
        let listing: Vec<(&str, &str)> = listing
            .iter()
            .map(|l| (l.command.as_str(), l.note.as_str()))
            .collect();
        entries.add(step_entry(i, "listing.json"), to_json(&listing)?.into())?;
        let plan = plan_file(s)
            .filter(|p| p.is_good(file.steps[i].payload))
            .ok_or_else(|| unfit("a step's plan holds a number its file cannot"))?;
        entries.add(step_entry(i, "plan.json"), to_json(&plan)?.into())?;
    }
    entries.add(THUMBNAIL.into(), job.thumbnail[..].into())?;
    file.entries = entries
        .list
        .iter()
        .map(|(name, data)| (name.clone(), Sum::of(data)))
        .collect();

    let head = to_json(&Head {
        kind: KIND.into(),
        format_version: FORMAT_VERSION.into(),
        entry_id: logged.entry_id.into(),
    })?;
    let file = to_json(&file)?;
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

fn pack<'a>(entries: impl Iterator<Item = (&'a str, &'a [u8])>) -> zip::result::ZipResult<Vec<u8>> {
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
    let why = |e: io::Error| match e.kind() {
        io::ErrorKind::NotFound => Unusable::Missing,
        _ => Unusable::Damaged,
    };
    let path = path(config_dir, entry_id).ok_or(Unusable::Missing)?;
    // Asked before it is opened: opening a named pipe would wait forever.
    let meta = std::fs::metadata(&path).map_err(why)?;
    if !meta.is_file() {
        return Err(Unusable::Damaged);
    }
    if meta.len() > MAX_FILE {
        return Err(Unusable::TooBig);
    }
    Ok((File::open(&path).map_err(why)?, meta.len()))
}

/// Opens the zip once its last record says that it holds no more entries
/// than a job can have: the zip crate reads the whole directory at once.
/// The file must end as [`write`] ends it, with the directory right before
/// that record, no comment and no zip64, so the crate reads the same one.
fn open_zip<R: Read + Seek>(mut r: R, len: u64) -> Result<ZipArchive<R>, Unusable> {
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

fn entry<R: Read + Seek>(
    z: &mut ZipArchive<R>,
    budget: &mut Budget,
    name: &str,
    limit: u64,
) -> Result<Vec<u8>, Unusable> {
    let f = z.by_name(name).map_err(|_| Unusable::Damaged)?;
    budget.read(f, limit)
}

fn from_json<T: DeserializeOwned>(data: &[u8]) -> Result<T, Unusable> {
    serde_json::from_slice(data).map_err(|_| Unusable::Damaged)
}

/// Reads `head.json`: the only place that says [`Unusable::Newer`].
fn check_head<R: Read + Seek>(
    z: &mut ZipArchive<R>,
    budget: &mut Budget,
    entry_id: &str,
) -> Result<(), Unusable> {
    let head: Head = from_json(&entry(z, budget, HEAD, MAX_HEAD)?)?;
    if head.kind != KIND {
        return Err(Unusable::Damaged);
    }
    if head.format_version > u64::from(FORMAT_VERSION) {
        return Err(Unusable::Newer);
    }
    if head.format_version != u64::from(FORMAT_VERSION) || head.entry_id != entry_id {
        return Err(Unusable::Damaged);
    }
    Ok(())
}

/// Whether the job of `entry_id` is there. Parses only `head.json`: cheap
/// enough for every row of Recent. [`read`] can still find it damaged.
pub fn look(config_dir: &Path, entry_id: &str) -> Result<(), Unusable> {
    let (file, len) = open(config_dir, entry_id)?;
    let mut z = open_zip(BufReader::new(file), len)?;
    check_head(&mut z, &mut Budget::new(), entry_id)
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
    check_head(&mut z, &mut budget, entry_id)?;
    let job: JobFile = from_json(&entry(&mut z, &mut budget, JOB, MAX_JOB)?)?;
    if !job.is_good() {
        return Err(Unusable::Damaged);
    }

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
    let thumbnail = summed(THUMBNAIL)?;
    for (i, mut s) in job.steps.into_iter().enumerate() {
        let bytes = summed(&step_entry(i, "bin"))?;
        let listing = from_json(&summed(&step_entry(i, "listing.json"))?)?;
        let plan: PlanFile<'static> = from_json(&summed(&step_entry(i, "plan.json"))?)?;
        media.push(s.media.take());
        steps.push(frozen_step(s, &job.profile, bytes, listing, plan)?);
    }
    Ok(StoredJob {
        entry_id: entry_id.into(),
        machine_name: job.machine_name,
        unsaved_changes: job.unsaved_changes,
        frozen: Arc::new(FrozenJob {
            name: job.name,
            document: job.document,
            path: job.path,
            machine: MachineId(job.machine),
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
        }),
        media,
    })
}

fn toolpath(t: PathFile) -> Toolpath {
    let source = PathRef {
        object: ObjectId(t.object),
        path_index: t.path_index,
    };
    let points = t
        .points
        .into_iter()
        .map(|[x, y]| Point::new(f64::from(x) / 1000.0, f64::from(y) / 1000.0))
        .collect();
    Toolpath {
        pass: t.pass,
        laps: t.laps,
        kind: match t.kind {
            PathKind::Cut => ToolpathKind::Cut,
            PathKind::Alignment => ToolpathKind::Alignment,
            PathKind::Weed => ToolpathKind::Weed,
        },
        lap_range: t.lap_range[0]..t.lap_range[1],
        ..Toolpath::new(points, t.closed, source)
    }
}

/// The step `s` of a good job file with its own entries.
fn frozen_step(
    s: StepFile,
    profile: &PlotterProfile,
    bytes: Vec<u8>,
    listing: Vec<(String, String)>,
    plan: PlanFile<'_>,
) -> Result<FrozenStep, Unusable> {
    if !plan.is_good(s.payload) {
        return Err(Unusable::Damaged);
    }
    let payload = match profile.protocol.language() {
        Some(language) => {
            let job = EmittedJob {
                bytes,
                listing: listing
                    .into_iter()
                    .map(|(command, note)| ListingLine { command, note })
                    .collect(),
                collapsed: Vec::new(),
                language,
            };
            Payload::Commands(CheckedJob::check(job).map_err(|_| Unusable::Damaged)?)
        }
        None if listing.is_empty() => Payload::Export(bytes),
        None => return Err(Unusable::Damaged),
    };
    let calibration = s.calibration;
    let stored = plan.cut.map(|c| {
        Arc::new(StoredPlan {
            toolpaths: c.toolpaths.into_iter().map(toolpath).collect(),
            home: Point::new(c.home[0], c.home[1]),
            calibration,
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
            ToolFile::Blade { setting } => ToolLine::Blade { setting },
            ToolFile::Pen => ToolLine::Pen,
        },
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
                paths: Arc::new(s.paths.into_owned()),
                place: Affine::new(s.place),
            })
            .collect(),
    })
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
    fn micrometres_never_wrap() {
        assert_eq!(micrometres(1.2346), Some(1235));
        assert_eq!(micrometres(-0.0004), Some(0));
        assert_eq!(micrometres(2_147_483.647), Some(i32::MAX));
        for bad in [2_147_483.648, -2_147_483.649, f64::NAN, f64::INFINITY] {
            assert_eq!(micrometres(bad), None, "{bad}");
        }
    }
}
