//! The packing itself: what is prepared once, one pass over the pieces in
//! one order, and the choice of the best pass.

use std::collections::BTreeMap;

use kurbo::{Point, Rect, Vec2};

use super::cells::{Clip, Grid, MOST_CELLS, Span, Taken, spans};
use super::near::{Shape, free_way, is_clear, meet};
use super::work::{Halt, Meter};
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

/// How many cells beyond the edge a piece may begin that ends flush with
/// it: what is taken and the mask each lose up to one.
const OVER_CELLS: usize = 2;

/// What a slide stays away from the touch, mm, so that the next one along
/// the same side is free.
const BACK_MM: f64 = 1e-7;

/// The slides of a piece after its cell is found.
const SLIDES: [Vec2; 4] = [UP, LEFT, UP, LEFT];

const UP: Vec2 = Vec2::new(0.0, -1.0);
const LEFT: Vec2 = Vec2::new(-1.0, 0.0);

/// What it costs to prepare one point, in looks at a word.
const POINT_LOOKS: u64 = 32;

/// The size of a piece and its loops on the grid of [`COPY_MM`]: equal for
/// copies.
type OnGrid = ((i64, i64), Vec<(bool, Vec<(i64, i64)>)>);

/// A piece at one turn, the corner of its exact box at 0,0.
struct Turned {
    size: Vec2,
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
    /// Which of [`Quarter::ALL`] some copy may take.
    turns: [bool; 4],
    /// At each of them, `None` when no copy takes that turn or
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

/// The turn and the place of a piece, and where the area has to end for it.
type Found<'a> = (Quarter, &'a Turned, Vec2, f64);

/// What passes are compared by: the smaller one is better.
type Score = (usize, i64, i64);

/// One pass: where each piece of [`Packer::pieces`] goes.
struct Pass {
    places: Vec<(usize, Quarter, Vec2)>,
    left: Vec<usize>,
    bottom: f64,
    right: f64,
    /// See [`ShapePacking::needs`].
    needs: f64,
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
/// point that is not a finite number is left over, and so is one whose
/// outline stands out of its box by more than the tolerance; an obstacle
/// without a finite box is not there.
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
    let mut meter = Meter::new(work.0, stop);
    let mut out = ShapePacking {
        placed: Vec::new(),
        did_not_fit: items.iter().map(|i| i.key).collect(),
        bottom: area.y0,
        right: area.x0,
        needs: area.y0,
        work_done: Work(0),
        passes: 0,
        ran_out: false,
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
    out.work_done = Work(meter.used());
    out.ran_out = ended.is_err();
    Some(out)
}

impl<K: Copy + Ord> Packer<K> {
    fn new(area: Rect, spacing: Spacing) -> Self {
        let size = area.size().to_vec2();
        let mut cell = CELL_MM;
        while size.x / cell > MOST_COLUMNS && cell < size.x {
            cell *= 2.0;
        }
        // Two pieces in the area are never farther apart than this, so a
        // larger distance leaves out just as much.
        let farthest = (size.x + size.y).max(0.0) + 1.0;
        let gap = gap_of(spacing.mm, spacing).min(farthest);
        Packer {
            corner: area.origin(),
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

    /// Whether an exact box of `size` fits into the area. As in
    /// [`crate::placement::pack`] it may be too large by [`FRAME_FIT_MM`];
    /// the error of the outlines plays no part here.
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
                let gap = gap_of(o.distance_mm, spacing);
                self.mask_gap = self.mask_gap.min(gap);
                fixed.push(Fixed { shape, gap });
            }
            self.obstacles.push(fixed);
        }
        self.add_pieces(items, of, spacing, meter)?;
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
        spacing: Spacing,
        meter: &mut Meter,
    ) -> Result<(), Halt> {
        let mut kinds: BTreeMap<OnGrid, usize> = BTreeMap::new();
        let mut items: Vec<&ShapeItem<K>> = items.iter().collect();
        items.sort_by_key(|i| i.key);
        for item in items {
            let bounds = item.bounds;
            let Some(lines) = item.outline.bounds() else {
                continue;
            };
            // The masks and the edge count on an outline inside of its box.
            let over = (spacing.tolerance_mm.max(0.0) + FRAME_FIT_MM).min(self.cell);
            let inside = bounds.x0 - lines.x0 <= over
                && bounds.y0 - lines.y0 <= over
                && lines.x1 - bounds.x1 <= over
                && lines.y1 - bounds.y1 <= over;
            let is_box = bounds.is_finite() && bounds.x0 <= bounds.x1 && bounds.y0 <= bounds.y1;
            if !(is_box && inside) {
                continue;
            }
            let loops = local(item.outline, bounds.origin());
            let looks: usize = loops.iter().map(|l| l.0.len()).sum();
            meter.spend(POINT_LOOKS * looks as u64)?;
            let on_grid = |p: &Point| {
                let whole = |v: f64| (v / COPY_MM).round() as i64;
                (whole(p.x), whole(p.y))
            };
            let size = bounds.size().to_vec2();
            let same = (loops.iter())
                .map(|(l, closed)| (*closed, l.iter().map(on_grid).collect()))
                .collect();
            let same = (on_grid(&size.to_point()), same);
            let kind = *kinds.entry(same).or_insert_with(|| {
                self.kinds.push(Kind {
                    loops,
                    size,
                    turns: [false; 4],
                    turned: [const { None }; 4],
                });
                self.kinds.len() - 1
            });
            let turns = Quarter::ALL.map(|t| item.turns.contains(&t));
            for (n, turn) in turns.iter().enumerate() {
                self.kinds[kind].turns[n] |= turn;
            }
            self.pieces.push(Piece {
                key: item.key,
                kind,
                turns,
                bounds,
                list: of(&item.key),
            });
        }
        // Only now, so that the first of two turns that look the same is the
        // one that turns less, whichever copy asked for it.
        for kind in 0..self.kinds.len() {
            for (n, turn) in Quarter::ALL.into_iter().enumerate() {
                if self.kinds[kind].turns[n] {
                    self.kinds[kind].turned[n] = self.turned(kind, turn, meter)?;
                }
            }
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
        let size = turned_size(kind.size, turn);
        if !self.fits(size) {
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
        meter.spend(POINT_LOOKS * shape.segs.len() as u64)?;
        let grid = Grid {
            cell: self.cell,
            clip: Clip::NONE,
        };
        let mut mask = spans(&shape, Vec2::ZERO, self.mask_gap, grid, meter)?;
        // Spans of neighbouring rows mostly say the same. So first every
        // 16th row, then the ones in the middle between them, and so on.
        let spread = |s: &Span| std::cmp::Reverse((s.row | 16).trailing_zeros());
        mask.sort_by_key(|s| (spread(s), s.from - s.to, *s));
        let lines = drawing(&shape);
        let same = kind.turned.iter().position(|t| {
            let snap = |v: Vec2| (snapped(v.x), snapped(v.y));
            t.as_ref().is_some_and(|t| {
                snap(t.size) == snap(size)
                    && t.shape.segs.len() == lines.len()
                    && drawing(&t.shape) == lines
            })
        });
        let itself = Quarter::ALL.iter().position(|t| *t == turn);
        Ok(Some(Turned {
            size,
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
        let grid = Grid {
            cell: self.cell,
            clip: self.clip,
        };
        let spans = spans(shape, at, more.max(0.0), grid, meter)?;
        meter.spend(taken.cost(&spans))?;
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
        meter.spend(self.start.iter().map(Taken::size).sum())?;
        let mut taken = self.start.clone();
        // The first row that may still have room for a kind at a turn. The
        // cells only fill up, so a copy need not look above it.
        let mut from = vec![vec![[[0; 4]; 2]; self.kinds.len()]; taken.len()];
        let mut done: Vec<(&Shape, Vec2)> = Vec::new();
        let mut pass = Pass {
            places: Vec::new(),
            left: Vec::new(),
            bottom: 0.0,
            right: 0.0,
            needs: 0.0,
        };
        for &n in order {
            let piece = &self.pieces[n];
            let rows = &mut from[piece.list][piece.kind];
            let own = &taken[piece.list];
            let [inside, flush] = rows;
            let mut found = self.find(piece, own, inside, &done, (by_bottom, false), meter)?;
            if found.is_none() {
                found = self.find(piece, own, flush, &done, (by_bottom, true), meter)?;
            }
            match found {
                Some((turn, t, at, needs)) => {
                    for taken in &mut taken {
                        self.take(taken, &t.shape, at, self.gap - self.mask_gap, meter)?;
                    }
                    done.push((&t.shape, at));
                    pass.bottom = pass.bottom.max(at.y + t.size.y);
                    pass.right = pass.right.max(at.x + t.size.x);
                    pass.needs = pass.needs.max(needs);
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
    ///
    /// With `flush` only the places at the right and the bottom edge that
    /// the cells just miss: from up to [`OVER_CELLS`] beyond, where the piece
    /// has to slide back to the edge. They come last, because a piece that
    /// takes one early is in the way of others: tried first, they made most
    /// arrangements longer.
    fn find<'s>(
        &'s self,
        piece: &Piece<K>,
        taken: &Taken,
        rows: &mut [i32; 4],
        done: &[(&Shape, Vec2)],
        (by_bottom, flush): (bool, bool),
        meter: &mut Meter,
    ) -> Result<Option<Found<'s>>, Halt> {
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
                let columns = self.steps(self.size.x - t.size.x) as usize + 1;
                let last = self.steps(self.size.y - t.size.y) as i32;
                // The columns to look at in a row.
                let look = |row: i32| match flush {
                    false => 0..columns,
                    true if row <= last => columns..columns + OVER_CELLS,
                    true => 0..columns + OVER_CELLS,
                };
                let end = if flush {
                    last + OVER_CELLS as i32
                } else {
                    last
                };
                let extra = if by_bottom { t.size.y } else { 0.0 };
                let (mut row, mut column) = start[k];
                while row <= end {
                    let y = snapped(f64::from(row) * self.cell + extra);
                    if best.is_some_and(|b| y > b.0.0) {
                        break;
                    }
                    let mut looks = 1;
                    let of_row = look(row);
                    let of_row = of_row.start.max(column)..of_row.end;
                    let free = taken.first_free(&t.mask, row, of_row, &mut full, &mut looks);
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
            if let Some(at) = self.settle(piece, t, at, done, meter)? {
                let needs = f64::from(row) * self.cell + t.size.y;
                return Ok(Some((Quarter::ALL[k], t, at, needs)));
            }
            start[k] = (row, column + 1);
        }
    }

    /// How many whole cells a piece can go to the side when it has `room`.
    fn steps(&self, room: f64) -> f64 {
        ((room + FRAME_FIT_MM) / self.cell).max(0.0).floor()
    }

    /// Slides a piece from its cell back into the area when it stands over
    /// the edge, then up and left by the bit the cells are too coarse for.
    /// `None` when it cannot be there: the exact distance has the last word.
    fn settle(
        &self,
        piece: &Piece<K>,
        turned: &Turned,
        at: Vec2,
        done: &[(&Shape, Vec2)],
        meter: &mut Meter,
    ) -> Result<Option<Vec2>, Halt> {
        let shape = &turned.shape;
        let slide = SLIDE_CELLS * self.cell;
        let around = |gap: f64| {
            let reach = gap + slide * SLIDES.len() as f64;
            (shape.bounds + at).inflate(reach, reach)
        };
        meter.spend((self.obstacles[piece.list].len() + done.len()) as u64)?;
        let fixed = self.obstacles[piece.list].iter();
        let near: Vec<(&Shape, Vec2, f64)> = fixed
            .map(|f| (&f.shape, Vec2::ZERO, f.gap))
            .chain(done.iter().map(|(s, to)| (*s, *to, self.gap)))
            .filter(|(s, to, gap)| meet(s.bounds + *to, around(*gap)))
            .collect();
        let clear = |at: Vec2, meter: &mut Meter| {
            for (s, to, gap) in &near {
                if !is_clear(shape, at - *to, s, *gap, meter)? {
                    return Ok(false);
                }
            }
            Ok(true)
        };
        let free = |at: Vec2, way: Vec2, room: f64, meter: &mut Meter| {
            let mut free = room;
            for (s, by, gap) in &near {
                if free > 0.0 {
                    free = free_way((shape, at - *by), s, way, *gap, free, meter)?;
                }
            }
            Ok(free)
        };
        if !clear(at, meter)? {
            return Ok(None);
        }
        let mut at = at;
        let most = Vec2::new(
            (self.size.x - turned.size.x).max(0.0),
            (self.size.y - turned.size.y).max(0.0),
        );
        // Over the edge by up to a hair is inside: pieces side by side leave a
        // little room between them (see [`BACK_MM`]), which adds up.
        let out = at + turned.size - self.size;
        for (way, over, out) in [(LEFT, at.x - most.x, out.x), (UP, at.y - most.y, out.y)] {
            let must = out - FRAME_FIT_MM;
            if must > 0.0 {
                let go = free(at, way, over, meter)?;
                if go < must {
                    return Ok(None);
                }
                at += way * go;
            }
        }
        let mut to = at;
        for way in SLIDES {
            let edge = if way.x == 0.0 { to.y } else { to.x };
            let room = edge.clamp(0.0, slide);
            let mut go = free(to, way, room, meter)?;
            if go < room {
                go = (go - BACK_MM).max(0.0);
            }
            to += way * go;
        }
        // Where it began it was clear, and slid freely.
        let to = if to == at || clear(to, meter)? {
            to
        } else {
            at
        };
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
            out.needs = self.corner.y + pass.needs.max(pass.bottom);
        }
    }
}

/// The distance to keep between two flattened outlines, for a `distance`
/// between the real lines.
fn gap_of(distance: f64, spacing: Spacing) -> f64 {
    (distance + 2.0 * spacing.tolerance_mm.max(0.0)).max(LEAST_GAP_MM)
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
                bounds: outline.bounds().unwrap(),
                turns: &Quarter::ALL,
            })
            .collect();
        let spacing = Spacing {
            mm: 2.0,
            tolerance_mm: 0.01,
        };
        let mut packer = Packer::new(Rect::new(0.0, 0.0, 100.0, 100.0), spacing);
        let mut meter = Meter::new(u64::MAX, &|| false);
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
