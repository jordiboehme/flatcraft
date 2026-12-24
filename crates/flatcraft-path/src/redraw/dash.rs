//! The line of a dot that is longer than wide.
//!
//! An accent, a hyphen or a slanted dot is so small that its skeleton
//! follows the pixels more than the shape. Its outline says how it lies.

use kurbo::{Point, Vec2};

/// A piece at least this many times as long as wide is a line, else a dot.
const LONG: f64 = 1.3;

/// A straight piece fills at least this much of the shape a rubber band
/// around it would have. A tilde, a circumflex or a breve leaves more free.
const FULL: f64 = 0.92;

/// Edges at most this far from the main axis of a piece, degrees, are its
/// long sides and say how it lies: its tips can be cut at a slant.
const SIDE_DEG: f64 = 30.0;

/// The line along the piece with the outline `ring`, half its width short
/// of both tips. `None` when a straight line does not draw it: a round or a
/// square dot, however it is turned, because it is about as wide as long,
/// and a bent piece like a tilde, a circumflex or a breve.
pub fn dash(ring: &[[f64; 2]]) -> Option<[[f64; 2]; 2]> {
    let points: Vec<Point> = ring.iter().map(|p| Point::new(p[0], p[1])).collect();
    let edges = || {
        let next = points.iter().cycle().skip(1);
        points.iter().copied().zip(next.copied())
    };
    let first = *points.first()?;
    // Its area, its middle and how the area lies around the middle, summed
    // over the triangles from the first point to each edge.
    let mut area = 0.0;
    let mut sum = Vec2::ZERO;
    let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
    for (a, b) in edges() {
        let (a, b) = (a - first, b - first);
        let part = a.cross(b) / 2.0;
        area += part;
        sum += (a + b) * (part / 3.0);
        xx += part / 6.0 * (a.x * a.x + a.x * b.x + b.x * b.x);
        yy += part / 6.0 * (a.y * a.y + a.y * b.y + b.y * b.y);
        xy += part / 12.0 * (2.0 * a.x * a.y + 2.0 * b.x * b.y + a.x * b.y + b.x * a.y);
    }
    let middle = sum / area;
    let (xx, yy) = (
        xx / area - middle.x * middle.x,
        yy / area - middle.y * middle.y,
    );
    let xy = xy / area - middle.x * middle.y;
    let axis = Vec2::from_angle((2.0 * xy).atan2(xx - yy) / 2.0);
    let sides = edges().fold(Vec2::ZERO, |sum, (a, b)| {
        let edge = b - a;
        let along = edge.dot(axis);
        if along.abs() >= SIDE_DEG.to_radians().cos() * edge.hypot() {
            sum + edge * along.signum()
        } else {
            sum
        }
    });
    let u = if sides.hypot() > 0.0 {
        sides.normalize()
    } else {
        axis
    };
    // From tip to tip through the middle, and how wide it is across.
    let middle = first + middle;
    let (mut from, mut to) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut left, mut right) = (0.0_f64, 0.0_f64);
    for (a, b) in edges() {
        let (a, b) = (a - middle, b - middle);
        let (p, q) = (u.cross(a), u.cross(b));
        (left, right) = (left.max(p), right.min(p));
        if (p > 0.0) != (q > 0.0) {
            let at = a.lerp(b, p / (p - q)).dot(u);
            (from, to) = (from.min(at), to.max(at));
        }
    }
    let width = left - right;
    let ends = [
        middle + u * (from + width / 2.0),
        middle + u * (to - width / 2.0),
    ];
    let straight = area.abs() >= FULL * area_around(&points);
    // Not true either when the numbers say nothing.
    (to - from >= LONG * width && width > 0.0 && straight && ends.iter().all(|p| p.is_finite()))
        .then(|| ends.map(|p| [p.x, p.y]))
}

/// The area of the smallest shape without hollows around `points`, what a
/// rubber band around them would hold.
fn area_around(points: &[Point]) -> f64 {
    let mut sorted = points.to_vec();
    sorted.sort_by(|p, q| p.x.total_cmp(&q.x).then(p.y.total_cmp(&q.y)));
    // The lower side from left to right, then the upper side back. A point
    // where the band would turn the wrong way lies inside it.
    let side = |points: &mut dyn Iterator<Item = &Point>| {
        let mut band: Vec<Point> = Vec::new();
        for &p in points {
            while let [.., a, b] = band[..]
                && (b - a).cross(p - b) <= 0.0
            {
                band.pop();
            }
            band.push(p);
        }
        band
    };
    let mut band = side(&mut sorted.iter());
    band.extend(side(&mut sorted.iter().rev()));
    let first = band[0];
    let part = |p: &[Point]| (p[0] - first).cross(p[1] - first) / 2.0;
    band.windows(2).map(part).sum()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{along_across, circle, turned};
    use super::*;
    use std::f64::consts::FRAC_PI_2;

    /// `ring` turned by `deg` gives the line from `a` to `b` before the turn.
    fn is_line(ring: &[[f64; 2]], deg: f64, a: [f64; 2], b: [f64; 2]) {
        let mut line = dash(&turned(ring, deg))
            .unwrap()
            .map(|p| along_across(p, deg));
        line.sort_by(|p, q| p[0].total_cmp(&q[0]));
        for (p, q) in line.iter().zip([a, b]) {
            let off = (p[0] - q[0]).hypot(p[1] - q[1]);
            assert!(off < 1e-9, "{deg}: {line:?}");
        }
    }

    #[test]
    fn an_accent_keeps_its_slant() {
        // 1 wide, 2 long, and it does not matter which way round it goes.
        let mut bar = vec![[0.0, 0.0], [2.0, 0.0], [2.0, 1.0], [0.0, 1.0]];
        for _ in 0..2 {
            for deg in [60.0, 0.0, 45.0, 90.0, 120.0] {
                is_line(&bar, deg, [0.5, 0.5], [1.5, 0.5]);
            }
            bar.reverse();
        }
    }

    #[test]
    fn an_accent_with_level_tips_keeps_its_slant() {
        // Cut at 45 degrees at both tips: its area leans, its sides do not.
        let bar = [[0.0, 0.0], [2.0, 0.0], [3.0, 1.0], [1.0, 1.0]];
        for deg in [60.0, -45.0] {
            is_line(&bar, deg, [1.0, 0.5], [2.0, 0.5]);
        }
    }

    #[test]
    fn a_tapered_accent_has_its_line_in_the_middle() {
        let wedge = [[0.0, 0.0], [3.0, 0.3], [3.0, 0.7], [0.0, 1.0]];
        is_line(&wedge, 60.0, [0.5, 0.5], [2.5, 0.5]);
    }

    #[test]
    fn a_square_dot_is_no_dash() {
        let square = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        for deg in [0.0, 20.0, 45.0] {
            assert_eq!(dash(&turned(&square, deg)), None, "{deg}");
        }
        assert_eq!(dash(&circle(1.0, 40, 1.0)), None);
        // The limit is 1.3 times.
        let bar = |long: f64| [[0.0, 0.0], [long, 0.0], [long, 1.0], [0.0, 1.0]];
        assert_eq!(dash(&bar(1.29)), None);
        assert!(dash(&bar(1.31)).is_some());
        let oval: Vec<_> = circle(1.0, 40, 1.0)
            .iter()
            .map(|p| [1.2 * p[0], p[1]])
            .collect();
        assert_eq!(dash(&oval), None);
    }

    #[test]
    fn a_bent_piece_is_no_dash() {
        // A band 1 thick across, 4 long, whose middle runs along `y`.
        let band = |y: &dyn Fn(f64) -> f64| -> Vec<[f64; 2]> {
            let at = |i: u32| f64::from(i) / 10.0;
            let below = (0..=40).map(|i| [at(i), y(at(i)) - 0.5]);
            let above = (0..=40).rev().map(|i| [at(i), y(at(i)) + 0.5]);
            below.chain(above).collect()
        };
        let tilde = band(&|x| 0.3 * (x * FRAC_PI_2).sin());
        let circumflex = band(&|x| 0.6 * (1.0 - (x - 2.0).abs() / 2.0));
        let breve = band(&|x| 0.15 * (x - 2.0).powi(2));
        for ring in [tilde, circumflex, breve] {
            for deg in [0.0, 20.0, 90.0] {
                assert_eq!(dash(&turned(&ring, deg)), None, "{deg}: {ring:?}");
            }
        }
        // An outline that is only a little uneven still has its line.
        assert!(dash(&band(&|x| 0.02 * (x * FRAC_PI_2).sin())).is_some());
    }

    #[test]
    fn an_outline_that_says_nothing_is_no_dash() {
        for ring in [
            vec![],
            vec![[1.0, 1.0]],
            vec![[1.0, 1.0], [2.0, 2.0]],
            vec![[1.0, 1.0]; 5],
            vec![[0.0, 0.0], [f64::NAN, 1.0], [2.0, 0.0]],
            vec![[1e300, 0.0], [-1e300, 1e300], [f64::MAX, -f64::MAX]],
        ] {
            assert_eq!(dash(&ring), None, "{ring:?}");
        }
    }
}
