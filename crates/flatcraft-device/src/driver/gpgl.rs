//! The GPGL driver for Cameo12, Cameo3+ and Cameo4+.
//!
//! Clean-room: written only from `docs/protocol/driving.md`. Section numbers
//! below are that document's.

use std::time::Duration;

use crate::GpglDialect;
use crate::gpgl::CheckedJob;
use crate::link::LinkError;

use super::{
    CAMEO12_MAX, CHUNK_MAX, DRAIN, Driver, DriverConfig, READY_LIMIT, READY_POLL, Refusal,
    STATUS_ANSWER, Step,
};

const ETX: u8 = 0x03;

/// Section 12.
const NOT_READY: &str = "The plotter is not ready. Check that the head is parked on the left.";
const NO_READY_BETWEEN_CHUNKS: &str =
    "The plotter did not get ready again within 2 minutes, so FlatCraft sent nothing more.";
const COMMAND_TOO_LONG: &str = "One command of this job is longer than this connection can carry in one write, so nothing was sent.";
const SEND_ONLY_PACED: &str = "This plotter has to answer between parts of the job, and this connection cannot read its answers, so nothing was sent.";
const LOOP_ERROR: &str = "The driver was asked for a step while it still waited for an answer.";

#[derive(Debug, Clone, PartialEq, Eq)]
enum Phase {
    /// Section 4: the pre-send question comes next.
    PreSend,
    /// The pre-send question is open.
    PreOpen,
    /// The next write of the job comes next.
    Send,
    /// A ready wait (section 6); `end` is the wait after `H`.
    ReadyAsk {
        end: bool,
    },
    ReadyOpen {
        end: bool,
    },
    ReadyPause {
        end: bool,
    },
    /// The last write went out on a send-only link; `Done` comes next.
    Finish,
    /// `Done` or `Refused`, for good.
    Ended(Step),
}

struct GpglDriver {
    writes: Vec<Vec<u8>>,
    sent_writes: usize,
    job_len: usize,
    bytes_out: usize,
    can_read: bool,
    /// Cameo3+ and Cameo4+: a ready wait after each chunk but the last.
    paced: bool,
    phase: Phase,
    /// The time counted in the current ready wait.
    waited: Duration,
    /// The write with `H` is known to have gone out whole (R12).
    home_written: bool,
    /// A write or status question failed in a way that may have left a part
    /// in the plotter (R11).
    write_failed: bool,
    /// A `Write` or `AskStatus` was handed out and its outcome is not known yet.
    step_open: bool,
    /// The length of the open `Write`, 0 when none is open. A failure with
    /// `NothingSent`, `Busy` or `Denied` takes it back from `bytes_out` (R18).
    open_write: usize,
    /// A `stop()` came while a step was open; it waits for the outcome
    /// (driving.md section 3).
    stop_held: bool,
    end_confirmed: bool,
}

/// Section 5: segments end right after an ETX; writes take whole segments
/// greedily up to `limit`. `None` when one segment is longer than `limit`.
fn group_writes(job: &[u8], limit: usize) -> Option<Vec<Vec<u8>>> {
    let mut writes = Vec::new();
    let mut current: Vec<u8> = Vec::new();
    for segment in job.split_inclusive(|&b| b == ETX) {
        if segment.len() > limit {
            return None;
        }
        if current.len() + segment.len() > limit {
            writes.push(std::mem::take(&mut current));
        }
        current.extend_from_slice(segment);
    }
    if !current.is_empty() {
        writes.push(current);
    }
    Some(writes)
}

impl GpglDriver {
    fn new(job: &[u8], dialect: GpglDialect, cfg: DriverConfig) -> Self {
        let paced = match dialect {
            GpglDialect::Cameo12 => false,
            GpglDialect::Cameo3Plus | GpglDialect::Cameo4Plus => true,
        };
        let limit = if paced {
            CHUNK_MAX.min(cfg.max_write)
        } else {
            CAMEO12_MAX.min(cfg.max_write)
        };
        let grouped = group_writes(job, limit);
        let phase = if paced && !cfg.can_read {
            Phase::Ended(failed(SEND_ONLY_PACED))
        } else if grouped.is_none() {
            Phase::Ended(failed(COMMAND_TOO_LONG))
        } else if cfg.can_read {
            Phase::PreSend
        } else {
            Phase::Send
        };
        GpglDriver {
            writes: grouped.unwrap_or_default(),
            sent_writes: 0,
            job_len: job.len(),
            bytes_out: 0,
            can_read: cfg.can_read,
            paced,
            phase,
            waited: Duration::ZERO,
            home_written: false,
            write_failed: false,
            step_open: false,
            open_write: 0,
            stop_held: false,
            end_confirmed: false,
        }
    }

    fn end(&mut self, step: Step) {
        self.phase = Phase::Ended(step);
    }

    /// Section 7 (R12): the whole job is written, so the end is `Done`
    /// whatever comes next; it is confirmed only by a `0`.
    fn after_home(&self) -> bool {
        matches!(
            self.phase,
            Phase::ReadyAsk { end: true }
                | Phase::ReadyOpen { end: true }
                | Phase::ReadyPause { end: true }
                | Phase::Finish
        )
    }

    fn start_wait(&mut self, end: bool) {
        self.waited = Duration::ZERO;
        self.phase = Phase::ReadyAsk { end };
    }

    /// Section 6 step 5: an answer that is not ready, or none.
    fn not_ready(&mut self, end: bool) {
        if self.waited >= READY_LIMIT {
            if end {
                self.end_confirmed = false;
                self.end(Step::Done);
            } else {
                self.end(failed(NO_READY_BETWEEN_CHUNKS));
            }
        } else {
            self.phase = Phase::ReadyPause { end };
        }
    }
}

fn failed(text: &str) -> Step {
    Step::Refused(Refusal::Failed(text.to_string()))
}

impl GpglDriver {
    /// The next step; `next()` wraps it with the open-step rule (section 3).
    fn step(&mut self) -> Step {
        match self.phase.clone() {
            Phase::Ended(step) => step,
            Phase::PreSend => {
                self.phase = Phase::PreOpen;
                Step::AskStatus
            }
            Phase::ReadyOpen { end: true } => {
                self.end(Step::Done);
                Step::Done
            }
            Phase::PreOpen | Phase::ReadyOpen { end: false } => {
                self.end(failed(LOOP_ERROR));
                self.next()
            }
            Phase::Send => {
                let bytes = self.writes[self.sent_writes].clone();
                self.sent_writes += 1;
                self.bytes_out += bytes.len();
                self.open_write = bytes.len();
                let last = self.sent_writes == self.writes.len();
                if last {
                    if self.can_read {
                        self.start_wait(true);
                    } else {
                        self.phase = Phase::Finish;
                    }
                } else if self.paced {
                    self.start_wait(false);
                }
                Step::Write(bytes)
            }
            Phase::ReadyAsk { end } => {
                // A next() after the write with H means that write went out whole.
                self.home_written |= end;
                // The loop drains the input before each question (R21).
                self.waited += DRAIN;
                self.phase = Phase::ReadyOpen { end };
                Step::AskStatus
            }
            Phase::ReadyPause { end } => {
                self.waited += READY_POLL;
                self.phase = Phase::ReadyAsk { end };
                Step::Wait(READY_POLL)
            }
            Phase::Finish => {
                self.end(Step::Done);
                Step::Done
            }
        }
    }

    fn on_reply(&mut self, text: &str) {
        match self.phase {
            Phase::PreOpen => match text {
                "0" => self.phase = Phase::Send,
                "2" => self.end(Step::Refused(Refusal::NoMedia)),
                _ => self.end(Step::Refused(Refusal::NotReady(NOT_READY.into()))),
            },
            Phase::ReadyOpen { end } => {
                if text == "0" {
                    if end {
                        self.end_confirmed = true;
                        self.end(Step::Done);
                    } else {
                        self.phase = Phase::Send;
                    }
                } else {
                    self.not_ready(end);
                }
            }
            // No question is open: ignored (section 8).
            _ => {}
        }
    }

    fn on_link_failed(&mut self, e: &LinkError) {
        if matches!(self.phase, Phase::Ended(_)) {
            return;
        }
        let question_open = matches!(self.phase, Phase::PreOpen | Phase::ReadyOpen { .. });
        let no_answer = question_open && *e == LinkError::Timeout;
        let nothing_left = matches!(
            e,
            LinkError::NothingSent(_) | LinkError::Busy(_) | LinkError::Denied(_)
        );
        if nothing_left {
            // No byte of the open write left (R18).
            self.bytes_out -= std::mem::take(&mut self.open_write);
        } else if !no_answer {
            self.write_failed = true;
        }
        // R12: after the write with H went out, a failure only leaves the end unconfirmed.
        let home_out = self.home_written
            || matches!(
                self.phase,
                Phase::ReadyOpen { end: true } | Phase::ReadyPause { end: true }
            );
        if home_out && !no_answer {
            self.end(Step::Done);
            return;
        }
        match (&self.phase, e) {
            (Phase::PreOpen, LinkError::Timeout) => self.end(Step::Refused(Refusal::NoAnswer)),
            (Phase::ReadyOpen { end }, LinkError::Timeout) => {
                let end = *end;
                self.waited += STATUS_ANSWER;
                self.not_ready(end);
            }
            _ => self.end(Step::Refused(Refusal::Failed(e.to_string()))),
        }
    }

    /// Section 8: a stop, once the open step (if any) has its outcome.
    fn apply_stop(&mut self) {
        if self.after_home() {
            // Between steps after the write with H: it went out whole (R12).
            self.end(Step::Done);
        } else if !matches!(self.phase, Phase::Ended(_)) {
            self.end(Step::Refused(Refusal::Stopped));
        }
    }
}

impl Driver for GpglDriver {
    fn next(&mut self) -> Step {
        // A next() means the open write, if any, went out whole.
        self.open_write = 0;
        if std::mem::take(&mut self.step_open) && std::mem::take(&mut self.stop_held) {
            // The open step ends here. After a Write, a next() means the write
            // went out whole. While a question is still open it is a loop error,
            // but the held stop wins: nothing more is written either way.
            self.apply_stop();
        }
        let step = self.step();
        self.step_open = matches!(step, Step::Write(_) | Step::AskStatus);
        step
    }

    fn reply(&mut self, text: &str) {
        if !matches!(self.phase, Phase::PreOpen | Phase::ReadyOpen { .. }) {
            // No question is open: ignored (section 8), the open step stays open.
            return;
        }
        self.step_open = false;
        self.on_reply(text);
        if std::mem::take(&mut self.stop_held) {
            self.apply_stop();
        }
    }

    fn link_failed(&mut self, e: &LinkError) {
        self.step_open = false;
        self.on_link_failed(e);
        self.open_write = 0;
        if std::mem::take(&mut self.stop_held) {
            self.apply_stop();
        }
    }

    fn stop(&mut self) {
        if matches!(self.phase, Phase::Ended(_)) {
            return;
        }
        if self.step_open {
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

    fn end_confirmed(&self) -> bool {
        self.end_confirmed
    }

    fn needs_reset(&self) -> bool {
        match self.phase {
            Phase::Ended(Step::Refused(Refusal::Failed(_) | Refusal::Stopped)) => {
                self.write_failed || self.bytes_out > 0
            }
            _ => false,
        }
    }
}

/// A driver for one checked GPGL job (driving.md).
pub fn gpgl_driver(job: &CheckedJob, cfg: DriverConfig) -> Box<dyn Driver> {
    Box::new(GpglDriver::new(&job.bytes, job.dialect(), cfg))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::gpgl::EmittedJob;

    const C12_HEAD: &str = "\x1b\x04!5\x03FX10\x03FC18\x03FY1\x03FN0\x03TB50,0\x03\\0,0\x03Z6096,6096\x03L0\x03FE0,0\x03FF0,0,0\x03M200,200\x03";
    const C3_HEAD: &str = "\x1b\x04TG1\x03FN0\x03TB50,0\x03\\0,0\x03Z6604,6096\x03J1\x03!5,1\x03FX10,1\x03FE0,1\x03FF0,0,1\x03FF0,0,1\x03FC0,1,1\x03FC18,1,1\x03L0\x03M200,200\x03";
    const C4_HEAD: &str = "\x1b\x04TG1\x03FN0\x03TB50,0\x03\\0,0\x03Z6604,6096\x03J1\x03FX10,1\x03TJ0\x03!5,1\x03FC0,1,1\x03FE0,1\x03FF0,0,1\x03FF0,0,1\x03FX10,1\x03TJ3\x03FC18,1,1\x03L0\x03M200,200\x03";
    const D: &str = "D200,600,600,600,600,200,200,200\x03";

    fn job(dialect: GpglDialect, cuts: usize) -> CheckedJob {
        let head = match dialect {
            GpglDialect::Cameo12 => C12_HEAD,
            GpglDialect::Cameo3Plus => C3_HEAD,
            GpglDialect::Cameo4Plus => C4_HEAD,
        };
        let bytes = format!("{head}{}H\x03", D.repeat(cuts)).into_bytes();
        CheckedJob::check(EmittedJob {
            bytes,
            listing: vec![],
            collapsed: vec![],
            dialect,
        })
        .unwrap()
    }

    fn driver(
        dialect: GpglDialect,
        cuts: usize,
        can_read: bool,
        max_write: usize,
    ) -> Box<dyn Driver> {
        gpgl_driver(
            &job(dialect, cuts),
            DriverConfig {
                can_read,
                max_write,
            },
        )
    }

    fn reads() -> DriverConfig {
        DriverConfig {
            can_read: true,
            max_write: 4096,
        }
    }

    /// What a run did, step by step, answering each question from `answer`.
    #[derive(Default)]
    struct Run {
        writes: Vec<Vec<u8>>,
        questions: usize,
        waits: usize,
        waited: Duration,
    }

    fn drive(
        d: &mut dyn Driver,
        mut answer: impl FnMut(usize) -> Option<&'static str>,
    ) -> (Step, Run) {
        let mut run = Run::default();
        for _ in 0..100_000 {
            match d.next() {
                Step::Write(b) => run.writes.push(b),
                Step::AskStatus => {
                    run.questions += 1;
                    match answer(run.questions) {
                        Some(text) => d.reply(text),
                        None => d.link_failed(&LinkError::Timeout),
                    }
                }
                Step::Wait(t) => {
                    run.waits += 1;
                    run.waited += t;
                }
                end => return (end, run),
            }
        }
        panic!("no end");
    }

    #[test]
    fn a_plotter_busy_between_chunks_fails_after_120_s_of_waits() {
        let mut d = driver(GpglDialect::Cameo4Plus, 0, true, 64);
        let (end, run) = drive(d.as_mut(), |q| Some(if q == 1 { "0" } else { "1" }));
        assert_eq!(end, failed(NO_READY_BETWEEN_CHUNKS));
        // The pre-send question, then 1715 questions with 1714 waits of
        // 50 ms. Each question also counts its drain of 20 ms (R21):
        // 1715 x 20 + 1714 x 50 = 120000 ms.
        assert_eq!(run.questions, 1 + 1715);
        assert_eq!(run.waits, 1714);
        assert_eq!(run.waited, Duration::from_millis(1714 * 50));
        assert_eq!(run.writes.len(), 1);
        assert!(d.bytes_out() > 0);
    }

    #[test]
    fn a_plotter_busy_after_home_is_done_but_not_confirmed() {
        let mut d = driver(GpglDialect::Cameo12, 1, true, 4096);
        let (end, run) = drive(d.as_mut(), |q| Some(if q == 1 { "0" } else { "1" }));
        assert_eq!(end, Step::Done);
        assert!(!d.end_confirmed());
        assert_eq!(run.questions, 1 + 1715);
        assert_eq!(run.waited, Duration::from_millis(1714 * 50));
    }

    #[test]
    fn a_question_that_was_never_written_needs_no_reset() {
        // R19 and R20: the loop could not write the first question (the
        // drain failed or never got quiet) and reports NothingSent.
        let mut d = driver(GpglDialect::Cameo12, 1, true, 4096);
        assert_eq!(d.next(), Step::AskStatus);
        d.link_failed(&LinkError::NothingSent("drain".into()));
        assert!(matches!(d.next(), Step::Refused(Refusal::Failed(_))));
        assert!(!d.needs_reset());
        assert_eq!(d.bytes_out(), 0);
    }

    #[test]
    fn a_write_that_sent_nothing_is_taken_back() {
        // R18: Cameo 1/2 in writes of at most 64 bytes.
        for e in [
            LinkError::NothingSent("x".into()),
            LinkError::Busy("x".into()),
            LinkError::Denied("x".into()),
        ] {
            let mut d = driver(GpglDialect::Cameo12, 3, true, 64);
            assert_eq!(d.next(), Step::AskStatus);
            d.reply("0");
            let Step::Write(first) = d.next() else {
                panic!("a write");
            };
            let Step::Write(second) = d.next() else {
                panic!("a write");
            };
            assert_eq!(d.bytes_out(), first.len() + second.len());
            d.link_failed(&e);
            assert_eq!(d.bytes_out(), first.len(), "{e:?}");
            assert!(d.needs_reset(), "the first write is in the plotter");

            let mut d = driver(GpglDialect::Cameo12, 3, true, 64);
            assert_eq!(d.next(), Step::AskStatus);
            d.reply("0");
            assert!(matches!(d.next(), Step::Write(_)));
            d.link_failed(&e);
            assert_eq!(d.bytes_out(), 0);
            assert!(!d.needs_reset(), "{e:?}");
        }
        // A write that may have sent a part stays counted.
        let mut d = driver(GpglDialect::Cameo12, 3, true, 64);
        assert_eq!(d.next(), Step::AskStatus);
        d.reply("0");
        let Step::Write(first) = d.next() else {
            panic!("a write");
        };
        d.link_failed(&LinkError::MaybePartial("x".into()));
        assert_eq!(d.bytes_out(), first.len());
    }

    #[test]
    fn end_confirmed_only_after_ready_following_home() {
        let mut d = driver(GpglDialect::Cameo12, 1, true, 4096);
        assert!(!d.end_confirmed());
        assert_eq!(d.next(), Step::AskStatus);
        d.reply("0");
        assert!(matches!(d.next(), Step::Write(_)));
        assert_eq!(d.progress(), 1.0);
        assert!(!d.end_confirmed());
        assert_eq!(d.next(), Step::AskStatus);
        d.reply("3");
        assert!(!d.end_confirmed());
        assert_eq!(d.next(), Step::Wait(READY_POLL));
        assert_eq!(d.next(), Step::AskStatus);
        d.reply("0");
        assert!(d.end_confirmed());
        assert_eq!(d.next(), Step::Done);
    }

    #[test]
    fn send_only_cameo12_is_done_unconfirmed_without_questions() {
        let mut d = driver(GpglDialect::Cameo12, 3, false, 4096);
        let (end, run) = drive(d.as_mut(), |_| panic!("a question on a send-only link"));
        assert_eq!(end, Step::Done);
        assert!(!d.end_confirmed());
        assert_eq!(run.questions, 0);
    }

    #[test]
    fn send_only_cameo3plus_is_refused_before_anything() {
        let mut d = driver(GpglDialect::Cameo3Plus, 1, false, 4096);
        assert_eq!(d.next(), failed(SEND_ONLY_PACED));
        assert_eq!(d.bytes_out(), 0);
    }

    #[test]
    fn a_command_longer_than_a_chunk_is_refused_before_anything() {
        // The D command is 34 bytes; Cameo3+ on a 30-byte link.
        let mut d = driver(GpglDialect::Cameo3Plus, 1, true, 30);
        assert_eq!(d.next(), failed(COMMAND_TOO_LONG));
    }

    #[test]
    fn chunks_never_pass_1024_bytes_and_end_at_etx() {
        let mut d = driver(GpglDialect::Cameo4Plus, 200, true, 1 << 20);
        let (end, run) = drive(d.as_mut(), |_| Some("0"));
        assert_eq!(end, Step::Done);
        assert!(run.writes.len() > 5);
        for w in &run.writes {
            assert!(w.len() <= CHUNK_MAX);
            assert_eq!(w.last(), Some(&ETX));
        }
    }

    #[test]
    fn each_ready_wait_counts_from_zero() {
        // Every wait counts about 105 s: 1500 "1" answers, each with its drain
        // of 20 ms and a wait of 50 ms (R21). More than 120 s in all.
        let mut d = driver(GpglDialect::Cameo4Plus, 10, true, 64);
        let mut busy = 0;
        let (end, run) = drive(d.as_mut(), |q| {
            if q == 1 {
                return Some("0");
            }
            if busy < 1500 {
                busy += 1;
                Some("1")
            } else {
                busy = 0;
                Some("0")
            }
        });
        assert_eq!(end, Step::Done);
        assert!(d.end_confirmed());
        assert!(run.waited > READY_LIMIT * 3);
    }

    #[test]
    fn the_pre_send_check_compares_the_exact_text() {
        for (text, want) in [
            ("0", None),
            ("2", Some(Refusal::NoMedia)),
            ("1", Some(Refusal::NotReady(NOT_READY.into()))),
            ("3", Some(Refusal::NotReady(NOT_READY.into()))),
            ("4", Some(Refusal::NotReady(NOT_READY.into()))),
            ("    0", Some(Refusal::NotReady(NOT_READY.into()))),
            ("0 ", Some(Refusal::NotReady(NOT_READY.into()))),
            (" 2", Some(Refusal::NotReady(NOT_READY.into()))),
            ("", Some(Refusal::NotReady(NOT_READY.into()))),
        ] {
            let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
            assert_eq!(d.next(), Step::AskStatus);
            d.reply(text);
            match want {
                None => assert!(matches!(d.next(), Step::Write(_)), "{text:?}"),
                Some(r) => assert_eq!(d.next(), Step::Refused(r), "{text:?}"),
            }
        }
    }

    #[test]
    fn pre_send_errors() {
        let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.link_failed(&LinkError::Timeout);
        assert_eq!(d.next(), Step::Refused(Refusal::NoAnswer));

        let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.link_failed(&LinkError::Gone);
        assert_eq!(d.next(), failed(&LinkError::Gone.to_string()));
        assert_eq!(d.bytes_out(), 0);
    }

    #[test]
    fn a_timeout_on_a_write_is_a_failure_not_no_answer() {
        let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.reply("0");
        assert!(matches!(d.next(), Step::Write(_)));
        d.link_failed(&LinkError::Timeout);
        assert_eq!(d.next(), failed(&LinkError::Timeout.to_string()));
    }

    #[test]
    fn a_link_error_in_the_end_wait_is_done_unconfirmed() {
        // R12: the whole job is written, so the outcome is Done.
        let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.reply("0");
        d.next();
        assert_eq!(d.next(), Step::AskStatus);
        d.link_failed(&LinkError::MaybePartial("x".into()));
        assert_eq!(d.next(), Step::Done);
        assert!(!d.end_confirmed());
        assert!(!d.needs_reset());
    }

    #[test]
    fn a_failed_write_with_home_is_a_failure_that_needs_a_reset() {
        let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.reply("0");
        assert!(matches!(d.next(), Step::Write(_)));
        d.link_failed(&LinkError::Gone);
        assert_eq!(d.next(), failed(&LinkError::Gone.to_string()));
        assert!(d.needs_reset());
    }

    #[test]
    fn a_stop_in_the_end_wait_is_done_unconfirmed() {
        let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.reply("0");
        d.next();
        d.stop();
        assert_eq!(d.next(), Step::Done);
        assert!(!d.end_confirmed());
        assert!(!d.needs_reset());

        // Also after a few unanswered questions.
        let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.reply("0");
        d.next();
        assert_eq!(d.next(), Step::AskStatus);
        d.reply("1");
        assert_eq!(d.next(), Step::Wait(READY_POLL));
        d.stop();
        assert_eq!(d.next(), Step::Done);
    }

    #[test]
    fn the_first_end_wins() {
        let mut d = driver(GpglDialect::Cameo12, 1, false, 4096);
        drive(d.as_mut(), |_| None);
        d.stop();
        d.link_failed(&LinkError::Gone);
        assert_eq!(d.next(), Step::Done);

        let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.reply("2");
        d.stop();
        d.reply("0");
        assert_eq!(d.next(), Step::Refused(Refusal::NoMedia));
    }

    #[test]
    fn a_stop_after_the_ready_following_home_keeps_done() {
        let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.reply("0");
        d.next();
        assert_eq!(d.next(), Step::AskStatus);
        d.reply("0");
        d.stop();
        assert_eq!(d.next(), Step::Done);
        assert!(d.end_confirmed());
    }

    #[test]
    fn a_stop_after_the_last_send_only_write_is_done() {
        let mut d = driver(GpglDialect::Cameo12, 1, false, 4096);
        assert!(matches!(d.next(), Step::Write(_)));
        d.stop();
        assert_eq!(d.next(), Step::Done);
        assert!(!d.end_confirmed());
        assert!(!d.needs_reset());
    }

    #[test]
    fn a_stop_during_the_write_with_home_that_then_fails_is_a_failure() {
        // The loop delivers Stop while the write with H is still open, then the
        // write fails: the failure wins, the machine needs a reset.
        let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.reply("0");
        assert!(matches!(d.next(), Step::Write(_)));
        d.stop();
        d.link_failed(&LinkError::MaybePartial("x".into()));
        assert!(matches!(d.next(), Step::Refused(Refusal::Failed(_))));
        assert!(d.needs_reset());
    }

    #[test]
    fn a_stop_during_a_write_takes_effect_when_the_write_is_done() {
        // Mid-job: the write went out, then the held stop ends the run.
        let mut d = driver(GpglDialect::Cameo4Plus, 3, true, 64);
        d.next();
        d.reply("0");
        assert!(matches!(d.next(), Step::Write(_)));
        d.stop();
        assert_eq!(d.next(), Step::Refused(Refusal::Stopped));
        assert!(d.needs_reset());
        // The write with H went out: Done.
        let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.reply("0");
        assert!(matches!(d.next(), Step::Write(_)));
        d.stop();
        assert_eq!(d.next(), Step::Done);
        assert!(!d.needs_reset());
    }

    #[test]
    fn a_stop_during_a_status_question_waits_for_its_outcome() {
        // A failed question write wins over the held stop.
        let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
        assert_eq!(d.next(), Step::AskStatus);
        d.stop();
        d.link_failed(&LinkError::MaybePartial("x".into()));
        assert!(matches!(d.next(), Step::Refused(Refusal::Failed(_))));
        assert!(d.needs_reset());
        // An answer that ends the run wins too.
        let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.stop();
        d.reply("2");
        assert_eq!(d.next(), Step::Refused(Refusal::NoMedia));
        // A ready answer: the held stop ends the run, nothing of the job sent.
        let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.stop();
        d.reply("0");
        assert_eq!(d.next(), Step::Refused(Refusal::Stopped));
        assert!(!d.needs_reset());
        assert_eq!(d.bytes_out(), 0);
    }

    #[test]
    fn a_command_longer_than_chunk_max_is_refused_on_a_big_link() {
        // One D of 150 points: 1201 bytes with its ETX, over CHUNK_MAX, while the
        // link would take 4096 bytes in one write.
        let long_d = format!("D{}\x03", vec!["600,600"; 150].join(","));
        assert!(long_d.len() > CHUNK_MAX);
        for (dialect, head) in [
            (GpglDialect::Cameo3Plus, C3_HEAD),
            (GpglDialect::Cameo4Plus, C4_HEAD),
        ] {
            let j = CheckedJob::check(EmittedJob {
                bytes: format!("{head}{long_d}H\x03").into_bytes(),
                listing: vec![],
                collapsed: vec![],
                dialect,
            })
            .unwrap();
            let mut d = gpgl_driver(&j, reads());
            assert_eq!(d.next(), failed(COMMAND_TOO_LONG), "{dialect:?}");
            assert_eq!(d.bytes_out(), 0);
            assert!(!d.needs_reset());
        }
    }

    #[test]
    fn a_held_stop_wins_over_a_loop_error() {
        // Stop comes while the pre-send question is open, then the loop asks for
        // a step without giving the answer: Stopped, not the loop error.
        let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
        assert_eq!(d.next(), Step::AskStatus);
        d.stop();
        assert_eq!(d.next(), Step::Refused(Refusal::Stopped));
        assert_eq!(d.next(), Step::Refused(Refusal::Stopped));
        assert_eq!(d.bytes_out(), 0);
        assert!(!d.needs_reset());
        // The same in a ready wait between chunks: Stopped, with a reset.
        let mut d = driver(GpglDialect::Cameo4Plus, 3, true, 64);
        d.next();
        d.reply("0");
        assert!(matches!(d.next(), Step::Write(_)));
        assert_eq!(d.next(), Step::AskStatus);
        d.stop();
        assert_eq!(d.next(), Step::Refused(Refusal::Stopped));
        assert!(d.needs_reset());
    }

    #[test]
    fn a_loop_error_in_the_wait_after_home_is_done() {
        // driving.md section 8: a next() while the end question is open is Done (R12).
        let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.reply("0");
        assert!(matches!(d.next(), Step::Write(_)));
        assert_eq!(d.next(), Step::AskStatus);
        assert_eq!(d.next(), Step::Done);
        assert_eq!(d.next(), Step::Done);
        assert!(!d.end_confirmed());
        assert!(!d.needs_reset());
    }

    #[test]
    fn needs_reset_follows_r11() {
        // Refusals before any byte of the job, and no failed write: no reset.
        for text in ["2", "1", "    0"] {
            let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
            d.next();
            d.reply(text);
            d.next();
            assert!(!d.needs_reset(), "{text:?}");
        }
        let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.link_failed(&LinkError::Timeout);
        assert_eq!(d.next(), Step::Refused(Refusal::NoAnswer));
        assert!(!d.needs_reset());
        // A stop before any job byte: no reset.
        let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.stop();
        assert!(!d.needs_reset());
        // A failed question write with nothing sent, busy or denied: no reset.
        for e in [
            LinkError::NothingSent("x".into()),
            LinkError::Busy("x".into()),
            LinkError::Denied("x".into()),
        ] {
            let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
            d.next();
            d.link_failed(&e);
            assert!(matches!(d.next(), Step::Refused(Refusal::Failed(_))));
            assert!(!d.needs_reset(), "{e:?}");
            assert_eq!(d.bytes_out(), 0);
        }
        // A part of the pre-send question may be in the plotter: reset, no job byte.
        for e in [LinkError::MaybePartial("x".into()), LinkError::Gone] {
            let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
            d.next();
            d.link_failed(&e);
            d.next();
            assert!(d.needs_reset(), "{e:?}");
            assert_eq!(d.bytes_out(), 0);
        }
        // A stop after job bytes: reset.
        let mut d = driver(GpglDialect::Cameo4Plus, 3, true, 64);
        d.next();
        d.reply("0");
        d.next();
        d.stop();
        assert_eq!(d.next(), Step::Refused(Refusal::Stopped));
        assert!(d.needs_reset());
        // A refusal at build: no reset.
        let mut d = driver(GpglDialect::Cameo4Plus, 1, false, 4096);
        d.next();
        assert!(!d.needs_reset());
    }

    #[test]
    fn a_failed_last_send_only_write_is_a_failure() {
        let mut d = driver(GpglDialect::Cameo12, 1, false, 4096);
        assert!(matches!(d.next(), Step::Write(_)));
        d.link_failed(&LinkError::MaybePartial("x".into()));
        assert!(matches!(d.next(), Step::Refused(Refusal::Failed(_))));
    }

    #[test]
    fn a_stop_on_a_job_refused_at_build_keeps_the_refusal() {
        let mut d = driver(GpglDialect::Cameo4Plus, 1, false, 4096);
        d.stop();
        assert_eq!(d.next(), failed(SEND_ONLY_PACED));
    }

    #[test]
    fn a_reply_without_a_question_is_ignored() {
        let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.reply("0");
        assert_eq!(d.next(), Step::AskStatus);
    }

    #[test]
    fn a_step_asked_while_a_question_is_open_is_a_loop_error() {
        let mut d = gpgl_driver(&job(GpglDialect::Cameo12, 1), reads());
        assert_eq!(d.next(), Step::AskStatus);
        assert_eq!(d.next(), failed(LOOP_ERROR));
        assert_eq!(d.next(), failed(LOOP_ERROR));
    }

    #[test]
    fn progress_counts_job_bytes_only() {
        let j = job(GpglDialect::Cameo12, 10);
        let mut d = gpgl_driver(
            &j,
            DriverConfig {
                can_read: true,
                max_write: 64,
            },
        );
        assert_eq!(d.progress(), 0.0);
        let mut last = 0.0;
        let (end, run) = drive(d.as_mut(), |_| Some("0"));
        assert_eq!(end, Step::Done);
        assert_eq!(d.bytes_out(), j.bytes.len());
        assert_eq!(run.writes.concat(), j.bytes);
        let mut total = 0;
        for w in &run.writes {
            total += w.len();
            let p = total as f64 / j.bytes.len() as f64;
            assert!(p > last && p <= 1.0);
            last = p;
        }
        assert_eq!(d.progress(), 1.0);
    }

    fn dialects() -> impl Strategy<Value = GpglDialect> {
        prop_oneof![
            Just(GpglDialect::Cameo12),
            Just(GpglDialect::Cameo3Plus),
            Just(GpglDialect::Cameo4Plus),
        ]
    }

    fn errors() -> impl Strategy<Value = LinkError> {
        prop_oneof![
            Just(LinkError::NothingSent("x".into())),
            Just(LinkError::MaybePartial("x".into())),
            Just(LinkError::Gone),
            Just(LinkError::Timeout),
            Just(LinkError::Busy("x".into())),
            Just(LinkError::Denied("x".into())),
        ]
    }

    /// After the end: many more steps, each `Refused`, never a write or a question.
    fn refuses_forever(d: &mut dyn Driver) -> Step {
        let first = d.next();
        assert!(matches!(first, Step::Refused(_)), "{first:?}");
        for _ in 0..20 {
            assert_eq!(d.next(), first);
        }
        first
    }

    /// Runs `limit` steps, answering every `busy_every`-th question with
    /// `1`, else `0`. Returns the writes, and the end if `next()` returned one.
    fn steps(d: &mut dyn Driver, limit: usize, busy_every: usize) -> (Vec<Vec<u8>>, Option<Step>) {
        let mut writes = Vec::new();
        let mut questions = 0;
        for _ in 0..limit {
            match d.next() {
                Step::Write(b) => writes.push(b),
                Step::AskStatus => {
                    questions += 1;
                    d.reply(if questions % busy_every == 0 {
                        "1"
                    } else {
                        "0"
                    });
                }
                Step::Wait(_) => {}
                end => return (writes, Some(end)),
            }
        }
        (writes, None)
    }

    proptest! {
        #[test]
        fn stop_at_any_point_writes_nothing_after(
            dialect in dialects(),
            cuts in 0usize..120,
            max_write in 48usize..3000,
            can_read in any::<bool>(),
            stop_at in 0usize..400,
            busy_every in 1usize..5,
        ) {
            let j = job(dialect, cuts);
            let cfg = DriverConfig { can_read, max_write };
            let mut d = gpgl_driver(&j, cfg);
            let (writes, ended) = steps(d.as_mut(), stop_at, busy_every);
            let sent: Vec<u8> = writes.concat();
            prop_assert!(j.bytes.starts_with(&sent));
            match ended {
                // next() returned the end first: the stop changes nothing.
                Some(end) => {
                    d.stop();
                    prop_assert_eq!(d.next(), end);
                }
                None => {
                    // A twin run to the same point shows which end was near. A
                    // stop gives Stopped, unless a call had already decided that
                    // end: then the first end wins (driving.md section 8). The
                    // exact cases are unit tests above.
                    let mut twin = gpgl_driver(&j, cfg);
                    steps(twin.as_mut(), stop_at, busy_every);
                    let peek = twin.next();
                    d.stop();
                    let got = d.next();
                    let ended_already = matches!(peek, Step::Done | Step::Refused(_)) && got == peek;
                    if sent == j.bytes {
                        // R12: the whole job, H included, is out: Done.
                        prop_assert_eq!(&got, &Step::Done);
                        prop_assert!(!d.needs_reset());
                    } else {
                        prop_assert!(
                            got == Step::Refused(Refusal::Stopped) || ended_already,
                            "{:?} after a stop, the twin said {:?}", got, peek
                        );
                        if got == Step::Refused(Refusal::Stopped) {
                            prop_assert_eq!(d.needs_reset(), !sent.is_empty());
                        }
                    }
                    for _ in 0..20 {
                        prop_assert_eq!(d.next(), got.clone());
                    }
                }
            }
            // H goes out only as the very end of a complete job.
            let h_at = sent.windows(2).position(|w| w == b"H\x03");
            if let Some(i) = h_at {
                prop_assert_eq!(i + 2, j.bytes.len());
            }
        }

        #[test]
        fn failure_at_any_point_writes_nothing_after(
            dialect in dialects(),
            cuts in 0usize..120,
            max_write in 48usize..3000,
            // Half the cases fail early, so job writes fail often too.
            fail_at in prop_oneof![0usize..24, 0usize..400],
            error in errors(),
            can_read in any::<bool>(),
        ) {
            let j = job(dialect, cuts);
            let mut d = gpgl_driver(&j, DriverConfig { can_read, max_write });
            let mut calls = 0;
            let mut failed_on = None;
            let mut failed_any = false;
            // Job bytes of the writes that went out whole, summed here.
            let mut sent = 0usize;
            // A Timeout on a question is "no answer came", not a failure: it is
            // injected once and the run goes on.
            let mut no_answer_at: Option<usize> = None;
            let mut last = Step::Done;
            for _ in 0..100_000 {
                let step = d.next();
                last = step.clone();
                match step {
                    Step::Write(b) => {
                        calls += 1;
                        if calls > fail_at && no_answer_at.is_none() {
                            d.link_failed(&error);
                            failed_on = Some(b);
                            failed_any = true;
                            break;
                        }
                        sent += b.len();
                    }
                    Step::AskStatus => {
                        calls += 1;
                        if calls > fail_at && error != LinkError::Timeout {
                            d.link_failed(&error);
                            failed_any = true;
                            break;
                        }
                        if calls > fail_at && no_answer_at.is_none() {
                            no_answer_at = Some(d.bytes_out());
                            d.link_failed(&LinkError::Timeout);
                        } else {
                            d.reply("0");
                        }
                    }
                    Step::Wait(_) => {}
                    _ => break,
                }
            }
            if let Some(out) = no_answer_at {
                prop_assert!(!failed_any);
                if out == 0 {
                    // Before the start: refused with no answer, nothing to reset.
                    prop_assert_eq!(&last, &Step::Refused(Refusal::NoAnswer));
                } else {
                    // In a ready wait: the driver waits and asks again, then goes on.
                    prop_assert_eq!(&last, &Step::Done);
                    prop_assert!(d.end_confirmed());
                }
                prop_assert!(!d.needs_reset());
            }
            if failed_any {
                // R18: the failed write counts only when a part may have left.
                let nothing_left = matches!(
                    error,
                    LinkError::NothingSent(_) | LinkError::Busy(_) | LinkError::Denied(_)
                );
                let want = sent + failed_on.as_ref().filter(|_| !nothing_left).map_or(0, Vec::len);
                prop_assert_eq!(d.bytes_out(), want);
                let job_out = d.bytes_out() == j.bytes.len();
                if job_out && failed_on.is_none() {
                    // R12: a failed question after H leaves the end unconfirmed, Done.
                    for _ in 0..20 {
                        prop_assert_eq!(d.next(), Step::Done);
                    }
                    prop_assert!(!d.end_confirmed());
                    prop_assert!(!d.needs_reset());
                } else {
                    let end = refuses_forever(d.as_mut());
                    if failed_on.is_some() {
                        prop_assert!(matches!(end, Step::Refused(Refusal::Failed(_))), "{:?}", end);
                    }
                    // R11.
                    prop_assert_eq!(d.needs_reset(), !nothing_left || d.bytes_out() > 0);
                }
            }
        }
    }
}
