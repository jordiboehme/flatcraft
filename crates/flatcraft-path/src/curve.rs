//! The curve behind a flattened line: which vertices lie on one, and which
//! heading it has there. The knife stage steers along it, so that the head
//! does not step sideways at every vertex ([`crate::knife`]).
//!
//! The headings come from the line alone. Between two vertices the curve is
//! a cubic over the chord, given by how far it leaves the chord's direction
//! at both ends.

use kurbo::Vec2;

use crate::knife::{rotate, signed_turn};
use crate::plan::{CORNER_DEG, Toolpath};

/// How far a straight move of the axis may cut across the arc it turns the
/// blade on, mm. It gives the largest turn in one move: about 13.5 deg at an
/// offset of 0.9 mm, 27 deg at 0.23 mm. Chosen from 0.005 to 0.01 mm by the
/// quality benchmarks and by the shapes in `docs/quality/knife-compensation.md`.
const ARC_MM: f64 = 0.0062;

/// How far a straight move may miss the way of the axis over a chord that
/// bends to both sides, mm: half a unit at 40 units per mm.
const BENT_MM: f64 = 0.0125;

/// Two pieces that turn less than this are one straight line, radians.
const STRAIGHT: f64 = 1e-6;

/// The curve over one segment of a line. Angles are signed as in
/// [`signed_turn`], from the direction of the segment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Bend {
    /// The direction of the segment.
    pub dir: Vec2,
    pub len: f64,
    /// The curve's heading at the start and at the end, radians.
    pub from: f64,
    pub to: f64,
}

impl Bend {
    fn straight(line: Vec2) -> Self {
        Self {
            dir: line.normalize(),
            len: line.hypot(),
            from: 0.0,
            to: 0.0,
        }
    }

    /// The angle of the curve at the fraction `f` of the segment.
    fn angle(&self, f: f64) -> f64 {
        self.from * (1.0 - 4.0 * f + 3.0 * f * f) + self.to * (3.0 * f * f - 2.0 * f)
    }

    /// The heading of the curve at the fraction `f` of the segment.
    pub fn heading(&self, f: f64) -> Vec2 {
        rotate(self.dir, self.angle(f))
    }

    /// How far the curve lies beside the segment at the fraction `f`, to
    /// `dir.turn_90()`.
    fn beside(&self, f: f64) -> f64 {
        let g = 1.0 - f;
        self.len * f * g * (self.from * g - self.to * f)
    }

    /// In how many straight moves an axis `d` ahead goes along the segment.
    /// A long chord of a gentle curve takes one. Where the blade turns far
    /// on the way, one move would cut across the arc the axis turns it on.
    pub fn moves(&self, d: f64) -> usize {
        let most = 2.0 * (1.0 - ARC_MM / d.max(ARC_MM)).acos();
        let arc = (self.to - self.from).abs() / most;
        // Over a chord with a bend to each side the angle is a parabola.
        let bent = (0.75 * d * (self.to + self.from).abs() / BENT_MM).sqrt();
        (arc.max(bent) - 1e-9).ceil().max(1.0) as usize
    }

    /// Half the height of the curve over one of `moves` moves, to the side
    /// the curve turns to. The axis points lie on its way and the moves
    /// between them inside it. They move out by this, so that not every
    /// error is on the inside.
    pub fn half_height(&self, moves: usize) -> f64 {
        self.len * (self.to - self.from) / 16.0 / (moves * moves) as f64
    }

    /// The point of the axis `d` ahead of the curve at the fraction `f`, as
    /// the way from the start of the segment.
    pub fn axis(&self, f: f64, d: f64, moves: usize) -> Vec2 {
        let side = self.beside(f) - self.half_height(moves);
        f * self.len * self.dir + side * self.dir.turn_90() + d * self.heading(f)
    }

    /// The part of the segment from `begin` to `end`, as fractions.
    fn part(&self, begin: f64, end: f64) -> Self {
        Self {
            dir: self.dir,
            len: self.len * (end - begin),
            from: self.angle(begin),
            to: self.angle(end),
        }
    }
}

/// The curve over each of the segments `segs` of `t` (indices of segments
/// with a length, in order), for a line that lies at most `chord_mm` off the
/// curve it was made from. With 0 every segment is a straight line.
///
/// The laps of a ring and its overcut have the headings of its one lap.
pub(crate) fn bends(t: &Toolpath, segs: &[usize], chord_mm: f64) -> Vec<Bend> {
    let line = |i: usize| t.points[i + 1] - t.points[i];
    let lines: Vec<Vec2> = segs.iter().map(|&i| line(i)).collect();
    if chord_mm <= 0.0 {
        return lines.into_iter().map(Bend::straight).collect();
    }
    let (first, count) = (t.lap_range.start, t.lap_range.len().saturating_sub(1));
    if !t.closed || count == 0 {
        return along(&lines, false, chord_mm);
    }
    let lap: Vec<usize> = (first..first + count)
        .filter(|&i| line(i).hypot() > 0.0)
        .collect();
    let n = lap.len();
    let goes_on = |k: usize| {
        let (a, b) = (line(lap[(k + n - 1) % n]), line(lap[k]));
        signed_turn(a, b).abs() < STRAIGHT
    };
    // A ring may start in the middle of a chord. The pieces of a chord count
    // as one: `on` is the chord of each piece and where on it the piece
    // starts, mm.
    let begin = (0..n).find(|&k| !goes_on(k)).unwrap_or(0);
    let mut chords: Vec<Vec2> = Vec::new();
    let mut on = vec![(0, 0.0); n];
    for k in (0..n).map(|q| (begin + q) % n) {
        match chords.last_mut() {
            Some(last) if k != begin && goes_on(k) => {
                let start = last.hypot();
                *last += line(lap[k]);
                on[k] = (chords.len() - 1, start);
            }
            _ => {
                on[k] = (chords.len(), 0.0);
                chords.push(line(lap[k]));
            }
        }
    }
    let ring = along(&chords, true, chord_mm);
    segs.iter()
        .enumerate()
        .map(|(k, &i)| {
            // The segment of the lap that `i` goes over again.
            let once = first + (i + count * (first / count + 1) - first) % count;
            let Ok(at) = lap.binary_search(&once) else {
                return Bend::straight(line(i));
            };
            let (whole, piece) = (ring[on[at].0], line(once).hypot());
            let here = line(i).hypot().min(piece);
            // An overcut stops on the way, and one before the lap starts
            // there.
            let late = k == 0 && i < first;
            let start = on[at].1 + if late { piece - here } else { 0.0 };
            whole.part(start / whole.len, (start + here) / whole.len)
        })
        .collect()
}

/// The curve over each of `chords`, one after the other, the last one going
/// on to the first in a `ring`.
///
/// A chord of length `l` that lies at most `chord_mm` off its curve leaves it
/// by at most `4 * chord_mm / l` at the ends. A vertex that turns more than
/// its two chords allow together is a corner, and so is one that turns
/// [`CORNER_DEG`] or more. The turn is shared out by the lengths (the circle
/// through the three points), but no chord takes more than it may: a long
/// line that runs into a curve keeps its heading.
///
/// At a corner and at the end of a line a curve goes on as it came: the chord
/// there is an arc.
fn along(chords: &[Vec2], ring: bool, chord_mm: f64) -> Vec<Bend> {
    let n = chords.len();
    // Vertex k lies between the chords k - 1 and k.
    let turns: Vec<f64> = (0..n)
        .map(|k| signed_turn(chords[(k + n - 1) % n], chords[k]))
        .collect();
    // How far the curve leaves the chord before a vertex on it, there.
    let leaves = |k: usize| {
        if k == 0 && !ring {
            return None;
        }
        let (a, b, turn) = (chords[(k + n - 1) % n].hypot(), chords[k].hypot(), turns[k]);
        let (most_a, most_b) = (4.0 * chord_mm / a, 4.0 * chord_mm / b);
        let angle = turn.abs();
        if angle.to_degrees() >= CORNER_DEG || angle > most_a + most_b {
            return None;
        }
        let share = (angle * a / (a + b)).min(most_a).max(angle - most_b);
        Some(turn.signum() * share)
    };
    let leaves: Vec<Option<f64>> = (0..n).map(leaves).collect();
    (0..n)
        .map(|k| {
            let from = leaves[k].map(|left| left - turns[k]);
            let to = leaves[(k + 1) % n].filter(|_| ring || k + 1 < n);
            Bend {
                from: from.or(to.map(|a| -a)).unwrap_or(0.0),
                to: to.or(from.map(|a| -a)).unwrap_or(0.0),
                ..Bend::straight(chords[k])
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use flatcraft_core::document::ObjectId;
    use kurbo::Point;

    use super::*;
    use crate::plan::PathRef;

    const TOL: f64 = 0.01;

    fn heading(deg: f64) -> Vec2 {
        rotate(Vec2::new(1.0, 0.0), deg.to_radians())
    }

    fn deg(h: Vec2) -> f64 {
        h.y.atan2(h.x).to_degrees()
    }

    /// The headings at both ends of each chord, degrees.
    fn ends(chords: &[Vec2]) -> Vec<(f64, f64)> {
        along(chords, false, TOL)
            .iter()
            .map(|b| (deg(b.heading(0.0)), deg(b.heading(1.0))))
            .collect()
    }

    fn near(got: &[(f64, f64)], want: &[(f64, f64)], tol: f64) {
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(want) {
            assert!(
                (g.0 - w.0).abs() < tol && (g.1 - w.1).abs() < tol,
                "{got:?}"
            );
        }
    }

    /// Lines that meet at an angle are no curve, however small the turn, and
    /// a real corner stays one between the shortest chords.
    #[test]
    fn lines_that_meet_at_an_angle_are_corners() {
        for (l, turn) in [
            (10.0, 1.0),
            (10.0, 29.0),
            (0.5, 20.0),
            (0.05, 31.0),
            (0.05, 90.0),
        ] {
            let got = ends(&[l * heading(0.0), l * heading(turn)]);
            near(&got, &[(0.0, 0.0), (turn, turn)], 1e-9);
        }
    }

    /// Even chords share the turn. A long line that runs into a curve keeps
    /// its heading. A curve that ends at a corner arrives there with its own.
    #[test]
    fn a_curve_has_one_heading_at_a_vertex() {
        let even = ends(&[0.3 * heading(0.0), 0.3 * heading(-14.0)]);
        near(&even, &[(7.0, -7.0), (-7.0, -21.0)], 1e-9);
        let joint = ends(&[20.0 * heading(0.0), 0.3 * heading(7.0)]);
        near(&joint, &[(0.0, 0.0), (0.0, 14.0)], 0.3);
        let corner = ends(&[
            5.0 * heading(0.0),
            0.3 * heading(80.0),
            0.3 * heading(94.0),
            5.0 * heading(170.0),
        ]);
        near(
            &corner,
            &[(0.0, 0.0), (73.0, 87.0), (87.0, 101.0), (170.0, 170.0)],
            1e-9,
        );
    }

    fn circle(r: f64, n: usize, from: f64) -> Vec<Point> {
        (0..=n)
            .map(|k| Point::ZERO + r * heading(from + 360.0 * k as f64 / n as f64))
            .collect()
    }

    fn ring(points: Vec<Point>, lap: std::ops::Range<usize>) -> Toolpath {
        let source = PathRef {
            object: ObjectId(1),
            path_index: 0,
        };
        let mut t = Toolpath::new(points, true, source);
        t.lap_range = lap;
        t
    }

    fn all(t: &Toolpath) -> Vec<Bend> {
        let segs: Vec<usize> = (0..t.points.len() - 1).collect();
        bends(t, &segs, TOL)
    }

    /// An overcut stops somewhere on a chord, and there it has the heading
    /// the curve has at that place, not the chord's and not the one at the
    /// next vertex.
    #[test]
    fn an_overcut_ends_with_the_heading_of_the_curve_there() {
        let n = 24;
        let step = 360.0 / n as f64;
        for part in [0.25, 0.5, 0.9, 1.0] {
            let mut points = circle(1.0, n, 0.0);
            points.push(points[1]);
            points.push(points[1].lerp(points[2], part));
            let got = all(&ring(points, 0..n + 1));
            let last = got[n + 1];
            // The tangent of the circle, 90 deg ahead of its radius.
            let want = 90.0 + step * (1.0 + part);
            assert!((deg(last.heading(1.0)) - want).abs() < 1e-6, "{part}");
            // The chord before it is that of the first lap.
            assert!((got[n].heading(1.0) - got[0].heading(1.0)).hypot() < 1e-9);
        }
    }

    /// A pass that starts with its overcut starts with the heading there.
    #[test]
    fn an_overcut_before_the_lap_starts_with_the_heading_of_the_curve() {
        let n = 24;
        let step = 360.0 / n as f64;
        let lap = circle(1.0, n, 0.0);
        let mut points = vec![lap[n - 1].lerp(lap[n], 0.7)];
        points.extend(lap);
        let got = all(&ring(points, 1..n + 2));
        let want = 90.0 - 0.3 * step;
        assert!((deg(got[0].heading(0.0)) - want).abs() < 1e-6);
        assert!((deg(got[0].heading(1.0)) - 90.0).abs() < 1e-6);
    }

    /// A ring that starts in the middle of a chord has the headings of one
    /// that starts at a vertex.
    #[test]
    fn a_start_in_the_middle_of_a_chord_changes_no_heading() {
        let n = 24;
        let step = 360.0 / n as f64;
        let lap = circle(1.0, n, 0.0);
        let middle = lap[0].midpoint(lap[1]);
        let mut points = vec![middle];
        points.extend(&lap[1..]);
        points.push(middle);
        let count = points.len();
        let got = all(&ring(points, 0..count));
        assert!((deg(got[0].heading(0.0)) - (90.0 + step / 2.0)).abs() < 1e-6);
        assert!((deg(got[0].heading(1.0)) - (90.0 + step)).abs() < 1e-6);
        assert!((deg(got[1].heading(1.0)) - (90.0 + 2.0 * step)).abs() < 1e-6);
    }

    /// A chord on which the blade turns far for its offset takes more than
    /// one move, and none of them cuts across the arc by more than `ARC_MM`.
    #[test]
    fn a_short_chord_with_a_wide_turn_takes_more_moves() {
        let bend = |from: f64, to: f64| Bend {
            dir: heading(0.0),
            len: 0.03,
            from: f64::to_radians(from),
            to: f64::to_radians(to),
        };
        let arc = bend(-9.0, 9.0);
        assert_eq!([0.1, 0.23, 0.45, 0.9].map(|d| arc.moves(d)), [1, 1, 1, 2]);
        assert_eq!(
            [0.1, 0.23, 0.45, 0.9].map(|d| bend(-15.0, 15.0).moves(d)),
            [1, 2, 2, 3]
        );
        for d in [0.1, 0.23, 0.45, 0.9, 2.0] {
            let m = arc.moves(d) as f64;
            assert!(d * (1.0 - (18f64.to_radians() / m / 2.0).cos()) <= ARC_MM);
        }
        // To the same side at both ends: straight on with the wrong heading.
        assert!(bend(3.0, 3.0).moves(0.9) > 1);
        assert_eq!(bend(0.0, 0.0).moves(0.9), 1);
    }

    /// An axis point moves out by half the height of the arc over one move,
    /// whichever way round.
    #[test]
    fn an_axis_point_moves_out_by_half_the_height_of_its_move() {
        let (r, step) = (2.0f64, 10f64.to_radians());
        let height = r * (1.0 - (step / 2.0).cos());
        for sign in [1.0, -1.0] {
            let bend = Bend {
                dir: heading(0.0),
                len: 2.0 * r * (step / 2.0).sin(),
                from: -sign * step / 2.0,
                to: sign * step / 2.0,
            };
            assert!((bend.half_height(1) - sign * height / 2.0).abs() < 1e-5);
            assert!((bend.half_height(2) - sign * height / 8.0).abs() < 1e-5);
            // The middle of the chord lies inside the curve by its height.
            assert!((bend.beside(0.5) + sign * height).abs() < 1e-5);
        }
    }
}
