//! The packer by shape, checked by a slow measure of its own: all pairs of
//! segments, and whether one piece lies inside another.

use std::cell::Cell;
use std::collections::BTreeSet;

use flatcraft_engine::placement::{FRAME_FIT_MM, PackItem, pack, rotate_about};
use flatcraft_engine::shape_pack::{
    Obstacle, Outline, Quarter, ShapeItem, ShapePacking, Spacing, Work, pack_shapes,
};
use kurbo::{Point, Rect, Vec2};

const NO_LIMIT: Work = Work(u64::MAX);
const OFF: &[Quarter] = &[Quarter::Deg0];
/// What the packer promises: never nearer than the distance by more.
const EXACT: f64 = 1e-6;

// Shapes.

fn closed(points: &[(f64, f64)]) -> Outline {
    let points = points.iter().map(|p| Point::from(*p)).collect();
    Outline {
        loops: vec![(points, true)],
    }
}

fn open(points: &[(f64, f64)]) -> Outline {
    let mut o = closed(points);
    o.loops[0].1 = false;
    o
}

fn rect(w: f64, h: f64) -> Outline {
    closed(&[(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)])
}

fn elle(a: f64, b: f64, t: f64) -> Outline {
    closed(&[
        (0.0, 0.0),
        (t, 0.0),
        (t, b - t),
        (a, b - t),
        (a, b),
        (0.0, b),
    ])
}

fn regular(n: usize, r: f64) -> Outline {
    let at = |i: usize| {
        let a = i as f64 / n as f64 * std::f64::consts::TAU;
        (r + r * a.cos(), r + r * a.sin())
    };
    closed(&(0..n).map(at).collect::<Vec<_>>())
}

fn star(points: usize, r: f64) -> Outline {
    let at = |i: usize| {
        let a = i as f64 / points as f64 * std::f64::consts::PI;
        let r = if i.is_multiple_of(2) { r } else { 0.42 * r };
        (r * a.sin(), -r * a.cos())
    };
    closed(&(0..2 * points).map(at).collect::<Vec<_>>())
}

fn both(a: Outline, b: Outline) -> Outline {
    Outline {
        loops: [a.loops, b.loops].concat(),
    }
}

fn moved(o: &Outline, by: (f64, f64)) -> Outline {
    let by = Vec2::from(by);
    let loops = o.loops.iter();
    Outline {
        loops: loops
            .map(|(l, c)| (l.iter().map(|p| *p + by).collect(), *c))
            .collect(),
    }
}

/// A ring of straight sides with a square hole.
fn ring(outer: f64, hole: f64) -> Outline {
    let in_from = (outer - hole) / 2.0;
    both(
        rect(outer, outer),
        moved(&rect(hole, hole), (in_from, in_from)),
    )
}

// The measure.

type Seg = (Point, Point);

fn segments(o: &Outline) -> Vec<Seg> {
    let mut out = Vec::new();
    for (l, closed) in &o.loops {
        out.push((l[0], l[0]));
        out.extend(l.windows(2).map(|w| (w[0], w[1])));
        if *closed {
            out.push((l[l.len() - 1], l[0]));
        }
    }
    out
}

fn to_segment(p: Point, (a, b): Seg) -> f64 {
    let (u, v) = (b - a, p - a);
    let along = u.dot(v);
    if along <= 0.0 {
        p.distance(a)
    } else if along >= u.dot(u) {
        p.distance(b)
    } else {
        u.cross(v).abs() / u.hypot()
    }
}

fn between(a: Seg, b: Seg) -> f64 {
    let (u, v, w) = (a.1 - a.0, b.1 - b.0, b.0 - a.0);
    let d = u.cross(v);
    if d != 0.0 {
        let (s, t) = (w.cross(v) / d, w.cross(u) / d);
        if (0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&t) {
            return 0.0;
        }
    }
    let ends = [
        to_segment(a.0, b),
        to_segment(a.1, b),
        to_segment(b.0, a),
        to_segment(b.1, a),
    ];
    ends.into_iter().fold(f64::MAX, f64::min)
}

/// Whether `p` lies in a closed loop, by the angles it sees the sides at.
fn inside(p: Point, o: &Outline) -> bool {
    o.loops.iter().filter(|l| l.1).any(|(l, _)| {
        let angle: f64 = (0..l.len())
            .map(|i| {
                let (a, b) = (l[i] - p, l[(i + 1) % l.len()] - p);
                a.cross(b).atan2(a.dot(b))
            })
            .sum();
        angle.abs() > 1.0
    })
}

pub(crate) fn distance(a: &Outline, b: &Outline) -> f64 {
    let holds = |o: &Outline, i: &Outline| i.loops.iter().any(|(l, _)| inside(l[0], o));
    let b_segments = segments(b);
    let near = segments(a)
        .into_iter()
        .flat_map(|s| b_segments.iter().map(move |t| between(s, *t)))
        .fold(f64::MAX, f64::min);
    // On the other's line, the inside test means nothing.
    if near > 0.0 && (holds(a, b) || holds(b, a)) {
        return 0.0;
    }
    near
}

/// Whether a loop of `other` lies in a place that the lines of `o`
/// enclose: a flood from outside over cells of 0.1 mm does not get there.
pub(crate) fn in_a_hole(other: &Outline, o: &Outline) -> bool {
    const CELL: f64 = 0.1;
    let b = o.bounds().expect("a box").inflate(1.0, 1.0);
    let inside = |l: &&(Vec<Point>, bool)| l.0.iter().all(|p| b.contains(*p));
    let loops: Vec<_> = other.loops.iter().filter(inside).collect();
    if loops.is_empty() {
        return false;
    }
    let (w, h) = ((b.width() / CELL) as usize, (b.height() / CELL) as usize);
    let cell = |p: Point| {
        let at = (p - b.origin()) / CELL;
        (at.y as usize).min(h - 1) * w + (at.x as usize).min(w - 1)
    };
    const LINE: u8 = 1;
    const OUTSIDE: u8 = 2;
    let mut cells = vec![0; w * h];
    for (from, to) in segments(o) {
        let steps = (from.distance(to) / CELL * 3.0).ceil().max(1.0);
        for i in 0..=steps as usize {
            cells[cell(from.lerp(to, i as f64 / steps))] = LINE;
        }
    }
    let mut open = vec![0];
    while let Some(i) = open.pop() {
        if cells[i] != 0 {
            continue;
        }
        cells[i] = OUTSIDE;
        let (x, y) = (i % w, i / w);
        open.extend((x > 0).then(|| i - 1));
        open.extend((x + 1 < w).then_some(i + 1));
        open.extend((y > 0).then(|| i - w));
        open.extend((y + 1 < h).then_some(i + w));
    }
    // All of its points: one that touches the lines from outside may fall
    // into a cell beyond them.
    loops.iter().any(|l| {
        let of = |p: &Point| cells[cell(*p)];
        l.0.iter().all(|p| of(p) != OUTSIDE) && l.0.iter().any(|p| of(p) == 0)
    })
}

// A packing and its check.

struct Case<'a> {
    pieces: Vec<Outline>,
    /// The exact box of each piece, the box of its points when empty.
    boxes: Vec<Rect>,
    turns: &'a [Quarter],
    lists: Vec<Vec<(Outline, f64)>>,
    /// Which list a piece keeps clear of.
    of: fn(usize) -> usize,
    area: Rect,
    spacing: f64,
    tolerance: f64,
}

impl Case<'_> {
    fn new(pieces: Vec<Outline>, w: f64, h: f64, spacing: f64) -> Self {
        Case {
            pieces,
            boxes: Vec::new(),
            turns: &Quarter::ALL,
            lists: vec![Vec::new()],
            of: |_| 0,
            area: Rect::new(0.0, 0.0, w, h),
            spacing,
            tolerance: 0.0,
        }
    }

    fn around(mut self, obstacles: Vec<(Outline, f64)>) -> Self {
        self.lists = vec![obstacles];
        self
    }

    fn turning(mut self, turns: &'static [Quarter]) -> Self {
        self.turns = turns;
        self
    }

    fn bounds(&self, key: usize) -> Rect {
        let own = self.boxes.get(key).copied();
        own.unwrap_or_else(|| self.pieces[key].bounds().unwrap_or(Rect::ZERO))
    }

    fn item(&self, key: usize) -> ShapeItem<'_, usize> {
        ShapeItem {
            key,
            outline: &self.pieces[key],
            bounds: self.bounds(key),
            turns: self.turns,
        }
    }

    fn items(&self) -> Vec<ShapeItem<'_, usize>> {
        (0..self.pieces.len()).map(|k| self.item(k)).collect()
    }

    fn run(&self, work: Work, stop: &dyn Fn() -> bool) -> Option<ShapePacking<usize>> {
        self.run_items(&self.items(), work, stop)
    }

    fn run_items(
        &self,
        items: &[ShapeItem<usize>],
        work: Work,
        stop: &dyn Fn() -> bool,
    ) -> Option<ShapePacking<usize>> {
        let lists: Vec<Vec<Obstacle>> = (self.lists.iter())
            .map(|l| {
                l.iter()
                    .map(|(outline, distance_mm)| Obstacle {
                        outline,
                        distance_mm: *distance_mm,
                    })
                    .collect()
            })
            .collect();
        let spacing = Spacing {
            mm: self.spacing,
            tolerance_mm: self.tolerance,
        };
        let of = |k: &usize| (self.of)(*k);
        pack_shapes(items, &lists, of, self.area, spacing, work, stop)
    }

    /// Packs without a limit and checks the result.
    fn packed(&self) -> ShapePacking<usize> {
        let p = self.run(NO_LIMIT, &|| false).expect("nobody stops it");
        assert!(p.passes > 0);
        self.check(&p);
        p
    }

    /// The pieces that `p` places, where it puts them.
    fn places(&self, p: &ShapePacking<usize>) -> Vec<(usize, Outline)> {
        let place = |s: &flatcraft_engine::shape_pack::PlacedShape<usize>| {
            let o = &self.pieces[s.key];
            let c = self.bounds(s.key).center();
            let to = |q: &Point| rotate_about(*q, c, s.turn.degrees()) + s.delta;
            let loops = o.loops.iter();
            let loops = loops.map(|(l, c)| (l.iter().map(to).collect(), *c));
            (
                s.key,
                Outline {
                    loops: loops.collect(),
                },
            )
        };
        p.placed.iter().map(place).collect()
    }

    fn check(&self, p: &ShapePacking<usize>) {
        let placed = self.places(p);
        let keys: BTreeSet<usize> = (placed.iter().map(|p| p.0))
            .chain(p.did_not_fit.iter().copied())
            .collect();
        assert_eq!(keys.len(), self.pieces.len(), "every piece is told of");
        assert_eq!(placed.len() + p.did_not_fit.len(), self.pieces.len());
        assert!(p.placed.iter().all(|s| self.turns.contains(&s.turn)));
        let error = 2.0 * self.tolerance;
        let over = FRAME_FIT_MM + 1e-9;
        let (mut bottom, mut right) = (self.area.y0, self.area.x0);
        for (n, (key, o)) in placed.iter().enumerate() {
            let s = p.placed[n];
            let b = self.bounds(*key);
            let turn = |q| rotate_about(q, b.center(), s.turn.degrees()) + s.delta;
            let b = Rect::from_points(turn(b.origin()), turn(Point::new(b.x1, b.y1)));
            assert!(
                b.x0 >= self.area.x0 - over
                    && b.y0 >= self.area.y0 - over
                    && b.x1 <= self.area.x1 + over
                    && b.y1 <= self.area.y1 + over,
                "{key} at {b:?} leaves {:?}",
                self.area
            );
            (bottom, right) = (bottom.max(b.y1), right.max(b.x1));
            for (other, q) in &placed[..n] {
                let d = distance(o, q);
                assert!(
                    d > 0.0 && d >= self.spacing + error - EXACT,
                    "{key} is {d} from {other}, not {}",
                    self.spacing + error
                );
                let hole = in_a_hole(o, q) || in_a_hole(q, o);
                assert!(!hole, "{key} and {other}, one in a hole of the other");
            }
            for (i, (q, least)) in self.lists[(self.of)(*key)].iter().enumerate() {
                let d = distance(o, q);
                assert!(
                    d > 0.0 && d >= least + error - EXACT,
                    "{key} is {d} from obstacle {i}, not {}",
                    least + error
                );
                let hole = in_a_hole(o, q) || in_a_hole(q, o);
                assert!(!hole, "{key} and obstacle {i}, one in a hole of the other");
            }
        }
        assert!((p.bottom - bottom).abs() < 1e-9 && (p.right - right).abs() < 1e-9);
    }
}

fn left(p: &ShapePacking<usize>) -> Vec<usize> {
    let mut left = p.did_not_fit.clone();
    left.sort_unstable();
    left
}

// One thing at a time.

#[test]
fn two_l_shapes_interlock_closer_than_their_boxes() {
    let c = Case::new(vec![elle(40.0, 60.0, 10.0); 2], 60.0, 300.0, 2.0);
    let p = c.packed();
    let boxes: Vec<Rect> = c.places(&p).iter().filter_map(|o| o.1.bounds()).collect();
    assert_eq!(boxes.len(), 2);
    assert!(boxes[0].intersect(boxes[1]).area() > 100.0, "{boxes:?}");
    let item = |key| PackItem {
        key,
        bounds: Rect::new(0.0, 0.0, 40.0, 60.0),
        turned: Some(Vec2::new(60.0, 40.0)),
    };
    let by_boxes = pack(&[item(0), item(1)], &[], c.area, 2.0);
    assert!(
        p.bottom < by_boxes.bottom - 5.0,
        "{} {}",
        p.bottom,
        by_boxes.bottom
    );
}

#[test]
fn pieces_are_pushed_together_until_the_distance_is_exact() {
    for tolerance in [0.0, 0.01] {
        let mut c = Case::new(vec![rect(10.0, 10.0); 4], 31.3, 100.0, 2.3);
        c.tolerance = tolerance;
        let at: Vec<Rect> = (c.places(&c.packed()).iter())
            .filter_map(|o| o.1.bounds())
            .collect();
        assert_eq!(at.len(), 4);
        // To the edge there is no distance, so no error to allow for.
        let step = 12.3 + 2.0 * tolerance;
        for (b, (x, y)) in at.iter().zip([(0.0, 0.0), (step, 0.0), (0.0, step)]) {
            let off = (b.x0 - x).abs() + (b.y0 - y).abs();
            assert!(off < 2.0 * EXACT, "{b:?} is not at {x} {y}");
        }
    }
}

#[test]
fn an_obstacle_has_a_distance_of_its_own() {
    // Nearer and farther than the pieces are to each other.
    for d in [0.0, 1.0, 3.0, 7.7] {
        let bar = moved(&rect(10.0, 100.0), (0.0, 0.0));
        let c = Case::new(vec![rect(20.0, 20.0); 2], 60.0, 100.0, 3.0);
        let c = c.turning(OFF).around(vec![(bar, d)]);
        let p = c.packed();
        assert!(left(&p).is_empty());
        let x = c.places(&p)[0].1.bounds().expect("a box").x0;
        assert!((x - 10.0 - d).abs() < 2.0 * EXACT, "{x} at distance {d}");
    }
}

#[test]
fn a_piece_keeps_clear_of_its_own_list_and_of_every_other_piece() {
    let mut c = Case::new(vec![rect(20.0, 20.0); 4], 42.6, 20.0, 2.0).turning(OFF);
    let (l, r) = (rect(20.0, 20.0), moved(&rect(20.0, 20.0), (22.6, 0.0)));
    c.lists = vec![vec![(l, 2.0)], vec![(r, 2.0)]];
    c.of = |k| k % 2;
    let p = c.packed();
    let x = |k: usize| {
        let at = c.places(&p).into_iter().find(|o| o.0 == k)?;
        Some(at.1.bounds()?.x0)
    };
    // The even one goes where only the odd ones are kept away, and back.
    assert!(x(0).is_some_and(|x| (x - 22.0).abs() < 1e-5), "{p:?}");
    assert!(x(1).is_some_and(|x| x.abs() < 1e-5), "{p:?}");
    assert_eq!(left(&p), [2, 3]);
}

#[test]
fn nothing_goes_into_a_hole() {
    // Room for the ring alone, and a hole that would hold the small ones.
    let c = Case::new(vec![ring(100.0, 80.0), rect(10.0, 10.0)], 104.0, 104.0, 2.0);
    assert_eq!(left(&c.packed()), [1]);
    // A ring that stays.
    let c = Case::new(vec![rect(10.0, 10.0), star(5, 6.0)], 100.0, 100.0, 1.0);
    let c = c.around(vec![(ring(100.0, 80.0), 1.0)]);
    assert_eq!(left(&c.packed()), [0, 1]);
    // And a ring that would go around what stays.
    let c = Case::new(vec![ring(100.0, 80.0)], 104.0, 104.0, 2.0);
    let c = c.around(vec![(moved(&rect(4.0, 4.0), (50.0, 50.0)), 2.0)]);
    assert_eq!(left(&c.packed()), [0]);
}

/// Drawings that enclose a square of 60 from 20 to 80, none with a loop
/// that is wound around it, in an outline of 100.
fn enclosing() -> Vec<(&'static str, Outline)> {
    let bar = |x: f64, y: f64, w: f64, h: f64| moved(&rect(w, h), (x, y));
    let bars = [
        bar(0.0, 0.0, 100.0, 20.0),
        bar(80.0, 0.0, 20.0, 100.0),
        bar(0.0, 80.0, 100.0, 20.0),
        bar(0.0, 0.0, 20.0, 100.0),
    ];
    let half = [
        (50.0, 0.0),
        (0.0, 0.0),
        (0.0, 100.0),
        (50.0, 100.0),
        (50.0, 80.0),
        (20.0, 80.0),
        (20.0, 20.0),
        (50.0, 20.0),
    ];
    let other: Vec<(f64, f64)> = half.iter().map(|p| (100.0 - p.0, p.1)).collect();
    // Around the outside, in by a slit, around the hole the other way.
    let keyhole = [
        (0.0, 0.0),
        (100.0, 0.0),
        (100.0, 100.0),
        (0.0, 100.0),
        (0.0, 50.0),
        (20.0, 50.0),
        (20.0, 80.0),
        (80.0, 80.0),
        (80.0, 20.0),
        (20.0, 20.0),
        (20.0, 50.0),
        (0.0, 50.0),
    ];
    let corners = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
    let mut round = corners.to_vec();
    round.push((0.0, 0.004));
    let side = |i: usize| open(&[corners[i], corners[(i + 1) % 4]]);
    let join = |parts: Vec<Outline>| parts.into_iter().reduce(both).expect("a part");
    vec![
        ("four bars", join(bars.to_vec())),
        ("two halves", both(closed(&half), closed(&other))),
        ("a keyhole", closed(&keyhole)),
        ("an open line around", open(&round)),
        ("four lines", join((0..4).map(side).collect())),
    ]
}

#[test]
fn nothing_goes_into_what_several_lines_enclose() {
    let small = || vec![rect(10.0, 10.0), open(&[(0.0, 0.0)]), star(5, 6.0)];
    for (name, o) in enclosing() {
        for turn in [OFF, &Quarter::ALL] {
            // A piece with a hole, room for nothing else.
            let mut pieces = small();
            pieces.push(o.clone());
            let c = Case::new(pieces, 100.3, 100.3, 1.0).turning(turn);
            assert_eq!(left(&c.packed()), [0, 1, 2], "{name} as a piece");
            // One that stays, also with a hole that is cut by the edge.
            for by in [(0.0, 0.0), (-37.0, -41.0)] {
                let c = Case::new(small(), 100.0 + by.0, 100.0 + by.1, 1.0);
                let c = c.turning(turn).around(vec![(moved(&o, by), 1.0)]);
                assert_eq!(left(&c.packed()), [0, 1, 2], "{name} as an obstacle");
            }
            // It does not go around what stays.
            let stays = moved(&rect(4.0, 4.0), (50.0, 50.0));
            let c = Case::new(vec![o.clone()], 104.0, 104.0, 2.0);
            let c = c.turning(turn).around(vec![(stays, 2.0)]);
            assert_eq!(left(&c.packed()), [0], "{name} around an obstacle");
        }
    }
}

#[test]
fn a_bay_with_an_open_mouth_is_used() {
    // Three bars and three lines, a mouth of 3 mm in the fourth side.
    let bar = |x: f64, y: f64, w: f64, h: f64| moved(&rect(w, h), (x, y));
    let bars = [
        bar(0.0, 0.0, 100.0, 5.0),
        bar(95.0, 0.0, 5.0, 100.0),
        bar(0.0, 95.0, 100.0, 5.0),
        bar(0.0, 0.0, 5.0, 60.0),
        bar(0.0, 63.0, 5.0, 37.0),
    ];
    let bay = bars.into_iter().reduce(both).expect("a bay");
    let line = open(&[
        (0.0, 60.0),
        (0.0, 0.0),
        (100.0, 0.0),
        (100.0, 100.0),
        (0.0, 100.0),
        (0.0, 63.0),
    ]);
    for bay in [bay, line] {
        let c = Case::new(vec![bay.clone(), rect(50.0, 50.0)], 100.3, 100.3, 2.0);
        assert!(left(&c.packed()).is_empty());
        let c = Case::new(vec![rect(50.0, 50.0)], 100.0, 100.0, 2.0);
        assert!(left(&c.around(vec![(bay, 2.0)]).packed()).is_empty());
    }
}

#[test]
fn two_pieces_that_enclose_a_place_are_no_hole() {
    // Two brackets, 1 mm from each other, each with an open side of its own.
    let bracket = |back: f64, arms: f64| {
        let arm = |y: f64| moved(&rect(49.5, 5.0), (arms, y));
        let back = moved(&rect(5.0, 100.0), (back, 0.0));
        both(back, both(arm(0.0), arm(95.0)))
    };
    let around = vec![(bracket(0.0, 0.0), 2.0), (bracket(95.0, 50.5), 2.0)];
    let c = Case::new(vec![rect(50.0, 50.0)], 100.0, 100.0, 2.0);
    assert!(left(&c.around(around).packed()).is_empty());
}

#[test]
fn an_open_line_is_only_its_line() {
    // The same corners as a frame with one side open.
    let c = [(90.0, 0.0), (0.0, 0.0), (0.0, 100.0), (90.0, 100.0)];
    let case = |o: Outline| Case::new(vec![o, rect(50.0, 50.0)], 90.0, 100.0, 2.0);
    assert!(left(&case(open(&c)).packed()).is_empty());
    assert_eq!(left(&case(closed(&c)).packed()), [1]);
}

#[test]
fn a_piece_fits_between_the_loose_parts_of_another() {
    let two = both(rect(20.0, 40.0), moved(&rect(20.0, 40.0), (80.0, 0.0)));
    let c = Case::new(vec![two, rect(50.0, 40.0)], 100.0, 40.0, 2.0);
    let p = c.packed();
    assert!(left(&p).is_empty(), "{p:?}");
}

#[test]
fn lines_and_dots_keep_their_distance() {
    let pieces = vec![
        open(&[(5.0, 5.0)]),
        closed(&[(5.0, 5.0)]),
        closed(&[(5.0, 5.0), (5.0, 5.0)]),
        open(&[(0.0, 0.0), (30.0, 0.0)]),
        closed(&[(0.0, 0.0), (0.0, 30.0)]),
        open(&[(0.0, 0.0), (20.0, 20.0)]),
        open(&[(0.0, 0.0), (5.0, 9.0), (10.0, 0.0), (15.0, 9.0)]),
    ];
    for spacing in [0.0, 2.0] {
        let c = Case::new(pieces.clone(), 40.0, 60.0, spacing);
        assert!(left(&c.packed()).is_empty());
    }
}

#[test]
fn what_cannot_be_placed_is_left_over() {
    let pieces = vec![
        rect(60.0, 60.0),
        rect(10.0, 10.0),
        rect(10.0, 200.0),
        Outline::default(),
        closed(&[(0.0, 0.0), (f64::NAN, 1.0), (4.0, 4.0)]),
        Outline {
            loops: vec![(Vec::new(), true)],
        },
    ];
    let c = Case::new(pieces, 50.0, 50.0, 2.0);
    let p = c.packed();
    assert_eq!(left(&p), [0, 2, 3, 4, 5]);
    // One loop without points does no harm to the others.
    let mut half = rect(10.0, 10.0);
    half.loops.push((Vec::new(), false));
    let c = Case::new(vec![half], 50.0, 50.0, 2.0);
    let p = c.run(NO_LIMIT, &|| false).expect("nobody stops it");
    assert_eq!(p.placed.len(), 1);
    // No turn allowed at all, no area, nothing to do.
    let none = Case::new(vec![rect(5.0, 5.0)], 50.0, 50.0, 2.0).turning(&[]);
    assert_eq!(left(&none.packed()), [0]);
    let none = Case::new(vec![rect(5.0, 5.0)], 0.0, 0.0, 2.0);
    assert_eq!(left(&none.packed()), [0]);
    let p = Case::new(Vec::new(), 50.0, 50.0, 2.0).packed();
    assert!(p.placed.is_empty() && p.did_not_fit.is_empty());
}

#[test]
fn a_piece_as_large_as_the_area_fits_like_its_box_does() {
    const HAIR: f64 = FRAME_FIT_MM * 0.9;
    for tolerance in [0.0, 0.01, 0.02] {
        for turn in Quarter::ALL {
            let fits = |w: f64, h: f64, (aw, ah): (f64, f64)| {
                let turned = matches!(turn, Quarter::Deg90 | Quarter::Deg270);
                let (aw, ah) = if turned { (ah, aw) } else { (aw, ah) };
                let mut c = Case::new(vec![regular(24, 1.0)], aw, ah, 2.0);
                // The outline stands out of the exact box by the error.
                let (x, y) = (w / 2.0 + tolerance, h / 2.0 + tolerance);
                let p = [(-x, 0.0), (0.0, -y), (x, 0.0), (0.0, y)];
                c.pieces = vec![moved(&closed(&p), (77.0, -5.0))];
                c.boxes = vec![Rect::from_center_size((77.0, -5.0), (w, h))];
                c.tolerance = tolerance;
                let turns = [turn];
                let item = ShapeItem {
                    turns: &turns,
                    ..c.item(0)
                };
                let p = c.run_items(&[item], NO_LIMIT, &|| false);
                let p = p.expect("nobody stops it");
                c.check(&p);
                assert!(p.placed.iter().all(|s| s.turn == turn));
                p.placed.len() == 1
            };
            // As wide, as high, and both.
            assert!(fits(50.0, 20.0, (50.0, 90.0)), "{tolerance} {turn:?}");
            assert!(fits(50.0, 20.0, (90.0, 20.0)), "{tolerance} {turn:?}");
            assert!(fits(50.0, 20.0, (50.0, 20.0)), "{tolerance} {turn:?}");
            assert!(fits(50.0 + HAIR, 20.0 + HAIR, (50.0, 20.0)));
            assert!(!fits(50.0 + 3.0 * HAIR, 20.0, (50.0, 20.0)));
            assert!(!fits(50.0, 20.0 + 3.0 * HAIR, (50.0, 20.0)));
        }
    }
}

#[test]
fn the_last_piece_may_stand_flush_with_the_edge() {
    // The room is less than a cell larger than what the three need.
    for tolerance in [0.0, 0.02] {
        for more in [0.001, 0.2, 0.45] {
            let need = 3.0 * 10.3 + 2.0 * (2.0 + 2.0 * tolerance) + more;
            for (w, h) in [(need, 10.3), (10.3, need)] {
                let mut c = Case::new(vec![rect(10.3, 10.3); 3], w, h, 2.0);
                c.tolerance = tolerance;
                assert!(left(&c.packed()).is_empty(), "{tolerance} {more} {w} {h}");
            }
        }
    }
}

/// Squares in a row that is exactly long enough for them: the hair that each
/// stays away from the next one adds up, and the last one still fits.
#[test]
fn pieces_that_fit_to_the_hair_all_fit() {
    for tolerance in [0.0, 0.01] {
        for (side, count) in [(10.0, 2), (10.0, 3), (10.3, 3), (17.77, 5), (7.9, 12)] {
            for turns in [&Quarter::ALL[..], OFF] {
                let n = count as f64;
                let long = n * side + (n - 1.0) * (2.0 + 2.0 * tolerance);
                for (w, h) in [(long, side), (side, long)] {
                    let mut c = Case::new(vec![rect(side, side); count], w, h, 2.0);
                    c.turns = turns;
                    c.tolerance = tolerance;
                    assert_eq!(left(&c.packed()), [0; 0], "{tolerance} {side} {w} {h}");
                    // Clearly less room is not enough.
                    c.area = Rect::new(0.0, 0.0, w - 0.002, h - 0.002);
                    assert!(!left(&c.packed()).is_empty(), "{tolerance} {side}");
                }
            }
        }
    }
}

/// An outline that is not inside of its box would stand over the edge or in
/// another piece: it is left over, and the others are packed.
#[test]
fn an_outline_outside_of_its_box_is_left_over() {
    let with = |bounds: Rect, tolerance: f64| {
        let mut c = Case::new(vec![rect(10.0, 10.0); 2], 60.0, 60.0, 2.0);
        c.boxes = vec![bounds, c.bounds(1)];
        c.tolerance = tolerance;
        left(&c.packed())
    };
    assert_eq!(with(Rect::new(0.0, 0.0, 10.0, 10.0), 0.0), [0; 0]);
    assert_eq!(with(Rect::new(0.01, 0.01, 9.99, 9.99), 0.01), [0; 0]);
    for (x0, y0, x1, y1) in [
        (0.1, 0.0, 10.0, 10.0),
        (0.0, 0.1, 10.0, 10.0),
        (0.0, 0.0, 9.9, 10.0),
        (0.0, 0.0, 10.0, 9.9),
        // The outline is far from it.
        (900.0, 900.0, 910.0, 910.0),
        (4.0, 4.0, 5.0, 5.0),
        // Swapped.
        (10.0, 0.0, 0.0, 10.0),
        (0.0, 10.0, 10.0, 0.0),
        (10.0, 10.0, 0.0, 0.0),
        (0.0, 0.0, f64::NAN, 10.0),
        (0.0, 0.0, f64::INFINITY, 10.0),
    ] {
        let bounds = Rect::new(x0, y0, x1, y1);
        assert_eq!(with(bounds, 0.0), [0], "{bounds:?}");
        assert_eq!(with(bounds, 0.01), [0], "{bounds:?}");
    }
    // A large error does not make the room between the cells larger.
    assert_eq!(with(Rect::new(4.0, 4.0, 5.0, 5.0), 9.0), [0]);
}

#[test]
fn obstacles_over_the_edge_count_and_far_ones_do_not() {
    let square = || rect(20.0, 20.0);
    // Room for four, and up to a cell more that the search may lose.
    let with = |o: Vec<(Outline, f64)>| {
        let c = Case::new(vec![square(); 4], 42.6, 42.6, 2.0).around(o);
        left(&c.packed()).len()
    };
    assert_eq!(with(Vec::new()), 0);
    assert_eq!(with(vec![(moved(&square(), (-15.0, -15.0)), 2.0)]), 1);
    assert_eq!(with(vec![(moved(&square(), (37.0, 30.0)), 2.0)]), 1);
    assert_eq!(
        with(vec![(moved(&rect(400.0, 400.0), (-100.0, -100.0)), 2.0)]),
        4
    );
    // Outside, but its distance reaches in: from the left and from below.
    assert_eq!(with(vec![(moved(&rect(5.0, 90.0), (-9.0, 0.0)), 10.0)]), 2);
    assert_eq!(with(vec![(moved(&rect(90.0, 5.0), (0.0, 46.0)), 10.0)]), 2);
    let far = |x, y| (moved(&rect(1e6, 1e6), (x, y)), 2.0);
    let around = vec![far(-2e6, 0.0), far(0.0, -2e6), far(1e6, 0.0), far(0.0, 1e9)];
    assert_eq!(with(around), 0);
    // Farther away than the cells can be counted.
    for d in [1e10, 1e13] {
        let around = vec![far(-d, 0.0), far(0.0, -d), far(d, 0.0), far(0.0, d)];
        assert_eq!(with(around), 0);
    }
}

#[test]
fn distance_0_and_distance_100() {
    let c = Case::new(vec![rect(10.0, 10.0); 9], 31.0, 31.0, 0.0);
    assert!(left(&c.packed()).is_empty());
    let c = Case::new(vec![rect(10.0, 10.0); 5], 121.0, 11.0, 100.0);
    assert_eq!(left(&c.packed()).len(), 3);
    // A distance no second piece can keep, however large it is.
    let c = Case::new(vec![rect(10.0, 10.0); 3], 120.0, 120.0, 1e12);
    assert_eq!(left(&c.packed()).len(), 2);
}

#[test]
fn only_the_turns_that_are_allowed_are_taken() {
    let bar = || vec![rect(80.0, 10.0)];
    let room = |turns| left(&Case::new(bar(), 20.0, 100.0, 2.0).turning(turns).packed()).len();
    assert_eq!(room(OFF), 1);
    assert_eq!(room(&[Quarter::Deg0, Quarter::Deg180]), 1);
    assert_eq!(room(&[Quarter::Deg0, Quarter::Deg90]), 0);
    // Triangles gain from half turns, and one that need not turn does not.
    let bunting = |turns| {
        let t = closed(&[(0.0, 0.0), (40.0, 0.0), (20.0, 50.0)]);
        Case::new(vec![t; 6], 100.0, 500.0, 2.0)
            .turning(turns)
            .packed()
    };
    let (off, half) = (bunting(OFF), bunting(&[Quarter::Deg180, Quarter::Deg0]));
    assert!(half.bottom < off.bottom - 10.0);
    let one = Case::new(vec![elle(20.0, 20.0, 5.0)], 100.0, 100.0, 2.0).packed();
    assert_eq!(one.placed[0].turn, Quarter::Deg0);
}

#[test]
fn copies_may_have_turns_of_their_own() {
    // A bar looks the same after a half turn, but only one may stay as it is.
    let c = Case::new(vec![rect(30.0, 10.0); 2], 100.0, 100.0, 2.0);
    let turns: [&[Quarter]; 2] = [&Quarter::ALL, &[Quarter::Deg180]];
    let item = |key: usize| ShapeItem {
        turns: turns[key],
        ..c.item(key)
    };
    let p = c.run_items(&[item(0), item(1)], NO_LIMIT, &|| false);
    let p = p.expect("nobody stops it");
    c.check(&p);
    let turn = |k| p.placed.iter().find(|s| s.key == k).map(|s| s.turn);
    assert_eq!(turn(0), Some(Quarter::Deg0));
    assert_eq!(turn(1), Some(Quarter::Deg180));
    // The other way round: the one that may stay as it is does not turn
    // because the one before it had to.
    let first = ShapeItem {
        turns: turns[1],
        ..c.item(0)
    };
    let p = c.run_items(&[first, c.item(1)], NO_LIMIT, &|| false);
    let p = p.expect("nobody stops it");
    let turn = |k| p.placed.iter().find(|s| s.key == k).map(|s| s.turn);
    assert_eq!(turn(0), Some(Quarter::Deg180));
    assert_eq!(turn(1), Some(Quarter::Deg0));
}

#[test]
fn long_bars_on_a_wide_area_do_not_slip_through() {
    // Longer than one look at the cells can cover.
    let bars = (0..6).map(|i| rect(2500.0 - f64::from(i), 7.0)).collect();
    let dot = moved(&rect(1.0, 1.0), (1301.0, 3.0));
    let c = Case::new(bars, 2600.0, 70.0, 2.0)
        .turning(OFF)
        .around(vec![(dot, 2.0)]);
    let p = c.packed();
    assert!(left(&p).is_empty(), "{p:?}");
}

#[test]
fn a_loop_that_crosses_itself_is_filled() {
    // The five corners of a star drawn in one line: its middle is wound
    // around twice.
    let at = |i: usize| {
        let a = (i * 2) as f64 / 5.0 * std::f64::consts::TAU;
        (50.0 * a.sin(), -50.0 * a.cos())
    };
    let pentagram = closed(&(0..5).map(at).collect::<Vec<_>>());
    let c = Case::new(vec![rect(8.0, 8.0)], 9.0, 9.0, 0.5);
    let c = c.around(vec![(moved(&pentagram, (4.5, 4.5)), 0.5)]);
    assert_eq!(left(&c.packed()), [0]);
}

// Same input, same result.

fn mixed(n: usize) -> Vec<Outline> {
    (0..n)
        .map(|i| {
            let k = 1.0 + (i % 7) as f64 * 0.17;
            match i % 4 {
                0 => star(5, 9.0 * k),
                1 => elle(14.0 * k, 20.0 * k, 5.0 * k),
                2 => regular(24, 7.0 * k),
                _ => rect(18.0 * k, 5.0 * k),
            }
        })
        .collect()
}

#[test]
fn the_order_of_the_pieces_changes_nothing() {
    let c = Case::new(mixed(24), 90.0, 200.0, 2.0);
    let items = c.items();
    let first = c.packed();
    assert_eq!(c.packed(), first, "twice the same, the work too");
    for by in [1, 5, 13] {
        let mut other = items.clone();
        other.rotate_left(by);
        other.reverse();
        let p = c.run_items(&other, NO_LIMIT, &|| false);
        assert_eq!(p.as_ref(), Some(&first));
    }
}

#[test]
fn copies_that_lie_elsewhere_are_still_copies() {
    let here = Case::new(vec![star(5, 12.0); 20], 90.0, 200.0, 2.0);
    let mut there = Case::new(Vec::new(), 90.0, 200.0, 2.0);
    there.pieces = (0..20)
        .map(|i| moved(&here.pieces[0], (f64::from(i) * 13.7, f64::from(i) * 3.3)))
        .collect();
    let (a, b) = (here.packed(), there.packed());
    assert!((a.bottom - b.bottom).abs() < 1e-5);
    let turns = |p: &ShapePacking<usize>| p.placed.iter().map(|s| s.turn).collect::<Vec<_>>();
    assert_eq!(turns(&a), turns(&b));
    // Prepared once for all, so no more is looked at than for one shape.
    let (a, b) = (a.work_done.0 as f64, b.work_done.0 as f64);
    assert!((a / b - 1.0).abs() < 0.05, "{a} {b}");
}

#[test]
fn stop_ends_it_at_any_time() {
    let c = Case::new(mixed(24), 90.0, 200.0, 2.0);
    let asked = Cell::new(0);
    let done = c.run(NO_LIMIT, &|| {
        asked.set(asked.get() + 1);
        false
    });
    assert!(done.is_some());
    let times = asked.get();
    assert!(times > 10, "it asked only {times} times");
    for at in [1, 2, times / 2, times] {
        asked.set(0);
        let p = c.run(NO_LIMIT, &|| {
            asked.set(asked.get() + 1);
            asked.get() >= at
        });
        assert!(p.is_none(), "stopped at {at}");
        assert_eq!(asked.get(), at, "it goes on after a stop");
    }
}

#[test]
fn a_work_limit_gives_whole_passes_only() {
    let c = Case::new(mixed(16), 70.0, 200.0, 2.0);
    let all = c.packed();
    assert!(all.passes > 2);
    let mut seen = BTreeSet::new();
    let mut last = f64::MAX;
    for share in 0..=20 {
        let work = Work(all.work_done.0 * share / 20);
        let p = c.run(work, &|| false).expect("nobody stops it");
        assert_eq!(p.work_done, c.run(work, &|| false).unwrap().work_done);
        c.check(&p);
        if p.passes == 0 {
            assert!(p.placed.is_empty(), "not a part of a pass");
        } else {
            assert!(p.bottom <= last, "more work is never worse");
            last = p.bottom;
        }
        seen.insert(p.passes);
    }
    assert!(seen.contains(&0) && seen.contains(&1) && seen.contains(&all.passes));
    // The last whole pass costs exactly what is counted.
    let less = c.run(Work(all.work_done.0 - 1), &|| false).expect("a run");
    assert_eq!(less.passes, all.passes - 1);
    assert_eq!(c.run(all.work_done, &|| false), Some(all));
}

#[test]
fn many_points_do_not_cost_all_against_all() {
    let work = |points: usize, spacing: f64| {
        let pieces = vec![
            regular(points, 30.0),
            regular(points, 25.0),
            regular(points, 20.0),
        ];
        let c = Case::new(pieces, 400.0, 130.0, spacing);
        let p = c.run(NO_LIMIT, &|| false).expect("nobody stops it");
        assert!(p.did_not_fit.is_empty());
        p.work_done.0 as f64
    };
    // 8 times the points: all against all would be 64 times the work.
    for spacing in [2.0, 80.0] {
        let (few, many) = (work(1000, spacing), work(8000, spacing));
        assert!(many < 12.0 * few, "{spacing}: {few} {many}");
    }
}

#[test]
fn a_wild_drawing_stops_near_the_limit() {
    // 10,000 lines of 1 m: millions of cells before anything is packed.
    let zigzag = |i: u32| (f64::from(i) * 0.1, f64::from(i % 2) * 1000.0);
    let zigzag = open(&(0..=10_000).map(zigzag).collect::<Vec<_>>());
    let small = || rect(10.0, 10.0);
    let as_piece = Case::new(vec![zigzag.clone(), small()], 1100.0, 1100.0, 5.0);
    let as_obstacle = Case::new(vec![small()], 1100.0, 1100.0, 5.0);
    let as_obstacle = as_obstacle.around(vec![(zigzag, 9.0)]);
    for c in [as_piece, as_obstacle] {
        for limit in [2_000_000, 5_000_000] {
            let p = c.run(Work(limit), &|| false).expect("nobody stops it");
            let done = p.work_done.0;
            assert!(
                p.passes == 0 && done < limit + limit / 10,
                "{done} of {limit}"
            );
        }
        // And the question about stopping goes on while it is prepared.
        let asked = Cell::new(0);
        let p = c.run(NO_LIMIT, &|| {
            asked.set(asked.get() + 1);
            asked.get() > 50
        });
        assert!(p.is_none() && asked.get() == 51);
    }
}

#[test]
fn a_second_list_costs_little() {
    // Every piece is marked in all lists. Else the cells would offer taken
    // places, and the exact distance had to refuse them one by one.
    let mut c = Case::new(mixed(40), 90.0, 400.0, 2.0);
    let one = c.packed();
    c.lists = vec![Vec::new(), Vec::new()];
    c.of = |k| k % 2;
    let two = c.packed();
    assert_eq!(two.placed, one.placed);
    let (one, two) = (one.work_done.0 as f64, two.work_done.0 as f64);
    assert!(two < 1.5 * one, "{one} {two}");
}

// Anything.

/// Random numbers from a fixed seed (splitmix64).
pub(crate) struct Rng(pub(crate) u64);

impl Rng {
    pub(crate) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub(crate) fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    pub(crate) fn range(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())]
    }
}

fn random_shape(r: &mut Rng) -> Outline {
    let k = r.range(4.0, 22.0);
    let scribble = |r: &mut Rng| {
        let n = 3 + r.below(6);
        (0..n)
            .map(|_| (r.range(0.0, k), r.range(0.0, k)))
            .collect::<Vec<_>>()
    };
    let o = match r.below(12) {
        0 => rect(k, r.range(1.0, 20.0)),
        1 => elle(k, r.range(k, 2.0 * k), k * 0.25),
        2 => star(5, k),
        3 => ring(2.0 * k, k * r.range(0.4, 1.8)),
        4 => regular(7 + r.below(20), k),
        5 => closed(&scribble(r)),
        6 => open(&scribble(r)),
        7 => both(
            star(4, k * 0.5),
            moved(&rect(k * 0.4, k), (r.range(0.0, 40.0), 0.0)),
        ),
        9 => {
            // Bars or lines around a hole, now and then with a mouth.
            let mouth = r.pick(&[0.0, 0.0, 0.05, 3.0]);
            let bar = r.pick(&[0.0, k * 0.1]);
            let side = |x: f64, y: f64, w: f64, h: f64| match bar {
                0.0 => open(&[(x, y), (x + w, y + h)]),
                _ => moved(&rect(w.max(bar), h.max(bar)), (x, y)),
            };
            let e = 2.0 * k;
            [
                side(0.0, e, e, 0.0),
                side(e, 0.0, 0.0, e),
                side(0.0, 0.0, 0.0, e - mouth),
            ]
            .into_iter()
            .fold(side(0.0, 0.0, e, 0.0), both)
        }
        10 => {
            // Two halves that touch.
            let (a, t) = (k, k * 0.2);
            let half = |s: f64| {
                closed(&[
                    (0.0, 0.0),
                    (s * a, 0.0),
                    (s * a, 2.0 * a),
                    (0.0, 2.0 * a),
                    (0.0, 2.0 * a - t),
                    (s * (a - t), 2.0 * a - t),
                    (s * (a - t), t),
                    (0.0, t),
                ])
            };
            both(half(1.0), half(-1.0))
        }
        8 => open(&[(0.0, 0.0), (k, r.range(-k, k))]),
        _ => open(&[(0.0, 0.0)]),
    };
    moved(&o, (r.range(-50.0, 300.0), r.range(-50.0, 300.0)))
}

#[test]
fn random_pieces_never_stand_too_near() {
    const TURNS: [&[Quarter]; 3] = [
        &Quarter::ALL,
        OFF,
        &[Quarter::Deg90, Quarter::Deg0, Quarter::Deg270],
    ];
    let (mut placed, mut left, mut close) = (0, 0, 0);
    for seed in 0..400 {
        let r = &mut Rng(seed);
        let corner = Point::new(r.range(-20.0, 20.0), r.range(-20.0, 20.0));
        let (w, h) = (r.range(20.0, 140.0), r.range(20.0, 140.0));
        let shapes: Vec<Outline> = (0..1 + r.below(12)).map(|_| random_shape(r)).collect();
        let pieces = (0..shapes.len()).map(|_| shapes[r.below(shapes.len())].clone());
        let mut c = Case::new(pieces.collect(), w, h, r.pick(&[0.0, 0.3, 2.0, 5.0, 100.0]));
        c.area = Rect::from_origin_size(corner, (w, h));
        c.turns = r.pick(&TURNS);
        c.tolerance = r.pick(&[0.0, 0.0, 0.01, 0.1]);
        let list = |r: &mut Rng| -> Vec<(Outline, f64)> {
            (0..r.below(4))
                .map(|_| {
                    let o = random_shape(r);
                    let b = o.bounds().expect("a box");
                    let to = Vec2::new(r.range(-10.0, w), r.range(-10.0, h));
                    let by = corner + to - b.origin();
                    (moved(&o, (by.x, by.y)), r.pick(&[0.0, 1.0, 2.0, 8.0]))
                })
                .collect()
        };
        c.lists = vec![list(r), list(r)];
        c.of = |k| k % 2;
        // The exact box is up to the error smaller or larger.
        let off = r.range(-1.0, 1.0) * c.tolerance;
        c.boxes = (0..c.pieces.len())
            .map(|k| {
                let b = c.bounds(k);
                b.inflate(off.max(-b.width() / 2.0), off.max(-b.height() / 2.0))
            })
            .collect();
        let p = c.packed();
        placed += p.placed.len();
        left += p.did_not_fit.len();
        let at = c.places(&p);
        for n in 1..at.len() {
            let gap = c.spacing + 2.0 * c.tolerance;
            let near = (at[..n].iter()).any(|o| distance(&o.1, &at[n].1) < gap + 1e-5);
            close += usize::from(near);
        }
    }
    // The check means something: many are placed, and many touch.
    assert!(
        placed > 1000 && left > 100 && close > 300,
        "{placed} {left} {close}"
    );
}

/// Packed by their simple outlines, the real ones keep the distance.
#[test]
fn simple_outlines_keep_the_real_lines_apart() {
    let mut fewer = 0;
    for seed in 0..60 {
        let r = &mut Rng(7000 + seed);
        let pieces: Vec<Outline> = (0..2 + r.below(8))
            .map(|_| {
                // A shape with many points, and things in and around it.
                let k = r.range(8.0, 20.0);
                let c = (k + 1.0, k + 1.0);
                let mut o = moved(&regular(300 + r.below(500), k), c);
                for _ in 0..r.below(12) {
                    let at = (r.range(0.0, 2.0 * k), r.range(0.0, 2.0 * k));
                    o = both(o, moved(&random_shape(r), (at.0 - 100.0, at.1 - 100.0)));
                }
                o
            })
            .collect();
        let simple: Vec<(Outline, f64)> = pieces.iter().map(|p| p.clone().simple()).collect();
        let points = |o: &Outline| o.loops.iter().map(|l| l.0.len()).sum::<usize>();
        for (real, (few, _)) in pieces.iter().zip(&simple) {
            fewer += usize::from(2 * points(few) < points(real));
        }
        let mut c = Case::new(
            simple.iter().map(|s| s.0.clone()).collect(),
            150.0,
            400.0,
            1.0,
        );
        c.boxes = pieces.iter().map(|p| p.bounds().unwrap()).collect();
        c.tolerance = simple.iter().map(|s| s.1).fold(0.0, f64::max);
        let p = c.packed();
        c.pieces = pieces;
        let at = c.places(&p);
        for (n, (a, own)) in at.iter().enumerate() {
            for (b, other) in &at[..n] {
                let d = distance(own, other);
                assert!(d >= 1.0 - EXACT, "{seed}: {a} is {d} from {b}");
                assert!(
                    !in_a_hole(own, other) && !in_a_hole(other, own),
                    "{seed}: {a} {b}"
                );
            }
        }
    }
    assert!(fewer > 100, "{fewer}");
}

/// Thousands of points inside of a piece cost about as much as none.
#[test]
fn what_lies_inside_costs_nothing() {
    let plain = star(12, 30.0);
    let mut full = plain.clone();
    for n in 0..100 {
        let a = f64::from(n) * 2.4;
        let r = f64::from(n).sqrt();
        let at = (r * a.cos(), r * a.sin());
        full = both(full, moved(&regular(30, 0.2), at));
    }
    let work = |o: &Outline| {
        let c = Case::new(vec![o.clone(); 4], 200.0, 400.0, 2.0);
        c.packed().work_done.0
    };
    let simple = work(&full.clone().simple().0);
    let (alone, all) = (work(&plain), work(&full));
    assert!(simple <= alone + alone / 20, "{simple} {alone}");
    assert!(all > 2 * alone, "{all} {alone}");
}
