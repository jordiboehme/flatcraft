//! The test transport: pretends to cut. It writes nothing and runs for the
//! job's estimated time, one toolpath at a time, so queue, progress, Pause,
//! Resume and Stop can be used and tested without a machine.

use super::{Checkpoint, RunControl, SendReport, Transport, TransportError, split_commands};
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

/// Longest stretch slept without a checkpoint, so Pause and Stop answer
/// within this time.
const SLICE_S: f64 = 0.2;

/// Integers of `M<y>,<x>` or `D<y>,<x>,...` argument text, exactly: signs,
/// digits and commas only, an even count. `None` for anything else.
fn point_args(rest: &[u8]) -> Option<Vec<f64>> {
    if rest.is_empty()
        || !rest
            .iter()
            .all(|b| b.is_ascii_digit() || matches!(b, b',' | b'-'))
    {
        return None;
    }
    let text = std::str::from_utf8(rest).ok()?;
    let nums: Option<Vec<f64>> = text
        .split(',')
        .map(|n| n.parse::<i64>().ok().map(|v| v as f64))
        .collect();
    nums.filter(|n| n.len() % 2 == 0)
}

/// The length of every toolpath in device units. The job is split at each
/// move `M` (pen up); the draws `D` after it are summed. Commands are
/// matched exactly, so any other command adds no length and starts no path.
fn path_lengths(job: &CheckedJob) -> Vec<f64> {
    let mut lengths: Vec<f64> = Vec::new();
    let mut last: Option<(f64, f64)> = None;
    for cmd in split_commands(&job.bytes) {
        let Some(body) = cmd.strip_suffix(&[0x03]) else {
            continue;
        };
        let Some((&kind, rest)) = body.split_first() else {
            continue;
        };
        let Some(nums) = point_args(rest) else {
            continue;
        };
        match kind {
            b'M' if nums.len() == 2 => {
                lengths.push(0.0);
                last = Some((nums[0], nums[1]));
            }
            b'D' => {
                if let Some(total) = lengths.last_mut() {
                    for p in nums.as_chunks::<2>().0 {
                        if let Some((y, x)) = last {
                            *total += (p[0] - y).hypot(p[1] - x);
                        }
                        last = Some((p[0], p[1]));
                    }
                }
            }
            _ => {}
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
            let secs = (self.estimate_s * share).max(0.0);
            let slices = ((secs / SLICE_S).ceil() as usize).max(1);
            let slice_s = secs / slices as f64;
            for k in 1..=slices {
                if k > 1 && ctl.checkpoint() == Checkpoint::Stop {
                    return Err(TransportError::Stopped);
                }
                self.clock.sleep(slice_s);
                let at = done + share * k as f64 / slices as f64;
                ctl.progress(if i + 1 == n && k == slices {
                    1.0
                } else {
                    at.min(1.0)
                });
            }
            done += share;
        }
        if n == 0 {
            ctl.progress(1.0);
        }
        Ok(SendReport {
            files: vec![],
            bytes_sent: 0,
            end_confirmed: true,
        })
    }
}
