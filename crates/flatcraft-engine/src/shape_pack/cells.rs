//! The fast side of the packer: what is taken, on a grid of cells, and the
//! search for the first free place on it. A place that is free here keeps
//! its distance, up to float noise. The other way round a little room is
//! lost to the cells, and the packer gets it back by sliding.

use kurbo::{Point, Vec2};

use super::near::{Seg, Shape};
use crate::placement::snapped;

/// A run of cells in one row, `from` up to but without `to`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Span {
    pub row: i32,
    pub from: i32,
    pub to: i32,
}

impl Span {
    fn len(self) -> i32 {
        self.to - self.from
    }
}

/// The cells that matter: columns and rows, the first and the one after
/// the last.
#[derive(Debug, Clone, Copy)]
pub(super) struct Clip {
    pub columns: (i32, i32),
    pub rows: (i32, i32),
}

/// Far more cells than any mat has, far fewer than an `i32` holds.
pub(super) const MOST_CELLS: i32 = 1 << 28;

impl Clip {
    pub const NONE: Clip = Clip {
        columns: (-MOST_CELLS, MOST_CELLS),
        rows: (-MOST_CELLS, MOST_CELLS),
    };
}

/// Float noise in a number of cells: what reaches less into a cell does not
/// touch it.
const HAIR: f64 = 1e-9;

/// The cells from `lo` to `hi` (in cells), at least one, inside `clip`.
fn touched(lo: f64, hi: f64, clip: (i32, i32)) -> (i32, i32) {
    let from = (lo + HAIR).floor();
    let to = (hi - HAIR).ceil().max(from + 1.0);
    ((from as i32).max(clip.0), (to as i32).min(clip.1))
}

/// How far right the points within `reach` of `s` go between the heights
/// `top` and `bottom`, which they must reach into.
fn right_end(s: Seg, reach: f64, (top, bottom): (f64, f64)) -> f64 {
    let far = if s.a.x > s.b.x { s.a } else { s.b };
    // The right edge of a capsule bulges most at the height of its right
    // end, so it is the farthest at the height nearest to that.
    let y = far.y.max(top).min(bottom);
    let mut x = f64::NEG_INFINITY;
    for end in [s.a, s.b] {
        let rest = reach * reach - (y - end.y) * (y - end.y);
        if rest >= 0.0 {
            x = x.max(end.x + rest.sqrt());
        }
    }
    let along = s.b - s.a;
    let len = along.hypot();
    if along.y != 0.0 {
        let down = if along.y > 0.0 { along } else { -along };
        let start = if along.y > 0.0 { s.a } else { s.b };
        // The side that lies to the right.
        let start = start + Vec2::new(down.y, -down.x) * (reach / len);
        let share = (y - start.y) / down.y;
        if (0.0..=1.0).contains(&share) {
            x = x.max(start.x + down.x * share);
        }
    }
    // Only by float noise is no part of it at this height.
    if x.is_finite() { x } else { far.x }
}

/// The cells of some rows while they are collected.
struct Rows {
    first: i32,
    rows: Vec<Vec<(i32, i32)>>,
    /// What was looked at, see [`super::Work`].
    looks: u64,
}

impl Rows {
    /// Whether the cells from `from` to `to` are there already.
    fn has(&mut self, row: i32, from: i32, to: i32) -> bool {
        self.looks += 1;
        let last = self.rows[(row - self.first) as usize].last();
        last.is_some_and(|l| l.0 <= from && to <= l.1)
    }

    fn add(&mut self, row: i32, from: i32, to: i32) {
        self.looks += LINE_LOOKS;
        if from >= to {
            return;
        }
        let of_row = &mut self.rows[(row - self.first) as usize];
        // The next segment of an outline mostly touches the same cells.
        match of_row.last_mut() {
            Some(l) if from <= l.1 && l.0 <= to => *l = (l.0.min(from), l.1.max(to)),
            _ => of_row.push((from, to)),
        }
    }

    /// Sorted, and joined where they meet.
    fn spans(self) -> Vec<Span> {
        let mut out: Vec<Span> = Vec::new();
        for (row, mut of_row) in (self.first..).zip(self.rows) {
            of_row.sort_unstable();
            for (from, to) in of_row {
                match out.last_mut() {
                    Some(l) if l.row == row && from <= l.to => l.to = l.to.max(to),
                    _ => out.push(Span { row, from, to }),
                }
            }
        }
        out
    }
}

/// Adds the cells that the points within `reach` of `s` touch.
fn add_line(s: Seg, reach: f64, cell: f64, clip: Clip, out: &mut Rows) {
    let (top, bottom) = (s.a.y.min(s.b.y) - reach, s.a.y.max(s.b.y) + reach);
    let (first, end) = touched(top / cell, bottom / cell, clip.rows);
    let mirror = |p: Point| Point::new(-p.x, p.y);
    let mirrored = Seg {
        a: mirror(s.a),
        b: mirror(s.b),
    };
    // At most, whatever the row.
    let most = touched(
        (s.a.x.min(s.b.x) - reach) / cell,
        (s.a.x.max(s.b.x) + reach) / cell,
        clip.columns,
    );
    for row in first..end {
        if out.has(row, most.0, most.1) {
            continue;
        }
        let y = f64::from(row) * cell;
        let strip = (y.max(top), (y + cell).min(bottom));
        let (from, to) = touched(
            -right_end(mirrored, reach, strip) / cell,
            right_end(s, reach, strip) / cell,
            clip.columns,
        );
        out.add(row, from, to);
    }
}

/// Adds the cells whose middle lies in the closed loop `segs`.
fn add_inside(segs: &[Seg], cell: f64, clip: Clip, out: &mut Rows) {
    // Where the loop crosses the middle of a row, in cells, and which way.
    let mut crossings: Vec<(i32, i64, f64, i32)> = Vec::new();
    for s in segs {
        let (a, b, way) = if s.a.y <= s.b.y {
            (s.a, s.b, 1)
        } else {
            (s.b, s.a, -1)
        };
        let first = (a.y / cell - 0.5).ceil() as i32;
        let end = (b.y / cell - 0.5).ceil() as i32;
        for row in first.max(clip.rows.0)..end.min(clip.rows.1) {
            let y = (f64::from(row) + 0.5) * cell;
            let share = ((y - a.y) / (b.y - a.y)).clamp(0.0, 1.0);
            let x = a.x + (b.x - a.x) * share;
            crossings.push((row, snapped(x), x / cell, way));
        }
    }
    crossings.sort_by_key(|c| (c.0, c.1, c.3));
    let mut wound = 0;
    for w in crossings.windows(2) {
        let (row, _, x, way) = w[0];
        wound += way;
        if w[1].0 != row {
            wound = 0;
        } else if wound != 0 {
            let from = ((x - 0.5).ceil() as i32).max(clip.columns.0);
            let to = ((w[1].2 - 0.5).floor() as i32)
                .saturating_add(1)
                .min(clip.columns.1);
            out.add(row, from, to);
        }
    }
}

/// The cells that the points within `reach` of the filled `shape`, moved by
/// `at`, touch: sorted, and joined where they meet. `looks` grows by the
/// rows that the segments were put on.
pub(super) fn spans(
    shape: &Shape,
    at: Vec2,
    reach: f64,
    cell: f64,
    mut clip: Clip,
    looks: &mut u64,
) -> Vec<Span> {
    let b = shape.bounds + at;
    clip.rows = touched((b.y0 - reach) / cell, (b.y1 + reach) / cell, clip.rows);
    let mut rows = Rows {
        first: clip.rows.0,
        rows: vec![Vec::new(); (clip.rows.1 - clip.rows.0).max(0) as usize],
        looks: LINE_LOOKS * shape.segs.len() as u64,
    };
    let mut segs = Vec::new();
    for l in &shape.loops {
        segs.clear();
        segs.extend(shape.segs[l.start..l.end].iter().map(|s| Seg {
            a: s.a + at,
            b: s.b + at,
        }));
        if l.closed {
            add_inside(&segs, cell, clip, &mut rows);
        }
        // Some that are far apart first: they cover most of what the ones
        // between them would add.
        for first in 0..STRIDE {
            for s in segs.iter().skip(first).step_by(STRIDE) {
                add_line(*s, reach, cell, clip, &mut rows);
            }
        }
    }
    *looks += rows.looks;
    rows.spans()
}

/// What it costs to put a segment on one row of cells, in looks at a word.
const LINE_LOOKS: u64 = 8;

/// See [`spans`].
const STRIDE: usize = 16;

const BITS: usize = 64;

/// Word `w` of `bits` moved down by `by` bits.
#[inline]
fn shifted(bits: &[u64], by: usize, w: usize) -> u64 {
    let (words, rest) = (by / BITS, by % BITS);
    let at = |i: usize| bits.get(i).copied().unwrap_or(0);
    let low = at(w + words) >> rest;
    if rest == 0 {
        low
    } else {
        low | at(w + words + 1) << (BITS - rest)
    }
}

/// The longest run of zeros in `bits`.
fn widest(bits: &[u64]) -> i32 {
    let (mut best, mut run) = (0, 0);
    for &word in bits {
        let (mut rest, mut left) = (word, BITS as u32);
        while left > 0 {
            let free = rest.trailing_zeros().min(left);
            run += free;
            best = best.max(run);
            left -= free;
            if left > 0 {
                let taken = (rest >> free).trailing_ones();
                run = 0;
                left -= taken;
                rest = rest.checked_shr(free + taken).unwrap_or(0);
            }
        }
    }
    best as i32
}

/// How many of the first spans of a mask are compared with the
/// widest free place of their rows.
const FIRST_SPANS: usize = 16;

/// The taken cells. Each row that has any keeps its bits several times: as
/// they are, and with bit `i` telling of the 2, 4, 8, ... cells from `i`
/// on. So a span of any length is asked about with two looks.
#[derive(Debug, Clone)]
pub(super) struct Taken {
    /// Cells kept left of and above cell 0,0.
    pad: i32,
    words: usize,
    levels: usize,
    /// Where the bits of a row start, counted in rows; the free rows have
    /// none.
    slots: Vec<Option<u32>>,
    bits: Vec<u64>,
    /// The longest run of free cells in each row that has bits.
    widest: Vec<i32>,
}

impl Taken {
    /// `longest` is the longest span that will be asked about.
    pub fn new(columns: i32, pad: i32, longest: i32) -> Self {
        Taken {
            pad,
            words: (columns + 2 * pad) as usize / BITS + 1,
            levels: longest.max(1).ilog2() as usize + 1,
            slots: Vec::new(),
            bits: Vec::new(),
            widest: Vec::new(),
        }
    }

    /// The cells that can be asked about in an area of so many rows.
    pub fn clip(&self, columns: i32, rows: i32) -> Clip {
        Clip {
            columns: (-self.pad, columns + self.pad),
            rows: (-self.pad, rows.saturating_add(self.pad)),
        }
    }

    /// What it costs to add `spans`, in words.
    pub fn cost(&self, spans: &[Span]) -> u64 {
        let rows = spans.chunk_by(|a, b| a.row == b.row).count();
        (rows * self.words * self.levels) as u64
    }

    /// Takes the cells of `spans`, which are sorted and inside
    /// [`Taken::clip`].
    pub fn add(&mut self, spans: &[Span]) {
        let size = self.words * self.levels;
        for of_row in spans.chunk_by(|a, b| a.row == b.row) {
            let row = (of_row[0].row + self.pad) as usize;
            if row >= self.slots.len() {
                self.slots.resize(row + 1, None);
            }
            let slot = *self.slots[row].get_or_insert_with(|| {
                let slot = self.bits.len() / size;
                self.bits.resize(self.bits.len() + size, 0);
                self.widest.push(0);
                slot as u32
            });
            let bits = &mut self.bits[slot as usize * size..][..size];
            for s in of_row {
                let (from, to) = ((s.from + self.pad) as usize, (s.to + self.pad) as usize);
                for (w, word) in bits[..self.words].iter_mut().enumerate() {
                    let lo = from.clamp(w * BITS, (w + 1) * BITS) - w * BITS;
                    let hi = to.clamp(w * BITS, (w + 1) * BITS) - w * BITS;
                    if lo < hi {
                        *word |= (u64::MAX >> (BITS - (hi - lo))) << lo;
                    }
                }
            }
            self.widest[slot as usize] = widest(&bits[..self.words]);
            for level in 1..self.levels {
                let (below, this) = bits[(level - 1) * self.words..].split_at_mut(self.words);
                for (w, word) in this[..self.words].iter_mut().enumerate() {
                    *word = below[w] | shifted(below, 1 << (level - 1), w);
                }
            }
        }
    }

    /// The first column of `columns` where `mask` is free with its cell 0,0
    /// in `row`. `full` is room to work in; `looks` grows by the words
    /// looked at.
    pub fn first_free(
        &self,
        mask: &[Span],
        row: i32,
        columns: std::ops::Range<usize>,
        full: &mut Vec<u64>,
        looks: &mut u64,
    ) -> Option<usize> {
        let slot_of = |s: &Span| {
            let at = usize::try_from(row + s.row + self.pad).ok()?;
            Some(*self.slots.get(at)?.as_ref()? as usize)
        };
        let too_wide = |s: &Span| slot_of(s).is_some_and(|slot| self.widest[slot] < s.len());
        *looks += 1;
        if mask.iter().take(FIRST_SPANS).any(too_wide) {
            return None;
        }
        full.clear();
        full.resize(columns.end.div_ceil(BITS), 0);
        for i in (0..columns.start).chain(columns.end..full.len() * BITS) {
            full[i / BITS] |= 1 << (i % BITS);
        }
        let size = self.words * self.levels;
        for s in mask {
            let Some(slot) = slot_of(s) else {
                continue;
            };
            let level = (s.len().ilog2() as usize).min(self.levels - 1);
            let bits = &self.bits[slot * size + level * self.words..][..self.words];
            let from = (s.from + self.pad) as usize;
            let last = (s.to + self.pad) as usize - (1 << level);
            *looks += full.len() as u64;
            let mut all = u64::MAX;
            for (w, word) in full.iter_mut().enumerate() {
                *word |= shifted(bits, from, w) | shifted(bits, last, w);
                all &= *word;
            }
            if all == u64::MAX {
                return None;
            }
        }
        let word = full.iter().position(|w| *w != u64::MAX)?;
        Some(word * BITS + full[word].trailing_ones() as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(points: &[(f64, f64)], closed: bool) -> Shape {
        let points = points.iter().map(|p| Point::from(*p)).collect();
        Shape::new(&[(points, closed)]).expect("a shape")
    }

    fn cells(s: &Shape, reach: f64) -> Vec<(i32, i32, i32)> {
        let all = spans(s, Vec2::ZERO, reach, 1.0, Clip::NONE, &mut 0);
        all.iter().map(|s| (s.row, s.from, s.to)).collect()
    }

    #[test]
    fn a_square_takes_the_cells_it_reaches_into() {
        let s = shape(&[(1.2, 1.2), (3.9, 1.2), (3.9, 2.9), (1.2, 2.9)], true);
        assert_eq!(cells(&s, 0.0), [(1, 1, 4), (2, 1, 4)]);
        assert_eq!(cells(&s, 1.0), [(0, 0, 5), (1, 0, 5), (2, 0, 5), (3, 0, 5)]);
    }

    #[test]
    fn a_far_corner_is_left_out() {
        // Within 5 of one point: the corner cells of the 10 x 10 are not.
        let s = shape(&[(5.0, 5.0)], false);
        let c = cells(&s, 5.0);
        assert_eq!((c[0], c[4]), ((0, 2, 8), (4, 0, 10)));
        assert_eq!(cells(&s, 0.0), [(5, 5, 6)]);
    }

    /// Every cell with a point of the thick line in it is there, and no
    /// other: compared with many points of the line and around it.
    #[test]
    fn a_slope_takes_the_cells_it_touches_and_no_more() {
        for (end, reach) in [((9.3, 4.1), 1.3), ((-6.2, 11.7), 0.4), ((0.2, 12.0), 2.6)] {
            let s = Seg {
                a: Point::new(0.35, 0.8),
                b: end.into(),
            };
            let mut got = Rows {
                first: -20,
                rows: vec![Vec::new(); 40],
                looks: 0,
            };
            add_line(s, reach, 1.0, Clip::NONE, &mut got);
            let got = got.spans();
            let has =
                |x: i32, y: i32| (got.iter()).any(|s| s.row == y && (s.from..s.to).contains(&x));
            for y in -20..20 {
                for x in -20..20 {
                    // The point of the cell nearest to the line, by a fine
                    // search along the line.
                    let near = (0..=4000)
                        .map(|i| {
                            let p = s.a.lerp(s.b, f64::from(i) / 4000.0);
                            let (cx, cy) = (f64::from(x), f64::from(y));
                            let q = Point::new(p.x.clamp(cx, cx + 1.0), p.y.clamp(cy, cy + 1.0));
                            p.distance(q)
                        })
                        .fold(f64::MAX, f64::min);
                    if (near - reach).abs() > 1e-3 {
                        assert_eq!(has(x, y), near < reach, "{x} {y}: {near}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_widest_free_run_goes_over_words() {
        assert_eq!(widest(&[0, 0]), 128);
        assert_eq!(widest(&[u64::MAX, u64::MAX]), 0);
        assert_eq!(widest(&[!0 >> 4, !0 << 7, 0]), 64);
        assert_eq!(widest(&[!0 >> 40, !0 << 7, !0]), 47);
        assert_eq!(widest(&[0b1000_0001 << 20, !0]), 36);
    }

    #[test]
    fn the_first_free_place_is_found_for_any_length() {
        for len in [1, 2, 3, 63, 64, 65, 200] {
            let mut taken = Taken::new(500, 4, len);
            let clip = taken.clip(500, 20);
            assert_eq!(clip.columns, (-4, 504));
            let row = |row, from, to| Span { row, from, to };
            // Free from 50 up to 50 + len, one cell less before that.
            taken.add(&[
                row(3, -4, 10),
                row(3, 10 + len - 1, 10 + len),
                row(3, 10 + len, 250),
            ]);
            taken.add(&[row(3, 250 + len, 504)]);
            let mask = [row(1, 0, len)];
            let columns = 0..(501 - len) as usize;
            let find = |at, columns| taken.first_free(&mask, at, columns, &mut Vec::new(), &mut 0);
            assert_eq!(find(2, columns.clone()), Some(250), "{len}");
            assert_eq!(find(2, 251..columns.end), None, "{len}");
            assert_eq!(find(1, columns.clone()), Some(0));
            assert_eq!(find(0, 7..columns.end), Some(7));
        }
    }
}
