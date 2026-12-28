//! Joins the lines of a drawing that meet at their ends. A DXF often has an
//! outline as single lines and arcs. A job joins ends only within one path,
//! so the parts of an outline have to be one.
//!
//! What is joined depends on where the lines are, never on their order or
//! direction in the file:
//!
//! 1. Lines that are drawn twice are looked at one copy at a time, so a
//!    second copy only joins other second copies.
//! 2. A line that no way leads back from to its start (a tail, a line
//!    between two outlines) does not count for the outlines it touches.
//! 3. Two lines are joined where just the two of them meet. Where more meet
//!    the joining stops, so an outline that starts and ends there is closed.

use std::collections::HashMap;

use kurbo::{BezPath, PathEl, Point, Rect};

use crate::svg::{FileDash, SvgImport};
use flatcraft_core::geometry::CutPath;

/// Ends this close meet, in mm. It is the join tolerance of a job.
const MEET_MM: f64 = 0.01;

/// Ends in the same or neighbouring squares of this size are one point, in
/// mm. It only has to be larger than rounding makes it.
const SAME_MM: f64 = 0.0005;

/// The most different lines between the same two points that are compared
/// to find copies. Any more count as different.
const COMPARED: usize = 16;

/// Makes one path of open paths that look the same and meet at their ends.
/// A joined path takes the place and the direction of its first part. No
/// line is left out.
pub fn join_ends(mut import: SvgImport) -> SvgImport {
    let lines = lines(&import);
    let next = Net::new(&lines).next();
    let mut free = vec![true; lines.len()];
    let mut gone = vec![false; import.paths.len()];
    for (first, line) in lines.iter().enumerate() {
        if !std::mem::take(&mut free[first]) {
            continue;
        }
        let mut path = std::mem::take(&mut import.paths[line.path].path);
        // On from its end, then the same from its start.
        for side in [1, 0] {
            let mut at = (first, side);
            while let Some((line, entered)) = next[at.0][at.1]
                && std::mem::take(&mut free[line])
            {
                let more = lines[line].path;
                gone[more] = true;
                let more = std::mem::take(&mut import.paths[more].path);
                let more = if entered == 1 {
                    more.reverse_subpaths()
                } else {
                    more
                };
                append(&mut path, &more);
                at = (line, 1 - entered);
            }
            path = path.reverse_subpaths();
        }
        import.paths[line.path].path = path;
    }
    let mut keep = gone.iter().map(|gone| !gone);
    import.paths.retain(|_| keep.next().unwrap_or(true));
    let mut keep = gone.iter().map(|gone| !gone);
    import.dashes.retain(|_| keep.next().unwrap_or(true));
    import
}

/// Goes on with `more`. The point they share is kept once, from `path`. Of
/// several ends in one place two can be a little farther apart than a job
/// joins; then a line goes over.
fn append(path: &mut BezPath, more: &BezPath) {
    let end = path.elements().last().and_then(PathEl::end_point);
    let mut more = more.elements().iter().copied();
    if let (Some(end), Some(PathEl::MoveTo(start))) = (end, more.next())
        && end.distance(start) > MEET_MM
    {
        path.line_to(start);
    }
    path.extend(more);
}

/// An open path that can be joined.
struct Line {
    /// Its number in the import.
    path: usize,
    ends: [Point; 2],
    /// Lines with the same number can be joined: they look the same and
    /// are the same copy.
    kind: usize,
    /// Not much longer than the tolerance: that its ends are close does not
    /// mean that they meet.
    short: bool,
}

/// All open paths of `import`.
fn lines(import: &SvgImport) -> Vec<Line> {
    let mut looks = HashMap::new();
    let mut lines = Vec::new();
    for (path, (cut, dash)) in import.paths.iter().zip(&import.dashes).enumerate() {
        if let Some(ends) = open_ends(&cut.path) {
            let new = looks.len();
            lines.push(Line {
                path,
                ends,
                kind: *looks.entry(look(cut, dash)).or_insert(new),
                short: is_short(cut.path.control_box()),
            });
        }
    }
    // Then by copy, among lines between the same two points.
    let places = Places::new(&lines);
    let mut between: HashMap<[usize; 2], Vec<(usize, usize)>> = HashMap::new();
    let mut kinds = HashMap::new();
    for i in 0..lines.len() {
        let mut ends = places.of[i];
        ends.sort_unstable();
        let shape = |i: usize| &import.paths[lines[i].path].path;
        let others = between.entry(ends).or_default();
        let known = others.iter_mut().take(COMPARED);
        let copy = match known
            .into_iter()
            .find(|(other, _)| same_line(shape(*other), shape(i)))
        {
            Some((_, copies)) => {
                *copies += 1;
                *copies
            }
            None => {
                others.push((i, 0));
                0
            }
        };
        let new = kinds.len();
        lines[i].kind = *kinds.entry((lines[i].kind, copy)).or_insert(new);
    }
    lines
}

/// What has to be the same for two paths to become one.
fn look<'a>(path: &'a CutPath, dash: &Option<FileDash>) -> impl Eq + std::hash::Hash + use<'a> {
    let paint = path.paint;
    let stroke = paint.stroke;
    let bits = |v: &f64| v.to_bits();
    (
        path.color,
        path.label.as_deref(),
        format!("{:?}", (paint.fill, stroke.map(|s| (s.join, s.cap)))),
        stroke.map(|s| s.width_mm.to_bits()),
        dash.as_ref().map(|d| {
            let pattern: Vec<u64> = d.pattern_mm.iter().map(bits).collect();
            (pattern, d.offset_mm.to_bits())
        }),
    )
}

/// Whether two lines lie exactly on each other, in either direction.
fn same_line(a: &BezPath, b: &BezPath) -> bool {
    let near = |a: Point, b: Point| a.distance(b) <= 2.0 * SAME_MM;
    let same = |b: &BezPath| {
        let pairs = a.elements().iter().zip(b.elements());
        a.elements().len() == b.elements().len()
            && pairs.into_iter().all(|(a, b)| match (*a, *b) {
                (PathEl::MoveTo(a), PathEl::MoveTo(b)) | (PathEl::LineTo(a), PathEl::LineTo(b)) => {
                    near(a, b)
                }
                (PathEl::QuadTo(a, c), PathEl::QuadTo(b, d)) => near(a, b) && near(c, d),
                (PathEl::CurveTo(a, c, e), PathEl::CurveTo(b, d, f)) => {
                    near(a, b) && near(c, d) && near(e, f)
                }
                _ => false,
            })
    };
    same(b) || same(&b.reverse_subpaths())
}

/// Sets of numbers that are put together.
struct Sets(Vec<usize>);

impl Sets {
    fn of(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }

    fn unite(&mut self, a: usize, b: usize) {
        let (a, b) = (self.of(a), self.of(b));
        self.0[a.max(b)] = a.min(b);
    }
}

type Square = [i64; 2];

/// The square `p` is in, of a grid with squares of `size`.
fn square(p: Point, size: f64) -> Square {
    [p.x, p.y].map(|v| (v / size).floor() as i64)
}

/// A square and those around it, up to `far` squares away.
fn around([x, y]: Square, far: i64) -> impl Iterator<Item = Square> {
    (-far..=far).flat_map(move |dx| (-far..=far).map(move |dy| [x + dx, y + dy]))
}

/// The points at which lines end.
struct Places {
    /// The numbers of the points of both ends of every line. Lines of
    /// another kind have other points.
    of: Vec<[usize; 2]>,
    count: usize,
}

impl Places {
    /// Ends that differ only by rounding are one point.
    fn new(lines: &[Line]) -> Self {
        let mut squares = HashMap::new();
        let mut of = Vec::with_capacity(lines.len());
        for line in lines {
            of.push(line.ends.map(|p| {
                let new = squares.len();
                let key = (line.kind, square(p, SAME_MM));
                *squares.entry(key).or_insert(new)
            }));
        }
        let mut sets = Sets((0..squares.len()).collect());
        for (&(kind, here), &i) in &squares {
            for other in around(here, 1) {
                if let Some(&j) = squares.get(&(kind, other)) {
                    sets.unite(i, j);
                }
            }
        }
        Places {
            count: squares.len(),
            of: of.iter().map(|ends| ends.map(|i| sets.of(i))).collect(),
        }
    }

    /// Puts points together that are a gap of up to [`MEET_MM`] apart. The
    /// points along a curve of very short lines are as close and stay
    /// apart, only where such a curve ends it can meet the end of another.
    fn over_gaps(mut self, lines: &[Line]) -> Self {
        let mut seen: HashMap<usize, Seen> = HashMap::new();
        for (line, places) in lines.iter().zip(&self.of) {
            for side in [0, 1] {
                let here = seen.entry(places[side]).or_insert(Seen {
                    at: line.ends[side],
                    kind: line.kind,
                    place: places[side],
                    other: places[1 - side],
                    ends: 0,
                    short: false,
                });
                here.ends += 1;
                here.short |= line.short;
            }
        }
        let mut sets = Sets((0..self.count).collect());
        unite_near(seen.values().filter(|p| !p.short), &mut sets);
        unite_near(seen.values().filter(|p| p.ends == 1), &mut sets);
        for place in self.of.iter_mut().flatten() {
            *place = sets.of(*place);
        }
        self
    }
}

/// A point at which lines end, seen from the first end there.
struct Seen {
    at: Point,
    kind: usize,
    place: usize,
    /// The place of the other end of that line.
    other: usize,
    ends: usize,
    /// One of the lines is short.
    short: bool,
}

/// Puts `points` together that are up to [`MEET_MM`] apart, but not just the
/// two ends of one line. All in a square of half that size are, so many
/// points in one spot are not compared one by one.
fn unite_near<'a>(points: impl Iterator<Item = &'a Seen>, sets: &mut Sets) {
    let size = MEET_MM / 2.0;
    let mut squares: HashMap<(usize, Square), Vec<&Seen>> = HashMap::new();
    for p in points {
        let key = (p.kind, square(p.at, size));
        squares.entry(key).or_default().push(p);
    }
    let may = |a: &Seen, b: &Seen| a.other != b.place;
    for here in squares.values() {
        for (i, a) in here.iter().enumerate() {
            if let Some(b) = here[..i].iter().find(|b| may(a, b)) {
                sets.unite(a.place, b.place);
            }
        }
    }
    // Only two points can still be apart in their square.
    let whole = |points: &[&Seen]| points.len() != 2;
    for (&(kind, at), here) in &squares {
        for other in around(at, 2).filter(|other| *other != at) {
            let Some(there) = squares.get(&(kind, other)) else {
                continue;
            };
            let one = whole(here) && whole(there);
            if one && sets.of(here[0].place) == sets.of(there[0].place) {
                continue;
            }
            let pairs = here.iter().flat_map(|a| there.iter().map(move |b| (a, b)));
            for (a, b) in pairs {
                if may(a, b) && a.at.distance(b.at) <= MEET_MM {
                    sets.unite(a.place, b.place);
                    if one {
                        break;
                    }
                }
            }
        }
    }
}

/// An end of a line: its number and 0 for its start, 1 for its end.
type End = (usize, usize);

/// The lines and the points they meet at.
struct Net {
    /// Both points of every line.
    places: Vec<[usize; 2]>,
    /// The ends at every point. A line with both ends at one is not in it.
    at: Vec<Vec<End>>,
}

impl Net {
    fn new(lines: &[Line]) -> Self {
        let places = Places::new(lines).over_gaps(lines);
        let mut at = vec![Vec::new(); places.count];
        for (i, [a, b]) in places.of.iter().enumerate() {
            if a != b {
                at[*a].push((i, 0));
                at[*b].push((i, 1));
            }
        }
        Net {
            places: places.of,
            at,
        }
    }

    /// For both ends of every line, the end of the line it goes on with.
    fn next(&self) -> Vec<[Option<End>; 2]> {
        let around = self.on_a_way_round();
        let mut next = vec![[None; 2]; self.places.len()];
        for ends in &self.at {
            let mut round = ends.iter().filter(|(line, _)| around[*line]);
            let pair = match (round.next(), round.next(), round.next()) {
                (Some(a), Some(b), None) => Some((*a, *b)),
                (None, ..) if ends.len() == 2 => Some((ends[0], ends[1])),
                _ => None,
            };
            if let Some((a, b)) = pair {
                next[a.0][a.1] = Some(b);
                next[b.0][b.1] = Some(a);
            }
        }
        next
    }

    /// For every line, whether another way leads from its end back to its
    /// start: the lines that are no bridge of the net (Tarjan).
    fn on_a_way_round(&self) -> Vec<bool> {
        /// A point on the way, with the line that led to it.
        struct Step {
            place: usize,
            by: Option<usize>,
            looked_at: usize,
        }
        let mut round = vec![true; self.places.len()];
        // When a point was reached (0: not yet), and the first point that
        // can be reached from it without going back.
        let mut reached = vec![0usize; self.at.len()];
        let mut lowest = vec![0usize; self.at.len()];
        let mut time = 0;
        for start in 0..self.at.len() {
            if reached[start] != 0 {
                continue;
            }
            time += 1;
            (reached[start], lowest[start]) = (time, time);
            let mut way = vec![Step {
                place: start,
                by: None,
                looked_at: 0,
            }];
            while let Some(step) = way.last_mut() {
                let here = step.place;
                if let Some(&(line, side)) = self.at[here].get(step.looked_at) {
                    step.looked_at += 1;
                    if step.by == Some(line) {
                        continue;
                    }
                    let there = self.places[line][1 - side];
                    if reached[there] != 0 {
                        lowest[here] = lowest[here].min(reached[there]);
                        continue;
                    }
                    time += 1;
                    (reached[there], lowest[there]) = (time, time);
                    way.push(Step {
                        place: there,
                        by: Some(line),
                        looked_at: 0,
                    });
                } else {
                    let by = step.by;
                    way.pop();
                    if let (Some(line), Some(before)) = (by, way.last()) {
                        let before = before.place;
                        lowest[before] = lowest[before].min(lowest[here]);
                        round[line] = lowest[here] <= reached[before];
                    }
                }
            }
        }
        round
    }
}

/// The start and the end of a path that is one open line. `None` for one
/// that is closed, also when only its ends meet.
fn open_ends(path: &BezPath) -> Option<[Point; 2]> {
    let elements = path.elements();
    let (Some(PathEl::MoveTo(start)), Some(end)) = (
        elements.first(),
        elements.last().and_then(PathEl::end_point),
    ) else {
        return None;
    };
    // All other parts of a drawing are one line each.
    let one = |el: &PathEl| !matches!(el, PathEl::MoveTo(_) | PathEl::ClosePath);
    if !elements[1..].iter().all(one) {
        return None;
    }
    let ring = start.distance(end) <= MEET_MM && !is_short(path.control_box());
    (!ring).then_some([*start, end])
}

/// Whether a line that reaches over `all` is so short that its ends are
/// close without meeting.
fn is_short(all: Rect) -> bool {
    all.width().max(all.height()) <= 2.0 * MEET_MM
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The paths after joining, each as its points, for lines given as
    /// their points and a colour.
    fn joined(lines: &[(&[(f64, f64)], u8)]) -> Vec<Vec<(f64, f64)>> {
        let paths = lines.iter().map(|(points, red)| CutPath {
            path: points
                .iter()
                .enumerate()
                .map(|(i, p)| match i {
                    0 => PathEl::MoveTo((*p).into()),
                    _ => PathEl::LineTo((*p).into()),
                })
                .collect(),
            color: Some([*red, 0, 0]),
            label: None,
            paint: Default::default(),
        });
        let import = join_ends(SvgImport {
            paths: paths.collect(),
            dashes: vec![None; lines.len()],
            warnings: Vec::new(),
            page_frame_mm: Rect::ZERO,
        });
        assert_eq!(import.paths.len(), import.dashes.len());
        let points = |p: &CutPath| {
            let ends = p.path.elements().iter().filter_map(PathEl::end_point);
            ends.map(|p| (p.x, p.y)).collect()
        };
        import.paths.iter().map(points).collect()
    }

    #[test]
    fn parts_in_any_order_and_direction_become_one() {
        let (a, b, c, d) = ((0.0, 0.0), (9.0, 0.0), (9.0, 9.0), (0.0, 9.0));
        // A ring, and a line that goes on at both ends of the first part.
        let ring = joined(&[(&[a, b], 0), (&[d, c], 0), (&[a, d], 0), (&[c, b], 0)]);
        assert_eq!(ring, [[a, b, c, d, a]]);
        let line = joined(&[(&[b, c], 0), (&[b, a], 0), (&[d, c], 0)]);
        assert_eq!(line, [[a, b, c, d]]);
        // Up to 0.01 mm apart, also over a line of the grid.
        let near = joined(&[(&[a, b], 0), (&[(9.004, -0.004), c], 0)]);
        assert_eq!(near, [[a, b, c]]);
        let apart = joined(&[(&[a, b], 0), (&[(9.011, 0.0), c], 0)]);
        assert_eq!(apart.len(), 2);
    }

    #[test]
    fn other_colours_and_closed_lines_stay_alone() {
        let (a, b, c) = ((0.0, 0.0), (9.0, 0.0), (9.0, 9.0));
        assert_eq!(joined(&[(&[a, b], 0), (&[b, c], 1)]).len(), 2);
        let ring = [a, b, c, a];
        let lines = joined(&[(&ring, 0), (&[a, (-5.0, 0.0)], 0), (&ring, 0)]);
        assert_eq!(lines.len(), 3);
        // A finished ring takes nothing more.
        let tee = joined(&[
            (&[a, b], 0),
            (&[b, c], 0),
            (&[c, a], 0),
            (&[a, (-5.0, 0.0)], 0),
        ]);
        assert_eq!(tee, [vec![a, b, c, a], vec![a, (-5.0, 0.0)]]);
    }

    /// Lines shorter than the tolerance are not taken for rings.
    #[test]
    fn a_curve_of_very_short_lines_becomes_one() {
        let at = |i: i32| (f64::from(i) * 0.004, 0.0);
        let lines: Vec<[(f64, f64); 2]> = (0..100).map(|i| [at(i), at(i + 1)]).collect();
        let lines: Vec<(&[(f64, f64)], u8)> = lines.iter().map(|l| (&l[..], 0)).collect();
        assert_eq!(joined(&lines).len(), 1);
        // Also when the file has them in another order.
        let mixed: Vec<_> = (0..100).map(|i| lines[i * 37 % 100]).collect();
        assert_eq!(joined(&mixed).len(), 1);
    }

    type At = (f64, f64);

    /// What joining `lines` gives, without where a path starts and which
    /// way it goes: for each path whether it is closed, and its sides. The
    /// same for many orders and directions of the lines, and every line is
    /// still there.
    #[track_caller]
    fn always(lines: &[[At; 2]]) -> Vec<(bool, usize)> {
        type Shape = (bool, Vec<[[i64; 2]; 2]>);
        let side = |a: At, b: At| {
            let mut side = [a, b].map(|p| [p.0, p.1].map(|v| v.round() as i64));
            side.sort_unstable();
            side
        };
        let mut lines = lines.to_vec();
        let mut all: Vec<_> = lines.iter().map(|[a, b]| side(*a, *b)).collect();
        all.sort_unstable();
        let mut random = 1u64;
        let mut first: Option<Vec<Shape>> = None;
        for _ in 0..400 {
            let given: Vec<(&[At], u8)> = lines.iter().map(|l| (&l[..], 0)).collect();
            let mut shapes: Vec<Shape> = joined(&given)
                .iter()
                .map(|path| {
                    let mut sides: Vec<_> = path.windows(2).map(|w| side(w[0], w[1])).collect();
                    sides.sort_unstable();
                    (path[0] == path[path.len() - 1], sides)
                })
                .collect();
            shapes.sort();
            let mut left: Vec<_> = shapes.iter().flat_map(|s| s.1.clone()).collect();
            left.sort_unstable();
            assert_eq!(left, all, "a line is lost: {lines:?}");
            assert_eq!(
                first.get_or_insert_with(|| shapes.clone()),
                &shapes,
                "{lines:?}"
            );
            for i in (0..lines.len()).rev() {
                random = random
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1);
                lines.swap(i, (random >> 33) as usize % (i + 1));
                if random >> 63 == 1 {
                    lines[i].reverse();
                }
            }
        }
        let shapes = first.unwrap_or_default();
        let mut counts: Vec<_> = shapes.iter().map(|(c, s)| (*c, s.len())).collect();
        counts.sort_unstable();
        counts
    }

    /// The sides of a square with its first corner at `x`, `y`.
    fn square_at(x: f64, y: f64) -> Vec<[At; 2]> {
        let corners = [(x, y), (x + 40.0, y), (x + 40.0, y + 40.0), (x, y + 40.0)];
        (0..4).map(|i| [corners[i], corners[(i + 1) % 4]]).collect()
    }

    fn with(mut lines: Vec<[At; 2]>, more: &[[At; 2]]) -> Vec<[At; 2]> {
        lines.extend(more);
        lines
    }

    #[test]
    fn an_outline_closes_whatever_touches_its_corners() {
        let square = || square_at(0.0, 0.0);
        let (out, inside) = ([(0.0, 0.0), (-9.0, -9.0)], [(0.0, 0.0), (9.0, 9.0)]);
        let other = [(40.0, 40.0), (60.0, 60.0)];
        assert_eq!(always(&square()), [(true, 4)]);
        for (tails, open) in [
            (vec![out], vec![1]),
            (vec![inside], vec![1]),
            (vec![out, other], vec![1, 1]),
            (vec![inside, other], vec![1, 1]),
            (vec![out, inside], vec![1, 1]),
            // A tail of two lines is one.
            (vec![other, [(60.0, 60.0), (90.0, 60.0)]], vec![2]),
        ] {
            let mut want: Vec<_> = open.into_iter().map(|n| (false, n)).collect();
            want.push((true, 4));
            assert_eq!(always(&with(square(), &tails)), want, "{tails:?}");
        }
        // Two outlines that touch, and three in a row with lines between.
        let two = with(square(), &square_at(40.0, 40.0));
        assert_eq!(always(&two), [(true, 4), (true, 4)]);
        let row = with(square(), &square_at(100.0, 0.0));
        let row = with(row, &square_at(200.0, 0.0));
        let row = with(
            row,
            &[[(40.0, 0.0), (100.0, 0.0)], [(140.0, 0.0), (200.0, 0.0)]],
        );
        let want = [(false, 1), (false, 1), (true, 4), (true, 4), (true, 4)];
        assert_eq!(always(&row), want);
    }

    #[test]
    fn joining_stops_where_an_open_line_branches() {
        let at = |x: f64| (x, 0.0);
        let chain = (0..4).map(|i| [at(f64::from(i) * 9.0), at(f64::from(i + 1) * 9.0)]);
        let lines = with(chain.collect(), &[[at(18.0), (18.0, 9.0)]]);
        assert_eq!(always(&lines), [(false, 1), (false, 2), (false, 2)]);
        // The two corners of a diagonal are such places too.
        let lines = with(square_at(0.0, 0.0), &[[at(0.0), (40.0, 40.0)]]);
        assert_eq!(always(&lines), [(false, 1), (false, 2), (false, 2)]);
    }

    /// Copies of a line are joined among themselves.
    #[test]
    fn lines_drawn_twice_do_not_keep_an_outline_open() {
        let square = square_at(0.0, 0.0);
        let twice = with(square.clone(), &square);
        assert_eq!(always(&twice), [(true, 4), (true, 4)]);
        let side = with(square.clone(), &square[..1]);
        assert_eq!(always(&side), [(false, 1), (true, 4)]);
        let sides = with(square.clone(), &square[1..3]);
        assert_eq!(always(&sides), [(false, 2), (true, 4)]);
    }

    /// Many ends of another look in the same place hide nothing.
    #[test]
    fn other_looks_do_not_hide_the_next_line() {
        let square = square_at(0.0, 0.0);
        let rays: Vec<[At; 2]> = (0..40)
            .map(|i| [(0.0, 0.0), (-9.0, f64::from(i))])
            .collect();
        let mut lines: Vec<(&[At], u8)> = rays.iter().map(|l| (&l[..], 1)).collect();
        lines.extend(square.iter().map(|l| (&l[..], 0)));
        let paths = joined(&lines);
        assert_eq!(paths.len(), 41);
        assert_eq!(paths[40].len(), 5);
    }

    #[test]
    fn every_path_keeps_its_dashes() {
        let line = |a: At, b: At| CutPath {
            path: BezPath::from_vec(vec![PathEl::MoveTo(a.into()), PathEl::LineTo(b.into())]),
            color: None,
            label: None,
            paint: Default::default(),
        };
        let dash = |mm: f64| {
            Some(FileDash {
                pattern_mm: vec![mm, 1.0],
                offset_mm: 0.0,
            })
        };
        let at = |x: f64| (x, 0.0);
        let import = join_ends(SvgImport {
            paths: vec![
                line(at(0.0), at(9.0)),
                line(at(9.0), at(18.0)),
                line(at(18.0), at(27.0)),
                line(at(27.0), at(36.0)),
                line(at(36.0), at(45.0)),
            ],
            dashes: vec![dash(2.0), dash(2.0), dash(3.0), None, None],
            warnings: Vec::new(),
            page_frame_mm: Rect::ZERO,
        });
        assert_eq!(import.dashes, [dash(2.0), dash(3.0), None]);
        let ends: Vec<_> = import
            .paths
            .iter()
            .map(|p| p.path.elements().last().and_then(PathEl::end_point))
            .map(|p| p.map(|p| p.x))
            .collect();
        assert_eq!(ends, [Some(18.0), Some(27.0), Some(45.0)]);
    }
}
