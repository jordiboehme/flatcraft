//! Handwriting objects: the strokes of each written line, placed on a page
//! ([`place`]) and made the geometry and the `handwriting.svg` source of an
//! object ([`set`]). The page is the box of the ink: new words keep the size
//! of the letters and the starting point, and the box grows or shrinks.
//!
//! The words become strokes in three steps ([`begin`], [`write`],
//! [`store`]), so nobody waits for the network with the session lock.

mod build;
pub mod hands;
mod layout;
pub mod own;
pub(crate) mod write;
mod writer;

use std::sync::Arc;

pub use build::{letter_mm, set, size_now, size_of, strokes_of};
pub use layout::{Placed, Seat, on_mat, place};
pub use write::{
    Ask, HandwritingDefaults, Job, Pace, Target, Written, begin, plan, sample, store, store_all,
    write, write_all,
};
pub use writer::{Handwriter, LineWriter, ReadModel, Ready, Turn};

/// The distance of two baselines in letter heights at line spacing 1.0.
/// Saved objects rely on it: never change it.
pub const LINE_PITCH: f64 = 2.0;

/// The name of a handwriting's source.
pub const SOURCE_NAME: &str = "handwriting.svg";

/// Refusals.
pub const EMPTY: &str = "Type at least one character.";
pub const UNSUPPORTED: &str = "These characters cannot be written by hand yet: {chars}";
pub const TOO_LONG: &str = "Line {n} is too long. A line holds at most 200 characters.";
pub const TOO_MANY_LINES: &str = "Handwriting holds at most 40 lines.";
pub const SIZE_RANGE: &str = "The size of handwriting must stay between 1 and 500 mm.";
pub const NOT_HANDWRITING: &str = "{id} is not handwriting";
pub const MISSING: &str = "The handwriting model is not here, so FlatCraft cannot write by hand. Install FlatCraft again, or pick a handwriting of your own: you add one in Settings > Handwriting.";
pub const BROKEN: &str = "The handwriting model is damaged, so FlatCraft cannot write by hand. Install FlatCraft again, or pick a handwriting of your own: you add one in Settings > Handwriting.";
pub const OWN_BROKEN: &str = "Your own handwriting model cannot be read. Add its file again in Settings > Handwriting, or pick another hand.";
/// Lines would be written, and their hand is not on this computer or not
/// known.
pub const NO_HAND: &str = "Add it in Settings, or pick another hand.";
/// Somebody else writes: the window, or an agent.
pub const BUSY_WINDOW: &str =
    "FlatCraft is writing something else by hand. Try again when it is done.";
pub const BUSY_AGENT: &str = "An agent is writing by hand right now. Try again when it is done.";
/// What happened while it was written.
pub const GONE: &str = "The handwriting was deleted while FlatCraft wrote, so nothing was changed.";
pub const HAND_GONE: &str =
    "The hand was removed while FlatCraft wrote, so nothing was changed. Pick another hand.";
pub const CHANGED: &str =
    "The words were changed while FlatCraft wrote, so the new writing was not used. Try again.";
pub const CLOSED: &str = "The project was closed while FlatCraft wrote, so nothing was changed.";
pub const STOPPED: &str = "Stopped. The old writing stays.";
/// [`STOPPED`] for a first writing: there is no old one.
pub const STOPPED_FIRST: &str = "Stopped. Nothing was written.";

/// Whether `why` only says that somebody stopped the writing.
pub fn was_stopped(why: &str) -> bool {
    why == STOPPED || why == STOPPED_FIRST
}

/// Why a knife is not its tool, and what to do. The check and the window
/// say the same.
pub const FOR_A_PEN: &str = "Handwriting is made for a pen. A blade only cuts along the strokes.";
pub const VINYL_NEEDS_OFFSET: &str =
    "To cut the words out of vinyl, use Offset: it gives the strokes a thickness.";
/// The way to a pen, before [`VINYL_NEEDS_OFFSET`] in the check.
pub const NEEDS_A_PEN_STEP: &str =
    "To write them with a pen, move them into a step whose tool is a pen.";
/// [`NEEDS_A_PEN_STEP`] while the project has one step: its Tool row in the
/// Job card makes it a pen step, and that draws all that is in it.
pub const NEEDS_A_PEN_ONE_STEP: &str = "To write them with a pen, set Tool to Pen in the Job card in Layout (click on the empty mat), or move them into a new step with a pen.";
/// What handwriting does not take, and why.
pub const CUT_FIXED: &str = "Handwriting is drawn once along its strokes, so its line mode and strokes stay as they are. Convert it to paths to change them.";
pub const NO_SHAPES: &str = "Handwriting has no shapes to edit. Convert it to paths first.";
pub const NO_FILE: &str = "Handwriting has no file to reload.";
/// The note of a break apart.
pub const BROKE: &str = "The handwriting became shapes, one object per stroke.";

/// One written line in letter heights: the baseline is y = 0, down is
/// positive and the ink starts at x = 0.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Strokes {
    /// The pen strokes, each a list of points.
    pub paths: Arc<Vec<Vec<[f64; 2]>>>,
    pub hard_to_read: bool,
}
