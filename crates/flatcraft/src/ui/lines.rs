//! The one way to draw a line of many points: use [`line`] in place of
//! egui's `Shape::line` and `Shape::closed_line`.
//!
//! egui 0.38 draws every corner of a closed line as a miter without a
//! limit (`CUT_OFF_SHARP_CORNERS` is off in epaint's
//! `Path::add_line_loop`): where the line nearly turns back on itself, the
//! corner shoots out over the whole window, and where it turns back
//! exactly, the corner is not a number and a part of the line is missing.
//! A design seen from far has such corners by the hundred, since many of
//! its points fall on one pixel. An open line has its sharp corners cut
//! off, so a closed line is drawn as an open one whose two ends meet in
//! the middle of an edge.

use egui::{Pos2, Shape, Stroke};

/// The line through `points`, back to its start when `closed`. No part of
/// it is drawn farther from the points' line than the stroke's width (and
/// the pixel its soft edge takes). Costs one pass over the points and at
/// most two more points.
pub fn line(mut points: Vec<Pos2>, closed: bool, stroke: impl Into<Stroke>) -> Shape {
    // Equal neighbours have no direction. Three at the start of a line
    // are not a number to egui.
    points.dedup();
    if closed {
        while points.len() > 1 && points.first() == points.last() {
            points.pop();
        }
        // Two points are one edge there and back: a plain line.
        if points.len() > 2 {
            open_in_an_edge(&mut points);
        }
    }
    if points.len() < 2 {
        return Shape::Noop;
    }
    Shape::line(points, stroke.into())
}

/// Turns the ring into an open line that starts and ends in the middle of
/// one edge, where the two flat ends meet without a gap. A long edge: on
/// one shorter than a pixel the ends could point anywhere. It must be
/// clearly longer to win, so a square keeps its edge while it is moved.
fn open_in_an_edge(ring: &mut Vec<Pos2>) {
    let mut from = ring[ring.len() - 1];
    let (mut at, mut longest) = (0, 0.0);
    for (i, p) in ring.iter().enumerate() {
        let long = from.distance_sq(*p);
        if long > longest * 1.02 {
            (at, longest) = (i, long);
        }
        from = *p;
    }
    ring.rotate_left(at);
    let seam = ring[ring.len() - 1].lerp(ring[0], 0.5);
    ring.insert(0, seam);
    ring.push(seam);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::epaint::{TessellationOptions, Tessellator};
    use egui::{Color32, Mesh, pos2};

    fn mesh(shape: Shape, pixels_per_point: f32) -> Mesh {
        let mut out = Mesh::default();
        Tessellator::new(
            pixels_per_point,
            TessellationOptions::default(),
            [1, 1],
            Vec::new(),
        )
        .tessellate_shape(shape, &mut out);
        out
    }

    fn edges(points: &[Pos2], closed: bool) -> Vec<[Pos2; 2]> {
        let mut out: Vec<_> = points.windows(2).map(|w| [w[0], w[1]]).collect();
        if closed {
            out.push([points[points.len() - 1], points[0]]);
        }
        out
    }

    fn distance(p: Pos2, [a, b]: [Pos2; 2]) -> f32 {
        let (ab, ap) = (b - a, p - a);
        let t = if ab.length_sq() > 0.0 {
            (ap.dot(ab) / ab.length_sq()).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (ap - ab * t).length()
    }

    /// Draws the line at both screen scales and in thin and wide strokes,
    /// and checks that no vertex is farther from it than its width and the
    /// soft edge, that every vertex is a number, and that the middle of
    /// every edge is covered.
    fn assert_true_to(points: &[Pos2], closed: bool, what: &str) {
        let edges = edges(points, closed);
        for pixels_per_point in [1.0, 2.0] {
            for width in [1.0, 1.25, 3.0] {
                let stroke = Stroke::new(width, Color32::WHITE);
                let m = mesh(line(points.to_vec(), closed, stroke), pixels_per_point);
                assert!(!m.vertices.is_empty(), "{what}: drawn");
                // The ends are cut off square, so their corner lies a
                // soft edge farther along.
                let reach = width + 1.5 / pixels_per_point;
                for v in &m.vertices {
                    assert!(v.pos.x.is_finite() && v.pos.y.is_finite(), "{what}");
                    let far = edges
                        .iter()
                        .map(|e| distance(v.pos, *e))
                        .fold(f32::INFINITY, f32::min);
                    assert!(far <= reach, "{what}: {far} pt off at width {width}");
                }
                for [a, b] in &edges {
                    let mid = a.lerp(*b, 0.5);
                    assert!(covered(&m, mid), "{what}: nothing drawn at {mid:?}");
                }
            }
        }
    }

    /// Whether a triangle of `m` that is not see-through lies on `p`.
    fn covered(m: &Mesh, p: Pos2) -> bool {
        m.indices.as_chunks::<3>().0.iter().any(|t| {
            let [a, b, c] = t.map(|i| m.vertices[i as usize]);
            if [a, b, c].iter().all(|v| v.color.a() == 0) {
                return false;
            }
            let side = |a: Pos2, b: Pos2| (b - a).rot90().dot(p - a);
            let s = [side(a.pos, b.pos), side(b.pos, c.pos), side(c.pos, a.pos)];
            s.iter().all(|s| *s >= -1e-2) || s.iter().all(|s| *s <= 1e-2)
        })
    }

    /// A made-up ring like a traced rough edge seen from far: 600 points
    /// about a tenth of a point apart that jump to and fro.
    fn wiggly() -> Vec<Pos2> {
        let mut seed = 0x2545_f491_u32;
        let mut jump = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed % 1000) as f32 / 1000.0 - 0.5
        };
        (0..600)
            .map(|i| {
                let turn = i as f32 / 600.0 * std::f32::consts::TAU;
                let r = 10.0 + 0.4 * jump();
                pos2(500.0 + r * turn.cos(), 300.0 + r * turn.sin())
            })
            .collect()
    }

    #[test]
    fn a_dense_wiggly_line_stays_on_itself() {
        assert_true_to(&wiggly(), true, "ring");
        assert_true_to(&wiggly(), false, "open");
    }

    #[test]
    fn a_line_that_turns_back_on_itself_has_no_spike() {
        // Exactly, and by a hair.
        for y in [10.0, 10.001, 10.1] {
            let back = [pos2(10.0, 10.0), pos2(60.0, 10.0), pos2(30.0, y)];
            assert_true_to(&back, true, "there and back");
            assert_true_to(&back, false, "there and back, open");
        }
        assert_true_to(&[pos2(1.0, 1.0), pos2(9.0, 5.0)], true, "two points");
    }

    #[test]
    fn equal_neighbours_are_one_point() {
        let (a, b, c) = (pos2(5.0, 5.0), pos2(25.0, 5.0), pos2(15.0, 20.0));
        for closed in [true, false] {
            assert_true_to(&[a, a, b, c], closed, "two at the start");
            assert_true_to(&[a, a, a, b, b, b, c, c, c], closed, "three each");
        }
        assert_true_to(&[a, b, c, a, a], true, "closed twice");
        let dot = line(vec![a; 4], true, Stroke::new(1.0, Color32::WHITE));
        assert_eq!(dot, Shape::Noop);
    }

    #[test]
    fn points_closer_than_a_pixel_stay_on_the_line() {
        let zigzag: Vec<Pos2> = (0..200)
            .map(|i| pos2(40.0 + i as f32 * 0.01, 40.0 + 0.02 * (i % 2) as f32))
            .collect();
        assert_true_to(&zigzag, true, "ring");
        assert_true_to(&zigzag, false, "open");
    }

    #[test]
    fn a_ring_costs_two_points_more_at_most() {
        let ring = wiggly();
        let Shape::Path(p) = line(ring.clone(), true, Stroke::new(1.0, Color32::WHITE)) else {
            panic!("a path");
        };
        assert_eq!(p.points.len(), ring.len() + 2);
        assert!(!p.closed);
        assert_eq!(p.points.first(), p.points.last());
    }
}
