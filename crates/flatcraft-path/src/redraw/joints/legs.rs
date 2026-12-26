//! The legs of a letter with slight kinks, drawn as one straight line.
//!
//! Many a font turns the edges of a leg by a degree or two half way: the
//! diagonals of "N" and "M", the legs of "V". The middle of the leg has the
//! same kink, and it grows where the line leans over to a point at its end.
//! In a printed letter nobody sees it, but a pen shows it as a bent leg.

use kurbo::Point;

use super::super::curves::{Dot, Stroke};
use super::{CLEAR, is_upright, least_depth};
use crate::grid::segment_distance;
use crate::redraw::{Edges, Line, turn};

/// A leg turns less than this at each of its kinks, degrees...
const KINK_DEG: f64 = 15.0;

/// ...and its straight line passes them at most this many `w` away. A
/// longer or sharper bend is meant.
const KINK_OFF: f64 = 0.3;

/// A jog between two straight parts of a leg is at most this many `w` long
/// (Mukta Mahee's "W" 3.7). A longer curve is a soft bend of the stroke.
const JOG_LONG: f64 = 4.0;

/// Makes one straight line of every leg: of straight ways that follow each
/// other with slight kinks. Upright and level strokes are no part of one,
/// they never lean. A leg stays as it is where the straight line would come
/// too near to the edge of the letter. Then its jogs go, see
/// [`take_out_jogs`].
pub(super) fn straighten(strokes: &mut [Stroke], edges: &Edges, w: f64) {
    for stroke in strokes {
        let dots = &mut stroke.dots;
        let mut from = 0;
        while from + 1 < dots.len() {
            let to = end_of_leg(dots, from);
            if is_straight(&dots[from..=to], edges, w) {
                dots.drain(from + 1..to);
                from += 1;
            } else {
                from = to;
            }
        }
        take_out_jogs(dots, edges, w);
    }
}

/// Makes one straight line of two straight parts of a leg with a short curve
/// between them: the middle of a leg steps aside where the edge on one side
/// ends in a corner (the diagonals of Arial's "W", of a bold "N"). The parts
/// are at least as long as the stroke is wide and run on alike, within
/// [`KINK_DEG`], and nothing between them lies further than [`KINK_OFF`]
/// from the straight line, which keeps its distance to the edge. The curve
/// is at most [`JOG_LONG`].
fn take_out_jogs(dots: &mut Vec<Dot>, edges: &Edges, w: f64) {
    let part = |dots: &[Dot], k: usize| {
        let way = dots[k].at - dots[k - 1].at;
        let line = Line {
            p: dots[k].at,
            u: way.normalize(),
        };
        (dots[k].is_straight() && way.hypot() >= w && !is_upright(&line)).then_some(way)
    };
    let mut from = 0;
    while from + 3 < dots.len() {
        if let Some(first) = part(dots, from + 1) {
            let a = dots[from].at;
            let ends = |to: usize| {
                let z = dots[to].at;
                let near = |d: &Dot| segment_distance(d.at, a, z) <= KINK_OFF * w;
                let jog = dots[from + 1].at.distance(dots[to - 1].at);
                part(dots, to).is_some_and(|last| turn(first, last) < KINK_DEG.to_radians())
                    && jog <= JOG_LONG * w
                    && dots[from + 1..to].iter().all(near)
                    && least_depth(edges, a, z, w) >= CLEAR * w
            };
            if let Some(to) = (from + 3..dots.len()).rev().find(|&to| ends(to)) {
                dots.drain(from + 1..to);
            }
        }
        from += 1;
    }
}

/// Where the leg ends that begins at the point `from` of a line: at least
/// one point further on.
fn end_of_leg(dots: &[Dot], from: usize) -> usize {
    let way = |k: usize| dots[k].at - dots[k - 1].at;
    let slanted = |k: usize| {
        let line = Line {
            p: dots[k].at,
            u: way(k).normalize(),
        };
        dots[k].is_straight() && !is_upright(&line)
    };
    let mut to = from + 1;
    while slanted(to)
        && to + 1 < dots.len()
        && slanted(to + 1)
        && turn(way(to), way(to + 1)) < KINK_DEG.to_radians()
    {
        to += 1;
    }
    to
}

/// Whether the straight line between the ends of `leg` can take its place.
fn is_straight(leg: &[Dot], edges: &Edges, w: f64) -> bool {
    let (a, z) = (leg[0].at, leg[leg.len() - 1].at);
    let kinks = &leg[1..leg.len() - 1];
    let depth = |a: Point, z: Point| least_depth(edges, a, z, w);
    !kinks.is_empty()
        && kinks
            .iter()
            .all(|p| segment_distance(p.at, a, z) <= KINK_OFF * w)
        && {
            let deep = depth(a, z);
            let ways = leg.windows(2);
            deep >= CLEAR * w || ways.map(|d| depth(d[0].at, d[1].at)).any(|was| deep >= was)
        }
}

#[cfg(test)]
mod tests {
    use kurbo::Vec2;

    use super::*;
    use crate::skeleton::End;

    /// What is left of a line with straight ways through `points` in the
    /// letter `rings`, whose strokes are 1 wide.
    fn left_in(rings: &[Vec<[f64; 2]>], points: &[[f64; 2]]) -> Vec<[f64; 2]> {
        let mut strokes = [Stroke {
            dots: points
                .iter()
                .map(|p| Dot::straight(Point::new(p[0], p[1])))
                .collect(),
            start: End::Free,
            end: End::Free,
        }];
        straighten(&mut strokes, &Edges::of(rings, 1.0), 1.0);
        strokes[0].dots.iter().map(|d| [d.at.x, d.at.y]).collect()
    }

    /// The same in a sheet far around it.
    fn left(points: &[[f64; 2]]) -> Vec<[f64; 2]> {
        let sheet = [[-50.0, -50.0], [50.0, -50.0], [50.0, 50.0], [-50.0, 50.0]];
        left_in(&[sheet.to_vec()], points)
    }

    /// Ways of the lengths and directions (degrees) `ways`, one after the
    /// other.
    fn along(ways: &[(f64, f64)]) -> Vec<[f64; 2]> {
        let mut points = vec![[0.0, 0.0]];
        for (long, deg) in ways {
            let (sin, cos) = deg.to_radians().sin_cos();
            let [x, y] = points[points.len() - 1];
            points.push([x + long * cos, y + long * sin]);
        }
        points
    }

    #[test]
    fn a_leg_with_slight_kinks_is_one_line() {
        let ways = [(2.0, 50.0), (3.0, 53.0), (2.0, 48.0)];
        let leg = along(&ways);
        assert_eq!(left(&leg), [leg[0], leg[3]]);
        // Between two stems, as in an "N": only the leg changes.
        let mut n = vec![(8.0, 90.0)];
        n.extend(ways.map(|(long, deg)| (long, -deg)));
        n.push((8.0, 90.0));
        let n = along(&n);
        assert_eq!(left(&n), [n[0], n[1], n[4], n[5]]);
    }

    #[test]
    fn a_turn_of_fifteen_degrees_stays() {
        for (deg, points) in [(14.0, 2), (16.0, 3)] {
            let bent = along(&[(1.0, 40.0), (1.0, 40.0 + deg)]);
            assert_eq!(left(&bent).len(), points, "{deg}");
        }
        // Each turn counts for itself.
        let round = along(&[(0.5, 30.0), (0.5, 44.0), (0.5, 58.0)]);
        assert_eq!(left(&round).len(), 2);
    }

    #[test]
    fn a_long_soft_bend_stays() {
        // Two ways of 4 that turn by 8 degrees pass 0.28 from the straight
        // line, by 9 degrees 0.31.
        for (deg, points) in [(8.0, 2), (9.0, 3)] {
            let bent = along(&[(4.0, 40.0), (4.0, 40.0 + deg)]);
            assert_eq!(left(&bent).len(), points, "{deg}");
        }
    }

    #[test]
    fn one_kink_too_far_off_is_enough() {
        // The first kink lies 0.17 beside the straight line, the second one
        // 0.34. The straight line may leave out neither.
        let bent = along(&[(2.0, 40.0), (2.0, 40.0), (2.0, 54.0)]);
        let line = |p: [f64; 2]| {
            let [a, z] = [bent[0], bent[3]].map(|p| Point::new(p[0], p[1]));
            segment_distance(Point::new(p[0], p[1]), a, z)
        };
        assert!(line(bent[1]) < KINK_OFF && line(bent[2]) > KINK_OFF);
        assert_eq!(left(&bent), bent);
    }

    #[test]
    fn an_upright_or_level_stroke_never_leans() {
        for flat in [0.0, 90.0] {
            for (by, points) in [(1.0, 3), (3.0, 2)] {
                let ends = [(2.0, flat + by), (2.0, flat + by + 8.0)];
                assert_eq!(left(&along(&ends)).len(), points, "{flat} {by}");
                let ends = [(2.0, flat + by + 8.0), (2.0, flat + by)];
                assert_eq!(left(&along(&ends)).len(), points, "{flat} {by}");
            }
        }
    }

    #[test]
    fn a_leg_stays_inside_the_letter() {
        // The line turns at 4,4.4 above a notch from below whose tip is
        // `high`. Straight on it would pass 4,4.
        let bent = [[0.0, 0.0], [4.0, 4.4], [8.0, 8.0]];
        let sheet = |high: f64| {
            let notch = [4.0, high];
            vec![vec![
                [-9.0, -9.0],
                [3.9, -9.0],
                notch,
                [4.1, -9.0],
                [20.0, -9.0],
                [20.0, 20.0],
                [-9.0, 20.0],
            ]]
        };
        // The way from the tip to the straight line is a little shorter.
        let under = |deep: f64| 4.0 - deep * 2.0_f64.sqrt();
        assert_eq!(left_in(&sheet(under(0.06)), &bent).len(), 2);
        assert_eq!(left_in(&sheet(under(0.04)), &bent).len(), 3);
        // A line that is as near to an edge elsewhere loses nothing.
        let mut near = sheet(under(0.04));
        near[0].extend([[-9.0, 1.2], [0.98, 1.12], [-9.0, 1.0]]);
        assert_eq!(left_in(&near, &bent).len(), 2);
    }

    #[test]
    fn a_curve_is_no_leg() {
        let leg = along(&[(2.0, 50.0), (3.0, 53.0), (2.0, 48.0)]);
        let mut strokes = [Stroke {
            dots: leg
                .iter()
                .map(|p| Dot::curve(Point::new(p[0], p[1])))
                .collect(),
            start: End::Free,
            end: End::Free,
        }];
        let before = strokes.clone();
        let sheet = [[-50.0, -50.0], [50.0, -50.0], [50.0, 50.0], [-50.0, 50.0]];
        straighten(&mut strokes, &Edges::of(&[sheet], 1.0), 1.0);
        assert_eq!(strokes, before);
    }

    /// What is left of a leg along x and y alike: straight for `first`,
    /// then a curve of 0.4 through a point `aside` of it, then straight for 3 in a
    /// direction turned by `deg`, in the letter `rings`.
    fn left_of_jog(rings: &[Vec<[f64; 2]>], first: f64, aside: f64, deg: f64) -> usize {
        let on = |p: Point, long: f64, deg: f64| p + long * Vec2::from_angle(deg.to_radians());
        let a = on(Point::ZERO, first, 45.0);
        let jog = on(on(a, 0.2, 45.0), aside, 135.0);
        let b = on(a, 0.4, 45.0);
        let dots = vec![
            Dot::straight(Point::ZERO),
            Dot::straight(a),
            Dot::curve(jog),
            Dot::curve(b),
            Dot::straight(on(b, 3.0, 45.0 + deg)),
        ];
        let mut strokes = [Stroke {
            dots,
            start: End::Free,
            end: End::Free,
        }];
        straighten(&mut strokes, &Edges::of(rings, 1.0), 1.0);
        strokes[0].dots.len()
    }

    #[test]
    fn a_jog_between_two_straight_parts_of_a_leg_goes() {
        let sheet = [vec![
            [-50.0, -50.0],
            [50.0, -50.0],
            [50.0, 50.0],
            [-50.0, 50.0],
        ]];
        assert_eq!(left_of_jog(&sheet, 3.0, 0.2, 0.0), 2);
        assert_eq!(left_of_jog(&sheet, 3.0, 0.2, 5.0), 2);
        // A curve that goes further aside is meant.
        assert_eq!(left_of_jog(&sheet, 3.0, 0.29, 0.0), 2);
        assert_eq!(left_of_jog(&sheet, 3.0, 0.31, 0.0), 5);
        // So is one after which the leg has turned.
        assert_eq!(left_of_jog(&sheet, 1.1, 0.0, 14.0), 2);
        assert_eq!(left_of_jog(&sheet, 1.1, 0.0, 16.0), 5);
        // A part shorter than the stroke is wide says nothing.
        assert_eq!(left_of_jog(&sheet, 0.9, 0.2, 0.0), 5);
    }

    #[test]
    fn a_long_curve_is_no_jog() {
        for (long, points) in [(3.9, 2), (4.1, 5)] {
            let at = |along: f64, aside: f64| {
                (Vec2::new(along - aside, along + aside) * 0.5_f64.sqrt()).to_point()
            };
            let dots = vec![
                Dot::straight(at(0.0, 0.0)),
                Dot::straight(at(3.0, 0.0)),
                Dot::curve(at(3.0 + long / 2.0, 0.1)),
                Dot::curve(at(3.0 + long, 0.0)),
                Dot::straight(at(6.0 + long, 0.0)),
            ];
            let (start, end) = (End::Free, End::Free);
            let mut strokes = [Stroke { dots, start, end }];
            let sheet = [[-50.0, -50.0], [50.0, -50.0], [50.0, 50.0], [-50.0, 50.0]];
            straighten(&mut strokes, &Edges::of(&[sheet], 1.0), 1.0);
            assert_eq!(strokes[0].dots.len(), points, "{long}");
        }
    }

    #[test]
    fn a_jog_round_a_notch_stays() {
        // The curve goes round the tip of a notch from below right.
        let sheet = |tip: f64| {
            let [x, y] = [2.26 + tip, 2.26 - tip];
            [vec![
                [-9.0, -9.0],
                [9.0, -9.0],
                [9.0, -8.9],
                [x, y],
                [9.1, -8.9],
                [20.0, 20.0],
                [-9.0, 20.0],
            ]]
        };
        assert_eq!(left_of_jog(&sheet(0.05), 3.0, 0.2, 0.0), 2);
        assert_eq!(left_of_jog(&sheet(0.02), 3.0, 0.2, 0.0), 5);
    }
}
