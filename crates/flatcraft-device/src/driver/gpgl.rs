//! The GPGL driver for Cameo12, Cameo3+ and Cameo4+.
//!
//! Clean-room: written only from `docs/protocol/driving.md`. Section numbers
//! below are that document's.

use std::time::Duration;

use crate::gpgl::CheckedJob;
use crate::link::LinkError;
use crate::{GpglDialect, JobLanguage};

use super::{
    CAMEO12_MAX, CHUNK_MAX, DRAIN, Driver, DriverConfig, END_POLL, END_SILENT, EndWatch, NOT_READY,
    NOT_READY_BUSY, NOT_READY_PAUSED, READY_LIMIT, READY_POLL, Refusal, STATUS_ANSWER, Step,
};

const ETX: u8 = 0x03;

/// Section 12.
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
    /// The watch after `H`, or after the feed block that ends a job on a
    /// roll in its place (Cameo12 with `can_read`, section 7): the next
    /// question comes next.
    WatchAsk,
    /// A question of the watch is open.
    WatchOpen,
    /// `Wait(END_POLL)` comes next.
    WatchPause,
    /// The last write went out on a send-only link; `Done` comes next.
    Finish,
    /// `Done`, `CancelledAtPlotter` or `Refused`, for good.
    Ended(Step),
}

/// The state of the answers in the watch after `H` (section 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seq {
    /// No pause and no cancel seen, or a pause that was resumed.
    Clean,
    /// A `3` with no `1` after it.
    Paused,
    /// A `4` seen.
    Cancelled,
}

struct GpglDriver {
    writes: Vec<Vec<u8>>,
    sent_writes: usize,
    job_len: usize,
    bytes_out: usize,
    can_read: bool,
    /// Cameo3+ and Cameo4+: a ready wait after each chunk but the last.
    /// `false` is the Cameo12 dialect.
    paced: bool,
    /// Cameo12 with `can_read`: the watch after `H` (section 7) instead of
    /// the end wait.
    watch: bool,
    /// The state of the watch's answers.
    seq: Seq,
    /// The last answer of the watch was `3` (for `end_watch()`).
    last_paused: bool,
    /// No-answers in a row in the watch.
    silent: usize,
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
            watch: !paced && cfg.can_read,
            seq: Seq::Clean,
            last_paused: false,
            silent: 0,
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
    /// whatever comes next (or `CancelledAtPlotter` once the watch saw a
    /// cancel); it is confirmed only by a `0`.
    fn after_home(&self) -> bool {
        matches!(
            self.phase,
            Phase::ReadyAsk { end: true }
                | Phase::ReadyOpen { end: true }
                | Phase::ReadyPause { end: true }
                | Phase::WatchAsk
                | Phase::WatchOpen
                | Phase::WatchPause
                | Phase::Finish
        )
    }

    /// The end after `H` that is not a confirming `0`: a stop, a link error,
    /// silence or a loop error (section 7, the last column of the table).
    fn home_end(&self) -> Step {
        if self.seq == Seq::Cancelled {
            Step::CancelledAtPlotter
        } else {
            Step::Done
        }
    }

    /// Section 7: an answer in the watch after `H`.
    fn watch_reply(&mut self, text: &str) {
        self.silent = 0;
        self.last_paused = text == "3";
        match (self.seq, text) {
            (Seq::Clean, "0") => {
                self.end_confirmed = true;
                self.end(Step::Done);
                return;
            }
            (Seq::Paused | Seq::Cancelled, "0") => {
                self.end(Step::CancelledAtPlotter);
                return;
            }
            (Seq::Cancelled, _) => {}
            (_, "1") => self.seq = Seq::Clean,
            (_, "3") => self.seq = Seq::Paused,
            (_, "4") => self.seq = Seq::Cancelled,
            // Any other text keeps the state.
            _ => {}
        }
        self.phase = Phase::WatchPause;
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
            // A loop error in the watch: its end per the table (section 7).
            Phase::WatchOpen => {
                let end = self.home_end();
                self.end(end.clone());
                end
            }
            Phase::WatchAsk => {
                // A next() after the write with H means that write went out
                // whole. The watch counts no time (section 11).
                self.home_written = true;
                self.phase = Phase::WatchOpen;
                Step::AskStatus
            }
            Phase::WatchPause => {
                self.phase = Phase::WatchAsk;
                Step::Wait(END_POLL)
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
                    if self.watch {
                        self.phase = Phase::WatchAsk;
                    } else if self.can_read {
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
            Phase::PreOpen => {
                let not_ready = match text {
                    "0" => {
                        self.phase = Phase::Send;
                        return;
                    }
                    "2" => {
                        self.end(Step::Refused(Refusal::NoMedia));
                        return;
                    }
                    // Version 2, Cameo12 only (section 4).
                    "1" if !self.paced => NOT_READY_BUSY,
                    "3" if !self.paced => NOT_READY_PAUSED,
                    _ => NOT_READY,
                };
                self.end(Step::Refused(Refusal::NotReady(not_ready.into())));
            }
            Phase::WatchOpen => self.watch_reply(text),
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
        let question_open = matches!(
            self.phase,
            Phase::PreOpen | Phase::ReadyOpen { .. } | Phase::WatchOpen
        );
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
        // R12: after the write with H went out, a failure only leaves the end
        // unconfirmed, or keeps a cancel the watch saw (section 7).
        let home_out = self.home_written
            || matches!(
                self.phase,
                Phase::ReadyOpen { end: true }
                    | Phase::ReadyPause { end: true }
                    | Phase::WatchOpen
                    | Phase::WatchPause
            );
        if home_out && !no_answer {
            let end = self.home_end();
            self.end(end);
            return;
        }
        match (&self.phase, e) {
            // Section 7: no answer in the watch keeps its state.
            (Phase::WatchOpen, LinkError::Timeout) => {
                self.silent += 1;
                if self.silent >= END_SILENT {
                    let end = self.home_end();
                    self.end(end);
                } else {
                    self.phase = Phase::WatchPause;
                }
            }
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
            let end = self.home_end();
            self.end(end);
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
        if !matches!(
            self.phase,
            Phase::PreOpen | Phase::ReadyOpen { .. } | Phase::WatchOpen
        ) {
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
            // Section 8: on Cameo12 (version 2) only a write that failed or
            // may have gone out in part (rule 1).
            Phase::Ended(Step::Refused(Refusal::Failed(_) | Refusal::Stopped)) => {
                self.write_failed || (self.paced && self.bytes_out > 0)
            }
            _ => false,
        }
    }

    fn needs_eject(&self) -> bool {
        match self.phase {
            Phase::Ended(Step::CancelledAtPlotter) => true,
            // Section 8, Cameo12 (version 2): job bytes out, every write whole.
            Phase::Ended(Step::Refused(Refusal::Failed(_) | Refusal::Stopped)) => {
                !self.paced && self.bytes_out > 0 && !self.write_failed
            }
            _ => false,
        }
    }

    fn end_watch(&self) -> Option<EndWatch> {
        let waiting = match self.phase {
            Phase::WatchAsk | Phase::WatchOpen | Phase::WatchPause => true,
            Phase::ReadyAsk { end } | Phase::ReadyOpen { end } | Phase::ReadyPause { end } => end,
            _ => false,
        };
        if !waiting || !self.home_written {
            return None;
        }
        // Section 7: paused while the last answer was 3, or after a 4.
        if self.seq == Seq::Cancelled || (self.seq == Seq::Paused && self.last_paused) {
            Some(EndWatch::Paused)
        } else {
            Some(EndWatch::Cutting)
        }
    }
}

/// A driver for one checked GPGL job (driving.md). `dialect` is the one the
/// job was checked for: the caller takes it from `JobLanguage::Gpgl`, so this
/// driver never sees an HPGL job.
pub fn gpgl_driver(job: &CheckedJob, dialect: GpglDialect, cfg: DriverConfig) -> Box<dyn Driver> {
    debug_assert_eq!(job.language(), JobLanguage::Gpgl(dialect));
    Box::new(GpglDriver::new(&job.bytes, dialect, cfg))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::driver::{END_POLL, END_SILENT, EndWatch, NOT_READY_BUSY, NOT_READY_PAUSED};
    use crate::gpgl::EmittedJob;
    use crate::profile::JobLanguage;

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
            language: JobLanguage::Gpgl(dialect),
        })
        .unwrap()
    }

    /// [`gpgl_driver`] with the dialect the job was checked for.
    fn checked_driver(job: &CheckedJob, cfg: DriverConfig) -> Box<dyn Driver> {
        let JobLanguage::Gpgl(dialect) = job.language() else {
            panic!("not a GPGL job: {:?}", job.language());
        };
        gpgl_driver(job, dialect, cfg)
    }

    fn driver(
        dialect: GpglDialect,
        cuts: usize,
        can_read: bool,
        max_write: usize,
    ) -> Box<dyn Driver> {
        checked_driver(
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
        // Cameo4Plus keeps the end wait of version 1 (one chunk).
        let mut d = driver(GpglDialect::Cameo4Plus, 1, true, 4096);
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
            // Version 2: every write went out whole, so Eject, not a reset.
            assert!(!d.needs_reset(), "{e:?}");
            assert!(d.needs_eject(), "the first write is in the plotter");

            let mut d = driver(GpglDialect::Cameo12, 3, true, 64);
            assert_eq!(d.next(), Step::AskStatus);
            d.reply("0");
            assert!(matches!(d.next(), Step::Write(_)));
            d.link_failed(&e);
            assert_eq!(d.bytes_out(), 0);
            assert!(!d.needs_reset(), "{e:?}");
            assert!(!d.needs_eject(), "{e:?}");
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
        d.reply("1");
        assert!(!d.end_confirmed());
        assert_eq!(d.next(), Step::Wait(END_POLL));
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
            ("1", Some(Refusal::NotReady(NOT_READY_BUSY.into()))),
            ("3", Some(Refusal::NotReady(NOT_READY_PAUSED.into()))),
            ("4", Some(Refusal::NotReady(NOT_READY.into()))),
            ("    0", Some(Refusal::NotReady(NOT_READY.into()))),
            ("0 ", Some(Refusal::NotReady(NOT_READY.into()))),
            (" 2", Some(Refusal::NotReady(NOT_READY.into()))),
            ("", Some(Refusal::NotReady(NOT_READY.into()))),
        ] {
            let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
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
        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.link_failed(&LinkError::Timeout);
        assert_eq!(d.next(), Step::Refused(Refusal::NoAnswer));

        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.link_failed(&LinkError::Gone);
        assert_eq!(d.next(), failed(&LinkError::Gone.to_string()));
        assert_eq!(d.bytes_out(), 0);
    }

    #[test]
    fn a_timeout_on_a_write_is_a_failure_not_no_answer() {
        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.reply("0");
        assert!(matches!(d.next(), Step::Write(_)));
        d.link_failed(&LinkError::Timeout);
        assert_eq!(d.next(), failed(&LinkError::Timeout.to_string()));
    }

    #[test]
    fn a_link_error_in_the_end_wait_is_done_unconfirmed() {
        // R12: the whole job is written, so the outcome is Done.
        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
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
        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.reply("0");
        assert!(matches!(d.next(), Step::Write(_)));
        d.link_failed(&LinkError::Gone);
        assert_eq!(d.next(), failed(&LinkError::Gone.to_string()));
        assert!(d.needs_reset());
    }

    #[test]
    fn a_stop_in_the_end_wait_is_done_unconfirmed() {
        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.reply("0");
        d.next();
        d.stop();
        assert_eq!(d.next(), Step::Done);
        assert!(!d.end_confirmed());
        assert!(!d.needs_reset());

        // Also after a few unanswered questions.
        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.reply("0");
        d.next();
        assert_eq!(d.next(), Step::AskStatus);
        d.reply("1");
        assert_eq!(d.next(), Step::Wait(END_POLL));
        d.stop();
        assert_eq!(d.next(), Step::Done);
        assert!(!d.end_confirmed());
        assert!(!d.needs_eject());
    }

    #[test]
    fn the_first_end_wins() {
        let mut d = driver(GpglDialect::Cameo12, 1, false, 4096);
        drive(d.as_mut(), |_| None);
        d.stop();
        d.link_failed(&LinkError::Gone);
        assert_eq!(d.next(), Step::Done);

        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.reply("2");
        d.stop();
        d.reply("0");
        assert_eq!(d.next(), Step::Refused(Refusal::NoMedia));
    }

    #[test]
    fn a_stop_after_the_ready_following_home_keeps_done() {
        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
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
        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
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
        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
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
        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
        assert_eq!(d.next(), Step::AskStatus);
        d.stop();
        d.link_failed(&LinkError::MaybePartial("x".into()));
        assert!(matches!(d.next(), Step::Refused(Refusal::Failed(_))));
        assert!(d.needs_reset());
        // An answer that ends the run wins too.
        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.stop();
        d.reply("2");
        assert_eq!(d.next(), Step::Refused(Refusal::NoMedia));
        // A ready answer: the held stop ends the run, nothing of the job sent.
        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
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
                language: JobLanguage::Gpgl(dialect),
            })
            .unwrap();
            let mut d = checked_driver(&j, reads());
            assert_eq!(d.next(), failed(COMMAND_TOO_LONG), "{dialect:?}");
            assert_eq!(d.bytes_out(), 0);
            assert!(!d.needs_reset());
        }
    }

    #[test]
    fn a_held_stop_wins_over_a_loop_error() {
        // Stop comes while the pre-send question is open, then the loop asks for
        // a step without giving the answer: Stopped, not the loop error.
        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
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
        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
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
            let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
            d.next();
            d.reply(text);
            d.next();
            assert!(!d.needs_reset(), "{text:?}");
            assert!(!d.needs_eject(), "{text:?}");
        }
        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.next();
        d.link_failed(&LinkError::Timeout);
        assert_eq!(d.next(), Step::Refused(Refusal::NoAnswer));
        assert!(!d.needs_reset());
        assert!(!d.needs_eject());
        // A stop before any job byte: no reset.
        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.stop();
        assert!(!d.needs_reset());
        assert!(!d.needs_eject());
        // A failed question write with nothing sent, busy or denied: no reset.
        for e in [
            LinkError::NothingSent("x".into()),
            LinkError::Busy("x".into()),
            LinkError::Denied("x".into()),
        ] {
            let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
            d.next();
            d.link_failed(&e);
            assert!(matches!(d.next(), Step::Refused(Refusal::Failed(_))));
            assert!(!d.needs_reset(), "{e:?}");
            assert!(!d.needs_eject(), "{e:?}");
            assert_eq!(d.bytes_out(), 0);
        }
        // A part of the pre-send question may be in the plotter: reset, no job byte.
        for e in [LinkError::MaybePartial("x".into()), LinkError::Gone] {
            let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
            d.next();
            d.link_failed(&e);
            d.next();
            assert!(d.needs_reset(), "{e:?}");
            assert!(!d.needs_eject(), "{e:?}");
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
        assert!(!d.needs_eject());
        // A refusal at build: no reset.
        let mut d = driver(GpglDialect::Cameo4Plus, 1, false, 4096);
        d.next();
        assert!(!d.needs_reset());
        assert!(!d.needs_eject());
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
        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
        d.reply("0");
        assert_eq!(d.next(), Step::AskStatus);
    }

    #[test]
    fn a_step_asked_while_a_question_is_open_is_a_loop_error() {
        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
        assert_eq!(d.next(), Step::AskStatus);
        assert_eq!(d.next(), failed(LOOP_ERROR));
        assert_eq!(d.next(), failed(LOOP_ERROR));
    }

    #[test]
    fn progress_counts_job_bytes_only() {
        let j = job(GpglDialect::Cameo12, 10);
        let mut d = checked_driver(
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

    /// A Cameo12 job of one write: the pre-send `0`, then `answers` to the
    /// questions of the watch after H (`None` is no answer).
    fn watch(answers: &[Option<&'static str>]) -> (Box<dyn Driver>, Step, Run) {
        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
        let answers = answers.to_vec();
        let (end, run) = drive(d.as_mut(), |q| {
            if q == 1 {
                Some("0")
            } else {
                *answers
                    .get(q - 2)
                    .expect("a question after the last answer")
            }
        });
        (d, end, run)
    }

    /// The pre-send `0` and the write with H: the next step is the first
    /// question of the watch.
    fn at_the_watch() -> Box<dyn Driver> {
        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
        assert_eq!(d.next(), Step::AskStatus);
        d.reply("0");
        assert!(matches!(d.next(), Step::Write(_)));
        d
    }

    #[test]
    fn the_watch_reads_the_answers_as_a_sequence() {
        // (answers after H, end, end_confirmed, needs_eject)
        let cases: &[(&[&'static str], Step, bool, bool)] = &[
            (&["1", "0"], Step::Done, true, false),
            (&["1", "3", "0"], Step::CancelledAtPlotter, false, true),
            (&["1", "3", "4", "0"], Step::CancelledAtPlotter, false, true),
            (&["1", "3", "1", "0"], Step::Done, true, false),
            (&["4", "0"], Step::CancelledAtPlotter, false, true),
            (&["4", "1", "0"], Step::CancelledAtPlotter, false, true),
            // Any other text keeps the state (the "other text" column).
            (&["3", "2", "0"], Step::CancelledAtPlotter, false, true),
            (&["2", "0"], Step::Done, true, false),
            (&["4", "2", "0"], Step::CancelledAtPlotter, false, true),
        ];
        for (answers, end, confirmed, eject) in cases {
            let answers: Vec<_> = answers.iter().map(|a| Some(*a)).collect();
            let (d, got, run) = watch(&answers);
            assert_eq!(got, *end, "{answers:?}");
            assert_eq!(d.end_confirmed(), *confirmed, "{answers:?}");
            assert_eq!(d.needs_eject(), *eject, "{answers:?}");
            assert!(!d.needs_reset(), "{answers:?}");
            // Every answer was asked for, with a wait of END_POLL in between.
            assert_eq!(run.questions, 1 + answers.len(), "{answers:?}");
            assert_eq!(run.waits, answers.len() - 1, "{answers:?}");
            assert_eq!(run.waited, END_POLL * (answers.len() as u32 - 1));
        }
    }

    #[test]
    fn a_long_cut_is_watched_without_a_limit() {
        // 10_000 answers "1" (over 5 hours at END_POLL), then "0".
        let mut answers = vec![Some("1"); 10_000];
        answers.push(Some("0"));
        let (d, end, run) = watch(&answers);
        assert_eq!(end, Step::Done);
        assert!(d.end_confirmed());
        assert_eq!(run.questions, 1 + 10_001);
        assert_eq!(run.waits, 10_000);
        assert_eq!(run.waited, END_POLL * 10_000);
        assert!(run.waited > Duration::from_secs(5 * 3600));
    }

    #[test]
    fn silence_ends_the_watch_after_end_silent_in_a_row() {
        assert_eq!(END_SILENT, 6);
        // 5 timeouts, "1", 5 timeouts, "0": the count starts over.
        let mut answers = vec![None; 5];
        answers.push(Some("1"));
        answers.extend(vec![None; 5]);
        answers.push(Some("0"));
        let (d, end, _) = watch(&answers);
        assert_eq!(end, Step::Done);
        assert!(d.end_confirmed());
        // 6 timeouts in a row: Done, not confirmed, 6 questions, 5 waits.
        let (d, end, run) = watch(&[None; 6]);
        assert_eq!(end, Step::Done);
        assert!(!d.end_confirmed());
        assert!(!d.needs_reset());
        assert!(!d.needs_eject());
        assert_eq!(run.questions, 1 + 6);
        assert_eq!(run.waits, 5);
        assert_eq!(run.waited, END_POLL * 5);
        // After a cancel, the silence ends with the cancel.
        let mut answers = vec![Some("4")];
        answers.extend(vec![None; 6]);
        let (d, end, _) = watch(&answers);
        assert_eq!(end, Step::CancelledAtPlotter);
        assert!(d.needs_eject());
    }

    #[test]
    fn end_watch_follows_the_plotter() {
        let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
        assert_eq!(d.end_watch(), None);
        assert_eq!(d.next(), Step::AskStatus);
        d.reply("0");
        assert!(matches!(d.next(), Step::Write(_)));
        // The write with H is still open.
        assert_eq!(d.end_watch(), None);
        assert_eq!(d.next(), Step::AskStatus);
        assert_eq!(d.end_watch(), Some(EndWatch::Cutting));
        d.reply("3");
        assert_eq!(d.end_watch(), Some(EndWatch::Paused));
        assert_eq!(d.next(), Step::Wait(END_POLL));
        assert_eq!(d.next(), Step::AskStatus);
        // A no-answer is not an answer: still paused.
        d.link_failed(&LinkError::Timeout);
        assert_eq!(d.end_watch(), Some(EndWatch::Paused));
        assert_eq!(d.next(), Step::Wait(END_POLL));
        assert_eq!(d.next(), Step::AskStatus);
        d.reply("1");
        assert_eq!(d.end_watch(), Some(EndWatch::Cutting));
        assert_eq!(d.next(), Step::Wait(END_POLL));
        assert_eq!(d.next(), Step::AskStatus);
        d.reply("4");
        assert_eq!(d.end_watch(), Some(EndWatch::Paused));
        assert_eq!(d.next(), Step::Wait(END_POLL));
        assert_eq!(d.next(), Step::AskStatus);
        d.reply("1");
        // After a 4 the watch waits for 0: still paused.
        assert_eq!(d.end_watch(), Some(EndWatch::Paused));
        assert_eq!(d.next(), Step::Wait(END_POLL));
        assert_eq!(d.next(), Step::AskStatus);
        d.reply("0");
        assert_eq!(d.end_watch(), None);
        assert_eq!(d.next(), Step::CancelledAtPlotter);
        assert_eq!(d.end_watch(), None);
        // After a 3, any other text is no longer a pause: cutting, and the
        // seen pause still ends in a cancel.
        let mut d = at_the_watch();
        assert_eq!(d.next(), Step::AskStatus);
        d.reply("3");
        assert_eq!(d.end_watch(), Some(EndWatch::Paused));
        assert_eq!(d.next(), Step::Wait(END_POLL));
        assert_eq!(d.next(), Step::AskStatus);
        d.reply("2");
        assert_eq!(d.end_watch(), Some(EndWatch::Cutting));
        assert_eq!(d.next(), Step::Wait(END_POLL));
        assert_eq!(d.next(), Step::AskStatus);
        d.reply("0");
        assert_eq!(d.next(), Step::CancelledAtPlotter);
        assert!(d.needs_eject());
        // Cameo4Plus: cutting during its end wait, never paused.
        let mut d = driver(GpglDialect::Cameo4Plus, 1, true, 4096);
        assert_eq!(d.next(), Step::AskStatus);
        d.reply("0");
        assert!(matches!(d.next(), Step::Write(_)));
        assert_eq!(d.end_watch(), None);
        assert_eq!(d.next(), Step::AskStatus);
        assert_eq!(d.end_watch(), Some(EndWatch::Cutting));
        d.reply("3");
        assert_eq!(d.end_watch(), Some(EndWatch::Cutting));
    }

    #[test]
    fn a_stop_or_link_error_in_the_watch_keeps_a_seen_cancel() {
        for (answer, want) in [("4", Step::CancelledAtPlotter), ("3", Step::Done)] {
            // A stop.
            let mut d = at_the_watch();
            assert_eq!(d.next(), Step::AskStatus);
            d.reply(answer);
            d.stop();
            assert_eq!(d.next(), want, "{answer}");
            assert_eq!(d.next(), want, "{answer}");
            assert!(!d.end_confirmed());
            assert!(!d.needs_reset());
            assert_eq!(d.needs_eject(), want == Step::CancelledAtPlotter);
            // A link error at the next question.
            let mut d = at_the_watch();
            assert_eq!(d.next(), Step::AskStatus);
            d.reply(answer);
            assert_eq!(d.next(), Step::Wait(END_POLL));
            assert_eq!(d.next(), Step::AskStatus);
            d.link_failed(&LinkError::Gone);
            assert_eq!(d.next(), want, "{answer}");
            assert!(!d.end_confirmed());
            assert!(!d.needs_reset());
            assert_eq!(d.needs_eject(), want == Step::CancelledAtPlotter);
            // A loop error (a next() while the question is open).
            let mut d = at_the_watch();
            assert_eq!(d.next(), Step::AskStatus);
            d.reply(answer);
            assert_eq!(d.next(), Step::Wait(END_POLL));
            assert_eq!(d.next(), Step::AskStatus);
            assert_eq!(d.next(), want, "{answer}");
            assert!(!d.needs_reset());
        }
    }

    #[test]
    fn pre_send_texts_say_busy_and_paused() {
        for (text, want) in [
            ("1", NOT_READY_BUSY),
            ("3", NOT_READY_PAUSED),
            ("4", NOT_READY),
            ("    0", NOT_READY),
        ] {
            let mut d = checked_driver(&job(GpglDialect::Cameo12, 1), reads());
            assert_eq!(d.next(), Step::AskStatus);
            d.reply(text);
            assert_eq!(
                d.next(),
                Step::Refused(Refusal::NotReady(want.into())),
                "{text:?}"
            );
            assert!(!d.needs_reset() && !d.needs_eject());
        }
        // Cameo3+ and Cameo4+ keep the text of version 1.
        for dialect in [GpglDialect::Cameo3Plus, GpglDialect::Cameo4Plus] {
            for text in ["1", "3"] {
                let mut d = checked_driver(&job(dialect, 1), reads());
                assert_eq!(d.next(), Step::AskStatus);
                d.reply(text);
                assert_eq!(d.next(), Step::Refused(Refusal::NotReady(NOT_READY.into())));
            }
        }
    }

    #[test]
    fn cameo12_marks_eject_after_whole_writes_and_power_cycle_after_a_broken_one() {
        // Stop after job bytes.
        let mut d = driver(GpglDialect::Cameo12, 3, true, 64);
        assert_eq!(d.next(), Step::AskStatus);
        d.reply("0");
        assert!(matches!(d.next(), Step::Write(_)));
        d.stop();
        assert_eq!(d.next(), Step::Refused(Refusal::Stopped));
        assert!(!d.needs_reset());
        assert!(d.needs_eject());
        // A later job write sends nothing: Eject, no reset.
        for e in [
            LinkError::NothingSent("x".into()),
            LinkError::Busy("x".into()),
            LinkError::Denied("x".into()),
        ] {
            let mut d = driver(GpglDialect::Cameo12, 3, true, 64);
            assert_eq!(d.next(), Step::AskStatus);
            d.reply("0");
            assert!(matches!(d.next(), Step::Write(_)));
            assert!(matches!(d.next(), Step::Write(_)));
            d.link_failed(&e);
            assert!(matches!(d.next(), Step::Refused(Refusal::Failed(_))));
            assert!(!d.needs_reset(), "{e:?}");
            assert!(d.needs_eject(), "{e:?}");
        }
        // A job write that may have sent a part: power cycle, no Eject.
        for e in [
            LinkError::MaybePartial("x".into()),
            LinkError::Gone,
            LinkError::Timeout,
        ] {
            let mut d = driver(GpglDialect::Cameo12, 3, true, 64);
            assert_eq!(d.next(), Step::AskStatus);
            d.reply("0");
            assert!(matches!(d.next(), Step::Write(_)));
            assert!(matches!(d.next(), Step::Write(_)));
            d.link_failed(&e);
            assert!(matches!(d.next(), Step::Refused(Refusal::Failed(_))));
            assert!(d.needs_reset(), "{e:?}");
            assert!(!d.needs_eject(), "{e:?}");
        }
        // Cameo4Plus keeps version 1: a stop after job bytes is a reset.
        let mut d = driver(GpglDialect::Cameo4Plus, 3, true, 64);
        assert_eq!(d.next(), Step::AskStatus);
        d.reply("0");
        assert!(matches!(d.next(), Step::Write(_)));
        d.stop();
        assert_eq!(d.next(), Step::Refused(Refusal::Stopped));
        assert!(d.needs_reset());
        assert!(!d.needs_eject());
    }

    #[test]
    fn cameo4plus_keeps_the_ready_limit_after_home() {
        let mut d = driver(GpglDialect::Cameo4Plus, 1, true, 4096);
        let (end, run) = drive(d.as_mut(), |q| Some(if q == 1 { "0" } else { "1" }));
        assert_eq!(end, Step::Done);
        assert!(!d.end_confirmed());
        assert!(!d.needs_eject());
        assert_eq!(run.questions, 1 + 1715);
        assert_eq!(run.waits, 1714);
        assert!(run.writes.len() == 1);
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
            let mut d = checked_driver(&j, cfg);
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
                    let mut twin = checked_driver(&j, cfg);
                    steps(twin.as_mut(), stop_at, busy_every);
                    let peek = twin.next();
                    d.stop();
                    let got = d.next();
                    let ended_already = matches!(peek, Step::Done | Step::Refused(_)) && got == peek;
                    if sent == j.bytes {
                        // R12: the whole job, H included, is out: Done.
                        prop_assert_eq!(&got, &Step::Done);
                        prop_assert!(!d.needs_reset());
                        prop_assert!(!d.needs_eject());
                    } else {
                        prop_assert!(
                            got == Step::Refused(Refusal::Stopped) || ended_already,
                            "{:?} after a stop, the twin said {:?}", got, peek
                        );
                        if got == Step::Refused(Refusal::Stopped) {
                            // Version 2: a clean stop after job bytes is Eject on
                            // Cameo12, a reset on Cameo3+ and Cameo4+.
                            let cameo12 = dialect == GpglDialect::Cameo12;
                            prop_assert_eq!(d.needs_reset(), !cameo12 && !sent.is_empty());
                            prop_assert_eq!(d.needs_eject(), cameo12 && !sent.is_empty());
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
            let mut d = checked_driver(&j, DriverConfig { can_read, max_write });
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
                    // R11; version 2 on Cameo12: only rule 1 is a reset, a job
                    // byte without it is Eject.
                    if dialect == GpglDialect::Cameo12 {
                        prop_assert_eq!(d.needs_reset(), !nothing_left);
                        prop_assert_eq!(d.needs_eject(), nothing_left && d.bytes_out() > 0);
                    } else {
                        prop_assert_eq!(d.needs_reset(), !nothing_left || d.bytes_out() > 0);
                        prop_assert!(!d.needs_eject());
                    }
                }
            }
        }
    }
}
