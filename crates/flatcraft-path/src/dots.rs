//! Dots for a pen: a stroke too short for the plotter becomes a short line
//! the plotter really draws.

use std::collections::BTreeSet;

use flatcraft_core::document::ObjectId;
use kurbo::{BezPath, PathEl, Point, Rect, Vec2};

use crate::clean;
use crate::grid::SegmentGrid;
use crate::plan::{PathRef, Toolpath};

/// How a step draws the strokes that are too short for the plotter. Only for
/// a pen: a blade would turn on the spot.
#[derive(Debug, Clone, PartialEq)]
pub struct PenDots {
    /// One step of the plotter, mm. A stroke that is narrower and lower than
    /// this may round to a single point, so it becomes a dot.
    pub step_mm: f64,
    /// How long the line of a dot is, mm.
    pub length_mm: f64,
    /// The paths, by object and path index, whose lines without any length
    /// are dots too: those SVG draws because their ends are round or square.
    pub no_length: BTreeSet<(ObjectId, usize)>,
}

/// A stroke of the design that is too short to be drawn as it is.
#[derive(Debug, Clone)]
pub(crate) struct Speck {
    first: Point,
    centre: Point,
    last: Point,
    source: PathRef,
}

impl Speck {
    pub(crate) fn at(p: Point, source: PathRef) -> Self {
        Self {
            first: p,
            centre: p,
            last: p,
            source,
        }
    }
}

impl PenDots {
    /// `points` as a speck, `None` when they are large enough to be drawn as
    /// they are or when there are none.
    pub(crate) fn speck(&self, points: &[Point], source: PathRef) -> Option<Speck> {
        let (&first, &last) = (points.first()?, points.last()?);
        let around = points
            .iter()
            .fold(Rect::from_points(first, first), |r, p| r.union_pt(*p));
        let small = around.width() < self.step_mm && around.height() < self.step_mm;
        small.then(|| Speck {
            first,
            centre: around.center(),
            last,
            source,
        })
    }

    /// Where the path `source`, flattened as `flat`, has lines without
    /// length that are dots.
    pub(crate) fn without_length(&self, flat: &BezPath, source: PathRef) -> Vec<Point> {
        if self.no_length.contains(&(source.object, source.path_index)) {
            points_without_length(flat)
        } else {
            Vec::new()
        }
    }

    /// The dots for `specks`, beside the lines `drawn` that the step draws
    /// anyway. A speck that touches one of them (within `tolerance_mm`) is
    /// covered by its ink, a leftover of that shape and no dot; several on
    /// one spot are one dot. A dot lies in the direction of its stroke,
    /// centred on it, and is moved to stay in `area`.
    pub(crate) fn place(
        &self,
        specks: &[Speck],
        drawn: &[Toolpath],
        tolerance_mm: f64,
        area: Rect,
    ) -> Vec<Toolpath> {
        if specks.is_empty() {
            return Vec::new();
        }
        let mut lines = SegmentGrid::default();
        for w in drawn.iter().flat_map(|t| t.points.windows(2)) {
            lines.insert(w[0], w[1], 0);
        }
        let mut spots = SegmentGrid::default();
        let near = |grid: &SegmentGrid, p: Point| {
            grid.nearest(p, |_| true, tolerance_mm, tolerance_mm) <= tolerance_mm
        };
        let mut out = Vec::new();
        for s in specks {
            let covered = [s.first, s.centre, s.last].iter().any(|p| near(&lines, *p));
            if covered || near(&spots, s.centre) {
                continue;
            }
            spots.insert(s.centre, s.centre, 0);
            out.push(Toolpath::new(self.line(s, area), false, s.source));
        }
        out
    }

    /// The line of the dot for `s`: along the stroke, or across the carriage
    /// when the stroke has no direction.
    fn line(&self, s: &Speck, area: Rect) -> Vec<Point> {
        let along = s.last - s.first;
        let along = if along.hypot() < clean::ZERO_LEN {
            Vec2::new(1.0, 0.0)
        } else {
            along.normalize()
        };
        let half = along * (self.length_mm / 2.0);
        let (a, b) = (s.centre - half, s.centre + half);
        let by = Vec2::new(
            back(a.x.min(b.x), a.x.max(b.x), area.x0, area.x1),
            back(a.y.min(b.y), a.y.max(b.y), area.y0, area.y1),
        );
        vec![a + by, b + by]
    }
}

/// How far `lo` to `hi` has to move to lie between `min` and `max`.
fn back(lo: f64, hi: f64, min: f64, max: f64) -> f64 {
    if lo < min {
        min - lo
    } else if hi > max {
        max - hi
    } else {
        0.0
    }
}

/// Where `flat` draws a line that goes nowhere: `M x y L x y` or `M x y Z`.
/// A lone `M` draws nothing.
fn points_without_length(flat: &BezPath) -> Vec<Point> {
    let mut out = Vec::new();
    let mut start = Point::ZERO;
    // Whether the subpath has a line, and whether all of it is on its start.
    let (mut drawn, mut still) = (false, true);
    for el in flat.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                if drawn && still {
                    out.push(start);
                }
                (start, drawn, still) = (p, false, true);
            }
            PathEl::LineTo(p) | PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p) => {
                drawn = true;
                still &= p.distance(start) < clean::ZERO_LEN;
            }
            PathEl::ClosePath => {
                if still {
                    out.push(start);
                }
                // What follows starts there again.
                (drawn, still) = (false, true);
            }
        }
    }
    if drawn && still {
        out.push(start);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::segment_distance;
    use flatcraft_core::device_grid::DeviceGrid;
    use kurbo::Size;

    const AREA: Rect = Rect::new(0.0, 0.0, 300.0, 300.0);

    fn dots() -> PenDots {
        PenDots {
            step_mm: 0.05,
            length_mm: 0.15,
            no_length: BTreeSet::new(),
        }
    }

    fn source() -> PathRef {
        PathRef {
            object: ObjectId(1),
            path_index: 0,
        }
    }

    /// Whatever its place and direction, both ends of a dot are at least two
    /// steps apart on a Cameo 2: it never rounds to nothing.
    #[test]
    fn a_dot_never_rounds_to_nothing() {
        let grid = DeviceGrid {
            units_per_mm: 20.0,
            origin: Point::ZERO,
            media_size: Size::new(300.0, 300.0),
            mirror_x: false,
            mirror_y: false,
            scale: Vec2::new(1.0, 1.0),
        };
        for turn in 0..72 {
            for (i, j) in (0..13).flat_map(|i| (0..13).map(move |j| (i, j))) {
                let at = Point::new(100.0 + f64::from(i) * 0.0041, 50.0 + f64::from(j) * 0.0041);
                let by = 0.01 * Vec2::from_angle(f64::from(turn) * 5.0_f64.to_radians());
                let s = dots().speck(&[at, at + by], source()).unwrap();
                let made = dots().place(&[s], &[], 0.01, AREA);
                let p = &made[0].points;
                let (a, b) = (grid.rounded_units(p[0]), grid.rounded_units(p[1]));
                let steps = (a.x - b.x).abs().max((a.y - b.y).abs());
                assert!(steps >= 2.0, "{p:?}: {steps}");
                assert!(segment_distance(at, p[0], p[1]) < 0.01);
            }
        }
    }

    #[test]
    fn a_stroke_as_wide_as_a_step_is_no_speck() {
        let p = |x: f64, y: f64| Point::new(x, y);
        let speck = |points: &[Point]| dots().speck(points, source()).is_some();
        assert!(speck(&[p(1.0, 1.0), p(1.049, 1.049)]));
        assert!(!speck(&[p(1.0, 1.0), p(1.0501, 1.0)]));
        // There and back: long, but on one spot.
        assert!(speck(&[
            p(1.0, 1.0),
            p(1.04, 1.0),
            p(1.0, 1.0),
            p(1.04, 1.0)
        ]));
        assert!(!speck(&[]));
    }

    #[test]
    fn only_lines_that_go_nowhere_have_no_length() {
        let of = |svg: &str| points_without_length(&BezPath::from_svg(svg).unwrap());
        let at = |x: f64, y: f64| Point::new(x, y);
        assert_eq!(of("M1 2L1 2"), [at(1.0, 2.0)]);
        assert_eq!(of("M1 2Z"), [at(1.0, 2.0)]);
        assert_eq!(of("M1 2L1 2Z"), [at(1.0, 2.0)]);
        assert_eq!(of("M1 2L1 2M5 5L6 5M7 7L7 7"), [at(1.0, 2.0), at(7.0, 7.0)]);
        assert!(of("M1 2").is_empty());
        assert!(of("M1 2M5 5L6 5L6 6Z").is_empty());
        assert!(of("M5 5L6 5L5 5").is_empty());
    }
}
