//! The cut modes that look across objects: merged outline and visible
//! outline.
//!
//! Both read the painted area of every source path ([`painted`]): its fill
//! under its own rule, united with its stroke when the stroke is cut as an
//! outline. Paths with no area (centre-line strokes, lines hidden under
//! their stroke, unpainted paths) are cut as their lines.
//!
//! - **Merged outline** ("weld"): shown, cut objects in this mode whose
//!   painted areas overlap form groups, transitively. A group is cut along
//!   the rings of the union of its painted areas, so the lines where they
//!   overlap are not cut; holes stay holes. The lines of the members are
//!   cut where they leave the union. Only members with the same keep mode
//!   weld: the whole weld belongs to the group's backmost object (the
//!   first in document order), so its keep mode is the one that counts,
//!   and a group of one keep mode never takes another member's choice.
//! - **Visible outline**: the z order is the document order (later objects
//!   in front), then the order of the source paths. Every shown object
//!   with painted area covers the objects behind it, whatever its mode and
//!   whether it is cut or skipped, since that is what the canvas shows. Only
//!   the objects in visible outline are clipped: the parts of their cuts
//!   that a shape in front covers are left out. A cut along the edge of a
//!   shape in front is left out too, so an edge both share is cut once, by
//!   the shape in front. A ring nothing covers stays closed; the parts of a
//!   clipped ring are open paths. An object in all lines covers with its
//!   fill only: it cuts no stroke outline, so its cut is the fill's edge.
//!
//! Hidden objects never cover, never weld, and are still cut as if they
//! were shown (the report checks them).

use std::collections::{BTreeMap, BTreeSet};

use flatcraft_core::document::{CutMode, CutOptions, ObjectId};
use flatcraft_core::geometry::CutPath;
use i_overlay::core::fill_rule::FillRule as OverlayFill;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::core::solver::Solver;
use i_overlay::float::clip::FloatClip;
use i_overlay::float::overlay::{FloatOverlay, OverlayOptions};
use i_overlay::string::clip::ClipRule;
use kurbo::{Affine, BezPath, Point, Rect, Shape};

use super::{
    Contour, CutGeometry, CutPiece, MIN_TOLERANCE_MM, PieceFacts, Solo, boolean, chain_once,
    fill_rule, hairline_mm, is_finite, mean_width, outline_style, outlined_area, placed_width,
    ring, subpaths,
};
use crate::job::JobObject;

/// The painted parts of one placed source path.
#[derive(Debug, Clone, Default)]
pub(crate) struct Painted {
    /// The painted area: oriented contours (outer edges one way, holes the
    /// other), read with the non-zero rule.
    pub area: Vec<Contour>,
    /// The box of `area`.
    pub area_box: Option<Rect>,
    /// What is cut as a line: the parts without area.
    pub lines: Vec<BezPath>,
    /// A fill without stroke that gives nothing to cut (no area, or
    /// thinner than the tolerance).
    pub no_area: bool,
    /// Filled shapes without stroke thinner than the knife's narrowest
    /// feature: not cut and not covering (counted as slivers).
    pub slivers: usize,
    /// How many shapes come out as several pieces without such a neck.
    pub fell_apart: usize,
}

fn tolerance_of(tol: f64) -> f64 {
    if tol.is_finite() {
        tol.max(MIN_TOLERANCE_MM)
    } else {
        MIN_TOLERANCE_MM
    }
}

/// The painted area of `path` placed with `affine`: the oriented fill (its
/// rule) united with its stroke when `options` cut the stroke as an
/// outline. A subpath whose fill is hidden under its centre-line stroke is
/// a line, not area (as in object outlines). Empty for a path without area.
pub fn painted_area(
    path: &CutPath,
    options: &CutOptions,
    affine: Affine,
    tol: f64,
) -> Vec<Contour> {
    painted(path, options, affine, tol, 0.0).area
}

/// [`painted_area`] and the lines of `path`. A stroked subpath narrower
/// than `min_width` is a line too, as in object outlines.
pub(crate) fn painted(
    path: &CutPath,
    options: &CutOptions,
    affine: Affine,
    tol: f64,
    min_width: f64,
) -> Painted {
    let tol = tolerance_of(tol);
    let min_width = if min_width.is_finite() {
        min_width.max(0.0)
    } else {
        0.0
    };
    let options = &super::for_knife(options, min_width);
    let placed = affine * &path.path;
    let mut out = Painted::default();
    if !flatcraft_core::geometry::has_segments(&placed) {
        return out;
    }
    if !is_finite(&placed) {
        // Booleans need finite coordinates; the pipeline refuses the rest.
        out.lines.push(placed);
        return out;
    }
    let paint = path.paint;
    let style = options
        .mode
        .cuts_outlines()
        .then(|| outline_style(paint, options, affine))
        .flatten();
    match (paint.fill, style) {
        (None, None) => out.lines.push(placed),
        (Some(rule), None) => {
            let rule = fill_rule(rule);
            let stroke_width = paint
                .stroke
                .map(|s| placed_width(s.width_mm, affine))
                .filter(|w| w.is_finite());
            let mut fill: Vec<Contour> = Vec::new();
            for sub in subpaths(placed.iter()) {
                let contour = sub.contour(tol / 2.0);
                let own = match &contour {
                    Some(c) => boolean(std::slice::from_ref(c), &[], rule, tol),
                    None => Vec::new(),
                };
                let hidden_below = match stroke_width {
                    Some(w) if sub.ends_meet() => w.max(min_width),
                    Some(w) => (w / 2.0).max(min_width),
                    None => 0.0,
                };
                let width = mean_width(&own);
                if width < hidden_below.max(tol) {
                    if stroke_width.is_some() && !sub.segments.is_empty() {
                        let hairline = sub.ends_meet() && width < hairline_mm(tol, min_width);
                        let reach = super::spine_reach(hairline_mm(tol, min_width));
                        let area: Vec<Contour> = own.iter().flatten().cloned().collect();
                        out.lines.push(
                            match hairline.then(|| {
                                super::band_cut(&sub.points(tol / 2.0), &area, reach, min_width)
                            }) {
                                Some(Some(cut)) => cut,
                                _ => sub.elements().collect(),
                            },
                        );
                    }
                } else if let Some(c) = contour {
                    fill.push(c);
                }
            }
            if !fill.is_empty() {
                // As in object outlines (`fill_edges`): a shape thinner
                // than the knife's narrowest feature is not cut as a
                // shape, so it covers nothing either. A stroked one is cut
                // once, along its middle: that is a line.
                for shape in boolean(&fill, &[], rule, tol) {
                    let w = mean_width(std::slice::from_ref(&shape));
                    if w < tol {
                        continue;
                    }
                    if w < min_width {
                        match stroke_width {
                            Some(_) => out.lines.extend(super::sliver_once(&shape, &[], min_width)),
                            None => out.slivers += 1,
                        }
                        continue;
                    }
                    // A neck is cut like a sliver: once along its spine
                    // when stroked, else dropped. It covers nothing.
                    if let Some(split) = super::split_necks(&shape, min_width, tol) {
                        let spines = match stroke_width {
                            Some(_) => split
                                .necks
                                .iter()
                                .map(|n| super::neck_cut(n, min_width))
                                .collect::<Option<Vec<_>>>(),
                            None => Some(Vec::new()),
                        };
                        if let Some(spines) = spines {
                            if stroke_width.is_none() {
                                out.slivers += split.necks.len();
                                out.fell_apart += usize::from(split.falls_apart(min_width));
                            }
                            out.lines.extend(spines);
                            out.area.extend(split.wide.into_iter().flatten());
                            continue;
                        }
                    }
                    out.area.extend(shape);
                }
            }
            out.no_area = out.area.is_empty()
                && out.lines.is_empty()
                && out.slivers == 0
                && paint.stroke.is_none();
        }
        (fill, Some(style)) => {
            out.area = outlined_area(&placed, fill, &style, tol)
                .into_iter()
                .flatten()
                .collect();
        }
    }
    out.area.retain(|c| c.len() >= 3);
    out.area_box = contours_box(&out.area);
    out
}

fn contours_box(contours: &[Contour]) -> Option<Rect> {
    contours
        .iter()
        .flatten()
        .map(|p| Rect::from_points((p[0], p[1]), (p[0], p[1])))
        .reduce(|a, b| a.union(b))
}

fn boxes_meet(a: Rect, b: Rect) -> bool {
    a.x0 <= b.x1 && b.x0 <= a.x1 && a.y0 <= b.y1 && b.y0 <= a.y1
}

/// The pieces of one welded group: `members` are the source paths of each
/// member and their painted parts, the backmost member first. The rings of
/// the union of every painted area, then the lines of the members where
/// they leave it. A ring keeps its source path only when one path of a
/// lone object makes it; a weld of several paths has none. The lines of
/// the first member keep their source, the others' have none (their
/// index would name a path of another object).
pub(crate) fn weld(
    members: &[(&[CutPath], &[Painted])],
    tol: f64,
    min_width: f64,
) -> (Vec<CutPiece>, PieceFacts) {
    let tol = tolerance_of(tol);
    let min_width = if min_width.is_finite() {
        min_width.max(0.0)
    } else {
        0.0
    };
    let mut facts = PieceFacts::default();
    let mut contours: Vec<Contour> = Vec::new();
    let mut makers: Vec<(usize, usize)> = Vec::new();
    for (m, (_, painted)) in members.iter().enumerate() {
        for (i, p) in painted.iter().enumerate() {
            if p.no_area {
                facts.no_area += 1;
            }
            facts.slivers += p.slivers;
            // Another area over it may hold the parts together.
            let alone = members.iter().enumerate().all(|(n, (_, others))| {
                let other = |(j, q): (usize, &Painted)| {
                    (n, j) == (m, i)
                        || !matches!((p.area_box, q.area_box), (Some(a), Some(b)) if boxes_meet(a, b))
                };
                others.iter().enumerate().all(other)
            });
            if alone {
                facts.fell_apart += p.fell_apart;
            }
            if !p.area.is_empty() {
                makers.push((m, i));
                contours.extend(p.area.iter().cloned());
            }
        }
    }
    // The seams between different painted paths, of one member or of
    // several, filled in the same union. A lone path has none: it welds
    // exactly as its plain union.
    if makers.len() > 1 {
        contours.extend(seam_fills(members));
    }
    let union = boolean(&contours, &[], OverlayFill::NonZero, tol);
    let mut kept: Vec<Contour> = Vec::new();
    let mut once: Vec<BezPath> = Vec::new();
    for shape in union {
        let w = mean_width(std::slice::from_ref(&shape));
        if w < tol {
            continue;
        }
        if w < min_width {
            // As in object outlines: a sliver of a stroked path shows
            // through its stroke, so it is cut once, along its middle; a
            // fill-only one is dropped and counted.
            // Made by a stroked path: its area overlaps that path's own
            // area (boxes alone would also count a sliver in the hole of
            // a large stroked ring).
            let near = contours_box(&shape);
            let stroked = members.iter().any(|(geometry, painted)| {
                geometry.iter().zip(painted.iter()).any(|(path, p)| {
                    path.paint.stroke.is_some()
                        && matches!((p.area_box, near), (Some(a), Some(b)) if boxes_meet(a, b))
                        && areas_meet(&shape, &p.area)
                })
            });
            match stroked
                .then(|| super::sliver_once(&shape, &[], min_width))
                .flatten()
            {
                Some(line) => once.push(line),
                None => facts.slivers += 1,
            }
            continue;
        }
        // A neck the union made (two tails that meet, a bar between two
        // objects): cut once along its middle when a stroked path paints
        // it, else not cut, as in object outlines, and counted as a weld
        // neck (the person drew no sliver there). A lone
        // path's necks were split when it was painted.
        if makers.len() > 1
            && let Some(split) = super::split_necks(&shape, min_width, tol)
        {
            let cuts = split
                .necks
                .iter()
                .map(|n| {
                    let near = contours_box(std::slice::from_ref(&n.contour));
                    let stroked = members.iter().any(|(geometry, painted)| {
                        geometry.iter().zip(painted.iter()).any(|(path, p)| {
                            path.paint.stroke.is_some()
                                && matches!((p.area_box, near), (Some(a), Some(b)) if boxes_meet(a, b))
                                && areas_meet(std::slice::from_ref(&n.contour), &p.area)
                        })
                    });
                    if stroked {
                        super::neck_cut(n, min_width).map(Some)
                    } else {
                        Some(None)
                    }
                })
                .collect::<Option<Vec<_>>>();
            // A stroked neck without a clear middle: the shape is cut as
            // drawn.
            if let Some(cuts) = cuts {
                for cut in cuts {
                    match cut {
                        Some(line) => once.push(line),
                        None => facts.weld_necks += 1,
                    }
                }
                kept.extend(split.wide.into_iter().flatten().filter(|c| c.len() >= 3));
                continue;
            }
        }
        kept.extend(shape.into_iter().filter(|c| c.len() >= 3));
    }
    let (source, label) = match makers.as_slice() {
        [(0, i)] if members.len() == 1 => (Some(*i), members[0].0[*i].label.clone()),
        _ => (None, None),
    };
    let mut pieces: Vec<CutPiece> = kept
        .iter()
        .map(|c| CutPiece {
            source,
            label: label.clone(),
            path: ring(c),
            dash: false,
        })
        .collect();
    pieces.extend(once.into_iter().map(|path| CutPiece {
        source,
        label: label.clone(),
        path,
        dash: false,
    }));
    let union_box = contours_box(&kept);
    for (m, (geometry, painted)) in members.iter().enumerate() {
        for (i, p) in painted.iter().enumerate() {
            for line in &p.lines {
                let piece = CutPiece {
                    source: (m == 0).then_some(i),
                    label: if m == 0 {
                        geometry[i].label.clone()
                    } else {
                        None
                    },
                    path: line.clone(),
                    dash: false,
                };
                let cover = match union_box {
                    Some(b) if boxes_meet(b, line.bounding_box()) => kept.as_slice(),
                    _ => &[],
                };
                pieces.extend(clip_piece(&piece, cover, tol).0);
            }
        }
    }
    (pieces, facts)
}

/// The widest gap between two painted areas that still welds: the join
/// tolerance. Edges that touch, or come this close, are one edge inside
/// the weld, never a slit or an edge cut twice.
pub(crate) const WELD_GAP_MM: f64 = super::CLOSE_TOLERANCE_MM;

/// Two edges of different objects face each other when they run against
/// each other within this angle, in degrees: the same edge, or two
/// parallel edges, up to the noise of the import, and the flattened
/// curves of shapes that rest on each other. Twice the angle at which the
/// quality suite counts two edges as one cut twice
/// (`flatcraft_sim::source::PARALLEL_DEG`), so every such pair is filled.
/// Curves that cross at a larger angle meet in a corner, not a seam.
const FACING_DEG: f64 = 2.0;

/// How far one area may reach over a facing edge of another, in mm, and
/// still count as touching it: the f32 noise of an import is far below.
/// Edges that cross by more make a notch where they cross: that is a
/// shape, and it is never filled.
const TOUCH_NOISE_MM: f64 = 1e-4;

/// How far a gap fill reaches into the area on each side, in mm. Booleans
/// snap every point to a grid, so a fill whose sides lay exactly on the
/// two edges could leave a hair-thin slit along a slanted edge; reaching
/// past both edges makes it overlap them. Far below anything a knife cuts.
const FILL_REACH_MM: f64 = 1e-4;

/// The reach of a fill grows from nothing at the ends of an edge (the
/// corners of its area), this much per mm along the edge, so a fill that
/// ends at a corner stays inside the area for any corner wider than
/// atan(0.25) (14 deg). At a sharper corner it pokes out by less than
/// [`FILL_REACH_MM`] (0.1 um). Its ends at a corner are the corner itself,
/// so they meet the edges there exactly.
const FILL_TAPER: f64 = 0.25;

/// One straight edge of a painted area. The area lies on its left (the
/// areas run counter-clockwise round their outsides).
#[derive(Clone, Copy)]
struct Edge {
    a: [f64; 2],
    b: [f64; 2],
    /// Which area the edge belongs to (a member of a weld).
    set: usize,
}

/// The edges of `contours`, all in `set`; contours are closed.
fn edges_of(contours: &[Contour], set: usize, out: &mut Vec<Edge>) {
    for c in contours {
        let n = c.len();
        for i in 0..n {
            let (a, b) = (c[i], c[(i + 1) % n]);
            if a != b {
                out.push(Edge { a, b, set });
            }
        }
    }
}

/// The gap between edge `s` of one area and edge `t` of another when they
/// face each other: they run against each other within [`FACING_DEG`],
/// and `t` lies outside `s`'s area (or on its edge, within the noise)
/// all along the part of `s` it runs beside. That gap never closes: it is
/// a seam between two areas, open at both ends. Gives the polygon that
/// fills it where it is no wider than [`WELD_GAP_MM`] (wound as the areas
/// are, reaching [`FILL_REACH_MM`] into both) and the length of that run.
/// `None` for edges that close in on each other at a larger angle, edges
/// that cross (the notch where they cross is a shape), edges that overlap
/// (no gap) and a run no longer than [`TOUCH_NOISE_MM`] (a point).
fn facing(s: &Edge, t: &Edge) -> Option<(Contour, f64)> {
    let sub = |p: [f64; 2], q: [f64; 2]| [p[0] - q[0], p[1] - q[1]];
    let (ds, dt) = (sub(s.b, s.a), sub(t.b, t.a));
    let (ls, lt) = (ds[0].hypot(ds[1]), dt[0].hypot(dt[1]));
    if ls <= 0.0 || lt <= 0.0 {
        return None;
    }
    let u = [ds[0] / ls, ds[1] / ls];
    let v = [dt[0] / lt, dt[1] / lt];
    if u[0] * v[0] + u[1] * v[1] > -FACING_DEG.to_radians().cos() {
        return None;
    }
    // Along `s` (from s.a, in its direction), and how far to its left
    // (into its area).
    let along = |p: [f64; 2]| {
        let d = sub(p, s.a);
        (d[0] * u[0] + d[1] * u[1], u[0] * d[1] - u[1] * d[0])
    };
    // `t` runs the other way: t.b comes first along `s`.
    let ((x0, o0), (x1, o1)) = (along(t.b), along(t.a));
    if x1 - x0 <= 0.0 {
        return None;
    }
    let k = (o1 - o0) / (x1 - x0);
    let off = |x: f64| o0 + k * (x - x0);
    let (mut lo, mut hi) = (x0.max(0.0), x1.min(ls));
    if hi <= lo {
        return None;
    }
    // The gap is right of `s` (negative offset). Where `t` reaches into
    // `s`'s area by more than the noise, the edges overlap or cross: no
    // gap, or a notch where they cross, which stays.
    if off(lo).max(off(hi)) > TOUCH_NOISE_MM {
        return None;
    }
    // The run is where the gap is no wider than the weld gap. Where it
    // ends inside both edges, the gap is open there.
    if k > 0.0 {
        lo = lo.max(x0 + (-WELD_GAP_MM - o0) / k);
    } else if k < 0.0 {
        hi = hi.min(x0 + (-WELD_GAP_MM - o0) / k);
    } else if o0 < -WELD_GAP_MM {
        return None;
    }
    if hi - lo <= TOUCH_NOISE_MM {
        return None;
    }
    // The points of the fill: on `s`, on `t` (or on `s` where `t` reaches
    // over it), exactly the edges' own ends where the run ends there.
    let on_s = |x: f64| {
        if x <= 0.0 {
            s.a
        } else if x >= ls {
            s.b
        } else {
            [s.a[0] + u[0] * x, s.a[1] + u[1] * x]
        }
    };
    let on_t = |x: f64| {
        if x <= x0 {
            t.b
        } else if x >= x1 {
            t.a
        } else {
            let o = off(x).min(0.0);
            [s.a[0] + u[0] * x - u[1] * o, s.a[1] + u[1] * x + u[0] * o]
        }
    };
    let (ns, nt) = ([-u[1], u[0]], [-v[1], v[0]]);
    // How far each side reaches into its area: in full along the middle of
    // its edge, less near the edge's own ends (the corners of its area).
    let ramp = FILL_REACH_MM / FILL_TAPER;
    let reach = |d0: f64, d1: f64| FILL_REACH_MM.min(FILL_TAPER * d0.min(d1).max(0.0));
    let stops = |e0: f64, e1: f64| {
        let mut xs = vec![lo];
        xs.extend(
            [e0 + ramp, e1 - ramp]
                .into_iter()
                .filter(|&x| x > lo && x < hi),
        );
        xs.push(hi);
        xs.sort_by(f64::total_cmp);
        xs
    };
    let push = |p: [f64; 2], n: [f64; 2], r: f64| [p[0] + n[0] * r, p[1] + n[1] * r];
    let mut fill: Contour = stops(0.0, ls)
        .into_iter()
        .map(|x| push(on_s(x), ns, reach(x, ls - x)))
        .collect();
    fill.extend(
        stops(x0, x1)
            .into_iter()
            .rev()
            .map(|x| push(on_t(x), nt, reach(x - x0, x1 - x))),
    );
    fill.dedup();
    if signed_area(&fill) < 0.0 {
        fill.reverse();
    }
    Some((fill, hi - lo))
}

fn signed_area(c: &[[f64; 2]]) -> f64 {
    let n = c.len();
    (0..n)
        .map(|i| {
            let (a, b) = (c[i], c[(i + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f64>()
        / 2.0
}

/// Calls `f` once for every pair of `edges` of different sets whose
/// boxes, grown by [`WELD_GAP_MM`], meet. The boxes go into square cells
/// about their mean size, and each pair is tested in the one cell that
/// holds the low corner of where the two boxes meet, so no pair is seen
/// twice and nothing is hashed.
fn near_pairs(edges: &[Edge], mut f: impl FnMut(&Edge, &Edge)) {
    if edges.len() < 2 {
        return;
    }
    let boxes: Vec<Rect> = edges
        .iter()
        .map(|e| {
            Rect::from_points((e.a[0], e.a[1]), (e.b[0], e.b[1])).inflate(WELD_GAP_MM, WELD_GAP_MM)
        })
        .collect();
    let mean = boxes.iter().map(|b| b.width().max(b.height())).sum::<f64>() / boxes.len() as f64;
    let size = mean.max(1e-3);
    let cell = |v: f64| {
        let k = (v / size).floor();
        (k.is_finite() && k.abs() < 1e15).then_some(k as i64)
    };
    // (cell x, cell y, edge) for every cell of every box; a box over too
    // many cells is tested against every other box instead.
    let mut keys: Vec<(i64, i64, usize)> = Vec::new();
    let mut huge: Vec<usize> = Vec::new();
    for (i, b) in boxes.iter().enumerate() {
        match (cell(b.x0), cell(b.y0), cell(b.x1), cell(b.y1)) {
            (Some(x0), Some(y0), Some(x1), Some(y1))
                if (x1 - x0 + 1).saturating_mul(y1 - y0 + 1) <= MAX_EDGE_CELLS =>
            {
                for x in x0..=x1 {
                    for y in y0..=y1 {
                        keys.push((x, y, i));
                    }
                }
            }
            _ => huge.push(i),
        }
    }
    keys.sort_unstable();
    let mut test = |i: usize, j: usize| {
        let (a, b) = (&edges[i], &edges[j]);
        if a.set != b.set && boxes_meet(boxes[i], boxes[j]) {
            f(a, b);
        }
    };
    for group in keys.chunk_by(|p, q| (p.0, p.1) == (q.0, q.1)) {
        let here = (group[0].0, group[0].1);
        for (k, &(_, _, i)) in group.iter().enumerate() {
            for &(_, _, j) in &group[k + 1..] {
                let (bi, bj) = (boxes[i], boxes[j]);
                if (cell(bi.x0.max(bj.x0)), cell(bi.y0.max(bj.y0))) == (Some(here.0), Some(here.1))
                {
                    test(i.min(j), i.max(j));
                }
            }
        }
    }
    let mut is_huge = vec![false; edges.len()];
    for &h in &huge {
        is_huge[h] = true;
    }
    for &h in &huge {
        for (j, &other_huge) in is_huge.iter().enumerate() {
            if j != h && (!other_huge || j > h) {
                test(h.min(j), h.max(j));
            }
        }
    }
}

/// A box of an edge over more cells than this is tested against every
/// other edge instead (a long edge among many short ones).
const MAX_EDGE_CELLS: i64 = 64;

/// The fills of the seams between the painted areas of different source
/// paths of a weld, of one member or of several: every place where an
/// edge of one faces an edge of another across no more than
/// [`WELD_GAP_MM`] ([`facing`]). Two touching paths of one object weld
/// without a slit, like two touching objects. Never a notch, wedge or
/// slot inside one path, so a lone path welds exactly as its plain union.
fn seam_fills(members: &[(&[CutPath], &[Painted])]) -> Vec<Contour> {
    let mut edges = Vec::new();
    let paths = members.iter().flat_map(|(_, painted)| painted.iter());
    for (set, p) in paths.enumerate() {
        edges_of(&p.area, set, &mut edges);
    }
    let mut out = Vec::new();
    near_pairs(&edges, |s, t| {
        if let Some((fill, _)) = facing(s, t) {
            out.push(fill);
        }
    });
    out
}

/// The length along which the edges of `a` and `b` face each other across
/// no more than [`WELD_GAP_MM`] ([`facing`]): the run that a weld of the
/// two fills.
fn facing_run(a: &[Contour], b: &[Contour]) -> f64 {
    let mut edges = Vec::new();
    edges_of(a, 0, &mut edges);
    edges_of(b, 1, &mut edges);
    let mut run = 0.0;
    near_pairs(&edges, |s, t| {
        if let Some((_, l)) = facing(s, t) {
            run += l;
        }
    });
    run
}

/// The pieces of one object in visible outline, alone: the cuts of each
/// source path (`pieces`, cut as object outlines) without what its later
/// paths (`painted`) cover, and whether anything was left out.
pub(crate) fn visible_alone(
    pieces: &[CutPiece],
    painted: &[Painted],
    tol: f64,
) -> (Vec<CutPiece>, bool) {
    let mut out = Vec::new();
    let mut clipped = false;
    for piece in pieces {
        let later = piece
            .source
            .map_or(&[][..], |i| painted.get(i + 1..).unwrap_or_default());
        // Grown by the join tolerance: an edge just outside counts too.
        let near = super::CLOSE_TOLERANCE_MM;
        let b = piece.path.bounding_box().inflate(near, near);
        let cover: Vec<Contour> = later
            .iter()
            .filter(|p| p.area_box.is_some_and(|a| boxes_meet(a, b)))
            .flat_map(|p| p.area.iter().cloned())
            .collect();
        let (parts, changed) = clip_piece(piece, &cover, tol);
        clipped |= changed;
        out.extend(parts);
    }
    (out, clipped)
}

/// The parts of `piece` outside the painted area `cover` (oriented
/// contours, read with the non-zero rule). A part along the edge of
/// `cover` is left out: the shape in front cuts it. `piece` itself when
/// nothing of it is covered, so a ring stays closed; otherwise open paths,
/// joined where they meet. Curves are flattened within `tol / 2`.
pub(super) fn clip_piece(piece: &CutPiece, cover: &[Contour], tol: f64) -> (Vec<CutPiece>, bool) {
    if cover.is_empty() {
        return (vec![piece.clone()], false);
    }
    let mut lines: Vec<Contour> = Vec::new();
    for sub in subpaths(piece.path.iter()) {
        let mut points = sub.points(tol / 2.0);
        if sub.closed
            && let Some(first) = points.first().copied()
        {
            points.push(first);
        }
        if points.len() >= 2 {
            lines.push(points);
        }
    }
    let length = |c: &[Contour]| -> f64 {
        c.iter()
            .flat_map(|p| p.windows(2))
            .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
            .sum()
    };
    // The edge is never part of the result. With `invert`, i_overlay
    // turns `boundary_included` around (true leaves the edge out of the
    // outside part; pinned by `spurs_keep_both_sides_and_leave_the_edge`).
    let rule = ClipRule {
        invert: true,
        boundary_included: true,
    };
    let cover = cover.to_vec();
    let clipped: Vec<Contour> = lines.clip_by_as::<i64>(&cover, OverlayFill::NonZero, rule);
    // A part that runs along the edge of the cover within the join
    // tolerance, just outside it, is that edge too: the shape in front
    // cuts it, so it is left out (cut once, not twice a hair apart). A
    // short part that crosses the band (where the cut meets the front
    // shape's edge) stays.
    let band = edge_band(&cover, super::CLOSE_TOLERANCE_MM);
    let away: Vec<Contour> = clipped.clip_by_as::<i64>(&band, OverlayFill::NonZero, rule);
    let along: Vec<Contour> = clipped.clip_by_as::<i64>(
        &band,
        OverlayFill::NonZero,
        ClipRule {
            invert: false,
            boundary_included: false,
        },
    );
    // A part that ends on the cover's edge is where the cut meets the
    // front shape: it stays, also at a shallow angle (down to
    // `MEET_MIN_DEG`), so the two cuts meet and leave no bridge.
    // Only the two ends of the few parts in the band are asked, so a plain
    // walk over the cover's edges is enough.
    let on_edge = |p: [f64; 2]| {
        cover.iter().any(|c| {
            let n = c.len();
            (0..n).any(|k| {
                let (a, b) = (c[k], c[(k + 1) % n]);
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let len2 = dx * dx + dy * dy;
                let t = if len2 > 0.0 {
                    (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                (p[0] - a[0] - dx * t).hypot(p[1] - a[1] - dy * t) <= 1e-6
            })
        })
    };
    let meets = |c: &Contour| {
        c.first().is_some_and(|p| on_edge(*p)) || c.last().is_some_and(|p| on_edge(*p))
    };
    let meet_reach = super::CLOSE_TOLERANCE_MM / MEET_MIN_DEG.to_radians().sin();
    let crossing = along.into_iter().filter(|c| {
        let l = length(std::slice::from_ref(c));
        l <= 3.0 * super::CLOSE_TOLERANCE_MM || (l <= meet_reach && meets(c))
    });
    let kept: Vec<Contour> = away.into_iter().chain(crossing).collect();
    let before = length(&lines);
    if (before - length(&kept)).abs() <= 1e-9 * before.max(1.0) {
        return (vec![piece.clone()], false);
    }
    let pieces = chain_once(&kept)
        .into_iter()
        .map(|c| straight(&c))
        .filter(|c| c.len() >= 2)
        .map(|c| {
            let closed = c.len() >= 4 && c.first() == c.last();
            let path = if closed {
                ring(&c[..c.len() - 1])
            } else {
                let mut path = BezPath::new();
                path.move_to(Point::new(c[0][0], c[0][1]));
                for q in &c[1..] {
                    path.line_to(Point::new(q[0], q[1]));
                }
                path
            };
            CutPiece {
                source: piece.source,
                label: piece.label.clone(),
                path,
                dash: false,
            }
        })
        .collect();
    (pieces, true)
}

/// The shallowest angle at which a cut that meets a front shape's edge
/// still reaches it exactly, in degrees. Below it, the cut stops where it
/// comes within the join tolerance of the edge: a bridge of at most that
/// tolerance, far below a plotter step.
const MEET_MIN_DEG: f64 = 5.0;

/// `line` without the vertices that lie on a straight run (where the
/// clips split a segment), so a clipped edge stays one segment.
fn straight(line: &[[f64; 2]]) -> Contour {
    let mut out: Contour = Vec::with_capacity(line.len());
    for &p in line {
        if out.len() >= 2 {
            let (a, b) = (out[out.len() - 2], out[out.len() - 1]);
            let (u, v) = ([b[0] - a[0], b[1] - a[1]], [p[0] - b[0], p[1] - b[1]]);
            let cross = u[0] * v[1] - u[1] * v[0];
            let dot = u[0] * v[0] + u[1] * v[1];
            let scale = u[0].hypot(u[1]) * v[0].hypot(v[1]);
            if dot > 0.0 && cross.abs() <= 1e-9 * scale {
                out.pop();
            }
        }
        out.push(p);
    }
    out
}

/// One rectangle per edge of the closed `contours`, `half` to each side,
/// all wound the same way: the band along their edges.
fn edge_band(contours: &[Contour], half: f64) -> Vec<Contour> {
    let mut out = Vec::new();
    for c in contours {
        let n = c.len();
        for k in 0..n {
            let (a, b) = (c[k], c[(k + 1) % n]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len = dx.hypot(dy);
            if len <= 0.0 {
                continue;
            }
            // Grown a little along the edge too, so the corners are in.
            let (ux, uy) = (dx * half / len, dy * half / len);
            let (nx, ny) = (-uy, ux);
            out.push(vec![
                [a[0] - ux - nx, a[1] - uy - ny],
                [b[0] + ux - nx, b[1] + uy - ny],
                [b[0] + ux + nx, b[1] + uy + ny],
                [a[0] - ux + nx, a[1] - uy + ny],
            ]);
        }
    }
    out
}

/// Boxes sorted into a grid of cells about one box wide, built once, for
/// asking which boxes meet a box. A box that would cover too many cells,
/// and a query that would, fall back to a plain walk over the boxes.
#[derive(Debug)]
pub(crate) struct BoxGrid {
    boxes: Vec<Option<Rect>>,
    cell: f64,
    cells: std::collections::HashMap<(i64, i64), Vec<usize>>,
    huge: Vec<usize>,
}

/// A box over more cells than this is not put into the grid.
const MAX_GRID_CELLS: i64 = 4096;

impl BoxGrid {
    pub(crate) fn new(boxes: Vec<Option<Rect>>) -> Self {
        let sides: Vec<f64> = boxes
            .iter()
            .flatten()
            .map(|b| b.width().max(b.height()))
            .collect();
        let mean = sides.iter().sum::<f64>() / sides.len().max(1) as f64;
        let mut grid = Self {
            boxes,
            cell: mean.max(1e-3),
            cells: Default::default(),
            huge: Vec::new(),
        };
        for i in 0..grid.boxes.len() {
            let Some(b) = grid.boxes[i] else {
                continue;
            };
            match grid.span(b) {
                Some((x0, y0, x1, y1)) => {
                    for x in x0..=x1 {
                        for y in y0..=y1 {
                            grid.cells.entry((x, y)).or_default().push(i);
                        }
                    }
                }
                None => grid.huge.push(i),
            }
        }
        grid
    }

    /// The cells of `b`, or `None` when they are too many.
    /// Huge or broken coordinates (beyond the i64 range, NaN) never
    /// overflow: such a box is "too many cells".
    fn span(&self, b: Rect) -> Option<(i64, i64, i64, i64)> {
        let c = |v: f64| {
            let k = (v / self.cell).floor();
            (k.is_finite() && k.abs() < 1e15).then_some(k as i64)
        };
        let (x0, y0, x1, y1) = (c(b.x0)?, c(b.y0)?, c(b.x1)?, c(b.y1)?);
        let w = x1.checked_sub(x0)?.checked_add(1)?;
        let h = y1.checked_sub(y0)?.checked_add(1)?;
        (w > 0 && h > 0 && w.checked_mul(h)? <= MAX_GRID_CELLS).then_some((x0, y0, x1, y1))
    }

    /// Calls `f` once with the index of every box that meets `b`, in no
    /// particular order.
    pub(crate) fn query(&self, b: Rect, mut f: impl FnMut(usize)) {
        let mut test = |i: usize| {
            #[cfg(test)]
            tests::BOX_TESTS.with(|n| n.set(n.get() + 1));
            if self.boxes[i].is_some_and(|a| boxes_meet(a, b)) {
                f(i);
            }
        };
        let Some((x0, y0, x1, y1)) = self.span(b) else {
            (0..self.boxes.len()).for_each(test);
            return;
        };
        let mut seen = std::collections::HashSet::new();
        for x in x0..=x1 {
            for y in y0..=y1 {
                for &i in self.cells.get(&(x, y)).into_iter().flatten() {
                    if seen.insert(i) {
                        test(i);
                    }
                }
            }
        }
        for &i in &self.huge {
            test(i);
        }
    }
}

/// True if the painted areas `a` and `b` overlap with an area larger than
/// the tolerance squared.
fn areas_overlap(a: &[Contour], b: &[Contour], tol: f64) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let mut options = OverlayOptions::<f64>::default();
    options.min_output_area = tol * tol;
    let (a, b) = (a.to_vec(), b.to_vec());
    !FloatOverlay::with_subj_and_clip_custom(&a, &b, options, Solver::default())
        .overlay(OverlayRule::Intersect, OverlayFill::NonZero)
        .is_empty()
}

/// True if the areas `a` and `b` overlap, however small the shared area.
/// Areas that only touch along an edge or at a point share no area and do
/// not count.
fn areas_meet(a: &[Contour], b: &[Contour]) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let mut options = OverlayOptions::<f64>::default();
    options.min_output_area = 0.0;
    let (a, b) = (a.to_vec(), b.to_vec());
    !FloatOverlay::with_subj_and_clip_custom(&a, &b, options, Solver::default())
        .overlay(OverlayRule::Intersect, OverlayFill::NonZero)
        .is_empty()
}

/// Areas whose edges face each other along no more than this, in mm,
/// only touch at a point (a corner on a corner): they do not weld. Two
/// squares corner to corner cut as two squares, as a person cutting vinyl
/// expects (a point holds nothing together), and the knife never runs
/// through that point twice.
const POINT_TOUCH_MM: f64 = 2.0 * WELD_GAP_MM;

/// True if the painted areas `a` and `b` weld: they overlap (by more than
/// the tolerance squared), or their edges face each other across no more
/// than [`WELD_GAP_MM`] (touching or nearly touching) along more than
/// [`POINT_TOUCH_MM`].
fn areas_weld(a: &[Contour], b: &[Contour], tol: f64) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    areas_overlap(a, b, tol) || facing_run(a, b) > POINT_TOUCH_MM
}

/// Whether `o` covers what lies behind it in visible outline: every shown
/// object with painted area does, cut or not.
fn covers(o: &JobObject) -> bool {
    o.visible
}

/// The objects of `objects`, in document order, that cover a part of a
/// visible outline object behind them in their step: of its painted area,
/// or of its cuts, as [`apply`] clips them (an edge they share). `cut` is
/// the geometry of `objects`.
pub(crate) fn coverers(objects: &[JobObject], cut: &CutGeometry) -> BTreeSet<ObjectId> {
    let tol = tolerance_of(cut.tolerance_mm);
    let mut out = BTreeSet::new();
    for (k, back) in objects.iter().enumerate() {
        if back.cut.mode != CutMode::VisibleOutline || !back.cut_enabled {
            continue;
        }
        let Some(solo) = cut.solo.get(&back.id) else {
            continue;
        };
        let area_of = |o: &JobObject, solo: &Solo| -> Vec<Contour> {
            solo.painted(o, tol, cut.min_width_mm)
                .iter()
                .flat_map(|p| p.area.iter().cloned())
                .collect()
        };
        let own = area_of(back, solo);
        for front in objects[k + 1..]
            .iter()
            .filter(|o| covers(o) && o.step == back.step)
        {
            if out.contains(&front.id) {
                continue;
            }
            let Some(shapes) = cut.solo.get(&front.id) else {
                continue;
            };
            let area = area_of(front, shapes);
            if areas_meet(&own, &area)
                || solo
                    .pieces
                    .iter()
                    .any(|piece| clip_piece(piece, &area, tol).1)
            {
                out.insert(front.id);
            }
        }
    }
    out
}

/// Works out the cross-object modes of `objects` over the first layer
/// already in `out` (its solo pieces), and writes the final pieces, facts
/// and boxes of the objects in those modes.
/// Returns false, with `out` left half done, if `stop` said so first.
pub(super) fn apply(
    objects: &[JobObject],
    out: &mut CutGeometry,
    tol: f64,
    min_width: f64,
    stop: &dyn Fn() -> bool,
) -> bool {
    let tol = tolerance_of(tol);
    let painted = |k: usize| -> &[Painted] {
        let o = &objects[k];
        out.solo[&o.id].painted(o, tol, min_width)
    };
    let area_of = |k: usize| -> (Vec<Contour>, Option<Rect>) {
        let parts = painted(k);
        let area: Vec<Contour> = parts.iter().flat_map(|p| p.area.iter().cloned()).collect();
        let b = parts
            .iter()
            .filter_map(|p| p.area_box)
            .reduce(|a, b| a.union(b));
        (area, b)
    };

    // Merged outline: groups of overlapping shown, cut objects with the
    // same keep mode.
    let candidates: Vec<usize> = (0..objects.len())
        .filter(|&k| {
            let o = &objects[k];
            o.cut.mode == CutMode::MergedOutline && o.visible && o.cut_enabled
        })
        .collect();
    let mut welds: Vec<(usize, Vec<usize>)> = Vec::new();
    if candidates.len() > 1 {
        let areas: Vec<(Vec<Contour>, Option<Rect>)> =
            candidates.iter().map(|&k| area_of(k)).collect();
        let mut root: Vec<usize> = (0..candidates.len()).collect();
        fn find(root: &mut [usize], mut a: usize) -> usize {
            while root[a] != a {
                root[a] = root[root[a]];
                a = root[a];
            }
            a
        }
        // Only candidates whose boxes meet are compared (a grid of boxes),
        // so a sheet of many objects costs about as many tests as it has
        // objects, not their square.
        let grid = BoxGrid::new(areas.iter().map(|a| a.1).collect());
        for a in 0..candidates.len() {
            let Some(ba) = areas[a].1 else {
                continue;
            };
            // Grown by the weld gap: areas this close weld too.
            let ba = ba.inflate(WELD_GAP_MM, WELD_GAP_MM);
            let mut near = Vec::new();
            grid.query(ba, |b| {
                if b > a {
                    near.push(b);
                }
            });
            for b in near {
                let (oa, ob) = (&objects[candidates[a]], &objects[candidates[b]]);
                if oa.keep != ob.keep || find(&mut root, a) == find(&mut root, b) {
                    continue;
                }
                if areas_weld(&areas[a].0, &areas[b].0, tol) {
                    let (ra, rb) = (find(&mut root, a), find(&mut root, b));
                    root[ra.max(rb)] = ra.min(rb);
                }
            }
        }
        let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (a, &k) in candidates.iter().enumerate() {
            let r = find(&mut root, a);
            groups.entry(r).or_default().push(k);
        }
        welds = groups
            .into_values()
            .filter(|g| g.len() > 1)
            .map(|g| (g[0], g))
            .collect();
    }
    let mut welded = Vec::new();
    for (back, group) in &welds {
        if stop() {
            return false;
        }
        let members: Vec<(&[CutPath], &[Painted])> = group
            .iter()
            .map(|&k| (objects[k].geometry.as_slice(), painted(k)))
            .collect();
        let (pieces, facts) = weld(&members, tol, min_width);
        welded.push((*back, group.clone(), pieces, facts));
    }

    // Visible outline: clipped by every shown painted area in front. The
    // painted paths of the shown objects sit in a grid of boxes, so each
    // piece is compared only with the shapes near it.
    let mut visible = Vec::new();
    if objects
        .iter()
        .any(|o| o.cut.mode == CutMode::VisibleOutline)
    {
        let first = objects
            .iter()
            .position(|o| o.cut.mode == CutMode::VisibleOutline)
            .unwrap_or(0);
        let shapes: Vec<(usize, &Painted)> = (first + 1..objects.len())
            .filter(|&j| covers(&objects[j]))
            .flat_map(|j| painted(j).iter().map(move |p| (j, p)))
            .filter(|(_, p)| p.area_box.is_some())
            .collect();
        let grid = BoxGrid::new(shapes.iter().map(|(_, p)| p.area_box).collect());
        // The painted areas in front of object `k` whose boxes meet `b`.
        let cover_of = |k: usize, b: Rect| -> Vec<Contour> {
            let mut hits = Vec::new();
            grid.query(b, |i| {
                if shapes[i].0 > k {
                    hits.push(i);
                }
            });
            hits.sort_unstable();
            hits.into_iter()
                .flat_map(|i| shapes[i].1.area.iter().cloned())
                .collect()
        };
        for (k, o) in objects.iter().enumerate().skip(first) {
            if o.cut.mode != CutMode::VisibleOutline {
                continue;
            }
            if stop() {
                return false;
            }
            let base = out.solo[&o.id].pieces.clone();
            let mut pieces = Vec::new();
            let mut clipped = out.solo[&o.id].clipped;
            for piece in base.iter() {
                // Grown by the join tolerance: an edge just outside a
                // front shape is its edge too.
                let near = super::CLOSE_TOLERANCE_MM;
                let cover = cover_of(k, piece.path.bounding_box().inflate(near, near));
                let (parts, changed) = clip_piece(piece, &cover, tol);
                clipped |= changed;
                pieces.extend(parts);
            }
            let covered = !base.is_empty() && pieces.is_empty();
            let mut facts = out.facts(o.id);
            let mut seen = Vec::new();
            // The outline of what is left of a clipped object: its pieces
            // are no rings, so the plan reads this for what is kept.
            let mut region = Vec::new();
            if clipped && !covered {
                let (own, own_box) = area_of(k);
                let cover = own_box.map_or_else(Vec::new, |b| cover_of(k, b));
                let stroked = o.geometry.iter().any(|p| p.paint.stroke.is_some());
                for shape in visible_region(&own, &cover, tol) {
                    let w = mean_width(std::slice::from_ref(&shape));
                    seen.push((w, contours_box(&shape)));
                    if w >= min_width {
                        region.extend(shape);
                        continue;
                    }
                    // A seen strip thinner than the knife's narrowest
                    // feature, as for any filled sliver: its own cut is
                    // dropped (the front shape's cut stays), and a stroked
                    // one is cut once, along its middle.
                    let source = thin_strip(&mut pieces, &shape);
                    if w >= tol {
                        match stroked
                            .then(|| super::sliver_once(&shape, &[], min_width))
                            .flatten()
                        {
                            Some(path) => pieces.push(CutPiece {
                                source,
                                label: source
                                    .and_then(|i| o.geometry.get(i))
                                    .and_then(|p| p.label.clone()),
                                path,
                                dash: false,
                            }),
                            None => facts.slivers += 1,
                        }
                    }
                }
            }
            let region = (o.visible && o.cut_enabled && !region.is_empty()).then_some(region);
            visible.push((o.id, covered, pieces, region, facts, seen));
        }
    }

    for (back, group, pieces, facts) in welded {
        let back_id = objects[back].id;
        let weld_box = pieces
            .iter()
            .map(|p| p.path.bounding_box())
            .reduce(|a, b| a.union(b));
        let own = out.bounds(back_id);
        let b = match (own, weld_box) {
            (Some(a), Some(b)) => Some(a.union(b)),
            (a, b) => a.or(b),
        };
        out.per_object.insert(back_id, std::sync::Arc::new(pieces));
        out.facts.insert(back_id, facts);
        out.bounds.insert(back_id, b);
        for &k in &group[1..] {
            let id = objects[k].id;
            out.per_object.insert(id, std::sync::Arc::new(Vec::new()));
            out.facts.insert(id, PieceFacts::default());
            out.merged_into.insert(id, back_id);
        }
    }
    for (id, covered, pieces, region, facts, seen) in visible {
        out.per_object.insert(id, std::sync::Arc::new(pieces));
        out.facts.insert(id, facts);
        if !seen.is_empty() {
            out.seen_shapes.insert(id, seen);
        }
        if covered {
            out.covered.insert(id);
        }
        if let Some(region) = region.filter(|r| !r.is_empty()) {
            out.regions.insert(id, std::sync::Arc::new(region));
        }
    }
    true
}

/// Takes the pieces of a visible outline that run along the seen strip
/// `shape` (every vertex on its edge) out of `pieces`, and gives the
/// source path of the first one.
fn thin_strip(pieces: &mut Vec<CutPiece>, shape: &[Contour]) -> Option<usize> {
    let edges: Vec<Contour> = shape
        .iter()
        .filter_map(|c| {
            let mut c = c.clone();
            c.push(*c.first()?);
            Some(c)
        })
        .collect();
    let refs: Vec<&[[f64; 2]]> = edges.iter().map(Vec::as_slice).collect();
    let index = super::NearIndex::new(&refs, 1e-3);
    let mut source = None;
    pieces.retain(|p| {
        let on = p
            .path
            .elements()
            .iter()
            .filter_map(|e| e.end_point())
            .all(|q| index.near([q.x, q.y]));
        if on {
            source = source.or(p.source);
        }
        !on
    });
    source
}

/// The painted area `own` without what `cover` covers, as shapes (an
/// outer edge and its holes): what is seen of a visible outline. Every
/// edge of it is cut, by the object itself or by a shape in front. Where
/// the two share an edge, no hair stays along it: it would join seen parts
/// that are apart, and a strip too thin to cut would pass as part of a
/// wide one.
fn visible_region(own: &[Contour], cover: &[Contour], tol: f64) -> Vec<Vec<Contour>> {
    uncovered(own, cover, tol)
        .into_iter()
        .flat_map(|shape| super::hairs::without_hairs(shape, tol * tol))
        .collect()
}

/// [`visible_region`] as the boolean leaves it, hairs and all.
fn uncovered(own: &[Contour], cover: &[Contour], tol: f64) -> Vec<Vec<Contour>> {
    if own.is_empty() {
        return Vec::new();
    }
    let mut options = OverlayOptions::<f64>::default();
    options.min_output_area = tol * tol;
    let (own, cover) = (own.to_vec(), cover.to_vec());
    let rule = if cover.is_empty() {
        OverlayRule::Subject
    } else {
        OverlayRule::Difference
    };
    FloatOverlay::with_subj_and_clip_custom(&own, &cover, options, Solver::default())
        .overlay(rule, OverlayFill::NonZero)
        .into_iter()
        .map(|shape| {
            shape
                .into_iter()
                .filter(|c| c.len() >= 3)
                .collect::<Vec<_>>()
        })
        .filter(|shape| !shape.is_empty())
        .collect()
}

/// True if `a` and `b` would weld when both were set to merged outline:
/// both shown and cut, the same keep mode, and painted areas that overlap.
/// What the "Merge into one outline" fix checks before it is offered, so
/// it is offered only when it clears the hint.
pub(crate) fn would_weld(a: &JobObject, b: &JobObject, tol: f64, min_width: f64) -> bool {
    if !(a.visible && a.cut_enabled && b.visible && b.cut_enabled) || a.keep != b.keep {
        return false;
    }
    let tol = tolerance_of(tol);
    let area = |o: &JobObject| -> Vec<Contour> {
        let options = CutOptions {
            mode: CutMode::MergedOutline,
            ..o.cut
        };
        let affine = o.transform.affine(o.local_bounds);
        o.geometry
            .iter()
            .flat_map(|p| painted(p, &options, affine, tol, min_width).area)
            .collect()
    };
    areas_weld(&area(a), &area(b), tol)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    thread_local! {
        /// How many boxes the grids of the cross-object pass tested on
        /// this thread.
        pub(crate) static BOX_TESTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// `areas_meet` counts shared area only: squares that touch along an
    /// edge do not meet, a sliver of overlap does.
    #[test]
    fn areas_meet_counts_overlap_not_edge_contact() {
        let square = |x: f64| -> Vec<Contour> {
            vec![vec![[x, 0.0], [x + 10.0, 0.0], [x + 10.0, 10.0], [x, 10.0]]]
        };
        assert!(!areas_meet(&square(0.0), &square(10.0)), "edge contact");
        assert!(areas_meet(&square(0.0), &square(9.999)), "overlap");
        assert!(!areas_meet(&square(0.0), &square(20.0)), "apart");
    }

    /// A shape in front that shares a stretch of the edge of the one behind
    /// and reaches past its other side, both turned: a left and a right
    /// part are seen, and no hair along the shared edge joins them.
    #[test]
    fn what_is_seen_beside_a_shared_edge_has_no_hair() {
        use super::super::hairs::tests::{doubled, random};
        let (mut joined, mut hairs) = (0, 0.0);
        for seed in 1..=60u64 {
            let mut r = random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
            let (s, c) = (6.3 * r()).sin_cos();
            let turn = |p: [f64; 2]| [p[0] * c - p[1] * s, p[0] * s + p[1] * c];
            let top: Vec<[f64; 2]> = (0..=12)
                .map(|k| [5.0 * f64::from(k), 20.0 + 3.0 * r()])
                .collect();
            let mut own = vec![[0.0, 0.0], [60.0, 0.0]];
            own.extend(top.iter().rev());
            let on = |a: [f64; 2], b: [f64; 2], t: f64| {
                [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
            };
            // From somewhere on one edge to somewhere on the same or a
            // later one.
            let i = 1 + (4.0 * r()) as usize;
            let j = i + (6.0 * r()) as usize;
            let mut front = vec![on(top[i], top[i + 1], 0.1 + 0.3 * r())];
            front.extend(&top[i + 1..=j]);
            front.push(on(top[j], top[j + 1], 0.6 + 0.3 * r()));
            front.extend([[45.0, -5.0], [12.0, -5.0]]);
            let own: Contour = own.into_iter().map(turn).collect();
            let front: Contour = front.into_iter().map(turn).collect();
            let raw = uncovered(
                std::slice::from_ref(&own),
                std::slice::from_ref(&front),
                0.01,
            );
            joined += usize::from(raw.len() == 1);
            hairs += doubled(&raw);
            let seen = visible_region(&[own], &[front], 0.01);
            assert_eq!(seen.len(), 2, "seed {seed}: left and right");
            assert_eq!(doubled(&seen), 0.0, "seed {seed}");
        }
        // As the boolean leaves it.
        assert!(hairs > 1.0 && joined > 0, "{hairs} mm, {joined} joined");
    }

    /// `n` squares of 8 mm on a grid, each overlapping its neighbours by
    /// 1 mm, all in `mode`.
    fn sheet(n: usize, mode: CutMode) -> Vec<JobObject> {
        use flatcraft_core::document::{Document, JobSettings, Source};
        let mut doc = Document::new(JobSettings::single("cameo2", "cardstock-light", "a4"));
        let side = (n as f64).sqrt().ceil() as usize;
        for k in 0..n {
            let (x, y) = ((k % side) as f64 * 7.0, (k / side) as f64 * 7.0);
            let path = Rect::new(x, y, x + 8.0, y + 8.0).to_path(0.01);
            let id = doc.add(
                format!("s{k}"),
                Source::Svg {
                    name: "s.svg".into(),
                    bytes: Vec::new().into(),
                },
                vec![CutPath {
                    path,
                    color: None,
                    label: None,
                    paint: Default::default(),
                }],
            );
            let o = doc.get_mut(id).unwrap();
            o.transform.center_mm = o.local_bounds.center();
            o.cut.mode = mode;
        }
        crate::job::JobInput::objects_of(&doc)
    }

    /// The box tests of one build of the cross-object pass grow about
    /// linearly with the number of objects: four times the objects may
    /// cost at most six times the tests (a square would be sixteen).
    #[test]
    fn the_cross_object_pass_is_not_quadratic() {
        for mode in [CutMode::MergedOutline, CutMode::VisibleOutline] {
            let tests_for = |n: usize| {
                let objects = sheet(n, mode);
                BOX_TESTS.with(|c| c.set(0));
                let _ = crate::cutgeom::objects_cut_geometry(&objects, 0.01, 0.125, None);
                BOX_TESTS.with(|c| c.get())
            };
            let (small, large) = (tests_for(100), tests_for(400));
            assert!(small > 0, "{mode:?}");
            assert!(
                large <= 6 * small,
                "{mode:?}: {small} tests for 100 objects, {large} for 400"
            );
        }
    }

    /// Coordinates far beyond the i64 range of the cells, or not finite,
    /// never overflow or walk billions of cells: such a box is tested on
    /// every query, and such a query tests every box.
    #[test]
    fn the_box_grid_takes_huge_coordinates() {
        let boxes = vec![
            Some(Rect::new(0.0, 0.0, 1.0, 1.0)),
            Some(Rect::new(1e25, 1e25, 1e25 + 1.0, 1e25 + 1.0)),
            Some(Rect::new(-1e300, -1e300, 1e300, 1e300)),
            Some(Rect::new(f64::NAN, 0.0, 1.0, 1.0)),
        ];
        let grid = BoxGrid::new(boxes);
        for q in [
            Rect::new(-1e30, -1e30, 1.0, 1.0),
            Rect::new(1e25, 1e25, 1e25 + 1.0, 1e25 + 1.0),
            Rect::new(0.5, 0.5, 0.6, 0.6),
        ] {
            let mut got = Vec::new();
            grid.query(q, |i| got.push(i));
            got.sort_unstable();
            assert!(got.contains(&2), "{q:?}: {got:?}");
        }
        let mut got = Vec::new();
        grid.query(Rect::new(0.5, 0.5, 0.6, 0.6), |i| got.push(i));
        got.sort_unstable();
        assert_eq!(got, [0, 2]);
    }

    /// A path of straight lines through `points`, closed.
    fn polygon(points: &[(f64, f64)]) -> CutPath {
        let mut p = BezPath::new();
        p.move_to(points[0]);
        for q in &points[1..] {
            p.line_to(*q);
        }
        p.close_path();
        CutPath {
            path: p,
            color: None,
            label: None,
            paint: Default::default(),
        }
    }

    /// A 20 mm square with a V-notch from its top edge, 10 mm deep and
    /// `deg` wide at the tip, each side made of `n` short segments.
    fn notched(deg: f64, n: usize) -> CutPath {
        let half = 10.0 * (deg.to_radians() / 2.0).tan();
        let mut pts = vec![(0.0, 0.0), (20.0, 0.0), (20.0, 20.0)];
        for k in 0..=n {
            let f = k as f64 / n as f64;
            pts.push((10.0 + half * (1.0 - f), 20.0 - 10.0 * f));
        }
        for k in 1..=n {
            let f = k as f64 / n as f64;
            pts.push((10.0 - half * f, 10.0 + 10.0 * f));
        }
        pts.push((0.0, 20.0));
        polygon(&pts)
    }

    /// The weld of one object is exactly the plain union of its painted
    /// area, as before Task 20c: no notch, cusp, wedge or slot of a single
    /// object is filled, however narrow.
    #[test]
    fn a_lone_object_welds_as_its_plain_union() {
        let tol = 0.01;
        let min_width = crate::report::min_width_mm(0.25);
        let f32_noise = |v: f64| f64::from(v as f32);
        let mut cases: Vec<(String, Vec<CutPath>)> = Vec::new();
        for deg in [8.0, 4.0, 2.0, 1.0] {
            cases.push((format!("V-notch {deg} deg"), vec![notched(deg, 40)]));
        }
        // A straight-sided wedge slot: 0.02 mm open, 10 mm deep.
        cases.push((
            "wedge slot".into(),
            vec![polygon(&[
                (0.0, 0.0),
                (20.0, 0.0),
                (20.0, 20.0),
                (10.01, 20.0),
                (10.0, 10.0),
                (9.99, 20.0),
                (0.0, 20.0),
            ])],
        ));
        // A slot 0.008 mm wide and 10 mm deep, with a flat end.
        cases.push((
            "0.008 slot".into(),
            vec![polygon(&[
                (0.0, 0.0),
                (20.0, 0.0),
                (20.0, 20.0),
                (10.004, 20.0),
                (10.004, 10.0),
                (9.996, 10.0),
                (9.996, 20.0),
                (0.0, 20.0),
            ])],
        ));
        // Two subpaths of one path that touch, with the import's noise.
        let mut two = BezPath::new();
        for (x0, x1) in [(20.0, 70.0), (70.0, 120.0)] {
            let (x0, x1) = (f32_noise(x0 + 1e-6), f32_noise(x1 - 1e-6));
            two.move_to((x0, 20.0));
            two.line_to((x1, 20.0));
            two.line_to((x1, 70.0));
            two.line_to((x0, 70.0));
            two.close_path();
        }
        cases.push((
            "touching subpaths".into(),
            vec![CutPath {
                path: two,
                color: None,
                label: None,
                paint: Default::default(),
            }],
        ));
        // A cusp: the curved triangle between two tangent circles and a
        // line, its tip where the circles touch.
        let mut cusp = BezPath::new();
        cusp.move_to((50.0, 30.0));
        let arc = |c: (f64, f64), a0: f64| kurbo::Arc {
            center: c.into(),
            radii: (10.0, 10.0).into(),
            start_angle: a0,
            sweep_angle: std::f64::consts::FRAC_PI_2,
            x_rotation: 0.0,
        };
        cusp.extend(arc((40.0, 30.0), 0.0).append_iter(1e-4));
        cusp.line_to((60.0, 40.0));
        cusp.extend(arc((60.0, 30.0), std::f64::consts::FRAC_PI_2).append_iter(1e-4));
        cusp.close_path();
        cases.push((
            "cusp".into(),
            vec![CutPath {
                path: cusp,
                color: None,
                label: None,
                paint: Default::default(),
            }],
        ));
        let options = CutOptions {
            mode: CutMode::MergedOutline,
            ..CutOptions::default()
        };
        for (name, paths) in cases {
            let painted: Vec<Painted> = paths
                .iter()
                .map(|p| super::painted(p, &options, Affine::IDENTITY, tol, min_width))
                .collect();
            let (pieces, _) = weld(&[(paths.as_slice(), painted.as_slice())], tol, min_width);
            // The weld before Task 20c: the plain union, its thin shapes
            // left out.
            let contours: Vec<Contour> = painted.iter().flat_map(|p| p.area.clone()).collect();
            let want: Vec<BezPath> = boolean(&contours, &[], OverlayFill::NonZero, tol)
                .into_iter()
                .filter(|s| {
                    let w = mean_width(std::slice::from_ref(s));
                    w >= tol && w >= min_width
                })
                .flatten()
                .filter(|c| c.len() >= 3)
                .map(|c| ring(&c))
                .collect();
            let got: Vec<BezPath> = pieces.into_iter().map(|p| p.path).collect();
            assert!(!want.is_empty(), "{name}");
            assert_eq!(got, want, "{name}");
        }
    }

    #[test]
    fn a_fill_only_sliver_in_the_hole_of_a_stroked_ring_is_dropped() {
        // One merged object: a large ring cut as a stroke outline, and a
        // fill-only strip 0.05 mm thin in its hole. Their boxes meet, but
        // the strip is no part of the stroked area: it is dropped and
        // counted, not cut along its middle.
        let ccw = |pts: &[(f64, f64)]| -> Contour { pts.iter().map(|&(x, y)| [x, y]).collect() };
        let ring = vec![
            ccw(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)]),
            ccw(&[(10.0, 10.0), (10.0, 90.0), (90.0, 90.0), (90.0, 10.0)]),
        ];
        let strip = vec![ccw(&[
            (25.0, 50.0),
            (75.0, 50.0),
            (75.0, 50.05),
            (25.0, 50.05),
        ])];
        let mut stroked = polygon(&[(5.0, 5.0), (95.0, 5.0), (95.0, 95.0), (5.0, 95.0)]);
        stroked.paint.stroke = Some(flatcraft_core::geometry::StrokeInfo {
            width_mm: 10.0,
            join: flatcraft_core::geometry::Join::Round,
            cap: flatcraft_core::geometry::Cap::Round,
        });
        let filled = polygon(&[(25.0, 50.0), (75.0, 50.0), (75.0, 50.05), (25.0, 50.05)]);
        let geometry = [stroked, filled];
        let painted = [
            Painted {
                area_box: contours_box(&ring),
                area: ring,
                ..Painted::default()
            },
            Painted {
                area_box: contours_box(&strip),
                area: strip,
                ..Painted::default()
            },
        ];
        let (pieces, facts) = weld(&[(&geometry[..], &painted[..])], 0.01, 0.125);
        assert_eq!(facts.slivers, 1, "{pieces:?}");
        assert_eq!(pieces.len(), 2, "the ring's two edges only: {pieces:?}");
        assert!(
            pieces
                .iter()
                .all(|p| p.path.elements().last() == Some(&kurbo::PathEl::ClosePath))
        );
    }

    #[test]
    fn the_weld_fills_every_pair_the_quality_check_calls_parallel() {
        // Structural: edges the quality check counts as one edge cut twice
        // (within PARALLEL_DEG) always face within FACING_DEG.
        assert_eq!(FACING_DEG, 2.0 * flatcraft_sim::source::PARALLEL_DEG);
    }

    /// The painted areas run counter-clockwise (positive area) round their
    /// outsides: the fill of a gap pushes each side into the area on the
    /// left of its edge.
    #[test]
    fn painted_outsides_run_counter_clockwise() {
        let options = CutOptions::default();
        for path in [
            polygon(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]),
            polygon(&[(0.0, 0.0), (0.0, 10.0), (10.0, 10.0), (10.0, 0.0)]),
        ] {
            let area = painted(&path, &options, Affine::IDENTITY, 0.01, 0.0).area;
            assert_eq!(area.len(), 1);
            assert!(signed_area(&area[0]) > 0.0);
        }
    }

    #[test]
    fn the_box_grid_finds_exactly_the_boxes_that_meet() {
        let boxes: Vec<Option<Rect>> = (0..50)
            .map(|k| {
                let x = f64::from(k % 10) * 5.0;
                let y = f64::from(k / 10) * 5.0;
                (k % 7 != 3).then(|| Rect::new(x, y, x + 6.0, y + 6.0))
            })
            .chain([Some(Rect::new(-1e6, -1e6, 1e6, 1e6))])
            .collect();
        let grid = BoxGrid::new(boxes.clone());
        for q in [
            Rect::new(0.0, 0.0, 1.0, 1.0),
            Rect::new(12.0, 7.0, 13.0, 30.0),
            Rect::new(-1e7, -1e7, 1e7, 1e7),
        ] {
            let mut got = Vec::new();
            grid.query(q, |i| got.push(i));
            got.sort_unstable();
            let want: Vec<usize> = (0..boxes.len())
                .filter(|&i| boxes[i].is_some_and(|a| boxes_meet(a, q)))
                .collect();
            assert_eq!(got, want, "{q:?}");
        }
    }
}
