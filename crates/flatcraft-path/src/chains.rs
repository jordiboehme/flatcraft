//! Closed shapes drawn as several open lines: a card drawn as four lines
//! holds a piece as one closed outline does, but no ring says so.

use std::collections::{HashMap, HashSet, VecDeque};

use kurbo::Point;

use crate::containment::bbox;

/// Line ends this near each other belong together, mm.
pub const CHAIN_GAP_MM: f64 = 1.0;

/// The most pairs of ends looked at, and the most points of all rings.
/// Beyond it there is no answer.
const MAX_WORK: usize = 1_000_000;

/// A ring no wider or no higher than this holds nothing, mm.
const THIN_MM: f64 = 1.0;

/// Rings that together hold every place the open `lines` enclose, when ends
/// within [`CHAIN_GAP_MM`] of each other are joined. `None` when that takes
/// too much work.
///
/// The lines are the edges of a graph and the joined ends its corners. Every
/// loop in it is a sum of the loops that one edge closes in a spanning tree,
/// and what lies inside a sum lies inside one of its parts. So these loops
/// are enough, whatever branches off them.
pub fn closed_chains(lines: &[Vec<Point>]) -> Option<Vec<Vec<Point>>> {
    let micrometres = |p: Point| ((p.x * 1e3).round() as i64, (p.y * 1e3).round() as i64);
    let mut seen = HashSet::new();
    let lines: Vec<&[Point]> = lines
        .iter()
        .map(Vec::as_slice)
        .filter(|l| l.len() > 1 && l.iter().all(|p| p.is_finite()))
        // The same line twice encloses nothing.
        .filter(|l| {
            let there: Vec<_> = l.iter().map(|p| micrometres(*p)).collect();
            let back: Vec<_> = there.iter().rev().copied().collect();
            seen.insert(there.min(back))
        })
        .collect();

    // Ends `2 i` and `2 i + 1` are those of line `i`.
    let ends: Vec<Point> = lines.iter().flat_map(|l| [l[0], l[l.len() - 1]]).collect();
    let mut work = 0;
    let corner = joined(&ends, &mut work)?;
    let mut edges_at: Vec<Vec<usize>> = vec![Vec::new(); ends.len()];
    for i in 0..lines.len() {
        edges_at[corner[2 * i]].push(i);
        edges_at[corner[2 * i + 1]].push(i);
    }

    // The tree: the edge to each corner's parent, and how deep it is.
    let mut up: Vec<Option<(usize, usize)>> = vec![None; ends.len()];
    let mut depth = vec![usize::MAX; ends.len()];
    let mut in_tree = vec![false; lines.len()];
    for root in 0..ends.len() {
        if edges_at[root].is_empty() || depth[root] != usize::MAX {
            continue;
        }
        depth[root] = 0;
        let mut queue = VecDeque::from([root]);
        while let Some(at) = queue.pop_front() {
            for &i in &edges_at[at] {
                let (a, b) = (corner[2 * i], corner[2 * i + 1]);
                let next = if a == at { b } else { a };
                if depth[next] == usize::MAX {
                    depth[next] = depth[at] + 1;
                    up[next] = Some((at, i));
                    in_tree[i] = true;
                    queue.push_back(next);
                }
            }
        }
    }

    // Line `i` from the corner `from` to its other one, through the corners'
    // own points, so that every loop uses the same way.
    let walk = |out: &mut Vec<Point>, i: usize, from: usize| {
        out.push(ends[from]);
        if corner[2 * i] == from {
            out.extend(lines[i]);
        } else {
            out.extend(lines[i].iter().rev());
        }
    };
    let mut rings = Vec::new();
    for i in (0..lines.len()).filter(|i| !in_tree[*i]) {
        let (start, end) = (corner[2 * i], corner[2 * i + 1]);
        let mut ring = Vec::new();
        walk(&mut ring, i, start);
        // Both sides up to where they meet.
        let (mut a, mut b) = (end, start);
        let mut down = Vec::new();
        while a != b {
            if depth[a] >= depth[b] {
                let (parent, edge) = up[a]?;
                walk(&mut ring, edge, a);
                a = parent;
            } else {
                let (parent, edge) = up[b]?;
                down.push((parent, edge));
                b = parent;
            }
            if work + ring.len() + down.len() > MAX_WORK {
                return None;
            }
        }
        for (from, edge) in down.into_iter().rev() {
            walk(&mut ring, edge, from);
        }
        work += ring.len();
        if work > MAX_WORK {
            return None;
        }
        if bbox(&ring).is_some_and(|b| b.width().min(b.height()) > THIN_MM) {
            rings.push(ring);
        }
    }
    Some(rings)
}

/// For each of `ends` the first one it belongs together with, over any
/// number of steps of [`CHAIN_GAP_MM`].
fn joined(ends: &[Point], work: &mut usize) -> Option<Vec<usize>> {
    fn root(of: &mut [usize], mut i: usize) -> usize {
        while of[i] != i {
            of[i] = of[of[i]];
            i = of[i];
        }
        i
    }
    let cell = |v: f64| (v / CHAIN_GAP_MM).floor() as i64;
    let mut cells: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let mut of: Vec<usize> = (0..ends.len()).collect();
    for (i, p) in ends.iter().enumerate() {
        let (col, row) = (cell(p.x), cell(p.y));
        for c in col.saturating_sub(1)..=col.saturating_add(1) {
            for r in row.saturating_sub(1)..=row.saturating_add(1) {
                for &j in cells.get(&(c, r)).map_or(&[][..], Vec::as_slice) {
                    *work += 1;
                    if *work > MAX_WORK {
                        return None;
                    }
                    // Room for the last bits of a gap of exactly that much.
                    if p.distance(ends[j]) <= CHAIN_GAP_MM + 1e-6 {
                        let (a, b) = (root(&mut of, i), root(&mut of, j));
                        of[a.max(b)] = a.min(b);
                    }
                }
            }
        }
        cells.entry((col, row)).or_default().push(i);
    }
    Some((0..ends.len()).map(|i| root(&mut of, i)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::containment::point_in_ring;

    fn line(points: &[(f64, f64)]) -> Vec<Point> {
        points.iter().map(|p| Point::new(p.0, p.1)).collect()
    }

    fn holds(lines: &[Vec<Point>], x: f64, y: f64) -> bool {
        closed_chains(lines)
            .unwrap()
            .iter()
            .any(|r| point_in_ring(Point::new(x, y), r) == Some(true))
    }

    /// Four sides of a 20 x 10 mm card, each `gap` short at its end, drawn
    /// in mixed directions.
    fn card(gap: f64) -> Vec<Vec<Point>> {
        vec![
            line(&[(0.0, 0.0), (20.0 - gap, 0.0)]),
            line(&[(20.0, 10.0 - gap), (20.0, 0.0)]),
            line(&[(20.0, 10.0), (gap, 10.0)]),
            line(&[(0.0, gap), (0.0, 10.0)]),
        ]
    }

    #[test]
    fn four_lines_that_meet_hold_a_piece() {
        for gap in [0.0, 0.5, 1.0] {
            let lines = card(gap);
            assert_eq!(closed_chains(&lines).unwrap().len(), 1, "gap {gap}");
            assert!(holds(&lines, 10.0, 5.0), "gap {gap}");
            assert!(!holds(&lines, 30.0, 5.0), "gap {gap}");
        }
    }

    #[test]
    fn a_wide_gap_or_a_missing_side_holds_nothing() {
        assert!(closed_chains(&card(1.2)).unwrap().is_empty());
        assert!(closed_chains(&card(0.0)[1..]).unwrap().is_empty());
        assert!(closed_chains(&[]).unwrap().is_empty());
    }

    #[test]
    fn one_line_back_to_its_start_holds_a_piece() {
        let lines = [line(&[
            (0.0, 0.0),
            (20.0, 0.0),
            (20.0, 10.0),
            (0.0, 10.0),
            (0.0, 0.8),
        ])];
        assert!(holds(&lines, 10.0, 5.0));
    }

    #[test]
    fn branches_and_doubles_hide_nothing() {
        // A line across the middle, a loose end at a corner, and each side
        // twice, once backwards.
        let mut lines = vec![
            line(&[(0.0, 0.0), (10.0, 0.0)]),
            line(&[(10.0, 0.0), (20.0, 0.0)]),
            line(&[(20.0, 0.0), (20.0, 10.0)]),
            line(&[(20.0, 10.0), (10.0, 10.0)]),
            line(&[(10.0, 10.0), (0.0, 10.0)]),
            line(&[(0.0, 10.0), (0.0, 0.0)]),
            line(&[(10.0, 0.0), (10.0, 10.0)]),
            line(&[(20.0, 0.0), (40.0, 0.0)]),
        ];
        let back: Vec<Vec<Point>> = lines
            .iter()
            .map(|l| l.iter().rev().copied().collect())
            .collect();
        lines.extend(back);
        assert_eq!(closed_chains(&lines).unwrap().len(), 2);
        for x in [5.0, 15.0] {
            assert!(holds(&lines, x, 5.0), "{x}");
        }
        assert!(!holds(&lines, 30.0, 5.0));
    }

    #[test]
    fn too_much_work_has_no_answer() {
        // Every line starts at one point.
        let lines: Vec<Vec<Point>> = (0..2000)
            .map(|i| line(&[(0.0, 0.0), (0.1, f64::from(i) * 1e-3)]))
            .collect();
        assert_eq!(closed_chains(&lines), None);
        // Broken numbers are no lines.
        let broken = [line(&[(f64::NAN, 0.0), (1.0, 1.0)])];
        assert_eq!(closed_chains(&broken), Some(Vec::new()));
    }
}
