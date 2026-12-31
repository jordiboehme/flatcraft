//! The cut log entry of a job, for the runner and for a job that is saved as
//! a file ([`crate::save_file`]).

use std::borrow::Cow;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use flatcraft_core::document::Tool;
use flatcraft_device::Protocol;

use super::again;
use super::state::{FrozenJob, FrozenStep, Payload, StepState};
use super::stored::{self, Logged};
use crate::cutlog::{self, BladeAngle, CutEntry, CutLanguage, JobEnd, JobSize, LoggedStep, Target};
use crate::machines::{self, Machine, MachineKind};

/// How a job ended: what its entry says that the frozen job does not know.
pub(crate) struct Ended {
    pub id: String,
    pub document: String,
    pub path: Option<PathBuf>,
    pub unsaved_changes: bool,
    pub machine_name: String,
    /// The state of each step.
    pub steps: Vec<StepState>,
    pub target: Target,
    pub end: JobEnd,
    /// [`CutEntry::reached`].
    pub reached: Option<bool>,
}

/// The entry of `job` for the log in `dir`, with its picture stored there.
/// `machine` is its machine as saved now, `None` for one that is gone.
pub(crate) fn of(dir: &Path, job: &FrozenJob, ended: Ended, machine: Option<&Machine>) -> CutEntry {
    let first = &job.steps[0];
    // Nobody turned a cap that the person says is not there: its number
    // stays in the job, and the log has none.
    let caps: Vec<Option<u8>> = {
        let lost = |s| machine.is_some_and(|m| again::lost_its_cap(s, m, &job.profile));
        let known = with_its_blades(job, machine);
        let caps = known.steps.iter();
        caps.map(|s| s.blade_depth.filter(|_| !lost(s))).collect()
    };
    let mut size = JobSize {
        bytes: 0,
        toolpaths: 0,
        cut_mm: 0.0,
        travel_mm: 0.0,
    };
    for s in &job.steps {
        size.bytes += match &s.payload {
            Payload::Commands(c) => c.bytes.len(),
            Payload::Export(b) => b.len(),
            Payload::Simulate(_) => 0,
        };
        size.toolpaths += s.summary.toolpaths;
        size.cut_mm += s.summary.cut_mm;
        size.travel_mm += s.summary.travel_mm;
    }
    // The plotter language of the job's frozen, checked profile (ruling
    // X3): an HPGL job to a file or over USB, with the `VS` it sent.
    // An export or test machine job has none of its own. A job run
    // again sent what the preset of then said.
    let (language, hpgl_speed) = match (machines::kind(&job.profile), job.made_for().protocol) {
        (MachineKind::File | MachineKind::Usb, Protocol::Hpgl { speed, .. }) => {
            (CutLanguage::Hpgl, speed)
        }
        _ => (CutLanguage::Gpgl, None),
    };
    let mut entry = CutEntry {
        id: ended.id,
        date: cutlog::now(),
        document: ended.document,
        path: ended.path,
        plotter_id: job.profile.id.clone(),
        plotter: job.profile.name.clone(),
        material_id: first.step.material_id.clone(),
        material: first.material.clone(),
        mat_id: job.mat_id.clone(),
        mat: job.mat.clone(),
        speed: first.speed,
        force: first.force,
        passes: first.passes,
        strategy: first.step.strategy,
        keep_mode: job.keep_mode.clone(),
        size,
        target: ended.target,
        // A calibration series tested blade offsets: never a cut of
        // the material.
        calibration: first.calibration().cloned(),
        machine_id: Some(job.machine.clone()),
        machine: Some(ended.machine_name),
        end: Some(ended.end),
        steps: job
            .steps
            .iter()
            .zip(&ended.steps)
            .zip(&caps)
            .map(|((s, state), cap)| LoggedStep {
                name: s.step.name.clone(),
                tool: s.tool.tool(),
                material_id: s.step.material_id.clone(),
                material: s.material.clone(),
                speed: s.speed,
                force: s.force,
                passes: s.passes,
                state: *state,
                blade: s.blade.clone(),
                blade_depth: *cap,
                cut_intent: s.cut_intent,
                ladder: s.ladder_of,
                step_id: Some(s.step.id.0),
                material_type: s.step.material_type.clone(),
                bounds: s.bounds,
                material_colour: s.step.material_colour,
                cut_mm: Some(s.summary.cut_mm),
                blade_cut_m: s.blade_cut_m,
                blade_name: (s.tool.tool() == Tool::Blade)
                    .then(|| s.tool.name().map(str::to_string))
                    .flatten(),
            })
            .collect(),
        thumbnail: None,
        blade: first.blade.clone(),
        blade_depth: caps[0],
        cut_intent: first.cut_intent,
        blade_cut_m: job.blade_cut_m,
        unsaved_changes: ended.unsaved_changes,
        language,
        hpgl_speed,
        again_of: job.again.as_ref().map(|a| a.of.clone()),
        test_cut: !job.tests_alone.is_empty(),
        designs: job.designs.clone(),
        reached: ended.reached,
        rating: None,
        recipe: None,
        notes: Vec::new(),
    };
    if !job.thumbnail.is_empty() {
        match cutlog::write_thumbnail(dir, &entry.id, &job.thumbnail) {
            Ok(name) => entry.thumbnail = Some(name),
            Err(e) => say_on_stderr!("warning: cannot store the job's picture: {e}"),
        }
    }
    entry
}

/// `job` with the blades of its machine that it was made for, when it was
/// frozen before the machine had a list of tools.
pub(super) fn with_its_blades<'a>(
    job: &'a FrozenJob,
    machine: Option<&Machine>,
) -> Cow<'a, FrozenJob> {
    let lacks = |s: &FrozenStep| s.tool_id.is_none() && s.tool.tool() == Tool::Blade;
    if !job.steps.iter().any(lacks) {
        return Cow::Borrowed(job);
    }
    let Some(m) = machine else {
        return Cow::Borrowed(job);
    };
    if !job.steps.iter().any(|s| again::lacks_its_blade(s, m)) {
        return Cow::Borrowed(job);
    }
    let mut job = job.clone();
    for step in &mut job.steps {
        *step = again::with_its_blade(step.clone(), m);
    }
    Cow::Owned(job)
}

/// The angles of the blades that `entry` cut with, those the log does not
/// have yet: once such a blade is gone, its cuts still count for one with
/// the same angle.
pub(crate) fn new_angles(
    dir: &Path,
    job: &FrozenJob,
    entry: &CutEntry,
    machine: Option<&Machine>,
) -> Vec<BladeAngle> {
    let Some(m) = machine else {
        return Vec::new();
    };
    let mut angles: Vec<BladeAngle> = Vec::new();
    for (s, logged) in job.steps.iter().zip(&entry.steps) {
        if logged.state == StepState::Pending {
            continue;
        }
        let tool = s.tool_id.as_deref().and_then(|id| m.tool(id));
        let angle = tool.filter(|t| t.is_blade()).and_then(|t| t.angle_deg);
        let (Some(angle_deg), Some(blade)) = (angle, &logged.blade) else {
            continue;
        };
        let a = BladeAngle {
            machine_id: m.id.0.clone(),
            blade: blade.clone(),
            angle_deg,
        };
        if !angles.contains(&a) {
            angles.push(a);
        }
    }
    if !angles.is_empty() {
        let log = cutlog::read(dir);
        angles.retain(|a| log.blade_angle(&a.machine_id, &a.blade) != Some(a.angle_deg));
    }
    angles
}

/// What could not be kept of a job that ran.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Unkept {
    /// Why it cannot run again.
    pub data: Option<String>,
    /// Why its design is not under Recent. It runs again all the same.
    pub design: Option<String>,
}

/// Keeps what `job`, logged as `entry`, needs to run again, and its design.
/// Returns what it could not. A crash in there is a reason like any other:
/// the job ran, and how it ended stays.
pub(crate) fn store(dir: &Path, job: &FrozenJob, entry: &CutEntry) -> Unkept {
    let logged = Logged {
        entry_id: &entry.id,
        machine_name: entry.machine.as_deref().unwrap_or_default(),
        document: &entry.document,
        path: entry.path.as_deref(),
        unsaved_changes: entry.unsaved_changes,
    };
    const BUG: &str = "internal: this is a bug, please report it";
    let written = catch_unwind(AssertUnwindSafe(|| stored::write(dir, job, &logged)));
    let data = match written {
        Ok(Ok(())) => None,
        Ok(Err(e)) => Some(not_stored(e)),
        Err(_) => Some(not_stored(BUG)),
    };
    // The design comes last and on its own: without it the job still runs
    // again.
    let design = match data {
        Some(_) => None,
        None => match catch_unwind(AssertUnwindSafe(|| stored::write_design(dir, job, entry))) {
            Ok(Ok(())) => None,
            Ok(Err(e)) => Some(no_design_kept(e)),
            Err(_) => Some(no_design_kept(BUG.into())),
        },
    };
    for why in data.iter().chain(&design) {
        say_on_stderr!("warning: {why}");
    }
    Unkept { data, design }
}

fn no_design_kept(why: String) -> String {
    format!("The design of this job could not be kept for the cut list: {why}")
}

fn not_stored(why: impl std::fmt::Display) -> String {
    format!("The data to run this job again could not be saved: {why}")
}

/// Appends `entry` to the log, then calls `store` for its data when the
/// job is one that is `kept`. An entry that cannot be appended gets no
/// data: nothing would name it. Returns how the append ended and what was
/// not kept.
pub(crate) fn log_then_store(
    dir: &Path,
    angles: Vec<BladeAngle>,
    entry: &CutEntry,
    kept: bool,
    store: impl FnOnce() -> Unkept,
) -> (std::io::Result<()>, Unkept) {
    let appended = match entry.is_saved_file() {
        true => cutlog::append_saved_file(dir, angles, entry),
        false => cutlog::append_cut(dir, angles, entry),
    };
    let why = match &appended {
        _ if !kept => Unkept::default(),
        Ok(()) => store(),
        Err(_) => Unkept {
            data: Some(not_stored("the job is not in the cut log")),
            design: None,
        },
    };
    (appended, why)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry() -> CutEntry {
        serde_json::from_value(serde_json::json!({
            "id": "e", "date": "2026-12-20T11:00:00Z", "document": "Fox",
            "plotter_id": "p", "plotter": "P", "material_id": "v", "material": "V",
            "mat_id": "m", "mat": "M", "speed": 5, "force": 10, "passes": 1,
            "strategy": "quality",
            "size": { "bytes": 1, "toolpaths": 1, "cut_mm": 1.0, "travel_mm": 1.0 },
            "target": { "kind": "usb" },
        }))
        .unwrap()
    }

    #[test]
    fn the_entry_is_in_the_log_when_the_data_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let mut called = false;
        let (appended, why) = log_then_store(dir.path(), Vec::new(), &entry(), true, || {
            called = true;
            assert_eq!(cutlog::read(dir.path()).entries, [entry()]);
            Unkept {
                data: Some("no room".into()),
                design: None,
            }
        });
        assert!(called);
        appended.unwrap();
        assert_eq!(why.data.as_deref(), Some("no room"));
        assert_eq!(cutlog::read(dir.path()).entries, [entry()], "still whole");
    }

    #[test]
    fn an_entry_that_is_not_in_the_log_gets_no_data() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(cutlog::path(dir.path())).unwrap();
        for kept in [true, false] {
            let (appended, why) = log_then_store(dir.path(), Vec::new(), &entry(), kept, || {
                panic!("the data was written");
            });
            assert!(appended.is_err());
            assert_eq!(why.data.is_some(), kept, "a job never kept is no failure");
        }
    }
}
