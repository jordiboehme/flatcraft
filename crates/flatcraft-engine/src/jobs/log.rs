//! The session log: the bytes every job sent and read, with a marker row
//! where a job starts and where it ends. It lives in memory only, for the
//! life of the process.

use std::collections::VecDeque;

use flatcraft_device::bytelog::{CAPACITY, LogEntry};

use super::state::JobId;
use crate::cutlog::JobEnd;
use crate::machines::MachineId;

/// Where a job starts or ends in the session log.
#[derive(Debug, Clone, PartialEq)]
pub struct JobMarker {
    pub edge: MarkerEdge,
    /// When, RFC 3339 UTC (`cutlog::now()`).
    pub at: String,
    pub job: JobId,
    /// The job's name, one line.
    pub name: String,
    /// 1-based step and step count; `None` for a job of one step.
    pub step: Option<(usize, usize)>,
    /// The machine's own name ("Cameo 2", "File Output").
    pub machine: String,
    /// The machine's id. Never shown and never written by an export; Part 4 Task 4 swaps the
    /// name for a placeholder through it, so a renamed machine's old name cannot leak.
    pub machine_id: MachineId,
    /// The plotter preset's maker and model, else its name ("Silhouette Cameo 2").
    pub plotter: String,
    /// The USB serial of the machine, if it has one. Shown in the window only.
    pub serial: Option<String>,
}

/// A start (of a job, or of one of its steps) or the end of a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerEdge {
    Start,
    End(MarkerEnd),
}

/// How a job ended, as its end marker says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerEnd {
    Done,
    Stopped,
    Failed,
    CancelledAtPlotter,
}

impl MarkerEnd {
    pub fn of(end: &JobEnd) -> Self {
        match end {
            JobEnd::Done => Self::Done,
            JobEnd::Stopped => Self::Stopped,
            JobEnd::Failed { .. } => Self::Failed,
            JobEnd::CancelledAtPlotter => Self::CancelledAtPlotter,
        }
    }

    /// The word a marker row shows.
    pub fn word(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
            Self::CancelledAtPlotter => "cancelled on the plotter",
        }
    }
}

/// One row of the session log.
#[derive(Debug, Clone, PartialEq)]
pub enum LogRow {
    /// Bytes sent or read, with the job they belong to (`None`: added by a
    /// test hook without a job) and the USB endpoint of their direction.
    Bytes {
        job: Option<JobId>,
        ep: u8,
        entry: LogEntry,
    },
    Marker(JobMarker),
}

/// The rows of the session log, oldest first. Keeps at most
/// [`CAPACITY`] rows; the oldest go first.
#[derive(Debug, Clone, Default)]
pub struct SessionLog {
    rows: VecDeque<LogRow>,
    /// Rows ever added.
    revision: u64,
}

impl SessionLog {
    /// Adds a row. When the log is full the oldest row is dropped.
    pub fn push(&mut self, row: LogRow) {
        if self.rows.len() == CAPACITY {
            self.rows.pop_front();
        }
        self.rows.push_back(row);
        self.revision += 1;
    }

    /// Counts the rows ever added. It changes with every row, also when a
    /// full log drops its oldest one.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Each kept row with its sequence number: the n-th row ever added has seq n (from 0).
    pub fn rows(&self) -> impl Iterator<Item = (u64, &LogRow)> {
        let first = self.revision - self.rows.len() as u64;
        (first..).zip(self.rows.iter())
    }

    /// Only the byte entries, oldest first.
    pub fn byte_entries(&self) -> impl Iterator<Item = &LogEntry> {
        self.rows.iter().filter_map(|r| match r {
            LogRow::Bytes { entry, .. } => Some(entry),
            LogRow::Marker(_) => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use flatcraft_device::bytelog::Dir;

    use super::*;

    fn bytes(job: Option<JobId>) -> LogRow {
        LogRow::Bytes {
            job,
            ep: 0x01,
            entry: LogEntry {
                t_ms: 0,
                dir: Dir::Out,
                bytes: b"H".to_vec(),
            },
        }
    }

    #[test]
    fn seq_counts_every_row_ever_added() {
        let mut log = SessionLog::default();
        for _ in 0..CAPACITY + 3 {
            log.push(bytes(None));
        }
        assert_eq!(log.rows().next().unwrap().0, 3);
        assert_eq!(log.revision(), CAPACITY as u64 + 3);
        assert_eq!(log.len(), CAPACITY);
        assert_eq!(log.rows().last().unwrap().0, CAPACITY as u64 + 2);
    }

    #[test]
    fn rows_keep_their_job_when_the_start_marker_is_gone() {
        let mut log = SessionLog::default();
        log.push(LogRow::Marker(JobMarker {
            edge: MarkerEdge::Start,
            at: "2026-12-18T10:00:00Z".into(),
            job: JobId(7),
            name: "square".into(),
            step: None,
            machine: "Cameo 2".into(),
            machine_id: MachineId("m1".into()),
            plotter: "Silhouette Cameo 2".into(),
            serial: None,
        }));
        for _ in 0..CAPACITY {
            log.push(bytes(Some(JobId(7))));
        }
        assert_eq!(log.len(), CAPACITY);
        for (_, row) in log.rows() {
            match row {
                LogRow::Bytes { job, .. } => assert_eq!(*job, Some(JobId(7))),
                LogRow::Marker(_) => panic!("the start marker is dropped"),
            }
        }
    }

    #[test]
    fn marker_end_of_job_end() {
        assert_eq!(MarkerEnd::of(&JobEnd::Done), MarkerEnd::Done);
        assert_eq!(MarkerEnd::of(&JobEnd::Stopped), MarkerEnd::Stopped);
        assert_eq!(
            MarkerEnd::of(&JobEnd::Failed {
                reason: "unplugged".into()
            }),
            MarkerEnd::Failed
        );
        assert_eq!(
            MarkerEnd::of(&JobEnd::CancelledAtPlotter),
            MarkerEnd::CancelledAtPlotter
        );
        assert_eq!(
            MarkerEnd::CancelledAtPlotter.word(),
            "cancelled on the plotter"
        );
    }
}
