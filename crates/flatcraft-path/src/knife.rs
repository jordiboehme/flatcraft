//! Stage 9: the knife. Start alignment, exact host compensation and corner
//! modes.

use flatcraft_core::document::ObjectId;
use kurbo::{Point, Rect, Vec2};

use crate::containment::{KeptMaterial, signed_area};
use crate::plan::{
    ASSUMED_START_HEADING, AlignmentStroke, AppliedCompensation, AxisRun, CORNER_DEG, KeepSide,
    PathRef, PipelineSettings, Toolpath, ToolpathKind, WASTE_SEG,
};
use crate::quantize::{self, DeviceGrid};
use crate::rings;

/// The largest start turn swivelled in place at a waste-side corner. A
/// lead-in turns only up to this much along its line. Provisional: the
/// model cannot rate it, and the first test cuts on a real plotter decide it.
pub const SWIVEL_MAX_DEG: f64 = 90.0;

/// The tip radius of the arc lead-in. Pinned by Task 10's
/// `hole_lead_in_choice`: the smallest of 0.5, 1, 2 and 3 mm whose starts
/// stay within `ALGORITHM_LIMIT_MM`, push nothing, touch no kept material
/// and take the arc lead-in in every hole (radius 1 to 10 mm). Every radius
/// meets the deviation, push and kept limits; only 0.5 mm takes the arc on
/// every hole (1 mm and larger do not fit the 1 or 2 mm holes). It also
/// wastes the least (0.8 mm against 3.2 mm at 2 mm).
pub const HOLE_LEAD_IN_RADIUS_MM: f64 = 0.5;

/// The angle between two axis points of an arc. Pinned by Task 10's
/// `arc_step_choice`: the largest of 30, 20, 15, 10 and 5 deg whose corner
/// deviation and pivot drift stay within `ALGORITHM_LIMIT_MM` on every
/// star tip and on 178 and 180 deg turns. 10 deg measures 0.0026 mm at
/// 180 deg; 15 deg measures 0.0058.
pub const ARC_STEP_DEG: f64 = 10.0;

/// The start error a lead-in aims for: the same value as
/// `flatcraft_sim::ALGORITHM_LIMIT_MM`, which this crate cannot see.
pub const ALGORITHM_LIMIT_MM: f64 = 0.005;

/// How far a waste move keeps off every cut.
pub const WASTE_CLEARANCE_MM: f64 = 0.1;

/// What host compensation does at a corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CornerMode {
    Arc,
    LiftOvershoot { overshoot_mm: f64 },
}

/// The host compensation values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HostSettings {
    pub offset_mm: f64,
    pub pivot_threshold_deg: f64,
    pub swivel_max_deg: f64,
    pub hole_lead_in_radius_mm: f64,
    pub arc_step_deg: f64,
    /// The device units, when the plan is for a known device: the runs are
    /// then rounded to them without pushing the blade
    /// ([`crate::quantize::round_runs`]). `None` keeps the exact (float)
    /// axis runs.
    pub device_grid: Option<DeviceGrid>,
}

impl HostSettings {
    pub fn new(offset_mm: f64, pivot_threshold_deg: f64) -> Self {
        Self {
            offset_mm,
            pivot_threshold_deg,
            swivel_max_deg: SWIVEL_MAX_DEG,
            hole_lead_in_radius_mm: HOLE_LEAD_IN_RADIUS_MM,
            arc_step_deg: ARC_STEP_DEG,
            device_grid: None,
        }
    }
}

/// Where the knife is steered.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Compensation {
    Tip,
    Host(HostSettings),
}

/// The turn below which a start needs no swivel arc: the blade drops on
/// P0 and moves on.
pub const ALIGNED_DEG: f64 = 1.0;

/// Axis points closer than this are one point.
const SAME_POINT_MM: f64 = 1e-9;

/// The largest spacing of the samples of a waste check, along the planned
/// tip path. It holds two guarantees for a move that crosses kept
/// material at any angle:
/// - Farther than 2d from the join, a crossed cut has a sample within
///   `CHECK_STEP_MM / 2` of it, which is below [`WASTE_CLEARANCE_MM`], so
///   the clearance test refuses the move.
/// - Within 2d of the join, where a sample may touch kept material by up
///   to [`ALGORITHM_LIMIT_MM`], a kept sliver at least
///   `2 * ALGORITHM_LIMIT_MM + CHECK_STEP_MM` (0.03 mm) wide has a sample
///   deeper than that in it, so the move is refused.
const CHECK_STEP_MM: f64 = 0.02;

/// Apply the knife stage to the ordered `paths` (after passes).
///
/// - With an alignment stroke, a [`ToolpathKind::Alignment`] toolpath along
///   it is inserted first. It is cut with the blade as it is, so it turns
///   the blade to the stroke direction.
/// - [`Compensation::Tip`] leaves every `axis` at `None` and returns
///   [`AppliedCompensation::Tip`].
/// - [`Compensation::Host`] sets `axis` on every toolpath and returns
///   [`AppliedCompensation::Host`]. The axis runs are the exact inverse of
///   the drag knife model: the axis is `d` ahead of the tip along the
///   tangent, with an arc round every vertex that turns more than the pivot
///   threshold, and each run starts aligned (see [`Knife::align`]).
///
/// The heading into toolpath k is the blade heading after toolpath k - 1:
/// the direction of its last move, which for a closed ring is the
/// `exit_state` heading after its overcut. It is `start_heading` for the
/// first toolpath, or the stroke direction after an alignment stroke.
/// `kept` is the job's kept material: every waste move is checked against
/// it. With [`HostSettings::device_grid`] the runs are then rounded to the
/// device units ([`quantize::round_runs`]).
pub fn apply(
    paths: &mut Vec<Toolpath>,
    s: &PipelineSettings,
    kept: &KeptMaterial,
    start_heading: Vec2,
) -> AppliedCompensation {
    apply_rounded(paths, s, kept, start_heading).0
}

/// [`apply`], with what the rounding to the device units did (the
/// default report when the runs are not rounded).
pub fn apply_rounded(
    paths: &mut Vec<Toolpath>,
    s: &PipelineSettings,
    kept: &KeptMaterial,
    start_heading: Vec2,
) -> (AppliedCompensation, quantize::RoundReport) {
    if let Some(stroke) = s.alignment_stroke {
        let source = paths.first().map_or(
            PathRef {
                object: ObjectId(0),
                path_index: 0,
            },
            |t| t.source,
        );
        paths.insert(0, stroke_toolpath(&stroke, source));
    }
    let Compensation::Host(hs) = s.compensation else {
        return (AppliedCompensation::Tip, quantize::RoundReport::default());
    };
    let knife = Knife {
        d: hs.offset_mm,
        hs,
        corner: s.corner_mode,
        kept,
        area: s.cutting_area,
        // Without device units the run stays the exact inverse.
        chord_mm: hs.device_grid.map_or(0.0, |_| s.flatten_tolerance_mm),
    };
    let mut heading = unit_or(start_heading, ASSUMED_START_HEADING);
    for t in paths.iter_mut() {
        let (runs, end) = match t.kind {
            ToolpathKind::Alignment => {
                let run = AxisRun {
                    points: t.points.clone(),
                    seg: vec![WASTE_SEG; t.points.len()],
                    speed: Vec::new(),
                };
                (vec![run], heading_after(t, heading))
            }
            ToolpathKind::Cut | ToolpathKind::Weed => knife.runs(t, heading),
        };
        t.axis = Some(runs);
        heading = end;
    }
    // A push it keeps (to hold the cut within `MAX_DROP_MM`) and a waste
    // move it cannot keep out of kept material are counted in the report:
    // the plan carries it and the job warns.
    let report = hs
        .device_grid
        .map_or_else(quantize::RoundReport::default, |grid| {
            quantize::round_runs(paths, &grid, hs.offset_mm, start_heading, kept)
        });
    (
        AppliedCompensation::Host {
            offset_mm: hs.offset_mm,
        },
        report,
    )
}

/// The head position and the blade heading after `paths`, starting at
/// `home` with `start_heading` (Ruling F9). The head is the last point of
/// the last axis run, the heading the direction of the last move.
pub fn end_state(paths: &[Toolpath], home: Point, start_heading: Vec2) -> (Point, Vec2) {
    let mut end = home;
    let mut heading = unit_or(start_heading, ASSUMED_START_HEADING);
    for t in paths {
        if let Some(&last) = t.runs().iter().rev().find_map(|r| r.points.last()) {
            end = last;
        }
        heading = heading_after(t, heading);
    }
    (end, heading)
}

/// The largest hole lead-in radius `plan` takes, mm. Task 10 measured 0.5
/// to 3 mm; far larger radii only make the knife stage sample long arcs.
pub const MAX_HOLE_LEAD_IN_RADIUS_MM: f64 = 10.0;

/// The smallest arc step `plan` takes, degrees. Task 10 measured 5 to 30
/// deg; a tiny step makes an arc take an endless number of points.
pub const MIN_ARC_STEP_DEG: f64 = 0.5;

/// The first knife value of `s` that is out of range, for `plan`'s
/// validation: offsets, radii and the overshoot must be finite and at least
/// 0, the host offset at most [`flatcraft_core::limits::MAX_HOST_OFFSET_MM`]
/// and the hole lead-in radius at most [`MAX_HOLE_LEAD_IN_RADIUS_MM`], the
/// angles from 0 to 180 degrees, the arc step at least
/// [`MIN_ARC_STEP_DEG`] and a device grid without an invalid value
/// ([`DeviceGrid::invalid_value`]), which is the value reported. The
/// bounds keep a library caller from making the knife stage loop for ever.
pub(crate) fn invalid_value(s: &PipelineSettings) -> Option<f64> {
    let mut bad = Vec::new();
    if let Compensation::Host(h) = s.compensation {
        let length = |v: f64, max: f64| !(v.is_finite() && (0.0..=max).contains(&v));
        let angle = |v: f64| !(v.is_finite() && (0.0..=180.0).contains(&v));
        bad.extend(
            [
                (
                    h.offset_mm,
                    length(h.offset_mm, flatcraft_core::limits::MAX_HOST_OFFSET_MM),
                ),
                (
                    h.hole_lead_in_radius_mm,
                    length(h.hole_lead_in_radius_mm, MAX_HOLE_LEAD_IN_RADIUS_MM),
                ),
                (h.pivot_threshold_deg, angle(h.pivot_threshold_deg)),
                (h.swivel_max_deg, angle(h.swivel_max_deg)),
                (
                    h.arc_step_deg,
                    angle(h.arc_step_deg) || h.arc_step_deg < MIN_ARC_STEP_DEG,
                ),
                (
                    h.device_grid.and_then(|g| g.invalid_value()).unwrap_or(0.0),
                    h.device_grid.is_some_and(|g| g.invalid_value().is_some()),
                ),
            ]
            .into_iter()
            .filter(|&(_, b)| b),
        );
    }
    if let CornerMode::LiftOvershoot { overshoot_mm } = s.corner_mode
        && !(overshoot_mm.is_finite() && overshoot_mm >= 0.0)
    {
        bad.push((overshoot_mm, true));
    }
    bad.first().map(|&(v, _)| v)
}

/// The toolpath of an alignment stroke: one open waste move.
fn stroke_toolpath(stroke: &AlignmentStroke, source: PathRef) -> Toolpath {
    let dir = unit_or(stroke.direction, ASSUMED_START_HEADING);
    let mut t = Toolpath::new(
        vec![stroke.start, stroke.start + stroke.length_mm * dir],
        false,
        source,
    );
    t.kind = ToolpathKind::Alignment;
    t
}

/// The blade heading after `t`: the direction of its last move, or
/// `before` when it has none.
fn heading_after(t: &Toolpath, before: Vec2) -> Vec2 {
    t.points
        .windows(2)
        .rev()
        .map(|w| w[1] - w[0])
        .find(|v| v.hypot() > 0.0)
        .map_or(before, Vec2::normalize)
}

/// `v` with length 1, or `fallback` when it has no direction.
pub(crate) fn unit_or(v: Vec2, fallback: Vec2) -> Vec2 {
    let len = v.hypot();
    if len > 0.0 && len.is_finite() {
        v / len
    } else {
        fallback
    }
}

/// The signed turn in radians from `a` to `b`, in (-pi, pi]. An exact
/// reversal turns -pi: counter-clockwise as seen on the canvas (y down),
/// the sense of `RingDirection::Ccw`.
pub(crate) fn signed_turn(a: Vec2, b: Vec2) -> f64 {
    let t = a.cross(b).atan2(a.dot(b));
    if t.abs() == std::f64::consts::PI {
        -std::f64::consts::PI
    } else {
        t
    }
}

/// `v` turned by `angle` radians (positive turns +x towards +y).
pub(crate) fn rotate(v: Vec2, angle: f64) -> Vec2 {
    let (sin, cos) = angle.sin_cos();
    Vec2::new(v.x * cos - v.y * sin, v.x * sin + v.y * cos)
}

/// One axis run under construction.
#[derive(Default)]
struct Run {
    points: Vec<Point>,
    seg: Vec<u32>,
}

impl Run {
    /// Add `p`, unless it is the same point as the last one. The first
    /// point is the drop point and always a waste move.
    fn push(&mut self, p: Point, seg: u32) {
        match self.points.last() {
            Some(last) if last.distance(p) < SAME_POINT_MM => {}
            Some(_) => {
                self.points.push(p);
                self.seg.push(seg);
            }
            None => {
                self.points.push(p);
                self.seg.push(WASTE_SEG);
            }
        }
    }

    fn finish(self) -> AxisRun {
        AxisRun {
            points: self.points,
            seg: self.seg,
            speed: Vec::new(),
        }
    }
}

/// The heading of the curve at the vertex between its chords `a` and `b`,
/// or `None` when the vertex is a corner.
///
/// A chord of length `l` that leaves its arc by at most `chord_mm` turns
/// from the arc's heading at its end by at most `4 * chord_mm / l`. So the
/// vertex lies on a curve when its turn is not more than both chords allow
/// together, and below [`CORNER_DEG`]. The turn is shared out by the
/// lengths (the circle through the three points), but no chord takes more
/// than it may: a long line that runs into a curve keeps its heading.
fn curve_heading(a: Vec2, b: Vec2, chord_mm: f64) -> Option<Vec2> {
    let turn = signed_turn(a, b);
    let (la, lb) = (a.hypot(), b.hypot());
    let (most_a, most_b) = (4.0 * chord_mm / la, 4.0 * chord_mm / lb);
    let angle = turn.abs();
    if angle.to_degrees() >= CORNER_DEG || angle > most_a + most_b {
        return None;
    }
    let share = (angle * la / (la + lb)).min(most_a).max(angle - most_b);
    Some(rotate(a / la, turn.signum() * share))
}

/// The headings of the drawn line at the start and at the end of each of
/// `chords`: that of the curve where two chords of one meet
/// ([`curve_heading`]), and its mirror image at the other end of the chord
/// when a corner or the end of the line is there. A chord between two
/// corners is a straight line. `before` is the chord that ends where the
/// first one starts, on a ring.
fn headings(chords: &[Vec2], before: Option<Vec2>, chord_mm: f64) -> Vec<(Vec2, Vec2)> {
    let joint = |k: usize| curve_heading(*chords.get(k)?, *chords.get(k + 1)?, chord_mm);
    let mut start = before.and_then(|b| curve_heading(b, chords[0], chord_mm));
    (0..chords.len())
        .map(|k| {
            let t = chords[k].normalize();
            let end = joint(k);
            let mirror = |h: Vec2| rotate(t, -signed_turn(t, h));
            let here = (
                start.or(end.map(mirror)).unwrap_or(t),
                end.or(start.map(mirror)).unwrap_or(t),
            );
            start = end;
            here
        })
        .collect()
}

/// How far the axis point of a vertex on a curve moves away from the curve's
/// centre, for the chords `a` and `b` that meet there with the heading `at`:
/// half the height of the arc over them. The vertices lie on the curve and
/// its chords inside it, so without this every error is on the inside.
fn half_height(a: Vec2, b: Vec2, at: Vec2) -> Vec2 {
    let bow = |l: Vec2, turn: f64| l.hypot() * turn.abs() / 4.0;
    let mean = (bow(a, signed_turn(a, at)) + bow(b, signed_turn(at, b))) / 2.0;
    -signed_turn(a, b).signum() * mean / 2.0 * at.turn_90()
}

/// The segment of the first lap of the ring `t` on which `t` ends with its
/// overcut, and how much of it the overcut cuts. `None` without an overcut
/// at the end.
fn overcut_end(t: &Toolpath) -> Option<(usize, f64)> {
    let count = t.lap_range.len().saturating_sub(1);
    let last = t.points.len().checked_sub(2)?;
    if !t.closed || t.lap_range.start != 0 || count == 0 || last < count {
        return None;
    }
    let len = |i: usize| t.points[i].distance(t.points[i + 1]);
    let whole = last % count;
    let part = len(last) / len(whole);
    (part > 0.0 && part.is_finite()).then_some((whole, part.min(1.0)))
}

/// How a run start may be aligned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Start {
    /// An open path: it has no waste side.
    Open,
    /// The start of a closed ring. `waste_corner`: P0 is a corner whose
    /// forward extension lies in waste.
    Ring { waste_corner: bool },
    /// The restart after a LiftOvershoot lift.
    Restart,
}

/// Host compensation of one job.
struct Knife<'a> {
    d: f64,
    hs: HostSettings,
    corner: CornerMode,
    kept: &'a KeptMaterial,
    area: Rect,
    /// How far a chord of a flattened curve may lie from the curve, mm
    /// ([`curve_heading`]).
    chord_mm: f64,
}

impl Knife<'_> {
    /// The axis runs of the `Cut` toolpath `t`, entered with heading `h`,
    /// and the heading they end with.
    fn runs(&self, t: &Toolpath, h: Vec2) -> (Vec<AxisRun>, Vec2) {
        let p = &t.points;
        let d = self.d;
        // The segments with length, with their unit tangents. A
        // zero-length segment has no tangent and moves nothing.
        let segs: Vec<(usize, Vec2)> = p
            .windows(2)
            .enumerate()
            .filter_map(|(i, w)| {
                let v = w[1] - w[0];
                let len = v.hypot();
                (len > 0.0).then(|| (i, v / len))
            })
            .collect();
        let Some(&(first, t0)) = segs.first() else {
            let mut run = Run::default();
            if let Some(&p0) = p.first() {
                run.push(p0 + d * h, WASTE_SEG);
            }
            return (vec![run.finish()], h);
        };
        let area = if t.closed {
            signed_area(rings::ring_of(t.lap()))
        } else {
            0.0
        };
        let start = if !t.closed {
            Start::Open
        } else {
            Start::Ring {
                waste_corner: self.start_is_waste_corner(t, area, t0),
            }
        };
        let (lead_end, closing) = lift_exempt(t);
        let mut chords: Vec<Vec2> = segs.iter().map(|&(i, _)| p[i + 1] - p[i]).collect();
        // An overcut ends somewhere along a chord that the lap cut whole.
        let end = overcut_end(t);
        if let (Some((i, _)), Some(last)) = (end, chords.last_mut()) {
            *last = p[i + 1] - p[i];
        }
        let mut headings = headings(&chords, self.chord_before(t), self.chord_mm);
        let on_lap = end.and_then(|(i, part)| {
            let k = segs.binary_search_by_key(&i, |s| s.0).ok()?;
            let (from, to) = headings[k];
            // The curve turns evenly along the chord.
            Some(rotate(from, signed_turn(from, to) * part))
        });
        let at_end = headings.len() - 1;
        if let Some(end) = on_lap {
            headings[at_end].1 = end;
        }
        let end_heading = headings[at_end].1;

        let mut runs = Vec::new();
        let mut run = Run::default();
        self.align(&mut run, p[first], h, t0, start);
        // The start keeps to the chord, whose way in has more room. The
        // blade then turns the bit to the heading of the curve.
        self.arc(&mut run, p[first], t0, headings[0].0, WASTE_SEG);
        for (k, &(i, ti)) in segs.iter().enumerate() {
            // The headings into and out of the vertex. On a curve they are
            // one, and the vertex gets a single point.
            let into = headings[k].1;
            let end = p[i + 1] + d * into;
            let Some(&(j, tj)) = segs.get(k + 1) else {
                run.push(end, i as u32);
                break;
            };
            let out = headings[k + 1].0;
            if into == out {
                run.push(end + half_height(chords[k], chords[k + 1], into), i as u32);
                continue;
            }
            run.push(end, i as u32);
            let v = p[j];
            let turn = signed_turn(ti, tj);
            let lift = match self.corner {
                CornerMode::LiftOvershoot { overshoot_mm } => (t.closed
                    && turn.abs().to_degrees() >= CORNER_DEG
                    && j < closing
                    && lead_end.is_none_or(|end| i + 1 > end)
                    && waste_side(t.keep, area, ti, tj)
                    && self.overshoot_ok(v, ti, overshoot_mm))
                .then_some(overshoot_mm),
                CornerMode::Arc => None,
            };
            let lift = lift.filter(|&e| self.in_area(v + (e + d) * into));
            if let Some(e) = lift {
                run.push(v + (e + d) * into, WASTE_SEG);
                runs.push(std::mem::take(&mut run).finish());
                self.align(&mut run, v, into, out, Start::Restart);
            } else if turn.abs().to_degrees() > self.hs.pivot_threshold_deg {
                self.arc(&mut run, v, into, out, i as u32);
            }
        }
        runs.push(run.finish());
        (runs, end_heading)
    }

    /// The last chord of the lap, when `t` starts with its lap: it ends
    /// where the first one starts. `None` for an open path.
    fn chord_before(&self, t: &Toolpath) -> Option<Vec2> {
        if !t.closed || t.lap_range.start != 0 {
            return None;
        }
        let mut back = t.lap().windows(2).rev().map(|w| w[1] - w[0]);
        back.find(|v| v.hypot() > 0.0)
    }

    /// Whether a closed ring starts at a waste-side corner: `points[0]` is
    /// the first vertex of the lap, the turn there is a corner and its
    /// forward extension lies in waste. A pass that starts on its overcut
    /// (a reversed pass) does not start at a corner.
    fn start_is_waste_corner(&self, t: &Toolpath, area: f64, t0: Vec2) -> bool {
        let Some(t_in) = self.chord_before(t) else {
            return false;
        };
        let t_in = t_in.normalize();
        signed_turn(t_in, t0).abs().to_degrees() >= CORNER_DEG && waste_side(t.keep, area, t_in, t0)
    }

    /// Push the axis points of an arc of radius d round `c`, from the
    /// heading `from` to `to` the short way, at most `arc_step_deg` apart.
    /// The last point is exactly `c + d * to`.
    fn arc(&self, run: &mut Run, c: Point, from: Vec2, to: Vec2, seg: u32) {
        let turn = signed_turn(from, to);
        let m = (turn.abs().to_degrees() / self.hs.arc_step_deg)
            .ceil()
            .max(1.0) as usize;
        for k in 1..m {
            run.push(c + self.d * rotate(from, turn * k as f64 / m as f64), seg);
        }
        run.push(c + self.d * to, seg);
    }

    /// Start a run at P0 = `p0` with the blade at heading `h`, so the tip
    /// is on P0 and the blade along `t0` when the axis reaches
    /// `p0 + d * t0`. With theta the turn from `h` to `t0`:
    ///
    /// - theta <= [`ALIGNED_DEG`]: no swivel arc, the tip drops on P0.
    /// - An open path: a swivel in place (it has no waste side, and a
    ///   lead-in would lengthen it).
    /// - A ring start at a waste-side corner with theta <= `swivel_max_deg`:
    ///   a swivel in place.
    /// - Otherwise a tractrix lead-in on the backward extension, then the
    ///   arc lead-in, then a swivel in place. A restart after a lift tries
    ///   the lead-in first.
    fn align(&self, run: &mut Run, p0: Point, h: Vec2, t0: Vec2, start: Start) {
        let theta = signed_turn(h, t0).abs().to_degrees();
        let swivel = theta <= ALIGNED_DEG
            || self.d <= 0.0
            || match start {
                Start::Open => true,
                Start::Ring { waste_corner } => waste_corner && theta <= self.hs.swivel_max_deg,
                Start::Restart => false,
            };
        if swivel || !(self.lead_in(run, p0, h, t0) || self.hole_arc(run, p0, h, t0)) {
            self.swivel(run, p0, h, t0);
        }
    }

    /// Drop with the tip on `p0` and swivel the blade from `h` to `t0`.
    fn swivel(&self, run: &mut Run, p0: Point, h: Vec2, t0: Vec2) {
        run.push(p0 + self.d * h, WASTE_SEG);
        self.arc(run, p0, h, t0, WASTE_SEG);
    }

    /// The tractrix lead-in. The blade swivels in place only by the turn
    /// above `swivel_max_deg` (to h'), then the axis runs a length L along
    /// the axis line of the first segment, so the tip follows a tractrix
    /// onto the backward extension and reaches P0 with its angle down to
    /// th1 = asin(ALGORITHM_LIMIT_MM / 2d). L is clamped to 2d..8d.
    fn lead_in(&self, run: &mut Run, p0: Point, h: Vec2, t0: Vec2) -> bool {
        let d = self.d;
        let turn = signed_turn(h, t0);
        let theta = turn.abs();
        let thr = theta.min(self.hs.swivel_max_deg.to_radians());
        let h2 = rotate(h, turn.signum() * (theta - thr));
        let th1 = (ALGORITHM_LIMIT_MM / (2.0 * d)).min(1.0).asin();
        let l = (d * ((thr / 2.0).tan() / (th1 / 2.0).tan()).ln()).clamp(2.0 * d, 8.0 * d);
        let a1 = p0 + d * t0 - l * t0;
        let td = a1 - d * h2;
        if !self.drop_ok(td) {
            return false;
        }
        // The tip along the tractrix: phi is the angle from t0 to the
        // tip-to-axis direction, and tan(phi / 2) decays as exp(-s / d).
        let phi0 = signed_turn(t0, h2);
        let n = (l / CHECK_STEP_MM).ceil().max(1.0) as usize;
        let ok = (1..=n).all(|k| {
            let s = l * k as f64 / n as f64;
            let phi = 2.0 * ((phi0 / 2.0).tan() * (-s / d).exp()).atan();
            let tip = a1 + s * t0 - d * rotate(t0, phi);
            self.path_ok(tip, p0, true)
        });
        if !ok {
            return false;
        }
        let mut moves = Run::default();
        moves.push(td + d * h, WASTE_SEG);
        if theta - thr > 0.0 {
            self.arc(&mut moves, td, h, h2, WASTE_SEG);
        }
        moves.push(a1, WASTE_SEG);
        self.take(run, moves, p0, t0)
    }

    /// Append the waste axis points `moves` and then `p0 + d * t0` to
    /// `run`, if every one of `moves` lies in the cutting area: the device
    /// addresses the axis, not the tip. Otherwise push nothing and return
    /// false, so the next option is tried.
    fn take(&self, run: &mut Run, moves: Run, p0: Point, t0: Vec2) -> bool {
        if !moves.points.iter().all(|&q| self.in_area(q)) {
            return false;
        }
        for q in moves.points {
            run.push(q, WASTE_SEG);
        }
        run.push(p0 + self.d * t0, WASTE_SEG);
        true
    }

    /// The arc lead-in: a 90 deg tip arc of radius rho =
    /// `hole_lead_in_radius_mm` that ends tangent to `t0` at P0, on the
    /// waste side: the side the waste check accepts. The drop point needs
    /// the clearance; the rest of the arc only needs to be waste. Its axis
    /// points are [`hole_arc_step_deg`] apart. There is no smaller radius
    /// to fall back to: the default is already the smallest the Task 10
    /// sweep tried, so a hole too small for it swivels in place.
    fn hole_arc(&self, run: &mut Run, p0: Point, h: Vec2, t0: Vec2) -> bool {
        let d = self.d;
        let quarter = std::f64::consts::FRAC_PI_2;
        let normal = t0.turn_90();
        let rho = self.hs.hole_lead_in_radius_mm;
        for n in [normal, -normal] {
            // The tip at angle a before P0, and its direction of motion.
            let tip = |a: f64| p0 + rho * (1.0 - a.cos()) * n - rho * a.sin() * t0;
            let dir = |a: f64| a.cos() * t0 - a.sin() * n;
            let td = tip(quarter);
            if !self.drop_ok(td) {
                continue;
            }
            let samples = (rho * quarter / CHECK_STEP_MM).ceil().max(1.0) as usize;
            let ok = (1..samples).all(|k| {
                let a = quarter * (1.0 - k as f64 / samples as f64);
                self.path_ok(tip(a), p0, false)
            });
            if !ok {
                continue;
            }
            let mut moves = Run::default();
            moves.push(td + d * h, WASTE_SEG);
            self.arc(&mut moves, td, h, dir(quarter), WASTE_SEG);
            let step = hole_arc_step_deg(rho, self.hs.arc_step_deg);
            let m = (90.0 / step).ceil().max(1.0) as usize;
            for k in 1..m {
                let a = quarter * (1.0 - k as f64 / m as f64);
                moves.push(tip(a) + d * dir(a), WASTE_SEG);
            }
            if self.take(run, moves, p0, t0) {
                return true;
            }
        }
        false
    }

    /// Whether the overshoot of `e` past the vertex `v` along `t` passes
    /// the waste check.
    fn overshoot_ok(&self, v: Point, t: Vec2, e: f64) -> bool {
        let n = (e / CHECK_STEP_MM).ceil().max(1.0) as usize;
        (1..=n).all(|k| self.path_ok(v + e * k as f64 / n as f64 * t, v, true))
    }

    fn in_area(&self, p: Point) -> bool {
        const EPS: f64 = 1e-6;
        let a = self.area;
        p.is_finite()
            && (a.x0 - EPS..=a.x1 + EPS).contains(&p.x)
            && (a.y0 - EPS..=a.y1 + EPS).contains(&p.y)
    }

    /// A drop point: in the cutting area, in waste and at least
    /// [`WASTE_CLEARANCE_MM`] off every cut.
    fn drop_ok(&self, p: Point) -> bool {
        self.in_area(p)
            && !self.kept.is_kept(p)
            && self.kept.distance_to_cut(p) >= WASTE_CLEARANCE_MM
    }

    /// One sample of a waste move that joins the path at `join` (review
    /// C3). It lies in the cutting area and in waste. Within 2d of the join
    /// the tip is on its way onto the cut, so it may touch kept material
    /// by at most [`ALGORITHM_LIMIT_MM`]; farther off it also keeps
    /// [`WASTE_CLEARANCE_MM`] off every cut when `clearance` is set.
    fn path_ok(&self, p: Point, join: Point, clearance: bool) -> bool {
        if !self.in_area(p) {
            return false;
        }
        if p.distance(join) <= 2.0 * self.d {
            return !self.kept.is_kept(p) || self.kept.distance_to_cut(p) <= ALGORITHM_LIMIT_MM;
        }
        !self.kept.is_kept(p) && (!clearance || self.kept.distance_to_cut(p) >= WASTE_CLEARANCE_MM)
    }
}

/// The angle between two axis points of the arc lead-in of radius `rho`:
/// the chord error rule. The step is
/// `min(arc_step_deg, 2 * acos(1 - (ALGORITHM_LIMIT_MM / 4) / rho))`, so
/// the sagitta `rho * (1 - cos(step / 2))` of the tip arc between two
/// points stays at or below a quarter of [`ALGORITHM_LIMIT_MM`] for any
/// radius. The tip follows the arc onto P0, so its chord error becomes the
/// start error. Corner pivot arcs (radius d, the tip stays on the vertex)
/// keep `arc_step_deg`.
pub fn hole_arc_step_deg(rho: f64, arc_step_deg: f64) -> f64 {
    let cos = (1.0 - ALGORITHM_LIMIT_MM / 4.0 / rho).clamp(-1.0, 1.0);
    arc_step_deg.min(2.0 * cos.acos().to_degrees())
}

/// The vertices of a closed ring where LiftOvershoot does not apply, as
/// `(lead_end, closing)` indices into `points`:
///
/// - Every vertex at or after `closing`, the end of the last lap when the
///   overcut follows it (Ruling F7): the overcut stays in Arc mode, also
///   where it runs past a short first segment. `usize::MAX` when there is
///   none (an open path, no overcut, or a reversed pass, whose lap ends
///   the toolpath).
/// - In a reversed pass, which starts with its overcut stretch before the
///   lap, every vertex up to and including `lead_end`, the lap start where
///   the overcut joins the ring. `None` when the lap starts the toolpath.
fn lift_exempt(t: &Toolpath) -> (Option<usize>, usize) {
    if !t.closed {
        return (None, usize::MAX);
    }
    let lead_end = (t.lap_range.start > 0).then_some(t.lap_range.start);
    let lap = t.lap_range.len().saturating_sub(1);
    let end = t.lap_range.start + t.laps as usize * lap;
    let closing = if end + 1 < t.points.len() {
        end
    } else {
        usize::MAX
    };
    (lead_end, closing)
}

/// Whether the forward extension of `t_in` past a vertex where the path
/// turns to `t_out` lies in waste, for a ring of signed area `area` kept
/// on side `keep` ([`rings::waste_extension`], the rule of
/// `rings::extension_in_waste`). An open path (`KeepSide::Both`) has no
/// waste side.
fn waste_side(keep: KeepSide, area: f64, t_in: Vec2, t_out: Vec2) -> bool {
    rings::waste_extension(t_in.cross(t_out), area, keep)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::containment::KeepMode;
    use crate::plan::{
        AlignmentStroke, KeepSide, PathRef, PlacedPath, PlanError, SettingsField, ToolpathKind,
        WASTE_SEG, plan,
    };
    use flatcraft_core::document::ObjectId;
    use kurbo::{BezPath, Rect};

    const D: f64 = 0.3;

    fn p(x: f64, y: f64) -> Point {
        Point::new(x, y)
    }

    fn source() -> PathRef {
        PathRef {
            object: ObjectId(1),
            path_index: 0,
        }
    }

    fn area() -> Rect {
        Rect::new(0.0, 0.0, 300.0, 300.0)
    }

    fn host(pivot_threshold_deg: f64) -> PipelineSettings {
        PipelineSettings {
            overcut_mm: 0.0,
            compensation: Compensation::Host(HostSettings::new(D, pivot_threshold_deg)),
            ..PipelineSettings::with_defaults(area(), Point::ZERO)
        }
    }

    fn kept_of(paths: &[Toolpath]) -> KeptMaterial {
        KeptMaterial::from_toolpaths(paths, |_| KeepMode::Pieces, area())
    }

    /// `paths` through `apply` with `s`, starting with heading `h`.
    fn applied(mut paths: Vec<Toolpath>, s: &PipelineSettings, h: Vec2) -> Vec<Toolpath> {
        let kept = kept_of(&paths);
        let got = apply(&mut paths, s, &kept, h);
        if let Compensation::Host(hs) = s.compensation {
            assert_eq!(
                got,
                AppliedCompensation::Host {
                    offset_mm: hs.offset_mm
                }
            );
        }
        paths
    }

    fn rect_path(x: f64, y: f64, w: f64, h: f64) -> BezPath {
        let mut b = BezPath::new();
        b.move_to((x, y));
        b.line_to((x + w, y));
        b.line_to((x + w, y + h));
        b.line_to((x, y + h));
        b.close_path();
        b
    }

    fn placed(path: BezPath) -> PlacedPath {
        PlacedPath {
            path,
            source: source(),
        }
    }

    /// Structural.
    #[test]
    fn straight_segment_ends_offset_along_tangent() {
        let line = Toolpath::new(vec![p(0.3, 0.0), p(10.3, 0.0)], false, source());
        let out = applied(vec![line], &host(0.0), Vec2::new(1.0, 0.0));
        let runs = out[0].axis.clone().unwrap();
        assert_eq!(runs.len(), 1);
        let want = [p(0.3 + D, 0.0), p(10.3 + D, 0.0)];
        assert_eq!(runs[0].points, want);
        assert_eq!(runs[0].seg, vec![WASTE_SEG, 0]);
    }

    /// Structural: the axis runs round every vertex on a circle of radius
    /// d, at most `ARC_STEP_DEG` apart, carrying the segment into it.
    #[test]
    fn every_vertex_gets_an_arc() {
        let mut ring = Toolpath::new(
            vec![
                p(10.0, 10.0),
                p(20.0, 10.0),
                p(20.0, 20.0),
                p(10.0, 20.0),
                p(10.0, 10.0),
            ],
            true,
            source(),
        );
        ring.keep = KeepSide::Inside;
        let out = applied(vec![ring.clone()], &host(0.0), Vec2::new(1.0, 0.0));
        let runs = out[0].axis.clone().unwrap();
        assert_eq!(runs.len(), 1);
        let run = &runs[0];
        for (j, &v) in ring.points.iter().enumerate().take(4).skip(1) {
            let on: Vec<usize> = (0..run.points.len())
                .filter(|&k| (run.points[k].distance(v) - D).abs() < 1e-9)
                .collect();
            // The segment end plus 90 / ARC_STEP_DEG arc points.
            let arc = (90.0 / ARC_STEP_DEG).ceil() as usize;
            assert_eq!(on.len(), 1 + arc, "vertex {j}: {on:?}");
            assert!(on.iter().all(|&k| run.seg[k] == j as u32 - 1));
            for w in on.windows(2) {
                let (a, b) = (run.points[w[0]] - v, run.points[w[1]] - v);
                let step = a.cross(b).atan2(a.dot(b)).abs().to_degrees();
                assert!(step <= ARC_STEP_DEG + 1e-9, "{step}");
            }
        }
        assert_eq!(
            *run.points.last().unwrap(),
            p(10.0, 10.0) + D * Vec2::new(0.0, -1.0)
        );
    }

    /// [`host`], for the units of a plotter with `units_per_mm`.
    fn host_on_units(units_per_mm: f64) -> PipelineSettings {
        let mut s = host(0.0);
        let Compensation::Host(h) = &mut s.compensation else {
            unreachable!()
        };
        h.device_grid = Some(DeviceGrid::new(units_per_mm, Point::ZERO));
        s
    }

    /// The chords of a circle of radius `r`, `n` to the turn.
    fn circle_line(r: f64, n: usize) -> Vec<Point> {
        (0..=n)
            .map(|k| p(50.0, 50.0) + r * heading(360.0 * k as f64 / n as f64))
            .collect()
    }

    fn heading(deg: f64) -> Vec2 {
        rotate(Vec2::new(1.0, 0.0), deg.to_radians())
    }

    /// On the plotter's units a vertex of a flattened curve gets one axis
    /// point. The exact run there is a step sideways between two steps
    /// ahead, so the head would turn by about 90 deg at every point.
    #[test]
    fn a_curve_gets_one_axis_point_per_vertex() {
        // 23 chords of a circle of 1 mm leave it by 0.0093 mm.
        let line = Toolpath::new(circle_line(1.0, 23), false, source());
        let n = line.points.len();
        let out = applied(
            vec![line.clone()],
            &host_on_units(40.0),
            Vec2::new(0.0, 1.0),
        );
        let run = &out[0].axis.as_ref().unwrap()[0];
        // One for each vertex; the swivel at the start may take one more.
        assert!(
            (n..=n + 2).contains(&run.points.len()),
            "{}",
            run.points.len()
        );
        // Without the way in, where the blade turns on the spot.
        let turn: f64 = turns_of(&run.points[3..]).iter().map(|a| a.abs()).sum();
        assert!(turn < 1.2 * 360.0, "{turn}");
        // In floats the run stays the exact inverse.
        let exact = applied(vec![line], &host(0.0), Vec2::new(0.0, 1.0));
        let exact = &exact[0].axis.as_ref().unwrap()[0].points;
        assert!(exact.len() > 2 * n, "{}", exact.len());
    }

    /// The turns of a polyline at its points, degrees.
    fn turns_of(points: &[Point]) -> Vec<f64> {
        let moves: Vec<Vec2> = points.windows(2).map(|w| w[1] - w[0]).collect();
        moves
            .windows(2)
            .map(|m| signed_turn(m[0], m[1]).to_degrees())
            .collect()
    }

    /// Lines that meet at an angle are no curve, however small the turn:
    /// each vertex keeps its arc.
    #[test]
    fn lines_that_meet_at_an_angle_are_corners() {
        for deg in [1.0, 5.0, 20.0, 29.0, 30.0, 90.0] {
            let (a, b) = (10.0 * heading(0.0), 10.0 * heading(deg));
            assert_eq!(curve_heading(a, b, 0.01), None, "{deg}");
        }
        // Short chords with a turn no arc within the tolerance has.
        assert_eq!(
            curve_heading(0.5 * heading(0.0), 0.5 * heading(20.0), 0.01),
            None
        );
        // And a corner stays one between the shortest chords.
        assert_eq!(
            curve_heading(0.05 * heading(0.0), 0.05 * heading(90.0), 0.01),
            None
        );
    }

    /// Equal chords share the turn; a long line that runs into a curve
    /// keeps its heading, and the chord takes the turn.
    #[test]
    fn a_curve_has_one_heading_at_a_vertex() {
        let deg = |h: Vec2| h.y.atan2(h.x).to_degrees();
        let even = curve_heading(0.3 * heading(0.0), 0.3 * heading(-14.0), 0.01).unwrap();
        assert!((deg(even) + 7.0).abs() < 1e-9, "{}", deg(even));
        let joint = curve_heading(20.0 * heading(0.0), 0.3 * heading(7.0), 0.01).unwrap();
        assert!((0.0..0.2).contains(&deg(joint)), "{}", deg(joint));
    }

    /// Between the chords of a circle the axis point moves out by half their
    /// height, whichever way round, and between straight pieces not at all.
    #[test]
    fn a_vertex_moves_out_by_half_the_height_of_its_chords() {
        let (r, step) = (2.0f64, 10f64.to_radians());
        let height = r * (1.0 - (step / 2.0).cos());
        for sign in [1.0, -1.0] {
            let chord = |k: f64| 2.0 * r * (step / 2.0).sin() * heading(sign * 10.0 * k);
            let at = heading(sign * 5.0);
            let out = half_height(chord(0.0), chord(1.0), at);
            // The centre of a curve that turns to +y lies on the +y side.
            assert!(out.dot(at).abs() < 1e-12 && out.y * sign < 0.0, "{out:?}");
            assert!(
                (out.hypot() - height / 2.0).abs() < 1e-5,
                "{out:?} {height}"
            );
        }
        let level = heading(0.0);
        assert_eq!(half_height(level, level, level).hypot(), 0.0);
    }

    /// A curve that ends at a corner arrives there with its own heading:
    /// the chord's, and half of its turn more.
    #[test]
    fn a_curve_keeps_its_heading_up_to_a_corner() {
        let chords = [
            5.0 * heading(0.0),
            0.3 * heading(80.0),
            0.3 * heading(94.0),
            5.0 * heading(190.0),
        ];
        let deg = |h: Vec2| h.y.atan2(h.x).to_degrees();
        let got = headings(&chords, None, 0.01);
        for ((a, b), (from, to)) in
            got.iter()
                .zip([(0.0, 0.0), (73.0, 87.0), (87.0, 101.0), (-170.0, -170.0)])
        {
            assert!(
                (deg(*a) - from).abs() < 1e-6 && (deg(*b) - to).abs() < 1e-6,
                "{got:?}"
            );
        }
    }

    /// Structural: a turn at or below the pivot threshold gets no arc.
    #[test]
    fn pivot_threshold_skips_small_turns() {
        let a = 5f64.to_radians();
        let path = vec![
            p(10.0, 10.0),
            p(20.0, 10.0),
            p(20.0 + 10.0 * a.cos(), 10.0 + 10.0 * a.sin()),
        ];
        let line = Toolpath::new(path.clone(), false, source());
        let flat = applied(vec![line.clone()], &host(10.0), Vec2::new(1.0, 0.0));
        let arcs = applied(vec![line], &host(0.0), Vec2::new(1.0, 0.0));
        assert_eq!(flat[0].axis.as_ref().unwrap()[0].points.len(), 3);
        assert_eq!(arcs[0].axis.as_ref().unwrap()[0].points.len(), 4);
    }

    /// Structural: an exact hairpin turns the way of `RingDirection::Ccw`
    /// on the canvas (y down), that is towards -y from +x.
    #[test]
    fn hairpin_turns_counter_clockwise_on_the_canvas() {
        let line = Toolpath::new(
            vec![p(10.0, 10.0), p(20.0, 10.0), p(10.0, 10.0)],
            false,
            source(),
        );
        let out = applied(vec![line], &host(0.0), Vec2::new(1.0, 0.0));
        let run = &out[0].axis.as_ref().unwrap()[0];
        let v = p(20.0, 10.0);
        let arc: Vec<Point> = run
            .points
            .iter()
            .copied()
            .filter(|q| (q.distance(v) - D).abs() < 1e-9)
            .collect();
        assert!(arc.iter().all(|q| q.y <= 10.0 + 1e-9), "{arc:?}");
        assert!(arc.iter().any(|q| (*q - p(20.0, 10.0 - D)).hypot() < 1e-9));
    }

    #[test]
    fn tip_mode_leaves_axis_none() {
        let s = PipelineSettings {
            alignment_stroke: Some(AlignmentStroke {
                start: p(5.0, 5.0),
                direction: Vec2::new(0.0, 1.0),
                length_mm: 5.0,
            }),
            ..PipelineSettings::with_defaults(area(), Point::ZERO)
        };
        let out = plan(&[placed(rect_path(10.0, 10.0, 10.0, 10.0))], &s).unwrap();
        assert_eq!(out.compensation, AppliedCompensation::Tip);
        assert_eq!(out.toolpaths.len(), 2);
        assert_eq!(out.toolpaths[0].kind, ToolpathKind::Alignment);
        assert_eq!(out.toolpaths[0].points, vec![p(5.0, 5.0), p(5.0, 10.0)]);
        assert_eq!(out.toolpaths[1].kind, ToolpathKind::Cut);
        assert!(out.toolpaths.iter().all(|t| t.axis.is_none()));
    }

    #[test]
    fn host_mode_sets_axis_on_every_toolpath() {
        let mut line = BezPath::new();
        line.move_to((50.0, 50.0));
        line.line_to((60.0, 55.0));
        let s = PipelineSettings {
            alignment_stroke: Some(AlignmentStroke {
                start: p(5.0, 5.0),
                direction: Vec2::new(0.0, 2.0),
                length_mm: 5.0,
            }),
            ..host(0.0)
        };
        let out = plan(
            &[placed(rect_path(10.0, 10.0, 10.0, 10.0)), placed(line)],
            &s,
        )
        .unwrap();
        assert_eq!(out.compensation, AppliedCompensation::Host { offset_mm: D });
        assert_eq!(out.toolpaths.len(), 3);
        assert!(out.toolpaths.iter().all(|t| t.axis.is_some()));
        let stroke = &out.toolpaths[0].axis.as_ref().unwrap()[0];
        assert_eq!(stroke.points, vec![p(5.0, 5.0), p(5.0, 10.0)]);
        assert_eq!(stroke.seg, vec![WASTE_SEG, WASTE_SEG]);
        // Every run starts with a drop point that executes no segment.
        for t in &out.toolpaths {
            for r in t.axis.as_ref().unwrap() {
                assert_eq!(r.seg.len(), r.points.len());
                assert_eq!(r.seg[0], WASTE_SEG);
                assert!(r.points.windows(2).all(|w| w[0].distance(w[1]) >= 1e-9));
            }
        }
        // Blade-down length is the axis length.
        let axis: f64 = out
            .toolpaths
            .iter()
            .flat_map(Toolpath::runs)
            .map(|r| crate::clean::length(&r.points))
            .sum();
        assert!((out.cut_mm - axis).abs() < 1e-9);
    }

    /// Ruling F9: the head and the blade heading after the last toolpath.
    #[test]
    fn plan_reports_the_end_and_its_heading() {
        let mut line = BezPath::new();
        line.move_to((50.0, 50.0));
        line.line_to((50.0, 60.0));
        let tip = PipelineSettings::with_defaults(area(), Point::ZERO);
        let out = plan(&[placed(line.clone())], &tip).unwrap();
        assert_eq!(
            (out.end, out.end_heading),
            (p(50.0, 60.0), Vec2::new(0.0, 1.0))
        );
        let out = plan(&[placed(line)], &host(0.0)).unwrap();
        assert_eq!(out.end, p(50.0, 60.0 + D));
        assert_eq!(out.end_heading, Vec2::new(0.0, 1.0));
        // A reversed even pass of a ring ends at the ring start, coming
        // back along the overcut.
        let s = PipelineSettings {
            passes: 2,
            reverse_alternate_passes: true,
            ..PipelineSettings::with_defaults(area(), Point::ZERO)
        };
        let out = plan(&[placed(rect_path(10.0, 10.0, 10.0, 10.0))], &s).unwrap();
        let last = out.toolpaths.last().unwrap();
        assert_eq!(out.end, *last.points.last().unwrap());
        assert_eq!(out.end, last.lap()[0]);
        let n = last.points.len();
        let dir = (last.points[n - 1] - last.points[n - 2]).normalize();
        assert!((out.end_heading - dir).hypot() < 1e-12);
    }

    #[test]
    fn bad_knife_settings_are_refused() {
        let bad_host = |f: fn(&mut HostSettings)| {
            let mut h = HostSettings::new(D, 0.0);
            f(&mut h);
            PipelineSettings {
                compensation: Compensation::Host(h),
                ..host(0.0)
            }
        };
        let cases = [
            bad_host(|h| h.offset_mm = -0.1),
            bad_host(|h| h.offset_mm = f64::NAN),
            bad_host(|h| h.pivot_threshold_deg = -1.0),
            bad_host(|h| h.swivel_max_deg = 200.0),
            bad_host(|h| h.hole_lead_in_radius_mm = f64::INFINITY),
            bad_host(|h| h.arc_step_deg = 0.0),
            bad_host(|h| h.arc_step_deg = 1e-300),
            bad_host(|h| h.offset_mm = 1e300),
            bad_host(|h| h.offset_mm = flatcraft_core::limits::MAX_HOST_OFFSET_MM + 0.1),
            bad_host(|h| h.hole_lead_in_radius_mm = 1e300),
            bad_host(|h| h.device_grid = Some(DeviceGrid::new(0.0, Point::ZERO))),
            bad_host(|h| h.device_grid = Some(DeviceGrid::new(20.0, Point::new(f64::NAN, 0.0)))),
            PipelineSettings {
                corner_mode: CornerMode::LiftOvershoot { overshoot_mm: -1.0 },
                ..host(0.0)
            },
        ];
        for s in cases {
            let got = plan(&[placed(rect_path(10.0, 10.0, 10.0, 10.0))], &s);
            assert!(
                matches!(
                    got,
                    Err(PlanError::InvalidSettings {
                        field: SettingsField::Knife,
                        ..
                    })
                ),
                "{got:?}"
            );
        }
        let s = PipelineSettings {
            alignment_stroke: Some(AlignmentStroke {
                start: p(5.0, 5.0),
                direction: Vec2::ZERO,
                length_mm: 5.0,
            }),
            ..host(0.0)
        };
        let got = plan(&[placed(rect_path(10.0, 10.0, 10.0, 10.0))], &s);
        assert!(
            matches!(
                got,
                Err(PlanError::InvalidSettings {
                    field: SettingsField::AlignmentStroke,
                    ..
                })
            ),
            "{got:?}"
        );
        for field in [SettingsField::Knife, SettingsField::AlignmentStroke] {
            let msg = PlanError::InvalidSettings { field, value: -1.0 }.to_string();
            assert!(msg.starts_with("The "), "{msg}");
            assert!(!msg.contains('\u{2014}') && !msg.contains('_'), "{msg}");
        }
    }

    /// Structural: the arc lead-in keeps its sagitta at or below a quarter
    /// of `ALGORITHM_LIMIT_MM` for every radius (the chord error rule).
    #[test]
    fn hole_arc_sagitta_stays_below_a_quarter_of_the_limit() {
        let empty = kept_of(&[]);
        let (p0, t0, h) = (p(100.0, 100.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0));
        for rho in [0.5, 1.0, 2.0, 4.0] {
            let mut hs = HostSettings::new(D, 0.0);
            hs.hole_lead_in_radius_mm = rho;
            let knife = Knife {
                d: D,
                hs,
                corner: CornerMode::Arc,
                kept: &empty,
                area: area(),
                chord_mm: 0.0,
            };
            let mut run = Run::default();
            assert!(knife.hole_arc(&mut run, p0, h, t0));
            // The arc centre: P0 plus rho along the side the arc took.
            let target = p0 + D * t0;
            let end = run
                .points
                .iter()
                .position(|q| q.distance(target) < 1e-9)
                .unwrap();
            let c = [1.0, -1.0]
                .map(|side| p0 + side * rho * t0.turn_90())
                .into_iter()
                .find(|c| (run.points[end - 1].distance(*c) - rho.hypot(D)).abs() < 1e-9)
                .unwrap();
            // The axis arc points lie at rho.hypot(d) from the centre, at the
            // tip arc's angles. The drop point (before the swivel) also lies
            // on that circle, so it is left out.
            let arc: Vec<Vec2> = run.points[1..=end]
                .iter()
                .map(|q| *q - c)
                .filter(|v| (v.hypot() - rho.hypot(D)).abs() < 1e-9)
                .collect();
            assert!(arc.len() >= 7, "rho {rho}: {}", arc.len());
            let max_step = arc
                .windows(2)
                .map(|w| w[0].cross(w[1]).atan2(w[0].dot(w[1])).abs())
                .fold(0.0, f64::max);
            let sagitta = rho * (1.0 - (max_step / 2.0).cos());
            assert!(
                sagitta <= ALGORITHM_LIMIT_MM / 4.0 + 1e-12,
                "rho {rho}: {sagitta}"
            );
            assert!(max_step.to_degrees() <= ARC_STEP_DEG + 1e-9);
        }
    }

    /// The vertex index where run `r` lifts: the end of its last path move.
    fn lift_index(run: &AxisRun) -> usize {
        let last = run.seg.iter().rposition(|&s| s != WASTE_SEG).unwrap();
        run.seg[last] as usize + 1
    }

    /// Ruling F7: no lift inside the overcut, even where it runs past a
    /// first segment shorter than itself.
    #[test]
    fn no_lift_inside_the_overcut() {
        let mut ring = Toolpath::new(
            vec![
                p(10.0, 10.0),
                p(10.3, 10.0),
                p(10.3, 20.0),
                p(10.0, 20.0),
                p(10.0, 10.0),
            ],
            true,
            source(),
        );
        ring.keep = KeepSide::Inside;
        let ring = crate::passes::chain(vec![ring], 1, false, 0.5).remove(0);
        // The overcut runs over the 0.3 mm first segment and its corner.
        assert_eq!(ring.points.len(), 7);
        let s = PipelineSettings {
            corner_mode: CornerMode::LiftOvershoot { overshoot_mm: 0.1 },
            ..host(0.0)
        };
        let out = applied(vec![ring], &s, Vec2::new(0.0, -1.0));
        let runs = out[0].axis.as_ref().unwrap();
        let lifts: Vec<usize> = runs[..runs.len() - 1].iter().map(lift_index).collect();
        // The three lap corners after the start lift; the closing vertex
        // (4) and the corner inside the overcut (5) do not.
        assert_eq!(lifts, vec![1, 2, 3]);
    }

    /// The mirror of `no_lift_inside_the_overcut`: a reversed pass starts
    /// with its overcut stretch, and nothing up to and including the lap
    /// start lifts.
    #[test]
    fn no_lift_inside_the_leading_overcut_of_a_reversed_pass() {
        let mut ring = Toolpath::new(
            vec![
                p(10.0, 10.0),
                p(10.3, 10.0),
                p(10.3, 20.0),
                p(10.0, 20.0),
                p(10.0, 10.0),
            ],
            true,
            source(),
        );
        ring.keep = KeepSide::Inside;
        let ring = crate::passes::separate(vec![ring], 2, true, 0.5).remove(1);
        // Reversed: the overcut (back over the 0.3 mm segment and its
        // corner) comes first, then the lap from index 2.
        assert_eq!(ring.points.len(), 7);
        assert_eq!(ring.lap_range, 2..7);
        let s = PipelineSettings {
            corner_mode: CornerMode::LiftOvershoot { overshoot_mm: 0.1 },
            ..host(0.0)
        };
        let out = applied(vec![ring], &s, Vec2::new(0.0, 1.0));
        let runs = out[0].axis.as_ref().unwrap();
        let lifts: Vec<usize> = runs[..runs.len() - 1].iter().map(lift_index).collect();
        // The corner inside the overcut (1) and the lap start (2) do not
        // lift; the three lap corners after it do.
        assert_eq!(lifts, vec![3, 4, 5]);
    }
}
