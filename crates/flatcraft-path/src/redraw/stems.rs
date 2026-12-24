//! Stems known from their flat end.
//!
//! An arch or a bowl takes one side of a stem away: beside it the skeleton
//! has a straight edge on one side only and no middle can be read. The
//! flat end of the stem tells how wide it is, and with the side that is
//! left that gives its middle.

use kurbo::Point;

use super::{Edges, Line, turn};

/// The skeleton of a stem known from its flat end lies at most this many
/// `w` beside its middle.
const BESIDE: f64 = 0.35;

/// The sides of a stem at its flat end are at most this far from parallel,
/// degrees...
const STEM_DEG: f64 = 3.0;

/// ...and turn at least this far from the cap, degrees.
const CAP_DEG: f64 = 50.0;

/// Such a stem is this many `w` wide...
const STEM_WIDTH: [f64; 2] = [0.4, 1.8];

/// ...and its long side at least this many times as long as it is wide.
const STEM_LONG: f64 = 2.0;

/// Halfway along its long side its middle still lies this many times its
/// width inside the letter. Else its end is a serif, higher than the bar it
/// stands on.
const STEM_DEEP: f64 = 0.2;

impl Edges {
    /// When the edge `cap` is the flat end of a stem, the longer one of the
    /// two edges that go back from it is the side of the stem.
    pub(super) fn find_stem(&mut self, cap: usize, w: f64) {
        let [before, after] = self.beside[cap];
        let edge = |e: usize| self.ends[e].1 - self.ends[e].0;
        let (u, v, c) = (edge(before), edge(after), edge(cap));
        let long = if u.hypot() > v.hypot() { before } else { after };
        // Both go back from the cap, side by side.
        let back = turn(u, -v) < STEM_DEG.to_radians()
            && turn(u, c) > CAP_DEG.to_radians()
            && turn(c, v) > CAP_DEG.to_radians()
            && u.cross(c) * c.cross(v) > 0.0;
        let side = edge(long);
        let width = c.cross(side.normalize()).abs();
        // The gap between two strokes looks the same, but lies outside.
        let (a, b) = self.ends[cap];
        let out = if long == before { side } else { -side };
        let inside = a.midpoint(b) - out.normalize() * (width / 2.0);
        let halfway = a.midpoint(b) - out / 2.0;
        if back
            && !self.curved[long]
            && (STEM_WIDTH[0] * w..STEM_WIDTH[1] * w).contains(&width)
            && side.hypot() > STEM_LONG * width
            && self.depth(inside) > 0.0
            && self.depth(halfway) > STEM_DEEP * width
        {
            self.stem[long] = Some(width);
        }
    }

    /// The other side of the stem whose long side `e` lies on `line`, when
    /// `p` lies near its middle.
    pub(super) fn other_side(&self, e: usize, line: &Line, p: Point, w: f64) -> Option<Line> {
        let width = self.stem[e]?;
        // It lies where `p` is.
        let n = line.u.turn_90();
        let n = n * if n.dot(p - line.p) < 0.0 {
            -width
        } else {
            width
        };
        let middle = Line {
            p: line.p + n / 2.0,
            u: line.u,
        };
        (middle.foot(p).distance(p) <= BESIDE * w).then_some(Line {
            p: line.p + n,
            u: line.u,
        })
    }
}
