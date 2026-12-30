//! Fewer lines for the same piece, and whether two pieces keep apart.
//!
//! A detailed drawing has most of its lines inside of its outer one, where
//! no other piece ever comes. They cost work in every pass and change
//! nothing, so they are left out, and what stays gets fewer points.

use kurbo::{Point, Rect, Vec2};

use super::Outline;
use super::cells::{Clip, Grid, spans};
use super::near::{Shape, lines_clear, meet};
use super::work::{Halt, Meter};

/// How far a line of [`Outline::simple`] lies at most from the real one, mm.
pub const THIN_MM: f64 = 0.01;

/// Lines nearer than this may touch, mm: such a loop is not surely inside.
const TOUCH_MM: f64 = 1e-6;

/// How many of the largest closed loops are looked at for what lies inside
/// of them.
const MOST_AROUND: usize = 64;

/// The most looks for that, for each point and in all. What is not looked at
/// any more stays.
const LOOKS_PER_POINT: u64 = 400;
const LOOKS: u64 = 1 << 20;

impl Outline {
    /// The piece with fewer lines, and how far they are off at most, mm.
    ///
    /// A loop inside of a closed one is left out: what comes near to it is in
    /// the closed one already. Open lines, dots and loose parts stay, however
    /// small. An outline without a box stays as it is.
    #[must_use]
    pub fn simple(self) -> (Outline, f64) {
        if self.bounds().is_none() {
            return (self, 0.0);
        }
        let mut off: f64 = 0.0;
        let mut loops = self.loops;
        let inside = inside_of_others(&loops);
        let mut n = 0;
        loops.retain(|_| {
            n += 1;
            !inside[n - 1]
        });
        for (points, closed) in &mut loops {
            if *closed {
                points.extend(points.first().copied());
            }
            let straight = crate::outlines::thinned_to(points, TOUCH_MM);
            let mut thin = crate::outlines::thinned_to(points, THIN_MM);
            if thin.len() < straight.len() {
                off = THIN_MM;
            }
            if *closed && thin.len() > 1 {
                thin.pop();
            }
            *points = thin;
        }
        (Outline { loops }, off)
    }

    /// Whether `other` keeps `gap` mm from this one, and none of the two lies
    /// in what the other one encloses, as in [`super::pack_shapes`]. True when
    /// one of them is empty.
    pub fn keeps_apart(&self, other: &Outline, gap: f64) -> bool {
        let mut no_limit = u64::MAX;
        self.keeps_apart_within(other, gap, &mut no_limit)
    }

    /// [`Self::keeps_apart`] with only the work that is `left`, and what it took
    /// goes off that. False when it is not enough.
    pub(crate) fn keeps_apart_within(&self, other: &Outline, gap: f64, left: &mut u64) -> bool {
        // Nothing stops it.
        let mut meter = Meter::new(*left, &|| false);
        let points = |o: &Outline| o.loops.iter().map(|l| l.0.len() as u64).sum::<u64>();
        let apart = (meter.spend(points(self) + points(other)))
            .and_then(|()| keeps_apart(&self.loops, &other.loops, gap, &mut meter));
        *left = left.saturating_sub(meter.used());
        apart.unwrap_or(false)
    }
}

/// Which of `loops` lie inside of another one that stays.
fn inside_of_others(loops: &[(Vec<Point>, bool)]) -> Vec<bool> {
    let mut inside = vec![false; loops.len()];
    if loops.len() < 2 {
        return inside;
    }
    let boxes: Vec<Rect> = loops
        .iter()
        .map(|(l, _)| {
            let first = l.first().copied().unwrap_or_default();
            l.iter()
                .fold(Rect::from_points(first, first), |b, p| b.union_pt(*p))
        })
        .collect();
    let mut order: Vec<usize> = (0..loops.len()).collect();
    order.sort_by(|a, b| boxes[*b].area().total_cmp(&boxes[*a].area()));
    let points: usize = loops.iter().map(|l| l.0.len()).sum();
    let mut meter = Meter::new(LOOKS + LOOKS_PER_POINT * points as u64, &|| false);
    let mut around: Vec<(Rect, Shape)> = Vec::new();
    for n in order {
        let own = &loops[n..=n];
        let b = boxes[n];
        let mut of_own = None;
        for (big, shape) in &around {
            let within = big.x0 < b.x0 && big.y0 < b.y0 && big.x1 > b.x1 && big.y1 > b.y1;
            if !within {
                continue;
            }
            if of_own.is_none() {
                of_own = Shape::new(own);
            }
            let Some(own) = &of_own else {
                break;
            };
            let is_in = lines_clear(own, Vec2::ZERO, shape, TOUCH_MM, &mut meter)
                .and_then(|clear| Ok(clear && shape.holds(own.segs[0].a, &mut meter)?));
            match is_in {
                Ok(true) => {
                    inside[n] = true;
                    break;
                }
                Ok(false) => {}
                Err(_) => return inside,
            }
        }
        if !inside[n] && loops[n].1 && loops[n].0.len() > 2 && around.len() < MOST_AROUND {
            around.extend(of_own.or_else(|| Shape::new(own)).map(|s| (b, s)));
        }
    }
    inside
}

/// The side of a cell for what a piece encloses, mm: a mouth narrower than
/// that is shut. Finer than the cells of the packer, so what this one takes
/// for shut is shut there too.
const FINE_MM: f64 = 0.1;

/// The most cells along a side of a piece.
const MOST_FINE: f64 = 4096.0;

fn keeps_apart(
    a: &[(Vec<Point>, bool)],
    b: &[(Vec<Point>, bool)],
    gap: f64,
    meter: &mut Meter,
) -> Result<bool, Halt> {
    let (Some(a), Some(b)) = (Shape::new(a), Shape::new(b)) else {
        return Ok(true);
    };
    if !lines_clear(&a, Vec2::ZERO, &b, gap, meter)? {
        return Ok(false);
    }
    if !meet(a.bounds, b.bounds) {
        return Ok(true);
    }
    Ok(!encloses(&a, &b, meter)? && !encloses(&b, &a, meter)?)
}

/// Whether a loop of `small` lies in what the lines of `big` enclose. The
/// lines of the two do not touch.
fn encloses(big: &Shape, small: &Shape, meter: &mut Meter) -> Result<bool, Halt> {
    let b = big.bounds;
    let cell = FINE_MM.max(b.width().max(b.height()) / MOST_FINE);
    let corner = b.origin().to_vec2();
    let grid = Grid {
        cell,
        clip: Clip::NONE,
    };
    let mut filled = None;
    let mut told = vec![false; small.loops()];
    for (s, n) in small.segs.iter().zip(small.loop_of()) {
        let told = &mut told[n as usize];
        if *told || !b.contains(s.a) {
            // Outside of the box is outside of all of it.
            *told |= !b.contains(s.a);
            continue;
        }
        if big.holds(s.a, meter)? {
            return Ok(true);
        }
        // Only a point away from the lines says on which side it is.
        let dot = Shape::new(&[(vec![s.a], false)]);
        let away = match dot {
            Some(dot) => lines_clear(&dot, Vec2::ZERO, big, 1.5 * cell, meter)?,
            None => false,
        };
        if !away {
            continue;
        }
        *told = true;
        let filled = match &mut filled {
            Some(filled) => filled,
            none => none.insert(spans(big, -corner, 0.0, grid, meter)?),
        };
        let at = (s.a - corner).to_vec2() / cell;
        let (column, row) = (at.x.floor() as i32, at.y.floor() as i32);
        let from = filled.partition_point(|s| s.row < row);
        let mut own = filled[from..].iter().take_while(|s| s.row == row);
        if own.any(|s| s.from <= column && column < s.to) {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(at: (f64, f64), side: f64) -> (Vec<Point>, bool) {
        let ((x, y), s) = (at, side);
        let corners = [(x, y), (x + s, y), (x + s, y + s), (x, y + s)];
        (corners.map(Point::from).to_vec(), true)
    }

    fn line(points: &[(f64, f64)]) -> (Vec<Point>, bool) {
        (points.iter().map(|p| Point::from(*p)).collect(), false)
    }

    fn circle(c: (f64, f64), r: f64, n: usize) -> (Vec<Point>, bool) {
        let at = |i: usize| {
            let (sin, cos) = (i as f64 / n as f64 * std::f64::consts::TAU).sin_cos();
            Point::new(c.0 + r * cos, c.1 + r * sin)
        };
        ((0..n).map(at).collect(), true)
    }

    #[test]
    fn what_lies_in_a_closed_line_is_left_out() {
        let big = square((0.0, 0.0), 50.0);
        let loops = vec![
            square((10.0, 10.0), 5.0),
            line(&[(20.0, 20.0), (30.0, 25.0)]),
            line(&[(40.0, 40.0)]),
            big.clone(),
            circle((25.0, 25.0), 20.0, 3000),
        ];
        let (simple, off) = Outline { loops }.simple();
        assert_eq!((simple.loops, off), (vec![big], 0.0));
    }

    #[test]
    fn open_lines_dots_and_loose_parts_stay() {
        let loops = vec![
            square((0.0, 0.0), 50.0),
            // Beside it, across its edge, and on it.
            square((60.0, 0.0), 0.02),
            line(&[(80.0, 0.0)]),
            line(&[(40.0, 40.0), (70.0, 45.0)]),
            line(&[(0.0, 10.0), (20.0, 10.0)]),
            // In an open line that goes around it.
            line(&[(100.0, 0.0), (120.0, 0.0), (120.0, 20.0), (100.0, 20.0)]),
            square((105.0, 5.0), 5.0),
            // In the bay of a closed one.
            (
                line(&[
                    (0.0, 100.0),
                    (30.0, 100.0),
                    (30.0, 105.0),
                    (5.0, 105.0),
                    (5.0, 125.0),
                    (30.0, 125.0),
                    (30.0, 130.0),
                    (0.0, 130.0),
                ])
                .0,
                true,
            ),
            square((10.0, 110.0), 5.0),
        ];
        let all = Outline { loops };
        assert_eq!(all.clone().simple(), (all, 0.0));
    }

    #[test]
    fn a_thinned_line_is_off_by_no_more_than_it_says() {
        let real = circle((0.0, 0.0), 40.0, 5000);
        let (simple, off) = Outline {
            loops: vec![real.clone()],
        }
        .simple();
        let kept = &simple.loops[0];
        assert!(kept.1 && off == THIN_MM);
        assert!(kept.0.len() < 200, "{}", kept.0.len());
        for p in &real.0 {
            let next = kept.0.iter().cycle().skip(1);
            let d = (kept.0.iter().zip(next))
                .map(|(a, b)| flatcraft_path::grid::segment_distance(*p, *a, *b))
                .fold(f64::MAX, f64::min);
            assert!(d <= THIN_MM + 1e-9, "{d}");
        }
        // Without a box it is not touched.
        let odd = Outline {
            loops: vec![line(&[(0.0, f64::NAN), (1.0, 1.0)])],
        };
        assert_eq!(odd.simple().0.loops[0].0.len(), 2);
        assert_eq!(Outline::default().simple(), (Outline::default(), 0.0));
    }

    #[test]
    fn two_pieces_keep_apart_by_their_lines_and_what_these_enclose() {
        let of = |loops: Vec<(Vec<Point>, bool)>| Outline { loops };
        let ring = of(vec![square((0.0, 0.0), 50.0)]);
        let small = |x: f64| of(vec![square((x, 20.0), 5.0)]);
        assert!(ring.keeps_apart(&small(52.0), 2.0));
        assert!(!ring.keeps_apart(&small(51.9), 2.0));
        assert!(!ring.keeps_apart(&small(20.0), 2.0) && !small(20.0).keeps_apart(&ring, 2.0));
        // Four lines enclose it as well, one line less does not.
        let sides = [
            line(&[(0.0, 0.0), (50.0, 0.0)]),
            line(&[(50.0, 0.0), (50.0, 50.0)]),
            line(&[(50.0, 50.0), (0.0, 50.0)]),
            line(&[(0.0, 50.0), (0.0, 0.0)]),
        ];
        assert!(!of(sides.to_vec()).keeps_apart(&small(20.0), 2.0));
        assert!(of(sides[..3].to_vec()).keeps_apart(&small(20.0), 2.0));
        assert!(ring.keeps_apart(&Outline::default(), 2.0));
    }
}
