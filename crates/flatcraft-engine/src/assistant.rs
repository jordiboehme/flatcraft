//! The assistant that lines up a mat, without its window: it cuts a cross,
//! the person measures from the printed zero of the mat to its middle, and
//! the zero of the plotter follows from the two distances.
//!
//! A cross is a job like any other ([`crate::jobs`]) with a start check, but
//! a cut of no design. It is cut with the values of a [`Candidate`], which
//! only a private session knows. Nothing is saved before the person said that
//! a cross fits ([`save`]).

use std::sync::{Mutex, PoisonError};

use flatcraft_core::document::{
    CutMode, Document, JobSettings, Mirror, Source, Step, StepId, Tool,
};
use flatcraft_core::geometry::CutPath;
use flatcraft_device::lining_up::Check;
use flatcraft_device::{
    MatField, Media, OwnValue, PlotterProfile, PlotterZero, ProfileStore, ValueFrom,
};
use kurbo::{BezPath, Line, Point, Rect, Shape};

use crate::commands::profiles::{material_label, put_label};
use crate::commands::steps::{put_tool, start_pen};
use crate::commands::{area_of, profile_error};
use crate::cutlog::Calibration;
use crate::jobs::{FrozenJob, JobId, send};
use crate::machine_tools::NO_ZERO;
use crate::machines::{self, Machine, MachineId, MachineKind};
use crate::materials::{invented_values, refuse_no_data};
use crate::session::{CommandError, Origin, Session};
use crate::{earlier, unlocked};

/// Where the first cross is planned, sideways and down from the zero of the
/// mat: the next one is for paper that does not reach the one before.
pub const PLANNED_MM: [f64; 3] = [50.0, 80.0, 110.0];
/// How far to the right of the first cross the one to check is planned.
pub const BESIDE_MM: f64 = 20.0;
/// The person is asked whether they measured right when the printed zero and
/// the zero of the plotter are further apart than this.
pub const ASK_ABOVE_MM: f64 = 20.0;
/// How far each line of a cross reaches from its middle.
pub const ARM_MM: f64 = 5.0;

/// The name of the job, also in the cut log.
pub const JOB_NAME: &str = "Cross to line up a mat";

/// The material of a machine that cut nothing yet.
const FIRST_MATERIAL: &str = "copy-paper";
const ROLL: &str = "A roll has no printed zero, and a job starts where the plotter does. There is nothing to line up.";
const NO_MAT: &str = "This plotter does not have that mat. Pick another one.";
const NOT_MEASURED: &str =
    "Nothing is measured yet, so there is nothing to save. Cut a cross and measure it first.";
const NO_NUMBER: &str =
    "That is not a distance I can use. Type in mm how far it is, 0 or more, like 49.4.";
const OUT_OF_REACH: &str = "The plotter cannot reach the place of the cross on this mat. Check the values, or pick another place for the cross.";

/// Values that are tried out: they count for the crosses of the assistant and
/// for nothing else until they are saved.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    /// The mat, as in the plotter's list of mats.
    pub mat_id: String,
    /// The printed zero, from the left and the top edge of the mat.
    pub mat_mm: [f64; 2],
    /// Where the plotter starts, from the same corner. `None` while it is not
    /// measured: the machine keeps what it has.
    pub plotter_mm: Option<[f64; 2]>,
}

/// A cross that was cut.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cross {
    /// Its middle, from the printed zero.
    pub planned: Point,
    /// Where the job had that zero, from the start of the plotter: what is
    /// moved already.
    pub moved: [f64; 2],
}

/// Queues a cross with its middle at `planned` on `machine`, cut with the
/// values `candidate` and with the tool that is in the machine. The job waits
/// at its start check like any other. The person never sees the document it is
/// made of.
///
/// What cannot be cut is refused here and nothing is queued. Call it without
/// the session lock.
pub fn queue_cross(
    session: &Mutex<Session>,
    machine: &MachineId,
    candidate: &Candidate,
    planned: Point,
    material_id: &str,
) -> Result<JobId, CommandError> {
    let own = {
        let mut s = session.lock().unwrap_or_else(PoisonError::into_inner);
        unlocked::begin(&mut s, Origin::User);
        private(&s, machine, candidate, planned, material_id)?
    };
    let doc_id = own.doc().id();
    let name = Some(JOB_NAME.to_string());
    let click = send::click(&own, doc_id, Some(&machine.0), name, None, Origin::User)?;
    Ok(click.of_assistant(planned).queue_preparing())
}

/// What the cross `job` was cut with, as it was sent; `None` for any other
/// job.
pub fn cross_of(job: &FrozenJob) -> Option<Cross> {
    let Some(Calibration::Cross { planned_mm: [x, y] }) = job.steps.first()?.calibration() else {
        return None;
    };
    Some(Cross {
        planned: Point::new(*x, *y),
        moved: earlier::start::of_job(job)?,
    })
}

/// Where the plotter starts, from the corner of a mat with its printed zero at
/// `mat_mm`, when the middle of `cross` lies `measured_mm` from that zero. It
/// may be left of the mat or above it. Refuses what cannot be measured; whether
/// the result is far off ([`ASK_ABOVE_MM`]) is for the caller to ask.
pub fn plotter_from(
    mat_mm: [f64; 2],
    measured_mm: [f64; 2],
    cross: &Cross,
) -> Result<[f64; 2], String> {
    let good = |mm: &f64| mm.is_finite() && *mm >= 0.0;
    if !mat_mm.iter().chain(&measured_mm).all(good) {
        return Err(NO_NUMBER.into());
    }
    let planned = [cross.planned.x, cross.planned.y];
    Ok([0, 1].map(|i| {
        let mm = mat_mm[i] + measured_mm[i] - planned[i] - cross.moved[i];
        // Without the noise of the sum: the number is shown and saved.
        (mm * 1000.0).round() / 1000.0
    }))
}

/// The material the force of a cross is taken from when nobody picks one: the
/// one cut last on `machine`, else copy paper.
pub fn material_for(s: &Session, machine: &MachineId) -> String {
    let last = || {
        let m = s.machines.get(machine)?;
        let preset = s.profiles.plotter(&m.profile_id).ok()?;
        let id = m.remembered.material_id.as_deref()?;
        let step = step(s, m, &preset, id).ok()?;
        let material = s.resolve_material(&step, &preset, Some(machine)).ok()?;
        (!invented_values(&step, &material)).then(|| id.to_string())
    };
    last().unwrap_or_else(|| FIRST_MATERIAL.to_string())
}

/// Saves the values `candidate` for the mat and for `machine`; what is as it
/// was is not written as a value of the person. `checked`: a cross cut with
/// just these values fits. Both are saved or none. Gives how many jobs of the
/// machine wait that keep the place they were made for
/// ([`Session::set_plotter_zero`]).
pub fn save(
    s: &mut Session,
    machine: &MachineId,
    candidate: &Candidate,
    checked: bool,
) -> Result<usize, String> {
    let tried = Tried::of(s, machine, candidate, checked).map_err(|e| e.to_string())?;
    if candidate.plotter_mm.is_none() {
        return Err(NOT_MEASURED.into());
    }
    let mat = &tried.mat;
    let before = s.profiles.own_mat_value(mat, MatField::Zero).cloned();
    let typed = tried.mat_value.is_some();
    if typed {
        (s.profiles
            .set_mat_value(mat, MatField::Zero, tried.mat_value))
        .map_err(|e| profile_error(e).to_string())?;
    }
    s.set_plotter_zero(machine, tried.zero).map_err(|why| {
        let back = match typed {
            true => s.profiles.set_mat_value(mat, MatField::Zero, before),
            false => Ok(()),
        };
        match back {
            Ok(()) => why,
            Err(e) => format!(
                "{why} The value of the mat is saved and could not be taken back: {}",
                profile_error(e)
            ),
        }
    })
}

/// What a [`Candidate`] means for a machine: a cross is cut with it, and
/// [`save`] writes it, so both are the same.
struct Tried {
    mat: Media,
    /// The person's value of the mat; `None` when the mat has it already.
    mat_value: Option<OwnValue>,
    zero: PlotterZero,
    /// The presets with the value of the mat.
    profiles: ProfileStore,
}

impl Tried {
    fn of(
        s: &Session,
        machine: &MachineId,
        candidate: &Candidate,
        checked: bool,
    ) -> Result<Self, CommandError> {
        let refused = |why: &str| CommandError::Refused(why.into());
        let m = (s.machines.get(machine)).ok_or_else(|| send::unknown_machine(&machine.0))?;
        let preset = (s.profiles.plotter(&m.profile_id)).map_err(profile_error)?;
        if machines::kind(&preset) != MachineKind::Usb {
            return Err(refused(NO_ZERO));
        }
        let mat = mat_of(&preset, &candidate.mat_id).ok_or_else(|| refused(NO_MAT))?;
        if mat.is_roll() {
            return Err(refused(ROLL));
        }
        let on = jiff::ZonedDateTime::now().date().to_string();
        let value = |at, from| OwnValue {
            at: Some(at),
            from,
            on: on.clone(),
        };

        let zero_of_mat = s.profiles.mat_value_on(&preset.id, mat, MatField::Zero);
        let mat_value = (zero_of_mat.is_none_or(|v| v.at != candidate.mat_mm))
            .then(|| value(candidate.mat_mm, ValueFrom::Typed));
        let profiles = match &mat_value {
            Some(v) => (s.profiles)
                .with_mat_value(mat, MatField::Zero, Some(v.clone()))
                .map_err(|e| refused(&profile_error(e).to_string()))?,
            None => s.profiles.clone(),
        };

        let mut zero = m.zero.clone();
        if let Some(at) = candidate.plotter_mm {
            // A start set by hand hides the shipped value, so this asks what
            // counts and not what there is.
            let counts = machines::lined_up_on(&profiles, &preset.id, Some(m));
            let counts = counts.map_err(profile_error)?;
            let lies = mat_of(&counts, &mat.id).and_then(|m| m.lies);
            if lies.and_then(|l| l.plotter_mm) != Some(at) {
                zero.own = Some(value(at, ValueFrom::Measured));
            }
            if checked {
                zero.check = Some(Check {
                    plotter_mm: at,
                    mat_id: mat.id.clone(),
                    mat_mm: candidate.mat_mm,
                    on: on.clone(),
                });
            }
        }
        zero.validate(&preset).map_err(CommandError::Refused)?;
        Ok(Self {
            mat: mat.clone(),
            mat_value,
            zero,
            profiles,
        })
    }
}

fn mat_of<'a>(plotter: &'a PlotterProfile, id: &str) -> Option<&'a Media> {
    plotter.media.iter().find(|m| m.id == id)
}

/// A session with only the cross in it, where `machine` and its presets have
/// the values `candidate`. `s` stays as it is.
fn private(
    s: &Session,
    machine: &MachineId,
    candidate: &Candidate,
    planned: Point,
    material_id: &str,
) -> Result<Session, CommandError> {
    let tried = Tried::of(s, machine, candidate, false)?;
    let m = (s.machines.get(machine)).ok_or_else(|| send::unknown_machine(&machine.0))?;
    let preset = (s.profiles.plotter(&m.profile_id)).map_err(profile_error)?;
    let step = step(s, m, &preset, material_id)?;

    let mut job = JobSettings::single(&preset.id, material_id, &tried.mat.id);
    *job.primary_mut() = step.clone();
    // The person measures it on the front, also on a material cut from the
    // back.
    job.mirror = Some(Mirror::Off);
    let mut own = s.for_sheet(document(job, planned), machine);
    own.profiles = tried.profiles;
    if let Some(m) = own.machines.list.iter_mut().find(|m| m.id == *machine) {
        m.zero = tried.zero;
        // It is measured and thrown away: no earlier cut is in its way.
        m.remembered.earlier = Default::default();
    }

    let plotter = own.plotter_on(&preset.id, own.machines.get(machine))?;
    let mat =
        mat_of(&plotter, &tried.mat.id).ok_or_else(|| CommandError::Refused(NO_MAT.into()))?;
    let area = area_of(&plotter, mat, None)?;
    let cross = Rect::from_center_size(planned, (2.0 * ARM_MM, 2.0 * ARM_MM));
    let inside =
        cross.x0 >= area.x0 && cross.y0 >= area.y0 && cross.x1 <= area.x1 && cross.y1 <= area.y1;
    if !inside {
        return Err(CommandError::Refused(OUT_OF_REACH.into()));
    }
    refuse_no_data(
        &step,
        &own.resolve_material(&step, &plotter, Some(machine))?,
    )?;
    Ok(own)
}

/// One pass with the tool that is in `m`, so nothing has to be put in.
fn step(
    s: &Session,
    m: &Machine,
    preset: &PlotterProfile,
    material_id: &str,
) -> Result<Step, CommandError> {
    let mut step = Step::new(StepId(1), "Cross", material_id);
    put_label(&mut step, &material_label(s, material_id)?);
    let held = m.holds();
    step.tool = match &held {
        Some(held) => held.tool,
        // Without a list of tools: what the last job had in it.
        None => m.remembered.tool.unwrap_or(Tool::Blade),
    };
    if step.tool == Tool::Pen {
        start_pen(&mut step);
    }
    if let Some(held) = held {
        match held.id.as_deref().and_then(|id| m.tool(id)) {
            Some(tool) => put_tool(&mut step, tool, preset),
            // A tool that is not in the list any more.
            None => {
                step.tool_id = held.id;
                step.tool_name = held.name.unwrap_or_default();
            }
        }
    }
    if step.tool == Tool::Blade {
        step.passes = Some(1);
    }
    Ok(step)
}

/// Two lines that cross at `planned`.
fn document(job: JobSettings, planned: Point) -> Document {
    let mut document = Document::new(job);
    let line = |a: (f64, f64)| Line::new((-a.0, -a.1), a).to_path(0.0);
    let paths: [BezPath; 2] = [line((ARM_MM, 0.0)), line((0.0, ARM_MM))];
    let paths = paths.map(|path| CutPath {
        path,
        color: None,
        label: None,
        paint: Default::default(),
    });
    let source = Source::Svg {
        name: JOB_NAME.into(),
        bytes: Vec::new().into(),
    };
    let id = document.add(JOB_NAME.into(), source, paths.into());
    if let Some(o) = document.get_mut(id) {
        o.transform.center_mm = planned;
        o.cut.mode = CutMode::AllLines;
    }
    document
}
