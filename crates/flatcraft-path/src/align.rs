//! The place for the alignment cut: a short straight cut in the waste,
//! before the first path, that turns a drag blade into a known direction.
//!
//! The blade trails behind its holder, and nobody knows where it points
//! when a job starts. Without this cut it turns on the first path and
//! leaves a small tail there.
//!
//! The cut may only lie in material that is thrown away. So every rule
//! here errs on that side: when no spot is surely free, or when looking
//! for one takes too much work (counted, not timed), there is no cut, and
//! that is a normal result.

use std::f64::consts::{FRAC_PI_4, TAU};
use std::sync::Arc;

use flatcraft_core::document::ObjectId;
use kurbo::{Point, Rect, Vec2};

use crate::containment::{KeepMode, KeptMaterial, Regions};
use crate::grid::{CELL_MM, SegmentGrid};
use crate::knife::{self, Compensation, HostSettings};
use crate::plan::{
    self, ASSUMED_START_HEADING, AlignmentStroke, PathRef, PipelineSettings, PlacedPath, Toolpath,
};
use crate::quantize::DeviceGrid;
use crate::weed;

// The check of a stored job takes these three as its limits, and lets a cut
// in the strip before the job ([`StartStrip`]) be farther away
// (`jobs/again.rs` of flatcraft-engine). A shorter cut or reach, or more
// free material, refuses the jobs people have on disk: give the check limits
// of its own then.

/// How long the cut is, mm. \[A\] After 4 mm a blade that pointed 170
/// degrees wrong is off by 0.2.
pub const ALIGN_MM: f64 = 4.0;

/// Free material around the cut, mm: to every cut, open line and weed
/// line, to kept material and to the edge of the cutting area.
pub const ALIGN_CLEAR_MM: f64 = 1.0;

/// How far from the first path's start the cut may end, mm.
pub const ALIGN_REACH_MM: f64 = 20.0;

/// The nearest ring of places round the first path's start, mm. The next
/// ones follow every millimetre up to [`ALIGN_REACH_MM`].
const FIRST_RING_MM: u32 = 2;

/// Places on each ring.
const PLACES: u32 = 16;

/// The directions tried at each place, in eighths of a turn from the
/// direction of the first path.
const TURNS: [i32; 5] = [0, 1, -1, 2, -2];

/// What an eighth of a turn costs, in mm of distance: a cut in the
/// direction of the first path leaves the blade ready for it.
const TURN_COST_MM: f64 = 2.0;

/// The cut never turns farther than this from the assumed heading: the
/// rounding and the simulator would take a cut against it for a push
/// ([`crate::model::PUSHED_DEG`], less what rounding a 4 mm cut turns it).
const MAX_TURN_DEG: f64 = 135.0;

/// The spacing of the checks along the cut, mm.
const CHECK_STEP_MM: f64 = 0.25;

/// The most work a search may take, counted in cells and segments looked
/// at. When it is used up, the best spot found by then counts, and a
/// crowded sheet without one gets no cut.
const MAX_WORK: u64 = 2_000_000;

/// A coordinate farther out than this, or one that is no number, is broken
/// input, mm. Nothing near a spot can be measured against it, so there is
/// no cut.
const FARTHEST_MM: f64 = 1e6;

/// The empty strip between the start edges of a roll and a job that starts at
/// the origin: what lies in it is waste, however far the first path is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StartStrip {
    /// The corner of the cutting area where the knife waits.
    pub corner: Point,
    /// The room between the edge across the roll and the job, mm.
    pub along_mm: f64,
    /// The room between the edge at the side and the job, mm.
    pub across_mm: f64,
}

impl StartStrip {
    /// Its two arms in `area`: before the job along the feed, and beside it.
    fn arms(&self, area: Rect) -> [Rect; 2] {
        let to = |at: f64, lo: f64, hi: f64, mm: f64| {
            if at - lo <= hi - at { at + mm } else { at - mm }
        };
        let c = self.corner;
        let y = to(c.y, area.y0, area.y1, self.along_mm);
        let x = to(c.x, area.x0, area.x1, self.across_mm);
        [
            Rect::new(area.x0, c.y.min(y), area.x1, c.y.max(y)),
            Rect::new(c.x.min(x), area.y0, c.x.max(x), area.y1),
        ]
    }
}

/// Whether a plan starts with an alignment stroke.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Alignment {
    /// It was not asked for, or there is no blade offset to turn against.
    #[default]
    NotAsked,
    /// The plan starts with one.
    Cut,
    /// There is no free spot near the start of the first path.
    NoRoom,
}

/// Another step of the job on the same sheet. What is waste for one step
/// can be part of the finished piece of another: a sticker's inner lines
/// are cut lightly first, and its outline in the next step.
#[derive(Debug, Clone, PartialEq)]
pub struct OtherStep {
    /// Everything it cuts or draws, weed lines too.
    pub paths: Vec<Toolpath>,
    /// What it keeps.
    pub kept: Arc<KeptMaterial>,
}

impl OtherStep {
    /// The step that cuts or draws `input` with the settings `s`
    /// ([`crate::plan_with_regions`]), on the sheet `sheet`. It has the
    /// lines of its plan and costs much less than one.
    pub fn of(input: &[PlacedPath], s: &PipelineSettings, regions: &Regions, sheet: Rect) -> Self {
        let (paths, kept) = plan::lines_and_kept(input, s, regions, sheet);
        Self {
            paths,
            kept: Arc::new(kept),
        }
    }

    /// Outlines nobody cuts as rings: a card cut in dashes, or drawn as
    /// several lines ([`crate::touching`]). What lies in any of them is kept.
    pub fn outlines(rings: Vec<Vec<Point>>, sheet: Rect) -> Self {
        let rings: Vec<Toolpath> = rings
            .into_iter()
            .enumerate()
            .map(|(i, mut ring)| {
                ring.extend(ring.first().copied());
                // Each is an object of its own: one inside another is no
                // hole.
                let source = PathRef {
                    object: ObjectId(i as u64),
                    path_index: 0,
                };
                Toolpath::new(ring, true, source)
            })
            .collect();
        Self {
            paths: Vec::new(),
            kept: Arc::new(KeptMaterial::from_toolpaths(
                &rings,
                |_| KeepMode::Pieces,
                sheet,
            )),
        }
    }
}

/// The free spot for the alignment cut nearest to the start of the first
/// of `paths`, `None` when there is none.
///
/// `paths` is the whole step in cut order and `kept` what it keeps,
/// `others` the other steps on the same sheet. `area` is the cutting area,
/// `host` says how far the blade is off its holder and which device units
/// the cut is rounded to, and `heading` is the direction the blade is
/// assumed to point to.
///
/// The cut ends on a ring round that start and goes in the direction of
/// the first path, or 45 or 90 degrees to a side of it, where that is
/// nearer. The distance and the turn are weighed against each other, and
/// the first of equals wins, so the same design always gets the same spot.
pub fn place(
    paths: &[Toolpath],
    kept: &KeptMaterial,
    others: &[OtherStep],
    area: Rect,
    host: &HostSettings,
    heading: Vec2,
) -> Option<AlignmentStroke> {
    search(
        paths,
        kept,
        others,
        area,
        host,
        heading,
        &mut Work::default(),
    )
}

/// The alignment stroke of a plan of `paths` with the settings `s`, and
/// what to report about it. A stroke set by hand wins.
pub(crate) fn stroke_for(
    paths: &[Toolpath],
    kept: &KeptMaterial,
    s: &PipelineSettings,
) -> (Option<AlignmentStroke>, Alignment) {
    if s.alignment_stroke.is_some() {
        return (s.alignment_stroke, Alignment::Cut);
    }
    let host = match &s.compensation {
        Compensation::Host(h) if s.align && h.offset_mm > 0.0 => h,
        _ => return (None, Alignment::NotAsked),
    };
    let (others, area, heading) = (&s.other_steps, s.cutting_area, s.start_heading);
    let near = place(paths, kept, others, area, host, heading);
    let found = near.or_else(|| {
        let mut work = Work::default();
        let strip = s.start_strip.as_ref()?;
        search_strip(paths, kept, others, area, host, heading, strip, &mut work)
    });
    match found {
        Some(stroke) => (Some(stroke), Alignment::Cut),
        None => (None, Alignment::NoRoom),
    }
}

/// The work done so far, in cells and segments looked at.
#[derive(Default)]
struct Work(u64);

impl Work {
    /// Count `n` more. `None` once it is more than [`MAX_WORK`].
    fn spend(&mut self, n: u64) -> Option<()> {
        self.0 = self.0.saturating_add(n);
        (self.0 <= MAX_WORK).then_some(())
    }
}

/// [`place`], counting its work.
fn search(
    paths: &[Toolpath],
    kept: &KeptMaterial,
    others: &[OtherStep],
    area: Rect,
    host: &HostSettings,
    heading: Vec2,
    work: &mut Work,
) -> Option<AlignmentStroke> {
    let first = paths.first()?;
    let start = *first.points.first()?;
    let along = first_direction(first)?;
    let heading = knife::unit_or(heading, ASSUMED_START_HEADING);
    let kept = all_kept(kept, others)?;
    let room = Room::of(area, host)?;
    let reach = ALIGN_REACH_MM + ALIGN_MM + room.near;
    let window = Rect::from_center_size(start, (2.0 * reach, 2.0 * reach));
    let spot = Spot {
        inside: room.inside,
        lines: lines_in(window, paths, others, &kept, work)?,
        near: room.near,
        kept,
    };
    let mut best: Option<(f64, AlignmentStroke)> = None;
    let beaten = |best: &Option<(f64, _)>, cost: f64| best.as_ref().is_some_and(|b| b.0 <= cost);
    'search: for ring in (FIRST_RING_MM..).map(f64::from) {
        if ring > ALIGN_REACH_MM || beaten(&best, ring) {
            break;
        }
        for k in 0..PLACES {
            let end = start + ring * Vec2::from_angle(TAU * f64::from(k) / f64::from(PLACES));
            for turn in TURNS.map(f64::from) {
                let cost = ring + TURN_COST_MM * turn.abs();
                let direction = knife::rotate(along, FRAC_PI_4 * turn);
                let off = knife::signed_turn(heading, direction).abs().to_degrees();
                if beaten(&best, cost) || off > MAX_TURN_DEG + 1e-6 {
                    continue;
                }
                let from = end - ALIGN_MM * direction;
                let Some(free) = spot.is_free(from, end, work) else {
                    // What was found so far is checked, only maybe not the
                    // nearest.
                    break 'search;
                };
                if free {
                    let stroke = AlignmentStroke {
                        start: from,
                        direction,
                        length_mm: ALIGN_MM,
                    };
                    best = Some((cost, stroke));
                }
            }
        }
    }
    best.map(|(_, stroke)| stroke)
}

/// The free spot for the alignment cut nearest to the corner of `strip`,
/// `None` when there is none. For a job whose first path has no waste near
/// it: the blade keeps its direction on the way there.
///
/// The clearances are those of [`search`]. The cut goes along or across the
/// roll, and of two as near the one that turns less into the first path wins.
#[allow(
    clippy::too_many_arguments,
    reason = "those of `search`, and the strip"
)]
fn search_strip(
    paths: &[Toolpath],
    kept: &KeptMaterial,
    others: &[OtherStep],
    area: Rect,
    host: &HostSettings,
    heading: Vec2,
    strip: &StartStrip,
    work: &mut Work,
) -> Option<AlignmentStroke> {
    let along = first_direction(paths.first()?)?;
    let heading = knife::unit_or(heading, ASSUMED_START_HEADING);
    let kept = all_kept(kept, others)?;
    let room = Room::of(area, host)?;
    let turn = |from: Vec2, to: Vec2| knife::signed_turn(from, to).abs().to_degrees();
    let mut directions: Vec<Vec2> = [(1.0, 0.0), (0.0, 1.0), (0.0, -1.0), (-1.0, 0.0)]
        .map(Vec2::from)
        .into_iter()
        .filter(|d| turn(heading, *d) <= MAX_TURN_DEG + 1e-6)
        .collect();
    directions.sort_by(|a, b| turn(along, *a).total_cmp(&turn(along, *b)));

    let mut best: Option<(f64, AlignmentStroke)> = None;
    for arm in strip.arms(area) {
        // As far from the job as from the edge of the roll.
        let (w, h) = (arm.width(), arm.height());
        if w.min(h) < 2.0 * room.clear {
            continue;
        }
        let free = room.inside.intersect(arm.inset(-room.clear));
        if free.x0 > free.x1 || free.y0 > free.y1 {
            continue;
        }
        let spot = Spot {
            inside: free,
            lines: lines_in(arm, paths, others, &kept, work)?,
            near: room.near,
            kept: kept.clone(),
        };
        // From the corner of the free part nearest to the origin inwards.
        let c = strip.corner;
        let from = Point::new(c.x.clamp(free.x0, free.x1), c.y.clamp(free.y0, free.y1));
        let inward = |at: f64, lo: f64, hi: f64| if at - lo <= hi - at { 1.0 } else { -1.0 };
        let (sx, sy) = (
            inward(from.x, free.x0, free.x1),
            inward(from.y, free.y0, free.y1),
        );
        let beaten =
            |best: &Option<(f64, _)>, cost: f64| best.as_ref().is_some_and(|b| b.0 <= cost + 1e-6);
        // Millimetre by millimetre along the arm and across it. No spot is
        // nearer to the corner than either of the two.
        let (long, short) = (w.max(h) as u32, w.min(h) as u32);
        'arm: for i in 0..=long {
            if beaten(&best, f64::from(i)) {
                break;
            }
            for j in 0..=short {
                if beaten(&best, f64::from(j)) {
                    break;
                }
                if work.spend(1).is_none() {
                    break 'arm;
                }
                let (x, y) = if w >= h { (i, j) } else { (j, i) };
                let near = from + Vec2::new(sx * f64::from(x), sy * f64::from(y));
                for d in &directions {
                    // The end nearest to the corner lies at `near`.
                    let inwards = d.x * sx + d.y * sy > 0.0;
                    let a = if inwards { near } else { near - ALIGN_MM * *d };
                    let b = a + ALIGN_MM * *d;
                    let cost = a.midpoint(b).distance(c);
                    if beaten(&best, cost) {
                        continue;
                    }
                    let Some(is_free) = spot.is_free(a, b, work) else {
                        break 'arm;
                    };
                    if is_free {
                        let stroke = AlignmentStroke {
                            start: a,
                            direction: *d,
                            length_mm: ALIGN_MM,
                        };
                        best = Some((cost, stroke));
                    }
                }
            }
        }
    }
    best.map(|(_, stroke)| stroke)
}

/// The direction a path begins in.
fn first_direction(t: &Toolpath) -> Option<Vec2> {
    let v = t.points.windows(2).map(|w| w[1] - w[0]);
    Some(v.into_iter().find(|v| v.hypot() > 0.0)?.normalize())
}

/// What this step and the others keep, `None` when one keeps the sheet: then
/// there is no waste.
fn all_kept<'a>(kept: &'a KeptMaterial, others: &'a [OtherStep]) -> Option<Vec<&'a KeptMaterial>> {
    let all: Vec<&KeptMaterial> = std::iter::once(kept)
        .chain(others.iter().map(|o| &*o.kept))
        .collect();
    (!all.iter().any(|k| k.keeps_sheet_without_shape())).then_some(all)
}

/// Where the holder may go on the sheet, and how much room it needs.
struct Room {
    inside: Rect,
    /// From the cut to the edges, mm.
    clear: f64,
    /// See [`Spot::near`].
    near: f64,
}

impl Room {
    fn of(area: Rect, host: &HostSettings) -> Option<Self> {
        // The holder goes along the cut and the tip is up to the blade offset
        // away, on any side: nobody knows yet where the blade points.
        let clear = ALIGN_CLEAR_MM + host.offset_mm + rounding_mm(host.device_grid.as_ref());
        // A scaled plotter may not get to every edge of the cutting area, and a
        // cut out there would have the whole job refused.
        let on_device = host.device_grid.and_then(|g| g.reach());
        let area = on_device.map_or(area, |r| area.intersect(r));
        if area.width().min(area.height()) <= 2.0 * clear {
            return None;
        }
        Some(Self {
            // In one step: `Rect::inset` turns an inverted rectangle round again.
            inside: area.inset(-clear),
            clear,
            // Half a step from a check, a line `clear` away is this far from it.
            near: clear.hypot(CHECK_STEP_MM / 2.0),
        })
    }
}

/// The lines of all steps in `window`, and the edges of what they keep.
/// `None` for broken numbers, or when the work is used up.
fn lines_in(
    window: Rect,
    paths: &[Toolpath],
    others: &[OtherStep],
    kept: &[&KeptMaterial],
    work: &mut Work,
) -> Option<SegmentGrid> {
    let all_paths = paths.iter().chain(others.iter().flat_map(|o| &o.paths));
    let mut lines = SegmentGrid::default();
    let edges = all_paths
        .flat_map(|t| segments(&t.points))
        // The kept material can have edges nobody cuts in this step
        // ([`crate::containment::Regions`]).
        .chain(kept.iter().flat_map(|k| k.edges()));
    for (a, b) in edges {
        if ![a.x, a.y, b.x, b.y].iter().all(|v| v.abs() <= FARTHEST_MM) {
            return None;
        }
        if let Some((a, b)) = clip(a, b, window) {
            work.spend(1 + (a.distance(b) / CELL_MM) as u64)?;
            lines.insert(a, b, 0);
        }
    }
    Some(lines)
}

/// How far rounding to the device units can move the cut, mm: half a unit
/// both ways, at least [`weed::HOST_EDGE_ROUNDING_MM`], which also stands
/// for a grid that is not known.
fn rounding_mm(grid: Option<&DeviceGrid>) -> f64 {
    let half_unit = |g: &DeviceGrid| (0.5 / g.scale.x).hypot(0.5 / g.scale.y) / g.units_per_mm;
    grid.map_or(0.0, half_unit).max(weed::HOST_EDGE_ROUNDING_MM)
}

/// What a free spot has to keep clear of.
struct Spot<'a> {
    /// Where the holder may go.
    inside: Rect,
    /// Every line near the start of the first path.
    lines: SegmentGrid,
    /// A check with a line this near fails, mm.
    near: f64,
    /// What this step and the others keep.
    kept: Vec<&'a KeptMaterial>,
}

impl Spot<'_> {
    /// Whether the holder may cut from `a` to `b`. `None` when the work is
    /// used up.
    fn is_free(&self, a: Point, b: Point, work: &mut Work) -> Option<bool> {
        let r = self.inside;
        let inside = |q: Point| (r.x0..=r.x1).contains(&q.x) && (r.y0..=r.y1).contains(&q.y);
        if !(inside(a) && inside(b)) {
            return Some(false);
        }
        let steps = (a.distance(b) / CHECK_STEP_MM).ceil().max(1.0) as u32;
        for k in 0..=steps {
            let q = a.lerp(b, f64::from(k) / f64::from(steps));
            if self.lines.is_near(q, self.near, |n| work.spend(n))? {
                return Some(false);
            }
        }
        // The cut crosses no edge, so it lies on one side of each.
        for kept in &self.kept {
            for q in [a, b] {
                work.spend(kept.work_of_is_kept(q))?;
                if kept.is_kept(q) {
                    return Some(false);
                }
            }
        }
        Some(true)
    }
}

/// The segments of a polyline. A lone point is one without length.
fn segments(points: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    let dot = (points.len() == 1).then(|| (points[0], points[0]));
    dot.into_iter()
        .chain(points.windows(2).map(|w| (w[0], w[1])))
}

/// The part of the segment `a`-`b` in `r`, `None` when it misses it.
fn clip(a: Point, b: Point, r: Rect) -> Option<(Point, Point)> {
    let v = b - a;
    let (mut from, mut to) = (0.0f64, 1.0f64);
    // How fast the segment nears each edge, and how far `a` is inside it.
    for (speed, room) in [
        (-v.x, a.x - r.x0),
        (v.x, r.x1 - a.x),
        (-v.y, a.y - r.y0),
        (v.y, r.y1 - a.y),
    ] {
        if speed > 0.0 {
            to = to.min(room / speed);
        } else if speed < 0.0 {
            from = from.max(room / speed);
        } else if room < 0.0 {
            return None;
        }
    }
    (from <= to).then(|| (a + from * v, a + to * v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::drag;
    use crate::plan::{CutPlan, ToolpathKind, plan, plan_with_regions};
    use kurbo::BezPath;

    /// The step of `plan` as another step meets it.
    fn as_other(plan: &CutPlan) -> OtherStep {
        OtherStep {
            paths: plan.toolpaths.clone(),
            kept: plan.kept.clone(),
        }
    }

    const D: f64 = 0.45;

    fn p(x: f64, y: f64) -> Point {
        Point::new(x, y)
    }

    fn area() -> Rect {
        Rect::new(0.0, 0.0, 200.0, 200.0)
    }

    fn path(object: u64, points: &[Point], closed: bool) -> PlacedPath {
        let mut path = BezPath::new();
        path.move_to(points[0]);
        for &q in &points[1..] {
            path.line_to(q);
        }
        if closed {
            path.close_path();
        }
        PlacedPath {
            path,
            source: PathRef {
                object: ObjectId(object),
                path_index: 0,
            },
        }
    }

    fn rect(object: u64, r: Rect) -> PlacedPath {
        let corners = [p(r.x0, r.y0), p(r.x1, r.y0), p(r.x1, r.y1), p(r.x0, r.y1)];
        path(object, &corners, true)
    }

    fn square(object: u64, x: f64, y: f64, size: f64) -> PlacedPath {
        rect(object, Rect::new(x, y, x + size, y + size))
    }

    /// Host compensation rounded to `units` per mm.
    fn host(units: f64) -> HostSettings {
        HostSettings {
            device_grid: Some(DeviceGrid::new(units, Point::ZERO)),
            ..HostSettings::new(D, 0.0)
        }
    }

    /// Host compensation rounded to the Cameo 2, with the alignment cut
    /// asked for.
    fn settings() -> PipelineSettings {
        PipelineSettings {
            compensation: Compensation::Host(host(20.0)),
            align: true,
            ..PipelineSettings::with_defaults(area(), Point::ZERO)
        }
    }

    fn planned(paths: &[PlacedPath], s: &PipelineSettings) -> CutPlan {
        plan(paths, s).expect("the paths plan")
    }

    /// The alignment cut of `plan` as it is sent.
    fn cut_of(plan: &CutPlan) -> Option<(Point, Point)> {
        let first = &plan.toolpaths[0];
        let found = first.kind == ToolpathKind::Alignment;
        assert_eq!(found, plan.alignment == Alignment::Cut);
        found.then(|| {
            let run = &first.runs()[0].points;
            assert_eq!(run.len(), 2);
            (run[0], run[1])
        })
    }

    /// The whole of `cut` lies in `r`, at least `margin` from its edge.
    fn within(cut: (Point, Point), r: Rect, margin: f64) -> bool {
        let r = r.inset(-margin);
        [cut.0, cut.1]
            .iter()
            .all(|q| q.x >= r.x0 && q.x <= r.x1 && q.y >= r.y0 && q.y <= r.y1)
    }

    /// No point of `cut` lies within `margin` of `r`.
    fn off(cut: (Point, Point), r: Rect, margin: f64) -> bool {
        (0..=100).all(|k| {
            let q = cut.0.lerp(cut.1, f64::from(k) / 100.0);
            let dx = (r.x0 - q.x).max(q.x - r.x1).max(0.0);
            let dy = (r.y0 - q.y).max(q.y - r.y1).max(0.0);
            dx.hypot(dy) >= margin
        })
    }

    fn angle_deg(a: Vec2, b: Vec2) -> f64 {
        a.cross(b).atan2(a.dot(b)).abs().to_degrees()
    }

    #[test]
    fn a_lone_square_gets_its_cut_beside_the_start() {
        let out = planned(&[square(1, 100.0, 100.0, 20.0)], &settings());
        let cut = cut_of(&out).expect("a free sheet has room");
        let first = &out.toolpaths[1].points;
        assert!(cut.1.distance(first[0]) <= 5.0, "{cut:?} {:?}", first[0]);
        assert!((cut.0.distance(cut.1) - ALIGN_MM).abs() < 0.1);
        // Along the first line, which is what the blade needs next.
        assert!(angle_deg(cut.1 - cut.0, first[1] - first[0]) < 1.0);
        let square = Rect::new(100.0, 100.0, 120.0, 120.0);
        assert!(off(cut, square, ALIGN_CLEAR_MM + D), "{cut:?}");
    }

    #[test]
    fn a_stencil_sheet_is_never_scratched() {
        let big = Rect::new(60.0, 60.0, 110.0, 110.0);
        for (mode, shape, room) in [
            (KeepMode::Stencil, big, true),
            // 5 mm: no 4 mm cut with room around it.
            (KeepMode::Stencil, Rect::new(60.0, 60.0, 65.0, 65.0), false),
            (KeepMode::Both, big, false),
        ] {
            let s = PipelineSettings {
                keep_modes: [(ObjectId(1), mode)].into(),
                ..settings()
            };
            let cut = cut_of(&planned(&[rect(1, shape)], &s));
            assert_eq!(cut.is_some(), room, "{mode:?} {shape:?}: {cut:?}");
            if let Some(cut) = cut {
                assert!(within(cut, shape, ALIGN_CLEAR_MM + D), "{cut:?}");
            }
        }
    }

    /// The sheet round an object of only open lines, slits in a stencil,
    /// should stay too, and no ring tells where it ends.
    #[test]
    fn a_sheet_with_only_slits_is_never_scratched() {
        let slit = path(1, &[p(100.0, 100.0), p(120.0, 100.0)], false);
        // Another object with waste all round it.
        let piece = square(2, 100.0, 150.0, 10.0);
        for mode in [KeepMode::Stencil, KeepMode::Both, KeepMode::Pieces] {
            let s = PipelineSettings {
                keep_modes: [(ObjectId(1), mode)].into(),
                ..settings()
            };
            let paths = [slit.clone(), piece.clone()];
            let cut = cut_of(&planned(&paths, &s));
            assert_eq!(cut.is_some(), mode == KeepMode::Pieces, "{mode:?}");
            // And the same when they belong to another step.
            let other = PipelineSettings {
                align: false,
                ..s.clone()
            };
            let other = as_other(&planned(&paths[..1], &other));
            let s = PipelineSettings {
                other_steps: [other].into(),
                ..settings()
            };
            let cut = cut_of(&planned(&paths[1..], &s));
            assert_eq!(cut.is_some(), mode == KeepMode::Pieces, "{mode:?}");
        }
    }

    #[test]
    fn a_full_sheet_has_no_room() {
        // The square leaves 2 mm of the cutting area on each side.
        let full = [rect(1, area().inset(-2.0))];
        let out = planned(&full, &settings());
        assert_eq!(out.alignment, Alignment::NoRoom);
        let plain = PipelineSettings {
            align: false,
            ..settings()
        };
        let plain = planned(&full, &plain);
        assert_eq!(plain.alignment, Alignment::NotAsked);
        assert_eq!(
            CutPlan {
                alignment: Alignment::NotAsked,
                ..out
            },
            plain
        );
    }

    #[test]
    fn a_sheet_corner_turns_the_cut() {
        // A strip 6 mm wide between the square and the left edge, and none
        // above it: a cut along the top does not fit, one along the side
        // does.
        let shape = Rect::new(6.0, 1.0, 199.0, 190.0);
        let paths = [Toolpath::new(
            vec![
                p(6.0, 1.0),
                p(199.0, 1.0),
                p(199.0, 190.0),
                p(6.0, 190.0),
                p(6.0, 1.0),
            ],
            true,
            PathRef {
                object: ObjectId(1),
                path_index: 0,
            },
        )];
        let kept = KeptMaterial::from_toolpaths(&paths, |_| KeepMode::Pieces, area());
        let stroke = place(
            &paths,
            &kept,
            &[],
            area(),
            &host(20.0),
            ASSUMED_START_HEADING,
        )
        .expect("the strip has room");
        let cut = (stroke.start, stroke.start + ALIGN_MM * stroke.direction);
        assert!((angle_deg(stroke.direction, Vec2::new(1.0, 0.0)) - 90.0).abs() < 1e-9);
        assert!(within(cut, area(), ALIGN_CLEAR_MM + D), "{cut:?}");
        assert!(off(cut, shape, ALIGN_CLEAR_MM + D), "{cut:?}");
    }

    #[test]
    fn the_cut_never_pushes_the_assumed_blade() {
        for k in 0..16 {
            let dir = Vec2::from_angle(TAU * f64::from(k) / 16.0);
            let from = p(100.0, 100.0);
            let out = planned(&[path(1, &[from, from + 20.0 * dir], false)], &settings());
            let cut = cut_of(&out).expect("a free sheet has room");
            let sent = cut.1 - cut.0;
            // A degree for the rounding to the device units.
            assert!(
                angle_deg(sent, ASSUMED_START_HEADING) <= MAX_TURN_DEG + 1.0,
                "{k}: {sent:?}"
            );
            assert_eq!(out.rounding.pushes_kept, 0, "{k}");
            let (_, after) = knife::end_state(&out.toolpaths[..1], out.home, ASSUMED_START_HEADING);
            assert!(angle_deg(after, sent) < 1.0, "{k}: {after:?} {sent:?}");
        }
    }

    /// Two directions are left when the first path runs straight against
    /// the assumed heading, and four when it is 135 degrees off.
    #[test]
    fn a_path_against_the_blade_still_gets_its_cut() {
        for (deg, turn) in [(180.0f64, 45.0), (135.0, 0.0), (-135.0, 0.0), (150.0, 45.0)] {
            let dir = Vec2::from_angle(deg.to_radians());
            let from = p(100.0, 100.0);
            let t = Toolpath::new(
                vec![from, from + 20.0 * dir],
                false,
                PathRef {
                    object: ObjectId(1),
                    path_index: 0,
                },
            );
            let kept = KeptMaterial::from_toolpaths(&[], |_| KeepMode::Pieces, area());
            let stroke = place(&[t], &kept, &[], area(), &host(20.0), ASSUMED_START_HEADING)
                .expect("a free sheet has room");
            assert!(
                (angle_deg(stroke.direction, dir) - turn).abs() < 1e-6,
                "{deg}"
            );
            assert!(angle_deg(stroke.direction, ASSUMED_START_HEADING) <= MAX_TURN_DEG + 1e-6);
        }
    }

    #[test]
    fn the_first_path_starts_with_the_new_heading() {
        let out = planned(&[square(1, 100.0, 100.0, 20.0)], &settings());
        let (from, to) = cut_of(&out).expect("a free sheet has room");
        let dir = (to - from).normalize();
        for side in [170.0f64, -170.0] {
            let turned = Vec2::from_angle(dir.atan2() + side.to_radians());
            let tip = drag(from, to, from - D * turned, D);
            assert!(angle_deg(to - tip, dir) < 1.0);
        }
    }

    #[test]
    fn firmware_and_pen_plans_have_none() {
        let tip = PipelineSettings {
            compensation: Compensation::Tip,
            ..settings()
        };
        let no_offset = PipelineSettings {
            compensation: Compensation::Host(HostSettings::new(0.0, 0.0)),
            ..settings()
        };
        for s in [tip, no_offset] {
            let out = planned(&[square(1, 100.0, 100.0, 20.0)], &s);
            assert_eq!(out.alignment, Alignment::NotAsked);
            assert_eq!(out.toolpaths.len(), 1);
        }
    }

    #[test]
    fn a_stroke_set_by_hand_wins() {
        let stroke = AlignmentStroke {
            start: p(5.0, 5.0),
            direction: Vec2::new(0.0, 1.0),
            length_mm: 7.0,
        };
        for align in [false, true] {
            let s = PipelineSettings {
                alignment_stroke: Some(stroke),
                align,
                ..settings()
            };
            let out = planned(&[square(1, 100.0, 100.0, 20.0)], &s);
            assert_eq!(cut_of(&out), Some((p(5.0, 5.0), p(5.0, 12.0))));
            assert_eq!(out.toolpaths.len(), 2);
        }
    }

    #[test]
    fn the_same_design_gives_the_same_spot() {
        let paths = [
            square(1, 100.0, 100.0, 20.0),
            square(2, 125.0, 100.0, 20.0),
            path(3, &[p(90.0, 95.0), p(130.0, 90.0)], false),
        ];
        let out = planned(&paths, &settings());
        assert_eq!(out.alignment, Alignment::Cut);
        assert_eq!(out, planned(&paths, &settings()));
    }

    /// The same step with and without the other step on the sheet.
    fn beside(
        design: &[PlacedPath],
        other: &[PlacedPath],
        tip: bool,
    ) -> [Option<(Point, Point)>; 2] {
        let mut s = settings();
        s.align = false;
        if tip {
            s.compensation = Compensation::Tip;
        }
        let other = as_other(&planned(other, &s));
        let with = PipelineSettings {
            other_steps: [other].into(),
            ..settings()
        };
        [settings(), with].map(|s| cut_of(&planned(design, &s)))
    }

    /// Step 1 cuts the inner lines of a sticker lightly, step 2 cuts its
    /// outline: for step 1 alone the sticker is waste.
    #[test]
    fn the_sticker_of_another_step_is_never_scratched() {
        let lines = [
            path(1, &[p(95.0, 100.0), p(105.0, 100.0)], false),
            path(1, &[p(95.0, 110.0), p(105.0, 110.0)], false),
        ];
        // Its edge is farther away than the cut may lie, then near enough
        // for a cut outside it.
        for (outline, room) in [
            (Rect::new(60.0, 60.0, 150.0, 150.0), false),
            (Rect::new(90.0, 95.0, 110.0, 115.0), true),
        ] {
            let [alone, with] = beside(&lines, &[rect(2, outline)], false);
            let alone = alone.expect("alone the step has room");
            assert!(!off(alone, outline, 1e-9), "{alone:?}");
            assert_eq!(with.is_some(), room, "{with:?}");
            if let Some(cut) = with {
                assert!(off(cut, outline, ALIGN_CLEAR_MM + D), "{cut:?}");
            }
        }
    }

    /// A pen drawing of another step keeps nothing, but no cut goes
    /// through it.
    #[test]
    fn a_drawing_of_another_step_is_never_scratched() {
        let design = [path(1, &[p(100.0, 100.0), p(120.0, 100.0)], false)];
        let [alone, _] = beside(&design, &design, true);
        let (from, to) = alone.expect("alone the step has room");
        // A line right through the spot the step takes on its own.
        let y = (from.y + to.y) / 2.0;
        let drawing = [path(2, &[p(80.0, y), p(130.0, y)], false)];
        let [_, with] = beside(&design, &drawing, true);
        let cut = with.expect("there is room beside the drawing");
        let line = Rect::new(80.0, y, 130.0, y);
        assert!(off(cut, line, ALIGN_CLEAR_MM + D), "{cut:?}");
    }

    /// The blade tip can be `d` beside the holder, and the device units can
    /// move the cut by half a unit: a line has to be that much farther away.
    #[test]
    fn the_room_counts_the_blade_and_the_device_units() {
        let from = p(100.0, 100.0);
        let design = [path(1, &[from, p(120.0, 100.0)], false)];
        // Half a unit both ways is 0.035 mm on the Cameo 2 and 0.071 mm on
        // a plotter with 10 units per mm.
        for (units, rounding) in [(20.0, weed::HOST_EDGE_ROUNDING_MM), (10.0, 0.0708)] {
            let s = PipelineSettings {
                compensation: Compensation::Host(host(units)),
                ..settings()
            };
            let free = cut_of(&planned(&design, &s)).expect("a free sheet has room");
            // The free spot is planned here, below the first path.
            let y = 100.0 + 2.0 * (TAU / 16.0 * 3.0).sin();
            assert!((free.0.y - y).abs() < 0.051, "{free:?}");
            let need = ALIGN_CLEAR_MM + D + rounding;
            for (gap, same) in [(need - 0.01, false), (need + 0.01, true)] {
                let line = path(2, &[p(80.0, y + gap), p(130.0, y + gap)], false);
                let tip = PipelineSettings::with_defaults(area(), Point::ZERO);
                let s = PipelineSettings {
                    other_steps: [as_other(&planned(&[line], &tip))].into(),
                    ..s.clone()
                };
                let with = cut_of(&planned(&design, &s));
                assert_eq!(with == Some(free), same, "{units}, {gap}: {with:?}");
            }
        }
    }

    /// A strip narrower than the room on both sides has none, however
    /// narrow it is.
    #[test]
    fn a_strip_too_narrow_for_the_blade_has_no_room() {
        let source = PathRef {
            object: ObjectId(1),
            path_index: 0,
        };
        for width in [0.5, 1.0, 1.5, 4.0, 6.0] {
            for upright in [true, false] {
                let turn = |x: f64, y: f64| if upright { p(x, y) } else { p(y, x) };
                let strip = Rect::from_points(p(0.0, 0.0), turn(width, 200.0));
                let line = vec![turn(width / 2.0, 100.0), turn(width / 2.0, 120.0)];
                let paths = [Toolpath::new(line, false, source)];
                let kept = KeptMaterial::from_toolpaths(&paths, |_| KeepMode::Pieces, strip);
                let host = HostSettings::new(2.0, 0.0);
                let found = place(&paths, &kept, &[], strip, &host, ASSUMED_START_HEADING);
                assert_eq!(found, None, "{width} mm, upright {upright}");
            }
        }
    }

    /// The outline of a visible shape counts, although nothing cuts it.
    #[test]
    fn the_outline_of_a_covered_shape_is_kept_clear() {
        let design = [path(1, &[p(100.0, 100.0), p(120.0, 100.0)], false)];
        let free = cut_of(&planned(&design, &settings())).expect("a free sheet has room");
        // A strip across the middle of the free spot: both its ends lie in
        // the waste beside the strip.
        let x = (free.0.x + free.1.x) / 2.0;
        let r = Rect::new(x - 0.2, 60.0, x + 0.2, 140.0);
        let strip = vec![p(r.x0, r.y0), p(r.x1, r.y0), p(r.x1, r.y1), p(r.x0, r.y1)];
        let regions = [(ObjectId(2), vec![strip])].into();
        let out = plan_with_regions(&design, &settings(), &regions).expect("it plans");
        let cut = cut_of(&out).expect("there is room beside the strip");
        assert!(off(cut, r, ALIGN_CLEAR_MM + D), "{cut:?}");
    }

    /// A cut that ends 20 mm away can start farther out: lines there count.
    #[test]
    fn a_line_beyond_the_reach_still_counts() {
        let shape = Rect::new(117.0, 90.0, 130.0, 110.0);
        let slit = Rect::new(121.0, 92.0, 121.0, 108.0);
        let line = |object, points: Vec<Point>, closed| {
            let source = PathRef {
                object: ObjectId(object),
                path_index: 0,
            };
            Toolpath::new(points, closed, source)
        };
        let corners = [(117.0, 90.0), (130.0, 90.0), (130.0, 110.0), (117.0, 110.0)];
        let ring = corners.iter().chain(&corners[..1]).map(|&q| q.into());
        let paths = [
            line(1, vec![p(100.0, 100.0), p(80.0, 100.0)], false),
            line(2, ring.collect(), true),
            line(3, vec![p(121.0, 92.0), p(121.0, 108.0)], false),
        ];
        let mode = |o| match o {
            ObjectId(2) => KeepMode::Stencil,
            _ => KeepMode::Pieces,
        };
        let kept = KeptMaterial::from_toolpaths(&paths, mode, area());
        let stroke = place(
            &paths,
            &kept,
            &[],
            area(),
            &host(20.0),
            ASSUMED_START_HEADING,
        )
        .expect("the shape has room");
        let cut = (stroke.start, stroke.start + ALIGN_MM * stroke.direction);
        assert!(within(cut, shape, ALIGN_CLEAR_MM + D), "{cut:?}");
        assert!(off(cut, slit, ALIGN_CLEAR_MM + D), "{cut:?}");
    }

    /// `n` lines on top of each other, not near enough to a spot to rule
    /// it out, but near enough to be looked at.
    fn pile(n: usize) -> Vec<Toolpath> {
        let source = PathRef {
            object: ObjectId(1),
            path_index: 0,
        };
        let from = p(100.0, 100.0);
        let mut paths = vec![Toolpath::new(vec![from, p(120.0, 100.0)], false, source)];
        paths.extend((0..n).map(|_| {
            let line = vec![p(100.0, 96.05), p(100.3, 96.05)];
            Toolpath::new(line, false, source)
        }));
        paths
    }

    fn searched(paths: &[Toolpath]) -> (Option<AlignmentStroke>, u64) {
        let kept = KeptMaterial::from_toolpaths(paths, |_| KeepMode::Pieces, area());
        let mut work = Work::default();
        let heading = ASSUMED_START_HEADING;
        let found = search(paths, &kept, &[], area(), &host(20.0), heading, &mut work);
        (found, work.0)
    }

    #[test]
    fn a_crowded_sheet_is_given_up() {
        let (found, few) = searched(&pile(10));
        assert!(found.is_some());
        let (found, some) = searched(&pile(1000));
        assert!(found.is_some());
        assert!(few < some && some < MAX_WORK, "{few} {some}");
        for n in [200_000, 400_000] {
            let (found, work) = searched(&pile(n));
            assert_eq!(found, None);
            // One request more than the bound allows ends the search.
            assert!((MAX_WORK..MAX_WORK + 1000).contains(&work), "{n}: {work}");
        }
    }

    /// A spot that was found and checked stays, when the work runs out
    /// while the search looks for a better one.
    #[test]
    fn a_spot_found_before_the_work_runs_out_is_kept() {
        // The second line blocks the straight cut on its side of the path,
        // so a turned one is found first and the best one later, on the
        // other side.
        let mut paths = pile(1);
        paths[1].points = vec![p(98.0, 100.5), p(98.0, 104.0)];
        let paths = &paths[..];
        let lines = [
            Rect::new(100.0, 100.0, 120.0, 100.0),
            Rect::new(98.0, 100.5, 98.0, 104.0),
        ];
        let kept = KeptMaterial::from_toolpaths(paths, |_| KeepMode::Pieces, area());
        let with = |left: u64| {
            let mut work = Work(MAX_WORK - left);
            let heading = ASSUMED_START_HEADING;
            search(paths, &kept, &[], area(), &host(20.0), heading, &mut work)
        };
        let (best, all) = searched(paths);
        let mut found = Vec::new();
        for left in 0..=all {
            let stroke = with(left);
            if let Some(s) = stroke {
                let cut = (s.start, s.start + ALIGN_MM * s.direction);
                for line in lines {
                    assert!(off(cut, line, ALIGN_CLEAR_MM + D), "{left}: {cut:?}");
                }
            }
            if found.last() != Some(&stroke) {
                found.push(stroke);
            }
        }
        // Nothing, then a first spot, then the best one.
        assert_eq!(found.first(), Some(&None));
        assert_eq!(found.last(), Some(&best));
        assert!(found.len() > 2, "{found:?}");
        assert!(found[1..].iter().all(Option::is_some), "{found:?}");
    }

    /// A sheet full of small stencil shapes: every spot between them is
    /// free of lines, and only the kept material says no.
    #[test]
    fn a_full_stencil_sheet_stays_cheap() {
        let mut paths = Vec::new();
        for i in 0..40u32 {
            for j in 0..40u32 {
                let q = p(1.0 + 5.0 * f64::from(i), 1.0 + 5.0 * f64::from(j));
                let ring = [(0.0, 0.0), (0.5, 0.0), (0.5, 0.5), (0.0, 0.5), (0.0, 0.0)];
                paths.push(Toolpath::new(
                    ring.iter().map(|&v| q + Vec2::from(v)).collect(),
                    true,
                    PathRef {
                        object: ObjectId(u64::from(40 * i + j)),
                        path_index: 0,
                    },
                ));
            }
        }
        // Start in the middle, where the row to look along is long.
        paths.rotate_left(820);
        for (mode, room) in [(KeepMode::Stencil, false), (KeepMode::Pieces, true)] {
            let kept = KeptMaterial::from_toolpaths(&paths, |_| mode, area());
            let mut work = Work::default();
            let heading = ASSUMED_START_HEADING;
            let found = search(
                &paths,
                &kept,
                &[],
                area(),
                &HostSettings::new(0.2, 0.0),
                heading,
                &mut work,
            );
            assert_eq!(found.is_some(), room, "{mode:?}");
            assert!(work.0 < MAX_WORK, "{mode:?}: {}", work.0);
        }
    }

    /// Asking what is kept costs work as well: here every question walks
    /// past thousands of small shapes far beside the spot.
    #[test]
    fn a_costly_kept_material_is_given_up() {
        let source = |object| PathRef {
            object: ObjectId(object),
            path_index: 0,
        };
        let ring = |object, x: f64, y: f64| {
            let q = p(x, y);
            let sides = [(0.0, 0.0), (0.5, 0.0), (0.5, 0.5), (0.0, 0.5), (0.0, 0.0)];
            let points = sides.iter().map(|&v| q + Vec2::from(v)).collect();
            Toolpath::new(points, true, source(object))
        };
        let work_of = |per_row: u32| {
            let line = vec![p(100.0, 100.0), p(120.0, 100.0)];
            let mut paths = vec![Toolpath::new(line, false, source(1))];
            for row in 70..130 {
                for k in 0..per_row {
                    let x = 150.0 + 40.0 * f64::from(k) / f64::from(per_row);
                    paths.push(ring(2, x, f64::from(row) + 0.2));
                }
            }
            let kept = KeptMaterial::from_toolpaths(&paths, |_| KeepMode::Pieces, area());
            // The sheet stays, so no spot is ever good enough to stop at.
            let kept = kept.with_modes_of(|_, _| KeepMode::Stencil);
            let mut work = Work::default();
            let heading = ASSUMED_START_HEADING;
            let found = search(&paths, &kept, &[], area(), &host(20.0), heading, &mut work);
            assert_eq!(found, None);
            work.0
        };
        assert!(work_of(10) < MAX_WORK);
        assert!(work_of(1000) > MAX_WORK);
    }

    #[test]
    fn broken_input_has_no_spot() {
        let source = PathRef {
            object: ObjectId(1),
            path_index: 0,
        };
        let good = || Toolpath::new(vec![p(100.0, 100.0), p(120.0, 100.0)], false, source);
        let other = |points: Vec<Point>| OtherStep {
            paths: vec![Toolpath::new(points, false, source)],
            kept: Arc::new(KeptMaterial::from_toolpaths(
                &[],
                |_| KeepMode::Pieces,
                area(),
            )),
        };
        let find = |paths: &[Toolpath], others: &[OtherStep]| {
            let kept = KeptMaterial::from_toolpaths(&[], |_| KeepMode::Pieces, area());
            place(
                paths,
                &kept,
                others,
                area(),
                &host(20.0),
                ASSUMED_START_HEADING,
            )
        };
        assert!(find(&[good()], &[]).is_some());
        assert_eq!(find(&[], &[]), None);
        // A first path that goes nowhere has no direction.
        let dot = Toolpath::new(vec![p(100.0, 100.0); 2], false, source);
        assert_eq!(find(&[dot], &[]), None);
        for broken in [f64::NAN, f64::INFINITY, 1e300] {
            let o = other(vec![p(broken, 0.0), p(100.0, 98.0)]);
            assert_eq!(find(&[good()], &[o]), None);
        }
        // A line far longer than the mat counts where it passes, and a
        // single dot is a mark as well.
        let free = find(&[good()], &[]).unwrap();
        let y = free.start.y;
        let far = other(vec![p(-1e5, y), p(1e5, y)]);
        let dot = other(vec![free.start]);
        for o in [far, dot] {
            let moved = find(&[good()], &[o]).expect("there is room elsewhere");
            assert_ne!(moved, free);
        }
    }

    /// A plotter scaled by 1.1 gets to 181.8 mm of its 200 mm.
    #[test]
    fn the_cut_stays_where_the_device_gets_to() {
        for mirrored in [false, true] {
            let grid = DeviceGrid {
                media_size: kurbo::Size::new(200.0, 200.0),
                scale: Vec2::new(1.1, 1.1),
                mirror_x: mirrored,
                mirror_y: mirrored,
                ..DeviceGrid::new(20.0, Point::ZERO)
            };
            let s = PipelineSettings {
                compensation: Compensation::Host(HostSettings {
                    device_grid: Some(grid),
                    ..HostSettings::new(D, 0.0)
                }),
                ..settings()
            };
            // The end the device does not get to is beside the shape.
            let at = if mirrored { 21.0 } else { 169.0 };
            let plan = planned(&[square(1, at, at, 10.0)], &s);
            let (a, b) = cut_of(&plan).expect("room on the inner side");
            for q in [a, b].map(|q| grid.to_units(q)) {
                for v in [q.x, q.y] {
                    assert!((0.0..=4000.0).contains(&v), "{q:?}, mirrored {mirrored}");
                }
            }
        }
    }

    /// [`OtherStep::of`] has the lines of the plan, weeds included, though it
    /// plans nothing: each point of one lies on a line of the other.
    #[test]
    fn another_step_has_the_lines_of_its_plan() {
        use flatcraft_core::document::{WeedLines, WeedSettings};
        let paths = [
            square(1, 40.0, 40.0, 30.0),
            square(1, 50.0, 50.0, 10.0),
            square(2, 90.0, 95.0, 20.0),
            path(3, &[p(20.0, 20.0), p(35.0, 22.0), p(30.0, 160.0)], false),
        ];
        for monotonic_feed in [false, true] {
            let s = PipelineSettings {
                align: false,
                passes: 3,
                monotonic_feed,
                weed: WeedSettings {
                    weed_box: true,
                    margin_mm: 5.0,
                    lines: WeedLines::Both,
                    ..WeedSettings::default()
                },
                ..settings()
            };
            let plan = planned(&paths, &s);
            let other = OtherStep::of(&paths, &s, &Regions::new(), s.cutting_area);
            assert!(plan.toolpaths.iter().any(|t| t.kind == ToolpathKind::Weed));
            let on = |q: Point, lines: &[Toolpath]| {
                lines
                    .iter()
                    .flat_map(|t| segments(&t.points))
                    .any(|(a, b)| {
                        use kurbo::ParamCurveNearest;
                        kurbo::Line::new(a, b).nearest(q, 0.0).distance_sq < 1e-12
                    })
            };
            for (from, to) in [
                (&plan.toolpaths, &other.paths),
                (&other.paths, &plan.toolpaths),
            ] {
                for (a, b) in from.iter().flat_map(|t| segments(&t.points)) {
                    for k in 0..=4 {
                        let q = a.lerp(b, f64::from(k) / 4.0);
                        assert!(on(q, to), "{q:?}, bands {monotonic_feed}");
                    }
                }
            }
            for (x, y) in [(45.0, 45.0), (55.0, 55.0), (100.0, 100.0), (30.0, 60.0)] {
                assert_eq!(other.kept.is_kept(p(x, y)), plan.kept.is_kept(p(x, y)));
            }
        }
    }

    /// The strip of a job whose first line lies `along` and `across` from the
    /// corner of `area`.
    fn strip(corner: Point, along: f64, across: f64) -> Option<StartStrip> {
        Some(StartStrip {
            corner,
            along_mm: along,
            across_mm: across,
        })
    }

    /// A big piece with a small one in the middle, cut first: there is no
    /// waste near it.
    fn deep(at: Point) -> [PlacedPath; 2] {
        [
            square(1, at.x, at.y, 100.0),
            square(2, at.x + 40.0, at.y + 40.0, 20.0),
        ]
    }

    #[test]
    fn the_strip_before_the_job_is_the_second_place() {
        // The job in each corner of the area, 5 mm from its edges.
        for (corner, at) in [
            (p(0.0, 0.0), p(5.0, 5.0)),
            (p(200.0, 0.0), p(95.0, 5.0)),
            (p(0.0, 200.0), p(5.0, 95.0)),
            (p(200.0, 200.0), p(95.0, 95.0)),
        ] {
            let none = planned(&deep(at), &settings());
            assert_eq!(none.alignment, Alignment::NoRoom, "{corner:?}");
            let s = PipelineSettings {
                start_strip: strip(corner, 5.0, 5.0),
                ..settings()
            };
            let out = planned(&deep(at), &s);
            assert_eq!(out.alignment, Alignment::Cut, "{corner:?}");
            let line = &out.toolpaths[0].points;
            let far = line.iter().map(|q| q.distance(corner)).fold(0.0, f64::max);
            assert!(far < 6.5, "{corner:?} {line:?}");
            let job = Rect::from_origin_size(at, (100.0, 100.0));
            for q in line {
                let edge = q.x.min(q.y).min(200.0 - q.x).min(200.0 - q.y);
                assert!(edge >= ALIGN_CLEAR_MM + D, "{q:?}");
                let (x, y) = (
                    (job.x0 - q.x).max(q.x - job.x1).max(0.0),
                    (job.y0 - q.y).max(q.y - job.y1).max(0.0),
                );
                assert!(x.hypot(y) >= ALIGN_CLEAR_MM + D, "{q:?}");
            }
        }
    }

    /// Only where it is wide enough, near the first path before all else, and
    /// clear of what another step has there.
    #[test]
    fn the_strip_keeps_every_rule() {
        let on = |along, across, others: Vec<OtherStep>| PipelineSettings {
            start_strip: strip(p(0.0, 0.0), along, across),
            other_steps: others.into(),
            ..settings()
        };
        let at = |x: f64, y: f64| deep(p(x, y));
        // 2 x (1 + 0.45 + 0.05) mm is the least.
        let out = planned(&at(2.9, 2.9), &on(2.9, 2.9, Vec::new()));
        assert_eq!(out.alignment, Alignment::NoRoom);
        let out = planned(&at(3.1, 0.5), &on(0.5, 3.1, Vec::new()));
        assert_eq!(out.alignment, Alignment::Cut, "beside it");
        // Another step has cut the corner: the next spot along the strip.
        let other = planned(&[square(9, 0.0, 0.0, 30.0)], &settings());
        let out = planned(&at(40.0, 40.0), &on(40.0, 40.0, vec![as_other(&other)]));
        let line = &out.toolpaths[0].points;
        assert_eq!(out.toolpaths[0].kind, ToolpathKind::Alignment);
        assert!(line.iter().all(|q| q.x > 31.0 || q.y > 31.0), "{line:?}");
        // A single square has its spot near its corner, as before.
        let one = [square(1, 40.0, 40.0, 20.0)];
        let (with, without) = (
            planned(&one, &on(40.0, 40.0, Vec::new())),
            planned(&one, &settings()),
        );
        assert_eq!(with, without);
    }
}
