//! The curves of a letter, smoothed.
//!
//! What lies between the straight strokes still follows the pixels of the
//! skeleton. Each such curve is drawn again as the smoothest line that
//! stays near it: near means nearer than the pixels and the dents beside a
//! joint reach, so a rough letter gets a calm line and a tight turn stays
//! tight. A curve goes over into a straight stroke in the direction of the
//! stroke, and real corners stay corners.

use kurbo::{Point, Vec2};

use super::joints::crossing;
use super::{Line, MAX_SAMPLES, Path, SAME_POINT, STEP, turn};
use crate::skeleton::End;

/// Waves shorter than this many `w` go.
const WAVE: f64 = 3.0;

/// The smooth line lies at most this many `w` beside the skeleton.
const NEAR: f64 = 0.1;

/// The weight of a point the line must go through.
const FIXED: f64 = 1e9;

/// How often the line is drawn nearer to where it was too far off.
const ROUNDS: usize = 8;

/// The turn at a corner is read over this many `w` to each side...
const CORNER: f64 = 0.4;

/// ...and is more than this, degrees.
const CORNER_DEG: f64 = 55.0;

/// A curve that meets a straight stroke or another curve at less than this,
/// degrees, goes over into it.
const ON_DEG: f64 = 40.0;

/// The skeleton is bent this many `w` around a junction.
const BENT: f64 = 0.6;

/// A junction moves at most this many `w` onto its curve.
const MOVES: f64 = 0.25;

/// Around a junction a curve is looked at this many `w` far.
const AROUND: f64 = 2.5;

/// Points go where the line without them lies at most this many `w` beside
/// them...
const THIN: f64 = 0.004;

/// ...and turns at most this much at the ones that stay, degrees.
const THIN_DEG: f64 = 7.0;

/// A point of a drawn branch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Dot {
    pub at: Point,
    /// What the way to it from the point before is.
    pub way: Way,
}

/// What lies between two points of a drawn branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Way {
    /// A piece of a curve.
    Curve,
    /// A straight stroke.
    Straight,
    /// The straight way of an arch to the middle of its stem.
    Arch,
}

impl Dot {
    pub fn curve(at: Point) -> Self {
        Self {
            at,
            way: Way::Curve,
        }
    }

    pub fn straight(at: Point) -> Self {
        Self {
            at,
            way: Way::Straight,
        }
    }

    pub fn arch(at: Point) -> Self {
        Self { at, way: Way::Arch }
    }

    /// Whether the way to it is no curve.
    pub fn is_straight(&self) -> bool {
        self.way != Way::Curve
    }
}

/// A drawn branch.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Stroke {
    pub dots: Vec<Dot>,
    pub start: End,
    pub end: End,
}

impl Stroke {
    /// Splits the stroke at its point `at`, the junction `j`: the part
    /// behind it.
    pub fn split(&mut self, at: usize, j: usize) -> Self {
        let dots = self.dots.split_off(at);
        self.dots.push(dots[0]);
        let end = std::mem::replace(&mut self.end, End::Junction(j));
        Self {
            dots,
            start: End::Junction(j),
            end,
        }
    }

    /// Lets the loop begin and end at its point `at`, the junction `j`.
    pub fn begin_at(&mut self, at: usize, j: usize) {
        // The way back to the first point belongs to the last one.
        if let Some(last) = self.dots.pop() {
            self.dots[0].way = last.way;
        }
        self.dots.rotate_left(at);
        self.dots.push(self.dots[0]);
        (self.start, self.end) = (End::Junction(j), End::Junction(j));
    }

    /// Goes on with `next`: this stroke ends where `next` begins or ends,
    /// at the junction `j`.
    pub fn join(self, next: &Self, j: usize) -> Self {
        let here = End::Junction(j);
        let (mut dots, start) = if self.end == here {
            (self.dots, self.start)
        } else {
            (self.seen_from(false), self.end)
        };
        let (more, end) = if next.start == here {
            (next.seen_from(true), next.end)
        } else {
            (next.seen_from(false), next.start)
        };
        dots.extend(&more[1..]);
        Self { dots, start, end }
    }

    /// The points from one end, `true` for the start.
    pub fn seen_from(&self, start: bool) -> Vec<Dot> {
        if start {
            return self.dots.clone();
        }
        let mut dots: Vec<Dot> = self.dots.iter().rev().copied().collect();
        // A way belongs to its later point.
        for k in (1..dots.len()).rev() {
            dots[k].way = dots[k - 1].way;
        }
        dots
    }
}

/// One curve and how it begins and ends.
struct Curve {
    points: Vec<Point>,
    /// The directions in which it must begin and end, where it goes over
    /// into something else.
    begins: Option<Vec2>,
    ends: Option<Vec2>,
}

/// Smooths the curves of `strokes`. A junction only curves meet at moves
/// with them.
pub(super) fn smooth(strokes: &mut [Stroke], junctions: &mut [Point], w: f64) {
    let mut directions: Vec<[Option<Vec2>; 2]> = vec![[None; 2]; strokes.len()];
    for (j, junction) in junctions.iter_mut().enumerate() {
        through(strokes, j, junction, &mut directions, w);
    }
    for (s, d) in strokes.iter_mut().zip(directions) {
        smooth_stroke(s, d, w);
    }
}

/// The curves that run on through the junction `j` get one direction there,
/// and the junction lies on them.
fn through(
    strokes: &mut [Stroke],
    j: usize,
    junction: &mut Point,
    directions: &mut [[Option<Vec2>; 2]],
    w: f64,
) {
    // The strokes that leave it, as points from it on.
    let mut arms: Vec<(usize, bool, Vec<Dot>)> = Vec::new();
    for (n, s) in strokes.iter().enumerate() {
        for (start, end) in [(true, s.start), (false, s.end)] {
            if end == End::Junction(j) && s.dots.len() > 1 {
                arms.push((n, start, s.seen_from(start)));
            }
        }
    }
    let straight = |a: &(usize, bool, Vec<Dot>)| a.2[1].is_straight();
    let heads: Vec<Vec2> = arms
        .iter()
        .map(|a| {
            if straight(a) {
                (a.2[1].at - a.2[0].at).normalize()
            } else {
                let path = Path::through(curve_from(&a.2));
                let far = path.length().min(2.0 * BENT * w);
                (path.point(far) - path.point(far / 2.0)).normalize()
            }
        })
        .collect();
    // It can move with a curve: everywhere, or along the straight stroke that
    // is there too.
    let along = arms.iter().position(straight).map(|k| heads[k]);
    let mut free: Vec<usize> = (0..arms.len()).collect();
    let mut first = true;
    loop {
        let mut best: Option<(f64, usize, usize)> = None;
        for (n, &a) in free.iter().enumerate() {
            for &b in &free[..n] {
                let t = turn(heads[a], -heads[b]);
                if t < ON_DEG.to_radians() && best.is_none_or(|(s, ..)| t < s) {
                    best = Some((t, a, b));
                }
            }
        }
        let Some((_, a, b)) = best else { return };
        free.retain(|k| *k != a && *k != b);
        let set = |k: usize, u: Vec2, directions: &mut [[Option<Vec2>; 2]]| {
            directions[arms[k].0][usize::from(!arms[k].1)] = Some(u);
        };
        match (straight(&arms[a]), straight(&arms[b])) {
            (true, true) => {}
            (true, false) | (false, true) => {
                let (line, curve) = if straight(&arms[a]) { (a, b) } else { (b, a) };
                // Between two straight strokes, like the tail of a "Y", it
                // goes over into neither.
                let near = |k: &usize| {
                    straight(&arms[*k]) && turn(heads[*k], -heads[curve]) < ON_DEG.to_radians()
                };
                if (0..arms.len()).filter(near).count() == 1 {
                    set(curve, -heads[line], directions);
                }
            }
            (false, false) => {
                let moves = first.then_some(along);
                let Some((at, u)) = crossing_curve(&arms[a].2, &arms[b].2, moves, w) else {
                    continue;
                };
                // `u` leads from `a` to `b`.
                set(a, -u, directions);
                set(b, u, directions);
                if moves.is_some() {
                    *junction = at;
                    for (n, start, _) in &arms {
                        let dots = &mut strokes[*n].dots;
                        let k = if *start { 0 } else { dots.len() - 1 };
                        dots[k].at = at;
                    }
                }
            }
        }
        first = false;
    }
}

/// The points of the curve `dots` begins with.
fn curve_from(dots: &[Dot]) -> Vec<Point> {
    let n = dots[1..].iter().take_while(|d| !d.is_straight()).count();
    dots[..=n].iter().map(|d| d.at).collect()
}

/// Where the curve that comes along `a` and goes on along `b`, both given
/// from their junction on, passes the junction, and in which direction. With
/// `moves` the junction goes where the curve is, but only along the stroke
/// `moves` holds, if there is one.
fn crossing_curve(
    a: &[Dot],
    b: &[Dot],
    moves: Option<Option<Vec2>>,
    w: f64,
) -> Option<(Point, Vec2)> {
    let near = |dots: &[Dot]| {
        let path = Path::through(curve_from(dots));
        let far = path.length().min(AROUND * w);
        let steps = (far / (STEP * w)).round().max(4.0);
        (0..=steps as usize)
            .map(|k| path.point(far * (k as f64 / steps)))
            .collect::<Vec<_>>()
    };
    let (a, b) = (near(a), near(b));
    let middle = a.len() - 1;
    let mut points: Vec<Point> = a.iter().rev().chain(&b[1..]).copied().collect();
    let path = Path::through(points.clone());
    let step = path.length() / (points.len() - 1) as f64;
    let mut weights: Vec<f64> = path
        .at
        .iter()
        .map(|at| f64::from(u8::from((at - path.at[middle]).abs() >= BENT * w)))
        .collect();
    let line = |points: &[Point], weights: &[f64]| {
        let line = fit(points, weights, strength(WAVE * w, step), None, None)?;
        let u = line[middle + 1] - line[middle - 1];
        (u.hypot() > 0.0).then(|| (line[middle], u.normalize()))
    };
    let junction = points[middle];
    if let Some(along) = moves {
        let (at, u) = line(&points, &weights)?;
        let at = match along {
            Some(v) => crossing(&Line { p: junction, u: v }, &Line { p: at, u })?,
            None => at,
        };
        if at.distance(junction) <= MOVES * w {
            points[middle] = at;
        }
    }
    weights[middle] = FIXED;
    let (_, u) = line(&points, &weights)?;
    Some((points[middle], u))
}

/// Smooths the curves of one stroke. `directions` are those in which it
/// leaves its two ends.
fn smooth_stroke(s: &mut Stroke, directions: [Option<Vec2>; 2], w: f64) {
    let n = s.dots.len();
    if n < 2 {
        return;
    }
    let mut out: Vec<Dot> = vec![s.dots[0]];
    let mut k = 1;
    while k < n {
        if s.dots[k].is_straight() {
            out.push(s.dots[k]);
            k += 1;
            continue;
        }
        let first = k - 1;
        while k < n && !s.dots[k].is_straight() {
            k += 1;
        }
        let points: Vec<Point> = s.dots[first..k].iter().map(|d| d.at).collect();
        let closed = s.start == End::Loop;
        if closed && first == 0 && k == n {
            let line = smooth_loop(&points, w);
            s.dots = line.into_iter().map(Dot::curve).collect();
            return;
        }
        let way = |a: usize, b: usize| (s.dots[b].at - s.dots[a].at).normalize();
        let before = match first {
            0 if closed => Some(way(n - 2, n - 1)),
            0 => directions[0],
            _ => Some(way(first - 1, first)),
        };
        let after = match k {
            _ if k < n => Some(way(k - 1, k)),
            _ if closed => Some(way(0, 1)),
            _ => directions[1].map(|u| -u),
        };
        let line = smooth_curve(
            &Curve {
                points,
                begins: before,
                ends: after,
            },
            w,
        );
        out.extend(line.into_iter().skip(1).map(Dot::curve));
    }
    s.dots = out;
}

/// `path` at about even steps.
fn even(path: &Path, w: f64) -> Option<Vec<Point>> {
    let total = path.length();
    let steps = (total / (STEP * w)).ceil().max(8.0);
    (total > SAME_POINT * w && steps <= MAX_SAMPLES).then(|| {
        (0..=steps as usize)
            .map(|k| path.point(total * (k as f64 / steps)))
            .collect()
    })
}

/// The corners of a line of even steps: the places where it turns most and
/// more than a curve does.
fn corners(points: &[Point], closed: bool, step: f64, w: f64) -> Vec<usize> {
    let n = points.len();
    let reach = (CORNER * w / step).round().max(1.0) as usize;
    if n <= 2 * reach {
        return Vec::new();
    }
    let turn_at = |k: usize| {
        let at = |k: isize| {
            // The last point of a loop is its first one.
            let m = n as isize - 1;
            points[if closed { k.rem_euclid(m) } else { k } as usize]
        };
        let (k, r) = (k as isize, reach as isize);
        if !closed && (k < r || k + r >= n as isize) {
            return 0.0;
        }
        turn(at(k) - at(k - r), at(k + r) - at(k))
    };
    let turns: Vec<f64> = (0..n).map(turn_at).collect();
    let mut found: Vec<usize> = Vec::new();
    for k in 0..if closed { n - 1 } else { n } {
        let near = k.saturating_sub(reach)..(k + reach + 1).min(n);
        if turns[k] > CORNER_DEG.to_radians()
            && turns[near].iter().all(|t| *t <= turns[k])
            && found.last().is_none_or(|l| k - l > reach)
        {
            found.push(k);
        }
    }
    found
}

/// A curve between two ends, in parts from corner to corner.
fn smooth_curve(curve: &Curve, w: f64) -> Vec<Point> {
    let path = Path::through(curve.points.clone());
    let Some(points) = even(&path, w) else {
        return curve.points.clone();
    };
    let step = path.length() / (points.len() - 1) as f64;
    // Where it begins at an angle to what is before it, that is a corner.
    let reach = ((CORNER * w / step).round().max(1.0) as usize).min(points.len() - 1);
    let on = |u: &Vec2, a: Point, b: Point| turn(*u, b - a) < ON_DEG.to_radians();
    let last = points.len() - 1;
    let begins = curve.begins.filter(|u| on(u, points[0], points[reach]));
    let ends = curve
        .ends
        .filter(|u| on(u, points[last - reach], points[last]));
    let mut cuts = vec![0];
    cuts.extend(corners(&points, false, step, w));
    cuts.push(last);
    let mut out = vec![points[0]];
    for c in cuts.windows(2) {
        let line = smoothest(
            &points[c[0]..=c[1]],
            begins.filter(|_| c[0] == 0),
            ends.filter(|_| c[1] == last),
            step,
            w,
        );
        out.extend(thinned(&line, w).into_iter().skip(1));
    }
    out
}

/// A closed curve: its first point is its last one.
fn smooth_loop(points: &[Point], w: f64) -> Vec<Point> {
    let path = Path::through(points.to_vec());
    let Some(mut even) = even(&path, w) else {
        return points.to_vec();
    };
    let step = path.length() / (even.len() - 1) as f64;
    let n = even.len() - 1;
    if let Some(first) = corners(&even, true, step, w).first() {
        // It begins and ends at a corner.
        even.pop();
        even.rotate_left(*first);
        even.push(even[0]);
        return smooth_curve(
            &Curve {
                points: even,
                begins: None,
                ends: None,
            },
            w,
        );
    }
    // Far enough round that its ends say nothing about the middle.
    let around = ((2.0 * WAVE * w / step).ceil() as usize).min(n);
    let long: Vec<Point> = (0..=n + 2 * around)
        .map(|k| even[(k + n - around % n) % n])
        .collect();
    let line = smoothest(&long, None, None, step, w);
    let mut line = line[around..=around + n].to_vec();
    line[n] = line[0];
    thinned(&line, w)
}

/// The smoothest line near `points`, which lie `step` apart: it begins and
/// ends where they do, in the directions `begins` and `ends`.
fn smoothest(
    points: &[Point],
    begins: Option<Vec2>,
    ends: Option<Vec2>,
    step: f64,
    w: f64,
) -> Vec<Point> {
    let mut weights = vec![1.0; points.len()];
    let last = points.len() - 1;
    (weights[0], weights[last]) = (FIXED, FIXED);
    let strength = strength(WAVE * w, step);
    let mut line = points.to_vec();
    for _ in 0..ROUNDS {
        let Some(next) = fit(points, &weights, strength, begins, ends) else {
            return line;
        };
        line = next;
        let mut good = true;
        for k in 1..last {
            let far = line[k].distance(points[k]) / (NEAR * w);
            if far > 1.0 {
                weights[k] *= 4.0 * far;
                good = false;
            }
        }
        if good {
            break;
        }
    }
    (line[0], line[last]) = (points[0], points[last]);
    line
}

/// How much [`fit`] must smooth so that waves of the length `wave` lose half
/// their height, for points `step` apart.
fn strength(wave: f64, step: f64) -> f64 {
    (wave / (std::f64::consts::TAU * step)).powi(6)
}

/// The line that lies near `points`, each by its weight, and bends as evenly
/// as it can: the sum of the weighted squared distances and `strength` times
/// the squared third differences is the least. Before the first and after
/// the last point it runs on straight in the directions `begins` and `ends`.
/// `None` when the numbers give no line.
fn fit(
    points: &[Point],
    weights: &[f64],
    strength: f64,
    begins: Option<Vec2>,
    ends: Option<Vec2>,
) -> Option<Vec<Point>> {
    let n = points.len();
    let (origin, last) = (points[0], n - 1);
    let step = points
        .windows(2)
        .map(|p| p[0].distance(p[1]))
        .fold(0.0, f64::max);
    // The matrix has three diagonals beside the main one.
    let mut m = vec![[0.0; 4]; n];
    let mut r: Vec<Vec2> = Vec::with_capacity(n);
    for k in 0..n {
        m[k][0] = weights[k];
        r.push((points[k] - origin) * weights[k]);
    }
    let ghosts = 3;
    let from = if begins.is_some() { -ghosts } else { 0 };
    let to = last as isize + if ends.is_some() { ghosts } else { 0 };
    for k in from..=to - 3 {
        let mut known = Vec2::ZERO;
        let mut row: [(Option<usize>, f64); 4] = [(None, 0.0); 4];
        for (i, c) in [-1.0, 3.0, -3.0, 1.0].into_iter().enumerate() {
            let at = k + i as isize;
            if at < 0 {
                let u = begins.unwrap_or_default();
                known += (points[0] - origin + u * (at as f64 * step)) * c;
            } else if at > last as isize {
                let u = ends.unwrap_or_default();
                known += (points[last] - origin + u * ((at - last as isize) as f64 * step)) * c;
            } else {
                row[i] = (Some(at as usize), c);
            }
        }
        for (i, c) in row {
            let Some(i) = i else { continue };
            r[i] -= known * (c * strength);
            for (l, d) in row {
                if let Some(l) = l
                    && l >= i
                {
                    m[i][l - i] += c * d * strength;
                }
            }
        }
    }
    // Solved from the first point to the last and back.
    for k in 0..n {
        let pivot = m[k][0];
        if !(pivot.is_finite() && pivot > 0.0) {
            return None;
        }
        let row = m[k];
        for i in 1..4.min(n - k) {
            let f = row[i] / pivot;
            for l in i..4 {
                m[k + i][l - i] -= f * row[l];
            }
            let known = r[k];
            r[k + i] -= known * f;
        }
    }
    for k in (0..n).rev() {
        let mut sum = r[k];
        for i in 1..4.min(n - k) {
            sum -= r[k + i] * m[k][i];
        }
        r[k] = sum / m[k][0];
    }
    r.iter()
        .all(|p| p.is_finite())
        .then(|| r.into_iter().map(|p| origin + p).collect())
}

/// `line` without the points it does not need.
fn thinned(line: &[Point], w: f64) -> Vec<Point> {
    let mut out = vec![line[0]];
    let mut from = 0;
    while from + 1 < line.len() {
        let a = line[from];
        let first = line[from + 1] - a;
        // Signed, seen from the first point that may go.
        let angle = |p: Point| first.cross(p - a).atan2(first.dot(p - a));
        // The directions from `a` that pass all points so far near enough.
        let (mut low, mut high) = (f64::NEG_INFINITY, f64::INFINITY);
        let mut to = from + 1;
        while to + 1 < line.len() {
            let (p, b) = (line[to], line[to + 1]);
            let reach = (THIN * w / a.distance(p)).min(1.0).asin();
            (low, high) = (low.max(angle(p) - reach), high.min(angle(p) + reach));
            if turn(first, b - p) > THIN_DEG.to_radians() || !(low..=high).contains(&angle(b)) {
                break;
            }
            to += 1;
        }
        out.push(line[to]);
        from = to;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::tests::{again, circle, letter, outline};
    use super::*;
    use crate::redraw::Edges;

    type Ring = Vec<[f64; 2]>;

    /// The lines of a letter drawn again, as text joins them.
    fn lines(rings: Vec<Ring>) -> Vec<Ring> {
        let (s, rings, w) = letter(rings);
        again(&s, &rings, w).joined()
    }

    /// The biggest turn of `line`, degrees; at the join too when it closes.
    fn biggest_turn(line: &[[f64; 2]]) -> f64 {
        let mut line = line.to_vec();
        if line[0] == line[line.len() - 1] {
            line.push(line[1]);
        }
        let to = |a: [f64; 2], b: [f64; 2]| Vec2::new(b[0] - a[0], b[1] - a[1]);
        line.windows(3)
            .map(|p| turn(to(p[0], p[1]), to(p[1], p[2])).to_degrees())
            .fold(0.0, f64::max)
    }

    #[test]
    fn a_rough_circle_becomes_smooth() {
        // A ring 1 wide; each corner of its edges is up to 0.05 off.
        let rough = |r: f64, dir: f64| -> Ring {
            circle(r, 90, dir)
                .iter()
                .enumerate()
                .map(|(k, p)| {
                    let noise = ((k * 7919 + 13) % 101) as f64 / 1010.0 - 0.05;
                    let by = 1.0 + noise / r;
                    [5.0 + (p[0] - 5.0) * by, 5.0 + (p[1] - 5.0) * by]
                })
                .collect()
        };
        let all = lines(vec![rough(4.0, 1.0), rough(3.0, -1.0)]);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].first(), all[0].last());
        assert!(biggest_turn(&all[0]) < 10.0, "{}", biggest_turn(&all[0]));
        for p in &all[0] {
            let d = (p[0] - 5.0).hypot(p[1] - 5.0);
            assert!((d - 3.5).abs() < 0.1, "{d}");
        }
    }

    /// A "J" with strokes `t` thick: a stem that goes over into a half circle.
    fn j(t: f64) -> Ring {
        let (r, k) = (3.0 - t, 0.5523);
        let (o, i) = (3.0 * k, r * k);
        outline(&format!(
            "M6,10 L6,3 C6,{} {},0 3,0 C{},0 0,{} 0,3 L{t},3 \
             C{t},{} {},{t} 3,{t} C{},{t} {x},{} {x},3 L{x},10 Z",
            3.0 - o,
            3.0 + o,
            3.0 - o,
            3.0 - o,
            3.0 - i,
            3.0 - i,
            3.0 + i,
            3.0 - i,
            x = 6.0 - t,
        ))
    }

    #[test]
    fn a_curve_joins_a_stem_without_a_kink() {
        for t in [1.0, 0.6] {
            // Its hook is drawn roughly: every corner up to 0.04 off.
            let mut ring = j(t);
            for (k, p) in ring.iter_mut().enumerate().filter(|(_, p)| p[1] < 2.9) {
                let noise = |k: usize| ((k * 7919 + 13) % 101) as f64 / 1250.0 - 0.04;
                *p = [p[0] + noise(k), p[1] + noise(k + 50)];
            }
            let all = lines(vec![ring]);
            assert_eq!(all.len(), 1, "{t}");
            let turn = biggest_turn(&all[0]);
            assert!(turn < 10.0, "{t}: {turn} {all:?}");
            // And the stem is still there.
            let long = |p: &[[f64; 2]]| (p[1][1] - p[0][1]).abs() > 5.0;
            assert!(all[0].windows(2).any(long), "{t}: {all:?}");
        }
    }

    #[test]
    fn a_corner_between_curves_stays_a_corner() {
        // A drop: round below, its two sides meet in a tip on top.
        let outer = outline("M5,10 C4,7 2,6 2,3 C2,1 3.3,0 5,0 C6.7,0 8,1 8,3 C8,6 6,7 5,10 Z");
        let mut hole = outline(
            "M5,7.2 C4.4,5.6 3,5 3,3 C3,1.6 3.9,1 5,1 C6.1,1 7,1.6 7,3 C7,5 5.6,5.6 5,7.2 Z",
        );
        hole.reverse();
        let all = lines(vec![outer, hole]);
        assert_eq!(all.len(), 1);
        let top = all[0]
            .iter()
            .fold([0.0; 2], |a, p| if p[1] > a[1] { *p } else { a });
        assert!(top[1] > 8.0, "{top:?}");
        // Sharp there, and calm everywhere else.
        assert_eq!(all[0][0], top);
        let turns = all[0].windows(3).filter(|p| biggest_turn(p) > 10.0).count();
        assert_eq!(turns, 0, "{all:?}");
        assert!(biggest_turn(&all[0]) > 40.0);
    }

    #[test]
    fn a_curve_crosses_a_bar_as_one_curve() {
        // A "€" with one bar, the same above and below it.
        let ring = outline(
            "M0,4.5 L2.1,4.5 C2.3,2 4,0 6,0 L6,1 C4.6,1 3.3,2.6 3.1,4.5 L8,4.5 L8,5.5 L3.1,5.5 \
             C3.3,7.4 4.6,9 6,9 L6,10 C4,10 2.3,8 2.1,5.5 L0,5.5 Z",
        );
        let (s, rings, w) = letter(vec![ring]);
        let s = again(&s, &rings, w);
        assert_eq!(s.junctions.len(), 1, "{s:?}");
        let j = s.junctions[0];
        assert!((j[1] - 5.0).abs() < 1e-6, "{j:?}");
        // The two halves of the curve, from the bar on.
        let halves: Vec<Ring> = s
            .branches
            .iter()
            .filter(|b| b.points.len() > 2)
            .map(|b| {
                let mut points = b.points.clone();
                if points[0] != j {
                    points.reverse();
                }
                points
            })
            .collect();
        assert_eq!(halves.len(), 2, "{s:?}");
        let through = [halves[0][1], j, halves[1][1]];
        assert!(biggest_turn(&through) < 8.0, "{through:?}");
        for half in &halves {
            assert!(biggest_turn(half) < 10.0, "{half:?}");
            // Straight up where it crosses.
            let slope = (half[1][0] - j[0]) / (half[1][1] - j[1]);
            assert!(slope.abs() < 0.03, "{half:?}");
        }
    }

    #[test]
    fn a_tight_turn_stays_in_its_stroke() {
        // A ring 1 wide with a middle radius of 0.55: smoothing alone would
        // make it smaller.
        let (s, rings, w) = letter(vec![circle(1.05, 60, 1.0), circle(0.05, 60, -1.0)]);
        let all = again(&s, &rings, w).joined();
        assert_eq!(all.len(), 1, "{all:?}");
        for p in &all[0] {
            let r = (p[0] - 5.0).hypot(p[1] - 5.0);
            assert!((r - 0.55).abs() < 0.1 * w, "{r} {all:?}");
        }
    }

    #[test]
    fn a_stroke_without_points_stays_as_it_is() {
        for n in 0..3 {
            let stroke = Stroke {
                dots: vec![Dot::curve(Point::new(1.0, 2.0)); n],
                start: End::Free,
                end: End::Free,
            };
            let mut strokes = [stroke.clone()];
            smooth(&mut strokes, &mut [], 1.0);
            assert_eq!(strokes, [stroke]);
        }
    }

    #[test]
    fn a_blunt_tip_has_no_bulge() {
        // The foot of this "V" is 2.2 wide, too wide for a point. The line
        // across it begins at an angle to the legs and does not run on in
        // their direction first.
        let ring = vec![
            [0.0, 8.0],
            [1.4, 0.0],
            [3.6, 0.0],
            [5.0, 8.0],
            [3.8, 8.0],
            [2.5, 1.9],
            [1.2, 8.0],
        ];
        let all = lines(vec![ring]);
        assert_eq!(all.len(), 1);
        let low = all[0].iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
        assert!(low > 0.95, "{low}: {all:?}");
    }

    #[test]
    fn a_junction_does_not_leave_its_bowls() {
        // An "8" of two heavy flat rings: the junction would have far to go.
        let (old, rings, w) = letter(vec![
            outline("M2.942,4.758 A3.615,2.19 0 1 1 -2.942,4.758 A4.305,2.75 0 1 1 2.942,4.758 Z"),
            outline("M1.845,6.03 A1.845,0.53 0 1 0 -1.845,6.03 A1.845,0.53 0 1 0 1.845,6.03 Z"),
            outline("M2.535,2.75 A2.535,1.09 0 1 0 -2.535,2.75 A2.535,1.09 0 1 0 2.535,2.75 Z"),
        ]);
        let edges = Edges::of(&rings, w);
        for b in again(&old, &rings, w).branches {
            for [x, y] in b.points {
                let deep = edges.depth(Point::new(x, y));
                assert!(deep > 0.3 * w, "{} at {x},{y}", deep / w);
            }
        }
    }

    #[test]
    fn a_stem_under_a_bow_does_not_dent_it() {
        // A bow, 80 degrees of a ring, with a stem on its inner side.
        for (r, b, t) in [(13.0, 1.2, 1.6), (14.0, 0.7, 0.9)] {
            let on = |r: f64, deg: f64| {
                let u = Vec2::from_angle((90.0 - deg).to_radians());
                [r * u.x, r * u.y]
            };
            let part = |from: f64, to: f64, r: f64| {
                (0..=20).map(move |k| on(r, from + (to - from) * f64::from(k) / 20.0))
            };
            let beside = (t / 2.0_f64 / r).asin().to_degrees();
            let mut ring: Ring = part(40.0, -40.0, r + b).collect();
            ring.extend(part(-40.0, -beside, r));
            ring.extend([[-t / 2.0, r - 9.0], [t / 2.0, r - 9.0]]);
            ring.extend(part(beside, 40.0, r));
            let (old, rings, w) = letter(vec![ring]);
            let s = again(&old, &rings, w);
            let [x, y] = s.junctions[0];
            let off = (x.hypot(y) - r - b / 2.0).abs();
            assert!(off < 0.1 * b, "{r}: {off} {s:?}");
        }
    }
}
