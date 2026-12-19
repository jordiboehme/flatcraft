//! The send-only HPGL driver for cutters over USB printer class.
//!
//! Clean-room: written only from `docs/protocol/driving-hpgl.md`. Section
//! numbers below are that document's.

use std::time::Duration;

use crate::gpgl::CheckedJob;
use crate::link::LinkError;
use crate::profile::{HpglPacing, JobLanguage};

use super::{Driver, DriverConfig, EndWatch, Refusal, Step};

/// One job's send-only state machine. It never asks the cutter anything,
/// whatever the link could do (section 2).
struct HpglDriver {
    /// The job cut into writes (section 3).
    chunks: Vec<Vec<u8>>,
    /// The wait after every write but the last; `None` when `pause_ms` is 0.
    pause: Option<Duration>,
    /// The next chunk to hand out.
    pos: usize,
    job_len: usize,
    bytes_out: usize,
    /// A `Wait` comes before the next write.
    wait_due: bool,
    /// A `Write` was handed out and its outcome is not known yet.
    write_open: bool,
    /// The length of the open write: a failure with `NothingSent`, `Busy`
    /// or `Denied` takes it back from `bytes_out` (section 5).
    open_len: usize,
    /// A `stop()` came while a write was open; it waits for the outcome
    /// (section 2).
    stop_held: bool,
    /// A write failed with an error that may have sent bytes (section 5, rule 1).
    failed_may_have_sent: bool,
    /// The end, for good (section 4).
    ended: Option<Step>,
}

impl HpglDriver {
    fn new(job: &[u8], pacing: HpglPacing, cfg: DriverConfig) -> Self {
        // Section 3. A link that says 0 still gets one byte a write, so a
        // chunk is never empty.
        let limit = usize::from(pacing.max_write).min(cfg.max_write).max(1);
        // `cfg.can_read` is ignored on purpose (section 1).
        HpglDriver {
            chunks: job.chunks(limit).map(<[u8]>::to_vec).collect(),
            pause: (pacing.pause_ms > 0).then(|| Duration::from_millis(pacing.pause_ms.into())),
            pos: 0,
            job_len: job.len(),
            bytes_out: 0,
            wait_due: false,
            write_open: false,
            open_len: 0,
            stop_held: false,
            failed_may_have_sent: false,
            ended: None,
        }
    }

    /// Section 5: a stop, once no write is open. After the last write went
    /// out whole it is `Done` (section 4).
    fn apply_stop(&mut self) {
        if self.ended.is_none() {
            self.ended = Some(if self.pos == self.chunks.len() {
                Step::Done
            } else {
                Step::Refused(Refusal::Stopped)
            });
        }
    }
}

impl Driver for HpglDriver {
    fn next(&mut self) -> Step {
        if let Some(end) = &self.ended {
            return end.clone();
        }
        // A next() means the open write, if any, went out whole.
        if std::mem::take(&mut self.write_open) {
            self.open_len = 0;
            if std::mem::take(&mut self.stop_held) {
                self.apply_stop();
                return self.next();
            }
        }
        if std::mem::take(&mut self.wait_due)
            && let Some(pause) = self.pause
        {
            return Step::Wait(pause);
        }
        let Some(chunk) = self.chunks.get(self.pos).cloned() else {
            // The write with the last byte went out whole (section 4). An
            // empty job would end here on the first `next()`, with no write
            // at all; it never reaches the driver, as `CheckedJob::check`
            // refuses it (every form starts with `IN;`).
            self.ended = Some(Step::Done);
            return Step::Done;
        };
        self.pos += 1;
        self.bytes_out += chunk.len();
        self.open_len = chunk.len();
        self.write_open = true;
        self.wait_due = self.pause.is_some() && self.pos < self.chunks.len();
        Step::Write(chunk)
    }

    /// No question is ever asked, so a reply is ignored (section 2).
    fn reply(&mut self, _text: &str) {}

    fn link_failed(&mut self, e: &LinkError) {
        if self.ended.is_some() {
            return;
        }
        let nothing_left = matches!(
            e,
            LinkError::NothingSent(_) | LinkError::Busy(_) | LinkError::Denied(_)
        );
        if nothing_left {
            // No byte of the open write left (section 5).
            self.bytes_out -= self.open_len;
        } else {
            self.failed_may_have_sent = true;
        }
        self.open_len = 0;
        self.write_open = false;
        // A write that fails after a Stop was pressed is a failure (section 2).
        self.stop_held = false;
        self.ended = Some(Step::Refused(Refusal::Failed(e.to_string())));
    }

    fn stop(&mut self) {
        if self.ended.is_some() {
            return;
        }
        if self.write_open {
            self.stop_held = true;
        } else {
            self.apply_stop();
        }
    }

    fn progress(&self) -> f64 {
        if self.job_len == 0 {
            return 0.0;
        }
        self.bytes_out as f64 / self.job_len as f64
    }

    fn bytes_out(&self) -> usize {
        self.bytes_out
    }

    /// Send-only: FlatCraft never knows when the cut ends (section 4).
    fn end_confirmed(&self) -> bool {
        false
    }

    /// Section 5: after `Stopped` or `Failed`, when a write may have sent
    /// bytes or job bytes went out.
    fn needs_reset(&self) -> bool {
        matches!(
            self.ended,
            Some(Step::Refused(Refusal::Failed(_) | Refusal::Stopped))
        ) && (self.failed_may_have_sent || self.bytes_out > 0)
    }

    /// HPGL has no Eject mark (section 4).
    fn needs_eject(&self) -> bool {
        false
    }

    /// HPGL has no watch after the end (section 4).
    fn end_watch(&self) -> Option<EndWatch> {
        None
    }
}

/// A driver for one checked HPGL job (driving-hpgl.md). It writes the job in
/// chunks of `min(pacing.max_write, cfg.max_write)` bytes with
/// `pacing.pause_ms` between them, and never reads, also when `cfg.can_read`
/// is true.
pub fn hpgl_driver(job: &CheckedJob, pacing: HpglPacing, cfg: DriverConfig) -> Box<dyn Driver> {
    debug_assert!(matches!(job.language(), JobLanguage::Hpgl(_)));
    Box::new(HpglDriver::new(&job.bytes, pacing, cfg))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::driver::Refusal;
    use crate::gpgl::EmittedJob;
    use crate::profile::{HpglVariant, JobLanguage};

    /// The Jinka golden of hpgl.md section 7 (93 bytes).
    const JINKA: &[u8] = b"IN;PU700,1300;PD1900,1300;PD1900,1900;PD701,1900;PD700,1300;PU2300,700;PD3500,700;PU0,0;PG;\r\n";

    fn job() -> CheckedJob {
        CheckedJob::check(EmittedJob {
            bytes: JINKA.to_vec(),
            listing: vec![],
            collapsed: vec![],
            language: JobLanguage::Hpgl(HpglVariant::JinkaPage),
        })
        .unwrap()
    }

    fn driver(max_write: u16, pause_ms: u16, can_read: bool) -> Box<dyn Driver> {
        hpgl_driver(
            &job(),
            HpglPacing {
                max_write,
                pause_ms,
            },
            DriverConfig {
                can_read,
                max_write: 4096,
            },
        )
    }

    /// Runs the driver to its end with every write going out whole; returns
    /// every step, the end included.
    fn run_clean(d: &mut dyn Driver) -> Vec<Step> {
        let mut steps = Vec::new();
        for _ in 0..1000 {
            let step = d.next();
            assert!(!d.needs_eject());
            assert_eq!(d.end_watch(), None);
            let end = matches!(step, Step::Done | Step::Refused(_));
            steps.push(step);
            if end {
                return steps;
            }
        }
        panic!("no end");
    }

    #[test]
    fn never_asks_status() {
        for can_read in [true, false] {
            for (max_write, pause_ms) in [(64, 0), (16, 10), (1, 1), (4096, 0)] {
                let mut d = driver(max_write, pause_ms, can_read);
                let steps = run_clean(d.as_mut());
                assert!(
                    !steps.contains(&Step::AskStatus),
                    "{can_read} {max_write}: {steps:?}"
                );
                assert_eq!(steps.last(), Some(&Step::Done));
                let written: Vec<u8> = steps
                    .iter()
                    .filter_map(|s| match s {
                        Step::Write(b) => Some(b.clone()),
                        _ => None,
                    })
                    .flatten()
                    .collect();
                assert_eq!(written, JINKA);
                assert!(!d.end_confirmed());
                assert_eq!(d.progress(), 1.0);
                // A reply is never asked for and changes nothing.
                d.reply("0");
                assert_eq!(d.next(), Step::Done);
                assert!(!d.end_confirmed());
            }
        }
    }

    #[test]
    fn pacing_cuts_the_job_and_waits_between_writes_only() {
        let mut d = driver(16, 10, true);
        let steps = run_clean(d.as_mut());
        let mut want = Vec::new();
        let chunks: Vec<&[u8]> = JINKA.chunks(16).collect();
        for (i, c) in chunks.iter().enumerate() {
            want.push(Step::Write(c.to_vec()));
            if i + 1 < chunks.len() {
                want.push(Step::Wait(Duration::from_millis(10)));
            }
        }
        want.push(Step::Done);
        assert_eq!(steps, want);
        // The link's limit wins when it is lower than the preset's.
        let mut d = hpgl_driver(
            &job(),
            HpglPacing {
                max_write: 64,
                pause_ms: 0,
            },
            DriverConfig {
                can_read: false,
                max_write: 31,
            },
        );
        let steps = run_clean(d.as_mut());
        assert_eq!(
            steps,
            vec![
                Step::Write(JINKA[..31].to_vec()),
                Step::Write(JINKA[31..62].to_vec()),
                Step::Write(JINKA[62..].to_vec()),
                Step::Done,
            ]
        );
    }

    #[test]
    fn needs_eject_and_end_watch_are_always_off() {
        let check = |d: &dyn Driver| {
            assert!(!d.needs_eject());
            assert_eq!(d.end_watch(), None);
        };
        // Done.
        let mut d = driver(16, 10, true);
        run_clean(d.as_mut());
        check(d.as_ref());
        // Stopped after job bytes.
        let mut d = driver(16, 10, true);
        assert!(matches!(d.next(), Step::Write(_)));
        check(d.as_ref());
        d.stop();
        check(d.as_ref());
        assert_eq!(d.next(), Step::Refused(Refusal::Stopped));
        assert!(d.needs_reset());
        check(d.as_ref());
        // Failed after job bytes, with a write that went out whole first.
        for e in [
            LinkError::NothingSent("x".into()),
            LinkError::Busy("x".into()),
            LinkError::Denied("x".into()),
            LinkError::Gone,
            LinkError::Timeout,
            LinkError::MaybePartial("x".into()),
        ] {
            let mut d = driver(16, 0, true);
            assert!(matches!(d.next(), Step::Write(_)));
            assert!(matches!(d.next(), Step::Write(_)));
            d.link_failed(&e);
            check(d.as_ref());
            assert!(matches!(d.next(), Step::Refused(Refusal::Failed(_))));
            assert!(d.needs_reset(), "{e:?}");
            // Section 5: rule 2 holds after a taken-back write too.
            let taken_back = matches!(
                e,
                LinkError::NothingSent(_) | LinkError::Busy(_) | LinkError::Denied(_)
            );
            assert_eq!(d.bytes_out(), if taken_back { 16 } else { 32 }, "{e:?}");
            check(d.as_ref());
        }
    }

    #[test]
    fn the_first_end_wins() {
        // Done: a later stop or failure changes nothing.
        let mut d = driver(64, 0, true);
        run_clean(d.as_mut());
        d.stop();
        d.link_failed(&LinkError::Gone);
        for _ in 0..5 {
            assert_eq!(d.next(), Step::Done);
        }
        assert!(!d.needs_reset());
        // A stop held over the last write: Done once that write went out whole.
        let mut d = driver(64, 0, true);
        assert!(matches!(d.next(), Step::Write(_)));
        assert!(matches!(d.next(), Step::Write(_)));
        d.stop();
        assert_eq!(d.next(), Step::Done);
        d.link_failed(&LinkError::Gone);
        assert_eq!(d.next(), Step::Done);
        assert!(!d.needs_reset());
        // A plain stop before the first byte: no reset, and a failure after it
        // changes nothing.
        let mut d = driver(64, 0, true);
        d.stop();
        d.link_failed(&LinkError::Gone);
        for _ in 0..5 {
            assert_eq!(d.next(), Step::Refused(Refusal::Stopped));
        }
        assert_eq!(d.bytes_out(), 0);
        assert!(!d.needs_reset());
        // Failed with nothing sent: a stop after it keeps the plain refusal.
        let mut d = driver(64, 0, true);
        assert!(matches!(d.next(), Step::Write(_)));
        d.link_failed(&LinkError::Busy("busy".into()));
        d.stop();
        d.link_failed(&LinkError::Gone);
        for _ in 0..5 {
            assert_eq!(
                d.next(),
                Step::Refused(Refusal::Failed(LinkError::Busy("busy".into()).to_string()))
            );
        }
        assert_eq!(d.bytes_out(), 0);
        assert!(!d.needs_reset());
    }

    #[test]
    fn a_failed_write_after_a_held_stop_is_a_failure() {
        let mut d = driver(64, 0, true);
        assert!(matches!(d.next(), Step::Write(_)));
        d.stop();
        d.link_failed(&LinkError::Gone);
        assert!(matches!(d.next(), Step::Refused(Refusal::Failed(_))));
        assert!(d.needs_reset());
        // A failed last write is a failure too, not Done.
        let mut d = driver(64, 0, true);
        assert!(matches!(d.next(), Step::Write(_)));
        assert!(matches!(d.next(), Step::Write(_)));
        d.link_failed(&LinkError::Timeout);
        assert!(matches!(d.next(), Step::Refused(Refusal::Failed(_))));
        assert_eq!(d.bytes_out(), JINKA.len());
        assert!(d.needs_reset());
    }

    #[test]
    fn a_gone_first_write_needs_a_reset() {
        let mut d = driver(64, 0, true);
        assert!(matches!(d.next(), Step::Write(_)));
        d.link_failed(&LinkError::Gone);
        assert!(matches!(d.next(), Step::Refused(Refusal::Failed(_))));
        assert_eq!(d.bytes_out(), 64);
        assert!(d.needs_reset());
    }

    #[test]
    fn a_job_of_exactly_n_limits_has_no_empty_write() {
        let mut d = driver(31, 0, true);
        let steps = run_clean(d.as_mut());
        assert_eq!(steps.len(), 4, "{steps:?}");
        assert!(
            steps
                .iter()
                .all(|s| !matches!(s, Step::Write(b) if b.is_empty()))
        );
    }

    #[test]
    fn a_zero_link_limit_still_writes_one_byte_at_a_time() {
        let mut d = hpgl_driver(
            &job(),
            HpglPacing::default(),
            DriverConfig {
                can_read: true,
                max_write: 0,
            },
        );
        let steps = run_clean(d.as_mut());
        assert_eq!(steps.len(), JINKA.len() + 1);
    }
}
