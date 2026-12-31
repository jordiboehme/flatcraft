//! A job run again: its bytes were made for the plotter preset of then
//! ([`Then`]). [`compare`] says what differs from the preset of today, so
//! nothing is sent on a changed machine until the person decided.
//!
//! [`rebuild`] makes that job from the file it was kept in
//! ([`super::stored`]). Anybody can edit the file with right hashes, so
//! its bytes are the truth: what the card and the preview say must fit
//! what the bytes do ([`CheckedJob::facts`]), else nothing is queued.
//! Box, drawn length, speed, force, compensation and medium are compared,
//! no points. So one thing stays unproven: another line of the same length
//! inside the same box passes. The alignment cut is the exception: it lies
//! outside that box, so its points are compared ([`the_rest`]).

use std::collections::HashSet;
use std::path::Path;

use flatcraft_core::device_grid::DeviceGrid;
use flatcraft_core::document::Tool;
use flatcraft_core::limits::MAX_HOST_OFFSET_MM;
use flatcraft_device::gpgl::command::{force_range, speed_range};
use flatcraft_device::gpgl::emit::mat_code;
use flatcraft_device::gpgl::quantize::device_grid;
use flatcraft_device::gpgl::{CheckedJob, decode};
use flatcraft_device::hpgl::split_commands;
use flatcraft_device::{
    AxisMapping, Capabilities, GpglDialect, Grid, HPGL_SPEED_RANGE, JobFacts, JobLanguage,
    KnifeCompensation, Media, PlotterProfile, Protocol,
};
use flatcraft_materials::ValueSource;
use flatcraft_path::align::{ALIGN_CLEAR_MM, ALIGN_MM, ALIGN_REACH_MM, arc_cut_mm};
use flatcraft_path::{Toolpath, ToolpathKind};
use kurbo::{Line, ParamCurveNearest, Point, Rect};

use super::runner::MACHINE_GONE;
use super::state::{Again, Bounds, FrozenJob, FrozenStep, Payload, Setup, Then};
use super::stored::{self, StoredJob, Unusable};
use super::{drawn, freeze, send};
use crate::cutlog::CutEntry;
use crate::job::{display_name, slowest_corner, slows_at_corners};
use crate::machine_tools::FIRST_BLADE;
use crate::machines::{self, Machine, SaveTo};
use crate::roll::mirrors_on_roll;
use crate::session::{CommandError, Origin, Session};
use crate::sheet::{OnSheet, on_the_sheet_of};
use crate::step_tools::{tool_note_today, values_note_today};

/// The refusal of a job made for another plotter than the machine is now.
pub const OTHER_PLOTTER: &str = "This machine is another plotter now, so this job does not fit it any more. Pick the job in Jobs and press Use these settings to make it again for the plotter you have.";

/// The refusal when the machine's preset cannot be read.
pub const PRESET_UNREADABLE: &str = "FlatCraft cannot read this machine's plotter preset right now, so it cannot tell whether the job still fits. Nothing was sent. Look at the preset in Machines, under Presets, then run the job again.";

/// [`PRESET_UNREADABLE`] before a step after the first.
pub const PRESET_UNREADABLE_LATER: &str = "FlatCraft cannot read this machine's plotter preset right now, so it cannot tell whether the rest of the job still fits. The steps before this one are done, nothing more was sent. Look at the preset in Machines, under Presets, then run only the steps that are left.";

/// [`PRESET_UNREADABLE`] at a resume.
pub const PRESET_UNREADABLE_PAUSED: &str = "FlatCraft cannot read this machine's plotter preset right now, so it cannot tell whether the rest of the job still fits. The job stays paused and nothing more was sent. Look at the preset in Machines, under Presets, then resume.";

/// [`OTHER_PLOTTER`] before a step after the first.
pub const OTHER_PLOTTER_LATER: &str = "This machine is another plotter now, so the rest of this job does not fit it any more. The steps before this one are done, nothing more was sent. Pick the job in Jobs or in the Journal and press Use these settings (Make it again on a recipe). Then run only the steps that are left on the plotter you have.";

/// [`OTHER_PLOTTER`] at a resume.
pub const OTHER_PLOTTER_PAUSED: &str = "This machine is another plotter now, so the rest of this job does not fit it any more. The job stays paused and nothing more was sent. Give the machine its plotter preset back, then resume, or stop the job.";

/// [`mat_gone`] before a step after the first.
pub fn mat_gone_later(mat: &str) -> String {
    format!(
        "This machine has no {mat} any more, and this job was made for it. The steps before this one are done, nothing more was sent. Pick the job in Jobs or in the Journal and press Use these settings (Make it again on a recipe). Then run only the steps that are left on a mat you have."
    )
}

/// [`mat_gone`] at a resume.
pub fn mat_gone_paused(mat: &str) -> String {
    format!(
        "This machine has no {mat} any more, and this job was made for it. The job stays paused and nothing more was sent. Put the mat back into the plotter preset, then resume, or stop the job."
    )
}

/// The refusal when the machine has no mat like `mat` (its name) any more.
pub fn mat_gone(mat: &str) -> String {
    format!(
        "This machine has no {mat} any more, and this job was made for it. Use these settings makes it again on a mat you have."
    )
}

/// The refusal when `mat` (its name) is smaller today than what the job
/// needs.
pub fn past_the_mat(mat: &str) -> String {
    format!(
        "This job reaches past the {mat} as it is set up now, so nothing was sent. Use these settings makes it again on the mat you have."
    )
}

/// [`past_the_mat`] before a step after the first.
pub fn past_the_mat_later(mat: &str) -> String {
    format!(
        "The rest of this job reaches past the {mat} as it is set up now. The steps before this one are done, nothing more was sent. Pick the job in Jobs or in the Journal and press Use these settings (Make it again on a recipe). Then run only the steps that are left on the mat you have."
    )
}

/// [`past_the_mat`] at a resume.
pub fn past_the_mat_paused(mat: &str) -> String {
    format!(
        "This job reaches past the {mat} as it is set up now. The job stays paused and nothing more was sent. Give the mat its old size back in the plotter preset, then resume, or stop the job."
    )
}

/// The refusal of values today's preset does not allow.
pub const OUT_OF_RANGE: &str = "This plotter's preset does not allow the speed or force of this job any more, or the slower speed at its corners, so nothing was sent. Use these settings makes it again with values that fit.";

/// [`OUT_OF_RANGE`] before a step after the first.
pub const OUT_OF_RANGE_LATER: &str = "This plotter's preset does not allow the speed or force of the rest of this job any more, or the slower speed at its corners. The steps before this one are done, nothing more was sent. Pick the job in Jobs or in the Journal and press Use these settings (Make it again on a recipe). Then run only the steps that are left with values that fit.";

/// [`OUT_OF_RANGE`] at a resume.
pub const OUT_OF_RANGE_PAUSED: &str = "This plotter's preset does not allow the speed or force of this job any more, or the slower speed at its corners. The job stays paused and nothing more was sent. Give the plotter preset its old ranges back, then resume, or stop the job.";

/// The refusal of a file whose parts do not fit each other, its log entry
/// or its mat of then.
pub const DAMAGED: &str = "The data to run this job again is damaged, so nothing was sent. Use these settings makes it again.";

/// [`DAMAGED`] once a part of the job was sent.
const DAMAGED_LATER: &str = "The data to run this job again is damaged, so nothing more was sent. Use these settings makes it again.";

/// The refusal of one step of an export of several.
pub const EXPORT_IS_ONE_FILE: &str = "An export writes all steps into one file, so one step cannot run alone. Run the whole job again.";

/// Why the job of a log entry cannot run again, for its row, which adds
/// what works instead. [`unusable`] is the same for a try.
pub fn whats_wrong(why: Unusable) -> &'static str {
    match why {
        Unusable::Missing => {
            "FlatCraft does not have the data to run this job again. Jobs from before 0.4.0 have none. Jobs too old for the Recent list lose theirs, and so do jobs you removed from the journal. A full disk can be the reason too."
        }
        Unusable::Newer => "A newer FlatCraft kept this job. Update FlatCraft to run it again.",
        Unusable::Damaged => "The data to run this job again is damaged.",
        Unusable::TooBig => "The data to run this job again is larger than FlatCraft reads.",
    }
}

/// The refusal of a try to run such a job again: true before anything is
/// sent.
pub fn unusable(why: Unusable) -> &'static str {
    match why {
        Unusable::Missing => {
            "FlatCraft does not have the data to run this job again. Jobs from before 0.4.0 have none. Jobs too old for the Recent list lose theirs, and so do jobs you removed from the journal. A full disk can be the reason too. Use these settings still works."
        }
        Unusable::Newer => {
            "A newer FlatCraft kept this job. Update FlatCraft to run it again, or press Use these settings."
        }
        Unusable::Damaged => {
            "The data to run this job again is damaged. Use these settings makes it again."
        }
        Unusable::TooBig => {
            "The data to run this job again is larger than FlatCraft reads. Use these settings makes it again."
        }
    }
}

/// Why a job cannot go on the machine as it is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Misfit {
    Unreadable,
    OtherPlotter,
    /// The mat, by name.
    MatGone(String),
    /// The mat, by name.
    PastTheMat(String),
    OutOfRange,
    /// Nobody can tell what the bytes do.
    Damaged,
}

/// How far the job is when it does not fit: its text must stay true.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum When {
    /// Before the first step: nothing ran.
    First,
    /// Before a later step.
    Later,
    /// In the middle of a step, at a resume.
    Paused,
}

impl Misfit {
    pub(super) fn text(&self, when: When) -> String {
        match (self, when) {
            (Self::Unreadable, When::First) => PRESET_UNREADABLE.into(),
            (Self::Unreadable, When::Later) => PRESET_UNREADABLE_LATER.into(),
            (Self::Unreadable, When::Paused) => PRESET_UNREADABLE_PAUSED.into(),
            (Self::OtherPlotter, When::First) => OTHER_PLOTTER.into(),
            (Self::OtherPlotter, When::Later) => OTHER_PLOTTER_LATER.into(),
            (Self::OtherPlotter, When::Paused) => OTHER_PLOTTER_PAUSED.into(),
            (Self::MatGone(mat), When::First) => mat_gone(mat),
            (Self::MatGone(mat), When::Later) => mat_gone_later(mat),
            (Self::MatGone(mat), When::Paused) => mat_gone_paused(mat),
            (Self::PastTheMat(mat), When::First) => past_the_mat(mat),
            (Self::PastTheMat(mat), When::Later) => past_the_mat_later(mat),
            (Self::PastTheMat(mat), When::Paused) => past_the_mat_paused(mat),
            (Self::OutOfRange, When::First) => OUT_OF_RANGE.into(),
            (Self::OutOfRange, When::Later) => OUT_OF_RANGE_LATER.into(),
            (Self::OutOfRange, When::Paused) => OUT_OF_RANGE_PAUSED.into(),
            (Self::Damaged, When::First) => DAMAGED.into(),
            (Self::Damaged, When::Later | When::Paused) => DAMAGED_LATER.into(),
        }
    }
}

/// How far a job lands off before a line says so, in mm.
const OFF_FROM_MM: f64 = 0.1;

/// The lines of what differs for step `i`, or why it cannot run on this
/// machine at all: another plotter, or its mat is gone. `now` is the
/// machine's preset today, `mat_id` the job's mat, `tool` what the step cuts
/// or draws with and `bounds` the box of that. Presets are compared with
/// presets; the step's own medium serves only for how far the job lands off.
pub fn compare(
    then: &Then,
    now: &PlotterProfile,
    mat_id: &str,
    i: usize,
    tool: Tool,
    bounds: Option<Bounds>,
) -> Result<Vec<String>, String> {
    differences(then, now, mat_id, i, tool, bounds).map_err(|m| m.text(When::First))
}

/// [`compare`], with the refusal still without its words.
pub(super) fn differences(
    then: &Then,
    now: &PlotterProfile,
    mat_id: &str,
    i: usize,
    tool: Tool,
    bounds: Option<Bounds>,
) -> Result<Vec<String>, Misfit> {
    let was = &then.profile;
    // Field by field and never with `..`: a new field of a preset has to
    // be sorted in here before this compiles.
    let PlotterProfile {
        // What the plotter is.
        vendor,
        model,
        protocol,
        transport,
        units_per_mm,
        holders,
        // What shaped the bytes.
        media,
        axis,
        scale_x,
        scale_y,
        knife_compensation,
        ring_direction,
        blade_offset_mm,
        corner_speed: _, // with what it depends on, in `slows_at_corners`
        flatten_tolerance_mm,
        capabilities:
            Capabilities {
                track_enhancing,
                // No job uses these two.
                registration_marks: _,
                auto_blade: _,
            },
        // Names and notes: a calibrated copy of a preset has its own id.
        id: _,
        name: _,
        inherits: _,
        notes: _,
        import_hint: _,
        tested: _,
        // Its low end is the slowest a corner gets: `slowest_corner`.
        speed_range: _,
        // They choose or limit the values of a new job; this one has its
        // values.
        material_machine: _,
        force_range: _,
        passes_range: _,
        // It limits what is drawn, and a frozen job is drawn already.
        detail_offset_mm: _,
    } = now;
    if (vendor, model, transport, holders)
        != (&was.vendor, &was.model, &was.transport, &was.holders)
        || *units_per_mm != was.units_per_mm
        || !same_language(was.protocol, *protocol)
    {
        return Err(Misfit::OtherPlotter);
    }
    let Some(mat_was) = was.media.iter().find(|m| m.id == mat_id) else {
        return Err(Misfit::MatGone(mat_id.into()));
    };
    let Some(mat_now) = media.iter().find(|m| m.id == mat_id) else {
        return Err(Misfit::MatGone(mat_was.name.clone()));
    };
    let Media {
        id: _,
        name: _,
        color: _,
        kind,
        mat_code,
        width_mm,
        height_mm,
        grid,
        calibrated,
        free_edge_mm,
        // What is known of the mat moves no job: the grid says where it is.
        lies: _,
    } = mat_now;
    if (*kind, *mat_code) != (mat_was.kind, mat_was.mat_code) {
        return Err(Misfit::MatGone(mat_was.name.clone()));
    }
    // The bytes of an export come from no calibration.
    if matches!(protocol, Protocol::Export { .. }) {
        return Ok(Vec::new());
    }

    // What moves the job comes first, and then how far.
    let mut lines = Vec::new();
    let mat = &mat_was.name;
    if (*grid, *calibrated, *free_edge_mm)
        != (mat_was.grid, mat_was.calibrated, mat_was.free_edge_mm)
    {
        lines.push(format!("{mat} was calibrated again."));
    }
    if (*width_mm, *height_mm) != (mat_was.width_mm, mat_was.height_mm) {
        let size = |w: f64, h: f64| format!("{w:.1} x {h:.1} mm");
        lines.push(was_and_is(
            "mat size",
            &size(mat_was.width_mm, mat_was.height_mm),
            &size(*width_mm, *height_mm),
            |a, b| format!("{mat} was {a} and is {b} now."),
        ));
    }
    if (*scale_x, *scale_y) != (was.scale_x, was.scale_y) {
        let scale = |x: f64, y: f64| format!("{x:.4} x {y:.4}");
        lines.push(was_and_is(
            "scale",
            &scale(was.scale_x, was.scale_y),
            &scale(*scale_x, *scale_y),
            |a, b| format!("The plotter's scale was {a} and is {b} now."),
        ));
    }
    let AxisMapping { mirror_x, mirror_y } = *axis;
    if (mirror_x, mirror_y) != (was.axis.mirror_x, was.axis.mirror_y) {
        lines.push(
            "The plotter preset mirrors another way now. This job runs the way it did then.".into(),
        );
    }
    if !lines.is_empty()
        && let Some(mm) = lands_off(then, now, (mat_was, mat_now), i, bounds)
        && mm >= OFF_FROM_MM
    {
        lines.push(format!(
            "This job lands up to {mm:.1} mm from where a new one would."
        ));
    }

    // A pen drags no blade behind it, and keeps one speed.
    let blade = tool == Tool::Blade;
    let (words_was, words_now) = (
        compensation(was.knife_compensation),
        compensation(*knife_compensation),
    );
    if *knife_compensation != was.knife_compensation && blade {
        lines.push(was_and_is(
            "blade compensation",
            &words_was,
            &words_now,
            |a, b| format!("Blade compensation was {a} and is {b} now. This job keeps {a}."),
        ));
    }
    // The host offset is the blade offset in most presets: the line above
    // names both values then.
    let host_is = |k: KnifeCompensation, mm: f64| matches!(k, KnifeCompensation::Host { offset_mm, .. } if offset_mm == mm);
    let said = words_was != words_now
        && host_is(was.knife_compensation, was.blade_offset_mm)
        && host_is(*knife_compensation, *blade_offset_mm);
    // Only FlatCraft's own compensation has to do with the blade offset.
    let host = |k: KnifeCompensation| matches!(k, KnifeCompensation::Host { .. });
    let in_the_bytes = host(was.knife_compensation) || host(*knife_compensation);
    if *blade_offset_mm != was.blade_offset_mm && in_the_bytes && !said && blade {
        lines.push(changed("blade offset"));
    }
    let (speed_was, speed_now) = (hpgl_speed(was.protocol), hpgl_speed(*protocol));
    if speed_was != speed_now {
        let word = |v: Option<u16>| v.map_or("none".to_string(), |v| v.to_string());
        let (a, b) = (word(speed_was), word(speed_now));
        lines.push(format!(
            "The preset's speed was {a} and is {b} now. This job still sends {a}."
        ));
    }
    let (slow_was, slow_now) = (slows_at_corners(was), slows_at_corners(now));
    if !blade {
        // Nothing of it is in the bytes.
    } else if slow_was != slow_now {
        let word = |on: bool| if on { "on" } else { "off" };
        let (a, b) = (word(slow_was), word(slow_now));
        lines.push(format!(
            "Slowing down at corners was {a} then and is {b} now."
        ));
    } else if slow_now {
        // Both ranges at the HPGL speed of now: a changed speed has its line
        // already. GPGL has the same lowest one at any speed.
        let set = speed_now.unwrap_or_default();
        if slowest_corner(was, set) != slowest_corner(now, set) {
            lines.push(changed("lowest speed"));
        }
    }
    for (what, differs) in [
        ("ring direction", *ring_direction != was.ring_direction),
        (
            "curve tolerance",
            *flatten_tolerance_mm != was.flatten_tolerance_mm,
        ),
        (
            "track enhancing",
            *track_enhancing != was.capabilities.track_enhancing,
        ),
    ] {
        if differs {
            lines.push(changed(what));
        }
    }
    Ok(lines)
}

/// Whether both write the same language in the same form. The HPGL speed
/// has a line of its own, and so has the low end of the speed range where
/// corners slow down ([`slowest_corner`]); the pacing is no part of the
/// bytes.
fn same_language(was: Protocol, now: Protocol) -> bool {
    match (was, now) {
        (Protocol::Gpgl { dialect: a }, Protocol::Gpgl { dialect: b }) => a == b,
        (
            Protocol::Hpgl {
                variant: a,
                swap_xy: swap_a,
                speed: _,
                pacing: _,
                vs_range: _,
            },
            Protocol::Hpgl {
                variant: b,
                swap_xy: swap_b,
                speed: _,
                pacing: _,
                vs_range: _,
            },
        ) => (a, swap_a) == (b, swap_b),
        (
            Protocol::Export {
                format: a,
                flavour: like_a,
            },
            Protocol::Export {
                format: b,
                flavour: like_b,
            },
        ) => (a, like_a) == (b, like_b),
        _ => false,
    }
}

fn hpgl_speed(p: Protocol) -> Option<u16> {
    match p {
        Protocol::Hpgl { speed, .. } => speed,
        _ => None,
    }
}

/// `text` with the words `a` of then and `b` of now, or [`changed`] when
/// the two differ by less than the words show.
fn was_and_is(what: &str, a: &str, b: &str, text: impl FnOnce(&str, &str) -> String) -> String {
    if a == b { changed(what) } else { text(a, b) }
}

fn changed(what: &str) -> String {
    format!("The preset's {what} changed. This job keeps the old one.")
}

fn compensation(k: KnifeCompensation) -> String {
    match k {
        KnifeCompensation::None => "off".into(),
        KnifeCompensation::Firmware { fc } => format!("the plotter's own (FC {fc})"),
        // Blade offsets differ by hundredths.
        KnifeCompensation::Host { offset_mm, .. } => format!("FlatCraft's ({offset_mm:.2} mm)"),
    }
}

/// How far step `i` lands from where a new job would put it, in mm: the
/// largest distance between the corners of `bounds` through the grid as
/// then and the grid of today. `None` when nobody can say.
fn lands_off(
    then: &Then,
    now: &PlotterProfile,
    (mat_was, mat_now): (&Media, &Media),
    i: usize,
    bounds: Option<Bounds>,
) -> Option<f64> {
    let b = bounds?;
    let step = then.media.get(i)?.as_ref()?;
    // A roll is mirrored across the length the job uses. A job that was
    // not mirrored does not know that length.
    if mirrors_on_roll(now, mat_now) && !mirrors_on_roll(&then.profile, mat_was) {
        return None;
    }
    let was = device_grid(&then.profile, step);
    let is = device_grid(now, &medium_today(step, mat_was, mat_now));
    [(b.x0, b.y0), (b.x1, b.y0), (b.x0, b.y1), (b.x1, b.y1)]
        .into_iter()
        .map(|(x, y)| {
            let p = Point::new(x, y);
            was.rounded_units(p).distance(is.rounded_units(p)) / now.units_per_mm
        })
        .reduce(f64::max)
}

/// The medium a new job would use where the job of then used `step`:
/// today's mat, or on a mirroring roll the job's own part of today's roll
/// (as [`crate::roll::job_media`] cuts it).
fn medium_today(step: &Media, mat_was: &Media, mat_now: &Media) -> Media {
    let mut m = mat_now.clone();
    if (step.grid, step.width_mm, step.height_mm)
        == (mat_was.grid, mat_was.width_mm, mat_was.height_mm)
    {
        return m;
    }
    // A side as long as the whole roll was follows the roll.
    let side = |step: f64, was: f64, now: f64| if step == was { now } else { step.min(now) };
    m.grid.width_mm = side(
        step.grid.width_mm,
        mat_was.grid.width_mm,
        mat_now.grid.width_mm,
    );
    m.grid.height_mm = side(
        step.grid.height_mm,
        mat_was.grid.height_mm,
        mat_now.grid.height_mm,
    );
    m.width_mm = m.grid.width_mm + m.grid.origin_x_mm;
    m.height_mm = m.grid.height_mm + m.grid.origin_y_mm;
    m
}

// ------------------------------------------------------ the job from its file

fn refused(text: &str) -> CommandError {
    CommandError::Refused(text.into())
}

/// Whether `stored` is what ran as `entry`. A file whose steps changed
/// places as a whole fits itself: only the log knows their order. What an
/// older entry does not say is not compared.
pub(crate) fn is_of(stored: &StoredJob, entry: &CutEntry) -> bool {
    let job = &stored.frozen;
    let cut_mm: f64 = job.steps.iter().map(|s| s.summary.cut_mm).sum();
    let is = |logged: &str, kept: &str| logged.is_empty() || logged == kept;
    entry.machine_id.as_ref() == Some(&job.machine)
        && is(&entry.mat_id, &job.mat_id)
        && (entry.size.cut_mm - cut_mm).abs() <= 0.001
        && entry.steps.len() == job.steps.len()
        && entry.steps.iter().zip(&job.steps).all(|(l, s)| {
            l.step_id == Some(s.step.id.0)
                && (l.tool, l.speed, l.force, l.passes)
                    == (s.tool.tool(), s.speed, s.force, s.passes)
                && is(&l.material_id, &s.step.material_id)
                && (l.blade_depth.is_none() || l.blade_depth == s.blade_depth)
                && l.cut_mm
                    .is_none_or(|mm| (mm - s.summary.cut_mm).abs() <= 0.001)
                && (l.bounds.is_none() || same_box(l.bounds, s.bounds))
        })
}

/// What the stored job meets now, read under the session lock.
#[derive(Debug, Clone)]
pub struct Today {
    pub machine: Machine,
    pub profile: PlotterProfile,
    pub previous: Setup,
    pub blade_cut_m: Option<f64>,
    /// The metres of the blade of each step of the stored job.
    pub steps_cut_m: Vec<Option<f64>>,
    /// What to set on the cutter's panel for each step
    /// ([`Session::panel_line_of`]): not in the file.
    pub panels: Vec<Option<String>>,
}

/// The machine of `stored` with its preset as they are now. Refused when
/// one is gone, when the job was made for another plotter or mat, and
/// with every refusal of a send ([`send::refusals`]).
pub fn today(s: &Session, stored: &StoredJob, origin: Origin) -> Result<Today, CommandError> {
    let job = &stored.frozen;
    let machine = s
        .machines
        .get(&job.machine)
        .ok_or_else(|| refused(MACHINE_GONE))?;
    let profile = s
        .plotter_on(&machine.profile_id, Some(machine))
        .map_err(|_| refused(PRESET_UNREADABLE))?;
    // Before the refusals of a send: theirs for a mat the plotter does
    // not have speaks of the open project.
    fits(stored, &profile)?;
    let machine = send::refusals(s, Some(machine.clone()), &profile, &job.mat_id, origin)?;
    let log = s.cut_log();
    let age = |step| freeze::age_of_blade(&log, &machine, step);
    Ok(Today {
        previous: freeze::previous_setup(s, &machine, &profile),
        blade_cut_m: freeze::age_for_the_job(&log, &machine, &job.steps),
        steps_cut_m: job.steps.iter().map(age).collect(),
        panels: (job.steps.iter())
            .map(|st| s.panel_line_of(&st.step, &profile))
            .collect(),
        machine,
        profile,
    })
}

/// Refuses a job made for another plotter or mat than `now` has. What
/// else differs is asked when the job runs ([`super::runner`]).
fn fits(stored: &StoredJob, now: &PlotterProfile) -> Result<(), CommandError> {
    let job = &stored.frozen;
    let then = Then {
        profile: job.profile.clone(),
        media: Vec::new(),
    };
    if medium_of(&job.profile, &job.mat_id).is_none() {
        return Err(refused(DAMAGED));
    }
    // Only whether it fits: the tool changes nothing of that.
    compare(&then, now, &job.mat_id, 0, Tool::Blade, None)
        .map(|_| ())
        .map_err(CommandError::Refused)
}

/// The job to submit: the checked bytes of then on the machine of today.
/// `only` is the step to run (0-based), `None` the whole job. Needs no
/// lock.
pub fn rebuild(
    stored: &StoredJob,
    today: Today,
    only: Option<usize>,
) -> Result<FrozenJob, CommandError> {
    let was = &*stored.frozen;
    // The whole file, also for one step of it.
    if !is_sound(stored) {
        return Err(refused(DAMAGED));
    }
    fits(stored, &today.profile)?;
    let several = was.steps.len() > 1;
    if only.is_some() && several && matches!(was.profile.protocol, Protocol::Export { .. }) {
        return Err(refused(EXPORT_IS_ONE_FILE));
    }
    let run = match only {
        None => 0..was.steps.len(),
        Some(i) if i < was.steps.len() => i..i + 1,
        Some(i) => {
            return Err(CommandError::NotFound(format!(
                "This job has no step {}.",
                i + 1
            )));
        }
    };
    let steps: Vec<FrozenStep> = was.steps[run.clone()]
        .iter()
        .zip(run.clone())
        .map(|(s, i)| FrozenStep {
            blade_cut_m: today.steps_cut_m.get(i).copied().flatten(),
            panel: today.panels.get(i).cloned().flatten(),
            ..with_its_blade(s.clone(), &today.machine)
        })
        .collect();
    for s in &steps {
        if let Payload::Commands(c) = &s.payload {
            runs_on(c, &was.profile, &today.profile, &was.mat_id)
                .map_err(|m| refused(&m.text(When::First)))?;
        }
    }
    let alone = only.is_some() && several;
    let blade_cut_m = match &steps[0] {
        first if first.tool.tool() == Tool::Blade => first.blade_cut_m,
        _ => today.blade_cut_m,
    };
    let name = if alone {
        format!("{} - {}", was.name, steps[0].step.name)
    } else {
        was.name.clone()
    };
    Ok(FrozenJob {
        name: display_name(&name),
        document: was.document.clone(),
        path: was.path.clone(),
        machine: today.machine.id.clone(),
        machine_name: today.machine.name.clone(),
        thumbnail: was.thumbnail.clone(),
        mat_id: was.mat_id.clone(),
        mat: was.mat.clone(),
        steps,
        origin: Origin::User,
        folder: match today.machine.saving() {
            SaveTo::Remember(folder) => folder,
            SaveTo::Ask => None,
        },
        profile: today.profile,
        keep_mode: was.keep_mode.clone(),
        previous: today.previous,
        tests_alone: Vec::new(),
        // Both speak of the whole job.
        left_out: if alone {
            Vec::new()
        } else {
            was.left_out.clone()
        },
        mirrored_twice: if alone { 0 } else { was.mirrored_twice },
        blade_cut_m,
        at_click: None,
        roll_width_mm: was.roll_width_mm,
        again: Some(Again {
            of: stored.entry_id.clone(),
            unsaved_changes: stored.unsaved_changes,
            then: Then {
                profile: was.profile.clone(),
                media: stored.media[run].to_vec(),
            },
        }),
        moved: false,
        on_its_own: false,
        part_of_a_job: false,
        without_a_test: false,
        goes_back: false,
        earlier: Default::default(),
        // One step alone was cut for every design, too.
        designs: was.designs.clone(),
        assistant: false,
        design: was.design.clone(),
    })
}

/// `step` with the blade of `machine` it was cut with, for a job from before
/// the machine had a list of tools: the start check then asks for it when
/// another one is in. A blade that is not in the list any more has its old id
/// and no name. A step that names its tool keeps it.
pub(super) fn with_its_blade(mut step: FrozenStep, machine: &Machine) -> FrozenStep {
    if !lacks_its_blade(&step, machine) {
        return step;
    }
    match machines::blade_of_cuts(machine, step.blade.as_deref()) {
        Some(blade) => {
            step.tool_id = Some(blade.id.clone());
            step.tool = step.tool.named(Some(blade.name.clone()));
        }
        None => {
            let id = step.blade.clone();
            step.tool_id = Some(id.unwrap_or_else(|| FIRST_BLADE.into()));
        }
    }
    step
}

/// What the start check calls the tool of `step` today: the name `machine`
/// has for it now. A tool that is gone keeps its name, and says that it is
/// gone when another tool has that name, so nobody takes that one. `None`
/// when the frozen name still counts.
pub(super) fn name_today(step: &FrozenStep, machine: &Machine) -> Option<String> {
    let id = step.tool_id.as_deref()?;
    let was = step.tool.name()?;
    let now = match machine.tool(id) {
        Some(tool) => tool.name.clone(),
        None => (machine.tools.iter())
            .any(|t| crate::step_tools::plain(&t.name) == crate::step_tools::plain(was))
            .then(|| format!("{was} that is no longer in the list of this machine"))?,
    };
    (now != was).then_some(now)
}

/// The notes of `step` with the names its tools have on `machine` now. `then`
/// is the name its tool was frozen with; `step` has the one of today.
pub(super) fn notes_today(step: &mut FrozenStep, then: Option<&str>, machine: &Machine) {
    let (Some(then), Some(now)) = (then, step.tool.name().map(str::to_string)) else {
        return;
    };
    let mut typed = step.step.clone();
    if step.ladder.is_some() {
        // The ladder sets the force, so the note says nothing of it.
        typed.force = None;
    }
    let was = typed.values_for.as_deref().and_then(|id| machine.tool(id));
    let was = was.map(|t| t.name.as_str());
    let today = |note: &String| values_note_today(note, &typed, was, &now);
    if let Some(note) = step.values_note.as_ref().and_then(today) {
        step.values_note = Some(note);
    }
    let today = |note: &String| tool_note_today(note, &typed.tool_name, then, &now);
    if let Some(note) = step.tool_note.as_ref().and_then(today) {
        step.tool_note = Some(note);
    }
}

/// Whether `step` was frozen with a number for the cap of its blade that
/// nobody can turn it to: the person took the cap away since, or the job for
/// the HPGL cutter `made_for` is from when FlatCraft still named one there.
pub(super) fn lost_its_cap(
    step: &FrozenStep,
    machine: &Machine,
    made_for: &PlotterProfile,
) -> bool {
    let only_if_said = crate::materials::caps_only_if_said(made_for);
    let tool = step.tool_id.as_deref().and_then(|id| machine.tool(id));
    step.tool.setting().is_some() && tool.map_or(only_if_said, |t| t.has_no_cap(only_if_said))
}

/// Whether [`with_its_blade`] has something to say of `step`.
pub(super) fn lacks_its_blade(step: &FrozenStep, machine: &Machine) -> bool {
    step.tool_id.is_none() && step.tool.tool() == Tool::Blade && machine.blade_tool().is_some()
}

/// The line of a step whose blade is not in the list of `machine` any more.
pub(super) fn blade_gone(step: &FrozenStep, machine: &Machine) -> Option<String> {
    let id = step.tool_id.as_deref()?;
    let gone = step.tool.tool() == Tool::Blade
        && machine.blade_tool().is_some()
        && machine.tool(id).is_none();
    let name = step.tool.name().unwrap_or("blade");
    gone.then(|| format!("The {name} of this job is not in the list of tools any more. Put it in to run the job as it was, or press Use these settings instead."))
}

/// The offset a blade had `then`, and the line that it has another one `now`
/// (`None` when that is the same number). `None` when FlatCraft does not
/// correct the blade itself then or now.
pub(super) fn blade_offset(
    then: &PlotterProfile,
    now: &PlotterProfile,
) -> Option<(f64, Option<String>)> {
    let mm = |p: &PlotterProfile| match p.knife_compensation {
        KnifeCompensation::Host { offset_mm, .. } => Some(offset_mm),
        _ => None,
    };
    let (was, is) = (mm(then)?, mm(now)?);
    let mut words = (format!("{was:.2}"), format!("{is:.2}"));
    if words.0 == words.1 {
        words = (was.to_string(), is.to_string());
    }
    let (a, b) = words;
    let line = (was != is)
        .then(|| format!("The blade offset was {a} mm and is {b} mm now. This job keeps {a} mm."));
    Some((was, line))
}

fn medium_of<'a>(profile: &'a PlotterProfile, id: &str) -> Option<&'a Media> {
    profile.media.iter().find(|m| m.id == id)
}

/// [`stored::read`] for the window: a file whose parts contradict each
/// other never runs ([`rebuild`] refuses it), so it is damaged here too.
/// Call it off the window's thread.
pub fn read(config_dir: &Path, entry_id: &str) -> Result<StoredJob, Unusable> {
    let stored = stored::read(config_dir, entry_id)?;
    if is_sound(&stored) {
        Ok(stored)
    } else {
        Err(Unusable::Damaged)
    }
}

/// Whether all parts of the file say the same as its bytes. A job FlatCraft
/// froze itself must always pass: `every_fresh_job_passes_its_own_checks`
/// (`tests/all/run_again.rs`) builds many kinds of them.
fn is_sound(stored: &StoredJob) -> bool {
    let job = &*stored.frozen;
    let Some(mat) = medium_of(&job.profile, &job.mat_id) else {
        return false;
    };
    let mut ids = HashSet::new();
    mat.name == job.mat
        && stored.media.len() == job.steps.len()
        && job.steps.iter().all(|s| ids.insert(s.step.id.0))
        && job
            .steps
            .iter()
            .zip(&stored.media)
            .enumerate()
            .all(|(i, (s, medium))| {
                says_one_thing(s)
                    && match (&s.payload, medium) {
                        (Payload::Commands(c), Some(m)) => {
                            is_medium_of(m, mat, &job.profile, job.roll_width_mm)
                                && does_what_it_says(c, s, m, &job.profile, &beside(job, i))
                        }
                        // The first step carries the one file.
                        (Payload::Export(bytes), None) => bytes.is_empty() == (i > 0),
                        _ => false,
                    }
            })
}

/// The lines of the other steps of `job` that may lie on the sheet of step
/// `i`, as the alignment cut of a new job counts them ([`crate::sheet`]).
fn beside(job: &FrozenJob, i: usize) -> Vec<&Toolpath> {
    let aligns = |t: &Toolpath| t.kind == ToolpathKind::Alignment;
    if !job.steps[i]
        .toolpaths()
        .is_some_and(|(paths, _)| paths.iter().any(aligns))
    {
        return Vec::new();
    }
    let steps: Vec<OnSheet> = job.steps.iter().map(|s| OnSheet::of_run(&s.step)).collect();
    let here = on_the_sheet_of(&steps, i);
    (0..steps.len())
        .filter(|&k| k != i && here[k])
        .filter_map(|k| job.steps[k].toolpaths())
        .flat_map(|(paths, _)| paths)
        // The cuts of two steps may meet: both lie in the waste.
        .filter(|t| !aligns(t))
        .collect()
}

/// The card and the numbers of the log have the same values, and somebody
/// knew them: on a material without data the person typed the force
/// ([`crate::materials`] refuses a send with an invented one). A pen draws
/// whatever the material.
fn says_one_thing(s: &FrozenStep) -> bool {
    let sum = &s.summary;
    (s.speed, s.force, s.passes) == (sum.speed, sum.force, sum.passes)
        && (s.tool.tool() == Tool::Pen
            || s.source != ValueSource::NoData
            || s.step.force == Some(s.force))
}

/// Whether a step on `mat` of the preset `then` can have the medium `m`:
/// that mat, or on a roll `then` mirrors the job's own part of it
/// ([`crate::roll::job_media`]).
fn is_medium_of(m: &Media, mat: &Media, then: &PlotterProfile, roll_width_mm: Option<f64>) -> bool {
    /// Rounding of sums.
    const EPS: f64 = 1e-6;
    if !mirrors_on_roll(then, mat) {
        return m == mat;
    }
    let Some(area) = then.cutting_area_for(&mat.id, roll_width_mm) else {
        return false;
    };
    let near = |a: f64, b: f64| (a - b).abs() <= EPS;
    let of_the_roll = Media {
        width_mm: m.width_mm,
        height_mm: m.height_mm,
        grid: Grid {
            width_mm: m.grid.width_mm,
            height_mm: m.grid.height_mm,
            ..mat.grid
        },
        ..mat.clone()
    };
    *m == of_the_roll
        && near(m.grid.width_mm, area.x0 + area.x1)
        && m.grid.height_mm <= mat.grid.height_mm + EPS
        && near(m.width_mm, m.grid.width_mm + m.grid.origin_x_mm)
        && near(m.height_mm, m.grid.height_mm + m.grid.origin_y_mm)
}

/// Whether the bytes `c` of step `s` do what its card, listing and preview
/// say, on the medium `m` of the preset `then`. `beside` is what other steps
/// have on its sheet.
fn does_what_it_says(
    c: &CheckedJob,
    s: &FrozenStep,
    m: &Media,
    then: &PlotterProfile,
    beside: &[&Toolpath],
) -> bool {
    let Some((paths, _)) = s.toolpaths() else {
        return false;
    };
    then.protocol.language() == Some(c.language())
        && is_listed(c)
        && same_box(Bounds::of_toolpaths(paths), s.bounds)
        && c.facts(swaps_xy(then.protocol)).is_some_and(|f| {
            has_the_values(&f, s, m, then)
                && lies_on(&f, m, then.units_per_mm)
                && lies_in_the_box(&f, s, (paths, beside), m, then)
                && drawn::is_the_plans(&f, s, paths, &device_grid(then, m), then)
        })
}

fn swaps_xy(p: Protocol) -> bool {
    matches!(p, Protocol::Hpgl { swap_xy: true, .. })
}

/// Whether the listing names every command of the bytes, and no other.
fn is_listed(c: &CheckedJob) -> bool {
    let listed = c.listing.iter().map(|l| l.command.as_bytes());
    match c.language() {
        JobLanguage::Gpgl(_) => decode(&c.bytes).iter().map(|d| d.raw.as_bytes()).eq(listed),
        // What follows the last command has no line.
        JobLanguage::Hpgl(_) => split_commands(&c.bytes)
            .into_iter()
            .filter_map(|piece| {
                piece
                    .iter()
                    .position(|b| *b == b';')
                    .map(|end| &piece[..end])
            })
            .eq(listed),
    }
}

/// Whether the box of the plan is the box of the card. The file keeps the
/// plan in whole micrometres.
fn same_box(plan: Option<Bounds>, card: Option<Bounds>) -> bool {
    let (Some(a), Some(b)) = (plan, card) else {
        return false;
    };
    [(a.x0, b.x0), (a.y0, b.y0), (a.x1, b.x1), (a.y1, b.y1)]
        .iter()
        .all(|(a, b)| (a - b).abs() <= 0.001)
}

/// Whether the speed, the force, the compensation and the medium in the
/// bytes are those of the card and the preset of then. HPGL sends no
/// force, and begins with the preset's own speed or has none.
fn has_the_values(f: &JobFacts, s: &FrozenStep, m: &Media, then: &PlotterProfile) -> bool {
    // Only a cut FlatCraft compensates slows down: every other job has the
    // one speed of its setup. A Cameo 2 that compensates itself goes to the
    // left edge and back at a speed inside a line (gpgl.md section 7), and
    // no job of FlatCraft has one between lines either (section 9). The
    // safety check of the bytes lets both through, since a bench job sends
    // them on purpose.
    let one_speed = f.speeds_in_lines == 0 && f.speeds.len() <= 1;
    if !one_speed && drawn::host_offset_mm(s, then).is_none() {
        return false;
    }
    // Slower at places is no surprise, faster is.
    let from = |set: u16| f.speeds.first() == Some(&set) && f.speeds.iter().all(|v| *v <= set);
    match then.protocol {
        Protocol::Gpgl { dialect } => {
            // A pen drags no blade behind it.
            let fc = match s.tool.tool() {
                Tool::Blade => then.knife_compensation.fc_value(),
                Tool::Pen => 0,
            };
            let code = match dialect {
                GpglDialect::Cameo12 => None,
                GpglDialect::Cameo3Plus | GpglDialect::Cameo4Plus => match mat_code(m) {
                    Ok(code) => Some(code),
                    Err(_) => return false,
                },
            };
            from(s.speed.into())
                && !f.forces.is_empty()
                && f.forces.iter().all(|v| *v == s.force)
                && f.fc == Some(fc)
                && f.work_area == Some(size(m, then.units_per_mm))
                && f.mat_code == code
        }
        // Without a speed the cutter's panel has it, and nobody could go back
        // to that one.
        Protocol::Hpgl { speed, .. } => speed.map_or(f.speeds.is_empty(), from),
        Protocol::Export { .. } => false,
    }
}

/// The far corner of `m` in units, (x, y), as the emitters round it.
fn size(m: &Media, units_per_mm: f64) -> (u32, u32) {
    let units = |mm: f64| (mm * units_per_mm).round() as u32;
    (units(m.width_mm), units(m.height_mm))
}

fn lies_on(f: &JobFacts, m: &Media, units_per_mm: f64) -> bool {
    let (x, y) = size(m, units_per_mm);
    f.x[1] <= x && f.y[1] <= y
}

/// How far the bytes may go outside the box of what the step cuts: host
/// compensation moves the knife holder beside the line, by its offset at
/// most.
const BESIDE_MM: f64 = MAX_HOST_OFFSET_MM + 1.0;

/// The same in blade offsets, for a large one: a closed shape without a
/// corner to start at gets a lead-in (`Knife::lead_in` of flatcraft-path).
/// It starts up to 8 offsets before the shape, with the holder one more
/// away. An offset of 1 mm went 6.7 mm out in a test.
const LEAD_IN_OFFSETS: f64 = 9.0;

fn beside_mm(s: &FrozenStep, then: &PlotterProfile) -> f64 {
    // A pen has no offset, whatever the preset says of the blade.
    drawn::host_offset_mm(s, then).map_or(BESIDE_MM, |d| BESIDE_MM.max(LEAD_IN_OFFSETS * d))
}

/// Whether every move lies in the box the card and the preview show,
/// [`beside_mm`] wider. Only the alignment cut may lie outside.
fn lies_in_the_box(
    f: &JobFacts,
    s: &FrozenStep,
    paths: (&[Toolpath], &[&Toolpath]),
    m: &Media,
    then: &PlotterProfile,
) -> bool {
    let grid = device_grid(then, m);
    let (Some(b), Some([x, y])) = (s.bounds, the_rest(f, s, paths, m, &grid, then)) else {
        return false;
    };
    let mm = beside_mm(s, then);
    let [p, q] = [(b.x0 - mm, b.y0 - mm), (b.x1 + mm, b.y1 + mm)]
        .map(|(x, y)| grid.rounded_units(Point::new(x, y)));
    // A mirrored axis swaps the corners.
    let within =
        |v: [u32; 2], a: f64, b: f64| a.min(b) <= f64::from(v[0]) && f64::from(v[1]) <= a.max(b);
    within(x, p.x, q.x) && within(y, p.y, q.y)
}

/// The box of the bytes without their alignment cut, `[x, y]` in units: of
/// all of them when the plan has none. `paths` is that plan and what other
/// steps have on the sheet. `None` when the one of the
/// plan is not as FlatCraft makes them ([`aligns_well`]), or the bytes do
/// not begin with exactly that cut.
fn the_rest(
    f: &JobFacts,
    s: &FrozenStep,
    (paths, beside): (&[Toolpath], &[&Toolpath]),
    m: &Media,
    grid: &DeviceGrid,
    then: &PlotterProfile,
) -> Option<[[u32; 2]; 2]> {
    if paths.iter().all(|t| t.kind != ToolpathKind::Alignment) {
        return Some([f.x, f.y]);
    }
    let [cut, design @ ..] = paths else {
        return None;
    };
    let clear_of = drawn::least_host_offset_mm(s, then)?;
    let size_of = drawn::host_offset_mm(s, then)?;
    let roll = m.is_roll().then_some(then);
    if !aligns_well(cut, design, beside, [clear_of, size_of], roll) {
        return None;
    }
    let line = f.first_line.as_ref()?;
    let planned: Vec<Point> = cut.points.iter().map(|p| grid.to_units(*p)).collect();
    let sent: Vec<Point> = line
        .points
        .iter()
        .map(|(x, y)| Point::new((*x).into(), (*y).into()))
        .collect();
    // The planner puts a point on one of the units round it, and leaves out
    // one that falls together with the next.
    let off = 1.0 + drawn::MOVE_OFF_MM * grid.units_per_mm;
    let same = |p: Option<&Point>, q: Option<&Point>| {
        let (Some(p), Some(q)) = (p, q) else {
            return false;
        };
        (p.x - q.x).abs().max((p.y - q.y).abs()) <= off
    };
    let along = |points: &[Point], way: &[Point]| {
        points.iter().all(|p| {
            way.windows(2)
                .any(|w| Line::new(w[0], w[1]).nearest(*p, 0.0).distance_sq <= 2.0 * off * off)
        })
    };
    line.rest.filter(|_| {
        same(planned.first(), sent.first())
            && same(planned.last(), sent.last())
            && along(&planned, &sent)
            && along(&sent, &planned)
    })
}

/// Whether `cut` is an alignment cut as `flatcraft_path::align` makes them
/// before the paths `design`: one short cut, straight or with an arc, near the
/// first path and clear of every path, also of those `beside` it from other
/// steps. `offsets` are the smallest blade offset, which the room is measured
/// with, and the largest, which gives an arc its size. On the roll of a preset
/// (`roll`) it may lie anywhere before the job instead, where the cut starts
/// ([`before_the_job`]).
///
/// The file does not say which side of a line is kept. So a cut inside the
/// finished piece passes when it is clear of the lines.
fn aligns_well(
    cut: &Toolpath,
    design: &[Toolpath],
    beside: &[&Toolpath],
    offsets: [f64; 2],
    roll: Option<&PlotterProfile>,
) -> bool {
    let (Some(first), Some(end)) = (
        design.first().and_then(|t| t.points.first()),
        cut.points.last(),
    ) else {
        return false;
    };
    let moves = || cut.points.windows(2).map(|w| Line::new(w[0], w[1]));
    let longest = match cut.points.len() {
        2 => ALIGN_MM,
        3..=MAX_ALIGN_POINTS => arc_cut_mm(offsets[1]),
        _ => return false,
    };
    let clear = ALIGN_CLEAR_MM + offsets[0];
    let long: f64 = moves().map(|l| l.p0.distance(l.p1)).sum();
    cut.kind == ToolpathKind::Alignment
        && !cut.closed
        && cut.pass == 1
        && moves().all(|l| l.p0 != l.p1)
        && long <= longest + drawn::MOVE_OFF_MM * moves().count() as f64
        && (end.distance(*first) <= ALIGN_REACH_MM + drawn::MOVE_OFF_MM
            || roll.is_some_and(|p| before_the_job(&cut.points, design, beside, p)))
        && design.iter().chain(beside.iter().copied()).all(|t| {
            t.kind != ToolpathKind::Alignment
                && t.points
                    .windows(2)
                    .all(|w| moves().all(|l| apart_mm(l, Line::new(w[0], w[1])) >= clear))
        })
}

/// No alignment cut has more points.
const MAX_ALIGN_POINTS: usize = 64;

/// Whether the line `cut` lies between a start edge of the roll of `then` and
/// everything the job cuts (`flatcraft_path::StartStrip`).
fn before_the_job(
    cut: &[Point],
    design: &[Toolpath],
    beside: &[&Toolpath],
    then: &PlotterProfile,
) -> bool {
    let all = design.iter().chain(beside.iter().copied());
    let Some(job) = all
        .flat_map(|t| &t.points)
        .map(|p| Rect::from_points(*p, *p))
        .reduce(|x, y| x.union(y))
    else {
        return false;
    };
    let Some(cut) = cut
        .iter()
        .map(|p| Rect::from_points(*p, *p))
        .reduce(|x, y| x.union(y))
    else {
        return false;
    };
    let across = if then.axis.mirror_x {
        cut.x0 > job.x1
    } else {
        cut.x1 < job.x0
    };
    let along = match crate::start::edge(then) {
        crate::start::Edge::Top => cut.y1 < job.y0,
        crate::start::Edge::Bottom => cut.y0 > job.y1,
    };
    across || along
}

/// The shortest way between two straight lines, 0 when they cross.
fn apart_mm(a: Line, b: Line) -> f64 {
    // Whether the ends of `m` lie on two sides of `l`.
    let splits = |l: Line, m: Line| {
        let side = |p: Point| (l.p1 - l.p0).cross(p - l.p0);
        side(m.p0) * side(m.p1) < 0.0
    };
    if splits(a, b) && splits(b, a) {
        return 0.0;
    }
    // Else an end of one is nearest to the other.
    [(a, b.p0), (a, b.p1), (b, a.p0), (b, a.p1)]
        .iter()
        .map(|(l, p)| l.nearest(*p, 0.0).distance_sq)
        .fold(f64::INFINITY, f64::min)
        .sqrt()
}

/// Refuses bytes that reach past the mat of today, or hold a speed or force
/// its preset does not allow. The click asks it, and the runner whenever it
/// compares ([`super::runner`]).
pub(super) fn runs_on(
    c: &CheckedJob,
    then: &PlotterProfile,
    now: &PlotterProfile,
    mat_id: &str,
) -> Result<(), Misfit> {
    let f = c.facts(swaps_xy(then.protocol)).ok_or(Misfit::Damaged)?;
    let mat = medium_of(now, mat_id).ok_or_else(|| Misfit::MatGone(mat_id.into()))?;
    if !lies_on(&f, mat, now.units_per_mm) {
        return Err(Misfit::PastTheMat(mat.name.clone()));
    }
    let allowed = match now.protocol {
        Protocol::Gpgl { dialect } => {
            let both = |v: u16, a: [u8; 2], b: [u8; 2]| {
                [a, b]
                    .iter()
                    .all(|r| (u16::from(r[0])..=u16::from(r[1])).contains(&v))
            };
            let speeds = (now.speed_range, speed_range(dialect));
            let forces = (now.force_range, force_range(dialect));
            f.speeds.iter().all(|v| both(*v, speeds.0, speeds.1))
                && f.forces
                    .iter()
                    .all(|v| both(u16::from(*v), forces.0, forces.1))
        }
        Protocol::Hpgl { vs_range, .. } => {
            let [min, max] = vs_range.unwrap_or(HPGL_SPEED_RANGE);
            f.speeds.iter().all(|v| (min..=max).contains(v))
        }
        Protocol::Export { .. } => true,
    };
    if allowed {
        Ok(())
    } else {
        Err(Misfit::OutOfRange)
    }
}
