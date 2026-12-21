//! A job run again: its bytes were made for the plotter preset of then
//! ([`Then`]). [`compare`] says what differs from the preset of today, so
//! nothing is sent on a changed machine until the person decided.

use flatcraft_device::gpgl::quantize::device_grid;
use flatcraft_device::{
    AxisMapping, Capabilities, KnifeCompensation, Media, PlotterProfile, Protocol,
};
use kurbo::Point;

use super::state::{Bounds, Then};

/// The refusal of a job made for another plotter than the machine is now.
pub const OTHER_PLOTTER: &str = "This machine is another plotter now, so this job does not fit it any more. Pick the job in the journal and press Use these settings to make it again for the plotter you have.";

/// The refusal when the machine's preset cannot be read.
pub const PRESET_UNREADABLE: &str = "FlatCraft cannot read this machine's plotter preset right now, so it cannot tell whether the job still fits. Nothing was sent. Open the Profiles window, look at the preset, then run the job again.";

/// [`PRESET_UNREADABLE`] before a step after the first.
pub const PRESET_UNREADABLE_LATER: &str = "FlatCraft cannot read this machine's plotter preset right now, so it cannot tell whether the rest of the job still fits. The steps before this one are done, nothing more was sent. Open the Profiles window, look at the preset, then run only the steps that are left.";

/// [`PRESET_UNREADABLE`] at a resume.
pub const PRESET_UNREADABLE_PAUSED: &str = "FlatCraft cannot read this machine's plotter preset right now, so it cannot tell whether the rest of the job still fits. The job stays paused and nothing more was sent. Open the Profiles window, look at the preset, then resume.";

/// [`OTHER_PLOTTER`] before a step after the first.
pub const OTHER_PLOTTER_LATER: &str = "This machine is another plotter now, so the rest of this job does not fit it any more. The steps before this one are done, nothing more was sent. Pick the job in the journal, press Use these settings and run only the steps that are left on the plotter you have.";

/// [`OTHER_PLOTTER`] at a resume.
pub const OTHER_PLOTTER_PAUSED: &str = "This machine is another plotter now, so the rest of this job does not fit it any more. The job stays paused and nothing more was sent. Give the machine its plotter preset back, then resume, or stop the job.";

/// [`mat_gone`] before a step after the first.
pub fn mat_gone_later(mat: &str) -> String {
    format!(
        "This machine has no {mat} any more, and this job was made for it. The steps before this one are done, nothing more was sent. Pick the job in the journal, press Use these settings and run only the steps that are left on a mat you have."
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

/// Why a job cannot go on the machine as it is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Misfit {
    Unreadable,
    OtherPlotter,
    /// The mat, by name.
    MatGone(String),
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
        }
    }
}

/// How far a job lands off before a line says so, in mm.
const OFF_FROM_MM: f64 = 0.1;

/// The lines of what differs for step `i`, or why it cannot run on this
/// machine at all: another plotter, or its mat is gone. `now` is the
/// machine's preset today, `mat_id` the job's mat and `bounds` the box of
/// what the step cuts. Presets are compared with presets; the step's own
/// medium serves only for how far the job lands off.
pub fn compare(
    then: &Then,
    now: &PlotterProfile,
    mat_id: &str,
    i: usize,
    bounds: Option<Bounds>,
) -> Result<Vec<String>, String> {
    differences(then, now, mat_id, i, bounds).map_err(|m| m.text(When::First))
}

/// [`compare`], with the refusal still without its words.
pub(super) fn differences(
    then: &Then,
    now: &PlotterProfile,
    mat_id: &str,
    i: usize,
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
        // They choose or limit the values of a new job; this one has its
        // values.
        material_machine: _,
        speed_range: _,
        force_range: _,
        passes_range: _,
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
    if (*grid, *calibrated) != (mat_was.grid, mat_was.calibrated) {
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

    let (words_was, words_now) = (
        compensation(was.knife_compensation),
        compensation(*knife_compensation),
    );
    if *knife_compensation != was.knife_compensation {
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
    if *blade_offset_mm != was.blade_offset_mm && !said {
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
/// has a line of its own; the pacing and the speed range are no part of
/// the bytes.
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
    use crate::roll::mirrors_on_roll;
    let b = bounds?;
    let step = then.media.get(i)?.as_ref()?;
    // A roll is mirrored across the length the job uses. A job that was
    // not mirrored does not know that length.
    if mirrors_on_roll(now, mat_now) && !mirrors_on_roll(&then.profile, mat_was) {
        return None;
    }
    let was = device_grid(&then.profile, step);
    let is = device_grid(now, &today(step, mat_was, mat_now));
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
fn today(step: &Media, mat_was: &Media, mat_now: &Media) -> Media {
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
