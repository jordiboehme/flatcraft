//! Transports deliver an emitted job to a plotter or to files.

pub mod file;
pub mod machine;
pub mod test_machine;

use std::path::PathBuf;

use thiserror::Error;

use crate::bytelog::ByteLog;
use crate::gpgl::{CheckedJob, SafetyError};

pub use file::FileTransport;
pub use machine::MachineTransport;
pub use test_machine::{Clock, RealClock, TestTransport};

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
    #[error("The job was stopped.")]
    Stopped,
    /// Part of the job may have reached the plotter, so nothing more may be
    /// sent to it until it was turned off and on.
    #[error(
        "{0} Part of the job may have reached the plotter, so turn the plotter off and on before you send anything else."
    )]
    NeedsReset(String),
    /// The plotter could not take the job; nothing of the job was sent.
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
}

/// A control that never pauses or stops and ignores progress.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoControl;

impl RunControl for NoControl {
    fn progress(&mut self, _done: f64) {}

    fn checkpoint(&mut self) -> Checkpoint {
        Checkpoint::Go
    }
}

pub trait Transport {
    /// Sends a complete job. Only a [`CheckedJob`] can be sent, so every
    /// job passed `check_safe` before its first byte leaves.
    fn send_job(
        &mut self,
        job: &CheckedJob,
        name: &str,
        log: &mut ByteLog,
        ctl: &mut dyn RunControl,
    ) -> Result<SendReport, TransportError>;
}

/// Splits checked job bytes into commands: `ESC` plus one byte, or the bytes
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
