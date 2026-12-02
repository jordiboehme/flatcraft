//! The test transport: pretends to cut. It writes nothing and runs for the
//! job's estimated time, one toolpath at a time, so queue, progress, Pause,
//! Resume and Stop can be used and tested without a machine.

use super::{Checkpoint, RunControl, SendReport, Transport, TransportError};
use crate::bytelog::ByteLog;
use crate::gpgl::CheckedJob;

/// Where a transport waits. The test transport sleeps through it, so tests
/// give it a clock that only counts.
pub trait Clock: Send {
    fn sleep(&mut self, secs: f64);
}

/// The wall clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct RealClock;

impl Clock for RealClock {
    fn sleep(&mut self, secs: f64) {
        if secs.is_finite() && secs > 0.0 {
            std::thread::sleep(std::time::Duration::from_secs_f64(secs));
        }
    }
}

/// Runs a job for `estimate_s` seconds without writing anything.
pub struct TestTransport {
    estimate_s: f64,
    clock: Box<dyn Clock>,
}

impl TestTransport {
    pub fn new(estimate_s: f64, clock: Box<dyn Clock>) -> Self {
        Self { estimate_s, clock }
    }
}

/// The length of every toolpath in device units: the listing is split at
/// each move (`M`, pen up) and the moves and draws after it are summed.
fn path_lengths(job: &CheckedJob) -> Vec<f64> {
    let mut lengths: Vec<f64> = Vec::new();
    let mut last: Option<(f64, f64)> = None;
    for line in &job.listing {
        let cmd = line.command.as_str();
        let Some(kind @ ('M' | 'D')) = cmd.chars().next() else {
            continue;
        };
        let nums: Vec<f64> = cmd[1..]
            .split(',')
            .filter_map(|n| n.trim().parse().ok())
            .collect();
        if kind == 'M' {
            lengths.push(0.0);
            last = nums.get(..2).map(|p| (p[0], p[1]));
        } else if let Some(total) = lengths.last_mut() {
            for p in nums.as_chunks::<2>().0 {
                if let Some((y, x)) = last {
                    *total += (p[0] - y).hypot(p[1] - x);
                }
                last = Some((p[0], p[1]));
            }
        }
    }
    lengths
}

impl Transport for TestTransport {
    fn send_job(
        &mut self,
        job: &CheckedJob,
        _name: &str,
        _log: &mut ByteLog,
        ctl: &mut dyn RunControl,
    ) -> Result<SendReport, TransportError> {
        let lengths = path_lengths(job);
        let total: f64 = lengths.iter().sum();
        let n = lengths.len();
        let mut done = 0.0;
        for (i, len) in lengths.iter().enumerate() {
            if ctl.checkpoint() == Checkpoint::Stop {
                return Err(TransportError::Stopped);
            }
            let share = if total > 0.0 {
                len / total
            } else {
                1.0 / n as f64
            };
            self.clock.sleep(self.estimate_s * share);
            done += share;
            ctl.progress(if i + 1 == n { 1.0 } else { done.min(1.0) });
        }
        if n == 0 {
            ctl.progress(1.0);
        }
        Ok(SendReport {
            files: vec![],
            bytes_sent: 0,
        })
    }
}
