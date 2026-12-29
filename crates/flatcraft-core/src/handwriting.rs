//! Words written by hand as pen strokes.

use std::fmt;
use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

use crate::text::Align;

/// The letter sizes a person may ask for, in mm. A resize may
/// lead outside.
pub const SIZE_MM: RangeInclusive<f64> = 1.0..=500.0;

/// The line spacings, 1.0 is the normal one.
pub const LINE_SPACING: RangeInclusive<f64> = 0.5..=3.0;

/// The most lines one handwriting holds.
pub const MAX_LINES: usize = 40;

/// 0 is wild, 1 is neat.
const NEATNESS: RangeInclusive<f64> = 0.0..=1.0;

/// One line of the words.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub words: String,
    /// How many paths of the source are this line's, after those of the
    /// lines before it.
    pub strokes: usize,
    /// What wrote the line, empty for a blank line: the name of the built-in
    /// model, or the id of a hand the person added. 0.5.0 noted the name of
    /// the file such a hand came from.
    pub model: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hard_to_read: bool,
}

/// The hand a handwriting was written with. The model itself is on the
/// computer of the person and never in a project.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandRef {
    /// Tells which one it is, also on another computer.
    pub id: String,
    /// What the person called it when it wrote, and what they call it now
    /// once the project is saved on their computer.
    pub name: String,
}

/// Without the name: it is nobody's business in a log.
impl fmt::Debug for HandRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HandRef")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// The words and settings of a handwriting object. Its source holds the
/// strokes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Handwriting {
    pub lines: Vec<Line>,
    /// The height of a capital letter in mm, without the object's scale.
    pub size_mm: f64,
    pub line_spacing: f64,
    pub align: Align,
    /// 0 (wild) to 1 (neat).
    pub neatness: f64,
    /// The starting point, in mm of the source page.
    pub baseline: [f64; 2],
    /// `None` when nobody picked one: it was written before a handwriting
    /// kept its hand, or saved by such a FlatCraft.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hand: Option<HandRef>,
}

impl Handwriting {
    /// Why this handwriting cannot be kept, as the end of a sentence that
    /// starts "the handwriting '{name}' ". Values out of range are refused,
    /// never clamped.
    pub fn check(&self) -> Result<(), String> {
        let numbers = [
            self.size_mm,
            self.line_spacing,
            self.neatness,
            self.baseline[0],
            self.baseline[1],
        ];
        if !numbers.iter().all(|v| v.is_finite()) {
            return Err("has a value that is not a number.".into());
        }
        if self.lines.is_empty() {
            return Err("has no lines.".into());
        }
        if self.lines.len() > MAX_LINES {
            return Err(format!(
                "has {} lines. It holds at most {MAX_LINES}.",
                self.lines.len()
            ));
        }
        if self.lines.iter().any(|l| l.words.contains(['\n', '\r'])) {
            return Err("has a line break inside a line.".into());
        }
        if self.lines.iter().all(|l| l.words.trim().is_empty()) {
            return Err("has no words.".into());
        }
        // The size after a resize may lie outside `SIZE_MM`.
        if self.size_mm <= 0.0 {
            return Err(format!(
                "has a size of {} mm. It must be more than 0.",
                self.size_mm
            ));
        }
        if !LINE_SPACING.contains(&self.line_spacing) {
            return Err(format!(
                "has a line spacing of {}. It must be 0.5 to 3.",
                self.line_spacing
            ));
        }
        if !NEATNESS.contains(&self.neatness) {
            return Err(format!(
                "has a neatness of {}. It must be 0 to 1.",
                self.neatness
            ));
        }
        Ok(())
    }

    /// All lines, one below the other.
    pub fn words(&self) -> String {
        let lines: Vec<&str> = self.lines.iter().map(|l| l.words.as_str()).collect();
        lines.join("\n")
    }
}
