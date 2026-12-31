//! The painted area of a stroke.
//!
//! kurbo makes the outline of a stroke from the two lines beside it. That is
//! right as long as the line turns wider than the stroke reaches to its side.
//! Where it turns tighter (a small dot, a hairpin, a jittery line with a wide
//! pen) the line beside it runs backwards, is counted against the paint and
//! leaves holes in it. Such a subpath is painted here instead, from the
//! definition: everything that lies square beside the line, and the joins and
//! ends. No part of it is ever counted against another one.

use i_overlay::core::fill_rule::FillRule as OverlayFill;
use kurbo::{
    BezPath, Cap, CubicBez, Join, ParamCurve as _, ParamCurveDeriv as _, ParamCurveNearest as _,
    PathEl, Point, QuadBez, Stroke, StrokeOpts,
};

use super::{Contour, Subpath, boolean, contours, subpaths};

type P = [f64; 2];

/// How many pieces of a line are painted at once. A jittery line with a wide
/// pen lies over itself many times, and the work grows with every crossing:
/// short runs are united first, then two and two, so what is painted over is
/// gone before it is crossed again.
const RUN: usize = 24;

/// How often a curve is halved at most.
const DEEPEST: usize = 16;

/// A piece this short has no way, only rounding: a curve can end with one.
const NO_LENGTH_MM: f64 = 1e-9;

/// How far kurbo's round joins and ends are from a circle, in radii.
const KURBO_ARC: f64 = 3e-4;

/// The area of the stroke along `path`, whose meeting ends are closed. The
/// contours are oriented (outer edges one way, holes the other).
pub(super) fn paint(path: &BezPath, style: &Stroke, tolerance: f64) -> Vec<Contour> {
    let mut parts: Vec<Vec<Contour>> = Vec::new();
    let mut wide = BezPath::new();
    for sub in subpaths(path.iter()) {
        let line = Line::of(&sub, style, tolerance);
        let huge = line.half * KURBO_ARC > tolerance / 2.0;
        if line.pieces.is_empty() {
            // A dot, however its line was written.
            wide.move_to(sub.start);
            wide.line_to(sub.start);
        } else if huge || line.is_tight() {
            line.paint(&mut parts);
        } else {
            wide.extend(sub.elements());
        }
    }
    if !wide.elements().is_empty() {
        let opts = StrokeOpts::default();
        let outline = kurbo::stroke(wide.iter(), style, &opts, tolerance / 4.0);
        parts.push(contours(outline.iter(), tolerance / 4.0));
    }
    unite(parts, tolerance)
}

/// All `parts` in one area, neighbours first.
fn unite(mut parts: Vec<Vec<Contour>>, tolerance: f64) -> Vec<Contour> {
    let union = |a: &[Contour], b: &[Contour]| -> Vec<Contour> {
        let area = boolean(a, b, OverlayFill::NonZero, tolerance);
        area.into_iter().flatten().collect()
    };
    if let [only] = &parts[..] {
        return union(only, &[]);
    }
    while parts.len() > 1 {
        let two = |two: &[Vec<Contour>]| match two {
            [a, b] => union(a, b),
            _ => two.concat(),
        };
        parts = parts.chunks(2).map(two).collect();
    }
    parts.pop().unwrap_or_default()
}

/// One flattened piece of a line, and from each of its ends to the edge of
/// the stroke, on the left in the shoelace sense. Both ways point to the left
/// of the piece, less than a right angle from square to it.
#[derive(Clone)]
struct Piece {
    a: P,
    b: P,
    side_a: P,
    side_b: P,
    /// The corner to the next piece, `None` where the line goes on smoothly
    /// and both have the same side.
    corner: Option<Join>,
}

impl Piece {
    fn length(&self) -> f64 {
        length(sub(self.b, self.a))
    }

    /// Where the ways to the edge cross, on the left (1.0) or right (-1.0).
    fn crossing(&self, s: f64) -> Option<P> {
        crossing(self.a, mul(self.side_a, s), self.b, mul(self.side_b, s))
    }
}

/// A subpath in pieces.
struct Line<'a> {
    pieces: Vec<Piece>,
    closed: bool,
    style: &'a Stroke,
    half: f64,
    /// How far a chord may be from its arc, mm.
    sagitta: f64,
}

impl<'a> Line<'a> {
    fn of(sub: &Subpath, style: &'a Stroke, tolerance: f64) -> Self {
        let half = style.width / 2.0;
        let mut line = Self {
            pieces: Vec::new(),
            closed: sub.closed,
            style,
            half,
            sagitta: tolerance / 4.0,
        };
        let mut from = sub.start;
        for el in &sub.segments {
            line.add(from, *el);
            from = el.end_point().unwrap_or(from);
        }
        if sub.closed {
            line.add(from, PathEl::LineTo(sub.start));
        }
        // Between two segments of the drawing.
        let n = line.pieces.len();
        for i in 0..n {
            let next = (i + 1) % n;
            if line.pieces[i].corner.is_some() && (sub.closed || next > 0) {
                line.smooth(i, next);
            }
        }
        line
    }

    /// Adds the pieces of one segment of the drawing.
    fn add(&mut self, from: Point, el: PathEl) {
        let (first, half) = (self.pieces.len(), self.half);
        let mut a = [from.x, from.y];
        for p in self.divided(from, el) {
            let b = [p.x, p.y];
            if length(sub(b, a)) > NO_LENGTH_MM {
                let side = beside(a, b, half);
                self.pieces.push(Piece {
                    a,
                    b,
                    side_a: side,
                    side_b: side,
                    corner: Some(self.style.join),
                });
                a = b;
            }
        }
        let new = &mut self.pieces[first..];
        for i in 1..new.len() {
            // The side of `new[i]` is still that of its own piece.
            match between(&new[i - 1], &new[i], half) {
                Some(side) => {
                    new[i - 1].side_b = side;
                    new[i].side_a = side;
                    new[i - 1].corner = None;
                }
                // A cusp: the curve turns around in no space.
                None => new[i - 1].corner = Some(Join::Round),
            }
        }
        // The ends are square to the curve, not to its first and last piece.
        // A handle that points back is shorter than the tolerance.
        let points: Vec<P> = match el {
            PathEl::QuadTo(a, b) => vec![[from.x, from.y], [a.x, a.y], [b.x, b.y]],
            PathEl::CurveTo(a, b, c) => {
                vec![[from.x, from.y], [a.x, a.y], [b.x, b.y], [c.x, c.y]]
            }
            _ => return,
        };
        let (start, end) = (points[0], points[points.len() - 1]);
        if let Some(to) = points.iter().find(|p| **p != start)
            && let Some(p) = new.first_mut()
        {
            let side = beside(start, *to, half);
            if dot(side, beside(p.a, p.b, half)) > 0.0 {
                p.side_a = side;
            }
        }
        if let Some(back) = points.iter().rev().find(|p| **p != end)
            && let Some(p) = new.last_mut()
        {
            let side = beside(*back, end, half);
            if dot(side, beside(p.a, p.b, half)) > 0.0 {
                p.side_b = side;
            }
        }
    }

    /// The points of a segment after its first one, so that the pieces between
    /// them are near to it and turn by one step at most: the edge of the stroke
    /// sweeps far where the line hardly moves.
    fn divided(&self, from: Point, el: PathEl) -> Vec<Point> {
        let curve = match el {
            PathEl::QuadTo(a, b) => QuadBez::new(from, a, b).raise(),
            PathEl::CurveTo(a, b, c) => CubicBez::new(from, a, b, c),
            _ => return el.end_point().into_iter().collect(),
        };
        let (off, step, way) = (self.sagitta / 2.0, self.step(), curve.deriv());
        let way = |t: f64| -> P { [way.eval(t).x, way.eval(t).y] };
        let good = |t: f64, u: f64| {
            let (a, b) = (curve.eval(t), curve.eval(u));
            let middle = t.midpoint(u);
            let near = [t.midpoint(middle), middle, middle.midpoint(u)]
                .into_iter()
                .all(|t| {
                    kurbo::Line::new(a, b)
                        .nearest(curve.eval(t), 0.0)
                        .distance_sq
                        <= off * off
                });
            // So short that it does not matter where in it the line turns.
            near && (a.distance(b) <= off / 2.0
                || turn(way(t), way(middle)).abs() + turn(way(middle), way(u)).abs() <= step)
        };
        let mut out = Vec::new();
        // The parts to look at, the next one last.
        let mut parts = vec![(0.0, 1.0, 0)];
        while let Some((t, u, depth)) = parts.pop() {
            if depth == DEEPEST || depth > 1 && good(t, u) {
                out.push(curve.eval(u));
            } else {
                let middle = t.midpoint(u);
                parts.extend([(middle, u, depth + 1), (t, middle, depth + 1)]);
            }
        }
        out
    }

    /// Makes one side of the two at a corner that nobody can see.
    fn smooth(&mut self, i: usize, next: usize) {
        let (n, m) = (self.pieces[i].side_b, self.pieces[next].side_a);
        if turn(n, m).abs() > self.step() {
            return;
        }
        let side = add(n, m);
        let side = mul(side, self.half / length(side));
        let left = |p: &Piece| dot(side, beside(p.a, p.b, self.half)) > 0.0;
        if left(&self.pieces[i]) && left(&self.pieces[next]) {
            self.pieces[i].side_b = side;
            self.pieces[next].side_a = side;
            self.pieces[i].corner = None;
        }
    }

    /// The largest turn of one chord along the edge.
    fn step(&self) -> f64 {
        2.0 * (1.0 - self.sagitta / self.half).clamp(0.0, 1.0).acos()
    }

    /// Whether the line turns tighter somewhere than the stroke reaches.
    fn is_tight(&self) -> bool {
        let n = self.pieces.len();
        (0..n).any(|i| {
            let p = &self.pieces[i];
            if p.crossing(1.0).is_some() || p.crossing(-1.0).is_some() {
                return true;
            }
            let next = (i + 1) % n;
            if p.corner.is_none() || (next == 0 && !self.closed) {
                return false;
            }
            // On the inside of a corner the two bands lie over each other,
            // when both are long enough.
            let q = &self.pieces[next];
            let angle = turn(p.side_b, q.side_a).abs();
            let reach = self.half * angle.min(std::f64::consts::FRAC_PI_2).sin();
            p.length().min(q.length()) < reach
        })
    }

    /// Adds the paint of the line to `parts`, run by run. Two runs share a
    /// piece, so no gap can be between them and every corner is in one.
    fn paint(&self, parts: &mut Vec<Vec<Contour>>) {
        let mut pieces: Vec<Piece> = self.pieces.iter().flat_map(|p| self.finer(p)).collect();
        if self.closed {
            pieces.extend(pieces.first().cloned());
        }
        let last = pieces.len().saturating_sub(1);
        let mut from = 0;
        loop {
            let to = (from + RUN).min(last);
            let ends = (!self.closed && from == 0, !self.closed && to == last);
            parts.push(self.run(&pieces[from..=to], ends));
            if to == last {
                break;
            }
            from = to;
        }
    }

    /// `p` in pieces that turn by one step at most: the edge is an arc, and
    /// the far one of a tight turn is longer than the piece.
    fn finer(&self, p: &Piece) -> Vec<Piece> {
        let angle = turn(p.side_a, p.side_b);
        let n = (angle.abs() / self.step()).ceil().max(1.0);
        let at = |i: f64| add(p.a, mul(sub(p.b, p.a), i / n));
        let side = |i: f64| rotated(p.side_a, angle * i / n);
        let mut out: Vec<Piece> = (0..n as usize)
            .map(|i| i as f64)
            .map(|i| Piece {
                a: at(i),
                b: at(i + 1.0),
                side_a: side(i),
                side_b: side(i + 1.0),
                corner: None,
            })
            .collect();
        if let Some(last) = out.last_mut() {
            (last.b, last.side_b) = (p.b, p.side_b);
            last.corner = p.corner;
        }
        out
    }

    /// The paint of some pieces in a row, with the start and the end of the
    /// line if they are in it.
    ///
    /// The paint of one piece lies between the ways to the edge at its two
    /// ends. In a tight turn these cross, and the paint has the shape of a bow
    /// tie: a near part up to the crossing, and a far part behind it, which
    /// lies the other way around. All near parts together have one edge, since
    /// neighbours share a side, and so have the far parts in a row. Each such
    /// edge goes around paint only one way, so nothing takes paint away.
    fn run(&self, pieces: &[Piece], (start, end): (bool, bool)) -> Vec<Contour> {
        let (Some(first), Some(last)) = (pieces.first(), pieces.last()) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        // The edges on the left and the right, both in the way of the line.
        let mut edges: [Contour; 2] = Default::default();
        for ((edge, s), n) in edges.iter_mut().zip([1.0, -1.0]).zip(0..) {
            let mut far = Far::default();
            for (i, p) in pieces.iter().enumerate() {
                let (a, b) = (add(p.a, mul(p.side_a, s)), add(p.b, mul(p.side_b, s)));
                match p.crossing(s) {
                    Some(at) => {
                        edge.push(at);
                        far.add(a, b, at);
                    }
                    None => {
                        edge.extend([a, b]);
                        out.extend(far.take(n == 0));
                    }
                }
                if let (Some(join), Some(q)) = (p.corner, pieces.get(i + 1)) {
                    out.extend(far.take(n == 0));
                    let angle = turn(p.side_b, q.side_a);
                    // A turn to the left has its outside on the right.
                    if (angle > 0.0) == (s < 0.0) {
                        self.join(edge, p.b, mul(p.side_b, s), mul(q.side_a, s), angle, join);
                    } else {
                        edge.push(p.b);
                    }
                }
            }
            out.extend(far.take(n == 0));
        }
        let [left, mut around] = edges;
        if end {
            self.end(&mut around, last.b, mul(last.side_b, -1.0));
        }
        around.extend(left.into_iter().rev());
        if start {
            self.end(&mut around, first.a, first.side_a);
        }
        out.push(around);
        out
    }

    /// The outside of a corner at `at`, from the edge at `n` to that at `m`.
    fn join(&self, edge: &mut Contour, at: P, n: P, m: P, angle: f64, join: Join) {
        edge.push(add(at, n));
        match join {
            Join::Bevel => {}
            Join::Round => self.arc(edge, at, n, angle),
            Join::Miter => {
                let k = 1.0 + dot(n, m) / (self.half * self.half);
                if 2.0 < k * self.style.miter_limit * self.style.miter_limit {
                    edge.push(add(at, mul(add(n, m), 1.0 / k)));
                }
            }
        }
        edge.push(add(at, m));
    }

    /// The end of the line at `at`, from the edge at `side` around to the
    /// other one.
    fn end(&self, edge: &mut Contour, at: P, side: P) {
        edge.push(add(at, side));
        let ahead = [-side[1], side[0]];
        match self.style.end_cap {
            Cap::Butt => {}
            Cap::Round => self.arc(edge, at, side, std::f64::consts::PI),
            Cap::Square => {
                edge.push(add(at, add(side, ahead)));
                edge.push(add(at, sub(ahead, side)));
            }
        }
        edge.push(sub(at, side));
    }

    /// The points between the ends of an arc around `at`.
    fn arc(&self, edge: &mut Contour, at: P, from: P, angle: f64) {
        let n = (angle.abs() / self.step()).ceil().max(1.0);
        let points = (1..n as usize).map(|i| rotated(from, angle * i as f64 / n));
        edge.extend(points.map(|side| add(at, side)));
    }
}

/// The far parts of a tight turn in a row.
#[derive(Default)]
struct Far {
    edge: Contour,
    crossings: Contour,
}

impl Far {
    fn add(&mut self, a: P, b: P, crossing: P) {
        if self.edge.is_empty() {
            self.edge.push(a);
        }
        self.edge.push(b);
        self.crossings.push(crossing);
    }

    /// Their contour, counter-clockwise in the shoelace sense.
    fn take(&mut self, left: bool) -> Option<Contour> {
        let mut out = std::mem::take(&mut self.edge);
        out.extend(std::mem::take(&mut self.crossings).into_iter().rev());
        if !left {
            out.reverse();
        }
        (!out.is_empty()).then_some(out)
    }
}

/// From the point between two pieces of one curve to the edge, square to the
/// curve: exact on a circle. `None` in a cusp, where the curve turns back.
fn between(before: &Piece, after: &Piece, half: f64) -> Option<P> {
    let (n, m) = (beside(before.a, before.b, half), after.side_a);
    if dot(n, m) <= 0.0 {
        return None;
    }
    // The shorter piece is nearer to the way of the curve at the point.
    let side = add(mul(n, after.length()), mul(m, before.length()));
    Some(mul(side, half / length(side)))
}

/// From the line from `a` to `b` to its edge, `half` to the left in the
/// shoelace sense. The points are never the same.
fn beside(a: P, b: P, half: f64) -> P {
    let d = sub(b, a);
    let len = length(d);
    [-d[1] * half / len, d[0] * half / len]
}

/// Where the way `n` from `a` and the way `m` from `b` cross, `None` if they do
/// not.
fn crossing(a: P, n: P, b: P, m: P) -> Option<P> {
    let to = sub(b, a);
    let turn = cross(n, m);
    let (u, v) = (cross(to, m) / turn, cross(to, n) / turn);
    // Side by side they give no number, and that is in no range.
    let inside = (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v);
    inside.then(|| add(a, mul(n, u)))
}

fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
}

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}

fn mul(a: P, by: f64) -> P {
    [a[0] * by, a[1] * by]
}

fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn cross(a: P, b: P) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn length(a: P) -> f64 {
    a[0].hypot(a[1])
}

/// The angle from `a` to `b`, half a turn to each side at most.
fn turn(a: P, b: P) -> f64 {
    cross(a, b).atan2(dot(a, b))
}

fn rotated(a: P, angle: f64) -> P {
    let (sin, cos) = angle.sin_cos();
    [a[0] * cos - a[1] * sin, a[0] * sin + a[1] * cos]
}
