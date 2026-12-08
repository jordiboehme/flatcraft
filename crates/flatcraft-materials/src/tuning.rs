//! Every tolerance and weight marked "(tuning)" in the design lives here, in
//! one place, so it can be changed without hunting. Later tasks add them.

/// Own cut on this very machine.
pub const W_OWN_SAME: f64 = 1.0;
/// Own cut on another machine of the person, same machine model.
pub const W_OWN_OTHER_SAME_MODEL: f64 = 0.7;
/// Own cut on a different machine model, translated.
pub const W_OWN_OTHER_MODEL: f64 = 0.5;
/// Report, same machine model.
pub const W_REPORT_SAME_MODEL: f64 = 0.5;
/// Report, different machine model, translated.
pub const W_REPORT_OTHER_MODEL: f64 = 0.35;
/// A report counted for its type only.
pub const X_TYPE_ONLY: f64 = 0.3;
/// A value translated outside the anchors of the mapping.
pub const X_EXTRAPOLATED: f64 = 0.5;
/// An own cut loses half its weight per this many days, down to the floor.
pub const AGE_HALF_LIFE_DAYS: f64 = 365.0;
/// The least an old own cut weighs, as a share of its base weight.
pub const AGE_FLOOR: f64 = 0.5;
/// The cuts of one report weigh at most this much together.
pub const REPORT_CAP: f64 = 2.0;
/// Own wins: the community total in a pool is at most `OWN_WINS_NUM / (1 + W_own)`.
pub const OWN_WINS_NUM: f64 = 6.0;
/// A cut is in a pool when its thickness or grammage is within this factor of the reference.
pub const THICKNESS_FACTOR: f64 = 1.5;

// The fit (spec Part 3).

/// Slope s of the two edges, in ln grams.
pub const SLOPE: f64 = 0.10;
/// Mislabel allowance of community cuts.
pub const LAMBDA: f64 = 0.05;
/// The start prior's low edge, from the start force in ln grams.
pub const START_L: f64 = -0.29;
/// The start prior's high edge, from the start force in ln grams.
pub const START_U: f64 = 0.54;
/// Standard deviation of both start prior edges.
pub const START_SD: f64 = 0.40;
/// The edges are at least this far apart (U - L).
pub const MIN_WIDTH: f64 = 0.05;
/// How far a product's prior is widened from its type's fit.
pub const TAU: f64 = 0.15;
/// Grid step in ln grams, before it grows.
pub const GRID_STEP: f64 = 0.03;
/// Most points on one grid axis.
pub const GRID_MAX: usize = 160;
/// Grid margin around the data and the prior means.
pub const GRID_PAD: f64 = 1.0;
/// Lowest grid value: ln 1 g.
pub const LN_MIN: f64 = 0.0;
/// Highest grid value: ln 5000 g.
pub const LN_MAX: f64 = 8.517_193_191_416_238;
/// Too deep costs this many times a too shallow.
pub const KAPPA: f64 = 2.0;
/// The working range keeps units with at least this chance of working ...
pub const RANGE_ABS: f64 = 0.5;
/// ... and at least this share of the chance at the suggestion.
pub const RANGE_REL: f64 = 0.8;
/// A range wider than T (the larger of this share of the suggested grams ...
pub const T_REL: f64 = 0.30;
/// ... and this many machine units around the suggestion) is "wide".
pub const T_UNITS: u8 = 2;
/// Weight from which a pool is well tested (and own weight for dialled in).
pub const WELL_TESTED_WEIGHT: f64 = 3.0;
/// Own edge cuts must lie within this many machine units of the range ends.
pub const DIALLED_UNITS: u8 = 2;
/// Half the span of a force ladder, in ln grams.
pub const LADDER_HALF: f64 = 0.35;
