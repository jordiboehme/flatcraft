//! How the lines of an object are cut: solid, as a fold or tear-off
//! perforation, dashed, or not at all. An object has one style, and single
//! rings can differ from it. Plain data, shared by linked copies.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::geometry::CutPath;
use crate::shapes::RingKey;

/// The shortest and longest dash or gap, in mm.
const MIN_LENGTH_MM: f64 = 0.1;
const MAX_LENGTH_MM: f64 = 100.0;
/// A dash pattern has between this many lengths and that many.
const MIN_PATTERN: usize = 2;
const MAX_PATTERN: usize = 16;

pub const LENGTH_RANGE: &str = "A dash or gap is 0.1 to 100 mm long.";
pub const PATTERN_RANGE: &str =
    "A dash pattern has 2 to 16 lengths, an even number: dash, gap, dash, gap.";
pub const NOT_A_NUMBER: &str = "A line style length is not a number.";

/// How a line is cut.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LineStyle {
    /// A solid cut.
    #[default]
    Cut,
    /// Long cuts with short gaps, to fold along.
    Fold { cut_mm: f64, gap_mm: f64 },
    /// A cut and a gap to tear along.
    TearOff { cut_mm: f64, gap_mm: f64 },
    /// A pattern of dash, gap, dash, gap, ... repeated along the line.
    Dashed {
        pattern_mm: Vec<f64>,
        #[serde(default)]
        offset_mm: f64,
    },
    /// Not cut at all.
    None,
}

impl LineStyle {
    pub fn fold() -> Self {
        Self::Fold {
            cut_mm: 1.0,
            gap_mm: 2.0,
        }
    }

    pub fn tear_off() -> Self {
        Self::TearOff {
            cut_mm: 2.0,
            gap_mm: 0.5,
        }
    }

    pub fn dashed() -> Self {
        Self::Dashed {
            pattern_mm: vec![3.0, 2.0],
            offset_mm: 0.0,
        }
    }

    /// The name in files and commands.
    pub fn key(&self) -> &'static str {
        match self {
            Self::Cut => "cut",
            Self::Fold { .. } => "fold",
            Self::TearOff { .. } => "tear_off",
            Self::Dashed { .. } => "dashed",
            Self::None => "none",
        }
    }

    /// The name people read.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Cut => "Solid",
            Self::Fold { .. } => "Fold",
            Self::TearOff { .. } => "Tear-off",
            Self::Dashed { .. } => "Dashed",
            Self::None => "None",
        }
    }

    pub fn is_cut(&self) -> bool {
        matches!(self, Self::Cut)
    }

    /// Refuses a length out of range, a pattern of the wrong size and a
    /// number that is not finite, with the message to show.
    pub fn check(&self) -> Result<(), String> {
        let lengths: &[f64] = match self {
            Self::Cut | Self::None => return Ok(()),
            Self::Fold { cut_mm, gap_mm } | Self::TearOff { cut_mm, gap_mm } => &[*cut_mm, *gap_mm],
            Self::Dashed {
                pattern_mm,
                offset_mm,
            } => {
                if !offset_mm.is_finite() || pattern_mm.iter().any(|v| !v.is_finite()) {
                    return Err(NOT_A_NUMBER.into());
                }
                let n = pattern_mm.len();
                if !(MIN_PATTERN..=MAX_PATTERN).contains(&n) || n % 2 != 0 {
                    return Err(PATTERN_RANGE.into());
                }
                pattern_mm
            }
        };
        if lengths.iter().any(|v| !v.is_finite()) {
            return Err(NOT_A_NUMBER.into());
        }
        if lengths
            .iter()
            .any(|v| !(MIN_LENGTH_MM..=MAX_LENGTH_MM).contains(v))
        {
            return Err(LENGTH_RANGE.into());
        }
        Ok(())
    }

    /// The shortest cut (dash) of a perforating style; `None` for a solid
    /// or absent line.
    pub fn shortest_cut_mm(&self) -> Option<f64> {
        match self {
            Self::Fold { cut_mm, .. } | Self::TearOff { cut_mm, .. } => Some(*cut_mm),
            Self::Dashed { pattern_mm, .. } => {
                pattern_mm.iter().step_by(2).copied().reduce(f64::min)
            }
            Self::Cut | Self::None => None,
        }
    }
}

/// Which line an exception is for: a ring of a traced or imported shape,
/// found again by its key, or the place of a ring in a basic shape.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RingId {
    Ring(RingKey),
    Index(usize),
}

/// One line that differs from the style of its object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LineException {
    #[serde(flatten)]
    pub at: RingId,
    pub style: LineStyle,
}

/// What the exceptions were last applied to, so a change can be told from
/// none. Never saved and never part of a comparison.
#[derive(Debug, Clone, Default)]
pub struct StyleBasis(pub Option<Arc<Vec<CutPath>>>);

impl PartialEq for StyleBasis {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// The exceptions of one object, at most one per line.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LineStyles {
    pub list: Vec<LineException>,
    #[serde(skip)]
    pub basis: StyleBasis,
}

impl LineStyles {
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn get(&self, at: &RingId) -> Option<&LineStyle> {
        self.list.iter().find(|e| e.at == *at).map(|e| &e.style)
    }

    /// Sets the style of one line; `None`, or a style equal to the one of
    /// the object, removes the exception.
    pub fn set(&mut self, at: RingId, style: Option<LineStyle>, object: &LineStyle) {
        self.list.retain(|e| e.at != at);
        if let Some(style) = style.filter(|s| s != object) {
            self.list.push(LineException { at, style });
        }
    }

    /// Drops every exception that now equals the style of the object.
    pub fn drop_equal_to(&mut self, object: &LineStyle) {
        self.list.retain(|e| e.style != *object);
    }
}
