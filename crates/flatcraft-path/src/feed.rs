//! Banded monotonic feed (Task 7, R8).
//!
//! Without a mat the sheet is held by the rollers and the feed motor moves
//! it back and forth. Long moves against the feed direction (y) wear the
//! grip and drift the sheet. With feed bands the cut order finishes a strip
//! of the sheet before it starts the next one, so the head never goes back
//! more than a band and one path.
//!
//! A path belongs to the band of its **maximum** y. A child lies inside its
//! parent, so its maximum y is never larger and it lands in the same or an
//! earlier band: every child still comes before its parent. The minimum y
//! would not give that.
//!
//! On a roll whose feed axis is mirrored the feed runs the other way
//! ([`FeedDirection::Up`]): the bands count from the origin below the
//! design, and "largest y" reads "farthest from the origin".
//!
//! The bound is for the ordered paths: the head goes back at most a band
//! plus the tallest path. Overcut can add up to the overcut length (0.5 mm
//! by default) on top, and passes repeat a path in place, so they add no
//! backtrack.
//!
//! With the OutlinesLast strategy bands win over the outlines-last rule. A hole
//! whose outer ring lies in a later band is cut as an outline of its own
//! band: last in that band, not early.

use crate::containment::ContainmentTree;
use crate::plan::Toolpath;

/// The height of one feed band, in millimetres.
pub const BAND_MM: f64 = 50.0;

/// Which way the feed runs over the design, for the bands.
///
/// `Down` (the usual case): the plotter starts at the top of the design
/// and the feed moves on toward larger y, so the bands count from y = 0
/// down. `Up`: the feed origin lies at `origin_y`, below the design (a
/// roll whose feed axis is mirrored, hpgl.md section 2), and the feed
/// moves on toward smaller y, so the bands count from `origin_y` up and
/// the part of the design nearest the origin is cut first.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum FeedDirection {
    #[default]
    Down,
    Up {
        origin_y: f64,
    },
}

impl FeedDirection {
    /// How far along the feed `y` lies: its distance from where the
    /// bands start.
    pub fn depth(self, y: f64) -> f64 {
        match self {
            FeedDirection::Down => y,
            FeedDirection::Up { origin_y } => origin_y - y,
        }
    }

    /// The y that lies `depth` along the feed: the inverse of
    /// [`FeedDirection::depth`].
    pub fn y_at(self, depth: f64) -> f64 {
        match self {
            FeedDirection::Down => depth,
            FeedDirection::Up { origin_y } => origin_y - depth,
        }
    }
}

/// The band of a feed `depth` ([`FeedDirection::depth`]): before the
/// start of the bands (and not finite) is band 0.
pub fn band_at(depth: f64) -> usize {
    if depth.is_finite() && depth > 0.0 {
        (depth / BAND_MM).floor() as usize
    } else {
        0
    }
}

/// The feed band of `t` with the feed down ([`band_in`]): floor of its
/// largest y over [`BAND_MM`]. Paths above y = 0 (and any not finite) are
/// in band 0.
pub fn band_of(t: &Toolpath) -> usize {
    band_in(t, FeedDirection::Down)
}

/// The feed band of `t` with the feed running `feed`: by its point
/// farthest along the feed.
pub fn band_in(t: &Toolpath, feed: FeedDirection) -> usize {
    let far = t
        .points
        .iter()
        .map(|p| feed.depth(p.y))
        .filter(|d| d.is_finite())
        .fold(f64::NEG_INFINITY, f64::max);
    band_at(far)
}

/// The band of every path with the feed down ([`bands_in`]).
pub fn bands(paths: &[Toolpath], tree: &ContainmentTree) -> Vec<usize> {
    bands_in(paths, tree, FeedDirection::Down)
}

/// The band of every path with the feed running `feed`. A path never
/// lies in a later band than a ring around it: a child that pokes a hair
/// out of its parent's band (a tolerance, an overcut) moves to the
/// parent's band instead of after it.
pub fn bands_in(paths: &[Toolpath], tree: &ContainmentTree, feed: FeedDirection) -> Vec<usize> {
    let mut band: Vec<usize> = paths.iter().map(|t| band_in(t, feed)).collect();
    let own = band.clone();
    for u in 0..band.len() {
        let mut at = tree.parent.get(u).copied().flatten();
        // The tree is a forest; the bound only guards a malformed input.
        let mut guard = band.len();
        while let Some(p) = at.filter(|_| guard > 0) {
            band[u] = band[u].min(own[p]);
            at = tree.parent.get(p).copied().flatten();
            guard -= 1;
        }
    }
    band
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::containment::{self, KeepMode};
    use crate::order::order;
    use crate::plan::{PathRef, PipelineSettings};
    use crate::strategy::StrategySettings;
    use flatcraft_core::document::{CutStrategy, ObjectId};
    use kurbo::{Point, Rect};

    fn ring(id: u64, x0: f64, y0: f64, x1: f64, y1: f64) -> Toolpath {
        Toolpath::new(
            [(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)]
                .iter()
                .map(|&p| p.into())
                .collect(),
            true,
            PathRef {
                object: ObjectId(id),
                path_index: 0,
            },
        )
    }

    fn settings(strategy: CutStrategy, monotonic_feed: bool) -> PipelineSettings {
        PipelineSettings {
            monotonic_feed,
            strategy: StrategySettings::for_strategy(strategy),
            ..PipelineSettings::with_defaults(
                Rect::new(-1000.0, -1000.0, 1000.0, 1000.0),
                Point::ZERO,
            )
        }
    }

    fn run(paths: Vec<Toolpath>, s: &PipelineSettings) -> Vec<Toolpath> {
        let tree = containment::build(&paths);
        let mut paths = paths;
        for (i, t) in paths.iter_mut().enumerate() {
            t.keep = containment::keep_side(&tree, i, t.closed, KeepMode::Pieces);
        }
        order(paths, &tree, s.home, s)
    }

    fn ids(out: &[Toolpath]) -> Vec<u64> {
        out.iter().map(|t| t.source.object.0).collect()
    }

    /// A deterministic generator (an LCG), so every runner sees one layout.
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self, lo: f64, hi: f64) -> f64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            lo + ((self.0 >> 11) as f64 / (1u64 << 53) as f64) * (hi - lo)
        }
    }

    /// Random pieces over 0..300 x 0..400 mm, a third of them with a hole.
    fn layout(seed: u64) -> Vec<Toolpath> {
        let mut rng = Lcg(seed);
        let mut paths = Vec::new();
        for i in 0..60u64 {
            let (x, y) = (rng.next(0.0, 260.0), rng.next(0.0, 360.0));
            let (w, h) = (rng.next(6.0, 40.0), rng.next(6.0, 40.0));
            paths.push(ring(2 * i + 1, x, y, x + w, y + h));
            if i % 3 == 0 {
                paths.push(ring(2 * i + 2, x + 2.0, y + 2.0, x + w - 2.0, y + h - 2.0));
            }
        }
        paths
    }

    /// The largest drop of the head against the feed direction: how far
    /// below the farthest y it has been so far it goes, over every travel
    /// and cut vertex (both are straight between vertices).
    fn backtrack(out: &[Toolpath], start: Point) -> f64 {
        let (mut top, mut worst) = (start.y, 0.0f64);
        for p in out.iter().flat_map(|t| t.points.iter()) {
            top = top.max(p.y);
            worst = worst.max(top - p.y);
        }
        worst
    }

    fn tallest(paths: &[Toolpath]) -> f64 {
        paths
            .iter()
            .map(|t| {
                let ys = t.points.iter().map(|p| p.y);
                ys.clone().fold(f64::MIN, f64::max) - ys.fold(f64::MAX, f64::min)
            })
            .fold(0.0, f64::max)
    }

    #[test]
    fn band_budgets_add_up_and_no_real_band_gets_zero() {
        use crate::order::band_budgets;
        for budget in [4_000_000u64, 10, 3] {
            let sizes = [1usize, 2, 1, 50, 3, 2];
            let b = band_budgets(budget, &sizes);
            assert_eq!(b.len(), sizes.len());
            if budget >= 1000 {
                assert_eq!(b.iter().sum::<u64>(), budget);
            }
            for (n, share) in sizes.iter().zip(&b) {
                assert!(*n < 2 || *share >= 1, "budget {budget}: {sizes:?} {b:?}");
            }
        }
    }

    #[test]
    fn band_of_uses_the_maximum_y() {
        assert_eq!(band_of(&ring(1, 0.0, 10.0, 5.0, 49.0)), 0);
        assert_eq!(band_of(&ring(1, 0.0, 10.0, 5.0, 50.0)), 1);
        assert_eq!(band_of(&ring(1, 0.0, 10.0, 5.0, 120.0)), 2);
        assert_eq!(band_of(&ring(1, 0.0, -30.0, 5.0, -10.0)), 0);
    }

    #[test]
    fn band_up_the_feed_uses_the_distance_from_the_origin() {
        let up = FeedDirection::Up { origin_y: 400.0 };
        // Its far end from the origin: 400 - 10 = 390.
        assert_eq!(band_in(&ring(1, 0.0, 10.0, 5.0, 49.0), up), 7);
        assert_eq!(band_in(&ring(1, 0.0, 351.0, 5.0, 390.0), up), 0);
        assert_eq!(band_in(&ring(1, 0.0, 350.0, 5.0, 390.0), up), 1);
        assert_eq!(band_in(&ring(1, 0.0, 410.0, 5.0, 420.0), up), 0);
        let down = FeedDirection::Down;
        for t in [
            ring(1, 0.0, 10.0, 5.0, 120.0),
            ring(2, 0.0, -30.0, 5.0, -10.0),
        ] {
            assert_eq!(band_in(&t, down), band_of(&t));
        }
    }

    /// The largest drop of the head back toward an origin at `origin_y`
    /// below the design: the mirror image of [`backtrack`].
    fn backtrack_up(out: &[Toolpath], start: Point, origin_y: f64) -> f64 {
        let flip = |p: Point| Point::new(p.x, origin_y - p.y);
        let mirrored: Vec<Toolpath> = out
            .iter()
            .map(|t| {
                let mut t = t.clone();
                t.points = t.points.iter().map(|p| flip(*p)).collect();
                t
            })
            .collect();
        backtrack(&mirrored, flip(start))
    }

    #[test]
    fn with_the_feed_up_the_bottom_is_cut_first_and_the_head_goes_one_way() {
        let origin_y = 410.0;
        for seed in [1, 7, 42] {
            let paths = layout(seed);
            let bound = BAND_MM + tallest(&paths);
            let s = PipelineSettings {
                feed: FeedDirection::Up { origin_y },
                home: Point::new(300.0, origin_y),
                ..settings(CutStrategy::Quality, true)
            };
            let out = run(paths.clone(), &s);
            assert_eq!(out.len(), paths.len());
            let up = backtrack_up(&out, s.home, origin_y);
            assert!(up <= bound, "seed {seed}: {up} > {bound}");
            // The first cut lies in the band nearest the origin.
            let first = band_in(&out[0], s.feed);
            assert!(
                out.iter().all(|t| band_in(t, s.feed) >= first),
                "seed {seed}"
            );
            // A feed down the sheet would go back far more.
            let down = run(
                paths,
                &PipelineSettings {
                    home: s.home,
                    ..settings(CutStrategy::Quality, true)
                },
            );
            assert!(backtrack_up(&down, s.home, origin_y) > bound, "seed {seed}");
        }
    }

    /// Measures the head, not the band rule: over the whole head path
    /// (travel and cut) it never goes back more than a band plus the
    /// tallest path.
    #[test]
    fn head_feed_backtrack_is_bounded() {
        for seed in [1, 7, 42] {
            let paths = layout(seed);
            let bound = BAND_MM + tallest(&paths);
            let s = settings(CutStrategy::Quality, true);
            let out = run(paths.clone(), &s);
            assert_eq!(out.len(), paths.len());
            let banded = backtrack(&out, s.home);
            assert!(banded <= bound, "seed {seed}: {banded} > {bound}");
            // The measure can tell: without bands the head goes back more.
            let plain = run(paths, &settings(CutStrategy::Quality, false));
            assert!(
                backtrack(&plain, s.home) > bound,
                "seed {seed}: the layout does not need bands"
            );
        }
    }

    #[test]
    fn children_still_come_first_with_bands() {
        for seed in [3, 9] {
            let paths = layout(seed);
            let tree = containment::build(&paths);
            for strategy in [CutStrategy::Quality, CutStrategy::OutlinesLast] {
                let out = run(paths.clone(), &settings(strategy, true));
                let at = |id: u64| ids(&out).iter().position(|&x| x == id).unwrap();
                for (c, parent) in tree.parent.iter().enumerate() {
                    if let Some(p) = parent {
                        let (cid, pid) = (paths[c].source.object.0, paths[*p].source.object.0);
                        assert!(
                            at(cid) < at(pid),
                            "seed {seed}: {cid} after its parent {pid}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_child_above_its_parents_band_moves_to_it() {
        // The hole pokes 1 mm over the band edge of its ring (a tree built by
        // hand: real geometry cannot do that, a tolerance can).
        let paths = vec![
            ring(1, 0.0, 10.0, 40.0, 49.5),
            ring(2, 5.0, 12.0, 30.0, 50.5),
        ];
        let tree = ContainmentTree {
            parent: vec![None, Some(0)],
            children: vec![vec![1], vec![]],
            roots: vec![0],
            depth: vec![0, 1],
            own_depth: vec![0, 1],
        };
        assert_eq!(band_of(&paths[1]), 1);
        assert_eq!(bands(&paths, &tree), vec![0, 0]);
    }

    #[test]
    fn outlines_last_with_bands_orders_per_band() {
        // Band 0: two pieces with a hole each; band 1: one piece with a hole.
        // Ids: pieces 1, 2, 5; holes 3, 4, 6.
        let paths = vec![
            ring(1, 0.0, 0.0, 30.0, 30.0),
            ring(2, 100.0, 0.0, 130.0, 30.0),
            ring(3, 5.0, 5.0, 10.0, 10.0),
            ring(4, 105.0, 5.0, 110.0, 10.0),
            ring(5, 0.0, 60.0, 30.0, 90.0),
            ring(6, 5.0, 65.0, 10.0, 70.0),
        ];
        let out = run(paths, &settings(CutStrategy::OutlinesLast, true));
        let order = ids(&out);
        let at = |id: u64| order.iter().position(|&x| x == id).unwrap();
        for (band0, band1) in [(1, 5), (2, 6), (3, 5), (4, 6), (1, 6), (2, 5)] {
            assert!(at(band0) < at(band1), "{order:?}: bands win");
        }
        for (hole, piece) in [(3, 1), (3, 2), (4, 1), (4, 2), (6, 5)] {
            assert!(at(hole) < at(piece), "{order:?}: outlines last in a band");
        }
    }
}
