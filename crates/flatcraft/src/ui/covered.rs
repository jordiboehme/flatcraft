//! What the material colour of an object covers: what stays of it once it is
//! cut, the holes of its letters left open. The one rule for Layout, Prepare
//! and Jobs, live, frozen and read from disk.
//!
//! It is worked out from the drawn lines alone, so a colour shows before the
//! job is planned, and it says the same as the plan's kept material
//! ([`flatcraft_path::KeptMaterial`]): a shape inside another one is a hole
//! in it, and a shape inside that hole stays again. Shapes that lie partly
//! on each other cut no hole into each other: together they are one area.

use std::cell::OnceCell;
use std::collections::{BTreeMap, HashSet};

use flatcraft_core::document::CutMode;
use flatcraft_core::geometry::FillRule;
use flatcraft_engine::line_styles::CutAs;
use kurbo::{Point, Rect};

use super::canvas::FillBudget;
use super::prepare::Line;

/// Rings and the rule they are filled by together.
pub(crate) type Filled<'a> = (FillRule, Vec<&'a [Point]>);

/// One area to colour: `shape`, turned around where one of `holes` lies: a
/// hole in the shape, or a piece that covers a hole of the shape itself.
#[derive(Debug, Clone)]
pub(crate) struct Area<'a> {
    pub shape: Filled<'a>,
    pub holes: Vec<Filled<'a>>,
}

/// Closer to a line than this, in mm, a point is on neither side of it: a
/// shape drawn twice a hair apart is no shape in a shape.
const NEAR_MM: f64 = 0.05;

/// The areas the colour of an object covers whose closed `lines` are cut as
/// `cut` says. `None` when `budget` is used up. Open lines cover nothing.
pub(crate) fn areas<'a>(
    lines: &'a [Line],
    cut: &CutAs,
    budget: &mut FillBudget,
) -> Option<Vec<Area<'a>>> {
    // The container before what it holds: its box is larger.
    let mut shapes = shapes(lines, cut);
    shapes.sort_by(|a, b| b.bounds.area().total_cmp(&a.bounds.area()));
    let inside = containers(&shapes, budget)?;
    let mut depth: Vec<Option<usize>> = vec![Some(0); shapes.len()];
    for i in 0..shapes.len() {
        // Covered already, and it takes nothing out.
        let whole = !shapes[i].takes_out && !inside[i].is_empty()
            || inside[i].iter().any(|&j| shapes[j].takes_all_in);
        depth[i] = if whole {
            None
        } else {
            let of = inside[i].iter().filter_map(|&j| depth[j]);
            Some(of.max().map_or(0, |d| d + 1))
        };
    }
    let odd = |i: usize| depth[i].is_some_and(|d| d % 2 == 1);
    let mut holes: Vec<Vec<Filled>> = vec![Vec::new(); shapes.len()];
    for h in (0..shapes.len()).filter(|&h| odd(h)) {
        let around: Vec<usize> = (inside[h].iter().copied())
            .filter(|&j| depth[j].is_some())
            .collect();
        for &e in around.iter().filter(|&&e| !odd(e)) {
            // One in between has it.
            if !around.iter().any(|&k| inside[k].contains(&e)) {
                holes[e].push(shapes[h].filled.clone());
            }
        }
    }
    let areas = shapes.into_iter().zip(holes).enumerate();
    Some(
        areas
            .filter(|(i, _)| depth[*i].is_some_and(|d| d % 2 == 0))
            .map(|(_, (s, holes))| Area {
                shape: s.filled,
                holes,
            })
            .collect(),
    )
}

/// A shape of the object: a filled path with its rings, or one ring that is
/// cut as it is drawn.
struct Shape<'a> {
    filled: Filled<'a>,
    bounds: Rect,
    /// Its line is cut through, so inside another shape it is a hole.
    takes_out: bool,
    /// What lies inside is one with it: a filled path of a merged outline.
    takes_all_in: bool,
}

fn shapes<'a>(lines: &'a [Line], cut: &CutAs) -> Vec<Shape<'a>> {
    let mut paths: BTreeMap<usize, Filled> = BTreeMap::new();
    let uncut: HashSet<(usize, usize)> = cut.uncut.iter().copied().collect();
    let mut out = Vec::new();
    let mut add = |filled: Filled<'a>, takes_out: bool, takes_all_in: bool| {
        let points = filled.1.iter().copied().flatten();
        let bounds = points.map(|p| Rect::from_points(*p, *p));
        if let Some(bounds) = bounds.reduce(|a, b| a.union(b)) {
            out.push(Shape {
                filled,
                bounds,
                takes_out,
                takes_all_in,
            });
        }
    };
    for l in lines.iter().filter(|l| l.closed && l.points.len() > 2) {
        let through = !uncut.contains(&(l.path, l.ring));
        match l.fill {
            Some(rule) if through && cut.mode != CutMode::AllLines => {
                let path = paths.entry(l.path).or_insert_with(|| (rule, Vec::new()));
                path.1.push(&l.points);
            }
            _ => add((FillRule::EvenOdd, vec![&l.points[..]]), through, false),
        }
    }
    for filled in paths.into_values() {
        add(filled, true, cut.mode == CutMode::MergedOutline);
    }
    out
}

/// For every shape the ones it lies in, whole. The shapes come with the
/// larger box first.
fn containers(shapes: &[Shape<'_>], budget: &mut FillBudget) -> Option<Vec<Vec<usize>>> {
    let mut inside = vec![Vec::new(); shapes.len()];
    let Some(all) = shapes.iter().map(|s| s.bounds).reduce(|a, b| a.union(b)) else {
        return Some(inside);
    };
    // The boxes in a grid, so a shape asks only the ones around its corner.
    let n = (shapes.len() as f64).sqrt().ceil().clamp(1.0, 64.0) as usize;
    let cell = |p: Point| {
        let at = |v: f64, from: f64, size: f64| {
            let i = ((v - from) / size.max(f64::MIN_POSITIVE) * n as f64) as usize;
            i.min(n - 1)
        };
        (at(p.x, all.x0, all.width()), at(p.y, all.y0, all.height()))
    };
    let mut grid: Vec<Vec<usize>> = vec![Vec::new(); n * n];
    for (j, s) in shapes.iter().enumerate() {
        let ((x0, y0), (x1, y1)) = (
            cell(s.bounds.origin()),
            cell(Point::new(s.bounds.x1, s.bounds.y1)),
        );
        for y in y0..=y1 {
            grid[y * n + x0..=y * n + x1]
                .iter_mut()
                .for_each(|c| c.push(j));
        }
    }
    // Worked out for the few that need them.
    let edges: Vec<OnceCell<Edges>> = shapes.iter().map(|_| OnceCell::new()).collect();
    let of = |i: usize| edges[i].get_or_init(|| Edges::of(&shapes[i].filled));
    for (i, s) in shapes.iter().enumerate() {
        let (x, y) = cell(s.bounds.origin());
        let near = &grid[y * n + x];
        FillBudget::take(&mut budget.looks, near.len())?;
        // The nearest one first: what that lies in holds this one too.
        for &j in near.iter().rev() {
            if inside[i].contains(&j) {
                continue;
            }
            let b = shapes[j].bounds.inflate(NEAR_MM, NEAR_MM);
            let a = s.bounds;
            let may = j < i && a.x0 >= b.x0 && a.y0 >= b.y0 && a.x1 <= b.x1 && a.y1 <= b.y1;
            if !may {
                continue;
            }
            if lies_in((s, &|| of(i)), (&shapes[j], of(j)), budget)? {
                // Not of one with rings of its own, whose hole `j` may cover.
                let plain = |k: &usize| shapes[*k].filled.1.len() == 1;
                let outer: Vec<usize> = inside[j].iter().copied().filter(plain).collect();
                inside[i].push(j);
                for k in outer {
                    if !inside[i].contains(&k) {
                        inside[i].push(k);
                    }
                }
            }
        }
    }
    Some(inside)
}

/// The edges of a shape by their height, so a look at a point or an edge
/// takes only the ones beside it.
struct Edges {
    rule: FillRule,
    top: f64,
    height: f64,
    /// Where each row starts in `edges`, and the end of the last one.
    starts: Vec<usize>,
    /// Each with its ring.
    edges: Vec<(Point, Point, usize)>,
}

/// Where a point lies.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    In,
    Out,
    Near,
}

impl Edges {
    fn of((rule, rings): &Filled<'_>) -> Self {
        let ys = || rings.iter().copied().flatten().map(|p| p.y);
        let top = ys().fold(f64::INFINITY, f64::min);
        let bottom = ys().fold(f64::NEG_INFINITY, f64::max);
        let n = (ys().count() / 4).clamp(1, 4096);
        let mut out = Self {
            rule: *rule,
            top,
            height: ((bottom - top) / n as f64).max(f64::MIN_POSITIVE),
            starts: vec![0; n + 1],
            edges: Vec::new(),
        };
        let all = || {
            rings.iter().enumerate().flat_map(|(r, ring)| {
                let next = ring.iter().cycle().skip(1);
                ring.iter().zip(next).map(move |(&a, &b)| (a, b, r))
            })
        };
        // How many each row has, then where it ends, then each in its row
        // from the end.
        for (a, b, _) in all() {
            let rows = out.rows_of(a.y.min(b.y), a.y.max(b.y));
            out.starts[rows].iter_mut().for_each(|n| *n += 1);
        }
        let mut sum = 0;
        for n in &mut out.starts {
            sum += *n;
            *n = sum;
        }
        out.edges = vec![(Point::ZERO, Point::ZERO, 0); sum];
        for e in all() {
            for row in out.rows_of(e.0.y.min(e.1.y), e.0.y.max(e.1.y)) {
                out.starts[row] -= 1;
                out.edges[out.starts[row]] = e;
            }
        }
        out
    }

    fn rows(&self) -> usize {
        self.starts.len() - 1
    }

    fn row(&self, i: usize) -> &[(Point, Point, usize)] {
        &self.edges[self.starts[i]..self.starts[i + 1]]
    }

    fn rows_of(&self, y0: f64, y1: f64) -> std::ops::RangeInclusive<usize> {
        let row = |y: f64| (((y - self.top) / self.height) as usize).min(self.rows() - 1);
        row(y0)..=row(y1)
    }

    fn side(&self, p: Point, budget: &mut FillBudget) -> Option<Side> {
        for row in self.rows_of(p.y - NEAR_MM, p.y + NEAR_MM) {
            FillBudget::take(&mut budget.looks, self.row(row).len())?;
            if self
                .row(row)
                .iter()
                .any(|&(a, b, _)| distance(p, a, b) <= NEAR_MM)
            {
                return Some(Side::Near);
            }
        }
        let bottom = self.top + self.height * self.rows() as f64;
        if p.y < self.top || p.y > bottom {
            return Some(Side::Out);
        }
        let mut wind = 0;
        for &(a, b, _) in self.row(*self.rows_of(p.y, p.y).start()) {
            if (a.y > p.y) != (b.y > p.y) {
                let x = a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x);
                if x > p.x {
                    wind += if b.y > a.y { 1 } else { -1 };
                }
            }
        }
        let inside = match self.rule {
            FillRule::NonZero => wind != 0,
            FillRule::EvenOdd => wind % 2 != 0,
        };
        Some(if inside { Side::In } else { Side::Out })
    }
}

fn distance(p: Point, a: Point, b: Point) -> f64 {
    flatcraft_path::grid::segment_distance(p, a, b)
}

/// Whether the shape `i` lies in the painted area of `j` and their lines do
/// not cross. Lines that touch do not cross.
fn lies_in<'e>(
    (i, mine): (&Shape<'_>, &dyn Fn() -> &'e Edges),
    (j, other): (&Shape<'_>, &Edges),
    budget: &mut FillBudget,
) -> Option<bool> {
    let b = i.bounds.inflate(NEAR_MM, NEAR_MM);
    if b.y0 > other.top + other.height * other.rows() as f64 || b.y1 < other.top {
        return Some(false);
    }
    let beside = |a: Point, c: Point| {
        a.x.max(c.x) < b.x0 || a.x.min(c.x) > b.x1 || a.y.max(c.y) < b.y0 || a.y.min(c.y) > b.y1
    };
    // No line of the other one comes near: any point tells for all.
    let mut near = false;
    for row in other.rows_of(b.y0, b.y1) {
        FillBudget::take(&mut budget.looks, other.row(row).len())?;
        near |= other.row(row).iter().any(|&(a, c, _)| !beside(a, c));
    }
    if !near {
        let any = i.filled.1.iter().copied().flatten().next();
        return any.map_or(Some(false), |p| Some(other.side(*p, budget)? == Side::In));
    }
    let mut clear = false;
    for p in i.filled.1.iter().copied().flatten() {
        match other.side(*p, budget)? {
            Side::Out => return Some(false),
            Side::In => clear = true,
            Side::Near => {}
        }
    }
    if !clear {
        return Some(false);
    }
    // No ring of the other one comes in from outside, ...
    let mut comes_in = vec![false; j.filled.1.len()];
    let mut goes_out = vec![false; j.filled.1.len()];
    for row in other.rows_of(b.y0, b.y1) {
        for &(a, c, ring) in other.row(row) {
            FillBudget::take(&mut budget.looks, 1)?;
            if beside(a, c) {
                goes_out[ring] = true;
                continue;
            }
            let mine = mine();
            match mine.side(a, budget)? {
                Side::In => comes_in[ring] = true,
                Side::Out => goes_out[ring] = true,
                Side::Near => {}
            }
            if (comes_in[ring] && goes_out[ring]) || crosses((a, c), mine, budget)? {
                return Some(false);
            }
        }
    }
    Some(true)
}

/// Whether the edge `a`-`b` runs across one of `edges`, with all four ends
/// clear of the other line.
fn crosses((a, b): (Point, Point), edges: &Edges, budget: &mut FillBudget) -> Option<bool> {
    let side = |p: Point, q: Point, r: Point| (q - p).cross(r - p);
    for row in edges.rows_of(a.y.min(b.y), a.y.max(b.y)) {
        FillBudget::take(&mut budget.looks, edges.row(row).len())?;
        let across = edges.row(row).iter().any(|&(c, d, _)| {
            side(a, b, c) * side(a, b, d) < 0.0
                && side(c, d, a) * side(c, d, b) < 0.0
                && [(c, a, b), (d, a, b), (a, c, d), (b, c, d)]
                    .iter()
                    .all(|&(p, q, r)| distance(p, q, r) > NEAR_MM)
        });
        if across {
            return Some(true);
        }
    }
    Some(false)
}
