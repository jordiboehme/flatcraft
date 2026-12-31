//! The job engine: jobs frozen at the click, run one after another on
//! each machine, with a start check before every knife step. Shared by
//! the window and agents, outside the session lock.

pub mod again;
pub mod check;
pub mod draft;
mod drawn;
pub(crate) mod entry;
pub mod freeze;
pub mod log;
pub mod runner;
pub mod send;
pub mod state;
pub mod stored;
pub mod usb;

pub use freeze::{freeze, snapshot_of};
pub use runner::{JobRunner, TransportFactory};
pub use state::{
    Again, Bounds, Change, ChangeKind, Check, CheckReason, DocAtClick, FrozenJob, FrozenStep,
    JobId, JobPhase, JobState, JobView, Joined, Payload, Setup, SimPlay, StepState, StoredPlan,
    Then, ToolLine,
};
