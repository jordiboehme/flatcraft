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

/// Makes one straight line of every leg: of straight ways that follow each
/// other with slight kinks. Upright and level strokes are no part of one,
/// they never lean. A leg stays as it is where the straight line would come
/// too near to the edge of the letter.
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
}
