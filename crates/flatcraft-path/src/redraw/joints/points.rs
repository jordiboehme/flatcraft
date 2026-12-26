//! Where the strokes of a meeting have their point.
//!
//! The point lies where the middles of the strokes cross, but far enough
//! inside the letter and within reach of every stroke.

use kurbo::{Point, Vec2};

use super::{Line, MEETS, Net, REACH, SHARP_REACH, crossing, turn};
use crate::redraw::SAME_DEG;

/// A corner moved back into a tip lies at most this many `w` beside the
/// strokes that lean over to it. A good one of Hoefler Text lies 0.94 beside.
const LEANS: f64 = 1.0;

/// Two strokes whose directions differ by less than this at their point make
/// it a sharp one, degrees (the "Z", not the "L").
const SHARP_DEG: f64 = 80.0;

/// A flat tip up to this many `w` wide is a point.
const FLAT: f64 = 1.3;

/// Up to this many `w` it still is one when the tip is one straight edge...
const FLAT_WIDER: f64 = 1.6;

/// ...and the point lies at most this many `w` back from where the strokes
/// cross. In a narrow letter it would lie so far back that both strokes
/// lean visibly.
const FLAT_BACK: f64 = 1.5;

/// A point lies at least this many `w` inside the letter...
const INSIDE: f64 = 0.35;

/// ...or this share of the width of its thinnest stroke, where that is
/// less: no place in a hairline is deeper than half its width.
const INSIDE_THIN: f64 = 0.45;

/// A corner that goes beyond its limits by at most this factor is one when
/// an equal corner of the letter is: the shoulders of an "M" look the same.
const NEARLY: f64 = 1.3;

/// Corners are equal when their strokes turn alike, to this many degrees.
const EQUAL_DEG: f64 = 3.0;

/// Where two strokes that follow each other can have a corner.
pub(super) struct Corner {
    pub at: Point,
    /// How far it goes to its limits: above 1 beyond them.
    strain: f64,
    /// The angle between its strokes, radians.
    turn: f64,
}

impl Corner {
    /// Whether it is a corner, alone or because an equal one of `all` is.
    pub fn holds(&self, all: &[Self]) -> bool {
        let equal = |o: &Self| (self.turn - o.turn).abs() <= EQUAL_DEG.to_radians();
        self.strain <= 1.0
            || self.strain <= NEARLY && all.iter().any(|o| o.strain <= 1.0 && equal(o))
    }
}

impl Net<'_> {
    /// How badly the stroke at `side` misses the point `at` of `sides`:
    /// more than 1 when it is more than [`MEETS`] times `w` beside its line
    /// or beyond its reach, or when the point lies behind the whole piece.
    pub(super) fn misses(&self, side: usize, sides: &[usize], at: Point) -> f64 {
        // It runs through: the point is put on its line.
        if self.linked[side].is_some() {
            return 0.0;
        }
        let line = self.straight(side).line;
        let out = self.out(side, &line);
        let end = line.foot(self.pieces[side / 2].ends[side % 2]);
        let other = line.foot(self.pieces[side / 2].ends[1 - side % 2]);
        if (at - other).dot(out) <= 0.0 {
            return f64::INFINITY;
        }
        let sharp = sides.iter().any(|o| self.sharp(side, *o));
        let reach = if sharp { SHARP_REACH } else { REACH };
        let far = end.distance(line.foot(at)) / (reach * self.w);
        let beside = line.foot(at).distance(at) / (MEETS * self.w);
        far.max(beside)
    }

    /// Whether the strokes at the sides `a` and `b` make a sharp point.
    pub(super) fn sharp(&self, a: usize, b: usize) -> bool {
        let out = |side: usize| self.out(side, &self.straight(side).line);
        a != b && turn(out(a), out(b)) < SHARP_DEG.to_radians()
    }

    /// The corner between the sides `a` and `b` of pieces that follow each
    /// other, when there can be one.
    pub(super) fn corner(&self, a: usize, b: usize) -> Option<Corner> {
        let sides = [a, b];
        let (l, m) = (self.straight(a).line, self.straight(b).line);
        let (out_a, out_b) = (self.out(a, &l), self.out(b, &m));
        let cross = crossing(&l, &m)?;
        let mut flat = FLAT * self.w;
        if self.sharp(a, b) {
            // The end of an upright stem is wide itself.
            for side in sides {
                if self.straight(side).fixed {
                    flat += self.straight(side).width / 2.0;
                }
            }
        }
        let far = sides.map(|s| self.misses(s, &sides, cross));
        let far = far[0].max(far[1]);
        if far > NEARLY {
            return None;
        }
        let at = self.point_of(&sides, None)?;
        // Pulled back along a leg that is nearly upright, it can end far
        // beside the other one: that leg would lie along its own edge.
        if [l, m]
            .iter()
            .any(|line| line.foot(at).distance(at) > LEANS * self.w)
        {
            return None;
        }
        // The edges on the outer side of the turn reach the corner, or end
        // at its flat tip. A curve between them is longer than that.
        let outer = usize::from(out_a.cross(-out_b) > 0.0);
        let mut tip: Option<(f64, Point, Point)> = None;
        for e in self.beside(a, outer) {
            for f in self.beside(b, outer) {
                let (p, q) = (self.edge_end(e, out_a), self.edge_end(f, out_b));
                // Beside a slight kink the outer edge can run straight on.
                let wide = if e == f { 0.0 } else { p.distance(q) };
                if tip.is_none_or(|(w, ..)| wide < w) {
                    tip = Some((wide, p, q));
                }
            }
        }
        let (wide, p, q) = tip?;
        let one_edge = |e: &(Point, Point)| *e == (p, q) || *e == (q, p);
        if at.distance(cross) <= FLAT_BACK * self.w && self.edges.ends.iter().any(one_edge) {
            flat = flat.max(FLAT_WIDER * self.w);
        }
        Some(Corner {
            at,
            strain: far.max(wide / flat),
            turn: turn(out_a, out_b),
        })
    }

    /// The edges on the left (0) or right (1) of the piece of `side`: that
    /// of the whole run, and that of its end there. They differ where the
    /// edge has a slight kink.
    fn beside(&self, side: usize, right: usize) -> [usize; 2] {
        let run = &self.pieces[side / 2].run;
        [run.edges[right], run.end_edges[side % 2][right]]
    }

    /// The end of the edge `e` that lies further in the direction `out`.
    fn edge_end(&self, e: usize, out: Vec2) -> Point {
        let (p, q) = self.edges.ends[e];
        if (q - p).dot(out) > 0.0 { q } else { p }
    }

    /// The point where the strokes at `sides` meet: on the stroke that runs
    /// through, else on an upright or level one, else where they cross.
    /// Strokes that only end here meet far enough inside the letter.
    /// `junction` is where the skeleton has it.
    pub(super) fn point_of(&self, sides: &[usize], junction: Option<Point>) -> Option<Point> {
        let index = |side: usize| self.pieces[side / 2].straight;
        let through = |side: usize| sides.iter().filter(|s| index(**s) == index(side)).count() > 1;
        // The stroke whose line the point must not leave.
        let mut base: Option<usize> = None;
        for &side in sides {
            let rank = |s: usize| (through(s), self.straight(s).fixed, self.straight(s).length);
            if (through(side) || self.straight(side).fixed)
                && base.is_none_or(|b| {
                    let (r, q) = (rank(side), rank(b));
                    (r.0, r.1)
                        .cmp(&(q.0, q.1))
                        .then(r.2.total_cmp(&q.2))
                        .is_gt()
                })
            {
                base = Some(side);
            }
        }
        let Some(base) = base else {
            let lines: Vec<Line> = sides.iter().map(|s| self.straight(*s).line).collect();
            let at = match (&lines[..], junction) {
                ([line], Some(j)) => return Some(line.foot(j)),
                ([l, m], _) => crossing(l, m)?,
                _ => nearest_to_all(&lines)?,
            };
            let out: Vec2 = sides
                .iter()
                .zip(&lines)
                .fold(Vec2::ZERO, |sum, (s, l)| sum + self.out(*s, l));
            return self.pulled(at, -out, sides);
        };
        let line = self.straight(base).line;
        // Another stroke that runs through decides where on it.
        let others: Vec<usize> = sides
            .iter()
            .copied()
            .filter(|s| index(*s) != index(base))
            .collect();
        let crosses = |only_through: bool| -> Vec<Point> {
            others
                .iter()
                .filter(|s| !only_through || through(**s))
                .filter_map(|s| crossing(&line, &self.straight(*s).line))
                .collect()
        };
        let mut found = crosses(true);
        if found.is_empty() {
            found = crosses(false);
        }
        let at = if found.is_empty() {
            line.foot(junction?)
        } else {
            let sum = found.iter().fold(Vec2::ZERO, |sum, q| sum + (*q - line.p));
            line.foot(line.p + sum / found.len() as f64)
        };
        if through(base) || found.is_empty() {
            return Some(at);
        }
        self.pulled(at, -self.out(base, &line), sides)
    }

    /// `at`, moved along `back` until it lies far enough inside the letter.
    /// `None` when it never does within reach, or only beyond a gap in
    /// another stroke. A corner that is not sharp stays where it is when
    /// that is inside: `back` leads across the strokes there, not along
    /// them.
    fn pulled(&self, at: Point, back: Vec2, sides: &[usize]) -> Option<Point> {
        let thin = sides
            .iter()
            .map(|s| self.straight(*s).width)
            .fold(f64::INFINITY, f64::min);
        let deep = (INSIDE * self.w).min(INSIDE_THIN * thin);
        let inside = |p: Point| self.edges.depth(p) >= deep;
        if inside(at) {
            return Some(at);
        }
        let mut entered = self.edges.depth(at) >= 0.0;
        let sharp = |n: usize| sides[..n].iter().any(|s| self.sharp(*s, sides[n]));
        if entered && !(1..sides.len()).any(sharp) {
            return Some(at);
        }
        if back.hypot() < 1e-6 {
            return None;
        }
        let back = back.normalize();
        // Out first in steps, then to the exact place.
        let step = self.w / 32.0;
        let (mut near, mut far) = (0.0, step);
        while !inside(at + back * far) {
            let deep = self.edges.depth(at + back * far);
            if entered && deep < 0.0 || far >= SHARP_REACH * self.w {
                return None;
            }
            entered |= deep >= 0.0;
            (near, far) = (far, far + step);
        }
        for _ in 0..40 {
            let mid = (near + far) / 2.0;
            if inside(at + back * mid) {
                far = mid;
            } else {
                near = mid;
            }
        }
        Some(at + back * far)
    }
}

/// The point with the least distance to all `lines` (their squares added).
fn nearest_to_all(lines: &[Line]) -> Option<Point> {
    let origin = lines.first()?.p;
    // Each line gives the part of a step that goes across it.
    let (mut xx, mut xy, mut yy, mut sum) = (0.0, 0.0, 0.0, Vec2::ZERO);
    for l in lines {
        let n = l.u.turn_90();
        let off = n.dot(l.p - origin);
        xx += n.x * n.x;
        xy += n.x * n.y;
        yy += n.y * n.y;
        sum += n * off;
    }
    let det = xx * yy - xy * xy;
    (det > SAME_DEG.to_radians().sin().powi(2)).then(|| {
        origin
            + Vec2::new(
                (yy * sum.x - xy * sum.y) / det,
                (xx * sum.y - xy * sum.x) / det,
            )
    })
}
