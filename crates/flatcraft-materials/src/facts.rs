//! The physical facts of a material that several crates share: corner mode,
//! picker group, mat tack, cut intent and the thickness band.

use serde::{Deserialize, Serialize};

/// What host knife compensation does at a sharp corner of this material.
/// In files: `corner_mode = "Arc"` or
/// `corner_mode = { LiftOvershoot = { overshoot_mm = 0.1 } }`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum CornerModeSpec {
    /// The blade swivels around the corner point while it stays down.
    #[default]
    Arc,
    /// The blade cuts `overshoot_mm` past the corner, lifts, and starts the
    /// next line fresh. Only where the overshoot lands in waste; every other
    /// corner gets the arc.
    LiftOvershoot { overshoot_mm: f64 },
}

/// The groups of the material picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterialGroup {
    /// Adhesive vinyl on a backing sheet.
    Vinyl,
    /// Heat transfer vinyl, cut from the back.
    IronOn,
    /// Paper, cardstock, kraft, vellum and sticker paper.
    PaperAndCard,
    /// Films, clings, magnet sheets and every material without a group.
    #[default]
    Other,
}

impl MaterialGroup {
    /// The picker order.
    pub const ALL: [MaterialGroup; 4] = [
        MaterialGroup::Vinyl,
        MaterialGroup::IronOn,
        MaterialGroup::PaperAndCard,
        MaterialGroup::Other,
    ];

    /// The heading in the material picker.
    pub fn label(self) -> &'static str {
        match self {
            MaterialGroup::Vinyl => "Vinyl",
            MaterialGroup::IronOn => "Iron-on",
            MaterialGroup::PaperAndCard => "Paper and card",
            MaterialGroup::Other => "Film and other",
        }
    }
}

/// How sticky a cutting mat a material wants. A recommendation only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatTack {
    /// A light grip: thin paper and vellum come off without tearing.
    Light,
    /// The everyday grip for vinyl, iron-on and most card.
    #[default]
    Standard,
    /// A strong grip for heavy card and stiff sheets that would shift.
    Strong,
}

impl MatTack {
    pub const ALL: [MatTack; 3] = [MatTack::Light, MatTack::Standard, MatTack::Strong];

    pub fn label(self) -> &'static str {
        match self {
            MatTack::Light => "Light",
            MatTack::Standard => "Standard",
            MatTack::Strong => "Strong",
        }
    }
}

/// How far a material is cut: through the material but not its backing, or
/// all the way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CutIntent {
    /// Through the material, not the backing.
    Kiss,
    /// All the way through.
    Through,
}

/// A measure that is one number or a low-high band. In files: `70` or
/// `[50, 110]`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Band {
    One(f64),
    Range([f64; 2]),
}

impl Band {
    /// The geometric middle `sqrt(lo * hi)`; a single value is its own middle.
    pub fn middle(&self) -> f64 {
        match *self {
            Band::One(v) => v,
            Band::Range([lo, hi]) => (lo * hi).sqrt(),
        }
    }

    /// The lowest and highest value.
    pub fn bounds(&self) -> (f64, f64) {
        match *self {
            Band::One(v) => (v, v),
            Band::Range([lo, hi]) => (lo, hi),
        }
    }
}
