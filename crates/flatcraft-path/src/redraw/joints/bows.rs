//! Arches that leave their stem in a curve.
//!
//! An arch goes straight on to the middle of its stem (`joints/arches.rs`).
//! Drawn by a pen that straight way looks like a slash. So the joint slides
//! a little along the stem, to the side the arch comes from, and the way
//! becomes one curve that goes over into the arch in its own direction.
//!
//! ```text
//!    |    __            |    __
//!    |  /    \          |  /    \
//!    o/       |         | /      |
//!    |        |         o        |
//!    |        |         |        |
//! ```
//!
//! All arches of a piece do that or none, so the two joints of a "b" and
//! the arches of an "m" look alike.

use kurbo::{ParamCurve as _, Point, QuadBez};

use super::super::curves::{Dot, Stroke, Way};
use super::{CLEAR, arches::BAR_DEG};
use crate::redraw::{Edges, SAME_DEG};
use crate::skeleton::End;

/// The joint slides this many `w` along the stem...
const SLIDE: f64 = 0.5;

/// ...and stays at least this many `w` before its end or the next joint.
const ROOM: f64 = 0.5;

/// The curve is drawn in this many straight pieces: each turns by a few
/// degrees.
const PIECES: usize = 10;

/// A stroke at a junction.
struct Arm {
    stroke: usize,
    at_start: bool,
    /// Its next point, seen from the junction.
    next: Dot,
}

/// Lets every arch leave its stem in a curve. `false` when one has no room
/// for that: then `strokes` and `junctions` are no longer of use.
pub(super) fn bow(strokes: &mut [Stroke], junctions: &mut [Point], edges: &Edges, w: f64) -> bool {
    (0..junctions.len()).all(|j| bow_at(strokes, j, &mut junctions[j], edges, w))
}

/// The same at the junction `j`, which lies at `joint`.
fn bow_at(strokes: &mut [Stroke], j: usize, joint: &mut Point, edges: &Edges, w: f64) -> bool {
    let arms = arms(strokes, j);
    let old = *joint;
    let u = |a: &Arm| (a.next.at - old).normalize();
    let of_way = |way: Way| arms.iter().filter(move |a| a.next.way == way);
    // The part of the stem on the side each arch comes from. A bar comes
    // from none: it is square to its stem or, in a letter that leans, level.
    let square = BAR_DEG.to_radians().cos();
    let comes_from = |arch: &Arm| {
        let behind = |a: &&Arm| u(a).dot(u(arch)) < -square;
        let stem = of_way(Way::Straight).find(behind).map(|a| a.next.at);
        stem.filter(|_| u(arch).y.abs() > square)
    };
    let mut stems = of_way(Way::Arch).map(comes_from);
    let Some(Some(stem)) = stems.next() else {
        return true;
    };
    // Arches from two sides cross here.
    if stems.any(|s| s != Some(stem)) {
        return true;
    }
    if stem.distance(old) < (SLIDE + ROOM) * w {
        return false;
    }
    let along = (stem - old).normalize();
    let new = old + along * (SLIDE * w);
    for arm in &arms {
        let mut over = Vec::new();
        if arm.next.way == Way::Arch {
            let curve = QuadBez::new(new, old.midpoint(arm.next.at), arm.next.at);
            over.extend((1..PIECES).map(|k| curve.eval(k as f64 / PIECES as f64)));
            if over.iter().any(|p| edges.depth(*p) < CLEAR * w) {
                return false;
            }
        } else if !(arm.next.is_straight() && along.cross(u(arm)).abs() < SAME_DEG.to_radians()) {
            // It bends into the stem and goes on along it.
            over.push(old);
        }
        end_at(&mut strokes[arm.stroke], arm.at_start, new, &over);
    }
    *joint = new;
    true
}

/// The strokes that end at the junction `j`.
fn arms(strokes: &[Stroke], j: usize) -> Vec<Arm> {
    let mut arms = Vec::new();
    for (stroke, s) in strokes.iter().enumerate() {
        for (at_start, end) in [(true, s.start), (false, s.end)] {
            if end == End::Junction(j) && s.dots.len() > 1 {
                let next = s.seen_from(at_start)[1];
                arms.push(Arm {
                    stroke,
                    at_start,
                    next,
                });
            }
        }
    }
    arms
}

/// Moves one end of `stroke` to `end`, over the points `over`, given from
/// there on.
fn end_at(stroke: &mut Stroke, at_start: bool, end: Point, over: &[Point]) {
    let dots = &mut stroke.dots;
    if at_start {
        dots[0].at = end;
        dots.splice(1..1, over.iter().map(|p| Dot::straight(*p)));
    } else if let Some(Dot { mut way, .. }) = dots.pop() {
        for at in over.iter().rev().chain([&end]) {
            dots.push(Dot { at: *at, way });
            way = Way::Straight;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::{letter, outline};
    use super::super::super::{Edges, trace};
    use super::*;
    use crate::redraw::redraw;
    use crate::skeleton::Skeleton;
    use kurbo::Vec2;

    type Ring = Vec<[f64; 2]>;

    /// `rings` drawn with arches that go straight to their stems and with
    /// ones that bow, and the mean stroke width.
    fn both(rings: &[Ring]) -> (Skeleton, Option<Skeleton>, f64) {
        let (s, rings, w) = letter(rings.to_vec());
        let edges = Edges::of(&rings, w);
        let traced: Vec<_> = s.branches.iter().map(|b| trace(b, &edges, w)).collect();
        let traced: Vec<_> = traced.into_iter().map(Option::unwrap).collect();
        let draw = |bows| super::super::draw(&s, &traced, &edges, w, true, bows);
        let (straight, _) = draw(false).expect("a line");
        let bowed = draw(true).map(|(s, _)| s);
        // What the letter gets.
        if let Some(bowed) = &bowed {
            assert_eq!(redraw(&s, &rings, w).as_ref(), Some(bowed));
        }
        (straight, bowed, w)
    }

    /// How the stroke that leaves the stem at the junction `j` of `s` does
    /// it: its first angle to an upright line and what it turns in the
    /// first 1.5 `w`, both in degrees, and its largest turn there.
    fn leaves(s: &Skeleton, j: usize, w: f64) -> (f64, f64, f64) {
        let here = End::Junction(j);
        let mut found = Vec::new();
        for b in &s.branches {
            for (end, turned) in [(b.start, false), (b.end, true)] {
                let mut points = b.points.clone();
                if turned {
                    points.reverse();
                }
                let x = |k: usize| points[k][0] - points[0][0];
                if end == here && x(1).abs() > 1e-6 {
                    found.push(points);
                }
            }
        }
        let [line] = &found[..] else {
            panic!("one arch at {j}: {s:?}")
        };
        let way = |k: usize| Vec2::new(line[k][0] - line[k - 1][0], line[k][1] - line[k - 1][1]);
        let (mut sum, mut most, mut long) = (0.0, 0.0_f64, way(1).hypot());
        for k in 2..line.len() {
            if long > 1.5 * w {
                break;
            }
            let turn = way(k - 1).cross(way(k)).atan2(way(k - 1).dot(way(k)));
            (sum, most) = (sum + turn, most.max(turn.abs()));
            long += way(k).hypot();
        }
        let first = way(1);
        let angle = (first.x.abs() / first.hypot()).asin();
        (
            angle.to_degrees(),
            sum.abs().to_degrees(),
            most.to_degrees(),
        )
    }

    /// An "n" 8 high with strokes 1 thick, whose left stem reaches up to
    /// `top` and down to `foot`.
    fn n(top: f64, foot: f64) -> Ring {
        outline(&format!(
            "M0,{foot} L1,{foot} L1,5 C1,6.6 1.9,7 3,7 C4.1,7 5,6.1 5,5 L5,0 L6,0 L6,5 \
             C6,6.7 4.7,8 3,8 C1.8,8 1.3,7.7 1,7.2 L1,{top} L0,{top} Z"
        ))
    }

    /// An "m" of two such arches. Its left stem reaches from
    /// `foot` to `top`.
    fn m(top: f64, foot: f64) -> Ring {
        outline(&format!(
            "M0,{foot} L1,{foot} L1,5 C1,6.6 1.9,7 3,7 C4.1,7 5,6.1 5,5 L5,0 L6,0 L6,5 \
             C6,6.6 6.9,7 8,7 C9.1,7 10,6.1 10,5 L10,0 L11,0 L11,5 C11,6.7 9.7,8 8,8 \
             C6.9,8 6.3,7.4 5.8,6.6 C5.3,7.4 4.6,8 3,8 C1.8,8 1.3,7.7 1,7.2 L1,{top} L0,{top} Z"
        ))
    }

    /// A stem from -3 to 8 with a bowl on its right side, `high` high from
    /// 0 on: a "p".
    fn p(high: f64) -> Vec<Ring> {
        let hole = outline(&format!(
            "M1,{a} C1,{b} 1.9,{i} 3,{i} C4.1,{i} 5,{b} 5,{a} C5,1.9 4.1,1 3,1 C1.9,1 1,1.9 1,{a} Z",
            a = high / 2.0,
            b = high - 1.9,
            i = high - 1.0,
        ));
        let outer = outline(&format!(
            "M0,-3 L1,-3 L1,0.8 C1.3,0.3 1.8,0 3,0 C4.7,0 6,1.3 6,{a} C6,{b} 4.7,{high} 3,{high} \
             C1.8,{high} 1.3,{c} 1,{d} L1,8 L0,8 Z",
            a = high / 2.0,
            b = high - 1.3,
            c = high - 0.3,
            d = high - 0.8,
        ));
        vec![outer, hole]
    }

    fn turned_round(ring: &Ring) -> Ring {
        ring.iter().map(|p| [10.0 - p[0], 10.0 - p[1]]).collect()
    }

    /// Checks that all `arches` arches of `rings` leave their stem in a
    /// curve, half a stroke further `down` (1 or -1 by junction) than
    /// straight ones.
    fn all_bow(rings: &[Ring], down: &[f64]) {
        let (straight, bowed, w) = both(rings);
        let bowed = bowed.expect("room for curves");
        assert_eq!(bowed.junctions.len(), down.len(), "{bowed:?}");
        for (j, down) in down.iter().enumerate() {
            let (was, is) = (straight.junctions[j], bowed.junctions[j]);
            assert!((was[0] - is[0]).abs() < 1e-6, "off the stem: {bowed:?}");
            let slid = (was[1] - is[1]) * down / w;
            assert!((slid - SLIDE).abs() < 1e-6, "{slid}: {bowed:?}");
            let (before, _, _) = leaves(&straight, j, w);
            let (angle, sum, most) = leaves(&bowed, j, w);
            assert!(angle < before - 5.0, "{angle} {before}: {bowed:?}");
            assert!(sum > 10.0 && most < 10.0, "{sum} {most}: {bowed:?}");
        }
    }

    #[test]
    fn an_arch_leaves_its_stem_in_a_curve() {
        // An "n", an "h" and a "u".
        for ring in [n(8.0, 0.0), n(12.0, 0.0)] {
            all_bow(std::slice::from_ref(&ring), &[1.0]);
            all_bow(&[turned_round(&ring)], &[-1.0]);
        }
    }

    #[test]
    fn both_joints_of_a_bowl_slide_towards_each_other() {
        let (straight, ..) = both(&p(6.0));
        let upper = straight.junctions[0][1] > straight.junctions[1][1];
        let down = if upper { [1.0, -1.0] } else { [-1.0, 1.0] };
        all_bow(&p(6.0), &down);
    }

    #[test]
    fn both_arches_of_an_m_leave_their_stems_alike() {
        let (_, bowed, w) = both(&[m(8.0, 0.0)]);
        let bowed = bowed.expect("room for curves");
        assert_eq!(bowed.junctions.len(), 2, "{bowed:?}");
        let [a, b] = [0, 1].map(|j| leaves_right(&bowed, j, w));
        assert!((a - b).abs() < 8.0, "{a} {b}: {bowed:?}");
        assert!(a.max(b) < 45.0, "{a} {b}: {bowed:?}");
        // The first arch goes on into the middle stem without a corner.
        for line in bowed.joined() {
            for q in line.windows(3) {
                let way = |k: usize| Vec2::new(q[k][0] - q[k - 1][0], q[k][1] - q[k - 1][1]);
                let turn = way(1).cross(way(2)).atan2(way(1).dot(way(2)));
                assert!(turn.abs().to_degrees() < 15.0, "{q:?}: {bowed:?}");
            }
        }
    }

    /// The angle to an upright line at which a stroke leaves the junction
    /// `j` of `s` to the right.
    fn leaves_right(s: &Skeleton, j: usize, w: f64) -> f64 {
        let [x, y] = s.junctions[j];
        let ways = s.branches.iter().flat_map(|b| {
            let last = b.points.len() - 1;
            [(b.start, b.points[1]), (b.end, b.points[last - 1])]
        });
        let mut right = ways.filter(|(end, p)| *end == End::Junction(j) && p[0] > x + 0.01 * w);
        let (_, p) = right.next().expect("a stroke to the right");
        ((p[0] - x) / (p[0] - x).hypot(p[1] - y))
            .asin()
            .to_degrees()
    }

    /// The foot of a "c" with a thin leg that hangs from it, a cedilla.
    #[test]
    fn a_bowl_with_a_leg_below_it_stays_one_curve() {
        // Half ellipses around 4,4.
        let arc = |x: f64, a: f64, b: f64| [x, 4.0 - b * (1.0 - ((x - 4.0) / a).powi(2)).sqrt()];
        let below = |x: f64| arc(x, 4.0, 4.0);
        let tenths = |from: i32, to: i32| (from..to).map(|k| f64::from(k) / 10.0);
        let mut ring: Ring = tenths(0, 45).map(below).collect();
        let y = ring[44][1];
        ring.extend([[3.4, y - 2.5], [4.0, y - 2.5]]);
        ring.extend(tenths(50, 81).map(below));
        ring.extend(tenths(10, 71).rev().map(|x| arc(x, 3.0, 3.0)));
        let (straight, bowed, _) = both(&[ring]);
        assert_eq!(straight.junctions.len(), 1, "{straight:?}");
        assert_eq!(bowed, Some(straight));
    }

    #[test]
    fn without_room_all_arches_stay_straight() {
        // The left stem ends just below its joint; the joints of a low bowl
        // lie near each other; and the left stem of an "m" is short, so its
        // right arch does not bow either.
        let short_stem = |foot: f64| vec![n(12.0, foot)];
        assert!(both(&short_stem(4.0)).1.is_some());
        assert!(both(&short_stem(5.0)).1.is_none());
        assert!(both(&p(5.0)).1.is_some());
        assert!(both(&p(4.2)).1.is_none());
        assert!(both(&[m(12.0, 4.0)]).1.is_some());
        assert!(both(&[m(12.0, 5.0)]).1.is_none());
    }

    /// A stem from -5 to 5 and strokes that leave it at 0,0 for the points
    /// `arches`, each in one straight way and a curve behind it, after
    /// [`bow`] in the letter `ring`, whose strokes are 1 wide.
    fn bowed(ring: &Ring, arches: &[[f64; 2]]) -> Option<(Vec<Stroke>, Point)> {
        let o = Point::ORIGIN;
        let here = End::Junction(0);
        let stroke = |dots: Vec<Dot>| Stroke {
            dots,
            start: here,
            end: End::Free,
        };
        let mut strokes = vec![
            stroke(vec![Dot::curve(o), Dot::straight(Point::new(0.0, 5.0))]),
            stroke(vec![Dot::curve(o), Dot::straight(Point::new(0.0, -5.0))]),
        ];
        strokes.extend(arches.iter().map(|p| {
            let p = Point::new(p[0], p[1]);
            let end = Dot::curve(p + p.to_vec2());
            stroke(vec![Dot::curve(o), Dot::arch(p), end])
        }));
        let mut junctions = [o];
        let edges = Edges::of(std::slice::from_ref(ring), 1.0);
        bow(&mut strokes, &mut junctions, &edges, 1.0).then_some((strokes, junctions[0]))
    }

    fn sheet() -> Ring {
        vec![[-9.0, -9.0], [9.0, -9.0], [9.0, 9.0], [-9.0, 9.0]]
    }

    #[test]
    fn a_bar_and_a_crossing_stay() {
        let at = |deg: f64| [deg.to_radians().sin(), deg.to_radians().cos()];
        let joint = |arches: &[[f64; 2]]| bowed(&sheet(), arches).unwrap().1;
        // Degrees to the stem.
        assert_eq!(joint(&[at(60.0)]), Point::new(0.0, -SLIDE));
        assert_eq!(joint(&[at(120.0)]), Point::new(0.0, SLIDE));
        assert_eq!(joint(&[at(71.0)]), Point::new(0.0, -SLIDE));
        assert_eq!(joint(&[at(73.0)]), Point::ORIGIN);
        // Two arches from one side, and a line across the stem.
        assert_eq!(joint(&[at(50.0), at(-50.0)]), Point::new(0.0, -SLIDE));
        assert_eq!(joint(&[at(50.0), at(230.0)]), Point::ORIGIN);
    }

    /// The cross bar of an "E" that leans: far from square to its stem, but
    /// level.
    #[test]
    fn a_level_bar_on_a_stem_that_leans_stays() {
        let lean = |deg: f64| {
            let (o, u) = (Point::ORIGIN, Vec2::from_angle(deg.to_radians()));
            let out = |dots: Vec<Dot>| Stroke {
                dots,
                start: End::Junction(0),
                end: End::Free,
            };
            let mut strokes = vec![
                out(vec![Dot::curve(o), Dot::straight(Point::new(2.0, 5.0))]),
                out(vec![Dot::curve(o), Dot::straight(Point::new(-2.0, -5.0))]),
                out(vec![
                    Dot::curve(o),
                    Dot::arch(o + u),
                    Dot::curve(o + u * 2.0),
                ]),
            ];
            let mut junctions = [o];
            let edges = Edges::of(&[sheet()], 1.0);
            assert!(bow(&mut strokes, &mut junctions, &edges, 1.0));
            junctions[0] != o
        };
        assert_eq!([0.0, 17.0, 19.0].map(lean), [false, false, true]);
    }

    #[test]
    fn a_curve_too_near_to_the_edge_stays_straight() {
        // The straight way passes 1,1 and the curve 0.6,0.355: a notch from
        // the right below them.
        let notch = |tip: [f64; 2]| {
            let mut ring = sheet();
            ring.splice(2..2, [[9.0, -0.5], tip, [9.0, -0.4]]);
            ring
        };
        let deep = |x: f64| bowed(&notch([x, 0.355]), &[[2.0, 2.0]]).is_some();
        assert!(deep(0.7) && !deep(0.62));
    }

    #[test]
    fn a_stroke_that_bends_into_the_stem_goes_on_along_it() {
        let (o, here) = (Point::ORIGIN, End::Junction(0));
        let mut strokes = vec![
            Stroke {
                dots: vec![Dot::curve(Point::new(-2.0, 2.0)), Dot::curve(o)],
                start: End::Free,
                end: here,
            },
            Stroke {
                dots: vec![Dot::curve(o), Dot::straight(Point::new(0.0, -5.0))],
                start: here,
                end: End::Free,
            },
            Stroke {
                dots: vec![Dot::curve(Point::new(1.0, 1.0)), Dot::arch(o)],
                start: End::Free,
                end: here,
            },
        ];
        let mut junctions = [o];
        assert!(bow(
            &mut strokes,
            &mut junctions,
            &Edges::of(&[sheet()], 1.0),
            1.0
        ));
        let new = Point::new(0.0, -SLIDE);
        assert_eq!(junctions, [new]);
        let bend = [
            Dot::curve(Point::new(-2.0, 2.0)),
            Dot::curve(o),
            Dot::straight(new),
        ];
        assert_eq!(strokes[0].dots, bend);
        assert_eq!(strokes[1].dots[0].at, new);
        let arch = &strokes[2].dots;
        assert_eq!((arch.len(), arch[PIECES].at), (PIECES + 1, new));
        assert_eq!(arch[0], Dot::curve(Point::new(1.0, 1.0)));
        assert!(arch[1..].iter().all(Dot::is_straight), "{arch:?}");
    }
}
