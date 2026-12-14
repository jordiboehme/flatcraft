//! The transport that drives a plotter through a [`Link`]: the loop of
//! `docs/protocol/driving.md` section 3 with real writes, real reads and
//! real waits. The [`Driver`] decides every step; this loop only does it
//! and reports what came back.
//!
//! The safety rules live here as well as in the driver: after a stop, a
//! failed write (job bytes or a status question) or a partial write, this
//! loop makes no more calls on the link, whatever the driver says.
//!
//! Clean-room: written only from `docs/protocol/driving.md`.

use std::time::Duration;

use super::{Checkpoint, RunControl, SendReport, Transport, TransportError};
use crate::bytelog::{ByteLog, Dir};
use crate::driver::{Driver, DriverConfig, Refusal, STATUS_ANSWER, Step, gpgl_driver};
use crate::gpgl::CheckedJob;
use crate::link::{Link, LinkError, read_reply};

/// The status question: `ESC 0x05`, always one write of these two bytes.
const STATUS_QUESTION: &[u8] = &[0x1b, 0x05];
/// The end of a reply, kept in the byte log as the plotter sent it.
const ETX: u8 = 0x03;
/// How long one write may take (driving.md section 11, gpgl.md section 1).
/// The status question gets the same time: while the plotter's buffer is
/// full it holds back every write, and a question cut off by a timeout
/// would end the job with a reset.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// Lets time pass for a `Wait` step.
pub type Sleeper = Box<dyn FnMut(Duration) + Send>;

/// Sends a job to a plotter over a link and waits as the driver asks.
pub struct MachineTransport {
    link: Box<dyn Link>,
    sleep: Sleeper,
}

impl MachineTransport {
    /// A transport that sleeps for real on `Wait` steps.
    pub fn new(link: Box<dyn Link>) -> Self {
        Self::with_sleeper(link, Box::new(std::thread::sleep))
    }

    /// A transport that hands every `Wait` to `sleep`, so tests never sleep.
    pub fn with_sleeper(link: Box<dyn Link>, sleep: Sleeper) -> Self {
        Self { link, sleep }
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
        let info = self.link.info();
        let cfg = DriverConfig {
            can_read: info.can_read,
            max_write: info.max_write,
        };
        let mut driver = gpgl_driver(job, cfg);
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

/// The text of a refusal for a person.
fn refusal_text(r: Refusal) -> String {
    match r {
        Refusal::NoMedia => "The plotter has no material loaded. Load the material.".into(),
        Refusal::NotReady(text) | Refusal::Failed(text) => text,
        Refusal::NoAnswer => "The plotter did not answer, so nothing was sent. Check that it is switched on and connected, then try again.".into(),
        Refusal::Stopped => "The job was stopped.".into(),
    }
}

/// The text when the driver asks for more after this loop has ended the
/// conversation. It never happens with a correct driver.
const LOOP_GUARD: &str =
    "FlatCraft sent nothing more to the plotter after a stop or a failed write.";

/// The reference loop of driving.md section 3.
///
/// - The checkpoint comes before each `next()`, never between a step and
///   its outcome: a step the driver handed out is always done and reported.
///   So a stop waits for the step in hand, and a pause holds the loop
///   between steps (section 9).
/// - A failed write is reported with `link_failed` before anything else.
/// - After a stop or a failed write, no call reaches the link again.
fn drive(
    driver: &mut dyn Driver,
    link: &mut dyn Link,
    sleep: &mut Sleeper,
    log: &mut ByteLog,
    ctl: &mut dyn RunControl,
) -> Result<SendReport, TransportError> {
    let mut pending = Vec::new();
    let mut stopped = false;
    // A write failed: the plotter may hold a part of it.
    let mut broken = false;
    loop {
        if !stopped && !broken && ctl.checkpoint() == Checkpoint::Stop {
            driver.stop();
            stopped = true;
        }
        let step = driver.next();
        if (stopped || broken) && matches!(step, Step::Write(_) | Step::AskStatus) {
            return Err(TransportError::NeedsReset(LOOP_GUARD.into()));
        }
        match step {
            Step::Write(bytes) => match link.write(&bytes, WRITE_TIMEOUT) {
                Ok(()) => {
                    log.push(Dir::Out, &bytes);
                    ctl.progress(driver.progress());
                }
                Err(e) => {
                    driver.link_failed(&e);
                    broken = true;
                    log_failed_write(log, &bytes, &e);
                }
            },
            Step::AskStatus => {
                if let Err(e) = link.write(STATUS_QUESTION, WRITE_TIMEOUT) {
                    // A question that timed out may have sent a lone ESC: it
                    // is a failed write, never "no answer" (section 3).
                    let e = match e {
                        LinkError::Timeout => {
                            LinkError::MaybePartial("The status question was cut off.".into())
                        }
                        e => e,
                    };
                    driver.link_failed(&e);
                    broken = true;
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
                    Err(e) => driver.link_failed(&e),
                }
            }
            Step::Wait(d) => sleep(d),
            Step::Done => {
                return Ok(SendReport {
                    files: vec![],
                    bytes_sent: driver.bytes_out(),
                    end_confirmed: driver.end_confirmed(),
                });
            }
            Step::Refused(Refusal::Stopped) => return Err(TransportError::Stopped),
            Step::Refused(r @ Refusal::Failed(_)) if driver.needs_reset() => {
                return Err(TransportError::NeedsReset(refusal_text(r)));
            }
            Step::Refused(r) => return Err(TransportError::Refused(refusal_text(r))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::LinkInfo;
    use crate::transport::NoControl;

    /// A link whose every write fails as if the cable were pulled.
    struct Broken {
        info: LinkInfo,
        writes: usize,
    }

    impl Link for Broken {
        fn write(&mut self, _: &[u8], _: Duration) -> Result<(), LinkError> {
            self.writes += 1;
            Err(LinkError::Gone)
        }
        fn read(&mut self, _: &mut [u8], _: Duration) -> Result<usize, LinkError> {
            Err(LinkError::Gone)
        }
        fn info(&self) -> &LinkInfo {
            &self.info
        }
    }

    /// A driver that ignores every failure and keeps asking to write.
    struct Rogue;

    impl Driver for Rogue {
        fn next(&mut self) -> Step {
            Step::Write(b"H\x03".to_vec())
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
    }

    #[test]
    fn nothing_more_goes_out_after_a_failed_write_whatever_the_driver_says() {
        let mut link = Broken {
            info: LinkInfo {
                vid: 0,
                pid: 0,
                serial: None,
                can_read: true,
                max_write: 4096,
            },
            writes: 0,
        };
        let mut sleep: Sleeper = Box::new(|_| {});
        let e = drive(
            &mut Rogue,
            &mut link,
            &mut sleep,
            &mut ByteLog::new(),
            &mut NoControl,
        )
        .unwrap_err();
        assert_eq!(link.writes, 1);
        assert_eq!(e, TransportError::NeedsReset(LOOP_GUARD.into()));
    }

    #[test]
    fn nothing_goes_out_after_a_stop_whatever_the_driver_says() {
        struct StopNow;
        impl RunControl for StopNow {
            fn progress(&mut self, _: f64) {}
            fn checkpoint(&mut self) -> Checkpoint {
                Checkpoint::Stop
            }
        }
        let mut link = Broken {
            info: LinkInfo {
                vid: 0,
                pid: 0,
                serial: None,
                can_read: true,
                max_write: 4096,
            },
            writes: 0,
        };
        let mut sleep: Sleeper = Box::new(|_| {});
        let e = drive(
            &mut Rogue,
            &mut link,
            &mut sleep,
            &mut ByteLog::new(),
            &mut StopNow,
        )
        .unwrap_err();
        assert_eq!(link.writes, 0);
        assert!(matches!(e, TransportError::NeedsReset(_)), "{e:?}");
    }
}
