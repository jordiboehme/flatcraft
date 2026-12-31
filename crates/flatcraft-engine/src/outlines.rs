//! Where each job cut, in a small file of its own:
//! `cut-outlines/<entry id>.fcoutline` in the config dir, a zip with one
//! `outline.json`. It outlives the data
//! of the job in Recent ([`crate::jobs::stored`]), so a sheet that goes back
//! on the mat still shows what is cut out of it.
//!
//! Only jobs that went to a plotter leave one: done, stopped or failed after
//! the send began, test cuts and calibration cuts too, and those that
//! FlatCraft did not see the end of ([`crate::begun`]). A job that is not
//! done is kept whole, with the steps that never ran. A job that was saved as
//! a file leaves one when the person rates it ([`keep_rated`]).
//!
//! The lines are where the tip was planned to go, in mat mm: mirrored when the
//! job was, with overcut, weeding lines and the warm-up cut, every pass. That
//! is not to the point what the plotter got: a path left out as too small for
//! it is in here, and with host compensation it gets the path of the axis,
//! which runs beside that of the tip. The lines are
//! thinned: no point of a line lies farther than [`THINNED_MM`] from what is
//! kept of it.
//!
//! Anybody can edit the files, so [`read`] bounds what it reads and says
//! [`Unusable`] to anything odd. The files stay on this computer: no report
//! holds anything of them, and a reply to an agent only the size of what was
//! cut (`earlier.get`), never a line.

use std::collections::HashSet;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use flatcraft_device::fsio;
use flatcraft_path::ToolpathKind;
use flatcraft_path::grid::segment_distance;
use kurbo::Point;
use serde::{Deserialize, Serialize};

use crate::cutlog::{self, CutEntry, JobEnd};
use crate::jobs::state::{FrozenJob, Payload, StepState};
use crate::jobs::stored::{
    self, Budget, PathKind, Unusable, WriteError, delete, from_json, is_old, micrometres,
    millimetres, pack, plain_id, temp_target, to_json, unfit,
};
use crate::machines::{self, MachineId, MachineKind};

/// The folder in the config dir.
pub const DIR: &str = "cut-outlines";
/// Goes up with every change an older FlatCraft cannot read. A new optional
/// field needs nothing.
pub const FORMAT_VERSION: u32 = 1;
/// How far a line may lie from what is kept of it, rounding included.
pub const THINNED_MM: f64 = 0.05;
/// What [`sweep`] leaves: so many files, and so many bytes in all of them.
pub const MAX_FILES: usize = 200;
pub const MAX_BYTES: u64 = 100 * MIB;

const KIND: &str = "flatcraft-cut-outline";
const EXTENSION: &str = "fcoutline";
/// The one entry of the zip.
const OUTLINE: &str = "outline.json";
const MIB: u64 = 1024 * 1024;
/// The limits of one file, on write and on read: packed and unpacked.
const MAX_FILE: u64 = 16 * MIB;
const MAX_JSON: u64 = 64 * MIB;
/// [`THINNED_MM`] without what the rounding to micrometres can add.
const TOLERANCE_MM: f64 = THINNED_MM - 0.001;
/// A line is thinned in pieces of so many points: the time grows with the
/// square of a piece at worst.
const PIECE: usize = 512;

/// What one job cut.
#[derive(Debug, Clone, PartialEq)]
pub struct Outline {
    pub machine_id: MachineId,
    pub mat_id: String,
    /// Of the first step, as in the cut log.
    pub material_id: String,
    /// On a roll the lines are where the job had them, not where they are on
    /// the roll now.
    pub media: OutlineMedia,
    /// Where the grid started for it, mm: the lines are from its 0,0. `None`
    /// on a roll and in a file of 0.6.0, where it was that of the preset.
    pub start_mm: Option<[f64; 2]>,
    pub end: JobEnd,
    /// Every step of the job, those that never ran too.
    pub steps: Vec<OutlineStep>,
    /// In the order they were sent.
    pub paths: Vec<OutlinePath>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutlineMedia {
    Mat,
    Roll,
}

/// A step of the job: steps can cut different sheets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutlineStep {
    pub material_id: String,
    /// The next step was cut on the same sheet.
    pub mat_stays_loaded: bool,
}

/// One line the blade or the pen went.
#[derive(Debug, Clone, PartialEq)]
pub struct OutlinePath {
    /// At least one.
    pub points_mm: Vec<Point>,
    pub closed: bool,
    /// The id of its object in the design of then.
    pub object: u64,
    pub kind: ToolpathKind,
    /// Its place in [`Outline::steps`].
    pub step: usize,
}

// ------------------------------------------------------------ the file's types

/// What says whether this FlatCraft can read the rest.
#[derive(Deserialize)]
struct Head {
    kind: String,
    format_version: u64,
}

#[derive(Serialize, Deserialize)]
struct OutlineFile {
    kind: String,
    format_version: u32,
    entry_id: String,
    machine_id: MachineId,
    mat_id: String,
    material_id: String,
    media: OutlineMedia,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    start_mm: Option<[f64; 2]>,
    end: JobEnd,
    steps: Vec<OutlineStep>,
    paths: Vec<LineFile>,
}

#[derive(Serialize, Deserialize)]
struct LineFile {
    /// Whole micrometres.
    points: Vec<[i32; 2]>,
    closed: bool,
    object: u64,
    kind: PathKind,
    step: usize,
}

// -------------------------------------------------------------------- writing

/// Where the outline of the log entry `entry_id` is kept; `None` for an id
/// that is no plain name.
pub fn path(config_dir: &Path, entry_id: &str) -> Option<PathBuf> {
    plain_id(entry_id).then(|| config_dir.join(DIR).join(format!("{entry_id}.{EXTENSION}")))
}

/// Whether a job like `job` cuts or draws on a sheet: it is for a plotter.
pub(crate) fn takes_room(job: &FrozenJob) -> bool {
    machines::kind(&job.profile) == MachineKind::Usb
        && (job.steps.iter()).all(|s| matches!(s.payload, Payload::Commands(_)))
}

/// Writes the outline of `job`, logged as `entry_id`, which ended as `end`,
/// crash-safely: the whole file or none. Refused for a job that is not for a
/// plotter, and when the folder is a link, since [`sweep`] follows none.
/// Slow: never on the UI thread or under the session lock.
pub fn write(
    config_dir: &Path,
    job: &FrozenJob,
    entry_id: &str,
    end: &JobEnd,
) -> Result<(), WriteError> {
    write_steps(config_dir, job, entry_id, end, &|_| true)
}

/// [`write`] for a job that is still being cut, logged as `entry`: only the
/// lines of the steps it began, since nobody knows whether more will follow.
pub(crate) fn write_begun(
    config_dir: &Path,
    job: &FrozenJob,
    entry: &CutEntry,
) -> Result<(), WriteError> {
    let end = entry.end.as_ref().ok_or_else(|| unfit("no end"))?;
    let begun = |i: usize| (entry.steps.get(i)).is_some_and(|s| s.state != StepState::Pending);
    write_steps(config_dir, job, &entry.id, end, &begun)
}

fn write_steps(
    config_dir: &Path,
    job: &FrozenJob,
    entry_id: &str,
    end: &JobEnd,
    with: &dyn Fn(usize) -> bool,
) -> Result<(), WriteError> {
    let path = path(config_dir, entry_id).ok_or_else(|| unfit("the id is no plain name"))?;
    if !takes_room(job) {
        return Err(unfit("the job is not for a plotter"));
    }
    let dir = config_dir.join(DIR);
    if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_symlink()) {
        return Err(unfit("the folder cut-outlines is a link to another place"));
    }
    let bytes = to_bytes(job, entry_id, end, with)?;
    std::fs::create_dir_all(&dir)?;
    fsio::write_atomic(&path, &bytes)?;
    Ok(())
}

pub(crate) fn on_a_roll(job: &FrozenJob) -> bool {
    (job.steps.iter()).any(|s| s.media().is_some_and(|m| m.is_roll()))
}

/// The file, with the lines of the steps that `with` picks.
fn to_bytes(
    job: &FrozenJob,
    entry_id: &str,
    end: &JobEnd,
    with: &dyn Fn(usize) -> bool,
) -> Result<Vec<u8>, WriteError> {
    let first = job.steps.first().ok_or_else(|| unfit("no steps"))?;
    let mut paths = Vec::new();
    for (step, s) in job.steps.iter().enumerate().filter(|(i, _)| with(*i)) {
        let (toolpaths, _) = s.toolpaths().ok_or_else(|| unfit("a step without lines"))?;
        for t in toolpaths.iter().filter(|t| !t.points.is_empty()) {
            let points = thinned(&t.points)
                .into_iter()
                .map(|p| Some([micrometres(p.x)?, micrometres(p.y)?]))
                .collect::<Option<_>>()
                .ok_or_else(|| unfit("a number does not fit"))?;
            paths.push(LineFile {
                points,
                closed: t.closed,
                object: t.source.object.0,
                kind: t.kind.into(),
                step,
            });
        }
    }
    let file = OutlineFile {
        kind: KIND.into(),
        format_version: FORMAT_VERSION,
        entry_id: entry_id.into(),
        machine_id: job.machine.clone(),
        mat_id: job.mat_id.clone(),
        material_id: first.step.material_id.clone(),
        media: match on_a_roll(job) {
            true => OutlineMedia::Roll,
            false => OutlineMedia::Mat,
        },
        start_mm: crate::earlier::start::of_job(job),
        end: end.clone(),
        steps: steps_of(job),
        paths,
    };
    let json = to_json(&file, MAX_JSON)?;
    let bytes = pack([(OUTLINE, &json[..])].into_iter()).map_err(io::Error::from)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(WriteError::TooBig);
    }
    Ok(bytes)
}

/// The steps of `job` as its outline has them.
fn steps_of(job: &FrozenJob) -> Vec<OutlineStep> {
    let steps = job.steps.iter().map(|s| OutlineStep {
        material_id: s.step.material_id.clone(),
        mat_stays_loaded: s.step.mat_stays_loaded,
    });
    steps.collect()
}

/// [`thinned_to`] the [`TOLERANCE_MM`] of the files.
fn thinned(points: &[Point]) -> Vec<Point> {
    thinned_to(points, TOLERANCE_MM)
}

/// The points of the line `points` that are needed for it to stay within
/// `most_mm`, the first and the last always (Douglas-Peucker).
pub(crate) fn thinned_to(points: &[Point], most_mm: f64) -> Vec<Point> {
    let mut keep = vec![false; points.len()];
    let mut todo: Vec<(usize, usize)> = (0..points.len().saturating_sub(1))
        .step_by(PIECE)
        .map(|a| (a, (a + PIECE).min(points.len() - 1)))
        .collect();
    if let Some(first) = keep.first_mut() {
        *first = true;
    }
    while let Some((a, b)) = todo.pop() {
        keep[b] = true;
        let far = (a + 1..b)
            .map(|i| (i, segment_distance(points[i], points[a], points[b])))
            // Also a distance that is no number: the write then refuses it.
            .filter(|(_, d)| d.is_nan() || *d > most_mm)
            .max_by(|(_, d), (_, e)| d.total_cmp(e));
        if let Some((i, _)) = far {
            todo.extend([(a, i), (i, b)]);
        }
    }
    let kept = points.iter().zip(keep).filter(|(_, keep)| *keep);
    kept.map(|(p, _)| *p).collect()
}

/// Keeps the outline of a job that is over on a plotter and logged as
/// `entry_id`. The job does not show as ended yet, so nothing in here gets in
/// the way of that: whatever fails is only a warning in the output.
pub(crate) fn keep(config_dir: &Path, job: &FrozenJob, entry_id: &str, end: &JobEnd) {
    guarded(|| {
        if let Err(e) = write(config_dir, job, entry_id, end) {
            say_on_stderr!("warning: the outline of the job could not be kept: {e}");
        }
    });
}

/// Lets the oldest outlines go after the job `entry_id`. Its own stays: it is
/// the newest one, whatever the clock says. So do those that are ticked as
/// earlier cuts, in another window too: they are read from the file right
/// before, and while it cannot be read none goes. Those of the jobs that are
/// cut now stay as well.
pub(crate) fn clean_up(config_dir: &Path, entry_id: &str) {
    guarded(|| {
        let Some(mut stay) = crate::earlier::ticked(config_dir) else {
            return;
        };
        stay.push(entry_id.to_string());
        stay.extend(crate::begun::noted(config_dir));
        sweep(config_dir, &stay);
    });
}

/// Does `work`; a crash in there ends here.
pub(crate) fn guarded(work: impl FnOnce()) {
    if catch_unwind(AssertUnwindSafe(work)).is_err() {
        say_on_stderr!("warning: internal: keeping the outlines of the jobs crashed");
    }
}

/// Keeps the outline of a job that was saved as a file and that the person
/// just rated, so they did cut it, on a thread of its own. Without one when
/// Recent does not have the lines of the job any more.
pub(crate) fn keep_rated(config_dir: &Path, entry_id: &str) {
    let (dir, id) = (config_dir.to_path_buf(), entry_id.to_string());
    let spawned = std::thread::Builder::new()
        .name("cut outline".into())
        .spawn(move || {
            if path(&dir, &id).is_none_or(|p| p.exists()) {
                return;
            }
            if let Ok(was) = stored::read(&dir, &id) {
                keep(&dir, &was.frozen, &id, &JobEnd::Done);
                clean_up(&dir, &id);
            }
        });
    if let Err(e) = spawned {
        say_on_stderr!("warning: the outline of the job could not be kept: {e}");
    }
}

// -------------------------------------------------------------------- reading

/// The outline of the log entry `entry_id`. Slow: never on the UI thread or
/// under the session lock.
pub fn read(config_dir: &Path, entry_id: &str) -> Result<Outline, Unusable> {
    let path = path(config_dir, entry_id).ok_or(Unusable::Missing)?;
    let (file, len) = stored::open_file(&path, MAX_FILE)?;
    let mut zip = stored::open_zip(io::BufReader::new(file), len)?;
    let json = stored::entry(&mut zip, &mut Budget::of(MAX_JSON), OUTLINE, MAX_JSON)?;
    let head: Head = from_json(&json)?;
    if head.kind != KIND {
        return Err(Unusable::Damaged);
    }
    if head.format_version > u64::from(FORMAT_VERSION) {
        return Err(Unusable::Newer);
    }
    let f: OutlineFile = from_json(&json)?;
    let good = f.format_version == FORMAT_VERSION
        && f.entry_id == entry_id
        && (f.paths.iter()).all(|p| !p.points.is_empty() && p.step < f.steps.len());
    if !good {
        return Err(Unusable::Damaged);
    }
    let line = |p: LineFile| OutlinePath {
        points_mm: p.points.into_iter().map(millimetres).collect(),
        closed: p.closed,
        object: p.object,
        kind: p.kind.into(),
        step: p.step,
    };
    Ok(Outline {
        machine_id: f.machine_id,
        mat_id: f.mat_id,
        material_id: f.material_id,
        media: f.media,
        start_mm: f.start_mm,
        end: f.end,
        steps: f.steps,
        paths: f.paths.into_iter().map(line).collect(),
    })
}

// ------------------------------------------------------------------- cleaning

/// Lets the oldest outlines go until [`MAX_FILES`] files of [`MAX_BYTES`]
/// together are left. Those of the entries `stay` never go for their age, and
/// count. Those of jobs the person removed from the journal always go. Best
/// effort, and it reads the whole log: never on the UI thread or under the
/// session lock. Nothing but plain files named like ours is touched, and no
/// link is followed.
pub fn sweep(config_dir: &Path, stay: &[String]) {
    let dir = config_dir.join(DIR);
    if !std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
        return;
    }
    let files = match std::fs::read_dir(&dir) {
        Ok(files) => files,
        Err(e) => {
            say_on_stderr!("warning: cannot list {}: {e}", dir.display());
            return;
        }
    };
    let removed = cutlog::read(config_dir).removed;
    let stay: HashSet<&str> = stay.iter().map(String::as_str).collect();
    let now = SystemTime::now();
    // Whether it stays, when it was written, its name, its size.
    let mut kept: Vec<(bool, SystemTime, String, u64)> = Vec::new();
    for file in files.filter_map(Result::ok) {
        let name = file.file_name();
        // The type is not that of a file for a link.
        let (Some(name), Ok(meta)) = (name.to_str(), file.metadata()) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        if let Some(id) = entry_of(name) {
            if removed.contains(id) {
                delete(&file.path());
            } else {
                let written = meta.modified().unwrap_or(UNIX_EPOCH);
                kept.push((stay.contains(id), written, name.to_string(), meta.len()));
            }
        } else if temp_target(name).and_then(entry_of).is_some() && is_old(&file, now) {
            delete(&file.path());
        }
    }
    // Those that stay first, then the newest.
    kept.sort_by(|a, b| b.cmp(a));
    let mut bytes = 0;
    let over = kept.iter().enumerate().position(|(i, (stays, _, _, len))| {
        bytes += len;
        !stays && (i >= MAX_FILES || bytes > MAX_BYTES)
    });
    for (_, _, name, _) in over.map_or(&[][..], |i| &kept[i..]) {
        delete(&dir.join(name));
    }
}

/// The entry id in the file name `name`; `None` for a name that is not ours.
fn entry_of(name: &str) -> Option<&str> {
    let (id, extension) = name.rsplit_once('.')?;
    (extension == EXTENSION && plain_id(id)).then_some(id)
}

/// Deletes the outlines of the jobs `ids`; one without any is no error. What
/// cannot be deleted now goes in a later [`sweep`].
pub fn remove(config_dir: &Path, ids: &[String]) {
    for path in ids.iter().filter_map(|id| path(config_dir, id)) {
        if std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
            delete(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The runner goes on to show the job as ended.
    #[test]
    fn a_crash_ends_in_the_guard() {
        guarded(|| panic!("on purpose"));
    }

    /// Who is ticked is not known while the machines cannot be read, so
    /// nothing goes then.
    #[test]
    fn a_broken_machines_file_lets_no_outline_go() {
        let dir = tempfile::tempdir().unwrap();
        let outlines = dir.path().join(DIR);
        std::fs::create_dir(&outlines).unwrap();
        for i in 0..=MAX_FILES {
            let file = path(dir.path(), &format!("job-{i}")).unwrap();
            std::fs::write(file, b"x").unwrap();
        }
        let left = || std::fs::read_dir(&outlines).unwrap().count();
        let machines = dir.path().join(machines::FILE_NAME);
        std::fs::write(&machines, "machine = 3").unwrap();
        clean_up(dir.path(), "job-0");
        assert_eq!(left(), MAX_FILES + 1);
        // No file at all: nothing was ever ticked.
        std::fs::remove_file(&machines).unwrap();
        clean_up(dir.path(), "job-0");
        assert_eq!(left(), MAX_FILES);
    }

    #[test]
    fn thinning_keeps_the_smallest_lines() {
        let at = |x: f64, y: f64| Point::new(x, y);
        // A dot, and a dot with two ends.
        let dot = [at(3.0, 4.0)];
        assert_eq!(thinned(&dot), dot);
        let pressed = [at(3.0, 4.0); 2];
        assert_eq!(thinned(&pressed), pressed);
        // A ring that is smaller than what is thinned stays where it is.
        let ring = [
            at(3.0, 4.0),
            at(3.03, 4.0),
            at(3.03, 4.03),
            at(3.0, 4.03),
            at(3.0, 4.0),
        ];
        assert_eq!(thinned(&ring), pressed);
        assert!(thinned(&[]).is_empty());
    }
}
