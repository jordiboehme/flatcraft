//! Roll media: a roll is as wide as the job says and as long as the design.
//!
//! On a roll there are two areas. The limit area (the job's roll width by
//! the longest feed the machine takes) answers "may this go here?" and
//! "where is free room?". The used area (the same width, as long as the
//! design plus [`ROLL_FEED_OUT_MM`]) is what is planned, shown and cut.

use kurbo::Rect;

use crate::session::Session;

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

/// How far a weed box reaches below the design: the largest box margin of
/// the steps with a weed box, 0 without one.
pub fn weed_reach(job: &flatcraft_core::document::JobSettings) -> f64 {
    job.steps
        .iter()
        .filter(|s| s.weed.weed_box)
        .map(|s| s.weed.margin_mm)
        .fold(0.0, f64::max)
}

/// The lowest point of `bounds`, `None` when there are none.
pub fn design_bottom(bounds: impl IntoIterator<Item = Rect>) -> Option<f64> {
    bounds.into_iter().map(|b| b.y1).reduce(f64::max)
}

/// Whether object `o` makes the roll longer: it is shown, and it does not
/// wait under a full Auto group (`waiting` is
/// `Document::overflow_leaves`). Every measure of the design's end uses
/// this rule with the box of what is cut, so the window, the plan and the
/// preview image agree on the length.
pub(crate) fn counts(
    o: &flatcraft_core::document::Object,
    waiting: &std::collections::BTreeMap<
        flatcraft_core::document::ObjectId,
        flatcraft_core::document::ObjectId,
    >,
) -> bool {
    o.visible && !waiting.contains_key(&o.id)
}

/// The lowest point of what is cut of `doc` (see [`counts`]), with the
/// knife `knife`. For a document outside a session.
pub fn document_bottom(
    doc: &flatcraft_core::document::Document,
    knife: crate::cutgeom::Knife,
) -> Option<f64> {
    let waiting = doc.overflow_leaves();
    design_bottom(
        doc.objects
            .iter()
            .filter(|o| counts(o, &waiting))
            .filter_map(|o| crate::commands::placed_bounds(o, knife)),
    )
}

/// The roll of the active document, for the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RollExtent {
    /// The job's roll width.
    pub width_mm: f64,
    /// The widest roll the machine takes.
    pub max_width_mm: f64,
    /// The part of the roll the design uses (see [`used_area`]).
    pub used: Rect,
    /// How far it may grow: the roll width by the longest feed.
    pub limit: Rect,
}

impl RollExtent {
    /// How much of the roll the job uses, from its top edge: the end of
    /// the used area.
    pub fn used_length_mm(&self) -> f64 {
        self.used.y1
    }
}

/// The roll of the active document; `None` on a mat.
pub fn extent(s: &mut Session) -> Option<RollExtent> {
    if !crate::commands::on_roll(s) {
        return None;
    }
    let limit = crate::commands::cutting_area(s).ok()?;
    let used = crate::commands::used_area(s).ok()?;
    let job = &s.doc().document.job;
    let plotter = s.profiles.plotter(&job.plotter_id).ok()?;
    let (media, _) = crate::commands::effective_media(&plotter, job).ok()?;
    Some(RollExtent {
        width_mm: limit.x1 + limit.x0,
        max_width_mm: media.grid.width_mm,
        used,
        limit,
    })
}
