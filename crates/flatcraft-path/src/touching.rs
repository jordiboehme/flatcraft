//! Open lines that may be the outline of a piece together with others: four
//! long lines that cross make a card, and so does a flap drawn as a U on a
//! closed base. No ring says so.
//!
//! Nobody can tell from the lines what the person keeps, so what a group of
//! touching lines spans counts as kept. Too much is only a lost alignment
//! cut, too little is a cut through a piece.

use std::collections::HashSet;

use kurbo::Point;

use crate::containment::bbox;
use crate::grid::{SegmentGrid, cells_along};

/// Lines this near each other belong together, mm.
pub const TOUCH_MM: f64 = 1.0;

/// A line that comes back to itself holds a piece only when the way round is
/// at least this long, mm. An alignment cut of 4 mm with 1 mm of room all
/// round needs more than 14 ([`crate::align`]).
const LOOP_MM: f64 = 12.0;

/// The most cells and segments looked at. Beyond it there is no answer.
const MAX_WORK: u64 = 5_000_000;

/// An outline no wider or no higher than this holds nothing, mm.
const THIN_MM: f64 = 1.0;

/// The convex hull of every group of lines that has an open one: lines that
/// cross, touch or come within [`TOUCH_MM`] of each other are one group, over
/// any number of lines. `closed` holds rings, first point last or not.
///
/// An open line of its own is no outline, unless it comes back to itself.
/// `None` when it takes too much work to tell, or for lines far off any mat.
pub fn touching_outlines(open: &[Vec<Point>], closed: &[Vec<Point>]) -> Option<Vec<Vec<Point>>> {
    let micrometres = |p: &Point| ((p.x * 1e3).round() as i64, (p.y * 1e3).round() as i64);
    let mut seen = HashSet::new();
    let mut lines: Vec<Vec<Point>> = open
        .iter()
        .filter(|l| l.len() > 1 && l.iter().all(|p| p.is_finite()))
        // The same line of another step is no second line.
        .filter(|l| {
            let there: Vec<_> = l.iter().map(micrometres).collect();
            let back: Vec<_> = there.iter().rev().copied().collect();
            seen.insert(there.min(back))
        })
        .cloned()
        .collect();
    let opened = lines.len();
    if opened == 0 {
        return Some(Vec::new());
    }
    lines.extend(
        closed
            .iter()
            .filter(|l| l.len() > 1 && l.iter().all(|p| p.is_finite()))
            .map(|l| l.iter().chain(l.first()).copied().collect()),
    );

    let mut grid = SegmentGrid::default();
    // How far along its line each segment starts.
    let mut along = Vec::new();
    for (tag, line) in lines.iter().enumerate() {
        let mut at = 0.0;
        for w in line.windows(2) {
            grid.insert(w[0], w[1], tag);
            along.push(at);
            at += w[0].distance(w[1]);
        }
    }
    if !grid.far_ids().is_empty() {
        return None;
    }

    let mut of: Vec<usize> = (0..lines.len()).collect();
    let mut loops = vec![false; opened];
    // The segment that looked at each one last.
    let mut looked = vec![u32::MAX; grid.len()];
    let mut work = 0u64;
    for id in 0..grid.len() as u32 {
        let (a, b, tag) = grid.segment(id);
        cells_along(a, b, |col, row| {
            if work > MAX_WORK {
                return;
            }
            for (c, r) in (-1..=1).flat_map(|c| (-1..=1).map(move |r| (col + c, row + r))) {
                let there = grid.cell_ids(c, r);
                work += 1 + there.len() as u64;
                for &other in there {
                    // Each pair once.
                    if other >= id || std::mem::replace(&mut looked[other as usize], id) == id {
                        continue;
                    }
                    let (p, q, with) = grid.segment(other);
                    if tag == with {
                        let far = |(t, u): (f64, f64)| {
                            let here = along[id as usize] + t * a.distance(b);
                            here - (along[other as usize] + u * p.distance(q)) >= LOOP_MM
                        };
                        if tag < opened && !loops[tag] {
                            loops[tag] = near_places((a, b), (p, q)).any(far);
                        }
                    } else if root(&mut of, tag) != root(&mut of, with)
                        && near_places((a, b), (p, q)).next().is_some()
                    {
                        let (x, y) = (root(&mut of, tag), root(&mut of, with));
                        of[x.max(y)] = x.min(y);
                    }
                }
            }
        });
        if work > MAX_WORK {
            return None;
        }
    }

    // Open lines come first, so a group with one has it as its root.
    let mut groups: Vec<Vec<usize>> = vec![Vec::new(); opened];
    for i in 0..lines.len() {
        let r = root(&mut of, i);
        if r < opened {
            groups[r].push(i);
        }
    }
    let hulls = groups
        .iter()
        .filter(|g| g.len() > 1 || g.iter().any(|&i| loops[i]))
        .map(|g| hull(g.iter().flat_map(|&i| &lines[i]).copied().collect()))
        .filter(|h| bbox(h).is_some_and(|b| b.width().min(b.height()) > THIN_MM));
    Some(hulls.collect())
}

fn root(of: &mut [usize], mut i: usize) -> usize {
    while of[i] != i {
        of[i] = of[of[i]];
        i = of[i];
    }
    i
}

/// Where the segments `a` and `b` come within [`TOUCH_MM`] of each other, as
/// shares of both: at their crossing, and at the ends of each.
fn near_places(a: (Point, Point), b: (Point, Point)) -> impl Iterator<Item = (f64, f64)> {
    let (va, vb) = (a.1 - a.0, b.1 - b.0);
    let share = |p: Point, s: (Point, Point)| {
        let v = s.1 - s.0;
        let len = v.hypot2();
        if len > 0.0 {
            ((p - s.0).dot(v) / len).clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    let across = va.cross(vb);
    let crossing = (across != 0.0)
        .then(|| {
            (
                (b.0 - a.0).cross(vb) / across,
                (b.0 - a.0).cross(va) / across,
            )
        })
        .filter(|(t, u)| (0.0..=1.0).contains(t) && (0.0..=1.0).contains(u));
    let ends = [
        (0.0, share(a.0, b)),
        (1.0, share(a.1, b)),
        (share(b.0, a), 0.0),
        (share(b.1, a), 1.0),
    ];
    // Room for the last bits of a gap of exactly that much.
    let near = move |&(t, u): &(f64, f64)| (a.0 + t * va).distance(b.0 + u * vb) <= TOUCH_MM + 1e-6;
    crossing.into_iter().chain(ends.into_iter().filter(near))
}

/// The convex hull of `points`.
fn hull(mut points: Vec<Point>) -> Vec<Point> {
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let mut out: Vec<Point> = Vec::new();
    let mut side = |points: &mut dyn Iterator<Item = &Point>| {
        let start = out.len();
        for p in points {
            while out.len() >= start + 2
                && (out[out.len() - 1] - out[out.len() - 2]).cross(*p - out[out.len() - 2]) <= 0.0
            {
                out.pop();
            }
            out.push(*p);
        }
        // The other side starts with it.
        out.pop();
    };
    side(&mut points.iter());
    side(&mut points.iter().rev());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::containment::point_in_ring;

    fn line(points: &[(f64, f64)]) -> Vec<Point> {
        points.iter().map(|p| Point::new(p.0, p.1)).collect()
    }

    fn holds(open: &[Vec<Point>], closed: &[Vec<Point>], x: f64, y: f64) -> bool {
        touching_outlines(open, closed)
            .unwrap()
            .iter()
            .any(|r| point_in_ring(Point::new(x, y), r) == Some(true))
    }

    /// Four sides of a 20 x 10 mm card, each `gap` short at its end, or as
    /// much too long when it is negative.
    fn card(gap: f64) -> Vec<Vec<Point>> {
        vec![
            line(&[(0.0, 0.0), (20.0 - gap, 0.0)]),
            line(&[(20.0, 10.0 - gap), (20.0, 0.0)]),
            line(&[(20.0, 10.0), (gap, 10.0)]),
            line(&[(0.0, gap), (0.0, 10.0)]),
        ]
    }

    #[test]
    fn lines_that_meet_or_cross_hold_a_piece() {
        for gap in [0.0, 0.5, 1.0, -0.9, -5.0] {
            let lines = card(gap);
            assert_eq!(touching_outlines(&lines, &[]).unwrap().len(), 1, "{gap}");
            assert!(holds(&lines, &[], 10.0, 5.0), "{gap}");
            assert!(!holds(&lines, &[], 40.0, 5.0), "{gap}");
        }
        assert!(!holds(&card(1.2), &[], 10.0, 5.0));
    }

    #[test]
    fn a_line_that_ends_on_a_closed_one_takes_it_in() {
        let base = [line(&[(0.0, 0.0), (20.0, 0.0), (20.0, 10.0), (0.0, 10.0)])];
        let flap = [line(&[
            (2.0, 10.5),
            (4.0, 25.0),
            (16.0, 25.0),
            (18.0, 10.5),
        ])];
        assert!(holds(&flap, &base, 10.0, 18.0));
        // Closed lines alone say what they keep themselves.
        assert_eq!(touching_outlines(&[], &base), Some(Vec::new()));
        let far = [line(&[(0.0, 12.0), (20.0, 14.0)])];
        assert_eq!(touching_outlines(&far, &base), Some(Vec::new()));
    }

    #[test]
    fn a_line_alone_holds_a_piece_only_when_it_comes_back() {
        for (what, points, want) in [
            ("a score line", vec![(0.0, 0.0), (50.0, 3.0)], false),
            (
                "a corner",
                vec![(0.0, 0.0), (20.0, 0.0), (20.0, 10.0)],
                false,
            ),
            (
                "nearly closed",
                vec![
                    (0.0, 0.0),
                    (20.0, 0.0),
                    (20.0, 10.0),
                    (0.0, 10.0),
                    (0.0, 0.8),
                ],
                true,
            ),
            (
                "open by 2 mm",
                vec![
                    (0.0, 0.0),
                    (20.0, 0.0),
                    (20.0, 10.0),
                    (0.0, 10.0),
                    (0.0, 2.0),
                ],
                false,
            ),
            (
                "a lasso",
                vec![
                    (-5.0, 0.0),
                    (20.0, 0.0),
                    (20.0, 10.0),
                    (0.0, 10.0),
                    (0.0, -8.0),
                ],
                true,
            ),
        ] {
            assert_eq!(holds(&[line(&points)], &[], 10.0, 5.0), want, "{what}");
            // The same line of two steps, once backwards.
            let back: Vec<Point> = line(&points).into_iter().rev().collect();
            assert_eq!(
                holds(&[line(&points), back], &[], 10.0, 5.0),
                want,
                "{what}"
            );
        }
        // Tight curves are near themselves everywhere and hold nothing.
        let wave: Vec<(f64, f64)> = (0..200)
            .map(|i| f64::from(i) * 0.1)
            .map(|x| (x, 2.0 + 0.4 * (x * 4.0).sin()))
            .collect();
        assert_eq!(touching_outlines(&[line(&wave)], &[]), Some(Vec::new()));
    }

    #[test]
    fn too_much_work_has_no_answer() {
        let lines: Vec<Vec<Point>> = (0..4000)
            .map(|i| line(&[(0.0, 0.0), (20.0, f64::from(i) * 1e-3)]))
            .collect();
        assert_eq!(touching_outlines(&lines, &[]), None);
        assert_eq!(
            touching_outlines(&[line(&[(0.0, 0.0), (1e9, 1.0)])], &[]),
            None
        );
        let broken = [line(&[(f64::NAN, 0.0), (1.0, 1.0)])];
        assert_eq!(touching_outlines(&broken, &[]), Some(Vec::new()));
    }
}
