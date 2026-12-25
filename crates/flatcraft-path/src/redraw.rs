//! The centre line of a letter drawn again from its edges, for a pen.
//!
//! The skeleton ([`crate::skeleton`]) says which strokes a letter has and
//! how they hang together, but its line follows pixels, so a stem wobbles
//! by a fraction of one. This module keeps the strokes and draws them from
//! the letter's edges: where a stroke lies between two straight edges, its
//! line is exactly the middle of the two. A stem beside an arch is known
//! from its flat end (`redraw/stems.rs`). Where strokes meet, they meet in
//! one point (`redraw/joints.rs`), and an arch leaves its stem in a curve
//! (`redraw/joints/arches.rs` and `redraw/joints/bows.rs`). What lies
//! between the straight strokes is smoothed (`redraw/curves.rs`). A dot that
//! is longer than wide has a line of its own ([`dash()`]). In the end the
//! new line is compared with the old one (`redraw/check.rs`): where it is in
//! doubt, the arches go straight to their stems, and then the old one
//! is the better choice.
//!
//! All lengths are shares of `w`, the mean stroke width of the letter, so
//! a letter gives the same line at every size. The result depends only on
//! the input.

use kurbo::{Point, Vec2};

use crate::grid::{SegmentGrid, segment_distance};
use crate::skeleton::{Branch, End, Skeleton};

mod check;
mod curves;
mod dash;
mod joints;
mod stems;

pub use dash::dash;

use joints::Traced;

/// Neighbouring pieces of an edge that turn less than this are one edge,
/// degrees: flattening and uniting leave points on straight edges.
const ONE_EDGE_DEG: f64 = 0.5;

/// A branch is looked at every this many `w`.
const STEP: f64 = 0.125;

/// The most samples a branch is looked at. A letter has a few hundred;
/// more says that `w` does not belong to it.
const MAX_SAMPLES: f64 = 1e6;

/// The direction of a branch is read over this many `w` to each side: far
/// enough that the steps between pixels say nothing.
const HEADING: f64 = 0.25;

/// An edge shorter than this many `w` says nothing about a stroke: the
/// cap of a hairline, the small pieces of a tight curve.
const EDGE: f64 = 0.6;

/// An edge that goes on into the next one with a smaller turn than this may
/// be a piece of a curve, degrees. Text follows a curve to 0.0035 mm: a
/// piece that turns more is part of a tiny one, too short for [`EDGE`].
const BEND_DEG: f64 = 20.0;

/// A piece of a curve is less than this many times as long as the next one:
/// the pieces of a curve change their length slowly, and a stem is much
/// longer than the first piece of its arch.
const MUCH_LONGER: f64 = 3.0;

/// An edge longer than this many `w` can be a stem also before a long first
/// piece of a flat arch...
const LONG: f64 = 3.0;

/// ...so it is a piece of the curve only when it is less than this many
/// times as long as the next one.
const LONGER: f64 = 1.5;

/// The two edges of a straight stroke are at most this far from parallel,
/// degrees.
const TAPER_DEG: f64 = 15.0;

/// A stroke is at most this many `w` wide. Where it is wider, two strokes
/// meet and the edges belong to different ones.
const WIDE: f64 = 2.6;

/// Edges whose distances differ by less than this many `w` are as near as
/// each other: at an inner corner two edges share the nearest point.
const AS_NEAR: f64 = 0.02;

/// Samples whose lines turn less than this are on the same line, degrees...
const SAME_DEG: f64 = 1.0;

/// ...when the lines also lie at most this many `w` beside each other.
const SAME_OFF: f64 = 0.02;

/// A run no longer than this many `w` is no stroke.
const RUN: f64 = 0.3;

/// Points nearer than this many `w` are the same point.
const SAME_POINT: f64 = 1e-6;

/// The skeleton `s` of the letter `rings` (closed rings, even-odd rule)
/// drawn again from its edges. `w` is the letter's mean stroke width
/// (`2 x area / perimeter`). The branches and junctions come in the order
/// they had, with three changes. The short bridges in the middle of an "X" or
/// a "K" go, and their two junctions are one. A stem can get back an end
/// that its skeleton has lost, as in the "n": the new junction and the new
/// branches come after the old ones, and a loop becomes open branches then.
/// And a free end that would lie on another stroke goes, as in a narrow "N":
/// the two branches left at its junction are one then.
///
/// `None` when the old line is the better one: the new one leaves the
/// letter, misses a part of it, goes too far, has other loops or pieces, or
/// has doubled lines or hooks the old one has not. Or a straight leg of it
/// bends to reach a point beside the leg, as in a "W", or it has a corner
/// where the letter goes round, as in the foot of an "l". Also when there is
/// nothing to draw: no branch, a `w` that is not a positive number or does
/// not fit the letter, or a point that is not finite.
pub fn redraw<R: AsRef<[[f64; 2]]>>(s: &Skeleton, rings: &[R], w: f64) -> Option<Skeleton> {
    draw_again(s, rings, w, true)
}

/// [`redraw`] for a skeleton whose side branches a person trimmed by hand:
/// no stem gets an end back that the skeleton has lost, so nothing that was
/// trimmed away comes back.
pub fn redraw_trimmed<R: AsRef<[[f64; 2]]>>(s: &Skeleton, rings: &[R], w: f64) -> Option<Skeleton> {
    draw_again(s, rings, w, false)
}

fn draw_again<R: AsRef<[[f64; 2]]>>(
    s: &Skeleton,
    rings: &[R],
    w: f64,
    lost_ends: bool,
) -> Option<Skeleton> {
    if s.branches.is_empty() || !(w.is_finite() && w > 0.0) {
        return None;
    }
    let edges = Edges::of(rings, w);
    let traced = s
        .branches
        .iter()
        .map(|b| trace(b, &edges, w))
        .collect::<Option<Vec<_>>>()?;
    let draw = |bows| joints::draw(s, &traced, &edges, w, lost_ends, bows);
    let good = |(new, ends): &(Skeleton, Vec<[f64; 2]>)| {
        let finite = |p: &[f64; 2]| p[0].is_finite() && p[1].is_finite();
        new.junctions.iter().all(finite)
            && new.branches.iter().all(|b| b.points.iter().all(finite))
            && check::fault(s, new, &edges, w, ends).is_none()
    };
    curved_or_straight(draw, good).map(|(new, _)| new)
}

/// A letter whose arches leave their stems in a curve (`draw(true)`), or
/// go straight to them where that is not `good`.
fn curved_or_straight<T>(draw: impl Fn(bool) -> Option<T>, good: impl Fn(&T) -> bool) -> Option<T> {
    let drawn = |bows| draw(bows).filter(&good);
    drawn(true).or_else(|| drawn(false))
}

/// A straight line without ends.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Line {
    /// A point on it.
    p: Point,
    /// Its direction, a unit vector.
    u: Vec2,
}

impl Line {
    /// The point of the line nearest to `q`.
    fn foot(&self, q: Point) -> Point {
        self.p + self.u * (q - self.p).dot(self.u)
    }

    /// Whether `other`, near its point `p`, is the same line for a pen.
    fn is_same(&self, other: &Line, w: f64) -> bool {
        self.u.dot(other.u) >= SAME_DEG.to_radians().cos()
            && self.foot(other.p).distance(other.p) <= SAME_OFF * w
    }
}

/// A straight part of a branch.
#[derive(Debug, Clone, PartialEq)]
struct Run {
    /// Where it begins and ends, measured along the branch.
    from: f64,
    to: f64,
    /// The middle of the stroke, in the direction of the branch.
    line: Line,
    /// How wide the stroke is there: the middle one of its samples.
    width: f64,
    /// The edges to its left and right, by their index in [`Edges`].
    edges: [usize; 2],
    /// The same at its beginning and at its end: a slight kink in an edge
    /// makes two of it.
    end_edges: [[usize; 2]; 2],
}

/// What the edges say at one place of a branch.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sample {
    /// Where, measured along the branch.
    at: f64,
    /// The stroke there, when it lies between two straight edges.
    stroke: Option<Stroke>,
}

/// The straight stroke at a sample; the fields are those of [`Run`].
#[derive(Debug, Clone, Copy, PartialEq)]
struct Stroke {
    line: Line,
    width: f64,
    edges: [usize; 2],
}

/// The edges of a letter, pieces that run straight on joined into one.
struct Edges {
    /// Both ends of each.
    ends: Vec<(Point, Point)>,
    /// Whether each is a piece of a curve, not a straight edge.
    curved: Vec<bool>,
    /// The edges before and after each in its ring.
    beside: Vec<[usize; 2]>,
    /// For the long side of a stem with a flat end: how wide the stem is
    /// there. An arch can take its other side away.
    stem: Vec<Option<f64>>,
    /// The same edges, to find those near a point; the tag is the index.
    grid: SegmentGrid,
}

impl Edges {
    fn of<R: AsRef<[[f64; 2]]>>(rings: &[R], w: f64) -> Self {
        let mut edges = Self {
            ends: Vec::new(),
            curved: Vec::new(),
            beside: Vec::new(),
            stem: Vec::new(),
            grid: SegmentGrid::default(),
        };
        for ring in rings {
            edges.add_ring(ring.as_ref(), w);
        }
        for (k, &(a, b)) in edges.ends.iter().enumerate() {
            edges.grid.insert(a, b, k);
        }
        // This looks for the inside of the letter, so with all rings.
        edges.stem = vec![None; edges.ends.len()];
        for cap in 0..edges.ends.len() {
            edges.find_stem(cap, w);
        }
        edges
    }

    fn add_ring(&mut self, ring: &[[f64; 2]], w: f64) {
        let mut points: Vec<Point> = ring.iter().map(|p| Point::new(p[0], p[1])).collect();
        points.dedup();
        while points.len() > 1 && points.first() == points.last() {
            points.pop();
        }
        let n = points.len();
        if n < 3 {
            return;
        }
        let piece = |k: usize| points[(k + 1) % n] - points[k % n];
        // Begin at the sharpest corner (the first of them), so that no
        // edge is split where the ring happens to start.
        let mut first = (0.0, 0);
        for k in 0..n {
            let t = turn(piece(k + n - 1), piece(k));
            if t > first.0 {
                first = (t, k);
            }
        }
        let limit = ONE_EDGE_DEG.to_radians();
        let begin = self.ends.len();
        let mut from = points[first.1];
        for k in first.1..first.1 + n {
            let (a, b) = (points[k % n], points[(k + 1) % n]);
            // The next piece must run on from the last one and from the
            // edge so far: the many short pieces of a fine curve turn
            // little each, but they are no straight edge.
            let runs_on = k + 1 < first.1 + n
                && turn(b - a, piece(k + 1)) < limit
                && turn(b - from, piece(k + 1)) < limit;
            if !runs_on {
                self.ends.push((from, b));
                from = b;
            }
        }
        let curved = curved(&self.ends[begin..], w);
        self.curved.extend(curved);
        let m = self.ends.len() - begin;
        self.beside
            .extend((0..m).map(|k| [begin + (k + m - 1) % m, begin + (k + 1) % m]));
    }

    /// How far inside the letter `p` lies: its distance to the edge,
    /// negative outside.
    fn depth(&self, p: Point) -> f64 {
        let (mut near, mut inside) = (f64::INFINITY, false);
        for &(a, b) in &self.ends {
            near = near.min(segment_distance(p, a, b));
            // Even-odd: the edges a ray to the right crosses.
            if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (b.x - a.x) * ((p.y - a.y) / (b.y - a.y)) {
                inside = !inside;
            }
        }
        if inside { near } else { -near }
    }

    /// The straight stroke around `p`, a point near its middle, on a
    /// branch that runs in the direction `heading` there.
    fn stroke_at(&self, p: Point, heading: Vec2, w: f64) -> Option<Stroke> {
        // Per side (left and right of the heading): the edges near `p`
        // with their distance and how well they run along the branch.
        let mut sides: [Vec<(f64, f64, usize)>; 2] = [Vec::new(), Vec::new()];
        for e in self.grid.tags_within(p, WIDE * w) {
            let (a, b) = self.ends[e];
            let along = (b - a).normalize();
            let t = ((p - a).dot(along)).clamp(0.0, a.distance(b));
            let out = a + along * t - p;
            let (ahead, across) = (heading.dot(out), heading.cross(out));
            // An edge more ahead than beside is the end of the stroke, not
            // one of its sides.
            if across.abs() > ahead.abs() {
                let side = usize::from(across < 0.0);
                sides[side].push((segment_distance(p, a, b), heading.dot(along).abs(), e));
            }
        }
        let [left, right] = sides.map(|side| nearest(&side, w));
        let (left, right) = (left?, right?);
        // Both edges in the direction of the branch.
        let line = |e: usize| {
            let (a, b) = self.ends[e];
            let u = (b - a).normalize();
            let straight = !self.curved[e] && a.distance(b) > EDGE * w;
            straight.then_some(Line {
                p: a,
                u: if u.dot(heading) < 0.0 { -u } else { u },
            })
        };
        let (l, r) = match (line(left), line(right)) {
            (Some(l), Some(r)) => (l, r),
            (Some(l), None) => (l, self.other_side(left, &l, p, w)?),
            (None, Some(r)) => (self.other_side(right, &r, p, w)?, r),
            (None, None) => return None,
        };
        if l.u.dot(r.u) < TAPER_DEG.to_radians().cos() {
            return None;
        }
        let u = (l.u + r.u).normalize();
        // Across the stroke through `p`: the point as far from the one
        // edge as from the other. How far `p` lies left of each edge:
        let (from_l, from_r) = (l.u.cross(p - l.p), r.u.cross(p - r.p));
        let n = u.turn_90();
        let by = -(from_l + from_r) / (l.u.cross(n) + r.u.cross(n));
        let middle = Line { p: p + n * by, u };
        let width = l.foot(middle.p).distance(middle.p) + r.foot(middle.p).distance(middle.p);
        // Also false for a number that is none.
        (width <= WIDE * w && middle.p.is_finite() && u.is_finite()).then_some(Stroke {
            line: middle,
            width,
            edges: [left, right],
        })
    }
}

/// Which edges of a ring, in order, are pieces of a curve.
///
/// The length of a piece alone does not tell: it depends on the radius, so
/// in a thin letter it is longer than a stroke is wide. A curve is several
/// pieces in a row that turn the same way. One slight turn between two
/// edges with a corner at their other ends is a kink, and both are straight
/// (the diagonal of an "N").
fn curved(ring: &[(Point, Point)], w: f64) -> Vec<bool> {
    let m = ring.len();
    let long = |k: usize| ring[k % m].0.distance(ring[k % m].1);
    // The turn from edge `k` into the next one, signed, when it is slight.
    let bend = |k: usize| {
        let ((a, b), (c, d)) = (ring[k % m], ring[(k + 1) % m]);
        let (u, v) = (b - a, d - c);
        let t = u.cross(v).atan2(u.dot(v));
        (t.abs() < BEND_DEG.to_radians()).then_some(t)
    };
    // Whether two turns are slight and to the same side.
    let same_way =
        |s: Option<f64>, t: Option<f64>| matches!((s, t), (Some(s), Some(t)) if s * t > 0.0);
    (0..m)
        .map(|k| {
            // The two edges before it: `m` keeps the numbers positive.
            let (before, first) = (k + m - 1, k + 2 * m - 2);
            let (enters, leaves) = (bend(before), bend(k));
            let (len, ahead, behind) = (long(k), long(k + 1), long(before));
            // Whether a curve goes on from it on each side.
            let goes_on = same_way(leaves, bend(k + 1));
            let comes_in = same_way(bend(first), enters);
            let one_bend = same_way(enters, leaves);
            // The length of the next piece of the curve.
            let next = match (goes_on, comes_in) {
                (true, true) => ahead.max(behind),
                (true, false) => ahead,
                (false, true) => behind,
                // The middle one of three pieces with corners around them,
                // else no curve.
                (false, false) if one_bend => return len < MUCH_LONGER * ahead.min(behind),
                (false, false) => return false,
            };
            // The middle of an "S" is a long piece between two curves that
            // bend to opposite sides.
            let middle_of_s = goes_on && comes_in && !one_bend;
            let times = if len > LONG * w && !middle_of_s {
                LONGER
            } else {
                MUCH_LONGER
            };
            len < times * next
        })
        .collect()
}

/// The nearest edge of one side (distance, how well it runs along the
/// branch, index); of edges as near as each other the one that runs along
/// the branch best.
fn nearest(side: &[(f64, f64, usize)], w: f64) -> Option<usize> {
    let near = side.iter().map(|e| e.0).fold(f64::INFINITY, f64::min) + AS_NEAR * w;
    let mut best: Option<(f64, usize)> = None;
    for &(d, along, e) in side {
        if d <= near && best.is_none_or(|(b, _)| along > b) {
            best = Some((along, e));
        }
    }
    best.map(|(_, e)| e)
}

/// The angle between two directions, radians.
fn turn(a: Vec2, b: Vec2) -> f64 {
    a.cross(b).atan2(a.dot(b)).abs()
}

/// A branch as a path that can be asked by the distance along it.
struct Path {
    points: Vec<Point>,
    /// How far along each point lies.
    at: Vec<f64>,
}

impl Path {
    fn of(points: &[[f64; 2]]) -> Self {
        Self::through(points.iter().map(|p| Point::new(p[0], p[1])).collect())
    }

    fn through(points: Vec<Point>) -> Self {
        let mut run = 0.0;
        let mut at = Vec::with_capacity(points.len());
        for (k, p) in points.iter().enumerate() {
            if k > 0 {
                run += points[k - 1].distance(*p);
            }
            at.push(run);
        }
        Self { points, at }
    }

    fn length(&self) -> f64 {
        self.at.last().copied().unwrap_or(0.0)
    }

    /// The point `s` along the path, clamped to its ends. The path has
    /// points.
    fn point(&self, s: f64) -> Point {
        let k = self.at.partition_point(|a| *a <= s);
        if k == 0 {
            return self.points[0];
        }
        if k == self.points.len() {
            return self.points[k - 1];
        }
        // The point before lies at or before `s`, this one after it.
        let (a, b) = (self.at[k - 1], self.at[k]);
        self.points[k - 1].lerp(self.points[k], (s - a) / (b - a))
    }

    /// The direction `s` along the path, a unit vector, read over
    /// [`HEADING`]. `None` where it turns back on itself.
    fn heading(&self, s: f64, closed: bool, w: f64) -> Option<Vec2> {
        let total = self.length();
        let reach = (HEADING * w).min(total / 4.0);
        let point = |s: f64| {
            if closed {
                self.point(s.rem_euclid(total))
            } else {
                self.point(s)
            }
        };
        let d = point(s + reach) - point(s - reach);
        (d.hypot() > 0.0).then(|| d.normalize())
    }

    /// The closed path, begun `s` along it instead.
    fn begun_at(&self, s: f64) -> Self {
        let first = self.point(s);
        let after = self.at.partition_point(|a| *a <= s);
        let before = self.at.partition_point(|a| *a < s);
        let mut points = vec![first];
        points.extend(&self.points[after..]);
        // The old first point is there already, as the old last one.
        points.extend(self.points[..before].iter().skip(1));
        points.push(first);
        points.dedup();
        Self::through(points)
    }
}

/// What the edges say along `path`, at even steps with both ends. `None`
/// when that would take more than [`MAX_SAMPLES`].
fn samples(path: &Path, closed: bool, edges: &Edges, w: f64) -> Option<Vec<Sample>> {
    let total = path.length();
    let steps = (total / (STEP * w)).ceil().max(1.0);
    if !(total.is_finite() && steps <= MAX_SAMPLES) {
        return None;
    }
    Some(
        (0..=steps as usize)
            .map(|k| {
                let at = total * (k as f64 / steps);
                let stroke = path
                    .heading(at, closed, w)
                    .and_then(|heading| edges.stroke_at(path.point(at), heading, w));
                Sample { at, stroke }
            })
            .collect(),
    )
}

/// The straight parts among `samples`: neighbours on the same line, longer
/// than [`RUN`].
fn runs(samples: &[Sample], w: f64) -> Vec<Run> {
    let mut out = Vec::new();
    // The samples of the run so far, with their strokes.
    let mut open: Vec<(f64, Stroke)> = Vec::new();
    for s in samples {
        let runs_on = match (s.stroke, open.first()) {
            (Some(s), Some((_, first))) => first.line.is_same(&s.line, w),
            _ => false,
        };
        if !runs_on {
            out.extend(run_of(&open, w));
            open.clear();
        }
        open.extend(s.stroke.map(|stroke| (s.at, stroke)));
    }
    out.extend(run_of(&open, w));
    out
}

/// The run over samples on the same line, `None` when it is too short. Its
/// line is that of the pair of edges most samples lie between (the first
/// such pair): a stem goes on past a bar that splits one of its edges.
fn run_of(samples: &[(f64, Stroke)], w: f64) -> Option<Run> {
    let ((from, first), (to, last)) = (samples.first()?, samples.last()?);
    if to - from <= RUN * w {
        return None;
    }
    let mut pairs: Vec<(usize, &Stroke)> = Vec::new();
    for (_, s) in samples {
        match pairs.iter_mut().find(|(_, p)| p.edges == s.edges) {
            Some((n, _)) => *n += 1,
            None => pairs.push((1, s)),
        }
    }
    let most = pairs.iter().map(|(n, _)| *n).max()?;
    let (_, stroke) = pairs.into_iter().find(|(n, _)| *n == most)?;
    let mut widths: Vec<f64> = samples.iter().map(|(_, s)| s.width).collect();
    widths.sort_by(f64::total_cmp);
    Some(Run {
        from: *from,
        to: *to,
        line: stroke.line,
        width: widths[widths.len() / 2],
        edges: stroke.edges,
        end_edges: [first.edges, last.edges],
    })
}

/// The branch `b` with its straight parts. `None` when `w` does not fit it
/// (see [`samples`]).
fn trace(b: &Branch, edges: &Edges, w: f64) -> Option<Traced> {
    let mut path = Path::of(&b.points);
    if b.points.len() < 2 {
        return Some(Traced {
            path,
            runs: Vec::new(),
        });
    }
    let closed = b.start == End::Loop;
    let mut found = samples(&path, closed, edges, w)?;
    // A loop that starts in the middle of a straight part would split it:
    // begin where a straight part begins.
    if closed && let Some(at) = first_change(&found, w) {
        path = path.begun_at(at);
        found = samples(&path, closed, edges, w)?;
    }
    let mut found = runs(&found, w);
    // A loop with a straight part begins with it, so that every way from
    // one part to the next is in one piece but the last.
    if closed && let Some(at) = found.first().map(|r| r.from).filter(|at| *at > 0.0) {
        path = path.begun_at(at);
        found = runs(&samples(&path, closed, edges, w)?, w);
    }
    Some(Traced { path, runs: found })
}

/// Where a straight part of a loop first begins, when the loop starts in
/// the middle of one.
fn first_change(samples: &[Sample], w: f64) -> Option<f64> {
    let same = |a: &Sample, b: &Sample| match (a.stroke, b.stroke) {
        (Some(a), Some(b)) => a.line.is_same(&b.line, w),
        _ => false,
    };
    // The last sample is the first one again.
    let last = samples.len().checked_sub(2)?;
    if !same(&samples[last], &samples[0]) {
        return None;
    }
    samples
        .windows(2)
        .find(|s| s[1].stroke.is_some() && !same(&s[0], &s[1]))
        .map(|s| s[1].at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skeleton::{SkeletonOptions, skeleton};

    /// The skeleton of a letter for a pen, its rings and its mean stroke
    /// width: the options text uses (`centre_of` in the engine, trim Auto,
    /// a cap height of 10 mm). The rings are one united shape, holes the
    /// other way round.
    pub(super) fn letter(rings: Vec<Vec<[f64; 2]>>) -> (Skeleton, Vec<Vec<[f64; 2]>>, f64) {
        let (mut area, mut edge) = (0.0, 0.0);
        for r in &rings {
            for (k, a) in r.iter().enumerate() {
                let b = r[(k + 1) % r.len()];
                area += (a[0] * b[1] - b[0] * a[1]) / 2.0;
                edge += (b[0] - a[0]).hypot(b[1] - a[1]);
            }
        }
        let w = 2.0 * area.abs() / edge;
        let options = SkeletonOptions {
            prune_mm: SkeletonOptions::PRUNE_HALF_WIDTHS * w / 2.0 * (1.9 / w).powi(4).min(1.0),
            extend_ends: false,
            pen: true,
            pixels_per_width: 32.0,
            ..SkeletonOptions::new(1.5 * w)
        };
        (skeleton(&rings, &options).unwrap(), rings, w)
    }

    /// The skeleton `s` of a letter drawn again. It keeps what the docs of
    /// [`Skeleton`] promise.
    pub(super) fn again(s: &Skeleton, rings: &[Vec<[f64; 2]>], w: f64) -> Skeleton {
        let new = redraw(s, rings, w).unwrap();
        let mut arms = vec![0; new.junctions.len()];
        for b in &new.branches {
            let last = b.points.len() - 1;
            assert_eq!(b.start == End::Loop, b.end == End::Loop, "{new:?}");
            if b.start == End::Loop {
                assert_eq!(b.points[0], b.points[last], "{new:?}");
            }
            for (end, p) in [(b.start, b.points[0]), (b.end, b.points[last])] {
                if let End::Junction(j) = end {
                    assert_eq!(p, new.junctions[j], "{new:?}");
                    arms[j] += 1;
                }
            }
            for p in &b.points[1..last.max(1)] {
                assert!(!new.junctions.contains(p), "through {p:?}: {new:?}");
            }
        }
        assert!(arms.iter().all(|n| *n > 2), "{arms:?}: {new:?}");
        new
    }

    /// `points` (x along, y across) turned by `deg` about 0,0 and moved
    /// off it.
    pub(super) fn turned(points: &[[f64; 2]], deg: f64) -> Vec<[f64; 2]> {
        let (sin, cos) = deg.to_radians().sin_cos();
        points
            .iter()
            .map(|p| [3.0 + p[0] * cos - p[1] * sin, 2.0 + p[0] * sin + p[1] * cos])
            .collect()
    }

    /// The other way: how far along and across a point of the [`turned`]
    /// shape lies.
    pub(super) fn along_across(p: [f64; 2], deg: f64) -> [f64; 2] {
        let (sin, cos) = deg.to_radians().sin_cos();
        let (x, y) = (p[0] - 3.0, p[1] - 2.0);
        [x * cos + y * sin, y * cos - x * sin]
    }

    /// A circle of `n` corners, against the clock when `dir` is 1, with it when -1.
    pub(super) fn circle(r: f64, n: usize, dir: f64) -> Vec<[f64; 2]> {
        (0..n)
            .map(|k| {
                let a = dir * std::f64::consts::TAU * k as f64 / n as f64;
                [5.0 + r * a.cos(), 5.0 + r * a.sin()]
            })
            .collect()
    }

    /// The only line of `s`, by its distance along from left to right in
    /// the frame of [`along_across`].
    fn only_line(s: &Skeleton, deg: f64) -> Vec<[f64; 2]> {
        assert_eq!(s.branches.len(), 1, "{s:?}");
        let mut line: Vec<_> = s.branches[0]
            .points
            .iter()
            .map(|p| along_across(*p, deg))
            .collect();
        if line[0][0] > line[line.len() - 1][0] {
            line.reverse();
        }
        line
    }

    #[test]
    fn a_letter_refused_with_curves_keeps_its_straight_arches() {
        let draw = |bows: bool| Some(if bows { "curved" } else { "straight" });
        let but = |bad: &'static [&str]| curved_or_straight(draw, |s| !bad.contains(s));
        assert_eq!(but(&[]), Some("curved"));
        assert_eq!(but(&["curved"]), Some("straight"));
        assert_eq!(but(&["curved", "straight"]), None);
        // An arch without room for a curve.
        let no_room = |bows: bool| (!bows).then_some("straight");
        assert_eq!(curved_or_straight(no_room, |_| true), Some("straight"));
    }

    #[test]
    fn a_slanted_bar_is_exactly_its_middle() {
        // Every slant, not only the one that happens to suit the pixels.
        for deg in [20.0, 0.0, 7.0, 45.0, 71.0, 90.0, 133.0] {
            let ring = turned(&[[0.0, -0.5], [10.0, -0.5], [10.0, 0.5], [0.0, 0.5]], deg);
            let (s, rings, w) = letter(vec![ring]);
            let line = only_line(&again(&s, &rings, w), deg);
            assert_eq!(line.len(), 2, "{deg}: {line:?}");
            for p in &line {
                assert!(p[1].abs() < 1e-6, "{deg}: {line:?}");
            }
            // Within the pixels of the skeleton's own ends.
            assert!((line[0][0] - 0.5).abs() < 0.06, "{deg}: {line:?}");
            assert!((line[1][0] - 9.5).abs() < 0.06, "{deg}: {line:?}");
        }
    }

    #[test]
    fn a_tapered_bar_runs_between_its_edges() {
        // Both edges 2 degrees off the middle: 4 between them.
        let slope = 2.0_f64.to_radians().tan();
        let (a, b) = (0.4, 0.4 + 10.0 * slope);
        let ring = turned(&[[0.0, -a], [10.0, -b], [10.0, b], [0.0, a]], 20.0);
        let (s, rings, w) = letter(vec![ring]);
        let line = only_line(&again(&s, &rings, w), 20.0);
        assert_eq!(line.len(), 2, "{line:?}");
        for p in &line {
            assert!(p[1].abs() < 1e-6, "{line:?}");
        }
    }

    #[test]
    fn a_stem_with_edges_in_pieces_is_one_line() {
        // A point on each edge, a hair off it, as uniting and flattening
        // leave them.
        let ring = turned(
            &[
                [0.0, -0.5],
                [4.0, -0.5],
                [4.3, -0.5 + 1e-5],
                [10.0, -0.5],
                [10.0, 0.5],
                [7.0, 0.5 + 1e-5],
                [0.0, 0.5],
            ],
            20.0,
        );
        let (s, rings, w) = letter(vec![ring]);
        let line = only_line(&again(&s, &rings, w), 20.0);
        assert_eq!(line.len(), 2, "{line:?}");
        assert!(line.iter().all(|p| p[1].abs() < 1e-4), "{line:?}");
    }

    #[test]
    fn a_ring_stays_one_loop() {
        // Coarse and fine: the pieces of the fine one turn less than half
        // a degree each, but together they are no straight edge.
        for n in [60, 1000] {
            let (s, rings, w) = letter(vec![circle(4.0, n, 1.0), circle(3.0, n, -1.0)]);
            let r = again(&s, &rings, w);
            assert_eq!(r.branches.len(), 1, "{r:?}");
            assert!(r.junctions.is_empty());
            assert_eq!(runs_of(&s, &rings, w), 0, "{n}");
            let b = &r.branches[0];
            assert_eq!((b.start, b.end), (End::Loop, End::Loop));
            assert_eq!(b.points.first(), b.points.last());
            for p in &b.points {
                let d = (p[0] - 5.0).hypot(p[1] - 5.0);
                assert!((d - 3.5).abs() < 0.03, "{n}: {d}");
            }
        }
    }

    /// The straight parts of all branches of `s`.
    fn all_runs(s: &Skeleton, rings: &[Vec<[f64; 2]>], w: f64) -> Vec<Run> {
        let edges = Edges::of(rings, w);
        s.branches
            .iter()
            .flat_map(|b| {
                let closed = b.start == End::Loop;
                let samples = samples(&Path::of(&b.points), closed, &edges, w).unwrap();
                runs(&samples, w)
            })
            .collect()
    }

    /// How many there are.
    fn runs_of(s: &Skeleton, rings: &[Vec<[f64; 2]>], w: f64) -> usize {
        all_runs(s, rings, w).len()
    }

    /// How long the straight parts are together that run at `deg` (from
    /// the x axis, either way), to 3 degrees.
    fn straight_at(runs: &[Run], deg: f64) -> f64 {
        let (sin, cos) = deg.to_radians().sin_cos();
        let off = 3.0_f64.to_radians().sin();
        runs.iter()
            .filter(|r| (r.line.u.x * sin - r.line.u.y * cos).abs() < off)
            .map(|r| r.to - r.from)
            .sum()
    }

    /// A closed outline in SVG path notation as text gives it: its curves
    /// in pieces at most 0.0035 mm off (`FLATTEN_NOMINAL_MM` in the
    /// engine), however thin the letter is.
    pub(super) fn outline(svg: &str) -> Vec<[f64; 2]> {
        let mut ring = Vec::new();
        kurbo::flatten(kurbo::BezPath::from_svg(svg).unwrap(), 0.0035, |el| {
            if let kurbo::PathEl::MoveTo(p) | kurbo::PathEl::LineTo(p) = el {
                ring.push([p.x, p.y]);
            }
        });
        if ring.first() == ring.last() {
            ring.pop();
        }
        ring
    }

    /// An oval around 5,5 with the half axes `a` and `b`. `full` is how
    /// far its curves are drawn to their corners: 0.5523 is an ellipse,
    /// more a squarer "O".
    fn oval(a: f64, b: f64, full: f64) -> Vec<[f64; 2]> {
        let (l, r, t, d) = (5.0 - a, 5.0 + a, 5.0 + b, 5.0 - b);
        let (x0, x1) = (5.0 - a * full, 5.0 + a * full);
        let (y0, y1) = (5.0 - b * full, 5.0 + b * full);
        outline(&format!(
            "M{r},5 C{r},{y1} {x1},{t} 5,{t} C{x0},{t} {l},{y1} {l},5 \
             C{l},{y0} {x0},{d} 5,{d} C{x1},{d} {r},{y0} {r},5 Z"
        ))
    }

    /// Whether the only branch of `r` is a calm curve near that of `s`.
    pub(super) fn stays_a_curve(r: &Skeleton, s: &Skeleton, w: f64) {
        assert_eq!((r.branches.len(), s.branches.len()), (1, 1), "{r:?}");
        let (new, old) = (&r.branches[0], &s.branches[0]);
        assert_eq!((new.start, new.end), (old.start, old.end));
        let point = |p: &[f64; 2]| Point::new(p[0], p[1]);
        let old: Vec<Point> = old.points.iter().map(point).collect();
        let new: Vec<Point> = new.points.iter().map(point).collect();
        for p in &new {
            let off = old
                .windows(2)
                .map(|q| segment_distance(*p, q[0], q[1]))
                .fold(f64::INFINITY, f64::min);
            assert!(off < 0.12 * w, "{off}, {w}: {p:?}");
        }
        for p in new.windows(3) {
            let turn = turn(p[1] - p[0], p[2] - p[1]).to_degrees();
            assert!(turn < 10.0, "{turn}: {p:?}");
        }
    }

    #[test]
    fn a_thin_oval_has_no_straight_strokes() {
        // The pieces of its curves are longer than a thin stroke is wide.
        for (a, b, full) in [(3.8, 5.1, 0.5523), (4.0, 4.0, 0.5523), (3.0, 5.0, 0.7)] {
            for stroke in [0.6, 0.5, 0.4, 0.3, 0.2] {
                let mut hole = oval(a - stroke, b - stroke, full);
                hole.reverse();
                let (s, rings, w) = letter(vec![oval(a, b, full), hole]);
                assert_eq!(runs_of(&s, &rings, w), 0, "{a} {b} {full}: {stroke}");
                stays_a_curve(&again(&s, &rings, w), &s, w);
            }
        }
    }

    #[test]
    fn a_thin_s_has_no_straight_strokes() {
        // It bends one way, then the other: the long pieces in its middle
        // are a curve too.
        for t in [0.6, 0.4, 0.2] {
            let ring = outline(&format!(
                "M0,0 C4,0 2,8 6,8 L6,{} C{},{} {},{t} 0,{t} Z",
                8.0 + t,
                2.0 - t,
                8.0 + t,
                4.0 - t
            ));
            let (s, rings, w) = letter(vec![ring]);
            assert_eq!(runs_of(&s, &rings, w), 0, "{t}");
            stays_a_curve(&again(&s, &rings, w), &s, w);
        }
    }

    #[test]
    fn a_stem_with_a_slight_bow_is_a_curve() {
        // 0.3 mm off straight over its 10 mm.
        for t in [1.0, 0.5, 0.3] {
            let ring = outline(&format!("M0,0 Q0.6,5 0,10 L{t},10 Q{},5 {t},0 Z", t + 0.6));
            let (s, rings, w) = letter(vec![ring]);
            assert_eq!(runs_of(&s, &rings, w), 0, "{t}");
        }
    }

    #[test]
    fn a_curve_of_three_pieces_has_no_straight_middle() {
        // Corners at both ends, so no curve goes on beside its middle.
        for t in [1.0, 0.3] {
            let ring = outline(&format!(
                "M0,0 Q0.06,2.5 0,5 L{t},5 Q{},2.5 {t},0 Z",
                t + 0.06
            ));
            assert_eq!(ring.len(), 8, "{ring:?}");
            let (s, rings, w) = letter(vec![ring]);
            assert_eq!(runs_of(&s, &rings, w), 0, "{t}");
        }
    }

    /// Whether `s` has one straight piece longer than `length` along the
    /// upright line at `x`.
    fn has_stem(s: &Skeleton, x: f64, length: f64) -> bool {
        s.branches
            .iter()
            .flat_map(|b| b.points.windows(2))
            .any(|p| {
                p.iter().all(|p| (p[0] - x).abs() < 1e-6) && (p[1][1] - p[0][1]).abs() > length
            })
    }

    #[test]
    fn a_thin_stem_stays_straight() {
        for t in [0.6, 0.4, 0.2] {
            let ring = turned(&[[0.0, 0.0], [10.0, 0.0], [10.0, t], [0.0, t]], 20.0);
            let (s, rings, w) = letter(vec![ring]);
            let line = only_line(&again(&s, &rings, w), 20.0);
            assert_eq!(line.len(), 2, "{line:?}");
            assert!(line.iter().all(|p| (p[1] - t / 2.0).abs() < 1e-6));
        }
    }

    #[test]
    fn a_thin_stem_that_runs_into_an_arch_stays_straight() {
        for t in [1.0, 0.6, 0.4, 0.2] {
            // A "J": its stem goes over into a half circle.
            let (r, k) = (3.0 - t, 0.5523);
            let ring = outline(&format!(
                "M6,10 L6,3 C6,{} {},0 3,0 C{},0 0,{} 0,3 L{t},3 \
                 C{t},{} {},{t} 3,{t} C{},{t} {},{} {},3 L{},10 Z",
                3.0 - 3.0 * k,
                3.0 + 3.0 * k,
                3.0 - 3.0 * k,
                3.0 - 3.0 * k,
                3.0 - r * k,
                3.0 - r * k,
                3.0 + r * k,
                6.0 - t,
                3.0 - r * k,
                6.0 - t,
                6.0 - t,
            ));
            let (s, rings, w) = letter(vec![ring]);
            assert_eq!(runs_of(&s, &rings, w), 1, "J {t}");
            let j = again(&s, &rings, w);
            assert!(has_stem(&j, 6.0 - t / 2.0, 6.0), "J {t}: {j:?}");
            // An "n": the arch leaves the left stem and becomes the right.
            let ring = outline(&format!(
                "M0,0 L{t},0 L{t},5 C{t},6.7 1.7,{i} 3,{i} C4.5,{i} {x},6.7 {x},5 \
                 L{x},0 L6,0 L6,5 C6,7 5,8 3,8 C1.8,8 1,7.6 {t},7 L{t},8 L0,8 Z",
                i = 8.0 - t,
                x = 6.0 - t,
            ));
            let (s, rings, w) = letter(vec![ring]);
            let runs = all_runs(&s, &rings, w);
            assert!(straight_at(&runs, 90.0) > 9.0, "n {t}: {runs:?}");
            let n = again(&s, &rings, w);
            assert!(has_stem(&n, t / 2.0, 4.0), "n {t}: {n:?}");
            assert!(has_stem(&n, 6.0 - t / 2.0, 4.0), "n {t}: {n:?}");
        }
    }

    #[test]
    fn a_diagonal_with_a_slight_kink_is_straight() {
        // The "N" of IBM Plex Sans Regular: each edge of its diagonal is
        // two straight pieces, 7.1 and 2.5 long, that turn 2.4 degrees.
        let ring = outline(
            "M3.7536,6.1032 L2.5501,8.3238 L2.5072,8.3238 L2.5072,0 L1.3324,0 \
             L1.3324,10 L2.7221,10 L6.3754,3.8968 L7.5788,1.6762 L7.6218,1.6762 \
             L7.6218,10 L8.7966,10 L8.7966,0 L7.4069,0 Z",
        );
        let (s, rings, w) = letter(vec![ring]);
        let runs = all_runs(&s, &rings, w);
        assert!(straight_at(&runs, 90.0) > 14.0, "{runs:?}");
        assert!(straight_at(&runs, -60.0) > 6.0, "{runs:?}");
    }

    #[test]
    fn the_arms_of_a_v_with_a_slight_kink_are_straight() {
        // Each edge turns 1.7 degrees about half way.
        let ring = outline(
            "M0,10 L1.729,4.979 L3.28,0 L4.32,0 L5.871,4.979 L7.6,10 L6.4,10 \
             L4.671,4.979 L3.8,2.182 L2.929,4.979 L1.2,10 Z",
        );
        let (s, rings, w) = letter(vec![ring]);
        let runs = all_runs(&s, &rings, w);
        for deg in [-72.0, 72.0] {
            assert!(straight_at(&runs, deg) > 6.0, "{deg}: {runs:?}");
        }
    }

    #[test]
    fn a_stem_before_a_flat_curve_is_straight() {
        // Two of an "n". In the first the outer edge of the stem leans out
        // a little above 4.69, up to the corner of its tip. In the second
        // the inner edge goes over into the arch, whose first piece is
        // more than a third as long as the edge and turns 1.5 degrees.
        for (name, ring) in [
            (
                "leaning tip",
                "M0,0 L0,4.69 L-0.07,6.53 L0.75,6.53 L0.84,5.6 C1.3,6.3 2,6.7 3,6.7 \
                 C4.9,6.7 5.7,5.6 5.7,3.9 L5.7,0 L4.85,0 L4.85,3.8 C4.85,5.2 4.2,5.95 3,5.95 \
                 C1.6,5.95 0.85,5 0.85,3.5 L0.85,0 Z",
            ),
            (
                "flat arch",
                "M0.85,0 L0.85,4.69 L0.8945,6.39 C1,7.2 2,7.4 3,7.4 C4.4,7.4 4.85,6.2 4.85,4.6 \
                 L4.85,0 L5.7,0 L5.7,4.6 C5.7,7 4.9,8.15 3.1,8.15 C2,8.15 1.2,8 0.85,7.6 \
                 L0.85,8.3 L0,8.3 L0,0 Z",
            ),
        ] {
            let (s, rings, w) = letter(vec![outline(ring)]);
            assert!((0.7..0.85).contains(&w), "{name}: {w}");
            let edges = Edges::of(&rings, w);
            let runs = all_runs(&s, &rings, w);
            for x in [0.425, 5.275] {
                // Below the arch, between the two edges of the stem there.
                let stem = runs.iter().any(|r| {
                    (r.line.p.x - x).abs() < 1e-6
                        && r.to - r.from > 2.5
                        && r.edges.iter().all(|e| {
                            let (a, b) = edges.ends[*e];
                            a.y.min(b.y) == 0.0
                        })
                });
                assert!(stem, "{name}, {x}: {runs:?}");
            }
        }
    }

    #[test]
    fn a_frame_is_one_loop_with_straight_sides() {
        let outer = vec![[0.0, 0.0], [8.0, 0.0], [8.0, 10.0], [0.0, 10.0]];
        let hole = vec![[1.0, 1.0], [1.0, 9.0], [7.0, 9.0], [7.0, 1.0]];
        let (s, rings, w) = letter(vec![outer, hole]);
        let r = again(&s, &rings, w);
        assert_eq!(r.branches.len(), 1, "{r:?}");
        let points = &r.branches[0].points;
        assert_eq!(points.first(), points.last());
        // Each side has one long piece exactly on its middle, also the
        // side the loop starts on.
        let long: Vec<_> = points
            .windows(2)
            .filter(|p| (p[1][0] - p[0][0]).hypot(p[1][1] - p[0][1]) > 5.0)
            .collect();
        assert_eq!(long.len(), 4, "{points:?}");
        for (axis, at) in [(0, 0.5), (0, 7.5), (1, 0.5), (1, 9.5)] {
            let on = |p: &[f64; 2]| (p[axis] - at).abs() < 1e-6;
            assert!(long.iter().any(|p| on(&p[0]) && on(&p[1])), "{long:?}");
        }
    }

    #[test]
    fn strokes_that_meet_still_share_their_point() {
        let ring = vec![
            [0.0, 9.0],
            [3.5, 9.0],
            [3.5, 0.0],
            [4.5, 0.0],
            [4.5, 9.0],
            [8.0, 9.0],
            [8.0, 10.0],
            [0.0, 10.0],
        ];
        let (s, rings, w) = letter(vec![ring]);
        let r = again(&s, &rings, w);
        assert_eq!((r.branches.len(), r.junctions.len()), (3, 1), "{r:?}");
        for b in &r.branches {
            for (end, p) in [
                (b.start, b.points[0]),
                (b.end, b.points[b.points.len() - 1]),
            ] {
                if let End::Junction(j) = end {
                    assert_eq!(p, r.junctions[j]);
                }
            }
            // From the free tip to one step before the joint: straight.
            let mut points = b.points.clone();
            if b.start != End::Free {
                points.reverse();
            }
            let (p, q) = (points[0], points[1]);
            let off = |c: usize, at: f64| (p[c] - at).abs().max((q[c] - at).abs());
            assert!(off(0, 4.0).min(off(1, 9.5)) < 1e-6, "{points:?}");
            assert!((q[0] - p[0]).hypot(q[1] - p[1]) > 2.0, "{points:?}");
        }
    }

    #[test]
    fn a_run_knows_its_line_width_and_edges() {
        let ring = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 1.0], [0.0, 1.0]];
        let (s, rings, w) = letter(vec![ring]);
        let edges = Edges::of(&rings, w);
        let path = Path::of(&s.branches[0].points);
        let runs = runs(&samples(&path, false, &edges, w).unwrap(), w);
        assert_eq!(runs.len(), 1, "{runs:?}");
        let run = &runs[0];
        assert_eq!((run.from, run.to), (0.0, path.length()));
        assert!((run.width - 1.0).abs() < 1e-9, "{run:?}");
        assert!((run.line.p.y - 0.5).abs() < 1e-9, "{run:?}");
        assert!(run.line.u.y.abs() < 1e-9, "{run:?}");
        for e in run.edges {
            let (a, b) = edges.ends[e];
            assert_eq!((a.y, (b.x - a.x).abs()), (b.y, 10.0));
        }
        assert_ne!(run.edges[0], run.edges[1]);
    }

    #[test]
    fn the_same_input_gives_the_same_line() {
        let outer = vec![[0.0, 0.0], [8.0, 0.0], [8.0, 10.0], [0.0, 10.0]];
        let hole = vec![[1.0, 1.0], [1.0, 9.0], [7.0, 9.0], [7.0, 1.0]];
        let (s, rings, w) = letter(vec![outer, hole]);
        let first = redraw(&s, &rings, w);
        assert!(first.is_some());
        for _ in 0..5 {
            assert_eq!(redraw(&s, &rings, w), first);
        }
    }

    #[test]
    fn nothing_to_draw_gives_none() {
        let ring = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 1.0], [0.0, 1.0]];
        let (s, rings, w) = letter(vec![ring]);
        assert_eq!(redraw(&Skeleton::default(), &rings, w), None);
        for w in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(redraw(&s, &rings, w), None, "{w}");
        }
    }

    #[test]
    fn odd_input_never_panics() {
        let ring = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 1.0], [0.0, 1.0]];
        let (s, rings, _) = letter(vec![ring]);
        let finite = |r: Option<Skeleton>| {
            r.iter()
                .flat_map(|s| s.branches.iter().flat_map(|b| &b.points))
                .all(|p| p[0].is_finite() && p[1].is_finite())
        };
        // A width that does not fit the letter, down to one that would
        // need countless samples.
        for w in [f64::MIN_POSITIVE, 1e-300, 1e-3, 50.0, 1e300, f64::MAX] {
            assert!(finite(redraw(&s, &rings, w)), "{w}");
        }
        assert_eq!(redraw(&s, &rings, 1e-300), None);
        // Rings that say nothing: none, too short, one point repeated,
        // and one far out. The line then stays as it is.
        let odd: [Vec<Vec<[f64; 2]>>; 4] = [
            vec![],
            vec![vec![], vec![[1.0, 1.0], [2.0, 2.0]]],
            vec![vec![[1.0, 1.0]; 5]],
            vec![vec![[1e300, 0.0], [-1e300, 1e300], [f64::MAX, -f64::MAX]]],
        ];
        for rings in &odd {
            assert_eq!(redraw(&s, rings, 1.0).as_ref(), Some(&s), "{rings:?}");
        }
        // The skeleton of a dot has one point.
        let dot = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let (s, rings, w) = letter(vec![dot]);
        assert!(finite(redraw(&s, &rings, w)));
        // Points that are not numbers never come out.
        let mut bad = s.clone();
        bad.branches[0].points = vec![[0.0, 0.0], [f64::NAN, 1.0]];
        assert_eq!(redraw(&bad, &rings, w), None);
    }

    #[test]
    fn a_branch_ends_exactly_on_its_junction() {
        // A plus whose arms end a rounding error beside their junction. The
        // short arm has no straight part, so it is not drawn again.
        let arm = |x: f64, y: f64| Branch {
            points: vec![[x, y], [5.0_f64.next_up(), 5.0_f64.next_down()]],
            start: End::Free,
            end: End::Junction(0),
        };
        let s = Skeleton {
            branches: vec![arm(0.5, 5.0), arm(9.5, 5.0), arm(5.0, 5.3)],
            junctions: vec![[5.0, 5.0]],
        };
        let bar = vec![[0.0, 4.5], [10.0, 4.5], [10.0, 5.5], [0.0, 5.5]];
        let new = again(&s, &[bar], 1.0);
        assert_eq!(new.branches.len(), 3, "{new:?}");
    }
}
