//! GPGL (Silhouette Cameo 1/2) commands, quantizing, job emitter, safety check and decoder.
//!
//! Clean-room: written only from `docs/protocol/gpgl.md`.

pub mod command;
pub mod decode;
pub mod emit;
mod meaning;
pub mod quantize;
pub mod safety;

pub use crate::job::{CheckedJob, EmitPath, EmittedJob, GeometryKind, ListingLine};
pub use command::{DevPoint, EmitError, GpglCommand, Tb50Mode};
pub use decode::{DecodedCommand, decode};
pub use emit::{CutSettings, FEED_BLOCK_ON_A_ROLL, emit_job, emit_job_ending};
pub use safety::{SafetyError, check_safe, check_safe_for, check_safe_fragment};
