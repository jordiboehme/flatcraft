//! Jobs in any plotter language: the paths to cut, the emitted bytes and the
//! checked job that transports take.

use kurbo::Point;

use crate::facts::JobFacts;
use crate::gpgl::{EmitError, SafetyError};
use crate::profile::{JobLanguage, KnifeCompensation};

/// One path to cut, in app millimetres (origin = the 0,0 of the grid printed on the mat).
#[derive(Debug, Clone, PartialEq)]
pub struct EmitPath {
    pub points: Vec<Point>,
    /// Shown in the listing, for example "object 3 'star', path 2, pass 1".
    pub note: String,
    /// The speed of the move to each point; empty: the job's speed. No cut leads to the first
    /// point, so its value is that of the move after it.
    pub speeds: Vec<u16>,
}

impl EmitPath {
    /// Checks [`EmitPath::speeds`] for a job at the speed `set` on a machine whose slowest
    /// speed is `min`. Only host compensation may have any: with the machine's own, a speed
    /// change inside a run sends the head to the left edge in the middle of the cut (gpgl.md
    /// sections 7 and 9).
    pub(crate) fn check_speeds(
        &self,
        k: KnifeCompensation,
        min: u16,
        set: u16,
    ) -> Result<(), EmitError> {
        if self.speeds.is_empty() {
            return Ok(());
        }
        let note = &self.note;
        let refuse = |reason| Err(EmitError::SpeedInPath { reason });
        if !matches!(k, KnifeCompensation::Host { .. }) {
            return refuse(format!(
                "{note} has speeds of its own, and that needs Host knife compensation"
            ));
        }
        let (points, speeds) = (self.points.len(), self.speeds.len());
        if points != speeds {
            return refuse(format!(
                "{note} has {points} points but a list of {speeds} for the speeds"
            ));
        }
        if let Some(v) = self.speeds.iter().find(|v| **v > set) {
            return refuse(format!(
                "speed {v} in {note} is above the job's speed {set}"
            ));
        }
        if let Some(v) = self.speeds.iter().find(|v| **v < min) {
            return refuse(format!(
                "speed {v} in {note} is below the slowest speed {min}"
            ));
        }
        Ok(())
    }

    /// The device points of this path, `points` (one per point, in order), each with the speed
    /// of the move to it. A point equal to the one before it is left out, and its speed with it.
    pub(crate) fn with_speeds<P: PartialEq>(&self, points: Vec<P>, set: u16) -> Vec<(P, u16)> {
        let speeds = self.speeds.iter().copied().chain(std::iter::repeat(set));
        let mut out: Vec<(P, u16)> = points.into_iter().zip(speeds).collect();
        out.dedup_by(|next, kept| next.0 == kept.0);
        out
    }
}

/// The stretches of `moves` at one speed, in order: the speed and the points it leads to.
pub(crate) fn at_one_speed<P: Copy>(moves: &[(P, u16)]) -> impl Iterator<Item = (u16, Vec<P>)> {
    moves
        .chunk_by(|a, b| a.1 == b.1)
        .map(|c| (c[0].1, c.iter().map(|m| m.0).collect()))
}

/// What the points of the paths are, so the emitter can refuse to compensate
/// the blade offset twice (gpgl.md section 9).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GeometryKind {
    /// The blade tip's own path. Needs a firmware or "none" profile: the
    /// firmware (or nobody) handles the offset.
    Tip,
    /// The knife holder's axis path, already compensated by FlatCraft for a
    /// blade that trails by `offset_mm`. Needs a host profile with that offset.
    HostAxis { offset_mm: f64 },
    /// A host calibration pattern (an offset test series): compensated with
    /// several offsets on purpose. Needs a host profile.
    HostCalibration,
}

impl GeometryKind {
    /// The words for an error message.
    pub fn describe(self) -> &'static str {
        match self {
            GeometryKind::Tip => "plain tip paths",
            GeometryKind::HostAxis { .. } => "host-compensated paths",
            GeometryKind::HostCalibration => "a host calibration pattern",
        }
    }
}

/// Where a completely sent job leaves the tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum JobEnd {
    /// Back at the origin: `PU0,0;` in HPGL, `H` in GPGL.
    #[default]
    Origin,
    /// On a roll the furthest feed any cut reached, the carriage at 0 (hpgl.md section 5, gpgl.md
    /// section 9, "The end of a job on a roll"). On a mat the emitters go back to the origin all
    /// the same.
    BehindLastCut,
}

/// One command of the job in readable form: ESC shown as `<ESC>`, no ETX.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListingLine {
    pub command: String,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmittedJob {
    pub bytes: Vec<u8>,
    pub listing: Vec<ListingLine>,
    /// The indexes into the given paths of the paths that were left out,
    /// in order: paths with fewer than 2 points, and paths whose points all
    /// round to one device point (gpgl.md section 9).
    pub collapsed: Vec<usize>,
    /// The language (and its dialect or variant) the bytes were written in;
    /// the safety check uses its allowlist.
    pub language: JobLanguage,
}

/// A job that passed the safety check of its language. [`CheckedJob::check`]
/// is the only way to build one, and [`crate::transport::Transport::send_job`]
/// takes only this type, so no transport can skip the safety check.
///
/// ```compile_fail
/// use flatcraft_device::gpgl::{CheckedJob, EmittedJob};
/// use flatcraft_device::{GpglDialect, JobLanguage};
/// let job = EmittedJob { bytes: b"FB1\x03H\x03".to_vec(), listing: vec![], collapsed: vec![], language: JobLanguage::Gpgl(GpglDialect::Cameo12) };
/// let _ = CheckedJob(job);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedJob(EmittedJob);

impl CheckedJob {
    /// Runs the check of the job's language on its bytes:
    /// [`crate::gpgl::check_safe_for`] for GPGL, [`crate::hpgl::check_safe`] for HPGL.
    pub fn check(job: EmittedJob) -> Result<Self, SafetyError> {
        match job.language {
            JobLanguage::Gpgl(d) => crate::gpgl::check_safe_for(&job.bytes, d)?,
            JobLanguage::Hpgl(v) => crate::hpgl::check_safe(&job.bytes, v)?,
        }
        Ok(Self(job))
    }

    /// The language the job was checked for.
    pub fn language(&self) -> JobLanguage {
        self.0.language
    }

    /// Extent, drawn length, speed and force, read back from the bytes.
    ///
    /// The box holds every move and draw except the end of the job (`H`, the closing `PU0,0`, or
    /// the stop behind the last cut of a roll).
    ///
    /// `None` when the job moves nowhere, and also when the bytes do not say for sure what it
    /// does. For GPGL that is:
    ///
    /// - `ESC 0x04`, `FN0`, `TB50,0`, `\0,0`, `Z`, or on Cameo3+ and Cameo4+ `TG`, is missing
    ///   or comes after the first `M`
    /// - a work area corner other than `\0,0`, or landscape (`TB50,1`), anywhere
    /// - two `Z` or two `TG` that differ
    /// - a `D` with no `M` before it, or after an `H` in the middle of the job without a new `M`
    /// - a `D` before the first speed, force or `FC`
    /// - an `FC` with another value after the first `D`
    ///
    /// In both languages it is also a stop behind the last cut that is not at the carriage 0 or not
    /// inside the feed of the box, a command that the reader does not know, or a number that
    /// does not fit; the safety check lets neither through. FlatCraft emits none of these.
    /// Never send a stored job that has no facts.
    ///
    /// `swap_xy` is the HPGL preset's; GPGL ignores it.
    pub fn facts(&self, swap_xy: bool) -> Option<JobFacts> {
        crate::facts::read(&self.0.bytes, self.0.language, swap_xy)
    }
}

/// Read access only: the bytes cannot change after the check.
impl std::ops::Deref for CheckedJob {
    type Target = EmittedJob;

    fn deref(&self) -> &EmittedJob {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::{GpglDialect, HpglVariant};

    fn job(bytes: &[u8], language: JobLanguage) -> EmittedJob {
        EmittedJob {
            bytes: bytes.to_vec(),
            listing: vec![],
            collapsed: vec![],
            language,
        }
    }

    #[test]
    fn check_uses_the_rules_of_the_language() {
        let hpgl = JobLanguage::Hpgl(HpglVariant::Plain);
        let gpgl = JobLanguage::Gpgl(GpglDialect::Cameo12);
        let h = CheckedJob::check(job(b"IN;PU0,0; ", hpgl)).unwrap();
        assert_eq!(h.language(), hpgl);
        assert!(CheckedJob::check(job(b"IN;PU0,0; ", gpgl)).is_err());
        let g = CheckedJob::check(job(b"\x1b\x04H\x03", gpgl)).unwrap();
        assert_eq!(g.language(), gpgl);
        assert!(CheckedJob::check(job(b"\x1b\x04H\x03", hpgl)).is_err());
    }
}
