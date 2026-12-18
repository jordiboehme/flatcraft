//! The middle layer of USB cutting: a driver speaks a plotter's protocol
//! with no I/O and no clock. A loop asks it for the next [`Step`], does
//! that step on a [`Link`](crate::link::Link) and tells it what came back.
//!
//! Clean-room: written only from `docs/protocol/driving.md`, which is the
//! contract (with the vectors in `docs/protocol/vectors/driving/`).

use std::time::Duration;

use crate::link::LinkError;

pub mod gpgl;
pub mod hpgl;

pub use gpgl::gpgl_driver;
pub use hpgl::hpgl_driver;

/// The version of `docs/protocol/driving.md` this driver keeps (section 0,
/// "Contract versions"). Version 2 adds the watch after `H` and the Eject
/// mark on Cameo12.
pub const CONTRACT_VERSION: u32 = 2;

/// How long the loop waits for the answer to one status question
/// (driving.md section 11, a FlatCraft choice).
pub const STATUS_ANSWER: Duration = Duration::from_secs(3);
/// How long one read waits while the loop drains stale input before a status
/// question (driving.md section 3, a FlatCraft choice).
pub const DRAIN: Duration = Duration::from_millis(20);
/// The most reads of one drain. When the last one still returns data, the
/// status question is not written and the loop reports
/// `NothingSent(STILL_SENDING)` (driving.md section 3, a FlatCraft choice).
pub const DRAIN_READS_MAX: usize = 64;
/// The text of a drain that never got quiet.
pub const STILL_SENDING: &str =
    "The plotter keeps sending data, so FlatCraft cannot ask it for its status.";
/// The most bytes of one chunk on Cameo3+ and Cameo4+ (driving.md section 5).
pub const CHUNK_MAX: usize = 1024;
/// The most bytes of one Cameo12 write (driving.md section 5): a stop is
/// seen between writes, so it answers after at most one small write.
pub const CAMEO12_MAX: usize = 256;
/// The wait between two status questions while waiting for ready.
pub const READY_POLL: Duration = Duration::from_millis(50);
/// How long one wait for ready may take at most (driving.md section 6).
pub const READY_LIMIT: Duration = Duration::from_secs(120);
/// The wait between two questions of the watch after `H` (Cameo12,
/// driving.md section 7, a FlatCraft choice).
pub const END_POLL: Duration = Duration::from_secs(2);
/// The number of no-answers in a row that ends the watch after `H`
/// (driving.md section 7, a FlatCraft choice).
pub const END_SILENT: usize = 6;

/// `NotReady` for any pre-send answer but `0` and `2` (driving.md section 12),
/// and for `1` and `3` on Cameo3+ and Cameo4+.
pub const NOT_READY: &str = "The plotter is not ready. Check that the head is parked on the left.";
/// `NotReady` for the pre-send answer `1` on Cameo12 (driving.md section 12).
pub const NOT_READY_BUSY: &str = "The plotter is still busy with a job.";
/// `NotReady` for the pre-send answer `3` on Cameo12 (driving.md section 12).
pub const NOT_READY_PAUSED: &str =
    "The plotter is paused. Go on or cancel on its touchscreen first.";

/// What the loop is to do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Write these bytes as one write.
    Write(Vec<u8>),
    /// Write `ESC 0x05` as one write, read one reply (at most
    /// [`STATUS_ANSWER`]) and hand it to [`Driver::reply`] or
    /// [`Driver::link_failed`]. A write of the question that times out is
    /// reported as `MaybePartial`, never `Timeout`: `Timeout` means only
    /// "no answer came" (driving.md section 3).
    AskStatus,
    /// Let this time pass, then ask for the next step.
    Wait(Duration),
    /// The job is complete.
    Done,
    /// Cameo12: the whole job went out, and the plotter said it was
    /// cancelled on its touchscreen (driving.md section 7). An end step,
    /// like `Done`.
    CancelledAtPlotter,
    /// Nothing (more) may be sent.
    Refused(Refusal),
}

/// Why nothing (more) may be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The pre-send status said no media is loaded.
    NoMedia,
    /// The pre-send status was not ready; the text is for the person.
    NotReady(String),
    /// The pre-send status question got no answer in time.
    NoAnswer,
    /// The person pressed Stop.
    Stopped,
    /// Anything else; the text is for the person.
    Failed(String),
}

/// What the plotter does while the driver waits for the end of a job
/// (driving.md section 2, `end_watch()`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndWatch {
    /// The whole job went out and the end is not decided yet.
    Cutting,
    /// The plotter was paused on its touchscreen, or cancelled there and the
    /// watch waits for it to be ready.
    Paused,
}

/// The link facts a driver needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DriverConfig {
    /// The link can read replies; `false` is a send-only link.
    pub can_read: bool,
    /// The most bytes one write may carry: the link's transfer buffer for
    /// one write, not the USB packet size. The GPGL driver needs at least
    /// 256 (driving.md section 5); the HPGL driver takes any value and
    /// treats 0 as 1 (driving-hpgl.md section 3).
    pub max_write: usize,
}

/// One job's protocol state machine (driving.md section 2).
pub trait Driver: Send {
    /// The next step. After `Done`, `CancelledAtPlotter` or `Refused` it
    /// returns that same step forever.
    fn next(&mut self) -> Step;
    /// The answer to the open status question, without ETX, spaces kept.
    fn reply(&mut self, text: &str);
    /// The last write or status question failed.
    fn link_failed(&mut self, e: &LinkError);
    /// The person pressed Stop: from now on only `Refused(Stopped)`, or
    /// `Done` once the write with `H` went out (driving.md section 7), or
    /// `CancelledAtPlotter` once the watch after `H` saw a cancel. A stop
    /// during an open `Write` or `AskStatus` waits for its outcome (section 3).
    fn stop(&mut self);
    /// `bytes_out / job length`, from 0.0 to 1.0.
    fn progress(&self) -> f64;
    /// Job bytes handed out in `Write` steps so far, less a write that
    /// failed with `NothingSent`, `Busy` or `Denied` (no byte of it left).
    fn bytes_out(&self) -> usize;
    /// Whether the ready status `0` came after `H` (on Cameo12: in the clean
    /// state of the watch). Always false after `CancelledAtPlotter`.
    fn end_confirmed(&self) -> bool;
    /// Whether the plotter may hold a part of something and needs a reset,
    /// "switch it off and on" (driving.md section 8): a write that failed
    /// other than with `NothingSent`, `Busy` or `Denied`, or (Cameo3+ and
    /// Cameo4+ only) a stop or failure after job bytes. Always false after
    /// `Done` and `CancelledAtPlotter`.
    fn needs_reset(&self) -> bool;
    /// Cameo12: whether the person must press Eject before the next job
    /// (driving.md section 8): after `CancelledAtPlotter`, or a stop or
    /// failure after job bytes when every write went out whole. Never true
    /// together with [`needs_reset`](Driver::needs_reset).
    fn needs_eject(&self) -> bool;
    /// What the plotter does while the end of the job is awaited, `None`
    /// before the write with `H` went out whole and after the end.
    fn end_watch(&self) -> Option<EndWatch>;
}
