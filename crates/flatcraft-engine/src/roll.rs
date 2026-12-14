//! Roll media: a roll is as wide as the job says and as long as the design.
//!
//! On a roll there are two areas. The limit area (the job's roll width by
//! the longest feed the machine takes) answers "may this go here?" and
//! "where is free room?". The used area (the same width, as long as the
//! design plus [`ROLL_FEED_OUT_MM`]) is what is planned, shown and cut.

use kurbo::Rect;

/// Roll left below the lowest object, so the end of the design clears the
/// rollers and the material can be cut off.
pub const ROLL_FEED_OUT_MM: f64 = 10.0;

/// The shortest used length of a roll, also for an empty design.
pub const ROLL_MIN_LENGTH_MM: f64 = 50.0;

/// The used part of the roll whose limit area is `limit`, for a design
/// whose lowest point is `design_bottom_mm` (`None`: no design yet).
pub fn used_area(limit: Rect, design_bottom_mm: Option<f64>) -> Rect {
    let shortest = limit.y0 + ROLL_MIN_LENGTH_MM;
    let wanted = design_bottom_mm
        .filter(|b| b.is_finite())
        .map_or(shortest, |b| (b + ROLL_FEED_OUT_MM).max(shortest));
    Rect::new(
        limit.x0,
        limit.y0,
        limit.x1,
        wanted.min(limit.y1).max(limit.y0),
    )
}

/// The lowest point of `bounds`, `None` when there are none.
pub fn design_bottom(bounds: impl IntoIterator<Item = Rect>) -> Option<f64> {
    bounds.into_iter().map(|b| b.y1).reduce(f64::max)
}
