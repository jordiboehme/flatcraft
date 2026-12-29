//! The exact side of the packer: how far a piece can slide before it
//! touches another one, and whether two of them are far enough apart.
//!
//! The segments of a shape are grouped by fours, the groups by fours again
//! and so on, each group with its box. Two shapes are compared from the
//! largest groups down, so only the parts that are close to each other are
//! looked at.

use std::cell::Cell;

use kurbo::{Point, Rect, Vec2};

use super::work::{Halt, Meter};

/// How much nearer than its distance still counts as the distance, mm
/// (float noise).
const NOISE: f64 = 1e-7;

/// What it costs to compare two boxes and two segments, in looks at a word
/// of cells.
const BOX_LOOKS: u64 = 2;
const PAIR_LOOKS: u64 = 4;

/// How many segments or groups one group holds.
const FAN: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Seg {
    pub a: Point,
    pub b: Point,
}

impl Seg {
    fn bounds(self) -> Rect {
        Rect::from_points(self.a, self.b)
    }
}

/// Where the segments of one loop begin in [`Shape::segs`].
#[derive(Debug, Clone, Copy)]
struct Loop {
    start: usize,
    closed: bool,
}

/// A piece at one turn with the corner of its box at 0,0, or an obstacle
/// where it lies.
#[derive(Debug)]
pub(super) struct Shape {
    pub bounds: Rect,
    /// Every point of every loop is the start of a segment: an open loop
    /// ends with a segment of no length.
    pub segs: Vec<Seg>,
    loops: Vec<Loop>,
    /// Which loop a segment belongs to.
    loop_of: Vec<u32>,
    /// The boxes of the groups, the smallest groups first; the last level
    /// is one group.
    groups: Vec<Vec<Rect>>,
}

/// One group of a shape: its level and its place in the level.
type Group = (usize, usize);

impl Shape {
    /// `None` when there is no point at all.
    pub fn new(loops: &[(Vec<Point>, bool)]) -> Option<Self> {
        let mut segs = Vec::new();
        let mut ranges = Vec::new();
        let mut loop_of = Vec::new();
        for (points, closed) in loops.iter().filter(|(l, _)| !l.is_empty()) {
            let start = segs.len();
            // There and back is a line, not an area.
            let closed = *closed && points.len() > 2;
            let last = points[points.len() - 1];
            segs.extend(points.windows(2).map(|w| Seg { a: w[0], b: w[1] }));
            segs.push(Seg {
                a: last,
                b: if closed { points[0] } else { last },
            });
            loop_of.resize(segs.len(), ranges.len() as u32);
            ranges.push(Loop { start, closed });
        }
        let union = |boxes: &[Rect]| boxes.iter().copied().reduce(|a, b| a.union(b));
        let singles: Vec<Rect> = segs.iter().map(|s| s.bounds()).collect();
        let mut groups: Vec<Vec<Rect>> = vec![singles.chunks(FAN).filter_map(union).collect()];
        while groups[groups.len() - 1].len() > 1 {
            let below = &groups[groups.len() - 1];
            groups.push(below.chunks(FAN).filter_map(union).collect());
        }
        Some(Shape {
            bounds: *groups.last()?.first()?,
            segs,
            loops: ranges,
            loop_of,
            groups,
        })
    }

    /// How many loops there are.
    pub fn loops(&self) -> usize {
        self.loops.len()
    }

    /// The loop of each of [`Shape::segs`].
    pub fn loop_of(&self) -> impl Iterator<Item = u32> + '_ {
        self.loop_of.iter().copied()
    }

    fn top(&self) -> Group {
        (self.groups.len() - 1, 0)
    }

    fn group(&self, (level, i): Group) -> Rect {
        self.groups[level][i]
    }

    /// The groups in a group of a level above the first.
    fn parts(&self, (level, i): Group) -> impl Iterator<Item = Group> + use<> {
        let end = ((i + 1) * FAN).min(self.groups[level - 1].len());
        (i * FAN..end).map(move |i| (level - 1, i))
    }

    /// The segments of a group of the first level.
    fn segs_of(&self, i: usize) -> &[Seg] {
        &self.segs[i * FAN..((i + 1) * FAN).min(self.segs.len())]
    }

    /// Whether `p` lies in a closed loop (one that is wound around it).
    pub fn holds(&self, p: Point, meter: &mut Meter) -> Result<bool, Halt> {
        let mut wound: Vec<(u32, i32)> = Vec::new();
        let mut open = vec![self.top()];
        while let Some(g) = open.pop() {
            meter.spend(BOX_LOOKS)?;
            let b = self.group(g);
            if b.y0 > p.y || b.y1 < p.y || b.x1 < p.x {
                continue;
            }
            if g.0 > 0 {
                open.extend(self.parts(g));
                continue;
            }
            meter.spend(PAIR_LOOKS)?;
            for (k, s) in self.segs_of(g.1).iter().enumerate() {
                let n = self.loop_of[g.1 * FAN + k];
                if !self.loops[n as usize].closed || (s.a.y <= p.y) == (s.b.y <= p.y) {
                    continue;
                }
                // On which side of the segment, seen along it.
                let side = (s.b - s.a).cross(p - s.a);
                let way = if s.b.y > s.a.y { 1 } else { -1 };
                if side * f64::from(way) > 0.0 {
                    match wound.iter_mut().find(|w| w.0 == n) {
                        Some(w) => w.1 += way,
                        None => wound.push((n, way)),
                    }
                }
            }
        }
        Ok(wound.iter().any(|w| w.1 != 0))
    }
}

/// Calls `leaf` for the segments of all pairs of groups that `near` lets
/// through.
fn visit(
    (a, ga): (&Shape, Group),
    (b, gb): (&Shape, Group),
    near: &impl Fn(Rect, Rect) -> bool,
    leaf: &impl Fn(&Seg, &Seg),
    meter: &mut Meter,
) -> Result<(), Halt> {
    meter.spend(BOX_LOOKS)?;
    if !near(a.group(ga), b.group(gb)) {
        return Ok(());
    }
    if ga.0 == 0 && gb.0 == 0 {
        let (own, other) = (a.segs_of(ga.1), b.segs_of(gb.1));
        meter.spend(PAIR_LOOKS * (own.len() * other.len()) as u64)?;
        for s in own {
            for t in other {
                leaf(s, t);
            }
        }
    } else if ga.0 >= gb.0 {
        for part in a.parts(ga) {
            visit((a, part), (b, gb), near, leaf, meter)?;
        }
    } else {
        for part in b.parts(gb) {
            visit((a, ga), (b, part), near, leaf, meter)?;
        }
    }
    Ok(())
}

/// Two boxes that share a point.
pub(super) fn meet(a: Rect, b: Rect) -> bool {
    a.x0 <= b.x1 && b.x0 <= a.x1 && a.y0 <= b.y1 && b.y0 <= a.y1
}

/// Whether two boxes are at most `gap` apart.
fn within(a: Rect, b: Rect, gap: f64) -> bool {
    let x = (b.x0 - a.x1).max(a.x0 - b.x1).max(0.0);
    let y = (b.y0 - a.y1).max(a.y0 - b.y1).max(0.0);
    x * x + y * y <= gap * gap
}

/// The square of the distance from `p` to `s`.
fn to_seg2(p: Point, s: &Seg) -> f64 {
    let along = s.b - s.a;
    let len2 = along.hypot2();
    let share = if len2 > 0.0 {
        ((p - s.a).dot(along) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p - (s.a + along * share)).hypot2()
}

/// Whether two segments cross, each with an end on both sides of the other.
fn cross(s: &Seg, t: &Seg) -> bool {
    let side = |s: &Seg, p: Point| (s.b - s.a).cross(p - s.a);
    side(s, t.a) * side(s, t.b) < 0.0 && side(t, s.a) * side(t, s.b) < 0.0
}

/// Whether no line of `a`, moved by `by`, is nearer than `gap` to one of `b`
/// or crosses it. One may still lie in the other.
pub(super) fn lines_clear(
    a: &Shape,
    by: Vec2,
    b: &Shape,
    gap: f64,
    meter: &mut Meter,
) -> Result<bool, Halt> {
    let least = (gap - NOISE).max(0.0).powi(2);
    // Set by the leaves, read before every group.
    let hit = Cell::new(false);
    visit(
        (a, a.top()),
        (b, b.top()),
        &|ga, gb| !hit.get() && within(ga + by, gb, gap),
        &|s, t| {
            let s = Seg {
                a: s.a + by,
                b: s.b + by,
            };
            if to_seg2(s.a, t) < least || to_seg2(t.a, &s) < least || cross(&s, t) {
                hit.set(true);
            }
        },
        meter,
    )?;
    Ok(!hit.get())
}

/// Whether `a`, moved by `by`, is at least `gap` away from `b`, with no
/// part of one inside a closed loop of the other.
pub(super) fn is_clear(
    a: &Shape,
    by: Vec2,
    b: &Shape,
    gap: f64,
    meter: &mut Meter,
) -> Result<bool, Halt> {
    if !lines_clear(a, by, b, gap, meter)? {
        return Ok(false);
    }
    if !meet(a.bounds + by, b.bounds) {
        return Ok(true);
    }
    // Their lines do not touch, so one point of a loop tells for all of it.
    let first = |s: &Shape, l: &Loop| s.segs[l.start].a;
    for l in &a.loops {
        if b.holds(first(a, l) + by, meter)? {
            return Ok(false);
        }
    }
    for l in &b.loops {
        if a.holds(first(b, l) - by, meter)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// How far the point `p` moves along the unit vector `way` before it is
/// nearer than `gap` to the point `c`.
fn until_point(p: Point, way: Vec2, c: Point, gap: f64) -> Option<f64> {
    let to = c - p;
    let along = to.dot(way);
    let beside2 = gap * gap - (to.hypot2() - along * along);
    (along > 0.0 && beside2 > 0.0).then(|| (along - beside2.sqrt()).max(0.0))
}

/// How far the point `p` moves along the unit vector `way` before it is
/// nearer than `gap` to the inner part of `s` (its ends are points, see
/// [`until_point`]).
fn until_side(p: Point, way: Vec2, s: &Seg, gap: f64) -> Option<f64> {
    let along = s.b - s.a;
    let len = along.hypot();
    if len == 0.0 {
        return None;
    }
    let along = along / len;
    let away = along.cross(p - s.a);
    let speed = along.cross(way);
    // Seen from the side `p` is on.
    let (away, speed) = if away < 0.0 {
        (-away, -speed)
    } else {
        (away, speed)
    };
    if speed >= 0.0 || away < gap - NOISE {
        return None;
    }
    let t = ((away - gap) / -speed).max(0.0);
    let hit = (p + way * t - s.a).dot(along);
    (0.0..=len).contains(&hit).then_some(t)
}

/// How far `a`, moved by `by` and at least `gap` away from `b`, can go on
/// along `way` (a unit vector along an axis) and still keep `gap`: at most
/// `room`. The first touch is always between a point of one and a line or
/// a point of the other.
pub(super) fn free_way(
    (a, by): (&Shape, Vec2),
    b: &Shape,
    way: Vec2,
    gap: f64,
    room: f64,
    meter: &mut Meter,
) -> Result<f64, Halt> {
    let free = Cell::new(room);
    visit(
        (a, a.top()),
        (b, b.top()),
        &|ga, gb| {
            let ga = ga + by;
            within(ga.union(ga + way * free.get()), gb, gap)
        },
        &|s, t| {
            let s = Seg {
                a: s.a + by,
                b: s.b + by,
            };
            let hits = [
                until_point(s.a, way, t.a, gap),
                until_side(s.a, way, t, gap),
                until_side(t.a, -way, &s, gap),
            ];
            for hit in hits.into_iter().flatten() {
                free.set(free.get().min(hit));
            }
        },
        meter,
    )?;
    Ok(free.get())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: Vec2 = Vec2::new(-1.0, 0.0);

    fn meter() -> Meter<'static> {
        Meter::new(u64::MAX, &|| false)
    }

    fn shape(points: &[(f64, f64)], closed: bool) -> Shape {
        let points = points.iter().map(|p| Point::from(*p)).collect();
        Shape::new(&[(points, closed)]).expect("a shape")
    }

    fn square(at: f64, size: f64) -> Shape {
        let e = at + size;
        shape(&[(at, at), (e, at), (e, e), (at, e)], true)
    }

    fn way_left(a: &Shape, by: (f64, f64), b: &Shape, gap: f64) -> f64 {
        free_way((a, by.into()), b, LEFT, gap, 100.0, &mut meter()).unwrap()
    }

    #[test]
    fn a_shape_slides_until_its_side_is_at_the_distance() {
        let s = square(0.0, 10.0);
        let near = |v: f64, to: f64| assert!((v - to).abs() < 1e-12, "{v} {to}");
        near(way_left(&s, (30.0, 0.0), &s, 2.0), 18.0);
        // Past it: nothing in the way, so all the room.
        near(way_left(&s, (30.0, 12.5), &s, 2.0), 100.0);
        // Corner to corner, 3-4-5.
        near(way_left(&s, (30.0, 14.0), &s, 5.0), 17.0);
        // Along a side it already touches.
        near(way_left(&s, (5.0, 12.0 + 1e-6), &s, 2.0), 100.0);
        // Away from it.
        near(way_left(&s, (-12.0, 0.0), &s, 2.0), 100.0);
    }

    #[test]
    fn a_point_stops_at_a_slope_and_a_slope_at_a_point() {
        let dot = shape(&[(0.0, 0.0)], false);
        let slope = shape(&[(0.0, 0.0), (30.0, 40.0)], false);
        // The slope at height 20 is at x = 15; 4 beside it is 5 along x.
        let a = way_left(&dot, (50.0, 20.0), &slope, 4.0);
        let b = way_left(&slope, (50.0, 0.0), &shape(&[(40.0, 20.0)], false), 4.0);
        assert!(
            (a - 30.0).abs() < 1e-12 && (b - 20.0).abs() < 1e-12,
            "{a} {b}"
        );
    }

    #[test]
    fn clear_means_the_distance_and_not_inside() {
        let (big, small) = (square(0.0, 50.0), square(0.0, 4.0));
        let clear =
            |by: (f64, f64), gap| is_clear(&small, by.into(), &big, gap, &mut meter()).unwrap();
        assert!(clear((52.0, 0.0), 2.0) && !clear((52.0 - 1e-6, 0.0), 2.0));
        assert!(!clear((20.0, 20.0), 2.0), "inside");
        assert!(!is_clear(&big, Vec2::new(-20.0, -20.0), &small, 2.0, &mut meter()).unwrap());
        // Two bars that cross without a corner near.
        let (h, v) = (
            shape(&[(0.0, 50.0), (100.0, 50.0)], false),
            shape(&[(50.0, 0.0), (50.0, 100.0)], false),
        );
        assert!(!is_clear(&h, Vec2::ZERO, &v, 1.0, &mut meter()).unwrap());
    }

    #[test]
    fn a_ring_is_filled_whichever_way_its_hole_is_drawn() {
        let sq = |a: f64, b: f64| -> Vec<Point> {
            [(a, a), (b, a), (b, b), (a, b)].map(Point::from).to_vec()
        };
        let mut hole = sq(10.0, 40.0);
        for _ in 0..2 {
            hole.reverse();
            let ring = Shape::new(&[(sq(0.0, 50.0), true), (hole.clone(), true)]).expect("a ring");
            assert!(ring.holds(Point::new(25.0, 25.0), &mut meter()).unwrap());
            assert!(ring.holds(Point::new(5.0, 25.0), &mut meter()).unwrap());
            assert!(!ring.holds(Point::new(55.0, 25.0), &mut meter()).unwrap());
        }
    }
}
