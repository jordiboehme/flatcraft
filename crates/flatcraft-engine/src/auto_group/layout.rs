//! The layouts of an Auto-arrange group: pure functions from member boxes,
//! obstacles and the group's settings to places.
//!
//! Units mm, mat coordinates (x right, y down). Everything here is
//! deterministic: the same input gives the same places, bit for bit.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use flatcraft_core::auto_arrange::{Across, AutoArrange, Down, Layout};
use kurbo::{Rect, Size};

use crate::placement::{AUTO_TURN_DEG, FRAME_FIT_MM, GAP_EPS, PackItem, pack};

/// One unit as the layout sees it. `size` is its box at its own angle
/// (the angle without the group's turn), from the centred box, so the
/// layout never depends on where the unit is now. `turned_size` is the
/// size of its true box after a 90 degree clockwise turn from its own
/// angle; None when it may not turn (a test pattern, or a group holding one).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Member<K> {
    pub key: K,
    pub size: Size,
    pub turned_size: Option<Size>,
}

/// Where one unit goes: the box it fills (top-left and size of the shape
/// as placed), and by how many degrees clockwise it is turned from its own
/// angle: 0 or 90, by shape also 180 and 270.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place<K> {
    pub key: K,
    pub at: Rect,
    pub turn_deg: f64,
}

impl<K> Place<K> {
    /// True when the group turns the unit.
    pub fn is_turned(&self) -> bool {
        self.turn_deg != 0.0
    }
}

/// The result of [`arrange`]: the places of the units, and the keys of the
/// units that do not fit (their places are in the overflow row).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Arranged<K> {
    pub places: Vec<Place<K>>,
    pub overflow: Vec<K>,
}

/// Cap on hole inserts per row; when it is reached, the members left in the row overflow.
pub const MAX_ROW_TRIES: usize = 64;
/// Passes of the vertical settle loop (see the grid algorithm).
pub const MAX_SETTLE_PASSES: usize = 4;
/// Cap on rows (empty rows included) per flow; the members left after it overflow.
pub const MAX_ROWS: usize = 1024;

/// The smallest row height and the smallest step down past an empty row, mm.
const MIN_STEP: f64 = 1e-3;

/// The grid the settle loop compares plans on, mm.
const SNAP_MM: f64 = 1e-6;

fn snapped(v: f64) -> i64 {
    (v / SNAP_MM).round() as i64
}

/// Members in group order. Obstacles are already filtered by the caller
/// (empty when around_others is off). Deterministic.
///
/// The places come in group order, the overflow row's places last.
pub fn arrange<K: Copy + Ord>(
    settings: &AutoArrange,
    members: &[Member<K>],
    obstacles: &[Rect],
) -> Arranged<K> {
    let frame = settings.frame;
    let spacing = settings.spacing_mm;
    let mut arranged = match settings.layout {
        Layout::Pack => pack_layout(frame, spacing, settings.allow_turning, members, obstacles),
        Layout::Grid => grid_layout(
            frame,
            spacing,
            settings.across,
            settings.down,
            members,
            obstacles,
        ),
    };
    let left: Vec<Member<K>> = arranged
        .overflow
        .iter()
        .filter_map(|k| members.iter().find(|m| m.key == *k).copied())
        .collect();
    arranged.places.extend(overflow_row(frame, spacing, &left));
    arranged
}

/// The keys of `members` that are in `keys`, in group order.
fn in_group_order<K: Copy + Ord>(members: &[Member<K>], keys: &BTreeSet<K>) -> Vec<K> {
    members
        .iter()
        .filter(|m| keys.contains(&m.key))
        .map(|m| m.key)
        .collect()
}

/// Pack tight: [`pack`] with the frame as the area. A member may turn when
/// `allow_turning` is on and it has a `turned_size`. Places in group order,
/// without the overflow row.
pub fn pack_layout<K: Copy + Ord>(
    frame: Rect,
    spacing: f64,
    allow_turning: bool,
    members: &[Member<K>],
    obstacles: &[Rect],
) -> Arranged<K> {
    let items: Vec<PackItem<K>> = members
        .iter()
        .map(|m| PackItem {
            key: m.key,
            bounds: Rect::from_origin_size(frame.origin(), m.size),
            turned: m.turned_size.filter(|_| allow_turning).map(Size::to_vec2),
        })
        .collect();
    let packing = pack(&items, obstacles, frame, spacing);
    let placed: BTreeMap<K, _> = packing.placed.iter().map(|p| (p.key, *p)).collect();
    let places = members
        .iter()
        .filter_map(|m| {
            let p = placed.get(&m.key)?;
            let size = match (p.turned, m.turned_size) {
                (true, Some(t)) => t,
                _ => m.size,
            };
            Some(Place {
                key: m.key,
                at: Rect::from_origin_size(frame.origin() + p.delta, size),
                turn_deg: if p.turned { AUTO_TURN_DEG } else { 0.0 },
            })
        })
        .collect();
    let left: BTreeSet<K> = packing.did_not_fit.iter().copied().collect();
    Arranged {
        places,
        overflow: in_group_order(members, &left),
    }
}

/// The overflow units in one row under the frame: x from frame.x0,
/// top at frame.y1 + spacing, spacing apart, top-aligned, unturned,
/// obstacles ignored. Appended to `places` by `arrange`.
pub fn overflow_row<K: Copy>(frame: Rect, spacing: f64, members: &[Member<K>]) -> Vec<Place<K>> {
    let top = frame.y1 + spacing;
    let mut x = frame.x0;
    members
        .iter()
        .map(|m| {
            let at = Rect::from_origin_size((x, top), m.size);
            x += m.size.width + spacing;
            Place {
                key: m.key,
                at,
                turn_deg: 0.0,
            }
        })
        .collect()
}

/// True when box `b` overlaps or touches obstacle `o`, or comes closer
/// than `spacing` (separation = max of the gaps on x and y; too close when
/// separation < spacing - GAP_EPS, or separation <= GAP_EPS).
pub fn too_close(b: Rect, o: Rect, spacing: f64) -> bool {
    let gap_x = (o.x0 - b.x1).max(b.x0 - o.x1);
    let gap_y = (o.y0 - b.y1).max(b.y0 - o.y1);
    let separation = gap_x.max(gap_y);
    separation < spacing - GAP_EPS || separation <= GAP_EPS
}

/// Where the rows of a flow start and how far apart they are.
#[derive(Debug, Clone, Copy)]
struct Plan {
    top: f64,
    gap: f64,
}

/// One place in a row: a member (its index in the members), or a hole as
/// wide and tall as the member it was made for.
#[derive(Debug, Clone, Copy)]
enum Slot {
    Member(usize),
    Hole { w: f64, h: f64 },
}

/// A row as [`take_row`] returns it. No places means the head member fits
/// nowhere on this line; `blockers` are then what blocked it.
#[derive(Debug, Clone)]
struct Row {
    places: Vec<(usize, Rect)>,
    top: f64,
    bottom: f64,
    gap: f64,
    blockers: Vec<Rect>,
}

/// The fixed inputs of one Grid run.
struct Grid<'a, K> {
    frame: Rect,
    spacing: f64,
    across: Across,
    down: Down,
    members: &'a [Member<K>],
    obstacles: &'a [Rect],
}

impl<K> Grid<'_, K> {
    fn width(&self, i: usize) -> f64 {
        self.members[i].size.width
    }

    fn height(&self, i: usize) -> f64 {
        self.members[i].size.height
    }

    fn slot_size(&self, slot: Slot) -> (f64, f64) {
        match slot {
            Slot::Member(i) => (self.width(i), self.height(i)),
            Slot::Hole { w, h } => (w, h),
        }
    }

    /// The width of `slots` with the spacing between them.
    fn run_width(&self, slots: &[Slot]) -> f64 {
        let sum: f64 = slots.iter().map(|s| self.slot_size(*s).0).sum();
        sum + self.spacing * (slots.len().saturating_sub(1)) as f64
    }

    /// One row of members from the head of `queue`, at top `y`. A hole goes
    /// in before a member that would come too close to an obstacle, so the
    /// member moves to the next place in reading order; when that member is
    /// the one pinned to the line's right end (Right, the last slot of a
    /// Spread row), the line ends before the obstacle instead. Members that
    /// no longer fit go back to the queue's head. Members still in the row
    /// when [`MAX_ROW_TRIES`] is reached go to `capped`.
    fn take_row(
        &self,
        queue: &mut VecDeque<usize>,
        y: f64,
        prev_gap: Option<f64>,
        first: bool,
        capped: &mut Vec<usize>,
    ) -> Row {
        let f = self.frame;
        let s = self.spacing;
        let mut slots: Vec<Slot> = Vec::new();
        let mut sum = 0.0;
        while let Some(&i) = queue.front() {
            let w = self.width(i);
            if sum + w + s * slots.len() as f64 > f.width() + FRAME_FIT_MM {
                break;
            }
            sum += w;
            slots.push(Slot::Member(i));
            queue.pop_front();
        }
        let mut blockers = Vec::new();
        let mut last_h = MIN_STEP;
        // The right end of the line. It moves left, like text around a
        // picture on the right, when the member pinned to it comes too
        // close to an obstacle.
        let mut line_end = f.x1;
        for _ in 0..MAX_ROW_TRIES {
            let line = line_end - f.x0;
            let last = queue.is_empty();
            let member_count = slots
                .iter()
                .filter(|s| matches!(s, Slot::Member(_)))
                .count();
            let member_h = slots
                .iter()
                .filter_map(|s| match s {
                    Slot::Member(i) => Some(self.height(*i)),
                    Slot::Hole { .. } => None,
                })
                .fold(f64::NEG_INFINITY, f64::max);
            let h = if member_count > 0 {
                member_h
            } else {
                slots
                    .iter()
                    .map(|s| self.slot_size(*s).1)
                    .fold(f64::NEG_INFINITY, f64::max)
            }
            .max(MIN_STEP);
            last_h = h;
            let k = slots.len();
            let widths: f64 = slots.iter().map(|s| self.slot_size(*s).0).sum();
            let run = widths + s * k.saturating_sub(1) as f64;
            let fitting = (k >= 2).then(|| (line - widths) / (k - 1) as f64);
            let (gap, x0) = match self.across {
                Across::Left => (s, f.x0),
                Across::Centre => (s, f.x0 + (line - run) / 2.0),
                Across::Right => (s, line_end - run),
                Across::Spread => {
                    if last && !first {
                        let above = prev_gap.unwrap_or(s);
                        (fitting.map_or(above, |g| above.min(g)), f.x0)
                    } else if last && first && member_count == 1 {
                        (s, f.x0)
                    } else if let Some(g) = fitting {
                        (g, f.x0)
                    } else {
                        (s, f.x0)
                    }
                }
            };
            let mut x = x0;
            let mut boxes = Vec::with_capacity(k);
            for slot in &slots {
                let (w, hj) = self.slot_size(*slot);
                if let Slot::Member(i) = slot {
                    let yj = match self.down {
                        Down::Top | Down::Spread => y,
                        Down::Middle => y + (h - hj) / 2.0,
                        Down::Bottom => y + h - hj,
                    };
                    boxes.push(Some((*i, Rect::new(x, yj, x + w, yj + hj))));
                } else {
                    boxes.push(None);
                }
                x += w + gap;
            }
            let hit = boxes.iter().enumerate().find_map(|(j, b)| {
                let (_, r) = (*b)?;
                let near: Vec<Rect> = self
                    .obstacles
                    .iter()
                    .filter(|o| too_close(r, **o, s))
                    .copied()
                    .collect();
                (!near.is_empty()).then_some((j, near))
            });
            let Some((j, near)) = hit else {
                return Row {
                    places: boxes.into_iter().flatten().collect(),
                    top: y,
                    bottom: y + h,
                    gap,
                    blockers: Vec::new(),
                };
            };
            let pinned = matches!(self.across, Across::Right | Across::Spread)
                && j + 1 == k
                && boxes[j].is_some_and(|(_, r)| (r.x1 - line_end).abs() <= GAP_EPS);
            if pinned {
                // The member at the line's right end cannot move right: the
                // line ends `spacing` before the obstacle instead. Too close
                // means less than the spacing away on x, so this always
                // shortens the line.
                let left = near.iter().map(|o| o.x0).fold(f64::INFINITY, f64::min);
                line_end = left - s;
            } else {
                // Before j, so reading order holds: the member moves to the
                // next place. In a run pinned to the right edge the hole
                // first moves the members before j left; once the run is too
                // wide and the last member goes to the next row, the run
                // moves right and j lands past the obstacle.
                let (w, hj) = self.slot_size(slots[j]);
                slots.insert(j, Slot::Hole { w, h: hj });
            }
            blockers = near;
            while self.run_width(&slots) > line_end - f.x0 + FRAME_FIT_MM {
                let Some(pos) = slots.iter().rposition(|s| matches!(s, Slot::Member(_))) else {
                    break;
                };
                if let Slot::Member(i) = slots[pos] {
                    queue.push_front(i);
                }
                slots.truncate(pos);
                while matches!(slots.last(), Some(Slot::Hole { .. })) {
                    slots.pop();
                }
            }
            if !slots.iter().any(|s| matches!(s, Slot::Member(_))) {
                let head_h = queue.front().map_or(MIN_STEP, |&i| self.height(i));
                return Row {
                    places: Vec::new(),
                    top: y,
                    bottom: y + head_h.max(MIN_STEP),
                    gap,
                    blockers,
                };
            }
        }
        capped.extend(slots.iter().filter_map(|s| match s {
            Slot::Member(i) => Some(*i),
            Slot::Hole { .. } => None,
        }));
        Row {
            places: Vec::new(),
            top: y,
            bottom: y + last_h,
            gap: s,
            blockers,
        }
    }

    /// The rows of `queue` from `plan`, and the members left over (the
    /// rest after the first row that does not fit, and those a row cap
    /// gave up on).
    fn flow(&self, queue: &[usize], plan: Plan) -> (Vec<Row>, Vec<usize>) {
        let f = self.frame;
        let mut queue: VecDeque<usize> = queue.iter().copied().collect();
        let mut y = plan.top;
        let mut prev_gap = None;
        let mut rows: Vec<Row> = Vec::new();
        let mut tail = Vec::new();
        let mut made = 0;
        while !queue.is_empty() && made < MAX_ROWS {
            made += 1;
            let row = self.take_row(&mut queue, y, prev_gap, rows.is_empty(), &mut tail);
            if row.bottom > f.y1 + FRAME_FIT_MM {
                tail.extend(row.places.iter().map(|(i, _)| *i));
                break;
            }
            if row.places.is_empty() {
                let below = row
                    .blockers
                    .iter()
                    .map(|o| o.y1 + self.spacing)
                    .fold(f64::NEG_INFINITY, f64::max);
                y = (y + MIN_STEP).max(below);
                continue;
            }
            y = row.bottom + plan.gap;
            prev_gap = Some(row.gap);
            rows.push(row);
        }
        tail.extend(queue);
        (rows, tail)
    }

    /// Where the block of `rows` should start, and the gap between rows.
    fn vertical(&self, rows: &[Row]) -> Plan {
        let f = self.frame;
        let s = self.spacing;
        let n = rows.len();
        if n == 0 {
            return Plan { top: f.y0, gap: s };
        }
        let height: f64 = rows.iter().map(|r| r.bottom - r.top).sum::<f64>() + s * (n - 1) as f64;
        let free = (f.height() - height).max(0.0);
        match self.down {
            Down::Top => Plan { top: f.y0, gap: s },
            Down::Middle => Plan {
                top: f.y0 + free / 2.0,
                gap: s,
            },
            Down::Bottom => Plan {
                top: f.y0 + free,
                gap: s,
            },
            Down::Spread if n >= 2 => Plan {
                top: f.y0,
                gap: s + free / (n - 1) as f64,
            },
            Down::Spread => Plan { top: f.y0, gap: s },
        }
    }
}

/// Grid: rows like text, aligned by `across` and `down`, skipping places
/// that come too close to an obstacle. Never turns a member. Places in
/// group order, without the overflow row.
pub fn grid_layout<K: Copy + Ord>(
    frame: Rect,
    spacing: f64,
    across: Across,
    down: Down,
    members: &[Member<K>],
    obstacles: &[Rect],
) -> Arranged<K> {
    let grid = Grid {
        frame,
        spacing,
        across,
        down,
        members,
        obstacles,
    };
    let (wide, queue): (Vec<usize>, Vec<usize>) =
        (0..members.len()).partition(|&i| members[i].size.width > frame.width() + FRAME_FIT_MM);
    let top = Plan {
        top: frame.y0,
        gap: spacing,
    };
    let mut plan = top;
    let mut settled = None;
    for _ in 0..MAX_SETTLE_PASSES {
        let (rows, tail) = grid.flow(&queue, plan);
        let want = grid.vertical(&rows);
        if snapped(want.top) == snapped(plan.top) && snapped(want.gap) == snapped(plan.gap) {
            settled = Some((rows, tail));
            break;
        }
        plan = want;
    }
    let (rows, tail) = settled.unwrap_or_else(|| grid.flow(&queue, top));
    let mut placed: Vec<(usize, Rect)> = rows.into_iter().flat_map(|r| r.places).collect();
    placed.sort_by_key(|(i, _)| *i);
    let mut left: Vec<usize> = wide.into_iter().chain(tail).collect();
    left.sort_unstable();
    Arranged {
        places: placed
            .into_iter()
            .map(|(i, at)| Place {
                key: members[i].key,
                at,
                turn_deg: 0.0,
            })
            .collect(),
        overflow: left.into_iter().map(|i| members[i].key).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const F: Rect = Rect::new(0.0, 0.0, 100.0, 100.0);

    fn m(k: u32, w: f64, h: f64) -> Member<u32> {
        Member {
            key: k,
            size: Size::new(w, h),
            turned_size: Some(Size::new(h, w)),
        }
    }

    fn many(n: u32) -> Vec<Member<u32>> {
        (0..n).map(|k| m(k, 20.0, 10.0)).collect()
    }

    fn xy(a: &Arranged<u32>, k: u32) -> (f64, f64) {
        let p = a
            .places
            .iter()
            .find(|p| p.key == k)
            .unwrap_or_else(|| panic!("no place for {k}: {a:?}"));
        (p.at.x0, p.at.y0)
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn assert_at(a: &Arranged<u32>, k: u32, x: f64, y: f64) {
        let (px, py) = xy(a, k);
        assert!(
            close(px, x) && close(py, y),
            "member {k} at ({px}, {py}), expected ({x}, {y}): {a:?}"
        );
    }

    fn grid(
        frame: Rect,
        across: Across,
        down: Down,
        members: &[Member<u32>],
        obstacles: &[Rect],
    ) -> Arranged<u32> {
        let settings = AutoArrange {
            layout: Layout::Grid,
            across,
            down,
            ..AutoArrange::new(frame)
        };
        arrange(&settings, members, obstacles)
    }

    fn inside(b: Rect, f: Rect) -> bool {
        b.x0 >= f.x0 - 1e-9 && b.y0 >= f.y0 - 1e-9 && b.x1 <= f.x1 + 1e-9 && b.y1 <= f.y1 + 1e-9
    }

    /// Every place is inside the frame and keeps the spacing from every obstacle.
    fn assert_clear(a: &Arranged<u32>, f: Rect, obstacles: &[Rect], spacing: f64) {
        for p in &a.places {
            assert!(inside(p.at, f), "{p:?} outside {f:?}");
            for o in obstacles {
                assert!(!too_close(p.at, *o, spacing), "{p:?} too close to {o:?}");
            }
        }
    }

    fn separation(a: Rect, b: Rect) -> f64 {
        let gx = (b.x0 - a.x1).max(a.x0 - b.x1);
        let gy = (b.y0 - a.y1).max(a.y0 - b.y1);
        gx.max(gy)
    }

    #[test]
    fn grid_left_fills_rows_like_text() {
        let a = grid(F, Across::Left, Down::Top, &many(6), &[]);
        let want = [
            (0.0, 0.0),
            (25.0, 0.0),
            (50.0, 0.0),
            (75.0, 0.0),
            (0.0, 15.0),
            (25.0, 15.0),
        ];
        for (k, (x, y)) in want.into_iter().enumerate() {
            assert_at(&a, k as u32, x, y);
        }
        assert!(a.overflow.is_empty());
        assert!(a.places.iter().all(|p| !p.is_turned()));
    }

    #[test]
    fn grid_centre_and_right_place_the_run() {
        let c = grid(F, Across::Centre, Down::Top, &many(3), &[]);
        for (k, x) in [15.0, 40.0, 65.0].into_iter().enumerate() {
            assert_at(&c, k as u32, x, 0.0);
        }
        let r = grid(F, Across::Right, Down::Top, &many(3), &[]);
        for (k, x) in [30.0, 55.0, 80.0].into_iter().enumerate() {
            assert_at(&r, k as u32, x, 0.0);
        }
    }

    #[test]
    fn grid_spread_rows_reach_edge_to_edge_and_the_last_row_stays_like_text() {
        let a = grid(F, Across::Spread, Down::Top, &many(6), &[]);
        let g = 20.0 / 3.0;
        for (k, x) in [0.0, 20.0 + g, 40.0 + 2.0 * g, 80.0]
            .into_iter()
            .enumerate()
        {
            assert_at(&a, k as u32, x, 0.0);
        }
        assert_at(&a, 4, 0.0, 15.0);
        assert_at(&a, 5, 20.0 + g, 15.0);
    }

    #[test]
    fn grid_spread_single_row_spreads_unless_it_has_one_member() {
        let a = grid(F, Across::Spread, Down::Top, &many(3), &[]);
        for (k, x) in [0.0, 40.0, 80.0].into_iter().enumerate() {
            assert_at(&a, k as u32, x, 0.0);
        }
        let one = grid(F, Across::Spread, Down::Top, &many(1), &[]);
        assert_at(&one, 0, 0.0, 0.0);
    }

    #[test]
    fn grid_down_places_the_block() {
        for (down, y0, y1) in [
            (Down::Middle, 37.5, 52.5),
            (Down::Bottom, 75.0, 90.0),
            (Down::Spread, 0.0, 90.0),
        ] {
            let a = grid(F, Across::Left, down, &many(6), &[]);
            for k in 0..4 {
                assert!(close(xy(&a, k).1, y0), "{down:?} row 1: {a:?}");
            }
            for k in 4..6 {
                assert!(close(xy(&a, k).1, y1), "{down:?} row 2: {a:?}");
            }
        }
    }

    #[test]
    fn grid_members_line_up_inside_their_row() {
        let members = [m(0, 20.0, 10.0), m(1, 20.0, 20.0)];
        let b = grid(F, Across::Left, Down::Bottom, &members, &[]);
        assert!(
            close(xy(&b, 0).1, 90.0) && close(xy(&b, 1).1, 80.0),
            "{b:?}"
        );
        let mid = grid(F, Across::Left, Down::Middle, &members, &[]);
        assert!(
            close(xy(&mid, 0).1, 45.0) && close(xy(&mid, 1).1, 40.0),
            "{mid:?}"
        );
    }

    #[test]
    fn grid_skips_a_place_that_touches_an_obstacle() {
        let obstacle = [Rect::new(30.0, 0.0, 40.0, 10.0)];
        let a = grid(F, Across::Left, Down::Top, &many(6), &obstacle);
        let want = [
            (0.0, 0.0),
            (50.0, 0.0),
            (75.0, 0.0),
            (0.0, 15.0),
            (25.0, 15.0),
            (50.0, 15.0),
        ];
        for (k, (x, y)) in want.into_iter().enumerate() {
            assert_at(&a, k as u32, x, y);
        }
        assert!(a.overflow.is_empty());
    }

    #[test]
    fn a_foreign_object_in_a_cells_area_that_the_member_does_not_touch_keeps_the_cell() {
        let members = [m(0, 20.0, 40.0), m(1, 20.0, 10.0)];
        let obstacle = [Rect::new(30.0, 20.0, 40.0, 30.0)];
        let a = grid(F, Across::Left, Down::Top, &members, &obstacle);
        assert_at(&a, 0, 0.0, 0.0);
        assert_at(&a, 1, 25.0, 0.0);
    }

    #[test]
    fn grid_at_spacing_zero_skips_a_place_that_only_touches() {
        let settings = AutoArrange {
            layout: Layout::Grid,
            spacing_mm: 0.0,
            ..AutoArrange::new(F)
        };
        let obstacle = [Rect::new(25.0, 10.0, 35.0, 15.0)];
        let a = arrange(&settings, &many(3), &obstacle);
        assert_at(&a, 0, 0.0, 0.0);
        assert_at(&a, 1, 40.0, 0.0);
        assert_at(&a, 2, 60.0, 0.0);
    }

    #[test]
    fn grid_centre_moves_a_member_off_an_obstacle() {
        // Hole before b: run a, hole, b, c is 95 wide, centred from 2.5.
        let obstacle = [Rect::new(40.0, 0.0, 45.0, 10.0)];
        let a = grid(F, Across::Centre, Down::Top, &many(3), &obstacle);
        assert_at(&a, 0, 2.5, 0.0);
        assert_at(&a, 1, 52.5, 0.0);
        assert_at(&a, 2, 77.5, 0.0);
        assert!(a.overflow.is_empty());
        assert_clear(&a, F, &obstacle, 5.0);
    }

    #[test]
    fn grid_right_keeps_reading_order_past_an_obstacle() {
        // Run 30..100; a at 30 is too close. Hole before a: a stays at 30
        // (the run is pinned right). Another hole: too wide, so c goes to
        // the next row and a lands at 55, after the obstacle.
        let obstacle = [Rect::new(28.0, 0.0, 32.0, 10.0)];
        let a = grid(F, Across::Right, Down::Top, &many(3), &obstacle);
        assert_at(&a, 0, 55.0, 0.0);
        assert_at(&a, 1, 80.0, 0.0);
        assert_at(&a, 2, 80.0, 15.0);
        assert!(a.overflow.is_empty());
        assert_clear(&a, F, &obstacle, 5.0);
    }

    #[test]
    fn grid_right_ends_the_line_before_an_obstacle_at_the_right_edge() {
        // c at 80..100 is pinned to the right end and too close: the line
        // ends at 90 - 5 = 85 and the run 70 wide starts at 15.
        let obstacle = [Rect::new(90.0, 0.0, 95.0, 10.0)];
        let a = grid(F, Across::Right, Down::Top, &many(3), &obstacle);
        assert_at(&a, 0, 15.0, 0.0);
        assert_at(&a, 1, 40.0, 0.0);
        assert_at(&a, 2, 65.0, 0.0);
        assert!(a.overflow.is_empty());
        assert_clear(&a, F, &obstacle, 5.0);
    }

    #[test]
    fn grid_spread_ends_the_line_before_an_obstacle_at_the_right_edge() {
        // The last slot 80..100 is too close: the line ends at 85 - 5 = 80
        // and the row spreads over 0..80 with gaps of 10.
        let obstacle = [Rect::new(85.0, 0.0, 90.0, 10.0)];
        let a = grid(F, Across::Spread, Down::Top, &many(3), &obstacle);
        assert_at(&a, 0, 0.0, 0.0);
        assert_at(&a, 1, 30.0, 0.0);
        assert_at(&a, 2, 60.0, 0.0);
        assert!(a.overflow.is_empty());
        assert_clear(&a, F, &obstacle, 5.0);
    }

    #[test]
    fn grid_right_jumps_when_nothing_fits_the_shortened_line() {
        // The obstacle spans the whole first line: the line would end at
        // -5, no member fits, and the row starts 5 below the obstacle.
        let obstacle = [Rect::new(0.0, 0.0, 100.0, 20.0)];
        let a = grid(F, Across::Right, Down::Top, &many(1), &obstacle);
        assert_at(&a, 0, 80.0, 25.0);
    }

    #[test]
    fn grid_places_many_members_around_many_obstacles() {
        // A regression to spinning on rows or tries would not end (nextest stops the
        // test), so there is no clock here.
        let frame = Rect::new(0.0, 0.0, 300.0, 300.0);
        let mut seed = 12_345_u64;
        let mut next = move || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as f64 / (1u64 << 31) as f64
        };
        let members: Vec<Member<u32>> = (0..200)
            .map(|k| m(k, 5.0 + 25.0 * next(), 5.0 + 15.0 * next()))
            .collect();
        let obstacles: Vec<Rect> = (0..200)
            .map(|_| Rect::from_origin_size((300.0 * next(), 300.0 * next()), (2.0, 2.0)))
            .collect();
        for across in [Across::Left, Across::Centre, Across::Right, Across::Spread] {
            for down in [Down::Top, Down::Middle, Down::Bottom, Down::Spread] {
                let a = grid(frame, across, down, &members, &obstacles);
                assert_eq!(a.places.len(), members.len());
                assert!(a.overflow.len() < members.len(), "{across:?} {down:?}");
                assert_clear(
                    &Arranged {
                        places: a
                            .places
                            .iter()
                            .filter(|p| !a.overflow.contains(&p.key))
                            .copied()
                            .collect(),
                        overflow: Vec::new(),
                    },
                    frame,
                    &obstacles,
                    5.0,
                );
            }
        }
    }

    #[test]
    fn an_empty_row_jumps_below_what_blocked_it() {
        let obstacle = [Rect::new(0.0, 0.0, 100.0, 20.0)];
        let a = grid(F, Across::Left, Down::Top, &many(1), &obstacle);
        assert_at(&a, 0, 0.0, 25.0);
    }

    #[test]
    fn grid_never_spins_on_rows() {
        let obstacles: Vec<Rect> = (0..10)
            .flat_map(|i| {
                (0..10).map(move |j| {
                    Rect::from_origin_size((i as f64 * 10.0, j as f64 * 10.0), (2.0, 2.0))
                })
            })
            .collect();
        for down in [Down::Top, Down::Middle, Down::Bottom, Down::Spread] {
            for across in [Across::Left, Across::Centre, Across::Right, Across::Spread] {
                let a = grid(F, across, down, &many(6), &obstacles);
                assert_eq!(a.overflow, vec![0, 1, 2, 3, 4, 5], "{across:?} {down:?}");
                assert!(
                    a.places.iter().all(|p| p.at.y0 >= F.y1),
                    "only the overflow row: {a:?}"
                );
            }
        }
    }

    #[test]
    fn grid_puts_a_member_wider_than_the_frame_in_overflow() {
        let mut members = many(3);
        members.insert(1, m(9, 120.0, 10.0));
        let a = grid(F, Across::Left, Down::Top, &members, &[]);
        assert_eq!(a.overflow, vec![9]);
        assert_at(&a, 0, 0.0, 0.0);
        assert_at(&a, 1, 25.0, 0.0);
        assert_at(&a, 2, 50.0, 0.0);
        assert_at(&a, 9, 0.0, 105.0);
    }

    #[test]
    fn grid_overflows_everything_after_the_first_row_that_does_not_fit() {
        let frame = Rect::new(0.0, 0.0, 100.0, 20.0);
        let a = grid(frame, Across::Left, Down::Top, &many(6), &[]);
        assert_eq!(a.overflow, vec![4, 5]);
        assert_at(&a, 4, 0.0, 25.0);
        assert_at(&a, 5, 25.0, 25.0);
        // In group order, the overflow row last.
        let keys: Vec<u32> = a.places.iter().map(|p| p.key).collect();
        assert_eq!(keys, vec![0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn grid_never_turns() {
        let frame = Rect::new(0.0, 0.0, 30.0, 100.0);
        let settings = AutoArrange {
            layout: Layout::Grid,
            allow_turning: true,
            ..AutoArrange::new(frame)
        };
        let a = arrange(&settings, &[m(0, 40.0, 10.0)], &[]);
        assert_eq!(a.overflow, vec![0]);
        assert!(a.places.iter().all(|p| !p.is_turned()));
    }

    #[test]
    fn pack_fills_the_frame_and_turns_when_allowed() {
        let frame = Rect::new(0.0, 0.0, 15.0, 40.0);
        let on = AutoArrange::new(frame);
        let a = arrange(&on, &[m(0, 30.0, 10.0)], &[]);
        assert!(a.overflow.is_empty(), "{a:?}");
        let p = a.places[0];
        assert!(p.is_turned());
        assert!(
            close(p.at.width(), 10.0) && close(p.at.height(), 30.0),
            "{p:?}"
        );
        assert!(inside(p.at, frame));
        let off = AutoArrange {
            allow_turning: false,
            ..AutoArrange::new(frame)
        };
        let b = arrange(&off, &[m(0, 30.0, 10.0)], &[]);
        assert_eq!(b.overflow, vec![0]);
        assert!(!b.places[0].is_turned());
    }

    #[test]
    fn pack_keeps_the_spacing_from_obstacles() {
        let obstacle = Rect::new(40.0, 0.0, 60.0, 100.0);
        let a = arrange(&AutoArrange::new(F), &many(6), &[obstacle]);
        assert!(!a.places.is_empty());
        for p in a.places.iter().filter(|p| !a.overflow.contains(&p.key)) {
            assert!(separation(p.at, obstacle) >= 5.0 - 1e-6, "{p:?}");
            assert!(inside(p.at, F), "{p:?}");
        }
    }

    #[test]
    fn the_same_input_gives_the_same_places() {
        let members = [
            m(0, 20.0, 10.0),
            m(1, 35.0, 12.0),
            m(2, 8.0, 30.0),
            m(3, 50.0, 5.0),
            m(4, 20.0, 10.0),
        ];
        let obstacles = [Rect::new(30.0, 20.0, 45.0, 40.0)];
        for layout in [Layout::Pack, Layout::Grid] {
            let settings = AutoArrange {
                layout,
                across: Across::Spread,
                down: Down::Middle,
                ..AutoArrange::new(F)
            };
            assert_eq!(
                arrange(&settings, &members, &obstacles),
                arrange(&settings, &members, &obstacles)
            );
        }
    }

    #[test]
    fn too_close_reads_the_spacing() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(15.0, 0.0, 20.0, 10.0);
        assert!(!too_close(a, b, 5.0));
        assert!(too_close(a, b, 5.1));
        assert!(too_close(a, Rect::new(10.0, 0.0, 20.0, 10.0), 0.0));
        assert!(too_close(a, Rect::new(5.0, 5.0, 20.0, 20.0), 0.0));
    }

    #[test]
    fn the_settle_loop_always_ends() {
        // At the top of the Middle block (y 45) the obstacle pushes the last
        // member into a second row; the two-row block starts at 37.5, where
        // the obstacle is out of reach and one row is enough again. The
        // loop gives up and falls back to Top.
        let obstacle = [Rect::new(60.0, 53.0, 65.0, 58.0)];
        let a = grid(F, Across::Left, Down::Middle, &many(4), &obstacle);
        assert!(a.overflow.is_empty(), "{a:?}");
        assert_clear(&a, F, &obstacle, 5.0);
        for k in 0..4 {
            assert!(close(xy(&a, k).1, 0.0), "{a:?}");
        }
    }
}
