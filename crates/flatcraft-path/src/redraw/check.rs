//! The safety net: whether a line drawn again is worse than the old one.
//!
//! Every fault is measured against the old line. A rough letter has hooks
//! and leaves its outline in its skeleton already, and that is no reason to
//! keep the old line.
//!
//! The limits were set on the letters of about 580 fonts and weights: each
//! lies where the lines that look wrong begin.

use kurbo::{Point, Vec2};

use super::{MAX_SAMPLES, STEP};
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
}

/// The first fault of `new`, the line `old` of a letter drawn again.
/// `edge` are the edges of the letter, `w` its mean stroke width and `ends`
/// the points the new line goes to on purpose.
pub(crate) fn fault(
    old: &Skeleton,
    new: &Skeleton,
    edge: &SegmentGrid,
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
    if leaves(&old_line, &new_line, edge, w) {
        return Some(Fault::Outside);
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
            let turn = (b - a).cross(c - b).atan2((b - a).dot(c - b)).to_degrees();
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

    fn edge_of(rings: &[Ring]) -> SegmentGrid {
        Edges::of(rings, 1.0).grid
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

    #[test]
    fn the_size_of_a_letter_does_not_matter() {
        let old = line(&[[0.0, 0.0], [9.0, 0.0]]);
        let new = line(&[[0.0, 0.0], [5.0, 0.0], [5.0, 0.3], [9.0, 0.3]]);
        let plate = [[-9.0, -9.0], [19.0, -9.0], [19.0, 9.0], [-9.0, 9.0]];
        for by in [1e-3, 1.0, 1e3] {
            let grow = |s: &Skeleton| {
                let mut s = s.clone();
                for p in s.branches.iter_mut().flat_map(|b| &mut b.points) {
                    *p = p.map(|v| v * by);
                }
                s
            };
            let ring: Ring = plate.iter().map(|p| [p[0] * by, p[1] * by]).collect();
            let edge = edge_of(&[ring]);
            let check = |new: &Skeleton| fault(&grow(&old), &grow(new), &edge, by, &[]);
            assert_eq!(check(&new), Some(Fault::Hook), "{by}");
            assert_eq!(check(&old), None, "{by}");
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
            }
        }
    }
}
