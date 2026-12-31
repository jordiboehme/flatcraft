//! Transports deliver an emitted job to a plotter or to files.

pub mod file;
pub mod machine;
pub mod test_machine;

use std::path::PathBuf;

use thiserror::Error;

use crate::bytelog::ByteLog;
use crate::driver::EndWatch;
use crate::gpgl::{CheckedJob, SafetyError};

pub use file::FileTransport;
pub use machine::MachineTransport;
pub use test_machine::{Clock, RealClock, TestTransport};

/// Why a plotter connection does not take an HPGL job: it is not one of the
/// printer-class cutters FlatCraft has presets for.
pub const HPGL_NOT_OVER_USB: &str =
    "FlatCraft sends HPGL over USB only to the printer-class cutters it has presets for.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendReport {
    /// Files written, if the transport writes files.
    pub files: Vec<PathBuf>,
    /// Job bytes that went out. Status questions do not count.
    pub bytes_sent: usize,
    /// Whether the plotter said it was ready again after the job ended.
    /// When `false`, the knife may still move: FlatCraft asks the person
    /// whether the machine has stopped before it sends the next job.
    /// Transports that do not drive a plotter set `true`.
    pub end_confirmed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TransportError {
    #[error("the job failed the safety check, so nothing was sent: {0}")]
    Unsafe(SafetyError),
    #[error("{0}")]
    Io(String),
    #[error("{0}")]
    NotAvailable(String),
    /// The person stopped the job, and the plotter may hold part of it
    /// (or a transport that cannot tell): FlatCraft keeps it marked as
    /// needing a reset.
    #[error("The job was stopped.")]
    Stopped,
    /// The person stopped the job before any of it left, and nothing that
    /// could stay in the plotter was sent (the driver's `needs_reset()` is
    /// false): a plain stop, no reset is needed.
    #[error("The job was stopped.")]
    StoppedNothingSent,
    /// Cameo 1/2: the person stopped the job after job bytes went out, every
    /// write whole, before the write with `H`. The plotter holds part of the
    /// job: Eject, not a reset (driving.md section 8).
    #[error("The job was stopped.")]
    StoppedBeforeHome,
    /// Cameo 1/2: the whole job went out, and the plotter said it was
    /// cancelled on its touchscreen (driving.md section 7). Eject before the
    /// next job.
    #[error("The job was cancelled on the plotter.")]
    CancelledAtPlotter,
    /// The plotter may hold part of what was sent (job bytes, or a part of a
    /// status question), so nothing more may go to it until it was turned
    /// off and on. The text says why, as whole sentences that end with a
    /// period; the shown message adds what to do.
    #[error(
        "{0} The plotter may hold part of what was sent, so turn it off and on before you send anything else."
    )]
    NeedsReset(String),
    /// Cameo 1/2: the job ended part way after job bytes went out, every
    /// write whole (driving.md section 8). The plotter holds part of the job,
    /// so the person presses Eject and loads the mat again; no reset is
    /// needed. The text says why, as whole sentences that end with a period;
    /// the shown message adds what to do.
    #[error(
        "{0} The plotter has part of the job, so press Eject on the plotter and load the mat again before you send anything else."
    )]
    NeedsEject(String),
    /// The plotter did not take the job, and nothing that could stay in the
    /// plotter was sent: no job byte, and no part of a status question. The
    /// text is for the person.
    #[error("{0}")]
    Refused(String),
}

/// What a transport does at a checkpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checkpoint {
    Go,
    Stop,
}

/// How a running send reports progress and is paused or stopped. A transport
/// calls [`RunControl::checkpoint`] between units of work, at points where
/// stopping is safe.
pub trait RunControl {
    /// Reports the share of the job done so far, from 0 to 1.
    fn progress(&mut self, done: f64);
    /// Blocks while the job is paused; returns `Stop` when it was stopped.
    fn checkpoint(&mut self) -> Checkpoint;
    /// Called once per job, right before its first byte goes to a plotter:
    /// from here on something may be cut. The job waits until it returns. No
    /// default: a control around another one has to pass it on, or a crash in
    /// the middle of the cut leaves no trace of it.
    fn begins(&mut self);
    /// What the plotter does while the transport watches the end of a job
    /// after `H`. Called once each time it changes.
    fn watching(&mut self, _w: EndWatch) {}
}

/// A control that never pauses or stops and ignores progress.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoControl;

impl RunControl for NoControl {
    fn progress(&mut self, _done: f64) {}

    fn checkpoint(&mut self) -> Checkpoint {
        Checkpoint::Go
    }

    fn begins(&mut self) {}
}

pub trait Transport {
    /// Sends a complete job. Only a [`CheckedJob`] can be sent, so every
    /// job passed the safety check of its language before its first byte leaves.
    fn send_job(
        &mut self,
        job: &CheckedJob,
        name: &str,
        log: &mut ByteLog,
        ctl: &mut dyn RunControl,
    ) -> Result<SendReport, TransportError>;
}

/// Splits checked GPGL job bytes into commands: `ESC` plus one byte, or the bytes
/// up to and including ETX. Trailing bytes without ETX form a last piece.
pub fn split_commands(bytes: &[u8]) -> Vec<&[u8]> {
    const ESC: u8 = 0x1b;
    const ETX: u8 = 0x03;
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let end = if bytes[i] == ESC {
            (i + 2).min(bytes.len())
        } else {
            bytes[i..]
                .iter()
                .position(|&b| b == ETX)
                .map_or(bytes.len(), |p| i + p + 1)
        };
        out.push(&bytes[i..end]);
        i = end;
    }
    out
}
