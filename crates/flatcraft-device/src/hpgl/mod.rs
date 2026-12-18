//! HPGL file commands, emitter and safety check. Clean-room: written only from `docs/protocol/hpgl.md`.

pub mod command;
pub mod emit;
pub mod safety;

pub use command::{HpPoint, HpglCommand};
pub use emit::emit_job;
pub use safety::{check_safe, split_commands};

/// The most points a `PA` holds in the plain and pen select forms (hpgl.md section 5).
pub const MAX_PA_POINTS: usize = 16;
/// The one padding byte at the end of every job (hpgl.md section 5, "Padding").
pub const PADDING: u8 = b' ';
/// The most digits of one number (hpgl.md section 8).
pub const MAX_DIGITS: usize = 7;
