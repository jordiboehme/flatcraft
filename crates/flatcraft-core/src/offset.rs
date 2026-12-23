//! The data of a linked outline: the settings and sources of an object that
//! is an outline at a distance around other objects.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::document::{CutOptions, ObjectId};
use crate::geometry::CutPath;

/// The distance range in mm. Out of range is refused, never clamped.
pub const DISTANCE_MM: std::ops::RangeInclusive<f64> = 0.1..=40.0;

/// Which side of a shape the outline lies on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    #[default]
    Outside,
    Inside,
    Both,
}

impl Side {
    pub fn key(self) -> &'static str {
        match self {
            Side::Outside => "outside",
            Side::Inside => "inside",
            Side::Both => "both",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Side::Outside => "Outside",
            Side::Inside => "Inside",
            Side::Both => "Both sides",
        }
    }
}

/// How the outline turns at a corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Corners {
    #[default]
    Round,
    Sharp,
}

impl Corners {
    pub fn key(self) -> &'static str {
        match self {
            Corners::Round => "round",
            Corners::Sharp => "sharp",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Corners::Round => "Round",
            Corners::Sharp => "Sharp",
        }
    }
}

/// How the outline of a line looks where the line ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ends {
    /// A half circle past the end.
    #[default]
    Round,
    /// Past the end by the distance, with corners.
    Square,
    /// Exactly where the line stops.
    Flat,
}

impl Ends {
    pub fn key(self) -> &'static str {
        match self {
            Ends::Round => "round",
            Ends::Square => "square",
            Ends::Flat => "flat",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Ends::Round => "Round",
            Ends::Square => "Square",
            Ends::Flat => "Flat",
        }
    }
}

/// One object the outline follows. A struct so that another kind of
/// reference can join it without changing what is here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OffsetSource {
    pub object: ObjectId,
}

/// What the outline was last made from, so a change can be told from none.
/// Never saved and never part of a comparison.
#[derive(Debug, Clone, Default)]
pub struct Basis(pub Option<Built>);

impl PartialEq for Basis {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// The inputs and findings of the last build.
#[derive(Debug, Clone)]
pub struct Built {
    pub sources: Vec<SourceAt>,
    pub facts: Facts,
    /// The outline's transform as the last build or carry wrote it, so a
    /// command that changed nothing leaves the outline alone.
    pub transform: crate::transform::Transform,
}

/// One source as it was when the outline was built.
#[derive(Debug, Clone)]
pub struct SourceAt {
    pub id: ObjectId,
    pub placement: kurbo::Affine,
    pub geometry: Arc<Vec<CutPath>>,
    pub cut: CutOptions,
}

/// What the last build found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    pub vanished: bool,
    pub parts_lost: usize,
}

/// The settings and sources of a linked outline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Offset {
    pub sources: Vec<OffsetSource>,
    pub distance_mm: f64,
    pub side: Side,
    pub corners: Corners,
    /// `None`: an outline from before 0.5.0, whose ends follow its corners
    /// ([`Offset::ends_shown`]). It is kept, so its rings stay as they are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends: Option<Ends>,
    pub fill_holes: bool,
    pub cut_original: bool,
    #[serde(skip)]
    pub basis: Basis,
}

impl Offset {
    pub fn source_ids(&self) -> Vec<ObjectId> {
        self.sources.iter().map(|s| s.object).collect()
    }

    /// The ends the outline has: set, or by its corners.
    pub fn ends_shown(&self) -> Ends {
        self.ends.unwrap_or(match self.corners {
            Corners::Round => Ends::Round,
            Corners::Sharp => Ends::Square,
        })
    }

    /// Refuses no sources, a repeated source, and a distance that is not
    /// finite or not in [`DISTANCE_MM`].
    pub fn check(&self) -> Result<(), String> {
        if self.sources.is_empty() {
            return Err("an outline needs at least one source".into());
        }
        for (i, s) in self.sources.iter().enumerate() {
            if self.sources[..i].iter().any(|t| t.object == s.object) {
                return Err(format!("source {} is listed twice", s.object.0));
            }
        }
        if !self.distance_mm.is_finite() || !DISTANCE_MM.contains(&self.distance_mm) {
            return Err(format!(
                "distance_mm must be from {} to {}; it was {}",
                DISTANCE_MM.start(),
                DISTANCE_MM.end(),
                self.distance_mm
            ));
        }
        Ok(())
    }
}
