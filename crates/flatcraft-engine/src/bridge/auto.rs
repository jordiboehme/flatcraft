//! Auto bridges: where bridges go to hold every island.
//!
//! The islands of the chosen objects ([`super::islands`]) are joined one
//! by one to what is held already, starting from the main component (the
//! sheet, or the largest piece), the largest island first. So a ring in a
//! ring is held through its neighbour, and everything ends up joined to
//! the main component. Each bridge is a straight line from an island
//! across the waste to a held component, at most [`MAX_LENGTH_MM`] long,
//! running [`INTO_MM`] into the kept material at each end.
//!
//! The candidates of an island are worked out once and tried shortest
//! first. A candidate is checked lazily, and only once: its ends lie in
//! the two components, its band meets no third component, and
//! [`span::spans`] finds exactly one used span on it.

use std::collections::BTreeMap;

use flatcraft_core::document::ObjectId;
use kurbo::Rect;
use serde::{Deserialize, Serialize};

use super::islands;
use super::span::{self, Near, Owner, Shape, Waste};
use crate::cutgeom::{Contour, objects_cut_geometry};
use crate::job::{JobInput, JobObject};

/// The longest bridge Auto bridges places, both ends included, mm.
pub const MAX_LENGTH_MM: f64 = 50.0;
/// How far a bridge runs into the kept material at each end, mm.
pub const INTO_MM: f64 = 1.0;
/// The most points tried on the edge of one island.
const MAX_SAMPLES: usize = 400;
/// The lines through an island that Horizontal and Vertical try, as parts
/// of its height (width): its middle half.
const LINES: [f64; 5] = [0.25, 0.375, 0.5, 0.625, 0.75];
/// The cell of the grid of component edges, mm.
const CELL_MM: f64 = 5.0;
/// An edge over more cells than this is not put into the grid.
const MAX_CELLS: i64 = 4096;
/// How far inside the sides of a bridge its end corners are tested, mm:
/// a corner on the edge of a component counts as inside.
const EDGE_SLACK_MM: f64 = 0.01;

type P = [f64; 2];

/// Which way the bridges of Auto bridges run.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// The shortest way across the waste (default).
    #[default]
    Shortest,
    /// Across, along x, through the middle half of each island.
    Horizontal,
    /// Down, along y, through the middle half of each island.
    Vertical,
}

/// How Auto bridges places its bridges.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    pub width_mm: f64,
    pub direction: Direction,
    /// 1 or 2 bridges per island.
    pub per_island: u8,
    /// Separate pieces count as islands too, all but the largest.
    pub join_pieces: bool,
}

/// One bridge Auto bridges places: a straight line on the mat, mm.
#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    pub points_mm: [[f64; 2]; 2],
    /// The island it holds, as an index into the islands found.
    pub island: usize,
}

/// An island no bridge reaches.
#[derive(Debug, Clone, PartialEq)]
pub struct Unreached {
    pub object: ObjectId,
    /// The centre of its box, mat mm.
    pub at_mm: [f64; 2],
    /// Its outline, read with the non-zero rule.
    pub outline: Vec<Contour>,
}

/// What Auto bridges does.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    /// The new bridges, in the order they are placed.
    pub bridges: Vec<Planned>,
    /// How many islands it found.
    pub islands: usize,
    pub unreached: Vec<Unreached>,
    /// The bridges Auto bridges made before that the new ones replace.
    pub replaced: Vec<ObjectId>,
    /// How many islands got one bridge where two were asked.
    pub one_only: usize,
}

/// Where Auto bridges puts bridges to hold the islands of the objects
/// `ids` of `input`, with the settings `s`. With `replace`, the bridges it
/// made before whose hosts lie in `ids` are left out of the cut and listed
/// as replaced. Reads `input` only: the same input gives the same bridges
/// in the same order.
pub fn plan(input: &JobInput, ids: &[ObjectId], s: &Settings, replace: bool) -> Plan {
    let prepared = prepare(input, ids, s.join_pieces, replace);
    place(&prepared, ids, s)
}

/// What every [`place`] on one input reads: the cut (without the bridges
/// that are replaced), its waste and kept components, their edges, and
/// the islands of the objects it was prepared for.
pub(crate) struct Prepared {
    replaced: Vec<ObjectId>,
    waste: Waste,
    near: Near,
    edges: Edges,
    found: islands::Found,
}

/// Works out once what [`place`] reads, for the islands of the objects
/// `ids` (see [`plan`]). The heavy part of Auto bridges: the waste of the
/// whole cut and its kept components.
pub(crate) fn prepare(
    input: &JobInput,
    ids: &[ObjectId],
    join_pieces: bool,
    replace: bool,
) -> Prepared {
    #[cfg(test)]
    tests::PREPARED.with(|n| n.set(n.get() + 1));
    let replaced: Vec<ObjectId> = if replace {
        input
            .objects
            .iter()
            .filter(|o| {
                o.bridge
                    .as_ref()
                    .is_some_and(|b| b.auto && b.hosts.iter().any(|h| ids.contains(h)))
            })
            .map(|o| o.id)
            .collect()
    } else {
        Vec::new()
    };
    // The cut without the bridges that go.
    let without: Option<Vec<JobObject>> = (!replaced.is_empty()).then(|| {
        input
            .objects
            .iter()
            .filter(|o| !replaced.contains(&o.id))
            .cloned()
            .collect()
    });
    let objects = without.as_deref().unwrap_or(&input.objects);
    let geometry = match &without {
        None => input.cut_geometry(),
        Some(objects) => {
            let knife = input.knife();
            objects_cut_geometry(
                objects,
                knife.tolerance_mm,
                knife.min_width_mm,
                input.seed_geometry().as_ref(),
            )
        }
    };
    let waste = Waste::of(objects, &geometry);
    let near = waste.near(waste.sheet);
    let found = islands::find_in(objects, &waste, &near, ids, join_pieces);
    let edges = Edges::of(&near.kept);
    Prepared {
        replaced,
        waste,
        near,
        edges,
        found,
    }
}

/// [`plan`] on what [`prepare`] worked out, for the islands of the objects
/// `ids` among those it was prepared for. The islands are numbered among
/// these.
pub(crate) fn place(prepared: &Prepared, ids: &[ObjectId], s: &Settings) -> Plan {
    let Prepared {
        replaced,
        waste,
        near,
        edges,
        found,
    } = prepared;
    let islands: Vec<&(islands::Island, usize)> = found
        .islands
        .iter()
        .filter(|(i, _)| ids.contains(&i.object))
        .collect();
    let mut out = Plan {
        islands: islands.len(),
        replaced: replaced.clone(),
        ..Plan::default()
    };
    if islands.is_empty() {
        return out;
    }
    let kept = &near.kept;
    let n = islands.len();
    let mut is_island = vec![false; kept.len()];
    for (_, k) in &found.islands {
        is_island[*k] = true;
    }
    // The object of a piece component, when it is a piece of one of `ids`
    // that is no island.
    let anchor = |k: usize| match near.comps[k].0 {
        Owner::Piece(id) if !is_island[k] && ids.contains(&id) => Some(id),
        _ => None,
    };
    // Joined to the main component: from the start the main component,
    // and without a sheet the pieces of the chosen objects that are no
    // islands (a ring holds its dot).
    let mut held: Vec<bool> = (0..kept.len())
        .map(|k| Some(k) == found.main || (!found.has_sheet && anchor(k).is_some()))
        .collect();
    // With a sheet, an inner piece may still join the other pieces of its
    // own object: joined to object X's pieces, not to the sheet.
    let mut local: Vec<Option<ObjectId>> = (0..kept.len()).map(anchor).collect();
    // The object whose pieces an island may join: an inner piece's own.
    let piece_of: Vec<Option<ObjectId>> = islands
        .iter()
        .map(|(i, ci)| matches!(near.comps[*ci].0, Owner::Piece(_)).then_some(i.object))
        .collect();
    let reaches = |held: &[bool], local: &[Option<ObjectId>], k: usize, t: usize| {
        held[t] || (piece_of[k].is_some() && local[t] == piece_of[k])
    };
    let w = s.width_mm;
    let cands: Vec<Vec<Cand>> = islands
        .iter()
        .map(|(_, ci)| {
            let mut c = match s.direction {
                Direction::Shortest => shortest(*ci, kept, edges, w),
                Direction::Horizontal => along(*ci, kept, near.comps[*ci].1, edges, w, false),
                Direction::Vertical => along(*ci, kept, near.comps[*ci].1, edges, w, true),
            };
            c.sort_by(|a, b| a.len.total_cmp(&b.len));
            c
        })
        .collect();
    let mut checked: Vec<Vec<Option<bool>>> = cands.iter().map(|c| vec![None; c.len()]).collect();
    let mut valid = |k: usize, j: usize| -> bool {
        *checked[k][j]
            .get_or_insert_with(|| is_valid(&cands[k][j], islands[k].1, kept, edges, waste, w))
    };
    let areas: Vec<f64> = islands.iter().map(|(i, _)| span::area(&i.area)).collect();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| {
        let (ba, bb) = (islands[a].0.box_, islands[b].0.box_);
        areas[b]
            .total_cmp(&areas[a])
            .then(ba.y0.total_cmp(&bb.y0))
            .then(ba.x0.total_cmp(&bb.x0))
    });
    // Grow from what is held: the largest island that reaches it, by its
    // shortest good crossing.
    let mut done = vec![false; n];
    let mut joined: Vec<(usize, usize)> = Vec::new();
    loop {
        let mut pick = None;
        'islands: for &k in &order {
            if done[k] {
                continue;
            }
            for (j, c) in cands[k].iter().enumerate() {
                if reaches(&held, &local, k, c.target) && valid(k, j) {
                    pick = Some((k, j));
                    break 'islands;
                }
            }
        }
        let Some((k, j)) = pick else {
            break;
        };
        done[k] = true;
        let (t, ci) = (cands[k][j].target, islands[k].1);
        if held[t] {
            held[ci] = true;
        } else {
            local[ci] = piece_of[k];
        }
        joined.push((k, j));
        out.bridges.push(Planned {
            points_mm: [cands[k][j].a, cands[k][j].b],
            island: k,
        });
    }
    // The second bridge of each island leaves at least 90 degrees away
    // from its first.
    if s.per_island >= 2 {
        for &(k, j) in &joined {
            let first = cands[k][j].dir;
            let second = (0..cands[k].len()).find(|&i| {
                let c = &cands[k][i];
                reaches(&held, &local, k, c.target) && dot(c.dir, first) <= 1e-9 && valid(k, i)
            });
            match second {
                Some(i) => out.bridges.push(Planned {
                    points_mm: [cands[k][i].a, cands[k][i].b],
                    island: k,
                }),
                None => out.one_only += 1,
            }
        }
    }
    out.unreached = islands
        .iter()
        .enumerate()
        .filter(|(k, _)| !done[*k])
        .map(|(_, (i, _))| {
            let c = i.box_.center();
            Unreached {
                object: i.object,
                at_mm: [c.x, c.y],
                outline: i.area.clone(),
            }
        })
        .collect();
    out
}

/// A straight crossing from an island to another component.
#[derive(Debug, Clone)]
struct Cand {
    /// Its start, [`INTO_MM`] inside the island.
    a: P,
    /// Its end, [`INTO_MM`] inside the component it reaches.
    b: P,
    /// From `a` to `b`, a unit vector: the way it leaves the island.
    dir: P,
    /// From `a` to `b`, mm.
    len: f64,
    /// The component it reaches, an index into the kept components.
    target: usize,
}

/// The edges of the kept components in a grid, to find the edges near a
/// place without a scan of every edge.
struct Edges {
    /// Each edge: its component and its two points.
    segs: Vec<(usize, P, P)>,
    cells: BTreeMap<(i64, i64), Vec<usize>>,
    /// The edges over too many cells, near every place.
    huge: Vec<usize>,
}

impl Edges {
    fn of(kept: &[Shape]) -> Self {
        let mut out = Self {
            segs: Vec::new(),
            cells: BTreeMap::new(),
            huge: Vec::new(),
        };
        for (k, shape) in kept.iter().enumerate() {
            for c in shape {
                for i in 0..c.len() {
                    let (a, b) = (c[i], c[(i + 1) % c.len()]);
                    let e = out.segs.len();
                    out.segs.push((k, a, b));
                    let r = Rect::from_points((a[0], a[1]), (b[0], b[1]));
                    match cells_of(r) {
                        Some(cells) => {
                            for cell in cells {
                                out.cells.entry(cell).or_default().push(e);
                            }
                        }
                        None => out.huge.push(e),
                    }
                }
            }
        }
        out
    }

    /// The edges whose cells meet `r`, each once, in order, and the huge
    /// ones. All edges when `r` itself is huge.
    fn near(&self, r: Rect) -> Vec<usize> {
        let Some(cells) = cells_of(r) else {
            return (0..self.segs.len()).collect();
        };
        let mut out: Vec<usize> = cells
            .filter_map(|c| self.cells.get(&c))
            .flatten()
            .chain(&self.huge)
            .copied()
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// The grid cells `r` meets, `None` when they are more than [`MAX_CELLS`].
fn cells_of(r: Rect) -> Option<impl Iterator<Item = (i64, i64)>> {
    let c = |v: f64| (v / CELL_MM).floor() as i64;
    let (x0, y0, x1, y1) = (c(r.x0), c(r.y0), c(r.x1), c(r.y1));
    // Checked: the cell numbers of a huge coordinate saturate.
    let wide = x1.checked_sub(x0)?.checked_add(1)?;
    let high = y1.checked_sub(y0)?.checked_add(1)?;
    (wide.checked_mul(high)? <= MAX_CELLS)
        .then(|| (x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| (x, y))))
}

fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn at(p: P, dir: P, by: f64) -> P {
    [p[0] + dir[0] * by, p[1] + dir[1] * by]
}

/// The nearest point to `p` on the segment from `a` to `b`, and how far.
fn nearest(p: P, a: P, b: P) -> (f64, P) {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let q = [a[0] + dx * t, a[1] + dy * t];
    ((q[0] - p[0]).hypot(q[1] - p[1]), q)
}

/// True if `p` lies inside `shape` (even-odd over its contours).
fn inside(shape: &[Contour], p: P) -> bool {
    let mut odd = false;
    for c in shape {
        let n = c.len();
        for k in 0..n {
            let (a, b) = (c[k], c[(k + n - 1) % n]);
            if (a[1] > p[1]) != (b[1] > p[1]) {
                let x = a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                if p[0] < x {
                    odd = !odd;
                }
            }
        }
    }
    odd
}

/// True if both corners of the end of a bridge `w` wide at `end`,
/// running along `dir`, lie in `shape`. So the end that runs into a
/// component never hangs into the waste beside it.
fn end_inside(shape: &[Contour], end: P, dir: P, w: f64) -> bool {
    let n = [-dir[1], dir[0]];
    let half = (w / 2.0 - EDGE_SLACK_MM).max(0.0);
    inside(shape, at(end, n, half)) && inside(shape, at(end, n, -half))
}

/// The points tried on the edge of `shape`: every `step` mm along each of
/// its contours (holes too), at most [`MAX_SAMPLES`].
fn samples(shape: &[Contour], step: f64) -> Vec<P> {
    let length = |c: &Contour| -> f64 {
        (0..c.len())
            .map(|i| {
                let (a, b) = (c[i], c[(i + 1) % c.len()]);
                (b[0] - a[0]).hypot(b[1] - a[1])
            })
            .sum()
    };
    let total: f64 = shape.iter().map(length).sum();
    let step = step.max(total / MAX_SAMPLES as f64);
    let mut out = Vec::new();
    for c in shape {
        let mut next = 0.0;
        let mut start = 0.0;
        for i in 0..c.len() {
            let (a, b) = (c[i], c[(i + 1) % c.len()]);
            let l = (b[0] - a[0]).hypot(b[1] - a[1]);
            while l > 0.0 && next < start + l {
                let f = (next - start) / l;
                out.push([a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f]);
                next += step;
            }
            start += l;
        }
    }
    out.truncate(MAX_SAMPLES);
    out
}

/// The crossings of the island `ci` the shortest way: from points on its
/// edge to the nearest point of each other component within reach.
fn shortest(ci: usize, kept: &[Shape], edges: &Edges, w: f64) -> Vec<Cand> {
    let shape = &kept[ci];
    let Some(b) = span::contours_box(shape) else {
        return Vec::new();
    };
    let reach = MAX_LENGTH_MM - 2.0 * INTO_MM;
    let others: Vec<usize> = edges
        .near(b.inflate(reach, reach))
        .into_iter()
        .filter(|e| edges.segs[*e].0 != ci)
        .collect();
    let mut out = Vec::new();
    for p in samples(shape, (w / 2.0).max(0.5)) {
        // The nearest point of each component. The edges come component by
        // component, so the one at hand is always the last.
        let mut best: Vec<(usize, (f64, P))> = Vec::new();
        for &e in &others {
            let (k, s0, s1) = edges.segs[e];
            let (d, q) = nearest(p, s0, s1);
            if d > reach {
                continue;
            }
            match best.last_mut() {
                Some((last, b)) if *last == k => {
                    if d < b.0 {
                        *b = (d, q);
                    }
                }
                _ => best.push((k, (d, q))),
            }
        }
        for (k, (d, q)) in best {
            if d < 1e-6 {
                continue;
            }
            let dir = [(q[0] - p[0]) / d, (q[1] - p[1]) / d];
            // It must leave the island here, not run through it.
            if inside(shape, at(p, dir, (d / 2.0).min(0.01))) {
                continue;
            }
            let a = at(p, dir, -INTO_MM);
            if !end_inside(shape, a, dir, w) {
                continue;
            }
            out.push(Cand {
                a,
                b: at(q, dir, INTO_MM),
                dir,
                len: d + 2.0 * INTO_MM,
                target: k,
            });
        }
    }
    out
}

/// The crossings of the island `ci` (its box `b`) along x (along y when
/// `vertical`): on lines through its middle half, from its outermost edge
/// on each side out to the first component they meet.
fn along(ci: usize, kept: &[Shape], b: Rect, edges: &Edges, w: f64, vertical: bool) -> Vec<Cand> {
    // Swaps x and y for the vertical lines, so both read as across.
    let sw = |p: P| if vertical { [p[1], p[0]] } else { p };
    let reach = MAX_LENGTH_MM - 2.0 * INTO_MM;
    let (lo, hi) = if vertical { (b.x0, b.x1) } else { (b.y0, b.y1) };
    // Where the edge from `s0` to `s1` (swapped) crosses the line at `y`.
    let cross = |s0: P, s1: P, y: f64| -> Option<f64> {
        ((s0[1] > y) != (s1[1] > y))
            .then(|| s0[0] + (y - s0[1]) / (s1[1] - s0[1]) * (s1[0] - s0[0]))
    };
    let shape = &kept[ci];
    let mut out = Vec::new();
    for f in LINES {
        let y = lo + (hi - lo) * f;
        let xs: Vec<f64> = shape
            .iter()
            .flat_map(|c| (0..c.len()).map(move |i| (c[i], c[(i + 1) % c.len()])))
            .filter_map(|(s0, s1)| cross(sw(s0), sw(s1), y))
            .collect();
        let (Some(left), Some(right)) = (
            xs.iter().copied().reduce(f64::min),
            xs.iter().copied().reduce(f64::max),
        ) else {
            continue;
        };
        for (side, x0) in [(-1.0, left), (1.0, right)] {
            let (p0, p1) = (sw([x0, y]), sw([x0 + side * reach, y]));
            let r = Rect::from_points((p0[0], p0[1]), (p1[0], p1[1]));
            let mut hit: Option<(f64, usize)> = None;
            for e in edges.near(r) {
                let (k, s0, s1) = edges.segs[e];
                if k == ci {
                    continue;
                }
                let Some(x) = cross(sw(s0), sw(s1), y) else {
                    continue;
                };
                let d = (x - x0) * side;
                if d > 1e-9 && d <= reach && hit.is_none_or(|(hd, _)| d < hd) {
                    hit = Some((d, k));
                }
            }
            let Some((d, k)) = hit else {
                continue;
            };
            let dir = sw([side, 0.0]);
            let p = sw([x0, y]);
            let a = at(p, dir, -INTO_MM);
            if !end_inside(shape, a, dir, w) {
                continue;
            }
            out.push(Cand {
                a,
                b: at(p, dir, d + INTO_MM),
                dir,
                len: d + 2.0 * INTO_MM,
                target: k,
            });
        }
    }
    out
}

/// True if the segment from `s0` to `s1` meets the band of a bridge from
/// `a` along `dir`, `len` long and `half` wide on each side.
fn meets_band(a: P, dir: P, len: f64, half: f64, s0: P, s1: P) -> bool {
    let n = [-dir[1], dir[0]];
    let to = |p: P| {
        let d = [p[0] - a[0], p[1] - a[1]];
        (dot(d, dir), dot(d, n))
    };
    let ((u0, v0), (u1, v1)) = (to(s0), to(s1));
    let (du, dv) = (u1 - u0, v1 - v0);
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    // Clip the segment to the band, side by side.
    for (p, q) in [(-du, u0), (du, len - u0), (-dv, v0 + half), (dv, half - v0)] {
        if p == 0.0 {
            if q < 0.0 {
                return false;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                t0 = t0.max(r);
            } else {
                t1 = t1.min(r);
            }
            if t0 > t1 {
                return false;
            }
        }
    }
    true
}

/// True if `c`, a crossing from the island `ci`, holds: its end lies in
/// the component it reaches, its band meets no third component, and its
/// band has exactly one used span (see [`span::spans`]).
fn is_valid(c: &Cand, ci: usize, kept: &[Shape], edges: &Edges, waste: &Waste, w: f64) -> bool {
    if !end_inside(&kept[c.target], c.b, c.dir, w) {
        return false;
    }
    let half = w / 2.0;
    let n = [-c.dir[1], c.dir[0]];
    let corners = [
        at(c.a, n, half),
        at(c.a, n, -half),
        at(c.b, n, half),
        at(c.b, n, -half),
    ];
    let r = corners
        .iter()
        .map(|p| Rect::from_points((p[0], p[1]), (p[0], p[1])))
        .reduce(|x, y| x.union(y))
        .expect("four corners");
    let third = edges.near(r).into_iter().any(|e| {
        let (k, s0, s1) = edges.segs[e];
        k != ci && k != c.target && meets_band(c.a, c.dir, c.len, half - 1e-6, s0, s1)
    });
    if third {
        return false;
    }
    #[cfg(test)]
    let before = span::tests::NEAR_OBJECTS.with(std::cell::Cell::get);
    let line = [c.a, c.b];
    let band = span::band(&line, w);
    let used = span::spans(&line, &band, w, waste)
        .iter()
        .filter(|x| x.used)
        .count();
    #[cfg(test)]
    {
        tests::VALIDATED.with(|v| v.set(v.get() + 1));
        let near = span::tests::NEAR_OBJECTS.with(std::cell::Cell::get) - before;
        tests::MOST_NEAR.with(|m| m.set(m.get().max(near)));
    }
    used == 1
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::session::{Origin, Session};
    use serde_json::json;

    thread_local! {
        /// How many times the heavy part of Auto bridges ran (`prepare`).
        pub(crate) static PREPARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// How many candidates were run through `span::spans`.
        pub(crate) static VALIDATED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// The most objects one validation worked on
        /// (`span::tests::NEAR_OBJECTS`).
        pub(crate) static MOST_NEAR: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    const BOOK: &str = include_str!("../../tests/fixtures/book.svg");
    /// An O of square rings, 20 mm: its stroke is 2 mm on the left and
    /// 3 mm everywhere else.
    const O_THIN_LEFT: &str = include_str!("../../tests/fixtures/o_thin_left.svg");
    /// An O, 20 mm wide, with a 2 mm stroke round a 16 mm counter.
    const THIN_O: &str = include_str!("../../tests/fixtures/thin_o.svg");

    /// One wrong number in a file makes a shape kilometres long. It must
    /// not fill a cell for every 5 mm of its box, and it is still found.
    #[test]
    fn a_huge_shape_does_not_fill_the_grid() {
        let huge: Shape = vec![vec![[0.0, 0.0], [4000.0, 4000.0], [0.0, 4000.0]]];
        let small: Shape = vec![vec![[10.0, 0.0], [12.0, 0.0], [12.0, 2.0]]];
        let edges = Edges::of(&[huge, small]);
        let filled: usize = edges.cells.values().map(Vec::len).sum();
        assert!(filled <= 6 * MAX_CELLS as usize, "{filled}");
        let of = |r: Rect| -> Vec<usize> {
            let mut out: Vec<usize> = (edges.near(r).iter().map(|e| edges.segs[*e].0)).collect();
            out.dedup();
            out
        };
        assert_eq!(of(Rect::new(9.0, 0.0, 13.0, 3.0)), [0, 1]);
        assert_eq!(of(Rect::new(2000.0, 2000.0, 2001.0, 2001.0)), [0]);
        assert_eq!(of(Rect::new(-1e9, -1e9, 1e9, 1e9)), [0, 1]);
    }

    fn session(dir: &std::path::Path) -> Session {
        let profiles = flatcraft_device::ProfileStore::load(dir).unwrap();
        crate::machines::Machines::seeded(Some(dir.join("output")))
            .save(dir)
            .unwrap();
        Session::new(
            profiles,
            crate::prefs::Preferences::default(),
            false,
            dir.to_path_buf(),
        )
    }

    fn run(s: &mut Session, id: &str, params: serde_json::Value) -> serde_json::Value {
        s.execute(id, params, Origin::User)
            .unwrap_or_else(|e| panic!("{id} failed: {e}"))
    }

    /// Imports `svg` with its box's top-left at `(x, y)` as a stencil.
    fn stencil(s: &mut Session, svg: &str, x: f64, y: f64) -> ObjectId {
        let id = run(s, "object.import_svg", json!({ "svg": svg, "name": "s" }))["id"]
            .as_u64()
            .unwrap();
        run(
            s,
            "object.move",
            json!({ "ids": [id], "x_mm": x, "y_mm": y }),
        );
        run(
            s,
            "object.set_keep",
            json!({ "ids": [id], "keep": "stencil" }),
        );
        ObjectId(id)
    }

    fn settings(direction: Direction, per_island: u8) -> Settings {
        Settings {
            width_mm: 2.0,
            direction,
            per_island,
            join_pieces: false,
        }
    }

    fn planned(s: &Session, ids: &[ObjectId], st: &Settings) -> Plan {
        let input = JobInput::of(s).unwrap();
        plan(&input, ids, st, true)
    }

    /// The way a bridge leaves its island, as a unit vector.
    fn leaving(b: &Planned) -> [f64; 2] {
        let [a, c] = b.points_mm;
        let (dx, dy) = (c[0] - a[0], c[1] - a[1]);
        let l = dx.hypot(dy);
        [dx / l, dy / l]
    }

    #[test]
    fn the_shortest_crossing_of_an_o_is_across_its_thinnest_side() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(dir.path());
        let o = stencil(&mut s, O_THIN_LEFT, 50.0, 50.0);
        let p = planned(&s, &[o], &settings(Direction::Shortest, 1));
        assert_eq!(p.islands, 1);
        assert_eq!(p.bridges.len(), 1, "{p:?}");
        // The left side runs from x 50 to 52, the counter from 52 to 67.
        for q in p.bridges[0].points_mm {
            assert!(q[0] < 53.5, "across the left side: {p:?}");
        }
        assert!(p.unreached.is_empty());
    }

    #[test]
    fn two_opposite_leave_at_least_90_degrees_apart() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(dir.path());
        let o = stencil(&mut s, THIN_O, 50.0, 50.0);
        let p = planned(&s, &[o], &settings(Direction::Shortest, 2));
        assert_eq!(p.bridges.len(), 2, "{p:?}");
        assert_eq!(p.one_only, 0);
        let (a, b) = (leaving(&p.bridges[0]), leaving(&p.bridges[1]));
        assert!(a[0] * b[0] + a[1] * b[1] <= 1e-9, "{p:?}");
    }

    #[test]
    fn horizontal_bridges_are_horizontal() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(dir.path());
        let o = stencil(&mut s, THIN_O, 50.0, 50.0);
        let p = planned(&s, &[o], &settings(Direction::Horizontal, 2));
        assert_eq!(p.bridges.len(), 2, "{p:?}");
        // The counter runs from y 52 to 68: its middle half is 56 to 64.
        for b in &p.bridges {
            let [a, c] = b.points_mm;
            assert!((a[1] - c[1]).abs() <= 1e-9, "{b:?}");
            assert!(a[1] >= 56.0 && a[1] <= 64.0, "{b:?}");
        }
    }

    #[test]
    fn a_check_works_out_the_waste_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(dir.path());
        run(&mut s, "job.set_material", json!({ "id": "copy-paper" }));
        for k in 0..5 {
            stencil(&mut s, BOOK, 10.0, 10.0 + 25.0 * k as f64);
        }
        let input = JobInput::of(&s).unwrap();
        PREPARED.with(|n| n.set(0));
        let r = crate::report::check(&input, None);
        let floating: Vec<_> = r
            .issues
            .iter()
            .filter(|i| i.code == crate::report::Code::FloatingIslands)
            .collect();
        assert_eq!(floating.len(), 5);
        assert!(floating.iter().all(|i| i.fixes.len() == 1));
        assert_eq!(PREPARED.with(std::cell::Cell::get), 1, "once per check");
        // The light check never works it out.
        PREPARED.with(|n| n.set(0));
        let light = crate::report::check_light(&input, None);
        assert_eq!(PREPARED.with(std::cell::Cell::get), 0);
        assert!(
            light
                .issues
                .iter()
                .all(|i| i.fixes.is_empty() || i.code != crate::report::Code::FloatingIslands)
        );
    }

    #[test]
    fn the_tiny_details_check_never_plans_bridges() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(dir.path());
        run(&mut s, "job.set_material", json!({ "id": "copy-paper" }));
        stencil(&mut s, BOOK, 10.0, 10.0);
        let input = JobInput::of(&s).unwrap();
        PREPARED.with(|n| n.set(0));
        crate::troubleshoot::checklist(&input, crate::troubleshoot::Symptom::TornOrDragged, None);
        assert_eq!(PREPARED.with(std::cell::Cell::get), 0);
    }

    #[test]
    fn auto_bridges_is_fast_for_a_hundred_islands() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(dir.path());
        run(&mut s, "job.set_material", json!({ "id": "copy-paper" }));
        let ids: Vec<ObjectId> = (0..25)
            .map(|k| {
                let (col, row) = ((k % 5) as f64, (k / 5) as f64);
                stencil(&mut s, BOOK, 10.0 + 75.0 * col, 10.0 + 25.0 * row)
            })
            .collect();
        let input = JobInput::of(&s).unwrap();
        input.cut_geometry();
        VALIDATED.with(|n| n.set(0));
        MOST_NEAR.with(|n| n.set(0));
        let p = plan(&input, &ids, &settings(Direction::Shortest, 2), true);
        assert_eq!(p.islands, 100);
        assert!(p.unreached.is_empty());
        assert_eq!(p.bridges.len(), 200);
        let validated = VALIDATED.with(std::cell::Cell::get);
        assert!(validated <= 4 * 100, "validated {validated}");
        let most = MOST_NEAR.with(std::cell::Cell::get);
        assert!(most <= 4, "near objects per validation {most}");
    }
}
