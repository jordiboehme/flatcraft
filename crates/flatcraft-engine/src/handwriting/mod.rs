//! Handwriting objects: the strokes of each written line, placed on a page
//! ([`place`]) and made the geometry and the `handwriting.svg` source of an
//! object ([`set`]). The page is the box a person sees and resizes: new
//! words are fitted into it, only a new size changes it.

mod build;
mod layout;

use std::sync::Arc;

pub use build::{kept_box, set, set_linked, size_now, strokes_of};
pub use layout::{Placed, Seat, on_mat, place};

/// The distance of two baselines in letter heights at line spacing 1.0.
/// Saved objects rely on it: never change it.
pub const LINE_PITCH: f64 = 2.0;

/// The name of a handwriting's source.
pub const SOURCE_NAME: &str = "handwriting.svg";

/// How wide a letter not written yet is, in letter heights.
const ESTIMATED_LETTER: f64 = 0.7;

/// One written line in letter heights: the baseline is y = 0, down is
/// positive and the ink starts at x = 0.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Strokes {
    /// The pen strokes, each a list of points.
    pub paths: Arc<Vec<Vec<[f64; 2]>>>,
    /// The largest x.
    pub width: f64,
    pub hard_to_read: bool,
}

/// What decides how large the letters get.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fit {
    /// Letters of this size in mm; the page becomes the box of the ink.
    Size(f64),
    /// As large as fits into a page of this size in mm.
    Box { width: f64, height: f64 },
}

/// The room `words` will take, about, before they are written: no paths,
/// only a width.
pub fn estimate(words: &str) -> Strokes {
    Strokes {
        width: gargot::line_length(words) as f64 * ESTIMATED_LETTER,
        ..Strokes::default()
    }
}
