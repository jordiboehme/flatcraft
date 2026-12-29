//! The packing itself: what is prepared once, one pass over the pieces in
//! one order, and the choice of the best pass.

use std::collections::BTreeMap;

use kurbo::{Point, Rect, Vec2};

use super::cells::{Clip, MOST_CELLS, Span, Taken, spans};
use super::near::{Shape, free_way, is_clear, meet};
use super::{Obstacle, Outline, PlacedShape, Quarter, ShapeItem, ShapePacking, Spacing, Work};
use crate::placement::{FRAME_FIT_MM, PACK_ORDERS, snapped};

/// The side of a cell, mm. Twice that and more on areas wider than
/// [`MOST_COLUMNS`] of them.
const CELL_MM: f64 = 0.5;

/// The most cells across the area.
const MOST_COLUMNS: f64 = 4096.0;

/// The least distance between two pieces, mm: with distance 0 they lie side
/// by side, and still none crosses another.
const LEAST_GAP_MM: f64 = 1e-6;

/// Points of two pieces that differ by less are the same, mm: copies share
/// one prepared shape. Far below what counts as the same distance.
const COPY_MM: f64 = 1e-7;

/// How far a piece slides at most at once, in cells.
const SLIDE_CELLS: f64 = 2.0;

/// What a slide stays away from the touch, mm, so that the next one along
/// the same side is free.
const BACK_MM: f64 = 1e-7;

/// The slides of a piece after its cell is found.
const SLIDES: [Vec2; 4] = [
    Vec2::new(0.0, -1.0),
    Vec2::new(-1.0, 0.0),
    Vec2::new(0.0, -1.0),
    Vec2::new(-1.0, 0.0),
];

/// After how many looks it asks again whether to stop: around a thousandth
/// of a second.
const ASK_EVERY: u64 = 1 << 16;

/// What it costs to prepare one point, in looks at a word.
const POINT_LOOKS: u64 = 32;

/// Why a packing ends early.
enum Halt {
    Stopped,
    OutOfWork,
}

/// Counts the work and asks whether to stop.
struct Meter<'a> {
    used: u64,
    limit: u64,
    ask_at: u64,
    stop: &'a dyn Fn() -> bool,
}

impl Meter<'_> {
    fn spend(&mut self, looks: u64) -> Result<(), Halt> {
        self.used += looks;
        if self.used >= self.ask_at {
            self.ask_at = self.used + ASK_EVERY;
            if (self.stop)() {
                return Err(Halt::Stopped);
            }
        }
        if self.used > self.limit {
            return Err(Halt::OutOfWork);
        }
        Ok(())
    }
}

/// The loops of a piece on the grid of [`COPY_MM`]: equal for copies.
type OnGrid = Vec<(bool, Vec<(i64, i64)>)>;

/// A piece at one turn, the corner of its box at 0,0.
struct Turned {
    shape: Shape,
    /// The cells that have to be free, first the ones that most often say
    /// no.
    mask: Vec<Span>,
    /// The first turn that gives the same shape, itself if none does.
    same: usize,
}

/// A piece as often as it is there.
struct Kind {
    /// The first copy: its loops from the corner of its box, and the size
    /// of that.
    loops: Vec<(Vec<Point>, bool)>,
    size: Vec2,
    /// At each of [`Quarter::ALL`], `None` when no copy takes that turn or
    /// it is larger than the area.
    turned: [Option<Turned>; 4],
}

/// An item that has an outline.
struct Piece<K> {
    key: K,
    kind: usize,
    turns: [bool; 4],
    bounds: Rect,
    list: usize,
}

struct Fixed {
    shape: Shape,
    gap: f64,
}

struct Packer<K> {
    /// The corner that places are counted from, and the size there is.
    corner: Point,
    size: Vec2,
    cell: f64,
    columns: i32,
    /// The distance between pieces.
    gap: f64,
    /// The distance the masks have. What has a larger one takes more cells
    /// instead, so one mask does for all.
    mask_gap: f64,
    kinds: Vec<Kind>,
    /// Sorted by key.
    pieces: Vec<Piece<K>>,
    obstacles: Vec<Vec<Fixed>>,
    /// What the obstacles of each list take.
    start: Vec<Taken>,
    clip: Clip,
}

/// What passes are compared by: the smaller one is better.
type Score = (usize, i64, i64);

/// One pass: where each piece of [`Packer::pieces`] goes.
struct Pass {
    places: Vec<(usize, Quarter, Vec2)>,
    left: Vec<usize>,
    bottom: f64,
    right: f64,
}

impl Pass {
    fn score(&self) -> Score {
        (self.left.len(), snapped(self.bottom), snapped(self.right))
    }
}

/// `p` of a box with its corner at 0,0 and `size`, after the turn of the
/// box about its centre, again from the corner of the box.
fn turned_point(p: Point, size: Vec2, turn: Quarter) -> Point {
    match turn {
        Quarter::Deg0 => p,
        Quarter::Deg90 => Point::new(size.y - p.y, p.x),
        Quarter::Deg180 => Point::new(size.x - p.x, size.y - p.y),
        Quarter::Deg270 => Point::new(p.y, size.x - p.x),
    }
}

fn turned_size(size: Vec2, turn: Quarter) -> Vec2 {
    match turn {
        Quarter::Deg0 | Quarter::Deg180 => size,
        Quarter::Deg90 | Quarter::Deg270 => Vec2::new(size.y, size.x),
    }
}

/// The lines of a shape, whichever way and in whichever order they are
/// drawn: equal for two turns that give the same shape.
fn drawing(shape: &Shape) -> Vec<[(i64, i64); 2]> {
    let point = |p: Point| (snapped(p.x), snapped(p.y));
    let line = |a, b| if a <= b { [a, b] } else { [b, a] };
    let mut all: Vec<_> = (shape.segs.iter())
        .map(|s| line(point(s.a), point(s.b)))
        .collect();
    all.sort_unstable();
    all
}

/// Packs `items` into `area` by their outlines, around the lists of
/// `obstacles`: `of` says which list an item keeps clear of. The items keep
/// clear of each other whichever list they have. The keys must be unique,
/// and `of` must give the place of a list.
///
/// No two pieces are nearer than the `spacing`, no piece is nearer to an
/// obstacle than that one's distance, and none reaches over the area by more
/// than [`FRAME_FIT_MM`]. An item that is too large, has no points or a
/// point that is not a finite number is left over; an obstacle without a
/// finite box is not there.
///
/// The pieces are packed in each of the [`PACK_ORDERS`] (ties by key), once
/// by where the top of a piece comes and once by where its bottom comes when
/// there is a choice of turns. The pass with the fewest pieces left over
/// wins, then the lowest bottom, then the smallest right, then the earliest.
/// When `work` ends, the best of the whole passes so far is the result, see
/// [`ShapePacking::passes`]. `None` when `stop` said to stop.
pub fn pack_shapes<'a, K: Copy + Ord, O: AsRef<[Obstacle<'a>]>>(
    items: &[ShapeItem<K>],
    obstacles: &[O],
    of: impl Fn(&K) -> usize,
    area: Rect,
    spacing: Spacing,
    work: Work,
    stop: &dyn Fn() -> bool,
) -> Option<ShapePacking<K>> {
    let mut meter = Meter {
        used: 0,
        limit: work.0,
        ask_at: 0,
        stop,
    };
    let mut out = ShapePacking {
        placed: Vec::new(),
        did_not_fit: items.iter().map(|i| i.key).collect(),
        bottom: area.y0,
        right: area.x0,
        work_done: Work(0),
        passes: 0,
    };
    out.did_not_fit.sort_unstable();
    let mut best: Option<Pass> = None;
    let mut packer = Packer::new(area, spacing);
    let ended = packer
        .prepare(items, obstacles, of, spacing, &mut meter)
        .and_then(|()| {
            for (order, by_bottom) in packer.orders() {
                let least = best.as_ref().map(Pass::score);
                if let Some(pass) = packer.pass(&order, by_bottom, least, &mut meter)? {
                    best = Some(pass);
                }
                out.passes += 1;
            }
            Ok(())
        });
    if matches!(ended, Err(Halt::Stopped)) {
        return None;
    }
    if let Some(pass) = best {
        packer.tell(&pass, &mut out);
    }
    out.work_done = Work(meter.used);
    Some(out)
}

impl<K: Copy + Ord> Packer<K> {
    fn new(area: Rect, spacing: Spacing) -> Self {
        let error = spacing.tolerance_mm.max(0.0);
        let size = area.size().to_vec2() - Vec2::new(error, error) * 2.0;
        let mut cell = CELL_MM;
        while size.x / cell > MOST_COLUMNS && cell < size.x {
            cell *= 2.0;
        }
        // Two pieces in the area are never farther apart than this, so a
        // larger distance leaves out just as much.
        let farthest = (size.x + size.y).max(0.0) + 1.0;
        let gap = gap_of(spacing.mm, error).min(farthest);
        Packer {
            corner: area.origin() + Vec2::new(error, error),
            size,
            cell,
            columns: (size.x / cell).ceil().clamp(0.0, 2.0 * MOST_COLUMNS) as i32,
            gap,
            mask_gap: gap,
            kinds: Vec::new(),
            pieces: Vec::new(),
            obstacles: Vec::new(),
            start: Vec::new(),
            clip: Clip::NONE,
        }
    }

    /// Whether a box of `size` fits into the area, as [`crate::placement::pack`]
    /// sees it.
    fn fits(&self, size: Vec2) -> bool {
        size.x <= self.size.x + FRAME_FIT_MM && size.y <= self.size.y + FRAME_FIT_MM
    }

    /// Everything that is the same in every pass.
    fn prepare<'a, O: AsRef<[Obstacle<'a>]>>(
        &mut self,
        items: &[ShapeItem<K>],
        obstacles: &[O],
        of: impl Fn(&K) -> usize,
        spacing: Spacing,
        meter: &mut Meter,
    ) -> Result<(), Halt> {
        meter.spend(0)?;
        for list in obstacles {
            let mut fixed = Vec::new();
            for o in list.as_ref() {
                let Some(shape) = o.outline.bounds().and_then(|_| {
                    let loops = local(o.outline, self.corner);
                    Shape::new(&loops)
                }) else {
                    continue;
                };
                meter.spend(POINT_LOOKS * shape.segs.len() as u64)?;
                let gap = gap_of(o.distance_mm, spacing.tolerance_mm.max(0.0));
                self.mask_gap = self.mask_gap.min(gap);
                fixed.push(Fixed { shape, gap });
            }
            self.obstacles.push(fixed);
        }
        self.add_pieces(items, of, meter)?;
        let longest = (self.kinds.iter())
            .flat_map(|k| k.turned.iter().flatten())
            .flat_map(|t| &t.mask)
            .map(|s| s.to - s.from)
            .max()
            .unwrap_or(1);
        let pad = (self.mask_gap / self.cell).ceil() as i32 + 2;
        let free = Taken::new(self.columns, pad, longest);
        let rows = (self.size.y / self.cell).ceil().max(0.0) as i32;
        self.clip = free.clip(self.columns, rows.min(MOST_CELLS));
        for list in &self.obstacles {
            let mut taken = free.clone();
            for o in list {
                let more = o.gap - self.mask_gap;
                self.take(&mut taken, &o.shape, Vec2::ZERO, more, meter)?;
            }
            self.start.push(taken);
        }
        Ok(())
    }

    /// Sorts the items into kinds, and prepares each kind once.
    fn add_pieces(
        &mut self,
        items: &[ShapeItem<K>],
        of: impl Fn(&K) -> usize,
        meter: &mut Meter,
    ) -> Result<(), Halt> {
        let mut kinds: BTreeMap<OnGrid, usize> = BTreeMap::new();
        let mut items: Vec<&ShapeItem<K>> = items.iter().collect();
        items.sort_by_key(|i| i.key);
        for item in items {
            let Some(bounds) = item.outline.bounds() else {
                continue;
            };
            let loops = local(item.outline, bounds.origin());
            let looks: usize = loops.iter().map(|l| l.0.len()).sum();
            meter.spend(POINT_LOOKS * looks as u64)?;
            let on_grid = |p: &Point| {
                let whole = |v: f64| (v / COPY_MM).round() as i64;
                (whole(p.x), whole(p.y))
            };
            let same = (loops.iter())
                .map(|(l, closed)| (*closed, l.iter().map(on_grid).collect()))
                .collect();
            let kind = *kinds.entry(same).or_insert_with(|| {
                self.kinds.push(Kind {
                    loops,
                    size: bounds.size().to_vec2(),
                    turned: [const { None }; 4],
                });
                self.kinds.len() - 1
            });
            let turns = Quarter::ALL.map(|t| item.turns.contains(&t));
            for (n, turn) in Quarter::ALL.into_iter().enumerate() {
                if turns[n] && self.kinds[kind].turned[n].is_none() {
                    self.kinds[kind].turned[n] = self.turned(kind, turn, meter)?;
                }
            }
            self.pieces.push(Piece {
                key: item.key,
                kind,
                turns,
                bounds,
                list: of(&item.key),
            });
        }
        Ok(())
    }

    fn turned(
        &self,
        kind: usize,
        turn: Quarter,
        meter: &mut Meter,
    ) -> Result<Option<Turned>, Halt> {
        let kind = &self.kinds[kind];
        if !self.fits(turned_size(kind.size, turn)) {
            return Ok(None);
        }
        let loops: Vec<(Vec<Point>, bool)> = (kind.loops.iter())
            .map(|(l, c)| {
                let l = l.iter().map(|p| turned_point(*p, kind.size, turn));
                (l.collect(), *c)
            })
            .collect();
        let Some(shape) = Shape::new(&loops) else {
            return Ok(None);
        };
        let mut looks = POINT_LOOKS * shape.segs.len() as u64;
        let mut mask = spans(
            &shape,
            Vec2::ZERO,
            self.mask_gap,
            self.cell,
            Clip::NONE,
            &mut looks,
        );
        // Spans of neighbouring rows mostly say the same. So first every
        // 16th row, then the ones in the middle between them, and so on.
        let spread = |s: &Span| std::cmp::Reverse((s.row | 16).trailing_zeros());
        mask.sort_by_key(|s| (spread(s), s.from - s.to, *s));
        meter.spend(looks)?;
        let lines = drawing(&shape);
        let same = kind.turned.iter().position(|t| {
            t.as_ref()
                .is_some_and(|t| t.shape.segs.len() == lines.len() && drawing(&t.shape) == lines)
        });
        let itself = Quarter::ALL.iter().position(|t| *t == turn);
        Ok(Some(Turned {
            shape,
            mask,
            same: same.or(itself).unwrap_or(0),
        }))
    }

    /// Takes the cells within `more` of `shape`.
    fn take(
        &self,
        taken: &mut Taken,
        shape: &Shape,
        at: Vec2,
        more: f64,
        meter: &mut Meter,
    ) -> Result<(), Halt> {
        let mut looks = 0;
        let spans = spans(shape, at, more.max(0.0), self.cell, self.clip, &mut looks);
        meter.spend(looks + taken.cost(&spans))?;
        taken.add(&spans);
        Ok(())
    }

    /// The orders to pack in, each with whether the bottom of a piece
    /// decides between its turns. An order that sorts the pieces like an
    /// earlier one is left out: it would give the same pass.
    fn orders(&self) -> Vec<(Vec<usize>, bool)> {
        let mut out: Vec<(Vec<usize>, bool)> = Vec::new();
        for order in PACK_ORDERS {
            let mut sorted: Vec<usize> = (0..self.pieces.len()).collect();
            // Stable, so ties stay sorted by key.
            sorted.sort_by_key(|i| std::cmp::Reverse(order.key(self.pieces[*i].bounds)));
            if out.iter().all(|o| o.0 != sorted) {
                out.push((sorted.clone(), false));
                out.push((sorted, true));
            }
        }
        out
    }

    /// Packs the pieces in `order`. `None` when the result cannot be better
    /// than `least`.
    fn pass(
        &self,
        order: &[usize],
        by_bottom: bool,
        least: Option<Score>,
        meter: &mut Meter,
    ) -> Result<Option<Pass>, Halt> {
        let mut taken = self.start.clone();
        // The first row that may still have room for a kind at a turn. The
        // cells only fill up, so a copy need not look above it.
        let mut from = vec![vec![[0; 4]; self.kinds.len()]; taken.len()];
        let mut done: Vec<(&Shape, Vec2)> = Vec::new();
        let mut pass = Pass {
            places: Vec::new(),
            left: Vec::new(),
            bottom: 0.0,
            right: 0.0,
        };
        for &n in order {
            let piece = &self.pieces[n];
            let rows = &mut from[piece.list][piece.kind];
            let found = self.find(piece, &taken[piece.list], rows, &done, by_bottom, meter)?;
            match found {
                Some((turn, shape, at)) => {
                    for taken in &mut taken {
                        self.take(taken, shape, at, self.gap - self.mask_gap, meter)?;
                    }
                    done.push((shape, at));
                    pass.bottom = pass.bottom.max(at.y + shape.bounds.y1);
                    pass.right = pass.right.max(at.x + shape.bounds.x1);
                    pass.places.push((n, turn, at));
                }
                None => pass.left.push(n),
            }
            // Both only grow.
            if least.is_some_and(|l| pass.score() >= l) {
                return Ok(None);
            }
        }
        Ok(Some(pass))
    }

    /// The place of a piece: the first free one on the cells of all its
    /// turns, then as far up and left as it slides.
    fn find<'s>(
        &'s self,
        piece: &Piece<K>,
        taken: &Taken,
        rows: &mut [i32; 4],
        done: &[(&Shape, Vec2)],
        by_bottom: bool,
        meter: &mut Meter,
    ) -> Result<Option<(Quarter, &'s Shape, Vec2)>, Halt> {
        let mut full = Vec::new();
        let kind = &self.kinds[piece.kind];
        // Where the search goes on when the exact distance says no to a
        // place that the cells offer.
        let mut start = rows.map(|row| (row, 0));
        loop {
            let mut best: Option<((i64, usize), usize, i32)> = None;
            for (k, turned) in kind.turned.iter().enumerate() {
                let Some(t) = turned.as_ref().filter(|_| piece.turns[k]) else {
                    continue;
                };
                if t.same != k && piece.turns[t.same] {
                    continue;
                }
                let steps = |room: f64| ((room + FRAME_FIT_MM) / self.cell).max(0.0).floor();
                let size = t.shape.bounds.size().to_vec2();
                let columns = steps(self.size.x - size.x) as usize + 1;
                let last = steps(self.size.y - size.y) as i32;
                let extra = if by_bottom { size.y } else { 0.0 };
                let (mut row, mut column) = start[k];
                while row <= last {
                    let y = snapped(f64::from(row) * self.cell + extra);
                    if best.is_some_and(|b| y > b.0.0) {
                        break;
                    }
                    let mut looks = 1;
                    let free =
                        taken.first_free(&t.mask, row, column..columns, &mut full, &mut looks);
                    meter.spend(looks)?;
                    if let Some(x) = free {
                        column = x;
                        if best.is_none_or(|b| (y, x) < b.0) {
                            best = Some(((y, x), k, row));
                        }
                        break;
                    }
                    (row, column) = (row + 1, 0);
                }
                start[k] = (row, column);
                rows[k] = rows[k].max(row);
            }
            let Some(((_, column), k, row)) = best else {
                return Ok(None);
            };
            let Some(t) = &kind.turned[k] else {
                return Ok(None);
            };
            let at = Vec2::new(column as f64, f64::from(row)) * self.cell;
            if let Some(at) = self.settle(piece, &t.shape, at, done, meter)? {
                return Ok(Some((Quarter::ALL[k], &t.shape, at)));
            }
            start[k] = (row, column + 1);
        }
    }

    /// Slides a piece up and left from its cell by the bit the cells are too
    /// coarse for. `None` when it cannot even be where it is: the exact
    /// distance has the last word.
    fn settle(
        &self,
        piece: &Piece<K>,
        shape: &Shape,
        at: Vec2,
        done: &[(&Shape, Vec2)],
        meter: &mut Meter,
    ) -> Result<Option<Vec2>, Halt> {
        let slide = SLIDE_CELLS * self.cell;
        let around = |gap: f64| {
            let reach = gap + slide * SLIDES.len() as f64;
            (shape.bounds + at).inflate(reach, reach)
        };
        let fixed = self.obstacles[piece.list].iter();
        let near: Vec<(&Shape, Vec2, f64)> = fixed
            .map(|f| (&f.shape, Vec2::ZERO, f.gap))
            .chain(done.iter().map(|(s, to)| (*s, *to, self.gap)))
            .filter(|(s, to, gap)| meet(s.bounds + *to, around(*gap)))
            .collect();
        let mut looks = (self.obstacles[piece.list].len() + done.len()) as u64;
        let clear = |at: Vec2, looks: &mut u64| {
            near.iter()
                .all(|(s, to, gap)| is_clear(shape, at - *to, s, *gap, looks))
        };
        if !clear(at, &mut looks) {
            meter.spend(looks)?;
            return Ok(None);
        }
        let mut to = at;
        for way in SLIDES {
            let edge = if way.x == 0.0 { to.y } else { to.x };
            let room = edge.min(slide);
            let mut free = room;
            for (s, by, gap) in &near {
                if free > 0.0 {
                    free = free_way((shape, to - *by), s, way, *gap, free, &mut looks);
                }
            }
            if free < room {
                free = (free - BACK_MM).max(0.0);
            }
            to += way * free;
        }
        let to = if to == at || clear(to, &mut looks) {
            to
        } else {
            at
        };
        meter.spend(looks)?;
        Ok(Some(to))
    }

    /// Writes a pass into the answer.
    fn tell(&self, pass: &Pass, out: &mut ShapePacking<K>) {
        out.placed = (pass.places.iter())
            .map(|&(n, turn, at)| {
                let piece = &self.pieces[n];
                let corner = match turn {
                    Quarter::Deg0 => piece.bounds.origin(),
                    _ => {
                        let size = turned_size(piece.bounds.size().to_vec2(), turn);
                        piece.bounds.center() - size / 2.0
                    }
                };
                PlacedShape {
                    key: piece.key,
                    turn,
                    delta: self.corner + at - corner,
                }
            })
            .collect();
        let placed: std::collections::BTreeSet<K> = out.placed.iter().map(|p| p.key).collect();
        out.did_not_fit.retain(|k| !placed.contains(k));
        if !placed.is_empty() {
            out.bottom = self.corner.y + pass.bottom;
            out.right = self.corner.x + pass.right;
        }
    }
}

/// The distance to keep between two flattened outlines, each up to `error`
/// off.
fn gap_of(distance: f64, error: f64) -> f64 {
    (distance + 2.0 * error).max(LEAST_GAP_MM)
}

/// The loops of `o` as seen from `corner`, those without points left out.
fn local(o: &Outline, corner: Point) -> Vec<(Vec<Point>, bool)> {
    let loops = o.loops.iter().filter(|(l, _)| !l.is_empty());
    loops
        .map(|(l, c)| (l.iter().map(|p| (*p - corner).to_point()).collect(), *c))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_share_one_prepared_shape() {
        let bar = |x: f64, w: f64| Outline {
            loops: vec![(
                vec![
                    Point::new(x, x),
                    Point::new(x + w, x),
                    Point::new(x + w, x + 5.0),
                    Point::new(x, x + 5.0),
                ],
                true,
            )],
        };
        // The same bar at places with float noise, a longer one, and one
        // that is open.
        let mut all: Vec<Outline> = (0..50).map(|i| bar(f64::from(i) * 7.3, 20.0)).collect();
        all.push(bar(0.0, 20.001));
        all.push(bar(0.0, 20.0));
        all[51].loops[0].1 = false;
        let items: Vec<ShapeItem<usize>> = (all.iter().enumerate())
            .map(|(key, outline)| ShapeItem {
                key,
                outline,
                turns: &Quarter::ALL,
            })
            .collect();
        let spacing = Spacing {
            mm: 2.0,
            tolerance_mm: 0.01,
        };
        let mut packer = Packer::new(Rect::new(0.0, 0.0, 100.0, 100.0), spacing);
        let mut meter = Meter {
            used: 0,
            limit: u64::MAX,
            ask_at: 0,
            stop: &|| false,
        };
        let none: [&[Obstacle]; 1] = [&[]];
        let done = packer.prepare(&items, &none, |_| 0, spacing, &mut meter);
        assert!(done.is_ok());
        assert_eq!(packer.kinds.len(), 3);
        // A bar is the same after half a turn, an open one is not.
        let same = |kind: usize| -> Vec<usize> {
            let turned = packer.kinds[kind].turned.iter().flatten();
            turned.map(|t| t.same).collect()
        };
        assert_eq!(same(0), [0, 1, 0, 1]);
        assert_eq!(same(2), [0, 1, 2, 3]);
    }
}
