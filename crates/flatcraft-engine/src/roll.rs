//! Roll media: a roll is as wide as the job says and as long as the design.
//!
//! On a roll there are two areas. The limit area (the job's roll width by
//! the longest feed the machine takes) answers "may this go here?" and
//! "where is free room?". The used area (the same width, as long as the
//! design plus [`ROLL_FEED_OUT_MM`]) is what is planned, shown and cut.

use kurbo::Rect;

use crate::session::Session;
use crate::start::Edge;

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
    /// The end of the drawn sheet, from the top edge.
    pub length_mm: f64,
    /// The end where the cut begins. The roll goes on at the other one.
    pub edge: Edge,
}

impl RollExtent {
    /// How much of the roll the job uses, from its top edge: the end of
    /// the used area.
    pub fn used_length_mm(&self) -> f64 {
        self.used.y1
    }
}

/// The roll of the active document; `None` on a mat. The window asks for
/// it every frame, so it looks the plotter up once.
pub fn extent(s: &mut Session) -> Option<RollExtent> {
    let job = &s.doc().document.job;
    let plotter = s.profiles.plotter(&job.plotter_id).ok()?;
    let (media, _) = crate::commands::effective_media(&plotter, job).ok()?;
    if !media.is_roll() {
        return None;
    }
    let limit = plotter.cutting_area_for(&media.id, job.roll_width_mm)?;
    let max_width_mm = media.grid.width_mm;
    let reach = weed_reach(job);
    let knife = crate::commands::knife_of_plotter(&plotter);
    let bottom = crate::commands::design_bottom_with(s, knife);
    let used = used_area(limit, bottom.map(|b| b + reach));
    Some(RollExtent {
        width_mm: limit.x1 + limit.x0,
        max_width_mm,
        used,
        limit,
        length_mm: used.y1 + limit.y0,
        edge: crate::start::edge(&plotter),
    })
}

/// `media` cut to the part of it a job uses: on a roll, as wide as the
/// job's roll and as long as the used length, from the used area `used`
/// (app mm, which starts after the roll's inset); the inset is added
/// back on the far side, and the grid origin around it. A mat comes back
/// as it is. The preview shows this medium, and on a plotter that
/// mirrors it is the mirror rect ([`cut_media`]).
pub fn job_media(media: &flatcraft_device::Media, used: Rect) -> flatcraft_device::Media {
    let mut m = media.clone();
    if !m.is_roll() {
        return m;
    }
    // The roll keeps its inset on every side.
    m.grid.width_mm = used.x1 + used.x0;
    m.grid.height_mm = used.y1 + used.y0;
    m.width_mm = m.grid.width_mm + m.grid.origin_x_mm;
    m.height_mm = m.grid.height_mm + m.grid.origin_y_mm;
    m
}

/// Whether `plotter` mirrors a job on `media` across the job's own roll
/// (hpgl.md section 2, "Mirror rect on a roll"): `media` is a roll and
/// the plotter mirrors an axis.
pub fn mirrors_on_roll(
    plotter: &flatcraft_device::PlotterProfile,
    media: &flatcraft_device::Media,
) -> bool {
    media.is_roll() && (plotter.axis.mirror_x || plotter.axis.mirror_y)
}

/// The medium the app-to-device transform of `plotter` uses for a job on
/// `media` whose used area is `used`: on a roll of a plotter that mirrors,
/// the job's roll ([`job_media`]), so the mirror, the coordinate limits
/// and the device home (where travel starts) all lie on the roll that is
/// really in the cutter. Anywhere else `media` as the preset has it, so
/// a job without a mirror is cut exactly as before. The plan, the
/// emitter, the simulator and the preview all take it from here.
pub fn cut_media(
    plotter: &flatcraft_device::PlotterProfile,
    media: &flatcraft_device::Media,
    used: Rect,
) -> flatcraft_device::Media {
    if mirrors_on_roll(plotter, media) {
        job_media(media, used)
    } else {
        media.clone()
    }
}

/// `media` cut to the roll a job uses that starts at the origin: `width_mm`
/// wide (the job's roll) and as long as `start` says, the grid origin
/// around it. Unlike [`job_media`] it adds no inset: at the start edges
/// such a job has none.
pub fn moved_media(
    media: &flatcraft_device::Media,
    width_mm: f64,
    start: &crate::start::Start,
) -> flatcraft_device::Media {
    let mut m = media.clone();
    m.grid.width_mm = width_mm;
    m.grid.height_mm = start.length_mm;
    m.width_mm = m.grid.width_mm + m.grid.origin_x_mm;
    m.height_mm = m.grid.height_mm + m.grid.origin_y_mm;
    m
}

/// The end of the whole design of `doc` on the roll, the weed box reach
/// included, as the preview measures it, when `plotter` mirrors on the
/// document's roll; `None` otherwise or for an empty design. Every step
/// of a job, and a one-off send of a part of it, keeps the whole
/// document's end, so each mirrors across the same roll and lands where
/// the whole cut puts it.
pub fn mirror_end(
    doc: &flatcraft_core::document::Document,
    plotter: &flatcraft_device::PlotterProfile,
) -> Option<f64> {
    let (media, _) = crate::commands::effective_media(plotter, &doc.job).ok()?;
    if !mirrors_on_roll(plotter, media) {
        return None;
    }
    let bottom = document_bottom(doc, crate::commands::knife_of_plotter(plotter))?;
    Some(bottom + weed_reach(&doc.job))
}
