//! The fast side of the packer: what is taken, on a grid of cells, and the
//! search for the first free place on it. A place that is free here keeps
//! its distance, up to float noise. The other way round a little room is
//! lost to the cells, and the packer gets it back by sliding.

use kurbo::{Point, Rect, Vec2};

use super::near::{Seg, Shape, meet};
use super::work::{Halt, Meter};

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
    (between(from, clip), between(to, clip))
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

/// `v`, a number of cells, as a whole one between `from` and `to`.
fn between(v: f64, (from, to): (i32, i32)) -> i32 {
    // A cast stops at the ends of an `i32`.
    (v as i32).clamp(from, to)
}

/// Some rows of cells while spans are collected on them.
struct Rows {
    first: i32,
    rows: Vec<Row>,
}

#[derive(Clone, Default)]
struct Row {
    spans: Vec<(i32, i32)>,
    /// How many spans were left when they were joined the last time.
    joined: usize,
}

impl Row {
    /// Sorts the spans, and joins them where they meet.
    fn join(&mut self) {
        self.spans.sort_unstable();
        self.spans.dedup_by(|next, last| {
            let meets = next.0 <= last.1;
            if meets {
                last.1 = last.1.max(next.1);
            }
            meets
        });
        self.joined = self.spans.len();
    }
}

/// What it costs to put a segment on one row of cells, in looks at a word.
const LINE_LOOKS: u64 = 8;

/// A row with at least so many spans joins them when they have doubled, so
/// a wild drawing takes no more room than its cells.
const JOIN_FROM: usize = 64;

impl Rows {
    fn new((first, end): (i32, i32), meter: &mut Meter) -> Result<Self, Halt> {
        let count = (end - first).max(0) as usize;
        meter.spend(count as u64)?;
        Ok(Rows {
            first,
            rows: vec![Row::default(); count],
        })
    }

    fn end(&self) -> i32 {
        self.first + self.rows.len() as i32
    }

    fn row(&mut self, row: i32) -> &mut Row {
        &mut self.rows[(row - self.first) as usize]
    }

    fn add(&mut self, row: i32, from: i32, to: i32, meter: &mut Meter) -> Result<(), Halt> {
        meter.spend(LINE_LOOKS)?;
        if from >= to {
            return Ok(());
        }
        let row = self.row(row);
        // The next segment of an outline mostly touches the same cells.
        match row.spans.last_mut() {
            Some(l) if from <= l.1 && l.0 <= to => *l = (l.0.min(from), l.1.max(to)),
            _ => row.spans.push((from, to)),
        }
        if row.spans.len() >= JOIN_FROM.max(2 * row.joined) {
            meter.spend(LINE_LOOKS * row.spans.len() as u64)?;
            row.join();
        }
        Ok(())
    }

    /// Adds the cells that the points within `reach` of `s` touch. With
    /// `shut` the first and the last row stand for all beyond them.
    fn add_line(
        &mut self,
        s: Seg,
        reach: f64,
        grid: Grid,
        shut: bool,
        meter: &mut Meter,
    ) -> Result<(), Halt> {
        let cell = grid.cell;
        let (top, bottom) = (s.a.y.min(s.b.y) - reach, s.a.y.max(s.b.y) + reach);
        let ends = (self.first, self.end());
        let (first, end) = if shut {
            shut_in(top / cell, bottom / cell, ends)
        } else {
            touched(top / cell, bottom / cell, ends)
        };
        let mirror = |p: Point| Point::new(-p.x, p.y);
        let mirrored = Seg {
            a: mirror(s.a),
            b: mirror(s.b),
        };
        // At most, whatever the row.
        let most = touched(
            (s.a.x.min(s.b.x) - reach) / cell,
            (s.a.x.max(s.b.x) + reach) / cell,
            grid.clip.columns,
        );
        for row in first..end {
            meter.spend(1)?;
            let last = self.row(row).spans.last();
            if last.is_some_and(|l| l.0 <= most.0 && most.1 <= l.1) {
                continue;
            }
            let y = f64::from(row) * cell;
            let above = if shut && row == ends.0 { top } else { y };
            let below = if shut && row + 1 == ends.1 {
                bottom
            } else {
                y + cell
            };
            let strip = (above.max(top), below.min(bottom));
            let (from, to) = touched(
                -right_end(mirrored, reach, strip) / cell,
                right_end(s, reach, strip) / cell,
                grid.clip.columns,
            );
            self.add(row, from, to, meter)?;
        }
        Ok(())
    }

    /// The runs of cells that the spans enclose: the ones that no way over
    /// free cells, side by side, leads out of. The spans must be joined.
    fn enclosed(&self, meter: &mut Meter) -> Result<Vec<Span>, Halt> {
        // Every run between two spans of a row. They are joined to trees:
        // `up` is a run that this one is connected with, 0 is the outside.
        let mut up: Vec<usize> = vec![0];
        fn root(up: &mut [usize], mut n: usize) -> usize {
            while up[n] != n {
                up[n] = up[up[n]];
                n = up[n];
            }
            n
        }
        let mut runs: Vec<(Span, usize)> = Vec::new();
        const OUTSIDE: (i32, i32, usize) = (i32::MIN, i32::MAX, 0);
        let mut above = vec![OUTSIDE];
        let mut this = Vec::new();
        for (row, r) in (self.first..).zip(&self.rows) {
            meter.spend(2 * r.spans.len() as u64 + 1)?;
            this.clear();
            let mut from = i32::MIN;
            for s in &r.spans {
                let n = if from == i32::MIN { 0 } else { up.len() };
                if n > 0 {
                    up.push(n);
                    let to = s.0;
                    runs.push((Span { row, from, to }, n));
                }
                this.push((from, s.0, n));
                from = s.1;
            }
            this.push((from, i32::MAX, 0));
            let (mut i, mut k) = (0, 0);
            while i < above.len() && k < this.len() {
                let (a, b): ((i32, i32, usize), (i32, i32, usize)) = (above[i], this[k]);
                if a.0 < b.1 && b.0 < a.1 {
                    let (a, b) = (root(&mut up, a.2), root(&mut up, b.2));
                    // The outside has the smallest number.
                    up[a.max(b)] = a.min(b);
                }
                if a.1 <= b.1 { i += 1 } else { k += 1 }
            }
            std::mem::swap(&mut above, &mut this);
        }
        // Below the last row is the outside.
        for a in &above {
            let a = root(&mut up, a.2);
            up[a] = 0;
        }
        runs.retain(|(_, n)| root(&mut up, *n) != 0);
        Ok(runs.into_iter().map(|r| r.0).collect())
    }

    /// Sorted, and joined where they meet.
    fn spans(mut self) -> Vec<Span> {
        let mut out = Vec::new();
        for (row, r) in (self.first..).zip(&mut self.rows) {
            r.join();
            out.extend((r.spans.iter()).map(|&(from, to)| Span { row, from, to }));
        }
        out
    }
}

/// [`touched`] where what lies beyond `ends` counts for the last cell there.
fn shut_in(lo: f64, hi: f64, ends: (i32, i32)) -> (i32, i32) {
    let from = between((lo + HAIR).floor(), (ends.0, ends.1 - 1));
    (from, between((hi - HAIR).ceil(), (from + 1, ends.1)))
}

/// The size of the cells, and which of them matter.
#[derive(Debug, Clone, Copy)]
pub(super) struct Grid {
    pub cell: f64,
    pub clip: Clip,
}

/// How many rows above and below the ones that matter are looked at to see
/// what a shape encloses, some meters. Beyond that a bay counts as shut.
const ROWS_AROUND: i32 = 1 << 13;

/// The cells that the points within `reach` of the filled `shape`, moved by
/// `at`, touch: sorted, and joined where they meet. Filled is all that its
/// own lines enclose on the cells.
pub(super) fn spans(
    shape: &Shape,
    at: Vec2,
    reach: f64,
    grid: Grid,
    meter: &mut Meter,
) -> Result<Vec<Span>, Halt> {
    let Grid { cell, clip } = grid;
    let box_ = shape.bounds + at;
    let wide = box_.inflate(reach, reach);
    let of_clip = Rect::new(
        f64::from(clip.columns.0) * cell,
        f64::from(clip.rows.0) * cell,
        f64::from(clip.columns.1) * cell,
        f64::from(clip.rows.1) * cell,
    );
    if !meet(wide, of_clip) {
        return Ok(Vec::new());
    }
    let segs = shape.segs.iter().map(|s| Seg {
        a: s.a + at,
        b: s.b + at,
    });
    // The lines alone, also the ones that cannot be asked about: a hole may
    // be closed there.
    let all = Grid {
        clip: Clip::NONE,
        cell,
    };
    let far = (
        clip.rows.0.saturating_sub(ROWS_AROUND),
        clip.rows.1.saturating_add(ROWS_AROUND),
    );
    let mut lines = Rows::new(shut_in(box_.y0 / cell, box_.y1 / cell, far), meter)?;
    for s in segs.clone() {
        meter.spend(LINE_LOOKS)?;
        lines.add_line(s, 0.0, all, true, meter)?;
    }
    lines.rows.iter_mut().for_each(Row::join);
    let mut out = Rows::new(touched(wide.y0 / cell, wide.y1 / cell, clip.rows), meter)?;
    let rows = out.first..out.end();
    let clipped = |s: &Span| (s.from.max(clip.columns.0), s.to.min(clip.columns.1));
    for s in lines.enclosed(meter)? {
        if rows.contains(&s.row) {
            let (from, to) = clipped(&s);
            out.add(s.row, from, to, meter)?;
        }
    }
    if reach > 0.0 {
        // Some that are far apart first: they cover most of what the ones
        // between them would add.
        for first in 0..STRIDE {
            for s in segs.clone().skip(first).step_by(STRIDE) {
                out.add_line(s, reach, grid, false, meter)?;
            }
        }
    } else {
        for s in lines.spans().iter().filter(|s| rows.contains(&s.row)) {
            let (from, to) = clipped(s);
            if from < to {
                out.row(s.row).spans.push((from, to));
            }
        }
    }
    Ok(out.spans())
}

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

    /// How many words a copy of it costs.
    pub fn size(&self) -> u64 {
        self.bits.len() as u64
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
        if columns.is_empty() {
            return None;
        }
        // Only the words with the columns asked about, and only these open.
        let first = columns.start / BITS;
        full.clear();
        full.resize(columns.end.div_ceil(BITS) - first, 0);
        full[0] = (1 << (columns.start % BITS)) - 1;
        if let (Some(word), 1..) = (full.last_mut(), columns.end % BITS) {
            *word |= u64::MAX << (columns.end % BITS);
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
            for (w, word) in (first..).zip(full.iter_mut()) {
                *word |= shifted(bits, from, w) | shifted(bits, last, w);
                all &= *word;
            }
            if all == u64::MAX {
                return None;
            }
        }
        let word = full.iter().position(|w| *w != u64::MAX)?;
        Some((first + word) * BITS + full[word].trailing_ones() as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRID: Grid = Grid {
        cell: 1.0,
        clip: Clip::NONE,
    };

    fn meter() -> Meter<'static> {
        Meter::new(u64::MAX, &|| false)
    }

    fn shape(points: &[(f64, f64)], closed: bool) -> Shape {
        let points = points.iter().map(|p| Point::from(*p)).collect();
        Shape::new(&[(points, closed)]).expect("a shape")
    }

    fn cells(s: &Shape, reach: f64) -> Vec<(i32, i32, i32)> {
        let all = spans(s, Vec2::ZERO, reach, GRID, &mut meter()).unwrap();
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
            let mut got = Rows::new((-20, 20), &mut meter()).unwrap();
            got.add_line(s, reach, GRID, false, &mut meter()).unwrap();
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

    /// Whether the cell at the middle of a box of 20 by 20 is taken, with
    /// `mouth` cells open in the middle of one of its sides.
    fn middle_is_taken(side: usize, mouth: f64, reach: f64) -> bool {
        let (a, b) = (10.2 - mouth / 2.0, 10.2 + mouth / 2.0);
        // Open at the top, the other sides are turns of it.
        let line = [(a, 0.2), (0.2, 0.2), (0.2, 20.2), (20.2, 20.2), (20.2, 0.2)];
        let line = line.into_iter().chain([(b, 0.2)]);
        let turned: Vec<(f64, f64)> = line
            .map(|p| (0..side).fold(p, |(x, y), _| (20.4 - y, x)))
            .collect();
        let s = shape(&turned, false);
        let all = spans(&s, Vec2::ZERO, reach, GRID, &mut meter()).unwrap();
        (all.iter()).any(|s| s.row == 10 && s.from <= 10 && 10 < s.to)
    }

    #[test]
    fn a_bay_is_free_whichever_side_is_open() {
        for side in 0..4 {
            assert!(middle_is_taken(side, 0.0, 0.0), "shut, side {side}");
            assert!(!middle_is_taken(side, 4.0, 0.0), "open, side {side}");
            // The distance shuts the mouth, but it is not the line.
            assert!(!middle_is_taken(side, 4.0, 3.0), "narrow, side {side}");
        }
    }

    #[test]
    fn a_wild_drawing_takes_no_more_room_than_its_cells() {
        let mut rows = Rows::new((0, 1), &mut meter()).unwrap();
        for i in 0..100_000 {
            // Never next to the last one.
            let from = i * 37 % 100 * 2;
            rows.add(0, from, from + 1, &mut meter()).unwrap();
        }
        assert!(rows.rows[0].spans.len() <= 200);
        assert_eq!(rows.spans().len(), 100);
    }
}
