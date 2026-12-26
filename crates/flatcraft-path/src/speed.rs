//! Corner speed: how fast the blade may go at each point of a run.
//!
//! Every change of speed makes the machine hesitate, so the speeds are not
//! simply the fastest each point allows. Per blade-down run:
//!
//! 1. The turn of the drawn path within the next [`WINDOW_MM`] gives each
//!    corner a limit ([`limit`]). The drawn path, not the axis run: the
//!    axis is rounded to the device units, and its 0.05 mm steps look like
//!    corners.
//! 2. The limit holds on the corner's pivot arc and a little before and
//!    after it ([`CornerFeel::ease_mm`]), see [`slow_stretches`].
//! 3. The ends of these stretches cut the run into pieces ([`pieces`]).
//! 4. The plan with the least time wins, when a change costs
//!    [`CornerFeel::change_s`] ([`cheapest`]).
//! 5. The speeds go into [`AxisRun::speed`], with a new point only where
//!    the speed changes in the middle of a line.
//!
//! The marks [M] measured, [R] read and [A] assumed say where a number
//! comes from.

use std::collections::VecDeque;
use std::f64::consts::{PI, SQRT_2};
use std::ops::Range;

use kurbo::{Point, Vec2};

use crate::knife::signed_turn;
use crate::plan::{AxisRun, Toolpath, WASTE_SEG};
use crate::quantize::DeviceGrid;

/// The look-ahead of a corner, mm of the drawn path. [A]
pub const WINDOW_MM: f64 = 1.0;
/// The speed at a corner of 90 degrees, mm/s. [A] (step 2, bench T9)
pub const V90_MM_S: f64 = 20.0;
/// A corner's limit holds this far before and after it, mm. [A]
/// Braking from 100 to 20 mm/s at 0.5 G takes 0.98 mm.
pub const EASE_MM: f64 = 1.0;
/// What one speed change costs, s. [A] Bench t4 heard it, nobody timed it.
pub const CHANGE_S: f64 = 0.1;

/// A smaller turn within [`WINDOW_MM`] sets no limit, degrees.
const NO_LIMIT_DEG: f64 = 10.0;

/// How far the end of a slow stretch may move away from its corner to
/// reach a point of the run or a whole device unit, mm.
const REACH_MM: f64 = 0.5;

/// The most speeds the plan weighs for each piece: every one a Silhouette
/// has (1 to 30). With fewer the speed of a square corner can be missing,
/// and then a faster setting makes the job slower.
const MAX_LEVELS: u16 = 30;

/// The most whole units looked at for one end of a slow stretch: more than
/// [`REACH_MM`] has at 100 units per mm.
const MAX_UNITS: usize = 64;

/// Slack on speeds, mm/s: a corner of 90 degrees allows exactly the step
/// of [`V90_MM_S`], whatever the last bit of its angle.
const SPEED_EPS: f64 = 1e-9;

/// Lengths up to this are no length, mm. A tip segment that short has no
/// direction, and an added point keeps farther than this from its
/// neighbours.
const NO_LEN_MM: f64 = 1e-9;

/// How a machine takes corners.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CornerFeel {
    /// The speed at a corner of 90 degrees, mm/s.
    pub v90_mm_s: f64,
    /// A corner's limit holds this far before and after it, mm.
    pub ease_mm: f64,
    /// What one speed change costs, s.
    pub change_s: f64,
}

impl Default for CornerFeel {
    fn default() -> Self {
        Self {
            v90_mm_s: V90_MM_S,
            ease_mm: EASE_MM,
            change_s: CHANGE_S,
        }
    }
}

/// The speeds a step may use round its corners.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CornerSpeed {
    /// The step's speed: the header's, and never exceeded.
    pub set: u16,
    /// The lowest speed to send.
    pub min: u16,
    /// What one unit of speed is, mm/s.
    pub mm_s: f64,
    /// How the machine takes corners.
    pub feel: CornerFeel,
}

impl CornerSpeed {
    /// Whether the numbers can be planned with.
    fn usable(&self) -> bool {
        let f = &self.feel;
        let ok = |v: f64| v.is_finite() && v >= 0.0;
        self.set > 0
            && self.mm_s.is_finite()
            && self.mm_s > 0.0
            && ok(f.v90_mm_s)
            && ok(f.ease_mm)
            && ok(f.change_s)
    }

    /// The speeds to choose from, fast to slow: every one from `set` to
    /// `min`, or [`MAX_LEVELS`] evenly spaced ones with both ends. Never 0
    /// and never above `set`.
    fn levels(&self) -> Vec<u16> {
        let span = self.set - self.min.clamp(1, self.set);
        if span < MAX_LEVELS {
            return (0..=span).map(|k| self.set - k).collect();
        }
        let step = f64::from(span) / f64::from(MAX_LEVELS - 1);
        (0..MAX_LEVELS)
            .map(|k| self.set - (step * f64::from(k)).round() as u16)
            .collect()
    }
}

/// Gives every axis run its speeds ([`AxisRun::speed`]) and adds the points
/// where a speed changes on a long line. Returns the pieces times speeds
/// looked at.
///
/// The first run starts from `s.set`, each later one from the speed the run
/// before ended with. An added point is a whole unit of `grid` at most half
/// a unit beside the line, or lies on the line without a grid; every other
/// point stays as it is. Toolpaths without axis runs are left alone, and so
/// is everything when `s` holds a number nobody can plan with (a speed of
/// 0, NaN, a negative length). Call it once per plan: it takes the points
/// of a run for those of the knife stage.
///
/// An added point beside the line turns the move by a hair, and that can
/// push the blade once more, by a tiny bit, mostly at blade offsets of
/// 0.25 mm and less. [`crate::quantize::RoundReport::pushes_kept`] was
/// counted before and does not have it.
pub fn apply(paths: &mut [Toolpath], s: &CornerSpeed, grid: Option<&DeviceGrid>) -> u64 {
    if !s.usable() {
        return 0;
    }
    let levels = s.levels();
    let mut from = s.set;
    let mut work = 0;
    for t in paths {
        let runs = t.axis.as_mut().map_or(&mut [][..], |r| &mut r[..]);
        let covered = covered(runs, t.points.len().saturating_sub(1));
        for (run, segs) in runs.iter_mut().zip(covered) {
            work += plan_run(run, &t.points, segs, s, &levels, from, grid);
            from = run.speed.last().copied().unwrap_or(from);
        }
    }
    work
}

/// The segments of the drawn path that `run` still has moves for, in order.
fn drawn(run: &AxisRun) -> impl DoubleEndedIterator<Item = usize> {
    let seg = run.seg.iter().filter(|&&i| i != WASTE_SEG);
    seg.map(|&i| i as usize)
}

/// The segments each of `runs` stands for, of a drawn path with `count` of
/// them: from after the last one the runs before have moves for to before
/// the first one of the runs after. So a segment that rounding dropped
/// beside a lift belongs to the runs on both sides, since nothing says
/// where the lift was: each then keeps the lower limit, and only there the
/// corner with the lift counts as well.
fn covered(runs: &[AxisRun], count: usize) -> Vec<Range<usize>> {
    let mut next = 0;
    let mut out: Vec<Range<usize>> = runs
        .iter()
        .map(|run| {
            let start = next;
            next = drawn(run).next_back().map_or(next, |last| last + 1);
            start..count
        })
        .collect();
    let mut end = count;
    for (segs, run) in out.iter_mut().zip(runs).rev() {
        segs.end = end;
        end = drawn(run).next().unwrap_or(end);
    }
    out
}

/// [`apply`] for one run that starts at the speed `from` and stands for the
/// segments `segs` of the drawn path `tip` ([`covered`]).
fn plan_run(
    run: &mut AxisRun,
    tip: &[Point],
    segs: Range<usize>,
    s: &CornerSpeed,
    levels: &[u16],
    from: u16,
    grid: Option<&DeviceGrid>,
) -> u64 {
    debug_assert_eq!(run.points.len(), run.seg.len(), "one seg per run point");
    let along = distances(&run.points);
    let total = along.last().copied().unwrap_or(0.0);
    if !(total.is_finite() && total > 0.0) {
        // Nothing moves (or nobody can tell how far): nothing to change.
        run.speed = vec![from; run.points.len()];
        return 0;
    }
    let slow = slow_stretches(run, tip, segs, &along, s);
    let (cuts, pieces) = pieces(run, &along, &slow, grid);
    let speeds = cheapest(&pieces, levels, from, s.mm_s, s.feel.change_s);
    write_back(run, &along, &cuts, &speeds);
    (pieces.len() * levels.len()) as u64
}

/// How far along `points` each of them lies.
fn distances(points: &[Point]) -> Vec<f64> {
    let mut at = 0.0;
    let mut prev = points.first();
    points
        .iter()
        .map(|p| {
            at += prev.map_or(0.0, |q| q.distance(*p));
            prev = Some(p);
            at
        })
        .collect()
}

/// The limit for a turn (radians) when a corner of 90 degrees allows `v90`,
/// mm/s.
fn limit(turn: f64, v90: f64) -> f64 {
    if turn < NO_LIMIT_DEG.to_radians() {
        return f64::INFINITY;
    }
    let c = (turn.min(PI) / 2.0).cos().max(0.0);
    v90 * ((SQRT_2 - 1.0) * c / (1.0 - c)).sqrt()
}

/// The highest value among the entries still in a window that only moves
/// on. Each entry carries the last place it counts for, and these never go
/// back. Every entry enters and leaves once, so a whole path takes linear
/// work.
#[derive(Default)]
struct Highest(VecDeque<(f64, f64)>);

impl Highest {
    fn push(&mut self, until: f64, value: f64) {
        while self.0.back().is_some_and(|&(_, v)| v <= value) {
            self.0.pop_back();
        }
        self.0.push_back((until, value));
        #[cfg(test)]
        tests::STEPS.with(|n| n.set(n.get() + 1));
    }

    /// The highest value that counts at `at` or later.
    fn at(&mut self, at: f64) -> Option<f64> {
        while self.0.front().is_some_and(|&(until, _)| until < at) {
            self.0.pop_front();
        }
        self.0.front().map(|&(_, v)| v)
    }
}

/// The turn that counts at each vertex `first + 1 ..= last` of the drawn
/// path `tip`, radians, for a run that cuts its segments `first..=last`.
///
/// A window starts at each vertex: the segment into it and every segment
/// that starts within [`WINDOW_MM`] after it. Its turn is the widest angle
/// between any two of their directions, followed round the path, so a turn
/// one way and back counts once and a full circle is more than a half one.
/// It counts at every vertex in the window, and the widest wins.
fn turns(tip: &[Point], first: usize, last: usize) -> Vec<f64> {
    let mut out = vec![0.0; last - first];
    // The segments with a length: index, start along the path, heading.
    let mut segs: Vec<(usize, f64, f64)> = Vec::new();
    let mut before: Option<Vec2> = None;
    let (mut at, mut heading) = (0.0, 0.0);
    for i in first..=last {
        let v = tip[i + 1] - tip[i];
        let len = v.hypot();
        if !(len.is_finite() && len > NO_LEN_MM) {
            continue;
        }
        heading += before.map_or(0.0, |b| signed_turn(b, v));
        segs.push((i, at, heading));
        before = Some(v);
        at += len;
    }
    let (mut left, mut right) = (Highest::default(), Highest::default());
    let mut widest = Highest::default();
    let mut end = 0;
    for k in 1..segs.len() {
        while end < segs.len() && (end <= k || segs[end].1 <= segs[k].1 + WINDOW_MM + NO_LEN_MM) {
            left.push(end as f64, segs[end].2);
            right.push(end as f64, -segs[end].2);
            end += 1;
        }
        // The window's segments are k - 1 to end - 1.
        let into = (k - 1) as f64;
        let turn = left.at(into).unwrap_or(0.0) + right.at(into).unwrap_or(0.0);
        widest.push((end - 1) as f64, turn);
        let turn = widest.at(k as f64).unwrap_or(turn);
        // Segments without a length lie on this corner too.
        for v in segs[k - 1].0 + 1..=segs[k].0 {
            out[v - first - 1] = turn;
        }
    }
    out
}

/// A part of a run, in mm along it, that must not go faster than `limit`
/// (mm/s).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Stretch {
    from: f64,
    to: f64,
    limit: f64,
}

/// The stretches of `run` that need less than the set speed, in order:
/// round each corner of the drawn path `tip` its pivot arc, widened by
/// [`CornerFeel::ease_mm`] on both sides. A corner lies where the run goes
/// on from one drawn segment to a later one; its arc are the moves of the
/// segment before it, from the point where the line itself ended.
///
/// `segs` are the segments the run stands for ([`covered`]). Rounding may
/// have dropped some of them with all their moves. Their corners lie where
/// the run passes them: between two moves, before the first drawn move, or
/// on the arc of the last one. A corner with a lift has no stretch, its two
/// segments lie in two runs, and the alignment stroke has none: it is waste.
fn slow_stretches(
    run: &AxisRun,
    tip: &[Point],
    segs: Range<usize>,
    along: &[f64],
    s: &CornerSpeed,
) -> Vec<Stretch> {
    if drawn(run).next().is_none() || segs.len() < 2 {
        return Vec::new();
    }
    let turns = turns(tip, segs.start, segs.end - 1);
    let set = f64::from(s.set) * s.mm_s;
    let mut out = Vec::new();
    // The corners from the segment `a` on to the segment `b`, which the run
    // passes between its points `begin` and `end`.
    let mut corners = |a: usize, b: usize, begin: usize, end: usize| {
        if a >= b || a < segs.start || b >= segs.end {
            return;
        }
        let turn = turns[a - segs.start..b - segs.start]
            .iter()
            .fold(0.0, |m: f64, t| m.max(*t));
        let limit = limit(turn, s.feel.v90_mm_s);
        if limit < set - SPEED_EPS {
            out.push(Stretch {
                from: along[begin] - s.feel.ease_mm,
                to: along[end] + s.feel.ease_mm,
                limit,
            });
        }
    };
    // The segment the run is on, with its first and last point.
    let mut on: Option<(usize, usize, usize)> = None;
    for (j, &seg) in run.seg.iter().enumerate() {
        if seg == WASTE_SEG {
            continue;
        }
        let b = seg as usize;
        match &mut on {
            Some((a, _, end)) if *a == b => *end = j,
            _ => {
                let before = j.saturating_sub(1);
                let (a, begin, end) = on.unwrap_or((segs.start, before, before));
                corners(a, b, begin, end);
                on = Some((b, j, j));
            }
        }
    }
    if let Some((a, begin, end)) = on {
        corners(a, segs.end - 1, begin, end);
    }
    out
}

/// A place where the speed may change: how far along the run, and the point
/// to add there (`None`: the run has one).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Cut {
    at: f64,
    add: Option<Point>,
}

/// Cuts `run` at the ends of the stretches `slow`. Returns the cuts and the
/// pieces between them as (length mm, limit mm/s), one more than cuts.
fn pieces(
    run: &AxisRun,
    along: &[f64],
    slow: &[Stretch],
    grid: Option<&DeviceGrid>,
) -> (Vec<Cut>, Vec<(f64, f64)>) {
    let total = along[along.len() - 1];
    let starts: Vec<Cut> = slow
        .iter()
        .map(|s| place(run, along, s.from, true, grid))
        .collect();
    let ends: Vec<Cut> = slow
        .iter()
        .map(|s| place(run, along, s.to, false, grid))
        .collect();
    let mut cuts: Vec<Cut> = starts
        .iter()
        .chain(&ends)
        .filter(|c| c.at > 0.0 && c.at < total)
        .copied()
        .collect();
    cuts.sort_by(|a, b| a.at.total_cmp(&b.at));
    cuts.dedup_by(|b, a| a.at == b.at);

    // The lowest limit is the highest negative one. The stretches are in
    // order before `place` moves their ends. On a grid too coarse for it a
    // moved end can pass the next one's; then only the part that `place`
    // added may get a higher limit, never the stretch itself.
    let mut lowest = Highest::default();
    let mut next = 0;
    let mut left = 0.0;
    let mut out = Vec::with_capacity(cuts.len() + 1);
    for right in cuts.iter().map(|c| c.at).chain([total]) {
        while next < slow.len() && starts[next].at <= left {
            lowest.push(ends[next].at, -slow[next].limit);
            next += 1;
        }
        out.push((right - left, -lowest.at(right).unwrap_or(f64::NEG_INFINITY)));
        left = right;
    }
    (cuts, out)
}

/// Where a slow stretch that should start (`start`) or end at `x` mm along
/// the run really does: never nearer to its corner. A point of the run less
/// than [`REACH_MM`] farther away is taken. Else the line gets a new point:
/// of the whole units of `grid` up to [`REACH_MM`] farther away the one
/// nearest to the line, and of equal ones the one nearest to the corner;
/// without a grid the exact point.
fn place(run: &AxisRun, along: &[f64], x: f64, start: bool, grid: Option<&DeviceGrid>) -> Cut {
    let last = along.len() - 1;
    // The next point of the run away from the corner, and the move `j`
    // (from point j - 1 to j) that `x` lies on.
    let (point, j) = if start {
        let j = along.partition_point(|&a| a <= x);
        (j.saturating_sub(1), j)
    } else {
        let j = along.partition_point(|&a| a < x).min(last);
        (j, j)
    };
    let at_point = Cut {
        at: along[point],
        add: None,
    };
    if (along[point] - x).abs() < REACH_MM || j == 0 || j > last || x < 0.0 || x > along[last] {
        return at_point;
    }
    let (a, b) = (run.points[j - 1], run.points[j]);
    let (begin, len) = (along[j - 1], along[j] - along[j - 1]);
    // From `x` away from the corner, as distances along the move.
    let near = x - begin;
    let far = if start {
        near - REACH_MM
    } else {
        near + REACH_MM
    };
    let new = match grid {
        None => Some((near, a.lerp(b, near / len))),
        Some(g) => unit_beside(g, a, b, near / len, far / len).map(|(t, p)| (t * len, p)),
    };
    new.map(|(d, p)| Cut {
        at: begin + d,
        add: Some(p),
    })
    .filter(|c| c.at > along[j - 1] + NO_LEN_MM && c.at < along[j] - NO_LEN_MM)
    .unwrap_or(at_point)
}

/// Of the whole units of `grid` beside the line `a`-`b`, from the fraction
/// `near` to the fraction `far` of it, the one nearest to the line; of equal
/// ones the first. One unit is looked at per step of the axis on which the
/// line is longer, so none lies more than half a unit beside the line.
fn unit_beside(grid: &DeviceGrid, a: Point, b: Point, near: f64, far: f64) -> Option<(f64, Point)> {
    let (ua, ub) = (grid.to_units(a), grid.to_units(b));
    let d = ub - ua;
    let flat = d.x.abs() >= d.y.abs();
    let (from, step, side, slope) = if flat {
        (ua.x, d.x, ua.y, d.y / d.x)
    } else {
        (ua.y, d.y, ua.x, d.x / d.y)
    };
    let (near, far) = (from + step * near, from + step * far);
    let (first, way) = if far >= near {
        (near.ceil(), 1.0)
    } else {
        (near.floor(), -1.0)
    };
    let mut best: Option<(f64, f64, f64)> = None;
    for k in 0..MAX_UNITS {
        let u = first + way * k as f64;
        if (far - u) * way < 0.0 {
            break;
        }
        #[cfg(test)]
        tests::STEPS.with(|n| n.set(n.get() + 1));
        let line = side + slope * (u - from);
        // In millionths of a unit, so float noise breaks no tie.
        let off = ((line - line.round()).abs() * 1e6).round();
        if best.is_none_or(|(o, ..)| off < o) {
            best = Some((off, u, line.round()));
        }
    }
    best.map(|(_, u, v)| {
        let unit = if flat {
            Point::new(u, v)
        } else {
            Point::new(v, u)
        };
        ((u - from) / step, grid.from_units(unit))
    })
}

/// The fastest speeds for `pieces` (length mm, limit mm/s) when a change
/// costs `change_s` and the machine comes in at `from`. `levels` go from
/// fast to slow, so a tie keeps the faster one; the last one is always
/// allowed.
fn cheapest(
    pieces: &[(f64, f64)],
    levels: &[u16],
    from: u16,
    mm_s: f64,
    change_s: f64,
) -> Vec<u16> {
    let last = levels.len() - 1;
    let mut cost: Vec<f64> = levels
        .iter()
        .map(|l| if *l == from { 0.0 } else { change_s })
        .collect();
    let mut back: Vec<Vec<usize>> = Vec::with_capacity(pieces.len());
    let fastest = |cost: &[f64]| {
        (0..=last)
            .min_by(|a, b| cost[*a].total_cmp(&cost[*b]))
            .unwrap_or(0)
    };
    for (i, (len, limit)) in pieces.iter().enumerate() {
        let best = fastest(&cost);
        let mut came: Vec<usize> = (0..=last).collect();
        let mut next = vec![f64::INFINITY; levels.len()];
        for k in 0..=last {
            let v = f64::from(levels[k]) * mm_s;
            if v > *limit + SPEED_EPS && k != last {
                continue;
            }
            let mut c = cost[k];
            if i > 0 && cost[best] + change_s < c {
                c = cost[best] + change_s;
                came[k] = best;
            }
            next[k] = c + len / v;
        }
        cost = next;
        back.push(came);
    }
    let mut k = fastest(&cost);
    let mut out = vec![0; pieces.len()];
    for i in (0..pieces.len()).rev() {
        out[i] = levels[k];
        k = back[i][k];
    }
    out
}

/// Gives each move of `run` the speed of its piece (`speeds`, between the
/// `cuts`), and adds the point of a cut where the speed changes. A move
/// without a length keeps the speed of the move before it.
fn write_back(run: &mut AxisRun, along: &[f64], cuts: &[Cut], speeds: &[u16]) {
    let changes = speeds.windows(2).filter(|w| w[0] != w[1]).count();
    let mut points = Vec::with_capacity(run.points.len() + changes);
    let mut seg = Vec::with_capacity(points.capacity());
    let mut speed: Vec<u16> = Vec::with_capacity(points.capacity());
    points.push(run.points[0]);
    seg.push(run.seg[0]);
    speed.push(speeds[0]);
    // The piece the run is on.
    let mut k = 0;
    for j in 1..run.points.len() {
        let mut now = speed[speed.len() - 1];
        if along[j] > along[j - 1] {
            while k < cuts.len() && cuts[k].at <= along[j - 1] {
                k += 1;
            }
            while k < cuts.len() && cuts[k].at < along[j] {
                if let Some(p) = cuts[k].add
                    && speeds[k] != speeds[k + 1]
                {
                    points.push(p);
                    seg.push(run.seg[j]);
                    speed.push(speeds[k]);
                }
                k += 1;
            }
            now = speeds[k];
        }
        points.push(run.points[j]);
        seg.push(run.seg[j]);
        speed.push(now);
    }
    *run = AxisRun { points, seg, speed };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knife::{Compensation, CornerMode, HostSettings};
    use crate::plan::{
        AlignmentStroke, CutPlan, PathRef, PipelineSettings, PlacedPath, ToolpathKind,
        plan as plan_paths,
    };
    use flatcraft_core::document::ObjectId;
    use kurbo::{BezPath, Circle, Rect, Shape};
    use std::cell::Cell;

    thread_local! {
        /// Window entries and device units looked at on this thread.
        pub(super) static STEPS: Cell<usize> = const { Cell::new(0) };
    }

    const D: f64 = 0.45;
    const S10: CornerSpeed = CornerSpeed {
        set: 10,
        min: 1,
        mm_s: 10.0,
        feel: CornerFeel {
            v90_mm_s: V90_MM_S,
            ease_mm: EASE_MM,
            change_s: CHANGE_S,
        },
    };

    fn p(x: f64, y: f64) -> Point {
        Point::new(x, y)
    }

    fn grid() -> DeviceGrid {
        DeviceGrid::new(20.0, Point::ZERO)
    }

    fn source(id: u64) -> PathRef {
        PathRef {
            object: ObjectId(id),
            path_index: 0,
        }
    }

    /// Host 0.45 mm on 20 units per mm.
    fn settings(corner_speed: Option<CornerSpeed>) -> PipelineSettings {
        let mut h = HostSettings::new(D, 0.0);
        h.device_grid = Some(grid());
        PipelineSettings {
            compensation: Compensation::Host(h),
            corner_speed,
            ..PipelineSettings::with_defaults(Rect::new(0.0, 0.0, 300.0, 300.0), Point::ZERO)
        }
    }

    fn planned(paths: &[BezPath], s: &PipelineSettings) -> CutPlan {
        let placed: Vec<PlacedPath> = paths
            .iter()
            .enumerate()
            .map(|(i, path)| PlacedPath {
                path: path.clone(),
                source: source(i as u64 + 1),
            })
            .collect();
        plan_paths(&placed, s).unwrap()
    }

    fn with_speed(paths: &[BezPath], c: CornerSpeed) -> CutPlan {
        planned(paths, &settings(Some(c)))
    }

    fn line(pts: &[Point]) -> BezPath {
        let mut b = BezPath::new();
        b.move_to(pts[0]);
        pts[1..].iter().for_each(|q| b.line_to(*q));
        b
    }

    fn square(x: f64, y: f64, a: f64) -> BezPath {
        Rect::new(x, y, x + a, y + a).to_path(0.01)
    }

    fn circle(r: f64) -> BezPath {
        Circle::new((100.0, 100.0), r).to_path(0.001)
    }

    fn runs(plan: &CutPlan) -> Vec<AxisRun> {
        plan.toolpaths.iter().flat_map(Toolpath::runs).collect()
    }

    /// The speeds of all moves in cut order.
    fn moves(runs: &[AxisRun]) -> Vec<u16> {
        runs.iter()
            .flat_map(|r| r.speed.iter().skip(1).copied())
            .collect()
    }

    /// The speed changes of a job that starts at `set`.
    fn changes(runs: &[AxisRun], set: u16) -> usize {
        let mut all = vec![set];
        all.extend(moves(runs));
        all.windows(2).filter(|w| w[0] != w[1]).count()
    }

    /// The points of `with` that `without` does not have, as (run, index).
    /// Everything else must be the same, in the same order.
    fn added(without: &[AxisRun], with: &[AxisRun]) -> Vec<(usize, usize)> {
        assert_eq!(without.len(), with.len());
        let mut out = Vec::new();
        for (r, (a, b)) in without.iter().zip(with).enumerate() {
            assert_eq!(b.points.len(), b.seg.len());
            assert_eq!(b.points.len(), b.speed.len());
            let mut i = 0;
            for k in 0..b.points.len() {
                if i < a.points.len() && a.points[i] == b.points[k] {
                    assert_eq!(a.seg[i], b.seg[k]);
                    i += 1;
                } else {
                    assert!(i < a.points.len(), "a point after the end");
                    assert_eq!(b.seg[k], a.seg[i], "the segment of its move");
                    assert_ne!(b.speed[k], b.speed[k + 1], "only where it changes");
                    out.push((r, k));
                }
            }
            assert_eq!(i, a.points.len(), "a point is missing");
        }
        out
    }

    /// How far `q` lies beside the line `a`-`b`, and how far along it.
    fn beside(q: Point, a: Point, b: Point) -> (f64, f64) {
        let u = (b - a).normalize();
        ((q - a).cross(u).abs(), (q - a).dot(u))
    }

    #[test]
    fn the_limit_follows_the_turn() {
        for (deg, want) in [(30.0, 68.0), (45.0, 45.0), (90.0, 20.0), (120.0, 13.0)] {
            let got = limit(f64::to_radians(deg), V90_MM_S);
            assert!((got - want).abs() <= 1.0, "{deg} deg: {got}");
        }
        assert_eq!(limit(9f64.to_radians(), V90_MM_S), f64::INFINITY);
        assert!(limit(PI, V90_MM_S) < 1e-6);
        assert!(limit(7.0, V90_MM_S) < 1e-6, "more than a half turn");
        // The machine's own value scales it.
        assert!((limit(PI / 2.0, 40.0) - 40.0).abs() < 1e-9);
    }

    #[test]
    fn the_cheapest_plan_weighs_changes() {
        let all: Vec<u16> = (1..=10).rev().collect();
        let free = f64::INFINITY;
        let run = |p: &[(f64, f64)], from| cheapest(p, &all, from, 10.0, CHANGE_S);
        let (long, slow, short) = ((48.0, free), (2.7, 20.0), (3.0, free));
        assert_eq!(run(&[long, slow, long, slow, long], 10), [10, 2, 10, 2, 10]);
        assert_eq!(
            run(&[long, slow, short, slow, short, slow], 10),
            [10, 2, 2, 2, 2, 2]
        );
        assert_eq!(run(&[(2.0, free), slow, (2.0, free)], 2), [2, 2, 2]);
        // Nothing is slow enough: the lowest speed it is.
        assert_eq!(run(&[(5.0, 0.0)], 10), [1]);
        assert!(run(&[], 10).is_empty());
    }

    /// The plan is the best of all plans, tried one by one.
    #[test]
    fn no_other_plan_is_faster() {
        let levels = [10u16, 6, 3, 1];
        let mut next = noise(7);
        for _ in 0..200 {
            let pieces: Vec<(f64, f64)> = (0..5)
                .map(|_| {
                    (
                        next() * 12.0,
                        [15.0, 35.0, 70.0, 1e9][(next() * 4.0) as usize],
                    )
                })
                .collect();
            let from = levels[(next() * 4.0) as usize];
            let cost = |plan: &[u16]| {
                let mut at = from;
                let mut sum = 0.0;
                for (v, (len, limit)) in plan.iter().zip(&pieces) {
                    if f64::from(*v) * 10.0 > *limit && *v != 1 {
                        return f64::INFINITY;
                    }
                    sum += len / (f64::from(*v) * 10.0) + if *v == at { 0.0 } else { CHANGE_S };
                    at = *v;
                }
                sum
            };
            let best = (0..4usize.pow(5))
                .map(|n| {
                    let plan: Vec<u16> = (0..5).map(|i| levels[n / 4usize.pow(i) % 4]).collect();
                    cost(&plan)
                })
                .fold(f64::INFINITY, f64::min);
            let got = cheapest(&pieces, &levels, from, 10.0, CHANGE_S);
            assert!((cost(&got) - best).abs() < 1e-9, "{pieces:?}: {got:?}");
        }
    }

    #[test]
    fn every_speed_of_a_silhouette_is_weighed() {
        let range = |set, min| CornerSpeed { set, min, ..S10 }.levels();
        // The newer Cameos go up to 30, one step at a time.
        for set in 1..=30u16 {
            let all: Vec<u16> = (1..=set).rev().collect();
            assert_eq!(range(set, 1), all);
        }
        assert_eq!(range(10, 1), [10, 9, 8, 7, 6, 5, 4, 3, 2, 1]);
        assert_eq!(range(3, 2), [3, 2]);
        // An HPGL speed goes up to 1000: evenly spaced, with both ends.
        let hpgl = range(400, 80);
        assert_eq!((hpgl.len(), hpgl[0], hpgl[29]), (30, 400, 80));
        assert!(hpgl.windows(2).all(|w| w[0] > w[1]), "{hpgl:?}");
        assert_eq!(range(u16::MAX, 0)[29], 1, "never 0");
        assert_eq!(range(2, 5), [2], "never above the set speed");
    }

    #[test]
    fn a_square_slows_only_round_its_corners() {
        let plan = with_speed(&[square(20.0, 20.0, 50.0)], S10);
        let runs = runs(&plan);
        assert_eq!(runs.len(), 1);
        let r = &runs[0];
        assert_eq!(changes(&runs, 10), 7, "{:?}", r.speed);
        assert!(r.speed.iter().all(|v| [2, 10].contains(v)), "{:?}", r.speed);
        assert_eq!(r.speed[0], r.speed[1]);
        let tip = &plan.toolpaths[0].points;
        let (mut arcs, mut middles) = (0, 0);
        for j in 1..r.points.len() {
            let (a, b) = (r.points[j - 1], r.points[j]);
            let on = |v: &Point| [a, b].iter().all(|q| (q.distance(*v) - D).abs() < 0.05);
            // The start corner has a swivel in the waste as well.
            if r.seg[j] != WASTE_SEG && tip[1..5].iter().any(on) {
                arcs += 1;
                assert_eq!(r.speed[j], 2, "arc move {j}");
            }
            if a.distance(b) > 20.0 {
                middles += 1;
                assert_eq!(r.speed[j], 10, "side move {j}");
                assert!(a.distance(b) > 46.0, "{}", a.distance(b));
            }
        }
        assert!(arcs >= 4 * 5, "{arcs}");
        assert_eq!(middles, 4);
    }

    #[test]
    fn a_wide_circle_keeps_its_speed_on_the_device_grid() {
        for r in [5.0, 25.0] {
            let without = runs(&planned(&[circle(r)], &settings(None)));
            let with = runs(&with_speed(&[circle(r)], S10));
            assert_eq!(changes(&with, 10), 0, "r {r}");
            assert_eq!(moves(&with).first(), Some(&10));
            assert!(added(&without, &with).is_empty(), "r {r}");
        }
    }

    /// The speeds of the moves that cut the drawn path.
    fn cutting_speeds(runs: &[AxisRun]) -> Vec<u16> {
        let mut out: Vec<u16> = runs
            .iter()
            .flat_map(|r| r.seg.iter().zip(&r.speed))
            .filter(|(s, _)| **s != WASTE_SEG)
            .map(|(_, v)| *v)
            .collect();
        out.dedup();
        out
    }

    #[test]
    fn a_tight_circle_has_one_speed() {
        let runs = runs(&with_speed(&[circle(1.0)], S10));
        let speeds = cutting_speeds(&runs);
        assert_eq!(speeds.len(), 1, "{speeds:?}");
        assert!(speeds[0] < 10, "{speeds:?}");
        assert_eq!(changes(&runs, 10), 1);
    }

    #[test]
    fn flattening_does_not_change_the_speed() {
        let speed = |tolerance: f64| {
            let mut s = settings(Some(S10));
            s.flatten_tolerance_mm = tolerance;
            cutting_speeds(&runs(&planned(&[circle(1.0)], &s)))
        };
        assert_eq!(speed(0.01), speed(0.002));
    }

    #[test]
    fn a_short_side_is_not_worth_two_changes() {
        let runs = runs(&with_speed(&[square(20.0, 20.0, 5.0)], S10));
        assert!(changes(&runs, 10) <= 1, "{:?}", moves(&runs));
        assert_eq!(moves(&runs).last(), Some(&2));
    }

    #[test]
    fn two_corners_close_together_count_as_one_turn() {
        let lowest = |pts: &[Point]| {
            *moves(&runs(&with_speed(&[line(pts)], S10)))
                .iter()
                .min()
                .unwrap()
        };
        let one = lowest(&[p(20.0, 20.0), p(50.0, 20.0), p(50.0, 50.0)]);
        let u = |w: f64| {
            lowest(&[
                p(20.0, 20.0),
                p(50.0, 20.0),
                p(50.0, 20.0 + w),
                p(20.0, 20.0 + w),
            ])
        };
        assert_eq!(one, 2);
        assert_eq!(u(0.4), 1);
        assert_eq!(u(3.0), 2, "two corners of their own");
        // One way and back again is no wider than one of them.
        let z = lowest(&[p(20.0, 20.0), p(50.0, 20.0), p(50.0, 20.4), p(80.0, 20.4)]);
        assert_eq!(z, 2);
    }

    #[test]
    fn an_added_point_is_a_whole_unit_beside_the_line() {
        for deg in [0.0, 3.0, 17.3, 45.0, 61.0, 90.0, 118.0, 200.0, 333.3] {
            let u = Vec2::from_angle(f64::to_radians(deg));
            let a = p(150.0, 150.0);
            let c = a + 80.0 * u;
            let path = line(&[a, c, c + 40.0 * u.turn_90()]);
            let without = runs(&planned(std::slice::from_ref(&path), &settings(None)));
            let with = runs(&with_speed(&[path], S10));
            let new = added(&without, &with);
            // Before and after the corner.
            assert_eq!(new.len(), 2, "{deg} deg");
            for (n, (r, k)) in new.into_iter().enumerate() {
                let run = &with[r];
                let q = run.points[k];
                let units = grid().to_units(q);
                assert!(
                    (units.x - units.x.round()).abs() < 1e-6
                        && (units.y - units.y.round()).abs() < 1e-6,
                    "{deg} deg: {units:?}"
                );
                let (off, along) = beside(q, run.points[k - 1], run.points[k + 1]);
                assert!(off <= 0.025 + 1e-9, "{deg} deg: {off}");
                let len = run.points[k - 1].distance(run.points[k + 1]);
                let from_corner = if n == 0 { len - along } else { along };
                assert!(
                    (1.0 - 1e-6..=1.5 + 1e-6).contains(&from_corner),
                    "{deg} deg: {from_corner}"
                );
            }
        }
    }

    #[test]
    fn without_device_units_the_added_point_is_exact() {
        let mut s = settings(Some(S10));
        s.compensation = Compensation::Host(HostSettings::new(D, 0.0));
        let path = line(&[p(20.0, 20.0), p(90.0, 47.0), p(60.0, 90.0)]);
        let with = runs(&planned(std::slice::from_ref(&path), &s));
        s.corner_speed = None;
        let new = added(&runs(&planned(&[path], &s)), &with);
        assert_eq!(new.len(), 2);
        let (r, k) = new[0];
        let (q, next) = (with[r].points[k], with[r].points[k + 1]);
        assert!((q.distance(next) - EASE_MM).abs() < 1e-9);
        assert!(beside(q, with[r].points[k - 1], next).0 < 1e-9);
    }

    /// Units farther apart than an end may move: the stretch grows to the
    /// next point of the run.
    #[test]
    fn a_grid_without_a_unit_near_makes_the_stretch_longer() {
        let points = vec![p(0.0, 0.0), p(40.0, 0.0), p(40.0, 40.0)];
        let mut t = Toolpath::new(points.clone(), false, source(1));
        t.axis = Some(vec![run_of(points.clone())]);
        let mut paths = [t];
        apply(&mut paths, &S10, Some(&DeviceGrid::new(0.05, Point::ZERO)));
        let r = &paths[0].runs()[0];
        assert_eq!(r.points, points);
        assert_eq!(r.speed, [2, 2, 2]);
    }

    #[test]
    fn a_run_starts_with_the_speed_the_last_one_ended_with() {
        let squares: Vec<BezPath> = (0..20)
            .map(|i| {
                square(
                    20.0 + 10.0 * f64::from(i % 5),
                    20.0 + 10.0 * f64::from(i / 5),
                    5.0,
                )
            })
            .collect();
        let runs = runs(&with_speed(&squares, S10));
        assert_eq!(runs.len(), 20);
        assert_eq!(changes(&runs, 10), 1);
    }

    #[test]
    fn a_low_set_speed_is_never_raised() {
        for set in [1, 2] {
            let c = CornerSpeed { set, ..S10 };
            let runs = runs(&with_speed(&[square(20.0, 20.0, 50.0), circle(5.0)], c));
            assert!(moves(&runs).iter().all(|v| *v == set), "{set}");
        }
        // A lowest speed above the set one does not raise it either.
        let c = CornerSpeed {
            set: 3,
            min: 8,
            ..S10
        };
        let runs = runs(&with_speed(&[square(20.0, 20.0, 50.0)], c));
        assert!(moves(&runs).iter().all(|v| *v == 3));
    }

    #[test]
    fn a_machine_that_changes_speed_for_free_uses_more_changes() {
        let with = |change_s| {
            let mut c = S10;
            c.feel.change_s = change_s;
            changes(&runs(&with_speed(&[square(20.0, 20.0, 5.0)], c)), 10)
        };
        assert_eq!(with(CHANGE_S), 1);
        assert_eq!(with(0.0), 7);
    }

    #[test]
    fn a_path_straight_back_goes_at_the_lowest_speed_at_its_turn() {
        let path = line(&[p(20.0, 20.0), p(80.0, 20.0), p(20.0, 20.0)]);
        let runs = runs(&with_speed(&[path], S10));
        let mut speeds = cutting_speeds(&runs);
        speeds.dedup();
        assert_eq!(speeds, [10, 1, 10]);
    }

    /// The overcut runs over the start corner again, so the ring ends slow,
    /// and every lap has the same slow corners.
    #[test]
    fn laps_and_the_overcut_have_their_corners() {
        let mut s = settings(Some(S10));
        s.passes = 3;
        let runs = runs(&planned(&[square(20.0, 20.0, 50.0)], &s));
        assert_eq!(runs.len(), 1);
        // Twelve sides at 10, each followed by a corner at 2.
        assert_eq!(changes(&runs, 10), 23);
        assert_eq!(moves(&runs).last(), Some(&2));
        s.overcut_mm = 0.0;
        s.passes = 1;
        let runs = self::runs(&planned(&[square(20.0, 20.0, 50.0)], &s));
        assert_eq!(moves(&runs).last(), Some(&10), "no corner at the end");
    }

    /// The blade is up at a corner with a lift: the path before and after
    /// it is planned on its own.
    #[test]
    fn a_lifted_corner_has_no_limit() {
        let mut s = settings(Some(S10));
        s.corner_mode = CornerMode::LiftOvershoot { overshoot_mm: 0.5 };
        s.overcut_mm = 0.0;
        let runs = runs(&planned(&[square(20.0, 20.0, 50.0)], &s));
        assert_eq!(runs.len(), 4);
        assert_eq!(changes(&runs, 10), 0);

        // An L: no lift at its inner corner, which is the only slow one.
        let l = [
            p(20.0, 20.0),
            p(120.0, 20.0),
            p(120.0, 70.0),
            p(70.0, 70.0),
            p(70.0, 120.0),
            p(20.0, 120.0),
            p(20.0, 20.0),
        ];
        let runs = self::runs(&planned(&[line(&l)], &s));
        assert_eq!(runs.len(), 5);
        assert_eq!(changes(&runs, 10), 2);
    }

    #[test]
    fn the_alignment_stroke_has_no_limit() {
        let mut s = settings(Some(S10));
        s.alignment_stroke = Some(AlignmentStroke {
            start: p(5.0, 5.0),
            direction: Vec2::new(1.0, 0.0),
            length_mm: 4.0,
            arc: None,
        });
        let plan = planned(&[square(20.0, 20.0, 5.0)], &s);
        assert_eq!(plan.toolpaths[0].kind, ToolpathKind::Alignment);
        assert_eq!(plan.toolpaths[0].runs()[0].speed, [10, 10]);
    }

    /// A run along `points` as they are, one segment per move.
    fn run_of(points: Vec<Point>) -> AxisRun {
        let seg = (0..points.len())
            .map(|j| if j == 0 { WASTE_SEG } else { j as u32 - 1 })
            .collect();
        AxisRun {
            points,
            seg,
            speed: Vec::new(),
        }
    }

    /// `points` as the drawn path and as its own axis run.
    fn bare(points: Vec<Point>, c: &CornerSpeed) -> (AxisRun, u64) {
        let mut t = Toolpath::new(points.clone(), false, source(1));
        t.axis = Some(vec![run_of(points)]);
        let mut paths = [t];
        let work = apply(&mut paths, c, Some(&grid()));
        (paths[0].runs().remove(0), work)
    }

    /// Rounding may write a point twice, and a drawn path may hold one
    /// twice: no turn, and the speed never changes on a move that goes
    /// nowhere.
    #[test]
    fn a_move_without_a_length_changes_nothing() {
        // In the middle of a line, and twice where the speed goes down.
        let straight = vec![p(0.0, 0.0), p(9.0, 0.0), p(9.0, 0.0), p(30.0, 0.0)];
        assert_eq!(bare(straight, &S10).0.speed, [10; 4]);

        // The ends of the slow stretch fall on `b` and `end`, which are
        // farther than one window from the corner `c`.
        let mut ease = S10;
        ease.feel.ease_mm = 1.5;
        let (a, b, c) = (p(0.0, 0.0), p(48.5, 0.0), p(50.0, 0.0));
        let end = p(50.0, 1.5);
        let (r, _) = bare(vec![a, b, b, b, c, c, end, end, p(50.0, 60.0)], &ease);
        assert_eq!(r.points.len(), 9, "the points were there");
        assert_eq!(r.speed, [10, 10, 10, 10, 2, 2, 2, 2, 10]);

        // At the start the speed of the first real move counts.
        let (r, _) = bare(vec![c, c, end, p(0.0, 1.0)], &S10);
        assert_eq!(r.speed[..3], [r.speed[2]; 3]);
        // Nothing but such moves.
        assert_eq!(bare(vec![a; 4], &S10).0.speed, [10; 4]);
    }

    #[test]
    fn runs_of_no_and_one_and_two_points() {
        assert!(bare(vec![], &S10).0.speed.is_empty());
        assert_eq!(bare(vec![p(1.0, 1.0)], &S10).0.speed, [10]);
        assert_eq!(bare(vec![p(1.0, 1.0), p(4.0, 1.0)], &S10).0.speed, [10, 10]);

        // They carry the speed on that the run before ended with.
        let corner = vec![p(0.0, 0.0), p(1.0, 0.0), p(1.0, 1.0)];
        let paths = [corner, vec![p(5.0, 5.0)], vec![p(6.0, 6.0), p(7.0, 6.0)]];
        let mut paths = paths.map(|points| {
            let mut t = Toolpath::new(points.clone(), false, source(1));
            t.axis = Some(vec![run_of(points)]);
            t
        });
        apply(&mut paths, &S10, Some(&grid()));
        assert_eq!(paths[1].runs()[0].speed, [2]);
        assert_eq!(paths[2].runs()[0].speed, [2, 2]);
    }

    #[test]
    fn numbers_nobody_can_plan_with_leave_the_plan_alone() {
        let points = vec![p(0.0, 0.0), p(50.0, 0.0), p(50.0, 50.0)];
        let feel = CornerFeel::default();
        let nan = f64::NAN;
        for bad in [
            CornerSpeed { set: 0, ..S10 },
            CornerSpeed { mm_s: 0.0, ..S10 },
            CornerSpeed { mm_s: nan, ..S10 },
            CornerSpeed {
                mm_s: f64::INFINITY,
                ..S10
            },
            CornerSpeed {
                feel: CornerFeel {
                    v90_mm_s: nan,
                    ..feel
                },
                ..S10
            },
            CornerSpeed {
                feel: CornerFeel {
                    ease_mm: -1.0,
                    ..feel
                },
                ..S10
            },
            CornerSpeed {
                feel: CornerFeel {
                    change_s: f64::INFINITY,
                    ..feel
                },
                ..S10
            },
        ] {
            let (r, work) = bare(points.clone(), &bad);
            assert!(r.speed.is_empty() && work == 0, "{bad:?}");
            assert_eq!(r.points, points);
        }
        // A point that is no point: the speed stays as it was.
        for v in [nan, f64::INFINITY] {
            let (r, _) = bare(vec![p(0.0, 0.0), p(v, 0.0), p(50.0, 50.0)], &S10);
            assert_eq!(r.speed, [10; 3]);
        }
    }

    /// Numbers from 0 to 1, the same ones for the same seed.
    fn noise(seed: u64) -> impl FnMut() -> f64 {
        let mut s = 0x2545_f491_4f6c_dd1du64 ^ (seed << 7);
        move || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// A path with long and tiny steps, soft and sharp turns and ways
    /// straight back.
    fn walk(next: &mut impl FnMut() -> f64) -> Vec<Point> {
        let mut at = p(150.0, 150.0);
        let mut heading = next() * 6.0;
        let mut out = vec![at];
        for _ in 0..2 + (next() * 25.0) as usize {
            heading += match (next() * 5.0) as u32 {
                0 => PI,
                1 => PI / 2.0,
                2 => (next() - 0.5) * 6.0,
                _ => (next() - 0.5) * 0.5,
            };
            let len = [0.03, 0.2, 0.7, 2.5, 20.0][(next() * 5.0) as usize] * (0.5 + next());
            let to = at + len * Vec2::from_angle(heading);
            at = p(to.x.clamp(10.0, 290.0), to.y.clamp(10.0, 290.0));
            out.push(at);
        }
        out
    }

    /// The turn at each vertex `1..n - 1` of `tip`, straight from the rule:
    /// every window, every pair of directions.
    fn slow_turns(tip: &[Point]) -> Vec<f64> {
        let segs = tip.len() - 1;
        let start = distances(tip);
        let mut heading = vec![0.0; segs];
        for i in 1..segs {
            let turn = signed_turn(tip[i] - tip[i - 1], tip[i + 1] - tip[i]);
            heading[i] = heading[i - 1] + turn;
        }
        let mut out = vec![0.0f64; tip.len()];
        for i in 1..segs {
            let window: Vec<usize> = (i..segs)
                .filter(|&j| start[j] <= start[i] + WINDOW_MM)
                .collect();
            let all = || window.iter().copied().chain([i - 1]);
            let mut turn = 0.0f64;
            for a in all() {
                for b in all() {
                    turn = turn.max(heading[a] - heading[b]);
                }
            }
            for v in window {
                out[v] = out[v].max(turn);
            }
        }
        out
    }

    /// The last segment is shorter than a device unit and gone after the
    /// rounding, but the blade still turns to it: slowly.
    #[test]
    fn a_corner_before_a_dropped_end_is_slow() {
        let path = line(&[p(20.0, 20.0), p(80.0, 20.0), p(80.0, 20.02)]);
        let s = settings(Some(S10));
        let plan = planned(&[path], &s);
        assert_eq!(plan.toolpaths[0].points.len(), 3);
        let runs = runs(&plan);
        assert!(!runs[0].seg.contains(&1), "{:?}", runs[0].seg);
        assert_eq!(moves(&runs).last(), Some(&2));
        assert_eq!(changes(&runs, 10), 1);
    }

    /// The segment between a corner and one with a lift is shorter than a
    /// device unit and gone after the rounding. The arc of the first corner
    /// is still there, before the lift or after it, and it is slow.
    #[test]
    fn a_corner_beside_a_lifted_one_is_slow() {
        let mut s = settings(Some(S10));
        s.corner_mode = CornerMode::LiftOvershoot { overshoot_mm: 0.1 };
        for step in [0.022, 0.03, 0.2] {
            // A step in the side of a square: an inner corner, then a lifted one.
            let y = 70.0 + step;
            let ring = [
                p(20.0, 20.0),
                p(120.0, 20.0),
                p(120.0, y),
                p(70.0, y),
                p(70.0, 70.0),
                p(20.0, 70.0),
                p(20.0, 20.0),
            ];
            let runs = runs(&planned(&[line(&ring)], &s));
            assert!(runs.len() > 3, "{}", runs.len());
            let mut arcs = 0;
            for r in &runs {
                let near = |q: &Point| q.distance(p(70.0, 70.0)) < 0.7;
                for j in 1..r.points.len() {
                    if r.seg[j] != WASTE_SEG && near(&r.points[j]) && near(&r.points[j - 1]) {
                        arcs += 1;
                        assert_eq!(r.speed[j], 2, "step {step}: {:?}", r.points[j]);
                    }
                }
            }
            assert!(arcs > 3, "step {step}: {arcs}");
        }
    }

    /// The same after a lift, with all moves of the first segment gone: the
    /// first drawn move begins at the corner.
    #[test]
    fn a_corner_before_the_first_move_left_is_slow() {
        let tip = vec![p(0.0, 0.0), p(40.0, 0.0), p(40.0, 0.02), p(80.0, 0.02)];
        let run = |points: Vec<Point>, seg: Vec<u32>| AxisRun {
            points,
            seg,
            speed: Vec::new(),
        };
        let mut t = Toolpath::new(tip, false, source(1));
        t.axis = Some(vec![
            run(vec![p(0.0, 0.0), p(40.0, 0.0)], vec![WASTE_SEG, 0]),
            run(vec![p(40.0, 0.0), p(80.0, 0.0)], vec![WASTE_SEG, 2]),
        ]);
        let mut paths = [t];
        apply(&mut paths, &S10, Some(&grid()));
        let runs = paths[0].runs();
        assert_eq!(runs[1].speed, [2, 2, 10]);
        // The lift is one of the two corners, nobody can tell which: the
        // end of the first run is slow as well.
        assert_eq!(runs[0].speed, [10, 10, 2]);
    }

    #[test]
    fn the_feel_of_the_machine_counts() {
        let path = [square(20.0, 20.0, 50.0)];
        let speeds = |feel| {
            let r = runs(&with_speed(&path, CornerSpeed { feel, ..S10 })).remove(0);
            let slow = r
                .points
                .windows(2)
                .zip(&r.speed[1..])
                .filter(|(_, v)| **v < 10)
                .map(|(w, _)| w[0].distance(w[1]))
                .sum::<f64>();
            let mut all = r.speed;
            all.sort_unstable();
            all.dedup();
            (all, slow)
        };
        let feel = CornerFeel::default();
        let (all, slow) = speeds(feel);
        assert_eq!(all, [2, 10]);
        let faster = CornerFeel {
            v90_mm_s: 40.0,
            ..feel
        };
        assert_eq!(speeds(faster).0, [4, 10]);
        // 2 mm more on both sides of three corners, and before the last one
        // (the overcut ends after 0.5 mm). A whole unit lies on every spot
        // of these lines, so the ends are exact.
        let longer = CornerFeel {
            ease_mm: 3.0,
            ..feel
        };
        let (all, wide) = speeds(longer);
        assert_eq!(all, [2, 10]);
        assert!((wide - slow - 7.0 * 2.0).abs() < 0.2, "{slow} and {wide}");
    }

    /// Every move near a corner keeps that corner's limit, no speed is out
    /// of range, and the cut stays where it was, on any path, open or
    /// closed, with lifts and without.
    #[test]
    fn no_move_near_a_corner_is_too_fast() {
        let mut next = noise(3);
        // An added point beside the line makes the run longer by about a
        // thousandth of a millimetre.
        const SLIVER: f64 = 0.005;
        let (mut slow_moves, mut lifts, mut other_lifts) = (0, 0, 0);
        for n in 0..1_600 {
            let mut path = line(&walk(&mut next));
            let mut s = settings(None);
            if n % 4 > 0 {
                path.close_path();
            }
            if n % 4 > 1 {
                s.corner_mode = CornerMode::LiftOvershoot { overshoot_mm: 0.1 };
            }
            let mut c = S10;
            if n % 3 == 0 {
                c.feel.change_s = 0.0;
            }
            let paths = [path];
            let a = runs(&planned(&paths, &s));
            s.corner_speed = Some(c);
            let with = planned(&paths, &s);
            let b = runs(&with);
            // The runs before the rounding hold every segment.
            s.compensation = Compensation::Host(HostSettings::new(D, 0.0));
            s.corner_speed = None;
            let exact = runs(&planned(&paths, &s));
            // On a tiny curve before a corner the knife runs past the corner
            // with the curve's heading, the exact run with the chord's. So
            // once in a while only one of them finds waste to lift in.
            if exact.len() != b.len() {
                other_lifts += 1;
                continue;
            }
            lifts += b.len() - with.toolpaths.len();
            for (r, k) in added(&a, &b) {
                // Between the points the run had on both sides of it.
                let old = |q: &Point| a[r].points.contains(q);
                let before = b[r].points[..k].iter().rev().find(|q| old(q)).unwrap();
                let after = b[r].points[k + 1..].iter().find(|q| old(q)).unwrap();
                let q = b[r].points[k];
                assert!(beside(q, *before, *after).0 <= 0.025 + 1e-9, "{n}: {q:?}");
                assert!(grid().snap(q).distance(q) < 1e-9, "{n}: {q:?}");
            }
            let of_run = with
                .toolpaths
                .iter()
                .flat_map(|t| std::iter::repeat_n(t, t.runs().len()));
            for ((t, r), e) in of_run.zip(&b).zip(&exact) {
                assert!(r.speed.iter().all(|v| (1..=10).contains(v)));
                assert_eq!(r.speed[0], r.speed[1]);
                let drawn = || e.seg.iter().filter(|i| **i != WASTE_SEG);
                let first_seg = *drawn().next().unwrap() as usize;
                let last_seg = *drawn().next_back().unwrap() as usize;
                let turns = slow_turns(&t.points[first_seg..=last_seg + 1]);
                let at = distances(&r.points);
                for (v, turn) in turns.iter().enumerate().skip(1) {
                    let v = v + first_seg;
                    let top = limit(*turn, V90_MM_S);
                    // The pivot arc of vertex v: the points round it.
                    let arc: Vec<usize> = (1..r.points.len())
                        .filter(|&j| r.seg[j] as usize == v - 1)
                        .filter(|&j| (r.points[j].distance(t.points[v]) - D).abs() < 0.04)
                        .collect();
                    let (Some(&first), Some(&last)) = (arc.first(), arc.last()) else {
                        continue;
                    };
                    let (from, to) = (at[first] - EASE_MM, at[last] + EASE_MM);
                    for j in 1..r.points.len() {
                        if at[j] <= from + SLIVER || at[j - 1] >= to - SLIVER || at[j] == at[j - 1]
                        {
                            continue;
                        }
                        let mm_s = f64::from(r.speed[j]) * 10.0;
                        assert!(
                            mm_s <= top + 1e-6 || r.speed[j] == 1,
                            "{n}: vertex {v} allows {top}, move {j} has {mm_s}"
                        );
                        slow_moves += usize::from(top < 100.0);
                    }
                }
            }
        }
        assert!(slow_moves > 5_000, "{slow_moves}");
        assert!(lifts > 500, "{lifts}");
        assert!(other_lifts <= 3, "{other_lifts}");
    }

    /// A path of tiny steps, so many of them lie in one window.
    #[test]
    fn work_grows_with_points_times_speeds() {
        let steps = |n: usize| {
            let mut next = noise(9);
            let mut at = p(0.0, 0.0);
            let mut heading = 0.0;
            let points: Vec<Point> = (0..n)
                .map(|k| {
                    heading += (next() - 0.5) * 0.3;
                    // Now and then a line long enough to be cut.
                    let len = if k % 50 == 0 { 5.0 } else { 0.002 };
                    at += len * Vec2::from_angle(heading);
                    at
                })
                .collect();
            let before = STEPS.with(Cell::get);
            let (r, work) = bare(points, &S10);
            assert!(r.points.len() >= n);
            assert!(work > 0 && work <= 4 * n as u64 * 10, "{work} for {n}");
            STEPS.with(Cell::get) - before
        };
        let (small, large) = (steps(10_000), steps(100_000));
        assert!(large <= 11 * small, "{small} and {large}");
        // Per corner: three window entries and the units within 0.5 mm of
        // both ends of its stretch.
        assert!(large <= (3 + 2 * 11) * 100_000, "{large}");
    }
}
