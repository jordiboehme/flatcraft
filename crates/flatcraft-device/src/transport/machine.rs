//! The transport that drives a plotter through a [`Link`]: the loop of
//! `docs/protocol/driving.md` section 3 with real writes, real reads and
//! real waits. The [`Driver`] decides every step; this loop only does it
//! and reports what came back.
//!
//! The safety rules live here as well as in the driver: after a stop, a
//! failed write (job bytes or a status question) or a partial write, this
//! loop makes no more calls on the link, whatever the driver says.
//!
//! HPGL jobs go to the send-only driver of `docs/protocol/driving-hpgl.md`
//! through the same loop, only on a connection made with
//! [`MachineTransport::with_hpgl`] to a cutter with a known USB id.
//!
//! Clean-room: written only from `docs/protocol/driving.md` and
//! `docs/protocol/driving-hpgl.md`.

use std::time::Duration;

use super::{Checkpoint, HPGL_NOT_OVER_USB, RunControl, SendReport, Transport, TransportError};
use crate::bytelog::{ByteLog, Dir};
use crate::driver::{
    DRAIN, DRAIN_READS_MAX, Driver, DriverConfig, Refusal, STATUS_ANSWER, STILL_SENDING, Step,
    gpgl_driver, hpgl_driver,
};
use crate::gpgl::CheckedJob;
use crate::link::HPGL_PRINTER_IDS;
use crate::link::{Drained, Link, LinkError, WRITE_TIMEOUT, drain, read_reply};
use crate::profile::{HpglPacing, JobLanguage};

/// The status question: `ESC 0x05`, always one write of these two bytes.
const STATUS_QUESTION: &[u8] = &[0x1b, 0x05];
/// The end of a reply, kept in the byte log as the plotter sent it.
const ETX: u8 = 0x03;

/// The longest single sleep of a `Wait` step. A wait is slept in pieces of
/// at most this, with a checkpoint before each piece after the first, so a
/// stop during a long wait (the watch after `H`) ends it within one piece.
pub const WAIT_SLICE: Duration = Duration::from_millis(100);

/// Lets time pass for a `Wait` step.
pub type Sleeper = Box<dyn FnMut(Duration) + Send>;

/// Sends a job to a plotter over a link and waits as the driver asks.
pub struct MachineTransport {
    link: Box<dyn Link>,
    sleep: Sleeper,
    /// The pacing of HPGL jobs; `None` refuses every HPGL job.
    hpgl: Option<HpglPacing>,
}

impl MachineTransport {
    /// A transport that sleeps for real on `Wait` steps.
    pub fn new(link: Box<dyn Link>) -> Self {
        Self::with_sleeper(link, Box::new(std::thread::sleep))
    }

    /// A transport that hands every `Wait` to `sleep`, so tests never sleep.
    pub fn with_sleeper(link: Box<dyn Link>, sleep: Sleeper) -> Self {
        Self {
            link,
            sleep,
            hpgl: None,
        }
    }

    /// Makes this an HPGL connection: HPGL jobs go out with `pacing`
    /// (driving-hpgl.md section 3), when the link's USB id is one of
    /// [`HPGL_PRINTER_IDS`]. GPGL jobs are refused from now on.
    pub fn with_hpgl(mut self, pacing: HpglPacing) -> Self {
        self.hpgl = Some(pacing);
        self
    }
}

impl Transport for MachineTransport {
    fn send_job(
        &mut self,
        job: &CheckedJob,
        _name: &str,
        log: &mut ByteLog,
        ctl: &mut dyn RunControl,
    ) -> Result<SendReport, TransportError> {
        // The one place that decides which language goes over USB, before
        // any call on the link. `info()` only reads what the link learned
        // when it was opened.
        let info = self.link.info();
        let cfg = DriverConfig {
            can_read: info.can_read,
            max_write: info.max_write,
        };
        let mut driver = match (job.language(), self.hpgl) {
            // HPGL goes only to the printer-class cutters FlatCraft has
            // presets for, and only on a connection made for HPGL.
            (JobLanguage::Hpgl(_), Some(pacing))
                if HPGL_PRINTER_IDS.contains(&(info.vid, info.pid)) =>
            {
                hpgl_driver(job, pacing, cfg)
            }
            (JobLanguage::Hpgl(_), _) => {
                return Err(TransportError::Refused(HPGL_NOT_OVER_USB.into()));
            }
            (JobLanguage::Gpgl(_), Some(_)) => {
                return Err(TransportError::Refused(GPGL_ON_HPGL.into()));
            }
            (JobLanguage::Gpgl(dialect), None) => gpgl_driver(job, dialect, cfg),
        };
        drive(
            driver.as_mut(),
            self.link.as_mut(),
            &mut self.sleep,
            log,
            ctl,
        )
    }
}

/// Whether a failed write may have put bytes into the plotter. `NothingSent`,
/// `Busy` and `Denied` say that no byte left (driving.md section 8).
fn may_have_sent(e: &LinkError) -> bool {
    !matches!(
        e,
        LinkError::NothingSent(_) | LinkError::Busy(_) | LinkError::Denied(_)
    )
}

/// Logs a write that failed. The link does not say how many bytes of it
/// left, and the byte log has no mark for a failed write, so a write that
/// may have sent a part is logged whole, and one that sent nothing is not
/// logged at all.
fn log_failed_write(log: &mut ByteLog, bytes: &[u8], e: &LinkError) {
    if may_have_sent(e) {
        log.push(Dir::Out, bytes);
    }
}

/// A GPGL job reached a connection made for HPGL. It never happens: the
/// engine builds the job for the machine it sends to.
const GPGL_ON_HPGL: &str = "internal: a GPGL job on an HPGL connection, nothing was sent.";

/// The texts of the refusals that carry none of their own.
const NO_MEDIA: &str = "Load the material.";
const NO_ANSWER: &str = "The plotter did not answer, so nothing was sent. Check that it is switched on and connected, then try again.";
/// Why: the plotter went away during a send.
const GONE: &str =
    "The plotter was unplugged or switched off while FlatCraft was sending. Check the USB cable.";
/// The plotter was gone before anything was written (R20).
const GONE_BEFORE: &str = "The plotter was unplugged or switched off. Check the USB cable.";
/// Why: the status question may have gone out in part.
const QUESTION_CUT_OFF: &str = "The status question to the plotter was cut off.";

/// The text when the driver asks for more after this loop has ended the
/// conversation. It never happens with a correct driver.
const LOOP_GUARD: &str =
    "FlatCraft sent nothing more to the plotter after a stop or a failed write.";

/// `base` as one sentence, with the link's detail in brackets when there is
/// one: "The connection failed (broken pipe)."
fn with_detail(base: &str, detail: &str) -> String {
    let detail = detail.trim().trim_end_matches('.').trim_end();
    if detail.is_empty() {
        format!("{base}.")
    } else {
        format!("{base} ({detail}).")
    }
}

/// Why the plotter may hold a part, after a write failed with `e`.
pub(crate) fn write_failure(e: &LinkError) -> String {
    match e {
        LinkError::Gone => GONE.into(),
        LinkError::Timeout => format!(
            "The plotter took no data for {} seconds while FlatCraft was sending.",
            WRITE_TIMEOUT.as_secs()
        ),
        other => with_detail(
            "The connection to the plotter failed while sending",
            other.detail(),
        ),
    }
}

/// Why the plotter may hold a part, after a drain or a reply read failed
/// with `e`. The loop never passes a `Timeout` here: that is "no answer".
pub(crate) fn read_failure(e: &LinkError) -> String {
    if *e == LinkError::Gone {
        GONE.into()
    } else {
        with_detail("Reading the plotter's answer failed", e.detail())
    }
}

/// What the person sees when the drain before a status question failed and
/// nothing needs a reset (R20).
fn drain_failure(e: &LinkError) -> String {
    if *e == LinkError::Gone {
        GONE_BEFORE.into()
    } else {
        with_detail("Reading from the plotter failed", e.detail())
    }
}

/// `why` as text that ends with exactly one period.
fn sentence(why: &str) -> String {
    let why = why.trim();
    if why.ends_with(['.', '!', '?']) {
        why.to_string()
    } else {
        format!("{why}.")
    }
}

/// A reset error whose text ends with exactly one period.
fn needs_reset(why: &str) -> TransportError {
    TransportError::NeedsReset(sentence(why))
}

/// R15: the error for the driver's refusal. A stop with nothing in the
/// plotter is a plain stop (Jordi, 2026-12-14). `reset` and `eject` are the
/// driver's `needs_reset()` and `needs_eject()` (driving.md section 8); a
/// reset wins should both be set. `failure` is why this loop saw the link
/// fail, when it did; it words a reset or an Eject better than the driver
/// can. `plain` is this loop's text when the status question was never
/// written (R19, R20); it is shown alone, not the driver's "could not be
/// reached".
fn refused(
    r: Refusal,
    reset: bool,
    eject: bool,
    failure: Option<String>,
    plain: Option<String>,
) -> TransportError {
    match r {
        Refusal::Stopped if reset => TransportError::Stopped,
        Refusal::Stopped if eject => TransportError::StoppedBeforeHome,
        Refusal::Stopped => TransportError::StoppedNothingSent,
        Refusal::Failed(text) if reset => needs_reset(&failure.unwrap_or(text)),
        Refusal::Failed(text) if eject => {
            TransportError::NeedsEject(sentence(&failure.or(plain).unwrap_or(text)))
        }
        Refusal::Failed(text) => TransportError::Refused(plain.unwrap_or(text)),
        Refusal::NotReady(text) => TransportError::Refused(text),
        Refusal::NoMedia => TransportError::Refused(NO_MEDIA.into()),
        Refusal::NoAnswer => TransportError::Refused(NO_ANSWER.into()),
    }
}

/// The reference loop of driving.md section 3.
///
/// - The checkpoint comes before each `next()`, never between a step and
///   its outcome: a step the driver handed out is always done and reported.
///   So a stop waits for the step in hand, and a pause holds the loop
///   between steps (section 9).
/// - Before each status question the loop drops what it still holds and
///   drains the input, so a late answer is never taken for this one (R17).
///   A drain that never gets quiet within `DRAIN_READS_MAX` reads ends the
///   job without the question (R19).
/// - A failed write or read is reported with `link_failed` before anything
///   else.
/// - A `Wait` is slept in pieces of at most [`WAIT_SLICE`], with a
///   checkpoint before each piece after the first: a stop ends the wait
///   there and goes to the driver.
/// - Each time the driver's `end_watch()` changes to a new value, the
///   control hears it through [`RunControl::watching`].
/// - Right before the first job bytes the control hears it through
///   [`RunControl::begins`].
/// - After a stop or a failed write or read, no call reaches the link
///   again, and only `Done`, `CancelledAtPlotter` or `Refused` may follow.
fn drive(
    driver: &mut dyn Driver,
    link: &mut dyn Link,
    sleep: &mut Sleeper,
    log: &mut ByteLog,
    ctl: &mut dyn RunControl,
) -> Result<SendReport, TransportError> {
    let mut pending = Vec::new();
    let mut stopped = false;
    // Why the link failed (a write, or a read other than "no answer"): the
    // plotter may hold a part.
    let mut failure: Option<String> = None;
    // The drain failed or never got quiet, so the status question was not
    // written (R19, R20): the text shown when no reset is needed.
    let mut plain: Option<String> = None;
    // The last end_watch() the control heard of.
    let mut watched = None;
    // The control heard that the first job bytes go out.
    let mut begun = false;
    loop {
        if !stopped && failure.is_none() && ctl.checkpoint() == Checkpoint::Stop {
            driver.stop();
            stopped = true;
        }
        let step = driver.next();
        let watch = driver.end_watch();
        if watch != watched {
            watched = watch;
            if let Some(w) = watch {
                ctl.watching(w);
            }
        }
        if (stopped || failure.is_some())
            && !matches!(
                step,
                Step::Done | Step::CancelledAtPlotter | Step::Refused(_)
            )
        {
            return Err(needs_reset(LOOP_GUARD));
        }
        match step {
            Step::Write(bytes) => {
                if !begun {
                    begun = true;
                    ctl.begins();
                }
                match link.write(&bytes, WRITE_TIMEOUT) {
                    Ok(()) => {
                        log.push(Dir::Out, &bytes);
                        ctl.progress(driver.progress());
                    }
                    Err(e) => {
                        driver.link_failed(&e);
                        failure = Some(write_failure(&e));
                        log_failed_write(log, &bytes, &e);
                    }
                }
            }
            Step::AskStatus => {
                pending.clear();
                match drain(link, DRAIN, DRAIN_READS_MAX) {
                    Ok(Drained::Quiet(stale)) => {
                        if !stale.is_empty() {
                            log.push(Dir::In, &stale);
                        }
                    }
                    Ok(Drained::StillSending(stale)) => {
                        // R19: the question is never written, so nothing of
                        // it left: NothingSent.
                        log.push(Dir::In, &stale);
                        driver.link_failed(&LinkError::NothingSent(STILL_SENDING.into()));
                        failure = Some(STILL_SENDING.into());
                        plain = Some(STILL_SENDING.into());
                        continue;
                    }
                    Err(e) => {
                        // R20: the same, the question was never written.
                        driver.link_failed(&LinkError::NothingSent(e.to_string()));
                        failure = Some(read_failure(&e));
                        plain = Some(drain_failure(&e));
                        continue;
                    }
                }
                if let Err(e) = link.write(STATUS_QUESTION, WRITE_TIMEOUT) {
                    // A question that timed out may have sent a lone ESC: it
                    // is a failed write, never "no answer" (section 3).
                    let (e, why) = match e {
                        LinkError::Timeout => (
                            LinkError::MaybePartial(QUESTION_CUT_OFF.into()),
                            QUESTION_CUT_OFF.to_string(),
                        ),
                        e => {
                            let why = write_failure(&e);
                            (e, why)
                        }
                    };
                    driver.link_failed(&e);
                    failure = Some(why);
                    log_failed_write(log, STATUS_QUESTION, &e);
                    continue;
                }
                log.push(Dir::Out, STATUS_QUESTION);
                match read_reply(link, &mut pending, STATUS_ANSWER) {
                    Ok(text) => {
                        driver.reply(&text);
                        let mut raw = text.into_bytes();
                        raw.push(ETX);
                        log.push(Dir::In, &raw);
                    }
                    // No answer in time: the driver counts it and goes on.
                    Err(LinkError::Timeout) => driver.link_failed(&LinkError::Timeout),
                    Err(e) => {
                        driver.link_failed(&e);
                        failure = Some(read_failure(&e));
                    }
                }
            }
            Step::Wait(d) => {
                let mut left = d;
                let mut first = true;
                while !left.is_zero() {
                    if !first && ctl.checkpoint() == Checkpoint::Stop {
                        driver.stop();
                        stopped = true;
                        break;
                    }
                    first = false;
                    let piece = left.min(WAIT_SLICE);
                    sleep(piece);
                    left -= piece;
                }
            }
            Step::Done => {
                return Ok(SendReport {
                    files: vec![],
                    bytes_sent: driver.bytes_out(),
                    end_confirmed: driver.end_confirmed(),
                });
            }
            Step::CancelledAtPlotter => return Err(TransportError::CancelledAtPlotter),
            Step::Refused(r) => {
                let (reset, eject) = (driver.needs_reset(), driver.needs_eject());
                return Err(refused(r, reset, eject, failure, plain));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::LinkInfo;
    use crate::transport::NoControl;

    /// A link whose writes or reads fail as if the cable were pulled, and
    /// that counts every call.
    struct Broken {
        info: LinkInfo,
        writes_fail: bool,
        calls: usize,
    }

    fn broken(writes_fail: bool) -> Broken {
        Broken {
            info: LinkInfo {
                vid: 0,
                pid: 0,
                serial: None,
                can_read: true,
                max_write: 4096,
            },
            writes_fail,
            calls: 0,
        }
    }

    impl Link for Broken {
        fn write(&mut self, _: &[u8], _: Duration) -> Result<(), LinkError> {
            self.calls += 1;
            if self.writes_fail {
                Err(LinkError::Gone)
            } else {
                Ok(())
            }
        }
        fn read(&mut self, _: &mut [u8], _: Duration) -> Result<usize, LinkError> {
            self.calls += 1;
            Err(LinkError::Gone)
        }
        fn info(&self) -> &LinkInfo {
            &self.info
        }
    }

    /// A driver that ignores every failure and stop and hands out the same
    /// step forever.
    struct Rogue(Step);

    impl Driver for Rogue {
        fn next(&mut self) -> Step {
            self.0.clone()
        }
        fn reply(&mut self, _: &str) {}
        fn link_failed(&mut self, _: &LinkError) {}
        fn stop(&mut self) {}
        fn progress(&self) -> f64 {
            0.0
        }
        fn bytes_out(&self) -> usize {
            0
        }
        fn end_confirmed(&self) -> bool {
            false
        }
        fn needs_reset(&self) -> bool {
            false
        }
        fn needs_eject(&self) -> bool {
            false
        }
        fn end_watch(&self) -> Option<crate::driver::EndWatch> {
            None
        }
    }

    struct StopNow;

    impl RunControl for StopNow {
        fn progress(&mut self, _: f64) {}
        fn checkpoint(&mut self) -> Checkpoint {
            Checkpoint::Stop
        }
        fn begins(&mut self) {}
    }

    fn run(step: Step, link: &mut Broken, ctl: &mut dyn RunControl) -> TransportError {
        let mut sleep: Sleeper = Box::new(|_| {});
        drive(&mut Rogue(step), link, &mut sleep, &mut ByteLog::new(), ctl).unwrap_err()
    }

    #[test]
    fn nothing_more_goes_out_after_a_failed_write_whatever_the_driver_says() {
        let mut link = broken(true);
        let e = run(Step::Write(b"H\x03".to_vec()), &mut link, &mut NoControl);
        assert_eq!(link.calls, 1);
        assert_eq!(e, TransportError::NeedsReset(LOOP_GUARD.into()));
    }

    #[test]
    fn nothing_more_goes_out_after_a_failed_read_whatever_the_driver_says() {
        // The drain before the question finds the plotter gone.
        let mut link = broken(false);
        let e = run(Step::AskStatus, &mut link, &mut NoControl);
        assert_eq!(link.calls, 1);
        assert_eq!(e, TransportError::NeedsReset(LOOP_GUARD.into()));
    }

    #[test]
    fn a_wait_after_a_failure_ends_the_loop() {
        // A rogue driver that only ever waits would spin forever.
        let mut link = broken(true);
        let mut ctl = StopNow;
        let e = run(Step::Wait(Duration::from_millis(50)), &mut link, &mut ctl);
        assert_eq!(link.calls, 0);
        assert_eq!(e, TransportError::NeedsReset(LOOP_GUARD.into()));
    }

    #[test]
    fn nothing_goes_out_after_a_stop_whatever_the_driver_says() {
        let mut link = broken(true);
        let e = run(Step::Write(b"H\x03".to_vec()), &mut link, &mut StopNow);
        assert_eq!(link.calls, 0);
        assert_eq!(e, TransportError::NeedsReset(LOOP_GUARD.into()));
    }

    #[test]
    fn refusals_map_per_reset_and_eject() {
        use TransportError as E;
        let f = || Refusal::Failed("driver text".into());
        let why = || Some("Link failed".to_string());
        let plain = || Some("Plain text.".to_string());
        assert_eq!(
            refused(Refusal::Stopped, true, false, None, None),
            E::Stopped
        );
        assert_eq!(
            refused(Refusal::Stopped, false, true, None, None),
            E::StoppedBeforeHome
        );
        assert_eq!(
            refused(Refusal::Stopped, false, false, None, None),
            E::StoppedNothingSent
        );
        assert_eq!(
            refused(f(), true, false, why(), None),
            E::NeedsReset("Link failed.".into())
        );
        // A reset wins over an eject.
        assert_eq!(
            refused(Refusal::Stopped, true, true, None, None),
            E::Stopped
        );
        assert_eq!(
            refused(f(), true, true, why(), plain()),
            E::NeedsReset("Link failed.".into())
        );
        // Eject: the failure, else the plain text, else the driver's.
        assert_eq!(
            refused(f(), false, true, why(), plain()),
            E::NeedsEject("Link failed.".into())
        );
        assert_eq!(
            refused(f(), false, true, None, plain()),
            E::NeedsEject("Plain text.".into())
        );
        assert_eq!(
            refused(f(), false, true, None, None),
            E::NeedsEject("driver text.".into())
        );
        assert_eq!(
            refused(f(), false, false, why(), plain()),
            E::Refused("Plain text.".into())
        );
        assert_eq!(
            refused(f(), false, false, None, None),
            E::Refused("driver text".into())
        );
    }

    #[test]
    fn a_reset_text_ends_with_one_period() {
        assert_eq!(
            needs_reset("the plotter went away"),
            TransportError::NeedsReset("the plotter went away.".into())
        );
        assert_eq!(
            needs_reset("It stopped. "),
            TransportError::NeedsReset("It stopped.".into())
        );
        assert_eq!(
            with_detail("The connection failed", " broken pipe. "),
            "The connection failed (broken pipe)."
        );
    }
}
