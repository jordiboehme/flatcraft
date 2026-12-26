//! The safety net: whether a line drawn again is worse than the old one.
//!
//! Every fault is measured against the old line. A rough letter has hooks
//! and leaves its outline in its skeleton already, and that is no reason to
//! keep the old line.
//!
//! The limits were set on the letters of about 580 fonts and weights: each
//! lies where the lines that look wrong begin.

use kurbo::{Point, Vec2};

use super::{BEND_DEG, Edges, Line, MAX_SAMPLES, STEP};
use crate::grid::SegmentGrid;
use crate::skeleton::{End, Skeleton};

/// A line may be this many `w` further outside the letter than the old one
/// beside it: a pen does not show it.
const OUTSIDE: f64 = 0.03;

/// A hook or a doubled line within this many `w` of one the old line has is
/// not new.
const NEARBY: f64 = 1.0;

/// The new line passes every point of the old one at most this many `w`
/// away...
const REACHES: f64 = 0.7;

/// ...or has a free end at most this many `w` away. A skeleton turns off to
/// a corner of a flat end or of a square dot, and the new line ends in the
/// middle.
const TAIL: f64 = 1.25;

/// A point not added on purpose lies at most this many `w` from the old
/// line.
const TOO_FAR: f64 = 0.95;

/// Lines nearer than this many `w` are in one stroke...
pub(super) const BESIDE: f64 = 0.2;

/// ...and side by side when they stay so for more than this many `w`. Two
/// strokes that meet in a narrow corner part sooner.
const SIDE_BY_SIDE: f64 = 0.8;

/// Lines nearer than this many `w` lie on each other.
const SAME_LINE: f64 = 0.02;

/// Parts of one branch nearer to each other than this many `w`, measured
/// along it, are not side by side.
const SAME_PART: f64 = 1.0;

/// A turn is sharp above this, degrees...
const SHARP_DEG: f64 = 45.0;

/// ...and two sharp ones within this many `w` can be a hook.
const HOOK: f64 = 0.5;

/// A hook smaller than this many `w` cannot be seen. And one of the old line
/// excuses a new one that is bigger by at most this.
const HOOK_SEEN: f64 = 0.1;

/// A leg is a part of a line between two sharp turns or ends, more than this
/// many `w` long. In a shorter one the bend is a good part of the shape: the
/// foot of a "£", the leg of an "Ą" down to its hook.
const LEG: f64 = 4.5;

/// A leg at an end of its line that turns more than this, degrees, runs out
/// in a curve: the tail of a script letter. Turns to both sides add up, so a
/// kink like an "S" in the last leg counts as such a curve too, and the
/// letter keeps its new line then.
const TAIL_DEG: f64 = 45.0;

/// It is bent when it leaves the straight way between its ends by more than
/// this many `w`...
const BENT: f64 = 0.3;

/// ...but not by more than this many: that is a bowl with a straight side,
/// as in the "Œ" of a narrow font...
const BOWL: f64 = 1.0;

/// ...where the old line is straight, within this many `w`...
const STRAIGHT: f64 = 0.04;

/// ...but for the last bit at both ends of the leg, `w`: a skeleton goes
/// round there.
const ROUND_END: f64 = 1.2;

/// A point where two legs meet turns by more than this, degrees...
const POINT_DEG: f64 = 90.0;

/// ...the old line does not come nearer to it than this many `w`...
const NEW_POINT: f64 = 0.1;

/// ...and it lies beside the leg by more than this many `w`. Up to that the
/// leg leans to it, as in the "M" of Arial.
const BESIDE_LEG: f64 = 0.35;

/// Both ways at a corner are longer than this many `w`...
const ARM: f64 = 1.3;

/// ...and the old line passes it at least this many `w` away.
const CUT_CORNER: f64 = 0.15;

/// An edge goes round a corner of the line when it turns by at least this
/// share of the corner's turn...
const ROUND: f64 = 0.6;

/// ...within this many `w` of the corner, and has no corner itself there.
const REACH: f64 = 1.5;

/// What is wrong with a line drawn again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fault {
    /// It leaves the letter.
    Outside,
    /// It does not reach a part of the letter the old line reaches.
    Missing,
    /// It goes where the old line does not, and not on purpose.
    TooFar,
    /// It has other loops or other pieces.
    Topology,
    /// Two of its lines run side by side in one stroke.
    Doubled,
    /// It has a small hook or step.
    Hook,
    /// A straight leg of it bends to reach a point beside the leg.
    BentLeg,
    /// It has a corner where the letter goes round.
    CornerInCurve,
}

/// The first fault of `new`, the line `old` of a letter drawn again.
/// `edges` are the edges of the letter, `w` its mean stroke width and `ends`
/// the points the new line goes to on purpose.
pub(crate) fn fault(
    old: &Skeleton,
    new: &Skeleton,
    edges: &Edges,
    w: f64,
    ends: &[[f64; 2]],
) -> Option<Fault> {
    if pieces_and_loops(old) != pieces_and_loops(new) {
        return Some(Fault::Topology);
    }
    let near = |p: Point, q: Point| p.distance(q) <= NEARBY * w;
    let mut new_hooks = hooks(new, w);
    new_hooks.retain(|(_, size)| *size >= HOOK_SEEN * w);
    if !new_hooks.is_empty() {
        let old_hooks = hooks(old, w);
        let excused = |(p, size): &(Point, f64)| {
            let mut old = old_hooks.iter();
            old.any(|(q, was)| near(*p, *q) && *size <= was + HOOK_SEEN * w)
        };
        if !new_hooks.iter().all(excused) {
            return Some(Fault::Hook);
        }
    }
    let (old_line, new_line) = (Drawn::of(old, w), Drawn::of(new, w));
    if misses(&old_line, &new_line, new, w) {
        return Some(Fault::Missing);
    }
    if goes_too_far(&old_line, &new_line, ends, w) {
        return Some(Fault::TooFar);
    }
    if leaves(&old_line, &new_line, &edges.grid, w) {
        return Some(Fault::Outside);
    }
    if bends_to_a_point(&old_line, new, w) {
        return Some(Fault::BentLeg);
    }
    if cuts_a_curve(&old_line, new, edges, w) {
        return Some(Fault::CornerInCurve);
    }
    let doubled = new_line.side_by_side(w);
    if doubled.is_empty() {
        return None;
    }
    let was = old_line.side_by_side(w);
    let excused = |p: &Point| was.iter().any(|q| near(*p, *q));
    (!doubled.iter().all(excused)).then_some(Fault::Doubled)
}

fn point(p: &[f64; 2]) -> Point {
    Point::new(p[0], p[1])
}

/// How many pieces a line has that hang together, and how many loops.
fn pieces_and_loops(s: &Skeleton) -> (usize, usize) {
    // Per junction another one of its piece, itself for the last of them.
    let mut next: Vec<usize> = (0..s.junctions.len()).collect();
    let last = |next: &[usize], mut j: usize| {
        while next[j] != j {
            j = next[j];
        }
        j
    };
    let (mut pieces, mut loops) = (s.junctions.len(), 0);
    for b in &s.branches {
        match (b.start, b.end) {
            (End::Junction(j), End::Junction(k)) => {
                let (j, k) = (last(&next, j), last(&next, k));
                if j == k {
                    loops += 1;
                } else {
                    next[j] = k;
                    pieces -= 1;
                }
            }
            (End::Junction(_), _) | (_, End::Junction(_)) => {}
            (start, _) => {
                pieces += 1;
                loops += usize::from(start == End::Loop);
            }
        }
    }
    (pieces, loops)
}

/// The places where a line turns sharply twice within [`HOOK`], one way and
/// then the other, or so far round to one side that it comes back. Two turns
/// to one side that do not are a blunt tip. With the way between the turns,
/// the size of the hook.
fn hooks(s: &Skeleton, w: f64) -> Vec<(Point, f64)> {
    let mut hooks = Vec::new();
    for mut line in s.joined() {
        // Past the point where a closed line begins.
        if line.len() > 3 && line.first() == line.last() {
            line.extend_from_within(1..3);
        }
        let mut along = 0.0;
        let mut before: Option<(f64, f64)> = None;
        for p in line.windows(3) {
            let (a, b, c) = (point(&p[0]), point(&p[1]), point(&p[2]));
            along += a.distance(b);
            let turn = turn_at(a, b, c);
            if turn.abs() <= SHARP_DEG {
                continue;
            }
            if let Some((at, first)) = before
                && along - at < HOOK * w
                && (turn * first < 0.0 || (turn + first).abs() >= 180.0)
            {
                hooks.push((b, along - at));
            }
            before = Some((along, turn));
        }
    }
    hooks
}

/// A straight way of a line between two of its points.
struct Way {
    a: Point,
    b: Point,
    branch: usize,
    /// Where it begins, measured along the branch.
    from: f64,
}

impl Way {
    /// The point `along` the way, within it.
    fn at(&self, along: f64) -> Point {
        let long = self.a.distance(self.b);
        if along <= 0.0 || long == 0.0 {
            return self.a;
        }
        self.a.lerp(self.b, (along / long).min(1.0))
    }

    /// The point of the way nearest to `p`.
    fn nearest(&self, p: Point) -> Point {
        let long = self.a.distance(self.b);
        self.at((p - self.a).dot(self.b - self.a) / long)
    }
}

/// A place on a line.
struct Place {
    at: Point,
    /// The direction there, a unit vector (nothing for a point).
    u: Vec2,
    branch: usize,
    /// Where it is, measured along the branch, and how much of the branch it
    /// stands for.
    along: f64,
    share: f64,
}

/// A line, ready to be compared with another one.
struct Drawn {
    ways: Vec<Way>,
    /// The ways, to find those near a point; the tag is the index.
    grid: SegmentGrid,
    /// Places along it, less than [`STEP`] apart, with every point.
    places: Vec<Place>,
}

impl Drawn {
    fn of(s: &Skeleton, w: f64) -> Self {
        let mut drawn = Self {
            ways: Vec::new(),
            grid: SegmentGrid::default(),
            places: Vec::new(),
        };
        for (branch, b) in s.branches.iter().enumerate() {
            let mut from = 0.0;
            if let Some(p) = b.points.first() {
                // Also the only point of a dot.
                drawn.add_way(point(p), point(p), branch, from, w);
            }
            for p in b.points.windows(2) {
                let (a, b) = (point(&p[0]), point(&p[1]));
                drawn.add_way(a, b, branch, from, w);
                from += a.distance(b);
            }
        }
        drawn
    }

    fn add_way(&mut self, a: Point, b: Point, branch: usize, from: f64, w: f64) {
        self.grid.insert(a, b, self.ways.len());
        self.ways.push(Way { a, b, branch, from });
        let long = a.distance(b);
        let u = if long > 0.0 {
            (b - a) / long
        } else {
            Vec2::ZERO
        };
        let steps = (long / (STEP * w)).ceil().clamp(1.0, MAX_SAMPLES);
        self.places.extend((1..=steps as usize).map(|k| {
            let share = k as f64 / steps;
            Place {
                at: a.lerp(b, share),
                u,
                branch,
                along: from + long * share,
                share: long / steps,
            }
        }));
    }

    /// How far `p` lies from the line. Any value above `far` stands for
    /// every distance above it.
    fn distance(&self, p: Point, far: f64) -> f64 {
        self.grid.nearest(p, |_| true, 0.0, far)
    }

    /// The point of the line nearest to `p`.
    fn nearest(&self, p: Point) -> Option<Point> {
        let near = self.ways.iter().map(|way| way.nearest(p));
        near.min_by(|q, r| q.distance(p).total_cmp(&r.distance(p)))
    }

    /// Whether another part of the line runs beside it at `p`.
    fn has_beside(&self, p: &Place, w: f64) -> bool {
        self.grid
            .tags_within(p.at, BESIDE * w)
            .into_iter()
            .any(|k| {
                let way = &self.ways[k];
                let long = way.a.distance(way.b);
                let same_part = way.branch == p.branch
                    && p.along > way.from - SAME_PART * w
                    && p.along < way.from + long + SAME_PART * w;
                if long == 0.0 || same_part {
                    return false;
                }
                // What lies ahead goes on from here, as at a junction. A
                // line exactly on this one lies nowhere.
                let to = way.nearest(p.at) - p.at;
                to.hypot() < SAME_LINE * w || p.u.cross(to).abs() > p.u.dot(to).abs()
            })
    }

    /// The parts of the line that run side by side with another one for more
    /// than [`SIDE_BY_SIDE`]: the place where each gets that long.
    fn side_by_side(&self, w: f64) -> Vec<Point> {
        let mut found = Vec::new();
        let (mut branch, mut run) = (0, 0.0);
        for p in &self.places {
            if p.branch != branch {
                (branch, run) = (p.branch, 0.0);
            }
            if p.share == 0.0 {
                continue;
            }
            if !self.has_beside(p, w) {
                run = 0.0;
                continue;
            }
            let before = run;
            run += p.share;
            if before <= SIDE_BY_SIDE * w && run > SIDE_BY_SIDE * w {
                found.push(p.at);
            }
        }
        found
    }
}

/// Whether the line `new` does not reach a place of `old`.
fn misses(old: &Drawn, new: &Drawn, s: &Skeleton, w: f64) -> bool {
    let free: Vec<Point> = s
        .branches
        .iter()
        .flat_map(|b| [(b.start, b.points.first()), (b.end, b.points.last())])
        .filter(|(end, _)| *end == End::Free)
        .filter_map(|(_, p)| p.map(point))
        .collect();
    old.places.iter().any(|p| {
        new.distance(p.at, REACHES * w) > REACHES * w
            && free.iter().all(|end| end.distance(p.at) > TAIL * w)
    })
}

/// Whether `new` goes to a place far from `old` that is not on the way to
/// one of `ends`: nearer to it than the old line is.
fn goes_too_far(old: &Drawn, new: &Drawn, ends: &[[f64; 2]], w: f64) -> bool {
    let far: Vec<Point> = new
        .places
        .iter()
        .map(|p| p.at)
        .filter(|p| old.distance(*p, TOO_FAR * w) > TOO_FAR * w)
        .collect();
    if far.is_empty() {
        return false;
    }
    let ends: Vec<(Point, f64)> = ends
        .iter()
        .map(point)
        .map(|end| (end, old.distance(end, f64::INFINITY)))
        .collect();
    !far.iter()
        .all(|p| ends.iter().any(|(end, reach)| p.distance(*end) <= *reach))
}

/// How much a line turns from the way `a` to `b` into the way `b` to `c`,
/// degrees, positive to the left.
fn turn_at(a: Point, b: Point, c: Point) -> f64 {
    let (u, v) = (b - a, c - b);
    u.cross(v).atan2(u.dot(v)).to_degrees()
}

/// Whether a leg of `new` bends to reach a point beside it, where the leg of
/// `old` is straight and has no such point. The outline of a leg can lead to
/// a tip beside its middle: the last bit of the new leg then goes there at a
/// slant, and that looks like a broken leg.
fn bends_to_a_point(old: &Drawn, new: &Skeleton, w: f64) -> bool {
    new.joined().iter().any(|line| {
        let line: Vec<Point> = line.iter().map(point).collect();
        let last = line.len() - 1;
        let turn = |k: usize| {
            let inside = 0 < k && k < last;
            inside.then(|| turn_at(line[k - 1], line[k], line[k + 1]).abs())
        };
        let cuts: Vec<usize> = (0..=last)
            .filter(|&k| turn(k).is_none_or(|t| t > SHARP_DEG))
            .collect();
        cuts.windows(2).any(|cut| {
            let leg = &line[cut[0]..=cut[1]];
            let is_new_point = |k: usize| {
                turn(k).is_some_and(|t| t > POINT_DEG)
                    && old.distance(line[k], NEW_POINT * w) >= NEW_POINT * w
            };
            // The line ends there: at a free end, at a junction where no
            // other branch runs on from it, or where a closed line begins.
            let at_line_end = cut[0] == 0 || cut[1] == last;
            is_bent(leg, w)
                && !(at_line_end && turns_in_all(leg) > TAIL_DEG)
                && straight_beside(old, leg, w).is_some_and(|was| {
                    cut.iter().any(|&k| {
                        let aside = was.foot(line[k]).distance(line[k]);
                        aside > BESIDE_LEG * w && is_new_point(k)
                    })
                })
        })
    })
}

/// Whether `leg` is long enough and leaves the straight way between its ends.
fn is_bent(leg: &[Point], w: f64) -> bool {
    let (a, z) = (leg[0], leg[leg.len() - 1]);
    let long = a.distance(z);
    let off = |p: &Point| (z - a).cross(*p - a).abs() / long;
    let bend = leg.iter().map(off).fold(0.0, f64::max);
    long > LEG * w && bend > BENT * w && bend < BOWL * w
}

/// How much `leg` turns between its ends, to both sides added up, degrees.
fn turns_in_all(leg: &[Point]) -> f64 {
    let turns = leg.windows(3).map(|p| turn_at(p[0], p[1], p[2]).abs());
    turns.sum()
}

/// The straight line the `old` line follows beside `leg`, but for the ends
/// of the leg; `None` when it is not straight there.
fn straight_beside(old: &Drawn, leg: &[Point], w: f64) -> Option<Line> {
    let (a, z) = (leg[0], leg[leg.len() - 1]);
    let long = a.distance(z);
    let u = (z - a) / long;
    let mut beside = Vec::new();
    for way in leg.windows(2) {
        let steps = (way[0].distance(way[1]) / (STEP * w)).ceil();
        for k in 0..steps.clamp(1.0, MAX_SAMPLES) as usize {
            let p = way[0].lerp(way[1], k as f64 / steps.max(1.0));
            let along = (p - a).dot(u);
            if along > ROUND_END * w && along < long - ROUND_END * w {
                beside.push(old.nearest(p)? - a);
            }
        }
    }
    // The line with the smallest squares of the distances across the leg.
    let n = beside.len() as f64;
    let mean = beside.iter().fold(Vec2::ZERO, |sum, q| sum + *q) / n;
    let (mut spread, mut slope) = (0.0, 0.0);
    for q in &beside {
        let (along, across) = (u.dot(*q - mean), u.cross(*q - mean));
        spread += along * along;
        slope += along * across;
    }
    let line = Line {
        p: a + mean,
        u: (u + u.turn_90() * (slope / spread)).normalize(),
    };
    let on_line = |q: &Vec2| line.foot(a + *q).distance(a + *q) <= STRAIGHT * w;
    // Also false for a leg without a spread.
    (line.u.is_finite() && beside.iter().all(on_line)).then_some(line)
}

/// Whether `new` has a corner that `old` has not, where both edges of the
/// stroke go round in a curve: the foot of an "l".
fn cuts_a_curve(old: &Drawn, new: &Skeleton, edges: &Edges, w: f64) -> bool {
    new.branches.iter().any(|b| {
        b.points.windows(3).any(|p| {
            let (a, b, c) = (point(&p[0]), point(&p[1]), point(&p[2]));
            let turn = turn_at(a, b, c).abs();
            if turn <= SHARP_DEG
                || a.distance(b).min(b.distance(c)) < ARM * w
                || old.distance(b, CUT_CORNER * w) < CUT_CORNER * w
            {
                return false;
            }
            let inward = ((a - b).normalize() + (c - b).normalize()).normalize();
            let goes_round = |way: Vec2| {
                let edge = edges.ahead(b, way);
                edge.is_some_and(|e| edges.curve_beside(e, b, REACH * w).abs() >= ROUND * turn)
            };
            goes_round(-inward) && goes_round(inward)
        })
    })
}

/// Whether `new` lies further outside the letter than `old` beside it.
fn leaves(old: &Drawn, new: &Drawn, edge: &SegmentGrid, w: f64) -> bool {
    let limit = OUTSIDE * w;
    new.ways.iter().any(|way| {
        let long = way.a.distance(way.b);
        let mut along = 0.0;
        // As far as it is into the letter from here, the line stays inside.
        while along <= long {
            let p = way.at(along);
            let out = outside(edge, p);
            if out > limit
                && old
                    .nearest(p)
                    .is_none_or(|q| out > outside(edge, q) + limit)
            {
                return true;
            }
            along += (limit - out).max(limit / 2.0);
        }
        false
    })
}

/// How far `p` lies outside the letter with the edges `edge`, negative
/// inside.
fn outside(edge: &SegmentGrid, p: Point) -> f64 {
    let near = edge.nearest(p, |_| true, 0.0, f64::INFINITY);
    if is_inside(edge, p) { -near } else { near }
}

/// Whether `p` lies inside the letter with the edges `edge` (even-odd rule).
fn is_inside(edge: &SegmentGrid, p: Point) -> bool {
    // The edges a ray to the right crosses.
    let crosses = |(a, b, _): &(Point, Point, usize)| {
        (a.y > p.y) != (b.y > p.y) && p.x < a.x + (b.x - a.x) * ((p.y - a.y) / (b.y - a.y))
    };
    edge.segments().filter(crosses).count() % 2 == 1
}

impl Edges {
    /// The first edge a ray from `p` in the direction `u` meets.
    fn ahead(&self, p: Point, u: Vec2) -> Option<usize> {
        let meets = |(k, &(a, b)): (usize, &(Point, Point))| {
            let way = b - a;
            let slant = u.cross(way);
            let (far, share) = ((a - p).cross(way) / slant, (a - p).cross(u) / slant);
            (far > 0.0 && (0.0..=1.0).contains(&share)).then_some((far, k))
        };
        let met = self.ends.iter().enumerate().filter_map(meets);
        met.min_by(|x, y| x.0.total_cmp(&y.0)).map(|(_, k)| k)
    }

    /// How much the ring turns within `reach` of `p`, going both ways from
    /// its edge `k`, degrees; 0 when it has a corner there.
    fn curve_beside(&self, k: usize, p: Point, reach: f64) -> f64 {
        let mut turned = 0.0;
        for side in 0..2 {
            let mut at = k;
            // Once round the ring at most.
            for _ in 0..self.ends.len() {
                let next = self.beside[at][side];
                let (first, second) = if side == 0 { (next, at) } else { (at, next) };
                let (a, b) = self.ends[first];
                if next == k || b.distance(p) > reach {
                    break;
                }
                let turn = turn_at(a, b, self.ends[second].1);
                if turn.abs() >= BEND_DEG {
                    return 0.0;
                }
                turned += turn;
                at = next;
            }
        }
        turned
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{circle, letter, outline, turned};
    use super::super::{Edges, redraw};
    use super::*;
    use crate::skeleton::{Branch, End, SkeletonOptions, skeleton};
    use i_overlay::core::fill_rule::FillRule;
    use i_overlay::core::overlay_rule::OverlayRule;
    use i_overlay::core::solver::Solver;
    use i_overlay::float::overlay::{FloatOverlay, OverlayOptions};
    use proptest::prelude::*;

    type Ring = Vec<[f64; 2]>;

    fn branch(points: &[[f64; 2]], start: End, end: End) -> Branch {
        Branch {
            points: points.to_vec(),
            start,
            end,
        }
    }

    /// A line with two free ends.
    fn line(points: &[[f64; 2]]) -> Skeleton {
        Skeleton {
            branches: vec![branch(points, End::Free, End::Free)],
            junctions: Vec::new(),
        }
    }

    /// Lines from the junction `at` to free ends.
    fn star(at: [f64; 2], arms: &[&[[f64; 2]]]) -> Skeleton {
        let arm = |points: &&[[f64; 2]]| {
            let points = [&[at], *points].concat();
            branch(&points, End::Junction(0), End::Free)
        };
        Skeleton {
            branches: arms.iter().map(arm).collect(),
            junctions: vec![at],
        }
    }

    fn edge_of(rings: &[Ring]) -> Edges {
        Edges::of(rings, 1.0)
    }

    /// The fault in a letter so big that every line lies inside, with
    /// strokes 1 wide.
    fn inside(old: &Skeleton, new: &Skeleton, ends: &[[f64; 2]]) -> Option<Fault> {
        let plate = vec![[-50.0, -50.0], [50.0, -50.0], [50.0, 50.0], [-50.0, 50.0]];
        fault(old, new, &edge_of(&[plate]), 1.0, ends)
    }

    #[test]
    fn a_line_that_leaves_the_letter() {
        let bar = [vec![[0.0, 0.0], [10.0, 0.0], [10.0, 1.0], [0.0, 1.0]]];
        let bow = |y: f64, z: f64| {
            line(&[
                [0.5, 0.5],
                [2.0, 0.5],
                [2.5, y],
                [3.0, 0.5],
                [7.0, 0.5],
                [7.5, z],
                [8.0, 0.5],
                [9.5, 0.5],
            ])
        };
        let check = |old: &Skeleton, new: &Skeleton| fault(old, new, &edge_of(&bar), 1.0, &[]);
        let old = bow(0.5, 0.5);
        assert_eq!(check(&old, &bow(1.05, 0.5)), Some(Fault::Outside));
        assert_eq!(check(&old, &bow(0.5, -0.05)), Some(Fault::Outside));
        // A line on the edge, or outside by less than a pen shows.
        assert_eq!(check(&old, &bow(1.0, 0.5)), None);
        assert_eq!(check(&old, &bow(1.025, 0.5)), None);
        assert_eq!(check(&old, &bow(1.04, 0.5)), Some(Fault::Outside));
        // The old line is no better there, but it is elsewhere.
        assert_eq!(check(&bow(1.05, 0.5), &bow(1.05, 0.5)), None);
        assert_eq!(
            check(&bow(1.05, 0.5), &bow(0.5, 1.05)),
            Some(Fault::Outside)
        );
    }

    #[test]
    fn a_line_across_a_narrow_gap_is_outside() {
        // A bar with a gap from above, 0.1 wide where the line crosses it,
        // wherever the line begins.
        let bar = [vec![
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 1.0],
            [5.1, 1.0],
            [5.0, 0.2],
            [4.9, 1.0],
            [0.0, 1.0],
        ]];
        for k in 0..10 {
            let x = 0.5 + 0.013 * f64::from(k);
            let old = line(&[[x, 0.6], [4.5, 0.6], [5.0, 0.1], [5.5, 0.6], [9.5, 0.6]]);
            let new = line(&[[x, 0.6], [9.5, 0.6]]);
            let check = fault(&old, &new, &edge_of(&bar), 1.0, &[]);
            assert_eq!(check, Some(Fault::Outside), "{x}");
        }
    }

    #[test]
    fn a_line_in_the_hole_of_a_letter_is_outside() {
        let o = [circle(4.0, 60, 1.0), circle(3.0, 60, -1.0)];
        let old = line(&circle(3.5, 60, 1.0));
        let new = line(&circle(2.9, 60, 1.0));
        let check = |new: &Skeleton| fault(&old, new, &edge_of(&o), 1.0, &[]);
        assert_eq!(check(&new), Some(Fault::Outside));
    }

    #[test]
    fn a_missing_arm() {
        let bar = line(&[[0.0, 0.0], [10.0, 0.0]]);
        let arm = |long: f64| star([5.0, 0.0], &[&[[0.0, 0.0]], &[[10.0, 0.0]], &[[5.0, long]]]);
        assert_eq!(inside(&arm(1.0), &bar, &[]), Some(Fault::Missing));
        assert_eq!(inside(&arm(3.0), &bar, &[]), Some(Fault::Missing));
        // The middle of a stroke, not only its end.
        let detour = line(&[[0.0, 0.0], [5.0, 0.8], [10.0, 0.0]]);
        assert_eq!(inside(&detour, &bar, &[]), Some(Fault::Missing));
        // The step moves lines by up to half a stroke.
        assert_eq!(inside(&arm(0.5), &bar, &[]), None);
    }

    #[test]
    fn a_tail_into_a_corner_may_go() {
        // The skeleton turns off to a corner of the flat end; the new line
        // ends in its middle.
        let old = line(&[[0.0, 0.0], [9.0, 0.0], [9.8, 0.8]]);
        let new = line(&[[0.0, 0.0], [9.0, 0.0]]);
        assert_eq!(inside(&old, &new, &[]), None);
        // A whole arm is more than that.
        let old = |long: f64| line(&[[0.0, 0.0], [9.0, 0.0], [9.0, long]]);
        assert_eq!(inside(&old(1.2), &new, &[]), None);
        assert_eq!(inside(&old(1.3), &new, &[]), Some(Fault::Missing));
    }

    #[test]
    fn a_square_dot_is_not_missing() {
        // Its skeleton runs from the middle to a corner, the new line is as
        // short as a point.
        let old = line(&[[0.0, 0.0], [0.7, 0.7]]);
        let new = line(&[[0.0, 0.0], [0.0, 0.0]]);
        assert_eq!(inside(&old, &new, &[]), None);
        let one = line(&[[0.0, 0.0]]);
        assert_eq!(inside(&one, &one, &[]), None);
    }

    #[test]
    fn an_end_too_far() {
        let old = line(&[[0.0, 0.0], [9.0, 0.0]]);
        let new = line(&[[0.0, 0.0], [10.0, 0.0]]);
        assert_eq!(inside(&old, &new, &[]), Some(Fault::TooFar));
        // Added on purpose, with the way to it.
        assert_eq!(inside(&old, &new, &[[10.0, 0.0]]), None);
        let new = line(&[[0.0, 0.0], [12.0, 0.0]]);
        assert_eq!(inside(&old, &new, &[[12.0, 0.0]]), None);
        // Another point on purpose says nothing about this one.
        assert_eq!(inside(&old, &new, &[[0.0, 0.0]]), Some(Fault::TooFar));
    }

    #[test]
    fn a_loop_that_opened_and_a_piece_that_got_lost() {
        let square = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0], [0.0, 0.0]];
        let ring = Skeleton {
            branches: vec![branch(&square, End::Loop, End::Loop)],
            junctions: Vec::new(),
        };
        assert_eq!(inside(&ring, &line(&square), &[]), Some(Fault::Topology));
        // Two lines so near each other that each reaches what both reach.
        let one = line(&[[0.0, 0.0], [9.0, 0.0]]);
        let two = Skeleton {
            branches: [one.clone(), line(&[[0.0, 0.5], [9.0, 0.5]])]
                .iter()
                .flat_map(|s| s.branches.clone())
                .collect(),
            junctions: Vec::new(),
        };
        assert_eq!(inside(&two, &one, &[]), Some(Fault::Topology));
        // The same loop on a stem that has got its two ends back.
        let ends = [[0.0, -1.0], [0.0, 5.0]];
        let stem = Skeleton {
            branches: vec![
                branch(&square[..4], End::Junction(0), End::Junction(1)),
                branch(&square[3..], End::Junction(1), End::Junction(0)),
                branch(&[square[0], ends[0]], End::Junction(0), End::Free),
                branch(&[square[3], ends[1]], End::Junction(1), End::Free),
            ],
            junctions: vec![square[0], square[3]],
        };
        assert_eq!(inside(&ring, &stem, &ends), None);
    }

    #[test]
    fn two_lines_side_by_side() {
        let stem = line(&[[0.0, 0.0], [0.0, 10.0]]);
        // A stem with a spike `off` beside it.
        let spike = |off: f64, long: f64| {
            star(
                [0.0, 5.0],
                &[
                    &[[0.0, 0.0]],
                    &[[0.0, 10.0]],
                    &[[off, 5.0 + off], [off, 5.0 + long]],
                ],
            )
        };
        assert_eq!(inside(&stem, &spike(0.15, 2.0), &[]), Some(Fault::Doubled));
        // Exactly on the stem.
        assert_eq!(inside(&stem, &spike(0.0, 2.0), &[]), Some(Fault::Doubled));
        // Short, or far enough for a stroke of its own.
        assert_eq!(inside(&stem, &spike(0.15, 0.55), &[]), None);
        assert_eq!(inside(&stem, &spike(0.5, 2.0), &[]), None);
        // The old line has it too.
        assert_eq!(inside(&spike(0.15, 2.0), &spike(0.15, 2.0), &[]), None);
        // One line that goes there and back again.
        let back = line(&[[0.0, 0.0], [0.0, 10.0], [0.15, 7.0]]);
        assert_eq!(inside(&stem, &back, &[]), Some(Fault::Doubled));
    }

    #[test]
    fn strokes_that_meet_at_a_small_angle_are_not_side_by_side() {
        // The corner of a narrow "N", 20 degrees.
        let n = line(&[[0.0, 0.0], [0.0, 10.0], [3.64, 0.0], [3.64, 10.0]]);
        let ends = [[0.0, 10.0], [3.64, 0.0]];
        let old = line(&[[0.0, 0.0], [0.3, 9.0], [3.34, 1.0], [3.64, 10.0]]);
        assert_eq!(inside(&old, &n, &ends), None);
    }

    #[test]
    fn a_line_that_goes_on_is_not_beside_itself() {
        // A short stroke between two junctions: an arm leaves the first at
        // `deg`, and two leave the second. What goes on there is ahead.
        let y = |deg: f64| {
            let (sin, cos) = deg.to_radians().sin_cos();
            let (a, b) = ([0.0, 0.0], [0.0, 0.9]);
            Skeleton {
                branches: vec![
                    branch(&[a, b], End::Junction(0), End::Junction(1)),
                    branch(&[a, [2.0 * sin, 2.0 * cos]], End::Junction(0), End::Free),
                    branch(&[a, [0.0, -5.0]], End::Junction(0), End::Free),
                    branch(&[b, [-3.0, 3.0]], End::Junction(1), End::Free),
                    branch(&[b, [-1.0, 5.0]], End::Junction(1), End::Free),
                ],
                junctions: vec![a, b],
            }
        };
        assert_eq!(inside(&y(30.0), &y(16.0), &[]), None);
        assert_eq!(inside(&y(30.0), &y(12.0), &[]), Some(Fault::Doubled));
    }

    #[test]
    fn a_hook_or_a_step() {
        let old = line(&[[0.0, 0.0], [9.0, 0.0]]);
        let step = |at: f64, long: f64| line(&[[0.0, 0.0], [at, 0.0], [at, long], [9.0, long]]);
        assert_eq!(inside(&old, &step(5.0, 0.3), &[]), Some(Fault::Hook));
        assert_eq!(inside(&old, &step(5.0, 0.45), &[]), Some(Fault::Hook));
        assert_eq!(inside(&old, &step(5.0, 0.6), &[]), None);
        // So small that nobody sees it.
        assert_eq!(inside(&old, &step(5.0, 0.12), &[]), Some(Fault::Hook));
        assert_eq!(inside(&old, &step(5.0, 0.05), &[]), None);
        // A slanted step, with turns of `deg`.
        let slanted = |deg: f64| {
            let (sin, cos) = deg.to_radians().sin_cos();
            let to = [5.0 + 0.3 * cos, 0.3 * sin];
            line(&[[0.0, 0.0], [5.0, 0.0], to, [9.0, to[1]]])
        };
        assert_eq!(inside(&old, &slanted(50.0), &[]), Some(Fault::Hook));
        assert_eq!(inside(&old, &slanted(40.0), &[]), None);
        // The old line has it too, but only there.
        assert_eq!(inside(&step(5.0, 0.3), &step(5.2, 0.3), &[]), None);
        let elsewhere = inside(&step(2.0, 0.3), &step(5.0, 0.3), &[]);
        assert_eq!(elsewhere, Some(Fault::Hook));
        // Where two branches meet.
        let joint = star(
            [5.0, 0.0],
            &[
                &[[0.0, 0.0]],
                &[[5.0, 0.3], [9.0, 0.3]],
                &[[4.0, -3.0], [4.0, -6.0]],
            ],
        );
        let arm = star(
            [5.0, 0.0],
            &[&[[0.0, 0.0]], &[[9.0, 0.0]], &[[4.0, -3.0], [4.0, -6.0]]],
        );
        assert_eq!(inside(&arm, &joint, &[]), Some(Fault::Hook));
    }

    #[test]
    fn a_small_step_does_not_excuse_a_big_one() {
        let step = |long: f64| line(&[[0.0, 0.0], [5.0, 0.0], [5.0, long], [9.0, long]]);
        assert_eq!(inside(&step(0.05), &step(0.39), &[]), Some(Fault::Hook));
        assert_eq!(inside(&step(0.2), &step(0.35), &[]), Some(Fault::Hook));
        assert_eq!(inside(&step(0.05), &step(0.13), &[]), None);
        assert_eq!(inside(&step(0.3), &step(0.38), &[]), None);
        assert_eq!(inside(&step(0.45), &step(0.2), &[]), None);
    }

    #[test]
    fn a_hook_where_a_loop_begins() {
        let ring = |points: &[[f64; 2]]| Skeleton {
            branches: vec![branch(points, End::Loop, End::Loop)],
            junctions: Vec::new(),
        };
        let old = ring(&[[0.0, 0.0], [6.0, 0.0], [6.0, 6.0], [-6.0, 6.0], [0.0, 0.0]]);
        // It begins in the middle of a step.
        let new = ring(&[
            [0.0, 0.0],
            [6.0, 0.0],
            [6.0, 6.0],
            [-6.0, 6.0],
            [-6.0, 0.3],
            [0.0, 0.3],
            [0.0, 0.0],
        ]);
        let ends = [[-6.0, 0.3]];
        assert_eq!(inside(&old, &new, &ends), Some(Fault::Hook));
    }

    #[test]
    fn a_blunt_tip_is_no_hook() {
        // Two turns to the same side, together less than half a turn: the
        // flat top of an "A".
        let tip = |top: f64| line(&[[0.0, 0.0], [3.0, 10.0], [3.0 + top, 10.0], [6.0 + top, 0.0]]);
        let old = line(&[[0.0, 0.0], [2.7, 9.0], [3.15, 9.7], [3.6, 9.0], [6.3, 0.0]]);
        assert_eq!(inside(&old, &tip(0.3), &[]), None);
        // More than that is a curl.
        let old = line(&[[0.0, 0.0], [9.0, 0.0]]);
        let curl = line(&[[0.0, 0.0], [9.0, 0.0], [9.05, 0.3], [8.6, 0.2]]);
        assert_eq!(inside(&old, &curl, &[]), Some(Fault::Hook));
    }

    /// A leg from 0,0 up to 0,10 as a skeleton draws it: straight, with a
    /// round tip that goes over to the next leg.
    fn round_tip() -> Skeleton {
        line(&[[0.0, 0.0], [0.0, 9.4], [0.2, 9.8], [0.6, 9.8], [5.0, 0.0]])
    }

    /// The same leg drawn to a point `aside` of it, from `below` the point.
    fn bent(aside: f64, below: f64) -> Skeleton {
        line(&[[0.0, 0.0], [0.0, 10.4 - below], [aside, 10.4], [5.0, 0.0]])
    }

    /// Whether the line [`round_tip`] drawn as `new` has a bent leg.
    fn is_bent_leg(old: &Skeleton, new: &Skeleton) -> bool {
        let tip = new.branches[0].points[2];
        match inside(old, new, &[tip]) {
            Some(Fault::BentLeg) => true,
            None => false,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_leg_that_bends_to_a_point_beside_it() {
        let check = |new: &Skeleton| is_bent_leg(&round_tip(), new);
        assert!(check(&bent(0.5, 2.5)));
        // The point lies on the leg.
        assert!(!check(&bent(0.0, 2.5)));
        // The whole leg leans to the point and stays straight.
        let leans = line(&[[0.0, 0.0], [0.25, 5.2], [0.5, 10.4], [5.0, 0.0]]);
        assert!(!check(&leans));
        // The nearer to the point the leg bends, the more it leaves the
        // straight way: 0.31 and 0.29 here.
        assert!(check(&bent(0.5, 3.9)));
        assert!(!check(&bent(0.5, 4.4)));
        // Hardly beside the leg.
        assert!(check(&bent(0.37, 0.6)));
        assert!(!check(&bent(0.33, 0.6)));
    }

    #[test]
    fn a_point_the_old_line_nearly_reaches_is_not_new() {
        // The old line has the point too, `below` the new one.
        let old = |below: f64| line(&[[0.0, 0.0], [0.0, 9.5], [0.5, 10.4 - below], [5.0, 0.0]]);
        assert!(is_bent_leg(&old(0.105), &bent(0.5, 2.5)));
        assert!(!is_bent_leg(&old(0.095), &bent(0.5, 2.5)));
    }

    #[test]
    fn a_leg_the_old_line_bends_too_may_bend() {
        // The old leg has a bow, `by` high.
        let old = |by: f64| {
            let bow = [[0.0, 0.0], [0.0, 3.0], [by, 5.0], [0.0, 7.0], [0.0, 9.4]];
            let tip = [[0.2, 9.8], [0.6, 9.8], [5.0, 0.0]];
            line(&[&bow[..], &tip[..]].concat())
        };
        assert!(is_bent_leg(&old(0.055), &bent(0.5, 2.5)));
        assert!(!is_bent_leg(&old(0.06), &bent(0.5, 2.5)));
        // The old line leaves the leg `before` its end: round the tip, or
        // so early that the leg itself is not straight.
        let old = |before: f64| {
            let y = 10.4 - before;
            line(&[[0.0, 0.0], [0.0, y], [0.6, y + 0.6], [5.0, 0.0]])
        };
        assert!(is_bent_leg(&old(1.05), &bent(0.5, 2.5)));
        assert!(!is_bent_leg(&old(1.1), &bent(0.5, 2.5)));
    }

    #[test]
    fn a_leg_may_bend_into_the_next_one() {
        // At its end the line turns by `deg` into the next leg.
        let next = |deg: f64| {
            let (sin, cos) = (2.5_f64.atan2(0.5) - deg.to_radians()).sin_cos();
            move |far: f64| [0.5 + far * cos, 10.4 + far * sin]
        };
        let new = |deg: f64| line(&[[0.0, 0.0], [0.0, 7.9], [0.5, 10.4], next(deg)(6.0)]);
        let old = |deg: f64| {
            let to = next(deg);
            line(&[[0.0, 0.0], [0.0, 9.4], [0.2, 9.8], to(0.8), to(6.0)])
        };
        assert!(is_bent_leg(&old(93.0), &new(93.0)));
        assert!(!is_bent_leg(&old(87.0), &new(87.0)));
    }

    #[test]
    fn a_short_leg_may_bend_to_its_point() {
        // The flag of a "1", the foot of a "pound": the bend is most of it.
        let old = |long: f64| line(&[[0.0, 0.0], [0.0, long - 1.0], [0.3, long - 0.6], [5.0, 0.0]]);
        let new = |long: f64| line(&[[0.0, 0.0], [0.0, long - 2.0], [0.6, long], [5.0, 0.0]]);
        let check = |long: f64| inside(&old(long), &new(long), &[[0.6, long]]);
        assert_eq!(check(4.6), Some(Fault::BentLeg));
        assert_eq!(check(4.4), None);
    }

    #[test]
    fn a_leg_that_runs_out_in_a_curve_is_no_bent_leg() {
        // The tail of an ogonek: the free end of the leg curves away.
        let with = |tail: &[[f64; 2]], top: &[[f64; 2]]| {
            let points = tail.iter().chain(top).copied();
            line(&points.collect::<Vec<_>>())
        };
        let old = [[0.0, 9.4], [0.2, 9.8], [0.6, 9.8], [5.0, 0.0]];
        let new = [[0.0, 7.9], [0.5, 10.4], [5.0, 0.0]];
        let check =
            |tail: &[[f64; 2]]| inside(&with(tail, &old), &with(tail, &new), &[[0.5, 10.4]]);
        assert_eq!(check(&[[0.0, 0.0]]), Some(Fault::BentLeg));
        let curl = [[0.7, 0.1], [0.4, 0.2], [0.15, 0.5], [0.0, 1.0]];
        assert_eq!(check(&curl), None);
        // A single bend of `deg` there, besides the 11 degrees near the point.
        let kink = |deg: f64| {
            let (sin, cos) = deg.to_radians().sin_cos();
            check(&[[1.5 * sin, 1.0 - 1.5 * cos], [0.0, 1.0]])
        };
        assert_eq!(kink(32.0), Some(Fault::BentLeg));
        assert_eq!(kink(36.0), None);
    }

    #[test]
    fn a_bowl_with_a_straight_side_is_no_bent_leg() {
        // The "O" of a narrow "Œ" between its two corners at the "E". Its
        // left side is `wide` away from them.
        let o = |wide: f64, corner: &[[f64; 2]]| {
            let left = [
                [0.33, 0.75],
                [0.55, 0.75],
                [0.85, 0.95],
                [1.0, 1.45],
                [1.0, 6.15],
                [0.85, 6.65],
                [0.55, 6.85],
                [0.33, 6.85],
            ];
            let left = left.map(|[share, y]| [3.5 - share * wide, y]);
            line(&[&[[3.5, 3.9], [3.5, 1.0]], &left[..], corner, &[[3.5, 8.5]]].concat())
        };
        let check = |wide: f64| {
            let old = o(wide, &[[3.35, 6.93], [3.5, 7.2]]);
            inside(&old, &o(wide, &[[3.5, 6.6]]), &[[3.5, 6.6]])
        };
        assert_eq!(check(2.6), None);
        assert_eq!(check(1.04), None);
        // Up to a stroke width it is a bend.
        assert_eq!(check(0.96), Some(Fault::BentLeg));
    }

    #[test]
    fn a_bend_the_old_line_has_is_no_bent_leg() {
        // The leg is a curve in the letter.
        let old = line(&[
            [0.0, 0.0],
            [0.0, 4.0],
            [0.1, 6.5],
            [0.35, 9.4],
            [0.6, 9.8],
            [5.0, 0.0],
        ]);
        let new = line(&[[0.0, 0.0], [0.0, 4.0], [0.1, 6.5], [0.9, 10.4], [5.0, 0.0]]);
        assert_eq!(inside(&old, &new, &[[0.9, 10.4]]), None);
        // It reaches the point too.
        assert_eq!(inside(&bent(0.5, 2.5), &bent(0.5, 2.5), &[]), None);
    }

    /// A foot like that of an "l": a stem down to 0,0 and an arm from there to
    /// the right, both 1 wide. Where they meet, the outer edge is rounded off
    /// with the radius `outer` and the inner edge, at 1,1, with `inner`. With
    /// the radius 0 the edge has a corner there.
    fn foot(outer: f64, inner: f64) -> Ring {
        let round = |c: f64, r: f64| {
            (0..=12).map(move |k| {
                let (sin, cos) = (std::f64::consts::FRAC_PI_2 * f64::from(k) / 12.0).sin_cos();
                [c + r - r * cos, c + r - r * sin]
            })
        };
        let mut ring: Ring = vec![[0.0, 10.0]];
        ring.extend(round(0.0, outer));
        ring.extend([[6.0, 0.0], [6.0, 1.0]]);
        ring.extend(round(1.0, inner).collect::<Vec<_>>().into_iter().rev());
        ring.push([1.0, 10.0]);
        ring.dedup();
        ring
    }

    #[test]
    fn a_corner_where_the_letter_goes_round() {
        let old = line(&[
            [0.5, 9.5],
            [0.5, 1.5],
            [0.7, 0.9],
            [0.9, 0.7],
            [1.5, 0.5],
            [5.5, 0.5],
        ]);
        let new = line(&[[0.5, 9.5], [0.5, 0.5], [5.5, 0.5]]);
        let check = |old: &Skeleton, new: &Skeleton, ring: Ring| {
            fault(old, new, &edge_of(&[ring]), 1.0, &[[0.5, 0.5]])
        };
        let round = Some(Fault::CornerInCurve);
        assert_eq!(check(&old, &new, foot(1.2, 0.4)), round);
        // One edge has a corner there, or both.
        assert_eq!(check(&old, &new, foot(1.2, 0.0)), None);
        assert_eq!(check(&old, &new, foot(0.0, 0.4)), None);
        assert_eq!(check(&old, &new, foot(0.0, 0.0)), None);
        // One way is short: the arrow of a bold "›" is little more than its
        // point.
        let from = |high: f64, s: &Skeleton| {
            let mut s = s.clone();
            s.branches[0].points[0][1] = high;
            s
        };
        let short = |high: f64| check(&from(high, &old), &from(high, &new), foot(1.2, 0.4));
        assert_eq!(short(0.5 + 1.4), round);
        assert_eq!(short(0.5 + 1.2), None);
        // The curve ends in a corner of the edge: its last third is missing.
        let mut cut_off = foot(1.2, 0.4);
        cut_off.retain(|p| !(p[1] < 0.15 && p[0] < 2.0));
        assert_eq!(check(&old, &new, cut_off), None);
        // The old line passes the corner `by` away.
        let passes = |by: f64| {
            let cut = by * std::f64::consts::SQRT_2;
            line(&[[0.5, 9.5], [0.5, 0.5 + cut], [0.5 + cut, 0.5], [5.5, 0.5]])
        };
        assert_eq!(check(&passes(0.16), &new, foot(1.2, 0.4)), round);
        assert_eq!(check(&passes(0.14), &new, foot(1.2, 0.4)), None);
        // The inner edge goes round by `deg` of the 90 degrees. It gets to
        // the arm in a corner far off.
        let partly = |deg: f64| {
            let mut ring = foot(1.2, 0.0);
            ring.retain(|p| *p != [1.0, 1.0]);
            // Down the stem, a small curve, and on to the arm at 2,1.
            let mut curve = vec![[0.0, 0.0]];
            for k in 1..=3 {
                let (sin, cos) = (deg * f64::from(k) / 4.0).to_radians().sin_cos();
                let [x, y] = curve[curve.len() - 1];
                curve.push([x + 0.05 * sin, y - 0.05 * cos]);
            }
            let [x, y] = curve[3];
            let high = 1.0 - y + (1.0 - x) / deg.to_radians().tan();
            let curve = curve.iter().map(|[x, y]| [1.0 + x, high + y]);
            let top = ring.pop().expect("the top of the stem");
            ring.push([2.0, 1.0]);
            ring.extend(curve.rev());
            ring.push(top);
            ring
        };
        assert_eq!(check(&old, &new, partly(56.0)), round);
        assert_eq!(check(&old, &new, partly(53.0)), None);
        // The inner edge goes round so slowly that much of it is far away.
        assert_eq!(check(&old, &new, foot(1.2, 1.2)), round);
        assert_eq!(check(&old, &new, foot(1.2, 1.3)), None);
        // The line goes round as well.
        assert_eq!(check(&old, &old, foot(1.2, 0.4)), None);
        // The old line has the corner too.
        assert_eq!(check(&new, &new, foot(1.2, 0.4)), None);
    }

    #[test]
    fn neither_size_nor_direction_of_a_letter_matters() {
        let plate = vec![[-2.0, -2.0], [12.0, -2.0], [12.0, 12.0], [-2.0, 12.0]];
        let step = [
            line(&[[0.0, 0.0], [9.0, 0.0]]),
            line(&[[0.0, 0.0], [5.0, 0.0], [5.0, 0.3], [9.0, 0.3]]),
        ];
        let leg = [round_tip(), bent(0.5, 2.5)];
        let corner = [
            line(&[[0.5, 9.5], [0.5, 1.0], [1.0, 0.5], [5.5, 0.5]]),
            line(&[[0.5, 9.5], [0.5, 0.5], [5.5, 0.5]]),
        ];
        for ([old, new], ring, end, found) in [
            (step, plate.clone(), [0.0, 0.0], Fault::Hook),
            (leg, plate, [0.5, 10.4], Fault::BentLeg),
            (corner, foot(1.2, 0.4), [0.5, 0.5], Fault::CornerInCurve),
        ] {
            for (by, side, deg) in [
                (1e-3, 1.0, 0.0),
                (1.0, 1.0, 0.0),
                (1e2, 1.0, 0.0),
                (1.0, -1.0, 0.0),
                (1.0, 1.0, 37.0),
                (1.0, 1.0, 90.0),
                (1.0, -1.0, 200.0),
            ] {
                let (sin, cos) = f64::to_radians(deg).sin_cos();
                // Mirrored by a `side` of -1, turned and scaled.
                let put = |p: [f64; 2]| {
                    let x = side * p[0];
                    [by * (x * cos - p[1] * sin), by * (x * sin + p[1] * cos)]
                };
                let place = |s: &Skeleton| {
                    let mut s = s.clone();
                    for p in s.branches.iter_mut().flat_map(|b| &mut b.points) {
                        *p = put(*p);
                    }
                    s
                };
                let edge = edge_of(&[ring.iter().map(|p| put(*p)).collect::<Ring>()]);
                let check = |new| fault(&place(&old), &place(new), &edge, by, &[put(end)]);
                assert_eq!(check(&new), Some(found), "{by} {side} {deg}");
                assert_eq!(check(&old), None, "{found:?} {by} {side} {deg}");
            }
        }
    }

    #[test]
    fn a_good_line_has_no_fault() {
        let bar = |a: [f64; 2], b: [f64; 2]| vec![a, [b[0], a[1]], b, [a[0], b[1]]];
        let l = vec![
            [0.0, 0.0],
            [6.0, 0.0],
            [6.0, 1.0],
            [1.0, 1.0],
            [1.0, 9.0],
            [0.0, 9.0],
        ];
        let n = outline(
            "M0,0 L1,0 L1,5 C1,6.7 1.7,7 3,7 C4.5,7 5,6.7 5,5 L5,0 L6,0 L6,5 C6,7 5,8 3,8 \
             C1.8,8 1.3,7.6 1,7 L1,8 L0,8 Z",
        );
        let v = vec![
            [2.5, 0.0],
            [3.5, 0.0],
            [6.0, 9.0],
            [5.0, 9.0],
            [3.0, 1.8],
            [1.0, 9.0],
            [0.0, 9.0],
        ];
        for (name, rings) in [
            ("bar", vec![bar([0.0, 0.0], [10.0, 1.0])]),
            ("dot", vec![bar([0.0, 0.0], [1.0, 1.0])]),
            ("L", vec![l]),
            ("n", vec![n]),
            ("V", vec![v]),
            ("O", vec![circle(4.0, 60, 1.0), circle(3.0, 60, -1.0)]),
        ] {
            for deg in [0.0, 12.0, 45.0] {
                let rings: Vec<Ring> = rings.iter().map(|r| turned(r, deg)).collect();
                let (s, rings, w) = letter(rings);
                assert!(redraw(&s, &rings, w).is_some(), "{name} {deg}");
            }
        }
    }

    /// The pieces of the shape all `bars` cover together, as text unites
    /// the contours of a letter.
    fn united(bars: &[Ring]) -> Vec<Vec<Ring>> {
        let mut options = OverlayOptions::<f64, i64>::default();
        options.min_output_area = 1e-4;
        let none: &[Ring] = &[];
        FloatOverlay::<[f64; 2], i64>::from_subj_and_clip_custom(
            bars,
            none,
            options,
            Solver::default(),
        )
        .overlay(OverlayRule::Subject, FillRule::NonZero)
    }

    /// Bars of a letter 10 high: where they begin, how long, how they lie
    /// (degrees) and how thick.
    fn bars() -> impl Strategy<Value = Vec<Ring>> {
        let bar = (
            (0.0..8.0, 0.0..10.0),
            2.0..10.0,
            prop_oneof![Just(0.0), Just(90.0), 0.0..180.0],
            0.4..2.0,
        );
        let ring = |((x, y), long, deg, t): ((f64, f64), f64, f64, f64)| -> Ring {
            let (sin, cos) = f64::to_radians(deg).sin_cos();
            [[0.0, 0.0], [long, 0.0], [long, t], [0.0, t]]
                .map(|[a, b]| [x + a * cos - b * sin, y + a * sin + b * cos])
                .to_vec()
        };
        proptest::collection::vec(bar.prop_map(ring), 2..=5)
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 70,
            rng_seed: proptest::test_runner::RngSeed::Fixed(0x5eed_f1a7_c4af_7016),
            failure_persistence: None,
            ..ProptestConfig::default()
        })]

        #[test]
        fn random_bars_give_no_line_outside(bars in bars()) {
            let mut checked = false;
            for rings in united(&bars) {
                let (area, around) = rings.iter().fold((0.0, 0.0), |(area, around), r| {
                    r.iter().zip(r.iter().cycle().skip(1)).fold((area, around), |(a, l), (p, q)| {
                        (a + (p[0] * q[1] - q[0] * p[1]) / 2.0, l + (q[0] - p[0]).hypot(q[1] - p[1]))
                    })
                });
                let w = 2.0 * f64::abs(area) / around;
                let options = SkeletonOptions {
                    extend_ends: false,
                    pen: true,
                    pixels_per_width: 32.0,
                    ..SkeletonOptions::new(1.5 * w)
                };
                // Bars side by side can be too wide for a centre line.
                let Ok(old) = skeleton(&rings, &options) else { continue };
                let Some(new) = redraw(&old, &rings, w) else { continue };
                let edges = Edges::of(&rings, w);
                let point = |p: &[f64; 2]| Point::new(p[0], p[1]);
                let least = |s: &Skeleton| {
                    s.branches
                        .iter()
                        .flat_map(|b| b.points.windows(2))
                        .flat_map(|p| {
                            let (a, b) = (point(&p[0]), point(&p[1]));
                            (0..=40).map(move |k| a.lerp(b, f64::from(k) / 40.0))
                        })
                        .map(|p| edges.depth(p))
                        .fold(0.0, f64::min)
                };
                prop_assert!(least(&new) >= least(&old) - 0.035 * w, "{old:?} {new:?}");
                checked = true;
            }
            // Bars without a new line are drawn anew, and too many of them
            // fail the test: it would check nothing then.
            prop_assume!(checked);
        }
    }
}
