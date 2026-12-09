//! The data of a test pattern object: which tests it holds, its size and
//! its force ladder. The geometry is made elsewhere from this.

use std::collections::BTreeSet;
use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

/// True: the force ladder is cut, one run per force after the step that
/// holds the pattern.
pub const LADDER_AVAILABLE: bool = true;

/// One test on the sheet, one switch in the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatternTest {
    Peel,
    Offset,
    Details,
    Mirror,
    RulerX,
    RulerY,
    Tips,
    OvercutPair,
    Circles,
    SCurve,
    ForceLadder,
}

impl PatternTest {
    pub const ALL: [PatternTest; 11] = [
        PatternTest::Peel,
        PatternTest::Offset,
        PatternTest::Details,
        PatternTest::Mirror,
        PatternTest::RulerX,
        PatternTest::RulerY,
        PatternTest::Tips,
        PatternTest::OvercutPair,
        PatternTest::Circles,
        PatternTest::SCurve,
        PatternTest::ForceLadder,
    ];

    /// The test's number on the sheet and in the guide. Both rulers are 5.
    pub fn number(self) -> u8 {
        match self {
            Self::Peel => 1,
            Self::Offset => 2,
            Self::Details => 3,
            Self::Mirror => 4,
            Self::RulerX | Self::RulerY => 5,
            Self::Tips => 6,
            Self::OvercutPair => 7,
            Self::Circles => 8,
            Self::SCurve => 9,
            Self::ForceLadder => 10,
        }
    }

    /// The switch key, as used by commands.
    pub fn key(self) -> &'static str {
        match self {
            Self::Peel => "peel",
            Self::Offset => "offset",
            Self::Details => "details",
            Self::Mirror => "mirror",
            Self::RulerX => "ruler_x",
            Self::RulerY => "ruler_y",
            Self::Tips => "tips",
            Self::OvercutPair => "overcut_pair",
            Self::Circles => "circles",
            Self::SCurve => "s_curve",
            Self::ForceLadder => "force_ladder",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.key() == key)
    }

    /// The label of the switch in the panel.
    pub fn label(self) -> &'static str {
        match self {
            Self::Peel => "1 Peel test",
            Self::Offset => "2 Offset and closure",
            Self::Details => "3 Small details",
            Self::Mirror => "4 Mirror check",
            Self::RulerX => "5 Ruler across",
            Self::RulerY => "5 Ruler along the feed",
            Self::Tips => "6 Sharp tips",
            Self::OvercutPair => "7 Overcut pair",
            Self::Circles => "8 Circles",
            Self::SCurve => "9 S curve",
            Self::ForceLadder => "10 Force ladder",
        }
    }

    /// True if the packer may turn this test by a quarter turn.
    pub fn may_turn(self) -> bool {
        matches!(
            self,
            Self::Peel | Self::Offset | Self::Circles | Self::SCurve
        )
    }
}

/// A named set of switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    PeelTest,
    QuickCheck,
    Everything,
    ForceOnly,
}

impl Preset {
    pub const ALL: [Preset; 4] = [
        Preset::PeelTest,
        Preset::QuickCheck,
        Preset::Everything,
        Preset::ForceOnly,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::PeelTest => "Peel test",
            Self::QuickCheck => "Quick check",
            Self::Everything => "Everything",
            Self::ForceOnly => "Force only",
        }
    }

    /// The switches this preset turns on. The force ladder is left out
    /// while it is not `ladder_available`.
    pub fn tests(self, ladder_available: bool) -> BTreeSet<PatternTest> {
        use PatternTest::*;
        let mut tests: BTreeSet<PatternTest> = match self {
            Self::PeelTest => [Peel].into(),
            Self::QuickCheck => [Peel, Offset, Details, Mirror, RulerX, Tips].into(),
            Self::Everything => PatternTest::ALL.into(),
            Self::ForceOnly => [Peel, ForceLadder].into(),
        };
        if !ladder_available {
            tests.remove(&ForceLadder);
        }
        tests
    }

    /// The preset whose switches equal `tests`, if any: the first in
    /// [`Preset::ALL`], so without the ladder the peel test alone is Peel
    /// test, not Force only.
    pub fn matching(tests: &BTreeSet<PatternTest>, ladder_available: bool) -> Option<Preset> {
        Self::ALL
            .into_iter()
            .find(|p| p.tests(ladder_available) == *tests)
    }
}

/// The side of the page the person set last, in mm. The other side is
/// worked out, never stored.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum PatternSize {
    #[serde(rename = "width_mm")]
    Width(f64),
    #[serde(rename = "height_mm")]
    Height(f64),
}

/// A row of squares, each cut at its own force.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ladder {
    pub start_force: u8,
    pub step: u8,
    pub count: u8,
}

impl Ladder {
    pub const COUNT: RangeInclusive<u8> = 2..=7;
    pub const STEP: RangeInclusive<u8> = 1..=10;

    /// The force of each square, lowest first.
    pub fn forces(&self) -> Vec<u8> {
        (0..self.count)
            .map(|i| self.start_force.saturating_add(self.step.saturating_mul(i)))
            .collect()
    }

    /// Refuses values outside the ranges, or a top force above the
    /// plotter's range. Never clamps.
    pub fn check(&self, force_range: [u8; 2]) -> Result<(), String> {
        let [lo, hi] = force_range;
        if !Self::COUNT.contains(&self.count) {
            return Err(format!(
                "The ladder needs {} to {} squares, not {}.",
                Self::COUNT.start(),
                Self::COUNT.end(),
                self.count
            ));
        }
        if !Self::STEP.contains(&self.step) {
            return Err(format!(
                "The ladder step must be {} to {}, not {}.",
                Self::STEP.start(),
                Self::STEP.end(),
                self.step
            ));
        }
        if !(lo..=hi).contains(&self.start_force) {
            return Err(format!(
                "The ladder start force must be {lo} to {hi}, not {}.",
                self.start_force
            ));
        }
        let top = u32::from(self.start_force) + u32::from(self.step) * u32::from(self.count - 1);
        if top > u32::from(hi) {
            return Err(format!(
                "The ladder would reach force {top}, but the plotter's highest force is {hi}. Lower the start force, the step or the number of squares."
            ));
        }
        Ok(())
    }

    /// Seven squares `step` apart around `suggestion` (three below, three
    /// above), held inside `force_range`: a start below the range moves up
    /// to its low end, a top above it moves the start down. When even that
    /// does not fit, the count shrinks (at least 2). Used by the force
    /// ladder of the material database (spec Part 5, "Cut a force ladder").
    pub fn around(suggestion: u8, step: u8, force_range: [u8; 2]) -> Ladder {
        let [lo, hi] = force_range.map(i32::from);
        let step = step.max(1);
        let st = i32::from(step);
        let mut start = (i32::from(suggestion) - 3 * st).max(lo);
        if start + 6 * st > hi {
            start = (hi - 6 * st).max(lo);
        }
        let count = if start + 6 * st > hi {
            ((hi - start) / st + 1).clamp(2, 7)
        } else {
            7
        };
        Ladder {
            start_force: start as u8,
            step,
            count: count as u8,
        }
    }

    /// Five squares, two apart, starting 4 below the material's force, held
    /// so the top stays inside `force_range`. When the range is too narrow
    /// the step shrinks to 1, then the count down to 2. If even that does not
    /// fit (`hi == lo`), the result is `{lo, 1, 2}` and `check` refuses it
    /// with the message that the ladder would pass the highest force.
    pub fn default_for(material_force: u8, force_range: [u8; 2]) -> Ladder {
        let [lo, hi] = force_range;
        let fits = |step: u8, count: u8| {
            u32::from(lo) + u32::from(step) * u32::from(count - 1) <= u32::from(hi)
        };
        let (step, count) = [(2u8, 5u8), (1, 5), (1, 4), (1, 3), (1, 2)]
            .into_iter()
            .find(|&(step, count)| fits(step, count))
            .unwrap_or((1, 2));
        let span = step * (count - 1);
        let highest_start = hi.saturating_sub(span).max(lo);
        Ladder {
            start_force: material_force.saturating_sub(4).clamp(lo, highest_start),
            step,
            count,
        }
    }
}

/// What makes a test pattern object: the tests, the size and the ladder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TestPattern {
    pub tests: BTreeSet<PatternTest>,
    pub size: PatternSize,
    pub ladder: Ladder,
}
