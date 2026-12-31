//! Rounding host-compensated axis runs to the device units.
//!
//! The device takes whole units (20 per mm on the Cameo 2), so every axis
//! point moves by up to half a unit on each axis. A pivot arc of radius d
//! is only a few units across, and rounding its points can make a move
//! that runs back at the trailing tip: a pushed blade, which tears the
//! material. Where the knife stage knows the device units
//! ([`crate::HostSettings::device_grid`]) it rounds the runs itself and
//! drops each rounded point whose move would push the blade, using the
//! drag knife model ([`crate::model`]) to follow the tip.

use kurbo::{Point, Vec2};

use crate::containment::KeptMaterial;
use crate::model::{PUSHED_DEG, drag, push_angle_deg};
use crate::plan::{ASSUMED_START_HEADING, AxisRun, Toolpath, WASTE_SEG};

pub use flatcraft_core::device_grid::DeviceGrid;

/// The farthest a dropped axis point may lie from the rounded run that
/// replaces it, in millimetres (not in units): one device unit on the
/// Cameo 2, and within `flatcraft_sim::DEVICE_LIMIT_MM` (which this crate
/// cannot see) for any plotter. On a plotter with coarser units the bound
/// stays 0.05 mm, so fewer points can be dropped there.
pub const MAX_DROP_MM: f64 = 0.05;

/// How deep a rounded waste move's tip may go into kept material: inside
/// kept material and farther than this from every cut is a cut into it.
/// The simulator's device mode allows one device unit
/// (`flatcraft_sim::DEVICE_WASTE_TOLERANCE_MM`, 0.05 mm, which this crate
/// cannot see); the rounding keeps 0.01 mm inside that, so its own tip
/// samples and the simulator's need not fall on the same spots.
pub const KEPT_TOLERANCE_MM: f64 = 0.04;

/// How far a waste move's tip may leave the open line it starts, a dash of
/// a fold in the middle of a piece, before it counts as a cut into the
/// piece. The blade turns there with its tip on the line, and rounding
/// takes it a little off. The same as the simulator allows
/// (`flatcraft_sim::DEVICE_WASTE_TOLERANCE_MM`), so it finds what the count
/// names.
pub const OPEN_LINE_TOLERANCE_MM: f64 = 0.05;

/// The tip is followed in steps of at most `d` over this along a waste
/// move, as the simulator samples it (`flatcraft_sim::SAMPLE_STEP_FACTOR`).
const TIP_STEPS_PER_D: f64 = 20.0;

/// Rounding slack on [`MAX_DROP_MM`]: a point one unit off its chord lies
/// 0.05 mm away give or take the last bits.
const DROP_EPS: f64 = 1e-9;

/// What [`round_runs`] did.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct RoundReport {
    /// Points dropped because their move would push the blade.
    pub dropped: usize,
    /// The largest distance of a dropped (planned) point from the rounded
    /// run that replaces it; at most [`MAX_DROP_MM`].
    pub max_drop_mm: f64,
    /// Moves that still push the blade: dropping their point would have
    /// moved the cut more than [`MAX_DROP_MM`]. The simulator reports them
    /// as pushed.
    pub pushes_kept: usize,
    /// Waste points (drops, lead-ins, swivels, overshoots) whose nearest
    /// unit point would take the tip into kept material and that went to
    /// another unit point round them instead.
    pub kept_moved: usize,
    /// Waste moves of the rounded runs (the drop, lead-ins, swivels,
    /// overshoots) whose tip still goes deeper than [`KEPT_TOLERANCE_MM`]
    /// into kept material: no unit point round them kept it out. Counted
    /// on the points really kept, on the moves as they are sent. A turn on
    /// an open line (a dash of a fold in the middle of a piece) is not one
    /// while the tip stays within [`OPEN_LINE_TOLERANCE_MM`] of the line,
    /// which is cut anyway. The job warns about them
    /// (`flatcraft_engine::job`).
    pub kept_left: usize,
}

impl RoundReport {
    /// The reports of two plans of one job, as one.
    pub fn merge(self, other: Self) -> Self {
        Self {
            dropped: self.dropped + other.dropped,
            max_drop_mm: self.max_drop_mm.max(other.max_drop_mm),
            pushes_kept: self.pushes_kept + other.pushes_kept,
            kept_moved: self.kept_moved + other.kept_moved,
            kept_left: self.kept_left + other.kept_left,
        }
    }
}

/// One point of a rounded run: where it was planned and where it went.
#[derive(Clone)]
struct Kept {
    planned: Point,
    at: Point,
    seg: u32,
    /// The tip once the axis is here.
    tip: Point,
    /// The move here pushes the blade (counted in `pushes_kept`).
    pushed: bool,
    /// A waste move here takes the tip too deep into kept material
    /// (counted in `kept_left`).
    deep: bool,
    /// The planned points between the kept point before this one and this
    /// one. They are checked again when the end of the run takes this
    /// point back.
    before: Vec<Pending>,
}

/// A planned point after the last kept one that has no point of its own in
/// the rounded run so far.
#[derive(Clone, Copy)]
struct Pending {
    planned: Point,
    at: Point,
    seg: u32,
    /// Its move would push the blade (counted in `dropped`). Else it
    /// rounds onto the last kept point.
    dropped: bool,
}

/// A run being rounded.
struct Rounding<'a> {
    d: f64,
    kept: &'a KeptMaterial,
    /// The open line this run cuts, empty for a closed one: `kept` knows
    /// only the closed ones. Only the count reads it, the choice of the
    /// unit points does not.
    line: &'a [Point],
    out: Vec<Kept>,
    /// The planned points since the last kept one, oldest first: the
    /// dropped ones and those that round onto the last kept point. A way
    /// back to that point is one of them, so it is not lost.
    pending: Vec<Pending>,
    report: &'a mut RoundReport,
}

impl Rounding<'_> {
    fn last(&self) -> &Kept {
        &self.out[self.out.len() - 1]
    }

    fn pushes_to(&self, b: Point) -> bool {
        let a = self.last();
        push_angle_deg(a.at, b, a.tip) > PUSHED_DEG
    }

    /// Keep `b` after the last point, counting a push it cannot avoid and
    /// a waste move whose tip goes too deep into kept material
    /// ([`tip_depth`] above [`KEPT_TOLERANCE_MM`], and off the open line it
    /// starts). Only points really kept are counted, and a point dropped
    /// later takes its counts with it.
    fn keep(&mut self, planned: Point, b: Point, seg: u32) {
        let (from, tip) = (self.last().at, self.last().tip);
        let pushed = push_angle_deg(from, b, tip) > PUSHED_DEG;
        if pushed {
            self.report.pushes_kept += 1;
        }
        let deep = seg == WASTE_SEG
            && tip_depth(self.kept, self.line, from, b, tip, self.d) > KEPT_TOLERANCE_MM;
        if deep {
            self.report.kept_left += 1;
        }
        let end_tip = drag(from, b, tip, self.d);
        self.out.push(Kept {
            planned,
            at: b,
            seg,
            tip: end_tip,
            pushed,
            deep,
            before: Vec::new(),
        });
    }

    /// The device point for the planned point `p`: the nearest unit point,
    /// unless its move would push the blade. Then, of the other three unit
    /// points round `p`, the one that does not push and leaves the tip
    /// nearest to where the planned run puts it (`planned_tip`). When all
    /// four push, the nearest one (the caller drops or keeps it).
    ///
    /// A waste point (`waste`: a lead-in, a swivel, an overshoot) also
    /// keeps the tip out of kept material ([`tip_depth`] at most
    /// [`KEPT_TOLERANCE_MM`]): when the nearest unit point would take it
    /// in, only the unit points that do not push and keep it out are
    /// chosen from, the same way ([`RoundReport::kept_moved`]). When none
    /// keeps it out, the one that does not push and takes the tip least
    /// deep ([`RoundReport::kept_left`]).
    fn choose(&mut self, grid: &DeviceGrid, p: Point, planned_tip: Point, waste: bool) -> Point {
        let a = self.last();
        let nearest = grid.snap(p);
        if nearest == a.at {
            return nearest;
        }
        let depth = |r: &Self, c: Point| {
            if waste {
                tip_depth(r.kept, &[], a.at, c, a.tip, r.d)
            } else {
                0.0
            }
        };
        let nearest_depth = depth(self, nearest);
        if !self.pushes_to(nearest) && nearest_depth <= KEPT_TOLERANCE_MM {
            return nearest;
        }
        let u = grid.to_units(p);
        // (depth over the tolerance, tip error, distance to p, the point)
        let mut best: Option<(f64, f64, f64, Point)> = None;
        for ux in [u.x.floor(), u.x.ceil()] {
            for uy in [u.y.floor(), u.y.ceil()] {
                let c = grid.from_units(Point::new(ux, uy));
                if c == a.at || push_angle_deg(a.at, c, a.tip) > PUSHED_DEG {
                    continue;
                }
                let key = (
                    (depth(self, c) - KEPT_TOLERANCE_MM).max(0.0),
                    drag(a.at, c, a.tip, self.d).distance(planned_tip),
                    c.distance(p),
                );
                if best.is_none_or(|(x, e, n, _)| key < (x, e, n)) {
                    best = Some((key.0, key.1, key.2, c));
                }
            }
        }
        // All four push: the caller drops the point or keeps it as a
        // counted push. A deep tip of a point it keeps is counted there.
        let Some((over, _, _, c)) = best else {
            return nearest;
        };
        if nearest_depth > KEPT_TOLERANCE_MM && over == 0.0 {
            self.report.kept_moved += 1;
        }
        c
    }

    /// Whether the step from the last point to `b` can stand for the way
    /// through all pending points: walked in their order and never
    /// backwards, it comes within [`MAX_DROP_MM`] of each. A distance per
    /// point is not enough: a way out and back lies on the step, and is
    /// lost all the same.
    fn step_covers_pending(&self, b: Point) -> bool {
        let a = self.last().at;
        let mut walked = 0.0f64;
        self.pending.iter().all(|p| {
            #[cfg(test)]
            tests::POINTS_CHECKED.with(|n| n.set(n.get() + 1));
            let Some((from, to)) = near_on_segment(p.planned, a, b, MAX_DROP_MM + DROP_EPS) else {
                return false;
            };
            walked = walked.max(from);
            walked <= to + DROP_EPS
        })
    }

    /// Settle the pending points before the step to `b`: keep the oldest
    /// ones until the step covers the way through the others
    /// ([`Self::step_covers_pending`]), and drop those. `b` itself is not
    /// kept.
    fn settle(&mut self, b: Point) {
        // The points that are replaced by the step before the next kept one.
        let mut before = Vec::new();
        while !self.step_covers_pending(b) {
            let p = self.pending.remove(0);
            if p.dropped {
                self.report.dropped -= 1;
            } else if p.at == self.last().at {
                // The last kept point stands for it, and for all that rest
                // there with it: taken one by one, each would have the
                // whole list checked again.
                before.push(p);
                let last = self.last().at;
                let resting = |q: &&Pending| !q.dropped && q.at == last;
                let n = self.pending.iter().take_while(resting).count();
                before.extend(self.pending.drain(..n));
                continue;
            }
            self.keep(p.planned, p.at, p.seg);
            self.set_before(std::mem::take(&mut before));
        }
        let a = self.last().at;
        for p in self.pending.iter().filter(|p| p.dropped) {
            let err = distance_to_segment(p.planned, a, b);
            self.report.max_drop_mm = self.report.max_drop_mm.max(err);
        }
        before.append(&mut self.pending);
        self.pending = before;
    }

    /// Hand `before` to the last kept point ([`Kept::before`]).
    fn set_before(&mut self, before: Vec<Pending>) {
        let last = self.out.len() - 1;
        self.out[last].before = before;
    }

    /// Move on to `b`, once the pending points are settled
    /// ([`Self::settle`]).
    fn accept(&mut self, planned: Point, b: Point, seg: u32) {
        self.settle(b);
        self.keep(planned, b, seg);
        let before = std::mem::take(&mut self.pending);
        self.set_before(before);
    }

    /// Take the last kept point back, when the step from the one before it
    /// to `b` covers the way through it and through the points it replaced.
    /// Its counts go with it. False when it has to stay.
    fn take_back(&mut self, b: Point) -> bool {
        let Some(k) = self.out.pop() else {
            return false;
        };
        let since = std::mem::take(&mut self.pending);
        self.pending.extend_from_slice(&k.before);
        self.pending.push(Pending {
            planned: k.planned,
            at: k.at,
            seg: k.seg,
            dropped: true,
        });
        self.pending.extend_from_slice(&since);
        if !self.step_covers_pending(b) {
            self.out.push(k);
            self.pending = since;
            return false;
        }
        self.report.dropped += 1;
        if k.pushed {
            // That push is gone with its point.
            self.report.pushes_kept -= 1;
        }
        if k.deep {
            self.report.kept_left -= 1;
        }
        true
    }
}

/// The part of the segment `a`-`b` within `eps` of `p`, as distances from
/// `a`. `None` when all of it is farther away.
fn near_on_segment(p: Point, a: Point, b: Point, eps: f64) -> Option<(f64, f64)> {
    if distance_to_segment(p, a, b) > eps {
        return None;
    }
    let len = a.distance(b);
    if len == 0.0 {
        return Some((0.0, 0.0));
    }
    let u = (b - a) / len;
    let (along, off) = ((p - a).dot(u), (p - a).cross(u));
    let half = (eps * eps - off * off).max(0.0).sqrt();
    Some(((along - half).max(0.0), (along + half).min(len)))
}

fn distance_to_segment(p: Point, a: Point, b: Point) -> f64 {
    let ab = b - a;
    let len2 = ab.hypot2();
    if len2 == 0.0 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    p.distance(a + t * ab)
}

/// How deep the tip, at `tip` with the axis at `from`, goes into kept
/// material while the axis moves straight to `to`: the largest
/// [`tip_in_kept`] depth of the tip on the way, followed with the drag
/// model in steps of at most `d / 20` (0 when it stays in waste).
fn tip_depth(
    kept: &KeptMaterial,
    line: &[Point],
    from: Point,
    to: Point,
    tip: Point,
    d: f64,
) -> f64 {
    let step = (d / TIP_STEPS_PER_D).max(1e-3);
    let n = (from.distance(to) / step).ceil().max(1.0) as usize;
    let (mut at, mut t, mut worst) = (from, tip, 0.0f64);
    for k in 1..=n {
        let next = from.lerp(to, k as f64 / n as f64);
        t = drag(at, next, t, d);
        at = next;
        worst = worst.max(tip_in_kept(kept, line, t));
    }
    worst
}

/// How deep `tip` lies in kept material: its distance from the nearest
/// cut when it is kept, else 0. On the open line `line` (empty for none)
/// it is not in the piece ([`OPEN_LINE_TOLERANCE_MM`]).
fn tip_in_kept(kept: &KeptMaterial, line: &[Point], tip: Point) -> f64 {
    let on_line = |w: &[Point]| distance_to_segment(tip, w[0], w[1]) <= OPEN_LINE_TOLERANCE_MM;
    if !kept.is_kept(tip) || line.windows(2).any(on_line) {
        return 0.0;
    }
    kept.distance_to_cut(tip)
}

/// The drop point for the planned drop `p` with the tip `offset` behind
/// the axis: the nearest unit point, unless its tip lies deeper than
/// [`KEPT_TOLERANCE_MM`] in kept material ([`tip_in_kept`]); then the
/// nearest of the four unit points round `p` whose tip does not
/// ([`RoundReport::kept_moved`]), or the least deep one
/// ([`RoundReport::kept_left`], where the tip is off the open `line` too).
fn drop_point(
    grid: &DeviceGrid,
    p: Point,
    offset: Vec2,
    kept: &KeptMaterial,
    line: &[Point],
    report: &mut RoundReport,
) -> Point {
    let nearest = grid.snap(p);
    let nearest_depth = tip_in_kept(kept, &[], nearest - offset);
    if nearest_depth <= KEPT_TOLERANCE_MM {
        return nearest;
    }
    let u = grid.to_units(p);
    // (depth over the tolerance, distance to p, the point)
    let mut best = (f64::INFINITY, f64::INFINITY, nearest);
    for ux in [u.x.floor(), u.x.ceil()] {
        for uy in [u.y.floor(), u.y.ceil()] {
            let c = grid.from_units(Point::new(ux, uy));
            let key = (
                (tip_in_kept(kept, &[], c - offset) - KEPT_TOLERANCE_MM).max(0.0),
                c.distance(p),
            );
            if key < (best.0, best.1) {
                best = (key.0, key.1, c);
            }
        }
    }
    if best.0 <= 0.0 {
        report.kept_moved += 1;
    } else if tip_in_kept(kept, line, best.2 - offset) > KEPT_TOLERANCE_MM {
        report.kept_left += 1;
    }
    best.2
}

/// Round every axis run of `paths` (in cut order, the blade starting at
/// `start_heading`) to `grid`, for a blade of offset `d`:
///
/// - Every point goes to its nearest device unit point. Where that move
///   would push the blade, it goes to the one of the other three unit
///   points round it that does not push and leaves the tip nearest to
///   where the exact run puts it (the model follows both). A point that
///   lands on the one before it is dropped, unless the way back to it has
///   to stay.
/// - A point whose rounded move would push the blade (push angle above
///   [`PUSHED_DEG`] against the tip the model predicts) is dropped, and the
///   next point is tried from the same place.
/// - The first point (the drop) and the last point (the end of the run)
///   always stay. When the step onto the last point would push, the points
///   before it are dropped, newest first, until it does not.
/// - A waste point (the drop, a lead-in, a swivel, an overshoot) keeps the
///   tip out of `kept` (the planner's own kept material): when its nearest
///   unit point would take the tip deeper than [`KEPT_TOLERANCE_MM`] into
///   it, another unit point round it that does not push and keeps the tip
///   out is taken, or the least deep one when none does
///   ([`RoundReport::kept_moved`], [`RoundReport::kept_left`]). Task 16's
///   property found a hole start rounded 0.057 mm into its piece.
/// - A dropped point never lies farther than [`MAX_DROP_MM`] from the
///   rounded run that replaces it, and the run goes the way of the planned
///   one in the same order: a way back longer than that bound allows is
///   never dropped, also when it leads to the last kept point. Where a
///   push cannot be avoided within that bound, the point stays and the
///   push is counted ([`RoundReport::pushes_kept`]); the simulator reports
///   it too.
///
/// The tip is followed across runs as the simulator does: blade-up travel
/// keeps the tip's offset from the axis. Toolpaths without axis runs are
/// left alone.
pub fn round_runs(
    paths: &mut [Toolpath],
    grid: &DeviceGrid,
    d: f64,
    start_heading: Vec2,
    kept: &KeptMaterial,
) -> RoundReport {
    let h = if start_heading.hypot() > 0.0 && start_heading.hypot().is_finite() {
        start_heading.normalize()
    } else {
        ASSUMED_START_HEADING
    };
    let mut report = RoundReport::default();
    // The axis minus the tip, as it is and as it was planned.
    let mut offset = d * h;
    let mut planned_offset = offset;
    for t in paths.iter_mut() {
        if crate::stop::asked() {
            return report;
        }
        let Some(runs) = t.axis.as_mut() else {
            continue;
        };
        let line: &[Point] = if t.closed { &[] } else { &t.points };
        for run in runs.iter_mut() {
            let Some(&first) = run.points.first() else {
                continue;
            };
            // The blade comes from the end of the run before, which was rounded
            // too, so it points a little off its plan. The axis makes up for
            // it: the tip drops where it was planned.
            let tip = first - planned_offset;
            let at = drop_point(grid, tip + offset, offset, kept, line, &mut report);
            let mut r = Rounding {
                d,
                kept,
                line,
                out: vec![Kept {
                    planned: first,
                    at,
                    seg: run.seg[0],
                    tip: at - offset,
                    pushed: false,
                    deep: false,
                    before: Vec::new(),
                }],
                pending: Vec::new(),
                report: &mut report,
            };
            let last = run.points.len() - 1;
            // The tip along the planned (exact) run.
            let (mut prev, mut planned_tip) = (first, tip);
            for (k, (&p, &seg)) in run.points.iter().zip(&run.seg).enumerate().skip(1) {
                planned_tip = drag(prev, p, planned_tip, d);
                prev = p;
                let b = r.choose(grid, p, planned_tip, seg == WASTE_SEG);
                if k < last {
                    let pushes = b != r.last().at && r.pushes_to(b);
                    if pushes || b == r.last().at {
                        r.pending.push(Pending {
                            planned: p,
                            at: b,
                            seg,
                            dropped: pushes,
                        });
                        if pushes {
                            r.report.dropped += 1;
                        }
                        continue;
                    }
                    r.accept(p, b, seg);
                    continue;
                }
                // The end of the run stays: drop the points before it,
                // newest first, while the step onto it pushes and covers
                // the way through every dropped point.
                while r.out.len() > 1 && r.pushes_to(b) && r.take_back(b) {}
                if b == r.last().at {
                    // The end rounds onto the point before it: that point
                    // is the end now, unless points dropped in between have
                    // to come back.
                    r.settle(b);
                    if b == r.last().at {
                        continue;
                    }
                }
                r.accept(p, b, seg);
            }
            let end = r.last();
            offset = end.at - end.tip;
            planned_offset = prev - planned_tip;
            *run = AxisRun {
                points: r.out.iter().map(|k| k.at).collect(),
                seg: r.out.iter().map(|k| k.seg).collect(),
                speed: Vec::new(),
            };
        }
    }
    debug_assert!(
        report.max_drop_mm <= MAX_DROP_MM + DROP_EPS,
        "a dropped point moved the cut {} mm",
        report.max_drop_mm
    );
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{PathRef, WASTE_SEG};
    use flatcraft_core::document::ObjectId;
    use std::cell::Cell;

    thread_local! {
        /// Pending points looked at by `step_covers_pending` on this thread.
        pub(super) static POINTS_CHECKED: Cell<usize> = const { Cell::new(0) };
    }

    fn grid() -> DeviceGrid {
        DeviceGrid::new(20.0, Point::new(0.3, 0.0))
    }

    /// No kept material at all.
    fn nothing_kept() -> KeptMaterial {
        KeptMaterial::from_toolpaths(
            &[],
            |_| crate::containment::KeepMode::Pieces,
            kurbo::Rect::new(0.0, 0.0, 300.0, 300.0),
        )
    }

    fn toolpath(points: Vec<Point>) -> Toolpath {
        let mut t = Toolpath::new(
            points.clone(),
            false,
            PathRef {
                object: ObjectId(1),
                path_index: 0,
            },
        );
        let mut seg = vec![WASTE_SEG];
        seg.extend(0..points.len() as u32 - 1);
        t.axis = Some(vec![AxisRun {
            points,
            seg,
            speed: Vec::new(),
        }]);
        t
    }

    /// The first run steps up a whole unit where its plan goes on level, so
    /// the blade leaves it pointing up. The second one drops a unit higher
    /// than its nearest point, and its tip lands where it was planned.
    #[test]
    fn a_drop_makes_up_for_a_blade_turned_by_rounding() {
        let (d, h) = (0.25, Vec2::new(1.0, 0.0));
        let one = vec![Point::new(10.0, 10.024), Point::new(10.2, 10.026)];
        let two = vec![Point::new(20.3, 15.01), Point::new(30.3, 15.01)];
        let mut paths = vec![toolpath(one), toolpath(two)];
        round_runs(&mut paths, &grid(), d, h, &nothing_kept());
        let run = |k: usize| paths[k].axis.as_ref().unwrap()[0].points.clone();
        let (one, two) = (run(0), run(1));
        assert!((one[1].y - one[0].y - 0.05).abs() < 1e-9, "{one:?}");
        let left = one[1] - drag(one[0], one[1], one[0] - d * h, d);
        assert!((two[0].y - 15.05).abs() < 1e-9, "{two:?}");
        let tip = two[0] - left;
        assert!((tip.y - 15.01).abs() < 0.025, "{tip:?}");
    }

    /// Structural: every point lands on the grid, repeats are dropped and
    /// the run keeps its first and last point.
    #[test]
    fn points_land_on_the_grid() {
        let pts = vec![
            Point::new(10.01, 10.0),
            Point::new(10.02, 10.0),
            Point::new(20.013, 10.004),
            Point::new(20.0, 20.0),
        ];
        let mut paths = vec![toolpath(pts)];
        round_runs(
            &mut paths,
            &grid(),
            0.25,
            Vec2::new(1.0, 0.0),
            &nothing_kept(),
        );
        let run = &paths[0].axis.as_ref().unwrap()[0];
        for q in &run.points {
            assert_eq!(grid().snap(*q), *q);
        }
        assert_eq!(run.points.len(), 3, "{:?}", run.points);
        assert_eq!(run.points[0], grid().snap(Point::new(10.01, 10.0)));
        assert_eq!(*run.points.last().unwrap(), Point::new(20.0, 20.0));
        assert_eq!(run.seg.len(), run.points.len());
    }

    /// A point that would move the axis straight back at the tip is dropped.
    #[test]
    fn a_move_back_at_the_tip_is_dropped() {
        // The blade trails along +x; the second point steps back by a unit.
        let pts = vec![
            Point::new(10.0, 10.0),
            Point::new(12.0, 10.0),
            Point::new(11.95, 10.0),
            Point::new(12.0, 12.0),
        ];
        let mut paths = vec![toolpath(pts)];
        round_runs(
            &mut paths,
            &grid(),
            0.25,
            Vec2::new(1.0, 0.0),
            &nothing_kept(),
        );
        let run = &paths[0].axis.as_ref().unwrap()[0];
        assert!(
            !run.points.contains(&Point::new(11.95, 10.0)),
            "{:?}",
            run.points
        );
        assert_eq!(run.points.len(), 3);
    }

    /// The end of a run that steps back at the tip stays, and the point
    /// before it goes, so the last step does not push.
    #[test]
    fn a_last_move_back_at_the_tip_drops_the_point_before() {
        let pts = vec![
            Point::new(10.0, 10.0),
            Point::new(12.0, 10.0),
            Point::new(11.95, 10.0),
        ];
        let mut paths = vec![toolpath(pts)];
        round_runs(
            &mut paths,
            &grid(),
            0.25,
            Vec2::new(1.0, 0.0),
            &nothing_kept(),
        );
        let run = &paths[0].axis.as_ref().unwrap()[0];
        assert_eq!(
            run.points,
            vec![Point::new(10.0, 10.0), Point::new(11.95, 10.0)]
        );
        assert_eq!(run.seg, vec![WASTE_SEG, 1]);
        // Every step trails the tip the model follows.
        let mut tip = run.points[0] - Vec2::new(0.25, 0.0);
        for w in run.points.windows(2) {
            assert!(push_angle_deg(w[0], w[1], tip) <= PUSHED_DEG);
            tip = drag(w[0], w[1], tip, 0.25);
        }
    }

    /// A point whose drop would move the cut more than `MAX_DROP_MM`
    /// stays, and its push is counted, never silent.
    #[test]
    fn a_push_that_cannot_be_dropped_is_kept_and_counted() {
        let pts = vec![
            Point::new(10.0, 10.0),
            Point::new(20.0, 10.0),
            Point::new(19.0, 10.0),
            Point::new(19.0, 20.0),
        ];
        let mut paths = vec![toolpath(pts.clone())];
        let report = round_runs(
            &mut paths,
            &grid(),
            0.25,
            Vec2::new(1.0, 0.0),
            &nothing_kept(),
        );
        let run = &paths[0].axis.as_ref().unwrap()[0];
        assert_eq!(run.points, pts);
        assert_eq!(report.pushes_kept, 1);
        assert_eq!(report.dropped, 0);
    }

    /// Dropped points stay within `MAX_DROP_MM` of the run, and the report
    /// says how far.
    #[test]
    fn dropped_points_stay_within_the_bound() {
        let pts = vec![
            Point::new(10.0, 10.0),
            Point::new(12.0, 10.0),
            Point::new(11.95, 10.0),
            Point::new(11.8, 12.0),
        ];
        let mut paths = vec![toolpath(pts)];
        let report = round_runs(
            &mut paths,
            &grid(),
            0.25,
            Vec2::new(1.0, 0.0),
            &nothing_kept(),
        );
        assert_eq!((report.dropped, report.pushes_kept), (1, 0));
        assert!(report.max_drop_mm > 0.04 && report.max_drop_mm <= MAX_DROP_MM);
    }

    /// A counted push whose point the end-of-run pop loop removes again is
    /// no longer counted.
    #[test]
    fn a_popped_push_is_no_longer_counted() {
        let pts = vec![
            Point::new(10.0, 10.0),
            Point::new(20.0, 10.0),
            Point::new(19.0, 10.0),
            Point::new(19.05, 12.0),
            Point::new(19.0, 12.0),
        ];
        let mut paths = vec![toolpath(pts)];
        let report = round_runs(
            &mut paths,
            &grid(),
            0.25,
            Vec2::new(1.0, 0.0),
            &nothing_kept(),
        );
        let run = &paths[0].axis.as_ref().unwrap()[0];
        // Replay the run with the model: the count matches the pushes left.
        let mut tip = run.points[0] - Vec2::new(0.25, 0.0);
        let mut pushes = 0;
        for w in run.points.windows(2) {
            if push_angle_deg(w[0], w[1], tip) > PUSHED_DEG {
                pushes += 1;
            }
            tip = drag(w[0], w[1], tip, 0.25);
        }
        assert_eq!(report.pushes_kept, pushes, "{:?}", run.points);
    }

    /// The blade points to +x, so the way out pushes it and waits in
    /// `pending`. The run ends on its own start: all of it was dropped.
    #[test]
    fn a_way_out_and_back_is_not_lost() {
        let mut t = vec![toolpath(vec![
            Point::new(10.0, 10.0),
            Point::new(5.0, 10.0),
            Point::new(10.0, 10.0),
        ])];
        let grid = DeviceGrid::new(20.0, Point::ZERO);
        let report = round_runs(&mut t, &grid, 0.01, Vec2::new(1.0, 0.0), &nothing_kept());
        assert!(report.max_drop_mm <= MAX_DROP_MM + DROP_EPS);
        let points = &t[0].axis.as_ref().unwrap()[0].points;
        assert!(points.contains(&Point::new(5.0, 10.0)), "{points:?}");
        assert_eq!(points.last(), Some(&Point::new(10.0, 10.0)));
        assert!(report.pushes_kept > 0);
    }

    /// A way out and back of one unit is within the bound: it is still
    /// dropped, and the run ends on the point it already has.
    #[test]
    fn a_way_out_and_back_within_the_bound_is_dropped() {
        let mut t = vec![toolpath(vec![
            Point::new(8.0, 10.0),
            Point::new(10.0, 10.0),
            Point::new(9.95, 10.0),
            Point::new(10.0, 10.0),
        ])];
        let grid = DeviceGrid::new(20.0, Point::ZERO);
        let report = round_runs(&mut t, &grid, 0.25, Vec2::new(1.0, 0.0), &nothing_kept());
        let run = &t[0].axis.as_ref().unwrap()[0];
        assert_eq!(
            run.points,
            vec![Point::new(8.0, 10.0), Point::new(10.0, 10.0)]
        );
        assert_eq!((report.dropped, report.pushes_kept), (1, 0));
        assert!(report.max_drop_mm > 0.04 && report.max_drop_mm <= MAX_DROP_MM + DROP_EPS);
    }

    /// Round one run of `points` on whole units of 0.05 mm, the blade
    /// pointing to +x.
    fn rounded(points: &[(f64, f64)], d: f64) -> (Vec<Point>, RoundReport) {
        let points = points.iter().map(|&(x, y)| Point::new(x, y)).collect();
        let mut t = vec![toolpath(points)];
        let grid = DeviceGrid::new(20.0, Point::ZERO);
        let report = round_runs(&mut t, &grid, d, Vec2::new(1.0, 0.0), &nothing_kept());
        (t[0].axis.as_ref().unwrap()[0].points.clone(), report)
    }

    /// Out against the blade, back to the last kept point and on to the
    /// side: the way back stays, the cut does not go straight from the far
    /// end to the side.
    #[test]
    fn a_way_back_in_the_middle_of_a_run_is_not_lost() {
        let way = [(10.0, 10.0), (5.0, 10.0), (10.0, 10.0), (10.0, 15.0)];
        let (points, report) = rounded(&way, 0.01);
        let want: Vec<Point> = way.iter().map(|&(x, y)| Point::new(x, y)).collect();
        assert_eq!(points, want);
        assert_eq!(report.dropped, 0);
        assert!(report.pushes_kept > 0);
    }

    /// Every point of a zigzag lies on the straight step to its end. The
    /// way back stays all the same.
    #[test]
    fn a_zigzag_on_one_line_is_not_lost() {
        let way = [(10.0, 10.0), (7.0, 10.0), (9.0, 10.0), (5.0, 10.0)];
        let (points, _) = rounded(&way, 0.01);
        let want: Vec<Point> = way.iter().map(|&(x, y)| Point::new(x, y)).collect();
        assert_eq!(points, want);
    }

    /// The end of the run takes back a kept point, and with it the step
    /// that stood for a dropped one: that one is checked against the new
    /// step as well.
    #[test]
    fn a_point_taken_back_does_not_forget_the_dropped_ones() {
        let points = vec![
            Point::new(10.0, 10.0),
            Point::new(10.045045516962402, 9.885410568930482),
            Point::new(10.045045516962402, 9.912630673425081),
            Point::new(9.964319260775618, 9.706530507923276),
            Point::new(9.964319260775618, 9.538266938641176),
        ];
        let mut t = vec![toolpath(points.clone())];
        let grid = DeviceGrid::new(40.0, Point::ZERO);
        let up = Vec2::new(0.0, 1.0);
        round_runs(&mut t, &grid, 0.17920046812350393, up, &nothing_kept());
        let run = &t[0].axis.as_ref().unwrap()[0].points;
        for p in points {
            let off = run
                .windows(2)
                .map(|w| distance_to_segment(p, w[0], w[1]))
                .fold(f64::INFINITY, f64::min);
            assert!(off <= MAX_DROP_MM, "{p:?} is {off} mm off {run:?}");
        }
    }

    /// Round a fold dash from 50,50 to 51,50 in the middle of a kept square of
    /// 100 mm. The blade comes in pointing down and turns by `way` (axis
    /// points) before the dash.
    fn dash_in_a_piece(way: &[Point]) -> RoundReport {
        let source = |id| PathRef {
            object: ObjectId(id),
            path_index: 0,
        };
        let square = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
        let mut ring: Vec<Point> = square.map(Point::from).to_vec();
        ring.push(ring[0]);
        let kept = KeptMaterial::from_toolpaths(
            &[Toolpath::new(ring, true, source(2))],
            |_| crate::containment::KeepMode::Pieces,
            kurbo::Rect::new(0.0, 0.0, 300.0, 300.0),
        );
        let (a, b) = (Point::new(50.01, 50.007), Point::new(51.01, 50.007));
        assert!(kept.is_kept(a) && kept.distance_to_cut(a) > 40.0);
        let mut dash = Toolpath::new(vec![a, b], false, source(1));
        let mut points = way.to_vec();
        points.push(b + Vec2::new(0.25, 0.0));
        let mut seg = vec![WASTE_SEG; way.len()];
        seg.push(0);
        dash.axis = Some(vec![AxisRun {
            points,
            seg,
            speed: Vec::new(),
        }]);
        let grid = DeviceGrid::new(40.0, Point::ZERO);
        round_runs(&mut [dash], &grid, 0.25, Vec2::new(0.0, 1.0), &kept)
    }

    /// The blade turns with its tip on the first point of the dash: that is
    /// the dash, which is cut anyway, and not the piece around it.
    #[test]
    fn a_turn_on_an_open_line_is_no_cut_into_its_piece() {
        let a = Point::new(50.01, 50.007);
        let turn = |k: u32| a + 0.25 * Vec2::from_angle(f64::from(90 - 10 * k).to_radians());
        let report = dash_in_a_piece(&(0..=9).map(turn).collect::<Vec<_>>());
        assert_eq!(report.kept_left, 0, "{report:?}");
    }

    /// A waste move that takes the tip off its open line is still counted.
    #[test]
    fn a_move_off_an_open_line_is_a_cut_into_its_piece() {
        let a = Point::new(50.01, 50.007);
        let down = |mm: f64| a + Vec2::new(0.0, 0.25 + mm);
        let aside = a + Vec2::new(0.25, 0.0);
        let report = dash_in_a_piece(&[down(0.0), down(1.0), aside]);
        assert!(report.kept_left >= 1, "{report:?}");
    }

    /// Many points that rest on the last kept one are settled together:
    /// the work grows with their number, not with its square.
    #[test]
    fn resting_points_are_settled_in_one_go() {
        let n = 1000;
        let mut way = vec![(10.0, 10.0); n];
        way.extend([(5.0, 10.0), (10.0, 10.0), (10.0, 15.0)]);
        POINTS_CHECKED.set(0);
        let (points, _) = rounded(&way, 0.01);
        let want = [(10.0, 10.0), (5.0, 10.0), (10.0, 10.0), (10.0, 15.0)];
        assert_eq!(points, want.map(|(x, y)| Point::new(x, y)));
        let checked = POINTS_CHECKED.get();
        assert!(checked >= n, "the resting points were checked: {checked}");
        assert!(checked <= 4 * n, "{checked} checks for {n} points");
    }
}
