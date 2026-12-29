//! The dashes of one flattened line: where a fold, tear-off or dashed line
//! is cut, in mat mm.
//!
//! Fold and tear-off lines are fitted: the line is split at its corners
//! into runs, and each run gets a whole number of periods, stretched or
//! shrunk a little so it ends the same way at both ends. A fold run ends in
//! half a gap of material, so the line folds cleanly up to its corners. A
//! tear-off run ends in half a cut at a corner, so the halves of the two
//! runs meet in one L-shaped cut through the corner, and in a whole cut at
//! an open end. A smooth closed line is one loop with its seam at the first
//! point. Dashed lines are not fitted: the pattern runs from the start of
//! the path round every corner, as SVG draws it.
//!
//! Everything depends on the order of the points only, never on the
//! direction a shape faces on the mat, so a mirrored line gets mirrored
//! dashes. Dashes are listed in path order and direction; the job cuts
//! the dashes of a run one after another, from whichever end of the line
//! the planner reaches first.

use std::sync::Arc;

use flatcraft_core::line_style::LineStyle;
use kurbo::{BezPath, PathEl, Point, Shape as _};

use super::{Contour, CutGeometry, CutPiece, StyledLine};
use crate::job::JobObject;
use crate::report::PEN_MIN_WIDTH_MM;

/// A corner turns the direction by more than this, degrees, summed over
/// [`CORNER_WINDOW_MM`] of the line.
pub const CORNER_DEG: f64 = 25.0;
/// The length of line over which turns add up to a corner, mm. One corner
/// at most per window.
pub const CORNER_WINDOW_MM: f64 = 0.5;
/// The shortest gap, mm: a gap is never shorter, so the cuts on both sides
/// never weld. Fitting shrinks a gap at most down to it, and a shorter gap
/// (a scaled file pattern) is raised to it.
pub const MIN_GAP_MM: f64 = 0.1;
/// How far a run may shrink and stretch its periods: a whole number of
/// periods with a factor from `FIT.0` up is taken, the one nearest 1 wins.
/// `FIT.1` is the stretch a run shows at most when it is long enough for a
/// second period; a stretch beyond it is still taken, it never makes a stub.
pub const FIT: (f64, f64) = (0.75, 1.33);

/// The length of the shortest dash a pen (no blade) cuts, mm.
const PEN_MIN_DASH_MM: f64 = 0.2;
/// The shortest dash in the narrowest widths the knife cuts.
const MIN_DASH_WIDTHS: f64 = 8.0;
/// Points closer than this are one point, and positions closer than this
/// are one position, mm.
const EPS: f64 = 1e-9;

/// The most dashes a line gets, or a line of hundreds of kilometres in a
/// damaged file takes all the memory. A line with more is cut whole, and the
/// report says so (`too_many_dashes`): it can lie on the mat, as a long
/// zigzag does.
const MOST_DASHES: f64 = 200_000.0;

/// How a line is dashed, in mat mm.
#[derive(Debug, Clone, PartialEq)]
pub enum Dashing {
    Fold { cut: f64, gap: f64 },
    TearOff { cut: f64, gap: f64 },
    Dashed { pattern: Vec<f64>, offset: f64 },
}

impl Dashing {
    /// The length of a dash with its gap, on average, as [`layout`] raises
    /// them.
    fn period(&self, min_dash: f64) -> f64 {
        match self {
            Self::Fold { cut, gap } | Self::TearOff { cut, gap } => {
                cut.max(min_dash) + gap.max(MIN_GAP_MM)
            }
            Self::Dashed { pattern, .. } => {
                // An odd pattern repeats twice, dashes and gaps swapped.
                let twice = pattern.iter().chain(pattern).enumerate();
                let raised = twice.map(|(i, v)| match i % 2 {
                    0 => v.max(min_dash),
                    _ => v.max(MIN_GAP_MM),
                });
                raised.sum::<f64>() / pattern.len() as f64
            }
        }
    }
}

/// The dashing of a line style; `None` for a solid line and for no line.
/// A dash pattern is in the object's own units and is scaled by `scale`
/// (the square root of the object's area scale); fold and tear-off lengths
/// are mat mm already.
pub fn dashing(style: &LineStyle, scale: f64) -> Option<Dashing> {
    match style {
        LineStyle::Fold { cut_mm, gap_mm } => Some(Dashing::Fold {
            cut: *cut_mm,
            gap: *gap_mm,
        }),
        LineStyle::TearOff { cut_mm, gap_mm } => Some(Dashing::TearOff {
            cut: *cut_mm,
            gap: *gap_mm,
        }),
        LineStyle::Dashed {
            pattern_mm,
            offset_mm,
        } => Some(Dashing::Dashed {
            pattern: pattern_mm.iter().map(|v| v * scale).collect(),
            offset: offset_mm * scale,
        }),
        LineStyle::Cut | LineStyle::None => None,
    }
}

/// The shortest dash the knife cuts cleanly, mm: four blade offsets (eight
/// of the narrowest widths `min_width_mm`), or 0.2 mm for a pen.
pub fn min_dash_mm(min_width_mm: f64) -> f64 {
    if min_width_mm <= PEN_MIN_WIDTH_MM {
        PEN_MIN_DASH_MM
    } else {
        MIN_DASH_WIDTHS * min_width_mm
    }
}

/// The corners of a flattened line, as indices into `line` in path order.
/// A corner is where the direction turns by more than [`CORNER_DEG`] over
/// [`CORNER_WINDOW_MM`] of the line, at the point of most turn, one per
/// window: a small arc is one corner, a large one none. The ends of an
/// open line are never corners.
pub fn corners(line: &[Point], closed: bool) -> Vec<usize> {
    let keep = distinct(line, closed);
    let pts: Vec<Point> = keep.iter().map(|&i| line[i]).collect();
    corners_of(&pts, closed)
        .into_iter()
        .map(|j| keep[j])
        .collect()
}

/// The dashes of one flattened line, each an open polyline, in path order
/// and direction. A tear-off dash through a corner has the corner as a
/// middle point. Cuts shorter than `min_dash` are raised to it and gaps
/// shorter than [`MIN_GAP_MM`] to that; a piece of a dash left shorter than
/// `min_dash` is not cut. A line that would get more than [`MOST_DASHES`]
/// stays one piece.
pub fn layout(line: &[Point], closed: bool, d: &Dashing, min_dash: f64) -> Vec<Vec<Point>> {
    let pts: Vec<Point> = distinct(line, closed).iter().map(|&i| line[i]).collect();
    if pts.len() < 2 {
        return Vec::new();
    }
    let min_dash = if min_dash.is_finite() {
        min_dash.max(0.0)
    } else {
        0.0
    };
    if too_many(&pts, closed, d, min_dash) {
        let mut whole = pts;
        if closed {
            whole.push(whole[0]);
        }
        return vec![whole];
    }
    match d {
        Dashing::Fold { cut, gap } => perforate(&pts, closed, Kind::Fold, *cut, *gap, min_dash),
        Dashing::TearOff { cut, gap } => {
            perforate(&pts, closed, Kind::TearOff, *cut, *gap, min_dash)
        }
        Dashing::Dashed { pattern, offset } => dash(&pts, closed, pattern, *offset, min_dash),
    }
}

/// Whether the line would get more than [`MOST_DASHES`].
fn too_many(line: &[Point], closed: bool, d: &Dashing, min_dash: f64) -> bool {
    let around = match line {
        [first, .., last] if closed => last.distance(*first),
        _ => 0.0,
    };
    (length(line) + around) / d.period(min_dash) > MOST_DASHES
}

// ---------------------------------------------------------------- the layer

/// The last layer of the cut: the lines of each object that are not cut
/// solid ([`super::Solo`] split them out, or [`take_wholes`] took the
/// final pieces of a cross-object mode). Fold, tear-off and dashed lines
/// are laid out ([`layout`]) and their dashes appended to the object's
/// pieces, after every solid piece, so the index of a solid piece never
/// moves; each dash is marked `dash`. A used bridge span is never cut
/// through: the dashes are clipped against the spans, and a piece of a
/// dash left shorter than the shortest dash is dropped. None lines, and
/// lines of a dashed style too short for one dash, go to
/// [`CutGeometry::uncut`]. A dash pattern scales with the object.
/// `min_width_mm` is the one the geometry is built with; the lines were
/// flattened within its tolerance when they were split out.
pub(super) fn apply(objects: &[JobObject], out: &mut CutGeometry, tol: f64, min_width_mm: f64) {
    let min_dash = min_dash_mm(min_width_mm);
    let mut wholes = std::mem::take(&mut out.wholes);
    let mut zones: Option<Vec<Contour>> = None;
    for o in objects {
        let Some(solo) = out.solo.get(&o.id) else {
            continue;
        };
        let scale = crate::line_styles::pattern_scale(&o.transform);
        // The lines of a cross-object mode depend on the other objects:
        // they are laid out afresh. An object's own lines are laid out once
        // and kept with its solo.
        let (styled, laid) = match wholes.remove(&o.id) {
            Some(lines) => {
                let laid = Arc::new(dashes_of(&lines, scale, min_dash));
                (lines, laid)
            }
            None if solo.styled.is_empty() => continue,
            None => {
                let laid = solo
                    .dashes
                    .get_or_init(|| Arc::new(dashes_of(&solo.styled, scale, min_dash)))
                    .clone();
                (solo.styled.clone(), laid)
            }
        };
        let dashes = &laid.pieces;
        // Not cut: the None lines, and the lines too short for one dash.
        let none: Vec<StyledLine> = styled
            .iter()
            .enumerate()
            .filter(|(i, l)| l.style == LineStyle::None || laid.short.contains(i))
            .map(|(_, l)| l.clone())
            .collect();
        let zones = zones.get_or_insert_with(|| {
            out.bridges
                .as_ref()
                .map_or_else(Vec::new, |b| b.used_zones())
        });
        // Test patterns and Visible outline objects are never bridged, so
        // their cuts are not clipped either (as for any open cut).
        let bridged = o.cut_enabled
            && o.test_pattern.is_none()
            && o.cut.mode != flatcraft_core::document::CutMode::VisibleOutline;
        let dashes: Vec<CutPiece> = if bridged && !zones.is_empty() {
            clip_to_zones(dashes, zones, tol, min_dash)
        } else {
            dashes.to_vec()
        };
        if !dashes.is_empty() {
            // An object welded into another (a bridge or a merged outline
            // joined them) has its pieces cut with the object that holds
            // them, so its dashes go there too, with no source of the
            // holder's own.
            let holder = holder_of(out, o.id);
            let mut pieces = out.pieces(holder).to_vec();
            if holder == o.id {
                pieces.extend(dashes);
            } else {
                pieces.extend(dashes.into_iter().map(|d| CutPiece {
                    source: None,
                    label: None,
                    ..d
                }));
            }
            out.per_object.insert(holder, Arc::new(pieces));
        }
        if let Some(whole) = &laid.whole {
            out.whole.insert(o.id, whole.clone());
        }
        // Lines not cut stay with their own object, which the canvas draws.
        if !none.is_empty() {
            out.uncut.insert(o.id, Arc::new(none));
        }
    }
}

/// The cross-object modes read only the object's own style: the final
/// pieces of each object in merged or visible outline whose style is not
/// Cut become its styled lines, which [`apply`] lays out, and the object
/// keeps no piece, no region and no seen shape (a dashed weld keeps no
/// material). A weld's pieces belong to its backmost object, so that
/// object's style counts; the others hold no piece. A None object has
/// nothing cut, so no box either.
pub(super) fn take_wholes(objects: &[JobObject], out: &mut CutGeometry, tol: f64) {
    let tolerance = if tol.is_finite() {
        tol.max(super::MIN_TOLERANCE_MM)
    } else {
        super::MIN_TOLERANCE_MM
    };
    for o in objects {
        if !o.cut.mode.is_cross_object()
            || o.bridge.is_some()
            || out.merged_into.contains_key(&o.id)
        {
            continue;
        }
        let Some(style) = o
            .line_styles
            .as_deref()
            .map(|s| &s.object)
            .filter(|s| !s.is_cut())
        else {
            continue;
        };
        let pieces = out
            .per_object
            .insert(o.id, Arc::default())
            .unwrap_or_default();
        let mut lines = Vec::new();
        for p in pieces.iter() {
            for (part, closed) in crate::shapes::index::subpaths(&p.path) {
                let path = super::flat_line(&part, closed, tolerance);
                if !flatcraft_core::geometry::has_segments(&path) {
                    continue;
                }
                lines.push(StyledLine {
                    source: p.source,
                    label: p.label.clone(),
                    ring: None,
                    style: style.clone(),
                    path,
                });
            }
        }
        out.regions.remove(&o.id);
        out.seen_shapes.remove(&o.id);
        if *style == LineStyle::None {
            out.bounds.insert(o.id, None);
        }
        if !lines.is_empty() {
            out.wholes.insert(o.id, Arc::new(lines));
        }
    }
}

/// `dashes` without what lies in `zones` (the used bridge spans, grown),
/// each part in the dash's own direction and in order along it; a part
/// shorter than `min_dash` is dropped.
fn clip_to_zones(dashes: &[CutPiece], zones: &[Contour], tol: f64, min_dash: f64) -> Vec<CutPiece> {
    let Some(zb) = crate::bridge::span::contours_box(zones) else {
        return dashes.to_vec();
    };
    let mut out = Vec::with_capacity(dashes.len());
    for d in dashes {
        let b = d.path.bounding_box();
        let cover: Vec<Contour> = zones
            .iter()
            .filter(|c| {
                crate::bridge::span::contours_box(std::slice::from_ref(c))
                    .is_some_and(|cb| meets(cb, b))
            })
            .cloned()
            .collect();
        if !meets(b, zb) || cover.is_empty() {
            out.push(d.clone());
            continue;
        }
        let (parts, clipped) = super::cross::clip_piece(d, &cover, tol);
        if !clipped {
            out.push(d.clone());
            continue;
        }
        let (line, _) = polyline(&d.path);
        let along = Path::new(line);
        let mut kept: Vec<(f64, CutPiece)> = parts
            .into_iter()
            .filter_map(|p| {
                let (mut pts, _) = polyline(&p.path);
                if pts.len() < 2 || length(&pts) < min_dash - EPS {
                    return None;
                }
                let (a, b) = (along.at_point(pts[0]), along.at_point(pts[pts.len() - 1]));
                if b < a {
                    pts.reverse();
                }
                Some((a.min(b), dash_piece(d, &pts)))
            })
            .collect();
        kept.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.extend(kept.into_iter().map(|(_, p)| p));
    }
    out
}

fn meets(a: kurbo::Rect, b: kurbo::Rect) -> bool {
    a.x0 <= b.x1 && b.x0 <= a.x1 && a.y0 <= b.y1 && b.y0 <= a.y1
}

/// A dash of `of` (its source and label) along `pts`.
fn dash_piece(of: &CutPiece, pts: &[Point]) -> CutPiece {
    let mut path = BezPath::new();
    if let Some((first, rest)) = pts.split_first() {
        path.move_to(*first);
        for q in rest {
            path.line_to(*q);
        }
    }
    CutPiece {
        source: of.source,
        label: of.label.clone(),
        path,
        dash: true,
    }
}

/// The object that holds the pieces of `id`: the end of its
/// `merged_into` chain, or itself.
fn holder_of(out: &CutGeometry, id: super::ObjectId) -> super::ObjectId {
    let mut at = id;
    // A chain never loops; the bound only guards against a broken map.
    for _ in 0..=out.merged_into.len() {
        match out.merged_into.get(&at) {
            Some(next) if *next != at => at = *next,
            _ => break,
        }
    }
    at
}

/// The dashes of the styled lines of one object, laid out.
#[derive(Debug, Default)]
pub(crate) struct Laid {
    /// The dashes as cut pieces, in line order.
    pub pieces: Vec<CutPiece>,
    /// The lines (indices into the lines laid out) of a dashed style that
    /// got no dash: too short for one, so they are not cut at all.
    pub short: Vec<usize>,
    /// What stayed whole, `None` when nothing did.
    pub whole: Option<Whole>,
}

/// The lines of an object that get more dashes than a line can have, so
/// they are cut whole.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Whole {
    pub lines: usize,
    /// The styles of its other lines, which are dashed.
    pub dashed: Vec<LineStyle>,
}

/// The dashes of `lines` as cut pieces, in line order; a dash pattern is
/// scaled by `scale`. A dash shorter than `min_dash` is never cut.
fn dashes_of(lines: &[StyledLine], scale: f64, min_dash: f64) -> Laid {
    let mut out = Vec::new();
    let mut short = Vec::new();
    let mut whole = Whole::default();
    for (i, l) in lines.iter().enumerate() {
        let Some(d) = dashing(&l.style, scale) else {
            continue;
        };
        let before = out.len();
        let (points, closed) = polyline(&l.path);
        if too_many(&points, closed, &d, min_dash) {
            whole.lines += 1;
        } else if !whole.dashed.contains(&l.style) {
            whole.dashed.push(l.style.clone());
        }
        for dash in layout(&points, closed, &d, min_dash) {
            if length(&dash) < min_dash - EPS {
                continue;
            }
            let mut path = BezPath::new();
            let Some((first, rest)) = dash.split_first() else {
                continue;
            };
            path.move_to(*first);
            for q in rest {
                path.line_to(*q);
            }
            out.push(CutPiece {
                source: l.source,
                label: l.label.clone(),
                path,
                dash: true,
            });
        }
        if out.len() == before {
            short.push(i);
        }
    }
    Laid {
        pieces: out,
        short,
        whole: Some(whole).filter(|w| w.lines > 0),
    }
}

/// The points of a flattened line and whether it is closed.
fn polyline(path: &BezPath) -> (Vec<Point>, bool) {
    let mut points = Vec::new();
    let mut closed = false;
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) | PathEl::LineTo(p) => points.push(p),
            PathEl::ClosePath => closed = true,
            // A styled line is flattened when it is split out.
            PathEl::QuadTo(..) | PathEl::CurveTo(..) => {}
        }
    }
    (points, closed)
}

fn length(line: &[Point]) -> f64 {
    line.windows(2).map(|w| w[0].distance(w[1])).sum()
}

// ---------------------------------------------------------------- polyline

/// The indices of the points of `line` that are not repeats of the point
/// before; a closed line also loses repeats of its first point at the end.
fn distinct(line: &[Point], closed: bool) -> Vec<usize> {
    let mut keep: Vec<usize> = Vec::with_capacity(line.len());
    for (i, p) in line.iter().enumerate() {
        if !(p.x.is_finite() && p.y.is_finite()) {
            continue;
        }
        if keep.last().is_none_or(|&k| line[k].distance(*p) > EPS) {
            keep.push(i);
        }
    }
    if closed {
        while keep.len() > 1 && line[keep[0]].distance(line[*keep.last().unwrap()]) <= EPS {
            keep.pop();
        }
    }
    keep
}

/// An open polyline with the distance along it of each point.
struct Path {
    pts: Vec<Point>,
    at: Vec<f64>,
}

impl Path {
    fn new(pts: Vec<Point>) -> Self {
        let mut at = Vec::with_capacity(pts.len());
        let mut s = 0.0;
        for (i, p) in pts.iter().enumerate() {
            if i > 0 {
                s += pts[i - 1].distance(*p);
            }
            at.push(s);
        }
        Self { pts, at }
    }

    /// A closed line `copies` times round, back to its first point.
    fn round(pts: &[Point], copies: usize) -> Self {
        let mut all: Vec<Point> = Vec::with_capacity(pts.len() * copies + 1);
        for _ in 0..copies {
            all.extend_from_slice(pts);
        }
        all.push(pts[0]);
        Self::new(all)
    }

    fn len(&self) -> f64 {
        *self.at.last().unwrap_or(&0.0)
    }

    fn point(&self, s: f64) -> Point {
        let n = self.pts.len();
        if n == 1 {
            return self.pts[0];
        }
        let i = self.at.partition_point(|&a| a <= s).clamp(1, n - 1) - 1;
        let span = self.at[i + 1] - self.at[i];
        let t = if span > 0.0 {
            ((s - self.at[i]) / span).clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.pts[i].lerp(self.pts[i + 1], t)
    }

    /// The distance along the line of the point on it nearest `p`.
    fn at_point(&self, p: Point) -> f64 {
        let mut best = (f64::INFINITY, 0.0);
        for (i, w) in self.pts.windows(2).enumerate() {
            let seg = kurbo::Line::new(w[0], w[1]);
            let near = kurbo::ParamCurveNearest::nearest(&seg, p, 1e-9);
            if near.distance_sq < best.0 {
                best = (
                    near.distance_sq,
                    self.at[i] + near.t * (self.at[i + 1] - self.at[i]),
                );
            }
        }
        best.1
    }

    /// The part between the distances `a` and `b`, with every point of the
    /// line strictly between them.
    fn slice(&self, a: f64, b: f64) -> Vec<Point> {
        let mut out = vec![self.point(a)];
        let from = self.at.partition_point(|&s| s <= a + EPS);
        let to = self.at.partition_point(|&s| s < b - EPS);
        if from < to {
            out.extend_from_slice(&self.pts[from..to]);
        }
        out.push(self.point(b));
        out
    }
}

// ---------------------------------------------------------------- corners

/// The corners of a line without repeated points, as indices into `pts`.
fn corners_of(pts: &[Point], closed: bool) -> Vec<usize> {
    let m = pts.len();
    if m < 3 {
        return Vec::new();
    }
    let path = Path::new(pts.to_vec());
    let total = if closed {
        path.len() + pts[m - 1].distance(pts[0])
    } else {
        path.len()
    };
    // The signed turn at every point that has a line on both sides.
    let turns: Vec<(usize, f64, f64)> = (0..m)
        .filter(|&j| closed || (j > 0 && j + 1 < m))
        .map(|j| {
            let a = pts[j] - pts[(j + m - 1) % m];
            let b = pts[(j + 1) % m] - pts[j];
            let cross = a.cross(b);
            let angle = cross.abs().atan2(a.dot(b));
            let turn = if cross < 0.0 { -angle } else { angle };
            (j, path.at[j], turn)
        })
        .collect();

    // Turns summed over the windows that start, end or are centred at each
    // point, so a bend spread over the window is found wherever its turns
    // lie. A closed line is laid out three times round so a window can
    // cross its start; on a line shorter than the window, a window covers
    // a little less than the whole line.
    let width = if closed {
        CORNER_WINDOW_MM.min(total * (1.0 - 1e-6))
    } else {
        CORNER_WINDOW_MM
    };
    let shifts: &[f64] = if closed { &[-1.0, 0.0, 1.0] } else { &[0.0] };
    let mut row: Vec<(f64, f64)> = Vec::with_capacity(turns.len() * shifts.len());
    for k in shifts {
        row.extend(turns.iter().map(|&(_, s, t)| (s + k * total, t)));
    }
    let mut sums = Vec::with_capacity(row.len() + 1);
    sums.push(0.0);
    for (_, t) in &row {
        sums.push(sums.last().unwrap() + t);
    }
    let limit = CORNER_DEG.to_radians();
    let mut candidates: Vec<(usize, f64, f64, f64)> = turns
        .iter()
        .filter_map(|&(j, s, t)| {
            let sum = |from: f64, to: f64| {
                let lo = row.partition_point(|&(r, _)| r < from - EPS);
                let hi = row.partition_point(|&(r, _)| r <= to + EPS);
                sums[hi] - sums[lo]
            };
            let window = [
                sum(s - width / 2.0, s + width / 2.0),
                sum(s, s + width),
                sum(s - width, s),
            ]
            .into_iter()
            .fold(0.0_f64, |a, w| a.max(w.abs()));
            (t.abs() > EPS && (t.abs() > limit || window.abs() > limit)).then_some((
                j,
                s,
                t.abs(),
                window.abs(),
            ))
        })
        .collect();
    candidates.sort_by(|a, b| {
        b.2.total_cmp(&a.2)
            .then(b.3.total_cmp(&a.3))
            .then(a.0.cmp(&b.0))
    });

    // One corner per window: the point of most turn wins.
    let apart = |a: f64, b: f64| {
        let d = (a - b).abs();
        if closed { d.min(total - d) } else { d }
    };
    let mut taken: Vec<(f64, usize)> = Vec::new();
    for (j, s, _, _) in candidates {
        let at = taken.partition_point(|&(p, _)| p < s);
        let mut near = Vec::with_capacity(4);
        if at > 0 {
            near.push(taken[at - 1].0);
        }
        if at < taken.len() {
            near.push(taken[at].0);
        }
        if closed && !taken.is_empty() {
            near.push(taken[0].0);
            near.push(taken[taken.len() - 1].0);
        }
        if near.iter().all(|&p| apart(p, s) >= CORNER_WINDOW_MM) {
            taken.insert(at, (s, j));
        }
    }
    taken.into_iter().map(|(_, j)| j).collect()
}

// ---------------------------------------------------------------- fold and tear-off

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Fold,
    TearOff,
}

/// How a run ends: at an open end of the line, or at a corner (or the seam
/// of a smooth loop), where a tear-off cut is halved.
#[derive(Clone, Copy, PartialEq)]
enum End {
    Open,
    Corner,
}

/// One dash along the line, from `a` to `b`. `head` and `tail` mark a
/// half-cut that starts or ends at a corner and wants to meet the half of
/// the next run there.
#[derive(Clone, Copy)]
struct Piece {
    a: f64,
    b: f64,
    head: bool,
    tail: bool,
}

fn perforate(
    pts: &[Point],
    closed: bool,
    kind: Kind,
    cut: f64,
    gap: f64,
    min_dash: f64,
) -> Vec<Vec<Point>> {
    let cut = cut.max(min_dash);
    let gap = gap.max(MIN_GAP_MM);
    if !(cut > 0.0 && cut.is_finite() && gap.is_finite()) {
        return Vec::new();
    }
    let corner_at = corners_of(pts, closed);
    let (path, runs, seam) = if closed {
        // Three times round, so a run and its last dash can pass the start.
        let path = Path::round(pts, 3);
        let total = path.len() / 3.0;
        let at: Vec<f64> = corner_at.iter().map(|&j| path.at[j]).collect();
        let runs: Vec<(f64, f64, End, End)> = if at.is_empty() {
            vec![(0.0, total, End::Corner, End::Corner)]
        } else {
            (0..at.len())
                .map(|i| {
                    let to = at.get(i + 1).copied().unwrap_or(at[0] + total);
                    (at[i], to, End::Corner, End::Corner)
                })
                .collect()
        };
        (path, runs, Some(total))
    } else {
        let path = Path::new(pts.to_vec());
        let mut cuts = vec![(0.0, End::Open)];
        cuts.extend(corner_at.iter().map(|&j| (path.at[j], End::Corner)));
        cuts.push((path.len(), End::Open));
        let runs = cuts
            .windows(2)
            .map(|w| (w[0].0, w[1].0, w[0].1, w[1].1))
            .collect();
        (path, runs, None)
    };

    let mut pieces: Vec<Piece> = Vec::new();
    for (from, to, e0, e1) in runs {
        run(
            &mut pieces,
            kind,
            from,
            to - from,
            e0,
            e1,
            cut,
            gap,
            min_dash,
        );
    }

    // Halves at one corner become one cut through it.
    let mut joined: Vec<Piece> = Vec::with_capacity(pieces.len());
    for p in pieces {
        match joined.last_mut() {
            Some(last) if p.head && last.tail && (p.a - last.b).abs() < EPS => {
                last.b = p.b;
                last.tail = p.tail;
            }
            _ => joined.push(p),
        }
    }
    if let Some(total) = seam
        && joined.len() > 1
    {
        let first = joined[0];
        let last = joined[joined.len() - 1];
        if first.head && last.tail && (last.b - (first.a + total)).abs() < EPS {
            let n = joined.len();
            joined[n - 1].b = first.b + total;
            joined.remove(0);
        }
    }

    joined
        .into_iter()
        .filter(|p| p.b - p.a >= min_dash - EPS && p.b - p.a > EPS)
        .map(|p| path.slice(p.a, p.b))
        .collect()
}

/// A whole number of periods for a run `len` long, whose cuts add up to
/// `cuts(n)` with `n` gaps between and round them: the number, the factor
/// for the cuts, and the gap. `None` when not even one period fits.
fn fit(len: f64, gap: f64, cuts: impl Fn(usize) -> f64) -> Option<(usize, f64, f64)> {
    let nominal = |n: usize| cuts(n) + n as f64 * gap;
    let per = nominal(2) - nominal(1);
    let guess = ((len - (nominal(1) - per)) / per).floor();
    let guess = if guess.is_finite() && guess >= 1.0 {
        guess as usize
    } else {
        1
    };
    let mut best: Option<(f64, usize, f64, f64)> = None;
    for n in guess.saturating_sub(1).max(1)..=guess + 1 {
        let k = len / nominal(n);
        let fitted = if k >= 1.0 {
            Some((k, gap * k))
        } else if k >= FIT.0 {
            let shrunk = (len - cuts(n)) / n as f64;
            (shrunk >= MIN_GAP_MM - EPS).then_some((1.0, shrunk))
        } else {
            None
        };
        if let Some((factor, g)) = fitted
            && best.is_none_or(|b| (k - 1.0).abs() < b.0)
        {
            best = Some(((k - 1.0).abs(), n, factor, g));
        }
    }
    best.map(|(_, n, factor, g)| (n, factor, g))
}

/// The pieces of one run from `from`, `len` long.
#[allow(clippy::too_many_arguments)]
fn run(
    out: &mut Vec<Piece>,
    kind: Kind,
    from: f64,
    len: f64,
    e0: End,
    e1: End,
    cut: f64,
    gap: f64,
    min_dash: f64,
) {
    let piece = |a: f64, b: f64| Piece {
        a,
        b,
        head: false,
        tail: false,
    };
    match kind {
        Kind::Fold => {
            let Some((n, factor, g)) = fit(len, gap, |n| n as f64 * cut) else {
                return;
            };
            let c = cut * factor;
            let mut x = from + g / 2.0;
            for _ in 0..n {
                out.push(piece(x, x + c));
                x += c + g;
            }
        }
        Kind::TearOff => {
            let end = |e: End| match e {
                End::Open => cut,
                End::Corner => cut / 2.0,
            };
            let (h0, h1) = (end(e0), end(e1));
            let Some((n, factor, g)) = fit(len, gap, |n| h0 + h1 + (n - 1) as f64 * cut) else {
                // Too short: one cut in the middle, with material kept at
                // a corner: half a gap, and never less than the shortest
                // gap from the half-cut of the next run.
                let margin = |e: End| match e {
                    End::Open => 0.0,
                    End::Corner => (gap / 2.0).max(MIN_GAP_MM),
                };
                let (m0, m1) = (margin(e0), margin(e1));
                let room = len - m0 - m1;
                let c = cut.min(room);
                if c >= min_dash - EPS && c > EPS {
                    let mid = from + m0 + room / 2.0;
                    out.push(piece(mid - c / 2.0, mid + c / 2.0));
                }
                return;
            };
            let c = cut * factor;
            out.push(Piece {
                head: e0 == End::Corner,
                ..piece(from, from + h0 * factor)
            });
            let mut x = from + h0 * factor + g;
            for _ in 1..n {
                out.push(piece(x, x + c));
                x += c + g;
            }
            out.push(Piece {
                tail: e1 == End::Corner,
                ..piece(from + len - h1 * factor, from + len)
            });
        }
    }
}

// ---------------------------------------------------------------- dashed

/// A dash pattern from the start of the path, as SVG draws it: the line
/// starts `offset` into the pattern, a negative offset counts back from its
/// end. A pattern dash shorter than `min_dash` is raised to it with its gap
/// kept; a dash cut short by an end of the path and left below `min_dash`
/// is dropped. On a closed line a dash that runs into the end of the path
/// and one that starts at its start are one dash across the seam. An odd
/// pattern repeats twice, an empty one is a solid line.
fn dash(
    pts: &[Point],
    closed: bool,
    pattern: &[f64],
    offset: f64,
    min_dash: f64,
) -> Vec<Vec<Point>> {
    let path = if closed {
        // Twice round, so a dash can cross the seam.
        Path::round(pts, 2)
    } else {
        Path::new(pts.to_vec())
    };
    let len = if closed { path.len() / 2.0 } else { path.len() };
    if len <= EPS {
        return Vec::new();
    }
    if pattern.is_empty() {
        return vec![path.slice(0.0, len)];
    }
    let mut lengths: Vec<f64> = pattern.to_vec();
    if lengths.len() % 2 == 1 {
        lengths.extend_from_slice(pattern);
    }
    for (i, v) in lengths.iter_mut().enumerate() {
        *v = if i % 2 == 0 {
            v.max(min_dash)
        } else {
            v.max(MIN_GAP_MM)
        };
    }
    let period: f64 = lengths.iter().sum();
    if !(period > 0.0 && period.is_finite()) {
        return Vec::new();
    }
    let mut phase = if offset.is_finite() {
        offset.rem_euclid(period)
    } else {
        0.0
    };
    let mut i = 0;
    while phase >= lengths[i] {
        phase -= lengths[i];
        i = (i + 1) % lengths.len();
    }
    let mut rest = lengths[i] - phase;
    let mut spans: Vec<(f64, f64)> = Vec::new();
    let mut u = 0.0;
    while u < len - EPS {
        let end = (u + rest).min(len);
        if i % 2 == 0 && end - u > EPS {
            spans.push((u, end));
        }
        u += rest;
        i = (i + 1) % lengths.len();
        rest = lengths[i];
    }
    if closed && spans.len() > 1 {
        let first = spans[0];
        let last = spans[spans.len() - 1];
        if first.0 <= EPS && (last.1 - len).abs() <= EPS {
            let n = spans.len();
            spans[n - 1].1 = len + first.1;
            spans.remove(0);
        }
    }
    spans
        .into_iter()
        .filter(|&(a, b)| b - a >= min_dash - EPS)
        .map(|(a, b)| path.slice(a, b))
        .collect()
}
