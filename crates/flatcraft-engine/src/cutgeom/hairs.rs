//! Hairs: places where the edge of a shape runs out and back on itself
//! with no area between.
//!
//! Taking a neck away from a shape (`split_necks`) is a boolean, and it
//! rounds every point it makes. Along the neck's own edge the rounded
//! neck misses the shape by a millionth of a millimetre here and there,
//! and what is left between them stays part of the wide rest: a line out
//! and back, or one that still joins two parts the neck joined. The knife
//! would cut it twice, turning on the spot. What is seen of a shape beside
//! one in front that shares its edge has such lines too. [`without_hairs`]
//! takes them out and leaves every other point as it is.

use flatcraft_path::containment::point_in_ring;
use flatcraft_path::grid::{SegmentGrid, segment_distance};
use kurbo::Point;

use super::{Contour, signed_area};

/// Two edges this close lie on each other, mm: above the rounding of the
/// booleans, and a two-thousandth of the plotter's step, so no spike with
/// a width is ever taken for a hair.
const HAIR_MM: f64 = 1e-5;

/// Edges that lie on each other along less than this are the last bit of
/// a sharp corner, not a hair between two parts, mm.
const FACING_MM: f64 = 1e-3;

#[cfg(test)]
thread_local! {
    /// How many points the hair pass walked on this thread.
    pub(crate) static POINTS_WALKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn walked(_points: usize) {
    #[cfg(test)]
    POINTS_WALKED.with(|c| c.set(c.get() + _points));
}

/// `shape` (an outer contour and its holes) without its hairs. A hair
/// that joins two parts leaves two shapes, one across a frame opens it,
/// and a shape that is nothing but a hair is gone. Contours smaller than
/// `min_area` that come off are dropped, as the booleans drop them. A
/// shape without hairs comes back as it is, point for point.
pub(crate) fn without_hairs(mut shape: Vec<Contour>, min_area: f64) -> Vec<Vec<Contour>> {
    let Some(outer) = shape.first().map(|c| signed_area(c) >= 0.0) else {
        return Vec::new();
    };
    shape.iter_mut().for_each(drop_tips);
    let mut apart = false;
    // Every round makes the edge shorter by the hairs it finds, so this
    // ends. A second round is only for what the first one uncovers.
    while let Some(rings) = taken_apart(&shape) {
        shape = rings;
        shape.iter_mut().for_each(drop_tips);
        apart = true;
    }
    if !apart {
        if shape[0].len() < 3 {
            return Vec::new();
        }
        shape.retain(|c| c.len() >= 3);
        return vec![shape];
    }
    let (outers, holes): (Vec<Contour>, Vec<Contour>) = shape
        .into_iter()
        .filter(|c| c.len() >= 3 && signed_area(c).abs() >= min_area)
        .partition(|c| (signed_area(c) >= 0.0) == outer);
    with_their_holes(outers, holes)
}

/// Each contour of `outers` with the contours of `holes` that belong to it.
fn with_their_holes(outers: Vec<Contour>, holes: Vec<Contour>) -> Vec<Vec<Contour>> {
    let mut out: Vec<Vec<Contour>> = outers.into_iter().map(|c| vec![c]).collect();
    if out.len() < 2 {
        out.iter_mut().for_each(|s| s.extend(holes.iter().cloned()));
        return out;
    }
    let rings: Vec<Vec<Point>> = out
        .iter()
        .map(|s| s[0].iter().map(|p| Point::new(p[0], p[1])).collect())
        .collect();
    let size: Vec<f64> = out.iter().map(|s| signed_area(&s[0]).abs()).collect();
    for hole in holes {
        let inside = |ring: &Vec<Point>| {
            hole.iter()
                .find_map(|p| point_in_ring(Point::new(p[0], p[1]), ring))
                .unwrap_or(false)
        };
        // An island in the hole of a frame lies in the frame's outer contour
        // too, and so does a hole of the island: it belongs to the smallest
        // part around it.
        let holds = (0..rings.len()).filter(|&i| inside(&rings[i]));
        if let Some(i) = holds.min_by(|&a, &b| size[a].total_cmp(&size[b])) {
            out[i].push(hole);
        }
    }
    out
}

fn at(p: [f64; 2]) -> Point {
    Point::new(p[0], p[1])
}

fn close(a: [f64; 2], b: [f64; 2]) -> bool {
    at(a).distance(at(b)) <= HAIR_MM
}

/// True if the way `a`-`b`-`d` turns back on itself at `b`.
fn turns_back(a: [f64; 2], b: [f64; 2], d: [f64; 2]) -> bool {
    let (a, b, d) = (at(a), at(b), at(d));
    (b - a).dot(d - b) < 0.0
        && (segment_distance(d, a, b) <= HAIR_MM || segment_distance(a, b, d) <= HAIR_MM)
}

/// Takes the points at the end of a line out and back off the closed
/// contour `ring`, back to where it leaves the shape. The others stay, in
/// their order.
fn drop_tips(ring: &mut Contour) {
    let n = ring.len();
    let first = ring.first().copied();
    drop_tips_inside(ring);
    // Once more with the ends in the middle, for a tip across them.
    let half = ring.len() / 2;
    ring.rotate_left(half);
    let before = ring.len();
    drop_tips_inside(ring);
    if ring.len() == before {
        ring.rotate_right(half);
    } else if let Some(i) = ring.iter().position(|p| Some(*p) == first) {
        ring.rotate_left(i);
    }
    walked(2 * n);
}

/// [`drop_tips`] of the line `ring`, without the way from its last point
/// to its first.
fn drop_tips_inside(ring: &mut Contour) {
    let mut out: Contour = Vec::with_capacity(ring.len());
    for &p in ring.iter() {
        let mut dropped = false;
        while let Some(&tip) = out.last() {
            // A tip can be blunt: a few points on the same spot.
            let mut k = out.len() - 1;
            while k > 0 && out.len() - k < 4 && close(out[k - 1], tip) {
                k -= 1;
            }
            if k == 0 || !turns_back(out[k - 1], tip, p) {
                break;
            }
            out.truncate(k);
            dropped = true;
        }
        // Back where the line left: one point is enough.
        if dropped && out.last().is_some_and(|l| close(*l, p)) {
            continue;
        }
        out.push(p);
    }
    *ring = out;
}

/// How far the edges `e` and `f` run on each other, in opposite
/// directions, mm; 0 when they do not.
fn facing(e: [Point; 2], f: [Point; 2]) -> f64 {
    let long = e[0].distance(e[1]);
    if long < FACING_MM {
        return 0.0;
    }
    let along = (e[1] - e[0]) / long;
    // Where the ends of `f` lie along `e`, and how far beside it.
    let [from, to] = f.map(|p| ((p - e[0]).dot(along), (p - e[0]).cross(along)));
    if from.0 - to.0 < FACING_MM {
        return 0.0;
    }
    let (lo, hi) = (to.0.max(0.0), from.0.min(long));
    let beside = |t: f64| to.1 + (from.1 - to.1) * (t - to.0) / (from.0 - to.0);
    if hi - lo >= FACING_MM && beside(lo).abs() <= HAIR_MM && beside(hi).abs() <= HAIR_MM {
        hi - lo
    } else {
        0.0
    }
}

/// `rings` taken apart where two of their edges lie on each other in
/// opposite directions: instead of running along each other, the ends on
/// either side are joined, `p`-`q` and `r`-`u` to `p`-`u` and `r`-`q`. The
/// area stays the same. `None` when no two edges do.
fn taken_apart(rings: &[Contour]) -> Option<Vec<Contour>> {
    let points: Vec<Point> = rings.iter().flatten().map(|p| at(*p)).collect();
    let mut next: Vec<usize> = Vec::with_capacity(points.len());
    let mut prev: Vec<usize> = Vec::with_capacity(points.len());
    for r in rings {
        let (first, n) = (next.len(), r.len());
        next.extend((0..n).map(|k| first + (k + 1) % n));
        prev.extend((0..n).map(|k| first + (k + n - 1) % n));
    }
    walked(points.len());
    let mut grid = SegmentGrid::default();
    for (k, p) in points.iter().enumerate() {
        grid.insert(*p, points[next[k]], k);
    }
    // An edge is named by its first point, and used once.
    let mut used = vec![false; points.len()];
    let edges = next.clone();
    let mut found = false;
    for v in 0..points.len() {
        // Where two edges lie on each other, an end of one lies on the
        // other.
        for f in grid.tags_within(points[v], HAIR_MM) {
            for e in [v, prev[v]] {
                if e == f || used[e] || used[f] {
                    continue;
                }
                let edge = |k: usize| [points[k], points[edges[k]]];
                if facing(edge(e), edge(f)) > 0.0 {
                    next.swap(e, f);
                    (used[e], used[f]) = (true, true);
                    found = true;
                }
            }
        }
    }
    if !found {
        return None;
    }
    let mut seen = vec![false; points.len()];
    let mut out = Vec::new();
    for start in 0..points.len() {
        let mut ring = Contour::new();
        let mut k = start;
        while !seen[k] {
            seen[k] = true;
            ring.push([points[k].x, points[k].y]);
            k = next[k];
        }
        if !ring.is_empty() {
            out.push(ring);
        }
    }
    Some(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::{OverlayFill, boolean, split_necks};
    use super::*;

    const MIN_AREA: f64 = 1e-4;

    fn area(shapes: &[Vec<Contour>]) -> f64 {
        shapes.iter().flatten().map(|c| signed_area(c)).sum()
    }

    /// The length of all edges that lie on another one the other way
    /// round, each pair looked at.
    pub(crate) fn doubled(shapes: &[Vec<Contour>]) -> f64 {
        let edges: Vec<[Point; 2]> = shapes
            .iter()
            .flatten()
            .flat_map(|c| (0..c.len()).map(|k| [at(c[k]), at(c[(k + 1) % c.len()])]))
            .collect();
        let mut out = 0.0;
        for (i, e) in edges.iter().enumerate() {
            for f in &edges[..i] {
                out += facing(*e, *f);
            }
        }
        out
    }

    fn turned(c: &[[f64; 2]], deg: f64) -> Contour {
        let (s, k) = deg.to_radians().sin_cos();
        c.iter()
            .map(|p| [p[0] * k - p[1] * s, p[0] * s + p[1] * k])
            .collect()
    }

    /// An island in the hole of a frame, with a hole of its own: that one
    /// lies in both outer contours and belongs to the island.
    #[test]
    fn a_hole_belongs_to_the_smallest_part_around_it() {
        let square = |from: f64, to: f64| vec![[from, from], [to, from], [to, to], [from, to]];
        let hole = |from: f64, to: f64| square(from, to).into_iter().rev().collect::<Contour>();
        let (frame, island) = (square(0.0, 20.0), square(6.0, 14.0));
        let (big, small) = (hole(3.0, 17.0), hole(9.0, 11.0));
        for outers in [[&frame, &island], [&island, &frame]] {
            let out = with_their_holes(
                outers.map(Contour::clone).to_vec(),
                vec![small.clone(), big.clone()],
            );
            for shape in out {
                let want = if shape[0] == frame { &big } else { &small };
                assert_eq!((shape.len(), &shape[1]), (2, want));
            }
        }
    }

    #[test]
    fn a_line_out_and_back_goes_and_the_rest_stays() {
        let square = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        // Out of a corner, with a bend, sharp and blunt.
        let (far, bend) = ([14.0, 11.0], [12.0, 10.0]);
        let beside = |p: [f64; 2]| [p[0], p[1] + 1e-6];
        let sharp = [bend, far, beside(bend), [10.0, 10.0]];
        let blunt = [bend, far, beside(far), beside(bend), [10.0, 10.0]];
        for hair in [&sharp[..], &blunt[..]] {
            let mut ring = square.clone();
            ring.splice(3..3, hair.iter().copied());
            // Wherever the contour starts.
            for k in 0..ring.len() {
                for deg in [0.0, 33.0] {
                    let mut from = turned(&ring, deg);
                    from.rotate_left(k);
                    let out = without_hairs(vec![from], MIN_AREA);
                    assert_eq!((out.len(), out[0].len()), (1, 1));
                    let mut left = out[0][0].clone();
                    let want = turned(&square, deg);
                    let i = left.iter().position(|p| *p == want[0]).unwrap();
                    left.rotate_left(i);
                    assert_eq!(left, want, "start {k}");
                }
            }
        }
        // Only a hair: gone.
        let hair = vec![[0.0, 0.0], [5.0, 0.0], [9.0, 1.0], [5.0, 0.0]];
        assert!(without_hairs(vec![hair], MIN_AREA).is_empty());
    }

    #[test]
    fn a_thin_spike_with_area_stays_point_for_point() {
        for wide in [1e-4, 1e-3, 0.05] {
            let spike = vec![
                [0.0, 0.0],
                [10.0, 0.0],
                [10.0, 5.0],
                [15.0, 5.0 + wide / 2.0],
                [10.0, 5.0 + wide],
                [10.0, 10.0],
                [0.0, 10.0],
            ];
            let hole = vec![[2.0, 2.0], [2.0, 8.0], [8.0, 8.0], [8.0, 2.0]];
            let shape = vec![spike, hole];
            assert_eq!(without_hairs(shape.clone(), MIN_AREA), vec![shape]);
        }
    }

    #[test]
    fn a_hair_between_two_parts_lets_them_go() {
        // Two squares and a line of no width between them, there in one
        // edge and back in three.
        let ring = vec![
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 5.0],
            [20.0, 5.0],
            [20.0, 0.0],
            [30.0, 0.0],
            [30.0, 10.0],
            [20.0, 10.0],
            [20.0, 5.0],
            [17.0, 5.0],
            [12.0, 5.0],
            [10.0, 5.0],
            [10.0, 10.0],
            [0.0, 10.0],
        ];
        let hole = |x: f64| vec![[x, 2.0], [x, 8.0], [x + 6.0, 8.0], [x + 6.0, 2.0]];
        let shape = vec![ring, hole(2.0), hole(22.0)];
        let out = without_hairs(shape.clone(), MIN_AREA);
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(out.iter().all(|s| s.len() == 2), "each with its hole");
        assert!((area(&out) - area(&[shape])).abs() < 1e-9);
        assert_eq!(doubled(&out), 0.0);
    }

    #[test]
    fn a_hair_across_a_frame_opens_it() {
        let frame = vec![
            vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
            vec![[2.0, 2.0], [2.0, 8.0], [10.0, 8.0], [10.0, 2.0]],
        ];
        let out = without_hairs(frame.clone(), MIN_AREA);
        assert_eq!((out.len(), out[0].len()), (1, 1), "{out:?}");
        assert!((area(&out) - area(&[frame])).abs() < 1e-9);
        assert_eq!(doubled(&out), 0.0);
    }

    /// `n` blobs in a row, each joined to the next by a crooked bar far
    /// thinner than the knife.
    fn chain(n: usize, deg: f64, mut random: impl FnMut() -> f64) -> Vec<Contour> {
        let mut parts = Vec::new();
        let mut joint = [0.0, 0.0];
        for k in 0..n {
            let x = 8.0 * k as f64;
            parts.push(
                (0..24)
                    .map(|i| {
                        let a = f64::from(i) * std::f64::consts::TAU / 24.0;
                        let r = 2.0 + 0.6 * random();
                        [x + r * a.cos(), r * a.sin()]
                    })
                    .collect(),
            );
            if k > 0 {
                let mut top = vec![joint];
                for i in 1..6 {
                    let t = f64::from(i) / 6.0;
                    top.push([joint[0] + (x - joint[0]) * t, 0.8 * (random() - 0.5)]);
                }
                top.push([x, 0.0]);
                let w = 0.02 + 0.06 * random();
                let mut bar = top.clone();
                bar.extend(top.iter().rev().map(|p| [p[0], p[1] + w]));
                parts.push(bar);
            }
            joint = [x, 0.0];
        }
        parts.iter().map(|c| turned(c, deg)).collect()
    }

    pub(crate) fn random(mut seed: u64) -> impl FnMut() -> f64 {
        move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// Random chains: the wide rest has no hair, and with the necks it is
    /// still the shape. The hairs are there without this pass.
    #[test]
    fn the_wide_rest_of_random_shapes_has_no_hair() {
        let mut hairs = 0.0;
        for seed in 1..=60u64 {
            let mut r = random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
            let deg = 360.0 * r();
            for shape in boolean(&chain(5, deg, r), &[], OverlayFill::NonZero, 0.01) {
                let Some(split) = split_necks(&shape, 0.125, 0.01) else {
                    continue;
                };
                assert_eq!(doubled(&split.wide), 0.0, "seed {seed}");
                for c in split.wide.iter().flatten() {
                    let mut again = c.clone();
                    drop_tips(&mut again);
                    assert_eq!(&again, c, "seed {seed}");
                }
                let necks: f64 = split
                    .necks
                    .iter()
                    .map(|n| signed_area(&n.contour).abs())
                    .sum();
                let whole = area(std::slice::from_ref(&shape)).abs();
                let sum = area(&split.wide).abs() + necks;
                assert!((whole - sum).abs() < 1e-3, "seed {seed}: {whole} {sum}");
                // As the boolean leaves it.
                let cut: Vec<Contour> = split.necks.into_iter().map(|n| n.contour).collect();
                let raw = super::super::shape_without(&shape, &cut, 0.01);
                hairs += doubled(&raw);
                let had: std::collections::HashSet<[u64; 2]> = raw
                    .iter()
                    .flatten()
                    .flatten()
                    .map(|p| p.map(f64::to_bits))
                    .collect();
                assert!(
                    split
                        .wide
                        .iter()
                        .flatten()
                        .flatten()
                        .all(|p| had.contains(&p.map(f64::to_bits))),
                    "seed {seed}: no point moved"
                );
            }
        }
        assert!(hairs > 0.1, "the boolean leaves hairs: {hairs} mm");
    }

    /// Four times the design is about four times the work.
    #[test]
    fn the_pass_grows_with_the_points() {
        let work = |n: usize| {
            // One ring: blobs joined by lines of no width.
            let mut ring = Contour::new();
            for k in 0..n {
                let x = 10.0 * k as f64;
                ring.extend([[x, 5.0], [x, 0.0], [x + 6.0, 0.0], [x + 6.0, 5.0]]);
            }
            for k in (0..n).rev() {
                let x = 10.0 * k as f64;
                ring.extend([[x + 6.0, 5.0], [x + 6.0, 9.0], [x, 9.0], [x, 5.0]]);
            }
            POINTS_WALKED.set(0);
            let out = without_hairs(vec![ring], MIN_AREA);
            assert_eq!(out.len(), n);
            POINTS_WALKED.get()
        };
        let (small, large) = (work(50), work(200));
        assert!(large <= 5 * small, "{small} -> {large}");
    }
}
