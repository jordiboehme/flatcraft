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
