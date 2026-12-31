//! The geometry of bridges: the band of a bridge, the waste of the cut
//! before any bridge, and the spans where a band joins kept material to
//! kept material.
//!
//! - **Band:** the bridge's line stroked at its width, butt ends, round
//!   corners ([`band`]).
//! - **Waste:** what the plan counts as waste, from the cut before any
//!   bridge ([`Waste`]). Each cut object's closed rings give `odd` (their
//!   even-odd fill) and `any` (each ring filled alone, united). Then
//!   `kept = U{Pieces, Both} odd  U  (with a Stencil or Both object: the
//!   sheet - U{Stencil} odd - U{Pieces} any)` and `waste = sheet - kept`,
//!   the rule of `flatcraft_path::KeptMaterial`.
//! - **Span:** one connected part of band and waste ([`spans`]). It is
//!   used when its edge touches kept material in two or more stretches; a
//!   dangling end touches it once and is dropped.
//!
//! The waste is kept per object. [`Waste::near`] works out kept and waste
//! only near a box, from the objects whose box meets it, so one bridge on
//! a sheet of many letters runs booleans on the letters under it only.

use std::collections::BTreeMap;
use std::sync::Arc;

use flatcraft_core::document::{CutMode, KeepMode, ObjectId};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::core::solver::Solver;
use i_overlay::float::overlay::{FloatOverlay, OverlayOptions};
use i_overlay::mesh::float::outline::offset::OutlineOffset;
use i_overlay::mesh::float::stroke::offset::StrokeOffset;
use i_overlay::mesh::float::style::{LineJoin, OutlineStyle, StrokeStyle};
use kurbo::Rect;

use crate::cutgeom::cross::BoxGrid;
use crate::cutgeom::hairs::without_hairs;
use crate::cutgeom::{Contour, CutGeometry, for_overlay};
use crate::job::JobObject;

/// How far a span is grown to find the kept material it touches, mm.
pub const TOUCH_MM: f64 = 0.05;

/// The sheet reaches this far past every ring, mm: more than the longest
/// Auto bridge.
const SHEET_MARGIN_MM: f64 = 60.0;

/// The angle step of round joins and grown corners, radians: fine arcs up
/// to 20 mm.
const ARC_STEP: f64 = 0.1;

/// Shapes smaller than this are left out of every boolean, mm².
const MIN_AREA_MM2: f64 = 1e-6;

/// A part of the waste under a band smaller than this is left out, mm².
const MIN_PART_MM2: f64 = 1e-4;

/// A shape: its outer contour first, then its holes.
pub type Shape = Vec<Contour>;

/// The band of a bridge through the placed `points`, `width_mm` wide:
/// butt ends and round corners. Outer contours run one way, holes the
/// other (read with the non-zero rule).
pub fn band(points: &[[f64; 2]], width_mm: f64) -> Vec<Contour> {
    if points.len() < 2 || width_mm.is_nan() || width_mm <= 0.0 {
        return Vec::new();
    }
    let Some(line) = for_overlay(&[points.to_vec()]).first().cloned() else {
        return Vec::new();
    };
    line.stroke(
        StrokeStyle::new(width_mm).line_join(LineJoin::Round(ARC_STEP)),
        false,
    )
    .into_iter()
    .flatten()
    .filter(|c| c.len() >= 3)
    .collect()
}

/// The box every reader gives a bridge: the box of its centre line grown
/// by half its width. It holds the band. `None` without points.
pub fn band_box(points: &[[f64; 2]], width_mm: f64) -> Option<Rect> {
    let b = contours_box(std::slice::from_ref(&points.to_vec()))?;
    let half = width_mm / 2.0;
    Some(b.inflate(half, half))
}

/// The box of `contours`, `None` when they have no point.
pub(crate) fn contours_box(contours: &[Contour]) -> Option<Rect> {
    contours
        .iter()
        .flatten()
        .map(|p| Rect::from_points((p[0], p[1]), (p[0], p[1])))
        .reduce(|a, b| a.union(b))
}

fn boxes_meet(a: Rect, b: Rect) -> bool {
    a.x0 <= b.x1 && b.x0 <= a.x1 && a.y0 <= b.y1 && b.y0 <= a.y1
}

/// The contours of `shapes`, for a boolean.
pub(crate) fn flat(shapes: &[Shape]) -> Vec<Contour> {
    shapes.iter().flatten().cloned().collect()
}

/// The shapes of `subj` and `clip` under `rule`, both read with the
/// non-zero rule.
pub(crate) fn overlay(subj: &[Contour], clip: &[Contour], rule: OverlayRule) -> Vec<Shape> {
    overlay_with(subj, clip, rule, FillRule::NonZero)
}

/// The even-odd fill of `rings`: what one object's own rings enclose,
/// read as the planner reads them (piece, hole, piece in a hole).
pub(crate) fn overlay_eo(rings: &[Contour]) -> Vec<Shape> {
    overlay_with(rings, &[], OverlayRule::Subject, FillRule::EvenOdd)
}

fn overlay_with(
    subj: &[Contour],
    clip: &[Contour],
    rule: OverlayRule,
    fill: FillRule,
) -> Vec<Shape> {
    let (subj, clip) = (&*for_overlay(subj), &*for_overlay(clip));
    if subj.is_empty() && !matches!(rule, OverlayRule::Union | OverlayRule::Xor) {
        return Vec::new();
    }
    if subj.is_empty() && clip.is_empty() {
        return Vec::new();
    }
    let mut options = OverlayOptions::<f64, i64>::default();
    options.min_output_area = MIN_AREA_MM2;
    FloatOverlay::<[f64; 2], i64>::from_subj_and_clip_custom(subj, clip, options, Solver::default())
        .overlay(rule, fill)
        .into_iter()
        .map(|s| s.into_iter().filter(|c| c.len() >= 3).collect::<Shape>())
        .filter(|s: &Shape| !s.is_empty())
        .collect()
}

/// True if `a` and `b` share some area (touching along an edge does not
/// count).
pub(crate) fn overlaps(a: &[Contour], b: &[Contour]) -> bool {
    match (contours_box(a), contours_box(b)) {
        (Some(x), Some(y)) if boxes_meet(x, y) => {}
        _ => return false,
    }
    #[cfg(test)]
    tests::OVERLAPPED.with(|n| n.set(n.get() + a.len() + b.len()));
    !overlay(a, b, OverlayRule::Intersect).is_empty()
}

/// `shape` grown by `by` mm, with round corners.
pub(crate) fn grow(shape: &[Contour], by: f64) -> Vec<Contour> {
    let shape: Shape = for_overlay(shape).into_owned();
    shape
        .outline(&OutlineStyle::new(by).line_join(LineJoin::Round(ARC_STEP)))
        .into_iter()
        .flatten()
        .filter(|c| c.len() >= 3)
        .collect()
}

/// The signed area of a closed contour (shoelace).
pub(crate) fn signed_area(c: &[[f64; 2]]) -> f64 {
    let n = c.len();
    (0..n)
        .map(|k| {
            let (a, b) = (c[k], c[(k + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f64>()
        / 2.0
}

/// The area of `contours` read with the non-zero rule, for contours as the
/// booleans give them (outer edges one way, holes the other).
pub(crate) fn area(contours: &[Contour]) -> f64 {
    contours.iter().map(|c| signed_area(c)).sum::<f64>().abs()
}

fn rect_contour(r: Rect) -> Contour {
    vec![[r.x0, r.y0], [r.x1, r.y0], [r.x1, r.y1], [r.x0, r.y1]]
}

/// What the waste reads of one object.
#[derive(Debug, Clone)]
pub struct ObjectWaste {
    pub keep: KeepMode,
    /// True if it is cut, so it counts for kept material and waste.
    pub counted: bool,
    /// True for a test pattern and an object in Visible outline: they
    /// count for the waste, but a bridge never changes them.
    pub frozen: bool,
    /// The even-odd fill of its closed rings.
    pub odd: Vec<Shape>,
    /// Each of its closed rings filled alone, united.
    pub any: Vec<Shape>,
    /// The box of its rings.
    pub box_: Rect,
    /// The boxes of `odd`.
    odd_boxes: Arc<BoxGrid>,
}

impl ObjectWaste {
    /// True if `shape` shares some area with what its rings enclose. Only
    /// the shapes beside it are looked at: a page can have thousands.
    pub(crate) fn overlaps(&self, shape: &[Contour]) -> bool {
        let Some(b) = contours_box(shape) else {
            return false;
        };
        let mut beside = Vec::new();
        self.odd_boxes.query(b, |i| beside.push(i));
        beside.sort_unstable();
        let beside: Vec<Contour> = (beside.iter().flat_map(|i| &self.odd[*i]))
            .cloned()
            .collect();
        overlaps(shape, &beside)
    }
}

/// The waste of a cut before any bridge, per object (see the module
/// documentation). Built once per cut geometry.
#[derive(Debug)]
pub struct Waste {
    /// The shared sheet: the box of every counted ring, grown by
    /// [`SHEET_MARGIN_MM`].
    pub sheet: Rect,
    pub per_object: BTreeMap<ObjectId, ObjectWaste>,
    /// The boxes of the counted objects, in the order of `order`.
    grid: BoxGrid,
    /// The counted objects in document order.
    order: Vec<ObjectId>,
    /// True if some counted object keeps the sheet (Stencil or Both).
    sheets: bool,
    /// The test patterns among the objects.
    patterns: std::collections::BTreeSet<ObjectId>,
}

/// The closed rings an object cuts, as the planner reads them: each piece
/// flattened and cleaned the way the job does it, the closed lines only.
/// A clipped visible outline gives what is seen of it instead.
pub(crate) fn rings_of(out: &CutGeometry, id: ObjectId) -> Vec<Contour> {
    if let Some(region) = out.regions.get(&id) {
        return region.iter().filter(|c| c.len() >= 3).cloned().collect();
    }
    let tol = if out.tolerance_mm > 0.0 {
        out.tolerance_mm
    } else {
        crate::cutgeom::BOUNDS_TOLERANCE_MM
    };
    out.pieces(id)
        .iter()
        .flat_map(|p| flatcraft_path::shape_lines(&p.path, tol, crate::job::JOIN_TOLERANCE_MM))
        .filter(|l| l.closed)
        .map(|l| {
            let mut c: Contour = l.points.iter().map(|q| [q.x, q.y]).collect();
            c.pop();
            c
        })
        .filter(|c| c.len() >= 3)
        .collect()
}

/// True if `o` is cut and so counts for the waste.
fn counts(o: &JobObject) -> bool {
    o.cut_enabled
}

impl Waste {
    /// The waste of the cut `out` of `objects`, from its pieces as they
    /// are (call it before a bridge changes them). No boolean between two
    /// objects is run here.
    pub fn of(objects: &[JobObject], out: &CutGeometry) -> Self {
        let mut per_object = BTreeMap::new();
        let mut order = Vec::new();
        let mut boxes = Vec::new();
        let mut sheet: Option<Rect> = None;
        let mut sheets = false;
        let mut patterns = std::collections::BTreeSet::new();
        for o in objects {
            if super::is_bridge(o) {
                continue;
            }
            let rings = rings_of(out, o.id);
            let Some(box_) = contours_box(&rings) else {
                continue;
            };
            let counted = counts(o);
            if o.test_pattern.is_some() {
                patterns.insert(o.id);
            }
            let positive: Vec<Contour> = rings
                .iter()
                .map(|c| {
                    let mut c = c.clone();
                    if signed_area(&c) < 0.0 {
                        c.reverse();
                    }
                    c
                })
                .collect();
            let odd = overlay_eo(&rings);
            let odd_boxes = BoxGrid::new(odd.iter().map(|s| contours_box(s)).collect());
            let w = ObjectWaste {
                keep: o.keep,
                counted,
                frozen: o.test_pattern.is_some() || o.cut.mode == CutMode::VisibleOutline,
                odd,
                odd_boxes: Arc::new(odd_boxes),
                any: overlay(&positive, &[], OverlayRule::Subject),
                box_,
            };
            if counted {
                sheet = Some(sheet.map_or(box_, |s| s.union(box_)));
                sheets |= matches!(o.keep, KeepMode::Stencil | KeepMode::Both);
                order.push(o.id);
                boxes.push(Some(box_));
            }
            per_object.insert(o.id, w);
        }
        Self {
            sheet: sheet.map_or(Rect::ZERO, |s| s.inflate(SHEET_MARGIN_MM, SHEET_MARGIN_MM)),
            per_object,
            grid: BoxGrid::new(boxes),
            order,
            sheets,
            patterns,
        }
    }

    /// The counted objects whose box meets `rect`, as places in document
    /// order.
    fn near_places(&self, rect: Rect) -> Vec<usize> {
        let mut out = Vec::new();
        self.grid.query(rect, |i| out.push(i));
        out.sort_unstable();
        out
    }

    fn at(&self, place: usize) -> (ObjectId, &ObjectWaste) {
        let id = self.order[place];
        (id, &self.per_object[&id])
    }

    /// Kept material and waste inside `rect` (and the sheet), from the
    /// objects whose box meets it only.
    pub fn near(&self, rect: Rect) -> Near {
        let places = self.near_places(rect);
        #[cfg(test)]
        tests::NEAR_OBJECTS.with(|n| n.set(n.get() + places.len()));
        let r = rect.intersect(self.sheet);
        if self.order.is_empty() || r.width() <= 0.0 || r.height() <= 0.0 {
            return Near::default();
        }
        let window = vec![rect_contour(r)];
        let mut stencil = Vec::new();
        let mut holes = Vec::new();
        let mut pieces = Vec::new();
        let mut owners_of_pieces = Vec::new();
        for &k in &places {
            let (id, w) = self.at(k);
            match w.keep {
                KeepMode::Stencil => stencil.extend(flat(&w.odd)),
                KeepMode::Pieces => {
                    holes.extend(flat(&w.any));
                    pieces.extend(flat(&w.odd));
                    owners_of_pieces.push((id, w));
                }
                KeepMode::Both => {
                    // A Both object's rings are cut: its shapes are kept,
                    // apart from the sheet around them.
                    holes.extend(flat(&w.odd));
                    pieces.extend(flat(&w.odd));
                    owners_of_pieces.push((id, w));
                }
            }
        }
        let sheet_kept = if self.sheets {
            let mut cut_out = stencil;
            cut_out.extend(holes);
            if cut_out.is_empty() {
                vec![window.clone()]
            } else {
                overlay(&window, &cut_out, OverlayRule::Difference)
            }
        } else {
            Vec::new()
        };
        let piece_kept = if pieces.is_empty() {
            Vec::new()
        } else {
            overlay(&pieces, &window, OverlayRule::Intersect)
        };
        let mut kept = Vec::new();
        let mut comps = Vec::new();
        for s in sheet_kept {
            if let Some(b) = contours_box(&s) {
                comps.push((Owner::Sheet, b));
                kept.push(s);
            }
        }
        for s in piece_kept {
            let Some(b) = contours_box(&s) else {
                continue;
            };
            let owner = owners_of_pieces
                .iter()
                .find(|(_, w)| boxes_meet(w.box_, b) && w.overlaps(&s))
                .map_or(Owner::Sheet, |(id, _)| Owner::Piece(*id));
            comps.push((owner, b));
            kept.push(s);
        }
        let waste = overlay(&window, &flat(&kept), OverlayRule::Difference);
        Near { kept, waste, comps }
    }
}

/// Kept material and waste near a box (see [`Waste::near`]).
#[derive(Debug, Clone, Default)]
pub struct Near {
    /// The kept material, one shape per component, in the order of
    /// `comps`: the shared sheet's parts first, then the pieces.
    pub kept: Vec<Shape>,
    pub waste: Vec<Shape>,
    /// What each part of `kept` is, and its box.
    pub comps: Vec<(Owner, Rect)>,
}

/// What a stretch of kept material belongs to.
#[derive(Debug, Clone, PartialEq)]
pub enum Owner {
    /// The shared sheet of the Stencil and Both objects.
    Sheet,
    /// A shape of a Pieces or Both object.
    Piece(ObjectId),
}

/// Why a span changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dropped {
    /// It lies on an object in Visible outline, which is not bridged.
    VisibleOutline,
    /// It lies on a test pattern, which is never bridged.
    TestPattern,
    /// Its only kept material is a Both object, whose sides are both kept.
    Both,
    /// It touches kept material in fewer than two stretches.
    Dangling,
}

/// One connected part of a band inside the waste.
#[derive(Debug, Clone)]
pub struct Span {
    /// Its outline, read with the non-zero rule.
    pub area: Vec<Contour>,
    /// True if it joins kept material to kept material, so it is applied.
    pub used: bool,
    /// What its stretches lie on: the sheet, or the Pieces and Both
    /// objects whose shapes they overlap. Each once.
    pub owners: Vec<Owner>,
    /// Per stretch, the index of the kept component in [`Near::comps`] it
    /// lies on.
    pub touches: Vec<usize>,
    pub dropped: Option<Dropped>,
    /// The Stencil objects whose shapes it overlaps, in document order.
    pub stencils: Vec<ObjectId>,
    /// The objects a used span holds (its Piece owners and its
    /// stencils), each with its place in document order. Empty for a
    /// dropped span.
    pub held: Vec<(usize, ObjectId)>,
}

/// The spans of the bridge through the placed `points`, whose band (see
/// [`band`]) is `band`, `width_mm` wide, over `waste`. A span is used when
/// it touches kept material in two or more stretches, each at least
/// `min(0.5, width / 2)` mm long. A used span is trimmed to the part of
/// the band between its outermost stretches along the line, so it never
/// leaves a stub past a piece it only partly covers.
pub fn spans(points: &[[f64; 2]], band: &[Contour], width_mm: f64, waste: &Waste) -> Vec<Span> {
    let Some(b) = contours_box(band) else {
        return Vec::new();
    };
    let rect = b.inflate(TOUCH_MM, TOUCH_MM);
    let near = waste.near(rect);
    let places = waste.near_places(rect);
    let mut out = Vec::new();
    // Over a Both object: both sides of its cuts are kept, so there is no
    // waste to bridge. A dropped span says so; it changes nothing.
    for &k in &places {
        let (id, w) = waste.at(k);
        if w.keep != KeepMode::Both || w.frozen || !boxes_meet(w.box_, b) {
            continue;
        }
        let on = flat(&overlay(band, &flat(&w.odd), OverlayRule::Intersect));
        if !on.is_empty() {
            out.push(Span {
                area: on,
                used: false,
                owners: vec![Owner::Piece(id)],
                touches: Vec::new(),
                dropped: Some(Dropped::Both),
                stencils: Vec::new(),
                held: Vec::new(),
            });
        }
    }
    if near.waste.is_empty() {
        return out;
    }
    let shortest = 0.5_f64.min(width_mm / 2.0);
    // Where kept shapes share an edge, the booleans leave lines of waste
    // with no width between them, here or there as they round. Such a line
    // reaches kept material the bridge does not.
    let mut parts: Vec<Shape> = overlay(band, &flat(&near.waste), OverlayRule::Intersect)
        .into_iter()
        .flat_map(|s| without_hairs(s, MIN_PART_MM2))
        .collect();
    parts.sort_by_cached_key(|s| first_point(s, b));
    for s in parts {
        let grown = grow(&s, TOUCH_MM);
        let Some(gb) = contours_box(&grown) else {
            continue;
        };
        let mut owners = Vec::new();
        let mut touches = Vec::new();
        let mut contacts: Vec<Contour> = Vec::new();
        let mut on: Vec<usize> = Vec::new();
        for (i, (owner, cb)) in near.comps.iter().enumerate() {
            if !boxes_meet(gb, *cb) {
                continue;
            }
            for t in overlay(&grown, &near.kept[i], OverlayRule::Intersect) {
                if area(&t) / TOUCH_MM < shortest {
                    continue;
                }
                touches.push(i);
                contacts.extend(t.iter().cloned());
                match owner {
                    Owner::Sheet => {
                        if !owners.contains(&Owner::Sheet) {
                            owners.push(Owner::Sheet);
                        }
                    }
                    Owner::Piece(_) => {
                        for &k in &places {
                            let (id, w) = waste.at(k);
                            if w.keep != KeepMode::Stencil
                                && boxes_meet(w.box_, gb)
                                && w.overlaps(&t)
                                && !on.contains(&k)
                            {
                                on.push(k);
                                owners.push(Owner::Piece(id));
                            }
                        }
                    }
                }
            }
        }
        let mut stencils = Vec::new();
        let mut frozen = None;
        for &k in &places {
            let (id, w) = waste.at(k);
            if !boxes_meet(w.box_, gb) {
                continue;
            }
            let under = || w.overlaps(&s);
            if w.frozen && frozen.is_none() && (on.contains(&k) || under()) {
                frozen = Some(if waste.patterns.contains(&id) {
                    Dropped::TestPattern
                } else {
                    Dropped::VisibleOutline
                });
            }
            if w.keep == KeepMode::Stencil && !w.frozen && under() {
                stencils.push((k, id));
            }
        }
        let sheet = owners.contains(&Owner::Sheet);
        let pieces: Vec<KeepMode> = on.iter().map(|&k| waste.at(k).1.keep).collect();
        let only_both = !pieces.is_empty() && pieces.iter().all(|k| *k == KeepMode::Both);
        let some_both = pieces.contains(&KeepMode::Both);
        let dropped = if frozen.is_some() {
            frozen
        } else if touches.len() < 2 {
            Some(Dropped::Dangling)
        } else if only_both || (sheet && some_both) {
            Some(Dropped::Both)
        } else {
            None
        };
        let used = dropped.is_none();
        let mut held: Vec<(usize, ObjectId)> = Vec::new();
        if used {
            held.extend(on.iter().map(|&k| (k, waste.order[k])));
            // The stencils hold on only where the span reaches the sheet.
            if sheet {
                held.extend(stencils.iter().copied());
            }
            held.sort_unstable_by_key(|(k, _)| *k);
            held.dedup();
        }
        let area = if used {
            trimmed(s, &contacts, points, width_mm)
        } else {
            s
        };
        out.push(Span {
            area,
            used,
            owners,
            touches,
            dropped,
            stencils: stencils.into_iter().map(|(_, id)| id).collect(),
            held,
        });
    }
    out
}

/// The leftmost point of `shape` (the upper of two), counted from the corner
/// of `band` in steps far above the rounding of the booleans: the order they
/// give shapes in, without the noise. The spans change the cut one after
/// another, so their order counts.
fn first_point(shape: &[Contour], band: Rect) -> (i64, i64) {
    const STEP_MM: f64 = 1e-3;
    let points = shape.iter().flatten().map(|p| {
        (
            ((p[0] - band.x0) / STEP_MM).round() as i64,
            ((p[1] - band.y0) / STEP_MM).round() as i64,
        )
    });
    points.min().unwrap_or_default()
}

/// The part of the span `area` between its outermost `contacts` along the
/// line through `points`: the band from there to there, butt ended.
fn trimmed(
    area: Vec<Contour>,
    contacts: &[Contour],
    points: &[[f64; 2]],
    width_mm: f64,
) -> Vec<Contour> {
    let along: Vec<f64> = contacts
        .iter()
        .flatten()
        .filter_map(|p| along_line(points, *p))
        .collect();
    let (Some(t0), Some(t1)) = (
        along.iter().copied().reduce(f64::min),
        along.iter().copied().reduce(f64::max),
    ) else {
        return area;
    };
    if t1 - t0 <= 1e-9 {
        return area;
    }
    let slab = band(&sub_line(points, t0, t1), width_mm);
    let out = flat(&overlay(&area, &slab, OverlayRule::Intersect));
    if out.is_empty() { area } else { out }
}

/// How far along the line through `points` the point nearest to `p`
/// lies, mm.
fn along_line(points: &[[f64; 2]], p: [f64; 2]) -> Option<f64> {
    let mut start = 0.0;
    let mut best: Option<(f64, f64)> = None;
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = dx.hypot(dy);
        let t = if len > 0.0 {
            (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / (len * len)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let d = (p[0] - a[0] - dx * t).hypot(p[1] - a[1] - dy * t);
        if best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, start + t * len));
        }
        start += len;
    }
    best.map(|(_, s)| s)
}

/// The part of the line through `points` from `t0` to `t1` mm along it.
fn sub_line(points: &[[f64; 2]], t0: f64, t1: f64) -> Vec<[f64; 2]> {
    let at =
        |a: [f64; 2], b: [f64; 2], f: f64| [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f];
    let mut out = Vec::new();
    let mut start = 0.0;
    for w in points.windows(2) {
        let len = (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
        let end = start + len;
        if len > 0.0 && end >= t0 && start <= t1 {
            let f0 = ((t0 - start) / len).clamp(0.0, 1.0);
            let f1 = ((t1 - start) / len).clamp(0.0, 1.0);
            let p0 = at(w[0], w[1], f0);
            if out.last() != Some(&p0) {
                out.push(p0);
            }
            out.push(at(w[0], w[1], f1));
        }
        start = end;
    }
    out
}

/// The objects the used `spans` hold: their Piece owners, and the Stencil
/// objects they overlap where they reach the sheet, in document order,
/// each once.
pub fn hosts(spans: &[Span]) -> Vec<ObjectId> {
    let mut held: Vec<(usize, ObjectId)> = spans.iter().flat_map(|s| s.held.clone()).collect();
    held.sort_unstable_by_key(|(k, _)| *k);
    held.dedup();
    held.into_iter().map(|(_, id)| id).collect()
}

/// What a bridge does, for its status line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// It holds this many places (used spans).
    Holds(usize),
    NoWaste,
    Both,
    VisibleOutline,
    TestPattern,
}

impl Status {
    /// The status of a bridge with `spans`: any used span holds; else a
    /// span on a Visible outline or a test pattern says so; else one on a
    /// Both object; else it crosses no waste.
    pub fn of(spans: &[Span]) -> Self {
        let used = spans.iter().filter(|s| s.used).count();
        if used > 0 {
            return Status::Holds(used);
        }
        let reason = |d: Dropped| spans.iter().any(|s| s.dropped == Some(d));
        if let Some(s) = spans.iter().find(|s| {
            matches!(
                s.dropped,
                Some(Dropped::VisibleOutline | Dropped::TestPattern)
            )
        }) {
            return match s.dropped {
                Some(Dropped::TestPattern) => Status::TestPattern,
                _ => Status::VisibleOutline,
            };
        }
        if reason(Dropped::Both) {
            Status::Both
        } else {
            Status::NoWaste
        }
    }

    /// The status line.
    pub fn line(self) -> String {
        match self {
            Status::Holds(1) => "Holds 1 place.".into(),
            Status::Holds(n) => format!("Holds {n} places."),
            Status::NoWaste => "Crosses no waste, so it does nothing. Draw it across a cut.".into(),
            Status::Both => "Both keeps both sides, so there is no waste to bridge.".into(),
            Status::VisibleOutline => "Visible outline is not bridged yet.".into(),
            Status::TestPattern => "Test patterns are never bridged.".into(),
        }
    }
}

/// The band and spans of one bridge.
#[derive(Debug, Clone)]
pub struct BridgeSpans {
    pub band: Vec<Contour>,
    pub spans: Vec<Span>,
    pub status: Status,
}

/// What the bridges of a cut did, per bridge.
#[derive(Debug, Clone, Default)]
pub struct Layer {
    pub per_bridge: BTreeMap<ObjectId, BridgeSpans>,
}

impl Layer {
    /// The objects bridge `id` holds (see [`hosts`]).
    pub fn hosts_of(&self, id: ObjectId) -> Vec<ObjectId> {
        self.per_bridge
            .get(&id)
            .map_or_else(Vec::new, |b| hosts(&b.spans))
    }

    /// The status of bridge `id`; [`Status::NoWaste`] for an unknown id.
    pub fn status(&self, id: ObjectId) -> Status {
        self.per_bridge
            .get(&id)
            .map_or(Status::NoWaste, |b| b.status)
    }

    /// How many places bridge `id` holds.
    pub fn spans_used(&self, id: ObjectId) -> usize {
        self.per_bridge
            .get(&id)
            .map_or(0, |b| b.spans.iter().filter(|s| s.used).count())
    }

    /// The used spans of every bridge, each grown by [`TOUCH_MM`]: the
    /// places no open cut runs through, as the bridge layer left them out
    /// (a span that meets nothing of its band changes nothing).
    pub fn used_zones(&self) -> Vec<Contour> {
        let mut out = Vec::new();
        for b in self.per_bridge.values() {
            for s in b.spans.iter().filter(|s| s.used) {
                let grown = grow(&s.area, TOUCH_MM);
                if !flat(&overlay(&b.band, &grown, OverlayRule::Intersect)).is_empty() {
                    out.extend(grown);
                }
            }
        }
        out
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use flatcraft_core::document::{Document, JobSettings, Source};
    use flatcraft_core::geometry::{CutPath, FillRule as PathFill, Paint};
    use flatcraft_path::{KeptMaterial, PathRef, Toolpath};
    use kurbo::{BezPath, Point};

    use crate::cutgeom::objects_cut_geometry;
    use crate::job::JobInput;

    thread_local! {
        /// How many objects [`super::Waste::near`] worked on, on this
        /// thread.
        pub(crate) static NEAR_OBJECTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// How many contours [`super::overlaps`] compared, on this thread.
        pub(crate) static OVERLAPPED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// The square from `(x0, y0)` to `(x1, y1)`.
    #[test]
    fn a_point_that_is_no_number_stops_nothing_here() {
        let bad = crate::cutgeom::tests::with_bad_points();
        assert_eq!(overlay(&bad, &[], OverlayRule::Subject).len(), 3);
        assert_eq!(grow(&bad, 1.0).len(), 3);
        for line in &bad {
            band(line, 2.0);
        }
        assert!(!band(&bad[1], 2.0).is_empty() && band(&bad[3], 2.0).is_empty());
    }

    fn square(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<(f64, f64)> {
        vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
    }

    /// Adds one object of `rings` (one even-odd filled path) in `keep`,
    /// placed where its rings are.
    fn add(doc: &mut Document, rings: &[Vec<(f64, f64)>], keep: KeepMode) -> ObjectId {
        let mut path = BezPath::new();
        for r in rings {
            path.move_to(r[0]);
            for p in &r[1..] {
                path.line_to(*p);
            }
            path.close_path();
        }
        let id = doc.add(
            format!("o{}", doc.objects.len()),
            Source::Svg {
                name: "o.svg".into(),
                bytes: Vec::new().into(),
            },
            vec![CutPath {
                path,
                color: None,
                label: None,
                paint: Paint {
                    fill: Some(PathFill::EvenOdd),
                    stroke: None,
                },
            }],
        );
        let o = doc.get_mut(id).unwrap();
        o.transform.center_mm = o.local_bounds.center();
        o.keep = keep;
        id
    }

    /// An O of 20 mm at `(x, y)` with a 10 mm counter.
    fn o_at(doc: &mut Document, x: f64, y: f64, keep: KeepMode) -> ObjectId {
        add(
            doc,
            &[
                square(x, y, x + 20.0, y + 20.0),
                square(x + 5.0, y + 5.0, x + 15.0, y + 15.0),
            ],
            keep,
        )
    }

    /// True if `p` lies inside one of `shapes` (even-odd over each shape's
    /// contours).
    pub(crate) fn contains(shapes: &[Shape], p: [f64; 2]) -> bool {
        shapes
            .iter()
            .any(|s| s.iter().filter(|c| crosses(c, p)).count() % 2 == 1)
    }

    /// True when a ray from `p` towards +x crosses `contour` an odd number of
    /// times.
    fn crosses(contour: &Contour, p: [f64; 2]) -> bool {
        let mut inside = false;
        let n = contour.len();
        for k in 0..n {
            let (a, b) = (contour[k], contour[(k + n - 1) % n]);
            if (a[1] > p[1]) != (b[1] > p[1]) {
                let x = a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                if p[0] < x {
                    inside = !inside;
                }
            }
        }
        inside
    }

    fn doc() -> Document {
        Document::new(JobSettings::single("cameo2", "cardstock-light", "a4"))
    }

    fn built(doc: &Document) -> (Vec<JobObject>, std::sync::Arc<CutGeometry>) {
        let objects = JobInput::objects_of(doc);
        let cut = objects_cut_geometry(&objects, 0.01, 0.125, None);
        (objects, cut)
    }

    /// On a 0.5 mm grid over the objects, the kept material of
    /// `Waste::near` agrees with the planner's, wherever a point is more
    /// than 0.1 mm from a ring.
    fn agrees(doc: &Document) {
        let (objects, cut) = built(doc);
        let waste = Waste::of(&objects, &cut);
        let toolpaths: Vec<Toolpath> = objects
            .iter()
            .flat_map(|o| {
                cut.pieces(o.id)
                    .iter()
                    .flat_map(|p| {
                        flatcraft_path::shape_lines(&p.path, 0.01, crate::job::JOIN_TOLERANCE_MM)
                    })
                    .map(|l| {
                        Toolpath::new(
                            l.points,
                            l.closed,
                            PathRef {
                                object: o.id,
                                path_index: 0,
                            },
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        let modes: BTreeMap<ObjectId, KeepMode> = objects.iter().map(|o| (o.id, o.keep)).collect();
        let kept = KeptMaterial::from_toolpaths_and_regions(
            &toolpaths,
            &cut.kept_regions(|_| true),
            |id| modes[&id],
            waste.sheet,
        );
        let b = waste
            .per_object
            .values()
            .map(|w| w.box_)
            .reduce(|a, b| a.union(b))
            .unwrap()
            .inflate(5.0, 5.0);
        let near = waste.near(b);
        let (mut checked, mut kept_seen) = (0, 0);
        let mut y = b.y0 + 0.25;
        while y < b.y1 {
            let mut x = b.x0 + 0.25;
            while x < b.x1 {
                let p = Point::new(x, y);
                if kept.distance_to_cut(p) > 0.1 {
                    let ours = contains(&near.kept, [x, y]);
                    assert_eq!(ours, kept.is_kept(p), "at {x}, {y}");
                    assert_eq!(!ours, contains(&near.waste, [x, y]), "waste at {x}, {y}");
                    checked += 1;
                    kept_seen += usize::from(ours);
                }
                x += 0.5;
            }
            y += 0.5;
        }
        assert!(checked > 100 && kept_seen > 0, "{checked} {kept_seen}");
    }

    /// A page of a pattern has thousands of letters in one object: each is
    /// compared with what is beside it, not with all others.
    #[test]
    fn many_shapes_of_one_object_are_not_compared_with_each_other() {
        let mut doc = doc();
        let rings: Vec<_> = (0..900)
            .map(|i| {
                let (x, y) = (f64::from(i % 30) * 3.0, f64::from(i / 30) * 3.0);
                square(x, y, x + 2.0, y + 2.0)
            })
            .collect();
        let id = add(&mut doc, &rings, KeepMode::Pieces);
        let (objects, cut) = built(&doc);
        let waste = Waste::of(&objects, &cut);
        OVERLAPPED.with(|n| n.set(0));
        let near = waste.near(waste.sheet);
        assert_eq!(near.comps.len(), 900);
        assert!(near.comps.iter().all(|(o, _)| *o == Owner::Piece(id)));
        let compared = OVERLAPPED.with(std::cell::Cell::get);
        assert!(compared <= 900 * 4, "{compared}");
    }

    /// The rounding of the booleans does not change the order of the spans.
    #[test]
    fn the_order_of_the_parts_is_without_noise() {
        let at = |x: f64, y: f64| vec![vec![[x, y], [x + 5.0, y], [x + 5.0, y + 1.0]]];
        for (dx, dy) in [(0.0, 0.0), (-841.2147, 1500.0043)] {
            let band = Rect::new(dx, dy, dx + 40.0, dy + 8.0);
            for noise in [-1e-7, 0.0, 1e-7] {
                let upper = first_point(&at(dx + 3.25 + noise, dy + 1.0), band);
                let lower = first_point(&at(dx + 3.25, dy + 5.0), band);
                let right = first_point(&at(dx + 3.3, dy), band);
                assert!(upper < lower && lower < right);
            }
        }
    }

    /// The spans come in that order too: the upper of two windows with the
    /// same left edge first, however that edge was rounded.
    #[test]
    fn the_spans_are_in_the_order_without_noise() {
        for noise in [-1e-5, 0.0, 1e-5] {
            let mut d = doc();
            let windows = [
                square(10.0 + noise, 10.0, 20.0, 16.0),
                square(10.0, 22.0, 20.0, 28.0),
            ];
            add(&mut d, &windows, KeepMode::Stencil);
            let (objects, cut) = built(&d);
            let line = [[0.0, 19.0], [30.0, 19.0]];
            let spans = spans(&line, &band(&line, 30.0), 30.0, &Waste::of(&objects, &cut));
            let tops: Vec<f64> = spans
                .iter()
                .map(|s| contours_box(&s.area).unwrap().y0.round())
                .collect();
            assert_eq!(tops, [10.0, 22.0], "{noise}");
        }
    }

    #[test]
    fn waste_agrees_with_kept_material() {
        for keep in [KeepMode::Stencil, KeepMode::Pieces] {
            let mut d = doc();
            o_at(&mut d, 10.0, 10.0, keep);
            agrees(&d);
        }
        // A Pieces dot in a Pieces ring.
        let mut d = doc();
        o_at(&mut d, 10.0, 10.0, KeepMode::Pieces);
        add(&mut d, &[square(18.0, 18.0, 22.0, 22.0)], KeepMode::Pieces);
        agrees(&d);
        // A Both square beside a Stencil O.
        let mut d = doc();
        o_at(&mut d, 10.0, 10.0, KeepMode::Stencil);
        add(&mut d, &[square(35.0, 10.0, 45.0, 20.0)], KeepMode::Both);
        agrees(&d);
        // Stencil and Pieces mixed: a Pieces square in the O's stroke and
        // one on the open sheet.
        let mut d = doc();
        o_at(&mut d, 10.0, 10.0, KeepMode::Stencil);
        add(&mut d, &[square(11.0, 18.0, 14.0, 22.0)], KeepMode::Pieces);
        add(&mut d, &[square(35.0, 10.0, 45.0, 20.0)], KeepMode::Pieces);
        agrees(&d);
    }

    #[test]
    fn one_bridge_on_a_hundred_letters_touches_only_its_letter() {
        let mut d = doc();
        for k in 0..100 {
            let (x, y) = ((k % 10) as f64 * 25.0, (k / 10) as f64 * 25.0);
            o_at(&mut d, x, y, KeepMode::Stencil);
        }
        // Across the left side of the O at (50, 50).
        let (objects, cut) = built(&d);
        let waste = Waste::of(&objects, &cut);
        NEAR_OBJECTS.with(|n| n.set(0));
        let line = [[47.0, 60.0], [57.0, 60.0]];
        let spans = spans(&line, &band(&line, 2.0), 2.0, &waste);
        assert!(NEAR_OBJECTS.with(|n| n.get()) <= 3);
        assert_eq!(spans.iter().filter(|s| s.used).count(), 1);
        // The whole layer, from a cut that already holds every letter.
        let b = d.take_id();
        let o = crate::bridge::object::new_object(b, "Bridge 1".into(), &line, 2.0);
        crate::commands::bridge::place_new_bridge(&mut d, o, &[]);
        let objects = JobInput::objects_of(&d);
        NEAR_OBJECTS.with(|n| n.set(0));
        let bridged = objects_cut_geometry(&objects, 0.01, 0.125, Some(&cut));
        assert!(NEAR_OBJECTS.with(|n| n.get()) <= 3);
        assert_eq!(bridged.bridges.as_ref().unwrap().spans_used(b), 1);
    }

    #[test]
    fn the_waste_follows_keep_and_visibility() {
        let mut d = doc();
        let o = o_at(&mut d, 10.0, 10.0, KeepMode::Stencil);
        let (objects, cut) = built(&d);
        assert_eq!(
            cut.waste_now(&objects).per_object[&o].keep,
            KeepMode::Stencil
        );
        // No bridge and no cross-object mode: the same geometry comes
        // back, and its waste must still follow the keep mode.
        d.get_mut(o).unwrap().keep = KeepMode::Pieces;
        let objects = JobInput::objects_of(&d);
        let again = objects_cut_geometry(&objects, 0.01, 0.125, Some(&cut));
        assert!(std::sync::Arc::ptr_eq(&cut, &again));
        assert_eq!(
            again.waste_now(&objects).per_object[&o].keep,
            KeepMode::Pieces
        );
        d.get_mut(o).unwrap().visible = false;
        let objects = JobInput::objects_of(&d);
        let hidden = objects_cut_geometry(&objects, 0.01, 0.125, Some(&again));
        assert!(!hidden.waste_now(&objects).per_object[&o].counted);
    }

    #[test]
    fn a_band_has_butt_ends_and_round_corners() {
        let b = band(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]], 2.0);
        // Two strips of 2 x 10 that share a 1 x 1 square at the inner
        // corner, and a quarter disc of radius 1 at the outer corner.
        let expected = 2.0 * 20.0 - 1.0 + std::f64::consts::PI / 4.0;
        assert!((area(&b) - expected).abs() < 1e-2, "{}", area(&b));
        let x0 = contours_box(&b).unwrap().x0;
        assert_eq!(x0, 0.0, "butt end at 0");
    }
}
